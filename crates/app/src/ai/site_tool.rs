// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `site_context`: the imported neighbours and map data of the project, the distance from a point
//! to the closest one, and the hours of direct sun a point gets on a day with the neighbours'
//! shadows. The same numbers the Site window shows.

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

#[cfg(test)]
mod tests {
    use super::*;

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
