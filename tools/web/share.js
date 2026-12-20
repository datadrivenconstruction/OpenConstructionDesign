// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Read-only share links and "open your own IFC" for the browser editor. Everything stays in the
// browser: a link carries the model packed in its #hash (never sent to the server), a bigger model
// is handed over as a .ddc file the recipient drops on the viewer. Host pages call `mount(ed)`.

/** Longest #m= text put in a link; browsers and chat apps cut longer ones. Bigger models go as a file. */
export const LINK_MAX = 1_500_000;
/** Above this an IFC is read only after the user agrees: a tab holds about five times the file. */
export const IFC_WARN = 150 * 1024 * 1024;
const HASH = "#m=";
const VIEW_EXT = /\.(ddc)$/i;

const T = {
  en: { share: "Share", shareTip: "Copy a read-only link: the model travels inside the link, nothing is uploaded",
    copied: "Link copied. Whoever opens it can look, measure and read properties, not edit.",
    tooBig: "The model is too big for a link. Saved {name}: send the file, the recipient opens the link and drops it.",
    open: "Open IFC", openTip: "Open your own IFC file. It is read in this browser, never uploaded",
    drop: "Drop an IFC or .ddc file to open it here", reading: "Reading file", parsing: "Reading IFC entities",
    building: "Building the model", showing: "Opening the model", cancel: "Cancel", close: "Close",
    retry: "Choose another file", big: "{size} is a large file: the tab may need {mem} of memory and a few minutes. Open it anyway?",
    notIfc: "This is not an IFC file (it has no ISO-10303-21 header).", failed: "The file could not be opened",
    noMem: "The browser ran out of memory. Try a smaller file or the desktop app.", stopped: "Stopped.",
    viewOnly: "Read-only shared model", done: "{n} elements: {walls} walls, {slabs} slabs, {comps} components" },
  de: { share: "Teilen", shareTip: "Schreibgeschützten Link kopieren: das Modell steckt im Link, nichts wird hochgeladen",
    copied: "Link kopiert. Empfänger können ansehen, messen und Eigenschaften lesen, nicht bearbeiten.",
    tooBig: "Das Modell ist zu groß für einen Link. {name} gespeichert: Datei senden, der Empfänger öffnet den Link und zieht sie hinein.",
    open: "IFC öffnen", openTip: "Eigene IFC-Datei öffnen. Sie wird im Browser gelesen, nie hochgeladen",
    drop: "IFC- oder .ddc-Datei hier ablegen", reading: "Datei lesen", parsing: "IFC-Entitäten lesen",
    building: "Modell aufbauen", showing: "Modell öffnen", cancel: "Abbrechen", close: "Schließen",
    retry: "Andere Datei wählen", big: "{size} ist groß: der Tab braucht etwa {mem} Speicher und einige Minuten. Trotzdem öffnen?",
    notIfc: "Keine IFC-Datei (kein ISO-10303-21-Kopf).", failed: "Die Datei konnte nicht geöffnet werden",
    noMem: "Dem Browser ist der Speicher ausgegangen. Kleinere Datei oder Desktop-App verwenden.", stopped: "Abgebrochen.",
    viewOnly: "Geteiltes Modell, nur ansehen", done: "{n} Elemente: {walls} Wände, {slabs} Decken, {comps} Bauteile" },
  es: { share: "Compartir", shareTip: "Copiar un enlace de solo lectura: el modelo va dentro del enlace, no se sube nada",
    copied: "Enlace copiado. Quien lo abra puede ver, medir y leer propiedades, no editar.",
    tooBig: "El modelo es demasiado grande para un enlace. Guardado {name}: envíe el archivo; el destinatario abre el enlace y lo arrastra.",
    open: "Abrir IFC", openTip: "Abrir su propio IFC. Se lee en este navegador, nunca se sube",
    drop: "Suelte un archivo IFC o .ddc para abrirlo aquí", reading: "Leyendo el archivo", parsing: "Leyendo entidades IFC",
    building: "Construyendo el modelo", showing: "Abriendo el modelo", cancel: "Cancelar", close: "Cerrar",
    retry: "Elegir otro archivo", big: "{size} es un archivo grande: la pestaña puede necesitar {mem} de memoria y unos minutos. ¿Abrir de todos modos?",
    notIfc: "No es un archivo IFC (falta la cabecera ISO-10303-21).", failed: "No se pudo abrir el archivo",
    noMem: "El navegador se quedó sin memoria. Pruebe un archivo menor o la aplicación de escritorio.", stopped: "Detenido.",
    viewOnly: "Modelo compartido de solo lectura", done: "{n} elementos: {walls} muros, {slabs} losas, {comps} componentes" },
  ar: { share: "مشاركة", shareTip: "نسخ رابط للعرض فقط: النموذج داخل الرابط ولا يُرفع شيء",
    copied: "تم نسخ الرابط. يمكن لمن يفتحه العرض والقياس وقراءة الخصائص دون تعديل.",
    tooBig: "النموذج أكبر من أن يوضع في رابط. حُفظ {name}: أرسل الملف، ويفتح المستلم الرابط ويسحبه إليه.",
    open: "فتح IFC", openTip: "افتح ملف IFC الخاص بك. يُقرأ في هذا المتصفح ولا يُرفع أبدًا",
    drop: "أفلت ملف IFC أو ‎.ddc‎ لفتحه هنا", reading: "قراءة الملف", parsing: "قراءة كيانات IFC",
    building: "بناء النموذج", showing: "فتح النموذج", cancel: "إلغاء", close: "إغلاق",
    retry: "اختر ملفًا آخر", big: "{size} ملف كبير: قد تحتاج علامة التبويب إلى {mem} من الذاكرة وبضع دقائق. هل تريد فتحه؟",
    notIfc: "هذا ليس ملف IFC (لا يحتوي على ترويسة ISO-10303-21).", failed: "تعذّر فتح الملف",
    noMem: "نفدت ذاكرة المتصفح. جرّب ملفًا أصغر أو تطبيق سطح المكتب.", stopped: "تم الإيقاف.",
    viewOnly: "نموذج مشترك للعرض فقط", done: "{n} عنصرًا: {walls} جدران، {slabs} بلاطات، {comps} مكونات" },
  ja: { share: "共有", shareTip: "閲覧専用リンクをコピー: モデルはリンク内にあり、アップロードされません",
    copied: "リンクをコピーしました。開いた人は表示・計測・プロパティ確認ができ、編集はできません。",
    tooBig: "モデルがリンクには大きすぎます。{name} を保存しました: ファイルを送り、受信者はリンクを開いてドロップします。",
    open: "IFC を開く", openTip: "自分の IFC ファイルを開く。このブラウザ内で読み込まれ、アップロードされません",
    drop: "IFC または .ddc ファイルをここにドロップ", reading: "ファイル読み込み", parsing: "IFC エンティティ解析",
    building: "モデル構築", showing: "モデルを開く", cancel: "キャンセル", close: "閉じる",
    retry: "別のファイルを選ぶ", big: "{size} は大きなファイルです: タブに約 {mem} のメモリと数分が必要です。開きますか?",
    notIfc: "IFC ファイルではありません (ISO-10303-21 ヘッダーがありません)。", failed: "ファイルを開けませんでした",
    noMem: "ブラウザのメモリが不足しました。小さいファイルかデスクトップ版をお試しください。", stopped: "停止しました。",
    viewOnly: "共有モデル (閲覧専用)", done: "{n} 要素: 壁 {walls}、スラブ {slabs}、部材 {comps}" },
};

function texts(lang) {
  const t = T[(lang || "").slice(0, 2)] || T.en;
  return (k, v = {}) => (t[k] ?? T.en[k]).replace(/\{(\w+)\}/g, (_, n) => v[n] ?? "");
}

export const mb = (n) => (n >= 1024 ** 3 ? `${(n / 1024 ** 3).toFixed(1)} GB` : `${Math.max(0.1, n / 1024 ** 2).toFixed(1)} MB`);

async function through(bytes, stream) {
  return new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());
}

/** `.ddc` bytes → gzip → base64url, for the part of a link after `#m=`. */
export async function pack(bytes) {
  const z = await through(bytes, new CompressionStream("gzip"));
  let s = "";
  for (let i = 0; i < z.length; i += 0x8000) s += String.fromCharCode.apply(null, z.subarray(i, i + 0x8000));
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Inverse of `pack`; throws on a damaged or cut link. */
export async function unpack(text) {
  const b = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
  const z = new Uint8Array(b.length);
  for (let i = 0; i < b.length; i++) z[i] = b.charCodeAt(i);
  return through(z, new DecompressionStream("gzip"));
}

/** The packed model of a shared link (`#m=...`), or null. */
export const sharedIn = (hash) => (hash?.startsWith(HASH) ? hash.slice(HASH.length) : null);

/** A view link for the editor's model, or a `.ddc` file to hand over when it does not fit a link. */
export async function shareOf(ed, page = location, name = "model", max = LINK_MAX) {
  const bytes = ed.save_model();
  const packed = await pack(bytes);
  const url = new URL(page.href);
  url.search = "?view";
  if (packed.length <= max) {
    url.hash = HASH.slice(1) + packed;
    return { url: url.href, chars: packed.length };
  }
  url.hash = "";
  return { url: url.href, file: new Blob([bytes], { type: "application/octet-stream" }), name: `${name}.ddc` };
}

/** True when the page was opened from a share link: the model is shown read-only. */
export async function openShared(ed, hash = location.hash) {
  const packed = sharedIn(hash);
  if (!packed) return false;
  ed.set_view_only(true);
  ed.load_model(await unpack(packed));
  return true;
}

/** First bytes say IFC (STEP header) or a zip that may hold one. */
export function looksIfc(head) {
  if (head[0] === 0x50 && head[1] === 0x4b) return true;
  const s = new TextDecoder().decode(head.subarray(0, 64)).replace(/^\uFEFF/, "").trimStart();
  return s.startsWith("ISO-10303-21");
}

/** Reads `file` in parts so the reading has a count and can stop. */
async function readAll(file, signal, onBytes) {
  const out = new Uint8Array(file.size);
  const r = file.stream().getReader();
  let at = 0;
  for (;;) {
    if (signal?.aborted) {
      r.cancel();
      throw new DOMException("stopped", "AbortError");
    }
    const { done, value } = await r.read();
    if (done) break;
    out.set(value, at);
    at += value.length;
    onBytes(at);
  }
  return out;
}

/**
 * IFC file → `.ddc` bytes, in a worker so the page stays live and Cancel stops it at once.
 * `onPhase(phase, detail)`: reading {bytes,total}, parsing, building {summary}, done.
 */
export async function ifcToDdc(file, { signal, onPhase = () => {}, worker = "./ifc_worker.js" } = {}) {
  const bytes = await readAll(file, signal, (n) => onPhase("reading", { bytes: n, total: file.size }));
  if (!looksIfc(bytes)) throw Object.assign(new Error("not ifc"), { code: "notIfc" });
  onPhase("parsing", { bytes: bytes.length });
  const w = new Worker(new URL(worker, import.meta.url), { type: "module" });
  return new Promise((resolve, reject) => {
    const stop = () => {
      w.terminate();
      reject(new DOMException("stopped", "AbortError"));
    };
    signal?.addEventListener("abort", stop, { once: true });
    const end = (f) => (v) => {
      signal?.removeEventListener("abort", stop);
      w.terminate();
      f(v);
    };
    w.onerror = (e) => end(reject)(new Error(e.message || "worker failed"));
    w.onmessage = ({ data }) => {
      if (data.phase === "error") return end(reject)(Object.assign(new Error(data.message), { code: data.code }));
      if (data.phase === "done") return end(resolve)({ ddc: data.ddc, summary: data.summary });
      onPhase(data.phase, data);
    };
    w.postMessage({ bytes }, [bytes.buffer]);
  });
}

const CSS = `
.ddcs-drop[hidden],.ddcs-err[hidden],.ddcs-box button[hidden]{display:none}
.ddcs-bar{position:fixed;inset-block-start:8px;inset-inline-end:8px;display:flex;gap:6px;z-index:20;font:13px system-ui,sans-serif}
.ddcs-bar button,.ddcs-box button{font:inherit;padding:6px 12px;border-radius:6px;border:1px solid #8884;background:#fff;color:#222;cursor:pointer}
.ddcs-bar button:hover,.ddcs-box button:hover{background:#eef3ff}.ddcs-bar button:disabled{opacity:.5;cursor:not-allowed}
.ddcs-bar button:focus-visible,.ddcs-box button:focus-visible{outline:2px solid #2563eb;outline-offset:1px}
.ddcs-tag{align-self:center;padding:4px 10px;border-radius:6px;background:#fde68a;color:#422}
.ddcs-drop{position:fixed;inset:0;z-index:30;display:grid;place-items:center;background:#1e3a8acc;color:#fff;font:600 20px system-ui,sans-serif;border:4px dashed #fff8}
.ddcs-shade{position:fixed;inset:0;z-index:40;display:grid;place-items:center;background:#0006}
.ddcs-box{width:min(460px,92vw);background:#fff;color:#222;border-radius:10px;padding:18px 20px;font:14px system-ui,sans-serif;box-shadow:0 8px 30px #0004}
.ddcs-box h2{font-size:16px;margin:0 0 10px;overflow-wrap:anywhere}.ddcs-box ol{margin:8px 0;padding-inline-start:20px}
.ddcs-box li{color:#888}.ddcs-box li.now{color:#222;font-weight:600}.ddcs-box li.ok{color:#15803d}
.ddcs-track{height:6px;background:#e5e7eb;border-radius:3px;overflow:hidden}.ddcs-track i{display:block;height:100%;width:0;background:#2563eb;transition:width .2s}
.ddcs-row{display:flex;justify-content:space-between;margin:6px 0;font-variant-numeric:tabular-nums}
.ddcs-err{color:#b91c1c;margin:8px 0;overflow-wrap:anywhere}.ddcs-acts{display:flex;gap:8px;justify-content:flex-end;margin-top:10px}
.ddcs-toast{position:fixed;inset-block-end:16px;inset-inline-start:50%;transform:translateX(-50%);z-index:50;max-width:min(560px,92vw);background:#111;color:#fff;padding:10px 14px;border-radius:8px;font:13px system-ui,sans-serif}
@media (prefers-color-scheme:dark){.ddcs-box,.ddcs-bar button,.ddcs-box button{background:#1f2937;color:#eee}.ddcs-box li.now{color:#fff}.ddcs-bar button:hover,.ddcs-box button:hover{background:#334155}}
@media (prefers-reduced-motion:reduce){.ddcs-track i{transition:none}}`;

function el(tag, attrs = {}, ...kids) {
  const e = Object.assign(document.createElement(tag), attrs);
  e.append(...kids);
  return e;
}

/**
 * Adds Share / Open IFC to a page that runs `ed`. Options: `lang`, `drop` (whole-page drop zone,
 * for demo and viewer pages), `share` (false hides Share), `onOpened(summary)`; tests: `confirm`,
 * `linkMax`, `ifcWarn`.
 * Returns `{ open(file), share(), shared }`.
 */
export async function mount(ed, opts = {}) {
  const t = texts(opts.lang || ed.locale?.() || navigator.language);
  const ask = opts.confirm || ((m) => window.confirm(m));
  document.head.append(el("style", { textContent: CSS }));
  const bar = el("div", { className: "ddcs-bar", id: "ddcs-bar" });
  document.body.append(bar);
  let shared = false;
  try {
    shared = await openShared(ed);
  } catch (e) {
    toast(`${t("failed")}: ${e.message || e}`);
  }
  if (shared) bar.append(el("span", { className: "ddcs-tag", id: "ddcs-view", textContent: t("viewOnly"), role: "status" }));

  const picker = el("input", { type: "file", accept: ".ifc,.ifczip,.zip,.ddc", hidden: true });
  picker.onchange = () => picker.files[0] && open(picker.files[0]);
  const openBtn = el("button", { id: "ddcs-open", textContent: t("open"), title: t("openTip") });
  openBtn.onclick = () => picker.click();
  bar.append(picker, openBtn);
  if (opts.share !== false && !shared) {
    const shareBtn = el("button", { id: "ddcs-share", textContent: t("share"), title: t("shareTip") });
    shareBtn.onclick = () => share();
    bar.append(shareBtn);
  }

  function toast(text) {
    document.querySelector(".ddcs-toast")?.remove();
    const n = el("div", { className: "ddcs-toast", role: "status", textContent: text });
    document.body.append(n);
    setTimeout(() => n.remove(), 6000);
  }

  async function share() {
    const s = await shareOf(ed, location, opts.name || "model", opts.linkMax);
    if (s.file) {
      const a = el("a", { href: URL.createObjectURL(s.file), download: s.name });
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
      await navigator.clipboard?.writeText(s.url).catch(() => {});
      toast(t("tooBig", { name: s.name }));
    } else {
      await navigator.clipboard?.writeText(s.url).catch(() => {});
      toast(t("copied"));
    }
    return s;
  }

  /** The progress dialog: phases with a tick, bar, count, seconds, Cancel; errors stay in it. */
  function dialog(title, onCancel) {
    const phases = ["reading", "parsing", "building", "showing"];
    const items = phases.map((p) => el("li", { textContent: t(p) }));
    const bar_ = el("i");
    const count = el("span"), time = el("span", { textContent: "0 s" });
    const err = el("div", { className: "ddcs-err", hidden: true, role: "alert" });
    const cancel = el("button", { id: "ddcs-cancel", textContent: t("cancel") });
    const retry = el("button", { id: "ddcs-retry", textContent: t("retry"), hidden: true });
    const track = el("div", { className: "ddcs-track", role: "progressbar", ariaValueMin: "0", ariaValueMax: "100" }, bar_);
    const box = el("div", { className: "ddcs-box", role: "dialog", ariaModal: "true", ariaLabel: title },
      el("h2", { textContent: title }), el("ol", {}, ...items), track,
      el("div", { className: "ddcs-row" }, count, time), err, el("div", { className: "ddcs-acts" }, retry, cancel));
    const shade = el("div", { className: "ddcs-shade", id: "ddcs-progress" }, box);
    document.body.append(shade);
    cancel.focus();
    const t0 = performance.now();
    const tick = setInterval(() => (time.textContent = `${Math.round((performance.now() - t0) / 1000)} s`), 250);
    const close = () => {
      clearInterval(tick);
      shade.remove();
      openBtn.focus();
    };
    cancel.onclick = () => (cancel.dataset.done ? close() : onCancel());
    retry.onclick = () => {
      close();
      picker.value = "";
      picker.click();
    };
    shade.onkeydown = (e) => e.key === "Escape" && cancel.click();
    return {
      phase(p, pct, text) {
        const i = phases.indexOf(p);
        items.forEach((li, k) => (li.className = k < i ? "ok" : k === i ? "now" : ""));
        bar_.style.width = `${Math.round(pct)}%`;
        track.ariaValueNow = String(Math.round(pct));
        count.textContent = text || "";
      },
      fail(text) {
        clearInterval(tick);
        err.textContent = text;
        err.hidden = false;
        retry.hidden = false;
        cancel.textContent = t("close");
        cancel.dataset.done = "1";
      },
      close,
    };
  }

  let busy = null;
  async function open(file) {
    if (busy) return;
    if (VIEW_EXT.test(file.name)) {
      ed.load_model(new Uint8Array(await file.arrayBuffer()));
      return { ddc: true };
    }
    if (file.size > (opts.ifcWarn ?? IFC_WARN) && !ask(t("big", { size: mb(file.size), mem: mb(file.size * 5) }))) return;
    const stop = new AbortController();
    busy = stop;
    openBtn.disabled = true;
    const d = dialog(file.name, () => stop.abort());
    try {
      const { ddc, summary } = await ifcToDdc(file, {
        signal: stop.signal,
        worker: opts.worker,
        onPhase: (p, x) => {
          if (p === "reading") d.phase(p, (60 * x.bytes) / Math.max(1, x.total), `${mb(x.bytes)} / ${mb(x.total)}`);
          else if (p === "parsing") d.phase(p, 65, mb(x.bytes));
          else if (p === "building") d.phase(p, 85, summaryText(x.summary));
        },
      });
      d.phase("showing", 95, summaryText(summary));
      await new Promise((r) => requestAnimationFrame(() => r()));
      ed.load_model(ddc);
      d.close();
      toast(summaryText(summary));
      opts.onOpened?.(summary);
      return summary;
    } catch (e) {
      if (e.name === "AbortError") return d.fail(t("stopped"));
      const m = String(e.message || e);
      d.fail(e.code === "notIfc" ? t("notIfc") : /memory|alloc|RangeError/i.test(m) ? t("noMem") : `${t("failed")}: ${m}`);
    } finally {
      busy = null;
      openBtn.disabled = false;
    }
  }

  function summaryText(s) {
    if (!s) return "";
    const comps = (s.components || 0) + (s.columns || 0) + (s.beams || 0) + (s.meshes || 0);
    const n = (s.walls || 0) + (s.slabs || 0) + (s.openings || 0) + (s.rooms || 0) + (s.roofs || 0) + (s.stairs || 0) + comps;
    return t("done", { n, walls: s.walls || 0, slabs: s.slabs || 0, comps });
  }

  if (opts.drop) {
    const zone = el("div", { className: "ddcs-drop", hidden: true, textContent: t("drop"), id: "ddcs-drop" });
    document.body.append(zone);
    let depth = 0;
    const files = (e) => [...(e.dataTransfer?.types || [])].includes("Files");
    addEventListener("dragenter", (e) => files(e) && (depth++, (zone.hidden = false)));
    addEventListener("dragleave", () => --depth <= 0 && ((depth = 0), (zone.hidden = true)));
    zone.addEventListener("dragover", (e) => e.preventDefault());
    zone.addEventListener("drop", (e) => {
      e.preventDefault();
      depth = 0;
      zone.hidden = true;
      const f = e.dataTransfer.files[0];
      if (f) open(f);
    });
  }
  return { open, share, shared };
}
