// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The IFC export draws a family's parts at the detail of the 3D view.

use ddc_io::ifc::{export_ifc, export_ifc_with, IfcOptions};
use ddc_model::{CompSpec, DetailLevel, Model, ViewKey};

const LODBOX: &str = "family LodBox\ncategory generic\nhost none\nparam W length type 1m\n\
extrude Block rect(0, 0, W, W) z(0, 1m) show(coarse)\n\
extrude FrameA rect(0, 0, W, 100mm) z(0, 1m) show(medium, fine)\n\
extrude FrameB rect(0, 900mm, W, W) z(0, 1m) show(medium, fine)\n\
extrude Glass rect(0, 400mm, W, 500mm) z(0, 1m) show(fine)\n\
type \"A\" W=1m\n";

/// Points of the exported component mesh.
fn points(ifc: &str) -> usize {
    let line = ifc
        .lines()
        .find(|l| l.contains("IFCCARTESIANPOINTLIST3D"))
        .expect("a mesh");
    line.matches("),(").count() + 1
}

#[test]
fn ifc_export_follows_the_detail_of_the_3d_view() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let f = m.load_family_def(LODBOX, false).unwrap().family;
    let t = m.comp_type_id(f, "A").unwrap().unwrap();
    m.add_component(&CompSpec::at(level, t, 0.0, 0.0)).unwrap();
    let tess = IfcOptions { tessellate: true, ..Default::default() };
    let (mut n, mut solids, mut deep) = (vec![], vec![], vec![]);
    for d in DetailLevel::ALL {
        m.edit_view_gfx(ViewKey::ThreeD, |g| g.detail = d).unwrap();
        let t = export_ifc(&m).unwrap();
        solids.push(t.matches("=IFCEXTRUDEDAREASOLID(").count());
        // only the glass pane (400 to 500 mm) has outline points at y 0.4 m or 0.5 m
        deep.push(
            t.lines()
                .filter_map(|l| l.split_once("=IFCCARTESIANPOINT((").map(|x| x.1.trim_end_matches("));").to_string()))
                .filter(|p| {
                    let v: Vec<f64> = p.split(',').filter_map(|x| x.parse().ok()).collect();
                    v.len() == 2 && ((v[1] - 0.4).abs() < 1e-6 || (v[1] - 0.5).abs() < 1e-6)
                })
                .count(),
        );
        n.push(points(&export_ifc_with(&m, &tess).unwrap().0));
    }
    // exact: one, two and three parts; a part hidden at a level is not in the file
    assert_eq!(solids, [1, 2, 3], "exact parts per level");
    assert_eq!((deep[0], deep[1]), (0, 0), "the glass only at fine: {deep:?}");
    assert!(deep[2] > 0, "the glass at fine");
    // triangles: one, two and three parts of the same box
    assert_eq!((n[1], n[2]), (2 * n[0], 3 * n[0]), "{n:?}");
}
