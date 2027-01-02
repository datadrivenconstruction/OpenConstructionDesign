// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `{"arc": [x, y]}` in an outline or a railing path: the edge from the point before to the point
//! after runs as an arc through it, written out as short chords.

use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol};
use serde_json::{json, Value as J};

/// The farthest a chord may lie from its arc, metres.
const SAG: f64 = 0.01;

/// Writes the arcs of every outline and path of the create items out as points.
pub fn expand(call: &mut J) -> Result<(), String> {
    for item in call["items"].as_array_mut().into_iter().flatten() {
        let Some(item) = item.as_object_mut() else { continue };
        for key in ["outer", "ring", "path"] {
            if let Some(J::Array(points)) = item.get_mut(key) {
                *points = chords(points, key != "path")?;
            }
        }
        if let Some(J::Array(holes)) = item.get_mut("holes") {
            for hole in holes.iter_mut().filter_map(J::as_array_mut) {
                *hole = chords(hole, true)?;
            }
        }
    }
    Ok(())
}

/// A third number on a point of a slab or roof outline is read by nothing: refused, so a round
/// edge is never built straight without a word.
pub fn straight_points_only(call: &J) -> Result<(), String> {
    for item in call["items"].as_array().into_iter().flatten() {
        let holes = item["holes"].as_array().into_iter().flatten();
        let outlines = [&item["outer"], &item["ring"]].into_iter().chain(holes);
        let bent = |p: &&J| p.get(2).is_some_and(|z| z.as_f64() != Some(0.0));
        if let Some(p) = outlines.filter_map(J::as_array).flatten().find(bent) {
            return Err(format!(
                "point {p}: a floor, ceiling or roof outline takes [x, y] only, a third number is not read; \
                 for a round edge put {{\"arc\": [x, y]}} between the two points it joins"
            ));
        }
    }
    Ok(())
}

fn chords(points: &[J], closed: bool) -> Result<Vec<J>, String> {
    if points.iter().all(|p| p.get("arc").is_none()) {
        return Ok(points.to_vec());
    }
    let xy = |p: &J| Some(v2(p.get(0)?.as_f64()?, p.get(1)?.as_f64()?));
    let n = points.len();
    let mut out = vec![];
    for (i, p) in points.iter().enumerate() {
        let Some(via) = p.get("arc") else {
            out.push(p.clone());
            continue;
        };
        let wrong = || "{\"arc\": [x, y]} stands between the two points its edge joins".to_string();
        let prev = if i > 0 { &points[i - 1] } else if closed { &points[n - 1] } else { return Err(wrong()) };
        let next = if i + 1 < n { &points[i + 1] } else if closed { &points[0] } else { return Err(wrong()) };
        let (Some(a), Some(m), Some(b)) = (xy(prev), xy(via), xy(next)) else { return Err(wrong()) };
        let arc = ArcAxis::through(a, m, b, Tol::default())
            .map_err(|_| format!("no arc runs from [{}, {}] through [{}, {}] to [{}, {}]", a.x, a.y, m.x, m.y, b.x, b.y))?;
        let step = 2.0 * (1.0 - (SAG / arc.radius).min(1.0)).acos();
        let parts = ((arc.sweep.abs() / step.max(1e-3)).ceil() as usize).clamp(4, 96);
        // a path keeps its rise: z runs along the arc, through the middle point's when it has one
        let z = prev.get(2).and_then(J::as_f64).zip(next.get(2).and_then(J::as_f64));
        let turned = ((m.y - arc.center.y).atan2(m.x - arc.center.x) - arc.start) * arc.sweep.signum();
        let tm = (turned.rem_euclid(std::f64::consts::TAU) / arc.sweep.abs()).clamp(1e-6, 1.0 - 1e-6);
        let zm = via.get(2).and_then(J::as_f64);
        for k in 1..parts {
            let t = k as f64 / parts as f64;
            let q = arc.point_at(arc.length() * t);
            let (x, y) = ((q.x * 1e6).round() / 1e6, (q.y * 1e6).round() / 1e6);
            out.push(match z {
                Some((z0, z1)) => {
                    let z = match zm {
                        Some(zm) if t <= tm => z0 + (zm - z0) * t / tm,
                        Some(zm) => zm + (z1 - zm) * (t - tm) / (1.0 - tm),
                        None => z0 + (z1 - z0) * t,
                    };
                    json!([x, y, z])
                }
                None => json!([x, y]),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bulge_on_an_outline_point_is_refused_not_dropped() {
        let fx = crate::geom_props::tests::fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "slab_bulge");
        let square = json!([[100, 100], [104, 100], [104, 104], [100, 104]]);
        let bent = json!([[100, 100, 0.4], [104, 100], [104, 104], [100, 104]]);
        let hole = json!([[101, 101, 1.0], [103, 101, 1.0], [103, 103]]);
        for (cat, item) in [
            ("floor", json!({"outer": bent})),
            ("slab", json!({"outline": bent})),
            ("floor", json!({"outer": square, "holes": [hole]})),
            ("roof", json!({"ring": bent})),
            ("ceiling", json!({"outer": bent})),
        ] {
            let o = run.call("create_elements", &json!({"title": "Deck", "cat": cat, "items": [item]}));
            assert!(o.is_error && o.text.contains("third number"), "{cat}: {}", o.text);
        }
        let round = json!([[100, 100], {"arc": [102, 99]}, [104, 100], [104, 104], [100, 104]]);
        let o = run.call("create_elements", &json!({"title": "Deck", "cat": "floor", "items": [{"outer": round}]}));
        assert!(!o.is_error, "{}", o.text);
    }

    #[test]
    fn a_half_circle_comes_out_as_chords_on_the_circle() {
        let mut call = json!({"items": [{"path": [[0, 0, 1], {"arc": [2, 2]}, [4, 0, 1]]}]});
        expand(&mut call).unwrap();
        let path = call["items"][0]["path"].as_array().unwrap();
        assert!(path.len() > 8, "{path:?}");
        for p in path {
            let at = |k: usize| p[k].as_f64().unwrap();
            assert!(((at(0) - 2.0).hypot(at(1)) - 2.0).abs() < 1e-3 && (at(2) - 1.0).abs() < 1e-9 && at(1) > -1e-9, "{p}");
        }
    }

    #[test]
    fn a_path_rises_through_the_height_of_its_middle_point() {
        let mut call = json!({"items": [{"path": [[0, 0, 1], {"arc": [2, 2, 5]}, [4, 0, 1]]}]});
        expand(&mut call).unwrap();
        let path = call["items"][0]["path"].as_array().unwrap();
        let top = path.iter().filter_map(|p| p[2].as_f64()).fold(f64::MIN, f64::max);
        assert!(top > 4.5 && top <= 5.0, "{path:?}");
    }

    #[test]
    fn an_outline_without_arcs_is_left_as_written_and_a_bad_arc_is_named() {
        let mut call = json!({"items": [{"outer": [[0, 0], [1, 0], [1, 1]]}]});
        let before = call.clone();
        expand(&mut call).unwrap();
        assert_eq!(call, before);
        let mut call = json!({"items": [{"outer": [[0, 0], {"arc": [1, 0]}, [2, 0], [1, 1]]}]});
        assert!(expand(&mut call).unwrap_err().contains("no arc"));
    }
}
