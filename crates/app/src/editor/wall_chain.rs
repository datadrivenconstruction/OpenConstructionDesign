// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The chain of the wall tool: each wall is built with the type, height, base and location line
//! it was drawn with, an arc or a curve does not end the chain, and Ctrl+Z takes back one wall.

use super::Editor;
use crate::interact::sessions::arch;
use crate::wall_tool::{Back, Look, Mode, Outcome};
use ddc_geom::V2;
use ddc_model::WallSpec;

/// Walls a command cut short by starting another tool.
pub(crate) struct Kept {
    was: Back,
    curtain: bool,
    revision: u64,
}

impl Editor {
    /// What the option bar gives the next wall; `None` without a wall type.
    pub(crate) fn wall_look(&self) -> Option<Look> {
        let t = self.current_type()?;
        // a wall on a raised plane stands on the level under it
        let (level, up) = match self.tool.lift() {
            z if z == 0.0 => (self.level, 0.0),
            z => crate::edit3d::create::Ctx::of(self).on(z),
        };
        Some(Look {
            level,
            ty: t.id,
            height: self.height,
            base: up + self.wall_base,
            off0: self.wall_line.offset0(t.thickness(), self.wall_offset),
            flip: self.tool.flip,
        })
    }

    /// Walls along `segs` as `looks` says, by segment; the rest as the option bar says now.
    pub(crate) fn drawn_specs(&self, segs: &[(V2, V2)], looks: &[Look]) -> Option<Vec<WallSpec>> {
        let now = self.wall_look()?;
        let one = |(i, &(a, b)): (usize, &(V2, V2))| {
            let l = looks.get(i).unwrap_or(&now);
            let (a, b) = if l.flip { (b, a) } else { (a, b) };
            WallSpec {
                a: (a.x, a.y),
                b: (b.x, b.y),
                level: l.level,
                base_offset: l.base,
                height: l.height,
                wall_type: l.ty,
                offset0: l.off0,
            }
        };
        Some(segs.iter().enumerate().map(one).collect())
    }

    /// Elevation of a level of the project, the open one's for any other.
    pub(crate) fn elevation_of(&self, level: i64) -> f64 {
        if level == self.level {
            return self.elevation;
        }
        self.levels().into_iter().find(|l| l.0 == level).map_or(self.elevation, |l| l.2)
    }

    /// The chain as it stands, to go back to.
    pub(super) fn chain_now(&self) -> Back {
        Back {
            draft: self.wall_draft().clone(),
            arc: self.tool.arc,
            spline: self.tool.spline,
            depth: self.undo.len(),
        }
    }

    /// Writes what a tool event of the chain `was` handed over, and goes on from its end.
    /// A refused chain stays to be corrected, except when it is being left (`leaves`).
    pub(super) fn end_part(&mut self, out: Outcome, was: Back, curtain: bool, leaves: bool) {
        let built = matches!(out, Outcome::Commit(_) | Outcome::Arc { .. } | Outcome::Spline(_));
        if !built {
            self.write_part(out, &[], &[], curtain);
            // a chain that ends at a built wall: a pin that waited there has nothing to bind
            if let (Some(h), true) = (was.draft.pins.first(), was.draft.start.is_some() && self.wall_draft().points.is_empty()) {
                self.say_unheld(h);
            }
            self.note_looks();
            return;
        }
        let end = end_of(&out);
        let mut dr = std::mem::take(self.ix.draft_mut());
        // a curve is drawn with one look, that of its last click
        let curve = was.arc || was.spline;
        let looks: &[Look] = if curve { &[] } else { &was.draft.looks };
        let mut pins = std::mem::take(&mut dr.pins);
        if curve {
            pins = was.draft.pins.clone();
        }
        // the wall that starts at the last point may be the one a pin there is meant for
        let (next, pins): (Vec<_>, Vec<_>) = match dr.points.as_slice() {
            [p] => pins.into_iter().partition(|h| (h.xy() - *p).len() < 1e-6 && !self.pin_held(h, &out)),
            _ => (vec![], pins),
        };
        self.write_part(out, looks, &pins, curtain);
        dr.pins = next;
        if let (Some(h), true) = (pins.first(), curve || curtain) {
            self.say_unheld(h);
        }
        let depth = self.undo.len();
        if depth > was.depth {
            let first = was.draft.start.or(was.draft.points.first().copied());
            if let (true, Some(first), Some((b, along))) = (was.arc && dr.points.is_empty(), first, end) {
                self.tool.go_on_in(&mut dr, first, b, Some(along));
                // three points asked for in the middle of a chain hold for its next arcs
                dr.three = was.draft.start.is_some() && was.draft.three;
            }
            if !dr.points.is_empty() {
                let mut was = Back { depth, ..was };
                dr.back = std::mem::take(&mut was.draft.back);
                dr.back.push(was);
            }
        } else if !leaves {
            (self.tool.arc, self.tool.spline) = (was.arc, was.spline);
            dr = was.draft;
        }
        *self.ix.draft_mut() = dr;
    }

    /// Each drawn segment keeps the settings its end was placed with.
    fn note_looks(&mut self) {
        let now = self.wall_look();
        let dr = self.ix.draft_mut();
        let n = dr.points.len().saturating_sub(1);
        dr.looks.truncate(n);
        if let Some(l) = now {
            dr.looks.resize(n, l);
        }
    }

    /// Ctrl+Z in a chain of walls: its last segment, also when that is already in the model.
    /// `false` when there is only the first point to give up.
    pub(super) fn undo_chain_part(&mut self) -> bool {
        if self.tool.mode != Mode::Polyline || arch::wall_kind(self).is_none() {
            return false;
        }
        self.drop_side();
        let depth = self.undo.len();
        let cursor = self.tool.cursor;
        let dr = self.ix.draft_mut();
        if dr.points.len() > 1 {
            dr.points.pop();
            dr.looks.truncate(dr.points.len() - 1);
            dr.clear_typed();
            dr.lock_angle = None;
            self.tool.track_in(dr, cursor);
            return true;
        }
        let mut rest = std::mem::take(&mut dr.back);
        let Some(b) = rest.pop().filter(|b| b.depth == depth) else {
            return false;
        };
        self.reset_draft();
        self.undo();
        if self.undo.len() >= depth {
            return true;
        }
        let mut d = b.draft;
        if d.points.len() > 1 {
            d.points.pop();
            d.looks.truncate(d.points.len() - 1);
        }
        d.clear_typed();
        d.lock_angle = None;
        d.back = rest;
        (self.tool.arc, self.tool.spline) = (b.arc, b.spline);
        self.tool.track_in(&mut d, cursor);
        *self.ix.draft_mut() = d;
        true
    }

    /// Straight walls, an arc or a spline from the option bar: the drawn part of the chain stays.
    pub(crate) fn switch_wall_curve(&mut self, spline: bool) {
        self.drop_side();
        let was = self.chain_now();
        let dr = self.ix.draft_mut();
        let out = match spline {
            true => self.tool.toggle_spline_in(dr),
            false => self.tool.toggle_arc_in(dr),
        };
        self.tool.picked = true;
        self.end_part(out, was, self.tool.curtain, false);
    }

    /// The walls drawn so far are built when another level ends their chain.
    pub(crate) fn keep_drawn(&mut self) {
        if let Some(k) = self.drawn_walls() {
            self.reset_draft();
            self.build_kept(k);
        }
    }

    /// The drawn walls of the chain, noted before a command that may start another tool.
    pub(crate) fn drawn_walls(&self) -> Option<Kept> {
        let least = if self.tool.spline { 3 } else { 2 };
        let whole = self.tool.mode == Mode::Polyline
            && arch::wall_kind(self).is_some()
            && !self.tool.arc
            && self.wall_draft().points.len() >= least;
        whole.then(|| Kept { was: self.chain_now(), curtain: self.tool.curtain, revision: self.revision })
    }

    /// Builds the noted walls when the command dropped their draft and changed nothing else.
    pub(crate) fn build_kept(&mut self, k: Kept) {
        if self.revision != k.revision || self.undo.len() != k.was.depth || !self.wall_draft().points.is_empty() {
            return;
        }
        let p = &k.was.draft.points;
        let out = match k.was.spline {
            true => Outcome::Spline(p.clone()),
            false => Outcome::Commit(p.windows(2).map(|w| (w[0], w[1])).collect()),
        };
        self.write_part(out, &k.was.draft.looks, &k.was.draft.pins, k.curtain);
    }
}

/// Last point of the walls an outcome builds and the direction they run on in.
fn end_of(out: &Outcome) -> Option<(V2, V2)> {
    let (a, b, bulge) = match out {
        Outcome::Arc { a, b, bulge } => (*a, *b, *bulge),
        Outcome::Commit(s) => s.last().map(|&(a, b)| (a, b, 0.0))?,
        _ => return None,
    };
    let c = b - a;
    // an arc turns by twice the angle between its chord and its ends, `2 atan(bulge)`
    let ang = c.y.atan2(c.x) + 2.0 * bulge.atan();
    Some((b, ddc_geom::v2(ang.cos(), ang.sin())))
}

#[cfg(test)]
mod tests {
    use crate::editor::{Editor, WallLine};
    use crate::wall_tool::{Event, Key, Mode};
    use ddc_geom::{v2, V2};

    fn editor() -> Editor {
        let mut e = Editor::new_in_memory().unwrap();
        e.set_mode(Mode::Polyline);
        e.tool.grid_on = false;
        e
    }

    fn click(e: &mut Editor, x: f64, y: f64) {
        e.handle(Event::Click(v2(x, y)));
    }

    fn typed(e: &mut Editor, s: &str) {
        s.chars().for_each(|c| e.handle(Event::Char(c)));
        e.handle(Event::Key(Key::Enter));
    }

    fn near(p: V2, x: f64, y: f64) {
        assert!((p - v2(x, y)).len() < 1e-6, "{p:?}, want {x} {y}");
    }

    /// (start, end, height, base, bulge) of every wall, in the order they were built.
    fn walls(e: &Editor) -> Vec<(V2, V2, f64, f64, f64)> {
        let mut w: Vec<_> = e.walls.iter().collect();
        w.sort_by_key(|w| w.id);
        w.iter().map(|w| (w.a, w.b, w.height, w.base_offset, w.bulge)).collect()
    }

    /// Height, type, base and side are changed in the middle of a chain: 4 m of 3 m walls, then
    /// 2 m of a 1.1 m wall on a 0.5 m base that runs from its end to its start.
    #[test]
    fn each_wall_of_a_chain_keeps_what_it_was_drawn_with() {
        let mut e = editor();
        e.wall_line = WallLine::Left;
        let (first, t) = (e.current_type().unwrap().id, e.current_type().unwrap().thickness());
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(3.0, 0.0)));
        typed(&mut e, "4000");
        e.current_type = (0..e.types.len()).find(|&i| e.types[i].id != first).expect("two wall types");
        let (second, t2) = (e.current_type().unwrap().id, e.current_type().unwrap().thickness());
        (e.height, e.wall_base, e.wall_line) = (1.1, 0.5, WallLine::Right);
        e.handle(Event::Char(' '));
        e.handle(Event::Move(v2(4.0, 1.5)));
        typed(&mut e, "2000");
        assert!(e.walls.is_empty() && e.wall_draft().points.len() == 3);
        e.handle(Event::Key(Key::Enter));
        let w = walls(&e);
        assert_eq!(w.len(), 2);
        near(w[0].0, 0.0, 0.0);
        near(w[0].1, 4.0, 0.0);
        assert_eq!((w[0].2, w[0].3), (3.0, 0.0));
        near(w[1].0, 4.0, 2.0);
        near(w[1].1, 4.0, 0.0);
        assert!((w[1].2 - 1.1).abs() < 1e-9 && (w[1].3 - 0.5).abs() < 1e-9, "{w:?}");
        let mut all: Vec<_> = e.walls.iter().collect();
        all.sort_by_key(|w| w.id);
        assert_eq!((all[0].wall_type, all[1].wall_type), (first, second));
        assert!((all[0].offset0.unwrap() + t).abs() < 1e-9 && all[1].offset0.unwrap().abs() < 1e-9, "{t} {t2}");
        e.undo();
        assert!(e.walls.is_empty(), "one chain, one step");
    }

    #[test]
    fn ctrl_z_in_a_chain_takes_back_its_last_wall_only() {
        let mut e = editor();
        for p in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)] {
            click(&mut e, p.0, p.1);
        }
        e.undo();
        assert_eq!(e.wall_draft().points.len(), 2);
        near(e.wall_draft().points[1], 4.0, 0.0);
        click(&mut e, 4.0, 5.0);
        e.handle(Event::Key(Key::Escape));
        let w = walls(&e);
        assert_eq!(w.len(), 2);
        near(w[1].1, 4.0, 5.0);
    }

    /// 4 m to the right, a quarter circle of radius 2 on from it, and the chain closes in a
    /// straight line: the arc leaves along +x from (4, 0) and arrives at (6, 2) along +y.
    #[test]
    fn a_chain_goes_on_through_an_arc_and_closes() {
        let mut e = editor();
        click(&mut e, 0.0, 0.0);
        click(&mut e, 4.0, 0.0);
        e.handle(Event::Key(Key::Arc));
        assert!(e.tool.arc && e.walls.len() == 1, "the straight wall is built");
        near(e.wall_draft().points[0], 4.0, 0.0);
        e.handle(Event::Move(v2(6.0, 2.0)));
        assert!(e.draft_arc().len() > 3, "the next click ends the arc");
        click(&mut e, 6.0, 2.0);
        let w = walls(&e);
        assert_eq!(w.len(), 2);
        let quarter = (std::f64::consts::PI / 8.0).tan();
        assert!((w[1].4 - quarter).abs() < 1e-9, "{}", w[1].4);
        let along = e.wall_draft().tangent.unwrap();
        near(along, 0.0, 1.0);
        e.handle(Event::Char('c'));
        let w = walls(&e);
        assert_eq!(w.len(), 3);
        near(w[2].0, 6.0, 2.0);
        near(w[2].1, 0.0, 0.0);
        assert!(!e.drawing(), "closed");
    }

    /// Radius 2 toward 45 degrees: the chord is 2 * 2 * sin 45 = 2.828 m, so the end is (6, 2).
    #[test]
    fn a_typed_radius_ends_the_smooth_arc_and_t_asks_for_three_points() {
        let mut e = editor();
        click(&mut e, 0.0, 0.0);
        click(&mut e, 4.0, 0.0);
        e.handle(Event::Key(Key::Arc));
        e.handle(Event::Move(v2(5.0, 1.0)));
        typed(&mut e, "2000");
        near(walls(&e)[1].1, 6.0, 2.0);
        e.handle(Event::Char('t'));
        click(&mut e, 5.0, 3.0);
        assert_eq!(e.walls.len(), 2, "a point the arc passes through");
        click(&mut e, 6.0, 4.0);
        let w = walls(&e);
        assert_eq!(w.len(), 3);
        // half a circle about (6, 3) of radius 1, through (5, 3)
        assert!((w[2].4.abs() - 1.0).abs() < 1e-9, "{}", w[2].4);
        near(w[2].1, 6.0, 4.0);
    }

    /// A curve stands on its base and on its line like any other wall.
    #[test]
    fn a_curved_wall_takes_the_base_and_the_location_line() {
        // the executor the app links at its start, for this thread alone
        crate::editor::ops_run::set_thread_exec(Some(std::sync::Arc::new(crate::ops_exec::ModelExec)));
        let mut e = editor();
        (e.wall_line, e.wall_base) = (WallLine::Right, 0.5);
        e.switch_wall_curve(true);
        for p in [(0.0, 0.0), (4.0, 1.0), (8.0, 0.0)] {
            click(&mut e, p.0, p.1);
        }
        e.handle(Event::Key(Key::Enter));
        let all = e.model.spline_walls(None).unwrap();
        assert_eq!(all.len(), 1, "{:?}", e.status);
        assert!((all[0].1.base_offset - 0.5).abs() < 1e-9);
        assert_eq!(all[0].1.offset0, Some(0.0));
    }

    /// Undo steps back through the built parts: the arc, then the straight wall before it.
    #[test]
    fn ctrl_z_steps_back_through_the_built_parts_of_a_chain() {
        let mut e = editor();
        for p in [(0.0, 0.0), (3.0, 0.0), (4.0, 0.0)] {
            click(&mut e, p.0, p.1);
        }
        e.handle(Event::Key(Key::Arc));
        click(&mut e, 6.0, 2.0);
        assert_eq!(e.walls.len(), 3);
        e.undo();
        assert_eq!(e.walls.len(), 2);
        assert!(e.tool.arc, "the arc is drawn anew");
        near(e.wall_draft().points[0], 4.0, 0.0);
        e.undo();
        assert!(e.walls.is_empty() && !e.tool.arc);
        assert_eq!(e.wall_draft().points.len(), 2, "only the last straight wall is taken back");
        near(e.wall_draft().points[1], 3.0, 0.0);
    }

    #[test]
    fn another_level_builds_the_drawn_walls_on_the_level_they_were_drawn_on() {
        let mut e = editor();
        let low = e.level;
        let up = e.model.add_level("Up", 3.0).unwrap();
        e.reload().unwrap();
        for p in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)] {
            click(&mut e, p.0, p.1);
        }
        e.set_level(up);
        assert!(!e.drawing());
        let n = |e: &Editor, l: i64| -> i64 {
            e.model.sql().query_row("SELECT count(*) FROM wall WHERE level=?1", [l], |r| r.get(0)).unwrap()
        };
        assert_eq!((n(&e, low), n(&e, up)), (2, 0));
    }

    #[test]
    fn a_command_that_starts_another_tool_keeps_the_drawn_walls() {
        let mut a = crate::shell::EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        assert!(a.run("arch.wall"));
        for p in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)] {
            click(&mut a.ed, p.0, p.1);
        }
        assert!(a.run("arch.wall_room"));
        assert_eq!(a.ed.walls.len(), 2);
        assert_eq!(a.ed.wall_mode(), Mode::Rect);
    }
}
