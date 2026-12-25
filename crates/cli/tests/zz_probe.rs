// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, never merged: prints what the checker says of the sample and showcase scripts.

use std::collections::BTreeMap;
use std::process::Command;
use std::time::Instant;

use ddc_model::{ClashParams, ClashSide, LayerSpec, Model, RoofKind, RoofSpec, WallSpec};

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    (text.into_owned(), o.status.code().unwrap_or(-1))
}

fn roof_warnings(m: &Model, say: &mut String) {
    let t = Instant::now();
    let w = m.cut_warnings().unwrap();
    let ms = t.elapsed().as_millis();
    let roofs: Vec<_> = w.iter().filter(|w| w.message.contains("roof")).collect();
    *say += &format!("  PROBE roof warnings {} of {} in {ms} ms\n", roofs.len(), w.len());
    for w in roofs.iter().take(10) {
        *say += &format!("  PROBE   {} {}: {}\n", w.table, w.id, w.message);
    }
}

/// What the automatic clash check finds today and with floors, roofs and beams added.
fn clashes(m: &Model, say: &mut String) {
    let wide = ClashParams {
        a: ClashSide::cats(&["wall", "column", "beam", "slab", "roof"]),
        b: ClashSide::cats(&["wall", "column", "beam", "slab", "roof"]),
        ..ClashParams::default()
    };
    for (name, params) in [("today", ClashParams::structure()), ("wide", wide)] {
        let t = Instant::now();
        let hits = match m.clash_find(&params) {
            Ok(h) => h,
            Err(e) => {
                *say += &format!("  PROBE clash {name} failed: {e:?}\n");
                continue;
            }
        };
        let mut pairs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for h in &hits {
            let one = format!("{}#{}/{}#{} {:.3}", h.a.0, h.a.1, h.b.0, h.b.1, h.volume);
            pairs.entry(format!("{}-{}", h.a.0, h.b.0)).or_default().push(one);
        }
        *say += &format!("  PROBE clash {name} {} in {} ms\n", hits.len(), t.elapsed().as_millis());
        for (pair, list) in pairs {
            *say += &format!("  PROBE   {pair} x{}: {}\n", list.len(), list[..list.len().min(3)].join("; "));
        }
    }
}

#[test]
fn probe() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/");
    let dir = std::env::temp_dir().join(format!("ddc-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut jobs: Vec<(String, Option<String>)> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|n| n.ends_with(".lua"))
        .map(|n| (n, None))
        .collect();
    jobs.sort();
    for (f, p) in [
        ("gearbox/gearbox", None),
        ("plant/plant_room", None),
        ("plant/plant_room", Some("scene=1")),
        ("steel/steel_hall", Some("scene=1")),
        ("steel/steel_hall", Some("scene=3")),
        ("timber/timber_hall", Some("scene=hall")),
        ("timber/timber_hall", Some("scene=node")),
        ("timber/timber_hall", Some("scene=exploded")),
        ("tower/tower", Some("view=tower")),
        ("tower/tower", Some("view=joint")),
    ] {
        jobs.push((format!("showcase/{f}.lua"), p.map(str::to_string)));
    }
    let mut say = String::new();
    for (i, (script, param)) in jobs.iter().enumerate() {
        let file = dir.join(format!("m{i}.ddc"));
        let file = file.to_str().unwrap();
        let script_path = format!("{root}{script}");
        let mut args = vec!["run", "--new", &script_path, "--out", file, "--quiet"];
        if let Some(p) = param {
            args.extend(["--param", p]);
        }
        let t = Instant::now();
        let (out, code) = ddc(&args);
        say += &format!("PROBE {script} {param:?} run {code} {} s\n", t.elapsed().as_secs());
        if code != 0 {
            say += &format!("  PROBE {}\n", out.chars().take(400).collect::<String>());
            continue;
        }
        let m = Model::open(file).unwrap();
        roof_warnings(&m, &mut say);
        clashes(&m, &mut say);
        let t = Instant::now();
        let (out, _) = ddc(&["check", file, "--json", "--quiet"]);
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) else {
            say += "  PROBE check gave no json\n";
            continue;
        };
        say += &format!("  PROBE check {} {} s\n", v["counts"], t.elapsed().as_secs());
        let mut kinds: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in v["findings"].as_array().into_iter().flatten() {
            let kind = format!("{} {}", f["severity"].as_str().unwrap_or(""), f["message"].as_str().unwrap_or(""));
            let names: Vec<String> = f["elements"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    let e = e.as_str()?;
                    let (table, id) = e.trim_matches(['(', ')']).split_once(", ")?;
                    let table = table.trim_matches('"');
                    let name: Option<String> = m
                        .sql()
                        .query_row(&format!("SELECT name FROM \"{table}\" WHERE id={id}"), [], |r| r.get(0))
                        .ok();
                    Some(name.unwrap_or_else(|| e.to_string()))
                })
                .collect();
            kinds.entry(kind).or_default().push(names.join(" + "));
        }
        for (kind, list) in kinds {
            let first: Vec<&str> = list.iter().take(20).map(String::as_str).collect();
            say += &format!("  PROBE {kind} x{}: {}\n", list.len(), first.join("; "));
        }
    }

    for brief in ["apartment_block", "apartment_block_structure", "apartment_block_services"] {
        let file = dir.join(format!("{brief}.ddc"));
        let file = file.to_str().unwrap();
        let (out, code) = ddc(&["gen", "--brief", &format!("{root}{brief}.json"), "--out", file, "--quiet"]);
        say += &format!("PROBE gen {brief} {code}\n");
        if code != 0 {
            say += &format!("  PROBE {}\n", out.chars().take(400).collect::<String>());
            continue;
        }
        let m = Model::open(file).unwrap();
        roof_warnings(&m, &mut say);
        clashes(&m, &mut say);
        let (out, _) = ddc(&["check", file, "--json", "--quiet"]);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
        let floating: Vec<String> = v["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["message"] == "ai.realism.floating")
            .map(|f| f["elements"].to_string())
            .collect();
        say += &format!("  PROBE check {} floating {}: {}\n", v["counts"], floating.len(), floating[..floating.len().min(10)].join("; "));
    }

    // 100 gable houses in a row: 400 walls under 100 roofs, for the time of the warnings
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.2)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.3)]).unwrap();
    for h in 0..100 {
        let x = f64::from(h) * 14.0;
        let ring = vec![(x, 0.0), (x + 10.0, 0.0), (x + 10.0, 8.0), (x, 8.0)];
        for i in 0..4 {
            let spec = WallSpec { a: ring[i], b: ring[(i + 1) % 4], level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            m.add_wall(&spec).unwrap();
        }
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    }
    say += "PROBE 100 houses\n";
    roof_warnings(&m, &mut say);
    clashes(&m, &mut say);
    panic!("{say}");
}
