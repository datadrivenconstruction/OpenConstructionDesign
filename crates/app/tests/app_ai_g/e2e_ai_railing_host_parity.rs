// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A railing's host through the element API: a sketch railing the assistant puts on a stair edge
//! is the railing the pick-host tool places there, and back to a sketch it stays where it stood.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::click_edit as ce;
use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::tools::{arm, Kind};
use ddc_app::wall_tool::{Event, Key, Mode};
use ddc_geom::v2;
use ddc_model::{RailingHost, StairSpec, TypeScope};
use ddc_ui::i18n::Lang;
use e2e_ai_common::*;
use e2e_common::journal_len;
use serde_json::json;

/// A straight stair up +y from (2, 0) to a level 3 m above; the stair id.
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    let top = ed.model.add_level("Upper", 3.0).unwrap();
    let st = ed.model.add_stair(&StairSpec::straight(lv, top, (2.0, 0.0), std::f64::consts::FRAC_PI_2)).unwrap();
    ed.reload().unwrap();
    (ed, st)
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    ed.handle(Event::Move(v2(x, y)));
    ed.handle(Event::Click(v2(x, y)));
}

fn railings(ed: &Editor) -> Vec<i64> {
    ed.model.railings(ed.level).unwrap()
}

fn host(ed: &Editor, id: i64) -> String {
    api::own_value(&ed.model, "railing", id, "host").and_then(|r| r.value).expect("railing.host")
}

/// The railing tool: a sketch along y = 5 (`pick` false) or both edges of the clicked stair.
fn draw(ed: &mut Editor, pick: bool) {
    arm(ed, Kind::Railing, Lang::En);
    ed.model_tool_mut().unwrap().opts.pick = pick;
    if pick {
        click(ed, 2.0, 1.0);
    } else {
        click(ed, 0.0, 5.0);
        click(ed, 3.0, 5.0);
        ed.handle(Event::Key(Key::Enter));
    }
    ed.set_mode(Mode::Select);
}

fn set_by_assistant(ed: &mut Editor, id: i64, value: &str) {
    let (mut s, provider) = run(
        ed,
        vec![tool("elem_set", json!({"title": "Host", "ref": format!("railing:{id}"), "name": "host", "value": value}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{value}: {}", results[0].0);
    apply_and_check(&mut s, ed);
}

#[test]
fn a_sketch_railing_put_on_a_stair_edge_is_the_railing_the_pick_tool_places_there() {
    assert!(ce::keys("railing").contains(&"host"), "the bar edits the host by hand");
    let (mut hand, st) = fixture();
    draw(&mut hand, true);
    let placed = railings(&hand);
    assert_eq!(placed.len(), 2, "the pick tool rails both edges: {:?}", hand.status);

    for (side, word) in [(0u8, "left"), (1, "right")] {
        let want = placed.iter().map(|&id| hand.model.railing(id).unwrap()).find(|s| s.host == RailingHost::Stair { stair: st, side }).unwrap();
        assert_eq!(host(&hand, placed[usize::from(side)]), format!("stair {st} {word}"));

        let (mut b, st_b) = fixture();
        draw(&mut b, false);
        let id = railings(&b)[0];
        assert_eq!(host(&b, id), "path");
        set_by_assistant(&mut b, id, &format!("stair {st_b} {word}"));
        assert_eq!(railings(&b), vec![id], "{word}: the railing keeps its id");
        assert_eq!(b.model.railing(id).unwrap(), want, "{word}: the same railing as the tool's");
        assert!(b.model.railing_path(id).unwrap().is_empty(), "{word}: no sketch points left");
        assert_eq!(host(&b, id), format!("stair {st_b} {word}"));
    }
}

#[test]
fn a_stair_railing_made_a_sketch_stays_where_it_stood_and_undoes() {
    let (mut ed, st) = fixture();
    draw(&mut ed, true);
    let id = railings(&ed)[1];
    let before = ed.model.railing(id).unwrap();
    let path = ed.model.railing_geom(id).unwrap().path;
    set_by_assistant(&mut ed, id, "path");
    assert_eq!(host(&ed, id), "path");
    let after = ed.model.railing_geom(id).unwrap().path;
    assert_eq!(after.len(), path.len());
    for (a, b) in after.iter().zip(&path) {
        assert!((*a - *b).len() < 1e-9, "the sketch is where the stair edge was: {a:?} {b:?}");
    }
    assert_eq!(ed.model.railing(id).unwrap().height, before.height);
    ed.undo();
    assert_eq!(ed.model.railing(id).unwrap(), before, "one undo puts it back on the stair");
    assert_eq!(host(&ed, id), format!("stair {st} right"));
}

#[test]
fn a_wrong_host_changes_nothing_and_the_same_one_writes_nothing() {
    let (mut ed, st) = fixture();
    draw(&mut ed, false);
    let id = railings(&ed)[0];
    let set = |ed: &mut Editor, v: &str| api::set(&mut ed.model, "railing", id, "host", v, &TypeScope::Auto);
    let ops = journal_len(&ed.model);
    set(&mut ed, "path").unwrap();
    assert_eq!(journal_len(&ed.model), ops, "path on a sketch railing writes nothing");
    for bad in [format!("stair {st} up"), "stair 9999 left".into(), "wall 1 left".into(), "stair".into(), "".into()] {
        assert!(set(&mut ed, &bad).is_err(), "{bad} is refused");
        assert_eq!(journal_len(&ed.model), ops, "{bad} changed the model");
    }
    set(&mut ed, &format!("stair:{st} left")).unwrap();
    assert_eq!(journal_len(&ed.model), ops + 1, "one operation");
    let ops = journal_len(&ed.model);
    set(&mut ed, &format!("stair {st} left")).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "the same host writes nothing");
}

/// Railings the assistant makes along a ramp and a floor edge, then the assistant and the user
/// edit the hosts: the railings stand on the new edges. On a spiral stair it takes the outer side.
#[test]
fn railings_made_by_the_assistant_follow_later_edits_of_their_hosts() {
    let (mut ed, _) = fixture();
    let lv = ed.level;
    let top = ed.model.add_level("Over", 6.0).unwrap();
    let st = ed.model.add_slab_type("floor of the test", &[ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(20.0, 0.0), (26.0, 0.0), (26.0, 4.0), (20.0, 4.0)];
    let slab = ed.model.add_slab(&ddc_model::SlabSpec { level: lv, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    let mut s = ddc_model::RampSpec::new(lv, None, vec![(20.0, 10.0), (28.0, 10.0)]);
    s.top_offset = 0.5;
    ed.model.fit_ramp(&mut s).unwrap();
    let ramp = ed.model.add_ramp(&s).unwrap();
    let mut sp = StairSpec::straight(lv, top, (40.0, 0.0), 0.0);
    sp.shape = ddc_model::StairShape::Spiral { radius: 1.4, core: 0.1, turn: 2.0 * std::f64::consts::TAU };
    let spiral = ed.model.add_stair(&sp).unwrap();
    ed.reload().unwrap();
    let items = json!([
        {"ramp": format!("ramp:{ramp}"), "side": "right"},
        {"floor": format!("floor:{slab}"), "from": [21.0, 0.0], "to": [25.0, 0.0]},
        {"stair": format!("stair:{spiral}")}
    ]);
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", json!({"title": "Railings", "cat": "railing", "items": items}))]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let on = |ed: &Editor, t: &str, id: i64| {
        let v = ed.model.railings_on(t, id).unwrap();
        assert_eq!(v.len(), 1, "{t}");
        ed.model.railing_geom(v[0]).unwrap().path
    };
    let outer = on(&ed, "stair", spiral);
    assert!(outer.iter().all(|q| ((q.x - 40.0).hypot(q.y) - 1.4).abs() < 1e-6), "the outer side: {outer:?}");

    let wide = json!({"title": "Wider", "target": {"refs": [format!("ramp:{ramp}")]}, "set": {"width": 2.0}});
    let (mut s, provider) = run(&mut ed, vec![tool("update_elements", wide)]);
    assert!(!tool_results(&provider)[0].1, "{}", tool_results(&provider)[0].0);
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let edge = ed.model.ramp_layout(ramp).unwrap().edge_paths()[1].clone();
    let now = on(&ed, "ramp", ramp);
    assert!(now.len() == edge.len() && now.iter().zip(&edge).all(|(a, b)| (*a - *b).len() < 1e-9), "{now:?} {edge:?}");

    ed.model.set_slab_boundary(slab, &[(20.0, -1.0), (26.0, -1.0), (26.0, 4.0), (20.0, 4.0)], &[]).unwrap();
    let now = on(&ed, "slab", slab);
    assert!(now.len() == 2 && now.iter().all(|q| (q.y + 0.95).abs() < 1e-9), "{now:?}");

    // an outline without that edge: the answer and the status line say the railing stands alone now
    ed.reload().unwrap();
    let call = json!({"title": "Outline", "ref": format!("floor:{slab}"), "name": "outer", "value": "[[28,-1],[32,-5],[32,3]]"});
    let (mut s, provider) = run(&mut ed, vec![tool("elem_set", call)]);
    let (text, failed) = tool_results(&provider)[0].clone();
    let want = ddc_app::status::loose_text(1).unwrap();
    assert!(!failed && text.contains(&want), "{text}");
    apply_and_check(&mut s, &mut ed);
    drop(s);
    // the window settles the line every frame
    ed.settle_status();
    assert!(ed.status.as_deref().is_some_and(|s| s.contains(&want)), "{:?}", ed.status);
    assert!(ed.model.railings_on("slab", slab).unwrap().is_empty());
}
