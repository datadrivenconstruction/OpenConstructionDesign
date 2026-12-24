// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Families defined by a program as structured JSON (`FamilyOp::Define`): JSON is read into the
//! typed `FamilyDef`, validated and flex-checked by `geom::component::define`, then stored as a
//! draft family (its text carries `status draft`) until a person promotes it.
//!
//! ```json
//! {"name": "AiTable", "category": "furniture", "host": "none",
//!  "params": [{"name": "Width", "type": "length", "scope": "type", "unit": "mm",
//!              "default": 1600, "min": 400, "max": 3000},
//!             {"name": "Pitch", "type": "length", "formula": "Width / (Legs - 2)"}],
//!  "refs": [{"name": "Mid", "axis": "x", "at": "0"}, {"name": "Left", "axis": "x", "free": "-500mm"}],
//!  "constraints": [{"eq": ["Left", "Mid", "Right"]}, {"dim": "Width", "a": "Left", "b": "Right"}],
//!  "forms": [{"name": "Board", "extrude": {"rect": ["Left", "Front", "Right", "Back"]},
//!             "z": ["Height - Top", "Height"], "mat": "Finish",
//!             "detail": ["medium", "fine"]}],
//!  "types": [{"name": "1600x800", "values": {"Width": 1600}}],
//!  "tests": [{"Width": 900}]}
//! ```
//! Other forms: `{"revolve": profile, "axis": [x, y], "angle": a, "dir": "x"}`, `{"sweep": profile,
//! "path": [[x, y, z], ...]}`, `{"blend": [profile, profile], "z": [a, b]}`; profiles are
//! `{"rect": [x0, y0, x1, y1]}`, `{"circle": [cx, cy, r]}`, `{"poly": [[x, y], ...]}`.
//! A form may also carry `"views": ["plan", "3d", "elev"]`, `"visible": "Open and DN > 20mm"`,
//! `"turn": ["Angle", "0", "0"]` (in plan about (x, y)) and `"material": "Brass"` (a name).
//! MEP families add `"connectors": [{"name": "In", "kind": "pipe", "side": "inlet",
//! "at": [x, y, z], "dir": [dx, dy, dz], "size": "DN"}]` and `"ifc": "IfcPipeFitting JUNCTION"`.
//! `"lookup": [{"key": "DN", "params": ["D", "K"], "rows": {"50": [165, 125], "80": [200, 160]}}]`
//! makes D and K formulas of DN: the row of the first size >= DN, the last row above the table.
//! `"tables": [{"name": "Sizes", "key": ["DN"], "csv": "DN (mm),D (mm)\n50,165"}]` keeps a catalogue of
//! any length as data, read by `"formula": "lookup(Sizes, D, DN)"` (see `family_tables`).
//! More shapes: `{"loft": [profile, ...], "z": [h, ...]}` (exact surface with `"smooth": 1..3`,
//! `"path": [[x, y, z] per outline]` instead of z, `"follow": true` turns them square to it; a revolve `"axis": [x, y, z, dx, dy, dz]`;
//! both `"thick": t, "side": "out|in|both", "cap": "first|last|both", "open": true` sheets); profiles `ring` [cx, cy, r_out,
//! r_in] and `frame` [x0, y0, x1, y1, wall] (hollow), `rrect`, `ellipse`, `superellipse`, `egg`; `"round"` and `"shell"` on extrude and loft; `"edges"` {round|chamfer, on: [rules]}; `"bend": r` rounds the
//! corners of a sweep path; a sweep also takes `"curve": "arc"|"spline"`, `"bulge"`, `"coil"`,
//! `"twist"`, `"up"`, `"scale"`, `"closed"` and a list of outlines; `{"sweep": profile, "helix": pitch,
//! "z": [a, b]}` turns an outline (r, h) about an axis, with `"core"`, `"starts"`, `"left"`, `"taper"`,
//! `"runout": [a, b]`, `"clear"`; `"turn": [a, c1, c2, "x"]` and `polar(n, c1, c2, 360deg, x)` turn
//! about a pipe axis. `"symbols": [{"name": "Swing", "arc": [cx, cy, r, a0, a1],
//! "visible": "Leaves == 2"}]` draws plan lines.
//! Nesting: `"families": [<family JSON>]` are nested definitions (same grammar, recursive);
//! `"nests": [{"name": "LegA", "family": "Leg", "type": "Round", "at": [x, y, z], "rot": a,
//! "set": {"H": "Height - Top"}}]` places one, or `"of": "LegKind"` takes the type a parameter
//! `{"name": "LegKind", "type": "familytype", "default": "Leg:Round"}` holds; a text set value
//! is quoted inside the string (`"\"Oak\""`).
//! `"pattern": "each(i, N) turn(i * Step, 0, 0) move(0, 0, i * Rise)"` places and repeats a form, symbol
//! or nest (`ddc_geom::component::repeat`); `"groups": [{"name": "Leaf", "parts": ["Panel", "Handle"],
//! "pattern": "turn(Open, Hinge, 0) mirror(x, 0)"}]` does it to several at once.
//! For a workshop, sides being `<nest>.<reference>`: `"mates": [{"flush" | "axis": [a, b]} |
//! {"distance" | "angle": [a, b], "by": "5mm"}]`, `"tolerances": [{"of", "upper", "lower", "fit"}]`
//! (no `of`: the general one; no `lower`: plus and minus), `"stacks": [{"name", "chain": ["A", "-B"]}]`,
//! `"surfaces": [{"at", "text"}]`, `"datums": [{"name": "A", "at"}]`,
//! `"frames": [{"at", "kind": "flatness", "value": "0.05mm", "datum": ["A"]}]`.

use ddc_geom::component::define::{
    self, ConnDef, ConsDef, FamilyDef, FormDef, FormShape, GroupDef, Lit, NestDef, NestOf, ParamDef,
    ProfileDef, RefAt, RefDef, Rejection, SweepRow, SymDef, TypeDef,
};
use ddc_geom::component::{Axis, Category, Family, Hosting, Kind};

use crate::family_compose::{factor, qty};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value as J};

use crate::{Error, Model};

fn rej(path: &str, msg: impl Into<String>) -> Rejection {
    Rejection {
        path: path.into(),
        code: "schema",
        msg: msg.into(),
        test: None,
    }
}

fn obj<'a>(v: &'a J, path: &str) -> Result<&'a Map<String, J>, Rejection> {
    v.as_object().ok_or_else(|| rej(path, "expected an object"))
}

fn arr<'a>(v: Option<&'a J>, path: &str) -> Result<&'a [J], Rejection> {
    match v {
        None | Some(J::Null) => Ok(&[]),
        Some(J::Array(a)) => Ok(a),
        Some(_) => Err(rej(path, "expected an array")),
    }
}

fn text(v: Option<&J>, path: &str) -> Result<String, Rejection> {
    v.and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| rej(path, "expected a string"))
}

fn opt_text(v: Option<&J>, path: &str) -> Result<Option<String>, Rejection> {
    match v {
        None | Some(J::Null) => Ok(None),
        Some(_) => text(v, path).map(Some),
    }
}

fn flag(v: Option<&J>, path: &str) -> Result<bool, Rejection> {
    match v {
        None | Some(J::Null) => Ok(false),
        Some(J::Bool(b)) => Ok(*b),
        Some(_) => Err(rej(path, "expected true or false")),
    }
}

/// Expression: a string, or a number taken as written.
fn expr(v: Option<&J>, path: &str) -> Result<String, Rejection> {
    match v {
        Some(J::String(s)) => Ok(s.clone()),
        Some(J::Number(n)) => Ok(n.to_string()),
        _ => Err(rej(path, "expected an expression (string or number)")),
    }
}

fn exprs<const N: usize>(v: Option<&J>, path: &str) -> Result<[String; N], Rejection> {
    let a = arr(v, path)?;
    if a.len() != N {
        return Err(rej(path, format!("expected {N} values")));
    }
    let mut out: [String; N] = std::array::from_fn(|_| String::new());
    for (k, x) in a.iter().enumerate() {
        out[k] = expr(Some(x), &format!("{path}/{k}"))?;
    }
    Ok(out)
}

fn points<const N: usize>(v: Option<&J>, path: &str) -> Result<Vec<[String; N]>, Rejection> {
    arr(v, path)?
        .iter()
        .enumerate()
        .map(|(k, p)| exprs::<N>(Some(p), &format!("{path}/{k}")))
        .collect()
}

/// Points with arcs and curves between them, as the text of `outline`: `[x, y]`,
/// `{"arc": [angle, cx, cy]}`, `{"via": [mx, my, x, y]}`, `{"smooth": [[x, y], ...]}`,
/// `{"corner": [x, y, r]}`, `{"each": ["i", "N", [x, y], ...]}`; three values a point in a path.
fn line<const N: usize>(v: Option<&J>, path: &str) -> Result<Vec<String>, Rejection> {
    let mut out = vec![];
    for (k, q) in arr(v, path)?.iter().enumerate() {
        let path = format!("{path}/{k}");
        let Some(o) = q.as_object() else {
            out.extend(exprs::<N>(Some(q), &path)?);
            continue;
        };
        let Some((w, a)) = o.iter().next().filter(|(w, _)| o.len() == 1 && matches!(w.as_str(), "arc" | "via" | "smooth" | "corner" | "each")) else {
            return Err(rej(&path, "between points stand {\"arc\": [angle, c1, c2]}, {\"via\": [mx, my, x, y]}, {\"smooth\": [[x, y], ...]}, {\"corner\": [x, y, r]} or {\"each\": [\"i\", \"N\", [x, y], ...]}"));
        };
        let path = format!("{path}/{w}");
        let a = arr(Some(a), &path)?;
        let args = match w.as_str() {
            "each" if a.len() >= 3 => {
                let mut v = vec![text(a.first(), &format!("{path}/0"))?, expr(a.get(1), &format!("{path}/1"))?];
                v.extend(line::<N>(Some(&J::Array(a[2..].to_vec())), &path)?);
                v
            }
            "each" => return Err(rej(&path, "each is [\"i\", \"N\", [x, y], ...]: the points repeated for i = 0 to N - 1")),
            // a flat list or a list of points
            _ => a
                .iter()
                .enumerate()
                .map(|(i, x)| match x {
                    J::Array(_) => exprs::<N>(Some(x), &format!("{path}/{i}")).map(|p| p.to_vec()),
                    x => Ok(vec![expr(Some(x), &format!("{path}/{i}"))?]),
                })
                .collect::<Result<Vec<_>, Rejection>>()?
                .concat(),
        };
        out.push(format!("{w}({})", args.iter().map(|s| s.trim()).collect::<Vec<_>>().join(", ")));
    }
    Ok(out)
}

fn opt_num(v: Option<&J>, path: &str) -> Result<Option<f64>, Rejection> {
    match v {
        None | Some(J::Null) => Ok(None),
        Some(J::Number(n)) => Ok(n.as_f64()),
        Some(_) => Err(rej(path, "expected a number")),
    }
}

fn lit(v: &J, path: &str) -> Result<Lit, Rejection> {
    match v {
        J::Number(n) => n
            .as_f64()
            .map(Lit::Num)
            .ok_or_else(|| rej(path, "number out of range")),
        J::Bool(b) => Ok(Lit::Num(if *b { 1.0 } else { 0.0 })),
        J::String(s) => Ok(Lit::Text(s.clone())),
        _ => Err(rej(path, "expected a number, boolean or string")),
    }
}

fn values(v: Option<&J>, path: &str) -> Result<Vec<(String, Lit)>, Rejection> {
    let Some(v) = v else { return Ok(vec![]) };
    obj(v, path)?
        .iter()
        .map(|(k, x)| Ok((k.clone(), lit(x, &format!("{path}/{k}"))?)))
        .collect()
}

fn axis(v: Option<&J>, path: &str, default: Option<Axis>) -> Result<Axis, Rejection> {
    match (v.and_then(|v| v.as_str()), default) {
        (Some("x"), _) => Ok(Axis::X),
        (Some("y"), _) => Ok(Axis::Y),
        (Some("z"), _) => Ok(Axis::Z),
        (None, Some(d)) if v.is_none() => Ok(d),
        _ => Err(rej(path, "axis must be x, y or z")),
    }
}

fn profile(v: &J, path: &str) -> Result<ProfileDef, Rejection> {
    let o = obj(v, path)?;
    if let Some(r) = o.get("rect") {
        return Ok(ProfileDef::Rect(exprs::<4>(Some(r), &format!("{path}/rect"))?));
    }
    if let Some(c) = o.get("circle") {
        return Ok(ProfileDef::Circle(exprs::<3>(Some(c), &format!("{path}/circle"))?));
    }
    if let Some(p) = o.get("poly") {
        let path = format!("{path}/poly");
        let plain = arr(Some(p), &path)?.iter().all(|q| q.is_array());
        return Ok(match plain {
            true => ProfileDef::Poly(points::<2>(Some(p), &path)?),
            false => ProfileDef::Line(line::<2>(Some(p), &path)?),
        });
    }
    if let Some(t) = o.get("letters") {
        let p = format!("{path}/letters");
        let a = arr(Some(t), &p)?;
        if !matches!(a.len(), 4 | 5) {
            return Err(rej(&p, "letters is [\"text {Param}\", cx, cy, height] or with the most width it may take as the 5th value"));
        }
        let say = match &a[0] {
            J::Number(n) => n.to_string(),
            x => text(Some(x), &format!("{p}/0"))?,
        };
        let v = a.iter().enumerate().skip(1).map(|(k, x)| expr(Some(x), &format!("{p}/{k}"))).collect::<Result<_, _>>()?;
        return Ok(ProfileDef::Letters(say, v));
    }
    for (name, n) in define::CURVES {
        if let Some(c) = o.get(name) {
            let p = format!("{path}/{name}");
            let a = arr(Some(c), &p).map_err(|mut e| {
                e.msg = format!("{}: the values of {}", e.msg, ddc_geom::component::signature(name).unwrap_or(name));
                e
            })?;
            if a.len() != n {
                let how = ddc_geom::component::signature(name).unwrap_or(name);
                return Err(rej(&p, format!("{name} takes {n} values, got {}; write {how}", a.len())));
            }
            let v = a.iter().enumerate().map(|(k, x)| expr(Some(x), &format!("{p}/{k}"))).collect::<Result<_, _>>()?;
            return Ok(ProfileDef::Curve(name.to_string(), v));
        }
    }
    Err(rej(path, "profile must be rect, circle, poly, ngon, ring, frame, rrect, ellipse, superellipse, egg or letters"))
}

fn param(v: &J, path: &str) -> Result<ParamDef, Rejection> {
    let o = obj(v, path)?;
    let kind = text(o.get("type"), &format!("{path}/type"))?;
    let kind = Kind::parse(&kind).ok_or_else(|| rej(&format!("{path}/type"), format!("unknown type {kind}")))?;
    let instance = match o.get("scope").and_then(|s| s.as_str()) {
        None | Some("type") => false,
        Some("instance") => true,
        Some(_) => return Err(rej(&format!("{path}/scope"), "scope must be type or instance")),
    };
    let default = match o.get("default") {
        None | Some(J::Null) => None,
        Some(d) => Some(lit(d, &format!("{path}/default"))?),
    };
    Ok(ParamDef {
        name: text(o.get("name"), &format!("{path}/name"))?,
        kind,
        instance,
        unit: opt_text(o.get("unit"), &format!("{path}/unit"))?,
        default,
        formula: opt_text(o.get("formula"), &format!("{path}/formula"))?,
        min: opt_num(o.get("min"), &format!("{path}/min"))?,
        max: opt_num(o.get("max"), &format!("{path}/max"))?,
    })
}

fn reference(v: &J, path: &str) -> Result<RefDef, Rejection> {
    let o = obj(v, path)?;
    let at = match (o.get("at"), o.get("free")) {
        (Some(a), None) => RefAt::Formula(expr(Some(a), &format!("{path}/at"))?),
        (None, Some(g)) => RefAt::Free(expr(Some(g), &format!("{path}/free"))?),
        _ => return Err(rej(path, "a plane needs exactly one of at or free")),
    };
    Ok(RefDef {
        name: text(o.get("name"), &format!("{path}/name"))?,
        axis: axis(o.get("axis"), &format!("{path}/axis"), None)?,
        at,
    })
}

fn constraint(v: &J, path: &str) -> Result<ConsDef, Rejection> {
    let o = obj(v, path)?;
    let ab = || -> Result<(String, String), Rejection> {
        Ok((text(o.get("a"), &format!("{path}/a"))?, text(o.get("b"), &format!("{path}/b"))?))
    };
    let names = |k: &str| -> Result<Vec<String>, Rejection> {
        arr(o.get(k), &format!("{path}/{k}"))?
            .iter()
            .enumerate()
            .map(|(i, x)| text(Some(x), &format!("{path}/{k}/{i}")))
            .collect()
    };
    if let Some(d) = o.get("dim") {
        let (a, b) = ab()?;
        return Ok(ConsDef::Dim { value: expr(Some(d), &format!("{path}/dim"))?, a, b });
    }
    if let Some(d) = o.get("angle") {
        let (a, b) = ab()?;
        return Ok(ConsDef::Angle { value: expr(Some(d), &format!("{path}/angle"))?, a, b });
    }
    if o.contains_key("eq") {
        return Ok(ConsDef::Eq(names("eq")?));
    }
    if o.contains_key("align") {
        let n = names("align")?;
        if let [a, b] = n.as_slice() {
            return Ok(ConsDef::Align(a.clone(), b.clone()));
        }
        return Err(rej(&format!("{path}/align"), "align needs 2 planes"));
    }
    Err(rej(path, "constraint must be dim, angle, eq or align"))
}

/// Levels of detail of a part: a name or a list of names; absent means all levels.
fn detail(v: Option<&J>, path: &str) -> Result<Vec<String>, Rejection> {
    let names: Vec<String> = match v {
        None | Some(J::Null) => return Ok(vec![]),
        Some(J::String(s)) => vec![s.clone()],
        Some(J::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, x)| text(Some(x), &format!("{path}/{i}")))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(rej(path, "detail is a level or a list of levels")),
    };
    let mut out: Vec<String> = vec![];
    for n in names {
        let n = n.trim().to_lowercase();
        if !matches!(n.as_str(), "coarse" | "medium" | "fine") {
            return Err(rej(path, format!("unknown level of detail '{n}': use coarse, medium or fine")));
        }
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

/// Keys a form reads; any other key would be dropped without a word.
const FORM_KEYS: [&str; 49] = [
    "name", "extrude", "revolve", "sweep", "blend", "loft", "z", "dir", "axis", "angle", "path", "at", "scale", "twist",
    "upright", "void", "cuts", "inside", "mat", "material", "pattern", "detail", "views", "visible", "turn", "round",
    "bend", "chamfer", "shell", "color", "edges", "curve", "bulge", "coil", "up", "closed", "smooth", "follow", "thick", "side",
    "cap", "open", "helix", "core", "starts", "left", "taper", "runout", "clear",
];

/// Keys only some shapes read, and those shapes: on another one they would change nothing.
const SHAPE_KEYS: [(&[&str], &[&str]); 4] = [
    (&["curve", "bulge", "coil", "up", "closed"], &["sweep"]),
    (&["helix", "core", "starts", "left", "taper", "runout", "clear"], &["sweep"]),
    (&["smooth", "follow"], &["loft"]),
    (&["thick", "side", "cap", "open"], &["loft", "revolve"]),
];

/// What a form key a program may guess is written as here.
fn form_key_hint(k: &str) -> String {
    let low = k.to_lowercase();
    let hint = match low.as_str() {
        "fillet" | "fillets" | "radius" | "rounded" => "edges are rounded by \"round\": [r] (both ends of an extrude or loft), \"edges\": {\"round\": r, \"on\": [\"top\"]} (chosen edges) or \"bend\": r (sweep path corners)",
        "bevel" => "edges are cut by \"chamfer\": c (extrude)",
        "hollow" | "thickness" | "wall" => "a hollow body is \"shell\": [wall] or [wall, floor] (extrude, loft); a sheet is \"thick\": t (loft, revolve)",
        "hole" | "holes" | "cut" | "subtract" => "a hole is its own form with \"void\": true and \"cuts\": [\"Part\"]",
        "array" | "grid" | "polar" | "mirror" | "repeat" | "copies" | "count" | "along" | "each" | "move" => {
            "copies are one line in \"pattern\": \"array(n, dx, dy, dz)\", \"grid(nx, ny, dx, dy)\", \"polar(n, cx, cy)\", \"mirror(x, 0)\""
        }
        "rotate" | "rotation" | "rot" => "a turn is \"turn\": [angle, c1, c2] or [angle, c1, c2, \"x\"]",
        "spiral" | "rise" | "pitch" | "turns" | "thread" | "hand" => {
            "a spring is a sweep with \"coil\": [radius, pitch, turns]; a helix (thread, flight) is a sweep with \"helix\": pitch and \"z\": [from, to] in place of a path, its outline (r, h); \"core\": r for a thread, \"left\": true for the other hand"
        }
        "range" | "height" | "from" | "to" => "the extent along dir is \"z\": [from, to]",
        "material_name" | "finish" => "a material is \"mat\": \"<material parameter>\" or \"material\": \"<name>\"",
        _ => "",
    };
    let near = FORM_KEYS.iter().min_by_key(|w| strsim_lev(&low, w)).filter(|w| strsim_lev(&low, w) <= 2);
    match (hint, near) {
        ("", Some(w)) => format!("unknown key '{k}' in a form: did you mean '{w}'? Keys: {}", FORM_KEYS.join(", ")),
        ("", None) => format!("unknown key '{k}' in a form; keys: {}", FORM_KEYS.join(", ")),
        (h, _) => format!("unknown key '{k}' in a form: {h}"),
    }
}

fn strsim_lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != b[j])).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Keys of a helical sweep; `None` when the form names none of them.
fn helix(o: &Map<String, J>, path: &str) -> Result<Option<define::HelixDef>, Rejection> {
    let p = |k: &str| format!("{path}/{k}");
    let has = |k: &&str| o.get(*k).is_some_and(|v| !v.is_null());
    if !has(&"helix") {
        return match ["core", "starts", "left", "taper", "runout", "clear"].iter().find(|k| has(k)) {
            Some(k) => Err(rej(&p(k), format!("\"{k}\" belongs to a helix: add \"helix\": pitch and \"z\": [from, to]"))),
            None => Ok(None),
        };
    }
    if let Some(k) = ["path", "at", "scale", "twist", "upright", "bend", "round"].iter().find(|k| has(k)) {
        return Err(rej(&p(k), "a helix turns one outline about its axis: no path, at, scale, twist, upright or bend"));
    }
    if o["sweep"].as_array().is_some_and(|a| a.len() > 1) {
        return Err(rej(&p("sweep"), "a helix takes one outline"));
    }
    if !has(&"z") {
        return Err(rej(&p("z"), "a helix needs its length along the axis: \"z\": [from, to]; N turns are [0, \"N * pitch\"]"));
    }
    let one = |k: &str| if has(&k) { expr(o.get(k), &p(k)).map(Some) } else { Ok(None) };
    Ok(Some(define::HelixDef {
        pitch: expr(o.get("helix"), &p("helix"))?,
        z: exprs::<2>(o.get("z"), &p("z"))?,
        core: one("core")?,
        starts: one("starts")?,
        left: match o.get("left") {
            None | Some(J::Null) => false,
            Some(J::Bool(b)) => *b,
            _ => return Err(rej(&p("left"), "left is true or false")),
        },
        taper: one("taper")?,
        runout: match o.get("runout") {
            Some(J::Array(_)) => exprs::<2>(o.get("runout"), &p("runout"))?.to_vec(),
            _ => one("runout")?.into_iter().collect(),
        },
        clear: one("clear")?,
        dir: axis(o.get("dir"), &p("dir"), Some(Axis::Z))?,
        axis: if has(&"axis") { exprs::<2>(o.get("axis"), &p("axis"))? } else { ["0".into(), "0".into()] },
    }))
}

fn form(v: &J, path: &str) -> Result<FormDef, Rejection> {
    let o = obj(v, path)?;
    let p = |k: &str| format!("{path}/{k}");
    // notes a program leaves for itself are no geometry and pass
    let note = |k: &str| k.starts_with('_') || matches!(k, "note" | "notes" | "comment" | "description" | "label");
    if let Some(k) = o.keys().find(|k| !note(k) && !FORM_KEYS.contains(&k.as_str())) {
        return Err(rej(&p(k), form_key_hint(k)));
    }
    for (keys, shapes) in SHAPE_KEYS {
        let set = |k: &&&str| o.get(**k).is_some_and(|v| !v.is_null() && *v != J::Bool(false));
        if let Some(k) = keys.iter().find(set).filter(|_| !shapes.iter().any(|s| o.contains_key(*s))) {
            return Err(rej(&p(k), format!("'{k}' is for a {}", shapes.join(" or a "))));
        }
    }
    let z = || -> Result<(String, String), Rejection> {
        let [a, b] = exprs::<2>(o.get("z"), &p("z"))?;
        Ok((a, b))
    };
    let shape = if let Some(pr) = o.get("extrude") {
        let (from, to) = z()?;
        FormShape::Extrude {
            profile: profile(pr, &p("extrude"))?,
            dir: axis(o.get("dir"), &p("dir"), Some(Axis::Z))?,
            from,
            to,
        }
    } else if let Some(pr) = o.get("revolve") {
        FormShape::Revolve {
            profile: profile(pr, &p("revolve"))?,
            axis: match o.get("axis") {
                None => [String::from("0"), String::from("0")],
                Some(J::Array(a)) if a.len() == 6 => [String::from("0"), String::from("0")],
                a => exprs::<2>(a, &p("axis"))?,
            },
            angle: match o.get("angle") {
                None => "360deg".into(),
                a => expr(a, &p("angle"))?,
            },
            dir: axis(o.get("dir"), &p("dir"), Some(Axis::Z))?,
        }
    } else if let Some(pr) = o.get("sweep") {
        // one outline, or a list of them along the path
        let mut all = match pr {
            J::Array(a) if !a.is_empty() => a
                .iter()
                .enumerate()
                .map(|(k, x)| profile(x, &format!("{}/{k}", p("sweep"))))
                .collect::<Result<Vec<_>, _>>()?,
            pr => vec![profile(pr, &p("sweep"))?],
        };
        let numbers = |k: &str| -> Result<Vec<String>, Rejection> {
            match o.get(k) {
                None | Some(J::Null) => Ok(vec![]),
                Some(J::Array(a)) => a.iter().enumerate().map(|(i, x)| expr(Some(x), &format!("{}/{i}", p(k)))).collect(),
                v => Ok(vec![expr(v, &p(k))?]),
            }
        };
        let list = |k: &str| -> Result<Vec<String>, Rejection> {
            match o.get(k) {
                None | Some(J::Null) => Ok(vec![]),
                v => arr(v, &p(k))?.iter().enumerate().map(|(j, x)| expr(Some(x), &format!("{}/{j}", p(k)))).collect(),
            }
        };
        let coil = list("coil")?;
        if !matches!(coil.len(), 0 | 3 | 6) {
            return Err(rej(&p("coil"), "coil is [radius, pitch, turns] or [radius, pitch, turns, cx, cy, z0]"));
        }
        let more = define::SweepDef {
            curve: opt_text(o.get("curve"), &p("curve"))?,
            bulge: list("bulge")?,
            coil,
            up: match o.get("up") {
                None | Some(J::Null) => None,
                v => Some(exprs::<3>(v, &p("up"))?),
            },
            closed: flag(o.get("closed"), &p("closed"))?,
        };
        let turned = helix(o, path)?;
        if turned.is_some() && (more != define::SweepDef::default() || o.get("edges").is_some_and(|v| !v.is_null())) {
            return Err(rej(&p("helix"), "a helix turns one outline about its axis: no edges, curve, bulge, coil, up or closed"));
        }
        let path = match o.get("path") {
            None | Some(J::Null) if turned.is_some() || !more.coil.is_empty() => vec![],
            v => line::<3>(v, &p("path"))?,
        };
        FormShape::Sweep {
            profile: all.remove(0),
            vary: define::VaryDef {
                more: all,
                at: numbers("at")?,
                scale: numbers("scale")?,
                twist: match o.get("twist") {
                    None | Some(J::Null) => None,
                    v => Some(expr(v, &p("twist"))?),
                },
                upright: o.get("upright").and_then(|v| v.as_bool()).unwrap_or(false),
                helix: turned.map(Box::new),
            },
            path,
            more,
        }
    } else if let Some(pr) = o.get("blend") {
        let a = arr(Some(pr), &p("blend"))?;
        if a.len() != 2 {
            return Err(rej(&p("blend"), "blend needs 2 profiles"));
        }
        let (from, to) = z()?;
        FormShape::Blend {
            bottom: profile(&a[0], &p("blend/0"))?,
            top: profile(&a[1], &p("blend/1"))?,
            from,
            to,
            dir: axis(o.get("dir"), &p("dir"), Some(Axis::Z))?,
        }
    } else if let Some(pr) = o.get("loft") {
        let a = arr(Some(pr), &p("loft"))?;
        let sections = a
            .iter()
            .enumerate()
            .map(|(k, x)| profile(x, &format!("{}/{k}", p("loft"))))
            .collect::<Result<Vec<_>, _>>()?;
        let at = arr(o.get("z"), &p("z"))?
            .iter()
            .enumerate()
            .map(|(k, x)| expr(Some(x), &format!("{}/{k}", p("z"))))
            .collect::<Result<Vec<_>, _>>()?;
        FormShape::Loft { sections, at, dir: axis(o.get("dir"), &p("dir"), Some(Axis::Z))? }
    } else {
        return Err(rej(path, "form must be extrude, revolve, sweep, blend or loft"));
    };
    let turn_axis = match o.get("turn") {
        Some(J::Array(a)) if a.len() == 4 => match a.get(3).and_then(|v| v.as_str()) {
            Some("x") => Axis::X,
            Some("y") => Axis::Y,
            Some("z") => Axis::Z,
            _ => return Err(rej(&p("turn/3"), "the 4th value of turn is its axis: x, y or z")),
        },
        _ => Axis::Z,
    };
    // round: [r] or [first, last]; bend: the corner radius of a sweep path
    let round = match (o.get("round"), o.get("bend")) {
        (Some(_), Some(_)) => return Err(rej(&p("bend"), "give round (extrude, loft) or bend (sweep), not both")),
        (Some(J::Array(a)), None) => {
            a.iter().enumerate().map(|(k, x)| expr(Some(x), &format!("{}/{k}", p("round")))).collect::<Result<_, _>>()?
        }
        (Some(v), None) => vec![expr(Some(v), &p("round"))?],
        // [r, "whole"]: the bend may take a whole end leg of an open path
        (None, Some(J::Array(a))) if a.len() == 2 && a[1] == "whole" => vec![expr(Some(&a[0]), &p("bend"))?, "whole".into()],
        (None, Some(v)) => vec![expr(Some(v), &p("bend"))?],
        (None, None) => vec![],
    };
    let shape_kind = match shape {
        FormShape::Loft { .. } => "loft",
        _ => "",
    };
    Ok(FormDef {
        name: text(o.get("name"), &p("name"))?,
        shape,
        void: o.get("void").and_then(|v| v.as_bool()).unwrap_or(false),
        cuts: match o.get("cuts") {
            None | Some(J::Null) => vec![],
            Some(J::Array(a)) => {
                a.iter().enumerate().map(|(k, x)| text(Some(x), &format!("{}/{k}", p("cuts")))).collect::<Result<_, _>>()?
            }
            v => vec![text(v, &p("cuts"))?],
        },
        inside: opt_text(o.get("inside"), &p("inside"))?,
        material: opt_text(o.get("mat"), &p("mat"))?,
        pattern: pattern(o, path)?,
        detail: detail(o.get("detail"), &p("detail"))?,
        views: words(o.get("views"), &p("views"))?,
        visible: match o.get("visible") {
            None | Some(J::Null) => None,
            v => Some(expr(v, &p("visible"))?),
        },
        turn: match o.get("turn") {
            None | Some(J::Null) => None,
            Some(J::Array(a)) if a.len() == 1 => Some([expr(a.first(), &p("turn/0"))?, "0".into(), "0".into()]),
            Some(J::Array(a)) if a.len() == 4 => {
                Some([expr(a.first(), &p("turn/0"))?, expr(a.get(1), &p("turn/1"))?, expr(a.get(2), &p("turn/2"))?])
            }
            Some(J::Array(_)) => Some(exprs::<3>(o.get("turn"), &p("turn"))?),
            v => Some([expr(v, &p("turn"))?, "0".into(), "0".into()]),
        },
        look: opt_text(o.get("material"), &p("material"))?,
        color: opt_text(o.get("color"), &p("color"))?,
        turn_axis,
        round,
        chamfer: match o.get("chamfer") {
            None | Some(J::Null) => None,
            v => Some(expr(v, &p("chamfer"))?),
        },
        shell: match o.get("shell") {
            None | Some(J::Null) => vec![],
            Some(J::Array(a)) => {
                a.iter().enumerate().map(|(k, x)| expr(Some(x), &format!("{}/{k}", p("shell")))).collect::<Result<_, _>>()?
            }
            v => vec![expr(v, &p("shell"))?],
        },
        edges: edges(o.get("edges"), &p("edges"))?,
        skin: skin(o, &p, matches!(shape_kind, "loft"))?,
    })
}

/// Exact-surface clauses of a loft or revolve: `smooth`, `path` (loft guide, one point per
/// outline), `axis` of 6, `thick`, `side`, `cap`, `open`.
fn skin(o: &Map<String, J>, p: &dyn Fn(&str) -> String, loft: bool) -> Result<define::SkinDef, Rejection> {
    let one = |k: &str| -> Result<Option<String>, Rejection> {
        match o.get(k) {
            None | Some(J::Null) => Ok(None),
            v => Ok(Some(expr(v, &p(k))?)),
        }
    };
    let word = |k: &str| -> Result<Option<String>, Rejection> {
        match o.get(k) {
            None | Some(J::Null) => Ok(None),
            v => opt_text(v, &p(k)),
        }
    };
    Ok(define::SkinDef {
        smooth: one("smooth")?,
        guide: if loft && o.get("path").is_some() { points::<3>(o.get("path"), &p("path"))? } else { vec![] },
        axis: match o.get("axis") {
            Some(J::Array(a)) if a.len() == 6 => exprs::<6>(o.get("axis"), &p("axis"))?.to_vec(),
            _ => vec![],
        },
        thick: one("thick")?,
        side: word("side")?,
        cap: word("cap")?,
        open: flag(o.get("open"), &p("open"))?,
        follow: flag(o.get("follow"), &p("follow"))?,
    })
}

/// `{"round": r}` or `{"chamfer": d | [d1, d2]}`, `"on"`: edge rules (all, top, bottom, side,
/// convex, along(x), longer(L)); the parts of the `edges(..)` clause.
fn edges(v: Option<&J>, path: &str) -> Result<Vec<String>, Rejection> {
    let o = match v {
        None | Some(J::Null) => return Ok(vec![]),
        Some(v) => obj(v, path)?,
    };
    let p = |k: &str| format!("{path}/{k}");
    let (kind, size) = match (o.get("round"), o.get("chamfer")) {
        (Some(s), None) => ("round", s),
        (None, Some(s)) => ("chamfer", s),
        _ => return Err(rej(path, "edges takes round (a radius) or chamfer (a size or [across, down]), one of them")),
    };
    let mut out = vec![kind.to_string()];
    match size {
        J::Array(a) => {
            for (k, x) in a.iter().enumerate() {
                out.push(expr(Some(x), &format!("{}/{k}", p(kind)))?);
            }
        }
        s => out.push(expr(Some(s), &p(kind))?),
    }
    match o.get("on") {
        None | Some(J::Null) => {}
        Some(J::Array(a)) => {
            for (k, x) in a.iter().enumerate() {
                out.push(text(Some(x), &format!("{}/{k}", p("on")))?);
            }
        }
        v => out.push(text(v, &p("on"))?),
    }
    Ok(out)
}

/// Plan symbol: `{"arc": [cx, cy, r, a0, a1]}`, `line`, `circle`, `rect`, or `poly` / `loop`
/// with points; optional `name`, `visible` and `detail`.
fn symbol(v: &J, path: &str) -> Result<SymDef, Rejection> {
    let o = obj(v, path)?;
    let p = |k: &str| format!("{path}/{k}");
    let Some(&(shape, n)) = define::SYMBOLS.iter().find(|s| o.contains_key(s.0)) else {
        return Err(rej(path, "symbol must be line, arc, circle, rect, poly, loop, ellipse, rrect, superellipse, egg, ngon, ring or frame"));
    };
    let (args, points) = match n {
        0 => (vec![], line::<2>(o.get(shape), &p(shape))?),
        n => {
            let a = arr(o.get(shape), &p(shape))?;
            if a.len() != n {
                let how = ddc_geom::component::signature(shape).unwrap_or(shape);
                return Err(rej(&p(shape), format!("{shape} takes {n} values, got {}; write {how}", a.len())));
            }
            let v = a.iter().enumerate().map(|(k, x)| expr(Some(x), &format!("{}/{k}", p(shape)))).collect::<Result<_, _>>()?;
            (v, vec![])
        }
    };
    let visible = match o.get("visible") {
        None | Some(J::Null) => None,
        v => Some(expr(v, &p("visible"))?),
    };
    let index = path.rsplit('/').next().unwrap_or("0");
    let name = match opt_text(o.get("name"), &p("name"))? {
        // a condition needs a name to hang on
        None if visible.is_some() => Some(format!("Symbol{index}")),
        n => n,
    };
    Ok(SymDef {
        name,
        shape: shape.to_string(),
        args,
        points,
        detail: detail(o.get("detail"), &p("detail"))?,
        visible,
        pattern: pattern(o, path)?,
    })
}

/// Placement clauses of a part, checked here so that a refusal names the clause:
/// `"turn(Open, 0, 0) mirror(x, 0)"` or a list of such texts, in the order they act.
fn pattern(o: &Map<String, J>, path: &str) -> Result<Option<String>, Rejection> {
    let path = format!("{path}/pattern");
    let t = match o.get("pattern") {
        Some(J::Array(a)) => a.iter().map(|c| text(Some(c), &path)).collect::<Result<Vec<_>, _>>()?.join(" "),
        v => match opt_text(v, &path)? {
            Some(t) if !t.trim().is_empty() => t,
            _ => return Ok(None),
        },
    };
    if t.contains(['\n', '\r', '#']) {
        return Err(rej(&path, "pattern is one line of clauses: turn(..) move(..) mirror(..) array(..) grid(..) polar(..) each(..) when(..)"));
    }
    ddc_geom::component::repeat::clauses(&t).map_err(|m| rej(&path, format!("pattern: {m}")))?;
    Ok(Some(t))
}

/// `{"name", "parts": [names], "pattern": clauses, "visible"?}`: parts placed together.
fn group(v: &J, path: &str) -> Result<GroupDef, Rejection> {
    let o = obj(v, path)?;
    let p = |k: &str| format!("{path}/{k}");
    let parts = arr(o.get("parts"), &p("parts"))?;
    Ok(GroupDef {
        name: text(o.get("name"), &p("name"))?,
        parts: parts.iter().enumerate().map(|(i, x)| text(Some(x), &format!("{}/{i}", p("parts")))).collect::<Result<_, _>>()?,
        pattern: pattern(o, path)?.ok_or_else(|| rej(&p("pattern"), "a group needs its pattern: turn(angle, cx, cy), move, mirror, array, grid, polar, each"))?,
        visible: match o.get("visible") {
            None | Some(J::Null) => None,
            v => Some(expr(v, &p("visible"))?),
        },
    })
}

/// A word or a list of words, lower-cased, each once.
fn words(v: Option<&J>, path: &str) -> Result<Vec<String>, Rejection> {
    let names: Vec<String> = match v {
        None | Some(J::Null) => return Ok(vec![]),
        Some(J::String(s)) => vec![s.clone()],
        Some(J::Array(a)) => a
            .iter()
            .enumerate()
            .map(|(i, x)| text(Some(x), &format!("{path}/{i}")))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(rej(path, "expected a word or a list of words")),
    };
    let mut out: Vec<String> = vec![];
    for n in names.iter().map(|n| n.trim().to_lowercase()) {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

fn connector(v: &J, path: &str) -> Result<ConnDef, Rejection> {
    let o = obj(v, path)?;
    let p = |k: &str| format!("{path}/{k}");
    Ok(ConnDef {
        name: text(o.get("name"), &p("name"))?,
        kind: text(o.get("kind"), &p("kind"))?,
        system: opt_text(o.get("system"), &p("system"))?,
        side: opt_text(o.get("side"), &p("side"))?,
        at: exprs::<3>(o.get("at"), &p("at"))?,
        dir: exprs::<3>(o.get("dir"), &p("dir"))?,
        // rectangular: "size": [w, h] or "size": w with "height": h
        size: match o.get("size") {
            Some(J::Array(a)) if a.len() == 2 => expr(a.first(), &p("size/0"))?,
            Some(J::Array(_)) => return Err(rej(&p("size"), "size is a diameter, or [width, height]")),
            v => expr(v, &p("size"))?,
        },
        height: match (o.get("size"), o.get("height")) {
            (Some(J::Array(_)), Some(_)) => return Err(rej(&p("height"), "give the height in size [w, h] or as height, not both")),
            (Some(J::Array(a)), None) => Some(expr(a.get(1), &p("size/1"))?),
            (_, None | Some(J::Null)) => None,
            (_, h) => Some(expr(h, &p("height"))?),
        },
    })
}

/// `{"name", "family" [+ "type"] | "of", "at": [x, y, z], "rot"?, "set"?: {"K": expr}}`.
fn nest(v: &J, path: &str) -> Result<NestDef, Rejection> {
    let o = obj(v, path)?;
    let p = |k: &str| format!("{path}/{k}");
    let of = match (o.get("family"), o.get("of")) {
        (Some(_), None) => NestOf::Family {
            family: text(o.get("family"), &p("family"))?,
            ty: opt_text(o.get("type"), &p("type"))?,
        },
        (None, Some(_)) if o.get("type").map_or(true, |t| t.is_null()) => NestOf::Param(text(o.get("of"), &p("of"))?),
        (None, Some(_)) => return Err(rej(&p("type"), "a nest takes its type from of, give no type")),
        _ => return Err(rej(path, "a nest needs exactly one of family (with an optional type) or of (a familytype parameter)")),
    };
    let set = match o.get("set") {
        None | Some(J::Null) => vec![],
        Some(s) => obj(s, &p("set"))?
            .iter()
            .map(|(k, x)| Ok((k.clone(), expr(Some(x), &format!("{}/{k}", p("set")))?)))
            .collect::<Result<Vec<(String, String)>, Rejection>>()?,
    };
    Ok(NestDef {
        name: text(o.get("name"), &p("name"))?,
        of,
        at: exprs::<3>(o.get("at"), &p("at"))?,
        rot: match o.get("rot") {
            None | Some(J::Null) => None,
            r => Some(expr(r, &p("rot"))?),
        },
        set,
        pattern: pattern(o, path)?,
    })
}

/// A nested definition: the same grammar, its refusal paths moved under `path`.
fn nested_family(v: &J, path: &str) -> Result<FamilyDef, Rejection> {
    def_of(v).map_err(|mut r| {
        r.path = format!("{path}{}", r.path);
        r
    })
}

/// One word of a statement: a string without blanks or quotes.
fn word(v: Option<&J>, path: &str) -> Result<String, Rejection> {
    let s = expr(v, path)?;
    if s.is_empty() || s.contains(|c: char| c.is_whitespace() || c == '"') {
        return Err(rej(path, "expected one word without blanks"));
    }
    Ok(s)
}

fn words_of(v: Option<&J>, path: &str) -> Result<Vec<String>, Rejection> {
    let a = arr(v, path)?;
    a.iter().enumerate().map(|(i, x)| word(Some(x), &format!("{path}/{i}"))).collect()
}

/// `mates`, `tolerances`, `stacks`, `surfaces`, `datums` and `frames` as their statements.
fn workshop(o: &Map<String, J>) -> Result<Vec<(String, String)>, Rejection> {
    let mut out = vec![];
    for key in ["mates", "tolerances", "stacks", "surfaces", "datums", "frames"] {
        for (i, v) in arr(o.get(key), &format!("/{key}"))?.iter().enumerate() {
            let path = format!("/{key}/{i}");
            let o = obj(v, &path)?;
            let p = |k: &str| format!("{path}/{k}");
            let one = |k: &str| word(o.get(k), &p(k));
            let line = match key {
                "mates" => {
                    let kind = ["flush", "axis", "distance", "angle"].into_iter().filter(|k| o.contains_key(*k));
                    let [kind] = kind.collect::<Vec<_>>()[..] else {
                        return Err(rej(&path, "a mate is one of flush, axis, distance or angle"));
                    };
                    let sides = words_of(o.get(kind), &p(kind))?;
                    let [a, b] = &sides[..] else {
                        return Err(rej(&p(kind), "expected the two sides"));
                    };
                    match kind {
                        "distance" | "angle" => format!("mate {kind} {} {a} {b}", one("by")?),
                        _ => format!("mate {kind} {a} {b}"),
                    }
                }
                "tolerances" => {
                    let of = if o.contains_key("of") { one("of")? } else { "general".into() };
                    let upper = one("upper")?;
                    let mut l = format!("tolerance {of} {upper}");
                    let fit = o.contains_key("fit").then(|| one("fit")).transpose()?;
                    if o.contains_key("lower") {
                        l = format!("{l} {}", one("lower")?);
                    } else if fit.is_some() {
                        l = format!("{l} -{upper}");
                    }
                    fit.map_or(l.clone(), |f| format!("{l} {f}"))
                }
                "stacks" => format!("stack {} {}", one("name")?, words_of(o.get("chain"), &p("chain"))?.join(" ")),
                "surfaces" => {
                    let t = text(o.get("text"), &p("text"))?;
                    if t.contains(['"', '\n', '\r']) {
                        return Err(rej(&p("text"), "one line without quotes"));
                    }
                    format!("surface {} \"{t}\"", one("at")?)
                }
                "datums" => format!("datum {} {}", one("name")?, one("at")?),
                _ => {
                    let l = format!("gtol {} {} {}", one("at")?, one("kind")?, one("value")?);
                    match words_of(o.get("datum"), &p("datum"))? {
                        d if d.is_empty() => l,
                        d => format!("{l} datum {}", d.join(" ")),
                    }
                }
            };
            out.push((line, path));
        }
    }
    Ok(out)
}

fn list<T>(o: &Map<String, J>, k: &str, f: fn(&J, &str) -> Result<T, Rejection>) -> Result<Vec<T>, Rejection> {
    arr(o.get(k), &format!("/{k}"))?
        .iter()
        .enumerate()
        .map(|(i, x)| f(x, &format!("/{k}/{i}")))
        .collect()
}

/// A row key or value as formula text and its SI size (for ordering): a bare number is read in
/// the parameter's own unit, a text may carry a unit.
fn row_text(v: &Lit, unit: &Option<String>) -> Option<(f64, String)> {
    let (n, u) = match v {
        Lit::Num(n) => (*n, None),
        Lit::Text(t) => qty(t)?,
    };
    let u: Option<&str> = u;
    let u = u.or(unit.as_deref());
    let f = match u {
        Some(u) => factor(u).map_or(1.0, |f| f.0),
        None => 1.0,
    };
    n.is_finite().then(|| (n * f, format!("{n}{}", u.unwrap_or(""))))
}

/// Column `j` of a size table as nested `if`s, halving the rows each time, so a long table
/// stays far from the parser's nesting limit: the first row whose size is >= the key.
fn lookup_formula(key: &str, rows: &[(f64, String, Vec<String>)], j: usize) -> String {
    if let [one] = rows {
        return one.2[j].clone();
    }
    let (low, high) = rows.split_at(rows.len() / 2);
    let size = &low[low.len() - 1].1;
    format!("if({key} <= {size}, {}, {})", lookup_formula(key, low, j), lookup_formula(key, high, j))
}

/// `lookup`: each listed parameter becomes a formula of the key parameter, the row of the first
/// size >= the key (the last row above the table). Types and tests set the key, not the columns.
fn apply_lookup(
    items: &[J],
    params: &mut [ParamDef],
    types: &[TypeDef],
    tests: &[Vec<(String, Lit)>],
) -> Result<(), Rejection> {
    // (column, lookup index, key)
    let mut owned: Vec<(String, usize, String)> = vec![];
    for (i, item) in items.iter().enumerate() {
        let p = format!("/lookup/{i}");
        let l = obj(item, &p)?;
        let key = text(l.get("key"), &format!("{p}/key"))?;
        let Some(ki) = params.iter().position(|q| q.name == key) else {
            return Err(rej(&format!("{p}/key"), format!("unknown parameter {key}")));
        };
        if params[ki].kind.is_text() || params[ki].kind == Kind::Bool {
            return Err(rej(&format!("{p}/key"), format!("{key} must be a number or a length")));
        }
        if let Some(o) = owned.iter().find(|o| o.0 == key) {
            return Err(rej(&format!("{p}/key"), format!("{key} comes from lookup {}; use {} as the key", o.1, o.2)));
        }
        let names = arr(l.get("params"), &format!("{p}/params"))?;
        if names.is_empty() {
            return Err(rej(&format!("{p}/params"), "list the parameters that follow the key"));
        }
        let mut cols: Vec<usize> = vec![];
        for (k, n) in names.iter().enumerate() {
            let path = format!("{p}/params/{k}");
            let n = text(Some(n), &path)?;
            let Some(ci) = params.iter().position(|q| q.name == n) else {
                return Err(rej(&path, format!("unknown parameter {n}")));
            };
            if n == key {
                return Err(rej(&path, format!("{n} is the key; list the parameters that follow it")));
            }
            if let Some(o) = owned.iter().find(|o| o.0 == n) {
                return Err(rej(&path, format!("{n} already comes from lookup {}", o.1)));
            }
            if cols.contains(&ci) {
                return Err(rej(&path, format!("{n} is listed twice")));
            }
            if params[ci].formula.is_some() {
                return Err(rej(&path, format!("{n} is already a formula; remove its formula or leave it out of the lookup")));
            }
            if params[ci].kind.is_text() {
                return Err(rej(&path, format!("{n} is text; a lookup gives numbers")));
            }
            cols.push(ci);
        }
        let rows = match l.get("rows") {
            Some(J::Object(r)) if !r.is_empty() => r,
            _ => return Err(rej(&format!("{p}/rows"), "rows is {size: [one value per parameter]}")),
        };
        let mut table: Vec<(f64, String, Vec<String>)> = vec![];
        for (rk, rv) in rows {
            let path = format!("{p}/rows/{rk}");
            let Some((sort, kt)) = row_text(&Lit::Text(rk.clone()), &params[ki].unit) else {
                return Err(rej(&path, "the row key is a size such as 80 or \"3in\""));
            };
            let vals = arr(Some(rv), &path)?;
            if vals.len() != cols.len() {
                return Err(rej(&path, format!("{} values for {} parameters", vals.len(), cols.len())));
            }
            let mut texts = vec![];
            for (j, x) in vals.iter().enumerate() {
                let vp = format!("{path}/{j}");
                let x = lit(x, &vp)?;
                match row_text(&x, &params[cols[j]].unit) {
                    Some((_, t)) => texts.push(t),
                    None => return Err(rej(&vp, "expected a number, or a quantity with a unit such as \"50mm\"")),
                }
            }
            table.push((sort, kt, texts));
        }
        table.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (j, ci) in cols.iter().enumerate() {
            let f = lookup_formula(&key, &table, j);
            let (len, max) = (f.chars().count(), ddc_geom::component::expr::MAX_LEN);
            if len > max {
                let (n, name) = (table.len(), &params[*ci].name);
                let m = format!(
                    "{n} rows are too many for {name}: about {} rows of this length fit (limit {max} characters per parameter); keep the sizes in use, or give them as tables, which take any number of rows",
                    n * max / len
                );
                return Err(rej(&format!("{p}/rows"), m));
            }
            params[*ci].formula = Some(f);
            params[*ci].default = None;
            owned.push((params[*ci].name.clone(), i, key.clone()));
        }
    }
    let hit = |n: &str| owned.iter().find(|o| o.0 == n);
    for (t, td) in types.iter().enumerate() {
        for (n, _) in &td.values {
            if let Some(o) = hit(n) {
                return Err(rej(&format!("/types/{t}/values/{n}"), format!("{n} comes from lookup {}; set {}", o.1, o.2)));
            }
        }
    }
    for (t, vals) in tests.iter().enumerate() {
        for (n, _) in vals {
            if let Some(o) = hit(n) {
                return Err(rej(&format!("/tests/{t}/{n}"), format!("{n} comes from lookup {}; set {}", o.1, o.2)));
            }
        }
    }
    Ok(())
}

/// Reads the structured JSON of `FamilyOp::Define`; paths in refusals point into it.
pub fn family_def_from_json(src: &str) -> Result<FamilyDef, Rejection> {
    let mut v: J = serde_json::from_str(src).map_err(|e| rej("", format!("JSON: {e}")))?;
    if let Some((path, code, msg)) = v.as_object_mut().and_then(|o| crate::family_names::apply(o).into_iter().next()) {
        return Err(Rejection { path, code, msg, test: None });
    }
    def_of(&v)
}

fn def_of(v: &J) -> Result<FamilyDef, Rejection> {
    let o = obj(v, "")?;
    let category = match o.get("category") {
        None => Category::Generic,
        c => {
            let c = text(c, "/category")?;
            Category::parse(&c).ok_or_else(|| rej("/category", format!("unknown category {c}")))?
        }
    };
    let hosting = match o.get("host") {
        None => Hosting::None,
        h => {
            let h = text(h, "/host")?;
            Hosting::parse(&h).ok_or_else(|| rej("/host", format!("unknown host {h}")))?
        }
    };
    let types = list(o, "types", |t, path| {
        let t = obj(t, path)?;
        Ok(TypeDef {
            name: text(t.get("name"), &format!("{path}/name"))?,
            values: values(t.get("values"), &format!("{path}/values"))?,
        })
    })?;
    let mut params = list(o, "params", param)?;
    let tests = list(o, "tests", |t, path| values(Some(t), path))?;
    let kind = |n: &str| params.iter().find(|p| p.name == n).map(|p| p.kind);
    let tables = arr(o.get("tables"), "/tables")?
        .iter()
        .enumerate()
        .map(|(i, t)| Ok(std::sync::Arc::new(crate::family_tables::read(t, &format!("/tables/{i}"), "", &kind)?.0)))
        .collect::<Result<Vec<_>, Rejection>>()?;
    apply_lookup(arr(o.get("lookup"), "/lookup")?, &mut params, &types, &tests)?;
    let mut forms: Vec<FormDef> = list(o, "forms", form)?;
    if hosting == Hosting::Wall && matches!(category, Category::Door | Category::Window) {
        // the void of a door or window is its hole in the wall
        for f in forms.iter_mut().filter(|f| f.void && f.cuts.is_empty()) {
            f.cuts.push(ddc_geom::component::HOST.into());
        }
    }
    Ok(FamilyDef {
        name: text(o.get("name"), "/name")?,
        category,
        hosting,
        tables,
        params,
        refs: list(o, "refs", reference)?,
        constraints: list(o, "constraints", constraint)?,
        forms,
        types,
        tests,
        connectors: list(o, "connectors", connector)?,
        joints: list(o, "joints", |v, p| text(Some(v), p))?,
        ifc: opt_text(o.get("ifc"), "/ifc")?,
        symbols: list(o, "symbols", symbol)?,
        families: list(o, "families", nested_family)?,
        nests: list(o, "nests", nest)?,
        groups: list(o, "groups", group)?,
        rules: arr(o.get("rules"), "/rules")?
            .iter()
            .enumerate()
            .map(|(i, x)| text(Some(x), &format!("/rules/{i}")))
            .collect::<Result<_, _>>()?,
        workshop: workshop(o)?,
        labels: match o.get("labels") {
            None | Some(J::Null) => vec![],
            l => obj(l.unwrap_or(&J::Null), "/labels")?
                .iter()
                .map(|(id, t)| Ok((id.clone(), text(Some(t), &format!("/labels/{id}"))?)))
                .collect::<Result<_, Rejection>>()?,
        },
    })
}

/// Accepted draft: family id and where each limited parameter's sweep breaks.
pub type Defined = Result<(i64, Vec<SweepRow>), Rejection>;

impl Model {
    /// Validates, flex-checks and stores a program-defined family as a draft (one undo step).
    /// A refusal is returned as `Ok(Err(..))`; `Err` is a storage failure.
    pub fn define_family(&mut self, d: &FamilyDef) -> Result<Defined, Error> {
        let a = match define::define(d) {
            Ok(a) => a,
            Err(r) => return Ok(Err(r)),
        };
        if self.family_id(&a.family.name)?.is_some() {
            return Ok(Err(Rejection {
                path: "/name".into(),
                code: "exists",
                msg: format!("family {} already exists: send \"replace\": true inside family to replace it, keeping its types and placed components", a.family.name),
                test: None,
            }));
        }
        let id = self.load_family(&a.text)?;
        Ok(Ok((id, a.sweeps)))
    }

    /// `"replace": true` beside the name replaces a saved family: its types and placed
    /// components are kept and must still build.
    pub fn define_family_json(&mut self, json: &str) -> Result<Defined, Error> {
        let replace = serde_json::from_str::<J>(json).is_ok_and(|v| v["replace"] == true);
        match family_def_from_json(json) {
            Ok(d) if replace => match define::define(&d) {
                Ok(a) => {
                    let load = self.load_family_def(&a.text, true)?;
                    Ok(Ok((load.family, a.sweeps)))
                }
                Err(r) => Ok(Err(r)),
            },
            Ok(d) => self.define_family(&d),
            Err(r) => Ok(Err(r)),
        }
    }

    /// The type to place when none is named: the one whose values are the family's defaults (the
    /// size asked), else the first. Types of a JSON size map come in name order.
    pub fn asked_type(&self, family: i64) -> Result<Option<(i64, String)>, Error> {
        let types = self.comp_types(family)?;
        let f = self.family(family)?;
        let same = |a: &ddc_geom::component::Value, b: &ddc_geom::component::Value| match (a, b) {
            (ddc_geom::component::Value::Num(x), ddc_geom::component::Value::Num(y)) => (x - y).abs() <= 1e-9 * x.abs().max(1.0),
            _ => a == b,
        };
        let asked = f.types.iter().find(|t| {
            !t.values.is_empty() && t.values.iter().all(|(k, v)| f.param(k).is_some_and(|p| p.formula.is_none() && same(&p.default, v)))
        });
        let pick = asked.and_then(|t| types.iter().find(|x| x.1 == t.name)).or(types.first());
        Ok(pick.cloned())
    }

    pub fn family_is_draft(&self, id: i64) -> Result<bool, Error> {
        Ok(self.family(id)?.draft)
    }

    /// A person accepts a draft family: `status draft` is dropped from its text (one undo step).
    pub fn promote_family(&mut self, id: i64) -> Result<(), Error> {
        let def: String = self
            .db
            .query_row("SELECT def FROM comp_family WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no component family {id}")))?;
        let f = Family::parse(&def).map_err(|e| Error::Invalid(format!("component: {e}")))?;
        if !f.draft {
            return Err(Error::Invalid(format!("family {} is not a draft", f.name)));
        }
        self.reload_family(id, &define::promoted(&def))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mates_and_tolerances_are_written_from_json() {
        let d = super::family_def_from_json(
            r#"{"name": "Jig",
                "mates": [{"flush": ["Base.Over", "Stud.Foot"]}, {"distance": ["Base.Under", "Stud.Foot"], "by": "10mm"}],
                "tolerances": [{"upper": "0.2mm"}, {"of": "A", "upper": "0.02mm", "fit": "H7"}],
                "stacks": [{"name": "Gap", "chain": ["A", "-B"]}],
                "surfaces": [{"at": "Base.Over", "text": "Ra 3.2"}],
                "datums": [{"name": "A", "at": "Base.Under"}],
                "frames": [{"at": "Base.Over", "kind": "parallelism", "value": "0.05mm", "datum": ["A"]}]}"#,
        )
        .unwrap();
        let lines: Vec<&str> = d.workshop.iter().map(|w| w.0.as_str()).collect();
        assert_eq!(
            lines,
            [
                "mate flush Base.Over Stud.Foot",
                "mate distance 10mm Base.Under Stud.Foot",
                "tolerance general 0.2mm",
                "tolerance A 0.02mm -0.02mm H7",
                "stack Gap A -B",
                "surface Base.Over \"Ra 3.2\"",
                "datum A Base.Under",
                "gtol Base.Over parallelism 0.05mm datum A",
            ]
        );
        let two = r#"{"name": "Jig", "mates": [{"flush": ["a.x", "b.y"], "axis": ["a.x", "b.y"]}]}"#;
        assert_eq!(super::family_def_from_json(two).unwrap_err().path, "/mates/0");
    }

    use super::*;

    #[test]
    fn joint_is_defined_from_json_and_set_with_a_unit() {
        let d = family_def_from_json(
            r#"{"name": "Flap", "category": "furniture",
              "forms": [{"name": "Leaf", "extrude": {"rect": [0, 0, "900mm", "40mm"]}, "z": [0, "2000mm"]}],
              "joints": ["Leaf hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)"]}"#,
        )
        .unwrap();
        let mut m = Model::open(":memory:").unwrap();
        let (id, _) = m.define_family(&d).unwrap().unwrap();
        let f = m.family(id).unwrap();
        assert_eq!(f.meta.format, 4);
        let at = [("joint:Leaf".to_string(), ddc_geom::component::Value::Text("45deg".into()))];
        let r = f.resolve(&[], &at).unwrap();
        assert!((r.num("joint:Leaf").unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
    }

    const TABLE: &str = r#"{"name": "AiDesk", "category": "furniture",
      "params": [
        {"name": "Width", "type": "length", "unit": "mm", "default": 1200, "min": 400, "max": 3000},
        {"name": "Depth", "type": "length", "unit": "mm", "default": 600},
        {"name": "Height", "type": "length", "unit": "mm", "default": 740},
        {"name": "Legs", "type": "int", "default": 4, "min": 1, "max": 8},
        {"name": "Pitch", "type": "length", "formula": "Width / (Legs - 2)"}],
      "refs": [{"name": "Mid", "axis": "x", "at": 0},
               {"name": "Left", "axis": "x", "free": "-500mm"},
               {"name": "Right", "axis": "x", "free": "500mm"}],
      "constraints": [{"eq": ["Left", "Mid", "Right"]}, {"dim": "Width", "a": "Left", "b": "Right"}],
      "forms": [{"name": "Board", "extrude": {"rect": ["Left", 0, "Right", "Depth"]},
                 "z": ["Height - 40mm", "Height"]}],
      "types": [{"name": "Std", "values": {"Width": 1400}}],
      "tests": [{"Width": 800}, {"Legs": 6}]}"#;

    #[test]
    fn json_define_is_draft_until_promoted() {
        let mut m = Model::open(":memory:").unwrap();
        let (id, sweeps) = m.define_family_json(TABLE).unwrap().unwrap();
        assert!(m.family_is_draft(id).unwrap());
        assert!(sweeps.iter().any(|s| s.param == "Legs" && s.breaks_at.is_some()));
        assert_eq!(m.comp_types(id).unwrap().len(), 1);
        m.promote_family(id).unwrap();
        assert!(!m.family_is_draft(id).unwrap());
        assert!(m.promote_family(id).is_err());
        m.undo().unwrap();
        assert!(m.family_is_draft(id).unwrap());
        // same name again is refused, not overwritten
        let r = m.define_family_json(TABLE).unwrap().unwrap_err();
        assert_eq!((r.code, r.path.as_str()), ("exists", "/name"));
    }

    #[test]
    fn an_unknown_form_key_is_refused_with_what_to_write() {
        let mut m = Model::open(":memory:").unwrap();
        let with = |k: &str| TABLE.replace(r#""z": ["Height - 40mm", "Height"]}"#, &format!(r#""z": ["Height - 40mm", "Height"], "{k}": 5}}"#));
        let r = m.define_family_json(&with("fillet")).unwrap().unwrap_err();
        assert_eq!(r.path, "/forms/0/fillet");
        assert!(r.msg.contains("\"round\""), "{}", r.msg);
        let r = m.define_family_json(&with("chamfr")).unwrap().unwrap_err();
        assert!(r.msg.contains("did you mean 'chamfer'"), "{}", r.msg);
        let r = m.define_family_json(&with("array")).unwrap().unwrap_err();
        assert!(r.msg.contains("pattern"), "{}", r.msg);
        // a clause another shape reads is named, not dropped
        for (k, shape) in [("curve", "a sweep"), ("coil", "a sweep"), ("helix", "a sweep"), ("core", "a sweep"), ("starts", "a sweep"), ("left", "a sweep"), ("taper", "a sweep"), ("runout", "a sweep"), ("clear", "a sweep"), ("follow", "a loft"), ("thick", "a loft or a revolve")] {
            let r = m.define_family_json(&with(k)).unwrap().unwrap_err();
            assert_eq!(r.path, format!("/forms/0/{k}"), "{}", r.msg);
            assert!(r.msg.contains(shape), "{k}: {}", r.msg);
        }
        let r = m.define_family_json(&with("spiral")).unwrap().unwrap_err();
        assert!(r.msg.contains("\"coil\": [radius, pitch, turns]"), "{}", r.msg);
        // a note is no geometry: it passes
        assert!(m.define_family_json(&with("note").replace("\"note\": 5", "\"note\": \"top board\"")).unwrap().is_ok());
    }

    #[test]
    fn a_yes_or_no_form_key_refuses_other_values() {
        let ring = |closed: &str| {
            format!(
                r#"{{"name": "Ring", "forms": [{{"name": "Rim", "sweep": {{"circle": [0, 0, "10mm"]}},
                    "path": [[0, 0, 0], ["1m", 0, 0], ["1m", "1m", 0]], "closed": {closed}}}]}}"#
            )
        };
        assert!(family_def_from_json(&ring("true")).is_ok());
        let r = family_def_from_json(&ring("\"yes\"")).unwrap_err();
        assert_eq!(r.path, "/forms/0/closed");
        assert!(r.msg.contains("true or false"), "{}", r.msg);
    }

    #[test]
    fn json_refusals_point_into_the_definition() {
        let mut m = Model::open(":memory:").unwrap();
        let bad = TABLE.replace(r#"{"Legs": 6}"#, r#"{"Width": 5000}"#);
        let r = m.define_family_json(&bad).unwrap().unwrap_err();
        assert_eq!((r.code, r.path.as_str(), r.test), ("out_of_range", "/params/0", Some(1)));
        assert!(r.msg.contains("Width"), "{r}");
        let r = m.define_family_json(r#"{"name": "X", "params": [{"name": "W"}]}"#).unwrap().unwrap_err();
        assert_eq!(r.path, "/params/0/type");
        assert!(m.families().unwrap().is_empty());
    }

    #[test]
    fn json_form_pattern_expands_into_parts() {
        let src = r#"{"name": "BoltPlate", "category": "generic",
          "params": [{"name": "Rows", "type": "number", "default": 4}],
          "forms": [{"name": "Plate", "extrude": {"rect": ["0mm", "0mm", "200mm", "400mm"]}, "z": ["0mm", "20mm"]},
                    {"name": "Bolt", "extrude": {"circle": ["40mm", "65mm", "10mm"]}, "z": ["20mm", "80mm"],
                     "pattern": "grid(2, Rows, 120mm, 90mm)"}]}"#;
        let d = family_def_from_json(src).unwrap();
        let f = ddc_geom::component::Family::parse(&d.to_text().unwrap()).unwrap();
        let b = f.build(&f.resolve(&[], &[]).unwrap(), ddc_geom::component::Lod::Medium).unwrap();
        assert_eq!(b.parts.iter().filter(|p| p.name == "Bolt").count(), 8);
        let mut m = Model::open(":memory:").unwrap();
        assert!(m.define_family_json(src).unwrap().is_ok());
        let bad = src.replace("grid(2, Rows, 120mm, 90mm)", "grid(2, 2, 1m, 1m)\\nhost wall");
        assert_eq!(family_def_from_json(&bad).unwrap_err().path, "/forms/1/pattern");
        let zero = src.replace("grid(2, Rows", "grid(0, Rows").replace("BoltPlate", "Zero");
        assert!(m.define_family_json(&zero).unwrap().is_err());
    }

    #[test]
    fn json_define_takes_a_detail_per_part() {
        let two = TABLE.replace(
            r#""z": ["Height - 40mm", "Height"]}],"#,
            r#""z": ["Height - 40mm", "Height"], "detail": "coarse"},
                {"name": "Top", "extrude": {"rect": ["Left", 0, "Right", "Depth"]},
                 "z": ["Height - 40mm", "Height"], "detail": ["medium", "fine"]}],"#,
        );
        let mut m = Model::open(":memory:").unwrap();
        let (id, _) = m.define_family_json(&two).unwrap().unwrap();
        let f = Family::parse(&m.family_def(id).unwrap()).unwrap();
        let by: Vec<(String, Vec<String>)> =
            f.parts_by_level().into_iter().map(|(l, p)| (format!("{l:?}"), p)).collect();
        assert_eq!(by[0], ("Coarse".into(), vec!["Board".into()]));
        assert_eq!(by[1], ("Medium".into(), vec!["Top".into()]));
        assert_eq!(by[2], ("Fine".into(), vec!["Top".into()]));
        assert!(f.has_levels());
        let bad = TABLE.replace(r#""z": ["Height - 40mm", "Height"]}],"#, r#""z": ["Height - 40mm", "Height"], "detail": ["rough"]}],"#);
        let r = m.define_family_json(&bad).unwrap().unwrap_err();
        assert_eq!(r.path, "/forms/0/detail");
    }

    #[test]
    fn json_form_takes_edges_by_rule_and_refuses_with_the_path() {
        use ddc_geom::component::{Family, Lod};
        let src = |edges: &str| {
            format!(
                r#"{{"name": "Top{n}", "category": "furniture",
              "forms": [{{"name": "Top", "extrude": {{"rect": ["0mm", "0mm", "1200mm", "600mm"]}}, "z": ["700mm", "740mm"]{edges}}}]}}"#,
                n = edges.len()
            )
        };
        let build = |j: &str| {
            let d = family_def_from_json(j).unwrap();
            let f = Family::parse(&d.to_text().unwrap()).unwrap();
            f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap()
        };
        let plain = build(&src("")).volume;
        let round = build(&src(r#", "edges": {"round": "10mm", "on": ["top", "side"]}"#));
        assert!(round.volume < plain && round.mesh.is_watertight() && round.notes.is_empty());
        let big = build(&src(r#", "edges": {"chamfer": ["60mm", "50mm"], "on": "top"}"#));
        assert!(big.volume < plain && big.notes.iter().any(|n| n.1.contains("cut to")), "{:?}", big.notes);
        let mut m = Model::open(":memory:").unwrap();
        m.define_family_json(&src(r#", "edges": {"round": "10mm", "on": ["convex", "longer(1m)"]}"#)).unwrap().unwrap();
        for (bad, says) in [
            (r#", "edges": {"round": "5mm", "chamfer": "2mm"}"#, "one of them"),
            (r#", "edges": {"round": "5mm", "on": ["wobble"]}"#, "unknown edge rule 'wobble'"),
            (r#", "edges": {"round": "5mm"}, "chamfer": "2mm""#, "replaces round"),
            (r#", "edges": {"round": ["5mm", "3mm"]}"#, "one radius"),
        ] {
            let r = m.define_family_json(&src(bad)).unwrap().unwrap_err();
            assert_eq!(r.path, "/forms/0/edges", "{bad}: {r:?}");
            assert!(r.msg.contains(says), "{bad}: {}", r.msg);
        }
    }

    #[test]
    fn json_form_takes_a_chamfer_and_a_material_by_role() {
        use ddc_geom::component::{Family, Lod};
        let src = |chamfer: &str| {
            format!(
                r#"{{"name": "Look{n}", "category": "furniture",
              "forms": [{{"name": "Slab", "extrude": {{"rect": ["0mm", "0mm", "200mm", "100mm"]}}, "z": ["0mm", "30mm"]{chamfer}}},
                        {{"name": "Gasket", "extrude": {{"circle": ["100mm", "50mm", "20mm"]}}, "z": ["30mm", "34mm"]}},
                        {{"name": "Bolt", "extrude": {{"circle": ["30mm", "50mm", "6mm"]}}, "z": ["34mm", "60mm"], "material": "Brass"}}]}}"#,
                n = chamfer.len()
            )
        };
        let build = |j: &str| {
            let d = family_def_from_json(j).unwrap();
            let f = Family::parse(&d.to_text().unwrap()).unwrap();
            f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap()
        };
        let (plain, bevel) = (build(&src("")), build(&src(r#", "chamfer": "4mm""#)));
        assert!(bevel.mesh.volume() < plain.mesh.volume(), "the bevel takes material off");
        let mat = |b: &ddc_geom::component::Built, n: &str| b.parts.iter().find(|p| p.name == n).unwrap().material.clone();
        assert_eq!(mat(&bevel, "Slab"), "Timber", "category default");
        assert_eq!(mat(&bevel, "Gasket"), "Rubber", "by role");
        assert_eq!(mat(&bevel, "Bolt"), "Brass", "a named material stays");
        let bad = src("").replace(r#""z": ["34mm", "60mm"]"#, r#""z": ["34mm", "60mm"], "chamfer": "1mm", "void": true"#);
        let mut m = Model::open(":memory:").unwrap();
        let r = m.define_family_json(&bad).unwrap().unwrap_err();
        assert_eq!(r.path, "/forms/2/chamfer");
    }

    #[test]
    fn a_family_over_the_triangle_cap_is_simplified_in_the_view_only() {
        use ddc_geom::component::Lod;
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let heavy = "family Heavy\ncategory generic\nhost floor\nparam Size length type 1m\ntype \"Std\" Size=1m\nextrude P circle(0, 0, 0.3m) z(0, 1m) grid(30, 20, 1m, 1m)\n";
        let fid = m.load_family(heavy).unwrap();
        let t = m.comp_type_id(fid, "Std").unwrap().unwrap();
        m.add_component(&crate::CompSpec::at(level, t, 0.0, 0.0)).unwrap();
        let cap = ddc_geom::component::look::tri_cap(Lod::Fine);
        let export = m.component_scene(Lod::Fine, None).unwrap();
        assert!(export.simplified.is_empty());
        assert!(export.meshes[0].triangles.len() > cap, "an export keeps the full level");
        let view = m.component_scene_plants(Lod::Fine, Lod::Fine, None).unwrap();
        assert_eq!(view.simplified, ["Heavy"], "the view says which family it simplified");
        assert!(view.meshes[0].triangles.len() <= cap);
    }

    #[test]
    fn placed_bolts_of_one_type_share_one_mesh() {
        use ddc_geom::component::Lod;
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let bolt = "family Bolt\ncategory generic\nhost floor\nparam P length type 2mm\ntype \"Std\" P=2mm\n\
            sweep Rod poly(4mm, 0, 5mm, P / 2, 4mm, P) helix(P) z(0, 40mm) core(4mm)\n\
            extrude Head ngon(0, 0, 17mm, 6) z(-6mm, 1mm)\ngroup Body parts(Rod, Head) union\n";
        let fid = m.load_family(bolt).unwrap();
        let t = m.comp_type_id(fid, "Std").unwrap().unwrap();
        for k in 0..50 {
            m.add_component(&crate::CompSpec::at(level, t, k as f64 * 0.1, 0.0)).unwrap();
        }
        let view = m.component_scene_plants(Lod::Fine, Lod::Fine, None).unwrap();
        assert_eq!(view.meshes.len(), 1, "fifty bolts, one mesh");
        assert!(view.meshes[0].triangles.len() > 1000 && view.simplified.is_empty());
    }
}

#[cfg(test)]
#[path = "family_define_nest_tests.rs"]
mod nest_tests;
