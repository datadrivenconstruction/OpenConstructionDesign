// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The estimate workbook is read by people: its layer words come from the material alone.
use calamine::{open_workbook, Reader, Xlsx};
use ddc_model::{LayerSpec, Model, WallSpec};

const WORDS: [(&str, &str); 7] = [
    ("plaster", "finish"),
    ("brick", "structure"),
    ("insulation", "thermal"),
    ("render", "finish"),
    ("glass", "glazing"),
    ("roofing", "covering"),
    ("xyz", ""),
];

/// Every cell of every sheet but the element keys.
fn cells(m: &Model, tag: &str) -> Vec<String> {
    let p = std::env::temp_dir().join(format!("ddc-words-{tag}-{}.xlsx", std::process::id()));
    super::write_estimate_xlsx(m, &p).unwrap();
    let mut wb: Xlsx<_> = open_workbook(&p).unwrap();
    let mut out = vec![];
    for name in wb.sheet_names() {
        let sheet = wb.worksheet_range(&name).unwrap();
        for (r, row) in sheet.rows().enumerate() {
            let skip = usize::from(name == "Layers");
            let row: Vec<String> = row.iter().skip(skip).map(|c| c.to_string()).collect();
            out.push(format!("{name} {r} {}", row.join("|")));
        }
    }
    let _ = std::fs::remove_file(&p);
    out
}

fn model() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("EG", 0.0).unwrap();
    let specs = WORDS.map(|(w, _)| LayerSpec { material: w.into(), thickness: 0.1 });
    let wall_type = m.add_wall_type("t", &specs).unwrap();
    let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    m.add_wall(&w).unwrap();
    m
}

#[test]
fn the_workbook_prints_the_material_words() {
    let all = cells(&model(), "plain");
    for (k, (material, word)) in WORDS.iter().enumerate() {
        let row = all.iter().find(|c| c.starts_with(&format!("Layers {} ", k + 1))).unwrap();
        let cols: Vec<&str> = row.split('|').collect();
        assert_eq!((cols[4], cols[5]), (*material, *word), "{row}");
    }
}

#[test]
fn a_stored_role_does_not_change_the_workbook() {
    let mut m = model();
    let before = cells(&m, "before");
    let t = m.wall_type_usage().unwrap()[0].id;
    m.set_wall_layer_flags(t, 0, true, None).unwrap();
    assert_eq!(cells(&m, "after"), before);
}
