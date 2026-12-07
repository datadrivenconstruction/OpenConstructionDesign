// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Writes a small storey with an area plan for screenshots: `din277_demo <out.ddc>`.
use ddc_model::din277::set_op;
use ddc_model::{Din277, LayerSpec, Model, RoomSpec, WallSpec};
use ddc_ops::{Actor, Envelope, Group};

fn main() {
    let out = std::env::args().nth(1).expect("output path");
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("Ground floor", 0.0).unwrap();
    let ext = m.add_wall_type("Outer", &[LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
    let int = m.add_wall_type("Inner", &[LayerSpec { material: "Gypsum".into(), thickness: 0.12 }]).unwrap();
    let w = |a: (f64, f64), b: (f64, f64), t: i64| WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    let c = [(0.0, 0.0), (14.0, 0.0), (14.0, 9.0), (0.0, 9.0)];
    let mut specs: Vec<WallSpec> = (0..4).map(|k| w(c[k], c[(k + 1) % 4], ext)).collect();
    specs.push(w((5.0, 0.0), (5.0, 9.0), int));
    specs.push(w((9.0, 0.0), (9.0, 9.0), int));
    specs.push(w((5.0, 4.0), (9.0, 4.0), int));
    specs.push(w((9.0, 5.0), (14.0, 5.0), int));
    specs.push(w((0.0, 5.5), (5.0, 5.5), int));
    m.add_walls(&specs).unwrap();
    let mut room = |name: &str, n: &str, p: (f64, f64)| {
        m.add_room(&RoomSpec { level: lv, name: name.into(), number: n.into(), point: p, height: 3.0 }).unwrap()
    };
    let living = room("Living room", "01", (2.5, 2.5));
    room("Bath", "02", (2.5, 7.0));
    room("Corridor", "03", (7.0, 2.0));
    room("Office", "04", (7.0, 6.5));
    let plant = room("Plant room", "05", (11.5, 2.5));
    let store = room("Storage", "06", (11.5, 7.0));
    for (r, c) in [(living, Din277::Nuf1), (plant, Din277::Tf), (store, Din277::Nuf4)] {
        let mut e = Envelope::new(Actor::User, "din277");
        e.groups = vec![Group { id: 1, title: "din277".into(), ops: vec![set_op(&[r], Some(c))], depends_on: vec![], why: String::new() }];
        m.apply_envelope(&e).unwrap();
    }
    m.set_area_plan(lv, true).unwrap();
    // area boundaries: each cuts an area off the living room and the office
    m.add_room_sep(&ddc_model::SepSpec { level: lv, a: (0.0, 3.5), b: (5.0, 3.5) }).unwrap();
    m.add_room_sep(&ddc_model::SepSpec { level: lv, a: (7.5, 4.0), b: (7.5, 9.0) }).unwrap();
    assert_eq!(m.area_rooms(Some(lv)).unwrap().len(), 8, "two areas split off");
    m.snapshot_to(&out).unwrap();
    println!("{}", serde_json::to_string(&m.area_plan_report().unwrap().total.nrf()).unwrap());
}
