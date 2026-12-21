// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Local repair of a definition text. A bad line gets a small fix when its meaning is clear, else
//! it is commented out; the rest of the family still builds. Every change is a [`Note`] with the
//! line, the reason and the fix. Nothing is applied here: the caller offers the new text.

use crate::pm::Pm;
use std::collections::{HashMap, HashSet};
use std::fmt;

use super::doc::{stmts, Stmt};
use super::{ext, parts, split_top, Family, FamilyError, Fault, Hosting, Lod, Resolved, Shape, HEADS, SOLID_HEADS};
use crate::math::{v2, V2, V3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Fixed,
    Disabled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// 1-based line of the text given to `repair`.
    pub line: usize,
    pub name: String,
    pub reason: String,
    /// What was changed, or for a line left out what would fix it.
    pub fix: String,
    pub action: Action,
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let what = match self.action {
            Action::Fixed => "repair",
            Action::Disabled => "left out, to fix",
        };
        write!(f, "line {}, {}: {}; {what}: {}", self.line, self.name, self.reason, self.fix)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repaired {
    pub text: String,
    pub notes: Vec<Note>,
    /// The text parses and every type builds.
    pub ok: bool,
}

/// Most passes over one text.
const ROUNDS: usize = 200;
/// Most fixes tried on one line before it is left out.
const TRIES: u32 = 3;
/// Thickness given to a body without one, as written in the text.
const THIN: &str = "10mm";
/// Mark in front of a line that was left out.
const OFF: &str = "# off: ";

/// What would make a message go away, for a person or a model.
fn hint(msg: &str) -> &'static str {
    let table: [(&str, &str); 18] = [
        ("no depth", "give z(a, b) two different heights"),
        ("above bottom", "give z(a, b) with b above a"),
        ("misses every solid", "move the void into a solid or delete it"),
        ("reaches outside", "keep the void inside the box of the solids"),
        ("more than the solids hold", "make the void smaller"),
        ("crosses itself", "list the points in order around the outline"),
        ("crosses the axis", "keep every r in the profile at 0 or above"),
        ("revolve angle", "use an angle above 0 and up to 360deg"),
        ("zero-length", "delete the repeated path point"),
        ("folds back", "do not send the path back along itself"),
        ("vertex count", "give both outlines the same number of points"),
        ("must be positive", "use a size above 0"),
        ("no area", "give the outline a width and a depth"),
        ("no volume", "give the body a size in every direction"),
        ("no nested family", "nest a family this text defines, or a ready part by its name"),
        ("has no parameter", "set only parameters the nested family has"),
        ("unknown name", "declare the name with param or ref"),
        ("expected", "check the units: lengths take mm or m, angles deg"),
    ];
    table.iter().find(|t| msg.contains(t.0)).map_or("correct the statement", |t| t.1)
}

/// Operators of the family block named by `family` (outside in), with lines of the whole text.
fn block(text: &str, family: &[String]) -> Vec<Stmt> {
    let (mut off, mut t) = (0, text.to_string());
    for name in family {
        let Some(b) = stmts(&t).into_iter().find(|s| s.head == "begin" && &s.name == name) else {
            return vec![];
        };
        let inner: Vec<&str> = t.lines().skip(b.first + 1).take(b.last.saturating_sub(b.first + 1)).collect();
        off += b.first + 1;
        t = inner.join("\n");
    }
    let mut v = stmts(&t);
    for s in &mut v {
        s.first += off;
        s.last += off;
    }
    v
}

fn fault_stmt(text: &str, x: &Fault) -> Option<Stmt> {
    let b = block(text, &x.family);
    match x.symbol {
        Some(k) => b.into_iter().filter(|s| s.head == "symbol").nth(k),
        None => b.into_iter().find(|s| {
            s.name == x.name && (SOLID_HEADS.contains(&s.head.as_str()) || s.head == "nest")
        }),
    }
}

fn reason(x: &Fault) -> &str {
    if x.miss {
        "void misses every solid"
    } else {
        &x.msg
    }
}

fn fault_note(text: &str, x: &Fault) -> Note {
    Note {
        line: fault_stmt(text, x).map_or(0, |s| s.first + 1),
        name: x.name.clone(),
        reason: reason(x).to_string(),
        fix: hint(reason(x)).to_string(),
        action: Action::Disabled,
    }
}

/// The first statement the parser refuses, with the family block it stands in.
fn refused(text: &str, family: &mut Vec<String>) -> Option<(Option<Stmt>, String)> {
    let e = match Family::parse(text) {
        Ok(_) => return None,
        Err(e) => e,
    };
    let own = stmts(text);
    let at = |line: usize| own.iter().find(|s| s.first < line && line <= s.last + 1).cloned();
    Some(match e {
        FamilyError::Parse { line, msg } if msg.starts_with("nested family: ") => {
            let b = at(line);
            let inner = b.as_ref().and_then(|b| {
                let l: Vec<&str> = text.lines().skip(b.first + 1).take(b.last.saturating_sub(b.first + 1)).collect();
                family.push(b.name.clone());
                let (s, m) = refused(&l.join("\n"), family)?;
                let s = s.map(|mut s| {
                    s.first += b.first + 1;
                    s.last += b.first + 1;
                    s
                });
                Some((s, m))
            });
            inner.unwrap_or((b, msg))
        }
        FamilyError::Parse { line, msg } => (at(line), msg),
        FamilyError::Cycle(names) => {
            let s = own.iter().find(|s| matches!(s.head.as_str(), "param" | "ref") && names.contains(&s.name));
            (s.cloned(), format!("formula cycle: {}", names.join(" -> ")))
        }
        FamilyError::Param { name, msg } | FamilyError::Geometry { solid: name, msg } => {
            let mut c: Vec<&Stmt> = own.iter().filter(|s| s.name == name || s.head == name).collect();
            let quoted = msg.split('\'').nth(1).unwrap_or("\0");
            if msg.starts_with("visible") {
                c.retain(|s| s.head == "visible");
            } else if c.len() > 1 && c.iter().any(|s| s.text.contains(quoted)) {
                c.retain(|s| s.text.contains(quoted));
            }
            let s = if msg.contains("twice") { c.last() } else { c.first() };
            (s.map(|s| (*s).clone()), msg)
        }
    })
}

struct Work {
    lines: Vec<String>,
    notes: Vec<Note>,
    tries: HashMap<usize, u32>,
    fix: bool,
}

impl Work {
    fn new(text: &str, fix: bool) -> Work {
        Work { lines: text.lines().map(str::to_string).collect(), notes: vec![], tries: HashMap::new(), fix }
    }

    fn text(&self) -> String {
        let mut t = self.lines.join("\n");
        t.push('\n');
        t
    }

    fn note(&mut self, line0: usize, name: &str, why: &str, fix: String, action: Action) {
        let n = Note { line: line0 + 1, name: name.into(), reason: why.into(), fix, action };
        self.notes.push(n);
    }

    /// Comments a statement out; false when it cannot be spared.
    fn disable(&mut self, s: &Stmt, why: &str) -> bool {
        if s.head == "family" || s.first >= self.lines.len() {
            return false;
        }
        for k in s.first..=s.last.min(self.lines.len() - 1) {
            self.lines[k] = format!("{OFF}{}", self.lines[k]);
        }
        // earlier fixes of the same line no longer describe the text
        let line = s.first + 1;
        self.notes.retain(|n| n.line != line);
        let name = if s.head == "symbol" || s.name.is_empty() { &s.head } else { &s.name };
        self.note(s.first, name, why, hint(why).into(), Action::Disabled);
        true
    }

    fn replace(&mut self, s: &Stmt, new: String, why: &str, what: String) {
        self.lines[s.first] = new;
        for k in s.first + 1..=s.last.min(self.lines.len() - 1) {
            self.lines[k] = String::new();
        }
        self.note(s.first, &s.name, why, what, Action::Fixed);
    }

    fn may_fix(&mut self, s: &Stmt) -> bool {
        let n = self.tries.entry(s.first).or_insert(0);
        *n += 1;
        self.fix && *n <= TRIES
    }

    /// Brackets left open before the next statement, and blocks without their `end`.
    fn close(&mut self) {
        let (mut open, mut depth, mut start) = (0i32, 0i32, 0usize);
        for k in 0..self.lines.len() {
            let code = self.lines[k].split('#').next().unwrap_or("").trim().to_string();
            let mut w = code.split_whitespace();
            let head = w.next().unwrap_or("");
            let starts = w.next().is_some() && (HEADS.contains(&head) || ext::STMTS.contains(&head));
            if open > 0 && (starts || matches!(head, "begin" | "end")) {
                let b = (start..k).rev().find(|b| !self.lines[*b].trim().is_empty()).unwrap_or(start);
                let tail = ")".repeat(open as usize);
                let l = self.lines[b].split('#').next().unwrap_or("").trim_end().to_string();
                self.lines[b] = format!("{l}{tail}");
                let name = self.lines[start].split_whitespace().nth(1).unwrap_or("").to_string();
                self.note(start, &name, "bracket is not closed", format!("added {tail}"), Action::Fixed);
                open = 0;
            }
            match head {
                "begin" => depth += 1,
                "end" if depth > 0 => depth -= 1,
                "end" => {
                    self.lines[k] = format!("{OFF}{}", self.lines[k]);
                    self.note(k, "end", "'end' without 'begin'", "delete it".into(), Action::Disabled);
                    continue;
                }
                _ => {}
            }
            if open == 0 {
                start = k;
            }
            open = (open + code.matches('(').count() as i32 - code.matches(')').count() as i32).max(0);
        }
        let last = self.lines.len();
        if open > 0 {
            let tail = ")".repeat(open as usize);
            let name = self.lines[start].split_whitespace().nth(1).unwrap_or("").to_string();
            self.lines[last - 1].push_str(&tail);
            self.note(start, &name, "bracket is not closed", format!("added {tail}"), Action::Fixed);
        }
        for _ in 0..depth {
            self.lines.push("end".into());
            self.note(last.saturating_sub(1), "begin", "'begin' without 'end'", "added end".into(), Action::Fixed);
        }
    }

    /// Until the text parses; false when it cannot.
    fn parse(&mut self) -> bool {
        if Family::parse(&self.text()).is_ok() {
            return true;
        }
        self.close();
        for _ in 0..ROUNDS {
            let mut family = vec![];
            let text = self.text();
            let Some((s, why)) = refused(&text, &mut family) else { return true };
            let Some(s) = s else { return false };
            if s.head == "nest" && self.may_fix(&s) {
                if let Some((new, what)) = fix_nest(&s, &why) {
                    self.replace(&s, new, &why, what);
                    self.lines = parts::embed(&self.text()).lines().map(str::to_string).collect();
                    continue;
                }
            }
            if !self.disable(&s, &why) {
                return false;
            }
        }
        false
    }

    /// Until every type builds; false when something stays broken.
    fn build(&mut self) -> bool {
        for _ in 0..ROUNDS {
            let text = self.text();
            let Ok(f) = Family::parse(&text) else { return false };
            let mut sets: Vec<(Option<&str>, _)> = f.types.iter().map(|t| (Some(t.name.as_str()), t.values.clone())).collect();
            if sets.is_empty() {
                sets.push((None, vec![]));
            }
            let mut todo: Vec<(Stmt, Fault, Option<Resolved>)> = vec![];
            let mut seen = HashSet::new();
            let own = stmts(&text);
            for (ty, vals) in &sets {
                let r = match f.resolve(vals, &[]) {
                    Ok(r) => r,
                    Err(e) => {
                        let vis = match &e {
                            FamilyError::Param { name, .. } => {
                                own.iter().find(|s| s.head == "visible" && &s.name == name)
                            }
                            _ => None,
                        };
                        let line = vis.or_else(|| {
                            let t = (*ty)?;
                            f.resolve(&[], &[]).ok()?;
                            own.iter().find(|s| s.head == "type" && s.name == t)
                        });
                        let Some(s) = line.cloned() else { return false };
                        if !self.disable(&s, &e.to_string()) {
                            return false;
                        }
                        break;
                    }
                };
                let Ok(faults) = f.faults(&r, Lod::Medium) else { return false };
                for x in faults {
                    let Some(s) = fault_stmt(&text, &x) else { return false };
                    if seen.insert(s.first) {
                        let r = x.family.is_empty().then(|| r.clone());
                        todo.push((s, x, r));
                    }
                }
            }
            if todo.is_empty() {
                if self.text() == text {
                    return true;
                }
                continue;
            }
            for (s, x, r) in todo {
                if self.lines[s.first].starts_with(OFF) {
                    continue;
                }
                let why = reason(&x).to_string();
                let r = r.or_else(|| nested_values(&f, &x.family));
                if self.may_fix(&s) {
                    if let Some((new, what)) = r.as_ref().and_then(|r| fix_solid(&s, &x, r)) {
                        self.replace(&s, new, &why, what);
                        continue;
                    }
                }
                if !self.disable(&s, &why) {
                    return false;
                }
            }
            if !self.parse() {
                return false;
            }
        }
        false
    }

    /// Discs turned about a plan point that was written as (x, z), far from everything else.
    fn strays(&mut self) {
        let text = self.text();
        let Ok(f) = Family::parse(&text) else { return };
        if f.hosting == Hosting::Ceiling || f.solids.len() < 2 {
            return;
        }
        let vals = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
        let Ok(r) = f.resolve(&vals, &[]) else { return };
        let Ok(b) = f.build_check(&r, Lod::Medium) else { return };
        for s in f.solids.iter().filter(|s| !s.void && s.pattern.is_empty() && matches!(s.shape, Shape::Revolve { .. })) {
            let (mut own, mut rest) = ([NONE, NONE], [NONE, NONE]);
            (own[1], rest[1]) = (-NONE, -NONE);
            for (t, k) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
                let bx = if b.parts[*k as usize].name == s.name { &mut own } else { &mut rest };
                for i in t {
                    grow(bx, b.mesh.positions[*i as usize]);
                }
            }
            if own[0].x > own[1].x || rest[0].x > rest[1].x || gap(&own, &rest) < 0.2 {
                continue;
            }
            let Some(st) = stmts(&text).into_iter().find(|x| x.head == "revolve" && x.name == s.name) else { continue };
            let Some((new, bx)) = as_disc(&st, &r) else { continue };
            if gap(&bx, &rest) <= 0.001 {
                let why = format!("stands {:.0} mm away from the other bodies", gap(&own, &rest) * 1000.0);
                let what = "axis was written as (x, z); made a disc that faces y".to_string();
                self.replace(&st, new, &why, what);
            }
        }
    }
}

const NONE: V3 = V3 { x: 1e30, y: 1e30, z: 1e30 };

fn grow(b: &mut [V3; 2], p: V3) {
    b[0] = V3 { x: b[0].x.min(p.x), y: b[0].y.min(p.y), z: b[0].z.min(p.z) };
    b[1] = V3 { x: b[1].x.max(p.x), y: b[1].y.max(p.y), z: b[1].z.max(p.z) };
}

/// Largest empty distance between two boxes along an axis; 0 when they touch.
fn gap(a: &[V3; 2], b: &[V3; 2]) -> f64 {
    let d = |a0: f64, a1: f64, b0: f64, b1: f64| (b0 - a1).max(a0 - b1).max(0.0);
    d(a[0].x, a[1].x, b[0].x, b[1].x)
        .max(d(a[0].y, a[1].y, b[0].y, b[1].y))
        .max(d(a[0].z, a[1].z, b[0].z, b[1].z))
}

/// Values of a nested family by its own first type.
fn nested_values(f: &Family, path: &[String]) -> Option<Resolved> {
    let mut c = f;
    for n in path {
        c = c.ext.child(n)?;
    }
    let v = c.types.first().map(|t| t.values.clone()).unwrap_or_default();
    c.resolve(&v, &[]).ok()
}

/// Words and calls of a statement, so a clause can be replaced.
struct Clauses {
    head: String,
    it: Vec<(String, Option<String>)>,
}

impl Clauses {
    fn of(s: &Stmt) -> Option<Clauses> {
        let (head, rest) = s.text.split_once(char::is_whitespace)?;
        Some(Clauses { head: head.into(), it: super::items(rest).ok()? })
    }
    fn at(&self, names: &[&str]) -> Option<usize> {
        self.it.iter().position(|(w, a)| a.is_some() && names.contains(&w.as_str()))
    }
    fn args(&self, k: usize) -> Vec<String> {
        split_top(self.it[k].1.as_deref().unwrap_or(""))
    }
    fn set(&mut self, k: usize, args: &[String]) {
        self.it[k].1 = Some(args.join(", "));
    }
    fn text(&self) -> String {
        let w: Vec<String> = self
            .it
            .iter()
            .map(|(w, a)| match a {
                Some(a) => format!("{w}({a})"),
                None => w.clone(),
            })
            .collect();
        format!("{} {}", self.head, w.join(" "))
    }
}

fn value(s: &str, r: &Resolved) -> Option<f64> {
    let q = super::ex(s).ok()?.eval(&|n| r.nums.get(n).copied()).ok()?;
    q.v.is_finite().then_some(q.v)
}

fn values(a: &[String], r: &Resolved) -> Option<Vec<f64>> {
    a.iter().map(|s| value(s, r)).collect()
}

fn mm(v: f64) -> String {
    let t = format!("{:.4}", v * 1000.0);
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{}mm", if t == "-0" { "0" } else { t })
}

fn is_const(s: &str) -> bool {
    let mut v = vec![];
    super::ex(s).map(|e| e.vars(&mut v)).is_ok() && v.is_empty()
}

fn pairs(v: &[f64]) -> Vec<V2> {
    v.chunks(2).map(|c| v2(c[0], c[1])).collect()
}

fn listed(p: &[V2]) -> Vec<String> {
    p.iter().flat_map(|q| [mm(q.x), mm(q.y)]).collect()
}

/// Points without neighbours at the same place, the last against the first too.
fn distinct(mut p: Vec<V2>) -> Vec<V2> {
    p.dedup_by(|a, b| (*a - *b).len() < 1e-9);
    while p.len() > 1 && (p[0] - p[p.len() - 1]).len() < 1e-9 {
        p.pop();
    }
    p
}

fn fix_nest(s: &Stmt, why: &str) -> Option<(String, String)> {
    let mut c = Clauses::of(s)?;
    let name = c.it.first()?.0.clone();
    if why.contains("no nested family") {
        let k = c.it.iter().skip(1).position(|x| x.1.is_none())? + 1;
        parts::source(&name)?;
        c.it[k].0 = name.clone();
        return Some((c.text(), format!("nested the ready part {name}")));
    }
    let bad = why.split("has no parameter ").nth(1).map(str::trim);
    let bad = bad.or_else(|| why.split(' ').next().filter(|_| why.contains("is a formula and cannot be set")));
    if let Some(p) = bad {
        let k = c.at(&["set"])?;
        let mut a = c.args(k);
        a.retain(|x| x.split('=').next().map(str::trim) != Some(p));
        if a.is_empty() {
            c.it.remove(k);
        } else {
            c.set(k, &a);
        }
        return Some((c.text(), format!("removed {p} from set()")));
    }
    if why.contains("has no type") {
        c.it.remove(c.at(&["type"])?);
        return Some((c.text(), "removed type(), the default values are used".into()));
    }
    None
}

fn fix_solid(s: &Stmt, x: &Fault, r: &Resolved) -> Option<(String, String)> {
    let mut c = Clauses::of(s)?;
    let void = c.it.iter().any(|w| w.0 == "void" && w.1.is_none());
    let range = c.at(&["z", "range"]);
    let m = x.msg.as_str();
    let zs = range.map(|k| c.args(k)).unwrap_or_default();
    let outlines: Vec<usize> = (0..c.it.len())
        .filter(|k| c.it[*k].1.is_some() && super::profile(&c.it[*k].0, c.it[*k].1.as_deref().unwrap_or("")).ok().flatten().is_some())
        .collect();
    let what: String = if m.contains("reaches outside") {
        if x.miss {
            return None;
        }
        clip(&mut c, range?, *outlines.first()?, x.bbox?, r)?
    } else if m.contains("no depth") || m.contains("above bottom") || m.contains("must grow") {
        let v = values(&zs, r)?;
        let k = range?;
        if v.len() >= 2 && v.windows(2).all(|w| w[0] > w[1] + 1e-9) {
            // written from the top down: the same body from the bottom up
            let mut a = zs;
            a.reverse();
            c.set(k, &a);
            let (n, old) = (outlines.len(), c.it.clone());
            for (i, o) in outlines.iter().enumerate() {
                c.it[*o] = old[outlines[n - 1 - i]].clone();
            }
            "put the heights and outlines in rising order".into()
        } else if v.len() == 2 && !void && c.head != "loft" {
            c.set(k, &[zs[0].clone(), format!("{} + {THIN}", zs[0])]);
            format!("gave it a thickness of {THIN}")
        } else {
            return None;
        }
    } else if m.contains("zero-length") {
        let k = c.at(&["path"])?;
        let a = c.args(k);
        let v = values(&a, r)?;
        let (mut out, mut last): (Vec<String>, Option<&[f64]>) = (vec![], None);
        for (w, t) in v.chunks(3).zip(a.chunks(3)) {
            if last.is_some_and(|l| l.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-9)) {
                continue;
            }
            last = Some(w);
            out.extend(t.iter().cloned());
        }
        if out.len() < 6 {
            return None;
        }
        c.set(k, &out);
        "removed the repeated path point".into()
    } else if m.contains("crosses the axis") {
        off_axis(&mut c, *outlines.first()?, r)?
    } else if m.contains("revolve angle") {
        let k = c.at(&["angle"])?;
        let a = c.args(k).first()?.clone();
        let v = value(&a, r)?;
        let full = std::f64::consts::TAU;
        let new = if v < -1e-9 && v >= -full - 1e-9 { format!("-({a})") } else { "360deg".into() };
        c.set(k, &[new.clone()]);
        format!("set angle({new})")
    } else if m.contains("radius must be positive") {
        let k = c.at(&["circle"])?;
        let mut a = c.args(k);
        if a.len() != 3 || value(&a[2], r)? >= -1e-9 {
            return None;
        }
        a[2] = format!("-({})", a[2]);
        c.set(k, &a);
        "made the radius positive".into()
    } else if m.contains("expected length, got number") {
        in_mm(&mut c)?
    } else if m.contains("vertex count") {
        even(&mut c, &outlines, r)?
    } else if m.contains("crosses itself") {
        let mut done = false;
        for k in outlines {
            let a = c.args(k);
            if c.it[k].0 != "poly" || a.len() % 2 != 0 || !a.iter().all(|s| is_const(s)) {
                continue;
            }
            let p = distinct(pairs(&values(&a, r)?));
            if p.len() > 3 && !super::build::simple(&p) {
                c.set(k, &listed(&untangled(&p)?));
                done = true;
            }
        }
        if !done {
            return None;
        }
        "put the outline in order".into()
    } else {
        return None;
    };
    Some((c.text(), what))
}

/// Sizes written without a unit. Read as millimetres only when one of them is too big for metres.
fn in_mm(c: &mut Clauses) -> Option<String> {
    const SIZES: [&str; 7] = ["rect", "circle", "poly", "z", "range", "path", "axis"];
    // num-lint: family definition text, invariant form
    let bare = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v != 0.0);
    let mut most: f64 = 0.0;
    for k in 0..c.it.len() {
        if c.it[k].1.is_none() || !SIZES.contains(&c.it[k].0.as_str()) {
            continue;
        }
        let mut a = c.args(k);
        for s in &mut a {
            if let Some(v) = bare(s) {
                most = most.max(v.abs());
                *s = format!("{}mm", s.trim());
            }
        }
        c.set(k, &a);
    }
    (most >= 5.0).then(|| "read the sizes without a unit as mm".into())
}

/// A simple outline from a crossing one: four points by angle, else one stray point dropped.
fn untangled(p: &[V2]) -> Option<Vec<V2>> {
    if p.len() == 4 {
        let m = v2(p.iter().map(|q| q.x).sum::<f64>() / 4.0, p.iter().map(|q| q.y).sum::<f64>() / 4.0);
        let mut o = p.to_vec();
        o.sort_by(|a, b| (a.y - m.y).atan2_p(a.x - m.x).total_cmp(&(b.y - m.y).atan2_p(b.x - m.x)));
        return Some(o);
    }
    (0..p.len().min(200))
        .map(|k| {
            let mut o = p.to_vec();
            o.remove(k);
            o
        })
        .filter(|o| super::build::simple(o))
        .max_by(|a, b| crate::poly::area(a).abs().total_cmp(&crate::poly::area(b).abs()))
}

/// Blend outlines with different point counts: the shorter one gets points on its long edges.
fn even(c: &mut Clauses, outlines: &[usize], r: &Resolved) -> Option<String> {
    let [a, b] = outlines else { return None };
    if c.it[*a].0 != "poly" || c.it[*b].0 != "poly" {
        return None;
    }
    let mut p = vec![];
    for k in [*a, *b] {
        let t = c.args(k);
        if !t.iter().all(|s| is_const(s)) {
            return None;
        }
        p.push(distinct(pairs(&values(&t, r)?)));
    }
    let n = p[0].len().max(p[1].len());
    for q in &mut p {
        if q.len() < 3 {
            return None;
        }
        while q.len() < n {
            let len = |i: usize| (q[(i + 1) % q.len()] - q[i]).len();
            let i = (0..q.len()).max_by(|x, y| len(*x).total_cmp(&len(*y)))?;
            let mid = (q[i] + q[(i + 1) % q.len()]) * 0.5;
            q.insert(i + 1, mid);
        }
    }
    c.set(*a, &listed(&p[0]));
    c.set(*b, &listed(&p[1]));
    Some("gave both outlines the same number of points".into())
}

/// A revolve profile with negative radii.
fn off_axis(c: &mut Clauses, k: usize, r: &Resolved) -> Option<String> {
    let mut a = c.args(k);
    if !matches!(c.it[k].0.as_str(), "poly" | "rect") {
        return None;
    }
    let xs: Vec<f64> = a.iter().step_by(2).map(|s| value(s, r)).collect::<Option<_>>()?;
    let ax = c.at(&["axis"]).and_then(|k| c.args(k).first().cloned());
    let moved = ax.filter(|t| value(t, r).is_some_and(|v| v.abs() > 1e-9 && xs.iter().all(|x| x - v >= -1e-9)));
    let (f, what): (Box<dyn Fn(&str) -> String>, &str) = if xs.iter().all(|x| *x <= 1e-9) {
        (Box::new(|s| format!("-({s})")), "mirrored the profile to the positive side of the axis")
    } else if let Some(t) = moved {
        (Box::new(move |s| format!("({s}) - ({t})")), "measured the profile from the axis")
    } else {
        (Box::new(|s| format!("max({s}, 0mm)")), "cut the profile off at the axis")
    };
    for (i, s) in a.iter_mut().enumerate() {
        if i % 2 == 0 {
            *s = f(s);
        }
    }
    c.set(k, &a);
    Some(what.into())
}

/// A cut that pokes past the solids is trimmed to their box.
fn clip(c: &mut Clauses, range: usize, k: usize, b: [V3; 2], r: &Resolved) -> Option<String> {
    if c.head != "extrude" {
        return None;
    }
    let dir = match c.at(&["dir"]) {
        Some(d) => c.it[d].1.clone()?,
        None => "z".into(),
    };
    let (u, v, w) = match dir.trim() {
        "x" => ([b[0].y, b[1].y], [b[0].z, b[1].z], [b[0].x, b[1].x]),
        "y" => ([b[0].x, b[1].x], [b[0].z, b[1].z], [b[0].y, b[1].y]),
        _ => ([b[0].x, b[1].x], [b[0].y, b[1].y], [b[0].z, b[1].z]),
    };
    let into = |s: &str, l: [f64; 2]| -> Option<String> {
        let x = value(s, r)?;
        let (f, t) = if x < l[0] - 1e-9 {
            ("max", l[0])
        } else if x > l[1] + 1e-9 {
            ("min", l[1])
        } else {
            return Some(s.to_string());
        };
        Some(if is_const(s) { mm(t) } else { format!("{f}({s}, {})", mm(t)) })
    };
    let z: Vec<String> = c.args(range).iter().map(|s| into(s, w)).collect::<Option<_>>()?;
    c.set(range, &z);
    let a = c.args(k);
    match c.it[k].0.as_str() {
        "rect" if a.len() == 4 => {
            let n: Vec<String> = a.iter().enumerate().map(|(i, s)| into(s, if i % 2 == 0 { u } else { v })).collect::<Option<_>>()?;
            c.set(k, &n);
        }
        "poly" => {
            let p = pairs(&values(&a, r)?);
            let inside = |q: &V2| q.x >= u[0] - 1e-9 && q.x <= u[1] + 1e-9 && q.y >= v[0] - 1e-9 && q.y <= v[1] + 1e-9;
            if !p.iter().all(inside) {
                if !a.iter().all(|s| is_const(s)) {
                    return None;
                }
                let mut p = p;
                for (nx, ny, d) in [(1.0, 0.0, u[0]), (-1.0, 0.0, -u[1]), (0.0, 1.0, v[0]), (0.0, -1.0, -v[1])] {
                    p = half(&p, nx, ny, d);
                }
                let p = distinct(p);
                if p.len() < 3 {
                    return None;
                }
                c.set(k, &listed(&p));
            }
        }
        _ => {}
    }
    Some("trimmed the void to the solids".into())
}

/// Part of an outline where `nx x + ny y >= d`.
fn half(p: &[V2], nx: f64, ny: f64, d: f64) -> Vec<V2> {
    let side = |q: &V2| q.x * nx + q.y * ny - d;
    let mut out = vec![];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let (sa, sb) = (side(&a), side(&b));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa > 0.0 && sb < 0.0) || (sa < 0.0 && sb > 0.0) {
            out.push(a + (b - a) * (sa / (sa - sb)));
        }
    }
    out
}

/// A full disc about `axis(a, b)` as an extrusion along y with (a, b) read as (x, z), and its box.
fn as_disc(s: &Stmt, r: &Resolved) -> Option<(String, [V3; 2])> {
    let mut c = Clauses::of(s)?;
    let (pk, ak) = (c.at(&["poly", "rect"])?, c.at(&["axis"])?);
    let full = match c.at(&["angle"]) {
        Some(k) => value(c.args(k).first()?, r)? > std::f64::consts::TAU - 1e-9,
        None => true,
    };
    let p = values(&c.args(pk), r)?;
    let (xs, ys): (Vec<f64>, Vec<f64>) = p.chunks(2).map(|q| (q[0], q[1])).unzip();
    let (lo, hi) = (|v: &[f64]| v.iter().copied().fold(1e30, f64::min), |v: &[f64]| v.iter().copied().fold(-1e30, f64::max));
    let (rad, y0, y1) = (hi(&xs), lo(&ys), hi(&ys));
    let corner = |x: f64, y: f64| (x.abs() < 1e-9 || (x - rad).abs() < 1e-9) && ((y - y0).abs() < 1e-9 || (y - y1).abs() < 1e-9);
    let plain = (c.it[pk].0 == "rect" && p.len() == 4) || p.len() == 8;
    if !full || !plain || lo(&xs).abs() > 1e-9 || !p.chunks(2).all(|q| corner(q[0], q[1])) {
        return None;
    }
    let at = c.args(ak);
    let (a, b) = (value(at.first()?, r)?, value(at.get(1)?, r)?);
    c.head = "extrude".into();
    c.it[pk] = ("circle".into(), Some(format!("{}, {}, {}", at[0], at[1], mm(rad))));
    c.it[ak] = ("dir".into(), Some("y".into()));
    c.it.retain(|w| w.0 != "angle");
    c.it.push(("range".into(), Some(format!("{}, {}", mm(y0), mm(y1)))));
    let bx = [V3 { x: a - rad, y: y0, z: b - rad }, V3 { x: a + rad, y: y1, z: b + rad }];
    Some((c.text(), bx))
}

/// Repairs what can be repaired and comments out the rest of the bad lines.
pub fn repair(text: &str) -> Repaired {
    let mut w = Work::new(text, true);
    let mut ok = w.parse() && w.build();
    if ok {
        w.strays();
        ok = w.build();
    }
    let text = w.text();
    w.notes.sort_by_key(|n| n.line);
    Repaired { text, notes: w.notes, ok }
}

/// The family without the lines the parser refuses, and those lines; none when nothing is sound.
pub fn sound(text: &str) -> Option<(Family, Vec<Note>)> {
    let mut w = Work::new(text, false);
    if !w.parse() {
        return None;
    }
    Some((Family::parse(&w.text()).ok()?, w.notes))
}

/// What a placed instance shows without: its family text, type values and own values.
pub fn left_out(text: &str, type_values: &str, own: &str) -> Vec<String> {
    let (f, mut notes) = match Family::parse(text) {
        Ok(f) => (f, vec![]),
        Err(e) => match sound(text) {
            Some(x) => x,
            None => return vec![e.to_string()],
        },
    };
    let built = f.assignments(type_values).and_then(|t| {
        let i = f.assignments(own)?;
        let r = f.resolve(&t, &i).map_err(|e| e.to_string())?;
        f.build_lenient(&r, Lod::Medium).map_err(|e| e.to_string())
    });
    match built {
        Ok((_, faults)) => notes.extend(faults.iter().map(|x| fault_note(text, x))),
        Err(e) => return vec![e],
    }
    notes.iter().map(|n| n.to_string()).collect()
}
