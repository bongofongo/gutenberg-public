//! The local index of Project Gutenberg's catalog: a sqlite file built from the RDF feed
//! (`rdf-files.tar.bz2`), the searches run against it, and the check of a selection file.
use crate::py;
use anyhow::{bail, Context, Result};
use rusqlite::types::ValueRef;
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/terms/";
const PG: &str = "http://www.gutenberg.org/2009/pgterms/";
const DCAM: &str = "http://purl.org/dc/dcam/";
const MARCREL: &str = "http://id.loc.gov/vocabulary/relators/";

const SCHEMA: &str = "
drop table if exists books;
create table books(id integer primary key, title text, authors text, author_years text, others text,
  language text, type text, issued text, downloads integer, subjects text, bookshelves text, locc text,
  rights text, epub3_bytes integer, epub_images_bytes integer, epub_noimages_bytes integer, html_bytes integer, txt_bytes integer,
  epub3_url text, epub_images_url text, epub_noimages_url text, other_years text);
";

/// One ebook as the index stores it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub id: i64,
    pub title: String,
    /// Creators, joined by ` | `.
    pub authors: String,
    /// `birth-death` for each creator, in the same order, joined by ` | `.
    pub author_years: String,
    /// Other contributors as `role:Name`, joined by ` | `.
    pub others: String,
    /// `birth-death` for each of the other contributors, in the same order, joined by ` | `.
    pub other_years: String,
    pub language: String,
    pub kind: String,
    pub issued: String,
    pub downloads: i64,
    pub subjects: String,
    pub bookshelves: String,
    pub locc: String,
    pub rights: String,
    pub epub3_bytes: Option<i64>,
    pub epub_images_bytes: Option<i64>,
    pub epub_noimages_bytes: Option<i64>,
    pub html_bytes: Option<i64>,
    pub txt_bytes: Option<i64>,
    pub epub3_url: Option<String>,
    pub epub_images_url: Option<String>,
    pub epub_noimages_url: Option<String>,
}

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

/// Text of an element up to its first child element, trimmed; empty when there is no element.
fn text(node: Option<Node>) -> String {
    let Some(node) = node else { return String::new() };
    let mut s = String::new();
    for child in node.children() {
        if child.is_element() {
            break;
        }
        if child.is_text() {
            s.push_str(child.text().unwrap_or(""));
        }
    }
    py::strip(&s).to_string()
}

fn child<'a, 'i>(node: Node<'a, 'i>, ns: &'static str, name: &'static str) -> Option<Node<'a, 'i>> {
    children(node, ns, name).next()
}

fn children<'a, 'i: 'a>(node: Node<'a, 'i>, ns: &'static str, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.children().filter(move |c| c.has_tag_name((ns, name)))
}

/// Every `rdf:value` at or below a node, in document order.
fn values<'a, 'i: 'a>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    node.descendants().filter(|c| c.has_tag_name((RDF, "value")))
}

/// Read one RDF file of the feed. `None` when it is not well-formed XML or describes no ebook.
pub fn parse_rdf(xml: &str) -> Result<Option<Record>> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(doc) = roxmltree::Document::parse_with_options(xml, options) else { return Ok(None) };
    let Some(ebook) = child(doc.root_element(), PG, "ebook") else { return Ok(None) };
    let about = ebook.attribute((RDF, "about")).unwrap_or("");
    let Some(id) = ebook_number(about) else { return Ok(None) };

    let (mut authors, mut years) = (Vec::new(), Vec::new());
    for creator in children(ebook, DC, "creator") {
        let Some(agent) = child(creator, PG, "agent") else { continue };
        authors.push(text(child(agent, PG, "name")));
        years.push(format!("{}-{}", text(child(agent, PG, "birthdate")), text(child(agent, PG, "deathdate"))));
    }
    let (mut others, mut other_years) = (Vec::new(), Vec::new());
    for c in ebook.children().filter(|c| c.is_element() && c.tag_name().namespace() == Some(MARCREL)) {
        if let Some(agent) = child(c, PG, "agent") {
            others.push(format!("{}:{}", c.tag_name().name(), text(child(agent, PG, "name"))));
            other_years.push(format!("{}-{}", text(child(agent, PG, "birthdate")), text(child(agent, PG, "deathdate"))));
        }
    }
    let languages: Vec<String> = children(ebook, DC, "language").flat_map(values).map(|v| text(Some(v))).collect();
    let kind = match child(ebook, DC, "type") {
        Some(t) => text(values(t).next()),
        None => String::new(),
    };
    let (mut subjects, mut locc) = (Vec::new(), Vec::new());
    for subject in children(ebook, DC, "subject") {
        let Some(d) = child(subject, RDF, "Description") else { continue };
        let value = text(child(d, RDF, "value"));
        let is_lcc = child(d, DCAM, "memberOf").is_some_and(|m| m.attribute((RDF, "resource")).unwrap_or("").ends_with("LCC"));
        if is_lcc { locc.push(value) } else { subjects.push(value) }
    }
    let shelves: Vec<String> = children(ebook, PG, "bookshelf").flat_map(values).map(|v| text(Some(v))).collect();
    let downloads = text(child(ebook, PG, "downloads"));
    let downloads = if downloads.is_empty() { 0 } else { downloads.parse().with_context(|| format!("ebook {id}: download count {downloads:?}"))? };

    // The first file of each kind wins.
    let mut files: HashMap<&str, (i64, String)> = HashMap::new();
    for format in children(ebook, DC, "hasFormat") {
        let Some(file) = child(format, PG, "file") else { continue };
        let url = file.attribute((RDF, "about")).unwrap_or("");
        let extent = text(child(file, DC, "extent"));
        let extent = if !extent.is_empty() && extent.bytes().all(|b| b.is_ascii_digit()) { extent.parse().unwrap_or(0) } else { 0 };
        let key = if url.ends_with(".epub3.images") {
            "epub3"
        } else if url.ends_with(".epub.images") {
            "epub_images"
        } else if url.ends_with(".epub.noimages") {
            "epub_noimages"
        } else if url.ends_with(".html.images") || url.ends_with("-h.htm") || url.ends_with(".html") {
            "html"
        } else if url.contains(".txt") {
            "txt"
        } else {
            continue;
        };
        files.entry(key).or_insert_with(|| (extent, url.to_string()));
    }
    let size = |k: &str| files.get(k).map(|f| f.0);
    let url = |k: &str| files.get(k).map(|f| f.1.clone());
    Ok(Some(Record {
        id,
        title: text(child(ebook, DC, "title")).replace('\r', "").replace('\n', " — "),
        authors: authors.join(" | "),
        author_years: years.join(" | "),
        others: others.join(" | "),
        other_years: other_years.join(" | "),
        language: languages.join(","),
        kind,
        issued: text(child(ebook, DC, "issued")),
        downloads,
        subjects: subjects.join(" | "),
        bookshelves: shelves.join(" | "),
        locc: locc.join(","),
        rights: text(child(ebook, DC, "rights")),
        epub3_bytes: size("epub3"),
        epub_images_bytes: size("epub_images"),
        epub_noimages_bytes: size("epub_noimages"),
        html_bytes: size("html"),
        txt_bytes: size("txt"),
        epub3_url: url("epub3"),
        epub_images_url: url("epub_images"),
        epub_noimages_url: url("epub_noimages"),
    }))
}

/// The number after the first `ebooks/` that is followed by digits.
fn ebook_number(about: &str) -> Option<i64> {
    about.match_indices("ebooks/").find_map(|(i, m)| {
        let rest = &about[i + m.len()..];
        let digits = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
        digits.parse().ok()
    })
}

/// Stream the RDF tarball into a fresh sqlite index at `dst`, without unpacking it to disk.
/// Returns the number of ebooks indexed.
pub fn build(src: &Path, dst: &Path, out: &mut dyn Write) -> Result<usize> {
    let file = std::fs::File::open(src).with_context(|| format!("opening {}", src.display()))?;
    let mut archive = tar::Archive::new(bzip2::read::MultiBzDecoder::new(std::io::BufReader::new(file)));
    let mut db = Connection::open(dst).with_context(|| format!("creating {}", dst.display()))?;
    db.execute_batch(SCHEMA)?;
    let mut n = 0;
    let mut tx = db.transaction()?;
    let mut data = Vec::new();
    for entry in archive.entries().context("reading the archive")? {
        let mut entry = entry.context("reading the archive")?;
        if !entry.header().entry_type().is_file() || !entry.path_bytes().ends_with(b".rdf") {
            continue;
        }
        data.clear();
        entry.read_to_end(&mut data)?;
        let Ok(xml) = std::str::from_utf8(&data) else { continue };
        let Some(r) = parse_rdf(xml)? else { continue };
        tx.prepare_cached("insert or replace into books values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?.execute(params![
            r.id, r.title, r.authors, r.author_years, r.others, r.language, r.kind, r.issued, r.downloads, r.subjects,
            r.bookshelves, r.locc, r.rights, r.epub3_bytes, r.epub_images_bytes, r.epub_noimages_bytes, r.html_bytes,
            r.txt_bytes, r.epub3_url, r.epub_images_url, r.epub_noimages_url, r.other_years
        ])?;
        n += 1;
        if n % 10_000 == 0 {
            tx.commit()?;
            eprintln!("{n}");
            tx = db.transaction()?;
        }
    }
    tx.execute("create index if not exists i_auth on books(authors)", [])?;
    tx.commit()?;
    writeln!(out, "done {n}")?;
    Ok(n)
}

/// What the library build needs to know about one ebook.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Credits {
    pub title: Option<String>,
    pub authors: Option<String>,
    pub author_years: Option<String>,
    pub issued: Option<String>,
    /// Translators, editors, illustrators and so on, as `role:Name` joined by ` | `.
    pub others: Option<String>,
    pub other_years: Option<String>,
    pub language: Option<String>,
    pub rights: Option<String>,
}

/// Indexed sizes of the three EPUB builds of one ebook; 0 when a build is not listed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EpubSizes {
    pub epub3: i64,
    pub images: i64,
    pub noimages: i64,
}

/// The index, opened read-only.
pub struct Index {
    db: Connection,
}

/// Columns of a search result, in the order [`result_line`] reads them.
const COLUMNS: &str = "id,title,authors,author_years,others,language,type,issued,downloads,epub3_bytes,epub_noimages_bytes,other_years";

/// What a search looks at.
#[derive(Debug, Clone, PartialEq)]
pub enum Query {
    /// The author field contains this text.
    Author(String),
    /// The title contains every word.
    Title(Vec<String>),
    /// Title, authors, subjects, bookshelves or contributors together contain every word.
    Any(Vec<String>),
}

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening the Project Gutenberg index {} (build it with `index`)", path.display()))?;
        Ok(Index { db })
    }

    pub fn credits(&self, id: i64) -> Result<Option<Credits>> {
        let q = "select title, authors, author_years, issued, others, other_years, language, rights from books where id=?";
        Ok(self.db.query_row(q, [id], |r| Ok(Credits { title: r.get(0)?, authors: r.get(1)?, author_years: r.get(2)?, issued: r.get(3)?, others: r.get(4)?, other_years: r.get(5)?, language: r.get(6)?, rights: r.get(7)? })).optional()?)
    }

    pub fn epub_sizes(&self, id: i64) -> Result<EpubSizes> {
        let q = "select epub3_bytes, epub_images_bytes, epub_noimages_bytes from books where id=?";
        let size = |r: &rusqlite::Row, i| r.get::<_, Option<i64>>(i).map(|v| v.unwrap_or(0));
        let row = self.db.query_row(q, [id], |r| Ok(EpubSizes { epub3: size(r, 0)?, images: size(r, 1)?, noimages: size(r, 2)? })).optional()?;
        Ok(row.unwrap_or_default())
    }

    /// Run a search, most downloaded first, and print one line per book and a count.
    /// `all` includes books that are not English text.
    pub fn search(&self, query: &Query, all: bool, limit: i64, out: &mut dyn Write) -> Result<usize> {
        let filter = if all { "" } else { " and language='en' and type='Text'" };
        let (condition, patterns): (String, Vec<String>) = match query {
            Query::Author(name) => ("authors like ?".to_string(), vec![format!("%{name}%")]),
            Query::Title(words) => (vec!["title like ?"; words.len()].join(" and "), words.iter().map(|w| format!("%{w}%")).collect()),
            Query::Any(words) => (
                vec!["(title||' '||authors||' '||subjects||' '||bookshelves||' '||others) like ?"; words.len()].join(" and "),
                words.iter().map(|w| format!("%{w}%")).collect(),
            ),
        };
        if patterns.is_empty() {
            bail!("nothing to search for");
        }
        let sql = format!("select {COLUMNS} from books where {condition} {filter} order by downloads desc limit ?");
        let mut bound: Vec<rusqlite::types::Value> = patterns.into_iter().map(Into::into).collect();
        bound.push(limit.into());
        let mut stmt = self.db.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(bound))?;
        let mut n = 0;
        while let Some(r) = rows.next()? {
            writeln!(out, "{}", result_line(r)?)?;
            n += 1;
        }
        writeln!(out, "-- {n} rows")?;
        Ok(n)
    }

    /// Print every field of the given ebooks.
    pub fn show(&self, ids: &[i64], out: &mut dyn Write) -> Result<()> {
        let mut stmt = self.db.prepare("select * from books where id=?")?;
        let names: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
        for id in ids {
            let mut rows = stmt.query([id])?;
            let Some(r) = rows.next()? else {
                writeln!(out, "{id} NOT FOUND")?;
                continue;
            };
            for (k, name) in names.iter().enumerate() {
                writeln!(out, "{:<20} {}", name, show_value(r.get_ref(k)?))?;
            }
            writeln!(out)?;
        }
        Ok(())
    }

    /// Validate a selection file (`curation/*.jsonl`): every line a complete entry, naming an
    /// English text with an EPUB that is public domain in the USA. Prints one line per entry
    /// against Gutenberg's own title and author, then a summary. Returns the number of problems.
    pub fn check_selection(&self, path: &Path, out: &mut dyn Write) -> Result<usize> {
        let content = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut seen: HashMap<String, usize> = HashMap::new();
        let (mut errs, mut n, mut total_img, mut total_no) = (0usize, 0usize, 0i64, 0i64);
        let q = "select title,authors,language,type,epub3_bytes,epub_noimages_bytes,epub_images_bytes,rights from books where id=?";
        let mut stmt = self.db.prepare(q)?;
        for (ln, line) in py::lines(&content) {
            let line = py::strip(line);
            if line.is_empty() {
                continue;
            }
            let e: Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(ex) => {
                    writeln!(out, "line {ln}: bad JSON: {ex}")?;
                    errs += 1;
                    continue;
                }
            };
            let Some(e) = e.as_object() else { bail!("{} line {ln}: an entry must be a JSON object", path.display()) };
            n += 1;
            let mut problem = |msg: String| -> Result<()> {
                errs += 1;
                Ok(writeln!(out, "line {ln}: {msg}")?)
            };
            for k in ["pg_id", "author", "author_sort", "title", "year", "form", "tradition", "tier"] {
                if !e.contains_key(k) {
                    problem(format!("missing {k}"))?;
                }
            }
            if !e.get("form").and_then(Value::as_str).is_some_and(|f| FORMS.contains(&f)) {
                problem(format!("bad form {}", py::repr(e.get("form").unwrap_or(&Value::Null))))?;
            }
            if !e.get("tradition").and_then(Value::as_str).is_some_and(|t| TRADITIONS.contains(&t)) {
                problem(format!("bad tradition {}", py::repr(e.get("tradition").unwrap_or(&Value::Null))))?;
            }
            if !e.get("tier").and_then(Value::as_f64).is_some_and(|t| t == 1.0 || t == 2.0 || t == 3.0) {
                problem("bad tier".to_string())?;
            }
            if py::int(e.get("year")).is_none() {
                problem("year must be int".to_string())?;
            }
            let id = e.get("pg_id");
            let shown = py::display(id);
            let key = id.map(Value::to_string).unwrap_or_default();
            if let Some(first) = seen.get(&key) {
                problem(format!("duplicate pg_id {shown} (also line {first})"))?;
            }
            seen.insert(key, ln);
            let bound: rusqlite::types::Value = match id {
                None | Some(Value::Null) => rusqlite::types::Value::Null,
                Some(Value::Bool(b)) => i64::from(*b).into(),
                Some(Value::Number(x)) => x.as_i64().map(Into::into).or_else(|| x.as_f64().map(Into::into)).unwrap_or(rusqlite::types::Value::Null),
                Some(Value::String(s)) => s.clone().into(),
                Some(_) => bail!("{} line {ln}: pg_id must be a number", path.display()),
            };
            let row = stmt
                .query_row([bound], |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                        r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                        r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                        r.get::<_, Option<String>>(7)?,
                    ))
                })
                .optional()?;
            let Some((title, authors, language, kind, epub3, noimages, images, rights)) = row else {
                problem(format!("pg_id {shown} not in catalog"))?;
                continue;
            };
            let or_none = |s: &Option<String>| s.clone().unwrap_or_else(|| "None".to_string());
            let wanted = e.get("language").and_then(Value::as_str).unwrap_or("en");
            if language.as_deref() != Some(wanted) || kind.as_deref() != Some("Text") {
                problem(format!("pg {shown} is {}/{}", or_none(&language), or_none(&kind)))?;
            }
            if epub3 == 0 && noimages == 0 && images == 0 {
                problem(format!("pg {shown} has no EPUB"))?;
            }
            // a file Project Gutenberg distributes by permission is taken only when the entry says so
            let permitted = e.get("copyrighted").and_then(Value::as_bool) == Some(true) && rights.as_deref().unwrap_or("").starts_with("Copyrighted");
            if !permitted && !rights.as_deref().unwrap_or("").contains("Public domain in the USA") {
                problem(format!("pg {shown} rights: {}", or_none(&rights)))?;
            }
            total_img += if epub3 != 0 { epub3 } else { noimages };
            total_no += if noimages != 0 { noimages } else { epub3 };
            let entry_title = e.get("title").map(|t| py::display(Some(t))).unwrap_or_default();
            writeln!(out, "{:>6}  {:<45.45} <= PG: {:.70} / {:.40}", shown, entry_title, or_none(&title), or_none(&authors))?;
        }
        writeln!(
            out,
            "-- {n} entries, {errs} problems; total size with images {:.0} MB, without {:.0} MB",
            total_img as f64 / 1e6,
            total_no as f64 / 1e6
        )?;
        Ok(errs)
    }
}

/// The forms a selection may use.
pub const FORMS: [&str; 11] =
    ["novel", "stories", "poetry", "drama", "essays", "nonfiction", "life-writing", "children", "anthology", "collected-works", "scripture"];
/// The national traditions a selection may use.
pub const TRADITIONS: [&str; 5] = ["British", "American", "Irish", "Other", "World"];

/// `1.4M`, `340K`, or `-` for a size that is missing or zero.
fn size(n: Option<i64>) -> String {
    match n {
        None | Some(0) => "-".to_string(),
        Some(n) if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        Some(n) => format!("{}K", (n as f64 / 1e3) as i64),
    }
}

/// id | downloads | size with images | size without | release date | title | authors (b-d) | contributors
fn result_line(r: &rusqlite::Row) -> rusqlite::Result<String> {
    let text = |i: usize| r.get::<_, Option<String>>(i);
    let or_none = |s: Option<String>| s.unwrap_or_else(|| "None".to_string());
    let (id, downloads): (i64, i64) = (r.get(0)?, r.get(8)?);
    let (authors, years, others) = (text(2)?.unwrap_or_default(), text(3)?.unwrap_or_default(), text(4)?.unwrap_or_default());
    let (language, kind) = (or_none(text(5)?), or_none(text(6)?));
    let years: Vec<&str> = if years.is_empty() { Vec::new() } else { years.split(" | ").collect() };
    let mut credit = String::new();
    if !authors.is_empty() {
        let named: Vec<String> = authors.split(" | ").enumerate().map(|(k, name)| format!("{} ({})", name, years.get(k).copied().unwrap_or(""))).collect();
        credit = named.join("; ");
    }
    if credit.is_empty() {
        credit = "[no author]".to_string();
    }
    let extra = if language == "en" && kind == "Text" { String::new() } else { format!(" [{language}/{kind}]") };
    // contributors with their dates: `trl:Butler, Samuel (1835-1902)`
    let other_years = text(11)?.unwrap_or_default();
    let spans: Vec<&str> = other_years.split(" | ").collect();
    let others = if others.is_empty() { String::new() } else {
        format!(" | {}", others.split(" | ").enumerate().map(|(k, o)| match spans.get(k) { Some(y) if y.trim_matches('-') != "" => format!("{o} ({y})"), _ => o.to_string() }).collect::<Vec<_>>().join(" | "))
    };
    Ok(format!(
        "{id} | dl {downloads} | img {} | noimg {} | {} | {} | {credit}{others}{extra}",
        size(r.get(9)?),
        size(r.get(10)?),
        or_none(text(7)?),
        or_none(text(1)?),
    ))
}

fn show_value(v: ValueRef) -> String {
    match v {
        ValueRef::Null => "None".to_string(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Blob(b) => format!("{b:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<rdf:RDF xml:base="http://www.gutenberg.org/"
  xmlns:dcterms="http://purl.org/dc/terms/" xmlns:pgterms="http://www.gutenberg.org/2009/pgterms/"
  xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dcam="http://purl.org/dc/dcam/"
  xmlns:marcrel="http://id.loc.gov/vocabulary/relators/">
  <pgterms:ebook rdf:about="ebooks/1400">
    <dcterms:title>Great Expectations
A Novel</dcterms:title>
    <dcterms:creator><pgterms:agent rdf:about="2009/agents/37">
      <pgterms:name>Dickens, Charles</pgterms:name>
      <pgterms:birthdate rdf:datatype="http://www.w3.org/2001/XMLSchema#integer">1812</pgterms:birthdate>
      <pgterms:deathdate rdf:datatype="http://www.w3.org/2001/XMLSchema#integer">1870</pgterms:deathdate>
    </pgterms:agent></dcterms:creator>
    <marcrel:ill><pgterms:agent rdf:about="2009/agents/1"><pgterms:name>Stone, Marcus</pgterms:name></pgterms:agent></marcrel:ill>
    <dcterms:language><rdf:Description rdf:nodeID="N1"><rdf:value rdf:datatype="http://purl.org/dc/terms/RFC4646">en</rdf:value></rdf:Description></dcterms:language>
    <dcterms:type><rdf:Description rdf:nodeID="N2"><dcam:memberOf rdf:resource="http://purl.org/dc/terms/DCMIType"/><rdf:value>Text</rdf:value></rdf:Description></dcterms:type>
    <dcterms:subject><rdf:Description rdf:nodeID="N3"><dcam:memberOf rdf:resource="http://purl.org/dc/terms/LCC"/><rdf:value>PR</rdf:value></rdf:Description></dcterms:subject>
    <dcterms:subject><rdf:Description rdf:nodeID="N4"><dcam:memberOf rdf:resource="http://purl.org/dc/terms/LCSH"/><rdf:value>Bildungsromans</rdf:value></rdf:Description></dcterms:subject>
    <pgterms:bookshelf><rdf:Description rdf:nodeID="N5"><rdf:value>Best Books Ever Listings</rdf:value></rdf:Description></pgterms:bookshelf>
    <pgterms:downloads rdf:datatype="http://www.w3.org/2001/XMLSchema#integer">20341</pgterms:downloads>
    <dcterms:issued rdf:datatype="http://www.w3.org/2001/XMLSchema#date">1998-07-01</dcterms:issued>
    <dcterms:rights>Public domain in the USA.</dcterms:rights>
    <dcterms:hasFormat><pgterms:file rdf:about="https://www.gutenberg.org/ebooks/1400.epub3.images"><dcterms:extent rdf:datatype="http://www.w3.org/2001/XMLSchema#integer">14385491</dcterms:extent></pgterms:file></dcterms:hasFormat>
    <dcterms:hasFormat><pgterms:file rdf:about="https://www.gutenberg.org/ebooks/1400.epub.noimages"><dcterms:extent>455183</dcterms:extent></pgterms:file></dcterms:hasFormat>
    <dcterms:hasFormat><pgterms:file rdf:about="https://www.gutenberg.org/ebooks/1400.txt.utf-8"><dcterms:extent>1035000</dcterms:extent></pgterms:file></dcterms:hasFormat>
    <dcterms:hasFormat><pgterms:file rdf:about="https://www.gutenberg.org/files/1400/1400-0.txt"><dcterms:extent>1</dcterms:extent></pgterms:file></dcterms:hasFormat>
  </pgterms:ebook>
</rdf:RDF>"#;

    #[test]
    fn reads_an_rdf_record() {
        let r = parse_rdf(SAMPLE).unwrap().unwrap();
        assert_eq!(r.id, 1400);
        assert_eq!(r.title, "Great Expectations — A Novel");
        assert_eq!(r.authors, "Dickens, Charles");
        assert_eq!(r.author_years, "1812-1870");
        assert_eq!(r.others, "ill:Stone, Marcus");
        assert_eq!((r.language.as_str(), r.kind.as_str()), ("en", "Text"));
        assert_eq!((r.subjects.as_str(), r.locc.as_str()), ("Bildungsromans", "PR"));
        assert_eq!(r.bookshelves, "Best Books Ever Listings");
        assert_eq!((r.downloads, r.issued.as_str()), (20341, "1998-07-01"));
        assert_eq!(r.epub3_bytes, Some(14385491));
        assert_eq!(r.epub_images_bytes, None);
        assert_eq!(r.epub_noimages_bytes, Some(455183));
        assert_eq!(r.txt_bytes, Some(1035000));
        assert_eq!(r.epub3_url.as_deref(), Some("https://www.gutenberg.org/ebooks/1400.epub3.images"));
        assert_eq!(r.epub_images_url, None);
    }

    #[test]
    fn skips_what_is_not_an_ebook() {
        assert_eq!(parse_rdf("<a><b></a>").unwrap(), None);
        assert_eq!(parse_rdf("<a/>").unwrap(), None);
    }

    #[test]
    fn ebook_numbers() {
        assert_eq!(ebook_number("ebooks/1400"), Some(1400));
        assert_eq!(ebook_number("http://x/ebooks/x/ebooks/77.rdf"), Some(77));
        assert_eq!(ebook_number("ebooks/"), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(size(None), "-");
        assert_eq!(size(Some(0)), "-");
        assert_eq!(size(Some(999_999)), "999K");
        assert_eq!(size(Some(1_450_000)), "1.4M");
        assert_eq!(size(Some(14_385_491)), "14.4M");
    }
}
