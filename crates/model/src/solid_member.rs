// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Straight extrusions as structural members: the axis a solid carries (its profile centroid
//! along the extrusion), its conversion into a typed beam, brace or column of a matched or new
//! member type (one undo), and moving the ends of any member to given points, such as the work
//! points of a truss. Points are world coordinates in metres (z includes the level elevation).

use ddc_geom::pm::Pm;
use std::f64::consts::FRAC_PI_2;

use ddc_geom::gsolid::{Form, Frame, Section};
use ddc_geom::member::{catalog, Shape};
use ddc_geom::{v2, v3, V2, V3};
use rusqlite::{params, types::Value, OptionalExtension};

use crate::mesh_edit::{keep_props, repoint};
use crate::ops::Inv;
use crate::{BeamJoin, BeamSpec, BraceSpec, ColumnSpec, Error, Just, Model, SolidSpec};

/// Distance of two section points still taken as the same, m (0.1 mm).
const MATCH: f64 = 1e-4;
/// Chord sagitta of curved profile edges faceted into a polygon section, m.
const SAG: f64 = 1e-4;
/// Sagitta used for the centroid of curved profiles, m.
const FINE: f64 = 1e-7;
/// Shortest member an end move leaves, m.
const MIN_LEN: f64 = 0.005;

/// Straight line of a member, world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemberAxis {
    pub start: V3,
    pub end: V3,
}

impl MemberAxis {
    pub fn length(&self) -> f64 {
        (self.end - self.start).len()
    }
}

/// The typed row a solid becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Beam,
    Brace,
    Column,
}

impl MemberKind {
    pub fn table(self) -> &'static str {
        match self {
            MemberKind::Beam => "beam",
            MemberKind::Brace => "brace",
            MemberKind::Column => "col",
        }
    }
}

/// Receipt of a solid turned into a typed member.
#[derive(Clone, Debug, PartialEq)]
pub struct SolidMember {
    pub table: &'static str,
    pub id: i64,
    pub member_type: i64,
    pub type_name: String,
    /// The type was made for this member: no type of the model had this section and material.
    pub type_new: bool,
    /// `what: measure` lines of what differs from the solid; empty: the same body.
    pub notes: Vec<String>,
}

fn area_centroid(p: &[V2]) -> (f64, V2) {
    let n = p.len();
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (p0, p1) = (p[i], p[(i + 1) % n]);
        let c = p0.x * p1.y - p1.x * p0.y;
        a += c;
        cx += (p0.x + p1.x) * c;
        cy += (p0.y + p1.y) * c;
    }
    a /= 2.0;
    if a.abs() < 1e-18 {
        return (0.0, p.first().copied().unwrap_or(v2(0.0, 0.0)));
    }
    (a, v2(cx / (6.0 * a), cy / (6.0 * a)))
}

/// Net area and centroid of a profile (holes subtracted); None for one without area.
fn section_centroid(s: &Section) -> Option<(f64, V2)> {
    let (ao, co) = area_centroid(&s.outer.tessellate(FINE));
    let (mut a, mut mx, mut my) = (ao.abs(), co.x * ao.abs(), co.y * ao.abs());
    for h in &s.holes {
        let (ah, ch) = area_centroid(&h.tessellate(FINE));
        a -= ah.abs();
        mx -= ch.x * ah.abs();
        my -= ch.y * ah.abs();
    }
    (a > 1e-12).then(|| (a, v2(mx / a, my / a)))
}

/// Profile and extent of a straight right prism, or why the solid is none.
fn prism(s: &SolidSpec) -> Result<(&Section, f64, f64), String> {
    if s.void {
        return Err("it is a void: it cuts its hosts and is no member".into());
    }
    let Form::Extrusion {
        profile,
        start,
        end,
    } = &s.form
    else {
        return Err(format!(
            "a {} is not prismatic; only a straight extrusion has a member axis",
            s.form.kind()
        ));
    };
    // a stored work plane is square (`Frame::is_valid`): the extrusion is a right prism
    Ok((profile, *start, *end))
}

/// Point of the profile plane (`p`) at `t` along the extrusion; `elev` lifts it to world z.
fn at(f: &Frame, elev: f64, p: V2, t: f64) -> V3 {
    f.o + f.x * p.x + f.y * p.y + f.z * t + v3(0.0, 0.0, elev)
}

/// Axis of a straight extrusion: its profile centroid from the start to the end of the
/// extrusion. `elev` is the elevation of the solid's level. `Err` says why there is none.
pub fn extrusion_axis(s: &SolidSpec, elev: f64) -> Result<MemberAxis, String> {
    let (profile, t0, t1) = prism(s)?;
    let (_, c) = section_centroid(profile).ok_or("its profile has no area")?;
    Ok(MemberAxis {
        start: at(&s.frame, elev, c, t0),
        end: at(&s.frame, elev, c, t1),
    })
}

/// Section axes on a straight member axis `u` before rotation (as `ddc_geom::member` places a
/// section): y horizontal to the left of the run (plan x on a vertical axis), z = u x y.
fn basis(u: V3) -> (V3, V3) {
    let h = v3(0.0, 0.0, 1.0).cross(u);
    let ey = if h.len() < 1e-9 {
        v3(1.0, 0.0, 0.0)
    } else {
        h.normalized()
    };
    (ey, u.cross(ey))
}

/// `v` turned by the shortest rotation that takes unit `u0` onto unit `u1`; a half turn goes
/// about `n` (a unit vector square to `u0`).
fn turn(u0: V3, u1: V3, n: V3, v: V3) -> V3 {
    let c = u0.dot(u1);
    if c < -1.0 + 1e-12 {
        return n * (2.0 * n.dot(v)) - v;
    }
    let k = u0.cross(u1);
    v * c + k.cross(v) + k * (k.dot(v) / (1.0 + c))
}

fn uniq(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = vec![];
    for x in v {
        if out.last().is_none_or(|l| x - l > MATCH) {
            out.push(x);
        }
    }
    out
}

fn bbox_centre(p: &[V2]) -> V2 {
    let (mut lo, mut hi) = (v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN));
    for q in p {
        lo = v2(lo.x.min(q.x), lo.y.min(q.y));
        hi = v2(hi.x.max(q.x), hi.y.max(q.y));
    }
    v2((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0)
}

/// Every point of `a` has one of `b` within [`MATCH`] and both have as many points.
fn same_points(a: &[V2], b: &[V2]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| (*p - *q).len() <= MATCH))
}

/// The section rings of `s` are `outer` and `hole` (section coordinates).
fn same_rings(s: &Shape, outer: &[V2], hole: Option<&[V2]>) -> bool {
    let (o, h) = s.rings();
    same_points(&o, outer)
        && match (h.as_deref(), hole) {
            (None, None) => true,
            (Some(a), Some(b)) => same_points(a, b),
            _ => false,
        }
}

/// Section parameters as numbers, for comparing two shapes of one kind.
fn same_shape(a: &Shape, b: &Shape) -> bool {
    let nums = |s: &Shape| -> (String, Vec<f64>) {
        let t = s.text();
        let (k, rest) = t.split_once(' ').unwrap_or((t.as_str(), ""));
        let v = rest
            .split([' ', ';'])
            .filter_map(|x| x.parse().ok())
            .collect();
        (k.to_string(), v)
    };
    let ((ka, va), (kb, vb)) = (nums(a), nums(b));
    ka == kb && va.len() == vb.len() && va.iter().zip(&vb).all(|(x, y)| (x - y).abs() <= MATCH)
}

/// Centre and diameter of a ring that is one full circle.
fn circle_of(r: &ddc_geom::arc::BulgeRing) -> Option<(V2, f64)> {
    if r.bulges.is_empty() || r.bulges.iter().any(|b| *b == 0.0) {
        return None;
    }
    let pts = r.tessellate(SAG);
    let (_, c) = area_centroid(&pts);
    let d: Vec<f64> = pts.iter().map(|p| (*p - c).len()).collect();
    let mean = d.iter().sum::<f64>() / d.len() as f64;
    d.iter()
        .all(|x| (x - mean).abs() <= MATCH)
        .then_some((c, 2.0 * mean))
}

/// A standard section whose rings are `outer` and `hole` (box-centred section coordinates).
fn recognize(outer: &[V2], hole: Option<&[V2]>) -> Option<Shape> {
    let ys = uniq(outer.iter().map(|p| p.x).collect());
    let zs = uniq(outer.iter().map(|p| p.y).collect());
    let (y0, z0) = (*ys.first()?, *zs.first()?);
    let (b, h) = (ys.last()? - y0, zs.last()? - z0);
    let guesses = match hole {
        Some(hp) => {
            let t = uniq(hp.iter().map(|p| p.x).collect()).first()? - y0;
            vec![Shape::Tube { h, b, t }]
        }
        None => match (ys.len(), zs.len()) {
            (2, 2) => vec![Shape::Rect { b, h }],
            (4, 4) => vec![Shape::I {
                h,
                b,
                tw: ys[2] - ys[1],
                tf: zs[1] - zs[0],
            }],
            (3, 4) => vec![Shape::Channel {
                h,
                b,
                tw: ys[1] - ys[0],
                tf: zs[1] - zs[0],
            }],
            (4, 3) => vec![Shape::Tee {
                h,
                b,
                tw: ys[2] - ys[1],
                tf: zs[2] - zs[1],
            }],
            (3, 3) => vec![Shape::Angle {
                h,
                b,
                t: ys[1] - ys[0],
            }],
            _ => vec![],
        },
    };
    guesses
        .into_iter()
        .find(|g| g.check().is_ok() && same_rings(g, outer, hole))
}

fn mm(v: f64) -> String {
    let x = (v * 10_000.0).round() / 10.0;
    if x.fract() == 0.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Catalogue designation of `s`, else a name from its kind and sizes in mm.
fn type_name(s: &Shape, area: f64) -> String {
    let known = catalog()
        .into_iter()
        .map(|(n, sh)| (n.to_string(), sh))
        .chain(
            ddc_geom::steel::sections::table()
                .iter()
                .map(|r| (r.name.clone(), r.shape.clone())),
        )
        .find(|(_, sh)| same_shape(sh, s));
    if let Some((n, _)) = known {
        return n;
    }
    match *s {
        Shape::Rect { b, h } => format!("R {}x{}", mm(b), mm(h)),
        Shape::Circle { d } => format!("RD {}", mm(d)),
        Shape::Pipe { d, t } => format!("CHS {}x{}", mm(d), mm(t)),
        Shape::Tube { h, b, t } => format!("RHS {}x{}x{}", mm(h), mm(b), mm(t)),
        Shape::I { h, b, tw, tf } => format!("I {}x{}x{}x{}", mm(h), mm(b), mm(tw), mm(tf)),
        Shape::Channel { h, b, tw, tf } => format!("C {}x{}x{}x{}", mm(h), mm(b), mm(tw), mm(tf)),
        Shape::Tee { h, b, tw, tf } => format!("T {}x{}x{}x{}", mm(h), mm(b), mm(tw), mm(tf)),
        Shape::Angle { h, b, t } => format!("L {}x{}x{}", mm(h), mm(b), mm(t)),
        Shape::Poly(_) => format!("Section {} mm2", (area * 1e6).round() as i64),
    }
}

/// The member section of a profile seen along `u` with section y along the profile x: the
/// shape, the extra turn about the axis, the profile point the member line runs through, and
/// notes; or why there is none.
struct Fit {
    shape: Shape,
    /// Existing member type of the same section and material.
    found: Option<(i64, String)>,
    turn: f64,
    centre: V2,
    notes: Vec<String>,
}

fn fit(
    profile: &Section,
    mirror: f64,
    types: &[(i64, String, Shape, String)],
    material: &str,
) -> Result<Fit, String> {
    if profile.holes.len() > 1 {
        return Err(format!(
            "its profile has {} holes; a member section holds at most one (a tube or pipe)",
            profile.holes.len()
        ));
    }
    let same_mat = |m: &str| m.trim().eq_ignore_ascii_case(material.trim());
    let pick = |sh: &Shape| {
        types
            .iter()
            .find(|t| same_mat(&t.3) && same_shape(&t.2, sh))
            .map(|t| (t.0, t.1.clone()))
    };
    // round sections: no turn, centred on the circle
    if let Some((c, d)) = circle_of(&profile.outer) {
        let shape = match profile.holes.first() {
            None => Some(Shape::Circle { d }),
            Some(h) => circle_of(h)
                .filter(|(ch, _)| (*ch - c).len() <= MATCH)
                .map(|(_, di)| Shape::Pipe {
                    d,
                    t: (d - di) / 2.0,
                }),
        };
        if let Some(shape) = shape.filter(|s| s.check().is_ok()) {
            return Ok(Fit {
                found: pick(&shape),
                shape,
                turn: 0.0,
                centre: c,
                notes: vec![],
            });
        }
    }
    let mut notes = vec![];
    let curved = |r: &ddc_geom::arc::BulgeRing| r.bulges.iter().any(|b| *b != 0.0);
    if curved(&profile.outer) || profile.holes.iter().any(curved) {
        notes.push(format!("curved edges: faceted to within {} mm", mm(SAG)));
    }
    let outer_p = profile.outer.tessellate(SAG);
    let hole_p = profile.holes.first().map(|h| h.tessellate(SAG));
    let centre = bbox_centre(&outer_p);
    let local = |pts: &[V2], k: usize| -> Vec<V2> {
        let (c, s) = ((k as f64 * FRAC_PI_2).cos_p(), (k as f64 * FRAC_PI_2).sin_p());
        pts.iter()
            .map(|p| {
                let (y, z) = (p.x - centre.x, mirror * (p.y - centre.y));
                v2(y * c + z * s, z * c - y * s)
            })
            .collect()
    };
    let views: Vec<(Vec<V2>, Option<Vec<V2>>)> = (0..4)
        .map(|k| (local(&outer_p, k), hole_p.as_ref().map(|h| local(h, k))))
        .collect();
    for (k, (o, h)) in views.iter().enumerate() {
        for t in types.iter().filter(|t| same_mat(&t.3)) {
            if same_rings(&t.2, o, h.as_deref()) {
                let found = Some((t.0, t.1.clone()));
                return Ok(Fit {
                    shape: t.2.clone(),
                    found,
                    turn: k as f64 * FRAC_PI_2,
                    centre,
                    notes,
                });
            }
        }
    }
    for (k, (o, h)) in views.iter().enumerate() {
        if let Some(shape) = recognize(o, h.as_deref()) {
            return Ok(Fit {
                found: pick(&shape),
                shape,
                turn: k as f64 * FRAC_PI_2,
                centre,
                notes,
            });
        }
    }
    if hole_p.is_some() {
        return Err(
            "its profile has a hole and is no tube or pipe; a polygon section holds no hole".into(),
        );
    }
    let poly = Shape::Poly(views[0].0.iter().map(|p| (p.x, p.y)).collect());
    poly.check()
        .map_err(|_| "its profile is no simple polygon".to_string())?;
    Ok(Fit {
        found: pick(&poly),
        shape: poly,
        turn: 0.0,
        centre,
        notes,
    })
}

fn elevation(m: &Model, level: i64) -> Result<f64, Error> {
    m.db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| {
        r.get(0)
    })
    .optional()?
    .ok_or_else(|| Error::Invalid(format!("no level {level}")))
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

/// A free name for a new type: `name`, else with the material, else numbered.
fn free_name(m: &Model, name: &str, material: &str) -> Result<String, Error> {
    let taken = |n: &str| -> Result<bool, Error> {
        Ok(m.db
            .query_row("SELECT count(*) FROM member_type WHERE name=?1", [n], |r| {
                r.get::<_, i64>(0)
            })?
            > 0)
    };
    if !taken(name)? {
        return Ok(name.to_string());
    }
    let base = if material.trim().is_empty() {
        name.to_string()
    } else {
        format!("{name} {}", material.trim())
    };
    if !taken(&base)? {
        return Ok(base);
    }
    for k in 2.. {
        let n = format!("{base} ({k})");
        if !taken(&n)? {
            return Ok(n);
        }
    }
    unreachable!()
}

impl Model {
    /// Straight axis of a member: a straight extrusion solid (its profile centroid line), a
    /// beam, brace or column (its line). An `Invalid` error says why there is none.
    pub fn member_axis(&self, table: &str, id: i64) -> Result<MemberAxis, Error> {
        let p = |e: f64, q: (f64, f64, f64)| v3(q.0, q.1, q.2 + e);
        match table {
            "solid" => {
                let s = self.solid(id)?;
                let e = elevation(self, s.level)?;
                extrusion_axis(&s, e).map_err(|w| Error::Invalid(format!("solid {id}: {w}")))
            }
            "beam" => {
                let b = self.beam(id)?;
                if b.bulge != 0.0 {
                    return invalid(format!(
                        "beam {id} is an arc: it has ends but no straight axis"
                    ));
                }
                let e = elevation(self, b.level)?;
                Ok(MemberAxis {
                    start: p(e, b.a),
                    end: p(e, b.b),
                })
            }
            "brace" => {
                let b = self.brace(id)?;
                let e = elevation(self, b.level)?;
                Ok(MemberAxis {
                    start: p(e, b.a),
                    end: p(e, b.b),
                })
            }
            "col" => {
                let c = self.column(id)?;
                let e0 = elevation(self, c.level)?;
                let e1 = elevation(self, c.top_level.unwrap_or(c.level))?;
                let top = c.top_at.unwrap_or(c.at);
                Ok(MemberAxis {
                    start: v3(c.at.0, c.at.1, e0 + c.base_offset),
                    end: v3(top.0, top.1, e1 + c.top_offset),
                })
            }
            _ => invalid(format!(
                "{table}: only solids, beams, braces and columns have a member axis"
            )),
        }
    }

    /// Turns a straight extrusion solid into a typed beam, brace or column: the member type
    /// of the model with the same section and material, else a new one (named after the
    /// catalogue section when one matches), the section turned as the solid's. Properties and
    /// external ids move over; one undo restores the solid. A void, a non-prismatic or cut solid
    /// and a profile no member section holds are refused with the reason; nothing is written.
    pub fn solid_to_member(&mut self, id: i64, kind: MemberKind) -> Result<SolidMember, Error> {
        let s = self.solid(id)?;
        let bad = |w: String| Error::Invalid(format!("solid {id}: {w}"));
        let (profile, t0, t1) = prism(&s).map_err(bad)?;
        let cuts: i64 = self.db.query_row(
            "SELECT count(*) FROM solid_cut WHERE kind='solid' AND ref=?1",
            [id],
            |r| r.get(0),
        )?;
        if cuts > 0 {
            return Err(bad(format!(
                "{cuts} void cut(s) shape it; a typed member holds no cuts"
            )));
        }
        let (area, centroid) =
            section_centroid(profile).ok_or_else(|| bad("its profile has no area".into()))?;
        let f = &s.frame;
        // the member runs along the extrusion; a column from its lower end up
        let down = kind == MemberKind::Column && f.z.z < 0.0;
        let u = if down { f.z * -1.0 } else { f.z };
        if kind == MemberKind::Column && u.z < v3(u.x, u.y, 0.0).len() {
            return Err(bad(
                "its axis is nearer horizontal than vertical: make it a beam or brace".into(),
            ));
        }
        let mirror = if u.cross(f.x).dot(f.y) < 0.0 {
            -1.0
        } else {
            1.0
        };
        // a solid without material gets the member default, as a new member would
        let material = crate::material_look::assign("member", &s.material, "");
        let types = self.member_types()?;
        let fit = fit(profile, mirror, &types, &material).map_err(bad)?;
        let (ey0, ez0) = basis(u);
        let rotation = f.x.dot(ez0).atan2_p(f.x.dot(ey0)) + fit.turn;
        let (mut a, mut b) = (at(f, 0.0, fit.centre, t0), at(f, 0.0, fit.centre, t1));
        if down {
            std::mem::swap(&mut a, &mut b);
        }
        let mut notes = fit.notes;
        let off = (fit.centre - centroid).len();
        if off > MATCH {
            notes.push(format!(
                "axis: the member line runs through the section's box centre, {} mm from its centroid",
                mm(off)
            ));
        }
        if kind == MemberKind::Column && v3(u.x, u.y, 0.0).len() > 1e-9 {
            notes.push(
                "ends: an inclined column is cut level at both ends, not square to its axis".into(),
            );
        }
        let (type_name, type_new, member_type, new) = self
            .step(|m| {
                let (ty, name, made) = match fit.found {
                    Some((ty, name)) => (ty, name, false),
                    None => {
                        let name = free_name(m, &type_name(&fit.shape, area), &material)?;
                        (m.add_member_type(&name, &fit.shape, &material)?, name, true)
                    }
                };
                let p = |v: V3| (v.x, v.y, v.z);
                let new = match kind {
                    MemberKind::Beam => m.add_beam(&BeamSpec {
                        level: s.level,
                        member_type: ty,
                        a: p(a),
                        b: p(b),
                        bulge: 0.0,
                        yjust: Just::Center,
                        zjust: Just::Center,
                        rotation,
                        start_ext: 0.0,
                        end_ext: 0.0,
                        // the body as drawn: no trimming at other members
                        join_start: BeamJoin::None,
                        join_end: BeamJoin::None,
                        top_level: None,
                    })?,
                    MemberKind::Brace => m.add_brace(&BraceSpec {
                        level: s.level,
                        member_type: ty,
                        a: p(a),
                        b: p(b),
                        start: None,
                        end: None,
                        rotation,
                    })?,
                    MemberKind::Column => m.add_column(&ColumnSpec {
                        level: s.level,
                        top_level: None,
                        member_type: ty,
                        structural: true,
                        at: (a.x, a.y),
                        base_offset: a.z,
                        top_offset: b.z,
                        rotation,
                        top_at: ((b.x - a.x).hypot_p(b.y - a.y) > 1e-9).then_some((b.x, b.y)),
                    })?,
                };
                let t = kind.table();
                m.op("solid_member", |db| {
                    db.execute(
                        "INSERT OR IGNORE INTO prop(kind,ref,key,value,unit) \
                         SELECT ?1, ?2, key, value, unit FROM prop WHERE kind='solid' AND ref=?3",
                        params![t, new, id],
                    )?;
                    let inv = Inv::default().sql(
                        "DELETE FROM prop WHERE kind=?1 AND ref=?2",
                        vec![Value::Text(t.to_string()), Value::Integer(new)],
                    );
                    let back = keep_props(db, "solid", id, Inv::default())?
                        .restore(db, "solid", "id", id)?
                        .restore(db, "solid_host", "solid", id)?;
                    let back = crate::recipe::unlink(db, "solid", id, back)?;
                    let back = crate::recipe::drop_role_comp(db, id, back)?;
                    let back = repoint(db, ("solid", id), (t, new), back)?;
                    db.execute("DELETE FROM prop WHERE kind='solid' AND ref=?1", [id])?;
                    db.execute("DELETE FROM solid_host WHERE solid=?1", [id])?;
                    db.execute("DELETE FROM solid WHERE id=?1", [id])?;
                    Ok(((), new, inv.then(back)))
                })?;
                Ok((name, made, ty, new))
            })?
            .0;
        Ok(SolidMember {
            table: kind.table(),
            id: new,
            member_type,
            type_name,
            type_new,
            notes,
        })
    }

    /// Moves the ends of a member to world points (`None` keeps that end); returns how far
    /// each end moved, m. A straight solid turns by the shortest rotation so its centroid line
    /// runs from `start` to `end` (profile and roll kept, length follows); a beam, brace or
    /// column takes the points as its line (a moved brace end leaves its host). One undo.
    pub fn move_member_ends(
        &mut self,
        table: &str,
        id: i64,
        start: Option<V3>,
        end: Option<V3>,
    ) -> Result<[f64; 2], Error> {
        let old = self.member_axis(table, id)?;
        let (a, b) = (start.unwrap_or(old.start), end.unwrap_or(old.end));
        if ![a.x, a.y, a.z, b.x, b.y, b.z].iter().all(|v| v.is_finite()) {
            return invalid("member ends must be finite");
        }
        let len = (b - a).len();
        if len < MIN_LEN {
            return invalid(format!(
                "{table} {id} would be {} mm long; 5 mm at least",
                mm(len)
            ));
        }
        let moved = [(a - old.start).len(), (b - old.end).len()];
        let lift = |e: f64, p: V3| (p.x, p.y, p.z - e);
        match table {
            "solid" => {
                let mut s = self.solid(id)?;
                let e = elevation(self, s.level)?;
                let (profile, t0) = match &s.form {
                    Form::Extrusion { profile, start, .. } => (profile.clone(), *start),
                    _ => return invalid(format!("solid {id} is no extrusion")),
                };
                let (_, c) = section_centroid(&profile)
                    .ok_or_else(|| Error::Invalid(format!("solid {id}: no area")))?;
                let f = s.frame;
                let u1 = (b - a) * (1.0 / len);
                let r = |v: V3| turn(f.z, u1, f.x, v);
                let (x, y) = (r(f.x), r(f.y));
                let o = a - x * c.x - y * c.y - u1 * t0 - v3(0.0, 0.0, e);
                s.frame = Frame { o, x, y, z: u1 };
                s.form = Form::Extrusion {
                    profile,
                    start: t0,
                    end: t0 + len,
                };
                self.update_solid(id, &s)?;
            }
            "beam" => {
                let mut s = self.beam(id)?;
                let e = elevation(self, s.level)?;
                (s.a, s.b) = (lift(e, a), lift(e, b));
                self.update_beam(id, &s)?;
            }
            "brace" => {
                let mut s = self.brace(id)?;
                let e = elevation(self, s.level)?;
                (s.a, s.b) = (lift(e, a), lift(e, b));
                if start.is_some() {
                    s.start = None;
                }
                if end.is_some() {
                    s.end = None;
                }
                self.update_brace(id, &s)?;
            }
            "col" => {
                let mut s = self.column(id)?;
                if b.z - a.z < 1e-6 {
                    return invalid(format!("column {id}: its end must stand above its start"));
                }
                let e0 = elevation(self, s.level)?;
                let e1 = elevation(self, s.top_level.unwrap_or(s.level))?;
                s.at = (a.x, a.y);
                s.base_offset = a.z - e0;
                s.top_offset = b.z - e1;
                s.top_at = ((b.x - a.x).hypot_p(b.y - a.y) > 1e-9).then_some((b.x, b.y));
                self.update_column(id, &s)?;
            }
            _ => unreachable!("member_axis refuses other tables"),
        }
        Ok(moved)
    }
}

#[cfg(test)]
#[path = "solid_member_tests.rs"]
mod tests;
