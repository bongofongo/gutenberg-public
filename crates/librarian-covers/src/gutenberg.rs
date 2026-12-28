//! The covers already inside the EPUBs, where they are real scans (a binding or a title page)
//! rather than Project Gutenberg's generated placeholder.
//!
//! A book is examined once per version of its EPUB: `gutenberg.json` in the working folder
//! remembers the checksum each book had when it was last looked at, and a book whose EPUB has not
//! changed keeps its line in the index as it is.
use crate::store::{self, Describe, Prepared, Stored, Workspace};
use crate::text::{normpath, unquote};
use anyhow::{anyhow, Context, Result};
use indexmap::IndexMap;
use library_core::covers::CoverRecord;
use library_core::{sha256_hex, Book};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::LazyLock;

pub const SOURCE: &str = "gutenberg";
const STATE_FILE: &str = "gutenberg.json";

fn re(pattern: &str) -> Regex { Regex::new(pattern).expect("valid pattern") }

static META_COVER: LazyLock<Regex> = LazyLock::new(|| re(r#"<meta[^>]*name="cover"[^>]*content="([^"]+)""#));
static META_COVER_REVERSED: LazyLock<Regex> = LazyLock::new(|| re(r#"<meta[^>]*content="([^"]+)"[^>]*name="cover""#));
static ITEM_COVER_IMAGE: LazyLock<Regex> = LazyLock::new(|| re(r#"<item[^>]*properties="[^"]*cover-image[^"]*"[^>]*>"#));
static HREF: LazyLock<Regex> = LazyLock::new(|| re(r#"href="([^"]+)""#));
static TITLE_PAGE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)title|front"));

/// What is remembered between runs.
#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// Book id (as text) -> checksum of the EPUB that was examined.
    #[serde(default)]
    epubs: IndexMap<String, String>,
}

/// The name, inside the EPUB, of the image its package file declares as the cover.
pub fn cover_member(names: &[String], opf_name: &str, opf: &str) -> Option<String> {
    let declared = META_COVER.captures(opf).or_else(|| META_COVER_REVERSED.captures(opf)).map(|c| c[1].to_string());
    let tag = declared
        .and_then(|id| re(&format!(r#"<item[^>]*id="{}"[^>]*>"#, regex::escape(&id))).find(opf))
        .or_else(|| ITEM_COVER_IMAGE.find(opf))?;
    let href = unquote(&HREF.captures(tag.as_str())?[1]);
    let dir = opf_name.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let full = normpath(&if dir.is_empty() { href } else { format!("{dir}/{href}") });
    names.contains(&full).then_some(full)
}

/// Project Gutenberg's generated cover (the title on a coloured pattern) is named `..._<id>-cover.png`.
pub fn is_placeholder(member: &str, id: u32) -> bool { member.ends_with(&format!("_{id}-cover.png")) }

/// A scan is taken for a title page when the last part of its file name says so, otherwise for the binding.
pub fn kind_of(member: &str) -> &'static str {
    let last = member.rsplit('_').next().unwrap_or(member);
    if TITLE_PAGE.is_match(last) { "title-page" } else { "binding" }
}

/// The cover scan inside an EPUB: its member name and bytes. `None` when the book has only the placeholder.
pub fn cover_in(epub: &[u8], id: u32) -> Result<Option<(String, Vec<u8>)>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(epub)).context("not a zip file")?;
    let names: Vec<String> = zip.file_names().map(str::to_string).collect();
    // the package file, in the order the archive lists its members
    let opf_name = (0..zip.len()).filter_map(|i| zip.name_for_index(i).map(str::to_string)).find(|n| n.ends_with(".opf")).ok_or_else(|| anyhow!("no package file"))?;
    let opf = String::from_utf8_lossy(&read_member(&mut zip, &opf_name)?).into_owned();
    match cover_member(&names, &opf_name, &opf) {
        Some(member) if !is_placeholder(&member, id) => Ok(Some((member.clone(), read_member(&mut zip, &member)?))),
        _ => Ok(None),
    }
}

fn read_member(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>> {
    let mut file = zip.by_name(name).with_context(|| format!("{name} is missing from the EPUB"))?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).with_context(|| format!("reading {name} from the EPUB"))?;
    Ok(data)
}

fn describe(book: &Book, member: &str) -> Describe<'static> {
    Describe {
        id: book.id, key: SOURCE.into(), source: SOURCE, kind: kind_of(member), license: "Public domain (USA)".into(),
        credit: "Project Gutenberg".into(), source_url: book.gutenberg_page.clone(), note: "the cover inside this EPUB".into(), detail: None,
    }
}

/// What examining a book's EPUB gives: the record its cover would get and the image as it would be
/// stored, or `None` when there is no usable scan. Nothing is written.
pub fn examine(book: &Book, epub: &[u8]) -> Result<Option<(CoverRecord, Vec<u8>)>> {
    let Some((member, data)) = cover_in(epub, book.id)? else { return Ok(None) };
    let Some(Prepared { data, ext, width, height, .. }) = store::prepare(&data, true) else { return Ok(None) };
    let stored = Stored { file: format!("{}/{SOURCE}.{ext}", book.stem()), width, height, bytes: data.len() as u64, sha256: sha256_hex(&data) };
    Ok(Some((stored.record(describe(book, &member)), data.into_owned())))
}

/// Rebuild `gutenberg.jsonl`. With `rescan`, every book is examined again, whatever is remembered.
pub fn run(ws: &Workspace, rescan: bool) -> Result<()> {
    let books = ws.lib.books()?;
    let state_path = ws.work.join(STATE_FILE);
    let first_run = !state_path.exists();
    let mut state: State = store::load_cache(&state_path)?;
    let existing: HashMap<u32, CoverRecord> = store::read_index(&ws.index_file(SOURCE))?.into_iter().map(|r| (r.id, r)).collect();
    let (mut records, mut seen) = (Vec::new(), IndexMap::new());
    let (mut examined, mut absent) = (0usize, 0usize);
    for book in &books {
        let id = book.id.to_string();
        let record = existing.get(&book.id);
        // on the first run nothing is remembered yet: the lines in the index describe the EPUBs as they are
        let known = state.epubs.get(&id).map(String::as_str).or_else(|| (first_run && record.is_some()).then_some(book.sha256.as_str()));
        let in_place = record.is_none_or(|r| r.file.starts_with(&format!("{}/{SOURCE}.", book.stem())));
        if !rescan && known == Some(book.sha256.as_str()) && in_place {
            records.extend(record.cloned());
            seen.insert(id, book.sha256.clone());
            continue;
        }
        let Ok(epub) = std::fs::read(ws.lib.path(&book.path)) else {
            // not checked out: leave things as they were, and look when the file is here
            absent += 1;
            records.extend(record.cloned());
            if let Some(sha) = state.epubs.get(&id) { seen.insert(id, sha.clone()); }
            continue;
        };
        examined += 1;
        match examine(book, &epub) {
            Ok(Some((record, image))) => {
                store::write_file(&ws.img().join(&record.file), &image)?;
                records.push(record);
            }
            Ok(None) => {}
            Err(e) => eprintln!("{}: {e:#}", book.path),
        }
        seen.insert(id, book.sha256.clone());
    }
    state.epubs = seen;
    store::save_cache(&state_path, &state)?;
    println!("examined {examined} EPUBs, {} unchanged{}", books.len() - examined - absent, if absent > 0 { format!(", {absent} not checked out") } else { String::new() });
    store::write_index(&ws.index, SOURCE, records)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPF: &str = r#"<package><metadata><meta name="cover" content="item1"/></metadata><manifest>
        <item href="1400-cover.png" id="item1" media-type="image/png"/>
        <item href="images/a%20b_title.jpg" id="item2" properties="cover-image"/></manifest></package>"#;

    fn names(list: &[&str]) -> Vec<String> { list.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn finds_the_declared_cover() {
        let all = names(&["OEBPS/content.opf", "OEBPS/1400-cover.png", "OEBPS/images/a b_title.jpg"]);
        assert_eq!(cover_member(&all, "OEBPS/content.opf", OPF).as_deref(), Some("OEBPS/1400-cover.png"));
        // content before name
        let reversed = OPF.replace(r#"name="cover" content="item1""#, r#"content="item1" name="cover""#);
        assert_eq!(cover_member(&all, "OEBPS/content.opf", &reversed).as_deref(), Some("OEBPS/1400-cover.png"));
        // no meta, or one naming an item that does not exist: the EPUB 3 property decides
        let other = OPF.replace("item1\"/></metadata>", "nothing\"/></metadata>");
        assert_eq!(cover_member(&all, "OEBPS/content.opf", &other).as_deref(), Some("OEBPS/images/a b_title.jpg"));
        // the file must be in the archive
        assert_eq!(cover_member(&names(&["content.opf"]), "content.opf", OPF), None);
        assert_eq!(cover_member(&names(&["1400-cover.png"]), "content.opf", OPF).as_deref(), Some("1400-cover.png"));
        assert_eq!(cover_member(&all, "OEBPS/content.opf", "<package/>"), None);
    }

    #[test]
    fn placeholders_and_kinds() {
        assert!(is_placeholder("OEBPS/pg1400-images_1400-cover.png", 1400));
        assert!(!is_placeholder("OEBPS/pg1400-images_1400-cover.png", 140));
        assert!(!is_placeholder("OEBPS/1400-cover.png", 1400));
        assert!(!is_placeholder("OEBPS/images_cover.jpg", 1400));
        assert_eq!(kind_of("OEBPS/3296582478021397468_cover.jpg"), "binding");
        assert_eq!(kind_of("OEBPS/3296582478021397468_titlepage.jpg"), "title-page");
        assert_eq!(kind_of("OEBPS/1234_i_Frontispiece.png"), "title-page");
        assert_eq!(kind_of("OEBPS/title_cover.jpg"), "binding");
    }
}
