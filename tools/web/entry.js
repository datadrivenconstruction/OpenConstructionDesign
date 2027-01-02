// Bundle entry `ddc-editor.js` (manifest ddc-web-editor/1): the ERP imports this module and calls
// mount(element, host); every message both ways is ddc-web-bridge/1 (contract README section 11).
// The page never fetches anything but its own bundle files (start files, then on-demand locale
// catalogs and fonts): models come through `read_file`, drafts go out through `save`, AI through
// `ai_request`; the session token stays with the host.
import init, { WebEditor } from "./ddc_web_editor.js";
import { attachTouch, lookOnly, lookOnlyNote } from "./device.js";

const BRIDGE = 1;
const NAME = "design editor (browser)";
const VERSION = "__VERSION__"; // build_bundle.sh writes the workspace version here
const DRAFT_FILE = "draft.ddcrev";
const AUTOSAVE_MS = 1500; // idle time after the last edit
// read when used: the tests shorten them
const retryMs = () => globalThis.__DDC_RETRY_MS ?? 10000;
const erpGapMs = () => globalThis.__DDC_ERP_GAP_MS ?? 4000; // the ERP prices the draft at most this often
const replyMs = () => globalThis.__DDC_REPLY_MS ?? 120000; // a save or a file that gets no answer
const longestMs = () => globalThis.__DDC_LONGEST_MS ?? 10000; // steady editing is saved at least this often
const MAX_PACKAGE = 64 * 1024 * 1024;
// the editor's AI panel speaks this wire to its provider; a host with open.ai.chat answers it as is
// (ai_request chat/models), an older host only through brief_from_text
const AI_WIRE = "ddc-web-bridge/1";
const MAX_AI_REQUEST = 2 * 1024 * 1024;
// save errors that another try does not cure
const CALL_PREFIX = "erp-brief-";
const FINAL = new Set(["no_permission", "too_large", "rejected", "integrity", "version"]);
// the ERP's 409 draft_changed (bridge code "locked"): the stored draft moved on, another try overwrites nothing
const draftChanged = (e) => e?.code === "locked" && /draft_changed|saved elsewhere/i.test(String(e?.message || ""));

// local copy of unsaved work in this browser (IndexedDB): one record per project and tab, written soon
// after each edit and dropped when the ERP has it. Its key is "<project>#<tab>"; editors up to 2.1.1
// wrote "<project>" alone, still read here. A record of another layout or an older one is ignored.
const SNAP_DB = "ddc-editor-autosave";
const SNAP_STORE = "snapshots";
const SNAP_VERSION = 1;
const SNAP_MAX_AGE_MS = 30 * 24 * 3600 * 1000;
const COPY_MS = 300; // idle time after an edit before its local copy
const QUICK_MS = 50; // a package that takes longer to build waits for the pause a save waits for
const leaveMax = () => globalThis.__DDC_LEAVE_MAX ?? 1000; // a package slower than this to build does not hold up a page that goes
const quickBytes = () => globalThis.__DDC_QUICK_BYTES ?? 1024 * 1024; // a loaded model above this counts as slow until one build has shown
const COPY_SHARE = 10; // building copies takes at most this fraction (1/n) of the time
const noteAfterMs = () => globalThis.__DDC_NOTE_MS ?? 5000; // neither the ERP nor this browser has the edits for this long: say so
const LOOK_AGAIN_MS = 3000;
const MARK = "ddc-editor-edited:"; // local storage: time of the last edit of a record's key
const PARTING = "ddc-editor-leaving:"; // local storage: the copy a page wrote while it went
const partingMax = () => globalThis.__DDC_PARTING_MAX ?? 1536 * 1024; // local storage holds about 5 MB for the whole site
const TAB_LOCK = "ddc-editor-tab:";
const snapMax = () => globalThis.__DDC_SNAP_MAX ?? 32 * 1024 * 1024; // the ERP takes 64 MiB; one copy per project

const RESTORE_TEXT = {
  ar: { title: "استعادة العمل غير المحفوظ؟", body: "يحتفظ هذا المتصفح بتعديلات من {time} لم تُحفظ في نظام ERP.", restore: "استعادة", discard: "تجاهل", failed: "تعذّرت استعادة النسخة المحفوظة.",
    newer: "يحتوي نظام ERP على مسودة أحدث؛ الاستعادة تستبدلها.", published: "نُشرت مراجعة أخرى من المشروع بعد إنشاء هذه النسخة؛ الاستعادة تعيد الحالة الأقدم مع هذه التعديلات.", later: "التعديلات التي أُجريت بعد ذلك الوقت ليست في هذه النسخة.",
    missing: "لا توجد في هذا المتصفح نسخة من التعديلات الأخيرة ({time}). تحقّق من وجودها في النموذج.", nocopy: "لم تُحفظ أحدث التعديلات في نظام ERP، ولا يستطيع هذا المتصفح الاحتفاظ بنسخة منها. أبقِ هذه الصفحة مفتوحة حتى يكتمل الحفظ." },
  de: { title: "Nicht gespeicherte Arbeit wiederherstellen?", body: "Dieser Browser enthält Änderungen vom {time}, die nicht im ERP gespeichert wurden.", restore: "Wiederherstellen", discard: "Verwerfen", failed: "Die gesicherte Kopie konnte nicht wiederhergestellt werden.",
    newer: "Im ERP liegt ein neuerer Entwurf; Wiederherstellen ersetzt ihn.", published: "Seit dieser Kopie wurde eine andere Revision des Projekts veröffentlicht; Wiederherstellen bringt den älteren Stand mit diesen Änderungen zurück.", later: "Änderungen nach diesem Zeitpunkt sind nicht in dieser Kopie.",
    missing: "Dieser Browser hat keine Kopie der letzten Änderungen ({time}). Prüfen Sie, ob sie im Modell enthalten sind.", nocopy: "Die letzten Änderungen sind nicht im ERP gespeichert, und dieser Browser kann keine Kopie behalten. Lassen Sie diese Seite offen, bis gespeichert ist." },
  en: { title: "Restore unsaved work?", body: "This browser holds edits from {time} that were not saved to the ERP.", restore: "Restore", discard: "Discard", failed: "The saved copy could not be restored.",
    newer: "The ERP holds a newer draft; Restore replaces it.", published: "Another revision of the project was published since this copy; Restore brings back the older state with these edits.", later: "Edits made after that time are not in this copy.",
    missing: "This browser has no copy of the last edits ({time}). Check whether they are in the model.", nocopy: "The latest edits are not saved to the ERP, and this browser cannot keep a copy of them. Keep this page open until they are saved." },
  es: { title: "¿Restaurar el trabajo sin guardar?", body: "Este navegador conserva cambios del {time} que no se guardaron en el ERP.", restore: "Restaurar", discard: "Descartar", failed: "No se pudo restaurar la copia guardada.",
    newer: "El ERP tiene un borrador más reciente; Restaurar lo reemplaza.", published: "Desde esta copia se publicó otra revisión del proyecto; Restaurar recupera el estado anterior con estos cambios.", later: "Los cambios posteriores a esa hora no están en esta copia.",
    missing: "Este navegador no tiene copia de los últimos cambios ({time}). Compruebe si están en el modelo.", nocopy: "Los últimos cambios no se han guardado en el ERP y este navegador no puede conservar una copia. Mantenga esta página abierta hasta que se guarden." },
  ja: { title: "未保存の作業を復元しますか？", body: "このブラウザには、ERP に保存されていない {time} の編集内容があります。", restore: "復元", discard: "破棄", failed: "保存されたコピーを復元できませんでした。",
    newer: "ERP にはより新しい下書きがあります。復元するとその下書きは置き換えられます。", published: "このコピーの作成後に、プロジェクトの別のリビジョンが公開されました。復元すると、これらの編集を含む以前の状態に戻ります。", later: "この時刻より後の編集は、このコピーに含まれていません。",
    missing: "このブラウザには最後の編集（{time}）のコピーがありません。モデルに反映されているか確認してください。", nocopy: "最新の編集は ERP に保存されておらず、このブラウザにもコピーを保存できません。保存されるまでこのページを開いたままにしてください。" },
  ru: { title: "Восстановить несохранённую работу?", body: "В этом браузере есть правки от {time}, не сохранённые в ERP.", restore: "Восстановить", discard: "Удалить", failed: "Не удалось восстановить сохранённую копию.",
    newer: "В ERP есть более новый черновик; восстановление заменит его.", published: "После создания этой копии опубликована другая ревизия проекта; восстановление вернёт прежнее состояние с этими правками.", later: "Правок, сделанных после этого времени, в этой копии нет.",
    missing: "В этом браузере нет копии последних правок ({time}). Проверьте, есть ли они в модели.", nocopy: "Последние правки не сохранены в ERP, и этот браузер не может сохранить их копию. Не закрывайте страницу, пока они не сохранятся." },
};
const RTL = new Set(["ar", "he", "fa", "ur"]);
const restoreText = (locale) => RESTORE_TEXT[String(locale || "en").toLowerCase().split(/[-_]/)[0]] || RESTORE_TEXT.en;

/** Copies in local storage: written before the call returns, while a database write of a page that
 * goes can be lost with it. Small packages only. */
const parting = {
  put(rec) {
    if (rec.bytes.length > partingMax()) return false;
    try {
      let s = "";
      for (let i = 0; i < rec.bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, rec.bytes.subarray(i, i + 0x8000));
      globalThis.localStorage.setItem(PARTING + rec.project, JSON.stringify({ ...rec, bytes: btoa(s) }));
      return true;
    } catch {
      return false; // storage off or full
    }
  },
  drop(key) { try { globalThis.localStorage?.removeItem(PARTING + key); } catch { /* storage off */ } },
  get(key) {
    try {
      const rec = JSON.parse(globalThis.localStorage.getItem(PARTING + key));
      return { ...rec, project: key, bytes: Uint8Array.from(atob(rec.bytes), (c) => c.charCodeAt(0)) };
    } catch {
      return null;
    }
  },
  keys: (project) => localKeys(PARTING, project),
};

function localKeys(prefix, project) {
  try {
    const s = globalThis.localStorage;
    return Array.from({ length: s?.length ?? 0 }, (_, i) => s.key(i)).filter((k) => k?.startsWith(`${prefix}${project}#`)).map((k) => k.slice(prefix.length));
  } catch {
    return [];
  }
}

/** The copies as one mount uses them. The database stays open: a page that is going away has no time to open it. */
function snapStore() {
  let ready = null, opening = null, closed = false;
  const drop = () => { ready = opening = null; };
  /** null where there is no database (private mode, blocked): then nothing is kept locally. */
  const open = () =>
    (opening ??= new Promise((resolve) => {
      const none = () => { drop(); resolve(null); };
      try {
        const req = globalThis.indexedDB?.open(SNAP_DB, SNAP_VERSION);
        if (!req) return none();
        req.onupgradeneeded = () => req.result.createObjectStore(SNAP_STORE, { keyPath: "project" });
        req.onsuccess = () => {
          const db = req.result;
          if (closed) return db.close(), none();
          db.onversionchange = () => { db.close(); drop(); };
          db.onclose = drop;
          ready = db;
          resolve(db);
        };
        req.onerror = req.onblocked = none;
      } catch {
        none();
      }
    }));
  /** One request in one transaction: its result once the transaction has completed, null on any failure. */
  const run = async (mode, op) => {
    const db = ready ?? (await open());
    if (!db) return null;
    return new Promise((resolve) => {
      try {
        const tx = db.transaction(SNAP_STORE, mode);
        const req = op(tx.objectStore(SNAP_STORE));
        tx.oncomplete = () => resolve(req?.result ?? true);
        tx.onerror = tx.onabort = () => resolve(null);
      } catch {
        drop(); // the browser closed the database: the next call opens it again
        resolve(null);
      }
    });
  };
  const del = (key) => {
    parting.drop(key);
    return run("readwrite", (s) => s.delete(key));
  };
  return {
    open,
    del,
    async put(rec) {
      const ok = await run("readwrite", (s) => s.put(rec));
      if (ok && !(parting.get(rec.project)?.at > rec.at)) parting.drop(rec.project);
      return ok;
    },
    /** Written without waiting for anything, for a page that is going away; true when the copy is there for sure. */
    putNow(rec) {
      const kept = parting.put(rec);
      if (!ready) {
        run("readwrite", (s) => s.put(rec));
        return kept;
      }
      try {
        const tx = ready.transaction(SNAP_STORE, "readwrite");
        tx.objectStore(SNAP_STORE).put(rec);
        tx.commit?.();
      } catch {
        // the copy before it stays
      }
      return kept;
    },
    /** The usable copies of a project, newest first; expired ones go. */
    async all(project) {
      const keys = await run("readonly", (s) => s.getAllKeys());
      const out = [];
      for (const key of new Set([...(Array.isArray(keys) ? keys : []), ...parting.keys(project)])) {
        if (key !== project && !String(key).startsWith(`${project}#`)) continue;
        const slow = await run("readonly", (s) => s.get(key));
        const last = parting.get(key);
        const rec = last && !(slow?.at > last.at) ? last : slow;
        if (!rec || rec === true) continue;
        const ok = rec.v === SNAP_VERSION && rec.bytes?.length > 0 && Number.isFinite(rec.at) && Date.now() - rec.at < SNAP_MAX_AGE_MS;
        if (ok) out.push(rec);
        else await del(key);
      }
      return out.sort((a, b) => b.at - a.at);
    },
    close() {
      closed = true;
      ready?.close();
      drop();
    },
  };
}

// the time of the last edit is written at once, so a copy that misses it can say so
const marks = {
  set(key) { try { globalThis.localStorage?.setItem(MARK + key, String(Date.now())); } catch { /* storage off or full */ } },
  drop(key) { try { globalThis.localStorage?.removeItem(MARK + key); } catch { /* storage off */ } },
  get(key) { try { return Number(globalThis.localStorage?.getItem(MARK + key)) || 0; } catch { return 0; } },
  keys: (project) => localKeys(MARK, project),
};

/** Tabs that are open now; null where the browser cannot tell (a page over plain http). */
async function liveTabs() {
  try {
    const q = await globalThis.navigator?.locks?.query();
    return q ? new Set(q.held.map((l) => l.name).filter((n) => n?.startsWith(TAB_LOCK)).map((n) => n.slice(TAB_LOCK.length))) : null;
  } catch {
    return null;
  }
}

/** Held until the page goes, however it goes; the result lets go of it earlier. */
function holdTab(tab) {
  let release = () => {};
  const held = new Promise((r) => (release = r));
  try {
    globalThis.navigator?.locks?.request(TAB_LOCK + tab, () => held)?.catch?.(() => {});
  } catch {
    // no locks here
  }
  return release;
}

const sameBytes = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);

const NOTE_CSS = "position:absolute;inset:auto 16px 16px 16px;padding:12px;background:#fff;color:#222;border:1px solid #c33;font:14px sans-serif";

// Long steps (reading the project, building and checking a package) show progress and can be
// cancelled. The package check runs in a Web Worker so the page keeps drawing; where a worker cannot
// start (no Worker, a blob: script blocked) the same code runs on the page in short slices.
const WORKER_SLICE = 2 * 1024 * 1024;
const BIG_BYTES = 4 * 1024 * 1024; // above this the progress card shows at once, not after the delay
const bigBytes = () => globalThis.__DDC_BIG_BYTES ?? BIG_BYTES;
const workerSlice = () => globalThis.__DDC_WORKER_SLICE ?? WORKER_SLICE;
const workerMin = () => globalThis.__DDC_WORKER_MIN ?? 1024 * 1024; // smaller packages are hashed in place
const busyMs = () => globalThis.__DDC_BUSY_MS ?? 400; // a step shorter than this shows no card
const CANCELLED = { cancelled: true };
const GONE = { gone: true };

const BUSY_TEXT = {
  ar: { editor: "جارٍ تنزيل المحرر… {pct}%", start: "جارٍ تشغيل المحرر…", stopped: "أُلغي تحميل المحرر.", retry: "إعادة المحاولة",
    open: "جارٍ قراءة الملفات ({n} من {total}): {name}", load: "جارٍ تحميل النموذج…", build: "جارٍ إنشاء الحزمة…", check: "جارٍ فحص الحزمة… {pct}%", send: "جارٍ الإرسال إلى ERP…",
    cancel: "إلغاء", wait: "لا يمكن إيقاف هذه الخطوة؛ ستنتهي بعد لحظات.", cancelledOpen: "أُلغي فتح المشروع. أعد تحميل الصفحة لفتحه.", cancelledSave: "أُلغي الحفظ. تبقى التعديلات على هذه الشاشة وتُحفظ مع التعديل التالي." },
  de: { editor: "Editor wird geladen … {pct} %", start: "Editor wird gestartet …", stopped: "Das Laden des Editors wurde abgebrochen.", retry: "Erneut versuchen",
    open: "Dateien werden gelesen ({n} von {total}): {name}", load: "Modell wird geladen …", build: "Paket wird erstellt …", check: "Paket wird geprüft … {pct} %", send: "Senden an das ERP …",
    cancel: "Abbrechen", wait: "Dieser Schritt lässt sich nicht stoppen; er endet gleich.", cancelledOpen: "Das Öffnen wurde abgebrochen. Seite neu laden, um das Projekt zu öffnen.", cancelledSave: "Das Speichern wurde abgebrochen. Die Änderungen bleiben auf diesem Bildschirm und werden mit der nächsten Änderung gespeichert." },
  en: { editor: "Downloading the editor… {pct}%", start: "Starting the editor…", stopped: "Loading the editor was cancelled.", retry: "Try again",
    open: "Reading files ({n} of {total}): {name}", load: "Loading the model…", build: "Building the package…", check: "Checking the package… {pct}%", send: "Sending to the ERP…",
    cancel: "Cancel", wait: "This step cannot be stopped; it ends in a moment.", cancelledOpen: "Opening was cancelled. Reload the page to open the project.", cancelledSave: "Saving was cancelled. The edits stay on this screen and are saved with the next change." },
  es: { editor: "Descargando el editor… {pct} %", start: "Iniciando el editor…", stopped: "Se canceló la carga del editor.", retry: "Reintentar",
    open: "Leyendo archivos ({n} de {total}): {name}", load: "Cargando el modelo…", build: "Creando el paquete…", check: "Comprobando el paquete… {pct} %", send: "Enviando al ERP…",
    cancel: "Cancelar", wait: "Este paso no se puede detener; termina en un momento.", cancelledOpen: "Se canceló la apertura. Recargue la página para abrir el proyecto.", cancelledSave: "Se canceló el guardado. Los cambios siguen en esta pantalla y se guardan con el próximo cambio." },
  ja: { editor: "エディターをダウンロード中… {pct}%", start: "エディターを起動中…", stopped: "エディターの読み込みをキャンセルしました。", retry: "再試行",
    open: "ファイルを読み込み中（{n}/{total}）：{name}", load: "モデルを読み込み中…", build: "パッケージを作成中…", check: "パッケージを確認中… {pct}%", send: "ERP に送信中…",
    cancel: "キャンセル", wait: "この手順は止められません。まもなく終わります。", cancelledOpen: "プロジェクトを開く操作をキャンセルしました。ページを再読み込みして開き直してください。", cancelledSave: "保存をキャンセルしました。編集内容はこの画面に残り、次の変更時に保存されます。" },
  ru: { editor: "Загрузка редактора… {pct} %", start: "Запуск редактора…", stopped: "Загрузка редактора отменена.", retry: "Повторить",
    open: "Чтение файлов ({n} из {total}): {name}", load: "Загрузка модели…", build: "Сборка пакета…", check: "Проверка пакета… {pct} %", send: "Отправка в ERP…",
    cancel: "Отмена", wait: "Этот шаг нельзя остановить; он закончится через миг.", cancelledOpen: "Открытие отменено. Перезагрузите страницу, чтобы открыть проект.", cancelledSave: "Сохранение отменено. Правки остаются на экране и сохранятся при следующем изменении." },
};
const busyText = (locale) => BUSY_TEXT[String(locale || "en").toLowerCase().split(/[-_]/)[0]] || BUSY_TEXT.en;
const isRtl = (locale) => ["ar", "he", "fa", "ur"].includes(String(locale || "").toLowerCase().split(/[-_]/)[0]);

/** SHA-256 over slices (the Web Crypto call takes the whole buffer in one go: no progress, no stop).
 * Self-contained: its source also goes into the worker. */
function makeSha() {
  const K = new Uint32Array(64);
  const H0 = new Uint32Array(8);
  for (let p = 2, n = 0; n < 64; p++) {
    let prime = true;
    for (let q = 2; q * q <= p; q++) if (p % q === 0) prime = false;
    if (!prime) continue;
    if (n < 8) H0[n] = (Math.sqrt(p) % 1) * 4294967296;
    K[n++] = (Math.cbrt(p) % 1) * 4294967296;
  }
  return class Sha256 {
    constructor() {
      this.h = H0.slice();
      this.buf = new Uint8Array(64);
      this.fill = 0;
      this.len = 0;
      this.w = new Uint32Array(64);
    }
    block(b, o) {
      const w = this.w;
      const h = this.h;
      for (let i = 0; i < 16; i++, o += 4) w[i] = (b[o] << 24) | (b[o + 1] << 16) | (b[o + 2] << 8) | b[o + 3];
      for (let i = 16; i < 64; i++) {
        const x = w[i - 15];
        const y = w[i - 2];
        w[i] = (w[i - 16] + (((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3)) + w[i - 7] + (((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10))) | 0;
      }
      let a = h[0], b1 = h[1], c = h[2], d = h[3], e = h[4], f = h[5], g = h[6], k = h[7];
      for (let i = 0; i < 64; i++) {
        const t1 = (k + (((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))) + ((e & f) ^ (~e & g)) + K[i] + w[i]) | 0;
        const t2 = ((((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))) + ((a & b1) ^ (a & c) ^ (b1 & c))) | 0;
        k = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b1; b1 = a; a = (t1 + t2) | 0;
      }
      h[0] += a; h[1] += b1; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += k;
    }
    update(d) {
      this.len += d.length;
      let i = 0;
      if (this.fill) {
        const take = Math.min(64 - this.fill, d.length);
        this.buf.set(d.subarray(0, take), this.fill);
        this.fill += take;
        i = take;
        if (this.fill < 64) return;
        this.block(this.buf, 0);
        this.fill = 0;
      }
      for (; i + 64 <= d.length; i += 64) this.block(d, i);
      if (i < d.length) {
        this.buf.set(d.subarray(i), 0);
        this.fill = d.length - i;
      }
    }
    hex() {
      const len = this.len;
      const pad = new Uint8Array((this.fill < 56 ? 56 : 120) - this.fill + 8);
      pad[0] = 0x80;
      const v = new DataView(pad.buffer);
      v.setUint32(pad.length - 8, Math.floor(len / 0x20000000));
      v.setUint32(pad.length - 4, (len << 3) >>> 0);
      this.update(pad);
      return [...this.h].map((x) => x.toString(16).padStart(8, "0")).join("");
    }
  };
}

/** The worker: hashes a transferred buffer slice by slice (reporting progress, listening for a stop
 * in between) and hands the buffer back. Its source is this function's text. */
function workerBody() {
  const Sha256 = makeSha();
  const stopped = new Set();
  self.onmessage = async (e) => {
    const m = e.data;
    if (m.ping) return self.postMessage({ pong: true });
    if (m.cancel != null) return void stopped.add(m.cancel);
    const { id, bytes, slice } = m;
    const sha = new Sha256();
    for (let at = 0; at < bytes.length; at += slice) {
      if (stopped.delete(id)) return self.postMessage({ id, cancelled: true, bytes }, [bytes.buffer]);
      const to = Math.min(bytes.length, at + slice);
      sha.update(bytes.subarray(at, to));
      self.postMessage({ id, progress: to / bytes.length });
      await new Promise((r) => setTimeout(r, 0)); // lets a stop message in
    }
    self.postMessage({ id, hex: sha.hex(), bytes }, [bytes.buffer]);
  };
}
const WORKER_SRC = `${makeSha.toString()}\n(${workerBody.toString()})();`;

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

// texts the page itself puts in the AI panel and the refusal note; other languages: English
const REPLY_TEXT = {
  ar: { failed: "تعذّر على نظام ERP تنفيذ الطلب.", saved: "قيم الملخص المؤكدة في نظام ERP: {n}، محفوظة كإصدار الملخص {v}.", drafting: " يجري إعداد مسودة للمراجعة.", notDrafted: " لم تُعدّ مسودة: {why}", drafted: "أُعدّت المسودة من ملخص ERP: راجع المعاينة ثم اضغط «تطبيق».", draftFailed: "لم تُعدّ مسودة الملخص: {why}", declined: "لم تُؤكَّد أي قيمة في نظام ERP؛ الملخص دون تغيير.", unavailable: "لم يُعدّ ذكاء اصطناعي لهذا المشروع في نظام ERP.", describe: "صِف المبنى بالكلمات: يحوّل نظام ERP النص إلى قيم الملخص.", refuse: "محرر المتصفح هذا يستخدم الجسر {ours}، ونظام ERP يستخدم {theirs}: افتح المشروع في محرر سطح المكتب.", none: "لا شيء" },
  de: { failed: "Das ERP konnte die Anfrage nicht ausführen.", saved: "Im ERP bestätigte Briefing-Werte: {n}, gespeichert als Briefing-Version {v}.", drafting: " Ein Entwurf zur Prüfung wird erstellt.", notDrafted: " Kein Entwurf: {why}", drafted: "Aus dem ERP-Briefing entworfen: Vorschau prüfen, dann „Anwenden“ drücken.", draftFailed: "Das Briefing wurde nicht entworfen: {why}", declined: "Im ERP wurde kein Wert bestätigt; das Briefing bleibt unverändert.", unavailable: "Für dieses Projekt ist im ERP keine KI eingerichtet.", describe: "Beschreiben Sie das Gebäude in Worten: Das ERP macht daraus Briefing-Werte.", refuse: "Dieser Browser-Editor spricht Bridge {ours}, das ERP {theirs}: Öffnen Sie das Projekt im Desktop-Editor.", none: "keine" },
  en: { failed: "The ERP could not run the request.", saved: "Brief values confirmed in the ERP: {n}, saved as brief version {v}.", drafting: " Drafting it for review.", notDrafted: " It was not drafted: {why}", drafted: "Drafted from the ERP brief: check the preview, then press Apply.", draftFailed: "The brief was not drafted: {why}", declined: "No value was confirmed in the ERP; the brief is unchanged.", unavailable: "No AI is set up for this project in the ERP.", describe: "Describe the building in words: the ERP turns the text into brief values.", refuse: "This browser editor speaks bridge {ours}, the ERP {theirs}: open the project in the desktop editor.", none: "none" },
  es: { failed: "El ERP no pudo ejecutar la solicitud.", saved: "Valores del brief confirmados en el ERP: {n}, guardados como versión {v} del brief.", drafting: " Se prepara un borrador para revisar.", notDrafted: " No se preparó el borrador: {why}", drafted: "Borrador hecho con el brief del ERP: revise la vista previa y pulse «Aplicar».", draftFailed: "No se preparó el borrador del brief: {why}", declined: "No se confirmó ningún valor en el ERP; el brief no cambia.", unavailable: "No hay IA configurada para este proyecto en el ERP.", describe: "Describa el edificio con palabras: el ERP convierte el texto en valores del brief.", refuse: "Este editor del navegador usa el puente {ours}, el ERP {theirs}: abra el proyecto en el editor de escritorio.", none: "ninguno" },
  ja: { failed: "ERP は要求を実行できませんでした。", saved: "ERP で確定したブリーフ値：{n}、ブリーフ版 {v} として保存しました。", drafting: " 確認用の下書きを作成しています。", notDrafted: " 下書きは作成されませんでした：{why}", drafted: "ERP のブリーフから下書きを作成しました。プレビューを確認して「適用」を押してください。", draftFailed: "ブリーフの下書きは作成されませんでした：{why}", declined: "ERP で確定した値はありません。ブリーフは変更されていません。", unavailable: "この案件の AI は ERP で設定されていません。", describe: "建物を言葉で説明してください。ERP がテキストをブリーフ値に変換します。", refuse: "このブラウザーエディターはブリッジ {ours}、ERP は {theirs} です。デスクトップエディターで案件を開いてください。", none: "なし" },
  ru: { failed: "ERP не смог выполнить запрос.", saved: "Подтверждено в ERP значений брифа: {n}, сохранено как версия брифа {v}.", drafting: " Готовится черновик для проверки.", notDrafted: " Черновик не создан: {why}", drafted: "Черновик по брифу ERP готов: проверьте предпросмотр и нажмите «Применить».", draftFailed: "Черновик брифа не создан: {why}", declined: "В ERP не подтверждено ни одного значения; бриф не изменён.", unavailable: "Для этого проекта в ERP не настроен ИИ.", describe: "Опишите здание словами: ERP превратит текст в значения брифа.", refuse: "Этот редактор в браузере говорит на мосту {ours}, ERP на {theirs}: откройте проект в настольном редакторе.", none: "нет" },
};
const replyText = (locale, key, vars = {}) => {
  const t = (REPLY_TEXT[String(locale || "en").toLowerCase().split(/[-_]/)[0]] || REPLY_TEXT.en)[key];
  return t.replace(/\{(\w+)\}/g, (_, k) => String(vars[k] ?? ""));
};

/** ai_result -> the AI panel's provider reply. A confirmed brief comes back as the tool call that
 * drafts it (the desktop assistant's path: plan item, preview, Apply); `call` is that call or an error. */
function aiReply(m, call, tools, loc) {
  const n = (m.confirmed || []).length;
  switch (m.status) {
    case "confirmed": {
      const said = replyText(loc, "saved", { n, v: m.brief_version ?? "?" });
      if (call?.name && tools.has(call.name)) {
        const id = `${CALL_PREFIX}${m.brief_version ?? 0}-${Date.now()}`;
        return { bridge: AI_WIRE, text: said + replyText(loc, "drafting"), tool_calls: [{ id, name: call.name, args: call.args }], finish: "tool_calls" };
      }
      const why = call?.error ? replyText(loc, "notDrafted", { why: call.error }) : "";
      return { bridge: AI_WIRE, text: said + why, tool_calls: [], finish: "stop" };
    }
    case "declined":
      return { bridge: AI_WIRE, text: replyText(loc, "declined"), tool_calls: [], finish: "stop" };
    case "unavailable":
      return { bridge: AI_WIRE, error: { kind: "blocked", message: replyText(loc, "unavailable") } };
    default:
      return { bridge: AI_WIRE, error: { kind: "network", message: m.error?.message || replyText(loc, "failed") } };
  }
}

const loading = { got: 0, total: 0, locked: false, watch: new Set(), abort: null };
let manifestAsked = null;
/** The bundle's manifest, asked once; a failed answer is asked again next time. */
function bundleManifest() {
  manifestAsked ??= fetch(new URL("./manifest.json", import.meta.url), { credentials: "omit" })
    .then((r) => (r.ok ? r.json() : null))
    .catch(() => null)
    .then((m) => {
      if (!m) manifestAsked = null;
      return m;
    });
  return manifestAsked;
}

// The wasm is fetched and compiled while it streams (instantiateStreaming, the wasm is served as
// application/wasm). A host that imports this module may call `preload()` as soon as the page shows
// the editor's place, so the download overlaps the ERP's own start-up instead of following it.
/** For the host, ahead of mount(). A Cancel on the loading card is not the host's error. */
export function preload() {
  const ready = startLoad();
  const { signal } = loading.abort ?? {};
  return ready.catch((e) => {
    if (!signal?.aborted) throw e;
  });
}

function startLoad() {
  if (!wasmReady) {
    loading.abort = new AbortController();
    loading.got = loading.total = 0;
    loading.locked = false;
    wasmReady = loadWasm(loading.abort.signal);
    wasmReady.catch(() => {
      wasmReady = null; // a failed fetch is tried again by mount()
    });
  }
  return wasmReady;
}

async function loadWasm(signal) {
  const url = new URL("./ddc_web_editor_bg.wasm", import.meta.url);
  bundleManifest().then((m) => {
    loading.total = m?.files?.find((f) => f.path === "ddc_web_editor_bg.wasm")?.bytes || 0;
    loading.watch.forEach((paint) => paint());
  });
  let r = null;
  try {
    r = await fetch(url, { signal });
  } catch (e) {
    if (signal.aborted) throw e;
  }
  // no readable stream here: the loader fetches by itself, without a percentage
  if (!r?.ok || !r.body?.pipeThrough) {
    loading.locked = true; // the loader's own fetch cannot be stopped
    loading.watch.forEach((paint) => paint());
    return init({ module_or_path: url });
  }
  const counted = r.body.pipeThrough(
    new TransformStream({
      transform(chunk, out) {
        loading.got += chunk.length;
        loading.watch.forEach((paint) => paint());
        out.enqueue(chunk);
      },
    }),
  );
  return init({ module_or_path: new Response(counted, { headers: { "content-type": "application/wasm" } }) });
}

/** The editor's place says what it waits for: phase, percentage, Cancel, then Try again. */
function loadCard(element, abort) {
  const locale = globalThis.document?.documentElement?.lang || globalThis.navigator?.language || "en";
  const t = busyText(locale);
  let box = null, label, bar, button, again = null;
  const paint = () => {
    if (!box || again) return;
    const all = loading.total;
    const starting = all > 0 && loading.got >= all;
    const pct = all ? Math.min(100, Math.floor((loading.got / all) * 100)) : 0;
    label.textContent = starting ? t.start : t.editor.replace("{pct}", String(pct));
    const locked = starting || loading.locked;
    if (starting || !all) bar.removeAttribute("value");
    else bar.setAttribute("value", String(pct));
    button.setAttribute("aria-disabled", String(locked));
    button.setAttribute("title", locked ? t.wait : t.cancel);
    button.style.opacity = locked ? "0.55" : "1";
  };
  const show = () => {
    box = document.createElement("div");
    box.setAttribute("role", "status");
    box.setAttribute("aria-live", "polite");
    box.setAttribute("dir", isRtl(locale) ? "rtl" : "ltr");
    box.style.cssText = "max-width:560px;margin:16px auto;padding:12px 16px;box-sizing:border-box;background:#fff;color:#222;border:1px solid #888;border-radius:6px;font:14px sans-serif;display:flex;flex-wrap:wrap;gap:8px;align-items:center";
    label = document.createElement("div");
    label.style.cssText = "flex:1 1 100%;overflow-wrap:anywhere";
    bar = document.createElement("progress");
    bar.setAttribute("max", "100");
    bar.style.cssText = "flex:1 1 200px;min-width:120px;height:12px";
    button = document.createElement("button");
    button.setAttribute("type", "button");
    button.textContent = t.cancel;
    button.style.cssText = "min-width:44px;min-height:44px;padding:6px 16px;font:inherit;cursor:pointer";
    button.addEventListener("click", () => {
      if (again) again();
      else if (!loading.locked && !(loading.total && loading.got >= loading.total)) abort();
    });
    box.append(label, bar, button);
    element.appendChild(box);
    paint();
  };
  const timer = setTimeout(show, busyMs());
  loading.watch.add(paint);
  return {
    retry() {
      if (!box) show();
      return new Promise((resolve) => {
        again = resolve;
        label.textContent = t.stopped;
        bar.remove();
        button.textContent = t.retry;
        button.setAttribute("title", t.retry);
        button.setAttribute("aria-disabled", "false");
        button.style.opacity = "1";
      });
    },
    end() {
      clearTimeout(timer);
      loading.watch.delete(paint);
      box?.remove();
    },
  };
}

async function loadEditor(element) {
  for (;;) {
    const ready = startLoad();
    const { signal } = loading.abort;
    const card = loadCard(element, () => loading.abort.abort());
    try {
      await ready;
      return;
    } catch (e) {
      if (!signal.aborted) throw e;
      await card.retry();
    } finally {
      card.end();
    }
  }
}

export async function mount(element, host) {
  const post = (msg, transfer) => host.post({ bridge: BRIDGE, ...msg }, transfer);
  // first message, before the wasm loads: the host may refuse at once
  post({ type: "ready", versions: [BRIDGE], editor: { name: NAME, version: VERSION } });
  await loadEditor(element);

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
    anyway: false, // the person edits on a device that opens view only
    look: null, // the line that says so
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
    loc: "en", // page language and theme, for the progress card
    dark: false,
    op: null, // the long step in progress (progress card, Cancel)
    tab: newId(),
    built: null, // the last package and what it was built from: {rev, id, open, pkg}
    cost: 0, // ms the last package took
    saveDue: false, // a save is scheduled
    size: 0, // bytes of the package built last
    copied: -1, // revision the local copy holds
    copyAt: 0, // when the last copy was built
    copyTimer: 0,
    noteTimer: 0,
    from: null, // the restored copy: it goes once this tab has its own
    stored: false, // the ERP holds the draft st.draftId names
    chatUsed: false, // only then does a save ask the ERP for its figures again
    erpTimer: 0,
    erpBusy: 0, // the opening (st.opens) whose query is not answered yet
    erpAgain: false,
    erpLast: 0,
    base: null, // the ERP's time of the draft these edits build on
    bigPkg: false, // the last package was big: the next save shows its card at once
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

  const frame = () => new Promise((r) => setTimeout(r, 16)); // lets the card paint before a step that holds the page

  /** A long step: a card with the step, a progress bar and Cancel (also Esc). It shows only when the
   * step outlasts a moment, or at once when `immediate`. `cancelled` is set by Cancel; `race` gives
   * way to it; a step that cannot be stopped is `locked` and says why. */
  function beginOp(immediate) {
    const t = () => busyText(st.loc);
    const op = { cancelled: false, locked: false, ended: false, ui: null, label: "", frac: null, onCancel: null, shown: false };
    let wake;
    const woken = new Promise((r) => (wake = r));
    op.race = (p) => Promise.race([p, woken.then(() => Promise.reject(CANCELLED))]);
    op.cancel = () => {
      if (op.ended || op.locked || op.cancelled) return;
      op.cancelled = true;
      wake();
      op.onCancel?.();
    };
    op.paint = () => {
      if (!op.ui) return;
      op.ui.label.textContent = op.label;
      if (op.frac == null) op.ui.bar.removeAttribute?.("value");
      else op.ui.bar.setAttribute("value", String(Math.round(op.frac * 100)));
      op.ui.cancel.setAttribute("aria-disabled", String(op.locked));
      op.ui.cancel.setAttribute("title", op.locked ? t().wait : t().cancel);
      op.ui.cancel.style.opacity = op.locked ? "0.55" : "1";
    };
    op.show = () => {
      if (op.ui || op.ended || st.gone) return;
      st.op?.ui?.box.remove();
      const dark = st.dark;
      const box = document.createElement("div");
      box.setAttribute("role", "status");
      box.setAttribute("aria-live", "polite");
      box.setAttribute("dir", isRtl(st.loc) ? "rtl" : "ltr");
      box.style.cssText = `position:absolute;inset:16px 16px auto 16px;max-width:560px;margin:0 auto;padding:12px 16px;box-sizing:border-box;background:${dark ? "#262626" : "#fff"};color:${dark ? "#eee" : "#222"};border:1px solid ${dark ? "#888" : "#555"};font:14px sans-serif;display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center`;
      const label = document.createElement("div");
      label.style.cssText = "flex:1 1 100%;overflow-wrap:anywhere";
      const bar = document.createElement("progress");
      bar.setAttribute("max", "100");
      bar.style.cssText = "flex:1 1 200px;min-width:120px;height:12px";
      const cancel = document.createElement("button");
      cancel.setAttribute("type", "button");
      cancel.textContent = t().cancel;
      cancel.style.cssText = "min-width:44px;min-height:44px;padding:6px 16px;font:inherit;cursor:pointer";
      cancel.addEventListener("click", () => op.cancel());
      box.append(label, bar, cancel);
      element.appendChild(box);
      op.ui = { box, label, bar, cancel };
      op.shown = true;
      st.op = op;
      op.paint();
    };
    /** `key` is a BUSY_TEXT entry; `locked` steps cannot be stopped. */
    op.step = (key, params = {}, frac = null, locked = false) => {
      op.label = Object.entries(params).reduce((s, [k, v]) => s.replace(`{${k}}`, v), t()[key]);
      op.frac = frac;
      op.locked = locked;
      op.paint();
    };
    op.end = () => {
      op.ended = true;
      clearTimeout(op.timer);
      op.ui?.box.remove();
      if (st.op === op) st.op = null;
    };
    st.op = op;
    if (immediate || busyMs() <= 0) op.show();
    else op.timer = setTimeout(op.show, busyMs());
    return op;
  }
  const onKey = (e) => e?.key === "Escape" && st.op?.cancel();
  window.addEventListener("keydown", onKey);

  // the package check: a worker (checked once with a ping), else the same code on the page in slices
  const hashing = {
    Sha: null,
    worker: undefined, // undefined: not tried; null: not available; a promise of the worker otherwise
    jobs: new Map(),
    next: 0,
    start() {
      this.worker ??= new Promise((resolve) => {
        let w;
        try {
          const url = URL.createObjectURL(new Blob([WORKER_SRC], { type: "text/javascript" }));
          w = new Worker(url);
          w.url = url;
        } catch {
          return resolve(null);
        }
        const give = setTimeout(() => this.drop(w, resolve), 3000);
        w.onerror = () => {
          clearTimeout(give);
          this.drop(w, resolve);
          for (const j of this.jobs.values()) j.reject(new Error("the check worker stopped"));
          this.jobs.clear();
        };
        w.onmessage = (e) => {
          const m = e.data;
          if (m.pong) {
            clearTimeout(give);
            return resolve(w);
          }
          const job = this.jobs.get(m.id);
          if (!job) return;
          if (m.progress != null) return job.op.step("check", { pct: Math.floor(m.progress * 100) }, m.progress);
          this.jobs.delete(m.id);
          if (m.cancelled) job.reject(CANCELLED);
          else job.resolve({ hex: m.hex, bytes: m.bytes });
        };
        w.postMessage({ ping: 1 });
      });
      return this.worker;
    },
    drop(w, resolve) {
      try {
        w.terminate();
        URL.revokeObjectURL(w.url);
      } catch {
        // nothing to stop
      }
      this.worker = Promise.resolve(null);
      resolve(null);
    },
    /** {hex, bytes} of `bytes` (the buffer may come back as another one); throws CANCELLED or GONE. */
    async run(bytes, op) {
      if (bytes.length < workerMin()) return { hex: await sha256Hex(bytes), bytes };
      op.step("check", { pct: 0 }, 0);
      const w = await this.start();
      if (st.gone) throw GONE;
      if (w) {
        return new Promise((resolve, reject) => {
          const id = ++this.next;
          this.jobs.set(id, { op, resolve, reject });
          op.onCancel = () => w.postMessage({ cancel: id });
          w.postMessage({ id, bytes, slice: workerSlice() }, [bytes.buffer]);
        });
      }
      this.Sha ??= makeSha();
      const sha = new this.Sha();
      for (let at = 0, step = workerSlice(); at < bytes.length; at += step) {
        if (op.cancelled) throw CANCELLED;
        if (st.gone) throw GONE;
        const to = Math.min(bytes.length, at + step);
        sha.update(bytes.subarray(at, to));
        op.step("check", { pct: Math.floor((to / bytes.length) * 100) }, to / bytes.length);
        await new Promise((r) => setTimeout(r, 0)); // the page draws and takes the Cancel click
      }
      return { hex: sha.hex(), bytes };
    },
    close() {
      for (const j of this.jobs.values()) j.reject(GONE);
      this.jobs.clear();
      this.worker?.then((w) => {
        w?.terminate();
        w && URL.revokeObjectURL(w.url);
      });
    },
  };

  /** The touch sheet: the selection's properties, one value edited at a time, and a remark. It exists
   * only on small screens and touch devices, where the editor itself is view only; the page writes
   * through `touch_set` and `touch_remark`, which refuse everything else. */
  function drawSheet() {
    const want = st.picked > 0 && !!st.open && !st.refused && !st.broken && smallDevice();
    if (!want) {
      st.sheet?.box.remove();
      st.sheet = null;
      showLook();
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
    showLook();
  }

  /** The view-only line gives way to the touch sheet: it would lie over the rows. */
  function showLook() {
    if (st.look) st.look.style.display = st.sheet ? "none" : "flex";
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
      edited();
    }
    return why;
  }

  const smallDevice = () => !st.anyway && lookOnly();
  const canWrite = () => !st.asking && !!st.open && !st.refused && !st.broken && st.open.mode === "edit" && !!st.open.permissions?.can_edit;
  const editable = () => canWrite() && !smallDevice(); // the whole editor
  const touchMode = () => canWrite() && smallDevice(); // the touch sheet writes properties and remarks, nothing else does

  // locale catalogs and script fonts come from this bundle when the language needs them; each is
  // checked against the bundle's manifest. A file that does not arrive leaves English / Latin faces.
  async function loadAsset(path) {
    const f = (await bundleManifest())?.files?.find((x) => x.path === path && x.load === "on_demand");
    try {
      const r = f && (await fetch(new URL(`./${path}`, import.meta.url), { credentials: "omit" }));
      const bytes = r?.ok ? new Uint8Array(await r.arrayBuffer()) : null;
      const good = !!bytes && bytes.length === f.bytes && (await sha256Hex(bytes)) === f.sha256;
      if (st.gone) return;
      if (good) ed.add_asset(path, bytes);
      else ed.asset_failed?.(path);
    } catch {
      // offline: the fallback stays, and nothing waits for this file
      if (!st.gone) ed.asset_failed?.(path);
    }
  }
  ed.on_assets((json) => JSON.parse(json).forEach(loadAsset));

  const snaps = snapStore();
  snaps.open();
  const releaseTab = holdTab(st.tab);
  // without locks another tab can discard the copy of this one: it is written again
  const channel = globalThis.BroadcastChannel ? new BroadcastChannel(SNAP_DB) : null;
  channel?.unref?.();
  if (channel) channel.onmessage = (e) => {
    if (st.gone || !st.dirty || !st.open || e.data?.dropped !== ownKey()) return;
    st.copied = -1;
    marks.set(ownKey());
    copySoon();
  };

  function setDirty(on) {
    if (st.dirty === on) return;
    st.dirty = on;
    st.dirtyAt = on ? Date.now() : 0;
    post({ type: "dirty", dirty: on });
  }

  function schedule(ms) {
    clearTimeout(st.timer);
    st.saveDue = true;
    st.timer = setTimeout(save, ms);
  }

  /** The next try is far off: an edit made since the last copy does not wait for it. */
  function retryLater() {
    schedule(retryMs());
    st.saveDue = false;
    if (st.copied !== ed.revision()) copySoon();
  }

  const ownKey = (o = st.open) => `${o.project.id}#${st.tab}`;

  function edited() {
    setDirty(true);
    marks.set(ownKey());
    schedule(Math.max(0, Math.min(AUTOSAVE_MS, st.dirtyAt + longestMs() - Date.now())));
    copySoon();
  }

  /** The package of the model as it is now; the one built last serves again while nothing changed. */
  function build() {
    const o = st.open;
    const b = st.built;
    if (b && b.rev === ed.revision() && b.id === st.draftId && b.open === o) return b;
    st.built = null;
    const at = Date.now();
    const t = performance.now();
    try {
      const pkg = ed.save_package(o.project.id, o.project.name || "draft", st.draftId, o.brief?.depth_level ?? undefined);
      st.quiet = ed.revision();
      st.size = pkg.length;
      return (st.built = { rev: st.quiet, id: st.draftId, open: o, at, pkg });
    } finally {
      st.cost = performance.now() - t;
    }
  }

  /** What a local copy holds: the package, or the plain model while the publish checks refuse one. */
  function buildCopy() {
    try {
      return build();
    } catch {
      const at = Date.now();
      const t = performance.now();
      const pkg = ed.save_model();
      st.cost += performance.now() - t;
      st.size = pkg.length;
      st.quiet = ed.revision();
      return { rev: st.quiet, id: st.draftId, open: st.open, at, pkg, plain: true };
    }
  }

  const record = (b) => ({ v: SNAP_VERSION, plain: !!b.plain, project: ownKey(b.open), draft: b.id, parent: b.open.revision?.revision_id ?? null, base: st.base, at: b.at, bytes: b.pkg.slice() });

  /** An edit gets its copy after a short pause, also while a save is out; a big model less often. */
  function copySoon() {
    clearTimeout(st.copyTimer);
    const now = Date.now();
    const pause = st.cost > QUICK_MS ? AUTOSAVE_MS : COPY_MS;
    const steady = Math.max(st.dirtyAt, st.copyAt) + longestMs() - now;
    st.copyTimer = setTimeout(copyNow, Math.max(0, Math.min(pause, steady), st.copyAt + COPY_SHARE * st.cost - now));
  }

  async function copyNow() {
    if (st.gone || !st.dirty || !canWrite() || st.copied === ed.revision()) return;
    if (st.cost > QUICK_MS && st.saveDue && !st.saving) return; // that save makes the copy, and it can show its progress
    let b;
    try {
      b = buildCopy();
    } catch {
      return; // the save that follows says why
    } finally {
      st.copyAt = Date.now();
    }
    await keepLocally(b);
  }

  /** Too big a package leaves no copy (and drops the old one, which the ERP save replaces). */
  async function keepLocally(b) {
    const key = ownKey(b.open);
    let ok = false;
    if (b.plain && b.pkg.length > snapMax()) {
      console.warn(`ddc editor: model of ${b.pkg.length} bytes is over the local copy limit; an older copy stays`);
    } else if (b.pkg.length > snapMax()) {
      console.warn(`ddc editor: draft of ${b.pkg.length} bytes is over the local copy limit; it is kept in the ERP only`);
      await snaps.del(key);
    } else {
      ok = !!(await snaps.put(record(b)));
      if (!ok) console.warn("ddc editor: no local copy of the unsaved work (storage unavailable or full)");
    }
    if (st.gone || st.open !== b.open) return;
    clearTimeout(st.noteTimer);
    if (!ok) {
      st.noteTimer = setTimeout(() => st.dirty && !st.gone && tell(restoreText(st.loc).nocopy), noteAfterMs());
      return;
    }
    st.copied = b.rev;
    if (st.from && st.from !== key) await snaps.del(st.from);
    st.from = null;
  }

  /** The page or the project is going away: the last edits get their copy at once. False: there may be none. */
  function onLeave(browser = false) {
    if (st.gone || st.loading || !canWrite()) return true;
    try {
      const rev = ed.revision();
      if (st.copied === rev || (!st.dirty && rev === st.quiet)) return true;
      // too slow for a closing page: there the browser asks. Nobody asks when the host drops the editor
      // A small package is slow only on a busy machine, and is built all the same
      if (browser && st.cost > leaveMax() && st.size > quickBytes()) return false;
      // the editor tells of an edit with its next frame, which may never come; the person may also stay
      if (browser && !st.dirty) edited();
      else marks.set(ownKey());
      const b = buildCopy();
      return b.pkg.length <= snapMax() && snaps.putNow(record(b));
    } catch {
      return false; // the copy before it stays
    }
  }

  /** The browser asks before it drops edits that neither the ERP nor this browser has for sure. */
  function onBeforeLeave(e) {
    if (e?.type !== "beforeunload" || onLeave(true)) return;
    e.preventDefault();
    e.returnValue = "";
  }

  async function forget(key) {
    marks.drop(key);
    await snaps.del(key);
  }

  /** After a load: unsaved work of this project from an earlier session is offered back, never applied unasked. */
  async function offerRestore(m, gen, stored, last = false) {
    const may = () => gen === st.opens && !st.gone && !st.dirty && (!!st.asking || canWrite()); // a phone gets its edits back too
    if (!may()) return;
    const live = await liveTabs();
    // a tab that is still open keeps its own work
    const theirs = (key) => key !== ownKey(m) && !!live?.has(key.split("#")[1]);
    const recs = [];
    let held = false;
    for (const rec of await snaps.all(m.project.id)) {
      if (theirs(rec.project)) {
        held = true;
        continue;
      }
      if (stored && sameBytes(bytesOf(rec.bytes), stored)) await forget(rec.project); // the ERP has exactly this
      else recs.push(rec);
    }
    if (!may()) return;
    const lone = marks.keys(m.project.id).filter((k) => !theirs(k) && !recs.some((r) => r.project === k));
    if (lone.length && live) {
      const at = Math.max(...lone.map(marks.get));
      lone.forEach(marks.drop);
      if (!recs.length && !st.dirty) tell(restoreText(m.locale).missing.replace("{time}", timeText(at, m.locale)));
    }
    if (recs.length && !(st.asking && st.askedFor === recs[0].project)) {
      const swapped = !!st.asking;
      st.asking?.remove();
      st.asking = null;
      offerNext(m, recs, swapped);
    }
    // the page before a reload may let go of its tab a little late: look once more
    if (held && !last) setTimeout(() => offerRestore(m, gen, stored, true).catch(() => {}), LOOK_AGAIN_MS);
  }

  function timeText(at, locale) {
    try {
      return new Date(at).toLocaleString(locale || "en");
    } catch {
      return new Date(at).toLocaleString();
    }
  }

  function offerNext(m, recs, swapped = false) {
    const rec = recs[0];
    if (!rec) return;
    // two clocks say little about which came first: the draft the copy was built on does
    const saved = Date.parse(m.draft?.updated_at ?? "");
    const base = Date.parse(rec.base ?? "");
    const newer = Number.isFinite(saved) && ("base" in rec ? saved !== base : saved >= rec.at); // up to 2.1.1: no base
    const tip = m.revision?.revision_id ?? null;
    const published = "parent" in rec && (rec.parent ?? null) !== tip;
    st.askedFor = rec.project;
    const lang = String(m.locale || "en").toLowerCase().split(/[-_]/)[0];
    const t = restoreText(m.locale);
    const dark = m.theme === "dark";
    const box = document.createElement("div");
    box.setAttribute("role", "alertdialog");
    box.setAttribute("aria-label", t.title);
    box.setAttribute("dir", RTL.has(lang) ? "rtl" : "ltr");
    box.style.cssText = `position:absolute;inset:auto 16px 16px 16px;max-width:640px;padding:12px 16px;background:${dark ? "#262626" : "#fff"};color:${dark ? "#eee" : "#222"};border:1px solid ${dark ? "#888" : "#555"};font:14px sans-serif;box-sizing:border-box`;
    const head = document.createElement("div");
    head.style.cssText = "font-weight:600;margin-bottom:4px";
    head.textContent = t.title;
    const body = document.createElement("div");
    const lines = [t.body.replace("{time}", timeText(rec.at, m.locale))];
    if (marks.get(rec.project) > rec.at) lines.push(t.later);
    if (newer) lines.push(t.newer);
    if (published) lines.push(t.published);
    body.textContent = lines.join(" ");
    const row = document.createElement("div");
    row.style.cssText = "display:flex;gap:8px;margin-top:10px;flex-wrap:wrap";
    const button = (act, label) => {
      const b = document.createElement("button");
      b.setAttribute("type", "button");
      b.setAttribute("data-act", act);
      b.style.cssText = "padding:6px 14px;font:inherit;cursor:pointer;min-height:32px";
      b.textContent = label;
      return b;
    };
    const yes = button("restore", t.restore);
    const no = button("discard", t.discard);
    row.append(yes, no);
    box.append(head, body, row);
    element.appendChild(box);
    st.asking = box;
    applyMode(); // no edit lands on the model before the person has chosen
    if (swapped) { // a click meant for the question before it does not answer this one
      yes.disabled = no.disabled = true;
      setTimeout(() => { yes.disabled = no.disabled = false; yes.focus?.(); }, 1000);
    } else yes.focus?.();
    const close = () => {
      box.remove();
      st.asking = null;
      applyMode();
    };
    no.addEventListener("click", async () => {
      close();
      await forget(rec.project);
      channel?.postMessage({ dropped: rec.project });
      if (st.open === m && !st.gone && !st.dirty && !st.loading) offerNext(m, recs.slice(1));
    });
    yes.addEventListener("click", () => {
      close();
      try {
        if (rec.plain) ed.load_model(bytesOf(rec.bytes));
        else ed.load_package(bytesOf(rec.bytes));
      } catch (e) {
        console.error("ddc editor: the local copy was not restored", e);
        tell(t.failed);
        return;
      }
      // a draft that has become the revision since does not take edits any more
      st.draftId = rec.draft && rec.draft !== tip ? rec.draft : newId();
      st.stored = false;
      st.quiet = ed.revision();
      st.from = rec.project;
      marks.drop(rec.project);
      edited(); // goes to the ERP; the restored copy goes once this tab has its own
    });
  }

  async function save() {
    st.saveDue = false;
    if (st.gone || !st.dirty || !canWrite()) return;
    if (st.saving) return schedule(AUTOSAVE_MS);
    st.saving = true;
    const op = beginOp(st.bigPkg);
    try {
      if (op.shown) {
        op.step("build", {}, null, true);
        await frame(); // the card is drawn before the package build holds the page
        if (st.gone || !st.dirty || !canWrite()) return;
      }
      const o = st.open;
      const id = st.draftId;
      let b;
      try {
        b = build();
      } catch (e) {
        console.error("ddc editor: the draft package was not built", e);
        tell(`Not saved: ${String(e?.message ?? e).slice(0, 300)}`);
        if (st.copied !== ed.revision()) copySoon(); // a slow model left its copy to this save
        return;
      }
      let pkg = b.pkg;
      const rev = b.rev;
      if (pkg.length > MAX_PACKAGE) {
        console.error(`ddc editor: draft of ${pkg.length} bytes is over the 64 MiB limit`);
        tell("Not saved: the draft is over 64 MiB.");
        return;
      }
      if (st.copied !== rev) await keepLocally(b);
      if (st.built === b) st.built = null; // its bytes go out with the message
      st.bigPkg = pkg.length >= bigBytes();
      let package_sha256;
      try {
        ({ hex: package_sha256, bytes: pkg } = await hashing.run(pkg, op));
      } catch (e) {
        if (e === GONE || st.gone) return;
        if (e === CANCELLED) {
          tell(busyText(st.loc).cancelledSave); // dirty stays; the next edit schedules the save again
          return;
        }
        console.error("ddc editor: the package was not checked", e);
        tell(`Not saved: ${String(e?.message ?? e).slice(0, 300)}`);
        retryLater();
        return;
      }
      op.step("send", {}, null, true);
      const r = await ask({ type: "save", package: pkg, package_bytes: pkg.length, package_sha256 }, [pkg.buffer], replyMs());
      if (st.gone) return;
      if (r.ok) {
        tell("");
        clearTimeout(st.noteTimer);
        if (st.open === o) {
          st.base = r.draft?.updated_at ?? null;
          st.stored = st.draftId === id;
          if (st.chatUsed) queueErp();
        }
        if (st.quiet === rev) ed.mark_saved?.(); // else it would mark the package of a later copy
        // the project may have been opened on a new revision meanwhile: its draft keeps its own id
        if (r.draft?.revision_id && st.draftId === id) st.draftId = r.draft.revision_id;
        // an edit while the save was out keeps it dirty and saves again
        if (st.open !== o) {
          // another project is open: nothing here belongs to it
        } else if (ed.revision() === rev) {
          setDirty(false);
          clearTimeout(st.copyTimer);
          st.copied = -1;
          await forget(ownKey(o));
          if (st.from) await snaps.del(st.from);
          st.from = null;
        } else {
          st.dirtyAt = Date.now();
          st.copied = -1; // the copy names the draft it builds on, and that is this save now
          copySoon();
          schedule(AUTOSAVE_MS);
        }
      } else if (!FINAL.has(r.error?.code) && !draftChanged(r.error)) {
        retryLater();
      } else {
        console.error("ddc editor: the ERP refused the draft", r.error);
        tell(`Not saved: ${String(r.error?.message || r.error?.code).slice(0, 300)}`);
      }
    } finally {
      op.end();
      st.saving = false;
    }
  }

  // reads asked at once share one line, a host may answer them in turn or all at the end: each may
  // stay silent as long as all reads in flight in turn, counted from the last answer to any of them
  const reads = new Set(); // restarts the clock of each read in flight

  async function readFile(path) {
    let timer, late = false;
    const answer = ask({ type: "read_file", path });
    const id = `r${st.req}`;
    const give = () => {
      late = true;
      st.waiting.get(id)?.({ ok: false, error: { code: "network", message: "the ERP did not answer" } });
      st.waiting.delete(id);
    };
    const arm = () => {
      clearTimeout(timer);
      timer = setTimeout(give, replyMs() * reads.size);
    };
    reads.add(arm);
    reads.forEach((a) => a());
    const r = await answer;
    clearTimeout(timer);
    reads.delete(arm);
    if (!late) reads.forEach((a) => a());
    if (!r.ok) throw new Error(`${path}: ${r.error?.message || r.error?.code || "not read"}`);
    return bytesOf(r.bytes);
  }

  /** The ERP bar carries the title row when `open.ui.title_bar` is false; undo and redo there follow `state`. */
  function hostUi(m) {
    st.hosted = m.ui?.title_bar === false;
    ed.set_hosted(st.hosted);
    st.undo = null;
    tellState();
  }

  function tellState() {
    if (!st.hosted || st.gone) return;
    let s;
    try { s = JSON.parse(ed.undo_state()); } catch { return; }
    if (st.undo && st.undo.undo === s.undo && st.undo.redo === s.redo) return;
    st.undo = s;
    post({ type: "state", undo: s.undo, redo: s.redo });
  }

  function applyMode() {
    const view = !editable();
    ed.allow_touch_edit?.(touchMode());
    if (view !== ed.view_only()) ed.set_view_only(view); // switching clears the selection
    sayLookOnly();
  }

  /** Who may edit the project but only looks because of the device reads so, once per page, and may edit all the same. */
  function sayLookOnly() {
    if (!touchMode()) {
      st.look?.remove();
      st.look = null;
      return;
    }
    if (st.look) return;
    const onEdit = () => {
      st.anyway = true;
      if (st.open && !st.loading) applyMode();
      drawSheet();
    };
    st.look = lookOnlyNote(element, { lang: st.loc, dark: st.dark, onEdit, onClose: () => (st.lookClosed = true) });
    showLook();
  }

  /** Open again while edits wait to be saved: the model stays. After a revision made from this very
   * draft they become the next draft on it; on another person's revision they keep their old parent,
   * so the ERP refuses the revision instead of one side overwriting the other. */
  async function keepEdits(m) {
    const gen = ++st.opens;
    const tip = m.revision;
    if (tip && tip.revision_id === st.draftId) {
      clearTimeout(st.timer);
      st.saveDue = false;
      copySoon();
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
        onLeave(); // nothing is written from here on
        st.broken = true;
        st.open = m;
        tell("Not saved: the new revision could not be read. The latest edits are only on this screen.");
        return applyMode();
      }
      st.draftId = newId();
      st.stored = false;
    }
    st.open = m;
    st.loc = m.locale || "en";
    ed.set_erp(JSON.stringify(m.erp || {}));
    queueErp();
    ed.set_locale(m.locale || "en");
    ed.set_theme(m.theme === "dark" ? "dark" : "light");
    hostUi(m);
    applyMode();
    st.copied = -1; // the copy names the revision it builds on
    copySoon();
    schedule(AUTOSAVE_MS);
  }

  /** The last file is in: the load that follows holds the page, so Cancel is off and the card is drawn first. */
  async function loadStep(op, gen) {
    if (op.cancelled) throw CANCELLED;
    op.step("load", {}, null, true);
    if (op.shown) await frame();
  }

  async function onOpen(m) {
    if (st.open?.project.id === m.project.id && st.dirty && !st.broken && !st.loading) return keepEdits(m);
    onLeave(); // unsaved edits of the project that was open
    clearTimeout(st.copyTimer);
    clearTimeout(st.noteTimer);
    st.copied = -1;
    st.built = st.from = null;
    st.base = m.draft?.updated_at ?? null;
    let stored = null;
    st.opens++;
    st.asking?.remove();
    st.asking = null;
    st.open = m;
    st.stored = st.chatUsed = false;
    ed.set_erp(JSON.stringify(m.erp || {}));
    st.broken = false;
    tell("");
    const gen = (st.loading = st.opens);
    clearTimeout(st.timer);
    st.saveDue = false;
    ed.set_locale(m.locale || "en");
    ed.set_theme(m.theme === "dark" ? "dark" : "light");
    st.loc = m.locale || "en";
    st.dark = m.theme === "dark";
    ed.set_view_only(true);
    hostUi(m);
    const op = beginOp((m.revision?.files || []).reduce((n, f) => n + (f.bytes || 0), 0) >= BIG_BYTES);
    try {
      const tip = m.revision;
      const source = tip?.files?.find((f) => f.role === "source") || tip?.files?.find((f) => f.path.endsWith(".ddc"));
      const total = (source ? 1 : 0) + (tip?.files?.some((f) => f.role === "elements" || f.path === "elements.parquet") ? 1 : 0) + (m.draft ? 1 : 0);
      let read = 0;
      const rows = tip?.files?.find((f) => f.role === "elements") || tip?.files?.find((f) => f.path === "elements.parquet");
      // all reads are asked for at once (the ERP round trips overlap); each file stays a step of its
      // own, in order; Cancel gives way at once, also while the ERP is slow to answer
      const start = (path) => {
        const p = op.race(readFile(path));
        p.catch(() => {}); // a read nobody awaits (an earlier step failed) is not an unhandled rejection
        return p;
      };
      const pSrc = source ? start(source.path) : null;
      const pRows = tip && rows ? start(rows.path) : null;
      const pDraft = m.draft ? start(DRAFT_FILE) : null;
      const get = async (p, path) => {
        op.step("open", { n: ++read, total, name: path }, (read - 1) / total);
        if (op.shown) await frame(); // files that are all in already still show their steps
        return p;
      };
      const tipModel = source ? await get(pSrc, source.path) : null;
      if (gen !== st.loading || st.gone) return;
      // the draft diffs against the chain tip, and the selection carries its classes and types (view
      // mode too): rows from its elements.parquet (zstd or snappy), else from its model (no parquet, or
      // an unreadable one)
      ed.clear_parent();
      let rowsRead = false;
      if (tip && rows) {
        try {
          const parquet = await get(pRows, rows.path);
          if (gen !== st.loading || st.gone) return;
          ed.set_parent_rows(tip.revision_id, parquet);
          rowsRead = true;
        } catch (e) {
          if (e === CANCELLED) throw e;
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
        const pkg = await get(pDraft, DRAFT_FILE);
        if (gen !== st.loading || st.gone) return;
        await loadStep(op, gen);
        if (gen !== st.loading || st.gone) return;
        ed.load_package(pkg);
        stored = pkg;
        st.cost = pkg.length > quickBytes() ? QUICK_MS + 1 : 0;
        st.bigPkg = pkg.length >= bigBytes();
        st.draftId = m.draft.revision_id;
        st.stored = true;
      } else {
        if (tipModel) {
          await loadStep(op, gen);
          if (gen !== st.loading || st.gone) return;
          ed.load_model(tipModel);
        }
        st.cost = tipModel?.length > quickBytes() ? QUICK_MS + 1 : 0;
        st.bigPkg = tipModel?.length >= bigBytes();
        st.draftId = newId();
      }
      // a load resets the project: its name comes back with every open, also after a reload
      ed.set_project_name(m.project.name || "");
    } catch (e) {
      if (e === CANCELLED) {
        // nothing was loaded over the stored model: it stays as it is, and nothing may be saved from here
        if (gen === st.loading && !st.gone) {
          st.broken = true;
          tell(busyText(st.loc).cancelledOpen);
        }
        return;
      }
      console.error("ddc editor: the model was not loaded", e);
      if (gen === st.loading && !st.gone) {
        st.broken = true;
        tell("The model was not loaded, so editing is off and the stored draft is untouched. Reload the page.");
      }
    } finally {
      op.end();
      if (gen === st.loading && !st.gone) {
        st.quiet = ed.revision();
        st.loading = 0;
        st.dirty = false;
        applyMode();
        tellState();
        drawSheet();
        if (!st.broken) queueErp();
        if (!st.broken) offerRestore(m, gen, stored).catch((e) => console.warn("ddc editor: no restore offer", e));
      }
    }
  }

  ed.on_change((rev) => {
    // called from inside the editor's frame, which holds the editor: ask for undo state after it
    if (st.hosted) setTimeout(tellState, 0);
    if (st.loading || rev === st.quiet || !editable()) return;
    edited();
  });
  ed.on_select((json) => {
    const list = JSON.parse(json);
    st.picked = list.length;
    st.say = "";
    drawSheet();
    post({ type: "select", elements: list.slice(0, 5000) });
  });
  const stopTouch = attachTouch(element, canvas);
  // the AI panel's provider is the ERP: its own AI settings (chat) or brief_from_text; no AI service is called here
  ed.set_ai_host(async (reqText) => {
    const req = JSON.parse(reqText);
    if (st.open?.ai?.chat) return JSON.stringify(await erpChat(req));
    if (req.op === "models") return JSON.stringify({ bridge: AI_WIRE, models: ["erp"] });
    const done = draftResult(req);
    if (done) {
      const text = done.is_error ? replyText(st.loc, "draftFailed", { why: String(done.content).slice(0, 500) }) : replyText(st.loc, "drafted");
      return JSON.stringify({ bridge: AI_WIRE, text, tool_calls: [], finish: "stop" });
    }
    if (!st.open?.ai?.available) return JSON.stringify(aiReply({ status: "unavailable" }, null, null, st.loc));
    const text = lastUserText(req);
    if (!text) return JSON.stringify({ bridge: AI_WIRE, error: { kind: "blocked", message: replyText(st.loc, "describe") } });
    const r = await ask({ type: "ai_request", action: "brief_from_text", text });
    let call = null;
    if (r.status === "confirmed" && r.brief && !st.gone) {
      try {
        call = JSON.parse(ed.brief_tool_call(JSON.stringify(r.brief)));
      } catch (e) {
        call = { error: String(e).slice(0, 300) };
      }
    }
    return JSON.stringify(aiReply(r, call, new Set((req.tools || []).map((t) => t.name)), st.loc));
  });
  // what the ERP holds about the project (estimate, rule findings, revision status), for the AI's
  // read-only tool: asked at open and, once the chat is in use, after a save
  const erpTopics = () => (st.open?.ai?.chat ? st.open.erp?.read || [] : []).filter((t) => ["estimate", "rules", "revision"].includes(t));
  function queueErp() {
    if (st.erpTimer || st.gone || !erpTopics().length) return;
    if (st.erpBusy === st.opens) { // one at a time: an older answer never follows a newer one
      st.erpAgain = true;
      return;
    }
    st.erpTimer = setTimeout(askErp, Math.max(0, st.erpLast + erpGapMs() - Date.now()));
  }
  async function askErp() {
    st.erpTimer = 0;
    const [gen, topics] = [st.opens, erpTopics()];
    if (st.gone || !topics.length) return;
    st.erpLast = Date.now();
    st.erpBusy = gen;
    st.erpAgain = false;
    const r = await ask({ type: "erp_query", topics, ...(st.stored && st.draftId ? { draft_revision_id: st.draftId } : {}) }, undefined, replyMs());
    // an answer for another project tells nothing
    if (st.gone || gen !== st.opens) return;
    st.erpBusy = 0;
    ed.set_erp_state(JSON.stringify(r.ok ? { estimate: r.estimate, rules: r.rules, revision: r.revision } : { failed: true }));
    if (st.erpAgain) queueErp();
  }
  async function erpChat(req) {
    if (!st.open?.ai?.available) return aiReply({ status: "unavailable" }, null, null, st.loc);
    const action = req.op === "models" ? "models" : "chat";
    if (action === "chat") st.chatUsed = true;
    const request = { ...req, bridge: AI_WIRE, op: action };
    if (new TextEncoder().encode(JSON.stringify(request)).length > MAX_AI_REQUEST) {
      return { bridge: AI_WIRE, error: { kind: "http", status: 413, message: "request over 2 MB" } };
    }
    const r = await ask({ type: "ai_request", action, request });
    if (r.reply && typeof r.reply === "object") return r.reply;
    return aiReply(r.status === "confirmed" ? { status: "failed" } : r, null, null, st.loc);
  }
  // a hidden tab may be closed without another event
  const onAway = () => {
    // a hidden page draws no frame, so the editor may not tell of its last edit
    if (!st.gone && !st.loading && !st.dirty && canWrite() && ed.revision() !== st.quiet) edited();
    onLeave(true);
  };
  const onHide = () => (globalThis.document?.visibilityState === "visible" ? undefined : onAway());
  window.addEventListener("pagehide", onAway);
  window.addEventListener("visibilitychange", onHide);
  window.addEventListener("beforeunload", onBeforeLeave);
  const onResize = () => {
    if (st.open && !st.loading) applyMode();
    drawSheet();
  };
  window.addEventListener("resize", onResize);

  function refuse(supported) {
    st.refused = true;
    ed.set_view_only(true);
    sayLookOnly();
    const note = document.createElement("div");
    note.setAttribute("role", "alert");
    note.style.cssText = NOTE_CSS;
    note.textContent = replyText(st.loc, "refuse", { ours: BRIDGE, theirs: (supported || []).join(", ") || replyText(st.loc, "none") });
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
          if (st.look && !st.lookClosed) {
            st.look.remove();
            st.look = null;
            sayLookOnly();
          }
          drawSheet();
          ed.set_locale(msg.locale || "en");
          ed.set_theme(msg.theme === "dark" ? "dark" : "light");
          break;
        case "command":
          if (st.hosted) ed.run_command(String(msg.id || ""));
          tellState();
          break;
        case "select":
          st.picked = ed.select_keys(JSON.stringify((msg.elements || []).map((e) => e.element_key)));
          drawSheet();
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
      onLeave();
      st.gone = true;
      clearTimeout(st.timer);
      clearTimeout(st.erpTimer);
      clearTimeout(st.copyTimer);
      clearTimeout(st.noteTimer);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("keydown", onKey);
      st.op?.end();
      hashing.close();
      stopTouch();
      st.sheet?.box.remove();
      st.look?.remove();
      window.removeEventListener("pagehide", onAway);
      window.removeEventListener("visibilitychange", onHide);
      window.removeEventListener("beforeunload", onBeforeLeave);
      releaseTab();
      channel?.close();
      snaps.close();
      st.asking?.remove();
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
