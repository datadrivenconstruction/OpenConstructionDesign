// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A button on each gap the plan marks for an open room: it closes the gap with a room
//! separation line.

use std::sync::Arc;

use ddc_geom::V2;
use ddc_model::SepSpec;
use egui::Pos2;

use crate::editor::{Editor, OpFn};

/// The gaps of the frame being drawn, in model metres.
pub(crate) const GAPS: &str = "ddc.plan.room_gaps_model";

/// A separation line over the gap `a`-`b` of the current level; one undo step.
pub fn close(ed: &mut Editor, a: V2, b: V2) {
    let spec = SepSpec { level: ed.level, a: (a.x, a.y), b: (b.x, b.y) };
    let op = OpFn(Arc::new(move |m: &mut ddc_model::Model| m.add_room_sep(&spec).map(drop)));
    if let Err(e) = ed.run_op(op) {
        ed.status = Some(crate::said(&e));
    }
}

/// `pane`: id and rectangle of the plan canvas.
pub fn show(ui: &egui::Ui, ed: &mut Editor, pane: (egui::Id, egui::Rect), to_s: &impl Fn(V2) -> Pos2) {
    let (pane, rect) = pane;
    let gaps = ui.ctx().data_mut(|d| d.remove_temp::<Vec<(V2, V2)>>(egui::Id::new(GAPS))).unwrap_or_default();
    // not under a running tool: the click belongs to it
    // nor in a picture of the plan
    if ed.tool_armed() || crate::ai::render_off::capturing() {
        return;
    }
    let mut chosen = None;
    for (i, (a, b)) in gaps.into_iter().enumerate() {
        let mid = to_s((a + b) * 0.5);
        if !rect.contains(mid) {
            continue;
        }
        egui::Area::new(pane.with(("room_gap", i)))
            .order(ddc_ui::z::Z::Canvas.order())
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(mid)
            .show(ui.ctx(), |ui| {
                let th = ddc_ui::theme::of(ui.ctx());
                let label = crate::tr("room.close_gap", &[]);
                let button = ddc_ui::widgets::Button::secondary(&label).small().min_width(0.0);
                // the area may keep the size of a shorter label: this one is not cut
                let w = button.width(ui, &th);
                let button = button.min_width(w).show(ui, &th);
                if button.on_hover_text(crate::tr("room.close_gap_tip", &[])).clicked() {
                    chosen = Some((a, b));
                }
            });
    }
    if let Some((a, b)) = chosen {
        close(ed, a, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{RoomSpec, WallSpec};

    #[test]
    fn closing_the_marked_gap_gives_the_room_its_area() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (t, level) = (ed.types[1].id, ed.level);
        for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (1.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))] {
            ed.model.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None }).unwrap();
        }
        let room = RoomSpec { level, name: "R".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 };
        let id = ed.model.add_room(&room).unwrap();
        ed.reload().unwrap();
        let area = |ed: &Editor| ed.model.room_quantities(id).unwrap().map_or(0.0, |q| q.area);
        assert!(area(&ed) < 1.0, "open to begin with");
        let found = ddc_model::room_gaps(ed.model.sql(), level, &[(3.0, 2.0)]).unwrap();
        let (a, b) = found[0].expect("the gap is found");
        close(&mut ed, ddc_geom::v2(a.0, a.1), ddc_geom::v2(b.0, b.1));
        assert!(area(&ed) > 15.0, "{}", area(&ed));
        ed.undo();
        assert!(area(&ed) < 1.0);
    }
}
