//! Put a different cover on a copy of an EPUB. Nothing else in the book changes: the new image is
//! added beside the old one, the package file is pointed at it, and Project Gutenberg's one-image
//! cover page (if the book has one) is made to show it.
use crate::{anyhow, Context, Result};
use regex::Regex;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

fn re(p: &str) -> Regex { Regex::new(p).expect("valid pattern") }

fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && s.is_char_boundary(i + 1) && s.is_char_boundary(i + 3) {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) { out.push(v); i += 3; continue; }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// Percent-encode as Python's `urllib.parse.quote` does (letters, digits and `_.-~/` stay).
fn quote(s: &str) -> String {
    let mut out = String::new();
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"_.-~/".contains(&c) { out.push(c as char); } else { out.push_str(&format!("%{c:02X}")); }
    }
    out
}
fn dirname(p: &str) -> &str { p.rsplit_once('/').map(|(d, _)| d).unwrap_or("") }
fn basename(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
fn join(dir: &str, name: &str) -> String { if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") } }
fn normpath(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg { "" | "." => {} ".." => { if parts.last().is_some_and(|l| *l != "..") { parts.pop(); } else { parts.push(".."); } } s => parts.push(s) }
    }
    parts.join("/")
}

/// `ext` is `jpg` or `png`; `size` is the image's width and height, used to fix the cover page's proportions.
pub fn set_cover(epub: &[u8], image: &[u8], ext: &str, size: Option<(u32, u32)>) -> Result<Vec<u8>> {
    let mut zin = zip::ZipArchive::new(Cursor::new(epub)).context("not a zip file")?;
    let read = |z: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str| -> Result<Vec<u8>> {
        let mut f = z.by_name(name).with_context(|| format!("{name} is missing from the EPUB"))?;
        let mut v = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut v)?;
        Ok(v)
    };
    let container = String::from_utf8_lossy(&read(&mut zin, "META-INF/container.xml")?).into_owned();
    let opf_name = re(r#"full-path="([^"]+)""#).captures(&container).ok_or_else(|| anyhow!("no package file named in container.xml"))?[1].to_string();
    let mut opf = String::from_utf8(read(&mut zin, &opf_name)?).context("the package file is not UTF-8")?;

    let media = if ext == "png" { "image/png" } else { "image/jpeg" };
    let meta = re(r#"<(?:opf:)?meta\b[^>]*\bname="cover"[^>]*>"#).find(&opf).map(|m| m.as_str().to_string());
    let cid = meta.as_ref().and_then(|m| re(r#"content="([^"]+)""#).captures(m).map(|c| c[1].to_string()));
    let mut tag = cid.as_ref().and_then(|c| re(&format!(r#"<(?:opf:)?item\b[^>]*\bid="{}"[^>]*>"#, regex::escape(c))).find(&opf).map(|m| m.as_str().to_string()));
    if tag.is_none() {
        tag = re(r#"<(?:opf:)?item\b[^>]*properties="[^"]*cover-image[^"]*"[^>]*>"#).find(&opf).map(|m| m.as_str().to_string());
    }
    let v3 = re(r#"<(?:opf:)?package\b[^>]*version="3"#).is_match(&opf);
    let old_href = tag.as_ref().and_then(|t| re(r#"href="([^"]+)""#).captures(t).map(|c| unquote(&c[1]))).unwrap_or_default();
    let new_href = join(dirname(&old_href), &format!("library-cover.{ext}"));
    let item = format!(r#"<item href="{new_href}" id="library-cover" media-type="{media}"{}/>"#, if v3 { r#" properties="cover-image""# } else { "" });
    match &tag {
        Some(t) => {
            // the old item stays in the manifest, but no longer claims to be the cover
            let stripped = re(r#"\s*properties="([^"]*)""#).replace(t, |c: &regex::Captures| {
                let rest: Vec<&str> = c[1].split_whitespace().filter(|w| *w != "cover-image").collect();
                if rest.is_empty() { String::new() } else { format!(r#" properties="{}""#, rest.join(" ")) }
            }).into_owned();
            opf = opf.replacen(t.as_str(), &(stripped + &item), 1);
        }
        None => opf = re(r"(</(?:opf:)?manifest>)").replace(&opf, |c: &regex::Captures| format!("{item}{}", &c[1])).into_owned(),
    }
    const META: &str = r#"<meta name="cover" content="library-cover"/>"#;
    match &meta {
        Some(m) => opf = opf.replacen(m.as_str(), META, 1),
        None => opf = re(r"(</(?:opf:)?metadata>)").replace(&opf, |c: &regex::Captures| format!("{META}{}", &c[1])).into_owned(),
    }
    let new_name = normpath(&join(dirname(&opf_name), &new_href));
    let old_base = basename(&old_href).to_string();
    let new_base = format!("library-cover.{ext}");

    let mut out = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(epub.len() + image.len() + 4096)));
    for i in 0..zin.len() {
        let mut f = zin.by_index(i)?;
        let name = f.name().to_string();
        let mut opts = SimpleFileOptions::default().compression_method(match f.compression() {
            _ if name == "mimetype" => CompressionMethod::Stored,
            CompressionMethod::Stored => CompressionMethod::Stored,
            _ => CompressionMethod::Deflated,
        });
        if let Some(t) = f.last_modified() { opts = opts.last_modified_time(t); }
        if let Some(mode) = f.unix_mode() { opts = opts.unix_permissions(mode); }
        if f.is_dir() { out.add_directory(name, opts)?; continue; }
        let mut data = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut data)?;
        drop(f);
        let lower = name.to_lowercase();
        if name == opf_name {
            data = opf.clone().into_bytes();
        } else if !old_base.is_empty() && (lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm")) && data.len() < 6000
            && (contains(&data, b"x-ebookmaker-cover") || contains(&data, b"x-ebookmaker-wrapper")) {
            // Gutenberg's one-image page that shows the cover
            let mut text = String::from_utf8_lossy(&data).into_owned();
            let quoted = quote(&old_base);
            if text.contains(&old_base) || text.contains(&quoted) {
                text = text.replace(&quoted, &new_base).replace(&old_base, &new_base);
                if let Some((w, h)) = size {
                    text = re(r#"viewBox="0 0 \d+ \d+""#).replace(&text, format!(r#"viewBox="0 0 {w} {h}""#).as_str()).into_owned();
                    text = re(r#"<image width="\d+" height="\d+""#).replace(&text, format!(r#"<image width="{w}" height="{h}""#).as_str()).into_owned();
                }
                data = text.into_bytes();
            }
        }
        out.start_file(name, opts)?;
        out.write_all(&data)?;
    }
    out.start_file(new_name, crate::zipw::stored())?;
    out.write_all(image)?;
    Ok(out.finish()?.into_inner())
}

fn contains(hay: &[u8], needle: &[u8]) -> bool { hay.windows(needle.len()).any(|w| w == needle) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(normpath("OEBPS/./images/../library-cover.jpg"), "OEBPS/library-cover.jpg");
        assert_eq!(join(dirname("cover.jpg"), "x.jpg"), "x.jpg");
        assert_eq!(unquote("a%20b%2Fc"), "a b/c");
        assert_eq!(unquote("100%"), "100%");
        assert_eq!(quote("a b@c.jpg"), "a%20b%40c.jpg");
    }
}
