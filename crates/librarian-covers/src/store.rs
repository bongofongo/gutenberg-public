//! Where things are kept: the working folder with its images and caches, and the index files.
use crate::imaging::{self, Filter};
use anyhow::{bail, Context, Result};
use library_core::covers::CoverRecord;
use library_core::{pyjson, sha256_hex, Library};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Taller images are reduced to this height.
pub const MAX_HEIGHT: u32 = 1600;
/// Larger files are re-encoded even when they could be kept as they came.
const MAX_KEPT_BYTES: usize = 900_000;
/// Anything smaller than this is not a usable cover.
const MIN_SIZE: (u32, u32) = (150, 200);
const JPEG_QUALITY: u8 = 84;

/// The folders a run reads and writes.
#[derive(Debug, Clone)]
pub struct Workspace<'a> {
    pub lib: &'a Library,
    /// Holds `img/`, `thumbs/` and the harvest caches. Not in git.
    pub work: PathBuf,
    /// Holds the `<source>.jsonl` indexes and their README. In git.
    pub index: PathBuf,
}

impl<'a> Workspace<'a> {
    /// `work` defaults to `data/covers` in the library and `index` to `covers`.
    pub fn new(lib: &'a Library, work: Option<PathBuf>, index: Option<PathBuf>) -> Self {
        Workspace { lib, work: work.unwrap_or_else(|| lib.path("data/covers")), index: index.unwrap_or_else(|| lib.path("covers")) }
    }
    pub fn img(&self) -> PathBuf { self.work.join("img") }
    pub fn thumbs(&self) -> PathBuf { self.work.join("thumbs") }
    pub fn index_file(&self, source: &str) -> PathBuf { self.index.join(format!("{source}.jsonl")) }
}

/// The part of a [`CoverRecord`] that describes the stored file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stored {
    /// Path under `img/`, with forward slashes.
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub sha256: String,
}

/// The description of one cover: who it is for and what it is called, the file, and where it came from.
pub struct Describe<'a> {
    pub id: u32,
    pub key: String,
    pub source: &'a str,
    pub kind: &'a str,
    pub license: String,
    pub credit: String,
    pub source_url: String,
    pub note: String,
    pub detail: Option<f64>,
}

impl Stored {
    pub fn record(&self, d: Describe) -> CoverRecord {
        CoverRecord {
            id: d.id, key: d.key, source: d.source.to_string(), kind: d.kind.to_string(),
            file: self.file.clone(), width: self.width, height: self.height, bytes: self.bytes, sha256: self.sha256.clone(),
            license: d.license, credit: d.credit, source_url: d.source_url, note: d.note, detail: d.detail,
        }
    }
    pub fn of(record: &CoverRecord) -> Self {
        Stored { file: record.file.clone(), width: record.width, height: record.height, bytes: record.bytes, sha256: record.sha256.clone() }
    }
}

/// An image ready to be written: its final bytes, extension and size.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared<'a> {
    pub data: Cow<'a, [u8]>,
    /// `jpg` or `png`.
    pub ext: &'static str,
    pub width: u32,
    pub height: u32,
    /// The bytes are the ones that came in.
    pub kept: bool,
}

/// Decide what to store for a downloaded image, or `None` if it is unusable (not an image, or too small).
/// With `keep`, a JPEG or PNG of reasonable size is kept byte for byte; anything else becomes a JPEG
/// no taller than [`MAX_HEIGHT`].
pub fn prepare(data: &[u8], keep: bool) -> Option<Prepared<'_>> {
    let img = imaging::decode(data).ok()?;
    let (width, height) = (img.width(), img.height());
    if width < MIN_SIZE.0 || height < MIN_SIZE.1 { return None; }
    let ext = match imaging::format(data) {
        Some(image::ImageFormat::Jpeg) => Some("jpg"),
        Some(image::ImageFormat::Png) => Some("png"),
        _ => None,
    };
    if let (true, Some(ext)) = (keep && height <= MAX_HEIGHT && data.len() < MAX_KEPT_BYTES, ext) {
        return Some(Prepared { data: Cow::Borrowed(data), ext, width, height, kept: true });
    }
    let mut rgb = imaging::rgb(&img);
    if height > MAX_HEIGHT {
        let scaled = (width as f64 * MAX_HEIGHT as f64 / height as f64).round_ties_even().max(1.0) as usize;
        rgb = imaging::resize(&rgb, scaled, MAX_HEIGHT as usize, Filter::Lanczos);
    }
    let encoded = imaging::encode_jpeg(&rgb, JPEG_QUALITY).ok()?;
    Some(Prepared { data: Cow::Owned(encoded), ext: "jpg", width: rgb.width as u32, height: rgb.height as u32, kept: false })
}

impl Prepared<'_> {
    /// Write the image as `img/<rel>.jpg` or `.png` and describe it.
    pub fn save(&self, img_dir: &Path, rel: &str) -> Result<Stored> {
        let file = format!("{rel}.{}", self.ext);
        write_file(&img_dir.join(&file), &self.data)?;
        Ok(Stored { file, width: self.width, height: self.height, bytes: self.data.len() as u64, sha256: sha256_hex(&self.data) })
    }
}

/// Save an image as `img/<rel>.jpg` or `.png` and describe it; `None` if it is unusable.
pub fn store(img_dir: &Path, data: &[u8], rel: &str, keep: bool) -> Result<Option<Stored>> {
    prepare(data, keep).map(|p| p.save(img_dir, rel)).transpose()
}

/// Write a file through a temporary neighbour, creating folders as needed, so a crash never leaves half a file.
pub fn write_file(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?; }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let part = path.with_file_name(name);
    std::fs::write(&part, data).with_context(|| format!("writing {}", part.display()))?;
    std::fs::rename(&part, path).with_context(|| format!("writing {}", path.display()))
}

/// The records of one index file; an absent file has none.
pub fn read_index(path: &Path) -> Result<Vec<CoverRecord>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty())
        .map(|(n, l)| serde_json::from_str(l).with_context(|| format!("{} line {}", path.display(), n + 1)))
        .collect()
}

/// Every index in the folder, by source name, in name order.
pub fn read_indexes(dir: &Path) -> Result<Vec<(String, Vec<CoverRecord>)>> {
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).filter_map(|n| n.strip_suffix(".jsonl").map(str::to_string)).collect(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    names.sort();
    names.into_iter().map(|n| Ok((n.clone(), read_index(&dir.join(format!("{n}.jsonl")))?))).collect()
}

/// The text of an index file: one record per line, by book id and then key.
pub fn index_text(records: &mut [CoverRecord]) -> String {
    records.sort_by(|a, b| (a.id, &a.key).cmp(&(b.id, &b.key)));
    records.iter().map(|r| pyjson::to_string(r, None, false) + "\n").collect()
}

/// Write `<source>.jsonl` and say how much is in it.
pub fn write_index(dir: &Path, source: &str, mut records: Vec<CoverRecord>) -> Result<()> {
    write_file(&dir.join(format!("{source}.jsonl")), index_text(&mut records).as_bytes())?;
    println!("{}", summary(source, &records));
    Ok(())
}

pub fn summary(source: &str, records: &[CoverRecord]) -> String {
    let books: HashSet<u32> = records.iter().map(|r| r.id).collect();
    format!("{source}: {} images for {} books", records.len(), books.len())
}

/// Read a cache file from the working folder; an absent file gives the default (empty) cache.
pub fn load_cache<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Write a cache file: one line of JSON, ASCII only, as these files have always been written.
pub fn save_cache<T: Serialize>(path: &Path, cache: &T) -> Result<()> {
    write_file(path, pyjson::to_string(cache, None, true).as_bytes())
}

/// Every file under a folder as a path relative to it with forward slashes, sorted. An absent folder has none.
pub fn files_under(root: &Path) -> Result<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else { bail!("{} has a name that is not Unicode", entry.path().display()) };
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let kind = entry.file_type()?;
            if kind.is_dir() { walk(&entry.path(), &rel, out)?; } else if kind.is_file() { out.push(rel); }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if root.is_dir() { walk(root, "", &mut out)?; }
    out.sort();
    Ok(out)
}

/// How files that are no longer wanted are treated.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pruning {
    /// Only report what would be removed.
    pub dry_run: bool,
    /// Go ahead even when a large share of the files would go.
    pub force: bool,
}

/// Delete the `candidates` (paths relative to `root`) that are not in `wanted`; returns how many.
///
/// The images are a harvest that took days, so this refuses to act on anything that looks like a
/// mistake: nothing wanted at all, or more than a quarter of the candidates unwanted (unless forced).
pub fn prune(root: &Path, candidates: &[String], wanted: &HashSet<String>, what: &str, pruning: Pruning) -> Result<usize> {
    let unwanted: Vec<&String> = candidates.iter().filter(|c| !wanted.contains(*c)).collect();
    if unwanted.is_empty() { return Ok(0); }
    if pruning.dry_run {
        for rel in unwanted.iter().take(20) { println!("  would remove {rel}"); }
        if unwanted.len() > 20 { println!("  ... and {} more", unwanted.len() - 20); }
        return Ok(unwanted.len());
    }
    if !pruning.force && (wanted.is_empty() || unwanted.len() * 4 > candidates.len()) {
        bail!("{} of {} {what} under {} would be removed, which looks like a mistake; nothing was deleted. Look with --dry-run, and pass --force if this is intended.",
              unwanted.len(), candidates.len(), root.display());
    }
    for rel in &unwanted {
        let path = root.join(rel);
        std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    }
    Ok(unwanted.len())
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A fresh empty folder for one test, under the system's temporary folder.
    pub fn scratch(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("librarian-covers-{}-{}-{name}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A JPEG with some structure in it, so it is neither blank nor tiny.
    pub fn sample_jpeg(width: usize, height: usize, seed: u8) -> Vec<u8> {
        let data = (0..width * height * 3).map(|i| (((i / 3 % width) / 16 + (i / 3 / width) / 16) as u8).wrapping_mul(37).wrapping_add(seed)).collect();
        imaging::encode_jpeg(&imaging::Pixels::new(width, height, 3, data), 90).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn small_and_broken_images_are_unusable() {
        assert_eq!(prepare(b"<html>not found</html>", true), None);
        assert_eq!(prepare(&sample_jpeg(149, 400, 0), true), None);
        assert_eq!(prepare(&sample_jpeg(400, 199, 0), true), None);
        let ok = sample_jpeg(150, 200, 0);
        let truncated = &ok[..ok.len() / 2];
        assert!(prepare(&ok, true).is_some());
        assert_eq!(prepare(truncated, true), None);
    }

    #[test]
    fn reasonable_images_are_kept_and_others_reencoded() {
        let jpeg = sample_jpeg(300, 450, 1);
        let kept = prepare(&jpeg, true).unwrap();
        assert!(kept.kept && kept.ext == "jpg" && kept.data == jpeg && (kept.width, kept.height) == (300, 450));
        let again = prepare(&jpeg, false).unwrap();
        assert!(!again.kept && again.ext == "jpg" && again.data != jpeg);

        let size = |width: usize, height: usize| prepare(&sample_jpeg(width, height, 2), true).map(|p| (p.kept, p.width, p.height));
        assert_eq!(size(1001, 2000), Some((false, 801, 1600)));      // 800.8 rounds up
        assert_eq!(size(1125, 2000), Some((false, 900, 1600)));
        assert_eq!(size(205, 1640), Some((false, 200, 1600)));

        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(200, 300, image::Rgba([9, 99, 199, 128]))).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let kept = prepare(&png, true).unwrap();
        assert!(kept.kept && kept.ext == "png");
        assert_eq!(prepare(&png, false).unwrap().ext, "jpg");
    }

    #[test]
    fn storing_writes_the_file_it_describes() {
        let dir = scratch("store");
        let jpeg = sample_jpeg(200, 300, 3);
        let s = store(&dir, &jpeg, "D/Dickens, Charles/Great Expectations/archive-1-cover", true).unwrap().unwrap();
        assert_eq!(s.file, "D/Dickens, Charles/Great Expectations/archive-1-cover.jpg");
        assert_eq!((s.width, s.height, s.bytes), (200, 300, jpeg.len() as u64));
        assert_eq!(std::fs::read(dir.join(&s.file)).unwrap(), jpeg);
        assert_eq!(s.sha256, sha256_hex(&jpeg));
        assert_eq!(files_under(&dir).unwrap(), vec![s.file.clone()]);
        assert_eq!(store(&dir, b"junk", "x/y", true).unwrap(), None);
    }

    fn record(id: u32, key: &str, detail: Option<f64>) -> CoverRecord {
        Stored { file: format!("É/x/{key}.jpg"), width: 1, height: 2, bytes: 3, sha256: "ab".into() }.record(Describe {
            id, key: key.into(), source: "internet-archive", kind: "binding", license: "Public domain (USA)".into(),
            credit: "c".into(), source_url: "u".into(), note: "n".into(), detail,
        })
    }

    #[test]
    fn index_lines_are_sorted_and_in_field_order() {
        let mut records = vec![record(12, "archive-1-title", None), record(5, "gutenberg", None), record(12, "archive-1-cover", Some(0.05))];
        let text = index_text(&mut records);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with(r#"{"id": 5, "key": "gutenberg""#));
        assert_eq!(lines[1], r#"{"id": 12, "key": "archive-1-cover", "source": "internet-archive", "kind": "binding", "file": "É/x/archive-1-cover.jpg", "width": 1, "height": 2, "bytes": 3, "sha256": "ab", "license": "Public domain (USA)", "credit": "c", "source_url": "u", "note": "n", "detail": 0.05}"#);
        assert!(lines[2].ends_with(r#""note": "n"}"#));
        assert_eq!(summary("x", &records), "x: 3 images for 2 books");
    }

    #[test]
    fn pruning_is_careful() {
        let dir = scratch("prune");
        for name in ["a/1.jpg", "a/2.jpg", "b/3.jpg", "b/4.jpg", "b/5.jpg"] { write_file(&dir.join(name), b"x").unwrap(); }
        let all = files_under(&dir).unwrap();
        assert_eq!(all.len(), 5);
        let wanted: HashSet<String> = ["a/1.jpg", "a/2.jpg", "b/3.jpg", "b/4.jpg"].into_iter().map(String::from).collect();
        // a dry run touches nothing
        assert_eq!(prune(&dir, &all, &wanted, "images", Pruning { dry_run: true, force: false }).unwrap(), 1);
        assert_eq!(files_under(&dir).unwrap().len(), 5);
        // losing most of the files is refused, and nothing is deleted
        let few: HashSet<String> = ["a/1.jpg".to_string()].into();
        assert!(prune(&dir, &all, &few, "images", Pruning::default()).is_err());
        assert!(prune(&dir, &all, &HashSet::new(), "images", Pruning::default()).is_err());
        assert_eq!(files_under(&dir).unwrap().len(), 5);
        // a small share goes
        assert_eq!(prune(&dir, &all, &wanted, "images", Pruning::default()).unwrap(), 1);
        assert_eq!(files_under(&dir).unwrap(), vec!["a/1.jpg", "a/2.jpg", "b/3.jpg", "b/4.jpg"]);
        // and with force, whatever is asked
        assert_eq!(prune(&dir, &files_under(&dir).unwrap(), &few, "images", Pruning { dry_run: false, force: true }).unwrap(), 3);
        assert_eq!(files_under(&dir).unwrap(), vec!["a/1.jpg"]);
    }
}
