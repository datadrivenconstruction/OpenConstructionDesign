// Drives tools/web/entry.js with a stand-in wasm module and page, prints what it posted and called
// as JSON (binary fields as "<n bytes>"). Run by tools/test_web_entry.py: node entry_harness.mjs <entry.js>
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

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
  save_package(pid, name, draft, depth) { this.#c("save_package", pid, draft ?? null); if (this.noPackage) throw new Error("qa: 1 check finding"); return new Uint8Array(100).fill(7); }
  set_locale(l) { this.#c("set_locale", l); }
  set_project_name(n) { this.#c("set_project_name", n); }
  set_theme(t) { this.#c("set_theme", t); }
  select_keys(j) { this.#c("select_keys", j); return 1; }
  on_change(cb) { this.change = cb; }
  on_select(cb) { this.select = cb; }
  set_ai_host(cb) { this.ai = cb; }
  set_ai_info(available, chat, model) { this.#c("set_ai_info", available, chat, model); }
  on_ai_setup(cb) { this.setup = cb; }
  set_erp(j) { this.#c("set_erp", j); }
  set_erp_state(j) { this.#c("set_erp_state", j); }
  clear_erp_state() { this.#c("clear_erp_state"); }
  on_revision(cb) { this.revisionPress = cb; }
  on_attach(cb) { this.attachAsk = cb; }
  attach_file(n, b) { this.#c("attach_file", n, b.length); }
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
  globalThis.document = {
    createElement: (tag) => {
      const e = { tag, style: {}, attrs: {}, setAttribute(k, v) { this.attrs[k] = v; }, remove() { this.removed = true; }, click() { this.clicked = true; } };
      if (tag === "input") (globalThis.__ddc.inputs ??= []).push(e);
      return e;
    },
  };
}

function element() {
  return { children: [], appendChild(c) { this.children.push(c); } };
}

function plain(m) {
  const out = {};
  for (const [k, v] of Object.entries(m)) out[k] = v instanceof Uint8Array || v instanceof ArrayBuffer ? `<${v.byteLength} bytes>` : v;
  return out;
}

async function run(mount, name, width, script, times = {}) {
  page(width);
  for (const k of ["__DDC_REPLY_MS", "__DDC_RETRY_MS", "__DDC_LONGEST_MS", "__DDC_ERP_GAP_MS"]) globalThis[k] = times[k];
  globalThis.__ddc = { calls: [] };
  const posted = [];
  const el = element();
  const host = { post: (m) => posted.push(m) };
  const h = await mount(el, host);
  const ed = globalThis.__ddc.ed;
  const extra = await script({ h, ed, posted, el, last: (t) => posted.filter((m) => m.type === t).at(-1) });
  return { name, posted: posted.map(plain), raw: posted, calls: globalThis.__ddc.calls, el: el.children.map((c) => ({ tag: c.tag, removed: !!c.removed, role: c.attrs.role || null })), listeners: listeners.size, ...extra };
}

const TIP = "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f";
const DRAFT = "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13";
const open = (mode, draft, rows = false, ai = { available: true }) => ({
  bridge: 1, type: "open", project: { id: "746402cb-14a8-430c-b3b9-9c6908fa75d7", name: "Wohnhaus" },
  brief: null, brief_version: null,
  revision: { revision_id: TIP, number: 2, status: "published", files: [
    { path: "model.ddc", role: "source", url: "/api/x/model.ddc", bytes: 10 },
    { path: "geometry.glb", role: "geometry", url: "/api/x/geometry.glb", bytes: 20 },
    ...(rows ? [{ path: "elements.parquet", role: "elements", url: "/api/x/elements.parquet", bytes: 40 }] : [])] },
  draft: draft ? { revision_id: DRAFT, parent_revision_id: TIP, updated_at: "2026-11-15T10:42:00Z", element_count: 3 } : null,
  mode, locale: "de", theme: "light", permissions: { can_edit: mode === "edit", can_accept: false }, ai,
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
const noGl = process.argv[3] === "nogl";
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
if (noGl) {
  // a browser that answers "no" to webgl2: the person gets the note, the wasm is never loaded
  page(1400);
  document.createElement = (tag) => ({ tag, style: {}, attrs: {}, getContext: () => null, setAttribute(k, v) { this.attrs[k] = v; } });
  globalThis.__ddc = { calls: [] };
  const el = element();
  let error = null;
  try { await mount(el, { post: () => {} }); } catch (e) { error = String(e.message); }
  const notes = el.children.filter((c) => c.attrs.role === "alert").map((c) => c.textContent);
  console.log(JSON.stringify({ error, notes, calls: globalThis.__ddc.calls }));
  rmSync(dir, { recursive: true, force: true });
  process.exit(0);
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

// an ERP that runs chat requests itself (open.ai.chat): the envelope goes there whole, its answer comes back as it is
out.push(await run(mount, "chat_erp", 1400, async ({ h, ed, posted, last }) => {
  h.post(open("edit", false, false, { available: true, chat: true, model: "vendor/model-x" }));
  await answerFiles(h, posted, 0);
  const user = [{ role: "user", parts: [{ type: "text", text: "Build a canopy 6 by 6 m on 4 posts" }] }];
  const tools = [{ name: "author_scene", description: "d", schema: { type: "object" } }];
  const envelope = { bridge: "ddc-web-bridge/1", op: "chat", messages: user, tools, max_output_tokens: 4000 };
  const before = posted.length;
  const pending = ed.ai(JSON.stringify(envelope));
  await sleep(5);
  const ask = last("ai_request");
  const sent = posted.length - before;
  const toolReply = { bridge: "ddc-web-bridge/1", text: "Adding posts.", tool_calls: [{ id: "c1", name: "author_scene", args: { a: 1 } }], usage: { input_tokens: 10, output_tokens: 5 }, finish: "tool_calls" };
  h.post({ bridge: 1, type: "ai_result", request_id: ask?.request_id, status: "confirmed", reply: toolReply });
  const reply = JSON.parse(await pending);
  // the provider's refusal comes back with its own kind, not as a network failure
  const bad = ed.ai(JSON.stringify(envelope));
  await sleep(5);
  const authAsk = last("ai_request");
  h.post({ bridge: 1, type: "ai_result", request_id: authAsk?.request_id, status: "confirmed", reply: { bridge: "ddc-web-bridge/1", error: { kind: "auth", message: "the key was refused" } } });
  const auth = JSON.parse(await bad);
  const models = ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "models" }));
  await sleep(5);
  const mAsk = last("ai_request");
  h.post({ bridge: 1, type: "ai_result", request_id: mAsk?.request_id, status: "confirmed", reply: { bridge: "ddc-web-bridge/1", models: ["vendor/model-x"] } });
  const modelList = JSON.parse(await models);
  // the ERP itself failed: a network error with its words
  const failing = ed.ai(JSON.stringify(envelope));
  await sleep(5);
  h.post({ bridge: 1, type: "ai_result", request_id: last("ai_request")?.request_id, status: "failed", error: { code: "other", message: "the ERP is down" } });
  const failed = JSON.parse(await failing);
  // an envelope over 2 MB is not sent
  const huge = JSON.parse(await ed.ai(JSON.stringify({ ...envelope, messages: [{ role: "user", parts: [{ type: "text", text: "x".repeat(2 * 1024 * 1024 + 10) }] }] })));
  const asks = posted.filter((m) => m.type === "ai_request");
  ed.setup();
  h.unmount();
  return { ask, sent, envelope, reply, toolReply, auth, modelList, failed, huge, actions: asks.map((m) => m.action) };
}));

// an ERP that answers erp_query: the estimate follows the saved draft once the chat is used, a revision is made from a saved draft,
// attachments come from the page's own file input
out.push(await run(mount, "erp_g2", 1400, async ({ h, ed, posted, last }) => {
  const erp = { read: ["estimate", "rules", "revision"], create_revision: true };
  h.post({ ...open("edit", true, true, { available: true, chat: true }), erp });
  await answerFiles(h, posted, 0);
  await sleep(30);
  const queries = () => posted.filter((m) => m.type === "erp_query");
  const first = queries()[0];
  const answer = (q, total) => h.post({ bridge: 1, type: "erp_result", request_id: q.request_id, ok: true, estimate: { currency: "EUR", total, positions: [] }, rules: [], revision: { number: 2, status: "accepted" } });
  answer(first, 1000);
  await sleep(10);
  // an edit before the chat is used does not ask the ERP again
  ed.rev = 2; ed.change(2);
  await sleep(1700);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-15T10:42:00Z", element_count: 3 } });
  await sleep(30);
  const beforeChat = queries().length;
  // the chat is used: the next saved change is priced
  const pending = ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "chat", messages: [{ role: "user", parts: [{ type: "text", text: "add a wall" }] }], tools: [] }));
  await sleep(5);
  h.post({ bridge: 1, type: "ai_result", request_id: last("ai_request")?.request_id, status: "confirmed", reply: { bridge: "ddc-web-bridge/1", text: "ok", tool_calls: [], finish: "stop" } });
  await pending;
  ed.rev = 3; ed.change(3);
  await sleep(1700);
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-15T10:42:00Z", element_count: 4 } });
  await sleep(30);
  const afterChat = queries();
  answer(afterChat.at(-1), 1300);
  await sleep(10);
  // a revision is started from a saved draft: an edit still waiting is saved first
  ed.rev = 4; ed.change(4);
  const press = ed.revisionPress();
  await sleep(20);
  const savedFirst = posted.filter((m) => m.type === "save").length;
  h.post({ bridge: 1, type: "save_result", request_id: last("save")?.request_id, ok: true, draft: { revision_id: DRAFT, updated_at: "2026-11-15T10:43:00Z", element_count: 5 } });
  await press;
  const revisions = posted.filter((m) => m.type === "create_revision");
  const orderOk = posted.lastIndexOf(last("create_revision")) > posted.lastIndexOf(last("save"));
  // Attach: the page's own file input; a file over the limit is refused with a word
  ed.attachAsk();
  const input = globalThis.__ddc.inputs.at(-1);
  input.files = [
    { name: "plan.pdf", size: 5, arrayBuffer: async () => new ArrayBuffer(5) },
    { name: "huge.ifc", size: 60 * 1024 * 1024, arrayBuffer: async () => { throw new Error("must not be read"); } },
  ];
  await input.onchange();
  // another project: what the last one told is gone
  h.post({ ...open("edit", false), project: { id: "00000000-0000-4000-8000-000000000001", name: "Other" }, erp });
  await sleep(30);
  h.unmount();
  return { beforeChat, afterChat: afterChat.length, firstQuery: first, lastQuery: afterChat.at(-1), savedFirst, revisions, orderOk, clicked: !!input.clicked, accept: input.accept };
}, { __DDC_ERP_GAP_MS: 0 }));

// an older ERP sends no erp: nothing is asked, nothing is offered
out.push(await run(mount, "erp_none", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", true, true));
  await answerFiles(h, posted, 0);
  await sleep(30);
  h.unmount();
  return { queries: posted.filter((m) => m.type === "erp_query").length };
}, { __DDC_ERP_GAP_MS: 0 }));

// the ERP has no AI yet: nothing is sent, the chat says so and offers the setup
out.push(await run(mount, "chat_none", 1400, async ({ h, ed, posted }) => {
  h.post(open("edit", false, false, { available: false, chat: true }));
  await answerFiles(h, posted, 0);
  const reply = JSON.parse(await ed.ai(JSON.stringify({ bridge: "ddc-web-bridge/1", op: "chat", messages: [{ role: "user", parts: [{ type: "text", text: "hi" }] }], tools: [] })));
  ed.setup();
  const setups = posted.filter((m) => m.type === "ai_setup").length;
  const asks = posted.filter((m) => m.type === "ai_request").length;
  h.unmount();
  return { reply, setups, asks };
}));

for (const r of out) delete r.raw;
rmSync(dir, { recursive: true, force: true });
console.log(JSON.stringify(out));
