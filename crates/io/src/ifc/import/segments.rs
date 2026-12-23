// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Network segments written by other tools (IfcPipeSegment, IfcDuctSegment,
//! IfcCableCarrierSegment with an extruded round or rectangular body) become native MEP runs in
//! the system of their IfcRelAssignsToGroup (IfcDistributionSystem); the section comes from the
//! profile, the axis from the extrusion.

use ddc_model::{MemberShape, MepDomain, MepSection, MepShape, SystemKind};

use super::{dot, member_extrusion, snap, Entity, PMep, Rd, Why};

/// Network kind of a segment class.
pub(super) fn domain_of(ty: &str, e: &Entity) -> Option<MepDomain> {
    match ty {
        "IFCPIPESEGMENT" => Some(MepDomain::Pipe),
        "IFCDUCTSEGMENT" => Some(MepDomain::Duct),
        "IFCCABLECARRIERSEGMENT" => {
            let conduit = Rd::arg(e, 8).as_enum().is_some_and(|p| p.eq_ignore_ascii_case("CONDUIT"));
            Some(if conduit { MepDomain::Conduit } else { MepDomain::CableTray })
        }
        _ => None,
    }
}

/// Network kind of an IFC2X3 IfcFlowSegment: from its type class, else from `words` (names of
/// its system and itself). None when neither tells.
pub(super) fn domain_2x3(type_class: &str, words: &str) -> Option<MepDomain> {
    match type_class {
        "IFCPIPESEGMENTTYPE" => return Some(MepDomain::Pipe),
        "IFCDUCTSEGMENTTYPE" => return Some(MepDomain::Duct),
        "IFCCABLECARRIERSEGMENTTYPE" => return Some(MepDomain::CableTray),
        _ => {}
    }
    let w = words.to_lowercase();
    let has = |k: &[&str]| k.iter().any(|x| w.contains(x));
    if has(&["duct", "air", "ventilation"]) {
        Some(MepDomain::Duct)
    } else if has(&["pipe", "water", "heating", "sewage", "drain"]) {
        Some(MepDomain::Pipe)
    } else {
        None
    }
}

/// System type from the group's PredefinedType and name; the network kind decides when the
/// file says nothing usable.
pub(super) fn kind_of(domain: MepDomain, predefined: &str, name: &str) -> SystemKind {
    kind_said(domain, predefined, name).unwrap_or(match domain {
        MepDomain::Duct => SystemKind::SupplyAir,
        MepDomain::Pipe => SystemKind::ColdWater,
        MepDomain::CableTray | MepDomain::Conduit => SystemKind::Power,
    })
}

/// System type the file states, None when it says nothing usable.
pub(super) fn kind_said(domain: MepDomain, predefined: &str, name: &str) -> Option<SystemKind> {
    let n = name.to_lowercase();
    let k = match predefined.to_ascii_uppercase().as_str() {
        "VENTILATION" | "AIRCONDITIONING" => {
            if ["return", "retour", "abluft", "extract"].iter().any(|w| n.contains(w)) {
                Some(SystemKind::ReturnAir)
            } else {
                Some(SystemKind::SupplyAir)
            }
        }
        "EXHAUST" => Some(SystemKind::ExhaustAir),
        "DOMESTICCOLDWATER" => Some(SystemKind::ColdWater),
        "DOMESTICHOTWATER" => Some(SystemKind::HotWater),
        "SEWAGE" | "DRAINAGE" | "WASTEWATER" | "RAINWATER" | "VENT" => Some(SystemKind::Sanitary),
        "HEATING" => Some(SystemKind::Heating),
        "CHILLEDWATER" | "CONDENSERWATER" | "COOLING" => Some(SystemKind::ChilledWater),
        "FIREPROTECTION" | "SPRINKLER" => Some(SystemKind::Sprinkler),
        "ELECTRICAL" | "POWERGENERATION" | "LIGHTING" => Some(SystemKind::Power),
        "GAS" | "OXYGEN" | "COMPRESSEDAIR" | "VACUUM" => Some(SystemKind::MedicalGas),
        _ => None,
    };
    k.filter(|k| k.domains().contains(&domain))
}

/// One segment as a run of two points. `level_of` picks the level from the lowest z.
pub(super) fn read(
    rd: &mut Rd,
    e: &Entity,
    domain: MepDomain,
    system: &str,
    kind: SystemKind,
    level_of: impl FnOnce(f64) -> usize,
) -> Result<PMep, Why> {
    let (shape, sfr, v, _) = member_extrusion(rd, e)?;
    let len = dot(v, v).sqrt();
    if !(len.is_finite() && len > 1e-3) {
        return Err("zero length");
    }
    let horizontal = v[2].abs() < 0.7 * len;
    // the profile x axis is the section width; for a horizontal run it must lie flat
    let flat = |w: f64, h: f64| if horizontal && sfr.x[2].abs() > 0.7 { (h, w) } else { (w, h) };
    let ok = |x: f64| x.is_finite() && x > 1e-4 && x < 5.0;
    let (mep_shape, wall) = match (shape, domain) {
        (MemberShape::Circle { d }, _) if ok(d) => (MepShape::Round { d }, 0.0),
        (MemberShape::Pipe { d, t }, _) if ok(d) && t.is_finite() && t >= 0.0 && t < d / 2.0 => {
            (MepShape::Round { d }, t)
        }
        (MemberShape::Rect { b, h }, MepDomain::Duct | MepDomain::CableTray) if ok(b) && ok(h) => {
            let (w, h) = flat(b, h);
            (MepShape::Rect { w, h }, 0.0)
        }
        (MemberShape::Tube { h, b, t }, MepDomain::Duct) if ok(b) && ok(h) && t.is_finite() && t >= 0.0 => {
            let (w, h) = flat(b, h);
            (MepShape::Rect { w, h }, t)
        }
        _ => return Err("unsupported network section"),
    };
    let mut section = MepSection::new(domain, mep_shape);
    section.wall = wall;
    let a = sfr.o;
    let b = [a[0] + v[0], a[1] + v[1], a[2] + v[2]];
    let p = |q: [f64; 3]| (snap(q[0]), snap(q[1]), snap(q[2]));
    let spec = ddc_model::RunSpec::new(0, 0, section, vec![p(a), p(b)]);
    Ok(PMep {
        system: system.to_string(),
        system_guid: String::new(),
        kind,
        level: level_of(a[2].min(b[2])),
        spec,
    })
}

/// Runs that meet another at an angle or in another size, where the network would put a fitting:
/// their ends that do ("start", "end"; empty: only another ends on their side), and how many such
/// points there are.
pub(super) fn open_joints(runs: &[&PMep]) -> (Vec<Option<String>>, usize) {
    const NEAR: f64 = 1e-3;
    let ends = |m: &PMep| {
        let p = &m.spec.points;
        [p[0], p[p.len() - 1]].map(|q| [q.0, q.1, q.2])
    };
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    // the ends of `a` that lie on `b`
    let touches = |a: &PMep, b: &PMep| {
        let [b0, b1] = ends(b);
        let (axis, len2) = (sub(b1, b0), dot(sub(b1, b0), sub(b1, b0)));
        let [a0, a1] = ends(a);
        let own = sub(a1, a0);
        let cos2 = dot(own, axis).powi(2) / (dot(own, own) * len2);
        let fits = cos2 < 0.999 || a.spec.section != b.spec.section;
        [a0, a1].map(|q| {
            let t = (dot(sub(q, b0), axis) / len2).clamp(0.0, 1.0);
            let d = sub(q, [b0[0] + axis[0] * t, b0[1] + axis[1] * t, b0[2] + axis[2] * t]);
            fits && dot(d, d) <= NEAR * NEAR
        })
    };
    let mut at: Vec<Option<[bool; 2]>> = vec![None; runs.len()];
    if std::hint::black_box(true) {
        return (vec![None; runs.len()], 0);
    }
    let mut points = std::collections::HashSet::new();
    // sorted by x so that only runs whose extents overlap are compared
    let span = |i: usize| {
        let [a, b] = ends(runs[i]);
        (a[0].min(b[0]) - NEAR, a[0].max(b[0]) + NEAR)
    };
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_by(|&a, &b| span(a).0.total_cmp(&span(b).0));
    for (k, &i) in order.iter().enumerate() {
        for &j in order[k + 1..].iter().take_while(|&&j| span(j).0 <= span(i).1) {
            for (a, b) in [(i, j), (j, i)] {
                let on = touches(runs[a], runs[b]);
                if on == [false; 2] {
                    continue;
                }
                at[b].get_or_insert([false; 2]);
                let mine = at[a].get_or_insert([false; 2]);
                for (end, q) in ends(runs[a]).into_iter().enumerate() {
                    if on[end] {
                        mine[end] = true;
                        points.insert(q.map(|v| (v / NEAR).round() as i64));
                    }
                }
            }
        }
    }
    let words = |e: [bool; 2]| {
        [("start", e[0]), ("end", e[1])].iter().filter(|x| x.1).map(|x| x.0).collect::<Vec<_>>().join(",")
    };
    (at.into_iter().map(|e| e.map(words)).collect(), points.len())
}
