// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! [`Store`] over IndexedDB, which every current browser has without extra page headers. A copy goes
//! in parts of 1 MiB, one transaction each, so no frame waits for it; its head is written last, so
//! a copy without a head was cut short and does not count. A page holds a lock named after its
//! session: work of a page still open in another tab is not offered. A page over plain http has no
//! locks: there every page leaves a time stamp while it is open, and copies of one that fell silent
//! without being closed are offered but not deleted for a day, a sleeping tab may still own them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{IdbDatabase, IdbKeyRange, IdbObjectStore, IdbTransactionMode as Mode};

use super::{headless, readable, room, session_of, sift, spans, time_of, Event, Head, Listed, Sifted, Store, Stored, Why};
use super::{GENERATIONS, GOT, LEFT, MAX_AGE_MS, NEWER, NO, TOLD, VERSION};

const DB: &str = "ddc-editor-work";
const HEADS: &str = "heads";
const PARTS: &str = "parts";
const PART: usize = 1 << 20;
/// Local storage: when the page of a session was last seen open.
const BEAT: &str = "ddc-editor-work:seen:";
const BEAT_MS: i32 = 15_000;
/// Longer than a tab in the background waits between two stamps (browsers slow it to one a minute).
const LIVE_MS: f64 = 180_000.0;
const DAY_MS: f64 = 86_400_000.0;

type Js<T> = Result<T, JsValue>;

/// What the storage holds of pages that are gone.
#[derive(Default)]
struct Earlier {
    all: Sifted,
    /// Time until a page that may have crashed counts as gone.
    later: Option<f64>,
}

struct Inner {
    session: String,
    /// The session the copies of the project now open go to.
    own: RefCell<String>,
    /// Sessions of projects this page has put away, and those it opened a copy of.
    parted: RefCell<Vec<String>>,
    opened: RefCell<Vec<String>>,
    /// Numbers and keys of the last copies.
    written: RefCell<Vec<(u64, String)>>,
    events: RefCell<Vec<Event>>,
    ctx: egui::Context,
}

impl Inner {
    fn say(&self, e: Event) {
        self.events.borrow_mut().push(e);
        self.ctx.request_repaint();
    }

    fn found(&self, e: Sifted) {
        // the question says that a newer page opens it: that one must not find its time over
        e.bad.iter().filter(|(s, asked)| !asked && e.aged.contains(&s.key)).for_each(|(s, _)| stamp(NEWER, &s.key));
        self.say(Event::Aged(e.aged));
        self.say(Event::Unreadable(e.bad));
        self.say(Event::Found(e.found));
        if !e.newer.is_empty() {
            e.newer.iter().for_each(|k| stamp(NEWER, k));
            self.say(Event::Newer);
        }
    }

    /// Drops copies as [`room`] says; `false`: there was none to drop.
    async fn clear(&self, need: u64, session: &str) -> bool {
        let held = live().await;
        let Ok(all) = heads().await else { return false };
        let (parted, opened) = (self.parted.borrow().clone(), self.opened.borrow().clone());
        let free = |s: &str| parted.iter().any(|p| p == s) || may_drop(s, held.as_deref());
        let (mut any, mut gone, mut last) = (false, vec![], false);
        for (h, told) in room(&all.own, need, session, &opened, &free, &|what, key| seen(what, key).is_some()) {
            if drop_keys(&h.key()).await.is_err() {
                continue;
            }
            any = true;
            if told {
                last |= h.session == *self.own.borrow();
                gone.push(Stored { when: day_and_clock(h.at, &h.when), ..h.into() });
            }
        }
        if !gone.is_empty() {
            self.say(Event::Gone(gone, last));
        }
        any
    }
}

pub struct Idb(Rc<Inner>);

impl Idb {
    pub fn new(ctx: egui::Context) -> Self {
        let session = begin();
        let own = RefCell::new(session.clone());
        Idb(Rc::new(Inner {
            session,
            own,
            parted: RefCell::default(),
            opened: RefCell::default(),
            written: RefCell::default(),
            events: RefCell::default(),
            ctx,
        }))
    }
}

/// A new session, marked as open for as long as this page is.
fn begin() -> String {
    let session = format!("{:.0}-{:.0}", js_sys::Date::now(), js_sys::Math::random() * 1e9);
    hold(&session);
    let _ = beats(&session);
    session
}

impl Store for Idb {
    fn find(&self) {
        let s = self.0.clone();
        spawn_local(async move {
            let mut r = earlier(&s.session).await;
            if r.is_err() {
                pause(3000.0).await;
                r = earlier(&s.session).await;
            }
            let e = r.unwrap_or_else(|e| {
                web_sys::console::warn_2(&"earlier work was not looked up, it stays stored:".into(), &e);
                Default::default()
            });
            s.found(e.all);
            // a browser that crashed a moment ago left a fresh stamp: look again once it is old
            if let Some(ms) = e.later {
                pause(ms).await;
                if let Ok(e) = earlier(&s.session).await {
                    s.found(e.all);
                }
            }
        });
    }

    fn keep(&self, id: u64, name: Option<String>, bytes: &[u8]) {
        // copied out of the wasm memory now: the model may change before the last part is written
        let parts: Vec<Uint8Array> = bytes.chunks(PART).map(Uint8Array::from).collect();
        let at = js_sys::Date::now();
        let head = Head {
            v: VERSION,
            session: self.0.own.borrow().clone(),
            at,
            parts: parts.len() as u32,
            bytes: bytes.len() as u64,
            when: clock(at),
            name,
        };
        let s = self.0.clone();
        let mut last = s.written.borrow_mut();
        last.push((id, head.key()));
        if last.len() > 8 {
            last.remove(0);
        }
        drop(last);
        spawn_local(async move {
            let fits = Cell::new(0);
            let mut r = write(&head, &parts, &fits).await;
            // browsers count the space roughly: what was enough by our sum may not be
            for _ in 0..3 {
                let need = head.bytes.saturating_sub(fits.get()).max(1);
                if !r.as_ref().is_err_and(is_full) || !s.clear(need, &head.session).await {
                    break;
                }
                r = write(&head, &parts, &fits).await;
            }
            let r = match r {
                Ok(()) => Ok(head.when),
                Err(e) => {
                    let _ = drop_keys(&head.key()).await;
                    web_sys::console::warn_2(&"no local copy of the work:".into(), &e);
                    Err(if is_full(&e) { Why::Full } else { Why::Refused })
                }
            };
            s.say(Event::Kept(id, r));
        });
    }

    fn open(&self, h: &Head) {
        let (s, h) = (self.0.clone(), h.clone());
        spawn_local(async move {
            // the copy counts as this page's own: no other tab offers it or drops it
            if may_drop(&h.session, live().await.as_deref()) {
                hold(&h.session);
                let _ = beats(&h.session);
                s.opened.borrow_mut().push(h.session.clone());
            }
            s.say(Event::Opened(read(&h).await.ok().flatten()));
        });
    }

    fn part(&self) {
        let old = self.0.own.replace(begin());
        self.0.parted.borrow_mut().push(old);
    }

    fn forget(&self, prefix: Option<&str>) {
        let own = format!("{}/", self.0.own.borrow());
        let p = prefix.map_or_else(|| own.clone(), str::to_owned);
        let mine = p.starts_with(&own) || self.0.opened.borrow().iter().any(|s| s == session_of(&p));
        spawn_local(async move {
            let session = session_of(&p);
            if mine || may_drop(session, live().await.as_deref()) {
                let _ = drop_keys(&p).await;
            } else {
                stamp(NO, session);
            }
        });
    }

    fn raw(&self, key: &str) {
        let (s, key) = (self.0.clone(), key.to_owned());
        spawn_local(async move { s.say(Event::Raw(raw(&key).await.ok())) });
    }

    fn told(&self, key: &str) {
        stamp(TOLD, key);
    }

    fn left(&self, key: &str) {
        stamp(LEFT, key);
    }

    fn handed(&self, id: u64) {
        if let Some((_, key)) = self.0.written.borrow().iter().find(|w| w.0 == id) {
            stamp(GOT, key);
        }
    }

    fn events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.events.borrow_mut())
    }
}

fn is_full(e: &JsValue) -> bool {
    Reflect::get(e, &"name".into()).ok().and_then(|n| n.as_string()).is_some_and(|n| n.contains("Quota"))
}

/// `clock` of the time `at`, with the date when that is not today.
fn day_and_clock(at: f64, clock: &str) -> String {
    let day = |at: f64| js_sys::Date::new(&at.into()).to_date_string();
    if day(at) == day(js_sys::Date::now()) {
        return clock.to_owned();
    }
    local(at, "toLocaleString", &JsValue::UNDEFINED).unwrap_or_else(|| clock.to_owned())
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

/// `fits`: the bytes the storage took, also when it did not take all.
async fn write(h: &Head, parts: &[Uint8Array], fits: &Cell<u64>) -> Js<()> {
    fits.set(0);
    let db = open().await?;
    let r = async {
        for (i, p) in parts.iter().enumerate() {
            tx(&db, PARTS, Mode::Readwrite, |s| s.put_with_key(p, &part_key(h, i)).map(drop)).await?;
            fits.set(fits.get() + u64::from(p.length()));
        }
        let json = serde_json::to_string(h).map_err(|e| JsValue::from_str(&e.to_string()))?;
        tx(&db, HEADS, Mode::Readwrite, |s| s.put_with_key(&json.into(), &h.key().into()).map(drop)).await
    }
    .await;
    db.close();
    r?;
    let _ = prune(&h.session).await;
    Ok(())
}

/// Drops the copies of `session` beyond the newest [`GENERATIONS`].
async fn prune(session: &str) -> Js<()> {
    let mut own: Vec<Head> = heads().await?.own.into_iter().filter(|h| h.session == session).collect();
    own.sort_by(|a, b| b.at.total_cmp(&a.at));
    for h in own.iter().skip(GENERATIONS) {
        drop_keys(&h.key()).await?;
    }
    Ok(())
}

async fn heads() -> Js<Listed> {
    let db = open().await?;
    let r = async {
        // both lists of one moment: they are matched by their place
        let t = db.transaction_with_str_and_mode(HEADS, Mode::Readonly)?;
        let s = t.object_store(HEADS)?;
        let (keys, texts) = (s.get_all_keys()?, s.get_all()?);
        done(&t, "complete", &["error", "abort"], || JsValue::UNDEFINED).await?;
        let list = |v: JsValue| -> Vec<String> { Array::from(&v).iter().map(|v| v.as_string().unwrap_or_default()).collect() };
        Js::Ok((list(keys.result()?), list(texts.result()?)))
    }
    .await;
    db.close();
    let (keys, texts) = r?;
    // deleting by an empty key would take every copy
    let pairs = keys.iter().map(String::as_str).zip(texts.iter().map(String::as_str));
    Ok(readable(pairs.filter(|(k, _)| !k.is_empty())))
}

/// Everything stored under `key`: its parts in their order, or its head where there are none.
async fn raw(key: &str) -> Js<Vec<u8>> {
    let db = open().await?;
    let r = async {
        let range = IdbKeyRange::bound(&format!("{key}/").into(), &format!("{key}/\u{ffff}").into())?;
        let parts = get(&db, PARTS, |s| s.get_all_with_key(&range)).await?;
        let mut out = vec![];
        for p in Array::from(&parts).iter() {
            if let Ok(a) = p.dyn_into::<Uint8Array>() {
                out.extend(a.to_vec());
            }
        }
        if out.is_empty() {
            let head = get(&db, HEADS, |s| s.get(&key.into())).await?;
            out = head.as_string().unwrap_or_default().into_bytes();
        }
        Js::Ok(out)
    }
    .await;
    db.close();
    r
}

/// Looks through the copies of other pages; what is too old or was cut short goes.
async fn earlier(own: &str) -> Js<Earlier> {
    let held = live().await;
    let held = held.as_deref();
    let listed = heads().await?;
    let mut later = None::<f64>;
    if held.is_none() {
        for h in listed.own.iter().filter(|h| h.session != own && is_live(&h.session, held)) {
            let left = LIVE_MS - silent(&h.session) + 1000.0;
            later = Some(later.map_or(left, |l| l.min(left)));
        }
    }
    let mut all = sift(&listed, &|s| s != own && !is_live(s, held), &seen, js_sys::Date::now());
    for k in &all.drop {
        drop_keys(k).await?;
    }
    for h in &mut all.found {
        h.when = day_and_clock(h.at, &h.when);
    }
    for (s, _) in &mut all.bad {
        let clock = |at| if s.when.is_empty() { clock(at) } else { s.when.clone() };
        s.when = time_of(&s.key).map_or_else(|| s.key.clone(), |at| day_and_clock(at, &clock(at)));
    }
    // only now: until here a stamp says that the time of its copy is over
    old_stamps();
    // parts whose copy never got its head: the page was closed while writing
    let db = open().await?;
    let parts = get(&db, PARTS, IdbObjectStore::get_all_keys).await;
    let with_head = get(&db, HEADS, IdbObjectStore::get_all_keys).await;
    db.close();
    let list = |keys: JsValue| -> Vec<String> { Array::from(&keys).iter().filter_map(|k| k.as_string()).collect() };
    let (parts, with_head) = (list(parts?), list(with_head?));
    for k in headless(parts.iter().map(String::as_str), &with_head) {
        if session_of(&k) != own && may_drop(session_of(&k), held) {
            drop_keys(&k).await?;
        }
    }
    Ok(Earlier { all, later })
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

/// Drops the heads and parts of `prefix`, as [`spans`] says; the head first.
async fn drop_keys(prefix: &str) -> Js<()> {
    let db = open().await?;
    let mut r = Ok(());
    for (name, (from, to)) in [HEADS, PARTS].into_iter().zip(spans(prefix)) {
        let range = IdbKeyRange::bound(&from.into(), &to.into())?;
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

/// Sessions of pages that are open now; `None` where the browser cannot tell.
async fn live() -> Option<Vec<String>> {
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
}

/// `held`: what [`live`] answered; without an answer the stamps decide.
fn is_live(session: &str, held: Option<&[String]>) -> bool {
    held.map_or_else(|| silent(session) < LIVE_MS, |v| v.iter().any(|s| s == session))
}

/// No open page can still count on the copies of `session`.
fn may_drop(session: &str, held: Option<&[String]>) -> bool {
    held.map_or_else(|| silent(session) > DAY_MS, |v| !v.iter().any(|s| s == session))
}

/// Time since the page of `session` was last seen; a page that was closed left no stamp.
fn silent(session: &str) -> f64 {
    seen(BEAT, session).map_or(f64::INFINITY, |at| js_sys::Date::now() - at)
}

fn local_store() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn seen(what: &str, session: &str) -> Option<f64> {
    local_store()?.get_item(&format!("{what}{session}")).ok()??.parse().ok()
}

fn stamp(what: &str, session: &str) {
    if let Some(s) = local_store() {
        let _ = s.set_item(&format!("{what}{session}"), &format!("{:.0}", js_sys::Date::now()));
    }
}

/// Stamps of pages nobody can ask about any more.
fn old_stamps() {
    let Some(s) = local_store() else { return };
    let keys: Vec<String> = (0..s.length().unwrap_or(0)).filter_map(|i| s.key(i).ok()?).collect();
    for k in keys.iter().filter(|k| [BEAT, NO, TOLD, NEWER, GOT, LEFT].iter().any(|p| k.starts_with(p))) {
        let at: Option<f64> = s.get_item(k).ok().flatten().and_then(|v| v.parse().ok());
        if at.is_none_or(|at| js_sys::Date::now() - at > MAX_AGE_MS) {
            let _ = s.remove_item(k);
        }
    }
}

/// Stamps the session while its page is open; closing or leaving the page takes the stamp away.
fn beats(session: &str) -> Js<()> {
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    stamp(BEAT, session);
    let s = session.to_owned();
    let on = Closure::<dyn FnMut()>::new(move || stamp(BEAT, &s));
    win.set_interval_with_callback_and_timeout_and_arguments_0(on.as_ref().unchecked_ref(), BEAT_MS)?;
    win.add_event_listener_with_callback("pageshow", on.as_ref().unchecked_ref())?;
    on.forget();
    let key = format!("{BEAT}{session}");
    let off = Closure::<dyn FnMut()>::new(move || {
        if let Some(s) = local_store() {
            let _ = s.remove_item(&key);
        }
    });
    win.add_event_listener_with_callback("pagehide", off.as_ref().unchecked_ref())?;
    off.forget();
    Ok(())
}

async fn pause(ms: f64) {
    let p = Promise::new(&mut |yes: Function, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&yes, ms as i32);
        }
    });
    let _ = JsFuture::from(p).await;
}
