//! Jobs and app settings, stored as readable TOML files.

use crate::proto::{Command, Options};
use crate::util;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_TYPES: &[&str] = &[
    "pdf", "doc", "docx", "docm", "odt", "rtf", "wpd", "ppt", "pptx", "pptm", "odp", "xls", "xlsx",
    "xlsm", "ods", "csv", "tsv", "html", "htm", "epub", "msg", "eml", "txt", "md", "markdown",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub sources: Vec<Source>,
    pub output: String,
    pub files: Files,
    pub convert: Convert,
    pub pictures: Pictures,
    pub keep: Keep,
    pub schedule: Schedule,
    pub extras: Extras,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Source {
    pub path: String,
    /// The folder name used for this source inside the output folder.
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Files {
    pub types: Vec<String>,
    /// Patterns such as `Backup/**` or `*.tmp`, matched inside each source folder.
    pub exclude: Vec<String>,
    /// Treat ZIP files as folders.
    pub open_zips: bool,
    /// Leave out OneDrive-style files that are not on this PC.
    pub skip_online_only: bool,
    pub max_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Convert {
    /// `fast`, `balanced` or `thorough`.
    pub profile: String,
    /// The first rule that matches a file decides its tools.
    pub rules: Vec<Rule>,
    /// Fewer readable characters than this counts as a failed conversion.
    pub min_chars: usize,
    pub timeout_secs: u64,
    pub ocr: Ocr,
    pub pdf: Pdf,
    pub advanced: Advanced,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Rule {
    /// A file type (`pdf`) or a pattern (`Minutes/**/*.doc`).
    pub pattern: String,
    pub tools: Vec<String>,
    /// `first`: stop at the first good result. `best`: run them all and keep the best.
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Ocr {
    /// `auto`: only pages without readable text. `off`. `force`: every page.
    pub mode: String,
    pub languages: Vec<String>,
    pub dpi: u32,
    pub best_models: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pdf {
    pub tables: bool,
    pub headers_footers: bool,
    pub links: bool,
    /// 0 means every page.
    pub max_pages: usize,
    pub passwords: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Advanced {
    /// Raw JSON merged into the Xberg settings.
    pub xberg: String,
    /// Raw JSON merged into the LiteParse settings.
    pub liteparse: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pictures {
    pub save: bool,
    pub read_text: bool,
    pub charts: bool,
    pub diagrams: bool,
    pub contact_sheet: bool,
    pub page_snapshots: bool,
    pub skip_clutter: bool,
    pub min_pixels: u32,
    pub describe: Describe,
}

/// Picture descriptions from an AI model on this PC. Online addresses are refused.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Describe {
    pub enabled: bool,
    pub address: String,
    pub model: String,
    pub prompt: String,
    pub max_per_run: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Keep {
    /// `replace` or `history`.
    pub when_changed: String,
    /// `keep`, `history` or `remove`.
    pub when_deleted: String,
    /// Convert again when the settings that affect a file have changed.
    pub redo_on_new_settings: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Schedule {
    /// `off`, `daily`, `weekly` or `every`.
    pub mode: String,
    pub time: String,
    pub days: Vec<String>,
    pub every_minutes: u32,
    /// Run when files change, while the app is open.
    pub watch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Extras {
    pub details_at_top: bool,
    pub speaker_notes: bool,
    /// `full`: report.pdf.md. `short`: report.md.
    pub names: String,
    /// Shorten names that would make a path too long for many Windows programs.
    pub short_paths: bool,
    pub index: bool,
    /// One combined library file, as made by the original tool.
    pub combined: bool,
    pub combined_max_mb: u64,
    pub search: bool,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "New job".into(),
            sources: vec![],
            output: String::new(),
            files: Files::default(),
            convert: Convert::default(),
            pictures: Pictures::default(),
            keep: Keep::default(),
            schedule: Schedule::default(),
            extras: Extras::default(),
        }
    }
}
impl Default for Files {
    fn default() -> Self {
        Self {
            types: DEFAULT_TYPES.iter().map(|s| s.to_string()).collect(),
            exclude: ["~$*", ".git/**", "node_modules/**", "$RECYCLE.BIN/**", "Thumbs.db", "desktop.ini"]
                .map(String::from)
                .to_vec(),
            open_zips: true,
            skip_online_only: true,
            max_mb: 500,
        }
    }
}
impl Default for Convert {
    fn default() -> Self {
        Self {
            profile: "balanced".into(),
            rules: vec![],
            min_chars: 20,
            timeout_secs: 300,
            ocr: Ocr::default(),
            pdf: Pdf::default(),
            advanced: Advanced::default(),
        }
    }
}
impl Default for Ocr {
    fn default() -> Self {
        Self { mode: "auto".into(), languages: vec!["eng".into()], dpi: 300, best_models: false }
    }
}
impl Default for Pdf {
    fn default() -> Self {
        Self { tables: true, headers_footers: false, links: true, max_pages: 0, passwords: vec![] }
    }
}
impl Default for Pictures {
    fn default() -> Self {
        Self {
            save: true,
            read_text: true,
            charts: true,
            diagrams: true,
            contact_sheet: false,
            page_snapshots: false,
            skip_clutter: true,
            min_pixels: 64,
            describe: Describe::default(),
        }
    }
}
impl Default for Describe {
    fn default() -> Self {
        Self {
            enabled: false,
            address: "http://localhost:1234/v1".into(),
            model: String::new(),
            prompt: "Describe this picture for someone who cannot see it. State what it shows, any \
                     text, and any figures or relationships. If it is a flowchart or diagram, also \
                     give it as a Mermaid code block. Do not guess at anything you cannot see."
                .into(),
            max_per_run: 200,
        }
    }
}
impl Default for Keep {
    fn default() -> Self {
        Self {
            when_changed: "replace".into(),
            when_deleted: "keep".into(),
            redo_on_new_settings: true,
        }
    }
}
impl Default for Schedule {
    fn default() -> Self {
        Self {
            mode: "off".into(),
            time: "02:00".into(),
            days: vec!["Monday".into()],
            every_minutes: 60,
            watch: false,
        }
    }
}
impl Default for Extras {
    fn default() -> Self {
        Self {
            details_at_top: true,
            speaker_notes: true,
            names: "full".into(),
            short_paths: true,
            index: true,
            combined: false,
            combined_max_mb: 0,
            search: true,
        }
    }
}

/// Settings for the whole app.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Files converted at the same time. 0 chooses from the processor.
    pub parallel: usize,
    /// Where optional programs are, when they are not found automatically.
    pub libreoffice: String,
    pub markitdown: String,
    pub docling: String,
    pub custom_tools: Vec<CustomTool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CustomTool {
    pub id: String,
    pub name: String,
    pub program: String,
    /// `{input}` and `{output}` are replaced. Without `{output}` the tool's
    /// printed text is used.
    pub args: Vec<String>,
}

/// Where the app keeps its settings and records.
#[derive(Debug, Clone)]
pub struct Home(pub PathBuf);

impl Home {
    pub fn default_location() -> Result<Self> {
        if let Some(p) = std::env::var_os("MDLIB_HOME") {
            return Ok(Self(p.into()));
        }
        let base = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
        };
        Ok(Self(base.context("could not find your app data folder")?.join("MarkdownLibrary")))
    }
    pub fn job_file(&self, id: &str) -> PathBuf {
        self.0.join("jobs").join(format!("{id}.toml"))
    }
    pub fn state_file(&self, id: &str) -> PathBuf {
        self.0.join("state").join(format!("{id}.db"))
    }
    pub fn lock_file(&self, id: &str) -> PathBuf {
        self.0.join("state").join(format!("{id}.lock"))
    }

    pub fn settings(&self) -> Result<Settings> {
        let p = self.0.join("settings.toml");
        match std::fs::read_to_string(&p) {
            Ok(s) => toml::from_str(&s).with_context(|| format!("{} is not valid", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        for t in &s.custom_tools {
            if !valid_id(&t.id) || crate::tools::is_built_in(&t.id) {
                bail!("\"{}\" cannot be used as a tool ID. Use letters, numbers and dashes.", t.id);
            }
            if t.program.trim().is_empty() || !t.args.iter().any(|a| a.contains("{input}")) {
                bail!("The tool \"{}\" needs a program, and {{input}} in its options.", t.id);
            }
        }
        util::write_atomic(&self.0.join("settings.toml"), toml::to_string_pretty(s)?.as_bytes())
    }

    pub fn jobs(&self) -> Vec<Result<Job>> {
        let Ok(dir) = std::fs::read_dir(self.0.join("jobs")) else { return vec![] };
        let mut ids: Vec<String> = dir
            .flatten()
            .filter_map(|f| f.file_name().to_str()?.strip_suffix(".toml").map(String::from))
            .collect();
        ids.sort();
        let mut jobs: Vec<Result<Job>> = ids.iter().map(|id| self.job(id)).collect();
        jobs.sort_by_key(|j| j.as_ref().map(|j| j.name.to_lowercase()).unwrap_or_default());
        jobs
    }
    pub fn job(&self, id: &str) -> Result<Job> {
        if !valid_id(id) {
            bail!("no such job: {id}");
        }
        let p = self.job_file(id);
        let text = std::fs::read_to_string(&p).with_context(|| format!("no such job: {id}"))?;
        let mut job: Job = toml::from_str(&text)
            .with_context(|| format!("the settings file {} is not valid", p.display()))?;
        job.id = id.to_string();
        Ok(job)
    }
    /// Check and store a job. A new job gets an ID made from its name.
    pub fn save_job(&self, mut job: Job) -> Result<Job> {
        job.tidy();
        job.check()?;
        for other in self.jobs().into_iter().flatten() {
            if other.id != job.id
                && (util::same_or_inside(Path::new(&other.output), Path::new(&job.output))
                    || util::same_or_inside(Path::new(&job.output), Path::new(&other.output)))
            {
                bail!("The job \"{}\" already writes to that output folder. Choose another.", other.name);
            }
        }
        if job.id.is_empty() {
            let mut base: String = job
                .name
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .take(40)
                .collect();
            while base.contains("--") {
                base = base.replace("--", "-");
            }
            let base = match base.trim_matches('-') {
                "" => "job",
                b => b,
            };
            job.id = (1..)
                .map(|n| if n == 1 { base.to_string() } else { format!("{base}-{n}") })
                .find(|id| !self.job_file(id).exists() && !self.state_file(id).exists())
                .unwrap();
        } else if !valid_id(&job.id) {
            bail!("that job ID is not valid");
        }
        util::write_atomic(&self.job_file(&job.id), toml::to_string_pretty(&job)?.as_bytes())?;
        Ok(job)
    }
    pub fn delete_job(&self, id: &str) -> Result<()> {
        self.job(id)?;
        std::fs::remove_file(self.job_file(id))?;
        for ext in ["db", "db-wal", "db-shm", "lock"] {
            let _ = std::fs::remove_file(self.0.join("state").join(format!("{id}.{ext}")));
        }
        Ok(())
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 60
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl Job {
    /// Clean up what a person typed, and give each source a unique folder name.
    pub fn tidy(&mut self) {
        self.name = self.name.trim().to_string();
        self.output = self.output.trim().to_string();
        self.sources.retain(|s| !s.path.trim().is_empty());
        self.files.types = self
            .files
            .types
            .iter()
            .map(|t| t.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        self.files.types.dedup();
        self.files.exclude.retain(|p| !p.trim().is_empty());
        self.convert.rules.retain(|r| !r.pattern.trim().is_empty() && !r.tools.is_empty());
        self.convert.ocr.languages.retain(|l| !l.trim().is_empty());
        if self.convert.ocr.languages.is_empty() {
            self.convert.ocr.languages.push("eng".into());
        }
        let mut used: Vec<String> = vec![];
        for s in &mut self.sources {
            s.path = s.path.trim().to_string();
            let wanted = if s.label.trim().is_empty() {
                Path::new(&s.path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| s.path.clone())
            } else {
                s.label.clone()
            };
            let wanted = util::safe_name(wanted.trim());
            let wanted = wanted.trim_matches('_');
            let base = if wanted.is_empty() { "source" } else { wanted };
            let label = (1..)
                .map(|n| if n == 1 { base.to_string() } else { format!("{base} ({n})") })
                .find(|l| !used.contains(&l.to_lowercase()))
                .unwrap();
            used.push(label.to_lowercase());
            s.label = label;
        }
    }

    pub fn check(&self) -> Result<()> {
        if self.name.is_empty() {
            bail!("Give the job a name.");
        }
        if self.sources.is_empty() {
            bail!("Add at least one source folder.");
        }
        if self.output.is_empty() {
            bail!("Choose an output folder.");
        }
        let out = Path::new(&self.output);
        if !out.is_absolute() {
            bail!("The output folder must be a full path.");
        }
        for s in &self.sources {
            let p = Path::new(&s.path);
            if !p.is_absolute() {
                bail!("The source folder {} must be a full path.", s.path);
            }
            if util::same_or_inside(p, out) {
                bail!("The source folder {} is inside the output folder. Choose a separate output folder.", s.path);
            }
        }
        if self.files.types.is_empty() {
            bail!("Choose at least one file type.");
        }
        crate::scan::globs(&self.files.exclude)?;
        for r in &self.convert.rules {
            crate::scan::globs(std::slice::from_ref(&r.pattern))?;
        }
        for (name, text) in [("Xberg", &self.convert.advanced.xberg), ("LiteParse", &self.convert.advanced.liteparse)] {
            parse_overrides(text).with_context(|| format!("The advanced {name} settings are not valid JSON"))?;
        }
        one_of("quality profile", &self.convert.profile, &["fast", "balanced", "thorough"])?;
        one_of("OCR mode", &self.convert.ocr.mode, &["auto", "off", "force"])?;
        one_of("setting for changed files", &self.keep.when_changed, &["replace", "history"])?;
        one_of("setting for deleted files", &self.keep.when_deleted, &["keep", "history", "remove"])?;
        one_of("schedule", &self.schedule.mode, &["off", "daily", "weekly", "every"])?;
        one_of("file naming", &self.extras.names, &["full", "short"])?;
        if self.schedule.mode != "off" {
            crate::schedule::check(&self.schedule)?;
        }
        if self.pictures.describe.enabled {
            crate::describe::check_address(&self.pictures.describe.address)?;
            if !self.pictures.save {
                bail!("Picture descriptions need \"Save pictures\" to be on.");
            }
        }
        Ok(())
    }

    pub fn options(&self, threads: usize) -> Options {
        let c = &self.convert;
        Options {
            ocr: c.ocr.mode.clone(),
            ocr_languages: c.ocr.languages.clone(),
            ocr_dpi: c.ocr.dpi,
            ocr_best_models: c.ocr.best_models,
            pdf_tables: c.pdf.tables,
            keep_headers_footers: c.pdf.headers_footers,
            keep_links: c.pdf.links,
            max_pages: c.pdf.max_pages,
            passwords: c.pdf.passwords.clone(),
            want_pictures: self.pictures.save || self.pictures.read_text || self.pictures.contact_sheet,
            threads,
            timeout_secs: c.timeout_secs.max(5),
            xberg: parse_overrides(&c.advanced.xberg).unwrap_or_default(),
            liteparse: parse_overrides(&c.advanced.liteparse).unwrap_or_default(),
            command: None,
        }
    }

    /// A fingerprint of every setting that can change how this file comes out.
    pub fn settings_hash(&self, ext: &str, route: &crate::tools::Route, commands: &[Option<Command>]) -> String {
        let mut options = self.options(0);
        options.timeout_secs = 0;
        if ext != "pdf" {
            options.pdf_tables = false;
            options.keep_headers_footers = false;
            options.max_pages = 0;
            options.passwords.clear();
            options.liteparse = None;
        }
        let mut pictures = self.pictures.clone();
        pictures.describe = Describe::default();
        let all = serde_json::json!({
            "format": crate::OUTPUT_FORMAT, "options": options, "route": route,
            "commands": commands, "min_chars": self.convert.min_chars, "pictures": pictures,
            "details": self.extras.details_at_top, "notes": self.extras.speaker_notes,
        });
        util::sha256(all.to_string().as_bytes())[..16].to_string()
    }
}

fn one_of(what: &str, value: &str, allowed: &[&str]) -> Result<()> {
    if !allowed.contains(&value) {
        bail!("\"{value}\" is not a valid {what}. Use one of: {}.", allowed.join(", "));
    }
    Ok(())
}

fn parse_overrides(text: &str) -> Result<Option<serde_json::Value>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let v: serde_json::Value = serde_json::from_str(text)?;
    if !v.is_object() {
        bail!("expected settings in the form {{\"name\": value}}");
    }
    Ok(Some(v))
}
