//! `librarian`: the maintainer's side of the library. Readers use `library`.
mod edition;
mod pack;
#[path = "../../shared/reference.rs"]
mod reference;

use anyhow::{bail, Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use library_core::Library;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "librarian", version, about = "Maintain the library: build the catalog, collect covers, package releases, publish editions", long_about = ABOUT, max_term_width = 100)]
struct Cli {
    /// The copy of the library to work in [default: the one you are in]
    #[arg(long, global = true, value_name = "PATH")]
    repo: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(flatten)]
    Catalog(librarian_catalog::Cmd),
    /// Collect, index and publish alternative covers
    #[command(subcommand)]
    Covers(librarian_covers::Cmd),
    /// Package collections and covers as zips for the releases
    ///
    /// Release assets have no total size or bandwidth limit, so everything too bulky for git
    /// goes there. Zips are reproducible: the same input gives the same bytes.
    #[command(subcommand)]
    Pack(PackCmd),
    /// Other repositories generated from this one, such as a public edition
    ///
    /// An edition is a file editions/NAME.json: a title, the repository to publish to, a
    /// selection of books (collection names and filters, as on the command line) and how many of
    /// the cover candidates to carry. This library stays the only place anything is edited;
    /// publishing again brings the edition up to date.
    #[command(subcommand)]
    Edition(edition::Cmd),
    /// Rewrite docs/COMMANDS.md and docs/LIBRARIAN.md from the programs themselves
    Docs,
    /// Print this program's command reference as Markdown
    #[command(hide = true)]
    Reference,
}

#[derive(Subcommand)]
enum PackCmd {
    /// Build the zips into data/dist/KIND/ and record their sizes and checksums in packs.json
    Build {
        #[arg(value_enum)]
        kind: pack::Kind,
    },
    /// Create or update the release of each kind: upload what is new or changed, remove what is gone
    ///
    /// Builds one zip at a time, so little disk is needed. Needs the GitHub CLI (gh) signed in
    /// with write access; the "Publish packs" workflow runs this.
    Publish {
        #[arg(value_enum)]
        kind: pack::Kind,
    },
}

const ABOUT: &str = "Maintain the library: build the catalog, collect covers, package releases, publish editions.

Readers use `library`. This program is for whoever looks after the repository, and works in a full clone.";

const INTRO: &str = "Every command and flag of `librarian`, the program for whoever looks after the repository. \
This page is generated from the program itself (`librarian docs`). Readers want [COMMANDS.md](COMMANDS.md).

Run it from a full clone with `cargo run --release -p librarian -- COMMAND`, or install it with `cargo install --path crates/librarian`.

| To… | Do this |
|---|---|
| add or replace a book | add a line to a file in `curation/` (`librarian pg` searches Project Gutenberg's catalog for the right edition), then `librarian rebuild` |
| add or change a collection | edit a `collections/*.jsonl` file, `librarian lists check FILE`, then `librarian lists build` |
| refresh the covers | `librarian covers gutenberg`, `standard-ebooks`, `archive`, then `thumbs`, `readme` and `publish` |
| publish the zips | `librarian pack publish all`, or run the *Publish packs* workflow |
| publish the public edition | `librarian edition publish public` |
| refresh these pages | `librarian docs` |

Working files that are not part of the library live in `data/` and `downloads/`, which git ignores.";

fn reference_page() -> String { reference::markdown(&Cli::command(), "Command reference: librarian", INTRO) }

fn docs(lib: &Library) -> Result<()> {
    let dir = lib.path("docs");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("LIBRARIAN.md"), reference_page())?;
    // the reader's program describes itself; it is built next to this one
    let exe = std::env::current_exe()?;
    let reader = exe.with_file_name(if cfg!(windows) { "library.exe" } else { "library" });
    if !reader.is_file() { bail!("{} is not built; run `cargo build --release -p library` first (docs/LIBRARIAN.md was written)", reader.display()); }
    let out = std::process::Command::new(&reader).arg("reference").output().with_context(|| format!("running {}", reader.display()))?;
    if !out.status.success() { bail!("`library reference` failed: {}", String::from_utf8_lossy(&out.stderr).trim()); }
    std::fs::write(dir.join("COMMANDS.md"), out.stdout)?;
    println!("Wrote docs/COMMANDS.md and docs/LIBRARIAN.md");
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    let result = (|| -> Result<()> {
        if matches!(cli.cmd, Cmd::Reference) { print!("{}", reference_page()); return Ok(()); }
        let lib = Library::locate(cli.repo.as_deref())?;
        match cli.cmd {
            Cmd::Catalog(c) => librarian_catalog::run(c, &lib),
            Cmd::Covers(c) => librarian_covers::run(c, &lib),
            Cmd::Pack(PackCmd::Build { kind }) => pack::build_all(&lib, kind),
            Cmd::Pack(PackCmd::Publish { kind }) => pack::publish(&lib, kind),
            Cmd::Edition(c) => edition::run_cmd(c, &lib),
            Cmd::Docs => docs(&lib),
            Cmd::Reference => Ok(()),
        }
    })();
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
