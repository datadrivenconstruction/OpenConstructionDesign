// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model files opened in the browser are read in a Web Worker: a second copy of this program with
//! its own memory takes the file and gives back a finished `.ddc`. The page keeps drawing, Cancel
//! ends the worker at once, and a file too big for it costs only the worker.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast, JsValue};

use crate::jobs::{Job, Progress, CANCELLED};
use crate::open::build::{self, Built};

type Answer = Sender<Result<Built, String>>;

const CODE: &str = r#"self.onmessage = async (e) => {
  const { glue, module, file } = e.data;
  try {
    const m = await import(glue);
    await m.default({ module_or_path: module });
    const buf = new Uint8Array(await file.arrayBuffer());
    const out = m.import_in_worker(file.name, buf, file.lastModified, (...p) => self.postMessage({ p }));
    self.postMessage({ out }, [out.buffer]);
  } catch (x) {
    self.postMessage({ bad: String((x && x.message) || x) });
  }
};"#;

thread_local! {
    static RUNNING: RefCell<Option<(web_sys::Worker, Answer)>> = const { RefCell::new(None) };
    static GLUE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Address of this program's JavaScript module, for a page where the list of loaded files does not
/// show it.
pub fn set_glue(url: &str) {
    GLUE.with(|g| *g.borrow_mut() = Some(url.to_owned()));
}

fn glue() -> Option<String> {
    GLUE.with(|g| g.borrow().clone()).or_else(|| {
        let p: JsValue = web_sys::window()?.performance()?.into();
        let f: Function = Reflect::get(&p, &"getEntriesByType".into()).ok()?.dyn_into().ok()?;
        let all: Array = f.call1(&p, &"resource".into()).ok()?.dyn_into().ok()?;
        all.iter().find_map(|e| {
            let n = Reflect::get(&e, &"name".into()).ok()?.as_string()?;
            n.split(['?', '#']).next().is_some_and(|u| u.ends_with("/ddc_web_editor.js")).then_some(n)
        })
    })
}

fn stop() -> Option<Answer> {
    let (w, tx) = RUNNING.with(|r| r.borrow_mut().take())?;
    w.terminate();
    Some(tx)
}

/// Ends the running import, its job reports the cancel.
pub fn cancel() {
    if let Some(tx) = stop() {
        let _ = tx.send(Err(CANCELLED.into()));
    }
}

fn begin(file: &web_sys::File) -> Result<web_sys::Worker, JsValue> {
    let glue = glue().ok_or_else(|| JsValue::from_str("the editor's own address is unknown"))?;
    let kind = web_sys::BlobPropertyBag::new();
    kind.set_type("text/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&Array::of1(&CODE.into()), &kind)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let opts = web_sys::WorkerOptions::new();
    opts.set_type(web_sys::WorkerType::Module);
    let w = web_sys::Worker::new_with_options(&url, &opts)?;
    let msg = Object::new();
    for (k, v) in [("glue", JsValue::from(glue)), ("module", wasm_bindgen::module()), ("file", file.clone().into())] {
        Reflect::set(&msg, &k.into(), &v)?;
    }
    w.post_message(&msg)?;
    Ok(w)
}

/// The stage `key` as the static text the cards compare with.
fn stage(key: &str) -> &'static str {
    let mut known = build::STAGES_IFC.iter().chain(build::STAGES_MESH).copied();
    known.find(|s| *s == key).unwrap_or("job.stage.read")
}

fn heard(data: &JsValue, ctl: &Progress, tx: &Answer, source: &Path) {
    let get = |k: &str| Reflect::get(data, &k.into()).unwrap_or(JsValue::UNDEFINED);
    if let Ok(p) = get("p").dyn_into::<Array>() {
        let num = |i: u32| p.get(i).as_f64().unwrap_or(0.0);
        let key = stage(&p.get(0).as_string().unwrap_or_default());
        if ctl.stage() != key {
            ctl.phase(key, num(1) as f32, num(2) as f32);
        }
        ctl.set_bytes(num(5) > 0.0);
        ctl.set_total(num(4) as u64);
        ctl.set(num(3) as u64);
        ctl.set_detail(&p.get(6).as_string().unwrap_or_default());
        return;
    }
    stop();
    let r = match get("out").dyn_into::<Uint8Array>() {
        Ok(b) => ddc_model::Model::from_bytes(&b.to_vec())
            .map(|m| Built::in_memory(m, source.to_path_buf()))
            .map_err(|e| e.to_string()),
        Err(_) => Err(reason(get("bad").as_string().unwrap_or_default())),
    };
    let _ = tx.send(r);
}

/// A worker that ran out of memory stops with an engine text nobody can act on.
fn reason(e: String) -> String {
    let dead = ["unreachable", "memory", "allocation", "out of bounds", "Out of"];
    if e.is_empty() || (e != CANCELLED && dead.iter().any(|d| e.contains(d))) {
        return crate::tr("web_files.worker_failed", &[]);
    }
    e
}

/// The same build in the page, where the browser refuses a worker: the page holds still for it.
fn in_page(path: PathBuf, tx: Answer) {
    crate::file_pick::later_on_ui(move |a| {
        let p = path.clone();
        crate::web_io::read_then(a, vec![path], move |_, ok| {
            let r = if ok { build::in_memory(&p, &Progress::new()) } else { Err(CANCELLED.into()) };
            let _ = tx.send(r.map(|m| Built::in_memory(m, p)));
        });
    });
}

/// The file behind `path` as a new project.
pub fn start(path: PathBuf) -> Job<Built> {
    let (job, tx) = Job::outside("job.title.import");
    job.ctl.phase("job.stage.read", 0.0, 0.1);
    cancel();
    let w = match crate::web_io::file_of(&path).ok_or(JsValue::NULL).and_then(|f| begin(&f)) {
        Ok(w) => w,
        Err(_) => {
            in_page(path, tx);
            return job;
        }
    };
    let (ctl, done, held) = (job.ctl.clone(), tx.clone(), tx.clone());
    let on = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
        heard(&e.data(), &ctl, &done, &path);
        crate::file_pick::wake();
    });
    w.set_onmessage(Some(on.as_ref().unchecked_ref()));
    on.forget();
    let bad = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
        stop();
        let m = Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string()).unwrap_or_default();
        let _ = tx.send(Err(reason(m)));
        crate::file_pick::wake();
    });
    w.set_onerror(Some(bad.as_ref().unchecked_ref()));
    bad.forget();
    RUNNING.with(|r| *r.borrow_mut() = Some((w, held)));
    job
}

/// Runs in the worker: the file `name` as the bytes of a new project. `on(stage, from, to, done,
/// total, bytes, detail)` hears the progress.
#[wasm_bindgen]
pub fn import_in_worker(name: &str, bytes: Vec<u8>, modified: f64, on: Function) -> Result<Vec<u8>, JsValue> {
    crate::start::link_all();
    let path = PathBuf::from("/files").join(name.replace(['/', '\\'], "_"));
    ddc_model::webfs::announce(&path, bytes.len() as u64, modified.max(0.0) as u64);
    ddc_model::webfs::fill(&path, bytes);
    ddc_io::job::watch(move |c| {
        let ((lo, hi), (done, total)) = (c.span(), c.counts());
        let row = Array::new();
        row.push(&c.stage().into());
        for n in [f64::from(lo), f64::from(hi), done as f64, total as f64, f64::from(u8::from(c.is_bytes()))] {
            row.push(&n.into());
        }
        row.push(&c.detail().into());
        let _ = on.apply(&JsValue::NULL, &row);
    });
    let m = build::in_memory(&path, &Progress::new()).map_err(|e| JsValue::from_str(&e))?;
    m.to_bytes().map_err(|e| JsValue::from_str(&e.to_string()))
}
