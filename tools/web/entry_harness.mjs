// Drives tools/web/entry.js with a stand-in wasm module and page, prints what it posted and called
// as JSON (binary fields as "<n bytes>"). Run by tools/test_web_entry.py: node entry_harness.mjs <entry.js>
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Worker as NodeWorker } from "node:worker_threads";

const FAKE = `
export default async function init(o) { globalThis.__ddc.calls.push(["init", String(o.module_or_path).split("/").pop()]); }
export class WebEditor {
  constructor() { this.rev = 1; this.view = false; globalThis.__ddc.ed = this; }
  #c(name, ...a) { globalThis.__ddc.calls.push([name, ...a]); }
  async start(id, ex, gpu) { this.#c("start", ex, gpu); }
  set_view_only(on) { this.view = on; this.#c("set_view_only", on); }
  view_only() { return this.view; }
  revision() { return this.rev; }
  load_model(b) { this.#c("load_model", b.length); }
  load_package(b) { this.#c("load_package", b.length); if (this.badDraft) throw new Error("bad draft"); }
  set_parent_model(id, b) { this.#c("set_parent_model", id, b.length); }
  set_parent_rows(id, b) { this.#c("set_parent_rows", id, b.length); }
  clear_parent() { this.#c("clear_parent"); }
  brief_tool_call(j) { this.#c("brief_tool_call", JSON.parse(j).name); return JSON.stringify({ name: "generate_project", args: { spec: { typology: "apartment_section" }, why: "w" } }); }
  save_package(pid, name, draft, depth) { this.#c("save_package", pid, draft ?? null); if (this.noPackage) throw new Error("qa: 1 check finding"); return new Uint8Array(this.pkgSize ?? 100).fill(7); }
  set_locale(l) { this.#c("set_locale", l); }
  set_project_name(n) { this.#c("set_project_name", n); }
  set_theme(t) { this.#c("set_theme", t); }
  select_keys(j) { this.#c("select_keys", j); return 1; }
  on_change(cb) { this.change = cb; }
  on_select(cb) { this.select = cb; }
  set_ai_host(cb) { this.ai = cb; }
  on_assets(cb) { this.assets = cb; }
  add_asset(p, b) { this.#c("add_asset", p, b.length); }
  destroy() { this.#c("destroy"); }
  free() { this.#c("free"); }
}`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const listeners = new Set();

function page(width) {
  globalThis.window = {
    innerWidth: width,
    addEventListener: (_, f) => listeners.add(f),
    removeEventListener: (_, f) => listeners.delete(f),
  };
  globalThis.matchMedia = () => ({ matches: true }); // a fine pointer
  globalThis.document = { createElement: node };
}

// a page element that keeps what the entry gave it: attributes, children, text, click handlers
function node(tag) {
  return {
    tag, style: {}, attrs: {}, children: [], on: {}, textContent: "",
    setAttribute(k, v) { this.attrs[k] = String(v); },
    removeAttribute(k) { delete this.attrs[k]; },
    append(...c) { this.children.push(...c); },
    appendChild(c) { this.children.push(c); return c; },
    addEventListener(t, f) { (this.on[t] ??= []).push(f); },
    click() { for (const f of this.on.click || []) f({}); },
    focus() {},
    remove() { this.removed = true; },
  };
}

function element() {
  return node("div");
}

// a Web Worker on node's worker threads, fed the blob text the entry builds
const blobs = new Map();
globalThis.Blob = class { constructor(parts) { this.src = parts.join(""); } };
URL.createObjectURL = (b) => { const u = `blob:fake/${blobs.size}`; blobs.set(u, b); return u; };
URL.revokeObjectURL = () => {};
class FakeWorker {
  constructor(url) {
    const wrap = `const { parentPort } = require("node:worker_threads");
globalThis.self = { postMessage: (m, t) => parentPort.postMessage(m, t), set onmessage(f) { parentPort.on("message", (d) => f({ data: d })); } };\n${blobs.get(url).src}`;
    this.w = new NodeWorker(wrap, { eval: true });
    this.w.on("message", (d) => this.onmessage?.({ data: d }));
    this.w.on("error", (e) => this.onerror?.(e));
    globalThis.__ddc.workers = (globalThis.__ddc.workers || 0) + 1;
  }
  postMessage(m, t) { this.w.postMessage(m, t); }
  terminate() { this.w.terminate(); }
}

function plain(m) {
  const out = {};
  for (const [k, v] of Object.entries(m)) out[k] = v instanceof Uint8Array || v instanceof ArrayBuffer ? `<${v.byteLength} bytes>` : v;
  return out;
}

async function run(mount, name, width, script, times = {}) {
  page(width);
  for (const k of ["__DDC_REPLY_MS", "__DDC_RETRY_MS", "__DDC_LONGEST_MS", "__DDC_BUSY_MS", "__DDC_WORKER_MIN", "__DDC_WORKER_SLICE"]) globalThis[k] = times[k];
  globalThis.Worker = times.noWorker ? undefined : FakeWorker;
  globalThis.__ddc = { calls: [] };
  const posted = [];
  const el = element();
  const host = { post: (m) => posted.push(m) };
  const h = await mount(el, host);
  const ed = globalThis.__ddc.ed;
  let extra;
  try {
    extra = await script({ h, ed, posted, el, last: (t) => posted.filter((m) => m.type === t).at(-1) });
  } catch (e) {
    extra = { crashed: String(e) }; // a missing feature fails its own test, not the whole run
    try { h.unmount(); } catch { /* already gone */ }
  }
  return { name, posted: posted.map(plain), raw: posted, calls: globalThis.__ddc.calls, el: el.children.map((c) => ({ tag: c.tag, removed: !!c.removed, role: c.attrs.role || null })), listeners: listeners.size, ...extra };
}

const TIP = "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f";
const DRAFT = "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13";
const open = (mode, draft, rows = false) => ({
  bridge: 1, type: "open", project: { id: "746402cb-14a8-430c-b3b9-9c6908fa75d7", name: "Wohnhaus" },
  brief: null, brief_version: null,
  revision: { revision_id: TIP, number: 2, status: "published", files: [
    { path: "model.ddc", role: "source", url: "/api/x/model.ddc", bytes: 10 },
    { path: "geometry.glb", role: "geometry", url: "/api/x/geometry.glb", bytes: 20 },
    ...(rows ? [{ path: "elements.parquet", role: "elements", url: "/api/x/elements.parquet", bytes: 40 }] : [])] },
  draft: draft ? { revision_id: DRAFT, parent_revision_id: TIP, updated_at: "2026-11-15T10:42:00Z", element_count: 3 } : null,
  mode, locale: "de", theme: "light", permissions: { can_edit: mode === "edit", can_accept: false }, ai: { available: true },
});

async function answerFiles(h, posted, from) {
  const done = new Set();
  for (let i = 0; i < 8; i++) {
    await sleep(5);
    for (const m of posted.slice(from).filter((m) => m.type === "read_file" && !done.has(m))) {
      done.add(m);
      h.post({ bridge: 1, type: "file", request_id: m.request_id, ok: true, bytes: new Uint8Array({ "model.ddc": 10, "elements.parquet": 40 }[m.path] ?? 30) });
    }
  }
}

const entry = process.argv[2];
const dir = mkdtempSync(join(tmpdir(), "ddc-entry-"));
copyFileSync(entry, join(dir, "ddc-editor.js"));
writeFileSync(join(dir, "ddc_web_editor.js"), FAKE);
// the bundle folder: a manifest with two on-demand files, one of them altered after hashing
const hex = async (b) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", b))].map((x) => x.toString(16).padStart(2, "0")).join("");
mkdirSync(join(dir, "i18n"));
mkdirSync(join(dir, "fonts"));
const de = new TextEncoder().encode('{"a":"b"}');
writeFileSync(join(dir, "i18n", "de.json"), de);
writeFileSync(join(dir, "fonts", "NotoSansSC.ttf"), "altered");
writeFileSync(join(dir, "i18n", "xx.json"), "{}");
writeFileSync(join(dir, "manifest.json"), JSON.stringify({ files: [
  { path: "i18n/de.json", bytes: de.length, sha256: await hex(de), load: "on_demand" },
  { path: "fonts/NotoSansSC.ttf", bytes: 7, sha256: "0".repeat(64), load: "on_demand" },
] }));
globalThis.fetch = async (url) => {
  try {
    const b = readFileSync(fileURLToPath(url));
    return { ok: true, status: 200, json: async () => JSON.parse(b), arrayBuffer: async () => b.buffer.slice(b.byteOffset, b.byteOffset + b.length) };
  } catch {
    return { ok: false, status: 404 };
  }
};
const { mount } = await import(pathToFileURL(join(dir, "ddc-editor.js")).href);
const out = [];

out.push(await run(mount, "edit", 1400, async ({ h, ed, posted, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  const loaded = globalThis.__ddc.calls.length;
  ed.rev = 2; ed.change(2);
  const dirtyAt = posted.length;
  // the autosave timer is 1.5 s; a loaded machine fires it late, so wait for the message
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const save = last("save");
  const digest = save ? [...new Uint8Array(await crypto.subtle.digest("SHA-256", new Uint8Array(100).fill(7)))].map((x) => x.toString(16).padStart(2, "0")).join("") : null;
  h.post({ bridge: 1, type: "save_result", request_id: save?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(5);
  ed.select('[{"element_key":"b1/s01/wall","ifc_class":"IfcWall","type_key":"wall/brick"},{"element_key":"x/slab/0f"}]');
  h.post({ bridge: 1, type: "select", elements: [{ element_key: "b1/s02/wall" }] });
  h.post({ bridge: 1, type: "settings", locale: "ru", theme: "dark" });
  const user = [{ role: "user", parts: [{ type: "text", text: "Fuenf Geschosse, Mauerwerk" }] }];
  const tools = [{ name: "generate_project" }, { name: "revise_project" }];
  const pending = ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "chat", messages: user, tools }));
  await sleep(5);
  const ask = last("ai_request");
  h.post({ bridge: 1, type: "ai_result", request_id: ask?.request_id, status: "confirmed", brief_version: 4, brief: { schema: "ddc-brief/1" }, confirmed: ["/massing/floors_above"] });
  const reply = JSON.parse(await pending);
  const call = reply.tool_calls?.[0];
  const after = JSON.parse(await ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "chat", tools, messages: [...user,
    { role: "assistant", parts: [{ type: "tool_call", id: call?.id, name: call?.name, args: call?.args }] },
    { role: "tool", parts: [{ type: "tool_result", id: call?.id, content: "{\"item\": 1}", is_error: false }] }] })));
  const asks = posted.filter((m) => m.type === "ai_request").length;
  window.innerWidth = 800;
  for (const f of listeners) f();
  ed.rev = 3; ed.change(3);
  await sleep(5);
  const afterNarrow = posted.length;
  h.unmount();
  return { loaded, dirtyAt, digest, reply, after, asks, afterNarrow };
}));

out.push(await run(mount, "edit_no_rows", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", false));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  await sleep(1700);
  h.unmount();
  return {};
}));

out.push(await run(mount, "view", 1400, async ({ h, ed, posted }) => {
  h.post(open("view", false, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  await sleep(1700);
  h.unmount();
  return {};
}));

out.push(await run(mount, "narrow", 700, async ({ h, ed, posted }) => {
  h.post(open("edit", false));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  await sleep(50);
  h.unmount();
  return {};
}));

out.push(await run(mount, "assets", 1400, async ({ h, ed }) => {
  ed.assets(JSON.stringify(["i18n/de.json", "fonts/NotoSansSC.ttf", "i18n/xx.json", "i18n/none.json"]));
  for (let t = 0; t < 40 && !globalThis.__ddc.calls.some((c) => c[0] === "add_asset"); t++) await sleep(10);
  await sleep(20);
  h.unmount();
  return {};
}));

out.push(await run(mount, "refused", 1400, async ({ h, posted }) => {
  h.post({ bridge: 1, type: "refused", supported: [2] });
  h.post(open("edit", false));
  await sleep(20);
  h.unmount();
  return {};
}));

// the draft cannot be read: the editor must not become editable on whatever model it holds
out.push(await run(mount, "load_failed", 1400, async ({ h, ed, posted, el }) => {
  ed.badDraft = true;
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  await sleep(1700);
  const notes = el.children.filter((c) => c.attrs.role === "alert" && !c.removed).length;
  h.unmount();
  return { notes };
}));

// the host sends open again (window turned, rights changed) while edits are not saved yet
out.push(await run(mount, "reopen_dirty", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  const from = globalThis.__ddc.calls.length;
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  await sleep(1700);
  const reloaded = globalThis.__ddc.calls.slice(from).filter((c) => c[0] === "load_package" || c[0] === "load_model").length;
  h.unmount();
  return { reloaded };
}));

// a revision was made from this draft while newer edits were open: they become the next draft on it
out.push(await run(mount, "reopen_own_revision", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  const next = open("edit", false, true);
  next.revision.revision_id = DRAFT;
  const from = posted.length;
  h.post(next);
  await answerFiles(h, posted, from);
  await sleep(1700);
  h.unmount();
  return {};
}));

// another person's revision became the tip: the edits stay on their old parent, the ERP decides
out.push(await run(mount, "reopen_other_revision", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  const next = open("edit", true, true);
  next.revision.revision_id = "11111111-2222-4333-8444-555555555555";
  const from = posted.length;
  h.post(next);
  await answerFiles(h, posted, from);
  await sleep(1700);
  h.unmount();
  return {};
}));

// checks stop the package, then the person fixes the model
out.push(await run(mount, "package_failed", 1400, async ({ h, ed, posted, el, last }) => {
  const notes = () => el.children.filter((c) => c.attrs.role === "alert" && !c.removed).length;
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.noPackage = true;
  ed.rev = 2; ed.change(2);
  await sleep(1700);
  const shown = notes();
  ed.noPackage = false;
  ed.rev = 3; ed.change(3);
  for (let t = 0; t < 60 && !last("save"); t++) await sleep(50);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(20);
  const after = notes();
  h.unmount();
  return { shown, after };
}));

// the ERP never answers a save: the next try still comes
out.push(await run(mount, "silent_host", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  await sleep(1400 + 1500);
  h.unmount();
  return {};
}, { __DDC_REPLY_MS: 200, __DDC_RETRY_MS: 200 }));

// an edit every half second: saved all the same within the longest wait
out.push(await run(mount, "busy_person", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  for (let n = 2; n < 14; n++) { ed.rev = n; ed.change(n); await sleep(250); }
  const saves = posted.filter((m) => m.type === "save").length;
  h.unmount();
  return { saves };
}, { __DDC_LONGEST_MS: 1000 }));

// long steps: the progress card, Cancel, and the package check in a worker
const until = async (f, ms = 8000) => { for (let t = 0; t < ms / 5 && !f(); t++) await sleep(5); return !!f(); };
const card = (el) => el.children.find((c) => c.attrs.role === "status" && !c.removed);
const cardOf = (el) => {
  const c = card(el);
  return c && { label: c.children[0].textContent, value: c.children[1].attrs.value ?? null, cancel: c.children[2].textContent, title: c.children[2].attrs.title, locked: c.children[2].attrs["aria-disabled"], dir: c.attrs.dir, minHeight: c.children[2].style.cssText };
};
const alertText = (el) => el.children.find((c) => c.attrs.role === "alert" && !c.removed)?.textContent ?? null;
const digestOf = (n) => hex(new Uint8Array(n).fill(7));
const BIG = { __DDC_BUSY_MS: 0, __DDC_LONGEST_MS: 0, __DDC_WORKER_MIN: 1048576 };
const MIB = 1048576;

/** Edit, wait for the save, answer it; the digest the entry sent and the one it should have. */
async function saveOf(h, ed, posted, size) {
  ed.pkgSize = size;
  const before = posted.filter((m) => m.type === "save").length;
  ed.rev++; ed.change(ed.rev);
  await until(() => posted.filter((m) => m.type === "save").length > before, 20000);
  const m = posted.filter((m) => m.type === "save").at(-1);
  h.post({ bridge: 1, type: "save_result", request_id: m.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(10);
  return { size, bytes: m.package_bytes, sent: m.package_sha256, want: await digestOf(size) };
}

// a big package is checked in a worker: the page keeps ticking, the card shows the step and the percent
out.push(await run(mount, "worker_save", 1400, async ({ h, ed, posted, el }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  const seen = new Set();
  let gap = 0;
  let prev = performance.now();
  const iv = setInterval(() => {
    const now = performance.now();
    gap = Math.max(gap, now - prev);
    prev = now;
    const c = cardOf(el);
    if (c) seen.add(c.label);
  }, 2);
  const r = await saveOf(h, ed, posted, 24 * MIB);
  clearInterval(iv);
  await sleep(20);
  const after = cardOf(el);
  h.unmount();
  return { ...r, workers: globalThis.__ddc.workers || 0, labels: [...seen], gap, cardAfter: after ?? null };
}, { ...BIG, __DDC_WORKER_SLICE: 262144 }));

// the same check without a worker: same digests, in slices, around the block edges
out.push(await run(mount, "inline_digests", 1400, async ({ h, ed, posted, el }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  const sums = [];
  const labels = new Set();
  const iv = setInterval(() => { const c = cardOf(el); if (c) labels.add(c.label); }, 1);
  for (const extra of [0, 1, 55, 56, 63, 64, 65]) sums.push(await saveOf(h, ed, posted, MIB + extra));
  clearInterval(iv);
  h.unmount();
  return { sums, workers: globalThis.__ddc.workers || 0, checked: [...labels].filter((x) => x.startsWith("Paket wird geprüft")).length };
}, { ...BIG, noWorker: true, __DDC_WORKER_SLICE: 262144 }));

// Cancel while the worker checks: nothing is sent, the person is told, the next edit saves again
for (const [name, noWorker] of [["worker_cancel", false], ["inline_cancel", true]]) {
  out.push(await run(mount, name, 1400, async ({ h, ed, posted, el }) => {
    h.post(open("edit", true, true));
    await answerFiles(h, posted, 0);
    ed.pkgSize = 32 * MIB;
    ed.rev = 2; ed.change(2);
    const started = await until(() => Number(cardOf(el)?.value) > 0 && Number(cardOf(el)?.value) < 90, 20000);
    const during = cardOf(el);
    card(el)?.children[2].click();
    await sleep(400);
    const told = alertText(el);
    const sent = posted.filter((m) => m.type === "save").length;
    const cardLeft = !!card(el);
    ed.pkgSize = 100;
    ed.rev = 3; ed.change(3);
    const again = await until(() => posted.some((m) => m.type === "save"), 5000);
    h.unmount();
    return { started, during, told, sent, cardLeft, again, workers: globalThis.__ddc.workers || 0 };
  }, { ...BIG, noWorker, __DDC_WORKER_SLICE: 131072 }));
}

// opening: each file is a step, Cancel gives way at once (also while the ERP is slow), nothing is loaded
for (const loc of ["en", "de", "es", "ar", "ja", "ru", "xx"]) {
  out.push(await run(mount, `open_cancel_${loc}`, 1400, async ({ h, ed, posted, el }) => {
    h.post({ ...open("edit", true, true), locale: loc });
    await until(() => card(el));
    const shown = cardOf(el);
    card(el)?.children[2].click();
    await sleep(30);
    const told = alertText(el);
    const cardLeft = !!card(el);
    await answerFiles(h, posted, 0); // the late answers change nothing
    const loads = globalThis.__ddc.calls.filter((c) => c[0] === "load_package" || c[0] === "load_model").length;
    const viewLast = globalThis.__ddc.calls.filter((c) => c[0] === "set_view_only").at(-1)?.[1];
    ed.rev = 2; ed.change(2);
    await sleep(60);
    const saves = posted.filter((m) => m.type === "save").length;
    h.unmount();
    return { shown, told, cardLeft, loads, viewLast, saves };
  }, { __DDC_BUSY_MS: 0, __DDC_LONGEST_MS: 0 }));
}

// opening, not cancelled: the steps in order, the load step cannot be stopped and says why
out.push(await run(mount, "open_steps", 1400, async ({ h, ed, posted, el }) => {
  const states = [];
  const iv = setInterval(() => {
    const c = cardOf(el);
    if (c && JSON.stringify(c) !== JSON.stringify(states.at(-1))) states.push(c);
  }, 1);
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  await sleep(60);
  clearInterval(iv);
  const loads = globalThis.__ddc.calls.filter((c) => c[0] === "load_package").length;
  const left = !!card(el);
  h.unmount();
  return { states, loads, left };
}, { __DDC_BUSY_MS: 0 }));

// quick steps: no card flashes up
out.push(await run(mount, "quick_no_card", 1400, async ({ h, ed, posted, el }) => {
  let seen = 0;
  const iv = setInterval(() => { if (card(el)) seen++; }, 1);
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  await saveOf(h, ed, posted, 100);
  const quick = seen;
  // the same page with the delay off: the card shows for a package that is checked in slices
  globalThis.__DDC_BUSY_MS = 0;
  globalThis.__DDC_WORKER_MIN = MIB;
  globalThis.__DDC_WORKER_SLICE = 262144;
  await saveOf(h, ed, posted, 4 * MIB);
  clearInterval(iv);
  h.unmount();
  return { seen: quick, shownWithoutDelay: seen > quick };
}, { __DDC_LONGEST_MS: 0 }));

for (const r of out) delete r.raw;
rmSync(dir, { recursive: true, force: true });
process.stdout.write(JSON.stringify(out) + "\n", () => process.exit(0)); // a worker thread must not keep the process
