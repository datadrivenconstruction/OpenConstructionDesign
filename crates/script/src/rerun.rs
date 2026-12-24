// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A rerun with new params as edits of the recipe's own elements, matched by part key:
//! unchanged parts stay, changed extrusions are reshaped in place (same id), other changed
//! forms are replaced, new keys are created and vanished keys deleted. Nothing outside the
//! recipe's links is named, so the rest of the model cannot change. Parts a person edited or
//! deleted since the recipe built them are held: never reshaped, replaced, deleted or made again.

//! Building elements (`Op::Create`: walls, openings, rooms, roofs) are matched the same way and
//! changed through `set`, so their ids, locks and notes stay.

use std::collections::{BTreeSet, HashMap};

use ddc_ops::{Actor, Cat, End, Envelope, Field, Form, GeoOp, Group, NewEl, Op, Place, Ref, Targets, Unit, Value as OpValue, P3};
use serde_json::Value as J;

use crate::{PartOut, ScriptRun};

/// A live element of a recipe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub key: String,
    pub cat: Cat,
    pub id: i64,
}

/// Key prefix of the rows a boolean makes beside its part; no part name holds a `#`.
pub const EXTRA_KEY: &str = "#";

/// Part keys a rerun leaves as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// Changed by a person since the recipe wrote them.
    pub edited: BTreeSet<String>,
    /// Deleted outside the recipe.
    pub removed: BTreeSet<String>,
    /// Walls carrying openings or families the recipe did not make or a person changed: never
    /// deleted or replaced, which would take those with them.
    pub hosting: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RerunPlan {
    /// `None` when nothing changes.
    pub env: Option<Envelope>,
    pub kept: usize,
    pub reshaped: Vec<String>,
    /// Keys deleted and created again (a form kind that cannot be reshaped in place).
    pub replaced: Vec<String>,
    /// New parts with the envelope slot that creates them (replaced ones included).
    pub created: Vec<PartOut>,
    pub deleted: Vec<String>,
    /// Edited parts the new params would change, left as the person made them.
    pub held_edited: Vec<String>,
    /// Deleted parts the new params still build, not made again.
    pub held_removed: Vec<String>,
    /// Unchanged elements whose print is taken anew.
    pub refit: Vec<String>,
}

/// All ops in slot order, listed once: a lookup per part must not walk them again.
fn ops_of(run: &ScriptRun) -> Vec<&Op> {
    run.env.groups.iter().flat_map(|g| g.ops.iter()).collect()
}

fn other_ops(run: &ScriptRun) -> Vec<&Op> {
    let slots: BTreeSet<u32> = run.parts.iter().map(|p| p.slot).collect();
    run.env
        .groups
        .iter()
        .flat_map(|g| g.ops.iter())
        .enumerate()
        .filter(|(i, _)| !slots.contains(&(*i as u32)))
        .map(|x| x.1)
        .collect()
}

/// Same op apart from its slot.
fn same(a: &Op, b: &Op) -> bool {
    match (a, b) {
        (
            Op::Geometry(GeoOp::Solid {
                level: la,
                form: fa,
                material: ma,
                name: na,
                ifc: ia,
                role: ra,
                ..
            }),
            Op::Geometry(GeoOp::Solid {
                level: lb,
                form: fb,
                material: mb,
                name: nb,
                ifc: ib,
                role: rb,
                ..
            }),
        ) => la == lb && fa == fb && ma == mb && na == nb && ia == ib && ra == rb,
        (Op::Geometry(GeoOp::Gridshell { .. }), Op::Geometry(GeoOp::Gridshell { .. }))
        | (Op::Geometry(GeoOp::Member { .. }), Op::Geometry(GeoOp::Member { .. }))
        | (Op::Geometry(GeoOp::Terrain { .. }), Op::Geometry(GeoOp::Terrain { .. })) => {
            with_slot(a, 0) == with_slot(b, 0)
        }
        (
            Op::Geometry(GeoOp::Mass {
                level: la,
                form: fa,
                name: na,
                ..
            }),
            Op::Geometry(GeoOp::Mass {
                level: lb,
                form: fb,
                name: nb,
                ..
            }),
        ) => la == lb && fa == fb && na == nb,
        _ => a == b,
    }
}

fn with_slot(op: &Op, slot: u32) -> Op {
    match op {
        Op::Geometry(GeoOp::Solid {
            level,
            form,
            material,
            name,
            ifc,
            role,
            ..
        }) => Op::Geometry(GeoOp::Solid {
            slot,
            level: level.clone(),
            form: form.clone(),
            material: material.clone(),
            name: name.clone(),
            ifc: ifc.clone(),
            role: role.clone(),
        }),
        Op::Geometry(g @ (GeoOp::Gridshell { .. } | GeoOp::Member { .. } | GeoOp::Terrain { .. })) => {
            let mut g = g.clone();
            if let GeoOp::Gridshell { slot: s, .. } | GeoOp::Member { slot: s, .. } | GeoOp::Terrain { slot: s, .. } = &mut g {
                *s = slot;
            }
            Op::Geometry(g)
        }
        Op::Geometry(GeoOp::Mass {
            level, form, name, ..
        }) => Op::Geometry(GeoOp::Mass {
            slot,
            level: level.clone(),
            form: form.clone(),
            name: name.clone(),
        }),
        Op::Create { el, .. } => Op::Create { slot, el: el.clone() },
        other => other.clone(),
    }
}

/// Component tag of a solid (only the first part of a placed group carries one).
fn role_of(op: &Op) -> Option<&ddc_ops::RoleTag> {
    match op {
        Op::Geometry(GeoOp::Solid { role, .. }) => role.as_ref(),
        _ => None,
    }
}

/// The placed group a part key belongs to: `blade1` for `blade1/section2`.
fn group_of(key: &str) -> Option<&str> {
    key.rsplit_once('/').map(|(g, _)| g)
}

fn is_mass(op: &Op) -> bool {
    matches!(op, Op::Geometry(GeoOp::Mass { .. }))
}

/// Changed in place: an extrusion becoming another extrusion, keeping its level and material.
/// An old sweep or loft is replaced instead, since the model reshapes extrusions only.
fn reshape(old: &Op, new: &Op) -> Option<Form> {
    match (old, new) {
        (
            Op::Geometry(GeoOp::Solid {
                level: la,
                material: ma,
                name: na,
                ifc: ia,
                role: ra,
                form: Form::Extrude { .. },
                ..
            }),
            Op::Geometry(GeoOp::Solid {
                level: lb,
                material: mb,
                name: nb,
                ifc: ib,
                role: rb,
                form: f @ Form::Extrude { .. },
                ..
            }),
        ) if la == lb && ma == mb && na == nb && ia == ib && ra == rb => Some(f.clone()),
        _ => None,
    }
}

/// Slot references inside an element op rewritten by `to`; `None` when one has no target.
fn rebind(op: &Op, to: &dyn Fn(u32) -> Option<J>) -> Option<Op> {
    fn walk(v: &mut J, to: &dyn Fn(u32) -> Option<J>) -> Option<()> {
        match v {
            J::Object(o) if o.get("by").and_then(J::as_str) == Some("new") => {
                *v = to(o.get("slot")?.as_u64()? as u32)?;
            }
            J::Object(o) => o.values_mut().try_for_each(|x| walk(x, to))?,
            J::Array(a) => a.iter_mut().try_for_each(|x| walk(x, to))?,
            _ => {}
        }
        Some(())
    }
    let Op::Create { slot, el } = op else { return None };
    let mut v = serde_json::to_value(el).ok()?;
    walk(&mut v, to)?;
    Some(Op::Create { slot: *slot, el: serde_json::from_value(v).ok()? })
}

/// An element op with its host references named by part key, so two runs compare.
fn keyed(op: &Op, keys: &HashMap<u32, &str>) -> Option<Op> {
    let named = |s: u32| Some(serde_json::json!({"by": "set", "name": keys.get(&s)?}));
    match rebind(op, &named)? {
        Op::Create { el, .. } => Some(Op::Create { slot: 0, el }),
        _ => None,
    }
}

/// An element split into what `set` can change (fields, type) and the rest.
fn split(el: &NewEl) -> (Vec<Field>, Option<Ref>, NewEl) {
    let m = |n: &str, v: f64| Field::new(n, OpValue::num(v, Unit::M));
    let text = |n: &str, v: &str| Field::new(n, OpValue { v: J::from(v), unit: None });
    let (mut fields, mut ty_of, mut rest) = (vec![], None, el.clone());
    match &mut rest {
        NewEl::Wall { a: Place::At { p: a }, b: Place::At { p: b }, height, ty, fields: own, .. } => {
            let (pa, pb) = (a.to_m(), b.to_m());
            fields = vec![m("ax", pa[0]), m("ay", pa[1]), m("bx", pb[0]), m("by", pb[1]), m("height", height.to_m())];
            if let Some(i) = own.iter().position(|f| f.name == "layers") {
                fields.push(own.remove(i));
            }
            ty_of = ty.take();
            (*a, *b) = (P3::m(0.0, 0.0, pa[2]), P3::m(0.0, 0.0, pb[2]));
            *height = ddc_ops::Len::m(0.0);
        }
        NewEl::Door { at: Place::OnHost { along, from_end: End::A, .. }, fields: own, .. }
        | NewEl::Window { at: Place::OnHost { along, from_end: End::A, .. }, fields: own, .. } => {
            let width = own.iter().find(|f| f.name == "width").and_then(|f| f.value.v.as_f64());
            if let Some(w) = width {
                fields.push(m("along", along.to_m() - w / 2.0));
                fields.extend(std::mem::take(own));
                *along = ddc_ops::Len::m(0.0);
            }
        }
        NewEl::Room { at: Place::At { p }, name, number, .. } => {
            let at = p.to_m();
            fields = vec![text("name", name), text("number", number.as_deref().unwrap_or("")), m("px", at[0]), m("py", at[1])];
            (*p, *number) = (P3::m(0.0, 0.0, at[2]), None);
            name.clear();
        }
        _ => {}
    }
    // a window's sill is its own member; a door's arrives with its fields
    if let NewEl::Window { sill, at, .. } = &mut rest {
        fields.push(m("sill", sill.to_m()));
        *sill = ddc_ops::Len::m(0.0);
        if let Place::OnHost { z, .. } = at {
            *z = ddc_ops::Len::m(0.0);
        }
    }
    (fields, ty_of, rest)
}

/// The edits that change element `old` into `new` without making it again, `None` when only a
/// new element can. Both are keyed (`keyed`).
fn patch(old: &Op, new: &Op, made: &Op, target: &Ref) -> Option<Vec<Op>> {
    let (Op::Create { el: a, .. }, Op::Create { el: b, .. }, Op::Create { el: whole, .. }) = (old, new, made) else {
        return None;
    };
    let to = || Targets::Refs { refs: vec![target.clone()] };
    if std::mem::discriminant(a) == std::mem::discriminant(b)
        && matches!(b, NewEl::Roof { .. } | NewEl::Component { .. } | NewEl::MepRun { .. })
    {
        let v = serde_json::to_value(whole).ok()?;
        let field = Field::new("definition", OpValue { v, unit: None });
        return Some(if a == b { vec![] } else { vec![Op::Set { target: to(), fields: vec![field] }] });
    }
    let (fa, ta, ra) = split(a);
    let (fb, tb, rb) = split(b);
    // a value the new run no longer gives cannot be unset in place
    if ra != rb || (ta.is_some() && tb.is_none()) || fa.iter().any(|f| !fb.iter().any(|g| g.name == f.name)) {
        return None;
    }
    let mut ops = vec![];
    // a wall's layers and their type name go together: the type may not exist yet
    let built = fb.iter().find(|f| f.name == "layers").filter(|f| ta != tb || !fa.contains(f));
    let typed = built.is_some();
    if let Some(f) = built {
        let v = serde_json::json!({"layers": f.value.v, "type": serde_json::to_value(&tb).ok()?});
        ops.push(Op::Set { target: to(), fields: vec![Field::new("layers", OpValue { v, unit: None })] });
    }
    let fields: Vec<Field> = fb.into_iter().filter(|f| f.name != "layers" && !fa.contains(f)).collect();
    if !fields.is_empty() {
        ops.push(Op::Set { target: to(), fields });
    }
    if let Some(ty) = tb.filter(|t| !typed && ta.as_ref() != Some(t)) {
        ops.push(Op::SetType { target: to(), to: ty });
    }
    Some(ops)
}

/// One `set` for all walls that get the same layers, ahead of the rest: a shared type is
/// rewritten only when the edit names every wall on it.
fn gather_layers(ops: &mut Vec<Op>) {
    let mut sets: Vec<Op> = vec![];
    ops.retain(|op| {
        let Op::Set { target: Targets::Refs { refs }, fields } = op else { return true };
        if !matches!(fields.as_slice(), [f] if f.name == "layers") {
            return true;
        }
        match sets.iter_mut().find(|s| matches!(s, Op::Set { fields: f, .. } if f == fields)) {
            Some(Op::Set { target: Targets::Refs { refs: into }, .. }) => into.extend(refs.iter().cloned()),
            _ => sets.push(op.clone()),
        }
        false
    });
    ops.splice(0..0, sets);
}

/// Whether a new opening still fits the wall as `old` built it.
fn fits(wall: &Op, opening: &Op) -> bool {
    const EPS: f64 = 1e-6;
    let (Op::Create { el: NewEl::Wall { a, b, height, .. }, .. }, Op::Create { el, .. }) = (wall, opening) else {
        return false;
    };
    let (Place::At { p: a }, Place::At { p: b }) = (a, b) else { return false };
    let (a, b) = (a.to_m(), b.to_m());
    let (along, sill, fields) = match el {
        NewEl::Door { at: Place::OnHost { along, .. }, fields, .. } => (along.to_m(), 0.0, fields),
        NewEl::Window { at: Place::OnHost { along, .. }, sill, fields, .. } => (along.to_m(), sill.to_m(), fields),
        _ => return false,
    };
    let get = |n: &str| fields.iter().find(|f| f.name == n).and_then(|f| f.value.v.as_f64());
    let (Some(w), Some(h)) = (get("width"), get("height")) else { return false };
    let sill = get("sill").unwrap_or(sill);
    along - w / 2.0 >= -EPS && along + w / 2.0 <= (b[0] - a[0]).hypot(b[1] - a[1]) + EPS && sill + h <= height.to_m() + EPS
}

/// Kinds a recipe stored before their links existed could have made.
fn element(el: &NewEl) -> bool {
    use NewEl::*;
    matches!(el, Wall { .. } | Door { .. } | Window { .. } | Room { .. } | Roof { .. } | Component { .. } | MepRun { .. })
}

/// Whether the elements of `run` were stored without links: the recipe is older than they are.
pub fn unlinked(run: &ScriptRun, links: &[Link], held: &Held) -> bool {
    let ops = ops_of(run);
    let mut made = run.parts.iter().filter(|p| matches!(ops.get(p.slot as usize), Some(Op::Create { el, .. }) if element(el))).peekable();
    made.peek().is_some() && made.all(|p| !links.iter().any(|l| l.key == p.key) && !held.removed.contains(&p.key))
}

/// Edits turning the elements made by `old` (linked as `links`) into what `new` makes.
pub fn rerun_envelope(
    old: &ScriptRun,
    new: &ScriptRun,
    links: &[Link],
    held: &Held,
    actor: Actor,
    title: &str,
) -> Result<RerunPlan, String> {
    if other_ops(old) != other_ops(new) {
        return Err(
            "the new params change booleans of the recipe; rerun updates parts only: \
                    run the script as a new recipe instead"
                .into(),
        );
    }
    let link: HashMap<&str, &Link> = links.iter().map(|l| (l.key.as_str(), l)).collect();
    let (old_ops, new_ops) = (ops_of(old), ops_of(new));
    let old_op: HashMap<&str, &Op> = old
        .parts
        .iter()
        .filter_map(|p| Some((p.key.as_str(), *old_ops.get(p.slot as usize)?)))
        .collect();
    let mut plan = RerunPlan {
        env: None,
        kept: 0,
        reshaped: vec![],
        replaced: vec![],
        created: vec![],
        deleted: vec![],
        held_edited: vec![],
        held_removed: vec![],
        refit: vec![],
    };
    let (mut ops, mut gone) = (vec![], vec![]);
    let mut early: Vec<Op> = vec![];
    let mut slot = 0u32;
    let mut create = |ops: &mut Vec<Op>, op: &Op, key: &str, plan: &mut RerunPlan| {
        ops.push(with_slot(op, slot));
        plan.created.push(PartOut {
            key: key.to_string(),
            slot,
        });
        slot += 1;
    };
    let keys: BTreeSet<&str> = new.parts.iter().map(|p| p.key.as_str()).collect();
    // groups whose component tag moves: every part of the group is made again with the new
    // tag, none is reshaped in place under the old one
    let moved: BTreeSet<&str> = new
        .parts
        .iter()
        .filter_map(|p| {
            let (o, n) = (old_op.get(p.key.as_str())?, *new_ops.get(p.slot as usize)?);
            let tagged = role_of(o).is_some() || role_of(n).is_some();
            if tagged && role_of(o) != role_of(n) {
                group_of(&p.key)
            } else {
                None
            }
        })
        .collect();
    let names = |r: &ScriptRun| -> HashMap<u32, String> { r.parts.iter().map(|p| (p.slot, p.key.clone())).collect() };
    let (old_names, new_names) = (names(old), names(new));
    let old_keys: HashMap<u32, &str> = old_names.iter().map(|(s, k)| (*s, k.as_str())).collect();
    let new_keys: HashMap<u32, &str> = new_names.iter().map(|(s, k)| (*s, k.as_str())).collect();
    // a recipe stored before elements were linked holds none of them: they stay as they are
    let made = |r: &ScriptRun| -> Vec<Option<Op>> {
        let (ops, keys) = (ops_of(r), r.parts.iter().map(|p| (p.slot, p.key.as_str())).collect());
        ops.iter().filter(|o| matches!(o, Op::Create { .. })).map(|o| keyed(o, &keys)).collect()
    };
    let legacy = unlinked(old, links, held);
    if legacy && made(old) != made(new) {
        return Err("this recipe was saved before its walls, doors and other elements were linked to it, so a rerun \
                    cannot change them: run the script again as a new recipe (run_script), then delete the old elements"
            .into());
    }
    // where each element of the new run stands: kept (its id) or made here (its slot)
    let mut bound: HashMap<u32, Ref> = HashMap::new();
    for p in &new.parts {
        let op = *new_ops.get(p.slot as usize).ok_or("internal: part without op")?;
        if matches!(op, Op::Create { .. }) {
            if legacy {
                continue;
            }
            let to = |s: u32| serde_json::to_value(bound.get(&s)?).ok();
            let made = rebind(op, &to);
            let target = link.get(p.key.as_str()).map(|l| Ref::id(l.cat, l.id));
            if let Some(t) = &target {
                // a host made anew took the old one's openings with it
                let rehosted = made.as_ref().is_none_or(|m| {
                    matches!(m, Op::Create { el, .. } if serde_json::to_string(el).is_ok_and(|s| s.contains("\"by\":\"new\"")))
                });
                let was = old_op.get(p.key.as_str()).and_then(|o| keyed(o, &old_keys));
                let now = keyed(op, &new_keys);
                let edits = match (&was, &now) {
                    (Some(a), Some(b)) if !rehosted => made.as_ref().and_then(|m| patch(a, b, m, t)),
                    _ => None,
                };
                let same = !rehosted && was.is_some() && was == now;
                if same {
                    plan.kept += 1;
                    // a print taken anew: the rerun itself may move it (a wall under a changed roof)
                    if !held.edited.contains(&p.key) {
                        plan.refit.push(p.key.clone());
                    }
                } else if held.edited.contains(&p.key) || (edits.is_none() && held.hosting.contains(&p.key)) {
                    plan.held_edited.push(p.key.clone());
                } else if let Some(edits) = edits {
                    let wall = match op {
                        Op::Create { el: NewEl::Door { host: Ref::New { slot }, .. } | NewEl::Window { host: Ref::New { slot }, .. }, .. } => {
                            new_keys.get(slot).and_then(|k| old_op.get(k))
                        }
                        _ => None,
                    };
                    if wall.is_some_and(|w| fits(w, op)) {
                        early.extend(edits);
                    } else {
                        ops.extend(edits);
                    }
                    plan.reshaped.push(p.key.clone());
                } else {
                    let made = made.ok_or_else(|| format!("part `{}`: its host was deleted", p.key))?;
                    // openings of a wall that is replaced went with it
                    if !rehosted {
                        gone.push(t.clone());
                    }
                    plan.replaced.push(p.key.clone());
                    bound.insert(p.slot, Ref::slot(plan.created.len() as u32));
                    create(&mut ops, &made, &p.key, &mut plan);
                    continue;
                }
                bound.insert(p.slot, t.clone());
                continue;
            }
            match made {
                Some(made) if !held.removed.contains(&p.key) => {
                    bound.insert(p.slot, Ref::slot(plan.created.len() as u32));
                    create(&mut ops, &made, &p.key, &mut plan);
                }
                _ => plan.held_removed.push(p.key.clone()),
            }
            continue;
        }
        if held.removed.contains(&p.key) && !link.contains_key(p.key.as_str()) {
            plan.held_removed.push(p.key.clone());
            continue;
        }
        let Some(l) = link.get(p.key.as_str()) else {
            create(&mut ops, op, &p.key, &mut plan);
            continue;
        };
        let target = Ref::id(l.cat, l.id);
        let stale = group_of(&p.key).is_some_and(|g| moved.contains(g));
        match old_op.get(p.key.as_str()) {
            Some(o) if same(o, op) && !stale => plan.kept += 1,
            _ if held.edited.contains(&p.key) => plan.held_edited.push(p.key.clone()),
            Some(o) if is_mass(o) || is_mass(op) => {
                return Err(format!(
                    "part `{}` is a mass cut or joined by a boolean and the new params change \
                     it; a rerun cannot rebuild booleans: run the script as a new recipe",
                    p.key
                ))
            }
            Some(o) if !stale && reshape(o, op).is_some() => {
                let form = reshape(o, op).ok_or("internal")?;
                // reshape keeps the id: undo, links and references stay valid
                ops.push(Op::Geometry(GeoOp::Reshape { target, form }));
                plan.reshaped.push(p.key.clone());
            }
            _ => {
                gone.push(target);
                plan.replaced.push(p.key.clone());
                create(&mut ops, op, &p.key, &mut plan);
            }
        }
    }
    for l in links {
        // boolean bodies have no part of their own: they stay while the booleans are unchanged
        if l.key.starts_with(EXTRA_KEY) {
            continue;
        }
        if !keys.contains(l.key.as_str()) && (held.edited.contains(&l.key) || held.hosting.contains(&l.key)) {
            plan.held_edited.push(l.key.clone());
        } else if !keys.contains(l.key.as_str()) {
            gone.push(Ref::id(l.cat, l.id));
            plan.deleted.push(l.key.clone());
        }
    }
    ops.splice(0..0, early);
    gather_layers(&mut ops);
    if !gone.is_empty() {
        // deletes first: a replaced part's new row never meets its old one
        ops.insert(
            0,
            Op::Delete {
                target: Targets::Refs { refs: gone },
            },
        );
    }
    if !ops.is_empty() {
        let mut env = Envelope::new(actor, title);
        env.groups.push(Group {
            id: 1,
            title: title.to_string(),
            ops,
            depends_on: vec![],
            why: String::new(),
        });
        plan.env = Some(env);
    }
    Ok(plan)
}
