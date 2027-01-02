// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc site`: GeoJSON and CityJSON context into a project, the georeference it brings, and the
//! map conversion in the IFC written afterwards.

use std::process::Command;

fn ddc(args: &[&str]) -> (String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_ddc")).env("DDC_NO_USER_NOTE", "1").args(args).output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into_owned(), o.status.code().unwrap_or(-1))
}

fn sample(name: &str) -> String {
    format!("{}/../io/src/site/samples/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-cli-site-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn geojson_into_a_new_project_then_ifc_carries_the_map_conversion() {
    let d = dir("geojson");
    let out = d.join("site.ddc");
    let (text, code) = ddc(&["site", &sample("blocks.geojson"), "--out", out.to_str().unwrap(), "--json", "--quiet"]);
    assert_eq!(code, 0, "{text}");
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(v["summary"].as_str().unwrap().contains("EPSG:32632"), "{text}");
    let ifc = d.join("site.ifc");
    let (t, c) = ddc(&["open", out.to_str().unwrap(), "--export", "ifc", ifc.to_str().unwrap(), "--quiet"]);
    assert_eq!(c, 0, "{t}");
    let body = std::fs::read_to_string(&ifc).unwrap();
    assert!(body.contains("IFCMAPCONVERSION") && body.contains("IFCPROJECTEDCRS") && body.contains("EPSG:32632"));
}

#[test]
fn cityjson_in_its_own_system_and_the_refusals() {
    let d = dir("city");
    let out = d.join("city.ddc");
    let (text, code) = ddc(&["site", &sample("lod2.city.json"), "--out", out.to_str().unwrap(), "--quiet"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("EPSG:25832"), "{text}");
    // never over an existing file, never over the input project
    let (_, code) = ddc(&["site", &sample("lod2.city.json"), "--out", out.to_str().unwrap(), "--quiet"]);
    assert_eq!(code, 2);
    let (_, code) = ddc(&["site", &sample("lod2.city.json"), "--project", out.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(code, 2);
    // a system that needs a datum grid is named, not guessed
    let o2 = d.join("rd.ddc");
    let (text, code) = ddc(&["site", &sample("lod2.city.json"), "--crs", "EPSG:28992", "--out", o2.to_str().unwrap(), "--quiet"]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("datum") && !o2.exists(), "{text}");
    let (_, code) = ddc(&["site", "--out", o2.to_str().unwrap()]);
    assert_eq!(code, 2);
}

#[test]
fn site_has_its_own_help() {
    let (out, code) = ddc(&["site", "--help"]);
    assert_eq!(code, 0);
    assert!(out.contains("ddc site <file") && out.contains("--crs"), "{out}");
}

#[test]
fn site_honours_the_setting_of_the_project() {
    let d = dir("kinds");
    let (base, out) = (d.join("base.ddc"), d.join("out.ddc"));
    let m = ddc_model::Model::open(":memory:").unwrap();
    m.set_ai_policy(ddc_model::access::KEY, &ddc_model::access::Kind::ALL.map(|k| k.code()).join(",")).unwrap();
    m.save_project_to(&base, &mut |_, _| Ok(())).unwrap();
    let sample = sample("blocks.geojson");
    let args = ["site", &sample, "--project", base.to_str().unwrap(), "--out", out.to_str().unwrap(), "--quiet"];
    let (text, code) = ddc(&args);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("may not change") && !out.exists(), "{text}");
    let (text, code) = ddc(&[&args[..], &["--ignore-ai-access"]].concat());
    assert_eq!(code, 0, "{text}");
}
