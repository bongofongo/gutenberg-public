//! The front page, `README.md`, and the longer `docs/ABOUT.md`.
//!
//! The wording lives in `front.md` and `about.md` next to this file, with `{{placeholders}}` for
//! the figures worked out here from the catalog and for the few paragraphs that differ between
//! the library and an edition generated from it (see [`Front`]).
use crate::build::PERIODS;
use crate::py::commas;
use anyhow::{bail, Context, Result};
use library_core::Book;
use std::collections::HashMap;
use serde_json::Value;
use std::path::Path;

/// The README: short, with the commands that matter and links to everything else.
pub const FRONT: &str = include_str!("front.md");
/// docs/ABOUT.md: what the library holds, how it was chosen, the catalog format, copyright.
pub const ABOUT: &str = include_str!("about.md");

/// Forms in table order, with the names the README gives them.
const FORMS: [(&str, &str); 11] = [
    ("novel", "Novels"),
    ("stories", "Short stories and tales"),
    ("poetry", "Poetry"),
    ("drama", "Drama"),
    ("essays", "Essays"),
    ("nonfiction", "Non-fiction"),
    ("life-writing", "Memoirs, letters, diaries, biography"),
    ("children", "Children's books"),
    ("anthology", "Anthologies"),
    ("collected-works", "Collected works"),
    ("scripture", "Scripture and liturgy"),
];
const TRADITIONS: [(&str, &str); 5] = [("British", "British"), ("American", "American"), ("Irish", "Irish"), ("Other", "Other Anglophone"), ("World", "World literature in translation")];
/// How many authors the "most-represented" sentence names.
const TOP_AUTHORS: usize = 24;

/// Counts of a value, remembering the order in which values first appear.
fn tally<'a>(values: impl Iterator<Item = &'a str>) -> (Vec<&'a str>, HashMap<&'a str, u64>) {
    let (mut order, mut counts) = (Vec::new(), HashMap::new());
    for v in values {
        let n = counts.entry(v).or_insert(0);
        if *n == 0 {
            order.push(v);
        }
        *n += 1;
    }
    (order, counts)
}

/// Markdown table rows `| name | count |` for the given keys, leaving out those with no books.
fn table<'a>(values: impl Iterator<Item = &'a str>, rows: &[(&str, &str)]) -> String {
    let (_, counts) = tally(values);
    let lines: Vec<String> =
        rows.iter().filter_map(|(key, name)| counts.get(key).map(|n| format!("| {name} | {} |", commas(*n)))).collect();
    lines.join("\n")
}

/// The figures the README quotes, by placeholder name.
pub fn figures(books: &[Book]) -> Vec<(&'static str, String)> {
    let (authors, per_author) = tally(books.iter().map(|b| b.author_sort.as_str()));
    let tier = |t: u8| commas(books.iter().filter(|b| b.tier == t).count() as u64);
    let count = |keep: &dyn Fn(&Book) -> bool| commas(books.iter().filter(|b| keep(b)).count() as u64);
    let gigabytes = books.iter().map(|b| b.bytes).sum::<u64>() as f64 / 1e9;
    let periods: Vec<(&str, &str)> = PERIODS.iter().map(|(_, name)| (*name, *name)).collect();
    // the most represented authors, by surname; ties stay in catalog order
    let mut top = authors.clone();
    top.sort_by_key(|a| std::cmp::Reverse(per_author[a]));
    let top: Vec<String> = top.iter().take(TOP_AUTHORS).map(|a| format!("{} ({})", a.split(',').next().unwrap_or(a), per_author[a])).collect();
    vec![
        ("books", commas(books.len() as u64)),
        ("authors", commas(authors.len() as u64)),
        ("gigabytes", format!("{gigabytes:.1}")),
        ("tier1", tier(1)),
        ("tier2", tier(2)),
        ("tier3", tier(3)),
        ("tradition_table", table(books.iter().map(|b| b.tradition.as_str()), &TRADITIONS)),
        ("period_table", table(books.iter().map(|b| b.period.as_str()), &periods)),
        ("form_table", table(books.iter().map(|b| b.form.as_str()), &FORMS)),
        ("top_authors", top.join(", ")),
        ("illustrated", count(&|b| b.illustrated_build)),
        ("life_plus_70", count(&|b| b.public_domain_life_plus_70 == Some(true))),
        ("not_life_plus_70", count(&|b| b.public_domain_life_plus_70 == Some(false))),
    ]
}

/// Fill a template's `{{name}}` placeholders. A placeholder with no value is an error.
pub fn fill(template: &str, values: &[(&str, String)]) -> Result<String> {
    let mut out = String::with_capacity(template.len() + 1024);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let Some(len) = rest[start..].find("}}") else { break };
        let name = &rest[start + 2..start + len];
        let Some((_, value)) = values.iter().find(|(k, _)| *k == name) else { bail!("the README template asks for {{{{{name}}}}}, which is not a known figure") };
        out.push_str(&rest[..start]);
        out.push_str(value);
        rest = &rest[start + len + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The paragraphs of the front page and the About page that depend on which repository this is.
/// Each may itself use the `{{figures}}`.
#[derive(Debug, Clone)]
pub struct Front {
    pub title: String,
    /// The opening paragraph of the README.
    pub about: String,
    /// owner/name on GitHub.
    pub repository: String,
    pub collections: usize,
    /// The README's short paragraph on rights.
    pub rights: String,
    /// The About page's section on copyright.
    pub copyright: String,
    /// A sentence saying where the curators' picks are kept, or nothing.
    pub curation: String,
    /// A sentence pointing at the list of known gaps, or nothing.
    pub gaps: String,
    /// The pack kinds published as releases: `collections`, `collections-designed`, `collections-original`.
    pub packs: Vec<String>,
}

const PACKS: [(&str, &str, &str); 3] = [
    ("collections", "As Project Gutenberg published the books", "dickens-essentials.zip"),
    ("collections-designed", "Designed: Standard Ebooks covers, a painting with the title set over it, where they exist", "dickens-essentials-designed.zip"),
    ("collections-original", "Period: the scan in the EPUB, else an early edition's binding or title page", "dickens-essentials-original.zip"),
];

impl Front {
    /// The source library itself, as found under `root`.
    pub fn of_library(root: &Path) -> Front {
        let json = |rel: &str| -> Value { std::fs::read_to_string(root.join(rel)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null) };
        let packs = json("packs.json");
        let kinds = match packs["kinds"].as_array() {
            Some(list) => list.iter().filter_map(|k| k.as_str().map(String::from)).collect(),
            None => PACKS.iter().map(|(k, _, _)| k.to_string()).collect(),
        };
        Front {
            title: "Gutenberg Library".into(),
            about: "English-language literature from *Beowulf* to 1930 as Project Gutenberg EPUBs. All of Dickens. The major American writers complete. The British and Irish and wider Anglophone books still read or taught or alluded to. The classics of other languages in English translation. One edition per work: complete and readable.".into(),
            repository: packs["repository"].as_str().unwrap_or("OWNER/NAME").to_string(),
            collections: json("collections/collections.json")["collections"].as_array().map(|c| c.len()).unwrap_or(0),
            rights: "Every book: public domain in the United States. {{not_life_plus_70}} by authors dead after 1955 and possibly still in copyright under life-plus-70 terms; `--worldwide` for the others alone. A guide and not legal advice: [details](docs/ABOUT.md#copyright).".into(),
            copyright: "Every file is in the public domain in the United States, which is the basis on which Project Gutenberg publishes it; that now covers works first published through 1930. Elsewhere the rule is usually the author's life plus 70 years, and some writers here died too recently for that (Hemingway, Faulkner, Christie, Wodehouse, Eliot, Maugham, among others). `public_domain_life_plus_70` is `true` for the {{life_plus_70}} books whose every catalogued creator died in or before 1955, `false` for {{not_life_plus_70}}, and `null` where Gutenberg records no death date. The `--worldwide` filter keeps only the books marked `true`. Treat it as a guide, not legal advice: it does not know about translators, editors or illustrators Gutenberg left uncatalogued, and a few countries protect works for longer than 70 years.".into(),
            curation: " The per-domain picks, with notes on editions, are in [`curation/`](../curation/).".into(),
            gaps: " [GAPS.md](../GAPS.md) lists them.".into(),
            packs: kinds,
        }
    }
}

fn values(books: &[Book], front: &Front) -> Result<Vec<(&'static str, String)>> {
    let mut values = figures(books);
    let rows: Vec<String> = PACKS.iter().filter(|(kind, _, _)| front.packs.iter().any(|k| k == kind))
        .map(|(kind, what, zip)| format!("| {what} | [`{kind}-v1`](https://github.com/{}/releases/tag/{kind}-v1) | `{zip}` |", front.repository)).collect();
    let extra = [
        ("title", front.title.clone()),
        ("about", fill(&front.about, &values)?),
        ("repository", front.repository.clone()),
        ("folder", front.repository.rsplit('/').next().unwrap_or("").to_string()),
        ("collections", commas(front.collections as u64)),
        ("rights", fill(&front.rights, &values)?),
        ("copyright", fill(&front.copyright, &values)?),
        ("curation", front.curation.clone()),
        ("gaps", front.gaps.clone()),
        ("pack_table", rows.join("\n")),
    ];
    values.extend(extra);
    Ok(values)
}

/// `README.md` and `docs/ABOUT.md` for a repository holding these books.
pub fn render(books: &[Book], front: &Front) -> Result<(String, String)> {
    let values = values(books, front)?;
    // the front page is written without commas, figures included
    let plain: Vec<(&str, String)> = values.iter().map(|(k, v)| (*k, if v.chars().all(|c| c.is_ascii_digit() || c == ',') { v.replace(',', "") } else { v.clone() })).collect();
    let rights = fill(&front.rights, &plain)?;
    let plain: Vec<(&str, String)> = plain.into_iter().map(|(k, v)| if k == "rights" { (k, rights.clone()) } else { (k, v) }).collect();
    Ok((fill(FRONT, &plain)?, fill(ABOUT, &values)?))
}

/// Write `README.md` and `docs/ABOUT.md` under `out_root`.
pub fn write_front(out_root: &Path, books: &[Book], front: &Front) -> Result<()> {
    let (readme, about) = render(books, front)?;
    std::fs::create_dir_all(out_root.join("docs"))?;
    for (name, text) in [("README.md", readme), ("docs/ABOUT.md", about)] {
        let path = out_root.join(name);
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Write the source library's own `README.md` and `docs/ABOUT.md` under `out_root`.
pub fn write_readme(out_root: &Path, books: &[Book]) -> Result<()> {
    write_front(out_root, books, &Front::of_library(out_root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_placeholders() {
        let values = [("a", "1".to_string()), ("b", "two".to_string())];
        assert_eq!(fill("x {{a}} {\"json\": {{b}}} {{a}}", &values).unwrap(), "x 1 {\"json\": two} 1");
        assert!(fill("{{missing}}", &values).is_err());
    }

    #[test]
    fn templates_use_only_known_values() {
        let (readme, about) = render(&[], &Front::of_library(Path::new("/nonexistent"))).unwrap();
        assert!(readme.starts_with("# Gutenberg Library\n\n"));
        assert!(readme.contains("https://github.com/OWNER/NAME.git"));
        assert!(!readme.contains("{{") && !about.contains("{{"));
        assert!(!readme.contains(','), "the front page is written without commas");
        assert_eq!(about.matches("/releases/tag/").count(), 3);
    }

    #[test]
    fn tables_follow_the_given_rows() {
        let values = ["Irish", "British", "Irish", "Elsewhere"];
        assert_eq!(table(values.into_iter(), &TRADITIONS), "| British | 1 |\n| Irish | 2 |");
    }
}
