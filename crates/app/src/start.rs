// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Links every entry point (desktop `main`, browser `WebEditor::start`) needs before the first edit.

/// Process-wide links. Safe to call more than once.
pub fn link_all() {
    // every envelope path (tools, MCP, design options) reaches the model lowering
    crate::ops_exec::link();
}

#[cfg(test)]
mod tests {
    /// Both entry points link through `link_all`, and the desktop links nothing beside it, so a
    /// link added for the desktop cannot be missing in the browser.
    #[test]
    fn the_browser_and_the_desktop_make_the_same_links() {
        let main = include_str!("main.rs");
        let web = include_str!("web.rs");
        assert!(main.contains("start::link_all();"), "main.rs");
        assert!(web.contains("start::link_all();"), "web.rs");
        for (file, src) in [("main.rs", main), ("web.rs", web)] {
            for own in ["ops_exec::link()", "link_exec(", "join_runner("] {
                assert!(!src.contains(own), "{file}: {own} belongs in start::link_all");
            }
        }
    }
}
