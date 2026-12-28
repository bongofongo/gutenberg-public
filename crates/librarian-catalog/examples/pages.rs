//! Write every generated page of a library into another folder, without touching any book file:
//! `catalog.json`, `catalog.csv`, `INDEX.md`, `indexes/`, `README.md`, `collections/` and
//! `stats.json`.
//!
//!     cargo run -p librarian-catalog --example pages -- LIBRARY OUT [--assemble]
//!
//! The books are those of LIBRARY's `catalog.json`; with `--assemble` the records are worked out
//! afresh from `data/merged.json`, `downloads/state.json` and `data/pg.db`, as a build would.
use anyhow::{bail, Result};
use library_core::{pyjson, Library};
use librarian_catalog::{build, catalog, collections, download, indexes, merge, pgdb, readme, Paths};
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(library), Some(out)) = (args.first(), args.get(1)) else { bail!("usage: pages LIBRARY OUT [--assemble]") };
    let lib = Library::at(library);
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out)?;
    let (books, missing) = if args.iter().any(|a| a == "--assemble") {
        let paths = Paths::of(&lib);
        let assembly = build::assemble(
            &merge::read_merged(&paths.data.join("merged.json"))?,
            &download::read_state(&paths.downloads)?,
            &build::previous_catalog(&paths.root)?,
            &pgdb::Index::open(&paths.data.join("pg.db"))?,
            &paths.downloads,
            &paths.root,
        )?;
        (assembly.records(), assembly.missing)
    } else {
        (lib.catalog()?.books, Vec::new())
    };
    catalog::write_catalog(&out, &books)?;
    indexes::write_indexes(&out, &books)?;
    readme::write_readme(&out, &books)?;
    let lists = collections::load_collections(&lib.path("collections"))?;
    let built = collections::write_collections(&out, &books, &lists)?;
    std::fs::write(out.join("stats.json"), pyjson::dumps(&build::stats(&books, &missing), Some(1), true))?;
    println!("{} books, {} collections in {} groups, {} missing", books.len(), built.collections, built.groups, missing.len());
    Ok(())
}
