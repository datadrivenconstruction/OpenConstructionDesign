// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connections of any material in the model: a timber post with a glulam beam on it and a
//! precast concrete column with a beam seated on top get typed proposals from their member
//! types, place their parts as solids in one undo step, and keep their rules.

use ddc_geom::member::Shape;
use ddc_geom::steel::joinery::{Mat, Topo};
use ddc_geom::steel::ConnKind;
use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, Model};

fn frame() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let post_t = m.add_member_type("post 160", &Shape::Rect { b: 0.16, h: 0.16 }, "GL24h glulam").unwrap();
    let glu_t = m.add_member_type("GL 120x240", &Shape::Rect { b: 0.12, h: 0.24 }, "GL24h glulam").unwrap();
    let col_t = m.add_member_type("RC 400", &Shape::Rect { b: 0.4, h: 0.4 }, "Concrete C30/37").unwrap();
    let rcb_t = m.add_member_type("RC 300x500", &Shape::Rect { b: 0.3, h: 0.5 }, "Concrete C30/37").unwrap();
    let col = |t: i64, at: (f64, f64)| ColumnSpec {
        level: l0,
        top_level: None,
        member_type: t,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    m.add_columns(&[col(post_t, (0.0, 0.0)), col(col_t, (8.0, 0.0))]).unwrap();
    let beam = |t: i64, a: (f64, f64, f64), b: (f64, f64, f64)| BeamSpec {
        top_level: None,
        level: l0,
        member_type: t,
        a,
        b,
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::None,
        join_end: BeamJoin::None,
    };
    m.add_beams(&[
        beam(glu_t, (-2.0, 0.0, 3.126), (2.0, 0.0, 3.126)),
        beam(rcb_t, (5.0, 0.0, 3.26), (11.0, 0.0, 3.26)),
    ])
    .unwrap();
    (m, l0)
}

#[test]
fn timber_and_concrete_nodes_are_proposed_placed_and_undone_in_one_step() {
    let (mut m, l0) = frame();
    assert_eq!(m.member_mat("column", 1).unwrap(), Mat::Timber);
    let all = m.conn_suggest(None, Some(l0)).unwrap();
    let has = |t: Topo, k: Option<ConnKind>| all.iter().any(|s| s.topo == t && s.spec.as_ref().map(|x| x.kind) == k);
    assert!(has(Topo::Bearing, Some(ConnKind::PostCap)), "{all:#?}");
    assert!(has(Topo::Bearing, Some(ConnKind::DowelSeat)), "{all:#?}");
    assert!(has(Topo::Base, None), "timber post foot: {all:#?}");
    assert!(has(Topo::Embedded, None), "concrete foot: {all:#?}");
    let specs: Vec<_> = all
        .iter()
        .filter_map(|s| s.spec.clone())
        .filter(|s| s.kind != ConnKind::BasePlate)
        .collect();
    assert_eq!(specs.len(), 2);
    // a joint whose timber is not cut is refused here too, not only by the assistant tools
    for kind in [ConnKind::HalfLap, ConnKind::MortiseTenon] {
        let uncut = ddc_model::SteelConnSpec { kind, ..specs[0].clone() };
        let e = m.add_steel_conn(&uncut).unwrap_err().to_string();
        assert!(e.contains("cut not made"), "{e}");
    }
    assert!(m.steel_conns().unwrap().is_empty());
    let solids0 = m.solids(None).unwrap().len();
    let ids = m.add_steel_conns(&specs).unwrap();
    let mut parts = 0;
    for id in &ids {
        let r = m.steel_conn_report(*id).unwrap();
        assert!(r.error.is_none(), "{id}: {:?}", r.error);
        let errs: Vec<_> = r.findings.iter().filter(|f| f.rule.is_error()).collect();
        assert!(errs.is_empty(), "{id} {}: {errs:?}", r.spec.kind.key());
        parts += m.steel_conn_parts(*id).unwrap().len();
    }
    assert!(parts >= 10);
    assert_eq!(m.solids(None).unwrap().len(), solids0 + parts);
    // the nodes are taken: a second proposal leaves them out
    assert!(!m.conn_suggest(None, Some(l0)).unwrap().iter().any(|s| s.topo == Topo::Bearing));
    m.undo().unwrap();
    assert!(m.steel_conns().unwrap().is_empty());
    assert_eq!(m.solids(None).unwrap().len(), solids0);
}
