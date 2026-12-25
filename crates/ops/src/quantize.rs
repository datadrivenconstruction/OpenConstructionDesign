// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Input grid for numbers that a machine author puts on the wire (the assistant, scripts,
//! agents). One policy, one place: lengths and coordinates snap to 0.1 mm, angles to 0.01 degree.
//!
//! Why: a model writes 3.00000004 where it means 3. Two faces meant to touch then miss each
//! other by 4e-8 m, below what a person sees but above the body tolerance (`ddc_geom::Tol`,
//! 1e-6 m), and the boolean takes the generic path instead of the coplanar one. On the grid
//! such faces are equal bit for bit. People typing in the UI do not go through here.
//!
//! The grid is far coarser than the body tolerance (100 times) and finer than any drawing
//! dimension. Feet and inches become metres, radians become degrees, since those grids do not
//! land on a decimal step of their own unit. Fields that name no unit (counts, ratios,
//! directions, bulges) are never touched.

use serde_json::Value as J;

use crate::{Actor, Envelope};

/// Steps per metre: the length grid is 1e-4 m (0.1 mm).
pub const LEN_STEPS_PER_M: f64 = 10_000.0;
/// Steps per degree: the angle grid is 0.01 degree.
pub const ANGLE_STEPS_PER_DEG: f64 = 100.0;

impl Actor {
    /// Authors whose numbers are snapped before they are applied.
    pub fn is_machine(&self) -> bool {
        !matches!(self, Actor::User | Actor::Xlsx)
    }
}

impl Envelope {
    /// The envelope with every length, coordinate and angle on the input grid.
    pub fn quantized(&self) -> Envelope {
        let Ok(mut j) = serde_json::to_value(self) else {
            return self.clone();
        };
        walk(&mut j);
        serde_json::from_value(j).unwrap_or_else(|_| self.clone())
    }
}

/// Metres on the length grid.
pub fn snap_len_m(m: f64) -> f64 {
    (m * LEN_STEPS_PER_M).round() / LEN_STEPS_PER_M
}

/// Degrees on the angle grid.
pub fn snap_deg(d: f64) -> f64 {
    (d * ANGLE_STEPS_PER_DEG).round() / ANGLE_STEPS_PER_DEG
}

/// `(value, unit)` of a length on the grid; the unit stays when its own step is decimal.
fn len(v: f64, unit: &str) -> Option<(f64, &'static str)> {
    Some(match unit {
        "m" => (snap_len_m(v), "m"),
        "cm" => ((v * 100.0).round() / 100.0, "cm"),
        "mm" => ((v * 10.0).round() / 10.0, "mm"),
        "ft" => (snap_len_m(v * 0.3048), "m"),
        "in" => (snap_len_m(v * 0.0254), "m"),
        _ => return None,
    })
}

fn angle(v: f64, unit: &str) -> Option<(f64, &'static str)> {
    Some(match unit {
        "deg" => (snap_deg(v), "deg"),
        // a round radian value (0.5) is exact as given; only the others move to degrees
        "rad" if (v * 1e4).round() / 1e4 == v => (v, "rad"),
        "rad" => (snap_deg(v.to_degrees()), "deg"),
        _ => return None,
    })
}

/// Shorter chords than this make a sampled curve: the input grid would turn it into a zigzag, m.
const CURVE_CHORD_M: f64 = 0.02;

/// A path polyline with such chords keeps its points to 0.1 um, far below the body tolerance.
fn fine_curve(o: &mut serde_json::Map<String, J>) -> bool {
    if !o.contains_key("closed") {
        return false;
    }
    let Some(pts) = o.get("pts").and_then(J::as_array) else {
        return false;
    };
    // a path in space; a flat profile outline has faces to meet and stays on the grid
    if pts.first().is_none_or(|p| p.get("z").is_none()) {
        return false;
    }
    let at = |p: &J| {
        let k = p["unit"].as_str().and_then(|u| len(1.0, u).map(|_| u))?;
        let f = match k {
            "cm" => 0.01,
            "mm" => 0.001,
            "ft" => 0.3048,
            "in" => 0.0254,
            _ => 1.0,
        };
        Some(["x", "y", "z"].map(|a| p[a].as_f64().unwrap_or(0.0) * f))
    };
    let fine = pts.windows(2).any(|w| {
        let (Some(a), Some(b)) = (at(&w[0]), at(&w[1])) else {
            return false;
        };
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() < CURVE_CHORD_M
    });
    if fine {
        for p in o.get_mut("pts").and_then(J::as_array_mut).into_iter().flatten() {
            for a in ["x", "y", "z"] {
                if let Some(v) = p[a].as_f64() {
                    p[a] = J::from((v * 1e7).round() / 1e7);
                }
            }
        }
    }
    fine
}

fn walk(j: &mut J) {
    match j {
        J::Array(a) => a.iter_mut().for_each(walk),
        J::Object(o) => {
            let unit = o.get("unit").and_then(J::as_str).map(str::to_owned);
            if let Some(unit) = unit {
                // `v` (Len, Angle, Value) or `x`, `y`, `z` (P2, P3, V3)
                let put: Vec<(&str, f64, &'static str)> = ["v", "x", "y", "z"]
                    .into_iter()
                    .filter_map(|k| {
                        let x = o.get(k)?.as_f64()?;
                        let (q, u) = len(x, &unit).or_else(|| angle(x, &unit))?;
                        Some((k, q, u))
                    })
                    .collect();
                // the unit moves only with a number: `unit` alone (a parameter's) stays as given
                for (k, q, u) in put {
                    o.insert(k.into(), J::from(q));
                    o.insert("unit".into(), J::from(u));
                }
            }
            let curve = fine_curve(o);
            o.iter_mut().filter(|(k, _)| !(curve && k.as_str() == "pts")).for_each(|(_, v)| walk(v));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dim, Len, Unit, Value, P3};
    use serde_json::json;

    #[test]
    fn near_values_land_on_the_same_number() {
        assert_eq!(snap_len_m(3.000_000_04), 3.0);
        assert_eq!(snap_len_m(2.999_999_96), 3.0);
        assert_eq!(snap_len_m(0.123_44), 0.1234);
        assert_eq!(snap_deg(89.999_9), 90.0);
        assert_eq!(snap_deg(0.004), 0.0);
    }

    #[test]
    fn units_are_kept_or_made_metric() {
        assert_eq!(len(2100.04, "mm"), Some((2100.0, "mm")));
        assert_eq!(len(10.0, "ft"), Some((3.048, "m")));
        assert_eq!(
            angle(std::f64::consts::FRAC_PI_2, "rad"),
            Some((90.0, "deg"))
        );
        assert_eq!(len(1.0, "m2"), None);
    }

    #[test]
    fn points_and_lengths_in_an_envelope_snap_and_the_rest_stays() {
        let mut j = serde_json::json!({
            "a": P3::m(1.000_000_04, 2.0, 3.000_000_04),
            "w": Len::mm(150.04),
            "count": 3.000_000_04,
            "dir": {"x": 0.700_000_04, "y": 0.0, "z": 0.7}
        });
        walk(&mut j);
        assert_eq!(j["a"]["x"], 1.0);
        assert_eq!(j["a"]["z"], 3.0);
        assert_eq!(j["w"]["v"], 150.0);
        assert_eq!(j["count"], 3.000_000_04);
        assert_eq!(j["dir"]["x"], 0.700_000_04);
    }

    fn walked(mut j: J) -> J {
        walk(&mut j);
        j
    }

    #[test]
    fn an_angle_changes_its_unit_together_with_its_number() {
        use std::f64::consts::{FRAC_PI_6, TAU};
        assert_eq!(walked(json!({"v": FRAC_PI_6, "unit": "rad"})), json!({"v": 30.0, "unit": "deg"}));
        assert_eq!(walked(json!({"v": -FRAC_PI_6, "unit": "rad"})), json!({"v": -30.0, "unit": "deg"}));
        assert_eq!(walked(json!({"v": TAU, "unit": "rad"})), json!({"v": 360.0, "unit": "deg"}));
        for same in [json!({"v": 0.5, "unit": "rad"}), json!({"v": 0.0, "unit": "rad"}), json!({"v": 22.5, "unit": "deg"})] {
            assert_eq!(walked(same.clone()), same);
        }
    }

    /// Every unit of the wire: the quantity stays the same to half a grid step, and a second
    /// pass (an operation read back from the journal) changes nothing.
    #[test]
    fn no_unit_changes_the_quantity_and_a_second_pass_changes_nothing() {
        for unit in Unit::ALL {
            let half = match unit.dim() {
                Dim::Length => 0.5 / LEN_STEPS_PER_M,
                Dim::Angle => (0.5 / ANGLE_STEPS_PER_DEG).to_radians(),
                _ => 0.0,
            };
            for x in [0.0, 0.017_453_292_52, 0.5, 1.0, 1.234_567_89, -3.3, 89.999_99, 1234.567_89] {
                let was = Value::num(x, unit);
                let once = walked(serde_json::to_value(&was).unwrap());
                let now: Value = serde_json::from_value(once.clone()).unwrap();
                let off = (now.si().unwrap() - was.si().unwrap()).abs();
                assert!(off <= half * (1.0 + 1e-6) + 1e-12, "{x} {unit:?} became {now:?}");
                assert_eq!(walked(once.clone()), once, "{x} {unit:?}: second pass");
            }
        }
    }

    #[test]
    fn a_unit_without_a_number_stays_as_given() {
        // a family parameter in feet whose default names no unit: 10 is 10 ft, not 10 m
        let p = json!({"name": "W", "unit": "ft", "default": {"v": 10.0, "unit": null}});
        assert_eq!(walked(p.clone()), p);
        for unit in ["ft", "in", "rad"] {
            for v in [J::Null, json!("10"), json!([1.0, 2.0])] {
                let q = json!({"v": v, "unit": unit});
                assert_eq!(walked(q.clone()), q);
            }
        }
    }

    #[test]
    fn a_flat_outline_with_short_edges_stays_on_the_grid() {
        let mut j = serde_json::json!({"closed": true, "pts": [
            {"x": 1.000_000_4, "y": 0.0, "unit": "m"}, {"x": 1.005, "y": 0.0, "unit": "m"}]});
        walk(&mut j);
        assert_eq!(j["pts"][0]["x"], 1.0);
    }

    #[test]
    fn a_radian_value_keeps_its_angle() {
        for deg in [1.0, 20.0, 30.0, 90.0, 360.0, -45.0] {
            let r = f64::to_radians(deg);
            let mut j = serde_json::to_value(crate::Angle::rad(r)).unwrap();
            walk(&mut j);
            let a: crate::Angle = serde_json::from_value(j).unwrap();
            assert!((a.to_rad() - r).abs() < 1e-9, "{deg}: {a:?}");
        }
    }

    #[test]
    fn only_machine_actors_are_snapped() {
        assert!(Actor::Ai {
            session: "s".into(),
            model: "m".into()
        }
        .is_machine());
        assert!(Actor::Script { name: "x".into() }.is_machine());
        assert!(!Actor::User.is_machine());
        assert!(!Actor::Xlsx.is_machine());
    }
}
