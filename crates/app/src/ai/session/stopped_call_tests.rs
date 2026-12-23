// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A tool call that is stopped leaves the draft as it was before it, and a big honest call is
//! not stopped.
use super::*;
use ddc_geom::cancel;
use serde_json::json;

/// An empty project with a pipe section and a floor of 8 by 60 m.
fn run(tag: &str) -> PureRun {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    ed.model.add_member_type("CHS 88.9x5", &ddc_geom::member::Shape::Pipe { d: 0.0889, t: 0.005 }, "S355").unwrap();
    let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let slab_type = ed.model.add_slab_type("S", &[layer]).unwrap();
    let outer = vec![(-1.0, -1.0), (7.0, -1.0), (7.0, 59.0), (-1.0, 59.0)];
    let floor = ddc_model::SlabSpec { level: ed.level, slab_type, offset: 0.0, outer, holes: vec![] };
    ed.model.add_slab(&floor).unwrap();
    ed.reload().unwrap();
    PureRun::of_editor(&ed, tag)
}

fn columns(from: usize, n: usize) -> J {
    let items: Vec<J> =
        (from..from + n).map(|k| json!({"at": [(k % 50) as f64 * 2.0, (k / 50) as f64 * 3.0]})).collect();
    json!({"title": "Columns", "cat": "column", "items": items})
}

fn all_joined() -> J {
    json!({"title": "Joints", "action": "join", "target": {"filter": "category=column or category=floor"}})
}

fn count(r: &mut PureRun, table: &str) -> i64 {
    r.core.ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |x| x.get(0)).unwrap()
}

#[test]
fn a_thousand_columns_are_drawn_and_joined_to_their_floor() {
    let mut r = run("stop_big");
    for c in 0..5 {
        let o = r.call("create_elements", &columns(c * 200, 200));
        assert!(!o.is_error, "{}", o.text);
    }
    let o = r.call("join_elements", &all_joined());
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(count(&mut r, "col"), 1000);
    // the floor carries the 4 columns along x of each of the 20 rows
    assert_eq!(count(&mut r, "geom_join"), 80);
}

#[test]
fn thirty_storeys_of_columns_are_one_honest_call() {
    let mut r = run("stop_tower");
    assert!(!r.call("create_elements", &columns(0, 34)).is_error);
    let a = json!({"title": "Tower", "target": {"filter": "category=column"}, "count": 29, "step": 3});
    let o = r.call("repeat_storey", &a);
    assert!(!o.is_error, "{}", o.text);
    assert_eq!(count(&mut r, "col"), 34 * 30);
}

/// A draft of two items, 60 columns in all.
fn draft(tag: &str) -> PureRun {
    let mut r = run(tag);
    for (from, n) in [(0, 40), (50, 20)] {
        let o = r.call("create_elements", &columns(from, n));
        assert!(!o.is_error, "{}", o.text);
    }
    r
}

#[test]
fn a_stopped_call_leaves_the_draft_as_it_was() {
    for (tool, args) in [
        ("create_elements", columns(100, 20)),
        ("join_elements", all_joined()),
        ("drop_item", json!({"item": 1})),
        ("create_drawing_set", json!({"title": "Drawings"})),
    ] {
        let state = |r: &mut PureRun| (r.core.ed.model.content_hash().unwrap(), r.titles(), r.compiled().steps.len());
        let mut whole = draft("stop_whole");
        let c0 = cancel::checks();
        let o = whole.call(tool, &args);
        assert!(!o.is_error, "{tool}: {}", o.text);
        let looks = cancel::checks() - c0;
        for n in [1, looks / 2] {
            let mut r = draft("stop_mid");
            let was = state(&mut r);
            cancel::trip_at(Some(cancel::checks() + n.max(1)));
            let o = r.call(tool, &args);
            cancel::trip_at(None);
            if !o.is_error {
                // past its last look the call is whole
                assert!(n > 1, "{tool}: the first of {looks} looks stops it");
                assert_eq!(state(&mut r).1, state(&mut whole).1, "{tool} at look {n} of {looks}");
                continue;
            }
            assert!(o.text.contains("Nothing of this call is in the draft"), "{tool} {n}/{looks}: {}", o.text);
            assert_eq!(state(&mut r), was, "{tool} stopped at look {n} of {looks}");
            let next = r.call("create_elements", &columns(150, 5));
            assert!(!next.is_error, "{tool}: the next call works: {}", next.text);
            assert_eq!(count(&mut r, "col"), 65, "{tool}");
        }
    }
}

/// The card of a running set gets the count of its views.
#[test]
fn a_set_counts_its_views_on_the_card() {
    let mut r = draft("set_count");
    let cancel = CancelToken::new();
    let cx = CallCx { mode: Mode::Propose, cancel: &cancel, actor: "pure", lang: "en" };
    let card = crate::ai::tool_progress::begin(&r.core.tools_now, "create_drawing_set");
    let err = crate::ai::dset_tool::create_drawing_set(&mut r.core, &json!({"title": "D"}), &cx).err();
    assert_eq!(err, None);
    let (done, total) = card.counts();
    assert!(done > 1 && done <= total, "{done} of {total}");
}

/// 260 steel columns, each with a free foot: more than the first part of a batch of connections.
fn feet(tag: &str) -> PureRun {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let pipe = ddc_geom::member::Shape::Pipe { d: 0.1683, t: 0.008 };
    let member_type = ed.model.add_member_type("CHS 168x8", &pipe, "S355").unwrap();
    let specs: Vec<ddc_model::ColumnSpec> = (0..260)
        .map(|k| ddc_model::ColumnSpec {
            level: ed.level,
            top_level: None,
            member_type,
            structural: true,
            at: ((k % 20) as f64 * 3.0, (k / 20) as f64 * 3.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        })
        .collect();
    ed.model.add_columns(&specs).unwrap();
    ed.reload().unwrap();
    PureRun::of_editor(&ed, tag)
}

/// The end of the time in a later part keeps the parts before it, and the same call goes on.
#[test]
fn connections_cut_by_the_time_keep_their_finished_parts_and_go_on() {
    let args = json!({"title": "Feet", "type": "foot_plate"});
    let mut whole = feet("conn_whole");
    let c0 = cancel::checks();
    let o = whole.call("connect_members", &args);
    let looks = cancel::checks() - c0;
    assert!(!o.is_error && !o.text.contains("\"left\""), "{}", o.text);
    assert_eq!(count(&mut whole, "steel_conn"), 260);
    let solids = count(&mut whole, "solid");
    assert_eq!(whole.titles(), ["Feet".to_string(), "Feet (2)".to_string()]);

    // the last looks are the reading of the finished call; before them comes the second part
    let mut cut = None;
    for k in (8..20).rev() {
        let mut r = feet("conn_cut");
        cancel::trip_at(Some(cancel::checks() + looks * k / 20));
        let o = r.call("connect_members", &args);
        cancel::trip_at(None);
        if o.text.contains("\"left\"") {
            cut = Some((r, o));
            break;
        }
        assert!(!o.is_error, "stopped at {k}/20 with the first part whole: {}", o.text);
        assert_eq!(count(&mut r, "steel_conn"), 260, "{k}/20");
    }
    let (mut r, o) = cut.expect("a stop inside the second part");
    assert!(!o.is_error && o.text.contains("60 nodes are left"), "{}", o.text);
    assert_eq!(count(&mut r, "steel_conn"), 200);
    let o = r.call("connect_members", &args);
    assert!(!o.is_error && !o.text.contains("\"left\""), "{}", o.text);
    assert_eq!((count(&mut r, "steel_conn"), count(&mut r, "solid")), (260, solids));
    assert_eq!(r.compiled().steps.len(), whole.compiled().steps.len());

    // nothing is whole yet in the first part: the draft is as it was
    let mut r = feet("conn_first");
    let was = (r.core.ed.model.content_hash().unwrap(), r.titles());
    cancel::trip_at(Some(cancel::checks() + looks / 4));
    let o = r.call("connect_members", &args);
    cancel::trip_at(None);
    assert!(o.is_error && o.text.contains("Nothing of this call is in the draft"), "{}", o.text);
    assert_eq!((r.core.ed.model.content_hash().unwrap(), r.titles()), was);
}

#[test]
fn connections_count_on_the_card() {
    let mut r = feet("conn_count");
    let cancel = CancelToken::new();
    let cx = CallCx { mode: Mode::Propose, cancel: &cancel, actor: "pure", lang: "en" };
    let card = crate::ai::tool_progress::begin(&r.core.tools_now, "connect_members");
    let run = crate::ai::session::handler("connect_members").unwrap();
    assert!(run(&mut r.core, &json!({"title": "Feet", "type": "foot_plate"}), &cx).is_ok());
    assert_eq!(card.counts(), (260, 260));
}
