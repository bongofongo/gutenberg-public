//! Collections, filters, and how a selection of them resolves to books.
//!
//! A collection is one line of `collections/*.jsonl`:
//! `{"slug", "group", "title", "description", "books": [[id, "note"], [id, "note", "single"], ...]}`.
//! A book that is one volume of a set brings the whole set with it unless marked `"single"`.
use crate::model::{Book, Library};
use crate::{bail, Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: u32,
    pub note: String,
    /// Take this volume only, not the rest of its set.
    pub single: bool,
}
impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let v = Value::deserialize(d)?;
        let id = |x: &Value| x.as_u64().map(|n| n as u32).ok_or_else(|| D::Error::custom("a book entry must start with its id"));
        match &v {
            Value::Array(a) if !a.is_empty() => Ok(Item {
                id: id(&a[0])?,
                note: a.get(1).and_then(|n| n.as_str()).unwrap_or("").to_string(),
                single: a.get(2).and_then(|n| n.as_str()) == Some("single"),
            }),
            other => Ok(Item { id: id(other)?, note: String::new(), single: false }),
        }
    }
}
impl Serialize for Item {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut a = vec![Value::from(self.id), Value::from(self.note.clone())];
        if self.single { a.push(Value::from("single")); }
        a.serialize(s)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Collection {
    pub slug: String,
    pub group: String,
    pub title: String,
    pub description: String,
    pub books: Vec<Item>,
}
impl Collection {
    pub fn note(&self, id: u32) -> Option<&str> {
        self.books.iter().find(|i| i.id == id).map(|i| i.note.as_str()).filter(|n| !n.is_empty())
    }
}

/// The file personal lists (`library my ...`) are kept in.
pub const MINE: &str = "collections/mine.jsonl";
pub const MINE_GROUP: &str = "Mine";

/// Every collection, in file order.
#[derive(Debug, Default)]
pub struct Collections {
    pub all: Vec<Collection>,
    index: HashMap<String, usize>,
}
impl Collections {
    pub fn load(lib: &Library) -> Result<Self> {
        let dir = lib.path("collections");
        let mut files: Vec<_> = match std::fs::read_dir(&dir) {
            Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        let mut c = Collections::default();
        for f in files {
            let text = std::fs::read_to_string(&f)?;
            for (n, line) in text.lines().enumerate() {
                if line.trim().is_empty() { continue; }
                let col: Collection = serde_json::from_str(line).with_context(|| format!("{} line {}", f.display(), n + 1))?;
                c.insert(col);
            }
        }
        Ok(c)
    }
    pub fn insert(&mut self, col: Collection) {
        match self.index.get(&col.slug) {
            Some(&i) => self.all[i] = col,
            None => { self.index.insert(col.slug.clone(), self.all.len()); self.all.push(col); }
        }
    }
    pub fn get(&self, slug: &str) -> Option<&Collection> { self.index.get(slug).map(|&i| &self.all[i]) }
    pub fn len(&self) -> usize { self.all.len() }
    pub fn is_empty(&self) -> bool { self.all.is_empty() }

    /// A collection by exact slug, or by any unambiguous part of it (start of the slug first).
    pub fn find(&self, name: &str) -> Result<&Collection> {
        if let Some(c) = self.get(name) { return Ok(c); }
        let mut hits: Vec<&Collection> = self.all.iter().filter(|c| c.slug.starts_with(name)).collect();
        if hits.is_empty() { hits = self.all.iter().filter(|c| c.slug.contains(name)).collect(); }
        match hits.len() {
            1 => Ok(hits[0]),
            0 => bail!("No collection matches \"{name}\". Try: library list"),
            n => {
                let mut s: Vec<&str> = hits.iter().map(|c| c.slug.as_str()).collect();
                s.sort();
                bail!("\"{}\" matches several collections: {}{}", name, s[..n.min(12)].join(", "), if n > 12 { " ..." } else { "" })
            }
        }
    }
    /// The order `library list` shows them in: themed groups first, then authors by slug.
    pub fn listed(&self) -> Vec<&Collection> {
        let mut v: Vec<(usize, &Collection)> = self.all.iter().enumerate().collect();
        v.sort_by(|(i, a), (j, b)| {
            let (aa, ba) = (a.group == "Authors", b.group == "Authors");
            aa.cmp(&ba).then_with(|| a.group.cmp(&b.group)).then_with(|| if aa { a.slug.cmp(&b.slug) } else { i.cmp(j) })
        });
        v.into_iter().map(|(_, c)| c).collect()
    }
}

/// Conditions on the catalog; all that are set must hold.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    #[serde(default, skip_serializing_if = "Option::is_none")] pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub form: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub tradition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub id: Option<String>,
    /// Only books whose every catalogued creator died in or before 1955 (public domain under life-plus-70 terms).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub worldwide: bool,
}
impl Filter {
    pub fn is_empty(&self) -> bool { *self == Filter::default() }
    fn fields(&self) -> [(&'static str, &Option<String>); 8] {
        [("author", &self.author), ("title", &self.title), ("tier", &self.tier), ("form", &self.form),
         ("tradition", &self.tradition), ("from", &self.from), ("until", &self.until), ("id", &self.id)]
    }
    /// Numbers that must be numbers are checked here, so a typo is an error and not an empty result.
    pub fn check(&self) -> Result<()> {
        for (k, v) in [("--tier", &self.tier), ("--from", &self.from), ("--until", &self.until)] {
            if let Some(v) = v { v.trim().parse::<i32>().with_context(|| format!("{k} needs a number, not \"{v}\""))?; }
        }
        Ok(())
    }
    pub fn matches(&self, b: &Book) -> bool {
        let num = |s: &Option<String>| s.as_ref().and_then(|v| v.trim().parse::<i32>().ok());
        if let Some(a) = &self.author {
            if !format!("{} {}", b.author_sort, b.author).to_lowercase().contains(&a.to_lowercase()) { return false; }
        }
        if let Some(t) = &self.title { if !b.title.to_lowercase().contains(&t.to_lowercase()) { return false; } }
        if let Some(t) = num(&self.tier) { if b.tier as i32 > t { return false; } }
        if let Some(f) = &self.form { if b.form != f.to_lowercase() { return false; } }
        if let Some(t) = &self.tradition { if b.tradition.to_lowercase() != t.to_lowercase() { return false; } }
        if let Some(y) = num(&self.from) { if b.year < y { return false; } }
        if let Some(y) = num(&self.until) { if b.year > y { return false; } }
        if let Some(ids) = &self.id { if !ids.split(',').any(|x| x.trim() == b.id.to_string()) { return false; } }
        if self.worldwide && !b.worldwide() { return false; }
        true
    }
    /// `--author "Austen, Jane" --tier 1`
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = self.fields().iter().filter_map(|(k, v)| v.as_ref().map(|v| {
            if v.contains(' ') { format!("--{k} {}", Value::from(v.as_str())) } else { format!("--{k} {v}") }
        })).collect();
        if self.worldwide { parts.push("--worldwide".into()); }
        parts.join(" ")
    }
}

/// One thing a person asked for: a collection by slug, or a filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Selector {
    Name(String),
    Filter(Filter),
}
impl Selector {
    pub fn describe(&self) -> String {
        match self { Selector::Name(s) => s.clone(), Selector::Filter(f) => f.describe() }
    }
}

/// Turns selectors into books. Build once per catalog.
pub struct Resolver<'a> {
    pub books: &'a [Book],
    by_id: HashMap<u32, &'a Book>,
    volumes: HashMap<(&'a str, &'a str), Vec<&'a Book>>,
}
impl<'a> Resolver<'a> {
    pub fn new(books: &'a [Book]) -> Self {
        let by_id = books.iter().map(|b| (b.id, b)).collect();
        let mut volumes: HashMap<(&str, &str), Vec<&Book>> = HashMap::new();
        for b in books.iter().filter(|b| b.volume.is_some()) {
            volumes.entry((b.author_sort.as_str(), b.title.as_str())).or_default().push(b);
        }
        for v in volumes.values_mut() { v.sort_by_key(|b| b.volume); }
        Resolver { books, by_id, volumes }
    }
    pub fn book(&self, id: u32) -> Option<&'a Book> { self.by_id.get(&id).copied() }

    /// The books of a collection, in its order, sets expanded.
    pub fn collection(&self, c: &Collection) -> Vec<&'a Book> {
        let (mut seen, mut out) = (HashSet::new(), Vec::new());
        for item in &c.books {
            let Some(b) = self.book(item.id) else { continue };
            let set = if b.volume.is_some() && !item.single { self.volumes.get(&(b.author_sort.as_str(), b.title.as_str())) } else { None };
            for x in set.map(|v| v.as_slice()).unwrap_or(&[b]) {
                if seen.insert(x.id) { out.push(*x); }
            }
        }
        out
    }
    pub fn filter(&self, f: &Filter) -> Vec<&'a Book> { self.books.iter().filter(|b| f.matches(b)).collect() }

    pub fn one(&self, s: &Selector, cols: &Collections) -> Result<Vec<&'a Book>> {
        match s {
            Selector::Name(n) => Ok(self.collection(cols.get(n).with_context(|| format!("there is no collection called {n}"))?)),
            Selector::Filter(f) => Ok(self.filter(f)),
        }
    }
    /// Ordered and without duplicates.
    pub fn resolve(&self, sel: &[Selector], cols: &Collections) -> Result<Vec<&'a Book>> {
        let (mut seen, mut out) = (HashSet::new(), Vec::new());
        for s in sel {
            for b in self.one(s, cols)? {
                if seen.insert(b.id) { out.push(b); }
            }
        }
        Ok(out)
    }
}
