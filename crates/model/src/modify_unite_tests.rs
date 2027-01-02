// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{DimKind, DimSpec, LayerSpec, OpeningSpec, RebarLayout, RebarSetSpec, StripFootingSpec, TagHost, WallSpec};

struct Fx {
    m: Model,
    lv: i64,
    wt: i64,
}

impl Fx {
    fn new() -> Fx {
        let mut m = Model::open(":memory:").unwrap();
        // made at first use; `all` reads them in every model
        crate::wall_edit::ensure(m.sql()).unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("W", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
        Fx { m, lv, wt }
    }
    fn spec(&self, a: P, b: P) -> WallSpec {
        WallSpec { a, b, level: self.lv, base_offset: 0.0, height: 3.0, wall_type: self.wt, offset0: None }
    }
    fn wall(&mut self, a: P, b: P) -> i64 {
        let s = self.spec(a, b);
        self.m.add_wall(&s).unwrap()
    }
    fn door(&mut self, wall: i64, along: f64) -> i64 {
        let s = OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        self.m.add_opening(wall, &s).unwrap()
    }
    fn nums<const N: usize>(&self, sql: &str, id: i64) -> [f64; N] {
        let mut out = [0.0; N];
        self.m
            .sql()
            .query_row(sql, [id], |r| {
                for (k, v) in out.iter_mut().enumerate() {
                    *v = r.get(k)?;
                }
                Ok(())
            })
            .unwrap();
        out
    }
    fn axis(&self, w: i64) -> [f64; 4] {
        self.nums("SELECT ax,ay,bx,by FROM wall WHERE id=?1", w)
    }
    fn area(&self, w: i64) -> f64 {
        self.nums::<1>("SELECT SUM(plan_area) FROM wall_qty WHERE wall=?1", w)[0]
    }
    fn rows(&self, table: &str) -> i64 {
        self.m.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }
    /// Contents of the tables an edit of a wall writes.
    fn all(&self) -> Vec<String> {
        let mut out = vec![];
        for t in ["wall", "opening", "dim", "prop", "strip_footing", "constraint_rule", "elem_phase", "wall_sweep", "wall_qty"] {
            let mut st = self.m.sql().prepare(&format!("SELECT * FROM {t}")).unwrap();
            let n = st.column_count();
            let row = |r: &rusqlite::Row| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>();
            let mut rows: Vec<String> = st.query_map([], row).unwrap().map(|r| format!("{t} {:?}", r.unwrap())).collect();
            rows.sort();
            out.extend(rows);
        }
        out
    }
}

fn near<const N: usize>(got: [f64; N], want: [f64; N]) {
    assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?}, not {want:?}");
}

#[test]
fn a_divided_wall_is_one_wall_again() {
    let mut f = Fx::new();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let d = f.door(w, 4.5);
    let whole = f.area(w);
    let parts = f.m.divide_wall(w, 3).unwrap();
    near(f.nums("SELECT along FROM opening WHERE id=?1", d), [0.5]);
    let before = f.all();
    let one = f.m.unite_walls(&[parts[1], parts[0], parts[2], parts[1]]).unwrap();
    assert_eq!(one, parts[0], "the piece at the start stays");
    assert_eq!(f.rows("wall"), 1);
    near(f.axis(one), [0.0, 0.0, 6.0, 0.0]);
    near(f.nums("SELECT wall, along FROM opening WHERE id=?1", d), [one as f64, 4.5]);
    near([f.area(one)], [whole]);
    assert_eq!(f.m.check_integrity().unwrap(), []);
    f.m.undo().unwrap();
    assert_eq!(f.all(), before, "one undo step");
    assert_eq!(f.m.unite_walls(&[parts[1], parts[0], parts[2], parts[1]]).unwrap(), one, "done again");
    near(f.axis(one), [0.0, 0.0, 6.0, 0.0]);
}

#[test]
fn dimensions_and_tags_stay_where_they_are() {
    let mut f = Fx::new();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let parts = f.m.divide_wall(w, 3).unwrap();
    let mut dim = |a: DimRef, b: DimRef| {
        let s = DimSpec { level: f.lv, kind: DimKind::Linear, refs: vec![a, b], dir: (0.0, 0.0), side: 1.0, offset: 1.0, tier: 0, auto: false };
        f.m.add_dim(&s).unwrap()
    };
    let end = |wall: i64, end: u8| DimRef::AxisEnd { wall, end };
    let (long, joint) = (dim(end(parts[0], 0), end(parts[2], 1)), dim(end(parts[1], 1), end(parts[2], 1)));
    let tag = f.m.tag_element(f.lv, TagHost::Wall(parts[2]), false).unwrap();
    let [dx, dy] = f.nums("SELECT dx, dy FROM dim WHERE id=?1", tag);
    let one = f.m.unite_walls(&parts).unwrap();
    let read = |id: i64| {
        let a = f.m.dims(f.lv).unwrap().into_iter().find(|a| a.id == id).unwrap();
        assert!(!a.orphan, "dimension {id} lost its wall");
        (a.geom.value(), a.spec.refs)
    };
    near([read(long).0, read(joint).0], [6.0, 2.0]);
    assert_eq!(read(long).1, [end(one, 0), end(one, 1)]);
    assert_eq!(read(joint).1, [DimRef::Point((4.0, 0.0)), end(one, 1)]);
    // from the middle of the last piece, x = 5, to the middle of the wall, x = 3
    near(f.nums("SELECT dx, dy FROM dim WHERE id=?1", tag), [dx + 2.0, dy]);
    let refs: String = f.m.sql().query_row("SELECT refs FROM dim WHERE id=?1", [tag], |r| r.get(0)).unwrap();
    assert_eq!(refs, format!("H w {one}"));
}

#[test]
fn arcs_of_one_circle_are_one_arc() {
    let mut f = Fx::new();
    let s = f.spec((0.0, 10.0), (6.0, 10.0));
    let w = f.m.add_arc_wall(&s, 0.8).unwrap();
    let long = f.m.wall_length(w).unwrap();
    let whole = f.area(w);
    let parts = f.m.divide_wall(w, 4).unwrap();
    let before = f.all();
    let one = f.m.unite_walls(&[parts[2], parts[0], parts[3], parts[1]]).unwrap();
    near(f.axis(one), [0.0, 10.0, 6.0, 10.0]);
    near(f.nums("SELECT bulge FROM wall WHERE id=?1", one), [0.8]);
    near([f.m.wall_length(one).unwrap(), f.area(one)], [long, whole]);
    f.m.undo().unwrap();
    assert_eq!(f.all(), before);
}

#[test]
fn a_gap_is_closed_and_a_piece_drawn_the_other_way_is_turned() {
    let mut f = Fx::new();
    let (a, b) = (f.wall((0.0, 0.0), (2.0, 0.0)), f.wall((5.0, 0.0), (3.0, 0.0)));
    // from x = 4.5 back to x = 3.6
    let d = f.door(b, 0.5);
    let before = f.all();
    let one = f.m.unite_walls(&[a, b]).unwrap();
    assert_eq!(one, a);
    near(f.axis(one), [0.0, 0.0, 5.0, 0.0]);
    near(f.nums("SELECT wall, along FROM opening WHERE id=?1", d), [a as f64, 3.6]);
    f.m.undo().unwrap();
    assert_eq!(f.all(), before, "turned back too");
}

#[test]
fn a_footing_under_each_piece_is_one_footing() {
    let mut f = Fx::new();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let s = StripFootingSpec {
        level: f.lv,
        wall: Some(w),
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        bulge: 0.0,
        width: 0.6,
        depth: 0.3,
        ecc: 0.0,
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    f.m.add_strip_footings(&[s]).unwrap();
    let parts = f.m.divide_wall(w, 2).unwrap();
    assert_eq!(f.rows("strip_footing"), 2);
    let before = f.all();
    let one = f.m.unite_walls(&parts).unwrap();
    assert_eq!(f.rows("strip_footing"), 1);
    near(f.nums("SELECT ax, bx FROM strip_footing WHERE wall=?1", one), [0.0, 6.0]);
    f.m.undo().unwrap();
    assert_eq!(f.all(), before);
}

#[test]
fn tops_of_the_pieces_are_one_line() {
    let rising = Some(vec![(0.0, 3.0), (2.0, 4.0)]);
    assert_eq!(super::one_top(&[(None, 0.0, 2.0), (None, 2.0, 2.0)], 3.0), None);
    // flat for 2 m, then up to 4 m
    let t = super::one_top(&[(None, 0.0, 2.0), (rising.clone(), 2.0, 2.0)], 3.0).unwrap();
    assert_eq!(parse_top_profile(&t).unwrap(), [(0.0, 3.0), (2.0, 3.0), (4.0, 4.0)]);
    // one slope cut in two has no point at the cut
    let on = Some(vec![(0.0, 4.0), (2.0, 5.0)]);
    let t = super::one_top(&[(rising, 0.0, 2.0), (on, 2.0, 2.0)], 3.0).unwrap();
    assert_eq!(parse_top_profile(&t).unwrap(), [(0.0, 3.0), (4.0, 5.0)]);
}

#[test]
fn pieces_that_are_not_one_wall_are_refused_with_the_reason() {
    let mut f = Fx::new();
    let a = f.wall((0.0, 0.0), (2.0, 0.0));
    let next = f.wall((2.0, 0.0), (4.0, 0.0));
    let beside = f.wall((2.0, 1.0), (4.0, 1.0));
    let over = f.wall((1.0, 0.0), (3.0, 0.0));
    let far = f.wall((6.0, 0.0), (8.0, 0.0));
    let s = WallSpec { height: 2.5, ..f.spec((4.0, 0.0), (5.0, 0.0)) };
    let low = f.m.add_wall(&s).unwrap();
    let two = [("A", 0.1), ("B", 0.2)].map(|(m, t)| LayerSpec { material: m.into(), thickness: t });
    let wt = f.m.add_wall_type("Two", &two).unwrap();
    let other = f.m.add_wall(&WallSpec { wall_type: wt, ..f.spec((8.0, 0.0), (9.0, 0.0)) }).unwrap();
    let back = f.m.add_wall(&WallSpec { wall_type: wt, ..f.spec((10.0, 0.0), (9.0, 0.0)) }).unwrap();
    let s = f.spec((0.0, 5.0), (2.0, 5.0));
    let arc = f.m.add_arc_wall(&s, 0.5).unwrap();
    let before = f.all();
    for (walls, want) in [
        ([a, beside], "unite_line"),
        ([a, arc], "unite_line"),
        ([arc, a], "unite_line"),
        ([a, over], "unite_overlap"),
        // `next` stands in the gap
        ([a, far], "unite_overlap"),
        ([next, low], "unite_height"),
        ([far, other], "unite_type"),
        ([other, back], "unite_side"),
    ] {
        match f.m.unite_walls(&walls) {
            Err(Error::Modify(ModifyError::Line(key, _))) => assert_eq!(key, want, "{walls:?}"),
            r => panic!("{walls:?}: {r:?}"),
        }
        assert_eq!(f.all(), before, "{want} changed something");
    }
    assert!(f.m.unite_walls(&[a, a]).is_err());
    f.m.pin(&[("wall", next)]).unwrap();
    let e = f.m.unite_walls(&[a, next]).unwrap_err().to_string();
    assert!(e.contains(crate::groups::PINNED_MSG), "{e}");
    assert_eq!(f.all(), before);
}

/// Two arcs that leave 9 mm of a circle of 3 m open: no arc wall can be that long.
#[test]
fn arcs_that_nearly_close_the_circle_are_refused() {
    let mut f = Fx::new();
    let g = 0.003_f64;
    let (s, t) = (f.spec((3.0, 0.0), (-3.0, 0.0)), f.spec((-3.0, 0.0), (3.0 * g.cos(), -3.0 * g.sin())));
    let a = f.m.add_arc_wall(&s, 1.0).unwrap();
    let b = f.m.add_arc_wall(&t, ((std::f64::consts::PI - g) / 4.0).tan()).unwrap();
    let before = f.all();
    match f.m.unite_walls(&[a, b]) {
        Err(Error::Modify(ModifyError::Line(key, _))) => assert_eq!(key, "unite_circle"),
        r => panic!("{r:?}"),
    }
    assert_eq!(f.all(), before);
}

#[test]
fn a_stacked_piece_is_turned_only_when_every_part_is_even() {
    let two = [("A", 0.1), ("B", 0.1)].map(|(m, t)| LayerSpec { material: m.into(), thickness: t });
    for (even, offset) in [(true, 0.0), (false, 0.0), (true, 0.05)] {
        let mut f = Fx::new();
        let top = if even { f.wt } else { f.m.add_wall_type("Two", &two).unwrap() };
        let stack = f.m.add_stack_type("S", &[(f.wt, Some(1.0), 0.0), (top, None, offset)]).unwrap();
        let (a, b) = (f.wall((0.0, 0.0), (2.0, 0.0)), f.wall((4.0, 0.0), (2.0, 0.0)));
        for w in [a, b] {
            f.m.set_wall_stack(w, Some(stack)).unwrap();
        }
        match f.m.unite_walls(&[a, b]) {
            Ok(w) => assert!(even && offset == 0.0 && w == a),
            Err(Error::Modify(ModifyError::Line(key, _))) => assert_eq!((key, even && offset == 0.0), ("unite_side", false)),
            r => panic!("{r:?}"),
        }
    }
}

/// A measurement between two box corners of the second piece: one is a corner of the joined wall.
#[test]
fn a_measurement_of_box_corners_stays() {
    use crate::{MeasureAnchor as A, MeasureKind, MeasureSpec, MeasureValue};
    let mut f = Fx::new();
    let w = f.wall((0.0, 0.0), (6.0, 0.0));
    let parts = f.m.divide_wall(w, 2).unwrap();
    let corner = |id: i64, corner: u8| A::ElemBox { kind: "wall".into(), id, corner };
    let pins = f.m.measure_pins(&[corner(parts[1], 0), corner(parts[1], 1)]).unwrap();
    let spec = MeasureSpec { kind: MeasureKind::Distance, view: crate::ViewKey::Plan(f.lv), pins, label: String::new() };
    let id = f.m.add_measure(&spec).unwrap();
    let one = f.m.unite_walls(&parts).unwrap();
    let MeasureValue::Ok(v) = f.m.measure_value(id).unwrap() else { panic!("the measurement lost its wall") };
    near([v], [3.0]);
    let text: String = f.m.sql().query_row("SELECT anchors FROM measure WHERE id=?1", [id], |r| r.get(0)).unwrap();
    assert!(text.contains("\"pt\"") && text.contains("\"eb\"") && text.contains(&format!("\"id\":{one}")), "{text}");
    f.m.undo().unwrap();
    assert_eq!(f.m.measure_info(id).unwrap().spec, spec);
}

/// Free bars of a footing are measured from a corner of its joined outline: after a cut each stays
/// where it was, on the part it lies in, beside a corner and on a wall drawn right to left.
#[test]
fn a_divided_footing_keeps_its_free_bars_where_they_were() {
    let (there, back) = (((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (0.0, 0.0)));
    let two: &[(f64, f64)] = &[(0.5, 2.0), (4.0, 5.5)];
    // into three, the bar of the middle piece stays on a footing made in the same step
    let three: &[(f64, f64)] = &[(0.5, 1.5), (2.5, 3.5), (4.5, 5.5)];
    for ((a, b), cut) in [(there, two), (back, two), (there, three), (back, three)] {
        let mut f = Fx::new();
        let walls = [f.wall(a, b), f.wall((6.0, 0.0), (6.0, 3.0))];
        let s = f.m.strip_footings_under_walls(&walls, 1.2, 0.4, "Concrete").unwrap();
        let (o, ex, ey) = crate::rebar::strip_frame(f.m.sql(), s[0]).unwrap().unwrap();
        let local = |x: f64| {
            let d = ddc_geom::v3(x, 0.1, o.z) - o;
            (d.dot(ex), d.dot(ey), 0.1)
        };
        let rtype = f.m.rebar_types().unwrap()[0].id;
        let hooks = (ddc_geom::rebar::Hook::None, ddc_geom::rebar::Hook::None);
        let bar = |x0: f64, x1: f64| RebarSetSpec {
            host_kind: "strip_footing".into(),
            host: s[0],
            rtype,
            layout: RebarLayout::Free { a: local(x0), b: local(x1), hooks },
            mark: None,
        };
        let sets: Vec<_> = cut.iter().map(|&(x0, x1)| bar(x0, x1)).collect();
        f.m.add_rebar_sets(&sets).unwrap();
        // the ends of every bar in plan, each on a footing whose own axis passes it
        let bars = |f: &Fx| {
            let sql = "SELECT r.host, r.ax, r.ay, r.bx, r.by, s.ax, s.bx FROM rebar_set r \
                       JOIN strip_footing s ON s.id = r.host WHERE r.host_kind = 'strip_footing'";
            let mut st = f.m.sql().prepare(sql).unwrap();
            let rows = st.query_map([], |r| {
                let mut n = [0.0; 6];
                for (i, v) in n.iter_mut().enumerate() {
                    *v = r.get(i + 1)?;
                }
                Ok((r.get::<_, i64>(0)?, n))
            });
            let mut out = vec![];
            for (host, [ax, ay, bx, by, s0, s1]) in rows.unwrap().map(Result::unwrap) {
                let (o, ex, ey) = crate::rebar::strip_frame(f.m.sql(), host).unwrap().unwrap();
                let (p, q) = (o + ex * ax + ey * ay, o + ex * bx + ey * by);
                let mid = (p.x + q.x) / 2.0;
                assert!(mid > s0.min(s1) && mid < s0.max(s1), "bar at {mid} on the footing {s0}..{s1}");
                out.push([p.x.min(q.x), p.x.max(q.x), p.y, q.y]);
            }
            out.sort_by(|a, b| a[0].total_cmp(&b[0]));
            out
        };
        let was = bars(&f);
        f.m.divide_wall(walls[0], cut.len()).unwrap();
        let now = bars(&f);
        assert_eq!(now.len(), cut.len(), "{now:?}");
        for (x, y) in was.iter().zip(&now) {
            near(*y, *x);
        }
        f.m.undo().unwrap();
        assert_eq!(bars(&f), was);
    }
}
