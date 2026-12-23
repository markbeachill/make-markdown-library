//! Things inside modern Office files that converters usually lose: the numbers
//! behind charts, the arrows in diagrams, and speaker notes.

use anyhow::Result;
use roxmltree::{Document, Node};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Extras {
    pub charts: Vec<Item>,
    pub diagrams: Vec<Item>,
    pub notes: Vec<Item>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Item {
    /// Such as `Slide 3`. Empty for Word files.
    pub place: String,
    pub title: String,
    pub body: String,
}

type Parts = BTreeMap<String, String>;

pub fn read(path: &Path) -> Result<Extras> {
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
    let mut parts = Parts::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let Ok(name) = f.name().map(|n| n.replace('\\', "/")) else { continue };
        let wanted = (name.ends_with(".xml") || name.ends_with(".rels"))
            && ["charts/", "diagrams/", "slides/", "notesSlides/", "presentation", "_rels/"].iter().any(|p| name.contains(p));
        if wanted && f.size() < 50_000_000 {
            let mut data = vec![];
            (&mut f).take(50_000_000).read_to_end(&mut data)?;
            parts.insert(name, String::from_utf8_lossy(&data).trim_start_matches('\u{feff}').to_string());
        }
    }
    Ok(collect(&parts))
}

fn collect(parts: &Parts) -> Extras {
    let mut out = Extras::default();
    let slides = slide_order(parts);
    if slides.is_empty() {
        for (_, xml) in parts.iter().filter(|(n, _)| is_chart(n)) {
            out.charts.extend(chart(xml, ""));
        }
        for (_, xml) in parts.iter().filter(|(n, _)| n.contains("diagrams/data")) {
            out.diagrams.extend(smart_art(xml, ""));
        }
        return out;
    }
    for (i, slide) in slides.iter().enumerate() {
        let place = format!("Slide {}", i + 1);
        for (kind, target) in rels(parts, slide) {
            let Some(xml) = parts.get(&target) else { continue };
            match kind.as_str() {
                "chart" => out.charts.extend(chart(xml, &place)),
                "diagramData" => out.diagrams.extend(smart_art(xml, &place)),
                "notesSlide" => {
                    let body = notes(xml);
                    if !body.is_empty() {
                        out.notes.push(Item { place: place.clone(), title: String::new(), body });
                    }
                }
                _ => {}
            }
        }
        if let Some(d) = parts.get(slide).and_then(|xml| flowchart(xml, &place)) {
            out.diagrams.push(d);
        }
    }
    out
}

fn is_chart(name: &str) -> bool {
    name.rsplit('/').next().is_some_and(|f| f.starts_with("chart") && f.ends_with(".xml")) && name.contains("charts/")
}

/// Relationships of a part, as (kind, full target name).
fn rels(parts: &Parts, part: &str) -> Vec<(String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(xml) = parts.get(&format!("{dir}/_rels/{file}.rels")) else { return vec![] };
    let Ok(doc) = Document::parse(xml) else { return vec![] };
    doc.descendants()
        .filter(|n| n.has_tag_name_local("Relationship"))
        .filter_map(|n| {
            let kind = n.attribute("Type")?.rsplit('/').next()?.to_string();
            let target = n.attribute("Target")?;
            let mut path: Vec<&str> = if target.starts_with('/') { vec![] } else { dir.split('/').collect() };
            for p in target.split('/') {
                match p {
                    "" | "." => {}
                    ".." => { path.pop(); }
                    p => path.push(p),
                }
            }
            Some((kind, path.join("/")))
        })
        .collect()
}

/// Slides in the order they are shown, which is not always the file order.
fn slide_order(parts: &Parts) -> Vec<String> {
    let main = "ppt/presentation.xml";
    let Some(doc) = parts.get(main).and_then(|x| Document::parse(x).ok()) else { return vec![] };
    let Some(rel_doc) = parts.get("ppt/_rels/presentation.xml.rels").and_then(|x| Document::parse(x).ok()) else { return vec![] };
    let targets: BTreeMap<&str, &str> = rel_doc
        .descendants()
        .filter_map(|n| Some((n.attribute("Id")?, n.attribute("Target")?)))
        .collect();
    doc.descendants()
        .filter(|n| n.has_tag_name_local("sldId"))
        .filter_map(|n| n.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value()))
        .filter_map(|id| targets.get(id))
        .map(|t| if let Some(t) = t.strip_prefix('/') { t.to_string() } else { format!("ppt/{t}") })
        .collect()
}

trait Local {
    fn has_tag_name_local(&self, name: &str) -> bool;
    fn first(&self, name: &str) -> Option<Self>
    where
        Self: Sized;
    fn all_text(&self) -> String;
}
impl<'a, 'i> Local for Node<'a, 'i> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
    fn first(&self, name: &str) -> Option<Self> {
        self.descendants().find(|n| n.has_tag_name_local(name))
    }
    /// The words in a shape, with paragraphs kept apart.
    fn all_text(&self) -> String {
        let paras: Vec<String> = self
            .descendants()
            .filter(|n| n.has_tag_name_local("p"))
            .map(|p| p.descendants().filter(|n| n.has_tag_name_local("t")).filter_map(|n| n.text()).collect::<String>())
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|s| !s.is_empty())
            .collect();
        paras.join("\n")
    }
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").trim().to_string()
}

fn number(s: &str) -> String {
    match s.parse::<f64>() {
        // Stored numbers often carry rounding noise such as 0.30000000000000004.
        Ok(v) if s.len() > 12 => {
            let t = format!("{v:.6}");
            t.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        _ => s.to_string(),
    }
}

/// The values stored with a chart, by position.
fn points(node: Option<Node>) -> BTreeMap<usize, String> {
    let Some(node) = node else { return BTreeMap::new() };
    let mut levels: Vec<BTreeMap<usize, String>> = vec![];
    let read = |n: Node| -> BTreeMap<usize, String> {
        n.descendants()
            .filter(|p| p.has_tag_name_local("pt"))
            .filter_map(|p| Some((p.attribute("idx")?.parse().ok()?, number(p.first("v")?.text()?.trim()))))
            .collect()
    };
    let lvls: Vec<Node> = node.descendants().filter(|n| n.has_tag_name_local("lvl")).collect();
    if lvls.len() < 2 {
        return read(node);
    }
    for l in lvls {
        levels.push(read(l));
    }
    // Grouped labels: the outer level is only given where it changes.
    let mut out = levels[0].clone();
    for level in &levels[1..] {
        for (i, label) in &mut out {
            if let Some((_, outer)) = level.range(..=*i).next_back() {
                *label = format!("{outer} / {label}");
            }
        }
    }
    out
}

fn chart(xml: &str, place: &str) -> Option<Item> {
    let doc = Document::parse(xml).ok()?;
    let root = doc.root_element();
    let title = root
        .first("chart")?
        .children()
        .find(|n| n.has_tag_name_local("title"))
        .map(|t| t.all_text().replace('\n', " "))
        .unwrap_or_default();
    let kind = root
        .first("plotArea")?
        .children()
        .map(|n| n.tag_name().name())
        .find(|n| n.ends_with("Chart"))?
        .trim_end_matches("Chart")
        .trim_end_matches("3D")
        .to_string();
    let series: Vec<(String, BTreeMap<usize, String>, BTreeMap<usize, String>)> = root
        .descendants()
        .filter(|n| n.has_tag_name_local("ser"))
        .enumerate()
        .map(|(i, s)| {
            let child = |names: &[&str]| s.children().find(|n| n.is_element() && names.contains(&n.tag_name().name()));
            let name = child(&["tx"])
                .and_then(|t| t.first("v").and_then(|v| v.text().map(String::from)))
                .unwrap_or_else(|| format!("Series {}", i + 1));
            (name, points(child(&["cat", "xVal"])), points(child(&["val", "yVal"])))
        })
        .collect();
    if series.iter().all(|s| s.2.is_empty()) {
        return None;
    }
    let mut body = String::new();
    let shared = series.iter().all(|s| s.1 == series[0].1 || s.1.is_empty());
    let mut table = |label: &str, cols: Vec<(&str, &BTreeMap<usize, String>)>, cats: &BTreeMap<usize, String>| {
        let last = cols.iter().filter_map(|c| c.1.keys().next_back()).chain(cats.keys().next_back()).max().copied().unwrap_or(0);
        body.push_str(&format!("| {label} |{}\n|{}\n",
            cols.iter().map(|c| format!(" {} |", cell(c.0))).collect::<String>(), " --- |".repeat(cols.len() + 1)));
        for i in 0..=last.min(5000) {
            let row = cols.iter().map(|c| format!(" {} |", c.1.get(&i).map(|v| cell(v)).unwrap_or_default())).collect::<String>();
            let cat = cats.get(&i).map(|c| cell(c)).unwrap_or_else(|| (i + 1).to_string());
            body.push_str(&format!("| {cat} |{row}\n"));
        }
        body.push('\n');
    };
    let empty = BTreeMap::new();
    if shared {
        table(" ".trim(), series.iter().map(|s| (s.0.as_str(), &s.2)).collect(), series.iter().map(|s| &s.1).find(|c| !c.is_empty()).unwrap_or(&empty));
    } else {
        for s in &series {
            table("X", vec![(s.0.as_str(), &s.2)], &s.1);
        }
    }
    let name = if title.is_empty() { format!("{} chart", capital(&kind)) } else { format!("{title} ({kind} chart)") };
    Some(Item { place: place.into(), title: name, body: body.trim_end().to_string() })
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn node_text(s: &str) -> String {
    s.replace('"', "'").replace('\n', "<br>")
}

/// Shapes joined by connectors, written as a Mermaid flowchart.
fn flowchart(xml: &str, place: &str) -> Option<Item> {
    let doc = Document::parse(xml).ok()?;
    let mut shapes: BTreeMap<&str, (String, bool)> = BTreeMap::new();
    for sp in doc.descendants().filter(|n| n.has_tag_name_local("sp")) {
        if let Some(id) = sp.first("cNvPr").and_then(|n| n.attribute("id")) {
            let choice = sp.first("prstGeom").and_then(|g| g.attribute("prst")).is_some_and(|p| p.to_lowercase().contains("decision") || p == "diamond");
            shapes.insert(id, (sp.first("txBody").map(|t| t.all_text()).unwrap_or_default(), choice));
        }
    }
    let mut lines = vec![];
    let mut used = std::collections::BTreeSet::new();
    for c in doc.descendants().filter(|n| n.has_tag_name_local("cxnSp")) {
        let end = |n: &str| c.first(n).and_then(|e| e.attribute("id")).filter(|id| shapes.contains_key(id));
        let (Some(a), Some(b)) = (end("stCxn"), end("endCxn")) else { continue };
        let line = c.first("ln");
        let arrow = |n: &str| line.and_then(|l| l.first(n)).and_then(|e| e.attribute("type")).is_some_and(|t| t != "none");
        let (head, tail) = (arrow("headEnd"), arrow("tailEnd"));
        used.extend([a, b]);
        lines.push(match (head, tail) {
            (true, true) => format!("  s{a} <--> s{b}"),
            (true, false) => format!("  s{b} --> s{a}"),
            (false, true) => format!("  s{a} --> s{b}"),
            (false, false) => format!("  s{a} --- s{b}"),
        });
    }
    if lines.is_empty() || used.iter().all(|id| shapes[*id].0.is_empty()) {
        return None;
    }
    let names = used.iter().map(|id| {
        let (text, choice) = &shapes[*id];
        let text = if text.is_empty() { "(no text)".into() } else { node_text(text) };
        if *choice { format!("  s{id}{{\"{text}\"}}") } else { format!("  s{id}[\"{text}\"]") }
    });
    let body = format!("```mermaid\nflowchart LR\n{}\n{}\n```", names.collect::<Vec<_>>().join("\n"), lines.join("\n"));
    Some(Item { place: place.into(), title: "Diagram".into(), body })
}

/// SmartArt, written as a nested list.
fn smart_art(xml: &str, place: &str) -> Option<Item> {
    let doc = Document::parse(xml).ok()?;
    let mut text: BTreeMap<&str, String> = BTreeMap::new();
    let mut top = "";
    for pt in doc.descendants().filter(|n| n.has_tag_name_local("pt")) {
        let id = pt.attribute("modelId")?;
        match pt.attribute("type").unwrap_or("node") {
            "doc" => top = id,
            "node" | "asst" => { text.insert(id, pt.all_text().replace('\n', " ")); }
            _ => {}
        }
    }
    let mut under: BTreeMap<&str, Vec<(usize, &str)>> = BTreeMap::new();
    for c in doc.descendants().filter(|n| n.has_tag_name_local("cxn")) {
        if c.attribute("type").unwrap_or("parOf") == "parOf"
            && let (Some(a), Some(b)) = (c.attribute("srcId"), c.attribute("destId"))
        {
            under.entry(a).or_default().push((c.attribute("srcOrd").and_then(|o| o.parse().ok()).unwrap_or(0), b));
        }
    }
    fn list(id: &str, depth: usize, under: &BTreeMap<&str, Vec<(usize, &str)>>, text: &BTreeMap<&str, String>, out: &mut String) {
        let mut kids = under.get(id).cloned().unwrap_or_default();
        kids.sort();
        for (_, k) in kids.into_iter().filter(|_| depth < 20) {
            if let Some(t) = text.get(k).filter(|t| !t.is_empty()) {
                out.push_str(&format!("{}- {t}\n", "  ".repeat(depth)));
            }
            list(k, depth + 1, under, text, out);
        }
    }
    let mut body = String::new();
    list(top, 0, &under, &text, &mut body);
    (!body.is_empty()).then(|| Item { place: place.into(), title: "Diagram".into(), body: body.trim_end().into() })
}

fn notes(xml: &str) -> String {
    let Ok(doc) = Document::parse(xml) else { return String::new() };
    doc.descendants()
        .filter(|n| n.has_tag_name_local("sp"))
        .filter(|sp| sp.first("ph").and_then(|p| p.attribute("type")).is_some_and(|t| t == "body"))
        .map(|sp| sp.all_text().replace('\n', "\n\n"))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}
