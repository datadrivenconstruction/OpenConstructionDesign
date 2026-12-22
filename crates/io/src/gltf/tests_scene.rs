// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a DCC importer needs: materials with a texture, camera, sun, names and ids, instancing.
//! The .glb is parsed back with an independent structural check (chunks, accessor bounds,
//! index ranges); it is not a decode by a third-party validator.

use super::*;
use serde_json::{json, Value};

const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}

fn split(bytes: &[u8]) -> (Value, Vec<u8>) {
    assert_eq!(&bytes[0..4], b"glTF");
    assert_eq!(u32_at(bytes, 8), bytes.len());
    let jl = u32_at(bytes, 12);
    let json: Value = serde_json::from_slice(&bytes[20..20 + jl]).unwrap();
    let at = 20 + jl;
    let bin = if at < bytes.len() {
        let bl = u32_at(bytes, at);
        bytes[at + 8..at + 8 + bl].to_vec()
    } else {
        vec![]
    };
    (json, bin)
}

fn arr<'a>(j: &'a Value, k: &str) -> &'a [Value] {
    j[k].as_array().map_or(&[], |v| v.as_slice())
}

/// Every view inside the buffer, every accessor inside its view, every index in range.
fn bounds(j: &Value, bin: &[u8]) {
    let blen = j["buffers"][0]["byteLength"].as_u64().unwrap_or(0) as usize;
    assert!(blen <= bin.len() && bin.len() - blen < 4);
    for v in arr(j, "bufferViews") {
        let (o, l) = (v["byteOffset"].as_u64().unwrap_or(0), v["byteLength"].as_u64().unwrap());
        assert!((o + l) as usize <= blen, "view past buffer: {v}");
    }
    for a in arr(j, "accessors") {
        let v = &j["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let comps = match a["type"].as_str().unwrap() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            t => panic!("type {t}"),
        };
        let need = a["count"].as_u64().unwrap() * comps * 4;
        assert!(need <= v["byteLength"].as_u64().unwrap(), "accessor past view: {a}");
        if a["componentType"] == 5125 && v["target"] == 34963 {
            let o = v["byteOffset"].as_u64().unwrap() as usize;
            let max = (0..a["count"].as_u64().unwrap() as usize)
                .map(|i| u32_at(bin, o + 4 * i))
                .max()
                .unwrap();
            let pos = arr(j, "meshes")
                .iter()
                .flat_map(|m| arr(m, "primitives"))
                .find(|p| j["accessors"][p["indices"].as_u64().unwrap() as usize] == *a)
                .map(|p| j["accessors"][p["attributes"]["POSITION"].as_u64().unwrap() as usize]["count"].as_u64().unwrap() as usize);
            assert!(max < pos.unwrap());
        }
    }
    for n in arr(j, "nodes") {
        if let Some(m) = n["mesh"].as_u64() {
            assert!((m as usize) < arr(j, "meshes").len());
        }
    }
}

fn cube(o: [f32; 3], s: f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let p = (0..8u32)
        .map(|i| {
            [
                o[0] + s * (i & 1) as f32,
                o[1] + s * ((i >> 1) & 1) as f32,
                o[2] + s * ((i >> 2) & 1) as f32,
            ]
        })
        .collect();
    let t = vec![
        [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
        [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
    ];
    (p, t)
}

fn uvs8() -> Vec<[f32; 2]> {
    (0..8).map(|i| [(i & 1) as f32, ((i >> 1) & 1) as f32]).collect()
}

fn camera() -> Camera {
    Camera {
        name: "View".into(),
        eye: [10.0, 0.0, 0.0],
        target: [0.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        yfov: 0.8,
        aspect: Some(1.5),
        znear: 0.1,
        zfar: 500.0,
        ortho_half_height: None,
    }
}

fn render_scene() -> Scene {
    let mut s = Scene::new("Haus");
    let wall = s.material_pbr("wall", [0.8, 0.8, 0.75, 1.0], 0.0, 0.9, None, json!({"category": "wall"}));
    let steel = s.material_pbr("steel", [0.6, 0.6, 0.65, 1.0], 1.0, 0.3, None, Value::Null);
    let glass = s.material_pbr("glass", [0.7, 0.8, 0.9, 0.3], 0.0, 0.05, Some(1.5), Value::Null);
    assert!(s.set_texture(wall, PNG.to_vec()));
    assert!(s.set_texture(steel, PNG.to_vec()));
    for i in 0..4 {
        let (p, t) = cube([2.0 * i as f32, 0.0, 0.0], 1.0);
        s.add_part_uv(&format!("Wall {i}"), wall, &p, &t, &uvs8(), json!({"id": 100 + i, "table": "wall"})).unwrap();
    }
    let (p, t) = cube([0.0, 5.0, 0.0], 0.5);
    s.add_part("Beam", steel, &p, &t, json!({"id": 7})).unwrap();
    let (p, t) = cube([0.0, 9.0, 0.0], 0.2);
    s.add_part("Pane", glass, &p, &t, Value::Null).unwrap();
    s.camera = Some(camera());
    s.sun = Some(Sun { to_sun: [0.0, 0.0, 1.0], color: [1.0, 0.96, 0.9], lux: 3.0 });
    s
}

fn col(m: &Value, c: usize) -> Vec<f64> {
    (0..3).map(|k| m[4 * c + k].as_f64().unwrap()).collect()
}

#[test]
fn materials_texture_camera_sun_and_names_are_written() {
    let (j, bin) = split(&write_glb(&render_scene()).unwrap());
    bounds(&j, &bin);
    assert_eq!(arr(&j, "materials").len(), 3);
    assert_eq!(arr(&j, "images").len(), 1, "equal image bytes are stored once");
    assert_eq!(arr(&j, "images")[0]["mimeType"], "image/png");
    let m = &j["materials"][0]["pbrMetallicRoughness"];
    assert_eq!(m["baseColorTexture"]["index"], 0);
    assert_eq!(j["materials"][1]["pbrMetallicRoughness"]["metallicFactor"], 1.0);
    assert_eq!(j["materials"][2]["alphaMode"], "BLEND");
    // UVs only on the textured meshes
    let with_uv = arr(&j, "meshes").iter().filter(|m| m["primitives"][0]["attributes"]["TEXCOORD_0"].is_u64()).count();
    assert_eq!(with_uv, 1, "four equal walls share one mesh");
    // camera and sun nodes
    assert_eq!(arr(&j, "cameras").len(), 1);
    assert_eq!(j["cameras"][0]["perspective"]["aspectRatio"], 1.5);
    assert_eq!(j["extensions"]["KHR_lights_punctual"]["lights"][0]["type"], "directional");
    let used: Vec<&str> = arr(&j, "extensionsUsed").iter().map(|v| v.as_str().unwrap()).collect();
    assert!(used.contains(&"KHR_lights_punctual") && used.contains(&"KHR_materials_ior"));
    let nodes = arr(&j, "nodes");
    assert_eq!(nodes.iter().filter(|n| n["camera"].is_u64()).count(), 1);
    assert_eq!(nodes.iter().filter(|n| n["extensions"]["KHR_lights_punctual"].is_object()).count(), 1);
    // names and ids, metres, Y-up conversion at the root
    let wall2 = nodes.iter().find(|n| n["name"] == "Wall 2").unwrap();
    assert_eq!(wall2["extras"]["id"], 102);
    assert_eq!(j["scenes"][0]["extras"]["units"], "m");
    assert!((nodes[0]["rotation"][0].as_f64().unwrap() + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    // every node hangs below the root
    assert_eq!(nodes[0]["children"].as_array().unwrap().len(), nodes.len() - 1);
    // 4 walls + beam + pane = 6 element nodes on 3 meshes
    assert_eq!(nodes.iter().filter(|n| n["mesh"].is_u64()).count(), 6);
    assert_eq!(arr(&j, "meshes").len(), 3);
}

#[test]
fn camera_looks_at_the_target_in_model_axes() {
    let (j, _) = split(&write_glb(&render_scene()).unwrap());
    let n = arr(&j, "nodes").iter().find(|n| n["camera"].is_u64()).unwrap();
    let m = &n["matrix"];
    assert_eq!(col(m, 3), vec![10.0, 0.0, 0.0], "position is the eye");
    assert_eq!(col(m, 2), vec![1.0, 0.0, 0.0], "-Z axis looks to the target, so +Z is back");
    assert_eq!(col(m, 1), vec![0.0, 0.0, 1.0], "up stays up");
    assert_eq!(col(m, 0), vec![0.0, 1.0, 0.0]);
}

#[test]
fn camera_straight_down_and_ortho_stay_valid() {
    let mut s = render_scene();
    s.camera = Some(Camera { eye: [0.0, 0.0, 30.0], ortho_half_height: Some(12.0), ..camera() });
    let (j, _) = split(&write_glb(&s).unwrap());
    assert_eq!(j["cameras"][0]["type"], "orthographic");
    assert_eq!(j["cameras"][0]["orthographic"]["ymag"], 12.0);
    assert_eq!(j["cameras"][0]["orthographic"]["xmag"], 18.0);
    let n = arr(&j, "nodes").iter().find(|n| n["camera"].is_u64()).unwrap();
    let (x, z) = (col(&n["matrix"], 0), col(&n["matrix"], 2));
    assert_eq!(z, vec![0.0, 0.0, 1.0]);
    assert!((x.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-9, "no NaN frame at the pole");
}

#[test]
fn sun_node_points_its_minus_z_away_from_the_sun() {
    let (j, _) = split(&write_glb(&render_scene()).unwrap());
    let n = arr(&j, "nodes").iter().find(|n| n["name"] == "Sun").unwrap();
    assert_eq!(col(&n["matrix"], 2), vec![0.0, 0.0, 1.0]);
    assert_eq!(j["extensions"]["KHR_lights_punctual"]["lights"][0]["intensity"], 3.0);
}

#[test]
fn invalid_camera_sun_texture_and_uvs_are_refused() {
    let mut s = render_scene();
    s.camera = Some(Camera { eye: [0.0; 3], ..camera() });
    assert!(write_glb(&s).is_err(), "eye on the target");
    s.camera = Some(Camera { zfar: 0.05, ..camera() });
    assert!(write_glb(&s).is_err());
    s.camera = None;
    s.sun = Some(Sun { to_sun: [0.0; 3], color: [1.0; 3], lux: 1.0 });
    assert!(write_glb(&s).is_err());
    let mut s = Scene::new("x");
    let m = s.material("m", [1.0; 4], Value::Null);
    assert!(!s.set_texture(m, b"not an image".to_vec()));
    assert!(!s.set_texture(9, PNG.to_vec()));
    let (p, t) = cube([0.0; 3], 1.0);
    assert!(s.add_part_uv("a", m, &p, &t, &[[0.0, 0.0]], Value::Null).is_none());
    assert!(s.add_part_uv("a", m, &p, &t, &uvs8(), Value::Null).is_some());
}

fn many(n: usize) -> Scene {
    let mut s = Scene::new("Rows");
    let m = s.material("m", [0.5; 4], Value::Null);
    let (p, t) = cube([0.0; 3], 0.4);
    for i in 0..n {
        let shift: Vec<[f32; 3]> = p.iter().map(|v| [v[0] + 3.0 * i as f32, v[1], v[2]]).collect();
        s.add_part(&format!("Post {i}"), m, &shift, &t, json!({"id": i})).unwrap();
    }
    s
}

#[test]
fn gpu_instancing_keeps_ids_and_shrinks_the_file() {
    let s = many(500);
    let plain = write_glb(&s).unwrap();
    let inst = write_glb_with(&s, &Options { gpu_instancing: true }).unwrap();
    let (jp, _) = split(&plain);
    let (ji, bin) = split(&inst);
    bounds(&ji, &bin);
    assert_eq!(arr(&jp, "meshes").len(), 1);
    assert_eq!(arr(&jp, "nodes").len(), 501, "node reuse: 500 nodes on one mesh");
    assert_eq!(arr(&ji, "meshes").len(), 1);
    assert_eq!(arr(&ji, "nodes").len(), 2, "root plus one instanced node");
    let n = &ji["nodes"][1];
    let acc = n["extensions"]["EXT_mesh_gpu_instancing"]["attributes"]["TRANSLATION"].as_u64().unwrap();
    assert_eq!(ji["accessors"][acc as usize]["count"], 500);
    assert_eq!(n["extras"]["instances"].as_array().unwrap().len(), 500);
    assert_eq!(n["extras"]["instances"][499]["extras"]["id"], 499);
    assert!(arr(&ji, "extensionsUsed").iter().any(|v| v == "EXT_mesh_gpu_instancing"));
    assert_eq!(ji["extensionsRequired"], json!(["EXT_mesh_gpu_instancing"]));
    assert!(jp.get("extensionsRequired").is_none());
    assert!(inst.len() < plain.len(), "{} vs {}", inst.len(), plain.len());
    assert!(inst.len() < 80_000, "500 posts must stay small: {}", inst.len());
}

/// Column-major placement: a quarter turn about Z, `sx` along the turned x, moved to `x`.
fn turned(x: f32, sx: f32) -> [f32; 16] {
    [0.0, sx, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 0.0, 3.0, 1.0]
}

#[test]
fn turned_repeats_are_instanced_and_mirrored_ones_stay_nodes() {
    let mut s = Scene::new("Doors");
    let m = s.material("m", [0.5; 4], Value::Null);
    let (p, t) = cube([0.0; 3], 1.0);
    let places =
        [(turned(0.0, 1.0), Value::Null), (turned(4.0, 2.0), Value::Null), (turned(8.0, -1.0), Value::Null)];
    s.add_instances("door", m, &p, &t, &places);
    let (j, bin) = split(&write_glb_with(&s, &Options { gpu_instancing: true }).unwrap());
    bounds(&j, &bin);
    assert_eq!(arr(&j, "nodes").len(), 3, "root, the instanced pair, the mirrored one");
    let attrs = &j["nodes"][1]["extensions"]["EXT_mesh_gpu_instancing"]["attributes"];
    let floats = |name: &str| -> Vec<f32> {
        let a = &j["accessors"][attrs[name].as_u64().unwrap() as usize];
        let width = if a["type"] == "VEC4" { 4 } else { 3 };
        let v = &j["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let at = v["byteOffset"].as_u64().unwrap() as usize;
        (0..a["count"].as_u64().unwrap() as usize * width)
            .map(|i| f32::from_le_bytes(bin[at + 4 * i..at + 4 * i + 4].try_into().unwrap()))
            .collect()
    };
    assert_eq!(floats("TRANSLATION"), [0.0, 0.0, 3.0, 4.0, 0.0, 3.0]);
    assert_eq!(floats("SCALE"), [1.0, 1.0, 1.0, 2.0, 1.0, 1.0]);
    let q = floats("ROTATION");
    let h = std::f32::consts::FRAC_1_SQRT_2;
    for (got, want) in q.iter().zip([0.0, 0.0, h, h, 0.0, 0.0, h, h]) {
        assert!((got - want).abs() < 1e-6, "{q:?}");
    }
}

#[test]
fn a_lone_part_is_not_instanced_and_default_has_no_extension() {
    let s = many(1);
    let (j, _) = split(&write_glb_with(&s, &Options { gpu_instancing: true }).unwrap());
    assert!(j.get("extensionsUsed").is_none());
    assert_eq!(arr(&j, "nodes").len(), 2);
    let (j, _) = split(&write_glb(&many(3)).unwrap());
    assert!(j.get("extensionsUsed").is_none());
}

#[test]
fn gltf_text_still_round_trips_with_a_texture() {
    let text = write_gltf(&render_scene()).unwrap();
    let j: Value = serde_json::from_str(&text).unwrap();
    assert!(j["buffers"][0]["uri"].as_str().unwrap().starts_with("data:application/octet-stream;base64,"));
    assert_eq!(arr(&j, "images").len(), 1);
}
