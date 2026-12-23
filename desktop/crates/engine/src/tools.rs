//! Which tools exist, where they are, and which to use for a file.

use crate::config::{Convert, Settings};
use crate::proto::Command;
use crate::util;
use serde::Serialize;
use std::path::{Path, PathBuf};

pub struct Info {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// Built into the app, so always there.
    pub built_in: bool,
    pub types: &'static [&'static str],
}

const OFFICE: &[&str] = &[
    "doc", "docx", "docm", "odt", "rtf", "wpd", "ppt", "pptx", "pptm", "odp", "xls", "xlsx", "xlsm", "ods",
];

pub const TOOLS: &[Info] = &[
    Info { id: "xberg", name: "Xberg", built_in: true, types: &[],
        about: "Fast all-rounder for Office files, old Word and PowerPoint, email, e-books, web pages and PDFs." },
    Info { id: "liteparse", name: "LiteParse", built_in: true, types: &["pdf"],
        about: "PDF specialist. Good with headings and tables, and reads scanned pages, including sideways ones." },
    Info { id: "text", name: "Plain text", built_in: true, types: &[],
        about: "Copies text files, and repairs the characters in old Windows files." },
    Info { id: "webpage", name: "Whole web page", built_in: true, types: &["html", "htm"],
        about: "Keeps everything on a saved web page, including menus." },
    Info { id: "ocr", name: "Read picture", built_in: true, types: PICTURES,
        about: "Reads the words in a picture file." },
    Info { id: "libreoffice", name: "LibreOffice", built_in: false, types: OFFICE,
        about: "Opens very old or unusual Office files. Slow, so best as a last resort." },
    Info { id: "markitdown", name: "MarkItDown", built_in: false, types: &[],
        about: "Microsoft's converter, used by the original tool." },
    Info { id: "docling", name: "Docling", built_in: false, types: &["pdf", "docx", "pptx", "html", "png", "jpg"],
        about: "Uses AI models on your PC for difficult layouts and tables. Very slow." },
];

pub const PICTURES: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp"];
const PLAIN: &[&str] = &["txt", "md", "markdown", "log", "json", "jsonl", "xml", "yaml", "yml", "ini", "csv", "tsv", "sql", "py", "js"];

pub fn is_built_in(id: &str) -> bool {
    TOOLS.iter().any(|t| t.id == id)
}

pub fn name_of(id: &str, settings: &Settings) -> String {
    TOOLS
        .iter()
        .find(|t| t.id == id)
        .map(|t| t.name.to_string())
        .or_else(|| settings.custom_tools.iter().find(|t| t.id == id).map(|t| t.name.clone()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_string())
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Route {
    pub tools: Vec<String>,
    /// Try every tool and keep the best result, instead of stopping at the first good one.
    pub best: bool,
}

/// The tools for a file: the job's own rules first, then its quality profile.
pub fn route(c: &Convert, rel: &str, ext: &str) -> Route {
    // Patterns are matched inside the source folder, without its label.
    let inner = rel.split_once('/').map(|(_, r)| r).unwrap_or(rel);
    for rule in &c.rules {
        let p = rule.pattern.trim();
        let is_type = !p.contains(['/', '\\', '*', '?']);
        let hit = if is_type {
            p.trim_start_matches('.').eq_ignore_ascii_case(ext)
        } else {
            crate::scan::globs(&[p.to_string()]).is_ok_and(|g| g.is_match(inner))
        };
        if hit {
            return Route { tools: rule.tools.clone(), best: rule.mode == "best" };
        }
    }
    default_route(&c.profile, ext)
}

pub fn default_route(profile: &str, ext: &str) -> Route {
    let thorough = profile == "thorough";
    let (tools, best): (&[&str], bool) = match ext {
        e if PLAIN.contains(&e) => (&["text"], false),
        e if PICTURES.contains(&e) => (&["ocr"], false),
        "pdf" => match profile {
            "fast" => (&["liteparse", "xberg", "markitdown"], false),
            "thorough" => (&["liteparse", "xberg", "markitdown", "docling"], true),
            _ => (&["liteparse", "xberg"], true),
        },
        "html" | "htm" => (&["xberg", "webpage", "markitdown"], thorough),
        "msg" | "eml" | "epub" | "ipynb" => (&["xberg", "markitdown"], false),
        "docx" | "docm" | "pptx" | "pptm" | "xlsx" | "xlsm" => (&["xberg", "markitdown", "libreoffice"], false),
        e if OFFICE.contains(&e) => (&["xberg", "libreoffice", "markitdown"], false),
        _ => (&["xberg", "libreoffice", "markitdown"], false),
    };
    Route { tools: tools.iter().map(|s| s.to_string()).collect(), best }
}

/// Commands for the programs found on this PC.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub libreoffice: Option<Command>,
    pub markitdown: Option<Command>,
    pub docling: Option<Command>,
    pub custom: Vec<(String, Command)>,
}

impl Found {
    /// `Err` when the tool is unknown or not installed.
    pub fn command(&self, id: &str) -> Result<Option<Command>, String> {
        let need = |c: &Option<Command>, n: &str| c.clone().map(Some).ok_or(format!("{n} is not installed"));
        match id {
            "libreoffice" => need(&self.libreoffice, "LibreOffice"),
            "markitdown" => need(&self.markitdown, "MarkItDown"),
            "docling" => need(&self.docling, "Docling"),
            _ if is_built_in(id) => Ok(None),
            _ => self
                .custom
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, c)| Some(c.clone()))
                .ok_or(format!("there is no tool called \"{id}\"")),
        }
    }
}

fn on_path(name: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|d| exts.iter().map(move |e| d.join(format!("{name}{e}"))))
        .find(|p| p.is_file())
}

/// Python installs programs in version folders that are often not on PATH.
fn python_script(name: &str) -> Option<PathBuf> {
    if let Some(p) = on_path(name) {
        return Some(p);
    }
    let mut roots = vec![];
    for (var, sub) in [("APPDATA", "Python"), ("LOCALAPPDATA", "Programs/Python"), ("USERPROFILE", ".local/bin"), ("HOME", ".local/bin")] {
        if let Some(b) = std::env::var_os(var) {
            roots.push(Path::new(&b).join(sub));
        }
    }
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    for root in roots {
        if root.join(&file).is_file() {
            return Some(root.join(&file));
        }
        for d in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let p = d.path().join("Scripts").join(&file);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn configured(setting: &str) -> Option<PathBuf> {
    let p = PathBuf::from(setting.trim().trim_matches('"'));
    p.is_file().then_some(p)
}

pub fn find(s: &Settings) -> Found {
    let cmd = |p: PathBuf, args: &[&str]| Command {
        program: p.to_string_lossy().into(),
        args: args.iter().map(|a| a.to_string()).collect(),
    };
    let office = configured(&s.libreoffice).or_else(|| on_path("soffice")).or_else(|| {
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .flat_map(|b| {
                [Path::new(&b).join("LibreOffice/program/soffice.exe"), Path::new(&b).join("Programs/LibreOffice/program/soffice.exe")]
            })
            .find(|p| p.is_file())
    });
    Found {
        libreoffice: office.map(|p| cmd(p, &[])),
        markitdown: configured(&s.markitdown)
            .or_else(|| python_script("markitdown"))
            .map(|p| cmd(p, &["{input}", "-o", "{output}"])),
        docling: configured(&s.docling)
            .or_else(|| python_script("docling"))
            .map(|p| cmd(p, &["{input}", "--to", "md", "--image-export-mode", "placeholder", "--output", "{output_folder}"])),
        custom: s
            .custom_tools
            .iter()
            .map(|t| (t.id.clone(), Command { program: t.program.clone(), args: t.args.clone() }))
            .collect(),
    }
}

/// Everything the window needs to list the tools.
pub fn describe(s: &Settings) -> Vec<serde_json::Value> {
    let found = find(s);
    let mut all: Vec<_> = TOOLS
        .iter()
        .map(|t| {
            let command = found.command(t.id).ok().flatten();
            serde_json::json!({
                "id": t.id, "name": t.name, "about": t.about, "built_in": t.built_in, "types": t.types,
                "ready": t.built_in || command.is_some(), "program": command.map(|c| c.program),
            })
        })
        .collect();
    for t in &s.custom_tools {
        let p = Path::new(&t.program);
        let ready = p.is_file() || on_path(t.program.trim_end_matches(".exe")).is_some();
        all.push(serde_json::json!({
            "id": t.id, "name": if t.name.is_empty() { &t.id } else { &t.name }, "about": "Your own tool.",
            "built_in": false, "custom": true, "types": [], "ready": ready, "program": t.program,
        }));
    }
    all
}

/// Find the worker program: next to this one, or this one itself.
pub fn worker_program() -> PathBuf {
    if let Some(p) = std::env::var_os("MDLIB_WORKER") {
        return p.into();
    }
    let me = std::env::current_exe().unwrap_or_default();
    let name = if cfg!(windows) { "mdlib.exe" } else { "mdlib" };
    let beside = me.with_file_name(name);
    if beside.is_file() { beside } else { me }
}

pub fn ext(rel: &str) -> String {
    util::ext_of(rel.rsplit('/').next().unwrap_or(rel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rule;

    #[test]
    fn rules_beat_the_profile() {
        let mut c = Convert::default();
        assert_eq!(route(&c, "S/a.pdf", "pdf"), Route { tools: vec!["liteparse".into(), "xberg".into()], best: true });
        c.rules = vec![
            Rule { pattern: "Scans/**".into(), tools: vec!["docling".into()], mode: "first".into() },
            Rule { pattern: ".PDF".into(), tools: vec!["xberg".into()], mode: "best".into() },
        ];
        assert_eq!(route(&c, "S/scans/a.pdf", "pdf").tools, ["docling"]);
        assert_eq!(route(&c, "S/a.pdf", "pdf").tools, ["xberg"]);
        assert_eq!(route(&c, "S/a.doc", "doc").tools[0], "xberg");
    }
}
