// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the site, roof, foundation, service, stair and junction drawings of a set add to the
//! model's own view: hatched outlines, slope arrows, sizes beside lines, layer bands. All of it is
//! read from the model when the sheet is drawn; sizes on paper follow the scale of the view.

use std::collections::{BTreeMap, HashSet};

use ddc_geom::poly;
use ddc_geom::roof::{LineKind, Roof};
use ddc_geom::{v2, V2};
use ddc_model::{
    Anno, AnnoShape, AnnoView, LineClass, LineStyle, Model, PlanView, RegionFill, Side, TextAlign, TextNote, TextStyle, ViewPrim,
    INNER_CHAIN,
};

use super::annot::elev_text;
use super::{format_length, text_w, LengthUnits, SheetError};

type P = (f64, f64);
type Text<'a> = &'a dyn Fn(&str) -> String;

/// Text height of the added notes, the thin line and the dashes of what lies under the roof, mm.
const H: f64 = 2.5;
const THIN: f64 = 0.18;
const DASH: [f64; 2] = [2.0, 1.2];

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

fn sql(e: rusqlite::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Annotation of a view drawn at 1:`scale`: lengths on paper in, model metres out.
pub(super) struct Draft {
    level: i64,
    scale: f64,
    units: LengthUnits,
    pub out: Vec<ViewPrim>,
}

impl Draft {
    pub fn new(level: i64, scale: f64, units: LengthUnits) -> Draft {
        Draft { level, scale, units, out: vec![] }
    }

    /// Metres a length of `v` mm on paper stands for.
    pub fn mm(&self, v: f64) -> f64 {
        v * self.scale / 1000.0
    }

    fn put(&mut self, shape: AnnoShape, weight_mm: f64) {
        self.styled(shape, weight_mm, vec![]);
    }

    fn styled(&mut self, shape: AnnoShape, weight_mm: f64, dash: Vec<f64>) {
        self.out.push(ViewPrim::Anno {
            item: Anno {
                id: 0,
                view: AnnoView::Plan(self.level),
                shape,
                text_style: None,
                line_style: None,
                text: TextStyle { height_mm: H, ..Default::default() },
                line: LineStyle { weight_mm, dash, ..Default::default() },
                detail: None,
                spot: None,
                dim: None,
            },
        });
    }

    pub fn line(&mut self, pts: Vec<P>, weight: f64) {
        self.put(AnnoShape::Line { pts, closed: false }, weight);
    }

    /// Text with its middle at `at`, turned `rot` degrees.
    pub fn text(&mut self, at: P, rot: f64, s: &str) {
        let lines = s.lines().count().max(1) as f64;
        // the note hangs from the top of its first line
        let up = self.mm(H * (1.0 + (lines - 1.0) * 1.5) / 2.0);
        let r = rot.to_radians();
        let mut n = TextNote::new((at.0 - r.sin() * up, at.1 + r.cos() * up), s);
        n.align = TextAlign::Center;
        n.rot_deg = rot;
        self.put(AnnoShape::Text(n), THIN);
    }

    /// Text on a blank patch, for drawings with lines under it.
    pub fn text_on_blank(&mut self, at: P, s: &str) {
        let w = s.lines().map(|l| text_w(l, H)).fold(0.0, f64::max) / 2.0 + 1.5;
        let h = H * 1.5 * s.lines().count().max(1) as f64 / 2.0 + 1.0;
        let (w, h) = (self.mm(w), self.mm(h));
        let ring = vec![(at.0 - w, at.1 - h), (at.0 + w, at.1 - h), (at.0 + w, at.1 + h), (at.0 - w, at.1 + h)];
        self.put(AnnoShape::Region { rings: vec![ring], fill: RegionFill::Mask, boundary: false }, THIN);
        self.text(at, 0.0, s);
    }

    /// A filled triangle with its tip at `tip`, pointing along the unit vector `d`.
    fn head(&mut self, tip: P, d: P, long: f64, wide: f64) {
        let (l, w) = (self.mm(long), self.mm(wide) / 2.0);
        let b = (tip.0 - d.0 * l, tip.1 - d.1 * l);
        let ring = vec![tip, (b.0 - d.1 * w, b.1 + d.0 * w), (b.0 + d.1 * w, b.1 - d.0 * w)];
        self.put(AnnoShape::Region { rings: vec![ring], fill: RegionFill::Solid { gray: 0 }, boundary: true }, THIN);
    }
}

fn unit(d: P) -> Option<P> {
    let l = d.0.hypot(d.1);
    (l > 1e-9).then(|| (d.0 / l, d.1 / l))
}

fn lerp(a: P, b: P, t: f64) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Rotation that keeps a text along `d` readable from below or from the right.
fn upright(d: P) -> f64 {
    let a = d.1.atan2(d.0).to_degrees();
    match a {
        a if a > 90.0 + 1e-6 => a - 180.0,
        a if a <= -90.0 + 1e-6 => a + 180.0,
        a => a,
    }
}

fn edge(table: &'static str, element: i64, class: LineClass, a: P, b: P) -> ViewPrim {
    ViewPrim::Edge { table, element, class, a, b }
}

fn ring_edges(table: &'static str, element: i64, class: LineClass, ring: &[P], out: &mut Vec<ViewPrim>) {
    for i in 0..ring.len() {
        out.push(edge(table, element, class, ring[i], ring[(i + 1) % ring.len()]));
    }
}

fn rows<T>(m: &Model, q: &str, p: impl rusqlite::Params, f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> Result<Vec<T>, SheetError> {
    let mut st = m.sql().prepare(q).map_err(sql)?;
    let v = st.query_map(p, f).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    Ok(v)
}

/// The outermost implicit chain of every side: the overall size, as the only chain.
pub(super) fn overall_only(d: &mut PlanView) {
    let mut last: BTreeMap<Side, u8> = BTreeMap::new();
    for p in &d.prims {
        if let ViewPrim::Dim { side, chain, .. } = p {
            if *chain < INNER_CHAIN {
                let e = last.entry(*side).or_insert(*chain);
                *e = (*e).max(*chain);
            }
        }
    }
    d.prims.retain_mut(|p| match p {
        ViewPrim::Dim { side, chain, .. } => {
            let on = last.get(side) == Some(chain);
            *chain = 0;
            on
        }
        _ => true,
    });
}

/// A chain already given on one side of the plan is not repeated on the opposite one; what stays
/// there moves up to the wall. The front and the left side are kept, or the ones opposite to `busy`.
pub(super) fn one_side(d: &mut PlanView, busy: Option<Side>) {
    let mut chains: BTreeMap<(Side, u8), Vec<(i64, i64)>> = BTreeMap::new();
    for p in &d.prims {
        if let ViewPrim::Dim { side, chain, a, b, .. } = p {
            if *chain < INNER_CHAIN {
                // along the measured line, whichever way the building stands
                let d = (b.0 - a.0, b.1 - a.1);
                let back = if d.0.abs() > d.1.abs() { d.0 < 0.0 } else { d.1 < 0.0 };
                let k = if back { -1.0 } else { 1.0 } / d.0.hypot(d.1).max(1e-9);
                let along = |q: &P| (q.0 * d.0 + q.1 * d.1) * k;
                let mm = |v: f64| (v * 1000.0).round() as i64;
                let (s, t) = (mm(along(a)), mm(along(b)));
                chains.entry((*side, *chain)).or_default().push((s.min(t), s.max(t)));
            }
        }
    }
    chains.values_mut().for_each(|v| v.sort_unstable());
    let mut to: BTreeMap<(Side, u8), Option<u8>> = BTreeMap::new();
    for (a, b) in [(Side::South, Side::North), (Side::West, Side::East)] {
        let (keep, other) = if busy == Some(a) { (b, a) } else { (a, b) };
        let mut tier = 0;
        for ((_, c), v) in chains.iter().filter(|e| e.0 .0 == other) {
            let twin = chains.iter().any(|e| e.0 .0 == keep && e.1 == v);
            to.insert((other, *c), (!twin).then_some(tier));
            tier += u8::from(!twin);
        }
    }
    d.prims.retain_mut(|p| match p {
        ViewPrim::Dim { side, chain, .. } if *chain < INNER_CHAIN => match to.get(&(*side, *chain)) {
            Some(Some(t)) => {
                *chain = *t;
                true
            }
            Some(None) => false,
            None => true,
        },
        _ => true,
    });
}

/// The distances between the axes as the only chain (the overall size where there are no axes).
pub(super) fn axes_only(d: &mut PlanView) {
    d.prims.retain_mut(|p| match p {
        ViewPrim::Dim { chain, .. } => {
            let on = *chain == 1;
            *chain = 0;
            on
        }
        _ => true,
    });
}

// ---------- roof ----------

/// Unit fall direction of a face in plan and its angle, degrees; None: it is level or upright.
fn fall(pts: &[ddc_geom::V3]) -> Option<(P, f64)> {
    let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        x += (a.y - b.y) * (a.z + b.z);
        y += (a.z - b.z) * (a.x + b.x);
        z += (a.x - b.x) * (a.y + b.y);
    }
    let s = z.signum();
    let flat = x.hypot(y);
    let deg = flat.atan2(z.abs()).to_degrees();
    unit((x * s, y * s)).filter(|_| (0.2..89.0).contains(&deg)).map(|d| (d, deg))
}

/// The slope as written: degrees, with per cent where it is small.
fn slope_text(deg: f64, sep: &str) -> String {
    match deg < 10.0 {
        true => format!("{deg:.0}\u{b0} ({:.1} %)", deg.to_radians().tan() * 100.0).replace('.', sep),
        false => format!("{deg:.0}\u{b0}"),
    }
}

/// Smallest share of its roof a face needs for a slope arrow of its own.
const FACE: f64 = 0.06;

/// Every roof from above: outline, ridge, hips and valleys, openings, the fall of each face and
/// the levels of ridge and eaves; the walls under it dashed. `shown` are the roofs the view keeps.
pub(super) fn roofs(m: &Model, level: i64, shown: &HashSet<i64>, dr: &mut Draft, text: Text) -> Result<(), SheetError> {
    let sep = text("dset.area.decimal");
    for ring in m.storey_outlines(level).map_err(me)? {
        dr.styled(AnnoShape::Line { pts: ring, closed: true }, THIN, DASH.to_vec());
    }
    let names = rows(m, "SELECT r.id, t.name, (SELECT area FROM roof_qty q WHERE q.roof=r.id ORDER BY pos LIMIT 1)
         FROM roof r JOIN slab_type t ON t.id=r.stype ORDER BY r.id", [], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<f64>>(2)?))
    })?;
    for (id, name, area) in names {
        // a roof that does not build is drawn nowhere else either
        let Some(g) = Some(id).filter(|i| shown.contains(i)).and_then(|i| m.roof_geometry(i).ok()) else {
            continue;
        };
        roof(&g, id, name, area.unwrap_or(0.0), dr, text, &sep);
    }
    Ok(())
}

fn roof(g: &Roof, id: i64, name: String, area: f64, dr: &mut Draft, text: Text, sep: &str) {
    let loops: Vec<Vec<V2>> = ddc_geom::roof_shape::outline(g);
    let plain = |r: &[V2]| r.iter().map(|p| (p.x, p.y)).collect::<Vec<P>>();
    for (k, l) in loops.iter().enumerate() {
        let ring = plain(l);
        ring_edges("roof", id, LineClass::Projection, &ring, &mut dr.out);
        let hole = loops.iter().enumerate().any(|(j, o)| {
            j != k && poly::area(o).abs() > poly::area(l).abs() && poly::contains(std::slice::from_ref(o), poly::centroid(l))
        });
        // an opening carries its diagonals
        if hole && ring.len() == 4 {
            dr.out.push(edge("roof", id, LineClass::Beyond, ring[0], ring[2]));
            dr.out.push(edge("roof", id, LineClass::Beyond, ring[1], ring[3]));
        }
    }
    for l in &g.lines {
        if matches!(l.kind, LineKind::Ridge | LineKind::Hip | LineKind::Valley | LineKind::Break) {
            dr.out.push(edge("roof", id, LineClass::Projection, (l.a.x, l.a.y), (l.b.x, l.b.y)));
        }
    }
    let faces: Vec<(Vec<V2>, &[ddc_geom::V3])> =
        g.faces.iter().filter(|f| f.sloped).map(|f| (f.pts.iter().map(|p| v2(p.x, p.y)).collect(), f.pts.as_slice())).collect();
    let whole: f64 = faces.iter().map(|f| poly::area(&f.0).abs()).sum();
    let mut named = false;
    let mut big: Vec<_> = faces.iter().filter(|f| poly::area(&f.0).abs() >= FACE * whole).collect();
    big.sort_by(|a, b| poly::area(&b.0).abs().total_cmp(&poly::area(&a.0).abs()));
    for (plan, pts) in big {
        let c = poly::centroid(plan);
        let c = (c.x, c.y);
        let mut arrow_at = c;
        if let Some((d, deg)) = fall(pts) {
            let span = |u: P| {
                let t: Vec<f64> = plan.iter().map(|p| p.x * u.0 + p.y * u.1).collect();
                t.iter().fold(f64::NEG_INFINITY, |a, b| a.max(*b)) - t.iter().fold(f64::INFINITY, |a, b| a.min(*b))
            };
            let side = (-d.1, d.0);
            // beside the roof's name, which takes the middle of the largest face
            if !named {
                let by = (span(side) * 0.28).min(dr.mm(45.0));
                arrow_at = (c.0 + side.0 * by, c.1 + side.1 * by);
            }
            let half = (span(d) * 0.3).min(dr.mm(9.0));
            if half >= dr.mm(2.0) {
                let (a, b) = ((arrow_at.0 - d.0 * half, arrow_at.1 - d.1 * half), (arrow_at.0 + d.0 * half, arrow_at.1 + d.1 * half));
                dr.line(vec![a, b], 0.25);
                dr.head(b, d, 3.0, 1.6);
                let rot = upright(d);
                let r = rot.to_radians();
                let up = dr.mm(H / 2.0 + 1.2);
                dr.text((arrow_at.0 - r.sin() * up, arrow_at.1 + r.cos() * up), rot, &slope_text(deg, sep));
            }
        }
        if !named {
            named = true;
            let number = fall(pts).map_or_else(|| text("dset.roof.flat"), |_| String::new());
            dr.out.push(ViewPrim::RoomTag { room: 0, pos: c, name: name.clone(), number, area, finish: None, cut: None });
        }
    }
    roof_levels(g, dr, text, sep);
}

/// The longest ridge and the longest eaves line of each height with their levels.
fn roof_levels(g: &Roof, dr: &mut Draft, text: Text, sep: &str) {
    for (kind, word) in [(LineKind::Ridge, "dset.roof.ridge"), (LineKind::Eave, "dset.roof.eaves")] {
        let mut by: BTreeMap<i64, (f64, P, P, f64)> = BTreeMap::new();
        for l in g.lines.iter().filter(|l| l.kind == kind && (l.a.z - l.b.z).abs() < 1e-3) {
            let (a, b) = ((l.a.x, l.a.y), (l.b.x, l.b.y));
            let long = (b.0 - a.0).hypot(b.1 - a.1);
            let e = by.entry((l.a.z * 1000.0).round() as i64).or_insert((long, a, b, l.a.z));
            if long > e.0 {
                *e = (long, a, b, l.a.z);
            }
        }
        for (long, a, b, z) in by.into_values() {
            let s = format!("{} {}", text(word), elev_text(z, sep, dr.units));
            let half = dr.mm(text_w(&s, H) / 2.0 + 2.0);
            let Some(u) = unit((b.0 - a.0, b.1 - a.1)).filter(|_| long >= 2.0 * half) else { continue };
            let rot = upright(u);
            let r = rot.to_radians();
            // on the roof's side of the eaves, above the ridge; near an end, clear of the middle
            let mut n = (-r.sin(), r.cos());
            let at = lerp(a, b, half / long);
            let by = dr.mm(H / 2.0 + 1.2);
            let on = |p: P| g.top_at(v2(p.0, p.1)).is_some();
            if !on((at.0 + n.0 * by * 2.0, at.1 + n.1 * by * 2.0)) {
                n = (-n.0, -n.1);
            }
            dr.text((at.0 + n.0 * by, at.1 + n.1 * by), rot, &s);
        }
    }
}

// ---------- site ----------

/// The nearest point of `ring` from `p` along `d`.
fn hit(p: P, d: P, ring: &[P]) -> Option<P> {
    let mut best: Option<f64> = None;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let e = (b.0 - a.0, b.1 - a.1);
        let det = d.0 * e.1 - d.1 * e.0;
        if det.abs() < 1e-12 {
            continue;
        }
        let q = (a.0 - p.0, a.1 - p.1);
        let t = (q.0 * e.1 - q.1 * e.0) / det;
        let s = (q.0 * d.1 - q.1 * d.0) / det;
        if t > 1e-6 && (-1e-9..=1.0 + 1e-9).contains(&s) && best.is_none_or(|x| t < x) {
            best = Some(t);
        }
    }
    best.map(|t| (p.0 + d.0 * t, p.1 + d.1 * t))
}

/// The building on its plot: one hatched shape with its storeys and level, the distances to the
/// plot border and the entrances.
pub(super) fn building(m: &Model, level: i64, rings: &[Vec<P>], plot: &[Vec<P>], dr: &mut Draft, text: Text) -> Result<Option<P>, SheetError> {
    let hatch = RegionFill::Hatch { deg: 45.0, step_mm: 2.5, cross: false };
    for r in rings {
        dr.put(AnnoShape::Region { rings: vec![r.clone()], fill: hatch, boundary: true }, 0.7);
    }
    let Some(main) = rings.iter().max_by(|a, b| area(a).abs().total_cmp(&area(b).abs())) else {
        return Ok(None);
    };
    for (a, b) in distances(main, plot) {
        dr.put(AnnoShape::Dims { pts: vec![a, b], at: a }, THIN);
    }
    let storeys: i64 = m
        .sql()
        .query_row("SELECT max((SELECT count(DISTINCT level) FROM room), (SELECT count(DISTINCT level) FROM wall))", [], |r| r.get(0))
        .map_err(sql)?;
    let z = m.level_list().map_err(me)?.iter().find(|l| l.0 == level).map_or(0.0, |l| l.2);
    let sep = text("dset.area.decimal");
    let site = m.site().map_err(me)?.base.2;
    let mut s = format!("{}\n{}", text("dset.site.storeys").replace("{n}", &storeys.to_string()), elev_text(z, &sep, dr.units));
    if site.abs() > 5e-4 {
        s += &match dr.units {
            LengthUnits::Imperial => format!(" = {}", format_length(z + site, dr.units)),
            LengthUnits::Metric => format!(" = {}", format!("{:.2}", z + site).replace('.', &sep)),
        };
    }
    let c = poly::centroid(&main.iter().map(|p| v2(p.0, p.1)).collect::<Vec<_>>());
    dr.text_on_blank((c.x, c.y), &s);
    entrances(m, level, rings, dr, text)
}

fn area(r: &[P]) -> f64 {
    (0..r.len()).map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1).sum::<f64>() / 2.0
}

/// From the outermost wall of each of the building's four sides to the plot border.
fn distances(main: &[P], plot: &[Vec<P>]) -> Vec<(P, P)> {
    let ccw = area(main) > 0.0;
    let edges: Vec<(P, P)> = (0..main.len()).map(|i| (main[i], main[(i + 1) % main.len()])).collect();
    let long = |e: &(P, P)| (e.1 .0 - e.0 .0).hypot(e.1 .1 - e.0 .1);
    let Some(u) = edges.iter().max_by(|a, b| long(a).total_cmp(&long(b))).and_then(|e| unit((e.1 .0 - e.0 .0, e.1 .1 - e.0 .1))) else {
        return vec![];
    };
    let mut out = vec![];
    for n in [u, (-u.1, u.0), (-u.0, -u.1), (u.1, -u.0)] {
        let far = edges
            .iter()
            .filter(|e| {
                let Some(d) = unit((e.1 .0 - e.0 .0, e.1 .1 - e.0 .1)) else { return false };
                let o = if ccw { (d.1, -d.0) } else { (-d.1, d.0) };
                o.0 * n.0 + o.1 * n.1 > 0.99
            })
            .max_by(|a, b| (a.0 .0 * n.0 + a.0 .1 * n.1).total_cmp(&(b.0 .0 * n.0 + b.0 .1 * n.1)));
        // off the middle, where the overall size has its figure
        let Some(p) = far.map(|e| lerp(e.0, e.1, 0.25)) else { continue };
        let near = plot.iter().filter(|r| poly::contains(&[r.iter().map(|q| v2(q.0, q.1)).collect()], v2(p.0, p.1)));
        if let Some(q) = near.filter_map(|r| hit(p, n, r)).next() {
            out.push((p, q));
        }
    }
    out
}

/// A triangle at every outer door of the level and the word at the widest one, whose outward
/// direction is returned.
fn entrances(m: &Model, level: i64, rings: &[Vec<P>], dr: &mut Draft, text: Text) -> Result<Option<P>, SheetError> {
    let doors: Vec<(P, P, f64, f64)> = rows(
        m,
        "SELECT w.ax, w.ay, w.bx, w.by, o.along, o.width FROM opening o JOIN wall w ON w.id=o.wall
         WHERE w.level=?1 AND o.kind='door' AND w.bulge=0 ORDER BY o.width DESC, o.id",
        [level],
        |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get::<_, f64>(4)?, r.get::<_, f64>(5)?)),
    )?;
    let own: Vec<Vec<V2>> = rings.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect();
    let inside = |p: P| own.iter().any(|r| poly::contains(std::slice::from_ref(r), v2(p.0, p.1)));
    let mut first = None;
    for (a, b, along, width) in doors {
        let Some(u): Option<P> = unit((b.0 - a.0, b.1 - a.1)) else { continue };
        let c = (a.0 + u.0 * (along + width / 2.0), a.1 + u.1 * (along + width / 2.0));
        // an outer door has the open air within a wall's thickness on one side only
        const OFF: f64 = 0.7;
        let side = |s: f64| (c.0 - u.1 * s * OFF, c.1 + u.0 * s * OFF);
        let n = match (inside(side(1.0)), inside(side(-1.0))) {
            (false, true) => (-u.1, u.0),
            (true, false) => (u.1, -u.0),
            _ => continue,
        };
        let Some(face) = rings.iter().filter_map(|r| hit(c, n, r)).min_by(|p, q| {
            (p.0 - c.0).hypot(p.1 - c.1).total_cmp(&(q.0 - c.0).hypot(q.1 - c.1))
        }) else {
            continue;
        };
        dr.head(face, (-n.0, -n.1), 4.0, 4.0);
        if first.is_none() {
            first = Some(n);
            let word = text("dset.site.entrance");
            let by = if n.0.abs() > 0.7 { text_w(&word, H) / 2.0 + 5.5 } else { H / 2.0 + 5.5 };
            let by = dr.mm(by);
            dr.text((face.0 + n.0 * by, face.1 + n.1 * by), 0.0, &word);
        }
    }
    Ok(first)
}

// ---------- foundation ----------

/// Kinds of structural bodies that are foundations.
pub(super) fn is_foundation(kind: &str) -> bool {
    kind == "raft" || kind.contains("footing")
}

/// Size of every footing of a level and the level of its underside, beside it, clear of the walls.
pub(super) fn footing_sizes(m: &Model, level: i64, prims: &[ViewPrim], dr: &mut Draft, text: Text) -> Result<(), SheetError> {
    let units = dr.units;
    let mm = |v: f64| format_length(v, units);
    let sep = text("dset.area.decimal");
    let mut room = super::dset_notes::Room::of_plan(prims, dr.scale);
    // half a two-line size on paper with its clearance
    let half = |dr: &Draft, s: &str| -> P {
        let w = s.lines().map(|l| text_w(l, H)).fold(0.0, f64::max);
        (dr.mm(w / 2.0 + 0.6), dr.mm(H * 2.5 / 2.0 + 0.4))
    };
    let base = m.level_list().map_err(me)?.iter().find(|l| l.0 == level).map_or(0.0, |l| l.2);
    let strips: Vec<(P, P, f64, f64, f64)> = rows(m, "SELECT ax, ay, bx, by, width, depth, top_offset FROM strip_footing WHERE level=?1 ORDER BY id", [level], |r| {
        Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, f64>(6)?))
    })?;
    let mid = {
        let n = strips.len().max(1) as f64;
        strips.iter().fold((0.0, 0.0), |s: P, (a, b, ..): &(P, P, f64, f64, f64)| {
            (s.0 + (a.0 + b.0) / 2.0 / n, s.1 + (a.1 + b.1) / 2.0 / n)
        })
    };
    for (a, b, w, h, top) in strips {
        let Some(u) = unit((b.0 - a.0, b.1 - a.1)) else { continue };
        let s = format!("{} x {}\n{}", mm(w), mm(h), elev_text(base + top - h, &sep, units));
        // a third along: the middle is where axes and other marks meet; on the building's side
        let mut n = (-u.1, u.0);
        if (mid.0 - a.0) * n.0 + (mid.1 - a.1) * n.1 < 0.0 {
            n = (-n.0, -n.1);
        }
        let (along, high) = half(&*dr, &s);
        let own = (along * u.0.abs() + high * u.1.abs(), along * u.1.abs() + high * u.0.abs());
        let by = w / 2.0 + dr.mm(H * 2.5 / 2.0 + 1.5);
        let ways: Vec<(P, P)> = [by, -by]
            .iter()
            .flat_map(|by| [0.3, 0.7, 0.5, 0.2, 0.8, 0.4, 0.6].map(|t| (*by, t)))
            .map(|(by, t)| {
                let at = lerp(a, b, t);
                let at = (at.0 + n.0 * by, at.1 + n.1 * by);
                (at, at)
            })
            .collect();
        if let Some((at, _)) = room.one(own, ways) {
            dr.text(at, upright(u), &s);
        }
    }
    let pads: Vec<(i64, P)> = rows(m, "SELECT id, x, y FROM iso_footing WHERE level=?1 ORDER BY id", [level], |r| {
        Ok((r.get::<_, i64>(0)?, (r.get(1)?, r.get(2)?)))
    })?;
    for (id, at) in pads {
        let f = m.footing(id).map_err(me)?;
        let Some(first) = f.steps.first() else { continue };
        // a footing under a column ends at the column's foot
        let top = match f.column {
            Some(c) => m.column(c).map_err(me)?.base_offset,
            None => f.top_offset,
        };
        let h: f64 = f.steps.iter().map(|s| s.h).sum();
        let s = format!("{} x {} x {}\n{}", mm(first.w), mm(first.l), mm(h), elev_text(base + top - h, &sep, units));
        // the outline of the pad as drawn, however it is turned
        let ring = prims.iter().filter_map(|p| match p {
            ViewPrim::Edge { table: "iso_footing", element, a, b, .. } if *element == id => Some([*a, *b]),
            _ => None,
        });
        let r = first.l.min(first.w) / 2.0;
        let pad = ring.flatten().fold([at.0 - r, at.1 - r, at.0 + r, at.1 + r], |m, q| [m[0].min(q.0), m[1].min(q.1), m[2].max(q.0), m[3].max(q.1)]);
        let own = half(&*dr, &s);
        let ways = super::dset_notes::Room::about(pad, own, [1.0, 4.0, 9.0, 15.0].map(|g| dr.mm(g)));
        if let Some((to, end)) = room.one(own, ways) {
            dr.text(to, 0.0, &s);
            let from = (end.0.clamp(to.0 - own.0, to.0 + own.0), end.1.clamp(to.1 - own.1, to.1 + own.1));
            // a size that had to stand off points to its pad
            if (from.0 - end.0).hypot(from.1 - end.1) > dr.mm(3.0) {
                dr.line(vec![from, end], THIN);
            }
        }
    }
    Ok(())
}

// ---------- services ----------

/// A run shorter than this gets no label, m.
const LABEL_RUN: f64 = 1.5;

/// Size of a service run: `DN50`, `400 x 200`, `D160`, in the sheet's units.
fn run_size(shape: &str, w: f64, h: f64, dn: Option<i64>, units: LengthUnits) -> String {
    let mm = |v: f64| format_length(v, units);
    match dn {
        Some(d) if d > 0 => format!("DN{d}"),
        _ if shape == "round" => format!("D{}", mm(w.max(h))),
        _ => format!("{} x {}", mm(w), mm(h)),
    }
}

/// The box of a label turned with its run: centre, direction of the text, half length and height.
#[derive(Clone, Copy)]
struct Turned {
    at: P,
    along: P,
    half: f64,
    tall: f64,
}

impl Turned {
    /// The segment passes through the box grown by `by`.
    fn crossed(&self, s: (P, P), by: f64) -> bool {
        let local = |p: P| {
            let d = (p.0 - self.at.0, p.1 - self.at.1);
            (d.0 * self.along.0 + d.1 * self.along.1, d.1 * self.along.0 - d.0 * self.along.1)
        };
        let (w, h) = (self.half + by, self.tall + by);
        super::dset_notes::hits((local(s.0), local(s.1)), [-w, -h, w, h])
    }

    fn overlaps(&self, o: &Turned) -> bool {
        let corner = |x: f64, y: f64| {
            let (a, x, y) = (o.along, x * o.half, y * o.tall);
            (o.at.0 + a.0 * x - a.1 * y, o.at.1 + a.1 * x + a.0 * y)
        };
        let ring = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        // an edge of the other runs through this box, or one box holds the other's centre
        (0..4).any(|k| self.crossed((ring[k], ring[(k + 1) % 4]), 0.0))
            || self.crossed((o.at, (o.at.0 + 1e-3, o.at.1)), 0.0)
            || o.crossed((self.at, (self.at.0 + 1e-3, self.at.1)), 0.0)
    }
}

/// Runs of `domain` on a level: their ids; size, system and level are written beside a long
/// stretch of each, where they lie on no run and no other label.
pub(super) fn runs(m: &Model, level: i64, domain: &str, dr: &mut Draft, text: Text) -> Result<Vec<i64>, SheetError> {
    type Row = (i64, String, f64, f64, Option<i64>, String, Option<String>);
    let all: Vec<Row> = rows(
        m,
        "SELECT r.id, r.shape, r.w, r.h, r.dn, r.points, s.name FROM mep_run r LEFT JOIN mep_system s ON s.id=r.system
         WHERE r.level=?1 AND r.domain=?2 ORDER BY r.id",
        rusqlite::params![level, domain],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
    )?;
    let sep = text("dset.area.decimal");
    // every stretch drawn, with half its width: a label of one run must not cover another
    let drawn: Vec<(P, P, f64)> = all
        .iter()
        .filter_map(|r| Some((ddc_model::parse_points(&r.5)?, r.2.max(r.3) / 2.0)))
        .flat_map(|(p, half)| p.windows(2).map(|s| ((s[0].0, s[0].1), (s[1].0, s[1].1), half)).collect::<Vec<_>>())
        .collect();
    let mut taken: Vec<Turned> = vec![];
    let mut ids = vec![];
    for (id, shape, w, h, dn, pts, system) in all {
        ids.push(id);
        let Some(pts) = ddc_model::parse_points(&pts) else {
            continue;
        };
        let len = |s: &[(f64, f64, f64)]| (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
        let mut long: Vec<&[(f64, f64, f64)]> = pts.windows(2).filter(|s| len(s) >= LABEL_RUN).collect();
        long.sort_by(|a, b| len(b).total_cmp(&len(a)));
        let size = run_size(&shape, w, h, dn, dr.units);
        let system = system.unwrap_or_default();
        // further out, with a leader, only where no stretch has room beside it
        let spot = [0.0, H + 1.5, 2.0 * (H + 1.5)].into_iter().find_map(|lift| {
            long.iter().find_map(|s| {
                let (a, b) = ((s[0].0, s[0].1), (s[1].0, s[1].1));
                let what = [size.clone(), system.clone(), elev_text((s[0].2 + s[1].2) / 2.0, &sep, dr.units)];
                let what = what.iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join(", ");
                let u = unit((b.0 - a.0, b.1 - a.1))?;
                let rot = upright(u);
                let r = rot.to_radians();
                let (along, up) = ((r.cos(), r.sin()), (-r.sin(), r.cos()));
                let (half, tall) = (dr.mm(text_w(&what, H) / 2.0), dr.mm(H / 2.0));
                // a quarter along, above the line: room names and door marks gather at the middle
                let first = (0.25f64).max((half / len(s)).min(0.5));
                let by = w.max(h) / 2.0 + dr.mm(H / 2.0 + 1.0 + lift);
                [first, 0.5, 1.0 - first, 0.12, 0.88].into_iter().find_map(|f| {
                    let on = lerp(a, b, f);
                    [1.0, -1.0].into_iter().find_map(|side: f64| {
                        let at = (on.0 + up.0 * by * side, on.1 + up.1 * by * side);
                        let bx = Turned { at, along, half, tall };
                        let free = taken.iter().all(|t| !bx.overlaps(t)) && drawn.iter().all(|l| !bx.crossed((l.0, l.1), l.2));
                        free.then(|| (on, at, bx, rot, what.clone(), lift))
                    })
                })
            })
        });
        // nothing free: the sheet's list of pipes and ducts still has the run
        let Some((on, at, bx, rot, what, lift)) = spot else {
            continue;
        };
        if lift > 0.0 {
            dr.line(vec![on, at], THIN);
        }
        taken.push(bx);
        dr.text(at, rot, &what);
    }
    Ok(ids)
}

// ---------- stair ----------

/// Number and size of the risers of the stairs inside `c`, along the flight on its free side.
pub(super) fn stair_sizes(m: &Model, level: i64, c: [f64; 4], d: &PlanView, dr: &mut Draft, text: Text) -> Result<(), SheetError> {
    let units = dr.units;
    let len = |v: f64| format_length(v, units);
    for id in m.stairs(level).map_err(me)? {
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for p in &d.prims {
            if let ViewPrim::Edge { table: "stair", element, class, a, b: e } = p {
                // one that cannot be built has no risers to count
                if *element == id && *class != LineClass::Unbuilt {
                    for q in [a, e] {
                        b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
                    }
                }
            }
        }
        let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        if !(mid.0 > c[0] && mid.0 < c[2] && mid.1 > c[1] && mid.1 < c[3]) {
            continue;
        }
        let q = m.stair_quantities(id).map_err(me)?;
        let s = text("dset.stair.risers")
            .replace("{n}", &q.risers.to_string())
            .replace("{rise}", &len(q.riser))
            .replace("{going}", &len(q.tread));
        let tall = b[3] - b[1] > b[2] - b[0];
        let by = dr.mm(H / 2.0 + 1.5);
        let across = dr.mm(H / 2.0);
        // both edges of the figures, not only their middle line
        let walled = |p: P| {
            [-across, 0.0, across].iter().any(|t| {
                let q = if tall { (p.0 + t, p.1) } else { (p.0, p.1 + t) };
                d.prims.iter().any(|x| matches!(x, ViewPrim::Cut { ring, .. } if super::dset_content::in_ring(q, ring)))
            })
        };
        let fits = |p: P| p.0 - by > c[0] && p.0 + by < c[2] && p.1 - by > c[1] && p.1 + by < c[3];
        // the note and the box a door, window or room tag may take beside it
        let long = dr.mm(text_w(&s, H) / 2.0);
        let half = if tall { (dr.mm(H / 2.0 + 8.0), long + dr.mm(4.5)) } else { (long + dr.mm(8.0), dr.mm(H / 2.0 + 4.5)) };
        let tagged = |p: P| d.prims.iter().any(|x| matches!(x, ViewPrim::Tag { tag } if (tag.head.0 - p.0).abs() < half.0 && (tag.head.1 - p.1).abs() < half.1));
        let spots = match tall {
            true => [(b[0] - by, mid.1), (b[2] + by, mid.1)],
            false => [(mid.0, b[3] + by), (mid.0, b[1] - by)],
        };
        let free = |p: &P| fits(*p) && !walled(*p);
        let whole = |p: &P| if tall { p.1 - long > c[1] && p.1 + long < c[3] } else { p.0 - long > c[0] && p.0 + long < c[2] };
        let run = if tall { b[3] - b[1] } else { b[2] - b[0] };
        let mut slid = [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0].into_iter().flat_map(|t: f64| {
            let by = t * run / 6.0;
            spots.map(|p| if tall { (p.0, p.1 + by) } else { (p.0 + by, p.1) })
        });
        if let Some(at) = slid.find(|p| free(p) && whole(p) && !tagged(*p)).or_else(|| spots.into_iter().find(free)) {
            dr.text(at, if tall { 90.0 } else { 0.0 }, &s);
        }
    }
    Ok(())
}

// ---------- junctions ----------

/// The layer thicknesses of the walls: a section that meets a wall at an angle shows its layers wider.
#[derive(Default)]
pub(super) struct Thick(BTreeMap<(i64, String), Vec<f64>>);

impl Thick {
    pub fn read(m: &Model) -> Result<Thick, SheetError> {
        let all = rows(m, "SELECT w.id, l.material, l.thickness FROM wall w JOIN wall_type_layer l ON l.wtype=w.wtype", [], |r| {
            Ok(((r.get::<_, i64>(0)?, r.get::<_, String>(1)?), r.get::<_, f64>(2)?))
        })?;
        let mut out = Thick::default();
        for (key, t) in all {
            out.0.entry(key).or_default().push(t);
        }
        Ok(out)
    }

    /// Thickness of the layer of `material` in `wall` that a section shows `seen` wide.
    pub fn of(&self, wall: i64, material: &str, seen: f64) -> f64 {
        let own = self.0.get(&(wall, material.to_string())).into_iter().flatten().copied();
        own.min_by(|a, b| (a - seen).abs().total_cmp(&(b - seen).abs())).unwrap_or(seen)
    }
}

/// A layer of a cut roof inside a junction.
pub(super) struct Band {
    pub material: String,
    pub thickness: f64,
    pub ring: Vec<P>,
}

/// Cuts the roofs of a junction into the layers of their type, top to bottom, and takes out of
/// the walls what lies inside a roof. Only a roof with one slope inside `c` is split. Returns the
/// layers to name.
pub(super) fn roof_layers(m: &Model, prims: &mut Vec<ViewPrim>, c: [f64; 4]) -> Result<Vec<Band>, SheetError> {
    let frame = [v2(c[0], c[1]), v2(c[2], c[1]), v2(c[2], c[3]), v2(c[0], c[3])];
    let mut named = vec![];
    let mut bodies: Vec<Vec<V2>> = vec![];
    let mut out = vec![];
    for p in std::mem::take(prims) {
        let ViewPrim::SectionCut { table: "roof", element, ref rings, .. } = p else {
            out.push(p);
            continue;
        };
        let ring: Vec<V2> = rings.iter().map(|p| v2(p.0, p.1)).collect();
        bodies.push(ring.clone());
        let seen = poly::clip_convex(&ring, &frame);
        let layers = rows(
            m,
            "SELECT l.material, l.thickness FROM roof r JOIN slab_type_layer l ON l.stype=r.stype WHERE r.id=?1 ORDER BY l.pos",
            [element],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)),
        )?;
        let Some((n, top)) = top_face(&seen, &frame).filter(|_| !layers.is_empty()) else {
            out.push(p);
            continue;
        };
        let mut at = 0.0;
        for (material, t) in layers {
            // clip_half keeps n·p <= c: below the layer's top, then above its underside
            let band = poly::clip_half(&poly::clip_half(&seen, n, top - at), v2(-n.x, -n.y), -(top - at - t));
            at += t;
            if band.len() < 3 || poly::area(&band).abs() < 1e-6 {
                continue;
            }
            let ring: Vec<P> = band.iter().map(|p| (p.x, p.y)).collect();
            named.push(Band { material: material.clone(), thickness: t, ring: ring.clone() });
            out.push(ViewPrim::SectionCut {
                table: "roof",
                element,
                material,
                rings: ring,
                holes: vec![],
            });
        }
    }
    for p in out {
        let ViewPrim::SectionCut { table: "wall", element, ref material, ref rings, ref holes } = p else {
            prims.push(p);
            continue;
        };
        let ring: Vec<V2> = rings.iter().map(|p| v2(p.0, p.1)).collect();
        let hits: Vec<Vec<V2>> = bodies.iter().filter(|b| touches(&ring, b)).cloned().collect();
        let cut = (!hits.is_empty() && holes.is_empty()).then(|| poly::subtract(&[ring], &hits)).flatten();
        let Some(pieces) = cut else {
            prims.push(p);
            continue;
        };
        for (outer, inner) in pieces {
            let plain = |r: &Vec<V2>| r.iter().map(|p| (p.x, p.y)).collect::<Vec<P>>();
            prims.push(ViewPrim::SectionCut {
                table: "wall",
                element,
                material: material.clone(),
                rings: plain(&outer),
                holes: inner.iter().map(plain).collect(),
            });
        }
    }
    Ok(named)
}

fn touches(a: &[V2], b: &[V2]) -> bool {
    let bb = |r: &[V2]| {
        r.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
            [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
        })
    };
    let (a, b) = (bb(a), bb(b));
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Outward normal of the upper face of a cut roof and its offset; None: more than one slope or
/// no such face. Edges on the crop `frame` are not the roof's own.
fn top_face(ring: &[V2], frame: &[V2; 4]) -> Option<(V2, f64)> {
    let s = poly::area(ring).signum();
    let on_frame = |a: V2, b: V2| {
        let near = |u: f64, v: f64, w: f64| (u - w).abs() < 1e-6 && (v - w).abs() < 1e-6;
        near(a.x, b.x, frame[0].x) || near(a.x, b.x, frame[2].x) || near(a.y, b.y, frame[0].y) || near(a.y, b.y, frame[2].y)
    };
    let mut best: Option<(V2, f64)> = None;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let l = (b.x - a.x).hypot(b.y - a.y);
        if l < 1e-3 || on_frame(a, b) {
            continue;
        }
        let n = v2((b.y - a.y) / l * s, -(b.x - a.x) / l * s);
        if n.y < 0.2 {
            continue;
        }
        match best {
            Some((m, _)) if m.x * n.x + m.y * n.y < 0.9999 => return None,
            Some(_) => {}
            None => best = Some((n, n.x * a.x + n.y * a.y)),
        }
    }
    best
}

#[cfg(test)]
mod run_label_tests {
    use super::*;

    /// Two pipes side by side are labelled apart, neither label on a pipe.
    #[test]
    fn labels_of_neighbouring_pipes_do_not_cover_each_other() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let s = m.add_mep_system("Heating", ddc_model::SystemKind::Heating).unwrap();
        for y in [0.0, 0.15] {
            let pts = vec![(0.0, y, 2.5), (6.0, y, 2.5)];
            m.add_mep_run(&ddc_model::RunSpec::pipe(s, l, ddc_model::PipeMaterial::Steel, 50, pts).unwrap()).unwrap();
        }
        let mut dr = Draft::new(l, 100.0, LengthUnits::Metric);
        runs(&m, l, "pipe", &mut dr, &|_| ".".into()).unwrap();
        let at: Vec<(P, f64)> = dr
            .out
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Anno { item: Anno { shape: AnnoShape::Text(n), .. } } => Some((n.pos, text_w(&n.text, H) * 0.1)),
                _ => None,
            })
            .collect();
        assert_eq!(at.len(), 2, "{at:?}");
        let ((a, w), (b, _)) = (at[0], at[1]);
        assert!((a.0 - b.0).abs() >= w || (a.1 - b.1).abs() >= 0.25, "{at:?}");
    }

    /// A pipe at any angle keeps its label: the run itself does not crowd it out.
    #[test]
    fn a_slanted_pipe_is_labelled() {
        for end in [(4.0, 4.0), (6.0, 2.2), (2.0, 6.0), (-4.0, 4.0)] {
            let mut m = Model::open(":memory:").unwrap();
            let l = m.add_level("L1", 0.0).unwrap();
            let s = m.add_mep_system("Heating", ddc_model::SystemKind::Heating).unwrap();
            let pts = vec![(0.0, 0.0, 2.5), (end.0, end.1, 2.5)];
            m.add_mep_run(&ddc_model::RunSpec::pipe(s, l, ddc_model::PipeMaterial::Steel, 50, pts).unwrap()).unwrap();
            let mut dr = Draft::new(l, 100.0, LengthUnits::Metric);
            runs(&m, l, "pipe", &mut dr, &|_| ".".into()).unwrap();
            assert_eq!(dr.out.len(), 1, "{end:?}: the label, beside the run and without a leader");
        }
    }
}
