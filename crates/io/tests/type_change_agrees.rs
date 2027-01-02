// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! After a type change, plan, section, the rows the schedules count and the IFC file are those of
//! a window placed with the new size.

use ddc_geom::component::gen::{window, WindowKind};
use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, ParamValue, PlanViewSpec, SectionSpec, Swing, ViewKind, WallSpec};

/// An 8 m wall with a casement window at 3 m whose type is widened to 1.5 m, before or after
/// it is placed.
fn built(widen_first: bool) -> [String; 4] {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    let f = m.load_family(&window(WindowKind::Casement)).unwrap();
    let t = m.comp_type_id(f, "1200 x 1400").unwrap().unwrap();
    let widen = |m: &mut Model| {
        let mut v = m.comp_type_values(t).unwrap();
        v.retain(|x| x.0 != "Width");
        v.push(("Width".into(), ParamValue::Num(1.5)));
        m.set_comp_type_values(t, &v).unwrap();
    };
    if widen_first {
        widen(&mut m);
    }
    m.add_opening_component(w, t, 3.0, Swing::default()).unwrap();
    if !widen_first {
        widen(&mut m);
    }
    let plan = m.plan_view(&PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
    // along the wall, looking at it
    let spec = SectionSpec {
        kind: ViewKind::Section,
        name: "S".into(),
        a: (-1.0, -1.0),
        b: (9.0, -1.0),
        depth: 3.0,
        far_clip: true,
        steps: vec![],
    };
    let section = m.section_view(&spec, &[]).unwrap();
    let row: (f64, f64, f64, f64) = m
        .sql()
        .query_row("SELECT along, width, sill, height FROM opening", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    // the points and profiles of the file: names, stamps and identifiers differ between two models
    let ifc = export_ifc(&m).unwrap();
    let mut shape: Vec<&str> = ifc
        .lines()
        .filter(|l| l.contains("=IFCCARTESIANPOINT") || l.contains("PROFILEDEF("))
        .filter_map(|l| l.split_once('=').map(|x| x.1))
        .collect();
    shape.sort_unstable();
    [format!("{:?}", plan.prims), format!("{:?}", section.prims), format!("{row:?}"), shape.join("\n")]
}

#[test]
fn a_type_change_reads_the_same_in_every_output() {
    let (changed, fresh) = (built(false), built(true));
    for (i, name) in ["plan", "section", "schedule rows", "IFC shapes"].iter().enumerate() {
        assert_eq!(changed[i], fresh[i], "{name}");
    }
}
