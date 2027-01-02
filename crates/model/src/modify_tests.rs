// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{
    CurtainSpec, DimKind, DimSpec, LayerSpec, OpeningSpec, RoomSpec, SectionSpec, SlabSpec, Swing,
    ViewKind, WallSpec,
};
use std::f64::consts::{FRAC_PI_2, TAU};

/// Hash of the contents of all tables except the journal (rows sorted, rowid excluded).
fn db_hash(m: &Model) -> u64 {
    use std::hash::{Hash, Hasher};
    let db = m.sql();
    let mut tables: Vec<String> = {
        let mut st = db
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name<>'op'")
            .unwrap();
        let v = st
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        v
    };
    tables.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for t in tables {
        let mut st = db.prepare(&format!("SELECT * FROM {t}")).unwrap();
        let n = st.column_count();
        let mut rows: Vec<String> = st
            .query_map([], |r| {
                Ok((0..n)
                    .map(|i| format!("{:?}", r.get::<_, Value>(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows.sort();
        t.hash(&mut h);
        rows.hash(&mut h);
    }
    h.finish()
}

struct Fx {
    m: Model,
    lv: i64,
    wt: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "C".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    Fx { m, lv, wt }
}

impl Fx {
    fn wall(&mut self, a: P, b: P) -> i64 {
        self.m
            .add_wall(&WallSpec {
                a,
                b,
                level: self.lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: self.wt,
                offset0: None,
            })
            .unwrap()
    }
    fn door(&mut self, wall: i64, along: f64) -> i64 {
        self.m
            .add_opening(
                wall,
                &OpeningSpec {
                    along,
                    width: 0.9,
                    sill: 0.0,
                    height: 2.1,
                    kind: "door".into(),
                },
            )
            .unwrap()
    }
    fn axis(&self, id: i64) -> (P, P) {
        self.m
            .sql()
            .query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [id], |r| {
                Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))
            })
            .unwrap()
    }
    fn along(&self, o: i64) -> (i64, f64) {
        self.m
            .sql()
            .query_row("SELECT wall,along FROM opening WHERE id=?1", [o], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    }
    fn plan_area(&self, w: i64) -> f64 {
        self.m
            .sql()
            .query_row(
                "SELECT SUM(plan_area) FROM wall_qty WHERE wall=?1",
                [w],
                |r| r.get(0),
            )
            .unwrap()
    }
    /// A 6×4 room of four walls (axes) with a room space inside.
    fn room(&mut self) -> (Vec<i64>, i64) {
        let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let ws: Vec<i64> = (0..4).map(|k| self.wall(c[k], c[(k + 1) % 4])).collect();
        let r = self
            .m
            .add_room(&RoomSpec {
                level: self.lv,
                name: "R".into(),
                number: "1".into(),
                point: (3.0, 2.0),
                height: 3.0,
            })
            .unwrap();
        (ws, r)
    }
    fn room_area(&self, r: i64) -> f64 {
        self.m.room_quantities(r).unwrap().unwrap().area
    }
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}
fn closep(a: P, b: P) {
    close(a.0, b.0);
    close(a.1, b.1);
}

#[test]
fn move_ten_walls_undo_restores_hash() {
    let mut f = fx();
    let ws: Vec<Target> = (0..10)
        .map(|k| Target::Wall(f.wall((0.0, k as f64), (5.0, k as f64))))
        .collect();
    f.door(1, 1.0);
    let h0 = db_hash(&f.m);
    f.m.move_elements(&ws, (1.25, -0.5)).unwrap();
    closep(f.axis(1).0, (1.25, -0.5));
    assert_ne!(db_hash(&f.m), h0);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn mirror_flips_door_hinge_geometrically() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let d = f.door(w, 1.0);
    f.m.set_opening_swing(
        d,
        Swing {
            side: false,
            hinge: false,
        },
    )
    .unwrap();
    // hinges at the opening start: point (1, 0); mirror about x = 10
    let out =
        f.m.mirror_elements(&[Target::Wall(w)], (10.0, 0.0), (10.0, 1.0), true)
            .unwrap();
    let Target::Wall(nw) = out[0] else { panic!() };
    assert_eq!(f.axis(nw), ((14.0, 0.0), (20.0, 0.0)));
    let nd: i64 =
        f.m.sql()
            .query_row("SELECT id FROM opening WHERE wall=?1", [nw], |r| r.get(0))
            .unwrap();
    let (_, along) = f.along(nd);
    close(along, 4.1); // 6 − 1 − 0.9
    let sw = f.m.opening_swing(nd).unwrap();
    assert_eq!(
        sw,
        Swing {
            side: false,
            hinge: true
        }
    );
    // hinges at the end: 14 + 4.1 + 0.9 = 19 = mirror of point 1
    close(14.0 + along + 0.9, 19.0);
    // the leaf opened toward +y (left of +x); the copy's axis is +x again and side is the same, so +y too
    let (a, b) = f.axis(nw);
    assert_eq!(left(unit(sub(b, a))), (-0.0, 1.0));
}

#[test]
fn rotate_90_keeps_areas() {
    let mut f = fx();
    let (ws, r) = f.room();
    let a0 = f.room_area(r);
    let wa0: f64 = ws.iter().map(|w| f.plan_area(*w)).sum();
    let mut ts: Vec<Target> = ws.iter().map(|w| Target::Wall(*w)).collect();
    ts.push(Target::Room(r));
    f.m.rotate_elements(&ts, (0.0, 0.0), FRAC_PI_2, false)
        .unwrap();
    let (a, b) = f.axis(ws[0]);
    closep(a, (0.0, 0.0));
    closep(b, (0.0, 6.0));
    close(f.room_area(r), a0);
    close(a0, 5.8 * 3.8);
    let wa: f64 = ws.iter().map(|w| f.plan_area(*w)).sum();
    close(wa, wa0);
}

#[test]
fn linear_array_five_exact_spacing() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (0.0, 3.0));
    let out =
        f.m.array_linear(&[Target::Wall(w)], 5, Spacing::Step((1.2, 0.0)))
            .unwrap();
    assert_eq!(out.len(), 4);
    for (k, t) in out.iter().enumerate() {
        let Target::Wall(id) = t else { panic!() };
        assert_eq!(f.axis(*id).0, ((k + 1) as f64 * 1.2, 0.0));
    }
    let fit =
        f.m.array_linear(&[Target::Wall(w)], 5, Spacing::Fit((0.0, 10.0)))
            .unwrap();
    let Target::Wall(last) = fit[3] else { panic!() };
    assert_eq!(f.axis(last).0, (0.0, 10.0));
    assert!(matches!(
        f.m.array_linear(&[Target::Wall(w)], 1, Spacing::Step((1.0, 0.0))),
        Err(Error::Modify(ModifyError::BadCount))
    ));
}

#[test]
fn radial_array_eight() {
    let mut f = fx();
    let w = f.wall((1.0, 0.0), (3.0, 0.0));
    let out =
        f.m.array_radial(&[Target::Wall(w)], 8, (0.0, 0.0), TAU)
            .unwrap();
    assert_eq!(out.len(), 7);
    for (k, t) in out.iter().enumerate() {
        let Target::Wall(id) = t else { panic!() };
        let ang = TAU / 8.0 * (k + 1) as f64;
        let (a, b) = f.axis(*id);
        closep(a, (ang.cos(), ang.sin()));
        closep(b, (3.0 * ang.cos(), 3.0 * ang.sin()));
        close(f.plan_area(*id), f.plan_area(w));
    }
}

#[test]
fn trim_corner_makes_l_join() {
    let mut f = fx();
    let a = f.wall((0.0, 0.0), (4.0, 0.0));
    let b = f.wall((5.0, 1.0), (5.0, 4.0));
    let h0 = db_hash(&f.m);
    f.m.trim_corner(a, b).unwrap();
    assert_eq!(f.axis(a), ((0.0, 0.0), (5.0, 0.0)));
    assert_eq!(f.axis(b), ((5.0, 0.0), (5.0, 4.0)));
    // L along axes 5 + 4, thickness 0.2: union area 5.1·0.2 + 3.9·0.2
    close(f.plan_area(a) + f.plan_area(b), 1.8);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
    let c = f.wall((0.0, 2.0), (4.0, 2.0));
    assert!(matches!(
        f.m.trim_corner(a, c),
        Err(Error::Modify(ModifyError::Parallel))
    ));
}

#[test]
fn trim_to_reference_and_opening_guard() {
    let mut f = fx();
    let r = f.wall((0.0, -1.0), (0.0, 5.0));
    let w = f.wall((1.0, 2.0), (6.0, 2.0));
    let d = f.door(w, 1.0);
    f.m.trim_to(w, Reference::Wall(r)).unwrap();
    assert_eq!(f.axis(w), ((0.0, 2.0), (6.0, 2.0)));
    close(f.along(d).1, 2.0); // the start moved by −1
                              // a trim that cuts off the door is an error with no partial state
    let h = db_hash(&f.m);
    let e = f.m.trim_to(w, Reference::Line((2.5, 0.0), (2.5, 1.0)));
    assert_eq!(
        e.unwrap_err().to_string(),
        ModifyError::OpeningOutside(d).to_string()
    );
    assert_eq!(db_hash(&f.m), h);
}

#[test]
fn split_at_point_keeps_door_on_right_and_rebinds_dims() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let d = f.door(w, 4.0);
    let dim =
        f.m.add_dim(&DimSpec {
            level: f.lv,
            kind: DimKind::Linear,
            refs: vec![
                DimRef::AxisEnd { wall: w, end: 0 },
                DimRef::AxisEnd { wall: w, end: 1 },
            ],
            dir: (0.0, 0.0),
            side: 1.0,
            offset: 1.0,
            tier: 0,
            auto: false,
        })
        .unwrap();
    let h0 = db_hash(&f.m);
    let n = f.m.split_wall_at(w, (2.5, 0.05)).unwrap();
    close(f.m.wall_length(w).unwrap(), 2.5);
    close(f.m.wall_length(n).unwrap(), 3.5);
    assert_eq!(f.along(d).0, n);
    close(f.along(d).1, 1.5);
    let refs: String =
        f.m.sql()
            .query_row("SELECT refs FROM dim WHERE id=?1", [dim], |r| r.get(0))
            .unwrap();
    assert_eq!(refs, format!("X {w} 0;X {n} 1"));
    let v = f.m.dims(f.lv).unwrap();
    close(v.iter().find(|a| a.id == dim).unwrap().geom.value(), 6.0);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn dimensions_keep_their_number_when_a_wall_is_split() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let o = f.wall((6.0, 0.0), (6.0 + 4.0 * cos, 4.0 * sin));
    let arc = crate::WallSpec { a: (0.0, 10.0), b: (6.0, 10.0), level: f.lv, base_offset: 0.0, height: 3.0, wall_type: f.wt, offset0: None };
    let arc = f.m.add_arc_wall(&arc, 0.8).unwrap();
    let dim = |f: &mut Fx, kind, refs| {
        let s = DimSpec { level: f.lv, kind, refs, dir: (0.0, 0.0), side: 1.0, offset: 1.0, tier: 0, auto: false };
        f.m.add_dim(&s).unwrap()
    };
    let corner = dim(&mut f, DimKind::Angular, vec![DimRef::AxisLine { wall: w }, DimRef::AxisLine { wall: o }]);
    let ends = [1, 0].map(|end| DimRef::WallEnd { wall: arc, face: 0, end });
    let there = dim(&mut f, DimKind::ArcLength, vec![ends[1], ends[0]]);
    let back = dim(&mut f, DimKind::ArcLength, ends.to_vec());
    let grid = f.m.add_grid(&crate::GridSpec::line("1", (5.0, -1.0), (5.0, 9.0))).unwrap();
    let to_grid = dim(&mut f, DimKind::Linear, vec![DimRef::AxisEnd { wall: w, end: 0 }, DimRef::GridAt { grid, wall: w, side: 0 }]);
    let read = |f: &Fx, id: i64| {
        let a = f.m.dims(f.lv).unwrap().into_iter().find(|a| a.id == id).unwrap();
        assert!(!a.orphan, "dimension {id} lost its walls");
        a.geom.value()
    };
    close(read(&f, corner), 150.0);
    let long = read(&f, there);
    close(read(&f, back), long);
    let h0 = db_hash(&f.m);
    let parts = f.m.divide_wall(w, 3).unwrap();
    close(read(&f, corner), 150.0);
    close(read(&f, to_grid), 5.0);
    let at = f.m.dims(f.lv).unwrap().into_iter().find(|a| a.id == to_grid).unwrap().spec.refs[1];
    assert_eq!(at, DimRef::GridAt { grid, wall: parts[2], side: 0 }, "the axis is on the part it crosses");
    f.m.divide_wall(arc, 3).unwrap();
    close(read(&f, there), long);
    close(read(&f, back), long);
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn offset_and_align() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (5.0, 0.0));
    let n = f.m.offset_wall(w, 1.5, true).unwrap();
    assert_eq!(f.axis(n), ((0.0, 1.5), (5.0, 1.5)));
    let n2 = f.m.offset_wall(w, 0.5, false).unwrap();
    assert_eq!(f.axis(n2), ((0.0, -0.5), (5.0, -0.5)));
    // face 0 (left, +0.1) onto the line y = 3
    f.m.align(
        AlignEdge::WallFace { wall: w, face: 0 },
        (0.0, 3.0),
        (1.0, 3.0),
    )
    .unwrap();
    closep(f.axis(w).0, (0.0, 2.9));
    assert!(matches!(
        f.m.align(AlignEdge::WallAxis(w), (0.0, 0.0), (1.0, 1.0)),
        Err(Error::Modify(ModifyError::NotParallel))
    ));
    let st =
        f.m.add_slab_type(
            "S",
            &[LayerSpec {
                material: "C".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let s =
        f.m.add_slab(&SlabSpec {
            level: f.lv,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)],
            holes: vec![],
        })
        .unwrap();
    f.m.offset_slab(s, 0.5).unwrap();
    let q = f.m.slab_quantities(s).unwrap();
    close(q[0].area, 5.0 * 4.0);
    f.m.align(
        AlignEdge::SlabEdge { slab: s, idx: 0 },
        (0.0, 10.0),
        (1.0, 10.0),
    )
    .unwrap();
    closep(f.m.slab_rings(s).unwrap()[0][0], (-0.5, 10.0));
    assert!(f.m.offset_slab(s, -2.5).is_err());
}

#[test]
fn arc_wall_rotate_mirror_and_offset() {
    let mut f = fx();
    let w = f.wall((1.0, 0.0), (-1.0, 0.0));
    f.m.set_wall_bulge(w, 1.0).unwrap(); // semicircle r = 1, through (0, 1)
    let l0 = f.m.wall_length(w).unwrap();
    let out =
        f.m.mirror_elements(&[Target::Wall(w)], (0.0, 0.0), (1.0, 0.0), true)
            .unwrap();
    let Target::Wall(m) = out[0] else { panic!() };
    close(f.m.wall_length(m).unwrap(), l0);
    close(f.plan_area(m), f.plan_area(w));
    let n = f.m.offset_wall(w, 0.5, true).unwrap(); // left of a counter-clockwise arc faces the centre
    close(f.m.wall_length(n).unwrap(), std::f64::consts::PI * 0.5);
}

#[test]
fn other_kinds_follow_transform() {
    let mut f = fx();
    let cw =
        f.m.add_curtain_wall(&CurtainSpec {
            level: f.lv,
            name: "CW".into(),
            a: (0.0, 0.0),
            b: (4.0, 0.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: crate::curtain::GridLines::Spacing(1.0),
            v: crate::curtain::GridLines::Spacing(1.5),
            interior: crate::parse_section("r 0.05 0.1").unwrap(),
            border: crate::parse_section("r 0.05 0.1").unwrap(),
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    let v =
        f.m.add_view_def(&SectionSpec {
            kind: ViewKind::Section,
            name: "A".into(),
            a: (0.0, -1.0),
            b: (4.0, -1.0),
            depth: 5.0,
            far_clip: false,
            steps: vec![],
        })
        .unwrap();
    let h0 = db_hash(&f.m);
    let ts = [Target::Curtain(cw), Target::View(v)];
    f.m.mirror_elements(&ts, (0.0, 2.0), (1.0, 2.0), false)
        .unwrap();
    let s = f.m.view_def(v).unwrap();
    assert_eq!((s.a, s.b), ((4.0, 5.0), (0.0, 5.0)));
    let c = f.m.curtain_wall(cw).unwrap();
    assert_eq!((c.a, c.b), ((0.0, 4.0), (4.0, 4.0)));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
    let copies = f.m.copy_elements(&ts, &[(0.0, 10.0), (0.0, 20.0)]).unwrap();
    assert_eq!(copies.len(), 4);
}

/// Random operation sequences followed by a full undo give the original hash;
/// a failed operation does not change the state.
#[test]
fn random_sequences_undo_to_original() {
    let mut f = fx();
    let (ws, r) = f.room();
    f.door(ws[0], 1.0);
    f.door(ws[2], 2.0);
    let st =
        f.m.add_slab_type(
            "S",
            &[LayerSpec {
                material: "C".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let s =
        f.m.add_slab(&SlabSpec {
            level: f.lv,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)],
            holes: vec![],
        })
        .unwrap();
    let h0 = db_hash(&f.m);
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let all: Vec<Target> = ws
        .iter()
        .map(|w| Target::Wall(*w))
        .chain([Target::Room(r), Target::Slab(s), Target::Opening(1)])
        .collect();
    for _ in 0..2000 {
        let mut done = 0;
        for _ in 0..3 {
            let k = rnd();
            let t = all[(k % all.len() as u64) as usize];
            let x = ((k >> 8) % 7) as f64 - 3.0;
            let y = ((k >> 16) % 5) as f64 - 2.0;
            let w = ws[((k >> 24) % 4) as usize];
            let w2 = ws[((k >> 28) % 4) as usize];
            let before = db_hash(&f.m);
            let res = match (k >> 32) % 9 {
                0 => f.m.move_elements(&[t], (x * 0.1, y * 0.1)).map(|_| ()),
                1 => f.m.copy_elements(&[t], &[(x, y)]).map(|_| ()),
                2 => {
                    f.m.rotate_elements(&[t], (x, y), x * 0.3, k & 1 == 0)
                        .map(|_| ())
                }
                3 => {
                    f.m.mirror_elements(&[t], (x, 0.0), (x + y, 1.0), k & 1 == 0)
                        .map(|_| ())
                }
                4 => f.m.array_linear(&[t], 3, Spacing::Step((x, y))).map(|_| ()),
                5 => f.m.trim_corner(w, w2),
                6 => f.m.split_wall_at(w, (x.abs(), y.abs())).map(|_| ()),
                7 => f.m.offset_wall(w, 0.3 + x.abs(), k & 1 == 0).map(|_| ()),
                _ => f.m.array_radial(&[t], 3, (x, y), TAU).map(|_| ()),
            };
            match res {
                Ok(()) => done += 1,
                Err(_) => assert_eq!(db_hash(&f.m), before, "failed op left state"),
            }
        }
        for _ in 0..done {
            f.m.undo().unwrap();
        }
        assert_eq!(db_hash(&f.m), h0);
    }
}

fn hosted(f: &Fx, wall: i64, x: f64) -> i64 {
    f.m.sql()
        .execute(
            "INSERT INTO comp(level,ctype,x,y,z,rotation,mirror,host_wall,vals) \
             VALUES (?1,1,?2,0,0,0,0,?3,'{}')",
            rusqlite::params![f.lv, x, wall],
        )
        .unwrap();
    f.m.sql().last_insert_rowid()
}

fn comp_at(f: &Fx, c: i64) -> (i64, f64) {
    f.m.sql()
        .query_row("SELECT host_wall,x FROM comp WHERE id=?1", [c], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
}

#[test]
fn split_moves_hosted_components_and_undo_restores() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let (c1, c2) = (hosted(&f, w, 1.0), hosted(&f, w, 4.5));
    let h0 = db_hash(&f.m);
    let n = f.m.split_wall_at(w, (2.5, 0.0)).unwrap();
    assert_eq!(comp_at(&f, c1), (w, 1.0));
    let (hw, x) = comp_at(&f, c2);
    assert_eq!(hw, n);
    close(x, 2.0);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn trim_rebases_hosted_components_and_guards_bounds() {
    let mut f = fx();
    let r = f.wall((0.0, -1.0), (0.0, 5.0));
    let w = f.wall((1.0, 2.0), (6.0, 2.0));
    let c = hosted(&f, w, 3.0);
    f.m.trim_to(w, Reference::Wall(r)).unwrap();
    close(comp_at(&f, c).1, 4.0); // the start moved by −1
    let h = db_hash(&f.m);
    let e = f.m.trim_to(w, Reference::Line((3.5, 0.0), (3.5, 1.0)));
    assert_eq!(
        e.unwrap_err().to_string(),
        ModifyError::ComponentOutside(c).to_string()
    );
    assert_eq!(db_hash(&f.m), h);
}

fn wall_row_of(f: &Fx, w: i64) -> (i64, f64, f64, Option<f64>, f64) {
    f.m.sql()
        .query_row(
            "SELECT wtype,height,base_offset,offset0,bulge FROM wall WHERE id=?1",
            [w],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap()
}

fn slab_fx(f: &mut Fx, outer: Vec<P>) -> i64 {
    let st =
        f.m.add_slab_type(
            "S",
            &[LayerSpec {
                material: "C".into(),
                thickness: 0.25,
            }],
        )
        .unwrap();
    f.m.add_slab(&SlabSpec {
        level: f.lv,
        slab_type: st,
        offset: 0.1,
        outer,
        holes: vec![],
    })
    .unwrap()
}

#[test]
fn scale_walls_keeps_thickness() {
    let mut f = fx();
    let w = f.wall((1.0, 1.0), (5.0, 1.0));
    let arc = f.wall((1.0, 3.0), (5.0, 3.0));
    f.m.set_wall_bulge(arc, 0.25).unwrap();
    let l0 = f.m.wall_length(arc).unwrap();
    let t0 = wall_thickness(f.m.sql(), w).unwrap();
    let (r0, a0) = (wall_row_of(&f, w), wall_row_of(&f, arc));
    let h0 = db_hash(&f.m);
    let out =
        f.m.scale_elements(&[Target::Wall(w), Target::Wall(arc)], (1.0, 1.0), 2.0, false)
            .unwrap();
    assert!(out.is_empty());
    assert_eq!(f.axis(w), ((1.0, 1.0), (9.0, 1.0)));
    assert_eq!(f.axis(arc), ((1.0, 5.0), (9.0, 5.0)));
    // thickness, type, height, base offset and location line stay; the bulge is scale free,
    // so the arc radius doubles with its chord
    assert_eq!(wall_thickness(f.m.sql(), w).unwrap(), t0);
    assert_eq!(wall_row_of(&f, w), r0);
    assert_eq!(wall_row_of(&f, arc), a0);
    close(f.m.wall_length(arc).unwrap(), 2.0 * l0);
    // one gesture, one undo step
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn scale_slab_ring_about_point() {
    let mut f = fx();
    let s = slab_fx(&mut f, vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
    let ty = |f: &Fx| -> (i64, f64) {
        f.m.sql()
            .query_row("SELECT stype,offset FROM slab WHERE id=?1", [s], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    };
    let before = ty(&f);
    let h0 = db_hash(&f.m);
    f.m.scale_elements(&[Target::Slab(s)], (2.0, 1.0), 0.5, false)
        .unwrap();
    let rings = f.m.slab_rings(s).unwrap();
    let want = [(1.0, 0.5), (3.0, 0.5), (3.0, 2.0), (1.0, 2.0)];
    assert_eq!(rings[0].len(), 4);
    for (p, q) in rings[0].iter().zip(want) {
        closep(*p, q);
    }
    // the type (thickness) and the height offset stay
    assert_eq!(ty(&f), before);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn scale_openings_follow_host() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let d = f.door(w, 1.0);
    let c = hosted(&f, w, 3.0);
    let size = |f: &Fx| -> (f64, f64, f64) {
        f.m.sql()
            .query_row(
                "SELECT width,sill,height FROM opening WHERE id=?1",
                [d],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    };
    let s0 = size(&f);
    let h0 = db_hash(&f.m);
    f.m.scale_elements(&[Target::Wall(w)], (0.0, 0.0), 1.5, false)
        .unwrap();
    assert_eq!(f.axis(w), ((0.0, 0.0), (9.0, 0.0)));
    let (host, along) = f.along(d);
    assert_eq!(host, w);
    close(along, 1.5);
    assert_eq!(size(&f), s0, "opening sizes are type sizes");
    let (ch, cx) = comp_at(&f, c);
    assert_eq!(ch, w);
    close(cx, 4.5);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
    // shrunk below the door: refused with the reason, nothing changes
    let e = f.m.scale_elements(&[Target::Wall(w)], (0.0, 0.0), 0.15, false);
    assert_eq!(
        e.unwrap_err().to_string(),
        Error::Modify(ModifyError::OpeningOutside(d)).to_string()
    );
    assert_eq!(db_hash(&f.m), h0);
    // an opening or a hosted component alone has no scale of its own
    for t in [Target::Opening(d), Target::Component(c)] {
        assert!(matches!(
            f.m.scale_elements(&[t], (0.0, 0.0), 2.0, false),
            Err(Error::Modify(ModifyError::Unsupported(..)))
        ));
    }
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn scale_copy_returns_targets() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (4.0, 0.0));
    let d = f.door(w, 1.0);
    let s = slab_fx(&mut f, vec![(0.0, 1.0), (2.0, 1.0), (2.0, 2.0), (0.0, 2.0)]);
    let h0 = db_hash(&f.m);
    let out =
        f.m.scale_elements(&[Target::Wall(w), Target::Slab(s)], (0.0, -1.0), 3.0, true)
            .unwrap();
    assert_eq!(out.len(), 2);
    let Some(&Target::Wall(nw)) = out.iter().find(|t| matches!(t, Target::Wall(_))) else {
        panic!("{out:?}")
    };
    let Some(&Target::Slab(ns)) = out.iter().find(|t| matches!(t, Target::Slab(_))) else {
        panic!("{out:?}")
    };
    assert!(nw != w && ns != s);
    // originals stay where they were
    assert_eq!(f.axis(w), ((0.0, 0.0), (4.0, 0.0)));
    close(f.along(d).1, 1.0);
    assert_eq!(f.axis(nw), ((0.0, 2.0), (12.0, 2.0)));
    let nd: i64 =
        f.m.sql()
            .query_row("SELECT id FROM opening WHERE wall=?1", [nw], |r| r.get(0))
            .unwrap();
    close(f.along(nd).1, 3.0);
    closep(f.m.slab_rings(ns).unwrap()[0][2], (6.0, 8.0));
    closep(f.m.slab_rings(s).unwrap()[0][2], (2.0, 2.0));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn scale_refuses_nonpositive_factor() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (4.0, 0.0));
    let h0 = db_hash(&f.m);
    for k in [0.0, -1.0, -0.0, f64::NAN, f64::INFINITY] {
        for copy in [false, true] {
            let e = f.m.scale_elements(&[Target::Wall(w)], (0.0, 0.0), k, copy);
            assert!(matches!(e, Err(Error::Invalid(_))), "{k}: {e:?}");
        }
    }
    assert_eq!(db_hash(&f.m), h0);
    assert!(f.m.scale_elements(&[], (0.0, 0.0), 2.0, false).is_err());
    assert_eq!(db_hash(&f.m), h0);
    // the refusals left no undo step: one undo takes back the wall itself
    f.m.undo().unwrap();
    assert_eq!(
        f.m.sql()
            .query_row("SELECT count(*) FROM wall", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn scale_refuses_groups_and_pinned() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (4.0, 0.0));
    let g = f.wall((0.0, 2.0), (4.0, 2.0));
    f.m.group_create("G", &[("wall", g)]).unwrap();
    f.m.pin(&[("wall", w)]).unwrap();
    let h0 = db_hash(&f.m);
    let e = f.m.scale_elements(&[Target::Wall(g)], (0.0, 0.0), 2.0, false);
    assert!(e.unwrap_err().to_string().contains("ungroup"));
    assert!(f.m.scale_elements(&[Target::Wall(w)], (0.0, 0.0), 2.0, false).is_err());
    // a mixed selection is refused whole
    let both = [Target::Wall(w), Target::Wall(g)];
    assert!(f.m.scale_elements(&both, (0.0, 0.0), 2.0, false).is_err());
    assert_eq!(db_hash(&f.m), h0);
    assert_eq!(f.axis(w), ((0.0, 0.0), (4.0, 0.0)));
    // a scaled copy of a group member is a free element
    let out = f.m.scale_elements(&[Target::Wall(g)], (0.0, 0.0), 2.0, true).unwrap();
    assert_eq!(out.len(), 1);
}

#[test]
fn scale_detail_line_points_keep_sizes() {
    let line = crate::AnnoShape::Line {
        pts: vec![(1.0, 1.0), (3.0, 2.0)],
        closed: false,
    };
    let s = line.transformed(crate::AnnoXf::Scale { o: (1.0, 1.0), k: 2.0 });
    let crate::AnnoShape::Line { pts, .. } = s else { panic!() };
    closep(pts[0], (1.0, 1.0));
    closep(pts[1], (5.0, 3.0));
    let bad = line.transformed(crate::AnnoXf::Scale { o: (0.0, 0.0), k: 0.0 });
    let crate::AnnoShape::Line { pts, .. } = bad else { panic!() };
    assert!(pts.iter().all(|p| p.0.is_nan()), "the shape check refuses it");
}

#[test]
fn tr1_trim_keeps_clicked_side() {
    let mut f = fx();
    let r = f.wall((3.0, -1.0), (3.0, 5.0));
    let w = f.wall((0.0, 2.0), (6.0, 2.0));
    let d = f.door(w, 1.0);
    f.m.trim_to_at(w, Reference::Wall(r), Some((1.0, 2.0))).unwrap();
    assert_eq!(f.axis(w), ((0.0, 2.0), (3.0, 2.0)));
    close(f.along(d).1, 1.0);
    f.m.undo().unwrap();
    assert_eq!(f.axis(w), ((0.0, 2.0), (6.0, 2.0)));
}

#[test]
fn tr1_click_far_side_keeps_far_part() {
    let mut f = fx();
    let r = f.wall((3.0, -1.0), (3.0, 5.0));
    let w = f.wall((0.0, 2.0), (6.0, 2.0));
    // click nearer to end a than the boundary would move the near end: the far part must stay
    f.m.trim_to_at(w, Reference::Wall(r), Some((5.0, 2.0))).unwrap();
    assert_eq!(f.axis(w), ((3.0, 2.0), (6.0, 2.0)));
    // click exactly on the boundary is refused and changes nothing
    let h = db_hash(&f.m);
    let e = f.m.trim_to_at(w, Reference::Line((4.0, 0.0), (4.0, 1.0)), Some((4.0, 2.0)));
    assert_eq!(e.unwrap_err().to_string(), ModifyError::OnBoundary.to_string());
    assert_eq!(db_hash(&f.m), h);
}

#[test]
fn tr2_extend_to_boundary() {
    let mut f = fx();
    let r = f.wall((0.0, -1.0), (0.0, 5.0));
    let w = f.wall((1.0, 2.0), (6.0, 2.0));
    f.m.trim_to_at(w, Reference::Wall(r), Some((1.5, 2.0))).unwrap();
    assert_eq!(f.axis(w), ((0.0, 2.0), (6.0, 2.0)));
}

#[test]
fn trim_corner_keeps_clicked_parts_when_crossing() {
    let mut f = fx();
    let a = f.wall((0.0, 2.0), (6.0, 2.0));
    let b = f.wall((3.0, 0.0), (3.0, 5.0));
    f.m.trim_corner_at(a, b, Some((1.0, 2.0)), Some((3.0, 4.0))).unwrap();
    assert_eq!(f.axis(a), ((0.0, 2.0), (3.0, 2.0)));
    assert_eq!(f.axis(b), ((3.0, 2.0), (3.0, 5.0)));
    f.m.undo().unwrap();
    assert_eq!(f.axis(a), ((0.0, 2.0), (6.0, 2.0)));
    assert_eq!(f.axis(b), ((3.0, 0.0), (3.0, 5.0)));
}

#[test]
fn trim_corner_extends_short_walls_unchanged() {
    let mut f = fx();
    let a = f.wall((0.0, 0.0), (2.0, 0.0));
    let b = f.wall((4.0, 1.0), (4.0, 3.0));
    f.m.trim_corner_at(a, b, Some((1.0, 0.0)), Some((4.0, 2.0))).unwrap();
    assert_eq!(f.axis(a), ((0.0, 0.0), (4.0, 0.0)));
    assert_eq!(f.axis(b), ((4.0, 0.0), (4.0, 3.0)));
    let c = f.wall((0.0, 5.0), (2.0, 5.0));
    let d = f.wall((4.0, 6.0), (4.0, 8.0));
    f.m.trim_corner(c, d).unwrap();
    assert_eq!(f.axis(c), ((0.0, 5.0), (4.0, 5.0)));
    assert_eq!(f.axis(d), ((4.0, 5.0), (4.0, 8.0)));
}

#[test]
fn trim_corner_click_on_corner_refused() {
    let mut f = fx();
    let a = f.wall((0.0, 2.0), (6.0, 2.0));
    let b = f.wall((3.0, 0.0), (3.0, 5.0));
    let h = db_hash(&f.m);
    let e = f.m.trim_corner_at(a, b, Some((1.0, 2.0)), Some((3.0, 2.0)));
    assert_eq!(e.unwrap_err().to_string(), ModifyError::OnBoundary.to_string());
    assert_eq!(db_hash(&f.m), h);
}

#[test]
fn divide_wall_into_equal_parts_is_one_undo() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let d = f.door(w, 4.5);
    let h0 = db_hash(&f.m);
    let parts = f.m.divide_wall(w, 3).unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], w);
    for p in &parts {
        close(f.m.wall_length(*p).unwrap(), 2.0);
    }
    assert_eq!(f.along(d).0, parts[2]);
    close(f.along(d).1, 0.5);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn divide_wall_rejects_bad_counts_without_change() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let h0 = db_hash(&f.m);
    assert!(f.m.divide_wall(w, 1).is_err());
    assert!(f.m.divide_wall(w, MAX_DIVIDE + 1).is_err());
    assert_eq!(db_hash(&f.m), h0);
}

fn level_of(f: &Fx, wall: i64) -> (i64, f64) {
    f.m.sql()
        .query_row("SELECT level, base_offset FROM wall WHERE id=?1", [wall], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

#[test]
fn a_copy_that_rises_lands_on_the_level_there_or_gains_the_offset_and_undoes() {
    let mut f = fx();
    let up = f.m.add_level("L2", 3.0).unwrap();
    let w = f.wall((0.0, 0.0), (5.0, 0.0));
    let d = f.door(w, 2.0);
    let before = db_hash(&f.m);
    // one storey up: onto the level at 3 m, hosted door along
    let made = f.m.copy_elements_z(&[Target::Wall(w)], &[(0.0, 0.0, 3.0)]).unwrap();
    let Some(Target::Wall(c)) = made.iter().copied().find(|t| matches!(t, Target::Wall(_))) else {
        panic!("{made:?}")
    };
    assert_eq!(level_of(&f, c), (up, 0.0));
    assert_eq!(level_of(&f, w), (f.lv, 0.0), "the original stays");
    assert_eq!(f.axis(c), f.axis(w));
    assert_eq!(f.m.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    let _ = d;
    // no level at 1.5 m: the copy keeps its level and gains the offset
    let made = f.m.copy_elements_z(&[Target::Wall(w)], &[(1.0, 0.0, 1.5)]).unwrap();
    let Some(Target::Wall(c2)) = made.iter().copied().find(|t| matches!(t, Target::Wall(_))) else {
        panic!("{made:?}")
    };
    assert_eq!(level_of(&f, c2), (f.lv, 1.5));
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before, "each rising copy is one undo step");
}

#[test]
fn a_rising_copy_refuses_a_lone_door_and_lifts_by_offset_without_a_level() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (5.0, 0.0));
    let d = f.door(w, 2.0);
    // a door without its wall would land on the same wall again
    let e = f.m.copy_elements_z(&[Target::Opening(d)], &[(0.0, 0.0, 3.0)]).unwrap_err();
    assert!(e.to_string().contains("select the wall"), "{e}");
    // no level above: the wall gains its offsets
    let made = f.m.copy_elements_z(&[Target::Wall(w)], &[(0.0, 2.0, 3.0)]).unwrap();
    let Some(Target::Wall(c)) = made.iter().copied().find(|t| matches!(t, Target::Wall(_))) else {
        panic!("{made:?}")
    };
    assert_eq!(level_of(&f, c), (f.lv, 3.0));
}

/// A rise of 0.5 m at 1:12 is a run of 6 m, on the ground and 3 m up.
#[test]
fn a_ramp_without_a_top_level_keeps_its_rise_when_copied_up() {
    let mut f = fx();
    let mut s = crate::RampSpec::new(f.lv, None, vec![(0.0, 0.0), (6.0, 0.0)]);
    s.top_offset = 0.5;
    let r = f.m.add_ramp(&s).unwrap();
    let before = db_hash(&f.m);
    let made = f.m.copy_elements_z(&[Target::Ramp(r)], &[(0.0, 0.0, 3.0)]).unwrap();
    let [Target::Ramp(n)] = made[..] else { panic!("{made:?}") };
    let c = f.m.ramp(n).unwrap();
    assert_eq!((c.level, c.base_offset, c.top_offset), (f.lv, 3.0, 0.5));
    let q = f.m.ramp_qty(n).unwrap();
    assert!((q.rise - 0.5).abs() < 1e-9 && (q.run - 6.0).abs() < 1e-9, "{q:?}");
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

/// No level 1.5 m up: the stair gains offsets, a railing on it follows, a drawn one rises itself.
#[test]
fn railings_go_up_with_a_stair_where_no_level_is() {
    use crate::{RailingHost, RailingSpec, StairSpec};
    let mut f = fx();
    let up = f.m.add_level("L2", 3.0).unwrap();
    let st = f.m.add_stair(&StairSpec::straight(f.lv, up, (0.0, 0.0), 0.0)).unwrap();
    let on = f.m.add_railing(&RailingSpec::new(f.lv, RailingHost::Stair { stair: st, side: 0 })).unwrap();
    let path = vec![(0.0, 5.0, 0.0), (2.0, 5.0, 0.25)];
    let free = f.m.add_railing(&RailingSpec::new(f.lv, RailingHost::Path(path))).unwrap();
    let before = db_hash(&f.m);
    let all = [Target::Stair(st), Target::Railing(on), Target::Railing(free)];
    f.m.copy_elements_z(&all, &[(0.0, 10.0, 1.5)]).unwrap();
    let new: Vec<i64> = f.m.railings(f.lv).unwrap().into_iter().filter(|r| *r != on && *r != free).collect();
    assert_eq!(new.len(), 2);
    for (o, n) in [on, free].into_iter().zip(new) {
        let (a, b) = (f.m.railing_geom(o).unwrap().path, f.m.railing_geom(n).unwrap().path);
        assert_eq!(a.len(), b.len());
        for (p, q) in a.iter().zip(&b) {
            assert!((q.z - p.z - 1.5).abs() < 1e-9 && (q.y - p.y - 10.0).abs() < 1e-9, "{p:?} {q:?}");
        }
    }
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

fn one_f(f: &Fx, sql: &str, id: i64) -> f64 {
    f.m.sql().query_row(sql, [id], |r| r.get(0)).unwrap()
}

#[test]
fn a_rising_copy_of_a_curtain_wall_lands_on_the_level_or_gains_the_offset_and_undoes() {
    use crate::{CurtainSpec, GridLines};
    let mut f = fx();
    let up = f.m.add_level("L2", 3.0).unwrap();
    let sec = crate::parse_section("r 0.05 0.1").unwrap();
    let cw = f
        .m
        .add_curtain_wall(&CurtainSpec {
            level: f.lv,
            name: "CW".into(),
            a: (0.0, 0.0),
            b: (4.0, 0.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.0),
            v: GridLines::Spacing(1.5),
            interior: sec,
            border: sec,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    let before = db_hash(&f.m);
    // two offsets, only +3 has a level: one copy on L2, one on L1 raised by 6
    let made = f.m.copy_elements_z(&[Target::Curtain(cw)], &[(0.0, 5.0, 3.0), (0.0, 6.0, 6.0)]).unwrap();
    let ids: Vec<i64> = made.iter().filter_map(|t| if let Target::Curtain(i) = t { Some(*i) } else { None }).collect();
    assert_eq!(ids.len(), 2);
    let row = |id| -> (i64, f64) {
        f.m.sql()
            .query_row("SELECT level, base_offset FROM curtain_wall WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    };
    assert_eq!(row(ids[0]), (up, 0.0));
    assert_eq!(row(ids[1]), (f.lv, 6.0));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

#[test]
fn a_rising_copy_lifts_beams_runs_and_components() {
    use crate::{BeamJoin, BeamSpec, CompSpec, Just, MemberShape, PipeMaterial, RunSpec, SystemKind};
    let mut f = fx();
    let mt = f.m.add_member_type("B", &MemberShape::Rect { b: 0.2, h: 0.4 }, "Concrete").unwrap();
    let beam = f
        .m
        .add_beam(&BeamSpec {
            top_level: None,
            level: f.lv,
            member_type: mt,
            a: (0.0, 0.0, 3.0),
            b: (4.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Pos,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        })
        .unwrap();
    let sys = f.m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let run = f
        .m
        .add_mep_run(&RunSpec::pipe(sys, f.lv, PipeMaterial::Copper, 15, vec![(0.0, 2.0, 1.0), (2.0, 2.0, 1.0)]).unwrap())
        .unwrap();
    let family = f.m.load_library_family("Sink").unwrap();
    let ctype = f.m.comp_types(family).unwrap()[0].0;
    let comp = f.m.add_component(&CompSpec::at(f.lv, ctype, 1.0, 3.0)).unwrap();
    let z0 = one_f(&f, "SELECT z FROM comp WHERE id=?1", comp);
    let before = db_hash(&f.m);
    let made = f
        .m
        .copy_elements_z(&[Target::Beam(beam), Target::MepRun(run), Target::Component(comp)], &[(0.0, 4.0, 2.5)])
        .unwrap();
    assert_eq!(made.len(), 3);
    for t in made {
        match t {
            Target::Beam(b) => {
                assert_eq!(one_f(&f, "SELECT az FROM beam WHERE id=?1", b), 5.5);
                assert_eq!(one_f(&f, "SELECT bz FROM beam WHERE id=?1", b), 5.5);
            }
            Target::MepRun(r) => {
                let text: String = f.m.sql().query_row("SELECT points FROM mep_run WHERE id=?1", [r], |x| x.get(0)).unwrap();
                let pts = crate::mep::parse_points(&text).unwrap();
                assert!(pts.iter().all(|p| (p.2 - 3.5).abs() < 1e-9), "{pts:?}");
            }
            Target::Component(c) => assert!((one_f(&f, "SELECT z FROM comp WHERE id=?1", c) - z0 - 2.5).abs() < 1e-9),
            other => panic!("{other:?}"),
        }
    }
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

#[test]
fn mirror_keeps_openings_and_the_profile_of_a_profiled_wall() {
    use ddc_geom::sketch::ElevationProfile;
    for copy in [true, false] {
        let mut f = fx();
        let w = f.wall((0.0, 0.0), (6.0, 0.0));
        let slope = ElevationProfile {
            outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 3.0)],
            holes: vec![],
        };
        f.m.set_wall_profile(w, Some(&slope)).unwrap();
        let d = f.door(w, 1.0);
        f.m.set_opening_swing(d, Swing { side: false, hinge: false }).unwrap();
        let out = f.m.mirror_elements(&[Target::Wall(w)], (10.0, 0.0), (10.0, 1.0), copy).unwrap();
        let nw = if copy {
            let Target::Wall(nw) = out[0] else { panic!() };
            nw
        } else {
            w
        };
        let n: i64 = f.m.sql()
            .query_row("SELECT count(*) FROM opening WHERE wall=?1", [nw], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "copy={copy}: the door stays on the mirrored wall");
        let nd: i64 = f.m.sql()
            .query_row("SELECT id FROM opening WHERE wall=?1", [nw], |r| r.get(0))
            .unwrap();
        assert!(f.m.opening_swing(nd).unwrap().hinge, "copy={copy}: hand follows the mirror");
        // the tall end was at x=6; the mirror puts it at x=14
        let (a, b) = f.axis(nw);
        let p = f.m.wall_profile(nw).unwrap().expect("profile survives the mirror");
        let hi = p.outer.iter().fold((0.0, 0.0), |m, q| if q.1 > m.1 { *q } else { m });
        let tall_x = if a.0 > b.0 { a.0 - hi.0 } else { a.0 + hi.0 };
        close(tall_x, 14.0);
    }
}

#[test]
fn scale_scales_the_profile_of_a_profiled_wall() {
    use ddc_geom::sketch::ElevationProfile;
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let p = ElevationProfile {
        outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 3.0)],
        holes: vec![],
    };
    f.m.set_wall_profile(w, Some(&p)).unwrap();
    f.m.scale_elements(&[Target::Wall(w)], (0.0, 0.0), 2.0, false).unwrap();
    let got = f.m.wall_profile(w).unwrap().expect("profile kept");
    assert_eq!(got.outer, vec![(0.0, 0.0), (12.0, 0.0), (12.0, 4.0), (0.0, 3.0)]);
}

#[test]
fn lone_opening_mirror_stays_hosted_and_turns_its_hand_or_side() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (10.0, 0.0));
    let d = f.door(w, 1.0);
    let flags = |f: &Fx| -> (i64, i64) {
        f.m.sql()
            .query_row("SELECT swing_hinge, swing_side FROM opening WHERE id=?1", [d], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    };
    let (h0, s0) = flags(&f);
    // across the wall: the door slides to the mirrored place, the hinge side turns
    f.m.mirror_elements(&[Target::Opening(d)], (5.0, -1.0), (5.0, 1.0), false).unwrap();
    assert_eq!(f.along(d).0, w);
    close(f.along(d).1, 10.0 - 1.0 - 0.9);
    assert_eq!(flags(&f), (1 - h0, s0));
    // along the wall's own line: the place stays, the swing side turns
    f.m.mirror_elements(&[Target::Opening(d)], (0.0, 0.0), (1.0, 0.0), false).unwrap();
    close(f.along(d).1, 10.0 - 1.0 - 0.9);
    assert_eq!(flags(&f), (1 - h0, 1 - s0));
    // a line that takes it off the wall, or any turn, is refused and changes nothing
    let h = db_hash(&f.m);
    assert!(f.m.mirror_elements(&[Target::Opening(d)], (0.0, 1.0), (1.0, 1.0), false).is_err());
    assert!(f.m.rotate_elements(&[Target::Opening(d)], (0.0, 0.0), 1.0, false).is_err());
    assert_eq!(db_hash(&f.m), h);
}

/// An opening moved or copied onto another one of its wall is refused and nothing changes; past it,
/// above it, together with it, or away from an overlap the file already had is fine.
#[test]
fn an_opening_does_not_land_on_another() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (10.0, 0.0));
    let (a, b) = (f.door(w, 1.0), f.door(w, 4.0));
    let high = f.m.add_opening(w, &OpeningSpec { along: 7.0, width: 0.9, sill: 2.3, height: 0.5, kind: "window".into() }).unwrap();
    let h = db_hash(&f.m);
    let on = format!("opening {a} would overlap opening {b}");
    assert_eq!(f.m.move_elements(&[Target::Opening(a)], (2.5, 0.0)).unwrap_err().to_string(), on);
    assert!(f.m.copy_elements(&[Target::Opening(a)], &[(3.0, 0.0)]).is_err());
    assert!(f.m.copy_elements(&[Target::Opening(a)], &[(5.0, 0.0), (5.4, 0.0)]).is_err(), "two copies on each other");
    assert!(f.m.array_linear(&[Target::Opening(a)], 3, Spacing::Step((0.5, 0.0))).is_err());
    assert!(f.m.mirror_elements(&[Target::Opening(a)], (3.0, -1.0), (3.0, 1.0), false).is_err());
    assert_eq!(db_hash(&f.m), h);

    // edge to edge
    f.m.move_elements(&[Target::Opening(a)], (2.1, 0.0)).unwrap();
    close(f.along(a).1, 3.1);
    // both at once: each passes over the other's old place
    f.m.move_elements(&[Target::Opening(a), Target::Opening(b)], (0.5, 0.0)).unwrap();
    close(f.along(b).1, 4.5);
    // under the high window
    f.m.move_elements(&[Target::Opening(b)], (2.5, 0.0)).unwrap();
    close(f.along(b).1, f.along(high).1);

    // an overlap saved earlier does not hold the opening in place
    f.m.sql().execute("UPDATE opening SET along=6.8 WHERE id=?1", [a]).unwrap();
    f.m.move_elements(&[Target::Opening(a)], (-0.2, 0.0)).unwrap();
    f.m.move_elements(&[Target::Opening(a)], (-3.0, 0.0)).unwrap();
    close(f.along(a).1, 3.6);
}

/// An opening of an arc wall slides along the arc to the place nearest to where it was dragged.
#[test]
fn an_opening_slides_along_its_arc_wall() {
    use std::f64::consts::PI;
    let mut f = fx();
    // half circle r = 5 about the origin, counter-clockwise from (5, 0)
    let w = f.wall((5.0, 0.0), (-5.0, 0.0));
    f.m.set_wall_bulge(w, 1.0).unwrap();
    let l = 5.0 * PI;
    let d = f.door(w, l / 4.0 - 0.45);
    let h = db_hash(&f.m);
    // middle of the door at 45 degrees, dragged to the top of the arc
    let q = 5.0 * 0.5f64.sqrt();
    f.m.move_elements(&[Target::Opening(d)], (-q, 5.0 - q)).unwrap();
    assert_eq!(f.along(d).0, w);
    close(f.along(d).1, l / 2.0 - 0.45);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h);
    // straight off the wall: it stays where it is
    f.m.move_elements(&[Target::Opening(d)], (q, q)).unwrap();
    close(f.along(d).1, l / 4.0 - 0.45);
    // past the wall end, or to the centre of the arc, where no place is nearest
    let h = db_hash(&f.m);
    let e = f.m.move_elements(&[Target::Opening(d)], (5.0 - q, -q)).unwrap_err();
    assert_eq!(e.to_string(), ModifyError::OpeningOutside(d).to_string());
    assert!(f.m.move_elements(&[Target::Opening(d)], (-q, -q)).is_err());
    assert_eq!(db_hash(&f.m), h);
}

#[test]
fn a_component_on_an_arc_wall_moves_along_it() {
    use std::f64::consts::PI;
    let mut f = fx();
    // half circle r = 5 about the origin, counter-clockwise from (5, 0)
    let w = f.wall((5.0, 0.0), (-5.0, 0.0));
    f.m.set_wall_bulge(w, 1.0).unwrap();
    let l = 5.0 * PI;
    let c = hosted(&f, w, l / 4.0);
    let off = |f: &Fx| -> f64 { f.m.sql().query_row("SELECT y FROM comp WHERE id=?1", [c], |r| r.get(0)).unwrap() };
    let h = db_hash(&f.m);
    let q = 5.0 * 0.5f64.sqrt();
    // from 45 degrees to 1 m inside the top of the arc
    f.m.move_elements(&[Target::Component(c)], (-q, 4.0 - q)).unwrap();
    assert_eq!(comp_at(&f, c).0, w);
    close(comp_at(&f, c).1, l / 2.0);
    close(off(&f), 1.0);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h, "one undo step");
    // past the wall end, or to the centre, where no place is nearest
    let e = f.m.move_elements(&[Target::Component(c)], (5.0 - q, -1.0 - q)).unwrap_err();
    assert_eq!(e.to_string(), ModifyError::OffWall(w).to_string());
    assert!(f.m.move_elements(&[Target::Component(c)], (-q, -q)).is_err());
    assert_eq!(db_hash(&f.m), h);
}

#[test]
fn moving_a_wall_of_two_storeys_drags_the_partitions_of_both() {
    let mut f = fx();
    let ground = f.lv;
    let tall = f
        .m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: ground, base_offset: 0.0, height: 6.0, wall_type: f.wt, offset0: None })
        .unwrap();
    let low = f.wall((3.0, 0.0), (3.0, 4.0));
    let up = f.m.add_level("L2", 3.0).unwrap();
    f.lv = up;
    let high = f.wall((4.0, 0.0), (4.0, 4.0));
    let d = f.door(high, 2.0);
    // this one stands on the upper level's own wall, which stays
    let own = f.wall((5.5, 0.0), (8.0, 0.0));
    let on_own = f.wall((7.0, 0.0), (7.0, 4.0));
    f.lv = f.m.add_level("L3", 6.0).unwrap();
    let roof = f.wall((4.0, 0.0), (4.0, 4.0));
    let h = db_hash(&f.m);
    f.m.move_elements(&[Target::Wall(tall)], (0.0, -1.0)).unwrap();
    closep(f.axis(low).0, (3.0, -1.0));
    closep(f.axis(high).0, (4.0, -1.0));
    closep(f.axis(high).1, (4.0, 4.0));
    close(f.along(d).1, 3.0);
    closep(f.axis(own).0, (5.5, 0.0));
    closep(f.axis(on_own).0, (7.0, 0.0));
    closep(f.axis(roof).0, (4.0, 0.0));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h, "one undo step");
}

#[test]
fn a_refused_lift_names_the_host_to_lift() {
    use crate::{Anchor, BraceSpec, ColumnSpec, MemberHost};
    let mut f = fx();
    let top = f.m.add_level("Top", 6.0).unwrap();
    let mt = f
        .m
        .add_member_type("C", &ddc_geom::member::Shape::Rect { b: 0.3, h: 0.3 }, "Steel")
        .unwrap();
    let lv = f.lv;
    let mut column = |x: f64| {
        f.m.add_column(&ColumnSpec {
            level: lv,
            top_level: Some(top),
            member_type: mt,
            structural: true,
            at: (x, 0.0),
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap()
    };
    let (c1, c2) = (column(0.0), column(5.0));
    let footing = f
        .m
        .add_footing(&crate::FootingSpec {
            level: lv,
            column: Some(c1),
            at: (0.0, 0.0),
            rotation: 0.0,
            round: false,
            steps: vec![crate::FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
            top_offset: 0.0,
            material: "C".into(),
        })
        .unwrap();
    let on = |id| Some(Anchor { host: MemberHost::Column, id, t: 0.1 });
    let brace = f
        .m
        .add_brace(&BraceSpec {
            level: lv,
            member_type: mt,
            a: (0.0, 0.0, 0.3),
            b: (5.0, 0.0, 2.7),
            start: on(c1),
            end: on(c2),
            rotation: 0.0,
        })
        .unwrap();
    let h = db_hash(&f.m);
    let mut no = |ts: &[Target]| f.m.lift_elements(ts, 0.4).unwrap_err().to_string();
    let e = no(&[Target::Footing(footing)]);
    assert!(e.contains(&format!("lift column {c1} instead")), "{e}");
    let e = no(&[Target::Brace(brace)]);
    assert!(e.contains(&format!("lift column {c1} and column {c2} instead")), "{e}");
    let e = no(&[Target::Column(c1), Target::Brace(brace)]);
    assert!(e.contains(&format!("lift column {c2} instead")), "{e}");
    assert_eq!(db_hash(&f.m), h, "a refused lift changes nothing");
    // lifted with its host it goes up, and undo brings everything back
    f.m.lift_elements(&[Target::Column(c1), Target::Footing(footing)], 0.4).unwrap();
    assert_ne!(db_hash(&f.m), h);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h);
}

#[test]
fn lift_raises_every_kind_with_a_height_and_undo_restores() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (10.0, 0.0));
    let d = f.door(w, 1.0);
    let footing = f
        .m
        .add_footing(&crate::FootingSpec {
            level: f.lv,
            column: None,
            at: (20.0, 0.0),
            rotation: 0.0,
            round: false,
            steps: vec![crate::FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
            top_offset: 0.0,
            material: "C".into(),
        })
        .unwrap();
    let top = |f: &Fx, sql: &str| -> f64 { f.m.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
    let (base, sill) = (top(&f, "SELECT base_offset FROM wall"), top(&f, "SELECT sill FROM opening"));
    let h = db_hash(&f.m);
    f.m.lift_elements(&[Target::Wall(w), Target::Opening(d), Target::Footing(footing)], 0.4).unwrap();
    close(top(&f, "SELECT base_offset FROM wall"), base + 0.4);
    close(top(&f, "SELECT sill FROM opening"), sill);
    close(top(&f, "SELECT top_offset FROM iso_footing"), 0.4);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h);
    // a door cannot leave its wall, and what has no height is refused; nothing changes
    assert!(f.m.lift_elements(&[Target::Opening(d)], 50.0).is_err());
    let sep = f.m.add_room_sep(&crate::SepSpec { level: f.lv, a: (0.0, 5.0), b: (5.0, 5.0) }).unwrap();
    let h = db_hash(&f.m);
    assert!(f.m.lift_elements(&[Target::Wall(w), Target::RoomSep(sep)], 0.4).is_err());
    assert_eq!(db_hash(&f.m), h);
}

/// The height of a fitting counts from its wall or floor: lifted or copied up with it, it keeps
/// its place on the host.
#[test]
fn fittings_rise_once_with_their_host() {
    use crate::{CompHost, CompSpec};
    let family = |host: &str| {
        format!(
            "family Box_{host}\ncategory furniture\nhost {host}\nparam H length type 200mm\n\
             extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Small\" H=200mm\n"
        )
    };
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let st = f.m.add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 1.0), (6.0, 1.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    let mut put = |word: &str, host: CompHost, z: f64| {
        let id = f.m.load_family(&family(word)).unwrap();
        let ctype = f.m.comp_types(id).unwrap()[0].0;
        let mut s = CompSpec::at(f.lv, ctype, 2.0, if word == "wall" { 0.1 } else { 2.0 });
        s.host = host;
        s.at.2 = z;
        f.m.add_component(&s).unwrap()
    };
    let lamp = put("wall", CompHost::Wall(w), 1.5);
    let chair = put("face", CompHost::Floor(slab), 0.25);
    let z = |m: &Model, id: i64| m.component(id).unwrap().at.2;
    let h = db_hash(&f.m);
    let hosts = [Target::Wall(w), Target::Slab(slab)];
    let all = [hosts[0], hosts[1], Target::Component(lamp), Target::Component(chair)];
    for ts in [&hosts[..], &all[..]] {
        f.m.lift_elements(ts, 0.4).unwrap();
        close(z(&f.m, lamp), 1.5);
        close(z(&f.m, chair), 0.25);
        f.m.undo().unwrap();
        assert_eq!(db_hash(&f.m), h);
        // no level at 1.5 m: the copies gain the offset
        let made = f.m.copy_elements_z(ts, &[(0.0, 10.0, 1.5)]).unwrap();
        assert!(made.iter().any(|t| matches!(t, Target::Wall(_))));
        let mut st = f.m.sql().prepare("SELECT z FROM comp WHERE id NOT IN (?1,?2) ORDER BY z").unwrap();
        let got: Vec<f64> = st.query_map([lamp, chair], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        drop(st);
        assert!(got.iter().all(|z| (z - 1.5).abs() < 1e-9 || (z - 0.25).abs() < 1e-9), "{got:?}");
        assert!(got.iter().any(|z| (z - 1.5).abs() < 1e-9), "the lamp is copied with its wall");
        f.m.undo().unwrap();
        assert_eq!(db_hash(&f.m), h);
    }
    // alone it goes up its host
    f.m.lift_elements(&[Target::Component(lamp), Target::Component(chair)], 0.4).unwrap();
    close(z(&f.m, lamp), 1.9);
    close(z(&f.m, chair), 0.65);
}

/// A floor with a chair on it.
fn floor_and_chair(f: &mut Fx) -> (i64, i64) {
    let st = f.m.add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 1.0), (6.0, 1.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    let text = "family Chair\ncategory furniture\nhost face\nparam H length type 200mm\n\
                extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Small\" H=200mm\n";
    let family = f.m.load_family(text).unwrap();
    let ctype = f.m.comp_types(family).unwrap()[0].0;
    let mut s = crate::CompSpec::at(f.lv, ctype, 2.0, 2.0);
    s.host = crate::CompHost::Floor(slab);
    s.at.2 = 0.25;
    (slab, f.m.add_component(&s).unwrap())
}

#[test]
fn a_chair_copied_with_its_floor_stands_on_the_copy() {
    let mut f = fx();
    f.m.add_level("L2", 3.0).unwrap();
    let (slab, chair) = floor_and_chair(&mut f);
    let h = db_hash(&f.m);
    let chair_of = |made: &[Target]| made.iter().find_map(|t| if let Target::Component(c) = t { Some(*c) } else { None }).unwrap();
    for v in [(0.0, 10.0, 0.0), (0.0, 0.0, 1.5), (0.0, 0.0, 3.0)] {
        let made = f.m.copy_elements_z(&[Target::Slab(slab), Target::Component(chair)], &[v]).unwrap();
        let c = f.m.component(chair_of(&made)).unwrap();
        let crate::CompHost::Floor(on) = c.host else { panic!("{:?}", c.host) };
        assert!(on != slab && made.contains(&Target::Slab(on)), "{v:?}: on the copied floor");
        close(c.at.2, 0.25);
        f.m.undo().unwrap();
        assert_eq!(db_hash(&f.m), h);
    }
    // the floor stays: the copy goes up from it, level above or not
    let made = f.m.copy_elements_z(&[Target::Component(chair)], &[(0.0, 0.0, 3.0)]).unwrap();
    close(f.m.component(chair_of(&made)).unwrap().at.2, 3.25);
}

#[test]
fn what_goes_along_is_named_before_the_move_as_the_move_places_it() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (8.0, 0.0));
    let e = f.wall((8.0, 0.0), (8.0, 6.0));
    let door = f.door(w, 2.0);
    let b = girder(&mut f, (3.0, 0.0), (3.0, 5.0), 3.0);
    let h = db_hash(&f.m);
    let along = f.m.goes_with(&[Target::Wall(w)], 400).unwrap().at((0.0, -1.0, 0.0)).unwrap();
    assert_eq!(db_hash(&f.m), h, "nothing written");
    let mut named: Vec<Target> = along.iter().map(|a| a.target).collect();
    named.sort_by_key(|t| format!("{t:?}"));
    assert_eq!(named, [Target::Beam(b), Target::Opening(door), Target::Wall(e)]);
    let of = |t: Target| along.iter().find(|a| a.target == t).unwrap();
    let to = |t: Target, p: P| {
        let d = of(t).shift(p);
        (p.0 + d.0, p.1 + d.1)
    };
    f.m.move_elements(&[Target::Wall(w)], (0.0, -1.0)).unwrap();
    closep(f.axis(e).0, to(Target::Wall(e), (8.0, 0.0)));
    closep(f.axis(e).1, to(Target::Wall(e), (8.0, 6.0)));
    let now = f.m.beam(b).unwrap();
    closep((now.a.0, now.a.1), to(Target::Beam(b), (3.0, 0.0)));
    closep((now.b.0, now.b.1), to(Target::Beam(b), (3.0, 5.0)));
    closep(of(Target::Opening(door)).shift((2.0, 0.0)), (0.0, -1.0));
}

#[test]
fn the_limit_takes_what_goes_along_in_a_fixed_order_and_counts_the_rest() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (8.0, 0.0));
    let e = f.wall((8.0, 0.0), (8.0, 6.0));
    f.door(w, 2.0);
    let b = girder(&mut f, (3.0, 0.0), (3.0, 5.0), 3.0);
    for (max, left, named) in [
        (0, 3, vec![]),
        (1, 2, vec![Target::Wall(e)]),
        (2, 1, vec![Target::Wall(e), Target::Beam(b)]),
    ] {
        let with = f.m.goes_with(&[Target::Wall(w)], max).unwrap();
        let got: Vec<Target> = with.at((0.0, -1.0, 0.0)).unwrap().iter().map(|a| a.target).collect();
        assert_eq!((with.left, got), (left, named));
    }
}

#[test]
fn a_lifted_floor_names_the_walls_that_stand_on_it() {
    let mut f = fx();
    let (slab, chair) = floor_and_chair(&mut f);
    let w = f.wall((1.0, 2.0), (5.0, 2.0));
    let along = f.m.goes_with(&[Target::Slab(slab)], 400).unwrap().at((0.0, 0.0, 0.5)).unwrap();
    let foot = |t: Target| along.iter().find(|a| a.target == t).map(|a| (a.rise, a.foot));
    assert_eq!(foot(Target::Wall(w)), Some((0.0, 0.5)), "the foot rises, the top stays");
    assert_eq!(foot(Target::Component(chair)), Some((0.5, 0.0)));
    let high = f.m.goes_with(&[Target::Slab(slab)], 400).unwrap().at((0.0, 0.0, 3.5)).unwrap();
    assert!(high.iter().all(|a| a.target != Target::Wall(w)), "no height left: the wall stays");
    // onto a level of its own the floor goes alone, as a copy to a level does
    f.m.add_level("L2", 0.5).unwrap();
    let along = f.m.goes_with(&[Target::Slab(slab)], 400).unwrap().at((0.0, 0.0, 0.5)).unwrap();
    assert!(along.iter().all(|a| a.target != Target::Wall(w)));
}

#[test]
fn moving_a_wall_drags_the_wall_joined_at_its_corner() {
    let mut f = fx();
    let s = f.wall((0.0, 0.0), (8.0, 0.0));
    let e = f.wall((8.0, 0.0), (8.0, 6.0));
    let h0 = db_hash(&f.m);
    f.m.move_elements(&[Target::Wall(s)], (0.0, -1.0)).unwrap();
    closep(f.axis(e).0, (8.0, -1.0));
    closep(f.axis(e).1, (8.0, 6.0));
    // along the corner wall: the joined end stays on its line, meeting the moved one
    f.m.move_elements(&[Target::Wall(s)], (0.0, 2.0)).unwrap();
    closep(f.axis(e).0, (8.0, 1.0));
    f.m.undo().unwrap();
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0, "each move is one undo step");
}

#[test]
fn moving_a_wall_keeps_a_t_junction_and_the_doors_in_place() {
    let mut f = fx();
    let main = f.wall((0.0, 0.0), (10.0, 0.0));
    let stem = f.wall((5.0, 0.0), (5.0, 4.0));
    let back = f.wall((5.0, 6.0), (5.0, 4.5));
    let d = f.door(stem, 2.0);
    f.m.move_elements(&[Target::Wall(main)], (0.0, -1.5)).unwrap();
    closep(f.axis(stem).0, (5.0, -1.5));
    closep(f.axis(stem).1, (5.0, 4.0));
    let (w, along) = f.along(d);
    assert_eq!(w, stem);
    close(along, 3.5);
    // an end that does not touch the moved wall stays
    closep(f.axis(back).1, (5.0, 4.5));
}

#[test]
fn moving_two_walls_drags_every_joined_end_once() {
    let mut f = fx();
    let pts = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let w: Vec<i64> = (0..4).map(|k| f.wall(pts[k], pts[(k + 1) % 4])).collect();
    f.m.move_elements(&[Target::Wall(w[0]), Target::Wall(w[1])], (1.0, -1.0)).unwrap();
    // the corners stay closed: each meets where the two lines cross
    closep(f.axis(w[0]).0, (0.0, -1.0));
    closep(f.axis(w[3]).1, (0.0, -1.0));
    closep(f.axis(w[1]).1, (9.0, 6.0));
    closep(f.axis(w[2]).0, (9.0, 6.0));
    closep(f.axis(w[0]).1, (9.0, -1.0));
    closep(f.axis(w[2]).1, (0.0, 6.0));
}

#[test]
fn a_pinned_neighbour_is_not_dragged() {
    let mut f = fx();
    let s = f.wall((0.0, 0.0), (8.0, 0.0));
    let e = f.wall((8.0, 0.0), (8.0, 6.0));
    f.m.pin(&[("wall", e)]).unwrap();
    f.m.move_elements(&[Target::Wall(s)], (0.0, -1.0)).unwrap();
    closep(f.axis(e).0, (8.0, 0.0));
}

#[test]
fn a_move_that_would_leave_a_joined_wall_without_length_is_refused() {
    let mut f = fx();
    let s = f.wall((0.0, 0.0), (8.0, 0.0));
    f.wall((8.0, 0.0), (8.0, 2.0));
    let h0 = db_hash(&f.m);
    assert!(f.m.move_elements(&[Target::Wall(s)], (0.0, 2.0)).is_err());
    assert_eq!(db_hash(&f.m), h0);
}

fn slab_with_holes(f: &mut Fx) -> i64 {
    let st = f
        .m
        .add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }])
        .unwrap();
    let sq = |x: f64, y: f64| vec![(x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0)];
    f.m.add_slab(&crate::SlabSpec {
        level: f.lv,
        slab_type: st,
        offset: -0.1,
        outer: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
        holes: vec![sq(2.0, 2.0), sq(7.0, 3.0)],
    })
    .unwrap()
}

fn slab_area(m: &Model, s: i64) -> (f64, usize) {
    let r = crate::slabs::rings(m.sql(), s).unwrap();
    let a = |r: &[P]| {
        let pts: Vec<_> = r.iter().map(|p| ddc_geom::v2(p.0, p.1)).collect();
        ddc_geom::poly::area(&pts).abs()
    };
    (a(&r[0]) - r[1..].iter().map(|h| a(h)).sum::<f64>(), r.len() - 1)
}

#[test]
fn splitting_a_slab_keeps_type_values_and_openings_on_their_side() {
    use crate::{ParamSet, ParamSpec, ParamType, PVal};
    let mut f = fx();
    let s = slab_with_holes(&mut f);
    let p = f
        .m
        .add_param(&ParamSpec {
            name: "Mark".into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["slab".into()],
        })
        .unwrap();
    f.m.set_param_values(&[ParamSet { param: p, kind: "slab".into(), id: s, value: Some(PVal::Text("F1".into())) }])
        .unwrap();
    let h0 = db_hash(&f.m);
    let n = f.m.split_slab(s, (5.0, -1.0), (5.0, 7.0)).unwrap();
    let ((ar, hr), (al, hl)) = (slab_area(&f.m, s), slab_area(&f.m, n));
    close(ar, 30.0 - 1.0);
    close(al, 30.0 - 1.0);
    assert_eq!((hr, hl), (1, 1), "one opening on each side");
    let row = |id: i64| -> (i64, i64, f64) {
        f.m.sql().query_row("SELECT level,stype,offset FROM slab WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    assert_eq!(row(s), row(n));
    let v: String = f
        .m
        .sql()
        .query_row("SELECT value FROM pparam_val WHERE param=?1 AND kind='slab' AND ref=?2", params![p, n], |r| r.get(0))
        .unwrap();
    assert_eq!(v, "F1");
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0, "one undo step");
}

#[test]
fn a_slab_split_through_an_opening_or_beside_the_slab_is_refused() {
    let mut f = fx();
    let s = slab_with_holes(&mut f);
    let h0 = db_hash(&f.m);
    assert!(f.m.split_slab(s, (2.5, -1.0), (2.5, 7.0)).is_err(), "through an opening");
    assert!(f.m.split_slab(s, (12.0, -1.0), (12.0, 7.0)).is_err(), "beside the slab");
    assert!(f.m.split_slab(s, (5.0, 1.0), (5.0, 1.0)).is_err(), "one point");
    assert_eq!(db_hash(&f.m), h0);
}

#[test]
fn the_move_preview_is_what_the_move_writes_and_writes_nothing() {
    let mut f = fx();
    let pts = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)];
    let w: Vec<i64> = (0..4).map(|k| f.wall(pts[k], pts[(k + 1) % 4])).collect();
    let stem = f.wall((6.0, 8.0), (6.0, 5.0));
    for (ts, v) in [(vec![Target::Wall(w[2])], (0.0, -2.0)), (vec![Target::Wall(w[0]), Target::Wall(w[1])], (1.0, -1.0))] {
        let h = db_hash(&f.m);
        let pre = f.m.move_preview(&ts, v).unwrap();
        assert_eq!(db_hash(&f.m), h, "the preview writes nothing");
        f.m.move_elements(&ts, v).unwrap();
        let touched: Vec<i64> = pre.iter().map(|x| x.0).collect();
        for &id in w.iter().chain([&stem]) {
            let now = f.axis(id);
            match pre.iter().find(|x| x.0 == id) {
                Some(&(_, a, b)) => {
                    closep(now.0, a);
                    closep(now.1, b);
                }
                None => assert!(!touched.contains(&id)),
            }
        }
        f.m.undo().unwrap();
    }
    // the top wall moved 2 m down: both side walls and the stem follow, the bottom one stays
    let pre = f.m.move_preview(&[Target::Wall(w[2])], (0.0, -2.0)).unwrap();
    let ids: std::collections::BTreeSet<i64> = pre.iter().map(|x| x.0).collect();
    assert_eq!(ids, [w[1], w[2], w[3], stem].into_iter().collect());
    let side = pre.iter().find(|x| x.0 == w[1]).unwrap();
    closep(side.2, (12.0, 6.0));
    let st = pre.iter().find(|x| x.0 == stem).unwrap();
    closep(st.1, (6.0, 6.0));
}

#[test]
fn the_move_preview_refuses_what_the_move_refuses() {
    let mut f = fx();
    let s = f.wall((0.0, 0.0), (8.0, 0.0));
    let _e = f.wall((8.0, 0.0), (8.0, 2.0));
    let p = f.m.move_preview(&[Target::Wall(s)], (0.0, 2.0)).unwrap_err().to_string();
    let m = f.m.move_elements(&[Target::Wall(s)], (0.0, 2.0)).unwrap_err().to_string();
    assert_eq!(p, m);
}

fn member(f: &mut Fx, name: &str, b: f64, h: f64) -> i64 {
    let had = f.m.sql().query_row("SELECT id FROM member_type WHERE name=?1", [name], |r| r.get(0)).ok();
    had.unwrap_or_else(|| f.m.add_member_type(name, &crate::MemberShape::Rect { b, h }, "Concrete").unwrap())
}

/// Column 0.3 x 0.3 from the storey to `z1`.
fn post(f: &mut Fx, at: P, z1: f64) -> i64 {
    let mt = member(f, "C", 0.3, 0.3);
    let s = crate::ColumnSpec {
        level: f.lv,
        top_level: None,
        member_type: mt,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: z1,
        rotation: 0.0,
        top_at: None,
    };
    f.m.add_column(&s).unwrap()
}

/// Beam 0.2 x 0.4 with its top on the line.
fn girder(f: &mut Fx, a: P, b: P, z: f64) -> i64 {
    use crate::{BeamJoin, BeamSpec, Just};
    let mt = member(f, "B", 0.2, 0.4);
    let s = BeamSpec {
        top_level: None,
        level: f.lv,
        member_type: mt,
        a: (a.0, a.1, z),
        b: (b.0, b.1, z),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Pos,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    };
    f.m.add_beam(&s).unwrap()
}

fn beam_axis(f: &Fx, id: i64) -> (P, P) {
    let s = f.m.beam(id).unwrap();
    ((s.a.0, s.a.1), (s.b.0, s.b.1))
}

/// The beam ends on a moved column go with it; those on other columns, over or under it and
/// pinned beams stay. One undo puts all back.
#[test]
fn beam_ends_follow_a_moved_column() {
    let mut f = fx();
    let (c1, c2) = (post(&mut f, (0.0, 0.0), 3.0), post(&mut f, (6.0, 0.0), 3.0));
    let b = girder(&mut f, (0.0, 0.0), (6.0, 0.0), 3.0);
    let side = girder(&mut f, (6.0, 0.1), (6.0, 5.0), 3.0);
    let above = girder(&mut f, (0.0, 0.0), (6.0, 0.0), 6.0);
    let held = girder(&mut f, (6.0, 0.0), (9.0, 0.0), 3.0);
    f.m.pin(&[("beam", held)]).unwrap();
    let h = db_hash(&f.m);
    f.m.move_elements(&[Target::Column(c2)], (1.0, 0.5)).unwrap();
    assert_eq!(beam_axis(&f, b), ((0.0, 0.0), (7.0, 0.5)));
    closep(beam_axis(&f, side).0, (7.0, 0.6));
    closep(beam_axis(&f, side).1, (6.0, 5.0));
    assert_eq!(beam_axis(&f, above), ((0.0, 0.0), (6.0, 0.0)));
    assert_eq!(beam_axis(&f, held), ((6.0, 0.0), (9.0, 0.0)));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h);
    // both columns, or the beam selected with them: it moves as a whole, once
    f.m.move_elements(&[Target::Column(c1), Target::Column(c2)], (0.0, 2.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((0.0, 2.0), (6.0, 2.0)));
    f.m.move_elements(&[Target::Column(c1), Target::Beam(b), Target::Column(c2)], (0.0, -2.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((0.0, 0.0), (6.0, 0.0)));
    // onto the other column: no beam is left, so the move is refused
    let h = db_hash(&f.m);
    assert!(f.m.move_elements(&[Target::Column(c2)], (-6.0, 0.0)).is_err());
    assert_eq!(db_hash(&f.m), h);
}

/// A column of the storey above stands on the beam and does not carry it.
#[test]
fn a_beam_stays_when_the_column_on_top_of_it_moves() {
    let mut f = fx();
    let low = post(&mut f, (0.0, 0.0), 3.0);
    let up = post(&mut f, (0.0, 0.0), 6.0);
    let mut s = f.m.column(up).unwrap();
    s.base_offset = 3.0;
    f.m.update_column(up, &s).unwrap();
    let b = girder(&mut f, (0.0, 0.0), (6.0, 0.0), 3.0);
    f.m.move_elements(&[Target::Column(up)], (0.0, 1.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((0.0, 0.0), (6.0, 0.0)));
    f.m.move_elements(&[Target::Column(low)], (0.0, 1.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((0.0, 1.0), (6.0, 0.0)));
}

/// A beam between walls keeps its line: only its length follows the moved wall. One that lies
/// along the wall goes with it.
#[test]
fn beam_ends_follow_a_moved_wall() {
    let mut f = fx();
    let (w, v) = (f.wall((0.0, 0.0), (0.0, 4.0)), f.wall((6.0, 0.0), (6.0, 4.0)));
    let b = girder(&mut f, (0.0, 2.0), (6.0, 2.0), 3.0);
    let face = girder(&mut f, (0.0, 3.0), (5.9, 3.0), 3.0);
    let along = girder(&mut f, (6.0, 0.0), (6.0, 4.0), 3.0);
    let h = db_hash(&f.m);
    f.m.move_elements(&[Target::Wall(v)], (1.0, 0.0)).unwrap();
    closep(beam_axis(&f, b).0, (0.0, 2.0));
    closep(beam_axis(&f, b).1, (7.0, 2.0));
    closep(beam_axis(&f, face).1, (6.9, 3.0));
    assert_eq!(beam_axis(&f, along), ((7.0, 0.0), (7.0, 4.0)));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h);
    // a wall sliding along itself leaves the beam across it alone
    f.m.move_elements(&[Target::Wall(w)], (0.0, 0.5)).unwrap();
    closep(beam_axis(&f, b).0, (0.0, 2.0));
    closep(beam_axis(&f, b).1, (6.0, 2.0));
}

/// Carried at both ends the beam goes with the move as it is; at one end it is stretched along its
/// line only while that line crosses the moved wall well.
#[test]
fn a_followed_beam_is_never_thrown_along_its_wall() {
    // in the wall, not quite parallel to it
    let mut f = fx();
    let w = f.wall((-1.0, 0.0), (7.0, 0.0));
    let b = girder(&mut f, (0.0, 0.0), (6.0, 0.05), 3.0);
    f.m.move_elements(&[Target::Wall(w)], (0.0, 1.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((0.0, 1.0), (6.0, 1.05)));

    // one end on the wall, three degrees off it: the end goes with the wall, either way
    for dy in [-0.5, 0.5] {
        let mut f = fx();
        let w = f.wall((-1.0, 0.0), (1.0, 0.0));
        let e = (6.0 * 3f64.to_radians().cos(), 6.0 * 3f64.to_radians().sin());
        let b = girder(&mut f, (0.0, 0.0), e, 3.0);
        f.m.move_elements(&[Target::Wall(w)], (0.0, dy)).unwrap();
        assert_eq!(beam_axis(&f, b), ((0.0, dy), e));
    }

    // two walls moved together
    let mut f = fx();
    let (w, v) = (f.wall((0.0, 0.0), (0.0, 4.0)), f.wall((6.0, 0.0), (6.0, 4.0)));
    let b = girder(&mut f, (0.0, 2.0), (6.0, 2.0), 3.0);
    f.m.move_elements(&[Target::Wall(w), Target::Wall(v)], (1.0, 3.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((1.0, 5.0), (7.0, 5.0)));
    // a wall that slides out from under the end takes it along
    f.m.move_elements(&[Target::Wall(v)], (0.0, 3.0)).unwrap();
    assert_eq!(beam_axis(&f, b), ((1.0, 5.0), (7.0, 8.0)));
}

#[test]
fn a_disjoined_move_takes_no_joined_wall_along() {
    let mut f = fx();
    let s = f.wall((0.0, 0.0), (8.0, 0.0));
    let e = f.wall((8.0, 0.0), (8.0, 6.0));
    let h0 = db_hash(&f.m);
    f.m.move_disjoined(&[Target::Wall(s)], (0.0, -1.0)).unwrap();
    closep(f.axis(s).0, (0.0, -1.0));
    closep(f.axis(e).0, (8.0, 0.0));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h0);
}

fn outline(x0: f64, y0: f64, w: f64, h: f64) -> ddc_geom::sketch::Sketch {
    let c = [(x0, y0), (x0 + w, y0), (x0 + w, y0 + h), (x0, y0 + h)];
    let curves = (0..4)
        .map(|k| ddc_geom::sketch::SketchCurve::Line { a: v2(c[k].0, c[k].1), b: v2(c[(k + 1) % 4].0, c[(k + 1) % 4].1) })
        .collect();
    ddc_geom::sketch::Sketch { curves }
}

fn count(m: &Model, sql: &str, id: i64) -> i64 {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap()
}

/// A slab with a hole cut by its sketch: 6×4 at the origin, the hole 1×1 at (1, 1).
fn holed_slab(f: &mut Fx) -> i64 {
    let st = f.m.add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    let s = f
        .m
        .add_slab(&SlabSpec {
            level: f.lv,
            slab_type: st,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)],
            holes: vec![],
        })
        .unwrap();
    f.m.finish_sketch(crate::SketchHost::Slab(s), &outline(0.0, 0.0, 6.0, 4.0)).unwrap();
    f.m.add_host_opening(crate::OpeningHost::Slab(s), &outline(1.0, 1.0, 1.0, 1.0), false).unwrap();
    s
}

/// Least x of the sketch and of each hole of slab `s`.
fn drawn_at(m: &Model, s: i64) -> (f64, Vec<f64>) {
    let least = |v: Vec<f64>| v.into_iter().fold(f64::MAX, f64::min);
    let sk = m.sketch_of(crate::SketchHost::Slab(s)).unwrap().unwrap();
    let xs = sk
        .curves
        .iter()
        .map(|c| match c {
            ddc_geom::sketch::SketchCurve::Line { a, b } => a.x.min(b.x),
            _ => panic!("lines only"),
        })
        .collect();
    let holes = m.host_openings(crate::OpeningHost::Slab(s)).unwrap();
    (least(xs), holes.into_iter().map(|h| least(h.ring.iter().map(|p| p.0).collect())).collect())
}

/// A hole cut in a slab and its sketch are drawn in plan coordinates: they go where the slab goes,
/// a copy has its own, and undo puts all of it back.
#[test]
fn a_moved_or_copied_slab_takes_its_hole_and_sketch_along() {
    let mut f = fx();
    let s = holed_slab(&mut f);
    let before = db_hash(&f.m);
    f.m.move_elements(&[Target::Slab(s)], (10.0, 0.0)).unwrap();
    assert_eq!(drawn_at(&f.m, s), (10.0, vec![11.0]));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);

    f.m.mirror_elements(&[Target::Slab(s)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
    assert_eq!(drawn_at(&f.m, s), (-6.0, vec![-2.0]));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);

    let made = f.m.copy_elements(&[Target::Slab(s)], &[(20.0, 0.0)]).unwrap();
    let Target::Slab(n) = made[0] else { panic!("a slab") };
    assert_eq!(drawn_at(&f.m, n), (20.0, vec![21.0]));
    assert_eq!(drawn_at(&f.m, s), (0.0, vec![1.0]));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

#[test]
fn a_split_slab_gives_each_hole_to_its_part() {
    let mut f = fx();
    let s = holed_slab(&mut f);
    let first = crate::phases::first(&f.m.db).unwrap().unwrap();
    let late = f.m.add_phase("Later", None).unwrap();
    f.m.set_current_phase(late).unwrap();
    let was = born(&f.m, "slab", s, first);
    let before = db_hash(&f.m);
    let n = f.m.split_slab(s, (3.0, -1.0), (3.0, 5.0)).unwrap();
    assert_eq!((born(&f.m, "slab", n, first), born(&f.m, "slab", s, first)), (was, was));
    let holes = |m: &Model, s: i64| m.host_openings(crate::OpeningHost::Slab(s)).unwrap().len();
    assert_eq!((holes(&f.m, n), holes(&f.m, s)), (1, 0));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

/// Copy, mirror-copy and array are the same copy: what the element carries goes with it.
#[test]
fn a_copy_keeps_values_and_sweeps_but_not_the_element_key() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let d = f.door(w, 1.0);
    let text = |t: &str| Some((Value::Text(t.into()), ""));
    f.m.set_prop("wall", w, "Comments", text("fire wall")).unwrap();
    f.m.set_prop("wall", w, crate::KEY_PROP, text("a/1")).unwrap();
    f.m.set_prop("opening", d, "Rating", text("EI30")).unwrap();
    let profile = ddc_geom::wall_edit::rect_profile(0.05, 0.1, 0.0, false);
    f.m.add_wall_sweep(w, &ddc_geom::wall_edit::Sweep { profile, s0: 0.0, s1: 6.0, reveal: false, left: true }).unwrap();
    let before = db_hash(&f.m);

    let made = f.m.copy_elements(&[Target::Wall(w)], &[(0.0, 5.0)]).unwrap();
    let Target::Wall(n) = made[0] else { panic!("a wall") };
    let props = "SELECT count(*) FROM prop WHERE kind='wall' AND ref=?1 AND key=";
    assert_eq!(count(&f.m, &format!("{props}'Comments'"), n), 1);
    assert_eq!(count(&f.m, &format!("{props}'{}'", crate::KEY_PROP), n), 0);
    assert_eq!(count(&f.m, "SELECT count(*) FROM wall_sweep WHERE wall=?1", n), 1);
    let rated = "SELECT count(*) FROM prop p JOIN opening o ON o.id=p.ref \
                 WHERE p.kind='opening' AND p.key='Rating' AND o.wall=?1";
    assert_eq!(count(&f.m, rated, n), 1);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);

    // paste: the copy of a live element gets no key, the cut and pasted one keeps it
    let paste = |dy| crate::PasteOpts { dx: 0.0, dy, level: crate::PlaceLevel::Same };
    let keyed = format!("SELECT count(*) FROM prop WHERE key='{}' AND ref>?1", crate::KEY_PROP);
    let clip = f.m.clip_copy(&[("wall", w)]).unwrap();
    f.m.clip_paste(&clip, &paste(5.0)).unwrap();
    assert_eq!(count(&f.m, &keyed, 0), 1);
    let clip = f.m.clip_cut(&[("wall", w)]).unwrap();
    f.m.clip_paste(&clip, &paste(9.0)).unwrap();
    let held = "SELECT count(*) FROM prop p JOIN wall w ON w.id=p.ref WHERE p.kind='wall' AND p.key=?1";
    let n: i64 = f.m.sql().query_row(held, [crate::KEY_PROP], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

/// The phase an element was built in; no row means the first one.
fn born(m: &Model, kind: &str, id: i64, first: i64) -> i64 {
    let q = "SELECT COALESCE((SELECT created FROM elem_phase WHERE kind=?1 AND ref=?2), ?3)";
    m.sql().query_row(q, rusqlite::params![kind, id, first], |r| r.get(0)).unwrap()
}

/// A split wall is still one wall in two parts: the new part is not "new construction".
#[test]
fn a_split_wall_keeps_phase_values_and_sweeps_on_both_parts() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    f.m.set_prop("wall", w, "Comments", Some((Value::Text("fire wall".into()), ""))).unwrap();
    let profile = ddc_geom::wall_edit::rect_profile(0.05, 0.1, 0.0, false);
    f.m.add_wall_sweep(w, &ddc_geom::wall_edit::Sweep { profile, s0: 0.0, s1: 6.0, reveal: false, left: true }).unwrap();
    let first = crate::phases::first(&f.m.db).unwrap().unwrap();
    let late = f.m.add_phase("Later", None).unwrap();
    f.m.set_current_phase(late).unwrap();
    let was = born(&f.m, "wall", w, first);
    assert_ne!(was, late);
    let before = db_hash(&f.m);

    let n = f.m.split_wall_at(w, (2.0, 0.0)).unwrap();
    for id in [w, n] {
        assert_eq!(born(&f.m, "wall", id, first), was, "wall {id}");
        assert_eq!(count(&f.m, "SELECT count(*) FROM prop WHERE kind='wall' AND key='Comments' AND ref=?1", id), 1);
        let run: (f64, f64) =
            f.m.sql().query_row("SELECT s0,s1 FROM wall_sweep WHERE wall=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(run, (0.0, if id == w { 2.0 } else { 4.0 }), "wall {id}");
    }
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);
}

/// Mirroring turns a wall end for end; a copy holds only what was copied with it.
#[test]
fn a_mirrored_wall_keeps_its_sweep_at_the_same_end_and_a_copy_leaves_the_original_slab() {
    let mut f = fx();
    let slab = holed_slab(&mut f);
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let profile = ddc_geom::wall_edit::rect_profile(0.05, 0.1, 0.0, false);
    f.m.add_wall_sweep(w, &ddc_geom::wall_edit::Sweep { profile, s0: 0.0, s1: 2.0, reveal: false, left: true }).unwrap();
    f.m.sql().execute("INSERT INTO wall_join(wall,end_,kind,allowed) VALUES (?1,0,'butt',0)", [w]).unwrap();
    f.m.sql().execute("INSERT INTO wall_attach(wall,side,slab) VALUES (?1,'top',?2)", [w, slab]).unwrap();
    let run = |m: &Model, w: i64| -> (f64, f64, i64) {
        let s = "SELECT s0,s1,end_ FROM wall_sweep s JOIN wall_join j USING(wall) WHERE wall=?1";
        m.sql().query_row(s, [w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    let held = |m: &Model, w: i64| count(m, "SELECT COALESCE(max(slab),0) FROM wall_attach WHERE wall=?1", w);
    let before = db_hash(&f.m);

    f.m.mirror_elements(&[Target::Wall(w)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
    assert_eq!(run(&f.m, w), (4.0, 6.0, 1));
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), before);

    let made = f.m.copy_elements(&[Target::Wall(w), Target::Slab(slab)], &[(0.0, 9.0)]).unwrap();
    let (Target::Wall(n), Target::Slab(m)) = (made[0], made[1]) else { panic!("a wall and a slab") };
    assert_eq!(held(&f.m, n), m);
}

/// Copy, array and mirror-copy of an attached wall: on the copied slab or roof when it is copied
/// too, on the original where that still reaches, else free at the height it was seen with.
#[test]
fn a_copied_wall_hangs_on_what_reaches_it_and_says_when_it_does_not() {
    let mut f = fx();
    let st = f.m.add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 3.2, outer: outer.clone(), holes: vec![] }).unwrap();
    let kind = crate::RoofKind::Footprint { ring: outer, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let roof = f
        .m
        .add_roof(&crate::RoofSpec { level: f.lv, slab_type: st, offset: 5.0, overhang: 0.0, fascia: 0.0, kind })
        .unwrap();
    let under_slab = f.wall((1.0, 1.0), (5.0, 1.0));
    f.m.attach_wall_to_slab(under_slab, crate::WallSide::Top, slab).unwrap();
    let under_roof = f.wall((1.0, 2.0), (5.0, 2.0));
    f.m.attach_wall_top(under_roof, roof).unwrap();
    let slab_of = |m: &Model, w: i64| count(m, "SELECT COALESCE(max(slab),0) FROM wall_attach WHERE wall=?1", w);
    let roof_of = |m: &Model, w: i64| m.wall_top_roof(w).unwrap();
    let height = |m: &Model, w: i64| -> (f64, f64, Option<String>) {
        let q = "SELECT base_offset,height,top_profile FROM wall WHERE id=?1";
        m.sql().query_row(q, [w], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    let both = [Target::Wall(under_slab), Target::Wall(under_roof)];
    let ids = |v: &[Target]| -> Vec<i64> {
        v.iter().filter_map(|t| if let Target::Wall(i) = t { Some(*i) } else { None }).collect()
    };
    f.m.take_let_go();
    let run = |m: &mut Model, how: usize, ts: &[Target], dy: f64| match how {
        0 => m.copy_elements(ts, &[(0.0, dy)]).unwrap(),
        1 => m.array_linear(ts, 2, crate::Spacing::Step((0.0, dy))).unwrap(),
        _ => m.mirror_elements(ts, (0.0, 1.5 + dy / 2.0), (1.0, 1.5 + dy / 2.0), true).unwrap(),
    };
    for how in 0..3 {
        // still under the same slab and roof
        let w = ids(&run(&mut f.m, how, &both, 0.5));
        let mut held: Vec<(i64, Option<i64>)> = w.iter().map(|&w| (slab_of(&f.m, w), roof_of(&f.m, w))).collect();
        held.sort();
        assert_eq!(held, [(0, Some(roof)), (slab, None)], "{how}: in reach");
        assert_eq!(f.m.take_let_go(), 0, "{how}");
        f.m.undo().unwrap();
        // out of reach: free, the same height, and counted
        let w = ids(&run(&mut f.m, how, &both, 30.0));
        for &n in &w {
            assert_eq!((slab_of(&f.m, n), roof_of(&f.m, n)), (0, None), "{how}: out of reach");
        }
        let mut seen: Vec<(f64, f64)> = w.iter().map(|&w| (height(&f.m, w).0, height(&f.m, w).1)).collect();
        seen.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut was = vec![(height(&f.m, under_slab).0, height(&f.m, under_slab).1), (height(&f.m, under_roof).0, height(&f.m, under_roof).1)];
        was.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(seen, was, "{how}");
        assert!(w.iter().all(|&n| height(&f.m, n).2.is_some()), "{how}: the top as it was seen");
        assert_eq!(f.m.take_let_go(), 2, "{how}");
        f.m.undo().unwrap();
        // the slab and the roof go along: the copies hang on the copies
        let all = [both[0], both[1], Target::Slab(slab), Target::Roof(roof)];
        let made = run(&mut f.m, how, &all, 30.0);
        let w = ids(&made);
        let s = made.iter().find_map(|t| if let Target::Slab(i) = t { Some(*i) } else { None }).unwrap();
        let r = made.iter().find_map(|t| if let Target::Roof(i) = t { Some(*i) } else { None }).unwrap();
        assert!(w.iter().any(|&n| slab_of(&f.m, n) == s), "{how}: on the copied slab");
        assert!(w.iter().any(|&n| roof_of(&f.m, n) == Some(r)), "{how}: on the copied roof");
        assert_eq!(f.m.take_let_go(), 0, "{how}");
        f.m.undo().unwrap();
    }
    // another storey
    f.m.copy_elements_z(&both, &[(0.0, 0.0, 3.0)]).unwrap();
    assert_eq!(f.m.take_let_go(), 2);
}

/// Raised to another height without its floor, a wall keeps the bottom it was seen with.
#[test]
fn a_wall_raised_off_its_floor_keeps_its_seen_height() {
    let mut f = fx();
    let st = f.m.add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = f.m.add_slab(&SlabSpec { level: f.lv, slab_type: st, offset: 0.5, outer, holes: vec![] }).unwrap();
    let w = f.wall((1.0, 1.0), (5.0, 1.0));
    f.m.attach_wall_to_slab(w, crate::WallSide::Base, slab).unwrap();
    let at = |m: &Model, w: i64| -> (f64, f64) {
        let q = "SELECT base_offset,height FROM wall WHERE id=?1";
        m.sql().query_row(q, [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    };
    let (base, height) = at(&f.m, w);
    let made = f.m.copy_elements_z(&[Target::Wall(w)], &[(0.0, 0.0, 3.0)]).unwrap();
    let Target::Wall(n) = made[0] else { panic!("a wall") };
    let got = at(&f.m, n);
    assert!((got.0 - (base + 3.5)).abs() < 1e-9 && (got.1 - (height - 0.5)).abs() < 1e-9, "{got:?}");
}

#[test]
fn the_end_index_finds_what_reading_every_wall_finds() {
    let at = |i: i64, k: i64| (((i * k) % 23) as f64 * 0.5, ((i * (k + 4)) % 19) as f64 * 0.5);
    let walls: Vec<Row> = (0..400).map(|i| (i, at(i, 7), at(i, 11), 0.0)).collect();
    let ends = Ends::new(walls.iter().copied());
    let mut found = 0;
    for &(_, a, b, _) in &walls {
        if len(sub(b, a)) < 1e-9 {
            continue;
        }
        let want: Vec<(i64, bool, P)> = walls
            .iter()
            .flat_map(|&(n, na, nb, _)| [(n, false, na), (n, true, nb)])
            .filter(|e| seg_dist(e.2, a, b) <= JOIN_TOL)
            .collect();
        found += want.len();
        assert_eq!(ends.on(a, b), want);
    }
    assert!(found > 800, "the walls must touch for this to check anything: {found}");
}

#[test]
fn aligning_a_wall_drags_what_is_joined_to_it() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let side = f.wall((6.0, 0.0), (6.0, 4.0));
    let stem = f.wall((3.0, 0.0), (3.0, 4.0));
    let (own, d) = (f.door(w, 1.0), f.door(stem, 2.0));
    let h = db_hash(&f.m);
    // the left face lies 0.1 m from the axis: on y = -1 it puts the axis on y = -1.1
    f.m.align(AlignEdge::WallFace { wall: w, face: 0 }, (0.0, -1.0), (1.0, -1.0)).unwrap();
    closep(f.axis(w).0, (0.0, -1.1));
    closep(f.axis(w).1, (6.0, -1.1));
    closep(f.axis(side).0, (6.0, -1.1));
    closep(f.axis(side).1, (6.0, 4.0));
    closep(f.axis(stem).0, (3.0, -1.1));
    closep(f.axis(stem).1, (3.0, 4.0));
    close(f.along(own).1, 1.0);
    close(f.along(d).1, 3.1);
    f.m.undo().unwrap();
    assert_eq!(db_hash(&f.m), h, "one undo step");
}

/// The pinned beam stays on the old line and is named; one the slide would not touch is not.
#[test]
fn aligning_a_wall_names_the_pinned_beam_left_behind() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let held = girder(&mut f, (3.0, 0.0), (3.0, 5.0), 3.0);
    f.m.pin(&[("beam", held)]).unwrap();
    take_left_open();
    f.m.align(AlignEdge::WallAxis(w), (0.0, -1.0), (1.0, -1.0)).unwrap();
    assert_eq!(take_left_open(), vec![(held, Stayed::PinnedBeam)]);
    assert_eq!(beam_axis(&f, held), ((3.0, 0.0), (3.0, 5.0)));
    closep(f.axis(w).0, (0.0, -1.0));
    f.m.undo().unwrap();
    f.m.move_elements(&[Target::Wall(w)], (0.5, 0.0)).unwrap();
    assert_eq!(take_left_open(), vec![]);
}

#[test]
fn aligning_a_wall_names_the_curved_neighbour_left_open() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (4.0, 0.0));
    let arc = f.wall((4.0, 0.0), (4.0, 3.0));
    f.m.set_wall_bulge(arc, 0.3).unwrap();
    take_left_open();
    f.m.align(AlignEdge::WallAxis(w), (0.0, -1.0), (1.0, -1.0)).unwrap();
    assert_eq!(take_left_open(), vec![(arc, Stayed::Curved)]);
}

#[test]
fn a_dimension_copied_with_its_wall_and_grids_measures_the_copies() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let grid = |f: &mut Fx, name: &str, x: f64| f.m.add_grid(&crate::GridSpec::line(name, (x, -1.0), (x, 1.0))).unwrap();
    let (g1, g2) = (grid(&mut f, "A", 1.0), grid(&mut f, "B", 4.0));
    let refs = [g1, g2].map(|grid| DimRef::GridAt { grid, wall: w, side: 0 }).to_vec();
    let dim = DimSpec { level: f.lv, kind: DimKind::Linear, refs, dir: (0.0, 0.0), side: 1.0, offset: 0.5, tier: 0, auto: false };
    let d = f.m.add_dim(&dim).unwrap();
    let ts = [Target::Wall(w), Target::Grid(g1), Target::Grid(g2), Target::Dim(d)];
    let made = f.m.copy_elements(&ts, &[(0.0, 10.0)]).unwrap();
    let [Target::Wall(nw), Target::Grid(n1), Target::Grid(n2), Target::Dim(nd)] = made[..] else { panic!("{made:?}") };
    let refs: String = f.m.sql().query_row("SELECT refs FROM dim WHERE id=?1", [nd], |r| r.get(0)).unwrap();
    assert_eq!(refs, format!("G {n1} {nw};G {n2} {nw}"));
    let lens = |f: &Fx| -> Vec<f64> {
        let dims = f.m.dims(f.lv).unwrap();
        let mut v: Vec<f64> = dims
            .iter()
            .map(|d| match &d.geom {
                crate::DimGeom::Linear(l) => (l.b - l.a).len(),
                g => panic!("{g:?}"),
            })
            .collect();
        v.sort_by(f64::total_cmp);
        v
    };
    // from x = 1 to x = 4; then the copy of the first grid stands at x = 1.5
    assert!(lens(&f).iter().all(|l| (l - 3.0).abs() < 1e-9), "{:?}", lens(&f));
    f.m.move_elements(&[Target::Grid(n1)], (0.5, 0.0)).unwrap();
    let v = lens(&f);
    assert!(v.len() == 2 && (v[0] - 2.5).abs() < 1e-9 && (v[1] - 3.0).abs() < 1e-9, "{v:?}");
}
