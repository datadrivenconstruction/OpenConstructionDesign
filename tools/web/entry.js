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
const NARROW_PX = 900;
// the editor's AI panel speaks this wire to its provider; the ERP answers it with brief_from_text
const AI_WIRE = "ddc-web-bridge/1";
// save errors that another try does not cure
const CALL_PREFIX = "erp-brief-";
const FINAL = new Set(["no_permission", "too_large", "rejected", "integrity", "version"]);

const NOTE_CSS = "position:absolute;inset:auto 16px 16px 16px;padding:12px;background:#fff;color:#222;border:1px solid #c33;font:14px sans-serif";

// Touch: two fingers pinch and pan, a long press opens the context menu (the editor reads these as a
// touchpad pinch, a two-finger scroll and a right click, so the page turns the fingers into those);
// the properties and the remark of the selection are a sheet of the page, not of the canvas.
const LONG_PRESS_PX = 10; // a finger that moves more is a drag, not a press
const longPressMs = () => globalThis.__DDC_LONGPRESS_MS ?? 500;
const TARGET_PX = 44;

const TOUCH_TEXT = {
  ar: { count: "{n} محدد", show: "إظهار الخصائص", hide: "إخفاء الخصائص", close: "إغلاق وإلغاء التحديد", props: "الخصائص", none: "لا توجد خصائص مخزنة لهذا التحديد.", varies: "تختلف", locked: "لا يمكن تعديل هذه الخاصية", remark: "ملاحظة", remarkHint: "اكتب ملاحظة للعناصر المحددة", saveRemark: "حفظ الملاحظة", saved: "تم الحفظ", readOnly: "للقراءة فقط: هذا المشروع مفتوح للعرض." },
  de: { count: "{n} ausgewählt", show: "Eigenschaften zeigen", hide: "Eigenschaften ausblenden", close: "Schließen und Auswahl aufheben", props: "Eigenschaften", none: "Für diese Auswahl sind keine Eigenschaften gespeichert.", varies: "unterschiedlich", locked: "Diese Eigenschaft lässt sich nicht ändern", remark: "Bemerkung", remarkHint: "Bemerkung zu den gewählten Elementen schreiben", saveRemark: "Bemerkung speichern", saved: "Gespeichert", readOnly: "Nur lesen: Dieses Projekt ist zum Ansehen geöffnet." },
  en: { count: "{n} selected", show: "Show properties", hide: "Hide properties", close: "Close and clear the selection", props: "Properties", none: "No properties are stored for this selection.", varies: "varies", locked: "This property cannot be edited", remark: "Remark", remarkHint: "Write a remark for the selected elements", saveRemark: "Save remark", saved: "Saved", readOnly: "Read only: this project is open for viewing." },
  es: { count: "{n} seleccionados", show: "Mostrar propiedades", hide: "Ocultar propiedades", close: "Cerrar y borrar la selección", props: "Propiedades", none: "No hay propiedades guardadas para esta selección.", varies: "varía", locked: "Esta propiedad no se puede editar", remark: "Observación", remarkHint: "Escriba una observación para los elementos seleccionados", saveRemark: "Guardar observación", saved: "Guardado", readOnly: "Solo lectura: este proyecto está abierto para ver." },
  ja: { count: "{n} 件を選択中", show: "プロパティを表示", hide: "プロパティを隠す", close: "閉じて選択を解除", props: "プロパティ", none: "この選択に保存されたプロパティはありません。", varies: "異なる値", locked: "このプロパティは編集できません", remark: "コメント", remarkHint: "選択した要素へのコメントを書く", saveRemark: "コメントを保存", saved: "保存しました", readOnly: "読み取り専用：このプロジェクトは閲覧用に開かれています。" },
  ru: { count: "Выбрано: {n}", show: "Показать свойства", hide: "Скрыть свойства", close: "Закрыть и снять выбор", props: "Свойства", none: "Для этого выбора свойства не сохранены.", varies: "различаются", locked: "Это свойство нельзя изменить", remark: "Замечание", remarkHint: "Напишите замечание к выбранным элементам", saveRemark: "Сохранить замечание", saved: "Сохранено", readOnly: "Только чтение: проект открыт для просмотра." },
};
const touchText = (locale) => TOUCH_TEXT[String(locale || "en").toLowerCase().split(/[-_]/)[0]] || TOUCH_TEXT.en;

/** Fingers on `target` (the editor's wrapper) for the canvas under it. One finger passes through
 * (tap selects, drag draws); a finger held still opens the context menu; two fingers become a
 * pinch and a pan that the editor reads as a touchpad (ctrl + wheel, pixel wheel), and the editor
 * itself sees neither finger. Returns the function that takes the listeners off. */
function attachTouch(target, canvas) {
  const fingers = new Map(); // pointerId -> {x, y}
  let pressed = null; // the single finger that may become a long press: {id, x, y, timer}
  let spent = false; // this touch became a long press or a two-finger gesture: the rest of it is ours
  let last = null; // centroid and spread at the previous move of a gesture

  const make = (Kind, type, init) => {
    const ev = new (globalThis[Kind] || globalThis.MouseEvent)(type, { bubbles: true, cancelable: true, composed: true, ...init });
    ev.ddcTouch = true; // ours: the listeners below let it pass
    return ev;
  };
  const send = (Kind, type, init) => canvas.dispatchEvent(make(Kind, type, init));
  const spread = () => {
    const [a, b] = [...fingers.values()];
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, d: Math.hypot(a.x - b.x, a.y - b.y) || 1 };
  };

  function longPress() {
    const p = pressed;
    pressed = null;
    if (!p || fingers.size !== 1) return;
    spent = true;
    const at = { clientX: p.x, clientY: p.y, screenX: p.x, screenY: p.y };
    // the finger lifts as a tap (selects what is under it), then the secondary button clicks there
    send("PointerEvent", "pointerup", { ...at, pointerId: p.id, pointerType: "touch", isPrimary: true, button: 0, buttons: 0 });
    send("PointerEvent", "pointerdown", { ...at, pointerId: p.id + 1000, pointerType: "mouse", isPrimary: true, button: 2, buttons: 2 });
    send("PointerEvent", "pointerup", { ...at, pointerId: p.id + 1000, pointerType: "mouse", isPrimary: true, button: 2, buttons: 0 });
    send("MouseEvent", "contextmenu", { ...at, button: 2, buttons: 0 });
    globalThis.navigator?.vibrate?.(15);
  }

  const ours = (e) => e.ddcTouch || e.pointerType !== "touch";
  const take = (e) => {
    e.stopImmediatePropagation();
    e.preventDefault?.();
  };

  const down = (e) => {
    if (ours(e)) return;
    fingers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (fingers.size === 1) {
      spent = false;
      clearTimeout(pressed?.timer);
      pressed = { id: e.pointerId, x: e.clientX, y: e.clientY, timer: setTimeout(longPress, longPressMs()) };
      return;
    }
    // a second finger: the first one's press, already with the editor, is called off
    if (fingers.size === 2) {
      clearTimeout(pressed?.timer);
      pressed = null;
      if (!spent) {
        const [id, f] = [...fingers.entries()][0];
        send("PointerEvent", "pointercancel", { pointerId: id, pointerType: "touch", isPrimary: true, clientX: f.x, clientY: f.y });
      }
      spent = true;
      last = spread();
    }
    take(e);
  };
  const move = (e) => {
    if (ours(e) || !fingers.has(e.pointerId)) return;
    const f = fingers.get(e.pointerId);
    f.x = e.clientX;
    f.y = e.clientY;
    if (pressed && Math.hypot(f.x - pressed.x, f.y - pressed.y) > LONG_PRESS_PX) {
      clearTimeout(pressed.timer);
      pressed = null;
    }
    if (!spent) return;
    take(e);
    if (fingers.size !== 2 || !last) return;
    const now = spread();
    const at = { clientX: now.x, clientY: now.y, screenX: now.x, screenY: now.y, deltaMode: 0 };
    // content follows the fingers: a pixel wheel the other way, and a pinch as ctrl + wheel (out is negative)
    if (now.x !== last.x || now.y !== last.y) send("WheelEvent", "wheel", { ...at, deltaX: last.x - now.x, deltaY: last.y - now.y });
    if (now.d !== last.d) send("WheelEvent", "wheel", { ...at, ctrlKey: true, deltaX: 0, deltaY: -200 * Math.log(now.d / last.d) });
    last = now;
  };
  const up = (e) => {
    if (ours(e) || !fingers.has(e.pointerId)) return;
    fingers.delete(e.pointerId);
    clearTimeout(pressed?.timer);
    pressed = null;
    const mine = spent;
    if (fingers.size === 0) {
      spent = false;
      last = null;
    }
    if (mine) take(e);
  };
  // touch events of a gesture would reach the editor's own touch reading as well: not those either
  const touch = (e) => {
    if (!e.ddcTouch && (spent || fingers.size > 1)) take(e);
  };
  const opts = { capture: true, passive: false };
  const on = [["pointerdown", down], ["pointermove", move], ["pointerup", up], ["pointercancel", up], ["touchstart", touch], ["touchmove", touch], ["touchend", touch], ["touchcancel", touch]];
  for (const [t, f] of on) target.addEventListener(t, f, opts);
  return () => {
    clearTimeout(pressed?.timer);
    for (const [t, f] of on) target.removeEventListener(t, f, opts);
  };
}

let wasmReady = null;
let seq = 0;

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

const isRtlLocale = (locale) => ["ar", "he", "fa", "ur"].includes(String(locale || "").toLowerCase().split(/[-_]/)[0]);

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

export async function mount(element, host) {
  const post = (msg, transfer) => host.post({ bridge: BRIDGE, ...msg }, transfer);
  // first message, before the wasm loads: the host may refuse at once
  post({ type: "ready", versions: [BRIDGE], editor: { name: NAME, version: VERSION } });
  wasmReady ??= init({ module_or_path: new URL("./ddc_web_editor_bg.wasm", import.meta.url) });
  await wasmReady;

  const canvas = document.createElement("canvas");
  canvas.id = `ddc-editor-${++seq}`;
  canvas.style.cssText = "display:block;width:100%;height:100%;outline:none;touch-action:none"; // fingers are read by the page, not scrolled
  element.appendChild(canvas);
  const ed = new WebEditor();
  await ed.start(canvas.id, false, false);
  ed.set_view_only(true); // until `open` says edit

  const st = {
    open: null,
    refused: false,
    gone: false,
    loc: "en", // page language and theme, for the touch sheet
    dark: false,
    sheet: null, // the touch sheet: {box, ...} while shown
    sheetOpen: true, // its rows are unfolded
    say: "", // the sheet's last answer (saved, or why a value was refused)
    picked: 0, // how many elements the editor has selected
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

  /** The touch sheet: the selection's properties, one value edited at a time, and a remark. It exists
   * only on small screens and touch devices, where the editor itself is view only; the page writes
   * through `touch_set` and `touch_remark`, which refuse everything else. */
  function drawSheet() {
    const want = st.picked > 0 && !!st.open && !st.refused && !st.broken && smallDevice();
    if (!want) {
      st.sheet?.box.remove();
      st.sheet = null;
      return;
    }
    const t = touchText(st.loc);
    const can = touchMode();
    let data;
    try {
      data = JSON.parse(ed.touch_sheet());
    } catch (e) {
      console.warn("ddc editor: the touch sheet has no rows", e);
      data = { n: st.picked, remark: null, rows: [] };
    }
    if (st.sheet?.focused) return; // never rebuild under the finger that is typing
    st.sheet?.box.remove();
    const dark = st.dark;
    const box = document.createElement("section");
    box.setAttribute("role", "region");
    box.setAttribute("aria-label", t.props);
    box.setAttribute("dir", isRtlLocale(st.loc) ? "rtl" : "ltr");
    box.style.cssText = `position:absolute;inset:auto 0 0 0;max-height:55%;overflow:auto;box-sizing:border-box;padding:8px 16px 16px;background:${dark ? "#262626" : "#fff"};color:${dark ? "#eee" : "#222"};border-top:1px solid ${dark ? "#888" : "#555"};font:16px sans-serif`;
    const sheet = { box, focused: false };
    box.addEventListener("focusin", () => (sheet.focused = true));
    box.addEventListener("focusout", () => (sheet.focused = false));
    const btn = (label, hint, fn) => {
      const b = document.createElement("button");
      b.setAttribute("type", "button");
      b.setAttribute("title", hint);
      b.setAttribute("aria-label", hint);
      b.style.cssText = `min-width:${TARGET_PX}px;min-height:${TARGET_PX}px;padding:6px 14px;font:inherit;cursor:pointer`;
      b.textContent = label;
      b.addEventListener("click", fn);
      return b;
    };
    const head = document.createElement("div");
    head.style.cssText = "display:flex;align-items:center;gap:8px;justify-content:space-between";
    const fold = btn(`${t.count.replace("{n}", String(data.n))} ${st.sheetOpen ? "▾" : "▴"}`, st.sheetOpen ? t.hide : t.show, () => {
      st.sheetOpen = !st.sheetOpen;
      drawSheet();
    });
    fold.setAttribute("aria-expanded", String(st.sheetOpen));
    fold.style.flex = "1";
    fold.style.textAlign = "start";
    head.append(fold, btn("×", t.close, () => {
      ed.select_keys("[]"); // not echoed back: the sheet goes with it
      st.picked = 0;
      drawSheet();
      post({ type: "select", elements: [] });
    }));
    box.appendChild(head);
    const say = document.createElement("div");
    say.setAttribute("role", "status");
    say.setAttribute("aria-live", "polite");
    say.style.cssText = "min-height:20px;font-size:14px";
    say.textContent = st.say;
    const write = (fn, ok) => {
      const why = touchWrite(fn);
      st.say = why || ok;
      say.textContent = st.say;
      return why;
    };
    if (st.sheetOpen) {
      if (!can) {
        const ro = document.createElement("div");
        ro.style.cssText = "font-size:14px;margin:4px 0";
        ro.textContent = t.readOnly;
        box.appendChild(ro);
      }
      const field = (label, el) => {
        const row = document.createElement("label");
        row.style.cssText = "display:flex;flex-direction:column;gap:2px;margin:8px 0";
        const cap = document.createElement("span");
        cap.style.cssText = "font-size:14px;overflow-wrap:anywhere";
        cap.textContent = label;
        row.append(cap, el);
        return row;
      };
      const input = (tag, value) => {
        const el = document.createElement(tag);
        el.style.cssText = `min-height:${TARGET_PX}px;box-sizing:border-box;width:100%;padding:6px 10px;font:16px sans-serif`; // 16 px: no zoom on focus
        el.setAttribute("dir", "auto");
        el.value = value;
        return el;
      };
      if (!data.rows.length) {
        const none = document.createElement("div");
        none.style.cssText = "margin:8px 0";
        none.textContent = t.none;
        box.appendChild(none);
      }
      for (const r of data.rows) {
        const el = input("input", r.value ?? "");
        el.setAttribute("type", "text");
        el.setAttribute("autocomplete", "off");
        if (r.value == null) el.setAttribute("placeholder", t.varies);
        const mine = can && r.editable;
        if (!mine) {
          el.setAttribute("readonly", "");
          el.setAttribute("title", can ? t.locked : t.readOnly);
        }
        el.addEventListener("change", () => {
          if (el.value === (r.value ?? "")) return;
          if (write(() => ed.touch_set(r.key, el.value), t.saved)) el.value = r.value ?? "";
          else {
            r.value = el.value;
            drawSheet();
          }
        });
        box.appendChild(field(r.unit ? `${r.key} (${r.unit})` : r.key, el));
      }
      const note = input("textarea", data.remark ?? "");
      note.style.minHeight = `${2 * TARGET_PX}px`;
      note.setAttribute("placeholder", t.remarkHint);
      if (!can) note.setAttribute("readonly", "");
      box.appendChild(field(t.remark, note));
      if (can) {
        const save = btn(t.saveRemark, t.saveRemark, () => {
          if (!write(() => ed.touch_remark(note.value), t.saved)) {
            data.remark = note.value.trim() || null;
          }
        });
        box.appendChild(save);
      }
    }
    box.appendChild(say);
    element.appendChild(box);
    st.sheet = sheet;
  }

  /** The touch sheet wrote a value or a remark: it is a draft edit like any other. */
  function touchWrite(fn) {
    if (!touchMode()) return touchText(st.loc).readOnly;
    let why = "";
    try {
      why = fn();
    } catch (e) {
      why = String(e?.message ?? e).slice(0, 300);
    }
    if (!why) {
      setDirty(true);
      schedule(Math.max(0, Math.min(AUTOSAVE_MS, st.dirtyAt + longestMs() - Date.now())));
    }
    return why;
  }

  const canWrite = () => !!st.open && !st.refused && !st.broken && st.open.mode === "edit" && !!st.open.permissions?.can_edit;
  const editable = () => canWrite() && !smallDevice(); // the whole editor
  const touchMode = () => canWrite() && smallDevice(); // the touch sheet writes properties and remarks, nothing else does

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
    if (st.gone || !st.dirty || !canWrite()) return;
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
    ed.allow_touch_edit?.(touchMode());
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
        tell("Not saved: the new revision could not be read. The latest edits are only on this screen.");
        return applyMode();
      }
      st.draftId = newId();
    }
    st.open = m;
    ed.set_locale(m.locale || "en");
    ed.set_theme(m.theme === "dark" ? "dark" : "light");
    applyMode();
    schedule(AUTOSAVE_MS);
  }

  async function onOpen(m) {
    if (st.open?.project.id === m.project.id && st.dirty && !st.broken && !st.loading) return keepEdits(m);
    st.opens++;
    st.open = m;
    st.broken = false;
    tell("");
    const gen = (st.loading = st.opens);
    clearTimeout(st.timer);
    ed.set_locale(m.locale || "en");
    ed.set_theme(m.theme === "dark" ? "dark" : "light");
    st.loc = m.locale || "en";
    st.dark = m.theme === "dark";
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
        applyMode();
        drawSheet();
      }
    }
  }

  ed.on_change((rev) => {
    if (st.loading || rev === st.quiet || !editable()) return;
    setDirty(true);
    schedule(Math.max(0, Math.min(AUTOSAVE_MS, st.dirtyAt + longestMs() - Date.now())));
  });
  ed.on_select((json) => {
    const list = JSON.parse(json);
    st.picked = list.length;
    st.say = "";
    drawSheet();
    post({ type: "select", elements: list.slice(0, 5000) });
  });
  const stopTouch = attachTouch(element, canvas);
  // the AI panel's provider: the ERP runs brief_from_text and asks the person; no AI service is called here
  ed.set_ai_host(async (reqText) => {
    const req = JSON.parse(reqText);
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
  const onResize = () => {
    if (st.open && !st.loading) applyMode();
    drawSheet();
  };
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
          st.loc = msg.locale || "en";
          st.dark = msg.theme === "dark";
          drawSheet();
          ed.set_locale(msg.locale || "en");
          ed.set_theme(msg.theme === "dark" ? "dark" : "light");
          break;
        case "select":
          st.picked = ed.select_keys(JSON.stringify((msg.elements || []).map((e) => e.element_key)));
          drawSheet();
          break;
        case "file":
        case "save_result":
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
      window.removeEventListener("resize", onResize);
      stopTouch();
      st.sheet?.box.remove();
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
