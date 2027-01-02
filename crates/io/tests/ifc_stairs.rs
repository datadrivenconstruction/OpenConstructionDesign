// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stairs, ramps and railings through IFC: classes, parts, exact return, fitted foreign stairs,
//! and a warning (never silence) for what cannot be written or read natively.

use std::collections::BTreeSet;

use ddc_geom::stair::Shape;
use ddc_io::ifc::{export_ifc, export_ifc_with, export_ifc_with_warnings, import_ifc, IfcOptions, IfcSchema, LengthUnit};
use ddc_model::{Model, RailingHost, RailingSpec, RampSpec, StairSpec};

fn count(t: &str, ent: &str) -> usize {
    t.matches(&format!("={ent}(")).count()
}

fn ids(m: &Model, table: &str) -> Vec<i64> {
    let mut st = m
        .sql()
        .prepare(&format!("SELECT id FROM {table} ORDER BY id"))
        .unwrap();
    let v = st
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    v
}

fn straight_only() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("L1", 0.0).unwrap();
    let b = m.add_level("L2", 3.0).unwrap();
    m.add_stair(&StairSpec::straight(a, b, (1.0, 1.0), 0.3))
        .unwrap();
    m
}

fn model() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("L1", 0.0).unwrap();
    let b = m.add_level("L2", 3.0).unwrap();
    let c = m.add_level("L1.5", 0.5).unwrap();
    let s1 = m
        .add_stair(&StairSpec::straight(a, b, (1.0, 1.0), 0.3))
        .unwrap();
    let mut l = StairSpec::straight(a, b, (8.0, 8.0), 0.0);
    l.shape = Shape::L {
        left: true,
        first: Some(8),
    };
    m.add_stair(&l).unwrap();
    m.add_stair_railings(s1, &RailingSpec::new(a, RailingHost::Path(vec![])))
        .unwrap();
    m.add_railing(&RailingSpec::new(
        a,
        RailingHost::Path(vec![(0.0, 5.0, 0.0), (4.0, 5.0, 0.0)]),
    ))
    .unwrap();
    m.add_ramp(&RampSpec::new(a, Some(c), vec![(10.0, 0.0), (16.0, 0.0)]))
        .unwrap();
    m
}

#[test]
fn stairs_ramps_and_railings_are_written_as_their_own_classes() {
    let t = export_ifc(&model()).unwrap();
    assert_eq!(count(&t, "IFCSTAIR"), 2);
    assert_eq!(count(&t, "IFCSTAIRFLIGHT"), 3);
    assert!(t
        .lines()
        .any(|l| l.contains("=IFCSLAB(") && l.contains(".LANDING.")));
    assert_eq!(count(&t, "IFCRAILING"), 3);
    assert_eq!(count(&t, "IFCRAMP"), 1);
    for p in ["'DDC_Stair'", "'DDC_Railing'", "'DDC_Ramp'"] {
        assert!(t.contains(p), "{p}");
    }
    assert!(t.contains(".QUARTER_TURN_STAIR.") && t.contains(".STRAIGHT_RUN_STAIR."));
}

#[test]
fn the_rows_come_back_exactly() {
    let src = model();
    let t = export_ifc(&src).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!((rep.stairs, rep.railings, rep.ramps), (2, 3, 1));
    assert_eq!(rep.meshes, 0, "nothing falls back to a mesh");

    let (a, b) = (ids(&src, "stair"), ids(&back, "stair"));
    assert_eq!(b.len(), 2);
    for (x, y) in a.iter().zip(&b) {
        let (mut s, mut r) = (src.stair(*x).unwrap(), back.stair(*y).unwrap());
        (s.level, s.top_level, r.level, r.top_level) = (0, 0, 0, 0);
        assert_eq!(s, r);
        let (lx, ly) = (src.stair_layout(*x).unwrap(), back.stair_layout(*y).unwrap());
        assert_eq!(lx.risers, ly.risers);
        assert!(((lx.z.1 - lx.z.0) - (ly.z.1 - ly.z.0)).abs() < 1e-9);
    }

    let (a, b) = (ids(&src, "railing"), ids(&back, "railing"));
    assert_eq!(b.len(), 3);
    let stairs_back = ids(&back, "stair");
    for (x, y) in a.iter().zip(&b) {
        let (mut s, mut r) = (src.railing(*x).unwrap(), back.railing(*y).unwrap());
        (s.level, r.level) = (0, 0);
        match (&s.host, &r.host) {
            (RailingHost::Stair { side: p, .. }, RailingHost::Stair { stair, side: q }) => {
                assert_eq!(p, q);
                assert!(stairs_back.contains(stair), "host is an imported stair");
                (s.host, r.host) = (RailingHost::Path(vec![]), RailingHost::Path(vec![]));
            }
            _ => {}
        }
        assert_eq!(s, r);
    }

    let (x, y) = (ids(&src, "ramp")[0], ids(&back, "ramp")[0]);
    let (mut s, mut r) = (src.ramp(x).unwrap(), back.ramp(y).unwrap());
    (s.level, s.top_level, r.level, r.top_level) = (0, None, 0, None);
    assert_eq!(s, r);
}

#[test]
fn a_second_round_trip_writes_the_same_elements() {
    let t = export_ifc(&model()).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let t2 = export_ifc(&back).unwrap();
    for e in ["IFCSTAIR", "IFCSTAIRFLIGHT", "IFCRAILING", "IFCRAMP"] {
        assert_eq!(count(&t, e), count(&t2, e), "{e}");
    }
}

#[test]
fn an_unbuildable_stair_is_reported_and_not_written() {
    let m = model();
    m.sql()
        .execute("UPDATE level SET elevation=-1 WHERE name='L2'", [])
        .unwrap();
    let (t, warnings) = export_ifc_with_warnings(&m).unwrap();
    assert_eq!(count(&t, "IFCSTAIR"), 0);
    assert!(warnings
        .iter()
        .any(|w| w.contains("stair") && w.contains("not exported")));
}

#[test]
fn a_stair_from_another_file_is_fitted_and_listed_as_approximate() {
    let src = straight_only();
    let t = export_ifc(&src)
        .unwrap()
        .replace("'DDC_Stair'", "'Other_Stair'");
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!(rep.stairs, 1);
    assert_eq!(rep.meshes, 0, "the flight is not meshed twice");
    assert!(rep
        .approximated
        .keys()
        .any(|k| k.starts_with("IFCSTAIR") && k.contains("fitted")));
    let want = src.stair_layout(ids(&src, "stair")[0]).unwrap();
    let got = back.stair_layout(ids(&back, "stair")[0]).unwrap();
    assert_eq!(got.risers, want.risers);
    assert!(((got.z.1 - got.z.0) - (want.z.1 - want.z.0)).abs() < 1e-3);
    assert!((got.flights[0].width - want.flights[0].width).abs() < 1e-3);
}

#[test]
fn a_ramp_without_our_data_stays_a_mesh_and_says_so() {
    let t = export_ifc(&model())
        .unwrap()
        .replace("'DDC_Ramp'", "'Other_Ramp'");
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!(rep.ramps, 0);
    assert!(rep.meshes > 0);
    assert!(
        rep.skipped
            .keys()
            .chain(rep.as_mesh.keys())
            .any(|k| k.starts_with("IFCRAMP")),
        "{:?}",
        rep.skipped
    );
}

/// Input of `tools/validate_ifc.py` in CI: DDC_IFC_SAMPLE_DIR names the folder for the file and the
/// per-class counts the model side expects in it.
#[test]
fn writes_the_sample_for_the_external_validator() {
    let Ok(dir) = std::env::var("DDC_IFC_SAMPLE_DIR") else {
        return;
    };
    let m = model();
    let (mut flights, mut landings) = (0, 0);
    for id in ids(&m, "stair") {
        let l = m.stair_layout(id).unwrap();
        (flights, landings) = (flights + l.flights.len(), landings + l.landings.len());
    }
    let (mut rflights, mut rlandings) = (0, 0);
    for id in ids(&m, "ramp") {
        let l = m.ramp_layout(id).unwrap();
        (rflights, rlandings) = (rflights + l.flights.len(), rlandings + l.landings.len());
    }
    let counts = format!(
        "{{\"IFCSTAIR\": {}, \"IFCSTAIRFLIGHT\": {flights}, \"IFCRAILING\": {}, \"IFCRAMP\": {},          \"IFCRAMPFLIGHT\": {rflights}, \"IFCSLAB\": {}}}
",
        ids(&m, "stair").len(),
        ids(&m, "railing").len(),
        ids(&m, "ramp").len(),
        landings + rlandings,
    );
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(format!("{dir}/stairs.ifc"), export_ifc(&m).unwrap()).unwrap();
    std::fs::write(format!("{dir}/stairs.counts.json"), counts).unwrap();
}

#[test]
fn a_spiral_stair_comes_back_with_its_core_and_turn() {
    let mut src = Model::open(":memory:").unwrap();
    let a = src.add_level("L1", 0.0).unwrap();
    let b = src.add_level("L2", 3.0).unwrap();
    let mut sp = StairSpec::straight(a, b, (1.0, 1.0), 0.3);
    sp.width = 1.2;
    sp.max_riser = 0.18;
    sp.shape = Shape::Spiral {
        radius: 1.2,
        core: 0.3,
        turn: 6.25,
    };
    let id = src.add_stair(&sp).unwrap();
    let t = export_ifc(&src).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let y = ids(&back, "stair")[0];
    let (mut s, mut r) = (src.stair(id).unwrap(), back.stair(y).unwrap());
    (s.level, s.top_level, r.level, r.top_level) = (0, 0, 0, 0);
    assert_eq!(s, r);
}

/// Treads stay flights with their quantities whether or not a post carries them.
#[test]
fn a_spiral_stair_goes_out_as_treads_and_its_post() {
    for (core, post, members) in [(0.2, false, 0), (0.2, true, 1), (1.0, true, 0)] {
        let mut m = Model::open(":memory:").unwrap();
        let a = m.add_level("L1", 0.0).unwrap();
        let b = m.add_level("L2", 3.0).unwrap();
        let mut sp = StairSpec::straight(a, b, (0.0, 0.0), 0.0);
        sp.max_riser = 0.18;
        sp.shape = Shape::Spiral { radius: core + 1.2, core, turn: if core > 0.5 { 2.9 } else { 5.5 } };
        sp.post = post;
        let id = m.add_stair(&sp).unwrap_or_else(|e| panic!("core {core}: {e}"));
        let treads = m.stair_layout(id).unwrap().winders.len();
        let t = export_ifc(&m).unwrap();
        let got = (count(&t, "IFCSTAIRFLIGHT"), count(&t, "IFCMEMBER"), t.matches("Qto_StairFlightBaseQuantities").count());
        assert_eq!(got, (treads, members, treads), "core {core} post {post}");
        assert_eq!(t.contains(".POST."), members == 1);
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        let y = ids(&back, "stair")[0];
        assert_eq!(back.stair(y).unwrap().post, post);
        let (v, w) = (m.stair_quantities(id).unwrap().volume, back.stair_quantities(y).unwrap().volume);
        assert!((v - w).abs() < 1e-6, "core {core} post {post}: {v} {w}");
    }
}

/// The volumes of the parts add up to the volume the schedule shows: flights, landing, stringers.
#[test]
fn the_part_volumes_of_a_stair_add_up_to_its_volume() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("L1", 0.0).unwrap();
    let b = m.add_level("L2", 3.0).unwrap();
    let mut l = StairSpec::straight(a, b, (1.0, 1.0), 0.0);
    l.shape = Shape::L { left: true, first: Some(8) };
    let id = m.add_stair(&l).unwrap();
    let t = export_ifc(&m).unwrap();
    let sum: f64 = t
        .lines()
        .filter(|l| l.contains("=IFCQUANTITYVOLUME('NetVolume'"))
        .map(|l| l.rsplit(',').nth(1).unwrap().parse::<f64>().unwrap())
        .sum();
    let want = m.stair_quantities(id).unwrap().volume;
    assert!((sum - want).abs() < 1e-4, "{sum} {want}");
}

/// A railing on a floor edge goes out on the edge as it is after the floor was reshaped.
#[test]
fn a_hosted_railing_is_written_where_its_host_is_now() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("L1", 0.0).unwrap();
    let st = m.add_slab_type("f", &[ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = m.add_slab(&ddc_model::SlabSpec { level: a, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    let host = m.railing_edge("slab", slab, 0, Some([(1.0, 0.0), (5.0, 0.0)])).unwrap();
    let r = m.add_railing(&RailingSpec::new(a, host)).unwrap();
    m.set_slab_boundary(slab, &[(0.0, -2.0), (6.0, -2.0), (6.0, 4.0), (0.0, 4.0)], &[]).unwrap();
    let text = export_ifc(&m).unwrap();
    assert_eq!(count(&text, "IFCRAILING"), 1);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    let id = ids(&back, "railing")[0];
    let path = back.railing_path(id).unwrap();
    assert_eq!(path, m.railing_path(r).unwrap());
    assert!(path.len() == 2 && path.iter().all(|p| (p.1 + 1.95).abs() < 1e-9), "{path:?}");
}

#[test]
fn a_stair_from_another_file_has_its_height_in_every_length_unit() {
    let src = straight_only();
    for unit in [LengthUnit::Metre, LengthUnit::Millimetre, LengthUnit::Centimetre, LengthUnit::Foot, LengthUnit::Inch] {
        let opts = IfcOptions { length_unit: Some(unit), ..Default::default() };
        let t = export_ifc_with(&src, &opts).unwrap().0.replace("'DDC_Stair'", "'Other_Stair'");
        let mut back = Model::open(":memory:").unwrap();
        let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!((rep.stairs, rep.meshes), (1, 0), "{unit:?}");
        // 3 m in 17 risers of 176.5 mm; the body ends one riser below, at 2.8235
        let got = back.stair_layout(ids(&back, "stair")[0]).unwrap();
        assert_eq!(got.risers, 17, "{unit:?}");
        let rise = got.z.1 - got.z.0;
        assert!((rise - 3.0).abs() < 1e-3, "{unit:?}: rise {rise}");
        assert!((rise / 17.0 - 0.17647).abs() < 1e-4, "{unit:?}");
        assert!((got.flights[0].width - 1.2).abs() < 1e-3, "{unit:?}: width {}", got.flights[0].width);
    }
}

/// Every shape of stair, railings on both sides and on a path, ramps with a bend and without a top
/// level; each kind with a type.
fn every_shape() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_level("L1", 0.0).unwrap();
    let b = m.add_level("L2", 3.0).unwrap();
    let c = m.add_level("L1.5", 0.5).unwrap();
    // 2.7 m between the offsets: 15 risers of 180 mm
    let mut s = StairSpec::straight(a, b, (1.0, 1.0), 0.3);
    (s.base_offset, s.top_offset, s.width) = (0.1, -0.2, 1.1);
    (s.tread, s.stringer) = (Some(0.28), Some((0.05, 0.3)));
    let first = m.add_stair(&s).unwrap();
    for (at, shape, post) in [
        ((10.0, 0.0), Shape::L { left: true, first: Some(8) }, false),
        ((20.0, 0.0), Shape::L { left: false, first: None }, false),
        ((30.0, 0.0), Shape::U { left: false, first: Some(9), gap: 0.2 }, false),
        ((40.0, 0.0), Shape::Spiral { radius: 1.2, core: 0.1, turn: 7.2 }, true),
    ] {
        let mut s = StairSpec::straight(a, b, at, 0.0);
        (s.shape, s.post) = (shape, post);
        m.add_stair(&s).unwrap();
    }
    m.add_stair_railings(first, &RailingSpec::new(a, RailingHost::Path(vec![]))).unwrap();
    let path = vec![(0.0, 15.0, 0.0), (4.0, 15.0, 0.0), (4.0, 17.5, 0.0)];
    m.add_railing(&RailingSpec::new(a, RailingHost::Path(path))).unwrap();
    m.add_ramp(&RampSpec::new(a, Some(c), vec![(0.0, 30.0), (4.0, 30.0), (4.0, 36.0)])).unwrap();
    let mut free = RampSpec::new(a, None, vec![(20.0, 30.0), (24.0, 30.0)]);
    free.top_offset = 0.25;
    m.add_ramp(&free).unwrap();
    for kind in ["stair", "railing", "ramp"] {
        let ty = m.elem_type_add(kind, &format!("Type of {kind}")).unwrap();
        for id in ids(&m, kind) {
            m.set_elem_type(kind, id, Some(ty)).unwrap();
        }
    }
    m
}

/// GlobalIds of every element of a class.
fn guids(t: &str, class: &str) -> BTreeSet<String> {
    let key = format!("={class}('");
    t.lines().filter_map(|l| l.split_once(&key)).map(|(_, r)| r[..22].to_string()).collect()
}

fn types(m: &Model, table: &str) -> Vec<String> {
    let q = format!("SELECT coalesce((SELECT name FROM elem_type t WHERE t.id=e.etype), '') FROM {table} e ORDER BY id");
    let mut st = m.sql().prepare(&q).unwrap();
    let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    v
}

fn level_name(m: &Model, id: i64) -> String {
    m.sql().query_row("SELECT name FROM level WHERE id=?1", [id], |r| r.get(0)).unwrap()
}

#[test]
fn stairs_ramps_and_railings_survive_every_unit_and_schema() {
    let src = every_shape();
    let near = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-6 * a.abs().max(1.0), "{what}: {a} {b}");
    let risers: Vec<usize> = ids(&src, "stair").iter().map(|s| src.stair_layout(*s).unwrap().risers).collect();
    assert_eq!(risers, [15, 17, 17, 17, 17]);
    for (schema, unit) in [
        (IfcSchema::Ifc4, LengthUnit::Metre),
        (IfcSchema::Ifc4, LengthUnit::Millimetre),
        (IfcSchema::Ifc4, LengthUnit::Centimetre),
        (IfcSchema::Ifc4, LengthUnit::Foot),
        (IfcSchema::Ifc4, LengthUnit::Inch),
        (IfcSchema::Ifc2x3, LengthUnit::Millimetre),
        (IfcSchema::Ifc2x3, LengthUnit::Foot),
    ] {
        let at = format!("{schema:?} {unit:?}");
        let opts = IfcOptions { schema, length_unit: Some(unit), ..Default::default() };
        let t = export_ifc_with(&src, &opts).unwrap().0;
        let mut back = Model::open(":memory:").unwrap();
        let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!((rep.stairs, rep.railings, rep.ramps, rep.meshes), (5, 3, 2, 0), "{at}");

        for (x, y) in ids(&src, "stair").into_iter().zip(ids(&back, "stair")) {
            let (mut s, mut r) = (src.stair(x).unwrap(), back.stair(y).unwrap());
            assert_eq!(level_name(&back, r.level), "L1", "{at}");
            assert_eq!(level_name(&back, r.top_level), "L2", "{at}");
            (s.level, s.top_level, r.level, r.top_level) = (0, 0, 0, 0);
            assert_eq!(s, r, "{at}");
            let (a, b) = (src.stair_layout(x).unwrap(), back.stair_layout(y).unwrap());
            near(a.z.0, b.z.0, &at);
            near(a.z.1, b.z.1, &at);
            let (a, b) = (src.stair_quantities(x).unwrap(), back.stair_quantities(y).unwrap());
            assert_eq!((a.risers, a.treads), (b.risers, b.treads), "{at}");
            near(a.volume, b.volume, &at);
        }
        for (x, y) in ids(&src, "railing").into_iter().zip(ids(&back, "railing")) {
            let (a, b) = (src.railing_quantities(x).unwrap(), back.railing_quantities(y).unwrap());
            assert_eq!((a.posts, a.balusters), (b.posts, b.balusters), "{at}");
            near(a.length, b.length, &at);
        }
        for (x, y) in ids(&src, "ramp").into_iter().zip(ids(&back, "ramp")) {
            let (mut s, mut r) = (src.ramp(x).unwrap(), back.ramp(y).unwrap());
            let top = |m: &Model, t: Option<i64>| t.map(|t| level_name(m, t));
            assert_eq!(top(&src, s.top_level), top(&back, r.top_level), "{at}");
            (s.level, s.top_level, r.level, r.top_level) = (0, None, 0, None);
            assert_eq!(s, r, "{at}");
            let (a, b) = (src.ramp_qty(x).unwrap(), back.ramp_qty(y).unwrap());
            assert_eq!(a.landings, b.landings, "{at}");
            near(a.rise, b.rise, &at);
            near(a.volume, b.volume, &at);
        }
        let t2 = export_ifc_with(&back, &opts).unwrap().0;
        for class in ["IFCSTAIR", "IFCSTAIRFLIGHT", "IFCSLAB", "IFCMEMBER", "IFCRAILING", "IFCRAMP", "IFCRAMPFLIGHT"] {
            let was = guids(&t, class);
            assert!(!was.is_empty(), "{at} {class}");
            assert_eq!(was.len(), count(&t, class), "{at} {class}");
            assert_eq!(was, guids(&t2, class), "{at} {class}");
        }
        if schema == IfcSchema::Ifc4 {
            for kind in ["stair", "railing", "ramp"] {
                assert_eq!(types(&back, kind), types(&src, kind), "{at} {kind}");
            }
        }
    }
}

#[test]
fn a_storey_renamed_in_the_file_is_still_the_top_of_its_stairs_and_ramps() {
    let t = export_ifc(&every_shape()).unwrap();
    // another program renames the storeys and leaves the data of the stairs as it is
    let t: String = t
        .lines()
        .map(|l| if l.contains("=IFCBUILDINGSTOREY(") { l.replace(",'L2',", ",'Upper',").replace(",'L1.5',", ",'Dock',") } else { l.into() } + "\n")
        .collect();
    assert!(t.contains(",'Upper',") && t.contains(",'Dock',"));
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!((rep.stairs, rep.ramps, rep.meshes), (5, 2, 0));
    for id in ids(&back, "stair") {
        assert_eq!(level_name(&back, back.stair(id).unwrap().top_level), "Upper");
    }
    let tops: Vec<_> = ids(&back, "ramp").iter().map(|r| back.ramp(*r).unwrap().top_level.map(|l| level_name(&back, l))).collect();
    assert_eq!(tops, [Some("Dock".to_string()), None]);
}
