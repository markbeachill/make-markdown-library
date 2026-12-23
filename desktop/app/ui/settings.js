import { act, api, h, message, native, toast, toolName } from "./lib.js";

export async function settingsPage() {
  const [info, s] = await Promise.all([api("tools"), api("settings")]);
  let starts = native.here ? await native.startWithWindows(null) : false;
  const problem = h("div", { role: "status" }), list = h(".list"), own = h(".stack");

  const drawTools = tools => list.replaceChildren(...tools.map(t => h(".item", null,
    h(".head", null, h("h3", null, t.name), h("span.small" + (t.ready ? ".soft" : ".warn"), null, t.built_in ? "Built in" : t.ready ? "Ready" : "Not installed")),
    h("p.soft", null, t.about), !t.built_in && t.program && h("p.small.soft.wrap", null, t.program))));
  drawTools(info.tools);

  const path = (key, label, hint) => h(".field", null, h("span.label", null, label), h(".folder", null,
    h("input", { type: "text", value: s[key], "aria-label": label, placeholder: "Found automatically", oninput: e => { s[key] = e.target.value.trim(); } }),
    h("button", { type: "button", onclick: act(async () => { const p = await native.pickFile(); if (p) { s[key] = p; page.querySelector(`[aria-label="${label}"]`).value = p; } }) }, "Choose")),
    h("span.small.soft", null, hint));

  const drawOwn = () => own.replaceChildren(...s.custom_tools.map((t, i) => {
    const line = (key, label, hint) => h("label.field", null, h("span.label", null, label),
      h("input", { type: "text", value: t[key], oninput: e => { t[key] = e.target.value; } }), hint && h("span.small.soft", null, hint));
    return h(".rule", null, line("name", "Name"), line("id", "Short ID", "Small letters, numbers and dashes. It is used in job settings."), line("program", "Program", "Its full path, or its name if Windows can find it."),
      h("label.field", null, h("span.label", null, "Options"), h("textarea.code", { value: t.args.join("\n"), oninput: e => { t.args = e.target.value.split("\n").filter(a => a.trim()); } }),
        h("span.small.soft", null, "One on each line. {input} is the file to read. Use {output} if the tool writes a file, or {output_folder} if it writes into a folder. Otherwise, the text it prints is used.")),
      h(".row", null, h("button.link", { type: "button", onclick: () => { s.custom_tools.splice(i, 1); drawOwn(); } }, "Remove tool")));
  }));
  drawOwn();

  const page = h(".page", null,
    h("h1", null, "Tools and settings"),
    h("section.stack", null, h("h2", null, "Converters"), list),
    h("section.group", null, h("h2", null, "Where optional tools are"),
      path("libreoffice", "LibreOffice", "The soffice.com or soffice.exe file. Free from libreoffice.org."),
      path("markitdown", "MarkItDown", "Install it with Python: pip install markitdown[all]"),
      path("docling", "Docling", "Install it with Python: pip install docling")),
    h("section.group", null, h("h2", null, "Your own tools"),
      h("p.soft", null, "Any program that turns a file into text can be added here, then chosen in a job's rules."), own,
      h(".row", null, h("button", { type: "button", onclick: () => { s.custom_tools.push({ id: "", name: "", program: "", args: ["{input}"] }); drawOwn(); } }, "Add a tool"))),
    h("section.group", null, h("h2", null, "Speed and start-up"),
      h("label.field", null, h("span.label", null, "Files to convert at the same time"),
        h("input", { type: "number", min: 0, max: 64, value: s.parallel, onchange: e => { s.parallel = Math.min(64, Math.max(0, Math.round(Number(e.target.value) || 0))); e.target.value = s.parallel; } }),
        h("span.small.soft", null, "0 chooses for you. A lower number leaves more of the PC free for other work.")),
      native.here && h("label.pick", null, h("input", { type: "checkbox", checked: starts, onchange: act(async e => { starts = await native.startWithWindows(!starts); e.target && (e.target.checked = starts); }) }),
        h("span", null, "Start with Windows", h("span.small.soft", null, "Opens in the notification area, so jobs can run when files change.")))),
    h(".savebar", null, problem, h(".row", null, h("button.main", { type: "button", onclick: act(async () => {
      try {
        await api("save_settings", { settings: s });
        problem.replaceChildren();
        drawTools((await api("tools")).tools);
        toast("Saved");
      } catch (e) { problem.replaceChildren(h(".note.bad", null, message(e))); }
    }) }, "Save"))));
  return page;
}

export async function comparePage() {
  const { tools } = await api("tools");
  const chosen = new Set(["liteparse", "xberg"]);
  const file = h("input", { type: "text", "aria-label": "File", placeholder: "C:\\Users\\you\\Documents\\report.pdf" }), out = h("div", { role: "status" });
  return h(".page.wide", null,
    h(".stack.tight", null, h("h1", null, "Compare tools"), h("p.soft", null, "Try up to four tools on one file and read the results side by side. Nothing is saved.")),
    h(".folder", null, file, h("button", { type: "button", onclick: act(async () => { const p = await native.pickFile(); if (p) file.value = p; }) }, "Choose"),
      h("button.main", { type: "button", onclick: act(async () => {
        out.replaceChildren(h("p.soft", null, "Converting"));
        try {
          const list = await api("compare", { path: file.value.trim().replace(/^"|"$/g, ""), tools: [...chosen] });
          out.replaceChildren(h(".columns", null, list.map(r => h(".stack.tight", null, h("h2", null, toolName(tools, r.tool)),
            h("p.small.soft", null, r.error ? "" : `${r.words.toLocaleString("en-GB")} words in ${(r.ms / 1000).toFixed(1)} seconds`),
            r.error && h("p.note.bad", null, r.error), r.problem && h("p.note.warn", null, "This would not count as a good result: " + r.problem),
            r.notes.map(n => h("p.small.warn", null, n)), r.text && h("pre.raw.code", { tabindex: 0 }, r.text)))));
        } catch (e) { out.replaceChildren(h(".note.bad", null, message(e))); }
      }) }, "Compare")),
    h(".row", null, tools.filter(t => t.ready).map(t => h("label.pick", null, h("input", { type: "checkbox", checked: chosen.has(t.id), onchange: e => {
      if (e.target.checked && chosen.size >= 4) { e.target.checked = false; toast("Choose up to four tools."); return; }
      e.target.checked ? chosen.add(t.id) : chosen.delete(t.id);
    } }), h("span", null, t.name)))),
    out);
}
