// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::host::{Axes, Host};
use ddc_model::{
    BeamLayout, BeamSystemSpec, GridKind, GridPattern, GridShellSpec, GridSupports, Just, Model, TrussChord, TrussSpec, TrussWeb,
};

use super::*;

fn stored(m: &Model, kind: &str, f: &str) -> f64 {
    m.sql()
        .query_row(&format!("SELECT total({f}) FROM struct_qty WHERE kind=?1"), [kind], |r| r.get::<_, f64>(0))
        .unwrap()
}

#[test]
fn trusses_beam_systems_and_grid_shells_reach_the_erp_with_their_quantities() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let ct = m.add_catalog_member_type("SHS 200x200x10").unwrap();
    m.add_truss(&TrussSpec {
        level: lv,
        web: TrussWeb::Warren,
        chord: TrussChord::Flat,
        a: (0.0, 0.0, 6.0),
        b: (12.0, 0.0, 6.0),
        height: 1.5,
        heel: 0.0,
        panels: 6,
        chord_type: ct,
        web_type: ct,
    })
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
    for (etype, kind) in [("Truss", "truss"), ("BeamSystem", "beam_system"), ("GridShell", "gridshell")] {
        let rows: Vec<_> = c.rows.iter().filter(|r| r.element_type == etype).collect();
        assert_eq!(rows.len(), 1, "{etype} rows: {:?}", c.rows.iter().map(|r| &r.element_type).collect::<Vec<_>>());
        let r = rows[0];
        assert_eq!(r.ifc_class, "IfcElementAssembly");
        assert_eq!(r.discipline, "structure");
        assert_eq!(r.storey.as_deref(), Some("L1"));
        assert!(r.length_m.unwrap() > 1.0, "{etype} length {:?}", r.length_m);
        assert!((r.length_m.unwrap() - stored(&m, kind, "length")).abs() < 1e-9);
        assert!((r.volume_m3.unwrap() - stored(&m, kind, "volume")).abs() < 1e-9);
        assert!(r.volume_m3.unwrap() > 0.0);
    }
}
