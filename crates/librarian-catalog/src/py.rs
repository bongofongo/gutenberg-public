//! Small text helpers that behave exactly as the functions the pipeline was first written with,
//! so that generated files and reports keep the same bytes: line splitting, trimming, value
//! display, URL quoting, thousands separators and CSV rows.
use serde_json::Value;

/// Whitespace as `str.strip()` and `\s` understand it: Unicode white space plus the four
/// ASCII separator controls (FS, GS, RS, US).
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Trim white space from both ends.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// Lines of a text file, numbered from 1, ending at `\n`, `\r\n` or a lone `\r`.
pub fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut rest = text;
    let mut n = 0;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (line, tail) = match rest.find(['\n', '\r']) {
            Some(i) => {
                let skip = if rest[i..].starts_with("\r\n") { 2 } else { 1 };
                (&rest[..i], &rest[i + skip..])
            }
            None => (rest, ""),
        };
        rest = tail;
        n += 1;
        Some((n, line))
    })
}

/// True for the falsy JSON values: missing, null, false, 0, "", [] and {}.
pub fn falsy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => !b,
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::String(s)) => s.is_empty(),
        Some(Value::Array(a)) => a.is_empty(),
        Some(Value::Object(m)) => m.is_empty(),
    }
}

/// An integer JSON value (not a float; booleans do not count).
pub fn int(v: Option<&Value>) -> Option<i64> {
    v.and_then(Value::as_i64)
}

/// A value as it reads inside a sentence: strings bare, null as `None`, booleans capitalised,
/// anything nested as [`repr`] shows it.
pub fn display(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => repr(other),
    }
}

/// A value quoted for a diagnostic, e.g. `'novel'`, `None`, `[12, 'note']`.
pub fn repr(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => repr_str(s),
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => {
            let items: Vec<String> = m.iter().map(|(k, x)| format!("{}: {}", repr_str(k), repr(x))).collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

/// A string in quotes: single quotes unless it holds an apostrophe and no double quote.
pub fn repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if !printable(c) => {
                let n = c as u32;
                if n < 0x100 {
                    out.push_str(&format!("\\x{n:02x}"));
                } else if n < 0x10000 {
                    out.push_str(&format!("\\u{n:04x}"));
                } else {
                    out.push_str(&format!("\\U{n:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Whether a character is shown as itself by [`repr_str`]. Controls, format characters,
/// separators other than the plain space and private-use characters are escaped.
fn printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    if c.is_control() || c.is_whitespace() {
        return false;
    }
    !matches!(c as u32,
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0xE000..=0xF8FF | 0xF0000..=0x10FFFF)
}

/// Percent-encode a path for a link: ASCII letters, digits and `_.-~/` stay, everything else
/// becomes `%XX` of its UTF-8 bytes.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `8972` as `8,972`.
pub fn commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// One CSV record in the spreadsheet dialect: comma separated, a field quoted only when it holds
/// a comma, a quote or a line break, quotes doubled, the record ended by `\r\n`.
pub fn csv_row<S: AsRef<str>>(fields: &[S]) -> String {
    let mut out = String::new();
    for (i, f) in fields.iter().enumerate() {
        let f = f.as_ref();
        if i > 0 {
            out.push(',');
        }
        if f.contains([',', '"', '\r', '\n']) || (fields.len() == 1 && f.is_empty()) {
            out.push('"');
            out.push_str(&f.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(f);
        }
    }
    out.push_str("\r\n");
    out
}

/// The first `n` characters of a string.
pub fn head(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// The last `n` characters of a string.
pub fn tail(s: &str, n: usize) -> &str {
    let count = s.chars().count();
    if count <= n {
        return s;
    }
    let (i, _) = s.char_indices().nth(count - n).expect("index within the string");
    &s[i..]
}

/// Today's date in UTC as `YYYY-MM-DD`.
pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Calendar date of a day count since 1970-01-01 (proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn splits_lines_like_a_text_file() {
        let got: Vec<_> = lines("a\r\nb\n\nc\rd").collect();
        assert_eq!(got, vec![(1, "a"), (2, "b"), (3, ""), (4, "c"), (5, "d")]);
        assert_eq!(lines("x\n").count(), 1);
        assert_eq!(lines("").count(), 0);
    }

    #[test]
    fn strips_separator_controls_too() {
        assert_eq!(strip(" \t a b\u{1f}\u{a0}\n"), "a b");
    }

    #[test]
    fn reprs() {
        assert_eq!(repr(&json!("novel")), "'novel'");
        assert_eq!(repr(&json!("it's")), "\"it's\"");
        assert_eq!(repr(&json!("a'b\"c")), "'a\\'b\"c'");
        assert_eq!(repr(&json!("é\n\u{a0}\u{1}")), "'é\\n\\xa0\\x01'");
        assert_eq!(repr(&json!([12, "x", null, true, {"k": 1.5}])), "[12, 'x', None, True, {'k': 1.5}]");
        assert_eq!(display(Some(&json!("plain"))), "plain");
        assert_eq!(display(None), "None");
    }

    #[test]
    fn quotes_paths() {
        assert_eq!(quote("books/D/Dickens, Charles/A Child's History.epub"), "books/D/Dickens%2C%20Charles/A%20Child%27s%20History.epub");
        assert_eq!(quote("é(1)~_-."), "%C3%A9%281%29~_-.");
    }

    #[test]
    fn thousands() {
        assert_eq!(commas(0), "0");
        assert_eq!(commas(999), "999");
        assert_eq!(commas(1000), "1,000");
        assert_eq!(commas(1234567), "1,234,567");
    }

    #[test]
    fn csv_quoting() {
        assert_eq!(csv_row(&["1", "Dickens, Charles", "say \"hi\"", "", "True"]), "1,\"Dickens, Charles\",\"say \"\"hi\"\"\",,True\r\n");
        assert_eq!(csv_row(&["two\nlines", " padded "]), "\"two\nlines\", padded \r\n");
        assert_eq!(csv_row(&[""]), "\"\"\r\n");
    }

    #[test]
    fn head_and_tail_count_characters() {
        assert_eq!(head("Brontë sisters", 6), "Brontë");
        assert_eq!(head("ab", 6), "ab");
        assert_eq!(tail("Brontë", 2), "të");
        assert_eq!(tail("ab", 6), "ab");
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_814), (2026, 12, 27));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    /// Decimal formatting of floats rounds the exact binary value, ties to even, which is what
    /// the size columns of the generated pages rely on.
    #[test]
    fn float_rounding() {
        assert_eq!(format!("{:.0}", 0.5_f64), "0");
        assert_eq!(format!("{:.0}", 1.5_f64), "2");
        assert_eq!(format!("{:.0}", 2.5_f64), "2");
        assert_eq!(format!("{:.1}", 0.25_f64), "0.2");
        assert_eq!(format!("{:.1}", 0.35_f64), "0.3");
        assert_eq!(format!("{:.1}", 4256603054_f64 / 1e9), "4.3");
    }
}
