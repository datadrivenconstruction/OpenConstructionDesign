// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stored gravity loads as calculations read them: characteristic values, SI, downwards positive.

use serde_json::Value as J;

use crate::{Error, Model};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GravityShape {
    /// Pa.
    Area(f64),
    /// N/m from station `x1` to `x2` (m from the member's start; no `x2`: to its end).
    Line { q1: f64, q2: f64, x1: f64, x2: Option<f64> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct GravityLoad {
    pub load_id: i64,
    pub case_id: i64,
    pub category: String,
    /// `p:slab:3`, `m:beam:4`, `p:wall:2`.
    pub target: String,
    pub shape: GravityShape,
    pub src: String,
}

impl GravityLoad {
    /// Snow and every imposed category; the rest here is permanent.
    pub fn imposed(&self) -> bool {
        self.category != "permanent"
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gravity {
    pub loads: Vec<GravityLoad>,
    /// Loads of gravity cases this reader cannot take: points, filters, horizontal directions.
    pub unread: Vec<i64>,
}

fn down(dir: &str) -> Option<f64> {
    match dir {
        "-z" => Some(1.0),
        "z" => Some(-1.0),
        _ => {
            let v: Vec<f64> = serde_json::from_str(dir).ok()?;
            let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            (v.len() == 3 && v[0] == 0.0 && v[1] == 0.0 && n > 0.0).then(|| -v[2] / n)
        }
    }
}

impl Model {
    /// Loads of the permanent, imposed and snow cases, one entry per load and target.
    pub fn gravity_loads(&self) -> Result<Gravity, Error> {
        let cases = self.load_cases()?;
        let mut out = Gravity::default();
        for l in self.loads(None)? {
            let Some(case) = cases.iter().find(|c| c.id == l.lcase) else { continue };
            let c = case.category.as_str();
            if !(c == "permanent" || c == "snow" || c.starts_with("imposed_")) {
                continue;
            }
            let num = |k: &str| l.value.get(k).and_then(J::as_f64);
            let sign = if l.frame == "local" { None } else { down(&l.dir) };
            let shape = sign.and_then(|s| match l.kind.as_str() {
                "area" => num("p").map(|p| GravityShape::Area(s * p)),
                "line" => num("q1").map(|q1| GravityShape::Line {
                    q1: s * q1,
                    q2: s * num("q2").unwrap_or(q1),
                    x1: num("x1").unwrap_or(0.0),
                    x2: num("x2"),
                }),
                _ => None,
            });
            let Some(shape) = shape.filter(|_| !l.target.starts_with("filter:")) else {
                out.unread.push(l.id);
                continue;
            };
            let targets = match serde_json::from_str::<J>(&l.target) {
                Ok(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
                _ => vec![l.target.clone()],
            };
            for target in targets {
                out.loads.push(GravityLoad {
                    load_id: l.id,
                    case_id: case.id,
                    category: case.category.clone(),
                    target,
                    shape,
                    src: l.src.clone(),
                });
            }
        }
        Ok(out)
    }
}
