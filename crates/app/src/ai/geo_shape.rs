// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tolerant reading of `create_geometry` operations. Models send lengths as plain numbers or
//! "300 mm", points as `[x, y, z]` or "0 m, 0 m, 10 m", a form as a name with its fields beside
//! it, a missing frame. All of these have one meaning, so they are turned into the strict wire
//! shape of `ddc_ops::GeoOp` before it is parsed. Metres are the unit of a bare number.

use serde_json::{json, Map, Value as J};

pub use ddc_ai::catalog::{GEO_OP_EXAMPLE as EXAMPLE, GEO_OP_SHORT as SHORT};


/// Names a number or text stands for as a length in these operations.
pub(super) const LEN_KEYS: [&str; 22] = [
    "w", "h", "b", "t", "tw", "tf", "r", "r_out", "r_in", "start", "end", "thickness", "span",
    "rise", "radius", "oculus", "lx", "ly", "width", "depth", "node", "glass",
];
pub(super) const POINT_KEYS: [&str; 7] = ["origin", "axis_a", "axis_b", "center", "corner", "near", "to"];
/// Names that are a point in one operation and something else in another: a point is read only
/// where one is written.
pub(super) const MIXED_KEYS: [&str; 3] = ["a", "at", "vertex"];
/// Fields that belong to a form when it was named beside them.
const FORM_FIELDS: [&str; 12] = [
    "profile", "frame", "start", "end", "height", "length", "origin", "path", "sections", "axis_a",
    "axis_b", "angle",
];

fn unit_factor(u: &str) -> Option<f64> {
    ddc_ui::numparse::metres_per(u)
}

/// A length in metres from a number or text such as "12", "12 m", "300 mm", "3,5 m", "5'6\"",
/// "٣٫٥ متر" or "3.5米"; a bare number is metres.
fn metres_of_text(s: &str) -> Option<f64> {
    ddc_ui::numparse::length_m(s)
}

/// Metres of a length given as a number, text or `{v, unit}`.
fn metres(x: &J) -> Option<f64> {
    match x {
        J::Number(n) => n.as_f64(),
        J::String(s) => metres_of_text(s),
        J::Object(o) => {
            let v = o.get("v")?.as_f64()?;
            let k = match o.get("unit") {
                None | Some(J::Null) => 1.0,
                Some(u) => unit_factor(u.as_str()?)?,
            };
            Some(v * k)
        }
        _ => None,
    }
}

fn len(m: f64) -> J {
    json!({"v": m, "unit": "m"})
}

/// Three or two coordinates (metres) of a point: `[x, y, z]`, `{x, y, z}` with plain, text or
/// `{v, unit}` components, or "x, y, z".
fn coords(x: &J) -> Option<Vec<f64>> {
    match x {
        J::Array(a) if a.len() == 2 || a.len() == 3 => a.iter().map(metres).collect(),
        J::String(s) => {
            let s = s.replace(['\u{60c}', '\u{3001}'], ",").replace('\u{61b}', ";");
            let parts: Vec<&str> = if s.contains(';') {
                s.split(';').collect()
            } else if s.contains(',') {
                s.split(',').collect()
            } else {
                s.split_whitespace().collect()
            };
            if parts.len() == 2 || parts.len() == 3 {
                parts.iter().map(|p| metres_of_text(p)).collect()
            } else {
                None
            }
        }
        J::Object(o) if o.contains_key("x") && o.contains_key("y") => {
            let unit = o.get("unit").and_then(J::as_str).and_then(unit_factor).unwrap_or(1.0);
            let part = |k: &str| match o.get(k) {
                None => Some(0.0),
                // a bare component is in the point's own unit, a text or {v, unit} one in its own
                Some(J::Number(n)) => n.as_f64().map(|v| v * unit),
                Some(c) => metres(c),
            };
            let mut v = vec![part("x")?, part("y")?];
            if o.contains_key("z") {
                v.push(part("z")?);
            }
            Some(v)
        }
        _ => None,
    }
}

fn p3(x: &J) -> Option<J> {
    let c = coords(x)?;
    let z = c.get(2).copied().unwrap_or(0.0);
    Some(json!({"x": c[0], "y": c[1], "z": z, "unit": "m"}))
}

/// Written as a point: three numbers, or an object with x and y. Never a length.
fn is_point(x: &J) -> bool {
    match x {
        J::Array(a) => a.len() == 3,
        J::Object(o) => o.contains_key("x") && o.contains_key("y"),
        _ => false,
    }
}

fn p2_or_p3(x: &J) -> Option<J> {
    let c = coords(x)?;
    Some(match c.get(2) {
        Some(z) => json!({"x": c[0], "y": c[1], "z": z, "unit": "m"}),
        None => json!({"x": c[0], "y": c[1], "unit": "m"}),
    })
}

fn dir(x: &J) -> Option<J> {
    let c = match x {
        J::Array(a) if a.len() == 3 => a.iter().map(J::as_f64).collect::<Option<Vec<_>>>()?,
        J::Object(o) => ["x", "y", "z"]
            .iter()
            .map(|k| o.get(*k).and_then(J::as_f64))
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    Some(json!({"x": c[0], "y": c[1], "z": c[2]}))
}

/// The level of an operation: an id, "level:3" or a name.
fn level(x: &J) -> Option<J> {
    let id = match x {
        J::Number(n) => n.as_i64(),
        J::String(s) => s.trim().trim_start_matches("level:").parse().ok(),
        // the field says it is a level, so the category may be left out
        J::Object(o) if o.get("cat").is_none_or(J::is_null) => {
            if let Some(n) = o.get("name").and_then(J::as_str) {
                return Some(json!({"by": "name", "cat": "level", "name": n}));
            }
            return o.get("id").filter(|i| !i.is_object()).and_then(level);
        }
        _ => None,
    };
    match (id, x) {
        (Some(id), _) => Some(json!({"by": "id", "cat": "level", "id": id})),
        (None, J::String(s)) => Some(json!({"by": "name", "cat": "level", "name": s})),
        _ => None,
    }
}

fn frame(o: &mut Map<String, J>) {
    if let Some(p) = o.get("origin").and_then(p3) {
        o.insert("origin".into(), p);
    }
    for (k, d) in [("x", json!({"x": 1, "y": 0, "z": 0})), ("z", json!({"x": 0, "y": 0, "z": 1}))] {
        let v = o.get(k).and_then(dir).unwrap_or(d);
        o.insert(k.into(), v);
    }
    o.entry("origin").or_insert_with(|| json!({"x": 0, "y": 0, "z": 0, "unit": "m"}));
}

/// A section name with its sizes in the strict shape: `circle` with a diameter, a round or
/// rectangular hollow section by outside size and wall.
fn profile(o: &mut Map<String, J>) {
    let shape = o.get("shape").and_then(J::as_str).unwrap_or_default().to_lowercase();
    let get = |o: &Map<String, J>, k: &str| o.get(k).and_then(metres);
    match shape.as_str() {
        "rectangle" | "square" => {
            o.insert("shape".into(), json!("rect"));
            let side = get(o, "side").or_else(|| get(o, "w")).or_else(|| get(o, "b"));
            if shape == "square" {
                if let Some(s) = side {
                    o.insert("w".into(), len(s));
                    o.insert("h".into(), len(s));
                }
            }
            o.remove("side");
        }
        "circle" | "round" => {
            o.insert("shape".into(), json!("circle"));
            if let Some(d) = get(o, "d").or_else(|| get(o, "diameter")) {
                o.insert("r".into(), len(d / 2.0));
            }
            o.remove("d");
            o.remove("diameter");
        }
        "chs" | "pipe" | "ring" if o.contains_key("d") || o.contains_key("diameter") => {
            let d = get(o, "d").or_else(|| get(o, "diameter")).unwrap_or(0.0);
            let t = get(o, "t").or_else(|| get(o, "wall")).unwrap_or(0.0);
            *o = Map::from_iter([
                ("shape".to_string(), json!("ring")),
                ("r_out".to_string(), len(d / 2.0)),
                ("r_in".to_string(), len((d / 2.0 - t).max(0.0))),
            ]);
        }
        "rhs" | "shs" | "tube" => {
            let w = get(o, "w").or_else(|| get(o, "b"));
            let h = get(o, "h").or_else(|| w);
            if let (Some(w), Some(h)) = (w, h) {
                o.insert("w".into(), len(w));
                o.insert("h".into(), len(h));
                o.remove("b");
            }
            o.insert("shape".into(), json!("tube"));
        }
        _ => {}
    }
}

/// A form object: its kind from what it holds, the height as an end, a frame at the origin.
fn form(o: &mut Map<String, J>) {
    if !o.contains_key("kind") {
        let kind = if o.contains_key("sections") {
            "loft"
        } else if o.contains_key("axis_a") {
            "revolve"
        } else if o.contains_key("path") && o.contains_key("profile") {
            "sweep"
        } else {
            "extrude"
        };
        o.insert("kind".into(), json!(kind));
    }
    if o.get("kind").and_then(J::as_str) != Some("extrude") {
        return;
    }
    // origin beside the form is the frame's origin
    if let Some(p) = o.remove("origin") {
        let f = o.entry("frame").or_insert_with(|| json!({}));
        if let Some(fo) = f.as_object_mut() {
            fo.entry("origin").or_insert(p);
        }
    }
    let h = ["height", "length"].iter().find_map(|k| o.remove(*k));
    if let Some(h) = h.as_ref().and_then(metres) {
        let start = o.get("start").and_then(metres).unwrap_or(0.0);
        o.insert("start".into(), len(start));
        o.insert("end".into(), len(start + h));
    }
    o.entry("start").or_insert_with(|| len(0.0));
    let f = o.entry("frame").or_insert_with(|| json!({}));
    if !f.is_object() {
        *f = json!({});
    }
}

/// Every point of a list, or of a list of lists.
fn points(v: &mut J) {
    for x in v.as_array_mut().into_iter().flatten() {
        let nested = x.as_array().is_some_and(|a| a.iter().any(|y| y.is_array() || y.is_object()));
        if nested {
            points(x);
        } else if let Some(n) = p2_or_p3(x) {
            *x = n;
        }
    }
}

fn walk(v: &mut J) {
    match v {
        J::Array(a) => a.iter_mut().for_each(walk),
        J::Object(o) => {
            for (k, x) in o.iter_mut() {
                match k.as_str() {
                    "level" => {
                        if let Some(l) = level(x) {
                            *x = l;
                        }
                    }
                    "profile" | "section" => {
                        if let Some(po) = x.as_object_mut() {
                            if po.contains_key("shape") {
                                profile(po);
                            }
                        }
                    }
                    "frame" => {
                        if let Some(fo) = x.as_object_mut() {
                            frame(fo);
                        }
                    }
                    "form" => {
                        if let Some(fo) = x.as_object_mut() {
                            form(fo);
                        }
                    }
                    "pts" => {
                        if let Some(a) = x.as_array_mut() {
                            for p in a {
                                if let Some(n) = p2_or_p3(p) {
                                    *p = n;
                                }
                            }
                        }
                    }
                    "outline" | "openings" => points(x),
                    k if POINT_KEYS.contains(&k) => {
                        if let Some(n) = p3(x) {
                            *x = n;
                        }
                    }
                    // the ends of a member and of a vault share their names with lengths
                    k if (MIXED_KEYS.contains(&k) || LEN_KEYS.contains(&k)) && is_point(x) => {
                        if let Some(n) = p3(x) {
                            *x = n;
                        }
                    }
                    k if LEN_KEYS.contains(&k) => {
                        // `{v, unit}` is already strict; a bare `{v}` is metres
                        let strict = x.get("unit").is_some_and(J::is_string);
                        if !strict && (!x.is_object() || x.get("v").is_some()) {
                            if let Some(m) = metres(x) {
                                *x = len(m);
                            }
                        }
                    }
                    _ => {}
                }
                walk(x);
            }
        }
        _ => {}
    }
}

/// An operation in the strict wire shape, whichever way it was written.
pub fn normalize(op: &mut J) {
    let Some(o) = op.as_object_mut() else {
        return;
    };
    // a pattern keeps its own strict shape (`geo_args` leaves it alone too), its spacing apart
    if o.get("op").and_then(J::as_str) == Some("pattern") {
        if let Some(p) = o.get_mut("pattern").and_then(J::as_object_mut) {
            spacing(p);
        }
        return;
    }
    // `form` named as text with its fields beside it
    if let Some(kind) = o.get("form").and_then(J::as_str).map(str::to_string) {
        let mut f = Map::new();
        f.insert("kind".into(), json!(kind));
        for k in FORM_FIELDS {
            if let Some(x) = o.remove(k) {
                f.insert(k.into(), x);
            }
        }
        o.insert("form".into(), J::Object(f));
    } else if !o.contains_key("form") && matches!(o.get("action").and_then(J::as_str), Some("solid" | "mass")) {
        // the form's fields straight on the operation
        let mut f = Map::new();
        for k in FORM_FIELDS {
            if let Some(x) = o.remove(k) {
                f.insert(k.into(), x);
            }
        }
        if f.contains_key("profile") || f.contains_key("sections") {
            o.insert("form".into(), J::Object(f));
        } else {
            o.extend(f);
        }
    }
    if o.get("action").and_then(J::as_str) == Some("boolean") {
        o.entry("keep_tool").or_insert(json!(false));
    }
    walk(op);
}

/// The spacing of a copied pattern also as a length alone (`0.14`, `"140 mm"`: the step), or
/// with its `by` left out.
fn spacing(p: &mut Map<String, J>) {
    let along = p.get("kind").and_then(J::as_str) == Some("along_curve");
    let Some(s) = p.get_mut("spacing") else { return };
    if let Some(m) = metres(s) {
        *s = if along { len(m) } else { json!({"by": "step", "d": len(m)}) };
        return;
    }
    let Some(o) = s.as_object_mut() else { return };
    for (key, by) in [("d", "step"), ("total", "fit")] {
        if let Some(m) = o.get(key).and_then(metres) {
            o.insert(key.into(), len(m));
            o.entry("by").or_insert_with(|| json!(by));
        }
    }
}

/// A refusal that names the expected form and shows one whole operation.
pub fn refusal(i: usize, e: &str) -> String {
    let copies = if e.contains("Spacing") || e.contains("`by`") || e.contains("pattern") {
        ". Copies: {\"op\": \"pattern\", \"source\": [{\"by\": \"new\", \"slot\": 0}], \"pattern\": {\"kind\": \"linear\", \"count\": 5, \"dir\": [1, 0, 0], \"spacing\": 0.14}}"
    } else {
        ""
    };
    format!(
        "ops[{i}]: {e}. Expected one object per operation, e.g. {EXAMPLE}. Short forms are \
         read too: {SHORT}. Lengths are metres as numbers or text with a unit (\"300 mm\"), \
         points are [x, y, z] or {{x, y, z}}, form.kind is extrude, revolve, sweep or loft{copies}"
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pattern_spacing_may_be_a_length_alone() {
        for s in [json!(0.14), json!("140 mm"), json!({"d": 0.14}), json!({"by": "step", "d": 0.14})] {
            let mut p = json!({"op": "pattern", "pattern": {"kind": "linear", "count": 5, "dir": [1, 0, 0], "spacing": s}});
            normalize(&mut p);
            assert_eq!(p["pattern"]["spacing"], json!({"by": "step", "d": {"v": 0.14, "unit": "m"}}), "{s}");
        }
    }

    #[test]
    fn a_pattern_is_left_as_written() {
        let mut p = json!({"op": "pattern", "count": 3, "origin": [1, 2, 3], "w": "300 mm"});
        let before = p.clone();
        normalize(&mut p);
        assert_eq!(p, before);
        // any other operation is still read tolerantly
        let mut s = json!({"op": "solid", "origin": [0, 0, 0]});
        normalize(&mut s);
        assert_ne!(s, json!({"op": "solid", "origin": [0, 0, 0]}));
    }

    use super::*;
    use crate::ai::geo_tools::geo_ops;

    fn same(natural: J) {
        let want = geo_ops(1, &[serde_json::from_str(EXAMPLE).unwrap()]).unwrap();
        let got = geo_ops(1, &[natural.clone()]).unwrap_or_else(|e| panic!("{natural}: {e}"));
        assert_eq!(format!("{got:?}"), format!("{want:?}"), "{natural}");
    }

    fn col() -> J {
        json!({"action": "solid", "form": {"kind": "extrude",
            "profile": {"shape": "rect", "w": 0.3, "h": 0.3}, "start": 0, "end": 10},
            "name": "column"})
    }

    #[test]
    fn the_tool_description_shows_the_shapes_the_parser_reads() {
        let d = ddc_ai::catalog::find("create_geometry").unwrap().input.to_owned();
        let text = (d)().to_json().to_string();
        // the schema names the forms and points to the long text; the point syntax is in help
        assert!(text.contains("extrude") && text.contains("help field_notes"), "{text}");
        let mut loaded = std::collections::BTreeSet::new();
        let notes = ddc_ai::toolset::meta_call(
            ddc_ai::toolset::HELP,
            Some(&json!({"topic": "field_notes"})),
            ddc_ai::Mode::Propose,
            true,
            &mut loaded,
        )
        .text;
        assert!(notes.contains("[x, y, z]") && notes.contains("extrude"), "{notes}");
    }

    #[test]
    fn the_strict_example_is_itself() {
        let ex: J = serde_json::from_str(EXAMPLE).unwrap();
        let s = format!("{:?}", geo_ops(1, &[ex]).unwrap());
        assert!(s.contains("Extrude") && s.contains("10.0"), "{s}");
        assert!((metres_of_text("300 mm").unwrap() - 0.3).abs() < 1e-12);
        assert_eq!(metres_of_text("2.5"), Some(2.5));
        assert_eq!(metres_of_text("two"), None);
        assert!(geo_ops(1, &[serde_json::from_str(SHORT).unwrap()]).is_ok());
    }

    #[test]
    fn lengths_and_points_in_text_read_in_every_language() {
        for (t, m) in [
            ("3,5 m", 3.5),
            ("\u{663}\u{66b}\u{665} \u{645}\u{62a}\u{631}", 3.5),
            ("3.5\u{7c73}", 3.5),
            ("350\u{30df}\u{30ea}", 0.35),
            ("\u{969}\u{96b}\u{966} \u{92e}\u{93f}\u{92e}\u{940}", 0.35),
            ("2,4 \u{43c}", 2.4),
            ("5'6\"", 1.6764),
            ("2 Fu\u{df} 6 Zoll", 0.762),
            ("12 pouces", 0.3048),
        ] {
            assert!(metres_of_text(t).is_some_and(|v| (v - m).abs() < 1e-9), "{t}: {:?}", metres_of_text(t));
        }
        assert_eq!(coords(&json!("3,5; 2,0; 1")), Some(vec![3.5, 2.0, 1.0]));
        assert_eq!(coords(&json!("\u{663}\u{66b}\u{665}\u{61b} \u{662}")), Some(vec![3.5, 2.0]));
        assert_eq!(coords(&json!("1,2,3")), Some(vec![1.0, 2.0, 3.0]));
        assert_eq!(metres(&json!({"v": 2, "unit": "\u{645}\u{62a}\u{631}"})), Some(2.0));
        assert!(metres(&json!({"v": 30, "unit": "\u{5398}\u{7c73}"})).is_some_and(|v| (v - 0.3).abs() < 1e-12));
    }

    #[test]
    fn plain_numbers_text_and_arrays_mean_the_same_as_the_strict_shape() {
        same(col());
        same(json!({"action": "solid", "name": "column", "form": {
            "profile": {"shape": "rect", "w": "0.3 m", "h": "0.3"}, "start": "0 m", "end": "10 m"}}));
        // the form named as text, its fields beside it, a height instead of an end
        same(json!({"action": "solid", "form": "extrude", "name": "column",
            "profile": {"shape": "rect", "w": 0.3, "h": 0.3}, "height": 10}));
        // an origin as text or as an array, directions as arrays
        same(json!({"action": "solid", "name": "column", "form": {"kind": "extrude",
            "profile": {"shape": "rect", "w": 0.3, "h": 0.3},
            "frame": {"origin": "0 m, 0 m, 0 m", "x": [1, 0, 0], "z": [0, 0, 1]},
            "start": 0.0, "end": 10.0}}));
        same(json!({"action": "solid", "name": "column", "form": {"kind": "extrude",
            "profile": {"shape": "rect", "w": 0.3, "h": 0.3},
            "frame": {"origin": {"x": {"v": 0, "unit": "m"}, "y": 0, "z": 0}},
            "start": 0, "end": 10}}));
    }

    #[test]
    fn the_form_fields_may_sit_on_the_operation() {
        same(json!({"action": "solid", "name": "column",
            "profile": {"shape": "rect", "w": 0.3, "h": 0.3}, "origin": [0, 0, 0], "height": 10}));
    }

    #[test]
    fn a_hollow_section_by_diameter_and_wall_is_a_ring() {
        let op = json!({"action": "solid", "name": "diag", "form": {
            "profile": {"shape": "chs", "d": 0.508, "t": 0.02}, "height": 6}});
        let ops = geo_ops(1, &[op]).unwrap();
        let s = format!("{ops:?}");
        assert!(s.contains("Ring"), "{s}");
    }

    #[test]
    fn a_level_by_id_text_or_name() {
        for (l, want) in [(json!(2), "2"), (json!("level:2"), "2"), (json!("2"), "2")] {
            let mut op = col();
            op["level"] = l;
            let s = format!("{:?}", geo_ops(1, &[op]).unwrap());
            assert!(s.contains(want), "{s}");
        }
        let mut op = col();
        op["level"] = json!("Ground");
        assert!(format!("{:?}", geo_ops(1, &[op]).unwrap()).contains("Ground"));
    }

    #[test]
    fn res_member_ends_are_points_in_every_spelling() {
        let op = |a: J, b: J| json!({"action": "member", "start": a, "end": b, "section": "CHS 88.9x5", "role": "brace"});
        let wire = |x: f64, z: f64| json!({"x": x, "y": 0.0, "z": z, "unit": "m"});
        let want = format!("{:?}", geo_ops(1, &[op(wire(0.0, 3.0), wire(5.0, 4.2))]).unwrap());
        for o in [
            op(json!([0, 0, 3]), json!([5, 0, 4.2])),
            op(json!(["0 m", 0, "3 m"]), json!(["5 m", "0", "4200 mm"])),
            op(json!({"x": 0, "y": 0, "z": 3}), json!({"x": 5, "y": 0, "z": 4.2})),
        ] {
            let got = geo_ops(1, &[o.clone()]).unwrap_or_else(|e| panic!("{o}: {e}"));
            assert_eq!(format!("{got:?}"), want, "{o}");
        }
        // two numbers are no end of a member, and an extrusion still runs from length to length
        assert!(geo_ops(1, &[op(json!([0, 0]), json!([5, 0]))]).is_err());
        same(col());
        let mut wrong = col();
        wrong["form"]["start"] = json!([0, 0, 0]);
        assert!(geo_ops(1, &[wrong]).is_err());
    }

    #[test]
    fn res_vault_and_plate_points_need_no_unit() {
        let vault = json!({"action": "freeform", "surface": {"by": "vault", "a": [0, 0, 0], "b": [10, 0, 0], "span": 6, "rise": 2}});
        let mut plain = vault.clone();
        walk(&mut plain);
        assert_eq!(plain["surface"]["a"], json!({"x": 0.0, "y": 0.0, "z": 0.0, "unit": "m"}));
        assert_eq!(plain["surface"]["b"], json!({"x": 10.0, "y": 0.0, "z": 0.0, "unit": "m"}));
        let mut plate = json!({"outline": [[0, 0, 3], [4, 0, 3], [4, 2, 3]], "openings": [[[1, 1, 3], [2, 1, 3], [2, 1.5, 3]]]});
        walk(&mut plate);
        assert_eq!(plate["outline"][1], json!({"x": 4.0, "y": 0.0, "z": 3.0, "unit": "m"}));
        assert_eq!(plate["openings"][0][2], json!({"x": 2.0, "y": 1.5, "z": 3.0, "unit": "m"}));
        // a section's width and a boolean's operand keep their meaning
        let mut other = json!({"b": 0.2, "a": "solid:3"});
        walk(&mut other);
        assert_eq!(other, json!({"b": {"v": 0.2, "unit": "m"}, "a": "solid:3"}));
    }

    #[test]
    fn res_level_object_needs_no_category() {
        for l in [json!({"id": 2}), json!({"id": "2"}), json!({"by": "id", "id": 2}), json!({"name": "Ground"})] {
            let mut op = col();
            op["level"] = l.clone();
            let mut strict = col();
            strict["level"] = match l.get("name") {
                Some(n) => json!({"by": "name", "cat": "level", "name": n}),
                None => json!({"by": "id", "cat": "level", "id": 2}),
            };
            let got = geo_ops(1, &[op]).unwrap_or_else(|e| panic!("{l}: {e}"));
            assert_eq!(format!("{got:?}"), format!("{:?}", geo_ops(1, &[strict]).unwrap()), "{l}");
        }
        let mut op = col();
        op["level"] = json!({"id": {"id": {"id": 1}}});
        assert!(geo_ops(1, &[op]).is_err());
    }

    #[test]
    fn a_refusal_names_the_expected_shape_with_an_example() {
        let e = geo_ops(1, &[json!({"action": "solid", "form": {"kind": "extrude", "wat": 1}})])
            .unwrap_err();
        assert!(e.contains("ops[0]") && e.contains("\"kind\":\"extrude\"") && e.contains("[x, y, z]"), "{e}");
    }

    /// Every length read here, written in `unit` with the op's `unit` and in metres without.
    fn in_unit(v: &J, unit: &str, per: f64) -> J {
        match v {
            J::Number(n) => json!(n.as_f64().unwrap() / per),
            J::String(s) if s.starts_with('#') => json!(s[1..].parse::<f64>().unwrap()),
            J::Array(a) => J::Array(a.iter().map(|x| in_unit(x, unit, per)).collect()),
            J::Object(o) => J::Object(o.iter().map(|(k, x)| (k.clone(), in_unit(x, unit, per))).collect()),
            other => other.clone(),
        }
    }

    /// Every `{v, unit}` and point of a parsed op in metres, rounded.
    fn metric(v: &J) -> J {
        let m = |x: &J, k: f64| json!((x.as_f64().unwrap() * k * 1e6).round() / 1e6);
        match v {
            J::Array(a) => J::Array(a.iter().map(metric).collect()),
            J::Object(o) => {
                let k = o.get("unit").and_then(J::as_str).and_then(unit_factor);
                J::Object(
                    o.iter()
                        .map(|(key, x)| match k {
                            Some(k) if matches!(key.as_str(), "v" | "x" | "y" | "z") => (key.clone(), m(x, k)),
                            Some(_) if key == "unit" => (key.clone(), json!("m")),
                            _ => (key.clone(), metric(x)),
                        })
                        .collect(),
                )
            }
            other => other.clone(),
        }
    }

    fn ops_in_metres(op: &J) -> J {
        let ops = geo_ops(1, &[op.clone()]).unwrap_or_else(|e| panic!("{op}: {e}"));
        metric(&serde_json::to_value(ops).unwrap())
    }

    #[test]
    fn an_op_unit_reaches_every_length_of_every_shape() {
        let solid = |profile: J| json!({"action": "solid", "form": {"kind": "extrude", "profile": profile,
            "start": 0.5, "end": 2.5, "frame": {"origin": [1, 2, 3]}}});
        let sect = |shape: &str| json!({"shape": shape, "h": 0.4, "b": 0.2, "tw": 0.01, "tf": 0.02});
        let square = [[0, 0], [2, 0], [2, 1]];
        let mut cases: Vec<J> = [
            json!({"shape": "rect", "w": 0.3, "h": 0.5}),
            json!({"shape": "rectangle", "w": 0.3, "h": 0.5}),
            json!({"shape": "square", "side": 0.3}),
            json!({"shape": "circle", "r": 0.2}),
            json!({"shape": "circle", "d": 0.4}),
            json!({"shape": "round", "diameter": 0.4}),
            json!({"shape": "ring", "r_out": 0.2, "r_in": 0.15}),
            json!({"shape": "pipe", "d": 0.4, "t": 0.02}),
            json!({"shape": "chs", "diameter": 0.4, "wall": 0.02}),
            json!({"shape": "tube", "w": 0.3, "h": 0.2, "t": 0.01}),
            json!({"shape": "rhs", "b": 0.3, "h": 0.2, "t": 0.01}),
            json!({"shape": "shs", "w": 0.3, "t": 0.01}),
            sect("i"),
            sect("h"),
            sect("c"),
            sect("t"),
            json!({"shape": "l", "h": 0.4, "b": 0.2, "t": 0.02}),
            json!({"shape": "z", "h": 0.4, "b": 0.2, "t": 0.02}),
            json!({"shape": "polygon", "pts": square}),
            json!({"shape": "polyline", "pts": square, "bulges": [0.5, 0, 0], "closed": true}),
            json!({"shape": "rings", "outer": square, "holes": [[[1, 0.2], [1.5, 0.2], [1.5, 0.5]]]}),
        ]
        .into_iter()
        .map(solid)
        .collect();
        let round = json!({"shape": "circle", "diameter": 0.4});
        cases.extend([
            json!({"action": "solid", "form": {"profile": round, "height": 2.5, "origin": [1, 2, 3]}}),
            json!({"action": "solid", "profile": round, "start": 0.5, "length": 2.5}),
            json!({"action": "solid", "form": "extrude", "profile": round, "start": 0.5, "end": 2.5}),
            json!({"action": "solid", "form": {"kind": "sweep", "profile": round,
                "path": {"kind": "polyline", "pts": [[0, 0, 0], [0, 2, 3]], "bulges": [], "closed": false}}}),
            json!({"action": "solid", "form": {"kind": "revolve", "profile": round, "frame": {"origin": [0, 0, 0]},
                "axis_a": [1, 0, 0], "axis_b": [1, 0, 2], "angle": {"v": 90, "unit": "deg"}}}),
            json!({"action": "member", "section": "CHS 88.9x5", "role": "brace", "start": [0, 0, 3], "end": [5, 0, 4]}),
            json!({"action": "freeform", "thickness": 0.05, "surface": {"by": "vault", "a": [0, 0, 3],
                "b": [10, 0, 3], "span": 6, "rise": 2}}),
        ]);
        // "#..." stays a number: factors and bulges are no lengths
        let keep = |mut c: J| {
            if c["form"]["profile"]["bulges"].is_array() {
                c["form"]["profile"]["bulges"] = json!(["#0.5", "#0", "#0"]);
            }
            c
        };
        let flat = json!({"action": "member", "unit": "mm", "section": "CHS 88.9x5", "role": "brace",
            "start": [0, 0], "end": [5000, 0]});
        assert!(geo_ops(1, &[flat]).is_err());
        let mut turned = col();
        turned["unit"] = json!("deg");
        assert!(geo_ops(1, &[turned]).is_ok());
        for case in cases {
            let mut plain = in_unit(&keep(case.clone()), "m", 1.0);
            if case["form"]["angle"].is_object() {
                plain["form"]["angle"] = case["form"]["angle"].clone();
            }
            plain["unit"] = json!("m");
            let want = ops_in_metres(&plain);
            for (unit, per) in [("mm", 0.001), ("cm", 0.01), ("m", 1.0), ("ft", 0.3048)] {
                let mut op = in_unit(&keep(case.clone()), unit, per);
                if case["form"]["angle"].is_object() {
                    op["form"]["angle"] = case["form"]["angle"].clone();
                }
                op["unit"] = json!(unit);
                assert_eq!(ops_in_metres(&op), want, "{op}");
            }
        }
    }
}
