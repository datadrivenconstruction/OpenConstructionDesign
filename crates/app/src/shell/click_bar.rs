// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The body of the bar over a selection, in every interface mode: what is selected (one chip per
//! kind narrows the selection), the type, the key values typed in place with a live preview,
//! a roof's slope per edge, a wall's top and end joins as lists, then the kind's actions, Ask AI and delete. Values and types are
//! written by `click_edit` as the assistant's own steps, one undo step per change.

use crate::fault::Said as _;
use super::{btn_reason, k, ctx_cmds, DELETE_CMD};
use crate::click_edit::{self as ce, Field, Live, Types};
use crate::shell::EditorApp;
use crate::tr;
use ddc_ui::{theme::Role, widgets};
use egui::{pos2, Rect, Sense, Vec2};
use std::collections::HashMap;

/// Width of a value field, points; a roof edge field is narrower.
const FIELD_W: f32 = 92.0;
const EDGE_W: f32 = 60.0;
/// Widest the slim bar grows with its values shown.
const MORE_W: f32 = 520.0;
/// Roof edges shown as fields; a roof with more is edited in the properties panel.
const EDGES_MAX: usize = 8;

/// What the bar read from the selection, kept until the selection or the model changes.
#[derive(Default)]
pub struct Bar {
    key: Option<(u64, u64)>,
    /// The slim bar shows its values ("more"); closed again by another selection.
    pub more: bool,
    items: Vec<(&'static str, i64)>,
    kinds: Vec<(&'static str, usize)>,
    fields: Vec<Field>,
    types: Option<Types>,
    edges: Option<Vec<Option<f64>>>,
    /// Lists of a wall selection: what the top holds to, how each end joins.
    picks: Vec<ce::Pick>,
    /// One stair: risers, treads, run length and its code checks.
    stair: Option<(usize, usize, f64, Vec<crate::elem::fields::stair::Check>)>,
    /// Selected railings: the guard checks, and the stairs they follow.
    railing: Option<Vec<crate::elem::fields::stair::Check>>,
    railing_hosts: Vec<(&'static str, i64)>,
    /// Overhang per roof edge (None: the roof's) and the roof's overhang.
    eaves: Option<(Vec<Option<f64>>, f64)>,
    levels: Vec<String>,
    /// Typed text per field name (`edge.N` / `eave.N` for a roof edge's slope / overhang).
    bufs: HashMap<String, String>,
    /// The field that has the keyboard: its text is not reset by a preview's reload.
    editing: Option<String>,
    pub live: Option<Live>,
    /// (field, why) of the last refused value.
    err: Option<(String, String)>,
    /// Roof edge under the pointer or the caret, for the marks on the view.
    pub hot_edge: Option<usize>,
}

fn sel_hash(sel: &[crate::editor::Sel]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    sel.hash(&mut h);
    h.finish()
}

/// Id of the value field `name`: fixed, so a test or a script can focus it.
pub fn field_id(name: &str) -> egui::Id {
    egui::Id::new(("ddc.clickbar.field", name))
}

fn label_of(name: &str) -> String {
    if name == ce::LENGTH {
        return tr("quick.hud.length", &[]);
    }
    tr(&format!("click.f.{name}"), &[])
}

fn kind_label(t: &str, n: usize) -> String {
    let name = ce::kind_title(t);
    if n > 1 {
        format!("{name} \u{b7} {n}")
    } else {
        name
    }
}

impl Bar {
    /// Reads the selection again when it or the model changed; typed text survives a reload
    /// made by its own preview.
    pub fn refresh(&mut self, ed: &crate::editor::Editor) {
        let key = (sel_hash(&ed.selection), ed.revision);
        if self.key == Some(key) {
            return;
        }
        let same_sel = self.key.is_some_and(|k| k.0 == key.0);
        self.key = Some(key);
        self.more &= same_sel;
        self.items = ce::items(&ed.selection);
        self.kinds = ce::kinds(&self.items);
        self.fields = ce::fields(&ed.model, &self.items);
        self.types = ce::types(&ed.model, &self.items);
        self.edges = ce::roof_edges(&ed.model, &self.items);
        self.picks = ce::picks(&ed.model, &self.items);
        self.stair = ce::stair_checks(&ed.model, &self.items);
        self.railing = ce::railing_checks(&ed.model, &self.items);
        self.railing_hosts = ce::railing_hosts(&ed.model, &self.items);
        self.eaves = ce::roof_eaves(&ed.model, &self.items);
        self.levels = crate::ai::modify_plan::levels(&ed.model).map(|v| v.into_iter().map(|l| l.1).collect()).unwrap_or_default();
        if !same_sel {
            // a preview of the last selection stays as its change: it is never taken back here
            self.live = None;
            self.err = None;
            self.editing = None;
            self.hot_edge = None;
        }
        let u = ed.tool.units;
        let keep = self.editing.clone();
        self.bufs.retain(|k, _| keep.as_deref() == Some(k.as_str()));
        for f in &self.fields {
            if keep.as_deref() != Some(f.name) {
                let shown = f.value.as_deref().map(|v| ce::shown(f.kind, v, u)).unwrap_or_default();
                self.bufs.insert(f.name.to_string(), shown);
            }
        }
        for (i, s) in self.edges.iter().flatten().enumerate() {
            let k = format!("edge.{i}");
            if keep.as_deref() != Some(k.as_str()) {
                self.bufs.insert(k, s.map(slope_text).unwrap_or_default());
            }
        }
        for (i, o) in self.eaves.iter().flat_map(|e| e.0.iter()).enumerate() {
            let k = format!("eave.{i}");
            if keep.as_deref() != Some(k.as_str()) {
                self.bufs.insert(k, o.map(|v| crate::units::edit_length(v, u)).unwrap_or_default());
            }
        }
    }

    pub fn items(&self) -> &[(&'static str, i64)] {
        &self.items
    }
}

/// Steps for `name` typed as `text` over the selection, or why the text is refused.
fn steps_for(app: &EditorApp, bar: &Bar, f: &Field, text: &str) -> Result<Vec<crate::ai::modify_plan::ToolStep>, String> {
    let v = ce::to_si(f.kind, text, app.ed.tool.units)?;
    if f.name == ce::LENGTH && !ddc_model::num_text::parse_stored(&v).is_some_and(|v| v > 1e-6) {
        return Err(tr("click.err.number", &[]));
    }
    Ok(ce::set_steps(&app.ed.model, &bar.items, f.name, &v))
}

fn slope_text(d: f64) -> String {
    crate::units::fmt_num(d, if d.fract() == 0.0 { 0 } else { 1 })
}

/// The roof's slopes with edge `i` typed as `text`: empty makes a gable.
fn edges_with(bar: &Bar, i: usize, text: &str) -> Result<Vec<Option<f64>>, String> {
    let mut v = bar.edges.clone().unwrap_or_default();
    let t = text.trim().trim_end_matches('\u{b0}').trim();
    let new = if t.is_empty() {
        None
    } else {
        let d = crate::units::parse_locale_number(t, crate::units::ui_decimal_mark())
            .ok()
            .filter(|d| *d > 0.0 && *d < 90.0)
            .ok_or_else(|| tr("click.err.slope", &[]))?;
        Some(d)
    };
    if let Some(s) = v.get_mut(i) {
        *s = new;
    }
    Ok(v)
}

/// The roof's edge overhangs with edge `i` typed as `text`: empty takes the roof's overhang.
fn eaves_with(bar: &Bar, i: usize, text: &str, u: crate::units::Units) -> Result<Vec<Option<f64>>, String> {
    let mut v = bar.eaves.clone().map(|e| e.0).unwrap_or_default();
    let new = if text.trim().is_empty() {
        None
    } else {
        let max = crate::units::edit_length(ddc_model::EAVE_MAX, u);
        let bad = || tr("click.err.eave", &[("max", max.as_str())]);
        let si = ce::to_si("length", text, u).map_err(|_| bad())?;
        let d = ddc_model::num_text::parse_stored(&si).filter(|d| (0.0..=ddc_model::EAVE_MAX).contains(d)).ok_or_else(bad)?;
        Some(d)
    };
    if let Some(s) = v.get_mut(i) {
        *s = new;
    }
    Ok(v)
}

impl EditorApp {
    /// One value field with its label: a preview while typing, Enter or Tab keeps it, Esc
    /// takes it back.
    fn click_field(&mut self, ui: &mut egui::Ui, bar: &mut Bar, f: &Field) {
        let th = self.sh.theme.clone();
        let label = label_of(f.name);
        let unit = match f.kind {
            "length" => crate::units::unit_label(self.ed.tool.units),
            "angle" => "\u{b0}",
            _ => "",
        };
        let n = bar.items.len();
        let mixed = f.value.is_none();
        let lid = ui.label(th.rich(Role::Caption, &label).color(th.c("text.secondary"))).id;
        if f.kind == "text" && !ce::FREE_TEXT.contains(&f.name) {
            self.click_words(ui, bar, f, &label);
            return;
        }
        let key = f.name.to_string();
        let mut buf = bar.bufs.get(&key).cloned().unwrap_or_default();
        let err = bar.err.as_ref().filter(|e| e.0 == key).map(|e| e.1.clone());
        let dash = "\u{2014}";
        let out = widgets::TextField::new(&mut buf)
            .id(field_id(f.name))
            .labelled_by(lid, &label)
            .hint(if mixed { dash } else { "" })
            .unit(unit)
            .width(FIELD_W)
            .right_aligned()
            .error(err.is_some())
            .error_text(err.as_deref().unwrap_or(""))
            .show(ui, &th);
        let resp = out.response.clone();
        let nn = n.to_string();
        let tip = if mixed {
            tr("click.tip.mixed", &[("n", nn.as_str())])
        } else if n > 1 {
            tr("click.tip.group", &[("n", nn.as_str())])
        } else {
            tr("click.tip.one", &[])
        };
        widgets::rich_tooltip_reason(resp.clone(), &th, &label, &tip, "Enter / Esc", err.as_deref().unwrap_or(""));
        if resp.has_focus() {
            bar.editing = Some(key.clone());
        } else if bar.editing.as_deref() == Some(key.as_str()) {
            bar.editing = None;
        }
        if out.cancelled {
            // the model and the text go back to what they were before the field took focus
            ce::drop_live(&mut self.ed, &mut bar.live);
            bar.err = None;
            bar.editing = None;
            bar.bufs.remove(&key);
            bar.key = None;
            return;
        }
        if out.changed && n <= ce::LIVE_MAX {
            match steps_for(self, bar, f, &buf) {
                Ok(steps) => match ce::preview(&mut self.ed, &mut bar.live, &key, steps) {
                    Ok(()) => bar.err = None,
                    Err(e) => bar.err = Some((key.clone(), e.in_words())),
                },
                // half-typed text: the last good preview stays, the field says what is wrong
                Err(e) => bar.err = Some((key.clone(), e)),
            }
        }
        if out.committed {
            bar.editing = None;
            // Enter over the shown (rounded) value writes nothing
            let untouched = bar.live.as_ref().is_none_or(|l| l.field != key)
                && f.value.as_deref().is_some_and(|v| buf.trim() == ce::shown(f.kind, v, self.ed.tool.units));
            let steps = if untouched || (mixed && buf.trim().is_empty()) { None } else { Some(steps_for(self, bar, f, &buf)) };
            bar.bufs.insert(key.clone(), buf);
            self.click_commit(bar, &key, steps);
            return;
        }
        bar.bufs.insert(key, buf);
    }

    /// Ends an edit of field `key`: a preview that already wrote these steps is kept, anything
    /// else is written now; a refusal takes the preview back and keeps the reason on the field.
    fn click_commit(
        &mut self,
        bar: &mut Bar,
        key: &str,
        steps: Option<Result<Vec<crate::ai::modify_plan::ToolStep>, String>>,
    ) {
        let ours = bar.live.as_ref().is_some_and(|l| l.field == key);
        match steps {
            None => ce::drop_live(&mut self.ed, &mut bar.live),
            Some(Err(e)) => {
                ce::drop_live(&mut self.ed, &mut bar.live);
                bar.err = Some((key.to_string(), e));
            }
            // the preview wrote exactly this: it is the change
            Some(Ok(s)) if s.is_empty() && ours => {
                bar.live = None;
                bar.err = None;
                self.click_done();
            }
            Some(Ok(s)) => {
                ce::drop_live(&mut self.ed, &mut bar.live);
                match ce::run(&mut self.ed, s) {
                    Ok(0) => bar.err = None,
                    Ok(_) => {
                        bar.err = None;
                        self.click_done();
                    }
                    Err(e) => bar.err = Some((key.to_string(), e.in_words())),
                }
            }
        }
        bar.key = None;
    }

    fn click_done(&mut self) {
        let n = ce::items(&self.ed.selection).len().to_string();
        self.ed.status = Some(tr("click.done", &[("n", n.as_str())]));
    }

    /// The per-edge slopes (or with `eave` the overhangs) of one roof; the numbers match the
    /// marks drawn on its edges.
    fn click_edges(&mut self, ui: &mut egui::Ui, bar: &mut Bar, eave: bool) {
        let edges = if eave { bar.eaves.clone().map(|e| e.0) } else { bar.edges.clone() };
        let Some(edges) = edges else { return };
        let Some(&(_, id)) = bar.items.first() else { return };
        let th = self.sh.theme.clone();
        let u = self.ed.tool.units;
        let roof_oh = bar.eaves.as_ref().map(|e| crate::units::edit_length(e.1, u)).unwrap_or_default();
        let label = tr(if eave { "click.f.eaves" } else { "click.f.edges" }, &[]);
        let lid = ui.label(th.rich(Role::Caption, &label).color(th.c("text.secondary"))).id;
        if edges.len() > EDGES_MAX {
            let n = edges.len().to_string();
            ui.label(th.rich(Role::Caption, &tr("click.edges.many", &[("n", n.as_str())])).color(th.c("text.secondary")));
            return;
        }
        if !eave {
            bar.hot_edge = None;
        }
        for i in 0..edges.len() {
            let key = format!("{}.{i}", if eave { "eave" } else { "edge" });
            let mut buf = bar.bufs.get(&key).cloned().unwrap_or_default();
            let err = bar.err.as_ref().filter(|e| e.0 == key).map(|e| e.1.clone());
            let name = tr("click.edge", &[("i", (i + 1).to_string().as_str())]);
            let out = widgets::TextField::new(&mut buf)
                .id(field_id(&key))
                .labelled_by(lid, &name)
                .hint(if eave { roof_oh.clone() } else { tr("click.gable_short", &[]) }.as_str())
                .unit(if eave { crate::units::unit_label(u) } else { "\u{b0}" })
                .width(EDGE_W)
                .right_aligned()
                .error(err.is_some())
                .error_text(err.as_deref().unwrap_or(""))
                .show(ui, &th);
            let resp = out.response.clone();
            if resp.hovered() || resp.has_focus() {
                bar.hot_edge = Some(i);
            }
            let tip = if eave { tr("click.tip.eave", &[("roof", roof_oh.as_str())]) } else { tr("click.tip.edge", &[]) };
            widgets::rich_tooltip_reason(resp.clone(), &th, &name, &tip, "Enter / Esc", err.as_deref().unwrap_or(""));
            if resp.has_focus() {
                bar.editing = Some(key.clone());
            }
            let steps = |b: &Bar, t: &str| {
                if eave {
                    eaves_with(b, i, t, u).map(|v| if Some(&v) == b.eaves.as_ref().map(|e| &e.0) { vec![] } else { vec![ce::eaves_step(id, &v)] })
                } else {
                    edges_with(b, i, t).map(|v| if Some(&v) == b.edges.as_ref() { vec![] } else { vec![ce::edges_step(id, &v)] })
                }
            };
            if out.cancelled {
                ce::drop_live(&mut self.ed, &mut bar.live);
                bar.err = None;
                bar.editing = None;
                bar.bufs.remove(&key);
                bar.key = None;
                continue;
            }
            if out.changed {
                match steps(bar, &buf) {
                    Ok(s) => match ce::preview(&mut self.ed, &mut bar.live, &key, s) {
                        Ok(()) => bar.err = None,
                        Err(e) => bar.err = Some((key.clone(), e.in_words())),
                    },
                    Err(e) => bar.err = Some((key.clone(), e)),
                }
            }
            if out.committed {
                bar.editing = None;
                let was = if eave {
                    bar.eaves.as_ref().and_then(|e| e.0.get(i).copied().flatten()).map(|v| crate::units::edit_length(v, u))
                } else {
                    edges.get(i).copied().flatten().map(slope_text)
                };
                let untouched = bar.live.as_ref().is_none_or(|l| l.field != key) && buf.trim() == was.unwrap_or_default();
                let s = (!untouched).then(|| steps(bar, &buf));
                bar.bufs.insert(key.clone(), buf);
                self.click_commit(bar, &key, s);
                continue;
            }
            bar.bufs.insert(key, buf);
        }
    }

    /// The type pick: one row per type the whole selection can take; a dash while they differ.
    fn click_type(&mut self, ui: &mut egui::Ui, bar: &mut Bar) {
        let Some(t) = bar.types.clone() else { return };
        let th = self.sh.theme.clone();
        let names: Vec<&str> = t.options.iter().map(|o| o.1.as_str()).collect();
        let at = t.current.and_then(|c| t.options.iter().position(|o| o.0 == c));
        let mut sel = at.unwrap_or(usize::MAX);
        let dash = "\u{2014}";
        let r = ddc_ui::widgets::field::in_row_named(&tr("click.type", &[]), || widgets::dropdown_shown(ui, &th, "ddc.clickbar.type", &mut sel, &names, Some(140.0), None, None, at.is_none().then_some(dash)));
        let n = bar.items.len().to_string();
        let r = widgets::rich_tooltip(r, &th, &tr("click.type", &[]), &tr("click.tip.type", &[("n", n.as_str())]), "");
        if r.changed() {
            if let Some(&(to, _)) = t.options.get(sel) {
                let steps = ce::type_steps(&self.ed.model, &bar.items, to);
                match ce::run(&mut self.ed, steps) {
                    Ok(_) => self.click_done(),
                    Err(e) => bar.err = Some(("type".into(), e.in_words())),
                }
                bar.key = None;
            }
        }
    }

    /// A level field: the project's levels as a list.
    fn click_level(&mut self, ui: &mut egui::Ui, bar: &mut Bar, f: &Field) {
        let th = self.sh.theme.clone();
        let label = label_of(f.name);
        ui.label(th.rich(Role::Caption, &label).color(th.c("text.secondary")));
        let names: Vec<&str> = bar.levels.iter().map(String::as_str).collect();
        let at = f.value.as_ref().and_then(|v| bar.levels.iter().position(|l| l == v));
        let mut sel = at.unwrap_or(usize::MAX);
        let r = ddc_ui::widgets::field::in_row_named(&label, || widgets::dropdown_shown(ui, &th, ("ddc.clickbar.level", f.name), &mut sel, &names, Some(120.0), None, None, at.is_none().then_some("\u{2014}")));
        let n = bar.items.len().to_string();
        let r = widgets::rich_tooltip(r, &th, &label, &tr("click.tip.level", &[("n", n.as_str())]), "");
        if r.changed() {
            if let Some(name) = bar.levels.get(sel).cloned() {
                let steps = ce::set_steps(&self.ed.model, &bar.items, f.name, &name);
                self.click_commit(bar, f.name, Some(Ok(steps)));
            }
        }
    }

    /// A value made of fixed words: a list with translated labels. Another value (a distance,
    /// a railing's host) reads in words too; its caption stands before it.
    fn click_words(&mut self, ui: &mut egui::Ui, bar: &mut Bar, f: &Field, label: &str) {
        let th = self.sh.theme.clone();
        let list = ce::choices(f.name);
        let value = f.value.as_deref();
        if list.is_empty() {
            let shown = value.map_or_else(|| "\u{2014}".to_string(), ce::host_title);
            ui.label(th.rich(Role::Caption, &shown).color(th.c("text.primary")));
            return;
        }
        let names: Vec<&str> = list.iter().map(|o| o.1.as_str()).collect();
        let at = value.and_then(|v| list.iter().position(|o| o.0 == v));
        let mut sel = at.unwrap_or(usize::MAX);
        let other = at.is_none().then(|| match value.and_then(ddc_model::num_text::parse_stored) {
            Some(v) => crate::units::display_length(v, self.ed.tool.units),
            None => "\u{2014}".to_string(),
        });
        let r = ddc_ui::widgets::field::in_row_named(label, || widgets::dropdown_shown(ui, &th, ("ddc.clickbar.words", f.name), &mut sel, &names, Some(110.0), None, None, other.as_deref()));
        let n = bar.items.len().to_string();
        let r = widgets::rich_tooltip(r, &th, label, &tr(if bar.items.len() > 1 { "click.tip.group" } else { "click.tip.one" }, &[("n", n.as_str())]), "");
        if r.changed() {
            if let Some((v, _)) = list.get(sel) {
                let steps = ce::set_steps(&self.ed.model, &bar.items, f.name, v);
                self.click_commit(bar, f.name, Some(Ok(steps)));
            }
        }
    }

    /// A list of the element API (`ce::picks`): its caption, the options, the written value
    /// through the same steps as a typed one; a mixed or unlisted value shows a dash.
    fn click_pick(&mut self, ui: &mut egui::Ui, bar: &mut Bar, p: &ce::Pick) {
        let th = self.sh.theme.clone();
        let label = tr(&format!("click.pick.{}", p.name), &[]);
        ui.label(th.rich(Role::Caption, &label).color(th.c("text.secondary")));
        let names: Vec<&str> = p.options.iter().map(|o| o.1.as_str()).collect();
        let mut sel = p.current.unwrap_or(usize::MAX);
        let r = ddc_ui::widgets::field::in_row_named(&label, || widgets::dropdown_shown(ui, &th, ("ddc.clickbar.pick", p.name), &mut sel, &names, Some(110.0), None, None, p.current.is_none().then_some("\u{2014}")));
        let n = bar.items.len().to_string();
        let r = widgets::rich_tooltip(r, &th, &label, &tr(&format!("click.tip.{}", p.name), &[("n", n.as_str())]), "");
        if r.changed() {
            if let Some((value, _)) = p.options.get(sel) {
                let steps = ce::set_steps(&self.ed.model, &bar.items, p.name, value);
                self.click_commit(bar, p.name, Some(Ok(steps)));
            }
        }
    }

    /// Risers, treads and run of one stair, then each code check: the value with a pass or a
    /// warning mark; the hover says what the limit is.
    fn click_stair_checks(&mut self, ui: &mut egui::Ui, bar: &Bar) {
        let Some((risers, treads, run, checks)) = &bar.stair else { return };
        let th = self.sh.theme.clone();
        let u = self.ed.tool.units;
        let (r, t, l) = (risers.to_string(), treads.to_string(), crate::units::display_length(*run, u));
        let head = tr("stair.check.counts", &[("risers", r.as_str()), ("treads", t.as_str()), ("run", l.as_str())]);
        ui.label(th.rich(Role::Caption, &head).color(th.c("text.secondary")));
        self.click_check_chips(ui, checks);
    }

    /// One chip per code check: the value with a pass or a warning mark; the hover has the limit.
    fn click_check_chips(&mut self, ui: &mut egui::Ui, checks: &[crate::elem::fields::stair::Check]) {
        let th = self.sh.theme.clone();
        let u = self.ed.tool.units;
        for c in checks {
            let (v, lim) = (crate::units::display_length(c.value, u), crate::units::display_length(c.limit, u));
            let name = tr(c.key, &[]);
            let mark = if c.ok { "\u{2713}" } else { "\u{26a0}" };
            let text = format!("{mark} {name} {v}");
            let col = th.c(if c.ok { "success" } else { "warning" });
            let r = ui.label(th.rich(Role::Caption, &text).color(col));
            let tip = tr(c.tip, &[("limit", lim.as_str())]);
            let state = tr(if c.ok { "stair.check.pass" } else { "stair.check.fail" }, &[]);
            widgets::rich_tooltip(r, &th, &name, &format!("{tip} {state}"), "");
        }
    }

    /// A railing's guard checks; one that follows a host says so and offers that host.
    fn click_railing(&mut self, ui: &mut egui::Ui, bar: &Bar) {
        let th = self.sh.theme.clone();
        if let Some(checks) = &bar.railing {
            self.click_check_chips(ui, checks);
        }
        if !bar.railing_hosts.is_empty() {
            let on_stairs = bar.railing_hosts.iter().all(|h| h.0 == "stair");
            let (text, label) = if on_stairs {
                ("railing.follows", "railing.select_stair")
            } else {
                ("railing.follows_host", "railing.select_host")
            };
            let text = tr(text, &[]);
            ui.label(th.rich(Role::Caption, &text).color(th.c("text.secondary")));
            let label = tr(label, &[]);
            let r = ui.add(egui::Button::new(th.rich(Role::Label, &label)).small().frame(true));
            let n = bar.railing_hosts.len().to_string();
            let r = if on_stairs {
                widgets::rich_tooltip(r, &th, &label, &tr("railing.select_stair_tip", &[("n", n.as_str())]), "")
            } else {
                r
            };
            if r.clicked() {
                ce::select_hosts(&mut self.ed, &bar.railing_hosts);
            }
        }
    }

    /// A chip per kind of a mixed selection: a click keeps only that kind.
    fn click_kinds(&mut self, ui: &mut egui::Ui, bar: &Bar) {
        let th = self.sh.theme.clone();
        if bar.kinds.len() < 2 {
            let (t, n) = bar.kinds.first().copied().unwrap_or(("", 0));
            ui.label(th.rich(Role::BodyStrong, &kind_label(t, n)).color(th.c("text.primary")));
            return;
        }
        let total = bar.items.len().to_string();
        ui.label(th.rich(Role::BodyStrong, &tr("click.mixed", &[("n", total.as_str())])).color(th.c("text.primary")));
        for &(t, n) in &bar.kinds {
            let text = kind_label(t, n);
            let r = ui.add(egui::Button::new(th.rich(Role::Label, &text)).small().frame(true));
            let r = widgets::rich_tooltip(r, &th, &text, &tr("click.tip.keep", &[]), "");
            if r.clicked() {
                ce::keep_kind(&mut self.ed, t);
            }
        }
    }

    /// The bar's content: what is selected and its values, then the actions; ids it fired.
    pub(super) fn click_bar_body(&mut self, ui: &mut egui::Ui, cat_key: &str, out: &mut Option<String>) {
        let mut bar = std::mem::take(&mut self.chrome.rail.click);
        bar.refresh(&self.ed);
        let rtl = ddc_ui::i18n::rtl();
        // a row wider than a narrow canvas wraps instead of sliding off its left edge
        let row = |rtl: bool| {
            if rtl {
                egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true)
            } else {
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)
            }
        };
        // each row gets its own height: a centred row given the free height drops to the middle of it
        let row_h = |ui: &egui::Ui| egui::vec2(ui.available_width(), k::BUTTON);
        crate::ui_kit::column(ui, |ui| {
            ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                ui.set_min_height(k::BUTTON);
                ui.spacing_mut().item_spacing.x = k::INSET;
                ui.add_space(k::INSET);
                self.click_kinds(ui, &bar);
                ui.add_space(k::GAP);
                self.click_type(ui, &mut bar);
                ui.add_space(k::GAP);
                self.click_actions(ui, &bar, cat_key, out);
            });
            self.click_values(ui, &mut bar);
        });
        self.chrome.rail.click = bar;
    }

    /// Everything the bar holds under its actions: values, joins, checks, edges, the read-only
    /// measures, the locks of walls and the list of all commands.
    fn click_values(&mut self, ui: &mut egui::Ui, bar: &mut Bar) {
        let rtl = ddc_ui::i18n::rtl();
        let row = |rtl: bool| {
            if rtl {
                egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true)
            } else {
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)
            }
        };
        let row_h = |ui: &egui::Ui| egui::vec2(ui.available_width(), k::BUTTON);
        {
            let fields = bar.fields.clone();
            if !fields.is_empty() {
                ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    ui.add_space(k::INSET);
                    for f in &fields {
                        if f.kind == "level" {
                            self.click_level(ui, bar, f);
                        } else {
                            self.click_field(ui, bar, f);
                        }
                        ui.add_space(k::INSET);
                    }
                });
            }
            // a wall's top and end joins: lists, on their own row
            let picks = bar.picks.clone();
            if !picks.is_empty() {
                ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    ui.add_space(k::INSET);
                    for p in &picks {
                        self.click_pick(ui, bar, p);
                        ui.add_space(k::INSET);
                    }
                });
            }
            // a stair's counts and code checks, read again after each change
            if bar.stair.is_some() {
                ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    ui.add_space(k::INSET);
                    self.click_stair_checks(ui, bar);
                });
            }
            if bar.railing.is_some() || !bar.railing_hosts.is_empty() {
                ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    ui.add_space(k::INSET);
                    self.click_railing(ui, bar);
                });
            }
            // a roof's edges get their own row: with the level picker one row outgrows a narrow canvas
            if bar.edges.is_some() {
                ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    ui.add_space(k::INSET);
                    self.click_edges(ui, bar, false);
                });
            }
            if bar.eaves.as_ref().is_some_and(|e| e.0.len() <= EDGES_MAX) {
                ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    ui.add_space(k::INSET);
                    self.click_edges(ui, bar, true);
                });
            }
            // why the last value was refused, under the fields, in full
            if let Some((_, e)) = &bar.err {
                let th = &self.sh.theme;
                // one line: a wrapped label in a bar sized by its content grows into a column
                let short: String = if e.chars().count() > 110 { e.chars().take(109).chain(['\u{2026}']).collect() } else { e.clone() };
                let l = egui::Label::new(th.rich(Role::Caption, &short).color(th.c("error"))).wrap_mode(egui::TextWrapMode::Extend);
                ui.add(l).on_hover_text(e.as_str());
            }
            ui.allocate_ui_with_layout(row_h(ui), row(rtl), |ui| {
                ui.spacing_mut().item_spacing.x = k::INSET;
                ui.add_space(k::INSET);
                self.click_extras(ui, bar.fields.iter().any(|f| f.name == ce::LENGTH));
            });
        }
    }

    /// Measures that are only read (length, area, thickness), the locks of selected walls and the
    /// menu with every command of the selection.
    fn click_extras(&mut self, ui: &mut egui::Ui, typed_length: bool) {
        let th = self.sh.theme.clone();
        let u = self.ed.tool.units;
        if let Some(h) = crate::quick::hud::build(&self.ed) {
            let various = self.sh.cat.t("quick.various");
            // a room's name has its own field
            for f in h.fields.iter().filter(|f| {
                f.edit.is_none() && f.key != "quick.hud.name" && !(typed_length && f.key == "quick.hud.length")
            }) {
                let label = self.sh.cat.t(f.key);
                ui.label(th.rich(Role::Caption, &label).color(th.c("text.secondary")));
                let value = crate::quick::hud::text(&f.val, u, false, &various);
                ui.label(th.rich(Role::Caption, &value).color(th.c("text.primary")));
                ui.add_space(k::INSET);
            }
        }
        let walls = crate::constraints_ui::selected_walls(&self.ed);
        let ru = crate::ui_is_ru();
        let mut lock = None;
        for kind in crate::constraints_ui::suggest(&self.ed.model, &walls) {
            let (label, tip) = (crate::constraints_ui::title_lang(ru, kind), crate::constraints_ui::tip_lang(ru, kind));
            let b = widgets::Button::secondary(&label).small().tooltip(&tip, "");
            if b.show_icon(ui, &th, &mut self.sh.icons, crate::constraints_ui::icon(kind)).clicked() {
                lock = Some(kind);
            }
        }
        if let Some(kind) = lock {
            crate::constraints_ui::add(&mut self.ed, kind);
        }
        let all = self.sh.cat.t("quick.hud.all");
        let r = widgets::Button::quiet(&all).small().show(ui, &th);
        if r.clicked() {
            crate::quick::menu::open_at(self, r.rect.left_bottom());
        }
    }

    /// The slim bar: one row of the kind's actions. Type, values, edges and joins are in the
    /// docked properties.
    pub(super) fn click_bar_slim(&mut self, ui: &mut egui::Ui, cat_key: &str, out: &mut Option<String>) {
        let mut bar = std::mem::take(&mut self.chrome.rail.click);
        bar.refresh(&self.ed);
        crate::ui_kit::column(ui, |ui| {
            // a narrow canvas takes the actions in two rows, whole
            ui.horizontal_wrapped(|ui| {
                ui.set_min_height(k::BUTTON);
                ui.spacing_mut().item_spacing.x = k::INSET;
                self.click_actions(ui, &bar, cat_key, out);
                let tip = self.sh.cat.t("sb.more.title");
                let chevron = ddc_ui::widgets::button::IconButton::new(ddc_ui::icons::ctl::CHEVRON_DOWN, &tip).selected(bar.more);
                let ctx = ui.ctx().clone();
                if widgets::with_icons(&ctx, |icons| chevron.show(ui, &self.sh.theme, icons)).clicked() {
                    bar.more = !bar.more;
                }
                // the values are in the docked properties; when the user folded them, a button, no forced opening
                if !self.props_expanded() {
                    let th = self.sh.theme.clone();
                    let text = ddc_ui::rtl::display(&self.sh.cat.t("ctxbar.show_props")).into_owned();
                    if ddc_ui::widgets::Button::secondary(&text).show(ui, &th).clicked() {
                        *out = Some("ui.panel.props_show".into());
                    }
                }
            });
            if bar.more {
                ui.set_max_width(MORE_W.min(ui.ctx().screen_rect().width() - 4.0 * k::EDGE));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = k::INSET;
                    self.click_kinds(ui, &bar);
                    ui.add_space(k::GAP);
                    self.click_type(ui, &mut bar);
                });
                self.click_values(ui, &mut bar);
            }
        });
        self.chrome.rail.click = bar;
    }

    /// Kind actions: the category's first commands, flips of doors and windows, roof edges,
    /// wall attach, select similar, Ask AI, then delete after a rule. A disabled button says why.
    fn click_actions(&mut self, ui: &mut egui::Ui, bar: &Bar, cat_key: &str, out: &mut Option<String>) {
        let mut ids = ctx_cmds(&self.sh.reg, cat_key);
        let one_kind = bar.kinds.len() == 1;
        let kind = bar.kinds.first().map_or("", |k| k.0);
        let extra: &[&str] = match kind {
            "roof" if one_kind => &["arch.roof_edges"],
            "wall" if one_kind => &["ctx.wall.attach", "ctx.wall.profile"],
            _ => &[],
        };
        for id in extra.iter().copied().chain(["mod.select_similar", widgets::ribbon::ASK_AI_CMD]) {
            if !ids.iter().any(|x| x == id) {
                ids.push(id.to_string());
            }
        }
        let flips = one_kind && kind == "opening";
        for id in &ids {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(k::BUTTON), Sense::hover());
            let (icon, label, keys) = self.cmd_text(id);
            let en = self.cmd_enabled(id);
            let why = if en {
                String::new()
            } else {
                self.sh.ribbon.blocked_reason(&self.sh.reg, id).map_or_else(|| tr("click.off", &[]), str::to_string)
            };
            if btn_reason(ui, self, r, egui::Id::new(("ctxbar", id.as_str())), &icon, &label, &keys, en, &why) {
                // the bar's assistant button changes selected elements with words, else asks
                if id != widgets::ribbon::ASK_AI_CMD || !crate::ai::ui::edit_words_open(self, r.left_bottom()) {
                    *out = Some(id.clone());
                }
            }
        }
        if flips {
            for hand in [true, false] {
                let id = if hand { "edit.flip_hand" } else { "edit.flip_facing" };
                let (r, _) = ui.allocate_exact_size(Vec2::splat(k::BUTTON), Sense::hover());
                let (icon, label, keys) = self.cmd_text(id);
                if btn_reason(ui, self, r, egui::Id::new(("ctxbar", id)), &icon, &label, &keys, true, "") {
                    if let Some(s) = ce::flip_step(&bar.items, hand) {
                        match ce::run(&mut self.ed, vec![s]) {
                            Ok(_) => self.click_done(),
                            Err(e) => self.ed.status = Some(crate::said(&e)),
                        }
                    }
                }
            }
        }
        if self.sh.reg.get(DELETE_CMD).is_some() {
            ui.separator();
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(k::BUTTON), Sense::click());
            let label = self.sh.cat.t("cmd.mod.delete");
            let l = label.clone();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &l));
            let ths = &self.sh.theme;
            widgets::paint_state(ui, ths, r, &resp, false);
            let icon = self.sh.reg.get(DELETE_CMD).map(|c| c.icon.clone()).unwrap_or_default();
            let ic = Rect::from_center_size(r.center(), Vec2::splat(k::ICON));
            self.sh.icons.paint(ui, &icon, k::ICON as u32, ic, ths.c("error"));
            let n = bar.items.len().to_string();
            if widgets::rich_tooltip(resp, ths, &label, &tr("click.tip.delete", &[("n", n.as_str())]), "Del").clicked() {
                *out = Some(DELETE_CMD.to_string());
            }
        }
    }

    /// Numbered marks on the edges of the roof whose slopes the bar shows; the edge under the
    /// pointer or the caret in accent.
    pub(super) fn click_edge_marks(&self, ctx: &egui::Context, bar_rect: Rect) {
        let bar = &self.chrome.rail.click;
        let (Some(edges), [("roof", id)]) = (bar.edges.as_ref(), bar.items.as_slice()) else { return };
        let Ok(spec) = self.ed.model.roof(*id) else { return };
        let ddc_model::RoofKind::Footprint { ring, .. } = &spec.kind else { return };
        if ring.len() != edges.len() || edges.len() > EDGES_MAX {
            return;
        }
        let z = crate::ai::modify_plan::levels(&self.ed.model)
            .ok()
            .and_then(|v| v.into_iter().find(|l| l.0 == spec.level).map(|l| l.2))
            .unwrap_or(0.0)
            + spec.offset;
        let th = &self.sh.theme;
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("ddc.clickbar.edges")));
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let at = if self.view3d {
                self.view.screen_of(edge_point(self.ed.scene_origin(), mid, z))
            } else {
                self.plan.screen_of(ddc_geom::v2(mid.0, mid.1))
            };
            // a mark under the bar would sit on its fields
            let Some(at) = at.filter(|p| !bar_rect.expand(10.0).contains(*p)) else { continue };
            let hot = bar.hot_edge == Some(i);
            let fill = if hot { th.c("accent") } else { th.c("bg.canvas_chip") };
            let ink = if hot { th.c("accent.text_on") } else { th.c("text.primary") };
            p.circle(at, 9.0, fill, egui::Stroke::new(1.0, th.c("border.overlay")));
            p.text(pos2(at.x, at.y), egui::Align2::CENTER_CENTER, (i + 1).to_string(), th.font(Role::Caption), ink);
        }
    }
}

/// An edge mark's place in the 3D scene: `height` is a model height, the scene's zero is at the
/// level shown.
fn edge_point(zero: crate::scene_origin::SceneOrigin, mid: (f64, f64), height: f64) -> ddc_render::glam::Vec3 {
    zero.to_scene([mid.0, mid.1, height])
}

#[cfg(test)]
mod edge_mark_tests {
    #[test]
    fn a_roof_edge_mark_stands_at_the_eaves_whatever_level_is_shown() {
        for level in [0.0, 3.0] {
            let zero = crate::scene_origin::SceneOrigin { z: level, ..Default::default() };
            let at = super::edge_point(zero, (2.0, 1.0), 6.5);
            assert_eq!((at.x, at.y, f64::from(at.z) + level), (2.0, 1.0, 6.5), "level {level}");
        }
    }
}
