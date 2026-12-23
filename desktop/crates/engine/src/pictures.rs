//! What happens to the pictures in a document.

use crate::config::Pictures;
use crate::pool::Worker;
use crate::proto::{Op, Options, Picture};
use crate::state::PictureRow;
use crate::util;
use anyhow::Result;
use image::{DynamicImage, GenericImage, GenericImageView, Rgba, RgbaImage};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Stands for the document's picture folder until its final name is known.
pub const FOLDER: &str = "mdfolder:";

#[derive(Debug, Default, Clone)]
pub struct Outcome {
    pub text: String,
    /// Files for the picture folder: (name, where it is now).
    pub files: Vec<(String, PathBuf)>,
    pub rows: Vec<PictureRow>,
    pub warnings: Vec<String>,
}

static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(mdpic:(\d+)\)").unwrap());

struct Kept {
    n: u64,
    id: String,
    file: String,
    page: Option<u32>,
    alt: String,
    text: String,
}

/// Decide what each picture becomes, and put that in its place in the text.
pub fn process(text: &str, found: &[Picture], is_picture_file: bool, c: &Pictures, worker: &mut Worker, scratch: &Path, options: &Options) -> Result<Outcome> {
    let mut out = Outcome::default();
    let mut hashes: HashMap<usize, (String, Vec<u8>)> = HashMap::new();
    let mut uses: HashMap<String, usize> = HashMap::new();
    for p in found {
        if let Ok(data) = std::fs::read(&p.file) {
            let h = util::sha256(&data);
            hashes.insert(p.n, (h, data));
        }
    }
    for m in MARK.captures_iter(text) {
        if let Some((h, _)) = m[2].parse().ok().and_then(|n: usize| hashes.get(&n)) {
            *uses.entry(h.clone()).or_default() += 1;
        }
    }
    let mut by_hash: HashMap<String, Option<usize>> = HashMap::new();
    let mut kept: Vec<Kept> = vec![];
    let mut of_picture: HashMap<usize, Option<usize>> = HashMap::new();
    let mut clutter = 0;
    for p in found {
        let Some((hash, data)) = hashes.get(&p.n) else { continue };
        if let Some(same) = by_hash.get(hash) {
            of_picture.insert(p.n, *same);
            continue;
        }
        let size = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
        let small = size.is_some_and(|(w, h)| w.min(h) < c.min_pixels);
        let repeated = uses.get(hash).copied().unwrap_or(0) >= 4;
        if c.skip_clutter && !is_picture_file && (small || repeated) {
            clutter += 1;
            by_hash.insert(hash.clone(), None);
            of_picture.insert(p.n, None);
            continue;
        }
        let words = if c.read_text && !is_picture_file && !p.already_read && size.is_some_and(|(w, h)| w >= 40 && h >= 16) {
            let r = worker.call(Op::ReadPicture, &p.file, scratch, Options { command: None, ..options.clone() })?;
            if !r.error.is_empty() {
                out.warnings.push(format!("a picture could not be read: {}", r.error));
            }
            r.text
        } else {
            String::new()
        };
        let ext = p.file.extension().and_then(|e| e.to_str()).unwrap_or("png").to_lowercase();
        let n = kept.len() as u64 + 1;
        let file = match p.page {
            Some(page) if page > 0 => format!("picture-{n:03}-page-{page}.{ext}"),
            _ => format!("picture-{n:03}.{ext}"),
        };
        if c.save {
            out.files.push((file.clone(), p.file.clone()));
        }
        by_hash.insert(hash.clone(), Some(kept.len()));
        of_picture.insert(p.n, Some(kept.len()));
        kept.push(Kept { n, id: format!("pic-{}", &hash[..10]), file, page: p.page, alt: clean_alt(&p.alt), text: words });
    }
    let mut placed = HashSet::new();
    let body = MARK.replace_all(text, |m: &regex::Captures| {
        let Some(Some(i)) = m[2].parse().ok().and_then(|n: usize| of_picture.get(&n)).copied() else {
            return String::new();
        };
        if placed.insert(i) { block(&kept[i], c) } else { format!("[Picture {} again]", kept[i].n) }
    });
    out.text = squeeze(&body);
    let loose: Vec<String> = kept.iter().enumerate().filter(|(i, _)| !placed.contains(i)).map(|(_, k)| block(k, c)).collect();
    if !loose.is_empty() && (c.save || kept.iter().any(|k| !k.text.is_empty())) {
        out.text.push_str(&format!("\n\n## Pictures\n\n{}\n", loose.join("\n\n")));
    }
    if clutter > 0 {
        out.warnings.push(format!("{clutter} small or repeated picture(s) such as logos were left out"));
    }
    if c.save && c.contact_sheet && kept.len() > 1 {
        let sheet = scratch.join("contact-sheet.png");
        let files: Vec<(u64, &Path)> = kept.iter().zip(&out.files).map(|(k, f)| (k.n, f.1.as_path())).collect();
        if contact_sheet(&files, &sheet)? {
            out.files.push(("contact-sheet.png".into(), sheet));
            out.text.push_str(&format!("\n\n[All {} pictures on one numbered sheet]({FOLDER}/contact-sheet.png)\n", kept.len()));
        }
    }
    out.rows = kept
        .into_iter()
        .map(|k| PictureRow { n: k.n, id: k.id, file: if c.save { k.file } else { String::new() }, page: k.page, text: k.text, description: String::new() })
        .collect();
    Ok(out)
}

fn clean_alt(alt: &str) -> String {
    // Office fills in names such as "Picture 3" or "image1.png" that say nothing.
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(picture|image|graphic|shape|img|content placeholder)?[\s_-]*\d*(\.\w{2,4})?$").unwrap());
    let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ").replace(['[', ']'], "");
    if NAME.is_match(&alt) { String::new() } else { util::clip(&alt, 300) }
}

fn block(k: &Kept, c: &Pictures) -> String {
    let mut label = format!("Picture {}", k.n);
    if let Some(p) = k.page.filter(|p| *p > 0) {
        label.push_str(&format!(", page {p}"));
    }
    if !k.alt.is_empty() {
        label.push_str(&format!(": {}", k.alt));
    }
    let mut s = if c.save { format!("![{label}]({FOLDER}/{})", k.file) } else { format!("[{label}]") };
    if !k.text.is_empty() {
        s.push_str(&format!("\n\n> **Text in picture {}:** {}", k.n, k.text.replace('\n', "\n> ")));
    }
    // Later description passes find their place by this mark.
    s.push_str(&format!("\n\n<!-- {} -->", k.id));
    s
}

/// Collapse the gaps left by pictures that were taken out.
fn squeeze(s: &str) -> String {
    static GAPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[ \t]*\n([ \t]*\n)+").unwrap());
    GAPS.replace_all(s, "\n\n").trim().to_string()
}

/// Put a description under its picture, replacing an earlier one.
pub fn insert_description(markdown: &str, id: &str, n: u64, description: &str) -> String {
    let mark = format!("<!-- {id} -->");
    let end = format!("<!-- /{id} -->");
    let quoted = description.trim().replace("-->", "→").replace('\n', "\n> ");
    let new = format!("{mark}\n> **Description of picture {n}, written by AI:** {quoted}\n{end}");
    let Some(at) = markdown.find(&mark) else { return markdown.to_string() };
    let after = &markdown[at..];
    let len = after.find(&end).map(|e| e + end.len()).unwrap_or(mark.len());
    format!("{}{new}{}", &markdown[..at], &after[len..])
}

const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 2, 2, 2], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

fn draw_number(img: &mut RgbaImage, x: u32, y: u32, n: u64, scale: u32) {
    let text = n.to_string();
    let (w, h) = (text.len() as u32 * 4 * scale + scale, 7 * scale);
    for (dx, dy) in (0..w).flat_map(|a| (0..h).map(move |b| (a, b))) {
        if x + dx < img.width() && y + dy < img.height() {
            img.put_pixel(x + dx, y + dy, Rgba([20, 60, 120, 255]));
        }
    }
    for (i, d) in text.bytes().enumerate() {
        for (row, bits) in DIGITS[(d - b'0') as usize].iter().enumerate() {
            for col in (0..3u32).filter(|c| bits >> (2 - c) & 1 == 1) {
                for (a, b) in (0..scale).flat_map(|a| (0..scale).map(move |b| (a, b))) {
                    let px = x + scale + i as u32 * 4 * scale + col * scale + a;
                    let py = y + scale + row as u32 * scale + b;
                    if px < img.width() && py < img.height() {
                        img.put_pixel(px, py, Rgba([255, 255, 255, 255]));
                    }
                }
            }
        }
    }
}

fn contact_sheet(files: &[(u64, &Path)], out: &Path) -> Result<bool> {
    const CELL: u32 = 320;
    const GAP: u32 = 12;
    let thumbs: Vec<(u64, DynamicImage)> = files
        .iter()
        .take(200)
        .filter_map(|(n, p)| Some((*n, image::ImageReader::open(p).ok()?.with_guessed_format().ok()?.decode().ok()?.thumbnail(CELL, CELL))))
        .collect();
    if thumbs.len() < 2 {
        return Ok(false);
    }
    let cols = (thumbs.len() as f64).sqrt().ceil().min(6.0) as u32;
    let rows = (thumbs.len() as u32).div_ceil(cols);
    let mut sheet = RgbaImage::from_pixel(cols * (CELL + GAP) + GAP, rows * (CELL + GAP) + GAP, Rgba([255, 255, 255, 255]));
    for (i, (n, t)) in thumbs.iter().enumerate() {
        let (x, y) = (GAP + (i as u32 % cols) * (CELL + GAP), GAP + (i as u32 / cols) * (CELL + GAP));
        let (w, h) = t.dimensions();
        let mut back = RgbaImage::from_pixel(w, h, Rgba([245, 245, 245, 255]));
        image::imageops::overlay(&mut back, &t.to_rgba8(), 0, 0);
        sheet.copy_from(&back, x + (CELL - w) / 2, y + (CELL - h) / 2)?;
        draw_number(&mut sheet, x, y, *n, 5);
    }
    DynamicImage::ImageRgba8(sheet).to_rgb8().save(out)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_can_be_added_and_replaced() {
        let md = "a\n\n<!-- pic-1 -->\n\nb";
        let once = insert_description(md, "pic-1", 1, "A map\nof Leeds");
        assert!(once.contains("written by AI:** A map\n> of Leeds\n<!-- /pic-1 -->\n\nb"));
        let twice = insert_description(&once, "pic-1", 1, "A plan");
        assert!(twice.contains("A plan") && !twice.contains("Leeds") && twice.ends_with("\n\nb"));
        assert_eq!(insert_description(md, "pic-2", 1, "x"), md);
    }

    #[test]
    fn meaningless_names_are_dropped() {
        assert_eq!(clean_alt("Picture 3"), "");
        assert_eq!(clean_alt("image1.png"), "");
        assert_eq!(clean_alt("Map of [Leeds]"), "Map of Leeds");
    }
}
