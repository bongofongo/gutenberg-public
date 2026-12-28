//! Images Wikidata attaches to a work (first-edition covers, title pages, illustrations), kept only
//! where Wikimedia Commons marks them public domain or CC0. Up to three per book.
use crate::http::{Fetch, Request};
use crate::store::{self, Describe, Stored, Workspace};
use crate::text::{head, quote, unquote};
use anyhow::{anyhow, Context, Result};
use indexmap::IndexMap;
use library_core::covers::CoverRecord;
use library_core::Book;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

pub const SOURCE: &str = "wikimedia";
const CACHE_FILE: &str = "wikimedia.json";
const PER_BOOK: usize = 3;
const BATCH: usize = 40;
const EXTENSIONS: [&str; 5] = [".jpg", ".jpeg", ".png", ".tif", ".tiff"];

/// Works with a Project Gutenberg ebook number and an image, directly or through an edition.
const QUERY: &str = "SELECT ?pg ?img ?item WHERE { { ?item wdt:P2034 ?pg . ?item wdt:P18 ?img } UNION
               { ?ed wdt:P2034 ?pg . ?ed wdt:P629 ?item . ?item wdt:P18 ?img } UNION { ?item wdt:P2034 ?pg . ?item wdt:P747 ?ed . ?ed wdt:P18 ?img } }";

fn re(pattern: &str) -> Regex { Regex::new(pattern).expect("valid pattern") }

static FREE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(public domain|pd\b|pd-|cc0|cc-zero|no restrictions)"));
static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"<[^>]+>"));

/// What Commons says about a file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Info {
    /// Where to download it (a rendering 1000 pixels wide where Commons offers one).
    pub url: String,
    /// Its description page.
    pub page: Option<String>,
    pub license: String,
    pub artist: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Cache {
    /// `[ebook number, image URL, Wikidata item]`, as the query returned them. Asked once; delete the key to ask again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rows: Option<Vec<(String, String, String)>>,
    /// File name on Commons -> what Commons says about it, or null if it has no such file.
    #[serde(default)]
    info: IndexMap<String, Option<Info>>,
    /// `<book id>/<file name>` -> the image as stored, so that it is downloaded once.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    img: IndexMap<String, Stored>,
}

/// A licence Commons words as public domain, CC0 or without restrictions.
pub fn is_free(license: &str) -> bool { FREE.is_match(license) }

/// `wikimedia` for a book's first image, then `wikimedia-2`, `wikimedia-3`.
pub fn key(nth: usize) -> String { if nth == 1 { SOURCE.to_string() } else { format!("{SOURCE}-{nth}") } }

/// The Commons file name in a `Special:FilePath` URL, if it is a picture format.
pub fn file_name(url: &str) -> Option<String> {
    let name = unquote(url.rsplit('/').next().unwrap_or(url)).replace('_', " ");
    let lower = name.to_lowercase();
    EXTENSIONS.iter().any(|e| lower.ends_with(e)).then_some(name)
}

/// For each of our books, the files Wikidata links to it, in the order given, without repeats.
pub fn wanted(rows: &[(String, String, String)], books: &HashMap<u32, &Book>) -> BTreeMap<u32, Vec<String>> {
    let mut want: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (pg, img, _item) in rows {
        let Some(id) = pg.parse::<u32>().ok().filter(|i| pg.bytes().all(|c| c.is_ascii_digit()) && books.contains_key(i)) else { continue };
        if let Some(name) = file_name(img) {
            let names = want.entry(id).or_default();
            if !names.contains(&name) { names.push(name); }
        }
    }
    want
}

/// Where to ask Commons about a batch of files.
pub fn info_url(names: &[String]) -> String {
    let titles = names.iter().map(|n| format!("File:{n}")).collect::<Vec<_>>().join("|");
    format!("https://commons.wikimedia.org/w/api.php?action=query&format=json&prop=imageinfo&iiprop=url|extmetadata|size&iiurlwidth=1000&titles={}", quote(&titles))
}

/// Read Commons' answer about a batch: every name asked for gets an entry, `None` where Commons has no such file.
pub fn parse_info(answer: &str, asked: &[String]) -> Result<Vec<(String, Option<Info>)>> {
    let v: Value = serde_json::from_str(answer).context("the answer from Commons is not JSON")?;
    let query = &v["query"];
    // Commons answers under its own spelling of a title and says which of ours that was
    let asked_as: HashMap<&str, &str> = query["normalized"].as_array().into_iter().flatten().filter_map(|n| Some((n["to"].as_str()?, n["from"].as_str()?))).collect();
    let mut out: Vec<(String, Option<Info>)> = Vec::new();
    for page in query["pages"].as_object().into_iter().flat_map(|pages| pages.values()) {
        let Some(title) = page["title"].as_str() else { continue };
        let title = asked_as.get(title).copied().unwrap_or(title);
        let name = title.strip_prefix("File:").unwrap_or(title).to_string();
        let info = page["imageinfo"].get(0).and_then(|ii| {
            let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let meta = &ii["extmetadata"];
            Some(Info {
                url: text(&ii["thumburl"]).or_else(|| text(&ii["url"]))?,
                page: text(&ii["descriptionurl"]),
                license: meta["LicenseShortName"]["value"].as_str().unwrap_or("").to_string(),
                artist: head(&TAG.replace_all(meta["Artist"]["value"].as_str().unwrap_or(""), ""), 120).trim().to_string(),
            })
        });
        out.push((name, info));
    }
    for name in asked {
        if !out.iter().any(|(n, _)| n == name) { out.push((name.clone(), None)); }
    }
    Ok(out)
}

fn ask_wikidata(http: &dyn Fetch) -> Result<Vec<(String, String, String)>> {
    let url = format!("https://query.wikidata.org/sparql?query={}", quote(QUERY));
    let answer = http.fetch(&Request::new(&url).timeout(120).accept("application/sparql-results+json")).text().ok_or_else(|| anyhow!("no answer from Wikidata"))?;
    let v: Value = serde_json::from_str(&answer).context("the answer from Wikidata is not JSON")?;
    let value = |row: &Value, name: &str| row[name]["value"].as_str().map(str::to_string);
    let rows = v["results"]["bindings"].as_array().ok_or_else(|| anyhow!("the answer from Wikidata has no results"))?;
    Ok(rows.iter().filter_map(|r| Some((value(r, "pg")?, value(r, "img")?, value(r, "item")?))).collect())
}

/// Download (or find already downloaded) one image for a book under the given key.
fn obtain(http: &dyn Fetch, img_dir: &Path, cached: Option<&Stored>, info: &Info, rel: &str) -> Result<Option<Stored>> {
    if let Some(s) = cached.filter(|s| s.file.starts_with(&format!("{rel}.")) && img_dir.join(&s.file).is_file()) { return Ok(Some(s.clone())); }
    let data = http.fetch(&Request::new(&info.url)).body();
    http.pause(Duration::from_millis(500));
    match data {
        Some(data) => store::store(img_dir, &data, rel, true),
        None => Ok(None),
    }
}

/// The work of [`run`] for a given list of books: fills the cache, stores images, returns the records.
fn collect(books: &[Book], cache: &mut Cache, cache_path: &Path, img_dir: &Path, http: &dyn Fetch) -> Result<Vec<CoverRecord>> {
    if cache.rows.is_none() {
        cache.rows = Some(ask_wikidata(http)?);
        store::save_cache(cache_path, cache)?;
    }
    let by_id: HashMap<u32, &Book> = books.iter().map(|b| (b.id, b)).collect();
    let want = wanted(cache.rows.as_deref().unwrap_or_default(), &by_id);
    let names: BTreeSet<&String> = want.values().flatten().collect();
    let todo: Vec<String> = names.into_iter().filter(|n| !cache.info.contains_key(*n)).cloned().collect();
    for batch in todo.chunks(BATCH) {
        let Some(answer) = http.fetch(&Request::new(&info_url(batch)).tries(5)).text() else {
            println!("commons batch failed");
            http.pause(Duration::from_secs(20));
            continue;
        };
        for (name, info) in parse_info(&answer, batch)? { cache.info.insert(name, info); }
        store::save_cache(cache_path, cache)?;
        http.pause(Duration::from_secs(2));
    }
    let mut records = Vec::new();
    for (id, names) in &want {
        let book = by_id[id];
        let mut found = 0;
        for name in names {
            let Some(Some(info)) = cache.info.get(name) else { continue };
            if !is_free(&info.license) { continue; }
            let key = key(found + 1);
            let cache_key = format!("{id}/{name}");
            let Some(stored) = obtain(http, img_dir, cache.img.get(&cache_key), info, &format!("{}/{key}", book.stem()))? else { continue };
            found += 1;
            records.push(stored.record(Describe {
                id: *id, key, source: SOURCE, kind: "image", license: info.license.clone(),
                credit: if info.artist.is_empty() { "Wikimedia Commons".into() } else { info.artist.clone() },
                source_url: info.page.clone().unwrap_or_default(),
                note: format!("Wikimedia Commons: {}", head(name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem), 90)),
                detail: None,
            }));
            cache.img.insert(cache_key, stored);
            if found == PER_BOOK { break; }
        }
    }
    store::save_cache(cache_path, cache)?;
    Ok(records)
}

/// Rebuild `wikimedia.jsonl`.
pub fn run(ws: &Workspace, http: &dyn Fetch) -> Result<()> {
    let cache_path = ws.work.join(CACHE_FILE);
    let mut cache: Cache = store::load_cache(&cache_path)?;
    let records = collect(&ws.lib.books()?, &mut cache, &cache_path, &ws.img(), http)?;
    store::write_index(&ws.index, SOURCE, records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::Canned;
    use crate::store::testing::{sample_jpeg, scratch};
    use serde_json::json;

    fn book(id: u32, title: &str) -> Book {
        serde_json::from_value(json!({
            "id": id, "title": title, "author": "Charles Dickens", "author_sort": "Dickens, Charles", "author_dates": "", "year": 1843, "form": "novel",
            "tradition": "British", "period": "", "tier": 1, "volume": null, "note": "", "language": "en",
            "path": format!("books/D/Dickens, Charles/{title}.epub"), "bytes": 1, "sha256": "00", "illustrated_build": false, "epub_version": 3,
            "source_url": "", "gutenberg_page": "", "gutenberg_title": title, "public_domain_life_plus_70": true, "fetched": "2026-01-01"
        })).unwrap()
    }

    #[test]
    fn licences() {
        for free in ["Public domain", "PD", "pd-old-100", "PD-US", "CC0", "CC-Zero 1.0", "No restrictions"] { assert!(is_free(free), "{free}"); }
        for other in ["CC BY-SA 4.0", "PDM-owner?", "", "Copyrighted free use", "GFDL", "Not public domain"] { assert!(!is_free(other), "{other}"); }
    }

    #[test]
    fn keys_and_names() {
        assert_eq!((key(1), key(2), key(3)), ("wikimedia".to_string(), "wikimedia-2".to_string(), "wikimedia-3".to_string()));
        assert_eq!(file_name("http://commons.wikimedia.org/wiki/Special:FilePath/Charles%20Dickens-A_Christmas%20Carol.JPG").as_deref(), Some("Charles Dickens-A Christmas Carol.JPG"));
        assert_eq!(file_name("http://commons.wikimedia.org/wiki/Special:FilePath/Reading.ogg"), None);
        assert_eq!(file_name("http://commons.wikimedia.org/wiki/Special:FilePath/Map.svg"), None);
    }

    #[test]
    fn the_request_names_the_files() {
        assert_eq!(info_url(&["A b.jpg".into(), "Ç.png".into()]),
                   "https://commons.wikimedia.org/w/api.php?action=query&format=json&prop=imageinfo&iiprop=url|extmetadata|size&iiurlwidth=1000&titles=File%3AA%20b.jpg%7CFile%3A%C3%87.png");
    }

    /// A made-up answer in the shape of the Commons API's: one renamed title, one missing file.
    fn commons_answer() -> String {
        json!({"batchcomplete": "", "query": {
            "normalized": [{"from": "File:carol cover.jpg", "to": "File:Carol cover.jpg"}],
            "pages": {
                "-1": {"ns": 6, "title": "File:Gone.png", "missing": "", "known": ""},
                "101": {"pageid": 101, "ns": 6, "title": "File:Carol cover.jpg", "imageinfo": [{
                    "size": 5, "width": 2000, "height": 3000, "thumburl": "https://upload.example/thumb/carol.jpg", "url": "https://upload.example/carol.jpg",
                    "descriptionurl": "https://commons.wikimedia.org/wiki/File:Carol_cover.jpg",
                    "extmetadata": {"LicenseShortName": {"value": "Public domain"}, "Artist": {"value": "<a href=\"//x\">John Leech</a> "}}}]},
                "102": {"pageid": 102, "ns": 6, "title": "File:Carol title.jpg", "imageinfo": [{
                    "url": "https://upload.example/title.jpg", "descriptionurl": "https://commons.wikimedia.org/wiki/File:Carol_title.jpg",
                    "extmetadata": {"LicenseShortName": {"value": "PD-old"}}}]},
                "103": {"pageid": 103, "ns": 6, "title": "File:Modern.jpg", "imageinfo": [{
                    "url": "https://upload.example/modern.jpg", "descriptionurl": "https://commons.wikimedia.org/wiki/File:Modern.jpg",
                    "extmetadata": {"LicenseShortName": {"value": "CC BY-SA 4.0"}, "Artist": {"value": "Someone"}}}]},
                "104": {"pageid": 104, "ns": 6, "title": "File:Tiny.jpg", "imageinfo": [{
                    "url": "https://upload.example/tiny.jpg", "descriptionurl": "https://commons.wikimedia.org/wiki/File:Tiny.jpg",
                    "extmetadata": {"LicenseShortName": {"value": "CC0"}}}]}
            }}}).to_string()
    }

    #[test]
    fn answers_are_read() {
        let asked: Vec<String> = ["Carol title.jpg", "Gone.png", "Modern.jpg", "Never mentioned.jpg", "carol cover.jpg"].iter().map(|s| s.to_string()).collect();
        let info: HashMap<String, Option<Info>> = parse_info(&commons_answer(), &asked).unwrap().into_iter().collect();
        assert_eq!(info["carol cover.jpg"], Some(Info {
            url: "https://upload.example/thumb/carol.jpg".into(), page: Some("https://commons.wikimedia.org/wiki/File:Carol_cover.jpg".into()),
            license: "Public domain".into(), artist: "John Leech".into() }));
        assert_eq!(info["Carol title.jpg"].as_ref().unwrap().url, "https://upload.example/title.jpg");
        assert_eq!(info["Carol title.jpg"].as_ref().unwrap().artist, "");
        assert_eq!(info["Gone.png"], None);
        assert_eq!(info["Never mentioned.jpg"], None);
        assert!(parse_info("<html>rate limited</html>", &asked).is_err());
    }

    #[test]
    fn a_whole_run_from_canned_answers() {
        let dir = scratch("wikimedia");
        let (img, cache_path) = (dir.join("img"), dir.join("wikimedia.json"));
        let books = vec![book(46, "A Christmas Carol"), book(98, "A Tale of Two Cities")];
        let file = |name: &str| format!("http://commons.wikimedia.org/wiki/Special:FilePath/{}", quote(name));
        let sparql = json!({"results": {"bindings": [
            {"pg": {"value": "46"}, "img": {"value": file("Modern.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q1"}},
            {"pg": {"value": "46"}, "img": {"value": file("Tiny.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q1"}},
            {"pg": {"value": "46"}, "img": {"value": file("carol cover.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q1"}},
            {"pg": {"value": "46"}, "img": {"value": file("carol cover.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q2"}},
            {"pg": {"value": "46"}, "img": {"value": file("Gone.png")}, "item": {"value": "http://www.wikidata.org/entity/Q1"}},
            {"pg": {"value": "46"}, "img": {"value": file("Carol title.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q1"}},
            {"pg": {"value": "46"}, "img": {"value": file("Reading.ogg")}, "item": {"value": "http://www.wikidata.org/entity/Q1"}},
            {"pg": {"value": "11"}, "img": {"value": file("Alice.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q3"}},
            {"pg": {"value": "x98"}, "img": {"value": file("Bad.jpg")}, "item": {"value": "http://www.wikidata.org/entity/Q4"}}
        ]}}).to_string();
        let names: Vec<String> = ["Carol title.jpg", "Gone.png", "Modern.jpg", "Tiny.jpg", "carol cover.jpg"].iter().map(|s| s.to_string()).collect();
        let (cover, title) = (sample_jpeg(300, 450, 1), sample_jpeg(320, 480, 2));
        let web = Canned::default()
            .with(&format!("https://query.wikidata.org/sparql?query={}", quote(QUERY)), sparql)
            .with(&info_url(&names), commons_answer())
            .with("https://upload.example/thumb/carol.jpg", cover.clone())
            .with("https://upload.example/title.jpg", title.clone())
            .with("https://upload.example/tiny.jpg", sample_jpeg(100, 120, 3));

        let mut cache = Cache::default();
        let records = collect(&books, &mut cache, &cache_path, &img, &web).unwrap();
        // the unfree image is never downloaded; the tiny one is, and is passed over without using up a key
        assert_eq!(web.asked().len(), 5);
        assert!(!web.asked().iter().any(|u| u.contains("modern")));
        assert_eq!(records.len(), 2);
        assert_eq!(pyjson_line(&records[0]), format!(
            r#"{{"id": 46, "key": "wikimedia", "source": "wikimedia", "kind": "image", "file": "D/Dickens, Charles/A Christmas Carol/wikimedia.jpg", "width": 300, "height": 450, "bytes": {}, "sha256": "{}", "license": "Public domain", "credit": "John Leech", "source_url": "https://commons.wikimedia.org/wiki/File:Carol_cover.jpg", "note": "Wikimedia Commons: carol cover"}}"#,
            cover.len(), library_core::sha256_hex(&cover)));
        assert_eq!((records[1].key.as_str(), records[1].credit.as_str(), records[1].license.as_str()), ("wikimedia-2", "Wikimedia Commons", "PD-old"));
        assert_eq!(std::fs::read(img.join("D/Dickens, Charles/A Christmas Carol/wikimedia-2.jpg")).unwrap(), title);
        assert_eq!(store::files_under(&img).unwrap().len(), 2);

        // a second run answers everything from the cache and the files already there
        let mut reloaded: Cache = store::load_cache(&cache_path).unwrap();
        assert_eq!(reloaded.info.len(), 5);
        let offline = Canned::default().with("https://upload.example/tiny.jpg", sample_jpeg(100, 120, 3));
        let again = collect(&books, &mut reloaded, &cache_path, &img, &offline).unwrap();
        assert_eq!(again, records);
        assert_eq!(offline.asked(), vec!["https://upload.example/tiny.jpg"]);
    }

    fn pyjson_line(r: &CoverRecord) -> String { library_core::pyjson::to_string(r, None, false) }
}
