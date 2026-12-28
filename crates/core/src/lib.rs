//! Shared pieces of the gutenberg-library tools.
//!
//! * [`pyjson`]  JSON written the way the data files have always been written, so they stay diffable
//! * [`model`]   the catalog and its books
//! * [`lists`]   collections, filters and how a selection resolves to books
//! * [`git`]     the repository as transport: sparse checkout, fetching single files
//! * [`covers`]  candidate covers, the rule that chooses one, the covers branch
//! * [`epub`]    putting a different cover on a copy of an EPUB
//! * [`zipw`]    reproducible zip files
pub mod covers;
pub mod epub;
pub mod git;
pub mod lists;
pub mod model;
pub mod pyjson;
pub mod zipw;

pub use anyhow::{anyhow, bail, Context, Result};
pub use model::{Book, Library};

/// "12 MB" / "340 KB", as the tools have always printed sizes.
pub fn mb(n: u64) -> String {
    if n >= 1_000_000 { format!("{:.0} MB", n as f64 / 1e6) } else { format!("{} KB", n / 1000) }
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(data);
    d.iter().map(|b| format!("{b:02x}")).collect()
}
