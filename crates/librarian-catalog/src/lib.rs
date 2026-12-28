//! The catalog pipeline of the library, from Project Gutenberg's catalog feed to the files a
//! reader browses:
//!
//! * [`pgdb`]         the local index of Project Gutenberg's catalog and the searches against it
//! * [`merge`]        `curation/*.jsonl` and `curation/fixups.json` into `data/merged.json`
//! * [`download`]     fetch the selected EPUBs into `downloads/`
//! * [`verify`]       sanity-check every download
//! * [`build`]        decide records and paths, lay out `books/`, write the statistics
//! * [`catalog`]      `catalog.json` and `catalog.csv`
//! * [`indexes`]      `INDEX.md` and `indexes/`
//! * [`readme`]       `README.md`
//! * [`collections`]  the pages under `collections/`
//!
//! The writers in [`catalog`], [`indexes`], [`readme`] and [`collections`] take the folder to
//! write into and the books to write about, so the same code can produce another edition of the
//! library from a subset of the books.
pub mod build;
pub mod catalog;
pub mod collections;
pub mod download;
pub mod indexes;
pub mod merge;
pub mod names;
pub mod pgdb;
pub mod py;
pub mod readme;
pub mod verify;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use library_core::Library;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where a command prints. `Send`, because downloads report from several threads.
pub type Out<'a> = &'a mut (dyn Write + Send);

/// The folders the pipeline works in.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The library: `curation/`, `collections/`, `books/`, the catalog and the indexes.
    pub root: PathBuf,
    /// Working files that are not part of the library: `pg.db`, `merged.json`, `verify.json`, `stats.json`.
    pub data: PathBuf,
    /// Downloaded EPUBs and `state.json`.
    pub downloads: PathBuf,
}

impl Paths {
    /// `data/` and `downloads/` inside the library folder.
    pub fn of(lib: &Library) -> Self {
        Paths { root: lib.root.clone(), data: lib.path("data"), downloads: lib.path("downloads") }
    }
}

/// The maintainer commands of the catalog pipeline.
#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Index Project Gutenberg's catalog feed (rdf-files.tar.bz2) into data/pg.db
    ///
    /// Download the feed once with:
    /// curl -o data/rdf-files.tar.bz2 https://www.gutenberg.org/cache/epub/feeds/rdf-files.tar.bz2
    Index {
        /// The feed archive [default: data/rdf-files.tar.bz2]
        source: Option<PathBuf>,
        /// The index to write [default: data/pg.db]
        #[arg(long, value_name = "FILE")]
        db: Option<PathBuf>,
    },
    /// Search the Project Gutenberg index, or check a selection file against it
    ///
    /// Result columns: id | downloads (30 days) | EPUB 3 with images | EPUB without images |
    /// release date | title | authors (born-died) | other contributors
    Pg(PgArgs),
    /// Combine curation/*.jsonl into data/merged.json, applying curation/fixups.json, and report conflicts
    Merge {
        /// Merge every selection file, not only the domains listed in data/done.txt
        #[arg(long)]
        all: bool,
    },
    /// Download the selected EPUBs into downloads/ (resumable; safe to re-run)
    ///
    /// Small files come from the pglaf.org mirror, larger ones from www.gutenberg.org, two at a
    /// time with a pause between requests.
    Download {
        /// Project Gutenberg ids to fetch [default: every book in data/merged.json]
        ids: Vec<i64>,
    },
    /// Check that every downloaded EPUB opens, has real text and is in English
    ///
    /// Findings are kept in data/verify.json; only new or changed files are read again.
    Verify,
    /// Lay out books/ and write catalog.json, catalog.csv, INDEX.md and indexes/
    ///
    /// Books already in books/ and catalog.json are kept when downloads/ has no newer copy, so
    /// this is safe in a fresh clone after adding a few lines to curation/.
    Build {
        /// Build the library in this folder [default: the repository]
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Write README.md from catalog.json
    Readme {
        /// The folder holding catalog.json, where README.md is written [default: the repository]
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Validate a collections file, or write the pages under collections/
    #[command(subcommand)]
    Lists(ListsCmd),
    /// Run the whole pipeline after editing curation/: merge, download, verify, build, lists build, readme
    Rebuild,
}

/// `pg`: the searches and their shared options.
#[derive(Args, Debug)]
pub struct PgArgs {
    /// Include books that are not English text
    #[arg(long, global = true)]
    pub all: bool,
    /// Show at most this many results
    #[arg(long, global = true, value_name = "N", default_value_t = 400)]
    pub limit: i64,
    #[command(subcommand)]
    pub query: PgCmd,
}

#[derive(Subcommand, Debug)]
pub enum PgCmd {
    /// Books whose author field contains the text, e.g. "Dickens, Charles"
    Author { name: String },
    /// Books whose title contains all the words
    Title {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// Books whose title, authors, subjects, bookshelves or contributors contain all the words
    Any {
        #[arg(required = true)]
        words: Vec<String>,
    },
    /// The full record of one or more ebooks
    Id {
        #[arg(required = true)]
        ids: Vec<i64>,
    },
    /// Validate a selection file such as curation/dickens.jsonl
    Check { file: PathBuf },
}

#[derive(Subcommand, Debug)]
pub enum ListsCmd {
    /// Validate a collections file and print its lists for proofreading
    Check {
        /// A file such as collections/04-genres.jsonl
        file: PathBuf,
    },
    /// Write collections/README.md, collections/collections.json and one page per list
    Build,
}

/// Split search words the way a shell-quoted phrase is meant: on white space.
fn words(args: &[String]) -> Vec<String> {
    args.iter().flat_map(|a| a.split(py::is_space)).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// The books of the catalog at `root`.
fn catalog_books(root: &Path) -> Result<Vec<library_core::Book>> {
    Ok(Library::at(root).catalog()?.books)
}

fn build_lists(paths: &Paths, out: Out) -> Result<()> {
    let books = match std::env::var_os("GL_META").map(PathBuf::from).filter(|p| p.exists()) {
        Some(meta) => {
            let text = std::fs::read_to_string(&meta).with_context(|| format!("reading {}", meta.display()))?;
            let catalog: library_core::model::Catalog = serde_json::from_str(&text).with_context(|| format!("reading {}", meta.display()))?;
            catalog.books
        }
        None => catalog_books(&paths.root)?,
    };
    let lists = collections::load_collections(&paths.root.join("collections"))?;
    let built = collections::write_collections(&paths.root, &books, &lists)?;
    writeln!(out, "built {} collections in {} groups", built.collections, built.groups)?;
    Ok(())
}

fn write_readme(root: &Path, out: Out) -> Result<()> {
    let books = catalog_books(root)?;
    readme::write_readme(root, &books)?;
    writeln!(out, "README written: {} books", books.len())?;
    Ok(())
}

/// Print the first or the last `n` lines of what a step reported.
fn excerpt(report: &[u8], n: usize, from_end: bool, out: Out) -> Result<()> {
    let text = String::from_utf8_lossy(report);
    let lines: Vec<&str> = text.lines().collect();
    let shown = if from_end { &lines[lines.len().saturating_sub(n)..] } else { &lines[..n.min(lines.len())] };
    for line in shown {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// The whole pipeline, as run after editing `curation/`. Needs `data/pg.db` (see `index`).
pub fn rebuild(paths: &Paths, out: Out) -> Result<()> {
    let mut report = Vec::new();
    merge::run(&paths.root, &paths.data, false, &mut report)?;
    excerpt(&report, 40, false, out)?;
    download::run(paths, &[], out)?;
    report.clear();
    verify::run(paths, &mut report)?;
    excerpt(&report, 40, true, out)?;
    build::run(paths, &paths.root, out)?;
    build_lists(paths, out)?;
    write_readme(&paths.root, out)
}

/// Run a command against a library, printing to `out`.
pub fn run_to(cmd: Cmd, paths: &Paths, out: Out) -> Result<()> {
    match cmd {
        Cmd::Index { source, db } => {
            let source = source.unwrap_or_else(|| paths.data.join("rdf-files.tar.bz2"));
            pgdb::build(&source, &db.unwrap_or_else(|| paths.data.join("pg.db")), out)?;
        }
        Cmd::Pg(args) => {
            let index = pgdb::Index::open(&paths.data.join("pg.db"))?;
            let search = |q: pgdb::Query, out: Out| index.search(&q, args.all, args.limit, out).map(|_| ());
            match &args.query {
                PgCmd::Author { name } => search(pgdb::Query::Author(name.clone()), out)?,
                PgCmd::Title { words: w } => search(pgdb::Query::Title(words(w)), out)?,
                PgCmd::Any { words: w } => search(pgdb::Query::Any(words(w)), out)?,
                PgCmd::Id { ids } => index.show(ids, out)?,
                PgCmd::Check { file } => {
                    index.check_selection(file, out)?;
                }
            }
        }
        Cmd::Merge { all } => {
            merge::run(&paths.root, &paths.data, all, out)?;
        }
        Cmd::Download { ids } => {
            download::run(paths, &ids, out)?;
        }
        Cmd::Verify => {
            verify::run(paths, out)?;
        }
        Cmd::Build { out: dir } => {
            build::run(paths, dir.as_deref().unwrap_or(&paths.root), out)?;
        }
        Cmd::Readme { out: dir } => write_readme(dir.as_deref().unwrap_or(&paths.root), out)?,
        Cmd::Lists(ListsCmd::Check { file }) => {
            let meta = collections::Meta::load(&paths.root, &paths.data)?;
            collections::check(&file, &meta, out)?;
        }
        Cmd::Lists(ListsCmd::Build) => build_lists(paths, out)?,
        Cmd::Rebuild => rebuild(paths, out)?,
    }
    Ok(())
}

/// Run a command against a library, printing to standard output.
pub fn run(cmd: Cmd, lib: &Library) -> Result<()> {
    let mut stdout = std::io::stdout();
    run_to(cmd, &Paths::of(lib), &mut stdout)
}
