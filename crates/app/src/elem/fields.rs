// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stored properties that are not one number: shapes, levels, materials, names, choices.
//! One table line per property. The element API lists and sets them next to the panel rows, so
//! the panel and the AI tools write through one setter, and every write is the kind's own model
//! edit: one undo step, same id, everything not named stays.

use crate::edit3d::grips::{ceiling_spec, opening_row, wall_spec};
use crate::geom_props::{ceiling_edit, curtain_edit, room_spec, wall_edit};
use ddc_model::{
    AnnoShape, BeamJoin, BeamLayout, CompHost, Error, FootingStep, Just, MepShape, Model, RailingHost, RebarFaces,
    RebarHook, RebarLayout, RebarPath, RebarPos, RebarShape, RoofKind, SlabSlope, SolidIfc, StairShape, Swing,
    TrussChord, TrussWeb, WallSpec,
};
use serde_json::{json, Value as J};

type P2 = (f64, f64);
type P3 = (f64, f64, f64);
/// `Err`: this element has no such property (a spiral radius of a straight stair).
pub type Get = fn(&Model, i64) -> Result<String, Error>;
pub type Set = fn(&mut Model, i64, &str) -> Result<(), Error>;

#[derive(Clone, Copy)]
pub struct Field {
    pub table: &'static str,
    pub name: &'static str,
    pub kind: &'static str,
    pub unit: &'static str,
    /// Stored columns and spec fields this property stands for.
    pub cols: &'static [&'static str],
    pub get: Get,
    pub set: Set,
}

fn bad<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(msg.into()))
}

fn none<T>(what: &str) -> Result<T, Error> {
    bad(format!("not a property of this element: {what}"))
}

/// A value and its text form.
trait Val: Sized {
    const FORM: &'static str;
    fn put(&self) -> J;
    fn take(v: &J) -> Option<Self>;
    fn read(t: &str) -> Option<Self> {
        Self::take(&serde_json::from_str(t).ok()?)
    }
    fn text(&self) -> String {
        match self.put() {
            J::String(s) => s,
            v => v.to_string(),
        }
    }
}

impl Val for f64 {
    const FORM: &'static str = "a number";
    fn put(&self) -> J {
        if self.fract() == 0.0 && self.abs() < 1e15 {
            json!(*self as i64)
        } else {
            json!(*self)
        }
    }
    fn take(v: &J) -> Option<Self> {
        v.as_f64().filter(|x| x.is_finite())
    }
    fn read(t: &str) -> Option<Self> {
        ddc_model::num_text::parse_stored(t)
    }
}

macro_rules! whole {
    ($($t:ty),*) => {$(
        impl Val for $t {
            const FORM: &'static str = "a whole number";
            fn put(&self) -> J {
                json!(*self)
            }
            fn take(v: &J) -> Option<Self> {
                <$t>::try_from(v.as_i64()?).ok()
            }
        }
    )*};
}
whole!(i64, u32, usize);

impl Val for bool {
    const FORM: &'static str = "yes or no";
    fn put(&self) -> J {
        json!(if *self { "yes" } else { "no" })
    }
    fn take(v: &J) -> Option<Self> {
        match v {
            J::Bool(b) => Some(*b),
            J::String(s) => Self::read(s),
            _ => None,
        }
    }
    fn read(t: &str) -> Option<Self> {
        match t.to_lowercase().as_str() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        }
    }
}

impl Val for String {
    const FORM: &'static str = "text";
    fn put(&self) -> J {
        json!(self)
    }
    fn take(v: &J) -> Option<Self> {
        v.as_str().map(str::to_string)
    }
    fn read(t: &str) -> Option<Self> {
        Some(t.to_string())
    }
}

impl Val for P2 {
    const FORM: &'static str = "[x,y]";
    fn put(&self) -> J {
        J::Array(vec![self.0.put(), self.1.put()])
    }
    fn take(v: &J) -> Option<Self> {
        match v.as_array()?.as_slice() {
            [x, y] => Some((f64::take(x)?, f64::take(y)?)),
            _ => None,
        }
    }
}

impl Val for P3 {
    const FORM: &'static str = "[x,y,z]";
    fn put(&self) -> J {
        J::Array(vec![self.0.put(), self.1.put(), self.2.put()])
    }
    fn take(v: &J) -> Option<Self> {
        match v.as_array()?.as_slice() {
            [x, y, z] => Some((f64::take(x)?, f64::take(y)?, f64::take(z)?)),
            _ => None,
        }
    }
}

impl<T: Val> Val for Vec<T> {
    const FORM: &'static str = "a list such as [[x,y],...]";
    fn put(&self) -> J {
        J::Array(self.iter().map(Val::put).collect())
    }
    fn take(v: &J) -> Option<Self> {
        v.as_array()?.iter().map(T::take).collect()
    }
}

impl<T: Val> Val for Option<T> {
    const FORM: &'static str = T::FORM;
    fn put(&self) -> J {
        self.as_ref().map_or(json!("none"), Val::put)
    }
    fn take(v: &J) -> Option<Self> {
        match v {
            J::Null => Some(None),
            J::String(s) => Self::read(s),
            v => T::take(v).map(Some),
        }
    }
    fn read(t: &str) -> Option<Self> {
        match t {
            "" | "none" | "null" => Some(None),
            t => T::read(t).map(Some),
        }
    }
}

impl Val for FootingStep {
    const FORM: &'static str = "[width,length,height]";
    fn put(&self) -> J {
        (self.w, self.l, self.h).put()
    }
    fn take(v: &J) -> Option<Self> {
        P3::take(v).map(|(w, l, h)| FootingStep { w, l, h })
    }
}

fn read<T: Val>(t: &str) -> Result<T, Error> {
    let t = t.trim();
    T::read(t).ok_or_else(|| {
        let shown: String = t.chars().take(60).collect();
        Error::Invalid(format!("not a value: '{shown}'; give {}", T::FORM))
    })
}

/// A number with or without its unit: "35", "35 deg", "1 %".
pub(super) fn bare<'a>(t: &'a str, units: &[&str]) -> &'a str {
    let t = t.trim();
    units.iter().find_map(|u| t.strip_suffix(u)).unwrap_or(t).trim()
}

fn degrees(rad: f64) -> String {
    ((rad.to_degrees() * 1e9).round() / 1e9).text()
}

fn level_text(m: &Model, id: i64) -> Result<String, Error> {
    Ok(m.sql().query_row("SELECT name FROM level WHERE id=?1", [id], |r| r.get(0))?)
}

/// An exact name, `level:3` or the id.
fn level_of(m: &Model, t: &str) -> Result<i64, Error> {
    let t = t.trim();
    let mut st = m.sql().prepare("SELECT id, name FROM level ORDER BY elevation")?;
    let all: Vec<(i64, String)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let by_id = t.strip_prefix("level:").unwrap_or(t).trim().parse::<i64>().ok();
    all.iter()
        .find(|l| l.1 == t)
        .or_else(|| all.iter().find(|l| Some(l.0) == by_id))
        .map(|l| l.0)
        .ok_or_else(|| {
            let have: Vec<&str> = all.iter().map(|l| l.1.as_str()).collect();
            Error::Invalid(format!("no level '{t}'; the levels are: {}", have.join(", ")))
        })
}

fn opt_level_text(m: &Model, id: Option<i64>) -> Result<String, Error> {
    id.map_or(Ok("none".into()), |id| level_text(m, id))
}

fn opt_level_of(m: &Model, t: &str) -> Result<Option<i64>, Error> {
    match t.trim() {
        "" | "none" => Ok(None),
        t => level_of(m, t).map(Some),
    }
}

/// A name written in another case is the project's own name of that material.
fn material_of(m: &Model, t: &str) -> Result<String, Error> {
    if t.trim().is_empty() {
        return bad("a material needs a name");
    }
    Ok(crate::ai::materials::canon(&crate::ai::materials::names(m), t.trim()))
}

fn word<T: Copy>(t: &str, all: &[T], name: fn(T) -> &'static str) -> Result<T, Error> {
    let w = t.trim().to_lowercase();
    all.iter().copied().find(|x| name(*x) == w).ok_or_else(|| {
        let have: Vec<&str> = all.iter().map(|x| name(*x)).collect();
        Error::Invalid(format!("'{}' is not a choice: {}", t.trim(), have.join(", ")))
    })
}

const JOINS: &[BeamJoin] = &[BeamJoin::Auto, BeamJoin::Butt, BeamJoin::Miter, BeamJoin::Cope, BeamJoin::None];
const WEBS: &[TrussWeb] = &[TrussWeb::Pratt, TrussWeb::Howe, TrussWeb::Warren];
const CHORDS: &[TrussChord] = &[TrussChord::Flat, TrussChord::Pitched];
const JUSTS: &[Just] = &[Just::Neg, Just::Center, Just::Pos];

fn just_word(j: Just) -> &'static str {
    match j {
        Just::Neg => "bottom",
        Just::Center => "center",
        Just::Pos => "top",
    }
}

/// One table line: how the text is read from and written into the element.
macro_rules! field {
    ($t:expr, $n:expr, $k:expr, $u:expr, [$($c:expr),*], $get:expr, $set:expr) => {
        Field { table: $t, name: $n, kind: $k, unit: $u, cols: &[$($c),*], get: $get, set: $set }
    };
}

/// A value held as it is at `$($p)+` of the spec.
macro_rules! plain {
    ($t:expr, $n:expr, $k:expr, $u:expr, [$($c:expr),*], $r:path, $w:path, $($p:tt)+) => {
        field!($t, $n, $k, $u, [$($c),*],
            |m, id| Ok($r(m, id)?.$($p)+.text()),
            |m, id, t| { let mut s = $r(m, id)?; s.$($p)+ = read(t)?; $w(m, id, &s) })
    };
}
macro_rules! level {
    ($t:expr, $r:path, $w:path) => { level!($t, "level", level, $r, $w) };
    ($t:expr, $n:expr, $p:ident, $r:path, $w:path) => {
        field!($t, $n, "level", "", [$n],
            |m, id| level_text(m, $r(m, id)?.$p),
            |m, id, t| { let mut s = $r(m, id)?; s.$p = level_of(m, t)?; $w(m, id, &s) })
    };
}
macro_rules! opt_level {
    ($t:expr, $n:expr, $p:ident, $r:path, $w:path) => {
        field!($t, $n, "level", "or none", [$n],
            |m, id| opt_level_text(m, $r(m, id)?.$p),
            |m, id, t| { let mut s = $r(m, id)?; s.$p = opt_level_of(m, t)?; $w(m, id, &s) })
    };
}
macro_rules! material {
    ($t:expr, $r:path, $w:path) => {
        field!($t, "material", "material", "", ["material"],
            |m, id| Ok($r(m, id)?.material),
            |m, id, t| { let mut s = $r(m, id)?; s.material = material_of(m, t)?; $w(m, id, &s) })
    };
}
macro_rules! choice {
    ($t:expr, $n:expr, $all:expr, $r:path, $w:path, $p:ident) => {
        field!($t, $n, "choice", "", [$n],
            |m, id| Ok($r(m, id)?.$p.text().to_string()),
            |m, id, t| { let mut s = $r(m, id)?; s.$p = word(t, $all, |x| x.text())?; $w(m, id, &s) })
    };
}
/// A value of one variant: `$v` is matched on part `$p` of the spec, `$x` is the value inside.
macro_rules! inside {
    ($t:expr, $n:expr, $k:expr, $u:expr, [$($c:expr),*], $r:path, $w:path, $p:ident, $v:pat => $x:ident) => {
        field!($t, $n, $k, $u, [$($c),*],
            |m, id| match &$r(m, id)?.$p { $v => Ok($x.text()), _ => none($n) },
            |m, id, t| {
                let mut s = $r(m, id)?;
                match &mut s.$p { $v => *$x = read(t)?, _ => return none($n) }
                $w(m, id, &s)
            })
    };
}

fn wall_w(m: &mut Model, id: i64, s: &WallSpec) -> Result<(), Error> {
    wall_edit(m, id, |x| *x = s.clone())
}

fn curtain_r(m: &Model, id: i64) -> Result<ddc_model::CurtainSpec, Error> {
    Ok(m.curtain_layout(id)?.spec)
}

fn curtain_w(m: &mut Model, id: i64, s: &ddc_model::CurtainSpec) -> Result<(), Error> {
    curtain_edit(m, id, |x| {
        *x = s.clone();
        Ok(())
    })
}

fn ceiling_w(m: &mut Model, id: i64, s: &ddc_model::CeilingSpec) -> Result<(), Error> {
    ceiling_edit(m, id, |x| *x = s.clone())
}

fn grid_r(m: &Model, id: i64) -> Result<ddc_model::GridSpec, Error> {
    let g = m.grid(id)?;
    let mut s = g.spec;
    s.name = Some(g.name);
    Ok(s)
}

fn rebar_r(m: &Model, id: i64) -> Result<ddc_model::RebarSetSpec, Error> {
    m.rebar_set(id)?.ok_or_else(|| Error::Invalid(format!("no such rebar set {id}")))
}

fn rebar_get(m: &Model, id: i64, f: impl Fn(&RebarLayout) -> Option<String>) -> Result<String, Error> {
    f(&rebar_r(m, id)?.layout).map_or_else(|| none("this kind of set has no such value"), Ok)
}

/// `f` is false when this kind of set has no such value.
fn rebar_set(m: &mut Model, id: i64, f: impl FnOnce(&mut RebarLayout) -> Result<bool, Error>) -> Result<(), Error> {
    let mut s = rebar_r(m, id)?;
    if !f(&mut s.layout)? {
        return none("this kind of set has no such value");
    }
    m.update_rebar_set(id, &s)
}

const BAR_SHAPES: &[RebarShape] = &[RebarShape::Straight, RebarShape::L, RebarShape::U];

fn hook_get(m: &Model, id: i64, end: bool) -> Result<String, Error> {
    rebar_get(m, id, |l| match l {
        RebarLayout::Long { hooks, .. } | RebarLayout::Free { hooks, .. } => {
            Some(if end { hooks.1 } else { hooks.0 }.deg().text())
        }
        RebarLayout::Stirrup { hook, .. } => Some(hook.deg().text()),
        RebarLayout::Area { .. } => None,
    })
}

fn hook_set(m: &mut Model, id: i64, t: &str, end: bool) -> Result<(), Error> {
    let deg: i64 = read(bare(t, &["deg", "\u{b0}"]))?;
    let Some(h) = RebarHook::from_deg(deg) else {
        return bad("a hook is 0 (none), 90, 135 or 180 degrees");
    };
    rebar_set(m, id, |l| {
        match l {
            RebarLayout::Long { hooks, .. } | RebarLayout::Free { hooks, .. } => {
                *(if end { &mut hooks.1 } else { &mut hooks.0 }) = h;
            }
            RebarLayout::Stirrup { hook, .. } => *hook = h,
            RebarLayout::Area { .. } => return Ok(false),
        }
        Ok(true)
    })
}

fn rule_text(r: RebarPath) -> String {
    match r {
        RebarPath::Fixed(n) => format!("fixed {n}"),
        RebarPath::MaxSpacing(s) => format!("max {}", s.text()),
        RebarPath::Spacing(s) => format!("spacing {}", s.text()),
        RebarPath::Zones { end, end_s, mid_s } => format!("zones {} {} {}", end.text(), end_s.text(), mid_s.text()),
    }
}

fn rule_read(t: &str) -> Result<RebarPath, Error> {
    let w: Vec<&str> = t.split_whitespace().collect();
    match w.as_slice() {
        ["fixed", n] => Ok(RebarPath::Fixed(read(n)?)),
        ["max", s] => Ok(RebarPath::MaxSpacing(read(s)?)),
        ["spacing", s] => Ok(RebarPath::Spacing(read(s)?)),
        ["zones", e, es, ms] => Ok(RebarPath::Zones { end: read(e)?, end_s: read(es)?, mid_s: read(ms)? }),
        _ => bad("a rule is max STEP, spacing STEP, fixed COUNT or zones LENGTH END_STEP MIDDLE_STEP, in metres"),
    }
}

/// A value of one layout: `$v` is matched on the layout, `$x` is the value inside.
macro_rules! bars {
    ($n:expr, $k:expr, $u:expr, [$($c:expr),*], $v:pat => $x:ident) => {
        field!("rebar_set", $n, $k, $u, [$($c),*],
            |m, id| rebar_get(m, id, |l| match l { $v => Some($x.text()), _ => None }),
            |m, id, t| {
                let v = read(t)?;
                rebar_set(m, id, |l| Ok(match l { $v => { *$x = v; true } _ => false }))
            })
    };
}

fn wall_roof_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let to: Option<i64> = read(t.trim().strip_prefix("roof:").unwrap_or(t))?;
    let was = m.wall_top_roof(id)?;
    if to == was {
        return Ok(());
    }
    match to {
        None => m.detach_wall_top(id),
        Some(r) if m.roof(r).is_err() => bad(format!("no roof {r}: give the id of a roof, or none for a flat top")),
        Some(r) => m.attach_wall_top(id, r),
    }
}

fn stair_spiral_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match &m.stair(id)?.shape {
        StairShape::Spiral { radius, core, turn } => {
            let deg = (turn.to_degrees() * 1e9).round() / 1e9;
            J::Array(vec![radius.put(), core.put(), deg.put()]).to_string()
        }
        _ => "none".into(),
    })
}

fn stair_spiral_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.stair(id)?;
    let v: Option<Vec<f64>> = read(t)?;
    s.shape = match v.as_deref() {
        None if !matches!(s.shape, StairShape::Spiral { .. }) => return Ok(()),
        None => return bad("set stair_shape to make a spiral stair straight, L or U"),
        Some([radius, core, deg]) => StairShape::Spiral { radius: *radius, core: *core, turn: deg.to_radians() },
        Some(_) => return bad("spiral is [radius m, core m, turn deg]"),
    };
    m.update_stair(id, &s)
}

fn comp_w(m: &mut Model, id: i64, s: &ddc_model::CompSpec) -> Result<(), Error> {
    m.mep_update_device(id, s).map_err(|e| Error::Invalid(super::mep::explain(&e)))
}

fn run_w(m: &mut Model, id: i64, s: &ddc_model::RunSpec) -> Result<(), Error> {
    m.mep_edit_run(id, s).map_err(|e| Error::Invalid(super::mep::explain(&e)))
}

fn slab_ring(m: &Model, id: i64) -> Result<(Vec<P2>, Vec<Vec<P2>>), Error> {
    let mut rs = m.slab_rings(id)?;
    if rs.is_empty() {
        return none("outline");
    }
    let outer = rs.remove(0);
    Ok((outer, rs))
}

fn slab_outer_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let (_, holes) = slab_ring(m, id)?;
    let outer: Vec<P2> = read(t)?;
    m.set_slab_boundary(id, &outer, &holes).map_err(|e| match holes.len() {
        0 => e,
        _ => Error::Invalid(format!("{e}; holes stay where they are: set holes first if one crosses the new outline")),
    })
}

fn slab_slope_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v: Option<Vec<f64>> = read(t)?;
    let plane = match v.as_deref() {
        None => None,
        Some([x, y, gx, gy]) => Some(SlabSlope { p0: ddc_geom::v2(*x, *y), gx: *gx, gy: *gy }),
        Some(_) => return bad("a slab slope is [x,y,rise per m in x,rise per m in y] or none"),
    };
    m.set_slab_slope(id, plane)
}

fn same_way(a: (P2, P2), b: (P2, P2)) -> bool {
    let (u, v) = ((a.1 .0 - a.0 .0, a.1 .1 - a.0 .1), (b.1 .0 - b.0 .0, b.1 .1 - b.0 .1));
    let len = u.0.hypot(u.1) * v.0.hypot(v.1);
    len > 0.0 && ((u.0 * v.0 + u.1 * v.1) / len).abs() > 0.999
}

/// Slope of every new edge: of the nearest old edge that runs the same way; an edge with no such
/// neighbour takes the slope the whole old roof shares, else it is a gable.
pub(super) fn slopes_on(old: &[P2], slopes: &[Option<f64>], new: &[P2]) -> Vec<Option<f64>> {
    let edges = |r: &[P2]| -> Vec<(P2, P2)> { (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])).collect() };
    let mid = |e: &(P2, P2)| ((e.0 .0 + e.1 .0) / 2.0, (e.0 .1 + e.1 .1) / 2.0);
    let was = edges(old);
    let first = slopes.first().copied().flatten();
    let common = if slopes.iter().all(|s| *s == first) { first } else { None };
    edges(new)
        .iter()
        .map(|e| {
            let c = mid(e);
            let far = |o: &(P2, P2)| (mid(o).0 - c.0).hypot(mid(o).1 - c.1);
            was.iter()
                .zip(slopes)
                .filter(|(o, _)| same_way(**o, *e))
                .min_by(|a, b| far(a.0).total_cmp(&far(b.0)))
                .map_or(common, |x| *x.1)
        })
        .collect()
}

fn roof_ring_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.roof(id)?.kind {
        RoofKind::Footprint { ring, .. } | RoofKind::Arrow { ring, .. } => Ok(ring.text()),
        RoofKind::Extrusion { .. } => none("ring"),
    }
}

fn roof_ring_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.roof(id)?;
    let new: Vec<P2> = read(t)?;
    match &mut s.kind {
        RoofKind::Footprint { ring, slopes, .. } => {
            *slopes = slopes_on(ring, slopes, &new);
            *ring = new;
        }
        RoofKind::Arrow { ring, .. } => *ring = new,
        RoofKind::Extrusion { .. } => return none("ring"),
    }
    m.update_roof(id, &s)
}

fn roof_slope_text(m: &Model, id: i64) -> Result<String, Error> {
    let v = crate::geom_props::roof_slope_get(m, id)?;
    Ok(if v.is_nan() { "varies".into() } else { degrees(v) })
}

fn roof_slope_put(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let deg: f64 = read(bare(t, &["deg", "\u{b0}"]))?;
    if !(deg > 0.0 && deg < 90.0) {
        return bad("a roof slope is more than 0 and less than 90 degrees; set slopes to make an edge a gable");
    }
    crate::geom_props::roof_slope_set(m, id, deg.to_radians())
}

fn roof_mansard_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.roof(id)?.kind {
        RoofKind::Footprint { mansard: None, .. } => Ok("none".into()),
        RoofKind::Footprint { mansard: Some((h, deg)), .. } => Ok(J::Array(vec![h.put(), deg.put()]).to_string()),
        _ => none("mansard"),
    }
}

fn roof_mansard_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.roof(id)?;
    let RoofKind::Footprint { mansard, .. } = &mut s.kind else {
        return none("mansard");
    };
    let v: Option<Vec<Option<f64>>> = read(t)?;
    *mansard = match v.as_deref() {
        None => None,
        Some([Some(h), deg]) => Some((*h, *deg)),
        Some(_) => return bad("mansard is [height, upper slope or none], or none"),
    };
    m.update_roof(id, &s)
}

/// One undo step: inside the caller's step when one is open (the bar, an AI plan), else its own.
fn one_step(m: &mut Model, kind: &str, f: impl FnOnce(&mut Model) -> Result<(), Error>) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

fn outline_roof(m: &Model, id: i64, what: &str) -> Result<(Vec<P2>, Vec<Option<f64>>, Option<(f64, Option<f64>)>), Error> {
    match m.roof(id)?.kind {
        RoofKind::Footprint { ring, slopes, mansard } => Ok((ring, slopes, mansard)),
        _ => bad(format!("{what}: only a roof made from an outline has it; set profile or rise of this one")),
    }
}

/// The preset whose sloped edges and break match the roof's own, or "custom".
pub(crate) fn roof_form_get(m: &Model, id: i64) -> Result<String, Error> {
    use ddc_geom::roof_shape::{preset, Preset};
    let (ring, slopes, mansard) = outline_roof(m, id, "form")?;
    let pts: Vec<ddc_geom::V2> = ring.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect();
    let deg = slopes.iter().flatten().next().copied().unwrap_or(30.0);
    let (brk, upper) = mansard.unwrap_or((1.5, Some(25.0)));
    for p in Preset::ALL {
        let (s, mn) = preset(&pts, p, deg, upper, brk);
        if s.len() == slopes.len() && s.iter().zip(&slopes).all(|(a, b)| a.is_some() == b.is_some()) && mn.is_some() == mansard.is_some() {
            return Ok(p.name().into());
        }
    }
    Ok("custom".into())
}

const FORMS: &str = "form is gable, hip, shed, mansard or gambrel, with a slope in degrees if wanted: 'gable 35'";

/// A preset over the roof's own outline; the slope stays unless one is given (a break is new: 70/60 degrees).
fn roof_form_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    use ddc_geom::roof_shape::Preset;
    let t = t.trim().to_lowercase();
    let mut w = t.split_whitespace();
    let p = w.next().and_then(Preset::parse).ok_or_else(|| Error::Invalid(FORMS.into()))?;
    let given: Option<f64> = match w.next() {
        Some(x) => Some(read(bare(x, &["deg", "\u{b0}"]))?),
        None => None,
    };
    if w.next().is_some() || given.is_some_and(|d| !(d > 0.0 && d < 90.0)) {
        return bad(format!("{FORMS}; a slope is more than 0 and less than 90 degrees"));
    }
    // the same form keeps each edge's own angle
    if given.is_none() && roof_form_get(m, id)? == p.name() {
        return Ok(());
    }
    let (_, slopes, mansard) = outline_roof(m, id, "form")?;
    let had = slopes.iter().flatten().next().copied();
    let broken = matches!(p, Preset::Mansard | Preset::Gambrel);
    let slope = given.unwrap_or(match (broken, mansard.is_some()) {
        (true, false) if p == Preset::Mansard => 70.0,
        (true, false) => 60.0,
        (false, true) => 30.0,
        _ => had.unwrap_or(30.0),
    });
    let (brk, upper) = mansard.unwrap_or((1.5, Some(25.0)));
    m.apply_roof_preset(id, p, slope, upper, brk)
}

fn same_ring(a: &[P2], b: &[P2]) -> bool {
    a.len() == b.len() && b.iter().all(|q| a.iter().any(|p| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6))
}

/// Openings (or dormer cuts) of a roof: their outlines, in the order they were made.
fn roof_openings_get(m: &Model, id: i64, dormer: bool) -> Result<String, Error> {
    m.roof(id)?;
    let rings: Vec<Vec<P2>> = m
        .host_openings(ddc_model::OpeningHost::Roof(id))?
        .into_iter()
        .filter(|o| o.dormer == dormer)
        .map(|o| o.ring)
        .collect();
    Ok(rings.text())
}

/// The roof's openings become exactly `t` (a list of outlines, `[]` none); one undo step.
fn roof_openings_put(m: &mut Model, id: i64, t: &str, dormer: bool) -> Result<(), Error> {
    use ddc_geom::sketch::{Sketch, SketchCurve};
    m.roof(id)?;
    let want: Vec<Vec<P2>> = match t.trim() {
        "" | "none" => vec![],
        t => read(t)?,
    };
    if let Some(i) = want.iter().position(|r| r.len() < 3) {
        return bad(format!("opening {}: an outline is at least three points [[x,y],...]", i + 1));
    }
    let host = ddc_model::OpeningHost::Roof(id);
    let have: Vec<ddc_model::HostOpening> = m.host_openings(host)?.into_iter().filter(|o| o.dormer == dormer).collect();
    if have.len() == want.len() && have.iter().zip(&want).all(|(o, w)| same_ring(&o.ring, w)) {
        return Ok(());
    }
    one_step(m, "roof_openings", |m| {
        for o in &have {
            m.delete_host_opening(o.id)?;
        }
        for (i, r) in want.iter().enumerate() {
            let n = r.len();
            let curves = (0..n)
                .map(|k| SketchCurve::Line { a: ddc_geom::v2(r[k].0, r[k].1), b: ddc_geom::v2(r[(k + 1) % n].0, r[(k + 1) % n].1) })
                .collect();
            m.add_host_opening(host, &Sketch { curves }, dormer)
                .map_err(|e| Error::Invalid(format!("opening {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}

fn roof_walls(m: &Model, id: i64) -> Result<Vec<i64>, Error> {
    m.roof(id)?;
    let mut st = m.sql().prepare("SELECT id FROM wall WHERE top_roof=?1 ORDER BY id")?;
    let v = st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Straight walls of the roof's level whose middle lies under the roof.
fn walls_under(m: &Model, id: i64) -> Result<Vec<i64>, Error> {
    let s = m.roof(id)?;
    let g = m.roof_geometry(id)?;
    let mut st = m.sql().prepare("SELECT id, ax, ay, bx, by FROM wall WHERE level=?1 AND bulge=0 ORDER BY id")?;
    let rows: Vec<(i64, f64, f64, f64, f64)> =
        st.query_map([s.level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .filter(|w| g.top_at(ddc_geom::v2((w.1 + w.3) / 2.0, (w.2 + w.4) / 2.0)).is_some())
        .map(|w| w.0)
        .collect())
}

/// The walls whose tops follow the roof become exactly `t`: a list of wall ids, `under` (every
/// wall of the roof's level under it that can reach it) or none; one undo step.
fn roof_walls_put(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let under = t.trim().eq_ignore_ascii_case("under");
    let have = roof_walls(m, id)?;
    // `under` adds to the walls already following the roof; a list is the whole set
    let want: Vec<i64> = match t.trim() {
        _ if under => have.iter().copied().chain(walls_under(m, id)?.into_iter().filter(|w| !have.contains(w))).collect(),
        "" | "none" => vec![],
        t => read(t)?,
    };
    if under && want.is_empty() {
        return bad(format!("no wall of the roof's level stands under roof {id}"));
    }
    let mut keep: Vec<i64> = want.iter().copied().filter(|w| have.contains(w)).collect();
    let gone: Vec<i64> = have.iter().copied().filter(|w| !want.contains(w)).collect();
    let new: Vec<i64> = want.iter().copied().filter(|w| !have.contains(w)).collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    one_step(m, "roof_walls", |m| {
        for w in gone {
            m.detach_wall_top(w)?;
        }
        for w in new {
            match m.attach_wall_top(w, id) {
                Ok(()) => keep.push(w),
                // `under` takes the walls that can reach the roof; a named wall must
                Err(_) if under => {}
                Err(e) => return Err(Error::Invalid(format!("wall {w}: {e}"))),
            }
        }
        if keep.is_empty() && under {
            return bad(format!("no wall of the roof's level can reach roof {id}: its walls stand outside it or above its underside"));
        }
        Ok(())
    })
}

fn stair_first_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.stair(id)?.shape {
        StairShape::L { first, .. } | StairShape::U { first, .. } => Ok(first.text()),
        _ => none("first"),
    }
}

fn stair_first_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.stair(id)?;
    match &mut s.shape {
        StairShape::L { first, .. } | StairShape::U { first, .. } => *first = read(t)?,
        _ => return none("first"),
    }
    m.update_stair(id, &s)
}

fn railing_path_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.railing(id)?.host {
        RailingHost::Path(p) => Ok(p.text()),
        RailingHost::Stair { .. } => none("path: the railing follows its stair"),
    }
}

fn run_dn_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.mep_run(id)?;
    let dn: u32 = read(t)?;
    let Some(mat) = s.material else {
        return bad("a run without a material has no size list: set mep.row.material first, or the width");
    };
    let Some(size) = mat.by_dn(dn) else {
        let have: Vec<String> = mat.sizes().iter().map(|x| x.dn.to_string()).collect();
        return bad(format!("no DN {dn} in {}; the sizes are: {}", mat.name(), have.join(", ")));
    };
    s.dn = Some(size.dn);
    s.section.shape = MepShape::Round { d: size.od };
    s.section.wall = size.wall;
    run_w(m, id, &s)
}

fn run_shape_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(match m.mep_run(id)?.section.shape {
        MepShape::Round { .. } => "round",
        MepShape::Rect { .. } => "rect",
        MepShape::Oval { .. } => "oval",
    }
    .to_string())
}

fn run_shape_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.mep_run(id)?;
    let (w, h) = s.section.shape.wh();
    s.section.shape = match t.trim() {
        "round" => MepShape::Round { d: w },
        "rect" => MepShape::Rect { w, h },
        "oval" => MepShape::Oval { w, h },
        _ => return bad("a section is round, rect or oval"),
    };
    run_w(m, id, &s)
}

fn layout_text(l: BeamLayout) -> String {
    match l {
        BeamLayout::FixedCount(n) => format!("fixed_count {n}"),
        l => l.text().to_string(),
    }
}

fn layout_read(t: &str) -> Result<BeamLayout, Error> {
    let (w, n) = t.trim().split_once(' ').unwrap_or((t.trim(), ""));
    match (w, n.trim()) {
        ("fixed_start", "") => Ok(BeamLayout::FixedStart),
        ("fixed_center", "") => Ok(BeamLayout::FixedCenter),
        ("max_equal", "") => Ok(BeamLayout::MaxEqual),
        ("fixed_count", n) => Ok(BeamLayout::FixedCount(read(n)?)),
        _ => bad("a layout is fixed_start, fixed_center, max_equal or fixed_count N"),
    }
}

fn brace_end(m: &mut Model, id: i64, t: &str, start: bool) -> Result<(), Error> {
    let mut s = m.brace(id)?;
    if let Some(a) = if start { &s.start } else { &s.end } {
        return bad(format!("this end follows member {}: move that member", a.id));
    }
    let p: P3 = read(t)?;
    if start {
        s.a = p;
    } else {
        s.b = p;
    }
    m.update_brace(id, &s)
}

fn comp_free(m: &Model, id: i64) -> Result<ddc_model::CompSpec, Error> {
    let s = m.component(id)?;
    match s.host {
        CompHost::None => Ok(s),
        _ => none("at: a hosted component stays on its host; use move_elements"),
    }
}

fn door_swing(m: &Model, id: i64) -> Result<Swing, Error> {
    if opening_row(m, id)?.1.kind != "door" {
        return none("swing: only a door has a leaf");
    }
    m.opening_swing(id)
}

fn anno_pts_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.anno(id)?.shape {
        AnnoShape::Line { pts, .. } => Ok(pts.text()),
        AnnoShape::Cloud { ring, .. } => Ok(ring.text()),
        _ => none("points"),
    }
}

fn anno_pts_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.anno(id)?.shape;
    match &mut s {
        AnnoShape::Line { pts, .. } => *pts = read(t)?,
        AnnoShape::Cloud { ring, .. } => *ring = read(t)?,
        _ => return none("points"),
    }
    m.update_anno(id, &s)
}

fn anno_closed_get(m: &Model, id: i64) -> Result<String, Error> {
    match &m.anno(id)?.shape {
        AnnoShape::Line { closed, .. } => Ok(closed.text()),
        _ => none("closed"),
    }
}

fn anno_closed_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let mut s = m.anno(id)?.shape;
    match &mut s {
        AnnoShape::Line { closed, .. } => *closed = read(t)?,
        _ => return none("closed"),
    }
    m.update_anno(id, &s)
}

/// Every property of `table`.
pub fn of(table: &str) -> impl Iterator<Item = &'static Field> + '_ {
    FIELDS.iter().filter(move |f| f.table == table)
}

/// The property by its name, when element `id` has it.
pub fn find(m: &Model, table: &str, id: i64, name: &str) -> Option<&'static Field> {
    of(table).find(|f| f.name == name && (f.get)(m, id).is_ok())
}

/// Why a stored value of `table` is not set on its own, and what to do instead.
pub fn derived(table: &str, name: &str) -> Option<&'static str> {
    DERIVED.iter().find(|d| d.0 == table && (d.1 == name || d.1 == "*")).map(|d| d.2)
}

/// The listed property that holds stored column `col` under another name.
pub fn stands_for(table: &str, col: &str) -> Option<&'static str> {
    COVERED.iter().find(|c| c.0 == table && c.1.contains(&col)).map(|c| c.2)
}

const ARC: &str = "tan(angle/4), 0 is straight";

pub static FIELDS: &[Field] = &[
    field!("slab", "level", "level", "", ["level"],
        |m, id| level_text(m, crate::query::slab_spec(m, id)?.0),
        |m, id, t| {
            let (_, slab_type, offset) = crate::query::slab_spec(m, id)?;
            let level = level_of(m, t)?;
            m.apply_edits(&[ddc_model::Edit::Slab { id, level, slab_type, offset }])
        }),
    field!("slab", "outer", "ring", "m", ["outer"], |m, id| Ok(slab_ring(m, id)?.0.text()), slab_outer_set),
    field!("slab", "holes", "rings", "m", ["holes"],
        |m, id| Ok(slab_ring(m, id)?.1.text()),
        |m, id, t| {
            let (outer, _) = slab_ring(m, id)?;
            let holes: Vec<Vec<P2>> = read(t)?;
            m.set_slab_boundary(id, &outer, &holes)
        }),
    field!("slab", "slope", "slope", "[x,y,rise per m in x,rise per m in y]", ["slope"],
        |m, id| Ok(m.slab_slope(id)?.map(|p| vec![p.p0.x, p.p0.y, p.gx, p.gy]).text()),
        slab_slope_set),
    level!("ceiling", ceiling_spec, ceiling_w),
    plain!("ceiling", "outer", "ring", "m", ["outer"], ceiling_spec, ceiling_w, outer),
    plain!("ceiling", "holes", "rings", "m", ["holes"], ceiling_spec, ceiling_w, holes),
    level!("roof", Model::roof, Model::update_roof),
    plain!("roof", "fascia", "length", "m", ["fascia"], Model::roof, Model::update_roof, fascia),
    field!("roof", "slope", "angle", "deg", [], roof_slope_text, roof_slope_put),
    field!("roof", "ring", "ring", "m", [], roof_ring_get, roof_ring_set),
    inside!("roof", "slopes", "list", "deg per edge, none for a gable", [], Model::roof, Model::update_roof, kind,
        RoofKind::Footprint { slopes, .. } => slopes),
    field!("roof", "mansard", "list", "[height m, upper slope deg or none]", ["mansard_h", "mansard_deg"],
        roof_mansard_get, roof_mansard_set),
    field!("roof", "form", "text", "gable, hip, shed, mansard or gambrel; 'gable 35' with a slope", [],
        roof_form_get, roof_form_set),
    field!("roof", "openings", "rings", "m: outlines cut through the roof (stair exits, shafts); [] none", [],
        |m, id| roof_openings_get(m, id, false), |m, id, t| roof_openings_put(m, id, t, false)),
    field!("roof", "dormers", "rings", "m: outlines that cut only the slopes, for dormers; [] none", [],
        |m, id| roof_openings_get(m, id, true), |m, id, t| roof_openings_put(m, id, t, true)),
    field!("roof", "walls", "list", "wall ids whose tops follow the roof; under = every wall below it; none", [],
        |m, id| Ok(roof_walls(m, id)?.text()), roof_walls_put),
    inside!("roof", "a", "point", "m", ["ax", "ay"], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { a, .. } => a),
    inside!("roof", "b", "point", "m", ["bx", "by"], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { b, .. } => b),
    inside!("roof", "profile", "ring", "m", [], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { profile, .. } => profile),
    inside!("roof", "depth", "length", "m", ["depth"], Model::roof, Model::update_roof, kind, RoofKind::Extrusion { depth, .. } => depth),
    inside!("roof", "tail", "point", "m", ["ax", "ay"], Model::roof, Model::update_roof, kind, RoofKind::Arrow { tail, .. } => tail),
    inside!("roof", "head", "point", "m", ["bx", "by"], Model::roof, Model::update_roof, kind, RoofKind::Arrow { head, .. } => head),
    inside!("roof", "rise", "length", "m", ["depth"], Model::roof, Model::update_roof, kind, RoofKind::Arrow { rise, .. } => rise),
    level!("stair", Model::stair, Model::update_stair),
    level!("stair", "top_level", top_level, Model::stair, Model::update_stair),
    plain!("stair", "origin", "point", "m", ["origin", "x", "y"], Model::stair, Model::update_stair, origin),
    field!("stair", "angle", "angle", "deg", ["angle"],
        |m, id| Ok(degrees(m.stair(id)?.angle)),
        |m, id, t| {
            let mut s = m.stair(id)?;
            s.angle = read::<f64>(bare(t, &["deg"]))?.to_radians();
            m.update_stair(id, &s)
        }),
    material!("stair", Model::stair, Model::update_stair),
    plain!("stair", "stringer", "point", "m, [width,height] or none", ["stringer_w", "stringer_h"], Model::stair, Model::update_stair, stringer),
    field!("stair", "spiral", "list", "[radius m, core m, turn deg], none if not a spiral", [], stair_spiral_get, stair_spiral_set),
    field!("stair", "first", "int", "steps before the landing, none to share evenly", ["first"], stair_first_get, stair_first_set),
    inside!("stair", "gap", "length", "m", ["gap"], Model::stair, Model::update_stair, shape, StairShape::U { gap, .. } => gap),
    inside!("stair", "radius", "length", "m", ["spiral_r"], Model::stair, Model::update_stair, shape, StairShape::Spiral { radius, .. } => radius),
    inside!("stair", "core", "length", "m", ["spiral_core"], Model::stair, Model::update_stair, shape, StairShape::Spiral { core, .. } => core),
    inside!("stair", "spiral_turn", "angle", "rad", ["spiral_turn"], Model::stair, Model::update_stair, shape, StairShape::Spiral { turn, .. } => turn),
    field!("railing", "path", "path", "m", [], railing_path_get,
        |m, id, t| {
            let p: Vec<P3> = read(t)?;
            m.set_railing_path(id, &p)
        }),
    material!("railing", Model::railing, Model::update_railing),
    level!("wall", wall_spec, wall_w),
    field!("wall", "a", "point", "m", ["a", "ax", "ay"],
        |m, id| Ok(wall_spec(m, id)?.a.text()),
        |m, id, t| {
            let b = wall_spec(m, id)?.b;
            m.set_wall_axis(id, read(t)?, b)
        }),
    field!("wall", "b", "point", "m", ["b", "bx", "by"],
        |m, id| Ok(wall_spec(m, id)?.b.text()),
        |m, id, t| {
            let a = wall_spec(m, id)?.a;
            m.set_wall_axis(id, a, read(t)?)
        }),
    field!("wall", "bulge", "number", ARC, ["bulge", "axis_kind"],
        |m, id| Ok(m.wall_bulge(id)?.text()),
        |m, id, t| m.set_wall_bulge(id, read(t)?)),
    field!("wall", "top_roof", "int", "roof id, none for a flat top", ["top_roof"],
        |m, id| Ok(m.wall_top_roof(id)?.text()), wall_roof_set),
    plain!("wall", "offset0", "length", "m", ["offset0"], wall_spec, wall_w, offset0),
    field!("wall", "top_profile", "path", "m, [along,height]", ["top_profile"],
        |m, id| Ok(m.wall_top_profile(id)?.text()),
        |m, id, t| {
            let top: Option<Vec<P2>> = read(t)?;
            m.set_wall_top_profile(id, top.as_deref())
        }),
    field!("opening", "swing_side", "yesno", "yes: right of the wall direction", ["swing_side"],
        |m, id| Ok(door_swing(m, id)?.side.text()),
        |m, id, t| {
            let mut s = door_swing(m, id)?;
            s.side = read(t)?;
            m.set_opening_swing(id, s)
        }),
    field!("opening", "swing_hinge", "yesno", "yes: hinges at the far side", ["swing_hinge"],
        |m, id| Ok(door_swing(m, id)?.hinge.text()),
        |m, id, t| {
            let mut s = door_swing(m, id)?;
            s.hinge = read(t)?;
            m.set_opening_swing(id, s)
        }),
    level!("col", Model::column, Model::update_column),
    opt_level!("col", "top_level", top_level, Model::column, Model::update_column),
    plain!("col", "structural", "yesno", "", ["structural"], Model::column, Model::update_column, structural),
    plain!("col", "top_at", "point", "m, none is upright", ["top_at", "tx", "ty"], Model::column, Model::update_column, top_at),
    level!("beam", Model::beam, Model::update_beam),
    plain!("beam", "a", "point", "m", ["ax", "ay", "az"], Model::beam, Model::update_beam, a),
    plain!("beam", "b", "point", "m", ["bx", "by", "bz"], Model::beam, Model::update_beam, b),
    plain!("beam", "bulge", "number", ARC, ["bulge"], Model::beam, Model::update_beam, bulge),
    choice!("beam", "join_start", JOINS, Model::beam, Model::update_beam, join_start),
    choice!("beam", "join_end", JOINS, Model::beam, Model::update_beam, join_end),
    level!("curtain_wall", curtain_r, curtain_w),
    plain!("curtain_wall", "name", "text", "", ["name"], curtain_r, curtain_w, name),
    plain!("curtain_wall", "a", "point", "m", ["a", "ax", "ay"], curtain_r, curtain_w, a),
    plain!("curtain_wall", "b", "point", "m", ["b", "bx", "by"], curtain_r, curtain_w, b),
    plain!("curtain_wall", "bulge", "number", ARC, ["bulge"], curtain_r, curtain_w, bulge),
    plain!("curtain_wall", "top", "path", "m, [along,height]", ["top", "top_profile"], curtain_r, curtain_w, top),
    level!("mep_run", Model::mep_run, run_w),
    plain!("mep_run", "system", "int", "system id", ["system"], Model::mep_run, run_w, system),
    field!("mep_run", "dn", "int", "mm", ["dn"],
        |m, id| {
            let s = m.mep_run(id)?;
            match s.material {
                Some(_) => Ok(s.dn.text()),
                None => none("dn: a run without a material has no size list"),
            }
        },
        run_dn_set),
    plain!("mep_run", "bend", "length", "m", ["bend"], Model::mep_run, run_w, bend),
    plain!("mep_run", "points", "path", "m", ["points"], Model::mep_run, run_w, points),
    plain!("mep_run", "cap_start", "yesno", "", ["caps", "cap0"], Model::mep_run, run_w, caps.0),
    plain!("mep_run", "cap_end", "yesno", "", ["caps", "cap1"], Model::mep_run, run_w, caps.1),
    plain!("mep_run", "wall", "length", "m", ["wall"], Model::mep_run, run_w, section.wall),
    plain!("mep_run", "lining", "length", "m", ["lining"], Model::mep_run, run_w, section.lining),
    field!("mep_run", "section_shape", "choice", "round, rect or oval", ["shape"], run_shape_get, run_shape_set),
    level!("room", room_spec, Model::update_room),
    plain!("room", "name", "text", "", ["name"], room_spec, Model::update_room, name),
    plain!("room", "number", "text", "", ["number"], room_spec, Model::update_room, number),
    plain!("room", "point", "point", "m", ["point", "px", "py"], room_spec, Model::update_room, point),
    field!("room", "outline", "ring", "m", ["outline"],
        |m, id| match m.room_outline(id)? {
            Some(o) => Ok(o.text()),
            None => none("outline: walls close this room"),
        },
        |m, id, t| {
            let p = room_spec(m, id)?.point;
            let o: Vec<P2> = read(t)?;
            m.set_room_shape(id, p, Some(&o))
        }),
    level!("room_sep", Model::room_sep, Model::update_room_sep),
    plain!("room_sep", "a", "point", "m", ["a", "ax", "ay"], Model::room_sep, Model::update_room_sep, a),
    plain!("room_sep", "b", "point", "m", ["bx", "by"], Model::room_sep, Model::update_room_sep, b),
    plain!("zone", "name", "text", "", ["name"], Model::zone, Model::update_zone, name),
    plain!("zone", "rooms", "list", "room ids", ["rooms"], Model::zone, Model::update_zone, rooms),
    level!("shaft", Model::shaft, Model::update_shaft),
    level!("shaft", "top_level", top_level, Model::shaft, Model::update_shaft),
    plain!("shaft", "base_offset", "length", "m", ["base_offset"], Model::shaft, Model::update_shaft, base_offset),
    plain!("shaft", "top_offset", "length", "m", ["top_offset"], Model::shaft, Model::update_shaft, top_offset),
    plain!("shaft", "ring", "ring", "m", ["ring"], Model::shaft, Model::update_shaft, ring),
    level!("iso_footing", Model::footing, Model::update_footing),
    plain!("iso_footing", "column", "int", "column id or none", ["column", "col"], Model::footing, Model::update_footing, column),
    plain!("iso_footing", "at", "point", "m", ["at", "x", "y"], Model::footing, Model::update_footing, at),
    plain!("iso_footing", "round", "yesno", "", ["round"], Model::footing, Model::update_footing, round),
    plain!("iso_footing", "steps", "list", "m, [width,length,height]", ["steps"], Model::footing, Model::update_footing, steps),
    material!("iso_footing", Model::footing, Model::update_footing),
    level!("strip_footing", Model::strip_footing, Model::update_strip_footing),
    plain!("strip_footing", "wall", "int", "wall id or none", ["wall"], Model::strip_footing, Model::update_strip_footing, wall),
    plain!("strip_footing", "a", "point", "m", ["a", "ax", "ay"], Model::strip_footing, Model::update_strip_footing, a),
    plain!("strip_footing", "b", "point", "m", ["b", "bx", "by"], Model::strip_footing, Model::update_strip_footing, b),
    plain!("strip_footing", "bulge", "number", ARC, ["bulge"], Model::strip_footing, Model::update_strip_footing, bulge),
    material!("strip_footing", Model::strip_footing, Model::update_strip_footing),
    level!("raft", Model::raft, Model::update_raft),
    plain!("raft", "ring", "ring", "m", ["ring"], Model::raft, Model::update_raft, ring),
    plain!("raft", "edge_width", "length", "m", ["edge_width"], Model::raft, Model::update_raft, edge_width),
    plain!("raft", "edge_depth", "length", "m", ["edge_depth"], Model::raft, Model::update_raft, edge_depth),
    material!("raft", Model::raft, Model::update_raft),
    level!("brace", Model::brace, Model::update_brace),
    field!("brace", "a", "point", "m", ["ax", "ay", "az"], |m, id| Ok(m.brace(id)?.a.text()), |m, id, t| brace_end(m, id, t, true)),
    field!("brace", "b", "point", "m", ["bx", "by", "bz"], |m, id| Ok(m.brace(id)?.b.text()), |m, id, t| brace_end(m, id, t, false)),
    level!("truss", Model::truss, Model::update_truss),
    choice!("truss", "web", WEBS, Model::truss, Model::update_truss, web),
    choice!("truss", "chord", CHORDS, Model::truss, Model::update_truss, chord),
    plain!("truss", "a", "point", "m", ["a", "ax", "ay", "az"], Model::truss, Model::update_truss, a),
    plain!("truss", "b", "point", "m", ["b", "bx", "by", "bz"], Model::truss, Model::update_truss, b),
    plain!("truss", "panels", "int", "", ["panels"], Model::truss, Model::update_truss, panels),
    plain!("truss", "chord_type", "int", "member type id", ["chord_type"], Model::truss, Model::update_truss, chord_type),
    plain!("truss", "web_type", "int", "member type id", ["web_type"], Model::truss, Model::update_truss, web_type),
    level!("beam_system", Model::beam_system, Model::update_beam_system),
    plain!("beam_system", "member_type", "int", "member type id", ["member_type", "mtype"], Model::beam_system, Model::update_beam_system, member_type),
    plain!("beam_system", "ring", "ring", "m", ["ring"], Model::beam_system, Model::update_beam_system, ring),
    plain!("beam_system", "holes", "rings", "m", ["holes"], Model::beam_system, Model::update_beam_system, holes),
    plain!("beam_system", "start_edge", "int", "edge number or none", ["start_edge"], Model::beam_system, Model::update_beam_system, start_edge),
    field!("beam_system", "layout", "choice", "fixed_start, fixed_center, max_equal or fixed_count N", ["layout", "rule", "count"],
        |m, id| Ok(layout_text(m.beam_system(id)?.layout)),
        |m, id, t| {
            let mut s = m.beam_system(id)?;
            s.layout = layout_read(t)?;
            m.update_beam_system(id, &s)
        }),
    plain!("beam_system", "end_gap", "length", "m", ["end_gap"], Model::beam_system, Model::update_beam_system, end_gap),
    field!("beam_system", "zjust", "choice", "bottom, center or top", ["zjust"],
        |m, id| Ok(just_word(m.beam_system(id)?.zjust).to_string()),
        |m, id, t| {
            let mut s = m.beam_system(id)?;
            s.zjust = word(t, JUSTS, just_word)?;
            m.update_beam_system(id, &s)
        }),
    level!("ramp", Model::ramp, Model::update_ramp),
    opt_level!("ramp", "top_level", top_level, Model::ramp, Model::update_ramp),
    plain!("ramp", "base_offset", "length", "m", ["base_offset"], Model::ramp, Model::update_ramp, base_offset),
    plain!("ramp", "top_offset", "length", "m", ["top_offset"], Model::ramp, Model::update_ramp, top_offset),
    field!("ramp", "slope", "number", "%", ["slope"],
        |m, id| Ok(((m.ramp(id)?.slope * 1e11).round() / 1e9).text()),
        |m, id, t| {
            let mut s = m.ramp(id)?;
            s.slope = read::<f64>(bare(t, &["%"]))? / 100.0;
            m.update_ramp(id, &s)
        }),
    plain!("ramp", "landing", "length", "m", ["landing"], Model::ramp, Model::update_ramp, landing),
    plain!("ramp", "max_run", "length", "m", ["max_run"], Model::ramp, Model::update_ramp, max_run),
    plain!("ramp", "path", "path", "m", ["path"], Model::ramp, Model::update_ramp, path),
    material!("ramp", Model::ramp, Model::update_ramp),
    level!("solid", Model::solid, Model::update_solid),
    plain!("solid", "name", "text", "", ["name"], Model::solid, Model::update_solid, name),
    plain!("solid", "void", "yesno", "", ["void"], Model::solid, Model::update_solid, void),
    material!("solid", Model::solid, Model::update_solid),
    field!("solid", "ifc_class", "text", "export class or none", ["ifc", "ifc_class"],
        |m, id| Ok(m.solid(id)?.ifc.map(|c| c.class).text()),
        |m, id, t| {
            let mut s = m.solid(id)?;
            s.ifc = match read::<Option<String>>(t)? {
                None => None,
                Some(c) => {
                    let kept = s.ifc.as_ref().and_then(|o| SolidIfc::new(&c, Some(&o.predefined)).ok());
                    Some(match kept {
                        Some(k) => k,
                        None => SolidIfc::new(&c, None)?,
                    })
                }
            };
            m.update_solid(id, &s)
        }),
    field!("solid", "ifc_type", "text", "predefined type of the class", ["ifc_type"],
        |m, id| match m.solid(id)?.ifc {
            Some(c) => Ok(c.predefined.text()),
            None => none("ifc_type: set ifc_class first"),
        },
        |m, id, t| {
            let mut s = m.solid(id)?;
            let Some(c) = &s.ifc else { return none("ifc_type: set ifc_class first") };
            s.ifc = Some(SolidIfc::new(&c.class, Some(t))?);
            m.update_solid(id, &s)
        }),
    level!("mass", Model::mass, Model::update_mass),
    plain!("mass", "name", "text", "", ["name"], Model::mass, Model::update_mass, name),
    plain!("mass", "void", "yesno", "", ["void"], Model::mass, Model::update_mass, void),
    plain!("mass", "inplace", "yesno", "", ["inplace"], Model::mass, Model::update_mass, inplace),
    plain!("toposolid", "name", "text", "", ["name"], Model::toposolid, Model::update_toposolid, name),
    material!("toposolid", Model::toposolid, Model::update_toposolid),
    plain!("toposolid", "points", "path", "m", ["points"], Model::toposolid, Model::update_toposolid, points),
    plain!("toposolid", "breaklines", "rings", "m", ["breaklines"], Model::toposolid, Model::update_toposolid, breaklines),
    plain!("toposolid", "boundary", "ring", "m", ["boundary"], Model::toposolid, Model::update_toposolid, boundary),
    plain!("grid", "name", "text", "", ["name"], grid_r, Model::update_grid, name),
    plain!("grid", "a", "point", "m", ["a", "ax", "ay"], grid_r, Model::update_grid, a),
    plain!("grid", "b", "point", "m", ["bx", "by"], grid_r, Model::update_grid, b),
    plain!("grid", "bulge", "number", ARC, ["bulge"], grid_r, Model::update_grid, bulge),
    opt_level!("grid", "base_level", base_level, grid_r, Model::update_grid),
    opt_level!("grid", "top_level", top_level, grid_r, Model::update_grid),
    plain!("grid", "bubble_start", "yesno", "", ["bubbles"], grid_r, Model::update_grid, bubble_start),
    plain!("grid", "bubble_end", "yesno", "", ["bubbles"], grid_r, Model::update_grid, bubble_end),
    field!("ref_plane", "name", "text", "", ["name"],
        |m, id| Ok(m.ref_plane(id)?.0),
        |m, id, t| {
            let (_, a, b) = m.ref_plane(id)?;
            m.update_ref_plane(id, t.trim(), a, b)
        }),
    field!("ref_plane", "a", "point", "m", ["a", "ax", "ay"],
        |m, id| Ok(m.ref_plane(id)?.1.text()),
        |m, id, t| {
            let (n, _, b) = m.ref_plane(id)?;
            m.update_ref_plane(id, &n, read(t)?, b)
        }),
    field!("ref_plane", "b", "point", "m", ["bx", "by"],
        |m, id| Ok(m.ref_plane(id)?.2.text()),
        |m, id, t| {
            let (n, a, _) = m.ref_plane(id)?;
            m.update_ref_plane(id, &n, a, read(t)?)
        }),
    level!("comp", Model::component, comp_w),
    field!("comp", "at", "point", "m", ["x", "y", "z"],
        |m, id| Ok(comp_free(m, id)?.at.text()),
        |m, id, t| {
            let mut s = comp_free(m, id)?;
            s.at = read(t)?;
            comp_w(m, id, &s)
        }),
    plain!("comp", "mirror", "yesno", "", ["mirror"], Model::component, comp_w, mirror),
    plain!("rebar_set", "rtype", "int", "bar type id", ["rtype"], rebar_r, Model::update_rebar_set, rtype),
    plain!("rebar_set", "mark", "text", "", ["mark"], rebar_r, Model::update_rebar_set, mark),
    field!("rebar_set", "shape", "choice", "00 straight, 11 L, 21 U", ["shape"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Long { shape, .. } => Some(shape.code().to_string()),
            _ => None,
        }),
        |m, id, t| {
            let v = word(t, BAR_SHAPES, |x| x.code())?;
            rebar_set(m, id, |l| Ok(match l { RebarLayout::Long { shape, .. } => { *shape = v; true } _ => false }))
        }),
    field!("rebar_set", "hook_a", "int", "deg: 0, 90, 135 or 180", ["hook_a"],
        |m, id| hook_get(m, id, false), |m, id, t| hook_set(m, id, t, false)),
    field!("rebar_set", "hook_b", "int", "deg: 0, 90, 135 or 180", ["hook_b"],
        |m, id| hook_get(m, id, true), |m, id, t| hook_set(m, id, t, true)),
    field!("rebar_set", "pos", "choice", "bars: bottom, top, sides, corners, perimeter; mesh: both, top, bottom", ["pos"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Long { pos, .. } => Some(pos.name().to_string()),
            RebarLayout::Area { faces, .. } => Some(faces.name().to_string()),
            _ => None,
        }),
        |m, id, t| rebar_set(m, id, |l| {
            match l {
                RebarLayout::Long { pos, .. } => *pos = word(t, &RebarPos::ALL, |x| x.name())?,
                RebarLayout::Area { faces, .. } => *faces = word(t, &RebarFaces::ALL, |x| x.name())?,
                _ => return Ok(false),
            }
            Ok(true)
        })),
    bars!("leg", "length", "m, 0 is the full height", ["leg"], RebarLayout::Long { leg: x, .. } => x),
    field!("rebar_set", "rule", "text", "max STEP, spacing STEP, fixed COUNT or zones LENGTH END_STEP MIDDLE_STEP, m",
        ["rule", "end_zone", "end_spacing"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Stirrup { rule, .. } => Some(rule_text(*rule)),
            _ => None,
        }),
        |m, id, t| {
            let v = rule_read(t)?;
            rebar_set(m, id, |l| Ok(match l { RebarLayout::Stirrup { rule, .. } => { *rule = v; true } _ => false }))
        }),
    field!("rebar_set", "angle", "angle", "deg", ["angle"],
        |m, id| rebar_get(m, id, |l| match l {
            RebarLayout::Area { angle, .. } => Some(degrees(*angle)),
            _ => None,
        }),
        |m, id, t| {
            let v: f64 = read(bare(t, &["deg", "\u{b0}"]))?;
            rebar_set(m, id, |l| Ok(match l { RebarLayout::Area { angle, .. } => { *angle = v.to_radians(); true } _ => false }))
        }),
    bars!("rtype2", "int", "bar type id of the second direction", ["rtype2"], RebarLayout::Area { minor_type: x, .. } => x),
    bars!("spacing2", "length", "m", ["spacing2"], RebarLayout::Area { minor_spacing: x, .. } => x),
    bars!("a", "point", "m, in the axes of the host", ["ax", "ay", "az"], RebarLayout::Free { a: x, .. } => x),
    bars!("b", "point", "m, in the axes of the host", ["bx", "by", "bz"], RebarLayout::Free { b: x, .. } => x),
    field!("anno", "points", "path", "m", ["pts"], anno_pts_get, anno_pts_set),
    field!("anno", "closed", "yesno", "", ["closed"], anno_closed_get, anno_closed_set),
];

/// Stored columns shown under another name.
pub const COVERED: &[(&str, &[&str], &str)] = &[
    ("stair", &["kind", "turn"], "stair_shape"),
    ("col", &["x"], "x"),
    ("col", &["y"], "y"),
    ("railing", &["rail_w"], "rail_w"),
    ("railing", &["rail_h"], "rail_h"),
    ("mep_run", &["insulation"], "insulation"),
    ("curtain_wall", &["ugrid"], "grid_u"),
    ("curtain_wall", &["vgrid"], "grid_v"),
    ("curtain_wall", &["mullion_in"], "mullion_w"),
    ("curtain_wall", &["mullion_border"], "border_w"),
    ("mep_run", &["w"], "width"),
    ("mep_run", &["h"], "height"),
    ("beam_system", &["z"], "struct_rows.ref_z"),
    ("strip_footing", &["ecc"], "offset"),
];

const HOSTED: &str = "a component stays on its host: use move_elements, or place it on the other host";
const FOLLOWS: &str = "the end follows its member: move that member";
const IMPORTED: &str = "imported geometry: make it editable first";
const LONG: &str = "only a set of long bars has it";
const STIRRUP: &str = "only a set of stirrups has it: in other sets set rebar_spacing or rebar_count";
const AREA: &str = "only an area mesh has it";
const FREE: &str = "only a free bar has it";
const STYLE: &str = "use the style list of the note";

/// Stored values that are not set on their own: the reason, and what to do instead.
pub const DERIVED: &[(&str, &str, &str)] = &[
    ("roof", "kind", "a roof keeps the way it is made: set ring, slopes, profile or rise, or make a new roof"),
    ("railing", "level", "a railing stays on its level: give path points other heights, or make it on the other level"),
    ("railing", "stair", "the railing follows its stair: edit the stair"),
    ("railing", "side", "the railing follows its stair: delete it and place it on the other side"),
    ("railing", "host", "set path; a railing on a stair follows the stair"),
    ("wall", "top_auto", "computed: says whether the top follows the roof; set top_roof, or top_profile to shape it by hand"),
    ("wall", "top_core", "computed from top_profile"),
    ("opening", "wall", "an opening stays on its wall: set along, or delete it and place it on the other wall"),
    ("opening", "kind", "a door stays a door: delete it and place the other kind"),
    ("opening", "swing_side", "only a door has a leaf"),
    ("opening", "swing_hinge", "only a door has a leaf"),
    ("stair", "first", "only a stair with a landing has it: set stair_shape"),
    ("stair", "gap", "only a U stair has it: set stair_shape"),
    ("stair", "spiral_r", "only a spiral stair has it: set spiral"),
    ("stair", "spiral_core", "only a spiral stair has it: set spiral"),
    ("stair", "spiral_turn", "only a spiral stair has it: set spiral"),
    ("roof", "ax", "only an extruded or arrow roof has it"),
    ("roof", "ay", "only an extruded or arrow roof has it"),
    ("roof", "bx", "only an extruded or arrow roof has it"),
    ("roof", "by", "only an extruded or arrow roof has it"),
    ("roof", "depth", "only an extruded or arrow roof has it"),
    ("roof", "mansard_h", "only a footprint roof has it"),
    ("roof", "mansard_deg", "only a footprint roof has it"),
    ("room", "outline", "walls close this room: move them"),
    ("curtain_wall", "lines", "set for one line at a time with the curtain tools"),
    ("curtain_wall", "mullion_lines", "set for one line at a time with the curtain tools"),
    ("mep_run", "domain", "a pipe stays a pipe: draw a run of the other kind"),
    ("mep_run", "dn", "a run without a material has no size list: set mep.row.material first, or the width"),
    ("comp", "x", HOSTED),
    ("comp", "y", HOSTED),
    ("comp", "z", HOSTED),
    ("comp", "host_wall", HOSTED),
    ("comp", "host_slab", HOSTED),
    ("comp", "host_ceiling", HOSTED),
    ("comp", "vals", "set the family parameters listed here one by one"),
    ("comp", "tilt", "use rotate_elements"),
    ("brace", "start", FOLLOWS),
    ("brace", "end", FOLLOWS),
    ("brace", "host_a", FOLLOWS),
    ("brace", "host_b", FOLLOWS),
    ("brace", "ref_a", FOLLOWS),
    ("brace", "ref_b", FOLLOWS),
    ("brace", "t_a", FOLLOWS),
    ("brace", "t_b", FOLLOWS),
    ("iso_footing", "ex", "computed from at and the column: set at"),
    ("iso_footing", "ey", "computed from at and the column: set at"),
    ("iso_footing", "frot", "computed from the column it follows"),
    ("iso_footing", "ftop", "computed from the column it follows"),
    ("strip_footing", "ftop", "computed from the wall it follows"),
    ("solid", "ifc_type", "a solid without a class has no type: set ifc_class first"),
    ("solid", "kind", "set height, or use the edit tools of the solid"),
    ("solid", "plane", "use move_elements and rotate_elements"),
    ("solid", "frame", "use move_elements and rotate_elements"),
    ("solid", "form", "set height, or use the edit tools of the solid"),
    ("solid", "def", "set height, or use the edit tools of the solid"),
    ("mass", "form", "set height, or use the mass edit tools"),
    ("mesh", "*", IMPORTED),
    ("analytical_adj", "*", "use the analysis panel of the member"),
    ("rebar_set", "host_kind", "bars stay in their host: place a new set in the other element"),
    ("rebar_set", "host", "bars stay in their host: place a new set in the other element"),
    ("rebar_set", "layout", "a set keeps its kind: place a new set of the other kind"),
    ("rebar_set", "shape", LONG),
    ("rebar_set", "leg", LONG),
    ("rebar_set", "pos", "only long bars and an area mesh have it"),
    ("rebar_set", "hook_a", "only bars and stirrups have it"),
    ("rebar_set", "hook_b", "only bars and stirrups have it"),
    ("rebar_set", "rule", STIRRUP),
    ("rebar_set", "end_zone", STIRRUP),
    ("rebar_set", "end_spacing", STIRRUP),
    ("rebar_set", "angle", AREA),
    ("rebar_set", "rtype2", AREA),
    ("rebar_set", "spacing2", AREA),
    ("rebar_set", "ax", FREE),
    ("rebar_set", "ay", FREE),
    ("rebar_set", "az", FREE),
    ("rebar_set", "bx", FREE),
    ("rebar_set", "by", FREE),
    ("rebar_set", "bz", FREE),
    ("anno", "view_kind", "a note stays in its view: draw it in the other view"),
    ("anno", "view_id", "a note stays in its view: draw it in the other view"),
    ("anno", "kind", "a note keeps its kind: draw the other one"),
    ("anno", "text_style", STYLE),
    ("anno", "line_style", STYLE),
    ("anno", "data", "set points and closed, or edit the note on the plan"),
];

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
