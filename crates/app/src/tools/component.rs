// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Component (CM) / equipment (ME): any family — from the project (loaded, modified,
//! programmatic, imported), the built-in library or the user's folder; click =
//! insert, Space = rotate 90°. The host follows the family's base: wall — nearest wall,
//! floor / ceiling — the one whose outline contains the point, face — wall nearby, else floor,
//! else ceiling. A roof carries every family but the wall and ceiling ones: the face clicked in 3D,
//! or in plan a roof of this level where no floor lies. Dragging a card from the library places via the same path (`place`).

use crate::fault::Said as _;
use std::sync::Arc;

use super::{Active, Rec};
use crate::editor::Editor;
use crate::grips::Kind as GKind;
use crate::interact::{HostHit, Prim, Target};
use ddc_geom::component::Hosting;
use ddc_geom::{v2, V2, V3};
use ddc_model::{CompHost, CompSpec};

/// A family type picked in the component library: dragged onto a view or armed in the tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub family: String,
    pub ty: String,
    /// Definition text for a family the project does not have yet.
    pub def: Option<Arc<str>>,
}

impl Pick {
    pub fn label(&self) -> String {
        format!("{} : {}", self.family, self.ty)
    }
}

/// Host hint from the view under the drop point (3D: the element hit).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostHint {
    /// Find the host in plan by the family's hosting.
    Auto,
    Wall(i64),
    Slab(i64),
    Ceiling(i64),
    Roof(i64),
}

/// "Family : Type" of every family the tool can place.
pub fn type_labels(ed: &Editor) -> Vec<String> {
    crate::complib::type_labels(&ed.model)
}


/// Wall nearest to `q` on the active level: (id, distance along its axis, distance to it).
fn nearest_wall(ed: &Editor, q: V2) -> Option<(i64, f64, f64)> {
    ed.walls
        .iter()
        .map(|w| {
            let (s, f, _) = w.foot(q);
            (w.id, s, (f - q).len())
        })
        .min_by(|x, y| x.2.total_cmp(&y.2))
}

/// Offsets of the right and the left face of a wall from its axis, along the left normal.
fn faces(ed: &Editor, w: &crate::editor::Wall) -> [f64; 2] {
    let t = ed.type_by_id(w.wall_type).map_or(0.0, |t| t.thickness());
    let right = ddc_model::wall_offset0_or_centred(w.offset0, t);
    [right, right + t]
}

fn inside(q: V2, ring: &[V2]) -> bool {
    super::layer::inside(q, ring)
}

/// Floor of the active level whose outline holds `q` (outside its holes).
fn slab_at(ed: &Editor, q: V2) -> Option<i64> {
    ed.slabs
        .iter()
        .find(|s| {
            s.rings.first().is_some_and(|o| inside(q, o))
                && !s.rings[1..].iter().chain(s.cuts.iter()).any(|h| inside(q, h))
        })
        .map(|s| s.id)
}

/// Ceiling of level `level` whose outline holds `q`.
fn ceiling_at(ed: &Editor, level: i64, q: V2) -> Option<i64> {
    let mut st = ed
        .model
        .sql()
        .prepare_cached(
            "SELECT v.ceiling, v.x, v.y FROM ceiling_vertex v JOIN ceiling c ON c.id=v.ceiling \
             WHERE c.level=?1 AND v.ring=0 ORDER BY v.ceiling, v.idx",
        )
        .ok()?;
    let rows: Vec<(i64, f64, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    let mut rings: Vec<(i64, Vec<V2>)> = vec![];
    for (id, x, y) in rows {
        match rings.last_mut() {
            Some((c, r)) if *c == id => r.push(v2(x, y)),
            _ => rings.push((id, vec![v2(x, y)])),
        }
    }
    rings.into_iter().find(|(_, r)| inside(q, r)).map(|(id, _)| id)
}

/// How close (m) a face-hosted family must be to a wall to sit on it.
const FACE_WALL: f64 = 0.3;

/// A roof higher than this (m) above its level is over the heads of what stands there.
const LOW_ROOF: f64 = 1.0;

/// Roof of `level` a floor family stands on at `q`: one built on the level, not over it.
fn low_roof_at(ed: &Editor, level: i64, q: V2) -> Option<i64> {
    let (id, _) = ed.model.roof_over(level, q.x, q.y).ok()??;
    (ed.model.roof(id).ok()?.offset <= LOW_ROOF).then_some(id)
}

/// Instance at plan point `q` of the active level: the host by the family's hosting (or the
/// element `hint` names), rotation `rotation`. Error: catalog key of the reason.
pub fn spec_for(
    ed: &Editor,
    level: i64,
    rotation: f64,
    q: V2,
    fam: &str,
    hint: HostHint,
) -> Result<CompSpec, &'static str> {
    spec_for_def(ed, level, rotation, q, fam, hint, None)
}

/// [`spec_for`] for a family the project may not have yet: hosting then comes from `def`.
pub fn spec_for_def(
    ed: &Editor,
    level: i64,
    rotation: f64,
    q: V2,
    fam: &str,
    hint: HostHint,
    def: Option<&str>,
) -> Result<CompSpec, &'static str> {
    let mut s = CompSpec::at(level, 0, q.x, q.y);
    s.rotation = rotation;
    // on the wall face the point is on, its back to the wall (family +y points off the face)
    let on_wall = |s: &mut CompSpec, id: i64| -> Result<(), &'static str> {
        let st = crate::interact::host::wall_of(ed, id).ok_or("tool.err.no_host")?;
        let w = &st.wall;
        s.level = st.level;
        let (along, f, u) = w.foot(q);
        let [lo, hi] = faces(ed, w);
        let right = u.cross(q - f) < (lo + hi) / 2.0;
        s.host = CompHost::Wall(id);
        s.at = (along, if right { lo } else { hi }, 0.0);
        s.rotation = if right { std::f64::consts::PI } else { 0.0 };
        Ok(())
    };
    let h = match crate::complib::family_of(&ed.model, fam) {
        Some(f) => f.hosting,
        None => def
            .and_then(|d| ddc_geom::component::Family::parse(d).ok())
            .map_or(Hosting::None, |f| f.hosting),
    };
    let on_roof = |s: &mut CompSpec, id: i64| {
        s.host = CompHost::roof(id);
        // the turn counts from the eaves: x along them, y up the slope
        s.rotation = rotation + ed.model.roof_seat(id, q.x, q.y).map_or(0.0, |r| r.along());
    };
    match (h, hint) {
        (Hosting::None | Hosting::Floor | Hosting::Face, HostHint::Roof(id)) => on_roof(&mut s, id),
        (Hosting::Wall | Hosting::Face, HostHint::Wall(id)) => on_wall(&mut s, id)?,
        (Hosting::Wall, _) => {
            let (id, _, _) = nearest_wall(ed, q).ok_or("tool.err.no_host")?;
            on_wall(&mut s, id)?;
        }
        (Hosting::Floor | Hosting::Face, HostHint::Slab(id)) => s.host = CompHost::Floor(id),
        (Hosting::Ceiling | Hosting::Face, HostHint::Ceiling(id)) => {
            s.host = CompHost::Ceiling(id)
        }
        (Hosting::Floor, _) => {
            if let Some(id) = slab_at(ed, q) {
                s.host = CompHost::Floor(id);
            } else if let Some(id) = low_roof_at(ed, level, q) {
                on_roof(&mut s, id);
            }
        }
        (Hosting::Ceiling, _) => {
            if let Some(id) = ceiling_at(ed, level, q) {
                s.host = CompHost::Ceiling(id);
            }
        }
        (Hosting::Face, _) => match nearest_wall(ed, q) {
            Some((id, _, d)) if d <= FACE_WALL => on_wall(&mut s, id)?,
            _ => {
                if let Some(id) = slab_at(ed, q) {
                    s.host = CompHost::Floor(id);
                } else if let Some(id) = low_roof_at(ed, level, q) {
                    on_roof(&mut s, id);
                } else if let Some(id) = ceiling_at(ed, level, q) {
                    s.host = CompHost::Ceiling(id);
                }
            }
        },
        (Hosting::None, _) => {}
    }
    Ok(s)
}

/// Instance placement at a plan point, given the family and host; in 3D the face under the
/// pointer (`Active::face`) names the host and the height.
pub fn spec_at(ed: &Editor, a: &Active, q: V2, fam: &str) -> Result<CompSpec, String> {
    let mut s = spec_for(ed, a.level, a.rotation(), q, fam, face_hint(a.face)).map_err(|k| a.t(k))?;
    let ty = a.type_name().split_once(" : ").map(|t| t.1);
    lift(ed, &mut s, a.face, a.elevation, ty.and_then(|ty| body_box(ed, fam, ty)));
    Ok(s)
}

/// The library text of `fam`, a family the project does not have, and what loading it builds.
pub(crate) fn unloaded(ed: &Editor, fam: &str) -> Option<(Arc<str>, Vec<ddc_model::FamilyChecks>)> {
    let items = crate::fam_pick::list(&ed.model, ed.cache_key(), crate::fam_pick::Scope::All);
    let def = items.iter().find(|i| i.family == fam)?.def.clone()?;
    let checks = crate::family_load::new_family(&ed.model, fam, &def);
    Some((def, checks))
}

/// Where a click put an instance of a family that is still checked. The host is found at the
/// click: the tool, the level and the view may be others when the instance is written.
#[derive(Clone)]
pub(crate) struct Spot {
    s: CompSpec,
    face: Option<HostHit>,
}

impl Spot {
    pub fn of(ed: &Editor, a: &Active, q: V2, fam: &str) -> Option<Spot> {
        let mut s = spec_for(ed, a.level, a.rotation(), q, fam, face_hint(a.face)).ok()?;
        lift(ed, &mut s, a.face, a.elevation, None);
        Some(Spot { s, face: a.face })
    }

    /// The rows of the project the placement names.
    pub fn rows(&self) -> [(&'static str, i64); 2] {
        let host = match self.s.host {
            CompHost::Wall(w) => ("wall", w),
            CompHost::Floor(f) => ("slab", f),
            CompHost::Ceiling(c) => ("ceiling", c),
            CompHost::Roof { id, .. } => ("roof", id),
            CompHost::None => ("level", self.s.level),
        };
        [("level", self.s.level), host]
    }

    /// The placement, now that the size of the body is known.
    pub fn spec(&self, ed: &Editor, fam: &str, ty: &str) -> CompSpec {
        let mut s = self.s.clone();
        if let Some(o) = self.face.and_then(|f| by_wall(s.host, f, body_box(ed, fam, ty))) {
            (s.at.0, s.at.1) = (o.x, o.y);
        }
        s
    }
}

/// A click with a library family that is still checked: `true`, the instance follows by itself.
pub(crate) fn click_waits(ed: &Editor, a: &Active, q: V2) -> bool {
    let Some((fam, ty)) = a.type_name().split_once(" : ") else { return false };
    let Some((def, checks)) = unloaded(ed, fam) else { return false };
    let Some(at) = Spot::of(ed, a, q, fam) else { return false };
    let (f, t) = (fam.to_string(), ty.to_string());
    crate::family_load::later_on(&ed.model, &at.rows(), fam, checks, move |ed| {
        let s = at.spec(ed, &f, &t);
        let made = ed.apply_ext(add_op(f, t, Some(def), s));
        let made = made.map_err(|e| format!("{}: {e}", crate::tr("tool.err.model", &[]), e = e.in_words()));
        said(ed, made, "tool.component");
    })
}

/// Status of an instance written after its click.
pub(crate) fn said(ed: &mut Editor, made: Result<(), String>, what: &str) {
    ed.status = Some(match made {
        Ok(()) => crate::tr("tool.done", &[("what", &crate::tr(what, &[]))]),
        Err(e) => e,
    });
    ed.tool.layer.sync(&ed.model, ed.level, ed.revision, ed.hosted);
}

/// What the tool would place at `q`: [`spec_at`], at the tool's elevation for MEP devices.
pub fn tool_spec(ed: &Editor, a: &Active, q: V2, fam: &str) -> Result<CompSpec, String> {
    let mut s = spec_at(ed, a, q, fam)?;
    if a.kind.is_mep_point() {
        s.at.2 = a.opts.z;
    }
    Ok(s)
}

/// Host named by a face under a 3D pointer: a wall by its side, a floor by its top, a ceiling
/// by its underside, a roof by its upper side; anything else leaves the host to the family's hosting.
pub fn face_hint(f: Option<HostHit>) -> HostHint {
    match f.map(|h| (h.target, h.n.z)) {
        Some((Target::Elem(GKind::Wall, id), nz)) if nz.abs() < 0.5 => HostHint::Wall(id),
        Some((Target::Elem(GKind::Slab, id), nz)) if nz > 0.5 => HostHint::Slab(id),
        Some((Target::Elem(GKind::Ceiling, id), nz)) if nz < -0.5 => HostHint::Ceiling(id),
        Some((Target::Elem(GKind::Roof, id), nz)) if nz > 0.01 => HostHint::Roof(id),
        _ => HostHint::Auto,
    }
}

/// Clicked this close (m) above a wall's base, a wall-hosted instance sits on the base.
const ON_BASE: f64 = 0.15;

/// Side and height from a face under a 3D pointer: on the wall side clicked (a snap onto the
/// axis keeps it), the height above its base; a free instance on a face looking up (a table, a
/// step, a floor above the level) stands on it; one not hosted by the wall clicked stands
/// against it, its back (the +y side of its body `bx`) to the face, its front facing out.
fn lift(ed: &Editor, s: &mut CompSpec, f: Option<HostHit>, level_z: f64, bx: Option<[V3; 2]>) {
    let Some(f) = f else { return };
    let mm = |v: f64| (v * 1000.0).round() / 1000.0;
    match (s.host, f.target) {
        (CompHost::Wall(id), Target::Elem(GKind::Wall, w)) if w == id => {
            let Some(st) = crate::interact::host::wall_of(ed, id) else { return };
            let w = &st.wall;
            if f.n.z.abs() < 0.5 {
                let right = w.station(s.at.0).1.cross(v2(f.n.x, f.n.y)) < 0.0;
                let [lo, hi] = faces(ed, w);
                s.at.1 = if right { lo } else { hi };
                s.rotation = if right { std::f64::consts::PI } else { 0.0 };
            }
            let h = f.p.z - (st.elevation + w.base_offset);
            s.at.2 = if h < ON_BASE { 0.0 } else { mm(h.min(w.height)) };
        }
        (CompHost::None, _) if f.n.z > 0.7 => s.at.2 = mm(f.p.z - level_z),
        (host, _) => {
            if let Some(o) = by_wall(host, f, bx) {
                (s.at.0, s.at.1) = (o.x, o.y);
                s.rotation += face_dir(f).x.atan2(-face_dir(f).y);
            }
        }
    }
}

/// The way a wall face looks, in plan.
fn face_dir(f: HostHit) -> V2 {
    v2(f.n.x, f.n.y) * (1.0 / v2(f.n.x, f.n.y).len().max(1e-12))
}

/// Plan point of an instance the clicked wall does not host, its back (`bx`) against the face.
fn by_wall(host: CompHost, f: HostHit, bx: Option<[V3; 2]>) -> Option<V2> {
    let side = matches!(host, CompHost::None | CompHost::Floor(_))
        && matches!(f.target, Target::Elem(GKind::Wall, _))
        && f.n.z.abs() < 0.5;
    let mm = |v: f64| (v * 1000.0).round() / 1000.0;
    let o = v2(f.p.x, f.p.y) + face_dir(f) * bx.map_or(0.0, |b| b[1].y);
    side.then(|| v2(mm(o.x), mm(o.y)))
}

/// Body box of a family type in its own frame (cached per type; rebuilt when the model changes).
fn body_box(ed: &Editor, fam: &str, ty: &str) -> Option<[V3; 2]> {
    type Cache = (u64, std::collections::HashMap<(String, String), Option<[V3; 2]>>);
    thread_local!(static BOXES: std::cell::RefCell<Cache> = Default::default());
    // nothing is built in the window while the family is still checked
    if crate::family_load::pending(fam) {
        return None;
    }
    BOXES.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != ed.revision {
            *c = (ed.revision, Default::default());
        }
        *c.1.entry((fam.to_string(), ty.to_string())).or_insert_with(|| {
                let f = crate::complib::family_of(&ed.model, fam)?;
                let known = crate::complib::def_of(&ed.model, fam)
                    .and_then(|d| ddc_model::family_box(&d, &f, f.type_values(ty)?));
                if known.is_some() {
                    return known;
                }
                let r = f.resolve(f.type_values(ty)?, &[]).ok()?;
                Some(f.build(&r, ddc_geom::component::Lod::Medium).ok()?.bbox)
            })
    })
}

/// Ghost of the instance the component or device tool would place at its cursor: the type's
/// body box at the placement (side and height on a wall, the face it stands on in 3D), drawn
/// by every view. `None` before the pointer came in or when the type is no family.
pub fn ghost(ed: &Editor, a: &Active) -> Option<Prim> {
    if !a.seen {
        return None;
    }
    let (fam, ty) = a.type_name().split_once(" : ")?;
    let s = tool_spec(ed, a, a.cur, fam).ok()?;
    let [lo, hi] = body_box(ed, fam, ty)?;
    if let CompHost::Roof { id, plumb } = s.host {
        let plumb = plumb.unwrap_or_else(|| crate::complib::family_of(&ed.model, fam).is_some_and(|f| f.plumb));
        let m = ed.model.roof_seat(id, s.at.0, s.at.1)?.place(s.at, s.rotation, plumb).matrix();
        let at = |x: f64, y: f64, z: f64| V3 {
            x: m[0] * x + m[1] * y + m[2] * z + m[3],
            y: m[4] * x + m[5] * y + m[6] * z + m[7],
            z: m[8] * x + m[9] * y + m[10] * z + m[11],
        };
        // one line through every edge of the box
        let c = |i: usize, top: bool| {
            let (x, y) = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)][i % 4];
            at(x, y, if top { hi.z } else { lo.z })
        };
        let mut pts: Vec<V3> = (0..=4).map(|i| c(i, false)).collect();
        for i in 0..4 {
            pts.extend([c(i, true), c(i + 1, true), c(i + 1, false)]);
        }
        return Some(Prim::Polyline { pts, closed: false, style: crate::interact::Style::Line });
    }
    let (o, z, rot) = match s.host {
        CompHost::Wall(id) => {
            let st = crate::interact::host::wall_of(ed, id)?;
            let w = &st.wall;
            let (o, u) = w.station(s.at.0);
            let n = v2(-u.y, u.x);
            (o + n * s.at.1, st.elevation + w.base_offset + s.at.2, u.y.atan2(u.x) + s.rotation)
        }
        // a floor or ceiling clicked in 3D: the face itself; else the level
        _ => {
            let face = a.face.filter(|f| match (s.host, face_hint(Some(*f))) {
                (CompHost::Floor(h), HostHint::Slab(id)) | (CompHost::Ceiling(h), HostHint::Ceiling(id)) => h == id,
                _ => false,
            });
            let base = face.map_or(a.elevation, |f| f.p.z);
            (v2(s.at.0, s.at.1), base + s.at.2, s.rotation)
        }
    };
    let (sn, cs) = rot.sin_cos();
    let ring = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)]
        .iter()
        .map(|&(x, y)| o + v2(x * cs - y * sn, x * sn + y * cs))
        .collect();
    Some(Prim::Prism { ring, z0: z + lo.z, z1: z + hi.z })
}

/// The family is loaded when the project does not have it (from `def`, else the built-in
/// library or the user folder), then the instance of type `ty` is added at `s`. Model ops made.
fn add_to(
    m: &mut ddc_model::Model,
    fam: &str,
    ty: &str,
    def: Option<&str>,
    s: &CompSpec,
) -> Result<usize, ddc_model::Error> {
    let had = m.family_id(fam)?;
    let count = m.families()?.len();
    let fid = match had {
        Some(id) => id,
        None => {
            let d = match def {
                Some(d) => d.to_string(),
                None => crate::complib::def_of(m, fam)
                    .ok_or_else(|| ddc_model::Error::Invalid(format!("no family {fam}")))?,
            };
            crate::fam_pick::ensure_family(m, fam, &d)?
        }
    };
    let tid = m
        .comp_type_id(fid, ty)?
        .ok_or_else(|| ddc_model::Error::Invalid(format!("no type {ty}")))?;
    let spec = CompSpec { ctype: tid, ..s.clone() };
    // at the storey's own height a click on a pipe means the pipe above it
    m.mep_add_component(&spec, spec.at.2.abs() < 1e-9)?;
    crate::fam_pick::note_used(fam, ty);
    Ok(if m.families()?.len() == count { 1 } else { 2 })
}

fn add_op(fam: String, ty: String, def: Option<Arc<str>>, s: CompSpec) -> Rec {
    Rec::new("component", move |m| add_to(m, &fam, &ty, def.as_deref(), &s))
}

pub fn rec(ed: &Editor, a: &Active, q: V2) -> Result<Rec, String> {
    let label = a.type_name().to_string();
    let (fam, ty) = label
        .split_once(" : ")
        .map(|(f, t)| (f.to_string(), t.to_string()))
        .ok_or_else(|| a.t("tool.err.no_library"))?;
    let s = spec_at(ed, a, q, &fam)?;
    Ok(add_op(fam, ty, None, s))
}

/// Places `pick` at plan point `q` of the active level (a drop from the library), one undo step.
/// Err: the reason in the UI language.
pub fn place(ed: &mut Editor, pick: &Pick, q: V2, hint: HostHint) -> Result<(), String> {
    place_at(ed, pick, q, hint, None)
}

/// [`place`] onto the face under a 3D pointer (height on a wall, standing on a face). `Ok` too
/// while a library family is still checked: the instance follows, a refusal goes to the status.
pub fn place_at(ed: &mut Editor, pick: &Pick, q: V2, hint: HostHint, face: Option<HostHit>) -> Result<(), String> {
    let mut s = spec_for_def(ed, ed.level, 0.0, q, &pick.family, hint, pick.def.as_deref()).map_err(|k| crate::tr(k, &[]))?;
    lift(ed, &mut s, face, ed.elevation, None);
    let at = Spot { s, face };
    let def = pick.def.clone().or_else(|| unloaded(ed, &pick.family).map(|u| u.0));
    let checks = def.map_or_else(Vec::new, |d| crate::family_load::new_family(&ed.model, &pick.family, &d));
    let (p, held) = (pick.clone(), at.clone());
    let go = move |ed: &mut Editor| {
        if let Err(e) = put(ed, &p, &held) {
            ed.status = Some(e);
        }
    };
    if crate::family_load::later_on(&ed.model, &at.rows(), &pick.family, checks, go) {
        return Ok(());
    }
    put(ed, pick, &at)
}

fn put(ed: &mut Editor, pick: &Pick, at: &Spot) -> Result<(), String> {
    let s = at.spec(ed, &pick.family, &pick.ty);
    let p = pick.clone();
    let op = crate::editor::OpFn(Arc::new(move |m: &mut ddc_model::Model| {
        add_to(m, &p.family, &p.ty, p.def.as_deref(), &s).map(|_| ())
    }));
    ed.run_op(op).map_err(|e| e.to_string())
}

/// Arms the Component tool with `pick` (double-click in the library).
pub fn arm_with(ed: &mut Editor, pick: &Pick, lang: ddc_ui::Lang) {
    super::arm(ed, super::Kind::Component, lang);
    let want = pick.label();
    if let Some(a) = ed.model_tool_mut() {
        if !a.types.contains(&want) {
            a.types.insert(0, want.clone());
        }
        a.opts.ty = a.types.iter().position(|t| *t == want).unwrap_or(0);
    }
    if let Some(d) = &pick.def {
        crate::family_load::warm(ed, &pick.family, d);
    }
}
