// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IfcSpace under a sloping roof: a closed body with the volume its quantities state, and the
//! room comes back with its height and volume.

use std::collections::HashMap;

use super::super::{export_ifc, export_ifc_with, import_ifc, validate_ifc, IfcOptions, IfcSchema};
use ddc_model::{LayerSpec, Model, RoofKind, RoofSpec, RoomSpec, WallSpec};

fn attic() -> (Model, i64) {
    attic_under(vec![Some(35.0), None, Some(35.0), None], None)
}

fn attic_under(slopes: Vec<Option<f64>>, mansard: Option<(f64, Option<f64>)>) -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 1.5).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2)]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    for i in 0..4 {
        m.add_wall(&WallSpec { a: ring[i], b: ring[(i + 1) % 4], level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    }
    let room = m.add_room(&RoomSpec { level, name: "Attic".into(), number: "1".into(), point: (5.0, 4.0), height: 6.0 }).unwrap();
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind: RoofKind::Footprint { ring, slopes, mansard } }).unwrap();
    (m, room)
}

fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c))).filter_map(|x| x.parse().ok()).collect()
}

/// Volume of the space body, and whether every edge is shared by two triangles.
fn body(t: &str) -> (f64, bool) {
    let lines: HashMap<&str, &str> = t.lines().filter_map(|l| l.split_once('=')).collect();
    let refs = |l: &str| l.split('#').skip(1).map(|x| format!("#{}", x.chars().take_while(char::is_ascii_digit).collect::<String>())).collect::<Vec<_>>();
    let find = |from: &str, name: &str| -> String {
        refs(from).into_iter().filter_map(|r| lines.get(r.as_str())).find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no {name} in {from}")).to_string()
    };
    let space = lines.values().find(|l| l.starts_with("IFCSPACE(")).unwrap();
    let set = find(&find(&find(space, "IFCPRODUCTDEFINITIONSHAPE"), "IFCSHAPEREPRESENTATION"), "IFCTRIANGULATEDFACESET");
    let p = numbers(&find(&set, "IFCCARTESIANPOINTLIST3D")["IFCCARTESIANPOINTLIST3D".len()..]);
    let p: Vec<&[f64]> = p.chunks(3).collect();
    let i: Vec<usize> = numbers(set.split_once(".T.,").unwrap().1).iter().map(|v| *v as usize - 1).collect();
    let mut edges: HashMap<(usize, usize), i32> = HashMap::new();
    let mut v = 0.0;
    for t in i.chunks(3) {
        let (a, b, c) = (p[t[0]], p[t[1]], p[t[2]]);
        v += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
        for k in 0..3 {
            *edges.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
            *edges.entry((t[(k + 1) % 3], t[k])).or_default() -= 1;
        }
    }
    (v / 6.0, edges.values().all(|&n| n == 0))
}

#[test]
fn a_space_under_a_gable_has_the_body_its_volume_states() {
    let (m, room) = attic();
    let a = 35f64.to_radians();
    let want = 9.8 * 7.8 * (3.0 - 0.2 / a.cos() + a.tan() * 2.05);
    let q = m.room_quantities(room).unwrap().unwrap();
    assert!((q.volume - want).abs() < 1e-6, "{} vs {want}", q.volume);
    let t = export_ifc(&m).unwrap();
    let rep = validate_ifc(t.as_bytes());
    assert!(rep.is_clean(), "{}", rep.brief(12));
    let (v, closed) = body(&t);
    assert!(closed && (v - want).abs() < 1e-3, "body {v} vs {want}, closed: {closed}");
    let (old, _) = export_ifc_with(&m, &IfcOptions { schema: IfcSchema::Ifc2x3, ..Default::default() }).unwrap();
    let rep = validate_ifc(old.as_bytes());
    assert!(rep.is_clean(), "{}", rep.brief(12));
    let read = |t: &str| -> (Model, f64, f64) {
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        let (h, v) = back
            .sql()
            .query_row("SELECT r.height, q.volume FROM room r JOIN room_qty q ON q.room=r.id", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        (back, h, v)
    };
    let (back, h, v) = read(&t);
    assert!((h - 6.0).abs() < 1e-6 && (v - want).abs() < 1e-3, "read back: height {h}, volume {v} vs {want}");
    let own = |t: &str| t.matches("'DDC_SpaceQuantities'").count();
    assert_eq!((own(&t), own(&export_ifc(&back).unwrap())), (1, 1), "the height is stated once, again after reading");
    // the body of another program is what it is, whatever height its quantities state
    let (_, h, _) = read(&t.replace("'DDC_SpaceQuantities'", "'Other'"));
    let ridge = 3.0 - 0.2 / a.cos() + a.tan() * 4.0;
    assert!((h - ridge).abs() < 1e-3, "height {h}, the body ends at {ridge}");
}

/// Under a mansard the room table, the figure in the file and the body are one number.
#[test]
fn a_space_under_a_mansard_has_the_volume_of_the_room_table() {
    let (m, room) = attic_under(vec![Some(70.0); 4], Some((1.5, Some(25.0))));
    let want = m.room_quantities(room).unwrap().unwrap().volume;
    let t = export_ifc(&m).unwrap();
    let rep = validate_ifc(t.as_bytes());
    assert!(rep.is_clean(), "{}", rep.brief(12));
    let (v, closed) = body(&t);
    assert!(closed && (v - want).abs() < 1e-3, "body {v} vs {want}, closed: {closed}");
    let stated = t.lines().filter(|l| l.contains("IFCQUANTITYVOLUME('NetVolume'") || l.contains("IFCQUANTITYVOLUME('GrossVolume'"));
    let stated: Vec<f64> = stated.filter_map(|l| numbers(l.split_once("Volume',").unwrap().1).last().copied()).collect();
    assert!(stated.iter().any(|s| (s - want).abs() < 1e-3), "no figure is {want}: {stated:?}");
}

/// The figure in the file and the body agree in an export right after opening a project whose
/// volumes an older version stored as area times height.
#[test]
fn an_old_project_exported_as_it_opens_states_the_volume_of_the_body() {
    let (m, room) = attic();
    m.sql()
        .execute_batch("UPDATE room_qty SET volume=area*(SELECT height FROM room WHERE id=room_qty.room); PRAGMA user_version=0")
        .unwrap();
    let old = m.room_quantities(room).unwrap().unwrap().volume;
    let m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let t = export_ifc(&m).unwrap();
    let (v, closed) = body(&t);
    let stated: Vec<f64> = t
        .lines()
        .filter(|l| l.contains("IFCQUANTITYVOLUME('NetVolume'") || l.contains("IFCQUANTITYVOLUME('GrossVolume'"))
        .filter_map(|l| numbers(l.split_once("Volume',").unwrap().1).last().copied())
        .collect();
    assert!(closed && v < old - 100.0, "body {v}, old figure {old}");
    assert!(stated.iter().any(|s| (s - v).abs() < 1e-3), "no figure equals the body {v}: {stated:?}");
    assert!(!stated.iter().any(|s| (s - old).abs() < 1e-3), "the old figure {old} is still stated: {stated:?}");
}
