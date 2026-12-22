// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The map loader in the browser: `fetch` with CORS and the browser's Cache API as the store, so
//! a repeat works offline. Map tiles stay out of that store: the browser's own cache keeps them as
//! long as their headers allow. The services answer cross-origin requests. The browser sets the
//! client name itself.

use ddc_io::site::web;
use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Cache, Headers, Request, RequestInit, RequestMode, Response};

fn err(e: JsValue) -> String {
    e.as_string().or_else(|| js_sys::Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string())).unwrap_or_else(|| "request failed".into())
}

async fn open() -> Option<Cache> {
    let store = web_sys::window()?.caches().ok()?;
    JsFuture::from(store.open("ddc-map")).await.ok()?.dyn_into().ok()
}

fn cache_url(key: &str) -> String {
    format!("https://cache.invalid/{}", web::key_hash(key))
}

async fn read(key: &str) -> Option<Vec<u8>> {
    let hit = JsFuture::from(open().await?.match_with_str(&cache_url(key))).await.ok()?;
    let resp: Response = hit.dyn_into().ok()?;
    let buf = JsFuture::from(resp.array_buffer().ok()?).await.ok()?;
    Some(Uint8Array::new(&buf).to_vec()).filter(|b| !b.is_empty())
}

async fn write(key: &str, bytes: &[u8]) {
    let Some(c) = open().await else { return };
    let mut data = bytes.to_vec();
    if let Ok(resp) = Response::new_with_opt_u8_array(Some(&mut data)) {
        let _ = JsFuture::from(c.put_with_str(&cache_url(key), &resp)).await;
    }
}

async fn sleep_s(secs: f64) {
    let p = js_sys::Promise::new(&mut |ok, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&ok, (secs * 1000.0) as i32);
        }
    });
    let _ = JsFuture::from(p).await;
}

/// One request at most once a second to its host; a 429 or 503 is waited out as the service asks
/// (`Retry-After` when the browser lets the page read it) and tried once more.
async fn network(url: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    for attempt in 0..2 {
        let wait = web::pace(url);
        if wait > 0.0 {
            sleep_s(wait.min(web::MAX_RETRY_WAIT_S)).await;
        }
        match once(url, body).await? {
            Ok(b) => return Ok(b),
            Err(retry) => {
                let secs = web::held_back(url, retry.as_deref());
                if attempt == 1 || secs > web::MAX_RETRY_WAIT_S {
                    return Err(format!("{}: busy, try again in {secs:.0} s", web::host_of(url)));
                }
            }
        }
    }
    Err("request failed".into())
}

/// `Ok(Ok(bytes))`, or `Ok(Err(retry_after))` when the host is busy (429, 503).
async fn once(url: &str, body: Option<&str>) -> Result<Result<Vec<u8>, Option<String>>, String> {
    let init = RequestInit::new();
    init.set_mode(RequestMode::Cors);
    match body {
        Some(b) => {
            init.set_method("POST");
            let h = Headers::new().map_err(err)?;
            h.set("Content-Type", "application/x-www-form-urlencoded").map_err(err)?;
            init.set_headers(h.as_ref());
            init.set_body(&JsValue::from_str(&format!("data={}", web::percent_encode(b))));
        }
        None => init.set_method("GET"),
    }
    let req = Request::new_with_str_and_init(url, &init).map_err(err)?;
    let win = web_sys::window().ok_or("no window")?;
    let resp: Response = JsFuture::from(win.fetch_with_request(&req)).await.map_err(err)?.dyn_into().map_err(|_| "bad response".to_string())?;
    if matches!(resp.status(), 429 | 503) {
        return Ok(Err(resp.headers().get("Retry-After").ok().flatten()));
    }
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(err)?).await.map_err(err)?;
    Ok(Ok(Uint8Array::new(&buf).to_vec()))
}

/// A map tile: never offline, and kept only by the browser's HTTP cache, which follows
/// `Cache-Control`, `Expires` and `ETag` itself.
pub async fn get_tile(url: &str, offline: bool) -> Result<Vec<u8>, String> {
    if offline {
        return Err(web::TILES_NEED_NET.into());
    }
    network(url, None).await
}

/// Bytes of a request: the browser cache first, else the network (then kept).
pub async fn get(url: &str, body: Option<&str>, offline: bool) -> Result<Vec<u8>, String> {
    let key = format!("{url}\n{}", body.unwrap_or(""));
    if let Some(b) = read(&key).await {
        return Ok(b);
    }
    if offline {
        return Err(format!("{url}: not in the cache and the network is off"));
    }
    let b = network(url, body).await?;
    write(&key, &b).await;
    Ok(b)
}
