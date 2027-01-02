// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element warnings: icon in properties, marker on the plan, a 4 s toast
//! for new ones, a list window grouped by type with "Show" and CSV export; a blocking
//! model error is a modal window. The "Model" block in properties shows per-level totals.
use crate::off_why::Why as _;
use crate::ui_kit::KitScroll as _;
use super::{warn_bg, EditorApp};
use crate::editor::Sel;
use crate::ui_kit as kit;
use crate::ui_kit::{self, Tokens};

use ddc_model::{CategoryTotal, ElementWarning, LevelTotals};
use ddc_ui::notify::Level;
use egui::{self, RichText};
use std::collections::{HashMap, HashSet};

/// `ElementWarning::table` of a finding about the file itself (the scan a sealed file defers).
pub const DATA_TABLE: &str = "model_data";

/// A finding of the integrity check in the user's language and units, where it has such a text.
pub fn problem_text(problem: &str) -> String {
    let Some(a) = ddc_model::AboveTop::parse(problem) else {
        return problem.to_string();
    };
    let len = |m: f64| crate::units::display_length(m, crate::units::active_units());
    let key = if a.roof { "warn.opening_above_roof" } else { "warn.opening_above_top" };
    crate::tr(key, &[("head", &len(a.head)), ("top", &len(a.top)), ("by", &len(a.head - a.top))])
}

/// Warning text for the UI (the model writes it in English).
pub fn warning_text(w: &ElementWarning) -> String {
    if w.table == DATA_TABLE {
        return if w.id > 0 {
            crate::tr("faults.data_nonfinite", &[("table", &w.message), ("row", &w.id.to_string())])
        } else {
            crate::tr("faults.data_check_failed", &[("why", &w.message)])
        };
    }
    if let Some(why) = w.message.strip_prefix("ramp cannot be built: ") {
        return crate::tr("warn.ramp_broken", &[("why", why)]);
    }
    if let Some(why) = w.message.strip_prefix("stair cannot be built: ") {
        return stair_text(why);
    }
    if let Some(room) = w.message.strip_prefix(crate::room_watch::MSG) {
        return crate::tr("room_status.open", &[("room", room)]);
    }
    if w.table == "zone" {
        return crate::tr("warn.zone_empty", &[]);
    }
    if let Some(s) = ddc_model::NarrowStringer::parse(&w.message) {
        let len = |m: f64| crate::units::display_length(m, crate::units::active_units());
        let key = if s.got == 0.0 { "warn.stringer_out" } else { "warn.stringer_narrow" };
        let text = [("gap", len(s.gap)), ("got", len(s.got)), ("set", len(s.set)), ("need", len(2.0 * s.set))];
        return crate::tr(key, &text.each_ref().map(|(k, v)| (*k, v.as_str())));
    }
    if let Some(r) = ddc_model::OpenRoof::parse(&w.message) {
        let len = |m: f64| crate::units::display_length(m, crate::units::active_units());
        return crate::tr("warn.roof_open", &[("x", &len(r.x)), ("y", &len(r.y))]);
    }
    if let Some(p) = ddc_model::PanelWithoutRoom::parse(&w.message) {
        return crate::tr("warn.panel_no_room", &[("col", &p.column.to_string()), ("row", &p.row.to_string())]);
    }
    match w
        .message
        .strip_prefix("overlaps wall ")
        .and_then(|r| r.split(':').next())
    {
        Some(other) => {
            crate::tr("type_dialog.warn.overlaps_wall", &[("other", other)])
        }
        None => problem_text(&w.message),
    }
}

/// Why a stair is not built, in the words its tool refuses it with.
pub(crate) fn stair_text(why: &str) -> String {
    let split = why.strip_prefix("each flight needs 2 risers or more: ").and_then(|r| r.split_once(" risers")?.0.split_once(" of "));
    match split {
        Some((n, m)) => crate::tr("tool.stair.err_split", &[("n", n), ("m", m)]),
        None if why.starts_with("2 x riser + tread") => crate::tr("tool.stair.err_comfort", &[]),
        None => crate::tr("tool.stair.err_input", &[]),
    }
}

/// Warning kind (group key and label `warn.kind.<k>`).
pub fn warning_kind(w: &ElementWarning) -> &'static str {
    let m = w.message.as_str();
    if w.table == DATA_TABLE {
        "other"
    } else if w.table == "room" {
        "room_open"
    } else if ddc_model::AboveTop::parse(m).is_some() {
        "opening_above"
    } else if ddc_model::NarrowStringer::parse(m).is_some() {
        "stringer"
    } else if ddc_model::PanelWithoutRoom::parse(m).is_some() {
        "panel_room"
    } else if m.starts_with("overlaps wall") {
        "overlap"
    } else if m.contains("system") {
        "system"
    } else if m.contains("dimension") || m.contains("reference") {
        "dim_ref"
    } else if m.contains("duplicate") {
        "duplicate"
    } else if m.contains("stair") {
        "stair_level"
    } else if m.contains("cut") || m.starts_with("outside its") || m.contains("below the base") {
        "cut"
    } else if m.contains("sketch") || m.contains("open loop") {
        "sketch"
    } else {
        "other"
    }
}

/// Number of the second wall in "overlaps wall N: …".
pub fn other_id(w: &ElementWarning) -> Option<i64> {
    w.message
        .strip_prefix("overlaps wall ")
        .and_then(|r| r.split(':').next())
        .and_then(|n| n.trim().parse().ok())
}

/// Symmetric pairs (#1↔#5 and #5↔#1) collapse into one entry; others are unchanged.
pub fn dedupe_pairs(ws: &[ElementWarning]) -> Vec<ElementWarning> {
    let mut seen: HashSet<(&'static str, i64, i64)> = HashSet::new();
    let mut out = Vec::new();
    for w in ws {
        if let Some(o) = other_id(w) {
            if !seen.insert((w.table, w.id.min(o), w.id.max(o))) {
                continue;
            }
        }
        out.push(w.clone());
    }
    out
}

/// Element labels ("Wall · Masonry 200 · #1") for all list rows and their pairs; one SQL query
/// per rebuild, not per frame.
#[derive(Default)]
pub struct Labels {
    key: Option<((u64, u64), bool)>,
    map: HashMap<(&'static str, i64), String>,
}

impl Labels {
    pub fn get(&self, table: &'static str, id: i64) -> String {
        self.map
            .get(&(table, id))
            .cloned()
            .unwrap_or_else(|| format!("{table} · #{id}"))
    }

    /// Rebuilds labels when the revision or language changed.
    pub fn refresh(
        &mut self,
        m: &ddc_model::Model,
        ws: &[ElementWarning],
        rev: (u64, u64),
        cat: &ddc_ui::Catalog,
    ) {
        let key = Some((rev, cat.lang == ddc_ui::Lang::Ru));
        if self.key == key {
            return;
        }
        self.key = key;
        self.map.clear();
        if ws.is_empty() {
            return;
        }
        let mut types: HashMap<i64, String> = HashMap::new();
        if let Ok(mut st) = m
            .sql()
            .prepare("SELECT w.id, t.name FROM wall w JOIN wall_type t ON t.id = w.wtype")
        {
            if let Ok(rows) =
                st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            {
                types.extend(rows.flatten());
            }
        }
        for w in ws {
            for id in [Some(w.id), other_id(w)].into_iter().flatten() {
                let cat_name = match w.table {
                    "wall" | "slab" | "opening" | "curtain_wall" => {
                        cat.t(&format!("warn.cat.{}", w.table))
                    }
                    t => t.to_string(),
                };
                let ty = (w.table == "wall").then(|| types.get(&id)).flatten();
                let s = match ty {
                    Some(t) => format!("{cat_name} · {t} · #{id}"),
                    None => format!("{cat_name} · #{id}"),
                };
                self.map.insert((w.table, id), s);
            }
        }
    }
}

/// Warnings by kind in order of first appearance.
pub fn grouped<'a>(
    ws: impl IntoIterator<Item = &'a ElementWarning>,
) -> Vec<(&'static str, Vec<&'a ElementWarning>)> {
    let mut g: Vec<(&'static str, Vec<&ElementWarning>)> = Vec::new();
    for w in ws {
        let k = warning_kind(w);
        match g.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1.push(w),
            None => g.push((k, vec![w])),
        }
    }
    g
}

/// .csv file of the warnings (type, table, id, text) through the shared writer, in the style of
/// the interface language.
pub fn warnings_csv(ws: &[ElementWarning], kind_name: impl Fn(&str) -> String, decimal_comma: bool) -> String {
    let head = ["type", "table", "id", "message"].map(String::from);
    let rows = ws
        .iter()
        .map(|w| [kind_name(warning_kind(w)), w.table.to_string(), w.id.to_string(), warning_text(w)]);
    ddc_geom::csv::file(std::iter::once(head).chain(rows), ddc_geom::csv::Style::for_decimal_comma(decimal_comma))
}

/// Blocking model error: cannot be ignored.
#[derive(Debug, Clone)]
pub struct Blocking {
    pub text: String,
    pub elements: Vec<Sel>,
}

/// Categories of level `level` (None: the whole model, summed over levels) that hold elements,
/// in the registry order.
pub(crate) fn summary_rows(levels: &[LevelTotals], level: Option<i64>) -> Vec<CategoryTotal> {
    let mut out: Vec<CategoryTotal> = vec![];
    for l in levels.iter().filter(|l| level.is_none_or(|v| v == l.level)) {
        for c in &l.categories {
            match out.iter_mut().find(|o| o.key == c.key) {
                Some(o) => {
                    o.count += c.count;
                    o.length += c.length;
                    o.area += c.area;
                    o.volume += c.volume;
                    o.mass += c.mass;
                    o.guessed |= c.guessed;
                }
                None => out.push(c.clone()),
            }
        }
    }
    let at = |k: &str| ddc_model::SUMMARY_CATEGORIES.iter().position(|c| c.0 == k);
    out.sort_by_key(|c| at(c.key));
    out
}

/// "⚠" icon and warning texts of the selected element.
pub fn badge(ui: &mut egui::Ui, warnings: &[ElementWarning], table: &str, id: i64, stale: bool) {
    let mine: Vec<&ElementWarning> = warnings
        .iter()
        .filter(|w| w.table == table && w.id == id)
        .collect();
    if mine.is_empty() {
        return;
    }
    let s = ddc_ui::theme::sem(ui.visuals().dark_mode);
    let frame = egui::Frame::new()
        .fill(s.warning_subtle)
        .stroke(egui::Stroke::new(1.0, s.warning))
        .corner_radius(ddc_ui::theme::radius::MD)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for w in mine {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("⚠").color(s.warning));
                    let text = RichText::new(warning_text(w));
                    ui.label(if stale { text.weak() } else { text });
                });
            }
        });
    if stale {
        frame.response.on_hover_text(crate::tr("gen.checking", &[]));
    }
    ui.add_space(4.0);
}

impl EditorApp {
    /// While the scan of a sealed file runs, a frame comes every quarter second, so the finished
    /// scan shows without any input.
    pub(super) fn watch_finite(&self, ctx: &egui::Context) {
        if self.ed.model.finite_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Recompute warnings and totals when the model revision changes.
    pub(super) fn refresh_warnings(&mut self) {
        // the scan of a sealed file ends after the first frame: rebuild the list once
        if self.ed.model.finite_news() {
            self.warn_file = true;
            self.warnings.0 = (u64::MAX, 0);
        }
        let key = self.ed.cache_key();
        if self.warnings.0 == key {
            return;
        }
        // an AI write has the model on its own thread: the stand-in has nothing to check
        if crate::ai::apply_job::away() {
            return;
        }
        let first = self.warnings.0 == (u64::MAX, 0);
        let before = self.warn_seen.saturating_sub(self.roof_pass.shown);
        let Some(found) = self.check_model(key) else {
            return;
        };
        let mut ws = found.warnings;
        ws.extend(self.ed.room_watch.warnings());
        let bad = self.ed.model.finite_problem();
        let tell = std::mem::take(&mut self.warn_file) && bad.is_some();
        if let Some((t, row)) = bad {
            ws.push(ElementWarning {
                table: DATA_TABLE,
                id: row,
                // the table (row > 0) or the reason the scan could not run (row 0); `warning_text` words it
                message: t,
            });
        }
        self.warn_serial = self.ed.model.serial();
        // the toast tells a warning that was not there before, not just the last of the list
        let told = {
            let old: HashSet<_> = self.warnings.1.iter().map(|w| (w.table, w.id, &w.message)).collect();
            ws.iter().rposition(|w| !old.contains(&(w.table, w.id, &w.message)))
        };
        self.warnings = (key, ws);
        self.roof_pass.redo();
        self.warn_uniq = dedupe_pairs(&self.warnings.1);
        self.level_totals = found.totals;
        self.plan.warn_walls = self
            .warnings
            .1
            .iter()
            .filter(|w| w.table == "wall")
            .map(|w| w.id)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let n = self.warnings.1.len();
        self.warn_seen = n;
        // a problem of the file is told also on the first list of the app
        if tell || (!first && n > before) {
            // non-blocking: toast (4 s) + ⚠N in the status bar
            let w = &self.warnings.1[told.filter(|_| !tell).unwrap_or(n - 1)];
            let msg = self.sh.cat.tf(
                "warn.toast",
                &[("n", &n.to_string()), ("text", &warning_text(w))],
            );
            self.sh.toasts.push(Level::Warning, msg, None);
        }
        if tell {
            crate::project_ui::offer_repair(self);
        }
    }

    /// The check of `key`: in place, or for a slow one from a worker (`None` until it is done).
    fn check_model(&mut self, key: warn_bg::Key) -> Option<warn_bg::Found> {
        let m = &self.ed.model;
        if self.ed.bg && (warn_bg::has_roof(m) || self.warn_bg.is_large(m)) {
            let same = self.warn_serial == m.serial();
            if !same {
                // another model: its elements must not show the old model's warnings
                self.warn_uniq.clear();
                self.level_totals.clear();
                self.plan.warn_walls.clear();
                self.warnings.1.clear();
                self.warn_serial = m.serial();
            }
            // an open transaction has no settled state to copy
            if key.0 == u64::MAX {
                return None;
            }
            if !same {
                self.warn_bg.after_picture(key);
                return None;
            }
            if let Ok(found) = self.warn_bg.step(m, key) {
                return found;
            }
        }
        self.warn_bg.cancel();
        warn_bg::compute_with(m, !crate::web_files::in_browser())
    }

    /// The shown warnings are older than the model; the check of the newest state is on its way.
    pub(crate) fn warnings_stale(&self) -> bool {
        self.warn_bg.wake().is_some()
    }

    /// Model error that cannot be ignored: a modal window with a choice.
    pub fn block_error(&mut self, text: impl Into<String>, elements: Vec<Sel>) {
        self.blocking = Some(Blocking {
            text: text.into(),
            elements,
        });
    }

    pub(crate) fn blocking_window(&mut self, ctx: &egui::Context) {
        let Some(b) = self.blocking.clone() else {
            return;
        };
        let c = &self.sh.cat;
        let mut act = None;
        let _ = kit::modal_dialog("blocking", ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("⛔")
                        .size(ddc_ui::theme::icon_size::MD)
                        .color(self.sh.theme.c("error")),
                );
                kit::modal_title(ui, c.t("warn.block.title"));
            });
            ui.add_space(6.0);
            ui.label(&b.text);
            kit::dialog_footer(ui, |ui| {
                let has = !b.elements.is_empty();
                if kit::primary_action(ui, c.t("warn.block.undo"), None) {
                    act = Some(1);
                }
                if kit::danger_button(ui, c.t("warn.block.delete"), has)
                    .why_hover(c.t("dlg.warn.no_elements"))
                    .clicked()
                {
                    act = Some(0);
                }
                if ui
                    .add_enabled_ui(has, |ui| kit::secondary_button(ui, c.t("warn.show")))
                    .inner
                    .why_hover(c.t("dlg.warn.no_elements"))
                    .clicked()
                {
                    act = Some(2);
                }
            });
        });
        match act {
            Some(0) => {
                self.ed.selection = b.elements.clone();
                self.ed.delete_selection();
                self.blocking = None;
            }
            Some(1) => {
                self.ed.undo();
                self.blocking = None;
            }
            Some(2) => {
                self.ed.selection = b.elements.clone();
                self.blocking = None;
            }
            _ => {}
        }
    }

    /// A click on a warning whose element was deleted since the last check.
    pub(super) fn say_gone(&mut self) {
        let text = self.sh.cat.t("warn.gone");
        self.ed.say(crate::status::Severity::Refusal, text);
    }

    /// "Show": switch to the element's level, select it and center the view on it.
    pub fn show_warning(&mut self, table: &str, id: i64) {
        if !super::faults::alive(&self.ed, table, id) {
            self.say_gone();
            return;
        }
        if table == "ramp" || table == "zone" {
            let act = super::panels::browser::core_act(&self.ed, table, id);
            super::panels::browser::select_row(&mut self.ed, act);
            self.show_plan();
            crate::open::summary::frame_plan(self);
            return;
        }
        if table != "wall" {
            // any other flagged element: its level, selected, the plan framed on it
            let Some(sel) = super::faults::sel_of(table, id) else {
                return;
            };
            if let Some(l) = super::faults::level_any(&self.ed, table, id) {
                self.ed.set_level(l);
            }
            self.ed.selection = vec![sel];
            self.show_plan();
            crate::open::summary::frame_plan(self);
            return;
        }
        let row: Option<(i64, f64, f64, f64, f64)> = self
            .ed
            .model
            .sql()
            .query_row(
                "SELECT level, ax, ay, bx, by FROM wall WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .ok();
        let Some((lv, ax, ay, bx, by)) = row else {
            return;
        };
        self.ed.set_level(lv);
        self.ed.selection = vec![Sel::Wall(id)];
        self.show_plan();
        self.plan.center = ddc_geom::v2((ax + bx) / 2.0, (ay + by) / 2.0);
        let span = ((bx - ax).hypot(by - ay) * 2.0).max(4.0);
        self.plan.scale = (600.0 / span).clamp(2.0, 2000.0);
    }

    fn export_warnings(&mut self) {
        let c = &self.sh.cat;
        let csv = warnings_csv(&self.warnings.1, |k| c.t(&format!("warn.kind.{k}")), crate::units::decimal_comma(crate::ui_lang()));
        let Some(p) = crate::file_pick::Dlg::new()
            .set_file_name("warnings.csv")
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            return;
        };
        let msg = match ddc_io::fsutil::replace_durably_bytes(&p, csv.as_bytes()) {
            Ok(()) => (
                Level::Success,
                c.tf("warn.exported", &[("path", &p.display().to_string())]),
            ),
            Err(e) => (Level::Error, e.to_string()),
        };
        self.sh.toasts.push(msg.0, msg.1, None);
    }

    /// "Warnings" window: errors, then warnings, each grouped by kind; "Show", "Export…".
    pub(super) fn warnings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.warnings_open;
        let mut show: Option<(String, i64)> = None;
        let mut export = false;
        let mut act = None;
        let state = self.model_state_view();
        self.warn_labels.refresh(
            &self.ed.model,
            &self.warnings.1,
            self.warnings.0,
            &self.sh.cat,
        );
        let c = &self.sh.cat;
        let th = &self.sh.theme;
        let uniq = &self.warn_uniq;
        let n = uniq.len();
        let stale = self.warnings_stale() || self.roof_pass.pending();
        let roofs_off = self.roof_pass.off;
        let (mut errors, mut rest): (Vec<_>, Vec<_>) =
            uniq.iter().partition(|w| super::faults::tone_of(w) == super::faults::Tone::Error);
        // the fault list knows each element's level; the current level comes first
        let listed: HashMap<_, _> = self.faults.list.iter().map(|f| ((f.table, f.id), f)).collect();
        let here = Some(self.ed.level);
        let away = |w: &&ElementWarning| !listed.get(&(w.table, w.id)).is_some_and(|f| f.level == here);
        errors.sort_by_key(away);
        rest.sort_by_key(away);
        kit::Dialog::new(
            "warnings",
            // nothing found yet is not "none found"
            c.tf("warn.title", &[("n", &if stale && n == 0 { "\u{2026}".to_string() } else { n.to_string() })]),
            kit::DialogSize::Tool,
        )
        .size([460.0, 480.0])
        // over the view, not the Properties panel on the right
        .first_pos(ctx.screen_rect().center() - egui::vec2(230.0, 240.0))
        .open(&mut open)
        .show(ctx, |ui| {
            act = super::model_state::section(ui, th, c, &state);
            if roofs_off {
                ui.label(RichText::new(c.t("warn.roof_later")).weak());
            }
            // no warnings: the empty note says it once; the count line would repeat it
            if n == 0 {
                kit::empty_note(ui, c.t(if stale { "gen.checking" } else { "faults.none" }), None);
                return;
            }
            ui.horizontal(|ui| {
                let mut count = c.plural("warn.count", n as u64);
                if stale {
                    count = format!("{count} \u{b7} {}", c.t("gen.checking"));
                }
                ui.label(RichText::new(count).color(th.c("text.secondary")));
                ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                    // a file must not hold the list of an older state
                    export = ui
                        .add_enabled_ui(!stale, |ui| ddc_ui::widgets::Button::secondary(&c.t("warn.export")).show(ui, th))
                        .inner
                        .why_hover(c.t("gen.checking"))
                        .clicked();
                });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .kit_show(ui, |ui| {
                    let sections = [("norms.filter.error", "error", &errors), ("norms.filter.warning", "warning", &rest)];
                    for (tone_key, color, list) in sections {
                        if list.is_empty() {
                            continue;
                        }
                        ui.label(RichText::new(format!("{} · {}", c.t(tone_key), list.len())).color(th.c(color)).strong());
                        for (k, items) in grouped(list.iter().copied()) {
                            let head = format!("{} · {}", c.t(&format!("warn.kind.{k}")), items.len());
                            ddc_ui::widgets::Collapsing::new(RichText::new(head).strong())
                                .id_salt(("warn.kind", tone_key, k))
                                .default_open(true)
                                .show(ui, |ui| {
                                    for (n, w) in items.into_iter().enumerate() {
                                        let row = egui::Id::new(("warn.row", tone_key, k, w.table, w.id, n));
                                        crate::ui_kit::lazy_row(ui, row, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new("⚠").color(th.c(color)));
                                                let on = super::faults::sel_of(w.table, w.id).is_some_and(|s| self.ed.selection.contains(&s));
                                                let name = self.warn_labels.get(w.table, w.id);
                                                let nb = if on {
                                                    ddc_ui::widgets::Button::secondary(&name)
                                                } else {
                                                    ddc_ui::widgets::Button::quiet(&name)
                                                };
                                                let r = nb.show(ui, th);
                                                if ddc_ui::widgets::Button::quiet(&c.t("warn.show")).small().show(ui, th).clicked()
                                                    || r.clicked()
                                                {
                                                    show = Some((w.table.to_string(), w.id));
                                                }
                                            });
                                            ui.indent(("warn.txt", w.table, w.id, k), |ui| {
                                                if let Some(f) = listed.get(&(w.table, w.id)).filter(|f| !f.level_name.is_empty()) {
                                                    ui.label(RichText::new(&f.level_name).color(th.c("text.secondary")));
                                                }
                                                ui.label(
                                                    RichText::new(warning_text(w))
                                                        .color(th.c("text.secondary")),
                                                );
                                                if let Some(o) = other_id(w) {
                                                    let nm = self.warn_labels.get(w.table, o);
                                                    if crate::ui_kit::link(ui, nm).clicked() {
                                                        show = Some((w.table.to_string(), o));
                                                    }
                                                }
                                            });
                                        });
                                    }
                                });
                        }
                    }
                });
        });
        self.warnings_open = open;
        self.model_state_act(act);
        if let Some((t, id)) = show {
            // a listed fault also switches to its level, selects and explains itself
            let listed = self.faults.list.iter().find(|f| f.table == t && f.id == id).cloned();
            match listed {
                Some(f) => self.focus_fault(&f),
                None => self.show_warning(&t, id),
            }
        }
        if export {
            self.export_warnings();
        }
    }

    /// "Model" block: "All levels / Current" toggle and totals.
    pub(super) fn model_totals(&mut self, ui: &mut egui::Ui, _t: &Tokens) {
        ui.horizontal(|ui| {
            let items = [
                crate::tr("type_dialog.warn.all_levels", &[]),
                crate::tr("type_dialog.warn.current", &[]),
            ];
            let refs: Vec<&str> = items.iter().map(String::as_str).collect();
            let th = ddc_ui::theme::of(ui.ctx());
            if let Some(i) = ddc_ui::widgets::segmented(ui, &th, &refs, usize::from(!self.totals_all)) {
                self.totals_all = i == 0;
            }
        });
        let cats = summary_rows(&self.level_totals, (!self.totals_all).then_some(self.ed.level));
        if cats.is_empty() && self.warnings_stale() {
            // a file just opened is not empty: its sums are still being made
            ui.label(RichText::new(crate::tr("gen.checking", &[])).weak());
            return;
        }
        if cats.is_empty() {
            // the panel above already offers the first wall: no second card and button here
            ui_kit::empty_state_compact_lang(ui, self.sh.cat.lang == ddc_ui::Lang::Ru, "totals");
            return;
        }
        let n = self.warnings.1.len();
        let d = crate::unit_text::summary_decimals();
        let kw = ui_kit::shared_key_w(ui);
        if self.totals_all && self.level_totals.len() > 1 {
            ui_kit::props_at(ui, "tot.levels", kw, |ui| {
                ui_kit::kv_num(ui, &crate::tr("type_dialog.warn.levels", &[]), self.level_totals.len().to_string());
            });
        }
        // sums of an older state are dimmed until the new ones are there
        let opacity = ui.opacity();
        if self.warnings_stale() {
            ui.multiply_opacity(0.6);
        }
        // one group per category the model holds: its count, then the sums it has
        for c in &cats {
            ui_kit::props_at(ui, &format!("tot.{}", c.key), kw, |ui| {
                let name = crate::tr(&format!("type_dialog.warn.cat.{}", c.key), &[]);
                ui_kit::wrapping_keys(|| ui_kit::kv_num(ui, &name, c.count.to_string()));
                let m = |k: &str| crate::tr(&format!("type_dialog.warn.m.{k}"), &[]);
                if c.length > 0.0 {
                    ui_kit::kv_num(ui, &m("length"), crate::unit_text::len_sum_ui_d(c.length, d));
                }
                if c.area > 0.0 {
                    ui_kit::kv_num(ui, &m("area"), crate::unit_text::area_ui_d(c.area, d));
                }
                if c.volume > 0.0 {
                    ui_kit::kv_num(ui, &m("volume"), crate::unit_text::vol_ui_d(c.volume, d));
                }
                if c.mass > 0.0 {
                    let about = if c.guessed { "\u{2248}\u{a0}" } else { "" };
                    ui_kit::kv_num(ui, &m("mass"), format!("{about}{}", crate::unit_text::mass_ui_d(c.mass, d)));
                }
            });
        }
        ui.set_opacity(opacity);
        if n > 0 && crate::ui_kit::link(ui, crate::tr("type_dialog.warn.warnings_n", &[("n", n.to_string().as_str())])).clicked() {
            self.warnings_open = true;
        }
    }
}

/// One frame of the open warnings window with `n` fixture warnings for the layout contract.
#[cfg(test)]
pub(crate) fn layout_frame(app: &mut EditorApp, ctx: &egui::Context, n: usize) {
    let ru = app.sh.cat.lang == ddc_ui::Lang::Ru;
    let (dup, lost) = if ru {
        (
            "\u{414}\u{443}\u{431}\u{43b}\u{438}\u{440}\u{443}\u{44e}\u{449}\u{430}\u{44f}\
             \u{441}\u{44f} \u{441}\u{442}\u{435}\u{43d}\u{430}",
            "\u{421}\u{441}\u{44b}\u{43b}\u{43a}\u{430} \
             \u{43f}\u{43e}\u{442}\u{435}\u{440}\u{44f}\u{43d}\u{430}",
        )
    } else {
        ("duplicate wall", "reference lost")
    };
    app.warn_uniq = (0..n)
        .map(|i| ddc_model::ElementWarning {
            table: "wall",
            id: 200 + i as i64,
            message: if i % 2 == 0 { dup.into() } else { lost.into() },
        })
        .chain((0..n / 4).map(|i| ddc_model::ElementWarning {
            table: DATA_TABLE,
            id: 500 + i as i64,
            message: lost.into(),
        }))
        .collect();
    app.faults.list = app
        .warn_uniq
        .iter()
        .map(|w| super::faults::Fault {
            tone: super::faults::tone_of(w),
            table: w.table,
            id: w.id,
            level: None,
            level_name: dup.into(),
            category: String::new(),
            reason: w.message.clone(),
        })
        .collect();
    app.warnings_open = true;
    app.warnings_window(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: i64, m: &str) -> ElementWarning {
        ElementWarning {
            table: "wall".into(),
            id,
            message: m.into(),
        }
    }

    #[test]
    fn errors_and_warnings_share_one_window_in_two_sections() {
        fn texts(s: &egui::Shape, out: &mut Vec<(f32, String)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.pos.y, t.galley.text().to_string())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        a.warn_uniq = vec![
            ElementWarning { table: "wall", id: 1, message: "duplicate instance".into() },
            ElementWarning { table: DATA_TABLE, id: 2, message: "file data".into() },
        ];
        a.faults.list = vec![];
        a.warnings_open = true;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0));
        let mut seen = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let out = ctx.run(input, |ctx| a.warnings_window(ctx));
            seen.clear();
            out.shapes.iter().for_each(|c| texts(&c.shape, &mut seen));
        }
        let at = |key: &str| {
            let want = format!("{} · 1", a.sh.cat.t(key));
            seen.iter().find(|t| t.1 == want).map(|t| t.0).unwrap_or_else(|| panic!("no section {want}: {seen:?}"))
        };
        assert!(at("norms.filter.error") < at("norms.filter.warning"));
    }

    #[test]
    fn a_row_names_its_level_current_first_and_show_goes_there() {
        fn texts(s: &egui::Shape, out: &mut Vec<(egui::Rect, String)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.visual_bounding_rect(), t.galley.text().to_string())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        let up = a.ed.model.add_level("Upper test level", 9.0).unwrap();
        let wt: i64 = a.ed.model.sql().query_row("SELECT id FROM wall_type LIMIT 1", [], |r| r.get(0)).unwrap();
        let below = a.ed.level;
        let mut wall = |level, y| {
            let spec = ddc_model::WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            a.ed.model.add_wall(&spec).unwrap()
        };
        let (low, high) = (wall(below, 0.0), wall(up, 5.0));
        a.warn_uniq = [low, high].map(|id| ElementWarning { table: "wall", id, message: "duplicate instance".into() }).into();
        a.faults.list = [(low, below, "Lower test level"), (high, up, "Upper test level")]
            .map(|(id, level, name)| super::super::faults::Fault {
                tone: super::super::faults::Tone::Warning,
                table: "wall",
                id,
                level: Some(level),
                level_name: name.into(),
                category: String::new(),
                reason: String::new(),
            })
            .into();
        a.ed.set_level(up);
        a.warnings_open = true;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut frame = |a: &mut EditorApp, events: Vec<egui::Event>| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0));
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let out = ctx.run(input, |ctx| a.warnings_window(ctx));
            let mut seen = Vec::new();
            out.shapes.iter().for_each(|c| texts(&c.shape, &mut seen));
            seen
        };
        for _ in 0..3 {
            frame(&mut a, vec![]);
        }
        let seen = frame(&mut a, vec![]);
        let row = |part: &str| seen.iter().find(|t| t.1.contains(part)).map(|t| t.0).unwrap_or_else(|| panic!("no {part}: {seen:?}"));
        let (upper, lower) = (row("Upper test level"), row("Lower test level"));
        assert!(upper.top() < lower.top(), "the current level comes first");
        let show = a.sh.cat.t("warn.show");
        let at = seen
            .iter()
            .filter(|t| t.1 == show)
            .min_by(|x, y| (x.0.center().y - lower.center().y).abs().total_cmp(&(y.0.center().y - lower.center().y).abs()))
            .expect("Show button")
            .0
            .center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut a, vec![egui::Event::PointerMoved(at)]);
        frame(&mut a, vec![button(true)]);
        frame(&mut a, vec![button(false)]);
        assert_eq!(a.ed.selection, vec![Sel::Wall(low)]);
        assert_eq!(a.ed.level, below);
    }

    #[test]
    fn a_counter_with_several_faults_opens_the_warnings_window() {
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
        let fault = |id| super::super::faults::Fault {
            tone: super::super::faults::Tone::Error,
            table: "wall",
            id,
            level: None,
            level_name: String::new(),
            category: String::new(),
            reason: String::new(),
        };
        a.faults.list = vec![fault(1), fault(2)];
        a.fault_click(super::super::faults::Tone::Error);
        assert!(a.warnings_open);
    }

    #[test]
    fn grouping_and_csv() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let ws = vec![
            w(1, "overlaps wall 2: x"),
            w(5, "duplicate instance"),
            w(2, "overlaps wall 1: x"),
        ];
        let g = grouped(&ws);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].0, g[0].1.len()), ("overlap", 2));
        let csv = warnings_csv(&ws, |k| format!("K{k}"), true);
        assert!(csv.starts_with('\u{FEFF}'));
        assert!(csv.ends_with("\r\n"));
        let lines: Vec<&str> = csv.trim_start_matches('\u{FEFF}').lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "type;table;id;message");
        assert!(
            lines[1].starts_with(&format!("Koverlap;wall;1;{}", crate::app2_fx::fx("warn_overlaps_wall"))),
            "{}",
            lines[1]
        );
        assert!(warnings_csv(&[w(3, "say \"hi\"")], |k| k.into(), false).contains("\"say \"\"hi\"\"\""));
        let en = warnings_csv(&[w(4, "=cmd()")], |k| k.into(), false);
        assert!(en.starts_with("\u{FEFF}type,table,id,message\r\n"), "{en}");
        assert!(en.contains(",wall,4,'=cmd()\r\n"), "{en}");
    }

    /// An infinite number in the opened file is told once, although it is in the app's first list.
    #[test]
    fn an_infinite_number_in_the_opened_file_raises_a_toast() {
        let d = std::env::temp_dir().join(format!("ddc-warn-inf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("p.ddc");
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.model
            .sql()
            .execute_batch("CREATE TABLE probe_inf(x REAL); INSERT INTO probe_inf VALUES (1.5);")
            .unwrap();
        ed.model.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        // in place: the seal of the file still holds
        rusqlite::Connection::open(&p).unwrap().execute("UPDATE probe_inf SET x = 9e999", []).unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.ed.open_project(&p).unwrap();
        a.ed.model.finite_wait(std::time::Duration::from_secs(20)).expect("the scan finds it");
        let told = |a: &EditorApp| a.sh.toasts.history.iter().filter(|t| t.1.contains("probe_inf")).count();
        a.refresh_warnings();
        assert_eq!(told(&a), 1, "{:?}", a.sh.toasts.history);
        assert!(a.warnings.1.iter().any(|w| w.table == DATA_TABLE));
        a.ed.reload().unwrap();
        a.refresh_warnings();
        assert_eq!(told(&a), 1, "told once");
        drop(a);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// "Show" on a warning of a room (not only walls) selects the room and frames the plan on it;
    /// the status-bar list goes to the same element.
    #[test]
    fn show_goes_to_a_flagged_room() {
        use crate::wall_tool::{Event, Mode};
        let mut a = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "t".into());
        a.ed.set_mode(Mode::Rect);
        a.ed.handle(Event::Move(ddc_geom::v2(10.0, 10.0)));
        a.ed.handle(Event::Press(ddc_geom::v2(10.0, 10.0)));
        a.ed.handle(Event::Move(ddc_geom::v2(16.0, 14.0)));
        a.ed.handle(Event::Release(ddc_geom::v2(16.0, 14.0)));
        a.ed.set_mode(Mode::Select);
        let level = a.ed.level;
        let room = a
            .ed
            .model
            .add_room(&ddc_model::RoomSpec { level, name: "R".into(), number: "1".into(), point: (13.0, 12.0), height: 3.0 })
            .unwrap();
        a.ed.reload().unwrap();
        a.plan.center = ddc_geom::v2(-50.0, -50.0);
        a.show_warning("room", room);
        assert_eq!(a.ed.selection, vec![Sel::Room(room)]);
        let c = a.plan.center;
        assert!((10.0..=16.0).contains(&c.x) && (10.0..=14.0).contains(&c.y), "plan not on the room: {c:?}");
        a.ed.selection.clear();
        let f = super::super::faults::Fault {
            tone: super::super::faults::tone_of(&w(room, "x")),
            table: "room",
            id: room,
            level: None,
            level_name: String::new(),
            category: String::new(),
            reason: String::new(),
        };
        assert!(super::super::faults::select_fault(&mut a.ed, &f));
        assert_eq!(a.ed.selection, vec![Sel::Room(room)]);
    }

    /// Every category name of the model summary is read whole in every language and panel width,
    /// and its count stands clear of it.
    #[test]
    fn model_summary_names_are_whole_in_every_language() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.refresh_warnings();
        a.level_totals.truncate(1);
        a.level_totals[0].categories = ddc_model::SUMMARY_CATEGORIES
            .iter()
            .map(|c| CategoryTotal { key: c.0, count: 4711, ..Default::default() })
            .collect();
        let t = crate::shell::tokens(&a.sh.theme);
        let ctx = ddc_ui::theme::headless_ctx();
        let mut wrapped = 0;
        for lang in ddc_ui::i18n::Lang::ALL {
            crate::with_test_locale(*lang, || {
                for w in [240.0, ui_kit::PROPS_W, 320.0, 400.0] {
                    let mut shapes = vec![];
                    for _ in 0..2 {
                        let raw = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, 4000.0))),
                            ..Default::default()
                        };
                        shapes = ctx
                            .run(raw, |ctx| {
                                ctx.data_mut(|d| d.remove::<Vec<ui_kit::KeyRow>>(ui_kit::key_log_id()));
                                let _ = a.sh.theme.apply(ctx);
                                egui::CentralPanel::default().show(ctx, |ui| a.model_totals(ui, &t));
                            })
                            .shapes;
                    }
                    let names = ctx.data(|d| d.get_temp::<Vec<ui_kit::KeyRow>>(ui_kit::key_log_id())).unwrap_or_default();
                    assert_eq!(names.len(), ddc_model::SUMMARY_CATEGORIES.len(), "{} {w}", lang.code());
                    let counts: Vec<egui::Rect> = shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            egui::Shape::Text(x) if x.galley.text() == "4711" => {
                                Some(egui::Rect::from_min_size(x.pos, x.galley.size()))
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(counts.len(), names.len(), "{} {w}: one count per name", lang.code());
                    for (name, r, lines, cut) in &names {
                        wrapped += usize::from(*lines > 1);
                        assert!(!cut && r.right() <= w, "{} {w}: {name:?} is cut", lang.code());
                        let hit = counts.iter().any(|c| c.intersects(r.shrink(0.5)));
                        assert!(!hit, "{} {w}: a count lies on {name:?}", lang.code());
                    }
                }
            });
        }
        assert!(wrapped > 0, "no name was too long for its column: the test shows nothing");
    }

    #[test]
    fn a_missing_inner_stringer_is_told_with_the_gap_it_needs() {
        let told = |gap: f64, got: f64| {
            let message = ddc_model::NarrowStringer { gap, got, set: 0.05 }.to_string();
            let w = ElementWarning { table: "stair", id: 1, message };
            assert_eq!(warning_kind(&w), "stringer");
            warning_text(&w)
        };
        let len = |m: f64| crate::units::display_length(m, crate::units::active_units());
        let (out, narrow) = (told(0.0, 0.0), told(0.06, 0.03));
        assert!(out.contains(&len(0.1)) && !out.contains('{'), "{out}");
        assert!(narrow.contains(&len(0.03)) && narrow.contains(&len(0.05)) && !narrow.contains('{'), "{narrow}");
        assert_ne!(out, narrow);
    }

    /// A new storey height leaves a stair unbuilt: 2.7 m is 15 risers, 14 of them in the first flight.
    #[test]
    fn a_stair_left_unbuilt_is_an_error_in_every_language() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let a = m.add_level("L1", 0.0).unwrap();
        let b = m.add_level("L2", 3.0).unwrap();
        let shape = ddc_model::StairShape::L { left: true, first: Some(14) };
        let st = m.add_stair(&ddc_model::StairSpec { shape, ..ddc_model::StairSpec::straight(a, b, (0.0, 0.0), 0.0) }).unwrap();
        m.update_level(b, "L2", 2.7).unwrap();
        let ws = m.cut_warnings().unwrap();
        let w = ws.iter().find(|w| w.table == "stair").expect("told");
        assert_eq!((w.id, warning_kind(w)), (st, "stair_level"));
        assert_eq!(super::super::faults::tone_of(w), super::super::faults::Tone::Error);
        for &lang in ddc_ui::i18n::Lang::ALL {
            crate::set_ui_lang(lang);
            let t = warning_text(w);
            assert!(t.contains("14") && t.contains("15") && !t.contains('{'), "{lang:?}: {t}");
        }
        crate::set_ui_lang(ddc_ui::i18n::Lang::En);
    }

    #[test]
    fn a_curtain_panel_without_room_is_told_with_its_field() {
        let w = ElementWarning { table: "curtain_wall", id: 1, message: ddc_model::PanelWithoutRoom { column: 5, row: 2 }.to_string() };
        assert_eq!(warning_kind(&w), "panel_room");
        let text = warning_text(&w);
        assert!(text.contains('5') && text.contains('2') && !text.contains('{') && !text.contains("without room"), "{text}");
    }

    #[test]
    fn a_roof_with_a_gap_is_told_in_every_language() {
        let w = ElementWarning { table: "roof", id: 1, message: ddc_model::OpenRoof { x: 14.0, y: 15.0 }.to_string() };
        assert_eq!(warning_kind(&w), "other");
        for &lang in ddc_ui::i18n::Lang::ALL {
            crate::set_ui_lang(lang);
            let t = warning_text(&w);
            assert!(t.contains("14") && t.contains("15") && !t.contains('{') && !t.contains("roof body"), "{lang:?}: {t}");
        }
        crate::set_ui_lang(ddc_ui::i18n::Lang::En);
    }

    /// A window a new roof leaves above the wall top is told at once, with the cause and the way
    /// out, in every language; it goes when the window is lowered by the number named.
    #[test]
    fn an_opening_above_the_wall_top_is_told_with_its_cause() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        let m = &mut a.ed.model;
        let layer = |t| ddc_model::LayerSpec { material: "M".into(), thickness: t };
        let level = m.add_level("Told", 0.0).unwrap();
        let wall_type = m.add_wall_type("Told", &[layer(0.2)]).unwrap();
        let spec = ddc_model::WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let wall = m.add_wall(&spec).unwrap();
        let window = m.add_opening(wall, &ddc_model::OpeningSpec { along: 4.0, width: 1.0, sill: 0.9, height: 1.5, kind: "window".into() }).unwrap();
        a.refresh_warnings();
        let n = a.warnings.1.len();
        let toasts = a.sh.toasts.history.len();
        a.ed.model.set_wall_top_profile(wall, Some(&[(0.0, 2.3674), (10.0, 2.3674)])).unwrap();
        a.refresh_warnings();
        assert_eq!(a.warnings.1.len(), n + 1);
        assert_eq!(a.sh.toasts.history.len(), toasts + 1, "told right after the action");
        let w = a.warnings.1.iter().find(|w| w.table == "opening").unwrap().clone();
        assert_eq!((w.id, warning_kind(&w)), (window, "opening_above"));
        assert_eq!(a.ed.model.check_integrity().unwrap().iter().filter(|i| i.problem == w.message).count(), 1, "one message for both places");
        let by_roof = ElementWarning { message: w.message.replace("): lower", "): the roof lowers the wall here; lower"), ..w.clone() };
        for &lang in ddc_ui::i18n::Lang::ALL {
            crate::set_ui_lang(lang);
            let (hand, roof) = (warning_text(&w), warning_text(&by_roof));
            assert_ne!(hand, roof, "{lang:?}");
            for t in [&hand, &roof] {
                assert!(t.contains("33") && !t.contains('{') && !t.contains("opening above wall top"), "{lang:?}: {t}");
            }
        }
        crate::set_ui_lang(ddc_ui::i18n::Lang::En);
        assert!(warning_text(&by_roof).contains("raise the roof"));
        assert!(warning_text(&w).contains("raise the wall"));
    }

    #[test]
    fn warnings_follow_a_write_that_kept_the_revision() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.refresh_warnings();
        let first = a.warnings.0;
        assert_eq!(first, a.ed.cache_key());
        a.ed.model.add_level("Behind", 9.0).unwrap();
        a.refresh_warnings();
        assert_ne!(a.warnings.0, first, "a model swap or undo to an equal revision refreshes");
    }

    /// A new project has nothing to sum: the panel shows its empty state, not rows of zeros. A
    /// model of script members lists members with their length and mass and no walls.
    #[test]
    fn model_summary_lists_only_what_the_model_holds() {
        use ddc_model::{SolidForm, SolidFrame, SolidIfc, SolidSection, SolidSpec};
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "t".into());
        a.refresh_warnings();
        assert!(!a.level_totals.is_empty());
        assert_eq!(summary_rows(&a.level_totals, None), vec![]);
        let r = vec![ddc_geom::v2(0.0, 0.0), ddc_geom::v2(0.2, 0.0), ddc_geom::v2(0.2, 0.2), ddc_geom::v2(0.0, 0.2)];
        let s = SolidSpec {
            level: a.ed.level,
            name: "leg".into(),
            void: false,
            material: "S355".into(),
            ifc: Some(SolidIfc { class: "IfcMember".into(), predefined: "MEMBER".into() }),
            frame: SolidFrame::default(),
            form: SolidForm::Extrusion { profile: SolidSection::polygon(r), start: 0.0, end: 6.0 },
        };
        a.ed.model.add_solid(&s).unwrap();
        a.warnings.0 = (u64::MAX, 0);
        a.refresh_warnings();
        let rows = summary_rows(&a.level_totals, Some(a.ed.level));
        assert_eq!(rows.iter().map(|c| c.key).collect::<Vec<_>>(), ["member"]);
        assert!((rows[0].length - 6.0).abs() < 1e-9 && rows[0].mass > 0.0, "{rows:?}");
        for c in ddc_model::SUMMARY_CATEGORIES {
            let k = format!("type_dialog.warn.cat.{}", c.0);
            assert_ne!(crate::tr(&k, &[]), k, "no label for {}", c.0);
        }
    }

    #[test]
    fn warnings_export_uses_the_shared_writer() {
        let src = include_str!("warn.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        assert!(code.contains("ddc_geom::csv::file("));
        assert!(!code.contains("replace('\"', \"\\\"\\\"\")"), "own quoting is back");
    }
}

#[cfg(test)]
#[test]
fn symmetric_overlap_pairs_collapse() {
    let w = |id: i64, o: i64| ElementWarning {
        table: "wall",
        id,
        message: format!("overlaps wall {o}: corner join skipped, butt ends used"),
    };
    let u = dedupe_pairs(&[w(1, 5), w(5, 1), w(2, 3)]);
    assert_eq!(u.iter().map(|x| x.id).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(other_id(&u[0]), Some(5));
}
