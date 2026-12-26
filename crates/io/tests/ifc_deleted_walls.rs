// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A wall deleted here takes what stands on it along: the same file again is no conflict.

use ddc_io::ifc::{export_ifc, import_ifc};
use ddc_model::{CompHost, CompSpec, LayerSpec, Model, OpeningSpec, WallSpec};

const NICHE: &str = r#"{"name":"Cabinet","category":"equipment","host":"wall","unit":"mm","types":[{"name":"Std","values":{}}],
    "forms":[{"name":"Door","extrude":{"rect":[-300,0,300,20]},"z":[500,1300],"material":"Steel"}]}"#;

/// Two walls, the first with a window or a wall-hosted component.
fn file(window: bool) -> String {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let wall = |y: f64| WallSpec { a: (0.0, y), b: (8.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let host = m.add_wall(&wall(0.0)).unwrap();
    m.add_wall(&wall(5.0)).unwrap();
    if window {
        m.add_opening(host, &OpeningSpec { along: 3.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() }).unwrap();
    } else {
        let p = ddc_model::family_compose::prepare_text(NICHE);
        assert!(p.ok(), "{}", p.problems_text());
        let family = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
        let ctype = m.comp_types(family).unwrap()[0].0;
        let (at, host) = ((5.0, 0.1, 0.0), CompHost::Wall(host));
        m.add_component(&CompSpec { level, ctype, at, rotation: 0.0, mirror: false, tilt: None, host, values: vec![] }).unwrap();
    }
    export_ifc(&m).unwrap()
}

fn count(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn deleted_wall_stays_deleted(window: bool, table: &str, col: &str) {
    let t = file(window);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, t.as_bytes()).unwrap();
    let host: i64 = m.sql().query_row(&format!("SELECT {col} FROM {table}"), [], |r| r.get(0)).unwrap();
    m.delete_wall(host).unwrap();
    for round in 0..2 {
        let r = import_ifc(&mut m, t.as_bytes()).unwrap();
        assert_eq!((count(&m, "wall"), count(&m, table)), (1, 0), "import {round}");
        assert_eq!((r.conflicts, count(&m, "src_conflict")), (0, 0), "import {round}");
    }
}

#[test]
fn a_deleted_wall_with_a_window_is_no_conflict() {
    deleted_wall_stays_deleted(true, "opening", "wall");
}

#[test]
fn a_deleted_wall_with_a_component_is_no_conflict() {
    deleted_wall_stays_deleted(false, "comp", "host_wall");
}
