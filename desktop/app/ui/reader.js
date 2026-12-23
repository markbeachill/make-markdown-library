import DOMPurify from "./vendor/purify.js";
import { act, api, count, h, native, toolName } from "./lib.js";

const md = window.markdownit({ html: true, linkify: false });
const TOO_LONG = 1_000_000;

export async function readerView(job, tools) {
  const tree = h(".tree"), doc = h(".pane.document", { tabindex: 0 }), found = h("p.small.soft", { role: "status" });
  let docs = [], open = "", timer;
  const box = h("input", { type: "search", placeholder: job.extras.search ? "Search names and text" : "Search names", "aria-label": "Search", oninput: () => {
    clearTimeout(timer);
    timer = setTimeout(show, 250);
  } });
  const el = h(".reader", null, h(".pane.files", null, h(".tools", null, box, found), tree), doc);

  const link = (d, extract) => h("button.doc", { type: "button", "aria-current": d.out === open ? "true" : null, onclick: () => read(d.out) },
    d.out.split("/").pop(), d.status === "deleted" && h("span.small.soft", null, " (source deleted)"), extract);

  function branch(list, depth) {
    const folders = new Map(), files = [];
    for (const d of list) {
      const parts = d.out.split("/");
      if (parts.length - 1 === depth) files.push(d);
      else (folders.get(parts[depth]) || folders.set(parts[depth], []).get(parts[depth])).push(d);
    }
    const by = (a, b) => a.localeCompare(b, "en", { numeric: true });
    return [
      ...[...folders].sort((a, b) => by(a[0], b[0])).map(([name, inside]) => {
        const fill = () => { if (det.open && det.children.length === 1) det.append(...branch(inside, depth + 1)); };
        const det = h("details", { ontoggle: fill }, h("summary", null, `${name} `, h("span.small.soft", null, inside.length)));
        if (folders.size === 1 && !files.length || open.startsWith(inside[0].out.split("/").slice(0, depth + 1).join("/") + "/")) { det.open = true; fill(); }
        return det;
      }),
      ...files.sort((a, b) => by(a.out, b.out)).map(d => link(d)),
    ];
  }

  async function show() {
    const words = box.value.trim();
    if (!words) {
      found.textContent = count(docs.length, "document");
      tree.replaceChildren(...(docs.length ? branch(docs, 0) : [h("p.soft", null, "Documents appear here after the first run.")]));
      return;
    }
    const named = docs.filter(d => words.toLowerCase().split(/\s+/).every(w => d.out.toLowerCase().includes(w))).slice(0, 100);
    const names = new Set(named.map(d => d.out));
    const texts = job.extras.search ? (await api("search", { id: job.id, words })).filter(d => !names.has(d.out)) : [];
    if (box.value.trim() !== words) return;
    found.textContent = named.length + texts.length ? count(named.length + texts.length, "document") + " found" : "Nothing found";
    tree.replaceChildren(...named.map(d => link(d)), ...texts.map(d => link(d, h(".small.soft", null, marked(d.extract)))));
  }

  async function read(out) {
    open = out;
    for (const b of tree.querySelectorAll("[aria-current]")) b.removeAttribute("aria-current");
    try {
      const r = await api("read", { id: job.id, out });
      if (open !== out) return;
      doc.replaceChildren(...page(r, out));
    } catch (e) {
      doc.replaceChildren(h("p.bad", null, String(e.message || e)));
    }
    doc.scrollTop = 0;
    if (!box.value.trim()) show();
  }

  function page(r, out) {
    const f = r.file, body = h(".text");
    let raw = false;
    const draw = () => {
      if (raw) return body.replaceChildren(h("pre.raw.code", null, r.details + "\n" + r.text));
      const text = r.text.length > TOO_LONG ? r.text.slice(0, TOO_LONG) : r.text;
      body.replaceChildren(render(text, out));
      if (text !== r.text) body.append(h("p.note", null, "This document is very long, so only the first part is shown here. Open the markdown file to see all of it."));
    };
    draw();
    const toggle = h("button", { type: "button", onclick: () => { raw = !raw; toggle.textContent = raw ? "Show formatted" : "Show markdown"; draw(); } }, "Show markdown");
    return [
      h(".stack.tight", null, h("h2.wrap", null, f?.title || out.split("/").pop()),
        f && h("p.small.soft.wrap", null, `${f.shown_as}. ${count(f.words, "word")}, converted by ${toolName(tools, f.tool)}.`)),
      f?.warnings.length > 0 && h(".note.warn.small.gap", null, f.warnings.map(w => h("p", null, w))),
      h(".row.gap", null, toggle,
        h("button", { type: "button", onclick: act(() => native.open({ id: job.id, what: "document", out })) }, "Open markdown file"),
        f && f.status !== "deleted" && h("button", { type: "button", onclick: act(() => native.open({ id: job.id, what: "source", rel: f.rel })) }, "Open original")),
      body].filter(Boolean);
  }

  function render(text, out) {
    // Converted text comes from other people's files, so it is cleaned before it is shown.
    const part = DOMPurify.sanitize(md.render(text), {
      RETURN_DOM_FRAGMENT: true, FORBID_TAGS: ["style", "form", "input", "button", "textarea", "select", "svg", "math", "video", "audio", "iframe"],
      FORBID_ATTR: ["style", "class", "id", "srcset", "background"],
    });
    const folder = out.split("/").slice(0, -1).join("/");
    const inside = href => {
      const parts = folder ? folder.split("/") : [];
      let path;
      try { path = decodeURIComponent(href); } catch { path = href; }
      for (const p of path.split("/")) { if (p === "..") parts.pop(); else if (p !== ".") parts.push(p); }
      return parts.join("/");
    };
    for (const img of part.querySelectorAll("img")) {
      const src = img.getAttribute("src") || "";
      img.removeAttribute("src");
      if (/^[a-z][a-z0-9+.-]*:|^\//i.test(src)) img.replaceWith(h("span.soft", null, `[Picture: ${img.alt || "not saved"}]`));
      else api("picture", { id: job.id, path: inside(src) }).then(d => { img.src = d; }, () => img.replaceWith(h("span.soft", null, `[${img.alt || "Picture"} could not be shown]`)));
    }
    for (const a of part.querySelectorAll("a")) {
      const href = a.getAttribute("href") || "";
      a.addEventListener("click", e => {
        e.preventDefault();
        if (/^https?:/i.test(href)) native.openLink(href);
        else { const target = inside(href.split("#")[0]); if (docs.some(d => d.out === target)) read(target); }
      });
    }
    return part;
  }

  const load = async () => { docs = await api("documents", { id: job.id }); await show(); };
  await load();
  doc.append(h("p.soft", null, "Choose a document to read it here."));
  const wanted = sessionStorage.getItem("open");
  sessionStorage.removeItem("open");
  if (wanted) read(wanted);
  el.update = async (s, changed) => { if (changed && !s.running) await load(); };
  return el;
}

/** Show search extracts, with the matched words marked. */
function marked(text) {
  return text.split("\u0001").flatMap((part, i) => {
    if (!i) return [part];
    const [hit, rest] = part.split("\u0002");
    return [h("mark", null, hit), rest || ""];
  });
}
