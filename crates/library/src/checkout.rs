//! What is checked out under books/: get, drop, status, none, all.
use crate::out::plural;
use crate::{say, Ctx, Select};
use anyhow::{bail, Result};
use library_core::lists::{Collections, Resolver, Selector};
use library_core::{mb, pyjson, Library};
use std::collections::HashSet;

fn state_path(lib: &Library) -> Result<std::path::PathBuf> { Ok(lib.git_dir()?.join("info").join("library-selection.json")) }
pub fn load_state(lib: &Library) -> Result<Vec<Selector>> {
    match std::fs::read_to_string(state_path(lib)?) { Ok(t) => Ok(serde_json::from_str(&t)?), Err(_) => Ok(Vec::new()) }
}
fn save_state(lib: &Library, sel: &[Selector]) -> Result<()> {
    let p = state_path(lib)?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, pyjson::to_string(&sel, Some(1), true))?;
    Ok(())
}

/// The names of the selections, for a sentence.
fn named(sel: &[&Selector]) -> String { sel.iter().map(|s| s.describe()).collect::<Vec<_>>().join(", ") }

pub fn get(ctx: &Ctx, sel: &Select, remove: bool, dry_run: bool) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    let selectors = sel.selectors(&cols, true)?;
    if !ctx.lib.is_sparse() {
        if remove { bail!("This is a full clone, so nothing is removed. Use a sparse clone to keep only part of the library."); }
        let have = r.resolve(&selectors, &cols)?.iter().filter(|b| ctx.lib.path(&b.path).exists()).count();
        say!("This is a full copy of the library: all {have} of those books are already in books/.");
        return Ok(());
    }
    let mut state = load_state(&ctx.lib)?;
    // a collection that has since been renamed or removed must not make the whole selection unusable
    state.retain(|s| match s.collection() { Some(n) => { let ok = cols.get(n).is_some(); if !ok { eprintln!("(dropping {n}: there is no such collection any more)"); } ok } None => true });
    let before: HashSet<u32> = r.resolve(&state, &cols)?.iter().map(|b| b.id).collect();
    for s in &selectors {
        if remove {
            match state.iter().position(|x| x == s) { Some(i) => { state.remove(i); } None => say!("({} was not selected)", s.describe()) }
        } else if !state.contains(s) {
            state.push(s.clone());
        }
    }
    let chosen = r.resolve(&state, &cols)?;
    let after: HashSet<u32> = chosen.iter().map(|b| b.id).collect();
    let asked = r.resolve(&selectors, &cols)?;
    let size = |keep: &dyn Fn(u32) -> bool| mb(asked.iter().filter(|b| keep(b.id)).map(|b| b.bytes).sum());
    let will = |now: &'static str, then: &'static str| if dry_run { then } else { now };
    if remove {
        // what the dropped selections held, and what of it something else still wants
        let gone = asked.iter().filter(|b| before.contains(&b.id) && !after.contains(&b.id)).count();
        let kept: Vec<_> = asked.iter().filter(|b| after.contains(&b.id)).collect();
        say!("{}: {}, {} {} ({}).", named(&selectors.iter().collect::<Vec<_>>()), plural(asked.len(), "book"), gone, will("removed", "would be removed"), size(&|id| before.contains(&id) && !after.contains(&id)));
        if !kept.is_empty() {
            let holders: Vec<&Selector> = state.iter().filter(|s| r.one(s, &cols).is_ok_and(|bs| bs.iter().any(|b| kept.iter().any(|k| k.id == b.id)))).collect();
            say!("{} {} because {} still {}: {}.", plural(kept.len(), "book"), will("stay", "would stay"), if holders.len() == 1 { "another selection" } else { "other selections" },
                 if holders.len() == 1 { "holds them" } else { "hold them" }, named(&holders));
        }
    } else {
        let new = asked.iter().filter(|b| !before.contains(&b.id)).count();
        say!("{}: {}, {} already here, {} new ({} to download).", named(&selectors.iter().collect::<Vec<_>>()), plural(asked.len(), "book"), asked.len() - new, new, size(&|id| !before.contains(&id)));
    }
    if dry_run {
        say!("Nothing changed. You would have {} selected ({}).", plural(chosen.len(), "book"), mb(chosen.iter().map(|b| b.bytes).sum()));
        return Ok(());
    }
    say!("You now have {} selected ({}). Updating books/ ...", plural(chosen.len(), "book"), mb(chosen.iter().map(|b| b.bytes).sum()));
    ctx.lib.apply_sparse(&chosen.iter().map(|b| b.path.as_str()).collect::<Vec<_>>())?;
    save_state(&ctx.lib, &state)?;
    say!("Done. The books are under books/.");
    Ok(())
}

pub fn status(ctx: &Ctx) -> Result<()> {
    if !ctx.lib.is_sparse() {
        if ctx.json { crate::out::json(&serde_json::json!({"full": true})); } else { say!("This is a full copy of the library."); }
        return Ok(());
    }
    let state = load_state(&ctx.lib)?;
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    let state: Vec<Selector> = state.into_iter().filter(|s| s.collection().is_none_or(|n| cols.get(n).is_some())).collect();
    let chosen = r.resolve(&state, &cols)?;
    if ctx.json {
        crate::out::json(&serde_json::json!({"full": false, "selection": state, "books": chosen.len(), "bytes": chosen.iter().map(|b| b.bytes).sum::<u64>(),
                                             "ids": chosen.iter().map(|b| b.id).collect::<Vec<_>>()}));
        return Ok(());
    }
    if state.is_empty() { say!("No books selected yet. Try: library list"); return Ok(()); }
    for s in &state {
        let bs = r.one(s, &cols)?;
        say!("  {:<50} {:>4} books {:>8}", s.describe(), bs.len(), mb(bs.iter().map(|b| b.bytes).sum()));
    }
    say!("{} in all, {}", plural(chosen.len(), "book"), mb(chosen.iter().map(|b| b.bytes).sum()));
    Ok(())
}

pub fn none(ctx: &Ctx) -> Result<()> {
    if !ctx.lib.is_sparse() { bail!("This is a full clone; nothing to do."); }
    ctx.lib.apply_sparse(&[])?;
    save_state(&ctx.lib, &[])?;
    say!("All books removed; indexes and collections kept.");
    Ok(())
}

pub fn all(ctx: &Ctx) -> Result<()> {
    if !ctx.lib.is_git() { bail!("Not a git clone."); }
    say!("Downloading the entire library (several gigabytes)...");
    library_core::git::git(&ctx.lib.root, &["sparse-checkout", "disable"])?;
    save_state(&ctx.lib, &[])?;
    say!("Done.");
    Ok(())
}
