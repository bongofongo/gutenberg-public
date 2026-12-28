//! Combine the per-domain selections in `curation/*.jsonl` into one list, apply the manual
//! corrections in `curation/fixups.json`, and report what looks like a conflict.
use crate::names::fold;
use crate::py;
use anyhow::{bail, Context, Result};
use library_core::pyjson;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

/// One selected book: the JSON object of its line, plus `domain` (the file it came from).
pub type Entry = Map<String, Value>;

/// The outcome of a merge.
#[derive(Debug, Default)]
pub struct Merged {
    /// The selection files read, in order.
    pub files: Vec<PathBuf>,
    /// Selected books, ordered by Project Gutenberg id.
    pub entries: Vec<Entry>,
    /// Number of distinct authors.
    pub authors: usize,
    /// Duplicates, likely double selections and author-name variants, one line each.
    pub problems: Vec<String>,
}

/// Entries by id, in the order the ids were first seen.
#[derive(Default)]
struct Selection {
    order: Vec<i64>,
    by_id: HashMap<i64, Entry>,
}

impl Selection {
    fn insert(&mut self, id: i64, e: Entry) {
        if self.by_id.insert(id, e).is_none() {
            self.order.push(id);
        }
    }
    fn remove(&mut self, id: i64) {
        if self.by_id.remove(&id).is_some() {
            self.order.retain(|x| *x != id);
        }
    }
    fn values(&self) -> impl Iterator<Item = &Entry> {
        self.order.iter().map(|id| &self.by_id[id])
    }
}

/// A text field every entry must have.
fn field<'a>(e: &'a Entry, key: &str) -> Result<&'a str> {
    e.get(key).and_then(Value::as_str).with_context(|| format!("entry {} has no {key}", py::display(e.get("pg_id"))))
}

fn tier(e: &Entry) -> f64 {
    e.get("tier").and_then(Value::as_f64).unwrap_or(3.0)
}

/// The selection files to merge: every `curation/*.jsonl`, or, when `data/done.txt` exists and
/// `all` is not set, only the domains listed there.
pub fn selection_files(curation: &Path, done_list: &Path, all: bool) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(curation)
        .with_context(|| format!("reading {}", curation.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".jsonl") && !n.starts_with('.')))
        .collect();
    files.sort();
    if done_list.exists() && !all {
        let done = std::fs::read_to_string(done_list)?;
        let done: HashSet<&str> = done.split(py::is_space).filter(|w| !w.is_empty()).collect();
        files.retain(|f| done.contains(domain(f).as_str()));
    }
    Ok(files)
}

/// `curation/dickens.jsonl` is the domain `dickens`.
fn domain(file: &Path) -> String {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    name.strip_suffix(".jsonl").unwrap_or(&name).to_string()
}

/// Merge the given selection files and apply the fixups file if there is one.
pub fn merge(files: &[PathBuf], fixups: &Path) -> Result<Merged> {
    let mut sel = Selection::default();
    let mut problems = Vec::new();
    for f in files {
        let dom = domain(f);
        let content = std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
        for (ln, line) in py::lines(&content) {
            let line = py::strip(line);
            if line.is_empty() {
                continue;
            }
            let mut e: Entry = match serde_json::from_str::<Value>(line) {
                Ok(Value::Object(m)) => m,
                Ok(_) => bail!("{dom}:{ln} is not a JSON object"),
                Err(ex) => {
                    problems.push(format!("{dom}:{ln} bad json {ex}"));
                    continue;
                }
            };
            e.insert("domain".to_string(), Value::from(dom.as_str()));
            let Some(id) = py::int(e.get("pg_id")) else {
                problems.push(format!("{dom}:{ln} bad pg_id"));
                continue;
            };
            if let Some(o) = sel.by_id.get(&id) {
                problems.push(format!("DUP id {id}: {} [{}] vs {} [{dom}]", field(o, "title")?, field(o, "domain")?, field(&e, "title")?));
                if tier(&e) < tier(o) {
                    sel.insert(id, e);
                }
                continue;
            }
            sel.insert(id, e);
        }
    }
    if fixups.exists() {
        apply_fixups(&mut sel, fixups)?;
    }

    // The same work in different editions, picked in two domains.
    let mut by_work: Vec<((String, String, String), Vec<&Entry>)> = Vec::new();
    let mut work_index: HashMap<(String, String, String), usize> = HashMap::new();
    for e in sel.values() {
        let volume = e.get("volume").filter(|v| !v.is_null()).map(Value::to_string).unwrap_or_default();
        let key = (fold(field(e, "author_sort")?), fold(field(e, "title")?), volume);
        let i = *work_index.entry(key.clone()).or_insert_with(|| {
            by_work.push((key, Vec::new()));
            by_work.len() - 1
        });
        by_work[i].1.push(e);
    }
    for ((author, title, _), editions) in &by_work {
        if editions.len() > 1 {
            let which: Vec<String> = editions.iter().map(|x| Ok(format!("{}[{}]", py::display(x.get("pg_id")), field(x, "domain")?))).collect::<Result<_>>()?;
            problems.push(format!("SAME WORK {author} / {title}: {}", which.join(", ")));
        }
    }
    // One author under two spellings.
    let mut by_author: Grouped<(String, String)> = Grouped::default();
    for e in sel.values() {
        let sort = field(e, "author_sort")?;
        by_author.add(fold(sort), (sort.to_string(), field(e, "author")?.to_string()));
    }
    for names in by_author.groups.iter().filter(|g| g.len() > 1) {
        let pairs: Vec<String> = names.iter().map(|(sort, name)| format!("({}, {})", py::repr_str(sort), py::repr_str(name))).collect();
        problems.push(format!("AUTHOR VARIANTS: [{}]", pairs.join(", ")));
    }
    // Same surname and initial: possibly one author under two forms.
    let mut by_surname: Grouped<String> = Grouped::default();
    for e in sel.values() {
        let sort = field(e, "author_sort")?;
        let folded = fold(sort);
        let mut parts = folded.split(' ').filter(|p| !p.is_empty());
        if let Some(surname) = parts.next() {
            let initial = parts.next().and_then(|p| p.chars().next()).map(String::from).unwrap_or_default();
            by_surname.add(format!("{surname}\u{0}{initial}"), sort.to_string());
        }
    }
    for names in by_surname.groups.iter().filter(|g| g.len() > 1) {
        let quoted: Vec<String> = names.iter().map(|n| py::repr_str(n)).collect();
        problems.push(format!("CHECK AUTHORS: [{}]", quoted.join(", ")));
    }

    let authors = by_author.groups.len();
    let mut ids = sel.order.clone();
    ids.sort();
    let mut by_id = sel.by_id;
    let entries = ids.iter().map(|id| by_id.remove(id).expect("every id has an entry")).collect();
    Ok(Merged { files: files.to_vec(), entries, authors, problems })
}

/// Sets of values under keys, the keys kept in the order they first appeared.
struct Grouped<T> {
    index: HashMap<String, usize>,
    groups: Vec<BTreeSet<T>>,
}

impl<T> Default for Grouped<T> {
    fn default() -> Self {
        Grouped { index: HashMap::new(), groups: Vec::new() }
    }
}

impl<T: Ord> Grouped<T> {
    fn add(&mut self, key: String, value: T) {
        let i = *self.index.entry(key).or_insert_with(|| {
            self.groups.push(BTreeSet::new());
            self.groups.len() - 1
        });
        self.groups[i].insert(value);
    }
}

/// `drop`: ids to leave out. `rename_author`: `{"old sort name": ["new sort name", "new name"]}`.
/// `set`: per-book overrides, `{"id": {field: value}}`.
fn apply_fixups(sel: &mut Selection, path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let fx: Value = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
    for id in fx.get("drop").and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = py::int(Some(id)) {
            sel.remove(id);
        }
    }
    if let Some(renames) = fx.get("rename_author").and_then(Value::as_object) {
        for id in sel.order.clone() {
            let e = sel.by_id.get_mut(&id).expect("every id has an entry");
            let Some(to) = renames.get(field(e, "author_sort")?) else { continue };
            let (Some(sort), Some(name), 2) = (to.get(0), to.get(1), to.as_array().map_or(0, Vec::len)) else {
                bail!("{}: rename_author needs [sort name, name] pairs", path.display())
            };
            e.insert("author_sort".to_string(), sort.clone());
            e.insert("author".to_string(), name.clone());
        }
    }
    for (id, update) in fx.get("set").and_then(Value::as_object).into_iter().flatten() {
        let id: i64 = id.trim().parse().with_context(|| format!("{}: set: {id:?} is not a book id", path.display()))?;
        let Some(update) = update.as_object() else { bail!("{}: set: the override for {id} must be an object", path.display()) };
        if let Some(e) = sel.by_id.get_mut(&id) {
            for (k, v) in update {
                e.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(())
}

/// Write the merged list where the later steps read it: one value per line, non-ASCII kept.
pub fn write_merged(path: &Path, entries: &[Entry]) -> Result<()> {
    let value = Value::Array(entries.iter().cloned().map(Value::Object).collect());
    std::fs::write(path, pyjson::dumps(&value, Some(0), false)).with_context(|| format!("writing {}", path.display()))
}

/// Read the merged list back.
pub fn read_merged(path: &Path) -> Result<Vec<Entry>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {} (run `merge` first)", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))
}

/// Merge `root/curation` into `data/merged.json` and print a summary line and the problems.
pub fn run(root: &Path, data: &Path, all: bool, out: &mut dyn Write) -> Result<Merged> {
    let files = selection_files(&root.join("curation"), &data.join("done.txt"), all)?;
    let merged = merge(&files, &root.join("curation").join("fixups.json"))?;
    write_merged(&data.join("merged.json"), &merged.entries)?;
    writeln!(out, "{} files, {} entries, {} authors", merged.files.len(), merged.entries.len(), merged.authors)?;
    for p in &merged.problems {
        writeln!(out, "{p}")?;
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(v: Value) -> Entry {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn selection_keeps_first_seen_order() {
        let mut s = Selection::default();
        s.insert(5, entry(json!({"t": "a"})));
        s.insert(2, entry(json!({"t": "b"})));
        s.insert(5, entry(json!({"t": "c"})));
        s.insert(9, entry(json!({"t": "d"})));
        s.remove(2);
        let seen: Vec<&str> = s.values().map(|e| e["t"].as_str().unwrap()).collect();
        assert_eq!(seen, ["c", "d"]);
    }

    #[test]
    fn merges_reports_and_fixes() {
        let dir = std::env::temp_dir().join(format!("librarian-catalog-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jsonl");
        let b = dir.join("b.jsonl");
        std::fs::write(&a, concat!(
            "{\"pg_id\": 30, \"author\": \"Charlotte Brontë\", \"author_sort\": \"Brontë, Charlotte\", \"title\": \"Jane Eyre\", \"tier\": 2}\n",
            "\n",
            "{\"pg_id\": 10, \"author\": \"W. Napier\", \"author_sort\": \"Napier, W.\", \"title\": \"War\", \"tier\": 1, \"volume\": 1}\n",
            "not json\n",
            "{\"pg_id\": \"x\", \"title\": \"No id\"}\n",
        )).unwrap();
        std::fs::write(&b, concat!(
            "{\"pg_id\": 30, \"author\": \"C. Bronte\", \"author_sort\": \"Bronte, Charlotte\", \"title\": \"Jane Eyre!\", \"tier\": 1}\r\n",
            "{\"pg_id\": 31, \"author\": \"C. Bronte\", \"author_sort\": \"Bronte, Charlotte\", \"title\": \"Jane Eyre\", \"tier\": 3}\n",
            "{\"pg_id\": 40, \"author\": \"Gone\", \"author_sort\": \"Gone\", \"title\": \"Dropped\", \"tier\": 3}\n",
        )).unwrap();
        let fx = dir.join("fixups.json");
        std::fs::write(&fx, r#"{"drop": [40, 999], "rename_author": {"Napier, W.": ["Napier, William", "William Napier"]}, "set": {"31": {"tier": 2, "images": false}}}"#).unwrap();

        let m = merge(&[a, b], &fx).unwrap();
        let ids: Vec<i64> = m.entries.iter().map(|e| e["pg_id"].as_i64().unwrap()).collect();
        assert_eq!(ids, [10, 30, 31]);
        assert_eq!(m.entries[0]["author"], "William Napier");
        assert_eq!(m.entries[1]["domain"], "b", "the higher tier of a duplicate wins");
        let keys: Vec<&String> = m.entries[2].keys().collect();
        assert_eq!(keys, ["pg_id", "author", "author_sort", "title", "tier", "domain", "images"]);
        assert_eq!(m.authors, 2);
        assert_eq!(m.problems[0], format!("a:4 bad json {}", serde_json::from_str::<Value>("not json").unwrap_err()));
        assert_eq!(&m.problems[1..], [
            "a:5 bad pg_id",
            "DUP id 30: Jane Eyre [a] vs Jane Eyre! [b]",
            "SAME WORK bronte charlotte / jane eyre: 30[b], 31[b]",
        ]);
        std::fs::remove_file(dir.join("a.jsonl")).unwrap();
        std::fs::remove_file(dir.join("b.jsonl")).unwrap();
        std::fs::remove_file(&fx).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
