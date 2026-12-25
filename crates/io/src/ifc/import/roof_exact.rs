// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What `DDC_Roof` states beyond the roof row, and the check that the body in the file still
//! agrees with it: a body changed by another program wins over our properties.

use super::*;
use ddc_model::{OpeningHost, RoofKind, RoofSpec, SkylightSpec};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct RoofExtras {
    /// Row id of the roof in the file that was exported.
    pub source: Option<i64>,
    /// Arc bulges of the extrusion profile and its start offset.
    pub arcs: Option<(Vec<f64>, f64)>,
    /// Source id of the roof this one is joined to.
    pub join: Option<i64>,
    /// (dormer, plan ring).
    pub openings: Vec<(bool, Vec<(f64, f64)>)>,
    /// Centre x, y, width, length, curb.
    pub skylights: Vec<[f64; 5]>,
}

const BAD: Why = "bad DDC_Roof";

fn numbers(t: &str) -> Result<Vec<f64>, Why> {
    ddc_nums(t, BAD)?.into_iter().map(|v| v.ok_or(BAD)).collect()
}

pub(super) fn extras(kv: &HashMap<String, String>) -> Result<RoofExtras, Why> {
    let parts = |k: &str| kv.get(k).map_or("", String::as_str).split('|').filter(|t| !t.trim().is_empty());
    let mut x = RoofExtras {
        source: kv.get("Id").and_then(|v| v.trim().parse().ok()),
        ..Default::default()
    };
    if let Some(t) = kv.get("Arcs") {
        let v = numbers(t)?;
        let (w0, bulges) = v.split_first().ok_or(BAD)?;
        x.arcs = Some((bulges.to_vec(), *w0));
    }
    if let Some(t) = kv.get("Join") {
        x.join = Some(t.trim().parse().map_err(|_| BAD)?);
    }
    for o in parts("Openings") {
        let v = numbers(o)?;
        let (flag, ring) = v.split_first().ok_or(BAD)?;
        if ring.len() < 6 || ring.len() % 2 != 0 {
            return Err(BAD);
        }
        x.openings.push((*flag != 0.0, ring.chunks(2).map(|p| (p[0], p[1])).collect()));
    }
    for s in parts("Skylights") {
        x.skylights.push(numbers(s)?.try_into().map_err(|_| BAD)?);
    }
    Ok(x)
}

/// Volume and bounds of a closed triangle body.
fn measure(points: &[[f64; 3]], triangles: &[[u32; 3]]) -> (f64, [f64; 3], [f64; 3]) {
    let (mut lo, mut hi, mut six) = ([f64::MAX; 3], [f64::MIN; 3], 0.0);
    // about the first point: large coordinates would cancel badly
    let o = points.first().copied().unwrap_or_default();
    for t in triangles {
        let [a, b, c] = t.map(|i| {
            let p = points[i as usize];
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
            [p[0] - o[0], p[1] - o[1], p[2] - o[2]]
        });
        six += a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    }
    (six / 6.0, lo, hi)
}

/// Relative volume and absolute bounds (m) within which the stated roof is the body.
const VOLUME_TOL: f64 = 1e-3;
const BOUND_TOL: f64 = 2e-3;

/// Everything a check needs about the file.
pub(super) struct Stated<'a> {
    /// Source roof id → (entity, its `DDC_Roof`).
    pub roofs: HashMap<i64, (u32, HashMap<String, String>)>,
    pub storey_of: &'a dyn Fn(u32) -> Option<usize>,
    pub ctx: &'a props::Ctx<'a>,
}

/// Builds the roof `id` (and the roofs it is joined to) in a scratch model.
fn build(
    rd: &Rd,
    pl: &mut Plan,
    st: &Stated,
    m: &mut Model,
    made: &mut HashMap<u32, i64>,
    id: u32,
    kv: &HashMap<String, String>,
) -> Result<i64, Why> {
    const NO: Why = "stated roof cannot be built";
    if let Some(r) = made.get(&id) {
        return Ok(*r);
    }
    // a join chain that comes back to itself
    if made.len() > 32 {
        return Err(NO);
    }
    let (offset, overhang, fascia, kind) = roof_spec(kv)?;
    let x = extras(kv)?;
    let level = level_for(pl, (st.storey_of)(id), 0.0);
    let elevation = pl.levels[level].elevation;
    let lv = m.add_level(&format!("{id}"), elevation).map_err(|_| NO)?;
    let layers = match layer_set(rd, st.ctx.material, st.ctx.typed, id) {
        Ok((_, _, _, layers, _)) => layers,
        Err(_) => vec![("Material".into(), 0.2)],
    };
    // the layer order does not change the body
    let layers: Vec<_> = layers.into_iter().map(|(material, thickness)| ddc_model::LayerSpec { material, thickness }).collect();
    let slab_type = m.add_slab_type(&format!("{id}"), &layers).map_err(|_| NO)?;
    let extruded = matches!(kind, RoofKind::Extrusion { .. });
    let spec = RoofSpec { level: lv, slab_type, offset, overhang, fascia, kind };
    let roof = m.add_roof(&spec).map_err(|_| NO)?;
    made.insert(id, roof);
    if let Some((bulges, w0)) = x.arcs.as_ref().filter(|_| extruded) {
        m.set_roof_arcs(roof, bulges, *w0).map_err(|_| NO)?;
    }
    if let Some(target) = x.join {
        let (tid, tkv) = st.roofs.get(&target).ok_or(NO)?;
        let t = build(rd, pl, st, m, made, *tid, tkv)?;
        m.join_roof(roof, t).map_err(|_| NO)?;
    }
    for (dormer, ring) in &x.openings {
        m.add_host_opening(OpeningHost::Roof(roof), &host_voids::ring_sketch(ring), *dormer)
            .map_err(|_| NO)?;
    }
    for &[cx, cy, width, length, curb] in &x.skylights {
        let k = SkylightSpec { roof, center: (cx, cy), width, length, curb };
        m.add_skylight(&k).map_err(|_| NO)?;
    }
    Ok(roof)
}

/// Err when the roof `DDC_Roof` states is not the body the file draws.
pub(super) fn check(rd: &mut Rd, pl: &mut Plan, st: &Stated, id: u32, e: &Entity, kv: &HashMap<String, String>) -> Result<(), Why> {
    // a file without a body has nothing to disagree with
    let Ok((body, _)) = product_mesh(rd, e) else {
        return Ok(());
    };
    let mut m = Model::open(":memory:").map_err(|_| "stated roof cannot be built")?;
    let roof = build(rd, pl, st, &mut m, &mut HashMap::new(), id, kv)?;
    let own = m.roof_mesh(roof).map_err(|_| "stated roof cannot be built")?;
    let points: Vec<[f64; 3]> = own.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let (va, la, ha) = measure(&points, &own.triangles);
    let (vb, lb, hb) = measure(&body.p, &body.t);
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= BOUND_TOL);
    if (va - vb).abs() <= VOLUME_TOL * va.abs() && near(la, lb) && near(ha, hb) {
        Ok(())
    } else {
        Err("roof body differs from DDC_Roof; the body is kept")
    }
}
