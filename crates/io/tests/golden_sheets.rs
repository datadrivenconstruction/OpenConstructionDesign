// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Golden fingerprints of the drawing set: for each reference model, the SVG of every sheet
//! (plans, sections, elevations, schedules) is normalised and hashed, and the labels are counted.
//! A change of any drawn line or label moves a fingerprint. Re-pin with `BLESS=1` only when a
//! change of the drawings is intended.

use ddc_io::sheets::dset_fixture::{building, typical_building, unmarked_building};
use ddc_io::sheets::{plan_drawing_set, print_composed, Ctx, DsetOptions, LengthUnits};
use ddc_model::Model;
use std::collections::BTreeMap;
use std::path::PathBuf;

const PINNED: &str = "tests/data/golden_sheets.tsv";

/// FNV-1a: stable across toolchains, unlike the std hasher.
fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Every number in `s` rounded to a tenth of a millimetre of paper.
fn round_numbers(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (String::new(), 0);
    while i < b.len() {
        let c = b[i];
        let starts = c.is_ascii_digit() || (c == b'-' && i + 1 < b.len() && b[i + 1].is_ascii_digit());
        let glued = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'#' || b[i - 1] == b'_');
        if starts && !glued {
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                j += 1;
            }
            match s[i..j].parse::<f64>() {
                Ok(v) => {
                    let r = (v * 10.0).round() / 10.0;
                    out.push_str(&format!("{}", if r == 0.0 { 0.0 } else { r }));
                }
                Err(_) => out.push_str(&s[i..j]),
            }
            i = j;
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

/// The fingerprint of one sheet's SVG: the hash of its items, rounded and sorted inside each
/// layer group, and the count of the labels.
fn fingerprint(svg: &str) -> (String, usize) {
    let mut groups: Vec<Vec<String>> = vec![];
    let mut labels = 0;
    for line in svg.lines() {
        let l = line.trim();
        if l.starts_with("<g ") {
            groups.push(vec![round_numbers(l)]);
        } else if l.starts_with("<text") {
            labels += 1;
            if let Some(g) = groups.last_mut() {
                g.push(round_numbers(l));
            }
        } else if l.starts_with("<path") || l.starts_with("<polyline") || l.starts_with("<line") || l.starts_with("<image") {
            if let Some(g) = groups.last_mut() {
                g.push(round_numbers(l));
            }
        }
    }
    let mut text = String::new();
    for g in &mut groups {
        g[1..].sort();
        text.push_str(&g.join("\n"));
        text.push('\n');
    }
    (fnv(&text), labels)
}

fn catalog() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for s in [
        include_str!("../../ui/data/i18n/en/dset.json"),
        include_str!("../../ui/data/i18n/en/sheets_issue.json"),
    ] {
        let v: serde_json::Value = serde_json::from_str(s).unwrap();
        for (k, v) in v.as_object().unwrap() {
            out.insert(k.clone(), v.as_str().unwrap_or_default().to_string());
        }
    }
    out
}

/// `model<TAB>sheet<TAB>hash<TAB>labels` for each sheet of the model's drawing set.
fn rows(name: &str, mut m: Model) -> Vec<String> {
    let cat = catalog();
    let text = |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string());
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let mut out = vec![];
    for (id, def) in m.sheets().unwrap() {
        let c = print_composed(&m, id, &ctx).unwrap();
        let svg = ddc_io::svg::write(&c.drawing.to_pdf_sheet(), &ddc_io::svg::Options::default()).unwrap();
        if let Some((y, mo, d)) = ddc_io::sheets::today_local() {
            for t in [format!("{y}-{mo:02}-{d:02}"), format!("{d:02}.{mo:02}.{y}"), format!("{d:02}.{mo:02}.{}", y % 100)] {
                assert!(!svg.contains(&t), "{name} {}: today's date {t} is drawn, so the fingerprint would drift", def.number);
            }
        }
        let (h, n) = fingerprint(&svg);
        if name != "m" {
            let mut layer = String::new();
            let mut n_items = 0;
            for l in svg.lines().map(str::trim) {
                if l.starts_with("<g ") {
                    println!("GOLD {name} {} N {layer} {n_items}", def.number);
                    layer = round_numbers(l);
                    n_items = 0;
                } else if l.starts_with("<text") || l.starts_with("<path") || l.starts_with("<line") || l.starts_with("<poly") || l.starts_with("<image") {
                    n_items += 1;
                    println!("GOLD {name} {} I {} | {}", def.number, layer, fnv(&round_numbers(l)));
                    if l.starts_with("<text") {
                        println!("GOLD {name} {} T {}", def.number, round_numbers(l));
                    }
                }
            }
        }
        out.push(format!("{name}\t{}\t{h}\t{n}", def.number));
    }
    out
}

fn reference() -> Vec<String> {
    let mut all = vec![];
    all.extend(rows("typical3", typical_building(3).unwrap().0));
    all.extend(rows("unmarked1", unmarked_building(1).unwrap().0));
    all.extend(rows("through2", building(2).unwrap().0));
    all
}

#[test]
fn the_drawing_set_of_each_reference_model_matches_its_fingerprints() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(PINNED);
    let now = reference().join("\n") + "\n";
    if std::env::var("BLESS").is_ok_and(|v| v == "1") {
        std::fs::write(&path, &now).unwrap();
        return;
    }
    let pinned = std::fs::read_to_string(&path).expect("tests/data/golden_sheets.tsv: run with BLESS=1 to create it");
    let pinned = pinned.replace("\r\n", "\n");
    if pinned == now {
        panic!("probe: pins hold");
    }
    if pinned != now {
        let (a, b): (Vec<&str>, Vec<&str>) = (pinned.lines().collect(), now.lines().collect());
        let diff: Vec<String> = a
            .iter()
            .zip(&b)
            .filter(|(x, y)| x != y)
            .map(|(x, y)| format!("pinned {x}\n   now {y}"))
            .collect();
        panic!(
            "drawings changed ({} sheets pinned, {} now); BLESS=1 re-pins if intended:\n{}",
            a.len(),
            b.len(),
            diff.join("\n")
        );
    }
}

#[test]
fn a_fingerprint_ignores_order_and_a_hair_of_drift_but_not_a_real_change() {
    let doc = |a: &str, b: &str, t: &str| format!("<svg>\n<g id=\"x\" data-layer=\"x\">\n{a}\n{b}\n{t}\n</g>\n</svg>\n");
    let l1 = "<path d=\"M 10.00 20.00 L 30.00 20.00\" stroke=\"#000000\"/>";
    let l2 = "<path d=\"M 40.00 50.00 L 60.00 50.00\" stroke=\"#000000\"/>";
    let t = "<text x=\"5\" y=\"5\" font-size=\"2.5\">A</text>";
    let base = fingerprint(&doc(l1, l2, t));
    assert_eq!(base, fingerprint(&doc(l2, l1, t)), "order is not a change");
    let drift = "<path d=\"M 10.03 20.00 L 30.00 20.00\" stroke=\"#000000\"/>";
    assert_eq!(base, fingerprint(&doc(drift, l2, t)), "0.03 mm is not a change");
    let moved = "<path d=\"M 10.30 20.00 L 30.00 20.00\" stroke=\"#000000\"/>";
    assert_ne!(base.0, fingerprint(&doc(moved, l2, t)).0, "0.3 mm is a change");
    let other = "<text x=\"5\" y=\"5\" font-size=\"2.5\">B</text>";
    assert_ne!(base.0, fingerprint(&doc(l1, l2, other)).0, "a label is a change");
    assert_eq!(fingerprint(&doc(l1, l2, &format!("{t}\n{t}"))).1, 2);
}

#[test]
fn a_real_change_of_the_model_moves_the_fingerprints() {
    let base = rows("m", typical_building(2).unwrap().0);
    assert_eq!(base, rows("m", typical_building(2).unwrap().0), "the same model draws the same");
    let (mut m, made) = typical_building(2).unwrap();
    let w = ddc_model::WallSpec {
        a: (1.0, 1.0),
        b: (3.0, 1.0),
        level: made.levels[0],
        base_offset: 0.0,
        height: 3.0,
        wall_type: made.wall_type,
        offset0: None,
    };
    m.add_wall(&w).unwrap();
    let changed = rows("m", m);
    assert_eq!(base.len(), changed.len());
    assert_ne!(base, changed, "a new wall must show in a fingerprint");
}
