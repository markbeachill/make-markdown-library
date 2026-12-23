//! Reading words from pictures with Tesseract, including pages scanned sideways.

use anyhow::{Context, Result, bail};
use image::GrayImage;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use xberg_tesseract::{TessPageIteratorLevel, TessPageSegMode, TesseractAPI};

#[derive(Clone)]
pub struct Reader {
    data_dir: PathBuf,
    language: String,
}

/// A word, where it is (left, top, right, bottom), and how certain it is.
type Word = (String, [f32; 4], f32);

#[derive(Clone, Default)]
pub struct Page {
    pub words: Vec<Word>,
    pub text: String,
    /// Average certainty from 0 to 1.
    pub confidence: f32,
    /// How much of the page has writing or drawing on it that gave no words.
    unread: f32,
    /// How far Tesseract found the lines turned clockwise.
    turned: u16,
}

/// Below this, a page is mostly handwriting, faint or not text at all.
pub const POOR: f32 = 0.6;

impl Page {
    pub fn is_poor(&self) -> bool {
        self.confidence < POOR
    }

    /// Much is written or drawn on the page, but at most a few labels could be read.
    pub fn is_unread(&self) -> bool {
        let letters = letters(&self.words.iter().collect::<Vec<_>>());
        (letters == 0.0 && self.unread > 0.003) || (letters < 150.0 && self.unread > 0.08)
    }

    /// The text worth keeping, and whether any was left out. On a poor page that
    /// is only what was read with some certainty, such as the printed parts of a form.
    pub fn good_text(&self) -> (String, bool) {
        let mut words = self.words.iter();
        let (mut out, mut left_out) = (String::new(), false);
        for line in self.text.lines() {
            let line: Vec<&Word> = line.split_whitespace().filter_map(|_| words.next()).collect();
            let kept: Vec<&[&Word]> = if sure(&line) > if self.is_poor() { 0.8 } else { 0.5 } {
                vec![&line]
            } else if !self.is_poor() && long_words(&line) {
                // Dense typing scores badly, but nonsense seldom has long words.
                vec![&line]
            } else if letters(&line) < 2.0 {
                // Page numbers, dashes and gaps.
                if self.is_poor() && !line.is_empty() { vec![] } else { vec![&line] }
            } else {
                // A printed question is often followed by a handwritten answer.
                left_out = true;
                line.split(|w| w.2 < 0.88).filter(|r| r.len() >= 3 && sure(r) > 0.9).collect()
            };
            for r in kept {
                out.push_str(&r.iter().map(|w| w.0.trim()).collect::<Vec<_>>().join(" "));
                out.push('\n');
            }
        }
        (tidy(&out), left_out)
    }

    /// How much this looks like real writing: certain, reasonably long words.
    fn strength(&self) -> f32 {
        self.words
            .iter()
            .filter(|(w, _, c)| *c > 0.6 && w.chars().filter(|c| c.is_alphabetic()).count() >= 3)
            .map(|(w, _, c)| c * w.chars().count() as f32)
            .sum()
    }
}

thread_local! {
    static API: RefCell<Option<(String, TesseractAPI)>> = const { RefCell::new(None) };
}

impl Reader {
    /// Get the language files ready. English is built in; others are fetched
    /// once from the Tesseract project and then work offline.
    pub fn new(home: &Path, languages: &[String], best: bool) -> Result<Self> {
        let data_dir = home.join("ocr-languages").join(if best { "best" } else { "fast" });
        std::fs::create_dir_all(&data_dir)?;
        let mut used = vec![];
        for lang in languages {
            let lang = lang.trim();
            if lang.is_empty() || !lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                bail!("\"{lang}\" is not an OCR language code. Use codes such as eng, fra or deu.");
            }
            let file = data_dir.join(format!("{lang}.traineddata"));
            if !file.exists() {
                let bytes = match xberg_tesseract::bundled_eng_traineddata() {
                    Some(b) if lang == "eng" && !best => b.to_vec(),
                    _ => fetch(lang, best)?,
                };
                mdlib_engine::util::write_atomic(&file, &bytes)?;
            }
            used.push(lang.to_string());
        }
        Ok(Self { data_dir, language: used.join("+") })
    }

    pub fn read(&self, img: &GrayImage, dpi: u32) -> Result<Page> {
        let key = format!("{}|{}", self.data_dir.display(), self.language);
        API.with_borrow_mut(|slot| {
            if slot.as_ref().is_none_or(|(k, _)| *k != key) {
                let api = TesseractAPI::new()?;
                api.init(&self.data_dir, &self.language)
                    .with_context(|| format!("the OCR language files for {} could not be loaded", self.language))?;
                *slot = Some((key, api));
            }
            let api = &slot.as_ref().unwrap().1;
            api.set_page_seg_mode(TessPageSegMode::PSM_AUTO)?;
            api.set_image(img.as_raw(), img.width() as i32, img.height() as i32, 1, img.width() as i32)?;
            api.set_source_resolution(dpi.clamp(70, 1200) as i32)?;
            api.recognize()?;
            let mut page = Page { text: api.get_utf8_text().unwrap_or_default(), ..Default::default() };
            if let Ok(iter) = api.get_iterator() {
                loop {
                    if let Ok((text, l, t, r, b, conf)) = iter.get_word_with_bounds()
                        && !text.trim().is_empty()
                    {
                        page.words.push((text, [l as f32, t as f32, r as f32, b as f32], conf / 100.0));
                    }
                    if !matches!(iter.next(TessPageIteratorLevel::RIL_WORD), Ok(true)) {
                        break;
                    }
                }
            }
            // The text and the words must agree for lines to be judged by their words.
            if page.text.split_whitespace().ne(page.words.iter().map(|w| w.0.trim())) {
                page.text = lines_of(&page.words);
            }
            page.unread = unread(img, &page.words);
            bars(&mut page);
            page.turned = direction(&page.words);
            if !page.words.is_empty() {
                page.confidence = page.words.iter().map(|w| w.2).sum::<f32>() / page.words.len() as f32;
            }
            Ok(page)
        })
    }

    /// Read a page, turning it when it is clearly sideways or upside down.
    /// The angle is how far the content appears turned clockwise.
    pub fn read_any_way_up(&self, img: &GrayImage, dpi: u32) -> Result<(u16, Page)> {
        let turn = |img: &GrayImage, angle: u16| match angle {
            90 => image::imageops::rotate270(img),
            270 => image::imageops::rotate90(img),
            _ => image::imageops::rotate180(img),
        };
        let upright = self.read(img, dpi)?;
        if upright.confidence > 0.75 && upright.words.len() >= 5 {
            // Tesseract can read turned lines, but their positions are then
            // turned too, so read the page again the right way up.
            if upright.turned == 0 {
                return Ok((0, upright));
            }
            let again = self.read(&turn(img, upright.turned), dpi)?;
            if again.turned == 0 && again.confidence > 0.7 {
                return Ok((upright.turned, again));
            }
        }
        // Half the size is enough to see which way up a page is, and much faster.
        let small = if img.width().max(img.height()) > 2000 {
            Some(image::imageops::resize(img, img.width() / 2, img.height() / 2, image::imageops::FilterType::Triangle))
        } else {
            None
        };
        let (trial, trial_dpi) = small.as_ref().map(|s| (s, dpi / 2)).unwrap_or((img, dpi));
        let mut best = (0, upright.strength());
        for angle in [90u16, 270, 180] {
            let page = self.read(&turn(trial, angle), trial_dpi)?;
            let strength = page.strength();
            // Only turn a page when the other way up reads much better.
            if page.turned == 0 && strength > 40.0 && strength > best.1 * 1.5 {
                best = (angle, strength);
                if page.confidence > 0.8 {
                    break;
                }
            }
        }
        if best.0 == 0 {
            return Ok((0, upright));
        }
        Ok((best.0, self.read(&turn(img, best.0), dpi)?))
    }
}

/// How certain a run of words is, counting long words for more.
fn sure(words: &[&Word]) -> f32 {
    words.iter().map(|w| letters(&[w]) * w.2).sum::<f32>() / letters(words).max(2.0)
}

fn long_words(words: &[&Word]) -> bool {
    let all = letters(words);
    let long: Vec<&Word> = words.iter().copied().filter(|w| letters(&[w]) >= 5.0).collect();
    all >= 15.0 && letters(&long) >= all * 0.6
}

fn letters(words: &[&Word]) -> f32 {
    words.iter().flat_map(|w| w.0.chars()).filter(|c| c.is_alphanumeric()).count() as f32
}

fn lines_of(words: &[Word]) -> String {
    let mut out = String::new();
    let mut last = f32::MAX;
    for (w, b, _) in words {
        if !out.is_empty() {
            out.push(if b[0] >= last { ' ' } else { '\n' });
        }
        out.push_str(&w.split_whitespace().collect::<String>());
        last = b[0];
    }
    out
}

/// The share of the page, in small cells, that has pen strokes, type or drawing
/// outside the words that were read. Ruled lines, folds and dark edges do not count.
fn unread(img: &GrayImage, words: &[Word]) -> f32 {
    const COLS: u32 = 40;
    const ROWS: u32 = 56;
    let (w, h) = img.dimensions();
    let (cw, ch) = (w / COLS, h / ROWS);
    if cw < 4 || ch < 4 {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    for p in img.pixels().step_by(7) {
        counts[p.0[0] as usize] += 1;
    }
    let total: u32 = counts.iter().sum();
    let mut seen = 0;
    let paper = counts.iter().position(|c| { seen += c; seen * 2 >= total }).unwrap_or(255);
    let dark = paper.saturating_sub(50) as u8;
    let mut found = 0;
    for (cx, cy) in (2..COLS - 2).flat_map(|x| (2..ROWS - 2).map(move |y| (x, y))) {
        let (x0, y0) = (cx * cw, cy * ch);
        let (l, t, r, b) = (x0 as f32, y0 as f32, (x0 + cw) as f32, (y0 + ch) as f32);
        if words.iter().any(|(_, o, _)| o[0] < r && o[2] > l && o[1] < b && o[3] > t) {
            continue;
        }
        let is_dark = |x: u32, y: u32| img.get_pixel(x0 + x, y0 + y).0[0] < dark;
        // Rows and columns that are dark nearly all the way are ruled lines or shadows.
        let clear_rows: Vec<u32> = (0..ch).filter(|y| (0..cw).filter(|x| is_dark(*x, *y)).count() < cw as usize * 4 / 5).collect();
        let clear_cols: Vec<u32> = (0..cw).filter(|x| (0..ch).filter(|y| is_dark(*x, *y)).count() < ch as usize * 4 / 5).collect();
        let hr = clear_rows.iter().filter(|y| clear_cols.iter().any(|x| is_dark(*x, **y))).count() as f32;
        let hc = clear_cols.iter().filter(|x| clear_rows.iter().any(|y| is_dark(**x, *y))).count() as f32;
        let n = clear_rows.iter().map(|y| clear_cols.iter().filter(|x| is_dark(**x, *y)).count()).sum::<usize>();
        // What is left of a solid shape fills the box around it; writing does not.
        if hr > ch as f32 * 0.3 && hc > cw as f32 * 0.3 && (n as f32) < hr * hc * 0.6 {
            found += 1;
        }
    }
    found as f32 / ((COLS - 4) * (ROWS - 4)) as f32
}

/// In plain typefaces a capital I looks like an upright bar. Put it back, unless
/// the bars stand above each other as the lines of a table do.
fn bars(page: &mut Page) {
    // Words that follow "I" but hardly ever start a table cell.
    const AFTER: &str = " am was have had has will would can could do did don't didn't can't couldn't wouldn't won't haven't \
        wasn't think thought know knew want wanted need needed feel felt got get just also really hope wish said say \
        should may might must shall agree believe understand suppose guess mean see saw went \
        began started said sent took made found gave came told asked worked attended completed enjoyed learned learnt wrote \
        received 'm 've 'll 'd ";
    let at: Vec<f32> = page.words.iter().filter(|w| w.0.trim() == "|").map(|w| w.1[0]).collect();
    let old = std::mem::take(&mut page.words);
    let mut lines: Vec<Vec<String>> = vec![];
    let mut i = 0;
    for line in page.text.lines() {
        let mut out = vec![];
        for _ in line.split_whitespace() {
            let Some(w) = old.get(i) else { break };
            i += 1;
            let clean = |w: &str| w.trim().trim_end_matches([',', '.']).replace('’', "'");
            let word = clean(&w.0);
            let bar = word.strip_prefix('|').is_some_and(|rest| {
                let next = if rest.is_empty() { old.get(i).map(|w| clean(&w.0)).unwrap_or_default() } else { rest.to_string() };
                let column = at.iter().filter(|x| (*x - w.1[0]).abs() < 12.0).count() >= 3;
                AFTER.contains(&format!(" {next} "))
                    || (rest.is_empty() && !column && next.starts_with(|c: char| c.is_ascii_lowercase()) && next != "of")
            });
            let rest = w.0.trim().trim_start_matches('|');
            let new = match (bar, rest) {
                (false, _) => vec![w.0.trim().to_string()],
                (true, r) if r.is_empty() || r.starts_with(['\'', '’']) => vec![format!("I{r}")],
                // The bar was joined to the next word, as in "|am".
                (true, r) => vec!["I".into(), r.to_string()],
            };
            for n in new {
                page.words.push((n.clone(), w.1, w.2));
                out.push(n);
            }
        }
        lines.push(out);
    }
    page.text = lines.iter().map(|l| l.join(" ")).collect::<Vec<_>>().join("\n");
}

/// Lines that run up or down the page have words that are taller than wide.
/// The order of the words then says which way the page is turned.
fn direction(words: &[Word]) -> u16 {
    let long: Vec<&[f32; 4]> = words.iter().filter(|w| w.0.chars().count() >= 4).map(|w| &w.1).collect();
    let tall = long.iter().filter(|b| b[3] - b[1] > b[2] - b[0]).count();
    if long.len() < 4 || tall * 3 < long.len() * 2 {
        return 0;
    }
    let down = long.windows(2).filter(|w| w[1][1] > w[0][1]).count();
    if down * 2 >= long.len() - 1 { 90 } else { 270 }
}

fn fetch(lang: &str, best: bool) -> Result<Vec<u8>> {
    let set = if best { "tessdata_best" } else { "tessdata_fast" };
    let url = format!("https://raw.githubusercontent.com/tesseract-ocr/{set}/main/{lang}.traineddata");
    let get = || -> Result<Vec<u8>> {
        Ok(ureq::get(&url).call()?.body_mut().with_config().limit(80_000_000).read_to_vec()?)
    };
    get().with_context(|| {
        format!("the OCR language \"{lang}\" is not on this PC and could not be downloaded. Check the code and your connection")
    })
}

/// Load a picture as grey, enlarging small ones, which Tesseract reads poorly.
pub fn load_gray(path: &Path) -> Result<GrayImage> {
    let img = image::ImageReader::open(path)?.with_guessed_format()?.decode().context("the picture could not be opened")?;
    let long = img.width().max(img.height());
    let img = if long < 1000 {
        img.resize(img.width() * 2, img.height() * 2, image::imageops::FilterType::CatmullRom)
    } else if long > 6000 {
        img.resize(6000, 6000, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    // Transparent areas become white rather than black.
    let rgba = img.to_rgba8();
    Ok(GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(|v| v as u32);
        let luma = (r * 299 + g * 587 + b * 114) / 1000;
        image::Luma([((luma * a + 255 * (255 - a)) / 255) as u8])
    }))
}

/// Join the lines of a paragraph, and drop the noise around them.
pub fn tidy(text: &str) -> String {
    text.split("\n\n")
        .map(|para| para.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"))
        .filter(|p| p.chars().filter(|c| c.is_alphanumeric()).count() >= 2)
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(lines: &[&[(&str, f32)]]) -> Page {
        let mut p = Page::default();
        for (y, line) in lines.iter().enumerate() {
            for (x, (w, c)) in line.iter().enumerate() {
                p.words.push((w.to_string(), [x as f32 * 100.0, y as f32 * 40.0, x as f32 * 100.0 + 80.0, y as f32 * 40.0 + 30.0], *c));
            }
        }
        p.text = lines_of(&p.words);
        p.confidence = p.words.iter().map(|w| w.2).sum::<f32>() / p.words.len() as f32;
        p
    }

    #[test]
    fn a_bar_read_for_a_capital_i_is_put_right() {
        let mut p = page(&[&[("When", 0.9), ("|", 0.9), ("began", 0.9)], &[("|", 0.9), ("was", 0.9), ("|'m", 0.9), ("|am", 0.9)]]);
        bars(&mut p);
        assert_eq!(p.text, "When I began\nI was I'm I am");
        let row: &[(&str, f32)] = &[("Name", 0.9), ("|", 0.9), ("age", 0.9)];
        let mut p = page(&[row, row, row]);
        bars(&mut p);
        assert_eq!(p.text, "Name | age\nName | age\nName | age");
    }

    #[test]
    fn nonsense_between_printed_lines_is_left_out() {
        let typed: &[(&str, f32)] = &[("Please", 0.96), ("answer", 0.95), ("below", 0.96)];
        let hand: &[(&str, f32)] = &[("wnl", 0.3), ("oe", 0.2), ("trhs", 0.4)];
        let p = page(&[typed, hand, typed, typed]);
        assert!(!p.is_poor());
        assert_eq!(p.good_text(), ("Please answer below\nPlease answer below\nPlease answer below".into(), true));
        assert_eq!(page(&[typed]).good_text(), ("Please answer below".into(), false));
    }

    #[test]
    fn a_page_with_writing_is_told_from_a_blank_one() {
        let mut img = GrayImage::from_pixel(1000, 1400, image::Luma([240]));
        // Ruled lines, a fold and a dark strip are not writing.
        for (x, y) in (0..1000).flat_map(|x| (0..1400).map(move |y| (x, y))) {
            if y % 60 < 2 || (500..504).contains(&x) || (910..960).contains(&x) {
                img.put_pixel(x, y, image::Luma([20]));
            }
        }
        assert_eq!(unread(&img, &[]), 0.0);
        for i in 0..8000u32 {
            let (x, y) = (150 + i % 640, 200 + (i / 640) * 60 + (((i as f32) / 9.0).sin() * 20.0 + 20.0) as u32);
            for d in 0..4 {
                img.put_pixel(x, y + d, image::Luma([40]));
            }
        }
        assert!(unread(&img, &[]) > 0.08, "{}", unread(&img, &[]));
        // Once words cover it, nothing is left unread.
        assert_eq!(unread(&img, &[("x".into(), [0.0, 0.0, 1000.0, 1400.0], 1.0)]), 0.0);
    }

    #[test]
    fn dense_typing_is_kept_even_when_uncertain() {
        let typed: &[(&str, f32)] = &[("Please", 0.96), ("answer", 0.95), ("below", 0.96)];
        let dense: &[(&str, f32)] = &[("thecouncilagreedthatthewallshouldberepaired", 0.3)];
        let p = page(&[typed, dense, typed, typed]);
        assert!(p.good_text().0.contains("councilagreed"));
    }
}
