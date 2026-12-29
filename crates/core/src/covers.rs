//! Candidate covers, the rule that chooses one for a book, and where the images come from.
//!
//! `covers/<source>.jsonl` on the main branch indexes the candidates, one [`CoverRecord`] per line.
//! The images are on the `covers` branch (`img/…` full size, `thumbs/…` previews) in folders that
//! mirror `books/`, and are fetched one object at a time as they are needed.
use crate::model::{Book, Library};
use crate::{bail, pyjson, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

/// One line of `covers/<source>.jsonl`. Field order is the order in the file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CoverRecord {
    pub id: u32,
    /// Unique per book: `gutenberg`, `standard-ebooks`, `archive-1-cover`, `archive-2-title`, ...
    pub key: String,
    /// `gutenberg`, `standard-ebooks`, `internet-archive`, `wikimedia`
    pub source: String,
    /// `binding`, `title-page`, `designed`, `image`
    pub kind: String,
    /// Path under `img/` on the covers branch.
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub sha256: String,
    pub license: String,
    pub credit: String,
    pub source_url: String,
    pub note: String,
    /// Bindings only: how much of the board carries lettering or ornament, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<f64>,
}
impl CoverRecord {
    pub fn ext(&self) -> &str { self.file.rsplit('.').next().unwrap_or("jpg") }
    pub fn image_path(&self) -> String { format!("img/{}", self.file) }
    pub fn thumb_path(&self) -> String {
        let stem = self.file.rsplit_once('.').map(|(s, _)| s).unwrap_or(&self.file);
        format!("thumbs/{stem}.jpg")
    }
    /// The picture is already inside the EPUB; only a preview is stored.
    pub fn embedded(&self) -> bool { self.source == "gutenberg" }
}

/// A binding counts as decorated, and may be chosen automatically, from this `detail` up.
pub const DECORATED: f64 = 0.33;

fn source_rank(s: &str) -> u8 {
    match s { "gutenberg" => 0, "standard-ebooks" => 1, "internet-archive" => 2, "wikimedia" => 3, _ => 9 }
}

/// Book id -> its candidates, best-known sources first.
#[derive(Debug, Default)]
pub struct CoverIndex {
    by_id: HashMap<u32, Vec<CoverRecord>>,
}
impl CoverIndex {
    pub fn load(lib: &Library) -> Result<Self> {
        let mut by_id: HashMap<u32, Vec<CoverRecord>> = HashMap::new();
        let mut files: Vec<_> = match std::fs::read_dir(lib.path("covers")) {
            Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        for f in files {
            for line in std::fs::read_to_string(&f)?.lines().filter(|l| !l.trim().is_empty()) {
                let r: CoverRecord = serde_json::from_str(line)?;
                by_id.entry(r.id).or_default().push(r);
            }
        }
        for v in by_id.values_mut() { v.sort_by(|a, b| source_rank(&a.source).cmp(&source_rank(&b.source)).then_with(|| a.key.cmp(&b.key))); }
        Ok(CoverIndex { by_id })
    }
    pub fn of(&self, id: u32) -> &[CoverRecord] { self.by_id.get(&id).map(|v| v.as_slice()).unwrap_or(&[]) }
    pub fn len(&self) -> usize { self.by_id.values().map(|v| v.len()).sum() }
    pub fn is_empty(&self) -> bool { self.by_id.is_empty() }
    /// Whether any book has a candidate from this source.
    pub fn has_source(&self, source: &str) -> bool { self.by_id.values().flatten().any(|r| r.source == source) }
}

/// Which cover a book gets when the person has not picked one by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    /// Standard Ebooks, else the scan in the EPUB, else an early edition.
    Best,
    /// Standard Ebooks where it exists, otherwise unchanged.
    Designed,
    /// The scan in the EPUB, else an early edition's decorated binding or title page.
    Original,
    /// Only covers picked by hand.
    Picked,
}
impl Style {
    pub const ALL: [Style; 4] = [Style::Best, Style::Designed, Style::Original, Style::Picked];
    pub fn name(self) -> &'static str {
        match self { Style::Best => "best", Style::Designed => "designed", Style::Original => "original", Style::Picked => "picked" }
    }
    pub fn parse(s: &str) -> Option<Style> { Style::ALL.into_iter().find(|x| x.name() == s) }
}
impl std::fmt::Display for Style {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.name()) }
}
impl std::str::FromStr for Style {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match Style::parse(s) { Some(x) => Ok(x), None => bail!("unknown cover set \"{s}\"; choose best, designed, original or picked") }
    }
}

/// Covers chosen by hand: book id (as text) -> key, or `embedded` to keep the EPUB's own.
#[derive(Debug, Default, Clone)]
pub struct Picks(pub BTreeMap<String, String>);
impl Picks {
    pub const FILE: &'static str = "covers/picks.json";
    pub fn load(lib: &Library) -> Result<Self> {
        match std::fs::read_to_string(lib.path(Self::FILE)) {
            Ok(t) => Ok(Picks(serde_json::from_str(&t)?)),
            Err(_) => Ok(Picks::default()),
        }
    }
    pub fn save(&self, lib: &Library) -> Result<()> {
        let mut v = serde_json::to_value(&self.0)?;
        pyjson::sort_keys(&mut v);
        std::fs::write(lib.path(Self::FILE), pyjson::dumps(&v, Some(1), true) + "\n")?;
        Ok(())
    }
    pub fn get(&self, id: u32) -> Option<&str> { self.0.get(&id.to_string()).map(|s| s.as_str()) }
    pub fn set(&mut self, id: u32, key: Option<&str>) {
        match key { Some(k) => { self.0.insert(id.to_string(), k.to_string()); } None => { self.0.remove(&id.to_string()); } }
    }
}

/// The cover to put on this book, or `None` to leave the EPUB as it is.
pub fn choose<'r>(recs: &'r [CoverRecord], pick: Option<&str>, style: Style) -> Option<&'r CoverRecord> {
    let by = |k: &str| recs.iter().find(|r| r.key == k);
    if let Some(k) = pick {
        return if k == "embedded" || k == "gutenberg" { None } else { by(k) };
    }
    let real = by("gutenberg").is_some();   // the EPUB already carries a scan, not a placeholder
    // an early edition: a binding with lettering or ornament on it, else a title page;
    // plain cloth boards are left for picking by hand
    let mut early: Vec<&str> = ["archive-1-cover", "archive-2-cover"].into_iter()
        .filter(|k| by(k).and_then(|r| r.detail).unwrap_or(0.0) >= DECORATED).collect();
    early.extend(["archive-1-title", "archive-2-title"]);
    let order: Vec<&str> = match style {
        Style::Designed => vec!["standard-ebooks"],
        Style::Original => if real { vec![] } else { early },
        Style::Best => {
            let mut o = vec!["standard-ebooks"];
            if !real { o.extend(early); o.push("wikimedia"); }
            o
        }
        Style::Picked => vec![],
    };
    order.into_iter().find_map(by)
}

/// What a style gives when nothing is picked, as a key (`embedded` when the EPUB is left alone).
pub fn auto_key(recs: &[CoverRecord], style: Style) -> String {
    choose(recs, None, style).map(|r| r.key.clone()).unwrap_or_else(|| "embedded".into())
}

pub const COVERS_REF: &str = "refs/remotes/origin/covers";

/// Reads cover files. Looks in a local checkout of the covers branch first (`data/covers`, which the
/// maintainer tools keep), then in the covers branch through git, caching what it fetches.
pub struct CoverStore<'a> {
    lib: &'a Library,
    local: Option<PathBuf>,
    tree: Mutex<Option<HashMap<String, String>>>,
    refreshed: Mutex<bool>,
}
impl<'a> CoverStore<'a> {
    pub fn new(lib: &'a Library) -> Self {
        let local = lib.path("data/covers");
        CoverStore { lib, local: local.join("img").is_dir().then_some(local), tree: Mutex::new(None), refreshed: Mutex::new(false) }
    }

    fn fetch_ref(&self) -> Result<()> {
        eprintln!("Fetching the list of cover images...");
        crate::git::git(&self.lib.root, &["fetch", "--no-tags", "--filter=blob:none", "origin", &format!("+refs/heads/covers:{COVERS_REF}")]).map(|_| ())
    }
    fn load_tree(&self) -> Result<HashMap<String, String>> {
        if !self.lib.is_git() { bail!("Cover images live on the covers branch of the repository; this needs a git clone."); }
        if !crate::git::ok(&self.lib.root, &["rev-parse", "-q", "--verify", COVERS_REF]) {
            self.fetch_ref()?;
            *self.refreshed.lock().unwrap() = true;
        }
        self.lib.tree(COVERS_REF, None)
    }
    fn oid(&self, path: &str) -> Result<Option<String>> {
        let mut t = self.tree.lock().unwrap();
        if t.is_none() { *t = Some(self.load_tree()?); }
        if let Some(o) = t.as_ref().unwrap().get(path) { return Ok(Some(o.clone())); }
        // an image indexed after the list was last fetched: look once more
        let mut done = self.refreshed.lock().unwrap();
        if !*done {
            *done = true;
            if self.fetch_ref().is_ok() { *t = Some(self.lib.tree(COVERS_REF, None)?); }
        }
        Ok(t.as_ref().unwrap().get(path).cloned())
    }
    /// Whether this path names a file on the covers branch (or in the local checkout).
    pub fn has(&self, path: &str) -> bool {
        self.local.as_ref().is_some_and(|d| d.join(path).is_file()) || matches!(self.oid(path), Ok(Some(_)))
    }

    /// Make these files (`img/...`, `thumbs/...`) available; returns path -> local file for those that exist.
    pub fn files(&self, paths: &[String]) -> Result<HashMap<String, PathBuf>> {
        let mut out = HashMap::new();
        let mut need: Vec<(String, String)> = Vec::new();
        let mut cache: Option<PathBuf> = None;
        for p in paths {
            if out.contains_key(p) { continue; }
            if let Some(d) = &self.local {
                if d.join(p).is_file() { out.insert(p.clone(), d.join(p)); continue; }
            }
            let Some(oid) = self.oid(p)? else { continue };
            if cache.is_none() {
                let c = self.lib.git_dir()?.join("library-cache");
                std::fs::create_dir_all(&c)?;
                cache = Some(c);
            }
            let f = cache.as_ref().unwrap().join(&oid);
            if !f.exists() && !need.iter().any(|(o, _)| *o == oid) { need.push((oid, p.clone())); }
            out.insert(p.clone(), f);
        }
        if !need.is_empty() {
            eprintln!("Fetching {} cover image{}...", need.len(), if need.len() == 1 { "" } else { "s" });
            let oids: Vec<&str> = need.iter().map(|(o, _)| o.as_str()).collect();
            self.lib.fetch_objects(&oids);
            let cache = cache.unwrap();
            for (oid, _) in &need {
                if let Some(data) = self.lib.blob(oid) {
                    let part = cache.join(format!("{oid}.part"));
                    std::fs::write(&part, data)?;
                    std::fs::rename(&part, cache.join(oid))?;
                }
            }
        }
        out.retain(|_, f| f.exists());
        Ok(out)
    }
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files(&[path.to_string()]).ok()?.get(path).and_then(|f| std::fs::read(f).ok())
    }
}

/// A book's bytes with the chosen cover applied, and the record used (None when the EPUB is unchanged).
pub fn dress<'r>(book: &Book, epub: Vec<u8>, rec: Option<&'r CoverRecord>, store: &CoverStore) -> (Vec<u8>, Option<&'r CoverRecord>, Option<String>) {
    let Some(r) = rec else { return (epub, None, None) };
    let Some(image) = store.read(&r.image_path()) else { return (epub, None, Some(format!("the image for {} could not be fetched", book.title))) };
    match crate::epub::set_cover(&epub, &image, r.ext(), Some((r.width, r.height))) {
        Ok(out) => (out, Some(r), None),
        Err(e) => (epub, None, Some(format!("kept the original cover of {} ({e})", book.title))),
    }
}

/// A book's bytes with the catalog's title, author, year and series written into it; unchanged (with a reason) when that fails.
pub fn tidy(book: &Book, epub: Vec<u8>) -> (Vec<u8>, Option<String>) {
    let title = book.full_title();
    let m = crate::epub::Meta { title_sort: crate::epub::title_sort(&title), title, author: &book.author, author_sort: &book.author_sort, year: book.year, translator: book.translator.as_deref(),
                                description: &book.note, series: book.volume.map(|v| (book.title.as_str(), v)) };
    match crate::epub::set_metadata(&epub, &m) {
        Ok(out) => (out, None),
        Err(e) => (epub, Some(format!("left the metadata of {} as it was ({e})", book.title))),
    }
}
