// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Runs tools/web/demo.html's script with a stand-in editor and page and prints, in order, the files
// handed to the editor and the moment the canvas is shown. Run by tools/test_web_entry.py.
import { readFileSync } from "node:fs";

const html = readFileSync(process.argv[2], "utf8");
const script = html.split('<script type="module">')[1].split("</script>")[0]
  .replace(/import\(`\.\/\$\{at\("ddc_web_editor\.js"\)\}`\)/, "globalThis.__glue")
  .replace(/import\(`\.\/\$\{at\("device\.js"\)\}`\)/, "globalThis.__device()");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = [];
let view = null;
const made = {};
const element = (id) => (made[id] ??= {
  id, style: {}, lastChild: {}, textContent: "", children: [], setAttribute() {}, focus() {}, remove() {},
  classList: { add: (c) => { if (id === "ddc" && c === "on") log.push("shown"); } },
  set innerHTML(v) { this.children = Array.from({ length: 5 }, () => element(`li${Math.random()}`)); },
});
// a language's texts first; the script face is asked by the frame drawn with them
class WebEditor {
  on_assets(cb) { this.ask = (p) => setTimeout(() => cb(JSON.stringify([p])), 5); }
  async start() {}
  set_locale() { this.ask("i18n/ar.json"); }
  add_asset(p) { log.push(p); if (p === "i18n/ar.json") this.ask("fonts/NotoSansArabic.ttf"); }
  set_ai_host() {} load_model() {} set_project_name() {} set_view_only(v) { view = v; } on_select() {}
  revision() { return 0; }
  levels() { return '{"levels":[],"current":0}'; }
  first_frame_ms() { return 1; }
}
// further arguments: "no-rule" = the bundle lacks device.js, "touch" = a touch screen without a mouse
globalThis.__device = () => import(new URL(process.argv.includes("no-rule") ? "./missing.js" : "./device.js", import.meta.url));
if (process.argv.includes("touch")) Object.defineProperty(globalThis.navigator, "maxTouchPoints", { value: 5, configurable: true });
globalThis.__glue = { default: async () => {}, WebEditor };
globalThis.document = { getElementById: element, documentElement: {} };
globalThis.window = {};
globalThis.location = { search: "?lang=ar", reload() {} };
globalThis.localStorage = { getItem: () => null, setItem() {} };
globalThis.addEventListener = () => {};
globalThis.matchMedia = () => ({ matches: false });
globalThis.requestAnimationFrame = (f) => setTimeout(f, 5);
const body = new Uint8Array([123, 125]);
const sha = [...new Uint8Array(await crypto.subtle.digest("SHA-256", body))].map((x) => x.toString(16).padStart(2, "0")).join("");
const manifest = { files: ["i18n/ar.json", "fonts/NotoSansArabic.ttf"].map((path) => ({ path, sha256: sha, load: "on_demand" })) };
const fetched = [];
globalThis.fetch = async (url) => {
  const name = String(url).split("?")[0].replace(/^editor\//, "");
  fetched.push(name);
  if (name === "manifest.json") return { ok: true, json: async () => manifest };
  if (name.startsWith("fonts/")) await sleep(150); // the slow file
  const chunks = [body];
  return {
    ok: true,
    headers: { get: () => null },
    arrayBuffer: async () => body.slice().buffer,
    body: { getReader: () => ({ read: async () => (chunks.length ? { done: false, value: chunks.pop() } : { done: true }) }) },
  };
};
await import(`data:text/javascript,${encodeURIComponent(script)}`);
for (let t = 0; t < 200 && !(log.includes("shown") && log.includes("fonts/NotoSansArabic.ttf")); t++) await sleep(10);
console.log(JSON.stringify({ log, fetched, view }));
process.exit(0);
