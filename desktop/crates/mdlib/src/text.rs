//! Files that are already text: work out the encoding and tidy up.

use anyhow::Result;
use std::path::Path;

/// Old Windows files are rarely UTF-8, so the encoding is detected.
pub fn decode(data: &[u8]) -> (String, &'static str) {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(data) {
        return (enc.decode_without_bom_handling(&data[bom..]).0.into_owned(), enc.name());
    }
    if let Ok(s) = std::str::from_utf8(data) {
        return (s.to_string(), "UTF-8");
    }
    // UTF-16 without a marker: every other byte of plain text is zero.
    let sample = &data[..data.len().min(2000)];
    let zeros = |start: usize| sample.iter().skip(start).step_by(2).filter(|b| **b == 0).count();
    if sample.len() > 8 {
        if zeros(1) * 5 > sample.len() {
            return (encoding_rs::UTF_16LE.decode_without_bom_handling(data).0.into_owned(), "UTF-16LE");
        }
        if zeros(0) * 5 > sample.len() {
            return (encoding_rs::UTF_16BE.decode_without_bom_handling(data).0.into_owned(), "UTF-16BE");
        }
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(data, true);
    let enc = detector.guess(None, chardetng::Utf8Detection::Deny);
    (enc.decode_without_bom_handling(data).0.into_owned(), enc.name())
}

pub fn convert(path: &Path, ext: &str) -> Result<(String, String)> {
    let (text, encoding) = decode(&std::fs::read(path)?);
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', "");
    let text = match ext {
        "csv" | "tsv" => table(&text, ext == "tsv").unwrap_or(text),
        "json" | "jsonl" | "xml" | "yaml" | "yml" | "ini" | "log" | "sql" | "py" | "js" => {
            let fence = if text.contains("```") { "````" } else { "```" };
            format!("{fence}{ext}\n{}\n{fence}", text.trim_end())
        }
        _ => text,
    };
    Ok((text, encoding.to_string()))
}

fn table(text: &str, tabs: bool) -> Option<String> {
    let first = text.lines().find(|l| !l.trim().is_empty())?;
    let delimiter = if tabs {
        b'\t'
    } else {
        *[b',', b';', b'\t', b'|']
            .iter()
            .max_by_key(|d| (first.matches(**d as char).count(), **d == b','))?
    };
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let rows: Vec<Vec<String>> = reader
        .records()
        .collect::<Result<Vec<_>, _>>()
        .ok()?
        .iter()
        .map(|r| r.iter().map(|c| c.trim().replace('|', "\\|").replace('\n', "<br>")).collect())
        .collect();
    let width = rows.iter().map(Vec::len).max()?;
    if width < 2 {
        return None;
    }
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..width {
            out.push_str(&format!(" {} |", row.get(c).map(String::as_str).unwrap_or("")));
        }
        out.push('\n');
        if i == 0 {
            out.push_str(&format!("|{}\n", " --- |".repeat(width)));
        }
    }
    Some(out)
}

/// Words a reader would see on a web page, counted roughly.
pub fn visible_words(html: &str) -> usize {
    let drop = regex::Regex::new(r"(?is)<(script|style|noscript|template|head)\b.*?</(script|style|noscript|template|head)\s*>|<!--.*?-->").unwrap();
    let tags = regex::Regex::new(r"(?s)<[^>]*>").unwrap();
    let text = drop.replace_all(html, " ");
    tags.replace_all(&text, " ").split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_windows_text_keeps_its_characters() {
        let (s, enc) = decode(b"Caf\xe9 \x93minutes\x94 \xa35 for the committee");
        assert_eq!(s, "Café “minutes” £5 for the committee");
        assert_eq!(enc, "windows-1252");
        let utf16: Vec<u8> = "Plain words £5".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&utf16).0, "Plain words £5");
    }

    #[test]
    fn csv_becomes_a_table() {
        let t = table("Name;Note\nA|B;\"two\nlines\"\nC\n", false).unwrap();
        assert_eq!(t, "| Name | Note |\n| --- | --- |\n| A\\|B | two<br>lines |\n| C |  |\n");
    }
}
