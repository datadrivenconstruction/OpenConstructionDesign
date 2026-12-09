// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type store facade: one typed reference and one assignment path for every category.

use ddc_model::{CompSpec, LayerSpec, Model, TypeKind, TypeRef, WallSpec};

fn layer(t: f64) -> Vec<LayerSpec> {
    vec![LayerSpec {
        material: "Brick".into(),
        thickness: t,
    }]
}

#[test]
fn comp_instances_swap_type_one_undo() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let f = m.load_library_family("Table").unwrap();
    let types = m.types_of(TypeKind::Comp, Some(f)).unwrap();
    assert!(types.len() >= 2, "the table family has several types");
    assert!(types.iter().all(|t| t.family == Some(f)));
    let (a, b) = (types[0].r, types[1].r);
    let ids = m
        .add_components(&[0.0, 3.0, 6.0].map(|x| CompSpec::at(level, a.id, x, 0.0)))
        .unwrap();
    let before: Vec<_> = ids.iter().map(|&i| m.component_quantities(i).unwrap().bbox).collect();

    m.set_instances_type("comp", &ids[..2], b).unwrap();
    assert_eq!(m.type_ref("comp", ids[0]).unwrap(), Some(b));
    assert_eq!(m.type_ref("comp", ids[1]).unwrap(), Some(b));
    assert_eq!(m.type_ref("comp", ids[2]).unwrap(), Some(a));
    assert_ne!(m.component_quantities(ids[0]).unwrap().bbox, before[0]);
    assert_eq!(m.instances_of(b).unwrap(), vec![("comp", ids[0]), ("comp", ids[1])]);
    assert!(m.check_integrity().unwrap().is_empty());

    // one undo step brings every instance back
    m.undo().unwrap();
    for (i, &id) in ids.iter().enumerate() {
        assert_eq!(m.type_ref("comp", id).unwrap(), Some(a));
        assert_eq!(m.component_quantities(id).unwrap().bbox, before[i]);
    }
    assert!(m.instances_of(b).unwrap().is_empty());

    // a type of another family is refused and changes nothing
    let chair = m.load_library_family("Chair").unwrap();
    let ct = m.types_of(TypeKind::Comp, Some(chair)).unwrap()[0].r;
    let head = m.change_head();
    assert!(m.set_instances_type("comp", &ids, ct).is_err());
    assert_eq!(m.change_head(), head);
    assert!(ids.iter().all(|&id| m.type_ref("comp", id).unwrap() == Some(a)));
}

#[test]
fn facade_assigns_wall_types_and_refuses_other_kinds() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let thin = m.add_wall_type("W100", &layer(0.1)).unwrap();
    let thick = m.add_wall_type("W300", &layer(0.3)).unwrap();
    let ids: Vec<i64> = [0.0, 2.0]
        .iter()
        .map(|&y| {
            m.add_wall(&WallSpec {
                a: (0.0, y),
                b: (4.0, y),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: thin,
                offset0: None,
            })
            .unwrap()
        })
        .collect();
    let to = TypeRef::new(TypeKind::Wall, thick);
    assert!(m.types_of(TypeKind::Wall, None).unwrap().iter().any(|t| t.r == to));
    m.set_instances_type("wall", &ids, to).unwrap();
    assert!(ids.iter().all(|&i| m.type_ref("wall", i).unwrap() == Some(to)));
    m.undo().unwrap();
    assert!(ids
        .iter()
        .all(|&i| m.type_ref("wall", i).unwrap() == Some(TypeRef::new(TypeKind::Wall, thin))));

    // a slab type is not a wall type, and an untyped table has no type
    assert!(m
        .set_instances_type("wall", &ids, TypeRef::new(TypeKind::Slab, thick))
        .is_err());
    assert!(m.set_instances_type("level", &[level], to).is_err());
    assert_eq!(m.type_ref("level", level).unwrap(), None);
}

#[test]
fn facade_renames_duplicates_and_counts_every_kind() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let wall = TypeRef::new(TypeKind::Wall, m.add_wall_type("W200", &layer(0.2)).unwrap());
    let slab = TypeRef::new(TypeKind::Slab, m.add_slab_type("S200", &layer(0.2)).unwrap());
    let member = TypeRef::new(TypeKind::Member, m.add_catalog_member_type("IPE 300").unwrap());
    let f = m.load_library_family("Table").unwrap();
    let comp = m.types_of(TypeKind::Comp, Some(f)).unwrap()[0].r;
    m.add_components(&[CompSpec::at(level, comp.id, 0.0, 0.0)]).unwrap();

    for t in [wall, slab, member, comp] {
        let name = m.type_info(t).unwrap().unwrap().name;
        let copy = m.duplicate_type_ref(t, &format!("{name} copy")).unwrap();
        assert_eq!(copy.kind, t.kind);
        let info = m.type_info(copy).unwrap().unwrap();
        assert_eq!(info.family, m.type_info(t).unwrap().unwrap().family, "{t:?}");
        assert_eq!(m.type_use_count(copy).unwrap(), 0, "a copy has no instances");
        assert!(m.types_of(t.kind, info.family).unwrap().iter().any(|i| i.r == copy));

        // a name the kind already uses is refused; a free one renames in one undo step
        assert!(m.rename_type(copy, &name).is_err(), "{t:?}");
        assert!(m.duplicate_type_ref(t, &name).is_err(), "{t:?}");
        m.rename_type(copy, "Renamed").unwrap();
        assert_eq!(m.type_info(copy).unwrap().unwrap().name, "Renamed");
        m.undo().unwrap();
        assert_eq!(m.type_info(copy).unwrap().unwrap().name, format!("{name} copy"));
        m.undo().unwrap();
        assert_eq!(m.type_info(copy).unwrap(), None, "undo removes the copy");
    }
    assert_eq!(m.type_use_count(comp).unwrap(), 1);
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn facade_assigns_ceiling_and_brace_types() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 3.0).unwrap();
    let s1 = TypeRef::new(TypeKind::Slab, m.add_slab_type("S20", &layer(0.02)).unwrap());
    let s2 = TypeRef::new(TypeKind::Slab, m.add_slab_type("S40", &layer(0.04)).unwrap());
    let ceiling = m
        .add_ceiling(&ddc_model::CeilingSpec {
            level,
            slab_type: s1.id,
            height: 2.7,
            outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)],
            holes: vec![],
        })
        .unwrap();
    assert_eq!(m.instances_of(s1).unwrap(), vec![("ceiling", ceiling)]);
    m.set_instances_type("ceiling", &[ceiling], s2).unwrap();
    assert_eq!(m.type_ref("ceiling", ceiling).unwrap(), Some(s2));
    assert_eq!(m.type_use_count(s1).unwrap(), 0);
    m.undo().unwrap();
    assert_eq!(m.type_ref("ceiling", ceiling).unwrap(), Some(s1));

    let m1 = TypeRef::new(TypeKind::Member, m.add_catalog_member_type("IPE 300").unwrap());
    let m2 = TypeRef::new(TypeKind::Member, m.add_catalog_member_type("IPE 200").unwrap());
    let brace = m
        .add_brace(&ddc_model::BraceSpec {
            level,
            member_type: m1.id,
            a: (0.0, 0.0, 0.0),
            b: (3.0, 0.0, 3.0),
            start: None,
            end: None,
            rotation: 0.0,
        })
        .unwrap();
    m.set_instances_type("brace", &[brace], m2).unwrap();
    assert_eq!(m.instances_of(m2).unwrap(), vec![("brace", brace)]);
    m.undo().unwrap();
    assert_eq!(m.type_ref("brace", brace).unwrap(), Some(m1));
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn stair_railing_and_curtain_wall_types_go_through_the_facade() {
    use ddc_model::{
        CurtainSpec, GridLines, MullionSection, RailingHost, RailingSpec, StairSpec,
    };
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
    let stair = m.add_stair(&StairSpec::straight(l1, l2, (0.0, 0.0), 0.0)).unwrap();
    let rail = m
        .add_railing(&RailingSpec::new(l1, RailingHost::Path(vec![(0.0, 5.0, 0.0), (4.0, 5.0, 0.0)])))
        .unwrap();
    let cw = m
        .add_curtain_wall(&CurtainSpec {
            level: l1,
            name: "CW".into(),
            a: (0.0, 9.0),
            b: (6.0, 9.0),
            bulge: 0.0,
            base_offset: 0.0,
            height: 3.0,
            u: GridLines::Spacing(1.5),
            v: GridLines::Spacing(1.0),
            interior: sec,
            border: sec,
            lines: Default::default(),
            top: vec![],
        })
        .unwrap();
    // the same name in three kinds is three types, and a list holds only its own kind
    let mk = |m: &mut Model, k: TypeKind| {
        TypeRef::new(k, m.elem_type_add(k.scope().unwrap(), "Standard").unwrap())
    };
    let (ts, tr, tc) = (
        mk(&mut m, TypeKind::Stair),
        mk(&mut m, TypeKind::Railing),
        mk(&mut m, TypeKind::Curtain),
    );
    for t in [ts, tr, tc] {
        assert_eq!(m.types_of(t.kind, None).unwrap().len(), 1, "{t:?}");
        assert_eq!(m.type_info(t).unwrap().unwrap().name, "Standard");
    }
    assert_eq!(m.type_info(TypeRef::new(TypeKind::Stair, tr.id)).unwrap(), None, "a railing type is no stair type");

    for (table, id, t) in [("stair", stair, ts), ("railing", rail, tr), ("curtain_wall", cw, tc)] {
        assert_eq!(m.type_ref(table, id).unwrap(), None, "{table} starts without a type");
        m.set_instances_type(table, &[id], t).unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
        assert_eq!(m.instances_of(t).unwrap(), vec![(table, id)]);
        assert_eq!(m.type_use_count(t).unwrap(), 1);

        // Replace type: duplicate, move the element over, undo brings the old type back
        let copy = m.duplicate_type_ref(t, "Premium").unwrap();
        assert_eq!(copy.kind, t.kind);
        m.set_instances_type(table, &[id], copy).unwrap();
        assert_eq!((m.type_use_count(t).unwrap(), m.type_use_count(copy).unwrap()), (0, 1));
        m.undo().unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));

        // a type of another kind is refused
        let other = [ts, tr, tc].into_iter().find(|o| o.kind != t.kind).unwrap();
        assert!(m.set_instances_type(table, &[id], other).is_err(), "{table}");
        assert!(m.rename_type(copy, "Standard").is_err(), "name taken in the kind");
        m.rename_type(copy, "Premium 2").unwrap();
    }
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn ramp_and_isolated_footing_types_go_through_the_facade() {
    use ddc_model::{FootingSpec, FootingStep, RampSpec};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let top = m.add_level("Top", 0.5).unwrap();
    let ramp = m.add_ramp(&RampSpec::new(l1, Some(top), vec![(0.0, 0.0), (12.0, 0.0)])).unwrap();
    let foot = m
        .add_footing(&FootingSpec {
            level: l1,
            column: None,
            at: (0.0, 5.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep { w: 1.2, l: 1.2, h: 0.5 }],
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap();
    for (table, id, kind) in [("ramp", ramp, TypeKind::Ramp), ("iso_footing", foot, TypeKind::IsoFooting)] {
        assert_eq!(TypeKind::of_instances(table), Some(kind), "{table} takes types");
        assert_eq!(m.type_ref(table, id).unwrap(), None, "{table} starts without a type");
        let t = TypeRef::new(kind, m.elem_type_add(kind.scope().unwrap(), "Standard").unwrap());
        m.set_instances_type(table, &[id], t).unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
        assert_eq!(m.instances_of(t).unwrap(), vec![(table, id)]);
        let copy = m.duplicate_type_and_reassign(table, id, "Only this").unwrap();
        assert_eq!((m.type_use_count(t).unwrap(), m.type_use_count(copy).unwrap()), (0, 1));
        m.undo().unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
    }
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn strip_footing_and_raft_types_go_through_the_facade() {
    use ddc_model::{RaftSpec, StripFootingSpec};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let strip = m
        .add_strip_footings(&[StripFootingSpec {
            level: l1,
            wall: None,
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            bulge: 0.0,
            width: 0.6,
            depth: 0.4,
            ecc: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        }])
        .unwrap()[0];
    let raft = m
        .add_raft(&RaftSpec {
            level: l1,
            ring: vec![(10.0, 0.0), (15.0, 0.0), (15.0, 5.0), (10.0, 5.0)],
            thickness: 0.3,
            edge_width: 0.0,
            edge_depth: 0.0,
            top_offset: 0.0,
            material: "Concrete".into(),
        })
        .unwrap();
    for (table, id, kind) in [("strip_footing", strip, TypeKind::StripFooting), ("raft", raft, TypeKind::Raft)] {
        assert_eq!(TypeKind::of_instances(table), Some(kind), "{table} takes types");
        assert_eq!(m.type_ref(table, id).unwrap(), None, "{table} starts without a type");
        let t = TypeRef::new(kind, m.elem_type_add(kind.scope().unwrap(), "Standard").unwrap());
        m.set_instances_type(table, &[id], t).unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
        assert_eq!(m.instances_of(t).unwrap(), vec![(table, id)]);
        let copy = m.duplicate_type_and_reassign(table, id, "Only this").unwrap();
        assert_eq!((m.type_use_count(t).unwrap(), m.type_use_count(copy).unwrap()), (0, 1));
        m.undo().unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
    }
    assert!(m.check_integrity().unwrap().is_empty());
}

#[test]
fn truss_and_beam_system_types_go_through_the_facade() {
    use ddc_model::{BeamLayout, BeamSystemSpec, Just, TrussChord, TrussSpec, TrussWeb};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let bt = m.add_catalog_member_type("IPE 300").unwrap();
    let truss = m
        .add_truss(&TrussSpec {
            level: l1,
            web: TrussWeb::parse("pratt"),
            chord: TrussChord::parse("flat"),
            a: (0.0, 8.0, 0.0),
            b: (8.0, 8.0, 0.0),
            height: 1.2,
            heel: 0.2,
            panels: 4,
            chord_type: bt,
            web_type: bt,
        })
        .unwrap();
    let system = m
        .add_beam_system(&BeamSystemSpec {
            level: l1,
            member_type: bt,
            ring: vec![(20.0, 0.0), (25.0, 0.0), (25.0, 5.0), (20.0, 5.0)],
            holes: vec![],
            start_edge: None,
            z: 3.0,
            angle: 0.0,
            spacing: 1.5,
            layout: BeamLayout::FixedStart,
            end_gap: 0.01,
            zjust: Just::Pos,
        })
        .unwrap();
    for (table, id, kind) in [("truss", truss, TypeKind::Truss), ("beam_system", system, TypeKind::BeamSystem)] {
        assert_eq!(TypeKind::of_instances(table), Some(kind), "{table} takes types");
        assert_eq!(m.type_ref(table, id).unwrap(), None, "{table} starts without a type");
        let t = TypeRef::new(kind, m.elem_type_add(kind.scope().unwrap(), "Standard").unwrap());
        m.set_instances_type(table, &[id], t).unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
        assert_eq!(m.instances_of(t).unwrap(), vec![(table, id)]);
        let copy = m.duplicate_type_and_reassign(table, id, "Only this").unwrap();
        assert_eq!((m.type_use_count(t).unwrap(), m.type_use_count(copy).unwrap()), (0, 1));
        m.undo().unwrap();
        assert_eq!(m.type_ref(table, id).unwrap(), Some(t));
    }
    assert!(m.check_integrity().unwrap().is_empty());
}
