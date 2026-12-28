//! JSON text identical to what Python's `json.dump` produced for the same data, so that files
//! written by these tools do not churn against the ones already in the repository.
//!
//! `indent: None` gives one line with `", "` and `": "` separators; `Some(n)` gives one item per
//! line indented by n spaces per level (n may be 0). `ensure_ascii` escapes everything outside
//! ASCII as `\uXXXX`. Key order is the order of the map (serde_json is built with
//! `preserve_order`); call [`sort_keys`] first for Python's `sort_keys=True`.
//! Floats print as serde_json prints them, which matches Python for ordinary decimals.
use serde::Serialize;
use serde_json::Value;

pub fn dumps(v: &Value, indent: Option<usize>, ensure_ascii: bool) -> String {
    let mut out = String::new();
    write(&mut out, v, indent, ensure_ascii, 0);
    out
}

/// Serialize any value and print it Python-style.
pub fn to_string<T: Serialize>(v: &T, indent: Option<usize>, ensure_ascii: bool) -> String {
    dumps(&serde_json::to_value(v).expect("serializable"), indent, ensure_ascii)
}

pub fn sort_keys(v: &mut Value) {
    match v {
        Value::Object(m) => {
            let mut items: Vec<(String, Value)> = std::mem::take(m).into_iter().collect();
            items.sort_by(|a, b| a.0.cmp(&b.0));
            for (k, mut x) in items {
                sort_keys(&mut x);
                m.insert(k, x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(sort_keys),
        _ => {}
    }
}

fn newline(out: &mut String, indent: Option<usize>, level: usize) {
    if let Some(n) = indent {
        out.push('\n');
        for _ in 0..n * level { out.push(' '); }
    }
}

fn write(out: &mut String, v: &Value, indent: Option<usize>, ascii: bool, level: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => string(out, s, ascii),
        Value::Array(a) => {
            if a.is_empty() { out.push_str("[]"); return; }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 { out.push_str(if indent.is_some() { "," } else { ", " }); }
                newline(out, indent, level + 1);
                write(out, x, indent, ascii, level + 1);
            }
            newline(out, indent, level);
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() { out.push_str("{}"); return; }
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 { out.push_str(if indent.is_some() { "," } else { ", " }); }
                newline(out, indent, level + 1);
                string(out, k, ascii);
                out.push_str(": ");
                write(out, x, indent, ascii, level + 1);
            }
            newline(out, indent, level);
            out.push('}');
        }
    }
}

fn string(out: &mut String, s: &str, ascii: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if ascii && !c.is_ascii() => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) { out.push_str(&format!("\\u{:04x}", u)); }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn matches_python() {
        let v = json!({"a": [1, 2, {"b": "é\n\"x\"", "c": []}], "d": {}, "e": null, "f": 0.42, "g": true});
        assert_eq!(dumps(&v, None, false), "{\"a\": [1, 2, {\"b\": \"é\\n\\\"x\\\"\", \"c\": []}], \"d\": {}, \"e\": null, \"f\": 0.42, \"g\": true}");
        assert_eq!(dumps(&json!({"a": [1, {"b": "é😀"}]}), Some(1), true), "{\n \"a\": [\n  1,\n  {\n   \"b\": \"\\u00e9\\ud83d\\ude00\"\n  }\n ]\n}");
        assert_eq!(dumps(&json!([1, 2]), Some(0), false), "[\n1,\n2\n]");
    }
}
