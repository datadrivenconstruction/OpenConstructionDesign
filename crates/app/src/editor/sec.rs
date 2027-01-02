// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sections and elevations in the editor: model view definitions (`view_def`), the "Section" tool
//! (two clicks for the line; depth and view side are then dragged on the mark's grips), plan mark
//! grips, elevations by compass sides. Each change is one model operation (undo/redo like other commands).

use crate::fault::Said as _;
use super::{Cmd, Editor};
use crate::status::Severity;
use crate::wall_tool::{Event, Key, Mode};
use ddc_geom::{v2, V2};
use ddc_model::{PlanView, SectionSpec, ViewKind};

/// From the end of a section line to the centre of the circle there, screen px.
pub const HEAD_PX: f64 = 16.0;
/// Smallest section depth, m.
pub const MIN_DEPTH: f64 = 0.3;
/// Depth of a new section until its depth grip is dragged, m.
pub const DEFAULT_DEPTH: f64 = 4.0;
/// Offset of compass-side elevations from the model bounds, m.
pub const COMPASS_MARGIN: f64 = 3.0;

/// The "Section" tool: line start and cursor (world coordinates); `flip` (Space) turns the
/// view to the right of the line.
#[derive(Clone, Debug, Default)]
pub struct SectionTool {
    pub a: Option<V2>,
    pub cursor: Option<V2>,
    /// Where the line jogs (Enter): the next leg runs through the next point.
    pub corners: Vec<V2>,
    pub flip: bool,
}

/// A view mark grip on the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    A,
    B,
    Depth,
    Flip,
    /// The circle with the number or letter: the mark as a whole.
    Move,
}

/// Dragging a mark grip: the spec before and the current one.
#[derive(Clone, Debug)]
pub struct ViewDrag {
    pub id: i64,
    pub grip: Grip,
    /// Where it was taken.
    pub from: V2,
    pub before: SectionSpec,
    pub now: SectionSpec,
}

/// View name for the UI: compass-side elevations are in the UI language.
pub fn display_name(s: &SectionSpec) -> String {
    match s.name.as_str() {
        "North" => crate::tr("edit_panels.sec.north", &[]),
        "South" => crate::tr("edit_panels.sec.south", &[]),
        "East" => crate::tr("edit_panels.sec.east", &[]),
        "West" => crate::tr("edit_panels.sec.west", &[]),
        n => n.into(),
    }
}

pub fn ends(s: &SectionSpec) -> (V2, V2) {
    (v2(s.a.0, s.a.1), v2(s.b.0, s.b.1))
}

/// View direction (unit, to the left of a->b).
pub fn look(s: &SectionSpec) -> V2 {
    let (a, b) = ends(s);
    let d = b - a;
    let l = d.len().max(1e-9);
    v2(-d.y / l, d.x / l)
}

/// The grips a mark shows; `px` is meters per pixel (the flip arrow is 18 px behind the line).
/// The plan shows no ends and no depth of an elevation, so it has no grips there.
pub fn grips(s: &SectionSpec, px: f64) -> Vec<(Grip, V2)> {
    let (a, b) = ends(s);
    let n = look(s);
    let m = (a + b) * 0.5;
    let flip = (Grip::Flip, m - n * (18.0 * px));
    match s.kind {
        ViewKind::Section => {
            let out = (b - a) * (HEAD_PX * px / (b - a).len().max(1e-9));
            // a stepped line ends on its last leg
            let end = ddc_model::section_steps::path(s).last().map_or(b, |p| v2(p.0, p.1));
            let heads = [(Grip::Move, a - out), (Grip::Move, end + out)];
            [(Grip::A, a), (Grip::B, b), (Grip::Depth, m + n * s.depth), flip].into_iter().chain(heads).collect()
        }
        ViewKind::Elevation => vec![flip, (Grip::Move, m)],
    }
}

/// A view from line a->b and depth point `c`: the view side is toward `c`, the depth is the distance to the line.
pub fn spec_from(name: &str, a: V2, b: V2, c: Option<V2>) -> Option<SectionSpec> {
    if (b - a).len() < 1e-3 {
        return None;
    }
    let mut s = SectionSpec {
        kind: ViewKind::Section,
        name: name.into(),
        a: (a.x, a.y),
        b: (b.x, b.y),
        depth: DEFAULT_DEPTH,
        far_clip: true,
        steps: vec![],
    };
    if let Some(c) = c {
        let n = look(&s);
        let d = (c - a).x * n.x + (c - a).y * n.y;
        if d < 0.0 {
            s = s.flipped();
        }
        s.depth = d.abs().max(MIN_DEPTH);
    }
    Some(s)
}

/// A section from its line alone, as the tool's second click and the assistant's
/// `create_section` make it: default depth, looking to the left of a->b (`flip`: to the right).
pub fn section_two_points(name: &str, a: V2, b: V2, flip: bool) -> Option<SectionSpec> {
    let s = spec_from(name, a, b, None)?;
    Some(if flip { s.flipped() } else { s })
}

/// The section through `pts`: a straight one for two, else with a jog at every point between.
fn section_points(name: &str, pts: &[V2], flip: bool) -> Option<SectionSpec> {
    if let [a, b] = pts {
        return section_two_points(name, *a, *b, flip);
    }
    let at: Vec<(f64, f64)> = pts.iter().map(|p| (p.x, p.y)).collect();
    let (a, b, steps) = ddc_model::section_steps::through(&at)?;
    let s = SectionSpec { steps, ..spec_from(name, v2(a.0, a.1), v2(b.0, b.1), None)? };
    Some(if flip { s.flipped() } else { s })
}

impl SectionTool {
    /// The points of the line, `end` its last one.
    fn points(&self, end: V2) -> Vec<V2> {
        self.a.into_iter().chain(self.corners.iter().copied()).chain([end]).collect()
    }
}

impl Editor {
    pub fn start_section(&mut self) {
        self.set_mode(Mode::Select);
        self.ix.begin(Box::new(crate::interact::sessions::section::SectionSession::default()));
        self.say(Severity::Info, crate::tr("edit_panels.sec.start", &[]));
    }

    /// The section tool's points while its session runs.
    pub fn section_tool(&self) -> Option<&SectionTool> {
        crate::interact::sessions::section::tool(self)
    }

    pub fn view_spec(&self, id: i64) -> Option<&SectionSpec> {
        self.views.iter().find(|(i, _)| *i == id).map(|(_, s)| s)
    }

    /// The next free default section name ("Section N"), in the interface language.
    pub fn next_section_name(&self) -> String {
        let word = crate::tr_lang(crate::ui_lang_now(), "edit_panels.sv.section", &[]);
        (1..)
            .map(|k| format!("{word} {k}"))
            .find(|n| !self.views.iter().any(|(_, s)| &s.name == n))
            .expect("free name")
    }

    /// Draft of the "Section" tool for the plan.
    pub fn section_preview(&self) -> Option<SectionSpec> {
        self.section_spec(self.section_tool()?)
    }

    /// The view the section tool `t` would add now: the line to the cursor.
    pub fn section_spec(&self, t: &SectionTool) -> Option<SectionSpec> {
        t.a?;
        section_points(&self.next_section_name(), &t.points(t.cursor?), t.flip)
    }

    fn snap_pt(&self, p: V2) -> V2 {
        let g = self.tool.grid.max(1e-3);
        v2((p.x / g).round() * g, (p.y / g).round() * g)
    }

    /// Input of the "Section" tool (its session keeps `t`); false when the tool ends: Esc
    /// before the first point, or the second point, which adds the view.
    pub(crate) fn handle_section(&mut self, t: &mut SectionTool, e: Event) -> bool {
        match e {
            Event::Move(p) => t.cursor = Some(self.snap_pt(p)),
            Event::Click(p) => {
                let p = self.snap_pt(p);
                match t.a {
                    None => {
                        t.a = Some(p);
                        self.say(Severity::Info, crate::tr("edit_panels.sec.end", &[]));
                    }
                    Some(_) => {
                        let Some(s) = section_points(&self.next_section_name(), &t.points(p), t.flip)
                        else {
                            return true;
                        };
                        *t = SectionTool::default();
                        // the grips of the new mark take depth and side: the tool ends
                        self.add_view_said(&s, "edit_panels.sec.added_grips");
                        return false;
                    }
                }
            }
            Event::Char(' ') => t.flip = !t.flip,
            Event::Key(Key::Escape) => match t.a {
                Some(_) => *t = SectionTool::default(),
                None => return false,
            },
            Event::Key(Key::Enter) => {
                let next = t.a.and(t.cursor).map(|c| t.points(c));
                // a corner the line cannot run through forward is not taken
                if let Some(p) = next.filter(|p| section_points("", p, false).is_some()) {
                    t.corners = p[1..].to_vec();
                }
            }
            Event::Key(Key::Backspace) => {
                if t.corners.pop().is_none() {
                    t.a = None;
                }
            }
            _ => {}
        }
        true
    }

    /// Mark grip under `p`: every mark answers, selected or not.
    pub(crate) fn view_grip_at(&self, p: V2) -> Option<(i64, Grip)> {
        let r = self.tool.radius;
        self.views
            .iter()
            .filter(|(_, s)| self.mark_visible(s))
            .flat_map(|(id, s)| grips(s, r / 12.0).into_iter().map(move |(g, q)| (*id, g, (q - p).len())))
            .filter(|x| x.2 <= r)
            .min_by(|x, y| x.2.total_cmp(&y.2))
            .map(|x| (x.0, x.1))
    }

    /// The view whose mark has its circle at `p`.
    pub fn view_head_at(&self, p: V2) -> Option<i64> {
        self.view_grip_at(p).filter(|g| g.1 == Grip::Move).map(|g| g.0)
    }

    /// Mark grips in select mode: dragging ends and depth, a click on the arrow flips.
    /// Returns true if the event was consumed.
    pub(crate) fn handle_view_grips(&mut self, e: Event) -> bool {
        match e {
            Event::Press(p) => {
                let Some((id, g)) = self.view_grip_at(p).filter(|h| h.1 != Grip::Flip) else {
                    return false;
                };
                let s = self.view_spec(id).cloned().expect("view");
                self.vdrag = Some(ViewDrag {
                    id,
                    grip: g,
                    from: p,
                    before: s.clone(),
                    now: s,
                });
                true
            }
            Event::Move(p) => {
                // the way of a whole mark is a round one, wherever its circle was taken
                let by = self.vdrag.as_ref().map_or(v2(0.0, 0.0), |d| self.snap_pt(p - d.from));
                let p = self.snap_pt(p);
                let Some(d) = &mut self.vdrag else {
                    return false;
                };
                let s = &d.before;
                let (a, b) = ends(s);
                let next = match d.grip {
                    Grip::A => (p - b).len() > 1e-3,
                    Grip::B => (p - a).len() > 1e-3,
                    _ => true,
                };
                if next {
                    let mut n = s.clone();
                    match d.grip {
                        // a stepped line that would turn back keeps its last good shape
                        Grip::A => n = s.with_start((p.x, p.y)).unwrap_or_else(|| d.now.clone()),
                        Grip::B => n.b = (p.x, p.y),
                        Grip::Depth => {
                            let nn = look(s);
                            n.depth = ((p - a).x * nn.x + (p - a).y * nn.y).max(MIN_DEPTH);
                            // a view without an end gets one where the handle is put
                            n.far_clip = true;
                        }
                        Grip::Move => (n.a, n.b) = ((a.x + by.x, a.y + by.y), (b.x + by.x, b.y + by.y)),
                        Grip::Flip => {}
                    }
                    d.now = n;
                }
                true
            }
            Event::Release(_) => {
                let Some(d) = self.vdrag.take() else {
                    return false;
                };
                if d.now != d.before {
                    self.edit_view(d.id, &d.now);
                }
                true
            }
            Event::Click(p) => match self.view_grip_at(p) {
                Some((id, Grip::Flip)) => {
                    let s = self.view_spec(id).cloned().expect("view").flipped();
                    self.edit_view(id, &s);
                    self.say(Severity::Info, crate::tr("edit_panels.sec.flipped", &[]));
                    true
                }
                Some(_) => true,
                None => false,
            },
            _ => false,
        }
    }

    /// Whether the mark is shown on the plan: sections always, elevations too (they follow the bounds).
    pub fn mark_visible(&self, _s: &SectionSpec) -> bool {
        true
    }

    /// View spec accounting for a drag in progress (for the plan mark).
    pub fn live_view(&self, id: i64) -> Option<&SectionSpec> {
        match &self.vdrag {
            Some(d) if d.id == id => Some(&d.now),
            _ => self.view_spec(id),
        }
    }

    pub fn add_view(&mut self, s: &SectionSpec) -> Option<i64> {
        self.add_view_said(s, "edit_panels.sec.added")
    }

    /// As [`Editor::add_view`], with the status line `key` (`{name}`) on success.
    pub fn add_view_said(&mut self, s: &SectionSpec, key: &str) -> Option<i64> {
        match self
            .model
            .add_view_def(s)
            .and_then(|id| self.reload().map(|_| id))
        {
            Ok(id) => {
                self.say(Severity::Info, crate::tr(key, &[("name", display_name(s).as_str())]));
                self.push(Cmd::AddView(s.clone(), id));
                Some(id)
            }
            Err(e) => {
                self.say(Severity::Error, crate::tr("edit_panels.sec.add_fail", &[("e", e.in_words().as_str())]));
                None
            }
        }
    }

    pub fn edit_view(&mut self, id: i64, s: &SectionSpec) {
        match self
            .model
            .update_view_def(id, s)
            .and_then(|_| self.reload())
        {
            Ok(()) => self.push(Cmd::EditView(id, s.clone())),
            Err(e) => self.say(Severity::Error, crate::tr("edit_panels.sec.edit_fail", &[("e", e.in_words().as_str())])),
        }
    }

    pub fn delete_view(&mut self, id: i64) {
        match self.model.delete_view_def(id).and_then(|_| self.reload()) {
            Ok(()) => {
                self.say(Severity::Info, crate::tr("edit_panels.sec.deleted", &[]));
                self.push(Cmd::DeleteView(id));
            }
            Err(e) => self.say(Severity::Error, crate::tr("edit_panels.sec.del_fail", &[("e", e.in_words().as_str())])),
        }
    }

    /// "Compass-side elevations": the missing ones of four; returns the number of new ones.
    pub fn add_compass(&mut self) -> usize {
        match self
            .model
            .add_compass_elevations(COMPASS_MARGIN)
            .and_then(|ids| self.reload().map(|_| ids))
        {
            Ok(ids) if ids.is_empty() => {
                self.say(Severity::Info, if self.walls.is_empty() {
                    crate::tr("edit_panels.sec.compass_empty", &[])
                } else {
                    crate::tr("edit_panels.sec.compass_exist", &[])
                });
                0
            }
            Ok(ids) => {
                let n = ids.len();
                self.say(Severity::Info, crate::tr("edit_panels.sec.compass_added", &[("n", n.to_string().as_str())]));
                self.push(Cmd::Compass(ids));
                n
            }
            Err(e) => {
                self.say(Severity::Error, crate::tr("edit_panels.sec.compass_fail", &[("e", e.in_words().as_str())]));
                0
            }
        }
    }

    /// Drawing of a view (sections, projections, levels, axes, dimensions) in (s, z) coordinates.
    pub fn draw_view(&self, id: i64) -> Option<PlanView> {
        let s = self.view_spec(id)?;
        self.model.section_view(s, &[]).ok()
    }

    /// Replay of view commands; None means the command is not from here.
    pub(super) fn sec_redo(&mut self, c: &Cmd) -> Option<Result<Cmd, ddc_model::Error>> {
        Some(match c {
            Cmd::AddView(s, old) => self
                .model
                .add_view_def(s)
                .and_then(|id| self.reload().map(|_| id))
                .map(|new| {
                    for cmd in &mut self.redo {
                        if let Cmd::EditView(id, _) | Cmd::DeleteView(id) = cmd {
                            if id == old {
                                *id = new;
                            }
                        }
                    }
                    Cmd::AddView(s.clone(), new)
                }),
            Cmd::EditView(id, s) => self
                .model
                .update_view_def(*id, s)
                .and_then(|_| self.reload())
                .map(|_| Cmd::EditView(*id, s.clone())),
            Cmd::DeleteView(id) => self
                .model
                .delete_view_def(*id)
                .and_then(|_| self.reload())
                .map(|_| Cmd::DeleteView(*id)),
            Cmd::Compass(old) => self
                .model
                .add_compass_elevations(COMPASS_MARGIN)
                .and_then(|ids| self.reload().map(|_| ids))
                .map(|new| {
                    for cmd in &mut self.redo {
                        if let Cmd::EditView(id, _) | Cmd::DeleteView(id) = cmd {
                            if let Some(k) = old.iter().position(|o| o == id) {
                                *id = new.get(k).copied().unwrap_or(*id);
                            }
                        }
                    }
                    Cmd::Compass(new)
                }),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(e: &mut Editor) {
        e.set_mode(Mode::Rect);
        e.handle(Event::Move(v2(0.0, 0.0)));
        e.handle(Event::Press(v2(0.0, 0.0)));
        e.handle(Event::Move(v2(6.0, 4.0)));
        e.handle(Event::Release(v2(6.0, 4.0)));
        e.set_mode(Mode::Select);
    }

    #[test]
    fn a_new_section_is_named_in_the_interface_language() {
        use ddc_ui::i18n::Lang;
        for (l, first, second) in [(Lang::En, "Section 1", "Section 2"), (Lang::De, "Schnitt 1", "Schnitt 2")] {
            let mut e = Editor::new_in_memory_in(l).unwrap();
            e.tool.grid = 0.1;
            crate::with_test_locale(l, || {
                e.start_section();
                e.handle(Event::Click(v2(3.0, -1.0)));
                e.handle(Event::Click(v2(3.0, 5.0)));
                e.handle(Event::Move(v2(5.0, 2.0)));
                e.handle(Event::Click(v2(5.0, 2.0)));
            });
            assert_eq!(e.views.len(), 1);
            assert_eq!(e.views[0].1.name, first);
            assert_eq!(crate::with_test_locale(l, || e.next_section_name()), second);
            // a stored name of another language is only another name
            assert_eq!(crate::with_test_locale(Lang::Fr, || e.next_section_name()), "Coupe 1");
        }
    }

    #[test]
    fn dragging_the_first_end_of_a_stepped_section_leaves_its_jog_in_place() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.tool.radius = 0.15;
        let s = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (-1.0, 1.0), b: (7.0, 1.0), depth: 4.0, far_clip: false, steps: vec![(4.0, 2.0)] };
        let id = e.add_view(&s).unwrap();
        e.handle(Event::Press(v2(-1.0, 1.0)));
        e.handle(Event::Move(v2(-3.0, 1.0)));
        e.handle(Event::Release(v2(-3.0, 1.0)));
        let now = e.view_spec(id).unwrap();
        assert_eq!(now.a, (-3.0, 1.0));
        assert!((now.steps[0].0 - 6.0).abs() < 1e-9 && now.steps[0].1 == 2.0, "the jog is at x = 3 still: {:?}", now.steps);
    }

    /// UX review G2: the second click adds the section and ends the tool; Space before it turns
    /// the view; depth is then a grip; one undo step takes the view away.
    #[test]
    fn section_tool_two_clicks_then_grips_and_undo_redo() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.tool.radius = 0.15;
        e.start_section();
        e.handle(Event::Click(v2(3.0, -1.0)));
        assert!(e.views.is_empty(), "one point makes no view");
        e.handle(Event::Move(v2(3.0, 5.0)));
        let p = e.section_preview().unwrap();
        assert_eq!((p.a, p.b), ((3.0, -1.0), (3.0, 5.0)), "the draft follows the cursor");
        // Space: the view looks east (to the right of the line drawn north)
        e.handle(Event::Char(' '));
        assert_eq!(e.section_preview().unwrap().a, (3.0, 5.0));
        let undo = e.undo_len();
        e.handle(Event::Click(v2(3.0, 5.0)));
        assert_eq!(e.views.len(), 1, "the second click adds the view");
        assert!(e.section_tool().is_none(), "the tool ends with the view");
        assert_eq!(e.undo_len(), undo + 1, "one undo step");
        let id = e.views[0].0;
        let s = e.view_spec(id).unwrap().clone();
        assert_eq!(s.name, crate::app2_fx::fx("sec_name1"));
        assert!(look(&s).x > 0.99, "looks east: {:?}", look(&s));
        assert!((s.depth - DEFAULT_DEPTH).abs() < 1e-9);
        let pv = e.draw_view(id).unwrap();
        assert!(pv.count(|p| matches!(p, ddc_model::ViewPrim::SectionCut { .. })) >= 2);
        assert!(pv.count(|p| matches!(p, ddc_model::ViewPrim::Level { .. })) >= 1);
        // the depth grip: dragged to x = 5 the view sees 2 m deep
        let g = grips(&s, e.tool.radius / 12.0);
        e.handle(Event::Press(g[2].1));
        e.handle(Event::Move(v2(5.0, 2.0)));
        e.handle(Event::Release(v2(5.0, 2.0)));
        assert!((e.view_spec(id).unwrap().depth - 2.0).abs() < 1e-9);
        e.undo();
        e.undo();
        assert!(e.views.is_empty());
        e.redo();
        assert_eq!(e.views.len(), 1);
    }

    /// Enter puts a jog at the cursor: the next leg runs through the next point, and line and jog
    /// are one undo step.
    #[test]
    fn section_tool_enter_steps_the_line() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.start_section();
        e.handle(Event::Click(v2(0.0, 1.0)));
        e.handle(Event::Move(v2(2.0, 1.0)));
        e.handle(Event::Key(Key::Enter));
        e.handle(Event::Move(v2(1.0, 2.0)));
        e.handle(Event::Key(Key::Enter));
        assert_eq!(e.section_tool().map(|t| t.corners.len()), Some(1), "a point behind the corner is not taken");
        e.handle(Event::Move(v2(5.0, 2.0)));
        assert_eq!(e.section_preview().unwrap().steps, [(2.0, 1.0)]);
        let undo = e.undo_len();
        e.handle(Event::Click(v2(5.0, 2.0)));
        let id = e.views[0].0;
        let s = e.view_spec(id).unwrap().clone();
        assert_eq!((s.a, s.b, s.steps.as_slice()), ((0.0, 1.0), (5.0, 1.0), &[(2.0, 1.0)][..]));
        assert_eq!(e.undo_len(), undo + 1);
        e.undo();
        assert!(e.views.is_empty());
        e.redo();
        assert_eq!(e.views[0].1.steps, [(2.0, 1.0)]);
    }

    /// Esc after the first point drops it and keeps the tool; Esc again ends it; a second
    /// click on the first point adds nothing.
    #[test]
    fn section_tool_esc_steps_back_and_a_zero_line_waits() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.start_section();
        e.handle(Event::Click(v2(1.0, 1.0)));
        e.handle(Event::Click(v2(1.0, 1.0)));
        assert!(e.views.is_empty() && e.section_tool().is_some_and(|t| t.a.is_some()));
        e.handle(Event::Key(Key::Escape));
        assert!(e.section_tool().is_some_and(|t| t.a.is_none()), "Esc drops the point");
        e.handle(Event::Key(Key::Escape));
        assert!(e.section_tool().is_none(), "the second Esc ends the tool");
        assert!(e.views.is_empty());
    }

    #[test]
    fn grips_drag_depth_and_flip_click() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.tool.radius = 0.15;
        let s = spec_from("Section 1", v2(3.0, -1.0), v2(3.0, 5.0), Some(v2(1.0, 2.0))).unwrap();
        let id = e.add_view(&s).unwrap();
        let g = grips(&s, e.tool.radius / 12.0);
        e.handle(Event::Press(g[2].1));
        e.handle(Event::Move(v2(0.0, 2.0)));
        e.handle(Event::Release(v2(0.0, 2.0)));
        assert!((e.view_spec(id).unwrap().depth - 3.0).abs() < 1e-9);
        let g = grips(e.view_spec(id).unwrap(), e.tool.radius / 12.0);
        e.handle(Event::Click(g[3].1));
        assert_eq!(e.view_spec(id).unwrap().a, (3.0, 5.0));
        e.undo();
        assert_eq!(e.view_spec(id).unwrap().a, (3.0, -1.0));
    }

    #[test]
    fn a_mark_moves_as_a_whole_by_its_circle() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.tool.radius = 0.15;
        let s = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (-1.0, 1.0), b: (7.0, 1.0), depth: 4.0, far_clip: true, steps: vec![(4.0, 2.0)] };
        let el = SectionSpec { kind: ViewKind::Elevation, ..spec_from("E", v2(0.0, -3.0), v2(6.0, -3.0), None).unwrap() };
        // the circles stand 16 px of 0.0125 m off the ends, the last one on the plane of the last leg
        for (s, at) in [(&s, v2(-1.2, 1.0)), (&s, v2(7.2, 3.0)), (&el, v2(3.0, -3.0))] {
            let id = e.add_view(s).unwrap();
            let undo = e.undo_len();
            e.handle(Event::Press(at));
            e.handle(Event::Release(at));
            assert_eq!((e.view_spec(id), e.undo_len()), (Some(s), undo), "a click moves nothing");
            let to = at + v2(0.52, 1.98);
            e.handle(Event::Press(at));
            e.handle(Event::Move(to));
            e.handle(Event::Release(to));
            let now = e.view_spec(id).unwrap();
            for (p, q) in [(now.a, s.a), (now.b, s.b)] {
                assert!((p.0 - q.0 - 0.5).abs() < 1e-9 && (p.1 - q.1 - 2.0).abs() < 1e-9, "{at:?}: {now:?}");
            }
            assert_eq!((&now.steps, now.depth, e.undo_len()), (&s.steps, s.depth, undo + 1));
            e.undo();
            assert_eq!(e.view_spec(id), Some(s));
            e.delete_view(id);
        }
    }

    #[test]
    fn a_dragged_depth_ends_the_view_there() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.tool.radius = 0.15;
        let s = SectionSpec { far_clip: false, ..spec_from("S", v2(3.0, -1.0), v2(3.0, 5.0), Some(v2(1.0, 2.0))).unwrap() };
        let id = e.add_view(&s).unwrap();
        e.handle(Event::Press(v2(1.0, 2.0)));
        e.handle(Event::Move(v2(2.0, 2.0)));
        e.handle(Event::Release(v2(2.0, 2.0)));
        let now = e.view_spec(id).unwrap();
        assert!(now.far_clip && (now.depth - 1.0).abs() < 1e-9, "{now:?}");
    }

    /// The ends and the depth of an elevation have no handle on the plan, so a press there is not
    /// for its mark.
    #[test]
    fn an_elevation_takes_no_press_where_it_shows_nothing() {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        e.tool.grid = 0.1;
        e.tool.radius = 0.15;
        let s = SectionSpec { kind: ViewKind::Elevation, ..spec_from("E", v2(0.0, -3.0), v2(6.0, -3.0), None).unwrap() };
        let id = e.add_view(&s).unwrap();
        for p in [v2(0.0, -3.0), v2(6.0, -3.0), v2(3.0, -3.0) + look(&s) * 0.3] {
            assert_eq!(e.view_grip_at(p), None, "{p:?}");
            e.handle(Event::Press(p));
            e.handle(Event::Move(p + v2(1.0, 1.0)));
            e.handle(Event::Release(p + v2(1.0, 1.0)));
            assert_eq!(e.view_spec(id), Some(&s));
        }
        assert!(e.view_grip_at(v2(3.0, -3.0) - look(&s) * 0.225).is_some(), "the arrow that turns it");
    }

    #[test]
    fn compass_elevations_once() {
        let mut e = Editor::new_in_memory().unwrap();
        assert_eq!(e.add_compass(), 0);
        room(&mut e);
        assert_eq!(e.add_compass(), 4);
        assert_eq!(e.add_compass(), 0);
        let names: Vec<String> = e.views.iter().map(|(_, s)| display_name(s)).collect();
        assert!(names.contains(&crate::tr("edit_panels.sec.south", &[])));
        e.undo();
        assert!(e.views.is_empty());
    }
}
