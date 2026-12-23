// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The element rows a revision package is built from, in every build: the ERP page shows the
//! same rows the package sends, so the two cannot disagree.

use std::collections::{BTreeMap, HashMap};
use web_time::Instant;

use ddc_io::elements_parquet::{collect_with, measure_body, ElementRow, Geo, GeoMap, MeasureMap};
use serde_json::{json, Value};

use super::glb::{self, Body, Item};
use crate::editor::Editor;

/// kind: `input` (a file cannot be read or is not what it says), `parent`, `output`, `contract`
/// (our own output fails the schema: a bug, nothing is written), `internal`.
#[derive(Debug)]
pub struct PubError {
    pub kind: &'static str,
    pub msg: String,
    pub details: Option<Value>,
}

/// A model with an infinite number gives no package: no quantity made from it may reach an ERP.
pub(crate) fn finite_only(m: &ddc_model::Model) -> Result<(), PubError> {
    // a sealed file is scanned after it opens: `finite_problem` says nothing before the end
    m.finite_wait(std::time::Duration::from_secs(3600));
    let msg = match m.finite_problem() {
        None => return Ok(()),
        Some((why, 0)) => format!("the numbers of the model could not be checked ({why}): nothing is published"),
        Some((table, id)) => format!("{table} {id} holds an infinite number: repair or delete this element, then publish again"),
    };
    Err(PubError { kind: "input", msg, details: None })
}

/// Elements the scene holds, regrouped: (table, id) -> triangles in GLB space.
fn regroup(ed: &mut Editor, notes: &mut Vec<Value>) -> Result<BTreeMap<(String, i64), Body>, PubError> {
    // the app registers its 3D body providers at start; headless, footings, rafts and ramps have no body without them
    crate::edit3d::struct3d::register();
    crate::edit3d::ramp3d::register();
    let ex = crate::gltf_export::build(ed, "publish").map_err(|e| PubError { kind: "internal", msg: format!("scene: {e}"), details: None })?;
    for i in ex.issues {
        notes.push(json!({"step": "geometry", "what": i}));
    }
    let mut out: BTreeMap<(String, i64), Body> = BTreeMap::new();
    // triangles per material colour (linear RGBA in thousandths) of each element
    let mut shades: BTreeMap<(String, i64), BTreeMap<[u16; 4], usize>> = BTreeMap::new();
    let mut anonymous = 0usize;
    for n in &ex.gltf.nodes {
        let d = &n.extras["ddc"];
        let (Some(t), Some(id)) = (d["table"].as_str(), d["id"].as_i64()) else {
            anonymous += 1;
            continue;
        };
        let m = &ex.gltf.meshes[n.mesh];
        if let Some(mat) = ex.gltf.materials.get(m.material) {
            let q = mat.color.map(|v| (v.clamp(0.0, 1.0) * 1000.0).round() as u16);
            *shades.entry((t.to_string(), id)).or_default().entry(q).or_default() += m.triangles.len();
        }
        let b = out.entry((t.to_string(), id)).or_default();
        match n.matrix {
            Some(k) => {
                let det = k[0] * (k[5] * k[10] - k[6] * k[9]) - k[4] * (k[1] * k[10] - k[2] * k[9]) + k[8] * (k[1] * k[6] - k[2] * k[5]);
                let place = |p: [f32; 3]| {
                    [
                        k[0] * p[0] + k[4] * p[1] + k[8] * p[2] + k[12],
                        k[1] * p[0] + k[5] * p[1] + k[9] * p[2] + k[13],
                        k[2] * p[0] + k[6] * p[1] + k[10] * p[2] + k[14],
                    ]
                };
                b.add(&m.positions, &m.triangles, &place, det < 0.0);
            }
            None => {
                let t = n.translation;
                b.add(&m.positions, &m.triangles, &|p| [p[0] + t[0], p[1] + t[1], p[2] + t[2]], false);
            }
        }
    }
    // the colour most of an element's triangles carry (the smaller one on a tie)
    for (k, by) in shades {
        if let (Some(b), Some((q, _))) = (out.get_mut(&k), by.iter().max_by_key(|(q, n)| (**n, std::cmp::Reverse(**q)))) {
            b.color = Some(q.map(|v| f32::from(v) / 1000.0));
        }
    }
    if anonymous > 0 {
        notes.push(json!({"step": "geometry", "what": format!("{anonymous} scene bodies belong to no element and are not in the package")}));
    }
    Ok(out)
}

/// Geometry regrouped per element (keys minted where missing), then the element rows; the GLB
/// items are the keyed bodies that have a row and are not spaces.
pub(crate) fn parts(ed: &mut Editor, steps: &mut Vec<Value>, notes: &mut Vec<Value>, progress: &mut dyn FnMut(&str)) -> Result<(Vec<Item>, Vec<ElementRow>), PubError> {
    let internal = |m: String| PubError { kind: "internal", msg: m, details: None };
    finite_only(&ed.model)?;
    let t = Instant::now();
    let bodies = regroup(ed, notes)?;
    let mut glb_of: HashMap<(String, i64), (String, Body)> = HashMap::new();
    let mut geo = GeoMap::new();
    let mut meas = MeasureMap::new();
    for ((table, id), body) in bodies {
        if !body.usable() {
            notes.push(json!({"step": "geometry", "what": format!("{table} {id}: no usable triangles")}));
            continue;
        }
        let (key, _) = ed.model.ensure_element_key(&table, id).map_err(|e| internal(format!("{table} {id}: {e}")))?;
        meas.insert((table.clone(), id), measure_body(&body.positions, &body.tris));
        geo.insert((table.clone(), id), Geo { bbox: body.bbox(), hash: glb::geometry_hash(&body.positions, &body.tris) });
        glb_of.insert((table, id), (key, body));
    }
    step("geometry", t, steps, progress)?;

    // rows
    let t = Instant::now();
    let col = collect_with(&mut ed.model, &geo, &meas).map_err(|e| internal(format!("elements: {e}")))?;
    for n in &col.notes {
        notes.push(json!({"step": "elements", "key": n.key, "field": n.field, "what": n.what}));
    }
    let rows = col.rows;
    let by_key: HashMap<&str, &ElementRow> = rows.iter().map(|r| (r.key.as_str(), r)).collect();
    let mut items: Vec<Item> = vec![];
    for (_, (key, body)) in glb_of {
        match by_key.get(key.as_str()) {
            Some(r) if r.ifc_class != "IfcSpace" => items.push(Item { key, type_key: r.type_key.clone(), ifc_class: r.ifc_class.clone(), body }),
            Some(_) => {}
            None => notes.push(json!({"step": "geometry", "key": key, "what": "has a body but no element row, left out of the package"})),
        }
    }
    items.sort_by(|x, y| x.key.cmp(&y.key));
    let big = items.iter().filter(|i| i.body.bbox().iter().any(|c| c.abs() > 100_000.0)).count();
    if big > 0 {
        notes.push(json!({"step": "geometry", "what": format!("{big} elements lie more than 100 km from the origin: put the base point near the site")}));
    }
    step("elements", t, steps, progress)?;
    Ok((items, rows))
}

pub(super) fn ms(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

/// `PubError::kind` of a build stopped by Cancel.
pub(super) const CANCELLED_KIND: &str = "cancelled";

thread_local! {
    static STOP: std::cell::RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` so that every finished step of a publish on this thread checks `flag` and ends the
/// build with a `cancelled` error once it is set.
/// The flag lives in this thread: steps must run on the thread that calls `with_stop` (their
/// `progress` callback is not `Send`, so a worker thread cannot call them).
pub(super) fn with_stop<R>(flag: std::sync::Arc<std::sync::atomic::AtomicBool>, f: impl FnOnce() -> R) -> R {
    STOP.with(|s| *s.borrow_mut() = Some(flag));
    let r = f();
    STOP.with(|s| *s.borrow_mut() = None);
    r
}

pub(super) fn step(name: &str, t: Instant, steps: &mut Vec<Value>, progress: &mut dyn FnMut(&str)) -> Result<(), PubError> {
    steps.push(json!({"step": name, "ms": ms(t)}));
    progress(name);
    let stop = STOP.with(|s| s.borrow().as_ref().is_some_and(|f| f.load(std::sync::atomic::Ordering::Relaxed)));
    if stop {
        return Err(PubError { kind: CANCELLED_KIND, msg: "cancelled".into(), details: None });
    }
    Ok(())
}
