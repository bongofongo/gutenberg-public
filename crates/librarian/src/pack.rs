//! Package the library into zip files and publish them as GitHub release assets.
//!
//! Release assets have no total-size or bandwidth limit (each file must be under 2 GiB), so this
//! is where everything too bulky for git goes. Each kind of pack has its own release. In the
//! styled sets, covers chosen by hand in covers/picks.json win over the style. Zips are
//! reproducible: same input, same bytes. Publishing needs the GitHub CLI (`gh`) signed in with
//! write access.
use anyhow::{anyhow, bail, Context, Result};
use library_core::covers::{choose, dress, CoverIndex, CoverRecord, CoverStore, Picks, Style};
use library_core::lists::{Collection, Collections, Resolver};
use library_core::{pyjson, sha256_hex, zipw, Book, Library};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Kind {
    /// One zip per collection, books exactly as Project Gutenberg published them
    Collections,
    /// The same sets with Standard Ebooks' designed covers where they exist
    CollectionsDesigned,
    /// The same sets with period covers: the scan in the EPUB, else an early edition's binding or title page
    CollectionsOriginal,
    /// The cover images themselves, by author initial, full size and previews
    Covers,
    /// Every kind in turn
    All,
}
impl Kind {
    const EACH: [Kind; 4] = [Kind::Collections, Kind::CollectionsDesigned, Kind::CollectionsOriginal, Kind::Covers];
    /// The kinds a request covers. `all` means the kinds this repository publishes: every kind,
    /// unless packs.json lists fewer under "kinds" (an edition without designed covers, say).
    fn expand(self, lib: &Library) -> Result<Vec<Kind>> {
        if self != Kind::All { return Ok(vec![self]); }
        let listed = packs(lib)?;
        Ok(match listed["kinds"].as_array() {
            Some(names) => Self::EACH.into_iter().filter(|k| names.iter().any(|n| n.as_str() == Some(k.name()))).collect(),
            None => Self::EACH.to_vec(),
        })
    }
    pub fn name(self) -> &'static str {
        match self { Kind::Collections => "collections", Kind::CollectionsDesigned => "collections-designed", Kind::CollectionsOriginal => "collections-original", Kind::Covers => "covers", Kind::All => "all" }
    }
    fn tag(self) -> String { format!("{}-v1", self.name()) }
    fn style(self) -> Option<Style> {
        match self { Kind::CollectionsDesigned => Some(Style::Designed), Kind::CollectionsOriginal => Some(Style::Original), _ => None }
    }
    fn title(self) -> &'static str {
        match self { Kind::Collections => "Collections", Kind::CollectionsDesigned => "Collections with designed covers", Kind::CollectionsOriginal => "Collections with period covers", _ => "Covers" }
    }
    /// What the release holds.
    fn body(self) -> &'static str {
        match self {
            Kind::Collections => "One zip per curated collection: the EPUBs exactly as Project Gutenberg published them, a reading list and a manifest. collections/README.md describes each.",
            Kind::CollectionsDesigned => "The same collections, with a Standard Ebooks cover (a public-domain painting with the title set over it) on every book that has one.",
            Kind::CollectionsOriginal => "The same collections with period covers: the scan already in the EPUB, else the binding or title page of an early edition.",
            _ => "Candidate cover images for the books, by author initial: covers-<initial>.zip full size, covers-thumbs-<initial>.zip previews. covers/README.md explains them.",
        }
    }
    /// One line for the zip's README.
    fn covers_line(self) -> &'static str {
        match self {
            Kind::CollectionsDesigned => "Standard Ebooks designs where they exist, otherwise the cover Project Gutenberg supplied",
            _ => "period covers: the scan Project Gutenberg supplied, otherwise the binding or title page of an early edition",
        }
    }
}

struct Ctx<'a> {
    lib: &'a Library,
    books: &'a [Book],
    resolver: Resolver<'a>,
    cols: Collections,
    covers: CoverIndex,
    picks: Picks,
    store: CoverStore<'a>,
    repository: String,
}

fn packs(lib: &Library) -> Result<Value> {
    let mut v: Value = match std::fs::read_to_string(lib.path("packs.json")) { Ok(t) => serde_json::from_str(&t)?, Err(_) => json!({}) };
    if v.get("repository").is_none() { bail!("packs.json must name the repository, e.g. {{\"repository\": \"owner/name\"}}"); }
    if !v.is_object() { v = json!({}); }
    Ok(v)
}
fn save(lib: &Library, mut v: Value) -> Result<()> {
    pyjson::sort_keys(&mut v);
    std::fs::write(lib.path("packs.json"), pyjson::dumps(&v, Some(1), true) + "\n")?;
    Ok(())
}

/// Write the members (name, bytes) sorted by name; returns size and checksum.
fn write_zip(path: &Path, mut members: Vec<(String, Vec<u8>)>) -> Result<(u64, String)> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    members.sort_by(|a, b| a.0.cmp(&b.0));
    let tmp = path.with_extension("zip.tmp");
    let mut z = zipw::Writer::new(std::io::BufWriter::new(std::fs::File::create(&tmp)?));
    for (name, data) in &members { z.add(name, data)?; }
    z.finish()?;
    std::fs::rename(&tmp, path)?;
    file_info(path)
}
fn file_info(path: &Path) -> Result<(u64, String)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    use sha2::Digest;
    let (mut h, mut buf, mut n) = (sha2::Sha256::new(), vec![0u8; 1 << 20], 0u64);
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 { break; }
        h.update(&buf[..k]);
        n += k as u64;
    }
    Ok((n, h.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}
/// (full-size, previews): initial -> path in zip -> file on disk.
type Groups = BTreeMap<String, BTreeMap<String, PathBuf>>;
fn cover_groups(lib: &Library) -> Result<(Groups, Groups)> {
    let dir = lib.path("data/covers");
    let (mut full, mut small) = (Groups::new(), Groups::new());
    let mut files: Vec<_> = std::fs::read_dir(lib.path("covers"))?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect();
    files.sort();
    for f in files {
        for line in std::fs::read_to_string(f)?.lines().filter(|l| !l.trim().is_empty()) {
            let r: CoverRecord = serde_json::from_str(line)?;
            let initial = r.file.split('/').next().unwrap_or("").to_string();
            let thumb = r.thumb_path()["thumbs/".len()..].to_string();
            if !r.embedded() && dir.join("img").join(&r.file).is_file() { full.entry(initial.clone()).or_default().insert(r.file.clone(), dir.join("img").join(&r.file)); }
            if dir.join("thumbs").join(&thumb).is_file() { small.entry(initial).or_default().insert(thumb.clone(), dir.join("thumbs").join(&thumb)); }
        }
    }
    Ok((full, small))
}

fn names(cx: &Ctx, kind: Kind) -> Result<Vec<String>> {
    if kind == Kind::Covers {
        let (full, small) = cover_groups(cx.lib)?;
        return Ok(full.keys().map(|l| format!("covers-{l}.zip")).chain(small.keys().map(|l| format!("covers-thumbs-{l}.zip"))).collect());
    }
    let suffix = kind.style().map(|s| format!("-{s}")).unwrap_or_default();
    Ok(cx.cols.all.iter().filter(|c| c.group != library_core::lists::MINE_GROUP).map(|c| format!("{}{suffix}.zip", c.slug)).collect())
}

fn dist(lib: &Library, kind: Kind, name: &str) -> PathBuf { lib.path("data/dist").join(kind.name()).join(name) }

/// Build one zip into data/dist/KIND/; returns what packs.json records about it.
fn build(cx: &Ctx, kind: Kind, name: &str) -> Result<Value> {
    let out = dist(cx.lib, kind, name);
    let top = name.trim_end_matches(".zip");
    if kind == Kind::Covers {
        let (full, small) = cover_groups(cx.lib)?;
        let initial = top.rsplit('-').next().unwrap_or("");
        let files = if name.starts_with("covers-thumbs-") { &small } else { &full }.get(initial).ok_or_else(|| anyhow!("no cover images for {name}"))?;
        let members = files.iter().map(|(n, p)| Ok((n.clone(), std::fs::read(p)?))).collect::<Result<Vec<_>>>()?;
        let (bytes, sha) = write_zip(&out, members)?;
        return Ok(json!({"bytes": bytes, "sha256": sha, "images": files.len()}));
    }
    let style = kind.style();
    let slug = match style { Some(s) => top.trim_end_matches(&format!("-{s}")), None => top };
    let c: &Collection = cx.cols.get(slug).ok_or_else(|| anyhow!("no collection called {slug}"))?;
    let books = cx.resolver.collection(c);
    let mut members: Vec<(String, Vec<u8>)> = Vec::new();
    let mut manifest: Vec<Value> = Vec::new();
    let mut changed = 0;
    let mut lines = vec![c.title.clone(), "=".repeat(c.title.chars().count()), String::new(), c.description.clone(), String::new()];
    for (n, b) in books.iter().enumerate() {
        let data = std::fs::read(cx.lib.path(&b.path)).with_context(|| format!("{} is not checked out; packs are built from a full copy of the library", b.path))?;
        let mut entry = Map::new();
        for (k, v) in [("id", json!(b.id)), ("title", json!(b.title)), ("author", json!(b.author)), ("language", json!(b.language)), ("sha256", json!(b.sha256)), ("year", json!(b.year)),
                       ("form", json!(b.form)), ("tradition", json!(b.tradition)), ("tier", json!(b.tier)), ("volume", json!(b.volume))] { entry.insert(k.into(), v); }
        let rec = style.and_then(|s| choose(cx.covers.of(b.id), cx.picks.get(b.id), s));
        let (data, used, _) = dress(b, data, rec, &cx.store);
        if let Some(r) = used {
            entry.insert("gutenberg_sha256".into(), json!(b.sha256));
            entry.insert("sha256".into(), json!(sha256_hex(&data)));
            entry.insert("cover".into(), json!(r.key));
            entry.insert("cover_credit".into(), json!(r.credit));
            entry.insert("cover_source".into(), json!(r.source_url));
            changed += 1;
        }
        members.push((format!("{top}/{}/{}", b.author_folder(), b.file_name()), data));
        let vol = b.volume.map(|v| format!(", vol. {v}")).unwrap_or_default();
        lines.push(format!("{:>3}. {}: {}{} ({})", n + 1, b.author, b.title, vol, b.when()));
        if let Some(note) = c.note(b.id) { lines.push(format!("     {note}")); }
        entry.insert("file".into(), json!(format!("{}/{}", b.author_folder(), b.file_name())));
        manifest.push(Value::Object(entry));
    }
    lines.push(String::new());
    lines.push("The texts are Project Gutenberg EPUBs, public domain in the USA.".into());
    match style {
        Some(_) => lines.push(format!("Covers: {}. {} of the {} books here carry a cover other than the one in the Gutenberg file; manifest.json says which, and where each came from.", kind.covers_line(), changed, books.len())),
        None => lines.push("The files are unmodified.".into()),
    }
    lines.push(format!("From the {slug} collection of {}.", cx.repository));
    members.push((format!("{top}/README.txt"), (lines.join("\n") + "\n").into_bytes()));
    let man = json!({"collection": slug, "title": c.title, "covers": style.map(|s| s.name()).unwrap_or("gutenberg"), "books": manifest});
    members.push((format!("{top}/manifest.json"), (pyjson::dumps(&man, Some(1), false) + "\n").into_bytes()));
    let (bytes, sha) = write_zip(&out, members)?;
    let mut info = json!({"bytes": bytes, "sha256": sha, "books": books.len()});
    if style.is_some() { info["covers_changed"] = json!(changed); }
    Ok(info)
}

fn context<'a>(lib: &'a Library, books: &'a [Book]) -> Result<Ctx<'a>> {
    Ok(Ctx { lib, books, resolver: Resolver::new(books), cols: Collections::load(lib)?, covers: CoverIndex::load(lib)?, picks: Picks::load(lib)?, store: CoverStore::new(lib),
             repository: lib.repository()? })
}

/// Build every zip of a kind into data/dist/KIND/ and record them in packs.json.
pub fn build_all(lib: &Library, kind: Kind) -> Result<()> {
    let books = lib.books()?;
    let cx = context(lib, &books)?;
    let _ = cx.books;
    for k in kind.expand(lib)? {
        let mut assets = Map::new();
        for n in names(&cx, k)? { let info = build(&cx, k, &n)?; assets.insert(n, info); }
        let total: u64 = assets.values().filter_map(|a| a["bytes"].as_u64()).sum();
        let changed: u64 = assets.values().filter_map(|a| a["covers_changed"].as_u64()).sum();
        let mut p = packs(lib)?;
        let count = assets.len();
        p[k.name()] = json!({"tag": k.tag(), "assets": assets});
        save(lib, p)?;
        println!("{}: {} zips, {:.2} GB{}", k.name(), count, total as f64 / 1e9, if k.style().is_some() { format!(", {changed} covers changed") } else { String::new() });
    }
    Ok(())
}

fn gh(args: &[&str]) -> Result<std::process::Output> { Command::new("gh").args(args).output().context("could not run gh (the GitHub CLI); is it installed?") }
fn gh_ok(args: &[&str]) -> Result<String> {
    let r = gh(args)?;
    if !r.status.success() {
        let err = String::from_utf8_lossy(&r.stderr);
        bail!("gh {} failed: {}", args.iter().take(2).cloned().collect::<Vec<_>>().join(" "), if err.trim().is_empty() { String::from_utf8_lossy(&r.stdout).trim().to_string() } else { err.trim().to_string() });
    }
    Ok(String::from_utf8_lossy(&r.stdout).into_owned())
}

/// Create or update the release: build each zip in turn, upload it if the release lacks it or holds a
/// different one, then delete the zips built here, so disk use stays at one zip.
pub fn publish(lib: &Library, kind: Kind) -> Result<()> {
    let books = lib.books()?;
    let cx = context(lib, &books)?;
    for k in kind.expand(lib)? {
        let (repo, tag) = (cx.repository.as_str(), k.tag());
        let view = gh(&["release", "view", &tag, "-R", repo, "--json", "assets"])?;
        let mut have: BTreeMap<String, Value> = BTreeMap::new();
        if view.status.success() {
            let v: Value = serde_json::from_slice(&view.stdout)?;
            for a in v["assets"].as_array().cloned().unwrap_or_default() { if let Some(n) = a["name"].as_str() { have.insert(n.to_string(), a.clone()); } }
        } else {
            gh_ok(&["release", "create", &tag, "-R", repo, "--title", k.title(), "--notes", k.body(), "--target", "main"])?;
            println!("created release {tag}");
        }
        let want = names(&cx, k)?;
        let mut sent = 0;
        for n in &want {
            let path = dist(lib, k, n);
            let made = !path.exists();
            let (bytes, sha) = if made { let v = build(&cx, k, n)?; (v["bytes"].as_u64().unwrap_or(0), v["sha256"].as_str().unwrap_or("").to_string()) } else { file_info(&path)? };
            let same = have.get(n).is_some_and(|old| old["size"].as_u64() == Some(bytes) && match old["digest"].as_str() { None | Some("") => true, Some(d) => d == format!("sha256:{sha}") });
            if !same {
                let mut done = false;
                for _ in 0..3 {
                    let r = gh(&["release", "upload", &tag, "-R", repo, "--clobber", &path.to_string_lossy()])?;
                    if r.status.success() { done = true; break; }
                    println!("  retrying {n}: {}", String::from_utf8_lossy(&r.stderr).trim().chars().take(200).collect::<String>());
                }
                if !done { bail!("could not upload {n}"); }
                sent += 1;
                if sent % 25 == 0 { println!("  uploaded {sent}"); }
            }
            if made { std::fs::remove_file(&path)?; }
        }
        for n in have.keys().filter(|n| !want.contains(n)) {
            gh_ok(&["release", "delete-asset", &tag, n, "-R", repo, "-y"])?;
            println!("  removed stale {n}");
        }
        println!("{tag}: {} assets in the release, {sent} uploaded now", want.len());
    }
    Ok(())
}
