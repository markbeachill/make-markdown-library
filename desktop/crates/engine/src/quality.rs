//! Judging whether a conversion is good enough, and which of two is better.

use crate::proto::{INCOMPLETE, Reply, UNSURE};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quality {
    pub words: usize,
    /// Why the result is not good enough. Empty when it is.
    pub problem: String,
    structure: usize,
    bad: f64,
}

fn private_use(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFD)
}

pub fn judge(r: &Reply, ext: &str, min_chars: usize) -> Quality {
    let mut body = String::with_capacity(r.text.len());
    for line in r.text.lines() {
        // Picture markers are not words.
        if !line.trim_start().starts_with("![") {
            body.push_str(line);
            body.push('\n');
        }
    }
    let chars = body.chars().filter(|c| c.is_alphanumeric()).count();
    let odd = body.chars().filter(|c| *c == '\u{fffd}' || private_use(*c) || (c.is_control() && !c.is_whitespace())).count();
    let words: Vec<&str> = body.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let bad = odd as f64 / (chars + odd).max(1) as f64;
    let mut q = Quality {
        words: words.len(),
        structure: body.lines().filter(|l| l.starts_with('#')).count().min(500)
            + body.lines().filter(|l| l.starts_with('|')).count().min(2000),
        bad,
        problem: String::new(),
    };
    let flag = |mark: &str| r.warnings.iter().find_map(|w| w.strip_prefix(mark)).map(String::from);
    let latin = words.iter().filter(|w| w.is_ascii() && w.chars().all(char::is_alphabetic));
    let (count, letters) = latin.fold((0usize, 0usize), |(n, l), w| (n + 1, l + w.len()));
    if chars == 0 {
        q.problem = "no readable text was found".into();
    } else if chars < min_chars && !crate::tools::PICTURES.contains(&ext) && ext != "txt" && ext != "md" {
        q.problem = format!("only {chars} readable characters were found");
    } else if bad > 0.03 {
        q.problem = format!("{:.0}% of the characters are unreadable", bad * 100.0);
    } else if count > 200 && letters / count > 14 {
        q.problem = "the words have run together".into();
    } else if count > 200 && (letters as f64) < count as f64 * 1.8 {
        q.problem = "the words have broken into single letters".into();
    } else if let Some(p) = flag(UNSURE).or_else(|| flag(INCOMPLETE)) {
        q.problem = p;
    }
    q
}

/// More of the words wins. When two are about equal, headings and tables decide.
pub fn better(a: &Quality, b: &Quality) -> bool {
    if a.problem.is_empty() != b.problem.is_empty() {
        return a.problem.is_empty();
    }
    let usable = |q: &Quality| q.words as f64 * (1.0 - (q.bad * 10.0).min(1.0));
    let (x, y) = (usable(a), usable(b));
    if (x - y).abs() > 0.05 * x.max(y) { x > y } else { a.structure > b.structure }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn j(text: &str) -> Quality {
        judge(&Reply { text: text.into(), ..Default::default() }, "pdf", 20)
    }

    #[test]
    fn poor_results_are_noticed() {
        assert!(j("").problem.contains("no readable"));
        assert!(j("![](mdpic:0)").problem.contains("no readable"));
        assert!(j("Page 1").problem.contains("only 5"));
        assert!(j(&"\u{f0a7}\u{e001} words here ".repeat(20)).problem.contains("unreadable"));
        assert!(j(&"t h i s i s b a d ".repeat(60)).problem.contains("single letters"));
        assert!(j(&"theparishcouncilmetonmarch ".repeat(300)).problem.contains("run together"));
        assert_eq!(j("The parish council met on the third of March.").problem, "");
    }

    #[test]
    fn structure_breaks_a_tie_and_missing_words_lose() {
        let plain = j(&"council minutes record ".repeat(40));
        let headed = j(&format!("# Minutes\n\n{}", "council minutes record ".repeat(40)));
        let half = j(&format!("# Minutes\n\n{}", "council minutes record ".repeat(20)));
        assert!(better(&headed, &plain) && !better(&plain, &headed));
        assert!(better(&plain, &half));
    }
}
