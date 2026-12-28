//! What is checked out under books/: get, drop, status, none, all.
use crate::out::plural;
use crate::{say, Ctx, Select};
use anyhow::{bail, Result};
use library_core::lists::{Collections, Resolver, Selector};
use library_core::{mb, pyjson, Library};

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

pub fn get(ctx: &Ctx, sel: &Select, remove: bool) -> Result<()> {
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
    for s in selectors {
        if remove {
            match state.iter().position(|x| *x == s) { Some(i) => { state.remove(i); } None => say!("({} was not selected)", s.describe()) }
        } else if !state.contains(&s) {
            state.push(s);
        }
    }
    // a collection that has since been renamed or removed must not make the whole selection unusable
    state.retain(|s| match s { Selector::Name(n) => { let ok = cols.get(n).is_some(); if !ok { eprintln!("(dropping {n}: there is no such collection any more)"); } ok } _ => true });
    let chosen = r.resolve(&state, &cols)?;
    say!("{}; you now have {} selected ({}). Updating books/ ...", if remove { "Removed" } else { "Added" }, plural(chosen.len(), "book"), mb(chosen.iter().map(|b| b.bytes).sum()));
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
    let state: Vec<Selector> = state.into_iter().filter(|s| !matches!(s, Selector::Name(n) if cols.get(n).is_none())).collect();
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
