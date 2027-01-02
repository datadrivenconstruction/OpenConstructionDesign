// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! My library of the browser edition: the texts of the kept families in this browser's own storage
//! under one key. It is written by [`crate::complib`] on a person's action only, never on opening.
//! The last deleted family takes the key away.

use std::collections::BTreeMap;
use std::path::Path;

/// Kept families: file name and text of each.
pub const WEB_KEY: &str = "ddc.library";
/// The folder the page reads them from, in memory.
#[cfg(target_arch = "wasm32")]
pub const DIR: &str = "/my-library";
/// The page's emergency copy of a project shares the same storage: it keeps its room.
const BYTES_MAX: usize = 2 << 20;

/// My library lies in the browser, not in a folder.
pub fn active() -> bool {
    cfg!(target_arch = "wasm32") || crate::web_local::under_test()
}

/// The library as the storage holds it now: another tab may have changed it.
pub fn refresh(dir: &Path) {
    if !active() {
        return;
    }
    let text = crate::web_local::get(WEB_KEY).unwrap_or_default();
    let files: BTreeMap<String, String> = serde_json::from_str(&text).unwrap_or_default();
    for p in crate::complib::files_of(dir) {
        let _ = ddc_model::fs::remove_file(&p);
    }
    for (name, text) in files.iter().filter(|f| !f.0.contains(['/', '\\'])) {
        let _ = ddc_model::fs::write(dir.join(name), text);
    }
}

/// Stores the library. If the browser refuses, the library is again as it was.
pub fn store(dir: &Path) -> Result<(), String> {
    if !active() {
        return Ok(());
    }
    let mut files = BTreeMap::new();
    for p in crate::complib::files_of(dir) {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        files.insert(name, ddc_model::fs::read_to_string(&p).map_err(|e| e.to_string())?);
    }
    let text = serde_json::to_string(&files).map_err(|e| e.to_string())?;
    let done = match files.is_empty() {
        true => crate::web_local::remove(WEB_KEY),
        false => text.len() <= BYTES_MAX && crate::web_local::try_put(WEB_KEY, &text),
    };
    if done {
        return Ok(());
    }
    refresh(dir);
    Err(crate::tr("family_keep.browser_refused", &[]))
}
