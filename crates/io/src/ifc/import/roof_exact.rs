// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What `DDC_Roof` states beyond the roof row, and the check that the body in the file still
//! agrees with it: a body changed by another program wins over our properties.

use super::*;
use ddc_model::{RoofKind, RoofSpec, SkylightSpec};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct RoofExtras {
    /// GlobalId of the roof in the file.
    pub source: String,
    /// Arc bulges of the extrusion profile and its start offset.
    pub arcs: Option<(Vec<f64>, f64)>,
    /// GlobalId of the roof this one is joined to.
    pub join: Option<String>,
    /// Overhang of each edge where it is not the roof's.
    pub eaves: Vec<Option<f64>>,
    /// (dormer, plan ring).
    pub openings: Vec<(bool, Vec<(f64, f64)>)>,
    /// Centre x, y, width, length, curb.
    pub skylights: Vec<[f64; 5]>,
}

const BAD: Why = "bad DDC_Roof";
const NOT_BUILT: Why = "the roof stated by DDC_Roof cannot be built; the body is kept";
const DIFFERS: Why = "the body differs from the roof stated by DDC_Roof; the body is kept";
const NO_TARGET: Why = "the roof it is joined to is not read from DDC_Roof; the body is kept";
const UNREAD: Why = "the body cannot be read; the roof is taken from DDC_Roof unchecked";

fn numbers(t: &str) -> Result<Vec<f64>, Why> {
    ddc_nums(t, BAD)?
        .into_iter()
        .map(|v| v.ok_or(BAD))
        .collect()
}

pub(super) fn extras(kv: &HashMap<String, String>) -> Result<RoofExtras, Why> {
    let parts = |k: &str| {
        kv.get(k)
            .map_or("", String::as_str)
            .split('|')
            .filter(|t| !t.trim().is_empty())
    };
    let mut x = RoofExtras::default();
    if let Some(t) = kv.get("Arcs") {
        let v = numbers(t)?;
        let (w0, bulges) = v.split_first().ok_or(BAD)?;
        x.arcs = Some((bulges.to_vec(), *w0));
    }
    x.join = kv.get("Join").map(|t| t.trim().to_string());
    if let Some(t) = kv.get("Eaves") {
        x.eaves = ddc_nums(t, BAD)?;
    }
    for o in parts("Openings") {
        let v = numbers(o)?;
        let (flag, ring) = v.split_first().ok_or(BAD)?;
        if ring.len() < 6 || ring.len() % 2 != 0 {
            return Err(BAD);
        }
        x.openings
            .push((*flag != 0.0, ring.chunks(2).map(|p| (p[0], p[1])).collect()));
    }
    for s in parts("Skylights") {
        x.skylights.push(numbers(s)?.try_into().map_err(|_| BAD)?);
    }
    Ok(x)
}

type P = [f64; 3];

fn volume(points: &[P], triangles: &[[u32; 3]]) -> f64 {
    // about the first point: large coordinates would cancel badly
    let o = points.first().copied().unwrap_or_default();
    let six: f64 = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| sub(points[i as usize], o));
            dot(a, cross(b, c))
        })
        .sum();
    six / 6.0
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Squared distance from `p` to the triangle (Ericson, Real-Time Collision Detection 5.1.5).
fn distance2(p: P, a: P, b: P, c: P) -> f64 {
    let at = |v: P, t: f64, w: P, u: f64| {
        [
            a[0] + v[0] * t + w[0] * u,
            a[1] + v[1] * t + w[1] * u,
            a[2] + v[2] * t + w[2] * u,
        ]
    };
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let off = |q: P| dot(sub(p, q), sub(p, q));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return off(a);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return off(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return off(at(ab, d1 / (d1 - d3), ac, 0.0));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return off(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return off(at(ab, 0.0, ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return off(at(ab, 1.0 - w, ac, w));
    }
    let n = 1.0 / (va + vb + vc);
    off(at(ab, vb * n, ac, vc * n))
}

/// Relative volume and distance between the surfaces (m) within which the stated roof is the body.
const VOLUME_TOL: f64 = 1e-3;
const SURFACE_TOL: f64 = 2e-3;

/// Corners, edge middles and centres of every triangle of `a` lie on the surface of `b`.
fn lies_on(a: (&[P], &[[u32; 3]]), b: (&[P], &[[u32; 3]])) -> bool {
    let tris: Vec<[P; 3]> = b.1.iter().map(|t| t.map(|i| b.0[i as usize])).collect();
    let near = |p: P, t: &[P; 3]| {
        (0..3).all(|k| {
            let (lo, hi) = (
                t[0][k].min(t[1][k]).min(t[2][k]),
                t[0][k].max(t[1][k]).max(t[2][k]),
            );
            p[k] >= lo - SURFACE_TOL && p[k] <= hi + SURFACE_TOL
        }) && distance2(p, t[0], t[1], t[2]) <= SURFACE_TOL * SURFACE_TOL
    };
    // a sample mostly lies on the triangle that held the one before
    let mut last = 0;
    a.1.iter().all(|t| {
        let [p, q, r] = t.map(|i| a.0[i as usize]);
        let mix = |u: f64, v: f64, w: f64| [0, 1, 2].map(|k| p[k] * u + q[k] * v + r[k] * w);
        let third = 1.0 / 3.0;
        let samples = [
            p,
            q,
            r,
            mix(0.5, 0.5, 0.0),
            mix(0.0, 0.5, 0.5),
            mix(0.5, 0.0, 0.5),
            mix(third, third, third),
        ];
        samples.iter().all(|&s| {
            let found = tris
                .get(last)
                .is_some_and(|t| near(s, t))
                .then_some(last)
                .or_else(|| tris.iter().position(|t| near(s, t)));
            found.map(|i| last = i).is_some()
        })
    })
}

/// Checks `DDC_Roof` against the bodies of the file; roofs are built in one scratch model.
pub(super) struct Checker<'a> {
    /// Roof entity → its `DDC_Roof`.
    pub roofs: HashMap<u32, HashMap<String, String>>,
    /// GlobalId → roof entity.
    pub by_guid: HashMap<String, u32>,
    pub storey_of: &'a dyn Fn(u32) -> Option<usize>,
    pub ctx: &'a props::Ctx<'a>,
    pub scratch: Option<Model>,
    /// Levels (by elevation) and slab types (by layers) of the scratch model: an edit of it
    /// costs as much as it holds, so each is added once.
    pub levels: HashMap<u64, i64>,
    pub types: HashMap<String, i64>,
    pub built: HashMap<u32, i64>,
    pub checked: HashMap<u32, Result<Option<Why>, Why>>,
}

impl Checker<'_> {
    /// Err: keep the body. Ok with a text: trust the properties, but say so.
    pub(super) fn check(
        &mut self,
        rd: &mut Rd,
        pl: &mut Plan,
        id: u32,
        depth: u32,
    ) -> Result<Option<Why>, Why> {
        if let Some(v) = self.checked.get(&id) {
            return *v;
        }
        let v = self.verdict(rd, pl, id, depth);
        self.checked.insert(id, v);
        v
    }

    fn target(&self, x: &RoofExtras) -> Result<Option<u32>, Why> {
        x.join
            .as_ref()
            .map(|g| self.by_guid.get(g).copied().ok_or(NO_TARGET))
            .transpose()
    }

    fn verdict(
        &mut self,
        rd: &mut Rd,
        pl: &mut Plan,
        id: u32,
        depth: u32,
    ) -> Result<Option<Why>, Why> {
        let x = extras(self.roofs.get(&id).ok_or(BAD)?)?;
        if let Some(t) = self.target(&x)? {
            // a join chain that comes back to itself
            if depth > 32 {
                return Err(NO_TARGET);
            }
            self.check(rd, pl, t, depth + 1).map_err(|_| NO_TARGET)?;
        }
        let e = rd.f.get(id).ok_or(BAD)?;
        // a file without a body has nothing to disagree with
        if Rd::arg(&e, 6).as_ref().is_none() {
            return Ok(None);
        }
        let Ok((body, _)) = product_mesh(rd, &e) else {
            return Ok(Some(UNREAD));
        };
        let roof = self.build(rd, pl, id)?;
        let m = self.scratch.as_ref().ok_or(NOT_BUILT)?;
        let own = m.roof_mesh(roof).map_err(|_| NOT_BUILT)?;
        let points: Vec<P> = own.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
        let (a, b) = (
            (&points[..], &own.triangles[..]),
            (&body.p[..], &body.t[..]),
        );
        let (va, vb) = (volume(a.0, a.1).abs(), volume(b.0, b.1).abs());
        if (va - vb).abs() <= VOLUME_TOL * va && lies_on(a, b) && lies_on(b, a) {
            Ok(None)
        } else {
            Err(DIFFERS)
        }
    }

    /// The stated roof as rows of the scratch model: what no longer fits it is left out by the
    /// model there as in the project, and the comparison with the body decides.
    fn build(&mut self, rd: &Rd, pl: &mut Plan, id: u32) -> Result<i64, Why> {
        if let Some(r) = self.built.get(&id) {
            return Ok(*r);
        }
        let kv = self.roofs.get(&id).ok_or(BAD)?;
        let (offset, overhang, fascia, kind) = roof_spec(kv)?;
        let x = extras(kv)?;
        let join = match self.target(&x)? {
            Some(t) => Some(self.build(rd, pl, t)?),
            None => None,
        };
        if self.scratch.is_none() {
            self.scratch = Some(Model::open(":memory:").map_err(|_| NOT_BUILT)?);
        }
        let level = level_for(pl, (self.storey_of)(id), 0.0);
        let elevation = pl.levels[level].elevation;
        let layers = match layer_set(rd, self.ctx.material, self.ctx.typed, id) {
            Ok((_, _, _, layers, _)) => layers,
            Err(_) => vec![("Material".into(), 0.2)],
        };
        // the layer order does not change the body
        let layers: Vec<_> = layers
            .into_iter()
            .map(|(material, thickness)| ddc_model::LayerSpec {
                material,
                thickness,
            })
            .collect();
        let m = self.scratch.as_mut().ok_or(NOT_BUILT)?;
        let lv = match self.levels.get(&elevation.to_bits()) {
            Some(lv) => *lv,
            None => {
                let lv = m.add_level(&format!("{id}"), elevation).map_err(|_| NOT_BUILT)?;
                self.levels.insert(elevation.to_bits(), lv);
                lv
            }
        };
        let key: String = layers.iter().map(|l| format!("{:?} {};", l.material, l.thickness)).collect();
        let slab_type = match self.types.get(&key) {
            Some(t) => *t,
            None => {
                let t = m.add_slab_type(&format!("{id}"), &layers).map_err(|_| NOT_BUILT)?;
                self.types.insert(key, t);
                t
            }
        };
        let extruded = matches!(kind, RoofKind::Extrusion { .. });
        let spec = RoofSpec {
            level: lv,
            slab_type,
            offset,
            overhang,
            fascia,
            kind,
        };
        let db = m.sql();
        let put = |r: Result<(), ddc_model::Error>| r.map_err(|_| NOT_BUILT);
        let roof = ddc_model::put_roof(db, &spec, None).map_err(|_| NOT_BUILT)?;
        let arcs = x.arcs.clone().filter(|_| extruded);
        if arcs.is_some() || join.is_some() {
            let (bulges, w0) = arcs.unwrap_or_default();
            put(ddc_model::put_roof_ext(db, roof, &bulges, w0, join))?;
        }
        put(ddc_model::put_roof_eaves(db, roof, &x.eaves))?;
        for (dormer, ring) in &x.openings {
            let text = ddc_model::sketch_text(&host_voids::ring_sketch(ring));
            put(ddc_model::put_roof_opening(db, roof, &text, *dormer))?;
        }
        for &[cx, cy, width, length, curb] in &x.skylights {
            let k = SkylightSpec {
                roof,
                center: (cx, cy),
                width,
                length,
                curb,
            };
            ddc_model::put_skylight(db, &k).map_err(|_| NOT_BUILT)?;
        }
        self.built.insert(id, roof);
        Ok(roof)
    }
}
