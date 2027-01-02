// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tile grid of the selected ceiling: its fields in Properties and its joints on the plan.

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn};
use crate::{tr, ui_kit};
use ddc_model::{CeilingGrid, GridStart, Model};
use std::sync::Arc;

/// The grid a ceiling gets when it is switched on here.
pub const NEW: CeilingGrid = CeilingGrid { module: (0.6, 0.6), origin: (0.0, 0.0), angle: 0.0 };

/// Writes the grid (None removes it) as one undo step; `start` places it anew.
pub fn set(ed: &mut Editor, id: i64, grid: Option<CeilingGrid>, start: Option<GridStart>) {
    let op = OpFn(Arc::new(move |m: &mut Model| {
        let grid = match (grid, start) {
            (Some(g), Some(s)) => Some(m.ceiling_grid_start(id, g, s)?),
            (g, _) => g,
        };
        m.set_ceiling_grid(id, grid.as_ref())
    }));
    ed.status = Some(match ed.run_op(op) {
        Ok(()) => tr("geom.changed", &[]),
        Err(e) => tr("geom.not_changed", &[("e", e.in_words().as_str())]),
    });
}

/// Properties block of ceiling `id`.
pub fn show(ui: &mut egui::Ui, ed: &mut Editor, id: i64) {
    let Ok(now) = ed.model.ceiling_grid(id) else { return };
    let u = ed.tool.units;
    let mut write: Option<(Option<CeilingGrid>, Option<GridStart>)> = None;
    ui_kit::group_title(ui, &tr("ceiling_grid.title", &[]));
    ui_kit::props(ui, "ceiling_grid", |ui| {
        if let Some(on) = ui_kit::kv_check(ui, &tr("ceiling_grid.on", &[]), Some(now.is_some())) {
            write = Some((on.then_some(NEW), on.then_some(GridStart::Centre)));
        }
        let Some(mut g) = now else { return };
        let unit = crate::units::unit_label(u);
        let len = ui_kit::NumKind::Len(u);
        let side = ddc_model::CEILING_MODULE;
        let salt = |k: &str| egui::Id::new(("ceiling_grid", id, k));
        let mut changed = false;
        for (key, v, lo, hi) in [
            ("props.length", &mut g.module.0, side.0, side.1),
            ("props.width", &mut g.module.1, side.0, side.1),
            ("ceiling_grid.x", &mut g.origin.0, -1e6, 1e6),
            ("ceiling_grid.y", &mut g.origin.1, -1e6, 1e6),
        ] {
            changed |= ui_kit::kv_field(ui, salt(key), &tr(key, &[]), v, len, lo, hi, unit);
        }
        let angle = tr("opt.rotation", &[]);
        changed |= ui_kit::kv_field(ui, salt("angle"), &angle, &mut g.angle, ui_kit::NumKind::DEG, -360.0, 360.0, "\u{b0}");
        if changed {
            write = Some((Some(g), None));
        }
        if let Ok(Some(t)) = ed.model.ceiling_tiles(id) {
            ui_kit::kv(ui, &tr("ceiling_grid.full", &[]), t.full.to_string());
            ui_kit::kv(ui, &tr("ceiling_grid.cut", &[]), t.cut.to_string());
            ui_kit::kv(ui, &tr("ceiling_grid.joints", &[]), crate::units::format_length(t.line_length(), u));
        }
    });
    if let Some(g) = now {
        if ui_kit::secondary_button(ui, tr("ceiling_grid.centre", &[])).clicked() {
            write = Some((Some(g), Some(GridStart::Centre)));
        }
    }
    if let Some((g, start)) = write {
        set(ed, id, g, start);
    }
}

/// Joints of the selected ceilings on the plan: a ceiling itself is drawn there only while picked.
pub fn paint_plan(p: &egui::Painter, ed: &Editor, to_s: &dyn Fn(ddc_geom::V2) -> egui::Pos2, st: egui::Stroke) {
    use crate::editor::{bodies::BodyKind, Sel};
    for s in &ed.selection {
        let Sel::Body(BodyKind::Ceiling, id) = s else { continue };
        let Ok(Some(t)) = ed.model.ceiling_tiles(*id) else { continue };
        for (a, b) in t.lines {
            p.line_segment([to_s(ddc_geom::v2(a.0, a.1)), to_s(ddc_geom::v2(b.0, b.1))], st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::area_plan::tests::boxed;
    use crate::tools::{arm, Kind};
    use crate::wall_tool::Event;
    use ddc_geom::v2;

    fn click(ed: &mut Editor, x: f64, y: f64) {
        ed.handle(Event::Move(v2(x, y)));
        ed.handle(Event::Click(v2(x, y)));
    }

    fn ceilings(ed: &Editor) -> Vec<i64> {
        let mut st = ed.model.sql().prepare("SELECT id FROM ceiling ORDER BY id").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        v
    }

    #[test]
    fn a_click_in_a_room_makes_the_ceiling_with_its_grid_in_one_undo_step() {
        let (mut ed, _) = boxed();
        arm(&mut ed, Kind::Ceiling, ddc_ui::Lang::En);
        ed.model_tool_mut().unwrap().opts.grid = true;
        let undo0 = ed.undo_depth();
        click(&mut ed, 3.0, 2.0);
        let ids = ceilings(&ed);
        let [id] = ids[..] else { panic!("{ids:?}") };
        assert_eq!(ed.undo_depth(), undo0 + 1);
        // between the walls 5.6 x 3.6 m: 8 x 6 whole tiles, 0.4 m left at both ends of each row
        let t = ed.model.ceiling_tiles(id).unwrap().unwrap();
        assert_eq!((t.full, t.cut), (48, 12));
        let table = crate::schedule::build(&ed, crate::schedule::Cat::Ceilings);
        let at = |k: &str| table.cols.iter().position(|c| c.key == k).unwrap();
        for (k, n) in [("tiles", 48.0), ("tiles_cut", 12.0)] {
            assert!(matches!(table.rows[0].vals[at(k)], crate::schedule::Val::N(v) if v == n), "{k}");
        }
        ed.undo();
        assert!(ceilings(&ed).is_empty(), "ceiling and grid go together");
    }

    #[test]
    fn a_column_in_the_room_is_cut_out_of_the_grid() {
        let (mut ed, _) = boxed();
        arm(&mut ed, Kind::Column, ddc_ui::Lang::En);
        click(&mut ed, 3.0, 2.0);
        assert_eq!(ed.bodies.len(), 1, "the column stands");
        let b = &ed.bodies[0];
        let (w, h) = b.hull.iter().fold((0.0f64, 0.0f64), |m, p| (m.0.max((p.x - 3.0).abs()), m.1.max((p.y - 2.0).abs())));
        let foot = ddc_geom::poly::area(&b.hull).abs();
        assert!(foot > 0.01 && w < 0.6 && h < 0.6, "{:?}", b.hull);
        arm(&mut ed, Kind::Ceiling, ddc_ui::Lang::En);
        ed.model_tool_mut().unwrap().opts.grid = true;
        click(&mut ed, 1.0, 1.0);
        let id = ceilings(&ed)[0];
        let t = ed.model.ceiling_tiles(id).unwrap().unwrap();
        // the tiles cover the room less the column's footprint
        let covered = t.full as f64 * 0.36 + t.cut_area;
        assert!((covered - (5.6 * 3.6 - foot)).abs() < 1e-3, "{covered} with a footprint of {foot}");
        assert!(t.full < 48);
    }

    #[test]
    fn a_ceiling_without_a_grid_goes_round_the_column() {
        let (mut ed, _) = boxed();
        arm(&mut ed, Kind::Column, ddc_ui::Lang::En);
        click(&mut ed, 3.0, 2.0);
        arm(&mut ed, Kind::Ceiling, ddc_ui::Lang::En);
        click(&mut ed, 1.0, 1.0);
        let id = ceilings(&ed)[0];
        assert_eq!(ed.model.ceiling_rings(id).unwrap().len(), 2, "the column is a hole");
        assert_eq!(ed.model.ceiling_grid(id).unwrap(), None);
    }

    #[test]
    fn a_grid_switched_on_later_goes_round_the_column_too() {
        let (mut ed, _) = boxed();
        arm(&mut ed, Kind::Ceiling, ddc_ui::Lang::En);
        click(&mut ed, 1.0, 1.0);
        arm(&mut ed, Kind::Column, ddc_ui::Lang::En);
        click(&mut ed, 3.0, 2.0);
        let id = ceilings(&ed)[0];
        assert_eq!(ed.model.ceiling_rings(id).unwrap().len(), 1);
        let undo0 = ed.undo_depth();
        set(&mut ed, id, Some(NEW), Some(GridStart::Centre));
        assert_eq!(ed.model.ceiling_rings(id).unwrap().len(), 2, "the column is a hole");
        assert_eq!(ed.undo_depth(), undo0 + 1);
        ed.undo();
        assert_eq!(ed.model.ceiling_rings(id).unwrap().len(), 1);
        assert_eq!(ed.model.ceiling_grid(id).unwrap(), None);
    }

    #[test]
    fn a_grid_is_set_changed_and_removed_one_step_each() {
        let (mut ed, _) = boxed();
        arm(&mut ed, Kind::Ceiling, ddc_ui::Lang::En);
        click(&mut ed, 3.0, 2.0);
        let id = ceilings(&ed)[0];
        assert_eq!(ed.model.ceiling_grid(id).unwrap(), None, "no grid unless asked for");
        set(&mut ed, id, Some(NEW), Some(GridStart::Centre));
        let g = ed.model.ceiling_grid(id).unwrap().unwrap();
        set(&mut ed, id, Some(CeilingGrid { module: (1.2, 0.6), ..g }), None);
        assert_eq!(ed.model.ceiling_grid(id).unwrap().unwrap().origin, g.origin);
        set(&mut ed, id, None, None);
        assert_eq!(ed.model.ceiling_grid(id).unwrap(), None);
        ed.undo();
        ed.undo();
        assert_eq!(ed.model.ceiling_grid(id).unwrap(), Some(g));
    }
}
