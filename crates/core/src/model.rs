//! The catalog: one [`Book`] per EPUB, and [`Library`], a checkout of the repository on disk.
use crate::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One line of `catalog.json`. Field order is the order in the file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Book {
    /// Project Gutenberg ebook number.
    pub id: u32,
    pub title: String,
    pub author: String,
    pub author_sort: String,
    /// "1812–1870"; null when Project Gutenberg records no dates.
    pub author_dates: Option<String>,
    pub year: i32,
    pub form: String,
    pub tradition: String,
    pub period: String,
    /// 1 core canon, 2 important, 3 completeness.
    pub tier: u8,
    pub volume: Option<u32>,
    pub note: String,
    pub language: String,
    /// `books/<Initial>/<Surname, Forename>/<Title>.epub`
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub illustrated_build: bool,
    pub epub_version: u8,
    pub source_url: String,
    pub gutenberg_page: String,
    pub gutenberg_title: String,
    /// True when every catalogued creator, translators and illustrators included, died in or before 1955; null when some dates are unknown.
    pub public_domain_life_plus_70: Option<bool>,
    pub fetched: Option<String>,
    /// For a translation, the language the work was written in (`grc`, `la`, `fr`, `ru` ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translator: Option<String>,
    /// In copyright even in the USA: Project Gutenberg distributes the file with the owner's
    /// permission. Kept in the private library; never in a public edition.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copyrighted: bool,
}

impl Book {
    /// "Great Expectations" or "The Works, vol. 3".
    pub fn full_title(&self) -> String {
        match self.volume { Some(v) => format!("{}, vol. {}", self.title, v), None => self.title.clone() }
    }
    /// The year of first publication as a reader writes it: `1861`, or `750 BC`.
    pub fn when(&self) -> String { if self.year < 0 { format!("{} BC", -self.year) } else { self.year.to_string() } }
    /// The author's folder name, e.g. "Dickens, Charles".
    pub fn author_folder(&self) -> &str { self.path.split('/').nth(2).unwrap_or("") }
    pub fn file_name(&self) -> &str { self.path.rsplit('/').next().unwrap_or("") }
    /// Public domain where copyright lasts 70 years from the death of the author (known, not assumed).
    pub fn worldwide(&self) -> bool { self.public_domain_life_plus_70 == Some(true) }
    /// `D/Dickens, Charles/Great Expectations`: where this book's covers sit under `img/` and `thumbs/`.
    pub fn stem(&self) -> &str {
        self.path.strip_prefix("books/").unwrap_or(&self.path).strip_suffix(".epub").unwrap_or(&self.path)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(rename = "_comment")]
    pub comment: String,
    pub count: usize,
    pub books: Vec<Book>,
}

/// A checkout of the library (full, sparse, or just the indexes).
#[derive(Debug, Clone)]
pub struct Library {
    pub root: PathBuf,
}

impl Library {
    pub fn at(root: impl Into<PathBuf>) -> Self { Library { root: root.into() } }

    pub fn is_root(dir: &Path) -> bool { dir.join("catalog.json").is_file() && dir.join("packs.json").is_file() }

    /// Find the library: an explicit path, `$GUTENBERG_LIBRARY`, the current directory or one above it,
    /// the folder the program sits in or one above it, then the path remembered by `library setup`.
    pub fn locate(explicit: Option<&Path>) -> Result<Self> {
        if let Some(p) = explicit {
            if Self::is_root(p) { return Ok(Self::at(p.canonicalize()?)); }
            bail!("{} is not a copy of the library (no catalog.json there)", p.display());
        }
        if let Some(p) = std::env::var_os("GUTENBERG_LIBRARY").map(PathBuf::from) {
            if Self::is_root(&p) { return Ok(Self::at(p)); }
            bail!("GUTENBERG_LIBRARY is set to {}, which is not a copy of the library", p.display());
        }
        let mut starts = Vec::new();
        if let Ok(d) = std::env::current_dir() { starts.push(d); }
        if let Ok(e) = std::env::current_exe().and_then(|e| e.canonicalize()) { starts.push(e); }
        for s in starts {
            for d in s.ancestors() {
                if Self::is_root(d) { return Ok(Self::at(d)); }
            }
        }
        if let Some(p) = remembered() {
            if Self::is_root(&p) { return Ok(Self::at(p)); }
        }
        bail!("Could not find the library. Run this inside a clone of it, pass --repo PATH, set GUTENBERG_LIBRARY, or run `library setup`.")
    }

    pub fn path(&self, rel: &str) -> PathBuf { self.root.join(rel) }

    pub fn catalog(&self) -> Result<Catalog> {
        let p = self.path("catalog.json");
        let text = std::fs::read_to_string(&p).with_context(|| "catalog.json is missing; is this a clone of the library?")?;
        serde_json::from_str(&text).with_context(|| format!("reading {}", p.display()))
    }
    pub fn books(&self) -> Result<Vec<Book>> { Ok(self.catalog()?.books) }

    /// `owner/name` of the repository on GitHub, from packs.json.
    pub fn repository(&self) -> Result<String> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(self.path("packs.json"))?)?;
        Ok(v["repository"].as_str().unwrap_or_default().to_string())
    }
}

/// Where `library setup` records the clone it made, so the program works from any directory.
pub fn config_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("gutenberg-library").join("config.json"))
}
fn remembered() -> Option<PathBuf> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(config_file()?).ok()?).ok()?;
    v["repo"].as_str().map(PathBuf::from)
}
pub fn remember(root: &Path) -> Result<()> {
    if let Some(f) = config_file() {
        std::fs::create_dir_all(f.parent().unwrap())?;
        std::fs::write(&f, crate::pyjson::dumps(&serde_json::json!({"repo": root.to_string_lossy()}), Some(1), false) + "\n")?;
    }
    Ok(())
}
