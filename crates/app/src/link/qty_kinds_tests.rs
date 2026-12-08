// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantities of the exported rows for kinds made with the editor tools, as the ERP package
//! reads them: the table of what is filled is printed first, then every empty quantity must
//! have a reason (`DDC_QtyReason.<column>`).
use std::collections::BTreeMap;

use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};
use ddc_io::elements_parquet::ElementRow;
use ddc_model::{
    BeamJoin, BeamSpec, ColumnSpec, MepDomain, MepSection, MepShape, RebarHook, RebarLayout, RebarPos, RebarSetSpec, RebarShape, RunSpec,
    SystemKind,
    CeilingSpec, CompSpec, CurtainSpec, GridLines, LayerSpec, MemberShape, MullionSection, OpeningSpec, RaftSpec,
    RailingHost, RailingSpec, RampSpec, SlabSpec, SolidForm, SolidFrame, SolidSection, SolidSpec, StripFootingSpec,
    Swing, WallSpec,
};

use crate::editor::Editor;

const COLUMNS: [&str; 4] = ["length_m", "area_m2", "volume_m3", "weight_kg"];
const PREFIX: &str = "DDC_QtyReason.";

fn get(r: &ElementRow, c: &str) -> Option<f64> {
    match c {
        "length_m" => r.length_m,
        "area_m2" => r.area_m2,
        "volume_m3" => r.volume_m3,
        _ => r.weight_kg,
    }
}

fn props(r: &ElementRow) -> serde_json::Map<String, serde_json::Value> {
    r.props.as_deref().and_then(|p| serde_json::from_str(p).ok()).unwrap_or_default()
}

fn cube() -> Mesh {
    let p = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)];
    Mesh {
        positions: p.iter().map(|&(x, y, z)| v3(x as f64, y as f64, z as f64)).collect(),
        triangles: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [3, 7, 6],
            [3, 6, 2],
            [0, 4, 7],
            [0, 7, 3],
            [1, 2, 6],
            [1, 6, 5],
        ],
        face_of: vec![],
    }
}

#[test]
fn quantities_of_the_kinds_the_editor_makes() {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let mut failed: Vec<String> = vec![];
    macro_rules! make {
        ($name:expr, $e:expr) => {
            if let Err(e) = $e {
                failed.push(format!("{}: {e}", $name));
            }
        };
    }
    let m = &mut ed.model;
    let wt = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let st = m.add_slab_type("C200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let mt = m.add_member_type("S1", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Steel").unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 5.0), (0.0, 5.0)];
    make!("slab", m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: ring.clone(), holes: vec![] }));
    make!("ceiling", m.add_ceiling(&CeilingSpec { level: lv, slab_type: st, height: 2.7, outer: ring.clone(), holes: vec![] }));
    make!(
        "raft",
        m.add_raft(&RaftSpec {
            level: lv,
            ring: ring.clone(),
            thickness: 0.4,
            edge_width: 0.5,
            edge_depth: 0.3,
            top_offset: 0.0,
            material: "Concrete".into()
        })
    );
    make!(
        "strip footing",
        m.add_strip_footings(&[StripFootingSpec {
            level: lv,
            wall: None,
            a: (0.0, 8.0),
            b: (6.0, 8.0),
            bulge: 0.0,
            width: 0.6,
            depth: 0.4,
            ecc: 0.0,
            top_offset: 0.0,
            material: "Concrete".into()
        }])
    );
    make!(
        "ramp",
        m.add_ramp(&RampSpec {
            level: lv,
            top_level: None,
            base_offset: 0.0,
            top_offset: 1.0,
            width: 2.0,
            slope: 0.1,
            thickness: 0.2,
            landing: 1.5,
            max_run: 9.0,
            path: vec![(10.0, 0.0), (20.0, 0.0)],
            material: "Concrete".into()
        })
    );
    make!(
        "railing",
        m.add_railing(&RailingSpec {
            level: lv,
            host: RailingHost::Path(vec![(0.0, 10.0, 0.0), (4.0, 10.0, 0.0)]),
            height: 1.0,
            post_spacing: 1.2,
            baluster_spacing: 0.12,
            post: 0.05,
            baluster: 0.02,
            rail: (0.05, 0.04),
            material: "Steel".into()
        })
    );
    let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
    make!(
        "curtain wall",
        m.add_curtain_wall(&CurtainSpec {
            level: lv,
            name: "Storefront".into(),
            a: (0.0, 12.0),
            b: (6.0, 12.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.5),
            v: GridLines::Spacing(1.0),
            interior: sec,
            border: sec,
            lines: Default::default(),
            top: vec![]
        })
    );
    make!(
        "free solid",
        m.add_solid(&SolidSpec {
            level: lv,
            name: "block".into(),
            void: false,
            material: "Steel".into(),
            frame: SolidFrame::default(),
            form: SolidForm::Extrusion {
                profile: SolidSection::polygon(vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)]),
                start: 0.0,
                end: 2.0
            },
            ifc: None,
        })
    );
    make!("imported body", m.add_mesh(Some(lv), "import", "box", &cube()));
    make!(
        "brace",
        m.add_brace(&ddc_model::BraceSpec { level: lv, member_type: mt, a: (0.0, 14.0, 0.0), b: (3.0, 14.0, 3.0), start: None, end: None, rotation: 0.0 })
    );
    make!(
        "door with component",
        m.add_opening_typed(w, &OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }, Swing::default(), None)
    );
    // cable tray: a run of the tray domain
    match m.add_mep_system("PW", SystemKind::Power) {
        Ok(sys) => make!(
            "cable tray",
            m.add_mep_run(&RunSpec::new(sys, lv, MepSection::new(MepDomain::CableTray, MepShape::Rect { w: 0.3, h: 0.1 }), vec![(0.0, 16.0, 3.0), (5.0, 16.0, 3.0)]))
        ),
        Err(e) => failed.push(format!("cable tray: {e}")),
    }
    // steel frame (the gazebo of the steel connection tests) and the connections between its members
    let chs = m.add_member_type("CHS 168x8", &MemberShape::Pipe { d: 0.1683, t: 0.008 }, "S355").unwrap();
    let ipe = m.add_member_type("IPE 200", &MemberShape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355").unwrap();
    let corners = [(100.0, 0.0), (103.0, 0.0), (103.0, 3.0), (100.0, 3.0)];
    let cs: Vec<ColumnSpec> = corners
        .iter()
        .map(|&at| ColumnSpec { level: lv, top_level: None, member_type: chs, structural: true, at, base_offset: 0.0, top_offset: 3.2, rotation: 0.0, top_at: None })
        .collect();
    make!("steel columns", m.add_columns(&cs));
    let beam = |t: i64, a: (f64, f64, f64), b: (f64, f64, f64)| BeamSpec {
        top_level: None,
        level: lv,
        member_type: t,
        a,
        b,
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    };
    let bs: Vec<BeamSpec> = (0..4).map(|i| beam(ipe, (corners[i].0, corners[i].1, 2.4), (corners[(i + 1) % 4].0, corners[(i + 1) % 4].1, 2.4))).collect();
    make!("steel beams", m.add_beams(&bs));
    match m.steel_conn_candidates(None, Some(lv)) {
        Ok(all) if !all.is_empty() => make!("steel connections", m.add_steel_conns(&all)),
        Ok(_) => failed.push("steel connections: no candidates".into()),
        Err(e) => failed.push(format!("steel connections: {e}")),
    }
    // rebar set on a concrete beam
    let rc = m.add_member_type("RC", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
    let rb = m.add_beam(&beam(rc, (0.0, 20.0, 3.0), (5.0, 20.0, 3.0)));
    let rt = m.add_rebar_type("T8", 0.008, "A500", 0.032);
    match (rb, rt) {
        (Ok(host), Ok(rtype)) => make!(
            "rebar set",
            m.add_rebar_sets(&[RebarSetSpec {
                host_kind: "beam".into(),
                host,
                rtype,
                layout: RebarLayout::Long { pos: RebarPos::Bottom, count: 2, shape: RebarShape::Straight, hooks: (RebarHook::None, RebarHook::None), leg: 0.0 },
                mark: None
            }])
        ),
        _ => failed.push("rebar set: no host or type".into()),
    }
    // piles: the program has no such element, no table and no constructor
    let piles: i64 = m.sql().query_row("SELECT count(*) FROM sqlite_master WHERE lower(name) LIKE '%pile%'", [], |r| r.get(0)).unwrap();
    assert_eq!(piles, 0, "piles exist in the schema now: add them to this test");
    let rebar_sets: i64 = m.sql().query_row("SELECT count(*) FROM rebar_set", [], |r| r.get(0)).unwrap_or(0);
    for lib in ["Table", "Wardrobe"] {
        match m.load_library_family(lib) {
            Ok(f) => match m.comp_types(f) {
                Ok(t) if !t.is_empty() => make!(lib, m.add_component(&CompSpec::at(lv, t[0].0, 3.0, 3.0))),
                _ => failed.push(format!("{lib}: no type")),
            },
            Err(e) => failed.push(format!("{lib}: {e}")),
        }
    }
    let rows = match super::publish::parts(&mut ed, &mut vec![], &mut vec![], &mut |_| {}) {
        Ok((_, rows)) => rows,
        Err(e) => panic!("parts: {}", e.msg),
    };

    println!("not created: {failed:?}");
    println!("rebar sets in the model: {rebar_sets}");
    println!("{:<14} {:>4}  {:<10} {:<10} {:<10} {:<10}", "type", "n", "length", "area", "volume", "weight");
    let mut by: BTreeMap<&str, Vec<&ElementRow>> = BTreeMap::new();
    for r in &rows {
        by.entry(r.element_type.as_str()).or_default().push(r);
    }
    for (k, rs) in &by {
        let cnt = |c: &str| format!("{}/{}", rs.iter().filter(|r| get(r, c).is_some()).count(), rs.len());
        println!("{k:<14} {:>4}  {:<10} {:<10} {:<10} {:<10}", rs.len(), cnt("length_m"), cnt("area_m2"), cnt("volume_m3"), cnt("weight_kg"));
    }

    let mut bad = vec![];
    for r in &rows {
        let p = props(r);
        for c in COLUMNS {
            let why = p.get(&format!("{PREFIX}{c}")).and_then(|v| v.as_str());
            match (get(r, c), why) {
                (Some(_), Some(w)) => bad.push(format!("{} {c}: filled but says {w}", r.key)),
                (None, None) => bad.push(format!("{} {} {c}: null without a reason", r.element_type, r.key)),
                _ => {}
            }
        }
    }
    assert!(failed.is_empty(), "not created: {failed:?}");
    assert!(bad.is_empty(), "{} problems, first: {:?}", bad.len(), &bad[..bad.len().min(12)]);
    let rebar = by.get("RebarSet").and_then(|v| v.first()).expect("the rebar set has a row");
    assert_eq!(rebar.count, Some(2), "two bars");
    assert!(rebar.length_m.is_some_and(|l| l > 0.0) && rebar.weight_kg.is_some_and(|w| w > 0.0), "{rebar:?}");
    assert!(props(rebar).get("DDC_RebarHost").is_some_and(|h| h.is_string()), "the host element key: {:?}", rebar.props);
    let mesh = by.get("Mesh").and_then(|v| v.first()).expect("the imported body has a row");
    assert!(mesh.volume_m3.is_some_and(|v| (v - 1.0).abs() < 1e-6), "imported cube: {:?}", mesh.volume_m3);
}
