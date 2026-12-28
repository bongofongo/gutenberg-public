//! Covers from the command line: list the candidates, pick one by hand.
use crate::out::plural;
use crate::{say, Ctx, Select};
use anyhow::{bail, Result};
use library_core::covers::{choose, CoverIndex, CoverRecord, Picks, Style};
use library_core::lists::{Collections, Resolver};
use library_core::Book;

/// The block `library covers` prints for one book; `*` marks what the cover set would use.
pub fn cover_lines(b: &Book, recs: &[CoverRecord], picks: &Picks, style: Style) -> Vec<String> {
    let pick = picks.get(b.id);
    let used = choose(recs, pick, style);
    let mut out = vec![format!("{}  {} — {}", b.id, b.author, b.full_title())];
    if !recs.iter().any(|r| r.key == "gutenberg") {
        out.push(format!("   {} {:<17} the EPUB has only Gutenberg's title-on-a-pattern placeholder{}", if used.is_none() { '*' } else { ' ' }, "embedded", if pick == Some("embedded") { "  [picked]" } else { "" }));
    }
    for r in recs {
        let mark = if used.is_some_and(|u| u.key == r.key) || (used.is_none() && r.key == "gutenberg") { '*' } else { ' ' };
        out.push(format!("   {} {:<17} {}, {}x{}, {}{}", mark, r.key, r.kind, r.width, r.height, r.note, if pick == Some(r.key.as_str()) { "  [picked]" } else { "" }));
    }
    out
}

pub fn list(ctx: &Ctx, sel: &Select, style: Style) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    let bs = r.resolve(&sel.selectors(&cols, true)?, &cols)?;
    let (index, picks) = (CoverIndex::load(&ctx.lib)?, Picks::load(&ctx.lib)?);
    if ctx.json {
        let v: Vec<_> = bs.iter().map(|b| serde_json::json!({"id": b.id, "title": b.full_title(), "author": b.author, "pick": picks.get(b.id),
            "use": choose(index.of(b.id), picks.get(b.id), style).map(|r| r.key.as_str()).unwrap_or("embedded"), "covers": index.of(b.id)})).collect();
        crate::out::json(&v);
        return Ok(());
    }
    let mut n = 0;
    for b in &bs {
        n += index.of(b.id).len();
        for l in cover_lines(b, index.of(b.id), &picks, style) { say!("{l}"); }
    }
    say!("\n{}, {} alternative covers. * marks what `export --covers {style}` would use.", plural(bs.len(), "book"), n);
    say!("`library covers browse NAME` shows them as pictures and lets you click to choose.");
    Ok(())
}

pub fn pick(ctx: &Ctx, id: u32, key: &str) -> Result<()> {
    let index = CoverIndex::load(&ctx.lib)?;
    let recs = index.of(id);
    if key != "embedded" && !recs.iter().any(|r| r.key == key) {
        let mut have = vec!["embedded"];
        have.extend(recs.iter().map(|r| r.key.as_str()));
        bail!("Book {id} has no cover called {key}. It has: {}", have.join(", "));
    }
    let mut picks = Picks::load(&ctx.lib)?;
    picks.set(id, Some(key));
    picks.save(&ctx.lib)?;
    say!("Picked {key} for book {id}.");
    Ok(())
}

pub fn unpick(ctx: &Ctx, id: u32) -> Result<()> {
    let mut picks = Picks::load(&ctx.lib)?;
    picks.set(id, None);
    picks.save(&ctx.lib)?;
    say!("Cleared.");
    Ok(())
}
