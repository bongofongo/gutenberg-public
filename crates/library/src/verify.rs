//! Check the books on disk against the checksums in the catalog.
use crate::out::plural;
use crate::{say, Ctx, Select};
use anyhow::Result;
use library_core::lists::{Collections, Resolver};
use library_core::{sha256_hex, Book};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub fn run(ctx: &Ctx, sel: &Select) -> Result<()> {
    let (books, cols) = (ctx.lib.books()?, Collections::load(&ctx.lib)?);
    let r = Resolver::new(&books);
    let selectors = sel.selectors(&cols, false)?;
    let chosen: Vec<&Book> = if selectors.is_empty() { books.iter().collect() } else { r.resolve(&selectors, &cols)? };
    let present: Vec<&Book> = chosen.iter().copied().filter(|b| ctx.lib.path(&b.path).is_file()).collect();
    let (next, bad) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).min(8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(b) = present.get(i) else { break };
                let ok = std::fs::read(ctx.lib.path(&b.path)).map(|d| d.len() as u64 == b.bytes && sha256_hex(&d) == b.sha256).unwrap_or(false);
                if !ok { bad.lock().unwrap().push(b.path.clone()); }
            });
        }
    });
    let mut bad = bad.into_inner().unwrap();
    bad.sort();
    if ctx.json {
        crate::out::json(&serde_json::json!({"selected": chosen.len(), "present": present.len(), "ok": present.len() - bad.len(), "damaged": bad}));
    } else {
        for p in &bad { say!("  DIFFERS  {p}"); }
        say!("{} checked: {} match the catalog, {} differ. {} not downloaded here.", plural(present.len(), "book"), present.len() - bad.len(), bad.len(), chosen.len() - present.len());
        if !bad.is_empty() { say!("To restore a file: git checkout -- \"<path>\""); }
    }
    if !bad.is_empty() { std::process::exit(1); }
    Ok(())
}
