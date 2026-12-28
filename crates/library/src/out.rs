//! Printing: lines to stdout that end quietly when the reader goes away (`library list | head`).
use std::io::{IsTerminal, Write};

pub fn line(s: &str) {
    let mut o = std::io::stdout().lock();
    if writeln!(o, "{s}").is_err() { std::process::exit(0); }
}
#[macro_export]
macro_rules! say {
    () => { $crate::out::line("") };
    ($($a:tt)*) => { $crate::out::line(&format!($($a)*)) };
}
pub fn json<T: serde::Serialize>(v: &T) { line(&serde_json::to_string_pretty(v).expect("serializable")); }

fn styled() -> bool { std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() }
pub fn bold(s: &str) -> String { if styled() { format!("\x1b[1m{s}\x1b[0m") } else { s.to_string() } }
pub fn dim(s: &str) -> String { if styled() { format!("\x1b[2m{s}\x1b[0m") } else { s.to_string() } }
pub fn plural(n: usize, word: &str) -> String { format!("{n} {word}{}", if n == 1 { "" } else { "s" }) }
