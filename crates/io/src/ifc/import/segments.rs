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
