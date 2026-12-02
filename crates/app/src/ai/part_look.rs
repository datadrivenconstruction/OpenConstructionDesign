// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A look at one component alone: the facts a model without vision reads instead of a picture
//! (box, parts with size and position, overlaps, floating parts), and the request test that
//! turns `render_3d` on a single `comp:` ref into a contact sheet of that part.

use super::render_req::{Render3d, Target};
use crate::editor::Editor;
use ddc_geom::component::Lod;
use serde_json::{json, Value as J};
use std::collections::HashMap;

/// Parts closer than this count as touching, m.
const TOUCH: f64 = 0.002;
/// Overlaps and floating parts listed at most.
const LISTED: usize = 12;

/// The component a `render_3d` request is about when it names exactly one `comp:` ref and no
/// camera of its own: `comp:7` of the model or `comp:n3` of the plan.
pub fn single_comp(r: &Render3d, slots: &HashMap<u32, i64>) -> Result<Option<i64>, String> {
    let Target::Refs(refs) = &r.target else { return Ok(None) };
    let [one] = refs.as_slice() else { return Ok(None) };
    let Some(id) = one.trim().strip_prefix("comp:") else { return Ok(None) };
    Ok(Some(match id.strip_prefix('n') {
        Some(n) => {
            let n: u32 = n.parse().map_err(|_| format!("bad ref {one}"))?;
            *slots.get(&n).ok_or_else(|| format!("no new element n{n}: the plan has no such item"))?
        }
        None => id.parse().map_err(|_| format!("bad ref {one}"))?,
    }))
}

/// True when the request leaves the camera to the tool: a contact sheet is wanted.
pub fn wants_sheet(r: &Render3d) -> bool {
    r.yaw.is_none() && r.pitch.is_none() && !r.ortho
}

/// The target ref with a plan slot replaced by the row it holds in the model.
pub fn resolve_refs(r: &mut Render3d, slots: &HashMap<u32, i64>) -> Result<(), String> {
    let Target::Refs(refs) = &mut r.target else { return Ok(()) };
    for k in refs.iter_mut() {
        let Some(n) = k.strip_prefix("comp:n").and_then(|n| n.parse::<u32>().ok()) else { continue };
        let id = slots.get(&n).ok_or_else(|| format!("no new element n{n}: the plan has no such item"))?;
        *k = format!("comp:{id}");
    }
    Ok(())
}

type Box3 = [[f64; 3]; 2];

fn extent(b: &Box3, k: usize) -> f64 {
    b[1][k] - b[0][k]
}

fn volume(b: &Box3) -> f64 {
    (0..3).map(|k| extent(b, k).max(0.0)).product()
}

fn meet(a: &Box3, b: &Box3, gap: f64) -> Option<Box3> {
    let mut o = [[0.0; 3]; 2];
    for k in 0..3 {
        o[0][k] = a[0][k].max(b[0][k]);
        o[1][k] = a[1][k].min(b[1][k]);
        if o[1][k] < o[0][k] - gap {
            return None;
        }
    }
    Some(o)
}

fn mm(x: f64) -> J {
    json!((x * 1000.0).round())
}

fn mm3(a: [f64; 3]) -> J {
    json!([mm(a[0]), mm(a[1]), mm(a[2])])
}

/// What a person would see of component `id` alone: the box in the model, each part with its
/// size and place in the component's own frame (mm), parts that overlap or hang free.
pub fn report(ed: &Editor, id: i64) -> Result<J, String> {
    let q = ed.model.component_quantities(id).map_err(|e| e.to_string())?;
    let (fam, _res, built) = ed.model.component_built(id, Lod::Fine).map_err(|e| e.to_string())?;
    let mut boxes: Vec<Option<Box3>> = vec![None; built.parts.len()];
    for (t, &f) in built.mesh.triangles.iter().zip(&built.mesh.face_of) {
        let Some(slot) = boxes.get_mut(f as usize) else { continue };
        for &i in t {
            let p = built.mesh.positions[i as usize];
            let b = slot.get_or_insert([[p.x, p.y, p.z]; 2]);
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                b[0][k] = b[0][k].min(v);
                b[1][k] = b[1][k].max(v);
            }
        }
    }
    let solid: Vec<usize> = (0..built.parts.len())
        .filter(|&i| !built.parts[i].void && boxes[i].is_some())
        .collect();
    let mut overlaps = vec![];
    let mut touching = vec![false; built.parts.len()];
    for (n, &i) in solid.iter().enumerate() {
        for &j in &solid[n + 1..] {
            let (a, b) = (boxes[i].unwrap(), boxes[j].unwrap());
            let Some(o) = meet(&a, &b, TOUCH) else { continue };
            touching[i] = true;
            touching[j] = true;
            let v = volume(&o);
            let small = volume(&a).min(volume(&b)).max(1e-12);
            // a bolt through a plate is meant; a body mostly inside another is worth a look
            if v / small > 0.25 {
                overlaps.push((v / small, i, j, v));
            }
        }
    }
    overlaps.sort_by(|a, b| b.0.total_cmp(&a.0));
    let name = |i: usize| built.parts[i].name.clone();
    let floating: Vec<String> = solid.iter().filter(|&&i| !touching[i] && solid.len() > 1).map(|&i| name(i)).collect();
    let parts: Vec<J> = (0..built.parts.len())
        .map(|i| {
            let p = &built.parts[i];
            let mut o = json!({"name": p.name, "material": p.material, "void": p.void});
            if let Some(b) = boxes[i] {
                o["size_mm"] = mm3([extent(&b, 0), extent(&b, 1), extent(&b, 2)]);
                o["center_mm"] = mm3([0, 1, 2].map(|k| (b[0][k] + b[1][k]) / 2.0));
            }
            o
        })
        .collect();
    let host: Vec<(String, i64)> = [("wall", "host_wall"), ("slab", "host_slab"), ("ceiling", "host_ceiling")]
        .iter()
        .filter_map(|(w, col)| {
            let v: Option<i64> = ed
                .model
                .sql()
                .query_row(&format!("SELECT {col} FROM comp WHERE id=?1"), [id], |r| r.get(0))
                .ok()
                .flatten();
            v.map(|v| (w.to_string(), v))
        })
        .collect();
    let (lo, hi) = (q.bbox[0], q.bbox[1]);
    Ok(json!({
        "ref": format!("comp:{id}"),
        "family": fam.name,
        "host": host.iter().map(|(w, v)| format!("{w}:{v}")).collect::<Vec<_>>(),
        "host_shown": false,
        "world_box_mm": {"min": mm3([lo.0, lo.1, lo.2]), "max": mm3([hi.0, hi.1, hi.2]),
                          "size": mm3([hi.0 - lo.0, hi.1 - lo.1, hi.2 - lo.2])},
        "parts_count": built.parts.len(),
        "parts": parts,
        "overlaps": overlaps.iter().take(LISTED).map(|(share, i, j, v)| json!({
            "a": name(*i), "b": name(*j), "overlap_share_of_smaller": (share * 100.0).round() / 100.0,
            "volume_cm3": (v * 1e6).round()})).collect::<Vec<_>>(),
        "floating": floating.iter().take(LISTED).collect::<Vec<_>>(),
        "volume_m3": (q.volume * 1e6).round() / 1e6,
    }))
}

/// The four views of the sheet: front, side, back and a three-quarter view, as render_3d presets.
pub const SHEET_VIEWS: [&str; 4] = ["front", "right", "back", "iso"];

#[cfg(test)]
mod tests {
    use super::*;

    fn req(refs: &[&str], yaw: Option<f64>) -> Render3d {
        Render3d {
            target: Target::Refs(refs.iter().map(|s| s.to_string()).collect()),
            yaw,
            pitch: None,
            ortho: false,
            max_px: 512,
        }
    }

    #[test]
    fn one_comp_ref_without_a_camera_wants_a_sheet() {
        let slots = HashMap::from([(3u32, 41i64)]);
        assert_eq!(single_comp(&req(&["comp:7"], None), &slots).unwrap(), Some(7));
        assert_eq!(single_comp(&req(&["comp:n3"], None), &slots).unwrap(), Some(41));
        assert!(single_comp(&req(&["comp:n4"], None), &slots).is_err());
        assert_eq!(single_comp(&req(&["comp:7", "wall:1"], None), &slots).unwrap(), None);
        assert_eq!(single_comp(&req(&["wall:1"], None), &slots).unwrap(), None);
        assert!(wants_sheet(&req(&["comp:7"], None)));
        assert!(!wants_sheet(&req(&["comp:7"], Some(30.0))));
    }

    #[test]
    fn a_plan_slot_becomes_the_row_it_holds() {
        let slots = HashMap::from([(3u32, 41i64)]);
        let mut r = req(&["comp:n3", "wall:2"], None);
        resolve_refs(&mut r, &slots).unwrap();
        assert_eq!(r.target, Target::Refs(vec!["comp:41".into(), "wall:2".into()]));
    }

    #[test]
    fn overlap_and_gap_helpers() {
        let a: Box3 = [[0.0; 3], [1.0; 3]];
        let b: Box3 = [[0.5; 3], [1.5; 3]];
        let c: Box3 = [[2.0; 3], [3.0; 3]];
        assert!((volume(&meet(&a, &b, 0.0).unwrap()) - 0.125).abs() < 1e-12);
        assert!(meet(&a, &c, TOUCH).is_none());
        let touch: Box3 = [[1.001, 0.0, 0.0], [2.0, 1.0, 1.0]];
        assert!(meet(&a, &touch, TOUCH).is_some());
    }

    #[test]
    fn four_tiles_sit_two_by_two() {
        let tile = |v: u8| vec![v; 2 * 2 * 4];
        let sheet = crate::ai::render_off::tile_2x2(&[tile(1), tile(2), tile(3), tile(4)], (2, 2));
        let px = |x: usize, y: usize| sheet[(y * 4 + x) * 4];
        assert_eq!((px(0, 0), px(2, 0), px(0, 2), px(3, 3)), (1, 2, 3, 4));
    }
}
