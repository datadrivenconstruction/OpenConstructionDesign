// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The browser's own storage for what a page without a data folder keeps between visits: the
//! settings and the places of the windows. Nothing leaves the computer. Elsewhere it does nothing.

#[cfg(target_arch = "wasm32")]
fn store() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// What `put` stored under `key`.
#[cfg(target_arch = "wasm32")]
pub fn get(key: &str) -> Option<String> {
    store()?.get_item(key).ok().flatten()
}

/// A refused write (storage full or switched off) only loses the setting.
#[cfg(target_arch = "wasm32")]
pub fn put(key: &str, value: &str) {
    if let Some(s) = store() {
        let _ = s.set_item(key, value);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn get(_key: &str) -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub fn put(_key: &str, _value: &str) {}
