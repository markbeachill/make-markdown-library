import { appInfo, h, message } from "./lib.js";
import { homePage } from "./home.js";
import { jobPage } from "./job.js";
import { editorPage } from "./editor.js";
import { comparePage, settingsPage } from "./settings.js";

const main = document.getElementById("main");
let current = 0;
let leaving = null;
let shown = location.hash;

/** Pages return an element, and may set `poll` (refresh) and `leave` (may refuse). */
async function route() {
  if (leaving && !leaving()) {
    // Unsaved changes: go back to where we were, and let the page say why.
    if (location.hash !== shown) history.replaceState(null, "", shown || "#/");
    return;
  }
  leaving = null;
  shown = location.hash;
  const mine = ++current;
  const [page, id, tab] = location.hash.replace(/^#\//, "").split("/").map(decodeURIComponent);
  for (const a of document.querySelectorAll("#nav a")) {
    const target = a.getAttribute("href").slice(2);
    if (target ? target === page : !["compare", "settings"].includes(page)) a.setAttribute("aria-current", "page");
    else a.removeAttribute("aria-current");
  }
  let view;
  try {
    if (page === "new") view = await editorPage(null);
    else if (page === "job") view = tab === "settings" ? await editorPage(id) : await jobPage(id, tab || "overview");
    else if (page === "compare") view = await comparePage();
    else if (page === "settings") view = await settingsPage();
    else view = await homePage();
  } catch (e) {
    view = h(".page", null, h(".note.bad", null, message(e)), h("p", null, h("a", { href: "#/" }, "Back to your jobs")));
  }
  if (mine !== current) return;
  main.replaceChildren(view);
  main.scrollTop = 0;
  leaving = view.leave || null;
  if (view.poll) {
    (async () => {
      while (mine === current) {
        let wait = 4000;
        if (!document.hidden) {
          try { wait = (await view.poll()) || wait; } catch { /* shown again on the next try */ }
        }
        await new Promise(r => setTimeout(r, wait));
      }
    })();
  }
}

addEventListener("hashchange", route);
appInfo.then(a => { document.getElementById("version").textContent = "Version " + a.version; });
route();
