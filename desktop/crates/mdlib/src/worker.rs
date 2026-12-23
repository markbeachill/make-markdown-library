//! The worker process: does one conversion at a time, on request.

use crate::{external, ocr, repair, text};
use anyhow::{Context, Result, bail};
use liteparse::config::{ImageMode, LiteParseConfig, OutputFormat as LiteFormat, PageOrientationCorrection};
use liteparse::parser::{LiteParse, ParseResult};
use liteparse::types::PdfInput;
use mdlib_engine::config::Home;
use mdlib_engine::proto::*;
use mdlib_engine::util;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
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
        r.pictures.push(Picture { n: i, file, page: img.page_number, alt });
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
    fn parse(&mut self, engine: Option<Arc<ocr::PageReader>>, config: LiteParseConfig) -> Result<ParseResult> {
        let mut attempts = vec![self.base.password.clone()];
        attempts.extend(self.options.passwords.iter().cloned().map(Some));
        let mut last = None;
        for password in attempts {
            let mut p = LiteParse::new(LiteParseConfig { password: password.clone(), ..config.clone() });
            if let Some(e) = &engine {
                p = p.with_ocr_engine(e.clone());
            }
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
            bail!("the PDF is locked with a password. Add the password under Converters in the job");
        }
        bail!("{e}")
    }

    fn angles(found: &HashMap<u32, (u16, ocr::Page)>) -> Vec<PageOrientationCorrection> {
        found
            .iter()
            .filter(|(_, (angle, _))| *angle != 0)
            .map(|(page, (angle, _))| PageOrientationCorrection { page: *page as _, angle: *angle })
            .collect()
    }
}

fn plain_chars(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphanumeric()).count()
}

fn liteparse(path: &Path, req: &Request) -> Result<Reply> {
    let o = &req.options;
    let mut lite = Lite::new(path, req, o.want_pictures)?;
    let config = lite.base.clone();
    let mut result = lite.parse(None, config.clone())?;
    let mut warnings: Vec<String> = result
        .page_errors
        .iter()
        .map(|e| format!("page {} could not be read", e.page_number))
        .collect();

    let wanted: HashSet<u32> = result
        .pages
        .iter()
        .filter(|p| o.ocr == "force" || (o.ocr != "off" && plain_chars(&p.text) < 50))
        .map(|p| p.page_number as u32)
        .collect();
    if !wanted.is_empty() {
        let reader = ocr::Reader::new(&Home::default_location()?.0, &o.ocr_languages, o.ocr_best_models)?;
        let dpi = o.ocr_dpi.clamp(100, 600);
        if o.ocr == "force" {
            return force_ocr(&mut lite, &reader, dpi, &wanted, warnings);
        }
        let fields: HashMap<u32, HashMap<String, String>> = wanted
            .iter()
            .map(|p| (*p, HashMap::from([(ocr::PAGE_FIELD.to_string(), p.to_string())])))
            .collect();
        let ocr_config = LiteParseConfig { ocr_enabled: true, ocr_page_request_fields: fields, ..config };
        let engine = |found, applied| {
            Arc::new(ocr::PageReader { reader: reader.clone(), dpi, pages: wanted.clone(), found: Mutex::new(found), applied })
        };
        let first = engine(HashMap::new(), HashMap::new());
        result = lite.parse(Some(first.clone()), ocr_config.clone())?;
        let mut found = first.found.lock().unwrap().clone();
        let turned = Lite::angles(&found);
        if !turned.is_empty() {
            // Lay the document out again with the sideways pages turned upright.
            let applied = turned.iter().map(|c| (c.page as u32, c.angle)).collect();
            let second = engine(found, applied);
            result = lite.parse(
                Some(second.clone()),
                LiteParseConfig { page_orientation_corrections: turned.clone(), ..ocr_config },
            )?;
            found = second.found.lock().unwrap().clone();
            warnings.push(format!("{} sideways page(s) were turned upright", turned.len()));
        }
        ocr_warnings(&mut warnings, found.len(), found.values().map(|(_, p)| (p.confidence, p.words.len())));
    }

    let mut r = Reply {
        pages: result.total_pages as usize,
        tool_version: "2.26.0".into(),
        warnings,
        ..Default::default()
    };
    // The picture of a scanned page adds nothing once the page has been read.
    let scans: HashSet<u32> = result
        .pages
        .iter()
        .filter(|p| wanted.contains(&(p.page_number as u32)) && plain_chars(&p.text) > 150)
        .map(|p| p.page_number as u32)
        .filter(|n| result.images.iter().filter(|i| i.page == *n).count() == 1)
        .collect();
    let mut names = HashMap::new();
    let kept = result.images.iter().filter(|i| i.duplicate_of.is_none() && !scans.contains(&i.page));
    for (i, img) in kept.enumerate() {
        let file = req.work_dir.join(format!("liteparse-{i}.{}", img.format));
        if std::fs::write(&file, img.bytes.as_slice()).is_err() {
            continue;
        }
        names.insert(img.name.clone(), i);
        names.insert(format!("img_{}.{}", img.id, img.format), i);
        r.pictures.push(Picture { n: i, file, page: Some(img.page), alt: String::new() });
    }
    static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\((img_[^)\s]+)\)").unwrap());
    r.text = REF
        .replace_all(&result.text, |c: &regex::Captures| match names.get(&c[2]) {
            Some(n) => format!("![{}](mdpic:{n})", &c[1]),
            None => String::new(),
        })
        .into_owned();
    Ok(r)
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

fn force_ocr(lite: &mut Lite, reader: &ocr::Reader, dpi: u32, pages: &HashSet<u32>, mut warnings: Vec<String>) -> Result<Reply> {
    let config = LiteParseConfig { dpi: Some(dpi as f32), password: lite.base.password.clone(), ..lite.base.clone() };
    let mut order: Vec<u32> = pages.iter().copied().collect();
    order.sort();
    let parser = LiteParse::new(config);
    let (mut text, mut seen) = (vec![], vec![]);
    for page in &order {
        let shots = RUNTIME
            .block_on(parser.screenshot_input(PdfInput::Bytes(lite.bytes.clone()), Some(vec![*page])))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        for shot in shots {
            let img = image::load_from_memory(&shot.image_bytes)?.to_luma8();
            let (_, p) = reader.read_any_way_up(&img, dpi)?;
            text.push(ocr::tidy(&p.text));
            seen.push((p.confidence, p.words.len()));
        }
    }
    ocr_warnings(&mut warnings, order.len(), seen.into_iter());
    Ok(Reply { text: text.join("\n\n"), pages: order.len(), tool_version: "2.26.0, OCR on every page".into(), warnings, ..Default::default() })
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
        r.text = ocr::tidy(&page.text);
        ocr_warnings(&mut r.warnings, 1, std::iter::once((page.confidence, page.words.len())));
    }
    Ok(r)
}

fn snapshots(req: &Request, max_chars: usize, dpi: u32) -> Result<Reply> {
    let mut lite = Lite::new(&req.path, req, true)?;
    let config = lite.base.clone();
    let parsed = lite.parse(None, config.clone())?;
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
        r.pictures.push(Picture { n: s.page_num as usize, file, page: Some(s.page_num), alt: String::new() });
    }
    Ok(r)
}
