// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! EXPERIMENTAL. Stress and deflection of one part of the project (`ddc_fem::solid`): the
//! question in plain words, the material from the question or the project, the answer as ranges
//! with its limits. Nothing is filled in: a value that nobody gave is asked for.

use ddc_fem::solid::v3::{bounds, dist, dot, mul, P3};
use ddc_fem::solid::{
    study, Body, BodyFault, Ctl, Hold, Limits, Load, Range, Report, SolidError, Task, WIDEN,
};
use ddc_geom::mesh::Mesh;
use ddc_model::{check_material_values, material_values_from_json, MatKey, MatSet, Model};
use serde_json::{json, Value};

use crate::G;

/// Environment variable with the experiments that are switched on, and the name of this one.
pub const SWITCH: &str = "DDC_EXPERIMENTAL";
pub const EXPERIMENT: &str = "part-stress";

/// The setting lists experiments separated by commas.
pub fn switched_on(setting: Option<&str>) -> bool {
    setting.is_some_and(|s| s.split(',').any(|w| w.trim() == EXPERIMENT))
}

/// Part of every output: text, data and picture.
pub const NOTE: &str = "Experimental estimate, no proof of strength. Linear elastic, small \
    movement, one material. Not covered: joints, welds, bolts, contact, buckling, fatigue, \
    impact, residual stress. An engineer has to check it.";

/// A side of the part: the outermost one that looks that way, or the one at a point (m).
#[derive(Clone, Debug, PartialEq)]
pub enum Side {
    Word(String),
    At(P3),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Push {
    /// Total force on a side, N.
    Force(Side, P3),
    /// Pressure on a side, Pa.
    Pressure(Side, f64),
    /// Force (N) and moment (N m) about a point (m) through a side: what a member brings in.
    Member {
        on: Side,
        at: P3,
        force: P3,
        moment: P3,
    },
    OwnWeight,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub kind: String,
    pub id: i64,
    pub material: String,
    pub held: Vec<Side>,
    pub loads: Vec<Push>,
    /// Material values given with the question; they go before those of the project.
    pub values: Vec<MatSet>,
    /// Largest element edge of the first mesh, m.
    pub size: Option<f64>,
}

const WORDS: [(&str, P3); 6] = [
    ("bottom", [0.0, 0.0, -1.0]),
    ("top", [0.0, 0.0, 1.0]),
    ("left", [-1.0, 0.0, 0.0]),
    ("right", [1.0, 0.0, 0.0]),
    ("front", [0.0, -1.0, 0.0]),
    ("back", [0.0, 1.0, 0.0]),
];

fn vec3(v: &Value, what: &str) -> Result<P3, String> {
    let bad = || format!("{what}: three numbers are needed, like [0, 0, -500]");
    let a = v.as_array().filter(|a| a.len() == 3).ok_or_else(bad)?;
    let mut o = [0.0; 3];
    for (o, v) in o.iter_mut().zip(a) {
        *o = v.as_f64().ok_or_else(bad)?;
    }
    Ok(o)
}

fn side(v: &Value) -> Result<Side, String> {
    match v.as_str() {
        Some(w) if WORDS.iter().any(|k| k.0 == w) => Ok(Side::Word(w.into())),
        Some(w) => Err(format!(
            "side '{w}': use {} or a point on the side as [x, y, z] in metres",
            WORDS.map(|k| k.0).join(", ")
        )),
        None => vec3(v, "side").map(Side::At),
    }
}

fn only(v: &Value, keys: &[&str], what: &str) -> Result<(), String> {
    let o = v.as_object().ok_or_else(|| format!("{what}: an object is needed"))?;
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("{what}: '{k}' is not known, possible are {}", keys.join(", "))),
        None => Ok(()),
    }
}

impl Ask {
    /// Reads the question; everything that is missing is named in one message.
    pub fn from_json(v: &Value) -> Result<Ask, String> {
        only(v, &["element", "material", "values", "held", "loads", "size"], "question")?;
        let mut open = vec![];
        for (key, what) in [
            ("element", "element (which part, like \"mass:12\")"),
            ("material", "material (a name from the project)"),
            ("held", "held (sides that can not move)"),
            ("loads", "loads (what pushes or pulls, and where)"),
        ] {
            let empty = v[key].as_array().is_some_and(|a| a.is_empty());
            if v[key].is_null() || empty || v[key] == "" {
                open.push(what);
            }
        }
        if !open.is_empty() {
            return Err(format!("please give: {}", open.join("; ")));
        }
        let element = v["element"].as_str().and_then(|s| s.split_once(':'));
        let (kind, id) = element
            .and_then(|(k, i)| Some((k.to_string(), i.parse::<i64>().ok()?)))
            .ok_or("element: kind and number are needed, like \"mass:12\"")?;
        let material = v["material"].as_str().ok_or("material: a name is needed")?.to_string();
        let held = v["held"].as_array().ok_or("held: a list of sides is needed")?;
        let loads = v["loads"].as_array().ok_or("loads: a list is needed")?;
        let size = match &v["size"] {
            Value::Null => None,
            s => Some(s.as_f64().filter(|s| *s > 0.0).ok_or("size: a length in metres")?),
        };
        let values = match &v["values"] {
            Value::Null => vec![],
            x => material_values_from_json(x).map_err(|e| e.to_string())?,
        };
        Ok(Ask {
            kind,
            id,
            material,
            values: values.into_iter().filter(|s| s.si.is_some()).collect(),
            held: held.iter().map(side).collect::<Result<_, _>>()?,
            loads: loads.iter().map(push).collect::<Result<_, _>>()?,
            size,
        })
    }
}

fn push(v: &Value) -> Result<Push, String> {
    only(v, &["on", "force_n", "pressure_pa", "moment_nm", "at", "own_weight"], "load")?;
    let has = |k: &str| !v[k].is_null();
    if has("own_weight") {
        return match (v["own_weight"].as_bool(), v.as_object().map(|o| o.len())) {
            (Some(true), Some(1)) => Ok(Push::OwnWeight),
            _ => Err("load: own weight is given as {\"own_weight\": true}".into()),
        };
    }
    if !has("on") {
        return Err("load: please give the side it acts on (\"on\")".into());
    }
    let on = side(&v["on"])?;
    match (has("force_n"), has("pressure_pa"), has("moment_nm") || has("at")) {
        (true, false, false) => Ok(Push::Force(on, vec3(&v["force_n"], "force_n")?)),
        (false, true, false) => {
            let p = v["pressure_pa"].as_f64().ok_or("pressure_pa: a number is needed")?;
            Ok(Push::Pressure(on, p))
        }
        (true, false, true) if has("moment_nm") && has("at") => Ok(Push::Member {
            on,
            at: vec3(&v["at"], "at")?,
            force: vec3(&v["force_n"], "force_n")?,
            moment: vec3(&v["moment_nm"], "moment_nm")?,
        }),
        _ => Err("load: please give force_n, or pressure_pa, or force_n with moment_nm and the \
                  point \"at\" the moment refers to"
            .into()),
    }
}

/// Where a value comes from; a source is in the user's words and may be empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Origin {
    #[default]
    Open,
    Question(String),
    /// Given or confirmed by the user in the project.
    Given(String),
    Project,
    /// Poisson's ratio worked out from E and G of the project.
    FromShear,
    /// Equal to the density that the program itself writes for this class: nobody confirmed it.
    Typical(&'static str),
}

/// What is known about the material. A value that is not there stays open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    pub e: Option<f64>,
    pub nu: Option<f64>,
    pub density: Option<f64>,
    pub yield_stress: Option<f64>,
    /// In the order of [`MatKey::ALL`].
    pub origin: [Origin; 4],
}

/// Values stored in the project. The program itself writes a typical density into new material
/// rows, so such a value is marked until the user confirms it.
pub fn project_values(model: &Model, name: &str) -> Result<Values, ddc_model::Error> {
    let m = model.material_mech(name)?;
    let from_g = m.e.zip(m.g).map(|(e, g)| e / (2.0 * g) - 1.0);
    let from_g = from_g.filter(|nu| m.nu.is_none() && (0.0..0.5).contains(nu));
    let stored = model.material_values(name)?;
    let origin = stored.clone().map(|v| match v.si {
        None if v.key == MatKey::Poisson && from_g.is_some() => Origin::FromShear,
        None => Origin::Open,
        Some(_) if v.given => Origin::Given(v.source),
        Some(d) if v.key == MatKey::Density => {
            ddc_model::typical_density_class(name, d).map_or(Origin::Project, Origin::Typical)
        }
        Some(_) => Origin::Project,
    });
    let [e, nu, yield_stress, density] = stored.map(|v| v.si);
    Ok(Values { e, nu: nu.or(from_g), density, yield_stress, origin })
}

pub fn body_of(mesh: &Mesh) -> Result<Body, SolidError> {
    let p: Vec<P3> = mesh.positions.iter().map(|v| [v.x, v.y, v.z]).collect();
    let t: Vec<[usize; 3]> = mesh.triangles.iter().map(|t| t.map(|i| i as usize)).collect();
    Ok(Body::new(&p, &t)?)
}

/// Area, centre and mean normal of every face of the body.
fn faces(b: &Body) -> Vec<(f64, P3, P3)> {
    let mut o = vec![(0.0, [0.0; 3], [0.0; 3]); b.faces];
    for (i, t) in b.t.iter().enumerate() {
        let (a, f) = (b.area[i], &mut o[b.face[i]]);
        f.0 += a;
        for k in 0..3 {
            f.1[k] += a * (b.p[t[0]][k] + b.p[t[1]][k] + b.p[t[2]][k]) / 3.0;
            f.2[k] += a * b.n[i][k];
        }
    }
    o.into_iter().map(|(a, c, n)| (a, mul(c, 1.0 / a), mul(n, 1.0 / a))).collect()
}

pub fn face_of(b: &Body, s: &Side) -> Result<usize, String> {
    match s {
        Side::At(p) => {
            let (f, off) = b.face_at(*p);
            let (lo, hi) = bounds(&b.p);
            if off > 0.01 * dist(lo, hi) {
                return Err(format!(
                    "no side at ({:.3}, {:.3}, {:.3}): the part is {off:.3} m away",
                    p[0], p[1], p[2]
                ));
            }
            Ok(f)
        }
        Side::Word(w) => {
            let d = WORDS.iter().find(|k| k.0 == w).ok_or(format!("side '{w}' is not known"))?.1;
            let all = faces(b);
            let far = |f: &usize| dot(all[*f].1, d);
            (0..all.len())
                .filter(|&f| dot(all[f].2, d) > 0.7)
                .max_by(|a, b| far(a).total_cmp(&far(b)).then(b.cmp(a)))
                .ok_or(format!("the part has no {w} side: give a point on the side instead"))
        }
    }
}

pub struct Answer {
    pub ask: Ask,
    pub values: Values,
    pub report: Report,
    pub body: Body,
    held: Vec<usize>,
}

/// The reason in words; bodies that only look joined are answered with the way to join them.
pub(crate) fn told(e: SolidError) -> String {
    match e {
        SolidError::Pieces(_) | SolidError::Body(BodyFault::Unmerged { .. }) => format!(
            "{e}: unite them first. Model each body as a mass, select the masses and run the \
             command Union (mass.union), then ask for the new mass. Bodies that do not touch \
             or touch only in a point or along an edge can not be calculated as one part"
        ),
        e => e.to_string(),
    }
}

/// Works on the given body (metres). `Err` is a sentence for the user.
pub fn solve_body(
    ask: &Ask,
    body: Body,
    values: Values,
    limits: Limits,
    ctl: &mut Ctl,
) -> Result<Answer, String> {
    let held = ask.held.iter().map(|s| face_of(&body, s)).collect::<Result<Vec<_>, _>>()?;
    let mut loads = vec![];
    for l in &ask.loads {
        loads.push(match l {
            Push::Force(s, total) => Load::Force { face: face_of(&body, s)?, total: *total },
            Push::Pressure(s, value) => Load::Pressure { face: face_of(&body, s)?, value: *value },
            Push::Member { on, at, force, moment } => {
                Load::Wrench { face: face_of(&body, on)?, at: *at, force: *force, moment: *moment }
            }
            Push::OwnWeight => Load::Weight { g: [0.0, 0.0, -G] },
        });
    }
    let task = Task {
        body: &body,
        hold: held.iter().map(|&f| Hold::fixed(f)).collect(),
        loads,
        e: values.e,
        nu: values.nu,
        density: values.density,
        yield_stress: values.yield_stress,
        h: ask.size,
        meshes: 3,
        limits,
    };
    let report = study(&task, ctl).map_err(|e| match e {
        SolidError::Missing(v) => format!(
            "material '{}' has no {}: please give it in the question under \"values\" or set it \
             in the project, nothing is assumed",
            ask.material,
            v.join(", no ")
        ),
        SolidError::Value("loaded face") => "a load acts on a held side or on none".to_string(),
        e => told(e),
    })?;
    Ok(Answer { ask: ask.clone(), values, report, body, held })
}

/// The part of the open project that the question names.
pub fn run(model: &Model, ask: &Ask, limits: Limits, ctl: &mut Ctl) -> Result<Answer, String> {
    let solid = model.joined_body(&ask.kind, ask.id).map_err(|e| e.to_string())?;
    let body = body_of(&solid.to_mesh()).map_err(told)?;
    let values = project_values(model, &ask.material).map_err(|e| e.to_string())?;
    let values = values.with(&ask.values).map_err(|e| e.to_string())?;
    solve_body(ask, body, values, limits, ctl)
}

/// Number with four figures and no exponent.
fn n4(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return if x == 0.0 { "0".into() } else { "no limit".into() };
    }
    let digits = (3 - x.abs().log10().floor() as i32).clamp(0, 9) as usize;
    format!("{x:.digits$}")
}

/// What the stress away from the sharp edges is not.
pub const OUTSIDE: &str = "This is not the largest stress of the part and no proof against \
    yield: the distance follows the size of the mesh, another one gives another value.";

/// For a peak at a sharp edge that is not clearly endless.
pub const EDGE_PEAK: &str =
    "Caution: the peak lies on a sharp edge; a finer mesh may still raise it.";

/// What the ranges are, for every output.
pub fn range_note() -> String {
    format!(
        "The ranges are an estimate of the error of the mesh, not a guarantee: the change between \
         meshes, carried on to an endlessly fine one, or {WIDEN} times the estimated error, \
         whichever is larger. The rule was chosen on a few simple shapes with an exact solution \
         and checked on one more, other shapes can be worse. Differences between the mesh and the \
         round shape, and errors of loads, supports and material, are not in the ranges."
    )
}

fn words(r: &Range, k: f64, unit: &str) -> String {
    let [lo, v, hi] = [r.lo, r.value, r.hi].map(|x| n4(x * k));
    let open = if r.settled { "" } else { ", NOT SETTLED: finer meshes may still change it" };
    format!("{v}{unit} (between {lo} and {hi}{open})")
}

impl Values {
    /// The values given with the question over those of the project, checked as a whole.
    pub fn with(mut self, given: &[MatSet]) -> Result<Values, ddc_model::Error> {
        for s in given {
            let slot = match s.key {
                MatKey::E => &mut self.e,
                MatKey::Poisson => &mut self.nu,
                MatKey::Yield => &mut self.yield_stress,
                MatKey::Density => &mut self.density,
            };
            *slot = s.si;
            self.origin[s.key as usize] = Origin::Question(s.source.clone());
        }
        check_material_values(&MatKey::ALL.map(|k| (k, self.of(k))))?;
        Ok(self)
    }

    fn of(&self, k: MatKey) -> Option<f64> {
        [self.e, self.nu, self.yield_stress, self.density][k as usize]
    }

    /// "stiffness E 69 GPa, given in the question, source: mill certificate"
    fn line(&self, k: MatKey) -> String {
        let Some(si) = self.of(k) else { return format!("{}: not set", k.word()) };
        let unit = if k.unit().is_empty() { String::new() } else { format!(" {}", k.unit()) };
        let cited = |by: &str, s: &str| {
            if s.is_empty() {
                format!("{by}, no source named")
            } else {
                format!("{by}, source: {s}")
            }
        };
        let from = match &self.origin[k as usize] {
            Origin::Question(s) => cited("given in the question", s),
            Origin::Given(s) => cited("given in the project", s),
            Origin::FromShear => "worked out from E and G of the project".into(),
            Origin::Typical(_) => "PLEASE CONFIRM, see below".into(),
            Origin::Open | Origin::Project => "from the project, nobody confirmed it".into(),
        };
        format!("{} {}{unit}, {from}", k.word(), n4(k.shown(si)))
    }

    /// Sentence for a density that may be the program's own and not the user's.
    pub fn to_confirm(&self) -> Option<String> {
        let Origin::Typical(class) = self.origin[MatKey::Density as usize] else { return None };
        Some(format!(
            "Density {} kg/m3 equals the program's typical value for {}, please confirm",
            n4(self.density?),
            class.replace('_', " ")
        ))
    }
}

impl Answer {
    /// The word of caution with the stress at the edge, which the stated one does not contain.
    pub fn caution(&self) -> Option<String> {
        let last = self.report.levels.last().filter(|_| self.report.edge_peak)?;
        let (edge, _) = last.edge_stress?;
        Some(format!(
            "{EDGE_PEAK} The finest mesh shows {} MPa there, the stress stated is the highest \
             farther than {} mm from all sharp edges and rims of held sides.",
            n4(edge * 1e-6),
            n4(self.report.blind * 1e3)
        ))
    }

    /// Where the largest stress has no finite value, if it lies at such a place.
    pub fn endless_at(&self) -> Option<[f64; 3]> {
        let last = self.report.levels.last().filter(|_| self.report.endless_peak)?;
        last.edge_stress.map(|e| e.1)
    }

    pub fn text(&self) -> String {
        let (r, v) = (&self.report, &self.values);
        let all = faces(&self.body);
        let place = |f: usize| {
            let (a, c, _) = all[f];
            format!("{} cm2 around ({:.3}, {:.3}, {:.3})", n4(a * 1e4), c[0], c[1], c[2])
        };
        let mut o = vec![NOTE.to_string(), String::new()];
        o.push(format!("Part {}:{}, material {}", self.ask.kind, self.ask.id, self.ask.material));
        o.extend(MatKey::ALL.map(|k| format!("Material: {}", v.line(k))));
        o.extend(v.to_confirm());
        o.extend(self.held.iter().map(|&f| format!("Held: {}", place(f))));
        let f = r.balance.force;
        o.push(format!("Sum of loads: ({}, {}, {}) N", n4(f[0]), n4(f[1]), n4(f[2])));
        o.push(String::new());
        o.push(format!("Largest movement: {}", words(&r.deflection, 1e3, " mm")));
        if let Some(at) = self.endless_at() {
            o.push(format!(
                "Largest equivalent stress: NO FINITE VALUE. It lies on a sharp inner edge or the \
                 rim of a held side, near ({:.4}, {:.4}, {:.4}) m, where the method gives more \
                 with every finer mesh. A real part has a radius there: model it to get a value.",
                at[0], at[1], at[2]
            ));
            o.push("Yield stress over that stress: not stated, there is no such value.".into());
            o.push(format!(
                "Highest stress farther than {} mm from such edges: {}. {OUTSIDE}",
                n4(r.blind * 1e3),
                words(&r.stress, 1e-6, " MPa")
            ));
        } else {
            o.push(format!("Largest equivalent stress: {}", words(&r.stress, 1e-6, " MPa")));
            o.push(format!("Yield stress over that stress: {}", words(&r.safety, 1.0, "")));
            o.extend(self.caution());
        }
        o.push(range_note());
        let edge: Vec<String> =
            r.levels.iter().filter_map(|l| l.edge_stress).map(|e| n4(e.0 * 1e-6)).collect();
        if !edge.is_empty() {
            o.push(format!(
                "Without the zone of {} mm along sharp inner edges and the rim of held sides: \
                 there the method need not have a finite stress, finer meshes may only show more \
                 ({} MPa). \
                 These numbers are no result, and nothing above covers that zone.",
                n4(r.blind * 1e3),
                edge.join(", ")
            ));
        }
        if r.cut_short {
            o.push("The finest mesh was left out: it needs more memory than allowed.".into());
        }
        for l in &r.levels {
            o.push(format!(
                "Mesh {} mm: {} cells, {} nodes, estimated error {:.1} %",
                n4(l.h * 1e3),
                l.cells,
                l.nodes,
                l.error * 100.0
            ));
        }
        o.push(format!("Support forces against loads: off by {:.1e}", r.balance.off));
        o.join("\n") + "\n"
    }

    pub fn to_json(&self) -> Value {
        let r = &self.report;
        let range = |r: &Range| json!({ "low": r.lo, "value": r.value, "high": r.hi, "settled": r.settled });
        let (stress, safety) = match self.endless_at() {
            Some(at) => (
                json!({
                    "finite": false, "at": at, "highest_outside_distance": range(&r.stress),
                    "distance_m": r.blind, "distance_note": OUTSIDE,
                }),
                Value::Null,
            ),
            None => (range(&r.stress), range(&r.safety)),
        };
        let levels: Vec<Value> = r
            .levels
            .iter()
            .map(|l| {
                json!({
                    "size_m": l.h, "cells": l.cells, "nodes": l.nodes,
                    "movement_m": l.deflection, "stress_outside_distance_pa": l.stress,
                    "stress_outside_distance_at": l.stress_at,
                    "no_result_edge_stress_pa": l.edge_stress.map(|e| e.0),
                    "error": l.error, "steps": l.steps, "memory_bytes": l.memory,
                })
            })
            .collect();
        let origin: serde_json::Map<String, Value> = MatKey::ALL
            .into_iter()
            .map(|k| {
                let (word, source) = match &self.values.origin[k as usize] {
                    Origin::Open => ("not set", None),
                    Origin::Question(s) => ("question", Some(s)),
                    Origin::Given(s) => ("project, given", Some(s)),
                    Origin::Project => ("project, not confirmed", None),
                    Origin::FromShear => ("project, from E and G", None),
                    Origin::Typical(_) => ("program's typical value, not confirmed", None),
                };
                let source = source.filter(|s| !s.is_empty());
                (k.id().to_string(), json!({ "origin": word, "source": source }))
            })
            .collect();
        json!({
            "note": NOTE,
            "range_note": range_note(),
            "range_factor": WIDEN,
            "experimental": true,
            "element": format!("{}:{}", self.ask.kind, self.ask.id),
            "material": {
                "name": self.ask.material, "e_pa": self.values.e, "poisson": self.values.nu,
                "yield_pa": self.values.yield_stress, "density": self.values.density,
                "from": origin,
            },
            "please_confirm": self.values.to_confirm(),
            "movement_m": range(&r.deflection),
            "stress_pa": stress,
            "yield_over_stress": safety,
            "zone_without_result_m": r.blind,
            "peak_without_finite_value": r.endless_peak,
            "peak_on_sharp_edge": r.edge_peak,
            "peak_note": self.caution(),
            "finest_mesh_left_out": r.cut_short,
            "load_n": r.balance.force, "support_n": r.balance.reaction,
            "support_off": r.balance.off,
            "meshes": levels,
        })
    }

    pub fn picture(&self) -> String {
        crate::part_picture::svg(self)
    }
}
