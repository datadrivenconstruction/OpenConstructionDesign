// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Queries over an imported model: every kind filters by its file properties and GlobalId,
//! an imported mesh has the file's quantities, and one query call can also show the hits.
use super::*;
use crate::ai::session::pure_exec::PureRun;
use crate::ai::view_tools::ViewCmd;
use crate::editor::Editor;
use serde_json::json;

const MESH_GID: &str = "0Qx7_mesh$Guid000000001";
const COL_GID: &str = "1Qx7_column$Guid0000002";
const FILL_GID: &str = "2Qx7_door$Guid000000003";
const HOLE_GID: &str = "3Qx7_hole$Guid000000004";

/// A mesh, a column and a door as an import leaves them; returns mesh, column and door ids.
fn imported() -> (Editor, i64, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let wall = ed
        .model
        .add_walls(&[ddc_model::WallSpec {
            a: (0.0, 4.0),
            b: (6.0, 4.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        }])
        .unwrap()[0];
    let hole = ddc_model::OpeningSpec {
        along: 1.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    let door = ed.model.add_opening(wall, &hole).unwrap();
    let shape = ddc_model::MemberShape::parse("rect 0.3 0.3").unwrap();
    let member = ed.model.add_member_type("C1", &shape, "concrete").unwrap();
    let col = ed
        .model
        .add_columns(&[ddc_model::ColumnSpec {
            level,
            top_level: None,
            member_type: member,
            structural: true,
            at: (1.0, 1.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        }])
        .unwrap()[0];
    let pts = [
        (0.0, 0.0, 0.0),
        (1.0, 0.0, 0.0),
        (0.0, 1.0, 0.0),
        (0.0, 0.0, 1.0),
    ];
    let mesh = ddc_geom::mesh::Mesh {
        positions: pts.iter().map(|p| ddc_geom::v3(p.0, p.1, p.2)).collect(),
        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        face_of: vec![0; 4],
    };
    let (positions, indices) = ddc_model::mesh_blobs(&mesh);
    let id = ed
        .model
        .batch_walls("test_import", |db| {
            db.execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'Pump','P-1',?2,?3)",
                (level, positions, indices),
            )?;
            let id = db.last_insert_rowid();
            for (kind, at) in [("mesh", id), ("col", col)] {
                db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,'Pset_Maker.Code','A7','')", (kind, at))?;
            }
            for (key, value) in [("IFC.QuantitySets", "Qto_ProxyQuantities"), ("Qto_ProxyQuantities.NetVolume", "0.75")] {
                db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('mesh',?1,?2,?3,'')", (id, key, value))?;
            }
            for (gid, kind, at) in
                [(MESH_GID, "mesh", id), (COL_GID, "col", col), (HOLE_GID, "opening", door), (FILL_GID, "opening_fill", door)]
            {
                db.execute("INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('a.ifc',?1,?2,?3)", (gid, kind, at))?;
            }
            Ok(id)
        })
        .unwrap();
    ed.reload().unwrap();
    (ed, id, col, door)
}

fn reply(o: &ToolOutcome) -> J {
    assert!(!o.is_error, "{}", o.text);
    serde_json::from_str(&o.text).unwrap_or_else(|e| panic!("{e}: {}", o.text))
}

fn first_column(v: &J) -> Vec<String> {
    let mut got: Vec<String> = v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap().to_string())
        .collect();
    got.sort();
    got
}

#[test]
fn imported_meshes_and_columns_filter_by_their_file_properties() {
    let (ed, mesh, col, _) = imported();
    let mut r = PureRun::of_editor(&ed, "big_props");
    let v = reply(&r.call("query_elements", &json!({"filter": "pset_maker.code=A7"})));
    assert_eq!(
        first_column(&v),
        [format!("column:{col}"), format!("imported:{mesh}")],
        "{v}"
    );
    let v = reply(&r.call(
        "query_elements",
        &json!({"filter": "volume=0.75", "fields": ["volume"]}),
    ));
    assert_eq!(
        first_column(&v),
        [format!("imported:{mesh}")],
        "the file's quantity: {v}"
    );
    assert_eq!(v["rows"][0][3], 0.75, "{v}");
}

#[test]
fn a_mesh_merged_earlier_states_no_quantities() {
    let (mut ed, mesh, ..) = imported();
    ed.model
        .set_prop(
            "mesh",
            mesh,
            "ddc.merged_from",
            Some((rusqlite::types::Value::Text("1,2".into()), "")),
        )
        .unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "big_merged");
    assert_eq!(
        reply(&r.call("query_elements", &json!({"filter": "volume=0.75"})))["total"],
        0
    );
}

#[test]
fn redo_of_a_reshape_takes_the_quantities_off_again() {
    let (mut ed, mesh, ..) = imported();
    let volumes = |ed: &Editor| {
        let mut r = PureRun::of_editor(ed, "big_redo");
        reply(&r.call("query_elements", &json!({"filter": "volume=0.75"})))["total"].clone()
    };
    let double =
        ddc_geom::mesh_ops::Affine::scale(ddc_geom::v3(0.0, 0.0, 0.0), ddc_geom::v3(2.0, 1.0, 1.0));
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m| {
        m.transform_meshes(&[mesh], &double)
    })))
    .unwrap();
    assert_eq!(volumes(&ed), 0);
    ed.undo();
    assert_eq!(volumes(&ed), 1);
    ed.redo();
    assert_eq!(volumes(&ed), 0);
}

#[test]
fn the_global_id_is_a_field_and_a_filter_of_query_page_and_get_element() {
    let (ed, mesh, col, door) = imported();
    let mut r = PureRun::of_editor(&ed, "big_gid");
    let v = reply(&r.call(
        "query_elements",
        &json!({"filter": format!("globalid={MESH_GID}"), "fields": ["globalid"]}),
    ));
    assert_eq!(v["total"], 1, "{v}");
    assert_eq!(
        (v["rows"][0][0].clone(), v["rows"][0][3].clone()),
        (json!(format!("imported:{mesh}")), json!(MESH_GID)),
        "{v}"
    );
    // a door answers to the GlobalId of the door, not of the hole it fills
    let v = reply(&r.call(
        "query_elements",
        &json!({"filter": format!("globalid={FILL_GID}")}),
    ));
    assert_eq!(first_column(&v), [format!("door:{door}")], "{v}");
    let v = reply(&r.call(
        "query_elements",
        &json!({"filter": "pset_maker.code=A7", "fields": ["globalid"], "limit": 1}),
    ));
    let next = v["next"].as_str().unwrap().to_string();
    let second = reply(&r.call("page", &json!({"set": v["set"], "cursor": next})));
    let mut both = [v["rows"][0][3].clone(), second["rows"][0][3].clone()]
        .map(|g| g.as_str().unwrap().to_string());
    both.sort();
    assert_eq!(both, [MESH_GID, COL_GID]);
    for (at, gid) in [
        (format!("imported:{mesh}"), MESH_GID),
        (format!("column:{col}"), COL_GID),
    ] {
        let v = reply(&r.call("get_element", &json!({"ref": at})));
        assert_eq!(v["globalid"], gid, "{v}");
    }
}

#[test]
fn a_query_can_show_and_color_its_hits_in_the_same_call() {
    let (ed, mesh, ..) = imported();
    let mut r = PureRun::of_editor(&ed, "big_show");
    let ask = |show: &str| json!({"filter": format!("globalid={MESH_GID}"), "show": show, "color": "type"});
    let v = reply(&r.call("query_elements", &ask("isolate")));
    assert_eq!(v["total"], 1, "{v}");
    assert_eq!(
        v["view"],
        json!({"shown": 1, "as": "isolate", "colored_by": "type"}),
        "{v}"
    );
    let sent = r.sent();
    let isolated = sent.iter().any(|m| {
        matches!(m, FromWorker::View(ViewCmd::Isolate { keys, hide: false }) if keys.len() == 1 && keys[0].id == mesh)
    });
    assert!(
        isolated
            && sent
                .iter()
                .any(|m| matches!(m, FromWorker::View(ViewCmd::Color(_))))
    );
    reply(&r.call("query_elements", &ask("highlight")));
    assert!(r
        .sent()
        .iter()
        .any(|m| matches!(m, FromWorker::View(ViewCmd::Show { .. }))));
    // a plain query leaves the screen alone
    let v = reply(&r.call("query_elements", &json!({"filter": "cat=door"})));
    assert!(v.get("view").is_none(), "{v}");
    assert!(!r.sent().iter().any(|m| matches!(m, FromWorker::View(_))));
}

#[test]
fn only_what_the_view_can_show_is_counted_and_a_level_change_is_named() {
    let (mut ed, ..) = imported();
    let grid = ddc_model::GridSpec {
        name: None,
        a: (0.0, 0.0),
        b: (0.0, 5.0),
        bulge: 0.0,
        base_level: None,
        top_level: None,
        bubble_start: true,
        bubble_end: true,
    };
    ed.model.add_grid(&grid).unwrap();
    let upper = ed.model.add_level("Upper", 3.0).unwrap();
    let wall_type = ed.types[0].id;
    let wall = ddc_model::WallSpec {
        a: (0.0, 8.0),
        b: (4.0, 8.0),
        level: upper,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    };
    ed.model.add_walls(&[wall]).unwrap();
    ed.reload().unwrap();
    let mut r = PureRun::of_editor(&ed, "big_shown");
    let v = reply(&r.call(
        "query_elements",
        &json!({"filter": "cat=grid", "show": "isolate"}),
    ));
    assert_eq!(
        v["view"],
        json!({"shown": 0, "not_shown": {"grid": 1}}),
        "{v}"
    );
    assert!(!r.sent().iter().any(|m| matches!(m, FromWorker::View(_))));
    let v = reply(&r.call(
        "query_elements",
        &json!({"filter": "cat=wall and level=Upper", "show": "highlight"}),
    ));
    assert_eq!(
        v["view"],
        json!({"shown": 1, "as": "highlight", "active_level": "Upper"}),
        "{v}"
    );
}

#[test]
fn a_run_without_a_window_says_that_nothing_was_shown() {
    let (ed, ..) = imported();
    let path = std::env::temp_dir().join(format!("ddc-big-noscreen-{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&path);
    ed.model.snapshot_to(&path).unwrap();
    let mut live = crate::ai::headless::LiveProject::open(Some(&path)).unwrap();
    let v = reply(&live.invoke(
        "query_elements",
        &json!({"filter": "cat=door", "show": "highlight"}),
    ));
    assert_eq!(v["total"], 1, "the answer comes all the same: {v}");
    assert!(
        v["view"]
            .as_str()
            .is_some_and(|s| s.starts_with("nothing was shown")),
        "{v}"
    );
    drop(live);
    let _ = std::fs::remove_file(&path);
}

/// `n` separate walls on a grid, each with one file property.
fn generated(n: usize) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wall_type) = (ed.level, ed.types[0].id);
    let side = (n as f64).sqrt().ceil() as usize;
    let walls: Vec<ddc_model::WallSpec> = (0..n)
        .map(|i| {
            let (x, y) = ((i % side) as f64 * 6.0, (i / side) as f64 * 6.0);
            ddc_model::WallSpec {
                a: (x, y),
                b: (x + 3.0, y),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: None,
            }
        })
        .collect();
    ed.model.add_walls(&walls).unwrap();
    ed.model
        .batch_walls("test_bench_props", |db| {
            db.execute(
                "INSERT INTO prop(kind,ref,key,value,unit) SELECT 'wall', id, 'Pset_Bench.Group', 'g' || (id % 100), '' FROM wall",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    ed.reload().unwrap();
    ed
}

#[test]
#[ignore = "timing figures: cargo test -p ddc-app --release --lib big_queries -- --ignored --nocapture"]
fn big_queries_figures() {
    for n in [100_000, 1_000_000] {
        let ed = generated(n);
        let figure = |name: &str, t: web_time::Instant| {
            println!("{name} {n}: {:.1} ms", t.elapsed().as_secs_f64() * 1e3)
        };
        let t = web_time::Instant::now();
        assert_eq!(
            crate::ai::rows::rows(&ed)
                .iter()
                .filter(|r| r.cat == "wall")
                .count(),
            n
        );
        figure("rows build", t);
        let mut r = PureRun::of_editor(&ed, &format!("big_bench_{n}"));
        let ask = json!({"filter": "pset_bench.group=g7", "limit": 20});
        // the run reads the project from its own file: its rows are built before the clock
        r.call("query_elements", &ask);
        let t = web_time::Instant::now();
        assert_eq!(reply(&r.call("query_elements", &ask))["total"], n / 100);
        figure("query", t);
        let t = web_time::Instant::now();
        reply(&r.call(
            "query_spatial",
            &json!({"inside": {"box": {"min": [0, -1, 0], "max": [60, 61, 3]}}}),
        ));
        figure("spatial query", t);
        let mut app = crate::shell::EditorApp::new(ed, None, "bench".into());
        let mut show = ask.clone();
        show["show"] = json!("highlight");
        r.sent();
        let t = web_time::Instant::now();
        reply(&r.call("query_elements", &show));
        for m in r.sent() {
            if let FromWorker::View(cmd) = m {
                crate::ai::view_state::apply(&mut app, &cmd);
            }
        }
        figure("show", t);
    }
}
