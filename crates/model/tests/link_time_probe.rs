// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Time of deletions on a project with 250 000 source links; prints, asserts nothing about time.

use std::io::Write;
use std::time::Instant;

use ddc_model::{LayerSpec, Model, WallSpec};

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    // straight to the stream: the test harness keeps the print macros to itself
    writeln!(std::io::stderr(), "LINKTIME {what}: {:.2} ms", t.elapsed().as_secs_f64() * 1e3).unwrap();
    out
}

fn top(m: &Model, t: &str) -> i64 {
    m.sql().query_row(&format!("SELECT max(id) FROM {t}"), [], |r| r.get(0)).unwrap()
}

#[test]
fn deletions_with_250k_links() {
    let dir = std::env::temp_dir().join(format!("ddc-link-time-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.ddc");
    let mut m = Model::open(path.to_str().unwrap()).unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    m.sql()
        .execute_batch(&format!(
            "BEGIN;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<248000)
             INSERT INTO mesh(id,level,category,name,positions,indices) SELECT i, {level}, 'proxy', 'm'||i, x'', x'' FROM n;
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<2000)
             INSERT INTO wall(id,level,wtype,ax,ay,bx,\"by\",base_offset,height) SELECT i, {level}, {wall_type}, 0, i*5.0, 4, i*5.0, 0, 3 FROM n;
             INSERT INTO ext_ref(source,guid,kind,ref) SELECT 'ifc:probe', printf('w%021d', id), 'wall', id FROM wall;
             INSERT INTO ext_ref(source,guid,kind,ref) SELECT 'ifc:probe', printf('m%021d', id), 'mesh', id FROM mesh;
             COMMIT;"
        ))
        .unwrap();
    drop(m);
    for _ in 0..3 {
        timed("open", || Model::open(path.to_str().unwrap()).unwrap());
    }
    let mut m = Model::open(path.to_str().unwrap()).unwrap();
    let spec = |y: f64| WallSpec { a: (50.0, y), b: (54.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    timed("warm up", || m.delete_wall(1).unwrap());
    timed("draw a wall, no freed id", || m.add_wall(&spec(0.0)).unwrap());
    for i in 0..5 {
        timed("delete one mesh, middle", || m.delete_mesh(1000 + i).unwrap());
        let last = top(&m, "mesh");
        timed("delete one mesh, last", || m.delete_mesh(last).unwrap());
        timed("delete one wall, middle", || m.delete_wall(100 + i).unwrap());
        let last = top(&m, "wall");
        timed("delete one wall, last", || m.delete_wall(last).unwrap());
        timed("draw a wall under a freed id", || m.add_wall(&spec(10.0 + 5.0 * i as f64)).unwrap());
    }
    let ids: Vec<i64> = (2000..3000).collect();
    timed("delete 1000 meshes in one operation", || m.delete_meshes(&ids).unwrap());
    let ids: Vec<i64> = (200..1200).collect();
    timed("delete 1000 walls in one operation", || m.delete_walls(&ids).unwrap());
    timed("delete 200 meshes one by one", || (3000..3200).for_each(|i| m.delete_mesh(i).unwrap()));
    timed("delete 200 walls one by one", || (1200..1400).for_each(|i| m.delete_wall(i).unwrap()));
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}
