// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connections of timber, concrete and mixed members: post caps, brackets and hangers, half
//! laps, pegged mortise and tenon joints and precast dowel seats. Fasteners follow the member
//! material (wood screws, through-bolts and pegs in timber, screw anchors and dowel bars in
//! concrete, welds on steel); their spacing, end and edge distances are checked against the
//! minimums of EN 1995-1-1 (timber) and the usual precast/anchor minimums (concrete). The
//! topology of a member pair (end to face, bearing, splice, crossing, bracing, base) picks a
//! family for its materials.

use super::bar::{across, hit_plane, meet, seg_dist, Bar};
use super::check::{Finding, Rule};
use super::kit::{centred, rect2, Kit, UP};
use super::part::{frame_from, ngon, piece, prism, section, Role};
use super::shear::meet_face;
use super::{Conn, ConnError, ConnKind, Params};
use crate::gsolid::Frame;
use crate::math::{v2, v3, V2, V3};
use crate::member::Member;

/// Material class of a joined member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mat {
    Steel,
    Timber,
    Concrete,
}

impl Mat {
    pub fn key(self) -> &'static str {
        match self {
            Mat::Steel => "steel",
            Mat::Timber => "timber",
            Mat::Concrete => "concrete",
        }
    }

    pub fn parse_key(s: &str) -> Option<Mat> {
        [Mat::Steel, Mat::Timber, Mat::Concrete]
            .into_iter()
            .find(|m| m.key() == s)
    }

    /// Class of a material name (`GL24h`, `Concrete C30/37`, `S355`, `дерево`); steel otherwise.
    pub fn of_material(name: &str) -> Mat {
        let s = name.to_lowercase();
        let has = |w: &[&str]| w.iter().any(|x| s.contains(x));
        if has(&[
            "timber", "wood", "glulam", "gl24", "gl28", "gl32", "c16", "c24", "lvl", "clt", "pine",
            "spruce", "oak", "larch", "lumber", "дерев", "древ", "брус", "сосн", "клеен", "holz",
        ]) {
            Mat::Timber
        } else if has(&["concrete", "beton", "бетон", "/37", "/30", "/45", "/25", "precast", "жб"]) {
            Mat::Concrete
        } else {
            Mat::Steel
        }
    }
}

/// Kind of a dowel-type fastener.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PinKind {
    Screw,
    Dowel,
    Peg,
    Bar,
    Bolt,
}

impl PinKind {
    pub fn key(self) -> &'static str {
        match self {
            PinKind::Screw => "screw",
            PinKind::Dowel => "dowel",
            PinKind::Peg => "peg",
            PinKind::Bar => "dowel bar",
            PinKind::Bolt => "bolt",
        }
    }
}

/// A screw, dowel, peg or bar: axis from `o` along `dir`, `len` long.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub part: usize,
    pub kind: PinKind,
    pub o: V3,
    pub dir: V3,
    pub len: f64,
    pub d: f64,
}

/// Minimum distances of a fastener `d` in a member: spacing along the grain (or any
/// direction in concrete) `a1`, across it `a2`, to the member end `a3`, to an edge `a4`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub a1: f64,
    pub a2: f64,
    pub a3: f64,
    pub a4: f64,
    pub source: &'static str,
}

/// Minimums by material and fastener; None for steel (plates are checked by the bolt rules).
pub fn spacing(m: Mat, k: PinKind, d: f64) -> Option<Spacing> {
    let s = |a1: f64, a2: f64, a3: f64, a4: f64, source| Spacing {
        a1: a1 * d,
        a2: a2 * d,
        a3,
        a4: a4 * d,
        source,
    };
    match m {
        Mat::Steel => None,
        Mat::Timber => Some(match k {
            // EN 1995-1-1 Table 8.2, predrilled, load along the grain
            PinKind::Screw if d <= 0.006 + 1e-9 => s(5.0, 3.0, 12.0 * d, 3.0, "EN 1995-1-1 Table 8.2"),
            // Table 8.5 (dowels); screws over 6 mm follow the bolt or dowel rules (8.7.1)
            PinKind::Dowel => s(5.0, 3.0, (7.0 * d).max(0.08), 3.0, "EN 1995-1-1 Table 8.5"),
            // carpentry practice for hardwood pegs (no Eurocode table)
            PinKind::Peg => s(4.0, 3.0, 2.0 * d, 2.0, "timber framing practice"),
            // Table 8.4 (bolts), loaded end a3,t and unloaded edge a4,c
            PinKind::Screw | PinKind::Bolt | PinKind::Bar => {
                s(5.0, 4.0, (7.0 * d).max(0.08), 3.0, "EN 1995-1-1 Table 8.4")
            }
        }),
        Mat::Concrete => {
            let c = (4.0 * d).max(0.05);
            Some(Spacing {
                a1: (5.0 * d).max(0.05),
                a2: (5.0 * d).max(0.05),
                a3: c,
                a4: c,
                source: "EN 1992-4 minimum spacing and edge distance (product-free)",
            })
        }
    }
}

/// Default fastener for a member of `m`: (kind, diameter) or None (welded to steel).
fn fastener(k: &Kit, m: Mat) -> Option<(PinKind, f64)> {
    match m {
        Mat::Steel => None,
        Mat::Timber => Some((PinKind::Screw, k.p.pin.unwrap_or(0.008))),
        Mat::Concrete => Some((PinKind::Screw, k.p.pin.unwrap_or(0.012))),
    }
}

fn mat(k: &Kit, i: usize) -> Mat {
    k.mats.get(i).copied().unwrap_or(Mat::Steel)
}

/// Adds a pin part (round shank, a head for a screw) and records it.
fn add_pin(k: &mut Kit, kind: PinKind, o: V3, dir: V3, len: f64, d: f64, m: Mat) -> usize {
    let dir = dir.normalized();
    let hint = if dir.x.abs() < 0.9 { v3(1.0, 0.0, 0.0) } else { v3(0.0, 1.0, 0.0) };
    let f = frame_from(o, dir, hint);
    let body = prism(section(ngon(v2(0.0, 0.0), d / 2.0, 12, 0.0), vec![]), 0.0, len);
    let mm = |x: f64| (x * 1000.0).round();
    let (role, material, mark) = match (kind, m) {
        (PinKind::Screw, Mat::Concrete) => {
            (Role::Screw, "steel;concrete screw anchor", format!("screw anchor {}x{}", mm(d), mm(len)))
        }
        (PinKind::Screw, _) => (Role::Screw, "steel;wood screw", format!("screw {}x{}", mm(d), mm(len))),
        (PinKind::Peg, _) => (Role::Dowel, "oak;peg", format!("peg D{}x{}", mm(d), mm(len))),
        (PinKind::Bar, _) => (Role::Dowel, "B500;dowel bar", format!("dowel bar D{}x{}", mm(d), mm(len))),
        _ => (Role::Dowel, "steel;dowel", format!("dowel D{}x{}", mm(d), mm(len))),
    };
    let i = k.add(piece(role, f, body, material.to_string(), mark));
    if kind == PinKind::Screw {
        let head = prism(section(ngon(v2(0.0, 0.0), d, 12, 0.0), vec![]), -0.6 * d, 0.0);
        k.add(piece(Role::Head, f, head, material.to_string(), "head".into()));
    }
    k.pins.push(Pin { part: i, kind, o, dir, len, d });
    i
}

/// `v` without its component along unit `n` (not normalised).
fn perp(v: V3, n: V3) -> V3 {
    v - n * n.dot(v)
}

/// Section direction of a world direction (normalised; zero when along the axis).
fn sdir(b: &Bar, d: V3) -> V2 {
    let s = v2(d.dot(b.ey), d.dot(b.ez));
    if s.len() < 1e-9 {
        s
    } else {
        s * (1.0 / s.len())
    }
}

/// Plate hole clearance and edge distance in a steel plate for a pin `d`.
fn hole(d: f64) -> (f64, f64) {
    let d0 = d + if d < 0.014 { 0.001 } else { 0.002 };
    (d0, (1.5 * d0).max(0.015))
}

fn layout(n: usize, first: f64, pitch: f64) -> Vec<f64> {
    (0..n).map(|i| first + i as f64 * pitch).collect()
}

/// A flap plate in frame `f` (x, y in its plane, z out of the member), holes at (x, y), the
/// pins driven from its outer face along -z into the member.
#[allow(clippy::too_many_arguments)]
fn flap(
    k: &mut Kit,
    f: Frame,
    outline: Vec<V2>,
    pts: &[V2],
    t: f64,
    pin: Option<(PinKind, f64)>,
    pen: f64,
    m: Mat,
) -> usize {
    let holes: Vec<(V2, f64)> = match pin {
        Some((_, d)) => pts.iter().map(|p| (*p, hole(d).0)).collect(),
        None => vec![],
    };
    let pl = k.plate(Role::Cleat, f, outline, holes, t, 0.0);
    if let Some((kind, d)) = pin {
        for p in pts {
            let o = f.at(v3(p.x, p.y, t));
            add_pin(k, kind, o, -f.z, t + pen, d, m);
        }
    }
    pl
}

/// Saddle on a post top: seat plate, flaps up both beam sides and down both post sides.
pub(super) fn post_cap(k: &mut Kit, post: &Bar, beam: &Bar) -> Result<(), ConnError> {
    let node = meet(&[post, beam])?;
    let (_, pt, pinto) = post.end_near(node);
    if pinto.z > -0.5 {
        return Err(ConnError::new(
            "post_cap needs the first member to be a post standing under the second (its top at the node)",
        ));
    }
    let up = -pinto;
    let top = post.axis(pt);
    k.node = top;
    let bx = {
        let a = perp(beam.u, up);
        if a.len() < 1e-6 {
            return Err(ConnError::new("the beam runs along the post"));
        }
        a.normalized()
    };
    let ay = up.cross(bx).normalized();
    let bw = beam.reach(sdir(beam, ay)).max(beam.reach(-sdir(beam, ay)));
    let bh = beam.reach(sdir(beam, up));
    let px = post.reach(sdir(post, bx));
    let py = post.reach(sdir(post, ay));
    let t = k.p.plate.unwrap_or(0.006);
    let leg = k.leg(t, t);
    let (mb, mp) = (mat(k, 1), mat(k, 0));
    let (fb, fp) = (fastener(k, mb), fastener(k, mp));
    // beam bottom against the seat top
    let bottom = beam.axis(beam.local(top).x) - up * bh;
    let g = (bottom - top).dot(up) - t;
    if g.abs() > 0.005 {
        k.note(format!(
            "the beam bottom is {} mm {} the seat",
            (g.abs() * 1000.0).round(),
            if g > 0.0 { "above" } else { "inside" }
        ));
    }
    // beam flaps: rows across the grain (up), columns along it; a beam ending on the cap
    // keeps its columns on its own side, the end distance clear
    let (bd, be) = fb.map_or((0.012, 0.02), |x| (x.1, hole(x.1).1));
    let sb = fb.and_then(|(kd, d)| spacing(mb, kd, d));
    let (a1, a2, a3, a4) = sb.map_or((0.06, 0.05, 0.08, 0.03), |s| (s.a1, s.a2, s.a3, s.a4));
    let rows = k.p.rows.unwrap_or(if 2.0 * bh >= a4 * 2.0 + a2 + 2.0 * be { 2 } else { 1 });
    let cols = k.p.cols.unwrap_or(2);
    let half_seat = (px + 0.01).max(0.05);
    let (_, bt, binto) = beam.end_near(top);
    let ends_here = (beam.local(top).x - bt).abs() < half_seat + a3;
    let xs: Vec<f64> = if ends_here {
        let s = binto.dot(bx).signum();
        let x0 = (beam.axis(bt) - top).dot(bx) + s * a3.max(be);
        layout(cols, 0.0, a1).into_iter().map(|x| x0 + s * x).collect()
    } else {
        centred(cols, a1)
    };
    let x_lo = xs.iter().copied().fold(-half_seat, f64::min).min(xs[0] - be).min(xs[cols - 1] - be);
    let x_hi = xs.iter().copied().fold(half_seat, f64::max).max(xs[0] + be).max(xs[cols - 1] + be);
    let ys = layout(rows, g.max(0.0) + a4.max(be), a2);
    let fh = (ys[rows - 1] + be).min(2.0 * bh + g.max(0.0));
    // seat
    let sw = (bw + t).max(py);
    let fs = frame_from(top, up, bx);
    let seat = k.plate(Role::Plate, fs, rect2(x_lo, -sw, x_hi, sw), vec![], t, 0.0);
    let _ = seat;
    let pen_b = (0.45 * 2.0 * bw).min(0.16);
    for s in [1.0, -1.0] {
        let o = top + up * t + ay * (s * bw);
        let f = Frame { o, x: bx, y: up, z: ay * s };
        let f = if f.x.cross(f.y).dot(f.z) > 0.0 { f } else { Frame { o, x: -bx, y: up, z: ay * s } };
        let flip = f.x.dot(bx);
        let pts: Vec<V2> = xs
            .iter()
            .flat_map(|x| ys.iter().map(move |y| v2(x * flip, *y)))
            .collect();
        let (l0, l1) = if flip > 0.0 { (x_lo, x_hi) } else { (-x_hi, -x_lo) };
        flap(k, f, rect2(l0, 0.0, l1, fh), &pts, t, fb, pen_b, mb);
        k.weld(o + bx * x_lo, bx, x_hi - x_lo, ay * s, up, leg);
    }
    // post flaps: rows along the post grain from the loaded top end, columns across
    let (pd, pe) = fp.map_or((0.012, 0.02), |x| (x.1, hole(x.1).1));
    let sp = fp.and_then(|(kd, d)| spacing(mp, kd, d));
    let (p1, p2, p3, p4) = sp.map_or((0.06, 0.05, 0.08, 0.03), |s| (s.a1, s.a2, s.a3, s.a4));
    let prow = k.p.rows.unwrap_or(2);
    let pcols = if 2.0 * px >= 2.0 * p4 + p2 { 2 } else { 1 };
    let pxs = centred(pcols, p2);
    let pys: Vec<f64> = layout(prow, p3.max(pe), p1);
    let ph = pys[prow - 1] + pe;
    let pen_p = (0.45 * 2.0 * py).min(0.16);
    let _ = (pd, bd);
    for s in [1.0, -1.0] {
        let o = top + ay * (s * py);
        let f = Frame { o, x: bx * s, y: -up, z: ay * s };
        let f = if f.x.cross(f.y).dot(f.z) > 0.0 { f } else { Frame { o, x: -bx * s, y: -up, z: ay * s } };
        let flip = f.x.dot(bx);
        let pts: Vec<V2> = pxs
            .iter()
            .flat_map(|x| pys.iter().map(move |y| v2(x * flip, *y)))
            .collect();
        let w = (px).max(pxs.iter().fold(0.0f64, |m, x| m.max(x.abs())) + pe);
        flap(k, f, rect2(-w, 0.0, w, ph), &pts, t, fp, pen_p, mp);
        k.weld(o - bx * w, bx, 2.0 * w, ay * s, -up, leg);
    }
    for (m, i) in [(mb, "beam"), (mp, "post")] {
        if m == Mat::Steel {
            k.note(format!("the flaps are welded to the steel {i}"));
        }
    }
    Ok(())
}

/// Bracket (hanger) on a support face: back plate with wings, seat under the member and side
/// flaps along it. Fixed to a steel support by welds, to timber or concrete by pins.
pub(super) fn bracket(k: &mut Kit, sup: &Bar, beam: &Bar) -> Result<(), ConnError> {
    let (mb, ms) = (mat(k, 1), mat(k, 0));
    if mb == Mat::Steel {
        return Err(ConnError::new(
            "beam_bracket holds a timber or concrete member; a steel beam takes pinned (fin or end_plate)",
        ));
    }
    let (_, wf) = meet_face(k, sup, beam)?;
    let n = wf.n;
    let up = {
        let u = perp(UP, n);
        if u.len() < 1e-6 { beam.ez } else { u.normalized() }
    };
    let ay = up.cross(n).normalized();
    let s_face = hit_plane(beam.c0, beam.u, wf.p, n)
        .ok_or_else(|| ConnError::new("the member is parallel to the support face"))?;
    let fp = beam.c0 + beam.u * s_face;
    let fp = fp + n * n.dot(wf.p - fp);
    let bw = beam.reach(sdir(beam, ay)).max(beam.reach(-sdir(beam, ay)));
    let bh = beam.reach(-sdir(beam, up));
    let t = k.p.plate.unwrap_or(if mb == Mat::Concrete { 0.01 } else { 0.006 });
    let leg = k.leg(t, t);
    let (fb, fs) = (fastener(k, mb), fastener(k, ms));
    let be = fb.map_or(0.02, |x| hole(x.1).1);
    let sb = fb.and_then(|(kd, d)| spacing(mb, kd, d));
    let (a1, a2, a3, a4) = sb.map_or((0.06, 0.05, 0.08, 0.03), |s| (s.a1, s.a2, s.a3, s.a4));
    let rows = k.p.rows.unwrap_or(if 2.0 * bh >= 2.0 * a4 + a2 + 0.02 { 2 } else { 1 });
    let cols = k.p.cols.unwrap_or(2);
    // member end stops at the back plate: x from the face along n
    let (_, t_end, _) = beam.end_near(fp);
    let x_end = (beam.axis(t_end) - fp).dot(n).max(0.0);
    let xs = layout(cols, x_end.max(t) + a3.max(be), a1);
    let ys = layout(rows, -bh + a4.max(be), a2);
    let lf = xs[cols - 1] + be;
    let hf = (ys[rows - 1] + be + bh).max(bh).min(2.0 * bh);
    let pen_b = (0.45 * 2.0 * bw).min(0.16);
    for s in [1.0, -1.0] {
        let o = fp + ay * (s * bw);
        let f = frame_from(o, ay * s, n);
        let flip = f.y.dot(up);
        let pts: Vec<V2> = xs
            .iter()
            .flat_map(|x| ys.iter().map(move |y| v2(*x, y * flip)))
            .collect();
        let (y0, y1) = if flip > 0.0 { (-bh, -bh + hf) } else { (bh - hf, bh) };
        flap(k, f, rect2(0.0, y0, lf, y1), &pts, t, fb, pen_b, mb);
    }
    // seat under the member
    let fseat = frame_from(fp - up * bh, -up, n);
    let fy = fseat.y.dot(ay);
    let _ = fy;
    k.plate(Role::Plate, fseat, rect2(0.0, -(bw + t), lf, bw + t), vec![], t, 0.0);
    // back plate on the face with a wing each side for the support fasteners
    let se = fs.map_or(0.0, |x| hole(x.1).1);
    let ss = fs.and_then(|(kd, d)| spacing(ms, kd, d));
    let (s1, _, s3, _) = ss.map_or((0.06, 0.05, 0.08, 0.03), |s| (s.a1, s.a2, s.a3, s.a4));
    let wing = if fs.is_some() { 2.0 * se } else { 0.0 };
    let fb_ = frame_from(fp - n * 0.0, n, ay);
    let flipb = fb_.y.dot(up);
    let half = bw + t + wing;
    let (y0, y1) = (-bh - t, -bh + hf);
    let srows = k.p.rows.unwrap_or(if hf + t >= 2.0 * se + s1 { 2 } else { 1 });
    let sys: Vec<f64> = layout(srows, y0 + se.max(0.0), s1)
        .into_iter()
        .filter(|y| *y <= y1 - se + 1e-9)
        .collect();
    let pts: Vec<V2> = if fs.is_some() {
        [-1.0, 1.0]
            .iter()
            .flat_map(|s| sys.iter().map(move |y| v2(s * (bw + t + wing / 2.0), y * flipb)))
            .collect()
    } else {
        vec![]
    };
    let outline = if flipb > 0.0 {
        rect2(-half, y0, half, y1)
    } else {
        rect2(-half, -y1, half, -y0)
    };
    let pen_s = (0.8 * wf.wall).min(if ms == Mat::Concrete { 0.08 } else { 0.12 });
    // the plate lies on the face; its pins go back into the support
    let holes: Vec<(V2, f64)> = fs.map_or(vec![], |(_, d)| pts.iter().map(|p| (*p, hole(d).0)).collect());
    let bp = k.plate(Role::Plate, fb_, outline, holes, t, 0.0);
    let _ = bp;
    if let Some((kind, d)) = fs {
        for p in &pts {
            add_pin(k, kind, fb_.at(v3(p.x, p.y, t)), -n, t + pen_s, d, ms);
        }
    } else {
        for s in [1.0, -1.0] {
            k.weld(fp + ay * (s * half) + up * y0, up, y1 - y0, ay * s, n, leg);
        }
        k.note("the back plate is welded to the steel support".to_string());
    }
    let _ = s3;
    let (end, _, _) = beam.end_near(k.node);
    k.trim(1, end, t);
    Ok(())
}

/// Extent of a bar's body along `dir` through the axis point nearest `p`: (from, to) about `p`.
fn span_along(b: &Bar, p: V3, dir: V3) -> (f64, f64) {
    let c = b.axis(b.local(p).x);
    let off = (c - p).dot(dir);
    let sd = sdir(b, dir);
    (off - b.reach(-sd), off + b.reach(sd))
}

/// Two members lapped at their crossing (or a lap splice), through-bolted across both.
pub(super) fn half_lap(k: &mut Kit, a: &Bar, b: &Bar) -> Result<(), ConnError> {
    let node = meet(&[a, b])?;
    k.node = node;
    let mut dir = a.u.cross(b.u);
    if dir.len() < 0.1 {
        dir = a.ey;
    }
    let dir = dir.normalized();
    let (a0, a1) = span_along(a, node, dir);
    let (b0, b1) = span_along(b, node, dir);
    let (lo, hi) = (a0.min(b0), a1.max(b1));
    let depth = a.dims.h.min(b.dims.h).min(a.dims.b.max(b.dims.b));
    let size = k.bolt_size(if depth <= 0.16 { 0.012 } else { 0.016 })?;
    let n = k.p.rows.unwrap_or(1);
    let along = across(a.u, dir).normalized();
    let ma = mat(k, 0);
    let pitch = spacing(ma, PinKind::Bolt, size.d).map_or(0.06, |s| s.a1);
    for off in centred(n, pitch) {
        let c = node + along * off;
        k.bolt(&size, c + dir * lo, dir, hi - lo, vec![], along)?;
    }
    let overlap = (a1.min(b1) - a0.max(b0)).max(0.0);
    let cut = if overlap > 1e-3 { overlap / 2.0 } else { (a1 - a0).min(b1 - b0) / 2.0 };
    k.note(format!(
        "halve each member by {} mm at the lap; the notches are not cut in the model",
        (cut * 1000.0).round()
    ));
    Ok(())
}

/// Tenon of `beam` in a mortise of `sup`, held by hardwood pegs across the support.
pub(super) fn mortise(k: &mut Kit, sup: &Bar, beam: &Bar) -> Result<(), ConnError> {
    let (into, wf) = meet_face(k, sup, beam)?;
    let n = wf.n;
    let d = k.p.pin.unwrap_or(0.02);
    let mut dir = sup.u.cross(into);
    if dir.len() < 0.2 {
        dir = beam.ey;
    }
    let dir = dir.normalized();
    let s_face = hit_plane(beam.c0, beam.u, wf.p, n)
        .ok_or_else(|| ConnError::new("the member is parallel to the support face"))?;
    let fp = beam.c0 + beam.u * s_face;
    let fp = fp + n * n.dot(wf.p - fp);
    let tenon = (0.7 * wf.wall).min(0.12);
    let vert = across(sup.u, dir);
    let bh = beam.reach(sdir(beam, vert)).min(beam.reach(-sdir(beam, vert)));
    let s = spacing(Mat::Timber, PinKind::Peg, d).map_or(0.08, |x| x.a1);
    let n_pegs = k.p.rows.unwrap_or(if 2.0 * bh >= 2.0 * s + 2.0 * d { 2 } else { 1 });
    for off in centred(n_pegs, s) {
        let c = fp - n * (tenon / 2.0) + vert * off;
        let q = sup.local(c);
        let sd = sdir(sup, dir);
        let Some((t0, t1)) = sup.cut_line(v2(q.y, q.z), sd).into_iter().next() else {
            return Err(ConnError::new("the peg misses the support"));
        };
        add_pin(k, PinKind::Peg, c + dir * t0, dir, t1 - t0, d, Mat::Timber);
    }
    k.note(format!(
        "tenon {} mm long and a third of the member width; the mortise and tenon are not cut in the model",
        (tenon * 1000.0).round()
    ));
    Ok(())
}

/// Precast seat: bearing pad and dowel bars, on the column top or on a corbel of the face.
pub(super) fn dowel_seat(k: &mut Kit, sup: &Bar, beam: &Bar) -> Result<(), ConnError> {
    let node = meet(&[sup, beam])?;
    let d = k.p.pin.unwrap_or(0.02);
    let tpad = 0.01;
    let sc = spacing(Mat::Concrete, PinKind::Bar, d).unwrap();
    let (_, st, sinto) = sup.end_near(node);
    let top_mode = sup.column && sinto.z < -0.5 && (sup.axis(st) - node).len() <= beam.dims.h.max(beam.dims.b) + 0.05;
    let (seat, up, bx, ay, half_y, len_x, x_c) = if top_mode {
        let up = -sinto;
        let top = sup.axis(st);
        let bx = across(beam.u, up).normalized();
        let ay = up.cross(bx).normalized();
        let px = sup.reach(sdir(sup, bx));
        let py = sup.reach(sdir(sup, ay));
        let bw = beam.reach(sdir(beam, ay));
        k.node = top;
        (top, up, bx, ay, py.min(bw), 2.0 * px, 0.0)
    } else {
        let (_, wf) = meet_face(k, sup, beam)?;
        let n = wf.n;
        let up = across(UP, n).normalized();
        let ay = up.cross(n).normalized();
        let s_face = hit_plane(beam.c0, beam.u, wf.p, n)
            .ok_or_else(|| ConnError::new("the member is parallel to the support face"))?;
        let fp = beam.c0 + beam.u * s_face;
        let fp = fp + n * n.dot(wf.p - fp);
        let bh = beam.reach(-sdir(beam, up));
        let bw = beam.reach(sdir(beam, ay));
        let fw = (wf.face.b - wf.face.a).len() / 2.0;
        let lc = k.p.gap.unwrap_or((2.0 * sc.a4 + 0.05).max(0.25));
        let hc = (2.0 * bh).clamp(0.3, 0.6);
        let ctop = fp - up * (bh + tpad);
        let f = Frame { o: ctop, x: ay, y: up, z: n };
        let f = if f.x.cross(f.y).dot(f.z) > 0.0 { f } else { Frame { o: ctop, x: -ay, y: up, z: n } };
        let body = prism(section(rect2(-fw, -hc, fw, 0.0), vec![]), 0.0, lc);
        let mark = format!(
            "corbel {}x{}x{}",
            (2.0 * fw * 1000.0).round(),
            (hc * 1000.0).round(),
            (lc * 1000.0).round()
        );
        k.add(piece(Role::Corbel, f, body, "concrete;corbel".into(), mark));
        k.note("the corbel is cast with the support; its reinforcement is not modelled".into());
        (ctop, up, n, ay, fw.min(bw), lc, lc / 2.0)
    };
    // pad
    let fpad = frame_from(seat, up, bx);
    let py = (half_y - 0.02).max(0.04);
    let (x0, x1) = if top_mode {
        (-len_x / 2.0 + 0.02, len_x / 2.0 - 0.02)
    } else {
        (0.02, len_x - 0.02)
    };
    let two = 2.0 * (half_y - sc.a4) >= sc.a2;
    let ys: Vec<f64> = if two { vec![-(half_y - sc.a4), half_y - sc.a4] } else { vec![0.0] };
    let pts: Vec<V3> = ys.iter().map(|y| seat + bx * x_c + ay * *y).collect();
    let holes: Vec<(V2, f64)> = pts
        .iter()
        .map(|p| {
            let q = fpad.local(*p);
            (v2(q.x, q.y), d + 0.01)
        })
        .collect();
    let pad = k.plate(Role::Packer, fpad, rect2(x0, -py, x1, py), holes, tpad, 0.0);
    k.parts[pad].material = "elastomer;bearing pad".into();
    let emb_lo = k.p.embed.unwrap_or((15.0 * d).max(0.25));
    let emb_hi = (15.0 * d).max(0.2).min(beam.dims.h.max(beam.dims.b) * 0.8);
    for p in pts {
        add_pin(k, PinKind::Bar, p - up * emb_lo, up, emb_lo + tpad + emb_hi, d, Mat::Concrete);
    }
    k.note("grout the dowel sleeves in the beam after placing".into());
    Ok(())
}

/// Where a fastener's shank runs through a member: mean point of its samples inside the body.
fn inside(b: &Bar, o: V3, dir: V3, len: f64) -> Option<V3> {
    let n = 24;
    let pts: Vec<V3> = (0..=n)
        .map(|i| o + dir * (len * i as f64 / n as f64))
        .filter(|p| b.holds(*p, 0.0))
        .collect();
    if pts.is_empty() {
        return None;
    }
    let s = pts.iter().fold(V3::default(), |a, p| a + *p);
    Some(s * (1.0 / pts.len() as f64))
}

/// End and edge distance of a fastener at `p` along `dir` in a member.
fn distances(b: &Bar, p: V3, dir: V3) -> (Option<f64>, f64) {
    let q = b.local(p);
    let yz = v2(q.y, q.z);
    let par = dir.dot(b.u).abs();
    if par > 0.7 {
        // along the axis: the nearest outer edge in the section
        let r = &b.outer;
        let e = (0..r.len())
            .map(|i| {
                let (a, c) = (r[i], r[(i + 1) % r.len()]);
                let ab = c - a;
                let t = ((yz - a).dot(ab) / ab.dot(ab).max(1e-18)).clamp(0.0, 1.0);
                (a + ab * t - yz).len()
            })
            .fold(f64::MAX, f64::min);
        return (None, e);
    }
    let sd = sdir(b, dir);
    let e = v2(-sd.y, sd.x);
    let edge = (b.reach(e) - yz.dot(e)).min(b.reach(-e) + yz.dot(e));
    let end = (q.x - b.t0).min(b.t1 - q.x);
    (Some(end), edge)
}

/// Spacing, end and edge distances of every fastener in a timber or concrete member, and
/// clashes of pins with each other.
pub(super) fn pin_rules(c: &Conn, members: &[Member], out: &mut Vec<Finding>) {
    // (part, kind, d, o, dir, len)
    let mut fs: Vec<(usize, PinKind, f64, V3, V3, f64)> = c
        .pins
        .iter()
        .map(|p| (p.part, p.kind, p.d, p.o, p.dir, p.len))
        .collect();
    for (i, b) in &c.bolts {
        if !b.anchor {
            let start = b.o - b.dir * b.size.w_t;
            fs.push((*i, PinKind::Bolt, b.size.d, start, b.dir, b.length));
        }
    }
    let mm = |x: f64| (x * 1000.0).round();
    for (mi, m) in members.iter().enumerate() {
        let mt = c.mat(mi);
        if mt == Mat::Steel {
            continue;
        }
        let Ok(bar) = Bar::new(m) else { continue };
        let at: Vec<(usize, V3)> = fs
            .iter()
            .enumerate()
            .filter_map(|(j, f)| inside(&bar, f.3, f.4, f.5).map(|p| (j, p)))
            .collect();
        let (end_rule, edge_rule, sp_rule) = match mt {
            Mat::Timber => (Rule::TimberEnd, Rule::TimberEdge, Rule::TimberSpacing),
            _ => (Rule::ConcreteEdge, Rule::ConcreteEdge, Rule::ConcreteSpacing),
        };
        for (n, (j, p)) in at.iter().enumerate() {
            let (part, kind, d, _, dir, _) = fs[*j];
            let Some(s) = spacing(mt, kind, d) else { continue };
            let (end, edge) = distances(&bar, *p, dir);
            if let Some(e) = end {
                if e < s.a3 - 1e-4 {
                    out.push(Finding {
                        rule: end_rule,
                        part,
                        text: format!(
                            "{} D{} is {} mm from the end of {} member {}, under {} mm ({})",
                            kind.key(), mm(d), mm(e), mt.key(), mi + 1, mm(s.a3), s.source
                        ),
                    });
                }
            }
            if edge < s.a4 - 1e-4 {
                out.push(Finding {
                    rule: edge_rule,
                    part,
                    text: format!(
                        "{} D{} is {} mm from an edge of {} member {}, under {} mm ({})",
                        kind.key(), mm(d), mm(edge), mt.key(), mi + 1, mm(s.a4), s.source
                    ),
                });
            }
            for (j2, p2) in at.iter().skip(n + 1) {
                let (_, _, d2, _, dir2, _) = fs[*j2];
                let s2 = spacing(mt, fs[*j2].1, d2).unwrap_or(s);
                let delta = *p2 - *p;
                let delta = perp(delta, dir.normalized());
                let along = delta.dot(bar.u).abs();
                let acr = (delta - bar.u * delta.dot(bar.u)).len();
                let (a1, a2) = (s.a1.max(s2.a1), s.a2.max(s2.a2));
                // driven from opposite faces without overlapping: not a row
                let u = dir.normalized();
                let span = |f: &(usize, PinKind, f64, V3, V3, f64)| {
                    let (x, y) = (f.3.dot(u), (f.3 + f.4 * f.5).dot(u));
                    (x.min(y), x.max(y))
                };
                let ((l0, h0), (l1, h1)) = (span(&fs[*j]), span(&fs[*j2]));
                if l1 >= h0 - 1e-6 || l0 >= h1 - 1e-6 {
                    continue;
                }
                if dir.dot(dir2).abs() > 0.9 && along < a1 - 1e-4 && acr < a2 - 1e-4 {
                    out.push(Finding {
                        rule: sp_rule,
                        part,
                        text: format!(
                            "fasteners in {} member {} are {} mm apart along and {} mm across, under {} / {} mm ({})",
                            mt.key(), mi + 1, mm(along), mm(acr), mm(a1), mm(a2), s.source
                        ),
                    });
                }
            }
        }
    }
    for (a, p) in c.pins.iter().enumerate() {
        for q in c.pins.iter().skip(a + 1) {
            let dist = seg_dist(p.o, p.o + p.dir * p.len, q.o, q.o + q.dir * q.len);
            if dist < (p.d + q.d) / 2.0 - 1e-4 {
                out.push(Finding {
                    rule: Rule::Clash,
                    part: p.part,
                    text: format!("{} and {} clash (parts {} and {})", p.kind.key(), q.kind.key(), p.part, q.part),
                });
            }
        }
    }
    // plate thickness against the fasteners it carries (joinery families)
    if c.kind.is_joinery() {
        for (i, part) in c.parts.iter().enumerate() {
            if let super::PartQty::Plate { t, holes, .. } = &part.qty {
                if part.role == Role::Packer {
                    continue;
                }
                if let Some((_, d0)) = holes.iter().max_by(|x, y| x.1.total_cmp(&y.1)) {
                    if *t < 0.4 * (d0 - 0.001) - 1e-6 {
                        out.push(Finding {
                            rule: Rule::PlateBolt,
                            part: i,
                            text: format!(
                                "{} is thin for {} mm fasteners (under 0.4 d): the plate bears before the fastener",
                                part.mark,
                                mm(d0 - 0.001)
                            ),
                        });
                    }
                }
            }
        }
    }
}

/// Topology of joined members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topo {
    /// A column foot with nothing under it.
    Base,
    /// Column foot cast into a concrete footing.
    Embedded,
    /// One member's end on the side face of the other.
    EndToFace,
    /// A beam's end on a girder's face.
    Hanger,
    /// A member resting on a post top.
    Bearing,
    /// Two members end to end in line.
    EndToEnd,
    /// Two members crossing or overlapping away from their ends.
    Crossing,
    /// A brace end at a column, beam or brace.
    Bracing,
}

impl Topo {
    pub fn key(self) -> &'static str {
        match self {
            Topo::Base => "base",
            Topo::Embedded => "embedded",
            Topo::EndToFace => "end_to_face",
            Topo::Hanger => "hanger",
            Topo::Bearing => "bearing",
            Topo::EndToEnd => "end_to_end",
            Topo::Crossing => "crossing",
            Topo::Bracing => "bracing",
        }
    }
}

/// A member as the topology sees it.
#[derive(Clone, Debug)]
pub struct Joined<'a> {
    pub m: &'a Member,
    pub mat: Mat,
    pub column: bool,
    pub brace: bool,
}

/// A proposed connection: the members in the family's order (indices into the input), the
/// family (None when the materials take no part, e.g. a monolithic joint), params and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub topo: Topo,
    pub kind: Option<ConnKind>,
    pub order: Vec<usize>,
    pub params: Params,
    pub reason: String,
}

fn with_mats(order: &[usize], ms: &[&Joined]) -> Params {
    Params {
        mat: Some(order.iter().map(|i| ms[*i].mat).collect()),
        ..Params::default()
    }
}

/// The connection a column foot with nothing below takes.
pub fn propose_base(col: &Joined) -> Proposal {
    let (kind, topo, reason) = match col.mat {
        Mat::Steel => (Some(ConnKind::BasePlate), Topo::Base, "steel column foot: base plate with anchor rods"),
        Mat::Timber => (
            Some(ConnKind::BasePlate),
            Topo::Base,
            "timber post foot: steel base plate with anchors, keep the end grain clear of the floor",
        ),
        Mat::Concrete => (
            None,
            Topo::Embedded,
            "concrete column foot: cast into the footing with starter bars (reinforcement, not a connection part)",
        ),
    };
    Proposal {
        topo,
        kind,
        order: vec![0],
        params: Params { mat: Some(vec![col.mat]), ..Params::default() },
        reason: reason.into(),
    }
}

/// Classifies a pair of members and picks the family for their materials; None when they
/// do not meet.
pub fn propose(a: &Joined, b: &Joined) -> Option<Proposal> {
    let (ba, bb) = (Bar::new(a.m).ok()?, Bar::new(b.m).ok()?);
    let ends = |x: &Bar| [x.axis(x.t0), x.axis(x.t1)];
    let r = |x: &Bar| x.dims.h.max(x.dims.b) / 2.0;
    let (ra, rb) = (r(&ba), r(&bb));
    let (ea, eb) = (ends(&ba), ends(&bb));
    let gap = seg_dist(ea[0], ea[1], eb[0], eb[1]);
    if gap > ra + rb + 0.02 {
        return None;
    }
    let near_axis = |p: V3, o: &[V3; 2], reach: f64| seg_dist(o[0], o[1], p, p) <= reach + 0.02;
    let a_end = ea.iter().any(|p| near_axis(*p, &eb, rb + ra));
    let b_end = eb.iter().any(|p| near_axis(*p, &ea, ra + rb));
    let ends_meet = ea.iter().any(|p| eb.iter().any(|q| (*p - *q).len() <= ra.max(rb) + 0.02));
    let parallel = ba.u.dot(bb.u).abs() > 0.98;
    let ms = [a, b];
    let pick = |topo: Topo, kind: Option<ConnKind>, order: Vec<usize>, reason: &str| {
        Some(Proposal {
            params: with_mats(&order, &ms),
            topo,
            kind,
            order,
            reason: reason.into(),
        })
    };
    use Mat::*;
    if parallel && ends_meet {
        let both_cols = a.column && b.column;
        let order = if both_cols && ea[0].z > eb[0].z { vec![1, 0] } else { vec![0, 1] };
        return match (a.mat, b.mat) {
            (Steel, Steel) => pick(
                Topo::EndToEnd,
                Some(if both_cols { ConnKind::ColumnSplice } else { ConnKind::BeamSplice }),
                order,
                "steel members in line: bolted splice",
            ),
            (Timber, Timber) => pick(Topo::EndToEnd, Some(ConnKind::HalfLap), order, "timbers in line: bolted lap splice"),
            _ => pick(Topo::EndToEnd, None, order, "concrete or mixed members in line: cast with couplers (reinforcement, not a part)"),
        };
    }
    // brace ends
    if a.brace != b.brace {
        let (h, br) = if a.brace { (1, 0) } else { (0, 1) };
        return match (ms[h].mat, ms[br].mat) {
            (Steel, Steel) => pick(Topo::Bracing, Some(ConnKind::BracingGusset), vec![h, br], "steel brace: gusset plate with bolts"),
            (Timber, Timber) => pick(Topo::Bracing, Some(ConnKind::MortiseTenon), vec![h, br], "timber brace: pegged mortise and tenon"),
            (_, Steel) => pick(Topo::Bracing, Some(ConnKind::BracingGusset), vec![h, br], "steel brace: gusset fixed to the host"),
            _ => pick(Topo::Bracing, Some(ConnKind::BeamBracket), vec![h, br], "brace end in a bracket on the host"),
        };
    }
    // a member on a post top
    for (p, q) in [(0usize, 1usize), (1, 0)] {
        let (bp, bq) = if p == 0 { (&ba, &bb) } else { (&bb, &ba) };
        if !ms[p].column || ms[q].column {
            continue;
        }
        let top = if bp.axis(bp.t1).z > bp.axis(bp.t0).z { bp.axis(bp.t1) } else { bp.axis(bp.t0) };
        let qb = bq.axis(bq.local(top).x);
        let above = (qb - top).z;
        if above > -0.02 && above <= bq.dims.h.max(bq.dims.b) + 0.05 && perp(qb - top, UP).len() < r(bp) + 0.02 {
            return match (ms[p].mat, ms[q].mat) {
                (Concrete, _) | (_, Concrete) => pick(Topo::Bearing, Some(ConnKind::DowelSeat), vec![p, q], "seated on the column top: bearing pad and dowel bars"),
                _ => pick(Topo::Bearing, Some(ConnKind::PostCap), vec![p, q], "resting on the post top: post cap saddle with fasteners"),
            };
        }
    }
    // an end on the other's face
    if a_end != b_end || (a_end && b_end && !ends_meet) {
        let (sup, mem) = if b_end && !a_end { (0, 1) } else { (1, 0) };
        let hanger = !ms[sup].column && !ms[mem].column;
        let topo = if hanger { Topo::Hanger } else { Topo::EndToFace };
        return match (ms[sup].mat, ms[mem].mat) {
            (Steel, Steel) => pick(topo, Some(ConnKind::Pinned), vec![sup, mem], "steel beam end on a steel face: fin plate (rigid_end_plate for moment)"),
            (_, Steel) => {
                let mut pr = pick(topo, Some(ConnKind::Pinned), vec![sup, mem], "steel beam on a timber or concrete face: end plate bolted through");
                if let Some(p) = pr.as_mut() {
                    p.params.variant = Some("end_plate".into());
                }
                pr
            }
            (Concrete, Concrete) => pick(topo, Some(ConnKind::DowelSeat), vec![sup, mem], "precast beam on a concrete face: corbel, bearing pad and dowel bars"),
            (Steel, Timber) => pick(topo, Some(ConnKind::BeamBracket), vec![sup, mem], "timber on steel: bracket welded to the steel, screwed into the timber"),
            (Timber, Timber) if !hanger => pick(topo, Some(ConnKind::BeamBracket), vec![sup, mem], "timber beam on a post face: steel bracket with screws (mortise_tenon for a carpentry joint)"),
            (Timber, Timber) => pick(topo, Some(ConnKind::BeamBracket), vec![sup, mem], "joist on a timber girder: joist hanger with screws"),
            _ => pick(topo, Some(ConnKind::BeamBracket), vec![sup, mem], "bracket fixed with screw anchors or screws by material"),
        };
    }
    // crossing away from the ends
    if !a_end && !b_end {
        let (lo, hi) = if ea[0].z + ea[1].z <= eb[0].z + eb[1].z { (0, 1) } else { (1, 0) };
        return match (a.mat, b.mat) {
            (Steel, Steel) => pick(Topo::Crossing, Some(ConnKind::PurlinCleat), vec![lo, hi], "steel member over steel: cleat on the lower member"),
            (Timber, Timber) | (Timber, Steel) | (Steel, Timber) => {
                pick(Topo::Crossing, Some(ConnKind::HalfLap), vec![lo, hi], "crossing members: half lap, through-bolted")
            }
            _ => pick(Topo::Crossing, None, vec![lo, hi], "concrete crossing: monolithic, no part"),
        };
    }
    None
}
