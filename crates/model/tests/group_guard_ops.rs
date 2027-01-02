// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an operation does to the instances of a group: all alike, or refused with a word. The list
//! of every kind of operation is in `src/group_guard_kinds_tests.rs`.

use ddc_geom::gsolid::{Form, Frame, Section};
use ddc_geom::sketch::ElevationProfile;
use ddc_geom::v2;
use ddc_geom::wall_edit::{rect_profile, EndPrefs, Sweep};
use ddc_model::{
    take_left_open, BeamJoin, BeamSpec, ColumnSpec, Edit, Error, Just, LayerSpec, Lean, MaterialSpec, MemberShape, Model,
    OpeningReveal, OpeningSpec, SlabSpec, SolidSpec, Stayed, Target, TypeKind, WallSpec, GROUP_MEMBER_MSG,
};

type P = (f64, f64);

/// One instance: its level and the one above, the wall without a window, the wall with it.
#[derive(Clone, Copy, Debug)]
struct Inst {
    id: i64,
    level: i64,
    above: i64,
    plain: i64,
    host: i64,
    window: i64,
    col: i64,
}

impl Inst {
    fn all(&self) -> [Target; 3] {
        [Target::Wall(self.plain), Target::Wall(self.host), Target::Column(self.col)]
    }
}

/// Wall types in use and free.
#[derive(Clone, Copy)]
struct Types {
    wall: i64,
    other: i64,
}

fn layer(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec { material: material.into(), thickness }
}

fn one<T: rusqlite::types::FromSql>(m: &Model, sql: &str, id: i64) -> T {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap()
}

fn members(m: &Model, inst: i64, kind: &str) -> Vec<i64> {
    m.group_members(inst).unwrap().into_iter().filter(|x| x.0 == kind).map(|x| x.1).collect()
}

fn read(m: &Model, id: i64, above: i64) -> Inst {
    let (window, col) = (members(m, id, "opening")[0], members(m, id, "col")[0]);
    let host = one(m, "SELECT wall FROM opening WHERE id=?1", window);
    let plain = members(m, id, "wall").into_iter().find(|w| *w != host).unwrap();
    let level = one(m, "SELECT level FROM wall WHERE id=?1", plain);
    Inst { id, level, above, plain, host, window, col }
}

/// Two walls 6 m long, a window in one, a column. The instances: as drawn, set elsewhere, turned a
/// quarter, mirrored, and one a storey up.
fn project() -> (Model, Types, Vec<Inst>) {
    let mut m = Model::open(":memory:").unwrap();
    let [l1, l2, l3] = [("L1", 0.0), ("L2", 4.0), ("L3", 8.0)].map(|(n, z)| m.add_level(n, z).unwrap());
    let wall = m.add_wall_type("W", &[layer("Concrete", 0.2)]).unwrap();
    let other = m.add_wall_type("W2", &[layer("Brick", 0.3)]).unwrap();
    let post = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
    let [host, plain] = [0.0, 4.0].map(|y| m.add_wall(&spec(l1, wall, (0.0, y), (6.0, y))).unwrap());
    let window = m
        .add_opening(host, &OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() })
        .unwrap();
    let col = m
        .add_column(&ColumnSpec {
            level: l1,
            top_level: None,
            member_type: post,
            structural: true,
            at: (3.0, 2.0),
            base_offset: 0.0,
            top_offset: 2.8,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    let (group, first) = m.group_create("Bay", &[("wall", host), ("wall", plain), ("opening", window), ("col", col)]).unwrap();
    let quarter = std::f64::consts::FRAC_PI_2;
    let placed = [
        (first, l2),
        (m.group_place(group, l1, 20.0, 2.0).unwrap(), l2),
        (m.group_place_turned(group, l1, 40.0, 2.0, quarter, false).unwrap(), l2),
        (m.group_place_turned(group, l1, 60.0, 2.0, 0.0, true).unwrap(), l2),
        (m.group_place(group, l2, 3.0, 2.0).unwrap(), l3),
    ];
    let insts = placed.map(|(i, above)| read(&m, i, above)).to_vec();
    m.guard_groups(true);
    (m, Types { wall, other }, insts)
}

fn spec(level: i64, wall_type: i64, a: P, b: P) -> WallSpec {
    WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
}

/// The row of a wall as an edit of its fields states it.
fn stated(m: &Model, id: i64) -> WallSpec {
    let sql = "SELECT ax,ay,bx,by,level,base_offset,height,wtype,offset0 FROM wall WHERE id=?1";
    m.sql()
        .query_row(sql, [id], |r| {
            Ok(WallSpec {
                a: (r.get(0)?, r.get(1)?),
                b: (r.get(2)?, r.get(3)?),
                level: r.get(4)?,
                base_offset: r.get(5)?,
                height: r.get(6)?,
                wall_type: r.get(7)?,
                offset0: Some(r.get(8)?),
            })
        })
        .unwrap()
}

fn raise(m: &mut Model, level: i64) -> Result<(), Error> {
    let (name, z): (String, f64) =
        (one(m, "SELECT name FROM level WHERE id=?1", level), one(m, "SELECT elevation FROM level WHERE id=?1", level));
    m.update_levels(&[(level, name, z + 0.5)])
}

type Run = fn(&mut Model, &Inst, Types) -> Result<(), Error>;

/// One member of an instance changes, the rest does not.
const LONE: &[(&str, Run)] = &[
    ("moved", |m, i, _| m.move_elements(&[Target::Wall(i.plain)], (0.5, 0.5))),
    ("height field", |m, i, _| {
        let spec = WallSpec { height: 2.5, ..stated(m, i.plain) };
        m.apply_edits(&[Edit::Wall { id: i.plain, spec, bulge: 0.0 }])
    }),
    ("lean", |m, i, _| m.set_wall_lean(i.plain, Lean { angle: 0.1, top_scale: 1.0 })),
    ("another type", |m, i, t| m.set_wall_type(i.plain, t.other)),
    ("top on the level above", |m, i, _| m.attach_wall_to_level(i.plain, i.above, 0.0)),
    ("join at an end", |m, i, _| {
        let was = m.wall_join(i.plain, 0)?;
        m.set_wall_join(i.plain, 0, EndPrefs { allowed: false, ..was })
    }),
    ("sweep", |m, i, _| {
        let profile = rect_profile(0.05, 0.1, 0.0, false);
        m.add_wall_sweep(i.plain, &Sweep { profile, s0: 0.0, s1: 2.0, reveal: false, left: true }).map(|_| ())
    }),
    ("profile", |m, i, _| {
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (3.0, 3.5), (0.0, 3.0)];
        m.set_wall_profile(i.plain, Some(&ElevationProfile { outer, holes: vec![] }))
    }),
    ("window in the depth of the wall", |m, i, _| {
        m.set_opening_reveal(i.window, Some(&OpeningReveal { offset: 0.02, ..Default::default() }))
    }),
    ("window deleted", |m, i, _| m.delete_items("wall_delete_items", &[("opening", i.window)])),
    ("column height", |m, i, _| {
        let s = m.column(i.col)?;
        m.update_column(i.col, &ColumnSpec { top_offset: 2.5, ..s })
    }),
    ("before a change of all", |m, i, t| {
        m.step(|m| {
            m.set_wall_type(i.plain, t.other)?;
            raise(m, i.above)
        })
        .map(|_| ())
    }),
    ("after a change of all", |m, i, t| {
        m.step(|m| {
            raise(m, i.above)?;
            m.set_wall_type(i.plain, t.other)
        })
        .map(|_| ())
    }),
];

/// The instance as a whole, every instance, or what is no member any more.
const WHOLE: &[(&str, Run)] = &[
    ("moved", |m, i, _| m.move_elements(&i.all(), (0.5, 0.5))),
    ("turned", |m, i, _| m.rotate_elements(&i.all(), (1.0, 1.0), 0.4, false).map(|_| ())),
    ("mirrored", |m, i, _| m.mirror_elements(&i.all(), (0.0, 0.0), (1.0, 2.0), false).map(|_| ())),
    ("copied", |m, i, _| m.copy_elements(&i.all(), &[(0.0, 100.0)]).map(|_| ())),
    ("deleted", |m, i, _| {
        let items = [("opening", i.window), ("wall", i.plain), ("wall", i.host), ("col", i.col)];
        m.delete_items("wall_delete_items", &items)
    }),
    ("level above", |m, i, _| raise(m, i.above)),
    ("own level", |m, i, _| raise(m, i.level)),
    ("type exchanged", |m, _, t| m.replace_type(TypeKind::Wall, t.wall, t.other).map(|_| ())),
    ("layers of the type", |m, _, t| m.set_wall_type_layers(t.wall, "W", &[layer("Concrete", 0.3)])),
    ("type renamed", |m, _, t| m.rename_wall_type(t.wall, "Outer")),
    ("ungrouped, then one changed", |m, i, t| {
        m.group_ungroup(i.id)?;
        m.set_wall_type(i.plain, t.other)
    }),
];

#[test]
fn a_change_of_one_member_is_refused_in_every_instance_and_leaves_no_trace() {
    let (mut m, t, insts) = project();
    let hash = m.content_hash().unwrap();
    for i in &insts {
        for (name, f) in LONE {
            for stepped in [false, true] {
                let got = if stepped { m.step(|m| f(m, i, t)).map(|_| ()) } else { f(&mut m, i, t) };
                let Err(why) = got else { panic!("{name}, stepped {stepped}, {i:?}: passed") };
                let why = why.to_string();
                assert!(why.contains(GROUP_MEMBER_MSG), "{name}, stepped {stepped}, {i:?}: {why}");
                assert_eq!(m.content_hash().unwrap(), hash, "{name}, stepped {stepped}, {i:?}");
            }
        }
    }
}

#[test]
fn a_change_of_a_whole_instance_or_of_all_passes() {
    for k in 0..5 {
        for (name, f) in WHOLE {
            for stepped in [false, true] {
                let (mut m, t, insts) = project();
                let i = insts[k];
                let got = if stepped { m.step(|m| f(m, &i, t)).map(|_| ()) } else { f(&mut m, &i, t) };
                got.unwrap_or_else(|e| panic!("{name}, stepped {stepped}, {i:?}: {e}"));
            }
        }
    }
}

/// Begun in whichever instance, the edit reaches all five.
#[test]
fn a_group_edit_of_any_instance_changes_all() {
    for k in 0..5 {
        let (mut m, t, insts) = project();
        let i = insts[k];
        m.edit_group(Some(i.id));
        m.step(|m| m.set_wall_type(i.plain, t.other)).unwrap();
        m.step(|m| m.group_finish_edit(i.id, &[], &[]).map(|_| ())).unwrap();
        m.edit_group(None);
        for x in &insts {
            let types = [x.plain, x.host].map(|w| one::<i64>(&m, "SELECT wtype FROM wall WHERE id=?1", w));
            assert_eq!(types, [t.other, t.wall], "{x:?} after the edit of {i:?}");
        }
        assert!(m.step(|m| m.set_wall_type(i.host, t.other)).is_err());
    }
}

/// The column goes out of the group: it is free from then on, and the rest is as whole without it.
#[test]
fn a_member_taken_out_of_the_group_is_changed_alone() {
    let (mut m, _, insts) = project();
    let i = insts[0];
    m.step(|m| m.group_finish_edit(i.id, &[], &[("col", i.col)]).map(|_| ())).unwrap();
    assert!(members(&m, i.id, "col").is_empty());
    m.step(|m| m.move_elements(&[Target::Column(i.col)], (0.5, 0.0))).unwrap();
    let walls = [Target::Wall(i.plain), Target::Wall(i.host)];
    m.step(|m| m.move_elements(&walls, (0.5, 0.0))).unwrap();
    assert!(m.step(|m| m.move_elements(&walls[..1], (0.5, 0.0))).is_err());
}

#[test]
fn a_group_in_a_group_is_refused_when_it_is_made() {
    let (mut m, _, insts) = project();
    let i = insts[0];
    let why = m.group_create("Outer", &[("wall", i.plain), ("wall", insts[1].plain)]).unwrap_err().to_string();
    assert!(why.contains("already belongs to a group"), "{why}");
}

/// The top of one wall of the group lies on L2: it follows, whichever way the level is changed.
#[test]
fn a_level_edited_in_a_list_of_edits_takes_the_walls_of_a_group_along() {
    let (mut m, _, insts) = project();
    let i = insts[0];
    m.guard_groups(false);
    m.attach_wall_to_level(i.plain, i.above, 0.0).unwrap();
    m.guard_groups(true);
    let level = Edit::Level { id: i.above, name: "L2".into(), elevation: 4.5 };
    m.step(|m| m.apply_edits(std::slice::from_ref(&level))).unwrap();
    assert_eq!(one::<f64>(&m, "SELECT elevation FROM level WHERE id=?1", i.above), 4.5);
    let spec = WallSpec { height: 2.5, ..stated(&m, i.host) };
    let both = [Edit::Level { id: i.above, name: "L2".into(), elevation: 5.0 }, Edit::Wall { id: i.host, spec, bulge: 0.0 }];
    let why = m.step(|m| m.apply_edits(&both)).unwrap_err().to_string();
    assert!(why.contains(GROUP_MEMBER_MSG), "a wall of the group is changed beside the level: {why}");
}

/// One solid of the group is of concrete, the other of steel.
#[test]
fn a_material_gets_another_name_in_groups_too() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let ring = vec![v2(0.0, 0.0), v2(1.0, 0.0), v2(1.0, 1.0), v2(0.0, 1.0)];
    let ids = ["Concrete", "Steel"].map(|material| {
        let form = Form::Extrusion { profile: Section::polygon(ring.clone()), start: 0.0, end: 2.0 };
        let (name, material) = (material.to_string(), material.to_string());
        m.add_solid(&SolidSpec { level, name, void: false, material, frame: Frame::default(), form, ifc: None }).unwrap()
    });
    m.group_create("Blocks", &[("solid", ids[0]), ("solid", ids[1])]).unwrap();
    m.guard_groups(true);
    let was = m.material("Concrete").unwrap();
    let spec = MaterialSpec {
        name: "Concrete C30".into(),
        color: None,
        hatch: was.spec.hatch.clone(),
        density: None,
        conductivity: None,
        specific_heat: None,
        note: String::new(),
    };
    m.step(|m| m.set_material("Concrete", &spec).map(|_| ())).unwrap();
    let of = |m: &Model, id| one::<String>(m, "SELECT material FROM solid WHERE id=?1", id);
    assert_eq!((of(&m, ids[0]).as_str(), of(&m, ids[1]).as_str()), ("Concrete C30", "Steel"));
}

fn axis(m: &Model, wall: i64) -> (P, P) {
    let sql = "SELECT ax,ay,bx,by FROM wall WHERE id=?1";
    m.sql().query_row(sql, [wall], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))).unwrap()
}

/// A wall outside the group meets the wall with the window at (6, 0), another one both walls.
#[test]
fn a_wall_beside_a_group_moves_and_the_group_stays_whole() {
    for (from, to, met) in [((6.0, 0.0), (6.0, -3.0), 1), ((6.0, 0.0), (6.0, 4.0), 2)] {
        let (mut m, t, insts) = project();
        let i = insts[0];
        let outer = m.add_wall(&spec(i.level, t.wall, from, to)).unwrap();
        let was = (axis(&m, i.host), axis(&m, i.plain));
        let stays: Vec<(i64, Stayed)> = [i.host, i.plain][..met].iter().map(|w| (*w, Stayed::Grouped)).collect();
        take_left_open();
        assert_eq!(m.move_preview(&[Target::Wall(outer)], (1.0, 0.0)).unwrap().len(), 1, "the group is not in the preview");
        m.step(|m| m.move_elements(&[Target::Wall(outer)], (1.0, 0.0))).unwrap();
        assert_eq!(take_left_open(), stays);
        assert_eq!((axis(&m, i.host), axis(&m, i.plain)), was);
        assert_eq!(axis(&m, outer), ((from.0 + 1.0, from.1), (to.0 + 1.0, to.1)));
        m.undo().unwrap();
        // one end pulled
        let (left, _) = m.step(|m| m.reshape_wall(outer, (7.0, 0.0), to)).unwrap();
        assert_eq!(left, [(i.host, Stayed::Grouped)]);
        assert_eq!((axis(&m, i.host), axis(&m, i.plain)), was);
        m.undo().unwrap();
        // in the edit of the group its walls follow
        m.edit_group(Some(i.id));
        m.move_elements(&[Target::Wall(outer)], (1.0, 0.0)).unwrap();
        assert_eq!(axis(&m, i.host).1, (7.0, 0.0));
    }
}

/// The beam rests on a wall outside the group.
#[test]
fn a_wall_moves_from_under_a_beam_of_a_group() {
    let (mut m, t, insts) = project();
    let i = insts[0];
    let post: i64 = one(&m, "SELECT mtype FROM col WHERE id=?1", i.col);
    let outer = m.add_wall(&spec(i.level, t.wall, (0.0, -9.0), (6.0, -9.0))).unwrap();
    let mut beam = |x: f64| {
        m.add_beam(&BeamSpec {
            level: i.level,
            member_type: post,
            a: (x, -9.0, 3.0),
            b: (x, -6.0, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
            top_level: None,
        })
        .unwrap()
    };
    let (rests, free) = (beam(3.0), beam(9.0));
    m.group_create("Beams", &[("beam", rests), ("beam", free)]).unwrap();
    take_left_open();
    m.step(|m| m.move_elements(&[Target::Wall(outer)], (0.0, -1.0))).unwrap();
    assert_eq!(take_left_open(), [(rests, Stayed::GroupedBeam)]);
    assert_eq!(m.beam(rests).unwrap().a, (3.0, -9.0, 3.0));
}

/// A wall and a column on a floor grow shorter when it rises: those of a group keep their height.
#[test]
fn a_floor_rises_under_a_group_that_stays_whole() {
    let (mut m, t, insts) = project();
    let i = insts[0];
    let slab_type = m.add_slab_type("S", &[layer("Concrete", 0.2)]).unwrap();
    let outer = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 5.0), (-1.0, 5.0)];
    let slab = m.add_slab(&SlabSpec { level: i.level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    let free = m.add_wall(&spec(i.level, t.wall, (8.0, 0.0), (8.0, 4.0))).unwrap();
    let hash = (stated(&m, i.host), stated(&m, i.plain), m.column(i.col).unwrap().base_offset);
    m.take_floor_follow();
    let lift = Edit::Slab { id: slab, level: i.level, slab_type, offset: 0.1 };
    m.step(|m| m.apply_edits(std::slice::from_ref(&lift))).unwrap();
    assert_eq!((stated(&m, i.host), stated(&m, i.plain), m.column(i.col).unwrap().base_offset), hash);
    let mut note = m.take_floor_follow();
    note.grouped.sort();
    let mut want = vec![("col".to_string(), i.col), ("wall".to_string(), i.host), ("wall".to_string(), i.plain)];
    want.sort();
    assert_eq!((note.grouped, note.moved), (want, vec![free]));
    assert!((stated(&m, free).base_offset - 0.1).abs() < 1e-9);
}
