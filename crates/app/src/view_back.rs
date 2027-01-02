// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Previous view": back through the places where the person stopped, in a plan, a section, a
//! sheet, a drafting view and 3D. Every view keeps its own trail, so the command goes back in the
//! view in work and never to another one.
use crate::shell::EditorApp;
use crate::view_panes::Src;
use ddc_geom::V2;

pub const CMD: &str = "view.back";
/// Shorter stops are parts of one movement, s.
const REST: f64 = 0.7;
const KEPT: usize = 50;

/// The views left behind, the last one at the end.
#[derive(Clone, Debug)]
pub struct Trail<T> {
    past: Vec<T>,
    /// The view that stands still and since when, s.
    still: Option<(T, f64)>,
    /// When a view was left last, s.
    left: f64,
}

impl<T> Default for Trail<T> {
    fn default() -> Self {
        Trail { past: vec![], still: None, left: 0.0 }
    }
}

impl<T: Copy + PartialEq> Trail<T> {
    /// Each frame, before the view moves: one that stood for a while and is left now is one to
    /// come back to. True: there is something to go back to now, or no more.
    pub fn note(&mut self, at: T, moving: bool, now: f64) -> bool {
        let before = self.any();
        if let Some((was, since)) = self.still.filter(|s| moving || s.0 != at) {
            self.still = None;
            if now - since >= REST && self.past.last() != Some(&was) {
                self.past.push(was);
                self.left = now;
                let over = self.past.len().saturating_sub(KEPT);
                self.past.drain(..over);
            }
        }
        if !moving && self.still.is_none() {
            // back by hand where the last one was: nothing to go back to there
            if self.past.last() == Some(&at) {
                self.past.pop();
            }
            self.still = Some((at, now));
        }
        self.any() != before
    }

    pub fn any(&self) -> bool {
        !self.past.is_empty()
    }

    /// When a view was left last; none without one to go back to.
    pub fn left(&self) -> Option<f64> {
        self.any().then_some(self.left)
    }

    /// The view before `at`; it is taken off the trail.
    pub fn back(&mut self, at: T) -> Option<T> {
        while let Some(to) = self.past.pop() {
            if to != at {
                self.still = None;
                return Some(to);
            }
        }
        None
    }

    /// Every place kept here.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.past.iter_mut().chain(self.still.iter_mut().map(|s| &mut s.0))
    }
}

/// Centre and scale of a 2D view.
pub type Cam = (V2, f64);

/// The trails of the 2D views one canvas shows in turn, by the id of the view.
#[derive(Clone, Debug, Default)]
pub struct Trails(Vec<(i64, Trail<Cam>)>);

impl Trails {
    fn of(&mut self, id: i64) -> &mut Trail<Cam> {
        let i = self.0.iter().position(|t| t.0 == id).unwrap_or_else(|| {
            self.0.push((id, Trail::default()));
            self.0.len() - 1
        });
        &mut self.0[i].1
    }

    /// Each frame, before the camera `at` of view `id` moves. A camera: the back button of the
    /// mouse was pressed over the canvas.
    pub fn frame(&mut self, ui: &egui::Ui, resp: &egui::Response, id: i64, at: Cam) -> Option<Cam> {
        let trail = self.of(id);
        if trail.note(at, false, ui.input(|i| i.time)) {
            ui.ctx().request_repaint();
        }
        resp.clicked_by(egui::PointerButton::Extra1).then(|| trail.back(at)).flatten()
    }

    pub fn back(&mut self, id: i64, at: Cam) -> Option<Cam> {
        self.of(id).back(at)
    }

    /// As [`Trail::left`], for view `id`.
    pub fn left(&self, id: i64) -> Option<f64> {
        self.0.iter().find(|t| t.0 == id)?.1.left()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Plan,
    /// The pane of the section, none for the main view, and its id.
    Section(Option<usize>, i64),
    Sheet,
    Drafting,
    D3,
}

/// The views the command may mean, the one in work first.
fn places(a: &EditorApp) -> Vec<Place> {
    if crate::sheet_view::active().is_some() {
        return vec![Place::Sheet];
    }
    if crate::drafting_view::active().is_some() {
        return vec![Place::Drafting];
    }
    if a.panes.on {
        return match a.panes.active_src() {
            Src::Plan(_) => vec![Place::Plan],
            Src::View(id) => vec![Place::Section(Some(a.panes.active), id)],
            Src::D3(_) => vec![Place::D3],
            Src::Empty => vec![],
        };
    }
    let mut out = vec![];
    if a.view3d {
        out.push(Place::D3);
    } else {
        out.push(a.section.map_or(Place::Plan, |id| Place::Section(None, id)));
        if a.view.nav.late.beside {
            out.push(Place::D3);
        }
    }
    if crate::view_cmds::halves() && !out.contains(&Place::Plan) {
        out.push(Place::Plan);
    }
    out
}

/// The view to go back in: of two side by side the one moved last.
fn place(a: &EditorApp) -> Option<Place> {
    let left = |p: &Place| match *p {
        Place::Plan => a.plan.trails.left(a.ed.level),
        Place::Section(pane, id) => pane.map_or(&a.sview, |i| &a.panes.sviews()[i]).left_at(id),
        Place::Sheet => crate::sheet_view::left_at(),
        Place::Drafting => crate::drafting_view::left_at(),
        Place::D3 => a.view.nav.left_at(),
    };
    let found = places(a).into_iter().filter_map(|p| left(&p).map(|t| (p, t)));
    found.reduce(|a, b| if b.1 > a.1 { b } else { a }).map(|x| x.0)
}

fn h_back(a: &mut EditorApp) {
    match place(a) {
        Some(Place::Plan) => a.plan.back(a.ed.level),
        Some(Place::Section(None, id)) => a.sview.back(id),
        Some(Place::Section(Some(i), id)) => a.panes.sviews_mut()[i].back(id),
        Some(Place::Sheet) => crate::sheet_view::back(),
        Some(Place::Drafting) => crate::drafting_view::back(),
        Some(Place::D3) => a.view.nav.back(&mut a.view.camera),
        None => a.ed.say(crate::status::Severity::Info, crate::tr("off_why.no_view_back", &[])),
    }
}

/// Each frame: the button is grey while there is nothing to go back to.
pub(crate) fn sync(a: &mut EditorApp) {
    if place(a).is_some() {
        a.sh.ribbon.blocked.remove(CMD);
    } else {
        a.sh.ribbon.blocked.insert(CMD.into(), crate::tr("off_why.no_view_back", &[]));
    }
}

/// Another project: its views were other ones.
pub(crate) fn forget(a: &mut EditorApp) {
    a.plan.trails = Trails::default();
    a.sview.forget_trails();
    a.panes.sviews_mut().iter_mut().for_each(|v| v.forget_trails());
    crate::sheet_view::forget_trails();
    crate::drafting_view::forget_trails();
}

pub fn register(a: &mut EditorApp) {
    a.register_command(CMD, h_back);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trail_keeps_the_stops_and_not_the_way() {
        let mut t = Trail::default();
        t.note(1, false, 0.0);
        t.note(1, false, 1.0);
        // one movement over 2 and 3 to 4
        for (at, now) in [(2, 1.1), (3, 1.2), (4, 1.3), (4, 3.0), (5, 3.1), (5, 9.0)] {
            t.note(at, false, now);
        }
        assert!(t.any());
        assert_eq!(t.back(5), Some(4));
        t.note(4, false, 9.1);
        assert_eq!(t.back(4), Some(1));
        t.note(1, false, 9.2);
        assert!(!t.any() && t.back(1).is_none());
    }

    #[test]
    fn going_back_by_hand_leaves_nothing_to_go_back_to() {
        let mut t = Trail::default();
        for (at, now) in [(1, 0.0), (2, 1.0), (1, 1.1)] {
            t.note(at, false, now);
        }
        assert!(!t.any());
    }

    #[test]
    fn a_trail_keeps_the_last_views_only() {
        let mut t = Trail::default();
        for i in 0..200 {
            t.note(i, false, f64::from(i));
        }
        assert_eq!(t.past.len(), KEPT);
        assert_eq!(t.back(199), Some(198));
    }
}
