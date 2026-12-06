// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Design-check study, free part: ten scripted houses built with `author_scene` (five clean,
//! five with planted defects), judged by what the product says today (`lacks` of the reply)
//! and by the study variants' design check. One JSON line per house and variant goes to
//! `design_bench.jsonl` next to the crate; nothing here calls a model.

use crate::e2e_ai_common::*;
use ddc_app::ai::design_check;
use ddc_app::editor::Editor;
use serde_json::{json, Value as J};
use std::time::Instant;

#[derive(Clone)]
struct Spec {
    id: &'static str,
    clean: bool,
    w: f64,
    d: f64,
    storeys: usize,
    height: f64,
    hall_use: &'static str,
    small_window: bool,
    store_door: bool,
    bed3_w: Option<f64>,
    notch: bool,
    /// Stair width and riser limit per storey pair; `None`: no stair.
    stair: Option<(f64, f64)>,
    column_in_wall: bool,
    defects: Vec<&'static str>,
}

fn base(id: &'static str) -> Spec {
    Spec {
        id,
        clean: true,
        w: 10.0,
        d: 8.0,
        storeys: 2,
        height: 3.0,
        hall_use: "stair",
        small_window: false,
        store_door: true,
        bed3_w: None,
        notch: true,
        stair: Some((1.0, 0.18)),
        column_in_wall: false,
        defects: vec![],
    }
}

fn specs() -> Vec<Spec> {
    let c2 = Spec { w: 12.0, ..base("C2_wide") };
    let c3 = Spec { w: 14.0, d: 9.0, ..base("C3_large") };
    let c4 = Spec { storeys: 1, hall_use: "corridor", stair: None, notch: false, ..base("C4_bungalow") };
    let c5 = Spec { w: 11.0, d: 10.0, height: 2.8, ..base("C5_deep") };
    let dirty = |s: Spec, defects: Vec<&'static str>| Spec { clean: false, defects, ..s };
    vec![
        base("C1_basic"),
        c2,
        c3,
        c4,
        c5,
        dirty(Spec { stair: Some((0.6, 0.23)), ..base("D1_bad_stair") }, vec!["stair_width", "stair_riser"]),
        dirty(Spec { hall_use: "corridor", stair: None, notch: false, ..base("D2_no_stair") }, vec!["no_stair"]),
        dirty(Spec { small_window: true, store_door: false, ..base("D3_dark_closed") }, vec!["daylight", "no_door"]),
        dirty(Spec { height: 2.0, ..base("D4_low") }, vec!["low_height"]),
        dirty(Spec { bed3_w: Some(2.0), column_in_wall: true, ..base("D5_tight_clash") }, vec!["small_room", "clash"]),
    ]
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> J {
    json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}

/// Windows on edge `edge` of a room `len` long: two on long rooms, one on short ones.
fn windows(edge: usize, len: f64, area: f64, small: bool, top: f64) -> J {
    let wh = (top - 0.5).min(1.4);
    if small {
        return json!([{"edge": edge, "width": 0.6, "height": 0.6, "sill": 0.9}]);
    }
    if area > 16.0 {
        json!([{"edge": edge, "offset": len * 0.27, "width": 1.5, "height": wh, "sill": 0.5},
               {"edge": edge, "offset": len * 0.73, "width": 1.5, "height": wh, "sill": 0.5}])
    } else {
        json!([{"edge": edge, "width": (len - 0.8).min(1.6), "height": wh, "sill": 0.5}])
    }
}

fn level_name(i: usize) -> String {
    format!("L{i}")
}

/// The `author_scene` arguments of a spec: a hall 2 m wide in the middle, two rooms on each side.
fn scene(s: &Spec) -> J {
    let l = (s.w - 2.0) / 2.0;
    let (hx0, hx1) = (l, l + 2.0);
    // openings stay under the wall top, which sits below the storey height by the slab
    let dh = (s.height - 0.3).min(2.1);
    let mut levels = vec![];
    let mut rooms = vec![];
    let mut slabs = vec![];
    for i in 0..s.storeys {
        let lv = level_name(i);
        levels.push(json!({"name": lv, "elevation": i as f64 * s.height, "height": s.height}));
        let ground = i == 0;
        let names: [(&str, &str); 4] = if ground {
            [("Living", "living"), ("Kitchen", "kitchen"), ("WC", "bath"), ("Store", "storage")]
        } else {
            [("Bed 1", "bedroom"), ("Bed 2", "bedroom"), ("Bath", "bath"), ("Bed 3", "bedroom")]
        };
        let door = |edge: usize, len: f64| json!([{"edge": edge, "offset": len / 2.0, "height": dh}]);
        // front left, front right, back left, back right
        let fl = rect(0.0, 0.0, hx0, 5.0);
        let fr = rect(hx1, 0.0, s.w, 5.0);
        let bl = rect(0.0, 5.0, hx0, s.d);
        let br_x1 = if ground { s.w } else { s.bed3_w.map_or(s.w, |w| hx1 + w) };
        let br = rect(hx1, 5.0, br_x1, s.d);
        let back = s.d - 5.0;
        let small = s.small_window && !ground;
        rooms.push(json!({"level": lv, "name": names[0].0, "use": names[0].1, "polygon": fl,
            "doors": door(1, 5.0), "windows": windows(0, l, l * 5.0, small, dh)}));
        rooms.push(json!({"level": lv, "name": names[1].0, "use": names[1].1, "polygon": fr,
            "doors": door(3, 5.0), "windows": windows(0, l, l * 5.0, false, dh)}));
        rooms.push(json!({"level": lv, "name": names[2].0, "use": names[2].1, "polygon": bl,
            "doors": door(1, back), "windows": windows(2, l, l * back, false, dh)}));
        let mut last = json!({"level": lv, "name": names[3].0, "use": names[3].1, "polygon": br,
            "windows": windows(2, br_x1 - hx1, (br_x1 - hx1) * back, false, dh)});
        if s.store_door || !ground {
            last["doors"] = door(3, back);
        }
        rooms.push(last);
        let mut hall = json!({"level": lv, "name": "Hall", "use": s.hall_use, "polygon": rect(hx0, 0.0, hx1, s.d)});
        if ground {
            hall["doors"] = json!([{"edge": 0, "offset": 1.0, "height": dh}]);
        }
        rooms.push(hall);
        let slab = if i > 0 && s.notch {
            json!([[0, 0], [hx0, 0], [hx0, 6], [hx1, 6], [hx1, 0], [s.w, 0], [s.w, s.d], [0, s.d]])
        } else {
            rect(0.0, 0.0, s.w, s.d)
        };
        slabs.push(json!({"level": lv, "polygon": slab}));
    }
    let top = s.storeys as f64 * s.height;
    levels.push(json!({"name": "Roof", "elevation": top}));
    json!({"title": s.id, "levels": levels, "rooms": rooms, "slabs": slabs,
        "roofs": [{"level": "Roof", "polygon": rect(0.0, 0.0, s.w, s.d), "kind": "gable", "slope": 30, "overhang": 0.4}]})
}

fn level_id(ed: &Editor, name: &str) -> i64 {
    ed.model.sql().query_row("SELECT id FROM level WHERE name=?1", [name], |r| r.get(0)).unwrap()
}

/// Builds the house; the `lacks` lines of the reply.
fn build(s: &Spec) -> (Editor, Vec<String>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut sess, provider) = run(&mut ed, vec![tool("author_scene", scene(s))]);
    let results = tool_results(&provider);
    let (text, err) = results[0].clone();
    assert!(!err, "{}: {text}", s.id);
    let reply: J = serde_json::from_str(&text).unwrap_or(J::String(text.clone()));
    let lacks: Vec<String> =
        reply["lacks"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    apply_and_check(&mut sess, &mut ed);
    drop(sess);
    let l = (s.w - 2.0) / 2.0;
    if let Some((width, riser)) = s.stair {
        for i in 0..s.storeys.saturating_sub(1) {
            let (a, b) = (level_id(&ed, &level_name(i)), level_id(&ed, &level_name(i + 1)));
            let mut st = ddc_model::StairSpec::straight(a, b, (l + 1.0, 0.8), std::f64::consts::FRAC_PI_2);
            st.width = width;
            st.max_riser = riser;
            ed.model.add_stair(&st).unwrap();
        }
    }
    if s.column_in_wall {
        let ct = ed.model.add_catalog_member_type("R 400x400").unwrap();
        let lv = level_id(&ed, &level_name(0));
        ed.model
            .add_column(&ddc_model::ColumnSpec {
                level: lv,
                top_level: None,
                member_type: ct,
                structural: true,
                at: (l / 2.0, 0.0),
                base_offset: 0.0,
                top_offset: s.height,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
    }
    ed.reload().unwrap();
    (ed, lacks)
}

/// What one variant reported, as (group, rule) pairs.
type Said = Vec<(String, String, bool)>;

fn lacks_said(lacks: &[String], stair_added: bool) -> Said {
    lacks
        .iter()
        .filter_map(|l| {
            let (g, r) = if l.contains("has no door") {
                ("doors", "lacks.no_door")
            } else if l.contains("no stair") {
                if stair_added {
                    return None;
                }
                ("egress", "lacks.no_stair")
            } else if l.contains("slab") {
                ("build", "lacks.no_slab")
            } else {
                ("other", "lacks.other")
            };
            Some((g.to_string(), r.to_string(), false))
        })
        .collect()
}

fn caught(defect: &str, said: &Said) -> bool {
    said.iter().any(|(g, r, _)| match defect {
        "stair_width" => r.ends_with(".sw") || r.contains("stair.w"),
        "stair_riser" => r.contains("riser") || r.ends_with(".step"),
        "no_stair" => g == "egress" || r == "lacks.no_stair",
        "daylight" => g == "daylight",
        "no_door" => r == "room_no_door" || r == "lacks.no_door",
        "low_height" => r.ends_with(".h"),
        "small_room" => r.starts_with("us.bed") || r.ends_with(".a") || r.ends_with(".w"),
        "clash" => r == "clashes",
        _ => false,
    })
}

fn said_of(rep: &design_check::Report) -> Said {
    rep.items.iter().map(|i| (i.group.to_string(), i.rule.clone(), i.advice)).collect()
}

#[test]
fn design_check_bench_on_ten_scripted_houses() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("design_bench.jsonl");
    let mut lines = vec![];
    for s in specs() {
        let (ed, lacks) = build(&s);
        let stair_added = s.stair.is_some();
        let mut variants: Vec<(&str, Said, usize, f64, J)> = vec![];
        let base_said = lacks_said(&lacks, stair_added);
        let base_chars = if lacks.is_empty() { 0 } else { serde_json::to_string(&lacks).unwrap().len() };
        variants.push(("base", base_said.clone(), base_chars, 0.0, json!(lacks)));
        let t = Instant::now();
        let full = design_check::run(&ed.model, false);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let note = design_check::lines(&full).join("\n");
        let mut i1 = base_said.clone();
        i1.extend(said_of(&full));
        variants.push(("i1", i1.clone(), base_chars + note.len(), ms, json!({"pack": full.pack, "typology": full.typology, "ran": full.ran.len()})));
        let card = design_check::scorecard(&full);
        variants.push(("i1i2", i1, base_chars + note.len() + card.len(), ms, json!(card)));
        let t = Instant::now();
        let mep = design_check::run(&ed.model, true);
        let ms6 = t.elapsed().as_secs_f64() * 1000.0;
        let mut i6 = base_said.clone();
        i6.extend(said_of(&mep));
        let note6 = design_check::lines(&mep).join("\n");
        variants.push(("i6", i6, base_chars + note6.len(), ms6, J::Null));
        for (name, said, chars, ms, extra) in variants {
            let hit: Vec<&str> = s.defects.iter().copied().filter(|d| caught(d, &said)).collect();
            let missed: Vec<&str> = s.defects.iter().copied().filter(|d| !caught(d, &said)).collect();
            let rules: Vec<String> = said.iter().map(|x| format!("{}{}", x.1, if x.2 { "~" } else { "" })).collect();
            let line = json!({
                "house": s.id, "clean": s.clean, "variant": name, "defects": s.defects, "caught": hit,
                "missed": missed, "findings": said.len(), "hard": said.iter().filter(|x| !x.2).count(),
                "advice": said.iter().filter(|x| x.2).count(), "rules": rules, "chars": chars, "ms": ms,
                "extra": extra, "scene": if name == "base" { scene(&s) } else { J::Null },
                "stair": s.stair.map(|(w, r)| json!([w, r])), "column": s.column_in_wall,
            });
            println!("DESIGN_BENCH {line}");
            lines.push(line.to_string());
        }
    }
    std::fs::write(&out, lines.join("\n") + "\n").unwrap();
    assert_eq!(lines.len(), 40, "ten houses, four variants");
}
