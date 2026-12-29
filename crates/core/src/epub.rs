//! Change a copy of an EPUB: a different cover, or tidier metadata. For a cover: Nothing else in the book changes: the new image is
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

/// What a tidied copy says about itself; taken from the catalog.
pub struct Meta<'a> {
    pub title: String,
    pub title_sort: String,
    pub author: &'a str,
    pub author_sort: &'a str,
    /// Year of first publication.
    pub year: i32,
    pub description: &'a str,
    /// The set this volume belongs to and its place in it.
    pub series: Option<(&'a str, u32)>,
    /// Who put the book into English, when the catalog knows and the file may not say.
    pub translator: Option<&'a str>,
}

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

/// "Great Expectations, The" style key: the leading article goes to the end.
pub fn title_sort(title: &str) -> String {
    for a in ["The ", "A ", "An "] {
        if let Some(rest) = title.strip_prefix(a) { if !rest.is_empty() { return format!("{rest}, {}", a.trim_end()); } }
    }
    title.to_string()
}

/// Rewrite the package file's description of the book. Only the metadata block changes.
pub fn tidy_opf(opf: &str, m: &Meta) -> Result<String> {
    let v3 = re(r#"<(?:opf:)?package\b[^>]*version="3"#).is_match(opf);
    let close = re(r"</(?:opf:)?metadata>").find(opf).ok_or_else(|| anyhow!("the package file has no metadata block"))?;
    let (mut head, tail) = (opf[..close.start()].to_string(), &opf[close.start()..]);
    let mut add: Vec<String> = Vec::new();

    // title
    let title = re(r"(?s)<dc:title\b([^>]*)>.*?</dc:title>");
    match title.captures(&head) {
        Some(c) => { let new = format!("<dc:title{}>{}</dc:title>", &c[1], esc(&m.title)); let r = c.get(0).unwrap().range(); head.replace_range(r, &new); }
        None => add.push(format!("<dc:title>{}</dc:title>", esc(&m.title))),
    }

    // author and the name it is shelved under
    let creator = re(r"(?s)<dc:creator\b([^>]*)>.*?</dc:creator>");
    match creator.captures(&head) {
        Some(c) => {
            let (range, mut attrs) = (c.get(0).unwrap().range(), c[1].to_string());
            let file_as = re(r#"\s+opf:file-as="[^"]*""#);
            if v3 {
                attrs = file_as.replace(&attrs, "").into_owned();
                let id = match re(r#"\bid="([^"]+)""#).captures(&attrs) { Some(i) => i[1].to_string(), None => { attrs.push_str(r#" id="library-author""#); "library-author".to_string() } };
                let new = format!("<dc:creator{attrs}>{}</dc:creator>", esc(m.author));
                let refine = format!(r##"<meta property="file-as" refines="#{id}">{}</meta>"##, esc(m.author_sort));
                let old = re(r"(?s)<meta\b[^>]*>[^<]*</meta>").find_iter(&head).find(|x| x.as_str().contains(r#"property="file-as""#) && x.as_str().contains(&format!(r##"refines="#{id}""##))).map(|x| x.range());
                // later text first, so the earlier range stays valid
                match old {
                    Some(o) if o.start > range.start => { head.replace_range(o, &refine); head.replace_range(range, &new); }
                    Some(o) => { head.replace_range(range, &new); head.replace_range(o, &refine); }
                    None => head.replace_range(range, &format!("{new}{refine}")),
                }
            } else {
                let named = opf.contains("xmlns:opf=");
                attrs = file_as.replace(&attrs, "").into_owned();
                if named { attrs.push_str(&format!(r#" opf:file-as="{}""#, esc(m.author_sort))); }
                head.replace_range(range, &format!("<dc:creator{attrs}>{}</dc:creator>", esc(m.author)));
            }
        }
        None if v3 => add.push(format!(r##"<dc:creator id="library-author">{}</dc:creator><meta property="file-as" refines="#library-author">{}</meta>"##, esc(m.author), esc(m.author_sort))),
        None if opf.contains("xmlns:opf=") => add.push(format!(r#"<dc:creator opf:file-as="{}">{}</dc:creator>"#, esc(m.author_sort), esc(m.author))),
        None => add.push(format!("<dc:creator>{}</dc:creator>", esc(m.author))),
    }

    // the date readers sort by: first publication, not the day the file was made. A date
    // before the year 1 cannot be written in the form readers expect, so it is left alone.
    if m.year >= 1 {
        let year = format!("{:04}", m.year);
        let date = re(r"(?s)<dc:date\b([^>]*)>.*?</dc:date>");
        let pick = date.captures_iter(&head).find(|c| c[1].contains(r#"opf:event="publication""#)).or_else(|| date.captures(&head)).map(|c| (c.get(0).unwrap().range(), c[1].to_string()));
        match pick {
            Some((r, attrs)) => head.replace_range(r, &format!("<dc:date{attrs}>{year}</dc:date>")),
            None => add.push(format!("<dc:date>{year}</dc:date>")),
        }
    }

    // name the translator when the file does not
    if let Some(t) = m.translator.filter(|t| !t.is_empty()) {
        let surname = t.split(" and ").next().unwrap_or(t).split_whitespace().last().unwrap_or(t);
        if !head.contains(&esc(surname)) {
            if v3 { add.push(format!(r##"<dc:contributor id="library-translator">{}</dc:contributor><meta property="role" refines="#library-translator" scheme="marc:relators">trl</meta>"##, esc(t))); }
            else if opf.contains("xmlns:opf=") { add.push(format!(r#"<dc:contributor opf:role="trl">{}</dc:contributor>"#, esc(t))); }
            else { add.push(format!("<dc:contributor>{}</dc:contributor>", esc(t))); }
        }
    }
    if !m.description.is_empty() && !head.contains("<dc:description") { add.push(format!("<dc:description>{}</dc:description>", esc(m.description))); }
    if m.title_sort != m.title && !head.contains(r#"name="calibre:title_sort""#) { add.push(format!(r#"<meta name="calibre:title_sort" content="{}"/>"#, esc(&m.title_sort))); }
    if let Some((name, n)) = m.series {
        if !head.contains("calibre:series") {
            add.push(format!(r#"<meta name="calibre:series" content="{}"/><meta name="calibre:series_index" content="{n}"/>"#, esc(name)));
        }
        if v3 && !head.contains("belongs-to-collection") {
            add.push(format!(r##"<meta property="belongs-to-collection" id="library-series">{}</meta><meta refines="#library-series" property="collection-type">set</meta><meta refines="#library-series" property="group-position">{n}</meta>"##, esc(name)));
        }
    }
    Ok(format!("{head}{}{tail}", add.concat()))
}

/// A copy of the EPUB whose package file describes it as the catalog does. The text is untouched.
pub fn set_metadata(epub: &[u8], m: &Meta) -> Result<Vec<u8>> {
    let mut zin = zip::ZipArchive::new(Cursor::new(epub)).context("not a zip file")?;
    let text = |z: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str| -> Result<String> {
        let mut f = z.by_name(name).with_context(|| format!("{name} is missing from the EPUB"))?;
        let mut v = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut v)?;
        String::from_utf8(v).with_context(|| format!("{name} is not UTF-8"))
    };
    let container = text(&mut zin, "META-INF/container.xml")?;
    let opf_name = re(r#"full-path="([^"]+)""#).captures(&container).ok_or_else(|| anyhow!("no package file named in container.xml"))?[1].to_string();
    let opf = tidy_opf(&text(&mut zin, &opf_name)?, m)?;
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(epub.len() + 4096)));
    for i in 0..zin.len() {
        let f = zin.by_index_raw(i)?;
        if f.name() == opf_name {
            let mut opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            if let Some(t) = f.last_modified() { opts = opts.last_modified_time(t); }
            drop(f);
            out.start_file(opf_name.clone(), opts)?;
            out.write_all(opf.as_bytes())?;
        } else {
            // every other entry is carried over byte for byte
            out.raw_copy_file(f)?;
        }
    }
    Ok(out.finish()?.into_inner())
}

fn contains(hay: &[u8], needle: &[u8]) -> bool { hay.windows(needle.len()).any(|w| w == needle) }

#[cfg(test)]
mod tests {
    use super::*;
    fn meta<'a>() -> Meta<'a> {
        Meta { title: "The History & Adventures, vol. 2".into(), title_sort: "History & Adventures, vol. 2, The".into(), author: "Lord Acton", author_sort: "Acton, Lord", year: 1759, translator: None,
               description: "A <short> note", series: Some(("The History & Adventures", 2)) }
    }
    #[test]
    fn tidy_v3() {
        let opf = r##"<package version="3.0"><metadata><dc:creator id="author_0">Baron Acton</dc:creator><meta property="file-as" refines="#author_0">Acton, Baron</meta><dc:title>Long / Title</dc:title><dc:date>1995-01-01</dc:date></metadata><manifest/></package>"##;
        let out = tidy_opf(opf, &meta()).unwrap();
        assert!(out.contains(r##"<dc:creator id="author_0">Lord Acton</dc:creator><meta property="file-as" refines="#author_0">Acton, Lord</meta>"##));
        assert!(out.contains("<dc:title>The History &amp; Adventures, vol. 2</dc:title><dc:date>1759</dc:date>"));
        assert!(out.contains("<dc:description>A &lt;short&gt; note</dc:description>"));
        assert!(out.contains(r##"<meta refines="#library-series" property="group-position">2</meta></metadata><manifest/>"##));
        assert!(!out.contains("Baron") && !out.contains("1995"));
    }
    #[test]
    fn tidy_v2_and_no_author() {
        let opf = r#"<package xmlns:opf="x" version="2.0"><metadata><dc:creator opf:file-as="Acton, Baron">Baron Acton</dc:creator><dc:title>T</dc:title><dc:date opf:event="publication">2011-10-07</dc:date><dc:date opf:event="conversion">2026</dc:date></metadata></package>"#;
        let out = tidy_opf(opf, &meta()).unwrap();
        assert!(out.contains(r#"<dc:creator opf:file-as="Acton, Lord">Lord Acton</dc:creator>"#));
        assert!(out.contains(r#"<dc:date opf:event="publication">1759</dc:date><dc:date opf:event="conversion">2026</dc:date>"#));
        assert!(out.contains(r#"<meta name="calibre:series_index" content="2"/>"#) && !out.contains("belongs-to-collection"));
        let bare = tidy_opf(r#"<package version="3.0"><metadata><dc:title>T</dc:title></metadata></package>"#, &meta()).unwrap();
        assert!(bare.contains(r##"<dc:creator id="library-author">Lord Acton</dc:creator><meta property="file-as" refines="#library-author">Acton, Lord</meta>"##));
        assert_eq!(title_sort("A Tale"), "Tale, A");
        assert_eq!(title_sort("Athens"), "Athens");
    }
    #[test]
    fn paths() {
        assert_eq!(normpath("OEBPS/./images/../library-cover.jpg"), "OEBPS/library-cover.jpg");
        assert_eq!(join(dirname("cover.jpg"), "x.jpg"), "x.jpg");
        assert_eq!(unquote("a%20b%2Fc"), "a b/c");
        assert_eq!(unquote("100%"), "100%");
        assert_eq!(quote("a b@c.jpg"), "a%20b%40c.jpg");
    }
}
