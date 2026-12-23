// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Members the chat places meet what holds them. An end within reach of a column, a member end,
//! the axis of a member it frames into or a wall top lands on it; a column comes onto a grid
//! node near it; a member that doubles one already there is left out; a member without a type
//! gets a section sized for its span; a beam end that still meets nothing is named in the reply.

use super::exec::{ModelStep, NewResolved};
use super::plan::{CompileCx, ElRef, IdOrNew, NewElem, PlanError};
use super::rows;
use ddc_model::{MemberShape, Model};
use std::collections::HashMap;

pub(super) type P = (f64, f64, f64);

/// Reach of a member end to the node it is meant to meet, m (the brace tool's reach).
pub(super) const SNAP: f64 = 0.3;
/// Reach of a column foot to a grid node: a slip of the pen, never a column set off its grid, m.
const GRID_SNAP: f64 = 0.1;
/// Ends this close meet, m.
pub(super) const MEET: f64 = 0.02;
/// Two members whose ends are this close are one member twice, m.
const SAME: f64 = 0.01;
/// An end runs into a member's axis only across it, never along a near-parallel one (cos 20°).
const ACROSS: f64 = 0.94;
/// Reach of a member end down or up onto a wall top it stands over, m.
const TOP_REACH: f64 = 0.6;

/// What may hold a member's end besides columns and members.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Hold {
    /// a beam: a wall in its body (a pocket) or on its top
    Beam,
    /// a brace: as a beam, and the ground
    Brace,
    /// a truss: only a wall top
    Truss,
}

/// A level at least this far above is the one a column without a top reaches, m.
pub(super) const STOREY_MIN: f64 = 1.0;

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1, a.2 - b.2)
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1 + a.2 * b.2
}

fn dist(a: P, b: P) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

fn unit(a: P) -> P {
    let l = dot(a, a).sqrt();
    if l < 1e-12 {
        (0.0, 0.0, 0.0)
    } else {
        (a.0 / l, a.1 / l, a.2 / l)
    }
}

/// The point of segment `a`-`b` nearest to `p`.
fn nearest(a: P, b: P, p: P) -> P {
    let d = sub(b, a);
    let l2 = dot(d, d);
    if l2 < 1e-12 {
        return a;
    }
    let t = (dot(sub(p, a), d) / l2).clamp(0.0, 1.0);
    (a.0 + d.0 * t, a.1 + d.1 * t, a.2 + d.2 * t)
}

/// A straight member, ends absolute; `id` 0 for one of the call being placed.
#[derive(Clone, Debug)]
pub(super) struct Seg {
    pub kind: &'static str,
    pub id: i64,
    pub a: P,
    pub b: P,
}

/// A wall as a bearing: its axis in plan, half its thickness, foot and top z.
#[derive(Clone, Debug)]
pub(super) struct Bearing {
    a: (f64, f64),
    b: (f64, f64),
    half: f64,
    z0: f64,
    z1: f64,
}

impl Bearing {
    /// Distance in plan from the wall axis, and the axis point nearest to `p`.
    fn plan(&self, p: P) -> (f64, P) {
        let q = nearest(
            (self.a.0, self.a.1, 0.0),
            (self.b.0, self.b.1, 0.0),
            (p.0, p.1, 0.0),
        );
        ((p.0 - q.0).hypot(p.1 - q.1), q)
    }
}

/// The straight members and walls of a model, with the elevation of every level.
pub(super) struct Frame {
    pub segs: Vec<Seg>,
    pub walls: Vec<Bearing>,
    pub z: HashMap<i64, f64>,
}

type ColRow = (
    i64,
    i64,
    Option<i64>,
    f64,
    f64,
    f64,
    f64,
    Option<f64>,
    Option<f64>,
);
type BarRow = (i64, i64, f64, f64, f64, f64, f64, f64, f64);

impl Frame {
    pub(super) fn of(m: &Model) -> Frame {
        let z: HashMap<i64, f64> = m
            .level_list()
            .unwrap_or_default()
            .into_iter()
            .map(|l| (l.0, l.2))
            .collect();
        let lz = |id: i64| z.get(&id).copied().unwrap_or(0.0);
        let mut segs = vec![];
        let cols: Vec<ColRow> = rows::sql_rows(
            m,
            "SELECT id, level, top_level, x, y, base_offset, top_offset, tx, ty FROM col",
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            },
        );
        for (id, l, tl, x, y, bo, to, tx, ty) in cols {
            let top = (tx.unwrap_or(x), ty.unwrap_or(y), lz(tl.unwrap_or(l)) + to);
            segs.push(Seg {
                kind: "column",
                id,
                a: (x, y, lz(l) + bo),
                b: top,
            });
        }
        for (table, bulge) in [("beam", "bulge"), ("brace", "0.0")] {
            let sql = format!("SELECT id, level, ax, ay, az, bx, by, bz, {bulge} FROM {table}");
            let bars: Vec<BarRow> = rows::sql_rows(m, &sql, |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            });
            for (id, l, ax, ay, az, bx, by, bz, bu) in bars {
                // an arc beam has no straight axis to meet
                if bu != 0.0 {
                    continue;
                }
                let e = lz(l);
                let kind = if table == "beam" { "beam" } else { "brace" };
                segs.push(Seg {
                    kind,
                    id,
                    a: (ax, ay, az + e),
                    b: (bx, by, bz + e),
                });
            }
        }
        let walls = rows::sql_rows(
            m,
            "SELECT w.level, w.ax, w.ay, w.bx, w.by, w.base_offset, w.height, \
             COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0.2) FROM wall w",
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    (r.get::<_, f64>(1)?, r.get::<_, f64>(2)?),
                    (r.get::<_, f64>(3)?, r.get::<_, f64>(4)?),
                    r.get::<_, f64>(5)?,
                    r.get::<_, f64>(6)?,
                    r.get::<_, f64>(7)?,
                ))
            },
        )
        .into_iter()
        .map(|(l, a, b, bo, h, t)| Bearing { a, b, half: t / 2.0, z0: lz(l) + bo, z1: lz(l) + bo + h })
        .collect();
        Frame { segs, walls, z }
    }

    fn lowest(&self) -> f64 {
        self.z
            .values()
            .copied()
            .fold(f64::INFINITY, f64::min)
            .min(0.0)
    }

    /// `p` already meets a column, a member axis, a wall or the ground as `hold` allows.
    pub(super) fn meets(&self, p: P, skip: Option<(&str, i64)>, hold: Hold) -> bool {
        if hold == Hold::Brace && (p.2 - self.lowest()).abs() <= MEET {
            return true;
        }
        let own = |s: &Seg| skip.is_some_and(|(k, id)| s.kind == k && s.id == id && id != 0);
        let foot = |w: &Bearing| if hold == Hold::Truss { w.z1 } else { w.z0 };
        self.segs
            .iter()
            .any(|s| !own(s) && dist(p, nearest(s.a, s.b, p)) <= MEET)
            || self.walls.iter().any(|w| {
                w.plan(p).0 <= w.half + MEET && p.2 >= foot(w) - MEET && p.2 <= w.z1 + MEET
            })
    }

    /// Where an end at `p` of a member running along `dir` lands, and on what: a column
    /// first, then the nearest member end or axis it crosses, then a wall top. `None` when it
    /// already meets something or nothing is within reach.
    pub(super) fn snap(&self, p: P, dir: P, hold: Hold) -> Option<(P, &'static str)> {
        if self.meets(p, None, hold) {
            return None;
        }
        let mut best: [Option<(f64, P)>; 3] = [None; 3];
        let mut offer = |k: usize, q: P| {
            let d = dist(p, q);
            let reach = if k == 2 { TOP_REACH.hypot(SNAP) } else { SNAP };
            if d <= reach && best[k].is_none_or(|b| d < b.0) {
                best[k] = Some((d, q));
            }
        };
        for s in &self.segs {
            if s.kind == "column" {
                offer(0, nearest(s.a, s.b, p));
                continue;
            }
            offer(1, s.a);
            offer(1, s.b);
            if dot(unit(sub(s.b, s.a)), dir).abs() < ACROSS {
                offer(1, nearest(s.a, s.b, p));
            }
        }
        for w in &self.walls {
            let (d, q) = w.plan(p);
            if (p.2 - w.z1).abs() > TOP_REACH {
                continue;
            }
            if d <= w.half + MEET {
                offer(2, (p.0, p.1, w.z1));
            } else if d <= w.half + SNAP {
                offer(2, (q.0, q.1, w.z1));
            }
        }
        const ON: [&str; 3] = ["a column", "a member", "a wall top"];
        best.iter().zip(ON).find_map(|(b, on)| b.map(|b| (b.1, on)))
    }

    /// The ends `a`, `b` (z from `level`) moved onto what holds them; the notes say what moved.
    pub(super) fn fit(&self, level: i64, a: P, b: P, hold: Hold) -> (P, P, Vec<String>) {
        let Some(&e) = self.z.get(&level) else {
            return (a, b, vec![]);
        };
        let (pa, pb) = ((a.0, a.1, a.2 + e), (b.0, b.1, b.2 + e));
        let dir = unit(sub(pb, pa));
        let mut notes = vec![];
        let mut end = |p: P, name: &str| match self.snap(p, dir, hold) {
            Some((q, on)) => {
                notes.push(format!("end {name} moved {:.2} m onto {on}", dist(p, q)));
                q
            }
            None => p,
        };
        let (qa, qb) = (end(pa, "a"), end(pb, "b"));
        // a member never shrinks to a point by landing both ends on one node
        if dist(qa, qb) < SNAP {
            return (a, b, vec![]);
        }
        ((qa.0, qa.1, qa.2 - e), (qb.0, qb.1, qb.2 - e), notes)
    }

    /// A member of `kind` from `a` to `b` (absolute) is there already.
    fn doubles(&self, kind: &str, a: P, b: P) -> bool {
        self.segs.iter().any(|s| {
            s.kind == kind
                && ((dist(s.a, a) <= SAME && dist(s.b, b) <= SAME)
                    || (dist(s.a, b) <= SAME && dist(s.b, a) <= SAME))
        })
    }
}

/// The ends of a member placed by the model's own call (brace, truss): z from `level`.
pub(super) fn fit_ends(m: &Model, level: i64, a: P, b: P, hold: Hold) -> (P, P) {
    let (a, b, _) = Frame::of(m).fit(level, a, b, hold);
    (a, b)
}

/// The braces of a panel whose opposite corners are `a` and `b` (z from `level`): `single` the
/// diagonal a-b, `x` both diagonals, `chevron` from the foot corners to the middle of the head,
/// `v` from the head corners to the middle of the foot. A panel in a vertical plane takes its
/// other corners straight above and below a and b; a flat one across in plan; a sloped one
/// the way the members there run.
pub(super) fn panel(
    m: &Model,
    level: i64,
    a: P,
    b: P,
    pattern: &str,
) -> Result<Vec<(P, P)>, String> {
    let (dx, dy, dz) = sub(b, a);
    let vertical = (a.0, a.1, b.2);
    let (upright, flat) = (dx.abs() < MEET || dy.abs() < MEET, dz.abs() < MEET);
    if (upright && flat) || (dx.abs() < MEET && dy.abs() < MEET) {
        return Err("a and b must be opposite corners of the panel: apart in plan and, for a wall panel, in height".into());
    }
    let wall = (vertical, (b.0, b.1, a.2));
    let other = if upright {
        wall
    } else if flat {
        ((a.0, b.1, a.2), (b.0, a.1, a.2))
    } else {
        // a sloped panel: the corner pair the members of the model hold best
        let f = Frame::of(m);
        let e = f.z.get(&level).copied().unwrap_or(0.0);
        let off = |p: P| {
            let p = (p.0, p.1, p.2 + e);
            f.segs
                .iter()
                .map(|s| dist(p, nearest(s.a, s.b, p)))
                .fold(f64::INFINITY, f64::min)
        };
        let along_y = ((a.0, b.1, b.2), (b.0, a.1, a.2));
        let along_x = ((b.0, a.1, b.2), (a.0, b.1, a.2));
        [wall, along_y, along_x]
            .into_iter()
            .map(|c| (off(c.0) + off(c.1), c))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map_or(wall, |c| c.1)
    };
    let (lo, hi) = (a.2.min(b.2), a.2.max(b.2));
    let mid = |z: f64| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, z);
    match pattern.trim().to_lowercase().as_str() {
        "single" | "diagonal" => Ok(vec![(a, b)]),
        "x" | "cross" => Ok(vec![(a, b), other]),
        "chevron" | "v" if !upright => Err(format!(
            "{pattern} bracing needs a wall panel: a and b one above the other's plan line"
        )),
        "chevron" => Ok(vec![((a.0, a.1, lo), mid(hi)), ((b.0, b.1, lo), mid(hi))]),
        "v" => Ok(vec![((a.0, a.1, hi), mid(lo)), ((b.0, b.1, hi), mid(lo))]),
        _ => Err(format!(
            "unknown pattern {}: single, x, chevron or v",
            super::fmt::text(pattern)
        )),
    }
}

/// Beams and columns of one `create_elements` call fitted onto the model: ends and feet moved
/// onto what holds them, doubles left out. Returns the indices kept and one note per change.
pub(super) fn fit_items(m: &Model, items: &mut [NewElem]) -> (Vec<usize>, Vec<String>) {
    let mut f = Frame::of(m);
    let grid: Vec<(f64, f64)> = m
        .grid_intersections()
        .unwrap_or_default()
        .into_iter()
        .map(|g| g.0)
        .collect();
    let (mut keep, mut notes) = (vec![], vec![]);
    for (i, e) in items.iter_mut().enumerate() {
        let item = i + 1;
        match e {
            NewElem::Beam { level, a, b, .. } => {
                let Some(&z) = f.z.get(&*level) else {
                    keep.push(i);
                    continue;
                };
                let (na, nb, moved) = f.fit(*level, *a, *b, Hold::Beam);
                let (pa, pb) = ((na.0, na.1, na.2 + z), (nb.0, nb.1, nb.2 + z));
                if f.doubles("beam", pa, pb) {
                    notes.push(format!(
                        "item {item}: the same beam is there already, left out"
                    ));
                    continue;
                }
                notes.extend(moved.into_iter().map(|n| format!("item {item}: {n}")));
                (*a, *b) = (na, nb);
                f.segs.push(Seg {
                    kind: "beam",
                    id: 0,
                    a: pa,
                    b: pb,
                });
                keep.push(i);
            }
            NewElem::Column {
                level,
                top_level,
                at,
                base_offset,
                top_offset,
                top_at,
                ..
            } => {
                let Some(&z0) = f.z.get(&*level) else {
                    keep.push(i);
                    continue;
                };
                let z1 = top_level.and_then(|t| f.z.get(&t).copied()).unwrap_or(z0);
                if top_at.is_none() {
                    let node = grid
                        .iter()
                        .copied()
                        .map(|g| ((g.0 - at.0).hypot(g.1 - at.1), g))
                        .filter(|g| g.0 > 1e-6 && g.0 <= GRID_SNAP)
                        .min_by(|x, y| x.0.total_cmp(&y.0));
                    if let Some((d, g)) = node {
                        notes.push(format!(
                            "item {item}: moved {d:.2} m onto the grid node [{:.3}, {:.3}]",
                            g.0, g.1
                        ));
                        *at = g;
                    }
                }
                let t = top_at.unwrap_or(*at);
                let (pa, pb) = (
                    (at.0, at.1, z0 + *base_offset),
                    (t.0, t.1, z1 + *top_offset),
                );
                if f.doubles("column", pa, pb) {
                    notes.push(format!(
                        "item {item}: the same column is there already, left out"
                    ));
                    continue;
                }
                f.segs.push(Seg {
                    kind: "column",
                    id: 0,
                    a: pa,
                    b: pb,
                });
                keep.push(i);
            }
            _ => keep.push(i),
        }
    }
    (keep, notes)
}

/// Ends of new beams (`ref`, id) that meet no column, member or wall: one line each.
pub(super) fn loose_ends(m: &Model, made: &[(String, i64)]) -> Vec<String> {
    if made.is_empty() {
        return vec![];
    }
    let f = Frame::of(m);
    let mut out = vec![];
    for (r, id) in made {
        let Some(s) = f.segs.iter().find(|s| s.kind == "beam" && s.id == *id) else {
            continue;
        };
        for (name, p) in [("a", s.a), ("b", s.b)] {
            if !f.meets(p, Some(("beam", *id)), Hold::Beam) {
                out.push(format!(
                    "{r} end {name} at [{:.2}, {:.2}, {:.2}] meets no column, beam or wall: add a support under it, or say it is a cantilever",
                    p.0, p.1, p.2
                ));
            }
        }
    }
    out
}

/// What a member is made of, for the size of a section.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Stuff {
    Steel,
    Concrete,
    Timber,
}

pub(super) fn stuff(material: &str) -> Stuff {
    let m = material.to_lowercase();
    if ["concrete", "beton", "béton", "hormig"]
        .iter()
        .any(|w| m.contains(w))
    {
        Stuff::Concrete
    } else if ["timber", "wood", "glulam", "holz", "madera", "c24", "gl2"]
        .iter()
        .any(|w| m.contains(w))
    {
        Stuff::Timber
    } else {
        Stuff::Steel
    }
}

/// A section fit for a member of `length`: no solid steel bar, slenderness within reach.
fn sane(column: bool, length: f64, shape: &MemberShape, material: &str) -> bool {
    let solid = matches!(shape, MemberShape::Rect { .. } | MemberShape::Circle { .. });
    if solid && stuff(material) == Stuff::Steel && shape.area() > 0.01 {
        return false;
    }
    let (b, h) = shape.size();
    if column {
        return length / b.max(h).max(1e-3) <= 40.0;
    }
    let r = length / h.max(1e-3);
    (4.0..=40.0).contains(&r)
}

pub(super) fn up(v: f64, step: f64) -> f64 {
    (v / step - 1e-9).ceil() * step
}

/// The catalogue section of `prefix` with the least depth of `sizes` (mm) reaching `depth`.
fn rolled(prefix: &str, sizes: &[u32], depth: f64) -> String {
    let mm = sizes
        .iter()
        .copied()
        .find(|s| *s as f64 / 1000.0 >= depth - 1e-9)
        .unwrap_or(sizes[sizes.len() - 1]);
    format!("{prefix} {mm}")
}

pub(super) const IPE: [u32; 16] = [
    120, 140, 160, 180, 200, 220, 240, 270, 300, 330, 360, 400, 450, 500, 550, 600,
];
pub(super) const HEB: [u32; 16] = [
    160, 180, 200, 220, 240, 260, 280, 300, 320, 340, 360, 400, 450, 500, 550, 600,
];
pub(super) const HEA_DEEP: [u32; 5] = [650, 700, 800, 900, 1000];

/// Name, section and material of a member of `length` that names no type: steel beams about a
/// 25th of the span deep, columns a 25th of the height; concrete a 12th; timber a 17th.
fn pick(column: bool, length: f64, kind: Stuff) -> (String, MemberShape, String) {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let rect = |word: &str, b: f64, h: f64, mat: &str| {
        (
            format!("{word} {}x{}", mm(b), mm(h)),
            MemberShape::Rect { b, h },
            mat.to_string(),
        )
    };
    match (kind, column) {
        (Stuff::Concrete, true) => {
            let s = up((length / 12.0).max(0.3), 0.05);
            rect("Concrete", s, s, "Concrete")
        }
        (Stuff::Concrete, false) => {
            let h = up((length / 12.0).max(0.3), 0.05).min(1.5);
            rect("Concrete", up((h / 2.0).max(0.25), 0.05), h, "Concrete")
        }
        (Stuff::Timber, true) => {
            let s = up((length / 20.0).max(0.16), 0.04);
            rect("Glulam", s, s, "Timber")
        }
        (Stuff::Timber, false) => {
            let h = up((length / 17.0).max(0.16), 0.04).min(1.6);
            rect("Glulam", if h <= 0.48 { 0.14 } else { 0.2 }, h, "Timber")
        }
        (Stuff::Steel, true) => steel(rolled("HEB", &HEB, (length / 25.0).max(0.16))),
        (Stuff::Steel, false) => {
            // the deepest IPE serves up to a little past its depth before a deep HEA is taken
            let d = (length / 25.0).max(0.12);
            steel(if d > 0.65 {
                rolled("HEA", &HEA_DEEP, d)
            } else {
                rolled("IPE", &IPE, d.min(0.6))
            })
        }
    }
}

pub(super) fn steel(name: String) -> (String, MemberShape, String) {
    let shape = ddc_geom::member::catalog()
        .into_iter()
        .find(|c| c.0 == name)
        .map(|c| c.1)
        .or_else(|| ddc_geom::steel::sections::find(&name))
        .unwrap_or(MemberShape::Rect { b: 0.2, h: 0.4 });
    (name, shape, "Steel".to_string())
}

/// The group with a type on every column and beam that names none: the model's first type
/// when it is fit for the member, else a section sized for its span in the first type's
/// material (steel in a model without types), made once.
pub(super) fn typed(
    cx: &mut CompileCx<'_>,
    group: &[NewElem],
    out: &mut Vec<ModelStep>,
) -> Result<Vec<NewElem>, PlanError> {
    let mut v = group.to_vec();
    let untyped = |e: &NewElem| {
        matches!(
            e,
            NewElem::Column { mtype: None, .. } | NewElem::Beam { mtype: None, .. }
        )
    };
    if !v.iter().any(untyped) {
        return Ok(v);
    }
    let z: HashMap<i64, f64> = cx
        .ed
        .model
        .level_list()
        .map_err(|e| PlanError(e.to_string()))?
        .into_iter()
        .map(|l| (l.0, l.2))
        .collect();
    let lz = |id: &i64| z.get(id).copied().unwrap_or(0.0);
    for e in v.iter_mut() {
        let (column, length, mtype) = match e {
            NewElem::Column {
                level,
                top_level,
                mtype,
                at,
                base_offset,
                top_offset,
                top_at,
                ..
            } if mtype.is_none() => {
                let (z0, z1) = (
                    lz(&*level) + *base_offset,
                    lz(&top_level.unwrap_or(*level)) + *top_offset,
                );
                let t = top_at.unwrap_or(*at);
                (true, dist((at.0, at.1, z0), (t.0, t.1, z1)), mtype)
            }
            NewElem::Beam { mtype, a, b, .. } if mtype.is_none() => (false, dist(*a, *b), mtype),
            _ => continue,
        };
        let id = sized_type(cx, out, column, length)?;
        *mtype = Some(ElRef {
            cat: "member_type".into(),
            id: IdOrNew::Id(id),
        });
    }
    Ok(v)
}

fn sized_type(
    cx: &mut CompileCx<'_>,
    out: &mut Vec<ModelStep>,
    column: bool,
    length: f64,
) -> Result<i64, PlanError> {
    let types = cx.ed.model.member_types()?;
    let table = if column { "col" } else { "beam" };
    let sql = format!("SELECT mtype FROM {table} ORDER BY id DESC LIMIT 1");
    let last: Option<i64> = cx.ed.model.sql().query_row(&sql, [], |r| r.get(0)).ok();
    let last = last.and_then(|id| types.iter().find(|t| t.0 == id));
    // like the last member of its kind, else (none yet) the model's first type, when it fits
    let like = if last.is_some() { last } else { types.first() };
    if let Some(t) = like.filter(|t| fits(column, length, &t.2, &t.3)) {
        return Ok(t.0);
    }
    let kind = like.map_or(Stuff::Steel, |t| stuff(&t.3));
    let (name, shape, material) = pick(column, length, kind);
    if let Some(t) = types.iter().find(|t| t.1 == name) {
        return Ok(t.0);
    }
    super::gen_map::new_type(
        cx,
        out,
        "member_type",
        NewResolved::MemberType {
            name,
            shape,
            material,
        },
    )
}

/// Depth that matters for the size: the larger side of a column, the height of a beam.
fn depth(column: bool, s: &MemberShape) -> f64 {
    let (b, h) = s.size();
    if column {
        b.max(h)
    } else {
        h
    }
}

/// An existing section serves a member that names no type: sane, and near the sized depth.
fn fits(column: bool, length: f64, shape: &MemberShape, material: &str) -> bool {
    let want = depth(column, &pick(column, length, stuff(material)).1);
    sane(column, length, shape, material)
        && (0.75..=1.75).contains(&(depth(column, shape) / want.max(1e-3)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sized_sections_follow_the_span_and_the_material() {
        assert_eq!(pick(false, 6.0, Stuff::Steel).0, "IPE 240");
        assert_eq!(pick(false, 15.0, Stuff::Steel).0, "IPE 600");
        assert_eq!(pick(false, 20.0, Stuff::Steel).0, "HEA 800");
        assert_eq!(pick(true, 8.0, Stuff::Steel).0, "HEB 320");
        assert_eq!(pick(true, 3.6, Stuff::Concrete).0, "Concrete 300x300");
        assert_eq!(pick(false, 7.2, Stuff::Concrete).0, "Concrete 300x600");
        assert_eq!(pick(false, 8.0, Stuff::Timber).0, "Glulam 140x480");
        for (column, l, k) in [
            (false, 6.0, Stuff::Steel),
            (true, 8.0, Stuff::Steel),
            (false, 7.2, Stuff::Concrete),
        ] {
            let (_, s, m) = pick(column, l, k);
            assert!(sane(column, l, &s, &m), "{column} {l} {k:?}");
        }
        assert!(
            !sane(false, 6.0, &MemberShape::Rect { b: 0.4, h: 0.4 }, "Steel"),
            "a solid steel bar"
        );
        assert!(
            !sane(
                false,
                30.0,
                &MemberShape::Rect { b: 0.3, h: 0.5 },
                "Concrete"
            ),
            "too slender"
        );
        assert_eq!(
            pick(false, 15.07, Stuff::Steel).0,
            "IPE 600",
            "a portal rafter"
        );
        let (_, heb, m) = pick(true, 8.0, Stuff::Steel);
        assert!(
            !fits(false, 6.0, &steel("IPE 600".into()).1, &m),
            "a purlin is no rafter"
        );
        assert!(fits(false, 6.0, &steel("IPE 270".into()).1, &m));
        assert!(fits(true, 8.0, &heb, &m));
    }

    #[test]
    fn an_end_lands_on_the_column_top_and_on_the_beam_it_frames_into() {
        let mut f = Frame {
            segs: vec![],
            walls: vec![],
            z: HashMap::from([(1, 0.0)]),
        };
        f.segs.push(Seg {
            kind: "column",
            id: 1,
            a: (0.0, 0.0, 0.0),
            b: (0.0, 0.0, 4.0),
        });
        f.segs.push(Seg {
            kind: "beam",
            id: 2,
            a: (6.0, -3.0, 4.0),
            b: (6.0, 3.0, 4.0),
        });
        let (a, b, notes) = f.fit(1, (0.1, 0.05, 4.2), (5.9, 0.0, 4.15), Hold::Beam);
        assert!(dist(a, (0.0, 0.0, 4.0)) < 1e-9, "{a:?}");
        assert!(dist(b, (6.0, 0.0, 4.0)) < 1e-9, "{b:?}");
        assert_eq!(notes.len(), 2, "{notes:?}");
        // a parallel neighbour is no node: the end stays
        let (_, b, _) = f.fit(1, (6.2, -6.0, 4.0), (6.2, -3.2, 4.0), Hold::Beam);
        assert!(
            dist(b, (6.0, -3.0, 4.0)) < 1e-9,
            "the near end of the collinear beam: {b:?}"
        );
        assert!(
            f.meets((0.0, 0.0, 2.0), None, Hold::Beam),
            "mid-height on the column axis"
        );
        assert!(!f.meets((3.0, 3.0, 4.0), None, Hold::Beam));
        f.walls.push(Bearing {
            a: (10.0, 0.0),
            b: (10.0, 8.0),
            half: 0.15,
            z0: 0.0,
            z1: 2.7,
        });
        assert!(
            f.meets((10.1, 4.0, 2.5), None, Hold::Beam),
            "a beam pocket in the wall"
        );
        assert!(
            !f.meets((10.1, 4.0, 2.5), None, Hold::Truss),
            "a truss bears on the top"
        );
        let (a, _, _) = f.fit(1, (10.0, 4.0, 2.75), (18.0, 4.0, 2.75), Hold::Truss);
        assert!(dist(a, (10.0, 4.0, 2.7)) < 1e-9, "{a:?}");
        assert!(f.doubles("beam", (6.0, 3.0, 4.0), (6.0, -3.0, 4.0)));
    }

    #[test]
    fn a_panel_gives_its_braces_by_pattern() {
        let m = Model::open(":memory:").unwrap();
        let x = panel(&m, 0, (0.0, 0.0, 0.0), (6.0, 0.0, 4.0), "x").unwrap();
        assert_eq!(
            x,
            vec![
                ((0.0, 0.0, 0.0), (6.0, 0.0, 4.0)),
                ((0.0, 0.0, 4.0), (6.0, 0.0, 0.0))
            ]
        );
        let ch = panel(&m, 0, (0.0, 0.0, 0.0), (6.0, 0.0, 4.0), "chevron").unwrap();
        assert_eq!(
            ch,
            vec![
                ((0.0, 0.0, 0.0), (3.0, 0.0, 4.0)),
                ((6.0, 0.0, 0.0), (3.0, 0.0, 4.0))
            ]
        );
        let flat = panel(&m, 0, (0.0, 0.0, 4.0), (6.0, 5.0, 4.0), "x").unwrap();
        assert_eq!(flat[1], ((0.0, 5.0, 4.0), (6.0, 0.0, 4.0)));
        assert!(panel(&m, 0, (0.0, 0.0, 4.0), (6.0, 5.0, 4.0), "v").is_err());
        assert!(panel(&m, 0, (0.0, 0.0, 0.0), (0.0, 0.0, 4.0), "x").is_err());
    }
}
