// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every element family the assistant can make, made through the editor tools with typical and
//! edge arguments, and held to the same professional invariants: the call is not refused and
//! says what it made, the plan has no blocking or clash issue, Apply is one exact undo step, the
//! rows land on the asked level with a type, quantities match the asked geometry, the model has
//! no new integrity or wall warning, and the IFC export carries the element.

use crate::e2e_ai_common::*;
use crate::e2e_common::count;
use ddc_ai::fake::Script;
use ddc_app::ai::validate::IssueLevel;
use ddc_app::editor::Editor;
use ddc_app::units::Units;
use ddc_model::Model;
use serde_json::{json, Value as J};

/// Plan issues that mean the new element clashes with, or is cut off from, the model.
const CLASH: [&str; 6] = [
    "ai.issue.wall_warning",
    "ai.issue.opening_overlap",
    "ai.issue.opening_outside",
    "ai.issue.room_open",
    "ai.issue.room_dup",
    "ai.issue.integrity",
];

struct Fx {
    ed: Editor,
    l0: i64,
    l1: i64,
    /// The south wall of the ground box and the south wall of the upper box.
    w0: i64,
    w1: i64,
}

/// A closed 10 x 6 m box of walls on the ground level and the same box on "Upper" at 3 m.
fn fx() -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let l0 = ed.level;
    let l1 = add_level(&mut ed, "Upper", 3.0);
    let ring = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let mut first = vec![];
    for l in [l0, l1] {
        for i in 0..4 {
            let w = add_wall(&mut ed, l, ring[i], ring[(i + 1) % 4]);
            if i == 0 {
                first.push(w);
            }
        }
    }
    Fx { ed, l0, l1, w0: first[0], w1: first[1] }
}

fn num(m: &Model, sql: &str, id: i64) -> f64 {
    m.sql()
        .query_row(sql, [id], |r| r.get::<_, Option<f64>>(0))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .unwrap_or(f64::NAN)
}

fn near(got: f64, want: f64, rel: f64, what: &str) {
    assert!(
        got.is_finite() && (got - want).abs() <= rel * want.abs().max(1e-9),
        "{what}: {got}, want {want} within {}%",
        rel * 100.0
    );
}

fn ifc_count(ifc: &str, classes: &[&str]) -> usize {
    ifc.lines()
        .filter(|l| classes.iter().any(|c| l.contains(&format!("={c}("))))
        .count()
}

fn ids_after(m: &Model, table: &str, after: i64) -> Vec<i64> {
    let mut st = m.sql().prepare(&format!("SELECT id FROM \"{table}\" WHERE id>?1 ORDER BY id")).unwrap();
    st.query_map([after], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

fn max_id(m: &Model, table: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT COALESCE(MAX(id),0) FROM \"{table}\""), [], |r| r.get(0))
        .unwrap()
}

struct Case {
    name: &'static str,
    /// Calls before the create call (types, systems) and the create call last.
    calls: Vec<Script>,
    table: &'static str,
    n: usize,
    /// The level every new row must stand on; None for tables without one.
    level: Option<i64>,
    /// The column naming the type, checked to point at an existing row of `.1`.
    ty: Option<(&'static str, &'static str)>,
    ifc: &'static [&'static str],
    qty: Option<fn(&Model, i64)>,
}

fn create(cat: &str, level: Option<i64>, items: J) -> Script {
    let mut a = json!({"title": format!("New {cat}"), "cat": cat, "items": items});
    if let Some(l) = level {
        a["level"] = json!(l);
    }
    tool("create_elements", a)
}

/// Runs one case end to end and checks every invariant; the new ids.
fn check(ed: &mut Editor, c: Case) -> Vec<i64> {
    let name = c.name;
    let before_max = max_id(&ed.model, c.table);
    let before_rows = count(&ed.model, c.table);
    let integrity = ed.model.check_integrity().unwrap().len();
    let warnings = ed.model.wall_warnings().unwrap().len();
    let ifc0 = ddc_io::ifc::export_ifc(&ed.model).map(|s| ifc_count(&s, c.ifc)).unwrap_or(0);

    let (mut s, provider) = run(ed, c.calls);
    let results = tool_results(&provider);
    for (text, err) in &results {
        assert!(!err, "{name}: a call was refused: {text}");
    }
    let last = parsed(&results.last().expect("a create call").0);
    assert!(last.get("refused").is_none(), "{name}: the read-back flags the made elements: {last}");
    // a level is not an element: the answer counts it apart and says so in words
    let said = if c.table == "level" {
        let words = last["summary"].as_str().unwrap_or("");
        assert!(words.contains(&format!("{} level", c.n)), "{name}: the answer does not say the levels made: {last}");
        last["levels_created"].as_u64()
    } else {
        last["changes"]["created"].as_u64()
    }
    .unwrap_or(0) as usize;
    assert!(said >= c.n, "{name}: the answer says {said} created, {} asked: {last}", c.n);

    let plan = plan_of(&s);
    let bad: Vec<_> = plan
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Block || CLASH.contains(&i.text_key))
        .collect();
    assert!(bad.is_empty(), "{name}: plan issues {bad:?}");
    apply_and_check(&mut s, ed);

    let ids = ids_after(&ed.model, c.table, before_max);
    assert_eq!(ids.len(), c.n, "{name}: {} rows made in {}, {} asked", ids.len(), c.table, c.n);
    assert_eq!(count(&ed.model, c.table), before_rows + c.n as i64, "{name}: rows of {} changed", c.table);
    for &id in &ids {
        if let Some(l) = c.level {
            let got = num(&ed.model, &format!("SELECT level FROM \"{}\" WHERE id=?1", c.table), id) as i64;
            assert_eq!(got, l, "{name}: {}:{id} stands on level {got}, asked {l}", c.table);
        }
        if let Some((col, types)) = c.ty {
            let t = num(&ed.model, &format!("SELECT {col} FROM \"{}\" WHERE id=?1", c.table), id);
            assert!(t.is_finite(), "{name}: {}:{id} has no {col}", c.table);
            assert_eq!(
                count_where(&ed.model, types, t as i64),
                1,
                "{name}: {}:{id} names {col} {t}, which {types} lacks",
                c.table
            );
        }
        if let Some(q) = c.qty {
            q(&ed.model, id);
        }
    }
    assert!(
        ed.model.check_integrity().unwrap().len() <= integrity,
        "{name}: new integrity issues {:?}",
        ed.model.check_integrity().unwrap()
    );
    assert!(ed.model.wall_warnings().unwrap().len() <= warnings, "{name}: new wall warnings");
    if !c.ifc.is_empty() {
        let ifc = ddc_io::ifc::export_ifc(&ed.model).unwrap_or_else(|e| panic!("{name}: IFC export: {e}"));
        let got = ifc_count(&ifc, c.ifc) - ifc0.min(ifc_count(&ifc, c.ifc));
        assert!(got >= c.n, "{name}: IFC has {got} new {:?}, {} made", c.ifc, c.n);
    }
    ids
}

fn count_where(m: &Model, table: &str, id: i64) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM \"{table}\" WHERE id=?1"), [id], |r| r.get(0))
        .unwrap_or(0)
}

/// Layered volume is plan area times height: the body is closed and not cut short.
fn wall_body(m: &Model, id: i64) {
    let h = num(m, "SELECT height FROM wall WHERE id=?1", id);
    let vol = num(m, "SELECT SUM(volume) FROM wall_qty WHERE wall=?1", id);
    let area = num(m, "SELECT SUM(plan_area) FROM wall_qty WHERE wall=?1", id);
    assert!(vol > 0.0 && area > 0.0, "wall:{id} has volume {vol}, plan area {area}");
    near(vol, area * h, 0.02, &format!("wall:{id} volume against plan area x height"));
}

fn slab_60(m: &Model, id: i64) {
    near(num(m, "SELECT MAX(area) FROM slab_qty WHERE slab=?1", id), 60.0, 0.01, "slab area");
}

fn slab_hole(m: &Model, id: i64) {
    near(num(m, "SELECT MAX(area) FROM slab_qty WHERE slab=?1", id), 56.0, 0.01, "slab area less its 2 x 2 hole");
}

fn ceiling_60(m: &Model, id: i64) {
    near(num(m, "SELECT MAX(area) FROM ceiling_qty WHERE ceiling=?1", id), 60.0, 0.01, "ceiling area");
}

fn roof_slope(m: &Model, id: i64) {
    let a = num(m, "SELECT MAX(area) FROM roof_qty WHERE roof=?1", id);
    assert!(a >= 60.0 * 0.99, "roof:{id} area {a} is below its 60 m2 plan");
}

fn member_len(m: &Model, kinds: &[&str], id: i64, want: f64) {
    let list = kinds.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(",");
    let l = num(m, &format!("SELECT MAX(length) FROM member_qty WHERE ref=?1 AND kind IN ({list})"), id);
    near(l, want, 0.02, &format!("{kinds:?}:{id} length"));
}

fn column_3(m: &Model, id: i64) {
    member_len(m, &["col", "column"], id, 3.0);
}

fn beam_6(m: &Model, id: i64) {
    member_len(m, &["beam"], id, 6.0);
}

fn struct_vol(m: &Model, kind: &str, id: i64, want: f64) {
    let v = num(m, &format!("SELECT SUM(volume) FROM struct_qty WHERE ref=?1 AND kind='{kind}'"), id);
    near(v, want, 0.03, &format!("{kind}:{id} volume"));
}

fn iso_vol(m: &Model, id: i64) {
    struct_vol(m, "footing", id, 1.2 * 1.2 * 0.5);
}

fn strip_vol(m: &Model, id: i64) {
    struct_vol(m, "strip_footing", id, 6.0 * 0.6 * 0.4);
}

fn raft_vol(m: &Model, id: i64) {
    struct_vol(m, "raft", id, 16.0 * 0.4);
}

fn stair_rise(m: &Model, id: i64) {
    let risers = num(m, "SELECT risers FROM stair_qty WHERE stair=?1", id);
    let riser = num(m, "SELECT riser FROM stair_qty WHERE stair=?1", id);
    near(risers * riser, 3.0, 0.01, &format!("stair:{id} total rise"));
    assert!(riser <= 0.19, "stair:{id} riser {riser} m is above a professional 0.19 m");
}

fn railing_6(m: &Model, id: i64) {
    near(num(m, "SELECT length FROM railing_qty WHERE railing=?1", id), 6.0, 0.01, "railing length");
}

fn room_inside(m: &Model, id: i64) {
    let a = num(m, "SELECT area FROM room_qty WHERE room=?1", id);
    assert!(a > 48.0 && a < 60.0, "room:{id} area {a}: the 10 x 6 m box less its wall faces");
}

fn rect(x: f64, y: f64, w: f64, d: f64) -> J {
    json!([[x, y], [x + w, y], [x + w, y + d], [x, y + d]])
}

const WALL_IFC: &[&str] = &["IFCWALL", "IFCWALLSTANDARDCASE"];
const MEMBER_IFC: &[&str] = &["IFCMEMBER"];

fn wall_case(name: &'static str, level: i64, items: J, n: usize) -> Case {
    Case {
        name,
        calls: vec![create("wall", None, items)],
        table: "wall",
        n,
        level: Some(level),
        ty: Some(("wtype", "wall_type")),
        ifc: WALL_IFC,
        qty: Some(wall_body),
    }
}

#[test]
fn walls_typical_short_long_rotated_curved_upper_and_joined() {
    let mut f = fx();
    let (l0, l1) = (f.l0, f.l1);
    let cases = [
        wall_case("wall typical", l0, json!([{"a": [20, 0], "b": [26, 0], "height": 3.0}]), 1),
        wall_case("wall short", l0, json!([{"a": [20, 4], "b": [20.1, 4]}]), 1),
        wall_case("wall long", l0, json!([{"a": [-100, -20], "b": [100, -20]}]), 1),
        wall_case("wall rotated", l0, json!([{"a": [30, 0], "b": [34, 4]}]), 1),
        wall_case("wall curved", l0, json!([{"a": [40, 0], "b": [46, 0], "bulge": 0.3}]), 1),
        wall_case("wall upper", l1, json!([{"a": [20, 10], "b": [26, 10], "level": l1}]), 1),
        wall_case("wall joined at a corner", l0, json!([{"a": [10, 6], "b": [16, 6]}, {"a": [16, 6], "b": [16, 12]}]), 2),
    ];
    for c in cases {
        check(&mut f.ed, c);
    }
}

#[test]
fn walls_in_imperial_units_are_the_same_metres() {
    let mut f = fx();
    f.ed.set_units(Units::Imperial);
    let l0 = f.l0;
    let ids = check(&mut f.ed, wall_case("wall imperial", l0, json!([{"a": [20, 0], "b": [26, 0], "height": 3.0}]), 1));
    let len = num(&f.ed.model, "SELECT (bx-ax)*(bx-ax)+(by-ay)*(by-ay) FROM wall WHERE id=?1", ids[0]).sqrt();
    near(len, 6.0, 1e-9, "wall length under imperial units");
    near(num(&f.ed.model, "SELECT height FROM wall WHERE id=?1", ids[0]), 3.0, 1e-9, "wall height under imperial units");
}

/// A wall drawn over an existing one is a clash the card must name before Apply.
#[test]
fn a_wall_over_an_existing_wall_is_named_on_the_card() {
    let mut f = fx();
    let (s, _p) = run(&mut f.ed, vec![create("wall", None, json!([{"a": [0, 0], "b": [10, 0]}]))]);
    let plan = plan_of(&s);
    assert!(
        plan.issues.iter().any(|i| i.text_key == "ai.issue.wall_warning"),
        "a duplicate wall passes the card silently: {:?}",
        plan.issues
    );
}

#[test]
fn doors_and_windows_are_hosted_in_their_wall() {
    let mut f = fx();
    let (w0, w1) = (format!("wall:{}", f.w0), format!("wall:{}", f.w1));
    let opening = |name, items: J, n| Case {
        name,
        calls: vec![create(if name == "window" { "window" } else { "door" }, None, items)],
        table: "opening",
        n,
        level: None,
        ty: None,
        ifc: if name == "window" { &["IFCWINDOW"] } else { &["IFCDOOR"] },
        qty: None,
    };
    let doors = check(&mut f.ed, opening("door", json!([{"wall": w0, "along": 2.0}]), 1));
    let host = num(&f.ed.model, "SELECT wall FROM opening WHERE id=?1", doors[0]) as i64;
    assert_eq!(host, f.w0, "the door is not in its wall");
    check(&mut f.ed, opening("window", json!([{"wall": w0, "along": 6.0, "width": 1.2, "sill": 0.9}]), 1));
    check(&mut f.ed, opening("door upper", json!([{"wall": w1, "along": 5.0}]), 1));
    // a door that runs past the wall end is not placed silently
    let (s, p) = run(&mut f.ed, vec![create("door", None, json!([{"wall": w0, "along": 9.9, "width": 0.9}]))]);
    let refused = tool_results(&p).iter().any(|r| r.1);
    // a refused call leaves no plan to read
    let named = s.plan().is_some_and(|p| p.issues.iter().any(|i| i.text_key == "ai.issue.opening_outside"));
    assert!(refused || named, "a door past the wall end passes: {:?}", s.plan().map(|p| &p.issues));
}

#[test]
fn floors_ceilings_and_roofs_close_their_outline() {
    let mut f = fx();
    let (l0, l1) = (f.l0, f.l1);
    let mk = |name: &'static str, cat: &str, table: &'static str, level: i64, key: &str, ring: J, extra: J, ifc: &'static [&'static str], qty: fn(&Model, i64)| {
        let mut it = json!({"level": level});
        it[key] = ring;
        for (k, v) in extra.as_object().unwrap() {
            it[k] = v.clone();
        }
        Case {
            name,
            calls: vec![create(cat, None, json!([it]))],
            table,
            n: 1,
            level: Some(level),
            ty: Some(("stype", "slab_type")),
            ifc,
            qty: Some(qty),
        }
    };
    let cases = [
        mk("floor upper", "floor", "slab", l1, "outer", rect(0.0, 0.0, 10.0, 6.0), json!({}), &["IFCSLAB"][..], slab_60),
        mk("floor with hole", "floor", "slab", l0, "outer", rect(0.0, 0.0, 10.0, 6.0), json!({"holes": [rect(4.0, 2.0, 2.0, 2.0)]}), &["IFCSLAB"], slab_hole),
        mk("ceiling", "ceiling", "ceiling", l0, "outer", rect(0.0, 0.0, 10.0, 6.0), json!({"height": 2.7}), &["IFCCOVERING"], ceiling_60),
        mk("roof sloped", "roof", "roof", l1, "ring", rect(0.0, 0.0, 10.0, 6.0), json!({"slope": 30.0, "overhang": 0.0}), &["IFCROOF"], roof_slope),
    ];
    for c in cases {
        check(&mut f.ed, c);
    }
}

#[test]
fn stairs_ramps_and_railings_climb_between_levels() {
    let mut f = fx();
    let (l0, l1) = (f.l0, f.l1);
    check(
        &mut f.ed,
        Case {
            name: "stair",
            calls: vec![create("stair", None, json!([{"level": l0, "top_level": l1, "origin": [2, 2], "angle": 90}]))],
            table: "stair",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCSTAIR"],
            qty: Some(stair_rise),
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "stair u",
            calls: vec![create("stair", None, json!([{"level": l0, "top_level": l1, "origin": [30, 20], "shape": "u", "width": 1.2}]))],
            table: "stair",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCSTAIR"],
            qty: Some(stair_rise),
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "railing",
            calls: vec![create("railing", None, json!([{"path": [[20, 12, 0], [26, 12, 0]]}]))],
            table: "railing",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCRAILING"],
            qty: Some(railing_6),
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "ramp",
            calls: vec![create("ramp", None, json!([{"path": [[20, 20], [32, 20]]}]))],
            table: "ramp",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCRAMP"],
            qty: None,
        },
    );
}

/// The call-level `level` holds for every family, not only the classic ones.
#[test]
fn the_call_level_places_every_family_on_that_level() {
    let mut f = fx();
    let l1 = f.l1;
    // a level over "Upper", for the ramp to climb to
    add_level(&mut f.ed, "Roof", 6.0);
    let cases = [
        ("railing", "railing", json!({"path": [[20, 12, 0], [26, 12, 0]]}), &["IFCRAILING"][..]),
        ("ramp", "ramp", json!({"path": [[20, 20], [32, 20]]}), &["IFCRAMP"][..]),
        ("iso_footing", "iso_footing", json!({"at": [50, 0]}), &[][..]),
        ("raft", "raft", json!({"ring": rect(60.0, 0.0, 4.0, 4.0)}), &[][..]),
        ("wall", "wall", json!({"a": [20, 30], "b": [26, 30]}), WALL_IFC),
    ];
    for (cat, table, item, ifc) in cases {
        check(
            &mut f.ed,
            Case { name: cat, calls: vec![create(cat, Some(l1), json!([item]))], table, n: 1, level: Some(l1), ty: None, ifc, qty: None },
        );
    }
}

#[test]
fn columns_beams_and_braces_have_their_length() {
    let mut f = fx();
    let (l0, l1) = (f.l0, f.l1);
    let col = |name, items: J, level| Case {
        name,
        calls: vec![create("column", None, items)],
        table: "col",
        n: 1,
        level: Some(level),
        ty: Some(("mtype", "member_type")),
        ifc: &["IFCCOLUMN"],
        qty: Some(column_3 as fn(&Model, i64)),
    };
    check(&mut f.ed, col("column", json!([{"at": [20, 20]}]), l0));
    check(&mut f.ed, col("column rotated", json!([{"at": [24, 20], "rotation": 45}]), l0));
    check(&mut f.ed, col("column upper", json!([{"at": [28, 20], "level": l1}]), l1));
    check(&mut f.ed, col("column to a level", json!([{"at": [32, 20], "top_level": l1}]), l0));
    check(
        &mut f.ed,
        Case {
            name: "beam",
            calls: vec![create("beam", None, json!([{"a": [40, 20, 3], "b": [46, 20, 3]}]))],
            table: "beam",
            n: 1,
            level: Some(l0),
            ty: Some(("mtype", "member_type")),
            ifc: &["IFCBEAM"],
            qty: Some(beam_6),
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "brace",
            calls: vec![create("brace", None, json!([{"a": [50, 20, 0], "b": [54, 20, 3]}]))],
            table: "brace",
            n: 1,
            level: Some(l0),
            ty: Some(("mtype", "member_type")),
            ifc: MEMBER_IFC,
            qty: None,
        },
    );
}

#[test]
fn foundations_have_their_volume() {
    let mut f = fx();
    let l0 = f.l0;
    let mk = |name, cat: &'static str, item: J, qty: fn(&Model, i64)| Case {
        name,
        calls: vec![create(cat, None, json!([item]))],
        table: cat,
        n: 1,
        level: Some(l0),
        ty: None,
        ifc: &["IFCFOOTING", "IFCSLAB"],
        qty: Some(qty),
    };
    check(&mut f.ed, mk("iso footing", "iso_footing", json!({"at": [50, 0]}), iso_vol));
    check(&mut f.ed, mk("strip footing", "strip_footing", json!({"a": [50, 5], "b": [56, 5]}), strip_vol));
    check(&mut f.ed, mk("raft", "raft", json!({"ring": rect(60.0, 0.0, 4.0, 4.0)}), raft_vol));
}

#[test]
fn curtain_walls_ducts_pipes_and_components() {
    let mut f = fx();
    let l0 = f.l0;
    check(
        &mut f.ed,
        Case {
            name: "curtain wall",
            calls: vec![create("curtain", None, json!([{"a": [20, 30], "b": [26, 30], "height": 3.0}]))],
            table: "curtain_wall",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCCURTAINWALL"],
            qty: None,
        },
    );
    let system = tool(
        "create_elements",
        json!({"title": "System", "cat": "mep_system", "items": [{"name": "Supply 1", "kind": "supply_air"}]}),
    );
    check(
        &mut f.ed,
        Case {
            name: "duct",
            calls: vec![
                system,
                create("mep", None, json!([{"system": "mep_system:1", "domain": "duct", "width": 0.4, "height": 0.2,
                    "points": [[1, 1, 2.5], [8, 1, 2.5], [8, 5, 2.5]]}])),
            ],
            table: "mep_run",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCDUCTSEGMENT", "IFCFLOWSEGMENT"],
            qty: None,
        },
    );
    let comp_calls = vec![
        tool("define_family", json!({"title": "Table", "family": {
            "name": "QTable", "category": "furniture", "host": "none",
            "params": [{"name": "Length", "type": "length", "scope": "type", "unit": "mm", "default": 1600}],
            "forms": [{"name": "Top", "extrude": {"rect": ["0mm", "0mm", "Length", "800mm"]}, "z": ["720mm", "760mm"]}]}})),
        tool("create_type", json!({"title": "Type", "cat": "comp", "name": "Std", "fields": {"family": "QTable"}})),
        create("comp", None, json!([{"type": "comp_type:n1", "at": [2, 2, 0]}, {"type": "comp_type:n1", "at": [6, 2, 0], "rotation": 90}])),
    ];
    check(
        &mut f.ed,
        Case {
            name: "furniture",
            calls: comp_calls,
            table: "comp",
            n: 2,
            level: Some(l0),
            ty: Some(("ctype", "comp_type")),
            ifc: &["IFCFURNITURE", "IFCFURNISHINGELEMENT", "IFCBUILDINGELEMENTPROXY"],
            qty: None,
        },
    );
}

#[test]
fn rooms_zones_grids_levels_and_notes() {
    let mut f = fx();
    let l0 = f.l0;
    let rooms = check(
        &mut f.ed,
        Case {
            name: "room",
            calls: vec![create("room", None, json!([{"name": "Hall", "point": [5, 3]}]))],
            table: "room",
            n: 1,
            level: Some(l0),
            ty: None,
            ifc: &["IFCSPACE"],
            qty: Some(room_inside),
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "zone",
            calls: vec![create("zone", None, json!([{"name": "Public", "rooms": [format!("room:{}", rooms[0])]}]))],
            table: "zone",
            n: 1,
            level: None,
            ty: None,
            ifc: &["IFCZONE"],
            qty: None,
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "grid",
            calls: vec![create("grid", None, json!([{"name": "A", "a": [0, -2], "b": [0, 8]}, {"name": "1", "a": [-2, 0], "b": [12, 0]}]))],
            table: "grid",
            n: 2,
            level: None,
            ty: None,
            ifc: &["IFCGRIDAXIS"],
            qty: None,
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "level",
            calls: vec![tool("create_level", json!({"title": "Roof", "name": "Roof", "elevation": 6.0}))],
            table: "level",
            n: 1,
            level: None,
            ty: None,
            ifc: &["IFCBUILDINGSTOREY"],
            qty: None,
        },
    );
    check(
        &mut f.ed,
        Case {
            name: "note",
            calls: vec![create("anno", None, json!([{"kind": "text", "at": [1, 1], "text": "Check on site"}]))],
            table: "anno",
            n: 1,
            level: None,
            ty: None,
            ifc: &[],
            qty: None,
        },
    );
}

/// A scene that makes levels says how many beside its element count.
#[test]
fn a_scene_counts_the_levels_it_makes() {
    let mut f = fx();
    let scene = json!({
        "title": "Annex",
        "levels": [{"name": "Annex", "elevation": 9, "height": 3}, {"name": "Annex top", "elevation": 12}],
        "slabs": [{"level": "Annex", "polygon": rect(30.0, 0.0, 36.0, 5.0)}]
    });
    let (_s, p) = run(&mut f.ed, vec![tool("author_scene", scene)]);
    let results = tool_results(&p);
    let (text, err) = &results[0];
    assert!(!err, "{text}");
    let last = parsed(text);
    assert_eq!(last["levels_created"], 2, "{last}");
    assert_eq!(last["changes"]["created"], 1, "the element count stays elements only: {last}");
    assert_eq!(last["summary"], "created 1 element, 2 levels", "{last}");
}

/// UQ flat_70: a door centred 0.5 m from a corner (0.55 needed) was refused; it is moved in.
#[test]
fn a_door_a_few_centimetres_too_near_a_corner_is_moved_in() {
    let room = |off: f64| json!({"title": "Room", "rooms": [{"level": "Ground", "name": "Bed", "use": "bedroom",
        "polygon": [[0.0, 0.0], [3.5, 0.0], [3.5, 3.0], [0.0, 3.0]], "doors": [{"edge": 0, "offset": off}]}],
        "levels": [{"name": "Ground", "elevation": 0, "height": 3}]});
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, p) = run(&mut ed, vec![tool("author_scene", room(0.5))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    let mut ed = Editor::new_in_memory().unwrap();
    let (_s, p) = run(&mut ed, vec![tool("author_scene", room(0.2))]);
    let r = tool_results(&p);
    assert!(r[0].1 && r[0].0.contains("off edge"), "{}", r[0].0);
}
