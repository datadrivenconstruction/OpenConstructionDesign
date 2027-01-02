// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Panel rows of a door or window: how deep it sits in its wall and how much the wall overlaps
//! its frame.

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn};
use crate::tr;
use crate::ui_kit;
use crate::units::unit_label;
use ddc_model::{DepthFrom, Error, Model, OpeningReveal, RevealRefusal};
use std::sync::Arc;

/// Longest offset or overlap a field takes, m.
const MAX: f64 = 10.0;

#[derive(Clone)]
struct Shown {
    set: Option<OpeningReveal>,
    refusal: Option<RevealRefusal>,
    /// Material of each layer of the wall, from outside.
    layers: Vec<String>,
}

fn read(m: &Model, id: i64) -> Result<Shown, Error> {
    let mut st = m.sql().prepare_cached(
        "SELECT l.material FROM opening o JOIN wall w ON w.id=o.wall JOIN wall_type_layer l ON l.wtype=w.wtype \
         WHERE o.id=?1 ORDER BY l.pos",
    )?;
    let layers = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(Shown { set: m.opening_reveal(id)?, refusal: m.opening_reveal_refusal(id)?, layers })
}

pub(crate) fn why(r: RevealRefusal) -> String {
    let key = match r {
        RevealRefusal::Wall => "opening_reveal.why.wall",
        RevealRefusal::Family => "opening_reveal.why.family",
        RevealRefusal::Joint => "opening_reveal.why.joint",
        RevealRefusal::Edge => "opening_reveal.why.edge",
        RevealRefusal::Size => "opening_reveal.why.size",
    };
    tr(key, &[])
}

/// What the depth can be measured from, in the order across the wall.
fn places(layers: &[String]) -> Vec<(Option<DepthFrom>, String)> {
    let mut v = vec![
        (None, "\u{2014}".to_string()),
        (Some(DepthFrom::Axis), tr("opening_reveal.axis", &[])),
        (Some(DepthFrom::Layer(0)), tr("opening_reveal.outer", &[])),
    ];
    for (k, name) in layers.iter().enumerate().skip(1) {
        let n = (k + 1).to_string();
        v.push((Some(DepthFrom::Layer(k)), tr("opening_reveal.layer", &[("n", &n), ("name", name)])));
    }
    v.push((Some(DepthFrom::Layer(layers.len())), tr("opening_reveal.inner", &[])));
    v
}

/// `r` measured from another place, the frame staying where it is.
fn measured_from(m: &Model, id: i64, r: OpeningReveal, from: Option<DepthFrom>) -> Result<OpeningReveal, Error> {
    let to = OpeningReveal { from, offset: 0.0, ..r };
    let Some(p) = m.opening_frame_place(id)? else { return Ok(to) };
    Ok(to.at(p))
}

pub fn show(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    let u = ed.tool.units;
    let Ok(shown) = ed.model.read_cached("opening_reveal_ui", id, 0, || read(&ed.model, id)) else { return };
    let old = shown.set.unwrap_or_default();
    let mut new = old;
    let mut done = false;
    ui_kit::group_title(ui, &tr("opening_reveal.title", &[]));
    ui_kit::props(ui, "opening_reveal.place", |ui| {
        let list = places(&shown.layers);
        let names: Vec<&str> = list.iter().map(|p| p.1.as_str()).collect();
        // a layer the wall type no longer has reads as the inner face
        let mut at = list.iter().position(|p| p.0 == old.from).unwrap_or(list.len() - 1);
        let salt = egui::Id::new(("opening_reveal.from", id));
        if ui_kit::kv_dropdown(ui, &tr("opening_reveal.from", &[]), salt, &mut at, &names).changed() {
            match measured_from(&ed.model, id, old, list[at].0) {
                Ok(r) => (new, done) = (r, true),
                Err(e) => ed.status = Some(tr("geom_props.refused", &[("e", &e.in_words())])),
            }
        }
        if old.from.is_some() {
            let salt = egui::Id::new(("opening_reveal.offset", id));
            let k = tr("opening_reveal.offset", &[]);
            done |= ui_kit::kv_field(ui, salt, &k, &mut new.offset, ui_kit::NumKind::Len(u), -MAX, MAX, unit_label(u));
        }
    });
    ui_kit::group_title(ui, &tr("opening_reveal.over", &[]));
    ui_kit::props(ui, "opening_reveal.over", |ui| {
        let l = &mut new.laps;
        for (key, v) in [
            ("opening_reveal.left", &mut l.start),
            ("opening_reveal.right", &mut l.end),
            ("geom.just.top", &mut l.top),
            ("geom.just.bottom", &mut l.bottom),
        ] {
            let salt = egui::Id::new(("opening_reveal.lap", id, key));
            done |= ui_kit::kv_field(ui, salt, &tr(key, &[]), v, ui_kit::NumKind::Len(u), 0.0, MAX, unit_label(u));
        }
    });
    if let Some(r) = shown.refusal {
        ui.add(egui::Label::new(egui::RichText::new(why(r)).small().weak()).wrap());
    }
    if done && new != old {
        commit(ed, id, new);
    }
}

/// One undo step; a refusal reaches the status line. An empty row takes the reveal away.
pub fn commit(ed: &mut Editor, id: i64, r: OpeningReveal) {
    let r = Some(r).filter(|r| r.from.is_some() || !r.laps.is_zero());
    let f = OpFn(Arc::new(move |m: &mut Model| m.set_opening_reveal(id, r.as_ref())));
    if let Err(e) = ed.run_op(f) {
        ed.status = Some(tr("geom_props.refused", &[("e", &e.in_words())]));
    }
}

#[cfg(test)]
#[path = "opening_reveal_ui_tests.rs"]
mod tests;
