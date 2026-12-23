// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point cloud tools: list the referenced clouds, place, show or hide them, and measure how far
//! the scan is from model elements. Clouds are references beside the model (the Point clouds
//! window holds the same list), so none of these changes the model or needs Apply. Each change
//! is kept: reset_view (or Undo in the window) brings the clouds back as they were.

use super::fmt::Out;
use super::session::{Core, Done, Handler};
use crate::pointcloud as pc;
use crate::pointcloud_fit as fit;
use ddc_ai::CallCx;
use ddc_io::pointcloud::{ColorMode, PointCloudRef};
use serde_json::{json, Value as J};

// A slice: the count can never drift from the entries.
pub const HANDLERS: &[(&str, Handler)] = &[
    ("pointcloud_list", pointcloud_list),
    ("pointcloud_place", pointcloud_place),
    ("pointcloud_toggle", pointcloud_toggle),
    ("pointcloud_deviation", pointcloud_deviation),
];

const COLORS: [(&str, ColorMode); 4] = [
    ("rgb", ColorMode::Rgb),
    ("intensity", ColorMode::Intensity),
    ("elevation", ColorMode::Elevation),
    ("single", ColorMode::Single),
];

fn color_name(m: ColorMode) -> &'static str {
    COLORS.iter().find(|c| c.1 == m).map_or("rgb", |c| c.0)
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn no_cloud() -> String {
    "no point cloud is referenced: the person adds one in the Point clouds window (E57, LAS, LAZ, PLY, PTS, XYZ); RCP/RCS must be exported from ReCap as E57 first".into()
}

/// The cloud the call names, by its pointcloud_list index.
fn index(a: &J, n: usize) -> Result<usize, String> {
    if n == 0 {
        return Err(no_cloud());
    }
    let i = a["cloud"]
        .as_u64()
        .ok_or("cloud: the index from pointcloud_list")? as usize;
    if i >= n {
        return Err(format!("cloud: {i} is not in the list (0..{})", n - 1));
    }
    Ok(i)
}

fn pointcloud_list(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let list = pc::clouds();
    let rows: Vec<J> = list
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let file = std::path::Path::new(&e.r.path)
                .file_name()
                .map_or_else(|| e.r.path.clone(), |f| f.to_string_lossy().into_owned());
            json!({
                "cloud": i,
                "name": e.r.name,
                "file": file,
                "points": e.data.cloud.len(),
                "visible": e.r.visible,
                "offset": e.r.offset.map(r3),
                "rotation_deg": r3(e.r.rotation_deg),
                "pivot": e.r.pivot.map(r3),
                "color": color_name(e.r.color),
            })
        })
        .collect();
    let mut o = Out::new(c.max_chars);
    o.put("clouds", &json!(rows));
    if !list.is_empty() {
        let floors: Vec<f64> = fit::floors_now().iter().map(|z| r3(*z)).collect();
        o.put("floor_heights", &json!(floors));
        o.put(
            "plan_slice",
            &json!({"on": pc::slice_on(), "above_level_m": [fit::BAND.0, fit::BAND.1]}),
        );
    }
    if let Some(h) = pc::heat() {
        o.put("deviation_shown", &stats_json(&h));
    }
    if list.is_empty() {
        o.put("note", &json!(no_cloud()));
    }
    Ok(o.finish().into())
}

fn pointcloud_place(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let list = pc::clouds();
    let i = index(a, list.len())?;
    let mut r: PointCloudRef = list[i].r.clone();
    if !a["offset"].is_null() {
        let v: Vec<f64> = a["offset"]
            .as_array()
            .map(|v| v.iter().filter_map(J::as_f64).collect())
            .unwrap_or_default();
        if v.len() != 3
            || v.iter()
                .any(|x| !x.is_finite() || x.abs() > ddc_ai::limits::SCHEMA_GEO.n() as f64)
        {
            return Err("offset: three numbers X, Y, Z in metres".into());
        }
        r.offset = [v[0], v[1], v[2]];
    }
    if !a["rotation_deg"].is_null() {
        let d = a["rotation_deg"]
            .as_f64()
            .filter(|d| d.is_finite() && d.abs() <= 360.0);
        r.rotation_deg = d.ok_or("rotation_deg: degrees from -360 to 360")?;
    }
    if let Some(s) = a["color"].as_str() {
        r.color = COLORS
            .iter()
            .find(|c| c.0 == s)
            .map(|c| c.1)
            .ok_or("color: rgb, intensity, elevation or single")?;
    }
    pc::ai_mark();
    pc::set_ref(i, r);
    // the pivot may be set by the move itself (a far survey cloud moved for the first time)
    let r = pc::clouds()[i].r.clone();
    let mut o = Out::new(c.max_chars);
    o.put("cloud", &json!(i));
    o.put("offset", &json!(r.offset.map(r3)));
    o.put("rotation_deg", &json!(r3(r.rotation_deg)));
    o.put("pivot", &json!(r.pivot.map(r3)));
    o.put("color", &json!(color_name(r.color)));
    Ok(o.finish().into())
}

fn pointcloud_toggle(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let list = pc::clouds();
    let on = a["visible"].as_bool().ok_or("visible: true or false")?;
    let which: Vec<usize> = if a["cloud"].is_null() {
        if list.is_empty() {
            return Err(no_cloud());
        }
        (0..list.len()).collect()
    } else {
        vec![index(a, list.len())?]
    };
    pc::ai_mark();
    for &i in &which {
        let mut r = list[i].r.clone();
        r.visible = on;
        pc::set_ref(i, r);
    }
    let mut o = Out::new(c.max_chars);
    o.put("clouds", &json!(which));
    o.put("visible", &json!(on));
    Ok(o.finish().into())
}

fn stats_json(h: &pc::Heat) -> J {
    let s = &h.stats;
    let mm = |v: f64| (v * 1000.0 * 10.0).round() / 10.0;
    json!({
        "elements": h.elements,
        "points_measured": s.n,
        "within_tolerance": s.within,
        "share_within": if s.n > 0 { (1000.0 * s.within as f64 / s.n as f64).round() / 10.0 } else { 0.0 },
        "tolerance_mm": mm(s.tol),
        "mean_mm": mm(s.mean),
        "median_mm": mm(s.p50),
        "p95_mm": mm(s.p95),
        "max_mm": mm(s.max),
        "reach_mm": mm(f64::from(h.max)),
        "in_front_beyond_tolerance": s.front,
        "behind_beyond_tolerance": s.behind,
        "mean_signed_mm": mm(s.mean_signed),
    })
}

fn pointcloud_deviation(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let vis: Vec<pc::Entry> = pc::clouds().into_iter().filter(|e| e.r.visible).collect();
    if vis.is_empty() {
        return Err(if pc::clouds().is_empty() {
            no_cloud()
        } else {
            "every cloud is hidden: show one with pointcloud_toggle first".into()
        });
    }
    let tol = match &a["tolerance_mm"] {
        J::Null => fit::TOL,
        v => {
            v.as_f64()
                .filter(|t| (0.1..=500.0).contains(t))
                .ok_or("tolerance_mm: from 0.1 to 500")?
                / 1000.0
        }
    };
    let color = a["color"].as_bool().unwrap_or(true);
    let sels: Vec<crate::editor::Sel> = if a["target"].is_null() {
        vec![]
    } else {
        let h = super::view_tools::hits(c, &a["target"])?;
        if h.keys.is_empty() {
            return Err("target: no element found".into());
        }
        h.keys
            .iter()
            .filter_map(|k| super::rows::sel_of(*k))
            .collect()
    };
    let (tris, n) = fit::triangles(&mut c.ed, &sels);
    if tris.is_empty() {
        return Err("no model geometry to measure against: the target has no 3D body".into());
    }
    let reach = fit::REACH.max(tol * 2.0);
    let h = fit::measure(tris, n, &vis, tol, reach, &mut |_, _| {
        !cx.cancel.is_cancelled()
    })
    .ok_or("cancelled")?;
    let mut o = Out::new(c.max_chars);
    o.put("deviation", &stats_json(&h));
    if h.stats.n == 0 {
        o.put("note", &json!("no scan point lies within reach of these elements: check the cloud placement with pointcloud_list"));
    }
    o.put("colored", &json!(color));
    if color {
        pc::ai_mark();
        pc::set_heat(Some(h));
    }
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::pure_exec::PureRun;
    use crate::pointcloud::{add, clouds, remove, Data, Entry, TEST_LOCK};
    use ddc_io::pointcloud::Cloud;
    use std::sync::Arc;

    /// A project with one 8 m wall, 0.2 m thick, its axis on y = 0, 3 m high.
    fn run() -> (PureRun, i64) {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let lv = ed.model.add_level("L0", 0.0).unwrap();
        let layer = ddc_model::LayerSpec {
            material: "masonry".into(),
            thickness: 0.2,
        };
        let wt = ed.model.add_wall_type("W200", &[layer]).unwrap();
        let w = ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (8.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        };
        let wall = ed.model.add_wall(&w).unwrap();
        ed.level = lv;
        ed.reload().unwrap();
        (PureRun::of_editor(&ed, "pointcloud_tools"), wall)
    }

    fn call(r: &mut PureRun, name: &str, args: J) -> (String, bool) {
        let o = r.call(name, &args);
        (o.text, o.is_error)
    }

    fn clear() {
        while !clouds().is_empty() {
            remove(0);
        }
        pc::set_heat(None);
        pc::ai_forget();
    }

    /// A scan of the wall's face y = -0.1, `off` metres in front of it (x 1..7, z 0.5..2.5).
    fn scan(off: f32) -> Entry {
        let mut c = Cloud::default();
        for i in 0..=60 {
            for k in 0..=20 {
                c.pos
                    .push([1.0 + i as f32 * 0.1, -0.1 - off, 0.5 + k as f32 * 0.1]);
            }
        }
        Entry {
            r: PointCloudRef::new("C:/scans/site.e57"),
            data: Arc::new(Data::new(c)),
        }
    }

    #[test]
    fn list_place_and_toggle_a_cloud() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let (mut r, _) = run();
        let (t, err) = call(&mut r, "pointcloud_list", json!({}));
        assert!(!err && t.contains("E57"), "{t}");
        let (t, err) = call(&mut r, "pointcloud_toggle", json!({"visible": false}));
        assert!(err && t.contains("no point cloud"), "{t}");
        add(scan(0.0));
        let (t, err) = call(&mut r, "pointcloud_list", json!({}));
        assert!(
            !err && t.contains("site.e57")
                && t.contains("1281")
                && t.contains("floor_heights")
                && t.contains("pivot"),
            "{t}"
        );
        let args = json!({"cloud": 0, "offset": [1.5, -2, 0.25], "rotation_deg": 90, "color": "elevation"});
        let (t, err) = call(&mut r, "pointcloud_place", args);
        assert!(!err, "{t}");
        let p = clouds()[0].r.clone();
        assert_eq!(
            (p.offset, p.rotation_deg, p.color),
            ([1.5, -2.0, 0.25], 90.0, ColorMode::Elevation)
        );
        let (t, err) = call(&mut r, "pointcloud_place", json!({"cloud": 3}));
        assert!(err && t.contains("not in the list"), "{t}");
        let (_, err) = call(
            &mut r,
            "pointcloud_place",
            json!({"cloud": 0, "offset": [1, 2]}),
        );
        assert!(err, "two numbers are refused");
        assert_eq!(
            clouds()[0].r.offset,
            [1.5, -2.0, 0.25],
            "a refused call changes nothing"
        );
        let (t, err) = call(&mut r, "pointcloud_toggle", json!({"visible": false}));
        assert!(!err && !clouds()[0].r.visible, "{t}");
        let (t, err) = call(&mut r, "pointcloud_deviation", json!({}));
        assert!(err && t.contains("hidden"), "{t}");
        let (_, err) = call(
            &mut r,
            "pointcloud_toggle",
            json!({"cloud": 0, "visible": true}),
        );
        assert!(!err && clouds()[0].r.visible);
        clear();
    }

    #[test]
    fn deviation_reports_the_scan_against_a_wall_and_colors_it() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let (mut r, wall) = run();
        add(scan(0.012));
        let (t, err) = call(&mut r, "pointcloud_deviation", json!({"tolerance_mm": 0}));
        assert!(err && t.contains("tolerance_mm"), "{t}");
        let args = json!({"target": {"refs": [format!("wall:{wall}")]}, "tolerance_mm": 20});
        let (t, err) = call(&mut r, "pointcloud_deviation", args);
        assert!(!err, "{t}");
        let h = pc::heat().expect("colored");
        assert_eq!((h.stats.n, h.stats.within), (1281, 1281), "{t}");
        assert!((h.stats.max - 0.012).abs() < 1e-4 && h.elements == 1, "{t}");
        assert!(
            h.stats.mean_signed > 0.0,
            "the scan is in front of the wall face: {t}"
        );
        assert!(t.replace(' ', "").contains("\"p95_mm\":12"), "{t}");
        // a tighter tolerance: none within; color false leaves the colors as they are
        pc::set_heat(None);
        let args = json!({"target": {"refs": [format!("wall:{wall}")]}, "tolerance_mm": 5, "color": false});
        let (t, err) = call(&mut r, "pointcloud_deviation", args);
        assert!(
            !err && t.replace(' ', "").contains("\"share_within\":0.0") && pc::heat().is_none(),
            "{t}"
        );
        // a scan placed far away: nothing measured, and the reply says why
        let mut p = clouds()[0].r.clone();
        p.offset = [0.0, -5.0, 0.0];
        pc::set_ref(0, p);
        let (t, err) = call(&mut r, "pointcloud_deviation", json!({}));
        assert!(!err && t.contains("no scan point"), "{t}");
        clear();
    }

    #[test]
    fn undo_and_reset_view_bring_back_what_the_assistant_changed() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let (mut r, wall) = run();
        add(scan(0.012));
        let before = clouds()[0].r.clone();
        assert!(!pc::ai_changed());
        let (t, err) = call(
            &mut r,
            "pointcloud_place",
            json!({"cloud": 0, "offset": [0, 0, 0.001]}),
        );
        assert!(!err, "{t}");
        let args = json!({"target": {"refs": [format!("wall:{wall}")]}});
        let (t, err) = call(&mut r, "pointcloud_deviation", args);
        assert!(!err && pc::heat().is_some(), "{t}");
        let (t, err) = call(&mut r, "pointcloud_toggle", json!({"visible": false}));
        assert!(!err && pc::ai_changed(), "{t}");
        assert!(pc::ai_undo(), "one step back");
        assert!(
            clouds()[0].r.visible && pc::heat().is_some(),
            "only the toggle is undone"
        );
        assert!(pc::ai_reset(), "reset view");
        assert!(
            clouds()[0].r == before && pc::heat().is_none(),
            "as before the first change"
        );
        assert!(!pc::ai_changed() && !pc::ai_reset() && !pc::ai_undo());
        clear();
    }
}
