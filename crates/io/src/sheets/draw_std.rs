// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Graphic standard of a drawing: line weights by role and scale, line types and the dimension
//! terminator of one drafting tradition (`data/graphic_standards.json`). The project's country
//! picks it; without a country, the sheet's own standard (ISO by default). A sheet with a pen
//! set of its own keeps that set's weights.

use std::sync::OnceLock;

use ddc_model::Model;
use serde_json::Value;

use super::{num, Mark, PenRow, PenSet, SheetError, Weights};

const DATA: &str = include_str!("../../data/graphic_standards.json");

/// Name prefix of the pen set a sheet draws with when it has none of its own.
pub const STD_PREFIX: &str = "std:";

/// Paper pattern (mm, on/off) of a hidden line and of a chain line when a profile names none.
const HIDDEN: [f64; 2] = [3.0, 1.5];
const CHAIN: [f64; 4] = [12.0, 3.0, 1.0, 3.0];

fn data() -> &'static Value {
    static PARSED: OnceLock<Value> = OnceLock::new();
    PARSED.get_or_init(|| serde_json::from_str(DATA).expect("graphic_standards.json is valid"))
}

/// One drafting tradition.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawStd {
    pub id: String,
    /// The norms it follows, for the legend and the AI.
    pub norm: String,
    /// `arrow`, `tick` or `dot`.
    pub terminator: String,
    /// Dash pattern of hidden and overhead lines, paper mm: on, off, ...
    pub hidden: Vec<f64>,
    /// Dash pattern of axes and centre lines, paper mm.
    pub chain: Vec<f64>,
    /// Hatch spacing of this tradition against the shared library's, at 1:100.
    pub hatch_k: f64,
    /// Weights by scale, as a pen set named `std:<id>`.
    pub pens: PenSet,
}

/// Ink of hatching on paper: a light grey hairline under the black cut outline.
pub const HATCH_GREY: [u8; 3] = [140, 140, 140];

/// A dash pattern drawn with a line `weight` mm wide: ISO 128-2 sizes dashes by the line width,
/// so the given pattern (made for 0.25 mm) grows and shrinks with it, within readable limits.
pub fn dash_for(pattern: &[f64], weight: f64) -> Vec<f64> {
    let k = if weight.is_finite() && weight > 0.0 { (weight / 0.25).clamp(0.6, 2.0) } else { 1.0 };
    pattern.iter().map(|v| v * k).collect()
}

/// Title block standard of a new drawing set for the project's country: GOST where its tradition
/// is GOST, ISO everywhere else and without a country.
pub fn title_standard(m: &Model) -> Result<String, SheetError> {
    let country = m.project_country().map_err(|e| SheetError(e.to_string()))?;
    Ok(match !country.is_empty() && profile_of_country(&country) == "gost" {
        true => "gost".into(),
        false => "iso".into(),
    })
}

/// Ids of every profile, sorted.
pub fn profiles() -> Vec<String> {
    let mut v: Vec<String> = data()["profiles"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    v.sort();
    v
}

/// Profile of a country id (`us-ca` falls back to `us`); ISO for a country no tradition names.
pub fn profile_of_country(country: &str) -> String {
    let map = &data()["countries"];
    let c = country.trim().to_ascii_lowercase();
    let head = c.split('-').next().unwrap_or("");
    map.get(c.as_str())
        .or_else(|| map.get(head))
        .and_then(Value::as_str)
        .unwrap_or("iso")
        .to_string()
}

fn pattern(v: &Value, fallback: &[f64]) -> Vec<f64> {
    let p: Vec<f64> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .filter(|x| x.is_finite() && *x > 0.0)
        .collect();
    if p.len() >= 2 && p.len() % 2 == 0 {
        p
    } else {
        fallback.to_vec()
    }
}

impl DrawStd {
    /// The profile `id`.
    pub fn get(id: &str) -> Result<DrawStd, SheetError> {
        let Some(p) = data()["profiles"].get(id) else {
            return Err(SheetError(format!("unknown graphic standard '{id}'; allowed: {}", profiles().join(", "))));
        };
        let rows = p["rows"].as_array().cloned().unwrap_or_default();
        let n = rows.len();
        Ok(DrawStd {
            id: id.to_string(),
            norm: p["norm"].as_str().unwrap_or_default().to_string(),
            terminator: p["terminator"].as_str().unwrap_or("arrow").to_string(),
            hidden: pattern(&p["hidden"], &HIDDEN),
            chain: pattern(&p["chain"], &CHAIN),
            hatch_k: p["hatch_k"].as_f64().filter(|k| k.is_finite() && *k > 0.0).unwrap_or(1.0),
            pens: PenSet {
                name: format!("{STD_PREFIX}{id}"),
                base: id.to_string(),
                rows: rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| PenRow { max: (i + 1 < n).then(|| num(r, "max")), w: Weights::of_row(r) })
                    .collect(),
            },
        })
    }

    /// The profile of the project's country; without one, that of the sheet's `standard`
    /// (ISO when the standard has no profile of its own).
    pub fn of_model(m: &Model, standard: &str) -> Result<DrawStd, SheetError> {
        let country = m.project_country().map_err(|e| SheetError(e.to_string()))?;
        let id = if country.is_empty() {
            if data()["profiles"].get(standard).is_some() {
                standard.to_string()
            } else {
                "iso".to_string()
            }
        } else {
            profile_of_country(&country)
        };
        DrawStd::get(&id)
    }

    /// The profile a sheet's pen set stands for: only the set a standard gave, not one a user made.
    pub fn of_pens(p: Option<&PenSet>) -> Option<DrawStd> {
        let id = p?.name.strip_prefix(STD_PREFIX)?;
        DrawStd::get(id).ok()
    }
}

/// A dashed line as the sheet holds it: the marks `start..end` are its dashes, `pattern` (dash,
/// -gap, ...) repeats along it, paper mm. CAD files get one line with this linetype instead.
#[derive(Clone, Debug, PartialEq)]
pub struct DashRun {
    pub start: usize,
    pub end: usize,
    pub pattern: Vec<f64>,
}

impl DashRun {
    /// Linetype name of the pattern, the same for the same pattern in every file.
    pub fn name(&self) -> String {
        let parts: Vec<String> = self.pattern.iter().map(|v| format!("{:.2}", v.abs()).replace('.', "p")).collect();
        format!("OCD_{}", parts.join("_"))
    }
}

/// Runs of dashes a dashed line was cut into: at least three consecutive two-point lines of one
/// view, layer, weight and colour on one straight line, each starting a short gap after the last.
pub fn dash_runs(marks: &[(Option<usize>, Mark)]) -> Vec<DashRun> {
    type Seg = (Option<usize>, [f64; 2], [f64; 2], f64, Option<[u8; 3]>, usize);
    let seg = |i: usize| -> Option<Seg> {
        match &marks[i] {
            (v, Mark::Line { pts, closed: false, weight, rgb, layer }) if pts.len() == 2 => Some((*v, pts[0], pts[1], *weight, *rgb, *layer)),
            _ => None,
        }
    };
    let sub = |a: [f64; 2], b: [f64; 2]| [a[0] - b[0], a[1] - b[1]];
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let len = |s: &Seg| dot(sub(s.2, s.1), sub(s.2, s.1)).sqrt();
    let (mut out, mut i) = (vec![], 0);
    while i < marks.len() {
        let Some(a) = seg(i).filter(|a| len(a) > 1e-6) else {
            i += 1;
            continue;
        };
        let d = sub(a.2, a.1);
        let dir = [d[0] / len(&a), d[1] / len(&a)];
        let (mut lens, mut gaps, mut last, mut j) = (vec![len(&a)], vec![], a, i + 1);
        while j < marks.len() {
            let Some(b) = seg(j) else { break };
            let same = b.0 == a.0 && b.3 == a.3 && b.4 == a.4 && b.5 == a.5;
            let g = dot(sub(b.1, last.2), dir);
            let on = cross(sub(b.1, a.1), dir).abs() < 1e-3 && cross(sub(b.2, b.1), dir).abs() < 1e-3;
            if !(same && on && g > 0.05 && g < 8.0 && dot(sub(b.2, b.1), dir) > 0.0) {
                break;
            }
            lens.push(len(&b));
            gaps.push(g);
            last = b;
            j += 1;
        }
        if j - i >= 3 {
            let pattern = if (lens[0] - lens[1]).abs() < 0.01 || gaps.len() < 2 {
                vec![lens[0], -gaps[0]]
            } else {
                vec![lens[0], -gaps[0], lens[1], -gaps[1]]
            };
            out.push(DashRun { start: i, end: j, pattern });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Screen width in px of a paper weight at `px_per_mm`: true to scale when zoomed in; when the
/// sheet is small on screen, a floor that keeps the weights in their paper ratio.
pub fn screen_width(weight_mm: f64, px_per_mm: f64) -> f32 {
    let w = weight_mm.max(0.0);
    let floor = w / 0.13 * 0.45;
    (w * px_per_mm).max(floor).clamp(0.35, 8.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_has_a_hierarchy_at_every_scale() {
        for id in profiles() {
            let s = DrawStd::get(&id).unwrap();
            assert_eq!(s.pens.rows.len(), 4, "{id}");
            assert!(["arrow", "tick", "dot"].contains(&s.terminator.as_str()), "{id}");
            for r in &s.pens.rows {
                let w = &r.w;
                assert!(w.cut >= 1.39 * w.outline && w.outline > w.thin && w.thin >= w.hatch && w.hatch > 0.0, "{id} {w:?}");
                assert!(w.cut >= 1.9 * w.thin, "{id}: cut and thin lines must differ at a glance: {w:?}");
            }
            // coarser scales draw finer lines
            for p in s.pens.rows.windows(2) {
                assert!(p[0].w.cut > p[1].w.cut, "{id}");
            }
        }
    }

    #[test]
    fn each_country_maps_to_its_tradition_and_iso_is_the_fallback() {
        let pairs = [("de", "din"), ("uk", "bs"), ("us", "ncs"), ("us-ca", "ncs"), ("jp", "jis"), ("au", "as"), ("fr", "nf"), ("cn", "gb"), ("es", "iso"), ("xx", "iso"), ("", "iso")];
        for (c, want) in pairs {
            assert_eq!(profile_of_country(c), want, "{c}");
        }
        for id in data()["countries"].as_object().unwrap().values() {
            assert!(DrawStd::get(id.as_str().unwrap()).is_ok(), "{id}");
        }
        assert!(DrawStd::get("nope").is_err());
    }

    #[test]
    fn a_profile_pen_set_is_known_by_its_name_and_a_user_set_is_not() {
        let s = DrawStd::get("din").unwrap();
        assert_eq!(DrawStd::of_pens(Some(&s.pens)).map(|d| d.id), Some("din".to_string()));
        let own = PenSet { name: "din".into(), ..s.pens.clone() };
        assert!(DrawStd::of_pens(Some(&own)).is_none());
        assert!(DrawStd::of_pens(None).is_none());
    }

    #[test]
    fn dashes_become_one_run_and_lone_lines_stay() {
        let l = |a: [f64; 2], b: [f64; 2]| (Some(0), Mark::Line { pts: vec![a, b], closed: false, weight: 0.13, rgb: None, layer: 2 });
        let mut marks = vec![l([0.0, 5.0], [9.0, 5.0])];
        // a chain line: 12 on, 3 off, 1 on, 3 off ...
        let mut x = 0.0;
        for k in 0..6 {
            let on = if k % 2 == 0 { 12.0 } else { 1.0 };
            marks.push(l([x, 0.0], [x + on, 0.0]));
            x += on + 3.0;
        }
        marks.push(l([0.0, 10.0], [0.0, 20.0]));
        let r = dash_runs(&marks);
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!((r[0].start, r[0].end), (1, 7));
        assert_eq!(r[0].pattern.len(), 4);
        assert!((r[0].pattern[0] - 12.0).abs() < 1e-9 && (r[0].pattern[3] + 3.0).abs() < 1e-9);
        assert_eq!(r[0].name(), "OCD_12p00_3p00_1p00_3p00");
    }

    #[test]
    fn dashes_grow_with_the_line_width() {
        assert_eq!(dash_for(&[3.0, 1.5], 0.25), vec![3.0, 1.5]);
        assert_eq!(dash_for(&[3.0, 1.5], 0.5), vec![6.0, 3.0]);
        assert_eq!(dash_for(&[3.0, 1.5], 0.01), vec![3.0 * 0.6, 1.5 * 0.6]);
        assert_eq!(dash_for(&[3.0, 1.5], f64::NAN), vec![3.0, 1.5]);
    }

    #[test]
    fn the_screen_keeps_the_weights_apart_when_the_sheet_is_small() {
        // a whole A1 sheet in a 800 px window: about one px per mm
        let (cut, thin) = (screen_width(0.5, 0.95), screen_width(0.13, 0.95));
        assert!(cut >= 3.0 * thin, "{cut} {thin}");
        // zoomed in, true to scale
        assert!((screen_width(0.5, 10.0) - 5.0).abs() < 1e-6);
        assert!(screen_width(5.0, 10.0) <= 8.0);
    }
}
