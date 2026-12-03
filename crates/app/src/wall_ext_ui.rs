// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Exterior / interior flag of a wall in the Properties panel. The flag is the stored property
//! `Pset_WallCommon.IsExternal`; "Automatic" removes it, so the exports compute it from the
//! outer boundary of the walls of the level. One choice is one undo step.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::editor::{Editor, OpFn};
use crate::tr;
use crate::ui_kit;
use ddc_model::{Model, WALL_IS_EXTERNAL_KEY};
use rusqlite::types::Value;

/// Entries of the choice, in list order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Auto,
    Exterior,
    Interior,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Auto, Side::Exterior, Side::Interior];
}

/// What the wall stores: `Auto` when no value is set in the model.
pub fn side_of(m: &Model, wall: i64) -> Side {
    match ddc_io::ifc::wall_flag_set(m, wall) {
        None => Side::Auto,
        Some(true) => Side::Exterior,
        Some(false) => Side::Interior,
    }
}

/// Stores the choice as one undo step.
pub fn set_side(ed: &mut Editor, wall: i64, side: Side) -> Result<(), ddc_model::Error> {
    let v = match side {
        Side::Auto => None,
        Side::Exterior => Some(1),
        Side::Interior => Some(0),
    };
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.set_prop(
            "wall",
            wall,
            WALL_IS_EXTERNAL_KEY,
            v.map(|x| (Value::Integer(x), "")),
        )
    })))
}

/// The computed flags of all walls, cached for the revision they were computed at.
fn computed(ui: &egui::Ui, ed: &Editor) -> Arc<BTreeMap<i64, bool>> {
    let key = egui::Id::new("wall_ext_ui.computed");
    if let Some((rev, m)) = ui.data(|d| d.get_temp::<(u64, Arc<BTreeMap<i64, bool>>)>(key)) {
        if rev == ed.revision {
            return m;
        }
    }
    let m = Arc::new(ddc_io::ifc::wall_flags(&ed.model).unwrap_or_default());
    ui.data_mut(|d| d.insert_temp(key, (ed.revision, m.clone())));
    m
}

/// The "Exterior / interior" row of a wall.
pub fn show(ui: &mut egui::Ui, ed: &mut Editor, wall: i64) {
    let cur = side_of(&ed.model, wall);
    let word = |ext: bool| {
        tr(
            if ext {
                "wall_ext.exterior"
            } else {
                "wall_ext.interior"
            },
            &[],
        )
    };
    let auto = match computed(ui, ed).get(&wall) {
        Some(e) => tr("wall_ext.auto_is", &[("side", &word(*e))]),
        None => tr("wall_ext.auto", &[]),
    };
    let names = [auto, word(true), word(false)];
    let items: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut at = Side::ALL.iter().position(|s| *s == cur).unwrap_or(0);
    let mut changed = false;
    // a grid of its own: outside one the list cannot grow into the label's free room
    ui_kit::props(ui, "wall_ext", |ui| {
        let label = tr("wall_ext.label", &[]);
        changed = ui_kit::kv_dropdown(ui, &label, ("wall_ext", wall), &mut at, &items).changed();
    });
    if changed {
        if let Err(e) = set_side(ed, wall, Side::ALL[at]) {
            ed.status = Some(tr("geom.not_changed", &[("e", e.to_string().as_str())]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{LayerSpec, WallSpec};

    fn editor_with_wall() -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.model.add_level("L1", 0.0).unwrap();
        let t = ed
            .model
            .add_wall_type(
                "w",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = ed
            .model
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (4.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        (ed, w)
    }

    #[test]
    fn the_choice_is_stored_exported_and_undone() {
        let (mut ed, w) = editor_with_wall();
        assert_eq!(side_of(&ed.model, w), Side::Auto);
        set_side(&mut ed, w, Side::Interior).unwrap();
        assert_eq!(side_of(&ed.model, w), Side::Interior);
        assert_eq!(ddc_io::ifc::wall_flags(&ed.model).unwrap()[&w], false);
        set_side(&mut ed, w, Side::Exterior).unwrap();
        assert_eq!(ddc_io::ifc::wall_flags(&ed.model).unwrap()[&w], true);
        set_side(&mut ed, w, Side::Auto).unwrap();
        assert_eq!(side_of(&ed.model, w), Side::Auto);
        ed.undo();
        assert_eq!(side_of(&ed.model, w), Side::Exterior);
    }
}
