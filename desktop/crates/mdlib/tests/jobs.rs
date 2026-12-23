//! Whole jobs, run through the real program and its converters.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

struct Bench {
    dir: TempDir,
}

fn docx(text: &str) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let o = zip::write::SimpleFileOptions::default();
    for (name, body) in [
        ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_string()),
        ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string()),
        ("word/document.xml", format!(r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"#)),
    ] {
        z.start_file(name, o).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (n, d) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(d).unwrap();
    }
    z.finish().unwrap().into_inner()
}

impl Bench {
    fn new(settings: &str) -> Self {
        let b = Self { dir: tempfile::tempdir().unwrap() };
        std::fs::create_dir_all(b.src("")).unwrap();
        b.settings(settings);
        b
    }
    fn settings(&self, extra: &str) {
        let q = |p: PathBuf| toml::Value::String(p.to_string_lossy().into()).to_string();
        let file = self.dir.path().join("job.toml");
        std::fs::write(&file, format!(
            "id=\"job\"\nname=\"Job\"\noutput={}\nsources=[{{path={}}}]\n{extra}\n", q(self.dir.path().join("out")), q(self.src(""))
        )).unwrap();
        let o = self.cli(&["import", &file.to_string_lossy()]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    fn src(&self, rel: &str) -> PathBuf {
        self.dir.path().join("My files").join(rel)
    }
    fn out(&self, rel: &str) -> PathBuf {
        self.dir.path().join("out").join(rel)
    }
    fn doc(&self, rel: &str) -> String {
        std::fs::read_to_string(self.out("My files").join(rel)).unwrap_or_else(|_| panic!("{rel} was not written"))
    }
    fn has(&self, rel: &str) -> bool {
        self.out("My files").join(rel).exists()
    }
    fn put(&self, rel: &str, data: impl AsRef<[u8]>) {
        let p = self.src(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_mdlib")).args(args).env("MDLIB_HOME", self.dir.path().join("home")).output().unwrap()
    }
    /// Run the job and return its first line of output.
    fn run(&self) -> String {
        self.run_with(&[])
    }
    fn run_with(&self, more: &[&str]) -> String {
        let o = self.cli(&[&["run", "job"], more].concat());
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        text.lines().next().unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&o.stderr))).to_string()
    }
}

fn history(b: &Bench) -> Vec<String> {
    fn walk(d: &Path, out: &mut Vec<String>) {
        for f in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if f.path().is_dir() { walk(&f.path(), out) } else { out.push(f.file_name().to_string_lossy().into()) }
        }
    }
    let mut v = vec![];
    walk(&b.out("_history"), &mut v);
    v.sort();
    v
}

const LONG: &str = "The committee met on Tuesday and agreed the budget for the year.";

#[test]
fn mirrors_folders_and_only_redoes_what_changed() {
    let b = Bench::new("");
    b.put("a/minutes.docx", docx(LONG));
    b.put("a/deep/er/page.html", format!("<h1>Title</h1><p>{LONG}</p>"));
    b.put("data.csv", "Name,Age\nAnn,41\nBob,32\n");
    b.put("notes.txt", LONG);
    b.put("ignored.xyz", "no");
    b.put("~$minutes.docx", "lock");
    b.put("old.zip", zip_of(&[("in/side.txt", LONG.as_bytes()), ("../escape.txt", LONG.as_bytes())]));
    assert_eq!(b.run(), "done: 6 converted, 0 unchanged, 0 failed, 0 sources deleted");
    assert!(b.doc("a/minutes.docx.md").contains(LONG));
    assert!(b.doc("a/deep/er/page.html.md").contains("# Title"));
    assert!(b.doc("data.csv.md").contains("| Ann | 41 |"));
    assert!(b.doc("old.zip/in/side.txt.md").contains(LONG));
    // A path that tries to leave the ZIP is kept inside its folder.
    assert!(b.has("old.zip/escape.txt.md"));
    assert!(b.out("_index.md").exists() && b.out("_index.json").exists());
    assert!(!b.dir.path().join("escape.txt").exists());
    assert_eq!(b.run(), "done: 0 converted, 6 unchanged, 0 failed, 0 sources deleted");

    b.put("notes.txt", format!("{LONG} It then closed."));
    b.put("new.txt", LONG);
    assert_eq!(b.run(), "done: 2 converted, 5 unchanged, 0 failed, 0 sources deleted");
    assert!(b.doc("notes.txt.md").contains("It then closed."));
    assert!(history(&b).is_empty(), "replaced markdown is not kept by default");

    // Deleting an output brings it back.
    std::fs::remove_file(b.out("My files/new.txt.md")).unwrap();
    assert_eq!(b.run(), "done: 1 converted, 6 unchanged, 0 failed, 0 sources deleted");
    // The same contents saved again are not converted again.
    b.put("new.txt", LONG);
    let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    std::fs::File::options().write(true).open(b.src("new.txt")).unwrap().set_modified(then).unwrap();
    assert_eq!(b.run(), "done: 0 converted, 7 unchanged, 0 failed, 0 sources deleted");
}

#[test]
fn deleted_sources_keep_their_markdown_by_default() {
    let b = Bench::new("");
    b.put("a.txt", LONG);
    b.put("b.txt", LONG);
    b.run();
    std::fs::remove_file(b.src("a.txt")).unwrap();
    assert_eq!(b.run(), "done: 0 converted, 1 unchanged, 0 failed, 1 sources deleted");
    assert!(b.doc("a.txt.md").contains("source_status: deleted"));
    assert_eq!(b.run(), "done: 0 converted, 1 unchanged, 0 failed, 0 sources deleted");
    b.put("a.txt", LONG);
    assert_eq!(b.run(), "done: 1 converted, 1 unchanged, 0 failed, 0 sources deleted");
    assert!(b.doc("a.txt.md").contains("source_status: current"));
}

#[test]
fn history_and_removal_are_choices() {
    let b = Bench::new("[keep]\nwhen_changed=\"history\"\nwhen_deleted=\"remove\"");
    b.put("a.txt", LONG);
    b.put("sub/b.txt", LONG);
    b.run();
    b.put("a.txt", format!("{LONG} Changed."));
    std::fs::remove_file(b.src("sub/b.txt")).unwrap();
    assert_eq!(b.run(), "done: 1 converted, 0 unchanged, 0 failed, 1 sources deleted");
    assert_eq!(history(&b), ["a.txt.md"]);
    assert!(!b.has("sub"));
}

#[test]
fn a_missing_drive_or_mass_deletion_does_not_empty_the_output() {
    let b = Bench::new("[keep]\nwhen_deleted=\"remove\"");
    for i in 0..12 {
        b.put(&format!("f{i}.txt"), format!("{LONG} {i}"));
    }
    b.run();
    let away = b.dir.path().join("away");
    std::fs::rename(b.src(""), &away).unwrap();
    assert!(b.run().starts_with("failed:"));
    assert!(b.doc("f3.txt.md").contains("source_status: current"));
    std::fs::rename(&away, b.src("")).unwrap();
    for i in 0..11 {
        std::fs::remove_file(b.src(&format!("f{i}.txt"))).unwrap();
    }
    assert_eq!(b.run(), "done: 0 converted, 1 unchanged, 0 failed, 11 sources deleted");
    assert!(b.has("f3.txt.md"));
}

#[test]
fn failures_are_listed_and_keep_the_earlier_markdown() {
    let b = Bench::new("");
    b.put("a.docx", docx(LONG));
    b.run();
    let whole = docx(LONG);
    b.put("a.docx", &whole[..whole.len() / 2]);
    b.put("empty.txt", "");
    let line = b.run();
    assert!(line.contains(" 1 failed"), "{line}");
    assert!(b.doc("a.docx.md").contains(LONG));
    let problems = String::from_utf8_lossy(&b.cli(&["problems", "job"]).stdout).to_string();
    assert!(problems.contains("a.docx"), "{problems}");
    // Not tried again until it changes, or someone asks.
    assert!(b.run().contains(" 0 failed"));
    assert!(b.run_with(&["--retry-failed"]).contains(" 1 failed"));
    b.put("a.docx", docx("A new and complete version of the minutes."));
    assert!(b.run().contains("1 converted"));
    assert!(b.doc("a.docx.md").contains("complete version"));
}

#[test]
fn edits_made_by_hand_are_never_lost() {
    let b = Bench::new("");
    b.put("a.txt", LONG);
    b.run();
    std::fs::write(b.out("My files/a.txt.md"), "my own notes").unwrap();
    b.put("a.txt", format!("{LONG} Changed."));
    b.run();
    assert!(b.doc("a.txt.md").contains("Changed."));
    assert_eq!(history(&b), ["a.txt.md"]);
}

#[test]
fn short_names_never_take_the_place_of_kept_documents() {
    let b = Bench::new("[extras]\nnames=\"short\"");
    b.put("report.txt", LONG);
    b.run();
    assert!(b.doc("report.md").contains(LONG));
    std::fs::remove_file(b.src("report.txt")).unwrap();
    b.put("report.docx", docx("A different document that has the same name."));
    b.run();
    assert!(b.doc("report.md").contains(LONG));
    assert!(b.doc("report.docx.md").contains("A different document"));
}

#[test]
fn settings_changes_redo_only_what_they_affect() {
    let b = Bench::new("");
    b.put("a.txt", LONG);
    b.put("b.docx", docx(LONG));
    b.run();
    b.settings("[[convert.rules]]\npattern=\"docx\"\ntools=[\"xberg\"]\nmode=\"first\"");
    assert_eq!(b.run(), "done: 1 converted, 1 unchanged, 0 failed, 0 sources deleted");
    // A type that is no longer chosen is left alone, not treated as deleted.
    b.settings("[files]\ntypes=[\"docx\"]");
    assert!(b.run().ends_with("0 sources deleted"));
    assert!(b.doc("a.txt.md").contains("source_status: current"));
}

#[test]
fn a_custom_tool_can_be_used_and_a_broken_one_falls_back() {
    let b = Bench::new("[[convert.rules]]\npattern=\"txt\"\ntools=[\"mine\",\"text\"]\nmode=\"first\"");
    b.put("a.txt", LONG);
    let tool = |program: &str, args: &str| {
        let home = b.dir.path().join("home");
        std::fs::write(home.join("settings.toml"), format!("[[custom_tools]]\nid=\"mine\"\nname=\"Mine\"\nprogram='{program}'\nargs=[{args}]\n")).unwrap();
    };
    tool("no-such-program", "\"{input}\"");
    assert!(b.run().contains("1 converted"));
    assert!(b.doc("a.txt.md").contains("converter: \"text"));
    if cfg!(windows) {
        tool("cmd", "\"/c\",\"echo A result from a custom tool & rem\",\"{input}\"");
    } else {
        tool("/bin/sh", "\"-c\",\"echo A result from a custom tool\",\"{input}\"");
    }
    assert!(b.run().contains("1 converted"));
    assert!(b.doc("a.txt.md").contains("A result from a custom tool"), "{}", b.doc("a.txt.md"));
}

#[test]
fn both_pdf_readers_work() {
    let text = "BT /F1 12 Tf 72 700 Td (The harbour committee agreed the repairs.) Tj ET";
    let pdf = format!(
        "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
         3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n\
         4 0 obj<</Length {}>>stream\n{text}\nendstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n\
         trailer<</Root 1 0 R/Size 6>>\n%%EOF", text.len()
    );
    for tool in ["liteparse", "xberg"] {
        let b = Bench::new(&format!("[[convert.rules]]\npattern=\"pdf\"\ntools=[\"{tool}\"]\nmode=\"first\""));
        b.put("a.pdf", &pdf);
        assert!(b.run().contains("1 converted"), "{}", String::from_utf8_lossy(&b.cli(&["problems", "job"]).stdout));
        assert!(b.doc("a.pdf.md").contains("harbour committee agreed"), "{}", b.doc("a.pdf.md"));
    }
}

#[test]
fn words_in_a_picture_are_read() {
    // A test card with the word TEST, drawn as thick strokes.
    let mut img = image::GrayImage::from_pixel(900, 300, image::Luma([255]));
    let mut bar = |x0: u32, y0: u32, x1: u32, y1: u32| for x in x0..x1 { for y in y0..y1 { img.put_pixel(x, y, image::Luma([0])); } };
    for x in [100, 620] { bar(x, 80, x + 120, 100); bar(x + 50, 80, x + 70, 220); }
    bar(270, 80, 290, 220); for y in [80, 140, 200] { bar(270, y, 370, y + 20); }
    bar(430, 80, 550, 100); bar(430, 80, 450, 150); bar(430, 140, 550, 160); bar(530, 150, 550, 220); bar(430, 200, 550, 220);
    let b = Bench::new("[files]\ntypes=[\"png\"]\n[convert]\nmin_chars=2");
    let mut png = std::io::Cursor::new(vec![]);
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    b.put("card.png", png.into_inner());
    assert!(b.run().contains("1 converted"), "{}", String::from_utf8_lossy(&b.cli(&["problems", "job"]).stdout));
    assert!(b.doc("card.png.md").to_uppercase().contains("TEST"), "{}", b.doc("card.png.md"));
}

#[test]
fn the_combined_library_has_the_original_markers() {
    let b = Bench::new("[extras]\ncombined=true");
    b.put("a.txt", LONG);
    b.put("b.txt", format!("{LONG} Second."));
    b.run();
    let text = std::fs::read_to_string(b.out("_library.md")).unwrap();
    assert!(text.contains("<!-- markdown-library-file: true -->"));
    assert_eq!(text.matches("mmlib:source-start").count(), 2);
    assert_eq!(text.matches("mmlib:source-end").count(), 2);
}
