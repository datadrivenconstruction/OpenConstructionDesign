// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What two types of one category differ in: the table of "Replace type".
use super::browser::Act;
use super::type_dialog::Fam;
use crate::ui_kit::{self as kit, KitScroll as _};
use crate::units::edit_length;
use ddc_geom::component::{Family, Kind, Value};
use ddc_model::{type_facts::Layered, Model};
use ddc_ui::theme::space;
use ddc_ui::Theme;
use egui;

/// One property of the two types.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub name: String,
    pub from: String,
    pub to: String,
}

impl Fact {
    pub fn differs(&self) -> bool {
        self.from != self.to
    }
}

/// (what tells the row apart, its name, its value).
type Row = (String, String, String);

/// Rows of the table at most this many points high; more scroll.
const TABLE_H: f32 = 220.0;

fn material(ru: bool, id: &str) -> String {
    let key = format!("mat.{id}");
    let s = crate::tr_lang(ru, &key, &[]);
    if s == key { id.to_owned() } else { s }
}

fn layered(m: &Model, l: Layered, id: i64, ru: bool) -> Vec<Row> {
    let tr = |k: &'static str| crate::tr_str(ru, k).to_string();
    let u = crate::units::active_units();
    let q = match l {
        Layered::Wall => "SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos",
        Layered::Slab => "SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos",
    };
    let read = || -> rusqlite::Result<Vec<(String, f64)>> {
        let mut st = m.sql().prepare(q)?;
        let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    };
    let layers = read().unwrap_or_default();
    let sum: f64 = layers.iter().map(|x| x.1).sum();
    let mut out = vec![
        ("thickness".into(), tr("type_dialog.typedial.h_thickness"), edit_length(sum, u)),
        ("layers".into(), tr("props.layers"), layers.len().to_string()),
    ];
    for (i, (mat, t)) in layers.iter().enumerate() {
        let n = (i + 1).to_string();
        out.push((format!("layer {n}"), n, format!("{} {}", edit_length(*t, u), material(ru, mat))));
    }
    let facts = m.type_facts(l, id).unwrap_or_default();
    for (key, name, v) in [("fire", "sketch_edit.seed_fire", facts.fire), ("sound", "wall_type.wt.sound", facts.sound)] {
        out.push((key.into(), tr(name), v));
    }
    out
}

fn member(m: &Model, id: i64, ru: bool) -> Vec<Row> {
    let tr = |k: &'static str| crate::tr_str(ru, k).to_string();
    let u = crate::units::active_units();
    let Some((_, _, shape, mat)) = m.member_types().unwrap_or_default().into_iter().find(|t| t.0 == id) else {
        return vec![];
    };
    let (b, h) = shape.size();
    vec![
        ("section".into(), tr("type_dialog.typedial.section"), format!("{}\u{d7}{}", edit_length(b, u), edit_length(h, u))),
        ("material".into(), tr("type_dialog.typedial.material"), material(ru, &mat)),
    ]
}

fn param(f: &Family, name: &str, tv: &[(String, Value)]) -> Option<String> {
    let p = f.param(name)?;
    let r = f.resolve(tv, &[]).ok()?;
    Some(match (p.kind, r.num(name)) {
        (Kind::Length, Some(v)) => edit_length(v, crate::units::active_units()),
        (k, _) => match r.quantity(name) {
            Some(q) => super::param_editor::value_text(k, &Value::Num(q.v)),
            None => r.texts.get(name).cloned().unwrap_or_default(),
        },
    })
}

fn component(m: &Model, ctype: i64, ru: bool) -> Vec<Row> {
    let read = || -> Option<Vec<Row>> {
        let fid: i64 = m.sql().query_row("SELECT family FROM comp_type WHERE id=?1", [ctype], |r| r.get(0)).ok()?;
        let f = m.family(fid).ok()?;
        let tv = m.comp_type_values(ctype).ok()?;
        let mut out = vec![("family".to_string(), crate::tr_str(ru, "type_dialog.typedial.family").to_string(), f.name.clone())];
        for p in f.params.iter().filter(|p| !p.instance) {
            if let Some(v) = param(&f, &p.name, &tv) {
                out.push((format!("p {}", p.name), f.label(&p.name).to_string(), v));
            }
        }
        Some(out)
    };
    read().unwrap_or_default()
}

fn rows(m: &Model, act: Act, id: i64, ru: bool) -> Vec<Row> {
    match act {
        Act::Type(Fam::Wall, _) => layered(m, Layered::Wall, id, ru),
        Act::Type(Fam::Slab, _) => layered(m, Layered::Slab, id, ru),
        Act::Type(Fam::Member, _) => member(m, id, ru),
        Act::Comp(..) => component(m, id, ru),
        _ => vec![],
    }
}

/// Properties of the type of `act` beside those of `to`, in the order of the first.
pub fn compare(m: &Model, act: Act, to: i64, ru: bool) -> Vec<Fact> {
    let (Act::Type(_, from) | Act::Comp(_, from)) = act else {
        return vec![];
    };
    let mut right = rows(m, act, to, ru);
    let mut out: Vec<(String, Fact)> = vec![];
    for (key, name, from) in rows(m, act, from, ru) {
        let to = right.iter().position(|r| r.0 == key).map(|i| right.remove(i).2).unwrap_or_default();
        out.push((key, Fact { name, from, to }));
    }
    for (key, name, to) in right {
        // the layers of the longer type stay together
        let near = key.starts_with("layer ").then(|| out.iter().rposition(|r| r.0.starts_with("layer"))).flatten();
        let at = near.map_or(out.len(), |i| i + 1);
        out.insert(at, (key, Fact { name, from: String::new(), to }));
    }
    out.into_iter().map(|r| r.1).filter(|f| !(f.from.is_empty() && f.to.is_empty())).collect()
}

/// The table: name, value of the type in place, value of the new one; both of a differing row are marked.
pub fn table(ui: &mut egui::Ui, th: &Theme, ru: bool, facts: &[Fact], only: &mut bool) {
    ddc_ui::widgets::checkbox(ui, th, only, crate::tr_str(ru, "type_dialog.rt.only_diff"));
    let shown: Vec<&Fact> = facts.iter().filter(|f| !*only || f.differs()).collect();
    if shown.is_empty() {
        kit::empty_note(ui, crate::tr_str(ru, "type_dialog.rt.same"), None);
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("type_dialog.rt.facts")
        .auto_shrink([false, true])
        .max_height(TABLE_H)
        .kit_show(ui, |ui| {
            for f in shown {
                kit::labeled_row(ui, &f.name, |ui| {
                    let w = ((ui.available_width() - 2.0 * space::SM) / 2.0).max(0.0);
                    for text in [&f.from, &f.to] {
                        let shown = if text.is_empty() { "\u{2013}" } else { text.as_str() };
                        kit::fixed_cell(ui, w, |ui| {
                            if f.differs() {
                                ui.painter().rect_filled(ui.max_rect(), 3.0, ui.visuals().selection.bg_fill.gamma_multiply(0.35));
                            }
                            kit::name_with_tip(ui, shown, shown, f.differs());
                        });
                    }
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walls_are_compared_layer_by_layer() {
        let mut m = Model::open(":memory:").unwrap();
        let lay = |material: &str, thickness| ddc_model::LayerSpec { material: material.into(), thickness };
        let a = m.add_wall_type("A", &[lay("Brick", 0.2), lay("Gypsum", 0.02)]).unwrap();
        let b = m.add_wall_type("B", &[lay("Brick", 0.2), lay("Wool", 0.1), lay("Gypsum", 0.02)]).unwrap();
        let act = Act::Type(Fam::Wall, a);
        let f = compare(&m, act, b, false);
        let layers: Vec<bool> = f.iter().filter(|f| f.name.parse::<usize>().is_ok()).map(Fact::differs).collect();
        assert_eq!(layers, [false, true, true], "{f:?}");
        assert!(f[0].differs() && f[1].differs(), "thickness and number of layers: {f:?}");
        assert!(compare(&m, act, a, false).iter().all(|f| !f.differs()));
    }

    #[test]
    fn component_types_are_compared_by_their_type_parameters() {
        let mut m = Model::open(":memory:").unwrap();
        let def = "family Board\ncategory furniture\nparam Width length type 800mm\nparam Tag text instance \"A\"\n\
            ref Left x = 0\nref Right x = 800mm\nextrude Plate rect(Left, 0, Right, 20mm) z(0, 20mm)\n\
            type \"T1\" Width=800mm\ntype \"T2\" Width=900mm\n";
        let fid = m.load_family(def).unwrap();
        let t = m.comp_types(fid).unwrap();
        let f = compare(&m, Act::Comp(fid, t[0].0), t[1].0, false);
        let changed: Vec<&str> = f.iter().filter(|f| f.differs()).map(|f| f.name.as_str()).collect();
        assert_eq!(changed, ["Width"], "{f:?}");
        assert!(!f.iter().any(|f| f.name == "Tag"), "an instance parameter keeps its value");
    }
}
