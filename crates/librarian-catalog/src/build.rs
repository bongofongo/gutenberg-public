//! Lay out the downloaded EPUBs as a browsable library: decide every book's record and path,
//! put the files under `books/`, and write the catalog, the indexes and the statistics.
//!
//! Books already in `books/` and `catalog.json` are kept as they are when `downloads/` has no
//! newer copy, so a build is safe in a fresh clone after adding a few lines to `curation/`.
use crate::download::State;
use crate::merge::Entry;
use crate::names::{safe, safe_title, sort_key, AUTHOR_MAX};
use crate::pgdb::{Credits, Index};
use crate::{catalog, indexes, py, Out, Paths};
use anyhow::{bail, Context, Result};
use library_core::model::Catalog;
use library_core::{pyjson, Book};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The periods of the library and the last year of each.
pub const PERIODS: [(i32, &str); 7] = [
    (499, "Antiquity (before 500)"),
    (1499, "Medieval (before 1500)"),
    (1659, "Renaissance (1500–1659)"),
    (1789, "Restoration & Eighteenth Century (1660–1789)"),
    (1836, "Romantic Era (1790–1836)"),
    (1900, "Victorian Era & Later Nineteenth Century (1837–1900)"),
    (9999, "Early Twentieth Century (1901–1930)"),
];

/// The period a year of first publication falls in.
pub fn period(year: i32) -> &'static str {
    PERIODS.iter().find(|(last, _)| year <= *last).map_or(PERIODS[PERIODS.len() - 1].1, |(_, name)| name)
}

/// A line of the merged selection, as far as the build reads it.
#[derive(Debug, Clone, Deserialize)]
pub struct Selected {
    pub pg_id: u32,
    pub author: String,
    pub author_sort: String,
    pub title: String,
    pub year: i32,
    pub form: String,
    pub tradition: String,
    pub tier: u8,
    #[serde(default)]
    pub volume: Option<u32>,
    #[serde(default)]
    pub note: Option<String>,
    /// The language of the file when it is not English: `el` for Greek.
    #[serde(default)]
    pub language: Option<String>,
    /// For a translation, the language the work was written in: `grc`, `la`, `fr`, `ru` ...
    #[serde(default)]
    pub original_language: Option<String>,
    /// The translator as readers know them; left out, the index's names are used.
    #[serde(default)]
    pub translator: Option<String>,
}

impl Selected {
    pub fn from_entry(e: &Entry) -> Result<Self> {
        serde_json::from_value(Value::Object(e.clone())).with_context(|| format!("selection entry {}", py::display(e.get("pg_id"))))
    }
    /// The volume number of a multi-volume work; a missing or zero volume means a single book.
    fn volume_number(&self) -> Option<u32> {
        self.volume.filter(|v| *v != 0)
    }
}

/// A book of the library together with the file its bytes come from.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub book: Book,
    /// A file in `downloads/`, or the book's present place under `books/`.
    pub source: PathBuf,
}

/// The books a build will hold, in catalog order, and the selections it has no file for.
#[derive(Debug, Default)]
pub struct Assembly {
    pub books: Vec<Placed>,
    pub missing: Vec<Selected>,
}

impl Assembly {
    /// The catalog records alone.
    pub fn records(&self) -> Vec<Book> {
        self.books.iter().map(|p| p.book.clone()).collect()
    }
}

/// `books/D/Dickens, Charles/Great Expectations.epub`; a volume of a set gets ` - Vol 03`, the
/// number padded to `width` digits.
pub fn book_path(author_sort: &str, title: &str, volume: Option<(u32, usize)>) -> String {
    let folder = safe(author_sort, AUTHOR_MAX);
    let mut name = safe_title(title);
    if let Some((number, width)) = volume {
        name.push_str(&format!(" - Vol {number:0width$}"));
    }
    let initial = folder.chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or('U');
    format!("books/{initial}/{folder}/{name}.epub")
}

/// The year of death in `birth-death` as the index records it (`1812-1870`, `-384--322`, `1850-`).
fn death_year(years: &str) -> Option<i64> {
    static SPAN: OnceLock<Regex> = OnceLock::new();
    let span = SPAN.get_or_init(|| Regex::new(r"^(-?[0-9]*)-(-?[0-9]*)$").expect("a valid pattern"));
    span.captures(py::strip(years))?.get(2)?.as_str().parse().ok()
}

/// The dates of the creator whose name starts with the author's surname, as `1812–1870`.
fn author_dates(author_sort: &str, credits: &Credits) -> Option<String> {
    let surname = sort_key(author_sort);
    let surname = surname.split(',').next().unwrap_or("");
    let names = credits.authors.as_deref().unwrap_or("").split(" | ");
    let years = credits.author_years.as_deref().unwrap_or("").split(" | ");
    for (name, span) in names.zip(years) {
        if sort_key(name).starts_with(surname) && !span.trim_matches('-').is_empty() {
            return Some(if span.starts_with('-') { span.to_string() } else { span.replacen('-', "–", 1) });
        }
    }
    None
}

/// Contributors whose work is not part of the text: the person a book is dedicated to, its printer and so on.
const NOT_CREATORS: [&str; 6] = ["dte", "prt", "pbl", "bkp", "fmo", "pfr"];

/// True when every catalogued creator died in or before 1955, false when one died later, and
/// `None` when a date of death is not recorded. Translators, editors and illustrators count: their
/// work is in the file too.
/// A translation with no translator on record cannot be shown to be free, so it is `None`.
fn life_plus_70(credits: &Credits, translation: bool) -> Option<bool> {
    if translation && !credits.others.as_deref().unwrap_or("").split(" | ").any(|o| o.starts_with("trl:")) { return None; }
    let split = |s: &Option<String>| -> Vec<String> { s.as_deref().filter(|t| !t.is_empty()).map(|t| t.split(" | ").map(String::from).collect()).unwrap_or_default() };
    let mut spans = split(&credits.author_years);
    if spans.is_empty() { spans.push(String::new()); }
    let (others, years) = (split(&credits.others), split(&credits.other_years));
    for (k, o) in others.iter().enumerate() {
        if NOT_CREATORS.contains(&o.split(':').next().unwrap_or("")) { continue; }
        spans.push(years.get(k).cloned().unwrap_or_default());
    }
    let deaths: Option<Vec<i64>> = spans.iter().map(|s| death_year(s)).collect();
    deaths?.into_iter().max().map(|latest| latest <= 1955)
}

/// The translators as the index names them, turned round: `Butler, Samuel` becomes `Samuel Butler`.
fn translators(credits: &Credits) -> Option<String> {
    let names: Vec<String> = credits.others.as_deref().unwrap_or("").split(" | ").filter_map(|o| o.strip_prefix("trl:")).map(|n| {
        let n = Regex::new(r"\s*\([^)]*\)").expect("a valid pattern").replace_all(n, "").into_owned();
        match n.split_once(", ") { Some((last, first)) => format!("{first} {last}"), None => n }
    }).collect();
    if names.is_empty() { None } else { Some(names.join(" and ")) }
}

/// Where a book's file comes from and what is known about it.
struct Source {
    bytes: u64,
    sha256: String,
    url: String,
    fetched: Option<String>,
    variant: String,
    path: PathBuf,
}

/// A completed download recorded in the state, if its file is still there.
fn downloaded(state: &State, id: u32, downloads: &Path) -> Result<Option<Source>> {
    let Some(st) = state.get(&id.to_string()) else { return Ok(None) };
    if py::falsy(Some(st)) || py::falsy(st.get("ok")) {
        return Ok(None);
    }
    let text = |k: &str| st.get(k).and_then(Value::as_str).map(String::from).with_context(|| format!("download state of {id} has no {k}"));
    let path = downloads.join(text("file")?);
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(Source {
        bytes: st.get("bytes").and_then(Value::as_u64).with_context(|| format!("download state of {id} has no bytes"))?,
        sha256: text("sha256")?,
        url: text("url")?,
        fetched: st.get("fetched").and_then(Value::as_str).map(String::from),
        variant: text("variant")?,
        path,
    }))
}

/// The copy already in the library, for a book that was not downloaded here.
fn kept(old: Option<&Book>, out_root: &Path) -> Result<Option<Source>> {
    let Some(o) = old else { return Ok(None) };
    let path = out_root.join(&o.path);
    if !path.exists() {
        return Ok(None);
    }
    let file = o.source_url.rsplit('/').next().unwrap_or("");
    let Some((_, variant)) = file.split_once('.') else { bail!("book {}: cannot tell the build from its source_url {}", o.id, o.source_url) };
    Ok(Some(Source { bytes: o.bytes, sha256: o.sha256.clone(), url: o.source_url.clone(), fetched: o.fetched.clone(), variant: variant.to_string(), path }))
}

/// Decide the record and path of every selected book that has a file: a download if there is
/// one, else the copy already under `out_root` according to `previous` (its catalog).
pub fn assemble(merged: &[Entry], state: &State, previous: &[Book], index: &Index, downloads: &Path, out_root: &Path) -> Result<Assembly> {
    let mut selected: Vec<Selected> = merged.iter().map(Selected::from_entry).collect::<Result<_>>()?;
    let old: HashMap<u32, &Book> = previous.iter().map(|b| (b.id, b)).collect();
    let mut volumes: HashMap<(String, String), u32> = HashMap::new();
    for e in &selected {
        if let Some(v) = e.volume_number() {
            let most = volumes.entry((e.author_sort.clone(), e.title.clone())).or_insert(0);
            *most = (*most).max(v);
        }
    }
    selected.sort_by_cached_key(|e| (sort_key(&e.author_sort), sort_key(&e.title), e.volume.unwrap_or(0), e.pg_id));

    let mut assembly = Assembly::default();
    let mut used = HashSet::new();
    for e in selected {
        let source = match downloaded(state, e.pg_id, downloads)? {
            Some(source) => Some(source),
            None => kept(old.get(&e.pg_id).copied(), out_root)?,
        };
        let Some(source) = source else {
            assembly.missing.push(e);
            continue;
        };
        let volume = e.volume_number().map(|v| (v, volumes[&(e.author_sort.clone(), e.title.clone())].to_string().len()));
        let mut path = book_path(&e.author_sort, &e.title, volume);
        if used.contains(&path.to_lowercase()) {
            path = format!("{} (pg{}).epub", path.strip_suffix(".epub").unwrap_or(&path), e.pg_id);
        }
        used.insert(path.to_lowercase());
        let credits = index.credits(i64::from(e.pg_id))?.with_context(|| format!("ebook {} is not in the Project Gutenberg index", e.pg_id))?;
        // in copyright even in the USA; Project Gutenberg distributes it by permission
        let copyrighted = !credits.rights.as_deref().unwrap_or("Public domain").contains("Public domain");
        let book = Book {
            id: e.pg_id,
            author_dates: author_dates(&e.author_sort, &credits),
            title: e.title,
            author: e.author,
            author_sort: e.author_sort,
            year: e.year,
            form: e.form,
            tradition: e.tradition,
            period: period(e.year).to_string(),
            tier: e.tier,
            volume: e.volume,
            note: e.note.unwrap_or_default(),
            language: e.language.clone().unwrap_or_else(|| "en".to_string()),
            translator: e.translator.clone().filter(|t| !t.is_empty()).or_else(|| if e.original_language.as_deref().is_some_and(|l| l != "en") { translators(&credits) } else { None }),
            original_language: e.original_language.clone(),
            path,
            bytes: source.bytes,
            sha256: source.sha256,
            illustrated_build: !source.variant.contains("noimages"),
            epub_version: if source.variant.contains("epub3") { 3 } else { 2 },
            source_url: source.url,
            gutenberg_page: format!("https://www.gutenberg.org/ebooks/{}", e.pg_id),
            gutenberg_title: credits.title.clone().with_context(|| format!("ebook {} has no title in the index", e.pg_id))?,
            public_domain_life_plus_70: if copyrighted { Some(false) } else { life_plus_70(&credits, e.original_language.as_deref().is_some_and(|l| l != "en") && e.language.is_none()) },
            copyrighted,
            fetched: source.fetched,
        };
        assembly.books.push(Placed { book, source: source.path });
    }
    Ok(assembly)
}

/// Make `out_root/books` hold exactly the given books: a kept book whose path changed is moved,
/// files that belong to no book are removed along with emptied folders, and the rest are copied
/// from their source unless a file of the right size is already in place.
pub fn lay_out(out_root: &Path, books: &[Placed]) -> Result<()> {
    let shelf = out_root.join("books");
    let want: HashSet<&str> = books.iter().map(|p| p.book.path.as_str()).collect();
    let mut sources: Vec<PathBuf> = books.iter().map(|p| p.source.clone()).collect();
    for (p, source) in books.iter().zip(&mut sources) {
        // a kept book whose path changed: move it before strays are removed
        let dst = out_root.join(&p.book.path);
        if source.starts_with(&shelf) && *source != dst {
            make_parent(&dst)?;
            std::fs::rename(&*source, &dst).with_context(|| format!("moving {} to {}", source.display(), dst.display()))?;
            *source = dst;
        }
    }
    if shelf.is_dir() {
        prune(&shelf, "books", &want)?;
    }
    for (p, source) in books.iter().zip(&sources) {
        let dst = out_root.join(&p.book.path);
        make_parent(&dst)?;
        let in_place = dst.metadata().is_ok_and(|m| m.len() == p.book.bytes);
        if *source != dst && !in_place {
            copy_contents(source, &dst)?;
        }
    }
    Ok(())
}

fn make_parent(file: &Path) -> Result<()> {
    let dir = file.parent().context("a book path has a folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

/// Copy the bytes of a file; the copy gets ordinary permissions, not those of the source.
fn copy_contents(from: &Path, to: &Path) -> Result<()> {
    let copy = || -> std::io::Result<u64> { std::io::copy(&mut std::fs::File::open(from)?, &mut std::fs::File::create(to)?) };
    copy().with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Remove files under `dir` whose path relative to the library (`rel`) is not wanted, deepest
/// folders first, then `dir` itself if nothing is left in it. Links to folders are left alone.
fn prune(dir: &Path, rel: &str, want: &HashSet<&str>) -> Result<()> {
    let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut files = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = format!("{rel}/{name}");
        if entry.file_type()?.is_dir() {
            prune(&entry.path(), &child, want)?;
        } else if !entry.path().is_dir() {
            files.push((entry.path(), child));
        }
    }
    for (path, child) in files {
        if !want.contains(child.as_str()) {
            std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
    }
    if std::fs::read_dir(dir)?.next().is_none() {
        std::fs::remove_dir(dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    Ok(())
}

/// Counts of a value, in the order the values first appear.
fn tally<'a>(values: impl Iterator<Item = &'a str>) -> Value {
    let mut counts: Map<String, Value> = Map::new();
    for v in values {
        let n = counts.get(v).and_then(Value::as_u64).unwrap_or(0);
        counts.insert(v.to_string(), json!(n + 1));
    }
    Value::Object(counts)
}

/// The figures of a build: totals, breakdowns, the forty most represented authors and the
/// selections that have no file.
pub fn stats(books: &[Book], missing: &[Selected]) -> Value {
    let mut per_author: Vec<(usize, &str)> = Vec::new();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for b in books {
        let i = *seen.entry(b.author_sort.as_str()).or_insert_with(|| {
            per_author.push((0, b.author_sort.as_str()));
            per_author.len() - 1
        });
        per_author[i].0 += 1;
    }
    let authors = per_author.len();
    per_author.sort_by(|a, b| b.cmp(a));
    per_author.truncate(40);
    json!({
        "books": books.len(),
        "authors": authors,
        "bytes": books.iter().map(|b| b.bytes).sum::<u64>(),
        "tier1": books.iter().filter(|b| b.tier == 1).count(),
        "by_tradition": tally(books.iter().map(|b| b.tradition.as_str())),
        "by_form": tally(books.iter().map(|b| b.form.as_str())),
        "by_period": tally(books.iter().map(|b| b.period.as_str())),
        "illustrated": books.iter().filter(|b| b.illustrated_build).count(),
        "top_authors": per_author.iter().map(|(n, a)| json!([n, a])).collect::<Vec<_>>(),
        "missing": missing.iter().map(|e| json!([e.pg_id, e.title])).collect::<Vec<_>>(),
    })
}

/// What a build produced.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Summary {
    pub books: usize,
    pub authors: usize,
    pub bytes: u64,
    pub tier1: usize,
    pub missing: usize,
}

/// The catalog already at `root`, if there is one.
pub fn previous_catalog(root: &Path) -> Result<Vec<Book>> {
    let path = root.join("catalog.json");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let catalog: Catalog = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
    Ok(catalog.books)
}

/// Build the library at `out_root` from the merged selection, the downloads and the index:
/// `books/`, `catalog.json`, `catalog.csv`, `INDEX.md` and `indexes/` there, and
/// `data/stats.json`. Prints one line of totals.
pub fn run(paths: &Paths, out_root: &Path, out: Out) -> Result<Summary> {
    let out_root = &std::path::absolute(out_root)?;
    let index = Index::open(&paths.data.join("pg.db"))?;
    let merged = crate::merge::read_merged(&paths.data.join("merged.json"))?;
    let state = crate::download::read_state(&paths.downloads)?;
    let previous = previous_catalog(out_root)?;
    let assembly = assemble(&merged, &state, &previous, &index, &paths.downloads, out_root)?;
    lay_out(out_root, &assembly.books)?;
    let books = assembly.records();
    catalog::write_catalog(out_root, &books)?;
    indexes::write_indexes(out_root, &books)?;
    let stats = stats(&books, &assembly.missing);
    let stats_path = paths.data.join("stats.json");
    std::fs::write(&stats_path, pyjson::dumps(&stats, Some(1), true)).with_context(|| format!("writing {}", stats_path.display()))?;
    let n = |k: &str| stats[k].as_u64().unwrap_or(0);
    let summary = Summary { books: books.len(), authors: n("authors") as usize, bytes: n("bytes"), tier1: n("tier1") as usize, missing: assembly.missing.len() };
    writeln!(
        out,
        "books {} authors {} size {:.0} MB tier1 {} missing {}",
        summary.books,
        summary.authors,
        summary.bytes as f64 / 1e6,
        summary.tier1,
        summary.missing
    )?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credits(authors: &str, years: &str) -> Credits {
        Credits { title: Some("T".into()), authors: Some(authors.into()), author_years: Some(years.into()), issued: None, others: None, other_years: None, language: None, rights: None }
    }

    #[test]
    fn periods() {
        assert_eq!(period(1000), "Medieval (before 1500)");
        assert_eq!(period(1499), "Medieval (before 1500)");
        assert_eq!(period(1500), "Renaissance (1500–1659)");
        assert_eq!(period(1836), "Romantic Era (1790–1836)");
        assert_eq!(period(1837), "Victorian Era & Later Nineteenth Century (1837–1900)");
        assert_eq!(period(1930), "Early Twentieth Century (1901–1930)");
    }

    #[test]
    fn paths() {
        assert_eq!(book_path("Dickens, Charles", "Great Expectations", None), "books/D/Dickens, Charles/Great Expectations.epub");
        assert_eq!(book_path("Brontë, Charlotte", "Jane Eyre: An Autobiography", None), "books/B/Bronte, Charlotte/Jane Eyre - An Autobiography.epub");
        assert_eq!(book_path("Burke, Edmund", "The Works", Some((3, 2))), "books/B/Burke, Edmund/The Works - Vol 03.epub");
        assert_eq!(book_path("Burke, Edmund", "The Works", Some((3, 1))), "books/B/Burke, Edmund/The Works - Vol 3.epub");
        assert_eq!(book_path("de la Mare, Walter", "Peacock Pie", None), "books/D/de la Mare, Walter/Peacock Pie.epub");
        assert_eq!(book_path("Æsop", "Fables", None), "books/A/AEsop/Fables.epub");
    }

    #[test]
    fn deaths() {
        assert_eq!(death_year("1812-1870"), Some(1870));
        assert_eq!(death_year(" 1812-1870 "), Some(1870));
        assert_eq!(death_year("-384--322"), Some(-322));
        assert_eq!(death_year("-1850"), Some(1850));
        assert_eq!(death_year("1850-"), None);
        assert_eq!(death_year("-"), None);
        assert_eq!(death_year(""), None);
        assert_eq!(death_year("1850--"), None);
        assert_eq!(death_year("c. 1850"), None);
    }

    #[test]
    fn dates_of_the_named_author() {
        let c = credits("Stone, Marcus | Dickens, Charles | Brontë, Anne", "1840-1921 | 1812-1870 | 1820-1849");
        assert_eq!(author_dates("Dickens, Charles", &c).as_deref(), Some("1812–1870"));
        assert_eq!(author_dates("Bronte, Anne", &c).as_deref(), Some("1820–1849"));
        assert_eq!(author_dates("Austen, Jane", &c), None);
        assert_eq!(author_dates("Homer", &credits("Homer", "-751--651")).as_deref(), Some("-751--651"));
        assert_eq!(author_dates("Anon", &credits("Anon", "-")), None);
        assert_eq!(author_dates("Living, A.", &credits("Living, A.", "1900-")).as_deref(), Some("1900–"));
    }

    #[test]
    fn public_domain_needs_every_death() {
        assert_eq!(life_plus_70(&credits("A | B", "1812-1870 | 1840-1921"), false), Some(true));
        assert_eq!(life_plus_70(&credits("A | B", "1812-1870 | 1890-1976"), false), Some(false));
        assert_eq!(life_plus_70(&credits("A", "1900-1955"), false), Some(true));
        assert_eq!(life_plus_70(&credits("A | B", "1812-1870 | 1890-"), false), None);
        assert_eq!(life_plus_70(&credits("", ""), false), None);
        let mut c = credits("Homer", "-750--650");
        (c.others, c.other_years) = (Some("trl:Butler, Samuel | dte:Somebody".into()), Some("1835-1902 | -".into()));
        assert_eq!(life_plus_70(&c, false), Some(true));
        assert_eq!(translators(&c).as_deref(), Some("Samuel Butler"));
        c.other_years = Some("1835-1960 | -".into());
        assert_eq!(life_plus_70(&c, false), Some(false));
        assert_eq!(life_plus_70(&credits("Homer", "-750--650"), true), None);
        c.other_years = Some("1835- | -".into());
        assert_eq!(life_plus_70(&c, false), None);
    }

    #[test]
    fn stats_follow_first_appearance() {
        let mut b: Book = serde_json::from_value(json!({
            "id": 1, "title": "T", "author": "A", "author_sort": "Zed, A", "author_dates": null, "year": 1900, "form": "novel",
            "tradition": "Irish", "period": "P", "tier": 1, "volume": null, "note": "", "language": "en", "path": "books/Z/Zed, A/T.epub",
            "bytes": 10, "sha256": "", "illustrated_build": true, "epub_version": 3, "source_url": "", "gutenberg_page": "",
            "gutenberg_title": "", "public_domain_life_plus_70": null, "fetched": null}))
        .unwrap();
        let mut books = vec![b.clone()];
        b.author_sort = "Abe, B".into();
        b.tradition = "British".into();
        b.tier = 2;
        books.push(b.clone());
        b.tradition = "Irish".into();
        books.push(b);
        let s = stats(&books, &[]);
        assert_eq!(pyjson::dumps(&s["by_tradition"], None, true), r#"{"Irish": 2, "British": 1}"#);
        assert_eq!(pyjson::dumps(&s["top_authors"], None, true), r#"[[2, "Abe, B"], [1, "Zed, A"]]"#);
        assert_eq!((s["books"].as_u64(), s["authors"].as_u64(), s["bytes"].as_u64(), s["tier1"].as_u64()), (Some(3), Some(2), Some(30), Some(1)));
    }
}
