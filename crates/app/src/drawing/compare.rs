// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two versions of an underlay side by side: what is new, gone or moved, in colour on the plan,
//! with counts and a jump from one place to the next.

use std::collections::{BTreeMap, HashSet};
use std::f64::consts::PI;
use std::sync::Arc;

use ddc_geom::{v2, V2};
use ddc_io::drawing_model::Underlay;
use ddc_ui::widgets::{self, Button};
use egui::{self, Painter, Pos2, Rect, RichText, Stroke};

use super::same::{at, count, layer, Index, Kind, P};
use super::{arc_pts, text_quad, Drawings};
use crate::jobs::{Job, Poll, Progress, CANCELLED};
use crate::overlay::Palette;

/// A piece of the same form this near (m) is the same one moved; farther ones are two.
const MOVE: f64 = 5.0;
/// Changes this near (m) to each other are one stop of the jump.
const SPOT: f64 = 4.0;
/// Segments painted in a frame: more than the screen can tell apart.
const PAINT_MAX: usize = 40_000;
const DROP_W: f32 = 200.0;

/// Outlines of polylines repeat their lines, so they are not compared on their own.
const KINDS: [Kind; 4] = [Kind::Line, Kind::Arc, Kind::Text, Kind::Fill];

const NEW: usize = 0;
const GONE: usize = 1;
const MOVED: usize = 2;

#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// New, gone and moved pieces.
    pub count: [usize; 3],
    segs: [Vec<(V2, V2)>; 3],
    /// Places with changes, from the top down.
    pub spots: Vec<(V2, V2)>,
}

/// Drawing id and edit generation, and those of the other drawing if it is one of the list.
type Of = (u64, u64, Option<(u64, u64)>);

#[derive(Default)]
pub struct CmpUi {
    /// Chosen in the list: 0 is the first entry.
    with: usize,
    job: Option<(Of, Job<Found>)>,
    out: Option<(Of, Found)>,
    at: Option<usize>,
}

/// What two pieces that are one moved have in common.
type Form = (u8, String, [i64; 3]);

fn form(u: &Underlay, k: Kind, i: usize) -> Form {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let mrad = |v: f64| (v * 1000.0).round() as i64;
    let mut text = layer(u, k, i).to_string();
    let n = match k {
        Kind::Line => {
            let l = &u.lines[i];
            let (x, y) = (mm(l.b.0 - l.a.0), mm(l.b.1 - l.a.1));
            // drawn from either end
            if (x, y) < (0, 0) { [-x, -y, 0] } else { [x, y, 0] }
        }
        Kind::Arc => {
            let a = &u.arcs[i];
            let sweep = a.a1 - a.a0;
            let from = if sweep >= 2.0 * PI - 1e-4 { 0.0 } else { a.a0.rem_euclid(2.0 * PI) };
            [mm(a.r), mrad(sweep), mrad(from) % 6283]
        }
        Kind::Text => {
            let t = &u.texts[i];
            text.push('\n');
            text += &t.text;
            [mm(t.height), 0, 0]
        }
        Kind::Ring => [u.closed[i].pts.len() as i64, 0, 0],
        Kind::Fill => {
            let f = &u.fills[i];
            let l = f.loops.first().map_or(&[][..], |l| l.as_slice());
            let (p, q) = (l.first().copied().unwrap_or_default(), l.get(l.len() / 2).copied().unwrap_or_default());
            text.push('\n');
            text += &f.pattern;
            [l.len() as i64, mm(q.0 - p.0), mm(q.1 - p.1)]
        }
    };
    (k as u8, text, n)
}

fn draw(u: &Underlay, k: Kind, i: usize, out: &mut Vec<(V2, V2)>) {
    let v = |p: &P| v2(p.0, p.1);
    let ring = |p: &[P], out: &mut Vec<(V2, V2)>| {
        out.extend((0..p.len()).map(|i| (v(&p[i]), v(&p[(i + 1) % p.len()]))));
    };
    match k {
        Kind::Line => out.push((v(&u.lines[i].a), v(&u.lines[i].b))),
        Kind::Arc => {
            let a = &u.arcs[i];
            let n = ((a.a1 - a.a0) / (PI / 16.0)).ceil().clamp(1.0, 64.0) as usize;
            out.extend(arc_pts(a.c, a.r, a.a0, a.a1, n).windows(2).map(|w| (w[0], w[1])));
        }
        Kind::Text => ring(&text_quad(&u.texts[i]), out),
        Kind::Ring => ring(&u.closed[i].pts, out),
        Kind::Fill => u.fills[i].loops.iter().for_each(|l| ring(l, out)),
    }
}

fn far(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Pairs of `old` and `new` indices that are one piece moved, the nearest first.
fn pair_up(u: &Underlay, v: &Underlay, k: Kind, old: &[usize], new: &[usize]) -> Vec<(usize, usize)> {
    let mut used = vec![false; new.len()];
    let mut out = vec![];
    if old.len().saturating_mul(new.len()) <= 1 << 16 {
        let mut all: Vec<(f64, usize, usize)> = (0..old.len())
            .flat_map(|i| (0..new.len()).map(move |j| (i, j)))
            .map(|(i, j)| (far(at(u, k, old[i]), at(v, k, new[j])), i, j))
            .filter(|x| x.0 <= MOVE)
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut done = vec![false; old.len()];
        for (_, i, j) in all {
            if !done[i] && !used[j] {
                (done[i], used[j]) = (true, true);
                out.push((old[i], new[j]));
            }
        }
        return out;
    }
    // thousands alike: each takes the nearest of those that follow in the file
    let mut from = 0;
    for &i in old {
        while from < new.len() && used[from] {
            from += 1;
        }
        let p = at(u, k, i);
        let near = (from..new.len().min(from + 256))
            .filter(|&j| !used[j])
            .map(|j| (far(p, at(v, k, new[j])), j))
            .filter(|x| x.0 <= MOVE)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, j)) = near {
            used[j] = true;
            out.push((i, new[j]));
        }
    }
    out
}

/// How `new` differs from `old`, both in model metres.
pub fn find(old: &Underlay, new: &Underlay, c: &Progress) -> Result<Found, String> {
    let all = |u: &Underlay| KINDS.iter().map(|&k| count(u, k)).sum::<usize>() as u64;
    c.phase("job.stage.prepare", 0.0, 1.0);
    c.set_total(2 * all(old) + all(new));
    let mut done = 0u64;
    let mut step = |n: u64| {
        done += n;
        c.set(done);
        if c.is_cancelled() { Err(CANCELLED.to_string()) } else { Ok(()) }
    };
    let mut ix = Index::empty();
    for k in KINDS {
        for i in 0..count(new, k) {
            if i % 4096 == 0 {
                step(0)?;
            }
            ix.put(k, at(new, k, i), i);
        }
        step(count(new, k) as u64)?;
    }
    let mut forms: BTreeMap<Form, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for k in KINDS {
        for i in 0..count(old, k) {
            if i % 1024 == 0 {
                step(if i > 0 { 1024 } else { 0 })?;
            }
            if ix.take_same(new, k, old, i, false).is_none() {
                forms.entry(form(old, k, i)).or_default().0.push(i);
            }
        }
        step((count(old, k) % 1024) as u64)?;
    }
    for (k, j) in ix.rest() {
        forms.entry(form(new, k, j)).or_default().1.push(j);
    }
    let mut f = Found::default();
    let mut boxes: Vec<(V2, V2)> = vec![];
    let mut add = |f: &mut Found, what: usize, segs: Vec<(V2, V2)>| {
        let (mut lo, mut hi) = (v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN));
        for p in segs.iter().flat_map(|s| [s.0, s.1]) {
            lo = v2(lo.x.min(p.x), lo.y.min(p.y));
            hi = v2(hi.x.max(p.x), hi.y.max(p.y));
        }
        f.count[what] += 1;
        if lo.x.is_finite() && hi.x.is_finite() && lo.x <= hi.x {
            boxes.push((lo, hi));
        }
        f.segs[what].extend(segs);
    };
    for ((code, ..), (gone, come)) in forms {
        step(0)?;
        let k = Kind::ALL[code as usize];
        let pairs = pair_up(old, new, k, &gone, &come);
        let went: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
        let came: HashSet<usize> = pairs.iter().map(|p| p.1).collect();
        for (i, j) in pairs {
            let mut segs = vec![];
            draw(new, k, j, &mut segs);
            let (p, q) = (at(old, k, i), at(new, k, j));
            segs.push((v2(p.0, p.1), v2(q.0, q.1)));
            add(&mut f, MOVED, segs);
        }
        for (u, list, moved, what) in [(old, &gone, &went, GONE), (new, &come, &came, NEW)] {
            for &i in list.iter().filter(|i| !moved.contains(i)) {
                let mut segs = vec![];
                draw(u, k, i, &mut segs);
                add(&mut f, what, segs);
            }
        }
    }
    f.spots = spots(boxes);
    c.finish();
    Ok(f)
}

/// A thing drawn longer or shorter is one change, upright ones too: old and new share a corner
/// of their boxes, one lies in the other and is at least half as long. The longer box stands for
/// both; a small change inside a large one keeps its own stop.
fn redrawn_as_one(mut boxes: Vec<(V2, V2)>) -> Vec<(V2, V2)> {
    let size = |x: (V2, V2)| (x.1.x - x.0.x).max(x.1.y - x.0.y);
    let within = |a: (V2, V2), b: (V2, V2)| {
        a.0.x >= b.0.x - 1e-3 && a.0.y >= b.0.y - 1e-3 && a.1.x <= b.1.x + 1e-3 && a.1.y <= b.1.y + 1e-3
    };
    let corner = |end: u8, p: V2| (end, (p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64);
    boxes.sort_by(|a, b| size(*b).total_cmp(&size(*a)));
    let mut at: std::collections::HashMap<(u8, i64, i64), Vec<usize>> = Default::default();
    let mut out: Vec<(V2, V2)> = vec![];
    for b in boxes {
        let corners = [corner(0, b.0), corner(1, b.1)];
        let mut near = corners.iter().filter_map(|k| at.get(k)).flatten();
        if !near.any(|&i| within(b, out[i]) && 2.0 * size(b) >= size(out[i])) {
            for k in corners {
                at.entry(k).or_default().push(out.len());
            }
            out.push(b);
        }
    }
    out
}

/// Boxes of changes near each other as one, in rows from the top down.
fn spots(boxes: Vec<(V2, V2)>) -> Vec<(V2, V2)> {
    let mut boxes = redrawn_as_one(boxes);
    let mid = |b: &(V2, V2)| (b.0 + b.1) * 0.5;
    let row = |b: &(V2, V2)| (-mid(b).y / SPOT).floor();
    boxes.sort_by(|a, b| row(a).total_cmp(&row(b)).then(mid(a).x.total_cmp(&mid(b).x)));
    let mut out: Vec<(V2, V2)> = vec![];
    let mut last: Option<(f64, f64)> = None;
    for b in boxes {
        let (r, x) = (row(&b), mid(&b).x);
        match (last, out.last_mut()) {
            (Some((r0, x0)), Some(o)) if r0 == r && x - x0 <= SPOT => {
                o.0 = v2(o.0.x.min(b.0.x), o.0.y.min(b.0.y));
                o.1 = v2(o.1.x.max(b.1.x), o.1.y.max(b.1.y));
            }
            _ => {
                out.push(b);
                last = Some((r, x));
            }
        }
    }
    out
}

impl Drawings {
    fn compare_of(&self, other: Option<u64>) -> Option<Of> {
        let gen = |id: u64| self.list.iter().find(|d| d.id == id).map(|d| (id, d.gen));
        let (id, g) = gen(self.list.get(self.sel)?.id)?;
        match other {
            Some(o) => Some((id, g, Some(gen(o)?))),
            None => Some((id, g, None)),
        }
    }

    /// Compares the chosen drawing with drawing `other`, or with the version it replaced.
    pub fn compare_start(&mut self, other: Option<u64>) {
        self.compare_end();
        let (Some(of), Some(d)) = (self.compare_of(other), self.list.get(self.sel)) else {
            return;
        };
        let new = d.u.clone();
        let (unit, offset, rot) = (d.unit, d.offset, d.rot);
        let old = match other {
            Some(o) => match self.list.iter().find(|d| d.id == o) {
                Some(d) => Ok(d.u.clone()),
                None => return,
            },
            None => match &d.kept.prev {
                Some(p) => Err(p.clone()),
                None => return,
            },
        };
        let job = Job::spawn("dwg_edit.cmp_run", move |c: &Arc<Progress>| {
            let old = old.unwrap_or_else(|p| p.placed_at(unit, offset, rot));
            find(&old, &new, c)
        });
        self.cmp.job = Some((of, job));
    }

    pub fn compare_end(&mut self) {
        if let Some((_, j)) = self.cmp.job.take() {
            j.cancel();
        }
        (self.cmp.out, self.cmp.at) = (None, None);
    }

    /// Takes a finished comparison; one of drawings changed meanwhile is dropped.
    fn compare_poll(&mut self) -> Option<String> {
        let old = |ds: &Self, of: &Of| ds.compare_of(of.2.map(|o| o.0)) != Some(*of);
        if self.cmp.out.as_ref().is_some_and(|o| old(self, &o.0)) {
            self.compare_end();
        }
        let (of, mut job) = self.cmp.job.take()?;
        if old(self, &of) {
            job.cancel();
            return None;
        }
        match job.poll() {
            Poll::Running => self.cmp.job = Some((of, job)),
            Poll::Done(f) => self.cmp.out = Some((of, f)),
            Poll::Failed(e) => return Some(e),
            Poll::Cancelled => return Some(crate::tr("job.cancelled", &[])),
        }
        None
    }

    /// What the running comparison found: (new, gone, moved).
    pub fn compared(&self) -> Option<&Found> {
        self.cmp.out.as_ref().map(|o| &o.1)
    }

    /// Shows the next place with changes, or the one before.
    pub fn compare_jump(&mut self, back: bool) {
        let n = self.compared().map_or(0, |f| f.spots.len());
        if n == 0 {
            return;
        }
        let at = match (self.cmp.at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.cmp.at = Some(at);
        let spot = self.compared().map(|f| f.spots[at]);
        let level = self.list.get(self.sel).map(|d| d.level);
        self.jump = spot.zip(level);
    }

    /// The comparison in the layers window. Returns a status line.
    pub(crate) fn compare_ui(&mut self, ui: &mut egui::Ui) -> Option<String> {
        let tr = |k: &str| crate::tr(k, &[]);
        let said = self.compare_poll();
        let d = self.list.get(self.sel)?;
        let (id, before) = (d.id, d.kept.prev.is_some());
        let mut with: Vec<(Option<u64>, String)> = vec![];
        if before {
            with.push((None, tr("dwg_edit.cmp_prev")));
        }
        with.extend(self.list.iter().filter(|d| d.id != id).map(|d| (Some(d.id), d.title())));
        if with.is_empty() {
            return said;
        }
        let th = ddc_ui::theme::of(ui.ctx());
        self.cmp.with = self.cmp.with.min(with.len() - 1);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let go = Button::secondary(&tr("dwg_edit.cmp")).show(ui, &th).clicked();
            let names: Vec<&str> = with.iter().map(|w| w.1.as_str()).collect();
            widgets::field::in_row_named(&tr("dlg.dw.filter"), || {
                widgets::dropdown(ui, &th, "dwg_cmp", &mut self.cmp.with, &names, Some(DROP_W))
            });
            if go {
                self.compare_start(with[self.cmp.with].0);
            }
        });
        if let Some((_, job)) = &self.cmp.job {
            ui.ctx().request_repaint();
            if crate::ui_kit::progress_row(ui, job.fraction(), &tr("dwg_edit.cmp_run"), tr("dlg.cancel")) {
                job.cancel();
            }
        }
        let Some(f) = self.compared() else {
            return said;
        };
        let (n, stops) = (f.count, f.spots.len());
        if n == [0; 3] {
            ui.label(tr("dwg_edit.cmp_same"));
        } else {
            let ov = crate::overlay::pal(ui.visuals().dark_mode);
            let col = [ov.ai_created, ov.ai_deleted, ov.ai_changed];
            ui.horizontal_wrapped(|ui| {
                for (i, k) in ["dwg_edit.cmp_new", "dwg_edit.cmp_gone", "dwg_edit.cmp_moved"].iter().enumerate() {
                    let text = crate::tr(k, &[("n", &n[i].to_string())]);
                    ui.label(RichText::new(text).color(col[i]).strong());
                }
            });
        }
        ui.horizontal(|ui| {
            if stops > 0 {
                if Button::secondary(&tr("dwg_edit.cmp_back")).show(ui, &th).clicked() {
                    self.compare_jump(true);
                }
                if Button::secondary(&tr("dwg_edit.cmp_next")).show(ui, &th).clicked() {
                    self.compare_jump(false);
                }
                let at = self.cmp.at.map_or_else(|| "\u{2013}".to_string(), |i| (i + 1).to_string());
                ui.label(format!("{at} / {stops}"));
            }
            if Button::quiet(&tr("dwg_edit.cmp_clear")).show(ui, &th).clicked() {
                self.compare_end();
            }
        });
        said
    }

    /// The differences on the plan of `level`, as far as they are in `rect`.
    pub fn paint_compare(&self, p: &Painter, to_s: &dyn Fn(V2) -> Pos2, level: i64, rect: Rect, ov: &Palette) {
        let Some((of, f)) = &self.cmp.out else { return };
        let here = self.list.iter().any(|d| d.id == of.0 && d.level == level && d.visible);
        if !here || !self.layers_open {
            return;
        }
        let mut left = PAINT_MAX;
        for (what, col) in [(GONE, ov.ai_deleted), (MOVED, ov.ai_changed), (NEW, ov.ai_created)] {
            for (a, b) in &f.segs[what] {
                let (a, b) = (to_s(*a), to_s(*b));
                if left == 0 || !Rect::from_two_pos(a, b).expand(2.0).intersects(rect) {
                    continue;
                }
                left -= 1;
                p.line_segment([a, b], Stroke::new(2.5, col));
            }
        }
        if let Some((lo, hi)) = self.cmp.at.and_then(|i| f.spots.get(i)) {
            let r = Rect::from_two_pos(to_s(*lo), to_s(*hi)).expand(8.0);
            let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
            for i in 0..4 {
                p.line_segment([c[i], c[(i + 1) % 4]], Stroke::new(1.0, ov.selection));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Origin;
    use super::*;
    use crate::editor::Editor;
    use ddc_io::drawing_model::{ULine, UText};

    fn line(a: P, b: P) -> ULine {
        ULine { layer: "0".into(), a, b, dashed: false, pen: 0 }
    }

    fn lines(l: &[(P, P)]) -> Underlay {
        Underlay { lines: l.iter().map(|l| line(l.0, l.1)).collect(), ..Default::default() }
    }

    fn text(pos: P, t: &str) -> UText {
        UText { layer: "0".into(), pos, height: 0.2, rotation: 0.0, text: t.into(), pen: 0, fmt: Default::default() }
    }

    fn old_and_new() -> (Underlay, Underlay) {
        let mut a = lines(&[((0.0, 0.0), (10.0, 0.0)), ((0.0, 5.0), (4.0, 5.0)), ((0.0, 20.0), (1.0, 20.0))]);
        a.texts.push(text((2.0, 1.0), "Office"));
        // the first stays (drawn from its other end), the second moves up by 0.5, the third is gone
        let mut b = lines(&[((10.0, 0.0), (0.0, 0.0)), ((0.0, 5.5), (4.0, 5.5)), ((30.0, 5.0), (30.0, 8.0))]);
        b.texts.push(text((2.0, 1.0), "Store"));
        (a, b)
    }

    #[test]
    fn new_gone_and_moved_pieces_are_told_apart() {
        let (a, b) = old_and_new();
        let f = find(&a, &b, &Progress::new()).unwrap();
        // new: the line at x = 30 and the text Store; gone: the line at y = 20 and the text Office
        assert_eq!(f.count, [2, 2, 1]);
        // the moved line, and the way it went
        assert_eq!(f.segs[MOVED].len(), 2);
        // from the top: (0.5, 20), (2, 5.25), (30, 6.5), (2.4, 1.1) and the like
        assert_eq!(f.spots.len(), 4, "{:?}", f.spots);
        assert_eq!(f.spots[0], (v2(0.0, 20.0), v2(1.0, 20.0)));
        assert_eq!(find(&a, &a, &Progress::new()).unwrap(), Found::default());
    }

    #[test]
    fn the_nearest_of_like_pieces_is_the_moved_one() {
        let a = lines(&[((0.0, 0.0), (1.0, 0.0)), ((0.0, 3.0), (1.0, 3.0))]);
        // 3.2 came from 3.0; the one 50 m off is another line
        let b = lines(&[((0.0, 3.2), (1.0, 3.2)), ((50.0, 0.0), (51.0, 0.0))]);
        let f = find(&a, &b, &Progress::new()).unwrap();
        assert_eq!(f.count, [1, 1, 1]);
        assert_eq!(f.segs[GONE], [(v2(0.0, 0.0), v2(1.0, 0.0))]);
    }

    #[test]
    fn a_line_drawn_longer_is_one_place() {
        let a = lines(&[((0.0, 0.0), (20.0, 0.0))]);
        let b = lines(&[((0.0, 0.0), (30.0, 0.0))]);
        let f = find(&a, &b, &Progress::new()).unwrap();
        assert_eq!(f.spots, [(v2(0.0, 0.0), v2(30.0, 0.0))]);
    }

    #[test]
    fn an_upright_line_drawn_longer_is_one_place() {
        let a = lines(&[((0.0, 0.0), (0.0, 20.0))]);
        let b = lines(&[((0.0, 0.0), (0.0, 30.0))]);
        let f = find(&a, &b, &Progress::new()).unwrap();
        assert_eq!(f.spots, [(v2(0.0, 0.0), v2(0.0, 30.0))]);
    }

    #[test]
    fn small_changes_inside_a_long_one_keep_their_stops() {
        let a = lines(&[((0.0, 0.0), (100.0, 0.0))]);
        let small = [10.0, 20.0, 30.0, 70.0, 80.0].map(|x| ((x, 0.0), (x + 1.0, 0.0)));
        let f = find(&a, &lines(&small), &Progress::new()).unwrap();
        assert_eq!(f.count, [5, 1, 0]);
        assert_eq!(f.spots.len(), 6, "{:?}", f.spots);
    }

    #[test]
    fn a_cancelled_comparison_ends() {
        let (a, b) = old_and_new();
        let c = Progress::new();
        c.cancel();
        assert_eq!(find(&a, &b, &c), Err(CANCELLED.to_string()));
    }

    #[test]
    fn a_drawing_is_compared_with_the_version_it_replaced_and_the_jump_goes_round() {
        let ed = Editor::new_in_memory().unwrap();
        let (a, b) = old_and_new();
        let mut ds = Drawings::default();
        ds.add_underlay(a, 1.0, "a.dxf", Some("a.dxf".into()), ed.level, Origin::AsIs, v2(0.0, 0.0));
        let id = ds.list[0].id;
        ds.swap_version(id, b, 1.0, "b.dxf".into()).unwrap();
        // moved as a whole since: the old version goes along
        ds.xf = (100.0, 0.0, 0.0);
        ds.apply_xf(true, false);
        ds.compare_start(None);
        let t = web_time::Instant::now();
        while ds.cmp.job.is_some() {
            assert!(ds.compare_poll().is_none());
            assert!(t.elapsed().as_secs() < 60, "the comparison never ended");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(ds.compared().unwrap().count, [2, 2, 1]);
        let mut seen = vec![];
        for _ in 0..5 {
            ds.compare_jump(false);
            let ((lo, _), level) = ds.jump.take().unwrap();
            assert_eq!(level, ed.level);
            seen.push(lo);
        }
        assert_eq!(seen[0], v2(100.0, 20.0));
        assert_eq!(seen[4], seen[0], "after the last comes the first");
        ds.compare_jump(true);
        assert_eq!(ds.jump.take().unwrap().0 .0, seen[3]);
        // an edit takes the colours back: they would be of another drawing
        ds.pick = Some((0, ddc_io::drawing_model::Pick { lines: vec![0], ..Default::default() }));
        ds.delete_pick();
        ds.compare_poll();
        assert!(ds.compared().is_none());
    }
}
