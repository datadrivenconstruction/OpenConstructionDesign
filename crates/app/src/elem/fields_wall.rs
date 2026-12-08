// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The wall editor's values of the element API: what the top and the base hold to, the
//! elevation profile, the type's layers, the joins at both ends, the openings and the sweeps.
//! The context bar, the wall commands and the assistant's `elem_set` write through these
//! setters, so each change lands the same way and is one undo step.

use super::{bad, level_of, level_text, material_of, read, Val, P2};
use crate::edit3d::grips::wall_spec;
use crate::geom_props::wall_edit;
use ddc_geom::sketch::ElevationProfile;
use ddc_geom::sweep::SweepKind;
use ddc_geom::wall_edit::{EndPrefs, JoinKind};
use ddc_model::{Error, LayerSpec, Model, OpeningSpec, SweepHost, SweepSpec, WallSide};
use rusqlite::OptionalExtension;
use serde_json::{json, Value as J};

/// One undo step: inside the caller's step when one is open (the bar, an AI plan), else its own.
fn one_step(m: &mut Model, kind: &str, f: impl FnOnce(&mut Model) -> Result<(), Error>) -> Result<(), Error> {
    if m.sql().is_autocommit() {
        m.atomic(kind, f)
    } else {
        f(m)
    }
}

fn attached_slab(m: &Model, id: i64, side: &str) -> Result<Option<i64>, Error> {
    Ok(m
        .sql()
        .query_row("SELECT slab FROM wall_attach WHERE wall=?1 AND side=?2", rusqlite::params![id, side], |r| r.get(0))
        .optional()?)
}

fn level_attach(m: &Model, id: i64) -> Result<Option<(i64, f64)>, Error> {
    Ok(m
        .sql()
        .query_row("SELECT level, offset FROM wall_attach_level WHERE wall=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

fn elevation(m: &Model, level: i64) -> Result<f64, Error> {
    Ok(m.sql().query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| r.get(0))?)
}

fn exists(m: &Model, table: &str, id: i64) -> Result<bool, Error> {
    Ok(m.sql().query_row(&format!("SELECT count(*) FROM {table} WHERE id=?1"), [id], |r| r.get::<_, i64>(0))? > 0)
}

/// The word and the rest: "level Level 2" is ("level", "Level 2"), "roof:4" is ("roof", "4").
fn split_word(t: &str) -> (String, &str) {
    let t = t.trim();
    match t.find([' ', ':']) {
        Some(i) => (t[..i].to_lowercase(), t[i + 1..].trim()),
        None => (t.to_lowercase(), ""),
    }
}

pub(super) const TOP: &str = "none, auto, level <name>, roof <id> or slab <id>";

/// What the top holds to: `none` (its height), `level <name>`, `roof <id>`, `slab <id>`, or
/// `profile` while the wall's own elevation profile draws it.
pub(super) fn top_get(m: &Model, id: i64) -> Result<String, Error> {
    if m.wall_profile(id)?.is_some() {
        return Ok("profile".into());
    }
    if let Some(r) = m.wall_top_roof(id)? {
        return Ok(format!("roof {r}"));
    }
    if let Some(s) = attached_slab(m, id, "top")? {
        return Ok(format!("slab {s}"));
    }
    if let Some((l, _)) = level_attach(m, id)? {
        return Ok(format!("level {}", level_text(m, l)?));
    }
    Ok("none".into())
}

/// A top at `level` + `offset` must stay above the wall's base.
fn above_base(m: &Model, id: i64, level: i64, offset: f64) -> Result<(), Error> {
    let s = wall_spec(m, id)?;
    let base = elevation(m, s.level)? + s.base_offset;
    if elevation(m, level)? + offset <= base + 0.01 {
        return bad(format!(
            "level {} with offset {} m is not above the base of wall {id}: pick a higher level or offset",
            level_text(m, level)?,
            offset.text()
        ));
    }
    Ok(())
}

/// `auto`: a roof of the wall's level the wall reaches, else the next level up.
fn top_auto(m: &mut Model, id: i64) -> Result<(), Error> {
    let s = wall_spec(m, id)?;
    let roofs: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM roof WHERE level=?1 ORDER BY id")?;
        let v = st.query_map([s.level], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    for r in roofs {
        if m.attach_wall_top(id, r).is_ok() {
            return Ok(());
        }
    }
    let here = elevation(m, s.level)?;
    let above: Option<i64> = m
        .sql()
        .query_row("SELECT id FROM level WHERE elevation > ?1 ORDER BY elevation LIMIT 1", [here + 1e-9], |r| r.get(0))
        .optional()?;
    match above {
        Some(l) => m.attach_wall_to_level(id, l, 0.0),
        None => bad(format!("wall {id} stands under no roof it reaches and below no level: give the top a level, roof or slab")),
    }
}

pub(super) fn top_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let now = top_get(m, id)?;
    let (word, rest) = split_word(t);
    if now == "profile" {
        return match word.as_str() {
            "profile" => Ok(()),
            _ => bad("the top follows the wall's own profile: set profile none first, then the top"),
        };
    }
    match word.as_str() {
        "" | "none" if now == "none" => Ok(()),
        "" | "none" if now.starts_with("roof") => m.detach_wall_top(id),
        "" | "none" => m.detach_wall_from_slab(id, WallSide::Top),
        "auto" if now != "none" => Ok(()),
        "auto" => top_auto(m, id),
        "roof" => {
            let r: i64 = read(rest)?;
            if !exists(m, "roof", r)? {
                return bad(format!("no roof {r}: give the id of a roof"));
            }
            // a top that follows the roof by rule becomes a hand one: the next roof edit keeps it
            if now == format!("roof {r}") && !m.wall_top_auto(id) {
                return Ok(());
            }
            m.attach_wall_top(id, r)
        }
        "slab" => {
            let s: i64 = read(rest)?;
            if !exists(m, "slab", s)? {
                return bad(format!("no slab {s}: give the id of a floor slab"));
            }
            if now == format!("slab {s}") {
                return Ok(());
            }
            m.attach_wall_to_slab(id, WallSide::Top, s)
        }
        "level" => {
            let l = level_of(m, rest)?;
            let off = level_attach(m, id)?.map_or(0.0, |a| a.1);
            if level_attach(m, id)?.is_some_and(|a| a.0 == l) {
                return Ok(());
            }
            above_base(m, id, l, off)?;
            m.attach_wall_to_level(id, l, off)
        }
        "profile" => bad("the profile is set by the profile value: give it an outline"),
        _ => bad(format!("'{}': the top is {TOP}", t.trim())),
    }
}

pub(super) fn top_offset_get(m: &Model, id: i64) -> Result<String, Error> {
    match level_attach(m, id)? {
        Some((_, off)) => Ok(off.text()),
        None => bad("top_offset: only a top held at a level has it; set top to a level first"),
    }
}

pub(super) fn top_offset_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let Some((l, off)) = level_attach(m, id)? else {
        return bad("top_offset: only a top held at a level has it; set top to a level first");
    };
    let v: f64 = read(super::bare(t, &["m"]))?;
    if (v - off).abs() < 1e-12 {
        return Ok(());
    }
    above_base(m, id, l, v)?;
    m.attach_wall_to_level(id, l, v)
}

/// What the base stands on: `level` (flat at the base offset) or `slab <id>`.
pub(super) fn base_get(m: &Model, id: i64) -> Result<String, Error> {
    wall_spec(m, id)?;
    Ok(attached_slab(m, id, "base")?.map_or_else(|| "level".into(), |s| format!("slab {s}")))
}

pub(super) fn base_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let now = attached_slab(m, id, "base")?;
    let (word, rest) = split_word(t);
    match word.as_str() {
        "level" | "none" | "" if now.is_none() => Ok(()),
        "level" | "none" | "" => m.detach_wall_from_slab(id, WallSide::Base),
        "slab" => {
            let s: i64 = read(rest)?;
            if !exists(m, "slab", s)? {
                return bad(format!("no slab {s}: give the id of a floor slab"));
            }
            if now == Some(s) {
                return Ok(());
            }
            m.attach_wall_to_slab(id, WallSide::Base, s)
        }
        _ => bad(format!("'{}': the base is level or slab <id>", t.trim())),
    }
}

pub(super) fn profile_get(m: &Model, id: i64) -> Result<String, Error> {
    wall_spec(m, id)?;
    Ok(m.wall_profile(id)?.map(|p| p.outer).text())
}

/// The outline in the wall's own frame ([[along,height],...]), `none` for the plain rectangle,
/// or a shape over the wall's length and height: `gable 1.2`, `slope 0.8` (rise in m), `rect`.
pub(super) fn profile_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    use crate::wall_profile_ui::{preset, problem, Preset};
    let s = wall_spec(m, id)?;
    let len = m.wall_length(id)?;
    let (word, rest) = split_word(t);
    let want: Option<Vec<P2>> = match word.as_str() {
        "rect" | "rectangle" => None,
        "gable" | "slope" => {
            let rise: f64 = if rest.is_empty() { (s.height / 3.0 * 100.0).round() / 100.0 } else { read(super::bare(rest, &["m"]))? };
            if !(rise > 0.0 && rise.is_finite()) {
                return bad("the rise of a gable or slope is more than 0 m");
            }
            let p = if word == "gable" { Preset::Gable } else { Preset::Slope };
            Some(preset(p, len, s.height, rise))
        }
        _ => read(t)?,
    };
    if want == m.wall_profile(id)?.map(|p| p.outer) {
        return Ok(());
    }
    if let Some(pts) = &want {
        if let Some(k) = problem(pts, len) {
            return bad(match k {
                "wprof.err.number" => "a point of the profile is not a number".to_string(),
                "wprof.err.outside" => format!("a point of the profile lies outside the wall: along is 0 to {} m", len.text()),
                "wprof.err.few" => "the profile needs at least three points that enclose an area".to_string(),
                _ => "the profile crosses itself".to_string(),
            });
        }
    }
    let p = want.map(|outer| ElevationProfile { outer, holes: vec![] });
    m.set_wall_profile(id, p.as_ref())
}

fn type_layers(m: &Model, wtype: i64) -> Result<Vec<(String, f64)>, Error> {
    Ok(m.wall_type_layers_full(wtype)?.into_iter().map(|l| (l.material, l.thickness)).collect())
}

fn layers_text(v: &[(String, f64)]) -> String {
    J::Array(v.iter().map(|(mat, t)| json!([mat, t.put()])).collect()).to_string()
}

pub(super) fn layers_get(m: &Model, id: i64) -> Result<String, Error> {
    Ok(layers_text(&type_layers(m, wall_spec(m, id)?.wall_type)?))
}

/// Total thickness in whole millimetres.
fn mm_of(v: &[(String, f64)]) -> i64 {
    (v.iter().map(|l| l.1).sum::<f64>() * 1000.0).round() as i64
}

const LAYERS: &str = "layers are [[material, thickness m],...], outside first";

fn same_layers(a: &[(String, f64)], b: &[(String, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 1e-9)
}

/// The wall gets a type with these layers: a type that has them already, else its own type
/// changed when no other wall or stack uses it, else a new type named by its thickness. Other
/// walls never change with it.
pub(super) fn layers_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {LAYERS}")))?;
    let rows = v.as_array().ok_or_else(|| Error::Invalid(LAYERS.into()))?;
    if rows.is_empty() {
        return bad(format!("a wall needs at least one layer: {LAYERS}"));
    }
    let mut want = vec![];
    for (i, r) in rows.iter().enumerate() {
        let (Some(mat), Some(th)) = (r.get(0).and_then(J::as_str), r.get(1).and_then(J::as_f64)) else {
            return bad(format!("layer {}: {LAYERS}", i + 1));
        };
        if r.as_array().map_or(0, Vec::len) != 2 || !(th > 0.0 && th < 10.0) {
            return bad(format!("layer {}: a thickness is more than 0 and less than 10 m; {LAYERS}", i + 1));
        }
        want.push((material_of(m, mat)?, th));
    }
    let spec = wall_spec(m, id)?;
    let have = type_layers(m, spec.wall_type)?;
    if same_layers(&have, &want) {
        return Ok(());
    }
    let usage = m.wall_type_usage()?;
    let to = usage.iter().map(|u| u.id).find(|&u| type_layers(m, u).is_ok_and(|l| same_layers(&l, &want)));
    let own = usage.iter().find(|u| u.id == spec.wall_type).map_or(false, |u| u.walls == 1 && u.stacks == 0);
    let specs: Vec<LayerSpec> = want.iter().map(|(mat, th)| LayerSpec { material: mat.clone(), thickness: *th }).collect();
    one_step(m, "wall_layers", |m| {
        let to = match to {
            Some(t) => t,
            None if own => {
                let name = usage.iter().find(|u| u.id == spec.wall_type).map(|u| u.name.clone()).unwrap_or_default();
                // a name that tells the thickness keeps telling it
                let was = format!(" {} mm", mm_of(&have));
                let name = match name.strip_suffix(&was) {
                    Some(stem) => format!("{stem} {} mm", mm_of(&want)),
                    None => name,
                };
                return m.set_wall_type_layers(spec.wall_type, &name, &specs);
            }
            None => {
                let base = usage.iter().find(|u| u.id == spec.wall_type).map_or("Wall", |u| u.name.as_str());
                let first = format!("{base} {} mm", mm_of(&want));
                let name = (1..)
                    .map(|k| if k == 1 { first.clone() } else { format!("{first} ({k})") })
                    .find(|n| !usage.iter().any(|u| &u.name == n))
                    .unwrap_or(first);
                m.add_wall_type(&name, &specs)?
            }
        };
        wall_edit(m, id, |s| s.wall_type = to)
    })
}

pub(super) const JOINS: &str = "butt, miter, square or none (the end does not join)";

pub(super) fn join_get(m: &Model, id: i64, end: u8) -> Result<String, Error> {
    wall_spec(m, id)?;
    let p = m.wall_join(id, end)?;
    Ok(if p.allowed { p.kind.as_str() } else { "none" }.into())
}

pub(super) fn join_set(m: &mut Model, id: i64, end: u8, t: &str) -> Result<(), Error> {
    let was = m.wall_join(id, end)?;
    let w = t.trim().to_lowercase();
    let p = match w.as_str() {
        "none" | "no" | "unjoin" => EndPrefs { kind: was.kind, allowed: false },
        w => match JoinKind::parse(w) {
            Some(kind) => EndPrefs { kind, allowed: true },
            None => return bad(format!("'{}': a join is {JOINS}", t.trim())),
        },
    };
    if p == was {
        return Ok(());
    }
    m.set_wall_join(id, end, p)
}

type Hole = (i64, OpeningSpec);

fn holes(m: &Model, id: i64) -> Result<Vec<Hole>, Error> {
    let mut st = m.sql().prepare("SELECT id, kind, along, width, sill, height FROM opening WHERE wall=?1 ORDER BY id")?;
    let v = st
        .query_map([id], |r| {
            Ok((r.get(0)?, OpeningSpec { kind: r.get(1)?, along: r.get(2)?, width: r.get(3)?, sill: r.get(4)?, height: r.get(5)? }))
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

fn hole_text(o: &OpeningSpec) -> Vec<J> {
    vec![json!(o.kind), o.along.put(), o.width.put(), o.sill.put(), o.height.put()]
}

pub(super) fn openings_get(m: &Model, id: i64) -> Result<String, Error> {
    wall_spec(m, id)?;
    let v: Vec<J> = holes(m, id)?
        .into_iter()
        .map(|(oid, o)| J::Array([vec![json!(oid)], hole_text(&o)].concat()))
        .collect();
    Ok(J::Array(v).to_string())
}

const OPENINGS: &str = "openings are [[id, kind, along, width, sill, height],...] for the wall's own and \
     [kind, along, width, sill, height] for a new one; kind is door, window or void; one left out is deleted";

/// The wall's openings become exactly `t`: a listed id keeps its opening with the given sizes,
/// a row without id is a new opening, an opening not listed goes; one undo step.
pub(super) fn openings_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {OPENINGS}")))?;
    let rows = v.as_array().ok_or_else(|| Error::Invalid(OPENINGS.into()))?;
    let have = holes(m, id)?;
    let mut keep: Vec<Hole> = vec![];
    let mut new: Vec<OpeningSpec> = vec![];
    for (i, r) in rows.iter().enumerate() {
        let r = r.as_array().ok_or_else(|| Error::Invalid(format!("opening {}: {OPENINGS}", i + 1)))?;
        let (oid, rest) = match r.first() {
            Some(J::Number(n)) => (n.as_i64(), &r[1..]),
            _ => (None, &r[..]),
        };
        let nums: Vec<f64> = rest.iter().skip(1).filter_map(J::as_f64).collect();
        let kind = rest.first().and_then(J::as_str).map(str::to_lowercase);
        let (Some(kind), &[along, width, sill, height]) = (kind, &nums[..]) else {
            return bad(format!("opening {}: {OPENINGS}", i + 1));
        };
        if rest.len() != 5 || !["door", "window", "void"].contains(&kind.as_str()) {
            return bad(format!("opening {}: {OPENINGS}", i + 1));
        }
        let o = OpeningSpec { kind, along, width, sill, height };
        match oid {
            Some(oid) => {
                let Some((_, was)) = have.iter().find(|h| h.0 == oid) else {
                    return bad(format!("opening {oid} is not in wall {id}: leave the id out to add a new one"));
                };
                if was.kind != o.kind {
                    return bad(format!("opening {oid} is a {}: delete it and add a {} as a new row", was.kind, o.kind));
                }
                if keep.iter().any(|k| k.0 == oid) {
                    return bad(format!("opening {oid} is listed twice"));
                }
                keep.push((oid, o));
            }
            None => new.push(o),
        }
    }
    let gone: Vec<i64> = have.iter().map(|h| h.0).filter(|h| !keep.iter().any(|k| k.0 == *h)).collect();
    let changed: Vec<&Hole> = keep.iter().filter(|k| have.iter().any(|h| h.0 == k.0 && h.1 != k.1)).collect();
    if gone.is_empty() && new.is_empty() && changed.is_empty() {
        return Ok(());
    }
    let changed: Vec<Hole> = changed.into_iter().cloned().collect();
    one_step(m, "wall_openings", |m| {
        for o in gone {
            m.delete_opening(o)?;
        }
        for (oid, o) in &changed {
            m.update_opening(*oid, o).map_err(|e| Error::Invalid(format!("opening {oid}: {e}")))?;
        }
        for (i, o) in new.iter().enumerate() {
            m.add_opening(id, o).map_err(|e| Error::Invalid(format!("new opening {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}

/// A sweep along walls as the field lists it: kind, profile, side, height, shift, walls.
#[derive(Clone, Debug)]
struct Run {
    reveal: bool,
    profile: String,
    left: bool,
    z: f64,
    dx: f64,
    dy: f64,
    walls: Vec<i64>,
}

fn runs(m: &Model, id: i64) -> Result<Vec<(i64, Run)>, Error> {
    let mut out = vec![];
    for sid in m.sweeps(None)? {
        let s = m.sweep(sid)?;
        let SweepHost::Walls(ws) = &s.host else { continue };
        if !ws.contains(&id) || !matches!(s.kind, SweepKind::WallSweep | SweepKind::Reveal) {
            continue;
        }
        let r = Run {
            reveal: s.kind == SweepKind::Reveal,
            profile: s.profile.clone(),
            left: s.side > 0,
            z: s.z,
            dx: s.dx,
            dy: s.dy,
            walls: ws.clone(),
        };
        out.push((sid, r));
    }
    Ok(out)
}

/// The same run as read back from its text: lengths as the API writes them, to the micrometre.
fn same_run(a: &Run, b: &Run) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < 1e-6;
    a.reveal == b.reveal && a.profile == b.profile && a.left == b.left && a.walls == b.walls && near(a.z, b.z) && near(a.dx, b.dx) && near(a.dy, b.dy)
}

fn run_text(r: &Run, wall: i64) -> J {
    let mut v = vec![
        json!(if r.reveal { "reveal" } else { "sweep" }),
        json!(r.profile),
        json!(if r.left { "left" } else { "right" }),
        r.z.put(),
    ];
    let chain = r.walls != [wall];
    if chain || r.dx != 0.0 || r.dy != 0.0 {
        v.push(r.dx.put());
        v.push(r.dy.put());
    }
    if chain {
        v.push(json!(r.walls));
    }
    J::Array(v)
}

pub(super) fn sweeps_get(m: &Model, id: i64) -> Result<String, Error> {
    wall_spec(m, id)?;
    Ok(J::Array(runs(m, id)?.iter().map(|(_, r)| run_text(r, id)).collect()).to_string())
}

const SWEEPS: &str = "sweeps are [[sweep or reveal, profile, left or right, height m],...], with \
     [.., shift out m, shift up m, [wall ids]] for one that runs on along other walls; one left out is deleted";

fn read_run(r: &J, wall: i64, i: usize) -> Result<Run, Error> {
    let why = || Error::Invalid(format!("sweep {}: {SWEEPS}", i + 1));
    let r = r.as_array().ok_or_else(why)?;
    let s = |k: usize| r.get(k).and_then(J::as_str).map(str::to_lowercase);
    let n = |k: usize, d: f64| r.get(k).map_or(Some(d), J::as_f64);
    let reveal = match s(0).as_deref() {
        Some("sweep" | "wall_sweep" | "cornice") => false,
        Some("reveal") => true,
        _ => return Err(why()),
    };
    let left = match s(2).as_deref() {
        Some("left" | "outside") => true,
        Some("right" | "inside") => false,
        _ => return Err(why()),
    };
    let (Some(profile), Some(z), Some(dx), Some(dy)) = (r.get(1).and_then(J::as_str), n(3, f64::NAN), n(4, 0.0), n(5, 0.0)) else {
        return Err(why());
    };
    let walls: Vec<i64> = match r.get(6) {
        None => vec![wall],
        Some(w) => serde_json::from_value(w.clone()).map_err(|_| why())?,
    };
    if r.len() > 7 || r.len() == 5 || !z.is_finite() || !walls.contains(&wall) {
        return Err(why());
    }
    Ok(Run { reveal, profile: profile.to_string(), left, z, dx, dy, walls })
}

/// The sweeps and reveals along the wall become exactly `t`; a sweep that runs on along other
/// walls goes as a whole when it is left out. One undo step.
pub(super) fn sweeps_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {SWEEPS}")))?;
    let rows = v.as_array().ok_or_else(|| Error::Invalid(SWEEPS.into()))?;
    let want: Vec<Run> = rows.iter().enumerate().map(|(i, r)| read_run(r, id, i)).collect::<Result<_, _>>()?;
    let have = runs(m, id)?;
    let mut left: Vec<Option<&Run>> = want.iter().map(Some).collect();
    let mut gone = vec![];
    for (sid, r) in &have {
        match left.iter_mut().find(|w| w.is_some_and(|w| same_run(w, r))) {
            Some(w) => *w = None,
            None => gone.push(*sid),
        }
    }
    let new: Vec<Run> = left.into_iter().flatten().cloned().collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    one_step(m, "wall_sweeps", |m| {
        for s in gone {
            m.delete_sweep(s)?;
        }
        for (i, r) in new.into_iter().enumerate() {
            let s = SweepSpec {
                kind: if r.reveal { SweepKind::Reveal } else { SweepKind::WallSweep },
                profile: r.profile,
                host: SweepHost::Walls(r.walls),
                side: if r.left { 1 } else { -1 },
                z: r.z,
                dx: r.dx,
                dy: r.dy,
                material: None,
            };
            m.add_sweep(&s).map_err(|e| Error::Invalid(format!("new sweep {}: {e}", i + 1)))?;
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "fields_wall_tests.rs"]
mod tests;

/// The stacked type the wall editor's Stack list picks: its name, or none.
pub(super) fn stack_get(m: &Model, id: i64) -> Result<String, Error> {
    let Some(st) = m.wall_stack(id)? else {
        return Ok("none".into());
    };
    let name = m.stack_types()?.into_iter().find(|s| s.0 == st).map(|s| s.1);
    Ok(name.unwrap_or_else(|| st.to_string()))
}

pub(super) fn stack_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let t = t.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        return m.set_wall_stack(id, None);
    }
    let types = m.stack_types()?;
    let Some(st) = types.iter().find(|s| s.1.eq_ignore_ascii_case(t) || s.0.to_string() == t) else {
        let names: Vec<&str> = types.iter().map(|s| s.1.as_str()).collect();
        return bad(format!("no stacked type {t}; the model has: {}", names.join(", ")));
    };
    m.set_wall_stack(id, Some(st.0))
}
