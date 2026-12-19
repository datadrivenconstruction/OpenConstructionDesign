// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The georeference and the project unit through the assistant: `set_georef` is a draft until Apply, Apply is one
//! undo step, the edit reaches the exported IFC, and a refused value changes nothing.

use crate::e2e_ai_common::*;
use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions, IfcSchema};
use ddc_model::Model;
use serde_json::json;

fn ifc(m: &Model) -> String {
    let o = IfcOptions {
        schema: IfcSchema::Ifc4,
        timestamp: Some("2026-01-01T00:00:00".into()),
        ..Default::default()
    };
    export_ifc_with(m, &o).unwrap().0
}

fn line<'a>(t: &'a str, class: &str) -> Option<&'a str> {
    t.lines().find(|l| l.contains(&format!("={class}(")))
}

#[test]
fn an_edit_through_the_tool_appears_in_the_exported_ifc() {
    let mut ed = walls();
    assert!(line(&ifc(&ed.model), "IFCMAPCONVERSION").is_none(), "no georeference to begin with");
    let (mut s, provider) = run(
        &mut ed,
        vec![tool(
            "set_georef",
            json!({"title": "Site", "eastings": 691000.5, "northings": 5335000.25, "height": 520.0,
                   "rotation": 20.0, "scale": 0.9996, "crs": "EPSG:32632", "crs_name": "WGS 84 / UTM zone 32N"}),
        )],
    );
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert!(ed.model.site().unwrap().crs_code.is_empty(), "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let t = ifc(&ed.model);
    let crs = line(&t, "IFCPROJECTEDCRS").expect("IfcProjectedCRS");
    assert!(crs.contains("'EPSG:32632','WGS 84 / UTM zone 32N'"), "{crs}");
    let map = line(&t, "IFCMAPCONVERSION").expect("IfcMapConversion");
    assert!(map.contains("691000.5,5335000.25,520.,"), "{map}");
    assert!(map.trim_end_matches(");").ends_with(",0.9996"), "{map}");
    // and it comes back
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let g = back.site().unwrap();
    assert_eq!((g.base, g.scale, g.crs_code.as_str()), ((691000.5, 5335000.25, 520.0), 0.9996, "EPSG:32632"));
    assert!((g.north_deg - 20.0).abs() < 1e-9);
    // undo takes it back out of the file
    ed.undo();
    assert!(line(&ifc(&ed.model), "IFCMAPCONVERSION").is_none());
}

/// Some systems write the zone number in front of the easting; a coordinate past any map is refused.
#[test]
fn an_easting_with_its_zone_in_front_is_stored_and_one_past_any_map_is_not() {
    for (e, crs) in [(32_691_000.0, "EPSG:4647"), (38_500_000.0, "EPSG:4526")] {
        let mut ed = walls();
        let args = json!({"title": "Zone", "eastings": e, "northings": 5335000.0, "crs": crs});
        let (mut s, provider) = run(&mut ed, vec![tool("set_georef", args)]);
        let results = tool_results(&provider);
        assert!(results.iter().all(|r| !r.1), "{results:?}");
        apply_and_check(&mut s, &mut ed);
        let g = ed.model.site().unwrap();
        assert_eq!((g.base.0, g.crs_code.as_str()), (e, crs));
    }
    let mut ed = walls();
    let (_, provider) = run(&mut ed, vec![tool("set_georef", json!({"title": "Slip", "eastings": 3.2691e10}))]);
    assert!(tool_results(&provider).iter().all(|r| r.1));
    assert_eq!(ed.model.site().unwrap().base.0, 0.0);
}

#[test]
fn a_value_the_model_refuses_or_that_changes_nothing_is_an_error() {
    let mut ed = walls();
    let (_, provider) = run(
        &mut ed,
        vec![
            tool("set_georef", json!({"title": "Zero", "scale": 0.0, "crs": "EPSG:32632"})),
            tool("set_georef", json!({"title": "No authority", "crs": "32632"})),
            tool("set_georef", json!({"title": "Same", "scale": 1.0})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(results.iter().all(|r| r.1), "{results:?}");
    assert!(ed.model.site().unwrap().crs_code.is_empty());
}

#[test]
fn the_project_unit_through_the_tool_is_the_one_the_window_stores_and_ifc_follows_it() {
    let mut ed = walls();
    assert!(!ifc(&ed.model).contains(".MILLI.,.METRE."), "metres to begin with");
    let (mut s, provider) = run(&mut ed, vec![tool("set_project_units", json!({"title": "Millimetres", "length_unit": "mm"}))]);
    let results = tool_results(&provider);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert_eq!(ed.model.project_length_unit().unwrap(), None, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    // the same stored value the Project information row writes (data_ui tests)
    assert_eq!(ed.model.project_length_unit().unwrap().as_deref(), Some("mm"));
    let t = ifc(&ed.model);
    assert!(t.contains("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"), "the export without a unit takes the project's");
    ed.undo();
    assert!(!ifc(&ed.model).contains(".MILLI.,.METRE."));
    let (_, provider) = run(&mut ed, vec![tool("set_project_units", json!({"title": "Same", "length_unit": "m"}))]);
    assert!(tool_results(&provider).iter().all(|r| r.1), "the unit the project has is refused");
}
