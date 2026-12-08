//! JSON text as Python's json.dump writes it, and Python's round(), so the files the extraction
//! writes are byte for byte the ones the Python extraction wrote.
use serde_json::Value;
use std::fmt::Write;

/// Python's json.dumps(v, indent=indent, ensure_ascii=ascii).
pub fn dumps(v: &Value, indent: Option<usize>, ascii: bool) -> String {
    let mut out = String::new();
    write_value(&mut out, v, indent, ascii, 0);
    out
}

fn newline(out: &mut String, indent: Option<usize>, level: usize) {
    if let Some(n) = indent {
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', n * level));
    }
}

fn write_value(out: &mut String, v: &Value, indent: Option<usize>, ascii: bool, level: usize) {
    // Without an indent the separators are ', ' and ': '; with one, ',' (and a new line) and ': '.
    let item_sep = if indent.is_some() { "," } else { ", " };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_u64() {
                write!(out, "{i}").unwrap();
            } else if let Some(i) = n.as_i64() {
                write!(out, "{i}").unwrap();
            } else {
                out.push_str(&float_repr(n.as_f64().unwrap()));
            }
        }
        Value::String(s) => write_str(out, s, ascii),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                newline(out, indent, level + 1);
                write_value(out, x, indent, ascii, level + 1);
            }
            newline(out, indent, level);
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                newline(out, indent, level + 1);
                write_str(out, k, ascii);
                out.push_str(": ");
                write_value(out, x, indent, ascii, level + 1);
            }
            newline(out, indent, level);
            out.push('}');
        }
    }
}

fn write_str(out: &mut String, s: &str, ascii: bool) {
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
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            // ensure_ascii escapes everything outside ' '..'~', DEL included
            c if ascii && (c as u32) > 0x7e => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    write!(out, "\\u{:04x}", u).unwrap();
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python's repr(float): the shortest digits that read back the same, in fixed notation unless the
/// exponent is below -4 or above 15.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let s = format!("{x:e}"); // shortest round-trip digits, e.g. "-1.2345e-5"
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let decpt = exp + 1; // the decimal point comes after this many digits
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    let nd = digits.len() as i32;
    if -4 < decpt && decpt <= 16 {
        if decpt <= 0 {
            out.push_str("0.");
            out.extend(std::iter::repeat_n('0', (-decpt) as usize));
            out.push_str(&digits);
        } else if decpt >= nd {
            out.push_str(&digits);
            out.extend(std::iter::repeat_n('0', (decpt - nd) as usize));
            out.push_str(".0");
        } else {
            out.push_str(&digits[..decpt as usize]);
            out.push('.');
            out.push_str(&digits[decpt as usize..]);
        }
    } else {
        out.push_str(&digits[..1]);
        if nd > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        write!(out, "e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs()).unwrap();
    }
    out
}

/// Python's round(x, n): the exact binary value rounded to n decimals, ties to even. Rust's
/// fixed-precision formatting rounds the same way.
pub fn round(x: f64, n: usize) -> f64 {
    format!("{x:.n$}").parse().unwrap()
}

/// Python's round(x) for a float: to the nearest integer, ties to even.
pub fn round0(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Python's hex(n).
pub fn hex(n: u64) -> String {
    format!("{n:#x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_like_python() {
        for (x, s) in [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (1e16, "1e+16"),
            (1234567890123456.0, "1234567890123456.0"),
            (1.5e-7, "1.5e-07"),
            (-2.5e20, "-2.5e+20"),
            (213.47, "213.47"),
            (3.4028234663852886e38, "3.4028234663852886e+38"),
        ] {
            assert_eq!(float_repr(x), s);
        }
        assert_eq!(round(0.125, 2), 0.12);
        assert_eq!(round(0.375, 2), 0.38);
        assert_eq!(round0(2.5), 2);
    }

    #[test]
    fn dumps_like_python() {
        let v = json!({"a": [1, 2.0, null], "b": {}, "c": [], "d": "é\u{7f}\n😀"});
        assert_eq!(
            dumps(&v, None, true),
            "{\"a\": [1, 2.0, null], \"b\": {}, \"c\": [], \"d\": \"\\u00e9\\u007f\\n\\ud83d\\ude00\"}"
        );
        assert_eq!(
            dumps(&v, Some(1), false),
            "{\n \"a\": [\n  1,\n  2.0,\n  null\n ],\n \"b\": {},\n \"c\": [],\n \"d\": \"é\u{7f}\\n😀\"\n}"
        );
    }
}
