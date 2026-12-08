// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Handler of `edit_terrain`: survey points and boundary of a toposolid through the `Model`
//! calls of the terrain tools (`topo.rs`), so point numbers stay. One plan item; an offset
//! move resolves on the copy, so Apply replays the preview. Lengths are metres.

use super::modify_cmds::{add_op, bad, finite, pair};
use super::modify_plan::{ToolAct, P2};
use super::plan::PlanOp;
use super::session::{Core, Done};
use crate::topo::Grade;
use ddc_ai::CallCx;
use ddc_model::{Error, Model};
use serde_json::Value as J;
use std::collections::HashMap;

pub type P3 = (f64, f64, f64);

/// One terrain edit as the call asks it.
#[derive(Clone, Debug, PartialEq)]
pub enum TopoEdit {
    Add(Vec<P3>),
    /// New positions, one per point number (entering an elevation).
    MoveTo(Vec<(i64, P3)>),
    /// One offset for the numbered points (dragging one).
    MoveBy(Vec<i64>, P3),
    Delete(Vec<i64>),
    Boundary(Vec<P2>),
    /// Smooth or flatten the points inside a plan region (smooth and flatten tools).
    Grade(Vec<P2>, Grade),
}

/// A resolved edit: every value fixed, as the model call takes it.
#[derive(Clone, Debug, PartialEq)]
pub enum TopoStep {
    Add(Vec<P3>),
    Move(Vec<(i64, P3)>),
    Delete(Vec<i64>),
    Boundary(Vec<P2>),
    Grade(Vec<P2>, Grade),
}

impl TopoEdit {
    /// The edit on `m` as it is; an unknown number or too few points left are refused by name.
    pub fn resolve(&self, m: &Model, topo: i64) -> Result<TopoStep, String> {
        let pts: HashMap<i64, P3> = m
            .topo_points(topo)
            .map_err(|_| bad("terrain", &format!("no terrain {topo}; query_elements finds them")))?
            .into_iter()
            .collect();
        let known = |idx: &[i64]| -> Result<(), String> {
            match idx.iter().position(|i| !pts.contains_key(i)) {
                Some(k) => Err(bad(&format!("indices[{k}]"), &format!("no point {} in toposolid:{topo}", idx[k]))),
                None => Ok(()),
            }
        };
        Ok(match self {
            TopoEdit::Add(p) => TopoStep::Add(p.clone()),
            TopoEdit::MoveTo(mv) => {
                known(&mv.iter().map(|x| x.0).collect::<Vec<_>>())?;
                TopoStep::Move(mv.clone())
            }
            TopoEdit::MoveBy(idx, d) => {
                known(idx)?;
                TopoStep::Move(
                    idx.iter()
                        .map(|i| {
                            let p = pts[i];
                            (*i, (p.0 + d.0, p.1 + d.1, p.2 + d.2))
                        })
                        .collect(),
                )
            }
            TopoEdit::Delete(idx) => {
                known(idx)?;
                let left = pts.keys().filter(|i| !idx.contains(i)).count();
                if left < 3 {
                    return Err(bad("indices", &format!("{left} points would be left; a terrain needs at least 3")));
                }
                TopoStep::Delete(idx.clone())
            }
            TopoEdit::Boundary(r) => TopoStep::Boundary(r.clone()),
            TopoEdit::Grade(r, g) => TopoStep::Grade(r.clone(), *g),
        })
    }
}

impl TopoStep {
    /// The terrain tool's model call: points tool, drag or elevation entry, delete, boundary.
    pub fn run(&self, m: &mut Model, topo: i64) -> Result<(), Error> {
        match self {
            TopoStep::Add(p) => m.add_topo_points(topo, p),
            TopoStep::Move(mv) if mv.len() == 1 => m.move_topo_point(topo, mv[0].0, mv[0].1),
            TopoStep::Move(mv) => m.move_topo_points(topo, mv),
            TopoStep::Delete(idx) => m.delete_topo_points(topo, idx),
            TopoStep::Boundary(r) => m.set_topo_boundary(topo, r),
            TopoStep::Grade(r, g) => crate::topo::grade(m, topo, r, *g).map(|_| ()),
        }
    }
}

fn p3(v: &J) -> Option<P3> {
    match v.as_array()?.iter().map(finite).collect::<Option<Vec<f64>>>()?.as_slice() {
        [x, y, z] => Some((*x, *y, *z)),
        _ => None,
    }
}

fn points(a: &J, k: &str) -> Result<Vec<P3>, String> {
    let list = a[k].as_array().filter(|l| !l.is_empty()).ok_or_else(|| bad(k, "needs one or more [x, y, z] points in metres"))?;
    let max = ddc_ai::limits::TERRAIN_POINTS.get_us();
    if list.len() > max {
        return Err(bad(k, &ddc_ai::limits::TERRAIN_POINTS.refusal(format!("{} points", list.len()))));
    }
    list.iter().enumerate().map(|(i, v)| p3(v).ok_or_else(|| bad(&format!("{k}[{i}]"), "needs [x, y, z] in metres"))).collect()
}

fn indices(a: &J) -> Result<Vec<i64>, String> {
    let list = a["indices"].as_array().filter(|l| !l.is_empty()).ok_or_else(|| bad("indices", "needs one or more point numbers"))?;
    let mut out: Vec<i64> = vec![];
    for (i, v) in list.iter().enumerate() {
        let n = v.as_i64().ok_or_else(|| bad(&format!("indices[{i}]"), "needs a point number"))?;
        if out.contains(&n) {
            return Err(bad(&format!("indices[{i}]"), &format!("point {n} is named twice")));
        }
        out.push(n);
    }
    Ok(out)
}

fn region(a: &J) -> Result<Vec<P2>, String> {
    let ring: Option<Vec<P2>> = a["region"].as_array().and_then(|r| r.iter().map(pair).collect());
    ring.filter(|r| r.len() >= 3).ok_or_else(|| bad("region", "needs three or more [x, y] points in metres"))
}

/// Averaging passes; 3 and 1..=50 as the smooth tool takes them.
fn passes(a: &J) -> Result<u32, String> {
    match &a["passes"] {
        J::Null => Ok(3),
        v => v.as_u64().filter(|n| (1..=50).contains(n)).map(|n| n as u32).ok_or_else(|| bad("passes", "needs a whole number from 1 to 50")),
    }
}

/// `toposolid:ID`, checked against the model.
fn terrain_arg(c: &Core, a: &J) -> Result<i64, String> {
    let s = a["terrain"].as_str().map(str::trim).unwrap_or_default();
    let id = s.strip_prefix("toposolid:").and_then(|n| n.trim().parse::<i64>().ok());
    let id = id.ok_or_else(|| bad("terrain", "needs toposolid:ID"))?;
    let known = c.ed.model.toposolids().map_err(|e| e.to_string())?.iter().any(|t| t.0 == id);
    if !known {
        return Err(bad("terrain", &format!("no terrain {id}; query_elements finds them")));
    }
    Ok(id)
}

fn edit_of(a: &J) -> Result<TopoEdit, String> {
    Ok(match a["action"].as_str().unwrap_or_default() {
        "add_points" => TopoEdit::Add(points(a, "points")?),
        "move_points" => {
            let idx = indices(a)?;
            match (&a["to"], &a["by"]) {
                (J::Null, J::Null) | (J::Array(_), J::Array(_)) => {
                    return Err(bad("to", "give either to (one position per index) or by (one offset)"))
                }
                (J::Null, by) => {
                    let d: Option<Vec<f64>> = by.as_array().and_then(|l| l.iter().map(finite).collect());
                    let d = match d.as_deref() {
                        Some([x, y]) => (*x, *y, 0.0),
                        Some([x, y, z]) => (*x, *y, *z),
                        _ => return Err(bad("by", "needs [dx, dy] or [dx, dy, dz] in metres")),
                    };
                    if d.0.abs() + d.1.abs() + d.2.abs() <= 1e-9 {
                        return Err(bad("by", "moves nothing"));
                    }
                    TopoEdit::MoveBy(idx, d)
                }
                _ => {
                    let to = points(a, "to")?;
                    if to.len() != idx.len() {
                        return Err(bad("to", &format!("{} positions for {} indices; give one per index", to.len(), idx.len())));
                    }
                    TopoEdit::MoveTo(idx.into_iter().zip(to).collect())
                }
            }
        }
        "delete_points" => TopoEdit::Delete(indices(a)?),
        "set_boundary" => {
            let ring: Option<Vec<P2>> = a["boundary"].as_array().and_then(|r| r.iter().map(pair).collect());
            match ring {
                Some(r) if r.len() >= 3 => TopoEdit::Boundary(r),
                _ => return Err(bad("boundary", "needs three or more [x, y] points in metres")),
            }
        }
        "smooth" => TopoEdit::Grade(region(a)?, Grade::Smooth(passes(a)?)),
        "flatten" => {
            let z = finite(&a["z"]).ok_or_else(|| bad("z", "needs the height in metres"))?;
            TopoEdit::Grade(region(a)?, Grade::Flatten(z))
        }
        _ => return Err(bad("action", "needs add_points, move_points, delete_points, set_boundary, smooth or flatten")),
    })
}

/// One terrain tool step on an existing toposolid.
pub fn edit_terrain(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let topo = terrain_arg(c, a)?;
    let edit = edit_of(a)?;
    // refused now when it cannot resolve on the model as it is; the item resolves again on the copy
    edit.resolve(&c.ed.model, topo)?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::TopoEdit { topo, edit }))
}
