// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Reference drawings on the plan viewports of a sheet, under its own lines. The canvas and the
//! preview paint them as the plan does; a printed page gets vectors. What a drawing shows there
//! is settled once, in a copy: hidden layers left out, "grey and thin" applied.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use ddc_geom::V2;
use ddc_io::pdf::{Item, Sheet, SheetLayer};
use ddc_io::sheets::pictures::{self, SheetPicture, Window};
use ddc_io::sheets::{text_width, Composed};
use egui::{Color32, Painter, Pos2, Rect};

use super::{arc_pts, layer_color, lost_pictures, paint_one, pics, tess, Drawing, Drawings, Underlay};
use crate::shell::EditorApp;

/// Lines, arcs, texts and hatch lines of one drawing that go on a sheet; a heavier one stays off.
pub(crate) const MAX_PARTS: usize = 500_000;
/// Dashes of one drawing on one page; the lines after them are drawn through.
const MAX_DASHES: usize = 500_000;
/// Line weights in print, mm: grey and thin, and as drawn without a weight of its own.
const THIN_MM: f64 = 0.09;
const PLAIN_MM: f64 = 0.13;
/// Name of a picture that was not found.
const NAME_MM: f64 = 2.5;

/// The drawings switched on, ready to show.
#[derive(Clone, Default)]
pub(crate) struct OnSheets {
    /// Project and `Drawings::version` this was made from.
    pub version: Option<(u64, u64)>,
    pub list: Arc<Vec<Drawing>>,
    /// Level and message of every drawing too heavy to show.
    pub heavy: Arc<Vec<(i64, String)>>,
}

impl OnSheets {
    /// What the project `m` stores, for an editor without a window.
    pub fn stored(m: &ddc_model::Model) -> OnSheets {
        let mut rows = m.underlays().unwrap_or_else(|e| {
            eprintln!("drawing store: table not read: {e}");
            vec![]
        });
        rows.retain(|r| r.visible && r.on_sheets);
        let mut ds = Drawings::default();
        let _ = ds.load_rows(rows);
        ds.on_sheets(0)
    }

    /// Messages for the levels that the plans of a page show.
    pub fn warnings<'a>(&'a self, w: &'a [Window]) -> impl Iterator<Item = &'a str> {
        let seen = move |l: i64| w.iter().any(|w| w.level == l);
        self.heavy.iter().filter(move |h| seen(h.0)).map(|h| h.1.as_str())
    }
}

/// The copy for the sheets, made while a sheet, the print window or a delivery can show it and
/// dropped after. A drag changes a drawing on every frame: the sheets take the end of it.
pub(crate) fn sync(a: &mut EditorApp, dragging: bool) {
    let has = a.ed.underlays.version;
    let shown = crate::sheet_view::active().is_some() || crate::sheet_view::printing();
    if !shown && !crate::deliver::ui::running() {
        if has.is_some() {
            a.ed.underlays = OnSheets::default();
        }
        return;
    }
    let now = (a.ed.project_id(), a.plan.drawings.version);
    if has != Some(now) && (has.is_none_or(|h| h.0 != now.0) || !dragging) {
        a.ed.underlays = a.plan.drawings.on_sheets(now.0);
    }
}

impl Drawing {
    /// What a sheet would have to show.
    fn parts(&self) -> usize {
        let (u, on) = (&self.u, |l: &String| self.shown(l));
        u.lines.iter().filter(|x| on(&x.layer)).count()
            + u.arcs.iter().filter(|x| on(&x.layer)).count()
            + u.texts.iter().filter(|x| on(&x.layer)).count()
            + u.fills.iter().filter(|x| on(&x.layer)).map(|f| 1 + f.segs.len()).sum::<usize>()
    }

    fn for_sheets(&self) -> Drawing {
        fn keep<T: Clone>(v: &[T], on: impl Fn(&T) -> bool) -> Vec<T> {
            v.iter().filter(|x| on(x)).cloned().collect()
        }
        let (d, grey) = (&self.u, self.print_grey);
        let mut u = Underlay {
            lines: keep(&d.lines, |x| self.shown(&x.layer)),
            arcs: keep(&d.arcs, |x| self.shown(&x.layer)),
            texts: keep(&d.texts, |x| self.shown(&x.layer)),
            fills: keep(&d.fills, |x| self.shown(&x.layer)),
            images: keep(&d.images, |x| self.shown(&x.layer)),
            pens: d.pens.clone(),
            ..Underlay::default()
        };
        let mut layers = self.layers.clone();
        if grey {
            for p in &mut u.pens {
                (p.color, p.weight_mm) = (None, 0.0);
            }
            for l in &mut layers {
                (l.color, l.file_color) = (None, None);
            }
        }
        Drawing {
            id: self.id,
            name: self.name.clone(),
            path: None,
            level: self.level,
            u,
            unit: self.unit,
            offset: self.offset,
            rot: self.rot,
            layers,
            visible: true,
            halftone: self.halftone || grey,
            on_sheets: true,
            print_grey: grey,
            idx: self.idx.clone(),
            cur_layer: String::new(),
            dirty: false,
            gen: self.gen,
            saved_gen: self.gen,
            next_gen: self.gen,
            parked: Default::default(),
        }
    }
}

impl Drawings {
    /// Parts of drawing `k` on a sheet when they are too many for one; counted once per version.
    pub(crate) fn too_heavy(&self, k: usize) -> Option<String> {
        let mut c = self.counted.borrow_mut();
        if c.0 != self.version || c.1.len() != self.list.len() {
            *c = (self.version, self.list.iter().map(Drawing::parts).collect());
        }
        let n = *c.1.get(k)?;
        (n > MAX_PARTS).then(|| {
            let (n, max) = (n.to_string(), MAX_PARTS.to_string());
            let name = &self.list[k].name;
            crate::tr("dlg.dw.too_heavy", &[("name", name.as_str()), ("n", &n), ("max", &max)])
        })
    }

    pub(crate) fn on_sheets(&self, project: u64) -> OnSheets {
        let (mut list, mut heavy) = (vec![], vec![]);
        for (k, d) in self.list.iter().enumerate().filter(|(_, d)| d.visible && d.on_sheets) {
            match self.too_heavy(k) {
                Some(msg) => heavy.push((d.level, msg)),
                None => list.push(d.for_sheets()),
            }
        }
        OnSheets { version: Some((project, self.version)), list: Arc::new(list), heavy: Arc::new(heavy) }
    }
}

/// One drawing in one viewport.
pub(crate) struct Placed {
    win: Window,
    list: Arc<Vec<Drawing>>,
    k: usize,
}

pub(crate) fn place(win: &[Window], list: &Arc<Vec<Drawing>>) -> Vec<Placed> {
    let on = |w: &Window| {
        let hit = list.iter().enumerate().filter(|(_, d)| d.level == w.level);
        hit.map(|(k, _)| Placed { win: w.clone(), list: list.clone(), k }).collect::<Vec<_>>()
    };
    win.iter().flat_map(on).collect()
}

/// The drawings of a sheet as it is composed.
pub(crate) fn of_sheet(m: &ddc_model::Model, sheet: i64, c: &Composed, on: &OnSheets) -> Vec<Placed> {
    if on.list.is_empty() {
        return vec![];
    }
    place(&pictures::windows(m, sheet, c), &on.list)
}

thread_local! {
    /// Tessellated lines of the list shown last.
    static CACHE: RefCell<(Weak<Vec<Drawing>>, tess::Cache)> = RefCell::new((Weak::new(), tess::Cache::for_sheets()));
}

impl Placed {
    /// Viewport on the sheet.
    pub fn vp(&self) -> usize {
        self.win.vp
    }

    fn d(&self) -> &Drawing {
        &self.list[self.k]
    }

    /// `to_s`: sheet mm to screen; `ink`: plain lines and paper.
    pub fn paint(&self, p: &Painter, to_s: &dyn Fn([f64; 2]) -> Pos2, ink: (Color32, Color32)) {
        let [x, y, w, h] = self.win.clip;
        let clip = Rect::from_two_pos(to_s([x, y]), to_s([x + w, y + h])).intersect(p.clip_rect());
        let px = f64::from(to_s([x + 100.0, y]).x - to_s([x, y]).x) / 100.0;
        if !clip.is_positive() || !(px > 0.0) {
            return;
        }
        let p = p.with_clip_rect(clip);
        let st = tess::Style {
            fg: ink.0,
            paper: ink.1,
            ppp: p.ctx().pixels_per_point(),
            opts: p.ctx().tessellation_options(|o| *o),
        };
        let at = |v: V2| to_s(self.win.to_sheet(v.x, v.y));
        pics::with(|c| c.keep(p.ctx()));
        CACHE.with(|c| {
            let c = &mut *c.borrow_mut();
            if c.0.as_ptr() != Arc::as_ptr(&self.list) {
                *c = (Arc::downgrade(&self.list), tess::Cache::for_sheets());
            }
            let (d, name) = (self.d(), (NAME_MM * px) as f32);
            paint_one(d, &mut c.1, 0, &p, &at, clip.expand(4.0), px / self.win.per_mm, &st, (d.print_grey, name));
        });
    }

    /// The same as page items on `layer`.
    fn items(&self, layer: usize) -> Vec<Item> {
        let (d, per_mm) = (self.d(), self.win.per_mm);
        let to = |q: (f64, f64)| self.win.to_sheet(q.0, q.1);
        let ink = |l: &str, pen: Option<[u8; 3]>| {
            let c = layer_color(d, l, pen, Color32::BLACK, Color32::WHITE); // design-lint: data
            [c.r(), c.g(), c.b()]
        };
        let weight = |w: f32| match w {
            _ if d.print_grey => THIN_MM,
            w if w > 0.0 => f64::from(w).clamp(0.05, 2.0),
            _ => PLAIN_MM,
        };
        let mut out: Vec<Item> = vec![];
        for i in d.u.images.iter().filter(|i| !i.data.is_empty()) {
            let s = SheetPicture { corners: i.corners.map(to), clip: self.win.clip, uv: i.uv, data: i.data.clone(), layer };
            if s.seen() {
                out.extend(pictures::items(&[s], &|f, side| pics::for_print(f, side, d.print_grey)));
            }
        }
        let mut o = Lines { clip: self.win.clip, layer, dashes: MAX_DASHES, out };
        for f in &d.u.fills {
            let rgb = ink(&f.layer, d.u.pen(f.pen).color);
            if f.solid {
                let rings = f.loops.iter().map(|r| cut_ring(r.iter().map(|q| to(*q)), self.win.clip));
                let rings: Vec<_> = rings.filter(|r| r.len() >= 3).collect();
                if !rings.is_empty() {
                    o.out.push(Item::Fill { rings, rgb, layer });
                }
            } else {
                f.segs.iter().for_each(|(a, b)| o.stroke(&[to(*a), to(*b)], THIN_MM, rgb, &[]));
            }
        }
        for l in &d.u.lines {
            let pen = d.u.pen(l.pen);
            let dash: Vec<f64> = pen.dash.iter().map(|x| f64::from(*x) / per_mm).collect();
            o.stroke(&[to(l.a), to(l.b)], weight(pen.weight_mm), ink(&l.layer, pen.color), &dash);
        }
        for a in &d.u.arcs {
            let (c, r) = (to(a.c), a.r / per_mm);
            let [x, y, w, h] = self.win.clip;
            // also leaves out what is not a number
            let near = c[0] + r > x && c[0] - r < x + w && c[1] + r > y && c[1] - r < y + h;
            if !near || r < 0.02 {
                continue;
            }
            // within a hundredth of a millimetre of the true arc
            let n = ((a.a1 - a.a0) / (0.08 / r).sqrt().min(0.5)).ceil().clamp(4.0, 2000.0) as usize;
            let pts: Vec<[f64; 2]> = arc_pts(a.c, a.r, a.a0, a.a1, n).iter().map(|q| to((q.x, q.y))).collect();
            let pen = d.u.pen(a.pen);
            let dash: Vec<f64> = pen.dash.iter().map(|x| f64::from(*x) / per_mm).collect();
            o.stroke(&pts, weight(pen.weight_mm), ink(&a.layer, pen.color), &dash);
        }
        for t in d.u.texts.iter().filter(|t| !t.text.trim().is_empty()) {
            let (pos, rgb) = (to(t.pos), ink(&t.layer, d.u.pen(t.pen).color));
            o.text(pos, t.height / per_mm, t.rotation, &t.text, rgb, true);
        }
        for i in lost_pictures(d) {
            let (a, b) = (to(i.corners[0]), to(i.corners[1]));
            let turn = (b[1] - a[1]).atan2(b[0] - a[0]);
            let at = [a[0] + 0.8 * turn.cos() - 0.8 * turn.sin(), a[1] + 0.8 * turn.sin() + 0.8 * turn.cos()];
            o.text(at, NAME_MM, turn, i.name(), ink(&i.layer, None), false);
        }
        o.out
    }
}

/// Puts the drawings under everything else on the page, each on its own layer. Never on the UI
/// thread: pictures are decoded here.
pub(crate) fn add_to(page: &mut Sheet, list: &[Placed]) {
    let mut at: Vec<(usize, usize)> = vec![];
    let mut under = vec![];
    for p in list {
        let layer = at.iter().find(|a| a.0 == p.k).map(|a| a.1).unwrap_or_else(|| {
            page.layers.push(SheetLayer { name: p.d().name.clone(), visible: true });
            at.push((p.k, page.layers.len() - 1));
            page.layers.len() - 1
        });
        under.extend(p.items(layer));
    }
    page.items.splice(0..0, under);
}

/// Page items cut to the viewport.
struct Lines {
    clip: [f64; 4],
    layer: usize,
    /// How many more dashes may be written.
    dashes: usize,
    out: Vec<Item>,
}

impl Lines {
    fn stroke(&mut self, pts: &[[f64; 2]], weight_mm: f64, rgb: [u8; 3], dash: &[f64]) {
        let period: f64 = dash.iter().map(|d| d.abs()).sum();
        let gaps = dash.iter().any(|d| *d < 0.0) && dash.iter().any(|d| *d >= 0.0);
        // finer dashes run together on paper
        if !gaps || !(period >= 0.6) {
            return self.run(pts, weight_mm, rgb);
        }
        let Some(pts) = self.near(pts) else { return };
        let len: f64 = pts.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
        let need = len / period * dash.len() as f64;
        if !(need < self.dashes as f64) {
            return self.run(&pts, weight_mm, rgb);
        }
        self.dashes -= need as usize;
        let (mut k, mut left) = (0, dash[0].abs());
        let mut cur = vec![pts[0]];
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let seg = (b[0] - a[0]).hypot(b[1] - a[1]);
            let mut done = 0.0;
            while seg - done > left {
                done += left;
                let q = [a[0] + (b[0] - a[0]) * done / seg, a[1] + (b[1] - a[1]) * done / seg];
                if dash[k] >= 0.0 {
                    // a dot is a short dash
                    if cur.len() == 1 && dash[k] < 0.05 {
                        cur.push([q[0] + (b[0] - a[0]) / seg * 0.05, q[1] + (b[1] - a[1]) / seg * 0.05]);
                    } else {
                        cur.push(q);
                    }
                    self.run(&cur, weight_mm, rgb);
                }
                cur = vec![q];
                k = (k + 1) % dash.len();
                left = dash[k].abs().max(1e-3);
            }
            left -= seg - done;
            cur.push(b);
        }
        if dash[k] >= 0.0 {
            self.run(&cur, weight_mm, rgb);
        }
    }

    /// A single line is cut to the viewport before its dashes are counted: one may run for
    /// kilometres. `None`: nothing of it is on the sheet.
    fn near(&self, pts: &[[f64; 2]]) -> Option<Vec<[f64; 2]>> {
        match pts {
            [a, b] => cut(*a, *b, self.clip).map(|(a, b)| vec![a, b]),
            _ => (pts.len() > 1).then(|| pts.to_vec()),
        }
    }

    /// The parts of a solid run inside the viewport.
    fn run(&mut self, pts: &[[f64; 2]], weight_mm: f64, rgb: [u8; 3]) {
        let mut cur: Vec<[f64; 2]> = vec![];
        for w in pts.windows(2) {
            let Some((a, b)) = cut(w[0], w[1], self.clip) else { continue };
            if cur.last() != Some(&a) {
                self.flush(&mut cur, weight_mm, rgb);
                cur.push(a);
            }
            cur.push(b);
        }
        self.flush(&mut cur, weight_mm, rgb);
    }

    fn flush(&mut self, cur: &mut Vec<[f64; 2]>, weight_mm: f64, rgb: [u8; 3]) {
        let pts = std::mem::take(cur);
        if pts.len() > 1 {
            self.out.push(Item::Polyline { pts, closed: false, weight_mm, rgb, layer: self.layer });
        }
    }

    /// `whole`: only a text that lies in the viewport as a whole, a page cannot cut it.
    fn text(&mut self, pos: [f64; 2], height_mm: f64, turn: f64, s: &str, rgb: [u8; 3], whole: bool) {
        let len = if whole { text_width(s, height_mm) } else { 0.0 };
        let end = [pos[0] + len * turn.cos(), pos[1] + len * turn.sin()];
        let [x, y, w, h] = self.clip;
        let inside = |q: [f64; 2]| q[0] >= x && q[0] <= x + w && q[1] >= y && q[1] <= y + h;
        if height_mm >= 0.2 && height_mm.is_finite() && inside(pos) && inside(end) {
            let string = s.to_string();
            self.out.push(Item::Text { pos, height_mm, rotation: turn.to_degrees(), string, rgb, layer: self.layer });
        }
    }
}

/// The part of a segment inside [x, y, w, h].
fn cut(a: [f64; 2], b: [f64; 2], [x, y, w, h]: [f64; 4]) -> Option<([f64; 2], [f64; 2])> {
    if !a.iter().chain(&b).all(|v| v.is_finite()) {
        return None;
    }
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a[0] - x), (dx, x + w - a[0]), (-dy, a[1] - y), (dy, y + h - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    let at = |t: f64| [a[0] + dx * t, a[1] + dy * t];
    (t0 <= t1).then(|| (if t0 > 0.0 { at(t0) } else { a }, if t1 < 1.0 { at(t1) } else { b }))
}

/// A ring cut by the four sides of [x, y, w, h].
fn cut_ring(ring: impl Iterator<Item = [f64; 2]>, [x, y, w, h]: [f64; 4]) -> Vec<[f64; 2]> {
    let mut pts: Vec<[f64; 2]> = ring.filter(|q| q[0].is_finite() && q[1].is_finite()).collect();
    for (k, edge, s) in [(0, x, 1.0), (0, x + w, -1.0), (1, y, 1.0), (1, y + h, -1.0)] {
        let depth = |q: [f64; 2]| (q[k] - edge) * s;
        let mut out = Vec::with_capacity(pts.len() + 4);
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (da, db) = (depth(a), depth(b));
            if da >= 0.0 {
                out.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        pts = out;
    }
    pts
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::v2;
    use ddc_io::drawing_model::{Pen, UArc, UFill, UImage, ULayer, ULine, UText};

    const CLIP: [f64; 4] = [0.0, 0.0, 10.0, 5.0];

    #[test]
    fn lines_and_areas_are_cut_to_the_viewport() {
        assert_eq!(cut([-5.0, 1.0], [5.0, 1.0], CLIP), Some(([0.0, 1.0], [5.0, 1.0])));
        assert_eq!(cut([1.0, 1.0], [2.0, 3.0], CLIP), Some(([1.0, 1.0], [2.0, 3.0])));
        assert_eq!(cut([-5.0, 6.0], [15.0, 6.0], CLIP), None);
        assert_eq!(cut([f64::NAN, 0.0], [1.0, 1.0], CLIP), None);
        let big = [[-9.0, -9.0], [99.0, -9.0], [99.0, 99.0], [-9.0, 99.0]];
        let r = cut_ring(big.into_iter(), CLIP);
        let on = |v: f64, max: f64| v.abs() < 1e-9 || (v - max).abs() < 1e-9;
        assert!(r.len() == 4 && r.iter().all(|q| on(q[0], 10.0) && on(q[1], 5.0)), "{r:?}");
        assert!(cut_ring([[20.0, 1.0], [30.0, 1.0], [30.0, 2.0]].into_iter(), CLIP).is_empty());
    }

    fn lines() -> Lines {
        Lines { clip: CLIP, layer: 0, dashes: 100, out: vec![] }
    }

    #[test]
    fn dashes_are_cut_out_and_have_a_limit() {
        let mut o = lines();
        o.stroke(&[[0.0, 1.0], [10.0, 1.0]], 0.1, [0; 3], &[2.0, -1.0]);
        let ends = |o: &Lines| -> Vec<(f64, f64)> {
            let of = |i: &Item| match i {
                Item::Polyline { pts, .. } => (pts[0][0], pts[pts.len() - 1][0]),
                _ => panic!(),
            };
            o.out.iter().map(of).collect()
        };
        let want = [(0.0, 2.0), (3.0, 5.0), (6.0, 8.0), (9.0, 10.0)];
        let got = ends(&o);
        assert!(got.len() == 4 && got.iter().zip(want).all(|(a, b)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9), "{got:?}");
        // a line of a thousand kilometres: only what is seen counts
        let mut o = lines();
        o.stroke(&[[-1e9, 1.0], [1e9, 1.0]], 0.1, [0; 3], &[2.0, -1.0]);
        assert!((3..6).contains(&o.out.len()), "{}", o.out.len());
        // no room left: drawn through, as are dashes too fine for paper or not a number
        for (left, dash) in [(1, [2.0, -1.0]), (100, [0.1, -0.1]), (100, [f64::NAN, -1.0])] {
            let mut o = Lines { dashes: left, ..lines() };
            o.stroke(&[[0.0, 1.0], [10.0, 1.0]], 0.1, [0; 3], &dash);
            assert_eq!(ends(&o), [(0.0, 10.0)]);
        }
    }

    fn sample() -> Drawings {
        let (l, q) = ("0".to_string(), |x: f64, y: f64| (x, y));
        let u = Underlay {
            lines: vec![
                ULine { layer: l.clone(), a: q(-5.0, 1.0), b: q(5.0, 1.0), dashed: false, pen: 0 },
                ULine { layer: "Hidden".into(), a: q(0.0, 2.0), b: q(5.0, 2.0), dashed: false, pen: 0 },
            ],
            arcs: vec![UArc { layer: l.clone(), c: q(2.0, 2.0), r: 1.0, a0: 0.0, a1: 6.0, pen: 0 }],
            texts: vec![UText { layer: l.clone(), pos: q(1.0, 3.0), height: 0.25, rotation: 0.0, text: "Hall".into(), pen: 0, fmt: Default::default() }],
            fills: vec![UFill { layer: l.clone(), loops: vec![vec![q(1.0, 1.0), q(2.0, 1.0), q(2.0, 2.0)]], solid: true, pattern: String::new(), segs: vec![], pen: 0 }],
            images: vec![UImage { layer: l.clone(), corners: [q(3.0, 3.0), q(4.0, 3.0), q(4.0, 4.0), q(3.0, 4.0)], uv: [(0.0, 0.0), (1.0, 1.0)], path: "x\\site.png".into(), data: Arc::default() }],
            pens: vec![Pen { color: Some([255, 0, 0]), weight_mm: 0.5, dash: vec![] }],
            layers: [("0", false), ("Hidden", true)]
                .map(|(n, off)| ULayer { name: n.into(), color: None, off, frozen: false, linetype: String::new(), weight_mm: 0.0 })
                .to_vec(),
            ..Underlay::default()
        };
        let mut ds = Drawings::default();
        ds.add_underlay(u, 1.0, "plan", None, 1, super::super::Origin::AsIs, v2(0.0, 0.0));
        ds
    }

    /// New drawings print grey and thin; switched to "as drawn" they keep colour and weight; the
    /// switch takes lines, texts and pictures off together.
    #[test]
    fn a_drawing_goes_on_the_sheet_as_its_switch_says() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let lv = m.add_level("L", 0.0).unwrap();
        let s = m.add_sheet(&ddc_model::SheetDef::new("A-1", "a")).unwrap();
        let view = ddc_model::ViewportDef {
            sheet: s,
            view: ddc_model::ViewRef::Plan { level: lv, cut: 1.2 },
            scale: 100.0,
            center: (200.0, 150.0),
            crop: Some([0.0, 0.0, 8.0, 6.0]),
            title: String::new(),
        };
        m.add_viewport(&view).unwrap();
        let (none, text) = (|_: &str| None, |k: &str| k.to_string());
        let ctx = ddc_io::sheets::Ctx { units: ddc_io::sheets::LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
        let c = ddc_io::sheets::print_composed(&m, s, &ctx).unwrap();
        let mut ds = sample();
        ds.list[0].level = lv;
        let page = |ds: &Drawings| {
            let mut page = Sheet { width_mm: 420.0, height_mm: 297.0, layers: vec![], items: vec![] };
            add_to(&mut page, &of_sheet(&m, s, &c, &ds.on_sheets(0)));
            page
        };
        let grey = page(&ds);
        assert_eq!(grey.layers.len(), 1);
        let strokes = |p: &Sheet| -> Vec<(Vec<[f64; 2]>, f64, [u8; 3])> {
            let of = |i: &Item| match i {
                Item::Polyline { pts, weight_mm, rgb, .. } => Some((pts.clone(), *weight_mm, *rgb)),
                _ => None,
            };
            p.items.iter().filter_map(of).collect()
        };
        let got = strokes(&grey);
        assert_eq!(got.len(), 2, "a line and an arc, without the hidden layer");
        assert!((got[0].0[1][0] - got[0].0[0][0] - 50.0).abs() < 1e-6, "5 m of it at 1:100: {:?}", got[0].0);
        for (_, w, rgb) in &got {
            assert_eq!(*w, THIN_MM);
            assert!(rgb[0] == rgb[1] && rgb[1] == rgb[2] && rgb[0] > 100, "{rgb:?}");
        }
        let texts: Vec<(String, f64)> = grey.items.iter().filter_map(|i| match i {
            Item::Text { string, height_mm, .. } => Some((string.clone(), *height_mm)),
            _ => None,
        }).collect();
        assert_eq!(texts.len(), 2);
        assert!(texts[0].0 == "Hall" && (texts[0].1 - 2.5).abs() < 1e-9, "{texts:?}");
        assert_eq!(texts[1], ("site.png".into(), NAME_MM), "not found: its name");
        assert_eq!(grey.items.iter().filter(|i| matches!(i, Item::Fill { .. })).count(), 1);
        let pdf = ddc_io::pdf::export_pdf(std::slice::from_ref(&grey)).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        assert!(ddc_io::svg::write(&grey, &Default::default()).unwrap().contains("Hall"));

        ds.list[0].print_grey = false;
        for (_, w, rgb) in strokes(&page(&ds)) {
            assert!((w - 0.5).abs() < 1e-6 && rgb == [255, 0, 0], "{w} {rgb:?}");
        }
        ds.list[0].on_sheets = false;
        assert!(page(&ds).items.is_empty());
        ds.list[0].on_sheets = true;
        ds.list[0].level = lv + 1;
        assert!(page(&ds).items.is_empty(), "only the level of the plan");
    }

    #[test]
    fn a_very_heavy_drawing_stays_off_with_a_message() {
        let mut ds = sample();
        let seg = ((0.0, 0.0), (1.0, 1.0));
        ds.list[0].u.fills[0].segs = vec![seg; MAX_PARTS];
        ds.touch();
        let on = ds.on_sheets(0);
        assert!(on.list.is_empty());
        assert!(on.heavy[0].1.contains("plan") && on.heavy[0].1.contains(&MAX_PARTS.to_string()), "{}", on.heavy[0].1);
        // hiding the layer brings the rest back
        ds.list[0].layers[0].visible = false;
        ds.touch();
        assert!(ds.too_heavy(0).is_none() && ds.on_sheets(0).heavy.is_empty());
    }
}
