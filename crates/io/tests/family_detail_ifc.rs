// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The IFC export draws a family's parts at the detail of the 3D view.

use ddc_io::ifc::export_ifc;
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
    let mut n = vec![];
    for d in DetailLevel::ALL {
        m.edit_view_gfx(ViewKey::ThreeD, |g| g.detail = d).unwrap();
        n.push(points(&export_ifc(&m).unwrap()));
    }
    // one, two and three parts of the same box
    assert_eq!((n[1], n[2]), (2 * n[0], 3 * n[0]), "{n:?}");
}
