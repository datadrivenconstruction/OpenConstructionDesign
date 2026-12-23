// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The section of a new member type as a model may write it: the section text itself, a
//! catalogue name, or a shape word with its sizes as fields.

use super::fmt;
use ddc_model::MemberShape;
use serde_json::Value as J;

pub(super) const FORMS: &str = "a catalogue name such as HEA 200, or text in metres: rect b h, circ d, i h b tw tf, c h b tw tf, l h b t, t h b tw tf, pipe d t, tube h b t (rect 0.3 0.3); or a shape word with the same sizes as fields";

/// No section is larger: a bigger number is a size in millimetres.
const MAX_SIZE: f64 = ddc_ai::limits::SECTION_SIZE.f();

fn key(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn named(s: &str) -> Option<MemberShape> {
    let k = key(s);
    ddc_geom::member::catalog()
        .into_iter()
        .find(|c| key(c.0) == k)
        .map(|c| c.1)
}

/// A type name that starts with a catalogue section, `HEB 300 column`: that section. The longest
/// match wins, so `HEA 1000` is not read as `HEA 100`.
fn named_in(name: &str) -> Option<MemberShape> {
    let words: Vec<&str> = name.split_whitespace().collect();
    (1..=words.len().min(3))
        .rev()
        .find_map(|n| named(&words[..n].join(" ")))
}

fn size(f: &J, names: &[&str]) -> Result<String, String> {
    let v = names.iter().find_map(|n| f.get(*n).and_then(J::as_f64));
    let v = v
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("the section needs {}; {FORMS}", names[0]))?;
    if v <= 0.0 || v > MAX_SIZE {
        return Err(format!(
            "{} = {v}: section sizes are metres, above 0 and at most {MAX_SIZE}",
            names[0]
        ));
    }
    Ok(v.to_string())
}

fn from_fields(word: &str, f: &J) -> Option<Result<String, String>> {
    const H: &[&str] = &["h", "height", "depth"];
    const B: &[&str] = &["b", "width"];
    const TW: &[&str] = &["tw", "web"];
    const TF: &[&str] = &["tf", "flange"];
    const T: &[&str] = &["t", "thickness"];
    const D: &[&str] = &["d", "diameter"];
    let (kind, sizes): (&str, &[&[&str]]) = match word {
        "rect" | "rectangle" | "rectangular" => ("rect", &[B, H]),
        "circ" | "circle" | "round" => ("circ", &[D]),
        "i" | "h" => ("i", &[H, B, TW, TF]),
        "c" | "u" | "channel" => ("c", &[H, B, TW, TF]),
        "l" | "angle" => ("l", &[H, B, T]),
        "t" | "tee" => ("t", &[H, B, TW, TF]),
        "pipe" => ("pipe", &[D, T]),
        "tube" => ("tube", &[H, B, T]),
        _ => return None,
    };
    let v: Result<Vec<String>, String> = sizes.iter().map(|n| size(f, n)).collect();
    Some(v.map(|v| format!("{kind} {}", v.join(" "))))
}

/// `H 0.2 0.2 0.009 0.015` as one text. `H` sections are written width first or height first, so
/// only equal sides have one meaning; otherwise both readings are offered.
fn h_text(s: &str) -> Option<Result<String, String>> {
    let mut it = s.split_whitespace();
    if !it.next()?.eq_ignore_ascii_case("h") {
        return None;
    }
    let v: Vec<f64> = it.map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [p, q, tw, tf] = v[..] else { return None };
    if let Some(bad) = v
        .iter()
        .find(|x| !x.is_finite() || **x <= 0.0 || **x > MAX_SIZE)
    {
        return Some(Err(format!(
            "{bad}: section sizes are metres, above 0 and at most {MAX_SIZE}"
        )));
    }
    if p == q {
        return Some(Ok(format!("i {p} {q} {tw} {tf}")));
    }
    Some(Err(format!(
        "bad shape: {}: height or width first is not clear; give i h b tw tf, so i {p} {q} {tw} {tf} (height {p}) or i {q} {p} {tw} {tf} (height {q})",
        fmt::text(s)
    )))
}

const EXAMPLES: &str = "give e.g. HEA 200 | rect 0.3 0.3 | i 0.3 0.3 0.01 0.015 | circ 0.4";

/// (shape word, sizes needed, example) for every shape the text form knows.
const KINDS: &[(&[&str], usize, &str)] = &[
    (&["rect", "rectangle", "rectangular"], 2, "rect 0.3 0.3"),
    (&["circ", "circle", "round"], 1, "circ 0.4"),
    (&["i", "h"], 4, "i 0.3 0.3 0.01 0.015"),
    (&["c", "u", "channel"], 4, "c 0.2 0.075 0.006 0.0115"),
    (&["l", "angle"], 3, "l 0.1 0.1 0.01"),
    (&["t", "tee"], 4, "t 0.1 0.1 0.006 0.01"),
    (&["pipe"], 2, "pipe 0.1 0.005"),
    (&["tube"], 3, "tube 0.1 0.1 0.005"),
];

/// The nearest valid text for a close-but-wrong section: catalogue names of the same family
/// (`HEA` gives `HEA 100`), or the shape word with its sizes (`H 300x300x10x15` gives
/// `i 0.3 0.3 0.01 0.015`; a number above the metre limit is read as millimetres).
fn nearest(s: &str) -> Option<String> {
    let mut it = s
        .split(|c: char| c.is_whitespace() || c == 'x' || c == 'X' || c == '\u{d7}')
        .filter(|w| !w.is_empty());
    let first = it.next()?.to_lowercase();
    let nums: Vec<f64> = it
        .map_while(ddc_model::parse_invariant)
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if let Some(&(_, n, ex)) = KINDS.iter().find(|k| k.0.contains(&first.as_str())) {
        if nums.len() != n {
            return Some(ex.to_string());
        }
        let k = if nums.iter().any(|v| *v > MAX_SIZE) {
            1000.0
        } else {
            1.0
        };
        let sizes: Vec<String> = nums.iter().map(|v| (v / k).to_string()).collect();
        return Some(format!(
            "{} {}",
            ex.split(' ').next().unwrap_or("rect"),
            sizes.join(" ")
        ));
    }
    let same: Vec<&str> = ddc_geom::member::catalog()
        .into_iter()
        .map(|c| c.0)
        .filter(|n| {
            n.split_whitespace()
                .next()
                .is_some_and(|w| w.eq_ignore_ascii_case(&first))
        })
        .take(3)
        .collect();
    (!same.is_empty()).then(|| same.join(", "))
}

/// Canonical section text of `fields`, or why it cannot be read: every refusal says the allowed
/// forms and examples, and the nearest valid text when the input is close to one.
pub(super) fn of(name: &str, f: &J) -> Result<String, String> {
    read(name, f).map_err(|e| {
        let s = f["shape"]
            .as_str()
            .or(f["section"].as_str())
            .map(str::trim)
            .unwrap_or("");
        let mut e = if e.contains("rect b h") {
            e
        } else {
            format!("{e}; allowed: {FORMS}")
        };
        if !e.contains("e.g. ") {
            e = format!("{e} ({EXAMPLES})");
        }
        if let Some(n) = nearest(s) {
            e.push_str(&format!("; did you mean: {n}"));
        }
        e
    })
}

fn read(name: &str, f: &J) -> Result<String, String> {
    let Some(s) = f["shape"].as_str().or(f["section"].as_str()).map(str::trim) else {
        // a type named after a standard section needs no shape besides it
        return named(name)
            .or_else(|| named_in(name))
            .map(|s| s.text())
            .ok_or_else(|| format!("a member type needs a shape: {FORMS}"));
    };
    if let Some(shape) = MemberShape::parse(s).or_else(|| named(s)) {
        return Ok(shape.text());
    }
    if let Some(r) = h_text(s) {
        return r;
    }
    match from_fields(&s.to_lowercase(), f) {
        Some(Ok(t)) => Ok(t),
        // a bare shape word beside a standard section or name means that one
        Some(Err(e)) if !e.contains("metres, above") => f["section"]
            .as_str()
            .and_then(named)
            .or_else(|| named(name))
            .or_else(|| named_in(name))
            .map(|s| s.text())
            .ok_or(e),
        Some(Err(e)) => Err(e),
        None => Err(format!("bad shape: {}; give {FORMS}", fmt::text(s))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn section_text_reads_names_texts_and_fields() {
        let hea = named("HEA 360").unwrap().text();
        for f in [
            json!({"shape": "HEA 360"}),
            json!({"section": "hea360"}),
            json!({"shape": "H", "section": "HEA 360"}),
        ] {
            assert_eq!(of("Column", &f).unwrap(), hea, "{f}");
        }
        assert_eq!(of("HEA 360", &json!({"shape": "H"})).unwrap(), hea);
        assert_eq!(of("HEA 360", &json!({})).unwrap(), hea);
        // UQ steel_office: {"name": "HEB 300 column", "shape": "H"} was refused for want of h
        let heb = named("HEB 300").unwrap().text();
        assert_eq!(of("HEB 300 column", &json!({"shape": "H"})).unwrap(), heb);
        assert_eq!(of("HEB 300 column", &json!({})).unwrap(), heb);
        assert!(of("Column", &json!({"shape": "H"})).is_err());
        assert_eq!(
            of("P", &json!({"shape": "rect 0.1 0.2"})).unwrap(),
            "rect 0.1 0.2"
        );
        let f = json!({"shape": "rect", "width": 0.1, "height": 0.2});
        assert_eq!(of("P", &f).unwrap(), "rect 0.1 0.2");
        let f = json!({"shape": "H", "h": 0.2, "b": 0.2, "tw": 0.009, "tf": 0.015});
        assert_eq!(of("P", &f).unwrap(), "i 0.2 0.2 0.009 0.015");
    }

    #[test]
    fn res_h_text_with_equal_sides_is_read_and_unequal_sides_are_asked() {
        let of = |s: &str| of("P", &json!({"shape": s}));
        for s in ["H 0.2 0.2 0.009 0.015", "h  0.2 0.2 0.009 0.015"] {
            assert_eq!(of(s).unwrap(), "i 0.2 0.2 0.009 0.015");
        }
        let e = of("H 0.3 0.36 0.0125 0.0225").unwrap_err();
        assert!(
            e.contains("i 0.3 0.36 0.0125 0.0225") && e.contains("i 0.36 0.3 0.0125 0.0225"),
            "{e}"
        );
        assert!(of("H 200 200 9 15").unwrap_err().contains("metres, above"));
        for s in [
            "H 0.2 0.2",
            "H 0.2 0.2 a b",
            "H 0.2 0.2 0 0.015",
            "H NaN NaN 0.009 0.015",
        ] {
            assert!(of(s).is_err(), "{s}");
        }
    }

    #[test]
    fn section_text_refuses_guesses_and_says_the_forms() {
        for f in [
            json!({"shape": "blob"}),
            json!({}),
            json!({"shape": "rect"}),
            json!({"shape": "rect", "b": 0.1}),
        ] {
            assert!(of("P", &f).unwrap_err().contains("rect b h"), "{f}");
        }
        let f = json!({"shape": "rect", "b": 100, "h": 200});
        assert!(of("P", &f).unwrap_err().contains("metres, above"));
    }

    #[test]
    fn every_shape_refusal_is_invalid_args_with_forms_examples_and_the_nearest_text() {
        use ddc_ai::registry::{CmdError, ErrorCode};
        let cases = [
            ("H", "i 0.3 0.3 0.01 0.015"),
            ("H 300x300x10x15", "i 0.3 0.3 0.01 0.015"),
            ("H 300 300 10 15", "i 0.3 0.3 0.01 0.015"),
            ("rect", "rect 0.3 0.3"),
            ("rect 300x500", "rect 0.3 0.5"),
            ("HEA", "HEA 200"),
            ("blob", ""),
        ];
        for (shape, near) in cases {
            let e = of("Column", &json!({ "shape": shape })).unwrap_err();
            assert!(
                e.contains("rect b h") && e.contains("give e.g. HEA 200"),
                "{shape}: {e}"
            );
            if !near.is_empty() {
                assert!(e.contains(&format!("did you mean: {near}")), "{shape}: {e}");
            } else {
                assert!(!e.contains("did you mean"), "{shape}: {e}");
            }
            assert_eq!(
                CmdError::from_text(&e).code,
                ErrorCode::InvalidArgs,
                "{shape}: {e}"
            );
        }
    }
}
