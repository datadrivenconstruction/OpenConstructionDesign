// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Recipes of a placed library family leave the model as IfcCostItem, resources and
//! IfcRelAssignsToControl (IFC4 and IFC4X3); IFC2X3 gets none; no price is written.

use super::super::{export_ifc_with, IfcOptions, IfcSchema};
use crate::ifc::validate_ifc;

use ddc_model::{CompHost, CompSpec, Hosting, LayerSpec, Model, WallSpec};

fn placed() -> (Model, usize) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let f = ddc_model::library().unwrap().into_iter().find(|f| !f.recipes.is_empty()).unwrap();
    let id = m.load_library_family(&f.name).unwrap();
    let ct = m.comp_types(id).unwrap()[0].0;
    let mut spec = CompSpec::at(l, ct, 2.0, 0.0);
    if f.hosting == Hosting::Wall {
        let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let wall = m
            .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .unwrap();
        spec.host = CompHost::Wall(wall);
    }
    m.add_component(&spec).unwrap();
    (m, f.recipes.len())
}

fn out(m: &Model, schema: IfcSchema) -> String {
    export_ifc_with(m, &IfcOptions { schema, ..IfcOptions::default() }).unwrap().0
}

fn count(t: &str, e: &str) -> usize {
    t.matches(&format!("={e}(")).count()
}

#[test]
fn recipes_become_cost_items_with_resources_assigned_to_control() {
    let (m, n) = placed();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3] {
        let t = out(&m, schema);
        assert_eq!(count(&t, "IFCCOSTITEM"), n, "{schema:?}");
        assert!(count(&t, "IFCLABORRESOURCE") >= 1, "{schema:?}");
        assert!(count(&t, "IFCCONSTRUCTIONMATERIALRESOURCE") >= 1, "{schema:?}");
        // one link per item to the component, one per item to its resources
        assert_eq!(count(&t, "IFCRELASSIGNSTOCONTROL"), 2 * n, "{schema:?}");
        assert!(t.contains(".NOTDEFINED.") && t.contains("'draft'") && t.contains("cwicr:"), "{schema:?}");
        let rep = validate_ifc(t.as_bytes());
        assert!(rep.is_clean(), "{schema:?}: {}", rep.brief(12));
    }
}

#[test]
fn ifc2x3_has_no_cost_items_and_no_price_is_written() {
    let (m, _) = placed();
    let t = out(&m, IfcSchema::Ifc2x3);
    assert_eq!(count(&t, "IFCCOSTITEM") + count(&t, "IFCLABORRESOURCE") + count(&t, "IFCRELASSIGNSTOCONTROL"), 0);
    let t = out(&m, IfcSchema::Ifc4);
    assert_eq!(count(&t, &format!("IFC{}", "COSTVALUE")) + count(&t, &format!("IFC{}", "APPLIEDVALUE")), 0);
}
