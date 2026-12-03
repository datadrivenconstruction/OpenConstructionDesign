// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantities of a published package: every element row either carries each quantity or says
//! why it does not (`DDC_QtyReason.<column>`); a null without a reason fails.
#![cfg(feature = "link")]

use std::collections::BTreeMap;
use std::path::PathBuf;

use ddc_app::link::package;
use ddc_cli::gen::{run as gen, GenArgs};
use ddc_cli::publish::{run, Args};
use ddc_io::elements_parquet::{read_parquet, ElementRow, LAYER_WHY_PREFIX, QTY_REASON_PREFIX};
use serde_json::Value;

const EXAMPLE: &str = include_str!("../../io/contract/examples/brief.de-residential.json");
const REASONS: [&str; 4] = ["no_geometry", "not_applicable", "open_shell", "no_density"];
const COLUMNS: [&str; 4] = ["length_m", "area_m2", "volume_m3", "weight_kg"];

fn get(r: &ElementRow, c: &str) -> Option<f64> {
    match c {
        "length_m" => r.length_m,
        "area_m2" => r.area_m2,
        "volume_m3" => r.volume_m3,
        _ => r.weight_kg,
    }
}

fn props(r: &ElementRow) -> serde_json::Map<String, Value> {
    r.props.as_deref().and_then(|p| serde_json::from_str(p).ok()).unwrap_or_default()
}

#[test]
fn every_exported_element_has_its_quantities_or_a_reason() {
    let d: PathBuf = std::env::temp_dir().join(format!("ddc_qty_cover_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let brief = d.join("b.json");
    std::fs::write(&brief, EXAMPLE).unwrap();
    let model = d.join("m.ddc");
    let (t, code) = gen(&GenArgs { brief: brief.clone(), out: model.clone(), force: true, metrics: None }, true, true);
    assert_eq!(code, 0, "{t}");
    // the example has no columns: add two concrete ones and a steel one so the column kinds are covered
    {
        let mut m = ddc_model::Model::open(model.to_str().unwrap()).unwrap();
        let lv = m.level_list().unwrap()[0].0;
        let rc = m.add_member_type("RC 30x30", &ddc_model::MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
        let st = m.add_member_type("CHS 168x8", &ddc_model::MemberShape::Pipe { d: 0.1683, t: 0.008 }, "S355").unwrap();
        let cs: Vec<ddc_model::ColumnSpec> = [(rc, (-40.0, -40.0)), (rc, (-37.0, -40.0)), (st, (-34.0, -40.0))]
            .iter()
            .map(|&(member_type, at)| ddc_model::ColumnSpec { level: lv, top_level: None, member_type, structural: true, at, base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None })
            .collect();
        m.add_columns(&cs).unwrap();
    }
    let out = d.join("r.ddcrev");
    let a = Args {
        file: model,
        out: out.clone(),
        revision_id: Some("95bb145e-f295-43dd-a059-d27876741295".into()),
        created_at: Some("2026-11-12T11:40:00Z".into()),
        author: Some("Planer".into()),
        brief: Some(brief),
        ..Default::default()
    };
    let (text, code) = run(&a, true, true);
    assert_eq!(code, 0, "{text}");
    let rows = read_parquet(package::read_all(&out).unwrap()["elements.parquet"].clone()).unwrap();

    // by element type: elements, then per quantity "filled/total" now and, in brackets, filled
    // before the body measurement (model values only; weight was never filled)
    println!("{:<14} {:>5}  {:<14} {:<14} {:<18} {:<14}", "type", "n", "length", "area", "volume (before)", "weight (before)");
    let mut by: BTreeMap<&str, Vec<&ElementRow>> = BTreeMap::new();
    for r in &rows {
        by.entry(r.element_type.as_str()).or_default().push(r);
    }
    for (k, rs) in &by {
        let n = rs.len();
        let cnt = |c: &str| rs.iter().filter(|r| get(r, c).is_some()).count();
        let vol_before = rs.iter().filter(|r| r.volume_m3.is_some() && props(r).get("DDC_QtyBy.volume_m3").is_none()).count();
        println!(
            "{k:<14} {n:>5}  {:<14} {:<14} {:<18} {:<14}",
            format!("{}/{n}", cnt("length_m")),
            format!("{}/{n}", cnt("area_m2")),
            format!("{}/{n} ({vol_before})", cnt("volume_m3")),
            format!("{}/{n} (0)", cnt("weight_kg"))
        );
    }

    let mut bad = vec![];
    for r in &rows {
        let p = props(r);
        for c in COLUMNS {
            let why = p.get(&format!("{QTY_REASON_PREFIX}{c}")).and_then(Value::as_str);
            match (get(r, c), why) {
                (Some(_), Some(w)) => bad.push(format!("{} {c}: filled but says {w}", r.key)),
                (None, None) => bad.push(format!("{} {c}: null without a reason", r.key)),
                (None, Some(w)) if !REASONS.contains(&w) => bad.push(format!("{} {c}: unknown reason {w}", r.key)),
                _ => {}
            }
        }
    }
    assert!(bad.is_empty(), "{} problems, first: {:?}", bad.len(), &bad[..bad.len().min(10)]);
    // the body of a wall, a slab and a column is measured, so they have a volume
    for ty in ["Wall", "Column", "Slab"] {
        let rs = by.get(ty).unwrap_or_else(|| panic!("no {ty} in the package"));
        assert!(rs.iter().all(|r| r.volume_m3.is_some()), "{ty} without volume");
    }
    // a column has one material: its weight is volume x density
    for r in &by["Column"] {
        let (v, w) = (r.volume_m3.unwrap(), r.weight_kg.expect("column without weight"));
        assert!(v > 0.0 && w > v * 1000.0, "column {v} m3 weighs {w} kg");
    }
    // a wall weighs something, or says why not (and which layer stops it)
    let mut why_not: BTreeMap<String, usize> = BTreeMap::new();
    for r in by["Wall"].iter().filter(|r| r.weight_kg.is_none()) {
        let note = props(r).get(&format!("{LAYER_WHY_PREFIX}weight_kg")).and_then(|v| v.as_str()).map(String::from);
        *why_not.entry(note.unwrap_or_else(|| "no note".into())).or_default() += 1;
    }
    println!("walls with weight {}/{}; without: {why_not:?}", by["Wall"].iter().filter(|r| r.weight_kg.is_some()).count(), by["Wall"].len());
    for r in &by["Wall"] {
        let why = props(r).get(&format!("{QTY_REASON_PREFIX}weight_kg")).and_then(|v| v.as_str()).map(String::from);
        match r.weight_kg {
            Some(w) => assert!(w > 0.0 && why.is_none(), "wall weight {w}, reason {why:?}"),
            None => assert!(REASONS.contains(&why.as_deref().unwrap_or("")), "wall without weight and reason {why:?}"),
        }
    }
}
