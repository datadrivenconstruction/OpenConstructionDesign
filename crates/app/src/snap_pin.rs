// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Pin" of a snap hit: the alignment the hit stands for becomes a rule in `constraint_rule`,
//! and the solver keeps it afterwards. One table decides which kinds can be pinned: the rule
//! kinds only know walls, grid axes and levels, so end, middle and crossing points have no pin.

use crate::editor::Editor;
use crate::fault::Said as _;
use crate::snap::{Guide, Snap, SnapKind};
use crate::snap_core::{Feat, SnapHit};
use crate::wall_tool::Outcome;
use ddc_geom::{v2, V2};
use ddc_model::{ConstraintKind, ConstraintSpec, Error, Model, Target};

/// What the pin needs to know beyond the hit.
#[derive(Clone, Debug, Default)]
pub struct PinCtx {
    /// Grid axis the hit lies on or tracks.
    pub grid: Option<i64>,
    /// Wall a guide hit extends or runs parallel to.
    pub host: Option<i64>,
    /// Walls of the chain drawn so far, last one the previous step (for an equal step).
    pub chain: Vec<i64>,
    /// Distance typed along a guide from a grid axis, m.
    pub typed: Option<f64>,
}

/// The rule kind a snap kind pins to; `None` is the explicit "no pin" (every kind is listed).
pub const fn pin_kind(k: SnapKind) -> Option<ConstraintKind> {
    use ConstraintKind as C;
    match k {
        SnapKind::GridAxis => Some(C::AlignGrid),
        SnapKind::WallAxis | SnapKind::Extension => Some(C::Align),
        SnapKind::Perpendicular => Some(C::Perp),
        SnapKind::Parallel => Some(C::Parallel),
        SnapKind::EqualStep => Some(C::Equal),
        SnapKind::Tracking(Guide::X) | SnapKind::Tracking(Guide::Y) => Some(C::LockDistGrid),
        SnapKind::Tracking(Guide::Extension) => Some(C::Align),
        SnapKind::Tracking(Guide::Cross) => None,
        SnapKind::Endpoint
        | SnapKind::Midpoint
        | SnapKind::WallFace
        | SnapKind::Angle(_)
        | SnapKind::Grid
        | SnapKind::Intersection
        | SnapKind::RefPlane
        | SnapKind::WorkPlane
        | SnapKind::Nearest
        | SnapKind::AlignX
        | SnapKind::AlignY
        | SnapKind::AlignXY
        | SnapKind::Center
        | SnapKind::Tangent
        | SnapKind::Param
        | SnapKind::Quadrant
        | SnapKind::Free => None,
    }
}

fn wall_ref(hit: &SnapHit) -> Option<i64> {
    hit.refs.iter().flatten().find_map(|r| match (r.target, r.feat) {
        (Target::Wall(id), Feat::Axis | Feat::Line) => Some(id),
        _ => None,
    })
}

/// The rule for pinning `hit` of the wall `new` being placed; `None` when the hit has no pin.
pub fn pin_rule(hit: &SnapHit, new: i64, cx: &PinCtx) -> Option<ConstraintSpec> {
    let kind = pin_kind(hit.kind)?;
    let spec = |walls: Vec<i64>, value| ConstraintSpec { kind, walls, value };
    match hit.kind {
        SnapKind::GridAxis => Some(spec(vec![new, cx.grid?], None)),
        SnapKind::WallAxis => Some(spec(vec![wall_ref(hit)?, new], None)),
        SnapKind::Perpendicular => Some(spec(vec![wall_ref(hit)?, new], None)),
        SnapKind::Extension | SnapKind::Parallel | SnapKind::Tracking(Guide::Extension) => {
            Some(spec(vec![cx.host?, new], None))
        }
        SnapKind::EqualStep if cx.chain.len() >= 2 => {
            let mut w = cx.chain.clone();
            w.push(new);
            Some(spec(w, None))
        }
        SnapKind::Tracking(_) => Some(spec(vec![new, cx.grid?], Some(cx.typed?))),
        _ => None,
    }
}

impl Editor {
    /// Write the pin of `hit` into the model; `Ok(None)` when the hit has no pin. A rule the
    /// solver cannot hold comes back as `Error::Conflict`, the model is left as it was.
    pub fn pin_snap(&mut self, hit: &SnapHit, new: i64, cx: &PinCtx) -> Result<Option<i64>, Error> {
        match pin_rule(hit, new, cx) {
            Some(spec) => self.model.add_constraint(&spec).map(Some),
            None => Ok(None),
        }
    }
}

impl Editor {
    /// Create an element and write the rule of its pinned snap hit in the same operation: one
    /// undo step removes both, redo brings both back. `make` returns the new wall's id.
    pub fn run_pinned(
        &mut self,
        make: impl Fn(&mut ddc_model::Model) -> Result<i64, Error> + Send + Sync + 'static,
        hit: Option<SnapHit>,
        cx_of: impl Fn(&ddc_model::Model, i64) -> PinCtx + Send + Sync + 'static,
    ) -> Result<(), Error> {
        let f = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
            let id = make(m)?;
            if let Some(spec) = hit.as_ref().and_then(|h| pin_rule(h, id, &cx_of(m, id))) {
                m.add_constraint(&spec)?;
            }
            Ok(())
        }));
        self.run_op(f)
    }
}

/// The rule a pin at `hit` means for the straight wall `new` from `a` to `b` on `level`. Only a
/// rule the wall keeps as it was drawn, so that writing it moves nothing.
fn rule_at(m: &Model, level: i64, hit: &SnapHit, new: i64, (a, b): (V2, V2)) -> Option<ConstraintSpec> {
    const ON: f64 = 1e-6;
    let (kind, p) = (pin_kind(hit.kind)?, hit.xy());
    let unit = |a: V2, b: V2| (b - a) * (1.0 / (b - a).len().max(1e-12));
    let u = unit(a, b);
    let along = |v: V2| u.cross(v).abs() < ON;
    let on_line = |q: V2| u.cross(q - a).abs() < ON;
    let spec = |walls, value| Some(ConstraintSpec { kind, walls, value });
    if matches!(kind, ConstraintKind::AlignGrid | ConstraintKind::LockDistGrid) {
        let grids = m.grids().ok()?.into_iter().filter(|g| g.spec.bulge == 0.0);
        let mid = (a + b) * 0.5;
        let near = grids
            .filter_map(|g| {
                let (q, r) = (v2(g.spec.a.0, g.spec.a.1), v2(g.spec.b.0, g.spec.b.1));
                along(unit(q, r)).then(|| (g.id, unit(q, r).cross(mid - q).abs()))
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))?;
        // the distance itself is read from the drawn wall
        return (kind == ConstraintKind::LockDistGrid || near.1 < ON).then(|| spec(vec![new, near.0], None))?;
    }
    let read = || -> Result<Vec<(i64, V2, V2)>, Error> {
        let sql = "SELECT id, ax, ay, bx, by FROM wall WHERE level=?1 AND id<>?2 AND COALESCE(bulge, 0)=0 ORDER BY id";
        let mut st = m.sql().prepare_cached(sql)?;
        let rows = st.query_map([level, new], |r| Ok((r.get(0)?, v2(r.get(1)?, r.get(2)?), v2(r.get(3)?, r.get(4)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let far = |(_, q, r): &(i64, V2, V2)| (crate::snap::closest_on_segment(p, *q, *r).0 - p).len();
    let host = read()
        .ok()?
        .into_iter()
        .filter(|h| {
            let v = unit(h.1, h.2);
            match kind {
                ConstraintKind::Align => along(v) && on_line(h.1),
                ConstraintKind::Parallel => along(v),
                ConstraintKind::Perp => u.dot(v).abs() < ON && far(h) < ON,
                _ => false,
            }
        })
        .min_by(|x, y| far(x).total_cmp(&far(y)))?;
    spec(vec![host.0, new], None)
}

/// The walls of `segs` that start or end at the pinned point.
fn at_pin<'a>(hit: &'a SnapHit, segs: &'a [(V2, V2)]) -> impl Iterator<Item = (usize, (V2, V2))> + 'a {
    let p = hit.xy();
    segs.iter().copied().enumerate().filter(move |(_, (a, b))| (*a - p).len() < 1e-6 || (*b - p).len() < 1e-6)
}

impl Editor {
    /// One of the walls handed over keeps the rule of this pin.
    pub(crate) fn pin_held(&self, hit: &SnapHit, out: &Outcome) -> bool {
        let Outcome::Commit(segs) = out else { return false };
        let held = at_pin(hit, segs).any(|(_, s)| rule_at(&self.model, self.level, hit, -1, s).is_some());
        held
    }

    /// Commit the walls of a gesture and the rules of its pins in one undo step. A pin whose rule
    /// none of the walls keeps is named; rules that cannot all hold leave the walls without them.
    pub(crate) fn commit_walls_pinned(&mut self, segs: &[(V2, V2)], looks: &[crate::wall_tool::Look], pins: &[SnapHit]) {
        let Some(specs) = self.drawn_specs(segs, looks).filter(|_| !pins.is_empty()) else {
            return self.commit_walls_as(segs, looks);
        };
        let left = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (all, ends, seen) = (pins.to_vec(), segs.to_vec(), left.clone());
        let depth = self.undo_depth();
        let wrote = self.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut Model| {
            let ids = m.add_walls_bound(&specs, &[])?;
            let mut left = vec![];
            for h in &all {
                let rule = at_pin(h, &ends).find_map(|(i, s)| rule_at(m, specs[i].level, h, ids[i], s));
                match rule {
                    Some(r) => m.add_constraint(&r).map(|_| ())?,
                    None => left.push(h.kind),
                }
            }
            if let Ok(mut seen) = seen.lock() {
                *seen = left;
            }
            Ok(())
        })));
        if let Err(e) = wrote {
            // the step is recorded and only the reload failed: a fallback would add twice
            if self.undo_depth() > depth {
                self.status = Some(crate::tr("edst.walls_not_built", &[("e", &e.in_words())]));
                return;
            }
            self.commit_walls_as(segs, looks);
            if self.undo_depth() > depth {
                self.say_added(segs.len(), &crate::constraints_ui::conflict_why(&e));
            }
            return;
        }
        let left = left.lock().map(|l| l.clone()).unwrap_or_default();
        match left.first() {
            Some(&k) => self.say_added(segs.len(), &unheld(k)),
            None => self.status = Some(crate::tr("edst.walls_added", &[("n", &segs.len().to_string())])),
        }
    }

    fn say_added(&mut self, n: usize, why: &str) {
        let n = crate::tr("edst.walls_added", &[("n", &n.to_string())]);
        self.say(crate::status::Severity::Warning, format!("{n}; {why}"));
    }

    /// Names a pin that no wall drawn from its point keeps.
    pub(crate) fn say_unheld(&mut self, hit: &SnapHit) {
        self.say(crate::status::Severity::Warning, unheld(hit.kind));
    }
}

fn unheld(k: SnapKind) -> String {
    let rule = pin_kind(k).map(crate::constraints_ui::title).unwrap_or_default();
    format!("{rule}: {}", crate::tr("clip.pin_none", &[]))
}

/// Convenience for tests and callers holding a bare candidate.
pub fn bare(s: Snap) -> SnapHit {
    SnapHit::bare(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snap_core::SnapRef;
    use crate::wall_tool::{Event, Key, Mode};

    const ALL_KINDS: [SnapKind; 26] = [
        SnapKind::Endpoint,
        SnapKind::Midpoint,
        SnapKind::Perpendicular,
        SnapKind::WallAxis,
        SnapKind::WallFace,
        SnapKind::Angle(45),
        SnapKind::Grid,
        SnapKind::Intersection,
        SnapKind::GridAxis,
        SnapKind::RefPlane,
        SnapKind::WorkPlane,
        SnapKind::Nearest,
        SnapKind::AlignX,
        SnapKind::AlignY,
        SnapKind::AlignXY,
        SnapKind::Center,
        SnapKind::Tangent,
        SnapKind::Param,
        SnapKind::Quadrant,
        SnapKind::Extension,
        SnapKind::Parallel,
        SnapKind::Tracking(Guide::X),
        SnapKind::Tracking(Guide::Y),
        SnapKind::Tracking(Guide::Cross),
        SnapKind::EqualStep,
        SnapKind::Free,
    ];

    #[test]
    fn pin_table_covers_all_kinds() {
        use ConstraintKind as C;
        let want = |k| match k {
            SnapKind::GridAxis => Some(C::AlignGrid),
            SnapKind::WallAxis | SnapKind::Extension => Some(C::Align),
            SnapKind::Perpendicular => Some(C::Perp),
            SnapKind::Parallel => Some(C::Parallel),
            SnapKind::EqualStep => Some(C::Equal),
            SnapKind::Tracking(Guide::X | Guide::Y) => Some(C::LockDistGrid),
            _ => None,
        };
        let mut bits = 0u32;
        for k in ALL_KINDS {
            assert_eq!(pin_kind(k), want(k), "{k:?}");
            bits |= k.bit();
        }
        // every kind has its own bit (angles and aligns share theirs)
        assert_eq!(bits.count_ones(), 22);
        // corners, midpoints and crossings never pin: the rules only know walls, axes, levels
        for k in [SnapKind::Endpoint, SnapKind::Midpoint, SnapKind::Intersection, SnapKind::Free] {
            assert!(pin_rule(&SnapHit::bare(Snap { p: v2(0.0, 0.0), kind: k }), 1, &PinCtx::default()).is_none());
        }
    }

    #[test]
    fn rules_name_the_right_walls() {
        let hit = |kind, refs| SnapHit { kind, p: ddc_geom::v3(0.0, 0.0, 0.0), refs };
        let on_wall = [Some(SnapRef { target: Target::Wall(7), feat: Feat::Axis }), None];
        let cx = PinCtx { grid: Some(3), host: Some(9), chain: vec![4, 5], typed: Some(1.2) };
        let r = pin_rule(&hit(SnapKind::GridAxis, [None, None]), 11, &cx).unwrap();
        assert_eq!((r.kind, r.walls), (ConstraintKind::AlignGrid, vec![11, 3]));
        let r = pin_rule(&hit(SnapKind::WallAxis, on_wall), 11, &cx).unwrap();
        assert_eq!((r.kind, r.walls), (ConstraintKind::Align, vec![7, 11]));
        let r = pin_rule(&hit(SnapKind::Parallel, [None, None]), 11, &cx).unwrap();
        assert_eq!((r.kind, r.walls), (ConstraintKind::Parallel, vec![9, 11]));
        let r = pin_rule(&hit(SnapKind::EqualStep, [None, None]), 11, &cx).unwrap();
        assert_eq!((r.kind, r.walls), (ConstraintKind::Equal, vec![4, 5, 11]));
        let r = pin_rule(&hit(SnapKind::Tracking(Guide::X), [None, None]), 11, &cx).unwrap();
        assert_eq!((r.kind, r.walls, r.value), (ConstraintKind::LockDistGrid, vec![11, 3], Some(1.2)));
        // a hit without the wall or grid it names pins nothing
        assert!(pin_rule(&hit(SnapKind::WallAxis, [None, None]), 11, &cx).is_none());
        assert!(pin_rule(&hit(SnapKind::GridAxis, [None, None]), 11, &PinCtx::default()).is_none());
    }

    /// Pin a wall to grid "A", then move the axis: the wall follows through the solver.
    #[test]
    fn pin_grid_then_move_grid() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((6.0, 0.0), (6.0, 5.0))]);
        let wall = ed.walls[0].id;
        let g = ed.model.add_grid(&ddc_model::GridSpec::line("A", (6.0, -2.0), (6.0, 7.0))).unwrap();
        let hit = SnapHit::bare(Snap { p: v2(6.0, 2.0), kind: SnapKind::GridAxis });
        let cx = PinCtx { grid: Some(g), ..Default::default() };
        let id = ed.pin_snap(&hit, wall, &cx).unwrap().expect("pinned");
        assert!(ed.model.constraints().unwrap().iter().any(|c| c.0 == id && c.1.kind == ConstraintKind::AlignGrid));
        ed.model.update_grid(g, &ddc_model::GridSpec::line("A", (6.5, -2.0), (6.5, 7.0))).unwrap();
        ed.reload().unwrap();
        let w = &ed.walls[0];
        assert!((w.a.x - 6.5).abs() < 1e-9 && (w.b.x - 6.5).abs() < 1e-9, "{:?}", (w.a, w.b));
        // a hit without a pin writes nothing
        let mid = SnapHit::bare(Snap { p: v2(6.5, 2.5), kind: SnapKind::Midpoint });
        assert_eq!(ed.pin_snap(&mid, wall, &cx).unwrap(), None);
    }

    #[test]
    fn pin_is_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let ty = ed.current_type().expect("type").id;
        let level = ed.level;
        let g = ed.model.add_grid(&ddc_model::GridSpec::line("A", (6.0, -2.0), (6.0, 7.0))).unwrap();
        let hit = SnapHit::bare(Snap { p: v2(6.0, 2.0), kind: SnapKind::GridAxis });
        let make = move |m: &mut ddc_model::Model| {
            m.add_wall(&ddc_model::WallSpec { a: (6.0, 0.0), b: (6.0, 5.0), level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None })
        };
        ed.run_pinned(make, Some(hit), move |_, _| PinCtx { grid: Some(g), ..Default::default() }).unwrap();
        let rows = |ed: &Editor| (ed.model.constraints().unwrap().len(), ed.model.sql().query_row("SELECT COUNT(*) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap());
        assert_eq!(rows(&ed), (1, 1));
        ed.undo();
        assert_eq!(rows(&ed), (0, 0), "one undo removes the wall and its rule");
        ed.redo();
        assert_eq!(rows(&ed), (1, 1), "redo brings both back");
    }

    /// A wall tool over a grid axis at x = 6, with the snaps of a view 0.2 m wide.
    fn drawing(mode: Mode) -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let g = ed.model.add_grid(&ddc_model::GridSpec::line("A", (6.0, -2.0), (6.0, 9.0))).unwrap();
        ed.reload().unwrap();
        ed.set_mode(mode);
        // the views hand the tool its grid lines
        ed.tool.layer.sync(&ed.model, ed.level, ed.revision, ed.hosted);
        (ed.tool.grid_on, ed.tool.radius) = (false, 0.2);
        (ed, g)
    }

    /// The snap at `at` is pinned with its chip, then clicked.
    fn pinned(ed: &mut Editor, at: (f64, f64)) {
        let p = v2(at.0, at.1);
        ed.handle(Event::Move(p));
        for _ in 0..ed.tool.snaps.len() {
            if ed.tool.snap().is_some_and(|s| s.kind == SnapKind::GridAxis) {
                break;
            }
            ed.handle(Event::Key(Key::Tab));
        }
        let chip = ed.tool.pin_chip().unwrap_or_else(|| panic!("no chip at {at:?}: {:?}", ed.tool.snap()));
        ed.handle(Event::Click(chip));
        assert!(ed.tool.pin_armed.is_some());
        ed.handle(Event::Move(p));
        ed.handle(Event::Click(p));
    }

    fn rules(ed: &Editor) -> Vec<(ConstraintKind, Vec<i64>)> {
        ed.model.constraints().unwrap().into_iter().map(|c| (c.1.kind, c.1.walls)).collect()
    }

    fn by_ends(ed: &Editor, a: V2, b: V2) -> i64 {
        let w = ed.walls.iter().find(|w| (w.a - a).len() < 1e-6 && (w.b - b).len() < 1e-6);
        w.unwrap_or_else(|| panic!("{:?}", ed.walls.iter().map(|w| (w.a, w.b)).collect::<Vec<_>>())).id
    }

    /// 6 m to the axis, pinned there, 4 m along it: the wall on the axis gets the rule and not
    /// the one that only ends there. One step takes both away.
    #[test]
    fn a_pinned_point_binds_the_wall_that_runs_along_the_axis() {
        let (mut ed, g) = drawing(Mode::Polyline);
        ed.handle(Event::Click(v2(0.0, 0.0)));
        pinned(&mut ed, (6.0, 0.0));
        ed.handle(Event::Click(v2(6.0, 4.0)));
        ed.handle(Event::Key(Key::Enter));
        assert_eq!(ed.walls.len(), 2, "{:?}", ed.status);
        let on = by_ends(&ed, v2(6.0, 0.0), v2(6.0, 4.0));
        assert_eq!(rules(&ed), vec![(ConstraintKind::AlignGrid, vec![on, g])]);
        ed.undo();
        assert_eq!((ed.walls.len(), rules(&ed).len()), (0, 0));
        ed.redo();
        assert_eq!((ed.walls.len(), rules(&ed).len()), (2, 1));
    }

    /// The walls and their rule are written and only the view fails to follow: they are there
    /// once, in one step.
    #[test]
    fn pinned_walls_whose_reload_fails_are_written_once() {
        let (mut ed, _) = drawing(Mode::Polyline);
        ed.handle(Event::Click(v2(0.0, 0.0)));
        pinned(&mut ed, (6.0, 0.0));
        ed.handle(Event::Click(v2(6.0, 4.0)));
        let depth = ed.undo_depth();
        // the reload refuses this row, every write of the model still works
        ed.model.sql().execute_batch("INSERT INTO view_def(kind,name,ax,ay,bx,by,depth,far_clip) VALUES ('bogus','x',0,0,1,0,1,0)").unwrap();
        ed.handle(Event::Key(Key::Enter));
        let n = ed.model.sql().query_row("SELECT COUNT(*) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!((n, rules(&ed).len(), ed.undo_depth()), (2, 1, depth + 1), "{:?}", ed.status);
        let said = crate::tr("edst.walls_not_built", &[("e", "\u{1}")]);
        let head = said.split('\u{1}').next().unwrap();
        assert!(ed.status.as_deref().is_some_and(|s| s.starts_with(head)), "{:?}", ed.status);
    }

    /// The pinned corner of a rectangle: its side on the axis is bound.
    #[test]
    fn a_pinned_corner_of_a_rectangle_binds_its_side() {
        let (mut ed, g) = drawing(Mode::Rect);
        pinned(&mut ed, (6.0, 1.0));
        ed.handle(Event::Click(v2(10.0, 5.0)));
        assert_eq!(ed.walls.len(), 4, "{:?}", ed.status);
        let on = by_ends(&ed, v2(6.0, 5.0), v2(6.0, 1.0));
        assert_eq!(rules(&ed), vec![(ConstraintKind::AlignGrid, vec![on, g])]);
    }

    /// No wall runs along the axis: both are built and the pin is named, nothing is bound.
    #[test]
    fn a_pin_no_wall_keeps_is_named_and_the_walls_stay() {
        let (mut ed, _) = drawing(Mode::Polyline);
        ed.handle(Event::Click(v2(0.0, 0.0)));
        pinned(&mut ed, (6.0, 0.0));
        ed.handle(Event::Click(v2(9.0, 0.0)));
        ed.handle(Event::Key(Key::Enter));
        assert_eq!((ed.walls.len(), rules(&ed).len()), (2, 0));
        let title = crate::constraints_ui::title(ConstraintKind::AlignGrid);
        assert!(ed.status.as_deref().is_some_and(|s| s.contains(&title)), "{:?}", ed.status);
    }

    /// A pin of a point that was taken back is gone with it.
    #[test]
    fn a_pin_goes_with_its_point() {
        let (mut ed, _) = drawing(Mode::Polyline);
        ed.handle(Event::Click(v2(0.0, 0.0)));
        pinned(&mut ed, (6.0, 0.0));
        ed.handle(Event::Key(Key::Backspace));
        ed.handle(Event::Click(v2(3.0, 0.0)));
        ed.handle(Event::Click(v2(3.0, 4.0)));
        ed.handle(Event::Key(Key::Enter));
        assert_eq!((ed.walls.len(), rules(&ed).len()), (2, 0));
        let title = crate::constraints_ui::title(ConstraintKind::AlignGrid);
        assert!(!ed.status.as_deref().unwrap_or_default().contains(&title), "{:?}", ed.status);
    }

    /// The chain goes on through an arc from the pinned point: the straight wall before it does
    /// not run along the axis, so the pin waits, and is named when the chain ends without one.
    #[test]
    fn a_pin_waits_for_the_wall_that_starts_at_its_point() {
        let (mut ed, g) = drawing(Mode::Polyline);
        ed.handle(Event::Click(v2(0.0, 0.0)));
        pinned(&mut ed, (6.0, 0.0));
        ed.handle(Event::Key(Key::Arc));
        assert_eq!((ed.walls.len(), ed.wall_draft().pins.len()), (1, 1));
        ed.handle(Event::Key(Key::Arc));
        ed.handle(Event::Click(v2(6.0, 4.0)));
        ed.handle(Event::Key(Key::Enter));
        let on = by_ends(&ed, v2(6.0, 0.0), v2(6.0, 4.0));
        assert_eq!(rules(&ed), vec![(ConstraintKind::AlignGrid, vec![on, g])]);
    }

    #[test]
    fn every_family_has_a_usable_snap_profile() {
        for f in crate::elem::FAMILIES {
            let p = f.snap;
            assert!(p.has(SnapKind::Free), "{}: the free point is always there", f.table);
            assert!(p.kinds.count_ones() >= 4, "{}: a profile that offers almost nothing", f.table);
        }
        let col = crate::elem::by_table("col").unwrap().snap;
        assert!(col.has(SnapKind::Intersection) && col.has(SnapKind::Center));
        assert!(!col.has(SnapKind::WallFace) && !col.has(SnapKind::WallAxis));
    }
}
