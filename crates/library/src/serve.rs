//! `library serve`: the library in a browser, and as an OPDS catalog for reading apps.
//!
//! Everything a visitor can do is a plain GET (browse, search, download a book or a zip with a cover
//! set applied). Changing anything (cover picks, your lists, copying to a folder on this machine)
//! is a POST that is only accepted from this machine and from the page itself.
use crate::browse::{haystacks, search};
use crate::out::plural;
use crate::{export, my, say, Ctx, ServeArgs};
use anyhow::{anyhow, bail, Context, Result};
use library_core::covers::{auto_key, choose, dress, CoverIndex, CoverStore, Picks, Style};
use library_core::git::BookSource;
use library_core::lists::{Collections, Filter, Resolver, Selector, MINE_GROUP};
use library_core::{mb, Book, Library};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};
use crate::http::{Body, Request, Response};

const PAGE: &str = include_str!("page.html");

struct App<'a> {
    lib: &'a Library,
    books: &'a [Book],
    resolver: Resolver<'a>,
    hay: HashMap<u32, String>,
    covers: CoverIndex,
    cols: RwLock<Collections>,
    store: CoverStore<'a>,
    source: Mutex<BookSource<'a>>,
    style: Style,
    /// Hand out every book with the catalog's metadata written in.
    tidy: bool,
    repository: String,
    counter: AtomicUsize,
}

type Reply = Response;

fn reply(body: impl Into<Vec<u8>>, kind: &str, code: u16) -> Reply { Response::new(code, kind, body).with("Cache-Control", "no-store") }
fn ok_json(v: &Value) -> Reply { reply(v.to_string(), "application/json", 200) }
fn fail(code: u16, msg: &str) -> Reply { reply(msg, "text/plain; charset=utf-8", code) }

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) {
                Ok(v) => { out.push(v); i += 2; }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
pub fn escape_url(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}
struct Query(Vec<(String, String)>);
impl Query {
    fn parse(q: &str) -> Query { Query(q.split('&').filter(|p| !p.is_empty()).map(|p| { let (k, v) = p.split_once('=').unwrap_or((p, "")); (unescape(k), unescape(v)) }).collect()) }
    fn get(&self, k: &str) -> Option<&str> { self.0.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty()) }
    fn all(&self, k: &str) -> Vec<&str> { self.0.iter().filter(|(a, _)| a == k).map(|(_, v)| v.as_str()).collect() }
    fn style(&self, default: Style) -> Style { self.get("covers").and_then(Style::parse).unwrap_or(default) }
}

/// What a request selects: `c=slug` (repeatable) and/or filter fields, the same vocabulary as the command line.
struct Chosen {
    selectors: Vec<Selector>,
    /// The same thing as a query string, for links.
    query: String,
    /// The same thing as command-line arguments.
    command: String,
}
fn selection(q: &Query, cols: &Collections) -> Result<Chosen> {
    let mut slugs = Vec::new();
    let mut parts = Vec::new();
    for n in q.all("c") {
        let slug = cols.find(n)?.slug.clone();
        parts.push(format!("c={}", escape_url(&slug)));
        slugs.push(slug);
    }
    let f = Filter { author: q.get("author").map(String::from), title: q.get("title").map(String::from), tier: q.get("tier").map(String::from), form: q.get("form").map(String::from),
                     tradition: q.get("tradition").map(String::from), from: q.get("from").map(String::from), until: q.get("until").map(String::from), id: q.get("id").map(String::from),
                     worldwide: q.get("worldwide").is_some() };
    f.check()?;
    if slugs.is_empty() && f.is_empty() { bail!("nothing selected"); }
    let mut command = slugs.clone();
    if !f.is_empty() {
        command.push(f.describe());
        for (k, v) in [("author", &f.author), ("title", &f.title), ("tier", &f.tier), ("form", &f.form), ("tradition", &f.tradition), ("from", &f.from), ("until", &f.until), ("id", &f.id)] {
            if let Some(v) = v { parts.push(format!("{k}={}", escape_url(v))); }
        }
        if f.worldwide { parts.push("worldwide=1".into()); }
    }
    Ok(Chosen { selectors: Selector::combine(slugs, f), query: parts.join("&"), command: command.join(" ") })
}

impl<'a> App<'a> {
    fn label(source: &str, kind: &str) -> String {
        let base = match source { "gutenberg" => "In the EPUB now", "standard-ebooks" => "Standard Ebooks", "internet-archive" => "Early edition", "wikimedia" => "Wikimedia Commons", s => s };
        if kind == "title-page" && source != "gutenberg" { format!("{base} (title page)") } else if kind == "binding" && source == "internet-archive" { format!("{base} (binding)") } else { base.to_string() }
    }

    fn book_json(&self, b: &Book, note: Option<&str>, picks: &Picks) -> Value {
        let recs = self.covers.of(b.id);
        let covers: Vec<Value> = recs.iter().map(|r| json!({
            "key": r.key, "label": Self::label(&r.source, &r.kind), "note": r.note, "kind": r.kind, "plain": r.kind == "binding" && r.source == "internet-archive" && r.detail.unwrap_or(0.0) < library_core::covers::DECORATED,
            "thumb": self.store.has(&r.thumb_path()).then(|| format!("/thumb?f={}", escape_url(&r.thumb_path()))),
            "full": (!r.embedded()).then(|| format!("/img?f={}", escape_url(&r.image_path()))),
            "credit": r.credit, "license": r.license, "source_url": r.source_url,
        })).collect();
        let auto: serde_json::Map<String, Value> = Style::ALL.iter().map(|s| (s.name().to_string(), json!(auto_key(recs, *s)))).collect();
        json!({"id": b.id, "title": b.full_title(), "author": b.author, "year": b.year, "form": b.form, "tier": b.tier, "bytes": b.bytes, "note": note.unwrap_or(""),
               "about": b.note, "worldwide": b.worldwide(), "here": self.lib.path(&b.path).exists(), "page": b.gutenberg_page,
               "scan": recs.iter().any(|r| r.key == "gutenberg"), "pick": picks.get(b.id), "auto": auto, "covers": covers})
    }

    /// Fetch the previews of a set in one request, so the page's images come from the cache.
    fn warm(&self, books: &[&Book]) {
        if books.len() > 400 { return; }
        let paths: Vec<String> = books.iter().flat_map(|b| self.covers.of(b.id).iter().map(|r| r.thumb_path())).collect();
        let _ = self.store.files(&paths);
    }

    fn home(&self) -> Value {
        let cols = self.cols.read().unwrap();
        let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
        for c in cols.listed() {
            let bs = self.resolver.collection(c);
            let v = json!({"slug": c.slug, "title": c.title, "description": c.description, "count": bs.len(), "bytes": bs.iter().map(|b| b.bytes).sum::<u64>()});
            match groups.last_mut() { Some((g, list)) if *g == c.group => list.push(v), _ => groups.push((c.group.clone(), vec![v])) }
        }
        // people's own lists first, then from the general to the particular
        const ORDER: [&str; 7] = [MINE_GROUP, "Start here", "Forms", "Periods and movements", "American literature", "Genres and themes", "Authors"];
        groups.sort_by_key(|(g, _)| ORDER.iter().position(|o| o == g).unwrap_or(ORDER.len() - 1));
        let authors: std::collections::HashSet<&str> = self.books.iter().map(|b| b.author_sort.as_str()).collect();
        json!({"repository": self.repository, "books": self.books.len(), "authors": authors.len(), "bytes": self.books.iter().map(|b| b.bytes).sum::<u64>(),
               "worldwide": self.books.iter().filter(|b| b.worldwide()).count(), "style": self.style.name(),
               "designed": self.covers.has_source("standard-ebooks"), "period": self.covers.has_source("internet-archive") || self.covers.has_source("wikimedia"),
               "groups": groups.into_iter().map(|(name, collections)| json!({"name": name, "collections": collections})).collect::<Vec<_>>()})
    }

    fn set(&self, q: &Query) -> Result<Value> {
        let cols = self.cols.read().unwrap();
        let chosen = selection(q, &cols)?;
        let bs = self.resolver.resolve(&chosen.selectors, &cols)?;
        let col = match chosen.selectors.as_slice() { [Selector::Name(n)] => cols.get(n), _ => None };
        self.warm(&bs);
        let picks = Picks::load(self.lib)?;
        Ok(json!({"title": col.map(|c| c.title.clone()).unwrap_or_else(|| format!("Books matching {}", chosen.command)), "description": col.map(|c| c.description.as_str()).unwrap_or(""),
                  "slug": col.map(|c| c.slug.as_str()), "mine": col.is_some_and(|c| c.group == MINE_GROUP), "query": chosen.query, "command": chosen.command,
                  "bytes": bs.iter().map(|b| b.bytes).sum::<u64>(),
                  "books": bs.iter().map(|b| self.book_json(b, col.and_then(|c| c.note(b.id)), &picks)).collect::<Vec<_>>()}))
    }

    fn find(&self, q: &Query) -> Result<Value> {
        let words: Vec<String> = q.get("q").unwrap_or("").split_whitespace().map(String::from).collect();
        let found = search(self.books, &self.hay, &words, &Filter::default());
        let total = found.len();
        let shown: Vec<&Book> = found.into_iter().take(120).collect();
        self.warm(&shown);
        let picks = Picks::load(self.lib)?;
        let ids: Vec<String> = shown.iter().map(|b| b.id.to_string()).collect();
        Ok(json!({"title": format!("“{}”", words.join(" ")), "description": if total > shown.len() { format!("{total} books match; the first {} are shown.", shown.len()) } else { String::new() },
                  "slug": Value::Null, "mine": false, "query": format!("id={}", ids.join(",")), "command": format!("--id {}", ids.join(",")), "bytes": shown.iter().map(|b| b.bytes).sum::<u64>(),
                  "books": shown.iter().map(|b| self.book_json(b, None, &picks)).collect::<Vec<_>>()}))
    }

    /// One book with the cover a set gives it.
    fn dressed(&self, b: &Book, style: Style, picks: &Picks) -> Result<Vec<u8>> {
        let data = {
            let mut src = self.source.lock().unwrap();
            src.prepare(&[b])?;
            src.bytes(b).ok_or_else(|| anyhow!("could not get {}", b.path))?
        };
        Ok(self.finish(b, dress(b, data, choose(self.covers.of(b.id), picks.get(b.id), style), &self.store).0))
    }
    fn finish(&self, b: &Book, data: Vec<u8>) -> Vec<u8> { if self.tidy { library_core::covers::tidy(b, data).0 } else { data } }

    fn zip(&self, q: &Query) -> Result<(std::path::PathBuf, String)> {
        let (chosen, bs) = {
            let cols = self.cols.read().unwrap();
            let chosen = selection(q, &cols)?;
            let bs = self.resolver.resolve(&chosen.selectors, &cols)?;
            (chosen, bs)
        };
        let style = q.get("covers").and_then(Style::parse);
        let picks = Picks::load(self.lib)?;
        let name = match chosen.selectors.as_slice() {
            [Selector::Name(n)] => n.clone(),
            [Selector::Within { collection, .. }] => format!("{collection}-selection"),
            [s, ..] => s.collection().map(|n| format!("{n}-and-more")).unwrap_or("books".into()),
            [] => "books".to_string(),
        } + &style.map(|s| format!("-{s}")).unwrap_or_default();
        self.source.lock().unwrap().prepare(&bs)?;
        if let Some(s) = style {
            let images: Vec<String> = bs.iter().filter_map(|b| choose(self.covers.of(b.id), picks.get(b.id), s)).map(|r| r.image_path()).collect();
            self.store.files(&images)?;
        }
        let tmp = std::env::temp_dir().join(format!("library-serve-{}-{}.zip", std::process::id(), self.counter.fetch_add(1, Ordering::Relaxed)));
        let mut z = library_core::zipw::Writer::new(std::io::BufWriter::new(std::fs::File::create(&tmp)?));
        let flat = q.get("flat").is_some();
        let mut entries: Vec<(String, &Book)> = bs.iter().map(|b| (format!("{name}/{}", export::rel_path(b, flat)), *b)).collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (path, b) in entries {
            let data = match style { Some(s) => self.dressed(b, s, &picks)?, None => self.finish(b, self.source.lock().unwrap().bytes(b).ok_or_else(|| anyhow!("could not get {}", b.path))?) };
            z.add(&path, &data)?;
        }
        z.finish()?;
        Ok((tmp, format!("{name}.zip")))
    }

    fn mutate(&self, path: &str, body: &Value) -> Result<Value> {
        let ids = |v: &Value| -> Vec<u32> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect()).unwrap_or_default() };
        match path {
            "/api/pick" => {
                let id = body["id"].as_u64().context("id missing")? as u32;
                let key = body["key"].as_str();
                if let Some(k) = key {
                    if k != "embedded" && !self.covers.of(id).iter().any(|r| r.key == k) { bail!("book {id} has no cover called {k}"); }
                }
                let mut picks = Picks::load(self.lib)?;
                picks.set(id, key);
                picks.save(self.lib)?;
                Ok(json!({"ok": true}))
            }
            "/api/my" => {
                let list = body["list"].as_str().context("list missing")?;
                let done = match body["op"].as_str() {
                    Some("add") => json!({"added": my::add(self.lib, list, body["title"].as_str(), &ids(&body["ids"]))?, "list": my::slugify(list)}),
                    Some("remove") => json!({"removed": my::remove(self.lib, list, &ids(&body["ids"]))?}),
                    Some("delete") => { my::delete(self.lib, list)?; json!({"deleted": list}) }
                    _ => bail!("unknown operation"),
                };
                *self.cols.write().unwrap() = Collections::load(self.lib)?;
                Ok(done)
            }
            "/api/export" => {
                let q = Query::parse(body["query"].as_str().unwrap_or(""));
                let chosen = selection(&q, &self.cols.read().unwrap())?;
                let to = body["to"].as_str().filter(|s| !s.trim().is_empty()).context("say which folder to copy to")?;
                let o = export::Options { to: to.trim().into(), flat: body["flat"].as_bool().unwrap_or(false), covers: body["covers"].as_str().and_then(Style::parse), tidy: self.tidy, prune: false, dry_run: false };
                let sum = export::run(self.lib, &chosen.selectors, &o)?;
                Ok(json!({"summary": sum, "to": export::expand(&o.to)}))
            }
            _ => bail!("no such action"),
        }
    }
}

fn image_kind(path: &str) -> &'static str { if path.ends_with(".png") { "image/png" } else { "image/jpeg" } }

fn handle(app: &App, rq: Request) -> Reply {
    let (path, query) = rq.url.split_once('?').unwrap_or((&rq.url, ""));
    let (path, q) = (unescape(&path.replace('+', "%2B")), Query::parse(query));
    let local = rq.remote.ip().is_loopback();

    if rq.method == "POST" {
        let host = rq.header("Host").unwrap_or_default();
        let host_ok = ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| host == *h || host.starts_with(&format!("{h}:")));
        if !local || !host_ok || rq.header("X-Library").is_none() {
            return fail(403, "Changes can only be made from the machine the library runs on.");
        }
        let out = serde_json::from_slice::<Value>(&rq.body).map_err(|e| anyhow!(e)).and_then(|body| app.mutate(&path, &body));
        return match out { Ok(v) => ok_json(&v), Err(e) => fail(400, &format!("{e:#}")) };
    }
    if rq.method != "GET" && rq.method != "HEAD" { return fail(405, "not allowed"); }

    let answer: Result<Reply> = (|| {
        Ok(match path.as_str() {
            "/" => reply(PAGE, "text/html; charset=utf-8", 200),
            "/api/home" => { let mut v = app.home(); v["local"] = json!(local); v["partial"] = json!(app.lib.is_sparse()); ok_json(&v) }
            "/api/set" => ok_json(&app.set(&q)?),
            "/api/search" => ok_json(&app.find(&q)?),
            "/thumb" | "/img" => {
                let f = q.get("f").unwrap_or("");
                let allowed = (path == "/thumb" && f.starts_with("thumbs/")) || (path == "/img" && f.starts_with("img/"));
                match allowed.then(|| app.store.read(f)).flatten() {
                    Some(data) => reply(data, image_kind(f), 200).with("Cache-Control", "max-age=86400"),
                    None => fail(404, "not found"),
                }
            }
            p if p.starts_with("/cover/") => {
                let id: u32 = p[7..].trim_end_matches(".jpg").parse().context("which book?")?;
                let recs = app.covers.of(id);
                let picks = Picks::load(app.lib)?;
                let rec = choose(recs, picks.get(id), q.style(app.style)).or_else(|| recs.iter().find(|r| r.key == "gutenberg"));
                match rec.and_then(|r| app.store.read(&r.thumb_path())) { Some(d) => reply(d, "image/jpeg", 200), None => fail(404, "no cover image") }
            }
            p if p.starts_with("/book/") && p.ends_with(".epub") => {
                let id: u32 = p[6..p.len() - 5].parse().context("which book?")?;
                let b = app.resolver.book(id).context("no such book")?;
                let data = match q.get("covers").and_then(Style::parse) {
                    Some(s) => app.dressed(b, s, &Picks::load(app.lib)?)?,
                    None => app.dressed(b, Style::Picked, &Picks::default())?,
                };
                reply(data, "application/epub+zip", 200).with("Content-Disposition", &format!("attachment; filename=\"{}\"", b.file_name().replace('"', "'")))
            }
            "/zip" => {
                let (tmp, name) = app.zip(&q)?;
                Response { code: 200, headers: Vec::new(), body: Body::Temp(tmp) }.with("Content-Type", "application/zip").with("Cache-Control", "no-store")
                    .with("Content-Disposition", &format!("attachment; filename=\"{name}\""))
            }
            p if p == "/opds" || p.starts_with("/opds/") => opds::serve(app, p, &q)?,
            _ => fail(404, "not found"),
        })
    })();
    match answer { Ok(r) => r, Err(e) => fail(400, &format!("{e:#}")) }
}

// ------------------------------------------------------------------------------------------ OPDS
mod opds {
    use super::*;

    fn x(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }
    const NAV: &str = "application/atom+xml;profile=opds-catalog;kind=navigation";
    const ACQ: &str = "application/atom+xml;profile=opds-catalog;kind=acquisition";

    fn feed(id: &str, title: &str, kind: &str, entries: &str) -> Reply {
        let body = format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/" xmlns:opds="http://opds-spec.org/2010/catalog">
<id>urn:gutenberg-library:{}</id><title>{}</title><updated>2026-01-01T00:00:00Z</updated>
<link rel="self" href="{}" type="{kind}"/><link rel="start" href="/opds" type="{NAV}"/>
<link rel="search" href="/opds/search.xml" type="application/opensearchdescription+xml"/>
{entries}</feed>"#, x(id), x(title), x(id));
        reply(body, kind, 200)
    }
    fn nav(href: &str, title: &str, summary: &str, kind: &str) -> String {
        format!(r#"<entry><id>urn:gutenberg-library:{}</id><title>{}</title><updated>2026-01-01T00:00:00Z</updated><content type="text">{}</content><link rel="subsection" href="{}" type="{kind}"/></entry>
"#, x(href), x(title), x(summary), x(href))
    }
    fn book(b: &Book, note: Option<&str>, style: Style) -> String {
        let summary = match note { Some(n) => n.to_string(), None => b.note.clone() };
        format!(r#"<entry><id>urn:gutenberg:{}</id><title>{}</title><author><name>{}</name></author><updated>2026-01-01T00:00:00Z</updated><dc:language>{}</dc:language><dc:issued>{}</dc:issued>
<summary>{}</summary><link rel="http://opds-spec.org/acquisition" href="/book/{}.epub?covers={style}" type="application/epub+zip"/>
<link rel="http://opds-spec.org/image" href="/cover/{}.jpg?covers={style}" type="image/jpeg"/><link rel="http://opds-spec.org/image/thumbnail" href="/cover/{}.jpg?covers={style}" type="image/jpeg"/></entry>
"#, b.id, x(&b.full_title()), x(&b.author), x(&b.language), b.year, x(&summary), b.id, b.id, b.id)
    }

    pub(super) fn serve(app: &App, path: &str, q: &Query) -> Result<Reply> {
        let cols = app.cols.read().unwrap();
        let style = q.style(app.style);
        let listed = cols.listed();
        let mut groups: Vec<&str> = Vec::new();
        for c in &listed { if !groups.contains(&c.group.as_str()) { groups.push(&c.group); } }
        Ok(match path {
            "/opds" | "/opds/" => {
                let e: String = groups.iter().enumerate().map(|(i, g)| nav(&format!("/opds/group/{i}"), g, &format!("{} collections", listed.iter().filter(|c| c.group == *g).count()), NAV)).collect();
                feed("/opds", "Gutenberg library", NAV, &e)
            }
            "/opds/search.xml" => reply(r#"<?xml version="1.0" encoding="UTF-8"?><OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/"><ShortName>Library</ShortName><Description>Search the library</Description><Url type="application/atom+xml;profile=opds-catalog;kind=acquisition" template="/opds/search?q={searchTerms}"/></OpenSearchDescription>"#, "application/opensearchdescription+xml", 200),
            "/opds/search" => {
                let words: Vec<String> = q.get("q").unwrap_or("").split_whitespace().map(String::from).collect();
                let e: String = search(app.books, &app.hay, &words, &Filter::default()).into_iter().take(100).map(|b| book(b, None, style)).collect();
                feed(&format!("/opds/search?q={}", escape_url(&words.join(" "))), &format!("Search: {}", words.join(" ")), ACQ, &e)
            }
            p if p.starts_with("/opds/group/") => {
                let g = p[12..].parse::<usize>().ok().and_then(|i| groups.get(i)).context("no such group")?;
                let e: String = listed.iter().filter(|c| c.group == *g).map(|c| nav(&format!("/opds/c/{}", c.slug), &c.title, &c.description, ACQ)).collect();
                feed(p, g, NAV, &e)
            }
            p if p.starts_with("/opds/c/") => {
                let c = cols.get(&p[8..]).context("no such collection")?;
                let e: String = app.resolver.collection(c).into_iter().map(|b| book(b, c.note(b.id), style)).collect();
                feed(p, &c.title, ACQ, &e)
            }
            _ => fail(404, "not found"),
        })
    }
}

fn lan_address() -> Option<std::net::IpAddr> {
    // no packet is sent: connecting a UDP socket only asks the system which interface it would use
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

fn open_browser(url: &str) {
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") { ("open", vec![url]) } else if cfg!(windows) { ("cmd", vec!["/C", "start", "", url]) } else { ("xdg-open", vec![url]) };
    let _ = std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

pub fn run(ctx: &Ctx, a: &ServeArgs) -> Result<()> {
    let books = ctx.lib.books()?;
    let cols = Collections::load(&ctx.lib)?;
    let start = a.sel.selectors(&cols, false)?;
    let app = App { lib: &ctx.lib, books: &books, resolver: Resolver::new(&books), hay: haystacks(&books, &cols), covers: CoverIndex::load(&ctx.lib)?, cols: RwLock::new(cols),
                    store: CoverStore::new(&ctx.lib), source: Mutex::new(BookSource::new(&ctx.lib)), style: a.covers, tidy: a.tidy, repository: ctx.lib.repository().unwrap_or_default(), counter: AtomicUsize::new(0) };
    let bind = if a.lan { "0.0.0.0" } else { "127.0.0.1" };
    let listener = std::net::TcpListener::bind((bind, a.port)).map_err(|e| anyhow!("could not listen on port {} ({e}); try --port with another number", a.port))?;
    let base = format!("http://127.0.0.1:{}/", a.port);
    let route = match start.as_slice() {
        [] => String::new(),
        [Selector::Name(n)] => format!("#/c/{n}"),
        _ => {
            let q = Query(a.sel.names.iter().map(|n| ("c".to_string(), n.clone())).collect());
            let f = a.sel.filters.filter()?;
            let mut parts: Vec<String> = q.0.iter().map(|(k, v)| format!("{k}={}", escape_url(v))).collect();
            for (k, v) in [("author", &f.author), ("title", &f.title), ("tier", &f.tier), ("form", &f.form), ("tradition", &f.tradition), ("from", &f.from), ("until", &f.until), ("id", &f.id)] {
                if let Some(v) = v { parts.push(format!("{k}={}", escape_url(v))); }
            }
            if f.worldwide { parts.push("worldwide=1".into()); }
            format!("#/set?{}", parts.join("&"))
        }
    };
    say!("{} and {} at {}{}", plural(books.len(), "book"), plural(app.cols.read().unwrap().len(), "collection"), base, route);
    say!("Reading apps (KOReader, Thorium, Moon+ Reader, ...) can add this OPDS catalog: {}opds", base);
    if a.lan {
        match lan_address() {
            Some(ip) => say!("Other devices on your network: http://{ip}:{}/  (they can browse and download; only this machine can change picks and lists)", a.port),
            None => say!("Listening on every network interface, port {}.", a.port),
        }
    }
    say!("{} total. Ctrl-C to stop.", mb(books.iter().map(|b| b.bytes).sum()));
    if !a.no_open { open_browser(&format!("{base}{route}")); }
    crate::http::serve(listener, |rq| handle(&app, rq));
    Ok(())
}
