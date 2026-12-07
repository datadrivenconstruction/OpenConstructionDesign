// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The DXF files the product writes: a plan model, a sheet, and a model whose layers, levels and
//! sheet text are Arabic and Japanese. Each is read back with our own reader here; with
//! `DDC_DXF_OUT=<dir>` the files are kept there, and CI opens them with ezdxf
//! (`tools/dxf_ezdxf_check.py`), an independent parser.

use std::path::PathBuf;

use ddc_io::dxf::{self, Entity};
use ddc_io::mesh_dxf::{self, DxfOptions};
use ddc_io::meshx::{Material, MeshSet, Part, Units};
use ddc_io::pdf::{Item, Sheet, SheetLayer};

fn boxm(cat: &str, key: &str, lo: [f64; 3], hi: [f64; 3], material: Option<usize>) -> Part {
    let positions: Vec<[f64; 3]> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    let triangles = vec![
        [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
        [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
    ];
    Part {
        key: key.into(),
        name: key.into(),
        category: cat.into(),
        level: None,
        material,
        positions,
        triangles,
    }
}

/// A two-storey house: outer walls, a slab, six identical columns per storey.
fn house(walls: &str, slabs: &str, columns: &str) -> MeshSet {
    let mats = vec![
        Material { name: "brick".into(), rgba: [0.6, 0.2, 0.1, 1.0] },
        Material { name: "concrete".into(), rgba: [0.5, 0.5, 0.5, 1.0] },
    ];
    let mut parts = vec![];
    for (n, z) in [0.0, 3.0].into_iter().enumerate() {
        let k = |s: &str| format!("{s}:{n}");
        parts.push(boxm(walls, &k("w1"), [0.0, 0.0, z], [10.0, 0.2, z + 3.0], Some(0)));
        parts.push(boxm(walls, &k("w2"), [0.0, 7.8, z], [10.0, 8.0, z + 3.0], Some(0)));
        parts.push(boxm(walls, &k("w3"), [0.0, 0.2, z], [0.2, 7.8, z + 3.0], Some(0)));
        parts.push(boxm(walls, &k("w4"), [9.8, 0.2, z], [10.0, 7.8, z + 3.0], Some(0)));
        parts.push(boxm(slabs, &k("s"), [0.0, 0.0, z - 0.2], [10.0, 8.0, z], Some(1)));
        for c in 0..6 {
            let x = 1.0 + 1.6 * f64::from(c);
            parts.push(boxm(columns, &format!("c{c}:{n}"), [x, 3.9, z], [x + 0.3, 4.2, z + 3.0], Some(1)));
        }
    }
    MeshSet { materials: mats, parts }
}

fn plan_sheet() -> Sheet {
    let layer = |n: &str, v| SheetLayer { name: n.into(), visible: v };
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    Sheet {
        width_mm: 420.0,
        height_mm: 297.0,
        layers: vec![layer("Walls", true), layer("Annotations", true), layer("Hidden", false)],
        items: vec![
            Item::Polyline { pts: rect(10.0, 10.0, 410.0, 287.0), closed: true, weight_mm: 0.7, rgb: [0, 0, 0], layer: 0 },
            Item::Polyline { pts: rect(60.0, 60.0, 260.0, 220.0), closed: true, weight_mm: 0.5, rgb: [0, 0, 0], layer: 0 },
            Item::Polyline { pts: vec![[60.0, 40.0], [260.0, 40.0]], closed: false, weight_mm: 0.18, rgb: [200, 30, 30], layer: 1 },
            Item::Text { pos: [60.0, 30.0], height_mm: 3.5, rotation: 0.0, string: "Overall 10 000".into(), rgb: [0, 0, 0], layer: 1 },
            Item::Fill { rings: vec![rect(70.0, 70.0, 100.0, 100.0), rect(80.0, 80.0, 90.0, 90.0)], rgb: [180, 180, 180], layer: 0 },
            Item::Polyline { pts: vec![[1.0, 1.0], [1.0, 1.0]], closed: false, weight_mm: 0.25, rgb: [0, 0, 0], layer: 2 },
        ],
    }
}

fn i18n_sheet() -> Sheet {
    let mut s = plan_sheet();
    s.layers[1].name = "ملاحظات".into();
    s.layers[2].name = "寸法".into();
    s.items.push(Item::Text { pos: [60.0, 240.0], height_mm: 4.0, rotation: 0.0, string: "الطابق الأول".into(), rgb: [0, 0, 0], layer: 1 });
    s.items.push(Item::Text { pos: [60.0, 250.0], height_mm: 4.0, rotation: 0.0, string: "1階 平面図".into(), rgb: [0, 0, 0], layer: 1 });
    s.items.push(Item::Text { pos: [60.0, 260.0], height_mm: 4.0, rotation: 90.0, string: "المساحة 42 م²\n面積 42 ㎡".into(), rgb: [0, 0, 0], layer: 1 });
    s
}

fn out_dir() -> PathBuf {
    let d = std::env::var_os("DDC_DXF_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("ddc-dxf-samples-{}", std::process::id())));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn count(doc: &dxf::DxfDocument, f: impl Fn(&Entity) -> bool) -> usize {
    doc.entities.iter().filter(|e| f(e)).count()
}

fn unknown(doc: &dxf::DxfDocument, kind: &str) -> usize {
    count(doc, |e| matches!(e, Entity::Unknown(p) if p[0].value == kind))
}

#[test]
fn plan_model_has_pens_hatches_dimensions_and_blocks() {
    let set = house("Walls", "Slabs", "Columns");
    let levels = [("Level 1".to_string(), 0.0), ("Level 2".to_string(), 3.0)];
    let o = DxfOptions::standard(&set, &levels, Units::Millimetre).with_blocks();
    let (doc, st) = mesh_dxf::build(&set, &o).unwrap();
    std::fs::write(out_dir().join("plan.dxf"), dxf::write_string(&doc)).unwrap();
    let back = dxf::read_str(&dxf::write_string(&doc)).unwrap();

    assert_eq!(st.views, 4, "two plans, two sections");
    assert_eq!(st.dims, 8, "width and height of every view");
    assert_eq!(unknown(&back, "DIMENSION"), 8);
    assert!(st.hatches >= 4, "{st:?}");
    assert_eq!(unknown(&back, "HATCH") > 0, true);
    // long walls, short walls, slabs and columns each repeat: four blocks, 4 + 4 + 2 + 12 INSERTs
    assert_eq!(st.blocks, 4, "{st:?}");
    assert_eq!(st.inserts, 22);
    assert_eq!(count(&back, |e| matches!(e, Entity::Insert(_))), 22);
    assert_eq!(st.faces, 12 * 22, "every triangle is counted, in a block or not");
    let names: Vec<&str> = back.blocks.iter().map(|b| b.name.as_str()).collect();
    for i in back.entities.iter().filter_map(|e| if let Entity::Insert(i) = e { Some(i) } else { None }) {
        assert!(names.contains(&i.block.as_str()), "{} in {names:?}", i.block);
    }
    for l in &back.layers {
        assert!(l.extra.iter().any(|p| p.code == 370), "{} has no pen", l.name);
    }
    assert_eq!(back.insunits(), 4);
}

#[test]
fn flat_faces_without_blocks_stay_flat() {
    let set = house("Walls", "Slabs", "Columns");
    let o = DxfOptions::standard(&set, &[("L".into(), 0.0)], Units::Metre);
    let (doc, st) = mesh_dxf::build(&set, &o).unwrap();
    assert_eq!((st.blocks, st.inserts), (0, 0));
    assert_eq!(unknown(&doc, "3DFACE"), st.faces);
}

#[test]
fn sheet_has_layers_pens_hatch_and_text() {
    let (txt, st) = ddc_io::sheet_dxf::write_string(&plan_sheet()).unwrap();
    std::fs::write(out_dir().join("sheet.dxf"), &txt).unwrap();
    assert_eq!((st.hatches, st.dropped), (1, 1));
    let back = dxf::read_str(&txt).unwrap();
    assert_eq!(back.layers.len(), 4, "three of the sheet and layer 0");
    assert_eq!(count(&back, |e| matches!(e, Entity::Text(_))), 1);
}

#[test]
fn arabic_and_japanese_survive_in_the_model_and_the_sheet() {
    let set = house("جدران", "スラブ", "Columns");
    let levels = [("الطابق الأول".to_string(), 0.0), ("1階".to_string(), 3.0)];
    let o = DxfOptions::standard(&set, &levels, Units::Millimetre).with_blocks();
    let (txt, _) = mesh_dxf::write_string(&set, &o).unwrap();
    std::fs::write(out_dir().join("model_i18n.dxf"), &txt).unwrap();
    let back = dxf::read_str(&txt).unwrap();
    let layers: Vec<&str> = back.layers.iter().map(|l| l.name.as_str()).collect();
    for want in ["جدران", "3D-スラブ", "HATCH-جدران"] {
        assert!(layers.contains(&want), "{want} in {layers:?}");
    }
    let titles: Vec<&str> = back
        .entities
        .iter()
        .filter_map(|e| if let Entity::Text(t) = e { Some(t.text.as_str()) } else { None })
        .collect();
    assert!(titles.contains(&"Plan الطابق الأول") && titles.contains(&"Plan 1階"), "{titles:?}");

    let (txt, _) = ddc_io::sheet_dxf::write_string(&i18n_sheet()).unwrap();
    std::fs::write(out_dir().join("sheet_i18n.dxf"), &txt).unwrap();
    let back = dxf::read_str(&txt).unwrap();
    let texts: Vec<String> = back
        .entities
        .iter()
        .filter_map(|e| if let Entity::Text(t) = e { Some(t.text.clone()) } else { None })
        .collect();
    for want in ["الطابق الأول", "1階 平面図", "المساحة 42 م²", "面積 42 ㎡"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    assert!(back.layers.iter().any(|l| l.name == "ملاحظات") && back.layers.iter().any(|l| l.name == "寸法"));
}
