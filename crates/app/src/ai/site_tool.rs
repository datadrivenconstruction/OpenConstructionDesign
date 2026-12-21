// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `site_context`: the imported neighbours and map data of the project, the distance from a point
//! to the closest one, and the hours of direct sun a point gets on a day with the neighbours'
//! shadows. The same numbers the Site window shows. `convert_coordinates`: a position from one
//! coordinate system to another.

use super::fmt::Out;
use super::session::{Core, Done};
use ddc_io::site::sun::day_of_year;
use serde_json::{json, Value as J};

fn point(a: &J) -> Result<Option<[f64; 3]>, String> {
    let Some(v) = a.get("point").filter(|v| !v.is_null()) else { return Ok(None) };
    let n: Vec<f64> = v.as_array().map_or_else(Vec::new, |a| a.iter().filter_map(J::as_f64).collect());
    match n.as_slice() {
        [x, y] if x.is_finite() && y.is_finite() => Ok(Some([*x, *y, 0.0])),
        [x, y, z] if [x, y, z].iter().all(|v| v.is_finite()) => Ok(Some([*x, *y, *z])),
        _ => Err("point needs [x, y] or [x, y, z] in metres".into()),
    }
}

pub fn site_context(c: &mut Core, a: &J, _cx: &ddc_ai::CallCx<'_>) -> Result<Done, String> {
    let (rows, extra, credit) = facts(&mut c.ed, a)?;
    let mut o = Out::new(c.max_chars);
    o.put("total", &json!(rows.len()));
    o.list("layers", &rows);
    for (k, v) in &extra {
        o.put(k, v);
    }
    if !credit.is_empty() {
        o.put("attribution", &json!(credit));
    }
    Ok(o.finish().into())
}

type Facts = (Vec<J>, Vec<(&'static str, J)>, String);

fn facts(ed: &mut crate::editor::Editor, a: &J) -> Result<Facts, String> {
    let layers = ed.model.site_layers().map_err(|e| e.to_string())?;
    let rows: Vec<J> = layers
        .iter()
        .map(|l| json!({"id": l.id, "name": l.name, "source": l.source, "crs": l.src_crs, "items": l.n_items, "visible": l.visible}))
        .collect();
    let p = point(a)?;
    let mut extra: Vec<(&'static str, J)> = vec![];
    if let Some(p) = p {
        match crate::site_ctx::nearest(ed, p[0], p[1]) {
            Some((name, kind, d, at)) => extra.push((
                "nearest",
                json!({"name": name, "kind": kind.key(), "distance_m": (d * 1000.0).round() / 1000.0, "at": [at[0], at[1]]}),
            )),
            None => extra.push(("nearest", J::Null)),
        }
    }
    let (month, day) = (a["month"].as_u64(), a["day"].as_u64());
    if month.is_some() || day.is_some() {
        let (Some(m), Some(d)) = (month, day) else { return Err("the sun needs month and day".into()) };
        let doy = day_of_year(2026, m as u32, d as u32).ok_or("no such day: month 1-12, day within it")?;
        let s = ed.model.site().map_err(|e| e.to_string())?;
        if s.latitude == 0.0 && s.longitude == 0.0 {
            return Err("the project has no latitude and longitude: set them in the Site window".into());
        }
        let at = p.unwrap_or([0.0; 3]);
        // the third number is the height above the ground (1.5 m when left out)
        let at = [at[0], at[1], crate::site_ctx::ground_z(ed, at[0], at[1]) + if p.is_some_and(|p| p[2] != 0.0) { at[2] } else { 1.5 }];
        let occ = crate::site_ctx::occluders(ed);
        let free = ddc_io::site::sun::Occluders::default().sunlit_hours(at, s.latitude, doy, s.north_deg, 5.0);
        let lit = occ.sunlit_hours(at, s.latitude, doy, s.north_deg, 5.0);
        let r = |v: f64| (v * 100.0).round() / 100.0;
        extra.push((
            "sun",
            json!({"point": at, "day_of_year": doy, "daylight_hours": r(free), "sunlit_hours": r(lit), "shadowing_buildings": occ.len()}),
        ));
    }
    Ok((rows, extra, crate::site_ctx::attribution(ed)))
}

/// `convert_coordinates`: a position from one coordinate system to another, with the accuracy
/// and the credit of the model that was used. Never downloads: a missing grid is named.
pub fn convert_coordinates(c: &mut Core, a: &J, _cx: &ddc_ai::CallCx<'_>) -> Result<Done, String> {
    let mut o = Out::new(c.max_chars);
    for (k, v) in converted(a)? {
        o.put(k, &v);
    }
    Ok(o.finish().into())
}

fn converted(a: &J) -> Result<Vec<(&'static str, J)>, String> {
    let code = |k: &str| a[k].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("`{k}` needs a code such as EPSG:25832"));
    let (from, to) = (code("from")?, code("to")?);
    let p: Vec<f64> = a["point"].as_array().map_or_else(Vec::new, |v| v.iter().filter_map(J::as_f64).collect());
    let (x, y, h) = match p.as_slice() {
        [x, y] => (*x, *y, None),
        [x, y, h] => (*x, *y, Some(*h)),
        _ => return Err("`point` needs [x, y] or [x, y, height]; longitude comes before latitude".into()),
    };
    let (px, py, ph, src, dst) = crate::crs_ui::convert(from, to, x, y, h)?;
    // degrees to 1e-9 (0.1 mm), metres to 0.1 mm
    let r = |v: f64, k: f64| (v * k).round() / k;
    let k = if dst.is_geographic() { 1e9 } else { 1e4 };
    let mut out = vec![("to", json!({"code": dst.code, "name": dst.name}))];
    out.push(("point", ph.map_or_else(|| json!([r(px, k), r(py, k)]), |z| json!([r(px, k), r(py, k), r(z, 1e4)]))));
    let used: Vec<_> = [&src, &dst].into_iter().filter_map(|c| c.national()).collect();
    if h.is_some() {
        let of = |c: &ddc_io::site::crs::Crs| c.national().map_or("ellipsoidal", |s| s.heights);
        out.push(("heights", json!({"from": of(&src), "to": of(&dst)})));
    }
    let accuracy = if src.code != dst.code && src.hub() != dst.hub() {
        json!(format!("metres: {} and {} are taken as equal", src.hub(), dst.hub()))
    } else {
        let one = |s: &&'static ddc_io::site::national::National| {
            match s.fit_m {
                Some((h, v)) => json!({"system": s.code, "agrees_with_publisher_m": [h, v], "model_m": [s.model_m.0, s.model_m.1]}),
                None => json!({"system": s.code, "agrees_with_publisher_m": "not checked against official control points"}),
            }
        };
        json!(used.iter().map(one).collect::<Vec<_>>())
    };
    out.push(("accuracy", accuracy));
    if h.is_none() && used.iter().any(|s| s.datum.is_some()) {
        out.push(("note", json!("no height given: the position is taken on the ellipsoid, which can move it by centimetres")));
    }
    let mut credit: Vec<&str> = used.iter().flat_map(|s| s.sources()).map(|s| s.attribution).collect();
    if used.iter().any(|s| s.params_url == ddc_io::site::national::EPSG_TERMS) {
        credit.push(ddc_io::site::national::EPSG_CREDIT);
    }
    if !credit.is_empty() {
        out.push(("attribution", json!(credit)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_are_converted_with_accuracy_and_a_missing_grid_is_named() {
        // swisstopo, formulas and constants, section 7.1: Zimmerwald (ETRS89 to LV95)
        let (lon, lat) = (7.0 + 27.0 / 60.0 + 54.983506 / 3600.0, 46.0 + 52.0 / 60.0 + 37.540562 / 3600.0);
        let out = converted(&json!({"from": "EPSG:4258", "to": "EPSG:2056", "point": [lon, lat]})).unwrap();
        let get = |k: &str| out.iter().find(|(n, _)| *n == k).map(|x| x.1.clone());
        let p = get("point").unwrap();
        assert!((p[0].as_f64().unwrap() - 2_602_030.740).abs() < 0.05 && (p[1].as_f64().unwrap() - 1_191_775.030).abs() < 0.05, "{p}");
        assert!(get("note").is_some() && get("attribution").unwrap().to_string().contains("swisstopo"));
        assert_eq!(get("accuracy").unwrap()[0]["system"], "EPSG:2056");
        // WGS 84 is not ETRS89 to the centimetre, and the reply says so
        let out = converted(&json!({"from": "EPSG:4326", "to": "EPSG:2056", "point": [lon, lat]})).unwrap();
        assert!(out.iter().any(|(k, v)| *k == "accuracy" && v.as_str().is_some_and(|t| t.starts_with("metres"))));
        assert!(converted(&json!({"from": "EPSG:4258", "point": [lon, lat]})).unwrap_err().contains("`to`"));
        assert!(converted(&json!({"from": "EPSG:4258", "to": "EPSG:25832", "point": [lon]})).is_err());
        assert!(converted(&json!({"from": "EPSG:4258", "to": "EPSG:28992", "point": [5.0, 52.0]})).unwrap_err().contains("RD New"));
    }

    #[test]
    fn the_tool_reports_layers_distance_and_sun_of_the_site() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let (rows, extra, _) = facts(&mut ed, &json!({})).unwrap();
        assert!(rows.is_empty() && extra.is_empty());
        let bytes = include_bytes!("../../../io/src/site/samples/blocks.geojson");
        let o = ddc_io::site::import::Options::default();
        crate::site_ctx::import_bytes(&mut ed, bytes, "blocks.geojson", &o).unwrap();
        let (rows, extra, _) = facts(&mut ed, &json!({"point": [0.0, 0.0]})).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0]["items"].as_i64().unwrap() > 0);
        assert!(extra.iter().any(|(k, _)| *k == "nearest"));
        assert!(facts(&mut ed, &json!({"point": [1.0]})).is_err());
        assert!(facts(&mut ed, &json!({"month": 6})).is_err());
        assert!(facts(&mut ed, &json!({"month": 2, "day": 30})).is_err());
        // the import placed the project on the map: the sun of a day is counted and never exceeds the daylight
        let (_, sun, _) = facts(&mut ed, &json!({"point": [0.0, 0.0, 0.0], "month": 6, "day": 21})).unwrap();
        let sun = &sun.iter().find(|(k, _)| *k == "sun").unwrap().1;
        let (lit, free) = (sun["sunlit_hours"].as_f64().unwrap(), sun["daylight_hours"].as_f64().unwrap());
        assert!(free > 8.0 && lit <= free, "{sun}");
        // a project with no place cannot say how the sun goes
        let mut bare = crate::editor::Editor::new_in_memory().unwrap();
        assert!(facts(&mut bare, &json!({"month": 6, "day": 21})).unwrap_err().contains("latitude"));
    }
}
