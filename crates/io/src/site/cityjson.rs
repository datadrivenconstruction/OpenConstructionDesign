// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! CityJSON 1.0, 1.1 and 2.0: city objects with Solid, MultiSolid, CompositeSolid, MultiSurface
//! and CompositeSurface geometry in LOD 1, 2 or more. One item per top-level object; its parts
//! and installations (children) join its body. The plan outline of an item is its downward faces
//! at the lowest level.

use super::{mesh::triangulate_face, Item, Kind, MeshData, Parsed};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_DEPTH: u32 = 8;
const MAX_PROPS: usize = 16;

type Ring = Vec<usize>;
type Surface = Vec<Ring>;

fn arr3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

fn ring(v: &Value) -> Option<Ring> {
    v.as_array()?.iter().map(|i| i.as_u64().map(|n| n as usize)).collect()
}

fn surface(v: &Value) -> Option<Surface> {
    let rings: Option<Surface> = v.as_array()?.iter().map(ring).collect();
    rings.filter(|r| !r.is_empty())
}

fn surfaces(v: &Value) -> Vec<Surface> {
    v.as_array().into_iter().flatten().filter_map(surface).collect()
}

fn lod_of(g: &Value) -> f64 {
    match &g["lod"] {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn kind_of(t: &str) -> Kind {
    match t {
        "Building" | "BuildingPart" | "BuildingInstallation" | "BuildingRoom" | "BuildingUnit" | "BuildingStorey" => Kind::Building,
        "Road" | "Railway" | "TransportSquare" | "TransportationSquare" | "Track" | "Waterway" => Kind::Road,
        "WaterBody" => Kind::Water,
        "PlantCover" | "SolitaryVegetationObject" => Kind::Green,
        _ => Kind::Other,
    }
}

/// What the walk over one top-level object and its children collects.
#[derive(Default)]
struct Acc {
    mesh: MeshData,
    vmap: HashMap<usize, u32>,
    /// (outer ring, unit normal) of every face, for the plan outline.
    faces: Vec<(Vec<[f64; 3]>, [f64; 3])>,
    lod: f64,
    bad: usize,
}

struct Doc<'a> {
    verts: Vec<[f64; 3]>,
    objs: &'a Map<String, Value>,
    max_lod: Option<f64>,
}

fn newell(r: &[[f64; 3]]) -> [f64; 3] {
    let n = r.len();
    let mut s = [0.0f64; 3];
    for i in 0..n {
        let (a, b) = (r[i], r[(i + 1) % n]);
        s[0] += (a[1] - b[1]) * (a[2] + b[2]);
        s[1] += (a[2] - b[2]) * (a[0] + b[0]);
        s[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    if l > 0.0 {
        [s[0] / l, s[1] / l, s[2] / l]
    } else {
        [0.0; 3]
    }
}

impl Doc<'_> {
    /// The geometries of the best level of detail: the highest one up to `max_lod`, or the
    /// lowest above it when the object has none up to it.
    fn best<'v>(&self, obj: &'v Value) -> Vec<&'v Value> {
        let all: Vec<&Value> = obj["geometry"].as_array().into_iter().flatten().collect();
        let pick = |f: &dyn Fn(f64) -> bool, high: bool| -> Option<f64> {
            let it = all.iter().map(|g| lod_of(g)).filter(|l| f(*l));
            if high {
                it.fold(None, |a: Option<f64>, l| Some(a.map_or(l, |a| a.max(l))))
            } else {
                it.fold(None, |a: Option<f64>, l| Some(a.map_or(l, |a| a.min(l))))
            }
        };
        let target = match self.max_lod {
            None => pick(&|_| true, true),
            Some(m) => pick(&|l| l <= m + 1e-9, true).or_else(|| pick(&|_| true, false)),
        };
        match target {
            Some(t) => all.into_iter().filter(|g| (lod_of(g) - t).abs() < 1e-9).collect(),
            None => vec![],
        }
    }

    fn vertex(&self, acc: &mut Acc, i: usize) -> u32 {
        if let Some(&k) = acc.vmap.get(&i) {
            return k;
        }
        let k = acc.mesh.p.len() as u32;
        acc.mesh.p.push(self.verts[i]);
        acc.vmap.insert(i, k);
        k
    }

    fn add_surface(&self, acc: &mut Acc, s: &Surface) {
        if s.iter().flatten().any(|&i| i >= self.verts.len()) {
            acc.bad += 1;
            return;
        }
        let rings: Vec<Vec<[f64; 3]>> = s.iter().map(|r| r.iter().map(|&i| self.verts[i]).collect()).collect();
        let ids: Vec<usize> = s.iter().flatten().copied().collect();
        match triangulate_face(&rings) {
            Some(tris) => {
                for t in tris {
                    let k = [self.vertex(acc, ids[t[0]]), self.vertex(acc, ids[t[1]]), self.vertex(acc, ids[t[2]])];
                    if k[0] != k[1] && k[1] != k[2] && k[0] != k[2] {
                        acc.mesh.t.push(k);
                    }
                }
                acc.faces.push((rings[0].clone(), newell(&rings[0])));
            }
            None => acc.bad += 1,
        }
    }

    fn add_shell(&self, acc: &mut Acc, shell: &[Surface], solid: bool) {
        let (t0, f0) = (acc.mesh.t.len(), acc.faces.len());
        for s in shell {
            self.add_surface(acc, s);
        }
        if !solid {
            return;
        }
        // an inward wound shell is turned around: normals and the volume must point out
        let vol: f64 = acc.mesh.t[t0..]
            .iter()
            .map(|t| {
                let (a, b, c) = (acc.mesh.p[t[0] as usize], acc.mesh.p[t[1] as usize], acc.mesh.p[t[2] as usize]);
                a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])
            })
            .sum();
        if vol < 0.0 {
            for t in &mut acc.mesh.t[t0..] {
                t.swap(1, 2);
            }
            for f in &mut acc.faces[f0..] {
                f.1 = [-f.1[0], -f.1[1], -f.1[2]];
            }
        }
    }

    fn add_geometry(&self, acc: &mut Acc, g: &Value) {
        let b = &g["boundaries"];
        match g["type"].as_str() {
            Some("MultiSurface") | Some("CompositeSurface") => self.add_shell(acc, &surfaces(b), false),
            Some("Solid") => {
                for shell in b.as_array().into_iter().flatten() {
                    self.add_shell(acc, &surfaces(shell), true);
                }
            }
            Some("MultiSolid") | Some("CompositeSolid") => {
                for solid in b.as_array().into_iter().flatten() {
                    for shell in solid.as_array().into_iter().flatten() {
                        self.add_shell(acc, &surfaces(shell), true);
                    }
                }
            }
            _ => acc.bad += 1,
        }
        acc.lod = acc.lod.max(lod_of(g));
    }

    fn walk(&self, id: &str, acc: &mut Acc, depth: u32, seen: &mut HashSet<String>) {
        if depth > MAX_DEPTH || !seen.insert(id.to_string()) {
            return;
        }
        let Some(obj) = self.objs.get(id) else {
            return;
        };
        for g in self.best(obj) {
            self.add_geometry(acc, g);
        }
        for c in obj["children"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            self.walk(c, acc, depth + 1, seen);
        }
    }
}

/// The plan outline of a body: its downward faces at the lowest level, else the bounding box.
fn outline(acc: &Acc, height: f64) -> Vec<Vec<[f64; 3]>> {
    let zmin = acc.mesh.p.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let slack = (0.05 * height).max(0.3);
    let down: Vec<Vec<[f64; 3]>> = acc
        .faces
        .iter()
        .filter(|(r, n)| n[2] < -0.9 && r.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min) <= zmin + slack)
        .map(|(r, _)| r.clone())
        .collect();
    if !down.is_empty() {
        return down;
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &acc.mesh.p {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    vec![vec![[lo[0], lo[1], zmin], [hi[0], lo[1], zmin], [hi[0], hi[1], zmin], [lo[0], hi[1], zmin]]]
}

/// Reads CityJSON. `max_lod` limits the level of detail used (an object keeps the best level up
/// to it); `None` takes the best level of every object.
pub fn parse_cityjson(bytes: &[u8], max_lod: Option<f64>) -> Result<Parsed, String> {
    let v: Value = serde_json::from_slice(super::strip_bom(bytes)).map_err(|e| format!("CityJSON: {e}"))?;
    if v["type"].as_str() != Some("CityJSON") {
        return Err("CityJSON: the type is not CityJSON".into());
    }
    let version = v["version"].as_str().unwrap_or("");
    if !(version.starts_with("1.") || version.starts_with("2.")) {
        return Err(format!("CityJSON: version `{version}` is not supported (1.0, 1.1 and 2.0 are)"));
    }
    let scale = arr3(&v["transform"]["scale"]).unwrap_or([1.0; 3]);
    let tr = arr3(&v["transform"]["translate"]).unwrap_or([0.0; 3]);
    let raw = v["vertices"].as_array().ok_or("CityJSON: no vertices")?;
    let verts: Vec<[f64; 3]> = raw
        .iter()
        .map(|p| arr3(p).map(|a| [a[0] * scale[0] + tr[0], a[1] * scale[1] + tr[1], a[2] * scale[2] + tr[2]]))
        .collect::<Option<_>>()
        .ok_or("CityJSON: a vertex is not three numbers")?;
    let empty = Map::new();
    let objs = v["CityObjects"].as_object().unwrap_or(&empty);
    let doc = Doc { verts, objs, max_lod };
    let mut out = Parsed { crs: v["metadata"]["referenceSystem"].as_str().map(str::to_string), ..Default::default() };
    let mut done: HashSet<String> = HashSet::new();
    for (id, obj) in objs {
        // a group only names its members: they are items of their own
        let has_parent = obj["parents"].as_array().is_some_and(|p| {
            p.iter().filter_map(Value::as_str).any(|s| objs.get(s).is_some_and(|o| o["type"].as_str() != Some("CityObjectGroup")))
        });
        if has_parent || done.contains(id) || obj["type"].as_str() == Some("CityObjectGroup") {
            continue;
        }
        let mut acc = Acc::default();
        doc.walk(id, &mut acc, 0, &mut done);
        out.skipped += acc.bad;
        if acc.mesh.t.is_empty() {
            // a group or an object with no surface geometry
            if obj["geometry"].as_array().is_some_and(|g| !g.is_empty()) {
                out.skipped += 1;
            }
            continue;
        }
        let (zlo, zhi) = acc.mesh.p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p[2]), a.1.max(p[2])));
        let ty = obj["type"].as_str().unwrap_or("");
        let kind = kind_of(ty);
        let height = if kind == Kind::Building { zhi - zlo } else { 0.0 };
        let attrs = obj["attributes"].as_object().unwrap_or(&empty);
        let mut props = BTreeMap::new();
        props.insert("cityjson_type".to_string(), ty.to_string());
        for (k, a) in attrs {
            if props.len() >= MAX_PROPS {
                break;
            }
            let t = match a {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if !t.is_empty() && t.chars().count() <= 120 {
                props.insert(k.clone(), t);
            }
        }
        let name = attrs
            .get("name")
            .and_then(Value::as_str)
            .map_or_else(|| id.clone(), str::to_string);
        out.items.push(Item {
            kind,
            name,
            id: id.clone(),
            lod: acc.lod,
            height,
            rings: outline(&acc, height),
            closed: true,
            mesh: Some(acc.mesh),
            props,
        });
    }
    if out.items.is_empty() {
        return Err("CityJSON: no object with surface geometry".into());
    }
    Ok(out)
}
