// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::nurbs::{self, Curve};
use ddc_geom::sweep::{library, SweepKind};
use ddc_geom::v3;
use ddc_model::{
    FreeformSpec, LayerSpec, Model, RoofKind, RoofSpec, ShaftSpec, ShellKind, ShellLayer, ShellSide, SkylightSpec, SweepHost, SweepSpec,
};

use super::*;

fn house() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let st = m.add_slab_type("roof", &[LayerSpec { material: "deck".into(), thickness: 0.2 }]).unwrap();
    let roof = m
        .add_roof(&RoofSpec {
            level: l1,
            slab_type: st,
            offset: 3.0,
            overhang: 0.5,
            fascia: 0.0,
            kind: RoofKind::Footprint { ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)], slopes: vec![Some(30.0); 4], mansard: None },
        })
        .unwrap();
    let gutter = library().into_iter().find(|p| p.1 == SweepKind::Gutter).unwrap().0;
    m.add_sweep(&SweepSpec {
        kind: SweepKind::Gutter,
        profile: gutter.into(),
        host: SweepHost::Roof { roof, rakes: false },
        side: -1,
        z: 0.0,
        dx: 0.0,
        dy: 0.0,
        material: None,
    })
    .unwrap();
    m.add_soffit(roof, 0.0, 0.05, None).unwrap();
    m.add_shaft(&ShaftSpec { level: l1, top_level: l2, base_offset: 0.0, top_offset: 0.0, ring: vec![(1.0, 1.0), (3.0, 1.0), (3.0, 2.0), (1.0, 2.0)] }).unwrap();
    let line = Curve::polyline(&[v3(2.0, 0.0, 0.0), v3(2.0, 0.0, 3.0)]).unwrap();
    let surface = nurbs::revolve(&line, v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), std::f64::consts::PI).unwrap();
    let host = m
        .add_freeform(&FreeformSpec {
            level: l1,
            name: "Canopy".into(),
            material: "Glulam".into(),
            surface,
            thickness: 0.12,
            side: ShellSide::Normal,
            trim: Default::default(),
            origin: "revolve".into(),
        })
        .unwrap();
    let layers = vec![ShellLayer { name: "Concrete".into(), material: "Concrete".into(), thickness: 0.1 }];
    let s = m.shell_on_host(host, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Dome skin").unwrap();
    m.add_shell_elem(&s).unwrap();
    m.add_skylight(&SkylightSpec { roof, center: (5.0, 1.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
    m
}

#[test]
fn sweeps_soffits_shafts_shells_and_freeforms_reach_the_erp_with_quantities_and_boxes() {
    let mut m = house();
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    for etype in ["Gutter", "Soffit", "Shaft", "ShellElement", "Freeform", "Skylight"] {
        let rows: Vec<_> = c.rows.iter().filter(|r| r.element_type == etype).collect();
        assert_eq!(rows.len(), 1, "{etype}: {:?}", c.rows.iter().map(|r| &r.element_type).collect::<Vec<_>>());
        let r = rows[0];
        assert!(r.length_m.or(r.area_m2).unwrap_or(0.0) > 0.0, "{etype} has a quantity: {r:?}");
        assert_ne!(r.geometry_hash, GEOMETRY_NONE, "{etype} has a box");
        assert!(r.bbox[3] > r.bbox[0] || r.bbox[5] > r.bbox[2], "{etype} box {:?}", r.bbox);
    }
    let shaft = c.rows.iter().find(|r| r.element_type == "Shaft").unwrap();
    assert!((shaft.area_m2.unwrap() - 2.0).abs() < 1e-9);
    assert!((shaft.volume_m3.unwrap() - 6.0).abs() < 1e-9 && (shaft.length_m.unwrap() - 3.0).abs() < 1e-9);
    assert!(c.rows.iter().find(|r| r.element_type == "Freeform").unwrap().volume_m3.unwrap() > 0.0);
    assert!(c.rows.iter().find(|r| r.element_type == "ShellElement").unwrap().volume_m3.unwrap() > 0.0);
    // the roof host has no mesh in this test (empty GeoMap); only the rows added here must carry a box
    let new_keys: Vec<&str> = c.rows.iter().filter(|r| ["Gutter", "Soffit", "Shaft", "ShellElement", "Freeform", "Skylight"].contains(&r.element_type.as_str())).map(|r| r.key.as_str()).collect();
    let boxless: Vec<_> = c.notes.iter().filter(|n| n.field == "bbox" && new_keys.contains(&n.key.as_str())).collect();
    assert!(boxless.is_empty(), "{boxless:?}");
}

#[test]
fn trusses_beam_systems_and_grid_shells_carry_a_box_too() {
    use ddc_geom::host::{Axes, Host};
    use ddc_model::{BeamLayout, BeamSystemSpec, GridKind, GridPattern, GridShellSpec, GridSupports, Just, TrussChord, TrussSpec, TrussWeb};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let ct = m.add_catalog_member_type("SHS 200x200x10").unwrap();
    m.add_truss(&TrussSpec { level: lv, web: TrussWeb::Warren, chord: TrussChord::Flat, a: (0.0, 0.0, 6.0), b: (12.0, 0.0, 6.0), height: 1.5, heel: 0.0, panels: 6, chord_type: ct, web_type: ct })
        .unwrap();
    m.add_beam_system(&BeamSystemSpec {
        level: lv,
        member_type: ct,
        ring: vec![(0.0, 5.0), (6.0, 5.0), (6.0, 9.0), (0.0, 9.0)],
        holes: vec![],
        start_edge: None,
        z: 3.0,
        angle: std::f64::consts::FRAC_PI_2,
        spacing: 1.5,
        layout: BeamLayout::FixedStart,
        end_gap: 0.01,
        zjust: Just::Pos,
    })
    .unwrap();
    m.add_gridshell(&GridShellSpec {
        level: lv,
        kind: GridKind::Diagrid,
        host: Host::Plane { ax: Axes::world(), w: 9.0, h: 6.0 },
        pattern: GridPattern::Quad,
        nu: 3,
        nv: 2,
        supports: GridSupports::Edges,
        member_type: ct,
        edge_type: None,
        node_d: 0.3,
    })
    .unwrap();
    let c = collect(&mut m, &GeoMap::new()).unwrap();
    for etype in ["Truss", "BeamSystem", "GridShell"] {
        let r = c.rows.iter().find(|r| r.element_type == etype).unwrap();
        assert_ne!(r.geometry_hash, GEOMETRY_NONE, "{etype}");
        assert!(r.bbox[3] > r.bbox[0], "{etype} {:?}", r.bbox);
    }
    // glb box is Y-up: the truss spans 12 m in x and rises to 6 + 1.5 m
    let t = c.rows.iter().find(|r| r.element_type == "Truss").unwrap();
    assert!((t.bbox[3] - t.bbox[0] - 12.0).abs() < 1e-9 && (t.bbox[4] - 7.5).abs() < 1e-9, "{:?}", t.bbox);
    assert!(!c.notes.iter().any(|n| n.field == "bbox"), "{:?}", c.notes);
}
