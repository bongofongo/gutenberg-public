//! Sanity-check every downloaded EPUB: it opens, has real text, is in English and is not full of
//! undecodable characters. Findings are cached in `data/verify.json` by file checksum.
use crate::merge::Entry;
use crate::{py, Out, Paths};
use anyhow::{Context, Result};
use library_core::pyjson;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

/// What was measured in one EPUB.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Findings {
    /// Characters of text once markup is removed.
    pub chars: u64,
    /// Replacement characters (U+FFFD) in that text.
    pub fffd: u64,
    /// Content documents (not table-of-contents or navigation files).
    pub docs: u64,
    /// Links to other Project Gutenberg books.
    pub links: u64,
    pub title: String,
    pub lang: String,
}

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a valid pattern"))
}

/// Measure one EPUB.
pub fn check(path: &Path) -> Result<Findings> {
    static TAG: OnceLock<Regex> = OnceLock::new();
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static LANG: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    let tag = regex(&TAG, r"<[^>]+>");
    let title = regex(&TITLE, r"<dc:title[^>]*>([^<]*)");
    let lang = regex(&LANG, r"<dc:language[^>]*>([^<]*)");
    let link = regex(&LINK, r#"href="https?://www\.gutenberg\.org/(?:ebooks|files|cache)/\d+"#);

    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let names: Vec<String> = (0..zip.len()).map(|i| zip.by_index_raw(i).map(|f| f.name().to_string())).collect::<std::result::Result<_, _>>()?;
    let mut read = |name: &str| -> Result<String> {
        let mut bytes = Vec::new();
        zip.by_name(name)?.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let mut out = Findings::default();
    let opf = match names.iter().find(|n| n.ends_with(".opf")) {
        Some(name) => read(name)?,
        None => String::new(),
    };
    let first = |re: &Regex| re.captures(&opf).map_or("", |c| c.get(1).map_or("", |m| m.as_str()));
    out.title = unescape(first(title));
    out.lang = first(lang).to_string();
    for name in &names {
        let lower = name.to_lowercase();
        if ![".html", ".xhtml", ".htm"].iter().any(|ext| lower.ends_with(ext)) || lower.contains("toc") || lower.contains("nav") {
            continue;
        }
        let text = read(name)?;
        out.links += link.find_iter(&text).count() as u64;
        let body = tag.replace_all(&text, " ");
        out.docs += 1;
        out.chars += body.chars().count() as u64;
        out.fffd += body.matches('\u{fffd}').count() as u64;
    }
    Ok(out)
}

/// Replace HTML character references (`&amp;`, `&#233;`, `&eacute`) by the characters they name,
/// following the HTML5 rules for references that lack their semicolon or name an invalid character.
pub fn unescape(s: &str) -> String {
    static CHARREF: OnceLock<Regex> = OnceLock::new();
    let charref = regex(&CHARREF, r"&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\x0c <&#;]{1,32};?)");
    if !s.contains('&') {
        return s.to_string();
    }
    charref.replace_all(s, |c: &regex::Captures| replace_charref(&c[1])).into_owned()
}

fn replace_charref(s: &str) -> String {
    if let Some(number) = s.strip_prefix('#') {
        let digits = number.trim_end_matches(';');
        let parsed = match digits.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => digits.parse::<u32>(),
        };
        // A number too large to parse is certainly beyond the last code point.
        let n = parsed.unwrap_or(u32::MAX);
        if let Some(c) = windows_1252(n) {
            return c.to_string();
        }
        if (0xD800..=0xDFFF).contains(&n) || n > 0x10FFFF {
            return "\u{fffd}".to_string();
        }
        if invalid_codepoint(n) {
            return String::new();
        }
        return char::from_u32(n).map(String::from).unwrap_or_default();
    }
    let named = |name: &str| htmlize::ENTITIES.get(format!("&{name}").as_bytes()).map(|v| String::from_utf8_lossy(v).into_owned());
    if let Some(found) = named(s) {
        return found;
    }
    // The longest known name the reference starts with.
    let cuts: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    for &cut in cuts.iter().skip(2).rev() {
        if let Some(found) = named(&s[..cut]) {
            return found + &s[cut..];
        }
    }
    format!("&{s}")
}

/// Numeric references that browsers read as Windows-1252 rather than as the control codes they name.
fn windows_1252(n: u32) -> Option<char> {
    Some(match n {
        0x00 => '\u{fffd}',
        0x0d => '\r',
        0x80 => '\u{20ac}',
        0x81 => '\u{81}',
        0x82 => '\u{201a}',
        0x83 => '\u{0192}',
        0x84 => '\u{201e}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02c6}',
        0x89 => '\u{2030}',
        0x8a => '\u{0160}',
        0x8b => '\u{2039}',
        0x8c => '\u{0152}',
        0x8d => '\u{8d}',
        0x8e => '\u{017d}',
        0x8f => '\u{8f}',
        0x90 => '\u{90}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201c}',
        0x94 => '\u{201d}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02dc}',
        0x99 => '\u{2122}',
        0x9a => '\u{0161}',
        0x9b => '\u{203a}',
        0x9c => '\u{0153}',
        0x9d => '\u{9d}',
        0x9e => '\u{017e}',
        0x9f => '\u{0178}',
        _ => return None,
    })
}

/// Code points a numeric reference may not name; such a reference disappears.
fn invalid_codepoint(n: u32) -> bool {
    matches!(n, 0x1..=0x8 | 0xe..=0x1f | 0x7f..=0x9f | 0xfdd0..=0xfdef | 0xb) || (n & 0xfffe == 0xfffe && n <= 0x10ffff)
}

/// `data/verify.json`: findings (or `{"error": ...}`) and the checksum they belong to, by book id.
pub type Cache = Map<String, Value>;

/// Keys of a JSON object in numeric order.
fn by_number(map: &Map<String, Value>) -> Result<Vec<(i64, &String)>> {
    let mut keys: Vec<(i64, &String)> =
        map.keys().map(|k| Ok((k.trim().parse::<i64>().with_context(|| format!("{k:?} is not a book id"))?, k))).collect::<Result<_>>()?;
    keys.sort_by_key(|(n, _)| *n);
    Ok(keys)
}

/// Check the downloads that are new or changed since the last run and add them to the cache.
/// Returns how many were checked.
pub fn refresh(cache: &mut Cache, state: &Map<String, Value>, downloads: &Path) -> Result<usize> {
    let mut checked = 0;
    for (_, id) in by_number(state)? {
        let st = &state[id];
        if py::falsy(st.get("ok")) {
            continue;
        }
        let sha = st.get("sha256").with_context(|| format!("download state of {id} has no sha256"))?;
        if cache.get(id).and_then(|c| c.get("sha256")) == Some(sha) {
            continue;
        }
        let file = st.get("file").and_then(Value::as_str).with_context(|| format!("download state of {id} has no file"))?;
        let mut r = match check(&downloads.join(file)) {
            Ok(f) => json!({"chars": f.chars, "fffd": f.fffd, "docs": f.docs, "links": f.links, "title": f.title, "lang": f.lang}),
            Err(e) => json!({"error": e.to_string()}),
        };
        r["sha256"] = sha.clone();
        cache.insert(id.clone(), r);
        checked += 1;
    }
    Ok(checked)
}

/// The reasons a book's findings look wrong; empty when it looks fine.
pub fn suspicions(r: &Value) -> Vec<String> {
    if let Some(error) = r.get("error") {
        return vec![format!("ERROR {}", py::display(Some(error)))];
    }
    let n = |k: &str| r.get(k).and_then(Value::as_i64).unwrap_or(0);
    let (chars, links, fffd) = (n("chars"), n("links"), n("fffd"));
    let lang = r.get("lang").and_then(Value::as_str).unwrap_or("");
    let mut why = Vec::new();
    if chars < 15_000 {
        why.push(format!("very little text ({chars} chars)"));
    }
    if links > 8 && chars < 60_000 {
        why.push(format!("looks like a link/index page ({links} PG links)"));
    }
    if fffd > 10 {
        why.push(format!("{fffd} replacement chars"));
    }
    // English, or the Greek the library also keeps
    if !["en", "el", "grc"].iter().any(|l| lang.to_lowercase().starts_with(l)) {
        why.push(format!("lang={lang}"));
    }
    why
}

/// Verify the downloads, rewrite `data/verify.json`, and print the suspicious books and a count.
/// Returns the number flagged.
pub fn run(paths: &Paths, out: Out) -> Result<usize> {
    let state = crate::download::read_state(&paths.downloads)?;
    let merged = crate::merge::read_merged(&paths.data.join("merged.json"))?;
    let merged: HashMap<i64, &Entry> = merged.iter().filter_map(|e| py::int(e.get("pg_id")).map(|id| (id, e))).collect();
    let cache_path = paths.data.join("verify.json");
    let mut cache: Cache = if cache_path.exists() {
        serde_json::from_str(&std::fs::read_to_string(&cache_path)?).with_context(|| format!("reading {}", cache_path.display()))?
    } else {
        Cache::new()
    };
    refresh(&mut cache, &state, &paths.downloads)?;
    std::fs::write(&cache_path, pyjson::dumps(&Value::Object(cache.clone()), None, true)).with_context(|| format!("writing {}", cache_path.display()))?;

    let mut bad = 0;
    for (id, key) in by_number(&cache)? {
        let Some(e) = merged.get(&id) else { continue };
        let why = suspicions(&cache[key]);
        if why.is_empty() {
            continue;
        }
        bad += 1;
        let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
        writeln!(out, "{key} | {} | {} | t{} | {}", text("author_sort"), py::head(text("title"), 50), py::display(e.get("tier")), why.join("; "))?;
    }
    writeln!(out, "-- checked {}, flagged {bad}", cache.len())?;
    Ok(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes_like_html5() {
        assert_eq!(unescape("Tom &amp; Jerry &lt;3 &quot;x&quot; &apos;y&apos;"), "Tom & Jerry <3 \"x\" 'y'");
        assert_eq!(unescape("caf&#233; &#xE9; &#XE9 &eacute; &eacute"), "café é é é é");
        assert_eq!(unescape("&notit; &notin; &amp &ampere;"), "¬it; ∉ & &ere;");
        assert_eq!(unescape("&unknown; & alone &#; &"), "&unknown; & alone &#; &");
        assert_eq!(unescape("&#150; &#x80; &#0; &#1; &#xD800; &#x110000; &#99999999999;"), "– € \u{fffd}  \u{fffd} \u{fffd} \u{fffd}");
        assert_eq!(unescape("no references"), "no references");
    }

    #[test]
    fn flags_suspicious_findings() {
        assert!(suspicions(&json!({"chars": 200000, "fffd": 0, "docs": 9, "links": 1, "title": "T", "lang": "en-GB"})).is_empty());
        assert_eq!(
            suspicions(&json!({"chars": 9000, "fffd": 11, "docs": 1, "links": 9, "title": "T", "lang": "fr"})),
            ["very little text (9000 chars)", "looks like a link/index page (9 PG links)", "11 replacement chars", "lang=fr"]
        );
        assert_eq!(suspicions(&json!({"error": "not a zip"})), ["ERROR not a zip"]);
    }
}
