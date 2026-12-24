// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a reading of a plan says beyond walls and openings: door hands, room areas, furniture,
//! stairs and railings, each with a confidence. Rows are positional, as in `plan`.

use serde_json::{json, Value as J};

pub struct Fixture {
    pub family: String,
    pub ty: Option<String>,
    pub at: (f64, f64),
    pub rotation_deg: f64,
    pub confidence: f64,
}

pub struct Flight {
    pub from: (f64, f64),
    pub to: (f64, f64),
    pub width: f64,
    pub confidence: f64,
}

pub struct Rail {
    /// Points in metres, arcs written out.
    pub path: Vec<(f64, f64)>,
    pub confidence: f64,
}

/// A confidence a row leaves out means the reader was sure.
fn confidence(v: &J) -> f64 {
    v.as_f64().unwrap_or(1.0)
}

fn word(v: &J) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The hinge and room of a door row, when the reading is sure of both.
pub fn door_hand(row: &J, min: f64) -> Option<(String, String)> {
    let hinge = word(&row[3])?;
    let into = word(&row[4])?;
    (confidence(&row[5]) >= min).then(|| (hinge.to_string(), into.to_string()))
}

/// The hand of the door `plan_fix` made from row `source` of `plan.doors`.
pub fn row_of(plan: &J, source: usize) -> &J {
    &plan["doors"][source]
}

/// Name and printed area of each room row that gives one.
pub fn areas(plan: &J) -> Vec<(String, f64)> {
    let rows = plan["rooms"].as_array().into_iter().flatten();
    rows.filter_map(|r| Some((word(&r[0])?.to_string(), r[3].as_f64().filter(|a| *a > 0.0)?))).collect()
}

fn point(v: &J, i: usize) -> Option<(f64, f64)> {
    let n = |k: usize| v[k].as_f64().filter(|x| x.is_finite());
    Some((n(i)?, n(i + 1)?))
}

/// `[family, x, y, rotation_deg, confidence, type]`; a row that does not read is `Err` with its index.
pub fn furniture(plan: &J) -> Vec<Result<Fixture, usize>> {
    let rows = plan["furniture"].as_array().into_iter().flatten().enumerate();
    rows.map(|(i, r)| {
        let (Some(family), Some(at)) = (word(&r[0]), point(r, 1)) else { return Err(i) };
        Ok(Fixture {
            family: family.to_string(),
            ty: word(&r[5]).map(str::to_string),
            at,
            rotation_deg: r[3].as_f64().unwrap_or(0.0),
            confidence: confidence(&r[4]),
        })
    })
    .collect()
}

/// `[x0, y0, x1, y1, width, confidence]`, from the bottom of the flight to its top.
pub fn stairs(plan: &J) -> Vec<Result<Flight, usize>> {
    let rows = plan["stairs"].as_array().into_iter().flatten().enumerate();
    rows.map(|(i, r)| {
        let (Some(from), Some(to)) = (point(r, 0), point(r, 2)) else { return Err(i) };
        Ok(Flight { from, to, width: r[4].as_f64().filter(|w| *w > 0.0).unwrap_or(1.0), confidence: confidence(&r[5]) })
    })
    .collect()
}

/// `{outer: [[x, y] | {arc: [x, y]}, ...], confidence}`, arcs written out.
pub fn terraces(plan: &J) -> Vec<Result<Rail, usize>> {
    let rows = plan["terraces"].as_array().into_iter().flatten().enumerate();
    rows.map(|(i, r)| {
        let mut call = json!({"items": [{"outer": r["outer"]}]});
        if super::arc_points::expand(&mut call).is_err() {
            return Err(i);
        }
        let points = call["items"][0]["outer"].as_array().ok_or(i)?;
        let path: Vec<(f64, f64)> = points.iter().filter_map(|p| point(p, 0)).collect();
        if path.len() < 3 || path.len() != points.len() {
            return Err(i);
        }
        Ok(Rail { path, confidence: confidence(&r["confidence"]) })
    })
    .collect()
}

/// What a plan from a picture must speak about, `[]` when the drawing shows none.
pub const REQUIRED: [&str; 4] = ["furniture", "stairs", "terraces", "railings"];

/// The required parts the reading says nothing about.
pub fn unread(plan: &J) -> Vec<&'static str> {
    REQUIRED.into_iter().filter(|k| !plan[*k].is_array()).collect()
}

/// `{path: [[x, y] | {arc: [x, y]}, ...], confidence}`.
pub fn railings(plan: &J) -> Vec<Result<Rail, usize>> {
    let rows = plan["railings"].as_array().into_iter().flatten().enumerate();
    rows.map(|(i, r)| {
        let mut call = json!({"items": [{"path": r["path"]}]});
        if super::arc_points::expand(&mut call).is_err() {
            return Err(i);
        }
        let points = call["items"][0]["path"].as_array().ok_or(i)?;
        let path: Vec<(f64, f64)> = points.iter().filter_map(|p| point(p, 0)).collect();
        if path.len() < 2 || path.len() != points.len() {
            return Err(i);
        }
        Ok(Rail { path, confidence: confidence(&r["confidence"]) })
    })
    .collect()
}
