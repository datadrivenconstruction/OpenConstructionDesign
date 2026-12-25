// Drives tools/web/entry.js with a stand-in wasm module and page, prints what it posted and called
// as JSON (binary fields as "<n bytes>"). Run by tools/test_web_entry.py: node entry_harness.mjs <entry.js>
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Worker as NodeWorker } from "node:worker_threads";

const FAKE = `
export default async function init(o) {
  globalThis.__ddc.calls.push(["init", String(o.module_or_path).split("/").pop()]);
  if (globalThis.__ddc.drain) await o.module_or_path.arrayBuffer?.();
}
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
  save_model() { this.#c("save_model"); return new Uint8Array(90).fill(9); }
  save_package(pid, name, draft, depth) { this.#c("save_package", pid, draft ?? null); if (this.noPackage) throw new Error("qa: 1 check finding"); return new Uint8Array(this.pkgSize ?? 100).fill(7); }
  set_locale(l) { this.#c("set_locale", l); }
  set_project_name(n) { this.#c("set_project_name", n); }
  set_theme(t) { this.#c("set_theme", t); }
  set_hosted(on) { this.#c("set_hosted", on); }
  run_command(id) { this.#c("run_command", id); if (id === "edit.undo") this.undo = false; return true; }
  undo_state() { if (this.frame) throw new Error("editor not started"); return JSON.stringify({ undo: !!this.undo, redo: false }); }
  select_keys(j) { this.#c("select_keys", j); return JSON.parse(j).length; }
  allow_touch_edit(on) { this.#c("allow_touch_edit", on); }
  touch_sheet() { return JSON.stringify(this.sheet ?? { n: 0, remark: null, rows: [] }); }
  touch_set(k, v) { this.#c("touch_set", k, v); return this.refuse ?? ""; }
  touch_remark(t) { this.#c("touch_remark", t); return this.refuse ?? ""; }
  on_change(cb) { this.change = cb; }
  on_select(cb) { this.select = cb; }
  set_ai_host(cb) { this.ai = cb; }
  on_assets(cb) { this.assets = cb; }
  add_asset(p, b) { this.#c("add_asset", p, b.length); }
  asset_failed(p) { this.#c("asset_failed", p); }
  mark_saved() { this.#c("mark_saved"); }
  destroy() { this.#c("destroy"); }
  free() { this.#c("free"); }
}`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const listeners = new Set();

function page(width) {
  globalThis.window = {
    innerWidth: width,
    addEventListener: (type, f) => { f.type = type; listeners.add(f); },
    removeEventListener: (_, f) => listeners.delete(f),
  };
  globalThis.matchMedia = () => ({ matches: true }); // a fine pointer
  globalThis.document = { createElement: node };
}

// a page element that keeps what the entry gave it: attributes, children, text, handlers; events
// sent to it are listed in `dispatched`
function node(tag) {
  const n = {
    tag, style: {}, attrs: {}, children: [], on: {}, textContent: "", value: "", dispatched: [],
    setAttribute(k, v) { this.attrs[k] = String(v); },
    removeAttribute(k) { delete this.attrs[k]; },
    append(...c) { this.children.push(...c); },
    appendChild(c) { this.children.push(c); return c; },
    addEventListener(t, f) { (this.on[t] ??= []).push(f); },
    removeEventListener(t, f) { this.on[t] = (this.on[t] || []).filter((x) => x !== f); },
    dispatchEvent(ev) { this.dispatched.push(ev); return true; },
    fire(t, init = {}) { for (const f of this.on[t] || []) f({ type: t, ...init }); },
    click() { this.fire("click"); },
    focus() { this.focused = true; },
    get kids() { return this.children; },
    remove() { this.removed = true; },
  };
  if (tag === "canvas" && globalThis.__ddc) globalThis.__ddc.canvas = n;
  return n;
}

// IndexedDB stand-in: one object store keyed by "project"; requests and transactions answer on a later turn
function fakeIdb(rows) {
  const later = (f) => setTimeout(f, 0);
  const db = {
    createObjectStore() {},
    close() {},
    transaction() {
      const tx = {};
      const done = () => later(() => tx.oncomplete?.());
      const req = (f) => { const r = {}; later(() => { r.result = f(); r.onsuccess?.(); }); done(); return r; };
      tx.objectStore = () => ({
        put: (v) => {
          if (rows.full) { later(() => tx.onabort?.()); return {}; }
          return req(() => { rows.set(v.project, v); return v.project; });
        },
        get: (k) => req(() => rows.get(k)),
        getAllKeys: () => req(() => [...rows.keys()]),
        delete: (k) => req(() => { rows.delete(k); }),
      });
      return tx;
    },
  };
  return { open() { const r = { result: db }; later(() => { r.onupgradeneeded?.(); r.onsuccess?.(); }); return r; } };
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

// events the entry builds for the canvas
globalThis.PointerEvent = globalThis.WheelEvent = globalThis.MouseEvent = class { constructor(type, init) { this.type = type; Object.assign(this, init); } };

function plain(m) {
  const out = {};
  for (const [k, v] of Object.entries(m)) out[k] = v instanceof Uint8Array || v instanceof ArrayBuffer ? `<${v.byteLength} bytes>` : v;
  return out;
}

async function run(mount, name, width, script, times = {}) {
  page(width);
  for (const k of ["__DDC_REPLY_MS", "__DDC_RETRY_MS", "__DDC_LONGEST_MS", "__DDC_BUSY_MS", "__DDC_WORKER_MIN", "__DDC_WORKER_SLICE", "__DDC_LONGPRESS_MS", "__DDC_NOTE_MS", "__DDC_PARTING_MAX", "__DDC_LEAVE_MAX", "__DDC_QUICK_BYTES", "__DDC_BIG_BYTES"]) globalThis[k] = times[k];
  globalThis.Worker = times.noWorker ? undefined : FakeWorker;
  globalThis.__ddc = { calls: [] };
  globalThis.__rows = new Map();
  globalThis.indexedDB = fakeIdb(globalThis.__rows);
  for (const k of ["__DDC_SNAP_MAX"]) globalThis[k] = times[k];
  const posted = [];
  const el = element();
  globalThis.__ddc.el = el;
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
const PROJECT = "746402cb-14a8-430c-b3b9-9c6908fa75d7";
const open = (mode, draft, rows = false, locale = "de") => ({
  bridge: 1, type: "open", project: { id: "746402cb-14a8-430c-b3b9-9c6908fa75d7", name: "Wohnhaus" },
  brief: null, brief_version: null,
  revision: { revision_id: TIP, number: 2, status: "published", files: [
    { path: "model.ddc", role: "source", url: "/api/x/model.ddc", bytes: 10 },
    { path: "geometry.glb", role: "geometry", url: "/api/x/geometry.glb", bytes: 20 },
    ...(rows ? [{ path: "elements.parquet", role: "elements", url: "/api/x/elements.parquet", bytes: 40 }] : [])] },
  draft: draft ? { revision_id: DRAFT, parent_revision_id: TIP, updated_at: "2026-11-15T10:42:00Z", element_count: 3 } : null,
  mode, locale, theme: "light", permissions: { can_edit: mode === "edit", can_accept: false }, ai: { available: true },
});

/** Answers the reads and returns when the opening is over: an edit made under its card is not an edit. */
async function answerFiles(h, posted, from) {
  const done = new Set();
  const opening = () => globalThis.__ddc.el.children.some((c) => c.attrs.role === "status" && !c.removed);
  const end = performance.now() + 8000;
  for (let i = 0; i < 8 || (opening() && performance.now() < end); i++) {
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

// the editor's own download: phase, percentage, Cancel, Try again (a module copy: the wasm loads once per module)
{
  const plainFetch = globalThis.fetch;
  const card = { seen: [] };
  let push, tries = 0;
  globalThis.fetch = async (url, o) => {
    const name = String(url).split("/").pop();
    if (name === "manifest.json") return { ok: true, json: async () => ({ files: [{ path: "ddc_web_editor_bg.wasm", bytes: 8 }] }) };
    if (name !== "ddc_web_editor_bg.wasm") return plainFetch(url, o);
    tries++;
    const body = new ReadableStream({
      start(c) {
        push = c;
        o?.signal?.addEventListener("abort", () => c.error(new Error("aborted")));
      },
    });
    return { ok: true, body };
  };
  page(1400);
  globalThis.__DDC_BUSY_MS = 0;
  globalThis.__ddc = { calls: [] };
  globalThis.__rows = new Map();
  globalThis.indexedDB = fakeIdb(globalThis.__rows);
  // the stand-in wasm reads the whole stream, as the real loader does
  globalThis.__ddc.drain = true;
  copyFileSync(entry, join(dir, "ddc-editor-download.js"));
  const own = await import(pathToFileURL(join(dir, "ddc-editor-download.js")).href);
  const el = element();
  const posted = [];
  let mounted = false;
  let hostLoad = "pending"; // the host asks for the wasm ahead of mount()
  own.preload().then(() => (hostLoad = "resolved"), () => (hostLoad = "rejected"));
  const done = own.mount(el, { post: (m) => posted.push(m) }).then((h) => ((mounted = true), h));
  const box = () => el.children.filter((c) => c.attrs.role === "status" && !c.removed).at(-1);
  const read = () => {
    const [label, bar, button] = box()?.children ?? [];
    card.seen.push({ label: label?.textContent, value: bar?.removed ? null : bar?.attrs.value, button: button?.textContent });
    return button;
  };
  await sleep(20);
  if (box()) {
    push.enqueue(new Uint8Array(2));
    await sleep(10);
    read().click(); // Cancel
    await sleep(10);
    const retry = read();
    card.mountedAfterCancel = mounted;
    retry.click();
    await sleep(10);
    push.enqueue(new Uint8Array(8));
    push.close();
  }
  const h = await Promise.race([done, sleep(2000).then(() => null)]);
  card.hostLoad = hostLoad;
  card.mounted = !!h;
  card.tries = tries;
  card.gone = !box();
  h?.unmount();
  globalThis.fetch = plainFetch;
  globalThis.__DDC_BUSY_MS = undefined;
  out.push({ name: "download", posted: posted.map(plain), calls: globalThis.__ddc.calls, el: [], listeners: listeners.size, card });
}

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
  await until(() => !card(el)); // the open ends some frames after its last read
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
  await until(() => !card(el)); // the open ends some frames after its last read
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
    await until(() => !card(el)); // the open ends some frames after its last read
    ed.pkgSize = 32 * MIB;
    ed.rev = 2; ed.change(2);
    const checking = (c) => !!c?.label.startsWith("Paket wird geprüft") && Number(c.value) > 0 && Number(c.value) < 90;
    const started = await until(() => checking(cardOf(el)), 20000);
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

// ---- touch: the properties sheet and the finger gestures (width 700 = a phone or small tablet)
const ROWS = [
  { key: "Pset_WallCommon.FireRating", value: "EI 60", unit: "", editable: true, ty: "text" },
  { key: "Pset_WallCommon.Width", value: null, unit: "mm", editable: true, ty: "real" },
  { key: "IFC.Class", value: "IfcWall", unit: "", editable: false, ty: "text" },
];
const PICK2 = '[{"element_key":"b1/s01/wall"},{"element_key":"b1/s02/wall"}]';
const px = (css) => Number(/min-height:(\d+)px/.exec(css || "")?.[1] ?? 0);
const region = (el) => el.children.find((c) => c.attrs.role === "region" && !c.removed);
/** The sheet as a person sees it: its head, every field with its control, the status line. */
function sheetOf(el) {
  const box = region(el);
  if (!box) return null;
  const [head, ...rest] = box.children;
  const fields = rest.filter((c) => c.tag === "label").map((f) => ({ label: f.children[0].textContent, tag: f.children[1].tag, value: f.children[1].value, placeholder: f.children[1].attrs.placeholder ?? null, readonly: "readonly" in f.children[1].attrs, title: f.children[1].attrs.title ?? null, height: px(f.children[1].style.cssText), font: /font:(\d+)px/.exec(f.children[1].style.cssText)?.[1] }));
  const buttons = [...head.children, ...rest.filter((c) => c.tag === "button")].map((b) => ({ text: b.textContent, title: b.attrs.title, height: px(b.style.cssText) }));
  const notes = rest.filter((c) => c.tag === "div" && !c.attrs.role).map((c) => c.textContent);
  return { label: box.attrs["aria-label"], dir: box.attrs.dir, buttons, fields, notes, say: rest.find((c) => c.attrs.role === "status")?.textContent ?? "", expanded: head.children[0].attrs["aria-expanded"] };
}
const control = (el, n) => region(el).children.filter((c) => c.tag === "label")[n].children[1];

out.push(await run(mount, "touch_edit", 700, async ({ h, ed, posted, el, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.sheet = { n: 2, remark: "check the lintel", rows: ROWS };
  ed.select(PICK2);
  const shown = sheetOf(el);
  const viewOnly = globalThis.__ddc.calls.filter((c) => c[0] === "set_view_only").at(-1)[1];
  const allowed = globalThis.__ddc.calls.filter((c) => c[0] === "allow_touch_edit").at(-1)[1];
  // a value typed into a row
  const before = posted.length;
  const field = control(el, 0);
  field.value = "EI 90";
  field.fire("change");
  const wrote = globalThis.__ddc.calls.filter((c) => c[0] === "touch_set");
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const saved = posted.slice(before).map((m) => m.type);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(10);
  // a remark
  control(el, 3).value = "  new remark ";
  region(el).children.filter((c) => c.tag === "button").at(-1).click();
  const remarks = globalThis.__ddc.calls.filter((c) => c[0] === "touch_remark");
  const sayRemark = sheetOf(el).say;
  // the fold button hides the rows and shows them again
  region(el).children[0].children[0].click();
  const folded = sheetOf(el);
  region(el).children[0].children[0].click();
  // a refused value: the text comes back, the row goes back, nothing is saved
  ed.refuse = "Text 'x' is not a number";
  const count = posted.filter((m) => m.type === "dirty").length;
  const bad = control(el, 1);
  bad.value = "x";
  bad.fire("change");
  const refused = { say: sheetOf(el).say, back: control(el, 1).value, dirty: posted.filter((m) => m.type === "dirty").length - count };
  // the close button clears the selection and the sheet goes
  const close = region(el).children[0].children[1];
  close.click();
  const closed = { sheet: !!region(el), selectKeys: globalThis.__ddc.calls.filter((c) => c[0] === "select_keys").at(-1)?.[1], told: posted.filter((m) => m.type === "select").at(-1)?.elements };
  h.unmount();
  return { shown, viewOnly, allowed, wrote, saved, remarks, sayRemark, folded, refused, closed, goneAfter: !region(el) };
}));

out.push(await run(mount, "touch_view", 700, async ({ h, ed, posted, el }) => {
  h.post(open("view", false, true));
  await answerFiles(h, posted, 0);
  ed.sheet = { n: 1, remark: "seen", rows: ROWS };
  ed.select('[{"element_key":"b1/s01/wall"}]');
  const shown = sheetOf(el);
  const field = control(el, 0);
  field.value = "EI 120";
  field.fire("change");
  await sleep(60);
  const calls = globalThis.__ddc.calls.map((c) => c[0]);
  const allowed = globalThis.__ddc.calls.filter((c) => c[0] === "allow_touch_edit").at(-1)[1];
  const back = control(el, 0).value;
  h.unmount();
  return { shown, wrote: calls.filter((c) => c === "touch_set" || c === "touch_remark").length, allowed, saves: posted.filter((m) => m.type === "save" || m.type === "dirty").length, back };
}));

out.push(await run(mount, "touch_wide", 1400, async ({ h, ed, posted, el }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.sheet = { n: 1, remark: null, rows: ROWS };
  ed.select('[{"element_key":"b1/s01/wall"}]');
  const shown = !!region(el);
  const allowed = globalThis.__ddc.calls.filter((c) => c[0] === "allow_touch_edit").at(-1)?.[1];
  h.unmount();
  return { shown, allowed };
}));

for (const loc of ["en", "de", "es", "ar", "ja", "ru", "xx"]) {
  out.push(await run(mount, `touch_lang_${loc}`, 700, async ({ h, ed, posted, el }) => {
    h.post({ ...open("edit", false, true), locale: loc });
    await answerFiles(h, posted, 0);
    ed.sheet = { n: 3, remark: null, rows: [ROWS[1], ROWS[2]] };
    ed.select('[{"element_key":"a"},{"element_key":"b"},{"element_key":"c"}]');
    const shown = sheetOf(el);
    h.unmount();
    return { shown };
  }));
}

// fingers: a plain object per event, handed to the capture listeners of the wrapper; `reached` says whether the editor's canvas would see it
function fingers(el) {
  const canvas = globalThis.__ddc.canvas;
  const reached = [];
  const send = (type, id, x, y, pointerType = "touch") => {
    const ev = { type, pointerId: id, pointerType, clientX: x, clientY: y, taken: false, stopImmediatePropagation() { this.taken = true; }, preventDefault() {} };
    for (const f of el.on[type] || []) f(ev);
    if (!ev.taken) reached.push(`${type}:${id}`);
    return !ev.taken;
  };
  const sent = () => canvas.dispatched.map((e) => ({ type: e.type, pointerType: e.pointerType, button: e.button, ctrl: !!e.ctrlKey, dx: e.deltaX, dy: e.deltaY, mode: e.deltaMode, id: e.pointerId, x: e.clientX, y: e.clientY }));
  return { send, reached, sent, canvas };
}

out.push(await run(mount, "touch_long_press", 700, async ({ h, el }) => {
  const f = fingers(el);
  f.send("pointerdown", 1, 100, 120);
  await sleep(120);
  const sent = f.sent();
  const up = f.send("pointerup", 1, 100, 120); // the real lift after the menu came: not for the editor
  const moves = f.send("pointermove", 1, 101, 121);
  f.send("pointerdown", 2, 40, 40);
  await sleep(10);
  const tap = f.send("pointerup", 2, 40, 40); // an ordinary tap goes through
  const canvasStyle = f.canvas.style.cssText;
  h.unmount();
  return { sent, up, moves, tap, reached: f.reached, canvasStyle };
}, { __DDC_LONGPRESS_MS: 60 }));

out.push(await run(mount, "touch_drag_is_no_press", 700, async ({ h, el }) => {
  const f = fingers(el);
  f.send("pointerdown", 1, 100, 120);
  f.send("pointermove", 1, 140, 120);
  await sleep(120);
  f.send("pointerup", 1, 140, 120);
  h.unmount();
  return { sent: f.sent(), reached: f.reached };
}, { __DDC_LONGPRESS_MS: 60 }));

out.push(await run(mount, "touch_pinch_pan", 700, async ({ h, el }) => {
  const f = fingers(el);
  const one = f.send("pointerdown", 1, 100, 200);
  const two = f.send("pointerdown", 2, 200, 200); // the second finger: a gesture; the editor does not see it
  const cancelled = f.sent().map((e) => e.type + ":" + e.id);
  const spread = f.send("pointermove", 2, 300, 200); // 100 apart -> 200 apart: zoom in, centre moves 50 right
  const mid = f.sent();
  f.send("pointermove", 1, 100, 250);
  f.send("pointermove", 2, 300, 250); // both down 50: a pan
  f.send("touchstart", 0, 0, 0);
  const swallowedTouch = f.reached.filter((r) => r.startsWith("touchstart")).length === 0;
  f.send("pointerup", 2, 300, 250);
  const lastUp = f.send("pointerup", 1, 100, 250);
  await sleep(100);
  const tap = f.send("pointerdown", 3, 10, 10); // after the gesture a finger is the editor's again
  f.send("pointerup", 3, 10, 10);
  h.unmount();
  return { one, two, cancelled, spread, mid, all: f.sent(), swallowedTouch, lastUp, tap, reached: f.reached };
}, { __DDC_LONGPRESS_MS: 60 }));

out.push(await run(mount, "touch_mouse_untouched", 700, async ({ h, el }) => {
  const f = fingers(el);
  const a = f.send("pointerdown", 1, 5, 5, "mouse");
  await sleep(100);
  const b = f.send("pointerup", 1, 5, 5, "mouse");
  h.unmount();
  return { a, b, sent: f.sent() };
}, { __DDC_LONGPRESS_MS: 30 }));

const copies = () => [...globalThis.__rows.values()];
const seed = (o = {}) => ({ v: 1, project: PROJECT, draft: DRAFT, parent: TIP, at: Date.now() - 60000, bytes: new Uint8Array(77), ...o });
// unsaved work: a local copy goes in before the save leaves, and goes out when the ERP has it
out.push(await run(mount, "local_copy", 1400, async ({ h, ed, posted, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const rec = copies()[0];
  const during = rec && { v: rec.v, draft: rec.draft, parent: rec.parent, bytes: rec.bytes.length, recent: Date.now() - rec.at < 10000 };
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(40);
  const after = copies().length > 0;
  h.unmount();
  return { during, after };
}));

// the ERP does not answer: the copy stays for the next session
out.push(await run(mount, "local_copy_kept", 1400, async ({ h, ed, posted, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: false, error: { code: "network", message: "x" } });
  await sleep(40);
  const kept = copies().length > 0;
  h.unmount();
  return { kept };
}));

// a package over the local limit leaves no copy, and drops the old one
out.push(await run(mount, "local_copy_cap", 1400, async ({ h, ed, posted, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.pkgSize = 40;
  ed.rev = 2; ed.change(2);
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const had = copies().length > 0;
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: false, error: { code: "network", message: "x" } });
  await sleep(40);
  const first = last("save");
  ed.pkgSize = 100;
  ed.rev = 3; ed.change(3);
  for (let t = 0; t < 100 && last("save") === first; t++) await sleep(50);
  const left = copies().length > 0;
  h.unmount();
  return { had, left, saved: last("save") !== first };
}, { __DDC_SNAP_MAX: 50 }));

const dialog = (el) => el.children.find((c) => c.attrs.role === "alertdialog" && !c.removed);
const pressIn = (box, act) => box.kids.at(-1).kids.find((b) => b.attrs["data-act"] === act).click();

async function offer(name, locale, rec, mode = "edit", draft = true, saved = null) {
  return run(mount, name, 1400, async ({ h, ed, posted, el }) => {
    if (rec) globalThis.__rows.set(PROJECT, rec);
    const msg = open(mode, draft, true, locale);
    if (saved) msg.draft.updated_at = saved;
    h.post(msg);
    await answerFiles(h, posted, 0);
    await sleep(30);
    const box = dialog(el);
    const views = globalThis.__ddc.calls.filter((c) => c[0] === "set_view_only").map((c) => c[1]);
    const shown = box && { title: box.kids[0].textContent, body: box.kids[1].textContent, dir: box.attrs.dir, buttons: box.kids[2].kids.map((b) => b.textContent), focused: box.kids[2].kids[0].focused === true, viewOnlyWhileAsking: views.at(-1) };
    h.unmount();
    return { shown };
  });
}

// the person comes back after a crash: the copy is offered in the page language, nothing is applied unasked
for (const loc of ["ar", "de", "en", "es", "ja", "ru", "xx"]) out.push(await offer("offer_" + loc, loc, seed()));
out.push(await offer("offer_none", "en", null));
out.push(await offer("offer_view", "en", seed(), "view"));
out.push(await offer("offer_stale", "en", seed(), "edit", true, new Date(Date.now() + 300000).toISOString()));
out.push(await offer("offer_old_layout", "en", seed({ v: 99 })));
out.push(await offer("offer_expired", "en", seed({ at: Date.now() - 40 * 24 * 3600 * 1000 })));

for (const [name, act] of [["restore", "restore"], ["discard", "discard"]]) {
  out.push(await run(mount, "answer_" + name, 1400, async ({ h, ed, posted, el, last }) => {
    globalThis.__rows.set(PROJECT, seed());
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await sleep(30);
    const loads0 = globalThis.__ddc.calls.filter((c) => c[0] === "load_package").length;
    pressIn(dialog(el), act);
    await sleep(30);
    const calls = globalThis.__ddc.calls;
    const loaded = calls.filter((c) => c[0] === "load_package").map((c) => c[1]);
    const views = calls.filter((c) => c[0] === "set_view_only").map((c) => c[1]);
    const dirty = posted.filter((m) => m.type === "dirty").map((m) => m.dirty);
    let sent = null;
    if (act === "restore") {
      for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
      sent = calls.filter((c) => c[0] === "save_package").map((c) => c[2]);
    }
    const left = globalThis.__rows.has(PROJECT);
    const gone = !dialog(el);
    h.unmount();
    return { loads0, loaded, views: views.at(-1), dirty, sent, left: act === "discard" ? left : null, gone };
  }));
}

// the copy is damaged: the person is told, the copy stays
out.push(await run(mount, "answer_broken", 1400, async ({ h, ed, posted, el }) => {
  globalThis.__rows.set(PROJECT, seed());
  h.post(open("edit", true, true, "de"));
  await answerFiles(h, posted, 0);
  await sleep(30);
  ed.badDraft = true;
  pressIn(dialog(el), "restore");
  await sleep(30);
  const told = el.children.filter((c) => c.attrs.role === "alert" && !c.removed).map((c) => c.textContent);
  const kept = globalThis.__rows.has(PROJECT);
  h.unmount();
  return { told, kept, dirty: posted.filter((m) => m.type === "dirty").length };
}));

// the tab closes while edits wait: the last state gets its copy at once
out.push(await run(mount, "pagehide", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  for (const f of [...listeners]) f({ type: "pagehide" });
  await sleep(30);
  const rec = copies()[0];
  h.unmount();
  return { bytes: rec?.bytes.length ?? null, draft: rec?.draft ?? null };
}));

// edits while a save is out: they get their own copy soon, also when the page goes at once, and the
// answer to the older save does not make them "saved"
for (const [name, wait] of [["leave_while_saving", 0], ["copy_while_saving", 900]]) {
  out.push(await run(mount, name, 1400, async ({ h, ed, posted, last }) => {
    h.post(open("edit", true, true));
    await answerFiles(h, posted, 0);
    ed.rev = 2; ed.change(2);
    for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
    const first = last("save");
    ed.pkgSize = 120;
    ed.rev = 3; ed.change(3);
    if (wait) await sleep(wait);
    else for (const f of [...listeners]) f({ type: "pagehide" });
    await sleep(30);
    const bytes = copies().map((r) => r.bytes.length);
    h.post({ bridge: 1, type: "save_result", request_id: first?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
    await sleep(40);
    const after = { copies: copies().length, dirty: last("dirty")?.dirty, marked: globalThis.__ddc.calls.filter((c) => c[0] === "mark_saved").length };
    for (let t = 0; t < 100 && last("save") === first; t++) await sleep(50);
    const again = last("save") !== first;
    const base = copies()[0]?.base;
    h.unmount();
    return { bytes, after, again, base };
  }));
}

// the page goes before the editor has told of the edit; a page without edits leaves no copy
for (const [name, rev] of [["leave_untold", 7], ["hide_untold", 7], ["leave_clean", null]]) {
  out.push(await run(mount, name, 1400, async ({ h, ed, posted, last }) => {
    h.post(open("edit", true, true));
    await answerFiles(h, posted, 0);
    await sleep(30);
    if (rev) ed.rev = rev;
    for (const f of [...listeners]) f({ type: "pagehide" });
    await sleep(30);
    const left = copies().length;
    const dirty = last("dirty")?.dirty ?? false;
    h.unmount();
    return { left, dirty };
  }));
}

// a big model is not built again in the short pauses of drawing
out.push(await run(mount, "copy_big", 1400, async ({ h, ed, posted, el, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  await until(() => !card(el)); // the open ends some frames after its last read
  // what the page shows while the first package of a slow model is built
  let saving = null;
  const plainBuild = ed.save_package;
  ed.save_package = (...a) => { saving ??= cardOf(el)?.label ?? ""; return plainBuild.apply(ed, a); };
  ed.rev = 2; ed.change(2);
  const at = Date.now();
  while (!globalThis.__ddc.calls.some((c) => c[0] === "save_package") && Date.now() - at < 9000) await sleep(20);
  const after = Date.now() - at;
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const built = globalThis.__ddc.calls.filter((c) => c[0] === "save_package").length;
  h.unmount();
  return { after, built, saving };
}, { __DDC_QUICK_BYTES: 1, __DDC_BUSY_MS: 0, __DDC_BIG_BYTES: 1 }));

// the copy does not wait for the save
out.push(await run(mount, "copy_soon", 1400, async ({ h, ed, posted, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  const at = Date.now();
  for (let t = 0; t < 200 && !copies().length; t++) await sleep(20);
  const early = Date.now() - at < 1400; // a save waits 1500
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const built = globalThis.__ddc.calls.filter((c) => c[0] === "save_package").length;
  h.unmount();
  return { early, built };
}));

// a phone with a big model: the save shows its card and still goes out
out.push(await run(mount, "touch_big", 700, async ({ h, ed, posted, el, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  await until(() => !card(el)); // the open ends some frames after its last read
  ed.sheet = { n: 2, remark: "", rows: ROWS };
  ed.select(PICK2);
  const field = control(el, 0);
  field.value = "EI 90";
  field.fire("change");
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const saved = !!last("save");
  h.unmount();
  return { saved };
}, { __DDC_BIG_BYTES: 1 }));

// a slow model: the host drops the editor or opens another project, and nobody asks
for (const name of ["slow_unmount", "slow_other_project"]) {
  out.push(await run(mount, name, 1400, async ({ h, ed, posted }) => {
    h.post(open("edit", true, true));
    await answerFiles(h, posted, 0);
    globalThis.__DDC_LEAVE_MAX = globalThis.__DDC_QUICK_BYTES = -1;
    ed.rev = 2; ed.change(2);
    if (name === "slow_unmount") h.unmount();
    else {
      const other = open("edit", false, true);
      other.project.id = "00000000-14a8-430c-b3b9-9c6908fa75d7";
      h.post(other);
    }
    for (let t = 0; t < 100 && !copies().length; t++) await sleep(20);
    const left = copies().map((r) => r.project.split("#")[0]);
    if (name !== "slow_unmount") h.unmount();
    return { left };
  }));
}

// a slow model while the new revision is read: a copy comes although no save does; and when it is not read
for (const [name, wait] of [["slow_revision", 3000], ["failed_revision", 0]]) {
  out.push(await run(mount, name, 1400, async ({ h, ed, posted }) => {
    h.post(open("edit", true, true));
    await answerFiles(h, posted, 0);
    ed.rev = 2; ed.change(2);
    const next = open("edit", false, true);
    next.revision.revision_id = DRAFT;
    const from = posted.length;
    h.post(next);
    await sleep(wait);
    if (!wait) {
      await until(() => posted.slice(from).some((m) => m.type === "read_file"));
      const ask = posted.slice(from).find((m) => m.type === "read_file");
      h.post({ bridge: 1, type: "file", request_id: ask.request_id, ok: false, error: { code: "network", message: "x" } });
      for (let t = 0; t < 100 && !copies().length; t++) await sleep(20);
    }
    const left = copies().length;
    h.unmount();
    return { left };
  }, { __DDC_QUICK_BYTES: 1 }));
}

// a slow model, an edit while the save is out, and that save fails: the edit does not wait for the next try
out.push(await run(mount, "copy_after_failed_save", 1400, async ({ h, ed, posted, last }) => {
  const plain = ed.save_package;
  ed.save_package = (...a) => { for (const t = performance.now(); performance.now() - t < 80;); return plain.apply(ed, a); };
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  await until(() => last("save"));
  ed.rev = 3; ed.change(3);
  const built = () => globalThis.__ddc.calls.filter((c) => c[0] === "save_package").length;
  const before = built();
  h.post({ bridge: 1, type: "save_result", request_id: last("save").request_id, ok: false, error: { code: "network", message: "x" } });
  for (let t = 0; t < 200 && built() === before; t++) await sleep(20);
  const copied = built() - before;
  const saves = posted.filter((m) => m.type === "save").length;
  h.unmount();
  return { copied, saves };
}, { __DDC_RETRY_MS: 60000 }));

// the page of the host drops the editor: the last edits get their copy too
out.push(await run(mount, "unmount_dirty", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  h.unmount();
  await sleep(30);
  return { copies: copies().length };
}));

const withLocks = async (tabs, script) => {
  const own = Object.getOwnPropertyDescriptor(globalThis.navigator, "locks");
  Object.defineProperty(globalThis.navigator, "locks", { configurable: true, value: {
    request: async () => {}, query: async () => ({ held: tabs.map((t) => ({ name: `ddc-editor-tab:${t}` })), pending: [] }) } });
  try { return await script(); } finally {
    if (own) Object.defineProperty(globalThis.navigator, "locks", own);
    else delete globalThis.navigator.locks;
  }
};
// tab "a" is still open: its copy is neither offered nor touched by a save here
out.push(await withLocks(["a"], () => run(mount, "other_tab_open", 1400, async ({ h, ed, posted, el, last }) => {
  globalThis.__rows.set(`${PROJECT}#a`, seed({ project: `${PROJECT}#a` }));
  h.post(open("edit", true, true, "en"));
  await answerFiles(h, posted, 0);
  await sleep(40);
  const offered = !!dialog(el);
  ed.rev = 2; ed.change(2);
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  const during = copies().length;
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(40);
  const left = [...globalThis.__rows.keys()];
  h.unmount();
  return { offered, during, left: left.map((k) => k.split("#")[1] ?? "") };
})));
// both tabs are gone: the newest is offered first, Discard drops the one that was shown
out.push(await withLocks([], () => run(mount, "two_copies", 1400, async ({ h, posted, el }) => {
  for (const [t, ago] of [["a", 60000], ["b", 30000]]) globalThis.__rows.set(`${PROJECT}#${t}`, seed({ project: `${PROJECT}#${t}`, at: Date.now() - ago }));
  h.post(open("edit", true, true, "en"));
  await answerFiles(h, posted, 0);
  await sleep(40);
  const first = dialog(el);
  if (first) pressIn(first, "discard");
  await sleep(40);
  const left = [...globalThis.__rows.keys()].map((k) => k.split("#")[1]);
  const next = !!dialog(el);
  h.unmount();
  return { left, next };
})));
// the page before a reload lets go of its tab late: its copy is offered on the second look
{
  const held = ["a"];
  out.push(await withLocks(held, () => run(mount, "late_release", 1400, async ({ h, posted, el }) => {
    globalThis.__rows.set(`${PROJECT}#a`, seed({ project: `${PROJECT}#a` }));
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await sleep(40);
    const early = !!dialog(el);
    held.length = 0;
    for (let t = 0; t < 100 && !dialog(el); t++) await sleep(50);
    const later = !!dialog(el);
    h.unmount();
    return { early, later };
  })));
  // an older copy is offered meanwhile: the newest one takes its place
  held.push("a");
  out.push(await withLocks(held, () => run(mount, "late_newest", 1400, async ({ h, posted, el }) => {
    globalThis.__rows.set(`${PROJECT}#a`, seed({ project: `${PROJECT}#a` }));
    globalThis.__rows.set(`${PROJECT}#b`, seed({ project: `${PROJECT}#b`, at: Date.now() - 9e6, bytes: new Uint8Array(55) }));
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await sleep(40);
    const first = dialog(el);
    held.length = 0;
    for (let t = 0; t < 100 && dialog(el) === first; t++) await sleep(50);
    pressIn(dialog(el), "restore");
    await sleep(5);
    const loaded = globalThis.__ddc.calls.filter((c) => c[0] === "load_package").map((c) => c[1]);
    h.unmount();
    return { first: !!first, loaded };
  })));
}
// what the question says about the copy: edits it misses, a newer draft, nothing when it is the stored draft
const shelf = (o) => { globalThis.localStorage = { ...o, get length() { return Object.keys(o).length; }, key: (i) => Object.keys(o)[i], getItem: (k) => o[k] ?? null, setItem: (k, v) => { o[k] = v; }, removeItem: (k) => { delete o[k]; } }; return o; };

// a refused model over the limit of the local copy: the older copy stays, and the page says there is none of the rest
out.push(await run(mount, "checks_too_big", 1400, async ({ h, ed, posted, el }) => {
  h.post(open("edit", true, true, "en"));
  await answerFiles(h, posted, 0);
  await until(() => !card(el));
  ed.pkgSize = 40;
  ed.rev = 2; ed.change(2);
  await until(() => copies().length);
  const had = copies().map((r) => r.bytes.length);
  ed.noPackage = true;
  ed.rev = 3; ed.change(3);
  await until(() => el.children.some((c) => c.attrs.role === "alert" && !c.removed && /cannot keep a copy/.test(c.textContent)));
  const told = el.children.some((c) => c.attrs.role === "alert" && !c.removed && /cannot keep a copy/.test(c.textContent));
  const left = copies().map((r) => r.bytes.length);
  h.unmount();
  return { had, left, told };
}, { __DDC_SNAP_MAX: 50, __DDC_NOTE_MS: 50 }));

// the browser is about to leave before the editor told of a refused edit, and the person stays
out.push(await run(mount, "checks_stay", 1400, async ({ h, ed, posted, el, last }) => {
  h.post(open("edit", true, true, "en"));
  await answerFiles(h, posted, 0);
  await until(() => !card(el));
  ed.noPackage = true;
  ed.rev = 2;
  // only the browser's question: a page that stays gets no pagehide
  for (const f of [...listeners]) if (f.type === "beforeunload") f({ type: "beforeunload", preventDefault: () => {} });
  ed.change(2);
  await sleep(20);
  const dirty = last("dirty")?.dirty ?? false;
  h.unmount();
  return { dirty };
}));

// the publish checks refuse the package: the edit is in the local copy all the same, for a tab that
// is killed, a page that goes and a phone, and comes back as the model it was
for (const [name, width] of [["checks_killed", 1400], ["checks_leave", 1400], ["checks_phone", 700]]) {
  const had = globalThis.localStorage;
  const kept = shelf({});
  let rows;
  out.push(await run(mount, name, width, async ({ h, ed, posted, el, last }) => {
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await until(() => !card(el));
    ed.noPackage = true;
    ed.rev = 2;
    if (width < 1000) {
      ed.sheet = { n: 2, remark: "", rows: ROWS };
      ed.select(PICK2);
      const field = control(el, 0);
      field.value = "EI 90";
      field.fire("change");
    } else ed.change(2);
    let asked = 0;
    if (name === "checks_leave") for (const type of ["beforeunload", "pagehide"]) for (const f of [...listeners]) f({ type, preventDefault: () => asked++ });
    else await until(() => copies().length && el.children.some((c) => c.attrs.role === "alert" && !c.removed));
    const told = el.children.some((c) => c.attrs.role === "alert" && !c.removed);
    rows = copies(); // what a killed tab leaves behind
    const parted = Object.keys(kept).filter((k) => k.startsWith("ddc-editor-leaving:")).length;
    const sent = !!last("save");
    h.unmount();
    return { asked, told, parted, sent, plain: rows.map((r) => r.plain === true && r.bytes[0] === 9) };
  }));
  const fromLeaving = name === "checks_leave";
  out.push(await run(mount, `${name}_again`, width, async ({ h, ed, posted, el, last }) => {
    if (!fromLeaving) for (const r of rows) globalThis.__rows.set(r.project, r);
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await until(() => dialog(el));
    const box = dialog(el);
    const at = globalThis.__ddc.calls.length;
    if (box) pressIn(box, "restore");
    const loaded = globalThis.__ddc.calls.slice(at).filter((c) => c[0] === "load_model" || c[0] === "load_package").map((c) => c[0]);
    await until(() => last("save"));
    const sent = !!last("save");
    h.unmount();
    return { offered: !!box, loaded, sent };
  }));
  globalThis.localStorage = had;
}
const plainShelf = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
for (const [name, rec, mark] of [
  ["says_later", { at: Date.now() - 60000 }, Date.now() - 50000],
  ["says_nothing_more", { at: Date.now() - 60000, base: "2026-11-15T10:42:00Z" }, 0],
  ["says_newer_draft", { at: Date.now() - 60000, base: "2026-11-14T10:42:00Z" }, 0],
  ["says_first_draft", { at: Date.now() + 9e8, base: null }, 0],
  ["says_published", { at: Date.now() - 60000, base: "2026-11-15T10:42:00Z", parent: "00000000-4a5b-4c6d-8e7f-0a1b2c3d4e5f" }, 0],
  ["same_as_stored", { bytes: new Uint8Array(30) }, 0],
  ["says_missing", null, Date.now() - 50000],
]) {
  out.push(await withLocks([], () => run(mount, name, 1400, async ({ h, posted, el }) => {
    const key = `${PROJECT}#a`;
    Object.defineProperty(globalThis, "localStorage", { configurable: true, writable: true, value: undefined });
    shelf(mark ? { [`ddc-editor-edited:${key}`]: String(mark) } : {});
    if (rec) globalThis.__rows.set(key, seed({ project: key, ...rec }));
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await sleep(40);
    const body = dialog(el)?.kids[1].textContent ?? null;
    const told = el.children.filter((c) => c.attrs.role === "alert" && !c.removed).map((c) => c.textContent);
    const left = copies().length;
    h.unmount();
    if (plainShelf) Object.defineProperty(globalThis, "localStorage", plainShelf);
    else delete globalThis.localStorage;
    return { body, told, left };
  })));
}
// neither the ERP nor this browser takes the edits: the page says so and the browser asks before leaving
out.push(await run(mount, "nowhere", 1400, async ({ h, ed, posted, el, last }) => {
  globalThis.__rows.full = true;
  h.post(open("edit", true, true, "en"));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  await sleep(150);
  let asked = 0;
  for (const f of [...listeners]) f({ type: "beforeunload", preventDefault: () => asked++ });
  const told = el.children.filter((c) => c.attrs.role === "alert" && !c.removed).map((c) => c.textContent);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-16T10:00:00Z", element_count: 3 } });
  await sleep(40);
  let after = 0;
  for (const f of [...listeners]) f({ type: "beforeunload", preventDefault: () => after++ });
  const still = el.children.filter((c) => c.attrs.role === "alert" && !c.removed).length;
  h.unmount();
  return { asked, told, after, still };
}, { __DDC_NOTE_MS: 50 }));

// the browser drops the database write of a page that goes: the copy in local storage is offered,
// and it goes with Discard; a package too big for it makes the browser ask first
for (const [name, max] of [["leave_database_lost", undefined], ["leave_too_big", 10], ["leave_too_slow", 11], ["leave_busy_machine", 1e6]]) {
  const had = globalThis.localStorage;
  const kept = shelf({});
  out.push(await run(mount, name, 1400, async ({ h, ed, posted }) => {
    globalThis.__rows.full = true;
    h.post(open("edit", true, true));
    await answerFiles(h, posted, 0);
    await sleep(30);
    if (name === "leave_too_slow" || name === "leave_busy_machine") { // one copy was built, and it took longer than a page that goes may wait
      ed.rev = 6; ed.change(6);
      await sleep(500);
      globalThis.__DDC_LEAVE_MAX = -1;
      if (name === "leave_too_slow") globalThis.__DDC_QUICK_BYTES = -1; // a big model, not a busy machine
      globalThis.__ddc.calls.length = 0;
    }
    ed.rev = 7; ed.change(7);
    let asked = 0;
    for (const type of ["beforeunload", "pagehide"]) for (const f of [...listeners]) f({ type, preventDefault: () => asked++ });
    const left = Object.keys(kept).filter((k) => k.startsWith("ddc-editor-leaving:")).length;
    const built = globalThis.__ddc.calls.filter((c) => c[0] === "save_package").length;
    h.unmount();
    return { asked, left, built };
  }, { __DDC_PARTING_MAX: max }));
  if (!max) out.push(await run(mount, "leave_offered", 1400, async ({ h, posted, el }) => {
    h.post(open("edit", true, true, "en"));
    await answerFiles(h, posted, 0);
    await sleep(40);
    const box = dialog(el);
    const offered = !!box;
    if (box) pressIn(box, "discard");
    await sleep(40);
    const left = Object.keys(kept).filter((k) => k.startsWith("ddc-editor-leaving:")).length;
    h.unmount();
    return { offered, left };
  }));
  globalThis.localStorage = had;
}

// a host with its own AI settings (open.ai.chat): the panel's envelopes go out as is, replies come back as is
out.push(await run(mount, "erp_chat", 1400, async ({ h, ed, last }) => {
  h.post({ ...open("view", false), ai: { available: true, chat: true, model: "vendor/model-large" } });
  await sleep(5);
  const models = ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "models" }));
  await sleep(5);
  const m = last("ai_request");
  h.post({ bridge: 1, type: "ai_result", request_id: m?.request_id, status: "confirmed", reply: { bridge: "ddc-web-bridge/1", models: ["model-large"] } });
  const modelsReply = JSON.parse(await models);
  const chat = ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "chat", messages: [{ role: "user", parts: [{ type: "text", text: "Hallo" }] }], tools: [] }));
  await sleep(5);
  const c = last("ai_request");
  h.post({ bridge: 1, type: "ai_result", request_id: c?.request_id, status: "failed", reply: { bridge: "ddc-web-bridge/1", error: { kind: "rate_limited", message: "slow down", retry_after_s: 60 } } });
  const chatReply = JSON.parse(await chat);
  h.unmount();
  return { modelsReply, chatReply };
}));

// the ERP's 409 draft_changed: shown once, never retried over the newer draft
out.push(await run(mount, "draft_changed", 1400, async ({ h, ed, posted, el, last }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  ed.rev = 2; ed.change(2);
  for (let t = 0; t < 100 && !last("save"); t++) await sleep(50);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: false, error: { code: "locked", status: 409, message: "The draft was saved elsewhere since this editor loaded it" } });
  await sleep(800);
  const notes = el.children.filter((c) => c.attrs.role === "alert" && !c.removed).length;
  h.unmount();
  return { notes };
}, { __DDC_RETRY_MS: 200 }));

// the three reads of an open are asked at once and answered one after another, all later than the
// 200 ms one read alone is given; then a host that answers none of them
out.push(await run(mount, "slow_reads", 1400, async ({ h, posted }) => {
  h.post(open("edit", true, true));
  const reads = () => posted.filter((m) => m.type === "read_file");
  for (let i = 0; i < 100 && reads().length < 3; i++) await sleep(5);
  const together = reads().length;
  for (const [i, m] of reads().entries()) {
    await sleep([450, 150, 120][i]);
    h.post({ bridge: 1, type: "file", request_id: m.request_id, ok: true, bytes: new Uint8Array(30) });
  }
  await sleep(20);
  h.unmount();
  return { together };
}, { __DDC_REPLY_MS: 200 }));

out.push(await run(mount, "silent_reads", 1400, async ({ h, el }) => {
  h.post(open("edit", true, true));
  await sleep(1200);
  const told = el.children.some((c) => c.attrs.role === "alert" && !c.removed);
  h.unmount();
  return { told };
}, { __DDC_REPLY_MS: 200 }));

out.push(await run(mount, "hosted", 1400, async ({ h, ed, posted }) => {
  h.post({ ...open("edit", false), ui: { title_bar: false } });
  await answerFiles(h, posted, 0);
  ed.undo = true; ed.rev = 2; ed.frame = true; ed.change(2); ed.frame = false;
  await sleep(5);
  h.post({ bridge: 1, type: "command", id: "edit.undo" });
  await sleep(5);
  h.unmount();
  return {};
}));

out.push(await run(mount, "own_bar", 1400, async ({ h, posted }) => {
  h.post(open("edit", false));
  await answerFiles(h, posted, 0);
  h.post({ bridge: 1, type: "command", id: "edit.undo" });
  await sleep(5);
  h.unmount();
  return {};
}));

for (const r of out) delete r.raw;
rmSync(dir, { recursive: true, force: true });
process.stdout.write(JSON.stringify(out) + "\n", () => process.exit(0)); // a worker thread must not keep the process
