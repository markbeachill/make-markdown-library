//! Pictures that a document links to by file name, rather than containing them.

use crate::proto::{Picture, Reply};
use crate::tools::PICTURES;
use crate::util;
use regex::{Captures, Regex};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"!\[([^\]]*)\]\(\s*(?:<([^>\n]+)>|([^)\s]+))(?:\s+"[^"\n]*")?\s*\)"#).unwrap());
const MOST: u64 = 100_000_000;

/// Bring along the pictures that web pages, e-books and markdown files refer to
/// by a relative path, which would not work from the output folder.
pub fn bring(path: &Path, ext: &str, want: bool, scratch: &Path, reply: &mut Reply) {
    let markdown = matches!(ext, "md" | "markdown");
    if !(markdown || matches!(ext, "html" | "htm" | "xhtml" | "epub")) || !LINK.is_match(&reply.text) {
        return;
    }
    let mut book = (ext == "epub").then(|| std::fs::File::open(path).ok().and_then(|f| zip::ZipArchive::new(f).ok())).flatten();
    let mut next = reply.pictures.iter().map(|p| p.n + 1).max().unwrap_or(0);
    let mut added: Vec<Picture> = vec![];
    let text = LINK
        .replace_all(&reply.text, |c: &Captures| {
            let whole = c[0].to_string();
            let target = c.get(2).or(c.get(3)).unwrap().as_str();
            let Some(name) = relative(target) else { return whole };
            let kind = util::ext_of(&name);
            if want && (PICTURES.contains(&kind.as_str()) || kind == "svg") {
                let file = match &mut book {
                    Some(zip) => from_book(zip, &name, &scratch.join(format!("linked-{next}.{kind}"))),
                    None => path.parent().map(|d| d.join(&name)).filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() < MOST)),
                };
                if let Some(file) = file {
                    added.push(Picture { n: next, file, alt: c[1].to_string(), ..Default::default() });
                    next += 1;
                    return format!("![{}](mdpic:{})", &c[1], next - 1);
                }
            }
            match c[1].trim() {
                _ if markdown => whole,
                "" => String::new(),
                alt => format!("[Picture: {alt}]"),
            }
        })
        .into_owned();
    reply.text = text;
    reply.pictures.extend(added);
}

/// The path of a link to a nearby file, or nothing for web addresses and the like.
fn relative(target: &str) -> Option<String> {
    let path = target.split(['?', '#']).next()?;
    let path = percent(path).replace('\\', "/");
    (!path.is_empty() && !path.starts_with('/') && !path.contains(':')).then_some(path)
}

fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Chapters sit in different folders of a book, so go by the end of the path.
fn from_book(zip: &mut zip::ZipArchive<std::fs::File>, name: &str, to: &Path) -> Option<PathBuf> {
    let end = name.split('/').filter(|p| !matches!(*p, "" | "." | "..")).collect::<Vec<_>>().join("/");
    let index = (0..zip.len()).find(|i| {
        zip.by_index(*i).is_ok_and(|f| f.name().is_ok_and(|n| n == end || n.ends_with(&format!("/{end}"))))
    })?;
    let mut data = vec![];
    zip.by_index(index).ok()?.take(MOST).read_to_end(&mut data).ok()?;
    std::fs::create_dir_all(to.parent()?).ok()?;
    std::fs::write(to, data).ok()?;
    Some(to.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearby_pictures_are_found_and_others_left() {
        let dir = std::env::temp_dir().join("mdlib-linked-test");
        std::fs::create_dir_all(dir.join("my shots")).unwrap();
        std::fs::write(dir.join("my shots/a.png"), "x").unwrap();
        let mut r = Reply { text: "![A](my%20shots/a.png) ![B](gone.png) ![C](https://example.org/c.png)".into(), ..Default::default() };
        bring(&dir.join("notes.md"), "md", true, &dir, &mut r);
        assert_eq!(r.text, "![A](mdpic:0) ![B](gone.png) ![C](https://example.org/c.png)");
        assert_eq!(r.pictures.len(), 1);
        let mut r = Reply { text: "![B](gone.png) x ![](gone.png)".into(), ..Default::default() };
        bring(&dir.join("page.html"), "html", true, &dir, &mut r);
        assert_eq!(r.text, "[Picture: B] x ");
    }
}
