//! `covers/README.md`: what the folder indexes, with current counts.
use crate::store::{self, Workspace};
use anyhow::Result;
use library_core::covers::CoverRecord;
use std::collections::HashSet;

/// The sources in the order the table lists them: index name, heading, description.
const ABOUT: [(&str, &str, &str); 4] = [
    ("gutenberg", "Inside the EPUB", "The cover the EPUB already carries when it is a real scan: usually the binding of the edition Project Gutenberg transcribed, sometimes its title page. Public domain in the USA. Only a preview is stored, since the image is in the book."),
    ("standard-ebooks", "Standard Ebooks", "Designed covers: a public-domain painting with the title set over it, made by the Standard Ebooks project and dedicated to the public domain (CC0). Rendered from the cover source in its public GitHub repositories. The best-looking option where it exists."),
    ("internet-archive", "Early editions", "The binding and title page of up to two pre-1931 editions on the Internet Archive, matched by title and author. Only scans a library made of its own copy are used: Google scans, private uploads and scans made by the Archive itself (often later reprints) are left out. Each binding carries a `detail` score, so plain cloth boards are not chosen automatically. Public domain in the USA. Collected for books in a collection or in tier 1."),
    ("wikimedia", "Wikimedia Commons", "Images Wikidata attaches to the work (first-edition covers, title pages, illustrations), kept only where Commons marks them public domain or CC0."),
];

/// The text of the README for these indexes and this many books in the catalog.
pub fn text(indexes: &[(String, Vec<CoverRecord>)], books: usize) -> String {
    let ids = |records: &[CoverRecord]| records.iter().map(|r| r.id).collect::<HashSet<u32>>();
    let of = |source: &str| indexes.iter().find(|(name, _)| name == source).map(|(_, records)| records.as_slice()).unwrap_or(&[]);
    let real = ids(of("gutenberg"));
    let alternatives: HashSet<u32> = indexes.iter().filter(|(name, _)| name != "gutenberg").flat_map(|(_, records)| ids(records)).collect();
    let mut lines: Vec<String> = vec![
        "# Covers".into(), String::new(),
        format!("Every EPUB has a cover inside it, but for {} of the {books} books that is only Project Gutenberg's placeholder: the title on a coloured pattern. \
                 This folder indexes better candidates, all free to reuse, so you can look through them and choose.", books.saturating_sub(real.len())),
        String::new(),
        "| Source | Images | Books | What it is |".into(), "|---|---|---|---|".into(),
    ];
    for (source, heading, what) in ABOUT {
        let records = of(source);
        if records.is_empty() { continue; }
        let files: HashSet<&str> = records.iter().map(|r| r.file.as_str()).collect();
        lines.push(format!("| {heading} | {} | {} | {what} |", files.len(), ids(records).len()));
    }
    lines.push(String::new());
    lines.push(format!("{} books have at least one alternative to what is in the EPUB; {} books have a real cover from one source or another.", alternatives.len(), real.union(&alternatives).count()));
    lines.extend(REST.iter().map(|l| l.to_string()));
    lines.extend([ADDING.to_string(), String::new()]);
    lines.join("\n")
}

/// Everything below the counts, up to the last heading.
const REST: &[&str] = &[
    "",
    "## Using them", "",
    "```bash", "./library covers dickens-essentials", "```", "",
    "lists what exists for each book in a collection (or any filter).", "",
    "```bash", "./library covers browse dickens-essentials", "```", "",
    "opens a page in your browser showing every candidate; click one to choose it. Choices are saved in `covers/picks.json`.", "",
    "```bash", "./library export dickens-essentials --to /path/to/ereader --covers", "```", "",
    "copies the books with covers applied: your picks first, then Standard Ebooks, then the scan already in the EPUB, then an early edition's decorated binding or its title page. \
     `--covers designed`, `--covers original` and `--covers picked` change that order; `./library export --help` explains each. \
     Only the exported copies change. The files under `books/` stay byte-for-byte as Project Gutenberg published them, so an exported book with a new cover no longer matches the checksum in `catalog.json`.", "",
    "## Where the images are", "",
    "The index is here, one line per image in `<source>.jsonl`: book id, file, size, licence, credit, where it came from, and a checksum. \
     The images themselves are on the [`covers` branch](../../../tree/covers) of this repository, in folders that mirror `books/`, so that cloning the library does not carry them; \
     the tool fetches just the ones it needs. They are also published as zip files (`covers-<initial>.zip` for full-size images, `covers-thumbs-<initial>.zip` for previews) \
     on the `covers-v1` release once the *Publish packs* workflow has been run.", "",
    "## Adding more", "",
];

/// The last paragraph: how the indexes are made.
const ADDING: &str = "`librarian covers` lists the collectors ([docs/LIBRARIAN.md](../docs/LIBRARIAN.md)). Each rewrites its own `.jsonl`; `librarian covers thumbs` makes the previews and `librarian covers publish` sends the images to the covers branch. \
                      To add a cover by hand, put the image on the covers branch and add a line for it to a `.jsonl` file here.";

/// Rewrite `README.md` beside the indexes.
pub fn run(ws: &Workspace) -> Result<()> {
    let indexes = store::read_indexes(&ws.index)?;
    store::write_file(&ws.index.join("README.md"), text(&indexes, ws.lib.books()?.len()).as_bytes())?;
    println!("{} written", ws.index.join("README.md").display());
    Ok(())
}
