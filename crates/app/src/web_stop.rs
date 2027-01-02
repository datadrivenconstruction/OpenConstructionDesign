// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the page says when the editor stops, and before it is closed with unsaved work.

use std::cell::Cell;

use ddc_ui::i18n::Lang;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};

use crate::web_stop_text::text;

/// Element id of the notice (browser tests look for it).
pub const NOTICE: &str = "ddc-editor-stopped";

thread_local! {
    static DRAWN: Cell<bool> = const { Cell::new(false) };
    static SHOWN: Cell<bool> = const { Cell::new(false) };
    static HOST_KEEPS: Cell<bool> = const { Cell::new(false) };
    static COPY: Cell<bool> = const { Cell::new(false) };
    static TOLD: Cell<Option<(Lang, bool)>> = const { Cell::new(None) };
}

/// The editor has shown a frame: its language is the chosen one, before that it is the browser's.
pub fn drawn() {
    DRAWN.with(|d| d.set(true));
    let said = (ddc_ui::i18n::current(), HOST_KEEPS.with(Cell::get) || COPY.with(Cell::get));
    if TOLD.with(|t| t.replace(Some(said))) != Some(said) {
        let _ = tell(said.0, said.1);
    }
}

/// The host page listens to changes and stores the draft itself.
pub fn host_keeps_work() {
    HOST_KEEPS.with(|k| k.set(true));
}

/// This browser holds a copy a reload would offer, or none any more.
pub fn copy_kept(yes: bool) {
    COPY.with(|k| k.set(yes));
}

/// A page out of memory stops without a panic and nothing here runs any more: the script of the
/// page (`watchStops` in tools/web/device.js) is given its words while it still can be.
fn tell(lang: Lang, kept: bool) -> Result<(), JsValue> {
    let o = js_sys::Object::new();
    let say = text(lang, if kept { "kept" } else { "lost" });
    for (key, value) in [
        ("lang", lang.code().to_string()),
        ("dir", if lang.is_rtl() { "rtl" } else { "ltr" }.to_string()),
        ("title", text(lang, "title")),
        ("body", format!("{say} {}", text(lang, "memory"))),
        ("reload", text(lang, "reload")),
    ] {
        js_sys::Reflect::set(&o, &key.into(), &value.into())?;
    }
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    js_sys::Reflect::set(&win, &"ddcStopped".into(), &o).map(drop)
}

/// After a panic nothing is drawn any more: says so over the frozen picture, once per page.
pub fn notice() {
    if !SHOWN.with(|s| s.replace(true)) {
        let _ = show();
    }
}

fn show() -> Result<(), JsValue> {
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    let doc = win.document().ok_or(JsValue::NULL)?;
    let lang = if DRAWN.with(Cell::get) {
        ddc_ui::i18n::current()
    } else {
        Lang::from_code(&win.navigator().language().unwrap_or_default())
    };
    let el = |tag: &str, css: &str, text: &str| -> Result<web_sys::Element, JsValue> {
        let e = doc.create_element(tag)?;
        e.set_attribute("style", css)?;
        e.set_text_content(Some(text));
        Ok(e)
    };
    let back = el("div", "position:fixed;inset:0;z-index:2147483647;display:grid;place-content:center;background:rgba(0,0,0,.45)", "")?;
    back.set_id(NOTICE);
    back.set_attribute("role", "alertdialog")?;
    back.set_attribute("aria-label", &text(lang, "title"))?;
    back.set_attribute("lang", lang.code())?;
    back.set_attribute("dir", if lang.is_rtl() { "rtl" } else { "ltr" })?;
    let card = el("div", "max-width:420px;margin:16px;padding:20px 24px;background:#fff;color:#222;border:1px solid #555;font:15px/1.45 system-ui,sans-serif", "")?;
    let say = text(lang, if HOST_KEEPS.with(Cell::get) || COPY.with(Cell::get) { "kept" } else { "lost" });
    let head = el("div", "font-weight:600;font-size:17px;margin-bottom:6px", &text(lang, "title"))?;
    let body = el("div", "", &say)?;
    card.append_child(&head)?;
    card.append_child(&body)?;
    let go = el("button", "margin-top:14px;padding:8px 18px;min-height:36px;font:inherit;cursor:pointer", &text(lang, "reload"))?;
    go.set_attribute("type", "button")?;
    let reload = Closure::<dyn FnMut()>::new(|| {
        if let Some(w) = web_sys::window() {
            let _ = w.location().reload();
        }
    });
    go.add_event_listener_with_callback("click", reload.as_ref().unchecked_ref())?;
    reload.forget();
    card.append_child(&go)?;
    back.append_child(&card)?;
    doc.body().ok_or(JsValue::NULL)?.append_child(&back)?;
    if let Some(b) = go.dyn_ref::<web_sys::HtmlElement>() {
        let _ = b.focus();
    }
    Ok(())
}

/// The browser asks before the page is closed or reloaded while `unsaved` says so. A host that
/// stores the draft keeps the work by itself and is not asked about.
pub fn ask_before_leaving(unsaved: impl Fn() -> bool + 'static) -> Result<(), JsValue> {
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    let f = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
        if !HOST_KEEPS.with(Cell::get) && unsaved() {
            e.prevent_default();
            // older browsers read this instead
            let _ = js_sys::Reflect::set(&e, &"returnValue".into(), &JsValue::TRUE);
        }
    });
    win.add_event_listener_with_callback("beforeunload", f.as_ref().unchecked_ref())?;
    f.forget();
    Ok(())
}

/// The page was hidden (another tab, a phone put away) and may be closed without another word.
pub fn when_hidden(f: impl Fn() + 'static) -> Result<(), JsValue> {
    let doc = web_sys::window().and_then(|w| w.document()).ok_or(JsValue::NULL)?;
    let d = doc.clone();
    let f = Closure::<dyn FnMut()>::new(move || {
        if d.hidden() {
            f();
        }
    });
    doc.add_event_listener_with_callback("visibilitychange", f.as_ref().unchecked_ref())?;
    f.forget();
    Ok(())
}

/// A project went to a file: a page that wants its copies kept asks the browser now, not on load.
pub fn file_saved() {
    let Some(win) = web_sys::window() else { return };
    let Ok(f) = js_sys::Reflect::get(&win, &"ddcSaved".into()) else { return };
    if let Some(f) = f.dyn_ref::<js_sys::Function>() {
        let _ = f.call0(&win);
    }
}

pub fn hosted() -> bool {
    HOST_KEEPS.with(Cell::get)
}
