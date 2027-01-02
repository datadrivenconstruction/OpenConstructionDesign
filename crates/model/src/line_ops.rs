// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Split, trim, extend and offset of the line elements that are not walls: one plan curve type
//! for all of them, and the parts of an element that follow a cut. Walls keep their own code and
//! take part here as a boundary or as the other side of a corner.

use super::*;
use crate::curtain::{CurtainSpec, GridLines, LineSections};
use ddc_geom::{V2, V3};

type P3 = (f64, f64, f64);

/// Element tables with a line axis, walls aside.
pub const LINE_KINDS: [&str; 10] = [
    "beam",
    "brace",
    "mep_run",
    "railing",
    "strip_footing",
    "curtain_wall",
    "room_sep",
    "grid",
    "ref_plane",
    "ramp",
];

/// An element picked at a plan point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineAt {
    pub of: Target,
    pub at: P,
}

/// Axis of a line element: a polyline, or one arc (`bulge` is not 0, two points). `z` is as
/// stored in the element's table; stations are plan lengths from the first point.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub pts: Vec<P3>,
    pub bulge: f64,
}

/// A boundary: the endless line or the full circle of the picked piece.
enum Cut {
    Line(P, P),
    Arc(ArcAxis),
}

fn why<T>(key: &'static str, what: impl Into<String>) -> Result<T, Error> {
    me(ModifyError::Line(key, what.into()))
}

/// English text of a [`ModifyError::Line`]; the app has the same keys as `modify_ops.line.<key>`.
pub(super) fn why_text(key: &str, what: &str) -> String {
    match key {
        "not_line" => format!("{what} has no line axis that can be cut"),
        "follow" => format!("the grid move would break {what}: nothing was changed"),
        "hosted" => format!("it follows its host ({what}): change the host or detach it first"),
        "steel" => format!("it is joined by steel connection {what}: delete the connection first"),
        "load" => "it carries loads or analysis settings: remove them first".into(),
        "rebar" => format!("reinforcement set {what} cannot be divided at the cut: delete it first"),
        "brace_curved" => "braces are attached to this curved beam".into(),
        "brace_out" => format!("brace {what} would no longer touch the beam"),
        "curtain_edit" => "the grid of this curtain wall was edited by hand: reset it first".into(),
        "curtain_panel" => format!("the {what} of this curtain wall would be cut or lost"),
        "rule" => format!("constraint {what} holds it: remove the constraint first"),
        "bool_shared" => format!("a part of this body also shapes {what}: select both and move them together"),
        "ramp_landing" => "a ramp with landings or turns is not one line".into(),
        "vertical" => "it has no length in plan".into(),
        "curved" => "it is an arc: only straight lines can be aligned".into(),
        "already" => "it already ends on the boundary".into(),
        "no_cross" => "the picked lines do not meet".into(),
        "at_end" => "the cut is at an end".into(),
        "bend" => "the cut is at a bend or on a vertical part".into(),
        "mep_joined" => format!("this end is joined to run {what}: detach it first"),
        "mep_tap" => format!("run {what} branches off the part that would be removed"),
        "unite_line" => format!("{what} does not lie on one line or one circle with the first"),
        "unite_overlap" => format!("{what} overlaps the others or stands between them"),
        "unite_circle" => "together they would close the circle".into(),
        "unite_type" => format!("{what} has another wall type"),
        "unite_height" => format!("{what} has another level, base or height"),
        "unite_side" => format!("{what} has another location line or lean, or its layers run the other way"),
        "unite_top" => format!("the top or the elevation of {what} is shaped or attached differently"),
        "unite_state" => format!("{what} belongs to another phase, option or group"),
        "unite_carries" => format!("{what} has other reinforcement, loads, footings or mouldings"),
        _ => format!("{key} {what}"),
    }
}

/// Parameter of the crossing on `a + d*t` with the endless line `q + e*s`.
fn crossing(a: P, d: P, q: P, e: P) -> Option<f64> {
    let den = cross(d, e);
    if den.abs() <= 1e-9 * len(d) * len(e) {
        return None;
    }
    Some(cross(sub(q, a), e) / den)
}

fn lerp3(a: P3, b: P3, t: f64) -> P3 {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

fn xy(p: P3) -> P {
    (p.0, p.1)
}

fn tol() -> f64 {
    Tol::default().length
}

impl Line {
    fn seg(a: P, b: P) -> Line {
        Line {
            pts: vec![(a.0, a.1, 0.0), (b.0, b.1, 0.0)],
            bulge: 0.0,
        }
    }

    /// The arc of an arc line.
    pub fn arc(&self) -> Option<ArcAxis> {
        if self.bulge == 0.0 {
            return None;
        }
        let (a, b) = (self.pts.first()?, self.pts.last()?);
        ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), self.bulge, Tol::default()).ok()
    }

    /// Station of every point.
    fn stations(&self) -> Vec<f64> {
        let mut s = 0.0;
        let mut out = vec![0.0];
        for w in self.pts.windows(2) {
            s += len(sub(xy(w[1]), xy(w[0])));
            out.push(s);
        }
        out
    }

    /// Plan length.
    pub fn plan_len(&self) -> f64 {
        match self.arc() {
            Some(a) => a.length(),
            None => self.stations().last().copied().unwrap_or(0.0),
        }
    }

    /// Segment of station `s`; the first and the last one go on past their end, a vertical
    /// segment has no stations.
    fn seg_of(&self, st: &[f64], s: f64) -> Option<usize> {
        let flat: Vec<usize> = (0..st.len() - 1).filter(|&i| st[i + 1] - st[i] > EPS).collect();
        let hit = flat.iter().copied().find(|&i| s <= st[i + 1]);
        hit.or(flat.last().copied())
    }

    /// Point at station `s`; past an end it lies on the extension.
    pub fn point(&self, s: f64) -> P3 {
        let (a, b) = (self.pts[0], self.pts[self.pts.len() - 1]);
        let l = self.plan_len();
        if s == 0.0 {
            return a;
        }
        if s == l {
            return b;
        }
        if let Some(arc) = self.arc() {
            let q = arc.point_at(s);
            return (q.x, q.y, a.2 + (b.2 - a.2) * s / l);
        }
        let st = self.stations();
        match self.seg_of(&st, s) {
            Some(i) => {
                let t = (s - st[i]) / (st[i + 1] - st[i]);
                lerp3(self.pts[i], self.pts[i + 1], t)
            }
            None => a,
        }
    }

    /// Station of the point of the line nearest to `p`, within the line.
    pub fn station(&self, p: P) -> f64 {
        if let Some(a) = self.arc() {
            return a.param_of(v2(p.0, p.1)).clamp(0.0, a.length());
        }
        let st = self.stations();
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.pts.windows(2).enumerate() {
            let (a, d) = (xy(w[0]), sub(xy(w[1]), xy(w[0])));
            let l = len(d);
            if l <= EPS {
                continue;
            }
            let t = (dot(sub(p, a), d) / (l * l)).clamp(0.0, 1.0);
            let dist = len(sub(p, add(a, scale(d, t))));
            if dist < best.0 {
                best = (dist, st[i] + t * l);
            }
        }
        best.1
    }

    /// Plan distance from `p` to the line.
    pub fn distance(&self, p: P) -> f64 {
        len(sub(p, xy(self.point(self.station(p)))))
    }

    /// The straight piece nearest to `p`; the chord of an arc.
    pub fn piece(&self, p: P) -> (P, P) {
        let st = self.stations();
        let i = match self.bulge != 0.0 {
            true => 0,
            false => self.seg_of(&st, self.station(p)).unwrap_or(0),
        };
        (xy(self.pts[i]), xy(self.pts[i + 1]))
    }

    /// True when `p` is on the left of the line.
    pub fn left_of(&self, p: P) -> bool {
        if let Some(a) = self.arc() {
            let inside = (v2(p.0, p.1) - a.center).len() < a.radius;
            return inside == (a.sweep > 0.0);
        }
        let (a, b) = self.piece(p);
        cross(sub(b, a), sub(p, a)) > 0.0
    }

    /// The part between two stations; a station outside 0..length extends that end.
    pub fn part(&self, s0: f64, s1: f64) -> Line {
        let l = self.plan_len();
        if let Some(a) = self.arc() {
            let b = (a.sweep * (s1 - s0) / l / 4.0).tan();
            let bulge = if b.abs() < ddc_geom::arc::MIN_BULGE { 0.0 } else { b };
            return Line {
                pts: vec![self.point(s0), self.point(s1)],
                bulge,
            };
        }
        let st = self.stations();
        let n = self.pts.len();
        let (from, to) = (s0.abs() <= EPS, (s1 - l).abs() <= EPS);
        let mut pts = vec![if from { self.pts[0] } else { self.point(s0) }];
        for i in 1..n - 1 {
            if (from || st[i] > s0 + EPS) && (to || st[i] < s1 - EPS) {
                pts.push(self.pts[i]);
            }
        }
        pts.push(if to { self.pts[n - 1] } else { self.point(s1) });
        Line { pts, bulge: 0.0 }
    }

    /// The piece of this line at `p` as a boundary.
    fn cut(&self, p: P) -> Cut {
        match self.arc() {
            Some(a) => Cut::Arc(a),
            None => {
                let (a, b) = self.piece(p);
                Cut::Line(a, b)
            }
        }
    }

    /// Stations where the line or its extension meets the boundary; None: parallel.
    fn hits(&self, c: &Cut) -> Option<Vec<f64>> {
        if let Some(a) = self.arc() {
            let pts = match c {
                Cut::Line(p, q) => line_circle(*p, *q, a.center, a.radius),
                Cut::Arc(b) => circle_circle(a.center, a.radius, b.center, b.radius),
            };
            let (l, turn) = (a.length(), std::f64::consts::TAU * a.radius);
            let mut out = vec![];
            for p in pts {
                let s = a.param_of(p);
                for k in [-1.0, 0.0, 1.0] {
                    let x = s + k * turn;
                    if x > l - turn + EPS && x < turn - EPS {
                        out.push(x);
                    }
                }
            }
            return Some(out);
        }
        let st = self.stations();
        let last = st.len() - 2;
        let mut out: Vec<f64> = vec![];
        let mut parallel = matches!(c, Cut::Line(..));
        for i in 0..=last {
            let (a, b) = (xy(self.pts[i]), xy(self.pts[i + 1]));
            let d = sub(b, a);
            if len(d) <= EPS {
                continue;
            }
            let ts: Vec<f64> = match c {
                Cut::Line(p, q) => crossing(a, d, *p, sub(*q, *p)).into_iter().collect(),
                Cut::Arc(r) => line_circle(a, b, r.center, r.radius)
                    .into_iter()
                    .map(|x| dot(sub((x.x, x.y), a), d) / dot(d, d))
                    .collect(),
            };
            parallel &= ts.is_empty();
            for t in ts {
                let s = st[i] + t * len(d);
                let on = (t >= -1e-9 || i == 0) && (t <= 1.0 + 1e-9 || i == last);
                if on && !out.iter().any(|o| (o - s).abs() <= 1e-9) {
                    out.push(s);
                }
            }
        }
        (!parallel).then_some(out)
    }

    /// Stations to keep when the line is cut or extended at one of `hits`. A crossing inside the
    /// line keeps the clicked side, else the nearest end goes to the boundary.
    fn keep(&self, hits: &[f64], click: P) -> Result<(f64, f64), Error> {
        let (l, e) = (self.plan_len(), tol());
        let c = self.station(click);
        let inside = hits.iter().copied().filter(|s| *s > e && *s < l - e);
        if let Some(h) = inside.min_by(|a, b| (a - c).abs().total_cmp(&(b - c).abs())) {
            if (h - c).abs() < e {
                return me(ModifyError::OnBoundary);
            }
            return Ok(if c < h { (0.0, h) } else { (h, l) });
        }
        if hits.iter().any(|s| s.abs() <= e || (s - l).abs() <= e) {
            return Ok((0.0, l));
        }
        let over = |s: f64| if s < 0.0 { -s } else { s - l };
        match hits.iter().copied().min_by(|a, b| over(*a).total_cmp(&over(*b))) {
            Some(s) if s < 0.0 => Ok((s, l)),
            Some(s) => Ok((0.0, s)),
            None => why("no_cross", ""),
        }
    }

    /// Parallel curve at `d` to the left (< 0: to the right); None when a piece would turn over.
    pub fn offset(&self, d: f64) -> Option<Line> {
        if let Some(a) = self.arc() {
            // the left side of a counter-clockwise arc faces the centre
            let k = (a.radius - if a.sweep > 0.0 { d } else { -d }) / a.radius;
            if k * a.radius < tol() {
                return None;
            }
            let f = |p: &P3| {
                let q = a.center + (v2(p.0, p.1) - a.center) * k;
                (q.x, q.y, p.2)
            };
            return Some(Line {
                pts: self.pts.iter().map(f).collect(),
                bulge: self.bulge,
            });
        }
        let n = self.pts.len();
        let dir = |i: usize| {
            let v = sub(xy(self.pts[i + 1]), xy(self.pts[i]));
            (len(v) > EPS).then(|| unit(v))
        };
        let mut out = vec![];
        for (i, p) in self.pts.iter().enumerate() {
            let before = (0..i).rev().find_map(dir);
            let after = (i..n - 1).find_map(dir);
            let u = before.or(after)?;
            let w = after.or(before)?;
            let a = add(xy(*p), scale(left(u), d));
            let q = match crossing(a, u, add(xy(*p), scale(left(w), d)), w) {
                Some(t) => add(a, scale(u, t)),
                None => a,
            };
            out.push((q.0, q.1, p.2));
        }
        for (a, b) in self.pts.windows(2).zip(out.windows(2)) {
            let (v, w) = (sub(xy(a[1]), xy(a[0])), sub(xy(b[1]), xy(b[0])));
            if len(v) > EPS && (dot(v, w) <= 0.0 || len(w) < tol()) {
                return None;
            }
        }
        Some(Line { pts: out, bulge: 0.0 })
    }
}

fn line_circle(a: P, b: P, c: V2, r: f64) -> Vec<V2> {
    let u = unit(sub(b, a));
    let rel = sub((c.x, c.y), a);
    let (t, h) = (dot(rel, u), cross(u, rel));
    let k = r * r - h * h;
    if k < -1e-12 * r * r {
        return vec![];
    }
    let k = k.max(0.0).sqrt();
    let at = |t: f64| v2(a.0 + u.0 * t, a.1 + u.1 * t);
    if k < EPS {
        vec![at(t)]
    } else {
        vec![at(t - k), at(t + k)]
    }
}

fn circle_circle(c: V2, r: f64, d: V2, q: f64) -> Vec<V2> {
    let v = d - c;
    let l = v.len();
    if l < EPS {
        return vec![];
    }
    let x = (l * l + r * r - q * q) / (2.0 * l);
    let k = r * r - x * x;
    if k < -1e-12 * r * r {
        return vec![];
    }
    let (u, k) = (v * (1.0 / l), k.max(0.0).sqrt());
    let (m, n) = (c + u * x, v2(-u.y, u.x));
    if k < EPS {
        vec![m]
    } else {
        vec![m + n * k, m - n * k]
    }
}

fn target(table: &str, id: i64) -> Result<Target, Error> {
    match target_in(table, id) {
        Some(t) if LINE_KINDS.contains(&table) => Ok(t),
        _ => why("not_line", format!("{table} {id}")),
    }
}

/// Two-point tables: whether the axis has z and a bulge.
fn cols(table: &str) -> Option<(bool, bool)> {
    Some(match table {
        "beam" => (true, true),
        "brace" => (true, false),
        "strip_footing" | "curtain_wall" | "grid" | "wall" => (false, true),
        "room_sep" | "ref_plane" => (false, false),
        _ => return None,
    })
}

/// The stored axis points, whatever the element's shape.
fn raw_line(db: &Connection, t: Target) -> Result<Line, Error> {
    let (table, id) = table_of(t);
    let gone = || Error::Modify(ModifyError::NotFound(t));
    if let Some((z, b)) = cols(table) {
        let (az, bz) = if z { ("az", "bz") } else { ("0.0", "0.0") };
        let bulge = if b { "bulge" } else { "0.0" };
        return db
            .query_row(
                &format!("SELECT ax,ay,{az},bx,by,{bz},{bulge} FROM {table} WHERE id=?1"),
                [id],
                |r| {
                    let a = (r.get(0)?, r.get(1)?, r.get(2)?);
                    let b = (r.get(3)?, r.get(4)?, r.get(5)?);
                    Ok(Line {
                        pts: vec![a, b],
                        bulge: r.get(6)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(gone);
    }
    let text = |col: &str| -> Result<String, Error> {
        db.query_row(&format!("SELECT {col} FROM {table} WHERE id=?1"), [id], |r| r.get(0))
            .optional()?
            .ok_or_else(gone)
    };
    let pts: Vec<P3> = match table {
        "mep_run" => crate::mep::parse_points(&text("points")?)
            .ok_or_else(|| Error::Invalid(format!("run {id}: bad points")))?,
        "ramp" => crate::ramps::parse_path(&text("path")?)
            .into_iter()
            .map(|p| (p.0, p.1, 0.0))
            .collect(),
        "railing" => {
            if !exists(db, table, id)? {
                return me(ModifyError::NotFound(t));
            }
            let mut st =
                db.prepare("SELECT x,y,z FROM railing_vertex WHERE railing=?1 ORDER BY idx")?;
            let v = st
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        }
        _ => return why("not_line", format!("{table} {id}")),
    };
    Ok(Line { pts, bulge: 0.0 })
}

/// The axis of an element that can be cut, or the reason why it has none.
fn line_in(db: &Connection, t: Target) -> Result<Line, Error> {
    let (table, id) = table_of(t);
    hosted_line(db, table, id)?;
    let l = match table {
        "ramp" => ramp_line(db, id)?,
        "wall" => {
            crate::wall_spline::refuse_piece(db, id)?;
            let w = wall_row(db, id)?;
            Line { bulge: w.bulge, ..Line::seg(w.a, w.b) }
        }
        _ => raw_line(db, t)?,
    };
    if l.pts.len() < 2 || l.plan_len() <= tol() {
        return why("vertical", "");
    }
    if l.bulge != 0.0 && l.arc().is_none() {
        return me(ModifyError::Degenerate(t));
    }
    Ok(l)
}

/// A railing on a host's edge and a footing under a wall have no axis of their own.
fn hosted_line(db: &Connection, table: &str, id: i64) -> Result<(), Error> {
    let host = match table {
        "railing" => {
            return match crate::edge_host::host_of(db, id)? {
                Some((k, h)) if exists(db, k, h)? => why("hosted", format!("{k} {h}")),
                _ => Ok(()),
            }
        }
        "strip_footing" => "wall",
        _ => return Ok(()),
    };
    let h: Option<i64> = db
        .query_row(&format!("SELECT {host} FROM {table} WHERE id=?1"), [id], |r| r.get(0))
        .optional()?
        .flatten();
    match h {
        Some(h) if exists(db, host, h)? => why("hosted", format!("{host} {h}")),
        _ => Ok(()),
    }
}

/// The one flight of a straight ramp: its length follows from the rise and the slope.
fn ramp_line(db: &Connection, id: i64) -> Result<Line, Error> {
    let r = crate::ramps::layout_of(db, id)?;
    match r.flights.as_slice() {
        [f] if r.landings.is_empty() => {
            let e = f.start + f.dir * f.len;
            Ok(Line::seg((f.start.x, f.start.y), (e.x, e.y)))
        }
        _ => why("ramp_landing", ""),
    }
}

/// Writes the axis; nothing else of the element changes.
fn set_line(db: &Connection, t: Target, l: &Line) -> Result<(), Error> {
    let (table, id) = table_of(t);
    let (a, b) = (l.pts[0], l.pts[l.pts.len() - 1]);
    let finite = l.pts.iter().all(|p| [p.0, p.1, p.2].iter().all(|v| v.is_finite()));
    if l.plan_len() <= tol() || !finite {
        return me(ModifyError::Degenerate(t));
    }
    if let Some((z, arc)) = cols(table) {
        if l.pts.len() != 2 || (l.bulge != 0.0 && !arc) {
            return me(ModifyError::Degenerate(t));
        }
        if table == "wall" {
            crate::cuts::refuse_bend(db, id, l.bulge)?;
        }
        db.execute(
            &format!("UPDATE {table} SET ax=?2,ay=?3,bx=?4,by=?5 WHERE id=?1"),
            params![id, a.0, a.1, b.0, b.1],
        )?;
        if z {
            db.execute(
                &format!("UPDATE {table} SET az=?2,bz=?3 WHERE id=?1"),
                params![id, a.2, b.2],
            )?;
        }
        if arc {
            db.execute(
                &format!("UPDATE {table} SET bulge=?2 WHERE id=?1"),
                params![id, l.bulge],
            )?;
        }
        return Ok(());
    }
    match table {
        "mep_run" => {
            let old = crate::mep::read_run(db, id)?;
            let v = |p: &[P3]| p.iter().map(|q| ddc_geom::v3(q.0, q.1, q.2)).collect::<Vec<_>>();
            let roll = old.roll.map(|r| ddc_geom::mep::part_roll(&v(&old.points), r, &v(&l.pts)));
            db.execute(
                "UPDATE mep_run SET points=?2,roll=?3 WHERE id=?1",
                params![id, crate::mep::points_text(&l.pts), roll],
            )?;
        }
        "ramp" => {
            let path: Vec<P> = l.pts.iter().map(|p| xy(*p)).collect();
            db.execute(
                "UPDATE ramp SET path=?2 WHERE id=?1",
                params![id, crate::ramps::path_text(&path)],
            )?;
        }
        "railing" => {
            db.execute("DELETE FROM railing_vertex WHERE railing=?1", [id])?;
            for (i, p) in l.pts.iter().enumerate() {
                db.execute(
                    "INSERT INTO railing_vertex(railing,idx,x,y,z) VALUES (?1,?2,?3,?4,?5)",
                    params![id, i as i64, p.0, p.1, p.2],
                )?;
            }
        }
        _ => return why("not_line", format!("{table} {id}")),
    }
    Ok(())
}

/// Snapshots of the row and of what a cut rewrites with it, and the watermarks of its tables.
fn save_line(db: &Connection, s: &mut Snapshots, t: Target) -> Result<(), Error> {
    let (table, id) = table_of(t);
    s.watermark(db, table)?;
    match table {
        "railing" => s.watermark(db, "railing_vertex")?,
        "curtain_wall" => s.watermark(db, "curtain_panel")?,
        _ => {}
    }
    save(db, s, t)?;
    if table == "beam" {
        for e in ["a", "b"] {
            let sql = format!("SELECT id FROM brace WHERE host_{e}='beam' AND ref_{e}=?1");
            for x in ids(db, &sql, id)? {
                s.save(db, "brace", "id", x)?;
            }
        }
        if has_row(db, "rebar_set", "host_kind='beam' AND host=?1", &[&id])? {
            s.save(db, "rebar_set", "host", id)?;
        }
    }
    Ok(())
}

fn ids(db: &Connection, sql: &str, id: i64) -> Result<Vec<i64>, Error> {
    let mut st = db.prepare(sql)?;
    let v = st
        .query_map([id], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn has_row(
    db: &Connection,
    table: &str,
    cond: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<bool, Error> {
    if !crate::rebar::has_table(db, table)? {
        return Ok(false);
    }
    let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {cond})");
    Ok(db.query_row(&sql, args, |r| r.get(0))?)
}

/// What fixes an end of the element (`ends`: which of them would move).
fn held(db: &Connection, t: Target, ends: (bool, bool)) -> Result<(), Error> {
    let (table, id) = table_of(t);
    if table == "brace" {
        for (end, on) in [("a", ends.0), ("b", ends.1)] {
            let h: (Option<String>, Option<i64>) = db.query_row(
                &format!("SELECT host_{end},ref_{end} FROM brace WHERE id=?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if let (true, Some(k), Some(r)) = (on, h.0, h.1) {
                return why("hosted", format!("{k} {r}"));
            }
        }
    }
    if table == "curtain_wall" {
        let m = ids(
            db,
            "SELECT mass FROM mass_host WHERE kind='curtain_wall' AND ref=?1",
            id,
        )?;
        if let Some(m) = m.first() {
            return why("hosted", format!("mass {m}"));
        }
        if has_row(db, "curtain_edit", "cw=?1", &[&id])? {
            return why("curtain_edit", "");
        }
    }
    Ok(())
}

/// True when `text` names `key` and not only a longer number.
fn names(text: &str, key: &str) -> bool {
    text.match_indices(key)
        .any(|(i, _)| !text[i + key.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// What a split cannot divide between the two parts.
fn refuse_split(db: &Connection, t: Target) -> Result<(), Error> {
    let (table, id) = table_of(t);
    held(db, t, (true, true))?;
    if matches!(table, "beam" | "brace") {
        for (tb, col, key, err) in [
            ("steel_conn", "members", format!("{table}:{id}"), "steel"),
            ("an_override", "target", format!("m:{table}:{id}"), "load"),
        ] {
            if !crate::rebar::has_table(db, tb)? {
                continue;
            }
            let mut st = db.prepare(&format!("SELECT id,{col} FROM {tb} ORDER BY id"))?;
            let rows = st
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(r) = rows.iter().find(|r| names(&r.1, &key)) {
                return why(err, r.0.to_string());
            }
        }
    }
    if table == "grid" {
        let mut st = db.prepare(
            "SELECT id,walls FROM constraint_rule WHERE kind IN ('align_grid','lock_dist_grid') ORDER BY id",
        )?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let own = id.to_string();
        let held = |walls: &str| walls.split_whitespace().nth(1) == Some(own.as_str());
        if let Some(r) = rows.iter().find(|r| held(&r.1)) {
            return why("rule", r.0.to_string());
        }
    }
    Ok(())
}

/// Resolved ends of straight beams (joints and extensions applied).
fn beam_ends(db: &Connection, of: &[i64]) -> Result<HashMap<i64, (V3, V3)>, Error> {
    Ok(crate::structure::build_all(db)?
        .iter()
        .filter(|b| b.kind == "beam" && of.contains(&b.id))
        .filter_map(|b| b.m.axis_ends().map(|e| (b.id, e)))
        .collect())
}

/// What hangs on a beam, taken before the beam changes.
struct OnBeam {
    /// (brace, end letter, world point).
    braces: Vec<(i64, &'static str, V3)>,
    /// (set, layout, x of its ends from the resolved start of the beam).
    sets: Vec<(i64, String, Option<(f64, f64)>)>,
    ends: Option<(V3, V3)>,
}

fn on_beam(db: &Connection, id: i64) -> Result<OnBeam, Error> {
    let mut at: Vec<(i64, &'static str, f64)> = vec![];
    for e in ["a", "b"] {
        let mut st = db.prepare(&format!(
            "SELECT id,t_{e} FROM brace WHERE host_{e}='beam' AND ref_{e}=?1 AND t_{e} IS NOT NULL"
        ))?;
        let v = st
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<(i64, f64)>, _>>()?;
        at.extend(v.into_iter().map(|(i, t)| (i, e, t)));
    }
    let mut sets = vec![];
    if crate::rebar::has_table(db, "rebar_set")? {
        let mut st = db.prepare(
            "SELECT id,layout,ax,bx FROM rebar_set WHERE host_kind='beam' AND host=?1 ORDER BY id",
        )?;
        sets = st
            .query_map([id], |r| {
                let x: (Option<f64>, Option<f64>) = (r.get(2)?, r.get(3)?);
                Ok((r.get(0)?, r.get(1)?, x.0.zip(x.1)))
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }
    let mut out = OnBeam {
        braces: vec![],
        sets,
        ends: None,
    };
    if at.is_empty() && out.sets.is_empty() {
        return Ok(out);
    }
    out.ends = beam_ends(db, &[id])?.remove(&id);
    if !at.is_empty() {
        let Some((p, q)) = out.ends else {
            return why("brace_curved", "");
        };
        out.braces = at.into_iter().map(|(i, e, t)| (i, e, p + (q - p) * t)).collect();
    }
    Ok(out)
}

impl OnBeam {
    /// Refuses a part of the beam axis `l` that a brace does not stand on.
    fn braces_within(&self, l: &Line, (s0, s1): (f64, f64)) -> Result<(), Error> {
        let off = |p: V3| {
            let s = l.station((p.x, p.y));
            s < s0 - 1e-6 || s > s1 + 1e-6
        };
        match self.braces.iter().find(|b| off(b.2)) {
            Some(b) => why("brace_out", b.0.to_string()),
            None => Ok(()),
        }
    }

    /// Puts the braces back on the beam or on its second part, at the same points.
    fn braces_back(&self, db: &Connection, parts: &[i64]) -> Result<(), Error> {
        if self.braces.is_empty() {
            return Ok(());
        }
        let now = beam_ends(db, parts)?;
        for (b, e, p) in &self.braces {
            let hit = parts.iter().find_map(|i| {
                let (a, q) = now.get(i)?;
                let d = *q - *a;
                let t = (*p - *a).dot(d) / d.dot(d);
                (t > -1e-6 && t < 1.0 + 1e-6).then(|| (*i, t.clamp(0.0, 1.0)))
            });
            let Some((host, t)) = hit else {
                return why("brace_out", b.to_string());
            };
            db.execute(
                &format!("UPDATE brace SET ref_{e}=?2,t_{e}=?3 WHERE id=?1"),
                params![b, host, t],
            )?;
        }
        Ok(())
    }

    /// How far the resolved start of beam `id` is from the old start, along the old axis.
    fn start_shift(&self, db: &Connection, id: i64) -> Result<Option<f64>, Error> {
        let (Some((a, b)), Some((n, _))) = (self.ends, beam_ends(db, &[id])?.remove(&id)) else {
            return Ok(None);
        };
        Ok(Some((n - a).dot((b - a).normalized())))
    }

    /// Free bars measure from the start of the beam: a moved start comes off their x.
    fn shift_free(&self, db: &Connection, id: i64) -> Result<(), Error> {
        if !self.sets.iter().any(|s| s.1 == "free") {
            return Ok(());
        }
        let d = self.start_shift(db, id)?.unwrap_or(0.0);
        if d.abs() > EPS {
            for s in self.sets.iter().filter(|s| s.1 == "free") {
                db.execute("UPDATE rebar_set SET ax=ax-?2,bx=bx-?2 WHERE id=?1", params![s.0, d])?;
            }
        }
        Ok(())
    }

    /// Every set goes to the part it lies on; a set across the cut refuses.
    fn sets_to_parts(&self, db: &Connection, new: i64) -> Result<(), Error> {
        let Some(first) = self.sets.first() else {
            return Ok(());
        };
        let Some(d) = self.start_shift(db, new)? else {
            return why("rebar", first.0.to_string());
        };
        for (id, layout, x) in &self.sets {
            let Some((x0, x1)) = x.filter(|_| layout == "free") else {
                return why("rebar", id.to_string());
            };
            if x0.max(x1) <= d + EPS {
                continue;
            }
            if x0.min(x1) < d - EPS {
                return why("rebar", id.to_string());
            }
            db.execute(
                "UPDATE rebar_set SET host=?2,ax=ax-?3,bx=bx-?3 WHERE id=?1",
                params![id, new, d],
            )?;
        }
        Ok(())
    }
}

/// Copies the rows of `table` that name (kind, id) so that they name the second part too.
pub(super) fn dup_side(
    db: &Connection,
    s: &mut Snapshots,
    table: &str,
    (kind_col, ref_col): (&str, &str),
    (kind, id, new): (&str, i64, i64),
) -> Result<(), Error> {
    if !has_row(db, table, &format!("{kind_col}=?1 AND {ref_col}=?2"), &[&kind, &id])? {
        return Ok(());
    }
    s.watermark(db, table)?;
    let cols: Vec<String> = {
        let mut st = db.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
        let v = st
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        v.into_iter().filter(|c| c != "id" && c != ref_col).collect()
    };
    let c = cols.join(",");
    db.execute(
        &format!(
            "INSERT OR IGNORE INTO {table}({c},{ref_col}) \
             SELECT {c},?3 FROM {table} WHERE {kind_col}=?1 AND {ref_col}=?2"
        ),
        params![kind, id, new],
    )?;
    Ok(())
}

/// Parameters, phase, design option, joins and cuts of the second part, as of the first.
pub(super) fn copy_sides(
    db: &Connection,
    s: &mut Snapshots,
    table: &'static str,
    id: i64,
    new: i64,
) -> Result<(), Error> {
    let k = (table, id, new);
    for t in ["prop", "pparam_val", "elem_phase", "option_member", "solid_host"] {
        dup_side(db, s, t, ("kind", "ref"), k)?;
    }
    // a key names one element: the new part gets its own
    db.execute(
        "DELETE FROM prop WHERE kind=?1 AND ref=?2 AND key IN (?3,?4)",
        params![table, new, crate::keys::KEY_PROP, crate::keys::MINTED_PROP],
    )?;
    dup_side(db, s, "geom_join", ("winner_kind", "winner"), k)?;
    dup_side(db, s, "geom_join", ("loser_kind", "loser"), k)?;
    dup_side(db, s, "rebar_cover", ("host_kind", "host"), k)?;
    if table == "mep_run" {
        // the start stays with the first part, the end goes to the second: the cut itself is joined
        let words: Option<String> = db
            .query_row(
                "SELECT CAST(value AS TEXT) FROM prop WHERE kind='mep_run' AND ref=?1 AND key=?2",
                params![id, crate::mep::OPEN_JOINT],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(words) = words {
            s.save(db, "prop", "ref", id)?;
            for (row, gone) in [(id, 1), (new, 0)] {
                db.execute(
                    "UPDATE prop SET value=?3 WHERE kind='mep_run' AND ref=?1 AND key=?2",
                    params![row, crate::mep::OPEN_JOINT, crate::mep::without_open_end(&words, gone)],
                )?;
            }
        }
    }
    let phased = crate::phases::PHASED.contains(&table);
    if phased && !has_row(db, "elem_phase", "kind=?1 AND ref=?2", &[&table, &id])? {
        // no row means the first phase; without its own row the copy would get the current one
        let first = crate::phases::first(db)?;
        if let (Some(f), true) = (first, crate::phases::current(db)? != first) {
            s.watermark(db, "elem_phase")?;
            db.execute(
                "INSERT OR IGNORE INTO elem_phase(kind,ref,created,demolished) VALUES (?1,?2,?3,NULL)",
                params![table, new, f],
            )?;
        }
    }
    Ok(())
}

/// A stored panel override: the row it is copied from and its column in the cut wall.
#[derive(Clone)]
struct Panel {
    i: i64,
    j: i64,
    kind: String,
    row: i64,
}

impl Panel {
    /// Doors and windows have a size: they can neither be cut nor dropped.
    fn fixed(&self) -> bool {
        matches!(self.kind.as_str(), "door" | "window")
    }
}

fn panels_of(db: &Connection, id: i64) -> Result<Vec<Panel>, Error> {
    let mut st =
        db.prepare("SELECT i,j,kind,rowid FROM curtain_panel WHERE cw=?1 ORDER BY i,j")?;
    let v = st
        .query_map([id], |r| {
            Ok(Panel {
                i: r.get(0)?,
                j: r.get(1)?,
                kind: r.get(2)?,
                row: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// The curtain wall between two stations: grid lines, panels, mullion overrides and the top keep
/// their place on the wall.
fn curtain_part(
    db: &Connection,
    id: i64,
    l: &Line,
    (s0, s1): (f64, f64),
) -> Result<(CurtainSpec, Vec<Panel>), Error> {
    let mut c = crate::curtain::read(db, id)?;
    let (old_l, n) = (l.plan_len(), s1 - s0);
    let (cut0, cut1) = (s0 > EPS, s1 < old_l - EPS);
    let old = c.u.nodes(old_l);
    if s0.abs() > EPS {
        let inner = &old[1..old.len() - 1];
        let moved = inner.iter().map(|x| x - s0).filter(|x| *x > 0.0 && *x < n);
        c.u = GridLines::At(moved.collect());
    } else if let GridLines::At(v) = &mut c.u {
        v.retain(|x| *x < n);
    }
    let now = c.u.nodes(n);
    let part = l.part(s0, s1);
    c.a = xy(part.pts[0]);
    c.b = xy(part.pts[1]);
    c.bulge = part.bulge;
    let last_col = old.len() - 2;
    // old column under the middle of every new one; an extended end column stays the same column
    let from: Vec<Option<usize>> = now
        .windows(2)
        .map(|w| {
            let (a, b) = (s0 + w[0], s0 + w[1]);
            let mid = (a + b) / 2.0;
            match old.windows(2).position(|o| mid >= o[0] && mid <= o[1]) {
                None if mid > old_l && a < old_l - 1e-3 => Some(last_col),
                None if mid < 0.0 && b > 1e-3 => Some(0),
                x => x,
            }
        })
        .collect();
    let mut panels = vec![];
    for p in panels_of(db, id)? {
        let i = p.i as usize;
        if i > last_col {
            continue;
        }
        let at: Vec<usize> = (0..from.len()).filter(|k| from[*k] == Some(i)).collect();
        let cut = |x: f64| x > old[i] + 1e-3 && x < old[i + 1] - 1e-3;
        if p.fixed() && (at.len() > 1 || (cut0 && cut(s0)) || (cut1 && cut(s1))) {
            return why("curtain_panel", p.kind);
        }
        panels.extend(at.into_iter().map(|k| Panel {
            i: k as i64,
            ..p.clone()
        }));
    }
    let (old_end, now_end) = (old.len() - 1, now.len() - 1);
    let node = |k: usize| {
        if k == 0 {
            return (!cut0).then_some(0);
        }
        if k == old_end {
            return (!cut1).then_some(now_end);
        }
        let x = *old.get(k)? - s0;
        (1..now_end).find(|i| (now[*i] - x).abs() <= 1e-3)
    };
    let mut lines = LineSections::default();
    for (k, seg, sec) in &c.lines.u {
        if let Some(k) = node(*k) {
            lines.u.push((k, *seg, *sec));
        }
    }
    for (k, seg, sec) in &c.lines.v {
        match seg {
            None => lines.v.push((*k, None, *sec)),
            Some(g) => {
                for i in (0..from.len()).filter(|i| from[*i] == Some(*g)) {
                    lines.v.push((*k, Some(i), *sec));
                }
            }
        }
    }
    c.lines = lines;
    if !c.top.is_empty() {
        let t = std::mem::take(&mut c.top);
        if cut0 {
            c.top.push((0.0, height_at(&t, s0)));
        }
        for p in &t {
            if (!cut0 || p.0 > s0 + EPS) && (!cut1 || p.0 < s1 - EPS) {
                c.top.push((p.0 - s0, p.1));
            }
        }
        if cut1 || c.top.len() < 2 {
            c.top.push((n, height_at(&t, s1)));
        }
    }
    crate::curtain::check_curtain(db, &c)?;
    Ok((c, panels))
}

/// Height of a top polyline at `x`; past its ends the end height.
fn height_at(t: &[P], x: f64) -> f64 {
    if x <= t[0].0 {
        return t[0].1;
    }
    for w in t.windows(2) {
        if x <= w[1].0 {
            let d = w[1].0 - w[0].0;
            let k = if d <= EPS { 1.0 } else { (x - w[0].0) / d };
            return w[0].1 + (w[1].1 - w[0].1) * k;
        }
    }
    t[t.len() - 1].1
}

/// Writes the axis, the grid, the top and copies of `panels` to curtain wall `id`.
fn write_curtain(db: &Connection, id: i64, c: &CurtainSpec, panels: &[Panel]) -> Result<(), Error> {
    let top = (!c.top.is_empty()).then(|| top_profile_text(&c.top));
    db.execute(
        "UPDATE curtain_wall SET ax=?2,ay=?3,bx=?4,by=?5,bulge=?6,ugrid=?7,mullion_lines=?8,\
         top_profile=?9 WHERE id=?1",
        params![id, c.a.0, c.a.1, c.b.0, c.b.1, c.bulge, c.u.text(), c.lines.text(), top],
    )?;
    for p in panels {
        db.execute(
            "INSERT INTO curtain_panel(cw,i,j,kind,name,swing_side,swing_hinge) \
             SELECT ?1,?2,?3,kind,name,swing_side,swing_hinge FROM curtain_panel WHERE rowid=?4",
            params![id, p.i, p.j, p.row],
        )?;
    }
    Ok(())
}

/// Heights of a ramp before a cut.
struct RampRow {
    base: f64,
    top: f64,
    slope: f64,
    top_level: Option<i64>,
}

fn ramp_row(db: &Connection, id: i64) -> Result<RampRow, Error> {
    Ok(db.query_row(
        "SELECT base_offset,top_offset,slope,top_level FROM ramp WHERE id=?1",
        [id],
        |r| {
            Ok(RampRow {
                base: r.get(0)?,
                top: r.get(1)?,
                slope: r.get(2)?,
                top_level: r.get(3)?,
            })
        },
    )?)
}

/// Axis and heights of the part of a ramp between two stations, at the same slope.
fn ramp_part(
    db: &Connection,
    t: Target,
    src: &RampRow,
    l: &Line,
    (s0, s1): (f64, f64),
) -> Result<(), Error> {
    let base = src.base + src.slope * s0;
    let top = match src.top_level {
        Some(_) => src.top - src.slope * (l.plan_len() - s1),
        None => src.slope * (s1 - s0),
    };
    set_line(db, t, &l.part(s0, s1))?;
    let (_, id) = table_of(t);
    db.execute(
        "UPDATE ramp SET base_offset=?2,top_offset=?3 WHERE id=?1",
        params![id, base, top],
    )?;
    ramp_line(db, id).map(|_| ())
}

/// A run cannot be cut at a bend or on a riser: there is no straight joint there.
fn run_cut_ok(db: &Connection, id: i64, l: &Line, f: f64) -> Result<(), Error> {
    let min = crate::mep::read_run(db, id)?.min_leg().max(tol());
    let st = l.stations();
    if st[1..st.len() - 1].iter().any(|x| (x - f).abs() < min) {
        return why("bend", "");
    }
    Ok(())
}

/// Splits the line at station `f` from its start; returns the id of the second part. `port`: the
/// device port the run is the route of, true when it is at the end of the run.
fn split_at_in(
    db: &Connection,
    s: &mut Snapshots,
    t: Target,
    f: f64,
    port: Option<(i64, bool)>,
) -> Result<i64, Error> {
    let (table, id) = table_of(t);
    refuse_split(db, t)?;
    let l = line_in(db, t)?;
    let total = l.plan_len();
    if !(f > tol() && f < total - tol()) {
        return why("at_end", "");
    }
    if table == "mep_run" {
        run_cut_ok(db, id, &l, f)?;
    }
    save_line(db, s, t)?;
    let load = match table {
        "beam" => Some(on_beam(db, id)?),
        _ => None,
    };
    let new = match table {
        "grid" => crate::datum::copy_grid_row(db, id)?,
        _ => dup_rows(db, table, "id", id, &[])?
            .first()
            .map(|r| r.1)
            .ok_or(Error::Modify(ModifyError::NotFound(t)))?,
    };
    let nt = target(table, new)?;
    s.watermark(db, "load")?;
    for l in crate::floor_loads::loads_on(db, table, id)? {
        s.save(db, "load", "id", l)?;
    }
    crate::floor_loads::split(db, table, id, new, f, total)?;
    match table {
        "curtain_wall" => {
            let (c1, p1) = curtain_part(db, id, &l, (0.0, f))?;
            let (c2, p2) = curtain_part(db, id, &l, (f, total))?;
            write_curtain(db, new, &c2, &p2)?;
            write_curtain(db, id, &c1, &[])?;
            // columns of the first part keep their numbers
            let cols = c1.u.nodes(f).len() as i64 - 1;
            debug_assert!(p1.iter().all(|p| p.i < cols));
            db.execute(
                "DELETE FROM curtain_panel WHERE cw=?1 AND i>=?2",
                params![id, cols],
            )?;
        }
        "ramp" => {
            let src = ramp_row(db, id)?;
            ramp_part(db, nt, &src, &l, (f, total))?;
            ramp_part(db, t, &src, &l, (0.0, f))?;
        }
        _ => {
            // the new part first: its vertex rows must stay above the undo watermark
            set_line(db, nt, &l.part(f, total))?;
            set_line(db, t, &l.part(0.0, f))?;
        }
    }
    match table {
        "beam" => {
            db.execute("UPDATE beam SET end_ext=0.0,join_end='none' WHERE id=?1", [id])?;
            db.execute("UPDATE beam SET start_ext=0.0,join_start='none' WHERE id=?1", [new])?;
        }
        "mep_run" => {
            db.execute("UPDATE mep_run SET cap1=0 WHERE id=?1", [id])?;
            db.execute("UPDATE mep_run SET cap0=0 WHERE id=?1", [new])?;
            if let Some((port, true)) = port {
                s.save(db, "mep_port", "id", port)?;
                db.execute("UPDATE mep_port SET stub=?2 WHERE id=?1", params![port, new])?;
            }
        }
        "grid" => grid_sides(db, s, (id, new), &l, f)?,
        _ => {}
    }
    if let Some(b) = load {
        b.braces_back(db, &[id, new])?;
        b.sets_to_parts(db, new)?;
    }
    copy_sides(db, s, table, id, new)?;
    if matches!(table, "beam" | "brace") {
        adj_to_parts(db, s, table, id, new)?;
    }
    Ok(new)
}

/// Analytical adjustment: the start stays with the first part, the end goes to the second.
fn adj_to_parts(
    db: &Connection,
    s: &mut Snapshots,
    kind: &str,
    id: i64,
    new: i64,
) -> Result<(), Error> {
    if !has_row(db, "analytical_adj", "kind=?1 AND ref=?2", &[&kind, &id])? {
        return Ok(());
    }
    s.watermark(db, "analytical_adj")?;
    let sql = format!("SELECT id FROM analytical_adj WHERE kind='{kind}' AND ref=?1");
    for x in ids(db, &sql, id)? {
        s.save(db, "analytical_adj", "id", x)?;
    }
    dup_side(db, s, "analytical_adj", ("kind", "ref"), (kind, id, new))?;
    for (end, of) in [("b", id), ("a", new)] {
        db.execute(
            &format!(
                "UPDATE analytical_adj SET d{end}x=0.0,d{end}y=0.0,d{end}z=0.0,rel_{end}=NULL \
                 WHERE kind=?1 AND ref=?2"
            ),
            params![kind, of],
        )?;
    }
    Ok(())
}

/// Dimensions to the second part of a grid, and the extents of both parts in the views.
fn grid_sides(
    db: &Connection,
    s: &mut Snapshots,
    (id, new): (i64, i64),
    l: &Line,
    f: f64,
) -> Result<(), Error> {
    let dims: Vec<(i64, String)> = {
        let mut st = db.prepare("SELECT id,refs FROM dim WHERE kind<>'tag'")?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    for (d, refs) in dims {
        let mut rs = parse_refs(&refs)?;
        let mut hit = false;
        for r in &mut rs {
            let DimRef::GridAt { grid, wall, .. } = r else {
                continue;
            };
            if *grid != id {
                continue;
            }
            let Ok(w) = wall_row(db, *wall) else {
                continue;
            };
            let at = l.hits(&Cut::Line(w.a, w.b)).unwrap_or_default();
            if at.iter().any(|x| *x > f) {
                *grid = new;
                hit = true;
            }
        }
        if hit {
            s.save(db, "dim", "id", d)?;
            db.execute("UPDATE dim SET refs=?2 WHERE id=?1", params![d, refs_text(&rs)])?;
        }
    }
    let ext: Vec<(i64, P, P)> = {
        let mut st =
            db.prepare("SELECT id,ax,ay,bx,by FROM datum_extent WHERE kind='grid' AND ref=?1")?;
        let v = st
            .query_map([id], |r| {
                Ok((r.get(0)?, (r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?)))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        v
    };
    if ext.is_empty() {
        return Ok(());
    }
    s.watermark(db, "datum_extent")?;
    // extents run along the grid and may end inside or outside it
    let along = |p: P| match l.arc() {
        Some(_) => l.station(p),
        None => {
            let a = xy(l.pts[0]);
            dot(sub(p, a), unit(sub(xy(l.pts[1]), a)))
        }
    };
    let cut = xy(l.point(f));
    for (x, a, b) in ext {
        s.save(db, "datum_extent", "id", x)?;
        if along(b) <= f {
            continue;
        }
        if along(a) >= f {
            db.execute("UPDATE datum_extent SET ref=?2 WHERE id=?1", params![x, new])?;
            continue;
        }
        for (_, n) in dup_rows(db, "datum_extent", "id", x, &[("ref", new)])? {
            db.execute(
                "UPDATE datum_extent SET ax=?2,ay=?3 WHERE id=?1",
                params![n, cut.0, cut.1],
            )?;
        }
        db.execute(
            "UPDATE datum_extent SET bx=?2,by=?3 WHERE id=?1",
            params![x, cut.0, cut.1],
        )?;
    }
    Ok(())
}

/// [`curtain_part`] of a wall that keeps one part only: no door may go with the other.
fn curtain_cut(db: &Connection, id: i64, l: &Line, keep: (f64, f64)) -> Result<(CurtainSpec, Vec<Panel>), Error> {
    let (c, panels) = curtain_part(db, id, l, keep)?;
    let fixed = |v: &[Panel]| v.iter().filter(|p| p.fixed()).count();
    if fixed(&panels) < fixed(&panels_of(db, id)?) {
        return why("curtain_panel", "door");
    }
    Ok((c, panels))
}

/// A line to cut or extend and the stations it keeps.
pub type Kept = (Target, Line, (f64, f64));

/// Which ends of a line the stations `s0` and `s1` move.
fn moved_ends(l: &Line, (s0, s1): (f64, f64)) -> (bool, bool) {
    (s0.abs() > EPS, (s1 - l.plan_len()).abs() > EPS)
}

/// The new axes and bulges of the walls among `plan`; refused where a wall would vanish or lose a
/// door, or a pin holds it.
fn wall_parts(db: &Connection, plan: &[Kept]) -> Result<(Vec<(i64, P, P)>, Vec<f64>), Error> {
    let (mut axes, mut bulges) = (vec![], vec![]);
    for (t, l, k) in plan {
        let Target::Wall(w) = *t else { continue };
        if moved_ends(l, *k) == (false, false) {
            continue;
        }
        keep_part(db, w, k.0, k.1 - k.0, l.plan_len(), true)?;
        let q = l.part(k.0, k.1);
        axes.push((w, xy(q.pts[0]), xy(q.pts[1])));
        bulges.push(q.bulge);
    }
    Ok((axes, bulges))
}

/// Puts the ends of an element to the stations `s0` and `s1` of its axis; false: nothing to do.
fn recut(
    db: &Connection,
    s: &mut Snapshots,
    t: Target,
    l: &Line,
    (s0, s1): (f64, f64),
) -> Result<bool, Error> {
    let (table, id) = table_of(t);
    let ends = moved_ends(l, (s0, s1));
    if !ends.0 && !ends.1 {
        return Ok(false);
    }
    if s1 - s0 <= tol() {
        return me(ModifyError::Degenerate(t));
    }
    if let Target::Wall(w) = t {
        save(db, s, t)?;
        let q = l.part(s0, s1);
        shift_hosted(db, w, s0, l.plan_len(), s1 - s0)?;
        set_line(db, t, &q)?;
        crate::roof_auto::retrim_after_xf(db, s, &[w], &[], &[])?;
        return Ok(true);
    }
    held(db, t, ends)?;
    save_line(db, s, t)?;
    let load = match table {
        "beam" => Some(on_beam(db, id)?),
        _ => None,
    };
    match table {
        "curtain_wall" => {
            let (c, panels) = curtain_cut(db, id, l, (s0, s1))?;
            // the old rows step aside, the new ones are copied from them
            db.execute("UPDATE curtain_panel SET i=-1-i WHERE cw=?1", [id])?;
            write_curtain(db, id, &c, &panels)?;
            db.execute("DELETE FROM curtain_panel WHERE cw=?1 AND i<0", [id])?;
        }
        "ramp" => ramp_part(db, t, &ramp_row(db, id)?, l, (s0, s1))?,
        _ => set_line(db, t, &l.part(s0, s1))?,
    }
    if let Some(b) = load {
        b.braces_back(db, &[id])?;
        b.shift_free(db, id)?;
    }
    Ok(true)
}

/// Distance in space from `p` to a polyline.
fn far(p: P3, l: &[P3]) -> f64 {
    let v = |p: P3| ddc_geom::v3(p.0, p.1, p.2);
    l.windows(2)
        .map(|w| {
            let (a, d) = (v(w[0]), v(w[1]) - v(w[0]));
            let k = d.dot(d);
            let t = if k > 0.0 { ((v(p) - a).dot(d) / k).clamp(0.0, 1.0) } else { 0.0 };
            (v(p) - (a + d * t)).len()
        })
        .fold(f64::INFINITY, f64::min)
}

/// Runs closer than this are joined.
const JOINED: f64 = 5e-3;

impl Model {
    /// Axis of a line element that is not a wall; the reason when it has none.
    pub fn line_of(&self, table: &str, id: i64) -> Result<Line, Error> {
        line_in(&self.db, target(table, id)?)
    }

    /// Axis for picking and drawing: hosted, curved and vertical ones too, and walls.
    pub fn line_axis(&self, t: Target) -> Option<Line> {
        let (table, _) = table_of(t);
        if table != "wall" && !LINE_KINDS.contains(&table) {
            return None;
        }
        let l = match t {
            Target::Ramp(id) => ramp_line(&self.db, id).or_else(|_| raw_line(&self.db, t)),
            _ => raw_line(&self.db, t),
        };
        l.ok().filter(|l| l.pts.len() >= 2)
    }

    /// Runs `f`; when a pipe network of the targets built before and does not after, nothing changes.
    fn keeping_nets<T>(
        &mut self,
        of: &[Target],
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut sys = vec![];
        for t in of {
            if let Target::MepRun(r) = t {
                let x = crate::mep::read_run(&self.db, *r)?.system;
                if !sys.contains(&x) && self.mep_network(Some(x)).is_ok() {
                    sys.push(x);
                }
            }
        }
        if sys.is_empty() {
            return f(self);
        }
        let done = self.step(|m| {
            let v = f(m)?;
            for x in sys {
                if m.mep_network(Some(x)).is_err() {
                    return Err(Error::Invalid("mep.err.no_room".into()));
                }
            }
            Ok(v)
        })?;
        Ok(done.0)
    }

    /// The device port a run is the route of, and whether it is at the end of the run.
    fn route_port(&self, t: Target, l: &Line) -> Result<Option<(i64, bool)>, Error> {
        let Target::MepRun(run) = t else {
            return Ok(None);
        };
        let row: Option<(i64, i64, String)> = self
            .db
            .query_row(
                "SELECT id,comp,connector FROM mep_port WHERE stub=?1 ORDER BY id LIMIT 1",
                [run],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((port, comp, name)) = row else {
            return Ok(None);
        };
        let ports = self.component_ports(Some(comp))?;
        let Some(p) = ports.into_iter().find(|p| p.name == name) else {
            return Err(Error::Invalid("mep.err.cut_device".into()));
        };
        let d = |q: P3| far(p.at, &[q, q]);
        Ok(Some((port, d(l.pts[l.pts.len() - 1]) < d(l.pts[0]))))
    }

    /// Splits a line element at the point of its axis nearest to `p`. The element keeps its id
    /// for the part at its start; returns the id of the other part.
    pub fn split_line(&mut self, table: &str, id: i64, p: P) -> Result<i64, Error> {
        let t = target(table, id)?;
        let l = line_in(&self.db, t)?;
        let port = self.route_port(t, &l)?;
        let f = l.station(p);
        self.keeping_nets(&[t], |m| {
            let open = m.cut_in(table, id)?;
            m.modify("line_split", |db, s| {
                let new = split_at_in(db, s, t, f, port)?;
                crate::groups::parts_join(db, s, open, table_of(t), &[new])?;
                Ok(new)
            })
        })
    }

    /// Splits a line element into `n` parts of equal plan length, one undo step. Returns the ids
    /// in order from the start; the first part keeps the id.
    pub fn divide_line(&mut self, table: &str, id: i64, n: usize) -> Result<Vec<i64>, Error> {
        if !(2..=MAX_DIVIDE).contains(&n) {
            return Err(Error::Invalid(format!(
                "divide: parts {n} outside 2..={MAX_DIVIDE}"
            )));
        }
        let t = target(table, id)?;
        let l = line_in(&self.db, t)?;
        // a port at the start stays on the first part
        let port = self.route_port(t, &l)?.filter(|p| p.1);
        let step = l.plan_len() / n as f64;
        self.keeping_nets(&[t], |m| {
            let open = m.cut_in(table, id)?;
            m.modify("line_divide", |db, s| {
                let mut out = vec![id];
                let mut cur = t;
                for _ in 1..n {
                    let new = split_at_in(db, s, cur, step, port)?;
                    out.push(new);
                    cur = target(table, new)?;
                }
                crate::groups::parts_join(db, s, open, table_of(t), &out[1..])?;
                Ok(out)
            })
        })
    }

    /// The ends of a run that a cut to `(s0, s1)` moves must be free, and nothing may branch off
    /// the part that goes away.
    fn run_ends_free(&self, t: Target, l: &Line, (s0, s1): (f64, f64)) -> Result<(), Error> {
        let Target::MepRun(id) = t else {
            return Ok(());
        };
        let total = l.plan_len();
        let mut moved = vec![];
        let mut gone = vec![];
        if s0.abs() > EPS {
            moved.push(l.pts[0]);
            if s0 > 0.0 {
                gone.push(l.part(0.0, s0));
            }
        }
        if (s1 - total).abs() > EPS {
            moved.push(l.pts[l.pts.len() - 1]);
            if s1 < total {
                gone.push(l.part(s1, total));
            }
        }
        if moved.is_empty() {
            return Ok(());
        }
        let near = |e: &P3, l: &[P3]| far(*e, l) < JOINED;
        for p in self.component_ports(None)? {
            if moved.iter().any(|e| near(e, &[p.at, p.at])) {
                return Err(Error::Invalid("mep.err.follow_device".into()));
            }
        }
        let system = crate::mep::read_run(&self.db, id)?.system;
        let mut others = vec![];
        for o in self.mep_runs(Some(system))? {
            let pts = raw_line(&self.db, Target::MepRun(o))?.pts;
            if o != id && pts.len() >= 2 {
                others.push((o, pts));
            }
        }
        if let Some((o, _)) = others.iter().find(|x| moved.iter().any(|e| near(e, &x.1))) {
            return why("mep_joined", o.to_string());
        }
        for (o, pts) in others {
            let ends = [pts[0], pts[pts.len() - 1]];
            if gone.iter().any(|g| ends.iter().any(|e| near(e, &g.pts))) {
                return why("mep_tap", o.to_string());
            }
        }
        Ok(())
    }

    /// Trims or extends two lines to their corner. The clicked parts are kept; a line that does
    /// not reach the corner is extended to it.
    pub fn trim_line(&mut self, a: LineAt, b: LineAt) -> Result<(), Error> {
        let plan = self.trim_plan(a, b)?;
        self.write_kept("line_trim", &plan)
    }

    /// What [`Self::trim_line`] would keep of the two lines; [`Self::kept_lines`] tells whether it may.
    pub fn trim_plan(&self, a: LineAt, b: LineAt) -> Result<Vec<Kept>, Error> {
        let parallel = || Error::Modify(ModifyError::Parallel);
        if a.of == b.of {
            return Err(parallel());
        }
        let (la, lb) = (line_in(&self.db, a.of)?, line_in(&self.db, b.of)?);
        let hb = lb.hits(&la.cut(a.at)).ok_or_else(parallel)?;
        let pair = |x: f64| {
            let p = xy(la.point(x));
            hb.iter().copied().find(|y| len(sub(xy(lb.point(*y)), p)) < 1e-6)
        };
        let mut ha = la.hits(&lb.cut(b.at)).ok_or_else(parallel)?;
        ha.retain(|x| pair(*x).is_some());
        let ka = la.keep(&ha, a.at)?;
        let l = la.plan_len();
        let x = if ka.0 != 0.0 {
            Some(ka.0)
        } else if ka.1 != l {
            Some(ka.1)
        } else {
            // the first line already ends at the corner
            ha.iter().copied().find(|x| x.abs() <= tol() || (x - l).abs() <= tol())
        };
        let Some(y) = x.and_then(pair) else {
            return why("no_cross", "");
        };
        let kb = lb.keep(&[y], b.at)?;
        Ok(vec![(a.of, la, ka), (b.of, lb, kb)])
    }

    /// Writes the kept parts in one undo step and names the walls whose joint they cut off.
    fn write_kept(&mut self, kind: &str, plan: &[Kept]) -> Result<(), Error> {
        for (t, l, k) in plan {
            self.run_ends_free(*t, l, *k)?;
        }
        let of: Vec<Target> = plan.iter().map(|x| x.0).collect();
        let left = self.keeping_nets(&of, |m| {
            m.modify(kind, |db, s| {
                let (axes, bulges) = wall_parts(db, plan)?;
                let left = left_behind(db, &axes, Some(&bulges))?;
                let mut any = false;
                for (t, l, k) in plan {
                    any |= recut(db, s, *t, l, *k)?;
                }
                match any {
                    true => Ok(left),
                    false => why("already", ""),
                }
            })
        })?;
        note_left(&left);
        Ok(())
    }

    /// The lines a plan of trim or extend would write, without writing. Refused like the write,
    /// except where a pipe network would break: only the write finds that.
    pub fn kept_lines(&self, plan: &[Kept]) -> Result<Vec<(Target, Line)>, Error> {
        let db = &self.db;
        if plan.iter().all(|(_, l, k)| moved_ends(l, *k) == (false, false)) {
            return why("already", "");
        }
        let (axes, _) = wall_parts(db, plan)?;
        crate::constraints::verify_with(db, &axes)?;
        let walls: Vec<i64> = axes.iter().map(|x| x.0).collect();
        self.group_guard.may_change(db, &walls)?;
        let mut out = vec![];
        for (t, l, k) in plan {
            let (ends, (table, id)) = (moved_ends(l, *k), table_of(*t));
            if ends == (false, false) {
                out.push((*t, l.clone()));
                continue;
            }
            if k.1 - k.0 <= tol() {
                return me(ModifyError::Degenerate(*t));
            }
            if table != "wall" {
                if pinned(db, table, id)? {
                    return Err(Error::Invalid(format!("{}: {table} {id}", crate::groups::PINNED_MSG)));
                }
                held(db, *t, ends)?;
            }
            self.run_ends_free(*t, l, *k)?;
            match table {
                "curtain_wall" => {
                    curtain_cut(db, id, l, *k)?;
                }
                "beam" => on_beam(db, id)?.braces_within(l, *k)?,
                _ => {}
            }
            out.push((*t, l.part(k.0, k.1)));
        }
        Ok(out)
    }

    /// Trims or extends a line to a boundary, which stays. A boundary that crosses the line keeps
    /// its clicked part; else the nearest end goes to the boundary.
    pub fn extend_line(&mut self, line: LineAt, to: LineAt) -> Result<(), Error> {
        let plan = self.extend_plan(line, to)?;
        self.write_kept("line_extend", &plan)
    }

    /// What [`Self::extend_line`] would keep of the line; [`Self::kept_lines`] tells whether it may.
    pub fn extend_plan(&self, line: LineAt, to: LineAt) -> Result<Vec<Kept>, Error> {
        let parallel = || Error::Modify(ModifyError::Parallel);
        if line.of == to.of {
            return Err(parallel());
        }
        let l = line_in(&self.db, line.of)?;
        let edge = self.line_axis(to.of);
        let edge = edge.ok_or(Error::Modify(ModifyError::NotFound(to.of)))?;
        if edge.plan_len() <= tol() {
            return why("vertical", "");
        }
        let hits = l.hits(&edge.cut(to.at)).ok_or_else(parallel)?;
        let keep = l.keep(&hits, line.at)?;
        Ok(vec![(line.of, l, keep)])
    }

    /// Parallel copy of a line element at `dist` to the left or right of its axis; what hangs on
    /// it is not copied. Returns the id of the copy.
    pub fn offset_line(
        &mut self,
        table: &str,
        id: i64,
        dist: f64,
        left_side: bool,
    ) -> Result<i64, Error> {
        let t = target(table, id)?;
        if !(dist > 0.0 && dist.is_finite()) {
            return me(ModifyError::Degenerate(t));
        }
        let l = line_in(&self.db, t)?;
        let o = l
            .offset(if left_side { dist } else { -dist })
            .ok_or(Error::Modify(ModifyError::Degenerate(t)))?;
        self.modify("line_offset", |db, s| {
            held(db, t, (true, true))?;
            if table == "railing" {
                s.watermark(db, "railing_vertex")?;
            }
            let nt = apply_elements(db, s, &[t], Xf::translate((0.0, 0.0)), true)?.0
                .first()
                .copied()
                .ok_or(Error::Modify(ModifyError::NotFound(t)))?;
            // a parallel line is a new element, not a copy with its neighbours
            s.5 = Default::default();
            set_line(db, nt, &o)?;
            if let Target::Curtain(c) = nt {
                let spec = crate::curtain::read(db, c)?;
                let same = spec.u.nodes(l.plan_len()).len() == spec.u.nodes(o.plan_len()).len();
                let plain = spec.lines.is_empty() && panels_of(db, c)?.is_empty();
                if !same && !plain {
                    return why("curtain_panel", "panel");
                }
                crate::curtain::check_curtain(db, &spec)?;
            }
            Ok(table_of(nt).1)
        })
    }
}

/// The straight piece that `align` puts on the reference.
pub(super) fn align_piece(db: &Connection, t: Target, at: P) -> Result<(P, P), Error> {
    let (table, id) = table_of(t);
    target(table, id)?;
    hosted_line(db, table, id)?;
    if table == "brace" {
        held(db, t, (true, true))?;
    }
    let l = raw_line(db, t)?;
    if l.bulge != 0.0 {
        return why("curved", "");
    }
    if l.pts.len() < 2 || l.plan_len() <= tol() {
        return why("vertical", "");
    }
    Ok(l.piece(at))
}

#[cfg(test)]
#[path = "line_ops_tests.rs"]
mod tests;

impl Model {
    /// The run `new`, cut off `run` at its start (`new_first`) or its end, takes what a split
    /// gives a part: parameters, phase, design option, joins and cuts.
    pub(crate) fn mep_share_cut(&mut self, run: i64, new: i64, new_first: bool) -> Result<(), Error> {
        self.modify("mep_run_props", |db, s| {
            let words: Option<String> = db
                .query_row(
                    "SELECT CAST(value AS TEXT) FROM prop WHERE kind='mep_run' AND ref=?1 AND key=?2",
                    params![run, crate::mep::OPEN_JOINT],
                    |r| r.get(0),
                )
                .optional()?;
            copy_sides(db, s, "mep_run", run, new)?;
            // the open ends are shared the other way round when the new part is the start
            if let (true, Some(words)) = (new_first, words) {
                for (row, gone) in [(run, 0), (new, 1)] {
                    db.execute(
                        "UPDATE prop SET value=?3 WHERE kind='mep_run' AND ref=?1 AND key=?2",
                        params![row, crate::mep::OPEN_JOINT, crate::mep::without_open_end(&words, gone)],
                    )?;
                }
            }
            Ok(())
        })
    }
}
