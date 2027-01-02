// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Components in DXF: one block per type (plus one per plan-changing variant) with hidden
//! attribute definitions, one INSERT per instance on its category layer with filled attributes.
//! Written, read back and expanded, the inserts land on the model's own plan symbols.

use ddc_io::dxf::{
    append_components, attr_tag, category_layer, expand_inserts, read_str, write_string,
    DxfDocument, Entity, ExpandOptions, HeaderVar, Pair,
};
use ddc_model::{
    CompSpec, Model, PVal, ParamSet, ParamSpec, ParamType, ParamValue, CLASSIFICATION_PREFIX,
};

struct Fx {
    m: Model,
    level: i64,
    t1: i64,
    t2: i64,
    wc: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let tf = m.load_library_family("Table").unwrap();
    let tt = m.comp_types(tf).unwrap()[0].0;
    let t1 = m.add_component(&CompSpec::at(level, tt, 1.0, 1.0)).unwrap();
    let mut s = CompSpec::at(level, tt, 5.0, 2.0);
    s.rotation = std::f64::consts::FRAC_PI_2;
    s.mirror = true;
    let t2 = m.add_component(&s).unwrap();
    let wf = m.load_library_family("Wardrobe").unwrap();
    let wt = m.comp_types(wf).unwrap()[0].0;
    let wc = m.add_component(&CompSpec::at(level, wt, 8.0, 0.0)).unwrap();
    let pid = m
        .add_param(&ParamSpec {
            name: format!("{CLASSIFICATION_PREFIX}Uniclass"),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["comp".into()],
        })
        .unwrap();
    m.set_param_values(&[ParamSet {
        param: pid,
        kind: "comp".into(),
        id: t1,
        value: Some(PVal::Text("Pr_40_50_12".into())),
    }])
    .unwrap();
    Fx { m, level, t1, t2, wc }
}

fn inserts(doc: &DxfDocument) -> Vec<&ddc_io::dxf::Insert> {
    doc.entities
        .iter()
        .filter_map(|e| match e {
            Entity::Insert(i) => Some(i),
            _ => None,
        })
        .collect()
}

fn attr<'a>(i: &'a ddc_io::dxf::Insert, tag: &str) -> &'a str {
    &i.attribs.iter().find(|a| a.tag == tag).unwrap_or_else(|| panic!("no {tag}")).value
}

#[test]
fn blocks_per_type_inserts_per_instance_round_trip() {
    let f = fx();
    let mut doc = DxfDocument::default();
    let rep = append_components(&mut doc, &f.m).unwrap();
    assert_eq!((rep.blocks, rep.inserts), (2, 3));
    let back = read_str(&write_string(&doc)).unwrap();
    assert_eq!(back.blocks.iter().filter(|b| b.name.contains(" - ")).count(), 2);
    let table = back.blocks.iter().find(|b| b.name == "Table - 1600x800").unwrap();
    assert!(!table.entities.is_empty());
    let tags: Vec<&str> = table.attdefs.iter().map(|a| a.tag.as_str()).collect();
    for t in ["ID", "FAMILY", "TYPE", "CATEGORY", "IFC_CLASS", "IFC_TYPE", "WIDTH", "SEATS", "CLASS_UNICLASS"] {
        assert!(tags.contains(&t), "{t} in {tags:?}");
    }
    assert!(table.attdefs.iter().all(|a| a.flags & 1 == 1), "attributes are hidden");
    let ins = inserts(&back);
    assert_eq!(ins.len(), 3);
    let by = |id: i64| *ins.iter().find(|i| attr(i, "ID") == id.to_string()).unwrap();
    let a = by(f.t1);
    assert_eq!(a.block, "Table - 1600x800");
    assert_eq!(a.common.layer, category_layer("furniture"));
    assert_eq!((attr(a, "FAMILY"), attr(a, "TYPE")), ("Table", "1600x800"));
    assert_eq!((attr(a, "IFC_CLASS"), attr(a, "IFC_TYPE")), ("IfcFurniture", "TABLE"));
    assert_eq!((attr(a, "WIDTH"), attr(a, "SEATS")), ("1.6", "4"));
    assert_eq!(attr(a, "WOOD"), "Oak");
    assert_eq!(attr(a, "CLASS_UNICLASS"), "Pr_40_50_12");
    let b = by(f.t2);
    assert_eq!(b.block, a.block, "same type, same block");
    // no own value: the library type's default code, not the other instance's override
    assert_eq!(attr(b, "CLASS_UNICLASS"), "Pr_40");
    assert!((b.rotation - 90.0).abs() < 1e-9 && b.scale[0] == -1.0);
    let w = by(f.wc);
    assert_eq!(w.common.layer, category_layer("casework"));
    assert!(back.layers.iter().any(|l| l.name == "COMP-CASEWORK"));
}

#[test]
fn a_typed_caret_of_a_component_value_shows_the_same() {
    let mut f = fx();
    let pid = f
        .m
        .add_param(&ParamSpec {
            name: format!("{CLASSIFICATION_PREFIX}Own"),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["comp".into()],
        })
        .unwrap();
    let value = Some(PVal::Text("a^ b ^J".into()));
    f.m.set_param_values(&[ParamSet { param: pid, kind: "comp".into(), id: f.t1, value }]).unwrap();
    let mut doc = DxfDocument::default();
    append_components(&mut doc, &f.m).unwrap();
    let back = read_str(&write_string(&doc)).unwrap();
    let ins = inserts(&back);
    let a = ins.iter().find(|i| attr(i, "ID") == f.t1.to_string()).unwrap();
    assert_eq!(ddc_io::dxf::text_plain(attr(a, "CLASS_OWN")), "a^ b ^J");
}

#[test]
fn expanded_inserts_match_the_model_plan_symbols() {
    let f = fx();
    let mut doc = DxfDocument::default();
    append_components(&mut doc, &f.m).unwrap();
    let back = read_str(&write_string(&doc)).unwrap();
    let flat = expand_inserts(&back, &ExpandOptions::default());
    let mut got: Vec<[i64; 4]> = flat
        .entities
        .iter()
        .filter_map(|e| match e {
            Entity::Line(l) => Some(key(l.start, l.end)),
            _ => None,
        })
        .collect();
    let level = f.level;
    let mut want: Vec<[i64; 4]> = f
        .m
        .components_plan(level, ddc_model::Lod::Medium)
        .unwrap()
        .into_iter()
        .filter_map(|p| match p {
            ddc_model::ViewPrim::Edge { a, b, .. } => Some(key([a.0, a.1, 0.0], [b.0, b.1, 0.0])),
            _ => None,
        })
        .collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
}

/// Segment at 1e-6 m, ends in a fixed order.
fn key(a: [f64; 3], b: [f64; 3]) -> [i64; 4] {
    let q = |v: f64| (v * 1e6).round() as i64;
    let (p, r) = ((q(a[0]), q(a[1])), (q(b[0]), q(b[1])));
    let (p, r) = if p <= r { (p, r) } else { (r, p) };
    [p.0, p.1, r.0, r.1]
}

#[test]
fn drawing_units_scale_and_names_never_clash() {
    let f = fx();
    let mut doc = DxfDocument::default();
    doc.header.push(HeaderVar { name: "$INSUNITS".into(), values: vec![Pair::new(70, "4")] });
    doc.blocks.push(ddc_io::dxf::Block::new("Table - 1600x800"));
    append_components(&mut doc, &f.m).unwrap();
    let ins = inserts(&doc);
    let a = ins.iter().find(|i| attr(i, "ID") == f.t1.to_string()).unwrap();
    assert_eq!(a.block, "Table - 1600x800~2");
    assert!((a.pos[0] - 1000.0).abs() < 1e-6 && (a.pos[1] - 1000.0).abs() < 1e-6);
    assert_eq!(attr_tag("Leg H/2"), "LEG_H_2");
}

const STOOL: &str = "family Stool
category furniture
host floor
ifc IfcFurniture CHAIR
param Size length instance 400mm
type \"Std\"
extrude Seat rect(-Size / 2, -Size / 2, Size / 2, Size / 2) z(0m, 450mm)
symbol rect(-Size / 2, -Size / 2, Size / 2, Size / 2)
";

#[test]
fn instance_values_that_change_the_symbol_get_their_own_block() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let fam = m.load_family(STOOL).unwrap();
    let t = m.comp_types(fam).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, t, 0.0, 0.0)).unwrap();
    m.add_component(&CompSpec::at(level, t, 2.0, 0.0)).unwrap();
    let mut s = CompSpec::at(level, t, 4.0, 0.0);
    s.values = vec![("Size".into(), ParamValue::Num(0.6))];
    m.add_component(&s).unwrap();
    let mut doc = DxfDocument::default();
    let rep = append_components(&mut doc, &m).unwrap();
    assert_eq!((rep.blocks, rep.inserts), (2, 3));
    let names: Vec<&str> = doc.blocks.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Stool - Std", "Stool - Std v2"]);
    let big = inserts(&doc).into_iter().find(|i| attr(i, "SIZE") == "0.6").unwrap();
    assert_eq!(big.block, "Stool - Std v2");
}

const SLEEVE: &str = r#"{"name": "Wall sleeve", "category": "generic", "host": "wall",
    "params": [{"name": "HostThickness", "type": "length", "scope": "instance", "unit": "mm", "default": 100}],
    "forms": [{"name": "Tube", "extrude": {"rect": ["-60mm", "1140mm", "60mm", "1260mm"]}, "dir": "y", "z": ["0", "HostThickness"]}],
    "types": [{"name": "D120", "values": {}}]}"#;

/// The sleeve through a 200 mm and a 365 mm wall: its length follows each wall.
fn two_sleeves() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let (fam, _) = m.define_family_json(SLEEVE).unwrap().unwrap();
    let ctype = m.comp_types(fam).unwrap()[0].0;
    for (k, t) in [0.2, 0.365].into_iter().enumerate() {
        let wt = m.add_wall_type(&format!("W{k}"), &[ddc_model::LayerSpec { material: "Brick".into(), thickness: t }]).unwrap();
        let y = k as f64 * 4.0;
        let spec = ddc_model::WallSpec { a: (0.0, y), b: (8.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        let w = m.add_wall(&spec).unwrap();
        let mut s = CompSpec::at(level, ctype, 2.0, 0.0);
        s.host = ddc_model::CompHost::Wall(w);
        m.add_component(&s).unwrap();
    }
    m
}

#[test]
fn a_host_thickness_part_is_as_long_as_its_wall_in_dxf() {
    let mut doc = DxfDocument::default();
    let rep = append_components(&mut doc, &two_sleeves()).unwrap();
    assert_eq!((rep.blocks, rep.inserts), (2, 2));
    let mut spans: Vec<f64> = doc
        .blocks
        .iter()
        .map(|b| {
            let ys: Vec<f64> = b
                .entities
                .iter()
                .flat_map(|e| match e {
                    Entity::Line(l) => vec![l.start[1], l.end[1]],
                    _ => vec![],
                })
                .collect();
            ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min)
        })
        .collect();
    spans.sort_by(f64::total_cmp);
    assert!((spans[0] - 0.2).abs() < 1e-9 && (spans[1] - 0.365).abs() < 1e-9, "{spans:?}");
}

#[test]
fn a_host_thickness_part_is_as_long_as_its_wall_in_ifc_and_parquet() {
    let mut m = two_sleeves();
    let rows = ddc_io::elements_parquet::collect(&mut m, &Default::default()).unwrap().rows;
    let mut long: Vec<f64> = rows
        .iter()
        .filter(|r| r.type_key.starts_with("component/"))
        .map(|r| (0..3).map(|k| (r.bbox[k + 3] - r.bbox[k]).abs()).fold(0.0, f64::max))
        .collect();
    long.sort_by(f64::total_cmp);
    assert_eq!(long.len(), 2);
    assert!((long[0] - 0.2).abs() < 1e-5 && (long[1] - 0.365).abs() < 1e-5, "parquet {long:?}");

    // exact: one extrusion per wall, as deep as the wall is thick
    let ifc = ddc_io::ifc::export_ifc(&m).unwrap();
    // the family bodies: items of the representation maps (walls and openings extrude too)
    let line = |id: &str| ifc.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap();
    let items: Vec<&str> = ifc
        .lines()
        .filter(|l| l.contains("=IFCREPRESENTATIONMAP("))
        .flat_map(|l| {
            let rep = l.trim_end_matches(");").rsplit(',').next().unwrap();
            let r = line(rep);
            r[r.rfind('(').unwrap() + 1..].trim_end_matches([')', ';']).split(',').map(|i| line(i.trim())).collect::<Vec<_>>()
        })
        .collect();
    let mut depth: Vec<f64> = items
        .into_iter()
        .filter(|l| l.contains("=IFCEXTRUDEDAREASOLID("))
        .map(|l| l.trim_end_matches(");").rsplit(',').next().unwrap().replace(".E", "E").parse::<f64>().unwrap())
        .collect();
    depth.sort_by(f64::total_cmp);
    assert_eq!(depth.len(), 2, "one extrusion per wall: {depth:?}");
    assert!((depth[0] - 0.2).abs() < 1e-6 && (depth[1] - 0.365).abs() < 1e-6, "ifc {depth:?}");

    // triangles (exact geometry off): y extents of the sleeve bodies (120 mm wide in x)
    let opts = ddc_io::ifc::IfcOptions { tessellate: true, ..Default::default() };
    let ifc = ddc_io::ifc::export_ifc_with(&m, &opts).unwrap().0;
    let mut ifc_long: Vec<f64> = ifc
        .lines()
        .filter_map(|l| l.split_once("IFCCARTESIANPOINTLIST3D(").map(|x| x.1))
        .filter_map(|l| {
            let n: Vec<f64> = l
                .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'E' | 'e')))
                .filter_map(|x| x.parse().ok())
                .collect();
            let span = |k: usize| {
                let v = || n.iter().skip(k).step_by(3);
                v().cloned().fold(f64::MIN, f64::max) - v().cloned().fold(f64::MAX, f64::min)
            };
            ((span(0) - 0.12).abs() < 1e-6).then(|| span(1))
        })
        .collect();
    ifc_long.sort_by(f64::total_cmp);
    assert_eq!(ifc_long.len(), 2, "one body per wall: {ifc_long:?}");
    assert!((ifc_long[0] - 0.2).abs() < 1e-6 && (ifc_long[1] - 0.365).abs() < 1e-6, "ifc {ifc_long:?}");
}
