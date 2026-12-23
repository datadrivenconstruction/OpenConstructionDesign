// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `build_state`: reads back roofs (edge slopes in degrees, joins, skylights, fascias, gutters),
//! the section and elevation views and the sheets with their plans.

use super::fmt::{self, Out};
use super::modify_cmds::bad;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_geom::sweep::SweepKind;
use ddc_model::{RoofKind, SweepHost, SweepSpec};
use serde_json::{json, Value as J};

fn word(a: &J, k: &str, allowed: &[&str]) -> Result<String, String> {
    a[k].as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| allowed.contains(&s.as_str()))
        .ok_or_else(|| bad(k, &format!("needs one of {}", allowed.join(", "))))
}

fn r1(x: f64) -> J {
    fmt::num((x * 10.0).round() / 10.0)
}

/// Read-back of what the tools above make: roof slopes in degrees, the views, the sheets.
pub fn build_state(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let what = word(a, "what", &["roofs", "views", "sheets"])?;
    let m = &c.ed.model;
    let mut o = Out::new(c.max_chars);
    match what.as_str() {
        "roofs" => {
            let ids: Vec<i64> = {
                let mut st = m
                    .sql()
                    .prepare("SELECT id FROM roof ORDER BY id")
                    .map_err(|e| e.to_string())?;
                let rows = st
                    .query_map([], |r| r.get::<_, i64>(0))
                    .map_err(|e| e.to_string())?;
                rows.flatten().collect()
            };
            let sweeps: Vec<(i64, SweepSpec)> = m
                .sweeps(None)
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter_map(|i| Some((i, m.sweep(i).ok()?)))
                .collect();
            let list: Vec<J> = ids
                .iter()
                .filter_map(|id| {
                    let s = m.roof(*id).ok()?;
                    let joined = m.roof_ext(*id).ok().flatten().and_then(|e| e.2);
                    let on_roof = |sp: &SweepSpec, k: SweepKind| {
                        sp.kind == k && matches!(&sp.host, SweepHost::Roof { roof, .. } if roof == id)
                    };
                    let (shape, slopes, mansard) = match &s.kind {
                        RoofKind::Footprint { slopes, mansard, .. } => (
                            "footprint",
                            json!(slopes.iter().map(|x| x.map(r1)).collect::<Vec<_>>()),
                            json!(mansard.map(|(h, up)| json!({"break_height_m": r1(h), "upper_slope_deg": up.map(r1)}))),
                        ),
                        RoofKind::Extrusion { .. } => ("extrusion", J::Null, J::Null),
                        RoofKind::Arrow { tail, head, rise, .. } => {
                            let run = ((head.0 - tail.0).powi(2) + (head.1 - tail.1).powi(2)).sqrt().max(1e-9);
                            ("arrow", json!([r1((rise / run).atan().to_degrees())]), J::Null)
                        }
                    };
                    Some(json!({
                        "ref": format!("roof:{id}"),
                        "shape": shape,
                        "edge_slopes_deg": slopes,
                        "gable_edges": "null slope: a gable end",
                        "mansard": mansard,
                        "overhang_m": r1(s.overhang),
                        "joined_to": joined.map(|t| format!("roof:{t}")),
                        "skylights": m.skylights(*id).map(|v| v.len()).unwrap_or(0),
                        "fascias": sweeps.iter().filter(|(_, sp)| on_roof(sp, SweepKind::Fascia)).count(),
                        "gutters": sweeps.iter().filter(|(_, sp)| on_roof(sp, SweepKind::Gutter)).count(),
                    }))
                })
                .collect();
            o.put("roofs", &J::Array(list));
        }
        "views" => {
            let list: Vec<J> = m
                .view_defs()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, s)| {
                    json!({
                        "ref": format!("view:{id}"),
                        "kind": if s.kind == ddc_model::ViewKind::Section { "section" } else { "elevation" },
                        "name": s.name,
                        "a": [fmt::num(s.a.0), fmt::num(s.a.1)],
                        "b": [fmt::num(s.b.0), fmt::num(s.b.1)],
                        "depth_m": fmt::num(s.depth),
                    })
                })
                .collect();
            o.put("views", &J::Array(list));
        }
        _ => {
            let levels = c.ed.levels();
            let list: Vec<J> = m
                .sheets()
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|(id, d)| {
                    let vps = m.viewports(id).unwrap_or_default();
                    let plans: Vec<String> = vps
                        .iter()
                        .filter_map(|(_, v)| match v.view {
                            ddc_model::ViewRef::Plan { level, .. } => levels
                                .iter()
                                .find(|l| l.0 == level)
                                .map(|l| format!("level:{level} {}", l.1)),
                            ddc_model::ViewRef::View(_) | ddc_model::ViewRef::View3d(_) => None,
                        })
                        .collect();
                    json!({
                        "id": id,
                        "number": d.number,
                        "name": d.name,
                        "paper": d.paper,
                        "views": vps.len(),
                        "plans": plans,
                    })
                })
                .collect();
            o.put("sheets", &J::Array(list));
        }
    }
    Ok(Done {
        reply: o.finish(),
        images: vec![],
    })
}
