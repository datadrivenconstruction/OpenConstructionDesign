// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The bSDD section of the Classifications window: search classes by text, pick a dictionary,
//! assign a class to the selected elements. It calls `ddc_model::bsdd::run`, the function the
//! `bsdd_search` and `bsdd_assign` AI tools call.

use crate::editor::Editor;
use crate::ui_kit as kit;
use ddc_model::bsdd::{self, Hit, Op, OnlineState, Out};
use ddc_ui::theme::space;
use ddc_ui::widgets::{self, TextField};
use ddc_ui::Catalog;

#[derive(Default)]
pub struct State {
    pub text: String,
    /// Dictionary name; empty searches all.
    pub dictionary: String,
    pub hits: Vec<Hit>,
    pub searched: bool,
    pub note: Option<String>,
    /// The online setting changed in this frame: the caller stores it.
    pub online_changed: bool,
}

/// The selected elements, each once.
fn targets(ed: &Editor) -> Vec<(String, i64)> {
    let mut v: Vec<(String, i64)> = vec![];
    for s in &ed.selection {
        if let Some((k, id)) = crate::phase_ui::sel_ref(*s) {
            let t = (k.to_string(), id);
            if !v.contains(&t) {
                v.push(t);
            }
        }
    }
    v
}

fn search(st: &mut State, ed: &mut Editor, cat: &Catalog) {
    let op = Op::Search {
        text: st.text.clone(),
        dictionary: Some(st.dictionary.clone()).filter(|d| !d.is_empty()),
        limit: bsdd::LIMIT_DEFAULT,
    };
    st.searched = true;
    st.note = None;
    match bsdd::run(&mut ed.model, op) {
        Ok(Out::Found { hits, online }) => {
            st.hits = hits;
            if let OnlineState::Failed(e) = online {
                st.note = Some(cat.tf("cls.bsdd.online_failed", &[("e", &e)]));
            }
        }
        Ok(_) => st.hits.clear(),
        Err(e) => {
            st.hits.clear();
            st.note = Some(e.to_string());
        }
    }
}

fn assign(st: &mut State, ed: &mut Editor, cat: &Catalog, uri: &str, name: &str) {
    let ts = targets(ed);
    let n = ts.len().to_string();
    let op = Op::Assign { targets: ts, uri: uri.into(), props: Default::default() };
    st.note = Some(match bsdd::run(&mut ed.model, op) {
        Ok(_) => cat.tf("cls.bsdd.done", &[("name", name), ("n", &n)]),
        Err(e) => e.to_string(),
    });
}

fn clear(st: &mut State, ed: &mut Editor, cat: &Catalog) {
    let ts = targets(ed);
    let n = ts.len().to_string();
    let op = Op::Clear { targets: ts, dictionary: None };
    st.note = Some(match bsdd::run(&mut ed.model, op) {
        Ok(_) => cat.tf("cls.bsdd.cleared", &[("n", &n)]),
        Err(e) => e.to_string(),
    });
}

pub fn section(ui: &mut egui::Ui, st: &mut State, ed: &mut Editor, cat: &Catalog) {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.add_space(space::SM);
    kit::section_title(ui, cat.t("cls.bsdd.title"));
    ui.add(egui::Label::new(cat.t("cls.bsdd.lead")).wrap());
    let mut go = false;
    kit::labeled_row_id(ui, &cat.t("cls.bsdd.query"), |ui, lid| {
        let r = TextField::new(&mut st.text).labelled_by(lid, &cat.t("cls.bsdd.query")).id_salt("cls.bsdd.q").show(ui, &th);
        go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    ui.horizontal_wrapped(|ui| {
        if widgets::Button::quiet(&cat.t("cls.bsdd.all")).small().show(ui, &th).clicked() {
            st.dictionary.clear();
        }
        for d in bsdd::dictionaries() {
            if widgets::Button::quiet(&d.name).small().show(ui, &th).clicked() {
                st.dictionary = d.name.clone();
            }
        }
    });
    let shown = if st.dictionary.is_empty() { cat.t("cls.bsdd.all") } else { st.dictionary.clone() };
    ui.horizontal(|ui| {
        ui.label(cat.tf("cls.bsdd.in", &[("d", &shown)]));
        go |= widgets::Button::secondary(&cat.t("cls.bsdd.search")).show(ui, &th).clicked();
    });
    let mut on = bsdd::online_enabled();
    if widgets::checkbox(ui, &th, &mut on, &cat.t("cls.bsdd.online")).changed() {
        bsdd::set_online(on);
        st.online_changed = true;
    }
    if go {
        search(st, ed, cat);
    }
    let has_sel = !targets(ed).is_empty();
    if st.searched && st.hits.is_empty() {
        ui.label(cat.t("cls.bsdd.none"));
    }
    let mut pick: Option<(String, String)> = None;
    if !st.hits.is_empty() {
        let hint = if has_sel { cat.t("cls.bsdd.pick") } else { cat.t("cls.bsdd.pick_none") };
        ui.add(egui::Label::new(hint).wrap());
        kit::scroll_list(ui, "cls.bsdd.hits", 6, th.d().control, |ui| {
            for h in &st.hits {
                let c = &h.class;
                let label = format!("{} ({}) - {}", c.name, c.code, c.dictionary);
                let r = ui.add_enabled_ui(has_sel, |ui| widgets::Button::quiet(&label).small().show(ui, &th)).inner;
                if r.clicked() {
                    pick = Some((c.uri.clone(), c.name.clone()));
                }
            }
        });
    }
    if let Some((uri, name)) = pick {
        assign(st, ed, cat, &uri, &name);
    }
    if ui.add_enabled_ui(has_sel, |ui| kit::secondary_button(ui, cat.t("cls.bsdd.clear"))).inner.clicked() {
        clear(st, ed, cat);
    }
    if let Some(n) = &st.note {
        ui.add(egui::Label::new(n.as_str()).wrap());
    }
}
