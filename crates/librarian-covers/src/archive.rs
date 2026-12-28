//! Bindings and title pages of early editions scanned by the Internet Archive.
//!
//! For each title, up to two pre-1931 scans whose title matches are looked up, then who scanned
//! them, then the first leaf (`cover`) and the title page of those whose scan can be trusted.
//! Everything learned is kept in `archive.json` in the working folder, so a run only asks for what
//! it does not know yet, and a run with nothing new to learn needs no network at all.
use crate::http::{parallel, Fetch, Fetched, Request};
use crate::imaging;
use crate::store::{self, Describe, Pruning, Stored, Workspace};
use crate::text::{head, norm, quote, surname};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use library_core::covers::{CoverRecord, DECORATED};
use library_core::Book;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

pub const SOURCE: &str = "internet-archive";
const CACHE_FILE: &str = "archive.json";
/// Scans are taken from editions dated up to the end of 1930.
const DATES: &str = "[1500-01-01 TO 1930-12-31]";
const EDITIONS_PER_TITLE: usize = 2;
/// The two leaves asked of each scan, in the order they are considered.
const LEAVES: [&str; 2] = ["cover", "title"];
/// Contributors that are not libraries digitising their own copies.
const NOT_LIBRARIES: [&str; 5] = ["Universal Digital Library", "hst", "Nick Hodson", "Moulin Digital Editions", "Pal-imp-sest"];

/// One scanned edition found for a title.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Edition {
    /// The Internet Archive identifier.
    pub id: String,
    pub year: String,
    pub publisher: String,
}

/// What the Internet Archive records about a scan: `scanner`, `contributor`, `sponsor`.
pub type Meta = IndexMap<String, Value>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Cache {
    /// `title|surname` -> the editions found for it.
    #[serde(default)]
    search: IndexMap<String, Vec<Edition>>,
    /// `identifier/leaf` -> the image as stored, or null where there is none worth keeping.
    #[serde(default)]
    img: IndexMap<String, Option<Stored>>,
    /// Identifier -> who scanned it.
    #[serde(default)]
    meta: IndexMap<String, Meta>,
    /// Stored binding -> its detail score.
    #[serde(default)]
    detail: IndexMap<String, f64>,
}

/// Books are looked up together when they share a title and an author's surname (volumes of one work).
type Key = (String, String);

fn cache_key(key: &Key) -> String { format!("{}|{}", key.0, key.1) }

/// The title and surname a book is looked up by. Anonymous and collective works go by title alone.
pub fn group_key(book: &Book) -> Key {
    let anonymous = book.author_sort.starts_with("Anonymous") || book.author_sort.starts_with("Various");
    (norm(&book.title), if anonymous { String::new() } else { surname(&book.author_sort) })
}

/// A value from the Archive's search as text. Fields come as a string, a number or a list of either;
/// of a list the first counts.
fn text(v: &Value) -> String {
    match v {
        Value::Array(a) => a.first().map(text).unwrap_or_default(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.as_f64() != Some(0.0) => n.to_string(),
        _ => String::new(),
    }
}

/// The first of a list, or the value itself; nothing becomes the empty string.
fn first(v: &Value) -> Value {
    match v {
        Value::Array(a) => a.first().cloned().unwrap_or_else(|| Value::String(String::new())),
        Value::Null | Value::Bool(false) => Value::String(String::new()),
        Value::String(s) if s.is_empty() => Value::String(String::new()),
        other => other.clone(),
    }
}

/// True for a library's own digitisation of its copy. Left out: Google scans (the first leaf is
/// Google's notice and the pages are bitonal), private uploads (any picture may have been added),
/// and books the Internet Archive scanned itself, which are often later reprints filed under the
/// first edition's date, so neither their binding nor their title page is of the period.
pub fn provenance(meta: &Meta) -> bool {
    let field = |name: &str| meta.get(name).map(text).unwrap_or_default();
    let (scanner, who) = (field("scanner"), field("contributor"));
    !scanner.is_empty() && scanner != "google" && !scanner.contains("Uploader") && !scanner.contains("Python")
        && !who.is_empty() && who != "Internet Archive" && !NOT_LIBRARIES.contains(&who.as_str())
}

/// The cover key of an edition's leaf: `archive-1-cover`, `archive-2-title`, ...
pub fn key(nth: usize, leaf: &str) -> String { format!("archive-{nth}-{leaf}") }

/// Identifiers are put into URLs, so only plain ones are used.
fn plain(identifier: &str) -> bool {
    !identifier.is_empty() && identifier.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

pub fn search_url(query: &str, fields: &[&str], rows: usize) -> String {
    let fields: String = fields.iter().map(|f| format!("&fl%5B%5D={f}")).collect();
    format!("https://archive.org/advancedsearch.php?q={}{fields}&rows={rows}&output=json&sort%5B%5D=downloads+desc", quote(query))
}

/// The search that finds editions of a title.
pub fn editions_query(key: &Key) -> String {
    let creator = if key.1.is_empty() { String::new() } else { format!(" AND creator:({})", key.1) };
    format!("title:(\"{}\"){creator} AND mediatype:texts AND date:{DATES}", key.0)
}

pub fn leaf_url(identifier: &str, leaf: &str) -> String { format!("https://archive.org/download/{identifier}/page/{leaf}_w700.jpg") }

/// Run a search; `None` when there was no usable answer.
fn query(http: &dyn Fetch, q: &str, fields: &[&str], rows: usize) -> Option<Vec<Value>> {
    let answer = http.fetch(&Request::new(&search_url(q, fields, rows)).timeout(90)).text()?;
    let v: Value = serde_json::from_str(&answer).ok()?;
    v["response"]["docs"].as_array().cloned()
}

/// Of the scans a search returned, the first two whose title is ours, or ours followed by more words.
pub fn matching_editions(docs: &[Value], title: &str) -> Vec<Edition> {
    docs.iter().filter(|d| { let t = norm(&text(&d["title"])); t == title || t.starts_with(&format!("{title} ")) })
        .filter_map(|d| Some(Edition { id: d["identifier"].as_str()?.to_string(), year: head(&text(&d["date"]), 4), publisher: head(&text(&d["publisher"]), 60) }))
        .take(EDITIONS_PER_TITLE).collect()
}

/// The note that says what a picture is: `Binding of the 1903 edition, New York : Century`.
pub fn note(leaf: &str, edition: &Edition) -> String {
    let what = if leaf == "cover" { "Binding" } else { "Title page" };
    let year = if edition.year.is_empty() { "early" } else { &edition.year };
    let publisher = if edition.publisher.is_empty() { String::new() } else { format!(", {}", edition.publisher) };
    format!("{what} of the {year} edition{publisher}").trim().to_string()
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Every book, not only those in a collection or in tier 1.
    pub everything: bool,
    pub pruning: Pruning,
}

/// The books a run covers.
fn selected(ws: &Workspace, everything: bool) -> Result<Vec<Book>> {
    let mut books = ws.lib.books()?;
    if !everything {
        let path = ws.lib.path("collections/collections.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?)?;
        let mut keep: HashSet<u64> = v["collections"].as_array().into_iter().flatten().flat_map(|c| c["ids"].as_array().into_iter().flatten()).filter_map(Value::as_u64).collect();
        keep.extend(books.iter().filter(|b| b.tier == 1).map(|b| b.id as u64));
        books.retain(|b| keep.contains(&(b.id as u64)));
    }
    Ok(books)
}

/// Step 1: for titles not looked up yet, up to two pre-1931 scans whose title matches.
fn find_editions(cache: &mut Cache, cache_path: &Path, keys: &[&Key], http: &dyn Fetch) -> Result<()> {
    let todo: Vec<&Key> = keys.iter().copied().filter(|k| !cache.search.contains_key(&cache_key(k)) && k.0.chars().count() >= 3).collect();
    for (n, chunk) in todo.chunks(100).enumerate() {
        println!("search {}/{}", n * 100, todo.len());
        let found = parallel(chunk, 5, |key| {
            let docs = query(http, &editions_query(key), &["identifier", "title", "date", "publisher"], 8)?;
            http.pause(Duration::from_millis(400));
            Some(matching_editions(&docs, &key.0))
        });
        for (key, editions) in chunk.iter().zip(found) {
            if let Some(editions) = editions { cache.search.insert(cache_key(key), editions); }
        }
        store::save_cache(cache_path, cache)?;
    }
    Ok(())
}

/// Step 2: who scanned each edition.
fn describe_editions(cache: &mut Cache, cache_path: &Path, http: &dyn Fetch) -> Result<()> {
    let todo: Vec<String> = cache.search.values().flatten().map(|e| &e.id).filter(|id| plain(id) && !cache.meta.contains_key(*id))
        .collect::<BTreeSet<_>>().into_iter().cloned().collect();
    let chunks: Vec<&[String]> = todo.chunks(40).collect();
    let described = parallel(&chunks, 3, |chunk| {
        let ids = chunk.iter().map(|i| format!("\"{i}\"")).collect::<Vec<_>>().join(" OR ");
        let docs = query(http, &format!("identifier:({ids})"), &["identifier", "scanner", "contributor", "sponsor"], 100);
        http.pause(Duration::from_millis(500));
        docs
    });
    for (chunk, docs) in chunks.iter().zip(described) {
        let Some(docs) = docs else { continue };
        let mut got: HashMap<String, Meta> = docs.iter().filter_map(|d| {
            let fields = d.as_object()?;
            Some((fields.get("identifier")?.as_str()?.to_string(), fields.iter().filter(|(k, _)| *k != "identifier").map(|(k, v)| (k.clone(), first(v))).collect()))
        }).collect();
        for id in *chunk { cache.meta.insert(id.clone(), got.remove(id).unwrap_or_default()); }
    }
    if !todo.is_empty() { store::save_cache(cache_path, cache)?; }
    Ok(())
}

/// A leaf to download and where it will be stored.
struct Wanted {
    cache_key: String,
    url: String,
    rel: String,
}

/// Step 3a: download the leaves not asked for yet, from editions whose scan can be trusted.
fn fetch_leaves(cache: &mut Cache, cache_path: &Path, groups: &BTreeMap<Key, Vec<&Book>>, img_dir: &Path, http: &dyn Fetch) -> Result<()> {
    let mut todo: Vec<Wanted> = Vec::new();
    let mut listed: HashSet<String> = HashSet::new();
    for (title, books) in groups {
        let Some(first) = books.iter().min_by_key(|b| (b.volume.unwrap_or(0), b.id)) else { continue };
        for (n, edition) in cache.search.get(&cache_key(title)).into_iter().flatten().enumerate() {
            if !plain(&edition.id) || !cache.meta.get(&edition.id).is_some_and(provenance) { continue; }
            for leaf in LEAVES {
                let ck = format!("{}/{leaf}", edition.id);
                if cache.img.contains_key(&ck) || !listed.insert(ck.clone()) { continue; }
                todo.push(Wanted { cache_key: ck, url: leaf_url(&edition.id, leaf), rel: format!("{}/{}", first.stem(), key(n + 1, leaf)) });
            }
        }
    }
    for (n, chunk) in todo.chunks(100).enumerate() {
        println!("images {}/{}", n * 100, todo.len());
        let fetched = parallel(chunk, 6, |want| -> Result<Option<Option<Stored>>> {
            let answer = http.fetch(&Request::new(&want.url).tries(2).timeout(90));
            http.pause(Duration::from_millis(300));
            Ok(match answer {
                Fetched::Body(data) if !imaging::blank(&data) => Some(store::store(img_dir, &data, &want.rel, false)?),
                Fetched::Body(_) | Fetched::NotFound => Some(None),
                // no answer this time: ask again on the next run
                Fetched::Failed => None,
            })
        });
        for (want, stored) in chunk.iter().zip(fetched) {
            if let Some(stored) = stored? { cache.img.insert(want.cache_key.clone(), stored); }
        }
        store::save_cache(cache_path, cache)?;
    }
    Ok(())
}

/// One usable picture: which edition of the title (counting from 1), which leaf, and the file.
struct Leaf {
    nth: usize,
    leaf: &'static str,
    edition: Edition,
    stored: Stored,
}

/// Step 3b: the pictures a title has, scoring bindings not scored yet. Where one leaf serves as
/// both binding and title page (a paper cover, or a bare title page), it is counted once: as the
/// binding if it has lettering or ornament enough, otherwise as the title page.
fn usable(cache: &mut Cache, key: &Key, img_dir: &Path) -> Result<Vec<Leaf>> {
    let mut out = Vec::new();
    let editions = cache.search.get(&cache_key(key)).cloned().unwrap_or_default();
    for (n, edition) in editions.into_iter().enumerate() {
        if !cache.meta.get(&edition.id).is_some_and(provenance) { continue; }
        let mut got: Vec<(&'static str, Stored)> = LEAVES.into_iter()
            .filter_map(|leaf| Some((leaf, cache.img.get(&format!("{}/{leaf}", edition.id))?.clone()?)))
            .filter(|(_, s)| img_dir.join(&s.file).exists()).collect();
        if let Some(cover) = got.iter().find(|(leaf, _)| *leaf == "cover").map(|(_, s)| s.clone()) {
            if !cache.detail.contains_key(&cover.file) {
                let path = img_dir.join(&cover.file);
                let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                cache.detail.insert(cover.file.clone(), imaging::detail(&imaging::decode(&data).with_context(|| path.display().to_string())?));
            }
            if got.iter().any(|(leaf, s)| *leaf == "title" && s.sha256 == cover.sha256) {
                let superfluous = if cache.detail[&cover.file] >= DECORATED { "title" } else { "cover" };
                got.retain(|(leaf, _)| *leaf != superfluous);
            }
        }
        out.extend(got.into_iter().map(|(leaf, stored)| Leaf { nth: n + 1, leaf, edition: edition.clone(), stored }));
    }
    Ok(out)
}

/// Rebuild `internet-archive.jsonl`, and remove the stored scans that are not in it.
pub fn run(ws: &Workspace, http: &dyn Fetch, options: Options) -> Result<()> {
    let books = selected(ws, options.everything)?;
    let cache_path = ws.work.join(CACHE_FILE);
    let mut cache: Cache = store::load_cache(&cache_path)?;
    let img_dir = ws.img();
    let mut groups: BTreeMap<Key, Vec<&Book>> = BTreeMap::new();
    for b in &books { groups.entry(group_key(b)).or_default().push(b); }
    let keys: Vec<&Key> = groups.keys().collect();

    if !options.pruning.dry_run {
        find_editions(&mut cache, &cache_path, &keys, http)?;
        describe_editions(&mut cache, &cache_path, http)?;
        fetch_leaves(&mut cache, &cache_path, &groups, &img_dir, http)?;
    }
    let scored_before = cache.detail.len();
    let mut found = Vec::with_capacity(keys.len());
    for key in &keys { found.push((*key, usable(&mut cache, key, &img_dir)?)); }
    let scored = cache.detail.len() - scored_before;
    if scored > 0 { println!("scored {scored} bindings"); }
    if !options.pruning.dry_run { store::save_cache(&cache_path, &cache)?; }

    // the same picture under two different scans is a library's notice page, not a cover
    let mut owners: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (_, leaves) in &found {
        for l in leaves { owners.entry(&l.stored.sha256).or_default().insert(&l.edition.id); }
    }
    let mut records: Vec<CoverRecord> = Vec::new();
    for (key, leaves) in &found {
        for book in &groups[*key] {
            for l in leaves.iter().filter(|l| owners[l.stored.sha256.as_str()].len() == 1) {
                let contributor = cache.meta.get(&l.edition.id).and_then(|m| m.get("contributor")).map(text).unwrap_or_default();
                let binding = l.leaf == "cover";
                records.push(l.stored.record(Describe {
                    id: book.id, key: self::key(l.nth, l.leaf), source: SOURCE, kind: if binding { "binding" } else { "title-page" },
                    license: "Public domain (USA)".into(), credit: format!("Internet Archive scan; {contributor}"),
                    source_url: format!("https://archive.org/details/{}", l.edition.id), note: note(l.leaf, &l.edition),
                    detail: if binding { cache.detail.get(&l.stored.file).copied() } else { None },
                }));
            }
        }
    }

    // scans that did not pass are not kept
    let used: HashSet<String> = records.iter().map(|r| r.file.clone()).collect();
    let scans: Vec<String> = store::files_under(&img_dir)?.into_iter().filter(|f| f.rsplit('/').next().is_some_and(|name| name.starts_with("archive-"))).collect();
    let gone = store::prune(&img_dir, &scans, &used, "early-edition scans", options.pruning)?;
    if options.pruning.dry_run {
        let unchanged = std::fs::read_to_string(ws.index_file(SOURCE)).is_ok_and(|now| now == store::index_text(&mut records));
        println!("would remove {gone} images that did not pass; {SOURCE}.jsonl would {}", if unchanged { "be unchanged" } else { "change" });
        println!("{}", store::summary(SOURCE, &records));
        return Ok(());
    }
    if gone > 0 { println!("removed {gone} images that did not pass"); }
    store::write_index(&ws.index, SOURCE, records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(v: Value) -> Meta { serde_json::from_value(v).unwrap() }

    #[test]
    fn only_a_librarys_own_scan_is_trusted() {
        assert!(provenance(&meta(json!({"scanner": "scribe1.toronto.archive.org", "contributor": "Robarts - University of Toronto", "sponsor": "MSN"}))));
        assert!(provenance(&meta(json!({"scanner": "rich4", "contributor": "University of California Libraries"}))));
        // Google's scans, private uploads, scripted uploads
        assert!(!provenance(&meta(json!({"scanner": "google", "contributor": "Harvard University"}))));
        assert!(!provenance(&meta(json!({"scanner": "Internet Archive HTML5 Uploader 1.6.4", "contributor": "Some Library"}))));
        assert!(!provenance(&meta(json!({"scanner": "Internet Archive Python library 1.9.0", "contributor": "Some Library"}))));
        // the Archive's own scanning, and contributors that are not libraries
        assert!(!provenance(&meta(json!({"scanner": "station01.cebu.archive.org", "contributor": "Internet Archive"}))));
        assert!(!provenance(&meta(json!({"scanner": "scribe", "contributor": "Universal Digital Library"}))));
        assert!(!provenance(&meta(json!({"scanner": "scribe", "contributor": "hst"}))));
        // nothing known about scanner or contributor
        assert!(!provenance(&meta(json!({"contributor": "University of California Libraries"}))));
        assert!(!provenance(&meta(json!({"scanner": "rich4"}))));
        assert!(!provenance(&meta(json!({"scanner": "", "contributor": ""}))));
        assert!(!provenance(&Meta::new()));
    }

    #[test]
    fn keys_and_urls() {
        assert_eq!(key(1, "cover"), "archive-1-cover");
        assert_eq!(key(2, "title"), "archive-2-title");
        assert_eq!(cache_key(&("adam bede".into(), "eliot".into())), "adam bede|eliot");
        assert_eq!(cache_key(&("beowulf".into(), String::new())), "beowulf|");
        assert_eq!(editions_query(&("adam bede".into(), "eliot".into())), "title:(\"adam bede\") AND creator:(eliot) AND mediatype:texts AND date:[1500-01-01 TO 1930-12-31]");
        assert_eq!(editions_query(&("beowulf".into(), String::new())), "title:(\"beowulf\") AND mediatype:texts AND date:[1500-01-01 TO 1930-12-31]");
        assert_eq!(search_url("identifier:(\"a\" OR \"b\")", &["identifier", "scanner"], 100),
                   "https://archive.org/advancedsearch.php?q=identifier%3A%28%22a%22%20OR%20%22b%22%29&fl%5B%5D=identifier&fl%5B%5D=scanner&rows=100&output=json&sort%5B%5D=downloads+desc");
        assert_eq!(leaf_url("adambede01elio", "cover"), "https://archive.org/download/adambede01elio/page/cover_w700.jpg");
        assert!(plain("bwb_KU-602-353") && plain("04244412.4838.emory.edu") && !plain("a/b") && !plain("a b") && !plain(""));
    }

    #[test]
    fn editions_are_matched_by_title() {
        let docs = vec![
            json!({"identifier": "a1", "title": "Adam Bede", "date": "1899-01-01T00:00:00Z", "publisher": "London, Hawarden Press"}),
            json!({"identifier": "a2", "title": "The Story of Adam Bede", "date": "1900-01-01T00:00:00Z"}),
            json!({"identifier": "a3", "title": ["Adam Bede: a novel", "x"], "date": ["1884"], "publisher": ["New York J.B. Alden", "other"]}),
            json!({"identifier": "a4", "title": "Adam Bede, vol. 2"}),
            json!({"title": "Adam Bede"}),
            json!({"identifier": "a5", "title": "Adam Bedes"}),
        ];
        assert_eq!(matching_editions(&docs, "adam bede"), vec![
            Edition { id: "a1".into(), year: "1899".into(), publisher: "London, Hawarden Press".into() },
            Edition { id: "a3".into(), year: "1884".into(), publisher: "New York J.B. Alden".into() },
        ]);
        let long = json!({"identifier": "b", "title": "Emma", "publisher": "x".repeat(80)});
        assert_eq!(matching_editions(&[long], "emma")[0].publisher.len(), 60);
        assert!(matching_editions(&docs, "middlemarch").is_empty());
    }

    #[test]
    fn notes() {
        let e = |year: &str, publisher: &str| Edition { id: "x".into(), year: year.into(), publisher: publisher.into() };
        assert_eq!(note("cover", &e("1903", "New York : Century")), "Binding of the 1903 edition, New York : Century");
        assert_eq!(note("title", &e("", "")), "Title page of the early edition");
        assert_eq!(note("title", &e("1926", "")), "Title page of the 1926 edition");
        assert_eq!(note("cover", &e("1926", "Cape ")), "Binding of the 1926 edition, Cape");
    }

    #[test]
    fn search_values() {
        assert_eq!(text(&json!(["first", "second"])), "first");
        assert_eq!(text(&json!([])), "");
        assert_eq!(text(&json!(null)), "");
        assert_eq!(text(&json!(1903)), "1903");
        assert_eq!(first(&json!(["a", "b"])), json!("a"));
        assert_eq!(first(&json!("a")), json!("a"));
        assert_eq!(first(&json!(null)), json!(""));
    }
}
