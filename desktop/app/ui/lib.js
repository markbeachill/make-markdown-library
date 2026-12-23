// Shared helpers: talking to the engine, building elements, wording.

const tauri = window.__TAURI__;

export async function api(cmd, args = {}) {
  if (tauri) return tauri.core.invoke("api", { cmd, args });
  const r = await fetch("/api/" + cmd, { method: "POST", body: JSON.stringify(args) });
  const value = await r.json();
  if (!r.ok) throw value;
  return value;
}

/** Things only the desktop app can do. In a browser they do nothing. */
export const native = {
  here: !!tauri,
  pickFolders: () => (tauri ? tauri.core.invoke("pick_folders") : Promise.resolve([])),
  pickFile: () => (tauri ? tauri.core.invoke("pick_file") : Promise.resolve(null)),
  open: args => (tauri ? tauri.core.invoke("open_place", { args }) : api("place", args)),
  openLink: url => (tauri ? tauri.core.invoke("open_link", { url }) : undefined),
  startWithWindows: on => (tauri ? tauri.core.invoke("start_with_windows", { on }) : Promise.resolve(false)),
};

/** Build an element. Text is always set as text, never as HTML. */
export function h(tag, attrs, ...children) {
  const [name, ...classes] = tag.split(".");
  const el = document.createElement(name || "div");
  if (classes.length) el.className = classes.join(" ");
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (["value", "checked", "disabled", "open", "selected"].includes(k)) el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  el.append(...children.flat(9).filter(c => c !== undefined && c !== null && c !== false));
  if (attrs?.value !== undefined && name === "select") el.value = attrs.value;
  return el;
}

let toastTimer;
export function toast(text) {
  const t = document.getElementById("toast");
  t.textContent = text;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 3500);
}

export const message = e => (typeof e === "string" ? e : e?.message || String(e));

/** Run something from a button. Problems appear as a message, not silently. */
export const act = fn => async event => {
  const button = event?.currentTarget;
  if (button) button.disabled = true;
  try {
    await fn(event);
  } catch (e) {
    toast(message(e));
  } finally {
    if (button) button.disabled = false;
  }
};

/** A button that asks once more before doing something that cannot be undone. */
export function confirmButton(label, question, fn) {
  let armed = false;
  const b = h("button.danger", { type: "button", onclick: e => {
    if (armed) return act(fn)(e);
    armed = true;
    b.textContent = question;
    setTimeout(() => { armed = false; b.textContent = label; }, 5000);
  } }, label);
  return b;
}

export const count = (n, one, many = one + "s") => `${Number(n || 0).toLocaleString("en-GB")} ${n === 1 ? one : many}`;

export function when(iso) {
  if (!iso) return "";
  const d = new Date(iso);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(d).setHours(0, 0, 0, 0)) / 864e5);
  const time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (days === 0) return `today at ${time}`;
  if (days === 1) return `yesterday at ${time}`;
  return `${d.toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" })} at ${time}`;
}

export function scheduleText(s) {
  const parts = [];
  if (s.mode === "daily") parts.push(`Runs every day at ${s.time}`);
  if (s.mode === "weekly") parts.push(`Runs every ${s.days.join(", ")} at ${s.time}`);
  if (s.mode === "every") parts.push(`Runs every ${s.every_minutes} minutes`);
  if (s.watch) parts.push(parts.length ? "and when files change" : "Runs when files change");
  return parts.join(" ") || "Runs when you ask";
}

const STATES = { done: "Finished", cancelled: "Stopped", failed: "Could not run", interrupted: "Interrupted", running: "Running" };
export function runText(r) {
  if (!r) return "Not run yet";
  const bits = [count(r.converted, "file") + " converted"];
  if (r.failed) bits.push(count(r.failed, "problem"));
  if (r.deleted) bits.push(count(r.deleted, "source") + " deleted");
  return `${STATES[r.state] || r.state} ${when(r.finished || r.started)}: ${bits.join(", ")}`;
}

/** The progress of a run, updated in place so nothing jumps. */
export function progressView() {
  const bar = h("progress", { max: 1, "aria-label": "Progress" }), text = h("p"), files = h("p.small.soft.wrap");
  const el = h(".stack.tight", null, text, bar, files);
  el.update = r => {
    const converting = r.phase === "Converting" && r.total > 0;
    if (converting) { bar.max = r.total; bar.value = r.done; } else bar.removeAttribute("value");
    text.textContent = converting
      ? `Converting ${r.done.toLocaleString("en-GB")} of ${count(r.total, "file")}${r.failed ? `, ${count(r.failed, "problem")}` : ""}`
      : r.phase || "Starting";
    const now = r.current.split("\n").filter(Boolean);
    files.textContent = now.length ? now[0] + (now.length > 1 ? ` and ${now.length - 1} more` : "") : "\u00a0";
  };
  return el;
}

export const appInfo = api("app");
export const toolName = (tools, id) => tools.find(t => t.id === id)?.name || id;
