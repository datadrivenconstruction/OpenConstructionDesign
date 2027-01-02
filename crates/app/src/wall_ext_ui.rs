// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Exterior / interior flag and the top constraint of a wall in the Properties panel. The flag is the stored property
//! `Pset_WallCommon.IsExternal`; "Automatic" removes it, so the exports compute it from the
//! outer boundary of the walls of the level. One choice is one undo step.

use crate::fault::Said as _;
use std::collections::BTreeMap;
use std::sync::Arc;

use ddc_geom::rooms::Region;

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
    side(ddc_io::ifc::wall_flag_set(m, wall))
}

fn side(set: Option<bool>) -> Side {
    match set {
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

#[cfg(test)]
thread_local! {
    /// Levels whose regions were built.
    static LEVELS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

type LevelRegions = BTreeMap<i64, Arc<Vec<Region>>>;

/// The closed wall regions of a level, kept for the model state they were built from.
fn regions(ctx: &egui::Context, ed: &Editor, level: i64) -> Result<Arc<Vec<Region>>, ddc_model::Error> {
    let key = egui::Id::new("wall_ext_ui.regions");
    let state = (ed.model.serial(), ed.revision);
    let held = ctx.data(|d| d.get_temp::<((u64, u64), Arc<LevelRegions>)>(key));
    let mut all = match held {
        Some((s, m)) if s == state => m,
        _ => Arc::default(),
    };
    if let Some(r) = all.get(&level) {
        return Ok(r.clone());
    }
    #[cfg(test)]
    LEVELS_READ.with(|n| n.set(n.get() + 1));
    let r = Arc::new(ed.model.wall_regions(level)?);
    Arc::make_mut(&mut all).insert(level, r.clone());
    ctx.data_mut(|d| d.insert_temp(key, (state, all)));
    Ok(r)
}

/// The flag of one wall: only its own level is looked at.
fn flag(ctx: &egui::Context, ed: &Editor, wall: i64) -> Result<Option<bool>, ddc_model::Error> {
    let sql = "SELECT level FROM wall WHERE id=?1";
    let level: i64 = ed.model.sql().query_row(sql, [wall], |r| r.get(0))?;
    let regions = regions(ctx, ed, level)?;
    ddc_io::ifc::try_wall_flag_in(&ed.model, level, wall, &regions).map_err(ddc_model::Error::Invalid)
}

/// The "Exterior / interior" row of a wall.
pub fn show(ui: &mut egui::Ui, ed: &mut Editor, wall: i64) {
    let kept = || -> Result<_, ddc_model::Error> { Ok(side(ddc_io::ifc::try_wall_flag_set(&ed.model, wall)?)) };
    let cur = ed.model.read_cached("wall_side", wall, 0, kept).unwrap_or(Side::Auto);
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
    let found = ed.model.read_cached("wall_flag", wall, 0, || flag(ui.ctx(), ed, wall));
    let auto = match found.ok().flatten() {
        Some(e) => tr("wall_ext.auto_is", &[("side", &word(e))]),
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
            ed.status = Some(tr("geom.not_changed", &[("e", e.in_words().as_str())]));
        }
    }
}

/// The top constraint of a wall: what the top holds to (its own height, a level above, a roof)
/// and, at a level, the offset above it. The same values and steps as the bar and the
/// assistant (`top`, `top_offset`), one undo step each.
pub fn show_top(ui: &mut egui::Ui, ed: &mut Editor, wall: i64) {
    // the words of the list are in the interface language
    let lang = ddc_ui::i18n::current() as i64;
    let items = [("wall", wall)];
    let read = || -> Result<_, ddc_model::Error> {
        let pick = crate::click_edit::picks(&ed.model, &items).into_iter().find(|p| p.name == "top");
        let own = |name: &str| crate::elem::api::own_value(&ed.model, "wall", wall, name).and_then(|r| r.value);
        let offset = own("top_offset").and_then(|v| ddc_model::num_text::parse_stored(&v));
        // no list or no value may be a failed read: an error is not kept
        let missing = || ddc_model::Error::Invalid("the wall has no top".into());
        Ok((pick.ok_or_else(missing)?, own("top").ok_or_else(missing)?, offset))
    };
    let Ok((pick, now, offset)) = ed.model.read_cached("wall_top", wall, lang, read) else { return };
    let names: Vec<&str> = pick.options.iter().map(|o| o.1.as_str()).collect();
    let mut at = pick.current.unwrap_or(usize::MAX);
    let u = ed.tool.units;
    let (mut to, mut new_off) = (None, None);
    ui_kit::props(ui, "wall_top", |ui| {
        let label = tr("click.pick.top", &[]);
        // a top held by a slab or the wall's own profile is shown as it is, not as an option
        let closed = pick.current.is_none().then_some(now.as_str());
        let r = ui_kit::kv_dropdown_shown(ui, &label, ("wall_top", wall), &mut at, &names, closed);
        let r = r.on_hover_text(tr("click.tip.top", &[("n", "1")]));
        if r.changed() {
            to = pick.options.get(at).map(|o| o.0.clone());
        }
        if offset.is_some() {
            // the top may stand on the level itself or under it
            let (id, max) = (egui::Id::new(("wall_top.offset", wall)), crate::units::MAX_LEN);
            let (k, tip) = (tr("wall_top.offset", &[]), tr("wall_top.offset_tip", &[]));
            new_off = ui_kit::kv_opt(ui, id, &k, offset, ui_kit::NumKind::Len(u), -max, max, crate::units::unit_label(u), &tip, "");
        }
    });
    let step = match (to, new_off) {
        (Some(v), _) => Some(("top", v)),
        (None, Some(m)) => Some(("top_offset", m.to_string())),
        _ => None,
    };
    if let Some((name, value)) = step {
        let steps = crate::click_edit::set_steps(&ed.model, &items, name, &value);
        if let Err(e) = crate::click_edit::run(ed, steps) {
            ed.status = Some(tr("geom.not_changed", &[("e", e.in_words().as_str())]));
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

    /// Each wall gets the flag of the whole list, a click reads the wall's own level only, and an
    /// edit or an undo is seen at once.
    #[test]
    fn a_click_reads_only_the_level_of_the_wall() {
        let (mut ed, low, _) = crate::room_watch::tests::square_room();
        let (from, wtype) = (ed.level, ed.types[1].id);
        let up = ed.model.add_level("up", 9.0).unwrap();
        let wall = |level: i64, a: (f64, f64), b: (f64, f64)| WallSpec {
            a,
            b,
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wtype,
            offset0: None,
        };
        let top = ed.model.add_wall(&wall(up, (0.0, 0.0), (4.0, 0.0))).unwrap();
        ed.reload().unwrap();
        let ctx = egui::Context::default();
        let reads = || LEVELS_READ.with(|n| n.replace(0));
        let same = |ed: &Editor, ids: &[i64]| {
            let all = ddc_io::ifc::wall_flags(&ed.model).unwrap();
            for id in ids {
                assert_eq!(flag(&ctx, ed, *id).unwrap(), all.get(id).copied(), "wall {id}");
            }
        };
        reads();
        same(&ed, &low);
        same(&ed, &low);
        assert_eq!(reads(), 1, "one level, once");
        same(&ed, &[top, low[0], top]);
        assert_eq!(reads(), 1, "the other level, and the first one is still held");

        set_side(&mut ed, low[0], Side::Interior).unwrap();
        same(&ed, &low);
        ed.undo();
        same(&ed, &low);
        let serial = ed.model.serial();
        ed.model.add_wall(&wall(from, (-5.0, -5.0), (20.0, -5.0))).unwrap();
        ed.reload().unwrap();
        same(&ed, &low);
        ed.replace_model(Model::open(":memory:").unwrap()).unwrap();
        assert_ne!(ed.model.serial(), serial);
        assert_eq!(flag(&ctx, &ed, low[0]).ok().flatten(), None, "another model");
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
