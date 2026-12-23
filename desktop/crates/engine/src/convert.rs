//! Converting one file: try the tools in order, judge each result, add extras.

use crate::clean;
use crate::config::Job;
use crate::pictures::{self, FOLDER};
use crate::pool::Worker;
use crate::proto::{INCOMPLETE, Op, Options, Reply, UNSURE};
use crate::quality::{self, Quality};
use crate::state::{Attempt, PictureRow};
use crate::tools::{Found, PICTURES, Route};
use crate::{linked, ooxml, util};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct Converted {
    pub text: String,
    pub title: String,
    pub tool: String,
    pub tool_version: String,
    pub words: u64,
    pub pages: u64,
    pub warnings: Vec<String>,
    pub attempts: Vec<Attempt>,
    pub files: Vec<(String, PathBuf)>,
    pub pictures: Vec<PictureRow>,
    /// Set when nothing usable came out.
    pub error: String,
}

const DAMAGED: &str = "the file is damaged or incomplete";

/// Modern Office files are ZIP files inside.
fn damaged_zip(path: &Path) -> bool {
    use std::io::{Read, Seek};
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut start = [0; 4];
    f.read_exact(&mut start).is_ok() && start == *b"PK\x03\x04" && f.rewind().is_ok() && zip::ZipArchive::new(f).is_err()
}

/// Run one tool. Also used by the compare screen.
pub fn try_tool(tool: &str, path: &Path, found: &Found, worker: &mut Worker, scratch: &Path, options: &Options) -> Result<Reply> {
    let command = match found.command(tool) {
        Ok(c) => c,
        Err(e) => return Ok(Reply { error: e, ..Default::default() }),
    };
    // Programs such as LibreOffice open a damaged file as if it were plain text,
    // and the nonsense that comes out can look like a result.
    if command.is_some() && damaged_zip(path) {
        return Ok(Reply { error: DAMAGED.into(), ..Default::default() });
    }
    let dir = scratch.join(tool);
    let mut reply = worker.call(Op::Convert { tool: tool.into() }, path, &dir, Options { command, ..options.clone() })?;
    clean::reply(tool, &crate::util::ext_of(&path.to_string_lossy()), &mut reply);
    Ok(reply)
}

pub fn convert(job: &Job, path: &Path, ext: &str, route: &Route, found: &Found, worker: &mut Worker, scratch: &Path, threads: usize) -> Result<Converted> {
    let options = job.options(threads);
    let mut attempts = vec![];
    let mut best: Option<(String, Reply, Quality)> = None;
    for tool in &route.tools {
        // Missing optional tools are skipped quietly unless they were the only choice.
        if let Err(e) = found.command(tool) {
            attempts.push(Attempt { tool: tool.clone(), result: e, ms: 0 });
            continue;
        }
        let started = Instant::now();
        let reply = try_tool(tool, path, found, worker, scratch, &options)?;
        let ms = started.elapsed().as_millis() as u64;
        if !reply.ok {
            attempts.push(Attempt { tool: tool.clone(), result: reply.error, ms });
            continue;
        }
        let q = quality::judge(&reply, ext, job.convert.min_chars);
        let good = q.problem.is_empty();
        let result = if good { format!("{} words", q.words) } else { q.problem.clone() };
        attempts.push(Attempt { tool: tool.clone(), result, ms });
        if best.as_ref().is_none_or(|(_, _, b)| quality::better(&q, b)) {
            best = Some((tool.clone(), reply, q));
        }
        if good && !route.best {
            break;
        }
    }
    let Some((tool, mut reply, q)) = best else {
        let damaged = attempts.iter().find(|a| a.result == DAMAGED);
        let error = damaged
            .into_iter()
            .chain(attempts.iter())
            .find(|a| !a.result.ends_with("is not installed"))
            .or(attempts.first())
            .map(|a| a.result.clone())
            .unwrap_or_else(|| "no tool is set for this file type".into());
        return Ok(Converted { attempts, error, ..Default::default() });
    };
    let is_picture = PICTURES.contains(&ext);
    let empty_file = matches!(ext, "txt" | "md" | "markdown" | "csv" | "tsv");
    if q.words == 0 && !(is_picture && job.pictures.save) && !empty_file && reply.pictures.is_empty() {
        return Ok(Converted { error: q.problem, attempts, tool, ..Default::default() });
    }
    let mut out = Converted {
        title: reply.title.clone(),
        tool_version: reply.tool_version.clone(),
        words: q.words as u64,
        pages: reply.pages as u64,
        warnings: reply
            .warnings
            .iter()
            .filter(|w| !w.starts_with(UNSURE) && !w.starts_with(INCOMPLETE))
            .cloned()
            .collect(),
        ..Default::default()
    };
    if !q.problem.is_empty() && !is_picture && !empty_file {
        out.warnings.insert(0, format!("check this one: {}", q.problem));
    }
    linked::bring(path, ext, options.want_pictures, scratch, &mut reply);
    let pics = pictures::process(&reply.text, &reply.pictures, is_picture, &job.pictures, worker, scratch, &options)?;
    out.warnings.extend(pics.warnings);
    out.files = pics.files;
    out.pictures = pics.rows;
    out.text = pics.text;

    if matches!(ext, "pptx" | "pptm" | "docx" | "docm")
        && let Ok(extra) = ooxml::read(path)
    {
        if job.pictures.charts {
            out.text.push_str(&section("Chart data", &extra.charts));
        }
        if job.pictures.diagrams {
            out.text.push_str(&section("Diagrams", &extra.diagrams));
        }
        if job.extras.speaker_notes {
            out.text.push_str(&section("Speaker notes", &extra.notes));
        }
    }
    if ext == "pdf" && job.pictures.page_snapshots {
        let dir = scratch.join("pages");
        let r = worker.call(Op::SnapshotPages { max_chars: 300, dpi: 110 }, path, &dir, options.clone())?;
        if !r.pictures.is_empty() {
            out.text.push_str("\n\n## Pages that are mostly graphic\n");
            for p in &r.pictures {
                let name = format!("page-{:04}.png", p.n);
                out.text.push_str(&format!("\n![Page {}]({FOLDER}/{name})\n", p.n));
                out.files.push((name, p.file.clone()));
            }
        }
    }
    out.attempts = attempts;
    out.tool = tool;
    out.text = out.text.trim().to_string();
    if out.title.is_empty() {
        out.title = first_heading(&out.text).unwrap_or_default();
    }
    Ok(out)
}

fn section(name: &str, items: &[ooxml::Item]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut s = format!("\n\n## {name}\n");
    for i in items {
        let head = [i.place.as_str(), i.title.as_str()].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(": ");
        if !head.is_empty() {
            s.push_str(&format!("\n### {head}\n"));
        }
        s.push_str(&format!("\n{}\n", i.body));
    }
    s
}

fn first_heading(text: &str) -> Option<String> {
    let line = text.lines().take(60).find(|l| l.starts_with('#'))?;
    let title = line.trim_start_matches('#').trim().replace("**", "");
    (!title.is_empty()).then(|| util::clip(&title, 150))
}
