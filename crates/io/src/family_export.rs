// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One family type as a file: glTF 2.0 binary (PBR materials, family, type and every parameter
//! in node extras) and STEP AP214/AP242 (colours kept). A STEP body is analytic where its
//! extrusion or revolution and its cuts have an exact form that passes the checks, else faceted
//! with a note saying why. The body is the fine level of detail, voids cut, component
//! coordinates, metres, z up.

use ddc_geom::component::{Drilled, Family, Lod};
use ddc_geom::math::V3;
use ddc_geom::mesh::Mesh;
use crate::exact::{build, drill, Ax3, Doc, Face, Node, Part, Surface};
use crate::gltf::Scene;
use crate::meshx::Units;
use crate::step::write::{Schema, WriteOptions};
use serde_json::{json, Value};

/// A body of the family: name, material text and its own mesh.
struct Body {
    /// Index in `Built::parts`.
    part: u32,
    name: String,
    material: String,
    mesh: Mesh,
}

/// Index of the type to export: by name, the first one when `ty` is `None`.
fn values_of(f: &Family, ty: Option<&str>) -> Result<(String, Vec<(String, ddc_geom::component::Value)>), String> {
    match ty {
        None => Ok(f.types.first().map(|t| (t.name.clone(), t.values.clone())).unwrap_or_default()),
        Some(n) => f
            .types
            .iter()
            .find(|t| t.name == n)
            .map(|t| (t.name.clone(), t.values.clone()))
            .ok_or_else(|| format!("family {}: no type '{n}'", f.name)),
    }
}

fn bodies(f: &Family, values: &[(String, ddc_geom::component::Value)]) -> Result<Vec<Body>, String> {
    let r = f.resolve(values, &[]).map_err(|e| format!("family {}: {e}", f.name))?;
    let b = f.build_shown(&r, Lod::Fine).map_err(|e| format!("family {}: {e}", f.name))?;
    // a body written whole where it has holes is worse than no file
    if let Some((body, why)) = b.notes.iter().find(|n| n.1 == ddc_geom::component::NOT_CUT) {
        return Err(format!("family {}: {body}: {why}; no file is written", f.name));
    }
    let mut out = vec![];
    for (k, p) in b.parts.iter().enumerate() {
        if p.void || !p.visible {
            continue;
        }
        let mut m = Mesh::default();
        let mut remap = std::collections::HashMap::new();
        for (t, &fo) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
            if fo as usize != k {
                continue;
            }
            let tri = t.map(|i| {
                *remap.entry(i).or_insert_with(|| {
                    m.positions.push(b.mesh.positions[i as usize]);
                    (m.positions.len() - 1) as u32
                })
            });
            m.triangles.push(tri);
            m.face_of.push(0);
        }
        if !m.triangles.is_empty() {
            out.push(Body { part: k as u32, name: p.name.clone(), material: p.material.clone(), mesh: m });
        }
    }
    if out.is_empty() {
        return Err(format!("family {}: no visible 3D body to export", f.name));
    }
    Ok(out)
}

fn look(material: &str) -> (u32, f32, f32) {
    match ddc_model::material_look::resolve(material, None) {
        Some(r) => (r.rgb, r.metallic, r.roughness),
        None => (0xB3B3B3, 0.0, 0.85),
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Binary glTF of the type `ty` (the first when `None`): one node per body, one material per
/// material text; `extras.ddc` holds family, type, category, IFC class and the parameters (SI).
pub fn glb(f: &Family, ty: Option<&str>) -> Result<Vec<u8>, String> {
    let (tname, values) = values_of(f, ty)?;
    let bodies = bodies(f, &values)?;
    let r = f.resolve(&values, &[]).map_err(|e| e.to_string())?;
    let mut params = serde_json::Map::new();
    for p in &f.params {
        let v = match (r.nums.get(&p.name).map(|q| q.v), r.texts.get(&p.name)) {
            (Some(x), _) => json!(x),
            (None, Some(t)) => json!(t),
            _ => continue,
        };
        params.insert(p.name.clone(), json!({ "value": v }));
    }
    let title = if tname.is_empty() { f.name.clone() } else { format!("{} : {tname}", f.name) };
    let mut g = Scene::new(&title);
    for b in &bodies {
        let (rgb, metallic, roughness) = look(&b.material);
        let c = |s: u32| srgb_to_linear(((rgb >> s) & 255) as f32 / 255.0);
        let mat = g.material_pbr(
            if b.material.is_empty() { "default" } else { &b.material },
            [c(16), c(8), c(0), 1.0],
            metallic,
            roughness,
            None,
            json!({ "material": b.material }),
        );
        let pos: Vec<[f32; 3]> = b.mesh.positions.iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect();
        let extras: Value = json!({"ddc": {
            "table": "family", "family": f.name, "type": tname, "body": b.name,
            "category": format!("{:?}", f.category).to_lowercase(),
            "ifc_class": f.ifc.0, "ifc_predefined": f.ifc.1, "params": Value::Object(params.clone()),
        }});
        g.add_part(&b.name, mat, &pos, &b.mesh.triangles, extras);
    }
    crate::gltf::write_glb(&g)
}

/// Chord sag of the fine mesh on a round surface of radius `r`: never under 32 facets a turn.
fn chord_sag(r: f64) -> f64 {
    r * (1.0 - (std::f64::consts::PI / 32.0).cos())
}

/// Chord sag the fine mesh may have against the curved faces of `b`, m.
fn sag(b: &crate::exact::Body) -> f64 {
    let r = b.faces.iter().map(|f| match &f.surface {
        Surface::Cylinder { r, .. } | Surface::Sphere { r, .. } | Surface::Cone { r, .. } => *r,
        Surface::Torus { major, minor, .. } => major + minor,
        _ => 0.0,
    });
    chord_sag(r.fold(0.0, f64::max))
}

/// The volume between the facets of `mesh` and the curved faces of `b` they stand for, m3:
/// signed (what to add to the mesh volume) and unsigned (how much was approximated).
fn facet_deficit(b: &crate::exact::Body, mesh: &Mesh) -> (f64, f64) {
    // from `p` to the nearest point of a curved surface, and the radius of the surface there
    let to = |p: V3, s: &Surface| -> Option<(V3, f64)> {
        match s {
            Surface::Cylinder { ax, r } | Surface::Cone { ax, r, .. } => {
                let q = ax.local(p);
                let grow = if let Surface::Cone { semi, .. } = s { q.z * semi.tan() } else { 0.0 };
                let rho = q.x.hypot(q.y);
                (rho > 1e-12).then(|| (ax.at(q.x / rho * (r + grow), q.y / rho * (r + grow), q.z) - p, r + grow))
            }
            Surface::Sphere { ax, r } => {
                let d = p - ax.o;
                (d.len() > 1e-12).then(|| (d * (r / d.len()) - d, *r))
            }
            Surface::Torus { ax, major, minor } => {
                let q = ax.local(p);
                let rho = q.x.hypot(q.y);
                if rho <= 1e-12 {
                    return None;
                }
                let core = ax.at(q.x / rho * major, q.y / rho * major, 0.0);
                let d = p - core;
                (d.len() > 1e-12).then(|| (d * (minor / d.len()) - d, major + minor))
            }
            _ => None,
        }
    };
    let flat = |t: &[V3; 3]| {
        b.faces.iter().any(|f| matches!(&f.surface, Surface::Plane(ax) if t.iter().all(|p| ax.local(*p).z.abs() < 1e-6)))
    };
    let (mut signed, mut all) = (0.0, 0.0);
    for t in &mesh.triangles {
        let t = t.map(|i| mesh.positions[i as usize]);
        if flat(&t) {
            continue;
        }
        let [a, b2, c] = t;
        let n = (b2 - a).cross(c - a);
        // a boolean splits facets, so a vertex may lie on a chord, up to the sag inside the surface
        let off = |p: V3, s: &Surface| to(p, s).and_then(|(d, r)| (d.len() <= chord_sag(r.abs()) + 1e-6).then(|| d.len()));
        // off the surface the facet must also lie along it: a lost cut's wall near a rim does not
        let along = |s: &Surface| {
            to((a + b2 + c) * (1.0 / 3.0), s).is_none_or(|(d, _)| {
                let m = if let Surface::Cone { ax, .. } = s { n - ax.z * n.dot(ax.z) } else { n };
                m.dot(d).abs() >= (std::f64::consts::PI / 16.0).cos() * m.len() * d.len()
            })
        };
        let near = |f: &Face| {
            let far = t.iter().try_fold(0.0, |m: f64, p| off(*p, &f.surface).map(|d| m.max(d)))?;
            (far <= 1e-6 || along(&f.surface)).then_some(far)
        };
        let Some((_, f)) = b.faces.iter().filter_map(|f| near(f).map(|d| (d, f))).min_by(|x, y| x.0.total_cmp(&y.0)) else {
            continue;
        };
        // the edge midpoints integrate the quadratic gap between chord and arc
        let gap: f64 = [(a + b2) * 0.5, (b2 + c) * 0.5, (c + a) * 0.5]
            .iter()
            .filter_map(|m| to(*m, &f.surface).map(|(d, _)| d.dot(n)))
            .sum::<f64>()
            / 6.0;
        signed += gap;
        all += gap.abs();
    }
    (signed, all)
}

/// The exact body against the cuts asked for, the mesh it stands for, and itself written and
/// read again.
fn verified(body: &crate::exact::Body, mesh: &Mesh, d: &Drilled) -> Result<(), String> {
    if let Some(name) = drill::unwitnessed(body, d) {
        return Err(format!("void '{name}' left no face in it"));
    }
    let mut volume = 0.0;
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
        volume += a.dot(b.cross(c)) / 6.0;
        for p in [a, b, c] {
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                (lo[k], hi[k]) = (lo[k].min(v), hi[k].max(v));
            }
        }
    }
    let sag = sag(body);
    let exact = crate::exact::volume(body).ok_or("its volume cannot be worked out")?;
    let (deficit, approximated) = facet_deficit(body, mesh);
    let tol = 0.05 * approximated + 1e-6 * volume.abs() + 1e-12;
    if (exact - volume - deficit).abs() > tol {
        return Err(format!("its volume {exact:.9} m3 differs from the mesh {volume:.9} m3"));
    }
    let doc = Doc {
        name: "check".into(),
        parts: vec![Part { name: "check".into(), body: body.clone(), rgb: None }],
        roots: vec![Node::leaf("check", Ax3::WORLD, 0)],
    };
    let opt = WriteOptions { schema: Schema::Ap242, units: Units::Millimetre, stamp: String::new() };
    let text = crate::step::write::write(&doc, &opt)?;
    let (back, warns) = crate::step::read_exact(text.as_bytes())?;
    let same = back.parts.first().is_some_and(|p| {
        warns.is_empty()
            && p.body.histogram() == body.histogram()
            && crate::exact::volume(&p.body).is_some_and(|v| (v - exact).abs() <= 1e-6 * exact.abs() + 1e-12)
    });
    if !same {
        return Err("it does not read back the same".into());
    }
    let (set, _) = crate::step::read_bytes(text.as_bytes(), "check.step", None)?;
    let (mut a, mut b) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in set.parts.iter().flat_map(|p| &p.positions) {
        for k in 0..3 {
            (a[k], b[k]) = (a[k].min(p[k]), b[k].max(p[k]));
        }
    }
    if (0..3).any(|k| (a[k] - lo[k]).abs() > sag + 1e-5 || (b[k] - hi[k]).abs() > sag + 1e-5) {
        return Err("its bounding box differs from the mesh".into());
    }
    Ok(())
}

/// The body to write for `b`: analytic when that is exact and passes the checks, else its
/// facets and the reason.
fn brep(b: &Body, form: Option<&Result<Drilled, &'static str>>) -> Result<(crate::exact::Body, Option<String>), String> {
    let exact = match form {
        Some(Ok(d)) => drill::drilled(d).and_then(|x| verified(&x, &b.mesh, d).map(|()| x)),
        Some(Err(why)) => Err(why.to_string()),
        None => Err("this kind of body has no exact form".into()),
    };
    match exact {
        Ok(x) => Ok((x, None)),
        Err(why) => {
            let x = build::polyhedron(&b.mesh).map_err(|e| format!("{}: {e}", b.name))?;
            let open = if x.closed { "" } else { "; the facets do not close into a solid" };
            Ok((x, Some(format!("{}: faceted, {why}{open}", b.name))))
        }
    }
}

/// STEP text of the type `ty`: one part per body, in `units`.
pub fn step(f: &Family, ty: Option<&str>, schema: Schema, units: Units) -> Result<String, String> {
    step_with_notes(f, ty, schema, units).map(|s| s.0)
}

/// [`step`] with one note for every body written from facets instead of exact faces.
pub fn step_with_notes(f: &Family, ty: Option<&str>, schema: Schema, units: Units) -> Result<(String, Vec<String>), String> {
    let (tname, values) = values_of(f, ty)?;
    let bodies = bodies(f, &values)?;
    let r = f.resolve(&values, &[]).map_err(|e| format!("family {}: {e}", f.name))?;
    let forms = f.brep_forms(&r, Lod::Fine).unwrap_or_default();
    let mut notes = vec![];
    let mut doc = Doc { name: f.name.clone(), parts: vec![], roots: vec![] };
    for (i, b) in bodies.iter().enumerate() {
        let (rgb, _, _) = look(&b.material);
        let form = forms.iter().find(|x| x.part == b.part).map(|x| &x.form);
        let (body, note) = brep(b, form)?;
        notes.extend(note);
        doc.parts.push(Part {
            name: b.name.clone(),
            body,
            rgb: Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]),
        });
        doc.roots.push(Node::leaf(&b.name, Ax3::WORLD, i));
    }
    if !tname.is_empty() {
        doc.name = format!("{} : {tname}", f.name);
    }
    let text = crate::step::write::write(&doc, &WriteOptions { schema, units, stamp: String::new() })?;
    Ok((text, notes))
}

/// Bytes of the file for a definition text and an extension (`glb`, `step`, `stp`): the first
/// type of the family, STEP AP242 in millimetres.
pub fn file_bytes(def: &str, ext: &str, ty: Option<&str>) -> Result<Vec<u8>, String> {
    let f = Family::parse(def).map_err(|e| e.to_string())?;
    match ext {
        "glb" => glb(&f, ty),
        "step" | "stp" => step(&f, ty, Schema::Ap242, Units::Millimetre).map(String::into_bytes),
        e => Err(format!("not a 3D file: .{e}")),
    }
}

#[cfg(test)]
#[path = "family_export_tests.rs"]
mod exact_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const FAM: &str = "family Crate\ncategory generic\nparam W length type 1000mm\nparam D length type 500mm\n\
        type \"Std\" W=1000mm\ntype \"Big\" W=2000mm\n\
        extrude Box rect(0, 0, W, D) z(0, 300mm)\n";

    fn signed_volume(m: &crate::meshx::Part) -> f64 {
        m.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| m.positions[i as usize]);
                let cr = [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]];
                (a[0] * cr[0] + a[1] * cr[1] + a[2] * cr[2]) / 6.0
            })
            .sum()
    }

    #[test]
    fn glb_holds_the_body_with_family_values_in_extras() {
        let f = Family::parse(FAM).unwrap();
        let bytes = glb(&f, None).unwrap();
        // CI validates the written files with the Khronos glTF-Validator
        if let Ok(dir) = std::env::var("DDC_GLB_OUT") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("family.glb"), &bytes).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("family_big.glb"), glb(&f, Some("Big")).unwrap()).unwrap();
        }
        let (set, warns) = crate::gltf::read_bytes(&bytes, "crate.glb", None, None).unwrap();
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(set.parts.len(), 1);
        let p = &set.parts[0];
        let (lo, hi) = p.bbox().unwrap();
        // glTF is y up: x, z->y, y->z swap; the footprint 1 m x 0.5 m and height 0.3 m stay
        let mut d: Vec<f64> = (0..3).map(|k| hi[k] - lo[k]).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!((d[0] - 0.3).abs() < 1e-5 && (d[1] - 0.5).abs() < 1e-5 && (d[2] - 1.0).abs() < 1e-5, "{d:?}");
        assert!((signed_volume(p).abs() - 0.15).abs() < 1e-5, "{}", signed_volume(p));
        let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let j: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        let ex = &j["nodes"].as_array().unwrap().iter().find(|n| n["extras"]["ddc"]["table"] == "family").expect("a family node")["extras"]["ddc"];
        assert_eq!(ex["family"], "Crate");
        assert_eq!(ex["params"]["W"]["value"], 1.0);
        assert!(j["materials"][0]["pbrMetallicRoughness"].is_object());
        // another type changes the geometry
        let big = glb(&f, Some("Big")).unwrap();
        let (s2, _) = crate::gltf::read_bytes(&big, "big.glb", None, None).unwrap();
        assert!((signed_volume(&s2.parts[0]).abs() - 0.30).abs() < 1e-5);
        assert!(glb(&f, Some("Nope")).is_err());
    }

    #[test]
    fn step_keeps_volume_and_reads_back_as_family_geometry() {
        let f = Family::parse(FAM).unwrap();
        for schema in [Schema::Ap214, Schema::Ap242] {
            let text = step(&f, None, schema, Units::Millimetre).unwrap();
            let (doc, warns) = crate::step::read_exact(text.as_bytes()).unwrap();
            assert!(warns.is_empty(), "{warns:?}");
            assert_eq!(doc.parts.len(), 1);
            let v = crate::exact::volume(&doc.parts[0].body).unwrap();
            assert!((v - 0.15).abs() < 1e-6, "{v}");
            let src = crate::compimport::step::read(text.as_bytes()).unwrap();
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for p in &src.parts {
                for q in &p.body.pos {
                    for k in 0..3 {
                        let c = [q.x, q.y, q.z][k];
                        lo[k] = lo[k].min(c);
                        hi[k] = hi[k].max(c);
                    }
                }
            }
            let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            assert!((d[0] - 1.0).abs() < 1e-6 && (d[1] - 0.5).abs() < 1e-6 && (d[2] - 0.3).abs() < 1e-6, "{d:?}");
        }
    }
}
