import { act, api, count, h, native, progressView, runText, scheduleText } from "./lib.js";

export async function homePage() {
  const list = h("div");
  const page = h(".page", null,
    h(".head", null, h("h1", null, "Jobs"), h("a.button.main", { href: "#/new" }, "New job")),
    list);
  const items = new Map();
  let shape = "";

  page.poll = async () => {
    const jobs = await api("jobs");
    const next = jobs.map(j => j.job?.id || j.error).join("|");
    if (next !== shape || !jobs.length) {
      shape = next;
      items.clear();
      list.className = jobs.length ? "list" : "";
      list.replaceChildren(...(jobs.length ? jobs.map(j => (j.error ? h(".item", null, h("p.bad", null, j.error)) : item(j, items, page))) : [empty()]));
    }
    for (const j of jobs) items.get(j.job?.id)?.(j);
    return jobs.some(j => j.running) ? 700 : 3000;
  };
  await page.poll();
  return page;
}

function empty() {
  return h(".empty", null,
    h("h2", null, "Turn folders of documents into text an AI can read"),
    h("p.soft", null, "A job takes one or more folders and keeps a matching set of markdown files up to date. Your original files are only read, never changed."),
    h("a.button.main", { href: "#/new" }, "Create your first job"));
}

function item({ job }, items, page) {
  const progress = progressView(), last = h("p.soft"), problems = h("a", { href: `#/job/${job.id}/problems` });
  const warning = h("p.warn.small");
  const run = h("button", { type: "button", onclick: act(async () => { await api("run", { id: job.id }); await page.poll(); }) }, "Run now");
  const stop = h("button", { type: "button", onclick: act(() => api("stop", { id: job.id })) }, "Stop");
  items.set(job.id, s => {
    const r = s.runs[0];
    const bad = (s.counts.failed || 0) + (s.counts.busy || 0);
    run.hidden = s.running; stop.hidden = !s.running; progress.hidden = !s.running;
    last.hidden = s.running;
    last.textContent = `${runText(r)}. ${count((s.counts.ok || 0) + (s.counts.deleted || 0), "document")} in the library.`;
    problems.hidden = !bad;
    problems.textContent = count(bad, "file needs", "files need") + " attention";
    warning.hidden = !(s.watch_problem || (r && r.state !== "done" && r.message));
    warning.textContent = s.watch_problem || r?.message || "";
    if (r) progress.update(r);
  });
  return h(".item", null,
    h(".head", null,
      h(".stack.tight", null,
        h("h2", null, h("a", { href: `#/job/${job.id}` }, job.name)),
        h("p.small.soft.wrap", null, `${job.sources.map(s => s.path).join(", ")} to ${job.output}`)),
      h(".row", null, run, stop,
        h("button", { type: "button", onclick: act(() => native.open({ id: job.id, what: "output" })) }, "Open folder"))),
    progress, last, problems, warning,
    h("p.small.soft", null, scheduleText(job.schedule)));
}
