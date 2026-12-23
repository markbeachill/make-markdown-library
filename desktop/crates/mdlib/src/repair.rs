//! Rebuilding Office files that are readable but not quite regular.

use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Write a clean copy of a DOCX, XLSX or PPTX. Some programs store the main
/// part under another name, or write ZIP headers that strict readers refuse.
pub fn office(path: &Path, dir: &Path) -> Result<PathBuf> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("docx").to_lowercase();
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    let mut total = 0;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let mut data = vec![];
        (&mut f).take(500_000_000).read_to_end(&mut data)?;
        total += data.len();
        anyhow::ensure!(total < 1_500_000_000, "the file unpacks to an unreasonable size");
        parts.push((f.name()?.replace('\\', "/").trim_start_matches('/').to_string(), data));
    }
    let main = match ext.as_str() {
        "xlsx" | "xlsm" => "xl/workbook.xml",
        "pptx" | "pptm" => "ppt/presentation.xml",
        _ => "word/document.xml",
    };
    if !parts.iter().any(|(n, _)| n == main) {
        let rels = parts.iter().find(|(n, _)| n == "_rels/.rels").context("this is not an Office file")?;
        let text = String::from_utf8_lossy(&rels.1).to_string();
        let doc = roxmltree::Document::parse(text.trim_start_matches('\u{feff}'))?;
        let old = doc
            .descendants()
            .find(|n| n.attribute("Type").is_some_and(|t| t.ends_with("/officeDocument")))
            .and_then(|n| n.attribute("Target"))
            .context("the file does not say where its text is")?
            .trim_start_matches('/')
            .to_string();
        let rels_of = |p: &str| match p.rsplit_once('/') {
            Some((d, f)) => format!("{d}/_rels/{f}.rels"),
            None => format!("_rels/{p}.rels"),
        };
        for (name, data) in &mut parts {
            if *name == old {
                *name = main.to_string();
            } else if *name == rels_of(&old) {
                *name = rels_of(main);
            } else if name == "_rels/.rels" || name == "[Content_Types].xml" {
                *data = String::from_utf8_lossy(data).replace(&old, main).into_bytes();
            }
        }
    }
    let out = dir.join(format!("repaired.{ext}"));
    let mut w = zip::ZipWriter::new(std::fs::File::create(&out)?);
    for (name, data) in parts {
        w.start_file(name, zip::write::SimpleFileOptions::default())?;
        w.write_all(&data)?;
    }
    w.finish()?;
    Ok(out)
}
