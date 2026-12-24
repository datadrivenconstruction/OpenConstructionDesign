// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! glTF 2.0 binary (.glb) export. Own writer, no dependencies beyond `serde_json`.
//!
//! The model is Z-up in metres; glTF is Y-up. One root node carries the -90° turn about X, so
//! vertex data stays in model axes and element extras keep model coordinates.
//! Parts that repeat (same shape up to a translation or a full matrix) share one mesh: the node
//! list grows, the buffer does not. Materials are per category; element ids and properties
//! travel in node `extras`. Optional: a camera, a sun (`KHR_lights_punctual`) and
//! `EXT_mesh_gpu_instancing` ([`Options::gpu_instancing`]). The writer can store textures; the
//! editor sends none.

use serde_json::Map;
/// Extras are plain JSON; callers without their own `serde_json` use these.
pub use serde_json::{json, Value};

/// JSON object for extras.
pub type Props = Map<String, Value>;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;

mod read;
pub use read::{read_bytes, read_file};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_scene;

/// Shapes closer than this (m) count as equal when looking for repeats.
const REPEAT_TOL: f32 = 1e-4;

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    /// Linear RGBA; alpha below 1 becomes `BLEND`.
    pub color: [f32; 4],
    /// 0 is a dielectric, 1 a bare metal.
    pub metallic: f32,
    pub roughness: f32,
    /// Index of refraction when it is not the default 1.5 (written as `KHR_materials_ior`).
    pub ior: Option<f32>,
    pub extras: Value,
    /// Base-colour image (PNG or JPEG bytes); needs `Mesh::uvs` to show.
    pub texture: Option<Texture>,
}

/// An encoded image, stored as is in the buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub mime: &'static str,
    pub data: Vec<u8>,
}

/// Camera in model axes (Z up, metres). Looks from `eye` to `target`.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub name: String,
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub up: [f32; 3],
    /// Vertical field of view, radians (perspective).
    pub yfov: f32,
    /// Width / height; 16:9 when `None`.
    pub aspect: Option<f32>,
    pub znear: f32,
    pub zfar: f32,
    /// Orthographic: half the frame height in metres (`yfov` is then unused).
    pub ortho_half_height: Option<f32>,
}

/// Directional light (`KHR_lights_punctual`).
#[derive(Clone, Debug, PartialEq)]
pub struct Sun {
    /// Direction from the model towards the sun, model axes.
    pub to_sun: [f32; 3],
    pub color: [f32; 3],
    /// Illuminance in lux, as the extension defines it.
    pub lux: f32,
}

/// Writer switches.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Parts that share a mesh and are placed by translation, rotation and positive scale become
    /// one node with `EXT_mesh_gpu_instancing`, which the file then requires; their names and extras move into `extras.instances`.
    /// Off by default: plain node reuse keeps one named node per element in every importer.
    pub gpu_instancing: bool,
}

#[derive(Clone, Debug)]
pub struct Mesh {
    /// Local coordinates (model axes, Z up).
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub material: usize,
    /// Material and number of triangles of each run; empty: all of `material`.
    pub split: Vec<(usize, usize)>,
    /// One per position, or empty. Without normals importers shade flat, as a building needs.
    pub uvs: Vec<[f32; 2]>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub mesh: usize,
    /// Column-major 4x4; `None` — translation only.
    pub matrix: Option<[f32; 16]>,
    pub translation: [f32; 3],
    pub extras: Value,
}

#[derive(Default, Debug)]
pub struct Scene {
    pub name: String,
    /// `asset.copyright`: credit of open map data in the model; empty: left out.
    pub copyright: String,
    pub materials: Vec<Material>,
    pub meshes: Vec<Mesh>,
    pub nodes: Vec<Node>,
    pub camera: Option<Camera>,
    pub sun: Option<Sun>,
    /// Where the coordinates above are measured from, in model axes: moves the root node, so large
    /// coordinates do not pass through f32.
    pub offset: [f64; 3],
    shapes: HashMap<u64, Vec<usize>>,
}

impl Scene {
    pub fn new(name: &str) -> Self {
        Scene {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Material by name (a repeated name returns the first one).
    pub fn material(&mut self, name: &str, color: [f32; 4], extras: Value) -> usize {
        self.material_pbr(name, color, 0.0, 0.85, None, extras)
    }

    /// As [`Scene::material`] with the metallic-roughness values and an optional refraction index.
    pub fn material_pbr(
        &mut self,
        name: &str,
        color: [f32; 4],
        metallic: f32,
        roughness: f32,
        ior: Option<f32>,
        extras: Value,
    ) -> usize {
        if let Some(i) = self.materials.iter().position(|m| m.name == name) {
            return i;
        }
        let unit = |v: f32, d: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { d };
        self.materials.push(Material {
            name: name.into(),
            color,
            metallic: unit(metallic, 0.0),
            roughness: unit(roughness, 0.85),
            ior: ior.filter(|v| v.is_finite() && (1.0..=3.0).contains(v)),
            extras,
            texture: None,
        });
        self.materials.len() - 1
    }

    /// Base-colour image for a material. `false` when the index is wrong or `data` is neither
    /// PNG nor JPEG.
    pub fn set_texture(&mut self, material: usize, data: Vec<u8>) -> bool {
        let mime = if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            "image/png"
        } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "image/jpeg"
        } else {
            return false;
        };
        match self.materials.get_mut(material) {
            Some(m) => {
                m.texture = Some(Texture { mime, data });
                true
            }
            None => false,
        }
    }

    /// A part at its model position. The mesh is stored relative to its bounding-box minimum;
    /// an equal shape already stored (same material, within `REPEAT_TOL`) is reused and only a
    /// node is added. Returns the node index, `None` for an empty or invalid part.
    pub fn add_part(
        &mut self,
        name: &str,
        material: usize,
        positions: &[[f32; 3]],
        triangles: &[[u32; 3]],
        extras: Value,
    ) -> Option<usize> {
        self.add_part_uv(name, material, positions, triangles, &[], extras)
    }

    /// As [`Scene::add_part`] with texture coordinates (one per position, or none).
    pub fn add_part_uv(
        &mut self,
        name: &str,
        material: usize,
        positions: &[[f32; 3]],
        triangles: &[[u32; 3]],
        uvs: &[[f32; 2]],
        extras: Value,
    ) -> Option<usize> {
        if material >= self.materials.len()
            || !valid_mesh(positions, triangles)
            || !valid_uvs(positions, uvs)
        {
            return None;
        }
        let mut origin = [f32::INFINITY; 3];
        for p in positions {
            for k in 0..3 {
                origin[k] = origin[k].min(p[k]);
            }
        }
        let local: Vec<[f32; 3]> = positions
            .iter()
            .map(|p| [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]])
            .collect();
        let key = shape_key(material, &local, triangles, uvs);
        let found = self.shapes.get(&key).and_then(|c| {
            c.iter()
                .copied()
                .find(|&i| same_shape(&self.meshes[i], material, &local, triangles, uvs))
        });
        let mesh = match found {
            Some(i) => i,
            None => {
                self.meshes.push(Mesh {
                    positions: local,
                    triangles: triangles.to_vec(),
                    material,
                    split: vec![],
                    uvs: uvs.to_vec(),
                });
                let i = self.meshes.len() - 1;
                self.shapes.entry(key).or_default().push(i);
                i
            }
        };
        self.nodes.push(Node {
            name: name.into(),
            mesh,
            matrix: None,
            translation: origin,
            extras,
        });
        Some(self.nodes.len() - 1)
    }

    /// One mesh placed many times (`placements`: column-major matrix and node extras).
    /// Returns the number of nodes added.
    pub fn add_instances(
        &mut self,
        name: &str,
        material: usize,
        positions: &[[f32; 3]],
        triangles: &[[u32; 3]],
        placements: &[([f32; 16], Value)],
    ) -> usize {
        if material >= self.materials.len() || !valid_mesh(positions, triangles) {
            return 0;
        }
        self.meshes.push(Mesh {
            positions: positions.to_vec(),
            triangles: triangles.to_vec(),
            material,
            split: vec![],
            uvs: vec![],
        });
        let mesh = self.meshes.len() - 1;
        for (m, extras) in placements {
            self.nodes.push(Node {
                name: name.into(),
                mesh,
                matrix: Some(*m),
                translation: [0.0; 3],
                extras: extras.clone(),
            });
        }
        placements.len()
    }

    /// [`Scene::add_instances`] for a body of parts in materials of their own: `split` gives the
    /// material and the number of triangles of each run, in order; `material` is of the whole.
    pub fn add_split_instances(
        &mut self,
        name: &str,
        material: usize,
        (positions, triangles): (&[[f32; 3]], &[[u32; 3]]),
        split: Vec<(usize, usize)>,
        placements: &[([f32; 16], Value)],
    ) -> usize {
        let n = self.add_instances(name, material, positions, triangles, placements);
        let fits = split.iter().all(|s| s.0 < self.materials.len()) && split.iter().map(|s| s.1).sum::<usize>() == triangles.len();
        if let Some(m) = self.meshes.last_mut().filter(|_| n > 0 && fits) {
            m.split = split;
        }
        n
    }

    /// Triangles over all nodes (shared meshes count once per node).
    pub fn triangle_count(&self) -> usize {
        self.nodes
            .iter()
            .map(|n| self.meshes[n.mesh].triangles.len())
            .sum()
    }
}

fn valid_mesh(p: &[[f32; 3]], t: &[[u32; 3]]) -> bool {
    !p.is_empty()
        && !t.is_empty()
        && p.iter().all(|v| v.iter().all(|c| c.is_finite()))
        && t.iter().all(|f| f.iter().all(|&i| (i as usize) < p.len()))
}

fn valid_uvs(p: &[[f32; 3]], uvs: &[[f32; 2]]) -> bool {
    uvs.is_empty() || (uvs.len() == p.len() && uvs.iter().all(|u| u.iter().all(|c| c.is_finite())))
}

fn q(v: f32) -> i64 {
    (v / REPEAT_TOL).round() as i64
}

fn shape_key(material: usize, local: &[[f32; 3]], tris: &[[u32; 3]], uvs: &[[f32; 2]]) -> u64 {
    let mut h = DefaultHasher::new();
    material.hash(&mut h);
    local.len().hash(&mut h);
    tris.hash(&mut h);
    for u in uvs {
        u[0].to_bits().hash(&mut h);
        u[1].to_bits().hash(&mut h);
    }
    for p in local {
        for c in p {
            q(*c).hash(&mut h);
        }
    }
    h.finish()
}

fn same_shape(m: &Mesh, material: usize, local: &[[f32; 3]], tris: &[[u32; 3]], uvs: &[[f32; 2]]) -> bool {
    m.material == material
        && m.uvs == uvs
        && m.triangles == tris
        && m.positions.len() == local.len()
        && m.positions
            .iter()
            .zip(local)
            .all(|(a, b)| (0..3).all(|k| q(a[k]) == q(b[k])))
}

fn push_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn pad4(v: &mut Vec<u8>, byte: u8) {
    while v.len() % 4 != 0 {
        v.push(byte);
    }
}

fn num(v: f32) -> Value {
    json!(f64::from(v))
}

type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: V3) -> Option<V3> {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    (l.is_finite() && l > 1e-6).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

/// Right-handed frame whose z axis is `z`; x comes from `up` (or a fallback when parallel).
fn frame(z: V3, up: V3) -> Option<(V3, V3, V3)> {
    let z = unit(z)?;
    let x = [up, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]]
        .into_iter()
        .find_map(|u| unit(cross(u, z)))?;
    Some((x, cross(z, x), z))
}

fn frame_matrix(x: V3, y: V3, z: V3, t: V3) -> [f32; 16] {
    [
        x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, t[0], t[1], t[2], 1.0,
    ]
}

type Trs = ([f32; 3], [f32; 4], [f32; 3]);

/// A node's placement as translation, rotation quaternion and scale, when that is exact;
/// `None` for mirrored, sheared or projective matrices.
fn trs(n: &Node) -> Option<Trs> {
    let Some(m) = n.matrix else {
        return Some((n.translation, [0.0, 0.0, 0.0, 1.0], [1.0; 3]));
    };
    if [m[3], m[7], m[11]] != [0.0; 3] || m[15] != 1.0 {
        return None;
    }
    let cols = [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]];
    let scale = cols.map(|c| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt());
    if scale.iter().any(|s| !(s.is_finite() && *s > 1e-6)) {
        return None;
    }
    let [x, y, z] = [0, 1, 2].map(|i| cols[i].map(|v| v / scale[i]));
    let dot = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    if dot(x, y).abs() > 1e-5 || dot(y, z).abs() > 1e-5 || dot(z, x).abs() > 1e-5 {
        return None;
    }
    if dot(x, cross(y, z)) < 0.0 {
        return None;
    }
    // the largest of the four components first: no division by a small number
    let t = [
        1.0 + x[0] - y[1] - z[2],
        1.0 - x[0] + y[1] - z[2],
        1.0 - x[0] - y[1] + z[2],
        1.0 + x[0] + y[1] + z[2],
    ];
    let k = (0..4).fold(3, |a, i| if t[i] > t[a] { i } else { a });
    let r = t[k].max(0.0).sqrt() * 2.0;
    let q = match k {
        0 => [r / 4.0, (x[1] + y[0]) / r, (z[0] + x[2]) / r, (y[2] - z[1]) / r],
        1 => [(x[1] + y[0]) / r, r / 4.0, (y[2] + z[1]) / r, (z[0] - x[2]) / r],
        2 => [(z[0] + x[2]) / r, (y[2] + z[1]) / r, r / 4.0, (x[1] - y[0]) / r],
        _ => [(y[2] - z[1]) / r, (z[0] - x[2]) / r, (x[1] - y[0]) / r, r / 4.0],
    };
    Some(([m[12], m[13], m[14]], q, scale))
}

fn check(scene: &Scene) -> Result<(), String> {
    for (i, m) in scene.meshes.iter().enumerate() {
        if m.material >= scene.materials.len()
            || !valid_mesh(&m.positions, &m.triangles)
            || !valid_uvs(&m.positions, &m.uvs)
        {
            return Err(format!("gltf: mesh {i} is invalid"));
        }
    }
    if let Some(n) = scene.nodes.iter().find(|n| {
        n.mesh >= scene.meshes.len()
            || n.translation.iter().any(|v| !v.is_finite())
            || n.matrix.is_some_and(|m| m.iter().any(|v| !v.is_finite()))
    }) {
        return Err(format!("gltf: node '{}' is invalid", n.name));
    }
    if let Some(c) = &scene.camera {
        let ok = c.eye.iter().chain(&c.target).chain(&c.up).all(|v| v.is_finite())
            && c.znear.is_finite()
            && c.znear > 0.0
            && c.zfar.is_finite()
            && c.zfar > c.znear
            && !c.aspect.is_some_and(|a| !(a.is_finite() && a > 0.0))
            && match c.ortho_half_height {
                Some(h) => h.is_finite() && h > 0.0,
                None => c.yfov.is_finite() && c.yfov > 0.0 && c.yfov < std::f32::consts::PI,
            }
            && unit(sub(c.eye, c.target)).is_some();
        if !ok {
            return Err("gltf: camera is invalid".into());
        }
    }
    if let Some(s) = &scene.sun {
        let ok = s.to_sun.iter().chain(&s.color).all(|v| v.is_finite())
            && s.lux.is_finite()
            && s.lux >= 0.0
            && unit(s.to_sun).is_some();
        if !ok {
            return Err("gltf: sun is invalid".into());
        }
    }
    Ok(())
}

/// The scene as a `.glb` byte vector.
pub fn write_glb(scene: &Scene) -> Result<Vec<u8>, String> {
    write_glb_with(scene, &Options::default())
}

/// [`write_glb`] with switches.
pub fn write_glb_with(scene: &Scene, opts: &Options) -> Result<Vec<u8>, String> {
    check(scene)?;
    let mut used: Vec<&str> = vec![];
    let mut bin: Vec<u8> = vec![];
    let (mut views, mut accessors, mut meshes) = (vec![], vec![], vec![]);
    for m in &scene.meshes {
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        let start = bin.len();
        for p in &m.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
                push_f32(&mut bin, p[k]);
            }
        }
        views.push(
            json!({"buffer": 0, "byteOffset": start, "byteLength": bin.len() - start,
            "target": 34962}),
        );
        accessors.push(json!({"bufferView": views.len() - 1, "componentType": 5126,
            "count": m.positions.len(), "type": "VEC3",
            "min": lo.map(num), "max": hi.map(num)}));
        let pos_acc = accessors.len() - 1;
        let mut attrs = json!({"POSITION": pos_acc});
        if !m.uvs.is_empty() {
            let start = bin.len();
            for u in &m.uvs {
                push_f32(&mut bin, u[0]);
                push_f32(&mut bin, u[1]);
            }
            views.push(
                json!({"buffer": 0, "byteOffset": start, "byteLength": bin.len() - start,
                "target": 34962}),
            );
            accessors.push(json!({"bufferView": views.len() - 1, "componentType": 5126,
                "count": m.uvs.len(), "type": "VEC2"}));
            attrs["TEXCOORD_0"] = json!(accessors.len() - 1);
        }
        let start = bin.len();
        for t in &m.triangles {
            for i in t {
                bin.extend_from_slice(&i.to_le_bytes());
            }
        }
        views.push(
            json!({"buffer": 0, "byteOffset": start, "byteLength": bin.len() - start,
            "target": 34963}),
        );
        let whole = [(m.material, m.triangles.len())];
        let mut at = 0;
        let mut prims = vec![];
        for (material, n) in if m.split.is_empty() { &whole[..] } else { &m.split[..] } {
            let mut a = json!({"bufferView": views.len() - 1, "componentType": 5125,
                "count": n * 3, "type": "SCALAR"});
            if at > 0 {
                a["byteOffset"] = json!(at * 12);
            }
            accessors.push(a);
            prims.push(json!({"attributes": attrs.clone(),
                "indices": accessors.len() - 1, "material": material, "mode": 4}));
            at += n;
        }
        meshes.push(json!({"primitives": prims}));
    }

    // images: equal bytes are stored once
    let (mut images, mut textures): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
    let mut stored: Vec<&Texture> = vec![];
    let mut tex_of: Vec<Option<usize>> = vec![];
    for m in &scene.materials {
        tex_of.push(m.texture.as_ref().map(|t| {
            stored.iter().position(|s| *s == t).unwrap_or_else(|| {
                pad4(&mut bin, 0);
                views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": t.data.len()}));
                bin.extend_from_slice(&t.data);
                pad4(&mut bin, 0);
                images.push(json!({"bufferView": views.len() - 1, "mimeType": t.mime}));
                textures.push(json!({"source": images.len() - 1, "sampler": 0}));
                stored.push(t);
                stored.len() - 1
            })
        }));
    }

    let materials: Vec<Value> = scene
        .materials
        .iter()
        .zip(&tex_of)
        .map(|(m, tex)| {
            let mode = if m.color[3] < 1.0 { "BLEND" } else { "OPAQUE" };
            let mut o = json!({"name": m.name,
                "pbrMetallicRoughness": {"baseColorFactor": m.color.map(num),
                    "metallicFactor": num(m.metallic), "roughnessFactor": num(m.roughness)},
                "alphaMode": mode,
                "doubleSided": true});
            if let Some(t) = tex {
                o["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": t});
            }
            if let Some(ior) = m.ior {
                o["extensions"] = json!({"KHR_materials_ior": {"ior": num(ior)}});
                if !used.contains(&"KHR_materials_ior") {
                    used.push("KHR_materials_ior");
                }
            }
            if !m.extras.is_null() {
                o["extras"] = m.extras.clone();
            }
            o
        })
        .collect();

    // node 0 turns Z-up into Y-up; everything else hangs below it
    let mut nodes = vec![json!({"name": "Z-up",
        "rotation": [-std::f64::consts::FRAC_1_SQRT_2, 0.0, 0.0, std::f64::consts::FRAC_1_SQRT_2]})];

    // repeats of one mesh that translation, rotation and scale can place become one instanced node
    let mut instanced = vec![false; scene.nodes.len()];
    if opts.gpu_instancing {
        let mut groups: HashMap<usize, Vec<(usize, Trs)>> = HashMap::new();
        for (i, n) in scene.nodes.iter().enumerate() {
            if let Some(t) = trs(n) {
                groups.entry(n.mesh).or_default().push((i, t));
            }
        }
        let mut order: Vec<_> = groups.into_iter().filter(|(_, g)| g.len() >= 2).collect();
        order.sort_unstable_by_key(|g| g.0);
        for (mesh, g) in order {
            let mut attribute = |values: Vec<f32>, kind: &str| {
                let start = bin.len();
                for v in values {
                    push_f32(&mut bin, v);
                }
                views.push(json!({"buffer": 0, "byteOffset": start, "byteLength": bin.len() - start}));
                accessors.push(json!({"bufferView": views.len() - 1, "componentType": 5126,
                    "count": g.len(), "type": kind}));
                accessors.len() - 1
            };
            let at = attribute(g.iter().flat_map(|(_, t)| t.0).collect(), "VEC3");
            let mut attrs = json!({"TRANSLATION": at});
            if g.iter().any(|(_, t)| t.1 != [0.0, 0.0, 0.0, 1.0]) {
                attrs["ROTATION"] = json!(attribute(g.iter().flat_map(|(_, t)| t.1).collect(), "VEC4"));
            }
            if g.iter().any(|(_, t)| t.2 != [1.0; 3]) {
                attrs["SCALE"] = json!(attribute(g.iter().flat_map(|(_, t)| t.2).collect(), "VEC3"));
            }
            for &(i, _) in &g {
                instanced[i] = true;
            }
            let list: Vec<Value> = g
                .iter()
                .map(|&(i, _)| {
                    let n = &scene.nodes[i];
                    let mut o = json!({"name": n.name});
                    if !n.extras.is_null() {
                        o["extras"] = n.extras.clone();
                    }
                    o
                })
                .collect();
            nodes.push(json!({"name": scene.nodes[g[0].0].name, "mesh": mesh,
                "extensions": {"EXT_mesh_gpu_instancing": {"attributes": attrs}},
                "extras": {"instances": list}}));
            used.push("EXT_mesh_gpu_instancing");
            used.dedup();
        }
    }
    for (i, n) in scene.nodes.iter().enumerate() {
        if instanced[i] {
            continue;
        }
        let mut o = Map::new();
        o.insert("name".into(), json!(n.name));
        o.insert("mesh".into(), json!(n.mesh));
        match n.matrix {
            Some(m) => {
                o.insert("matrix".into(), json!(m.map(num)));
            }
            None if n.translation != [0.0; 3] => {
                o.insert("translation".into(), json!(n.translation.map(num)));
            }
            None => {}
        }
        if !n.extras.is_null() {
            o.insert("extras".into(), n.extras.clone());
        }
        nodes.push(Value::Object(o));
    }

    let mut cameras = vec![];
    if let Some(c) = &scene.camera {
        let (x, y, z) = frame(sub(c.eye, c.target), c.up).ok_or("gltf: camera is invalid")?;
        let aspect = f64::from(c.aspect.unwrap_or(16.0 / 9.0));
        cameras.push(match c.ortho_half_height {
            Some(h) => json!({"type": "orthographic", "name": c.name, "orthographic": {
                "xmag": f64::from(h) * aspect, "ymag": num(h),
                "znear": num(c.znear), "zfar": num(c.zfar)}}),
            None => json!({"type": "perspective", "name": c.name, "perspective": {
                "yfov": num(c.yfov), "aspectRatio": aspect,
                "znear": num(c.znear), "zfar": num(c.zfar)}}),
        });
        nodes.push(json!({"name": c.name, "camera": 0,
            "matrix": frame_matrix(x, y, z, c.eye).map(num)}));
    }
    let mut lights = vec![];
    if let Some(s) = &scene.sun {
        let (x, y, z) = frame(s.to_sun, [0.0, 0.0, 1.0]).ok_or("gltf: sun is invalid")?;
        lights.push(json!({"type": "directional", "name": "Sun",
            "color": s.color.map(num), "intensity": num(s.lux)}));
        nodes.push(json!({"name": "Sun", "matrix": frame_matrix(x, y, z, [0.0; 3]).map(num),
            "extensions": {"KHR_lights_punctual": {"light": 0}}}));
        used.push("KHR_lights_punctual");
    }
    if scene.offset != [0.0; 3] {
        // the root is turned about X: model (x, y, z) is (x, z, -y) out here
        let [x, y, z] = scene.offset;
        nodes[0]["translation"] = json!([x, z, -y]);
    }
    if nodes.len() > 1 {
        nodes[0]["children"] = json!((1..nodes.len()).collect::<Vec<_>>());
    }

    let mut root = json!({
        "asset": {"version": "2.0", "generator": "OpenConstructionDesign"},
        "scene": 0,
        "scenes": [{"name": scene.name, "nodes": [0], "extras": {"units": "m", "up": "Z"}}],
        "nodes": nodes,
    });
    if !scene.copyright.is_empty() {
        root["asset"]["copyright"] = json!(scene.copyright);
    }
    if !used.is_empty() {
        root["extensionsUsed"] = json!(used);
    }
    // without the extension a reader would draw one copy at the origin: it has to refuse instead
    if used.contains(&"EXT_mesh_gpu_instancing") {
        root["extensionsRequired"] = json!(["EXT_mesh_gpu_instancing"]);
    }
    if !lights.is_empty() {
        root["extensions"] = json!({"KHR_lights_punctual": {"lights": lights}});
    }
    if !cameras.is_empty() {
        root["cameras"] = Value::Array(cameras);
    }
    if !materials.is_empty() {
        root["materials"] = Value::Array(materials);
    }
    if !images.is_empty() {
        root["images"] = Value::Array(images);
        root["textures"] = Value::Array(textures);
        root["samplers"] =
            json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]);
    }
    if !meshes.is_empty() {
        root["meshes"] = Value::Array(meshes);
        root["accessors"] = Value::Array(accessors);
        root["bufferViews"] = Value::Array(views);
        root["buffers"] = json!([{"byteLength": bin.len()}]);
    }
    let mut js = serde_json::to_vec(&root).map_err(|e| format!("gltf: {e}"))?;
    pad4(&mut js, b' ');
    pad4(&mut bin, 0);

    let total = 12 + 8 + js.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let total32 = u32::try_from(total).map_err(|_| "gltf: scene is over 4 GiB".to_string())?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total32.to_le_bytes());
    out.extend_from_slice(&(js.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&js);
    if !bin.is_empty() {
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
    }
    Ok(out)
}

/// The scene as one `.gltf` JSON text, its buffer embedded as a base64 data URI.
pub fn write_gltf(scene: &Scene) -> Result<String, String> {
    let glb = write_glb(scene)?;
    let chunk = |at: usize| -> Option<(u32, &[u8])> {
        let len = u32::from_le_bytes(glb.get(at..at + 4)?.try_into().ok()?) as usize;
        let kind = u32::from_le_bytes(glb.get(at + 4..at + 8)?.try_into().ok()?);
        Some((kind, glb.get(at + 8..at + 8 + len)?))
    };
    let (_, js) = chunk(12).ok_or("gltf: no JSON chunk")?;
    let mut root: Value = serde_json::from_slice(js).map_err(|e| format!("gltf: {e}"))?;
    if let Some((_, bin)) = chunk(20 + js.len()) {
        // the chunk is padded to 4 bytes; the buffer is exactly its stated length
        let n = root["buffers"][0]["byteLength"].as_u64().unwrap_or(bin.len() as u64) as usize;
        let bin = bin.get(..n).ok_or("gltf: buffer is shorter than stated")?;
        let uri = format!(
            "data:application/octet-stream;base64,{}",
            crate::bridge::sig::b64_encode(bin)
        );
        root["buffers"][0]["uri"] = Value::String(uri);
    }
    serde_json::to_string(&root).map_err(|e| format!("gltf: {e}"))
}

/// Writes `scene` to `path` (.glb).
pub fn write_glb_file(scene: &Scene, path: &Path) -> Result<(), String> {
    let bytes = write_glb(scene)?;
    ddc_model::fs::write(path, bytes).map_err(|e| format!("gltf: {e}"))
}

/// [`write_glb_file`] with switches.
pub fn write_glb_file_with(scene: &Scene, path: &Path, opts: &Options) -> Result<(), String> {
    let bytes = write_glb_with(scene, opts)?;
    ddc_model::fs::write(path, bytes).map_err(|e| format!("gltf: {e}"))
}
