// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A script makes the ground as the topography element: patches, pads with cut and fill, and a
//! rerun that replaces it unless it was edited by hand.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ddc_model::Model;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-run-terrain-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(script: &Path, out: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ddc"))
        .args(["run", "--new", script.to_str().unwrap(), "--out", out.to_str().unwrap(), "--update", "--quiet"])
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn ground(high: f64, pad_at: &str) -> String {
    format!(
        "terrain{{name = 'shore', thickness = 2,
  points = {{vec3(0, 0, 0), vec3(40, 0, 0), vec3(40, 30, {high}), vec3(0, 30, {high})}},
  regions = {{{{name = 'beach', material = 'sand', outline = {{{{2, 2}}, {{38, 2}}, {{38, 6}}, {{2, 6}}}}}}}},
  pads = {{{{outline = {pad_at}, z = 1.5, slope = 1.5}}}}}}\n"
    )
}

const PAD: &str = "{{10, 10}, {20, 10}, {20, 20}, {10, 20}}";

fn terrains(file: &Path) -> Vec<i64> {
    let m = Model::open(file.to_str().unwrap()).unwrap();
    m.toposolids().unwrap().into_iter().map(|t| t.0).collect()
}

#[test]
fn a_script_makes_real_terrain_and_a_rerun_replaces_it() {
    let d = tmp("make");
    let (sc, out) = (d.join("ground.lua"), d.join("m.ddc"));
    std::fs::write(&sc, ground(3.0, PAD)).unwrap();
    let o = run(&sc, &out);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let ids = terrains(&out);
    assert_eq!(ids.len(), 1);
    {
        let m = Model::open(out.to_str().unwrap()).unwrap();
        let built = m.topo_built(ids[0]).unwrap();
        assert!(built.warnings.is_empty(), "{:?}", built.warnings);
        assert!(built.pads[0].cut > 1.0 && built.pads[0].fill > 1.0, "{:?}", built.pads);
        assert!(built.material.iter().any(|m| m.as_str() != built.material[0].as_str()), "the beach has its own material");
        assert!(m.solids(None).unwrap().is_empty(), "no ordinary bodies");
    }
    let o = run(&sc, &out);
    assert!(text(&o).contains("unchanged"), "{}", text(&o));

    std::fs::write(&sc, ground(4.0, PAD)).unwrap();
    let o = run(&sc, &out);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let again = terrains(&out);
    assert_eq!(again.len(), 1, "replaced, not doubled");
    let m = Model::open(out.to_str().unwrap()).unwrap();
    assert!(m.toposolid(again[0]).unwrap().points.iter().any(|p| p.2 == 4.0));
}

#[test]
fn a_terrain_edited_by_hand_is_kept() {
    let d = tmp("hand");
    let (sc, out) = (d.join("ground.lua"), d.join("m.ddc"));
    std::fs::write(&sc, ground(3.0, PAD)).unwrap();
    assert_eq!(run(&sc, &out).status.code(), Some(0));
    let id = terrains(&out)[0];
    {
        let mut m = Model::open(out.to_str().unwrap()).unwrap();
        m.move_topo_point(id, 0, (0.0, 0.0, -5.0)).unwrap();
    }
    std::fs::write(&sc, ground(4.0, PAD)).unwrap();
    let o = run(&sc, &out);
    assert!(text(&o).contains("kept as changed by hand (1): shore"), "{}", text(&o));
    assert_eq!(terrains(&out), [id]);
}

#[test]
fn a_pad_the_surface_cannot_take_is_refused() {
    let d = tmp("bad");
    let (sc, out) = (d.join("ground.lua"), d.join("m.ddc"));
    std::fs::write(&sc, ground(3.0, "{{10, 10}, {20, 20}, {20, 10}, {10, 20}}")).unwrap();
    let o = run(&sc, &out);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("pad"), "{}", text(&o));
    assert!(!out.exists());
}
