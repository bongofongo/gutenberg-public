//! Curated collections: hand-picked reading lists stored as `collections/*.jsonl`.
//!
//! Each line of a `.jsonl` file is one collection:
//!
//! ```json
//! {"slug": "dickens-essentials", "group": "Authors", "title": "Charles Dickens: the essentials",
//!  "description": "One or two sentences on what the list is and who it is for.",
//!  "books": [[1400, "Start here: the most tightly plotted of the novels."], [98, ""]]}
//! ```
//!
//! A book is `[Project Gutenberg id, note]`. For a multi-volume work list any one volume; all
//! volumes are included. To take one volume of a set on its own, add a third element:
//! `[15679, "note", "single"]`.
use crate::py::{self, quote};
use crate::Out;
use anyhow::{bail, Context, Result};
use library_core::lists::Collection;
use library_core::{pyjson, Book};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Groups shown first on the collections page, in this order; other groups follow in the order
/// they first appear, and `Authors` comes last, sorted by name.
const LEADING_GROUPS: [&str; 6] = ["Start here", "Periods and movements", "American literature", "World literature", "Forms", "Genres and themes"];
const AUTHORS_GROUP: &str = "Authors";

/// The `*.jsonl` files of a folder, in name order.
pub fn collection_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".jsonl") && !n.starts_with('.')))
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    files
}

/// Every non-blank line of a file as JSON, with its line number.
fn read_lines(file: &Path) -> Result<Vec<(usize, Value)>> {
    let text = std::fs::read_to_string(file).with_context(|| file.display().to_string())?;
    let mut out = Vec::new();
    for (ln, line) in py::lines(&text) {
        let line = py::strip(line);
        if !line.is_empty() {
            out.push((ln, serde_json::from_str(line).with_context(|| format!("{} line {ln}", file.display()))?));
        }
    }
    Ok(out)
}

/// Every collection in a folder's `*.jsonl` files, in file and line order.
pub fn load_collections(dir: &Path) -> Result<Vec<Collection>> {
    let mut out = Vec::new();
    for file in collection_files(dir) {
        for (ln, v) in read_lines(&file)? {
            out.push(serde_json::from_value(v).with_context(|| format!("{} line {ln}", file.display()))?);
        }
    }
    Ok(out)
}

/// The books of a collection with the note each was listed with, in list order. A volume of a
/// multi-volume work brings the other volumes with it (under the same note) unless it is marked
/// `single`; ids that are not among `books` are skipped.
pub fn expand<'a>(c: &'a Collection, books: &'a [Book]) -> Vec<(&'a Book, &'a str)> {
    let by_id: HashMap<u32, &Book> = books.iter().map(|b| (b.id, b)).collect();
    let in_set = |b: &Book| b.volume.is_some_and(|v| v != 0);
    let mut sets: HashMap<(&str, &str), Vec<&Book>> = HashMap::new();
    for b in books.iter().filter(|b| in_set(b)) {
        sets.entry((b.author_sort.as_str(), b.title.as_str())).or_default().push(b);
    }
    for volumes in sets.values_mut() {
        volumes.sort_by_key(|b| b.volume);
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for item in &c.books {
        let Some(&b) = by_id.get(&item.id) else { continue };
        let alone = [b];
        let group: &[&Book] = if in_set(b) && !item.single { &sets[&(b.author_sort.as_str(), b.title.as_str())] } else { &alone };
        for &x in group {
            if seen.insert(x.id) {
                out.push((x, item.note.as_str()));
            }
        }
    }
    out
}

/// What [`write_collections`] wrote.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Built {
    pub collections: usize,
    pub groups: usize,
}

/// Write the collection pages under `out_root/collections` for these collections, resolved
/// against these books: `lists/<slug>.md` for each (replacing every page already there),
/// `collections.json` and `README.md`.
pub fn write_collections(out_root: &Path, books: &[Book], collections: &[Collection]) -> Result<Built> {
    let dir = out_root.join("collections");
    let lists = dir.join("lists");
    if let Ok(entries) = std::fs::read_dir(&lists) {
        for entry in entries {
            let path = entry?.path();
            if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".md") && !n.starts_with('.')) {
                std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
            }
        }
    }
    std::fs::create_dir_all(&lists).with_context(|| format!("creating {}", lists.display()))?;
    let megabytes = |size: u64| format!("{:.0} MB", size as f64 / 1e6);

    let mut groups: Vec<(&str, Vec<(&Collection, usize, u64)>)> = Vec::new();
    let mut index = Vec::new();
    for c in collections {
        let picked = expand(c, books);
        let size: u64 = picked.iter().map(|(b, _)| b.bytes).sum();
        let mut page = vec![
            format!("# {}", c.title),
            String::new(),
            c.description.clone(),
            String::new(),
            format!("{} books, {}. Fetch just these with `./library get {}`.", picked.len(), megabytes(size), c.slug),
            String::new(),
        ];
        for (b, note) in &picked {
            let title = match b.volume {
                Some(v) if v != 0 => format!("{}, vol. {v}", b.title),
                _ => b.title.clone(),
            };
            let note = if note.is_empty() { String::new() } else { format!(" — {note}") };
            page.push(format!("- {} — [{title}](../../{}) ({}){note}", b.author, quote(&b.path), b.when()));
        }
        let path = lists.join(format!("{}.md", c.slug));
        std::fs::write(&path, page.join("\n") + "\n").with_context(|| format!("writing {}", path.display()))?;
        match groups.iter_mut().find(|(g, _)| *g == c.group) {
            Some((_, rows)) => rows.push((c, picked.len(), size)),
            None => groups.push((c.group.as_str(), vec![(c, picked.len(), size)])),
        }
        index.push(json!({"slug": c.slug, "group": c.group, "title": c.title, "description": c.description,
                          "ids": picked.iter().map(|(b, _)| b.id).collect::<Vec<_>>(), "bytes": size}));
    }
    let path = dir.join("collections.json");
    std::fs::write(&path, pyjson::dumps(&json!({"collections": index}), Some(1), false)).with_context(|| format!("writing {}", path.display()))?;

    let has = |name: &str| groups.iter().any(|(g, _)| *g == name);
    let mut order: Vec<&str> = LEADING_GROUPS.into_iter().filter(|g| has(g)).collect();
    order.extend(groups.iter().map(|(g, _)| *g).filter(|g| !LEADING_GROUPS.contains(g) && *g != AUTHORS_GROUP));
    if has(AUTHORS_GROUP) {
        order.push(AUTHORS_GROUP);
    }
    let mut readme = vec![
        "# Collections".to_string(),
        String::new(),
        format!("Hand-picked reading lists drawn from the library, so you can take a shelf instead of the whole building. {} lists.", collections.len()),
        String::new(),
        "From a sparse clone (see the main README), `./library get <name>` downloads just that list; `./library export <name> --to <folder>` copies it somewhere, such as an e-reader.".to_string(),
        String::new(),
    ];
    for g in order {
        readme.extend([format!("## {g}"), String::new(), "| Collection | Books | Size | What it is |".to_string(), "|---|---|---|---|".to_string()]);
        let mut rows = groups.iter().find(|(name, _)| *name == g).map(|(_, rows)| rows.clone()).unwrap_or_default();
        if g == AUTHORS_GROUP {
            rows.sort_by(|a, b| a.0.slug.cmp(&b.0.slug));
        }
        for (c, n, size) in rows {
            readme.push(format!("| [`{slug}`](lists/{slug}.md) | {n} | {} | **{}.** {} |", megabytes(size), c.title, c.description, slug = c.slug));
        }
        readme.push(String::new());
    }
    let path = dir.join("README.md");
    std::fs::write(&path, readme.join("\n")).with_context(|| format!("writing {}", path.display()))?;
    Ok(Built { collections: collections.len(), groups: groups.len() })
}

/// What a collection file is checked against: the id, author, title, year and tier of every
/// book in the library, from the catalog (or, before the first build, the merged selection).
pub struct Meta {
    rows: HashMap<i64, Value>,
}

impl Meta {
    /// Read `$GL_META` if set, else `catalog.json`, else `data/merged.json`.
    pub fn load(root: &Path, data: &Path) -> Result<Self> {
        let candidates = [std::env::var_os("GL_META").map(PathBuf::from), Some(root.join("catalog.json")), Some(data.join("merged.json"))];
        for path in candidates.into_iter().flatten() {
            if !path.exists() {
                continue;
            }
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            let doc: Value = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
            let rows = match doc {
                Value::Object(mut m) => m.remove("books").unwrap_or_default(),
                list => list,
            };
            let Value::Array(rows) = rows else { bail!("{} holds no list of books", path.display()) };
            let id = |b: &Value| py::int(b.get("id")).filter(|n| *n != 0).or_else(|| py::int(b.get("pg_id")));
            return Ok(Meta { rows: rows.into_iter().filter_map(|b| id(&b).map(|i| (i, b))).collect() });
        }
        bail!("no catalog.json found")
    }
    fn get(&self, id: i64) -> Option<&Value> {
        self.rows.get(&id)
    }
}

/// A book entry of a collection, if it is well formed: `[id, "note"]` or `[id, "note", "single"]`.
fn book_entry(item: &Value) -> Option<(i64, &str)> {
    let parts = item.as_array()?;
    let ok = matches!(parts.len(), 2 | 3) && parts.get(2).is_none_or(|flag| flag == "single");
    let id = match &parts[..] {
        [Value::Bool(b), ..] => Some(i64::from(*b)),
        [n, ..] => py::int(Some(n)),
        [] => None,
    };
    match (ok, id, parts.get(1).and_then(Value::as_str)) {
        (true, Some(id), Some(note)) => Some((id, note)),
        _ => None,
    }
}

/// Validate a collection file and print its lists for proofreading: each collection's heading,
/// its books with author, title, year and tier, every problem found, and a final count.
/// Returns the number of problems.
pub fn check(file: &Path, meta: &Meta, out: Out) -> Result<usize> {
    let slug_form = Regex::new(r"^[a-z0-9]+(-[a-z0-9]+)*$").expect("a valid pattern");
    let cols = match read_lines(file) {
        Ok(cols) => cols,
        Err(e) => bail!("bad JSON: {e:#}"),
    };
    let mut errs = 0;
    let mut slugs: HashSet<String> = HashSet::new();
    for (ln, c) in &cols {
        if !c.is_object() {
            bail!("bad JSON: line {ln} is not a collection");
        }
        let slug = c.get("slug");
        let place = format!("line {ln} ({})", py::display(slug));
        let mut problem = |out: &mut dyn std::io::Write, msg: String| -> Result<()> {
            errs += 1;
            Ok(writeln!(out, "{place}: {msg}")?)
        };
        for k in ["slug", "group", "title", "description", "books"] {
            if py::falsy(c.get(k)) {
                problem(out, format!("missing {k}"))?;
            }
        }
        if !slug.and_then(Value::as_str).is_some_and(|s| slug_form.is_match(s)) {
            problem(out, "slug must be lower-case-with-hyphens".to_string())?;
        }
        if !slugs.insert(py::display(slug)) {
            problem(out, "duplicate slug".to_string())?;
        }
        let no_books = Vec::new();
        let (books, malformed) = match c.get("books") {
            None => (&no_books, None),
            Some(Value::Array(a)) => (a, None),
            Some(other) => (&no_books, Some(other)),
        };
        writeln!(out, "\n== {} | {} | {} books\n   {}", py::display(slug), py::display(c.get("title")), books.len(), py::display(c.get("description")))?;
        let entry_form = "each book must be [id, \"note\"] or [id, \"note\", \"single\"]";
        if let Some(other) = malformed {
            problem(out, format!("{entry_form}: {}", py::repr(other)))?;
        }
        let mut ids = HashSet::new();
        for item in books {
            let Some((id, note)) = book_entry(item) else {
                problem(out, format!("{entry_form}: {}", py::repr(item)))?;
                continue;
            };
            if !ids.insert(id) {
                problem(out, format!("id {id} listed twice"))?;
            }
            let Some(b) = meta.get(id) else {
                problem(out, format!("id {id} is not in the library"))?;
                continue;
            };
            if note.chars().count() > 160 {
                problem(out, format!("note for {id} is over 160 characters"))?;
            }
            let text = |k: &str| b.get(k).map(|v| py::display(Some(v))).unwrap_or_default();
            let note = if note.is_empty() { String::new() } else { format!("| {note}") };
            writeln!(out, "   {id:>6}  {:<28.28} {:<44.44} {} t{} {note}", text("author_sort"), text("title"), text("year"), text("tier"))?;
        }
    }
    writeln!(out, "\n-- {} collections, {errs} problems", cols.len())?;
    Ok(errs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(id: u32, title: &str, volume: Option<u32>) -> Book {
        serde_json::from_value(json!({
            "id": id, "title": title, "author": "A. Author", "author_sort": "Author, A.", "author_dates": null, "year": 1900,
            "form": "novel", "tradition": "British", "period": "P", "tier": 1, "volume": volume, "note": "", "language": "en",
            "path": format!("books/A/Author, A/{title}{}.epub", volume.map(|v| format!(" - Vol {v}")).unwrap_or_default()),
            "bytes": 1_000_000, "sha256": "", "illustrated_build": true, "epub_version": 3, "source_url": "", "gutenberg_page": "",
            "gutenberg_title": "", "public_domain_life_plus_70": true, "fetched": "2026-12-27"}))
        .unwrap()
    }

    fn collection(books: Value) -> Collection {
        serde_json::from_value(json!({"slug": "s", "group": "G", "title": "T", "description": "D", "books": books})).unwrap()
    }

    #[test]
    fn expands_sets_once_and_in_volume_order() {
        let books = [book(1, "Single", None), book(12, "Works", Some(2)), book(11, "Works", Some(1)), book(13, "Works", Some(3))];
        let ids = |c: &Collection| expand(c, &books).into_iter().map(|(b, note)| (b.id, note.to_string())).collect::<Vec<_>>();
        let n = |id: u32, note: &str| (id, note.to_string());
        assert_eq!(ids(&collection(json!([[12, "the set"], [1, ""], [13, "again"]]))), [n(11, "the set"), n(12, "the set"), n(13, "the set"), n(1, "")]);
        assert_eq!(ids(&collection(json!([[13, "just this", "single"], [404, "gone"], [1, "x"]]))), [n(13, "just this"), n(1, "x")]);
        assert_eq!(ids(&collection(json!([[13, "one", "single"], [11, "rest"]]))), [n(13, "one"), n(11, "rest"), n(12, "rest")]);
    }

    #[test]
    fn recognises_book_entries() {
        assert_eq!(book_entry(&json!([5, "note"])), Some((5, "note")));
        assert_eq!(book_entry(&json!([5, "", "single"])), Some((5, "")));
        assert_eq!(book_entry(&json!([5, "", "double"])), None);
        assert_eq!(book_entry(&json!([5])), None);
        assert_eq!(book_entry(&json!(["5", "note"])), None);
        assert_eq!(book_entry(&json!([5.5, "note"])), None);
        assert_eq!(book_entry(&json!([5, 6])), None);
        assert_eq!(book_entry(&json!(5)), None);
    }
}
