//! Fetch the selected EPUBs into `downloads/`. Resumable and safe to re-run.
//!
//! Small files come from the pglaf.org bulk mirror (several connections, each throttled by the
//! mirror); larger or unlisted ones from www.gutenberg.org, two at a time with a pause between
//! requests. Transfers are made by the `curl` program, so its proxy and certificate settings apply.
use crate::merge::Entry;
use crate::pgdb::{EpubSizes, Index};
use crate::{py, Out, Paths};
use anyhow::{Context, Result};
use library_core::pyjson;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How the downloader introduces itself.
pub const USER_AGENT: &str = "gutenberg-library-builder/1.0";
/// Largest file (bytes) asked of the mirror.
const MIRROR_MAX: i64 = 600_000;
const MIRROR_WORKERS: usize = 12;
const WWW_WORKERS: usize = 2;
const WWW_DELAY: Duration = Duration::from_secs(1);
const MIRROR_TIMEOUT: u32 = 120;
const WWW_TIMEOUT: u32 = 900;

/// One of the EPUB builds Project Gutenberg offers for a book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// EPUB 3 with cover and images.
    Epub3Images,
    /// EPUB 2 with images.
    EpubImages,
    /// EPUB 2, text only.
    EpubNoImages,
}

impl Variant {
    /// The suffix of the download URL, e.g. `epub3.images`.
    pub fn name(self) -> &'static str {
        match self {
            Variant::Epub3Images => "epub3.images",
            Variant::EpubImages => "epub.images",
            Variant::EpubNoImages => "epub.noimages",
        }
    }
    /// `https://www.gutenberg.org/ebooks/1400.epub3.images`
    pub fn www_url(self, id: i64) -> String {
        format!("https://www.gutenberg.org/ebooks/{id}.{}", self.name())
    }
    /// The same file on the bulk mirror.
    pub fn mirror_url(self, id: i64) -> String {
        let file = match self {
            Variant::Epub3Images => format!("pg{id}-images-3.epub"),
            Variant::EpubImages => format!("pg{id}-images.epub"),
            Variant::EpubNoImages => format!("pg{id}.epub"),
        };
        format!("https://gutenberg.pglaf.org/cache/epub/{id}/{file}")
    }
}

/// Largest illustrated build (MB) kept for a book of this tier: generous for the core canon,
/// tight for the completeness tier, more for children's books.
fn cap_mb(tier: Option<f64>, children: bool) -> f64 {
    let pick = |caps: [f64; 3]| match tier {
        Some(t) if t == 1.0 => caps[0],
        Some(t) if t == 2.0 => caps[1],
        Some(t) if t == 3.0 => caps[2],
        _ => 1.0,
    };
    let cap = pick([8.0, 1.5, 0.6]);
    if children { cap.max(pick([15.0, 5.0, 1.5])) } else { cap }
}

/// The builds to try for a book, best first, each with its indexed size.
///
/// An illustrated build is taken when it costs little more than the text-only one, or when the
/// book is central enough to justify its size; `"images": true/false` on the entry overrides.
pub fn plan(sizes: EpubSizes, entry: Option<&Entry>) -> Vec<(Variant, i64)> {
    use Variant::*;
    let get = |k: &str| entry.and_then(|e| e.get(k));
    let text = |k: &str| get(k).and_then(Value::as_str);
    let mut cap = cap_mb(get("tier").and_then(Value::as_f64), text("form") == Some("children"));
    if text("domain") == Some("dickens") && text("form") == Some("novel") {
        cap = 70.0; // Dickens with the original plates
    }
    if let Some(images) = get("images") {
        cap = if py::falsy(Some(images)) { 0.0 } else { 95.0 };
    }
    let EpubSizes { epub3, images, noimages } = sizes;
    if epub3 == 0 && images == 0 && noimages == 0 {
        return vec![(Epub3Images, 0), (EpubNoImages, 0)]; // new release, sizes not indexed yet
    }
    let ok = |size: i64| size != 0 && (noimages == 0 || size as f64 <= noimages as f64 * 1.3 + 250e3 || size as f64 <= cap * 1e6);
    let wants_images = get("images") != Some(&Value::Bool(false));
    let mut order = Vec::new();
    if ok(epub3) && wants_images {
        order.push((Epub3Images, epub3));
    } else if ok(images) && wants_images {
        order.push((EpubImages, images));
    }
    if noimages != 0 {
        order.push((EpubNoImages, noimages));
    }
    if order.is_empty() {
        order.push((Epub3Images, epub3));
    }
    let (first, last) = (order[0].0, order[order.len() - 1].0);
    if last != Epub3Images && first != Epub3Images && epub3 != 0 && (epub3 as f64) < 95e6 {
        order.push((Epub3Images, epub3));
    }
    order
}

/// True when the file is a readable EPUB: a zip with the EPUB mimetype and a container file,
/// every member of which unpacks with a correct checksum.
pub fn valid_epub(path: &Path) -> bool {
    fn check(path: &Path) -> Result<bool> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let names: HashSet<String> = zip.file_names().map(String::from).collect();
        if !names.contains("mimetype") || !names.contains("META-INF/container.xml") {
            return Ok(false);
        }
        let mut mimetype = Vec::new();
        zip.by_name("mimetype")?.read_to_end(&mut mimetype)?;
        if mimetype.trim_ascii() != b"application/epub+zip" {
            return Ok(false);
        }
        for i in 0..zip.len() {
            std::io::copy(&mut zip.by_index(i)?, &mut std::io::sink())?;
        }
        Ok(true)
    }
    check(path).unwrap_or(false)
}

/// Download `url` to `out` with curl. On failure, the end of curl's message.
fn fetch(url: &str, out: &Path, max_time: u32) -> std::result::Result<(), String> {
    let run = Command::new("curl")
        .args(["-fsSL", "-A", USER_AGENT, "--connect-timeout", "20", "--max-time", &max_time.to_string(), "-o"])
        .arg(out)
        .arg(url)
        .stdin(Stdio::null())
        .output();
    match run {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(py::tail(py::strip(&String::from_utf8_lossy(&o.stderr)), 160).to_string()),
        Err(e) => Err(format!("could not run curl: {e}")),
    }
}

/// `downloads/state.json`: for each book id, what was fetched (or `{"ok": false}`).
pub type State = Map<String, Value>;

/// Read the download state; empty when nothing has been downloaded yet.
pub fn read_state(downloads: &Path) -> Result<State> {
    let path = downloads.join("state.json");
    if !path.exists() {
        return Ok(State::new());
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))
}

struct Progress {
    state: State,
    ok: usize,
    failed: usize,
}

struct Job {
    id: i64,
    order: Vec<(Variant, i64)>,
}

/// Everything the worker threads share.
struct Shared<'a> {
    downloads: &'a Path,
    total: usize,
    progress: Mutex<Progress>,
    mirror: Mutex<VecDeque<Job>>,
    www: Mutex<VecDeque<Job>>,
    www_ready: Condvar,
    mirror_workers: AtomicUsize,
    out: Mutex<Out<'a>>,
}

impl Shared<'_> {
    fn say(&self, line: String) {
        let mut out = self.out.lock().unwrap();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }

    fn save(&self) -> Result<()> {
        let p = self.progress.lock().unwrap();
        let path = self.downloads.join("state.json");
        let tmp = self.downloads.join("state.json.tmp");
        std::fs::write(&tmp, pyjson::dumps(&Value::Object(p.state.clone()), Some(0), true))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("writing {}", path.display()))
    }

    /// Count a finished book; every fiftieth saves the state and reports.
    fn done(&self, ok: bool, id: i64) {
        let (n, good, bad) = {
            let mut p = self.progress.lock().unwrap();
            if ok {
                p.ok += 1;
            } else {
                p.failed += 1;
                p.state.insert(id.to_string(), json!({"ok": false}));
            }
            (p.ok + p.failed, p.ok, p.failed)
        };
        if n % 50 == 0 {
            if let Err(e) = self.save() {
                self.say(format!("  could not save the state: {e:#}"));
            }
            self.say(format!("progress {n}/{} ok={good} failed={bad}", self.total));
        }
    }

    /// Note a completed download and remove any other build of the same book.
    fn record(&self, id: i64, variant: Variant, file: &Path) -> Result<()> {
        let data = std::fs::read(file)?;
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut p = self.progress.lock().unwrap();
        for entry in std::fs::read_dir(self.downloads)? {
            let other = entry?.file_name().to_string_lossy().into_owned();
            if other.starts_with(&format!("{id}.")) && other.ends_with(".epub") && other != name {
                std::fs::remove_file(self.downloads.join(&other))?;
            }
        }
        p.state.insert(
            id.to_string(),
            json!({"ok": true, "variant": variant.name(), "file": name, "bytes": data.len(), "sha256": library_core::sha256_hex(&data),
                   "url": variant.www_url(id), "fetched": py::today_utc()}),
        );
        Ok(())
    }

    /// Try one build from one source; the file is kept only if it is a valid EPUB.
    fn attempt(&self, id: i64, variant: Variant, mirror: bool) -> std::result::Result<(), String> {
        let file = self.downloads.join(format!("{id}.{}.epub", variant.name()));
        let part = self.downloads.join(format!("{id}.{}.epub.part.{}", variant.name(), if mirror { "mirror" } else { "www" }));
        let (url, timeout) = if mirror { (variant.mirror_url(id), MIRROR_TIMEOUT) } else { (variant.www_url(id), WWW_TIMEOUT) };
        let fetched = fetch(&url, &part, timeout);
        if fetched.is_ok() && valid_epub(&part) {
            let kept = std::fs::rename(&part, &file).map_err(anyhow::Error::from).and_then(|()| self.record(id, variant, &file));
            return kept.map_err(|e| format!("{e:#}"));
        }
        if part.exists() {
            let _ = std::fs::remove_file(&part);
        }
        Err(fetched.err().unwrap_or_default())
    }

    fn mirror_worker(&self) {
        loop {
            let Some(job) = self.mirror.lock().unwrap().pop_front() else { break };
            match self.attempt(job.id, job.order[0].0, true) {
                Ok(()) => self.done(true, job.id),
                Err(_) => {
                    // let the main site try every variant
                    self.www.lock().unwrap().push_back(job);
                    self.www_ready.notify_one();
                }
            }
        }
        self.mirror_workers.fetch_sub(1, Ordering::SeqCst);
        self.www_ready.notify_all();
    }

    fn www_worker(&self) {
        loop {
            let job = {
                let mut queue = self.www.lock().unwrap();
                loop {
                    if let Some(job) = queue.pop_front() {
                        break Some(job);
                    }
                    if self.mirror_workers.load(Ordering::SeqCst) == 0 {
                        break None;
                    }
                    queue = self.www_ready.wait_timeout(queue, Duration::from_secs(3)).unwrap().0;
                }
            };
            let Some(job) = job else { break };
            let mut ok = false;
            for (variant, _) in &job.order {
                let tried = self.attempt(job.id, *variant, false);
                std::thread::sleep(WWW_DELAY);
                match tried {
                    Ok(()) => {
                        ok = true;
                        break;
                    }
                    Err(msg) => self.say(format!("  {} {} failed: {msg}", job.id, variant.name())),
                }
            }
            self.done(ok, job.id);
        }
    }
}

/// What a download run did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Summary {
    pub ok: usize,
    pub failed: usize,
    /// Books with a good download in the state, this run and earlier ones together.
    pub total_ok: usize,
}

/// Ids of catalogued books whose file is already in `books/` (e.g. a clone with no `downloads/`).
fn already_in_library(root: &Path) -> Result<HashSet<i64>> {
    let path = root.join("catalog.json");
    if !path.exists() {
        return Ok(HashSet::new());
    }
    let text = std::fs::read_to_string(&path)?;
    let catalog: Value = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
    let books = catalog.get("books").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    Ok(books
        .iter()
        .filter(|b| b.get("path").and_then(Value::as_str).is_some_and(|p| root.join(p).exists()))
        .filter_map(|b| py::int(b.get("id")))
        .collect())
}

/// Download the given books (every merged selection when `ids` is empty) that are not already
/// here in their preferred build.
pub fn run(paths: &Paths, ids: &[i64], out: Out) -> Result<Summary> {
    let index = Index::open(&paths.data.join("pg.db"))?;
    std::fs::create_dir_all(&paths.downloads)?;
    let state = read_state(&paths.downloads)?;
    let merged = crate::merge::read_merged(&paths.data.join("merged.json"))?;
    let merged: Vec<(i64, Entry)> = merged.into_iter().filter_map(|e| py::int(e.get("pg_id")).map(|id| (id, e))).collect();
    let by_id: HashMap<i64, &Entry> = merged.iter().map(|(id, e)| (*id, e)).collect();
    let ids: Vec<i64> = if ids.is_empty() { merged.iter().map(|(id, _)| *id).collect() } else { ids.to_vec() };
    let have = already_in_library(&paths.root)?;

    let (mut mirror, mut www) = (VecDeque::new(), VecDeque::new());
    for &id in &ids {
        let order = plan(index.epub_sizes(id)?, by_id.get(&id).copied());
        let st = state.get(&id.to_string());
        if py::falsy(st) && have.contains(&id) {
            continue;
        }
        if let Some(st) = st {
            let file = st.get("file").and_then(Value::as_str);
            let current = !py::falsy(st.get("ok")) && st.get("variant").and_then(Value::as_str) == Some(order[0].0.name());
            if current && file.is_some_and(|f| paths.downloads.join(f).exists()) {
                continue;
            }
        }
        let size = order[0].1;
        let queue = if 0 < size && size <= MIRROR_MAX { &mut mirror } else { &mut www };
        queue.push_back(Job { id, order });
    }
    let total = mirror.len() + www.len();
    writeln!(out, "to fetch: {total} (mirror {}, www {}) of {} selected", mirror.len(), www.len(), ids.len())?;
    out.flush()?;

    let shared = Shared {
        downloads: &paths.downloads,
        total,
        progress: Mutex::new(Progress { state, ok: 0, failed: 0 }),
        mirror: Mutex::new(mirror),
        www: Mutex::new(www),
        www_ready: Condvar::new(),
        mirror_workers: AtomicUsize::new(MIRROR_WORKERS),
        out: Mutex::new(out),
    };
    std::thread::scope(|s| {
        for _ in 0..MIRROR_WORKERS {
            s.spawn(|| shared.mirror_worker());
        }
        for _ in 0..WWW_WORKERS {
            s.spawn(|| shared.www_worker());
        }
    });
    shared.save()?;
    let summary = {
        let p = shared.progress.lock().unwrap();
        Summary { ok: p.ok, failed: p.failed, total_ok: p.state.values().filter(|v| !py::falsy(v.get("ok"))).count() }
    };
    shared.say(format!("finished: ok={} failed={} total_ok={}", summary.ok, summary.failed, summary.total_ok));
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Variant::*;

    fn entry(v: Value) -> Entry {
        v.as_object().unwrap().clone()
    }
    fn sizes(epub3: i64, images: i64, noimages: i64) -> EpubSizes {
        EpubSizes { epub3, images, noimages }
    }

    #[test]
    fn urls() {
        assert_eq!(Epub3Images.www_url(1400), "https://www.gutenberg.org/ebooks/1400.epub3.images");
        assert_eq!(Epub3Images.mirror_url(1400), "https://gutenberg.pglaf.org/cache/epub/1400/pg1400-images-3.epub");
        assert_eq!(EpubImages.mirror_url(5), "https://gutenberg.pglaf.org/cache/epub/5/pg5-images.epub");
        assert_eq!(EpubNoImages.mirror_url(5), "https://gutenberg.pglaf.org/cache/epub/5/pg5.epub");
    }

    #[test]
    fn plans() {
        let t = |tier: i64| entry(json!({"tier": tier, "form": "novel", "domain": "x"}));
        // sizes unknown: try the illustrated build, then plain
        assert_eq!(plan(sizes(0, 0, 0), None), [(Epub3Images, 0), (EpubNoImages, 0)]);
        // images cost little
        assert_eq!(plan(sizes(500_000, 480_000, 300_000), Some(&t(3))), [(Epub3Images, 500_000), (EpubNoImages, 300_000)]);
        // too big for tier 3, fine for tier 1
        assert_eq!(plan(sizes(5_000_000, 4_000_000, 300_000), Some(&t(3))), [(EpubNoImages, 300_000), (Epub3Images, 5_000_000)]);
        assert_eq!(plan(sizes(5_000_000, 4_000_000, 300_000), Some(&t(1))), [(Epub3Images, 5_000_000), (EpubNoImages, 300_000)]);
        // the older illustrated build when only it fits
        assert_eq!(plan(sizes(9_000_000, 500_000, 300_000), Some(&t(2))), [(EpubImages, 500_000), (EpubNoImages, 300_000), (Epub3Images, 9_000_000)]);
        // children's books and Dickens's novels get more room
        let child = entry(json!({"tier": 3, "form": "children"}));
        assert_eq!(plan(sizes(1_400_000, 0, 300_000), Some(&child))[0], (Epub3Images, 1_400_000));
        let dickens = entry(json!({"tier": 3, "form": "novel", "domain": "dickens"}));
        assert_eq!(plan(sizes(60_000_000, 0, 900_000), Some(&dickens))[0], (Epub3Images, 60_000_000));
        // per-book override, both ways
        let never = entry(json!({"tier": 1, "images": false}));
        assert_eq!(plan(sizes(310_000, 0, 300_000), Some(&never)), [(EpubNoImages, 300_000), (Epub3Images, 310_000)]);
        let always = entry(json!({"tier": 3, "images": true}));
        assert_eq!(plan(sizes(90_000_000, 0, 300_000), Some(&always))[0], (Epub3Images, 90_000_000));
        // no text-only build at all
        assert_eq!(plan(sizes(99_000_000, 0, 0), Some(&t(3))), [(Epub3Images, 99_000_000)]);
        // not in the selection: the default cap of 1 MB
        assert_eq!(plan(sizes(2_000_000, 0, 300_000), None), [(EpubNoImages, 300_000), (Epub3Images, 2_000_000)]);
    }
}
