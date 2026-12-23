//! Finding the files a job covers.

use crate::config::{Files, Job};
use crate::util;
use anyhow::{Context, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Entry {
    /// `label/folder/file.ext`, always with forward slashes.
    pub rel: String,
    pub path: PathBuf,
    /// What to call the source in the output, such as `D:\a.zip\b.docx`.
    pub shown_as: String,
    pub size: u64,
    pub mtime: i64,
    pub ext: String,
    /// The ZIP this came from, as a `rel`.
    pub zip: Option<String>,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub files: Vec<Entry>,
    pub zips: Vec<Entry>,
    /// Folders that could not be read. Nothing under them counts as deleted.
    pub unreadable: Vec<(String, String)>,
    /// Files left alone, with the reason.
    pub left_out: Vec<(String, String)>,
}

/// Patterns ignore case. One without a slash matches a name in any folder.
pub fn globs(patterns: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for p in patterns {
        let p = p.trim().replace('\\', "/");
        let p = p.trim_start_matches('/');
        let mut variants = vec![p.to_string()];
        if !p.starts_with("**/") {
            variants.push(format!("**/{p}"));
        }
        if !p.contains(['*', '?', '.']) {
            variants.push(format!("**/{p}/**"));
        }
        for v in variants {
            set.add(
                GlobBuilder::new(&v)
                    .case_insensitive(true)
                    .literal_separator(p.contains('/'))
                    .build()
                    .with_context(|| format!("\"{p}\" is not a valid pattern"))?,
            );
        }
    }
    Ok(set.build()?)
}

fn mtime(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn online_only(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS and FILE_ATTRIBUTE_OFFLINE
    meta.file_attributes() & (0x0040_0000 | 0x1000) != 0
}
#[cfg(not(windows))]
fn online_only(_: &std::fs::Metadata) -> bool {
    false
}

pub fn scan(job: &Job) -> Result<Scan> {
    let mut out = Scan::default();
    let exclude = globs(&job.files.exclude)?;
    let types: HashSet<&str> = job.files.types.iter().map(String::as_str).collect();
    let output = Path::new(&job.output);
    for source in &job.sources {
        let root = Path::new(&source.path);
        if let Err(e) = std::fs::read_dir(root) {
            out.unreadable.push((source.label.clone(), format!("{} could not be opened: {e}", source.path)));
            continue;
        }
        let rel_in = |p: &Path| -> String {
            p.strip_prefix(root)
                .unwrap_or(p)
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        };
        let walk = walkdir::WalkDir::new(root).sort_by_file_name().into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let rel = rel_in(e.path());
            if e.file_type().is_dir() {
                !util::same_or_inside(e.path(), output)
                    && !exclude.is_match(&rel)
                    && !exclude.is_match(format!("{rel}/x"))
            } else {
                !exclude.is_match(&rel)
            }
        });
        for item in walk {
            let item = match item {
                Ok(i) => i,
                Err(e) => {
                    let rel = e.path().map(&rel_in).unwrap_or_default();
                    let key = format!("{}/{rel}", source.label);
                    out.unreadable.push((key.trim_end_matches('/').into(), e.to_string()));
                    continue;
                }
            };
            if !item.file_type().is_file() {
                continue;
            }
            let name = item.file_name().to_string_lossy().to_string();
            let ext = util::ext_of(&name);
            let is_zip = ext == "zip" && job.files.open_zips;
            if !is_zip && !types.contains(ext.as_str()) {
                continue;
            }
            let rel = format!("{}/{}", source.label, rel_in(item.path()));
            let meta = match std::fs::metadata(item.path()) {
                Ok(m) => m,
                Err(e) => {
                    out.unreadable.push((rel, e.to_string()));
                    continue;
                }
            };
            if job.files.skip_online_only && online_only(&meta) {
                out.left_out.push((rel, "stored online only, not on this PC".into()));
                continue;
            }
            if job.files.max_mb > 0 && meta.len() > job.files.max_mb * 1_000_000 {
                out.left_out.push((rel, format!("larger than the {} MB limit", job.files.max_mb)));
                continue;
            }
            let entry = Entry {
                rel,
                shown_as: item.path().display().to_string(),
                path: item.path().to_path_buf(),
                size: meta.len(),
                mtime: mtime(&meta),
                ext,
                zip: None,
            };
            if is_zip { out.zips.push(entry) } else { out.files.push(entry) }
        }
    }
    Ok(out)
}

const MAX_ZIP_DEPTH: usize = 4;
const MAX_ZIP_TOTAL: u64 = 20_000_000_000;

pub struct Unpacked {
    pub files: Vec<Entry>,
    pub problems: Vec<String>,
}

/// Unpack the wanted files from a ZIP into a scratch folder.
pub fn unpack(zip: &Entry, files: &Files, scratch: &Path) -> Result<Unpacked> {
    let mut out = Unpacked { files: vec![], problems: vec![] };
    let mut total = 0;
    let exclude = globs(&files.exclude)?;
    unpack_into(zip, &zip.rel, files, &exclude, scratch, 1, &mut total, &mut out)?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn unpack_into(
    zip: &Entry, top: &str, files: &Files, exclude: &GlobSet, scratch: &Path, depth: usize,
    total: &mut u64, out: &mut Unpacked,
) -> Result<()> {
    let file = std::fs::File::open(&zip.path).context("the ZIP could not be opened")?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
        .context("the ZIP is damaged or not a ZIP file")?;
    let limit = if files.max_mb > 0 { files.max_mb * 1_000_000 } else { u64::MAX };
    let mut used = HashSet::new();
    for i in 0..archive.len() {
        let mut member = match archive.by_index(i) {
            Ok(m) => m,
            Err(e) => {
                out.problems.push(format!("one item could not be read ({e})"));
                continue;
            }
        };
        if member.is_dir() {
            continue;
        }
        // Rebuild the path from safe parts, so an entry cannot escape the folder.
        let raw = match member.name() {
            Ok(n) => n.replace('\\', "/"),
            Err(_) => String::from_utf8_lossy(member.name_raw()).replace('\\', "/"),
        };
        let parts: Vec<String> = raw
            .split('/')
            .filter(|p| !p.is_empty() && *p != "." && *p != "..")
            .map(util::safe_name)
            .collect();
        let Some(name) = parts.last() else { continue };
        let inner = parts.join("/");
        let ext = util::ext_of(name);
        let nested = ext == "zip";
        if (!nested && !files.types.contains(&ext)) || exclude.is_match(&inner) || raw.starts_with("__MACOSX/") {
            continue;
        }
        if member.size() > limit {
            out.problems.push(format!("{inner} is larger than the {} MB limit", files.max_mb));
            continue;
        }
        *total += member.size();
        if *total > MAX_ZIP_TOTAL {
            out.problems.push("the ZIP unpacks to more than 20 GB, so the rest was left out".into());
            break;
        }
        let rel = format!("{}/{inner}", zip.rel);
        if !used.insert(rel.to_lowercase()) {
            continue;
        }
        let path = scratch.join(format!("{}.{ext}", &util::sha256(rel.as_bytes())[..20]));
        let size = member.size();
        let copied = std::fs::File::create(&path)
            .and_then(|mut f| std::io::copy(&mut std::io::Read::take(&mut member, size.saturating_add(1)), &mut f));
        match copied {
            Ok(n) if n <= size => {}
            Ok(_) => {
                out.problems.push(format!("{inner} is larger than the ZIP says, so it was left out"));
                let _ = std::fs::remove_file(&path);
                continue;
            }
            Err(e) => {
                out.problems.push(format!("{inner} could not be unpacked ({e})"));
                let _ = std::fs::remove_file(&path);
                continue;
            }
        }
        let entry = Entry {
            shown_as: format!("{}{}{}", zip.shown_as, std::path::MAIN_SEPARATOR, inner.replace('/', std::path::MAIN_SEPARATOR_STR)),
            path, size, mtime: zip.mtime, ext, zip: Some(top.to_string()), rel,
        };
        if nested {
            if depth >= MAX_ZIP_DEPTH {
                out.problems.push(format!("{inner} is nested too deeply"));
            } else if let Err(e) = unpack_into(&entry, top, files, exclude, scratch, depth + 1, total, out) {
                out.problems.push(format!("{inner}: {e:#}"));
            }
            let _ = std::fs::remove_file(&entry.path);
        } else {
            out.files.push(entry);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclude_patterns() {
        let m = |p: &str, f: &str| globs(&[p.to_string()]).unwrap().is_match(f);
        assert!(m("~$*", "a/b/~$draft.docx"));
        assert!(m("Backup", "x/backup/old.doc"));
        assert!(m("Backup/**", "backup/a/b.doc"));
        assert!(m("*.TMP", "a/b.tmp"));
        assert!(m("Minutes/*.doc", "Minutes/a.doc"));
        assert!(!m("Minutes/*.doc", "Minutes/old/a.doc"));
        assert!(!m("Backup", "Backups/a.doc"));
    }
}
