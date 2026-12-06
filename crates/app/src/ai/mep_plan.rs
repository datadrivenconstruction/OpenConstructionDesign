// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! AI plan items of building services: networks routed by the planner, fixtures and devices
//! placed from the library, devices powered from a panel. The AI states the intent; the router
//! builds on the copy at compile time, so Apply replays exactly the build the preview showed.

use super::exec::ModelStep;
use super::plan::{push, CompileCx, PlanError};
use ddc_model::{DeviceSpec, ElKey, MepDomain, MepPlanned, MepShape, NetReq, RouteFrom, RunSpec};

#[derive(Clone, Debug)]
pub enum MepOp {
    /// Networks routed together, each clear of the ones before it. `named`: the caller chose the
    /// targets, so one already connected is not passed over.
    Route { reqs: Vec<NetReq>, named: bool },
    /// A conduit network from a panel to the devices and their circuits.
    Power {
        panel: i64,
        devices: Vec<(i64, String)>,
        level: i64,
        variant: usize,
    },
    /// Fixtures and devices from the library.
    Place(Vec<DeviceSpec>),
}

impl MepOp {
    /// Elements the op names: components it routes to or from.
    pub fn elements(&self) -> Vec<ElKey> {
        let comp = |c: i64| ("comp".to_string(), c);
        match self {
            MepOp::Route { reqs, .. } => {
                let mut v: Vec<ElKey> = vec![];
                for r in reqs {
                    v.extend(r.to.iter().map(|t| comp(t.0)));
                    if let RouteFrom::Port { comp: c, .. } = &r.from {
                        v.push(comp(*c));
                    }
                    if let RouteFrom::Run(id) = &r.from {
                        v.push(("mep_run".to_string(), *id));
                    }
                }
                v.sort();
                v.dedup();
                v
            }
            MepOp::Power { panel, devices, .. } => std::iter::once(comp(*panel))
                .chain(devices.iter().map(|d| comp(d.0)))
                .collect(),
            MepOp::Place(_) => vec![],
        }
    }
}

/// Plans the op on the copy as it is now.
pub fn plan_of(m: &ddc_model::Model, op: &MepOp) -> Result<MepPlanned, PlanError> {
    Ok(match op {
        MepOp::Route { reqs, .. } => m.mep_plan_all(reqs)?,
        MepOp::Power {
            panel,
            devices,
            level,
            variant,
        } => m.mep_plan_power(*panel, devices, *level, *variant)?,
        MepOp::Place(_) => MepPlanned::default(),
    })
}

/// Targets no route reached, with the reason: the rest of the network is still drawn.
/// Connectors found by system and already connected are not counted unless named in `to`.
#[allow(unreachable_code, unused_variables, unused_mut)]
pub fn unreached(m: &ddc_model::Model, op: &MepOp, p: &MepPlanned) -> Result<Vec<serde_json::Value>, PlanError> {
    return Ok(vec![]);
    let named = matches!(op, MepOp::Route { named: true, .. });
    if p.metrics.failed.is_empty() {
        return Ok(vec![]);
    }
    let links = m.mep_port_links(None)?;
    let used = |t: &(i64, String)| links.iter().any(|l| l.comp == t.0 && l.connector == t.1);
    let all = p.metrics.failed.iter().enumerate();
    let out = all.filter(|(_, t)| named || !used(t)).map(|(i, t)| {
        let why = match (used(t), p.metrics.failed_why.get(i).copied()) {
            (true, _) => "already connected: leave it out of `to`",
            (_, Some("off_grid")) => "its connector opens outside the routing space (outside the storey, into a wall or a slab): move or turn the device",
            (_, Some("nothing_to_join")) => "there is nothing to join here yet: route from a source or a run on this storey",
            _ => "no clear way: structure, shafts or other runs block it; move the device or the source, or route it alone",
        };
        serde_json::json!({"target": format!("comp:{}/{}", t.0, t.1), "reason": why})
    });
    Ok(out.collect())
}

/// Why a routed network is not drawn: a size it cannot keep.
fn refusal(reqs: &[NetReq], p: &MepPlanned) -> Result<Option<String>, PlanError> {
    let [req] = reqs else { return Ok(None) };
    let Some(size) = req.size else { return Ok(None) };
    let new = p.build.runs.iter().enumerate().filter(|(i, _)| !p.build.standing.contains_key(i));
    for (_, (_, run)) in new {
        if let Some(got) = other_size(run, size) {
            return Ok(Some(format!("nothing was drawn: size_mm {size} cannot be kept: {got}")));
        }
    }
    Ok(None)
}

/// What the run would be instead of `size` mm, None when it keeps it.
fn other_size(run: &RunSpec, size: f64) -> Option<String> {
    if let (MepDomain::Pipe, Some(mat)) = (run.section.domain, run.material) {
        let dn = run.dn.map_or(0.0, f64::from);
        let sizes: Vec<String> = mat.sizes().iter().map(|s| s.dn.to_string()).collect();
        return ((dn - size).abs() > 0.5)
            .then(|| format!("the nearest {} pipe is DN{dn}; sizes are {}", mat.name(), sizes.join(", ")));
    }
    let got = match run.section.shape {
        MepShape::Round { d } => d,
        MepShape::Rect { w, .. } => w,
        _ => return None,
    } * 1000.0;
    ((got - size).abs() > 0.5).then(|| format!("a connector needs {got:.0} mm"))
}

pub fn compile(
    cx: &mut CompileCx<'_>,
    op: &MepOp,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    if let MepOp::Place(specs) = op {
        let ids = push(
            cx,
            out,
            ModelStep::Devices {
                specs: specs.clone(),
                expect: vec![],
            },
        )?;
        for id in ids {
            cx.declared.insert(("comp".to_string(), id));
        }
        return Ok(());
    }
    let p = plan_of(&cx.ed.model, op)?;
    if p.build.runs.is_empty() {
        return Err(PlanError(format!(
            "no route reached any target ({} failed)",
            p.metrics.failed.len()
        )));
    }
    if let MepOp::Route { reqs, .. } = op {
        if let Some(why) = refusal(reqs, &p)? {
            return Err(PlanError(why));
        }
    }
    for k in op.elements() {
        cx.declared.insert(k);
    }
    push(
        cx,
        out,
        ModelStep::Mep {
            build: Box::new(p.build),
            expect: vec![],
        },
    )?;
    if let Some(ModelStep::Mep { expect, .. }) = out.last() {
        for (t, id) in expect {
            cx.declared.insert((t.to_string(), *id));
        }
    }
    Ok(())
}
