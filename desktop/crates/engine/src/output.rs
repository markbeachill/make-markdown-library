//! Writing markdown into the mirrored folders, without losing anything.

use crate::config::Job;
use crate::convert::Converted;
use crate::pictures::FOLDER;
use crate::scan::Entry;
use crate::state::FileRow;
use crate::util;
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const HISTORY: &str = "_history";
const MADE_BY: &str = "Markdown Library";

/// Choose the output name for every file. Short names fall back to full ones
/// where two files would otherwise share a name. `reserved` holds the lowercase
/// names of documents that are kept although their source has gone.
pub fn plan_names<'a>(files: impl Iterator<Item = &'a str>, short: bool, limit: Option<usize>, reserved: &HashSet<String>) -> HashMap<String, String> {
    let mut files: Vec<&str> = files.collect();
    let is_md = |rel: &str| matches!(crate::tools::ext(rel).as_str(), "md" | "markdown");
    // Markdown files keep their name, so they choose first.
    files.sort_by_key(|f| (!is_md(f), *f));
    let brief = |rel: &str| match rel.rsplit_once('.') {
        Some((stem, e)) if !e.contains('/') && !stem.ends_with('/') => format!("{stem}.md"),
        _ => format!("{rel}.md"),
    };
    let mut wanted: HashMap<String, usize> = HashMap::new();
    if short {
        for f in &files {
            *wanted.entry(if is_md(f) { f.to_lowercase() } else { brief(f).to_lowercase() }).or_default() += 1;
        }
    }
    let mut taken = reserved.clone();
    let mut names = HashMap::with_capacity(files.len());
    for f in files {
        let short_name = brief(f);
        let mut name = if is_md(f) {
            f.to_string()
        } else if short && wanted.get(&short_name.to_lowercase()) == Some(&1) && !taken.contains(&short_name.to_lowercase()) {
            short_name
        } else {
            format!("{f}.md")
        };
        if let Some(limit) = limit {
            name = fit(&name, limit);
        }
        for n in 2.. {
            if taken.insert(name.to_lowercase()) {
                break;
            }
            name = format!("{} ({n}).md", name.strip_suffix(".md").unwrap_or(&name));
        }
        names.insert(f.to_string(), name);
    }
    names
}

/// How long a document's path inside the output folder may be. Windows programs
/// often stop at 259 characters, and its pictures need some of that.
pub fn path_limit(root: &Path) -> usize {
    (259 - 1 - 36usize).saturating_sub(length(&root.to_string_lossy())).max(60)
}

fn length(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Cut a name to size, with a few characters that keep it different from others.
fn cut(name: &str, size: usize, ending: &str) -> String {
    let mark = format!("~{}{ending}", &util::sha256(name.as_bytes())[..4]);
    let mut short = String::new();
    for c in name.chars() {
        if length(&short) + c.len_utf16() + length(&mark) > size {
            break;
        }
        short.push(c);
    }
    format!("{}{mark}", short.trim_end())
}

/// Shorten a path that is too long. What happens to a folder depends only on its
/// own path, so files that were together stay together.
fn fit(rel: &str, limit: usize) -> String {
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let mut parts: Vec<String> = if dir.is_empty() { vec![] } else { dir.split('/').map(String::from).collect() };
    let used = |parts: &[String]| parts.iter().map(|p| length(p) + 1).sum::<usize>();
    let room = limit.saturating_sub(40);
    while used(&parts) > room {
        let Some(longest) = parts.iter_mut().skip(1).max_by_key(|p| length(p)).filter(|p| length(p) > 14) else { break };
        let size = (length(longest) * 2 / 3).max(14);
        *longest = cut(longest, size, "");
    }
    let left = limit.saturating_sub(used(&parts)).max(24);
    let mut name = name.to_string();
    if length(&name) > left {
        let stem = name.strip_suffix(".md").unwrap_or(&name).to_string();
        let ending = match stem.rsplit_once('.') {
            Some((_, e)) if e.len() <= 5 => format!(".{e}.md"),
            _ => ".md".to_string(),
        };
        name = cut(&stem, left, &ending);
    }
    parts.push(name);
    parts.join("/")
}

pub fn picture_folder(out: &str) -> String {
    format!("{}_files", out.strip_suffix(".md").unwrap_or(out))
}

/// The picture files we made in a folder. A mirrored folder can have the same
/// name (web pages saved as `page_files`), so nothing else there is touched.
fn own_pictures(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| {
            let n = f.file_name().to_string_lossy().to_string();
            ["picture-", "page-", "contact-sheet"].iter().any(|p| n.starts_with(p)) && !n.ends_with(".md") && f.path().is_file()
        })
        .map(|f| f.path())
        .collect()
}

fn yaml(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn front_matter(e: &Entry, hash: &str, c: &Converted) -> String {
    let mut s = String::from("---\n");
    if !c.title.is_empty() {
        s += &format!("title: {}\n", yaml(&c.title));
    }
    s += &format!("source: {}\n", yaml(&e.shown_as));
    s += &format!("source_modified: {}\n", yaml(&util::unix_to_local(e.mtime)));
    s += &format!("source_size: {}\nsource_sha256: {hash}\nsource_status: current\n", e.size);
    s += &format!("converted: {}\n", yaml(&util::now()));
    s += &format!("converter: {}\nmade_by: {MADE_BY} {}\n", yaml(format!("{} {}", c.tool, c.tool_version).trim()), crate::VERSION);
    if c.pages > 0 {
        s += &format!("pages: {}\n", c.pages);
    }
    s += &format!("words: {}\n", c.words);
    if !c.warnings.is_empty() {
        s += "notes:\n";
        for w in &c.warnings {
            s += &format!("  - {}\n", yaml(w));
        }
    }
    s + "---\n\n"
}

/// Split a file into its front matter (with the closing line) and its text.
pub fn split(markdown: &str) -> (&str, &str) {
    if let Some(rest) = markdown.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---\n")
    {
        let at = 4 + end + 5;
        return (&markdown[..at], markdown[at..].trim_start_matches('\n'));
    }
    ("", markdown)
}

pub struct Writer<'a> {
    pub job: &'a Job,
    pub root: PathBuf,
    /// This run's dated folder for anything that is being replaced.
    pub history: PathBuf,
    /// Lowercase names that files have in this run, so they are never retired.
    pub in_use: HashSet<String>,
}

impl<'a> Writer<'a> {
    pub fn new(job: &'a Job, in_use: HashSet<String>) -> Self {
        let root = PathBuf::from(&job.output);
        let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string();
        Self { job, history: root.join(HISTORY).join(stamp), root, in_use }
    }

    pub fn path(&self, out: &str) -> PathBuf {
        util::join_rel(&self.root, out)
    }

    /// Move a document and its pictures into the dated history folder.
    pub fn to_history(&self, out: &str) -> Result<()> {
        let mut to = out.to_string();
        for n in 2.. {
            if !util::join_rel(&self.history, &to).exists() {
                break;
            }
            to = format!("{} ({n}).md", out.strip_suffix(".md").unwrap_or(out));
        }
        let from = self.path(out);
        if from.exists() {
            util::move_path(&from, &util::join_rel(&self.history, &to))?;
        }
        // The folder keeps its name, so links in the document still work.
        let folder = picture_folder(out);
        let dir = self.path(&folder);
        for p in own_pictures(&dir) {
            util::move_path(&p, &util::join_rel(&self.history, &folder).join(p.file_name().unwrap()))?;
        }
        let _ = std::fs::remove_dir(&dir);
        Ok(())
    }

    fn clear_pictures(&self, out: &str) -> Result<()> {
        let dir = self.path(&picture_folder(out));
        for p in own_pictures(&dir) {
            std::fs::remove_file(p)?;
        }
        let _ = std::fs::remove_dir(&dir);
        Ok(())
    }

    fn changed_by_someone(&self, out: &str, known_hash: &str) -> bool {
        let Ok(data) = std::fs::read(self.path(out)) else { return false };
        if known_hash.is_empty() {
            let head = String::from_utf8_lossy(&data[..data.len().min(4000)]).to_string();
            return !head.contains(&format!("\nmade_by: {MADE_BY}"));
        }
        util::sha256(&data) != known_hash
    }

    /// Write one converted file. Returns the hash of what was written.
    pub fn write(&self, e: &Entry, hash: &str, out: &str, prev: Option<&FileRow>, c: &mut Converted) -> Result<String> {
        let path = self.path(out);
        let known = prev.filter(|p| p.out == out).map(|p| p.out_hash.as_str()).unwrap_or("");
        if path.exists() {
            if self.changed_by_someone(out, known) {
                self.to_history(out)?;
                c.warnings.push(format!("a copy edited by hand was moved to {HISTORY}"));
            } else if self.job.keep.when_changed == "history" && prev.is_some_and(|p| p.hash != hash) {
                self.to_history(out)?;
            }
        }
        if let Some(p) = prev.filter(|p| !p.out_hash.is_empty() && p.out != out && !self.in_use.contains(&p.out.to_lowercase())) {
            // The naming choice has changed, so the old name is retired.
            self.remove(&p.out, &p.out_hash)?;
        }
        let folder = picture_folder(out);
        let dir = self.path(&folder);
        self.clear_pictures(out)?;
        if !c.files.is_empty() {
            std::fs::create_dir_all(&dir)?;
            for (name, from) in &c.files {
                std::fs::copy(from, dir.join(name))?;
            }
        }
        let link = folder.rsplit('/').next().unwrap_or(&folder);
        let link: String = link.chars().map(|c| match c {
            ' ' => "%20".to_string(), '(' => "%28".into(), ')' => "%29".into(), '%' => "%25".into(), '#' => "%23".into(), c => c.to_string(),
        }).collect();
        let body = c.text.replace(FOLDER, &link);
        let text = if self.job.extras.details_at_top { front_matter(e, hash, c) + &body + "\n" } else { body + "\n" };
        util::write_atomic(&path, text.as_bytes())?;
        Ok(util::sha256(text.as_bytes()))
    }

    /// Delete a document we wrote. One edited by hand goes to history instead.
    pub fn remove(&self, out: &str, out_hash: &str) -> Result<()> {
        if self.changed_by_someone(out, out_hash) {
            return self.to_history(out);
        }
        let path = self.path(out);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        self.clear_pictures(out)?;
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| *d != self.root && d.starts_with(&self.root)) {
            if std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
        Ok(())
    }

    /// Note in the document itself that its source has gone.
    pub fn mark_deleted(&self, out: &str, when: &str) -> Result<Option<String>> {
        let path = self.path(out);
        let Ok(text) = std::fs::read_to_string(&path) else { return Ok(None) };
        let new = text.replacen("\nsource_status: current\n", &format!("\nsource_status: deleted\nsource_deleted_noticed: {}\n", yaml(when)), 1);
        if new != text {
            util::write_atomic(&path, new.as_bytes())?;
        }
        Ok(Some(util::sha256(new.as_bytes())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_do_not_collide() {
        let files = ["S/a.docx", "S/a.pdf", "S/b.pdf", "S/c.md", "S/C.docx", "S/v1.2/readme"];
        let short = plan_names(files.iter().copied(), true, None, &HashSet::new());
        assert_eq!(short["S/a.docx"], "S/a.docx.md");
        assert_eq!(short["S/a.pdf"], "S/a.pdf.md");
        assert_eq!(short["S/b.pdf"], "S/b.md");
        assert_eq!(short["S/c.md"], "S/c.md");
        assert_eq!(short["S/C.docx"], "S/C.docx.md");
        assert_eq!(short["S/v1.2/readme"], "S/v1.2/readme.md");
        assert_eq!(plan_names(files.iter().copied(), false, None, &HashSet::new())["S/b.pdf"], "S/b.pdf.md");
    }

    #[test]
    fn kept_documents_and_markdown_sources_are_not_overwritten() {
        let kept = HashSet::from(["s/b.md".to_string()]);
        assert_eq!(plan_names(["S/b.docx"].into_iter(), true, None, &kept)["S/b.docx"], "S/b.docx.md");
        let both = plan_names(["S/b.pdf", "S/b.pdf.md"].into_iter(), false, None, &HashSet::new());
        assert_eq!(both["S/b.pdf.md"], "S/b.pdf.md");
        assert_eq!(both["S/b.pdf"], "S/b.pdf (2).md");
    }

    #[test]
    fn long_paths_are_shortened_the_same_way_every_time() {
        let deep = format!("S/{}/{}", "Correspondence about the harbour wall ".repeat(3).trim(), "Second folder ".repeat(8).trim());
        let (a, b) = (format!("{deep}/{}.docx", "a letter ".repeat(12).trim()), format!("{deep}/short.pdf"));
        let names = plan_names([a.as_str(), &b, "S/x.pdf"].into_iter(), false, Some(150), &HashSet::new());
        let (a, b) = (&names[&a], &names[&b]);
        assert!(length(a) <= 150 && length(b) <= 150, "{a} {b}");
        assert_eq!(a.rsplit_once('/').unwrap().0, b.rsplit_once('/').unwrap().0);
        assert!(a.ends_with(".docx.md") && b.ends_with("/short.pdf.md") && a.starts_with("S/Correspondence"), "{a} {b}");
        assert_eq!(names["S/x.pdf"], "S/x.pdf.md");
    }

    #[test]
    fn front_matter_is_split_off() {
        assert_eq!(split("---\na: 1\n---\n\nText"), ("---\na: 1\n---\n", "Text"));
        assert_eq!(split("Text\n---\n"), ("", "Text\n---\n"));
    }
}
