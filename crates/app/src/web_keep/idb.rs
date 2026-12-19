// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! [`Store`] over IndexedDB, which every current browser has without extra page headers. A copy goes
//! in parts of 1 MiB, one transaction each, so no frame waits for it; its head is written last, so
//! a copy without a head was cut short and does not count. A page holds a lock named after its
//! session: work of a page still open in another tab is not offered.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{IdbDatabase, IdbKeyRange, IdbObjectStore, IdbTransactionMode as Mode};

use super::{Event, Head, Store, Why, GENERATIONS, MAX_AGE_MS, VERSION};

const DB: &str = "ddc-editor-work";
const HEADS: &str = "heads";
const PARTS: &str = "parts";
const PART: usize = 1 << 20;

type Js<T> = Result<T, JsValue>;

struct Inner {
    session: String,
    events: RefCell<Vec<Event>>,
    ctx: egui::Context,
}

impl Inner {
    fn say(&self, e: Event) {
        self.events.borrow_mut().push(e);
        self.ctx.request_repaint();
    }
}

pub struct Idb(Rc<Inner>);

impl Idb {
    pub fn new(ctx: egui::Context) -> Self {
        let session = format!("{:.0}-{:.0}", js_sys::Date::now(), js_sys::Math::random() * 1e9);
        hold(&session);
        Idb(Rc::new(Inner { session, events: RefCell::default(), ctx }))
    }
}

impl Store for Idb {
    fn find(&self) {
        let s = self.0.clone();
        spawn_local(async move {
            let found = earlier(&s.session).await.unwrap_or_default();
            s.say(Event::Found(found));
        });
    }

    fn keep(&self, rev: u64, name: Option<String>, bytes: &[u8]) {
        // copied out of the wasm memory now: the model may change before the last part is written
        let parts: Vec<Uint8Array> = bytes.chunks(PART).map(Uint8Array::from).collect();
        let at = js_sys::Date::now();
        let head = Head {
            v: VERSION,
            session: self.0.session.clone(),
            at,
            parts: parts.len() as u32,
            bytes: bytes.len() as u64,
            when: clock(at),
            name,
        };
        let s = self.0.clone();
        spawn_local(async move {
            let mut r = write(&head, &parts, GENERATIONS).await;
            if r.as_ref().is_err_and(is_full) {
                // room for one copy more: the older one goes first, the newest complete one stays
                let _ = prune(&s.session, 1).await;
                r = write(&head, &parts, GENERATIONS).await;
            }
            let r = match r {
                Ok(()) => Ok(head.when),
                Err(e) => {
                    let _ = drop_keys(&head.key()).await;
                    web_sys::console::warn_2(&"no local copy of the work:".into(), &e);
                    Err(if is_full(&e) { Why::Full } else { Why::Refused })
                }
            };
            s.say(Event::Kept(rev, r));
        });
    }

    fn open(&self, h: &Head) {
        let (s, h) = (self.0.clone(), h.clone());
        spawn_local(async move { s.say(Event::Opened(read(&h).await.ok().flatten())) });
    }

    fn forget(&self, prefix: Option<&str>) {
        let p = prefix.map_or_else(|| format!("{}/", self.0.session), str::to_owned);
        spawn_local(async move {
            let _ = drop_keys(&p).await;
        });
    }

    fn events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.events.borrow_mut())
    }
}

fn is_full(e: &JsValue) -> bool {
    Reflect::get(e, &"name".into()).ok().and_then(|n| n.as_string()).is_some_and(|n| n.contains("Quota"))
}

/// With the date when the copy is not of today.
fn day_and_clock(h: &Head) -> String {
    let day = |at: f64| js_sys::Date::new(&at.into()).to_date_string();
    if day(h.at) == day(js_sys::Date::now()) {
        return h.when.clone();
    }
    local(h.at, "toLocaleString", &JsValue::UNDEFINED).unwrap_or_else(|| h.when.clone())
}

/// Local hour and minute as the person reads them.
fn clock(at: f64) -> String {
    let opt = js_sys::Object::new();
    let _ = Reflect::set(&opt, &"hour".into(), &"2-digit".into());
    let _ = Reflect::set(&opt, &"minute".into(), &"2-digit".into());
    local(at, "toLocaleTimeString", &opt).unwrap_or_else(|| {
        let d = js_sys::Date::new(&at.into());
        format!("{:02}:{:02}", d.get_hours(), d.get_minutes())
    })
}

/// `method` of the date in the editor's language. The js-sys call has no error path: a language
/// the browser does not know would stop the editor.
fn local(at: f64, method: &str, opt: &JsValue) -> Option<String> {
    let d = js_sys::Date::new(&at.into());
    let f = Reflect::get(&d, &method.into()).ok()?.dyn_into::<Function>().ok()?;
    f.call2(&d, &ddc_ui::i18n::current().code().into(), opt).ok()?.as_string()
}

/// `open` settles with the request's result, or with its error.
async fn done(target: &JsValue, ok: &str, bad: &[&str], value: impl Fn() -> JsValue + 'static) -> Js<JsValue> {
    let t = target.clone();
    let value = Rc::new(value);
    let p = Promise::new(&mut |yes: Function, no: Function| {
        let v = value.clone();
        let f = Closure::once_into_js(move || yes.call1(&JsValue::NULL, &v()).map(drop));
        let _ = Reflect::set(&t, &format!("on{ok}").into(), &f);
        for b in bad {
            let (no, from) = (no.clone(), t.clone());
            let f = Closure::once_into_js(move || {
                let e = Reflect::get(&from, &"error".into()).unwrap_or(JsValue::NULL);
                no.call1(&JsValue::NULL, &e).map(drop)
            });
            let _ = Reflect::set(&t, &format!("on{b}").into(), &f);
        }
    });
    JsFuture::from(p).await
}

async fn open() -> Js<IdbDatabase> {
    let f = web_sys::window().ok_or(JsValue::NULL)?.indexed_db()?.ok_or(JsValue::NULL)?;
    let req = f.open_with_u32(DB, 1)?;
    let r = req.clone();
    let make = Closure::once_into_js(move || -> Js<()> {
        let db: IdbDatabase = r.result()?.unchecked_into();
        db.create_object_store(HEADS)?;
        db.create_object_store(PARTS)?;
        Ok(())
    });
    req.set_onupgradeneeded(Some(make.unchecked_ref()));
    let r = req.clone();
    let db = done(&req, "success", &["error", "blocked"], move || r.result().unwrap_or(JsValue::NULL)).await?;
    db.dyn_into().map_err(|_| JsValue::NULL)
}

/// One transaction over `name`: `work` queues its requests, the end is awaited.
async fn tx(db: &IdbDatabase, name: &str, mode: Mode, work: impl FnOnce(&IdbObjectStore) -> Js<()>) -> Js<()> {
    let t = db.transaction_with_str_and_mode(name, mode)?;
    work(&t.object_store(name)?)?;
    done(&t, "complete", &["error", "abort"], || JsValue::UNDEFINED).await.map(drop)
}

async fn get(db: &IdbDatabase, name: &str, ask: impl FnOnce(&IdbObjectStore) -> Js<web_sys::IdbRequest>) -> Js<JsValue> {
    let t = db.transaction_with_str_and_mode(name, Mode::Readonly)?;
    let req = ask(&t.object_store(name)?)?;
    let r = req.clone();
    done(&req, "success", &["error"], move || r.result().unwrap_or(JsValue::NULL)).await
}

fn part_key(h: &Head, i: usize) -> JsValue {
    format!("{}/{i:06}", h.key()).into()
}

async fn write(h: &Head, parts: &[Uint8Array], keep: usize) -> Js<()> {
    let db = open().await?;
    let r = async {
        for (i, p) in parts.iter().enumerate() {
            tx(&db, PARTS, Mode::Readwrite, |s| s.put_with_key(p, &part_key(h, i)).map(drop)).await?;
        }
        let json = serde_json::to_string(h).map_err(|e| JsValue::from_str(&e.to_string()))?;
        tx(&db, HEADS, Mode::Readwrite, |s| s.put_with_key(&json.into(), &h.key().into()).map(drop)).await
    }
    .await;
    db.close();
    r?;
    let _ = prune(&h.session, keep).await;
    Ok(())
}

/// Drops the copies of `session` beyond the newest `keep`.
async fn prune(session: &str, keep: usize) -> Js<()> {
    let mut own: Vec<Head> = heads().await?.into_iter().filter(|h| h.session == session).collect();
    own.sort_by(|a, b| b.at.total_cmp(&a.at));
    for h in own.iter().skip(keep) {
        drop_keys(&h.key()).await?;
    }
    Ok(())
}

async fn heads() -> Js<Vec<Head>> {
    let db = open().await?;
    let all = get(&db, HEADS, IdbObjectStore::get_all).await;
    db.close();
    Ok(Array::from(&all?)
        .iter()
        .filter_map(|v| serde_json::from_str::<Head>(&v.as_string()?).ok())
        .filter(|h| h.v == VERSION)
        .collect())
}

/// Complete copies of pages that are gone, newest first; what is too old or was cut short goes.
async fn earlier(own: &str) -> Js<Vec<Head>> {
    let live = live().await;
    let now = js_sys::Date::now();
    let mut out = vec![];
    let all = heads().await?;
    for h in &all {
        if h.session == own || live.contains(&h.session) {
            continue;
        }
        if now - h.at > MAX_AGE_MS {
            drop_keys(&h.key()).await?;
        } else {
            out.push(Head { when: day_and_clock(h), ..h.clone() });
        }
    }
    // parts whose copy never got its head: the page was closed while writing
    let db = open().await?;
    let keys = get(&db, PARTS, IdbObjectStore::get_all_keys).await;
    db.close();
    let mut cut: Vec<String> = Array::from(&keys?)
        .iter()
        .filter_map(|k| Some(k.as_string()?.rsplit_once('/')?.0.to_owned()))
        .filter(|k| !all.iter().any(|h| h.key() == *k))
        .filter(|k| !live.iter().any(|l| k.split('/').next() == Some(l.as_str())))
        .collect();
    cut.dedup();
    for k in cut {
        drop_keys(&k).await?;
    }
    out.sort_by(|a, b| b.at.total_cmp(&a.at));
    Ok(out)
}

async fn read(h: &Head) -> Js<Option<Vec<u8>>> {
    let db = open().await?;
    let mut out = Vec::with_capacity(h.bytes as usize);
    for i in 0..h.parts as usize {
        let key = part_key(h, i);
        let v = get(&db, PARTS, |s| s.get(&key)).await;
        match v?.dyn_into::<Uint8Array>() {
            Ok(a) => out.extend(a.to_vec()),
            Err(_) => break,
        }
    }
    db.close();
    Ok((out.len() as u64 == h.bytes).then_some(out))
}

/// Drops every head and part whose key starts with `prefix`; the head first.
async fn drop_keys(prefix: &str) -> Js<()> {
    let range = IdbKeyRange::bound(&prefix.into(), &format!("{prefix}\u{ffff}").into())?;
    let db = open().await?;
    let mut r = Ok(());
    for name in [HEADS, PARTS] {
        r = r.and(tx(&db, name, Mode::Readwrite, |s| s.delete(&range).map(drop)).await);
    }
    db.close();
    r
}

fn locks() -> Option<JsValue> {
    let nav = web_sys::window()?.navigator();
    Reflect::get(&nav, &"locks".into()).ok().filter(|l| !l.is_undefined() && !l.is_null())
}

fn lock_name(session: &str) -> String {
    format!("{DB}:{session}")
}

/// Held until the page goes, however it goes.
fn hold(session: &str) {
    let Some(l) = locks() else { return };
    let never = Closure::<dyn FnMut() -> Promise>::new(|| Promise::new(&mut |_, _| {}));
    if let Ok(f) = Reflect::get(&l, &"request".into()).and_then(|f| f.dyn_into::<Function>()) {
        let _ = f.call2(&l, &lock_name(session).into(), never.as_ref());
    }
    never.forget();
}

/// Sessions of pages that are open now; none where the browser cannot tell.
async fn live() -> Vec<String> {
    let ask = async {
        let l = locks()?;
        let f = Reflect::get(&l, &"query".into()).ok()?.dyn_into::<Function>().ok()?;
        let p = f.call0(&l).ok()?.dyn_into::<Promise>().ok()?;
        let held = Reflect::get(&JsFuture::from(p).await.ok()?, &"held".into()).ok()?;
        let pre = lock_name("");
        Some(
            Array::from(&held)
                .iter()
                .filter_map(|h| Reflect::get(&h, &"name".into()).ok()?.as_string()?.strip_prefix(&pre).map(str::to_owned))
                .collect(),
        )
    };
    ask.await.unwrap_or_default()
}
