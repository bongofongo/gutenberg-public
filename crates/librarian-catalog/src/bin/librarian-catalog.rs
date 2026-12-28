//! A stand-alone runner for the catalog commands, for trying them outside the `librarian` tool.
use clap::Parser;
use library_core::Library;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "librarian-catalog", about = "Catalog pipeline of the gutenberg-library")]
struct Cli {
    /// The library to work on [default: the current directory]
    #[arg(long, global = true, value_name = "DIR")]
    repo: Option<PathBuf>,
    #[command(subcommand)]
    cmd: librarian_catalog::Cmd,
}

fn main() {
    let cli = Cli::parse();
    let lib = Library::at(cli.repo.unwrap_or_else(|| PathBuf::from(".")));
    if let Err(e) = librarian_catalog::run(cli.cmd, &lib) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}
