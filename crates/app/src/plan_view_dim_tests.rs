// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Reference picking of the dimension tool on the plan.

use crate::editor::Editor;
use crate::modify_tools::dims::{Attach, DimMode};
use ddc_geom::v2;

/// Tab steps through near face, axis and far face of the wall under the cursor.
#[test]
fn tab_cycles_near_face_axis_far_face() {
    let mut ed = Editor::new_in_memory().unwrap();
    crate::modify_tools::tests::walls(&mut ed, &[((12.0, 0.0), (12.0, 8.0))]);
    let mut d = crate::modify_tools::dims::DimTool::new(DimMode::Linear);
    let p = v2(11.95, 7.0); // inside the right wall, left of its axis
    let face = |d: &crate::modify_tools::dims::DimTool| match d.pick_ref(&ed, p, 0.3).unwrap().0 {
        ddc_model::DimRef::WallEnd { face, .. } => Some(face),
        _ => None,
    };
    let near = face(&d);
    assert!(near.is_some());
    d.tab();
    assert_eq!(d.attach, Attach::Axis);
    assert_eq!(face(&d), None);
    d.tab();
    let far = face(&d);
    assert!(far.is_some() && far != near, "{near:?} {far:?}");
    d.tab();
    assert_eq!(face(&d), near);
}
