//! Files that describe the whole output: an index, and one combined library.

use crate::config::Job;
use crate::output;
use crate::state::{FileRow, State};
use crate::util;
use anyhow::Result;
use std::path::Path;

fn link(out: &str) -> String {
    out.chars()
        .map(|c| match c {
            ' ' => "%20".into(), '(' => "%28".into(), ')' => "%29".into(), '%' => "%25".into(), '#' => "%23".into(),
            c => c.to_string(),
        })
        .collect()
}

fn write_if_changed(path: &Path, text: &str) -> Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    util::write_atomic(path, text.as_bytes())
}

/// `_index.md` for people and AI tools, `_index.json` for programs.
pub fn write_index(job: &Job, state: &State) -> Result<()> {
    let root = Path::new(&job.output);
    let mut files = state.files_with(&["ok", "deleted"])?;
    files.sort_by_cached_key(|f| f.out.rsplit_once('/').map(|(d, n)| (d.to_lowercase(), n.to_lowercase())));
    let mut md = format!(
        "# {}\n\n{} documents converted to markdown. Each file starts with details of where it came from.\n",
        job.name, files.len()
    );
    let mut folder = None;
    for f in &files {
        let (dir, name) = f.out.rsplit_once('/').unwrap_or(("", &f.out));
        if folder != Some(dir) {
            md += &format!("\n## {dir}\n\n| Document | Title | Words | Source changed |\n| --- | --- | --- | --- |\n");
            folder = Some(dir);
        }
        let gone = if f.status == "deleted" { " (source deleted)" } else { "" };
        md += &format!(
            "| [{}]({}) | {}{gone} | {} | {} |\n",
            name.replace(['[', ']', '|'], "_"), link(&f.out), util::clip(&f.title, 90).replace('|', "\\|"), f.words,
            util::unix_to_local(f.mtime).get(..10).unwrap_or("")
        );
    }
    write_if_changed(&root.join("_index.md"), &md)?;
    let json = serde_json::json!({
        "made_by": "Markdown Library", "format": 1, "job": job.name,
        "documents": files.iter().map(|f| serde_json::json!({
            "file": f.out, "title": f.title, "source": f.shown_as, "source_sha256": f.hash,
            "source_modified": util::unix_to_local(f.mtime), "source_size": f.size,
            "source_deleted": (f.status == "deleted").then_some(&f.deleted_at),
            "words": f.words, "pages": f.pages, "pictures": f.pictures,
            "converter": format!("{} {}", f.tool, f.tool_version).trim(), "converted": f.converted_at, "notes": f.warnings,
        })).collect::<Vec<_>>()
    });
    write_if_changed(&root.join("_index.json"), &(serde_json::to_string_pretty(&json)? + "\n"))
}

const LINE: &str = "======================================================================";

/// The original tool's single-file format, which its viewer can open.
pub fn write_combined(job: &Job, state: &State) -> Result<()> {
    let root = Path::new(&job.output);
    let files = state.files_with(&["ok", "deleted"])?;
    let limit = if job.extras.combined_max_mb > 0 { job.extras.combined_max_mb * 1_000_000 } else { u64::MAX };
    let mut parts: Vec<Vec<(&FileRow, String)>> = vec![vec![]];
    let mut size = 0u64;
    for f in &files {
        let Ok(text) = std::fs::read_to_string(util::join_rel(root, &f.out)) else { continue };
        let body = output::split(&text).1.trim_end().to_string();
        if size > 0 && size + body.len() as u64 > limit {
            parts.push(vec![]);
            size = 0;
        }
        size += body.len() as u64;
        parts.last_mut().unwrap().push((f, body));
    }
    let count = parts.len();
    let name = |i: usize| if count == 1 { "_library.md".to_string() } else { format!("_library-{:02}.md", i + 1) };
    let wanted: Vec<String> = (0..count).map(name).collect();
    for old in std::fs::read_dir(root)?.flatten() {
        let n = old.file_name().to_string_lossy().to_string();
        if n.starts_with("_library") && n.ends_with(".md") && !wanted.contains(&n) {
            std::fs::remove_file(old.path())?;
        }
    }
    for (i, part) in parts.iter().enumerate() {
        let title = if count == 1 { job.name.clone() } else { format!("{} (part {} of {count})", job.name, i + 1) };
        write_if_changed(&root.join(name(i)), &combined(&title, job, part))?;
    }
    Ok(())
}

fn combined(title: &str, job: &Job, part: &[(&FileRow, String)]) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let attr = |s: &str| s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    let id = |f: &FileRow| format!("src_{}", &util::sha256(format!("{}\0{}", f.rel, f.hash).as_bytes())[..12]);
    let sources = job.sources.iter().map(|s| s.label.clone()).collect::<Vec<_>>().join(", ");
    let mut s = format!(
        "---\nmake_markdown_library:\n  type: \"library\"\n  schema_version: \"1.0\"\n  title: {}\n  description: \"\"\n  category: \"\"\n  purpose: \"\"\n  source_input: {}\n  converter_mode: {}\n  markdown_policy: \"include\"\n  sources:\n",
        q(title), q(&sources), q(&job.convert.profile)
    );
    if part.is_empty() {
        s += "    []\n";
    }
    for (f, _) in part {
        s += &format!(
            "    - id: {}\n      title: {}\n      relative_path: {}\n      fingerprint: {}\n      converter: {}\n",
            q(&id(f)), q(f.rel.rsplit('/').next().unwrap_or(&f.rel)), q(&f.rel), q(f.hash.get(..12).unwrap_or("")),
            q(format!("{} {}", f.tool, f.tool_version).trim())
        );
        if f.warnings.is_empty() {
            s += "      warnings: []\n";
        } else {
            s += "      warnings:\n";
            for w in &f.warnings {
                s += &format!("        - {}\n", q(w));
            }
        }
    }
    s += &format!(
        "---\n\n<!-- markdown-library-file: true -->\n# {title}\n\nEach source below is wrapped in START and END markers so an AI can tell the sources apart.\n\n- Sources included: {}\n\n---\n\n",
        part.len()
    );
    for (f, body) in part {
        let (id, name) = (id(f), f.rel.rsplit('/').next().unwrap_or(&f.rel));
        s += &format!(
            "<!-- mmlib:source-start id=\"{id}\" title=\"{}\" path=\"{}\" -->\n{LINE}\nSOURCE START\nFile: {}\nFingerprint: {}\nSHA256: {}\nConverter: {}\n{LINE}\n\n{body}\n\n{LINE}\nSOURCE END: {}\n{LINE}\n<!-- mmlib:source-end id=\"{id}\" -->\n\n",
            attr(name), attr(&f.rel), f.rel, f.hash.get(..12).unwrap_or(""), f.hash, format!("{} {}", f.tool, f.tool_version).trim(), f.rel
        );
    }
    s
}
