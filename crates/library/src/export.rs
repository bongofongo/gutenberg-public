//! Copying books out of the library: to a folder (an e-reader, say) or into one zip, optionally with
//! covers applied. A folder remembers what was put there in `.library-export.json`, so the same
//! command run again only does what changed, and `library sync` can bring it up to date.
use crate::out::plural;
use crate::{say, Ctx};
use anyhow::{bail, Context, Result};
use library_core::covers::{choose, dress, CoverIndex, CoverRecord, CoverStore, Picks, Style};
use library_core::git::BookSource;
use library_core::lists::{Collections, Resolver, Selector};
use library_core::{mb, pyjson, Book, Library};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = ".library-export.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: u32,
    /// sha256 of the Project Gutenberg file this copy was made from.
    pub source: String,
    /// Key of the cover put on it, or null when it is as published.
    pub cover: Option<String>,
    /// Whether the copy's metadata was rewritten from the catalog.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tidy: bool,
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub selection: Vec<Selector>,
    pub covers: Option<String>,
    pub flat: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tidy: bool,
    pub files: BTreeMap<String, Entry>,
}
impl Manifest {
    pub fn load(dir: &Path) -> Option<Manifest> { serde_json::from_str(&std::fs::read_to_string(dir.join(MANIFEST)).ok()?).ok() }
    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::write(dir.join(MANIFEST), pyjson::to_string(self, Some(1), false) + "\n")?;
        Ok(())
    }
}

pub struct Options {
    pub to: PathBuf,
    pub flat: bool,
    pub covers: Option<Style>,
    /// Write the catalog's title, author, year and series into each copy.
    pub tidy: bool,
    /// Remove books this tool put there earlier that are no longer selected.
    pub prune: bool,
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub written: usize,
    pub unchanged: usize,
    pub removed: usize,
    /// Books `--except` kept out.
    pub left_out: usize,
    pub failed: usize,
    pub dressed: usize,
    pub tidied: usize,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

/// `Author/Title.epub`, or `Author - Title.epub` when flat.
pub fn rel_path(b: &Book, flat: bool) -> String {
    if flat { format!("{} - {}", b.author_folder(), b.file_name()) } else { format!("{}/{}", b.author_folder(), b.file_name()) }
}

pub fn expand(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    let p = match (s.strip_prefix("~/"), std::env::var_os("HOME")) { (Some(rest), Some(h)) => PathBuf::from(h).join(rest), _ => p.to_path_buf() };
    if p.is_absolute() { p } else { std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p) }
}

/// What each book would get.
pub fn plan<'a>(books: &[&'a Book], covers: &'a CoverIndex, picks: &Picks, style: Option<Style>) -> Vec<(&'a Book, Option<&'a CoverRecord>)> {
    books.iter().map(|b| (*b, style.and_then(|s| choose(covers.of(b.id), picks.get(b.id), s)))).collect()
}

pub fn run(lib: &Library, selection: &[Selector], o: &Options) -> Result<Summary> {
    let (books, cols) = (lib.books()?, Collections::load(lib)?);
    let r = Resolver::new(&books);
    let bs = r.resolve(selection, &cols)?;
    let dest = expand(&o.to);
    // a folder keeps the way it was first filled, so adding to it never undoes the books already there
    let kept;
    let o = match Manifest::load(&dest).filter(|_| !dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))) {
        Some(m) => {
            let covers = match (o.covers, &m.covers) { (None, Some(c)) => c.parse::<Style>().ok(), (c, _) => c };
            kept = Options { to: o.to.clone(), flat: m.flat, covers, tidy: o.tidy || m.tidy, prune: o.prune, dry_run: o.dry_run };
            if kept.flat != o.flat { eprintln!("(this folder holds books as {}; keeping that)", if m.flat { "\"Author - Title.epub\"" } else { "Author/Title.epub" }); }
            if kept.covers != o.covers { eprintln!("(this folder uses the {} covers; keeping that)", m.covers.as_deref().unwrap_or("")); }
            if kept.tidy != o.tidy { eprintln!("(this folder's books have tidied metadata; keeping that)"); }
            &kept
        }
        None => o,
    };
    let covers = if o.covers.is_some() { CoverIndex::load(lib)? } else { CoverIndex::default() };
    let picks = Picks::load(lib)?;
    let planned = plan(&bs, &covers, &picks, o.covers);
    let store = CoverStore::new(lib);
    let mut source = BookSource::new(lib);
    let mut sum = Summary { left_out: r.left_out(selection, &cols)?, ..Default::default() };
    let as_zip = dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));

    let old = if as_zip { None } else { Manifest::load(&dest) };
    let mut files: BTreeMap<String, Entry> = BTreeMap::new();
    let mut todo = Vec::new();
    for (b, rec) in &planned {
        let rel = rel_path(b, o.flat);
        let want = Entry { id: b.id, source: b.sha256.clone(), cover: rec.map(|r| r.key.clone()), tidy: o.tidy };
        let same = old.as_ref().is_some_and(|m| m.files.get(&rel) == Some(&want)) && dest.join(&rel).is_file();
        if same { sum.unchanged += 1; } else { todo.push((*b, *rec, rel.clone())); }
        files.insert(rel, want);
    }
    let stale: Vec<String> = match &old {
        Some(m) if o.prune => m.files.keys().filter(|k| !files.contains_key(*k)).cloned().collect(),
        _ => Vec::new(),
    };
    if o.dry_run {
        sum.written = todo.len();
        sum.removed = stale.len();
        sum.dressed = todo.iter().filter(|t| t.1.is_some()).count();
        if o.tidy { sum.tidied = todo.len(); }
        sum.bytes = todo.iter().map(|t| t.0.bytes).sum();
        return Ok(sum);
    }

    let need: Vec<&Book> = todo.iter().map(|t| t.0).collect();
    let missing = source.prepare(&need)?;
    if missing > 0 { eprintln!("Fetched {} that {} not checked out here.", plural(missing, "book"), if missing == 1 { "is" } else { "are" }); }
    let images: Vec<String> = todo.iter().filter_map(|t| t.1.map(|r| r.image_path())).collect();
    if !images.is_empty() { store.files(&images)?; }

    let mut zip = if as_zip {
        if let Some(d) = dest.parent() { std::fs::create_dir_all(d)?; }
        Some(library_core::zipw::Writer::new(std::io::BufWriter::new(std::fs::File::create(&dest).with_context(|| format!("cannot write {}", dest.display()))?)))
    } else {
        std::fs::create_dir_all(&dest).with_context(|| format!("cannot create {}", dest.display()))?;
        None
    };
    let top = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    for (b, rec, rel) in &todo {
        let Some(data) = source.bytes(b) else {
            sum.warnings.push(format!("could not get {}", b.path));
            sum.failed += 1;
            files.remove(rel);
            continue;
        };
        let (data, used, warn) = dress(b, data, *rec, &store);
        if let Some(w) = warn { sum.warnings.push(w); }
        if used.is_some() { sum.dressed += 1; } else if let Some(e) = files.get_mut(rel) { e.cover = None; }
        let data = if o.tidy {
            let (data, warn) = library_core::covers::tidy(b, data);
            match warn { Some(w) => { sum.warnings.push(w); if let Some(e) = files.get_mut(rel) { e.tidy = false; } } None => sum.tidied += 1 }
            data
        } else { data };
        match &mut zip {
            Some(z) => z.add(&format!("{top}/{rel}"), &data)?,
            None => {
                let out = dest.join(rel);
                if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
                let part = out.with_extension("epub.part");
                std::fs::write(&part, &data).with_context(|| format!("cannot write {}", out.display()))?;
                std::fs::rename(&part, &out)?;
            }
        }
        sum.written += 1;
        sum.bytes += data.len() as u64;
    }
    if let Some(z) = zip { z.finish()?; return Ok(sum); }

    for rel in &stale {
        let f = dest.join(rel);
        if f.is_file() { std::fs::remove_file(&f)?; sum.removed += 1; }
        if let Some(d) = f.parent() { if d != dest { let _ = std::fs::remove_dir(d); } }   // only succeeds when empty
    }
    // without pruning, what was there before is still there: keep it on the books and in the selection
    let mut m = Manifest { selection: selection.to_vec(), covers: o.covers.map(|s| s.name().to_string()), flat: o.flat, tidy: o.tidy, files };
    if let (Some(old), false) = (old, o.prune) {
        for (k, v) in old.files { m.files.entry(k).or_insert(v); }
        for s in old.selection.into_iter().rev() { if !m.selection.contains(&s) { m.selection.insert(0, s); } }
    }
    m.save(&dest)?;
    remember(lib, &dest);
    Ok(sum)
}

/// Folders exported to from this clone, so `library sync` with no arguments knows where to go.
fn registry(lib: &Library) -> Option<PathBuf> { Some(lib.git_dir().ok()?.join("info").join("library-exports.json")) }
pub fn remembered(lib: &Library) -> Vec<PathBuf> {
    registry(lib).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
pub fn remember(lib: &Library, dest: &Path) {
    let Some(p) = registry(lib) else { return };
    let mut all = remembered(lib);
    if !all.iter().any(|d| d == dest) {
        all.push(dest.to_path_buf());
        let _ = std::fs::write(p, pyjson::to_string(&all, Some(1), false) + "\n");
    }
}

pub fn report(sum: &Summary, dest: &Path, covers: Option<Style>, dry: bool) {
    for w in &sum.warnings { say!("  {w}"); }
    let verb = if dry { "Would copy" } else { "Copied" };
    let mut line = format!("{verb} {} ({}) to {}", plural(sum.written, "book"), mb(sum.bytes), dest.display());
    if sum.unchanged > 0 { line.push_str(&format!("; {} already there", sum.unchanged)); }
    if sum.removed > 0 { line.push_str(&format!("; {} {}", sum.removed, if dry { "would be removed" } else { "removed" })); }
    say!("{line}");
    if sum.left_out > 0 { say!("Left out {} that {} in the collections given with --except.", plural(sum.left_out, "book"), if sum.left_out == 1 { "is" } else { "are" }); }
    if let Some(s) = covers {
        if sum.dressed > 0 { say!("{} of them {} a different cover ({s}); those copies no longer match the catalog checksums.", sum.dressed, if dry { "would get" } else { "were given" }); }
    }
    if sum.tidied > 0 {
        let also = if covers.is_some() && sum.dressed > 0 { "" } else { "; those copies no longer match the catalog checksums" };
        say!("{} {} the catalog's title, author, year and series written in{also}.", sum.tidied, if dry { "would get" } else { "had" });
    }
    if sum.failed > 0 { say!("{} could not be copied.", plural(sum.failed, "book")); }
}

pub fn export_cmd(ctx: &Ctx, a: &crate::ExportArgs) -> Result<()> {
    let cols = Collections::load(&ctx.lib)?;
    let except = a.except.iter().map(|n| Ok(cols.find(n)?.slug.clone())).collect::<Result<Vec<_>>>()?;
    let selection = Selector::without(a.sel.selectors(&cols, true)?, except);
    let o = Options { to: a.to.clone(), flat: a.flat, covers: a.covers, tidy: a.tidy, prune: a.prune, dry_run: a.dry_run };
    let covers = a.covers.or_else(|| Manifest::load(&expand(&a.to)).and_then(|m| m.covers).and_then(|c| c.parse().ok()));
    let sum = run(&ctx.lib, &selection, &o)?;
    if ctx.json { crate::out::json(&sum); } else { report(&sum, &expand(&a.to), covers, a.dry_run); }
    Ok(())
}

pub fn sync_cmd(ctx: &Ctx, dirs: &[PathBuf], dry_run: bool) -> Result<()> {
    let dirs: Vec<PathBuf> = if dirs.is_empty() { remembered(&ctx.lib) } else { dirs.iter().map(|d| expand(d)).collect() };
    if dirs.is_empty() { bail!("Nothing to sync yet: `library export NAME --to FOLDER` first, then `library sync` keeps that folder up to date."); }
    for d in dirs {
        let Some(m) = Manifest::load(&d) else {
            say!("{}: not there right now, or not a folder this tool exported to; skipped.", d.display());
            continue;
        };
        let covers = match &m.covers { Some(s) => Some(s.parse::<Style>()?), None => None };
        let o = Options { to: d.clone(), flat: m.flat, covers, tidy: m.tidy, prune: true, dry_run };
        match run(&ctx.lib, &m.selection, &o) {
            Ok(sum) => { say!("{}  [{}]", d.display(), m.selection.iter().map(|s| s.describe()).collect::<Vec<_>>().join(", ")); report(&sum, &d, covers, dry_run); }
            Err(e) => say!("{}: {e:#}", d.display()),
        }
    }
    Ok(())
}
