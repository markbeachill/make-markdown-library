import { act, api, confirmButton, count, h, native, progressView, runText, scheduleText, toolName, when } from "./lib.js";
import { readerView } from "./reader.js";

export function tabs(id, now) {
  const all = [["overview", "Overview"], ["documents", "Documents"], ["problems", "Problems"], ["settings", "Settings"]];
  return h("nav.tabs", { "aria-label": "Job" }, all.map(([t, label]) =>
    h("a", { href: `#/job/${id}/${t}`, "aria-current": t === now ? "page" : null }, label)));
}

export async function jobPage(id, tab) {
  const [job, info] = await Promise.all([api("job", { id }), api("tools")]);
  const run = h("button.main", { type: "button", onclick: act(async () => { await api("run", { id }); await page.poll(); }) }, "Run now");
  const stop = h("button", { type: "button", onclick: act(() => api("stop", { id })) }, "Stop");
  const progress = progressView();
  const page = h(".page" + (tab === "documents" ? ".wide" : ""), null,
    h(".head", null, h("h1", null, job.name),
      h(".row", null, run, stop, h("button", { type: "button", onclick: act(() => native.open({ id, what: "output" })) }, "Open folder"))),
    progress, tabs(id, tab));
  const view = tab === "documents" ? await readerView(job, info.tools) : tab === "problems" ? await problems(job, info.tools) : overview(job);
  page.append(view);
  let was = null;
  page.poll = async () => {
    const s = await api("status", { id });
    run.hidden = s.running; stop.hidden = !s.running; progress.hidden = !s.running;
    if (s.running) progress.update(s.runs[0]);
    if (view.update) await view.update(s, was !== s.running);
    was = s.running;
    return s.running ? 700 : 3000;
  };
  await page.poll();
  return page;
}

function overview(job) {
  const last = h("p"), note = h("p.note.warn"), table = h("tbody"), totals = h("p.soft");
  const deleteButton = confirmButton("Delete this job", "Click again to delete it", async () => {
    await api("delete_job", { id: job.id });
    location.hash = "#/";
  });
  const el = h(".stack", null, last, totals, note,
    h("p.soft.wrap", null, `From ${job.sources.map(s => s.path).join(", ")} to ${job.output}. ${scheduleText(job.schedule)}.`),
    h("h2", null, "Earlier runs"),
    h("table", null, h("thead", null, h("tr", null, ["Started", "Started by", "Result"].map(t => h("th", null, t)),
      ["Converted", "Unchanged", "Problems", "Deleted"].map(t => h("th.n", null, t)))), table),
    h("details", null, h("summary", null, "More"), h(".row.gap", null,
      h("button", { type: "button", onclick: act(async () => { await api("run", { id: job.id, everything: true }); }) }, "Convert everything again"),
      deleteButton,
      h("p.small.soft", null, "Deleting a job removes its settings and records. Your documents and the markdown stay where they are."))));
  el.update = async (s, changed) => {
    const r = s.runs[0];
    last.textContent = s.running ? "" : runText(r);
    last.hidden = s.running;
    const c = s.counts;
    totals.textContent = [count(c.ok || 0, "document") + " up to date",
      c.deleted && count(c.deleted, "document") + " kept from deleted sources",
      c.outside && count(c.outside, "document") + " from files no longer in this job"].filter(Boolean).join(", ");
    note.hidden = s.running || !r?.message;
    note.textContent = r?.message || "";
    if (!changed) return;
    const by = { you: "You", schedule: "Schedule", watch: "File change" };
    const state = { done: "Finished", cancelled: "Stopped", failed: "Could not run", interrupted: "Interrupted", running: "Running" };
    table.replaceChildren(...(await api("runs", { id: job.id })).map(r => h("tr", { title: r.message },
      h("td", null, when(r.started)), h("td", null, by[r.trigger] || r.trigger), h("td", null, state[r.state] || r.state),
      [r.converted, r.unchanged, r.failed, r.deleted].map(n => h("td.n", null, n.toLocaleString("en-GB"))))));
  };
  return el;
}

async function problems(job, tools) {
  const el = h(".stack");
  const row = f => h(".item", null,
    h(".head", null, h("h3.wrap", null, f.rel), h(".row", null,
      f.out_hash && h("a.button", { href: `#/job/${job.id}/documents` , onclick: () => sessionStorage.setItem("open", f.out) }, "Read"),
      h("button", { type: "button", onclick: act(() => native.open({ id: job.id, what: "source", rel: f.rel })) }, "Open original"))),
    (f.error ? [f.error] : f.warnings).map(t => h("p.wrap", null, t)),
    f.attempts.length > 0 && h("details.small.soft", null, h("summary", null, "What was tried"),
      f.attempts.map(a => h("p", null, `${toolName(tools, a.tool)}: ${a.result} (${(a.ms / 1000).toFixed(1)} seconds)`))));
  const show = async () => {
    const p = await api("problems", { id: job.id });
    if (!p.failed.length && !p.check.length && !p.zips.length) {
      el.replaceChildren(h(".empty", null, h("h2", null, "No problems"), h("p.soft", null, "Every file in this job was converted.")));
      return;
    }
    const part = (title, about, list, more) => (list.length ? [h(".head", null, h(".stack.tight", null, h("h2", null, title), h("p.soft", null, about)), more),
      h(".list", null, list.slice(0, 500)), list.length > 500 && h("p.soft", null, `And ${list.length - 500} more.`)] : []);
    el.replaceChildren(...[
      part("Not converted", "Files in use are tried again on every run. Others are tried again when they change, or when you ask.", p.failed.map(row),
        h("button", { type: "button", onclick: act(() => api("run", { id: job.id, retry_failed: true })) }, "Try these again")),
      part("Worth checking", "These were converted, but the result looks thin or unclear. Other tools may do better: try them under Compare tools.", p.check.map(row)),
      part("ZIP files", "Parts of these could not be opened.", p.zips.map(([rel, why]) => h(".item", null, h("h3.wrap", null, rel), why.map(w => h("p.wrap", null, w))))),
    ].flat().filter(Boolean));
  };
  await show();
  el.update = async (s, changed) => { if (changed) await show(); };
  return el;
}
