//! Editions: other repositories generated from this one.
//!
//! This library is the only place anything is edited. An edition is a named selection of it,
//! described by `editions/<name>.json`, which `librarian edition publish <name>` turns into a
//! complete repository of its own (books, catalog, indexes, collections, covers, tools, README)
//! and pushes. Nothing is ever edited in the edition; publishing again brings it up to date.
//!
//! ```json
//! {"repository": "owner/name",
//!  "title": "Gutenberg Library: public domain edition",
//!  "about": "One paragraph for the top of its README.",
//!  "select": [{"worldwide": true}],
//!  "worldwide_only": true,
//!  "covers": "title-pages"}
//! ```
//!
//! Files under `editions/<name>/` are laid over the generated repository, path for path: the place
//! for a screenshot or page that should differ in the edition.
//!
//! `select` takes collection names and filters, as the command line does. With `worldwide_only`
//! (the default) a book whose catalog record does not say `public_domain_life_plus_70: true` is
//! left out whatever the selection says, and the build fails if one would get through.
use anyhow::{bail, Context, Result};
use library_core::covers::CoverRecord;
use library_core::git::{git, git_in, ok};
use library_core::lists::{Collection, Collections, Resolver, Selector, MINE_GROUP};
use library_core::{mb, pyjson, Book, Library};
use librarian_catalog as cat;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// Which cover candidates an edition carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CoverLevel {
    /// Only previews of the covers already inside the EPUBs
    Embedded,
    /// And title pages of early editions
    #[default]
    TitlePages,
    /// And the bindings of early editions
    Period,
    /// Everything, Standard Ebooks designs included
    All,
}
impl CoverLevel {
    fn allows(self, r: &CoverRecord) -> bool {
        match (r.source.as_str(), r.kind.as_str()) {
            ("gutenberg", _) => true,
            ("standard-ebooks", _) => self >= CoverLevel::All,
            (_, "title-page") => self >= CoverLevel::TitlePages,
            _ => self >= CoverLevel::Period,
        }
    }
    fn name(self) -> &'static str {
        match self { CoverLevel::Embedded => "embedded", CoverLevel::TitlePages => "title-pages", CoverLevel::Period => "period", CoverLevel::All => "all" }
    }
    fn words(self) -> &'static str {
        match self {
            CoverLevel::Embedded => "Each book has the cover Project Gutenberg published it with; no others are offered in this edition.",
            CoverLevel::TitlePages => "Besides the cover each book was published with, this edition offers the title pages of early editions, from library scans at the Internet Archive.",
            CoverLevel::Period => "Besides the cover each book was published with, this edition offers the bindings and title pages of early editions, from library scans at the Internet Archive.",
            CoverLevel::All => "Besides the cover each book was published with, this edition offers Standard Ebooks designs and the bindings and title pages of early editions.",
        }
    }
    /// The pack kinds worth publishing for this level.
    fn kinds(self) -> Vec<&'static str> {
        match self {
            CoverLevel::Embedded => vec!["collections"],
            CoverLevel::TitlePages | CoverLevel::Period => vec!["collections", "collections-original", "covers"],
            CoverLevel::All => vec!["collections", "collections-designed", "collections-original", "covers"],
        }
    }
}

fn yes() -> bool { true }

#[derive(Debug, Deserialize)]
pub struct Edition {
    /// owner/name on GitHub; empty until the repository exists
    #[serde(default)]
    pub repository: String,
    pub title: String,
    pub about: String,
    pub select: Vec<Selector>,
    #[serde(default = "yes")]
    pub worldwide_only: bool,
    #[serde(default)]
    pub covers: CoverLevel,
}

#[derive(clap::Subcommand, Debug)]
pub enum Cmd {
    /// The editions defined in editions/, and what each would hold
    List,
    /// Generate an edition into a folder without pushing anything
    ///
    /// The folder must be empty or hold an earlier build of an edition. Books are hard-linked
    /// from this library where the filesystem allows, so a build takes little extra space.
    Build {
        /// The edition: editions/NAME.json
        name: String,
        /// Where to build [default: data/editions/NAME]
        #[arg(long, value_name = "DIR")]
        to: Option<PathBuf>,
    },
    /// Build an edition and push it to its repository: branch main, and branch covers for the images
    ///
    /// Large pushes go in several commits so that none is too big for GitHub; a run that is
    /// interrupted can simply be started again.
    Publish {
        name: String,
        #[arg(long, value_name = "DIR")]
        to: Option<PathBuf>,
        /// Commit but do not push
        #[arg(long)]
        no_push: bool,
        /// Largest amount to send in one push
        #[arg(long, value_name = "MB", default_value_t = 600)]
        batch_mb: u64,
        /// Text to add to the end of each commit message
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// Push to this git URL or folder instead of the edition's repository on GitHub
        #[arg(long, value_name = "URL")]
        remote: Option<String>,
    },
}

pub fn load(lib: &Library, name: &str) -> Result<Edition> {
    let path = lib.path(&format!("editions/{name}.json"));
    let text = std::fs::read_to_string(&path).with_context(|| format!("no edition called {name} ({} is missing)", path.display()))?;
    serde_json::from_str(&text).with_context(|| path.display().to_string())
}

fn names(lib: &Library) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(lib.path("editions")).into_iter().flatten().filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(String::from)).collect();
    v.sort();
    v
}

/// The books of an edition, in catalog order.
fn select<'a>(ed: &Edition, books: &'a [Book], cols: &Collections) -> Result<Vec<&'a Book>> {
    let resolver = Resolver::new(books);
    let chosen: HashSet<u32> = resolver.resolve(&ed.select, cols)?.iter().map(|b| b.id).collect();
    Ok(books.iter().filter(|b| chosen.contains(&b.id) && !b.copyrighted && (!ed.worldwide_only || b.worldwide())).collect())
}

struct Built {
    main: PathBuf,
    covers: PathBuf,
    books: usize,
    bytes: u64,
}

const MARKER: &str = "edition.json";
/// What an edition repository holds besides books: everything else at its top level is removed on each build.
const KEEP: [&str; 2] = [".git", "books"];

fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

/// Make `to` the same file as `from` unless it already is: a hard link where possible, else a copy.
fn place(from: &Path, to: &Path) -> Result<bool> {
    let want = std::fs::metadata(from).with_context(|| format!("{} is missing; editions are built from a full copy of the library", from.display()))?;
    if let Ok(have) = std::fs::metadata(to) {
        if have.len() == want.len() && have.modified().ok() == want.modified().ok() { return Ok(false); }
        std::fs::remove_file(to)?;
    }
    if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
    if std::fs::hard_link(from, to).is_err() {
        std::fs::copy(from, to).with_context(|| format!("copying to {}", to.display()))?;
        // keep the time, which is how the next build knows the file is unchanged
        if let (Ok(f), Ok(t)) = (std::fs::File::options().write(true).open(to), want.modified()) { let _ = f.set_modified(t); }
    }
    Ok(true)
}

/// Every file under `dir`, as paths relative to it with `/` separators.
fn walk(dir: &Path) -> Vec<String> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) { go(base, &p, out) } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
            }
        }
    }
    let mut out = Vec::new();
    go(dir, dir, &mut out);
    out
}

/// Make the files under `dest/<top>` exactly `wanted` (relative path -> source file). Returns (placed, removed).
fn mirror(dest: &Path, top: &str, wanted: &BTreeMap<String, PathBuf>) -> Result<(usize, usize)> {
    let (mut placed, mut removed) = (0, 0);
    for rel in walk(&dest.join(top)) {
        let rel = format!("{top}/{rel}");
        if !wanted.contains_key(&rel) {
            std::fs::remove_file(dest.join(&rel))?;
            removed += 1;
        }
    }
    for (rel, from) in wanted {
        if place(from, &dest.join(rel))? { placed += 1; }
    }
    // folders left empty by removals
    fn prune(dir: &Path) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return false };
        let mut empty = true;
        for e in rd.filter_map(|e| e.ok()) {
            if !(e.file_type().is_ok_and(|t| t.is_dir()) && prune(&e.path())) { empty = false; }
        }
        empty && std::fs::remove_dir(dir).is_ok()
    }
    if removed > 0 { prune(&dest.join(top)); }
    Ok((placed, removed))
}

/// The collections as the edition has them: books outside the edition are taken off each list, and lists left empty are dropped.
fn trim_collections(lib: &Library, out: &Path, keep: &HashSet<u32>) -> Result<(Vec<Collection>, usize, usize)> {
    let (mut all, mut trimmed, mut dropped) = (Vec::new(), 0, 0);
    for file in cat::collections::collection_files(&lib.path("collections")) {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        if name == "mine.jsonl" { continue; }
        let mut lines = Vec::new();
        let text = std::fs::read_to_string(&file)?;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let mut c: Collection = serde_json::from_str(line).with_context(|| format!("collections/{name}"))?;
            if c.group == MINE_GROUP { continue; }
            let before = c.books.len();
            c.books.retain(|i| keep.contains(&i.id));
            let gone = before - c.books.len();
            if c.books.is_empty() { dropped += 1; continue; }
            if gone > 0 {
                trimmed += 1;
                c.description = format!("{} ({gone} of the {before} titles on the full list are not in this edition.)", c.description.trim_end());
            }
            lines.push(pyjson::to_string(&c, None, false));
            all.push(c);
        }
        if !lines.is_empty() { write(&out.join("collections").join(&name), lines.join("\n") + "\n")?; }
    }
    Ok((all, trimmed, dropped))
}

/// The publish-packs workflow for an edition: the library's own, restricted to the kinds the edition has.
fn workflow(source: &str, kinds: &[&str]) -> Result<String> {
    let all = "[collections, collections-designed, collections-original, covers]";
    let options = "options: [all, collections, collections-designed, collections-original, covers]";
    if source.matches(all).count() != 1 || source.matches(options).count() != 1 { bail!(".github/workflows/publish-packs.yml no longer has the lines an edition's workflow is made from; update librarian/src/edition.rs"); }
    let mut text = source.replace(all, &format!("[{}]", kinds.join(", "))).replace(options, &format!("options: [all, {}]", kinds.join(", ")));
    if !kinds.contains(&"covers") {
        // no covers branch to check out
        let step = "      - name: Check out the cover images\n";
        let (a, rest) = text.split_once(step).context("the cover checkout step is missing from the workflow")?;
        let b = rest.split_once("      - name: ").context("the workflow ends after the cover checkout step")?.1;
        text = format!("{a}      - name: {b}");
    }
    Ok(text)
}

fn front(ed: &Edition, collections: usize, kinds: &[&str]) -> cat::readme::Front {
    cat::readme::Front {
        title: ed.title.clone(),
        about: if ed.about.contains("generated mirror") { ed.about.trim().to_string() } else { format!("{} A generated mirror of a larger source library: no direct edits here.", ed.about.trim()) },
        repository: if ed.repository.is_empty() { "OWNER/NAME".into() } else { ed.repository.clone() },
        collections,
        rights: if ed.worldwide_only {
            "Every book is by authors and translators and illustrators dead by the end of 1955: public domain in the United States and under terms of life plus 70 years or less. Longer terms in a few countries: [details](docs/ABOUT.md#copyright).".into()
        } else {
            cat::readme::Front::of_library(Path::new("")).rights
        },
        copyright: if ed.worldwide_only {
            "Every file is in the public domain in the United States, which is the basis on which Project Gutenberg publishes it. This edition holds only books whose every catalogued creator (authors, and the translators and illustrators Project Gutenberg records) died in or before 1955, which puts the texts in the public domain wherever copyright lasts for the author's life plus 70 years or less. A few countries have longer terms, among them Mexico, Colombia and, for authors who died before 1988, Spain; and the test cannot know about contributors Project Gutenberg left uncatalogued. Treat it as a careful guide, not legal advice.".into()
        } else {
            cat::readme::Front::of_library(Path::new("")).copyright
        },
        curation: String::new(),
        gaps: String::new(),
        packs: kinds.iter().filter(|k| k.starts_with("collections")).map(|k| k.to_string()).collect(),
    }
}

fn build(lib: &Library, name: &str, to: Option<&Path>) -> Result<Built> {
    let ed = load(lib, name)?;
    let all = lib.books()?;
    let cols = Collections::load(lib)?;
    let chosen = select(&ed, &all, &cols)?;
    if chosen.is_empty() { bail!("the selection of edition {name} matches no books"); }
    let books: Vec<Book> = chosen.iter().map(|b| (*b).clone()).collect();
    let keep: HashSet<u32> = books.iter().map(|b| b.id).collect();
    let base = to.map(PathBuf::from).unwrap_or_else(|| lib.path(&format!("data/editions/{name}")));
    let (main, covers) = (base.join("main"), base.join("covers"));

    // only ever clear a folder that is empty or that an edition build made
    std::fs::create_dir_all(&main)?;
    let existing: Vec<String> = std::fs::read_dir(&main)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    // a repository as GitHub creates it counts as empty
    let fresh = |n: &String| [".git", "README.md", "LICENSE", ".gitignore"].contains(&n.as_str());
    if !existing.iter().any(|n| n == MARKER) && !existing.iter().all(fresh) {
        bail!("{} has files in it that an edition build did not put there; choose an empty folder", main.display());
    }
    for n in existing.iter().filter(|n| !KEEP.contains(&n.as_str())) {
        let p = main.join(n);
        if p.is_dir() { std::fs::remove_dir_all(&p)? } else { std::fs::remove_file(&p)? }
    }

    // the books
    let wanted: BTreeMap<String, PathBuf> = books.iter().map(|b| (b.path.clone(), lib.path(&b.path))).collect();
    let (placed, removed) = mirror(&main, "books", &wanted)?;

    // catalog, indexes, collections
    cat::catalog::write_catalog(&main, &books)?;
    cat::indexes::write_indexes(&main, &books)?;
    let (collections, trimmed, dropped) = trim_collections(lib, &main, &keep)?;
    cat::collections::write_collections(&main, &books, &collections)?;

    // covers: the index on main, the images on their own branch
    let store = lib.path("data/covers");
    let mut images: BTreeMap<String, PathBuf> = BTreeMap::new();
    let (mut records, mut missing) = (0, 0);
    for file in walk(&lib.path("covers")).into_iter().filter(|f| f.ends_with(".jsonl") && !f.contains('/')) {
        let mut lines = Vec::new();
        for line in std::fs::read_to_string(lib.path("covers").join(&file))?.lines().filter(|l| !l.trim().is_empty()) {
            let r: CoverRecord = serde_json::from_str(line).with_context(|| format!("covers/{file}"))?;
            if !keep.contains(&r.id) || !ed.covers.allows(&r) { continue; }
            let mut paths = vec![r.thumb_path()];
            if !r.embedded() { paths.push(r.image_path()); }
            if paths.iter().any(|p| !store.join(p).is_file()) { missing += 1; if !r.embedded() { continue; } }
            for p in paths { if store.join(&p).is_file() { images.insert(p.clone(), store.join(&p)); } }
            lines.push(line.to_string());
            records += 1;
        }
        if !lines.is_empty() { write(&main.join("covers").join(&file), lines.join("\n") + "\n")?; }
    }
    write(&main.join("covers/picks.json"), "{}\n")?;
    write(&main.join("covers/README.md"), format!("# Covers\n\n{}\n\n`covers/*.jsonl` lists the candidates for each book, with where each came from. The images are on the `covers` branch (`img/` full size, `thumbs/` previews); the tools fetch them as needed.\n\n\
        Choose a set with `--covers` when exporting, or pick one for a single book: `./library covers pick ID KEY`, or click in `./library serve`. Your choices are kept in `covers/picks.json`.\n\nEvery command: [docs/COMMANDS.md](../docs/COMMANDS.md).\n", ed.covers.words()))?;
    std::fs::create_dir_all(&covers)?;
    let existing: Vec<String> = std::fs::read_dir(&covers)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    if existing.iter().any(|n| ![".git", "img", "thumbs", "README.md"].contains(&n.as_str())) { bail!("{} has files in it that an edition build did not put there", covers.display()); }
    for top in ["img", "thumbs"] {
        let part: BTreeMap<String, PathBuf> = images.iter().filter(|(k, _)| k.starts_with(&format!("{top}/"))).map(|(k, v)| (k.clone(), v.clone())).collect();
        mirror(&covers, top, &part)?;
    }
    write(&covers.join("README.md"), format!("# Cover images\n\nThe cover images of {}: `img/` full size, `thumbs/` previews, laid out like `books/` on the main branch, where `covers/*.jsonl` says where each came from. Generated; do not edit here.\n", ed.title))?;

    // the tools and their documentation, as tracked here
    let listed = git(&lib.root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "Cargo.toml", "Cargo.lock", "library", ".gitignore", "crates", "docs", ".github/workflows/build-cli.yml"])?;
    let mut tools = 0;
    for rel in listed.split('\0').filter(|p| !p.is_empty()) {
        let from = lib.path(rel);
        if !from.is_file() { continue; }
        let to = main.join(rel);
        if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
        std::fs::copy(&from, &to).with_context(|| format!("copying {rel}"))?;
        tools += 1;
    }
    // files of this edition's own, laid over the copies: editions/NAME/ mirrors the repository's root
    let own = lib.path(&format!("editions/{name}"));
    for rel in walk(&own) {
        let to = main.join(&rel);
        if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
        std::fs::copy(own.join(&rel), &to).with_context(|| format!("copying editions/{name}/{rel}"))?;
    }
    if tools == 0 { bail!("found none of the tools to copy; is {} a git checkout of the library?", lib.root.display()); }
    let kinds = ed.covers.kinds();
    write(&main.join(".github/workflows/publish-packs.yml"), workflow(&std::fs::read_to_string(lib.path(".github/workflows/publish-packs.yml"))?, &kinds)?)?;
    let repo = if ed.repository.is_empty() { "OWNER/NAME" } else { &ed.repository };
    write(&main.join("packs.json"), pyjson::dumps(&json!({"kinds": kinds, "repository": repo}), Some(1), true) + "\n")?;
    cat::readme::write_front(&main, &books, &front(&ed, collections.len(), &kinds))?;
    write(&main.join(MARKER), pyjson::dumps(&json!({
        "edition": name, "title": ed.title, "books": books.len(),
        "note": "This repository is generated from a source library and is never edited directly; changes made here are overwritten by the next publication.",
        "public_domain_life_plus_70_only": ed.worldwide_only, "covers": ed.covers.name(),
    }), Some(1), false) + "\n")?;

    // what was built must be what was asked for
    let made = Library::at(&main);
    let check = made.books()?;
    if let Some(b) = check.iter().find(|b| b.copyrighted) { bail!("book {} ({}) is in copyright and must not be in an edition", b.id, b.title); }
    if ed.worldwide_only {
        if let Some(b) = check.iter().find(|b| !b.worldwide()) { bail!("book {} ({}) is not marked public domain under life plus 70 but is in the edition", b.id, b.title); }
    }
    let on_disk: BTreeSet<String> = walk(&main.join("books")).into_iter().map(|p| format!("books/{p}")).collect();
    let in_catalog: BTreeSet<String> = check.iter().map(|b| b.path.clone()).collect();
    if on_disk != in_catalog { bail!("books/ and catalog.json disagree in the built edition ({} files, {} records)", on_disk.len(), in_catalog.len()); }
    for b in &check {
        if std::fs::metadata(main.join(&b.path))?.len() != b.bytes { bail!("{} is not the size the catalog records", b.path); }
    }
    let bytes: u64 = books.iter().map(|b| b.bytes).sum();
    println!("{name}: {} of {} books ({}), {} collections ({trimmed} shortened, {dropped} left out), {records} covers ({} images, {})", books.len(), all.len(), mb(bytes), collections.len(),
             images.len(), mb(images.values().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum()));
    if missing > 0 { println!("  {missing} cover records were left out or lack a preview because their images are not in data/covers"); }
    println!("  books: {placed} added or changed, {removed} removed; built in {}", base.display());
    Ok(Built { main, covers, books: books.len(), bytes })
}

/// Run git, showing its progress.
fn run(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    std::process::Command::new("git").arg("-C").arg(dir).args(args).stdin(std::process::Stdio::null()).output().context("could not run git")
}

fn push(dir: &Path, branch: &str) -> Result<()> {
    let mut wait = 2;
    for attempt in 1..=14 {
        let out = run(dir, &["push", "-u", "origin", branch])?;
        if out.status.success() { return Ok(()); }
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        let busy = err.contains("429") || err.contains("503");
        if attempt == 14 || (!busy && attempt >= 5) { bail!("git push failed:\n{}", err.trim()); }
        let pause = if busy { 60 } else { wait };
        println!("  push did not go through ({}); trying again in {pause}s", err.lines().last().unwrap_or("").trim());
        std::thread::sleep(std::time::Duration::from_secs(pause));
        wait *= 2;
    }
    Ok(())
}

/// Commit whatever differs in `dir` from its branch on the remote, in batches, pushing each.
fn publish_tree(dir: &Path, remote: &str, branch: &str, what: &str, note: Option<&str>, batch: u64, no_push: bool) -> Result<usize> {
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q", "-b", branch])?;
        git(dir, &["remote", "add", "origin", remote])?;
        // an edition published before, from here or elsewhere: continue its history rather than start another
        if ok(dir, &["fetch", "-q", "--filter=blob:none", "origin", branch]) {
            git(dir, &["update-ref", &format!("refs/remotes/origin/{branch}"), "FETCH_HEAD"])?;
            git(dir, &["reset", "-q", "FETCH_HEAD"])?;
        }
    } else if git(dir, &["remote", "get-url", "origin"])?.trim() != remote {
        git(dir, &["remote", "set-url", "origin", remote])?;
    }
    let has_commits = ok(dir, &["rev-parse", "-q", "--verify", "HEAD"]);
    let listing = git(dir, &["status", "--porcelain", "-z", "--untracked-files=all"])?;
    let mut changed: Vec<(String, u64)> = listing.split('\0').filter(|e| e.len() > 3).map(|e| {
        let path = e[3..].to_string();
        let size = std::fs::metadata(dir.join(&path)).map(|m| m.len()).unwrap_or(0);
        (path, size)
    }).collect();
    // small files first, so that the edition is usable (if incomplete) from its first push
    let bulky = |p: &str| p.starts_with("books/") || p.starts_with("img/") || p.starts_with("thumbs/");
    changed.sort_by(|a, b| bulky(&a.0).cmp(&bulky(&b.0)).then_with(|| a.0.cmp(&b.0)));
    let mut batches: Vec<Vec<&str>> = Vec::new();
    let (mut size, mut was_bulky) = (0u64, false);
    for (path, bytes) in &changed {
        let b = bulky(path);
        if batches.is_empty() || (b && !was_bulky) || (b && size + bytes > batch * 1_000_000) { batches.push(Vec::new()); size = 0; }
        batches.last_mut().unwrap().push(path);
        size += bytes;
        was_bulky = b;
    }
    let ahead = || -> bool {
        if !ok(dir, &["rev-parse", "-q", "--verify", "HEAD"]) { return false; }
        match git(dir, &["rev-list", "--count", &format!("refs/remotes/origin/{branch}..HEAD")]) { Ok(n) => n.trim() != "0", Err(_) => true }
    };
    if has_commits && !no_push && ahead() {
        println!("  {branch}: sending commits left from an earlier run");
        push(dir, branch)?;
    }
    let total = batches.len();
    for (i, paths) in batches.iter().enumerate() {
        git_in(dir, &["--literal-pathspecs", "add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&paths.join("\0")))?;
        let mut message = if total == 1 { format!("{what}: {} files", paths.len()) } else { format!("{what}: {} files (part {} of {total})", paths.len(), i + 1) };
        if let Some(n) = note { message = format!("{message}\n\n{n}"); }
        git(dir, &["commit", "-q", "-m", &message])?;
        if !no_push {
            push(dir, branch)?;
            println!("  {branch}: pushed part {} of {total} ({} files)", i + 1, paths.len());
        }
    }
    Ok(changed.len())
}

pub fn run_cmd(cmd: Cmd, lib: &Library) -> Result<()> {
    match cmd {
        Cmd::List => {
            let (all, cols) = (lib.books()?, Collections::load(lib)?);
            let found = names(lib);
            if found.is_empty() { println!("No editions yet. An edition is a file editions/NAME.json; `librarian edition --help` shows what goes in it."); }
            for n in found {
                let ed = load(lib, &n)?;
                let bs = select(&ed, &all, &cols)?;
                println!("{n}  {}  {} books, {}  ->  {}", ed.title, bs.len(), mb(bs.iter().map(|b| b.bytes).sum()), if ed.repository.is_empty() { "(no repository named yet)" } else { &ed.repository });
            }
            Ok(())
        }
        Cmd::Build { name, to } => build(lib, &name, to.as_deref()).map(|_| ()),
        Cmd::Publish { name, to, no_push, batch_mb, note, remote } => {
            let ed = load(lib, &name)?;
            let remote = match remote {
                Some(r) => r,
                None if ed.repository.is_empty() => bail!("editions/{name}.json does not name a repository yet: create an empty one on GitHub and put its owner/name in the file"),
                None => format!("https://github.com/{}.git", ed.repository),
            };
            let built = build(lib, &name, to.as_deref())?;
            let n = publish_tree(&built.main, &remote, "main", &ed.title, note.as_deref(), batch_mb, no_push)?;
            let c = publish_tree(&built.covers, &remote, "covers", &format!("{}, cover images", ed.title), note.as_deref(), batch_mb, no_push)?;
            if n + c == 0 { println!("{name}: already up to date ({} books, {})", built.books, mb(built.bytes)); } else {
                println!("{name}: {n} files changed on main, {c} on covers{}", if no_push { "; committed, not pushed" } else { "; pushed" });
            }
            Ok(())
        }
    }
}
