// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a request measures, checked against the family built from it. The spec names parts by a
//! noun of the request: a part matches when its name holds the word, so the
//! check does not depend on how the family calls its parts. Lengths in mm, 1 mm tolerance.
//!
//! `{"type", "size": [x, y, z], "parts": {"<noun>": {"count", "each": [a, b, c] (one copy, sorted),
//! "material", "side": "+x".., "center": [x|null, ..], "absent": true}}, "touch": [["<noun>",
//! "<noun>"]], "drives": [{"set": {"Width": 1200, "Open": 90, "HasShelf": false}, "size", "parts"}]}`
//!
//! `set` reads each value by the kind of its parameter: length mm, angle degrees, switch
//! true/false, text and nested type a string; a string may carry its own unit ("90deg"). What
//! cannot be read is a miss with its path.

use serde_json::Value as J;

use super::{bodies, crossing, floating, meet, Body, CONTACT_WORK, OVERLAP_WORK, TOUCH};
use crate::component::{constant, Built, Family, Kind, Lod, Param, Value};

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

/// The field `k`, when it is given.
fn given<'a>(o: &'a J, k: &str) -> Option<&'a J> {
    o.get(k).filter(|v| !v.is_null())
}

/// A list of lengths in mm, as m; a null leaves its place open.
fn nums(s: &mut Score, o: &J, path: &str, k: &str) -> Option<Vec<Option<f64>>> {
    let v = given(o, k)?;
    let list = v.as_array().filter(|a| a.len() == 3 && a.iter().all(|x| x.is_number() || x.is_null()));
    if list.is_none() {
        s.item(false, || format!("{path}{k}: 3 numbers in mm, null leaves one open; got {v}"));
    }
    list.map(|a| a.iter().map(|x| x.as_f64().map(|n| n / 1000.0)).collect())
}

/// Every key of `o` that is not one of `known` is a miss; so is anything but an object.
fn keys(s: &mut Score, o: &J, path: &str, known: &[&str]) {
    let Some(m) = o.as_object() else {
        let at = if path.is_empty() { "expect" } else { path.trim_end_matches('.') };
        s.item(false, || format!("{at}: an object with the keys {}; got {o}", known.join(", ")));
        return;
    };
    for k in m.keys().filter(|k| !known.contains(&k.as_str())) {
        s.item(false, || format!("{path}{k}: unknown, not checked; the keys are {}", known.join(", ")));
    }
}

/// A value of the request as the parameter holds it.
fn typed(p: &Param, x: &J) -> Result<Value, String> {
    let wants = match p.kind {
        Kind::Length => "a number in mm or a text such as \"1200mm\"",
        Kind::Angle => "a number in degrees or a text such as \"90deg\"",
        Kind::Bool => "true or false",
        Kind::Int => "a whole number",
        Kind::Text | Kind::Material => "a text",
        Kind::FamilyType => "a text \"Family:Type\"",
        Kind::Area | Kind::Volume | Kind::Number => "a number",
    };
    let bad = || format!("set {}: {wants}, got {x}", p.name);
    match (x, p.kind) {
        (J::String(t), k) if k.is_text() => Ok(Value::Text(t.clone())),
        (J::String(t), k) => constant(k, t).map_err(|e| format!("{}: {e}", bad())),
        (J::Bool(b), Kind::Bool) => Ok(Value::Num(f64::from(u8::from(*b)))),
        (J::Number(_), k) if !k.is_text() => {
            let n = x.as_f64().ok_or_else(bad)?;
            Ok(Value::Num(match k {
                Kind::Length => n / 1000.0,
                Kind::Angle => n.to_radians(),
                Kind::Int if n.fract() != 0.0 => return Err(bad()),
                Kind::Bool if n != 0.0 && n != 1.0 => return Err(bad()),
                _ => n,
            }))
        }
        _ => Err(bad()),
    }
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

fn check_size(s: &mut Score, what: &str, got: [f64; 3], spec: &J, path: &str) {
    for (k, w) in nums(s, spec, path, "size").iter().flatten().enumerate() {
        if let Some(w) = w {
            let g = got[k];
            s.item((g - w).abs() <= TOL, || {
                format!("{what} along {} is {} mm, the request says {} mm", ["x", "y", "z"][k], mm(g), mm(*w))
            });
        }
    }
}

/// Values of type `ty` (the defaults when `None`: types come in name order, the defaults are what
/// was asked) with `set` on top, each read by the kind of its parameter.
fn values(f: &Family, ty: Option<&str>, set: Option<&serde_json::Map<String, J>>) -> Result<Vec<(String, Value)>, String> {
    let mut v: Vec<(String, Value)> = match ty {
        Some(t) => f.type_values(t).ok_or_else(|| format!("the family has no type {t}"))?.to_vec(),
        None => vec![],
    };
    for (k, x) in set.into_iter().flatten() {
        let p = f.param(k).ok_or_else(|| format!("the family has no parameter {k}: the request changes it"))?;
        let x = typed(p, x)?;
        v.retain(|q| q.0 != *k);
        v.push((k.clone(), x));
    }
    Ok(v)
}

/// The entries of the list `k`; anything but a list is a miss.
fn list<'a>(s: &mut Score, spec: &'a J, k: &str) -> &'a [J] {
    match given(spec, k) {
        None => &[],
        Some(J::Array(a)) => a,
        Some(v) => {
            s.item(false, || format!("{k}: a list, got {v}"));
            &[]
        }
    }
}

/// The bodies of `b` that show.
fn shown(b: &Built) -> Vec<Body> {
    bodies(b).into_iter().filter(|x| !b.parts[x.part].void && b.parts[x.part].visible).collect()
}

/// The bodies the word means.
fn of<'a>(b: &Built, bs: &'a [Body], w: &str) -> Vec<&'a Body> {
    bs.iter().filter(|x| means(&b.parts[x.part].name, w)).collect()
}

/// Checks `parts` of `spec` on one build; `lead` names the values it is built with.
fn check_parts(s: &mut Score, lead: &str, b: &Built, bs: &[Body], spec: &J, path: &str) {
    let at = |v: crate::V3, k: usize| [v.x, v.y, v.z][k];
    let mid = |k: usize| (at(b.bbox[0], k) + at(b.bbox[1], k)) / 2.0;
    let names = || {
        let mut n: Vec<&str> = bs.iter().map(|x| b.parts[x.part].name.as_str()).collect();
        n.dedup();
        n.join(", ")
    };
    let Some(parts) = given(spec, "parts") else { return };
    if !parts.is_object() {
        s.item(false, || format!("{path}parts: an object {{word: {{count, ..}}}}, got {parts}"));
    }
    for (word, p) in parts.as_object().into_iter().flatten() {
        let path = &format!("{path}parts.{word}.");
        keys(s, p, path, &["count", "each", "material", "side", "center", "absent"]);
        let count = given(p, "count").and_then(J::as_u64);
        if let Some(n) = given(p, "count").filter(|_| count.is_none()) {
            s.item(false, || format!("{path}count: a whole number, got {n}"));
        }
        let absent = given(p, "absent").and_then(J::as_bool);
        if let Some(a) = given(p, "absent").filter(|_| absent.is_none()) {
            s.item(false, || format!("{path}absent: true or false, got {a}"));
        }
        let mine = of(b, bs, word);
        if count == Some(0) || absent == Some(true) {
            s.item(mine.is_empty(), || format!("{lead}{} {word} copies, the request says none", mine.len()));
            continue;
        }
        if mine.is_empty() {
            let asks = p.as_object().map_or(1, |o| o.len().max(1));
            for _ in 0..asks {
                s.item(false, || format!("{lead}no part is a {word}: name the part after it (the parts are {})", names()));
            }
            continue;
        }
        if absent.is_some() {
            s.item(true, String::new);
        }
        if let Some(n) = count {
            s.item(mine.len() as u64 == n, || format!("{lead}{} {word} copies, the request says {n}", mine.len()));
        }
        if let Some(want) = nums(s, p, path, "each") {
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
                    "{lead}a {word} measures {} mm, the request says {} mm",
                    d.iter().map(|v| mm(*v)).collect::<Vec<_>>().join(" x "),
                    want.iter().map(|v| mm(*v)).collect::<Vec<_>>().join(" x ")
                )
            });
        }
        if let Some(m) = given(p, "material").filter(|m| !m.is_string()) {
            s.item(false, || format!("{path}material: a text, got {m}"));
        }
        if let Some(m) = given(p, "material").and_then(J::as_str) {
            let bad = mine.iter().map(|x| &b.parts[x.part]).find(|q| !q.material.to_lowercase().contains(&m.to_lowercase()));
            s.item(bad.is_none(), || format!("{lead}{} is of {}, the request says {m}", bad.map_or("", |q| &q.name), bad.map_or("", |q| &q.material)));
        }
        let union = |k: usize| {
            let lo = mine.iter().map(|x| x.bx[0][k]).fold(f64::MAX, f64::min);
            let hi = mine.iter().map(|x| x.bx[1][k]).fold(f64::MIN, f64::max);
            (lo + hi) / 2.0
        };
        if let Some(v) = given(p, "side") {
            let side = v.as_str().unwrap_or_default();
            match ["x", "y", "z"].iter().position(|a| *a == side.trim_start_matches(['+', '-'])) {
                Some(k) => {
                    let d = union(k) - mid(k);
                    let ok = if side.starts_with('-') { d < -TOL } else { d > TOL };
                    s.item(ok, || format!("{lead}the {word} sits on the {} side, the request puts it on {side}", if d < 0.0 { "-" } else { "+" }));
                }
                None => s.item(false, || format!("{path}side: +x, -x, +y, -y, +z or -z, got {v}")),
            }
        }
        if let Some(c) = nums(s, p, path, "center") {
            for (k, w) in c.iter().enumerate() {
                if let Some(w) = w {
                    let g = union(k);
                    s.item((g - w).abs() <= TOL, || format!("{lead}the {word} is centred at {} = {} mm, the request says {} mm", ["x", "y", "z"][k], mm(g), mm(*w)));
                }
            }
        }
    }
}

/// Checks family `f` against `spec`; what cannot be read is a miss.
pub fn check(f: &Family, spec: &J) -> Score {
    let mut s = Score::default();
    keys(&mut s, spec, "", &["type", "size", "parts", "touch", "drives", "rules"]);
    let ty = given(spec, "type").and_then(J::as_str);
    if let Some(t) = given(spec, "type").filter(|t| !t.is_string()) {
        s.item(false, || format!("type: the name of a type, got {t}"));
    }
    let b = match values(f, ty, None).and_then(|v| build(f, &v)) {
        Ok(b) => b,
        Err(e) => {
            s.item(false, || format!("the family does not build: {e}"));
            return s;
        }
    };
    check_size(&mut s, "the overall size", size_of(&b), spec, "");
    let bs = shown(&b);
    let mut found = vec![];
    floating(f, &b, &bs, &mut { CONTACT_WORK }, &mut found);
    let floats: Vec<&String> = found.iter().filter(|c| c.contains(" floats: ")).collect();
    s.item(floats.is_empty(), || floats.iter().map(|c| c.as_str()).collect::<Vec<_>>().join("; "));
    let mut found = vec![];
    crossing(f, &b, &bs, &mut { OVERLAP_WORK }, &mut found);
    s.item(found.is_empty(), || found.join("; "));
    let bare: Vec<&str> = bs.iter().map(|x| &b.parts[x.part]).filter(|p| p.material.trim().is_empty()).map(|p| p.name.as_str()).collect();
    s.item(bare.is_empty(), || format!("parts without a material: {}", bare.join(", ")));
    check_parts(&mut s, "", &b, &bs, spec, "");
    let mut work = TOUCH_WORK;
    for (i, pair) in list(&mut s, spec, "touch").iter().enumerate() {
        let (Some(a), Some(c)) = (pair.get(0).and_then(J::as_str), pair.get(1).and_then(J::as_str)) else {
            s.item(false, || format!("touch[{i}]: two words [\"a\", \"b\"], got {pair}"));
            continue;
        };
        let (x, y) = (of(&b, &bs, a), of(&b, &bs, c));
        let hit = x.iter().any(|p| y.iter().any(|q| p.part != q.part && meet(p, q, &mut work) == Some(true)));
        s.item(hit, || match (x.is_empty(), y.is_empty()) {
            (true, _) => format!("no part is a {a}, so it cannot meet the {c}"),
            (_, true) => format!("no part is a {c}, so the {a} cannot meet it"),
            _ => format!("the {a} does not meet the {c}: they are more than {} mm apart", mm(TOUCH)),
        });
    }
    for (i, r) in list(&mut s, spec, "rules").iter().enumerate() {
        // written with or without the statement word
        let line = r.as_str().unwrap_or_default().trim();
        let read = super::super::rules::parse(line.strip_prefix("rule ").unwrap_or(line)).and_then(|r| r.check_names(f).map(|_| r));
        let rule = match read {
            Ok(r) => r,
            Err(e) => {
                s.item(false, || format!("rules[{i}]: {e}"));
                continue;
            }
        };
        let mut g = f.clone();
        g.rules = vec![rule];
        match values(f, ty, None).and_then(|v| g.resolve(&v, &[]).map_err(|e| e.to_string())) {
            Ok(r) => {
                let broken = super::super::rules::check(&g, &r);
                s.item(broken.is_empty(), || broken.iter().map(|b| b.message()).collect::<Vec<_>>().join("; "));
            }
            Err(e) => s.item(false, || format!("rules[{i}]: {e}")),
        }
    }
    for (i, d) in list(&mut s, spec, "drives").iter().enumerate() {
        let path = format!("drives[{i}].");
        keys(&mut s, d, &path, &["set", "size", "parts"]);
        let Some(set) = given(d, "set").and_then(J::as_object) else {
            s.item(false, || format!("{path}set: the values to try {{Param: value}} are missing"));
            continue;
        };
        let what = set.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(", ");
        match values(f, ty, Some(set)).and_then(|v| build(f, &v)) {
            Ok(b2) => {
                let before = s.total;
                check_size(&mut s, &format!("with {what} the overall size"), size_of(&b2), d, &path);
                check_parts(&mut s, &format!("with {what}: "), &b2, &shown(&b2), d, &path);
                if s.total == before {
                    s.item(false, || format!("{path}size or parts: say what changes with {what}"));
                }
            }
            Err(e) => s.item(false, || format!("with {what}: {e}")),
        }
    }
    s
}

#[cfg(test)]
#[path = "expect_tests.rs"]
mod tests;
