// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generic solids written by this exporter (property set `DDC_GenericSolid`) come back as exact
//! solid rows with their semantic IFC class. A product that does not fit (foreign units, no
//! storey, a class no solid takes, a bad definition) is left to the other import paths.

use std::collections::{HashMap, HashSet};

use ddc_geom::{v3, V3};
use ddc_model::{Form, MassSpec, SolidFrame, SolidIfc, SolidSpec, SOLID_IFC_CLASSES};

use super::{Entity, Plan, Rd, Why};

/// One solid of the plan; `spec.level` is set when the plan is committed.
#[derive(Debug, Clone, PartialEq)]
pub struct PSolid {
    pub level: usize,
    pub spec: SolidSpec,
}

/// One mass of the plan; `spec.level` is set when the plan is committed.
#[derive(Debug, Clone, PartialEq)]
pub struct PMass {
    pub level: usize,
    pub spec: MassSpec,
}

/// Largest distance of a corner of one body from the edges of the other, metres: the rounding of
/// the file.
const SAME: f64 = 1e-4;

/// Volume and centroid of a closed set of triangles.
fn extent(tris: &[[V3; 3]]) -> Option<(f64, V3)> {
    let o = tris.first()?[0];
    let (mut vol, mut mom) = (0.0, v3(0.0, 0.0, 0.0));
    for t in tris {
        let [a, b, c] = t.map(|p| p - o);
        let d = a.cross(b).dot(c) / 6.0;
        vol += d;
        mom = mom + (a + b + c) * (d / 4.0);
    }
    (vol.abs() > 1e-12).then(|| (vol.abs(), o + mom * (1.0 / vol)))
}

/// Every end of the edges `of` lies on an edge of `on`.
fn corners_on(of: &[[V3; 2]], on: &[[V3; 2]]) -> bool {
    let cell = |p: V3| [p.x, p.y, p.z].map(|c| (c / SAME).round() as i64);
    let ends: HashSet<[i64; 3]> = on.iter().flatten().map(|p| cell(*p)).collect();
    let mut seen = HashSet::new();
    of.iter().flatten().all(|p| {
        let k = cell(*p);
        ends.contains(&k)
            || !seen.insert(k)
            || on.iter().any(|[a, b]| {
                let d = *b - *a;
                let t = ((*p - *a).dot(d) / d.dot(d).max(1e-18)).clamp(0.0, 1.0);
                (*a + d * t - *p).len() < SAME
            })
    })
}

/// Mass from the values `kv` of the `DDC_MassForm` set of the proxy `e` on the storey with that
/// index and elevation. `drawn`: the body of the proxy in metres, as (points, triangles).
pub(super) fn mass(
    e: &Entity,
    kv: &HashMap<String, String>,
    storey: Option<(usize, f64)>,
    drawn: (&[[f64; 3]], &[[u32; 3]]),
) -> Result<PMass, Why> {
    let (level, elev) = storey.ok_or("DDC_MassForm outside a storey")?;
    let bad = "bad DDC_MassForm";
    let def: serde_json::Value = serde_json::from_str(kv.get("Definition").ok_or(bad)?).map_err(|_| bad)?;
    let form = Form::from_json(&def).map_err(|_| bad)?;
    let body = form.eval().map_err(|_| bad)?.translated(v3(0.0, 0.0, elev));
    let fans: Vec<[V3; 3]> =
        body.polys.iter().flat_map(|p| (2..p.pts.len()).map(|i| [p.pts[0], p.pts[i - 1], p.pts[i]])).collect();
    let (pts, rings) = body.polygon_rings(1e-7);
    let edges: Vec<[V3; 2]> = rings
        .iter()
        .flat_map(|r| (0..r.len()).map(|i| [pts[r[i] as usize], pts[r[(i + 1) % r.len()] as usize]]))
        .collect();
    let at = |i: u32| drawn.0.get(i as usize).map(|p| v3(p[0], p[1], p[2]));
    let tris: Vec<[V3; 3]> = drawn.1.iter().filter_map(|t| Some([at(t[0])?, at(t[1])?, at(t[2])?])).collect();
    let sides: Vec<[V3; 2]> = tris.iter().flat_map(|[a, b, c]| [[*a, *b], [*b, *c], [*c, *a]]).collect();
    // another program may have moved, cut or reshaped the proxy and kept the set: its body counts.
    // Any cut makes a new corner or takes one away, however large the mass is
    let (Some(a), Some(b)) = (extent(&fans), extent(&tris)) else { return Err(bad) };
    let same = (a.0 - b.0).abs() <= 1e-4 * body.area() && (a.1 - b.1).len() < 1e-3;
    if !same || !corners_on(&sides, &edges) || !corners_on(&edges, &sides) {
        return Err("the body of a mass was changed by another program: read as a plain body");
    }
    let spec = MassSpec {
        level: 0,
        name: Rd::arg(e, 2).as_str().unwrap_or_default().to_string(),
        void: false,
        inplace: kv.get("Use").is_some_and(|u| u == "in-place"),
        form,
    };
    Ok(PMass { level, spec })
}

/// Class of an entity type: None for the generic proxy, Err for a type no solid takes.
fn class_of(ty: &str, e: &Entity) -> Result<Option<SolidIfc>, Why> {
    if ty == "IFCBUILDINGELEMENTPROXY" {
        // IFC2X3 has no shading device; the export names it in ObjectType
        let ot = Rd::arg(e, 4).as_str().unwrap_or("");
        return Ok(ot.strip_prefix("IfcShadingDevice").and_then(|rest| {
            let pre = rest.strip_prefix('.');
            (rest.is_empty() || pre.is_some())
                .then(|| SolidIfc::new("IfcShadingDevice", pre).ok())
                .flatten()
        }));
    }
    let Some((name, _)) = SOLID_IFC_CLASSES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(ty))
    else {
        return Err("not a class a solid takes");
    };
    let pre = Rd::arg(e, SolidIfc::predefined_at(name)).as_enum();
    // a type this model does not know (a newer schema) keeps the class, not the type
    SolidIfc::new(name, pre)
        .or_else(|_| SolidIfc::new(name, None))
        .map(Some)
        .map_err(|_| "not a class a solid takes")
}

/// Work plane from the `Plane` text: origin, x, y, z as twelve numbers.
fn plane(t: &str) -> Option<SolidFrame> {
    let v: Vec<f64> = t
        .split_whitespace()
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    if v.len() != 12 || !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    let p = |i: usize| v3(v[i], v[i + 1], v[i + 2]);
    Some(SolidFrame {
        o: p(0),
        x: p(3),
        y: p(6),
        z: p(9),
    })
}

/// Adds the product `e` of type `ty` with its `DDC_GenericSolid` values `kv` to the plan.
pub(super) fn read(
    pl: &mut Plan,
    scale: f64,
    ty: &str,
    e: &Entity,
    kv: &HashMap<String, String>,
    storey: Option<usize>,
) -> Result<(), Why> {
    // the set holds metres; a file in other units was rewritten by another tool
    if (scale - 1.0).abs() > 1e-12 {
        return Err("DDC_GenericSolid in a file not in metres");
    }
    let level = storey.ok_or("DDC_GenericSolid outside a storey")?;
    let ifc = class_of(ty, e)?;
    let bad = "bad DDC_GenericSolid";
    let def: serde_json::Value =
        serde_json::from_str(kv.get("Definition").ok_or(bad)?).map_err(|_| bad)?;
    let form = ddc_model::form_of(&def).map_err(|_| bad)?;
    let frame = plane(kv.get("Plane").ok_or(bad)?).ok_or(bad)?;
    if !frame.is_valid() {
        return Err(bad);
    }
    ddc_geom::gsolid::validate(&form).map_err(|_| bad)?;
    let spec = SolidSpec {
        level: 0,
        name: Rd::arg(e, 2).as_str().unwrap_or_default().to_string(),
        void: false,
        material: kv.get("Material").cloned().unwrap_or_default(),
        frame,
        form,
        ifc,
    };
    pl.solids.push(PSolid { level, spec });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::plane;

    /// A small pocket, a hole and a cut corner are seen on a large body.
    #[test]
    fn a_small_cut_moves_a_corner_off_the_edges() {
        use super::{corners_on, Form, V3};
        use ddc_geom::v3;
        use ddc_model::BoolOp;
        let edges = |f: &Form| -> Vec<[V3; 2]> {
            let (p, rings) = f.eval().unwrap().polygon_rings(1e-7);
            rings
                .iter()
                .flat_map(|r| (0..r.len()).map(|i| [p[r[i] as usize], p[r[(i + 1) % r.len()] as usize]]))
                .collect()
        };
        let cube = |lo: (f64, f64, f64), hi: (f64, f64, f64)| Form::Cuboid { lo, hi };
        let tower = cube((0.0, 0.0, 0.0), (40.0, 40.0, 100.0));
        let whole = edges(&tower);
        assert!(corners_on(&whole, &whole));
        let shifted: Vec<[V3; 2]> = whole.iter().map(|e| e.map(|p| p + v3(1e-6, 0.0, 0.0))).collect();
        assert!(corners_on(&shifted, &whole));
        for (lo, hi) in [
            ((20.0, 20.0, 99.9), (20.1, 20.1, 101.0)),
            ((20.0, -1.0, 50.0), (20.1, 41.0, 50.1)),
            ((39.9, 39.9, 99.9), (41.0, 41.0, 101.0)),
        ] {
            let cut = Form::Bool { op: BoolOp::Subtract, a: Box::new(tower.clone()), b: Box::new(cube(lo, hi)) };
            let cut = edges(&cut);
            assert!(!corners_on(&cut, &whole) || !corners_on(&whole, &cut), "{lo:?}");
        }
    }

    #[test]
    fn plane_reads_twelve_numbers_and_refuses_the_rest() {
        let f = plane("1.0 2.0 3.5 1.0 0.0 0.0 0.0 1.0 0.0 0.0 0.0 1.0").unwrap();
        assert_eq!((f.o.x, f.o.y, f.o.z), (1.0, 2.0, 3.5));
        assert!(f.is_valid());
        assert!(plane("1 2 3").is_none());
        assert!(plane("1 2 3 1 0 0 0 1 0 0 0 x").is_none());
        assert!(plane("NaN 2 3 1 0 0 0 1 0 0 0 1").is_none());
    }
}
