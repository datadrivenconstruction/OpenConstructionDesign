// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Many solids of one envelope are written together; ops between them still see them.

use ddc_model::Model;
use ddc_ops::{Actor, Cat, Dir3, Envelope, Form, Frame, GeoOp, Group, Len, Op, Profile, Ref, Targets, P3};

fn solid(slot: u32, level: &Ref, x: f64) -> Op {
    Op::Geometry(GeoOp::Solid {
        slot,
        level: Some(level.clone()),
        form: Form::Extrude {
            profile: Profile::Rect { w: Len::mm(100.0), h: Len::mm(100.0) },
            frame: Frame { origin: P3::m(x, 0.0, 0.0), x: Dir3::X, z: Dir3::Z },
            start: Len::m(0.0),
            end: Len::m(2.0),
        },
        material: Some("steel".into()),
        name: Some(format!("p{slot}")),
        ifc: None,
        role: None,
    })
}

#[test]
fn a_thousand_solids_are_a_few_operations() {
    let mut m = Model::open(":memory:").unwrap();
    let level = Ref::id(Cat::Level, m.add_level("L1", 0.0).unwrap());
    let mut ops: Vec<Op> = (0..1200).map(|i| solid(i, &level, f64::from(i))).collect();
    ops.insert(700, Op::Delete { target: Targets::Refs { refs: vec![Ref::slot(699)] } });
    let mut e = Envelope::new(Actor::Script { name: "test".into() }, "bulk");
    e.groups.push(Group { id: 1, title: "g".into(), ops, depends_on: vec![], why: String::new() });

    let (receipt, phases) = ddc_model::perf::scoped(|| m.apply_envelope(&e).unwrap());
    let calls = phases.iter().find(|p| p.name == "model.op").map_or(0, |p| p.calls);
    assert!(calls < 20, "{calls} operations for 1200 solids");

    let slots: Vec<u32> = receipt.created.iter().map(|c| c.0).collect();
    assert_eq!(slots, (0..1200).collect::<Vec<_>>(), "in the order of the ops");
    let solids = m.solids(None).unwrap();
    assert_eq!(solids.len(), 1199);
    assert!(solids.iter().all(|s| s.1.name != "p699"), "the delete saw the solid queued before it");

    m.undo().unwrap();
    assert!(m.solids(None).unwrap().is_empty(), "one undo step");
}
