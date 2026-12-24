// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Each door and window is in the IFC file once: the element that fills its opening has the body,
//! type and properties of the component placed in the opening.

use ddc_io::ifc::{import_ifc, IfcSchema, StepFile, Value};
use ddc_model::{
    CompHost, CompSpec, CurtainSpec, GridLines, LayerSpec, Lean, Model, MullionSection, OpeningSpec, PanelKind, PanelSpec,
    SlabSpec, Swing, Target, WallSpec,
};

#[path = "data/once.rs"]
mod once;

const DOORS: [&str; 6] = [
    "Single Swing Door", "Double Swing Door", "Sliding Door", "Pocket Door", "Folding Door", "Glazed Entrance Door",
];
const WINDOWS: [&str; 7] = [
    "Casement Window 1 Light", "Casement Window 2 Lights", "Casement Window 3 Lights", "Tilt-Turn Window",
    "Fixed Window", "Sliding Window", "Awning Window",
];

fn swing(k: usize) -> Swing {
    Swing { side: k & 1 == 1, hinge: k & 2 == 2 }
}

fn spec(kind: &str, along: f64, width: f64, sill: f64, height: f64) -> OpeningSpec {
    OpeningSpec { along, width, sill, height, kind: kind.into() }
}

struct Lot {
    m: Model,
    level: i64,
    wtype: i64,
    walls: usize,
}

impl Lot {
    fn new() -> Self {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 1.5).unwrap();
        let wtype = m.add_wall_type("W300", &[LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
        Lot { m, level, wtype, walls: 0 }
    }

    /// A wall of its own, 7 m long, turned a little more than the one before.
    fn wall(&mut self) -> i64 {
        let k = self.walls as f64;
        self.walls += 1;
        let (o, t) = ((12.0 * k, -3.0 * k), 0.7 * k);
        self.m
            .add_wall(&WallSpec {
                a: o,
                b: (o.0 + 7.0 * t.cos(), o.1 + 7.0 * t.sin()),
                level: self.level,
                base_offset: 0.25,
                height: 4.0,
                wall_type: self.wtype,
                offset0: None,
            })
            .unwrap()
    }

    fn family(&mut self, name: &str) -> i64 {
        let f = self.m.load_library_family(name).unwrap();
        self.m.comp_types(f).unwrap()[0].0
    }

    /// Every door and window family of the library that stands in a wall, in all four swings.
    fn library(&mut self) -> usize {
        for (k, name) in DOORS.iter().chain(&WINDOWS).enumerate() {
            let (w, t) = (self.wall(), self.family(name));
            if k % 4 == 3 {
                self.m.set_wall_bulge(w, 0.3).unwrap();
            }
            self.m.add_opening_component(w, t, 3.3, swing(k)).unwrap();
        }
        DOORS.len() + WINDOWS.len()
    }
}

/// Doors and windows in straight, turned, arc and leaning walls, plain openings, a curtain wall
/// door, a lantern on a slab, a lift door on a floor, furniture.
fn building() -> Model {
    let mut b = Lot::new();
    b.library();
    let w = b.wall();
    for k in 0..4 {
        b.m.add_opening_typed(w, &spec("door", 0.3 + 1.6 * k as f64, 0.9, 0.0, 2.1), swing(k), None).unwrap();
    }
    let w = b.wall();
    b.m.add_opening_with(w, &spec("door", 0.5, 0.9, 0.0, 2.1), swing(3)).unwrap();
    b.m.add_opening(w, &spec("window", 2.5, 1.2, 0.9, 1.4)).unwrap();
    b.m.add_opening(w, &spec("void", 4.5, 1.0, 0.5, 2.0)).unwrap();
    let w = b.wall();
    b.m.add_opening_typed(w, &spec("window", 1.0, 1.2, 0.9, 1.4), Swing::default(), None).unwrap();
    b.m.set_wall_lean(w, Lean::new(5f64.to_radians(), 1.0)).unwrap();

    let st = b.m.add_slab_type("S250", &[LayerSpec { material: "Concrete".into(), thickness: 0.25 }]).unwrap();
    let outer = vec![(0.0, 20.0), (12.0, 20.0), (12.0, 30.0), (0.0, 30.0)];
    let slab = b.m.add_slab(&SlabSpec { level: b.level, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    let mut comps = vec![];
    for (k, name) in ["Roof Lantern", "Lift Landing Door", "Table", "Table"].iter().enumerate() {
        let t = b.family(name);
        let mut s = CompSpec::at(b.level, t, 2.0 + 2.5 * k as f64, 25.0);
        s.host = CompHost::Floor(slab);
        s.rotation = 0.4 * k as f64;
        s.mirror = k == 3;
        comps.push(s);
    }
    b.m.add_components(&comps).unwrap();

    let bar = MullionSection::Rect { w: 0.05, d: 0.15 };
    let cw =
        b.m.add_curtain_wall(&CurtainSpec {
            level: b.level,
            name: "CW".into(),
            a: (0.0, 40.0),
            b: (6.0, 40.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.5),
            v: GridLines::Spacing(1.0),
            interior: bar,
            border: bar,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    let door = PanelSpec { kind: PanelKind::Door, name: "Door".into(), swing_side: true, swing_hinge: false };
    b.m.set_curtain_panel(cw, 1, 0, &door).unwrap();
    b.m
}

#[test]
fn every_door_and_window_is_in_the_file_once() {
    let m = building();
    let h = once::held(&m);
    assert_eq!((h.doors, h.windows, h.linked), (11, 9, 18), "{h:?}");
    assert_eq!(h.loose.values().sum::<usize>(), 2, "{h:?}");
    let bad = once::check(&m);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_family_door_stands_in_the_file_where_the_model_shows_it() {
    let mut b = Lot::new();
    b.library();
    let t = b.family("Table");
    let mut s = CompSpec::at(b.level, t, 1.0, 2.0);
    s.mirror = true;
    b.m.add_component(&s).unwrap();
    let bad = once::places(&b.m);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_mirrored_sliding_door_slides_the_other_way_in_the_file() {
    let mut b = Lot::new();
    let wall = b.wall();
    let fam = b
        .m
        .load_family("ddcf 4\nfamily Slider\ncategory door\nhost wall\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(0, 0, Width, 40mm) z(10mm, Height)\nextrude Cut void rect(0, -200mm, Width, 200mm) z(0, Height)\njoint Pull slide moves(Leaf) dir(x) range(0, 700mm)\ntype \"Standard\"\n")
        .unwrap();
    let t = b.m.comp_types(fam).unwrap()[0].0;
    let (o0, _) = b.m.add_opening_component(wall, t, 1.0, swing(0)).unwrap();
    let (o1, c1) = b.m.add_opening_component(wall, t, 3.0, swing(0)).unwrap();
    let ops = |m: &Model| -> Vec<String> {
        let text = once::export(m, IfcSchema::Ifc4);
        let f = StepFile::parse(text.as_bytes()).unwrap();
        let mut v: Vec<String> =
            f.iter().filter(|x| x.1 == "IFCDOOR").filter_map(|x| f.args(x.0)[11].as_enum().map(str::to_string)).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(ops(&b.m), ["SLIDING_TO_RIGHT", "SLIDING_TO_RIGHT"]);
    // the first wall of a lot runs along x from the origin: lines across it and along it
    let across = ((3.0, -1.0), (3.0, 1.0));
    let along = ((0.0, 0.0), (7.0, 0.0));
    let placed = |m: &Model, c: i64| -> (f64, f64, bool) {
        let s = m.component(c).unwrap();
        ((s.at.0 * 1e3).round() / 1e3, s.rotation.cos(), s.mirror)
    };
    b.m.mirror_elements(&[Target::Opening(o1)], across.0, across.1, false).unwrap();
    assert_eq!(placed(&b.m, c1), (3.0, 1.0, true));
    assert_eq!(ops(&b.m), ["SLIDING_TO_LEFT", "SLIDING_TO_RIGHT"]);
    b.m.undo().unwrap();
    assert_eq!(placed(&b.m, c1), (3.0, 1.0, false));
    // across the wall axis it slides to the same wall end, so seen from its new face the other way
    b.m.mirror_elements(&[Target::Opening(o1)], along.0, along.1, false).unwrap();
    assert_eq!(placed(&b.m, c1), (3.0, -1.0, true));
    assert_eq!(ops(&b.m), ["SLIDING_TO_LEFT", "SLIDING_TO_RIGHT"]);
    b.m.undo().unwrap();
    // a mirrored copy is a family door of its own
    let copy = b.m.mirror_elements(&[Target::Opening(o0)], (3.0, -1.0), (3.0, 1.0), true).unwrap();
    let Target::Opening(n) = copy[0] else { panic!("{copy:?}") };
    let c = b.m.opening_component(n).unwrap().unwrap();
    assert_eq!(placed(&b.m, c), (5.0, 1.0, true));
    assert_eq!(ops(&b.m), ["SLIDING_TO_LEFT", "SLIDING_TO_RIGHT", "SLIDING_TO_RIGHT"]);
}

fn door_ops(text: &str) -> Vec<String> {
    let f = StepFile::parse(text.as_bytes()).unwrap();
    f.iter().filter(|x| x.1 == "IFCDOOR").filter_map(|x| f.args(x.0)[11].as_enum().map(str::to_string)).collect()
}

/// Hinge flag, mirror and plan extent in x (mm) of the only door.
fn hand(m: &Model) -> (bool, bool, i64, i64) {
    let sql = "SELECT o.swing_hinge, c.mirror, q.x0, q.x1 FROM opening o JOIN opening_comp l ON l.opening=o.id \
               JOIN comp c ON c.id=l.comp JOIN comp_qty q ON q.comp=c.id";
    let mm = |v: f64| (v * 1e3).round() as i64;
    m.sql().query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?, mm(r.get(2)?), mm(r.get(3)?)))).unwrap()
}

#[test]
fn a_reimported_change_of_hand_turns_the_family_in_the_door() {
    let mut b = Lot::new();
    let wall = b.wall();
    let fam = b
        .m
        .load_family("ddcf 4\nfamily Handled\ncategory door\nhost wall\nifc IfcDoor SINGLE_SWING_LEFT\nparam Width length type 900mm\nparam Height length type 2100mm\nextrude Leaf rect(-450mm, -20mm, 450mm, 20mm) z(10mm, Height)\nextrude Handle rect(400mm, 20mm, 500mm, 90mm) z(1000mm, 1100mm)\nextrude Cut void rect(-450mm, -200mm, 450mm, 200mm) z(0, Height)\ntype \"Standard\"\n")
        .unwrap();
    let t = b.m.comp_types(fam).unwrap()[0].0;
    b.m.add_opening_component(wall, t, 3.0, swing(0)).unwrap();
    let file = once::export(&b.m, IfcSchema::Ifc4);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, file.as_bytes()).unwrap();
    let as_read = hand(&back);
    assert_eq!(as_read, (false, false, 2550, 3500));
    import_ifc(&mut back, file.as_bytes()).unwrap();
    assert_eq!(hand(&back), as_read, "the same file changes nothing");
    let other = file.replace(".SINGLE_SWING_LEFT.", ".SINGLE_SWING_RIGHT.");
    import_ifc(&mut back, other.as_bytes()).unwrap();
    assert_eq!(hand(&back), (true, true, 2500, 3450));
    assert_eq!(door_ops(&once::export(&back, IfcSchema::Ifc4)), ["SINGLE_SWING_RIGHT"]);
    back.undo().unwrap();
    assert_eq!(hand(&back), as_read);
    import_ifc(&mut back, other.as_bytes()).unwrap();
    import_ifc(&mut back, other.as_bytes()).unwrap();
    assert_eq!(hand(&back), (true, true, 2500, 3450), "the same file changes nothing");
}

/// Before flips turned the body, a side flip changed the flag alone. The pocket of such a door is
/// still towards the wall's start, which is on the right of the face it now has.
#[test]
fn a_stored_side_flip_exports_the_side_its_body_shows() {
    let mut b = Lot::new();
    let (w, t) = (b.wall(), b.family("Pocket Door"));
    let (o, c) = b.m.add_opening_component(w, t, 3.0, swing(0)).unwrap();
    assert_eq!(door_ops(&once::export(&b.m, IfcSchema::Ifc4)), ["SLIDING_TO_LEFT"]);
    b.m.sql().execute("UPDATE opening SET swing_side=1 WHERE id=?1", [o]).unwrap();
    let s = b.m.component(c).unwrap();
    assert_eq!((s.rotation, s.mirror), (0.0, false), "the body is as stored");
    assert_eq!(door_ops(&once::export(&b.m, IfcSchema::Ifc4)), ["SLIDING_TO_RIGHT"]);
}

fn one<'a>(f: &'a StepFile, class: &str) -> (u32, &'a [Value]) {
    let v: Vec<u32> = f.iter().filter(|x| x.1 == class).map(|x| x.0).collect();
    assert_eq!(v.len(), 1, "{class}");
    (v[0], f.args(v[0]))
}

#[test]
fn the_fill_has_the_family_type_the_opening_sizes_and_the_properties_of_both() {
    let mut b = Lot::new();
    let (w, t) = (b.wall(), b.family("Pocket Door"));
    let (o, c) = b.m.add_opening_component(w, t, 3.0, swing(1)).unwrap();
    let (width, height): (f64, f64) = b
        .m
        .sql()
        .query_row("SELECT width, height FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    let type_name = b.m.comp_types(b.m.families().unwrap()[0].0).unwrap()[0].1.clone();
    for (table, id, v) in [("comp", c, "of the leaf"), ("opening", o, "of the opening")] {
        let text = |s: &str| Some((rusqlite::types::Value::Text(s.into()), ""));
        b.m.set_prop(table, id, &format!("{table}_note"), text(v)).unwrap();
        b.m.set_prop(table, id, "FireRating", text(v)).unwrap();
    }
    let t = once::export(&b.m, IfcSchema::Ifc4);
    let f = StepFile::parse(t.as_bytes()).unwrap();
    let (door, a) = one(&f, "IFCDOOR");
    assert_eq!(a[2].as_str(), Some(format!("Pocket Door:{type_name}").as_str()));
    assert_eq!(a[4].as_str(), Some(type_name.as_str()));
    assert_eq!((a[8].as_f64(), a[9].as_f64()), (Some(height), Some(width)));
    // facing the other way, the pocket stays at its wall end: the other hand
    assert_eq!((a[10].as_enum(), a[11].as_enum()), (Some("DOOR"), Some("SLIDING_TO_RIGHT")));
    assert_eq!(a.len(), 13);
    assert_eq!(f.args(one(&f, "IFCRELFILLSELEMENT").0)[5].as_ref(), Some(door));
    let (ty, a) = one(&f, "IFCDOORTYPE");
    let rels: Vec<&[Value]> =
        f.iter().filter(|x| x.1 == "IFCRELDEFINESBYTYPE").map(|x| f.args(x.0)).filter(|r| r[4].refs().contains(&door)).collect();
    assert!(rels.len() == 1 && rels[0][5].as_ref() == Some(ty), "{a:?}");
    let value = |name: &str| -> Vec<String> {
        f.iter()
            .filter(|(id, t)| *t == "IFCPROPERTYSINGLEVALUE" && f.str_at(*id, 0) == Some(name))
            .filter_map(|(id, _)| f.args(id)[2].as_str().map(str::to_string))
            .collect()
    };
    assert_eq!(value("comp_note"), ["of the leaf"]);
    assert_eq!(value("opening_note"), ["of the opening"]);
    assert_eq!(value("FireRating"), ["of the opening"], "the opening's own value wins");
    assert!(t.contains("'Qto_DoorBaseQuantities'"));

    // the swing of a door whose operation says nothing of it comes back too
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let got: (bool, bool, i64) = back
        .sql()
        .query_row(
            "SELECT o.swing_side, o.swing_hinge, c.ctype FROM opening o JOIN opening_comp l ON l.opening=o.id \
             JOIN comp c ON c.id=l.comp",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((got.0, got.1), (true, false));
    assert_eq!(back.component_records(None).unwrap()[0].family, "Pocket Door");
}

/// A file written before the fix has the leaf a second time, beside the opening and without the
/// relation to it: it reads as one door.
#[test]
fn a_file_with_the_door_doubled_reads_as_one_door() {
    let mut b = Lot::new();
    let (w, t) = (b.wall(), b.family("Single Swing Door"));
    b.m.add_opening_component(w, t, 3.0, swing(0)).unwrap();
    // the same two rows without their link give the old file
    b.m.sql().execute("DELETE FROM opening_comp", []).unwrap();
    let old = once::export(&b.m, IfcSchema::Ifc4);
    assert_eq!(old.matches("=IFCDOOR(").count(), 2);
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, old.as_bytes()).unwrap();
    let h = once::held(&back);
    assert_eq!((h.doors, h.linked, h.comps, h.loose.len()), (1, 1, 1, 0), "{h:?}");
    let bad = once::check(&back);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
