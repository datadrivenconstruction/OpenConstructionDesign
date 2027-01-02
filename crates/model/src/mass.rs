// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! In-place forms and solids: the construction history (`Form`) is stored as a JSON tree and evaluated
//! into `ddc_geom::csg::Body`. Voids (`void`) cut the elements they are joined to.
//! Geometry join `geom_join`: the winner cuts the loser (ordered by category priority,
//! changeable). Face-hosted elements (`mass_host`) are updated when the form is edited.
//! Face paint `mass_paint`, form floors `mass_qty` (derived).
//!
//! Face tags are `ftag(history operation, face)`: an element binding stores the tag and the kind
//! of the operation that created it, so a vanished face is never replaced by another one.

use ddc_geom::csg::{ftag, tag_op, Body, BoolOp, LOCAL_BITS};
use ddc_geom::poly;
use ddc_geom::{mass as gm, v2, v3, Tol, V2, V3};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use serde_json::{json, Value};

use crate::ops::Inv;
use crate::phases::{PhaseIndex, PhaseStatus};
use crate::structure::ColumnCut;
use crate::{CurtainSpec, Error, GridLines, LineSections, Model, MullionSection, RoofKind};
use crate::{RoofSpec, SlabSpec, WallSpec};

mod pieces;
pub use pieces::{CutPiece, CutPieces};

/// A refusal the app says in the person's language: its message key and the engine's words.
fn why(key: &'static str, en: impl Into<String>) -> Error {
    crate::FieldErr::Form { key, en: en.into(), max: 0.0 }.into()
}

fn refuse<T>(key: &'static str, en: &str) -> Result<T, Error> {
    Err(why(key, en))
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

pub(crate) const TOL: Tol = Tol {
    length: 1e-7,
    angle: 1e-9,
};

/// Oldest format that reads a [`Form::Placed`].
pub(crate) const TURNED_READER: i64 = 65;
/// SQL test for a form history that holds one.
pub(crate) const IS_TURNED: &str = r#"(instr(form,'"k":"placed"')>0 OR instr(form,'"k":"solid"')>0)"#;

/// Oldest format that reads a chamfered or rounded body inside a [`Form::Solid`].
const EDGED_READER: i64 = 66;
const IS_EDGED: &str = r#"instr(form,'"kind":"edged"')>0"#;

fn edged_claim_sql() -> String {
    let v = EDGED_READER;
    format!("UPDATE meta SET value={v} WHERE key='min_reader' AND CAST(value AS INTEGER)<{v}")
}

/// Schema step 65: a file that comes to hold a turned form raises its `min_reader`, since an
/// older build cannot read that form. Triggers, so that every way a row arrives makes the claim.
pub(crate) fn turned_migrate(db: &Connection) -> Result<(), Error> {
    let when = IS_TURNED.replace("form,", "NEW.form,");
    let claim = format!("BEGIN {}; END", turned_claim_sql());
    db.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS mass_turned_new AFTER INSERT ON mass WHEN {when} {claim};
         CREATE TRIGGER IF NOT EXISTS mass_turned_set AFTER UPDATE OF form ON mass WHEN {when} {claim};"
    ))?;
    let when = IS_EDGED.replace("form,", "NEW.form,");
    let claim = format!("BEGIN {}; END", edged_claim_sql());
    db.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS mass_edged_new AFTER INSERT ON mass WHEN {when} {claim};
         CREATE TRIGGER IF NOT EXISTS mass_edged_set AFTER UPDATE OF form ON mass WHEN {when} {claim};"
    ))?;
    Ok(())
}

fn turned_claim_sql() -> String {
    let v = TURNED_READER;
    format!("UPDATE meta SET value={v} WHERE key='min_reader' AND CAST(value AS INTEGER)<{v}")
}

/// Claims [`TURNED_READER`] for a file that already holds turned forms.
pub(crate) fn turned_claim(db: &Connection) -> Result<(), Error> {
    db.execute(&format!("{} AND EXISTS(SELECT 1 FROM mass WHERE {IS_TURNED})", turned_claim_sql()), [])?;
    db.execute(&format!("{} AND EXISTS(SELECT 1 FROM mass WHERE {IS_EDGED})", edged_claim_sql()), [])?;
    Ok(())
}

/// Form construction history (coordinates are from the form level, meters).
#[derive(Clone, Debug, PartialEq)]
pub enum Form {
    /// A solid body in its own frame (revolve, sweep, extrusion with holes), so that it can cut
    /// and be cut; the same surface as the solid element of that form.
    Solid {
        def: ddc_geom::gsolid::Form,
        frame: ddc_geom::gsolid::Frame,
    },
    /// `base` turned as one rigid body: its axes become x, y and x × y, its origin `o`.
    Placed {
        base: Box<Form>,
        o: (f64, f64, f64),
        x: (f64, f64, f64),
        y: (f64, f64, f64),
    },
    Cuboid {
        lo: (f64, f64, f64),
        hi: (f64, f64, f64),
    },
    /// `ids` are stable contour edge numbers (empty = 0..n): an edge's side is face `2 + id`.
    Extrude {
        ring: Vec<(f64, f64)>,
        z0: f64,
        h: f64,
        ids: Vec<u32>,
    },
    /// Profile (r, z) revolved about the vertical through `axis`.
    Revolve {
        profile: Vec<(f64, f64)>,
        axis: (f64, f64),
        angle: f64,
        seg: usize,
        ids: Vec<u32>,
    },
    Sweep {
        profile: Vec<(f64, f64)>,
        path: Vec<(f64, f64, f64)>,
        ids: Vec<u32>,
    },
    /// `ids` are edge numbers per section, one shared number space (empty = sequential).
    Blend {
        sections: Vec<(Vec<(f64, f64)>, f64)>,
        ids: Vec<Vec<u32>>,
    },
    SweptBlend {
        p0: Vec<(f64, f64)>,
        p1: Vec<(f64, f64)>,
        path: Vec<(f64, f64, f64)>,
        ids: Vec<u32>,
    },
    Bool {
        op: BoolOp,
        a: Box<Form>,
        b: Box<Form>,
    },
    /// `keys` are the numbers of new side faces by neighbouring faces ([`gm::FaceKeys`]),
    /// recorded when the form is saved.
    PushPull {
        base: Box<Form>,
        face: u32,
        d: f64,
        keys: Vec<[u32; 4]>,
    },
    Chamfer {
        base: Box<Form>,
        faces: (u32, u32),
        d: f64,
    },
    Fillet {
        base: Box<Form>,
        faces: (u32, u32),
        r: f64,
        seg: usize,
    },
    Shell {
        base: Box<Form>,
        t: f64,
        open: Vec<u32>,
        keys: Vec<[u32; 4]>,
    },
    Offset {
        base: Box<Form>,
        faces: Vec<u32>,
        d: f64,
        keys: Vec<[u32; 4]>,
    },
    /// Translation of the whole form (face tags are preserved).
    Move { base: Box<Form>, d: (f64, f64, f64) },
    SplitFace {
        base: Box<Form>,
        face: u32,
        at: (f64, f64, f64),
        n: (f64, f64, f64),
    },
    /// Parametric feature timeline (`feature_tl`): takes one op per node id ever given, its
    /// faces are `ftag(op before it + node id, k)`.
    Timeline(Box<ddc_geom::feature::Timeline>),
    /// Push/pull of a loop drawn on a face (empty loop: the whole face) to a target that is
    /// re-evaluated with the history (a moved target face moves the push).
    PushTo {
        base: Box<Form>,
        face: u32,
        region: Vec<(f64, f64, f64)>,
        to: PushGoal,
        keys: Vec<[u32; 4]>,
    },
    /// Fillets (`round`) or chamfers of several edges (face pairs) in one step.
    Blends {
        base: Box<Form>,
        edges: Vec<(u32, u32)>,
        round: bool,
        size: f64,
        seg: usize,
    },
    /// Faces turned about the neutral plane (point `at`, normal `pull`) by `angle` radians.
    Draft {
        base: Box<Form>,
        faces: Vec<u32>,
        at: (f64, f64, f64),
        pull: (f64, f64, f64),
        angle: f64,
    },
}

/// Target of [`Form::PushTo`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PushGoal {
    Dist(f64),
    Face(u32),
    Point((f64, f64, f64)),
    Through,
}

impl PushGoal {
    pub(crate) fn geom(self) -> gm::PushTarget {
        match self {
            PushGoal::Dist(d) => gm::PushTarget::Dist(d),
            PushGoal::Face(t) => gm::PushTarget::Face(t),
            PushGoal::Point(p) => gm::PushTarget::Point(t3(p)),
            PushGoal::Through => gm::PushTarget::Through,
        }
    }

    fn to_json(self) -> Value {
        match self {
            PushGoal::Dist(d) => json!({ "d": d }),
            PushGoal::Face(t) => json!({ "face": t }),
            PushGoal::Point(p) => json!({ "pt": [p.0, p.1, p.2] }),
            PushGoal::Through => json!({ "through": true }),
        }
    }

    fn from_json(v: &Value) -> Option<PushGoal> {
        if let Some(d) = v.get("d").and_then(Value::as_f64) {
            return Some(PushGoal::Dist(d));
        }
        if let Some(t) = v.get("face").and_then(Value::as_u64) {
            return u32::try_from(t).ok().map(PushGoal::Face);
        }
        if let Some(a) = v.get("pt").and_then(Value::as_array) {
            let c: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
            return (c.len() == 3 && a.len() == 3).then(|| PushGoal::Point((c[0], c[1], c[2])));
        }
        (v.get("through").and_then(Value::as_bool) == Some(true)).then_some(PushGoal::Through)
    }
}

fn p2(v: &[(f64, f64)]) -> Vec<V2> {
    v.iter().map(|p| v2(p.0, p.1)).collect()
}
fn p3(v: &[(f64, f64, f64)]) -> Vec<V3> {
    v.iter().map(|p| v3(p.0, p.1, p.2)).collect()
}
fn t3(p: (f64, f64, f64)) -> V3 {
    v3(p.0, p.1, p.2)
}

fn take(next: &mut u32) -> u32 {
    let op = *next;
    *next += 1;
    op
}

fn ids_or(ids: &[u32], n: usize) -> Vec<u32> {
    if ids.is_empty() {
        (0..n as u32).collect()
    } else {
        ids.to_vec()
    }
}

/// Edge numbers of the blend sections (sequential by default, as in `gm::blend_ids`).
fn blend_ids_or(sections: &[(Vec<(f64, f64)>, f64)], ids: &[Vec<u32>]) -> Vec<Vec<u32>> {
    let mut off = 0u32;
    sections
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let n = s.0.len() as u32;
            let r = match ids.get(i).filter(|x| !x.is_empty()) {
                Some(x) => x.clone(),
                None => (off..off + n).collect(),
            };
            off += n;
            r
        })
        .collect()
}

/// Edge numbers of a new contour from the old one: an edge with the same endpoints keeps its number; with
/// the same edge count, a non-matching edge takes its position's number (vertex shift); others are new.
fn match_ids(ring: &[(f64, f64)], old: &[(f64, f64)], old_ids: &[u32], next: &mut u32) -> Vec<u32> {
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    let (n, m) = (ring.len(), old.len());
    let mut out: Vec<Option<u32>> = (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            (0..m)
                .find(|&j| same(a, old[j]) && same(b, old[(j + 1) % m]))
                .and_then(|j| old_ids.get(j).copied())
        })
        .collect();
    if n == m {
        for i in 0..n {
            if out[i].is_none() {
                let id = old_ids.get(i).copied();
                if id.is_some() && !out.contains(&id) {
                    out[i] = id;
                }
            }
        }
    }
    out.into_iter()
        .map(|x| {
            x.unwrap_or_else(|| {
                *next += 1;
                *next - 1
            })
        })
        .collect()
}

/// Cache of solids by form history (JSON): editing one form does not recompute the others, and
/// previewing and displaying one form do not repeat the CSG.
static EVAL_CACHE: std::sync::Mutex<Vec<(String, Body)>> = std::sync::Mutex::new(Vec::new());
const EVAL_CACHE_CAP: usize = 64;

fn cache_get(key: &str) -> Option<Body> {
    let mut c = EVAL_CACHE.lock().ok()?;
    let i = c.iter().position(|e| e.0 == key)?;
    let e = c.remove(i);
    let b = e.1.clone();
    c.push(e);
    Some(b)
}

/// Frozen histories by the history they were frozen from (JSON), so a history frozen on a
/// worker is not frozen again when the model operation writes it.
static FROZEN_CACHE: std::sync::Mutex<Vec<(String, Form)>> = std::sync::Mutex::new(Vec::new());

fn frozen_get(key: &str) -> Option<Form> {
    let c = FROZEN_CACHE.lock().ok()?;
    c.iter().find(|e| e.0 == key).map(|e| e.1.clone())
}

fn frozen_put(key: String, f: &Form) {
    if let Ok(mut c) = FROZEN_CACHE.lock() {
        c.retain(|e| e.0 != key);
        if c.len() >= EVAL_CACHE_CAP {
            c.remove(0);
        }
        c.push((key, f.clone()));
    }
}

fn cache_put(key: String, b: &Body) {
    if let Ok(mut c) = EVAL_CACHE.lock() {
        c.retain(|e| e.0 != key);
        if c.len() >= EVAL_CACHE_CAP {
            c.remove(0);
        }
        c.push((key, b.clone()));
    }
}

impl Form {
    pub fn base(self) -> Box<Form> {
        Box::new(self)
    }

    /// The form's solid; an error if an operation found no face/edge, or the solid is empty, not closed or
    /// non-manifold. Face tags are `ftag(operation, face)`; operations are numbered by a
    /// bottom-up tree walk (numbers do not change when parameters are edited or steps are appended).
    /// The result is cached by history (a process-wide cache).
    pub fn eval(&self) -> Result<Body, Error> {
        let key = self.to_json().to_string();
        if let Some(b) = cache_get(&key) {
            return Ok(b);
        }
        let mut f = self.clone();
        let b = f.eval_checked()?;
        cache_put(key, &b);
        Ok(b)
    }

    /// History with the numbers of new faces recorded (this is how it is saved: an edit lower in the
    /// history does not renumber faces above it).
    pub fn frozen(&self) -> Result<Form, Error> {
        let key = self.to_json().to_string();
        if let Some(f) = frozen_get(&key) {
            // the solid of a cached history is still in the body cache (same capacity, used
            // together); after an eviction `eval` recomputes it
            return Ok(f);
        }
        let mut f = self.clone();
        let b = f.eval_checked()?;
        cache_put(f.to_json().to_string(), &b);
        frozen_put(key, &f);
        Ok(f)
    }

    /// What `add_mass` (`old` = `None`) and `update_mass` do to a new history before writing it:
    /// inherit the face numbers of `old`, then freeze. Pure, so it can run on a worker under a
    /// cancel token; the result warms the caches the model operation then reads.
    pub fn prepared(&self, old: Option<&Form>) -> Result<Form, Error> {
        let mut f = self.clone();
        if let Some(o) = old {
            f.inherit(o);
        }
        f.frozen()
    }

    fn eval_checked(&mut self) -> Result<Body, Error> {
        let mut next = 1;
        let b = self.eval_at(&mut next)?;
        // any step may have left a kernel loop early: the result is not cached or returned
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        if b.is_empty() {
            return invalid("form is empty");
        }
        b.validate(TOL)
            .map_err(|e| Error::Invalid(format!("form body: {e}")))?;
        Ok(b)
    }

    /// Operation kind by number (to check that a face was created by the same operation).
    pub fn op_kinds(&self) -> Vec<&'static str> {
        let mut out = vec![];
        self.walk(&mut out);
        out
    }

    fn walk(&self, out: &mut Vec<&'static str>) {
        match self {
            Form::Bool { a, b, .. } => {
                a.walk(out);
                b.walk(out);
            }
            Form::PushPull { base, .. }
            | Form::Chamfer { base, .. }
            | Form::Fillet { base, .. }
            | Form::Shell { base, .. }
            | Form::Offset { base, .. }
            | Form::Move { base, .. }
            | Form::Placed { base, .. }
            | Form::SplitFace { base, .. }
            | Form::PushTo { base, .. }
            | Form::Blends { base, .. }
            | Form::Draft { base, .. } => base.walk(out),
            Form::Timeline(t) => return crate::feature_tl::walk(t, out),
            _ => {}
        }
        out.push(self.kind());
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Form::Cuboid { .. } => "cuboid",
            Form::Extrude { .. } => "extrude",
            Form::Revolve { .. } => "revolve",
            Form::Sweep { .. } => "sweep",
            Form::Blend { .. } => "blend",
            Form::SweptBlend { .. } => "swept_blend",
            Form::Bool { .. } => "bool",
            Form::PushPull { .. } => "push_pull",
            Form::Chamfer { .. } => "chamfer",
            Form::Fillet { .. } => "fillet",
            Form::Shell { .. } => "shell",
            Form::Offset { .. } => "offset",
            Form::SplitFace { .. } => "split_face",
            Form::Move { .. } => "move",
            Form::Placed { .. } => "placed",
            Form::Solid { .. } => "solid",
            Form::PushTo { .. } => "push_to",
            Form::Blends { .. } => "blends",
            Form::Draft { .. } => "draft",
            Form::Timeline(_) => "timeline",
        }
    }

    /// Root operation number (= number of operations in the tree).
    pub fn root_op(&self) -> u32 {
        self.op_kinds().len() as u32
    }

    /// Edge and face numbers from the previous version of the same history: edges matching by endpoints
    /// (and, with the same edge count, shifted ones too) keep their number, new ones get a free one;
    /// keys of derived faces are carried over. A wall bound to a split face does not
    /// jump to the neighbouring face; it is left without a face.
    pub fn inherit(&mut self, old: &Form) {
        match (self, old) {
            (Form::Placed { base, .. }, Form::Placed { base: o, .. }) => base.inherit(o),
            (
                Form::Extrude { ring, ids, .. },
                Form::Extrude {
                    ring: o, ids: oi, ..
                },
            )
            | (
                Form::Revolve {
                    profile: ring, ids, ..
                },
                Form::Revolve {
                    profile: o,
                    ids: oi,
                    ..
                },
            )
            | (
                Form::Sweep {
                    profile: ring, ids, ..
                },
                Form::Sweep {
                    profile: o,
                    ids: oi,
                    ..
                },
            )
            | (Form::SweptBlend { p0: ring, ids, .. }, Form::SweptBlend { p0: o, ids: oi, .. }) => {
                if ids.is_empty() {
                    let oi = ids_or(oi, o.len());
                    let mut next = oi.iter().max().map_or(0, |m| m + 1);
                    *ids = match_ids(ring, o, &oi, &mut next);
                }
            }
            (
                Form::Blend { sections, ids },
                Form::Blend {
                    sections: os,
                    ids: oi,
                },
            ) => {
                if ids.is_empty() {
                    let oi = blend_ids_or(os, oi);
                    let mut next = oi.iter().flatten().max().map_or(0, |m| m + 1);
                    *ids = sections
                        .iter()
                        .enumerate()
                        .map(|(i, s)| match (os.get(i), oi.get(i)) {
                            (Some(o), Some(x)) => match_ids(&s.0, &o.0, x, &mut next),
                            _ => (0..s.0.len())
                                .map(|_| {
                                    next += 1;
                                    next - 1
                                })
                                .collect(),
                        })
                        .collect();
                }
            }
            (Form::Bool { a, b, .. }, Form::Bool { a: oa, b: ob, .. }) => {
                a.inherit(oa);
                b.inherit(ob);
            }
            (
                Form::PushPull { base, keys, .. },
                Form::PushPull {
                    base: ob, keys: ok, ..
                },
            )
            | (
                Form::PushTo { base, keys, .. },
                Form::PushTo {
                    base: ob, keys: ok, ..
                },
            )
            | (
                Form::Shell { base, keys, .. },
                Form::Shell {
                    base: ob, keys: ok, ..
                },
            )
            | (
                Form::Offset { base, keys, .. },
                Form::Offset {
                    base: ob, keys: ok, ..
                },
            ) => {
                if keys.is_empty() {
                    keys.clone_from(ok);
                }
                base.inherit(ob);
            }
            (Form::Chamfer { base, .. }, Form::Chamfer { base: ob, .. })
            | (Form::Fillet { base, .. }, Form::Fillet { base: ob, .. })
            | (Form::SplitFace { base, .. }, Form::SplitFace { base: ob, .. })
            | (Form::Blends { base, .. }, Form::Blends { base: ob, .. })
            | (Form::Draft { base, .. }, Form::Draft { base: ob, .. })
            | (Form::Move { base, .. }, Form::Move { base: ob, .. }) => base.inherit(ob),
            _ => {}
        }
    }

    fn eval_at(&mut self, next: &mut u32) -> Result<Body, Error> {
        let kind = self.kind();
        let ge = move |e: gm::MassError| -> Error {
            let en = format!("{kind}: {e}");
            match e {
                gm::MassError::TooLarge { max, .. } => crate::FieldErr::Form { key: "status.mass.too_large", en, max }.into(),
                gm::MassError::EmptyCavity => why("status.mass.nothing_left", en),
                _ => Error::Invalid(en),
            }
        };
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        let prim = |b: Result<Body, gm::MassError>, next: &mut u32| -> Result<Body, Error> {
            // a stopped kernel loop returns a partial body: never let it out
            if ddc_geom::cancel::requested() {
                return Err(Error::Cancelled);
            }
            let op = *next;
            *next += 1;
            Ok(b.map_err(ge)?.tagged(op))
        };
        match self {
            Form::Solid { def, frame } => {
                let mesh = ddc_geom::gsolid::mesh(def, frame, 1e-4)
                    .map_err(|e| Error::Invalid(format!("solid: {e}")))?;
                prim(Ok(Body::from_mesh(&mesh, 2)), next)
            }
            Form::Cuboid { lo, hi } => {
                let (lo, hi) = (t3(*lo), t3(*hi));
                if !(hi.x > lo.x && hi.y > lo.y && hi.z > lo.z) {
                    return invalid("cuboid: lo < hi");
                }
                prim(Ok(gm::cuboid(lo, hi)), next)
            }
            Form::Extrude { ring, z0, h, ids } => {
                if ring.len() < 3 || !(h.abs() > TOL.length) || !h.is_finite() {
                    return invalid("extrude: ring/height");
                }
                prim(gm::extrude_ids(&p2(ring), ids, *z0, *h), next)
            }
            Form::Revolve {
                profile,
                axis,
                angle,
                seg,
                ids,
            } => {
                if profile.len() < 3 || profile.iter().any(|p| p.0 < 0.0) {
                    return invalid("revolve: profile must have r >= 0");
                }
                if !(angle.abs() > 1e-6 && angle.abs() <= std::f64::consts::TAU + 1e-12) {
                    return invalid("revolve: angle");
                }
                let b = gm::revolve_ids(&p2(profile), ids, *angle, *seg)
                    .map(|b| b.translated(v3(axis.0, axis.1, 0.0)));
                prim(b, next)
            }
            Form::Sweep { profile, path, ids } => {
                prim(gm::sweep_ids(&p2(profile), ids, &p3(path)), next)
            }
            Form::Blend { sections, ids } => {
                let s: Vec<(Vec<V2>, f64)> = sections.iter().map(|s| (p2(&s.0), s.1)).collect();
                prim(gm::blend_ids(&s, ids), next)
            }
            Form::SweptBlend { p0, p1, path, ids } => {
                prim(gm::swept_blend_ids(&p2(p0), &p2(p1), ids, &p3(path)), next)
            }
            Form::Bool { op, a, b } => {
                let a = a.eval_at(next)?;
                let b = b.eval_at(next)?;
                *next += 1;
                let (out, path, _) = ddc_geom::csg_check::routed_boolean(&a, &b, *op, TOL);
                if ddc_geom::cancel::requested() {
                    return Err(Error::Cancelled);
                }
                if path == ddc_geom::csg_check::BoolPath::Planar {
                    PLANAR_BOOLS.with(|c| c.set(c.get() + 1));
                }
                if out.is_empty() {
                    return refuse("status.mass.nothing_left", "bool: result is empty");
                }
                Ok(out)
            }
            Form::Placed { base, o, x, y } => {
                let b = base.eval_at(next)?;
                *next += 1;
                let (o, x, y) = (t3(*o), t3(*x), t3(*y));
                let unit = |v: V3| (v.dot(v) - 1.0).abs() < 1e-6;
                if !(o.x.is_finite() && o.y.is_finite() && o.z.is_finite() && unit(x) && unit(y) && x.dot(y).abs() < 1e-6) {
                    return invalid("placed: the axes must be two unit vectors at right angles");
                }
                Ok(b.placed(o, x, y, x.cross(y)))
            }
            Form::Move { base, d } => {
                let b = base.eval_at(next)?;
                *next += 1;
                if ![d.0, d.1, d.2].iter().all(|v| v.is_finite()) {
                    return invalid("move: offset");
                }
                Ok(b.translated(t3(*d)))
            }
            Form::PushPull {
                base,
                face,
                d,
                keys,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::push_pull_keyed(&b, *face, *d, op, keys, TOL).map_err(ge)
            }
            Form::Shell {
                base,
                t,
                open,
                keys,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::shell_keyed(&b, *t, open, op, keys, TOL).map_err(ge)
            }
            Form::Offset {
                base,
                faces,
                d,
                keys,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::offset_faces_keyed(&b, faces, *d, op, keys, TOL).map_err(ge)
            }
            Form::Chamfer { base, faces, d } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::edge_between(&b, faces.0, faces.1, 1e-7)
                    .and_then(|e| gm::chamfer(&b, &e, *d, op, TOL))
                    .map_err(ge)
            }
            Form::Fillet {
                base,
                faces,
                r,
                seg,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::edge_between(&b, faces.0, faces.1, 1e-7)
                    .and_then(|e| gm::fillet(&b, &e, *r, (*seg).max(2), op, TOL))
                    .map_err(ge)
            }
            Form::SplitFace { base, face, at, n } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::split_face(&b, *face, t3(*at), t3(*n), op, TOL).map_err(ge)
            }
            Form::PushTo {
                base,
                face,
                region,
                to,
                keys,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                let d = gm::push_distance(&b, *face, to.geom(), TOL).map_err(ge)?;
                if region.is_empty() {
                    gm::push_pull_keyed(&b, *face, d, op, keys, TOL).map_err(ge)
                } else {
                    gm::push_region(&b, *face, &p3(region), d, op, TOL).map_err(ge)
                }
            }
            Form::Blends {
                base,
                edges,
                round,
                size,
                seg,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                let kind = if *round {
                    gm::BlendKind::Fillet {
                        r: *size,
                        seg: (*seg).max(2),
                    }
                } else {
                    gm::BlendKind::Chamfer { d: *size }
                };
                gm::blend_edges(&b, edges, kind, op, TOL).map_err(ge)
            }
            Form::Draft {
                base,
                faces,
                at,
                pull,
                angle,
            } => {
                let b = base.eval_at(next)?;
                let op = take(next);
                gm::draft(&b, faces, t3(*at), t3(*pull), *angle, op, TOL).map_err(ge)
            }
            Form::Timeline(t) => crate::feature_tl::eval(t, next),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = self.json_core();
        // stable edge ids and derived face keys are written only when present
        if let Value::Object(o) = &mut v {
            match self {
                Form::Extrude { ids, .. }
                | Form::Revolve { ids, .. }
                | Form::Sweep { ids, .. }
                | Form::SweptBlend { ids, .. }
                    if !ids.is_empty() =>
                {
                    o.insert("ids".into(), json!(ids));
                }
                Form::Blend { ids, .. } if !ids.is_empty() => {
                    o.insert("ids".into(), json!(ids));
                }
                Form::PushPull { keys, .. }
                | Form::PushTo { keys, .. }
                | Form::Shell { keys, .. }
                | Form::Offset { keys, .. }
                    if !keys.is_empty() =>
                {
                    o.insert("keys".into(), json!(keys));
                }
                _ => {}
            }
        }
        v
    }

    fn json_core(&self) -> Value {
        let b = |f: &Form| f.to_json();
        match self {
            Form::Cuboid { lo, hi } => {
                json!({"k":"cuboid","lo":[lo.0,lo.1,lo.2],"hi":[hi.0,hi.1,hi.2]})
            }
            Form::Extrude { ring, z0, h, .. } => {
                json!({"k":"extrude","ring":ring,"z0":z0,"h":h})
            }
            Form::Revolve {
                profile,
                axis,
                angle,
                seg,
                ..
            } => json!({"k":"revolve","profile":profile,"axis":axis,"angle":angle,"seg":seg}),
            Form::Sweep { profile, path, .. } => {
                json!({"k":"sweep","profile":profile,"path":path})
            }
            Form::Blend { sections, .. } => json!({"k":"blend","sections":sections}),
            Form::SweptBlend { p0, p1, path, .. } => {
                json!({"k":"swept_blend","p0":p0,"p1":p1,"path":path})
            }
            Form::Bool { op, a, b: bb } => {
                let o = match op {
                    BoolOp::Union => "union",
                    BoolOp::Subtract => "subtract",
                    BoolOp::Intersect => "intersect",
                };
                json!({"k":"bool","op":o,"a":b(a),"b":b(bb)})
            }
            Form::PushPull { base, face, d, .. } => {
                json!({"k":"push_pull","base":b(base),"face":face,"d":d})
            }
            Form::Chamfer { base, faces, d } => {
                json!({"k":"chamfer","base":b(base),"faces":[faces.0,faces.1],"d":d})
            }
            Form::Fillet {
                base,
                faces,
                r,
                seg,
            } => {
                json!({"k":"fillet","base":b(base),"faces":[faces.0,faces.1],"r":r,"seg":seg})
            }
            Form::Shell { base, t, open, .. } => {
                json!({"k":"shell","base":b(base),"t":t,"open":open})
            }
            Form::Offset { base, faces, d, .. } => {
                json!({"k":"offset","base":b(base),"faces":faces,"d":d})
            }
            Form::Move { base, d } => json!({"k":"move","base":b(base),"d":[d.0,d.1,d.2]}),
            Form::Solid { def, frame } => json!({"k":"solid","def":crate::solids::form_json(def),
                "plane":crate::solids::frame_json(frame)}),
            Form::Placed { base, o, x, y } => json!({"k":"placed","base":b(base),
                "o":[o.0,o.1,o.2],"x":[x.0,x.1,x.2],"y":[y.0,y.1,y.2]}),
            Form::SplitFace { base, face, at, n } => {
                json!({"k":"split_face","base":b(base),"face":face,"at":[at.0,at.1,at.2],"n":[n.0,n.1,n.2]})
            }
            Form::PushTo {
                base,
                face,
                region,
                to,
                ..
            } => {
                json!({"k":"push_to","base":b(base),"face":face,"region":region,"to":to.to_json()})
            }
            Form::Blends {
                base,
                edges,
                round,
                size,
                seg,
            } => {
                let e: Vec<[u32; 2]> = edges.iter().map(|x| [x.0, x.1]).collect();
                json!({"k":"blends","base":b(base),"edges":e,"round":round,"size":size,"seg":seg})
            }
            Form::Draft {
                base,
                faces,
                at,
                pull,
                angle,
            } => json!({"k":"draft","base":b(base),"faces":faces,
                "at":[at.0,at.1,at.2],"pull":[pull.0,pull.1,pull.2],"angle":angle}),
            Form::Timeline(t) => crate::feature_tl::to_json(t),
        }
    }

    pub fn from_json(v: &Value) -> Result<Form, Error> {
        let bad = || Error::Invalid(format!("form json: {v}"));
        let f = |k: &str| v.get(k).and_then(Value::as_f64).ok_or_else(bad);
        let u = |k: &str| v.get(k).and_then(Value::as_u64).ok_or_else(bad);
        let pt3 = |x: &Value| -> Option<(f64, f64, f64)> {
            let a = x.as_array()?;
            Some((
                a.first()?.as_f64()?,
                a.get(1)?.as_f64()?,
                a.get(2)?.as_f64()?,
            ))
        };
        let pt2 = |x: &Value| -> Option<(f64, f64)> {
            let a = x.as_array()?;
            Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
        };
        let l2 = |x: Option<&Value>| -> Result<Vec<(f64, f64)>, Error> {
            x.and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|p| pt2(p).ok_or_else(bad))
                .collect()
        };
        let l3 = |k: &str| -> Result<Vec<(f64, f64, f64)>, Error> {
            v.get(k)
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|p| pt3(p).ok_or_else(bad))
                .collect()
        };
        let tags = |k: &str| -> Result<Vec<u32>, Error> {
            v.get(k)
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|p| p.as_u64().map(|x| x as u32).ok_or_else(bad))
                .collect()
        };
        let ids = |x: Option<&Value>| -> Result<Vec<u32>, Error> {
            match x {
                None => Ok(vec![]),
                Some(a) => a
                    .as_array()
                    .ok_or_else(bad)?
                    .iter()
                    .map(|p| p.as_u64().map(|x| x as u32).ok_or_else(bad))
                    .collect(),
            }
        };
        let keys = || -> Result<Vec<[u32; 4]>, Error> {
            let Some(a) = v.get("keys") else {
                return Ok(vec![]);
            };
            a.as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|k| {
                    let k = ids(Some(k))?;
                    <[u32; 4]>::try_from(k.as_slice()).map_err(|_| bad())
                })
                .collect()
        };
        let sub = |k: &str| -> Result<Box<Form>, Error> {
            Ok(Box::new(Form::from_json(v.get(k).ok_or_else(bad)?)?))
        };
        let k = v.get("k").and_then(Value::as_str).ok_or_else(bad)?;
        Ok(match k {
            "cuboid" => Form::Cuboid {
                lo: v.get("lo").and_then(pt3).ok_or_else(bad)?,
                hi: v.get("hi").and_then(pt3).ok_or_else(bad)?,
            },
            "extrude" => Form::Extrude {
                ring: l2(v.get("ring"))?,
                z0: f("z0")?,
                h: f("h")?,
                ids: ids(v.get("ids"))?,
            },
            "revolve" => Form::Revolve {
                profile: l2(v.get("profile"))?,
                axis: v.get("axis").and_then(pt2).ok_or_else(bad)?,
                angle: f("angle")?,
                seg: u("seg")? as usize,
                ids: ids(v.get("ids"))?,
            },
            "sweep" => Form::Sweep {
                profile: l2(v.get("profile"))?,
                path: l3("path")?,
                ids: ids(v.get("ids"))?,
            },
            "blend" => Form::Blend {
                sections: v
                    .get("sections")
                    .and_then(Value::as_array)
                    .ok_or_else(bad)?
                    .iter()
                    .map(|s| {
                        let a = s.as_array().ok_or_else(bad)?;
                        Ok((
                            l2(a.first())?,
                            a.get(1).and_then(Value::as_f64).ok_or_else(bad)?,
                        ))
                    })
                    .collect::<Result<_, Error>>()?,
                ids: match v.get("ids") {
                    None => vec![],
                    Some(a) => a
                        .as_array()
                        .ok_or_else(bad)?
                        .iter()
                        .map(|x| ids(Some(x)))
                        .collect::<Result<_, Error>>()?,
                },
            },
            "swept_blend" => Form::SweptBlend {
                p0: l2(v.get("p0"))?,
                p1: l2(v.get("p1"))?,
                path: l3("path")?,
                ids: ids(v.get("ids"))?,
            },
            "bool" => Form::Bool {
                op: match v.get("op").and_then(Value::as_str) {
                    Some("union") => BoolOp::Union,
                    Some("subtract") => BoolOp::Subtract,
                    Some("intersect") => BoolOp::Intersect,
                    _ => return Err(bad()),
                },
                a: sub("a")?,
                b: sub("b")?,
            },
            "push_pull" => Form::PushPull {
                base: sub("base")?,
                face: u("face")? as u32,
                d: f("d")?,
                keys: keys()?,
            },
            "chamfer" | "fillet" => {
                let t = tags("faces")?;
                if t.len() != 2 {
                    return Err(bad());
                }
                if k == "chamfer" {
                    Form::Chamfer {
                        base: sub("base")?,
                        faces: (t[0], t[1]),
                        d: f("d")?,
                    }
                } else {
                    Form::Fillet {
                        base: sub("base")?,
                        faces: (t[0], t[1]),
                        r: f("r")?,
                        seg: u("seg")? as usize,
                    }
                }
            }
            "shell" => Form::Shell {
                base: sub("base")?,
                t: f("t")?,
                open: tags("open")?,
                keys: keys()?,
            },
            "offset" => Form::Offset {
                base: sub("base")?,
                faces: tags("faces")?,
                d: f("d")?,
                keys: keys()?,
            },
            "solid" => Form::Solid {
                def: crate::solids::form_of(v.get("def").ok_or_else(bad)?)?,
                frame: crate::solids::frame_of(v.get("plane").ok_or_else(bad)?)?,
            },
            "placed" => Form::Placed {
                base: sub("base")?,
                o: v.get("o").and_then(pt3).ok_or_else(bad)?,
                x: v.get("x").and_then(pt3).ok_or_else(bad)?,
                y: v.get("y").and_then(pt3).ok_or_else(bad)?,
            },
            "move" => Form::Move {
                base: sub("base")?,
                d: v.get("d").and_then(pt3).ok_or_else(bad)?,
            },
            "split_face" => Form::SplitFace {
                base: sub("base")?,
                face: u("face")? as u32,
                at: v.get("at").and_then(pt3).ok_or_else(bad)?,
                n: v.get("n").and_then(pt3).ok_or_else(bad)?,
            },
            "push_to" => Form::PushTo {
                base: sub("base")?,
                face: u("face")? as u32,
                region: l3("region")?,
                to: v.get("to").and_then(PushGoal::from_json).ok_or_else(bad)?,
                keys: keys()?,
            },
            "blends" => Form::Blends {
                base: sub("base")?,
                edges: v
                    .get("edges")
                    .and_then(Value::as_array)
                    .ok_or_else(bad)?
                    .iter()
                    .map(|e| {
                        let p = ids(Some(e))?;
                        if p.len() == 2 {
                            Ok((p[0], p[1]))
                        } else {
                            Err(bad())
                        }
                    })
                    .collect::<Result<_, Error>>()?,
                round: v.get("round").and_then(Value::as_bool).ok_or_else(bad)?,
                size: f("size")?,
                seg: u("seg")? as usize,
            },
            "draft" => Form::Draft {
                base: sub("base")?,
                faces: tags("faces")?,
                at: v.get("at").and_then(pt3).ok_or_else(bad)?,
                pull: v.get("pull").and_then(pt3).ok_or_else(bad)?,
                angle: f("angle")?,
            },
            "timeline" => Form::Timeline(Box::new(crate::feature_tl::from_json(v)?)),
            _ => return Err(bad()),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MassSpec {
    pub level: i64,
    pub name: String,
    /// Void form: cuts the joined elements and is not displayed as solid itself.
    pub void: bool,
    /// In-place solid (part of the project, not a conceptual form).
    pub inplace: bool,
    pub form: Form,
}

/// Form face class for building elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceClass {
    Vertical,
    Up,
    Down,
    Sloped,
    /// Curved surface (revolve and blend facets): elements are not built on it.
    Curved,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MassFace {
    pub tag: u32,
    /// Normal of a flat face; for a curved one, the area-weighted mean.
    pub normal: (f64, f64, f64),
    pub area: f64,
    pub class: FaceClass,
    /// Face contours in world coordinates (outer ones counter-clockwise, holes clockwise).
    pub outline: Vec<Vec<(f64, f64, f64)>>,
    pub material: Option<String>,
}

/// What a solid form measures as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct MassMeasure {
    pub mass: i64,
    pub volume: f64,
    pub surface: f64,
    pub material: Option<String>,
}

/// Form schedule row: a form floor (level) with area and perimeter; the volume and surface
/// of the whole form are repeated in every row.
#[derive(Clone, Debug, PartialEq)]
pub struct MassRow {
    pub mass: i64,
    pub name: String,
    pub level: i64,
    pub level_name: String,
    pub area: f64,
    pub perimeter: f64,
    pub volume: f64,
    pub surface: f64,
}

/// Element binding to a form: a face (`face`, with the kind of the operation that created it) or a floor (`floor`).
#[derive(Clone, Debug, PartialEq)]
pub struct MassHost {
    pub kind: String,
    pub id: i64,
    pub mass: i64,
    pub face: u32,
    pub floor_level: Option<i64>,
    /// The face vanished when the form was edited: the element stays in place, the binding is not carried over.
    pub orphan: bool,
}

fn elev(db: &Connection, l: i64) -> Result<f64, Error> {
    db.query_row("SELECT elevation FROM level WHERE id=?1", [l], |r| r.get(0))
        .optional()?
        .map_or_else(|| invalid(format!("no level {l}")), Ok)
}

fn levels(db: &Connection) -> Result<Vec<(i64, f64)>, Error> {
    Ok(db
        .prepare("SELECT id,elevation FROM level ORDER BY elevation,id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

fn read(db: &Connection, id: i64) -> Result<MassSpec, Error> {
    let row = db
        .query_row(
            "SELECT level,name,void,inplace,form FROM mass WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((level, name, void, inplace, form)) = row else {
        return invalid(format!("no such mass {id}"));
    };
    Ok(MassSpec {
        level,
        name,
        void: void != 0,
        inplace: inplace != 0,
        form: Form::from_json(&serde_json::from_str(&form)?)?,
    })
}

thread_local! {
    /// Form booleans built by the planar BSP path on this thread (the mesh path is not counted).
    static PLANAR_BOOLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count of form booleans the planar BSP path built on this thread.
#[cfg(test)]
pub(crate) fn planar_bools() -> usize {
    PLANAR_BOOLS.with(|c| c.get())
}

/// Form solid in world coordinates.
fn world(db: &Connection, s: &MassSpec) -> Result<Body, Error> {
    Ok(s.form.eval()?.translated(v3(0., 0., elev(db, s.level)?)))
}

/// Form ready to write: edge and face numbers from the previous version, keys of new faces recorded;
/// the solid is validated.
fn prepare(db: &Connection, s: &MassSpec, old: Option<&Form>) -> Result<MassSpec, Error> {
    let mut s = s.clone();
    s.form = s.form.prepared(old)?;
    elev(db, s.level)?;
    Ok(s)
}

/// Removes the boolean and recipe links of a mass that is deleted; returns the inverse.
pub(crate) fn unlink_deleted(db: &Connection, id: i64) -> Result<Inv, Error> {
    let inv = bool_link::unlink(db, id, Inv::default(), false)?;
    crate::recipe::unlink(db, "mass", id, inv)
}

/// Deletes a form with what hangs on it; `chain`: it goes with a result inside a chain of booleans.
fn remove(db: &Connection, id: i64, mut inv: Inv, chain: bool) -> Result<Inv, Error> {
    for t in ["mass", "mass_paint", "mass_host"] {
        let col = if t == "mass" { "id" } else { "mass" };
        inv = inv.restore(db, t, col, id)?;
        db.execute(&format!("DELETE FROM {t} WHERE {col}=?1"), [id])?;
    }
    inv = bool_link::unlink(db, id, inv, chain)?;
    inv = crate::recipe::unlink(db, "mass", id, inv)?;
    // derived rows: `regenerate` recomputes them on undo; restoring by rowid
    // would overwrite rows of other forms that the recompute renumbered
    db.execute("DELETE FROM mass_qty WHERE mass=?1", [id])?;
    Ok(inv)
}

/// `f` shifted by `d`; shifts add up in one step of the history.
fn moved(f: Form, d: (f64, f64, f64)) -> Form {
    match f {
        Form::Move { base, d: d0 } => Form::Move { base, d: (d0.0 + d.0, d0.1 + d.1, d0.2 + d.2) },
        f => Form::Move { base: Box::new(f), d },
    }
}

/// Writes a mass on a bare connection (import): validates it like [`Model::add_mass`].
pub fn put_mass(db: &Connection, s: &MassSpec, id: Option<i64>) -> Result<i64, Error> {
    write(db, &prepare(db, s, None)?, id)
}

fn write(db: &Connection, s: &MassSpec, id: Option<i64>) -> Result<i64, Error> {
    db.execute(
        "INSERT OR REPLACE INTO mass(id,level,name,void,inplace,form) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            id,
            s.level,
            s.name,
            s.void as i64,
            s.inplace as i64,
            s.form.to_json().to_string()
        ],
    )?;
    Ok(db.last_insert_rowid())
}

fn member_kind(kind: &str) -> &str {
    crate::struct_ext::quantity_kind(kind)
}

/// Part of an element solid: the layer position in the type (material and quantities follow it) and the solid in
/// world coordinates.
pub type ElementPart = (i64, Body);

/// Wall layer solids: the layer footprint after joints from bottom to top, each under its own top
/// (core or finish) and above the raised bottom, minus openings.
fn wall_parts(db: &Connection, id: i64, bulk: &mut Bulk) -> Result<Vec<ElementPart>, Error> {
    type Row = (i64, f64, f64, f64, f64, f64, f64, Option<String>, Option<String>, i64);
    let (level, ax, ay, bx, by, h, bulge, top, top_core, wtype): Row = db
        .query_row(
            "SELECT level,ax,ay,bx,by,height,bulge,top_profile,top_core,wtype FROM wall WHERE id=?1",
            [id],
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
                    r.get(9)?,
                ))
            },
        )
        .optional()?
        .map_or_else(|| invalid(format!("no wall {id}")), Ok)?;
    let a = v2(ax, ay);
    let len = v2(bx - ax, by - ay).len();
    if len <= 0.0 || h <= 0.0 {
        return invalid(format!("wall {id}: degenerate"));
    }
    let dir = v2(bx - ax, by - ay) * (1.0 / len);
    let nrm = v2(-dir.y, dir.x);
    let leaning = match crate::walls::effective_lean(db, id, top.is_some())?.is_plain() {
        true => None,
        false => Some(bulk.leaning_walls(db, level)?),
    };
    let line = |t: Option<String>| t.as_deref().and_then(crate::walls::parse_top_profile).filter(|t| !t.is_empty());
    let finish_top = line(top);
    let core_top = line(top_core).filter(|_| finish_top.is_some());
    let core = match core_top {
        Some(_) => crate::layer_core::wall_core(db, wtype)?,
        None => vec![],
    };
    let base = match bulge == 0.0 {
        true => crate::cuts::base_profile(db, &mut bulk.shapes, id)?.filter(|b| !b.is_empty()),
        false => None,
    };
    let low = base.iter().flatten().fold(0.0, |m: f64, p| m.min(p.1));
    let arc = (bulge != 0.0)
        .then(|| ddc_geom::arc::ArcAxis::new(a, v2(bx, by), bulge, ddc_geom::Tol::default()).ok())
        .flatten();
    let hmax = finish_top.iter().chain(&core_top).flatten().map(|p| p.1).fold(h, f64::max);
    let (ids, mut ops): (Vec<i64>, Vec<(f64, f64, f64, f64)>) = db
        .prepare_cached("SELECT along,width,sill,height,id FROM opening WHERE wall=?1 \
             AND id NOT IN (SELECT opening FROM opening_shape) ORDER BY id")?
        .query_map([id], |r| -> rusqlite::Result<(i64, (f64, f64, f64, f64))> {
            Ok((r.get(4)?, (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        })?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .unzip();
    if let Some(w) = leaning.as_ref().and_then(|l| l.get(&id)) {
        let holes: Vec<ddc_geom::layered::Opening> = ops
            .iter()
            .filter(|o| o.1 > 0.0 && o.3 > 0.0)
            .map(|&(along, width, sill, height)| ddc_geom::layered::Opening { along, width, sill, height })
            .collect();
        // the pieces of one layer are one part, as below
        let mut out: Vec<ElementPart> = vec![];
        for (k, m) in w.meshes(&holes) {
            let b = Body::from_mesh(&m, 0);
            match out.iter_mut().find(|p| p.0 == k as i64) {
                Some(p) => p.1 = p.1.union(&b, TOL),
                None => out.push((k as i64, b)),
            }
        }
        return if out.is_empty() { invalid(format!("wall {id}: no footprint")) } else { Ok(out) };
    }
    let lw = bulk.level_walls(db, level)?;
    let (places, none) = (bulk.places(db, level)?, Places::default());
    let own = places.get(&id).unwrap_or(&none);
    let reveals: Vec<_> = own.reveals.iter().map(|&i| &lw.reveals[i]).filter(|r| r.cells.is_ok()).collect();
    let mut k = 0;
    ops.retain(|_| {
        k += 1;
        !reveals.iter().any(|r| r.opening == ids[k - 1])
    });
    // across the wall: wider than any layer footprint, but only this wall's layers are cut
    let w = len + 10.0;
    let at = |u: f64, s: f64, z: f64| {
        let p = a + dir * u + nrm * s;
        v3(p.x, p.y, z)
    };
    let mut out = vec![];
    for (_, k, rings, z0, _, crossed) in own.layers.iter().map(|&i| &lw.layers[i]) {
        let (k, z0) = (*k, *z0);
        let top = match (&core_top, usize::try_from(k).ok().and_then(|k| core.get(k))) {
            (Some(c), Some(true)) => Some(c),
            _ => finish_top.as_ref(),
        };
        let mut rings: Vec<Vec<V2>> = rings.iter().filter(|r| r.len() >= 3).cloned().collect();
        rings.sort_by(|p, q| poly::area(q).abs().total_cmp(&poly::area(p).abs()));
        let Some(first) = rings.first() else {
            continue;
        };
        let sign = poly::area(first) > 0.0;
        let (mut body, mut holes) = (Body::default(), Body::default());
        for r in &rings {
            let p = gm::extrude(r, z0 + low, hmax - low);
            if (poly::area(r) > 0.0) == sign {
                body = body.union(&p, TOL);
            } else {
                holes = holes.union(&p, TOL);
            }
        }
        if !holes.is_empty() {
            body = body.subtract(&holes, TOL);
        }
        if let (Some(t), Some(ax)) = (top, &arc) {
            body = arc_trim(&body, ax, t, z0, hmax, w);
        } else if top.is_some() || base.is_some() {
            // keep what is between the bottom and top polylines (heights over the wall base)
            let (u0, u1) = (-len - 10.0, 2.0 * len + 10.0);
            let edge = |l: &[(f64, f64)]| -> Vec<V3> {
                let ends = (l.first().map_or(0.0, |p| p.1), l.last().map_or(0.0, |p| p.1));
                let mut v = vec![at(u0, -w, z0 + ends.0)];
                v.extend(l.iter().map(|p| at(p.0, -w, z0 + p.1)));
                v.push(at(u1, -w, z0 + ends.1));
                v
            };
            let mut ring = edge(base.as_deref().unwrap_or(&[(0.0, -1.0)]));
            let flat = [(0.0, h)];
            ring.extend(edge(top.map_or(&flat[..], |t| t.as_slice())).into_iter().rev());
            ring.dedup_by(|p, q| (*p - *q).len() < 1e-9);
            let keep = gm::prism(&ring, v3(nrm.x, nrm.y, 0.0) * (2.0 * w));
            body = body.boolean(&keep, BoolOp::Intersect, TOL);
        }
        for c in crossed {
            let p = match c.is_flat() {
                true => gm::extrude(&c.ring, c.lo.c, c.hi.c - c.lo.c),
                false => Body::from_mesh(&c.mesh(), 0),
            };
            body = body.subtract(&p, TOL);
        }
        // a joint piece may reach past the faces of the wall, its openings do not
        let (s0, s1) = match lw.pieces.get(&id) {
            Some(p) if p.fillers.iter().any(|f| f.0 as i64 == k) => p.band,
            _ => (-w, w),
        };
        for &(along, width, sill, oh) in &ops {
            if width <= 0.0 || oh <= 0.0 {
                continue;
            }
            let r = [
                at(along, s0, 0.0),
                at(along + width, s0, 0.0),
                at(along + width, s1, 0.0),
                at(along, s1, 0.0),
            ];
            let r2: Vec<V2> = match &arc {
                Some(ax) => ax.opening_ring(along, width, 0.0, ax.radius + w).to_vec(),
                None => r.iter().map(|p| v2(p.x, p.y)).collect(),
            };
            body = body.subtract(&gm::extrude(&r2, z0 + sill, oh), TOL);
        }
        for h in own.past.iter().map(|&i| &lw.past[i]).filter(|h| h.layer == k) {
            body = body.subtract(&gm::extrude(&h.ring, h.z, h.height), TOL);
        }
        let solid = |b: [f64; 6]| {
            let ring = [at(b[0], b[1], 0.0), at(b[3], b[1], 0.0), at(b[3], b[4], 0.0), at(b[0], b[4], 0.0)];
            gm::extrude(&ring.map(|p| v2(p.x, p.y)), z0 + b[2], b[5] - b[2])
        };
        let slack = if s0 > -w { 0.0 } else { 0.01 };
        for r in &reveals {
            body = r.shape(body, k as usize, slack, &solid);
        }
        out.push((k, body));
    }
    if out.is_empty() {
        return invalid(format!("wall {id}: no footprint"));
    }
    Ok(out)
}

/// Element solids by layer: form, floor (layers along the slope, with holes), wall (layers
/// after joints, openings, top by profile), curtain wall, column and beam (after joints),
/// roof.
fn element_parts(db: &Connection, kind: &str, id: i64) -> Result<Vec<ElementPart>, Error> {
    element_parts_in(db, kind, id, &mut Bulk::default())
}

fn element_parts_in(
    db: &Connection,
    kind: &str,
    id: i64,
    bulk: &mut Bulk,
) -> Result<Vec<ElementPart>, Error> {
    let mesh = |m: ddc_geom::mesh::Mesh| vec![(0, Body::from_mesh(&m, 0))];
    Ok(match kind {
        "mass" => vec![(0, world(db, &read(db, id)?)?)],
        "slab" => crate::slabs::layer_meshes(db, id)?
            .into_iter()
            .map(|(k, m)| (k, Body::from_mesh(&m, 0)))
            .collect(),
        "wall" => {
            let mut parts = wall_parts(db, id, bulk)?;
            for c in crate::cuts::void_bodies(db, id)? {
                for (_, b) in &mut parts {
                    let fresh = b.max_tag() + 1;
                    *b = b.subtract(&c.clone().retagged(fresh), TOL);
                    not_stopped()?;
                }
            }
            parts
        }
        "curtain_wall" => mesh(crate::curtain::mesh_db(db, id)?),
        "col" | "beam" => mesh(bulk.member_mesh(db, member_kind(kind), id)?),
        "roof" => mesh(crate::roofs::mesh_db(db, id)?),
        // a component cuts its host with its voids, not with its body
        "comp" => crate::host_voids::bodies(db, id)?.into_iter().map(|b| (0, b)).collect(),
        _ => return invalid(format!("join: unsupported kind {kind}")),
    })
}

/// All element parts as one solid (layers side by side; the face tag is the layer position).
fn concat(parts: Vec<ElementPart>, keep_tags: bool) -> Body {
    let mut polys = vec![];
    for (k, b) in parts {
        polys.extend(b.polys.into_iter().map(|mut p| {
            if !keep_tags {
                p.tag = k.max(0) as u32;
            }
            p
        }));
    }
    Body { polys }
}

fn element_body(db: &Connection, kind: &str, id: i64) -> Result<Body, Error> {
    Ok(concat(element_parts(db, kind, id)?, kind == "mass"))
}

/// Category priority in a join: the greater cuts the lesser.
pub fn join_priority(kind: &str) -> i32 {
    match kind {
        "col" => 50,
        "beam" => 40,
        "wall" => 30,
        "slab" => 20,
        "roof" => 15,
        "mass" => 10,
        _ => 0,
    }
}

pub(crate) fn is_void(db: &Connection, kind: &str, id: i64) -> Result<bool, Error> {
    if kind != "mass" {
        return Ok(false);
    }
    Ok(db
        .query_row("SELECT void FROM mass WHERE id=?1", [id], |r| {
            r.get::<_, i64>(0)
        })
        .optional()?
        .unwrap_or(0)
        != 0)
}

/// Work shared by a pass over many elements of one unchanged model: wall footprints per level,
/// the bodies of all members and the join rows are computed once, not once per element.
#[derive(Default)]
pub(crate) struct Bulk {
    levels: HashMap<i64, Rc<crate::walls::LevelWalls>>,
    places: HashMap<i64, Rc<HashMap<i64, Places>>>,
    leaning: HashMap<i64, Rc<HashMap<i64, crate::walls::LeanWall>>>,
    members: Option<HashMap<(String, i64), ddc_geom::mesh::Mesh>>,
    joins: Option<Rc<Vec<JoinRow>>>,
    shapes: crate::cuts::Shapes,
    /// A pass over many elements: every join is read once instead of a query per element.
    many: bool,
    /// Bodies for the picture: `walls::level_walls_as`.
    shown: bool,
}

/// Joined pair: winner, loser.
pub(crate) type JoinRow = ((String, i64), (String, i64));

/// Where one wall stands in the lists of its level (`LevelWalls`), in their order.
#[derive(Default)]
struct Places {
    layers: Vec<usize>,
    past: Vec<usize>,
    reveals: Vec<usize>,
}

impl Bulk {
    /// [`Places`] of every wall of a level, read off its lists once.
    fn places(&mut self, db: &Connection, level: i64) -> Result<Rc<HashMap<i64, Places>>, Error> {
        if let Some(p) = self.places.get(&level) {
            return Ok(p.clone());
        }
        let lw = self.level_walls(db, level)?;
        let mut out: HashMap<i64, Places> = HashMap::new();
        for (i, l) in lw.layers.iter().enumerate() {
            out.entry(l.0).or_default().layers.push(i);
        }
        for (i, p) in lw.past.iter().enumerate() {
            out.entry(p.wall).or_default().past.push(i);
        }
        for (i, r) in lw.reveals.iter().enumerate() {
            out.entry(r.wall).or_default().reveals.push(i);
        }
        let out = Rc::new(out);
        self.places.insert(level, out.clone());
        Ok(out)
    }

    pub(crate) fn many() -> Bulk {
        Bulk { many: true, ..Bulk::default() }
    }

    pub(crate) fn shown() -> Bulk {
        Bulk { shown: true, ..Bulk::many() }
    }

    pub(crate) fn level_walls(&mut self, db: &Connection, level: i64) -> Result<Rc<crate::walls::LevelWalls>, Error> {
        if let Some(l) = self.levels.get(&level) {
            return Ok(l.clone());
        }
        let l = Rc::new(crate::walls::level_walls_as(db, level, elev(db, level)?, self.shown)?);
        self.levels.insert(level, l.clone());
        Ok(l)
    }

    fn leaning_walls(&mut self, db: &Connection, level: i64) -> Result<Rc<HashMap<i64, crate::walls::LeanWall>>, Error> {
        if let Some(l) = self.leaning.get(&level) {
            return Ok(l.clone());
        }
        let l = Rc::new(crate::walls::leaning_walls(db, level, elev(db, level)?)?);
        self.leaning.insert(level, l.clone());
        Ok(l)
    }

    fn member_mesh(&mut self, db: &Connection, kind: &str, id: i64) -> Result<ddc_geom::mesh::Mesh, Error> {
        if self.members.is_none() {
            self.members = Some(
                crate::structure::build_all(db)?
                    .into_iter()
                    .map(|b| ((b.kind.to_string(), b.id), b.m.mesh()))
                    .collect(),
            );
        }
        self.members
            .as_ref()
            .and_then(|m| m.get(&(kind.to_string(), id)))
            .cloned()
            .ok_or_else(|| Error::Invalid(format!("no such {kind} {id}")))
    }

    fn joins(&mut self, db: &Connection) -> Result<Rc<Vec<JoinRow>>, Error> {
        if self.joins.is_none() {
            self.joins = Some(Rc::new(join_rows(db)?));
        }
        Ok(self.joins.clone().unwrap_or_default())
    }
}

#[allow(clippy::type_complexity)]
fn join_rows(db: &Connection) -> Result<Vec<((String, i64), (String, i64))>, Error> {
    let mut st =
        db.prepare("SELECT * FROM (SELECT winner_kind,winner,loser_kind,loser FROM geom_join ORDER BY rowid) \
                    UNION ALL SELECT * FROM (SELECT 'comp',comp,kind,ref FROM host_cut ORDER BY comp,kind,ref)")?;
    let r = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))?;
    Ok(r.collect::<Result<_, _>>()?)
}

/// The joins of one element, in the order of [`join_rows`].
fn joins_of(db: &Connection, kind: &str, id: i64) -> Result<Vec<JoinRow>, Error> {
    let mut st = db.prepare_cached(
        "SELECT winner_kind,winner,loser_kind,loser FROM geom_join \
         WHERE (winner_kind=?1 AND winner=?2) OR (loser_kind=?1 AND loser=?2) ORDER BY rowid",
    )?;
    let r = st.query_map(params![kind, id], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))?;
    Ok(r.collect::<Result<_, _>>()?)
}

/// [`joins_of`] and the voids of placed components (`host_cut`): one element's rows of [`join_rows`].
fn cuts_of(db: &Connection, kind: &str, id: i64) -> Result<Vec<JoinRow>, Error> {
    let mut out = joins_of(db, kind, id)?;
    let mut st = db.prepare_cached(
        "SELECT comp,kind,ref FROM host_cut WHERE (kind=?1 AND ref=?2) OR ('comp'=?1 AND comp=?2) ORDER BY comp,kind,ref",
    )?;
    let r = st.query_map(params![kind, id], |r| Ok((("comp".to_string(), r.get(0)?), (r.get(1)?, r.get(2)?))))?;
    out.extend(r.collect::<Result<Vec<_>, _>>()?);
    Ok(out)
}

/// Who cuts the element: join winners and any voids joined to it.
fn cutters(db: &Connection, kind: &str, id: i64) -> Result<Vec<(String, i64)>, Error> {
    cutters_in(db, kind, id, &mut Bulk::default())
}

fn cutters_in(
    db: &Connection,
    kind: &str,
    id: i64,
    bulk: &mut Bulk,
) -> Result<Vec<(String, i64)>, Error> {
    let mut out = vec![];
    let rows = if bulk.many { bulk.joins(db)? } else { Rc::new(cuts_of(db, kind, id)?) };
    for (w, l) in rows.iter() {
        if l.0 == kind && l.1 == id && !is_void(db, kind, id)? {
            out.push(w.clone());
        } else if w.0 == kind && w.1 == id && is_void(db, &l.0, l.1)? {
            out.push(l.clone());
        }
    }
    Ok(out)
}

/// A joined element, a void form or a component may take something from the solid form.
pub(crate) fn has_cutters(db: &Connection, id: i64) -> Result<bool, Error> {
    Ok(!cutters_in(db, "mass", id, &mut Bulk::default())?.is_empty())
}

/// Parts of all solids cutting the element.
fn cutter_parts(db: &Connection, kind: &str, id: i64) -> Result<Vec<Body>, Error> {
    cutter_parts_in(db, kind, id, &mut Bulk::default())
}

fn cutter_parts_in(db: &Connection, kind: &str, id: i64, bulk: &mut Bulk) -> Result<Vec<Body>, Error> {
    let mut out = vec![];
    for (k, i) in cutters_in(db, kind, id, bulk)? {
        out.extend(element_parts_in(db, &k, i, bulk)?.into_iter().map(|p| p.1));
    }
    Ok(out)
}

/// Element layers after cuts: each layer minus all parts of the cutting solids.
fn joined_parts(db: &Connection, kind: &str, id: i64) -> Result<Vec<ElementPart>, Error> {
    joined_parts_in(db, kind, id, &mut Bulk::default())
}

fn joined_parts_in(
    db: &Connection,
    kind: &str,
    id: i64,
    bulk: &mut Bulk,
) -> Result<Vec<ElementPart>, Error> {
    let cut = cutter_parts_in(db, kind, id, bulk)?;
    let mut parts = element_parts_in(db, kind, id, bulk)?;
    for (_, b) in &mut parts {
        let fresh = b.max_tag() + 1;
        for c in &cut {
            if b.is_empty() {
                break;
            }
            *b = b.subtract(&c.clone().retagged(fresh), TOL);
            not_stopped()?;
        }
    }
    Ok(parts)
}

/// A stopped boolean leaves a partial solid: nothing made after the stop may be used.
fn not_stopped() -> Result<(), Error> {
    ddc_geom::cancel::check().map_err(|_| Error::Cancelled)
}

fn joined_db(db: &Connection, kind: &str, id: i64) -> Result<Body, Error> {
    joined_body_in(db, kind, id, &mut Bulk::default())
}

fn joined_body_in(db: &Connection, kind: &str, id: i64, bulk: &mut Bulk) -> Result<Body, Error> {
    Ok(concat(joined_parts_in(db, kind, id, bulk)?, kind == "mass"))
}

/// Box of the element after its cuts (`cut`) or before them; `None` for an empty solid.
pub(crate) fn join_box(
    db: &Connection,
    kind: &str,
    id: i64,
    cut: bool,
    bulk: &mut Bulk,
) -> Result<Option<[V3; 2]>, Error> {
    not_stopped()?;
    let parts = match cut {
        true => joined_parts_in(db, kind, id, bulk)?,
        false => element_parts_in(db, kind, id, bulk)?,
    };
    let mut out: Option<[V3; 2]> = None;
    for p in parts.iter().flat_map(|p| p.1.polys.iter()).flat_map(|p| p.pts.iter()) {
        let [lo, hi] = out.get_or_insert([*p, *p]);
        *lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        *hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    Ok(out)
}

fn classify(n: V3) -> FaceClass {
    if n.z.abs() < 1e-6 {
        FaceClass::Vertical
    } else if n.z > 1.0 - 1e-6 {
        FaceClass::Up
    } else if n.z < -1.0 + 1e-6 {
        FaceClass::Down
    } else {
        FaceClass::Sloped
    }
}

fn faces_of(db: &Connection, id: i64, b: &Body) -> Result<Vec<MassFace>, Error> {
    let mut out = vec![];
    let mut st = db.prepare_cached("SELECT material FROM mass_paint WHERE mass=?1 AND face=?2")?;
    for tag in b.tags() {
        let plane = b.face_plane(tag, 1e-6);
        let n = match plane {
            Some(p) => p.n,
            None => b
                .polys
                .iter()
                .filter(|p| p.tag == tag)
                .fold(v3(0., 0., 0.), |s, p| s + p.plane.n * p.area()),
        };
        // a face that closes on itself (a whole body under one tag) has no direction: zero, not NaN
        let n = if n.len() > 1e-9 { n.normalized() } else { v3(0., 0., 0.) };
        let material = st.query_row(params![id, tag], |r| r.get(0)).optional()?;
        out.push(MassFace {
            tag,
            normal: (n.x, n.y, n.z),
            area: b.tag_area(tag),
            class: if plane.is_some() {
                classify(n)
            } else {
                FaceClass::Curved
            },
            outline: b
                .face_outline(tag, 1e-7)
                .into_iter()
                .map(|r| r.iter().map(|p| (p.x, p.y, p.z)).collect())
                .collect(),
            material,
        });
    }
    Ok(out)
}

/// Wall axis from a vertical face: the bottom edge (normal on the right along travel), base and height.
fn wall_line(f: &MassFace) -> Option<((f64, f64), (f64, f64), f64, f64)> {
    if f.class != FaceClass::Vertical {
        return None;
    }
    let pts: Vec<&(f64, f64, f64)> = f.outline.iter().flatten().collect();
    let z0 = pts.iter().map(|p| p.2).fold(f64::MAX, f64::min);
    let z1 = pts.iter().map(|p| p.2).fold(f64::MIN, f64::max);
    let dir = v2(-f.normal.1, f.normal.0);
    let s = |p: &&(f64, f64, f64)| v2(p.0, p.1).dot(dir);
    let a = pts.iter().min_by(|p, q| s(p).total_cmp(&s(q)))?;
    let b = pts.iter().max_by(|p, q| s(p).total_cmp(&s(q)))?;
    (z1 - z0 > 1e-6 && (s(&b) - s(&a)) > 1e-6).then_some(((a.0, a.1), (b.0, b.1), z0, z1 - z0))
}

type Ring = Vec<(f64, f64)>;
/// Plan island: an outer contour (counter-clockwise) and its holes (clockwise).
type Island = (Ring, Vec<Ring>);

/// Islands from contours: even nesting depth is an outer contour, odd is a hole of the
/// nearest enclosing one; by descending area. Two towers on one level are two islands.
fn islands(rings: Vec<Vec<V2>>) -> Vec<Island> {
    let mut rings: Vec<Vec<V2>> = rings
        .into_iter()
        .filter(|r| r.len() >= 3 && poly::area(r).abs() > 1e-9)
        .collect();
    rings.sort_by(|a, b| poly::area(b).abs().total_cmp(&poly::area(a).abs()));
    let n = rings.len();
    let probe = |r: &[V2]| (r[0] + r[1]) * 0.5;
    let within =
        |i: usize, j: usize| poly::contains(std::slice::from_ref(&rings[j]), probe(&rings[i]));
    let depth: Vec<usize> = (0..n)
        .map(|i| (0..i).filter(|&j| within(i, j)).count())
        .collect();
    let tup = |r: &[V2], ccw: bool| -> Ring {
        let mut r = r.to_vec();
        if (poly::area(&r) > 0.0) != ccw {
            r.reverse();
        }
        r.into_iter().map(|p| (p.x, p.y)).collect()
    };
    let mut out: Vec<(usize, Island)> = (0..n)
        .filter(|&i| depth[i] % 2 == 0)
        .map(|i| (i, (tup(&rings[i], true), vec![])))
        .collect();
    for i in (0..n).filter(|&i| depth[i] % 2 == 1) {
        let parent = (0..i)
            .rev()
            .find(|&j| depth[j] + 1 == depth[i] && within(i, j));
        if let Some(o) = parent.and_then(|j| out.iter_mut().find(|o| o.0 == j)) {
            o.1 .1.push(tup(&rings[i], false));
        }
    }
    out.into_iter().map(|o| o.1).collect()
}

/// Plan islands of a face.
fn plan_rings(f: &MassFace) -> Vec<Island> {
    islands(
        f.outline
            .iter()
            .map(|r| r.iter().map(|p| v2(p.0, p.1)).collect())
            .collect(),
    )
}

/// Number of separate parts of a flat face (outer contours in its plane).
fn face_parts(f: &MassFace) -> usize {
    let n = v3(f.normal.0, f.normal.1, f.normal.2);
    f.outline
        .iter()
        .filter(|r| {
            let r: Vec<V3> = r.iter().map(|p| v3(p.0, p.1, p.2)).collect();
            let mut s = v3(0., 0., 0.);
            for i in 0..r.len() {
                s = s + r[i].cross(r[(i + 1) % r.len()]);
            }
            s.dot(n) > 1e-9
        })
        .count()
}

fn ring_centroid(r: &[(f64, f64)]) -> V2 {
    poly::centroid(&r.iter().map(|p| v2(p.0, p.1)).collect::<Vec<V2>>())
}

/// The island nearest to the element's current contour (`None` if there are no islands or the nearest one
/// is already taken by another element of the same face: ambiguous).
fn pick_island(isl: &[Island], current: Option<V2>, taken: &[usize]) -> Option<usize> {
    let c = current.unwrap_or(v2(0., 0.));
    let i = (0..isl.len()).min_by(|&a, &b| {
        let da = (ring_centroid(&isl[a].0) - c).len();
        let db = (ring_centroid(&isl[b].0) - c).len();
        da.total_cmp(&db)
    })?;
    (!taken.contains(&i)).then_some(i)
}

/// Center of the element's outer contour in plan (floor, roof).
fn element_centroid(db: &Connection, kind: &str, id: i64) -> Result<Option<V2>, Error> {
    let sql = match kind {
        "slab" => "SELECT x,y FROM slab_vertex WHERE slab=?1 AND ring=0 ORDER BY idx",
        "roof" => "SELECT x,y FROM roof_vertex WHERE roof=?1 ORDER BY idx",
        _ => return Ok(None),
    };
    let r: Ring = db
        .prepare_cached(sql)?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok((r.len() >= 3).then(|| ring_centroid(&r)))
}

fn option_of(db: &Connection, kind: &str, id: i64) -> Result<Option<i64>, Error> {
    Ok(db
        .prepare_cached("SELECT option_id FROM option_member WHERE kind=?1 AND ref=?2")?
        .query_row(params![kind, id], |r| r.get(0))
        .optional()?)
}

fn inside(p: (f64, f64), ring: &[(f64, f64)]) -> bool {
    let n = ring.len();
    (0..n).fold(false, |odd, i| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let cut = (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0);
        odd ^ cut
    })
}

/// Elevation of the element's own level (face offsets are measured from it).
fn host_elev(db: &Connection, kind: &str, id: i64) -> Result<f64, Error> {
    if !ELEMENT_TABLES.contains(&kind) {
        return invalid(format!("unknown element kind {kind}"));
    }
    let l: i64 = db.query_row(
        &format!("SELECT level FROM {kind} WHERE id=?1"),
        [id],
        |r| r.get(0),
    )?;
    elev(db, l)
}

/// Elevation of the face bottom.
fn face_zmin(f: &MassFace) -> f64 {
    f.outline
        .iter()
        .flatten()
        .map(|p| p.2)
        .fold(f64::MAX, f64::min)
}

/// Roof edge slopes for a face: a horizontal face gives every edge `flat_deg`; an inclined face gives
/// the face slope on the eave edges (at the lowest elevation; if the face bottom is a single vertex, on the
/// edges nearest to the bottom), the rest are gables.
fn roof_slopes(f: &MassFace, ring: &[(f64, f64)], flat_deg: f64) -> Vec<Option<f64>> {
    if f.class == FaceClass::Up {
        return vec![Some(flat_deg); ring.len()];
    }
    let n = f.normal;
    let deg = n.2.clamp(-1.0, 1.0).acos().to_degrees();
    let p0 = f.outline[0][0];
    let z = |p: (f64, f64)| p0.2 - (n.0 * (p.0 - p0.0) + n.1 * (p.1 - p0.1)) / n.2;
    let zmin = face_zmin(f);
    let k = ring.len();
    let edge_z = |i: usize| (z(ring[i]) + z(ring[(i + 1) % k])) * 0.5;
    let mut out: Vec<Option<f64>> = (0..k)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % k]);
            ((z(a) - zmin).abs() < 1e-6 && (z(b) - zmin).abs() < 1e-6).then_some(deg)
        })
        .collect();
    if out.iter().all(Option::is_none) && k > 0 {
        let low = (0..k).map(edge_z).fold(f64::MAX, f64::min);
        for (i, o) in out.iter_mut().enumerate() {
            if (edge_z(i) - low).abs() < 1e-6 {
                *o = Some(deg);
            }
        }
    }
    out
}

/// Kind of the operation that created the face (`None` if the face is not in the history).
fn face_sig(form: &Form, tag: u32) -> Option<&'static str> {
    let op = tag_op(tag) as usize;
    form.op_kinds().get(op.checked_sub(1)?).copied()
}

/// A face by its history tag for a measurement anchor: found only while the operation that made
/// it still has the recorded kind (`op`), so a renumbered neighbour never stands in for it.
/// `None`: the mass or the face is gone.
pub(crate) fn anchor_face(
    db: &Connection,
    mass: i64,
    tag: u32,
    op: &str,
) -> Result<Option<MassFace>, Error> {
    if !crate::measure::row_exists(db, "mass", mass)? {
        return Ok(None);
    }
    let s = read(db, mass)?;
    if face_sig(&s.form, tag) != Some(op) {
        return Ok(None);
    }
    let b = world(db, &s)?;
    Ok(faces_of(db, mass, &b)?.into_iter().find(|f| f.tag == tag))
}

/// The kind of the operation that made a face now (what a new anchor records).
pub(crate) fn anchor_face_op(db: &Connection, mass: i64, tag: u32) -> Result<Option<String>, Error> {
    if !crate::measure::row_exists(db, "mass", mass)? {
        return Ok(None);
    }
    Ok(face_sig(&read(db, mass)?.form, tag).map(str::to_string))
}

/// World body of a mass for measurements; `None` when the mass is gone.
pub(crate) fn anchor_body(db: &Connection, mass: i64) -> Result<Option<Body>, Error> {
    if !crate::measure::row_exists(db, "mass", mass)? {
        return Ok(None);
    }
    Ok(Some(world(db, &read(db, mass)?)?))
}

fn face(db: &Connection, mass: i64, tag: u32) -> Result<(MassSpec, MassFace), Error> {
    let s = read(db, mass)?;
    let b = world(db, &s)?;
    let f = faces_of(db, mass, &b)?
        .into_iter()
        .find(|f| f.tag == tag)
        .map_or_else(|| invalid(format!("mass {mass}: no face {tag}")), Ok)?;
    Ok((s, f))
}

fn set_slab(
    db: &Connection,
    inv: Inv,
    id: i64,
    offset: Option<f64>,
    outer: &[(f64, f64)],
    holes: &[Ring],
) -> Result<Inv, Error> {
    let inv = inv
        .delete("slab_vertex", "slab", id)
        .restore(db, "slab", "id", id)?
        .restore(db, "slab_vertex", "slab", id)?;
    if let Some(o) = offset {
        db.execute("UPDATE slab SET offset=?1 WHERE id=?2", params![o, id])?;
    }
    db.execute("DELETE FROM slab_vertex WHERE slab=?1", [id])?;
    for (k, r) in std::iter::once(outer)
        .chain(holes.iter().map(|h| h.as_slice()))
        .enumerate()
    {
        for (i, p) in r.iter().enumerate() {
            db.execute(
                "INSERT INTO slab_vertex VALUES (?1,?2,?3,?4,?5)",
                params![id, k as i64, i as i64, p.0, p.1],
            )?;
        }
    }
    Ok(inv)
}

/// Element on face `f`; `false` if the face no longer suits this element or is
/// ambiguous (split into parts that cannot be matched unambiguously). `taken` is the
/// set of face islands already occupied by other elements.
fn sync_face(
    db: &Connection,
    inv: Inv,
    kind: &str,
    id: i64,
    f: &MassFace,
    taken: &mut Vec<usize>,
) -> Result<(Inv, bool), Error> {
    let e = host_elev(db, kind, id)?;
    match kind {
        "wall" | "curtain_wall" => {
            let line = wall_line(f).filter(|_| face_parts(f) == 1);
            let Some((a, b, z0, h)) = line else {
                return Ok((inv, false));
            };
            let inv = inv.restore(db, kind, "id", id)?;
            db.execute(
                &format!("UPDATE {kind} SET ax=?1,ay=?2,bx=?3,by=?4,base_offset=?5,height=?6 WHERE id=?7"),
                params![a.0, a.1, b.0, b.1, z0 - e, h, id],
            )?;
            Ok((inv, true))
        }
        "slab" => {
            if !matches!(f.class, FaceClass::Up | FaceClass::Down) {
                return Ok((inv, false));
            }
            let isl = plan_rings(f);
            let Some(k) = pick_island(&isl, element_centroid(db, kind, id)?, taken) else {
                return Ok((inv, false));
            };
            taken.push(k);
            let (outer, holes) = &isl[k];
            let inv = set_slab(db, inv, id, Some(face_zmin(f) - e), outer, holes)?;
            Ok((inv, true))
        }
        "roof" => {
            if !(matches!(f.class, FaceClass::Up | FaceClass::Sloped) && f.normal.2 > 0.0) {
                return Ok((inv, false));
            }
            let isl = plan_rings(f);
            let Some(k) = pick_island(&isl, element_centroid(db, kind, id)?, taken) else {
                return Ok((inv, false));
            };
            taken.push(k);
            let ring = &isl[k].0;
            let flat: Option<f64> = db
                .query_row(
                    "SELECT slope FROM roof_vertex WHERE roof=?1 ORDER BY idx",
                    [id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            let slopes = roof_slopes(f, ring, flat.unwrap_or(0.0));
            let inv = inv
                .delete("roof_vertex", "roof", id)
                .restore(db, "roof", "id", id)?
                .restore(db, "roof_vertex", "roof", id)?;
            db.execute(
                "UPDATE roof SET offset=?1 WHERE id=?2",
                params![face_zmin(f) - e, id],
            )?;
            // the edges keep their own overhangs while their count stays
            let mut eaves = crate::roofs::edge_overhangs(db, id)?;
            if eaves.len() != ring.len() {
                eaves = vec![None; ring.len()];
            }
            db.execute("DELETE FROM roof_vertex WHERE roof=?1", [id])?;
            for (i, (p, s)) in ring.iter().zip(&slopes).enumerate() {
                db.execute(
                    "INSERT INTO roof_vertex(roof, idx, x, y, slope, overhang) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![id, i as i64, p.0, p.1, s, eaves[i]],
                )?;
            }
            Ok((inv, true))
        }
        _ => Ok((inv, false)),
    }
}

/// Islands of a form floor at elevation z.
fn floor_rings(b: &Body, z: f64) -> Vec<Island> {
    islands(gm::section_rings(b, z + 1e-9))
}

fn hosts_of(db: &Connection, mass: i64) -> Result<Vec<MassHost>, Error> {
    let mut st = db.prepare_cached(
        "SELECT kind,ref,mass,face,level,orphan FROM mass_host WHERE mass=?1 ORDER BY kind,ref",
    )?;
    let r = st.query_map([mass], |r| {
        Ok(MassHost {
            kind: r.get(0)?,
            id: r.get(1)?,
            mass: r.get(2)?,
            face: r.get(3)?,
            floor_level: r.get(4)?,
            orphan: r.get::<_, i64>(5)? != 0,
        })
    })?;
    Ok(r.collect::<Result<_, _>>()?)
}

/// Resync of form elements (one solid evaluation): a face is found by tag and by the kind of the
/// operation that created it, a part of a face (floor) by the nearest contour; a missing or
/// ambiguous face leaves the binding orphaned and the element untouched.
fn sync_hosts(db: &Connection, mass: i64, mut inv: Inv) -> Result<Inv, Error> {
    let hs = hosts_of(db, mass)?;
    if hs.is_empty() {
        return Ok(inv);
    }
    let s = read(db, mass)?;
    let body = world(db, &s).ok();
    let faces = match &body {
        Some(b) => faces_of(db, mass, b)?,
        None => vec![],
    };
    let sigs: Vec<(String, i64, Option<String>)> = db
        .prepare_cached("SELECT kind,ref,sig FROM mass_host WHERE mass=?1")?
        .query_map([mass], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    // occupied islands per (kind, face, floor level, option, phases): a slab and a roof share a top face
    let mut taken: Vec<(_, Vec<usize>)> = vec![];
    let phases = PhaseIndex::load(db)?;
    for h in hs {
        // a pinned element stays in place and does not fail the form or level edit
        if crate::groups::is_pinned_in(db, &h.kind, h.id)? {
            continue;
        }
        // elements of other options or phases share a face without competing for it
        let when = phases.get(&h.kind, h.id);
        let slot = (h.kind.clone(), h.face, h.floor_level, option_of(db, &h.kind, h.id)?, when.created, when.demolished);
        let i = match taken.iter().position(|t| slot == t.0) {
            Some(i) => i,
            None => {
                taken.push((slot, vec![]));
                taken.len() - 1
            }
        };
        let sig = sigs.iter().find(|x| x.0 == h.kind && x.1 == h.id).and_then(|x| x.2.clone());
        let ok;
        (inv, ok) = sync_one(db, inv, &s.form, body.as_ref(), &faces, &h, sig, &mut taken[i].1)?;
        if ok == h.orphan {
            inv = inv.sql(
                "UPDATE mass_host SET orphan=?1 WHERE kind=?2 AND ref=?3",
                vec![(h.orphan as i64).into(), h.kind.clone().into(), h.id.into()],
            );
            db.execute(
                "UPDATE mass_host SET orphan=?1 WHERE kind=?2 AND ref=?3",
                params![(!ok) as i64, h.kind, h.id],
            )?;
        }
    }
    Ok(inv)
}

/// Moves one bound element to its face or level of the form; `false` when that is gone.
#[allow(clippy::too_many_arguments)]
fn sync_one(
    db: &Connection,
    inv: Inv,
    form: &Form,
    body: Option<&Body>,
    faces: &[MassFace],
    h: &MassHost,
    sig: Option<String>,
    used: &mut Vec<usize>,
) -> Result<(Inv, bool), Error> {
    Ok(match (h.floor_level, body) {
        (Some(l), Some(b)) if h.kind == "slab" => {
            let isl = floor_rings(b, elev(db, l)?);
            match pick_island(&isl, element_centroid(db, "slab", h.id)?, used) {
                Some(k) => {
                    used.push(k);
                    (set_slab(db, inv, h.id, None, &isl[k].0, &isl[k].1)?, true)
                }
                None => (inv, false),
            }
        }
        (Some(_), _) => (inv, false),
        (None, _) => {
            let same = face_sig(form, h.face).map(str::to_string) == sig || sig.is_none();
            match faces.iter().find(|f| f.tag == h.face).filter(|_| same) {
                Some(f) => sync_face(db, inv, &h.kind, h.id, f, used)?,
                None => (inv, false),
            }
        }
    })
}

type Row = Vec<rusqlite::types::Value>;

/// The stored values of an element and its outline rings, to see whether following the form
/// would change it.
fn element_shape(db: &Connection, kind: &str, id: i64) -> Result<(Row, Vec<Vec<Row>>), Error> {
    let cols = |r: &rusqlite::Row, from: usize| -> rusqlite::Result<Row> {
        (from..r.as_ref().column_count()).map(|i| r.get(i)).collect()
    };
    let row = db.query_row(&format!("SELECT * FROM {kind} WHERE id=?1"), [id], |r| cols(r, 0))?;
    let sql = match kind {
        "slab" => "SELECT ring,x,y FROM slab_vertex WHERE slab=?1 ORDER BY ring,idx",
        "roof" => "SELECT 0,x,y,slope FROM roof_vertex WHERE roof=?1 ORDER BY idx",
        _ => return Ok((row, vec![])),
    };
    let points: Vec<(i64, Row)> = db
        .prepare_cached(sql)?
        .query_map([id], |r| Ok((r.get(0)?, cols(r, 1)?)))?
        .collect::<Result<_, _>>()?;
    let mut rings: Vec<Vec<Row>> = vec![];
    let mut last = None;
    for (ring, p) in points {
        if last != Some(ring) {
            rings.push(vec![]);
            last = Some(ring);
        }
        if let Some(r) = rings.last_mut() {
            r.push(p);
        }
    }
    Ok((row, rings))
}

fn same_row(a: &[rusqlite::types::Value], b: &[rusqlite::types::Value]) -> bool {
    use rusqlite::types::Value::Real;
    a.len() == b.len()
        && a.iter().zip(b).all(|p| match p {
            (Real(x), Real(y)) => (x - y).abs() < 1e-6,
            (x, y) => x == y,
        })
}

/// The same outline, wherever it starts and whichever way it runs.
fn same_ring(a: &[Row], b: &[Row]) -> bool {
    let n = a.len();
    n == b.len()
        && (n == 0
            || (0..n).any(|k| (0..n).all(|i| same_row(&a[i], &b[(i + k) % n])))
            || (0..n).any(|k| (0..n).all(|i| same_row(&a[i], &b[(k + n - i) % n]))))
}

/// All forms with bound elements (after level elevations change).
fn sync_all(db: &Connection, mut inv: Inv) -> Result<Inv, Error> {
    let ids: Vec<i64> = db
        .prepare("SELECT DISTINCT mass FROM mass_host ORDER BY mass")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        inv = sync_hosts(db, id, inv)?;
    }
    Ok(inv)
}

/// Element tables referenced by bindings and joins.
const ELEMENT_TABLES: [&str; 7] = [
    "wall",
    "slab",
    "roof",
    "curtain_wall",
    "col",
    "beam",
    "mass",
];

fn drop_rows(db: &Connection, mut inv: Inv, table: &str, sql: &str, k: &str) -> Result<Inv, Error> {
    let rows: Vec<i64> = db
        .prepare(sql)?
        .query_map([k], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for r in rows {
        inv = inv.restore(db, table, "rowid", r)?;
        db.execute(&format!("DELETE FROM {table} WHERE rowid=?1"), [r])?;
    }
    Ok(inv)
}

/// After every operation: bindings and joins of deleted elements are removed (undo restores
/// them) so a new element with the same id does not inherit them; a change of level elevations
/// rebuilds the elements from their forms.
pub(crate) fn after_op(db: &Connection, kind: &str, mut inv: Inv) -> Result<Inv, Error> {
    let any: i64 = db.query_row(
        "SELECT (SELECT count(*) FROM mass_host)+(SELECT count(*) FROM geom_join)\
         +(SELECT count(*) FROM mass_paint)",
        [],
        |r| r.get(0),
    )?;
    if any == 0 {
        return Ok(inv);
    }
    let moved = levels_changed(db)?;
    if moved || kind.starts_with("level") {
        inv = sync_all(db, inv)?;
    }
    for t in ELEMENT_TABLES {
        let q = format!(
            "SELECT rowid FROM mass_host WHERE kind=?1 AND ref NOT IN (SELECT id FROM {t})"
        );
        inv = drop_rows(db, inv, "mass_host", &q, t)?;
        for c in ["winner", "loser"] {
            let q = format!(
                "SELECT rowid FROM geom_join WHERE {c}_kind=?1 AND {c} NOT IN (SELECT id FROM {t})"
            );
            inv = drop_rows(db, inv, "geom_join", &q, t)?;
        }
    }
    for t in ["mass_host", "mass_paint"] {
        let q = format!("SELECT rowid FROM {t} WHERE mass NOT IN (SELECT id FROM mass) AND ?1=?1");
        inv = drop_rows(db, inv, t, &q, "")?;
    }
    Ok(inv)
}

fn cache_key(form: &str, level: f64, zs: &[f64]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    form.hash(&mut h);
    level.to_bits().hash(&mut h);
    zs.iter().for_each(|z| z.to_bits().hash(&mut h));
    format!("{:016x}", h.finish())
}

/// Form floors (only changed forms, by history and elevation key) and the volumes of elements
/// cut by joins.
pub(crate) fn regenerate(db: &Connection, taken: &[ColumnCut]) -> Result<(), Error> {
    db.execute(
        "DELETE FROM mass_qty WHERE mass NOT IN (SELECT id FROM mass)",
        [],
    )?;
    db.execute(
        "DELETE FROM mass_cache WHERE mass NOT IN (SELECT id FROM mass)",
        [],
    )?;
    let lv = levels(db)?;
    let zs: Vec<f64> = lv.iter().map(|l| l.1).collect();
    let rows: Vec<(i64, i64, String, i64)> = db
        .prepare("SELECT id,level,form,void FROM mass ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    for (id, level, form, void) in rows {
        let le = lv.iter().find(|l| l.0 == level).map_or(f64::NAN, |l| l.1);
        let key = cache_key(&format!("{form}{void}"), le, &zs);
        let old: Option<String> = db
            .query_row("SELECT key FROM mass_cache WHERE mass=?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        if old.as_deref() == Some(key.as_str()) {
            continue;
        }
        db.execute("DELETE FROM mass_qty WHERE mass=?1", [id])?;
        if void == 0 {
            if let Ok(b) = read(db, id).and_then(|s| world(db, &s)) {
                for (z, a, p) in gm::floors(&b, &zs) {
                    if let Some(l) = lv.iter().find(|l| l.1 == z) {
                        db.execute(
                            "INSERT OR REPLACE INTO mass_qty VALUES (?1,?2,?3,?4)",
                            params![id, l.0, a, p],
                        )?;
                    }
                }
            }
        }
        db.execute(
            "INSERT OR REPLACE INTO mass_cache VALUES (?1,?2)",
            params![id, key],
        )?;
    }
    join_quantities(db, taken)
}

/// Query rows as text (for the cache key); parameter `?1` is the id, if the query has one.
fn dump(db: &Connection, sql: &str, id: i64, out: &mut String) -> Result<(), Error> {
    let mut st = db.prepare_cached(sql)?;
    let n = st.column_count();
    let mut rows = if st.parameter_count() > 0 {
        st.query([id])?
    } else {
        st.query([])?
    };
    while let Some(r) = rows.next()? {
        for i in 0..n {
            let v: rusqlite::types::Value = r.get(i)?;
            out.push_str(&format!("{v:?}|"));
        }
        out.push('\n');
    }
    Ok(())
}

/// The other walls of the level that may run through wall `id`, by the boxes of their axes, with
/// their types.
fn walls_near(db: &Connection, id: i64) -> Result<Vec<(i64, i64)>, Error> {
    // more than a wall is thick; an arc stays within its chord times its bulge
    let sql = "WITH b AS (SELECT id,wtype,min(ax,bx)-p AS x0,max(ax,bx)+p AS x1,min(ay,by)-p AS y0,max(ay,by)+p AS y1 \
               FROM (SELECT *,2.0+abs(bulge)*(abs(bx-ax)+abs(by-ay)) AS p FROM wall \
               WHERE level=(SELECT level FROM wall WHERE id=?1))) \
               SELECT o.id,o.wtype FROM b AS w JOIN b AS o ON o.id<>w.id AND o.x0<=w.x1 AND w.x0<=o.x1 AND o.y0<=w.y1 AND w.y0<=o.y1 \
               WHERE w.id=?1 ORDER BY o.id";
    let mut st = db.prepare_cached(sql)?;
    let ids = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

/// Source data of an element's solid (everything it depends on), for the cut cache key.
fn element_sig(db: &Connection, kind: &str, id: i64, shapes: &mut crate::cuts::Shapes) -> Result<String, Error> {
    let mut s = format!("{kind}:{id}\n");
    dump(db, "SELECT id,elevation FROM level ORDER BY id", id, &mut s)?;
    let qs: &[&str] = match kind {
        "mass" => &["SELECT form,void FROM mass WHERE id=?1"],
        "wall" => &[
            "SELECT * FROM wall WHERE level=(SELECT level FROM wall WHERE id=?1) ORDER BY id",
            "SELECT * FROM opening WHERE wall IN (SELECT id FROM wall WHERE level=\
             (SELECT level FROM wall WHERE id=?1)) ORDER BY id",
            "SELECT * FROM wall_type_layer ORDER BY wtype,pos",
            "SELECT * FROM opening_shape ORDER BY opening",
            "SELECT * FROM wall_profile WHERE wall IN (SELECT id FROM wall WHERE level=\
             (SELECT level FROM wall WHERE id=?1)) ORDER BY wall",
        ],
        "slab" => &[
            "SELECT * FROM slab WHERE id=?1",
            "SELECT * FROM slab_vertex WHERE slab=?1 ORDER BY ring,idx",
            "SELECT * FROM slab_type_layer ORDER BY stype,pos",
        ],
        "roof" => &[
            "SELECT * FROM roof WHERE id=?1",
            "SELECT * FROM roof_vertex WHERE roof=?1 ORDER BY idx",
            "SELECT * FROM roof_core_qty WHERE roof=?1",
            "SELECT * FROM slab_type_layer ORDER BY stype,pos",
        ],
        "col" | "beam" => &[
            "SELECT * FROM col ORDER BY id",
            "SELECT * FROM beam ORDER BY id",
            "SELECT * FROM member_type ORDER BY id",
        ],
        "comp" => &[
            "SELECT * FROM comp WHERE id=?1",
            "SELECT t.vals, f.def FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE c.id=?1",
        ],
        "curtain_wall" => &[
            "SELECT * FROM curtain_wall WHERE id=?1",
            "SELECT * FROM curtain_panel WHERE cw=?1 ORDER BY i,j",
        ],
        _ => &[],
    };
    for q in qs {
        dump(db, q, id, &mut s)?;
    }
    if kind == "wall" {
        // which wall gives way where two run through each other; the words set earlier figures apart
        s.push_str("crossed, openings at joints\n");
        for t in ["wall_layer_flag", "wall_join", "wall_stack", "wall_wrap"] {
            if crate::wall_edit::has_table(db, t)? {
                dump(db, &format!("SELECT * FROM {t} ORDER BY 1,2"), id, &mut s)?;
            }
        }
        // the bottom comes from a slab or a profile; "core, bottom" sets apart what earlier versions kept
        let base = crate::cuts::base_profile(db, shapes, id)?;
        let wtype: Option<i64> = db.query_row("SELECT wtype FROM wall WHERE id=?1", [id], |r| r.get(0)).optional()?;
        let core = wtype.map(|t| crate::layer_core::wall_core(db, t)).transpose()?;
        s.push_str(&format!("core, bottom|{core:?}|{base:?}\n"));
        // a wall that runs through this one takes less above a raised bottom, and its core more
        // than its finish under a roof
        for (w, wtype) in walls_near(db, id)? {
            s.push_str(&format!("core of {w}|{:?}\n", crate::layer_core::wall_core(db, wtype)?));
            if let Some(b) = crate::cuts::base_profile(db, shapes, w)? {
                s.push_str(&format!("bottom of {w}|{b:?}\n"));
            }
        }
    }
    // a share measured on the upright body of a leaning wall is measured again
    if kind == "wall" && !crate::walls::effective_lean(db, id, false)?.is_plain() {
        s.push_str("leans\n");
    }
    Ok(s)
}

/// Everything [`joined_parts_in`] reads for a wall with a reveal: equal texts, equal bodies. The
/// joined outlines of the wall stand for its neighbours.
pub(crate) fn revealed_key(db: &Connection, level: i64, id: i64, bulk: &mut Bulk) -> Result<String, Error> {
    let lw = bulk.level_walls(db, level)?;
    let mut s = String::new();
    dump(db, "SELECT * FROM wall WHERE id=?1", id, &mut s)?;
    dump(
        db,
        "SELECT along,width,sill,height,id,id IN (SELECT opening FROM opening_shape) FROM opening WHERE wall=?1 ORDER BY id",
        id,
        &mut s,
    )?;
    let wtype: i64 = db.query_row("SELECT wtype FROM wall WHERE id=?1", [id], |r| r.get(0))?;
    let core = crate::layer_core::wall_core(db, wtype)?;
    let base = crate::cuts::base_profile(db, &mut bulk.shapes, id)?;
    let (places, none) = (bulk.places(db, level)?, Places::default());
    let at = places.get(&id).unwrap_or(&none);
    let layers: Vec<_> = at.layers.iter().map(|&i| &lw.layers[i]).collect();
    let joint = lw.pieces.get(&id).map(|p| (&p.fillers, p.band));
    let past: Vec<_> = at.past.iter().map(|&i| &lw.past[i]).collect();
    let reveals: Vec<_> = at.reveals.iter().map(|&i| &lw.reveals[i]).collect();
    s.push_str(&format!("{core:?}|{base:?}|{layers:?}|{joint:?}|{past:?}|{reveals:?}\n"));
    let mut own = db.prepare_cached("SELECT 1 FROM host_cut_reveal WHERE comp=?1 AND wall=?2")?;
    for (k, i) in cutters_in(db, "wall", id, bulk)? {
        if k != "comp" || !own.exists(params![i, id])? {
            s.push_str(&element_sig(db, &k, i, &mut bulk.shapes)?);
        }
    }
    Ok(s)
}

/// Level elevations changed since the last check (including by a batch edit).
fn levels_changed(db: &Connection) -> Result<bool, Error> {
    let mut s = String::new();
    dump(db, "SELECT id,elevation FROM level ORDER BY id", 0, &mut s)?;
    let key = cache_key(&s, 0.0, &[]);
    let old: Option<String> = db
        .query_row(
            "SELECT key FROM join_cache WHERE kind='levels' AND ref=0",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if old.as_deref() == Some(key.as_str()) {
        return Ok(false);
    }
    db.execute(
        "INSERT OR REPLACE INTO join_cache(kind,ref,key,ratios) VALUES ('levels',0,?1,'')",
        [&key],
    )?;
    Ok(old.is_some())
}

/// What columns took out of one layer: those joined to the wall or slab and the others.
#[derive(Default)]
struct ColumnPart {
    joined: f64,
    free: f64,
}

/// "wall" or "slab" of a stored kind.
fn layered(kind: &str) -> &'static str {
    if kind == "wall" { "wall" } else { "slab" }
}

/// (kind, wall or slab, column) of every join between them, whichever cuts.
pub(crate) fn column_joins(db: &Connection) -> Result<HashSet<(&'static str, i64, i64)>, Error> {
    let rows = db
        .prepare(
            "SELECT loser_kind, loser, winner FROM geom_join WHERE winner_kind='col' AND loser_kind IN ('wall','slab') \
             UNION SELECT winner_kind, winner, loser FROM geom_join WHERE loser_kind='col' AND winner_kind IN ('wall','slab')",
        )?
        .query_map([], |r| Ok((layered(&r.get::<_, String>(0)?), r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// [`ColumnPart`] by wall or slab and layer.
struct HostColumns(BTreeMap<(&'static str, i64), BTreeMap<i64, ColumnPart>>);

impl HostColumns {
    fn read(db: &Connection, taken: &[ColumnCut]) -> Result<Self, Error> {
        let mut out: BTreeMap<(&'static str, i64), BTreeMap<i64, ColumnPart>> = BTreeMap::new();
        if taken.is_empty() {
            return Ok(Self(out));
        }
        let pairs = column_joins(db)?;
        let won: HashSet<(i64, i64)> = db
            .prepare("SELECT winner, loser FROM geom_join WHERE winner_kind='col' AND loser_kind='wall'")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for t in taken {
            let part = out.entry((t.kind, t.host)).or_default().entry(t.pos).or_default();
            // a join is measured by layer and misses the tier rows of a stacked wall: there the
            // column that cuts the wall stays taken out as it is
            let tier = t.kind == "wall" && t.pos >= crate::wall_edit::TIER_POS && won.contains(&(t.col, t.host));
            match pairs.contains(&(t.kind, t.host, t.col)) && !tier {
                true => part.joined += t.volume,
                false => part.free += t.volume,
            }
        }
        Ok(Self(out))
    }
}

/// Volumes of join losers are reduced by the cut part, per layer (quantities of walls,
/// floors, roofs and members have just been fully recomputed). CSG runs only for
/// changed pairs: layer fractions are kept in `join_cache`, keyed by the element's source data and
/// that of its cutting solids.
///
/// `taken` is what upright columns took out of walls and slabs before: a column joined to its wall
/// or slab is in the join already and is put back first.
fn join_quantities(db: &Connection, taken: &[ColumnCut]) -> Result<(), Error> {
    let mut targets: Vec<(String, i64)> = vec![];
    let mut seen: HashSet<(String, i64)> = HashSet::new();
    let own: HashSet<i64> = db
        .prepare_cached("SELECT comp FROM host_cut_reveal")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for (w, l) in join_rows(db)? {
        // measured with the wall itself
        if w.0 == "comp" && own.contains(&w.1) {
            continue;
        }
        let t = if is_void(db, &l.0, l.1)? { w } else { l };
        if seen.insert(t.clone()) {
            targets.push(t);
        }
    }
    let cached: Vec<(String, i64)> = db
        .prepare("SELECT kind,ref FROM join_cache WHERE kind<>'levels'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for c in cached.iter().filter(|c| !seen.contains(*c)) {
        db.execute(
            "DELETE FROM join_cache WHERE kind=?1 AND ref=?2",
            params![c.0, c.1],
        )?;
    }
    let mut columns = HostColumns::read(db, taken)?;
    // the wall or slab stays whole where it cuts the column
    for ((kind, host), layers) in columns.0.iter().filter(|((k, h), _)| !seen.contains(&(k.to_string(), *h))) {
        let sql = match *kind {
            "wall" => "UPDATE wall_qty SET volume=volume+?1 WHERE wall=?2 AND pos=?3",
            _ => "UPDATE slab_qty SET volume=volume+?1 WHERE slab=?2 AND pos=?3",
        };
        for (pos, c) in layers.iter().filter(|(_, c)| c.joined > 0.0) {
            db.execute(sql, params![c.joined, host, pos])?;
        }
    }
    let mut bulk = Bulk::many();
    for (kind, id) in targets {
        not_stopped()?;
        let sql = match kind.as_str() {
            "wall" => "UPDATE wall_qty SET volume=volume*?1 WHERE wall=?2 AND pos=?3",
            "slab" => "UPDATE slab_qty SET volume=volume*?1 WHERE slab=?2 AND pos=?3",
            "roof" => "UPDATE roof_qty SET volume=volume*?1 WHERE roof=?2 AND ?3=?3",
            "col" | "beam" => "UPDATE member_qty SET volume=volume*?1 WHERE ref=?2 AND kind=?3",
            _ => continue,
        };
        let mut src = element_sig(db, &kind, id, &mut bulk.shapes)?;
        for (k, i) in cutters_in(db, &kind, id, &mut bulk)? {
            src.push_str(&element_sig(db, &k, i, &mut bulk.shapes)?);
        }
        let key = cache_key(&src, 0.0, &[]);
        let hit: Option<(String, String)> = db
            .query_row(
                "SELECT key,ratios FROM join_cache WHERE kind=?1 AND ref=?2",
                params![kind, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut ratios: Vec<(i64, f64)> = match hit {
            Some((k, r)) if k == key => serde_json::from_str(&r).unwrap_or_default(),
            _ => {
                let (Ok(plain), Ok(cut)) = (
                    element_parts_in(db, &kind, id, &mut bulk),
                    joined_parts_in(db, &kind, id, &mut bulk),
                ) else {
                    not_stopped()?;
                    // no ratio is applied, so none may be kept
                    db.execute("DELETE FROM join_cache WHERE kind=?1 AND ref=?2", params![kind, id])?;
                    continue;
                };
                let r: Vec<(i64, f64)> = plain
                    .iter()
                    .zip(&cut)
                    .filter_map(|((k, p), (_, c))| {
                        let (p, c) = (p.volume(), c.volume());
                        (p > 1e-12 && (p - c).abs() > 1e-12).then(|| (*k, (c / p).clamp(0.0, 1.0)))
                    })
                    .collect();
                db.execute(
                    "INSERT OR REPLACE INTO join_cache(kind,ref,key,ratios) VALUES (?1,?2,?3,?4)",
                    params![kind, id, key, serde_json::to_string(&r)?],
                )?;
                r
            }
        };
        if matches!(kind.as_str(), "wall" | "slab") {
            let kind = layered(&kind);
            let sql = match kind {
                "wall" => "UPDATE wall_qty SET volume=max(0.0,(volume+?1)*?2-?3) WHERE wall=?4 AND pos=?5",
                _ => "UPDATE slab_qty SET volume=max(0.0,(volume+?1)*?2-?3) WHERE slab=?4 AND pos=?5",
            };
            for (pos, c) in columns.0.remove(&(kind, id)).unwrap_or_default() {
                let left = ratios.iter().find(|r| r.0 == pos).map_or(1.0, |r| r.1);
                // the ratio is of the element before any column; a column without a join comes off after it
                db.execute(sql, params![c.joined + c.free, left, c.free, id, pos])?;
                ratios.retain(|r| r.0 != pos);
            }
        }
        for (pos, r) in ratios {
            match kind.as_str() {
                "col" | "beam" => db.execute(sql, params![r, id, member_kind(&kind)])?,
                _ => db.execute(sql, params![r, id, pos])?,
            };
        }
    }
    Ok(())
}

/// Kinds whose body in 3D is cut by joins and whose cut an export names when it leaves it out.
pub const CUT_KINDS: [&str; 6] = ["wall", "slab", "roof", "col", "beam", "curtain_wall"];

/// One of `cutters`, components aside, takes material from the element.
fn takes(db: &Connection, kind: &str, id: i64, cutters: &[(String, i64)], bulk: &mut Bulk) -> Result<bool, Error> {
    let parts = element_parts_in(db, kind, id, bulk)?;
    for (k, i) in cutters.iter().filter(|c| c.0 != "comp") {
        for (_, c) in element_parts_in(db, k, *i, bulk)? {
            if parts.iter().any(|(_, b)| b.volume() - b.subtract(&c, TOL).volume() > 1e-9) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Form warnings: orphaned element-to-face bindings.
pub(crate) fn warnings(db: &Connection) -> Result<Vec<crate::walls::ElementWarning>, Error> {
    let rows: Vec<(String, i64, i64, u32)> = db
        .prepare("SELECT kind,ref,mass,face FROM mass_host WHERE orphan=1 ORDER BY kind,ref")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let mut out: Vec<crate::walls::ElementWarning> = rows
        .into_iter()
        .filter_map(|(k, id, mass, face)| {
            let table = ELEMENT_TABLES.into_iter().find(|t| *t == k)?;
            Some(crate::walls::ElementWarning {
                table,
                id,
                message: format!(
                    "mass {mass}: hosting face {face} no longer exists or is ambiguous, element left in place"
                ),
            })
        })
        .collect();
    let ids: Vec<i64> = db
        .prepare("SELECT id FROM mass ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        if let Err(e) = read(db, id).and_then(|s| world(db, &s)) {
            out.push(crate::walls::ElementWarning {
                table: "mass",
                id,
                message: format!("mass {id}: history does not build: {e}"),
            });
        }
    }
    Ok(out)
}

/// Shifts a form inside a batch of the modify module: the caller has snapshotted the mass rows;
/// the returned inverse restores what the hosted elements changed.
pub(crate) fn shift_in(db: &Connection, id: i64, d: (f64, f64, f64)) -> Result<Inv, Error> {
    if ![d.0, d.1, d.2].iter().all(|v| v.is_finite()) {
        return invalid("move mass: offset");
    }
    if bool_link::shift_gone(db, id, d)? {
        return Ok(Inv::default());
    }
    // a linked result is driven by its operands; moving it directly would be undone silently
    bool_link::guard_edit(db, id)?;
    let mut s = read(db, id)?;
    let old = s.form.clone();
    s.form = moved(s.form, d);
    let s = prepare(db, &s, Some(&old))?;
    write(db, &s, Some(id))?;
    sync_hosts(db, id, Inv::default())
}

/// After a batch moved the forms `ids` with `shift_in`: recompute the boolean results that use
/// them once, so a batch moving both operands never sees a half-moved pair.
pub(crate) fn follow_shifted(db: &Connection, ids: &[i64]) -> Result<Inv, Error> {
    bool_link::follow_all(db, ids, Inv::default())
}

impl Model {
    pub fn add_mass(&mut self, s: &MassSpec) -> Result<i64, Error> {
        self.add_mass_painted(s, "")
    }

    /// A new form with every face painted `material` (empty: unpainted), as one undo step.
    pub(crate) fn add_mass_painted(&mut self, s: &MassSpec, material: &str) -> Result<i64, Error> {
        let s = &prepare(&self.db, s, None)?;
        let faces = if material.is_empty() { Default::default() } else { s.form.eval()?.tags() };
        self.op("mass_add", |db| {
            let id = write(db, s, None)?;
            for face in &faces {
                db.execute("INSERT INTO mass_paint VALUES (?1,?2,?3)", params![id, *face, material])?;
            }
            let inv = Inv::default()
                .delete("mass_paint", "mass", id)
                .delete("mass", "id", id);
            Ok((id, id, inv))
        })
    }

    pub fn mass(&self, id: i64) -> Result<MassSpec, Error> {
        read(&self.db, id)
    }

    pub fn masses(&self) -> Result<Vec<i64>, Error> {
        let mut st = self.db.prepare("SELECT id FROM mass ORDER BY id")?;
        let r = st.query_map([], |r| r.get(0))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// New form history; face- and floor-hosted elements are recomputed in the same operation.
    pub fn update_mass(&mut self, id: i64, s: &MassSpec) -> Result<(), Error> {
        bool_link::guard_edit(&self.db, id)?;
        let old = read(&self.db, id)?;
        let s = &prepare(&self.db, s, Some(&old.form))?;
        self.op("mass_edit", |db| {
            let inv = Inv::default().restore(db, "mass", "id", id)?;
            read(db, id)?;
            write(db, s, Some(id))?;
            let inv = sync_hosts(db, id, inv)?;
            let inv = bool_link::follow(db, id, inv)?;
            Ok(((), id, inv))
        })
    }

    /// Append a history step on top of the current form (push-pull, fillet, ...).
    pub fn edit_mass_form(
        &mut self,
        id: i64,
        f: impl FnOnce(Box<Form>) -> Form,
    ) -> Result<(), Error> {
        let mut s = self.mass(id)?;
        s.form = f(Box::new(s.form));
        self.update_mass(id, &s)
    }

    /// Number of the operation the next history step will get (for new face tags).
    pub fn next_mass_op(&self, id: i64) -> Result<u32, Error> {
        Ok(self.mass(id)?.form.root_op() + 1)
    }

    /// Push-pull preview without writing to the model (live display while dragging).
    pub fn preview_push_pull(&self, id: i64, face: u32, d: f64) -> Result<Body, Error> {
        let s = self.mass(id)?;
        let f = Form::PushPull {
            base: Box::new(s.form),
            face,
            d,
            keys: vec![],
        };
        Ok(f.eval()?.translated(v3(0., 0., elev(&self.db, s.level)?)))
    }

    /// Translates a form (one operation; face- and floor-hosted elements move with it). A linked
    /// boolean result moves by its parts.
    pub fn move_mass(&mut self, id: i64, d: (f64, f64, f64)) -> Result<(), Error> {
        self.move_masses(&[id], d)
    }

    /// [`Self::move_mass`] of several forms as one operation: a part of two of them moves once.
    pub fn move_masses(&mut self, ids: &[i64], d: (f64, f64, f64)) -> Result<(), Error> {
        crate::modify::finite(&[d.0, d.1, d.2])?;
        let all = bool_link::movable(&self.db, ids)?;
        let first = ids.first().copied().unwrap_or(0);
        self.op("mass_edit", |db| {
            let mut inv = Inv::default();
            for &id in &all {
                inv = inv.restore(db, "mass", "id", id)?;
            }
            for &id in &all {
                inv = inv.then(shift_in(db, id, d)?);
            }
            inv = inv.then(follow_shifted(db, &all)?);
            if d.0 != 0.0 || d.1 != 0.0 {
                let ts: Vec<crate::Target> = ids.iter().map(|id| crate::Target::Mass(*id)).collect();
                let mut s = crate::Snapshots::new();
                crate::modify::follow_whole(db, &mut s, &ts, &crate::modify::Xf::translate((d.0, d.1)))?;
                inv = inv.then(s.into_inv());
            }
            Ok(((), first, inv))
        })
    }

    pub fn delete_mass(&mut self, id: i64) -> Result<(), Error> {
        self.op("mass_delete", |db| {
            let inv = remove(db, id, Inv::default(), false)?;
            Ok(((), id, inv))
        })
    }

    /// Boolean operation on two forms of one level: `a` gets the history `a op b`, `b` is deleted;
    /// one undo step.
    pub fn combine_masses(&mut self, a: i64, b: i64, op: BoolOp) -> Result<(), Error> {
        // deleting the result `b` would bring its parts back beside the new form
        bool_link::guard_edit(&self.db, b)?;
        let (sa, sb) = (self.mass(a)?, self.mass(b)?);
        if a == b {
            return refuse("status.mass.join_same", "forms must differ");
        }
        let other = self.operand_form(a, b)?;
        // b's operations are numbered after a's inside the boolean
        let shift = sa.form.root_op();
        self.compound("mass_combine", |m| {
            m.op("mass_rehost", |db| {
                let inv = Inv::default()
                    .restore(db, "mass_host", "mass", b)?
                    .restore(db, "mass_paint", "mass", b)?;
                for t in ["mass_host", "mass_paint"] {
                    let rows: Vec<(i64, u32)> = db
                        .prepare(&format!("SELECT rowid,face FROM {t} WHERE mass=?1"))?
                        .query_map([b], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<Result<_, _>>()?;
                    for (row, face) in rows {
                        let f = if face == 0 {
                            0
                        } else {
                            ftag(tag_op(face) + shift, face & ((1 << LOCAL_BITS) - 1))
                        };
                        db.execute(
                            &format!("UPDATE {t} SET mass=?1,face=?2 WHERE rowid=?3"),
                            params![a, f, row],
                        )?;
                    }
                }
                Ok(((), a, inv))
            })?;
            let mut s = sa;
            s.form = Form::Bool {
                op,
                a: Box::new(s.form),
                b: Box::new(other),
            };
            m.update_mass(a, &s)?;
            m.delete_mass(b)
        })
    }

    /// The history of `b` as `a` counts heights: from the level of `a`.
    pub fn operand_form(&self, a: i64, b: i64) -> Result<Form, Error> {
        let (sa, sb) = (self.mass(a)?, self.mass(b)?);
        let dz = elev(&self.db, sb.level)? - elev(&self.db, sa.level)?;
        Ok(if dz == 0.0 { sb.form } else { moved(sb.form, (0.0, 0.0, dz)) })
    }

    /// Form solid in world coordinates.
    pub fn mass_body(&self, id: i64) -> Result<Body, Error> {
        world(&self.db, &self.mass(id)?)
    }

    pub fn mass_faces(&self, id: i64) -> Result<Vec<MassFace>, Error> {
        let b = self.mass_body(id)?;
        faces_of(&self.db, id, &b)
    }

    /// Paints a face with a material (None clears it).
    pub fn paint_face(
        &mut self,
        mass: i64,
        face: u32,
        material: Option<&str>,
    ) -> Result<(), Error> {
        if !self.mass_body(mass)?.polys.iter().any(|p| p.tag == face) {
            return invalid(format!("mass {mass}: no face {face}"));
        }
        self.op("mass_paint", |db| {
            let inv = Inv::default()
                .sql(
                    "DELETE FROM mass_paint WHERE mass=?1 AND face=?2",
                    vec![mass.into(), (face as i64).into()],
                )
                .restore(db, "mass_paint", "mass", mass)?;
            db.execute(
                "DELETE FROM mass_paint WHERE mass=?1 AND face=?2",
                params![mass, face],
            )?;
            if let Some(m) = material {
                db.execute(
                    "INSERT INTO mass_paint VALUES (?1,?2,?3)",
                    params![mass, face, m],
                )?;
            }
            Ok(((), mass, inv))
        })
    }

    fn link_host(
        &mut self,
        kind: &str,
        id: i64,
        mass: i64,
        face: u32,
        floor: Option<i64>,
    ) -> Result<(), Error> {
        let s = self.mass(mass)?;
        let sig = floor.is_none().then(|| face_sig(&s.form, face)).flatten();
        let role = if floor.is_some() { "floor" } else { "face" };
        self.op("mass_host", |db| {
            db.execute(
                "INSERT OR REPLACE INTO mass_host(kind,ref,mass,face,role,level,sig,orphan) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,0)",
                params![kind, id, mass, face, role, floor, sig],
            )?;
            let inv = Inv::default().sql(
                "DELETE FROM mass_host WHERE kind=?1 AND ref=?2",
                vec![kind.to_string().into(), id.into()],
            );
            Ok(((), id, inv))
        })
    }

    /// Element binding to a form face: (form, face).
    pub fn host_face(&self, kind: &str, id: i64) -> Result<Option<(i64, u32)>, Error> {
        Ok(self
            .db
            .query_row(
                "SELECT mass,face FROM mass_host WHERE kind=?1 AND ref=?2",
                params![kind, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// All element bindings to a form.
    pub fn mass_hosts(&self, mass: i64) -> Result<Vec<MassHost>, Error> {
        hosts_of(&self.db, mass)
    }

    /// Several model operations as one (one undo step); on error everything is rolled back.
    pub(crate) fn compound<T>(
        &mut self,
        kind: &str,
        f: impl FnOnce(&mut Model) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let before: i64 = self.db.query_row("SELECT coalesce(max(seq),0) FROM op", [], |r| r.get(0))?;
        let part = self.group_guard.enter(&self.db, kind)?;
        let out = f(self);
        self.group_guard.leave(part.back);
        match out.and_then(|v| self.group_guard.end(&self.db, part).map(|()| v)) {
            Ok(v) => {
                crate::ops::merge_ops(&mut self.db, kind, before)?;
                Ok(v)
            }
            Err(e) => {
                // all of it at once: one recompute, however many steps were made
                self.undo_to(before)?;
                Err(e)
            }
        }
    }

    fn planar_face(&self, mass: i64, tag: u32) -> Result<(MassSpec, MassFace, f64), Error> {
        let (s, f) = face(&self.db, mass, tag)?;
        if f.class == FaceClass::Curved {
            return Err(why("status.mass.face_curved", format!("mass {mass}: face {tag} is curved")));
        }
        let e = elev(&self.db, s.level)?;
        Ok((s, f, e))
    }

    /// Wall on a vertical form face (axis, base and height all follow the face).
    pub fn wall_by_face(&mut self, mass: i64, tag: u32, wall_type: i64) -> Result<i64, Error> {
        let (s, f, e) = self.planar_face(mass, tag)?;
        if face_parts(&f) > 1 {
            return refuse("status.mass.face_split", "wall by face: face is split into several parts");
        }
        if self.mass_face_covered("wall", mass, tag)? {
            return refuse("status.mass.face_taken", "wall by face: this face already has its wall");
        }
        let (a, b, z0, h) =
            wall_line(&f).map_or_else(|| refuse("status.mass.face_not_vertical", "wall by face: face is not vertical"), Ok)?;
        self.compound("mass_wall_by_face", |m| {
            let id = m.add_wall(&WallSpec {
                a,
                b,
                level: s.level,
                base_offset: z0 - e,
                height: h,
                wall_type,
                offset0: None,
            })?;
            m.link_host("wall", id, mass, tag, None)?;
            Ok(id)
        })
    }

    /// Curtain wall on a vertical form face (grid with step `spacing`).
    pub fn curtain_by_face(&mut self, mass: i64, tag: u32, spacing: f64) -> Result<i64, Error> {
        if !(spacing.is_finite() && spacing > 0.0) {
            return Err(why("dwg_modify.st.dist_bad", "curtain by face: spacing must be > 0"));
        }
        let (s, f, e) = self.planar_face(mass, tag)?;
        if face_parts(&f) > 1 {
            return refuse("status.mass.face_split", "curtain by face: face is split into several parts");
        }
        if self.mass_face_covered("curtain_wall", mass, tag)? {
            return refuse("status.mass.face_taken", "curtain by face: this face already has its curtain wall");
        }
        let (a, b, z0, h) =
            wall_line(&f).map_or_else(|| refuse("status.mass.face_not_vertical", "curtain by face: face is not vertical"), Ok)?;
        let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
        self.compound("mass_curtain_by_face", |m| {
            let id = m.add_curtain_wall(&CurtainSpec {
                level: s.level,
                name: format!("{} · \u{433}\u{440}\u{430}\u{43d}\u{44c} {tag}", s.name),
                a,
                b,
                bulge: 0.0,
                base_offset: z0 - e,
                height: h,
                u: GridLines::Spacing(spacing),
                v: GridLines::Spacing(spacing),
                interior: sec.clone(),
                border: sec,
                lines: LineSections::default(),
                top: vec![],
            })?;
            m.link_host("curtain_wall", id, mass, tag, None)?;
            Ok(id)
        })
    }

    /// Floors on a horizontal form face (top at the face, face holes
    /// are kept): one per each separate part of the face.
    pub fn slab_by_face(&mut self, mass: i64, tag: u32, slab_type: i64) -> Result<Vec<i64>, Error> {
        let (s, f, e) = self.planar_face(mass, tag)?;
        if !matches!(f.class, FaceClass::Up | FaceClass::Down) {
            return refuse("status.mass.face_not_level", "slab by face: face is not horizontal");
        }
        let isl = plan_rings(&f);
        if isl.is_empty() {
            return invalid("slab by face: no outline");
        }
        let isl = self.free_islands("slab", mass, tag, None, isl)?;
        if isl.is_empty() {
            return refuse("status.mass.face_taken", "slab by face: this face already has its floor");
        }
        self.compound("mass_slab_by_face", |m| {
            let mut out = vec![];
            for (outer, holes) in isl {
                let id = m.add_slab(&SlabSpec {
                    level: s.level,
                    slab_type,
                    offset: face_zmin(&f) - e,
                    outer,
                    holes,
                })?;
                m.link_host("slab", id, mass, tag, None)?;
                out.push(id);
            }
            Ok(out)
        })
    }

    /// Roof on a form face: a horizontal face gives all slopes the angle `slope_deg` (a small one
    /// means "flat"); an inclined face uses its own slope from the eave, the other edges are gables.
    pub fn roof_by_face(
        &mut self,
        mass: i64,
        tag: u32,
        slab_type: i64,
        slope_deg: f64,
    ) -> Result<Vec<i64>, Error> {
        let (s, f, e) = self.planar_face(mass, tag)?;
        if !(matches!(f.class, FaceClass::Up | FaceClass::Sloped) && f.normal.2 > 0.0) {
            return refuse("status.mass.face_not_up", "roof by face: face does not look up");
        }
        let isl = plan_rings(&f);
        if isl.is_empty() {
            return invalid("roof by face: no outline");
        }
        let isl = self.free_islands("roof", mass, tag, None, isl)?;
        if isl.is_empty() {
            return refuse("status.mass.face_taken", "roof by face: this face already has its roof");
        }
        self.compound("mass_roof_by_face", |m| {
            let mut out = vec![];
            for (ring, _) in isl {
                let slopes = roof_slopes(&f, &ring, slope_deg);
                let id = m.add_roof(&RoofSpec {
                    level: s.level,
                    slab_type,
                    offset: face_zmin(&f) - e,
                    overhang: 0.0,
                    fascia: 0.0,
                    kind: RoofKind::Footprint {
                        ring,
                        slopes,
                        mansard: None,
                    },
                })?;
                m.link_host("roof", id, mass, tag, None)?;
                out.push(id);
            }
            Ok(out)
        })
    }

    /// Floors by form floors: on each level inside the form, following the section contour (with
    /// holes); floors are bound to the form and rebuilt when it is edited.
    pub fn floor_slabs(&mut self, mass: i64, slab_type: i64) -> Result<Vec<i64>, Error> {
        let (plan, any) = self.floor_plan(mass)?;
        if plan.is_empty() {
            return match any {
                true => refuse("status.mass.floors_done", "floor slabs: every level already has its floor"),
                false => refuse("status.mass.no_level", "floor slabs: no level crosses the mass"),
            };
        }
        self.compound("mass_floors", |m| {
            let mut out = vec![];
            for (level, (outer, holes)) in plan {
                let id = m.add_slab(&SlabSpec {
                    level,
                    slab_type,
                    offset: 0.0,
                    outer,
                    holes,
                })?;
                m.link_host("slab", id, mass, 0, Some(level))?;
                out.push(id);
            }
            Ok(out)
        })
    }

    /// Every level inside the form has its floor: floor slabs would add nothing.
    pub fn mass_floors_complete(&self, mass: i64) -> Result<bool, Error> {
        let (plan, any) = self.floor_plan(mass)?;
        Ok(any && plan.is_empty())
    }

    /// Floors still missing, and whether any level crosses the form at all.
    fn floor_plan(&self, mass: i64) -> Result<(Vec<(i64, Island)>, bool), Error> {
        let b = self.mass_body(mass)?;
        let lv = levels(&self.db)?;
        let zs: Vec<f64> = lv.iter().map(|l| l.1).collect();
        let (mut plan, mut any) = (vec![], false);
        for (z, _, _) in gm::floors(&b, &zs) {
            let Some(l) = lv.iter().find(|l| l.1 == z) else {
                continue;
            };
            let rings = floor_rings(&b, z);
            any |= !rings.is_empty();
            for r in self.free_islands("slab", mass, 0, Some(l.0), rings)? {
                plan.push((l.0, r));
            }
        }
        Ok((plan, any))
    }

    /// The face parts without an element of this kind: each one already there takes its nearest.
    fn free_islands(
        &self,
        kind: &str,
        mass: i64,
        tag: u32,
        level: Option<i64>,
        isl: Vec<Island>,
    ) -> Result<Vec<Island>, Error> {
        let mut used = vec![];
        for h in self.hosts_standing(mass)? {
            if h.orphan || h.kind != kind || h.face != tag || h.floor_level != level || !self.stands_there(&h, &isl)? {
                continue;
            }
            if let Some(k) = pick_island(&isl, element_centroid(&self.db, kind, h.id)?, &used) {
                used.push(k);
            }
        }
        Ok(isl.into_iter().enumerate().filter(|(k, _)| !used.contains(k)).map(|x| x.1).collect())
    }

    /// The face already carries elements of `kind` wherever it can.
    pub fn mass_face_covered(&self, kind: &str, mass: i64, tag: u32) -> Result<bool, Error> {
        let mine: Vec<MassHost> = (self.hosts_standing(mass)?.into_iter())
            .filter(|h| !h.orphan && h.kind == kind && h.face == tag && h.floor_level.is_none())
            .collect();
        if mine.is_empty() {
            return Ok(false);
        }
        let (_, f, _) = self.planar_face(mass, tag)?;
        if matches!(kind, "slab" | "roof") {
            return Ok(self.free_islands(kind, mass, tag, None, plan_rings(&f))?.is_empty());
        }
        for h in &mine {
            // a pinned wall the form moved away from does not fill the face
            if !crate::groups::is_pinned_in(&self.db, &h.kind, h.id)? || self.wall_flush(h, &f)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Bound elements that take up their place today: of the main model or a primary option, built
    /// in the current phase and not yet demolished.
    fn hosts_standing(&self, mass: i64) -> Result<Vec<MassHost>, Error> {
        let (phases, now) = (self.phase_index()?, self.current_phase()?);
        let mut out = vec![];
        for h in hosts_of(&self.db, mass)? {
            let gone = matches!(
                phases.status(&h.kind, h.id, now),
                PhaseStatus::Future | PhaseStatus::Gone | PhaseStatus::Demolished | PhaseStatus::Temporary
            );
            let aside: bool = self
                .db
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM option_member m JOIN design_option o ON o.id=m.option_id \
                     WHERE m.kind=?1 AND m.ref=?2 AND o.is_primary=0)",
                )?
                .query_row(params![h.kind, h.id], |r| r.get(0))?;
            if !gone && !aside {
                out.push(h);
            }
        }
        Ok(out)
    }

    /// The wall or curtain wall still runs along the face.
    fn wall_flush(&self, h: &MassHost, f: &MassFace) -> Result<bool, Error> {
        let axis: (f64, f64, f64, f64) = self.db.query_row(
            &format!("SELECT ax,ay,bx,by FROM {} WHERE id=?1", h.kind),
            [h.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let mid = v2((axis.0 + axis.2) / 2.0, (axis.1 + axis.3) / 2.0);
        Ok(wall_line(f).is_some_and(|(a, b, _, _)| (mid - v2((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)).len() < 0.01))
    }

    /// Elements made from forms that no longer follow them: the face or level is gone, or a
    /// pinned one stayed while the form moved.
    pub fn mass_left(&self) -> Result<Vec<(String, i64)>, Error> {
        let masses: Vec<i64> = self
            .db
            .prepare_cached("SELECT DISTINCT mass FROM mass_host ORDER BY mass")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut out = vec![];
        for mass in masses {
            for h in self.hosts_standing(mass)? {
                if h.orphan || (crate::groups::is_pinned_in(&self.db, &h.kind, h.id)? && matches!(self.follows(&h), Ok(false))) {
                    out.push((h.kind, h.id));
                }
            }
        }
        Ok(out)
    }

    /// A pinned element is where the form would put it: it is moved on trial and put back.
    fn follows(&self, h: &MassHost) -> Result<bool, Error> {
        let s = read(&self.db, h.mass)?;
        let body = world(&self.db, &s)?;
        let faces = faces_of(&self.db, h.mass, &body)?;
        let sig: Option<String> = self.db.query_row(
            "SELECT sig FROM mass_host WHERE kind=?1 AND ref=?2",
            params![h.kind, h.id],
            |r| r.get(0),
        )?;
        let before = element_shape(&self.db, &h.kind, h.id)?;
        // a whole transaction: its rollback also forgets the rows noted as changed
        let tx = self.db.unchecked_transaction()?;
        // the pin would refuse the trial move; the rollback puts it back
        tx.execute("DELETE FROM el_pin WHERE kind=?1 AND ref=?2", params![h.kind, h.id])?;
        let moved = sync_one(&tx, Inv::default(), &s.form, Some(&body), &faces, h, sig, &mut vec![])
            .and_then(|(_, ok)| {
                let (row, rings) = element_shape(&tx, &h.kind, h.id)?;
                let outline = rings.len() == before.1.len() && rings.iter().zip(&before.1).all(|(a, b)| same_ring(a, b));
                Ok(ok && same_row(&before.0, &row) && outline)
            });
        tx.rollback()?;
        moved
    }

    /// A pinned floor or roof the form moved away from leaves its place free.
    fn stands_there(&self, h: &MassHost, isl: &[Island]) -> Result<bool, Error> {
        if !crate::groups::is_pinned_in(&self.db, &h.kind, h.id)? {
            return Ok(true);
        }
        let at = element_centroid(&self.db, &h.kind, h.id)?;
        // a U-shaped floor has its centroid outside its own outline
        Ok(at.is_some_and(|c| isl.iter().any(|i| inside((c.x, c.y), &i.0) || (ring_centroid(&i.0) - c).len() < 0.5)))
    }

    /// Join geometry: the winner is chosen by category priority (the first on ties);
    /// a void form always cuts.
    pub fn join_geometry(&mut self, a: (&str, i64), b: (&str, i64)) -> Result<(), Error> {
        let (w, l) = if join_priority(b.0) > join_priority(a.0) {
            (b, a)
        } else {
            (a, b)
        };
        self.set_join(w, l)
    }

    /// Cut: `cutter` (usually a void form) cuts `target`.
    pub fn cut_geometry(&mut self, cutter: (&str, i64), target: (&str, i64)) -> Result<(), Error> {
        self.set_join(cutter, target)
    }

    fn set_join(&mut self, w: (&str, i64), l: (&str, i64)) -> Result<(), Error> {
        element_body(&self.db, w.0, w.1)?;
        element_body(&self.db, l.0, l.1)?;
        if w == l {
            return refuse("status.mass.join_same", "join: same element");
        }
        let (w, l) = if is_void(&self.db, l.0, l.1)? && !is_void(&self.db, w.0, w.1)? {
            (l, w)
        } else {
            (w, l)
        };
        self.write_joins("mass_join", &[], &[((w.0.to_string(), w.1), (l.0.to_string(), l.1))])
    }

    /// One operation that takes away the joins `gone` (in either order) and writes `add`
    /// (winner, loser), each in place of what its pair had. The derived quantities follow once.
    pub(crate) fn write_joins(
        &mut self,
        kind: &str,
        gone: &[JoinRow],
        add: &[JoinRow],
    ) -> Result<(), Error> {
        let mut pairs = gone.iter().map(|p| (p, false)).chain(add.iter().map(|p| (p, true)));
        let first = gone.first().or(add.first()).map_or(0, |p| p.0 .1);
        self.op(kind, |db| {
            let (mut made, mut back) = (Inv::default(), Inv::default());
            pairs.try_for_each(|((w, l), put)| {
                not_stopped()?;
                for (x, y) in [(w, l), (l, w)] {
                    let rows: Vec<i64> = db
                        .prepare_cached("SELECT rowid FROM geom_join WHERE winner_kind=?1 AND winner=?2 AND loser_kind=?3 AND loser=?4")?
                        .query_map(params![x.0, x.1, y.0, y.1], |r| r.get(0))?
                        .collect::<Result<_, _>>()?;
                    for r in rows {
                        back = std::mem::take(&mut back).restore(db, "geom_join", "rowid", r)?;
                        db.execute("DELETE FROM geom_join WHERE rowid=?1", [r])?;
                    }
                }
                if put {
                    db.prepare_cached("INSERT INTO geom_join VALUES (?1,?2,?3,?4)")?
                        .execute(params![w.0, w.1, l.0, l.1])?;
                    made = std::mem::take(&mut made).delete("geom_join", "rowid", db.last_insert_rowid());
                }
                Ok::<_, Error>(())
            })?;
            Ok(((), first, made.then(back)))
        })
    }

    /// The two bodies are clear of each other, so a join or a boolean between them does nothing.
    pub fn elements_apart(&self, a: (&str, i64), b: (&str, i64)) -> Result<bool, Error> {
        let mut bulk = Bulk::default();
        let one = join_box(&self.db, a.0, a.1, false, &mut bulk)?;
        let two = join_box(&self.db, b.0, b.1, false, &mut bulk)?;
        let (Some([al, ah]), Some([bl, bh])) = (one, two) else {
            return Ok(false);
        };
        let gap = |a0: f64, a1: f64, b0: f64, b1: f64| a0 - b1 > 1e-3 || b0 - a1 > 1e-3;
        Ok(gap(al.x, ah.x, bl.x, bh.x) || gap(al.y, ah.y, bl.y, bh.y) || gap(al.z, ah.z, bl.z, bh.z))
    }

    /// Swap the join order (not allowed with a void form: it always cuts).
    pub fn switch_join(&mut self, a: (&str, i64), b: (&str, i64)) -> Result<(), Error> {
        if is_void(&self.db, a.0, a.1)? || is_void(&self.db, b.0, b.1)? {
            return refuse("status.mass.void_cuts", "switch join: a void always cuts");
        }
        let joins = self.joins()?;
        let is = |x: &(String, i64), y: (&str, i64)| x.0 == y.0 && x.1 == y.1;
        match joins
            .iter()
            .find(|j| (is(&j.0, a) && is(&j.1, b)) || (is(&j.0, b) && is(&j.1, a)))
        {
            Some((w, l)) => {
                let (w, l) = ((w.0.clone(), w.1), (l.0.clone(), l.1));
                self.set_join((&l.0, l.1), (&w.0, w.1))
            }
            None => refuse("status.mass.not_joined", "switch join: elements are not joined"),
        }
    }

    pub fn unjoin_geometry(&mut self, a: (&str, i64), b: (&str, i64)) -> Result<(), Error> {
        let is = |x: &(String, i64), y: (&str, i64)| x.0 == y.0 && x.1 == y.1;
        let gone: Vec<JoinRow> = joins_of(&self.db, a.0, a.1)?
            .into_iter()
            .filter(|(w, l)| (is(w, a) && is(l, b)) || (is(w, b) && is(l, a)))
            .collect();
        if gone.is_empty() {
            return refuse("status.mass.not_joined", "unjoin: elements are not joined");
        }
        self.write_joins("mass_unjoin", &gone, &[])
    }

    /// Building elements, those of `skip` aside, that a joined element or void form takes
    /// material from; the holes of placed components are not counted.
    pub fn cut_by_joins(&self, skip: &[&str]) -> Result<Vec<(String, i64)>, Error> {
        let db = &self.db;
        let mut bulk = Bulk::many();
        let (mut out, mut seen) = (vec![], HashSet::new());
        for (w, l) in join_rows(db)? {
            if w.0 == "comp" {
                continue;
            }
            let (kind, id) = if is_void(db, &l.0, l.1)? { w } else { l };
            if !CUT_KINDS.contains(&kind.as_str()) || skip.contains(&kind.as_str()) || !seen.insert((kind.clone(), id)) {
                continue;
            }
            let all = cutters_in(db, &kind, id, &mut bulk)?;
            // a body that cannot be made is named: its cut is in no file
            let smaller = takes(db, &kind, id, &all, &mut bulk).unwrap_or(true);
            not_stopped()?;
            if smaller {
                out.push((kind, id));
            }
        }
        out.sort();
        Ok(out)
    }

    /// Joins: (winner, loser).
    #[allow(clippy::type_complexity)]
    pub fn joins(&self) -> Result<Vec<((String, i64), (String, i64))>, Error> {
        join_rows(&self.db)
    }

    /// Element solid after joins: minus all winners (a void form always cuts).
    pub fn joined_body(&self, kind: &str, id: i64) -> Result<Body, Error> {
        joined_db(&self.db, kind, id)
    }

    /// [`Self::joined_body`] in a pass over many elements of the unchanged model.
    pub(crate) fn joined_body_with(&self, kind: &str, id: i64, bulk: &mut Bulk) -> Result<Body, Error> {
        joined_body_in(&self.db, kind, id, bulk)
    }

    /// [`Self::joined_parts`] in a pass over many elements of the unchanged model.
    pub(crate) fn joined_parts_with(&self, kind: &str, id: i64, bulk: &mut Bulk) -> Result<Vec<ElementPart>, Error> {
        joined_parts_in(&self.db, kind, id, bulk)
    }

    /// Elements that something cuts (for rendering, plans and sections), without duplicates.
    pub fn cut_elements(&self) -> Result<Vec<(String, i64)>, Error> {
        let mut out: Vec<(String, i64)> = vec![];
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        for (w, l) in join_rows(&self.db)? {
            let t = if is_void(&self.db, &l.0, l.1)? { w } else { l };
            if seen.insert(t.clone()) {
                out.push(t);
            }
        }
        Ok(out)
    }

    /// Element section after cuts by horizontal plane z (None if the element is not cut).
    pub fn cut_section(&self, kind: &str, id: i64, z: f64) -> Result<Option<Vec<Vec<V2>>>, Error> {
        if cutters(&self.db, kind, id)?.is_empty() {
            return Ok(None);
        }
        Ok(Some(gm::section_rings(&joined_db(&self.db, kind, id)?, z)))
    }

    /// Element mesh after cuts (None if the element is not cut).
    pub fn cut_mesh(&self, kind: &str, id: i64) -> Result<Option<ddc_geom::mesh::Mesh>, Error> {
        if cutters(&self.db, kind, id)?.is_empty() {
            return Ok(None);
        }
        Ok(Some(joined_db(&self.db, kind, id)?.to_mesh()))
    }

    /// Solids cutting the element (world coordinates; by layer parts).
    pub fn cutter_bodies(&self, kind: &str, id: i64) -> Result<Vec<Body>, Error> {
        cutter_parts(&self.db, kind, id)
    }

    /// Element layers after cuts: (layer position in the type, solid; world coordinates).
    pub fn joined_parts(&self, kind: &str, id: i64) -> Result<Vec<ElementPart>, Error> {
        joined_parts(&self.db, kind, id)
    }

    /// `joined_parts` of every element of table `kind`, by ascending id. Shares the wall
    /// footprints of a level, the member bodies and the joins between the elements instead of
    /// rebuilding them per element, so it is linear in the element count.
    pub fn joined_parts_all(
        &self,
        kind: &str,
    ) -> Result<Vec<(i64, Result<Vec<ElementPart>, Error>)>, Error> {
        let table = match kind {
            "wall" | "slab" | "roof" | "col" | "beam" | "curtain_wall" | "mass" => kind,
            _ => return invalid(format!("join: unsupported kind {kind}")),
        };
        let ids: Vec<i64> = self
            .db
            .prepare(&format!("SELECT id FROM {table} ORDER BY id"))?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut bulk = Bulk::many();
        Ok(ids
            .into_iter()
            .map(|id| (id, joined_parts_in(&self.db, kind, id, &mut bulk)))
            .collect())
    }

    /// Section of element layers after cuts by plane z: (layer position, contours); `None` if
    /// the element is not cut.
    #[allow(clippy::type_complexity)]
    pub fn cut_section_layers(
        &self,
        kind: &str,
        id: i64,
        z: f64,
    ) -> Result<Option<Vec<(i64, Vec<Vec<V2>>)>>, Error> {
        if cutters(&self.db, kind, id)?.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            joined_parts(&self.db, kind, id)?
                .into_iter()
                .map(|(k, b)| (k, gm::section_rings(&b, z)))
                .collect(),
        ))
    }

    /// Volume, surface and the main material of every solid form: the one with the most painted
    /// face area, none when nothing is painted. Void forms and the parts of a linked boolean are no
    /// quantity; a broken history
    /// skips its form.
    pub fn mass_measures(&self) -> Result<Vec<MassMeasure>, Error> {
        let mut out = vec![];
        let parts = self.mass_operands()?;
        for id in self.masses()? {
            let Ok(spec) = self.mass(id) else { continue };
            if spec.void || parts.contains(&id) {
                continue;
            }
            let Ok(b) = world(&self.db, &spec) else { continue };
            let mut by: Vec<(String, f64)> = vec![];
            for f in faces_of(&self.db, id, &b)? {
                let Some(m) = f.material else { continue };
                match by.iter_mut().find(|x| x.0 == m) {
                    Some(x) => x.1 += f.area,
                    None => by.push((m, f.area)),
                }
            }
            let material = by.into_iter().max_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0);
            out.push(MassMeasure { mass: id, volume: b.volume().abs(), surface: b.area(), material });
        }
        Ok(out)
    }

    /// Form schedule by floors (levels inside the form).
    pub fn mass_schedule(&self) -> Result<Vec<MassRow>, Error> {
        let mut st = self.db.prepare(concat!(
            "SELECT q.mass,m.name,q.level,l.name,q.area,q.perimeter FROM mass_qty q \
             JOIN mass m ON m.id=q.mass JOIN level l ON l.id=q.level WHERE m.id NOT IN (",
            crate::mass_operands_sql!(),
            ") ORDER BY q.mass,l.elevation"
        ))?;
        let rows: Vec<(i64, String, i64, String, f64, f64)> = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut out = vec![];
        let mut cache: Option<(i64, f64, f64)> = None;
        for (mass, name, level, level_name, area, perimeter) in rows {
            if cache.is_none_or(|c| c.0 != mass) {
                // a broken history (see warnings) must not hide the other forms
                let Ok(b) = self.mass_body(mass) else {
                    continue;
                };
                cache = Some((mass, b.volume(), b.area()));
            }
            let c = cache.unwrap_or_default();
            out.push(MassRow {
                mass,
                name,
                level,
                level_name,
                area,
                perimeter,
                volume: c.1,
                surface: c.2,
            });
        }
        Ok(out)
    }
}

#[path = "mass_bool.rs"]
pub(crate) mod bool_link;
pub use bool_link::{BoolLink, BoolRequest, VoidRequest};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LayerSpec;
    use ddc_geom::csg::ftag;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(f64, f64)> {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    }

    fn setup() -> (Model, Vec<i64>, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv: Vec<i64> = (0..4)
            .map(|k| m.add_level(&format!("L{k}"), 3.0 * k as f64).unwrap())
            .collect();
        let st = m
            .add_slab_type(
                "floor",
                &[LayerSpec {
                    material: "concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let wt = m
            .add_wall_type(
                "wall",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.3,
                }],
            )
            .unwrap();
        (m, lv, st, wt)
    }

    fn tower(level: i64) -> MassSpec {
        MassSpec {
            level,
            name: "Tower".into(),
            void: false,
            inplace: false,
            form: Form::Extrude {
                ring: rect(0., 0., 10., 6.),
                z0: 0.0,
                h: 9.0,
                ids: vec![],
            },
        }
    }

    /// The bulk pass gives exactly what one call per element gives: wall corners, a member
    /// joined to a wall, a beam on columns and a void cutting a wall.
    #[test]
    fn joined_parts_all_equals_one_call_per_element() {
        let (mut m, lv, st, wt) = setup();
        let ws: Vec<crate::WallSpec> = [(0., 0., 6., 0.), (6., 0., 6., 4.), (6., 4., 0., 4.), (0., 4., 0., 0.)]
            .iter()
            .map(|&(ax, ay, bx, by)| crate::WallSpec {
                a: (ax, ay),
                b: (bx, by),
                level: lv[0],
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .collect();
        let w = m.add_walls(&ws).unwrap();
        let mt = m
            .add_member_type("C30", &crate::MemberShape::Rect { b: 0.3, h: 0.4 }, "concrete")
            .unwrap();
        let col = |at: (f64, f64)| crate::ColumnSpec {
            level: lv[0],
            top_level: Some(lv[1]),
            member_type: mt,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        };
        let c0 = m.add_column(&col((3.0, 0.0))).unwrap();
        let c1 = m.add_column(&col((3.0, 4.0))).unwrap();
        m.add_beam(&crate::BeamSpec {
            top_level: None,
            level: lv[0],
            member_type: mt,
            a: (3.0, 0.0, 3.0),
            b: (3.0, 4.0, 3.0),
            bulge: 0.0,
            yjust: ddc_geom::member::Just::Center,
            zjust: ddc_geom::member::Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: crate::BeamJoin::Auto,
            join_end: crate::BeamJoin::Auto,
        })
        .unwrap();
        m.join_geometry(("col", c0), ("wall", w[0])).unwrap();
        m.join_geometry(("col", c1), ("wall", w[2])).unwrap();
        let mut void = tower(lv[0]);
        void.void = true;
        let v = m.add_mass(&void).unwrap();
        m.cut_geometry(("mass", v), ("wall", w[1])).unwrap();
        m.add_slab(&SlabSpec {
            level: lv[0],
            slab_type: st,
            offset: 0.0,
            outer: rect(0., 0., 6., 4.),
            holes: vec![],
        })
        .unwrap();
        for kind in ["wall", "col", "beam", "slab", "mass"] {
            let all = m.joined_parts_all(kind).unwrap();
            let ids: Vec<i64> = m
                .sql()
                .prepare(&format!("SELECT id FROM {kind} ORDER BY id"))
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(all.iter().map(|a| a.0).collect::<Vec<_>>(), ids, "{kind}");
            for (id, got) in all {
                let want = m.joined_parts(kind, id).unwrap();
                let got = got.unwrap();
                assert_eq!(got.len(), want.len(), "{kind} {id}");
                for ((k0, b0), (k1, b1)) in got.iter().zip(&want) {
                    assert_eq!(k0, k1, "{kind} {id}");
                    assert_eq!(b0.polys.len(), b1.polys.len(), "{kind} {id}");
                    assert_eq!(b0.volume().to_bits(), b1.volume().to_bits(), "{kind} {id}");
                }
            }
        }
        assert!(m.joined_parts_all("opening").is_err());
    }

    #[test]
    fn form_json_roundtrips_and_evaluates() {
        let f = Form::Fillet {
            base: Form::Bool {
                op: BoolOp::Subtract,
                a: Form::Cuboid {
                    lo: (0., 0., 0.),
                    hi: (2., 2., 2.),
                }
                .base(),
                b: Form::Revolve {
                    profile: vec![(0., -1.), (0.5, -1.), (0.5, 3.), (0., 3.)],
                    axis: (1., 1.),
                    angle: std::f64::consts::TAU,
                    seg: 24,
                    ids: vec![],
                }
                .base(),
            }
            .base(),
            faces: (ftag(1, 1), ftag(1, 2)),
            r: 0.2,
            seg: 8,
        };
        let back =
            Form::from_json(&serde_json::from_str(&f.to_json().to_string()).unwrap()).unwrap();
        assert_eq!(back, f);
        let b = f.eval().unwrap();
        b.validate(TOL).unwrap();
        assert!(b.volume() < 8.0 - 1.4);
    }

    #[test]
    fn mass_floors_schedule_and_undo() {
        let (mut m, lv, _, _) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let rows = m.mass_schedule().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows
            .iter()
            .all(|r| (r.area - 60.0).abs() < 1e-9 && (r.volume - 540.0).abs() < 1e-9));
        m.edit_mass_form(id, |b| Form::PushPull {
            base: b,
            face: ftag(1, 1),
            d: 3.0,
            keys: vec![],
        })
        .unwrap();
        assert_eq!(m.mass_schedule().unwrap().len(), 4);
        m.undo().unwrap();
        assert_eq!(m.mass_schedule().unwrap().len(), 3);
        m.undo().unwrap();
        assert!(m.masses().unwrap().is_empty());
    }

    #[test]
    fn face_hosts_follow_the_mass() {
        let (mut m, lv, st, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let faces = m.mass_faces(id).unwrap();
        let south = faces
            .iter()
            .find(|f| f.class == FaceClass::Vertical && f.normal.1 < -0.5)
            .unwrap()
            .tag;
        let top = faces.iter().find(|f| f.class == FaceClass::Up).unwrap().tag;
        let w = m.wall_by_face(id, south, wt).unwrap();
        let s = m.slab_by_face(id, top, st).unwrap()[0];
        let r = m.roof_by_face(id, top, st, 2.0).unwrap()[0];
        let mut own = m.roof_edge_overhangs(r).unwrap();
        own[1] = Some(0.7);
        m.set_roof_edge_overhangs(r, &own).unwrap();
        let cw = m
            .curtain_by_face(
                id,
                faces.iter().find(|f| f.normal.0 > 0.5).unwrap().tag,
                1.5,
            )
            .unwrap();
        assert_eq!(m.host_face("wall", w).unwrap(), Some((id, south)));
        let h = |m: &Model, t: &str, id: i64| -> f64 {
            m.sql()
                .query_row(&format!("SELECT height FROM {t} WHERE id=?1"), [id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert!((h(&m, "wall", w) - 9.0).abs() < 1e-9);
        m.edit_mass_form(id, |b| Form::PushPull {
            base: b,
            face: ftag(1, 1),
            d: 3.0,
            keys: vec![],
        })
        .unwrap();
        assert!((h(&m, "wall", w) - 12.0).abs() < 1e-9);
        assert!((h(&m, "curtain_wall", cw) - 12.0).abs() < 1e-9);
        let off: f64 = m
            .sql()
            .query_row("SELECT offset FROM slab WHERE id=?1", [s], |r| r.get(0))
            .unwrap();
        assert!((off - 12.0).abs() < 1e-9, "slab offset {off}");
        let roff: f64 = m
            .sql()
            .query_row("SELECT offset FROM roof WHERE id=?1", [r], |r| r.get(0))
            .unwrap();
        assert!((roff - 12.0).abs() < 1e-9);
        assert_eq!(m.roof_edge_overhangs(r).unwrap(), own, "the overhang of an edge stays");
        m.undo().unwrap();
        assert!((h(&m, "wall", w) - 9.0).abs() < 1e-9);
        // the south wall axis keeps the exterior on the face normal side
        let (ax, bx): (f64, f64) = m
            .sql()
            .query_row("SELECT ax,bx FROM wall WHERE id=?1", [w], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert!(ax < bx);
        let fl = m.floor_slabs(id, st).unwrap();
        assert_eq!(fl.len(), 3);
    }

    #[test]
    fn only_a_standing_element_of_the_main_model_fills_a_face() {
        let (mut m, lv, st, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let faces = m.mass_faces(id).unwrap();
        let south = faces.iter().find(|f| f.class == FaceClass::Vertical && f.normal.1 < -0.5).unwrap().tag;
        let w = m.wall_by_face(id, south, wt).unwrap();
        assert!(m.wall_by_face(id, south, wt).is_err());
        let (set, main) = m.add_option_set("Set", "A").unwrap();
        m.add_to_option(main, &[("wall".to_string(), w)]).unwrap();
        assert!(m.wall_by_face(id, south, wt).is_err(), "the primary option is the building shown");
        let opt = m.add_option(set, "B").unwrap();
        m.add_to_option(opt, &[("wall".to_string(), w)]).unwrap();
        let w2 = m.wall_by_face(id, south, wt).unwrap();
        let now = m.current_phase().unwrap();
        m.demolish(&[("wall", w2)], now).unwrap();
        m.wall_by_face(id, south, wt).unwrap();
        assert!(m.wall_by_face(id, south, wt).is_err());
        let fl: Vec<(String, i64)> = m.floor_slabs(id, st).unwrap().into_iter().map(|s| ("slab".to_string(), s)).collect();
        assert!(m.mass_floors_complete(id).unwrap());
        m.add_to_option(opt, &fl).unwrap();
        assert_eq!(m.floor_slabs(id, st).unwrap().len(), 3);
    }

    #[test]
    fn a_refused_form_names_its_reason_by_code() {
        let (mut m, lv, st, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let top = m.mass_faces(id).unwrap().iter().find(|f| f.class == FaceClass::Up).unwrap().tag;
        let code = |e: Error| match e {
            Error::Field(f) => f.key(),
            e => panic!("{e}"),
        };
        assert_eq!(code(m.wall_by_face(id, top, wt).unwrap_err()), "status.mass.face_not_vertical");
        m.floor_slabs(id, st).unwrap();
        assert_eq!(code(m.floor_slabs(id, st).unwrap_err()), "status.mass.floors_done");
        assert_eq!(code(m.unjoin_geometry(("mass", id), ("mass", id)).unwrap_err()), "status.mass.not_joined");
        let mut away = tower(lv[0]);
        away.form = Form::Cuboid { lo: (20., 0., 0.), hi: (22., 2., 2.) };
        let b = m.add_mass(&away).unwrap();
        assert!(m.elements_apart(("mass", id), ("mass", b)).unwrap());
        away.form = Form::Cuboid { lo: (10., 0., 0.), hi: (12., 2., 2.) };
        let c = m.add_mass(&away).unwrap();
        assert!(!m.elements_apart(("mass", id), ("mass", c)).unwrap());
    }

    #[test]
    fn a_pinned_floor_the_form_left_behind_fills_nothing() {
        let (mut m, lv, st, _) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let fl = m.floor_slabs(id, st).unwrap();
        let pins: Vec<(&str, i64)> = fl.iter().map(|&s| ("slab", s)).collect();
        m.pin(&pins).unwrap();
        assert!(m.mass_floors_complete(id).unwrap());
        m.edit_mass_form(id, |b| Form::Move { base: b, d: (40.0, 0.0, 0.0) }).unwrap();
        assert_eq!(m.floor_slabs(id, st).unwrap().len(), 3);
    }

    #[test]
    fn elements_a_form_leaves_behind_are_listed() {
        let (mut m, lv, st, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let south = m.mass_faces(id).unwrap().iter().find(|f| f.class == FaceClass::Vertical && f.normal.1 < -0.5).unwrap().tag;
        let w = m.wall_by_face(id, south, wt).unwrap();
        let fl = m.floor_slabs(id, st).unwrap();
        m.pin(&[("wall", w)]).unwrap();
        assert!(m.mass_left().unwrap().is_empty());
        m.edit_mass_form(id, |b| Form::Move { base: b, d: (0.0, 4.0, 0.0) }).unwrap();
        assert_eq!(m.mass_left().unwrap(), vec![("wall".to_string(), w)], "floors {fl:?} follow");
    }

    #[test]
    fn a_pinned_roof_of_a_raised_form_is_listed() {
        let (mut m, lv, st, _) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let top = m.mass_faces(id).unwrap().iter().find(|f| f.class == FaceClass::Up).unwrap().tag;
        let roof = m.roof_by_face(id, top, st, 2.0).unwrap();
        m.pin(&[("roof", roof[0])]).unwrap();
        assert!(m.mass_left().unwrap().is_empty());
        m.edit_mass_form(id, |b| Form::PushPull { base: b, face: top, d: 1.0, keys: vec![] }).unwrap();
        assert_eq!(m.mass_left().unwrap(), vec![("roof".to_string(), roof[0])]);
        m.undo().unwrap();
        assert!(m.mass_left().unwrap().is_empty());
    }

    #[test]
    fn pinned_floors_left_by_a_moved_or_widened_form_are_listed() {
        let (mut m, lv, st, _) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let east = m.mass_faces(id).unwrap().iter().find(|f| f.class == FaceClass::Vertical && f.normal.0 > 0.5).unwrap().tag;
        let floors = m.floor_slabs(id, st).unwrap();
        let items: Vec<(&str, i64)> = floors.iter().map(|f| ("slab", *f)).collect();
        m.pin(&items).unwrap();
        assert!(m.mass_left().unwrap().is_empty());
        m.edit_mass_form(id, |b| Form::Move { base: b, d: (40.0, 0.0, 0.0) }).unwrap();
        assert_eq!(m.mass_left().unwrap().len(), floors.len(), "moved away");
        m.undo().unwrap();
        m.edit_mass_form(id, |b| Form::PushPull { base: b, face: east, d: 2.0, keys: vec![] }).unwrap();
        assert_eq!(m.mass_left().unwrap().len(), floors.len(), "one side pulled out");
        m.undo().unwrap();
        assert!(m.mass_left().unwrap().is_empty());
    }

    #[test]
    fn a_pinned_floor_of_a_u_shaped_form_still_fills_its_level() {
        let (mut m, lv, st, _) = setup();
        let mut u = tower(lv[0]);
        let ring = vec![(0., 0.), (10., 0.), (10., 10.), (8., 10.), (8., 2.), (2., 2.), (2., 10.), (0., 10.)];
        u.form = Form::Extrude { ring, z0: 0.0, h: 9.0, ids: vec![] };
        let id = m.add_mass(&u).unwrap();
        let fl = m.floor_slabs(id, st).unwrap();
        let pins: Vec<(&str, i64)> = fl.iter().map(|&s| ("slab", s)).collect();
        m.pin(&pins).unwrap();
        assert!(m.mass_floors_complete(id).unwrap());
    }

    #[test]
    fn void_cuts_slab_join_priority_and_unjoin() {
        let (mut m, lv, st, wt) = setup();
        let slab = m
            .add_slab(&SlabSpec {
                level: lv[1],
                slab_type: st,
                offset: 0.0,
                outer: rect(0., 0., 10., 10.),
                holes: vec![],
            })
            .unwrap();
        let void = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "Atrium".into(),
                void: true,
                inplace: true,
                form: Form::Cuboid {
                    lo: (2., 2., 0.),
                    hi: (5., 6., 9.),
                },
            })
            .unwrap();
        m.cut_geometry(("mass", void), ("slab", slab)).unwrap();
        let v = m.joined_body("slab", slab).unwrap().volume();
        assert!((v - (100.0 - 12.0) * 0.2).abs() < 1e-9, "{v}");
        // wall vs slab: the wall wins by category priority
        let w = m
            .add_wall(&WallSpec {
                a: (0., 5.),
                b: (10., 5.),
                level: lv[0],
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        m.join_geometry(("slab", slab), ("wall", w)).unwrap();
        let j = m.joins().unwrap();
        assert!(j.contains(&(("wall".into(), w), ("slab".into(), slab))));
        let v2 = m.joined_body("slab", slab).unwrap().volume();
        // wall 0.3 thick crosses the slab band 2.8..3.0 outside the void (void spans y 2..6)
        assert!((v2 - (v - 0.3 * 0.2 * 7.0)).abs() < 1e-9, "{v2}");
        m.switch_join(("wall", w), ("slab", slab)).unwrap();
        assert!((m.joined_body("slab", slab).unwrap().volume() - v).abs() < 1e-9);
        m.unjoin_geometry(("wall", w), ("slab", slab)).unwrap();
        assert_eq!(m.joins().unwrap().len(), 1);
        m.undo().unwrap();
        assert_eq!(m.joins().unwrap().len(), 2);
    }

    #[test]
    fn paint_split_faces_and_old_files_without_tables() {
        let (mut m, lv, _, _) = setup();
        assert!(m.mass_schedule().unwrap().is_empty());
        assert!(m.masses().unwrap().is_empty());
        let id = m.add_mass(&tower(lv[0])).unwrap();
        m.edit_mass_form(id, |b| Form::SplitFace {
            base: b,
            face: ftag(1, 2),
            at: (4., 0., 0.),
            n: (1., 0., 0.),
        })
        .unwrap();
        let faces = m.mass_faces(id).unwrap();
        let new = faces.iter().map(|f| f.tag).max().unwrap();
        m.paint_face(id, new, Some("glass")).unwrap();
        let f = m
            .mass_faces(id)
            .unwrap()
            .into_iter()
            .find(|f| f.tag == new)
            .unwrap();
        assert_eq!(f.material.as_deref(), Some("glass"));
        assert!((f.area - 6.0 * 9.0).abs() < 1e-9);
        m.undo().unwrap();
        assert!(m
            .mass_faces(id)
            .unwrap()
            .iter()
            .all(|f| f.material.is_none()));
        let p = m.preview_push_pull(id, ftag(1, 1), 2.0).unwrap();
        assert!((p.volume() - 660.0).abs() < 1e-9);
    }

    fn ops(m: &Model) -> i64 {
        m.sql()
            .query_row("SELECT count(*) FROM op", [], |r| r.get(0))
            .unwrap()
    }

    fn south(m: &Model, id: i64) -> u32 {
        m.mass_faces(id)
            .unwrap()
            .iter()
            .find(|f| f.class == FaceClass::Vertical && f.normal.1 < -0.5)
            .unwrap()
            .tag
    }

    #[test]
    fn element_by_face_is_one_undo_step_and_face_ids_are_stable() {
        let (mut m, lv, st, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let s = south(&m, id);
        assert_eq!(s, ftag(1, 2));
        let n = ops(&m);
        let w = m.wall_by_face(id, s, wt).unwrap();
        assert_eq!(ops(&m), n + 1, "wall + link = one op");
        m.undo().unwrap();
        assert!(m.host_face("wall", w).unwrap().is_none());
        assert_eq!(
            m.sql()
                .query_row("SELECT count(*) FROM wall", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        let w = m.wall_by_face(id, s, wt).unwrap();
        let fl = m.floor_slabs(id, st).unwrap();
        assert_eq!(ops(&m), n + 2, "all floor slabs = one op");
        assert_eq!(fl.len(), 3);
        // a push/pull of the east face keeps the south face id and its wall
        let east = m
            .mass_faces(id)
            .unwrap()
            .iter()
            .find(|f| f.normal.0 > 0.5)
            .unwrap()
            .tag;
        m.edit_mass_form(id, |b| Form::PushPull {
            base: b,
            face: east,
            d: 2.0,
            keys: vec![],
        })
        .unwrap();
        assert_eq!(south(&m, id), s);
        let len: f64 = m
            .sql()
            .query_row("SELECT bx-ax FROM wall WHERE id=?1", [w], |r| r.get(0))
            .unwrap();
        assert!((len - 12.0).abs() < 1e-9, "{len}");
        // floor slabs follow the mass
        let area: f64 = m
            .slab_quantities(fl[1])
            .unwrap()
            .iter()
            .map(|q| q.area)
            .sum();
        assert!((area - 72.0).abs() < 1e-9, "{area}");
        assert!(m.wall_warnings().unwrap().is_empty());
    }

    #[test]
    fn vanished_face_orphans_the_host_with_a_warning() {
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let s = south(&m, id);
        let w = m.wall_by_face(id, s, wt).unwrap();
        let before: (f64, f64) = m
            .sql()
            .query_row("SELECT ax,height FROM wall WHERE id=?1", [w], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        // replace the extrusion by a revolve: op 1 now has a different kind, tag 1:2 is curved
        let mut sp = m.mass(id).unwrap();
        sp.form = Form::Revolve {
            profile: vec![(0., 0.), (3., 0.), (3., 9.), (0., 9.)],
            axis: (5., 3.),
            angle: std::f64::consts::TAU,
            seg: 24,
            ids: vec![],
        };
        m.update_mass(id, &sp).unwrap();
        let after: (f64, f64) = m
            .sql()
            .query_row("SELECT ax,height FROM wall WHERE id=?1", [w], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(before, after);
        let h = m.mass_hosts(id).unwrap();
        assert!(h[0].orphan);
        let warn = m.wall_warnings().unwrap();
        assert!(
            warn.iter().any(|x| x.table == "wall" && x.id == w),
            "{warn:?}"
        );
        m.undo().unwrap();
        assert!(!m.mass_hosts(id).unwrap()[0].orphan);
        assert!(m.wall_warnings().unwrap().is_empty());
    }

    #[test]
    fn deleted_elements_drop_links_and_ids_are_not_inherited() {
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let s = south(&m, id);
        let w = m.wall_by_face(id, s, wt).unwrap();
        let void = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "v".into(),
                void: true,
                inplace: true,
                form: Form::Cuboid {
                    lo: (1., -1., 1.),
                    hi: (2., 1., 2.),
                },
            })
            .unwrap();
        m.cut_geometry(("mass", void), ("wall", w)).unwrap();
        m.delete_wall(w).unwrap();
        assert!(m.host_face("wall", w).unwrap().is_none());
        assert!(m.joins().unwrap().is_empty());
        m.undo().unwrap();
        assert_eq!(m.host_face("wall", w).unwrap(), Some((id, s)));
        assert_eq!(m.joins().unwrap().len(), 1);
        m.delete_wall(w).unwrap();
        let w2 = m
            .add_wall(&WallSpec {
                a: (20., 0.),
                b: (25., 0.),
                level: lv[0],
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        assert_eq!(w2, w, "rowid reused");
        assert!(m.host_face("wall", w2).unwrap().is_none());
        assert!(m.joins().unwrap().is_empty());
        // a level used by a mass cannot be deleted
        let l = m.add_level("L9", 30.0).unwrap();
        let mut sp = m.mass(id).unwrap();
        sp.level = l;
        m.update_mass(id, &sp).unwrap();
        assert!(matches!(m.delete_level(l), Err(Error::Referenced { .. })));
        assert!(m.check_integrity().unwrap().is_empty());
    }

    #[test]
    fn void_always_cuts_and_reduces_quantities() {
        let (mut m, lv, st, _) = setup();
        let slab = m
            .add_slab(&SlabSpec {
                level: lv[1],
                slab_type: st,
                offset: 0.0,
                outer: rect(0., 0., 10., 10.),
                holes: vec![],
            })
            .unwrap();
        let vol = |m: &Model| -> f64 {
            m.slab_quantities(slab)
                .unwrap()
                .iter()
                .map(|q| q.volume)
                .sum()
        };
        assert!((vol(&m) - 20.0).abs() < 1e-9);
        let void = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "v".into(),
                void: true,
                inplace: true,
                form: Form::Cuboid {
                    lo: (2., 2., 0.),
                    hi: (5., 6., 9.),
                },
            })
            .unwrap();
        // by category priority the slab would win; the void cuts anyway
        m.join_geometry(("slab", slab), ("mass", void)).unwrap();
        let v = m.joined_body("slab", slab).unwrap().volume();
        assert!((v - 88.0 * 0.2).abs() < 1e-9, "{v}");
        assert!((vol(&m) - 88.0 * 0.2).abs() < 1e-9, "{}", vol(&m));
        assert!(m.switch_join(("slab", slab), ("mass", void)).is_err());
        assert_eq!(m.cut_elements().unwrap(), vec![("slab".to_string(), slab)]);
        m.undo().unwrap();
        assert!((vol(&m) - 20.0).abs() < 1e-9);
    }

    #[test]
    fn level_elevation_change_resyncs_floor_slabs() {
        let (mut m, lv, st, _) = setup();
        // a pyramid-like blend: sections shrink upwards
        let id = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "b".into(),
                void: false,
                inplace: false,
                form: Form::Blend {
                    sections: vec![(rect(0., 0., 10., 10.), 0.0), (rect(4., 4., 6., 6.), 10.0)],
                    ids: vec![],
                },
            })
            .unwrap();
        let fl = m.floor_slabs(id, st).unwrap();
        let area = |m: &Model, s: i64| -> f64 {
            m.slab_quantities(s).unwrap().iter().map(|q| q.area).sum()
        };
        let a1 = area(&m, fl[1]);
        m.update_level(lv[1], "L1", 5.0).unwrap();
        let a2 = area(&m, fl[1]);
        assert!(a2 < a1 - 1.0, "{a1} -> {a2}");
        let w = 10.0 - 8.0 * 0.5;
        assert!((a2 - w * w).abs() < 1e-6, "{a2}");
        m.undo().unwrap();
        assert!((area(&m, fl[1]) - a1).abs() < 1e-9);
    }

    #[test]
    fn slab_by_face_keeps_holes_and_roof_by_sloped_face_slopes_from_eave() {
        let (mut m, lv, st, _) = setup();
        let id = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "court".into(),
                void: false,
                inplace: false,
                form: Form::Bool {
                    op: BoolOp::Subtract,
                    a: Form::Extrude {
                        ring: rect(0., 0., 10., 10.),
                        z0: 0.0,
                        h: 3.0,
                        ids: vec![],
                    }
                    .base(),
                    b: Form::Extrude {
                        ring: rect(4., 4., 6., 6.),
                        z0: -1.0,
                        h: 5.0,
                        ids: vec![],
                    }
                    .base(),
                },
            })
            .unwrap();
        let top = m
            .mass_faces(id)
            .unwrap()
            .iter()
            .find(|f| f.class == FaceClass::Up)
            .unwrap()
            .tag;
        let s = m.slab_by_face(id, top, st).unwrap();
        assert_eq!(s.len(), 1);
        let s = s[0];
        let a: f64 = m.slab_quantities(s).unwrap().iter().map(|q| q.area).sum();
        assert!((a - 96.0).abs() < 1e-9, "{a}");
        // shed: a cuboid with a chamfered top edge gives one sloped face
        let shed = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "shed".into(),
                void: false,
                inplace: false,
                form: Form::Chamfer {
                    base: Form::Cuboid {
                        lo: (20., 0., 0.),
                        hi: (24., 4., 4.),
                    }
                    .base(),
                    faces: (ftag(1, 1), ftag(1, 2)),
                    d: 2.0,
                },
            })
            .unwrap();
        let sl = m
            .mass_faces(shed)
            .unwrap()
            .into_iter()
            .find(|f| f.class == FaceClass::Sloped)
            .unwrap();
        let r = m.roof_by_face(shed, sl.tag, st, 30.0).unwrap()[0];
        let slopes: Vec<Option<f64>> = m
            .sql()
            .prepare("SELECT slope FROM roof_vertex WHERE roof=?1 ORDER BY idx")
            .unwrap()
            .query_map([r], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            slopes.iter().filter(|s| s.is_some()).count(),
            1,
            "{slopes:?}"
        );
        assert!(slopes.iter().flatten().all(|s| (s - 45.0).abs() < 1e-6));
        // curved and missing faces are rejected with an error
        assert!(m.roof_by_face(shed, 999_999, st, 30.0).is_err());
    }

    fn host_orphan(m: &Model, mass: i64, kind: &str, id: i64) -> bool {
        m.mass_hosts(mass)
            .unwrap()
            .iter()
            .find(|h| h.kind == kind && h.id == id)
            .unwrap()
            .orphan
    }

    #[test]
    fn inserting_a_vertex_keeps_other_faces_and_orphans_the_split_one() {
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let (south, east, north) = (ftag(1, 2), ftag(1, 3), ftag(1, 4));
        let ws = m.wall_by_face(id, south, wt).unwrap();
        let we = m.wall_by_face(id, east, wt).unwrap();
        let wn = m.wall_by_face(id, north, wt).unwrap();
        let ax = |m: &Model| -> f64 {
            m.sql()
                .query_row("SELECT ax FROM wall WHERE id=?1", [we], |r| r.get(0))
                .unwrap()
        };
        let ax0 = ax(&m);
        let mut sp = m.mass(id).unwrap();
        sp.form = Form::Extrude {
            ring: vec![(0., 0.), (5., 0.), (10., 0.), (10., 6.), (0., 6.)],
            z0: 0.0,
            h: 9.0,
            ids: vec![],
        };
        m.update_mass(id, &sp).unwrap();
        assert!(!host_orphan(&m, id, "wall", we));
        assert!(!host_orphan(&m, id, "wall", wn));
        // the split south face is not silently rebound to one of its halves
        assert!(host_orphan(&m, id, "wall", ws));
        let f = m.mass_faces(id).unwrap();
        assert!(f.iter().any(|f| f.tag == east && f.normal.0 > 0.5));
        assert!(!f.iter().any(|f| f.tag == south));
        // moving vertices keeps the ids (same edge count): the east wall follows
        let mut sp = m.mass(id).unwrap();
        if let Form::Extrude { ring, .. } = &mut sp.form {
            ring[2] = (12., 0.);
            ring[3] = (12., 6.);
        }
        m.update_mass(id, &sp).unwrap();
        assert!((ax(&m) - ax0 - 2.0).abs() < 1e-9, "{ax0} -> {}", ax(&m));
    }

    fn twins(h: f64) -> Form {
        Form::Bool {
            op: BoolOp::Subtract,
            a: Form::Extrude {
                ring: rect(0., 0., 10., 4.),
                z0: 0.0,
                h,
                ids: vec![],
            }
            .base(),
            b: Form::Cuboid {
                lo: (4., -1., -1.),
                hi: (6., 5., 20.),
            }
            .base(),
        }
    }

    #[test]
    fn separate_parts_of_a_face_give_separate_slabs() {
        let (mut m, lv, st, _) = setup();
        // a block cut through by a slot: its top face has two islands
        let id = m
            .add_mass(&MassSpec {
                level: lv[0],
                name: "twins".into(),
                void: false,
                inplace: false,
                form: twins(9.0),
            })
            .unwrap();
        let top = m
            .mass_faces(id)
            .unwrap()
            .iter()
            .find(|f| f.class == FaceClass::Up)
            .unwrap()
            .tag;
        let s = m.slab_by_face(id, top, st).unwrap();
        assert_eq!(s.len(), 2);
        for &x in &s {
            let a: f64 = m.slab_quantities(x).unwrap().iter().map(|q| q.area).sum();
            assert!((a - 16.0).abs() < 1e-9, "{a}");
        }
        let fl = m.floor_slabs(id, st).unwrap();
        assert_eq!(fl.len(), 6);
        // both slabs follow the face after an edit, each to its own island
        let mut sp = m.mass(id).unwrap();
        sp.form = twins(10.0);
        m.update_mass(id, &sp).unwrap();
        let mut xs: Vec<(f64, f64)> = s
            .iter()
            .map(|&x| {
                assert!(!host_orphan(&m, id, "slab", x));
                m.sql()
                    .query_row(
                        "SELECT min(x),max(x) FROM slab_vertex WHERE slab=?1 AND ring=0",
                        [x],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap()
            })
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let near =
            |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        assert!(near(xs[0], (0., 4.)) && near(xs[1], (6., 10.)), "{xs:?}");
        for &x in &s {
            let off: f64 = m
                .sql()
                .query_row("SELECT offset FROM slab WHERE id=?1", [x], |r| r.get(0))
                .unwrap();
            assert!((off - 10.0).abs() < 1e-9, "{off}");
        }
    }

    #[test]
    fn a_wall_on_a_form_moves_once_with_the_form_and_a_joined_wall() {
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let walls: Vec<i64> = (2..6).map(|k| m.wall_by_face(id, ftag(1, k), wt).unwrap()).collect();
        let at = |m: &Model| -> Vec<(f64, f64)> {
            let pts = |w: &i64| {
                let sql = "SELECT ax,ay,bx,by FROM wall WHERE id=?1";
                let e: [f64; 4] = m.sql().query_row(sql, [w], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap();
                [(e[0], e[1]), (e[2], e[3])]
            };
            walls.iter().flat_map(pts).collect()
        };
        let was = at(&m);
        m.move_elements(&[crate::Target::Wall(walls[0]), crate::Target::Mass(id)], (3.0, 1.0)).unwrap();
        for (a, b) in was.iter().zip(at(&m)) {
            assert!((b.0 - a.0 - 3.0).abs() < 1e-9 && (b.1 - a.1 - 1.0).abs() < 1e-9, "{a:?} {b:?}");
        }
        m.undo().unwrap();
        assert_eq!(at(&m), was);
    }

    #[test]
    fn a_mass_is_not_moved_to_no_place() {
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        m.wall_by_face(id, ftag(1, 2), wt).unwrap();
        let n = ops(&m);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for d in [(bad, 0.0, 0.0), (0.0, bad, 0.0), (0.0, 0.0, bad)] {
                let e = m.move_masses(&[id], d).unwrap_err().to_string();
                assert!(e.contains("not a finite number"), "{d:?}: {e}");
            }
        }
        assert_eq!(ops(&m), n);
        assert!(matches!(m.mass(id).unwrap().form, Form::Extrude { .. }));
    }

    #[test]
    fn move_mass_is_one_step_and_moves_hosts() {
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let w = m.wall_by_face(id, ftag(1, 2), wt).unwrap();
        let at = |m: &Model| -> (f64, f64) {
            m.sql()
                .query_row("SELECT ax,ay FROM wall WHERE id=?1", [w], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap()
        };
        let p0 = at(&m);
        let n = ops(&m);
        m.move_mass(id, (1.0, 2.0, 0.0)).unwrap();
        m.move_mass(id, (1.0, 0.0, 0.0)).unwrap();
        assert_eq!(ops(&m), n + 2);
        let Form::Move { d, .. } = m.mass(id).unwrap().form else {
            panic!("not a move");
        };
        assert_eq!(d, (2.0, 2.0, 0.0));
        let p1 = at(&m);
        assert!(
            (p1.0 - p0.0 - 2.0).abs() < 1e-9 && (p1.1 - p0.1 - 2.0).abs() < 1e-9,
            "{p0:?} {p1:?}"
        );
        m.undo().unwrap();
        m.undo().unwrap();
        assert!(matches!(m.mass(id).unwrap().form, Form::Extrude { .. }));
        assert_eq!(at(&m), p0);
    }

    #[test]
    fn mass_target_moves_with_hosts_copies_and_refuses_turns() {
        use crate::Target;
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let w = m.wall_by_face(id, ftag(1, 2), wt).unwrap();
        let at = |m: &Model| -> (f64, f64) {
            m.sql()
                .query_row("SELECT ax,ay FROM wall WHERE id=?1", [w], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap()
        };
        let p0 = at(&m);
        m.move_elements(&[Target::Mass(id)], (3.0, 0.0)).unwrap();
        assert!((at(&m).0 - p0.0 - 3.0).abs() < 1e-9);
        m.undo().unwrap();
        assert_eq!(at(&m), p0);

        let head = m.change_head();
        assert!(m
            .rotate_elements(&[Target::Mass(id)], (0.0, 0.0), 0.5, false)
            .is_err());
        assert!(m
            .mirror_elements(&[Target::Mass(id)], (0.0, 0.0), (0.0, 1.0), false)
            .is_err());
        assert_eq!(m.change_head(), head);

        let out = m
            .copy_elements(&[Target::Mass(id)], &[(10.0, 0.0)])
            .unwrap();
        let Target::Mass(c) = out[0] else { panic!() };
        assert_ne!(c, id);
        assert!(m.mass(c).is_ok());
        m.undo().unwrap();
        assert!(m.mass(c).is_err());
    }

    #[test]
    fn mass_copy_with_its_wall_keeps_the_host_link() {
        use crate::Target;
        let (mut m, lv, _, wt) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let w = m.wall_by_face(id, ftag(1, 2), wt).unwrap();
        let out = m
            .copy_elements(&[Target::Mass(id), Target::Wall(w)], &[(10.0, 0.0)])
            .unwrap();
        let c = out
            .iter()
            .find_map(|t| if let Target::Mass(c) = t { Some(*c) } else { None })
            .unwrap();
        let nw = out
            .iter()
            .find_map(|t| if let Target::Wall(c) = t { Some(*c) } else { None })
            .unwrap();
        let hosts = m.mass_hosts(c).unwrap();
        assert!(hosts.iter().any(|h| h.kind == "wall" && h.id == nw));
        assert!(m.mass_hosts(id).unwrap().iter().any(|h| h.id == w));
        m.undo().unwrap();
        assert!(m.mass(c).is_err());
    }

    #[test]
    fn mass_lifts_in_one_undo_step() {
        use crate::Target;
        let (mut m, lv, _, _) = setup();
        let id = m.add_mass(&tower(lv[0])).unwrap();
        let top = |m: &Model| m.mass_body(id).unwrap().bbox().unwrap().1.z;
        let z0 = top(&m);
        m.lift_elements(&[Target::Mass(id)], 2.5).unwrap();
        assert!((top(&m) - z0 - 2.5).abs() < 1e-9);
        m.undo().unwrap();
        assert!((top(&m) - z0).abs() < 1e-9);
    }

    #[test]
    fn combined_mass_keeps_hosts_of_both_operands() {
        let (mut m, lv, _, wt) = setup();
        let a = m.add_mass(&tower(lv[0])).unwrap();
        let mut sb = tower(lv[0]);
        sb.form = Form::Cuboid {
            lo: (20., 0., 0.),
            hi: (24., 4., 6.),
        };
        let b = m.add_mass(&sb).unwrap();
        let south_b = m
            .mass_faces(b)
            .unwrap()
            .into_iter()
            .find(|f| f.normal.1 < -0.5)
            .unwrap()
            .tag;
        let w = m.wall_by_face(b, south_b, wt).unwrap();
        m.combine_masses(a, b, BoolOp::Union).unwrap();
        let h = m.mass_hosts(a).unwrap();
        let hw = h.iter().find(|h| h.kind == "wall" && h.id == w).unwrap();
        assert!(!hw.orphan);
        assert_eq!(tag_op(hw.face), tag_op(south_b) + 1);
        let f = m.mass_faces(a).unwrap();
        let g = f.iter().find(|f| f.tag == hw.face).unwrap();
        assert!(g.normal.1 < -0.5 && g.outline[0].iter().all(|p| p.0 >= 20.0 - 1e-9));
    }
}

/// Top of an arc wall by profile (u is the length along the axis): the solid per sector up to 15 deg, in each
/// sector the plan wedge is intersected with a flat "elevator" along the chord; the extreme wedges extend
/// a meter past the ends so as not to trim the skewed joint ends.
fn arc_trim(body: &Body, ax: &ddc_geom::arc::ArcAxis, t: &[(f64, f64)], z0: f64, hmax: f64, w: f64) -> Body {
    let len = ax.length();
    let mut us = vec![0.0, len];
    us.extend(t.iter().map(|p| p.0).filter(|u| *u > 1e-9 && *u < len - 1e-9));
    us.sort_by(f64::total_cmp);
    us.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let step = (15f64.to_radians() * ax.radius).max(1e-3);
    let mut cuts = vec![];
    for pair in us.windows(2) {
        let n = ((pair[1] - pair[0]) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            cuts.push((
                pair[0] + (pair[1] - pair[0]) * k as f64 / n as f64,
                pair[0] + (pair[1] - pair[0]) * (k + 1) as f64 / n as f64,
            ));
        }
    }
    let last = cuts.len().saturating_sub(1);
    let big = ax.radius + w;
    let mut out = Body::default();
    for (k, &(s0, s1)) in cuts.iter().enumerate() {
        let (p0, p1) = (ax.point_at(s0), ax.point_at(s1));
        let c = (p1 - p0).len();
        if c < 1e-9 {
            continue;
        }
        let e = (p1 - p0) * (1.0 / c);
        let ne = v2(-e.y, e.x);
        let (h0, h1) = (
            ddc_geom::top::height_at(t, s0 + 1e-7),
            ddc_geom::top::height_at(t, s1 - 1e-7),
        );
        let at = |x: f64, z: f64| {
            let p = p0 + e * x - ne * w;
            v3(p.x, p.y, z)
        };
        let ring = vec![
            at(-w, z0 - 1.0),
            at(c + w, z0 - 1.0),
            at(c + w, z0 + h1),
            at(c, z0 + h1),
            at(0.0, z0 + h0),
            at(-w, z0 + h0),
        ];
        let keep = gm::prism(&ring, v3(ne.x, ne.y, 0.0) * (2.0 * w));
        let (sa, sb) = (if k == 0 { s0 - 1.0 } else { s0 }, if k == last { s1 + 1.0 } else { s1 });
        let d = |s: f64| {
            let q = ax.angle_at(s);
            v2(q.cos(), q.sin())
        };
        let mut tri = vec![ax.center, ax.center + d(sa) * big, ax.center + d(sb) * big];
        if poly::area(&tri) < 0.0 {
            tri.reverse();
        }
        let wedge = gm::extrude(&tri, z0 - 1.0, hmax + 2.0);
        let slab = wedge.boolean(&keep, BoolOp::Intersect, TOL);
        out = out.union(&body.boolean(&slab, BoolOp::Intersect, TOL), TOL);
    }
    out
}
