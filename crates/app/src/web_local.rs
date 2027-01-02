// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The browser's own storage for what a page without a data folder keeps between visits: the
//! settings, the places of the windows and the families a person keeps. Nothing leaves the computer. Elsewhere it does nothing.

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

/// `put` that says whether the browser took it.
#[cfg(target_arch = "wasm32")]
pub fn try_put(key: &str, value: &str) -> bool {
    store().is_some_and(|s| s.set_item(key, value).is_ok())
}

#[cfg(target_arch = "wasm32")]
pub fn remove(key: &str) -> bool {
    store().is_some_and(|s| s.remove_item(key).is_ok())
}

#[cfg(target_arch = "wasm32")]
pub fn under_test() -> bool {
    false
}

#[cfg(test)]
thread_local! {
    /// Tests: a browser storage of this thread and whether it takes writes.
    pub(crate) static TEST: std::cell::RefCell<Option<(std::collections::BTreeMap<String, String>, bool)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
pub fn under_test() -> bool {
    #[cfg(test)]
    {
        TEST.with(|t| t.borrow().is_some())
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn get(_key: &str) -> Option<String> {
    #[cfg(test)]
    {
        TEST.with(|t| t.borrow().as_ref()?.0.get(_key).cloned())
    }
    #[cfg(not(test))]
    {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn try_put(_key: &str, _value: &str) -> bool {
    #[cfg(test)]
    {
        TEST.with(|t| match t.borrow_mut().as_mut() {
            Some((all, true)) => {
                all.insert(_key.into(), _value.into());
                true
            }
            _ => false,
        })
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove(_key: &str) -> bool {
    #[cfg(test)]
    {
        TEST.with(|t| t.borrow_mut().as_mut().is_some_and(|s| s.0.remove(_key).is_some() || s.1))
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn put(_key: &str, _value: &str) {}
