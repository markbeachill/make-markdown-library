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

#[derive(Clone, Default)]
pub struct Page {
    pub words: Vec<(String, [f32; 4], f32)>,
    pub text: String,
    /// Average certainty from 0 to 1.
    pub confidence: f32,
    /// How far Tesseract found the lines turned clockwise.
    turned: u16,
}

/// Below this, a page is mostly handwriting, faint or not text at all.
pub const POOR: f32 = 0.6;

impl Page {
    pub fn is_poor(&self) -> bool {
        self.confidence < POOR
    }

    /// The text worth keeping. On a poor page that is only the lines that were
    /// read with some certainty, such as the printed parts of a form.
    pub fn good_text(&self) -> String {
        if !self.is_poor() {
            return tidy(&self.text);
        }
        let mut lines: Vec<Vec<&(String, [f32; 4], f32)>> = vec![];
        for w in &self.words {
            match lines.last_mut() {
                Some(line) if w.1[0] >= line.last().unwrap().1[0] => line.push(w),
                _ => lines.push(vec![w]),
            }
        }
        let letters = |w: &(String, [f32; 4], f32)| w.0.chars().filter(|c| c.is_alphanumeric()).count() as f32;
        let sure = |words: &[&(String, [f32; 4], f32)]| {
            let total: f32 = words.iter().map(|w| letters(w)).sum();
            total >= 3.0 && words.iter().map(|w| letters(w) * w.2).sum::<f32>() / total > 0.75
        };
        let mut kept: Vec<String> = vec![];
        for line in &lines {
            // A printed question is often followed by a handwritten answer.
            let runs: Vec<&[&(String, [f32; 4], f32)]> =
                if sure(line) { vec![line] } else { line.split(|w| w.2 < 0.8).filter(|r| r.len() >= 3).collect() };
            for r in runs.into_iter().filter(|r| sure(r)) {
                kept.push(r.iter().map(|w| w.0.trim()).collect::<Vec<_>>().join(" "));
            }
        }
        kept.join("\n")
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

/// Lines that run up or down the page have words that are taller than wide.
/// The order of the words then says which way the page is turned.
fn direction(words: &[(String, [f32; 4], f32)]) -> u16 {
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
