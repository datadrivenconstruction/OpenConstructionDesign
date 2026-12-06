// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The timeline steps of a mass and the joints of a component as JSON values, written by the
//! calls their panels make: the history panel's timeline edits, the joints panel's actions.
use super::bad;
use crate::elem::history::modifier_menu;
use crate::elem::joints_ui::{new_joint, Axis};
use ddc_geom::feature::{standard, Kind as FKind, NodeId, Timeline};
use ddc_model::joints::{Coord, JointKind};
use ddc_model::{Error, Model};
use serde_json::{json, Value as J};

const STEPS: &str = "{\"steps\": [{\"id\": ID, \"suppressed\": true or false, \"args\": {KEY: EXPRESSION}} \
    or {\"modify\": KIND, \"input\": ID}, in their order; a step left out is removed], \"marker\": ID or null}";

fn timeline(m: &Model, id: i64) -> Result<Timeline, Error> {
    m.mass_timeline(id)?.ok_or_else(|| Error::Invalid("not a property of this element: set history to timeline first".into()))
}

pub fn features_get(m: &Model, id: i64) -> Result<String, Error> {
    let t = timeline(m, id)?;
    let steps: Vec<J> = t
        .nodes
        .iter()
        .map(|n| {
            let args: serde_json::Map<String, J> = n.kind.args(standard()).into_iter().map(|(k, v, _)| (k, J::String(v))).collect();
            json!({"id": n.id, "name": n.name, "suppressed": n.suppressed, "args": args})
        })
        .collect();
    Ok(json!({"steps": steps, "marker": t.marker}).to_string())
}

enum Step {
    Old { id: NodeId, suppressed: Option<bool>, args: Vec<(String, String)> },
    New { op: String, input: NodeId },
}

/// One `edit_mass_timeline`, as the history panel's edits: one undo step; the own value changes nothing.
pub fn features_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let form = || Error::Invalid(format!("features is {STEPS}"));
    let v: J = serde_json::from_str(t).map_err(|_| form())?;
    let cur = timeline(m, id)?;
    let reg = standard();
    let menu = modifier_menu();
    let mut want = vec![];
    for s in v.get("steps").and_then(J::as_array).ok_or_else(form)? {
        if let Some(n) = s.get("id").and_then(J::as_u64) {
            let n = n as NodeId;
            let node = cur.nodes.iter().find(|x| x.id == n).ok_or_else(|| Error::Invalid(format!("no step {n}")))?;
            let now = node.kind.args(reg);
            let mut args = vec![];
            for (k, x) in s.get("args").and_then(J::as_object).into_iter().flatten() {
                let x = x.as_str().ok_or_else(form)?;
                match now.iter().find(|a| a.0 == *k) {
                    Some(a) if a.1 == x => {}
                    Some(_) => args.push((k.clone(), x.to_string())),
                    None => return bad(format!("step {n} has no argument '{k}'")),
                }
            }
            let suppressed = s.get("suppressed").and_then(J::as_bool).filter(|b| *b != node.suppressed);
            want.push(Step::Old { id: n, suppressed, args });
        } else if let (Some(op), Some(input)) = (s.get("modify").and_then(J::as_str), s.get("input").and_then(J::as_u64)) {
            if !menu.iter().any(|(k, free)| *k == op && *free) {
                let ok: Vec<&str> = menu.iter().filter(|x| x.1).map(|x| x.0).collect();
                return bad(format!("modify is one of {}; the others need faces picked in 3D", ok.join(", ")));
            }
            want.push(Step::New { op: op.into(), input: input as NodeId });
        } else {
            return Err(form());
        }
    }
    let kept: Vec<NodeId> = want.iter().filter_map(|s| if let Step::Old { id, .. } = s { Some(*id) } else { None }).collect();
    let removed: Vec<NodeId> = cur.nodes.iter().map(|n| n.id).filter(|n| !kept.contains(n)).collect();
    let marker = match v.get("marker") {
        None => cur.marker,
        Some(J::Null) => None,
        Some(x) => Some(x.as_u64().ok_or_else(form)? as NodeId),
    };
    let left: Vec<NodeId> = cur.nodes.iter().map(|n| n.id).filter(|n| kept.contains(n)).collect();
    let same = removed.is_empty()
        && left == kept
        && marker == cur.marker
        && want.iter().all(|s| matches!(s, Step::Old { suppressed: None, args, .. } if args.is_empty()));
    if same {
        return Ok(());
    }
    m.edit_mass_timeline(id, |tl| {
        for n in removed.iter().rev() {
            tl.remove(*n)?;
        }
        let mut order = vec![];
        for s in &want {
            match s {
                Step::Old { id, suppressed, args } => {
                    for (k, x) in args {
                        tl.set_arg(*id, k, x, reg)?;
                    }
                    if let Some(on) = suppressed {
                        tl.suppress(*id, *on)?;
                    }
                    order.push(*id);
                }
                Step::New { op, input } => {
                    let kind = FKind::Modify { op: op.clone(), input: *input, faces: vec![], args: vec![] };
                    order.push(tl.add("", kind)?);
                }
            }
        }
        for (i, n) in order.iter().enumerate() {
            if tl.nodes.get(i).map(|x| x.id) != Some(*n) {
                tl.move_to(*n, i)?;
            }
        }
        if tl.marker != marker {
            tl.set_marker(marker)?;
        }
        Ok(())
    })
}

const JOINTS: &str = "a JSON list of the joints: [{\"id\": ID, \"angle\": DEG, \"slide\": M, \"rot_limits\": [LO, HI] DEG or null, \
    \"slide_limits\": [LO, HI] M or null}, or {\"kind\": rigid|revolute|slider|cylindrical|ball, \"partner\": ID or null, \
    \"axis\": z|x|y} for a new one]; a joint left out is deleted; one change per call, as the panel makes it";

pub fn joints_get(m: &Model, id: i64) -> Result<String, Error> {
    let out: Vec<J> = m
        .joints_of(id)?
        .iter()
        .map(|j| {
            let a = m.joint_value(j.id, Coord::Angle).ok().flatten();
            let s = m.joint_value(j.id, Coord::Slide).ok().flatten();
            json!({"id": j.id, "kind": j.kind.name(), "a": j.a, "partner": j.b, "angle": a.map(f64::to_degrees), "slide": s,
                "rot_limits": j.rot.map(|(l, h)| [l.to_degrees(), h.to_degrees()]), "slide_limits": j.slide.map(|(l, h)| [l, h])})
        })
        .collect();
    Ok(J::Array(out).to_string())
}

enum Act {
    Drive(i64, Coord, f64),
    Limits(i64, String, Option<(f64, f64)>, Option<(f64, f64)>),
    Delete(i64),
    Add(JointKind, Option<i64>, Axis),
}

fn pair(j: Option<&J>, k: f64) -> Result<Option<Option<(f64, f64)>>, Error> {
    match j {
        None => Ok(None),
        Some(J::Null) => Ok(Some(None)),
        Some(J::Array(a)) if a.len() == 2 => match (a[0].as_f64(), a[1].as_f64()) {
            (Some(l), Some(h)) => Ok(Some(Some((l * k, h * k)))),
            _ => bad(format!("joints is {JOINTS}")),
        },
        _ => bad(format!("joints is {JOINTS}")),
    }
}

fn near(a: Option<(f64, f64)>, b: Option<(f64, f64)>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => (x.0 - y.0).abs() < 1e-9 && (x.1 - y.1).abs() < 1e-9,
        _ => false,
    }
}

/// The one change of the list, made by the joints panel's own call.
pub fn joints_set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let v: Vec<J> = serde_json::from_str(t).map_err(|_| Error::Invalid(format!("joints is {JOINTS}")))?;
    let cur = m.joints_of(id)?;
    let mut acts = vec![];
    let mut listed = vec![];
    for s in &v {
        if let Some(n) = s.get("id").and_then(J::as_i64) {
            let j = cur.iter().find(|j| j.id == n).ok_or_else(|| Error::Invalid(format!("no joint {n} on this component")))?;
            listed.push(n);
            let rot = pair(s.get("rot_limits"), 1f64.to_radians())?.unwrap_or(j.rot);
            let slide = pair(s.get("slide_limits"), 1.0)?.unwrap_or(j.slide);
            if !near(rot, j.rot) || !near(slide, j.slide) {
                acts.push(Act::Limits(n, j.name.clone(), rot, slide));
            }
            for (key, c, k) in [("angle", Coord::Angle, 1f64.to_radians()), ("slide", Coord::Slide, 1.0)] {
                let Some(x) = s.get(key).and_then(J::as_f64) else { continue };
                let now = m.joint_value(n, c)?;
                if now.is_none_or(|y| (y - x * k).abs() > 1e-9) {
                    acts.push(Act::Drive(n, c, x * k));
                }
            }
        } else {
            let kind = s.get("kind").and_then(J::as_str).and_then(JointKind::parse);
            let kind = kind.ok_or_else(|| Error::Invalid(format!("a new joint names its kind: {JOINTS}")))?;
            let axis = match s.get("axis").and_then(J::as_str).unwrap_or("z") {
                "z" => Axis::Vertical,
                "x" => Axis::X,
                "y" => Axis::Y,
                _ => return bad("axis is z, x or y"),
            };
            acts.push(Act::Add(kind, s.get("partner").and_then(J::as_i64), axis));
        }
    }
    acts.extend(cur.iter().filter(|j| !listed.contains(&j.id)).map(|j| Act::Delete(j.id)));
    match acts.as_slice() {
        [] => Ok(()),
        [Act::Drive(j, c, x)] => m.joint_drive(*j, *c, *x).map(|_| ()),
        [Act::Limits(j, n, r, s)] => m.joint_edit(*j, n, *r, *s),
        [Act::Delete(j)] => m.joint_delete(*j),
        [Act::Add(k, b, ax)] => {
            let s = new_joint(m, *k, id, *b, *ax)?;
            m.joint_add(&s).map(|_| ())
        }
        _ => bad("one change per call, as the panel makes it: add, delete, set limits or drive one joint"),
    }
}
