// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{LayerSpec, OpeningSpec, RoomSpec, WallSpec};
use rusqlite::types::Value;

const TOL: f64 = 1e-6;

struct Fx {
    m: Model,
    lv: i64,
    wt: i64,
}

/// One level, a 0.2 m wall type of material "C", design temperatures -10/20 and 32/24 degC.
fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    for (k, v) in [
        ("outdoor.heating_temp", -10.0),
        ("indoor.heating_temp", 20.0),
        ("outdoor.cooling_temp", 32.0),
        ("indoor.cooling_temp", 24.0),
    ] {
        m.set_hvac_value(k, Some(v)).unwrap();
    }
    Fx { m, lv, wt }
}

impl Fx {
    fn wall(&mut self, a: (f64, f64), b: (f64, f64)) -> i64 {
        let s = WallSpec { a, b, level: self.lv, base_offset: 0.0, height: 3.0, wall_type: self.wt, offset0: None };
        self.m.add_wall(&s).unwrap()
    }
    fn walls(&mut self, c: &[(f64, f64)]) -> Vec<i64> {
        (0..c.len()).map(|k| self.wall(c[k], c[(k + 1) % c.len()])).collect()
    }
    fn room(&mut self, at: (f64, f64), number: &str) -> i64 {
        let s = RoomSpec { level: self.lv, name: "R".into(), number: number.into(), point: at, height: 3.0 };
        self.m.add_room(&s).unwrap()
    }
    fn one(&self, room: i64) -> (LoadBasis, RoomLoad) {
        let (b, ls) = self.m.room_loads(Some(&[room])).unwrap();
        (b, ls.into_iter().next().unwrap())
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < TOL * a.abs().max(1.0)
}

fn names() -> LoadParamNames {
    LoadParamNames {
        heating: "Heating load".into(),
        cooling: "Cooling load".into(),
        heating_per_area: "Heating load per area".into(),
        outdoor_air: "Outdoor air".into(),
        review: "Engineer check".into(),
        group: "HVAC".into(),
    }
}

/// A 6 x 4 m box of 0.2 m walls: the room inside is 5.8 x 3.8, 3 m high, every wall outside.
#[test]
fn box_room_loses_through_every_part_by_the_formula() {
    let mut f = fx();
    f.walls(&[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)]);
    let r = f.room((3.0, 2.0), "1");
    let (b, l) = f.one(r);
    let (a, v) = (5.8 * 3.8, 5.8 * 3.8 * 3.0);
    assert!(close(l.area, a) && close(l.volume, v), "{} {}", l.area, l.volume);
    assert!(close(l.wall, 19.2 * 3.0), "{}", l.wall);
    assert_eq!((l.roof, l.ground), (l.area, l.area), "the only level has the roof and the ground");
    assert_eq!(l.people, 3.0, "10 m2 a person, rounded up");
    let oa = b.oa_person * 3.0 + b.oa_area * a;
    assert!(close(l.oa, oa));
    assert!(close(l.heat[0], b.u_wall.value * 57.6 * 30.0), "{} U {}", l.heat[0], b.u_wall.value);
    assert!(close(l.heat[3], b.u_roof.value * a * 30.0));
    assert!(close(l.heat[4], b.u_ground.value * a * 10.0), "ground at 10 degC");
    assert!(close(l.heat[5], 0.34 * oa.max(0.5 * v) * 30.0));
    assert_eq!((l.heat[1], l.heat[2]), (0.0, 0.0));
    assert!(close(l.cool[0], b.u_wall.value * 57.6 * (8.0 + 5.0)));
    assert!(close(l.cool[6], 5.0 * a), "equipment of a room of no kind");
    assert!(close(l.heating(), l.heat.iter().sum::<f64>()));
}

/// A south window: glass replaces wall, loses at the window U and lets in the south sun; the
/// same facade turned to the east by true north gets the east sun.
#[test]
fn window_glass_and_sun_by_true_orientation() {
    let mut f = fx();
    let ws = f.walls(&[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)]);
    let o = OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
    f.m.add_opening(ws[0], &o).unwrap();
    let d = OpeningSpec { along: 4.5, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    f.m.add_opening(ws[0], &d).unwrap();
    let r = f.room((3.0, 2.0), "1");
    let (b, l) = f.one(r);
    assert!(close(l.glass, 1.68) && close(l.door, 1.89), "{} {}", l.glass, l.door);
    assert!(close(l.wall, 57.6 - 1.68 - 1.89), "{}", l.wall);
    assert!(close(l.heat[1], b.u_window.value * 1.68 * 30.0));
    assert!(close(l.heat[2], 1.8 * 1.89 * 30.0));
    let south = 1.68 * b.g_window * 0.6 * 400.0;
    assert!(close(l.cool[2], south), "{} vs {south}", l.cool[2]);
    // true north 90 degrees counter-clockwise from plan +Y: plan south faces true east
    let mut site = f.m.site().unwrap();
    site.north_deg = 90.0;
    f.m.set_site(&site).unwrap();
    let (_, l) = f.one(r);
    assert!(close(l.cool[2], 1.68 * b.g_window * 0.6 * 450.0), "{}", l.cool[2]);
    // south of the equator the sun stands in the north
    site.north_deg = 0.0;
    site.latitude = -33.9;
    f.m.set_site(&site).unwrap();
    let (_, l) = f.one(r);
    assert!(close(l.cool[2], 1.68 * b.g_window * 0.6 * 100.0), "{}", l.cool[2]);
}

/// Two rooms behind one wall lose nothing through it; a stair behind it is unheated: half the
/// difference, and the stair itself gets no load.
#[test]
fn inner_wall_to_a_room_and_to_a_stair() {
    let mut f = fx();
    f.walls(&[(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)]);
    f.wall((5.0, 0.0), (5.0, 4.0));
    let a = f.room((2.5, 2.0), "1");
    let s = f.room((7.5, 2.0), "2");
    let (b, l) = f.one(a);
    assert!(close(l.wall, (4.8 + 3.8 + 4.8) * 3.0), "{}", l.wall);
    let outside = b.u_wall.value * l.wall * 30.0;
    assert!(close(l.heat[0], outside));
    f.m.set_prop("room", s, "RoomKind", Some((Value::Text("Stair".into()), ""))).unwrap();
    let (_, l) = f.one(a);
    assert!(close(l.heat[0], outside + b.u_wall.value * 3.8 * 3.0 * 0.5 * 30.0), "{}", l.heat[0]);
    assert!(close(l.wall, (4.8 + 3.8 + 4.8) * 3.0), "the unheated side is no facade");
    let (_, st) = f.one(s);
    assert!(!st.conditioned && st.heating() == 0.0 && st.cooling() == 0.0);
    // an explicit IsExternal flag wins over what lies behind
    let inner = f.m.sql().query_row("SELECT max(id) FROM wall", [], |r| r.get::<_, i64>(0)).unwrap();
    f.m.set_prop("wall", inner, crate::WALL_IS_EXTERNAL_KEY, Some((Value::Integer(1), ""))).unwrap();
    let (_, l) = f.one(a);
    assert!(close(l.wall, (4.8 + 3.8 + 4.8 + 3.8) * 3.0), "{}", l.wall);
}

/// A wall type whose layers all have a conductivity gives its own U (ISO 6946).
#[test]
fn wall_u_from_its_layers() {
    let mut f = fx();
    f.m.db.execute("INSERT OR IGNORE INTO material(name) VALUES ('C')", []).unwrap();
    f.m.db.execute("UPDATE material SET conductivity=0.2 WHERE name='C'", []).unwrap();
    f.walls(&[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)]);
    let r = f.room((3.0, 2.0), "1");
    let (_, l) = f.one(r);
    let u = 1.0 / (0.13 + 0.2 / 0.2 + 0.04);
    assert!(close(l.heat[0], u * 57.6 * 30.0), "{} vs {}", l.heat[0], u * 57.6 * 30.0);
}

/// A room on a level above covers the room below: no roof below, no ground above.
#[test]
fn upper_room_covers_the_lower_one() {
    let mut f = fx();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    f.walls(&c);
    let r0 = f.room((3.0, 2.0), "1");
    f.lv = f.m.add_level("L2", 3.0).unwrap();
    f.walls(&c);
    let r1 = f.room((3.0, 2.0), "2");
    let (_, l0) = f.one(r0);
    let (_, l1) = f.one(r1);
    assert_eq!((l0.roof, l0.ground > 0.0), (0.0, true));
    assert_eq!((l1.roof > 0.0, l1.ground), (true, 0.0));
}

/// The results are room parameters made on first use, all in one undo step; a second run reuses
/// them, a locked room keeps its value and is named.
#[test]
fn written_as_room_parameters_in_one_undo_step() {
    let mut f = fx();
    f.walls(&[(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)]);
    f.wall((5.0, 0.0), (5.0, 4.0));
    let a = f.room((2.5, 2.0), "1");
    let b = f.room((7.5, 2.0), "2");
    assert!(f.m.param_by_name("Heating load").unwrap().is_none());
    let w = f.m.write_room_loads(&names(), None).unwrap();
    assert_eq!(w.rooms.len(), 2);
    assert!(w.locked.is_empty());
    let heat = f.m.param_by_name("Heating load").unwrap().unwrap();
    assert_eq!(heat.spec.unit, "W");
    assert_eq!(heat.spec.categories, ["room"]);
    let got = f.m.param_value(heat.id, "room", a).unwrap().and_then(|v| v.as_f64()).unwrap();
    assert!((got - w.rooms[0].heating()).abs() <= 0.05, "{got} {}", w.rooms[0].heating());
    // a renamed parameter is found again by its guid, not made twice
    let mut spec = heat.spec.clone();
    spec.name = "Heizlast".into();
    f.m.edit_param(heat.id, &spec).unwrap();
    f.m.set_param_lock(&[("room", b, "Heizlast")]).unwrap();
    f.m.set_hvac_value("outdoor.heating_temp", Some(-20.0)).unwrap();
    let before_b = f.m.param_value(heat.id, "room", b).unwrap();
    let n = f.m.params().unwrap().len();
    let w2 = f.m.write_room_loads(&names(), None).unwrap();
    assert_eq!(f.m.params().unwrap().len(), n);
    assert_eq!(w2.locked, [b]);
    assert_eq!(f.m.param_value(heat.id, "room", b).unwrap(), before_b, "locked: unchanged");
    let now = f.m.param_value(heat.id, "room", a).unwrap().and_then(|v| v.as_f64()).unwrap();
    assert!(now > got, "colder outside, more load: {now} {got}");
    f.m.undo().unwrap();
    let back = f.m.param_value(heat.id, "room", a).unwrap().and_then(|v| v.as_f64()).unwrap();
    assert_eq!(back, got, "one undo brings the earlier run back");
}

#[test]
fn no_enclosed_room_is_a_clear_refusal() {
    let mut f = fx();
    let e = f.m.write_room_loads(&names(), None).unwrap_err().to_string();
    assert!(e.contains("place rooms first"), "{e}");
    assert!(f.m.params().unwrap().is_empty());
}
