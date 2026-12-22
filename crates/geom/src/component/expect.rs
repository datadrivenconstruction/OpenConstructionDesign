// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a request measures, checked against the family built from it. The spec names parts by a
//! noun of the request: a part matches when its name holds the word, so the
//! check does not depend on how the family calls its parts. Lengths in mm, 1 mm tolerance.
//!
//! `{"type", "size": [x, y, z], "parts": {"<noun>": {"count", "each": [a, b, c] (one copy, sorted),
//! "material", "side": "+x".., "center": [x|null, ..]}}, "touch": [["<noun>", "<noun>"]],
//! "drives": [{"set": {"Width": 1200}, "size": [x, y, z]}]}`

use serde_json::Value as J;

use super::{bodies, crossing, floating, meet, Body, CONTACT_WORK, OVERLAP_WORK, TOUCH};
use crate::component::{Built, Family, Kind, Lod, Value};

/// Tolerance of every length, m.
pub const TOL: f64 = 0.001 + 1e-9;

/// Work the contact checks of one spec may spend, in triangle pairs.
const TOUCH_WORK: u64 = 40_000_000;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Score {
    pub met: usize,
    pub total: usize,
    /// One line per item not met, saying what was found and what was asked.
    pub misses: Vec<String>,
}

impl Score {
    fn item(&mut self, ok: bool, miss: impl FnOnce() -> String) {
        self.total += 1;
        if ok {
            self.met += 1;
        } else {
            self.misses.push(miss());
        }
    }

    /// Share met, 0 to 1.
    pub fn share(&self) -> f64 {
        if self.total == 0 {
            1.0
        } else {
            self.met as f64 / self.total as f64
        }
    }
}

fn mm(v: f64) -> String {
    let r = (v * 10_000.0).round() / 10.0;
    format!("{r}")
}

fn nums(v: &J) -> Option<Vec<Option<f64>>> {
    v.as_array().map(|a| a.iter().map(|x| x.as_f64().map(|n| n / 1000.0)).collect())
}

/// Whether part `name` is meant by the request's noun `word`: its name holds the noun or its singular.
pub fn means(name: &str, word: &str) -> bool {
    let (n, w) = (name.to_lowercase(), word.to_lowercase());
    let stem = w.strip_suffix("es").filter(|s| s.ends_with(['s', 'x', 'h'])).or(w.strip_suffix('s')).unwrap_or(&w);
    // a plural in -ves: shelf, shelves
    let ves = stem.strip_suffix("fe").or(stem.strip_suffix('f')).map(|s| format!("{s}ves"));
    n.contains(stem) || ves.is_some_and(|v| n.contains(&v))
}

fn build(f: &Family, vals: &[(String, Value)]) -> Result<Built, String> {
    let r = f.resolve(vals, &[]).map_err(|e| e.to_string())?;
    f.build_shown(&r, Lod::Fine).map_err(|e| e.to_string())
}

fn size_of(b: &Built) -> [f64; 3] {
    let [lo, hi] = b.bbox;
    [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z]
}

fn check_size(s: &mut Score, what: &str, got: [f64; 3], want: &J) {
    let Some(want) = nums(want) else { return };
    for (k, w) in want.iter().enumerate().take(3) {
        if let Some(w) = w {
            let g = got[k];
            s.item((g - w).abs() <= TOL, || {
                format!("{what} along {} is {} mm, the request says {} mm", ["x", "y", "z"][k], mm(g), mm(*w))
            });
        }
    }
}

/// Values of type `ty` (the defaults when `None`: types come in name order, the defaults are what
/// was asked) with `set` on top; mm become m for lengths.
fn values(f: &Family, ty: Option<&str>, set: Option<&serde_json::Map<String, J>>) -> Result<Vec<(String, Value)>, String> {
    let mut v: Vec<(String, Value)> = match ty {
        Some(t) => f.type_values(t).ok_or_else(|| format!("the family has no type {t}"))?.to_vec(),
        None => vec![],
    };
    for (k, x) in set.into_iter().flatten() {
        let p = f.param(k).ok_or_else(|| format!("the family has no parameter {k}: the request changes it"))?;
        let n = x.as_f64().ok_or_else(|| format!("set {k}: a number"))?;
        let n = if p.kind == Kind::Length { n / 1000.0 } else { n };
        v.retain(|q| q.0 != *k);
        v.push((k.clone(), Value::Num(n)));
    }
    Ok(v)
}

/// Checks family `f` against `spec`. A spec that cannot be read is one miss.
pub fn check(f: &Family, spec: &J) -> Score {
    let mut s = Score::default();
    let ty = spec.get("type").and_then(J::as_str);
    let b = match values(f, ty, None).and_then(|v| build(f, &v)) {
        Ok(b) => b,
        Err(e) => {
            s.item(false, || format!("the family does not build: {e}"));
            return s;
        }
    };
    if let Some(w) = spec.get("size") {
        check_size(&mut s, "the overall size", size_of(&b), w);
    }
    let bs: Vec<Body> = bodies(&b).into_iter().filter(|x| !b.parts[x.part].void && b.parts[x.part].visible).collect();
    let mut found = vec![];
    floating(f, &b, &bs, &mut { CONTACT_WORK }, &mut found);
    let floats: Vec<&String> = found.iter().filter(|c| c.contains(" floats: ")).collect();
    s.item(floats.is_empty(), || floats.iter().map(|c| c.as_str()).collect::<Vec<_>>().join("; "));
    let mut found = vec![];
    crossing(f, &b, &bs, &mut { OVERLAP_WORK }, &mut found);
    s.item(found.is_empty(), || found.join("; "));
    let bare: Vec<&str> = bs.iter().map(|x| &b.parts[x.part]).filter(|p| p.material.trim().is_empty()).map(|p| p.name.as_str()).collect();
    s.item(bare.is_empty(), || format!("parts without a material: {}", bare.join(", ")));
    let at = |v: crate::V3, k: usize| [v.x, v.y, v.z][k];
    let mid = |k: usize| (at(b.bbox[0], k) + at(b.bbox[1], k)) / 2.0;
    let of = |w: &str| -> Vec<&Body> { bs.iter().filter(|x| means(&b.parts[x.part].name, w)).collect() };
    let names = || {
        let mut n: Vec<&str> = bs.iter().map(|x| b.parts[x.part].name.as_str()).collect();
        n.dedup();
        n.join(", ")
    };
    for (word, p) in spec.get("parts").and_then(J::as_object).into_iter().flatten() {
        let mine = of(word);
        if mine.is_empty() {
            let asks = p.as_object().map_or(1, |o| o.len().max(1));
            for _ in 0..asks {
                s.item(false, || format!("no part is a {word}: name the part after it (the parts are {})", names()));
            }
            continue;
        }
        if let Some(n) = p.get("count").and_then(J::as_u64) {
            s.item(mine.len() as u64 == n, || format!("{} {word} copies, the request says {n}", mine.len()));
        }
        if let Some(want) = nums(p.get("each").unwrap_or(&J::Null)) {
            let mut want: Vec<f64> = want.into_iter().flatten().collect();
            want.sort_by(f64::total_cmp);
            let wrong = mine.iter().find_map(|x| {
                let mut d: Vec<f64> = (0..3).map(|k| x.bx[1][k] - x.bx[0][k]).collect();
                d.sort_by(f64::total_cmp);
                d.iter().zip(&want).any(|(g, w)| (g - w).abs() > TOL).then_some(d)
            });
            s.item(wrong.is_none(), || {
                let d = wrong.unwrap_or_default();
                format!(
                    "a {word} measures {} mm, the request says {} mm",
                    d.iter().map(|v| mm(*v)).collect::<Vec<_>>().join(" x "),
                    want.iter().map(|v| mm(*v)).collect::<Vec<_>>().join(" x ")
                )
            });
        }
        if let Some(m) = p.get("material").and_then(J::as_str) {
            let bad = mine.iter().map(|x| &b.parts[x.part]).find(|q| !q.material.to_lowercase().contains(&m.to_lowercase()));
            s.item(bad.is_none(), || format!("{} is of {}, the request says {m}", bad.map_or("", |q| &q.name), bad.map_or("", |q| &q.material)));
        }
        let union = |k: usize| {
            let lo = mine.iter().map(|x| x.bx[0][k]).fold(f64::MAX, f64::min);
            let hi = mine.iter().map(|x| x.bx[1][k]).fold(f64::MIN, f64::max);
            (lo + hi) / 2.0
        };
        if let Some(side) = p.get("side").and_then(J::as_str) {
            let k = match side.trim_start_matches(['+', '-']) {
                "x" => 0,
                "y" => 1,
                _ => 2,
            };
            let d = union(k) - mid(k);
            let ok = if side.starts_with('-') { d < -TOL } else { d > TOL };
            s.item(ok, || format!("the {word} sits on the {} side, the request puts it on {side}", if d < 0.0 { "-" } else { "+" }));
        }
        if let Some(c) = nums(p.get("center").unwrap_or(&J::Null)) {
            for (k, w) in c.iter().enumerate().take(3) {
                if let Some(w) = w {
                    let g = union(k);
                    s.item((g - w).abs() <= TOL, || format!("the {word} is centred at {} = {} mm, the request says {} mm", ["x", "y", "z"][k], mm(g), mm(*w)));
                }
            }
        }
    }
    let mut work = TOUCH_WORK;
    for pair in spec.get("touch").and_then(J::as_array).into_iter().flatten() {
        let (Some(a), Some(c)) = (pair.get(0).and_then(J::as_str), pair.get(1).and_then(J::as_str)) else { continue };
        let (x, y) = (of(a), of(c));
        let hit = x.iter().any(|p| y.iter().any(|q| p.part != q.part && meet(p, q, &mut work) == Some(true)));
        s.item(hit, || match (x.is_empty(), y.is_empty()) {
            (true, _) => format!("no part is a {a}, so it cannot meet the {c}"),
            (_, true) => format!("no part is a {c}, so the {a} cannot meet it"),
            _ => format!("the {a} does not meet the {c}: they are more than {} mm apart", mm(TOUCH)),
        });
    }
    for d in spec.get("drives").and_then(J::as_array).into_iter().flatten() {
        let set = d.get("set").and_then(J::as_object);
        let what = set.map_or(String::new(), |m| m.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(", "));
        match values(f, ty, set).and_then(|v| build(f, &v)) {
            Ok(b2) => check_size(&mut s, &format!("with {what} the overall size"), size_of(&b2), d.get("size").unwrap_or(&J::Null)),
            Err(e) => s.item(false, || format!("with {what}: {e}")),
        }
    }
    s
}

#[cfg(test)]
#[path = "expect_tests.rs"]
mod tests;
