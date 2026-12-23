//! Tools that are separate programs: LibreOffice, MarkItDown, Docling and your own.

use anyhow::{Context, Result, bail};
use mdlib_engine::proto::Command;
use mdlib_engine::util;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Run a program with a time limit and return what it printed.
pub fn run(cmd: &Command, args: &[String], timeout: Duration, dir: &Path) -> Result<Vec<u8>> {
    let out_path = dir.join("tool-output.txt");
    let err_path = dir.join("tool-errors.txt");
    let mut c = std::process::Command::new(&cmd.program);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out_path)?)
        .stderr(std::fs::File::create(&err_path)?)
        .current_dir(dir)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
    let mut child = util::quiet(&mut c)
        .spawn()
        .with_context(|| format!("{} could not be started", cmd.program))?;
    let started = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if started.elapsed() > timeout {
            util::kill_tree(&mut child);
            bail!("stopped after {} seconds without finishing", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    if !status.success() {
        let err = crate::text::decode(&std::fs::read(&err_path).unwrap_or_default()).0;
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no message").trim();
        bail!("{}", util::clip(last, 300));
    }
    Ok(std::fs::read(&out_path)?)
}

/// Fill in `{input}` and `{output}`. The result comes from the output file or
/// folder when the command names one, and otherwise from what it printed.
pub fn custom(cmd: &Command, input: &Path, timeout: Duration, dir: &Path) -> Result<String> {
    let output = dir.join("output.md");
    let uses = |key: &str| cmd.args.iter().any(|a| a.contains(key));
    let folder = dir.join("output");
    if uses("{output_folder}") {
        std::fs::create_dir_all(&folder)?;
    }
    let args: Vec<String> = cmd
        .args
        .iter()
        .map(|a| {
            a.replace("{input}", &input.to_string_lossy())
                .replace("{output_folder}", &folder.to_string_lossy())
                .replace("{output}", &output.to_string_lossy())
        })
        .collect();
    let printed = run(cmd, &args, timeout, dir)?;
    let data = if uses("{output_folder}") {
        let found = walk(&folder)?.into_iter().find(|p| {
            p.extension().is_some_and(|e| ["md", "markdown", "txt"].iter().any(|x| e.eq_ignore_ascii_case(x)))
        });
        std::fs::read(found.context("the tool finished but made no markdown file")?)?
    } else if uses("{output}") {
        std::fs::read(&output).context("the tool finished but made no output file")?
    } else {
        printed
    };
    Ok(crate::text::decode(&data).0)
}

fn walk(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![];
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() { found.extend(walk(&p)?) } else { found.push(p) }
    }
    Ok(found)
}

/// Have LibreOffice save the file in a modern format.
pub fn libreoffice(cmd: &Command, input: &Path, timeout: Duration, dir: &Path) -> Result<PathBuf> {
    let ext = util::ext_of(&input.to_string_lossy());
    let to = match ext.as_str() {
        "xls" | "xlsx" | "xlsm" | "ods" | "csv" => "xlsx",
        "ppt" | "pptx" | "pptm" | "odp" | "pps" => "pptx",
        "pdf" => bail!("LibreOffice is not used for PDFs"),
        "vsd" | "vsdx" | "pub" | "odg" | "cdr" | "wmf" | "emf" => "pdf",
        _ => "docx",
    };
    let out = dir.join("office");
    std::fs::create_dir_all(&out)?;
    // A profile of its own lets it run next to a LibreOffice you have open.
    let profile = dir.join("profile");
    let url = format!("file:///{}", profile.to_string_lossy().replace('\\', "/").trim_start_matches('/').replace(' ', "%20"));
    let args: Vec<String> = vec![
        format!("-env:UserInstallation={url}"),
        "--headless".into(), "--norestore".into(), "--nolockcheck".into(),
        "--convert-to".into(), to.into(),
        "--outdir".into(), out.to_string_lossy().into(),
        input.to_string_lossy().into(),
    ];
    run(cmd, &args, timeout, dir)?;
    walk(&out)?.into_iter().next().context("LibreOffice could not open the file")
}
