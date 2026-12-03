// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Totals tab of a result: count, area and volume of its elements, what the ERP check still
//! misses on them, and the facts the AI assumed about them. No prices.
//! Everything is read from the live model and kept only for one result and one `ModelKey`, so
//! undo, redo, a manual edit and a reopened file never show an older number.

use super::kit::{self, space, Button};
use super::result_tabs::{self, Count, ModelKey, ResultInfo, BODY_MAX};
use super::{Action, Cx};
use crate::ai::rows;
use crate::editor::Editor;
use crate::shell::EditorApp;
use crate::units::{self, Units};
use ddc_model::checks::{run_all, CheckScope, Finding};
use ddc_model::scope::FactSource;
use ddc_model::{ElKey, Model, OpMark};
use ddc_ui::theme::Role;
use ddc_ui::Catalog;
use egui::Ui;
use std::collections::{BTreeMap, HashMap, HashSet};

/// False keeps the tab off the strip.
pub const READY: bool = true;
/// Findings listed; the rest are counted in one line.
const GAPS: usize = 8;
/// Assumed facts listed.
const FACTS: usize = 8;
/// Findings read from the check.
const LIMIT: usize = 200;

/// How a row's area and volume treat openings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Openings {
    /// Doors, windows, holes and shafts are taken out.
    Deducted,
    /// The number covers the whole face, openings included.
    Included,
    /// The kind has no openings.
    Without,
}

impl Openings {
    /// From the tables the numbers are read from: `wall_face_areas().net`, `wall_qty`, `slab_qty`,
    /// `roof_qty` and `ceiling_qty` are measured after the cuts.
    pub fn of(table: &str) -> Openings {
        match table {
            "wall" | "slab" | "roof" | "ceiling" => Openings::Deducted,
            "curtain_wall" => Openings::Included,
            _ => Openings::Without,
        }
    }

    fn key(self) -> Option<&'static str> {
        match self {
            Openings::Deducted => Some("ai.totals.openings_out"),
            Openings::Included => Some("ai.totals.openings_in"),
            Openings::Without => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub table: &'static str,
    pub n: usize,
    pub area: f64,
    pub volume: f64,
    /// Elements of the line with neither an area nor a volume.
    pub not_measured: usize,
    pub keys: Vec<ElKey>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub lines: Vec<Line>,
}

/// Totals of `ids` as the model is now, from the same numbers as the `quantities` tool.
pub fn totals(ed: &Editor, ids: &[ElKey]) -> Totals {
    let want: HashSet<(&str, i64)> = ids.iter().map(|k| (k.0.as_str(), k.1)).collect();
    let mut by_el: HashMap<(&'static str, i64), (f64, f64)> = HashMap::new();
    for q in rows::element_materials(&ed.model) {
        if !want.contains(&(q.table, q.id)) {
            continue;
        }
        let e = by_el.entry((q.table, q.id)).or_default();
        e.0 += q.volume;
        // every layer of an element reports the same face or plan area: take it once
        e.1 = e.1.max(q.area);
    }
    let mut lines: BTreeMap<&'static str, Line> = BTreeMap::new();
    let mut found: HashSet<(&'static str, i64)> = HashSet::new();
    let all = rows::rows(ed);
    for r in all.iter() {
        let (table, id) = (rows::key_of(r).table(), r.id());
        if !want.contains(&(table, id)) || !found.insert((table, id)) {
            continue;
        }
        let own = |k: &str| r.nums.iter().find(|n| n.0 == k).map(|n| n.1);
        let q = by_el.get(&(table, id)).copied().or_else(|| {
            let (v, a) = (own("volume"), own("area"));
            (v.is_some() || a.is_some()).then(|| (v.unwrap_or(0.0), a.unwrap_or(0.0)))
        });
        let l = lines.entry(table).or_insert_with(|| Line {
            table,
            n: 0,
            area: 0.0,
            volume: 0.0,
            not_measured: 0,
            keys: vec![],
        });
        l.n += 1;
        l.keys.push((table.to_string(), id));
        match q {
            Some((v, a)) => {
                l.volume += v;
                l.area += a;
            }
            None => l.not_measured += 1,
        }
    }
    let mut lines: Vec<Line> = lines.into_values().collect();
    lines.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.table.cmp(b.table)));
    Totals { lines }
}

/// What the ERP check finds on `ids`: the same rules as the package (`link::qa::RULES`), so the
/// tab never says "ready" where the package would stop.
pub fn gaps(m: &Model, ids: &[ElKey]) -> Result<Vec<Finding>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let scope = CheckScope::Elements(ids.to_vec());
    let mut v = run_all(m, Some(&crate::link::qa::RULES), &scope, LIMIT).map_err(|e| e.to_string())?;
    // what stops the package first; the order inside each half stays
    v.sort_by_key(|f| !crate::link::qa::blocks(f, false));
    Ok(v)
}

/// The findings about elements, and how many more the rules' summary lines stand for.
fn listed(found: Vec<Finding>) -> (Vec<Finding>, usize) {
    let (sums, v): (Vec<Finding>, Vec<Finding>) = found.into_iter().partition(|f| f.msg_key == "ai.check.more");
    let n = sums.iter().filter_map(|f| f.args.first()?.1.parse::<usize>().ok()).sum();
    (v, n)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Assumed {
    pub key: ElKey,
    pub name: String,
    pub value: String,
    pub unit: String,
}

/// Facts the AI marked as assumed on `ids` that no person confirmed: the only stored source.
pub fn assumed(m: &Model, ids: &[ElKey]) -> Vec<Assumed> {
    let want: HashSet<(&str, i64)> = ids.iter().map(|k| (k.0.as_str(), k.1)).collect();
    m.facts()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.spec.source == FactSource::Assumed && f.confirmed_by.is_none())
        .filter(|f| want.contains(&(f.spec.subject.kind.as_str(), f.spec.subject.id)))
        .map(|f| Assumed {
            key: (f.spec.subject.kind.clone(), f.spec.subject.id),
            name: f.spec.name,
            value: f.spec.value,
            unit: f.spec.unit,
        })
        .collect()
}

/// What the tab shows, for one state of the model.
#[derive(Clone, Debug)]
struct Shown {
    key: ModelKey,
    mark: OpMark,
    totals: Totals,
    gaps: Result<Vec<Finding>, String>,
    /// Findings the rules counted and did not list.
    over: usize,
    assumed: Vec<Assumed>,
}

#[derive(Default)]
pub struct State {
    shown: Option<Shown>,
}

impl State {
    /// Recomputes only when the model or the result changed; an idle frame reads nothing.
    fn refresh(&mut self, ed: &Editor, r: &ResultInfo) {
        if self.of(r).is_some() {
            return;
        }
        let t = totals(ed, &r.live());
        // a row that is not an element must not be reported as a gap
        let live: Vec<ElKey> = t.lines.iter().flat_map(|l| l.keys.iter().cloned()).collect();
        let (gaps, over) = match gaps(&ed.model, &live) {
            Ok(v) => {
                let (v, n) = listed(v);
                (Ok(v), n)
            }
            Err(e) => (Err(e), 0),
        };
        self.shown = Some(Shown {
            key: r.key,
            mark: r.mark,
            gaps,
            over,
            assumed: assumed(&ed.model, &live),
            totals: t,
        });
    }

    /// What was read for exactly this result and model.
    fn of(&self, r: &ResultInfo) -> Option<&Shown> {
        self.shown.as_ref().filter(|s| s.key == r.key && s.mark == r.mark)
    }
}

/// The tab has buttons that go to elements only.
pub enum Do {}

/// Before the draw, every frame with a result. A closed tab reads nothing.
pub fn sync(st: &mut State, app: &mut EditorApp, r: &ResultInfo, open: bool) {
    if open {
        st.refresh(&app.ed, r);
    }
}

pub fn act(_st: &mut State, _app: &mut EditorApp, _r: &ResultInfo, d: Do) {
    match d {}
}

/// Gaps of this model, once the tab has read them; a warning when one stops the package.
pub fn count(st: &State, r: &ResultInfo) -> Option<Count> {
    let s = st.of(r)?;
    let v = s.gaps.as_ref().ok()?;
    let n = v.len() + s.over;
    // a zero next to the word would read as a total
    (n > 0).then_some(Count { n, alert: v.iter().any(|f| crate::link::qa::blocks(f, false)) })
}

/// Count, area and volume in one line: only what the elements have.
fn numbers(cat: &Catalog, l: &Line, u: Units) -> String {
    let mut parts = vec![cat.plural("ai.totals.count", l.n as u64)];
    if l.area > 1e-9 {
        parts.push(units::fmt_area_in_lang(l.area, u, cat.lang));
    }
    if l.volume > 1e-9 {
        parts.push(units::fmt_volume_lang(l.volume, u, units::precision().1, cat.lang));
    }
    parts.join(" \u{b7} ")
}

pub fn show(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    r: &ResultInfo,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let Some(s) = st.of(r) else { return };
    egui::ScrollArea::vertical()
        .id_salt("ai.totals")
        .scroll_offset(egui::vec2(0.0, if std::env::var("DDC_SHOT_TAB").as_deref() == Ok("totals_down") { 9000.0 } else { 0.0 }))
        // the gap under the list is part of the height
        .max_height(BODY_MAX - ui.spacing().item_spacing.y)
        .auto_shrink([false, true])
        .show(ui, |ui| body(ui, cx, s, acts, hot));
}

fn body(ui: &mut Ui, cx: &Cx<'_>, s: &Shown, acts: &mut Vec<Action>, hot: &mut Option<Vec<ElKey>>) {
    let (th, cat) = (cx.th, cx.cat);
    let u = units::active_units();
    if s.totals.lines.is_empty() {
        kit::caption(ui, th, &cat.t("ai.totals.empty"));
        return;
    }
    for l in &s.totals.lines {
        let r = kit::say(ui, th, &super::ctx_chips::cat_name(cat, l.table), Role::BodyStrong, "text.primary");
        let n = kit::say(ui, th, &numbers(cat, l, u), Role::Body, "text.primary");
        if r.hovered() || n.hovered() {
            *hot = Some(l.keys.clone());
        }
        if let Some(k) = Openings::of(l.table).key().filter(|_| l.area > 1e-9 || l.volume > 1e-9) {
            kit::caption(ui, th, &cat.t(k));
        }
        if l.not_measured > 0 {
            kit::caption(ui, th, &cat.plural("ai.totals.not_measured", l.not_measured as u64));
        }
        ui.add_space(space::XS);
    }
    ui.add_space(space::SM);
    kit::say(ui, th, &cat.t("ai.totals.erp"), Role::BodyStrong, "text.primary");
    match &s.gaps {
        Err(_) => {
            super::result_params::note(ui, th, true, &cat.t("ai.check.failed"));
        }
        Ok(v) if v.is_empty() => {
            kit::caption(ui, th, &cat.t("ai.totals.erp_ok"));
        }
        Ok(v) => {
            for (i, f) in v.iter().take(GAPS).enumerate() {
                ui.push_id(("ai_totals_gap", i), |ui| {
                    let stops = crate::link::qa::blocks(f, false);
                    let word = cat.t(if stops { "ai.totals.stops" } else { "ai.totals.note" });
                    let text = format!("{word}: {}", super::checks::message(cat, f, u));
                    kit::say(ui, th, &text, Role::Body, "text.primary");
                    let (label, tip) = (cat.t("ai.totals.go"), cat.t("ai.totals.go.tip"));
                    let none = cat.t("ai.totals.go.none");
                    let on = f.elements.iter().any(|k| crate::clip_tools::sel_of(&k.0, k.1).is_some());
                    let b = Button::secondary(&label)
                        .small()
                        .enabled(on)
                        .tooltip(if on { &tip } else { &none }, "")
                        .show(ui, th);
                    if b.hovered() && on {
                        *hot = Some(f.elements.clone());
                    }
                    if b.clicked() {
                        acts.push(Action::Result(result_tabs::Do::Goto(f.elements.clone())));
                    }
                });
                ui.add_space(space::XS);
            }
            let more = v.len().saturating_sub(GAPS) + s.over;
            if more > 0 {
                kit::caption(ui, th, &cat.plural("ai.totals.more", more as u64));
            }
        }
    }

    if s.assumed.is_empty() {
        return;
    }
    ui.add_space(space::SM);
    kit::say(ui, th, &cat.t("ai.totals.assumed"), Role::BodyStrong, "text.primary");
    for a in s.assumed.iter().take(FACTS) {
        let value = [a.value.as_str(), a.unit.as_str()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\u{a0}");
        let r = kit::say(ui, th, &format!("{}: {value}", a.name), Role::Body, "text.primary");
        if r.hovered() {
            *hot = Some(vec![a.key.clone()]);
        }
    }
    if s.assumed.len() > FACTS {
        kit::caption(ui, th, &cat.plural("ai.totals.more", (s.assumed.len() - FACTS) as u64));
    }
}

#[cfg(test)]
#[path = "result_totals_tests.rs"]
mod tests;
