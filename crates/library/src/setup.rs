//! First-time setup: make a small clone (indexes and collections, no books) and remember where it is.
use crate::say;
use anyhow::{bail, Context, Result};
use library_core::model::{remember, Library};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn run(repo: &str, dir: Option<&Path>, full: bool) -> Result<()> {
    let url = if repo.contains("://") || repo.starts_with("git@") || Path::new(repo).exists() { repo.to_string() } else { format!("https://github.com/{repo}") };
    let name = url.trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or("gutenberg-library").to_string();
    let dir: PathBuf = crate::export::expand(dir.unwrap_or(Path::new(&name)));
    if Library::is_root(&dir) {
        remember(&dir)?;
        say!("{} is already a copy of the library; it is now the one `library` uses from anywhere.", dir.display());
        return Ok(());
    }
    if dir.exists() && dir.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) { bail!("{} exists and is not empty.", dir.display()); }
    say!("Cloning {url} into {} ({})...", dir.display(), if full { "everything: several gigabytes" } else { "indexes only: a few megabytes" });
    let mut c = Command::new("git");
    c.arg("clone");
    if !full { c.args(["--filter=blob:none", "--sparse"]); }
    let ok = c.arg(&url).arg(&dir).status().context("could not run git; is it installed?")?.success();
    if !ok { bail!("git clone failed. For a private repository, sign in first (for example with `gh auth login`)."); }
    let lib = Library::at(&dir);
    lib.ensure_ready()?;
    remember(&dir)?;
    say!("Ready. `library list` shows the collections; `library serve` opens the library in your browser.");
    Ok(())
}
