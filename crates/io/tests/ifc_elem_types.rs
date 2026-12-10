// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type objects through IFC: wall, slab, stair, railing and curtain wall types, with
//! IfcRelDefinesByType, survive an export and import with names and counts.

use ddc_io::ifc::{export_ifc, import_ifc};
use ddc_model::{
    CurtainSpec, GridLines, LayerSpec, Model, MullionSection, RailingHost, RailingSpec, SlabSpec,
    StairSpec, WallSpec,
};

fn count(t: &str, class: &str) -> usize {
    t.lines().filter(|l| l.contains(&format!("={class}("))).count()
}

fn names(m: &Model, table: &str) -> Vec<(String, i64)> {
    let mut q = m
        .sql()
        .prepare(&format!(
            "SELECT t.name, (SELECT count(*) FROM {} e WHERE e.{}=t.id) FROM {table} t ORDER BY t.name",
            if table == "wall_type" { "wall" } else { "slab" },
            if table == "wall_type" { "wtype" } else { "stype" }
        ))
        .unwrap();
    q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
}

fn typed(m: &Model, kind: &str) -> Vec<(String, usize)> {
    let mut v: Vec<_> = m.elem_types(kind).unwrap().into_iter().map(|t| (t.name, t.count)).collect();
    v.sort();
    v
}

fn fixture() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let brick = m.add_wall_type("Brick 250", &[layer("Brick", 0.25)]).unwrap();
    let block = m.add_wall_type("Block 150", &[layer("Block", 0.15)]).unwrap();
    for (i, t) in [brick, brick, block].into_iter().enumerate() {
        let y = i as f64 * 5.0;
        m.add_wall(&WallSpec {
            a: (0.0, y),
            b: (4.0, y),
            level: l1,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    }
    let floor = m.add_slab_type("Floor 200", &[layer("Concrete", 0.2)]).unwrap();
    m.add_slab(&SlabSpec {
        level: l1,
        slab_type: floor,
        offset: 0.0,
        outer: vec![(10.0, 0.0), (16.0, 0.0), (16.0, 6.0), (10.0, 6.0)],
        holes: vec![],
    })
    .unwrap();
    let main = m.elem_type_add("stair", "Main stair").unwrap();
    let fire = m.elem_type_add("stair", "Fire stair").unwrap();
    for (i, t) in [main, main, fire].into_iter().enumerate() {
        let s = m
            .add_stair(&StairSpec::straight(l1, l2, (20.0 + i as f64 * 5.0, 0.0), 0.0))
            .unwrap();
        m.set_elem_type("stair", s, Some(t)).unwrap();
    }
    let glass = m.elem_type_add("railing", "Glass 1100").unwrap();
    let rod = m.elem_type_add("railing", "Rod 900").unwrap();
    for (i, t) in [glass, rod, rod].into_iter().enumerate() {
        let y = 10.0 + i as f64 * 2.0;
        let r = m
            .add_railing(&RailingSpec::new(l1, RailingHost::Path(vec![(0.0, y, 0.0), (4.0, y, 0.0)])))
            .unwrap();
        m.set_elem_type("railing", r, Some(t)).unwrap();
    }
    let front = m.elem_type_add("curtain_wall", "Storefront").unwrap();
    let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
    for i in 0..2 {
        let y = 30.0 + i as f64 * 5.0;
        let cw = m
            .add_curtain_wall(&CurtainSpec {
                level: l1,
                name: format!("CW {i}"),
                a: (0.0, y),
                b: (6.0, y),
                bulge: 0.0,
                base_offset: 0.0,
                height: 3.0,
                u: GridLines::Spacing(1.5),
                v: GridLines::Spacing(1.0),
                interior: sec,
                border: sec,
                lines: Default::default(),
                top: vec![],
            })
            .unwrap();
        m.set_elem_type("curtain_wall", cw, Some(front)).unwrap();
    }
    m
}

#[test]
fn type_names_and_counts_survive_a_round_trip() {
    let m = fixture();
    let text = export_ifc(&m).unwrap();
    assert_eq!(count(&text, "IFCWALLTYPE"), 2);
    assert_eq!(count(&text, "IFCSLABTYPE"), 1);
    assert_eq!(count(&text, "IFCSTAIRTYPE"), 2);
    assert_eq!(count(&text, "IFCRAILINGTYPE"), 2);
    assert_eq!(count(&text, "IFCCURTAINWALLTYPE"), 1);
    // one relation per type, to every element of it
    assert_eq!(count(&text, "IFCRELDEFINESBYTYPE"), 8);

    let mut d = Model::open(":memory:").unwrap();
    import_ifc(&mut d, text.as_bytes()).unwrap();
    for kind in ["stair", "railing", "curtain_wall"] {
        assert_eq!(typed(&d, kind), typed(&m, kind), "{kind}");
    }
    assert_eq!(names(&d, "wall_type"), names(&m, "wall_type"));
    assert_eq!(names(&d, "slab_type"), names(&m, "slab_type"));
}

#[test]
fn a_type_object_names_the_wall_and_slab_type() {
    let text = export_ifc(&fixture()).unwrap();
    let swap = |t: &str, class: &str, from: &str, to: &str| {
        t.lines()
            .map(|l| if l.contains(&format!("={class}(")) { l.replace(from, to) } else { l.to_string() })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let text = swap(&text, "IFCWALLTYPE", "'Brick 250'", "'Masonry'");
    let text = swap(&text, "IFCSLABTYPE", "'Floor 200'", "'Deck'");
    let mut d = Model::open(":memory:").unwrap();
    import_ifc(&mut d, text.as_bytes()).unwrap();
    let w: Vec<String> = names(&d, "wall_type").into_iter().map(|x| x.0).collect();
    assert!(w.contains(&"Masonry".to_string()) && w.contains(&"Block 150".to_string()), "{w:?}");
    assert_eq!(names(&d, "slab_type")[0].0, "Deck");
}

#[test]
fn untyped_elements_get_no_type_object() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    m.add_stair(&StairSpec::straight(l1, l2, (0.0, 0.0), 0.0)).unwrap();
    let text = export_ifc(&m).unwrap();
    assert_eq!(count(&text, "IFCSTAIRTYPE"), 0);
    assert_eq!(count(&text, "IFCRELDEFINESBYTYPE"), 0);
}

#[test]
fn ramp_and_footing_types_survive_a_round_trip() {
    use ddc_model::{FootingSpec, FootingStep, RampSpec};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let top = m.add_level("Top", 0.5).unwrap();
    let ramp_t = m.elem_type_add("ramp", "Car ramp").unwrap();
    let foot_t = m.elem_type_add("iso_footing", "Pad 1200").unwrap();
    let r = m.add_ramp(&RampSpec::new(l1, Some(top), vec![(0.0, 0.0), (12.0, 0.0)])).unwrap();
    m.set_elem_type("ramp", r, Some(ramp_t)).unwrap();
    for i in 0..2 {
        let f = m
            .add_footing(&FootingSpec {
                level: l1,
                column: None,
                at: (30.0 + i as f64 * 5.0, 0.0),
                rotation: 0.0,
                round: false,
                steps: vec![FootingStep { w: 1.2, l: 1.2, h: 0.5 }],
                top_offset: 0.0,
                material: "Concrete".into(),
            })
            .unwrap();
        m.set_elem_type("iso_footing", f, Some(foot_t)).unwrap();
    }
    let text = export_ifc(&m).unwrap();
    assert_eq!(count(&text, "IFCRAMPTYPE"), 1);
    assert_eq!(count(&text, "IFCFOOTINGTYPE"), 1);
    assert_eq!(count(&text, "IFCRELDEFINESBYTYPE"), 2);
    let mut d = Model::open(":memory:").unwrap();
    import_ifc(&mut d, text.as_bytes()).unwrap();
    for kind in ["ramp", "iso_footing"] {
        assert_eq!(typed(&d, kind), typed(&m, kind), "{kind}");
    }
}

#[test]
fn strip_footing_and_raft_types_are_written_and_strip_types_round_trip() {
    use ddc_model::{RaftSpec, StripFootingSpec};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let strip_t = m.elem_type_add("strip_footing", "Strip 600").unwrap();
    let raft_t = m.elem_type_add("raft", "Raft 300").unwrap();
    for i in 0..2 {
        let y = i as f64 * 5.0;
        let ids = m
            .add_strip_footings(&[StripFootingSpec {
                level: l1,
                wall: None,
                a: (0.0, y),
                b: (6.0, y),
                bulge: 0.0,
                width: 0.6,
                depth: 0.4,
                ecc: 0.0,
                top_offset: 0.0,
                material: "Concrete".into(),
            }])
            .unwrap();
        m.set_elem_type("strip_footing", ids[0], Some(strip_t)).unwrap();
    }
    let raft = m
        .add_raft(&RaftSpec {
            level: l1,
            ring: vec![(10.0, 0.0), (15.0, 0.0), (15.0, 5.0), (10.0, 5.0)],
            thickness: 0.3,
            edge_width: 0.0,
            edge_depth: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap();
    m.set_elem_type("raft", raft, Some(raft_t)).unwrap();
    let text = export_ifc(&m).unwrap();
    assert_eq!(count(&text, "IFCFOOTINGTYPE"), 1);
    assert_eq!(count(&text, "IFCSLABTYPE"), 1);
    assert_eq!(count(&text, "IFCRELDEFINESBYTYPE"), 2);
    let mut d = Model::open(":memory:").unwrap();
    import_ifc(&mut d, text.as_bytes()).unwrap();
    assert_eq!(typed(&d, "strip_footing"), typed(&m, "strip_footing"));
}
