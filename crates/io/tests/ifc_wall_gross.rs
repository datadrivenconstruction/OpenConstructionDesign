// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The gross volume of a wall is its net volume with the openings filled, whatever its top.

use ddc_io::ifc::{export_ifc_with, IfcOptions};
use ddc_model::{ColumnSpec, LayerSpec, MemberShape, Model, OpeningSpec, RoofKind, RoofSpec, WallSpec};

/// Net and gross volume of every wall of `m`, in the order of the file.
fn all_volumes(m: &Model) -> Vec<(f64, f64)> {
    let (t, _) = export_ifc_with(m, &IfcOptions::default()).unwrap();
    let value = |line: &str, name: &str| -> f64 {
        let (_, rest) = line.split_once(&format!("IFCQUANTITYVOLUME('{name}',")).unwrap_or_else(|| panic!("{name}: {line}"));
        rest.split(',').nth(2).unwrap().parse().unwrap()
    };
    // a wall writes its volumes right after its net side area
    let lines: Vec<&str> = t.lines().collect();
    let at = (0..lines.len()).filter(|&i| lines[i].contains("'NetSideArea'"));
    at.map(|i| (value(lines[i + 1], "NetVolume"), value(lines[i + 2], "GrossVolume"))).collect()
}

/// Net and gross volume of the first wall.
fn volumes(m: &Model) -> (f64, f64) {
    all_volumes(m)[0]
}

/// Takeoff volume stated for a wall, where it is not the net volume.
fn takeoff(m: &Model) -> Option<f64> {
    let (t, _) = export_ifc_with(m, &IfcOptions::default()).unwrap();
    let line = t.lines().find(|l| l.contains("IFCQUANTITYVOLUME('TakeoffVolume',"))?;
    line.rsplit(',').nth(1)?.parse().ok()
}

/// A wall 6 m long drawn 3 m high, 0.3 m thick, with a window of 1.2 x 1.5 m.
fn wall() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2), layer("Insulation", 0.1)]).unwrap();
    let spec = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_wall(&spec).unwrap();
    let o = OpeningSpec { along: 2.4, width: 1.2, sill: 0.9, height: 1.5, kind: "window".into() };
    m.add_opening(w, &o).unwrap();
    (m, w)
}

fn check(m: &Model, what: &str, face: f64) {
    let (net, gross) = volumes(m);
    assert!((gross - face * 0.3).abs() < 1e-6, "{what}: gross {gross}, not {}", face * 0.3);
    assert!((gross - net - 1.8 * 0.3).abs() < 1e-6, "{what}: gross {gross}, net {net}");
}

#[test]
fn a_gable_wall_has_the_gross_volume_of_its_gable() {
    let (mut m, w) = wall();
    check(&m, "flat top", 18.0);
    m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (3.0, 5.0), (6.0, 3.0)])).unwrap();
    check(&m, "gable above the drawn height", 24.0);
    m.set_wall_top_profile(w, Some(&[(0.0, 2.5), (6.0, 2.5)])).unwrap();
    check(&m, "trimmed below the drawn height", 15.0);
}

#[test]
fn a_raised_bottom_is_not_in_the_gross_volume() {
    let (mut m, w) = wall();
    let p = ddc_geom::sketch::ElevationProfile {
        outer: vec![(0.0, 0.5), (0.5, 0.0), (6.0, 0.0), (6.0, 3.0), (0.0, 3.0)],
        holes: vec![],
    };
    m.set_wall_profile(w, Some(&p)).unwrap();
    check(&m, "corner cut off", 18.0 - 0.125);
}

#[test]
fn a_column_stays_in_the_gross_volume_of_a_trimmed_wall() {
    let (mut m, w) = wall();
    m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (3.0, 5.0), (6.0, 3.0)])).unwrap();
    column_stays(m, w, 24.0);
}

#[test]
fn a_column_stays_in_the_gross_volume_of_a_plain_wall() {
    let (m, w) = wall();
    column_stays(m, w, 18.0);
}

/// A column joined to the wall cuts its body and lowers the net volume; one without a join lowers
/// the takeoff volume stated beside it. The gross volume never changes.
fn column_stays(mut m: Model, w: i64, face: f64) {
    let (net, gross) = volumes(&m);
    assert!((gross - face * 0.3).abs() < 1e-6, "{gross}");
    let level: i64 = m.sql().query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
    let top = m.add_level("L2", 3.0).unwrap();
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.2, h: 0.2 }, "concrete").unwrap();
    let column = ColumnSpec {
        level,
        top_level: Some(top),
        member_type,
        structural: true,
        at: (1.0, 0.0),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    };
    let c = m.add_column(&column).unwrap();
    for joined in [false, true] {
        if joined {
            m.join_geometry(("col", c), ("wall", w)).unwrap();
        }
        let (stated, now) = volumes(&m);
        let beside = takeoff(&m);
        let less = if joined { stated } else { beside.expect("no takeoff volume") };
        assert!(less < net - 0.01, "joined {joined}: the column takes nothing out of the wall: {less}, {net}");
        assert_eq!(beside.is_some(), !joined, "{beside:?}");
        assert!(joined || (stated - net).abs() < 1e-6, "the body is not cut: {stated}, {net}");
        assert!((now - gross).abs() < 1e-6, "joined {joined}: gross {now} with the column, {gross} without");
    }
}

/// An undo can leave an opening above its wall; the level cannot be measured then.
#[test]
fn an_opening_outside_its_wall_does_not_stop_the_export() {
    let (mut m, w) = wall();
    m.set_wall_top_profile(w, Some(&[(0.0, 3.0), (3.0, 5.0), (6.0, 3.0)])).unwrap();
    let (level, wall_type) = m
        .sql()
        .query_row("SELECT level, wtype FROM wall WHERE id=?1", [w], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    let spec = WallSpec { a: (0.0, 5.0), b: (6.0, 5.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let flat = m.add_wall(&spec).unwrap();
    let o = OpeningSpec { along: 2.0, width: 1.0, sill: 0.9, height: 1.0, kind: "window".into() };
    m.add_opening(flat, &o).unwrap();
    m.sql().execute("UPDATE opening SET sill=2.5 WHERE wall=?1", [flat]).unwrap();
    check(&m, "gable beside it", 24.0);
}

#[test]
fn walls_under_a_lined_roof_and_trimmed_arcs_have_no_less_gross_than_net() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.24), layer("Plaster", 0.02)]).unwrap();
    let spec = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let ids = m
        .add_walls(&[
            spec((0.0, 0.0), (10.0, 0.0)),
            spec((10.0, 0.0), (10.0, 8.0)),
            spec((10.0, 8.0), (0.0, 8.0)),
            spec((0.0, 8.0), (0.0, 0.0)),
        ])
        .unwrap();
    let layers = [layer("Tiles", 0.05), layer("Rafters", 0.15), layer("Gypsum board", 0.02)];
    let slab_type = m.add_slab_type("Roof", &layers).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let arc = m.add_arc_wall(&spec((20.0, 0.0), (26.0, 0.0)), 0.3).unwrap();
    let len = m.wall_length(arc).unwrap();
    m.set_wall_top_profile(arc, Some(&[(0.0, 2.5), (len / 2.0, 4.0), (len, 2.5)])).unwrap();
    let cores: i64 = m.sql().query_row("SELECT COUNT(top_core) FROM wall", [], |r| r.get(0)).unwrap();
    assert!(cores > 0, "no wall has a core with its own top");
    for v in all_volumes(&m) {
        assert!((v.1 - v.0).abs() < 1e-6, "without openings gross is net: {v:?}");
    }
    for w in [ids[1], arc] {
        let o = OpeningSpec { along: 2.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() };
        m.add_opening(w, &o).unwrap();
    }
    for v in all_volumes(&m).iter().filter(|v| (v.1 - v.0).abs() > 1e-6) {
        assert!((v.1 - v.0 - 1.2 * 0.26).abs() < 0.02, "the window is the difference: {v:?}");
    }
}
