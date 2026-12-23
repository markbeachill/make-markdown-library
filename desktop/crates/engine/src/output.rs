//! Writing markdown into the mirrored folders, without losing anything.

use crate::config::Job;
use crate::convert::Converted;
use crate::pictures::FOLDER;
use crate::scan::Entry;
use crate::state::FileRow;
use crate::util;
use anyhow::Result;
use std::collections::HashMap;
use std::path::PathBuf;

pub const HISTORY: &str = "_history";
const MADE_BY: &str = "Markdown Library";

/// Choose the output name for every file. Short names fall back to full ones
/// where two files would otherwise share a name.
pub fn plan_names<'a>(files: impl Iterator<Item = &'a str>, short: bool) -> HashMap<String, String> {
    let files: Vec<&str> = files.collect();
    let is_md = |rel: &str| matches!(crate::tools::ext(rel).as_str(), "md" | "markdown");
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
    files
        .iter()
        .map(|f| {
            let name = if is_md(f) {
                f.to_string()
            } else if short && wanted.get(&brief(f).to_lowercase()) == Some(&1) {
                brief(f)
            } else {
                format!("{f}.md")
            };
            (f.to_string(), name)
        })
        .collect()
}

pub fn picture_folder(out: &str) -> String {
    format!("{}_files", out.strip_suffix(".md").unwrap_or(out))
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
}

impl<'a> Writer<'a> {
    pub fn new(job: &'a Job) -> Self {
        let root = PathBuf::from(&job.output);
        let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string();
        Self { job, history: root.join(HISTORY).join(stamp), root }
    }

    pub fn path(&self, out: &str) -> PathBuf {
        util::join_rel(&self.root, out)
    }

    /// Move a document and its pictures into the dated history folder.
    pub fn to_history(&self, out: &str) -> Result<()> {
        for rel in [out.to_string(), picture_folder(out)] {
            let from = self.path(&rel);
            if from.exists() {
                let mut to = util::join_rel(&self.history, &rel);
                for n in 2.. {
                    if !to.exists() {
                        break;
                    }
                    to = util::join_rel(&self.history, &format!("{rel} ({n})"));
                }
                util::move_path(&from, &to)?;
            }
        }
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
        if let Some(p) = prev.filter(|p| !p.out.is_empty() && p.out != out) {
            // The naming choice has changed, so the old name is retired.
            self.remove(&p.out, &p.out_hash)?;
        }
        let folder = picture_folder(out);
        let dir = self.path(&folder);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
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
        let pics = self.path(&picture_folder(out));
        if pics.exists() {
            std::fs::remove_dir_all(pics)?;
        }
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
        let short = plan_names(files.iter().copied(), true);
        assert_eq!(short["S/a.docx"], "S/a.docx.md");
        assert_eq!(short["S/a.pdf"], "S/a.pdf.md");
        assert_eq!(short["S/b.pdf"], "S/b.md");
        assert_eq!(short["S/c.md"], "S/c.md");
        assert_eq!(short["S/C.docx"], "S/C.docx.md");
        assert_eq!(short["S/v1.2/readme"], "S/v1.2/readme.md");
        assert_eq!(plan_names(files.iter().copied(), false)["S/b.pdf"], "S/b.pdf.md");
    }

    #[test]
    fn front_matter_is_split_off() {
        assert_eq!(split("---\na: 1\n---\n\nText"), ("---\na: 1\n---\n", "Text"));
        assert_eq!(split("Text\n---\n"), ("", "Text\n---\n"));
    }
}
