// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sizes of a whole network from its own flows: the smallest listed size within the limit for
//! every run, its shape and material kept, never below the connectors it reaches.

use std::collections::HashMap;

use ddc_geom::mep::{Domain, PipeMaterial, Shape, SystemKind};

use super::check::AIR_MAX;
use super::{duct_sizing, invalid, with_dn, MepIssue, MepSystemCheck, RunSpec};
use crate::{Error, Model};

/// Speed limits a caller may give, m/s.
const SPEED: (f64, f64) = (0.1, 20.0);
/// Friction limits a caller may give, Pa/m.
const FRICTION: (f64, f64) = (0.1, 10.0);
/// Step of a rectangular duct's width, mm.
const WIDTH_STEP: u32 = 50;

/// What a size must keep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MepLimit {
    /// At most this speed, m/s.
    Speed(f64),
    /// Air ducts: at most this friction, Pa/m, and the guideline speed.
    Friction(f64),
}

/// New size of one run.
#[derive(Clone, Debug, PartialEq)]
pub struct MepSize {
    pub run: i64,
    pub shape: Shape,
    pub wall: f64,
    pub material: Option<PipeMaterial>,
    pub dn: Option<u32>,
    pub from: String,
    pub to: String,
}

/// Why the flows of a network cannot be trusted for sizing.
fn blocker(c: &MepSystemCheck) -> Option<String> {
    c.issues.iter().find_map(|i| {
        Some(match i {
            MepIssue::Network { message } => format!("it cannot be built ({message})"),
            MepIssue::Broken { parts } => format!("it is in {parts} unconnected parts"),
            MepIssue::NotConnected { comp, connector } => {
                format!("connector {connector} of component {comp} belongs to it but no run reaches it")
            }
            MepIssue::WrongSystem { comp, connector } => {
                format!("connector {connector} of component {comp} does not fit it")
            }
            MepIssue::Loop => "it has a loop, and the flow in a loop is not known".to_string(),
            MepIssue::NoFlow => "it has no flow: no consumer is connected".to_string(),
            MepIssue::ZeroFlow => "it has no flow: the connected devices have none set".to_string(),
            MepIssue::NoDesignFlow => "no design flow is given, so it is not sized by flow".to_string(),
            _ => return None,
        })
    })
}

/// Listed sizes of the run's own shape and material, small to large.
fn candidates(s: &RunSpec) -> Vec<RunSpec> {
    let with = |shape: Shape| {
        let mut r = s.clone();
        r.section.shape = shape;
        r
    };
    let mm = |v: u32| v as f64 / 1000.0;
    let widths = |h: f64| -> Vec<f64> {
        let low = (h / duct_sizing::MAX_ASPECT).max(0.1);
        (1..)
            .map(|k| mm(k * WIDTH_STEP))
            .skip_while(|w| *w + 1e-9 < low)
            .take_while(|w| *w <= h * duct_sizing::MAX_ASPECT + 1e-9)
            .collect()
    };
    match (s.section.domain, s.section.shape) {
        (Domain::Pipe, _) => {
            let m = s.material.unwrap_or(PipeMaterial::Steel);
            m.sizes().iter().filter_map(|x| with_dn(s, x.dn).ok()).collect()
        }
        (Domain::Duct, Shape::Round { .. }) => {
            duct_sizing::ROUND_MM.iter().map(|d| with(Shape::Round { d: mm(*d) })).collect()
        }
        (Domain::Duct, Shape::Rect { h, .. }) => {
            widths(h).into_iter().map(|w| with(Shape::Rect { w, h })).collect()
        }
        (Domain::Duct, Shape::Oval { h, .. }) => {
            widths(h).into_iter().filter(|w| *w + 1e-9 >= h).map(|w| with(Shape::Oval { w, h })).collect()
        }
        _ => vec![],
    }
}

/// The run keeps the limit at `flow` (air m3/h, water l/s).
fn keeps(s: &RunSpec, flow: f64, limit: MepLimit) -> bool {
    let inner = s.section.inner();
    let area = inner.area();
    if s.section.domain == Domain::Pipe {
        return matches!(limit, MepLimit::Speed(v) if flow / 1000.0 / area <= v + 1e-9);
    }
    let speed = duct_sizing::velocity(flow, area);
    match limit {
        MepLimit::Speed(v) => speed <= v + 1e-9,
        MepLimit::Friction(f) => {
            let (w, h) = inner.wh();
            let dh = 2.0 * w * h / (w + h);
            speed <= AIR_MAX + 1e-9 && duct_sizing::friction(flow, dh, area) <= f + 1e-9
        }
    }
}

/// The run takes a connector of `port` m: a pipe by DN, a duct by its wider side.
fn takes_port(s: &RunSpec, port: f64) -> bool {
    match s.dn {
        Some(dn) => dn as f64 + 1.0 >= port * 1000.0,
        None => s.section.shape.wh().0 + 1e-3 >= port,
    }
}

impl Model {
    /// Runs of the system whose size should change, with the new size. A run without flow keeps
    /// its size. Refused when the flows are not known: a broken network, a loop, no source.
    pub fn mep_plan_sizes(&self, system: i64, limit: MepLimit) -> Result<Vec<MepSize>, Error> {
        let (value, range) = match limit {
            MepLimit::Speed(v) => (v, SPEED),
            MepLimit::Friction(f) => (f, FRICTION),
        };
        if !(value >= range.0 && value <= range.1) {
            return invalid(format!("the limit must be from {} to {}", range.0, range.1));
        }
        let ports = self.component_ports(None)?;
        let c = self.mep_check_with_ports(system, &ports)?;
        let air = match c.kind {
            SystemKind::SupplyAir | SystemKind::ReturnAir | SystemKind::ExhaustAir => true,
            SystemKind::ColdWater
            | SystemKind::HotWater
            | SystemKind::Heating
            | SystemKind::ChilledWater => false,
            k => return invalid(format!("a {} network is not sized by speed or friction", k.name())),
        };
        if !air && matches!(limit, MepLimit::Friction(_)) {
            return invalid("friction sizes air ducts only; give a speed for pipes");
        }
        if c.runs.is_empty() {
            return Ok(vec![]);
        }
        if let Some(why) = blocker(&c) {
            return invalid(format!("network {} cannot be sized: {why}", c.name));
        }
        let net = self.mep_network_with(Some(system), &ports)?;
        let sources = c.devices.iter().filter(|d| d.source && d.connected).count();
        let bare = net.nodes.iter().any(|n| n.arms.len() == 1 && n.port.is_none());
        if sources > 1 || (sources == 0 && !bare) {
            let why = if sources == 0 { "it has no source and no open end to feed it" } else { "several sources feed it" };
            return invalid(format!("network {} cannot be sized: {why}", c.name));
        }
        let mut port_of: HashMap<i64, f64> = HashMap::new();
        for n in &net.nodes {
            let Some((comp, name)) = &n.port else { continue };
            let Some(p) = ports.iter().find(|p| p.comp == *comp && p.name == *name) else { continue };
            for (run, _) in &n.arms {
                let m = port_of.entry(*run).or_insert(0.0);
                *m = m.max(p.size);
            }
        }
        let mut runs = vec![];
        for r in &c.runs {
            runs.push((r.run, self.mep_run(r.run)?));
        }
        let mut out = vec![];
        for r in c.runs.iter().filter(|r| r.flow > 0.0) {
            let s = self.mep_run(r.run)?;
            if super::reducer::connector_piece(r.run, &s, &ports, &runs) {
                continue;
            }
            let port = port_of.get(&r.run).copied().unwrap_or(0.0);
            let pick = candidates(&s).into_iter().find(|x| takes_port(x, port) && keeps(x, r.flow, limit));
            let Some(x) = pick else {
                return invalid(format!(
                    "run {} ({}): no listed size of its shape is big enough for its flow; change its shape, height or material, or split the flow",
                    r.run, r.size
                ));
            };
            if (x.section.shape, x.dn, x.material) == (s.section.shape, s.dn, s.material) {
                continue;
            }
            out.push(MepSize {
                run: r.run,
                shape: x.section.shape,
                wall: x.section.wall,
                material: x.material,
                dn: x.dn,
                from: r.size.clone(),
                to: x.size_label(),
            });
        }
        Ok(out)
    }

    /// Gives the runs of one system their sizes: one undo step, and nothing at all when the
    /// network would get a new error.
    pub fn mep_apply_sizes(&mut self, system: i64, sizes: &[MepSize]) -> Result<(), Error> {
        if sizes.is_empty() {
            return Ok(());
        }
        let ok = self.net_builds(system);
        let before = self.mep_check(system)?.errors();
        self.mep_group("mep_run_edit", |m| {
            for z in sizes {
                let mut s = m.mep_run(z.run)?;
                if s.system != system {
                    return invalid(format!("run {} is not in system {system}", z.run));
                }
                s.section.shape = z.shape;
                s.section.wall = z.wall;
                s.material = z.material;
                s.dn = z.dn;
                m.update_mep_run(z.run, &s).map_err(|e| {
                    Error::Invalid(format!(
                        "run {} cannot go from {} to {} ({e}); nothing was changed: give its straights more length, or use a limit that asks for a smaller size",
                        z.run, z.from, z.to
                    ))
                })?;
            }
            m.mep_valid(system, ok)?;
            if m.mep_check(system)?.errors() > before {
                return invalid("the new sizes would break the network");
            }
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "resize_tests.rs"]
mod tests;
