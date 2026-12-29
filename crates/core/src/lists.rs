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

/// One thing a person asked for: a collection by slug, the books of one that match a filter, a filter,
/// or any of these without the books of some other collections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Selector {
    Name(String),
    /// What is left out belongs to this one selection, so a folder can be given `a --except b` and,
    /// later, `b` itself. This and `Within` come before `Filter`, which reads any object, ignoring
    /// keys it does not know.
    Except { take: Box<Selector>, except: Vec<String> },
    Within { collection: String, #[serde(flatten)] filter: Filter },
    Filter(Filter),
}
impl Selector {
    /// Collections by slug and a filter, as given together: the books of any of the collections that
    /// also match the filter; without collections, every book that matches.
    pub fn combine(slugs: Vec<String>, filter: Filter) -> Vec<Selector> {
        if filter.is_empty() { return slugs.into_iter().map(Selector::Name).collect(); }
        if slugs.is_empty() { return vec![Selector::Filter(filter)]; }
        slugs.into_iter().map(|collection| Selector::Within { collection, filter: filter.clone() }).collect()
    }
    /// The same selections, each without the books of these collections (by slug).
    pub fn without(sel: Vec<Selector>, mut except: Vec<String>) -> Vec<Selector> {
        if except.is_empty() { return sel; }
        except.sort();
        except.dedup();
        sel.into_iter().map(|s| Selector::Except { take: Box::new(s), except: except.clone() }).collect()
    }
    /// The collection this takes books from, if any.
    pub fn collection(&self) -> Option<&str> {
        match self {
            Selector::Name(s) | Selector::Within { collection: s, .. } => Some(s),
            Selector::Except { take, .. } => take.collection(),
            Selector::Filter(_) => None,
        }
    }
    pub fn describe(&self) -> String {
        match self {
            Selector::Name(s) => s.clone(),
            Selector::Within { collection, filter } => format!("{collection} {}", filter.describe()),
            Selector::Except { take, except } => format!("{} --except {}", take.describe(), except.join(",")),
            Selector::Filter(f) => f.describe(),
        }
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
        let named = |n: &str| cols.get(n).map(|c| self.collection(c)).with_context(|| format!("there is no collection called {n}"));
        match s {
            Selector::Name(n) => named(n),
            Selector::Within { collection, filter } => Ok(named(collection)?.into_iter().filter(|b| filter.matches(b)).collect()),
            Selector::Except { take, except } => {
                let mut out = HashSet::new();
                for n in except { out.extend(named(n)?.iter().map(|b| b.id)); }
                Ok(self.one(take, cols)?.into_iter().filter(|b| !out.contains(&b.id)).collect())
            }
            Selector::Filter(f) => Ok(self.filter(f)),
        }
    }
    /// How many books `Except` keeps out of a selection: those nothing else in it asks for.
    pub fn left_out(&self, sel: &[Selector], cols: &Collections) -> Result<usize> {
        let whole: Vec<Selector> = sel.iter().map(|s| match s { Selector::Except { take, .. } => (**take).clone(), s => s.clone() }).collect();
        Ok(self.resolve(&whole, cols)?.len() - self.resolve(sel, cols)?.len())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn book(id: u32, author: &str, tier: u8, volume: Option<u32>) -> Book {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": if volume.is_some() { "Set".to_string() } else { format!("Book {id}") }, "author": author, "author_sort": author, "author_dates": null,
            "year": 1800 + id, "form": "novel", "tradition": "British", "period": "", "tier": tier, "volume": volume, "note": "", "language": "en",
            "path": format!("books/X/{author}/{id}.epub"), "bytes": 1, "sha256": "", "illustrated_build": false, "epub_version": 3, "source_url": "",
            "gutenberg_page": "", "gutenberg_title": "", "public_domain_life_plus_70": id != 2, "fetched": null})).unwrap()
    }
    fn shelf() -> (Vec<Book>, Collections) {
        let books = vec![book(1, "Ann", 1, None), book(2, "Ann", 2, None), book(3, "Bob", 1, None), book(4, "Bob", 3, None), book(5, "Cy", 1, Some(1)), book(6, "Cy", 2, Some(2))];
        let mut cols = Collections::default();
        for (slug, ids) in [("ann", vec![2, 1]), ("bob", vec![3, 4]), ("both", vec![1, 3]), ("set", vec![5])] {
            cols.insert(Collection { slug: slug.into(), group: "G".into(), title: slug.into(), description: String::new(), books: ids.into_iter().map(|id| Item { id, note: String::new(), single: false }).collect() });
        }
        (books, cols)
    }
    fn tier(n: u8) -> Filter { Filter { tier: Some(n.to_string()), ..Default::default() } }
    fn ids(slugs: &[&str], f: Filter) -> Vec<u32> {
        let (books, cols) = shelf();
        let sel = Selector::combine(slugs.iter().map(|s| s.to_string()).collect(), f);
        Resolver::new(&books).resolve(&sel, &cols).unwrap().iter().map(|b| b.id).collect()
    }

    #[test]
    fn a_filter_narrows_the_collections_named() {
        assert_eq!(ids(&["ann"], Filter::default()), [2, 1]);
        assert_eq!(ids(&["ann"], tier(1)), [1]);
        assert_eq!(ids(&["ann", "bob"], Filter::default()), [2, 1, 3, 4]);
        assert_eq!(ids(&["ann", "bob"], tier(1)), [1, 3]);
        assert_eq!(ids(&["ann", "both"], tier(1)), [1, 3]);   // in both, once
        assert_eq!(ids(&["ann"], Filter { worldwide: true, ..Default::default() }), [1]);
        assert_eq!(ids(&["ann"], Filter { author: Some("bob".into()), ..Default::default() }), [0u32; 0]);
        assert_eq!(ids(&["bob"], Filter { until: Some("1803".into()), ..tier(3) }), [3]);
        assert_eq!(ids(&[], tier(1)), [1, 3, 5]);   // no names: the whole library
        assert_eq!(ids(&["set"], Filter::default()), [5, 6]);
        assert_eq!(ids(&["set"], tier(1)), [5]);    // a volume that does not match stays out
    }

    #[test]
    fn except_leaves_out_other_collections() {
        let (books, cols) = shelf();
        let r = Resolver::new(&books);
        let sel = |names: &[&str], f: Filter, except: &[&str]| {
            let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            Selector::without(Selector::combine(own(names), f), own(except))
        };
        let got = |s: &[Selector]| (r.resolve(s, &cols).unwrap().iter().map(|b| b.id).collect::<Vec<_>>(), r.left_out(s, &cols).unwrap());
        assert_eq!(got(&sel(&["ann"], Filter::default(), &["both"])), (vec![2], 1));
        assert_eq!(got(&sel(&["ann", "bob"], Filter::default(), &["both"])), (vec![2, 4], 2));
        assert_eq!(got(&sel(&["ann"], Filter::default(), &["bob"])), (vec![2, 1], 0));   // nothing in common
        assert_eq!(got(&sel(&["ann"], tier(1), &["both"])), (vec![], 1));
        assert_eq!(got(&sel(&[], tier(1), &["ann", "set"])), (vec![3], 2));
        assert_eq!(got(&sel(&[], tier(2), &["set"])), (vec![1, 2, 3], 2));   // the whole set stays out
        // only the selection it was given with loses the books
        let mut both = sel(&["ann"], Filter::default(), &["both"]);
        both.push(Selector::Name("both".into()));
        assert_eq!(got(&both), (vec![2, 1, 3], 0));

        let saved = sel(&["ann"], tier(1), &["set", "bob", "set"]);
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(text, r#"[{"take":{"collection":"ann","tier":"1"},"except":["bob","set"]}]"#);
        assert_eq!(serde_json::from_str::<Vec<Selector>>(&text).unwrap(), saved);
        assert_eq!(saved[0].describe(), "ann --tier 1 --except bob,set");
        assert_eq!(saved[0].collection(), Some("ann"));
        assert!(r.resolve(&sel(&["ann"], Filter::default(), &["gone"]), &cols).unwrap_err().to_string().contains("gone"));
    }

    #[test]
    fn selections_survive_being_saved() {
        let sel = vec![Selector::Name("ann".into()), Selector::Within { collection: "bob".into(), filter: tier(1) }, Selector::Filter(Filter { worldwide: true, ..tier(2) })];
        let text = serde_json::to_string(&sel).unwrap();
        assert_eq!(text, r#"["ann",{"collection":"bob","tier":"1"},{"tier":"2","worldwide":true}]"#);
        assert_eq!(serde_json::from_str::<Vec<Selector>>(&text).unwrap(), sel);
        assert_eq!(sel[1].describe(), "bob --tier 1");
        // saved before names and filters were combined: still two selections
        assert_eq!(serde_json::from_str::<Vec<Selector>>(r#"["ann",{"tier":"1"}]"#).unwrap(), [Selector::Name("ann".into()), Selector::Filter(tier(1))]);
    }

    #[test]
    fn a_missing_collection_is_an_error() {
        let (books, cols) = shelf();
        let gone = Selector::Within { collection: "gone".into(), filter: tier(1) };
        assert!(Resolver::new(&books).one(&gone, &cols).unwrap_err().to_string().contains("gone"));
    }
}
