//! The human-readable indexes: `INDEX.md` (every author), `indexes/authors/` (every book, by
//! letter), `indexes/by-period/`, `indexes/by-form/`, `indexes/by-tradition/` and
//! `indexes/essentials.md`.
use crate::build::{period, PERIODS};
use crate::names::{safe_title, slug, sort_key};
use crate::py::quote;
use anyhow::{Context, Result};
use library_core::Book;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// Forms, in the order the form index lists them, with their headings.
pub const FORM_NAMES: [(&str, &str); 11] = [
    ("novel", "Novels"),
    ("stories", "Short Stories & Tales"),
    ("poetry", "Poetry"),
    ("drama", "Drama"),
    ("essays", "Essays"),
    ("nonfiction", "Non-fiction (history, philosophy, criticism, science, travel)"),
    ("life-writing", "Life-writing (memoirs, letters, diaries, biography)"),
    ("children", "Children's Books"),
    ("anthology", "Anthologies"),
    ("collected-works", "Collected Works"),
    ("scripture", "Scripture & Liturgy"),
];

/// National traditions, in the order the indexes list them, with their headings.
pub const TRADITION_NAMES: [(&str, &str); 5] = [
    ("British", "British"),
    ("American", "American"),
    ("Irish", "Irish"),
    ("Other", "Other Anglophone (Canada, Australia, NZ, India, Africa, Caribbean)"),
    ("World", "World literature: translations into English, and Greek texts"),
];

const LEGEND: &str = "★ marks the core canon (tier 1). Years are first publication.";
/// A group with more books than this gets one page per national tradition.
const SPLIT: usize = 1500;

fn volume(b: &Book) -> u32 {
    b.volume.unwrap_or(0)
}

/// `- [Title, vol. 2](link) (1861) ★ — note`, optionally led by the author's name.
fn item(b: &Book, up: &str, with_author: bool) -> String {
    let title = if volume(b) != 0 { format!("{}, vol. {}", b.title, volume(b)) } else { b.title.clone() };
    let star = if b.tier == 1 { " ★" } else { "" };
    let author = if with_author { format!("{} — ", b.author) } else { String::new() };
    let note = if b.note.is_empty() { String::new() } else { format!(" — {}", b.note) };
    format!("- {author}[{title}]({up}{}) ({}){star}{note}", quote(&b.path), b.when())
}

/// A list in reading order: by year, then title, then volume.
fn in_order<'a>(books: &[&'a Book]) -> Vec<&'a Book> {
    let mut sorted = books.to_vec();
    sorted.sort_by_cached_key(|b| (b.year, sort_key(&b.title), volume(b)));
    sorted
}

/// Books under a key, the keys kept in the order they first appear.
struct Groups<'a> {
    keys: Vec<&'a str>,
    books: HashMap<&'a str, Vec<&'a Book>>,
}

impl<'a> Groups<'a> {
    fn by_author(books: impl IntoIterator<Item = &'a Book>) -> Self {
        let mut g = Groups { keys: Vec::new(), books: HashMap::new() };
        for b in books {
            let list = g.books.entry(b.author_sort.as_str()).or_default();
            if list.is_empty() {
                g.keys.push(b.author_sort.as_str());
            }
            list.push(b);
        }
        g
    }
    fn of(&self, author: &str) -> &[&'a Book] {
        &self.books[author]
    }
    fn earliest(&self, author: &str) -> i32 {
        self.of(author).iter().map(|b| b.year).min().unwrap_or(0)
    }
    fn count(&self) -> usize {
        self.books.values().map(Vec::len).sum()
    }
    /// Authors alphabetically.
    fn alphabetical(&self) -> Vec<&'a str> {
        let mut keys = self.keys.clone();
        keys.sort_by_cached_key(|a| sort_key(a));
        keys
    }
    /// Authors by their earliest book here, then alphabetically.
    fn chronological(&self) -> Vec<&'a str> {
        let mut keys = self.keys.clone();
        keys.sort_by_cached_key(|a| (self.earliest(a), sort_key(a)));
        keys
    }
}

/// The whole library by author, with what the author lines need.
struct Authors<'a>(Groups<'a>);

impl Authors<'_> {
    fn dates(&self, author: &str) -> Option<&str> {
        self.0.of(author).iter().find_map(|b| b.author_dates.as_deref().filter(|d| !d.is_empty()))
    }
    fn dated(&self, author: &str) -> String {
        self.dates(author).map(|d| format!(" ({d})")).unwrap_or_default()
    }
    /// `- [Dickens, Charles](folder) (1812–1870) — 90 books, 21 ★`
    fn line(&self, author: &str, up: &str) -> String {
        let books = self.0.of(author);
        let folder = books[0].path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let core = books.iter().filter(|b| b.tier == 1).count();
        let stars = if core > 0 { format!(", {core} ★") } else { String::new() };
        format!("- [{author}]({up}{}){} — {} book{}{stars}", quote(folder), self.dated(author), books.len(), if books.len() == 1 { "" } else { "s" })
    }
}

fn initial(author: &str) -> char {
    safe_title(author).chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or('U')
}

/// Books grouped by author under bold names; authors alphabetical, or by earliest book.
fn section(books: &[&Book], up: &str, chronological: bool) -> Vec<String> {
    let groups = Groups::by_author(books.iter().copied());
    let authors = if chronological { groups.chronological() } else { groups.alphabetical() };
    let mut out = Vec::new();
    for a in authors {
        out.push(format!("**{a}**"));
        out.push(String::new());
        out.extend(in_order(groups.of(a)).into_iter().map(|b| item(b, up, false)));
        out.push(String::new());
    }
    out
}

/// Writes pages under one root, creating folders as needed. Lines are joined by `\n`.
struct Pages<'a> {
    root: &'a Path,
}

impl Pages<'_> {
    fn write(&self, rel: &str, lines: &[String]) -> Result<()> {
        let path = self.root.join(rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        std::fs::write(&path, lines.join("\n") + "\n").with_context(|| format!("writing {}", path.display()))
    }

    /// One page per group and a README listing them; a big group is split into one page per
    /// national tradition.
    fn grouped<'b>(&self, books: &'b [Book], folder: &str, title: &str, intro: &str, key: impl Fn(&'b Book) -> &'b str, order: &[&str], chronological: bool) -> Result<()> {
        let mut readme = vec![format!("# {title}"), String::new(), intro.to_string(), String::new()];
        for group in order {
            let members: Vec<&Book> = books.iter().filter(|b| key(b) == *group).collect();
            if members.is_empty() {
                continue;
            }
            let page = |heading: String, list: &[&Book]| {
                let mut lines = vec![heading, String::new(), format!("{} books. {LEGEND}", list.len()), String::new()];
                lines.extend(section(list, "../../", chronological));
                lines
            };
            if members.len() <= SPLIT {
                let file = format!("{}.md", slug(group));
                self.write(&format!("indexes/{folder}/{file}"), &page(format!("# {group}"), &members))?;
                readme.push(format!("- [{group}]({file}) — {} books", members.len()));
            } else {
                readme.push(format!("- {group} — {} books", members.len()));
                for (tradition, name) in TRADITION_NAMES {
                    let part: Vec<&Book> = members.iter().copied().filter(|b| b.tradition == tradition).collect();
                    if part.is_empty() {
                        continue;
                    }
                    let file = format!("{}-{}.md", slug(group), tradition.to_lowercase());
                    self.write(&format!("indexes/{folder}/{file}"), &page(format!("# {group} — {name}"), &part))?;
                    readme.push(format!("  - [{name}]({file}) — {}", part.len()));
                }
            }
        }
        self.write(&format!("indexes/{folder}/README.md"), &readme)
    }
}

/// The heading a form is listed under.
fn form_name(form: &str) -> Result<&'static str> {
    FORM_NAMES.iter().find(|(key, _)| *key == form).map(|(_, name)| *name).with_context(|| format!("unknown form {form:?}"))
}

/// Write `INDEX.md` and a fresh `indexes/` folder under `out_root` for these books, which are
/// taken in the order given (catalog order). Any existing `indexes/` there is replaced.
pub fn write_indexes(out_root: &Path, books: &[Book]) -> Result<()> {
    for b in books {
        form_name(&b.form).with_context(|| format!("book {}", b.id))?;
    }
    let dir = out_root.join("indexes");
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("replacing {}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let pages = Pages { root: out_root };
    let by_author = Authors(Groups::by_author(books));
    let authors = by_author.0.alphabetical();

    // INDEX.md: one line per author; indexes/authors/<letter>.md: every book
    let letters: BTreeSet<char> = authors.iter().map(|a| initial(a)).collect();
    let jump: Vec<String> = letters.iter().map(|c| format!("[{c}](#{})", c.to_lowercase())).collect();
    let mut index = vec![
        "# Index of authors".to_string(),
        String::new(),
        format!(
            "{} books by {} authors. Each author links to their folder; the letter headings link to a full list of that letter's books. {LEGEND}",
            books.len(),
            authors.len()
        ),
        String::new(),
        "Other ways in: [the essentials](indexes/essentials.md) · [by period](indexes/by-period/README.md) · [by form](indexes/by-form/README.md) · [by national tradition](indexes/by-tradition/README.md)".to_string(),
        String::new(),
        jump.join(" · "),
        String::new(),
    ];
    for &c in &letters {
        index.push(format!("## [{c}](indexes/authors/{c}.md)"));
        index.push(String::new());
        let mut page = vec![format!("# Authors: {c}"), String::new(), LEGEND.to_string(), String::new()];
        for a in authors.iter().filter(|a| initial(a) == c) {
            index.push(by_author.line(a, ""));
            page.push(format!("## {a}{}", by_author.dated(a)));
            page.push(String::new());
            page.extend(in_order(by_author.0.of(a)).into_iter().map(|b| item(b, "../../", false)));
            page.push(String::new());
        }
        index.push(String::new());
        pages.write(&format!("indexes/authors/{c}.md"), &page)?;
    }
    pages.write("INDEX.md", &index)?;

    let period_names: Vec<&str> = PERIODS.iter().map(|(_, name)| *name).collect();
    pages.grouped(
        books,
        "by-period",
        "Index by period",
        "Books grouped by the period in which they were first published. Within a page, authors appear in order of their earliest book.",
        |b| b.period.as_str(),
        &period_names,
        true,
    )?;
    let form_names: Vec<&str> = FORM_NAMES.iter().map(|(_, name)| *name).collect();
    pages.grouped(
        books,
        "by-form",
        "Index by form",
        "Books grouped by literary form, then alphabetically by author.",
        |b| form_name(&b.form).unwrap_or(""),
        &form_names,
        false,
    )?;

    // by tradition: one line per author, in order of their earliest book
    let mut readme = vec![
        "# Index by national tradition".to_string(),
        String::new(),
        "Authors grouped by national tradition, in order of their earliest book here. Each links to the author's folder.".to_string(),
        String::new(),
    ];
    for (tradition, name) in TRADITION_NAMES {
        let here = Groups::by_author(books.iter().filter(|b| b.tradition == tradition));
        if here.keys.is_empty() {
            continue;
        }
        let file = format!("{}.md", tradition.to_lowercase());
        readme.push(format!("- [{name}]({file}) — {} authors, {} books", here.keys.len(), here.count()));
        let mut page = vec![
            format!("# {name} authors"),
            String::new(),
            format!("{} authors, {} books, in order of each author's earliest book. ★ counts are core-canon titles.", here.keys.len(), here.count()),
            String::new(),
        ];
        let mut current = None;
        for a in here.chronological() {
            let p = period(here.earliest(a));
            if current != Some(p) {
                page.extend([String::new(), format!("## {p}"), String::new()]);
                current = Some(p);
            }
            page.push(by_author.line(a, "../../"));
        }
        pages.write(&format!("indexes/by-tradition/{file}"), &page)?;
    }
    pages.write("indexes/by-tradition/README.md", &readme)?;

    let mut essentials = vec![
        "# The essentials".to_string(),
        String::new(),
        "The core canon (tier 1) in chronological order: the books everyone means by \"the classics\".".to_string(),
        String::new(),
    ];
    let mut core: Vec<&Book> = books.iter().filter(|b| b.tier == 1).collect();
    core.sort_by_cached_key(|b| (b.year, sort_key(&b.author_sort), sort_key(&b.title), volume(b)));
    for name in period_names {
        let of_period: Vec<&&Book> = core.iter().filter(|b| b.period == name).collect();
        if !of_period.is_empty() {
            essentials.push(format!("## {name}"));
            essentials.push(String::new());
            essentials.extend(of_period.into_iter().map(|b| item(b, "../", true)));
            essentials.push(String::new());
        }
    }
    pages.write("indexes/essentials.md", &essentials)
}
