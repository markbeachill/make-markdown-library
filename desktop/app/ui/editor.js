import { act, api, appInfo, count, h, message, native, toast, toolName } from "./lib.js";
import { tabs } from "./job.js";

const GROUPS = [
  ["PDF", ["pdf"]],
  ["Word and similar", ["doc", "docx", "docm", "odt", "rtf", "wpd"]],
  ["PowerPoint and similar", ["ppt", "pptx", "pptm", "odp"]],
  ["Excel and tables", ["xls", "xlsx", "xlsm", "ods", "csv", "tsv"]],
  ["Web pages and e-books", ["html", "htm", "epub"]],
  ["Email", ["msg", "eml"]],
  ["Text", ["txt", "md", "markdown", "log", "json", "xml"]],
  ["Pictures (reads any words in them)", ["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp"]],
];
const LANGUAGES = [["eng", "English"], ["cym", "Welsh"], ["gle", "Irish"], ["gla", "Scottish Gaelic"], ["fra", "French"], ["deu", "German"],
  ["spa", "Spanish"], ["ita", "Italian"], ["por", "Portuguese"], ["nld", "Dutch"], ["pol", "Polish"], ["lat", "Latin"]];
const DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const REASONS = { new: "new", changed: "changed", new_settings: "affected by new settings", missing: "missing from the output", retry: "to try again", forced: "to redo" };
const SECTIONS = ["Files", "Converting", "Pictures", "Keeping and schedule", "Extras"];

/* Form pieces. Each reads and writes one value in the job being edited. */
const lines = t => t.split("\n").map(s => s.trim()).filter(Boolean);
const field = (label, hint, input) => h("label.field", null, h("span.label", null, label), input, hint && h("span.small.soft", null, hint));

function check(o, key, label, hint, then) {
  return h("label.pick", null,
    h("input", { type: "checkbox", checked: o[key], onchange: e => { o[key] = e.target.checked; changed(); then?.(); } }),
    h("span", null, label, hint && h("span.small.soft", null, hint)));
}
let radios = 0;
function choice(o, key, options, then) {
  const name = "choice" + ++radios;
  return h(".stack.tight", { role: "radiogroup" }, options.map(([value, label, hint]) => h("label.pick", null,
    h("input", { type: "radio", name, checked: o[key] === value, onchange: () => { o[key] = value; changed(); then?.(); } }),
    h("span", null, label, hint && h("span.small.soft", null, hint)))));
}
const number = (o, key, min, max) => h("input", { type: "number", min, max, value: o[key], oninput: e => {
  const n = Math.round(Number(e.target.value));
  if (e.target.value !== "" && n >= min && n <= max) { o[key] = n; changed(); }
}, onchange: e => { e.target.value = o[key]; } });
const text = (o, key, attrs = {}) => h("input", { type: "text", value: o[key], ...attrs, oninput: e => { o[key] = e.target.value; changed(); } });
const area = (o, key, attrs = {}) => h("textarea", { spellcheck: "false", value: Array.isArray(o[key]) ? o[key].join("\n") : o[key], ...attrs,
  oninput: e => { o[key] = Array.isArray(o[key]) ? lines(e.target.value) : e.target.value; changed(); } });
const group = (title, ...rest) => h("section.group", null, title && h("h2", null, title), rest);
/** A part that is only shown when it applies. */
const only = (test, ...rest) => { const el = h(".sub", null, rest); el.sync = () => { el.hidden = !test(); }; el.sync(); return el; };

let changed = () => {};

export async function editorPage(id) {
  const [job, info, app] = await Promise.all([id ? api("job", { id }) : api("new_job"), api("tools"), appInfo]);
  if (!id) job.name = "";
  const saved = () => JSON.stringify(job);
  let before = saved(), section = 0, blocked = false;
  const body = h(".stack"), sections = h("nav.tabs", { "aria-label": "Settings" }), outcome = h("div", { role: "status" });
  const save = h("button.main", { type: "button", onclick: act(() => store(false)) }, id ? "Save" : "Create job");
  const saveRun = h("button", { type: "button", onclick: act(() => store(true)) }, id ? "Save and run" : "Create and run");

  async function store(run) {
    try {
      const r = await api("save_job", { job });
      Object.assign(job, r.job);
      before = saved();
      if (r.schedule_problem) toast("Saved, but the schedule could not be set: " + r.schedule_problem);
      else toast(id ? "Saved" : "Job created");
      if (run) await api("run", { id: r.job.id });
      if (run || !id) location.hash = `#/job/${r.job.id}/overview`;
      else outcome.replaceChildren();
    } catch (e) {
      outcome.replaceChildren(h(".note.bad", null, message(e)));
    }
  }

  const draw = () => {
    sections.replaceChildren(...SECTIONS.map((s, i) => h("a", { href: "#", "aria-current": i === section ? "page" : null, onclick: e => {
      e.preventDefault(); section = i; draw();
    } }, s)));
    body.replaceChildren(...[filesPart, convertPart, picturesPart, keepPart, extrasPart][section](job, info.tools, app, draw).flat());
  };

  changed = () => { blocked = false; };
  draw();
  const page = h(".page", null,
    h(".head", null, h("h1", null, id ? job.name : "New job")), id && tabs(id, "settings"),
    field("Name", null, text(job, "name", { placeholder: "For example, Committee papers" })),
    sections, body,
    h(".savebar", null, outcome, h(".row", null, save, saveRun,
      h("button", { type: "button", onclick: act(async () => {
        outcome.replaceChildren(h("p.soft", null, "Looking through the folders"));
        try { outcome.replaceChildren(preview(await api("preview", { job }), info.tools)); }
        catch (e) { outcome.replaceChildren(h(".note.bad", null, message(e))); }
      }) }, "Preview"))));
  page.leave = () => {
    if (saved() === before || blocked) return true;
    blocked = true;
    outcome.replaceChildren(h(".note.warn", null, "You have changes that are not saved. Save them, or choose the page again to leave without saving."));
    return false;
  };
  return page;
}

function preview(p, tools) {
  const types = Object.entries(p.by_type).sort((a, b) => b[1] - a[1]).map(([t, n]) => `${n.toLocaleString("en-GB")} ${t || "without a type"}`);
  const reasons = Object.entries(p.reasons).map(([r, n]) => `${n.toLocaleString("en-GB")} ${REASONS[r] || r}`);
  return h(".note", null,
    h("p", null, h("strong", null, count(p.to_convert, "file") + " to convert"), reasons.length ? `: ${reasons.join(", ")}. ` : ". ",
      `${count(p.unchanged, "file")} already up to date.`, p.zips_to_open ? ` ${count(p.zips_to_open, "ZIP file")} to open as well.` : ""),
    types.length > 0 && h("p", null, "By type: " + types.join(", ")),
    p.unreadable.map(([, why]) => h("p.bad", null, why)),
    p.missing_tools.length > 0 && h("p.warn", null, "Not installed, so other tools will be used: " + p.missing_tools.map(t => toolName(tools, t)).join(", ")),
    p.sample.length > 0 && h("details", null, h("summary", null, "Files to convert"), h("table.small", null,
      h("thead", null, h("tr", null, h("th", null, "File"), h("th", null, "Tools"))),
      h("tbody", null, p.sample.map(s => h("tr", null, h("td.wrap", null, s.rel),
        h("td", null, s.tools.map(t => toolName(tools, t)).join(s.best ? " and " : ", then "))))))),
    p.left_out_total > 0 && h("details", null, h("summary", null, count(p.left_out_total, "file") + " left out"),
      p.left_out.map(([rel, why]) => h("p.small.wrap", null, `${rel}: ${why}`))));
}

/* Files */
function filesPart(job, tools, app, draw) {
  const named = job.sources.length > 1;
  const chosen = new Set(job.files.types);
  const known = new Set(GROUPS.flatMap(g => g[1]));
  const set = (list, on) => {
    for (const t of list) on ? chosen.add(t) : chosen.delete(t);
    job.files.types = [...chosen];
    changed();
  };
  const other = { types: [...chosen].filter(t => !known.has(t)).join(", ") };
  return [
    group("Folders to read",
      job.sources.map((s, i) => h(".folder" + (named ? ".named" : ""), null,
        text(s, "path", { "aria-label": "Folder", placeholder: "C:\\Users\\you\\Documents" }),
        named && text(s, "label", { "aria-label": "Name in the output", placeholder: "Name in the output" }),
        h("button", { type: "button", onclick: act(async () => { const [p] = await native.pickFolders(); if (p) { s.path = p; draw(); } }) }, "Choose"),
        h("button.link", { type: "button", onclick: () => { job.sources.splice(i, 1); draw(); } }, "Remove"))),
      h(".row", null, h("button", { type: "button", onclick: act(async () => {
        const picked = native.here ? await native.pickFolders() : [""];
        for (const path of picked) if (!path || !job.sources.some(s => s.path === path)) job.sources.push({ path, label: "" });
        draw();
      }) }, job.sources.length ? "Add another folder" : "Add a folder"),
      native.here && h("button.link", { type: "button", onclick: () => { job.sources.push({ path: "", label: "" }); draw(); } }, "Type a path"))),
    group("Where the markdown goes",
      h(".folder", null, text(job, "output", { "aria-label": "Output folder", placeholder: "C:\\Users\\you\\Documents\\Markdown" }),
        h("button", { type: "button", onclick: act(async () => { const [p] = await native.pickFolders(); if (p) { job.output = p; draw(); } }) }, "Choose")),
      h("p.small.soft", null, "The folders above are copied here with the same layout, holding markdown in place of the originals. It has to be outside the folders being read.")),
    group("File types",
      h(".types", null, GROUPS.map(([label, list]) => {
        const small = list.map(t => h("input", { type: "checkbox", checked: chosen.has(t), onchange: e => { set([t], e.target.checked); sync(); } }));
        const all = h("input", { type: "checkbox", onchange: e => { set(list, e.target.checked); small.forEach(b => { b.checked = e.target.checked; }); sync(); } });
        const sync = () => { const n = list.filter(t => chosen.has(t)).length; all.checked = n === list.length; all.indeterminate = n > 0 && n < list.length; };
        sync();
        return h("div", null, h("label.pick", null, all, h("span", null, label)),
          list.length > 1 && h(".small", null, list.map((t, i) => h("label", null, small[i], t))));
      })),
      field("Other types", "Separated by commas, such as sql, py. They are read as plain text.", h("input", { type: "text", value: other.types, onchange: e => {
        set([...chosen].filter(t => !known.has(t)), false);
        set(e.target.value.split(/[\s,]+/).map(t => t.replace(/^\*?\./, "").toLowerCase()).filter(Boolean), true);
      } })),
      check(job.files, "open_zips", "Look inside ZIP files", "Each ZIP becomes a folder.")),
    group("Leave out",
      field("Files and folders to leave out", "One pattern on each line. Backup/** leaves out a folder, and *draft* leaves out any file with draft in its name.", area(job.files, "exclude", { class: "code" })),
      check(job.files, "skip_online_only", "Leave out files that are only in the cloud", "Stops OneDrive and similar from downloading everything."),
      field("Largest file, in MB", null, number(job.files, "max_mb", 1, 100000))),
  ];
}

/* Converting */
function convertPart(job, tools, app, draw) {
  const c = job.convert;
  const shown = h("tbody");
  const drawRoutes = () => shown.replaceChildren(...app.profiles.find(p => p.id === c.profile).routes.map(({ type, route }) =>
    h("tr", null, h("td", null, type), h("td", null, route.tools.map(t => toolName(tools, t)).join(route.best ? " and " : ", then ") + (route.best && route.tools.length > 1 ? ", keeping the best" : "")))));
  drawRoutes();
  const force = only(() => c.ocr.mode !== "off", ocrMore(c.ocr));
  return [
    group("Quality",
      choice(c, "profile", [
        ["fast", "Fast", "Uses the first tool that gives a good result."],
        ["balanced", "Balanced", "Reads each PDF with two tools and keeps the better text. Uses the first good result for other files."],
        ["thorough", "Thorough", "Reads each PDF with every tool you have and keeps the best. Much slower."],
      ], drawRoutes),
      h("details", null, h("summary", null, "Which tools this uses"), h("table", null, h("thead", null, h("tr", null, h("th", null, "Type"), h("th", null, "Tools"))), shown),
        h("p.small.soft.gap", null, "If a result is empty, garbled or has words run together, the next tool is tried."))),
    group("Your own choice of tools",
      h("p.soft", null, "Rules here come before the quality setting. The first rule that matches a file is used."),
      c.rules.map((r, i) => ruleView(c.rules, r, i, tools, draw)),
      h(".row", null, h("button", { type: "button", onclick: () => { c.rules.push({ pattern: "", tools: [], mode: "first" }); changed(); draw(); } }, "Add a rule"))),
    group("Scanned pages",
      choice(c.ocr, "mode", [
        ["auto", "Read pages that have no text", "Scans are recognised and read, including sideways ones."],
        ["force", "Read every page as a picture", "For PDFs whose own text is wrong. Slow."],
        ["off", "Do not read scans"],
      ], () => force.sync()), force),
    group("PDF files",
      check(c.pdf, "tables", "Keep tables as tables"),
      check(c.pdf, "headers_footers", "Keep repeated headers and footers"),
      check(c.pdf, "links", "Keep links"),
      field("Pages to read", "0 reads all of them.", number(c.pdf, "max_pages", 0, 100000)),
      field("Passwords to try", "One on each line. They are kept in this job's settings file on this PC, and are not encrypted.", area(c.pdf, "passwords", { class: "code" }))),
    h("details", null, h("summary", null, "Advanced"), h(".stack.gap", null, group(null,
      field("Try another tool when there are fewer readable characters than", null, number(c, "min_chars", 0, 10000)),
      field("Give up on a file after this many seconds", null, number(c, "timeout_secs", 10, 86400)),
      field("Extra Xberg settings", "JSON, merged into the settings above.", area(c.advanced, "xberg", { class: "code" })),
      field("Extra LiteParse settings", "JSON, merged into the settings above.", area(c.advanced, "liteparse", { class: "code" }))))),
  ];
}

function ocrMore(ocr) {
  const known = LANGUAGES.map(l => l[0]);
  const pick = (code, on) => { ocr.languages = on ? [...new Set([...ocr.languages, code])] : ocr.languages.filter(l => l !== code); changed(); };
  return [
    h(".field", null, h("span.label", null, "Languages"), h(".row", null, LANGUAGES.map(([code, name]) => h("label.pick", null,
      h("input", { type: "checkbox", checked: ocr.languages.includes(code), onchange: e => pick(code, e.target.checked) }), h("span", null, name)))),
      h("span.small.soft", null, "English is built in. Others are downloaded once, the first time they are needed.")),
    field("Other language codes", "Three-letter Tesseract codes, such as ukr.", h("input", { type: "text", value: ocr.languages.filter(l => !known.includes(l)).join(", "), onchange: e => {
      ocr.languages = [...ocr.languages.filter(l => known.includes(l)), ...e.target.value.split(/[\s,]+/).filter(Boolean)]; changed();
    } })),
    check(ocr, "best_models", "Use the most accurate models", "Slower, and downloaded once."),
    field("Detail, in dots per inch", "300 suits most scans. Try 400 for small print.", number(ocr, "dpi", 100, 600)),
  ];
}

function ruleView(rules, r, i, tools, draw) {
  const redo = fn => () => { fn(); changed(); draw(); };
  const rest = tools.filter(t => !r.tools.includes(t.id));
  return h(".rule", null,
    h(".row", null, h("label.row", null, "For ", text(r, "pattern", { placeholder: "pdf, or Minutes/**/*.doc", "aria-label": "File type or pattern", class: "code" })),
      i > 0 && h("button.link", { type: "button", onclick: redo(() => { rules.splice(i - 1, 0, rules.splice(i, 1)[0]); }) }, "Move up"),
      h("button.link", { type: "button", onclick: redo(() => rules.splice(i, 1)) }, "Remove rule")),
    h(".row", null, r.tools.length > 0 ? r.tools.map((t, n) => h("span.chip", null, toolName(tools, t),
      n > 0 && h("button", { type: "button", "aria-label": `Move ${toolName(tools, t)} earlier`, title: "Move earlier", onclick: redo(() => { r.tools.splice(n - 1, 0, r.tools.splice(n, 1)[0]); }) }, "\u2039"),
      h("button", { type: "button", "aria-label": `Remove ${toolName(tools, t)}`, title: "Remove", onclick: redo(() => r.tools.splice(n, 1)) }, "\u00d7"))) : h("span.warn", null, "Add at least one tool"),
      rest.length > 0 && h("select", { "aria-label": "Add a tool", value: "", onchange: e => { r.tools.push(e.target.value); changed(); draw(); } },
        h("option", { value: "" }, "Add a tool"), rest.map(t => h("option", { value: t.id }, t.name + (t.ready ? "" : " (not installed)"))))),
    r.tools.length > 1 && h("select", { "aria-label": "How to use the tools", value: r.mode || "first", onchange: e => { r.mode = e.target.value; changed(); } },
      h("option", { value: "first" }, "Stop at the first good result"), h("option", { value: "best" }, "Use them all and keep the best")));
}

/* Pictures */
function picturesPart(job) {
  const p = job.pictures, d = p.describe;
  const models = h("datalist", { id: "models" }), found = h("span.small.soft", { role: "status" });
  const ai = only(() => d.enabled,
    field("Address of the AI program", "LM Studio normally uses http://localhost:1234/v1 and Ollama uses http://localhost:11434/v1. Only addresses on this PC are allowed.", text(d, "address")),
    h(".field", null, h("span.label", null, "Model"), h(".row", null, text(d, "model", { list: "models", "aria-label": "Model" }), models,
      h("button", { type: "button", onclick: act(async () => {
        const list = await api("models", { address: d.address });
        models.replaceChildren(...list.map(m => h("option", { value: m })));
        found.textContent = list.length ? "Found: " + list.join(", ") : "No models are loaded.";
      }) }, "Find models"), found), h("span.small.soft", null, "Choose one that can see pictures.")),
    field("What to ask", null, area(d, "prompt", { spellcheck: "true" })),
    field("Most pictures to describe in one run", "The rest are done next time. 0 means no limit.", number(d, "max_per_run", 0, 1000000)));
  return [
    group("Pictures in documents",
      check(p, "save", "Save pictures next to the markdown", "The text links to each one, in the place where it appeared."),
      check(p, "read_text", "Read the words in pictures", "Adds any text found to the document, so it can be searched and used by an AI."),
      check(p, "skip_clutter", "Leave out logos, lines and repeated decoration"),
      check(p, "contact_sheet", "Make one numbered sheet of all the pictures", "Handy to give an AI one image rather than dozens."),
      field("Smallest picture to keep, in pixels", null, number(p, "min_pixels", 1, 5000))),
    group("Charts and diagrams as text",
      check(p, "charts", "Turn Office charts into tables of their numbers"),
      check(p, "diagrams", "Turn Office diagrams into text", "Shapes joined by connectors become a Mermaid flowchart, and SmartArt becomes a list.")),
    group("Whole pages",
      check(p, "page_snapshots", "Save a picture of pages with little text but lots of graphics", "For maps, plans and posters in PDFs.")),
    group("Descriptions",
      check(d, "enabled", "Describe pictures using an AI model on this PC", "Needs a program such as LM Studio or Ollama. Pictures are never sent over the internet.", () => ai.sync()), ai),
  ];
}

/* Keeping and schedule */
function keepPart(job, tools, app, draw) {
  const s = job.schedule;
  return [
    group("When an original changes",
      choice(job.keep, "when_changed", [["replace", "Replace the markdown"], ["history", "Replace it, and keep the earlier version", "Earlier versions go into a dated folder inside _history."]])),
    group("When an original is deleted",
      choice(job.keep, "when_deleted", [
        ["keep", "Keep the markdown where it is", "The document is marked to say that its source has gone."],
        ["history", "Move the markdown into _history"],
        ["remove", "Delete the markdown too", "If most of the files vanish at once, the markdown is kept in case it was a mistake."],
      ])),
    group("When these settings change", check(job.keep, "redo_on_new_settings", "Convert the affected files again on the next run")),
    group("Schedule",
      choice(s, "mode", [["off", "No schedule"], ["daily", "Every day"], ["weekly", "On chosen days"], ["every", "Every so many minutes"]], draw),
      s.mode === "weekly" && h(".row", null, DAYS.map(d => h("label.pick", null, h("input", { type: "checkbox", checked: s.days.includes(d), onchange: e => {
        s.days = DAYS.filter(x => (x === d ? e.target.checked : s.days.includes(x))); changed();
      } }), h("span", null, d)))),
      ["daily", "weekly"].includes(s.mode) && field("Time", null, h(".row", null, h("input", { type: "time", value: s.time, onchange: e => { if (e.target.value) { s.time = e.target.value; changed(); } } }))),
      s.mode === "every" && field("Minutes between runs", null, number(s, "every_minutes", 5, 1439)),
      s.mode !== "off" && h("p.small.soft", null, "Windows starts the run, so this app does not have to be open. You need to be signed in. A run missed while the PC was off starts when you are next signed in."),
      check(s, "watch", "Also run when files change", "Works while this app is open or in the notification area. Waits until the folder has been quiet for 10 seconds.")),
  ];
}

/* Extras */
function extrasPart(job) {
  const x = job.extras;
  const size = only(() => x.combined, field("Start another file after this many MB", "0 keeps everything in one file.", number(x, "combined_max_mb", 0, 100000)));
  return [
    group("In each document",
      check(x, "details_at_top", "Start with details of the original", "Its location, date, size and fingerprint, and the tool that converted it."),
      check(x, "speaker_notes", "Include the notes from presentations")),
    group("File names", choice(x, "names", [["full", "Keep the original type in the name", "report.pdf becomes report.pdf.md"], ["short", "Use short names", "report.pdf becomes report.md, unless two files would then share a name."]]),
      check(x, "short_paths", "Shorten very long names", "Many Windows programs cannot open paths of 260 characters or more. The index and each document still show the full original name.")),
    group("For the whole library",
      check(x, "index", "Make an index of all the documents", "_index.md for people and AI tools, and _index.json for programs."),
      check(x, "search", "Make the text searchable in this app"),
      check(x, "combined", "Also make one combined library file", "The same format as the original Make Markdown Library tool, so its viewer can open it.", () => size.sync()), size),
  ];
}
