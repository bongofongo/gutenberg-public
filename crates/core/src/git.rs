//! The repository as transport. Everything goes through the `git` program, so whatever access the
//! person's git already has (credentials, proxies) is what these tools have.
use crate::model::{Book, Library};
use crate::{bail, Context, Result};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn cmd(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(root);
    c
}

/// Run git and return what it printed; an error carries git's own message.
pub fn git(root: &Path, args: &[&str]) -> Result<String> { git_in(root, args, None) }

pub fn git_in(root: &Path, args: &[&str], input: Option<&str>) -> Result<String> {
    let mut c = cmd(root);
    c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = c.spawn().context("could not run git; is it installed?")?;
    if let Some(text) = input {
        let mut stdin = child.stdin.take().unwrap();
        let text = text.to_string();
        std::thread::spawn(move || { let _ = stdin.write_all(text.as_bytes()); });
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("git {} failed:\n{}", args.iter().take(2).cloned().collect::<Vec<_>>().join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// True when the command succeeds; output is discarded.
pub fn ok(root: &Path, args: &[&str]) -> bool {
    cmd(root).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

impl Library {
    pub fn is_git(&self) -> bool { ok(&self.root, &["rev-parse", "--git-dir"]) }
    pub fn is_sparse(&self) -> bool {
        self.is_git() && git(&self.root, &["config", "--get", "core.sparseCheckout"]).map(|s| s.trim() == "true").unwrap_or(false)
    }
    pub fn git_dir(&self) -> Result<PathBuf> { Ok(PathBuf::from(git(&self.root, &["rev-parse", "--absolute-git-dir"])?.trim())) }
    pub fn is_partial(&self) -> bool {
        git(&self.root, &["config", "--get", "remote.origin.promisor"]).map(|s| s.trim() == "true").unwrap_or(false)
    }

    /// Check out every non-book file plus exactly these books.
    pub fn apply_sparse(&self, paths: &[&str]) -> Result<()> {
        let mut sorted: Vec<&str> = paths.to_vec();
        sorted.sort();
        let mut patterns = String::from("/*\n!/books/\n");
        for p in sorted { patterns.push_str(&escape(p)); patterns.push('\n'); }
        git_in(&self.root, &["sparse-checkout", "set", "--no-cone", "--stdin"], Some(&patterns)).map(|_| ())
    }

    /// A fresh `clone --sparse` has only the top-level files; bring in indexes and collections (no books).
    pub fn ensure_ready(&self) -> Result<()> {
        if self.is_sparse() && !self.path("collections").is_dir() {
            eprintln!("Setting up: fetching the indexes and collections (no books yet)...");
            self.apply_sparse(&[])?;
        }
        Ok(())
    }

    /// path -> object id for everything under `prefix` at `rev`.
    pub fn tree(&self, rev: &str, prefix: Option<&str>) -> Result<HashMap<String, String>> {
        let mut args = vec!["ls-tree", "-r", "-z", rev];
        if let Some(p) = prefix { args.push("--"); args.push(p); }
        let out = git(&self.root, &args)?;
        let mut m = HashMap::new();
        for line in out.split('\0').filter(|l| !l.is_empty()) {
            if let Some((meta, path)) = line.split_once('\t') {
                if let Some(oid) = meta.split_whitespace().nth(2) { m.insert(path.to_string(), oid.to_string()); }
            }
        }
        Ok(m)
    }

    /// In a partial clone, fetch these objects in one request. Does nothing in a full clone.
    pub fn fetch_objects(&self, oids: &[&str]) {
        if oids.is_empty() || !self.is_partial() { return; }
        let input = oids.join("\n") + "\n";
        let _ = git_in(&self.root, &["-c", "fetch.negotiationAlgorithm=noop", "fetch", "origin", "--no-tags", "--no-write-fetch-head",
                                     "--recurse-submodules=no", "--filter=blob:none", "--stdin"], Some(&input));
    }

    pub fn blob(&self, oid: &str) -> Option<Vec<u8>> {
        let out = cmd(&self.root).args(["cat-file", "blob", oid]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        out.status.success().then_some(out.stdout)
    }
}

/// Escape a literal path for a sparse-checkout (gitignore-style) pattern.
pub fn escape(path: &str) -> String {
    let mut s = String::with_capacity(path.len() + 1);
    s.push('/');
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']') { s.push('\\'); }
        s.push(c);
    }
    s
}

/// Gets the bytes of books whether or not they are checked out: the file in `books/` if it is there,
/// otherwise the object from git (fetched on demand in a partial clone).
pub struct BookSource<'a> {
    lib: &'a Library,
    oids: HashMap<String, String>,
}
impl<'a> BookSource<'a> {
    pub fn new(lib: &'a Library) -> Self { BookSource { lib, oids: HashMap::new() } }

    /// How many of these are not in the working tree.
    pub fn missing(&self, books: &[&Book]) -> usize { books.iter().filter(|b| !self.lib.path(&b.path).exists()).count() }

    /// Make the ones that are not checked out available, in one request. Returns how many that was.
    pub fn prepare(&mut self, books: &[&Book]) -> Result<usize> {
        let missing: Vec<&str> = books.iter().filter(|b| !self.lib.path(&b.path).exists() && !self.oids.contains_key(&b.path)).map(|b| b.path.as_str()).collect();
        if missing.is_empty() { return Ok(0); }
        if !self.lib.is_git() { bail!("{} of those books are not present and this is not a git clone.", missing.len()); }
        if self.oids.is_empty() { self.oids = self.lib.tree("HEAD", Some("books"))?; }
        let want: Vec<&str> = missing.iter().filter_map(|p| self.oids.get(*p).map(|s| s.as_str())).collect();
        self.lib.fetch_objects(&want);
        Ok(missing.len())
    }

    pub fn bytes(&self, b: &Book) -> Option<Vec<u8>> {
        let f = self.lib.path(&b.path);
        if f.exists() { return std::fs::read(f).ok(); }
        self.oids.get(&b.path).and_then(|oid| self.lib.blob(oid))
    }
}
