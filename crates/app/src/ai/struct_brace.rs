// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a frame is stiffened sideways. A bay is two columns a beam (or a flat slab) joins; bays
//! over each other make a stack from the foundation to the roof. Each of the two main directions
//! of the plan gets stacks on its two outermost lines that no door or window stands in: braces in
//! steel and timber frames, walls in concrete ones. Clear-span roof frames resist across by
//! themselves and take bracing in the roof plane beside the braced bay.

use super::member_fit::{Stuff, P};
use super::rows::sql_rows;
use super::struct_load::{Kind, TakeDown, Unit, BEARING};
use ddc_model::Model;

type Xy = (f64, f64);

/// One storey of a stack: the foot and head of both columns, the depth of the beam at the head.
#[derive(Clone, Debug)]
struct Panel {
    lo: (f64, f64),
    hi: (f64, f64),
    beam: f64,
}

#[derive(Clone, Debug)]
struct Stack {
    p: Xy,
    q: Xy,
    level: i64,
    stuff: Stuff,
    /// Half the size of the columns, taken off a wall between them.
    half: f64,
    panels: Vec<Panel>,
}

impl Stack {
    fn width(&self) -> f64 {
        (self.q.0 - self.p.0).hypot(self.q.1 - self.p.1)
    }

    fn mid(&self) -> Xy {
        ((self.p.0 + self.q.0) / 2.0, (self.p.1 + self.q.1) / 2.0)
    }
}

/// What to place, in world coordinates.
#[derive(Default, Debug)]
pub(super) struct Found {
    /// Ends, the level they belong to, the material, and whether it lies in the roof plane.
    pub braces: Vec<(P, P, i64, Stuff, bool)>,
    /// Axis, foot z, height, thickness, level.
    pub walls: Vec<(Xy, Xy, f64, f64, f64, i64)>,
    /// Door in wall `.0` of the list above: distance along, width, height.
    pub doors: Vec<(usize, f64, f64, f64)>,
    pub notes: Vec<String>,
}

fn close(a: Xy, b: Xy) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) < 0.3
}

fn foot(u: &Unit) -> Xy {
    (u.pts[0].0, u.pts[0].1)
}

/// Every stack of the model: pairs of columns a beam runs between, and neighbours under a flat
/// slab.
fn stacks(td: &TakeDown, main: Xy) -> Vec<Stack> {
    let mut heads: Vec<(Xy, Xy, f64, f64, f64)> = vec![];
    let col = |i: usize| td.units.get(i).filter(|u| u.kind == Kind::Column);
    for u in td.units.iter().filter(|u| matches!(u.kind, Kind::Beam | Kind::Truss) && !td.portal(u)) {
        let mut on: Vec<&(f64, usize, f64)> = u.on.iter().filter(|o| col(o.1).is_some()).collect();
        on.sort_by(|a, b| a.0.total_cmp(&b.0));
        for w in on.windows(2) {
            if let (Some(a), Some(b)) = (col(w[0].1), col(w[1].1)) {
                heads.push((foot(a), foot(b), u.at(w[0].0).2, u.at(w[1].0).2, u.h.min(1.0)));
            }
        }
    }
    for d in &td.decks {
        let cols: Vec<Xy> = d.by.iter().filter_map(|i| col(*i)).map(foot).collect();
        let z = d.top - d.thick;
        for (i, a) in cols.iter().enumerate() {
            for axis in [main, (-main.1, main.0)] {
                // the next column ahead along the axis
                let ahead = cols.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, b)| {
                    let v = (b.0 - a.0, b.1 - a.1);
                    let (along, off) = (v.0 * axis.0 + v.1 * axis.1, v.0 * axis.1 - v.1 * axis.0);
                    (along > 1.0 && off.abs() < along * 0.2).then_some((along, *b))
                });
                if let Some((_, b)) = ahead.min_by(|x, y| x.0.total_cmp(&y.0)) {
                    heads.push((*a, b, z, z, 0.0));
                }
            }
        }
    }
    let mut out: Vec<Stack> = vec![];
    for (a, b, za, zb, beam) in heads {
        let (p, q, zp, zq) = if (a.0, a.1) <= (b.0, b.1) { (a, b, za, zb) } else { (b, a, zb, za) };
        if !(1.5..=14.0).contains(&(q.0 - p.0).hypot(q.1 - p.1)) {
            continue;
        }
        let panel = Panel { lo: (0.0, 0.0), hi: (zp, zq), beam };
        if let Some(s) = out.iter_mut().find(|s| close(s.p, p) && close(s.q, q)) {
            if !s.panels.iter().any(|x| (x.hi.0 - zp).abs() < 1.0) {
                s.panels.push(panel);
            }
            continue;
        }
        let under = |at: Xy| {
            let cols = td.units.iter().filter(|u| u.kind == Kind::Column && close(foot(u), at));
            cols.min_by(|a, b| a.pts[0].2.total_cmp(&b.pts[0].2))
        };
        let (Some(c), Some(d)) = (under(p), under(q)) else { continue };
        out.push(Stack { p, q, level: c.level, stuff: c.stuff, half: c.b.max(c.h).max(d.b.max(d.h)) / 2.0, panels: vec![panel] });
    }
    for s in &mut out {
        let z = |at: Xy| {
            let feet = td.units.iter().filter(|u| u.kind == Kind::Column && close(foot(u), at)).map(|u| u.pts[0].2);
            feet.fold(f64::INFINITY, f64::min)
        };
        let mut lo = (z(s.p), z(s.q));
        s.panels.sort_by(|a, b| a.hi.0.total_cmp(&b.hi.0));
        for p in &mut s.panels {
            p.lo = lo;
            // a low deck makes no storey: the panel above starts at the foot
            if p.hi.0 - lo.0 > 1.0 && p.hi.1 - lo.1 > 1.0 {
                lo = p.hi;
            }
        }
        s.panels.retain(|p| p.hi.0 - p.lo.0 > 1.0 && p.hi.1 - p.lo.1 > 1.0);
    }
    out.retain(|s| !s.panels.is_empty());
    out
}

/// The main direction of the plan: beams weighted by length, a right angle counting as none.
fn main_direction(td: &TakeDown) -> Xy {
    let (mut c, mut s) = (0.0, 0.0);
    for u in td.units.iter().filter(|u| matches!(u.kind, Kind::Beam | Kind::Truss | Kind::Wall)) {
        let d = u.dir();
        let a = 4.0 * d.1.atan2(d.0);
        c += a.cos() * u.len();
        s += a.sin() * u.len();
    }
    let a = if c.hypot(s) < 1e-6 { 0.0 } else { s.atan2(c) / 4.0 };
    (a.cos(), a.sin())
}

/// A door or window: its ends in plan, foot and head.
struct Hole {
    a: Xy,
    b: Xy,
    z0: f64,
    z1: f64,
}

fn holes(m: &Model) -> Vec<Hole> {
    let sql = "SELECT w.ax, w.ay, w.bx, w.by, l.elevation + w.base_offset, o.along, o.width, o.sill, o.height, COALESCE(w.bulge, 0) \
               FROM opening o JOIN wall w ON w.id = o.wall JOIN level l ON l.id = w.level";
    sql_rows(m, sql, |r| {
        let mut v: Vec<f64> = (0..10).map(|i| r.get::<_, f64>(i)).collect::<Result<_, _>>()?;
        let (a, b) = ddc_geom::arc::opening_axis(ddc_geom::v2(v[0], v[1]), ddc_geom::v2(v[2], v[3]), v[9], v[5], v[6]);
        v[..4].copy_from_slice(&[a.x, a.y, b.x, b.y]);
        let len = (v[2] - v[0]).hypot(v[3] - v[1]).max(1e-9);
        let at = |s: f64| (v[0] + (v[2] - v[0]) * s / len, v[1] + (v[3] - v[1]) * s / len);
        Ok(Hole { a: at(v[5]), b: at(v[5] + v[6]), z0: v[4] + v[7], z1: v[4] + v[7] + v[8] })
    })
}

/// A door or window stands in a panel of the stack.
fn blocked(s: &Stack, holes: &[Hole]) -> bool {
    let w = s.width();
    let u = ((s.q.0 - s.p.0) / w, (s.q.1 - s.p.1) / w);
    let on = |x: Xy| {
        let v = (x.0 - s.p.0, x.1 - s.p.1);
        (v.0 * u.0 + v.1 * u.1, (v.0 * u.1 - v.1 * u.0).abs())
    };
    holes.iter().any(|h| {
        let (a, b) = (on(h.a), on(h.b));
        let beside = a.1 < 0.7 && b.1 < 0.7 && a.0.min(b.0) < w - 0.1 && a.0.max(b.0) > 0.1;
        beside && s.panels.iter().any(|p| h.z0 < p.hi.0 - 0.1 && h.z1 > p.lo.0 + 0.1)
    })
}

/// Lines across `n` that braces or bearing walls already stiffen along `d`.
fn stiff_lines(m: &Model, td: &TakeDown, d: Xy, n: Xy) -> Vec<f64> {
    let along = |v: Xy| (v.0 * d.0 + v.1 * d.1).abs() > 0.9 * v.0.hypot(v.1);
    let braces: Vec<[f64; 6]> =
        sql_rows(m, "SELECT ax, ay, az, bx, by, bz FROM brace", |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?]));
    let mut at: Vec<f64> = braces
        .iter()
        .filter(|b| (b[5] - b[2]).abs() > 1.0 && along((b[3] - b[0], b[4] - b[1])))
        .map(|b| b[0] * n.0 + b[1] * n.1)
        .collect();
    let rigid = |u: &&Unit| u.kind == Kind::Wall && u.b >= BEARING && u.stuff == Stuff::Concrete && u.len() >= 1.5 && u.on.is_empty();
    at.extend(td.units.iter().filter(rigid).filter(|u| along(u.dir())).map(|u| u.pts[0].0 * n.0 + u.pts[0].1 * n.1));
    at.sort_by(f64::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    at
}

fn lerp(a: P, b: P) -> P {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0)
}

/// Braces of one panel by pattern; `flip` turns a single diagonal the other way.
fn panel_braces(s: &Stack, p: &Panel, pattern: &str, flip: bool) -> Vec<(P, P)> {
    let at = |x: Xy, z: f64| (x.0, x.1, z);
    let (pl, ql, ph, qh) = (at(s.p, p.lo.0), at(s.q, p.lo.1), at(s.p, p.hi.0), at(s.q, p.hi.1));
    let wide = s.width() / (p.hi.0 - p.lo.0);
    let pattern = match pattern {
        "auto" if s.stuff == Stuff::Timber && wide < 2.2 => "single",
        // a brace flatter than about 25 degrees does little: split the bay
        "auto" if wide > 2.2 => "chevron",
        "auto" => "x",
        p => p,
    };
    match pattern {
        "single" if flip => vec![(ql, ph)],
        "single" => vec![(pl, qh)],
        "chevron" => vec![(pl, lerp(ph, qh)), (ql, lerp(ph, qh))],
        "v" => vec![(ph, lerp(pl, ql)), (qh, lerp(pl, ql))],
        _ => vec![(pl, qh), (ql, ph)],
    }
}

/// Which stacks of a direction to stiffen: on the two outermost lines the one nearest the
/// middle, on lines longer than 48 m one near either end.
fn choose<'a>(all: &'a [Stack], d: Xy, n: Xy, holes: &[Hole], notes: &mut Vec<String>, word: &str) -> Vec<&'a Stack> {
    let dir = |s: &Stack| {
        let w = s.width();
        ((s.q.0 - s.p.0) * d.0 + (s.q.1 - s.p.1) * d.1).abs() / w > 0.9
    };
    let mine: Vec<&Stack> = all.iter().filter(|s| dir(s)).collect();
    let off = |s: &Stack| s.mid().0 * n.0 + s.mid().1 * n.1;
    // lines of nearly the building's height (eaves beside a ridge), bays over all storeys of theirs
    let height = |s: &Stack| s.panels.last().map_or(0.0, |p| p.hi.0) - s.panels.first().map_or(0.0, |p| p.lo.0);
    let tallest = mine.iter().map(|s| height(s)).fold(0.0, f64::max);
    let full = |s: &Stack| mine.iter().filter(|o| (off(o) - off(s)).abs() < 1.5).all(|o| o.panels.len() <= s.panels.len());
    let open: Vec<&Stack> = mine.iter().copied().filter(|s| height(s) > 0.6 * tallest && full(s) && !blocked(s, holes)).collect();
    if open.is_empty() {
        notes.push(if mine.is_empty() {
            format!("no beam or slab joins two columns {word}: add eaves beams or ties there, then brace again")
        } else {
            format!("a door or window stands in every bay {word}: free one bay from the ground to the roof, or take kind core")
        });
        return vec![];
    }
    let pos = |s: &Stack| s.mid().0 * d.0 + s.mid().1 * d.1;
    let (lo, hi) = open.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, s| (a.0.min(off(s)), a.1.max(off(s))));
    let (from, to) = mine.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, s| (a.0.min(pos(s)), a.1.max(pos(s))));
    let lines = if hi - lo > 1.0 { vec![lo, hi] } else { vec![lo] };
    if lines.len() == 1 {
        notes.push(format!("only one line of columns can be stiffened {word}: the plan twists about it, stiffen a second line"));
    }
    let targets = if to - from > 48.0 { vec![from + (to - from) * 0.12, to - (to - from) * 0.12] } else { vec![(from + to) / 2.0] };
    let mut out: Vec<&Stack> = vec![];
    for line in lines {
        for t in &targets {
            let here = open.iter().copied().filter(|s| (off(s) - line).abs() < 1.5);
            let best = here.min_by(|a, b| {
                let k = |s: &Stack| (pos(s) - t).abs();
                k(a).total_cmp(&k(b)).then(pos(a).total_cmp(&pos(b)))
            });
            if let Some(s) = best {
                if !out.iter().any(|o| std::ptr::eq(*o, s)) {
                    out.push(s);
                }
            }
        }
    }
    out
}

/// X bracing in the roof plane between the clear-span frames at both columns of a braced bay.
fn roof_plane(td: &TakeDown, s: &Stack) -> Vec<(P, P, i64, Stuff, bool)> {
    let frame = |at: Xy| {
        td.units.iter().find(|u| td.portal(u) && u.on.iter().any(|o| close(foot(&td.units[o.1]), at)))
    };
    let (Some(a), Some(b)) = (frame(s.p), frame(s.q)) else { return vec![] };
    if std::ptr::eq(a, b) {
        return vec![];
    }
    let same = a.dir().0 * b.dir().0 + a.dir().1 * b.dir().1 > 0.0;
    let half = ((a.len() / 2.0 / s.width()).round() as usize).max(1);
    let n = 2 * half;
    let at = |u: &Unit, k: usize, turn: bool| {
        let t = k as f64 / n as f64;
        u.at(u.len() * if turn { 1.0 - t } else { t })
    };
    let mut out = vec![];
    for k in 0..n {
        let (a0, a1, b0, b1) = (at(a, k, false), at(a, k + 1, false), at(b, k, !same), at(b, k + 1, !same));
        out.push((a0, b1, a.level, a.stuff, true));
        out.push((a1, b0, a.level, a.stuff, true));
    }
    out
}

/// Bracing or shear walls for both directions of the plan.
pub(super) fn stiffen(m: &Model, td: &TakeDown, pattern: &str) -> Result<Found, String> {
    if !td.units.iter().any(|u| u.kind == Kind::Column) {
        return Err("no columns: a wall building is stiff by its walls; place columns and beams first".into());
    }
    let d0 = main_direction(td);
    let all = stacks(td, d0);
    let holes = holes(m);
    let mut out = Found::default();
    let mut roofed: Vec<(f64, f64)> = vec![];
    for (d, n) in [(d0, (-d0.1, d0.0)), ((-d0.1, d0.0), d0)] {
        let word = if d.0.abs() >= d.1.abs() { "along x".to_string() } else { "along y".to_string() };
        let have = stiff_lines(m, td, d, n);
        if have.len() >= 2 {
            out.notes.push(format!("{word}: {} lines are stiffened already, nothing added", have.len()));
            continue;
        }
        let frames = td.units.iter().filter(|u| td.portal(u) && u.stuff != Stuff::Timber && (u.dir().0 * d.0 + u.dir().1 * d.1).abs() > 0.9).count();
        if frames >= 2 {
            out.notes.push(format!("{word}: the {frames} clear-span frames resist sideways by stiff knees, no bracing in the clear span"));
            continue;
        }
        let mut stacks = choose(&all, d, n, &holes, &mut out.notes, &word);
        stacks.retain(|s| !have.iter().any(|h| (s.mid().0 * n.0 + s.mid().1 * n.1 - h).abs() < 1.0));
        for s in stacks {
            if s.stuff == Stuff::Concrete {
                let w = s.width();
                let (ux, uy) = ((s.q.0 - s.p.0) / w, (s.q.1 - s.p.1) / w);
                let cut = s.half;
                if w - 2.0 * cut < 1.0 {
                    continue;
                }
                let (a, b) = ((s.p.0 + ux * cut, s.p.1 + uy * cut), (s.q.0 - ux * cut, s.q.1 - uy * cut));
                for p in &s.panels {
                    let lo = p.lo.0.max(p.lo.1);
                    let h = p.hi.0.min(p.hi.1) - p.beam / 2.0 - lo;
                    if h > 1.0 {
                        let t = ((h / 25.0 / 0.05).ceil() * 0.05).max(0.2);
                        out.walls.push((a, b, lo, h, t, s.level));
                    }
                }
                continue;
            }
            for (k, p) in s.panels.iter().enumerate() {
                for (a, b) in panel_braces(s, p, pattern, k % 2 == 1) {
                    out.braces.push((a, b, s.level, s.stuff, false));
                }
            }
            let mid = s.mid();
            let pos = mid.0 * d.0 + mid.1 * d.1;
            if !roofed.iter().any(|r| r.0 == d.0 && (r.1 - pos).abs() < 1.0) {
                let v = roof_plane(td, s);
                if !v.is_empty() {
                    roofed.push((d.0, pos));
                    out.braces.extend(v);
                }
            }
        }
    }
    Ok(out)
}

/// A core of four walls through all storeys with a door on each: in the rectangle given, or near
/// the middle of the floors where no column stands.
pub(super) fn core(td: &TakeDown, rect: Option<(Xy, Xy)>) -> Result<Found, String> {
    let mut floors: Vec<_> = td.decks.iter().filter(|d| d.slab.is_some() && !d.by.is_empty()).collect();
    floors.sort_by(|a, b| a.top.total_cmp(&b.top));
    let top = floors.last().ok_or("no floor stands on the frame yet: place columns and slabs first")?;
    let ring = &top.rings[0];
    let bounds = |k: fn(&Xy) -> f64| ring.iter().map(k).fold((f64::INFINITY, f64::NEG_INFINITY), |a, v| (a.0.min(v), a.1.max(v)));
    let ((x0, x1), (y0, y1)) = (bounds(|p| p.0), bounds(|p| p.1));
    let cols: Vec<Xy> = td.units.iter().filter(|u| u.kind == Kind::Column).map(foot).collect();
    let clear = |a: Xy, b: Xy| {
        let free = |c: &Xy| c.0 < a.0 - 0.4 || c.0 > b.0 + 0.4 || c.1 < a.1 - 0.4 || c.1 > b.1 + 0.4;
        let on_floor = [a, (b.0, a.1), b, (a.0, b.1)].iter().all(|p| floors.iter().all(|d| super::struct_load::inside(&d.rings[..1], *p)));
        cols.iter().all(free) && on_floor
    };
    let (a, b) = match rect {
        Some((p, q)) => ((p.0.min(q.0), p.1.min(q.1)), (p.0.max(q.0), p.1.max(q.1))),
        None => {
            let mid = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let mut found = None;
            'size: for k in [0.3, 0.22, 0.15] {
                let (w, h) = (((x1 - x0) * k).clamp(2.6, 8.0), ((y1 - y0) * k).clamp(2.6, 6.0));
                let mut at: Vec<Xy> = (-12..=12).flat_map(|i| (-12..=12).map(move |j| (i as f64 * 0.5, j as f64 * 0.5))).collect();
                at.sort_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)));
                for o in at {
                    let c = (mid.0 + o.0, mid.1 + o.1);
                    let (a, b) = ((c.0 - w / 2.0, c.1 - h / 2.0), (c.0 + w / 2.0, c.1 + h / 2.0));
                    if clear(a, b) {
                        found = Some((a, b));
                        break 'size;
                    }
                }
            }
            found.ok_or("no place for a core clear of the columns near the middle of the plan: give rect [x0, y0, x1, y1]")?
        }
    };
    if b.0 - a.0 < 1.5 || b.1 - a.1 < 1.5 {
        return Err("a core needs at least 1.5 m on each side".into());
    }
    let base = td.units.iter().filter(|u| u.kind == Kind::Column && u.on.is_empty());
    let first = base.min_by(|p, q| p.pts[0].2.total_cmp(&q.pts[0].2)).ok_or("no columns: place the frame first")?;
    let mut lo = first.pts[0].2;
    let mut out = Found::default();
    for d in floors {
        let h = d.top - d.thick - lo;
        if h < 2.0 {
            continue;
        }
        let corners = [a, (b.0, a.1), b, (a.0, b.1)];
        let t = ((h / 25.0 / 0.05).ceil() * 0.05).max(0.2);
        for k in 0..4 {
            if k == 0 {
                out.doors.push((out.walls.len(), (b.0 - a.0) / 2.0 - 0.5, 1.0, 2.1f64.min(h - 0.2)));
            }
            out.walls.push((corners[k], corners[(k + 1) % 4], lo, h, t, first.level));
        }
        lo = d.top;
    }
    if out.walls.is_empty() {
        return Err("no storey higher than 2 m under a floor: nothing for a core to stand through".into());
    }
    out.notes.push(format!("core {:.1} x {:.1} m from [{:.2}, {:.2}], one door per storey", b.0 - a.0, b.1 - a.1, a.0, a.1));
    Ok(out)
}
