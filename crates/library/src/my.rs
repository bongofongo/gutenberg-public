//! Lists of your own, kept in collections/mine.jsonl and usable wherever a collection name is.
use crate::out::plural;
use crate::{say, Ctx, Select};
use anyhow::{bail, Result};
use library_core::lists::{Collection, Collections, Item, Resolver, MINE, MINE_GROUP};
use library_core::{pyjson, Library};

pub fn load(lib: &Library) -> Result<Vec<Collection>> {
    match std::fs::read_to_string(lib.path(MINE)) {
        Ok(t) => t.lines().filter(|l| !l.trim().is_empty()).map(|l| Ok(serde_json::from_str(l)?)).collect(),
        Err(_) => Ok(Vec::new()),
    }
}
pub fn save(lib: &Library, lists: &[Collection]) -> Result<()> {
    let p = lib.path(MINE);
    if lists.is_empty() { let _ = std::fs::remove_file(p); return Ok(()); }
    let text: String = lists.iter().map(|c| pyjson::to_string(c, None, false) + "\n").collect();
    std::fs::write(p, text)?;
    Ok(())
}
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() { out.push(c); } else if !out.ends_with('-') && !out.is_empty() { out.push('-'); }
    }
    out.trim_end_matches('-').to_string()
}

/// Create a list (if new) and add books; returns how many were added.
pub fn add(lib: &Library, slug: &str, title: Option<&str>, ids: &[u32]) -> Result<usize> {
    let slug = slugify(slug);
    if slug.is_empty() { bail!("A list needs a name made of letters or digits."); }
    let all = Collections::load(lib)?;
    if all.get(&slug).is_some_and(|c| c.group != MINE_GROUP) { bail!("{slug} is the name of one of the library's own collections; choose another."); }
    let mut lists = load(lib)?;
    if !lists.iter().any(|c| c.slug == slug) {
        lists.push(Collection { slug: slug.clone(), group: MINE_GROUP.into(), title: title.unwrap_or(&slug).to_string(), description: String::new(), books: Vec::new() });
    }
    let c = lists.iter_mut().find(|c| c.slug == slug).unwrap();
    if let Some(t) = title { c.title = t.to_string(); }
    let before = c.books.len();
    for id in ids {
        if !c.books.iter().any(|i| i.id == *id) { c.books.push(Item { id: *id, note: String::new(), single: true }); }
    }
    let n = c.books.len() - before;
    save(lib, &lists)?;
    Ok(n)
}
pub fn remove(lib: &Library, slug: &str, ids: &[u32]) -> Result<usize> {
    let mut lists = load(lib)?;
    let Some(c) = lists.iter_mut().find(|c| c.slug == slug) else { bail!("You have no list called {slug}.") };
    let before = c.books.len();
    c.books.retain(|i| !ids.contains(&i.id));
    let n = before - c.books.len();
    save(lib, &lists)?;
    Ok(n)
}
pub fn delete(lib: &Library, slug: &str) -> Result<()> {
    let mut lists = load(lib)?;
    let before = lists.len();
    lists.retain(|c| c.slug != slug);
    if lists.len() == before { bail!("You have no list called {slug}."); }
    save(lib, &lists)
}

fn ids_of(ctx: &Ctx, sel: &Select) -> Result<Vec<u32>> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    // bare numbers are book ids; anything else is a collection name
    let mut ids = Vec::new();
    let mut rest = sel.clone();
    rest.names.clear();
    for n in &sel.names {
        match n.trim_start_matches('#').parse::<u32>() {
            Ok(id) if r.book(id).is_some() => ids.push(id),
            Ok(id) => bail!("There is no book {id} in the library."),
            Err(_) => rest.names.push(n.clone()),
        }
    }
    let selectors = rest.selectors(&cols, false)?;
    for b in r.resolve(&selectors, &cols)? { if !ids.contains(&b.id) { ids.push(b.id); } }
    if ids.is_empty() { bail!("Say which books: their numbers, a collection name, or a filter such as --author austen."); }
    Ok(ids)
}

pub fn run(ctx: &Ctx, cmd: &crate::MyCmd) -> Result<()> {
    use crate::MyCmd::*;
    match cmd {
        List => {
            let lists = load(&ctx.lib)?;
            if ctx.json { crate::out::json(&lists); return Ok(()); }
            if lists.is_empty() { say!("No lists of your own yet. `library my add NAME 1400 2701` starts one."); }
            for c in lists { say!("  {:<30} {:>4} books  {}", c.slug, c.books.len(), c.title); }
        }
        Add { list, title, sel } => {
            let ids = ids_of(ctx, sel)?;
            let n = add(&ctx.lib, list, title.as_deref(), &ids)?;
            say!("Added {} to {} ({} already there). Use it like any collection: library show {}", plural(n, "book"), slugify(list), ids.len() - n, slugify(list));
        }
        Remove { list, sel } => {
            let ids = ids_of(ctx, sel)?;
            say!("Removed {} from {list}.", plural(remove(&ctx.lib, list, &ids)?, "book"));
        }
        Delete { list } => { delete(&ctx.lib, list)?; say!("Deleted {list}."); }
    }
    Ok(())
}
