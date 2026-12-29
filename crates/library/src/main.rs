//! library: take a shelf instead of the whole building.
mod browse;
mod checkout;
mod covers_cmd;
mod download;
mod export;
mod my;
mod out;
#[path = "../../shared/reference.rs"]
mod reference;
mod http;
mod serve;
mod setup;
mod verify;

use anyhow::{bail, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use library_core::covers::Style;
use library_core::lists::{Collections, Filter, Selector};
use library_core::Library;
use std::path::PathBuf;

const ABOUT: &str = "Take a shelf instead of the whole building.

The full library is several gigabytes. This program lets you find, download and keep only the \
books you choose: a curated collection, an author, or anything a filter can describe. It also puts \
better covers on the copies you export, and shows the whole library in your browser.";

const EXAMPLES: &str = "Examples:
  library list                                   the collections
  library search whale                           find books
  library get dickens-essentials                 download a collection into books/
  library get --author \"Austen, Jane\" --tier 1   or anything a filter describes
  library export short-classics --to /Volumes/KOBOeReader --covers designed
  library sync                                   bring exported folders up to date
  library serve                                  browse, choose covers and download in your browser

NAME is a collection such as dickens-essentials; any unambiguous part works (library get dickens).
Every command and flag: docs/COMMANDS.md, or `library help COMMAND`.";

#[derive(Parser)]
#[command(name = "library", version, about = "Take a shelf instead of the whole building", long_about = ABOUT, after_help = EXAMPLES, max_term_width = 100)]
struct Cli {
    /// The copy of the library to work in (default: the one you are in, or the one `library setup` made)
    #[arg(long, global = true, value_name = "PATH")]
    repo: Option<PathBuf>,
    /// Print JSON instead of text, for scripts (list, show, search, info, status, covers, my, verify, export)
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

pub struct Ctx {
    pub lib: Library,
    pub json: bool,
}

/// Conditions on the catalog. All that are given must hold.
#[derive(Args, Clone, Default, Debug)]
pub struct Filters {
    /// Author contains TEXT: --author dickens, --author "Eliot, George"
    #[arg(long, value_name = "TEXT", help_heading = "Filters")]
    pub author: Option<String>,
    /// Title contains TEXT
    #[arg(long, value_name = "TEXT", help_heading = "Filters")]
    pub title: Option<String>,
    /// Tier N or better: 1 core canon, 2 important, 3 completeness
    #[arg(long, value_name = "N", help_heading = "Filters")]
    pub tier: Option<String>,
    /// novel, stories, poetry, drama, essays, nonfiction, life-writing, children, anthology, collected-works, scripture
    #[arg(long, value_name = "FORM", help_heading = "Filters")]
    pub form: Option<String>,
    /// British, American, Irish or Other
    #[arg(long, value_name = "T", help_heading = "Filters")]
    pub tradition: Option<String>,
    /// First published in YEAR or later
    #[arg(long, value_name = "YEAR", help_heading = "Filters")]
    pub from: Option<String>,
    /// First published in YEAR or earlier
    #[arg(long, value_name = "YEAR", help_heading = "Filters")]
    pub until: Option<String>,
    /// Project Gutenberg ebook numbers
    #[arg(long, value_name = "N[,N...]", help_heading = "Filters")]
    pub id: Option<String>,
    /// Only books in the public domain under life-plus-70 terms as well as in the USA (every catalogued creator died by 1955)
    #[arg(long, help_heading = "Filters")]
    pub worldwide: bool,
}
impl Filters {
    pub fn filter(&self) -> Result<Filter> {
        let f = Filter { author: self.author.clone(), title: self.title.clone(), tier: self.tier.clone(), form: self.form.clone(), tradition: self.tradition.clone(),
                         from: self.from.clone(), until: self.until.clone(), id: self.id.clone(), worldwide: self.worldwide };
        f.check()?;
        Ok(f)
    }
}

#[derive(Args, Clone, Default, Debug)]
pub struct GetArgs {
    #[command(flatten)]
    pub sel: Select,
    /// Say what would be downloaded or removed, and change nothing
    #[arg(long)]
    pub dry_run: bool,
}

/// Which books: collection names and/or a filter. Several names add up; a filter narrows them.
#[derive(Args, Clone, Default, Debug)]
pub struct Select {
    /// Collections, by name or any unambiguous part of one
    #[arg(value_name = "NAME")]
    pub names: Vec<String>,
    #[command(flatten)]
    pub filters: Filters,
}
impl Select {
    pub fn selectors(&self, cols: &Collections, need: bool) -> Result<Vec<Selector>> {
        let slugs = self.names.iter().map(|n| Ok(cols.find(n)?.slug.clone())).collect::<Result<Vec<_>>>()?;
        let sel = Selector::combine(slugs, self.filters.filter()?);
        if need && sel.is_empty() { bail!("Say what you want: a collection name or a filter. Try: library list"); }
        Ok(sel)
    }
}

const COVER_SETS: &str = "Cover sets: best (your picks, else Standard Ebooks, else the scan in the EPUB, else an early edition's \
decorated binding or title page), designed (your picks, else Standard Ebooks), original (your picks, else the scan in the EPUB, \
else an early edition), picked (only covers you picked by hand).";

#[derive(Args)]
pub struct ExportArgs {
    #[command(flatten)]
    pub sel: Select,
    /// Leave out books that are in these collections or lists of yours
    ///
    /// The folder remembers this for `library sync`. Books already in the folder stay unless --prune is given.
    #[arg(long, value_name = "NAME[,NAME...]", value_delimiter = ',')]
    pub except: Vec<String>,
    /// Folder to copy into, or a file ending in .zip to write one zip
    #[arg(long, value_name = "FOLDER|FILE.zip")]
    pub to: PathBuf,
    /// "Author - Title.epub" in one folder instead of a folder per author
    #[arg(long)]
    pub flat: bool,
    /// Put covers on the copies; SET is best (default), designed, original or picked
    #[arg(long, value_name = "SET", num_args = 0..=1, default_missing_value = "best", require_equals = true)]
    pub covers: Option<Style>,
    /// Write the catalog's title, author, first-publication year and series into each copy
    ///
    /// Reading devices then shelve an author under one name, sort by the year the book came out and
    /// group the volumes of a set. Only the copy's description of itself changes, never its text;
    /// like a changed cover, it means the copy no longer matches the catalog checksum.
    #[arg(long)]
    pub tidy: bool,
    /// Also remove books this program put in the folder earlier that are no longer selected
    #[arg(long)]
    pub prune: bool,
    /// Say what would happen without copying anything
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args)]
pub struct DownloadArgs {
    /// Collections to download
    #[arg(value_name = "NAME", required = true)]
    pub names: Vec<String>,
    /// Take the zip with this cover set already applied: designed or original
    #[arg(long, value_name = "SET", require_equals = true)]
    pub covers: Option<Style>,
    /// Folder to save into
    #[arg(long, value_name = "FOLDER", default_value = ".")]
    pub to: PathBuf,
    /// Unpack the zip and delete it
    #[arg(long)]
    pub unzip: bool,
    /// Unpack every zip into the one folder as Author/Title.epub, keeping books already there
    ///
    /// A collection whose books are all there is not downloaded at all. The folder can then be
    /// added to with `library export` and kept current with `library sync`.
    #[arg(long)]
    pub merge: bool,
    /// Use zips already in this folder instead of downloading them
    #[arg(long, value_name = "FOLDER")]
    pub from: Option<PathBuf>,
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct CoversArgs {
    #[command(subcommand)]
    pub cmd: Option<CoversCmd>,
    #[command(flatten)]
    pub sel: Select,
    /// Mark what this cover set would use
    #[arg(long, value_name = "SET", default_value = "best", require_equals = true)]
    pub covers: Style,
}
#[derive(Subcommand)]
pub enum CoversCmd {
    /// See the candidates as pictures in your browser and click to choose
    Browse(ServeArgs),
    /// Choose a cover by hand; it then wins over every cover set
    Pick {
        /// The book's number
        id: u32,
        /// The cover's key as `library covers NAME` shows it, or "embedded" to keep the EPUB's own
        key: String,
    },
    /// Forget a choice made by hand
    Unpick {
        /// The book's number
        id: u32,
    },
}

#[derive(Args, Clone)]
pub struct ServeArgs {
    #[command(flatten)]
    pub sel: Select,
    /// Port to listen on
    #[arg(long, default_value_t = 8765)]
    pub port: u16,
    /// Also answer other devices on your network (an e-reader or phone), read-only
    #[arg(long)]
    pub lan: bool,
    /// Do not open a browser window
    #[arg(long)]
    pub no_open: bool,
    /// Cover set to start with
    #[arg(long, value_name = "SET", default_value = "best", require_equals = true)]
    pub covers: Style,
    /// Hand out every book with the catalog's title, author, year and series written in (see export --tidy)
    #[arg(long)]
    pub tidy: bool,
}

#[derive(Subcommand)]
pub enum MyCmd {
    /// Your lists
    List,
    /// Add books to a list, creating it if needed: by number, collection name or filter
    Add {
        /// The list's name
        list: String,
        /// A title to show for the list, if its name alone is not enough
        #[arg(long = "list-title", id = "list_title", value_name = "TEXT")]
        title: Option<String>,
        #[command(flatten)]
        sel: Select,
    },
    /// Take books out of a list
    Remove {
        /// The list's name
        list: String,
        #[command(flatten)]
        sel: Select,
    },
    /// Delete a list (the books themselves are untouched)
    Delete {
        /// The list's name
        list: String,
    },
}

#[derive(Subcommand)]
enum Cmd {
    /// The collections, optionally only those matching a word
    List {
        /// Show only collections whose name, title or group contains this
        word: Option<String>,
        /// Print just the names, one per line
        #[arg(long)]
        slugs: bool,
    },
    /// The books in a collection, or matching a filter
    Show(Select),
    /// Find books by words in the title, author, description or the notes in collections
    Search {
        /// Words that must all appear
        words: Vec<String>,
        #[command(flatten)]
        filters: Filters,
        /// How many to show
        #[arg(long, default_value_t = 40)]
        limit: usize,
    },
    /// Everything about one book: details, collections it is in, covers
    Info {
        /// The book's number, or words that match exactly one book
        #[arg(required = true)]
        book: Vec<String>,
    },
    /// Download books into books/ (adds to what you have)
    Get(GetArgs),
    /// Remove books from books/ again
    ///
    /// A book that another selection you have kept still needs stays; the command says which.
    Drop(GetArgs),
    /// What you have chosen so far
    Status,
    /// Remove all books (indexes and collections stay)
    None,
    /// Download the entire library
    All,
    /// Copy books to a folder or into a zip, optionally with covers, without changing books/
    #[command(after_help = COVER_SETS)]
    Export(ExportArgs),
    /// Bring folders you exported to up to date with the library, your lists and your cover choices
    Sync {
        /// Folders to update (default: every folder exported to from this copy of the library)
        dirs: Vec<PathBuf>,
        /// Say what would happen without changing anything
        #[arg(long)]
        dry_run: bool,
    },
    /// Print the file paths of books, for scripts
    Paths(Select),
    /// Fetch a collection as one ready-made zip from the repository's releases
    Download(DownloadArgs),
    /// The covers available for books; pick one by hand
    #[command(after_help = COVER_SETS)]
    Covers(CoversArgs),
    /// Browse the library in your browser: collections, search, covers, one-click zips, and an OPDS feed for reading apps
    Serve(ServeArgs),
    /// Lists of your own, usable wherever a collection name is
    My {
        #[command(subcommand)]
        cmd: MyCmd,
    },
    /// Check downloaded books against the catalog's checksums
    Verify(Select),
    /// Make a small clone of the library (no books yet) and remember it, so `library` works from any folder
    Setup {
        /// The repository: owner/name on GitHub, or a git URL
        // its own id: the global --repo already has the id "repo"
        #[arg(id = "source", value_name = "REPO")]
        repo: String,
        /// Where to put it (default: a folder named after the repository)
        dir: Option<PathBuf>,
        /// Clone everything, books included
        #[arg(long)]
        full: bool,
    },
    /// Print a completion script for your shell
    Completions {
        shell: clap_complete::Shell,
    },
    /// Print the command reference as Markdown (docs/COMMANDS.md is made with this)
    #[command(hide = true)]
    Reference,
}

/// `--covers designed` and a bare `--covers` are both accepted; clap wants `--covers=designed` for an optional value.
fn normalise(args: impl Iterator<Item = String>) -> Vec<String> {
    let v: Vec<String> = args.collect();
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() {
        if v[i] == "--covers" && v.get(i + 1).is_some_and(|n| Style::parse(n).is_some()) {
            out.push(format!("--covers={}", v[i + 1]));
            i += 2;
        } else {
            out.push(v[i].clone());
            i += 1;
        }
    }
    out
}

fn main() {
    let cli = Cli::parse_from(normalise(std::env::args()));
    if let Err(e) = run(cli) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match &cli.cmd {
        Cmd::Setup { repo, dir, full } => return setup::run(repo, dir.as_deref(), *full),
        Cmd::Completions { shell } => {
            clap_complete::generate(*shell, &mut Cli::command(), "library", &mut std::io::stdout());
            return Ok(());
        }
        Cmd::Reference => {
            say!("{}", reference::markdown(&Cli::command(), "Command reference: library", REFERENCE_INTRO));
            return Ok(());
        }
        _ => {}
    }
    let lib = Library::locate(cli.repo.as_deref())?;
    lib.ensure_ready()?;
    let ctx = Ctx { lib, json: cli.json };
    match cli.cmd {
        Cmd::List { word, slugs } => browse::list(&ctx, word.as_deref(), slugs),
        Cmd::Show(sel) => browse::show(&ctx, &sel),
        Cmd::Search { words, filters, limit } => browse::search_cmd(&ctx, &words, &filters, limit),
        Cmd::Info { book } => browse::info(&ctx, &book),
        Cmd::Get(a) => checkout::get(&ctx, &a.sel, false, a.dry_run),
        Cmd::Drop(a) => checkout::get(&ctx, &a.sel, true, a.dry_run),
        Cmd::Status => checkout::status(&ctx),
        Cmd::None => checkout::none(&ctx),
        Cmd::All => checkout::all(&ctx),
        Cmd::Export(a) => export::export_cmd(&ctx, &a),
        Cmd::Sync { dirs, dry_run } => export::sync_cmd(&ctx, &dirs, dry_run),
        Cmd::Paths(sel) => {
            let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
            let r = library_core::lists::Resolver::new(&books);
            let bs = r.resolve(&sel.selectors(&cols, true)?, &cols)?;
            if ctx.json { out::json(&bs.iter().map(|b| &b.path).collect::<Vec<_>>()); } else { for b in bs { say!("{}", b.path); } }
            Ok(())
        }
        Cmd::Download(a) => download::run(&ctx, &a),
        Cmd::Covers(a) => match a.cmd {
            Some(CoversCmd::Browse(s)) => serve::run(&ctx, &s),
            Some(CoversCmd::Pick { id, key }) => covers_cmd::pick(&ctx, id, &key),
            Some(CoversCmd::Unpick { id }) => covers_cmd::unpick(&ctx, id),
            None => covers_cmd::list(&ctx, &a.sel, a.covers),
        },
        Cmd::Serve(a) => serve::run(&ctx, &a),
        Cmd::My { cmd } => my::run(&ctx, &cmd),
        Cmd::Verify(sel) => verify::run(&ctx, &sel),
        Cmd::Setup { .. } | Cmd::Completions { .. } | Cmd::Reference => unreachable!(),
    }
}

const REFERENCE_INTRO: &str = "Every command and flag of `library`, the program for readers. \
This page is generated from the program itself (`library reference`), so it matches what it accepts. \
The maintainer's tool has its own page: [LIBRARIAN.md](LIBRARIAN.md).

`NAME` is a collection such as `dickens-essentials`; any unambiguous part of the name works. \
Several names together take the books of all of them. Filters narrow that: of the books named, or of the \
whole library when none are, only those that meet every condition are taken.";

#[cfg(test)]
mod tests {
    use super::*;

    /// Reading an argument whose id is used twice with different types panics only when that command
    /// is run, so run the parser over every command with everything it takes.
    #[test]
    fn every_command_parses() {
        const FILTERS: &str = "--author a --title t --tier 1 --form novel --tradition Irish --from 1800 --until 1900 --id 1,2 --worldwide";
        const SERVE: &str = "--port 9000 --lan --no-open --covers designed --tidy";
        let commands = [
            "list word --slugs".to_string(), format!("show a b {FILTERS}"), format!("search w {FILTERS} --limit 3"), "info 1400".into(),
            format!("get a {FILTERS} --dry-run"), format!("drop a {FILTERS} --dry-run"), "status".into(), "none".into(), "all".into(),
            format!("export a {FILTERS} --except b,c --except d --to d --flat --covers best --tidy --prune --dry-run"), "sync d e --dry-run".into(), format!("paths a {FILTERS}"),
            "download a b --covers original --to d --unzip --merge --from z".into(), format!("covers a {FILTERS} --covers designed"),
            format!("covers browse a {FILTERS} {SERVE}"), "covers pick 1 k".into(), "covers unpick 1".into(), format!("serve a {FILTERS} {SERVE}"),
            "my list".into(), format!("my add l a {FILTERS} --list-title x"), format!("my remove l a {FILTERS}"), "my delete l".into(),
            format!("verify a {FILTERS}"), "setup owner/name dir --full".into(), "completions zsh".into(), "reference".into(),
        ];
        let mut leaves = Vec::new();
        fn walk(c: &clap::Command, path: String, out: &mut Vec<String>) {
            for s in c.get_subcommands() {
                let p = format!("{path}{}", s.get_name());
                if s.get_name() != "my" { out.push(p.clone()); }
                walk(s, p + " ", out);
            }
        }
        walk(&Cli::command(), String::new(), &mut leaves);
        for l in &leaves { assert!(commands.iter().any(|c| c == l || c.starts_with(&format!("{l} "))), "no example for `library {l}`"); }
        for c in &commands {
            for global in ["", "--repo here --json "] {
                let line = format!("library {global}{c}");
                if let Err(e) = Cli::try_parse_from(normalise(line.split(' ').map(String::from))) { panic!("{line}: {e}"); }
            }
        }
    }

    #[test]
    fn setup_keeps_its_repository_apart_from_the_global_repo() {
        let cli = Cli::try_parse_from(["library", "--repo", "here", "setup", "owner/name", "there"]).unwrap();
        assert_eq!(cli.repo, Some(PathBuf::from("here")));
        let Cmd::Setup { repo, dir, full } = cli.cmd else { panic!("not setup") };
        assert_eq!((repo.as_str(), dir, full), ("owner/name", Some(PathBuf::from("there")), false));
    }
}
