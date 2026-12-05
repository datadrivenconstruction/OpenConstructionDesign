// Bundle entry `ddc-editor.js` (manifest ddc-web-editor/1): the ERP imports this module and calls
// mount(element, host); every message both ways is ddc-web-bridge/1 (contract README section 11).
// The page never fetches anything but its own bundle files (start files, then on-demand locale
// catalogs and fonts): models come through `read_file`, drafts go out through `save`, AI through
// `ai_request`; the session token stays with the host.
import init, { WebEditor } from "./ddc_web_editor.js";

const BRIDGE = 1;
const NAME = "design editor (browser)";
const VERSION = "__VERSION__"; // build_bundle.sh writes the workspace version here
const DRAFT_FILE = "draft.ddcrev";
const AUTOSAVE_MS = 1500; // idle time after the last edit
// read when used: the tests shorten them
const retryMs = () => globalThis.__DDC_RETRY_MS ?? 10000;
const replyMs = () => globalThis.__DDC_REPLY_MS ?? 120000; // a save or a file that gets no answer
const longestMs = () => globalThis.__DDC_LONGEST_MS ?? 10000; // steady editing is saved at least this often
const MAX_PACKAGE = 64 * 1024 * 1024;
const ERP_GAP_MS = () => globalThis.__DDC_ERP_GAP_MS ?? 4000; // the ERP prices the draft at most this often
const MAX_ATTACH = 50 * 1024 * 1024; // the editor's own limit for one attachment
const ATTACH_TYPES = ".pdf,.png,.jpg,.jpeg,.dxf,.dwg,.ifc,.xlsx,.xlsm,.csv,.txt,.md,.docx";
const NARROW_PX = 900;
// the editor's AI panel speaks this wire to its provider; the ERP answers it with brief_from_text
const AI_WIRE = "ddc-web-bridge/1";
// save errors that another try does not cure
const CALL_PREFIX = "erp-brief-";
const FINAL = new Set(["no_permission", "too_large", "rejected", "integrity", "version"]);

const NOTE_CSS = "position:absolute;inset:auto 16px 16px 16px;padding:12px;background:#fff;color:#222;border:1px solid #c33;font:14px sans-serif";

let wasmReady = null;
let seq = 0;

const NO_WEBGL2 = "This browser cannot draw the 3D view: WebGL2 is off or not available. Turn on hardware acceleration in the browser settings, update the browser or the graphics driver, or open the project in the desktop editor.";

/** True only when the browser answers that it has no WebGL2 (a stand-in page that cannot tell passes). */
function noWebgl2() {
  try {
    const c = document.createElement("canvas");
    return typeof c.getContext === "function" && !c.getContext("webgl2");
  } catch {
    return false;
  }
}

function bytesOf(b) {
  if (b instanceof Uint8Array) return b;
  if (b instanceof ArrayBuffer) return new Uint8Array(b);
  const raw = atob(b); // a JSON carrier sends base64
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

async function sha256Hex(bytes) {
  const d = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(d)].map((x) => x.toString(16).padStart(2, "0")).join("");
}

function newId() {
  if (crypto.randomUUID) return crypto.randomUUID();
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6] & 0x0f) | 0x40;
  b[8] = (b[8] & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

/** Phones, tablets and narrow windows only look and select (the host decides too; both must agree). */
function smallDevice() {
  const coarse = typeof matchMedia === "function" && !matchMedia("(pointer: fine)").matches;
  return window.innerWidth < NARROW_PX || coarse;
}

function lastUserText(req) {
  for (let i = (req.messages || []).length - 1; i >= 0; i--) {
    const m = req.messages[i];
    if (m.role !== "user") continue;
    const t = (m.parts || []).filter((p) => p.type === "text").map((p) => p.text).join("\n").trim();
    if (t) return t.slice(0, 20000);
  }
  return "";
}

/** The tool result the AI panel sends back after the drafting call this page made, if it is one. */
function draftResult(req) {
  const last = (req.messages || []).at(-1);
  return (last?.parts || []).find((p) => p.type === "tool_result" && String(p.id).startsWith(CALL_PREFIX));
}

/** ai_result -> the AI panel's provider reply. A confirmed brief comes back as the tool call that
 * drafts it (the desktop assistant's path: plan item, preview, Apply); `call` is that call or an error. */
function aiReply(m, call, tools) {
  const n = (m.confirmed || []).length;
  switch (m.status) {
    case "confirmed": {
      const said = `The ERP saved ${n} confirmed brief value(s) as brief version ${m.brief_version ?? "?"}.`;
      if (call?.name && tools.has(call.name)) {
        const id = `${CALL_PREFIX}${m.brief_version ?? 0}-${Date.now()}`;
        return { bridge: AI_WIRE, text: `${said} Drafting it for review.`, tool_calls: [{ id, name: call.name, args: call.args }], finish: "tool_calls" };
      }
      const why = call?.error ? ` It was not drafted: ${call.error}` : "";
      return { bridge: AI_WIRE, text: said + why, tool_calls: [], finish: "stop" };
    }
    case "declined":
      return { bridge: AI_WIRE, text: "No value was confirmed in the ERP; the brief is unchanged.", tool_calls: [], finish: "stop" };
    case "unavailable":
      return { bridge: AI_WIRE, error: { kind: "blocked", message: "No AI is set up for this project in the ERP." } };
    default:
      return { bridge: AI_WIRE, error: { kind: "network", message: m.error?.message || "the ERP could not run the request" } };
  }
}

const MAX_REQUEST = 2 * 1024 * 1024; // the contract's limit for the envelope sent to the ERP

/** What the ERP answers for a chat or models request -> the AI panel's provider reply. The host's own
 * reply (`ai_result.reply`) goes through as it is: tool calls, usage, and its `auth` or `rate_limited` errors. */
function hostReply(r) {
  if (r?.reply && typeof r.reply === "object") return r.reply;
  if (r?.status === "unavailable") return aiReply({ status: "unavailable" });
  const code = r?.error?.code;
  const kind = code === "no_permission" ? "auth" : code === "too_large" ? "blocked" : "network";
  return { bridge: AI_WIRE, error: { kind, message: r?.error?.message || "the ERP could not run the request" } };
}

export async function mount(element, host) {
  const post = (msg, transfer) => host.post({ bridge: BRIDGE, ...msg }, transfer);
  // first message, before the wasm loads: the host may refuse at once
  post({ type: "ready", versions: [BRIDGE], editor: { name: NAME, version: VERSION } });
  if (noWebgl2()) {
    const note = document.createElement("div");
    note.setAttribute("role", "alert");
    note.style.cssText = NOTE_CSS;
    note.textContent = NO_WEBGL2;
    element.appendChild(note);
    throw new Error(NO_WEBGL2);
  }
  wasmReady ??= init({ module_or_path: new URL("./ddc_web_editor_bg.wasm", import.meta.url) });
  await wasmReady;

  const canvas = document.createElement("canvas");
  canvas.id = `ddc-editor-${++seq}`;
  canvas.style.cssText = "display:block;width:100%;height:100%;outline:none";
  element.appendChild(canvas);
  const ed = new WebEditor();
  await ed.start(canvas.id, false, false);
  ed.set_view_only(true); // until `open` says edit

  const st = {
    open: null,
    refused: false,
    gone: false,
    loading: 0, // generation of the model load in progress; edits during a load are not the person's
    dirty: false,
    dirtyAt: 0,
    broken: false, // the model was not loaded: nothing may be saved over the stored one
    opens: 0, // every `open`; a slower earlier one gives way
    quiet: -1, // revision the editor itself made (keys minted by a package): not an edit
    draftId: null,
    saving: false,
    timer: 0,
    req: 0,
    waiting: new Map(), // request_id -> resolve
    stored: false, // the ERP holds the draft with st.draftId (opened with it, or saved)
    chatUsed: false, // the person has used the chat: only then does a save ask the ERP for the estimate
    erpWant: new Set(), // topics to ask for at the next erp_query
    erpTimer: 0,
    erpLast: 0,
  };

  const ask = (msg, transfer, limit = 0) =>
    new Promise((resolve) => {
      const request_id = `r${++st.req}`;
      const late = limit && setTimeout(() => {
        if (st.waiting.delete(request_id)) resolve({ ok: false, error: { code: "network", message: "the ERP did not answer" } });
      }, limit);
      st.waiting.set(request_id, (r) => {
        clearTimeout(late);
        resolve(r);
      });
      post({ ...msg, request_id }, transfer);
    });

  /** One line over the canvas; empty text takes it away. */
  function tell(text) {
    st.alert?.remove();
    st.alert = null;
    if (!text) return;
    const note = document.createElement("div");
    note.setAttribute("role", "alert");
    note.style.cssText = NOTE_CSS;
    note.textContent = text;
    element.appendChild(note);
    st.alert = note;
  }

  const editable = () => !!st.open && !st.refused && !st.broken && st.open.mode === "edit" && !!st.open.permissions?.can_edit && !smallDevice();

  // locale catalogs and script fonts come from this bundle when the language needs them; each is
  // checked against the bundle's manifest. A file that does not arrive leaves English / Latin faces.
  const manifest = fetch(new URL("./manifest.json", import.meta.url), { credentials: "omit" })
    .then((r) => (r.ok ? r.json() : null))
    .catch(() => null);
  async function loadAsset(path) {
    const f = (await manifest)?.files?.find((x) => x.path === path && x.load === "on_demand");
    if (!f) return;
    try {
      const r = await fetch(new URL(`./${path}`, import.meta.url), { credentials: "omit" });
      if (!r.ok) return;
      const bytes = new Uint8Array(await r.arrayBuffer());
      if (st.gone || bytes.length !== f.bytes || (await sha256Hex(bytes)) !== f.sha256) return;
      ed.add_asset(path, bytes);
    } catch {
      // offline or unmounted: the fallback stays
    }
  }
  ed.on_assets((json) => JSON.parse(json).forEach(loadAsset));

  function setDirty(on) {
    if (st.dirty === on) return;
    st.dirty = on;
    st.dirtyAt = on ? Date.now() : 0;
    post({ type: "dirty", dirty: on });
  }

  function schedule(ms) {
    clearTimeout(st.timer);
    st.timer = setTimeout(save, ms);
  }

  async function save() {
    if (st.gone || !st.dirty || !editable()) return;
    if (st.saving) return schedule(AUTOSAVE_MS);
    st.saving = true;
    try {
      const o = st.open;
      const id = st.draftId;
      const rev = ed.revision();
      let pkg;
      try {
        pkg = ed.save_package(o.project.id, o.project.name || "draft", id, o.brief?.depth_level ?? undefined);
      } catch (e) {
        console.error("ddc editor: the draft package was not built", e);
        tell(`Not saved: ${String(e?.message ?? e).slice(0, 300)}`);
        return;
      }
      st.quiet = ed.revision();
      if (pkg.length > MAX_PACKAGE) {
        console.error(`ddc editor: draft of ${pkg.length} bytes is over the 64 MiB limit`);
        tell("Not saved: the draft is over 64 MiB.");
        return;
      }
      const package_sha256 = await sha256Hex(pkg);
      const r = await ask({ type: "save", package: pkg, package_bytes: pkg.length, package_sha256 }, [pkg.buffer], replyMs());
      if (st.gone) return;
      if (r.ok) {
        tell("");
        ed.mark_saved?.();
        st.stored = true;
        if (st.chatUsed) queueErp(["estimate", "rules", "revision"]);
        // the project may have been opened on a new revision meanwhile: its draft keeps its own id
        if (r.draft?.revision_id && st.draftId === id) st.draftId = r.draft.revision_id;
        // an edit while the save was out keeps it dirty and saves again
        if (ed.revision() === rev || ed.revision() === st.quiet) setDirty(false);
        else {
          st.dirtyAt = Date.now();
          schedule(AUTOSAVE_MS);
        }
      } else if (!FINAL.has(r.error?.code)) {
        schedule(retryMs());
      } else {
        console.error("ddc editor: the ERP refused the draft", r.error);
        tell(`Not saved: ${String(r.error?.message || r.error?.code).slice(0, 300)}`);
      }
    } finally {
      st.saving = false;
    }
  }

  async function readFile(path) {
    const r = await ask({ type: "read_file", path }, undefined, replyMs());
    if (!r.ok) throw new Error(`${path}: ${r.error?.message || r.error?.code || "not read"}`);
    return bytesOf(r.bytes);
  }

  function applyMode() {
    const view = !editable();
    if (view !== ed.view_only()) ed.set_view_only(view); // switching clears the selection
  }

  /** Open again while edits wait to be saved: the model stays. After a revision made from this very
   * draft they become the next draft on it; on another person's revision they keep their old parent,
   * so the ERP refuses the revision instead of one side overwriting the other. */
  async function keepEdits(m) {
    const gen = ++st.opens;
    const tip = m.revision;
    if (tip && tip.revision_id === st.draftId) {
      clearTimeout(st.timer);
      try {
        const rows = tip.files?.find((f) => f.role === "elements");
        const source = tip.files?.find((f) => f.role === "source");
        const file = rows || source;
        if (!file) throw new Error("the revision has no rows and no model");
        const bytes = await readFile(file.path);
        if (st.gone || gen !== st.opens) return;
        if (rows) ed.set_parent_rows(tip.revision_id, bytes);
        else ed.set_parent_model(tip.revision_id, bytes);
      } catch (e) {
        if (st.gone || gen !== st.opens) return;
        console.error("ddc editor: the new revision was not read", e);
        st.broken = true;
        st.open = m;
        showAi(m);
        tell("Not saved: the new revision could not be read. The latest edits are only on this screen.");
        return applyMode();
      }
      st.draftId = newId();
      st.stored = false;
    }
    st.open = m;
    showAi(m);
    ed.set_locale(m.locale || "en");
    ed.set_theme(m.theme === "dark" ? "dark" : "light");
    applyMode();
    schedule(AUTOSAVE_MS);
  }

  /** The chat names the ERP's model, or offers the way to set the AI up there (no key, only a name). */
  const showAi = (m) => {
    ed.set_ai_info(!!m.ai?.available, m.ai?.chat === true, String(m.ai?.model || ""));
    ed.set_erp(JSON.stringify(m.erp || {}));
  };
  ed.on_ai_setup(() => post({ type: "ai_setup" }));

  // what the ERP holds about the project (estimate, rule findings, revision status): asked for after
  // a save once the chat is in use, at most every ERP_GAP_MS; the AI reads it, the chat shows it
  const offered = () => (st.open?.erp?.read || []).filter((t) => t === "estimate" || t === "rules" || t === "revision");
  function queueErp(topics) {
    for (const t of topics) st.erpWant.add(t);
    if (st.erpTimer || st.gone) return;
    st.erpTimer = setTimeout(runErp, Math.max(0, st.erpLast + ERP_GAP_MS() - Date.now()));
  }
  async function runErp() {
    st.erpTimer = 0;
    const open = st.open;
    const topics = offered().filter((t) => st.erpWant.has(t));
    st.erpWant.clear();
    if (st.gone || !open || !topics.length) return;
    st.erpLast = Date.now();
    const msg = { type: "erp_query", topics };
    if (st.stored && st.draftId) msg.draft_revision_id = st.draftId;
    const r = await ask(msg, undefined, replyMs());
    // an answer for another project, or a failed one, tells nothing
    if (st.gone || st.open?.project.id !== open.project.id || !r.ok) return;
    ed.set_erp_state(JSON.stringify({ estimate: r.estimate, rules: r.rules, revision: r.revision }));
  }

  /** Save what waits, so the ERP sees the same model the person does. */
  async function flush() {
    for (let i = 0; i < 4 && st.dirty && editable() && !st.gone; i++) {
      clearTimeout(st.timer);
      if (st.saving) await new Promise((r) => setTimeout(r, 50));
      else await save();
    }
    return !st.dirty;
  }
  ed.on_revision(async () => {
    if (!(await flush())) return tell("The draft is not saved yet, so no revision was started. Try again in a moment.");
    const msg = { type: "create_revision" };
    if (st.stored && st.draftId) msg.draft_revision_id = st.draftId;
    post(msg);
  });

  // the browser has no file dialog: the chat's Attach opens the page's own and hands the bytes over
  ed.on_attach(() => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.accept = ATTACH_TYPES;
    input.onchange = async () => {
      for (const f of [...(input.files || [])]) {
        if (st.gone) return;
        if (f.size > MAX_ATTACH) {
          tell(`${String(f.name).slice(0, 80)} is over 50 MB and was not attached.`);
          continue;
        }
        try {
          ed.attach_file(String(f.name), new Uint8Array(await f.arrayBuffer()));
        } catch (e) {
          console.error("ddc editor: the file was not read", e);
        }
      }
    };
    input.click();
  });

  async function onOpen(m) {
    if (st.open?.project.id === m.project.id && st.dirty && !st.broken && !st.loading) return keepEdits(m);
    if (st.open?.project.id !== m.project.id) {
      ed.clear_erp_state();
      st.chatUsed = false;
    }
    st.opens++;
    st.open = m;
    showAi(m);
    st.broken = false;
    tell("");
    const gen = (st.loading = st.opens);
    clearTimeout(st.timer);
    ed.set_locale(m.locale || "en");
    ed.set_theme(m.theme === "dark" ? "dark" : "light");
    ed.set_view_only(true);
    try {
      const tip = m.revision;
      const source = tip?.files?.find((f) => f.role === "source") || tip?.files?.find((f) => f.path.endsWith(".ddc"));
      const tipModel = source ? await readFile(source.path) : null;
      if (gen !== st.loading || st.gone) return;
      // the draft diffs against the chain tip, and the selection carries its classes and types (view
      // mode too): rows from its elements.parquet (zstd or snappy), else from its model (no parquet, or
      // an unreadable one)
      ed.clear_parent();
      const rows = tip?.files?.find((f) => f.role === "elements") || tip?.files?.find((f) => f.path === "elements.parquet");
      let rowsRead = false;
      if (tip && rows) {
        try {
          const parquet = await readFile(rows.path);
          if (gen !== st.loading || st.gone) return;
          ed.set_parent_rows(tip.revision_id, parquet);
          rowsRead = true;
        } catch (e) {
          console.warn(`ddc editor: ${rows.path} not read, the tip model gives the rows`, e);
        }
      }
      if (tip && tipModel && !rowsRead) {
        try {
          ed.set_parent_model(tip.revision_id, tipModel);
        } catch (e) {
          console.error("ddc editor: the tip rows were not read", e);
        }
      }
      if (m.draft) {
        const pkg = await readFile(DRAFT_FILE);
        if (gen !== st.loading || st.gone) return;
        ed.load_package(pkg);
        st.draftId = m.draft.revision_id;
      } else {
        if (tipModel) ed.load_model(tipModel);
        st.draftId = newId();
      }
      // a load resets the project: its name comes back with every open, also after a reload
      ed.set_project_name(m.project.name || "");
    } catch (e) {
      console.error("ddc editor: the model was not loaded", e);
      if (gen === st.loading && !st.gone) {
        st.broken = true;
        tell("The model was not loaded, so editing is off and the stored draft is untouched. Reload the page.");
      }
    } finally {
      if (gen === st.loading && !st.gone) {
        st.quiet = ed.revision();
        st.loading = 0;
        st.dirty = false;
        st.stored = !!m.draft && !st.broken;
        applyMode();
        // the first estimate: what the model is worth before the chat changes it
        if (!st.broken) queueErp(["estimate", "rules", "revision"]);
      }
    }
  }

  ed.on_change((rev) => {
    if (st.loading || rev === st.quiet || !editable()) return;
    setDirty(true);
    schedule(Math.max(0, Math.min(AUTOSAVE_MS, st.dirtyAt + longestMs() - Date.now())));
  });
  ed.on_select((json) => post({ type: "select", elements: JSON.parse(json).slice(0, 5000) }));
  // the AI panel's provider: the ERP runs brief_from_text and asks the person; no AI service is called here
  ed.set_ai_host(async (reqText) => {
    const req = JSON.parse(reqText);
    // an ERP that runs chat requests itself (open.ai.chat): the whole envelope goes there, tools included
    if (st.open?.ai?.chat === true) {
      if (!st.open.ai.available) return JSON.stringify(aiReply({ status: "unavailable" }));
      if (req.op === "models") return JSON.stringify(hostReply(await ask({ type: "ai_request", action: "models" }, undefined, replyMs())));
      if (req.op === "chat") {
        st.chatUsed = true;
        if (JSON.stringify(req).length > MAX_REQUEST) {
          return JSON.stringify({ bridge: AI_WIRE, error: { kind: "blocked", message: "The conversation is too long for the ERP: start a new one." } });
        }
        return JSON.stringify(hostReply(await ask({ type: "ai_request", action: "chat", request: req }, undefined, replyMs())));
      }
    }
    if (req.op === "models") return JSON.stringify({ bridge: AI_WIRE, models: ["erp"] });
    const done = draftResult(req);
    if (done) {
      const text = done.is_error ? `The brief was not drafted: ${String(done.content).slice(0, 500)}` : "Drafted from the ERP brief: check the preview, then press Apply.";
      return JSON.stringify({ bridge: AI_WIRE, text, tool_calls: [], finish: "stop" });
    }
    if (!st.open?.ai?.available) return JSON.stringify(aiReply({ status: "unavailable" }));
    const text = lastUserText(req);
    if (!text) return JSON.stringify({ bridge: AI_WIRE, error: { kind: "blocked", message: "Describe the building in words: the ERP turns the text into brief values." } });
    const r = await ask({ type: "ai_request", action: "brief_from_text", text });
    let call = null;
    if (r.status === "confirmed" && r.brief && !st.gone) {
      try {
        call = JSON.parse(ed.brief_tool_call(JSON.stringify(r.brief)));
      } catch (e) {
        call = { error: String(e).slice(0, 300) };
      }
    }
    return JSON.stringify(aiReply(r, call, new Set((req.tools || []).map((t) => t.name))));
  });
  const onResize = () => st.open && !st.loading && applyMode();
  window.addEventListener("resize", onResize);

  function refuse(supported) {
    st.refused = true;
    ed.set_view_only(true);
    const note = document.createElement("div");
    note.setAttribute("role", "alert");
    note.style.cssText = NOTE_CSS;
    note.textContent = `This browser editor speaks bridge ${BRIDGE}, the ERP ${(supported || []).join(", ") || "none"}: open the project in the desktop editor.`;
    element.appendChild(note);
    st.note = note;
  }

  return {
    post(msg) {
      if (!msg || msg.bridge !== BRIDGE || st.gone) return;
      if (st.refused) return;
      switch (msg.type) {
        case "open":
          onOpen(msg);
          break;
        case "refused":
          refuse(msg.supported);
          break;
        case "settings":
          ed.set_locale(msg.locale || "en");
          ed.set_theme(msg.theme === "dark" ? "dark" : "light");
          break;
        case "select":
          ed.select_keys(JSON.stringify((msg.elements || []).map((e) => e.element_key)));
          break;
        case "file":
        case "save_result":
        case "erp_result":
        case "ai_result": {
          const resolve = st.waiting.get(msg.request_id);
          st.waiting.delete(msg.request_id);
          resolve?.(msg);
          break;
        }
        default:
          break;
      }
    },
    unmount() {
      st.gone = true;
      clearTimeout(st.timer);
      clearTimeout(st.erpTimer);
      window.removeEventListener("resize", onResize);
      for (const resolve of st.waiting.values()) resolve({ ok: false, status: "failed", error: { code: "other", message: "unmounted" } });
      st.waiting.clear();
      ed.destroy();
      ed.free();
      canvas.remove();
      st.note?.remove();
      tell("");
    },
  };
}
