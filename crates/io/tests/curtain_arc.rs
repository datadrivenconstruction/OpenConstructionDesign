// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A curtain wall on an arc keeps its curve in IFC and in the mesh exports (DXF).

use ddc_io::ifc::{export_ifc_with_warnings, import_ifc};
use ddc_io::mesh_dxf::{write_string, DxfOptions};
use ddc_io::meshx::{MeshSet, Units};
use ddc_model::{CurtainSpec, GridLines, Model, MullionSection};

/// 8 m chord along x; the arc stands 8 / 2 * 0.4 = 1.6 m off it.
fn arc() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let sec = MullionSection::Rect { w: 0.05, d: 0.1 };
    let id = m
        .add_curtain_wall(&CurtainSpec {
            level,
            name: "CW".into(),
            a: (0.0, 0.0),
            b: (8.0, 0.0),
            bulge: 0.4,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.0),
            v: GridLines::Spacing(1.5),
            interior: sec,
            border: sec,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    (m, id)
}

#[test]
fn ifc_gives_the_arc_back() {
    let (m, id) = arc();
    let (t, warns) = export_ifc_with_warnings(&m).unwrap();
    assert!(warns.is_empty(), "{warns:?}");
    assert_eq!(t.matches("=IFCCURTAINWALL(").count(), 1);
    assert_eq!(t.matches("=IFCCIRCLE(").count(), 1, "the axis is an arc");
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!(rep.curtain_walls, 1, "{rep:?}");
    let y = back.curtain_walls().unwrap()[0];
    let (p, q) = (m.curtain_layout(id).unwrap(), back.curtain_layout(y).unwrap());
    assert!((p.spec.bulge - q.spec.bulge).abs() < 1e-6, "{} {}", p.spec.bulge, q.spec.bulge);
    assert_eq!(p.panels.len(), q.panels.len());
    assert!((p.quantities().glass_area - q.quantities().glass_area).abs() < 1e-6);
}

#[test]
fn dxf_faces_follow_the_arc() {
    let (m, _) = arc();
    let (set, _) = MeshSet::from_model(&m).unwrap();
    let (text, st) = write_string(&set, &DxfOptions::standard(&set, &[("L1".into(), 0.0)], Units::Metres)).unwrap();
    assert!(st.faces > 0 && st.lines > 0, "{st:?}");
    // corner y of every 3D face: group codes 20 to 23 after a 3DFACE
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let (mut face, mut off) = (false, 0f64);
    for p in lines.chunks_exact(2) {
        match p[0] {
            "0" => face = p[1] == "3DFACE",
            "20" | "21" | "22" | "23" if face => off = off.max(p[1].parse::<f64>().unwrap().abs()),
            _ => {}
        }
    }
    assert!((off - 1.6).abs() < 0.12, "the faces stand {off} m off the chord");
}
