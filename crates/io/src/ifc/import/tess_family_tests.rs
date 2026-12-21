// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family bodies leave as exact swept solids (extrusions with hollow and curved outlines,
//! revolutions, swept disks, fixed-reference sweeps), a rounded loft as triangles; read back
//! by the importer each body keeps its volume within 0.5 %.

use super::Rd;
use crate::ifc::{export_ifc_with, validate_ifc, IfcOptions};
use ddc_model::{CompSpec, Model};

/// (name, body line); each becomes a family of its own.
const BODIES: &[(&str, &str)] = &[
    ("Tube", "extrude T ring(0, 0, 50mm * S, 40mm * S) z(0, 1m)"),
    ("Box", "extrude B frame(-0.2m * S, -0.1m, 0.2m * S, 0.1m, 10mm) z(0, 1m) dir(x)"),
    ("Rod", "extrude C circle(0, 0, 0.1m * S) z(0, 0.5m) dir(y)"),
    ("Bowl", "revolve W poly(0,0, 150mm * S,0, 150mm * S,20mm, 0,20mm) axis(0, 0)"),
    ("Pipe", "sweep P circle(0, 0, 20mm * S) path(0, 0, 0, 1m, 0, 0, 1m, 1m, 0) round(200mm)"),
    ("Hose", "sweep H ring(0, 0, 30mm * S, 25mm * S) path(0, 0, 0, 1m, 0, 0, 1m, 1m, 0.5m) round(250mm)"),
    ("Rail", "sweep R rect(-25mm * S, 0, 25mm * S, 50mm) path(0, 0, 0, 1m, 0, 0, 1m, 1m, 0) round(300mm)"),
    ("Pad", "loft S rect(0, 0, 1m * S, 1m) rect(0, 0, 1m * S, 1m) z(0, 1m) round(9mm)"),
    ("Lamp", "extrude P circle(0, 0, 20mm * S) z(0, 1m)\nloft H rect(-0.2m, -0.2m, 0.2m * S, 0.2m) rect(-0.2m, -0.2m, 0.2m * S, 0.2m) z(1m, 1.2m) round(10mm)"),
];

fn family(name: &str, body: &str, k: f64) -> String {
    format!("family {name}\ncategory generic\nhost none\nparam S number type {k}\ntype \"Default\" S={k}\n{body}\n")
}

/// Model with `n` families (bodies of `BODIES` at growing sizes), one instance each, and
/// the volume each built body has.
fn model(n: usize) -> (Model, Vec<f64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let mut vols = vec![];
    for i in 0..n {
        let (name, body) = BODIES[i % BODIES.len()];
        let k = 1.0 + (i / BODIES.len()) as f64 * 0.25;
        let fam = m.load_family(&family(&format!("{name}{i}"), body, k)).unwrap();
        let ct = m.comp_types(fam).unwrap()[0].0;
        let c = m.add_component(&CompSpec::at(l, ct, 3.0 * i as f64, 0.0)).unwrap();
        let lod = m.view_lod(ddc_model::ViewKey::ThreeD).unwrap_or(ddc_model::Lod::Medium);
        vols.push(m.component_built(c, lod).unwrap().2.volume);
    }
    (m, vols)
}

fn refs(s: &str) -> Vec<u32> {
    s.split('#').skip(1).filter_map(|x| x.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
}

/// Items of every representation map, in the order written.
fn maps(t: &str) -> Vec<Vec<u32>> {
    let line = |id: u32| t.lines().find(|x| x.starts_with(&format!("#{id}="))).unwrap();
    t.lines()
        .filter(|x| x.contains("=IFCREPRESENTATIONMAP("))
        .map(|x| {
            let rep = refs(x.split_once('=').unwrap().1)[1];
            let body = line(rep);
            refs(&body[body.rfind('(').unwrap()..])
        })
        .collect()
}

fn volume(t: &str, items: &[u32]) -> f64 {
    let f = crate::ifc::reader::StepFile::parse(t.as_bytes()).unwrap();
    let mut rd = Rd { f: &f, scale: 1.0, angle: 1.0, frames: Default::default(), maps: Default::default(), fine: Default::default() };
    let mut approx = vec![];
    items
        .iter()
        .map(|i| {
            let m = rd.item_mesh(*i, 0, &mut approx).unwrap();
            m.t.iter()
                .map(|t| {
                    let [p, q, r] = t.map(|i| m.p[i as usize]);
                    super::dot(p, super::cross(q, r)) / 6.0
                })
                .sum::<f64>()
        })
        .sum()
}

fn count(t: &str, e: &str) -> usize {
    t.matches(&format!("={e}(")).count()
}

#[test]
fn family_bodies_leave_as_exact_solids_and_come_back_with_their_volume() {
    let (m, vols) = model(BODIES.len());
    let t = export_ifc_with(&m, &IfcOptions::default()).unwrap().0;
    let rep = validate_ifc(t.as_bytes());
    assert!(rep.is_clean(), "{}", rep.brief(12));
    for e in [
        "IFCEXTRUDEDAREASOLID",
        "IFCARBITRARYPROFILEDEFWITHVOIDS",
        "IFCCIRCLEPROFILEDEF",
        "IFCREVOLVEDAREASOLID",
        "IFCSWEPTDISKSOLID",
        "IFCFIXEDREFERENCESWEPTAREASOLID",
    ] {
        assert!(count(&t, e) > 0, "no {e}");
    }
    // the rounded loft alone has no exact form: triangles; beside an exact pole it joins
    // the pole as a faceted brep in one solid model
    assert_eq!(count(&t, "IFCTRIANGULATEDFACESET"), 1);
    assert_eq!(count(&t, "IFCFACETEDBREP"), 1);
    assert!(t.contains("'Body','SolidModel'"), "mixed body is a solid model");
    let items = maps(&t);
    assert_eq!(items.len(), vols.len());
    for ((name, _), (it, v)) in BODIES.iter().zip(items.iter().zip(&vols)) {
        let back = volume(&t, it);
        assert!((back - v).abs() <= 0.005 * v, "{name}: {back} read back, {v} built");
    }
}

#[test]
fn exact_family_bodies_make_a_lighter_file() {
    let (m, vols) = model(50);
    let exact = export_ifc_with(&m, &IfcOptions::default()).unwrap().0;
    let tess = export_ifc_with(&m, &IfcOptions { tessellate: true, ..Default::default() }).unwrap().0;
    eprintln!("50 families: {} bytes as triangles, {} bytes exact", tess.len(), exact.len());
    assert!(exact.len() * 5 < tess.len() * 4, "{} exact, {} triangles", exact.len(), tess.len());
    // exact geometry off: every family body is triangles, as IFC2X3 needs
    assert_eq!(count(&tess, "IFCSWEPTDISKSOLID") + count(&tess, "IFCREVOLVEDAREASOLID"), 0);
    let items = maps(&exact);
    assert_eq!(items.len(), vols.len());
    for (i, (it, v)) in items.iter().zip(&vols).enumerate() {
        let back = volume(&exact, it);
        assert!((back - v).abs() <= 0.005 * v, "family {i}: {back} read back, {v} built");
    }
}
