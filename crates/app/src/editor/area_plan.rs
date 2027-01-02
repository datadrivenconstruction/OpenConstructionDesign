// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Area plans by DIN 277 in the editor: a level's plan shown as an area plan (rooms filled by
//! category, a legend with the storey's totals) and the category given to the selected rooms.
//! The category goes through the same `set` op the assistant sends, one undo step each.
use super::{Editor, OpFn, Sel};
use ddc_model::{AreaLevel, Din277};
use std::sync::Arc;

/// What the plan of the current level shows when it is an area plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// Room and fill colour.
    pub fills: Vec<(i64, [u8; 3])>,
    /// The storey's totals.
    pub totals: AreaLevel,
    /// Courtyards and voids of the storey, in no area.
    pub not_counted: Vec<ddc_model::NotCounted>,
}

/// The courtyards and voids of a storey, for its cards.
pub(super) fn not_counted(m: &ddc_model::Model, level: i64) -> Vec<ddc_model::NotCounted> {
    let mut all = m.rooms_not_counted().unwrap_or_default();
    all.retain(|r| r.level == level);
    all
}

pub(super) fn load(m: &ddc_model::Model, level: i64) -> Option<Shown> {
    if !m.is_area_plan(level).unwrap_or(false) {
        return None;
    }
    let rooms = m.area_rooms(Some(level)).unwrap_or_default();
    let fills = rooms.iter().filter_map(|r| r.cat.map(|c| (r.room, c.rgb()))).collect();
    let totals = m
        .area_plan_report()
        .ok()
        .and_then(|r| r.levels.into_iter().find(|l| l.level == level))
        .unwrap_or_default();
    Some(Shown { fills, totals, not_counted: not_counted(m, level) })
}

impl Editor {
    /// Shows the current level's plan as an area plan or as a floor plan again; one undo step.
    pub fn toggle_area_plan(&mut self) -> Result<(), ddc_model::Error> {
        let (level, on) = (self.level, self.area_plan.is_none());
        self.run_op(OpFn(Arc::new(move |m| m.set_area_plan(level, on))))
    }

    /// Selected rooms of the current level.
    pub fn selected_rooms(&self) -> Vec<i64> {
        self.selection
            .iter()
            .filter_map(|s| match s {
                Sel::Room(id) => Some(*id),
                _ => None,
            })
            .collect()
    }

    /// Gives the selected rooms the category (None clears it): the assistant's `set` op on the
    /// DIN 277 parameter, one undo step. Returns how many rooms it changed.
    pub fn set_area_category(&mut self, cat: Option<Din277>) -> Result<usize, ddc_model::Error> {
        let rooms = self.selected_rooms();
        if rooms.is_empty() {
            return Err(ddc_model::Error::Invalid(crate::tr("area_plan.pick_rooms", &[])));
        }
        self.set_rooms_category(&rooms, cat)?;
        Ok(rooms.len())
    }

    /// Gives `rooms` the category (None clears it), as the room's Properties do: the same `set`
    /// op as the legend and the assistant, one undo step.
    pub fn set_rooms_category(&mut self, rooms: &[i64], cat: Option<Din277>) -> Result<(), ddc_model::Error> {
        let op = ddc_model::din277::set_op(rooms, cat);
        let env = super::ops_run::envelope("din277", vec![op]);
        self.run_ops(env).map(|_| ())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ddc_model::{LayerSpec, RoomSpec, WallSpec};

    /// A 6 x 4 m box of 0.2 m walls with one office in it: the editor and the room.
    pub(crate) fn boxed() -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.level;
        let m = &mut ed.model;
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let specs: Vec<WallSpec> = (0..4)
            .map(|k| WallSpec { a: c[k], b: c[(k + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) })
            .collect();
        m.add_walls(&specs).unwrap();
        let room = m
            .add_room(&RoomSpec { level: lv, name: "Office".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 })
            .unwrap();
        ed.reload().unwrap();
        (ed, room)
    }

    #[test]
    fn the_hand_gives_a_category_in_one_undo_step_and_the_plan_fills_it() {
        // per thread: a process-wide link would reach the unlinked-executor test in the same binary
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let (mut ed, room) = boxed();
        assert!(ed.area_plan.is_none());
        ed.toggle_area_plan().unwrap();
        let shown = ed.area_plan.clone().expect("the level is an area plan");
        assert_eq!(shown.fills, [(room, Din277::Nuf2.rgb())], "an office is office work until told");
        assert!(ed.set_area_category(Some(Din277::Tf)).is_err(), "no room selected");
        ed.selection = vec![Sel::Room(room)];
        let undo0 = ed.undo.len();
        assert_eq!(ed.set_area_category(Some(Din277::Tf)).unwrap(), 1);
        assert_eq!(ed.undo.len(), undo0 + 1);
        assert_eq!(ed.model.area_category(room).unwrap(), Some(Din277::Tf));
        let shown = ed.area_plan.clone().unwrap();
        assert_eq!(shown.fills, [(room, Din277::Tf.rgb())]);
        assert!(shown.totals.tf() > 20.0 && shown.totals.nuf() == 0.0);
        ed.undo();
        assert_eq!(ed.model.area_category(room).unwrap(), None);
        assert_eq!(ed.area_plan.clone().unwrap().fills, [(room, Din277::Nuf2.rgb())]);
        ed.undo();
        assert!(ed.area_plan.is_none(), "the area plan toggle is its own step");
    }

    /// The hand draws an area boundary with the room separator: the office splits into two areas
    /// that the plan fills and the totals count; one undo takes both back.
    #[test]
    fn the_hand_draws_an_area_boundary_and_the_plan_splits_its_area() {
        use crate::wall_tool::Event;
        let (mut ed, room) = boxed();
        ed.toggle_area_plan().unwrap();
        let whole = ed.area_plan.clone().unwrap().totals.nrf();
        crate::tools::arm(&mut ed, crate::tools::Kind::RoomSep, ddc_ui::Lang::En);
        let undo0 = ed.undo.len();
        for p in [ddc_geom::v2(2.0, 0.0), ddc_geom::v2(2.0, 4.0)] {
            ed.handle(Event::Move(p));
            ed.handle(Event::Click(p));
        }
        assert_eq!(ed.undo.len(), undo0 + 1, "the line and its new area are one step");
        let shown = ed.area_plan.clone().unwrap();
        assert_eq!(shown.fills.len(), 2, "{:?}", shown.fills);
        assert!(shown.fills.iter().all(|f| f.1 == Din277::Nuf2.rgb()), "the cut-off part keeps the office's category");
        assert!(shown.fills.iter().any(|f| f.0 == room));
        assert!((shown.totals.nrf() - whole).abs() < 1e-6, "the parts make up the whole");
        assert_eq!(shown.totals.rooms, 2);
        // the chained tool lets go first, as after any drawing
        for _ in 0..2 {
            ed.handle(Event::Key(crate::wall_tool::Key::Escape));
        }
        assert!(ed.model_tool().is_none());
        // every area tag on the plan carries its number, the narrow cut-off part too
        let id_of = |id: i64| ed.rooms.iter().find(|r| r.id == id).unwrap().number.clone();
        let nums: Vec<String> = ed.rooms.iter().map(|r| r.number.clone()).collect();
        assert!(nums.iter().all(|n| !n.is_empty()) && nums[0] != nums[1], "{nums:?}");
        let centres: Vec<(ddc_geom::V2, f64)> = crate::plan_view::rooms(&ed).iter().map(|&(c, a, _)| (c, a)).collect();
        let m = crate::room_label_fit::Metrics { title_h: 14.0, area_h: 12.0, gap: 6.0, pad: 3.0, dot_min: 8.0 };
        let mut mw = |s: &str, _: crate::room_label_fit::Face| s.chars().count() as f32 * 7.0;
        for px_per_m in [16.0, 24.0, 40.0, 80.0] {
            let b = crate::room_label_fit::zoom_bucket(px_per_m);
            let tags = crate::room_label_fit::build_layout(&centres, &ed.rooms, &|a| format!("{a:.2} m2"), b, &m, &mut mw);
            assert_eq!(tags.len(), 2, "{px_per_m} px/m");
            assert!(tags.iter().any(|t| t.fit.title.is_some()), "{px_per_m} px/m: some tag has words");
            // a room too small for words gets a dot, never a tag without its number
            for t in tags.iter().filter(|t| t.fit.title.is_some()) {
                let title = t.fit.title.as_deref().unwrap_or_default();
                assert!(title.starts_with(&id_of(t.id)), "{px_per_m} px/m: the tag {title:?} shows its number {}", id_of(t.id));
            }
        }
        ed.undo();
        assert!(ed.model.room_seps(ed.level).unwrap().is_empty());
        assert_eq!(ed.area_plan.clone().unwrap().fills.len(), 1);
    }
}
