//! Small text helpers: the normal form titles and names are matched in, and URL quoting.
//!
//! The harvest caches are keyed by [`norm`]alised titles, so these must keep giving exactly what
//! they gave when the caches were filled.
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

fn re(pattern: &str) -> Regex { Regex::new(pattern).expect("valid pattern") }

static PARENTHESES: LazyLock<Regex> = LazyLock::new(|| re(r"\(.*?\)"));
static SUBTITLE: LazyLock<Regex> = LazyLock::new(|| re(r"[:;]| or, "));
static NOT_PLAIN: LazyLock<Regex> = LazyLock::new(|| re(r"[^a-z0-9 ]"));
static ARTICLE: LazyLock<Regex> = LazyLock::new(|| re(r"^(the|a|an) "));

/// A title or name reduced to what two catalogues are likely to agree on: unaccented lower-case
/// letters and digits, without parentheses, subtitle or leading article.
/// `"The Life & Opinions of Tristram Shandy (Vol. 1): A Novel"` becomes `"life and opinions of tristram shandy"`.
pub fn norm(s: &str) -> String {
    let ascii = s.nfkd().filter(char::is_ascii).collect::<String>().to_ascii_lowercase();
    let s = PARENTHESES.replace_all(&ascii, " ");
    let s = SUBTITLE.split(&s).next().unwrap_or("").replace('&', " and ");
    let s = NOT_PLAIN.replace_all(&s, " ");
    let s = ARTICLE.replace(s.trim_matches(' '), "");
    s.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The normalised surname of an `author_sort` such as `"Dickens, Charles"`.
pub fn surname(author_sort: &str) -> String { norm(author_sort.split(',').next().unwrap_or("")) }

/// The first `n` characters of a string.
pub fn head(s: &str, n: usize) -> String { s.chars().take(n).collect() }

/// Percent-encode everything except letters, digits and `_.-~/`.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"_.-~/".contains(&c) { out.push(c as char); } else { out.push_str(&format!("%{c:02X}")); }
    }
    out
}

/// Undo percent-encoding; bytes that do not form UTF-8 become U+FFFD.
pub fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Collapse `.` and `..` in a slash-separated path inside an archive.
pub fn normpath(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => { parts.pop(); }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_normalised() {
        assert_eq!(norm("Great Expectations"), "great expectations");
        assert_eq!(norm("The Life & Opinions of Tristram Shandy (Vol. 1): A Novel"), "life and opinions of tristram shandy");
        assert_eq!(norm("Twelfth Night; or, What You Will"), "twelfth night");
        assert_eq!(norm("Frankenstein or, The Modern Prometheus"), "frankenstein");
        assert_eq!(norm("Jane Eyre: An Autobiography"), "jane eyre");
        assert_eq!(norm("Les Misérables"), "les miserables");
        assert_eq!(norm("A Doll's House"), "doll s house");
        assert_eq!(norm("An Ideal Husband"), "ideal husband");
        assert_eq!(norm("  The  Æneid "), "neid");
        assert_eq!(norm("Theatre"), "theatre");
        assert_eq!(norm("1066 and All That"), "1066 and all that");
        assert_eq!(norm("Mr. Britling Sees It Through"), "mr britling sees it through");
        assert_eq!(norm("(Untitled)"), "");
        assert_eq!(norm("The (first) A to Z"), "a to z");
    }

    #[test]
    fn surnames() {
        assert_eq!(surname("Dickens, Charles"), "dickens");
        assert_eq!(surname("À Beckett, Gilbert Abbott"), "beckett");      // the accent goes, and then "a" reads as an article
        assert_eq!(surname("Brontë, Charlotte"), "bronte");
        assert_eq!(surname("Anonymous"), "anonymous");
        assert_eq!(surname("The Pearl Poet"), "pearl poet");
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("title:(\"adam bede\") AND a/b~c_d.e-f"), "title%3A%28%22adam%20bede%22%29%20AND%20a/b~c_d.e-f");
        assert_eq!(quote("File:Zoë|x"), "File%3AZo%C3%AB%7Cx");
        assert_eq!(unquote("Charles%20Dickens-A%20Christmas%20Carol.jpg"), "Charles Dickens-A Christmas Carol.jpg");
        assert_eq!(unquote("Zo%C3%AB 100% %zz %4"), "Zoë 100% %zz %4");
        assert_eq!(unquote("%FF"), "\u{fffd}");
        assert_eq!(head("héllo", 2), "hé");
    }

    #[test]
    fn paths() {
        assert_eq!(normpath("OEBPS/./images/../cover.jpg"), "OEBPS/cover.jpg");
        assert_eq!(normpath("cover.jpg"), "cover.jpg");
        assert_eq!(normpath("a//b/"), "a/b");
        assert_eq!(normpath("../x"), "../x");
    }
}
