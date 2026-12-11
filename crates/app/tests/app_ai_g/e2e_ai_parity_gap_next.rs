// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A railing on a path, a ramp and a beam system made by the assistant end as the tools make
//! them: the model of the assistant's Apply equals the model a twin gets from the tool's clicks.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, count, dump_except};
use ddc_app::editor::{Editor, Sel};
use ddc_app::shell::EditorApp;
use ddc_app::tools::{arm, Kind};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::component::Hosting;
use ddc_geom::v2;
use ddc_model::{CompCategory, PasteOpts, PlaceLevel};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

/// Four walls on the ground level and an upper level for a ramp to climb to; the two levels.
pub fn fixture() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let l0 = ed.level;
    let l1 = add_level(&mut ed, "Upper", 3.0);
    for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))] {
        add_wall(&mut ed, l0, a, b);
    }
    ed.reload().unwrap();
    (ed, l0, l1)
}

/// The fixture with a slab and a ceiling over its room.
fn roofed() -> (Editor, i64, i64) {
    let (mut ed, l0, l1) = fixture();
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let st = ed
        .model
        .add_slab_type("Deck", &[ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
        .unwrap();
    ed.model.add_slab(&ddc_model::SlabSpec { level: l0, slab_type: st, offset: 0.0, outer: ring.clone(), holes: vec![] }).unwrap();
    ed.model.add_ceiling(&ddc_model::CeilingSpec { level: l0, slab_type: st, height: 2.7, outer: ring, holes: vec![] }).unwrap();
    ed.reload().unwrap();
    (ed, l0, l1)
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    ed.handle(Event::Move(v2(x, y)));
    ed.handle(Event::Click(v2(x, y)));
}

/// create_elements is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_tool(cat: &str, item: impl Fn(i64, i64) -> J, hand: impl Fn(&mut Editor)) {
    let (_, l0, l1) = fixture();
    let args = json!({"title": "New", "cat": cat, "level": l0, "items": [item(l0, l1)]});
    same_as_call("create_elements", args, cat, fixture, hand);
}

/// `tool` with `args`, then the rows of `table` as the hand tool leaves them in a twin.
fn same_as_call(name: &str, args: J, cat: &str, fx: fn() -> (Editor, i64, i64), hand: impl Fn(&mut Editor)) {
    let (mut ed, _, _) = fx();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{cat}: {results:?}");
    assert!(!results[0].1, "{cat}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{cat}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, _, _) = fx();
    let n = count(&twin.model, cat);
    hand(&mut twin);
    assert_eq!(count(&twin.model, cat), n + 1, "{cat}: the tool made nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), cat);
}

#[test]
fn a_railing_on_a_path_made_by_the_ai_matches_the_railing_tool() {
    same_as_tool("railing", |_, _| json!({"path": [[1.0, 6.0, 0.0], [6.0, 6.0, 0.0]]}), |ed| {
        arm(ed, Kind::Railing, Lang::En);
        click(ed, 1.0, 6.0);
        click(ed, 6.0, 6.0);
        ed.handle(Event::Key(Key::Enter));
    });
}

#[test]
fn a_ramp_made_by_the_ai_matches_the_ramp_tool() {
    same_as_tool("ramp", |_, l1| json!({"path": [[1.0, 6.0], [6.0, 6.0]], "top_level": l1}), |ed| {
        arm(ed, Kind::Ramp, Lang::En);
        ed.model_tool_mut().unwrap().opts.to_top = true;
        click(ed, 1.0, 6.0);
        click(ed, 6.0, 6.0);
        ed.handle(Event::Key(Key::Enter));
    });
}

fn beam_system(item: J, layout: Option<u8>) {
    same_as_tool("beam_system", move |_, _| item.clone(), |ed| {
        arm(ed, Kind::BeamSystem, Lang::En);
        let a = ed.model_tool_mut().unwrap();
        if let Some(l) = layout {
            a.opts.layout = l;
        }
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)] {
            click(ed, x, y);
        }
        ed.handle(Event::Key(Key::Enter));
    });
}

#[test]
fn a_beam_system_made_by_the_ai_matches_the_beam_system_tool() {
    let ring = json!([[0.0, 0.0], [6.0, 0.0], [6.0, 4.0], [0.0, 4.0]]);
    beam_system(json!({"ring": ring}), None);
}

#[test]
fn a_beam_system_layout_matches_the_tools_layout_choice() {
    let ring = json!([[0.0, 0.0], [6.0, 0.0], [6.0, 4.0], [0.0, 4.0]]);
    beam_system(json!({"ring": ring, "layout": "fixed_center"}), Some(1));
}

/// The first library family of the categories with that hosting: a device the point tool places
/// where it is clicked, and `place_fixtures` at the same point (a wall-hosted one finds the wall).
fn mep_point(kind: Kind, cats: &[CompCategory], host: Hosting, fx: fn() -> (Editor, i64, i64)) {
    let lib = ddc_model::library().unwrap_or_default();
    let f = lib
        .iter()
        .filter(|f| cats.contains(&f.category))
        .find(|f| std::mem::discriminant(&f.hosting) == std::mem::discriminant(&host) && !f.types.is_empty())
        .expect("a family with that hosting in the library");
    let (fam, ty) = (f.name.clone(), f.types[0].name.clone());
    let label = format!("{fam} : {ty}");
    let (mut probe, _, _) = fx();
    arm(&mut probe, kind, Lang::En);
    let z = probe.model_tool().unwrap().opts.z;
    let args = json!({"title": "Place", "items": [{"family": fam, "type": ty, "at": [3.0, 0.3, z]}]});
    same_as_call("place_fixtures", args, "comp", fx, |ed| {
        arm(ed, kind, Lang::En);
        let a = ed.model_tool_mut().unwrap();
        a.opts.ty = a.types.iter().position(|t| *t == label).expect("the family in the tool's list");
        click(ed, 3.0, 0.3);
    });
}

#[test]
fn a_fixture_placed_by_the_ai_matches_the_fixture_tool() {
    mep_point(Kind::Fixture, &[CompCategory::Plumbing], Hosting::Wall, fixture);
}

#[test]
fn a_device_placed_by_the_ai_matches_the_device_tool() {
    mep_point(Kind::Device, &[CompCategory::Electrical, CompCategory::Equipment], Hosting::None, fixture);
}

#[test]
fn a_ceiling_light_placed_by_the_ai_matches_the_light_tool() {
    mep_point(Kind::Light, &[CompCategory::Lighting], Hosting::Ceiling, roofed);
}

#[test]
fn a_floor_fixture_placed_by_the_ai_matches_the_fixture_tool() {
    mep_point(Kind::Fixture, &[CompCategory::Plumbing], Hosting::Floor, roofed);
}

/// A floor or ceiling family placed outside every slab and ceiling is placed free, and the reply
/// says there is no host and what to do.
fn unhosted_says_so(cats: &[CompCategory], host: Hosting, word: &str) {
    let lib = ddc_model::library().unwrap_or_default();
    let f = lib
        .iter()
        .filter(|f| cats.contains(&f.category))
        .find(|f| std::mem::discriminant(&f.hosting) == std::mem::discriminant(&host) && !f.types.is_empty())
        .expect("a family with that hosting in the library");
    let (mut ed, _, _) = roofed();
    let args = json!({"title": "Place", "items": [{"family": f.name, "type": f.types[0].name, "at": [40.0, 40.0, 0.0]}]});
    let (_, provider) = run(&mut ed, vec![tool("place_fixtures", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    let text = &results[0].0;
    assert!(text.contains("has no host") && text.contains(&format!("no {word} of level")), "{text}");
    assert!(text.contains(&format!("create the {word} first")), "the reply names the fix: {text}");
}

#[test]
fn a_light_outside_every_ceiling_says_it_has_no_host() {
    unhosted_says_so(&[CompCategory::Lighting], Hosting::Ceiling, "ceiling");
}

#[test]
fn a_fixture_outside_every_slab_says_it_has_no_host() {
    unhosted_says_so(&[CompCategory::Plumbing], Hosting::Floor, "slab");
}

/// Two walls on one level, the level current.
fn two_walls() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = add_level(&mut ed, "L1", 0.0);
    ed.level = level;
    let a = add_wall(&mut ed, level, (0.0, 0.0), (5.0, 0.0));
    let b = add_wall(&mut ed, level, (0.0, 4.0), (5.0, 4.0));
    (ed, a, b)
}

/// The assistant's Apply of `tool` on the wall `a` of the two walls.
fn ai_on_first_wall(tool_name: &str, extra: J) -> Editor {
    let (mut ed, a, _) = two_walls();
    let mut args = json!({"title": "Edit", "target": {"filter": format!("wall id={a}")}});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let (mut s, provider) = run(&mut ed, vec![tool(tool_name, args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);
    ed
}

#[test]
fn a_cut_made_by_the_ai_matches_the_cut_command() {
    let ed = ai_on_first_wall("delete_elements", json!({}));
    let (twin, a, _) = two_walls();
    let mut app = EditorApp::new(twin, None, "test".into());
    app.ed.selection = vec![Sel::Wall(a)];
    assert!(app.run("edit.cut"));
    assert_eq!(count(&app.ed.model, "wall"), 1, "the cut command removed nothing: {:?}", app.ed.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&app.ed.model, NOT_MODEL), "cut");
}

#[test]
fn a_paste_made_by_the_ai_matches_the_paste_command() {
    let ed = ai_on_first_wall("copy_elements", json!({"offsets": [[0.0, 2.0]]}));
    let (mut twin, a, _) = two_walls();
    let level = twin.level;
    let clip = twin.model.clip_copy_at(&[("wall", a)], level).unwrap();
    let opts = PasteOpts { dx: 0.0, dy: 2.0, level: PlaceLevel::Base(level) };
    twin.model.clip_paste(&clip, &opts).unwrap();
    assert_eq!(count(&twin.model, "wall"), 3, "the paste made no wall");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "paste");
}

/// A sample wall (second type, height 3.0, raised 0.5) and a target wall (first type, height 4.0, on the floor).
fn sample_and_target() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = add_level(&mut ed, "L1", 0.0);
    ed.level = level;
    assert!(ed.types.len() > 1, "the match test needs two wall types");
    let wall = |y: f64, base_offset: f64, height: f64, ty: usize, ed: &Editor| ddc_model::WallSpec {
        a: (0.0, y),
        b: (5.0, y),
        level,
        base_offset,
        height,
        wall_type: ed.types[ty].id,
        offset0: None,
    };
    let specs = [wall(0.0, 0.5, 3.0, 1, &ed), wall(4.0, 0.0, 4.0, 0, &ed)];
    let ids = ed.model.add_walls(&specs).unwrap();
    ed.reload().unwrap();
    (ed, ids[0], ids[1])
}

#[test]
fn matched_properties_made_by_the_ai_match_the_match_command() {
    let (mut ed, a, c) = sample_and_target();
    let sample_type = ed.types[1].name.clone();
    let args = json!({"title": "Match", "target": {"refs": [format!("wall:{c}")]},
        "set": {"type": sample_type, "height": 3.0, "base_offset": 0.5}});
    let (mut s, provider) = run(&mut ed, vec![tool("update_elements", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);

    let (mut twin, ta, tc) = sample_and_target();
    assert_eq!((a, c), (ta, tc));
    let n = twin.model.match_properties(("wall", ta), &[("wall", tc)]).unwrap();
    assert_eq!(n, 1, "the match command changed nothing");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "match");
}

#[test]
fn a_copy_to_another_level_made_by_the_ai_matches_paste_to_levels() {
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let l1 = add_level(&mut ed, "L1", 0.0);
        let l2 = add_level(&mut ed, "L2", 3.0);
        ed.level = l1;
        let a = add_wall(&mut ed, l1, (0.0, 0.0), (5.0, 0.0));
        (ed, l2, a)
    };
    let (mut ed, _, a) = build();
    let args = json!({"title": "Up", "target": {"filter": format!("wall id={a}")}, "offsets": [[0.0, 0.0, 3.0]]});
    let (mut s, provider) = run(&mut ed, vec![tool("copy_elements", args)]);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, &mut ed);

    let (mut twin, l2, ta) = build();
    let level = twin.level;
    let clip = twin.model.clip_copy_at(&[("wall", ta)], level).unwrap();
    twin.model.clip_paste_levels(&clip, &[l2]).unwrap();
    assert_eq!(count(&twin.model, "wall"), 2, "the paste made no wall");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "paste to levels");
}

/// Paste aligned onto another level (same x and y) is copy_elements with [0, 0, dz]; a copy in
/// place on the same level is refused as an overlap.
#[test]
fn a_copy_aligned_onto_another_level_matches_paste_aligned() {
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let l1 = add_level(&mut ed, "L1", 0.0);
        let l2 = add_level(&mut ed, "L2", 3.0);
        ed.level = l1;
        let a = add_wall(&mut ed, l1, (0.0, 0.0), (5.0, 0.0));
        (ed, l2, a)
    };
    let (mut ed, _, a) = build();
    let target = json!({"filter": format!("wall id={a}")});
    let same = json!({"title": "Same", "target": target, "offsets": [[0.0, 0.0]]});
    let up = json!({"title": "Up", "target": target, "offsets": [[0.0, 0.0, 3.0]]});
    let (mut s, provider) = run(&mut ed, vec![tool("copy_elements", same), tool("copy_elements", up)]);
    let results = tool_results(&provider);
    assert!(results[0].1 && results[0].0.contains("overlap"), "{}", results[0].0);
    assert!(!results[1].1, "{}", results[1].0);
    apply_and_check(&mut s, &mut ed);

    let (mut twin, l2, ta) = build();
    let level = twin.level;
    let clip = twin.model.clip_copy_at(&[("wall", ta)], level).unwrap();
    twin.model.clip_paste(&clip, &PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(l2) }).unwrap();
    assert_eq!(count(&twin.model, "wall"), 2, "the paste made no wall");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "paste aligned");
}

/// The classify dialog's codes are a text parameter Classification.<system>: add_param and
/// update_elements write the same parameter and values.
#[test]
fn classification_codes_set_by_the_ai_match_the_classify_dialog() {
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let l = ed.level;
        let a = add_wall(&mut ed, l, (0.0, 0.0), (5.0, 0.0));
        let b = add_wall(&mut ed, l, (5.0, 0.0), (5.0, 4.0));
        ed.reload().unwrap();
        (ed, a, b)
    };
    let (mut ed, a, b) = build();
    let param = json!({"title": "Uniclass", "name": "Classification.Uniclass", "ptype": "text", "cats": ["wall"], "group": "Classification"});
    let set = json!({"title": "Codes", "target": {"refs": [format!("wall:{a}"), format!("wall:{b}")]}, "set": {"Classification.Uniclass": "Ss_25_10"}});
    let (mut s, provider) = run(&mut ed, vec![tool("add_param", param), tool("update_elements", set)]);
    for (text, err) in tool_results(&provider) {
        assert!(!err, "{text}");
    }
    apply_and_check(&mut s, &mut ed);

    let (mut twin, ta, tb) = build();
    let ts = [("wall", ta, "wall"), ("wall", tb, "wall")];
    assert_eq!(ddc_app::classify_ui::assign(&mut twin, "Uniclass", Some("Ss_25_10"), &ts).unwrap(), 2);
    // a new parameter gets a fresh GUID, and the assistant's values carry their AI source
    ed.model.sql().execute("DELETE FROM value_src WHERE name='Classification.Uniclass'", []).unwrap();
    for m in [&ed.model, &twin.model] {
        m.sql().execute("UPDATE pparam SET guid='' WHERE name='Classification.Uniclass'", []).unwrap();
    }
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "classify");
}
