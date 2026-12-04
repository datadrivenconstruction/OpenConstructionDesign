// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `walls_from_underlay`: the wall-from-line tool (`wall_pick`) driven by points instead of
//! clicks. The lines are the drawings placed under the level; the axes come from the same
//! `wall_pick::plan` the hand tool commits, so a line under a wall, a miss and a tight face are
//! refused with the same words. The axes go in as one `create_elements` wall item.

use super::session::{Core, Done};
use crate::wall_tool::WallTool;
use ddc_ai::CallCx;
use ddc_geom::{v2, V2};
use serde_json::{json, Value as J};
use std::sync::Arc;

/// How far from a point a line still counts, m.
const RADIUS: f64 = 0.3;

/// Lines to pick from: those of an attached drawing (`id`), else the drawings the person placed
/// under the level in the plan.
fn lines_of(c: &Core, a: &J, level: i64) -> Result<(Arc<Vec<(V2, V2)>>, Arc<Vec<u32>>), String> {
    if a["id"].is_null() {
        if c.ed.level != level || c.ed.tool.underlay_segs.is_empty() {
            return Err("no drawing under this level: pass the id of an attached dxf, dwg or pdf (attachments_list)".into());
        }
        return Ok((c.ed.tool.underlay_segs.clone(), c.ed.tool.lp.layers.clone()));
    }
    let f = super::attach::shared(c, super::attach::id_of(a)?)?;
    let u = super::attach::load_underlay(&f, a)?;
    let mut names: Vec<&str> = vec![];
    let (mut segs, mut layers) = (vec![], vec![]);
    for l in &u.lines {
        let n = names.iter().position(|x| *x == l.layer.as_str()).unwrap_or_else(|| {
            names.push(l.layer.as_str());
            names.len() - 1
        });
        segs.push((v2(l.a.0, l.a.1), v2(l.b.0, l.b.1)));
        layers.push(n as u32);
    }
    Ok((Arc::new(segs), Arc::new(layers)))
}

fn point(v: &J) -> Option<V2> {
    let a = v.as_array().filter(|a| a.len() == 2)?;
    let (x, y) = (a[0].as_f64()?, a[1].as_f64()?);
    (x.is_finite() && y.is_finite()).then(|| v2(x, y))
}

fn same_axis(a: (V2, V2), b: (V2, V2)) -> bool {
    let near = |p: V2, q: V2| (p - q).len() < 1e-6;
    (near(a.0, b.0) && near(a.1, b.1)) || (near(a.0, b.1) && near(a.1, b.0))
}

/// Wall axes for the picks `at`, or the refusal naming the pick. Pure over the tool's state.
pub(super) fn axes_for(t: &WallTool, at: &[V2]) -> Result<Vec<(V2, V2)>, String> {
    let mut out: Vec<(V2, V2)> = vec![];
    for (i, p) in at.iter().enumerate() {
        let got = crate::wall_pick::plan(t, *p).map_err(|e| format!("at[{i}] [{}, {}]: {e}", p.x, p.y))?;
        for axis in got {
            if !out.iter().any(|o| same_axis(*o, axis)) {
                out.push(axis);
            }
        }
    }
    if out.is_empty() {
        return Err("no wall: the picks gave no line".into());
    }
    Ok(out)
}

pub fn walls_from_underlay(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let at: Vec<V2> = a["at"]
        .as_array()
        .ok_or("at must be a list of [x, y] points")?
        .iter()
        .enumerate()
        .map(|(i, p)| point(p).ok_or_else(|| format!("at[{i}] must be [x, y] in metres")))
        .collect::<Result<_, _>>()?;
    if at.is_empty() {
        return Err("at is empty".into());
    }
    let level = super::tools_write::level_of(c, a, "level", c.ed.level)?;
    let radius = match a["radius"].as_f64() {
        None => RADIUS,
        Some(r) if r.is_finite() && r > 0.0 => r,
        Some(_) => return Err("radius must be above zero".into()),
    };
    let wtype = super::tools_write::type_ref(c, a, "wall_type")?;
    let face = a["face"].as_bool().unwrap_or(false);
    let (segs, layers) = lines_of(c, a, level)?;
    let half = {
        let id = match &wtype {
            Some(r) => match r.id {
                super::plan::IdOrNew::Id(n) => Some(n),
                super::plan::IdOrNew::New(_) => None,
            },
            None => c.ed.types.first().map(|t| t.id),
        };
        id.and_then(|n| c.ed.type_by_id(n)).map_or(0.0, |t| t.thickness() / 2.0)
    };
    let mut t = WallTool::new();
    t.underlay_segs = segs;
    t.lp.layers = layers;
    // existing walls are only known for the level the editor shows
    if level == c.ed.level {
        t.walls = c.ed.tool.walls.iter().map(|w| crate::snap::SnapWall { a: w.a, b: w.b, half: w.half }).collect();
        t.wall_ids = c.ed.tool.wall_ids.clone();
    }
    t.radius = radius;
    t.half = half;
    t.pick_face = face;
    t.lp.pick_chain = a["chain"].as_bool().unwrap_or(false);
    let axes = axes_for(&t, &at)?;
    if axes.len() > ddc_ai::catalog::MAX_CREATE_ITEMS {
        return Err(format!(
            "{} walls picked, at most {} per item: pick fewer lines or no chain",
            axes.len(),
            ddc_ai::catalog::MAX_CREATE_ITEMS
        ));
    }
    let items: Vec<J> = axes
        .iter()
        .map(|(p, q)| {
            let mut o = json!({"a": [p.x, p.y], "b": [q.x, q.y], "level": level});
            if let Some(h) = a["height"].as_f64() {
                o["height"] = json!(h);
            }
            if let Some(s) = a["type"].as_str() {
                o["type"] = json!(s);
            }
            o
        })
        .collect();
    let mut args = json!({"title": a["title"], "cat": "wall", "items": items});
    if let Some(w) = a["why"].as_str() {
        args["why"] = json!(w);
    }
    super::tools_write::create_elements(c, &args, cx)
}
