// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The projects a case starts from, and the ids a case names by placeholder.

use crate::e2e_ai_common::*;
use crate::e2e_common;
use ddc_app::editor::Editor;
use std::collections::BTreeMap;

/// `walls()` with two text notes on its plan, both saying "Draft".
fn noted() -> Editor {
    let mut ed = walls();
    let level = ed.level;
    for (at, text) in [((1.0, 3.0), "Draft note"), ((4.0, 3.0), "Draft")] {
        let note = ddc_model::AnnoShape::Text(ddc_model::TextNote::new(at, text));
        ed.model.add_anno(ddc_model::AnnoView::Plan(level), &note, None, None).unwrap();
    }
    ed.reload().unwrap();
    ed
}

/// A closed 8 x 6 house on the ground level with a door, and an upper level.
fn house() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let ground = ed.level;
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let walls: Vec<i64> = (0..4).map(|i| add_wall(&mut ed, ground, pts[i], pts[(i + 1) % 4])).collect();
    let door = add_door(&mut ed, walls[0], 2.0);
    let upper = add_level(&mut ed, "Upper", 3.0);
    (ed, door, upper)
}

/// The house under a hip roof, with a flat slab beside it.
fn roofed() -> (Editor, i64, i64) {
    let (mut ed, _, _) = house();
    let (m, level) = (&mut ed.model, ed.level);
    let layer = ddc_model::LayerSpec { material: "Deck".into(), thickness: 0.2 };
    let st = m.add_slab_type("Deck", &[layer]).unwrap();
    let ring = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let kind = ddc_model::RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
    let roof = m.add_roof(&ddc_model::RoofSpec { level, slab_type: st, offset: 3.0, overhang: 0.5, fascia: 0.0, kind }).unwrap();
    let outer = vec![(12.0, 0.0), (20.0, 0.0), (20.0, 6.0), (12.0, 6.0)];
    let slab = m.add_slab(&ddc_model::SlabSpec { level, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    ed.reload().unwrap();
    (ed, roof, slab)
}

/// A library component: free-standing at (x, 1.0), or on the first wall when its family is wall-hosted.
fn put(ed: &mut Editor, family: &str, ty: &str, x: f64, z: f64) -> i64 {
    let m = &mut ed.model;
    let f = m.load_library_family(family).unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap();
    let mut s = ddc_model::CompSpec::at(ed.level, ct, x, 1.0);
    s.at.2 = z;
    match m.add_component(&s) {
        Ok(id) => return id,
        Err(e) if e.to_string().contains("wall-hosted") => {}
        Err(e) => panic!("{family}: {e}"),
    }
    let wall: i64 = m
        .sql()
        .query_row("SELECT id FROM wall ORDER BY id", [], |r| r.get(0))
        .unwrap();
    s.host = ddc_model::CompHost::Wall(wall);
    s.at = (x, 0.1, z);
    m.add_component(&s).unwrap()
}

/// `walls()` with a WC and a washbasin, a distribution board and three sockets; the board's id.
fn rooms_with_fixtures() -> (Editor, i64) {
    let mut ed = walls();
    put(&mut ed, "WC", "Floor 650", 2.0, 0.0);
    put(&mut ed, "Washbasin", "500", 3.5, 0.8);
    let panel = put(&mut ed, "Distribution Board", "400x600", 6.0, 1.2);
    for x in [7.0, 8.0, 9.0] {
        put(&mut ed, "Socket Outlet", "Single", x, 0.3);
    }
    (ed, panel)
}

/// `walls()` with two instances of a shelf whose width is a type parameter; the first one's id.
fn shelves() -> (Editor, i64) {
    const SHELF: &str = "ddcf 2
family Shelf
category furniture
host floor
param W length type 600mm
type \"A\" W=600mm
extrude Body rect(0, 0, W, 300mm) z(0, 400mm) show(3d, elev)
extrude Top rect(0, 0, W, 300mm) z(400mm, 420mm) show(3d, elev)
";
    let mut ed = walls();
    let m = &mut ed.model;
    let f = m.load_family(SHELF).unwrap();
    let ct = m.comp_type_id(f, "A").unwrap().unwrap();
    let a = m.add_component(&ddc_model::CompSpec::at(ed.level, ct, 2.0, 2.0)).unwrap();
    m.add_component(&ddc_model::CompSpec::at(ed.level, ct, 4.0, 2.0)).unwrap();
    (ed, a)
}

/// The project of `base` and the values of the placeholders such as `{wall1}`.
pub fn open(base: &str) -> (Editor, BTreeMap<&'static str, String>) {
    let mut extra = BTreeMap::new();
    let (ed, panel) = match base {
        "walls" => (walls(), 0),
        "noted" => (noted(), 0),
        "house" => {
            let (ed, door, upper) = house();
            extra.insert("door", door.to_string());
            extra.insert("upper", upper.to_string());
            (ed, 0)
        }
        "revised" => {
            let (mut ed, _, _) = house();
            let s = ed.model.add_sheet(&ddc_model::SheetDef::new("A-101", "Plan")).unwrap();
            let rev = |mark: &str, d: &str| ddc_model::Revision { mark: mark.into(), description: d.into(), ..Default::default() };
            ed.model.set_revisions(s, &[rev("A", "Issue"), rev("B", "Stair moved")]).unwrap();
            (ed, 0)
        }
        "mep" => rooms_with_fixtures(),
        "roof" => {
            let (ed, roof, slab) = roofed();
            extra.insert("roof", roof.to_string());
            extra.insert("slab", slab.to_string());
            (ed, 0)
        }
        "mate" => {
            let (mut ed, panel) = rooms_with_fixtures();
            let washer = put(&mut ed, "Washing Machine", "600", 5.0, 0.0);
            let q = "SELECT id FROM comp ORDER BY id LIMIT 1 OFFSET 1";
            let basin: i64 = ed.model.sql().query_row(q, [], |r| r.get(0)).unwrap();
            extra.insert("washer", washer.to_string());
            extra.insert("basin", basin.to_string());
            (ed, panel)
        }
        "duct" => {
            use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
            let mut ed = walls();
            let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
            let sec = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
            let spec = ddc_model::RunSpec::new(sa, ed.level, sec, vec![(0.0, 0.0, 3.0), (8.0, 0.0, 3.0)]);
            let run = ed.model.add_mep_run(&spec).unwrap();
            ed.reload().unwrap();
            extra.insert("run", run.to_string());
            (ed, 0)
        }
        "circuit" => {
            let (mut ed, panel) = rooms_with_fixtures();
            let devices = (1..=3)
                .map(|k| ddc_model::CircuitDevice { comp: panel + k, connector: "Power".into(), load: None })
                .collect();
            let mut s = ddc_model::CircuitSpec::new(panel, ddc_model::CircuitKind::Power, devices);
            s.name = "Sockets".into();
            ed.model.add_circuit(&s).unwrap();
            ed.reload().unwrap();
            (ed, panel)
        }
        "shelf" => {
            let (ed, a) = shelves();
            extra.insert("shelf", a.to_string());
            (ed, 0)
        }
        "mass" => {
            let (ed, plain, tl) = masses();
            extra.insert("mass", plain.to_string());
            extra.insert("tl_mass", tl.to_string());
            (ed, 0)
        }
        "terrain" => {
            let mut ed = walls();
            let spec = ddc_model::TopoSpec {
                name: "Ground".into(),
                thickness: 2.0,
                material: "Earth".into(),
                points: vec![(0.0, 0.0, 0.0), (20.0, 0.0, 1.0), (20.0, 20.0, 2.0), (0.0, 20.0, 1.0), (10.0, 10.0, 3.0)],
                breaklines: vec![],
                boundary: vec![],
            };
            let topo = ed.model.add_toposolid(&spec).unwrap();
            extra.insert("topo", topo.to_string());
            (ed, 0)
        }
        "work" => {
            let (ed, intent) = work();
            assert_eq!(intent, 1, "cases.json names it");
            (ed, 0)
        }
        other => panic!("unknown base {other}"),
    };
    let q = |sql: &str| -> i64 { ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
    let mut v = extra;
    v.insert("ground", ed.level.to_string());
    v.insert("wall1", q("SELECT id FROM wall ORDER BY id LIMIT 1").to_string());
    v.insert("wall2", q("SELECT id FROM wall ORDER BY id LIMIT 1 OFFSET 1").to_string());
    v.insert("wtype", q("SELECT wtype FROM wall ORDER BY id LIMIT 1").to_string());
    v.insert("level", ed.level.to_string());
    v.insert("panel", panel.to_string());
    let unused = ed.model.purge_candidates().unwrap().into_iter().find(|i| i.table != "comp_family");
    v.insert("unused", unused.map(|i| format!("{}:{}", i.table, i.id)).unwrap_or_default());
    v.insert("family_def", ddc_model::library_sources()[0].to_string());
    let mut src = Editor::new_in_memory().unwrap();
    src.model.add_wall_type("Imported W", &concrete(0.35)).unwrap();
    let path = e2e_common::home_file("contract_types_src.ddc");
    src.model.snapshot_to(&path).unwrap();
    v.insert("types_src", path.to_string_lossy().replace('\\', "/"));
    (ed, v)
}
