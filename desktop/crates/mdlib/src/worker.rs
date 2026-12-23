//! The worker process: does one conversion at a time, on request.

use crate::{external, ocr, repair, text};
use anyhow::{Context, Result, bail};
use liteparse::config::{ImageMode, LiteParseConfig, OutputFormat as LiteFormat};
use liteparse::parser::{LiteParse, ParseResult};
use liteparse::types::PdfInput;
use mdlib_engine::config::Home;
use mdlib_engine::proto::*;
use mdlib_engine::util;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

static RUNTIME: LazyLock<tokio::runtime::Runtime> =
    LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime"));

pub fn serve() -> Result<()> {
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: Request = serde_json::from_str(&line)?;
        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&req)))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the converter crashed on this file")))
            .unwrap_or_else(|e| Reply { error: util::clip(&format!("{e:#}"), 600), ..Default::default() });
        std::fs::write(&req.reply_to, serde_json::to_vec(&reply)?)?;
        let mut out = std::io::stdout().lock();
        writeln!(out, "\n{DONE_MARK}{}", req.id)?;
        out.flush()?;
    }
    Ok(())
}

pub fn handle(req: &Request) -> Result<Reply> {
    std::fs::create_dir_all(&req.work_dir)?;
    let mut reply = match &req.op {
        Op::Convert { tool } => convert(tool, req)?,
        Op::ReadPicture => read_picture(&req.path, &req.options)?,
        Op::SnapshotPages { max_chars, dpi } => snapshots(req, *max_chars, *dpi)?,
    };
    reply.ok = true;
    Ok(reply)
}

fn convert(tool: &str, req: &Request) -> Result<Reply> {
    let ext = util::ext_of(&req.path.to_string_lossy());
    let o = &req.options;
    let time = Duration::from_secs(o.timeout_secs.max(5));
    let command = || o.command.clone().with_context(|| format!("{tool} is not installed on this PC"));
    match tool {
        "text" => {
            let (text, encoding) = text::convert(&req.path, &ext)?;
            let mut r = Reply { text, tool_version: mdlib_engine::VERSION.into(), ..Default::default() };
            if encoding != "UTF-8" {
                r.warnings.push(format!("text was stored as {encoding}"));
            }
            Ok(r)
        }
        "webpage" => webpage(&req.path),
        "ocr" => {
            let page = read_picture(&req.path, o)?;
            Ok(Reply {
                text: format!("![](mdpic:0)\n\n{}", page.text),
                pictures: vec![Picture { n: 0, file: req.path.clone(), ..Default::default() }],
                ..page
            })
        }
        "xberg" => xberg(&req.path, &ext, req),
        "liteparse" => liteparse(&req.path, req),
        "libreoffice" => {
            let made = external::libreoffice(&command()?, &req.path, time, &req.work_dir)?;
            let made_ext = util::ext_of(&made.to_string_lossy());
            let mut r = if made_ext == "pdf" { liteparse(&made, req)? } else { xberg(&made, &made_ext, req)? };
            r.tool_version = "with Xberg".into();
            Ok(r)
        }
        _ => {
            let text = external::custom(&command()?, &req.path, time, &req.work_dir)?;
            Ok(Reply { text, ..Default::default() })
        }
    }
}

fn merge<T: serde::Serialize + serde::de::DeserializeOwned>(base: &T, extra: &serde_json::Value, name: &str) -> Result<T> {
    fn deep(a: &mut serde_json::Value, b: &serde_json::Value) {
        match (a, b) {
            (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
                for (k, v) in b {
                    deep(a.entry(k.clone()).or_insert(serde_json::Value::Null), v);
                }
            }
            (a, b) => *a = b.clone(),
        }
    }
    let mut v = serde_json::to_value(base)?;
    deep(&mut v, extra);
    serde_json::from_value(v).with_context(|| format!("{name} did not accept the advanced settings"))
}

// ---------------------------------------------------------------- Xberg

fn xberg_config(o: &Options, plain: bool) -> Result<xberg::ExtractionConfig> {
    let mut c = xberg::ExtractionConfig {
        use_cache: false,
        disable_ocr: true,
        output_format: xberg::OutputFormat::Markdown,
        escape_markdown: false,
        extraction_timeout_secs: Some(o.timeout_secs.max(5)),
        ..Default::default()
    };
    let mut json = serde_json::json!({
        "concurrency": { "max_threads": o.threads.max(1) },
        "pdf_options": { "extract_tables": o.pdf_tables, "passwords": o.passwords, "extract_images": o.want_pictures },
    });
    if o.want_pictures && !plain {
        json["images"] = serde_json::json!({ "extract_images": true, "inject_placeholders": true });
    }
    if o.keep_headers_footers {
        json["content_filter"] = serde_json::json!({ "include_headers": true, "include_footers": true });
    }
    if o.max_pages > 0 {
        json["security_limits"] = serde_json::Value::Null;
    }
    c = merge(&c, &json, "Xberg")?;
    if let Some(extra) = &o.xberg {
        c = merge(&c, extra, "Xberg")?;
    }
    Ok(c)
}

fn xberg(path: &Path, ext: &str, req: &Request) -> Result<Reply> {
    let config = xberg_config(&req.options, false)?;
    let run = |p: &Path| -> Result<xberg::ExtractedDocument> {
        let input = xberg::ExtractInput {
            kind: xberg::ExtractInputKind::Uri,
            uri: Some(p.to_string_lossy().into_owned()),
            bytes: None, mime_type: None, filename: None, config: None,
        };
        let r = RUNTIME.block_on(xberg::extract(input, &config)).map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some(e) = r.errors.first() {
            bail!("{}", e.message);
        }
        r.results.into_iter().next().context("nothing was found in the file")
    };
    let mut warnings = vec![];
    let office = matches!(ext, "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "pptm");
    let doc = match run(path) {
        Ok(d) if office && d.content.trim().is_empty() => {
            repair::office(path, &req.work_dir).and_then(|p| run(&p)).unwrap_or(d)
        }
        Ok(d) => d,
        Err(e) if office => {
            let fixed = repair::office(path, &req.work_dir).and_then(|p| run(&p)).map_err(|_| e)?;
            warnings.push("the file was irregular and was repaired in a temporary copy".into());
            fixed
        }
        Err(e) => return Err(e),
    };
    for w in &doc.processing_warnings {
        if w.source != "ocr" {
            warnings.push(util::clip(&w.message, 200));
        }
    }
    let mut r = Reply {
        title: doc.metadata.title.clone().unwrap_or_default().trim().to_string(),
        pages: doc.counts.pages,
        tool_version: xberg_version().into(),
        warnings,
        ..Default::default()
    };
    let mut names = HashMap::new();
    for (i, img) in doc.images.iter().flatten().enumerate() {
        let ext = img.format.to_lowercase();
        let ext = if ext.is_empty() || !ext.chars().all(|c| c.is_ascii_alphanumeric()) { "bin".into() } else { ext };
        let file = req.work_dir.join(format!("xberg-{i}.{ext}"));
        if img.data.is_empty() || std::fs::write(&file, &img.data).is_err() {
            continue;
        }
        names.insert(img.image_index as usize, i);
        let alt = img.description.clone().or(img.caption.clone()).unwrap_or_default();
        r.pictures.push(Picture { n: i, file, page: img.page_number, alt, ..Default::default() });
    }
    static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(image_(\d+)\.\w+\)").unwrap());
    r.text = REF
        .replace_all(&doc.content, |c: &regex::Captures| {
            match c[2].parse().ok().and_then(|n: usize| names.get(&n)) {
                Some(n) => format!("![{}](mdpic:{n})", &c[1]),
                None => String::new(),
            }
        })
        .into_owned();
    if matches!(ext, "html" | "htm") {
        let whole = text::visible_words(&text::decode(&std::fs::read(path)?).0);
        let got = r.text.split_whitespace().count();
        if whole > 40 && got * 2 < whole {
            r.warnings.push(format!("{INCOMPLETE}only {got} of about {whole} words on the page were found"));
        }
    }
    Ok(r)
}

fn xberg_version() -> &'static str {
    "1.5.5"
}

fn webpage(path: &Path) -> Result<Reply> {
    use html_to_markdown_rs::{ConversionOptions, convert};
    let html = text::decode(&std::fs::read(path)?).0;
    let mut o = ConversionOptions::default();
    o.preprocessing.enabled = false;
    o.skip_images = true;
    o.extract_metadata = false;
    let out = convert(&html, o).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(Reply { text: out.content.unwrap_or_default(), tool_version: mdlib_engine::VERSION.into(), ..Default::default() })
}

// ---------------------------------------------------------------- LiteParse

struct Lite<'a> {
    base: LiteParseConfig,
    bytes: Vec<u8>,
    options: &'a Options,
}

impl<'a> Lite<'a> {
    fn new(path: &Path, req: &'a Request, pictures: bool) -> Result<Self> {
        let o = &req.options;
        let mut base = LiteParseConfig {
            ocr_enabled: false,
            ocr_language: "eng".into(),
            output_format: LiteFormat::Markdown,
            quiet: true,
            continue_on_page_error: true,
            ocr_failure_fatal: false,
            num_workers: o.threads.max(1),
            max_pages: if o.max_pages > 0 { o.max_pages } else { usize::MAX },
            extract_links: o.keep_links,
            keep_headers_footers: o.keep_headers_footers,
            image_mode: if pictures { ImageMode::Placeholder } else { ImageMode::Off },
            extract_images: pictures,
            dpi: Some(o.ocr_dpi.clamp(100, 600) as f32),
            ..Default::default()
        };
        if let Some(extra) = &o.liteparse {
            base = merge(&base, extra, "LiteParse")?;
        }
        Ok(Self { base, bytes: std::fs::read(path)?, options: o })
    }

    /// Parse, trying each stored password when the file is locked.
    fn parse(&mut self, config: LiteParseConfig) -> Result<ParseResult> {
        let mut attempts = vec![self.base.password.clone()];
        attempts.extend(self.options.passwords.iter().cloned().map(Some));
        let mut last = None;
        for password in attempts {
            let p = LiteParse::new(LiteParseConfig { password: password.clone(), ..config.clone() });
            match RUNTIME.block_on(p.parse_input(PdfInput::Bytes(self.bytes.clone()))) {
                Ok(r) => {
                    self.base.password = password;
                    return Ok(r);
                }
                Err(e) => {
                    let locked = e.to_string().to_lowercase().contains("password");
                    last = Some(e.to_string());
                    if !locked {
                        break;
                    }
                }
            }
        }
        let e = last.unwrap_or_default();
        if e.to_lowercase().contains("password") {
            bail!("the PDF is locked with a password. Add the password under Converting in the job's settings");
        }
        bail!("{e}")
    }
}

fn plain_chars(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).count()
}

fn liteparse(path: &Path, req: &Request) -> Result<Reply> {
    let o = &req.options;
    let mut lite = Lite::new(path, req, o.want_pictures)?;
    let config = lite.base.clone();
    let result = lite.parse(config.clone())?;
    let mut warnings: Vec<String> = result
        .page_errors
        .iter()
        .map(|e| format!("page {} could not be read", e.page_number))
        .collect();

    let wanted: Vec<u32> = result
        .pages
        .iter()
        .filter(|p| o.ocr == "force" || (o.ocr != "off" && plain_chars(&p.text) < 50))
        .map(|p| p.page_number as u32)
        .collect();
    let read = if wanted.is_empty() { HashMap::new() } else { read_pages(&lite, &wanted, req)? };
    let turned = read.values().filter(|r| r.angle != 0).count();
    if turned > 0 {
        warnings.push(format!("{turned} sideways page(s) were turned upright"));
    }
    let unread = read.values().filter(|r| r.page.is_unread()).count();
    if unread > 0 {
        warnings.push(format!("most of {unread} page(s) could not be read"));
    }
    ocr_warnings(&mut warnings, read.len(), read.values().map(|r| (r.page.confidence, r.page.words.len())));

    let mut r = Reply {
        pages: result.total_pages as usize,
        tool_version: "2.26.0".into(),
        warnings,
        ..Default::default()
    };
    // The picture of a scanned page adds nothing once the page has been read well.
    let on_page = |n: u32| result.images.iter().filter(|i| i.page == n).count();
    let well_read = |n: u32| read.get(&n).is_some_and(|r| !r.page.is_poor() && !r.page.good_text().1 && plain_chars(&r.page.text) > 150);
    let mut names = HashMap::new();
    let kept = result.images.iter().filter(|i| i.duplicate_of.is_none() && !(on_page(i.page) == 1 && well_read(i.page)));
    for (i, img) in kept.enumerate() {
        let file = req.work_dir.join(format!("liteparse-{i}.{}", img.format));
        if std::fs::write(&file, img.bytes.as_slice()).is_err() {
            continue;
        }
        names.insert(img.name.clone(), i);
        names.insert(format!("img_{}.{}", img.id, img.format), i);
        let already_read = read.contains_key(&img.page);
        r.pictures.push(Picture { n: i, file, page: Some(img.page), alt: String::new(), already_read });
    }
    static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\((img_[^)\s]+)\)").unwrap());
    let link = |text: &str| {
        REF.replace_all(text, |c: &regex::Captures| match names.get(&c[2]) {
            Some(n) => format!("![{}](mdpic:{n})", &c[1]),
            None => String::new(),
        })
        .into_owned()
    };
    if read.is_empty() {
        r.text = link(&result.text);
        return Ok(r);
    }
    // The words come from the OCR itself. Laying them out again as if they were
    // the PDF's own text loses words and invents tables.
    let mut parts = vec![];
    for p in &result.pages {
        let n = p.page_number as u32;
        let Some(ocr) = read.get(&n) else {
            parts.push(link(&p.markdown));
            continue;
        };
        let (text, left_out) = ocr.page.good_text();
        let unread = ocr.page.is_unread();
        if unread {
            parts.push(format!("> Most of page {n} could not be read. It may be handwriting or a picture."));
        } else if ocr.page.is_poor() && !ocr.page.words.is_empty() {
            parts.push(format!(
                "> Page {n} was hard to read ({:.0}% sure). Parts that could not be read, such as handwriting, are left out here.",
                ocr.page.confidence * 100.0
            ));
        } else if left_out {
            parts.push(format!("> Some lines on page {n} could not be read, such as handwriting or a logo. They are left out here."));
        }
        parts.push(text);
        let own = result.images.iter().filter(|i| i.page == n).filter_map(|i| names.get(&i.name));
        parts.extend(own.map(|i| format!("![](mdpic:{i})")));
        if (unread || left_out) && o.want_pictures && on_page(n) == 0 {
            let i = r.pictures.len();
            r.pictures.push(Picture { n: i, file: ocr.file.clone(), page: Some(n), alt: String::new(), already_read: true });
            parts.push(format!("![](mdpic:{i})"));
        }
    }
    parts.retain(|p| !p.trim().is_empty());
    r.text = parts.join("\n\n");
    Ok(r)
}

struct ReadPage {
    angle: u16,
    page: ocr::Page,
    /// The page as a picture.
    file: PathBuf,
}

/// Turn pages into pictures and read the words in them, several at a time.
fn read_pages(lite: &Lite, pages: &[u32], req: &Request) -> Result<HashMap<u32, ReadPage>> {
    let o = &req.options;
    let reader = ocr::Reader::new(&Home::default_location()?.0, &o.ocr_languages, o.ocr_best_models)?;
    let dpi = o.ocr_dpi.clamp(100, 600);
    let parser = LiteParse::new(LiteParseConfig { dpi: Some(dpi as f32), ..lite.base.clone() });
    let queue = Mutex::new(pages.iter().copied());
    let done = Mutex::new(HashMap::new());
    let one = |page: u32| -> Result<()> {
        let shots = RUNTIME
            .block_on(parser.screenshot_input(PdfInput::Bytes(lite.bytes.clone()), Some(vec![page])))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        for shot in shots {
            let img = image::load_from_memory(&shot.image_bytes)?.to_luma8();
            let (angle, read) = reader.read_any_way_up(&img, dpi)?;
            let file = req.work_dir.join(format!("read-{page}.png"));
            if read.is_unread() || read.good_text().1 {
                image::imageops::resize(&img, img.width() / 2, img.height() / 2, image::imageops::FilterType::Triangle).save(&file)?;
            }
            done.lock().unwrap().insert(page, ReadPage { angle, page: read, file });
        }
        Ok(())
    };
    std::thread::scope(|s| -> Result<()> {
        let jobs: Vec<_> = (0..o.threads.clamp(1, 8).min(pages.len()))
            .map(|_| {
                s.spawn(|| -> Result<()> {
                    loop {
                        let next = queue.lock().unwrap().next();
                        let Some(page) = next else { return Ok(()) };
                        one(page)?;
                    }
                })
            })
            .collect();
        for j in jobs {
            j.join().map_err(|_| anyhow::anyhow!("reading the page pictures failed"))??;
        }
        Ok(())
    })?;
    Ok(done.into_inner().unwrap())
}

fn ocr_warnings(warnings: &mut Vec<String>, pages: usize, results: impl Iterator<Item = (f32, usize)>) {
    let (mut sum, mut words) = (0.0, 0);
    for (conf, n) in results {
        sum += conf * n as f32;
        words += n;
    }
    if words == 0 {
        return;
    }
    let sure = (sum / words as f32 * 100.0).round();
    warnings.push(format!("{pages} page(s) were read with OCR, {sure}% sure"));
    if sure < 65.0 {
        warnings.push(format!("{UNSURE}the OCR text is likely to have many mistakes"));
    }
}

// ---------------------------------------------------------------- Pictures

fn read_picture(path: &Path, o: &Options) -> Result<Reply> {
    if o.ocr == "off" {
        return Ok(Reply { tool_version: mdlib_engine::VERSION.into(), ..Default::default() });
    }
    let reader = ocr::Reader::new(&Home::default_location()?.0, &o.ocr_languages, o.ocr_best_models)?;
    let (_, page) = reader.read_any_way_up(&ocr::load_gray(path)?, 200)?;
    let mut r = Reply { tool_version: "Tesseract".into(), ..Default::default() };
    // Photographs and textures produce scattered nonsense; leave that out.
    if page.confidence >= 0.55 && plain_chars(&page.text) >= 4 {
        r.text = page.good_text().0;
        ocr_warnings(&mut r.warnings, 1, std::iter::once((page.confidence, page.words.len())));
    }
    Ok(r)
}

fn snapshots(req: &Request, max_chars: usize, dpi: u32) -> Result<Reply> {
    let mut lite = Lite::new(&req.path, req, true)?;
    let config = lite.base.clone();
    let parsed = lite.parse(config.clone())?;
    let with_pictures: HashSet<u32> = parsed.images.iter().map(|i| i.page).collect();
    let pages: Vec<u32> = parsed
        .pages
        .iter()
        .filter(|p| {
            plain_chars(&p.text) < max_chars
                && (with_pictures.contains(&(p.page_number as u32)) || p.graphics.len() > 12 || !p.figures.is_empty())
        })
        .map(|p| p.page_number as u32)
        .take(100)
        .collect();
    let mut r = Reply::default();
    if pages.is_empty() {
        return Ok(r);
    }
    let parser = LiteParse::new(LiteParseConfig { dpi: Some(dpi as f32), password: lite.base.password.clone(), ..config });
    let shots = RUNTIME
        .block_on(parser.screenshot_input(PdfInput::Bytes(lite.bytes), Some(pages)))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    for s in shots {
        let file: PathBuf = req.work_dir.join(format!("page-{:04}.png", s.page_num));
        std::fs::write(&file, &s.image_bytes)?;
        r.pictures.push(Picture { n: s.page_num as usize, file, page: Some(s.page_num), ..Default::default() });
    }
    Ok(r)
}
