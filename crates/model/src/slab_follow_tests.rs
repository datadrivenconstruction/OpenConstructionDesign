// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What ties a floor to the walls around and on it.

use crate::{Edit, LayerSpec, Model, SlabSpec, WallSide, WallSpec};

#[test]
fn a_floor_drawn_along_walls_is_tied_to_nothing() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = |t| LayerSpec { material: "c".into(), thickness: t };
    let wt = m.add_wall_type("w", &[layer(0.2)]).unwrap();
    let st = m.add_slab_type("f", &[layer(0.2)]).unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let walls: Vec<i64> = (0..4)
        .map(|k| {
            let s = WallSpec { a: c[k], b: c[(k + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            m.add_wall(&s).unwrap()
        })
        .collect();
    // as the floor tool makes it: the outline only
    let slab = m.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 0.0, outer: c.to_vec(), holes: vec![] }).unwrap();
    assert!(m.boundary_links(crate::SketchHost::Slab(slab)).unwrap().is_empty());

    let before = m.slab_rings(slab).unwrap();
    m.set_wall_axis(walls[1], (7.0, 0.0), (7.0, 4.0)).unwrap();
    assert_eq!(m.slab_rings(slab).unwrap(), before, "the outline stays when the wall moves");

    // a lowered floor takes no wall with it
    let lower = |m: &mut Model, offset| {
        m.apply_edits(&[Edit::Slab { id: slab, level: lv, slab_type: st, offset }]).unwrap();
    };
    lower(&mut m, -0.5);
    assert_eq!(m.wall_base_profile(walls[0]).unwrap(), None);

    // only a wall attached by hand follows
    m.attach_wall_to_slab(walls[0], WallSide::Base, slab).unwrap();
    let base = m.wall_base_profile(walls[0]).unwrap();
    assert!(base.is_some());
    lower(&mut m, -0.8);
    assert_ne!(m.wall_base_profile(walls[0]).unwrap(), base);
    assert_eq!(m.wall_base_profile(walls[2]).unwrap(), None);
}
