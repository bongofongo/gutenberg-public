//! A small runner for the cover commands, for trying them outside the `librarian` program:
//!
//!     cargo run -p librarian-covers --example covers -- [--repo PATH] <command> ...
//!
//! Besides the commands of the crate it has a few that look at single pieces:
//!
//!     measure FILE...          blank score and detail of images, as tab-separated lines
//!     render IN.svg OUT.jpg    render a Standard Ebooks cover source
//!     thumbnail IN OUT.jpg     make one preview
//!     check-gutenberg          examine every EPUB and compare with gutenberg.jsonl, writing nothing
//!     norm                     normalise each line of standard input
//!     probe URL...             fetch URLs (at most three) and say what came back
use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use librarian_covers::http::{Fetch, Fetched, Request, Web};
use librarian_covers::{gutenberg, imaging, store, svg, text, thumbs, Dirs};
use library_core::Library;
use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "Collect, index, preview and publish candidate covers")]
struct Cli {
    /// The library to work on [default: found from the current folder]
    #[arg(long, global = true, value_name = "PATH")]
    repo: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(flatten)]
    Covers(librarian_covers::Cmd),
    /// Print blank score and detail of images
    Measure { files: Vec<PathBuf> },
    /// Render a Standard Ebooks cover source to a JPEG
    Render { svg: PathBuf, jpg: PathBuf },
    /// Make the preview of one image
    Thumbnail { image: PathBuf, jpg: PathBuf },
    /// Examine every EPUB and compare with gutenberg.jsonl, writing nothing
    CheckGutenberg {
        #[command(flatten)]
        dirs: Dirs,
    },
    /// Normalise each line of standard input
    Norm,
    /// Fetch up to three URLs and say what came back
    Probe { urls: Vec<String> },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let library = || Library::locate(cli.repo.as_deref());
    match cli.cmd {
        Command::Covers(cmd) => librarian_covers::run(cmd, &library()?),
        Command::Measure { files } => {
            for f in files {
                match std::fs::read(&f).map_err(anyhow::Error::from).and_then(|d| imaging::decode(&d)) {
                    Ok(img) => println!("{}\t{:.4}\t{}", f.display(), imaging::blank_score(&img), imaging::detail(&img)),
                    Err(e) => println!("{}\terror\t{e:#}", f.display()),
                }
            }
            Ok(())
        }
        Command::Render { svg, jpg } => Ok(std::fs::write(jpg, svg::render_cover(&std::fs::read(svg)?)?)?),
        Command::Thumbnail { image, jpg } => Ok(std::fs::write(jpg, thumbs::thumbnail(&std::fs::read(image)?)?)?),
        Command::CheckGutenberg { dirs } => check_gutenberg(&library()?, dirs),
        Command::Norm => {
            for line in std::io::stdin().lock().lines() { println!("{}", text::norm(&line?)); }
            Ok(())
        }
        Command::Probe { urls } => {
            if urls.len() > 3 { bail!("at most three URLs"); }
            let web = Web::new();
            for url in &urls {
                match web.fetch(&Request::new(url).tries(1)) {
                    Fetched::Body(b) => println!("{url}\n  {} bytes, sha256 {}, starts {:?}", b.len(), library_core::sha256_hex(&b), String::from_utf8_lossy(&b[..b.len().min(60)])),
                    other => println!("{url}\n  {other:?}"),
                }
            }
            println!("{} requests sent", web.requests());
            Ok(())
        }
    }
}

/// Examine every book as `gutenberg --rescan` would and count how the results compare with the index.
fn check_gutenberg(lib: &Library, dirs: Dirs) -> Result<()> {
    let ws = store::Workspace::new(lib, dirs.work, dirs.index);
    let existing: HashMap<u32, _> = store::read_index(&ws.index_file(gutenberg::SOURCE))?.into_iter().map(|r| (r.id, r)).collect();
    let (mut same, mut reencoded, mut differ, mut extra, mut lost, mut none, mut absent) = (0, 0, 0, 0, 0, 0, 0);
    for book in lib.books()? {
        let Ok(epub) = std::fs::read(lib.path(&book.path)) else { absent += 1; continue };
        let found = gutenberg::examine(&book, &epub).with_context(|| book.path.clone())?.map(|(record, _)| record);
        match (existing.get(&book.id), found) {
            (None, None) => none += 1,
            (Some(old), Some(new)) if *old == new => same += 1,
            (Some(old), Some(new)) => {
                let mut alike = new.clone();
                (alike.bytes, alike.sha256) = (old.bytes, old.sha256.clone());
                if alike == *old { reencoded += 1 } else { differ += 1; println!("DIFFERENT {}\n  was {old:?}\n  now {new:?}", book.path) }
            }
            (None, Some(new)) => { extra += 1; println!("EXTRA {new:?}") }
            (Some(old), None) => { lost += 1; println!("LOST {old:?}") }
        }
    }
    println!("identical {same}; same but for the re-encoded bytes {reencoded}; different {differ}; only now {extra}; only before {lost}; no scan either way {none}; EPUB absent {absent}");
    Ok(())
}
