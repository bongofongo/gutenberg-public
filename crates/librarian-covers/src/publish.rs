//! Publishing the images to the `covers` branch: an orphan branch of the repository that holds
//! `img/` and `thumbs/` in folders mirroring `books/`, so that cloning the library does not carry them.
//!
//! The working folder is mirrored into a separate checkout of that branch: new and changed files
//! are copied, files no longer in the working folder are removed. Changes are committed a few
//! author initials at a time and each commit is pushed on its own, so that no push is very large
//! and an interrupted run can simply be started again.
use crate::store::{self, Workspace};
use anyhow::{bail, Context, Result};
use library_core::git::{git, ok};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const BRANCH: &str = "covers";
/// The two folders that are mirrored.
const KINDS: [&str; 2] = ["img", "thumbs"];

/// The README the branch is created with.
const README: &str = "# Cover images

Candidate covers for the books on the `main` branch, kept on their own branch so that
cloning the library does not have to carry them.

- `thumbs/` small previews of every candidate, used by `./library covers browse`
- `img/` the full-size images, used by `./library export --covers`

Folders mirror `books/` on main: the covers of `books/D/Dickens, Charles/Great Expectations.epub`
are in `img/D/Dickens, Charles/Great Expectations/`. Where each image came from and its licence
is recorded in `covers/*.jsonl` on main. Covers that are already inside an EPUB have a preview
here but no full-size copy.
";

#[derive(Debug, Clone)]
pub struct Options {
    /// The commit message. Batches add the initials they cover to its first line.
    pub message: String,
    /// The checkout of the covers branch; created when missing.
    pub checkout: PathBuf,
    /// URL or path of the repository to push to. Defaults to the checkout's `origin`, or the library's.
    pub remote: Option<String>,
    pub push: bool,
    /// Initials are committed together until their new files add up to about this much.
    pub batch_bytes: u64,
    /// How many times a push is tried.
    pub tries: u32,
    /// The wait after a failed push; it grows with each attempt.
    pub retry_wait: Duration,
    /// Only say what would be copied and removed.
    pub dry_run: bool,
    /// Go ahead even when a large share of the published files would be removed.
    pub force: bool,
}

/// What has to happen under one initial (`img/D/...`, `thumbs/D/...`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Changes {
    /// Paths relative to the checkout, new or different there.
    pub copy: Vec<String>,
    /// Bytes of the files to copy.
    pub bytes: u64,
    /// Paths in the checkout that are no longer in the working folder.
    pub remove: Vec<String>,
}

/// Images already inside the EPUBs are not published; only their previews are.
pub fn published(path: &str) -> bool {
    !(path.starts_with("img/") && path.rsplit('/').next().is_some_and(|name| name.starts_with("gutenberg.")))
}

/// The folder directly under `img/` or `thumbs/` a path belongs to: the author's initial.
pub fn initial(path: &str) -> &str { path.split('/').nth(1).unwrap_or("") }

fn mirrored(root: &Path) -> Result<Vec<String>> {
    let mut all = Vec::new();
    for kind in KINDS { all.extend(store::files_under(&root.join(kind))?.into_iter().map(|f| format!("{kind}/{f}"))); }
    Ok(all)
}

fn differs(a: &Path, b: &Path) -> Result<bool> {
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return Ok(true) };
    if ma.len() != mb.len() { return Ok(true); }
    Ok(std::fs::read(a).with_context(|| format!("reading {}", a.display()))? != std::fs::read(b).with_context(|| format!("reading {}", b.display()))?)
}

/// Compare the working folder with the checkout: what to copy and what to remove, by initial.
pub fn plan(work: &Path, checkout: &Path) -> Result<BTreeMap<String, Changes>> {
    let source: BTreeSet<String> = mirrored(work)?.into_iter().filter(|p| published(p)).collect();
    let mut changes: BTreeMap<String, Changes> = BTreeMap::new();
    for path in &source {
        if differs(&work.join(path), &checkout.join(path))? {
            let entry = changes.entry(initial(path).to_string()).or_default();
            entry.bytes += std::fs::metadata(work.join(path))?.len();
            entry.copy.push(path.clone());
        }
    }
    for path in mirrored(checkout)? {
        if !source.contains(&path) { changes.entry(initial(&path).to_string()).or_default().remove.push(path); }
    }
    Ok(changes)
}

/// Group consecutive initials so that each group's new files stay around `limit` bytes.
pub fn batches(changes: &BTreeMap<String, Changes>, limit: u64) -> Vec<Vec<&str>> {
    let mut out: Vec<Vec<&str>> = Vec::new();
    let mut size = 0;
    for (initial, change) in changes {
        if out.is_empty() || (size > 0 && size + change.bytes > limit) {
            out.push(Vec::new());
            size = 0;
        }
        out.last_mut().expect("a batch was just started").push(initial);
        size += change.bytes;
    }
    out
}

/// The commit message of a batch: the initials it covers are added to the first line.
pub fn batch_message(message: &str, initials: &[&str], only_batch: bool) -> String {
    if only_batch { return message.to_string(); }
    let label = match initials {
        [] => return message.to_string(),
        [one] => one.to_string(),
        [first, .., last] => format!("{first}-{last}"),
    };
    match message.split_once('\n') {
        Some((subject, body)) => format!("{subject} ({label})\n{body}"),
        None => format!("{message} ({label})"),
    }
}

/// Make sure `checkout` is a checkout of the covers branch with an `origin` to push to.
/// A missing checkout is started from the remote's covers branch, or as a new orphan branch with its README.
fn prepare_checkout(lib: &library_core::Library, options: &Options) -> Result<()> {
    let dir = &options.checkout;
    if dir.join(".git").exists() {
        let branch = git(dir, &["symbolic-ref", "--short", "HEAD"])?;
        if branch.trim() != BRANCH { bail!("{} is on branch {}, not {BRANCH}", dir.display(), branch.trim()); }
        if let Some(remote) = &options.remote {
            let verb = if ok(dir, &["remote", "get-url", "origin"]) { "set-url" } else { "add" };
            git(dir, &["remote", verb, "origin", remote])?;
        }
        return Ok(());
    }
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() { bail!("{} exists but is not a git checkout", dir.display()); }
    let remote = match &options.remote {
        Some(remote) => remote.clone(),
        None => git(&lib.root, &["remote", "get-url", "origin"]).map(|s| s.trim().to_string()).context("the library has no origin to publish to; pass --remote")?,
    };
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    git(dir, &["init", "-q", "-b", BRANCH, "."])?;
    git(dir, &["remote", "add", "origin", &remote])?;
    // commits are made in the name the library's own commits are made in
    for setting in ["user.name", "user.email"] {
        if let Ok(value) = git(&lib.root, &["config", setting]) { git(dir, &["config", setting, value.trim()])?; }
    }
    let on_remote = git(dir, &["ls-remote", "--heads", "origin", BRANCH]).context("could not ask the remote whether it has a covers branch")?;
    if on_remote.trim().is_empty() {
        println!("starting a new {BRANCH} branch in {}", dir.display());
        std::fs::write(dir.join("README.md"), README)?;
    } else {
        println!("fetching the {BRANCH} branch into {}", dir.display());
        git(dir, &["fetch", "-q", "origin", &format!("+refs/heads/{BRANCH}:refs/remotes/origin/{BRANCH}")])?;
        git(dir, &["reset", "-q", "--hard", &format!("origin/{BRANCH}")])?;
        git(dir, &["branch", "-q", &format!("--set-upstream-to=origin/{BRANCH}")])?;
    }
    Ok(())
}

/// Remove a file and any folders that emptied, up to (not including) `root`.
fn remove(root: &Path, rel: &str) -> Result<()> {
    let path = root.join(rel);
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    let mut dir = path.parent();
    while let Some(d) = dir.filter(|d| *d != root && d.starts_with(root)) {
        if std::fs::remove_dir(d).is_err() { break; }
        dir = d.parent();
    }
    Ok(())
}

/// Run a git command that talks to the remote, trying a few times with a growing wait.
fn with_retries(dir: &Path, args: &[&str], what: &str, options: &Options) -> Result<String> {
    let tries = options.tries.max(1);
    let mut attempt = 1;
    loop {
        match git(dir, args) {
            Ok(out) => return Ok(out),
            Err(e) if attempt < tries => {
                let wait = options.retry_wait * attempt;
                eprintln!("{what} failed (attempt {attempt} of {tries}), trying again in {}s: {e:#}", wait.as_secs());
                std::thread::sleep(wait);
                attempt += 1;
            }
            Err(e) => return Err(e).with_context(|| format!("{what} failed after {attempt} attempts")),
        }
    }
}

/// The commits on the local branch that the remote does not have, oldest first.
fn unpushed(dir: &Path, options: &Options) -> Result<Vec<String>> {
    if !ok(dir, &["rev-parse", "-q", "--verify", "HEAD"]) { return Ok(Vec::new()); }
    let listed = with_retries(dir, &["ls-remote", "origin", &format!("refs/heads/{BRANCH}")], "asking the remote for its covers branch", options)?;
    let range = match listed.split_whitespace().next() {
        None => "HEAD".to_string(),
        Some(theirs) => {
            if !ok(dir, &["merge-base", "--is-ancestor", theirs, "HEAD"]) {
                bail!("the remote {BRANCH} branch has commits that {} does not build on; bring the checkout up to date first", dir.display());
            }
            format!("{theirs}..HEAD")
        }
    };
    Ok(git(dir, &["rev-list", "--reverse", &range])?.split_whitespace().map(str::to_string).collect())
}

/// Push the commits the remote lacks one at a time, so that no push is very large.
fn push(dir: &Path, options: &Options) -> Result<()> {
    let commits = unpushed(dir, options)?;
    if commits.is_empty() { println!("nothing to push"); }
    for (n, commit) in commits.iter().enumerate() {
        let subject = git(dir, &["log", "-1", "--format=%s", commit])?.trim().to_string();
        let target = format!("{commit}:refs/heads/{BRANCH}");
        // the last push also records the remote branch as the one this checkout follows
        let args: Vec<&str> = if n + 1 == commits.len() { vec!["push", "-q", "-u", "origin", BRANCH] } else { vec!["push", "-q", "origin", &target] };
        with_retries(dir, &args, &format!("pushing \"{subject}\""), options)
            .with_context(|| format!("{n} of {} commits were pushed; run again to continue", commits.len()))?;
        println!("pushed \"{subject}\" ({} of {})", n + 1, commits.len());
    }
    Ok(())
}

/// Mirror the working folder's images into the covers branch, commit in batches, and push.
pub fn run(ws: &Workspace, options: &Options) -> Result<()> {
    let source = mirrored(&ws.work)?;
    for kind in KINDS {
        if !source.iter().any(|p| p.starts_with(&format!("{kind}/"))) {
            bail!("{} has no files; refusing to publish an empty {kind}/ folder", ws.work.join(kind).display());
        }
    }
    if !options.dry_run { prepare_checkout(ws.lib, options)?; }
    let dir = &options.checkout;
    let changes = plan(&ws.work, dir)?;
    let (copies, removals): (usize, usize) = changes.values().fold((0, 0), |(c, r), ch| (c + ch.copy.len(), r + ch.remove.len()));
    let there = mirrored(dir)?.len();
    if removals * 4 > there && !options.force && !options.dry_run {
        bail!("{removals} of the {there} published files would be removed, which looks like a mistake; nothing was changed. Look with --dry-run, and pass --force if this is intended.");
    }
    let groups = batches(&changes, options.batch_bytes);
    for initials in &groups {
        let message = batch_message(&options.message, initials, groups.len() == 1);
        let subject = message.lines().next().unwrap_or_default();
        let (mut copied, mut removed, mut bytes) = (0, 0, 0);
        for change in initials.iter().map(|i| &changes[*i]) {
            copied += change.copy.len();
            removed += change.remove.len();
            bytes += change.bytes;
            if options.dry_run { continue; }
            for path in &change.copy {
                let to = dir.join(path);
                if let Some(parent) = to.parent() { std::fs::create_dir_all(parent)?; }
                std::fs::copy(ws.work.join(path), &to).with_context(|| format!("copying {path}"))?;
            }
            for path in &change.remove { remove(dir, path)?; }
        }
        let summary = format!("{copied} copied ({}), {removed} removed", library_core::mb(bytes));
        if options.dry_run { println!("would commit \"{subject}\": {summary}"); continue; }
        git(dir, &["add", "-A"])?;
        if ok(dir, &["diff", "--cached", "--quiet"]) { println!("\"{subject}\": nothing new"); continue; }
        git(dir, &["commit", "-q", "-m", &message])?;
        println!("committed \"{subject}\": {summary}");
    }
    if options.dry_run {
        println!("would copy {copies} files and remove {removals}, in {} commits", groups.len());
        return Ok(());
    }
    if groups.is_empty() {
        // nothing differs, but a new branch still needs its first commit
        git(dir, &["add", "-A"])?;
        if !ok(dir, &["diff", "--cached", "--quiet"]) { git(dir, &["commit", "-q", "-m", &options.message])?; }
    }
    if options.push { push(dir, options) } else { println!("not pushed (--no-push)"); Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::scratch;
    use crate::store::write_file;

    #[test]
    fn embedded_covers_are_not_published() {
        assert!(!published("img/D/Dickens, Charles/Great Expectations/gutenberg.jpg"));
        assert!(!published("img/D/Dickens, Charles/Great Expectations/gutenberg.png"));
        assert!(published("thumbs/D/Dickens, Charles/Great Expectations/gutenberg.jpg"));
        assert!(published("img/D/Dickens, Charles/Great Expectations/standard-ebooks.jpg"));
        assert!(published("img/G/Gutenberg, Johann/Bible/archive-1-cover.jpg"));
        assert_eq!(initial("img/D/Dickens, Charles/Great Expectations/standard-ebooks.jpg"), "D");
        assert_eq!(initial("thumbs/W/x.jpg"), "W");
    }

    #[test]
    fn messages_name_their_batch() {
        assert_eq!(batch_message("Add covers", &["A", "B", "C"], false), "Add covers (A-C)");
        assert_eq!(batch_message("Add covers", &["S"], false), "Add covers (S)");
        assert_eq!(batch_message("Add covers\n\nMore.\nTrailer: x", &["T", "Z"], false), "Add covers (T-Z)\n\nMore.\nTrailer: x");
        assert_eq!(batch_message("Add covers\n\nMore.", &["A", "Z"], true), "Add covers\n\nMore.");
    }

    #[test]
    fn initials_are_batched_by_size() {
        let mut changes = BTreeMap::new();
        for (initial, bytes) in [("A", 40), ("B", 40), ("C", 40), ("D", 200), ("E", 0), ("F", 10), ("G", 95)] {
            changes.insert(initial.to_string(), Changes { bytes, ..Default::default() });
        }
        assert_eq!(batches(&changes, 100), vec![vec!["A", "B"], vec!["C"], vec!["D"], vec!["E", "F"], vec!["G"]]);
        assert_eq!(batches(&changes, 10_000), vec![vec!["A", "B", "C", "D", "E", "F", "G"]]);
        assert!(batches(&BTreeMap::new(), 100).is_empty());
    }

    #[test]
    fn the_plan_copies_what_differs_and_removes_what_is_gone() {
        let (work, checkout) = (scratch("publish-work"), scratch("publish-checkout"));
        for (path, data) in [("img/A/a/x/standard-ebooks.jpg", "one"), ("img/A/a/x/gutenberg.jpg", "embedded"), ("thumbs/A/a/x/gutenberg.jpg", "t"),
                             ("img/B/b/y/archive-1-cover.jpg", "same"), ("thumbs/B/b/y/archive-1-cover.jpg", "new!")] {
            write_file(&work.join(path), data.as_bytes()).unwrap();
        }
        for (path, data) in [("img/B/b/y/archive-1-cover.jpg", "same"), ("thumbs/B/b/y/archive-1-cover.jpg", "old!"), ("img/C/c/z/archive-2-title.jpg", "gone"),
                             ("img/A/a/x/gutenberg.jpg", "should not be here"), ("README.md", "stays")] {
            write_file(&checkout.join(path), data.as_bytes()).unwrap();
        }
        let plan = plan(&work, &checkout).unwrap();
        assert_eq!(plan["A"], Changes { copy: vec!["img/A/a/x/standard-ebooks.jpg".into(), "thumbs/A/a/x/gutenberg.jpg".into()], bytes: 4, remove: vec!["img/A/a/x/gutenberg.jpg".into()] });
        // same size, different content
        assert_eq!(plan["B"], Changes { copy: vec!["thumbs/B/b/y/archive-1-cover.jpg".into()], bytes: 4, remove: vec![] });
        assert_eq!(plan["C"], Changes { copy: vec![], bytes: 0, remove: vec!["img/C/c/z/archive-2-title.jpg".into()] });
        assert_eq!(plan.len(), 3);

        remove(&checkout, "img/C/c/z/archive-2-title.jpg").unwrap();
        assert!(!checkout.join("img/C").exists() && checkout.join("img").exists());
    }
}
