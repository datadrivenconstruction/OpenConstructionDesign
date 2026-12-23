// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Calls a probe of the tools found unsafe or silent: an empty filter never takes the whole
//! model, a wrong name is refused with the valid ones, and no refusal shows Rust debug text.
use super::*;
use serde_json::json;

fn applied(r: &PureRun, ed: &mut Editor) {
    r.apply(ed, &ValueSrc::new(ddc_model::SrcKind::Ai, 1_700_000_000))
        .unwrap();
}

fn reply(o: &ToolOutcome) -> J {
    serde_json::from_str(&o.text).unwrap_or(J::Null)
}

/// Three walls on the default level, nothing else.
fn three_walls() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let m = &mut ed.model;
    let wt = m
        .add_wall_type(
            "W",
            &[ddc_model::LayerSpec {
                material: "c".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    for k in 0..3 {
        let x = f64::from(k) * 2.0;
        let w = ddc_model::WallSpec {
            a: (x, 0.0),
            b: (x, 5.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        };
        m.add_wall(&w).unwrap();
    }
    ed.reload().unwrap();
    ed
}

fn walls(ed: &Editor) -> i64 {
    ed.model
        .sql()
        .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn an_empty_filter_never_takes_the_whole_model() {
    let ed = three_walls();
    let n = crate::ai::rows::rows(&ed).len();
    assert!(n >= 3);
    let calls = [
        ("delete_elements", json!({"title": "t"})),
        (
            "update_elements",
            json!({"title": "t", "set": {"height": 4.0}}),
        ),
        ("move_elements", json!({"title": "t", "by": [1.0, 0.0]})),
        (
            "copy_elements",
            json!({"title": "t", "offsets": [[1.0, 0.0]]}),
        ),
        (
            "rotate_elements",
            json!({"title": "t", "center": [0.0, 0.0], "angle": 90.0}),
        ),
    ];
    for (tool, args) in calls {
        for blank in ["", "   "] {
            let mut r = PureRun::of_editor(&ed, "probe_blank");
            let mut args = args.clone();
            args["target"] = json!({"filter": blank});
            let o = r.call(tool, &args);
            assert!(o.is_error, "{tool} {blank:?} went through: {}", o.text);
            assert!(
                o.text.contains("\\\"all\\\": true") || o.text.contains("{\"all\": true}"),
                "{tool}: {}",
                o.text
            );
            assert!(
                o.text.contains(&format!("({n})")),
                "{tool}: names the count: {}",
                o.text
            );
            assert_eq!(reply(&o)["code"], "invalid_args", "{tool}: {}", o.text);
            assert!(r.core.plan.items.is_empty(), "{tool}: nothing is drafted");
        }
    }
}

#[test]
fn all_true_takes_every_element_and_says_how_many() {
    let mut ed = three_walls();
    let mut r = PureRun::of_editor(&ed, "probe_all");
    let o = r.call(
        "delete_elements",
        &json!({"title": "t", "target": {"all": true}}),
    );
    assert!(!o.is_error, "{}", o.text);
    assert!(
        reply(&o)["changes"]["deleted"]
            .as_u64()
            .is_some_and(|d| d >= 3),
        "the reply counts them: {}",
        o.text
    );
    applied(&r, &mut ed);
    assert_eq!(walls(&ed), 0);
    let mut r = PureRun::of_editor(&ed, "probe_all_false");
    let o = r.call(
        "delete_elements",
        &json!({"title": "t", "target": {"all": false}}),
    );
    assert!(
        o.is_error && o.text.contains("all must be true"),
        "{}",
        o.text
    );
}

#[test]
fn a_field_create_elements_does_not_read_is_refused_with_the_nearest_name() {
    let ed = three_walls();
    let mut r = PureRun::of_editor(&ed, "probe_fields");
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 9], "b": [5, 9], "heigth": 3.0}]}),
    );
    assert!(o.is_error, "{}", o.text);
    assert!(
        o.text.contains("unknown field heigth") && o.text.contains("did you mean height"),
        "{}",
        o.text
    );
    let o = r.call(
        "create_elements",
        &json!({"title": "t", "cat": "room", "items": [{"pts": [[0, 0], [1, 0], [1, 1]]}]}),
    );
    assert!(
        o.is_error && o.text.contains("unknown field pts") && o.text.contains("point"),
        "{}",
        o.text
    );
    let o = r.call("create_elements", &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 9], "b": [5, 9], "colour": "red"}]}));
    assert!(
        o.is_error && o.text.contains("unknown field colour"),
        "{}",
        o.text
    );
    assert!(r.core.plan.items.is_empty(), "nothing is drafted");
    let o = r.call("create_elements", &json!({"title": "t", "cat": "wall", "items": [{"a": [0, 9], "b": [5, 9], "height": 3.0, "level": 1}]}));
    assert!(
        !o.is_error,
        "the fields it reads still go through: {}",
        o.text
    );
}

#[test]
fn a_query_naming_a_missing_category_or_level_is_refused_with_the_valid_ones() {
    let ed = three_walls();
    let mut r = PureRun::of_editor(&ed, "probe_query");
    let o = r.call("query_elements", &json!({"filter": "category=wal"}));
    assert!(
        o.is_error && o.text.contains("did you mean wall"),
        "{}",
        o.text
    );
    let name: String = ed
        .model
        .sql()
        .query_row("SELECT name FROM level WHERE id=?1", [ed.level], |r| {
            r.get(0)
        })
        .unwrap();
    for f in ["level=\"Nope\"", "level=99"] {
        let o = r.call("query_elements", &json!({"filter": f}));
        assert!(
            o.is_error && o.text.contains(&name),
            "{f}: lists the levels: {}",
            o.text
        );
    }
    // the same rule guards an edit by filter
    let o = r.call(
        "delete_elements",
        &json!({"title": "t", "target": {"filter": "category=wal"}}),
    );
    assert!(
        o.is_error && o.text.contains("did you mean wall"),
        "{}",
        o.text
    );
    // what exists still answers
    let o = r.call(
        "query_elements",
        &json!({"filter": format!("category=wall and level=\"{name}\"")}),
    );
    assert!(!o.is_error && reply(&o)["total"] == 3, "{}", o.text);
}

#[test]
fn norms_check_refuses_a_typology_it_does_not_know() {
    let ed = three_walls();
    let mut r = PureRun::of_editor(&ed, "probe_norms");
    let o = r.call(
        "norms_check",
        &json!({"pack": "generic", "typology": "spaceship"}),
    );
    assert!(o.is_error, "{}", o.text);
    assert!(
        o.text.contains("unknown typology") && o.text.contains("office"),
        "{}",
        o.text
    );
    let o = r.call(
        "norms_check",
        &json!({"pack": "generic", "typology": "offce"}),
    );
    assert!(
        o.is_error && o.text.contains("did you mean office"),
        "{}",
        o.text
    );
    let o = r.call(
        "norms_check",
        &json!({"pack": "generic", "typology": "office"}),
    );
    assert!(!o.is_error, "{}", o.text);
}

/// `Name { field: 1 }` or `Name("text")`: how `{:?}` prints an enum, never words for a person.
fn debug_text(s: &str) -> Option<String> {
    let cs: Vec<char> = s.chars().collect();
    for (i, w) in cs.windows(3).enumerate() {
        let after_word = i > 0 && cs[i - 1].is_ascii_alphanumeric() && {
            let start = cs[..i]
                .iter()
                .rposition(|c| !c.is_ascii_alphanumeric())
                .map_or(0, |k| k + 1);
            cs[start].is_ascii_uppercase() && cs[start..i].iter().any(char::is_ascii_lowercase)
        };
        if !after_word {
            continue;
        }
        let struct_like = w[0] == ' ' && w[1] == '{' && w[2] == ' ';
        let tuple_like = w[0] == '(' && (w[1] == '"' || w[1] == '\\');
        if struct_like || tuple_like {
            let from = i.saturating_sub(20);
            return Some(cs[from..(i + 20).min(cs.len())].iter().collect());
        }
    }
    None
}

#[test]
fn the_debug_text_finder_finds_what_it_must() {
    assert!(debug_text("geometry: ZeroLength { strip: 0 }").is_some());
    assert!(debug_text("tool: Damaged(\"file is not a database\")").is_some());
    assert!(debug_text("slab boundary: ZeroArea { ring: 0 }").is_some());
    assert_eq!(
        debug_text("give the target {\"all\": true} to take all"),
        None
    );
    assert_eq!(debug_text("Level 1 (wall:3) is held"), None);
}

#[test]
fn no_refusal_shows_rust_debug_text_or_reads_as_an_editor_failure() {
    let fx = crate::geom_props::tests::fixture();
    let ed = fx.ed;
    let lv = ed.level;
    let name: String = ed
        .model
        .sql()
        .query_row("SELECT name FROM level WHERE id=?1", [lv], |r| r.get(0))
        .unwrap();
    let wall = format!("wall:{}", fx.ids["wall"]);
    let calls = [
        (
            "create_elements",
            json!({"title": "t", "cat": "wall", "items": [{"a": [1, 1], "b": [1, 1]}]}),
        ),
        (
            "create_elements",
            json!({"title": "t", "cat": "floor", "items": [{"outer": [[0, 0], [0, 0], [4, 0], [4, 4]]}]}),
        ),
        (
            "create_elements",
            json!({"title": "t", "cat": "floor", "items": [{"outer": [[0, 0], [2, 0], [4, 0]]}]}),
        ),
        (
            "create_elements",
            json!({"title": "t", "cat": "floor", "items": [{"outer": [[0, 0], [4, 4], [4, 0], [0, 4]]}]}),
        ),
        (
            "move_elements",
            json!({"title": "t", "target": {"refs": [wall]}, "by": [1e300, 0]}),
        ),
        ("create_schedule", json!({"cat": "ufo"})),
        ("delete_level", json!({"title": "t", "level": name})),
        ("query_elements", json!({"filter": "category=ufo"})),
    ];
    // a model without fixtures: nothing to route to
    let bare = three_walls();
    let bl = bare.level;
    let routes = [
        (
            "route_mep",
            json!({"title": "t", "kind": "cold", "level": bl, "from": {"riser": [0.2, 0.2]}}),
        ),
        (
            "route_mep",
            json!({"title": "t", "kind": "cold", "level": bl, "from": {"riser": [0.2]}}),
        ),
        (
            "route_mep",
            json!({"title": "t", "kind": "cold", "level": bl, "from": {"riser": [0.2, 0.2]}, "size_mm": -5}),
        ),
    ];
    let mut bad = vec![];
    for (on, (tool, args)) in calls
        .into_iter()
        .map(|c| (&ed, c))
        .chain(routes.into_iter().map(|c| (&bare, c)))
    {
        let mut r = PureRun::of_editor(on, "probe_debug");
        let o = r.call(tool, &args);
        let v = reply(&o);
        if let Some(d) = debug_text(&o.text) {
            bad.push(format!("{tool} {args}: debug text {d:?} in {}", o.text));
        }
        if o.is_error && (v["code"] == "failed" || v["refused"]["code"] == "internal") {
            bad.push(format!(
                "{tool} {args}: reads as an editor failure: {}",
                o.text
            ));
        }
        if !o.is_error {
            bad.push(format!("{tool} {args}: went through: {}", o.text));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
