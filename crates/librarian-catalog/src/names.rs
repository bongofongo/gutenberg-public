//! How titles and author names become file names, sort keys and comparison keys.
use crate::py;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::UnicodeNormalization;

/// Longest file name stem made from a title.
pub const TITLE_MAX: usize = 110;
/// Longest folder name made from an author.
pub const AUTHOR_MAX: usize = 80;

/// Letters and punctuation with a preferred plain-ASCII spelling.
fn special(c: char) -> Option<&'static str> {
    Some(match c {
        'æ' => "ae",
        'Æ' => "AE",
        'œ' => "oe",
        'Œ' => "OE",
        'ø' => "o",
        'Ø' => "O",
        'ß' => "ss",
        'þ' => "th",
        'Þ' => "Th",
        'ð' => "d",
        'ł' => "l",
        '‘' | '’' => "'",
        '“' | '”' => "",
        '—' => " - ",
        '–' => "-",
        '…' => "...",
        '&' => "and",
        _ => return None,
    })
}

/// Decompose and drop the combining marks, so that `ë` becomes `e`.
fn unaccent(s: &str) -> impl Iterator<Item = char> + '_ {
    s.nfkd().filter(|&c| canonical_combining_class(c) == 0)
}

/// A plain-ASCII name that is safe on every file system (FAT included): accents removed,
/// reserved characters replaced or dropped, white space collapsed, at most `maxlen` long and
/// cut at a word boundary. Never empty: a name with nothing left becomes `Untitled`.
pub fn safe(s: &str, maxlen: usize) -> String {
    let mut spelled = String::with_capacity(s.len());
    for c in s.chars() {
        match special(c) {
            Some(plain) => spelled.push_str(plain),
            None => spelled.push(c),
        }
    }
    let ascii: String = unaccent(&spelled).filter(char::is_ascii).collect();
    let replaced = ascii.replace(": ", " - ").replace([':', '/', '\\'], "-");
    let mut name = String::with_capacity(replaced.len());
    let mut in_space = false;
    for c in replaced.chars() {
        if matches!(c, '?' | '*' | '"' | '<' | '>' | '|') {
            continue;
        }
        if py::is_space(c) {
            if !in_space {
                name.push(' ');
            }
            in_space = true;
        } else {
            name.push(c);
            in_space = false;
        }
    }
    let mut name = name.trim_matches([' ', '.']);
    if name.len() > maxlen {
        let cut = &name[..maxlen];
        let cut = cut.rsplit_once(' ').map_or(cut, |(before, _)| before);
        name = cut.trim_matches([' ', '.', ',', ';', '-']);
    }
    if name.is_empty() {
        "Untitled".to_string()
    } else {
        name.to_string()
    }
}

/// [`safe`] with the title limit, for anything that is not a folder name.
pub fn safe_title(s: &str) -> String {
    safe(s, TITLE_MAX)
}

/// The key names and titles are alphabetised by: the safe name in lower case.
pub fn sort_key(s: &str) -> String {
    safe_title(s).to_lowercase()
}

/// `Restoration & Eighteenth Century (1660–1789)` as `restoration-and-eighteenth-century-1660-1789`.
pub fn slug(s: &str) -> String {
    squash(&sort_key(s), '-')
}

/// Accent-, case- and punctuation-blind form of a name, for spotting the same author or work
/// written two ways: `Brontë, Charlotte` and `BRONTE Charlotte` both give `bronte charlotte`.
pub fn fold(s: &str) -> String {
    let lower: String = unaccent(s).collect::<String>().to_lowercase();
    squash(&lower, ' ')
}

/// Replace every run of characters other than `a-z0-9` by `sep` and trim `sep` from the ends.
fn squash(s: &str, sep: char) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for c in s.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if pending && !out.is_empty() {
                out.push(sep);
            }
            pending = false;
            out.push(c);
        } else {
            pending = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names() {
        assert_eq!(safe_title("Brontë, Charlotte"), "Bronte, Charlotte");
        assert_eq!(safe_title("Æsop’s Fables"), "AEsop's Fables");
        assert_eq!(safe_title("Frankenstein; or, The Modern Prometheus: 1818 text"), "Frankenstein; or, The Modern Prometheus - 1818 text");
        assert_eq!(safe_title("What Is Man? and Other Essays"), "What Is Man and Other Essays");
        assert_eq!(safe_title("Either/Or: A \"Fragment\""), "Either-Or - A Fragment");
        assert_eq!(safe_title("Mr. Britling Sees It Through…"), "Mr. Britling Sees It Through");
        assert_eq!(safe_title("Pride & Prejudice — A Novel"), "Pride and Prejudice - A Novel");
        assert_eq!(safe_title("  Tabs\tand\n lines  "), "Tabs and lines");
        assert_eq!(safe_title("12:30"), "12-30");
        assert_eq!(safe_title("“”"), "Untitled");
        assert_eq!(safe_title("日本"), "Untitled");
        assert_eq!(safe_title("ﬁne Rubáiyát"), "fine Rubaiyat");
    }

    #[test]
    fn safe_cuts_at_a_word() {
        let long = "The Life and Strange Surprizing Adventures of Robinson Crusoe, of York, Mariner; Who lived Eight and Twenty Years, all alone";
        assert_eq!(safe(long, 80), "The Life and Strange Surprizing Adventures of Robinson Crusoe, of York");
        assert_eq!(safe("abcdefghij", 4), "abcd");
        assert_eq!(safe("abc - defgh", 6), "abc");
        assert_eq!(safe("exactly ten", 11), "exactly ten");
    }

    #[test]
    fn keys_and_slugs() {
        assert_eq!(sort_key("Brontë, Charlotte"), "bronte, charlotte");
        assert_eq!(slug("Restoration & Eighteenth Century (1660–1789)"), "restoration-and-eighteenth-century-1660-1789");
        assert_eq!(slug("Children's Books"), "children-s-books");
        assert_eq!(slug("Non-fiction (history, philosophy, criticism, science, travel)"), "non-fiction-history-philosophy-criticism-science-travel");
    }

    #[test]
    fn folds() {
        assert_eq!(fold("Brontë, Charlotte"), "bronte charlotte");
        assert_eq!(fold("  O’Casey — Seán "), "o casey sean");
        assert_eq!(fold("H. G. Wells"), "h g wells");
        assert_eq!(fold("Æsop"), "sop");
        assert_eq!(fold("…"), "");
    }
}
