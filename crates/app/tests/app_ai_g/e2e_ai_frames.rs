// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Whole frames from one request (`demo_frames.json`): a steel hall, a concrete frame, a timber
//! house, a fan-shaped steel frame on soft soil and a pavilion on a slope are drawn member by
//! member and then sized, stiffened, founded, joined and reinforced by the structure tools. Each
//! result is read back as a person would look at it, and goes through IFC and back.

use crate::e2e_ai_common::*;
use crate::e2e_ai_structure::{n, sound};
use ddc_app::editor::Editor;
use ddc_model::Model;
use serde_json::{json, Value as J};

const FRAMES: &str = include_str!("../../src/ai/ui/demo_frames.json");

/// The scene applied, and the parsed replies of the structure tools by name.
fn build(name: &str) -> (Editor, Vec<(String, J)>) {
    build_in(name, None)
}

/// The same with a wind given to the tools that take one.
fn build_in(name: &str, wind: Option<f64>) -> (Editor, Vec<(String, J)>) {
    let all: J = serde_json::from_str(FRAMES).unwrap();
    let mut calls = all[name]["turns"][0].as_array().unwrap_or_else(|| panic!("no scene {name}")).clone();
    for c in calls.iter_mut().filter(|c| matches!(c[0].as_str(), Some("size_members" | "brace_frame" | "size_foundations"))) {
        if let Some(w) = wind {
            c[1]["wind"] = json!(w);
        }
    }
    let mut ed = Editor::new_in_memory().unwrap();
    let (mut s, p) = run(&mut ed, calls.iter().map(|c| tool(c[0].as_str().unwrap(), c[1].clone())).collect());
    let mut out = vec![];
    for (c, (text, err)) in calls.iter().zip(tool_results(&p)) {
        let what = c[0].as_str().unwrap();
        assert!(!err, "{what} refused: {text}");
        if !matches!(what, "create_elements" | "create_level" | "create_terrain") {
            eprintln!("{name} {what}: {text}");
            out.push((what.to_string(), serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what}: {e}: {text}"))));
        }
    }
    apply_and_check(&mut s, &mut ed);
    (ed, out)
}

fn reply<'a>(r: &'a [(String, J)], tool: &str) -> &'a J {
    &r.iter().find(|x| x.0 == tool).unwrap_or_else(|| panic!("no call of {tool}")).1
}

/// Every reply names its results and what it assumed, and that it is no verification.
fn honest(r: &[(String, J)]) {
    for (tool, j) in r {
        assert!(j["result"].as_array().is_some_and(|v| !v.is_empty()), "{tool}: {j}");
        assert!(j["assumptions"].as_array().is_some_and(|v| !v.is_empty()), "{tool}: {j}");
        let status = j["status"].as_str().unwrap_or_default().to_lowercase();
        assert!(status.contains("engineer"), "{tool}: {status}");
        if tool != "connect_frame" {
            assert!(status.contains("preliminary") && status.contains("not a code verification"), "{tool}: {status}");
        }
    }
}

fn num(m: &Model, sql: &str) -> f64 {
    m.sql().query_row(sql, [], |r| r.get::<_, Option<f64>>(0)).unwrap().unwrap_or(f64::NAN)
}

/// Out to IFC and back: the new elements keep their number and concrete volume.
fn through_ifc(ed: &Editor) -> String {
    let text = ddc_io::ifc::export_ifc(&ed.model).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    let rep = ddc_io::ifc::import_ifc(&mut back, text.as_bytes()).unwrap();
    for t in ["col", "beam", "brace", "iso_footing", "strip_footing", "raft", "wall"] {
        assert_eq!(n(&back, t), n(&ed.model, t), "{t} after IFC: {:?}", rep.as_mesh);
    }
    let volume = |m: &Model| -> f64 {
        m.struct_part_bodies(None).unwrap().iter().filter(|p| matches!(p.kind, "footing" | "strip_footing" | "raft")).map(|p| p.volume).sum()
    };
    let (a, b) = (volume(&ed.model), volume(&back));
    assert!((a - b).abs() < 0.01 * a.max(0.1), "foundation concrete {a:.3} m3 came back as {b:.3}");
    text
}

/// No foot plate reaches past the concrete it stands on.
fn plates_on_concrete(m: &Model) {
    let types = m.member_types().unwrap();
    let mut st = m.sql().prepare("SELECT id FROM iso_footing WHERE col IS NOT NULL").unwrap();
    let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    for id in ids {
        let f = m.footing(id).unwrap();
        let (b, h) = types.iter().find(|t| t.0 == m.column(f.column.unwrap()).unwrap().member_type).unwrap().2.size();
        let top = f.steps.last().unwrap();
        assert!(top.w.min(top.l) >= b.max(h) + 0.35, "footing {id}: {} m under a column of {} m", top.w, b.max(h));
    }
}

#[test]
fn a_steel_hall_is_sized_braced_founded_and_joined() {
    let (ed, r) = build("hall");
    honest(&r);
    let m = &ed.model;
    assert_eq!((n(m, "col"), n(m, "iso_footing")), (14, 14), "a pad under every column");
    // an X in one bay of both long sides, and four roof panels beside it
    assert_eq!(n(m, "brace"), 2 * 2 + 4 * 2);
    // a rafter over 20 m is deeper than a purlin over 6 m
    let types = m.member_types().unwrap();
    let depth = |cond: &str| {
        let mut st = m.sql().prepare(&format!("SELECT mtype FROM beam WHERE {cond}")).unwrap();
        let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        ids.iter().filter_map(|i| types.iter().find(|t| t.0 == *i)).map(|t| t.2.size().1).fold(0.0, f64::max)
    };
    let (rafter, purlin) = (depth("ax=bx"), depth("ay=by AND ay NOT IN (0, 10, 20)"));
    assert!(rafter > purlin, "rafter {rafter} purlin {purlin}");
    plates_on_concrete(m);
    // feet, knees, ridges and purlins are joined
    let of = |k: &str| num(m, &format!("SELECT count(*) FROM steel_conn WHERE kind='{k}'")) as i64;
    assert_eq!(of("foot_plate"), 14);
    // both ends of 36 purlins, 12 eaves beams and 6 ridge beams
    assert!(of("pinned") >= 2 * 54, "{}", reply(&r, "connect_frame"));
    // 8 wall ends, 16 roof ends of which 8 share a plate in pairs; none where a brace passes a purlin
    assert_eq!((of("bracing_gusset"), of("sphere_node")), (20, 0), "one gusset for a brace end: {}", reply(&r, "connect_frame"));
    assert_eq!(of("beam_splice") + of("rigid_end_plate"), 14 + 7, "a stiff knee on every column, a joint on every ridge: {}", reply(&r, "connect_frame"));
    assert!(n(m, "steel_conn") > 80, "{}", reply(&r, "connect_frame"));
    sound(&ed);
    let ifc = through_ifc(&ed);
    assert!(ifc.matches("IFCMECHANICALFASTENER(").count() > 0);
}

/// The top of every beam lies `z` above its level, whatever depth it was sized to.
fn tops(m: &Model, z: f64) {
    let mut st = m.sql().prepare("SELECT id FROM beam").unwrap();
    let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let types = m.member_types().unwrap();
    for id in ids {
        let b = m.beam(id).unwrap();
        let h = types.iter().find(|t| t.0 == b.member_type).unwrap().2.size().1;
        assert!((b.a.2 + h / 2.0 - z).abs() < 0.006, "beam {id}: top at {}", b.a.2 + h / 2.0);
    }
}

#[test]
fn a_concrete_frame_gets_walls_foundations_and_bars() {
    let (ed, r) = build("concrete");
    honest(&r);
    let m = &ed.model;
    assert_eq!(n(m, "wall"), 16, "four core walls on every storey");
    assert_eq!(n(m, "opening"), 4, "a door on every storey");
    assert!(n(m, "iso_footing") + n(m, "strip_footing") + n(m, "raft") > 0);
    tops(m, 0.0);
    let bars = |k: &str| num(m, &format!("SELECT count(DISTINCT host) FROM rebar_set WHERE host_kind='{k}'")) as i64;
    assert_eq!((bars("column"), bars("beam"), bars("slab"), bars("wall")), (n(m, "col"), n(m, "beam"), n(m, "slab"), n(m, "wall")));
    // steel per cubic metre in the range such frames have
    for row in m.rebar_set_schedule(None).unwrap() {
        assert!(row.weight.is_finite() && row.weight > 0.0, "set {}", row.set);
    }
    let steel = reply(&r, "reinforce_members")["steel"].as_array().unwrap().clone();
    for s in steel.iter().filter_map(|s| s.as_str()) {
        let per: f64 = s.split(", ").nth(1).and_then(|x| x.split(' ').next()).and_then(|x| x.parse().ok()).unwrap();
        assert!((20.0..400.0).contains(&per), "{s}");
    }
    let ifc = through_ifc(&ed);
    assert!(ifc.matches("=IFCREINFORCINGBAR(").count() > 0);
}

#[test]
fn a_timber_house_is_braced_and_joined() {
    let (ed, r) = build("timber");
    honest(&r);
    let m = &ed.model;
    assert!(n(m, "iso_footing") + n(m, "strip_footing") >= 6, "{}", reply(&r, "size_foundations"));
    // two lines each way over both storeys
    assert!(n(m, "brace") >= 8, "{}", reply(&r, "brace_frame"));
    let other = num(m, "SELECT count(*) FROM member_type t WHERE lower(t.material) LIKE '%steel%' AND t.id IN (SELECT mtype FROM col UNION SELECT mtype FROM beam UNION SELECT mtype FROM brace)");
    assert_eq!(other, 0.0, "timber stays timber");
    assert!(n(m, "steel_conn") >= 60, "{}", reply(&r, "connect_frame"));
    sound(&ed);
    through_ifc(&ed);
}

#[test]
fn a_fan_shaped_frame_on_soft_soil_stands_on_piles() {
    let (ed, r) = build("fan");
    honest(&r);
    let m = &ed.model;
    let caps = num(m, "SELECT count(*) FROM iso_footing WHERE col IS NOT NULL") as i64;
    let piles = num(m, "SELECT count(*) FROM iso_footing WHERE col IS NULL") as i64;
    assert_eq!(caps, 15);
    assert!(piles >= 15, "{piles}");
    // steel beams lie under the 200 mm slab
    tops(m, -0.2);
    plates_on_concrete(m);
    assert!(n(m, "brace") >= 12, "{}", reply(&r, "brace_frame"));
    let bars = num(m, "SELECT count(DISTINCT host) FROM rebar_set WHERE host_kind='footing'") as i64;
    assert_eq!(bars, caps, "every cap is reinforced");
    // every pile has its cage: bars along it and ties, in a host of its own
    let cages = |kind: &str| num(m, &format!("SELECT count(DISTINCT host) FROM rebar_set WHERE host_kind='{kind}'")) as i64;
    assert_eq!(cages("pile"), piles, "{}", reply(&r, "reinforce_members"));
    let ties = num(m, "SELECT count(*) FROM rebar_set WHERE host_kind='pile' AND layout='stirrup'") as i64;
    assert_eq!(ties, piles);
    // the cap of piles takes its bars from the strut and tie of the piles
    assert!(said(&r, "reinforce_members").contains("cap ") && said(&r, "reinforce_members").contains("piles: bottom mesh"), "{}", said(&r, "reinforce_members"));
    let built = m.rebar_built().unwrap();
    assert!(built.issues.is_empty(), "{:?}", built.issues);
    assert!(built.bars.len() > 1000, "{} bars", built.bars.len());
    sound(&ed);
    let ifc = through_ifc(&ed);
    assert_eq!(ifc.matches("=IFCPILE(").count() as i64, piles);
    assert_eq!(ifc.matches(".PILE_CAP.").count() as i64, caps);
}

#[test]
fn a_sloped_site_gets_pads_that_follow_the_ground() {
    let (ed, r) = build("slope");
    honest(&r);
    let m = &ed.model;
    let mut under: Vec<(f64, f64)> = vec![];
    for id in 1..=1000 {
        let Ok(f) = m.footing(id) else { continue };
        let Some(c) = f.column else { continue };
        let at = m.column(c).unwrap().at;
        under.push((at.1, f.steps.iter().map(|s| s.h).sum::<f64>()));
    }
    assert_eq!(under.len(), 12, "a pad under every column");
    let deep = |y: f64| under.iter().filter(|u| (u.0 - y).abs() < 0.1).map(|u| u.1).fold(0.0, f64::max);
    // the ground falls 10 % towards y = 0
    assert!((deep(0.0) - deep(12.0) - 1.2).abs() < 0.1, "{under:?}");
    assert!(n(m, "wall") > 0, "{}", reply(&r, "brace_frame"));
    // the strips under the shear walls carry a bottom mesh with its main bars across
    let strips = num(m, "SELECT count(DISTINCT host) FROM rebar_set WHERE host_kind='strip_footing'") as i64;
    assert_eq!(strips, n(m, "strip_footing"), "{}", said(&r, "reinforce_members"));
    let built = m.rebar_built().unwrap();
    assert!(built.issues.is_empty(), "{:?}", built.issues);
    through_ifc(&ed);
}

/// A second call finds the work done and says so, and wrong values name their argument.
#[test]
fn the_structure_tools_do_not_repeat_themselves() {
    let (mut ed, _) = build("fan");
    let calls = vec![
        tool("size_foundations", json!({"title": "x"})),
        tool("connect_frame", json!({"title": "x"})),
        tool("reinforce_members", json!({"title": "x", "parts": ["foundations"]})),
        tool("brace_frame", json!({"title": "x"})),
        tool("size_foundations", json!({"title": "x", "soil": 5})),
        tool("size_members", json!({"title": "x", "live": -3})),
        tool("brace_frame", json!({"title": "x", "kind": "core", "rect": [0, 0, 1]})),
    ];
    let (_, p) = run(&mut ed, calls);
    let r = tool_results(&p);
    for (i, (text, err)) in r.iter().enumerate() {
        assert!(err, "call {i} planned something: {text}");
        let want = ["no_effect", "no_effect", "no_effect", "no_effect", "soil", "live", "rect"][i];
        assert!(text.contains(want), "call {i}: {text}");
    }
}

/// Members that pass through one another besides their joints, one line each.
fn crossings(m: &Model) -> Vec<String> {
    // the axis of a brace or a beam, level-relative, so a failure shows where the pieces lie
    let at = |k: (&str, i64)| {
        let row = |t: &str| {
            m.sql()
                .query_row(&format!("SELECT ax,ay,az,bx,by,bz FROM {t} WHERE id=?1"), [k.1], |r| Ok([0, 1, 2, 3, 4, 5].map(|i| r.get::<_, f64>(i).unwrap_or(0.0))))
                .ok()
        };
        match (k.0, row(k.0)) {
            ("beam" | "brace", Some(v)) => format!("{}:{} ({:.2},{:.2},{:.2})-({:.2},{:.2},{:.2})", k.0, k.1, v[0], v[1], v[2], v[3], v[4], v[5]),
            _ => format!("{}:{}", k.0, k.1),
        }
    };
    let all = m.member_crossings(60).unwrap();
    all.iter().map(|c| format!("{} through {} at [{:.2}, {:.2}, {:.2}]", at(c.a), at(c.b), c.at[0], c.at[1], c.at[2])).collect()
}

/// Every frame above: no brace runs through a purlin or a beam, no beam through a column. All
/// offenders are listed at once.
#[test]
fn no_member_of_any_frame_passes_through_another() {
    let mut all = vec![];
    for name in ["hall", "concrete", "timber", "fan", "slope", "hallflush", "lplan", "curve", "setback", "mixed", "longspan"] {
        let (ed, _) = build(name);
        all.extend(crossings(&ed.model).into_iter().map(|l| format!("{name}: {l}")));
    }
    assert!(all.is_empty(), "{} crossings:\n{}", all.len(), all.join("\n"));
}

/// Purlins framed in between the rafters lie in the plane of the roof diagonals: the diagonals
/// are moved below or above them or split at them, and say so.
#[test]
fn roof_bracing_clears_purlins_that_lie_in_its_plane() {
    let (ed, r) = build("hallflush");
    honest(&r);
    let notes: Vec<String> = reply(&r, "brace_frame")["notes"].as_array().map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    assert!(notes.iter().any(|x| x.contains("pass through beams") || x.contains("split where they cross")), "{notes:?}");
    assert!(n(&ed.model, "brace") >= 12, "{}", reply(&r, "brace_frame"));
    assert_eq!(crossings(&ed.model), Vec::<String>::new());
    sound(&ed);
}

/// Frames of other shapes than a box: an L plan, a quarter ring with curved beams, storeys set
/// back, concrete under steel and a long-span hall. Each is sized, braced, founded, stands as a
/// structure, has no member through another and goes through IFC and back.
#[test]
fn frames_of_other_shapes_are_built_whole() {
    for (name, parts) in [("lplan", 60), ("curve", 60), ("setback", 80), ("mixed", 60), ("longspan", 150)] {
        let (ed, r) = build(name);
        honest(&r);
        let m = &ed.model;
        sound(&ed);
        assert!(n(m, "col") + n(m, "beam") >= parts / 2, "{name}: {} columns {} beams", n(m, "col"), n(m, "beam"));
        assert!(n(m, "iso_footing") + n(m, "strip_footing") + n(m, "raft") > 0, "{name}: no foundations");
        assert!(n(m, "brace") + n(m, "wall") > 0, "{name}: nothing resists sideways\n{}", reply(&r, "brace_frame"));
        assert_eq!(crossings(m), Vec::<String>::new(), "{name}");
        through_ifc(&ed);
    }
}

/// Concrete under steel: the storeys keep their own materials and both are reinforced or joined
/// by their kind.
#[test]
fn a_concrete_storey_under_a_steel_one_keeps_both_materials() {
    let (ed, r) = build("mixed");
    let m = &ed.model;
    let on = |mat: &str| num(m, &format!("SELECT count(*) FROM col c JOIN member_type t ON t.id = c.mtype WHERE t.material = '{mat}'")) as i64;
    assert!(on("concrete") >= 12 && on("steel") >= 12, "{} {}", on("concrete"), on("steel"));
    let bars = num(m, "SELECT count(*) FROM rebar_set") as i64;
    assert!(bars > 0, "{}", reply(&r, "reinforce_members"));
}

/// What a reply says in its lists, in one text.
fn said(r: &[(String, J)], tool: &str) -> String {
    let j = reply(r, tool);
    ["result", "assumptions", "notes"].iter().filter_map(|k| j[*k].as_array()).flatten().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" | ")
}

fn concrete_in_footings(m: &Model) -> f64 {
    m.struct_part_bodies(None).unwrap().iter().filter(|p| matches!(p.kind, "footing" | "strip_footing" | "raft")).map(|p| p.volume).sum()
}

/// The wind is one input with a stated default: named in every reply that used it, a speed is
/// taken as a speed, none given says so, and more wind makes deeper pads.
#[test]
fn wind_is_an_input_with_a_default_and_every_assumption_is_named() {
    let (calm, rc) = build_in("hall", Some(0.0));
    let (base, rb) = build("hall");
    let (gale, rg) = build_in("hall", Some(40.0));
    for tool in ["size_members", "brace_frame", "size_foundations"] {
        let a = said(&rb, tool);
        assert!(a.contains("wind: 0.60 kN/m2 (31 m/s) assumed, none was given") && a.contains("no country standard"), "{tool}: {a}");
        assert!(said(&rc, tool).contains("no wind load is in the result"), "{tool}: {}", said(&rc, tool));
        assert!(said(&rg, tool).contains("wind: 0.98 kN/m2 (40 m/s) given"), "{tool}: {}", said(&rg, tool));
    }
    for r in [&rc, &rb, &rg] {
        honest(r);
    }
    // forces appear with a wind, none without
    assert!(!said(&rc, "brace_frame").contains("kN in the worst") && said(&rb, "brace_frame").contains("kN in the worst"));
    assert!(said(&rg, "size_foundations").contains("wind lifts"), "{}", said(&rg, "size_foundations"));
    // the columns of the outer line are named as the place wind bends them
    assert!(said(&rg, "size_members").contains("outer line"));
    let (v0, v1, v2) = (concrete_in_footings(&calm.model), concrete_in_footings(&base.model), concrete_in_footings(&gale.model));
    assert!(v1 >= v0 - 1e-9 && v2 > v0 + 0.5, "footing concrete {v0:.2} / {v1:.2} / {v2:.2} m3 without, with the default and with 40 m/s");
    // wrong values name their argument
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, p) = run(&mut ed, vec![tool("size_foundations", json!({"title": "x", "wind": -2})), tool("brace_frame", json!({"title": "x", "wind": "strong"}))]);
    for (text, err) in tool_results(&p) {
        assert!(err && text.contains("wind"), "{text}");
    }
}
