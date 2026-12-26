// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The volume of a room under a roof ends at the roof's underside; its area and the rooms without
//! a roof stay as they were.

use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::v2;

use crate::{LayerSpec, Model, OpeningHost, RoofKind, RoofSpec, RoomSpec, WallSpec};

/// Roof build-up, m.
const T: f64 = 0.2;
/// Clear size of the house: axes 10 × 8, walls 0.2.
const AREA: f64 = 9.8 * 7.8;

struct House {
    m: Model,
    level: i64,
    stype: i64,
    room: i64,
}

fn house(h: f64) -> House {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 1.5).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let stype = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2)]).unwrap();
    let p = rect(10.0, 8.0);
    for i in 0..4 {
        m.add_wall(&WallSpec { a: p[i], b: p[(i + 1) % 4], level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    }
    let room = m.add_room(&RoomSpec { level, name: "Attic".into(), number: "1".into(), point: (5.0, 4.0), height: h }).unwrap();
    House { m, level, stype, room }
}

fn rect(w: f64, d: f64) -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)]
}

fn slopes(ring: Vec<(f64, f64)>, slopes: [Option<f64>; 4]) -> RoofKind {
    RoofKind::Footprint { ring, slopes: slopes.to_vec(), mansard: None }
}

fn gable(deg: f64) -> RoofKind {
    slopes(rect(10.0, 8.0), [Some(deg), None, Some(deg), None])
}

impl House {
    fn spec(&self, kind: RoofKind) -> RoofSpec {
        RoofSpec { level: self.level, slab_type: self.stype, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }
    }

    fn roof(&mut self, kind: RoofKind) -> i64 {
        let s = self.spec(kind);
        self.m.add_roof(&s).unwrap()
    }

    fn volume(&self) -> f64 {
        let q = self.m.room_quantities(self.room).unwrap().unwrap();
        assert!((q.area - AREA).abs() < 1e-9, "the area stays the floor area: {}", q.area);
        q.volume
    }

    /// The volume by a fine grid of heights, each from the undersides of `roofs`.
    fn sampled(&self, roofs: &[i64], h: f64) -> f64 {
        let g: Vec<_> = roofs.iter().map(|&r| self.m.roof_geometry(r).unwrap()).collect();
        let n = 500;
        let mut sum = 0.0;
        for i in 0..n {
            for j in 0..n {
                let p = v2(0.1 + 9.8 * (i as f64 + 0.5) / n as f64, 0.1 + 7.8 * (j as f64 + 0.5) / n as f64);
                sum += g.iter().filter_map(|g| g.underside_at(p, T)).map(|z| (z - 1.5).max(0.0)).fold(h, f64::min);
            }
        }
        sum * AREA / (n * n) as f64
    }
}

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} vs {b}");
}

/// Underside of the gable over the wall axis and its rise per metre.
fn eave(deg: f64) -> (f64, f64) {
    let a = deg.to_radians();
    (3.0 - T / a.cos(), a.tan())
}

#[test]
fn a_tall_room_under_a_gable_ends_at_the_roof() {
    let mut f = house(6.0);
    assert_eq!(f.volume(), prism_of_6(), "no roof yet: the prism");
    f.roof(gable(35.0));
    let (z, k) = eave(35.0);
    near(f.volume(), AREA * (z + k * 2.05), 1e-6, "mean of the height from 0.1 to 4 m behind the axis");
}

/// The prism as it was computed before: the area measured times the height.
fn prism_of_6() -> f64 {
    let f = house(6.0);
    let q = f.m.room_quantities(f.room).unwrap().unwrap();
    q.area * 6.0
}

#[test]
fn a_room_with_a_flat_ceiling_loses_only_the_low_strips() {
    let mut f = house(3.0);
    f.roof(gable(35.0));
    let (z, k) = eave(35.0);
    // the slope is below 3 m from 0.1 to `y` behind the axis, at both eaves
    let y = (3.0 - z) / k;
    let strip = 0.5 * k * (y - 0.1).powi(2);
    near(f.volume(), AREA * 3.0 - 2.0 * 9.8 * strip, 1e-6, "two wedges are missing");
}

#[test]
fn hip_shed_and_mansard_roofs() {
    let shed = slopes(rect(10.0, 8.0), [Some(15.0), None, None, None]);
    let mut f = house(6.0);
    f.roof(shed);
    let (z, k) = eave(15.0);
    near(f.volume(), AREA * (z + k * 4.0), 1e-6, "shed");
    for (name, kind) in [
        ("hip", slopes(rect(10.0, 8.0), [Some(35.0); 4])),
        ("unequal gable", slopes(rect(10.0, 8.0), [Some(45.0), None, Some(25.0), None])),
        ("mansard", RoofKind::Footprint { ring: rect(10.0, 8.0), slopes: vec![Some(70.0); 4], mansard: Some((1.5, Some(25.0))) }),
    ] {
        let mut f = house(6.0);
        let r = f.roof(kind);
        let want = f.sampled(&[r], 6.0);
        near(f.volume(), want, 2e-3 * want, name);
        assert!(f.volume() < AREA * 6.0 - 10.0, "{name} takes a part");
    }
}

/// Where faces of unequal slope meet, their undersides run on to their own crossing, which is not
/// below the fold of the roof's top.
#[test]
fn rooms_under_unequal_slopes_end_at_the_mitred_underside() {
    let cos = |deg: f64| deg.to_radians().cos();
    let tan = |deg: f64| deg.to_radians().tan();
    // the lower of c + k·d and e + m·d, times the width p - q·d of the strip at d, from a to b
    let volume = |[c, k]: [f64; 2], [e, m]: [f64; 2], [p, q]: [f64; 2], a: f64, b: f64| {
        let part = |c: f64, k: f64, a: f64, b: f64| {
            let f = |d: f64| c * p * d + (k * p - c * q) * d * d / 2.0 - k * q * d * d * d / 3.0;
            f(b) - f(a)
        };
        let s = (e - c) / (k - m);
        assert!(a < s && s < b && k > m, "the planes cross in the room");
        part(c, k, a, s) + part(e, m, s, b)
    };
    // d is the distance from the nearest eave; the rectangle at d is 2·(10 - 2d) + 2·(8 - 2d) around
    let fold = 1.5 / tan(70.0);
    let steep = [3.0 - T / cos(70.0), tan(70.0)];
    let flat = [4.5 - fold * tan(25.0) - T / cos(25.0), tan(25.0)];
    let mansard = RoofKind::Footprint { ring: rect(10.0, 8.0), slopes: vec![Some(70.0); 4], mansard: Some((1.5, Some(25.0))) };
    // d is the distance from the steep eave, the strip is as long as the room
    let near_side = [3.0 - T / cos(45.0), 1.0];
    let far_side = [3.0 - T / cos(25.0) + 8.0 * tan(25.0), -tan(25.0)];
    let gable = slopes(rect(10.0, 8.0), [Some(45.0), None, Some(25.0), None]);
    for (name, kind, want) in [
        ("mansard", mansard, volume(steep, flat, [36.0, 8.0], 0.1, 4.0)),
        ("unequal gable", gable, volume(near_side, far_side, [9.8, 0.0], 0.1, 7.9)),
    ] {
        let mut f = house(6.0);
        f.roof(kind);
        near(f.volume(), want, 1e-6, name);
        let body = f.m.room_bodies(f.level).unwrap().remove(&f.room).flatten().unwrap();
        assert!(body.is_watertight(), "{name}: the body is open");
        near(body.volume(), want, 1e-4, &format!("{name}, the body"));
    }
}

#[test]
fn an_opening_in_the_roof_keeps_the_height_and_a_second_roof_covers_it() {
    let mut f = house(6.0);
    let r = f.roof(gable(35.0));
    let whole = f.volume();
    let p = [v2(4.0, 1.0), v2(6.0, 1.0), v2(6.0, 3.0), v2(4.0, 3.0)];
    let sk = Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() };
    f.m.add_host_opening(OpeningHost::Roof(r), &sk, true).unwrap();
    let open = f.volume();
    let (z, k) = eave(35.0);
    near(open - whole, 4.0 * (6.0 - z - 2.0 * k), 1e-6, "no roof in the opening: the room keeps its height");
    // the dormer's own roof, flat enough to cover the opening only
    let ring = vec![(4.0, 1.0), (6.0, 1.0), (6.0, 3.0), (4.0, 3.0)];
    let mut s = f.spec(slopes(ring, [Some(10.0), None, None, None]));
    (s.offset, s.overhang) = (4.6, 0.0);
    let d = f.m.add_roof(&s).unwrap();
    let want = f.sampled(&[r, d], 6.0);
    near(f.volume(), want, 2e-3 * want, "under the dormer roof");
    assert!(f.volume() < open - 1.0);
}

#[test]
fn a_roof_over_a_part_of_the_room_and_one_below_it() {
    let mut f = house(4.0);
    let ring = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 8.0), (0.0, 8.0)];
    let mut s = f.spec(slopes(ring, [Some(10.0), None, None, None]));
    (s.offset, s.overhang) = (2.0, 0.0);
    let r = f.m.add_roof(&s).unwrap();
    let want = f.sampled(&[r], 4.0);
    near(f.volume(), want, 2e-3 * want, "half under a roof");
    f.m.delete_roof(r).unwrap();
    let plain = f.volume();
    // a roof of the storey below: the room stands on it
    s.offset = -4.0;
    f.m.add_roof(&s).unwrap();
    assert_eq!(f.volume(), plain);
}

#[test]
fn the_volume_follows_the_roof_and_its_undo() {
    let mut f = house(6.0);
    let plain = f.volume();
    let r = f.roof(gable(35.0));
    let v35 = f.volume();
    f.m.update_roof(r, &f.spec(gable(20.0))).unwrap();
    let (z, k) = eave(20.0);
    near(f.volume(), AREA * (z + k * 2.05), 1e-6, "flatter roof");
    f.m.undo().unwrap();
    assert_eq!(f.volume(), v35, "undo of the slope");
    f.m.delete_roof(r).unwrap();
    assert_eq!(f.volume(), plain, "without the roof");
    f.m.undo().unwrap();
    // an edit of the room alone recomputes its level with the same roofs
    let mut s = RoomSpec { level: f.level, name: "Attic".into(), number: "2".into(), point: (5.0, 4.0), height: 6.0 };
    f.m.update_room(f.room, &s).unwrap();
    assert_eq!(f.volume(), v35);
    s.height = 9.0;
    f.m.update_room(f.room, &s).unwrap();
    near(f.volume(), v35, 1e-6, "the ridge is lower than both heights");
}

/// The stored wall and room quantities are what a full recompute gives.
fn settled(f: &House, what: &str) {
    let read = || ["SELECT * FROM wall_qty ORDER BY 1, 2", "SELECT * FROM room_qty ORDER BY 1"].map(|q| rows(&f.m, q));
    let stored = read();
    crate::regenerate(f.m.sql()).unwrap();
    for (a, b) in stored.iter().zip(&read()) {
        assert_eq!(a.len(), b.len(), "{what}");
        for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
            match (x, y) {
                (rusqlite::types::Value::Real(x), rusqlite::types::Value::Real(y)) => near(*x, *y, 1e-6, what),
                _ => assert_eq!(x, y, "{what}"),
            }
        }
    }
}

#[test]
fn a_room_under_a_dome() {
    use crate::{FreeformSpec, ShellKind, ShellLayer, ShellSide};
    use ddc_geom::nurbs::{dome, Trim};
    let (r, rise) = (7.0f64, 3.0f64);
    let mut f = house(6.0);
    let spec = FreeformSpec {
        level: f.level,
        name: "Dome".into(),
        material: String::new(),
        surface: dome(ddc_geom::v3(5.0, 4.0, 2.0), r, rise).unwrap(),
        thickness: 0.0,
        side: ShellSide::Normal,
        trim: Trim::default(),
        origin: "points".into(),
    };
    let host = f.m.add_freeform(&spec).unwrap();
    let layers = vec![ShellLayer { name: "Cover".into(), material: "Cover".into(), thickness: T }];
    let s = f.m.shell_on_host(host, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Dome roof").unwrap();
    let plain = f.volume();
    let id = f.m.add_shell_elem(&s).unwrap();
    settled(&f, "dome added");
    // the cover lies on the surface: the room ends at the surface itself
    let rho = (r * r + rise * rise) / (2.0 * rise);
    let n = 400;
    let mut want = 0.0;
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (-4.9 + 9.8 * (i as f64 + 0.5) / n as f64, -3.9 + 7.8 * (j as f64 + 0.5) / n as f64);
            want += 2.0 + rise - rho + (rho * rho - x * x - y * y).sqrt();
        }
    }
    want *= AREA / (n * n) as f64;
    let under = f.volume();
    // the body for picking has fewer facets and is nearly the same
    let body = |b: std::collections::BTreeMap<i64, Option<ddc_geom::mesh::Mesh>>| b[&f.room].clone().unwrap();
    let (fine, rough) = (body(f.m.room_bodies(f.level).unwrap()), body(f.m.room_bodies_rough(f.level).unwrap()));
    near(fine.volume(), under, 1e-3 * under, "the body");
    near(rough.volume(), under, 3e-2 * under, "the body for picking");
    assert!(rough.triangles.len() * 2 < fine.triangles.len(), "{} of {}", rough.triangles.len(), fine.triangles.len());
    near(under, want, 4e-3 * want, "dome");
    f.m.delete_shell_elem(id).unwrap();
    near(f.volume(), plain, 1e-9, "without the dome");
    settled(&f, "dome deleted");
    f.m.undo().unwrap();
    near(f.volume(), under, 1e-9, "the dome is back");
    let mut thick = s.clone();
    thick.side = ShellSide::Reverse;
    f.m.update_shell_elem(id, &thick).unwrap();
    let lower = under - f.volume();
    assert!(lower > AREA * T && lower < 1.2 * AREA * T, "the build-up turned inwards takes its thickness: {lower}");
    settled(&f, "dome turned");
    // the surface itself is edited: the roof on it follows, and so does the room
    let before = f.volume();
    let mut flat = f.m.freeform(host).unwrap();
    flat.surface = dome(ddc_geom::v3(5.0, 4.0, 1.0), r, rise).unwrap();
    f.m.update_freeform(host, &flat).unwrap();
    near(before - f.volume(), AREA, 1e-6, "a surface one metre lower");
    settled(&f, "surface edited");
}

/// The stored volumes as 2.1.1 computed them: area times height, without this version's mark.
fn as_before(db: &rusqlite::Connection) {
    db.execute_batch(
        "UPDATE room_qty SET volume=area*(SELECT height FROM room WHERE id=room_qty.room); PRAGMA user_version=0",
    )
    .unwrap();
}

type Rows = Vec<Vec<rusqlite::types::Value>>;

fn rows(m: &Model, sql: &str) -> Rows {
    let mut st = m.sql().prepare(sql).unwrap();
    let n = st.column_count();
    st.query_map([], |r| (0..n).map(|i| r.get(i)).collect()).unwrap().collect::<Result<_, _>>().unwrap()
}

const VOLUMES: &str = "SELECT room, volume FROM room_qty ORDER BY room";
const REST: [&str; 4] = [
    "SELECT room, area, perimeter, rings FROM room_qty ORDER BY room",
    "SELECT * FROM wall_qty ORDER BY 1, 2",
    "SELECT * FROM roof_qty ORDER BY 1, 2",
    "SELECT * FROM op ORDER BY seq",
];

/// A house with a gable and, on the same level, a house without a roof.
fn two_houses() -> (House, i64) {
    let mut f = house(6.0);
    f.roof(gable(35.0));
    let wall_type = f.m.add_wall_type("W2", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let p: Vec<_> = rect(5.0, 4.0).iter().map(|p| (p.0 + 30.0, p.1)).collect();
    for i in 0..4 {
        let w = WallSpec { a: p[i], b: p[(i + 1) % 4], level: f.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        f.m.add_wall(&w).unwrap();
    }
    let r = RoomSpec { level: f.level, name: "Shed".into(), number: "2".into(), point: (32.0, 2.0), height: 3.0 };
    let open = f.m.add_room(&r).unwrap();
    (f, open)
}

#[test]
fn a_project_of_an_older_version_opens_with_the_new_volumes_and_nothing_else_changed() {
    let (f, open) = two_houses();
    let want = f.volume();
    let plain = f.m.room_quantities(open).unwrap().unwrap().volume;
    as_before(f.m.sql());
    near(f.volume(), AREA * 6.0, 1e-9, "the old figure");
    let before = REST.map(|q| rows(&f.m, q));
    let mut m = Model::from_bytes(&f.m.to_bytes().unwrap()).unwrap();
    let vol = |m: &Model, r: i64| m.room_quantities(r).unwrap().unwrap().volume;
    near(vol(&m, f.room), want, 1e-9, "right as it opens");
    assert_eq!(vol(&m, open), plain, "no roof: the same bits");
    assert_eq!(REST.map(|q| rows(&m, q)), before, "quantities and the undo history stay");
    // the journal of changes starts at the head: not one row was written since it began
    assert!(m.changes_since(m.change_head() - 1).all, "opening is no edit");
    // the first edit recomputes everything and gives the same
    m.add_level("L1", 9.0).unwrap();
    near(vol(&m, f.room), want, 1e-9, "after an edit");
    m.undo().unwrap();
    near(vol(&m, f.room), want, 1e-9, "after its undo");
}

/// A renewal that cannot be written keeps nobody from the project.
#[test]
fn a_project_opens_with_its_old_volumes_when_they_cannot_be_renewed() {
    let (f, _) = two_houses();
    as_before(f.m.sql());
    f.m.sql()
        .execute_batch("CREATE TRIGGER stop BEFORE UPDATE ON room_qty BEGIN SELECT RAISE(ABORT, 'no'); END")
        .unwrap();
    let m = Model::from_bytes(&f.m.to_bytes().unwrap()).unwrap();
    near(m.room_quantities(f.room).unwrap().unwrap().volume, AREA * 6.0, 1e-9, "the figure it has");
}

#[test]
fn tables_this_version_computed_are_not_touched_at_opening() {
    let (f, _) = two_houses();
    // a wrong figure under a valid mark shows whether anything was written
    f.m.sql().execute("UPDATE room_qty SET volume=1.0 WHERE room=?1", [f.room]).unwrap();
    let m = Model::from_bytes(&f.m.to_bytes().unwrap()).unwrap();
    assert_eq!(m.room_quantities(f.room).unwrap().unwrap().volume, 1.0);
}

#[test]
#[allow(clippy::permissions_set_readonly_false)]
fn a_project_that_cannot_be_written_reads_the_new_volumes() {
    let (f, _) = two_houses();
    let right = rows(&f.m, VOLUMES);
    as_before(f.m.sql());
    let old = rows(&f.m, VOLUMES);
    let p = std::env::temp_dir().join(format!("ddc_room_roof_{}.ddc", std::process::id()));
    std::fs::write(&p, f.m.to_bytes().unwrap()).unwrap();
    let lock = |on: bool| {
        let mut a = std::fs::metadata(&p).unwrap().permissions();
        a.set_readonly(on);
        std::fs::set_permissions(&p, a).unwrap();
    };
    lock(true);
    let bytes = std::fs::read(&p).unwrap();
    let m = Model::open(p.to_str().unwrap()).unwrap();
    let read_only = m.sql().is_readonly(rusqlite::MAIN_DB).unwrap();
    let copy = m.worker_copy().unwrap().open().unwrap();
    let problems = m.check_integrity().map(|v| v.len());
    let volumes = |v: &Rows| -> Vec<f64> {
        v.iter().map(|r| if let rusqlite::types::Value::Real(x) = r[1] { x } else { panic!("no number") }).collect()
    };
    let (got, copied) = (rows(&m, VOLUMES), rows(&copy, VOLUMES));
    drop((m, copy));
    let same = std::fs::read(&p).unwrap() == bytes;
    lock(false);
    std::fs::remove_file(&p).unwrap();
    assert!(read_only && same, "the file is only read: {read_only} {same}");
    assert_eq!(problems.unwrap(), f.m.check_integrity().unwrap().len(), "the check of the model runs on it");
    assert_ne!(right, old);
    for v in [got, copied] {
        for (a, b) in volumes(&v).iter().zip(volumes(&right)) {
            near(*a, b, 1e-9, "read-only project and its copy");
        }
    }
}
