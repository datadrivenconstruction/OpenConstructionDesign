// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GeoJSON (RFC 7946): footprints, parcels, roads and points as site items. A position without
//! height has `z = NaN` until `import` gives it the ground height.

use super::{Item, Kind, Parsed};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const HEIGHT_KEYS: [&str; 6] = ["height", "building:height", "measuredheight", "measured_height", "height_m", "hoehe"];
const LEVEL_KEYS: [&str; 6] = ["building:levels", "levels", "stories", "storeys", "floors", "anzahl_geschosse"];
const MAX_PROPS: usize = 16;

fn num(v: &Value) -> Option<f64> {
    let x = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => {
            // num-lint: numbers in text attributes of a data file, both decimal marks
            let t = s.trim().trim_end_matches(['m', 'M']).trim().replace(',', ".");
            // num-lint: as above
            t.parse::<f64>().ok()?
        }
        _ => return None,
    };
    (x.is_finite() && x > 0.0).then_some(x)
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => (!s.trim().is_empty()).then(|| s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Properties with lower-case keys.
fn lower(p: &Map<String, Value>) -> BTreeMap<String, &Value> {
    p.iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).collect()
}

fn height_of(p: &BTreeMap<String, &Value>, level_height: f64) -> f64 {
    for k in HEIGHT_KEYS {
        if let Some(h) = p.get(k).and_then(|v| num(v)) {
            return h;
        }
    }
    for k in LEVEL_KEYS {
        if let Some(n) = p.get(k).and_then(|v| num(v)) {
            return n.round().max(1.0) * level_height;
        }
    }
    0.0
}

fn has(p: &BTreeMap<String, &Value>, k: &str) -> bool {
    p.get(k).is_some_and(|v| !matches!(v, Value::Null) && text(v).is_none_or(|t| t != "no"))
}

fn is(p: &BTreeMap<String, &Value>, k: &str, any: &[&str]) -> bool {
    p.get(k).and_then(|v| text(v)).is_some_and(|t| any.contains(&t.to_ascii_lowercase().as_str()))
}

fn classify(p: &BTreeMap<String, &Value>, polygon: bool, height: f64) -> Kind {
    let class = ["type", "class", "featuretype", "kind", "layer"]
        .iter()
        .filter_map(|k| p.get(*k).and_then(|v| text(v)))
        .map(|t| t.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let c = |w: &[&str]| class.iter().any(|t| w.contains(&t.as_str()));
    if has(p, "building") || has(p, "building:part") || has(p, "building:levels") || c(&["building", "buildings", "gebaeude", "gebäude"]) {
        return Kind::Building;
    }
    if has(p, "highway") || has(p, "railway") || has(p, "aeroway") || c(&["road", "roads", "street", "strasse", "straße", "railway"]) {
        return Kind::Road;
    }
    if has(p, "waterway") || has(p, "water") || is(p, "natural", &["water", "bay", "wetland"]) || is(p, "landuse", &["reservoir", "basin"]) || c(&["water"]) {
        return Kind::Water;
    }
    if is(p, "natural", &["wood", "scrub", "grassland", "tree", "tree_row"])
        || is(p, "landuse", &["forest", "grass", "meadow", "park", "orchard", "vineyard", "village_green"])
        || is(p, "leisure", &["park", "garden", "pitch", "playground"])
        || c(&["green", "vegetation", "park"])
    {
        return Kind::Green;
    }
    if has(p, "parcel") || has(p, "parcel_id") || has(p, "parcelid") || has(p, "cadastral") || has(p, "flurstueck") || has(p, "lot") || has(p, "landuse") || c(&["parcel", "parcels", "lot", "cadastre", "cadastral"]) {
        return Kind::Parcel;
    }
    if polygon {
        if height > 0.0 {
            Kind::Building
        } else {
            Kind::Parcel
        }
    } else {
        Kind::Other
    }
}

fn position(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() < 2 {
        return None;
    }
    let x = a[0].as_f64()?;
    let y = a[1].as_f64()?;
    let z = a.get(2).and_then(Value::as_f64).unwrap_or(f64::NAN);
    (x.is_finite() && y.is_finite()).then_some([x, y, z])
}

/// Consecutive repeats and the closing repeat of a ring removed.
fn clean(mut pts: Vec<[f64; 3]>, closed: bool) -> Vec<[f64; 3]> {
    pts.dedup_by(|a, b| a[0] == b[0] && a[1] == b[1]);
    if closed && pts.len() > 1 {
        let (f, l) = (pts[0], pts[pts.len() - 1]);
        if f[0] == l[0] && f[1] == l[1] {
            pts.pop();
        }
    }
    pts
}

fn path(v: &Value, closed: bool) -> Option<Vec<[f64; 3]>> {
    let pts: Option<Vec<[f64; 3]>> = v.as_array()?.iter().map(position).collect();
    let pts = clean(pts?, closed);
    let need = if closed { 3 } else { 2 };
    (pts.len() >= need).then_some(pts)
}

fn polygon(v: &Value) -> Option<Vec<Vec<[f64; 3]>>> {
    let rings: Vec<Vec<[f64; 3]>> = v.as_array()?.iter().filter_map(|r| path(r, true)).collect();
    // the outer ring must be readable, or the polygon is lost
    let first_ok = path(v.as_array()?.first()?, true).is_some();
    (first_ok && !rings.is_empty()).then_some(rings)
}

/// One geometry as shapes: (rings, closed).
fn shapes(g: &Value, out: &mut Vec<(Vec<Vec<[f64; 3]>>, bool)>, bad: &mut usize) {
    let c = &g["coordinates"];
    match g["type"].as_str() {
        Some("Point") => match position(c) {
            Some(p) => out.push((vec![vec![p]], false)),
            None => *bad += 1,
        },
        Some("MultiPoint") => {
            for p in c.as_array().into_iter().flatten() {
                match position(p) {
                    Some(p) => out.push((vec![vec![p]], false)),
                    None => *bad += 1,
                }
            }
        }
        Some("LineString") => match path(c, false) {
            Some(p) => out.push((vec![p], false)),
            None => *bad += 1,
        },
        Some("MultiLineString") => {
            for l in c.as_array().into_iter().flatten() {
                match path(l, false) {
                    Some(p) => out.push((vec![p], false)),
                    None => *bad += 1,
                }
            }
        }
        Some("Polygon") => match polygon(c) {
            Some(r) => out.push((r, true)),
            None => *bad += 1,
        },
        Some("MultiPolygon") => {
            for p in c.as_array().into_iter().flatten() {
                match polygon(p) {
                    Some(r) => out.push((r, true)),
                    None => *bad += 1,
                }
            }
        }
        Some("GeometryCollection") => {
            for g in g["geometries"].as_array().into_iter().flatten() {
                shapes(g, out, bad);
            }
        }
        _ => *bad += 1,
    }
}

/// Reads GeoJSON. `force` makes every feature of that kind; `level_height` is metres per storey
/// for features that give a number of storeys and no height.
pub fn parse_geojson(bytes: &[u8], force: Option<Kind>, level_height: f64) -> Result<Parsed, String> {
    let v: Value = serde_json::from_slice(super::strip_bom(bytes)).map_err(|e| format!("GeoJSON: {e}"))?;
    let mut out = Parsed { crs: v["crs"]["properties"]["name"].as_str().map(str::to_string), ..Default::default() };
    let features: Vec<Value> = match v["type"].as_str() {
        Some("FeatureCollection") => v["features"].as_array().cloned().unwrap_or_default(),
        Some("Feature") => vec![v.clone()],
        Some(_) => vec![serde_json::json!({ "type": "Feature", "geometry": v.clone(), "properties": null })],
        None => return Err("GeoJSON: no type".into()),
    };
    let empty = Map::new();
    for (fi, f) in features.iter().enumerate() {
        let props = f["properties"].as_object().unwrap_or(&empty);
        let lp = lower(props);
        let mut sh = vec![];
        let mut bad = 0;
        if f["geometry"].is_null() {
            out.skipped += 1;
            continue;
        }
        shapes(&f["geometry"], &mut sh, &mut bad);
        out.skipped += bad;
        let height = height_of(&lp, level_height);
        let name = ["name", "name:en", "bezeichnung", "addr:housenumber", "title"]
            .iter()
            .find_map(|k| lp.get(*k).and_then(|v| text(v)))
            .unwrap_or_default();
        let id = f["id"]
            .as_str()
            .map(str::to_string)
            .or_else(|| f["id"].as_i64().map(|n| n.to_string()))
            .or_else(|| ["id", "gml_id", "osm_id", "@id", "objectid"].iter().find_map(|k| lp.get(*k).and_then(|v| text(v))))
            .unwrap_or_else(|| format!("f{fi}"));
        let mut kept = BTreeMap::new();
        for (k, v) in &lp {
            if kept.len() >= MAX_PROPS {
                break;
            }
            if let Some(t) = text(v) {
                if t.chars().count() <= 120 {
                    kept.insert(k.clone(), t);
                }
            }
        }
        let n = sh.len();
        for (si, (rings, closed)) in sh.into_iter().enumerate() {
            let kind = force.unwrap_or_else(|| classify(&lp, closed, height));
            let h = if closed { height } else { 0.0 };
            out.items.push(Item {
                kind,
                name: name.clone(),
                id: if n > 1 { format!("{id}#{si}") } else { id.clone() },
                lod: if kind == Kind::Building && h > 0.0 { 1.0 } else { 0.0 },
                height: h,
                rings,
                closed,
                mesh: None,
                props: kept.clone(),
            });
        }
    }
    if out.items.is_empty() {
        return Err("GeoJSON: no usable geometry".into());
    }
    Ok(out)
}
