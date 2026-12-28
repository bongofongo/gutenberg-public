//! Looking around: list, show, search, info.
use crate::out::{bold, dim, plural};
use crate::{say, Ctx, Filters, Select};
use anyhow::{bail, Result};
use library_core::covers::{auto_key, choose, CoverIndex, Picks, Style};
use library_core::lists::{Collections, Resolver};
use library_core::{mb, Book};
use serde_json::json;
use std::collections::HashMap;

pub fn list(ctx: &Ctx, word: Option<&str>, slugs: bool) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    let word = word.map(|w| w.to_lowercase());
    let shown: Vec<_> = cols.listed().into_iter()
        .filter(|c| word.as_ref().is_none_or(|w| format!("{} {} {}", c.slug, c.title, c.group).to_lowercase().contains(w))).collect();
    if slugs {
        for c in shown { say!("{}", c.slug); }
        return Ok(());
    }
    if ctx.json {
        let v: Vec<_> = shown.iter().map(|c| {
            let bs = r.collection(c);
            json!({"slug": c.slug, "group": c.group, "title": c.title, "description": c.description,
                   "books": bs.len(), "bytes": bs.iter().map(|b| b.bytes).sum::<u64>(), "ids": bs.iter().map(|b| b.id).collect::<Vec<_>>()})
        }).collect();
        crate::out::json(&v);
        return Ok(());
    }
    let mut group = "";
    for c in &shown {
        if c.group != group { group = &c.group; say!("\n{}", bold(group)); }
        let bs = r.collection(c);
        say!("  {:<42} {:>4} books {:>8}  {}", c.slug, bs.len(), mb(bs.iter().map(|b| b.bytes).sum()), c.title);
    }
    if shown.is_empty() { say!("No collection matches that. `library search WORDS` looks through the books themselves."); }
    else { say!("\n`library show NAME` lists the books; `library get NAME` downloads them; `library serve` shows all of this in your browser."); }
    Ok(())
}

pub fn show(ctx: &Ctx, sel: &Select) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    let selectors = sel.selectors(&cols, true)?;
    let mut out = Vec::new();
    for s in &selectors {
        let bs = r.one(s, &cols)?;
        let col = match s { library_core::lists::Selector::Name(n) => cols.get(n), _ => None };
        if ctx.json {
            out.push(json!({"selection": s.describe(), "title": col.map(|c| &c.title), "description": col.map(|c| &c.description),
                            "books": bs.iter().map(|b| { let mut v = serde_json::to_value(b).unwrap(); v["collection_note"] = json!(col.and_then(|c| c.note(b.id))); v["downloaded"] = json!(ctx.lib.path(&b.path).exists()); v }).collect::<Vec<_>>()}));
            continue;
        }
        match col {
            Some(c) => say!("{} — {}\n{}\n", bold(&c.slug), c.title, c.description),
            None => say!("Books matching {}\n", s.describe()),
        }
        // in a partial clone, mark what is already downloaded
        let partial = ctx.lib.is_sparse();
        let here = |b: &Book| partial && ctx.lib.path(&b.path).exists();
        for b in &bs {
            say!("{} {} — {} ({}){}", if here(b) { "✓" } else { " " }, b.author, b.full_title(), b.year, dim(&format!("  #{}", b.id)));
            if let Some(n) = col.and_then(|c| c.note(b.id)) { say!("      {n}"); }
        }
        let have: Vec<_> = bs.iter().filter(|b| here(b)).collect();
        say!("\n{}, {}", plural(bs.len(), "book"), mb(bs.iter().map(|b| b.bytes).sum()));
        if partial && have.len() == bs.len() { say!("All downloaded (✓)."); }
        else if partial { say!("{} already downloaded (✓); {} more to get, {}.", have.len(), bs.len() - have.len(), mb(bs.iter().filter(|b| !here(b)).map(|b| b.bytes).sum())); }
    }
    if ctx.json { crate::out::json(&out); }
    Ok(())
}

/// Text to search for each book: what the catalog says plus what the collections say about it.
pub fn haystacks(books: &[Book], cols: &Collections) -> HashMap<u32, String> {
    let mut notes: HashMap<u32, String> = HashMap::new();
    for c in &cols.all {
        for i in &c.books {
            let e = notes.entry(i.id).or_default();
            e.push(' ');
            e.push_str(&i.note);
        }
    }
    books.iter().map(|b| (b.id, format!("{} {} {} {} {} {} {} {} {}", b.title, b.author, b.author_sort, b.gutenberg_title, b.note, b.form, b.tradition, b.year,
                                        notes.get(&b.id).map(|s| s.as_str()).unwrap_or("")).to_lowercase())).collect()
}

/// Books matching every word, best first: words in the title or author beat words only in notes; then tier, then year.
pub fn search<'a>(books: &'a [Book], hay: &HashMap<u32, String>, words: &[String], filter: &library_core::lists::Filter) -> Vec<&'a Book> {
    let words: Vec<String> = words.iter().flat_map(|w| w.split_whitespace()).map(|w| w.to_lowercase()).collect();
    let mut hits: Vec<(i32, &Book)> = books.iter().filter(|b| filter.matches(b)).filter_map(|b| {
        let h = hay.get(&b.id)?;
        if !words.iter().all(|w| h.contains(w.as_str())) { return None; }
        let head = format!("{} {}", b.title, b.author).to_lowercase();
        let score = words.iter().map(|w| if head.split(|c: char| !c.is_alphanumeric()).any(|t| t == w) { 3 } else if head.contains(w.as_str()) { 2 } else { 0 }).sum::<i32>();
        Some((score, b))
    }).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.tier.cmp(&b.1.tier)).then(a.1.year.cmp(&b.1.year)).then(a.1.id.cmp(&b.1.id)));
    hits.into_iter().map(|(_, b)| b).collect()
}

pub fn search_cmd(ctx: &Ctx, words: &[String], filters: &Filters, limit: usize) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let filter = filters.filter()?;
    if words.is_empty() && filter.is_empty() { bail!("Say what to look for: library search whale, or library search --author woolf --until 1925"); }
    let found = search(&books, &haystacks(&books, &cols), words, &filter);
    if ctx.json {
        crate::out::json(&found.iter().take(limit).collect::<Vec<_>>());
        return Ok(());
    }
    for b in found.iter().take(limit) {
        say!("{:>6}  {} — {} ({})  {}", b.id, b.author, b.full_title(), b.year, dim(&format!("{}, tier {}, {}", b.form, b.tier, mb(b.bytes))));
    }
    match found.len() {
        0 => say!("Nothing found. Fewer or shorter words may help."),
        n if n > limit => say!("\n{} of {} shown (--limit N for more). `library info ID` tells you about one; `library get --id ID` downloads it.", limit, n),
        n => say!("\n{}. `library info ID` tells you about one; `library get --id ID` downloads it.", plural(n, "book")),
    }
    Ok(())
}

/// A book by its number, or by words that match exactly one book.
pub fn find_book<'a>(books: &'a [Book], cols: &Collections, what: &[String]) -> Result<&'a Book> {
    if what.is_empty() { bail!("Which book? Give its number or a few words of its title."); }
    if what.len() == 1 {
        if let Ok(id) = what[0].trim_start_matches('#').parse::<u32>() {
            return books.iter().find(|b| b.id == id).ok_or_else(|| anyhow::anyhow!("There is no book {id} in the library."));
        }
    }
    let found = search(books, &haystacks(books, cols), what, &Default::default());
    match found.len() {
        0 => bail!("No book matches \"{}\".", what.join(" ")),
        1 => Ok(found[0]),
        _ => {
            let top = found[0];
            let exact: Vec<&&Book> = found.iter().filter(|b| b.title.to_lowercase() == what.join(" ").to_lowercase()).collect();
            if exact.len() == 1 { return Ok(exact[0]); }
            bail!("\"{}\" matches {} books, for example:\n{}\nUse the number.", what.join(" "), found.len(),
                  found.iter().take(8).map(|b| format!("  {:>6}  {} — {} ({})", b.id, b.author, b.full_title(), b.year)).collect::<Vec<_>>().join("\n") + if top.id == 0 { "" } else { "" })
        }
    }
}

pub fn info(ctx: &Ctx, what: &[String]) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let b = find_book(&books, &cols, what)?;
    let r = Resolver::new(&books);
    let covers = CoverIndex::load(&ctx.lib)?;
    let picks = Picks::load(&ctx.lib)?;
    let recs = covers.of(b.id);
    let member: Vec<_> = cols.all.iter().filter(|c| r.collection(c).iter().any(|x| x.id == b.id)).collect();
    let here = ctx.lib.path(&b.path).exists();
    if ctx.json {
        let mut v = serde_json::to_value(b)?;
        v["checked_out"] = json!(here);
        v["collections"] = json!(member.iter().map(|c| json!({"slug": c.slug, "title": c.title, "note": c.note(b.id)})).collect::<Vec<_>>());
        v["covers"] = json!(recs);
        v["cover_pick"] = json!(picks.get(b.id));
        v["cover_by_set"] = json!(Style::ALL.iter().map(|s| (s.name(), auto_key(recs, *s))).collect::<HashMap<_, _>>());
        crate::out::json(&v);
        return Ok(());
    }
    say!("{}", bold(&format!("{} — {}", b.author, b.full_title())));
    say!("  Project Gutenberg #{}   {}", b.id, b.gutenberg_page);
    say!("  {} · {} · first published {} · {}", b.form, b.tradition, b.year, b.period);
    say!("  author {} · tier {} ({})", b.author_dates.as_deref().unwrap_or("dates unknown"), b.tier, ["", "core canon", "important", "completeness"][b.tier.min(3) as usize]);
    if !b.note.is_empty() { say!("  {}", b.note); }
    say!("  {} · EPUB {} · {} · sha256 {}", mb(b.bytes), b.epub_version, if b.illustrated_build { "with illustrations" } else { "text only" }, &b.sha256[..16]);
    say!("  {}", match b.public_domain_life_plus_70 {
        Some(true) => "public domain in the USA and under life-plus-70 terms",
        Some(false) => "public domain in the USA; still in copyright where terms run 70 years from the author's death",
        None => "public domain in the USA; a contributor's dates are unknown, so not confirmed elsewhere",
    });
    say!("  {}  {}", b.path, if here { "(downloaded)" } else { "(not downloaded)" });
    if !member.is_empty() {
        say!("\n{}", bold("In collections"));
        for c in member {
            say!("  {:<40} {}", c.slug, c.title);
            if let Some(n) = c.note(b.id) { say!("      {n}"); }
        }
    }
    say!("\n{}", bold("Covers"));
    for l in crate::covers_cmd::cover_lines(b, recs, &picks, Style::Best).into_iter().skip(1) { say!("{l}"); }
    let sets: Vec<String> = Style::ALL.iter().filter(|s| **s != Style::Picked).map(|s| format!("{}: {}", s, choose(recs, picks.get(b.id), *s).map(|r| r.key.as_str()).unwrap_or("as published"))).collect();
    say!("  {}", dim(&sets.join(" · ")));
    Ok(())
}
