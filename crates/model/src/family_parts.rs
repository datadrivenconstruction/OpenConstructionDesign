// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Named parametric sub-parts for `define_family`. An entry of `parts`,
//! `{"use": "flange", "name": "Inlet", "at": [x, y, z], "axis": "x", "od": "165mm", "t": "18mm"}`,
//! expands to plain forms (and a connector for `pipe_stub`), so a model composes a family from
//! parts instead of writing every solid. Arguments are expressions over the family's parameters.
//!
//! Local frame of a part: `s` runs along `axis` (`x`, `y`, `z`, `-x`, `-y`, `-z`) from `at`;
//! `u`, `v` span the cross-section: (x, y) for a z axis, (y, z) for x, (x, z) for y.

use ddc_geom::pm::Pm;
use serde_json::{json, Map, Value as J};

/// How an argument is read: a bare number in a length takes the family unit, in an angle `deg`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg {
    Len,
    Count,
    Angle,
    Word(&'static [&'static str]),
    /// Free text: a connector or system name.
    Name,
}

/// One library part: its arguments `(name, kind, default)` (`None`: required; `{arg}` in a
/// default is that argument's value) and what it builds.
pub struct PartDef {
    pub name: &'static str,
    pub about: &'static str,
    pub args: &'static [(&'static str, Arg, Option<&'static str>)],
    build: fn(&mut Ctx) -> Result<(), String>,
}

/// Arguments every part takes besides its own.
pub const COMMON: &[&str] = &["use", "name", "at", "axis", "mat", "material", "detail", "pattern"];

const SECTIONS: &[&str] = &["I", "H", "C", "U", "L", "T", "RHS", "SHS", "CHS", "flat", "round"];
const SHAPES: &[&str] = &["square", "round"];
const NETS: &[&str] = &["pipe", "duct", "conduit", "cable_tray"];
const SIDES: &[&str] = &["inlet", "outlet"];

pub static PARTS: &[PartDef] = &[
    PartDef {
        name: "pipe_stub",
        about: "straight pipe end along axis; optional bore (void) and a connector at its free end",
        args: &[
            ("od", Arg::Len, None),
            ("length", Arg::Len, None),
            ("bore", Arg::Len, Some("")),
            ("connect", Arg::Name, Some("")),
            ("size", Arg::Len, Some("{od}")),
            ("kind", Arg::Word(NETS), Some("pipe")),
            ("side", Arg::Word(SIDES), Some("")),
            ("system", Arg::Name, Some("")),
        ],
        build: pipe_stub,
    },
    PartDef {
        name: "flange",
        about: "disc on the axis, optional bore and bolt holes on a circle (pcd)",
        args: &[
            ("od", Arg::Len, None),
            ("t", Arg::Len, None),
            ("bore", Arg::Len, Some("")),
            ("pcd", Arg::Len, Some("")),
            ("bolts", Arg::Count, Some("4")),
            ("hole", Arg::Len, Some("({od} - {pcd}) * 2 / 5")),
        ],
        build: flange,
    },
    PartDef {
        name: "bolt_circle",
        about: "n studs of diameter d on a circle pcd, each with a head of diameter head",
        args: &[
            ("d", Arg::Len, None),
            ("length", Arg::Len, None),
            ("pcd", Arg::Len, None),
            ("n", Arg::Count, Some("4")),
            ("head", Arg::Len, Some("")),
        ],
        build: bolt_circle,
    },
    PartDef {
        name: "handle",
        about: "pull grip: two posts of height standoff joined by a bar of diameter d, posts span apart along u",
        args: &[("span", Arg::Len, None), ("standoff", Arg::Len, None), ("d", Arg::Len, Some("{standoff} / 3"))],
        build: handle,
    },
    PartDef {
        name: "hinge",
        about: "knuckle of diameter d along axis with two leaves of width leaf and thickness t",
        args: &[
            ("length", Arg::Len, None),
            ("leaf", Arg::Len, None),
            ("t", Arg::Len, Some("2mm")),
            ("d", Arg::Len, Some("{t} * 4")),
        ],
        build: hinge,
    },
    PartDef {
        name: "legs",
        about: "four vertical legs (axis z) at the corners of span_x by span_y centred on at",
        args: &[
            ("span_x", Arg::Len, None),
            ("span_y", Arg::Len, None),
            ("height", Arg::Len, None),
            ("size", Arg::Len, None),
            ("shape", Arg::Word(SHAPES), Some("square")),
        ],
        build: legs,
    },
    PartDef {
        name: "drawer",
        about: "drawer box: front at v = 0, sides, back and bottom going +v, centred on u, height along s",
        args: &[
            ("width", Arg::Len, None),
            ("depth", Arg::Len, None),
            ("height", Arg::Len, None),
            ("t", Arg::Len, Some("15mm")),
            ("front", Arg::Len, Some("{t}")),
        ],
        build: drawer,
    },
    PartDef {
        name: "profile",
        about: "structural section of depth h (v) and width b (u) along the axis",
        args: &[
            ("section", Arg::Word(SECTIONS), None),
            ("h", Arg::Len, None),
            ("length", Arg::Len, None),
            ("b", Arg::Len, Some("{h}")),
            ("tw", Arg::Len, Some("{h} / 20")),
            ("tf", Arg::Len, Some("{tw} * 3 / 2")),
        ],
        build: profile,
    },
    PartDef {
        name: "box",
        about: "w (u) by d (v) by h (s) block centred on the axis; fillet or chamfer rounds the edges along s",
        args: &[
            ("w", Arg::Len, None),
            ("d", Arg::Len, None),
            ("h", Arg::Len, None),
            ("fillet", Arg::Len, Some("")),
            ("chamfer", Arg::Len, Some("")),
        ],
        build: box_part,
    },
    PartDef {
        name: "rib",
        about: "triangular stiffener: legs a along u and b along s, thickness t across v",
        args: &[("a", Arg::Len, None), ("b", Arg::Len, None), ("t", Arg::Len, None)],
        build: rib,
    },
    PartDef {
        name: "frame",
        about: "rectangular frame in the u-s plane: outer w by h, member width m, depth along v",
        args: &[
            ("w", Arg::Len, None),
            ("h", Arg::Len, None),
            ("m", Arg::Len, None),
            ("depth", Arg::Len, Some("{m}")),
        ],
        build: frame,
    },
    PartDef {
        name: "hole",
        about: "round void of diameter d and depth along the axis",
        args: &[("d", Arg::Len, None), ("depth", Arg::Len, None)],
        build: hole,
    },
];

pub fn find(name: &str) -> Option<&'static PartDef> {
    let n = name.trim().to_lowercase().replace([' ', '-'], "_");
    PARTS.iter().find(|p| p.name == n)
}

/// One line per part for `help define_family`: `flange(od, t, bore?, pcd?, bolts=4, hole?)`.
pub fn index() -> Vec<String> {
    PARTS
        .iter()
        .map(|p| {
            let a: Vec<String> = p
                .args
                .iter()
                .map(|(n, _, d)| match d {
                    None => n.to_string(),
                    Some("") => format!("{n}?"),
                    Some(d) if d.contains('{') => format!("{n}?"),
                    Some(d) => format!("{n}={d}"),
                })
                .collect();
            format!("{}({}): {}", p.name, a.join(", "), p.about)
        })
        .collect()
}

/// Forms and connectors a part entry expands to, or what is wrong with it.
#[derive(Debug, Default)]
pub struct Expanded {
    pub forms: Vec<J>,
    pub connectors: Vec<J>,
    /// Arguments renamed from a near name (`diameter` -> `od`).
    pub renamed: Vec<(String, String)>,
}

/// A problem of a part entry: the argument (empty for the entry) and the message.
pub type PartErr = (String, String);

/// Argument names a model often writes for the library's.
const ALIASES: &[(&str, &[&str])] = &[
    ("diameter", &["od", "d"]),
    ("dia", &["od", "d"]),
    ("outer_diameter", &["od"]),
    ("thickness", &["t"]),
    ("len", &["length"]),
    ("l", &["length"]),
    ("width", &["width", "w", "b", "span"]),
    ("height", &["height", "h", "standoff"]),
    ("count", &["n", "bolts"]),
    ("number", &["n", "bolts"]),
    ("bolt_circle", &["pcd"]),
    ("connector", &["connect"]),
];

/// Expands one `parts` entry; `unit` is the family unit for bare numbers (`None`: a bare
/// length is a problem).
pub fn expand(entry: &J, unit: Option<&str>) -> Result<Expanded, Vec<PartErr>> {
    let Some(o) = entry.as_object() else {
        return Err(vec![(String::new(), "a part is an object {use, name, ...}".into())]);
    };
    let used = o.get("use").or_else(|| o.get("part")).and_then(|v| v.as_str()).unwrap_or_default();
    let Some(def) = find(used) else {
        let names: Vec<&str> = PARTS.iter().map(|p| p.name).collect();
        return Err(vec![("use".into(), format!("unknown part '{used}'; parts: {}", names.join(", ")))]);
    };
    let mut errs: Vec<PartErr> = vec![];
    let name = o.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    if !ident(&name) {
        errs.push(("name".into(), format!("name '{name}' must be an identifier (letters, digits, _)")));
    }
    let mut out = Expanded::default();
    let mut given: Map<String, J> = Map::new();
    for (k, v) in o {
        if COMMON.contains(&k.as_str()) || k == "part" {
            continue;
        }
        if def.args.iter().any(|a| a.0 == k.as_str()) {
            given.insert(k.clone(), v.clone());
            continue;
        }
        let target = ALIASES
            .iter()
            .find(|(a, _)| *a == k.to_lowercase())
            .and_then(|(_, to)| to.iter().find(|t| def.args.iter().any(|a| a.0 == **t) && !o.contains_key(**t)));
        match target {
            Some(t) => {
                given.insert(t.to_string(), v.clone());
                out.renamed.push((k.clone(), t.to_string()));
            }
            None => {
                let a: Vec<&str> = def.args.iter().map(|a| a.0).collect();
                errs.push((k.clone(), format!("{} has no argument '{k}'; arguments: {}", def.name, a.join(", "))));
            }
        }
    }
    let mut args: Vec<(&'static str, String)> = vec![];
    for (n, kind, dflt) in def.args {
        let val = match given.get(*n) {
            Some(v) => match arg_value(v, *kind, unit) {
                Ok(s) => s,
                Err(m) => {
                    errs.push((n.to_string(), m));
                    continue;
                }
            },
            None => match dflt {
                None => {
                    errs.push((n.to_string(), format!("{} needs {n}", def.name)));
                    continue;
                }
                Some(d) => fill(d, &args),
            },
        };
        args.push((*n, val));
    }
    let at = match o.get("at") {
        None | Some(J::Null) => [String::from("0"), "0".into(), "0".into()],
        Some(J::Array(a)) if a.len() == 3 => {
            let mut p: [String; 3] = Default::default();
            for (k, x) in a.iter().enumerate() {
                match arg_value(x, Arg::Len, unit) {
                    Ok(s) => p[k] = s,
                    Err(m) => errs.push((format!("at/{k}"), m)),
                }
            }
            p
        }
        Some(_) => {
            errs.push(("at".into(), "at is [x, y, z]".into()));
            Default::default()
        }
    };
    let axis = match o.get("axis").map(|a| a.as_str().map(|s| s.trim().to_lowercase())) {
        None => Some((2, false)),
        Some(Some(a)) => match a.as_str() {
            "x" | "+x" => Some((0, false)),
            "y" | "+y" => Some((1, false)),
            "z" | "+z" => Some((2, false)),
            "-x" => Some((0, true)),
            "-y" => Some((1, true)),
            "-z" => Some((2, true)),
            _ => None,
        },
        Some(None) => None,
    };
    let Some(axis) = axis else {
        errs.push(("axis".into(), "axis is x, y, z, -x, -y or -z".into()));
        return Err(errs);
    };
    if !errs.is_empty() {
        return Err(errs);
    }
    let mut cx = Ctx {
        name,
        at,
        axis,
        args,
        extra: Map::new(),
        forms: vec![],
        connectors: vec![],
    };
    for k in ["mat", "material", "detail", "pattern"] {
        if let Some(v) = o.get(k) {
            cx.extra.insert(k.into(), v.clone());
        }
    }
    (def.build)(&mut cx).map_err(|m| vec![(String::new(), format!("{}: {m}", def.name))])?;
    out.forms = cx.forms;
    out.connectors = cx.connectors;
    Ok(out)
}

fn ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A number written bare: `500`, `-2.5`.
pub fn bare_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')) {
        return None;
    }
    crate::parse_invariant(t)
}

fn arg_value(v: &J, kind: Arg, unit: Option<&str>) -> Result<String, String> {
    let s = match v {
        J::String(s) => s.trim().to_string(),
        J::Number(n) => n.to_string(),
        J::Bool(_) | J::Null | J::Array(_) | J::Object(_) => {
            return Err("expected a value or a formula".into());
        }
    };
    if s.is_empty() || s.contains(['\n', '\r', '#', '"']) {
        return Err(format!("'{s}' is not a one-line value"));
    }
    match kind {
        Arg::Word(ok) => ok
            .iter()
            .find(|w| w.eq_ignore_ascii_case(&s))
            .map(|w| w.to_string())
            .ok_or_else(|| format!("'{s}' is not one of {}", ok.join(", "))),
        Arg::Name if !ident(&s) => Err(format!("'{s}' must be a word (letters, digits, _)")),
        Arg::Len => match (bare_number(&s), unit) {
            (Some(x), _) if x == 0.0 => Ok("0".into()),
            (Some(_), Some(u)) => Ok(format!("{s}{u}")),
            (Some(_), None) => {
                Err(format!("{s} has no unit; write \"{s}mm\" or declare \"unit\": \"mm\" for the family"))
            }
            _ => Ok(s),
        },
        Arg::Angle => Ok(match bare_number(&s) {
            Some(x) if x != 0.0 => format!("{s}deg"),
            _ => s,
        }),
        Arg::Count | Arg::Name => Ok(s),
    }
}

/// A default with `{arg}` replaced by the argument's value.
fn fill(d: &str, args: &[(&'static str, String)]) -> String {
    let mut s = d.to_string();
    for (n, v) in args {
        s = s.replace(&format!("{{{n}}}"), &par(v));
    }
    s
}

struct Ctx {
    name: String,
    at: [String; 3],
    /// World index of `s` and whether it runs negative.
    axis: (usize, bool),
    args: Vec<(&'static str, String)>,
    extra: Map<String, J>,
    forms: Vec<J>,
    connectors: Vec<J>,
}

#[derive(Clone, Copy, PartialEq)]
enum L {
    U,
    V,
    S,
}

const DIRS: [&str; 3] = ["x", "y", "z"];

/// Profile coordinates of an extrusion along world axis `k`: (x, y) for z, (y, z) for x, (x, z) for y.
fn plane(k: usize) -> (usize, usize) {
    match k {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

fn is_zero(s: &str) -> bool {
    let t = s.trim();
    let t = t.strip_suffix("mm").or_else(|| t.strip_suffix('m')).unwrap_or(t);
    crate::parse_invariant(t).is_some_and(|x| x == 0.0)
}

fn atom(s: &str) -> bool {
    let t = s.trim();
    (!t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))) || {
        // already one bracket group
        t.starts_with('(') && t.ends_with(')') && {
            let mut d = 0;
            t.char_indices().all(|(i, c)| {
                match c {
                    '(' => d += 1,
                    ')' => d -= 1,
                    _ => {}
                }
                d > 0 || i == t.len() - 1
            })
        }
    }
}

fn par(s: &str) -> String {
    if atom(s) {
        s.trim().to_string()
    } else {
        format!("({})", s.trim())
    }
}

fn add(a: &str, b: &str) -> String {
    match (is_zero(a), is_zero(b)) {
        (_, true) => a.trim().to_string(),
        (true, _) => b.trim().to_string(),
        _ => format!("{} + {}", a.trim(), par(b)),
    }
}

fn sub(a: &str, b: &str) -> String {
    match (is_zero(a), is_zero(b)) {
        (_, true) => a.trim().to_string(),
        (true, _) => format!("-{}", par(b)),
        _ => format!("{} - {}", a.trim(), par(b)),
    }
}

fn half(a: &str) -> String {
    format!("{} / 2", par(a))
}

fn neg(a: &str) -> String {
    if is_zero(a) {
        "0".into()
    } else {
        format!("-{}", par(a))
    }
}

fn times(k: f64, a: &str) -> String {
    format!("{} * {}", fmt_num(k), par(a))
}

fn fmt_num(k: f64) -> String {
    let r = (k * 1e6).round() / 1e6;
    let r = if r == 0.0 { 0.0 } else { r };
    format!("{r}")
}

impl Ctx {
    fn arg(&self, n: &str) -> String {
        self.args.iter().find(|a| a.0 == n).map(|a| a.1.clone()).unwrap_or_default()
    }
    fn has(&self, n: &str) -> bool {
        !self.arg(n).is_empty()
    }
    fn world_axis(&self, l: L) -> usize {
        let (u, v) = plane(self.axis.0);
        match l {
            L::U => u,
            L::V => v,
            L::S => self.axis.0,
        }
    }
    /// World value along the world axis of `l` of local value `x`.
    fn w(&self, l: L, x: &str) -> String {
        let k = self.world_axis(l);
        if l == L::S && self.axis.1 {
            sub(&self.at[k], x)
        } else {
            add(&self.at[k], x)
        }
    }
    fn part_name(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.name)
    }
    fn push(&mut self, suffix: &str, mut f: Map<String, J>, void: bool) {
        f.insert("name".into(), json!(self.part_name(suffix)));
        if void {
            f.insert("void".into(), json!(true));
        } else {
            for k in ["mat", "material"] {
                if let Some(m) = self.extra.get(k) {
                    f.insert(k.into(), m.clone());
                }
            }
        }
        for k in ["detail", "pattern"] {
            if let (Some(v), false) = (self.extra.get(k), f.contains_key(k)) {
                f.insert(k.into(), v.clone());
            }
        }
        self.forms.push(J::Object(f));
    }
    /// Extrusion of a polygon in the local plane (c1, c2) along local axis `e` from `a` to `b`.
    fn prism(&mut self, suffix: &str, c: (L, L), pts: &[[String; 2]], e: L, ab: (&str, &str), void: bool) {
        let we = self.world_axis(e);
        let (pa, _) = plane(we);
        let first = self.world_axis(c.0) == pa;
        let poly: Vec<J> = pts
            .iter()
            .map(|p| {
                let (w1, w2) = (self.w(c.0, &p[0]), self.w(c.1, &p[1]));
                if first {
                    json!([w1, w2])
                } else {
                    json!([w2, w1])
                }
            })
            .collect();
        let mut f = Map::new();
        f.insert("extrude".into(), json!({"poly": poly}));
        f.insert("z".into(), json!([self.w(e, ab.0), self.w(e, ab.1)]));
        if we != 2 {
            f.insert("dir".into(), json!(DIRS[we]));
        }
        self.push(suffix, f, void);
    }
    /// Axis-aligned block between local corners `lo` and `hi` ([u, v, s]).
    fn block(&mut self, suffix: &str, lo: [&str; 3], hi: [&str; 3], void: bool) {
        let we = self.world_axis(L::S);
        let mut f = Map::new();
        f.insert(
            "extrude".into(),
            json!({"rect": [self.w(L::U, lo[0]), self.w(L::V, lo[1]), self.w(L::U, hi[0]), self.w(L::V, hi[1])]}),
        );
        f.insert("z".into(), json!([self.w(L::S, lo[2]), self.w(L::S, hi[2])]));
        if we != 2 {
            f.insert("dir".into(), json!(DIRS[we]));
        }
        self.push(suffix, f, void);
    }
    /// Cylinder of radius `r` along local axis `e`, its base centre at local `c` ([u, v, s]),
    /// running `len` along `e`.
    fn cyl(&mut self, suffix: &str, e: L, c: [&str; 3], r: &str, len: &str, void: bool) {
        let ls = [L::U, L::V, L::S];
        let we = self.world_axis(e);
        let mut world: [String; 3] = Default::default();
        for (k, l) in ls.iter().enumerate() {
            world[self.world_axis(*l)] = self.w(*l, c[k]);
        }
        let ei = ls.iter().position(|l| *l == e).unwrap_or(2);
        let end = self.w(e, &add(c[ei], len));
        let (pa, pb) = plane(we);
        let mut f = Map::new();
        f.insert("extrude".into(), json!({"circle": [world[pa], world[pb], r]}));
        f.insert("z".into(), json!([world[we], end]));
        if we != 2 {
            f.insert("dir".into(), json!(DIRS[we]));
        }
        self.push(suffix, f, void);
    }
    /// `n` copies of a cylinder along s on a circle of radius `rad` about the axis: one form with
    /// a polar pattern on a vertical axis, else one form per copy (then `n` is a whole number).
    fn ring_of(&mut self, suffix: &str, n: &str, rad: &str, body: (&str, &str, &str), void: bool) -> Result<(), String> {
        let (r, s0, len) = body;
        if self.axis.0 == 2 && self.extra.get("pattern").is_none() {
            let (cx, cy) = (self.at[0].clone(), self.at[1].clone());
            self.cyl(suffix, L::S, [rad, "0", s0], r, len, void);
            if let Some(J::Object(f)) = self.forms.last_mut() {
                f.insert("pattern".into(), json!(format!("polar({n}, {cx}, {cy})")));
            }
            return Ok(());
        }
        let k: usize = n
            .trim()
            .parse()
            .ok()
            .filter(|k| (1..=48).contains(k))
            .ok_or("on an x or y axis the count is a whole number from 1 to 48")?;
        for i in 0..k {
            let t = std::f64::consts::TAU * i as f64 / k as f64;
            let (u, v) = (times(t.cos_p(), rad), times(t.sin_p(), rad));
            self.cyl(&format!("{suffix}{}", i + 1), L::S, [&u, &v, s0], r, len, void);
        }
        Ok(())
    }
}

fn pipe_stub(c: &mut Ctx) -> Result<(), String> {
    let (od, len) = (c.arg("od"), c.arg("length"));
    c.cyl("", L::S, ["0", "0", "0"], &half(&od), &len, false);
    if c.has("bore") {
        let b = c.arg("bore");
        c.cyl("Bore", L::S, ["0", "0", "0"], &half(&b), &len, true);
    }
    if c.has("connect") {
        let k = c.axis.0;
        let at: Vec<String> = (0..3)
            .map(|i| if i == k { c.w(L::S, &len) } else { c.at[i].clone() })
            .collect();
        let sign = if c.axis.1 { "-1" } else { "1" };
        let dir: Vec<&str> = (0..3).map(|i| if i == k { sign } else { "0" }).collect();
        let mut j = json!({"name": c.arg("connect"), "kind": c.arg("kind"), "at": at, "dir": dir, "size": c.arg("size")});
        for k in ["side", "system"] {
            if c.has(k) {
                j[k] = json!(c.arg(k));
            }
        }
        c.connectors.push(j);
    }
    Ok(())
}

fn flange(c: &mut Ctx) -> Result<(), String> {
    let (od, t) = (c.arg("od"), c.arg("t"));
    c.cyl("", L::S, ["0", "0", "0"], &half(&od), &t, false);
    if c.has("bore") {
        let b = c.arg("bore");
        c.cyl("Bore", L::S, ["0", "0", "0"], &half(&b), &t, true);
    }
    if c.has("pcd") {
        let (n, pcd, hole) = (c.arg("bolts"), c.arg("pcd"), c.arg("hole"));
        c.ring_of("Hole", &n, &half(&pcd), (&half(&hole), "0", &t), true)?;
    }
    Ok(())
}

fn bolt_circle(c: &mut Ctx) -> Result<(), String> {
    let (d, len, pcd, n) = (c.arg("d"), c.arg("length"), c.arg("pcd"), c.arg("n"));
    c.ring_of("Stud", &n, &half(&pcd), (&half(&d), "0", &len), false)?;
    if c.has("head") {
        let h = c.arg("head");
        // a head as tall as 0.7 d, the usual hexagon head height
        c.ring_of("Head", &n, &half(&pcd), (&half(&h), &len, &times(0.7, &d)), false)?;
    }
    Ok(())
}

fn handle(c: &mut Ctx) -> Result<(), String> {
    let (span, so, d) = (c.arg("span"), c.arg("standoff"), c.arg("d"));
    let post = sub(&so, &half(&d));
    let (l, r) = (neg(&half(&span)), half(&span));
    c.cyl("PostA", L::S, [&l, "0", "0"], &half(&d), &post, false);
    c.cyl("PostB", L::S, [&r, "0", "0"], &half(&d), &post, false);
    let from = sub(&l, &half(&d));
    c.cyl("Grip", L::U, [&from, "0", &post], &half(&d), &add(&span, &d), false);
    Ok(())
}

fn hinge(c: &mut Ctx) -> Result<(), String> {
    let (len, leaf, t, d) = (c.arg("length"), c.arg("leaf"), c.arg("t"), c.arg("d"));
    c.cyl("Knuckle", L::S, ["0", "0", "0"], &half(&d), &len, false);
    let (v0, v1) = (neg(&half(&t)), half(&t));
    let nl = neg(&leaf);
    c.block("LeafA", ["0", &v0, "0"], [&leaf, &v1, &len], false);
    c.block("LeafB", [&nl, &v0, "0"], ["0", &v1, &len], false);
    Ok(())
}

fn legs(c: &mut Ctx) -> Result<(), String> {
    if c.axis != (2, false) {
        return Err("legs stand on a z axis".into());
    }
    if c.extra.get("pattern").is_some() {
        return Err("legs make their own pattern; place a second legs part instead".into());
    }
    let (sx, sy, h, sz) = (c.arg("span_x"), c.arg("span_y"), c.arg("height"), c.arg("size"));
    let (x0, y0) = (neg(&half(&sx)), neg(&half(&sy)));
    if c.arg("shape") == "round" {
        c.cyl("", L::S, [&x0, &y0, "0"], &half(&sz), &h, false);
    } else {
        let hs = half(&sz);
        let (a, b) = (sub(&x0, &hs), sub(&y0, &hs));
        let (a2, b2) = (add(&x0, &hs), add(&y0, &hs));
        c.block("", [&a, &b, "0"], [&a2, &b2, &h], false);
    }
    if let Some(J::Object(f)) = c.forms.last_mut() {
        f.insert("pattern".into(), json!(format!("grid(2, 2, {sx}, {sy})")));
    }
    Ok(())
}

fn drawer(c: &mut Ctx) -> Result<(), String> {
    let (w, d, h, t, ft) = (c.arg("width"), c.arg("depth"), c.arg("height"), c.arg("t"), c.arg("front"));
    let (l, r) = (neg(&half(&w)), half(&w));
    let (li, ri) = (add(&l, &t), sub(&r, &t));
    let back = sub(&d, &t);
    let nft = neg(&ft);
    c.block("Front", [&l, &nft, "0"], [&r, "0", &h], false);
    c.block("SideA", [&l, "0", "0"], [&li, &d, &h], false);
    c.block("SideB", [&ri, "0", "0"], [&r, &d, &h], false);
    c.block("Back", [&li, &back, "0"], [&ri, &d, &h], false);
    c.block("Bottom", [&li, "0", "0"], [&ri, &back, &t], false);
    Ok(())
}

fn profile(c: &mut Ctx) -> Result<(), String> {
    let (h, b, tw, tf, len) = (c.arg("h"), c.arg("b"), c.arg("tw"), c.arg("tf"), c.arg("length"));
    let (hb, hh, htw) = (half(&b), half(&h), half(&tw));
    let (nb, nh, ntw) = (neg(&hb), neg(&hh), neg(&htw));
    let (lo_f, hi_f) = (add(&nh, &tf), sub(&hh, &tf));
    let p = |u: &str, v: &str| [u.to_string(), v.to_string()];
    let sec = c.arg("section");
    let pts: Vec<[String; 2]> = match sec.as_str() {
        "I" | "H" => vec![
            p(&nb, &nh),
            p(&hb, &nh),
            p(&hb, &lo_f),
            p(&htw, &lo_f),
            p(&htw, &hi_f),
            p(&hb, &hi_f),
            p(&hb, &hh),
            p(&nb, &hh),
            p(&nb, &hi_f),
            p(&ntw, &hi_f),
            p(&ntw, &lo_f),
            p(&nb, &lo_f),
        ],
        "C" | "U" => {
            let web = add(&nb, &tw);
            vec![p(&nb, &nh), p(&hb, &nh), p(&hb, &lo_f), p(&web, &lo_f), p(&web, &hi_f), p(&hb, &hi_f), p(&hb, &hh), p(&nb, &hh)]
        }
        "L" => {
            let (u1, v1) = (add(&nb, &tw), add(&nh, &tw));
            vec![p(&nb, &nh), p(&hb, &nh), p(&hb, &v1), p(&u1, &v1), p(&u1, &hh), p(&nb, &hh)]
        }
        "T" => vec![
            p(&nb, &hh),
            p(&nb, &hi_f),
            p(&ntw, &hi_f),
            p(&ntw, &nh),
            p(&htw, &nh),
            p(&htw, &hi_f),
            p(&hb, &hi_f),
            p(&hb, &hh),
        ],
        "RHS" | "SHS" => {
            let (ui, vi) = (add(&nb, &tw), add(&nh, &tw));
            let (uo, vo) = (sub(&hb, &tw), sub(&hh, &tw));
            c.block("WallA", [&nb, &nh, "0"], [&hb, &vi, &len], false);
            c.block("WallB", [&nb, &vo, "0"], [&hb, &hh, &len], false);
            c.block("WallC", [&nb, &vi, "0"], [&ui, &vo, &len], false);
            c.block("WallD", [&uo, &vi, "0"], [&hb, &vo, &len], false);
            return Ok(());
        }
        "CHS" => {
            c.cyl("", L::S, ["0", "0", "0"], &hh, &len, false);
            c.cyl("Bore", L::S, ["0", "0", "0"], &sub(&hh, &tw), &len, true);
            return Ok(());
        }
        "round" => {
            c.cyl("", L::S, ["0", "0", "0"], &hh, &len, false);
            return Ok(());
        }
        _ => {
            c.block("", [&nb, &nh, "0"], [&hb, &hh, &len], false);
            return Ok(());
        }
    };
    c.prism("", (L::U, L::V), &pts, L::S, ("0", &len), false);
    Ok(())
}

/// Quarter-circle steps of a rounded corner.
const ARC: [f64; 5] = [0.0, 22.5, 45.0, 67.5, 90.0];

fn box_part(c: &mut Ctx) -> Result<(), String> {
    let (w, d, h) = (c.arg("w"), c.arg("d"), c.arg("h"));
    let (hw, hd) = (half(&w), half(&d));
    let (nw, nd) = (neg(&hw), neg(&hd));
    match (c.has("fillet"), c.has("chamfer")) {
        (true, true) => return Err("give fillet or chamfer, not both".into()),
        (false, false) => c.block("", [&nw, &nd, "0"], [&hw, &hd, &h], false),
        (false, true) => {
            let k = c.arg("chamfer");
            let p = |u: String, v: String| [u, v];
            let pts = vec![
                p(add(&nw, &k), nd.clone()),
                p(sub(&hw, &k), nd.clone()),
                p(hw.clone(), add(&nd, &k)),
                p(hw.clone(), sub(&hd, &k)),
                p(sub(&hw, &k), hd.clone()),
                p(add(&nw, &k), hd.clone()),
                p(nw.clone(), sub(&hd, &k)),
                p(nw.clone(), add(&nd, &k)),
            ];
            c.prism("", (L::U, L::V), &pts, L::S, ("0", &h), false);
        }
        (true, false) => {
            let r = c.arg("fillet");
            // corner centres counter-clockwise from the +u +v corner, with the start angle of each arc
            let corners = [
                (sub(&hw, &r), sub(&hd, &r), 0.0),
                (add(&nw, &r), sub(&hd, &r), 90.0),
                (add(&nw, &r), add(&nd, &r), 180.0),
                (sub(&hw, &r), add(&nd, &r), 270.0),
            ];
            let mut pts = vec![];
            for (cu, cv, a0) in corners {
                for a in ARC {
                    let t = (a0 + a).to_radians();
                    pts.push([add(&cu, &times(t.cos_p(), &r)), add(&cv, &times(t.sin_p(), &r))]);
                }
            }
            c.prism("", (L::U, L::V), &pts, L::S, ("0", &h), false);
        }
    }
    Ok(())
}

fn rib(c: &mut Ctx) -> Result<(), String> {
    let (a, b, t) = (c.arg("a"), c.arg("b"), c.arg("t"));
    let pts = vec![["0".to_string(), "0".to_string()], [a.clone(), "0".into()], ["0".into(), b.clone()]];
    let (v0, v1) = (neg(&half(&t)), half(&t));
    c.prism("", (L::U, L::S), &pts, L::V, (&v0, &v1), false);
    Ok(())
}

fn frame(c: &mut Ctx) -> Result<(), String> {
    let (w, h, m, d) = (c.arg("w"), c.arg("h"), c.arg("m"), c.arg("depth"));
    let (l, r) = (neg(&half(&w)), half(&w));
    let (v0, v1) = (neg(&half(&d)), half(&d));
    let (li, ri, top) = (add(&l, &m), sub(&r, &m), sub(&h, &m));
    c.block("Bottom", [&l, &v0, "0"], [&r, &v1, &m], false);
    c.block("Top", [&l, &v0, &top], [&r, &v1, &h], false);
    c.block("Left", [&l, &v0, &m], [&li, &v1, &top], false);
    c.block("Right", [&ri, &v0, &m], [&r, &v1, &top], false);
    Ok(())
}

fn hole(c: &mut Ctx) -> Result<(), String> {
    let (d, depth) = (c.arg("d"), c.arg("depth"));
    c.cyl("", L::S, ["0", "0", "0"], &half(&d), &depth, true);
    Ok(())
}

#[cfg(test)]
#[path = "family_parts_tests.rs"]
mod tests;
