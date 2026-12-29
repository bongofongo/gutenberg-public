//! The machine-readable catalog: `catalog.json` and `catalog.csv`.
use crate::py;
use anyhow::{Context, Result};
use library_core::model::Catalog;
use library_core::{pyjson, Book};
use std::path::Path;

/// The note at the head of `catalog.json`.
pub const COMMENT: &str = "One entry per EPUB. Files are byte-identical to Project Gutenberg downloads (sha256 recorded at fetch time). id = Project Gutenberg ebook number. tier: 1 core canon, 2 important, 3 completeness. public_domain_life_plus_70: true when every catalogued creator (author, translator, editor, illustrator) died in or before 1955 (all files are public domain in the USA).";

/// The columns of `catalog.csv`.
pub const CSV_COLUMNS: [&str; 18] = [
    "id", "author_sort", "title", "volume", "year", "form", "tradition", "period", "tier", "path", "bytes", "sha256", "illustrated_build",
    "public_domain_life_plus_70", "note", "language", "original_language", "translator",
];

/// `catalog.json` for these books: a comment, a count, and one record per book.
pub fn catalog_json(books: &[Book]) -> String {
    let catalog = Catalog { comment: COMMENT.to_string(), count: books.len(), books: books.to_vec() };
    pyjson::to_string(&catalog, Some(1), false)
}

/// `catalog.csv` for these books: a header and one row per book; an absent value is an empty
/// field and a yes/no value reads `True` or `False`.
pub fn catalog_csv(books: &[Book]) -> String {
    let flag = |b: bool| if b { "True" } else { "False" }.to_string();
    let mut out = py::csv_row(&CSV_COLUMNS);
    for b in books {
        out.push_str(&py::csv_row(&[
            b.id.to_string(),
            b.author_sort.clone(),
            b.title.clone(),
            b.volume.map(|v| v.to_string()).unwrap_or_default(),
            b.year.to_string(),
            b.form.clone(),
            b.tradition.clone(),
            b.period.clone(),
            b.tier.to_string(),
            b.path.clone(),
            b.bytes.to_string(),
            b.sha256.clone(),
            flag(b.illustrated_build),
            b.public_domain_life_plus_70.map(flag).unwrap_or_default(),
            b.note.clone(),
            b.language.clone(),
            b.original_language.clone().unwrap_or_default(),
            b.translator.clone().unwrap_or_default(),
        ]));
    }
    out
}

/// Write `catalog.json` and `catalog.csv` under `out_root`.
pub fn write_catalog(out_root: &Path, books: &[Book]) -> Result<()> {
    for (name, text) in [("catalog.json", catalog_json(books)), ("catalog.csv", catalog_csv(books))] {
        let path = out_root.join(name);
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}
