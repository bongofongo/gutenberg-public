//! Standard Ebooks covers: a public-domain painting with the title set over it, dedicated to the
//! public domain. Which of our books have an edition there is worked out from the metadata of its
//! editions; the covers are rendered from the sources in its public GitHub repositories.
use crate::http::{parallel, Fetch, Fetched, Request};
use crate::store::{self, Describe, Stored, Workspace};
use crate::svg;
use crate::text::{norm, surname};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use library_core::covers::CoverRecord;
use library_core::Book;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

pub const SOURCE: &str = "standard-ebooks";
const CACHE_FILE: &str = "se.json";
const SVG_DIR: &str = "se-svg";
const LISTING: &str = "https://standardebooks.org/ebooks";
const WORKERS: usize = 6;

fn re(pattern: &str) -> Regex { Regex::new(pattern).expect("valid pattern") }

static LISTED: LazyLock<Regex> = LazyLock::new(|| re(r#"href="/ebooks/([a-z0-9-]+/[a-z0-9_/-]+)""#));
/// Editions are only fetched, and files only named, for slugs of this plain shape.
static SLUG: LazyLock<Regex> = LazyLock::new(|| re(r"^[a-z0-9-]+(/[a-z0-9_-]+)+$"));
static PG_SOURCE: LazyLock<Regex> = LazyLock::new(|| re(r"<dc:source>https?://www\.gutenberg\.org/ebooks/(\d+)"));
static TITLE: LazyLock<Regex> = LazyLock::new(|| re(r"<dc:title[^>]*>([^<]+)"));
static CREATOR: LazyLock<Regex> = LazyLock::new(|| re(r"<dc:creator[^>]*>([^<]+)"));

/// What an edition's package file says about it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Edition {
    /// The Project Gutenberg ebooks it was made from.
    pub pg: Vec<u32>,
    pub title: String,
    pub author: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Cache {
    /// Every edition, as `author/title[/translator...]`. Listed once; delete the key to list again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slugs: Option<Vec<String>>,
    /// Edition -> its metadata, or null where there was none to read.
    #[serde(default)]
    opf: IndexMap<String, Option<Edition>>,
}

/// The editions linked from one page of the catalogue, in page order, without repeats.
/// Download and text links are never followed (the site asks automated agents not to).
pub fn listed(html: &str) -> Vec<String> {
    let mut slugs: Vec<String> = Vec::new();
    for c in LISTED.captures_iter(html) {
        let slug = &c[1];
        if !slug.contains("/downloads") && !slug.contains("/text") && !slugs.iter().any(|s| s == slug) { slugs.push(slug.to_string()); }
    }
    slugs
}

/// An edition's repository on GitHub is named after it.
fn repository(slug: &str) -> String { slug.replace('/', "_") }

/// Where a file of an edition's source is served from. Only the public repositories are read.
pub fn raw_url(slug: &str, path: &str) -> String { format!("https://raw.githubusercontent.com/standardebooks/{}/master/{path}", repository(slug)) }

/// Read title, author and Project Gutenberg sources out of a package file.
pub fn edition(opf: &str) -> Edition {
    let first = |re: &Regex| re.captures(opf).map(|c| c[1].to_string()).unwrap_or_default();
    Edition { pg: PG_SOURCE.captures_iter(opf).filter_map(|c| c[1].parse().ok()).collect(), title: first(&TITLE), author: first(&CREATOR) }
}

/// Which of our books have an edition: book id -> edition. An edition is ours when it names our
/// Project Gutenberg ebook as a source (and, where it names several, the titles agree too), or when
/// normalised title and author's surname are the same.
pub fn matches(books: &[Book], editions: &IndexMap<String, Option<Edition>>) -> BTreeMap<u32, String> {
    let by_id: HashMap<u32, &Book> = books.iter().map(|b| (b.id, b)).collect();
    let mut by_title_author: HashMap<(String, String), Vec<&Book>> = HashMap::new();
    for b in books { by_title_author.entry((norm(&b.title), surname(&b.author_sort))).or_default().push(b); }
    let mut matched = BTreeMap::new();
    for (slug, edition) in editions {
        let Some(e) = edition else { continue };
        let title = norm(&e.title);
        let author = norm(&e.author).split(' ').next_back().unwrap_or("").to_string();
        let mut hits: Vec<&Book> = e.pg.iter().filter_map(|i| by_id.get(i).copied()).collect();
        if e.pg.len() > 1 {
            hits.retain(|b| { let ours = norm(&b.title); ours == title || ours.contains(&title) || title.contains(&ours) });
        }
        for b in by_title_author.get(&(title, author)).into_iter().flatten() {
            if !hits.iter().any(|h| h.id == b.id) { hits.push(b); }
        }
        for b in hits { matched.entry(b.id).or_insert_with(|| slug.clone()); }
    }
    matched
}

fn list_editions(http: &dyn Fetch) -> Vec<String> {
    let mut slugs: Vec<String> = Vec::new();
    for page in 1.. {
        let html = http.fetch(&Request::new(&format!("{LISTING}?page={page}&per-page=48"))).text().unwrap_or_default();
        let new: Vec<String> = listed(&html).into_iter().filter(|s| !slugs.contains(s)).collect();
        if new.is_empty() { break; }
        slugs.extend(new);
        http.pause(Duration::from_secs(2));
    }
    slugs
}

fn describe(id: u32, slug: &str, title: &str) -> Describe<'static> {
    Describe {
        id, key: SOURCE.into(), source: SOURCE, kind: "designed", license: "CC0".into(),
        credit: "Standard Ebooks; cover art from a public-domain painting".into(),
        source_url: format!("https://standardebooks.org/ebooks/{slug}"), note: format!("Standard Ebooks cover: {title}"), detail: None,
    }
}

/// Put a rendered cover in place for a book. A render is normally stored byte for byte. One too
/// large for that is re-encoded, and if it was indexed before, it stays as it was encoded then.
fn place(img_dir: &Path, rendered: &[u8], book: &Book, existing: Option<&CoverRecord>) -> Result<Option<Stored>> {
    let Some(prepared) = store::prepare(rendered, true) else { return Ok(None) };
    let rel = format!("{}/{SOURCE}", book.stem());
    if let Some(r) = existing.filter(|r| !prepared.kept && r.file.starts_with(&format!("{rel}."))) {
        if std::fs::metadata(img_dir.join(&r.file)).is_ok_and(|m| m.len() == r.bytes) { return Ok(Some(Stored::of(r))); }
    }
    prepared.save(img_dir, &rel).map(Some)
}

/// Rebuild `standard-ebooks.jsonl`, fetching and rendering whatever is not yet in the working folder.
pub fn run(ws: &Workspace, http: &dyn Fetch) -> Result<()> {
    let cache_path = ws.work.join(CACHE_FILE);
    let mut cache: Cache = store::load_cache(&cache_path)?;
    if cache.slugs.is_none() {
        let slugs = list_editions(http);
        if slugs.is_empty() { anyhow::bail!("could not list the Standard Ebooks catalogue"); }
        cache.slugs = Some(slugs);
        store::save_cache(&cache_path, &cache)?;
    }
    let slugs = cache.slugs.clone().unwrap_or_default();
    println!("{} Standard Ebooks titles", slugs.len());

    let todo: Vec<&String> = slugs.iter().filter(|s| SLUG.is_match(s) && !cache.opf.contains_key(*s)).collect();
    for chunk in todo.chunks(200) {
        let fetched = parallel(chunk, WORKERS, |slug| http.fetch(&Request::new(&raw_url(slug, "src/epub/content.opf"))));
        for (slug, answer) in chunk.iter().zip(fetched) {
            // an edition without a readable package file is remembered as such; no answer at all is asked again next time
            match answer {
                Fetched::Body(b) => { cache.opf.insert(slug.to_string(), Some(edition(&String::from_utf8_lossy(&b)))); }
                Fetched::NotFound => { cache.opf.insert(slug.to_string(), None); }
                Fetched::Failed => {}
            }
        }
        store::save_cache(&cache_path, &cache)?;
    }

    let books = ws.lib.books()?;
    let by_id: HashMap<u32, &Book> = books.iter().map(|b| (b.id, b)).collect();
    let matched = matches(&books, &cache.opf);
    println!("{} of our books have a Standard Ebooks edition", matched.len());

    let svg_dir = ws.work.join(SVG_DIR);
    std::fs::create_dir_all(&svg_dir).with_context(|| format!("creating {}", svg_dir.display()))?;
    let wanted: Vec<&String> = matched.values().collect::<BTreeSet<_>>().into_iter().filter(|s| SLUG.is_match(s)).collect();
    let missing: Vec<&String> = wanted.iter().copied().filter(|s| !svg_dir.join(repository(s) + ".svg").exists()).collect();
    let fetched = parallel(&missing, WORKERS, |slug| -> Result<()> {
        match http.fetch(&Request::new(&raw_url(slug, "src/epub/images/cover.svg"))).body() {
            Some(svg) => store::write_file(&svg_dir.join(repository(slug) + ".svg"), &svg),
            None => Ok(()),
        }
    });
    fetched.into_iter().collect::<Result<Vec<()>>>()?;

    let mut sources: Vec<String> = std::fs::read_dir(&svg_dir)?.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".svg").map(str::to_string)).filter(|stem| !svg_dir.join(format!("{stem}.jpg")).exists()).collect();
    sources.sort();
    let rendered = parallel(&sources, std::thread::available_parallelism().map_or(2, |n| n.get()), |stem| -> Result<bool> {
        let svg = std::fs::read(svg_dir.join(format!("{stem}.svg")))?;
        match svg::render_cover(&svg) {
            Ok(jpeg) => store::write_file(&svg_dir.join(format!("{stem}.jpg")), &jpeg).map(|_| true),
            Err(e) => { eprintln!("failed {stem}.svg: {e:#}"); Ok(false) }
        }
    });
    if !sources.is_empty() {
        let done = rendered.into_iter().collect::<Result<Vec<bool>>>()?.into_iter().filter(|ok| *ok).count();
        println!("rendered {done} of {}", sources.len());
    }

    let existing: HashMap<u32, CoverRecord> = store::read_index(&ws.index_file(SOURCE))?.into_iter().map(|r| (r.id, r)).collect();
    let mut records = Vec::new();
    for (id, slug) in &matched {
        let (Some(book), Some(Some(edition)), true) = (by_id.get(id), cache.opf.get(slug), SLUG.is_match(slug)) else { continue };
        let Ok(rendered) = std::fs::read(svg_dir.join(repository(slug) + ".jpg")) else { continue };
        let known = existing.get(id).filter(|r| r.source_url.ends_with(&format!("/ebooks/{slug}")));
        if let Some(stored) = place(&ws.img(), &rendered, book, known)? {
            records.push(stored.record(describe(*id, slug, &edition.title)));
        }
    }
    store::write_index(&ws.index, SOURCE, records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub fn book(id: u32, title: &str, author_sort: &str) -> Book {
        let folder = author_sort.replace('.', "");
        serde_json::from_value(json!({
            "id": id, "title": title, "author": author_sort, "author_sort": author_sort, "author_dates": "", "year": 1900, "form": "novel",
            "tradition": "British", "period": "", "tier": 1, "volume": null, "note": "", "language": "en",
            "path": format!("books/{}/{folder}/{title}.epub", &folder[..1]), "bytes": 1, "sha256": "00", "illustrated_build": false, "epub_version": 3,
            "source_url": "", "gutenberg_page": format!("https://www.gutenberg.org/ebooks/{id}"), "gutenberg_title": title,
            "public_domain_life_plus_70": true, "fetched": "2026-01-01"
        })).unwrap()
    }

    #[test]
    fn listing_skips_downloads_and_repeats() {
        let html = r#"<a href="/ebooks/jane-austen/emma">Emma</a> <a href="/ebooks/jane-austen/emma">again</a>
            <a href="/ebooks/jane-austen/emma/downloads/emma.epub">get</a> <a href="/ebooks/jane-austen/emma/text/single-page">read</a>
            <a href="/ebooks/homer/the-iliad/william-cullen-bryant">Iliad</a> <a href="/ebooks/jane-austen">author</a> <a href="/ebooks/Bad/Slug">x</a>"#;
        assert_eq!(listed(html), vec!["jane-austen/emma", "homer/the-iliad/william-cullen-bryant"]);
    }

    #[test]
    fn sources_come_from_the_public_repositories() {
        assert_eq!(raw_url("homer/the-iliad/william-cullen-bryant", "src/epub/images/cover.svg"),
                   "https://raw.githubusercontent.com/standardebooks/homer_the-iliad_william-cullen-bryant/master/src/epub/images/cover.svg");
        assert!(SLUG.is_match("jane-austen/emma") && !SLUG.is_match("../etc") && !SLUG.is_match("a/b/../c") && !SLUG.is_match("jane-austen"));
    }

    #[test]
    fn package_files_are_read() {
        let opf = r#"<dc:title id="title">Emma</dc:title><dc:creator id="author">Jane Austen</dc:creator>
            <dc:source>https://www.gutenberg.org/ebooks/158</dc:source><dc:source>https://archive.org/details/x</dc:source><dc:source>http://www.gutenberg.org/ebooks/19839</dc:source>"#;
        assert_eq!(edition(opf), Edition { pg: vec![158, 19839], title: "Emma".into(), author: "Jane Austen".into() });
        assert_eq!(edition("<package/>"), Edition { pg: vec![], title: String::new(), author: String::new() });
    }

    #[test]
    fn editions_match_by_source_or_by_title_and_author() {
        let books = vec![book(158, "Emma", "Austen, Jane"), book(1342, "Pride and Prejudice", "Austen, Jane"), book(7, "Poems", "Keats, John"),
                         book(8, "Endymion", "Keats, John"), book(9, "Emma", "Other, Someone")];
        let e = |pg: &[u32], title: &str, author: &str| Some(Edition { pg: pg.to_vec(), title: title.into(), author: author.into() });
        let mut editions = IndexMap::new();
        editions.insert("jane-austen/emma".to_string(), e(&[158], "Emma", "Jane Austen"));
        editions.insert("jane-austen/emma-again".to_string(), e(&[158], "Emma", "Jane Austen"));
        editions.insert("jane-austen/pride-and-prejudice".to_string(), e(&[42671], "Pride & Prejudice", "Jane Austen"));
        // made from several ebooks: only those whose titles agree
        editions.insert("john-keats/poetry".to_string(), e(&[7, 8], "Poems", "John Keats"));
        editions.insert("nobody/nothing".to_string(), None);
        let m = matches(&books, &editions);
        assert_eq!(m.get(&158).map(String::as_str), Some("jane-austen/emma"));           // the first edition wins
        assert_eq!(m.get(&1342).map(String::as_str), Some("jane-austen/pride-and-prejudice"));
        assert_eq!(m.get(&7).map(String::as_str), Some("john-keats/poetry"));
        assert_eq!(m.get(&8), None);
        assert_eq!(m.get(&9), None);
    }
}
