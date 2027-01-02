// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls through a roof in the browser, which has no worker: added to the shown warnings once the
//! hands are still, for a model small enough to be measured in one go.
use super::warn::{dedupe_pairs, warning_text};
use super::{warn_bg, EditorApp};
use ddc_ui::notify::Level;
use std::time::Duration;
use web_time::Instant;

/// Quiet time after an edit or a gesture before the pass.
const CALM: Duration = Duration::from_millis(250);
/// How soon to look again while the hands are busy: often enough, without redrawing all the time.
const BUSY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Pass {
    /// The model state the shown list is complete for.
    done: Option<warn_bg::Key>,
    /// The state that waits, and since when the hands are still (`None` while busy).
    want: Option<(warn_bg::Key, Option<Instant>)>,
    /// Roof findings in the shown list.
    pub(super) shown: usize,
    /// Roof findings of the last pass, `None` before the first.
    last: Option<usize>,
    /// The model is above the limit: only the model check looks at its roofs.
    pub(super) off: bool,
}

impl Pass {
    /// The list was made anew, without the roof findings.
    pub(super) fn redo(&mut self) {
        (self.done, self.shown) = (None, 0);
    }

    /// The shown list still lacks the roof findings and will get them.
    pub(crate) fn pending(&self) -> bool {
        self.want.is_some()
    }

    fn settle(&mut self, key: warn_bg::Key, found: usize, off: bool) {
        (self.done, self.want) = (Some(key), None);
        (self.shown, self.last, self.off) = (found, Some(found), off);
    }
}

/// A drag, a drawing command or typing is under way.
fn busy(app: &EditorApp, ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.any_down())
        || ctx.dragged_id().is_some()
        || super::pane_focus::text_focused(ctx)
        || app.step_hint().is_none_or(|(tool, _)| tool != "select")
}

/// Once a frame, after the warnings are refreshed.
pub(super) fn step(app: &mut EditorApp, ctx: &egui::Context) {
    if !crate::web_files::in_browser() {
        return;
    }
    let key = app.ed.cache_key();
    // a list of an older state, or an open transaction: nothing may be added to it
    if app.warnings.0 != key || key.0 == u64::MAX || app.roof_pass.done == Some(key) {
        if app.warnings.0 != key {
            app.roof_pass.want = None;
        }
        return;
    }
    let roofed = warn_bg::has_roof(&app.ed.model);
    if !roofed || app.warn_bg.is_large(&app.ed.model) {
        app.roof_pass.settle(key, 0, roofed);
        return;
    }
    if busy(app, ctx) {
        app.roof_pass.want = Some((key, None));
        ctx.request_repaint_after(BUSY);
        return;
    }
    let now = Instant::now();
    let since = match app.roof_pass.want {
        Some((k, Some(t))) if k == key => t,
        _ => now,
    };
    app.roof_pass.want = Some((key, Some(since)));
    let still = now - since;
    if still < CALM {
        ctx.request_repaint_after(CALM - still);
        return;
    }
    let found = app.ed.model.roof_warnings().unwrap_or_default();
    let more = app.roof_pass.last.is_some_and(|n| found.len() > n);
    let count = found.len();
    app.roof_pass.settle(key, count, false);
    if count == 0 {
        return;
    }
    if more {
        let text = warning_text(&found[count - 1]);
        let n = app.warnings.1.len() + count;
        let msg = app
            .sh
            .cat
            .tf("warn.toast", &[("n", &n.to_string()), ("text", &text)]);
        app.sh.toasts.push(Level::Warning, msg, None);
    }
    crate::plan_view::add_warned(&mut app.plan.warn_walls, found.iter().filter(|w| w.table == "wall").map(|w| w.id));
    app.warnings.1.extend(found);
    app.warn_uniq = dedupe_pairs(&app.warnings.1);
    app.warn_seen = app.warnings.1.len();
    ctx.request_repaint();
}
