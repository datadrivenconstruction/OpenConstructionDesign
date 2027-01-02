// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Each grip: a drag gives an exact model state; one undo; dimensions and snapping.

use super::*;
use ddc_model::{
    BeamJoin, ConstraintKind, ConstraintSpec, Just, LayerSpec, PipeMaterial, RailingHost,
    RailingSpec, ShaftSpec, SlabSpec, StairSpec, SystemKind, WallSpec,
};

struct M {
    m: Model,
    lv: i64,
    top: i64,
    wt: i64,
    st: i64,
}

fn base() -> M {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let top = m.add_level("L2", 3.0).unwrap();
    let layer = [LayerSpec {
        material: "c".into(),
        thickness: 0.2,
    }];
    let wt = m.add_wall_type("W", &layer).unwrap();
    let st = m.add_slab_type("S", &layer).unwrap();
    M { m, lv, top, wt, st }
}

fn wall(t: &mut M, a: (f64, f64), b: (f64, f64)) -> i64 {
    t.m.add_wall(&WallSpec {
        a,
        b,
        level: t.lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type: t.wt,
        offset0: None,
    })
    .unwrap()
}

fn find(m: &Model, k: Kind, id: i64, role: Role) -> Grip {
    grips(m, k, id)
        .unwrap()
        .into_iter()
        .find(|g| g.role == role)
        .unwrap_or_else(|| panic!("{k:?} {role:?}"))
}

fn drag(m: &mut Model, k: Kind, id: i64, role: Role, to: V2) {
    let g = find(m, k, id, role);
    apply(m, &g, to).unwrap();
}

/// 1.2 m wide along y = 0: the right edge pulled from -0.6 to -1.0 makes 1.6 m, the left one stays
/// at 0.6; 2.0 typed for the dimension puts the axis at -0.4.
#[test]
fn a_ramp_is_widened_by_its_edge() {
    let mut t = base();
    let mut s = ddc_model::RampSpec::new(t.lv, None, vec![(0.0, 0.0), (6.0, 0.0)]);
    s.top_offset = 0.5;
    let r = t.m.add_ramp(&s).unwrap();
    let g = find(&t.m, Kind::Ramp, r, Role::Width);
    assert!((g.pos - v2(3.0, -0.6)).len() < 1e-9, "{:?}", g.pos);
    let shown = preview_of(&t.m, &compute(&t.m, &g, v2(3.3, -1.0)).unwrap()).concat();
    let y = |f: fn(f64, f64) -> f64| shown.iter().map(|p| p.y).reduce(f).unwrap();
    assert!((y(f64::min) + 1.0).abs() < 1e-9 && (y(f64::max) - 0.6).abs() < 1e-9, "{shown:?}");
    drag(&mut t.m, Kind::Ramp, r, Role::Width, v2(3.3, -1.0));
    let is = |m: &Model, w: f64, at: f64| {
        let s = m.ramp(r).unwrap();
        (s.width - w).abs() < 1e-9 && s.path.iter().all(|p| (p.1 - at).abs() < 1e-9) && s.path[1].0 == 6.0
    };
    assert!(is(&t.m, 1.6, -0.2), "{:?}", t.m.ramp(r));
    let g = find(&t.m, Kind::Ramp, r, Role::Width);
    let d = dims(&t.m, &g, g.pos).unwrap();
    assert!((d[0].value - 1.6).abs() < 1e-9, "{d:?}");
    apply_value(&mut t.m, &g, &d[0], 2.0).unwrap();
    assert!(is(&t.m, 2.0, -0.4), "{:?}", t.m.ramp(r));
    t.m.undo().unwrap();
    assert!(is(&t.m, 1.6, -0.2), "one step back");
    assert!(compute(&t.m, &g, v2(3.0, 0.4)).is_err(), "0.2 m is no ramp");
}

/// 1.2 m wide round a corner, the first run pulled out by 0.4 m: both runs keep their left edge, at
/// y = 0.6 and x = 6 - 0.6 = 5.4, and the axis goes 0.2 m to the right of each.
#[test]
fn a_bent_ramp_keeps_the_other_edge_on_every_run() {
    let mut t = base();
    let mut s = ddc_model::RampSpec::new(t.lv, None, vec![(0.0, 0.0), (6.0, 0.0), (6.0, 3.0)]);
    s.top_offset = 0.5;
    let r = t.m.add_ramp(&s).unwrap();
    let g = find(&t.m, Kind::Ramp, r, Role::Width);
    apply(&mut t.m, &g, g.pos + v2(0.0, -0.4)).unwrap();
    let now = t.m.ramp(r).unwrap();
    assert!((now.width - 1.6).abs() < 1e-9, "{now:?}");
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    assert!(now.path.iter().zip([(0.0, -0.2), (6.2, -0.2), (6.2, 3.0)]).all(|(a, b)| near(*a, b)), "{now:?}");
    let l = t.m.ramp_layout(r).unwrap();
    let left = |i: usize| l.flights[i].start + v2(-l.flights[i].dir.y, l.flights[i].dir.x) * 0.8;
    assert!((left(0).y - 0.6).abs() < 1e-9 && (left(1).x - 5.4).abs() < 1e-9, "{:?} {:?}", left(0), left(1));
}

/// Turned to climb along y about the middle of its axis: x goes to y and y to -x. The corner of the
/// second ramp has its middle at (4, 1): (0, 0) comes to (4 + 1, 1 - 4).
#[test]
fn a_ramp_is_turned_about_its_middle() {
    for (path, at, want) in [
        (vec![(0.0, 0.0), (6.0, 0.0)], v2(3.0, 0.0), vec![(3.0, -3.0), (3.0, 3.0)]),
        (vec![(0.0, 0.0), (6.0, 0.0), (6.0, 3.0)], v2(4.0, 1.0), vec![(5.0, -3.0), (5.0, 3.0), (2.0, 3.0)]),
    ] {
        let mut t = base();
        let mut s = ddc_model::RampSpec::new(t.lv, None, path.clone());
        s.top_offset = 0.5;
        let r = t.m.add_ramp(&s).unwrap();
        let g = find(&t.m, Kind::Ramp, r, Role::Rotate);
        assert!((g.pos - at - v2(0.8, 0.0)).len() < 1e-9, "beside the middle, up the first run: {:?}", g.pos);
        assert!(compute(&t.m, &g, at).is_err(), "no direction");
        apply(&mut t.m, &g, at + v2(0.0, 2.0)).unwrap();
        let now = t.m.ramp(r).unwrap().path;
        assert!(now.len() == want.len() && now.iter().zip(&want).all(|(a, b)| (pv(*a) - pv(*b)).len() < 1e-9), "{now:?}");
        t.m.undo().unwrap();
        assert_eq!(t.m.ramp(r).unwrap().path, path);
    }
}

const SQ: [(f64, f64); 4] = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];

#[test]
fn wall_ends_flip_and_typed_length() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    drag(&mut t.m, Kind::Wall, w, Role::End(1), v2(5.0, 0.0));
    assert_eq!(wall_axis(&t.m, w).unwrap(), (v2(0.0, 0.0), v2(5.0, 0.0)));
    drag(&mut t.m, Kind::Wall, w, Role::Flip, v2(0.0, 0.0));
    assert_eq!(wall_axis(&t.m, w).unwrap(), (v2(5.0, 0.0), v2(0.0, 0.0)));
    t.m.undo().unwrap();
    // a click on the temporary length dimension, then entering 3.25 m
    let g = find(&t.m, Kind::Wall, w, Role::End(1));
    let d = dims(&t.m, &g, g.pos).unwrap();
    assert!((d[0].value - 5.0).abs() < 1e-12, "primary dim is length");
    apply_value(&mut t.m, &g, &d[0], 3.25).unwrap();
    let (a, b) = wall_axis(&t.m, w).unwrap();
    assert_eq!(a, v2(0.0, 0.0));
    assert!((b - v2(3.25, 0.0)).len() < 1e-12);
}

#[test]
fn slab_vertex_and_edge() {
    let mut t = base();
    let s =
        t.m.add_slab(&SlabSpec {
            level: t.lv,
            slab_type: t.st,
            offset: 0.0,
            outer: SQ.to_vec(),
            holes: vec![],
        })
        .unwrap();
    drag(&mut t.m, Kind::Slab, s, Role::Vertex(2), v2(5.0, 4.0));
    assert_eq!(t.m.slab_rings(s).unwrap()[0][2], (5.0, 4.0));
    // edge 0 (the bottom one) moves only along its normal: drag sideways and down
    let g = find(&t.m, Kind::Slab, s, Role::Edge(0));
    apply(&mut t.m, &g, g.pos + v2(0.7, -1.0)).unwrap();
    let r = &t.m.slab_rings(s).unwrap()[0];
    assert!((r[0].1 + 1.0).abs() < 1e-12 && (r[1].1 + 1.0).abs() < 1e-12);
    assert!((r[0].0).abs() < 1e-12 && (r[1].0 - 4.0).abs() < 1e-12);
}

#[test]
fn ceiling_and_roof_boundaries() {
    let mut t = base();
    let c =
        t.m.add_ceiling(&CeilingSpec {
            level: t.lv,
            slab_type: t.st,
            height: 2.7,
            outer: SQ.to_vec(),
            holes: vec![],
        })
        .unwrap();
    drag(&mut t.m, Kind::Ceiling, c, Role::Vertex(1), v2(6.0, 0.0));
    assert_eq!(t.m.ceiling_rings(c).unwrap()[0][1], (6.0, 0.0));
    let r =
        t.m.add_roof(&RoofSpec {
            level: t.top,
            slab_type: t.st,
            offset: 0.0,
            overhang: 0.0,
            fascia: 0.2,
            kind: RoofKind::Footprint {
                ring: SQ.to_vec(),
                slopes: vec![Some(30.0), None, Some(30.0), None],
                mansard: None,
            },
        })
        .unwrap();
    let g = find(&t.m, Kind::Roof, r, Role::Edge(1));
    apply(&mut t.m, &g, g.pos + v2(1.5, 0.0)).unwrap();
    let RoofKind::Footprint { ring, .. } = t.m.roof(r).unwrap().kind else {
        panic!()
    };
    assert_eq!((ring[1], ring[2]), ((5.5, 0.0), (5.5, 3.0)));
}

#[test]
fn column_beam_move_rotate_ends() {
    let mut t = base();
    let mt = t.m.add_catalog_member_type("R 400x400").unwrap();
    let c =
        t.m.add_column(&ColumnSpec {
            level: t.lv,
            top_level: Some(t.top),
            member_type: mt,
            structural: true,
            at: (1.0, 1.0),
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    drag(&mut t.m, Kind::Column, c, Role::Move, v2(2.0, 3.0));
    drag(&mut t.m, Kind::Column, c, Role::Rotate, v2(2.0, 4.0));
    let s = t.m.column(c).unwrap();
    assert_eq!(s.at, (2.0, 3.0));
    assert!((s.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    let b =
        t.m.add_beam(&BeamSpec {
            top_level: None,
            level: t.top,
            member_type: mt,
            a: (0.0, 0.0, 0.0),
            b: (5.0, 0.0, 0.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::default(),
            join_end: BeamJoin::default(),
        })
        .unwrap();
    drag(&mut t.m, Kind::Beam, b, Role::End(1), v2(6.0, 2.0));
    assert_eq!(t.m.beam(b).unwrap().b, (6.0, 2.0, 0.0));
}

#[test]
fn stair_run_and_railing_path() {
    let mut t = base();
    let s =
        t.m.add_stair(&StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0))
            .unwrap();
    let n = (t.m.stair_layout(s).unwrap().risers - 1) as f64;
    drag(&mut t.m, Kind::Stair, s, Role::Run, v2(n * 0.28, 0.4));
    assert!((t.m.stair(s).unwrap().tread.unwrap() - 0.28).abs() < 1e-12);
    let g = find(&t.m, Kind::Stair, s, Role::Run);
    assert!(
        (g.pos - v2(n * 0.28, 0.0)).len() < 1e-9,
        "run grip at new end"
    );
    drag(&mut t.m, Kind::Stair, s, Role::Move, v2(1.0, 2.0));
    assert_eq!(t.m.stair(s).unwrap().origin, (1.0, 2.0));
    let r =
        t.m.add_railing(&RailingSpec::new(
            t.lv,
            RailingHost::Path(vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0), (3.0, 3.0, 0.5)]),
        ))
        .unwrap();
    drag(&mut t.m, Kind::Railing, r, Role::Vertex(2), v2(4.0, 3.0));
    assert_eq!(t.m.railing_path(r).unwrap()[2], (4.0, 3.0, 0.5));
}

/// 3.0 m in 17 risers, tread 0.63 - 2 * 3 / 17 = 0.277059 m: 16 treads are 4.432941 m long.
#[test]
fn a_dragged_stair_is_previewed_in_its_own_size_and_a_bad_run_is_refused_at_once() {
    let mut t = base();
    let mut sp = StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0);
    let s = t.m.add_stair(&sp).unwrap();
    let shown = |m: &Model, role: Role, to: V2| preview_of(m, &compute(m, &find(m, Kind::Stair, s, role), to).unwrap());
    let rings = shown(&t.m, Role::Move, v2(1.0, 2.0));
    assert_eq!(rings.len(), 1);
    let far = |f: fn(&V2) -> f64| rings[0].iter().map(f).fold((f64::MAX, f64::MIN), |a, v| (a.0.min(v), a.1.max(v)));
    let (x, y) = (far(|p| p.x), far(|p| p.y));
    assert!((x.0 - 1.0).abs() < 1e-6 && (x.1 - 5.432941).abs() < 1e-6, "{x:?}");
    assert!((y.0 - 1.4).abs() < 1e-6 && (y.1 - 2.6).abs() < 1e-6, "{y:?}");
    // treads of 0.32 m: 2R + T = 0.673 m
    let run = find(&t.m, Kind::Stair, s, Role::Run);
    assert!(compute(&t.m, &run, v2(16.0 * 0.32, 0.0)).is_err(), "refused under the cursor");
    sp.shape = StairShape::L { left: true, first: None };
    t.m.update_stair(s, &sp).unwrap();
    assert_eq!(shown(&t.m, Role::Move, v2(1.0, 2.0)).len(), 3, "two flights and the landing");
}

#[test]
fn stair_grips_stand_on_the_stair() {
    let mut t = base();
    let mut sp = StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0);
    sp.shape = StairShape::L { left: true, first: None };
    let s = t.m.add_stair(&sp).unwrap();
    let l = t.m.stair_layout(s).unwrap();
    let first = l.tread * l.flights[0].treads() as f64;
    let g = find(&t.m, Kind::Stair, s, Role::Run);
    assert!((g.pos - v2(first, 0.0)).len() < 1e-9, "run grip at the end of the first flight: {:?}", g.pos);
    apply(&mut t.m, &g, v2(l.flights[0].treads() as f64 * 0.28, 0.0)).unwrap();
    assert!((t.m.stair(s).unwrap().tread.unwrap() - 0.28).abs() < 1e-12);
    sp.shape = StairShape::Spiral { radius: 1.4, core: 0.1, turn: std::f64::consts::TAU };
    t.m.update_stair(s, &sp).unwrap();
    let roles = grips(&t.m, Kind::Stair, s).unwrap();
    assert!(roles.iter().all(|g| !matches!(g.role, Role::Run | Role::Width)), "a spiral has no flight to drag");
    for key in ["geom.width", "geom.tread", "geom.landing"] {
        let row = crate::geom_props::rows().into_iter().find(|r| r.kind == "stair" && r.key == key).unwrap();
        assert!((row.get)(&t.m, s).is_err(), "{key} of a spiral changes nothing");
    }
}

#[test]
fn grid_level_extents() {
    let mut t = base();
    let g =
        t.m.add_grid(&GridSpec::line("A", (0.0, -1.0), (0.0, 9.0)))
            .unwrap();
    drag(&mut t.m, Kind::Grid, g, Role::End(1), v2(0.0, 12.0));
    let s = t.m.grids().unwrap().remove(0);
    assert_eq!((s.spec.b, s.name.as_str()), ((0.0, 12.0), "A"));
    drag(&mut t.m, Kind::Level, t.top, Role::Elevation, v2(0.0, 3.3));
    assert_eq!(level(&t.m, t.top).unwrap(), ("L2".into(), 3.3));
}

#[test]
fn level_value_may_be_negative() {
    let mut t = base();
    let g = find(&t.m, Kind::Level, t.top, Role::Elevation);
    let d = TempDim { a: v2(0.0, 0.0), b: v2(0.0, 3.0), value: 3.0 };
    apply_value(&mut t.m, &g, &d, -1.0).unwrap();
    assert_eq!(level(&t.m, t.top).unwrap().1, -1.0);
    let w = find(&t.m, Kind::Level, t.lv, Role::End(1));
    assert!(apply_value(&mut t.m, &Grip { kind: Kind::Wall, ..w }, &d, -1.0).is_err());
}

#[test]
fn component_origin_rotation_and_shape_param() {
    let mut t = base();
    let fam =
        t.m.load_family(
            "family Box\ncategory generic\nhost none\nparam Width length instance 1000mm\n\
             param Depth length instance 600mm\nparam Height length type 900mm\n\
             extrude Body rect(0, 0, Width, Depth) z(0, Height)\n",
        )
        .unwrap();
    let ct = t.m.add_comp_type(fam, "T", &[]).unwrap();
    let c =
        t.m.add_component(&CompSpec::at(t.lv, ct, 1.0, 1.0))
            .unwrap();
    let w = find(&t.m, Kind::Comp, c, Role::Param("Width".into(), 0));
    assert!((w.pos - v2(2.0, 1.0)).len() < 1e-9, "width handle at +x");
    apply(&mut t.m, &w, v2(2.5, 1.3)).unwrap();
    let s = t.m.component(c).unwrap();
    assert!(s
        .values
        .iter()
        .any(|v| v.0 == "Width" && v.1 == ParamValue::Num(1.5)));
    drag(&mut t.m, Kind::Comp, c, Role::Move, v2(4.0, 0.0));
    drag(&mut t.m, Kind::Comp, c, Role::Rotate, v2(4.0, 1.0));
    let s = t.m.component(c).unwrap();
    assert_eq!((s.at.0, s.at.1), (4.0, 0.0));
    assert!((s.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
}

#[test]
fn mep_run_vertex() {
    let mut t = base();
    let sys = t.m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let r =
        t.m.add_mep_run(
            &RunSpec::pipe(
                sys,
                t.lv,
                PipeMaterial::Copper,
                15,
                vec![(0.0, 0.0, 1.0), (2.0, 0.0, 1.0), (2.0, 2.0, 1.0)],
            )
            .unwrap(),
        )
        .unwrap();
    drag(&mut t.m, Kind::Mep, r, Role::Vertex(1), v2(3.0, 0.0));
    let p = t.m.mep_run(r).unwrap().points;
    assert_eq!(p[1], (3.0, 0.0, 1.0));
}

#[test]
fn eq_chain_kept_by_wall_grip_and_conflict_reported() {
    let mut t = base();
    let ws: Vec<i64> = [0.0, 3.0, 6.0]
        .iter()
        .map(|&x| wall(&mut t, (x, 0.0), (x, 5.0)))
        .collect();
    t.m.add_constraint(&ConstraintSpec {
        kind: ConstraintKind::Equal,
        walls: ws.clone(),
        value: None,
    })
    .unwrap();
    // drag the end wall's end down: it rotates, the chain stays equal and parallel
    drag(&mut t.m, Kind::Wall, ws[2], Role::End(0), v2(9.0, 0.0));
    drag(&mut t.m, Kind::Wall, ws[2], Role::End(1), v2(9.0, 5.0));
    let x: Vec<f64> = ws
        .iter()
        .map(|&w| wall_axis(&t.m, w).unwrap().0.x)
        .collect();
    assert!(((x[1] - x[0]) - (x[2] - x[1])).abs() < 1e-6, "{x:?}");
    // a length lock plus a grip stretch gives a conflict with clear text, the model is unchanged
    t.m.add_constraint(&ConstraintSpec {
        kind: ConstraintKind::LockLength,
        walls: vec![ws[0]],
        value: None,
    })
    .unwrap();
    let before = wall_axis(&t.m, ws[0]).unwrap();
    let g = find(&t.m, Kind::Wall, ws[0], Role::End(1));
    let e = apply(&mut t.m, &g, g.pos + v2(0.0, 2.0)).unwrap_err();
    assert!(e.to_string().contains("lock_len #"), "{e}");
    assert_eq!(wall_axis(&t.m, ws[0]).unwrap(), before);
}

#[test]
fn preview_matches_write() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    let v = wall(&mut t, (0.0, 2.0), (3.0, 2.0));
    let g = find(&t.m, Kind::Wall, v, Role::End(1));
    let c = compute(&t.m, &g, v2(4.0, 2.0)).unwrap();
    assert_eq!(outline(&c), vec![vec![v2(0.0, 2.0), v2(4.0, 2.0)]]);
    let _ = w;
}

fn rejects(m: &mut Model, k: Kind, id: i64, role: Role, to: V2) -> Error {
    let g = find(m, k, id, role);
    assert!(compute(m, &g, to).is_err(), "preview rejects too");
    apply(m, &g, to).unwrap_err()
}

#[test]
fn degenerate_edits_rejected_without_write() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    let e = rejects(&mut t.m, Kind::Wall, w, Role::End(1), v2(0.0, 0.0));
    assert!(matches!(e, Error::Degenerate(_)), "{e}");
    assert_eq!(wall_axis(&t.m, w).unwrap(), (v2(0.0, 0.0), v2(4.0, 0.0)));
    let g =
        t.m.add_grid(&GridSpec::line("A", (0.0, -1.0), (0.0, 9.0)))
            .unwrap();
    rejects(&mut t.m, Kind::Grid, g, Role::End(1), v2(0.0, -1.0));
    let s =
        t.m.add_slab(&SlabSpec {
            level: t.lv,
            slab_type: t.st,
            offset: 0.0,
            outer: SQ.to_vec(),
            holes: vec![],
        })
        .unwrap();
    // a bowtie and a zero-length edge
    let e = rejects(&mut t.m, Kind::Slab, s, Role::Vertex(2), v2(-1.0, 1.0));
    assert!(e.to_string().contains("self-intersects"), "{e}");
    let e = rejects(&mut t.m, Kind::Slab, s, Role::Vertex(2), v2(4.0, 0.0));
    assert!(e.to_string().contains("zero"), "{e}");
    assert_eq!(t.m.slab_rings(s).unwrap()[0], SQ.to_vec());
}

#[test]
fn railing_vertex_onto_neighbour_merges() {
    let mut t = base();
    let r =
        t.m.add_railing(&RailingSpec::new(
            t.lv,
            RailingHost::Path(vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0), (3.0, 3.0, 0.0)]),
        ))
        .unwrap();
    drag(&mut t.m, Kind::Railing, r, Role::Vertex(2), v2(3.0, 0.0));
    assert_eq!(
        t.m.railing_path(r).unwrap(),
        vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0)]
    );
}

#[test]
fn flip_keeps_openings_in_place_and_lock_dist_holds() {
    let mut t = base();
    let a = wall(&mut t, (0.0, 0.0), (10.0, 0.0));
    let c = wall(&mut t, (0.0, 3.0), (10.0, 3.0));
    t.m.add_constraint(&ConstraintSpec {
        kind: ConstraintKind::LockDist,
        walls: vec![a, c],
        value: None,
    })
    .unwrap();
    let o =
        t.m.add_opening(
            a,
            &ddc_model::OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
    drag(&mut t.m, Kind::Wall, a, Role::Flip, v2(0.0, 0.0));
    assert_eq!(wall_axis(&t.m, a).unwrap(), (v2(10.0, 0.0), v2(0.0, 0.0)));
    let along: f64 =
        t.m.sql()
            .query_row("SELECT along FROM opening WHERE id=?1", [o], |r| r.get(0))
            .unwrap();
    assert!((along - 8.1).abs() < 1e-12, "{along}");
    assert_eq!(wall_axis(&t.m, c).unwrap(), (v2(0.0, 3.0), v2(10.0, 3.0)));
    t.m.undo().unwrap();
    assert_eq!(wall_axis(&t.m, a).unwrap(), (v2(0.0, 0.0), v2(10.0, 0.0)));
}

fn find_in(m: &Model, k: Kind, id: i64, role: Role, view: &str) -> Grip {
    grips_in(m, k, id, view)
        .unwrap()
        .into_iter()
        .find(|g| g.role == role)
        .unwrap_or_else(|| panic!("{k:?} {role:?} in {view}"))
}

fn drag_in(m: &mut Model, id: i64, role: Role, to: V2, view: &str) {
    let g = find_in(m, Kind::Grid, id, role, view);
    apply(m, &g, to).unwrap();
}

fn near2(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

fn beam_spec(t: &M, mt: i64) -> BeamSpec {
    BeamSpec {
        top_level: None,
        level: t.top,
        member_type: mt,
        a: (0.0, 0.0, 0.0),
        b: (4.0, 0.0, 0.0),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Center,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::default(),
        join_end: BeamJoin::default(),
    }
}

#[test]
fn arc_wall_bulge_grip_through_point_and_back_to_straight() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    assert!(grips(&t.m, Kind::Wall, w)
        .unwrap()
        .iter()
        .all(|g| g.role != Role::Bulge));
    t.m.set_wall_bulge(w, -0.25).unwrap();
    // point (2, -1) right of the chord: a counterclockwise arc, bulge = sagitta / half-chord = 0.5
    drag(&mut t.m, Kind::Wall, w, Role::Bulge, v2(2.0, -1.0));
    assert!((t.m.wall_bulge(w).unwrap() - 0.5).abs() < 1e-12);
    let g = find(&t.m, Kind::Wall, w, Role::Bulge);
    assert!(
        (g.pos - v2(2.0, -1.0)).len() < 1e-9,
        "grip on the arc midpoint"
    );
    assert_eq!(wall_axis(&t.m, w).unwrap(), (v2(0.0, 0.0), v2(4.0, 0.0)));
    drag(&mut t.m, Kind::Wall, w, Role::Bulge, v2(2.0, 0.0));
    assert_eq!(t.m.wall_bulge(w).unwrap(), 0.0);
    t.m.undo().unwrap();
    assert!((t.m.wall_bulge(w).unwrap() - 0.5).abs() < 1e-12);
}

#[test]
fn beam_rotate_about_middle_and_end_elevations() {
    let mut t = base();
    let mt = t.m.add_catalog_member_type("R 400x400").unwrap();
    let b = t.m.add_beam(&beam_spec(&t, mt)).unwrap();
    let r = find(&t.m, Kind::Beam, b, Role::Rotate);
    assert!((r.pos - v2(2.0, ARM)).len() < 1e-12);
    // the rotation grip goes left of the midpoint: +90 degrees
    drag(&mut t.m, Kind::Beam, b, Role::Rotate, v2(1.0, 0.0));
    let s = t.m.beam(b).unwrap();
    assert!(
        (s.a.0 - 2.0).abs() < 1e-12 && (s.a.1 + 2.0).abs() < 1e-12,
        "{s:?}"
    );
    assert!(
        (s.b.0 - 2.0).abs() < 1e-12 && (s.b.1 - 2.0).abs() < 1e-12,
        "{s:?}"
    );
    // the axis now points up: normal (-1, 0); the z grip of end 1 is left of the end by ZOFF
    let z = find(&t.m, Kind::Beam, b, Role::Z(1));
    assert!((z.pos - v2(2.0 - ZOFF, 2.0)).len() < 1e-12);
    apply(&mut t.m, &z, z.pos + v2(-0.3, 0.05)).unwrap();
    let s = t.m.beam(b).unwrap();
    assert!((s.b.2 - 0.3).abs() < 1e-12 && s.a.2 == 0.0, "{s:?}");
    let z = find(&t.m, Kind::Beam, b, Role::Z(1));
    let d = dims(&t.m, &z, z.pos).unwrap();
    assert!((d[0].value - 0.3).abs() < 1e-12, "primary dim is z");
    apply_value(&mut t.m, &z, &d[0], 1.25).unwrap();
    assert!((t.m.beam(b).unwrap().b.2 - 1.25).abs() < 1e-12);
    t.m.undo().unwrap();
    assert!((t.m.beam(b).unwrap().b.2 - 0.3).abs() < 1e-12);
}

#[test]
fn stair_width_edge_and_landing_handles() {
    let mut t = base();
    let s =
        t.m.add_stair(&StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0))
            .unwrap();
    // straight: no landing grip; the right edge (-y) moves by 0.3, the left edge stays
    assert!(grips(&t.m, Kind::Stair, s)
        .unwrap()
        .iter()
        .all(|g| g.role != Role::Landing));
    let g = find(&t.m, Kind::Stair, s, Role::Width);
    apply(&mut t.m, &g, g.pos + v2(0.2, -0.3)).unwrap();
    let sp = t.m.stair(s).unwrap();
    assert!(
        (sp.width - 1.5).abs() < 1e-12 && near2(sp.origin, (0.0, -0.15)),
        "{sp:?}"
    );
    let g = find(&t.m, Kind::Stair, s, Role::Width);
    let d = dims(&t.m, &g, g.pos).unwrap();
    assert!((d[0].value - 1.5).abs() < 1e-12, "primary dim is width");
    apply_value(&mut t.m, &g, &d[0], 1.0).unwrap();
    let sp = t.m.stair(s).unwrap();
    assert!((sp.width - 1.0).abs() < 1e-12);
    assert!(
        (sp.origin.1 + sp.width / 2.0 - 0.6).abs() < 1e-12,
        "left edge fixed"
    );
    t.m.undo().unwrap();
    assert!((t.m.stair(s).unwrap().width - 1.5).abs() < 1e-12);
    // L: the landing after 4 risers
    let mut sp = t.m.stair(s).unwrap();
    sp.shape = StairShape::L {
        left: false,
        first: None,
    };
    t.m.update_stair(s, &sp).unwrap();
    let tr = t.m.stair_layout(s).unwrap().tread;
    let o = v2(sp.origin.0, sp.origin.1);
    drag(
        &mut t.m,
        Kind::Stair,
        s,
        Role::Landing,
        o + v2(tr * 3.0 + sp.width / 2.0 + 0.04, 0.3),
    );
    assert_eq!(
        t.m.stair(s).unwrap().shape,
        StairShape::L {
            left: false,
            first: Some(4)
        }
    );
    assert_eq!(t.m.stair_layout(s).unwrap().flights[0].risers, 4);
    // U: landing depth is up to the far edge
    let mut sp = t.m.stair(s).unwrap();
    sp.shape = StairShape::U {
        left: false,
        first: Some(6),
        gap: 0.1,
    };
    t.m.update_stair(s, &sp).unwrap();
    let l1 = tr * 5.0;
    drag(
        &mut t.m,
        Kind::Stair,
        s,
        Role::LandingDepth,
        o + v2(l1 + 1.6, 0.0),
    );
    assert!((t.m.stair(s).unwrap().landing - 1.6).abs() < 1e-12);
    let e = rejects(
        &mut t.m,
        Kind::Stair,
        s,
        Role::LandingDepth,
        o + v2(l1 + 0.1, 0.0),
    );
    assert!(e.to_string().contains("landing"), "{e}");
}

#[test]
fn stair_railing_grip_moves_its_stair_edge() {
    let mut t = base();
    let s =
        t.m.add_stair(&StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0))
            .unwrap();
    let rs =
        t.m.add_stair_railings(s, &RailingSpec::new(t.lv, RailingHost::Path(vec![])))
            .unwrap();
    for (k, &r) in rs.iter().enumerate() {
        let g = find(&t.m, Kind::Railing, r, Role::Width);
        let side = if g.pos.y > 0.0 { 1.0 } else { -1.0 };
        let sp0 = t.m.stair(s).unwrap();
        // outward by 0.2: width +0.2, the opposite edge stays
        apply(&mut t.m, &g, g.pos + v2(0.1, side * 0.2)).unwrap();
        let sp = t.m.stair(s).unwrap();
        assert!((sp.width - sp0.width - 0.2).abs() < 1e-12, "railing {k}");
        let far = |x: &StairSpec| x.origin.1 - side * x.width / 2.0;
        assert!((far(&sp) - far(&sp0)).abs() < 1e-12, "railing {k}");
        let moved = find(&t.m, Kind::Railing, r, Role::Width);
        assert!(
            (moved.pos.y - g.pos.y - side * 0.2).abs() < 1e-9,
            "railing follows"
        );
    }
    t.m.undo().unwrap();
    assert!(
        (t.m.stair(s).unwrap().width - 1.4).abs() < 1e-12,
        "one undo per grip"
    );
}

/// Climbing along x, 1.2 m wide: the edges of the first flight lie at y = 0.6 (left) and -0.6.
/// 0.15 m of the cursor is 0.15 m of the handle and of the width, the other edge stays.
#[test]
fn a_railing_handle_goes_with_the_cursor_on_every_stair() {
    let of = |l: bool, u: bool| match u {
        true => StairShape::U { left: l, first: None, gap: 0.2 },
        false => StairShape::L { left: l, first: None },
    };
    for shape in [StairShape::Straight, of(true, false), of(false, false), of(true, true), of(false, true)] {
        let mut t = base();
        let mut sp = StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0);
        sp.shape = shape;
        let s = t.m.add_stair(&sp).unwrap();
        let rs = t.m.add_stair_railings(s, &RailingSpec::new(t.lv, RailingHost::Path(vec![]))).unwrap();
        assert_eq!(rs.len(), 2);
        for r in rs {
            let g = find(&t.m, Kind::Railing, r, Role::Width);
            let out = g.pos.y.signum();
            assert!((g.pos.y - out * 0.6).abs() < 1e-9, "{shape:?}: {:?}", g.pos);
            apply(&mut t.m, &g, g.pos + v2(0.05, out * 0.15)).unwrap();
            let (now, w) = (find(&t.m, Kind::Railing, r, Role::Width).pos, t.m.stair(s).unwrap());
            assert!((now - g.pos - v2(0.0, out * 0.15)).len() < 1e-9, "{shape:?}: {now:?}");
            assert!((w.width - 1.35).abs() < 1e-9 && (w.origin.1 - out * 0.075).abs() < 1e-9, "{shape:?}: {w:?}");
            t.m.undo().unwrap();
        }
    }
}

/// Over the line y = 5 a height y becomes 10 - y: the flight lies at 10 +- 0.6 m, the right edge at 9.4.
/// Handles stand where the stair is and go one to one, on the stair turned over and on its copy.
#[test]
fn the_handles_of_a_mirrored_stair_go_with_the_cursor() {
    for (left, u, copy) in [(true, false, false), (false, true, false), (true, true, true), (false, false, true)] {
        let mut t = base();
        let mut sp = StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0);
        sp.shape = if u { StairShape::U { left, first: None, gap: 0.2 } } else { StairShape::L { left, first: None } };
        let s = t.m.add_stair(&sp).unwrap();
        t.m.add_stair_railings(s, &RailingSpec::new(t.lv, RailingHost::Path(vec![]))).unwrap();
        let roles = [Role::Move, Role::Rotate, Role::Run, Role::Landing];
        let was = roles.clone().map(|r| find(&t.m, Kind::Stair, s, r).pos);
        let made = t.m.mirror_elements(&[ddc_model::Target::Stair(s)], (0.0, 5.0), (1.0, 5.0), copy).unwrap();
        let n = match (copy, made.first()) {
            (true, Some(ddc_model::Target::Stair(n))) => *n,
            _ => s,
        };
        assert_eq!(n != s, copy);
        for (role, p) in roles.into_iter().zip(was) {
            let q = find(&t.m, Kind::Stair, n, role).pos;
            assert!((q - v2(p.x, 10.0 - p.y)).len() < 1e-9, "{q:?} for {p:?}");
        }
        let turn = match t.m.stair(n).unwrap().shape {
            StairShape::L { left, .. } | StairShape::U { left, .. } => left,
            other => panic!("{other:?}"),
        };
        assert_eq!(turn, !left);
        let g = find(&t.m, Kind::Stair, n, Role::Width);
        assert!((g.pos.y - 9.4).abs() < 1e-9, "{:?}", g.pos);
        apply(&mut t.m, &g, g.pos - v2(0.0, 0.2)).unwrap();
        let w = t.m.stair(n).unwrap();
        assert!((w.width - 1.4).abs() < 1e-9 && (w.origin.1 - 9.9).abs() < 1e-9, "{w:?}");
        t.m.undo().unwrap();
        let rails: Vec<i64> = {
            let mut q = t.m.sql().prepare("SELECT id FROM railing WHERE stair=?1 ORDER BY id").unwrap();
            let ids = q.query_map([n], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            ids
        };
        let mut sides = vec![];
        for r in rails {
            let g = find(&t.m, Kind::Railing, r, Role::Width);
            let out = (g.pos.y - 10.0).signum();
            assert!((g.pos.y - 10.0 - out * 0.6).abs() < 1e-9, "{:?}", g.pos);
            apply(&mut t.m, &g, g.pos + v2(0.0, out * 0.15)).unwrap();
            let now = find(&t.m, Kind::Railing, r, Role::Width).pos;
            assert!((now - g.pos - v2(0.0, out * 0.15)).len() < 1e-9, "{now:?}");
            assert!((t.m.stair(n).unwrap().width - 1.35).abs() < 1e-9);
            t.m.undo().unwrap();
            sides.push(out);
        }
        sides.sort_by(f64::total_cmp);
        assert_eq!(sides, [-1.0, 1.0]);
    }
}

/// The handle of a stair in a group says that it is not changed alone; in the edit of the group it works.
#[test]
fn a_handle_of_a_stair_in_a_group_changes_it_only_in_the_edit_of_the_group() {
    let mut t = base();
    let s = t.m.add_stair(&StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0)).unwrap();
    let w = wall(&mut t, (0.0, 4.0), (5.0, 4.0));
    let (_, inst) = t.m.group_create("Stairwell", &[("stair", s), ("wall", w)]).unwrap();
    t.m.guard_groups(true);
    let was = t.m.stair(s).unwrap();
    let g = find(&t.m, Kind::Stair, s, Role::Width);
    let to = g.pos - v2(0.0, 0.2);
    let why = apply(&mut t.m, &g, to).unwrap_err().to_string();
    assert!(why.contains(ddc_model::GROUP_MEMBER_MSG), "{why}");
    assert_eq!(t.m.stair(s).unwrap(), was);
    t.m.edit_group(Some(inst));
    apply(&mut t.m, &g, to).unwrap();
    assert!((t.m.stair(s).unwrap().width - 1.4).abs() < 1e-9);
}

/// 17 treads of 0.30 m: 2R + T is 0.641 m over 2.9 m and 0.66 m over 3.06 m. The stand-in has treads of
/// 0.63 - 2 x 0.18 = 0.27 m, 16 of them are 4.32 m; dragged to 4.48 m they are 0.28 and the sum 0.64.
#[test]
fn a_stair_that_cannot_be_built_is_dragged_back_into_shape() {
    let mut t = base();
    t.m.update_level(t.top, "L2", 2.9).unwrap();
    let s = t.m.add_stair(&StairSpec { tread: Some(0.3), ..StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0) }).unwrap();
    t.m.update_level(t.top, "L2", 3.06).unwrap();
    assert!(t.m.stair_problem(s).unwrap().is_some());
    let run = find(&t.m, Kind::Stair, s, Role::Run);
    assert!((run.pos - v2(4.32, 0.0)).len() < 1e-9, "{:?}", run.pos);
    // moved, turned and widened it is as broken as before, and the reason can still be read
    drag(&mut t.m, Kind::Stair, s, Role::Move, v2(1.0, 2.0));
    drag(&mut t.m, Kind::Stair, s, Role::Rotate, v2(1.0, 0.0));
    let wider = find(&t.m, Kind::Stair, s, Role::Width).pos + v2(0.2, 0.0);
    drag(&mut t.m, Kind::Stair, s, Role::Width, wider);
    let now = t.m.stair(s).unwrap();
    assert!((now.width - 1.4).abs() < 1e-9 && (now.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9 && now.tread == Some(0.3), "{now:?}");
    assert!(t.m.stair_problem(s).unwrap().unwrap().contains("0.660"));
    let run = find(&t.m, Kind::Stair, s, Role::Run);
    let at = v2(now.origin.0, now.origin.1);
    let why = compute(&t.m, &run, at + v2(0.0, 16.0 * 0.31)).unwrap_err().to_string();
    assert!(why.contains("0.670"), "still said under the cursor: {why}");
    let shown = preview_of(&t.m, &compute(&t.m, &find(&t.m, Kind::Stair, s, Role::Move), at).unwrap());
    let y = shown[0].iter().map(|p| p.y).fold(f64::MIN, f64::max);
    assert!((y - at.y - 4.32).abs() < 1e-6, "{y}");
    apply(&mut t.m, &run, at + v2(0.0, 4.48)).unwrap();
    assert_eq!(t.m.stair_problem(s).unwrap(), None);
    assert!((t.m.stair(s).unwrap().tread.unwrap() - 0.28).abs() < 1e-9);
    t.m.undo().unwrap();
    assert!(t.m.stair_problem(s).unwrap().is_some());
}

/// 14 of 17 risers before the landing; over 2.7 m there are 15 and one is left. The stand-in has 16 of
/// 0.16875 m, treads of 0.2925 m and its handle at 13 x 0.2925 + 0.6 = 4.4025 m; two treads back is 12.
#[test]
fn a_landing_is_dragged_back_to_where_two_risers_are_left() {
    let mut t = base();
    let mut sp = StairSpec::straight(t.lv, t.top, (0.0, 0.0), 0.0);
    sp.shape = StairShape::L { left: true, first: Some(14) };
    let s = t.m.add_stair(&sp).unwrap();
    t.m.update_level(t.top, "L2", 2.7).unwrap();
    assert!(t.m.stair_problem(s).unwrap().is_some());
    let g = find(&t.m, Kind::Stair, s, Role::Landing);
    assert!((g.pos - v2(4.4025, 0.0)).len() < 1e-9, "{:?}", g.pos);
    apply(&mut t.m, &g, g.pos - v2(0.585, 0.0)).unwrap();
    let n: Vec<usize> = t.m.stair_layout(s).unwrap().flights.iter().map(|f| f.risers).collect();
    assert_eq!(n, [12, 3]);
}

#[test]
fn hosted_component_flips_hand_and_facing() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    let f = t.m.load_library_family("Washbasin").unwrap();
    let ct = t.m.comp_type_id(f, "500").unwrap().unwrap();
    let mut cs = CompSpec::at(t.lv, ct, 1.0, 0.1);
    cs.host = CompHost::Wall(w);
    let c = t.m.add_component(&cs).unwrap();
    // a wall family cannot stand free: the unhosted one is a table
    let tf = t.m.load_library_family("Table").unwrap();
    let tt = t.m.comp_type_id(tf, "1600x800").unwrap().unwrap();
    let free =
        t.m.add_component(&CompSpec::at(t.lv, tt, 5.0, 5.0))
            .unwrap();
    assert!(grips(&t.m, Kind::Comp, free)
        .unwrap()
        .iter()
        .all(|g| !matches!(g.role, Role::FlipHand | Role::FlipFacing)));
    let g = find(&t.m, Kind::Comp, c, Role::FlipHand);
    assert!(is_click(&g.role));
    apply(&mut t.m, &g, g.pos).unwrap();
    let s = t.m.component(c).unwrap();
    assert!(s.mirror && s.rotation == 0.0 && s.at == cs.at);
    let g = find(&t.m, Kind::Comp, c, Role::FlipFacing);
    apply(&mut t.m, &g, g.pos).unwrap();
    let s = t.m.component(c).unwrap();
    assert!(!s.mirror && (s.rotation.abs() - std::f64::consts::PI).abs() < 1e-12);
    assert_eq!(s.at, cs.at, "stays at its place on the wall");
    t.m.undo().unwrap();
    t.m.undo().unwrap();
    let s = t.m.component(c).unwrap();
    assert!(!s.mirror && s.rotation == 0.0);
}

#[test]
fn mep_insert_on_segment_and_delete_vertex() {
    let mut t = base();
    let sys = t.m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pts = vec![(0.0, 0.0, 1.0), (2.0, 0.0, 1.4), (2.0, 2.0, 1.4)];
    let r =
        t.m.add_mep_run(&RunSpec::pipe(sys, t.lv, PipeMaterial::Copper, 15, pts.clone()).unwrap())
            .unwrap();
    let pts = t.m.mep_run(r).unwrap().points;
    let g = find(&t.m, Kind::Mep, r, Role::Insert(0));
    assert!((g.pos - v2(1.0, 0.0)).len() < 1e-12);
    apply(&mut t.m, &g, v2(1.0, -0.5)).unwrap();
    let p = t.m.mep_run(r).unwrap().points;
    assert_eq!(p.len(), 4);
    assert!(near2((p[1].0, p[1].1), (1.0, -0.5)), "{p:?}");
    assert!(
        (p[1].2 - (pts[0].2 + pts[1].2) / 2.0).abs() < 1e-12,
        "{p:?}"
    );
    delete_vertex(&mut t.m, Kind::Mep, r, 1).unwrap();
    assert_eq!(t.m.mep_run(r).unwrap().points, pts);
    t.m.undo().unwrap();
    assert_eq!(t.m.mep_run(r).unwrap().points.len(), 4);
    delete_vertex(&mut t.m, Kind::Mep, r, 1).unwrap();
    delete_vertex(&mut t.m, Kind::Mep, r, 2).unwrap();
    let e = delete_vertex(&mut t.m, Kind::Mep, r, 0).unwrap_err();
    assert!(matches!(e, Error::Degenerate(_)), "{e}");
    assert_eq!(t.m.mep_run(r).unwrap().points.len(), 2);
}

#[test]
fn slab_hole_vertex_and_edge_grips() {
    // the refusal text is checked in English
    crate::lang_on_this_thread(false);
    let mut t = base();
    // holes are stored clockwise; this one starts with the bottom edge
    let hole = vec![(2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (2.0, 2.0)];
    let s =
        t.m.add_slab(&SlabSpec {
            level: t.lv,
            slab_type: t.st,
            offset: 0.0,
            outer: SQ.to_vec(),
            holes: vec![hole],
        })
        .unwrap();
    drag(
        &mut t.m,
        Kind::Slab,
        s,
        Role::HoleVertex(0, 3),
        v2(2.5, 2.2),
    );
    let r = t.m.slab_rings(s).unwrap();
    assert_eq!(r[0], SQ.to_vec(), "outer untouched");
    assert_eq!(r[1][3], (2.5, 2.2));
    let g = find(&t.m, Kind::Slab, s, Role::HoleEdge(0, 0));
    apply(&mut t.m, &g, g.pos + v2(0.4, -0.3)).unwrap();
    let r = &t.m.slab_rings(s).unwrap()[1];
    assert!(near2(r[0], (2.0, 0.7)) && near2(r[1], (1.0, 0.7)), "{r:?}");
    // a hole turned inside out is refused with nothing written
    let e = rejects(
        &mut t.m,
        Kind::Slab,
        s,
        Role::HoleVertex(0, 0),
        v2(2.5, 2.5),
    );
    // the hole check runs first and names its reason through the localized ring refusal
    let Error::Degenerate(m) = &e else { panic!("{e}") };
    assert!(is_ring_refusal(m), "{e}");
}

#[test]
fn grid_bubbles_and_per_view_2d_extents() {
    let mut t = base();
    let g =
        t.m.add_grid(&GridSpec::line("A", (0.0, -1.0), (0.0, 9.0)))
            .unwrap();
    // model: the end mark is switched off by a click, one undo
    let b = find(&t.m, Kind::Grid, g, Role::Bubble(1));
    apply(&mut t.m, &b, b.pos).unwrap();
    let s = t.m.grids().unwrap().remove(0).spec;
    assert!(s.bubble_start && !s.bubble_end);
    t.m.undo().unwrap();
    assert!(t.m.grids().unwrap()[0].spec.bubble_end);
    // the end is dragged sideways: it slides along the axis line, the direction is unchanged
    drag(&mut t.m, Kind::Grid, g, Role::End(1), v2(0.4, 7.0));
    let s = t.m.grids().unwrap().remove(0).spec;
    assert!(near2(s.a, (0.0, -1.0)) && near2(s.b, (0.0, 7.0)), "{s:?}");
    t.m.undo().unwrap();
    // view: 2D bounds, the model is unchanged
    let v = format!("plan:{}", t.lv);
    assert!(grips(&t.m, Kind::Grid, g)
        .unwrap()
        .iter()
        .all(|x| !matches!(x.role, Role::Mode(_))));
    let m0 = find_in(&t.m, Kind::Grid, g, Role::Mode(0), &v);
    apply(&mut t.m, &m0, m0.pos).unwrap();
    drag_in(&mut t.m, g, Role::End(1), v2(0.0, 6.0), &v);
    let b0 = find_in(&t.m, Kind::Grid, g, Role::Bubble(0), &v);
    apply(&mut t.m, &b0, b0.pos).unwrap();
    let e = t.m.datum_extent(&v, DatumKind::Grid, g).unwrap().unwrap();
    assert_eq!(
        (e.a, e.b, e.bubbles),
        ((0.0, -1.0), (0.0, 6.0), (false, true))
    );
    let s = t.m.grids().unwrap().remove(0).spec;
    assert_eq!((s.b, s.bubble_start), ((0.0, 9.0), true), "model untouched");
    let other = format!("plan:{}", t.top);
    assert_eq!(
        find_in(&t.m, Kind::Grid, g, Role::End(1), &other).pos,
        v2(0.0, 9.0)
    );
    // back to 3D: the view record is removed; undo restores it
    let m1 = find_in(&t.m, Kind::Grid, g, Role::Mode(1), &v);
    apply(&mut t.m, &m1, m1.pos).unwrap();
    assert_eq!(t.m.datum_extent(&v, DatumKind::Grid, g).unwrap(), None);
    assert_eq!(
        find_in(&t.m, Kind::Grid, g, Role::End(1), &v).pos,
        v2(0.0, 9.0)
    );
    t.m.undo().unwrap();
    assert_eq!(t.m.datum_extent(&v, DatumKind::Grid, g).unwrap(), Some(e));
}

#[test]
fn level_extents_3d_and_2d_and_wall_top_follows_level_grip() {
    let mut t = base();
    let v = "section:1";
    let g = find_in(&t.m, Kind::Level, t.top, Role::End(1), v);
    assert_eq!(g.pos, v2(ddc_model::LEVEL_DEFAULT.1, 3.0));
    apply(&mut t.m, &g, v2(12.0, 3.7)).unwrap();
    let e =
        t.m.datum_extent(MODEL_VIEW, DatumKind::Level, t.top)
            .unwrap()
            .unwrap();
    assert_eq!((e.a.0, e.b.0), (0.0, 12.0), "3D extent");
    assert_eq!(level(&t.m, t.top).unwrap().1, 3.0, "elevation unchanged");
    let m0 = find_in(&t.m, Kind::Level, t.top, Role::Mode(0), v);
    apply(&mut t.m, &m0, m0.pos).unwrap();
    let g = find_in(&t.m, Kind::Level, t.top, Role::End(0), v);
    apply(&mut t.m, &g, v2(-3.0, 3.0)).unwrap();
    let own =
        t.m.datum_extent(v, DatumKind::Level, t.top)
            .unwrap()
            .unwrap();
    assert_eq!((own.a.0, own.b.0), (-3.0, 12.0));
    let model =
        t.m.datum_extent(MODEL_VIEW, DatumKind::Level, t.top)
            .unwrap()
            .unwrap();
    assert_eq!(model.a.0, 0.0, "3D extent untouched by 2D edit");
    // the wall top is attached to a level: the level elevation grip drives the wall height, one undo
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    t.m.add_constraint(&ConstraintSpec {
        kind: ConstraintKind::TopToLevel,
        walls: vec![w, t.top],
        value: None,
    })
    .unwrap();
    let h = |m: &Model| -> f64 {
        m.sql()
            .query_row("SELECT height FROM wall WHERE id=?1", [w], |r| r.get(0))
            .unwrap()
    };
    drag(&mut t.m, Kind::Level, t.top, Role::Elevation, v2(0.0, 3.3));
    assert_eq!((level(&t.m, t.top).unwrap().1, h(&t.m)), (3.3, 3.3));
    t.m.undo().unwrap();
    assert_eq!((level(&t.m, t.top).unwrap().1, h(&t.m)), (3.0, 3.0));
}

#[test]
fn barrel_end_grips_stretch_profile_and_keep_arcs() {
    let mut t = base();
    let r =
        t.m.add_barrel_roof(t.lv, t.st, 3.0, (0.0, 0.0), (6.0, 0.0), 1.5, 4.0)
            .unwrap();
    let arcs = t.m.roof_ext(r).unwrap().unwrap().0;
    drag(&mut t.m, Kind::Roof, r, Role::End(1), v2(9.0, 0.0));
    let RoofKind::Extrusion { b, profile, .. } = t.m.roof(r).unwrap().kind else {
        panic!()
    };
    assert_eq!(b, (9.0, 0.0));
    assert_eq!(profile.len(), 2, "no profile points added");
    assert!(
        (profile[1].0 - 9.0).abs() < 1e-12,
        "profile follows the span: {profile:?}"
    );
    assert_eq!(
        t.m.roof_ext(r).unwrap().unwrap().0,
        arcs,
        "arc stays on its segment"
    );
    drag(&mut t.m, Kind::Roof, r, Role::End(0), v2(3.0, 0.0));
    let RoofKind::Extrusion { profile, .. } = t.m.roof(r).unwrap().kind else {
        panic!()
    };
    assert!((profile[1].0 - 6.0).abs() < 1e-12);
    // a vault over the whole new span: the crown at the middle rises bulge·span/2 above the eaves
    let g = t.m.roof_geometry(r).unwrap();
    let mid = g.top_at(v2(6.0, 1.0)).unwrap();
    let edge = g.top_at(v2(3.05, 1.0)).unwrap();
    assert!(mid - edge > 1.2, "vault spans 3..9: {mid} {edge}");
}

#[test]
fn imported_mesh_moves_by_its_centre_grip_in_one_undo_step() {
    let mut t = base();
    let pts: [[f64; 3]; 4] = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 4.0, 0.0], [0.0, 4.0, 1.0]];
    let pb: Vec<u8> = pts.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let ib: Vec<u8> = [0u32, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let lv = t.lv;
    let id =
        t.m.batch_walls("wall_grips_test_mesh", |db| {
            db.execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'Furniture','Box',?2,?3)",
                (lv, pb, ib),
            )?;
            Ok(db.last_insert_rowid())
        })
        .unwrap();
    let g = find(&t.m, Kind::Mesh, id, Role::Move);
    assert_eq!(g.pos, v2(1.0, 2.0));
    let x0 = |m: &Model| m.imported_mesh(id).unwrap().mesh.positions[0];
    let before = x0(&t.m);
    apply(&mut t.m, &g, v2(4.0, 2.5)).unwrap();
    let after = x0(&t.m);
    assert!((after.x - before.x - 3.0).abs() < 1e-9 && (after.y - before.y - 0.5).abs() < 1e-9);
    assert_eq!(after.z, before.z, "plan drag keeps the height");
    t.m.undo().unwrap();
    assert_eq!(x0(&t.m), before);
    assert!(grips(&t.m, Kind::Mesh, id + 99).is_err());
}

#[test]
fn shaft_vertex_and_edge_grips_one_undo_each() {
    let mut t = base();
    let s = t
        .m
        .add_shaft(&ShaftSpec {
            level: t.lv,
            top_level: t.top,
            base_offset: 0.0,
            top_offset: 0.0,
            ring: SQ.to_vec(),
        })
        .unwrap();
    // four vertices, four edges and the move grip
    assert_eq!(grips(&t.m, Kind::Shaft, s).unwrap().len(), 9);
    drag(&mut t.m, Kind::Shaft, s, Role::Vertex(1), v2(6.0, 0.0));
    assert_eq!(t.m.shaft_ring(s).unwrap()[1], (6.0, 0.0));
    t.m.undo().unwrap();
    assert_eq!(t.m.shaft_ring(s).unwrap(), SQ.to_vec());
    // the right edge slides along its normal
    drag(&mut t.m, Kind::Shaft, s, Role::Edge(1), v2(5.0, 1.5));
    let r = t.m.shaft_ring(s).unwrap();
    assert!((r[1].0 - 5.0).abs() < 1e-9 && (r[2].0 - 5.0).abs() < 1e-9, "{r:?}");
    t.m.undo().unwrap();
    assert_eq!(t.m.shaft_ring(s).unwrap(), SQ.to_vec());
    // a bow-tie is refused and the model is untouched
    let g = find(&t.m, Kind::Shaft, s, Role::Vertex(1));
    assert!(apply(&mut t.m, &g, v2(4.0, 5.0)).is_err());
    assert_eq!(t.m.shaft_ring(s).unwrap(), SQ.to_vec());
}

/// C4: a wall dragged by its middle takes its joined walls along, in the preview and the write.
#[test]
fn a_wall_dragged_by_its_middle_keeps_the_box_closed_and_previews_its_joins() {
    let mut t = base();
    let pts = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)];
    let w: Vec<i64> = (0..4).map(|k| wall(&mut t, pts[k], pts[(k + 1) % 4])).collect();
    let g = find(&t.m, Kind::Wall, w[2], Role::Move);
    assert!((g.pos - v2(6.0, 8.0)).len() < 1e-9);
    let to = g.pos + v2(0.0, -2.0);
    let c = compute(&t.m, &g, to).unwrap();
    let mut pre = outline(&c);
    assert_eq!(pre.len(), 3, "the moved wall and both joined walls: {pre:?}");
    apply(&mut t.m, &g, to).unwrap();
    let ax = |m: &Model, id: i64| wall_axis(m, id).unwrap();
    let mut now: Vec<Vec<V2>> = [w[2], w[1], w[3]].iter().map(|&id| {
        let (a, b) = ax(&t.m, id);
        vec![a, b]
    }).collect();
    let key = |p: &Vec<V2>| (p[0].x + p[1].x, p[0].y + p[1].y);
    pre.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
    now.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
    for (p, n) in pre.iter().zip(&now) {
        assert!((p[0] - n[0]).len() < 1e-9 && (p[1] - n[1]).len() < 1e-9, "preview {p:?} write {n:?}");
    }
    // every corner is still one point: the box stays closed
    for k in 0..4 {
        let (_, end) = ax(&t.m, w[k]);
        let (start, _) = ax(&t.m, w[(k + 1) % 4]);
        assert!((end - start).len() < 1e-9, "corner {k}: {end:?} {start:?}");
    }
    assert!((ax(&t.m, w[1]).1 - v2(12.0, 6.0)).len() < 1e-9);
    t.m.undo().unwrap();
    for k in 0..4 {
        let (a, b) = ax(&t.m, w[k]);
        let (pa, pb) = (pts[k], pts[(k + 1) % 4]);
        assert!((a - v2(pa.0, pa.1)).len() < 1e-9 && (b - v2(pb.0, pb.1)).len() < 1e-9, "one undo step");
    }
}

#[test]
fn an_arc_wall_has_no_middle_move_grip() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (4.0, 0.0));
    assert!(grips(&t.m, Kind::Wall, w).unwrap().iter().any(|g| g.role == Role::Move));
    t.m.set_wall_bulge(w, -0.25).unwrap();
    assert!(grips(&t.m, Kind::Wall, w).unwrap().iter().all(|g| g.role != Role::Move));
}

/// The branch is drawn where it will go while the main's corner is dragged; nothing is written.
#[test]
fn a_dragged_run_shows_the_run_that_follows_and_why_it_may_not_leave_a_device() {
    use crate::editor::{Editor, Sel};
    use crate::wall_tool::Event;
    crate::lang_on_this_thread(false);
    let mut ed = Editor::new_as_app().unwrap();
    let lv = ed.level;
    let m = &mut ed.model;
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pipe = |p| RunSpec::pipe(cw, lv, PipeMaterial::Copper, 20, p).unwrap();
    let a = m.add_mep_run(&pipe(vec![(0.0, 0.0, 2.0), (5.0, 0.0, 2.0)])).unwrap();
    let b = m.add_mep_run(&pipe(vec![(5.0, 0.0, 2.0), (5.0, 5.0, 2.0)])).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let section = ddc_model::MepSection::new(ddc_model::MepDomain::Duct, ddc_model::MepShape::Round { d: 0.4 });
    m.add_mep_run(&RunSpec::new(sa, lv, section, vec![(0.0, 20.0, 2.9), (8.0, 20.0, 2.9)])).unwrap();
    let mut place = CompSpec::at(lv, 0, 3.0, 22.0);
    place.at.2 = 2.7;
    let dev = ddc_model::DeviceSpec {
        family: "Supply Diffuser".into(),
        ty: "600x600".into(),
        place,
        system: Some(sa),
        flow: None,
    };
    let stub = m.mep_place(&dev).unwrap().runs[0];
    ed.reload().unwrap();
    let grab = |ed: &mut Editor, id: i64, i: usize| {
        ed.selection = vec![Sel::Mep(id)];
        let at = find(&ed.model, Kind::Mep, id, Role::Vertex(i)).pos;
        ed.handle(Event::Press(at));
        assert!(ed.grip.active.is_some(), "the press takes the grip");
        at
    };
    grab(&mut ed, a, 1);
    ed.handle(Event::Move(v2(7.0, 0.0)));
    let g = ed.grip.active.as_ref().unwrap();
    assert!(g.error.is_none(), "{:?}", g.error);
    assert_eq!(g.preview.len(), 2, "{:?}", g.preview);
    assert!((g.now - v2(7.0, 0.0)).len() < 1e-6, "{:?}", g.now);
    let l = &g.preview[1];
    assert!((l[0] - g.now).len() < 1e-6 && (l[l.len() - 1] - v2(5.0, 5.0)).len() < 1e-6, "{l:?}");
    assert_eq!(ed.model.mep_run(b).unwrap().points[0], (5.0, 0.0, 2.0), "written during the drag");
    ed.handle(Event::Release(v2(7.0, 0.0)));
    assert!(near2((ed.model.mep_run(b).unwrap().points[0].0, 0.0), (7.0, 0.0)));

    let at = grab(&mut ed, stub, 0);
    ed.handle(Event::Move(at + v2(0.0, 1.0)));
    let g = ed.grip.active.as_ref().unwrap();
    assert!(g.error.is_some() && !g.preview.is_empty(), "{:?}", g.error);
}
