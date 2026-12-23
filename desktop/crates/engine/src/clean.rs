//! Removing converter leftovers that are neither text nor useful to a reader.

use crate::proto::Reply;
use regex::{Captures, Regex};
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}
pattern!(ENTITY, r"&(#\d{1,7}|#[xX][0-9a-fA-F]{1,6}|amp|lt|gt|quot|apos|nbsp);");
pattern!(ADDRESS, r"\]\([^)\s]*&amp;[^)\s]*\)");
pattern!(LONG_NUMBER, r"\b\d+\.\d{8,}\b");
pattern!(MESSAGE_ID, r"(?m)^\*\*Message-ID\*\*:.*\n\n?");
pattern!(EXCHANGE, r"(?i)\s*\\?<?/o=[^\n>;,]*?/cn=[^\n>;,\s]*\\?>?");
pattern!(ATTACHMENT, r"^Failed to extract '.*': Unsupported format: (\S+)$");

/// Tidy what a tool returned. Plain text files are left exactly as they are.
pub fn reply(tool: &str, ext: &str, r: &mut Reply) {
    if tool == "text" {
        return;
    }
    if matches!(ext, "html" | "htm" | "xhtml") {
        r.text = without_front_matter(&r.text).to_string();
    }
    r.text = entities(&r.text);
    // Some programs encode web addresses twice.
    r.text = ADDRESS.replace_all(&r.text, |c: &Captures| c[0].replace("&amp;", "&")).into_owned();
    if matches!(ext, "xlsx" | "xlsm" | "xls" | "ods") {
        r.text = LONG_NUMBER.replace_all(&r.text, |c: &Captures| number(&c[0])).into_owned();
    }
    if matches!(ext, "msg" | "eml") {
        r.text = MESSAGE_ID.replace(&r.text, "").into_owned();
        r.text = EXCHANGE.replace_all(&r.text, "").into_owned();
    }
    r.warnings = std::mem::take(&mut r.warnings).into_iter().filter_map(warning).collect();
}

fn entities(text: &str) -> String {
    ENTITY
        .replace_all(text, |c: &Captures| {
            let after = text[c.get(0).unwrap().end()..].chars().next();
            let found = match &c[1] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                n => {
                    let n = &n[1..];
                    let code = if n.starts_with(['x', 'X']) { u32::from_str_radix(&n[1..], 16) } else { n.parse() };
                    code.ok().and_then(char::from_u32)
                }
            };
            match found {
                // Kept from being taken for a tag, a table edge or a new row.
                Some('<') if after.is_some_and(|a| a.is_ascii_alphabetic() || a == '/' || a == '!') => "\\<".into(),
                Some('|') => "\\|".into(),
                Some('\n' | '\r' | '\t' | '\u{a0}') => " ".into(),
                Some(ch) if ch.is_control() => String::new(),
                Some(ch) => ch.to_string(),
                None => c[0].to_string(),
            }
        })
        .into_owned()
}

/// Spreadsheets store 0.3 as 0.30000000000000004. Excel shows 15 digits at most.
fn number(s: &str) -> String {
    let digits = s.chars().filter(char::is_ascii_digit).collect::<String>().trim_start_matches('0').len();
    match s.parse::<f64>() {
        Ok(v) if digits > 15 => format!("{v:.14e}").parse::<f64>().map(|v| v.to_string()).unwrap_or_else(|_| s.into()),
        _ => s.into(),
    }
}

/// The details of a web page repeat what our own front matter says.
fn without_front_matter(text: &str) -> &str {
    let (head, body) = crate::output::split(text);
    let plain = head.lines().all(|l| l == "---" || l.contains(':') || l.starts_with([' ', '-']));
    if plain && head.lines().count() < 80 { body } else { text }
}

fn warning(w: String) -> Option<String> {
    if w.starts_with("Page byte ranges") {
        return None;
    }
    match ATTACHMENT.captures(&w) {
        Some(c) if c[1].starts_with("image/") => None,
        Some(c) => Some(format!("an attached file was not converted, because its type ({}) cannot be read here", &c[1])),
        None => Some(w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_become_characters() {
        assert_eq!(entities("a&#32;b &amp; c &#x41;"), "a b & c A");
        assert_eq!(entities("5 &lt; 6, &lt;name&gt; &#124; AT&T &unknown;"), "5 < 6, \\<name> \\| AT&T &unknown;");
        assert_eq!(entities("&amp;lt;"), "&lt;");
    }

    #[test]
    fn long_numbers_lose_only_their_noise() {
        assert_eq!(number("0.30000000000000004"), "0.3");
        assert_eq!(number("12.345678901"), "12.345678901");
        assert_eq!(number("1234.5600000000001"), "1234.56");
    }

    #[test]
    fn emails_and_pages_lose_their_machinery() {
        let mut r = Reply {
            text: "**From**: Ann \\</o=ExchangeLabs/ou=Group (X)/cn=Recipients/cn=abc-ann\\>\n\n**Message-ID**: \\<x@y\\>\n\nHello".into(),
            warnings: vec![
                "Page byte ranges were measured on the plain text".into(),
                "Failed to extract 'a.png': Unsupported format: image/png".into(),
                "Failed to extract 'secret.zip': Unsupported format: application/zip".into(),
            ],
            ..Default::default()
        };
        reply("xberg", "msg", &mut r);
        assert_eq!(r.text, "**From**: Ann\n\nHello");
        assert_eq!(r.warnings, ["an attached file was not converted, because its type (application/zip) cannot be read here"]);
        assert_eq!(without_front_matter("---\ntitle: T\n---\n\n# News"), "# News");
        assert_eq!(without_front_matter("---\nA sentence\n---\n\nMore"), "---\nA sentence\n---\n\nMore");
        let mut r = Reply { text: "[a](https://x.org/?a=1&amp;amp;b=2) &amp;amp;".into(), ..Default::default() };
        reply("xberg", "docx", &mut r);
        assert_eq!(r.text, "[a](https://x.org/?a=1&b=2) &amp;");
    }
}
