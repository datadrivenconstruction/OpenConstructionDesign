// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{
    Anchor, BeamJoin, BeamSpec, BraceSpec, ConstraintKind, ConstraintSpec, GridSpec, LayerSpec,
    MemberHost, MemberShape, PanelKind, PanelSpec, RailingHost, RailingSpec, RampSpec, RebarHook,
    RebarLayout, RebarSetSpec, RunSpec, SepSpec, StripFootingSpec, SystemKind, WallSpec,
};
use ddc_geom::member::Just;
use ddc_geom::mep::PipeMaterial;

/// Contents of all tables except the journal, rows sorted.
fn rows(m: &Model) -> Vec<String> {
    let db = m.sql();
    let names: Vec<String> = {
        let mut st = db
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name<>'op' ORDER BY name")
            .unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap();
        v.map(|r| r.unwrap()).collect()
    };
    let mut out = vec![];
    for t in names {
        let mut st = db.prepare(&format!("SELECT * FROM {t}")).unwrap();
        let n = st.column_count();
        let v = st
            .query_map([], |r| {
                let c: Vec<String> = (0..n)
                    .map(|i| format!("{:?}", r.get::<_, Value>(i).unwrap()))
                    .collect();
                Ok(format!("{t}: {}", c.join("|")))
            })
            .unwrap();
        out.extend(v.map(|r| r.unwrap()));
    }
    out.sort();
    out
}

struct Fx {
    m: Model,
    lv: i64,
    wt: i64,
    mt: i64,
    sys: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec {
        material: "C".into(),
        thickness: 0.2,
    };
    let wt = m.add_wall_type("W", &[layer]).unwrap();
    let shape = MemberShape::Rect { b: 0.3, h: 0.5 };
    let mt = m.add_member_type("R", &shape, "Concrete").unwrap();
    let sys = m.add_mep_system("SAN", SystemKind::Sanitary).unwrap();
    Fx { m, lv, wt, mt, sys }
}

impl Fx {
    fn beam(&mut self, a: P, b: P, bulge: f64) -> i64 {
        self.m
            .add_beam(&BeamSpec {
                top_level: None,
                level: self.lv,
                member_type: self.mt,
                a: (a.0, a.1, 3.0),
                b: (b.0, b.1, 3.0),
                bulge,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            })
            .unwrap()
    }

    fn pipe(&mut self, a: P, b: P) -> i64 {
        let pts = vec![(a.0, a.1, 2.5), (b.0, b.1, 2.5)];
        let s = RunSpec::pipe(self.sys, self.lv, PipeMaterial::Pvc, 100, pts).unwrap();
        self.m.add_mep_run(&s).unwrap()
    }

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

    fn strip(&mut self, wall: Option<i64>) -> i64 {
        let s = StripFootingSpec {
            level: self.lv,
            wall,
            a: (0.0, 0.0),
            b: (8.0, 0.0),
            bulge: 0.0,
            width: 0.6,
            depth: 0.3,
            ecc: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        };
        self.m.add_strip_footings(&[s]).unwrap()[0]
    }

    fn curtain(&mut self) -> i64 {
        let sec = crate::parse_section("r 0.05 0.1").unwrap();
        self.m
            .add_curtain_wall(&CurtainSpec {
                level: self.lv,
                name: "CW".into(),
                a: (0.0, 0.0),
                b: (8.0, 0.0),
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
            .unwrap()
    }

    /// An element of the kind along y = 0 from x = 0, 8 m long (a ramp 6 m).
    fn make(&mut self, kind: &str) -> i64 {
        let (a, b) = ((0.0, 0.0), (8.0, 0.0));
        match kind {
            "beam" => self.beam(a, b, 0.0),
            "brace" => self
                .m
                .add_brace(&BraceSpec {
                    level: self.lv,
                    member_type: self.mt,
                    a: (0.0, 0.0, 0.0),
                    b: (8.0, 0.0, 4.0),
                    start: None,
                    end: None,
                    rotation: 0.0,
                })
                .unwrap(),
            "mep_run" => self.pipe(a, b),
            "railing" => {
                let path = vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0), (8.0, 0.0, 0.0)];
                let s = RailingSpec::new(self.lv, RailingHost::Path(path));
                self.m.add_railing(&s).unwrap()
            }
            "strip_footing" => self.strip(None),
            "curtain_wall" => self.curtain(),
            "room_sep" => {
                let s = SepSpec { level: self.lv, a, b };
                self.m.add_room_sep(&s).unwrap()
            }
            "grid" => self.m.add_grid(&GridSpec::line("A", a, b)).unwrap(),
            "ref_plane" => self.m.add_ref_plane("P", a, b).unwrap(),
            "ramp" => {
                let mut s = RampSpec::new(self.lv, None, vec![a, b]);
                s.top_offset = 0.5;
                self.m.add_ramp(&s).unwrap()
            }
            _ => unreachable!("{kind}"),
        }
    }

    /// Quantities of the elements together: they must not change when a line is split.
    fn qty(&self, kind: &str, of: &[i64]) -> Vec<f64> {
        let sum = |f: &dyn Fn(i64) -> Vec<f64>| {
            let mut out: Vec<f64> = vec![];
            for i in of {
                let v = f(*i);
                out.resize(v.len(), 0.0);
                for (o, x) in out.iter_mut().zip(v) {
                    *o += x;
                }
            }
            out
        };
        let m = &self.m;
        match kind {
            "beam" => sum(&|i| {
                let q = m.beam_quantities(i).unwrap();
                vec![q.length, q.volume]
            }),
            "brace" | "strip_footing" => sum(&|i| {
                let q = m.struct_quantities(kind, i).unwrap();
                vec![q.length, q.volume]
            }),
            "mep_run" => {
                let q = m.mep_quantities(Some(self.sys)).unwrap().total;
                vec![q.length, q.volume]
            }
            "railing" => sum(&|i| {
                let q = m.railing_quantities(i).unwrap();
                vec![q.length, q.rail_volume]
            }),
            "curtain_wall" => sum(&|i| vec![m.curtain_quantities(i).unwrap().gross_area]),
            "ramp" => sum(&|i| {
                let q = m.ramp_qty(i).unwrap();
                vec![q.run, q.rise, q.area]
            }),
            _ => sum(&|i| vec![m.line_of(kind, i).unwrap().plan_len()]),
        }
    }

    fn plane(&mut self, a: P, b: P) -> LineAt {
        let name = format!("cut {} {}", a.0, a.1);
        let id = self.m.add_ref_plane(&name, a, b).unwrap();
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        LineAt {
            of: Target::RefPlane(id),
            at: mid,
        }
    }
}

fn at(kind: &str, id: i64, p: P) -> LineAt {
    LineAt {
        of: target(kind, id).unwrap(),
        at: p,
    }
}

#[track_caller]
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} is not {b}");
}

#[track_caller]
fn ends(m: &Model, kind: &str, id: i64) -> (P, P) {
    let l = m.line_of(kind, id).unwrap();
    (xy(l.pts[0]), xy(l.pts[l.pts.len() - 1]))
}

#[track_caller]
fn at_x(m: &Model, kind: &str, id: i64, x0: f64, x1: f64) {
    let (a, b) = ends(m, kind, id);
    close(a.0, x0);
    close(b.0, x1);
}

/// The action is refused with this reason and nothing changes.
#[track_caller]
fn refused<T: std::fmt::Debug>(
    m: &mut Model,
    key: &str,
    f: impl FnOnce(&mut Model) -> Result<T, Error>,
) {
    let before = rows(m);
    match f(m) {
        Err(Error::Modify(ModifyError::Line(k, what))) => {
            assert_eq!(k, key, "{what}");
            assert!(!why_text(k, &what).starts_with(k), "no text for {k}");
        }
        other => panic!("{key} expected, got {other:?}"),
    }
    assert!(rows(m) == before, "a refused action changed the model");
}

fn full(kind: &str) -> f64 {
    if kind == "ramp" {
        6.0
    } else {
        8.0
    }
}

#[test]
fn split_keeps_length_and_quantity_and_undoes() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let before = rows(&f.m);
        let q = f.qty(kind, &[id]);
        let new = f.m.split_line(kind, id, (2.5, 0.4)).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_ne!(new, id);
        at_x(&f.m, kind, id, 0.0, 2.5);
        at_x(&f.m, kind, new, 2.5, full(kind));
        for (a, b) in f.qty(kind, &[id, new]).into_iter().zip(&q) {
            assert!((a - b).abs() < 1e-6, "{kind}: {a} was {b}");
        }
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), before, "{kind}");
        // once more, as a redo does
        let again = f.m.split_line(kind, id, (2.5, 0.4)).unwrap();
        at_x(&f.m, kind, again, 2.5, full(kind));
    }
}

#[test]
fn split_at_an_end_refuses() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        refused(&mut f.m, "at_end", |m| m.split_line(kind, id, (-1.0, 0.0)));
        refused(&mut f.m, "at_end", |m| m.split_line(kind, id, (20.0, 0.0)));
    }
}

#[test]
fn divide_makes_equal_parts_in_one_step() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let before = rows(&f.m);
        let q = f.qty(kind, &[id]);
        let v = f.m.divide_line(kind, id, 4).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!((v.len(), v[0]), (4, id));
        let step = full(kind) / 4.0;
        for (k, i) in v.iter().enumerate() {
            at_x(&f.m, kind, *i, step * k as f64, step * (k + 1) as f64);
        }
        for (a, b) in f.qty(kind, &v).into_iter().zip(&q) {
            assert!((a - b).abs() < 1e-6, "{kind}: {a} was {b}");
        }
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), before, "{kind}");
    }
}

#[test]
fn trim_and_extend_to_a_boundary() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let (near, over) = (f.plane((4.0, -1.0), (4.0, 1.0)), f.plane((9.0, 2.0), (9.0, 3.0)));
        let before = rows(&f.m);
        f.m.extend_line(at(kind, id, (1.0, 0.0)), near).unwrap_or_else(|e| panic!("{kind}: {e}"));
        at_x(&f.m, kind, id, 0.0, 4.0);
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), before, "{kind}");
        f.m.extend_line(at(kind, id, (5.0, 0.0)), near).unwrap();
        at_x(&f.m, kind, id, 4.0, full(kind));
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), before, "{kind}");
        f.m.extend_line(at(kind, id, (1.0, 0.0)), over).unwrap_or_else(|e| panic!("{kind}: {e}"));
        at_x(&f.m, kind, id, 0.0, 9.0);
        refused(&mut f.m, "already", |m| m.extend_line(at(kind, id, (1.0, 0.0)), over));
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), before, "{kind}");
    }
}

#[test]
fn boundary_parallel_or_clicked_on_refuses() {
    let mut f = fx();
    let id = f.make("beam");
    let (side, cross) = (f.plane((0.0, 2.0), (5.0, 2.0)), f.plane((4.0, -1.0), (4.0, 1.0)));
    let before = rows(&f.m);
    let e = f.m.extend_line(at("beam", id, (1.0, 0.0)), side).unwrap_err();
    assert!(matches!(e, Error::Modify(ModifyError::Parallel)), "{e:?}");
    let e = f.m.extend_line(at("beam", id, (4.0, 0.0)), cross).unwrap_err();
    assert!(matches!(e, Error::Modify(ModifyError::OnBoundary)), "{e:?}");
    assert!(rows(&f.m) == before);
}

#[test]
fn kinds_meet_each_other_and_walls() {
    // beam to wall
    let mut f = fx();
    let b = f.make("beam");
    let w = f.wall((5.0, -2.0), (5.0, 2.0));
    let wall = LineAt {
        of: Target::Wall(w),
        at: (5.0, 1.0),
    };
    f.m.extend_line(at("beam", b, (1.0, 0.0)), wall).unwrap();
    at_x(&f.m, "beam", b, 0.0, 5.0);
    // pipe to beam
    let p = f.pipe((2.0, -4.0), (2.0, 4.0));
    f.m.extend_line(at("mep_run", p, (2.0, -3.0)), at("beam", b, (1.0, 0.0))).unwrap();
    assert_eq!(ends(&f.m, "mep_run", p), ((2.0, -4.0), (2.0, 0.0)));
    // wall to beam
    let w = f.wall((1.0, -5.0), (1.0, -1.0));
    let wall = LineAt {
        of: Target::Wall(w),
        at: (1.0, -2.0),
    };
    f.m.extend_line(wall, at("beam", b, (1.0, 0.0))).unwrap();
    let r = wall_row(&f.m.db, w).unwrap();
    assert_eq!((r.a, r.b), ((1.0, -5.0), (1.0, 0.0)));
    // wall and beam to their corner, one undo step
    let before = rows(&f.m);
    let w = LineAt {
        of: Target::Wall(w),
        at: (1.0, -3.0),
    };
    f.m.trim_line(w, at("beam", b, (4.0, 0.0))).unwrap();
    at_x(&f.m, "beam", b, 1.0, 5.0);
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
}

#[test]
fn corner_trims_one_and_extends_the_other() {
    let mut f = fx();
    let a = f.make("beam");
    let b = f.beam((5.0, 1.0), (5.0, 6.0), 0.0);
    let before = rows(&f.m);
    f.m.trim_line(at("beam", a, (1.0, 0.0)), at("beam", b, (5.0, 4.0))).unwrap();
    at_x(&f.m, "beam", a, 0.0, 5.0);
    assert_eq!(ends(&f.m, "beam", b), ((5.0, 0.0), (5.0, 6.0)));
    refused(&mut f.m, "already", |m| {
        m.trim_line(at("beam", a, (1.0, 0.0)), at("beam", b, (5.0, 4.0)))
    });
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
}

#[test]
fn offset_makes_a_parallel_copy() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let before = rows(&f.m);
        for (left, y) in [(true, 1.5), (false, -1.5)] {
            let c = f.m.offset_line(kind, id, 1.5, left).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let (a, b) = ends(&f.m, kind, c);
            close(a.1, y);
            close(b.1, y);
            at_x(&f.m, kind, c, 0.0, full(kind));
            assert_eq!(ends(&f.m, kind, id), ((0.0, 0.0), (full(kind), 0.0)), "{kind}");
            f.m.undo().unwrap();
            assert_eq!(rows(&f.m), before, "{kind}");
        }
    }
}

#[test]
fn align_moves_the_axis_onto_the_line() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let before = rows(&f.m);
        let e = AlignEdge::LineAxis(target(kind, id).unwrap(), (1.0, 0.0));
        f.m.align(e, (0.0, 2.0), (1.0, 2.0)).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let (a, b) = ends(&f.m, kind, id);
        close(a.1, 2.0);
        close(b.1, 2.0);
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), before, "{kind}");
        let e = f.m.align(e, (0.0, 2.0), (1.0, 3.0)).unwrap_err();
        assert!(matches!(e, Error::Modify(ModifyError::NotParallel)), "{e:?}");
    }
}

#[test]
fn arc_beam_is_split_trimmed_and_offset() {
    let mut f = fx();
    let id = f.beam((0.0, 0.0), (8.0, 0.0), 0.4);
    let arc = f.m.line_of("beam", id).unwrap().arc().unwrap();
    let p = arc.point_at(arc.length() * 0.3);
    let before = rows(&f.m);
    let new = f.m.split_line("beam", id, (p.x, p.y)).unwrap();
    let parts = [id, new].map(|i| f.m.line_of("beam", i).unwrap());
    close(parts[0].plan_len(), arc.length() * 0.3);
    close(parts[1].plan_len(), arc.length() * 0.7);
    for l in &parts {
        close(l.arc().unwrap().radius, arc.radius);
    }
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
    // the arc crosses x = 4 once, below its chord
    let cut = f.plane((4.0, -9.0), (4.0, 9.0));
    f.m.extend_line(at("beam", id, (p.x, p.y)), cut).unwrap();
    let l = f.m.line_of("beam", id).unwrap();
    close(l.plan_len(), arc.length() / 2.0);
    close(l.pts[1].0, 4.0);
    f.m.undo().unwrap();
    // left of a counter-clockwise arc is its centre
    let c = f.m.offset_line("beam", id, 1.0, true).unwrap();
    let o = f.m.line_of("beam", c).unwrap().arc().unwrap();
    close(o.radius, arc.radius - 1.0);
    let e = AlignEdge::LineAxis(Target::Beam(id), (4.0, 0.0));
    refused(&mut f.m, "curved", |m| m.align(e, (0.0, 2.0), (1.0, 2.0)));
}

#[test]
fn locked_element_refuses() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let cut = f.plane((4.0, -1.0), (4.0, 1.0));
        if !f.m.can_pin(kind) {
            continue;
        }
        f.m.pin(&[(kind, id)]).unwrap();
        let before = rows(&f.m);
        assert!(f.m.split_line(kind, id, (2.5, 0.0)).is_err(), "{kind}");
        assert!(f.m.extend_line(at(kind, id, (1.0, 0.0)), cut).is_err(), "{kind}");
        assert!(rows(&f.m) == before, "{kind}");
    }
}

/// A member of a group behaves like a wall of a group: the same outcome, and the second part is
/// in the same relation to the group.
#[test]
fn group_member_behaves_like_a_wall() {
    let mut f = fx();
    let w = f.wall((0.0, 5.0), (8.0, 5.0));
    f.m.group_create("W", &[("wall", w)]).unwrap();
    let wall = f.m.split_wall_at(w, (3.0, 5.0)).ok();
    let wall = wall.map(|i| f.m.group_of("wall", i).unwrap().is_some());
    let b = f.make("beam");
    f.m.group_create("B", &[("beam", b)]).unwrap();
    let beam = f.m.split_line("beam", b, (3.0, 0.0)).ok();
    let beam = beam.map(|i| f.m.group_of("beam", i).unwrap().is_some());
    assert_eq!(beam, wall);
    assert_eq!(f.m.group_of("beam", b).unwrap().is_some(), f.m.group_of("wall", w).unwrap().is_some());
}

#[test]
fn braces_and_bars_go_to_the_part_they_are_on() {
    let mut f = fx();
    let b = f.make("beam");
    let anchor = |t: f64| Anchor {
        host: MemberHost::Beam,
        id: b,
        t,
    };
    let mut brace = |x: f64, t: f64| {
        f.m.add_brace(&BraceSpec {
            level: f.lv,
            member_type: f.mt,
            a: (x, 3.0, 0.0),
            b: (x, 0.0, 3.0),
            start: None,
            end: Some(anchor(t)),
            rotation: 0.0,
        })
        .unwrap()
    };
    let (one, two) = (brace(2.0, 0.25), brace(6.0, 0.75));
    let ty = f.m.rebar_types().unwrap()[0].id;
    let bar = |x0: f64, x1: f64| RebarSetSpec {
        host_kind: "beam".into(),
        host: b,
        rtype: ty,
        layout: RebarLayout::Free {
            a: (x0, 0.0, 0.0),
            b: (x1, 0.0, 0.0),
            hooks: (RebarHook::None, RebarHook::None),
        },
        mark: None,
    };
    let sets = f.m.add_rebar_sets(&[bar(0.5, 2.0), bar(5.0, 7.0)]).unwrap();
    let before = rows(&f.m);
    let new = f.m.split_line("beam", b, (4.0, 0.0)).unwrap();
    let end = |m: &Model, i: i64| m.brace(i).unwrap().end.unwrap();
    assert_eq!((end(&f.m, one).id, end(&f.m, two).id), (b, new));
    close(end(&f.m, one).t, 0.5);
    close(end(&f.m, two).t, 0.5);
    let host = |m: &Model, i: i64| m.rebar_set(i).unwrap().unwrap();
    assert_eq!(host(&f.m, sets[0]).host, b);
    let moved = host(&f.m, sets[1]);
    assert_eq!(moved.host, new);
    let RebarLayout::Free { a, b: e, .. } = moved.layout else {
        panic!()
    };
    close(a.0, 1.0);
    close(e.0, 3.0);
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
    refused(&mut f.m, "rebar", |m| m.split_line("beam", b, (6.0, 0.0)));
    let cut = f.plane((4.0, -1.0), (4.0, 1.0));
    refused(&mut f.m, "brace_out", |m| m.extend_line(at("beam", b, (1.0, 0.0)), cut));
    refused(&mut f.m, "brace_out", |m| extended(m, at("beam", b, (1.0, 0.0)), cut));
}

#[test]
fn analytical_ends_go_to_their_parts() {
    let mut f = fx();
    let b = f.make("beam");
    let adj = crate::AnalyticalAdj {
        start: (0.1, 0.0, 0.0),
        end: (0.2, 0.0, 0.0),
        release_start: None,
        release_end: None,
    };
    f.m.set_analytical_adj("beam", &[b], adj).unwrap();
    let before = rows(&f.m);
    let new = f.m.split_line("beam", b, (4.0, 0.0)).unwrap();
    let (one, two) = (
        f.m.analytical_adj("beam", b).unwrap().unwrap(),
        f.m.analytical_adj("beam", new).unwrap().unwrap(),
    );
    assert_eq!((one.start.0, one.end.0), (0.1, 0.0));
    assert_eq!((two.start.0, two.end.0), (0.0, 0.2));
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
}

#[test]
fn hosted_elements_refuse_and_name_the_host() {
    let mut f = fx();
    let w = f.wall((0.0, 0.0), (8.0, 0.0));
    let s = f.strip(Some(w));
    refused(&mut f.m, "hosted", |m| m.split_line("strip_footing", s, (3.0, 0.0)));
    refused(&mut f.m, "hosted", |m| m.offset_line("strip_footing", s, 1.0, true));
    let b = f.beam((0.0, 2.0), (8.0, 2.0), 0.0);
    let brace = f
        .m
        .add_brace(&BraceSpec {
            level: f.lv,
            member_type: f.mt,
            a: (0.0, 6.0, 0.0),
            b: (4.0, 2.0, 3.0),
            start: None,
            end: Some(Anchor {
                host: MemberHost::Beam,
                id: b,
                t: 0.5,
            }),
            rotation: 0.0,
        })
        .unwrap();
    refused(&mut f.m, "hosted", |m| m.split_line("brace", brace, (2.0, 4.0)));
    let e = f.m.split_line("brace", brace, (2.0, 4.0)).unwrap_err();
    assert!(e.to_string().contains(&format!("beam {b}")), "{e}");
}

#[test]
fn curtain_panels_keep_their_place() {
    let mut f = fx();
    let c = f.curtain();
    let solid = PanelSpec {
        kind: PanelKind::Solid,
        name: "S".into(),
        swing_side: false,
        swing_hinge: false,
    };
    for (i, j) in [(1, 0), (6, 1)] {
        f.m.set_curtain_panel(c, i, j, &solid).unwrap();
    }
    let cells = |m: &Model, id: i64| -> Vec<(i64, i64)> {
        panels_of(&m.db, id).unwrap().iter().map(|p| (p.i, p.j)).collect()
    };
    let before = rows(&f.m);
    let new = f.m.split_line("curtain_wall", c, (4.0, 0.0)).unwrap();
    assert_eq!(cells(&f.m, c), [(1, 0)]);
    assert_eq!(cells(&f.m, new), [(2, 1)]);
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
    // the start moves: the panel keeps its place, so its column number changes
    let cut = f.plane((2.5, -1.0), (2.5, 1.0));
    let before = rows(&f.m);
    f.m.extend_line(at("curtain_wall", c, (6.0, 0.0)), cut).unwrap();
    assert_eq!(cells(&f.m, c), [(4, 1)]);
    f.m.undo().unwrap();
    assert_eq!(rows(&f.m), before);
    let door = PanelSpec {
        kind: PanelKind::Door,
        ..solid
    };
    f.m.set_curtain_panel(c, 3, 0, &door).unwrap();
    refused(&mut f.m, "curtain_panel", |m| m.split_line("curtain_wall", c, (3.5, 0.0)));
    refused(&mut f.m, "curtain_panel", |m| m.extend_line(at("curtain_wall", c, (1.0, 0.0)), cut));
    refused(&mut f.m, "curtain_panel", |m| extended(m, at("curtain_wall", c, (1.0, 0.0)), cut));
    let new = f.m.split_line("curtain_wall", c, (3.0, 0.0)).unwrap();
    assert_eq!(cells(&f.m, new), [(0, 0), (3, 1)]);
}

#[test]
fn split_run_stays_one_network() {
    let mut f = fx();
    let pts = vec![(0.0, 0.0, 2.5), (8.0, 0.0, 2.5)];
    let mut s = RunSpec::pipe(f.sys, f.lv, PipeMaterial::Pvc, 100, pts).unwrap();
    s.caps = (true, true);
    let id = f.m.add_mep_run(&s).unwrap();
    f.pipe((2.0, 0.0), (2.0, 5.0));
    let open = f.m.mep_network(Some(f.sys)).unwrap().open_ends.len();
    let new = f.m.split_line("mep_run", id, (5.0, 0.0)).unwrap();
    assert_eq!(f.m.mep_run(id).unwrap().caps, (true, false));
    assert_eq!(f.m.mep_run(new).unwrap().caps, (false, true));
    let net = f.m.mep_network(Some(f.sys)).unwrap();
    assert_eq!(net.open_ends.len(), open);
    // an end that is joined stays, and a branch is not cut off
    let cut = f.plane((7.0, -1.0), (7.0, 1.0));
    refused(&mut f.m, "mep_joined", |m| m.extend_line(at("mep_run", new, (7.5, 0.0)), cut));
    refused(&mut f.m, "mep_joined", |m| extended(m, at("mep_run", new, (7.5, 0.0)), cut));
    let cut = f.plane((1.0, -1.0), (1.0, 1.0));
    refused(&mut f.m, "mep_joined", |m| m.extend_line(at("mep_run", id, (0.5, 0.0)), cut));
    let cut = f.plane((3.0, -1.0), (3.0, 1.0));
    refused(&mut f.m, "mep_tap", |m| m.extend_line(at("mep_run", id, (4.0, 0.0)), cut));
    refused(&mut f.m, "mep_tap", |m| extended(m, at("mep_run", id, (4.0, 0.0)), cut));
}

#[test]
fn run_is_not_split_at_a_bend() {
    let mut f = fx();
    let pts = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5), (4.0, 4.0, 2.5)];
    let s = RunSpec::pipe(f.sys, f.lv, PipeMaterial::Pvc, 100, pts).unwrap();
    let id = f.m.add_mep_run(&s).unwrap();
    refused(&mut f.m, "bend", |m| m.split_line("mep_run", id, (4.0, 0.0)));
    let new = f.m.split_line("mep_run", id, (4.0, 2.0)).unwrap();
    assert_eq!(f.m.mep_run(id).unwrap().points.len(), 3);
    assert_eq!(f.m.mep_run(new).unwrap().points.len(), 2);
}

#[test]
fn constrained_grid_refuses_and_dimensions_follow() {
    let mut f = fx();
    let g = f.make("grid");
    let w = f.wall((1.0, 0.0), (5.0, 0.0));
    f.m.add_constraint(&ConstraintSpec {
        kind: ConstraintKind::AlignGrid,
        walls: vec![w, g],
        value: None,
    })
    .unwrap();
    refused(&mut f.m, "rule", |m| m.split_line("grid", g, (3.0, 0.0)));
}

#[test]
fn both_parts_keep_the_phase() {
    let mut f = fx();
    let b = f.make("beam");
    let first = crate::phases::first(&f.m.db).unwrap().unwrap();
    let late = f.m.add_phase("Later", None).unwrap();
    f.m.set_current_phase(late).unwrap();
    assert_ne!(first, late);
    let phase = |m: &Model, id: i64| -> Option<i64> {
        m.db.query_row("SELECT created FROM elem_phase WHERE kind='beam' AND ref=?1", [id], |r| r.get(0))
            .optional()
            .unwrap()
    };
    let was = phase(&f.m, b).unwrap_or(first);
    let new = f.m.split_line("beam", b, (4.0, 0.0)).unwrap();
    assert_eq!(phase(&f.m, new).unwrap_or(first), was);
    assert_eq!(phase(&f.m, b).unwrap_or(first), was);
}

#[test]
fn ramp_with_a_turn_refuses() {
    let mut f = fx();
    let path = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 20.0)];
    let mut s = RampSpec::new(f.lv, None, path);
    s.top_offset = 1.0;
    let id = f.m.add_ramp(&s).unwrap();
    refused(&mut f.m, "ramp_landing", |m| m.split_line("ramp", id, (2.0, 0.0)));
    refused(&mut f.m, "ramp_landing", |m| m.offset_line("ramp", id, 1.0, true));
}

#[test]
fn vertical_brace_and_other_elements_refuse() {
    let mut f = fx();
    let id = f
        .m
        .add_brace(&BraceSpec {
            level: f.lv,
            member_type: f.mt,
            a: (0.0, 0.0, 0.0),
            b: (0.0, 0.0, 3.0),
            start: None,
            end: None,
            rotation: 0.0,
        })
        .unwrap();
    refused(&mut f.m, "vertical", |m| m.split_line("brace", id, (0.0, 0.0)));
    refused(&mut f.m, "not_line", |m| m.split_line("slab", 1, (0.0, 0.0)));
    let gone = f.m.split_line("beam", 999, (0.0, 0.0)).unwrap_err();
    assert!(matches!(gone, Error::Modify(ModifyError::NotFound(_))), "{gone:?}");
}

#[test]
fn offset_of_a_bent_line_keeps_the_distance() {
    let mut f = fx();
    let path = vec![(0.0, 0.0, 0.0), (6.0, 0.0, 0.0), (6.0, 4.0, 0.0)];
    let s = RailingSpec::new(f.lv, RailingHost::Path(path));
    let id = f.m.add_railing(&s).unwrap();
    let c = f.m.offset_line("railing", id, 1.0, true).unwrap();
    let l = f.m.line_of("railing", c).unwrap();
    let want = [(0.0, 1.0), (5.0, 1.0), (5.0, 4.0)];
    for (p, w) in l.pts.iter().zip(want) {
        close(p.0, w.0);
        close(p.1, w.1);
    }
    let e = f.m.offset_line("railing", id, 5.0, true).unwrap_err();
    assert!(matches!(e, Error::Modify(ModifyError::Degenerate(_))), "{e:?}");
}

#[test]
fn a_key_is_not_a_longer_number() {
    assert!(names("beam:12;brace:3", "beam:12"));
    assert!(!names("beam:123;brace:3", "beam:12"));
    assert!(names("beam:123;beam:12", "beam:12"));
}

#[test]
fn second_part_takes_the_properties_but_not_the_key() {
    let mut f = fx();
    let b = f.make("beam");
    let key = (Value::Text("b1/beam".into()), "");
    f.m.set_prop("beam", b, crate::KEY_PROP, Some(key)).unwrap();
    f.m.set_prop("beam", b, "Mark", Some((Value::Text("B7".into()), ""))).unwrap();
    let new = f.m.split_line("beam", b, (4.0, 0.0)).unwrap();
    let prop = |id: i64, key: &str| -> Option<String> {
        f.m.db
            .query_row(
                "SELECT value FROM prop WHERE kind='beam' AND ref=?1 AND key=?2",
                params![id, key],
                |r| r.get(0),
            )
            .optional()
            .unwrap()
    };
    assert_eq!(prop(new, "Mark").as_deref(), Some("B7"));
    assert_eq!(prop(new, crate::KEY_PROP), None);
    assert_eq!(prop(b, crate::KEY_PROP).as_deref(), Some("b1/beam"));
}

#[test]
fn outer_ends_of_a_split_beam_keep_their_joint_and_the_cut_ends_meet() {
    let mut f = fx();
    let b = f.make("beam");
    f.m.db.execute("UPDATE beam SET join_start='miter',join_end='miter' WHERE id=?1", [b]).unwrap();
    let new = f.m.split_line("beam", b, (3.0, 0.0)).unwrap();
    let joint = |id: i64| -> (String, String) {
        f.m.db
            .query_row("SELECT join_start,join_end FROM beam WHERE id=?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    };
    assert_eq!(joint(b), ("miter".into(), "none".into()));
    assert_eq!(joint(new), ("none".into(), "miter".into()));
    let (first, second) = (ends(&f.m, "beam", b), ends(&f.m, "beam", new));
    assert_eq!(first.1, second.0);
}

#[test]
fn undo_in_the_middle_goes_back_step_by_step_and_a_new_split_works() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let start = rows(&f.m);
        let new = f.m.split_line(kind, id, (4.0, 0.0)).unwrap();
        let one = rows(&f.m);
        f.m.split_line(kind, new, (5.0, 0.0)).unwrap();
        let two = rows(&f.m);
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), one, "{kind}");
        // the editor redoes by running the step again
        f.m.split_line(kind, new, (5.0, 0.0)).unwrap();
        assert_eq!(rows(&f.m).len(), two.len(), "{kind}");
        f.m.undo().unwrap();
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), start, "{kind}");
        f.m.split_line(kind, id, (2.0, 0.0)).unwrap();
        f.m.undo().unwrap();
        assert_eq!(rows(&f.m), start, "{kind}");
    }
}

#[test]
fn a_refused_cut_has_a_code_and_its_text() {
    let r = Error::Modify(ModifyError::Line("at_end", String::new())).rejection();
    assert_eq!(r.code, ddc_ops::Code::Geometry);
    assert_eq!(r.got.as_deref(), Some("the cut is at an end"));
    let r = Error::Modify(ModifyError::Line("hosted", "wall 3".into())).rejection();
    assert_eq!(r.code, ddc_ops::Code::Unsupported);
    assert!(r.got.unwrap().contains("wall 3"));
}

/// The picture of Extend and of Trim before the click.
fn extended(m: &Model, line: LineAt, to: LineAt) -> Result<Vec<(Target, Line)>, Error> {
    m.kept_lines(&m.extend_plan(line, to)?)
}

fn trimmed_to(m: &Model, a: LineAt, b: LineAt) -> Result<Vec<(Target, Line)>, Error> {
    m.kept_lines(&m.trim_plan(a, b)?)
}

#[track_caller]
fn same(a: &Line, b: &Line) {
    assert_eq!(a.pts.len(), b.pts.len(), "{a:?} is not {b:?}");
    close(a.bulge, b.bulge);
    for (p, q) in a.pts.iter().zip(&b.pts) {
        close(p.0, q.0);
        close(p.1, q.1);
        close(p.2, q.2);
    }
}

/// The picture before the click is the line the click writes, and it is refused where the click is.
#[test]
fn the_preview_is_the_line_that_is_written() {
    for kind in LINE_KINDS {
        let mut f = fx();
        let id = f.make(kind);
        let (near, over) = (f.plane((4.0, -1.0), (4.0, 1.0)), f.plane((9.0, 2.0), (9.0, 3.0)));
        let before = rows(&f.m);
        for (x, to) in [(1.0, near), (5.0, near), (1.0, over)] {
            let line = at(kind, id, (x, 0.0));
            let seen = extended(&f.m, line, to).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert!(rows(&f.m) == before, "{kind}: a preview writes nothing");
            f.m.extend_line(line, to).unwrap();
            assert_eq!((seen.len(), seen[0].0), (1, line.of));
            same(&seen[0].1, &f.m.line_of(kind, id).unwrap());
            let again = extended(&f.m, line, to).map(|_| ());
            assert_eq!(again.unwrap_err().to_string(), f.m.extend_line(line, to).unwrap_err().to_string());
            f.m.undo().unwrap();
        }
        if f.m.can_pin(kind) {
            f.m.pin(&[(kind, id)]).unwrap();
            let e = extended(&f.m, at(kind, id, (1.0, 0.0)), near).unwrap_err();
            assert!(e.to_string().contains(crate::groups::PINNED_MSG), "{kind}: {e}");
            assert!(f.m.extend_line(at(kind, id, (1.0, 0.0)), near).is_err(), "{kind}");
        }
    }
}

#[test]
fn the_corner_preview_shows_both_lines() {
    let mut f = fx();
    let (b, g) = (f.make("beam"), f.make("grid"));
    let w = f.wall((5.0, -2.0), (5.0, 2.0));
    let wall = LineAt { of: Target::Wall(w), at: (5.0, 1.0) };
    for (kind, id) in [("beam", b), ("grid", g)] {
        let before = rows(&f.m);
        let seen = trimmed_to(&f.m, at(kind, id, (1.0, 0.0)), wall).unwrap();
        f.m.trim_line(at(kind, id, (1.0, 0.0)), wall).unwrap();
        assert_eq!(seen.len(), 2);
        same(&seen[0].1, &f.m.line_of(kind, id).unwrap());
        same(&seen[1].1, &f.m.line_axis(Target::Wall(w)).unwrap());
        assert_eq!((xy(seen[0].1.pts[1]), xy(seen[1].1.pts[0])), ((5.0, 0.0), (5.0, 0.0)), "{kind}");
        f.m.undo().unwrap();
        assert!(rows(&f.m) == before, "{kind}: one undo step");
    }
    f.m.pin(&[("wall", w)]).unwrap();
    let e = trimmed_to(&f.m, at("beam", b, (1.0, 0.0)), wall).unwrap_err();
    assert!(e.to_string().contains("element is pinned: wall"), "{e}");
}

/// Radius 2.5 about (2, 1.5) from (0, 0) to (4, 0), its middle at (2, -1).
fn arc_wall(f: &mut Fx) -> (i64, ArcAxis) {
    let w = f.wall((0.0, 0.0), (4.0, 0.0));
    f.m.set_wall_bulge(w, 0.5).unwrap();
    (w, f.m.line_axis(Target::Wall(w)).unwrap().arc().unwrap())
}

#[test]
fn a_curved_wall_is_trimmed_and_its_door_stays() {
    let mut f = fx();
    let (w, arc) = arc_wall(&mut f);
    let full = 10.0 * 0.5f64.atan();
    close(arc.length(), full);
    let spec = crate::OpeningSpec { along: 3.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let d = f.m.add_opening(w, &spec).unwrap();
    let cut = f.wall((2.0, -3.0), (2.0, 3.0));
    let click = |k: f64| {
        let p = arc.point_at(k * arc.length());
        Some((p.x, p.y))
    };
    let before = rows(&f.m);
    let to = LineAt { of: Target::Wall(cut), at: (2.0, 2.0) };
    let seen = extended(&f.m, LineAt { of: Target::Wall(w), at: click(0.9).unwrap() }, to).unwrap();
    f.m.trim_to_at(w, Reference::Wall(cut), click(0.9)).unwrap();
    let l = f.m.line_axis(Target::Wall(w)).unwrap();
    same(&seen[0].1, &l);
    close(l.plan_len(), full / 2.0);
    close(l.arc().unwrap().radius, 2.5);
    assert!(len(sub(xy(l.pts[0]), (2.0, -1.0))) < 1e-9 && xy(l.pts[1]) == (4.0, 0.0), "{l:?}");
    let along: f64 = f.m.db.query_row("SELECT along FROM opening WHERE id=?1", [d], |r| r.get(0)).unwrap();
    close(along, 3.0 - full / 2.0);
    f.m.undo().unwrap();
    assert!(rows(&f.m) == before, "one undo step");
    // the other half has the door
    let e = f.m.trim_to_at(w, Reference::Wall(cut), click(0.1)).unwrap_err();
    assert!(matches!(e, Error::Modify(ModifyError::OpeningOutside(x)) if x == d), "{e:?}");
    let seen = extended(&f.m, LineAt { of: Target::Wall(w), at: click(0.1).unwrap() }, to).unwrap_err();
    assert_eq!(seen.to_string(), e.to_string());
    assert!(rows(&f.m) == before);
}

#[test]
fn a_curved_wall_is_extended_and_meets_a_straight_one() {
    let mut f = fx();
    let (w, _) = arc_wall(&mut f);
    // the line x = 4.3 meets the circle nearest to the end (4, 0)
    let far = f.wall((4.3, 3.0), (4.3, 5.0));
    f.m.trim_to_at(w, Reference::Wall(far), Some((2.0, -1.0))).unwrap();
    let l = f.m.line_axis(Target::Wall(w)).unwrap();
    assert!(len(sub(xy(l.pts[1]), (4.3, 1.5 - 0.96f64.sqrt()))) < 1e-9 && xy(l.pts[0]) == (0.0, 0.0), "{l:?}");
    close(l.plan_len(), 2.5 * (std::f64::consts::PI - 0.6f64.asin() - 0.92f64.acos()));
    close(l.arc().unwrap().radius, 2.5);
    f.m.undo().unwrap();
    // a straight wall goes to the curved one, then both to their corner
    let s = f.wall((2.0, -3.0), (2.0, -2.0));
    f.m.trim_to_at(s, Reference::Wall(w), Some((2.0, -2.5))).unwrap();
    let r = wall_row(&f.m.db, s).unwrap();
    assert!(r.a == (2.0, -3.0) && len(sub(r.b, (2.0, -1.0))) < 1e-9, "{:?}", r.b);
    f.m.undo().unwrap();
    let stem = f.wall((4.0, 0.0), (7.0, 0.0));
    let before = rows(&f.m);
    crate::take_left_open();
    f.m.trim_corner_at(w, s, Some((0.0, 0.0)), Some((2.0, -2.5))).unwrap();
    let (l, r) = (f.m.line_axis(Target::Wall(w)).unwrap(), wall_row(&f.m.db, s).unwrap());
    close(l.plan_len(), 5.0 * 0.5f64.atan());
    assert!(len(sub(xy(l.pts[1]), r.b)) < 1e-9 && len(sub(r.b, (2.0, -1.0))) < 1e-9, "{l:?}");
    // the wall on the part that is gone is named
    assert_eq!(crate::take_left_open(), vec![(stem, Stayed::Curved)]);
    f.m.undo().unwrap();
    assert!(rows(&f.m) == before, "one undo step");
}
