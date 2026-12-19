// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The browser's side of [`super`]: dialogs, dropped files, reading in parts, writing in place.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};

use super::*;
use crate::file_pick::{later_on_ui, wake};
use crate::jobs::{Progress, Watch, CANCELLED};

/// Bytes read in one go; between two parts the card moves and Cancel is heard.
const PART: f64 = 8_388_608.0;
const READ: &[&str] = &["job.stage.read"];

struct Handle {
    project: u64,
    file: JsValue,
    name: String,
}

struct Reading {
    watch: Watch,
    name: String,
}

thread_local! {
    static HANDLE: RefCell<Option<Handle>> = const { RefCell::new(None) };
    static FILES: RefCell<HashMap<PathBuf, web_sys::File>> = RefCell::new(HashMap::new());
    static COUNT: Cell<u64> = const { Cell::new(0) };
    static READING: RefCell<Option<Reading>> = const { RefCell::new(None) };
    static LISTENS: Cell<bool> = const { Cell::new(false) };
    static QUIET: Cell<u32> = const { Cell::new(0) };
    static DROPPED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

fn get(o: &JsValue, key: &str) -> JsValue {
    Reflect::get(o, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn set(o: &JsValue, key: &str, v: &JsValue) {
    let _ = Reflect::set(o, &key.into(), v);
}

fn text(e: &JsValue) -> String {
    get(e, "message").as_string().or_else(|| e.as_string()).unwrap_or_else(|| "refused by the browser".into())
}

/// Calls the method `name` of `o` and waits for its promise.
async fn call(o: &JsValue, name: &str, arg: Option<&JsValue>) -> Result<JsValue, JsValue> {
    let f: Function = get(o, name).dyn_into()?;
    let r = match arg {
        Some(x) => f.call1(o, x),
        None => f.call0(o),
    }?;
    JsFuture::from(Promise::resolve(&r)).await
}

/// Where the project `project` goes. Asked once: the browser shows its save dialog where it has
/// one, and the picked file is written again by later saves.
pub fn place(
    a: &mut EditorApp,
    project: u64,
    name: String,
    ask: bool,
    then: impl FnOnce(&mut EditorApp, Place) + Send + 'static,
) {
    if !ask {
        let same = HANDLE.with(|h| h.borrow().as_ref().filter(|h| h.project == project).map(|h| h.name.clone()));
        if let Some(n) = same {
            return then(a, Place::File(n));
        }
    }
    let win: JsValue = match web_sys::window() {
        Some(w) if get(&w, "showSaveFilePicker").is_function() => w.into(),
        _ => return then(a, Place::Download(name)),
    };
    let (opts, kind, accept): (JsValue, JsValue, JsValue) =
        (Object::new().into(), Object::new().into(), Object::new().into());
    let ext = format!(".{}", ddc_model::PROJECT_EXT);
    set(&accept, "application/octet-stream", &Array::of1(&ext.into()));
    set(&kind, "accept", &accept);
    set(&opts, "types", &Array::of1(&kind));
    set(&opts, "suggestedName", &name.as_str().into());
    spawn_local(async move {
        let place = match call(&win, "showSaveFilePicker", Some(&opts)).await {
            Ok(file) => {
                let name = get(&file, "name").as_string().unwrap_or(name);
                HANDLE.with(|h| *h.borrow_mut() = Some(Handle { project, file, name: name.clone() }));
                Place::File(name)
            }
            Err(e) if get(&e, "name").as_string().as_deref() == Some("AbortError") => Place::Cancelled,
            // not allowed here (a page inside another site): the download always works
            Err(_) => Place::Download(name),
        };
        later_on_ui(move |a| then(a, place));
    });
}

async fn write(file: JsValue, data: Uint8Array) -> Result<(), JsValue> {
    let w = call(&file, "createWritable", None).await?;
    if let Err(e) = call(&w, "write", Some(&data)).await {
        let _ = call(&w, "abort", None).await;
        return Err(e);
    }
    // the old file is replaced here, all at once
    call(&w, "close", None).await.map(drop)
}

pub fn put(
    a: &mut EditorApp,
    to: Place,
    bytes: Vec<u8>,
    then: impl FnOnce(&mut EditorApp, Result<(), String>) + Send + 'static,
) {
    let file = HANDLE.with(|h| h.borrow().as_ref().map(|h| h.file.clone()));
    match (to, file) {
        (Place::File(_), Some(file)) => {
            let data = Uint8Array::from(&bytes[..]);
            drop(bytes);
            spawn_local(async move {
                let r = write(file, data).await.map_err(|e| {
                    // the next save asks for a place again
                    HANDLE.with(|h| *h.borrow_mut() = None);
                    text(&e)
                });
                later_on_ui(move |a| then(a, r));
            });
        }
        (Place::File(n) | Place::Download(n), _) => {
            let r = crate::web_files::download(&n, &bytes);
            then(a, r);
        }
        (Place::Cancelled, _) => then(a, Ok(())),
    }
}

/// A path for a file of the browser: `<folder of its own>/<name>`.
fn announce(f: web_sys::File) -> PathBuf {
    let n = COUNT.get() + 1;
    COUNT.set(n);
    let p = PathBuf::from(format!("/files/{n}")).join(f.name().replace(['/', '\\'], "_"));
    ddc_model::webfs::announce(&p, f.size() as u64, f.last_modified().max(0.0) as u64);
    FILES.with(|m| m.borrow_mut().insert(p.clone(), f));
    p
}

fn files(list: Option<web_sys::FileList>) -> Vec<web_sys::File> {
    list.map(|l| (0..l.length()).filter_map(|i| l.get(i)).collect()).unwrap_or_default()
}

/// The browser's own file behind `path`.
pub fn file_of(path: &Path) -> Option<web_sys::File> {
    FILES.with(|m| m.borrow().get(path).cloned())
}

/// Once per frame. The bytes of chosen files go once nothing has held them for a while; the
/// browser keeps its file, so `read_then` can read it again.
pub fn let_go(held: bool) {
    const FRAMES: u32 = 60;
    const SMALL: u64 = 1 << 20;
    QUIET.set(if held { 0 } else { QUIET.get().saturating_add(1) });
    if QUIET.get() == FRAMES {
        ddc_model::webfs::release_all(Path::new("/files"), SMALL);
    }
}

pub fn unread(path: &Path) -> bool {
    file_of(path).is_some() && ddc_model::webfs::File::open(path).is_err()
}

/// Asks for files with the browser's dialog. `lazy`: the formats of the import worker are not
/// read yet. `None`: the dialog was closed, or a file could not be read (the reason was said).
pub fn choose(
    a: &mut EditorApp,
    exts: &[String],
    many: bool,
    lazy: bool,
    then: impl FnOnce(&mut EditorApp, Option<Vec<PathBuf>>) + Send + 'static,
) {
    let accept = exts.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(",");
    if let Err(e) = ask(&accept, many, lazy, then) {
        a.ed.status = Some(text(&e));
    }
}

fn ask(
    accept: &str,
    many: bool,
    lazy: bool,
    then: impl FnOnce(&mut EditorApp, Option<Vec<PathBuf>>) + Send + 'static,
) -> Result<(), JsValue> {
    let doc = web_sys::window().and_then(|w| w.document()).ok_or(JsValue::NULL)?;
    let input: web_sys::HtmlInputElement = doc.create_element("input")?.unchecked_into();
    input.set_type("file");
    input.set_accept(accept);
    input.set_multiple(many);
    input.set_attribute("style", "display:none")?;
    doc.body().ok_or(JsValue::NULL)?.append_child(&input)?;
    let el = input.clone();
    let mut then = Some(then);
    let on = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        let Some(then) = then.take() else { return };
        let picked = files(el.files());
        el.remove();
        let paths: Vec<PathBuf> = picked.into_iter().map(announce).collect();
        later_on_ui(move |a| {
            if paths.is_empty() {
                return then(a, None);
            }
            let now = paths.iter().filter(|p| !(lazy && heavy(p))).cloned().collect();
            read_then(a, now, move |a, ok| then(a, ok.then_some(paths)));
        });
    });
    let f = on.as_ref().unchecked_ref();
    input.add_event_listener_with_callback("change", f)?;
    input.add_event_listener_with_callback("cancel", f)?;
    // one small closure per dialog: it must outlive this call
    on.forget();
    input.click();
    Ok(())
}

async fn read(f: web_sys::File, ctl: &Progress, before: u64) -> Result<Vec<u8>, String> {
    let size = f.size();
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(size as usize).map_err(|_| "out of memory".to_string())?;
    let mut at = 0.0;
    while at < size {
        if ctl.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let part = f.slice_with_f64_and_f64(at, (at + PART).min(size)).map_err(|e| text(&e))?;
        let buf = JsFuture::from(part.array_buffer()).await.map_err(|e| text(&e))?;
        let buf = Uint8Array::new(&buf);
        if buf.length() == 0 {
            return Err("the file changed while it was read".into());
        }
        let n = out.len();
        out.resize(n + buf.length() as usize, 0);
        buf.copy_to(&mut out[n..]);
        at += f64::from(buf.length());
        ctl.set(before + at as u64);
        wake();
    }
    Ok(out)
}

/// Reads the files that were only announced, with a card. `then` gets false after a Cancel, a
/// failure or a file too big for the page; the reason is already said.
pub fn read_then(a: &mut EditorApp, files: Vec<PathBuf>, then: impl FnOnce(&mut EditorApp, bool) + Send + 'static) {
    let todo: Vec<(PathBuf, web_sys::File)> =
        files.into_iter().filter(|p| unread(p)).filter_map(|p| file_of(&p).map(|f| (p, f))).collect();
    if todo.is_empty() {
        return then(a, true);
    }
    if READING.with(|r| r.borrow().is_some()) {
        a.ed.status = Some(a.sh.cat.t("job.busy"));
        return then(a, false);
    }
    if let Some((p, f)) = todo.iter().find(|(_, f)| f.size() as u64 > MAX_READ) {
        too_big(a, p, f.size() as u64, MAX_READ);
        return then(a, false);
    }
    QUIET.set(0);
    let ctl = Progress::new();
    ctl.phase(READ[0], 0.0, 1.0);
    ctl.set_bytes(true);
    ctl.set_total(todo.iter().map(|t| t.1.size() as u64).sum());
    let name = shown(&todo[0].0);
    READING.with(|r| *r.borrow_mut() = Some(Reading { watch: Watch::new("job.title.open", ctl.clone()), name }));
    spawn_local(async move {
        let (mut before, mut bad) = (0, None);
        for (p, f) in todo {
            let size = f.size() as u64;
            READING.with(|r| {
                if let Some(r) = r.borrow_mut().as_mut() {
                    r.name = shown(&p);
                }
            });
            match read(f, &ctl, before).await {
                Ok(b) => ddc_model::webfs::fill(&p, b),
                Err(e) => {
                    bad = Some((p, e));
                    break;
                }
            }
            before += size;
        }
        READING.with(|r| *r.borrow_mut() = None);
        later_on_ui(move |a| {
            let ok = bad.is_none();
            if let Some((p, e)) = bad {
                let msg = if e == CANCELLED {
                    a.sh.cat.t("job.cancelled")
                } else {
                    a.sh.cat.tf("web_files.read_failed", &[("name", &shown(&p)), ("why", &e)])
                };
                a.ed.status = Some(msg.clone());
                a.sh.toasts.push(ddc_ui::notify::Level::Warning, msg, None);
            }
            then(a, ok);
        });
    });
}

pub fn reading(_a: &EditorApp) -> Option<crate::jobs::JobView> {
    READING.with(|r| r.borrow().as_ref().map(|r| r.watch.view(READ, Some(r.name.clone()))))
}

pub fn stop_reading(_a: &mut EditorApp) {
    READING.with(|r| {
        if let Some(r) = r.borrow().as_ref() {
            r.watch.ctl.cancel();
        }
    });
}

/// Files dropped on the window and read since the last frame.
pub fn take_dropped() -> Vec<PathBuf> {
    DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()))
}

/// Takes dropped files before the toolkit does: it would hold a big file three times and say
/// nothing while it reads. Called every frame, listens once.
pub fn listen_drops() {
    if !LISTENS.replace(true) {
        let _ = listen();
    }
}

fn listen() -> Result<(), JsValue> {
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    let on = Closure::<dyn FnMut(web_sys::DragEvent)>::new(move |e: web_sys::DragEvent| {
        let dropped = files(e.data_transfer().and_then(|d| d.files()));
        let canvas = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlCanvasElement>().ok());
        let (Some(canvas), false) = (canvas, dropped.is_empty()) else { return };
        e.prevent_default();
        e.stop_propagation();
        // the toolkit still shows the files it saw over the window: it never gets this drop
        if let Ok(out) = web_sys::Event::new("dragleave") {
            let _ = canvas.dispatch_event(&out);
        }
        let paths: Vec<PathBuf> = dropped.into_iter().map(announce).collect();
        later_on_ui(move |a| {
            let now = paths.iter().filter(|p| !heavy(p)).cloned().collect();
            read_then(a, now, move |_, ok| {
                if ok {
                    DROPPED.with(|d| d.borrow_mut().extend(paths));
                    wake();
                }
            });
        });
    });
    win.add_event_listener_with_callback_and_bool("drop", on.as_ref().unchecked_ref(), true)?;
    on.forget();
    Ok(())
}
