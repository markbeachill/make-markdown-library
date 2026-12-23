// Drives the window in a browser, against the real engine.
// Build first:  cargo build --release -p mdlib --features dev-server
// Then run:     node app/tests/window.mjs <path to mdlib> [folder for screenshots]
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, existsSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const { chromium } = createRequire(import.meta.url)("playwright");
const [program, shots] = process.argv.slice(2);
const dir = mkdtempSync(join(tmpdir(), "mdlib-window-"));
const src = join(dir, "Papers"), out = join(dir, "Markdown");
mkdirSync(join(src, "2019", "Minutes"), { recursive: true });
writeFileSync(join(src, "2019", "Minutes", "march.txt"), "The committee agreed the budget for the harbour repairs in March.");
writeFileSync(join(src, "2019", "notice.html"), "<h1>Public notice</h1><p>The bridge will close on Monday for repairs to the deck.</p><p><img src=x onerror=\"window.hacked=1\"></p>");
writeFileSync(join(src, "members.csv"), "Name,Joined\nAnn,2001\nBob,2004\n");
writeFileSync(join(src, "broken.docx"), "PK\u0003\u0004 not really");

const port = 8791;
const server = spawn(resolve(program), ["serve", join(dirname(fileURLToPath(import.meta.url)), "..", "ui"), String(port)],
  { env: { ...process.env, MDLIB_HOME: join(dir, "home") }, stdio: "inherit" });
const browser = await chromium.launch();
let page;
try {
  page = await browser.newPage({ viewport: { width: 1180, height: 820 } });
  page.setDefaultTimeout(15000);
  const problems = [];
  page.on("pageerror", e => problems.push(String(e)));
  page.on("console", m => { if (m.type() === "error" && !/400|favicon/.test(m.text() + m.location().url)) problems.push(m.text()); });
  const shot = async name => { if (shots) await page.screenshot({ path: join(shots, name + ".png") }); };
  for (let i = 0; ; i++) {
    try { await page.goto(`http://127.0.0.1:${port}/`); break; } catch (e) { if (i > 40) throw e; await new Promise(r => setTimeout(r, 250)); }
  }
  await page.getByText("Create your first job").waitFor();
  await shot("1-empty");

  // Make a job. Saving without a folder explains what is missing.
  await page.getByText("Create your first job").click();
  await page.getByLabel("Name", { exact: true }).fill("Committee papers");
  await page.getByRole("button", { name: "Create job" }).click();
  await page.locator(".savebar .note.bad").waitFor();
  await page.getByRole("button", { name: "Add a folder" }).click();
  await page.getByLabel("Folder", { exact: true }).fill(src);
  await page.getByLabel("Output folder").fill(out);
  await page.getByRole("button", { name: "Preview" }).click();
  await page.getByText("4 files to convert").waitFor();
  await shot("2-files");
  for (const tab of ["Converting", "Pictures", "Keeping and schedule", "Extras"]) {
    await page.getByRole("link", { name: tab, exact: true }).click();
    if (tab === "Converting") {
      await page.getByRole("button", { name: "Add a rule" }).click();
      await page.getByLabel("File type or pattern").fill("txt");
      await page.getByLabel("Add a tool").selectOption("text");
      await page.getByText("Which tools this uses").click();
    }
    if (tab === "Pictures") await page.getByText("Describe pictures using an AI").click();
    if (tab === "Keeping and schedule") await page.getByText("On chosen days").click();
    if (shots) await page.screenshot({ path: join(shots, "3-" + tab.split(" ")[0].toLowerCase() + ".png"), fullPage: false });
    if (tab === "Pictures") await page.getByText("Describe pictures using an AI").click();
    if (tab === "Keeping and schedule") await page.getByText("No schedule").click();
  }
  // Leaving with unsaved changes asks first.
  await page.getByRole("link", { name: "Compare tools" }).click();
  await page.getByText("You have changes that are not saved").waitFor();
  await page.getByRole("button", { name: "Create and run" }).click();

  await page.getByText("3 files converted, 1 problem").waitFor();
  await shot("4-overview");
  assert.ok(existsSync(join(out, "Papers", "2019", "Minutes", "march.txt.md")));
  assert.match(readFileSync(join(dir, "home", "jobs", "committee-papers.toml"), "utf8"), /pattern = "txt"/);

  // Read and search.
  await page.getByRole("link", { name: "Documents", exact: true }).click();
  await page.getByText("3 documents").waitFor();
  await page.getByRole("searchbox").fill("harbour");
  await page.locator(".tree mark").first().waitFor();
  await page.locator(".tree button.doc").first().click();
  await page.locator(".text").getByText("harbour repairs").waitFor();
  await shot("5-documents");
  await page.getByRole("searchbox").fill("notice");
  await page.getByRole("button", { name: /notice\.html\.md/ }).click();
  await page.getByRole("heading", { name: "Public notice" }).last().waitFor();
  assert.equal(await page.evaluate(() => window.hacked), undefined);

  await page.getByRole("link", { name: "Problems", exact: true }).click();
  await page.getByText("broken.docx").waitFor();
  await page.getByText("What was tried").click();
  await shot("6-problems");

  await page.getByRole("link", { name: "Compare tools" }).click();
  await page.getByLabel("File", { exact: true }).fill(join(src, "2019", "notice.html"));
  await page.getByLabel("LiteParse").uncheck();
  await page.getByLabel("Whole web page").check();
  await page.getByRole("button", { name: "Compare" }).click();
  await page.locator(".columns pre").nth(1).waitFor({ timeout: 30000 });
  await shot("7-compare");

  await page.getByRole("link", { name: "Tools and settings" }).click();
  await page.getByText("Fast all-rounder").waitFor();
  await page.getByRole("button", { name: "Add a tool" }).click();
  await page.getByRole("button", { name: "Save" }).click();
  await page.locator(".note.bad").waitFor();
  await shot("8-settings");

  await page.goto(`http://127.0.0.1:${port}/`);
  await page.getByText("1 file needs attention").waitFor();
  await shot("9-home");
  await page.setViewportSize({ width: 640, height: 760 });
  assert.ok(await page.evaluate(() => document.querySelector("main").scrollWidth <= document.querySelector("main").clientWidth), "no sideways scrolling");
  await page.emulateMedia({ colorScheme: "dark" });
  await shot("10-small-dark");

  await page.getByRole("link", { name: "Committee papers" }).click();
  await page.getByText("More", { exact: true }).click();
  await page.getByRole("button", { name: "Delete this job" }).click();
  await page.getByRole("button", { name: "Click again to delete it" }).click();
  await page.getByText("Create your first job").waitFor();
  assert.ok(existsSync(join(out, "Papers", "members.csv.md")), "deleting a job leaves its markdown");
  assert.deepEqual(problems, []);
  console.log("The window works.");
} catch (e) {
  if (shots) await page?.screenshot({ path: join(shots, "failed.png") });
  throw e;
} finally {
  await browser.close();
  server.kill();
}
