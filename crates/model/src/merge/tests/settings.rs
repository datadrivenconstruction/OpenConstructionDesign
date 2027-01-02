// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedules and IFC classes of a category in a merge.

use serde_json::{json, Value as J};

use super::*;
use crate::{SchedulePlace, SheetDef};

fn save(m: &mut Model, list: &[J]) {
    m.set_schedule_defs(&json!({"v": 1, "schedules": list}).to_string()).unwrap();
}

fn list(m: &Model) -> Vec<J> {
    let text = m.schedule_defs().unwrap().unwrap_or_else(|| r#"{"schedules":[]}"#.into());
    serde_json::from_str::<J>(&text).unwrap()["schedules"].as_array().unwrap().clone()
}

fn def(id: i64, name: &str) -> J {
    json!({"id": id, "name": name, "cats": ["walls"], "columns": [{"col": "len"}], "filters": [], "sort": null, "group": [], "totals": false})
}

fn param(m: &mut Model, name: &str) -> i64 {
    m.add_param(&crate::ParamSpec {
        name: name.into(),
        ptype: crate::ParamType::Number,
        per_type: false,
        unit: String::new(),
        group: String::new(),
        guid: None,
        categories: vec!["wall".into()],
    })
    .unwrap()
}

fn merge(m: &mut Model, d: &Dir) -> (MergePlan, MergeReport) {
    let p = prepare(m, d);
    let plan = m.merge_preview(&p).unwrap();
    let rep = m.merge_apply(&p, &plan, &[]).unwrap();
    (plan, rep)
}

#[test]
fn a_new_schedule_arrives_with_its_parameters_levels_and_place_on_a_sheet() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let (a, b) = (param(&mut mine, "Mine"), param(&mut theirs, "Theirs"));
    let (la, lb) = (mine.add_level("Mine", 3.0).unwrap(), theirs.add_level("Theirs", 6.0).unwrap());
    assert_eq!((a, la), (b, lb), "both sides gave the same numbers");
    save(&mut mine, &[def(1, "Walls")]);
    let mut t = def(1, "Walls");
    t["columns"] = json!([{"col": format!("p:{b}")}, {"name": "Twice", "formula": format!("p:{b} * 2")}]);
    t["filters"] = json!([[format!("p:{b}"), format!("p:{b}")]]);
    t["levels"] = json!([lb]);
    save(&mut theirs, &[t]);
    let sheet = theirs.add_sheet(&SheetDef::new("A-1", "S")).unwrap();
    theirs.add_schedule_place(&SchedulePlace { sheet, schedule: format!("sched:1~{lb}"), pos: (10.0, 10.0) }).unwrap();
    drop(theirs);
    let before = mine.schedule_defs().unwrap();
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((plan.settings, plan.settings_left), (1, 0));
    assert_eq!((rep.settings, rep.settings_left), (1, 0));
    let id = |sql: &str| mine.db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    let p = id("SELECT id FROM pparam WHERE name='Theirs'");
    let l = id("SELECT id FROM level WHERE name='Theirs'");
    assert!(p != b && l != lb);
    let got = list(&mine);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], def(1, "Walls"), "mine is as it was");
    assert_eq!((&got[1]["id"], &got[1]["name"]), (&json!(2), &json!("Walls 2")));
    assert_eq!(got[1]["columns"], json!([{"col": format!("p:{p}")}, {"name": "Twice", "formula": format!("p:{p} * 2")}]));
    assert_eq!(got[1]["filters"], json!([[format!("p:{p}"), format!("p:{b}")]]), "the typed text stays");
    assert_eq!(got[1]["levels"], json!([l]));
    let key: String = mine.db.query_row("SELECT schedule FROM sheet_schedule", [], |r| r.get(0)).unwrap();
    assert_eq!(key, format!("sched:2~{l}"));

    let q = prepare(&mine, &d);
    let again = mine.merge_preview(&q).unwrap();
    assert!(again.nothing, "a second merge brings nothing: {again:?}");
    mine.undo().unwrap();
    assert_eq!(mine.schedule_defs().unwrap(), before);
}

#[test]
fn a_schedule_changed_on_both_sides_keeps_the_fields_of_this_side_and_is_counted() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| save(m, &[def(1, "A"), def(2, "B"), def(3, "C")]));
    let with = |mut j: J, k: &str, v: J| {
        j[k] = v;
        j
    };
    // A: different fields; B: the same field; C: only the colleague
    let (a, b) = (with(def(1, "A"), "totals", json!(true)), with(def(2, "B"), "group", json!(["type"])));
    save(&mut mine, &[a, b.clone(), def(3, "C")]);
    let (ta, tb) = (def(1, "A new"), with(def(2, "B"), "group", json!(["level"])));
    let c = with(def(3, "C"), "sort", json!({"col": "len", "asc": true}));
    save(&mut theirs, &[ta, tb, c.clone()]);
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((plan.settings, plan.settings_left, plan.nothing), (2, 1, false));
    assert_eq!((rep.settings, rep.settings_left), (2, 1));
    assert_eq!(list(&mine), [with(def(1, "A new"), "totals", json!(true)), b, c]);
}

fn doors(id: i64, name: &str) -> J {
    json!({"id": id, "name": name, "cats": ["doors"], "columns": [{"col": "w"}], "filters": [], "sort": null, "group": [], "totals": false})
}

#[test]
fn two_new_schedules_on_a_number_given_again_both_stay() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| save(m, &[def(1, "A"), def(2, "B")]));
    // each side deleted B and gave its number to a schedule of its own
    let mut rooms = doors(2, "Rooms");
    rooms["cats"] = json!(["rooms"]);
    save(&mut mine, &[def(1, "A"), rooms.clone()]);
    save(&mut theirs, &[def(1, "A"), doors(2, "Doors")]);
    let sheet = theirs.add_sheet(&SheetDef::new("A-1", "S")).unwrap();
    theirs.add_schedule_place(&SchedulePlace { sheet, schedule: "sched:2~all".into(), pos: (10.0, 10.0) }).unwrap();
    drop(theirs);
    let (_, rep) = merge(&mut mine, &d);
    assert_eq!((rep.settings, rep.settings_left), (1, 0));
    assert_eq!(list(&mine), [def(1, "A"), rooms, doors(3, "Doors")]);
    let key: String = mine.db.query_row("SELECT schedule FROM sheet_schedule", [], |r| r.get(0)).unwrap();
    assert_eq!(key, "sched:3~all");
}

#[test]
fn a_number_given_again_after_a_merge_brings_the_new_schedule_once() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    save(&mut mine, &[def(1, "Mine")]);
    save(&mut theirs, &[def(1, "Theirs")]);
    drop(theirs);
    merge(&mut mine, &d);
    let mut kept = def(2, "Theirs");
    kept["totals"] = json!(true);
    save(&mut mine, &[def(1, "Mine"), kept.clone()]);
    let maps = |m: &Model| -> Vec<i64> {
        let mut st = m.db.prepare("SELECT mine FROM merge_map WHERE tbl='schedule_def'").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        v
    };
    assert_eq!(maps(&mine), [2]);
    let mut theirs = open(&d.file("theirs.ddc"));
    save(&mut theirs, &[doors(1, "Doors")]);
    drop(theirs);
    let (_, rep) = merge(&mut mine, &d);
    // the deleted one was changed here: it stays and is counted
    assert_eq!((rep.settings, rep.settings_left), (1, 1));
    assert_eq!(list(&mine), [def(1, "Mine"), kept.clone(), doors(3, "Doors")]);
    assert_eq!(maps(&mine), [3]);
    mine.undo().unwrap();
    assert_eq!((list(&mine), maps(&mine)), (vec![def(1, "Mine"), kept.clone()], vec![2]));
    merge(&mut mine, &d);

    let mut theirs = open(&d.file("theirs.ddc"));
    let mut edited = doors(1, "Doors");
    edited["totals"] = json!(true);
    save(&mut theirs, &[edited]);
    drop(theirs);
    merge(&mut mine, &d);
    let mut here = doors(3, "Doors");
    here["totals"] = json!(true);
    assert_eq!(list(&mine), [def(1, "Mine"), kept, here], "the later edit finds its schedule");
}

#[test]
fn a_schedule_the_colleague_took_from_here_does_not_come_back_as_a_copy() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    save(&mut mine, &[def(1, "Mine")]);
    save(&mut theirs, &[doors(1, "Doors")]);
    mine.snapshot_to(&d.file("sent.ddc")).unwrap();
    let p = prepare_merge(&theirs.merge_lineage().unwrap(), &d.file("sent.ddc"), &d.file("their_work")).unwrap();
    let plan = theirs.merge_preview(&p).unwrap();
    theirs.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(list(&theirs), [doors(1, "Doors"), def(2, "Mine")]);
    drop(theirs);
    let (_, rep) = merge(&mut mine, &d);
    assert_eq!((rep.settings, rep.settings_left), (1, 0));
    assert_eq!(list(&mine), [def(1, "Mine"), doors(3, "Doors")]);
    let q = prepare(&mine, &d);
    let again = mine.merge_preview(&q).unwrap();
    assert!(again.nothing, "a second merge brings nothing: {again:?}");
}

#[test]
fn an_edit_of_a_schedule_whose_number_is_another_here_arrives() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| save(m, &[def(1, "A")]));
    save(&mut mine, &[doors(1, "Doors")]);
    let mut a = def(1, "A");
    a["totals"] = json!(true);
    save(&mut theirs, &[a.clone()]);
    drop(theirs);
    let (_, rep) = merge(&mut mine, &d);
    assert_eq!((rep.settings, rep.settings_left), (1, 0));
    a["id"] = json!(2);
    assert_eq!(list(&mine), [doors(1, "Doors"), a]);
}

#[test]
fn a_deleted_schedule_goes_unless_it_changed_or_a_sheet_here_shows_it() {
    let d = Dir::new();
    let all = [def(1, "A"), def(2, "B"), def(3, "C"), def(4, "D")];
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| save(m, &all));
    let mut b = def(2, "B");
    b["totals"] = json!(true);
    // D is deleted here and untouched there
    save(&mut mine, &[def(1, "A"), b.clone(), def(3, "C")]);
    let sheet = mine.add_sheet(&SheetDef::new("A-1", "S")).unwrap();
    mine.add_schedule_place(&SchedulePlace { sheet, schedule: "sched:3~all".into(), pos: (10.0, 10.0) }).unwrap();
    save(&mut theirs, &[def(4, "D")]);
    drop(theirs);
    let (_, rep) = merge(&mut mine, &d);
    assert_eq!((rep.settings, rep.settings_left), (1, 2));
    assert_eq!(list(&mine), [b, def(3, "C")]);
}

#[test]
fn a_class_of_a_category_arrives_and_this_side_keeps_its_own() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let cats: Vec<&str> = crate::class_categories().take(3).collect();
    mine.set_category_ifc_class(cats[1], Some("IfcLamp")).unwrap();
    mine.set_category_ifc_class(cats[2], Some("IfcLamp")).unwrap();
    theirs.set_category_ifc_class(cats[0], Some("IfcValve")).unwrap();
    theirs.set_category_ifc_class(cats[1], Some("IfcValve")).unwrap();
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((plan.settings, plan.settings_left), (1, 1));
    assert_eq!((rep.settings, rep.settings_left), (1, 1));
    let t = mine.ifc_class_table().unwrap();
    assert_eq!((t[cats[0]].as_str(), t[cats[1]].as_str(), t[cats[2]].as_str()), ("IfcValve", "IfcLamp", "IfcLamp"));
    mine.undo().unwrap();
    assert_eq!(mine.ifc_class_table().unwrap().len(), 2);
}

#[test]
fn an_empty_area_scheme_alone_is_something_to_merge() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| {
        m.add_area_scheme("Old").unwrap();
    });
    mine.delete_area_scheme("Old").unwrap();
    theirs.add_area_scheme("Rent").unwrap();
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((plan.nothing, plan.views, rep.views), (false, 1, 1));
    assert_eq!(mine.area_schemes().unwrap(), ["Rent"], "one deleted here stays deleted");
    let q = prepare(&mine, &d);
    assert!(mine.merge_preview(&q).unwrap().nothing);
    mine.undo().unwrap();
    assert!(mine.area_schemes().unwrap().is_empty());
}

#[test]
fn crops_and_scales_of_views_arrive_and_this_side_keeps_its_own() {
    use crate::{phases::ViewKey, AnnoView};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let (a, b) = ([0.0, 0.0, 4.0, 3.0], [1.0, 1.0, 5.0, 5.0]);
    let (la, lb) = (mine.add_level("Mine", 3.0).unwrap(), theirs.add_level("Theirs", 6.0).unwrap());
    assert_eq!(la, lb);
    mine.set_view_crop(ViewKey::Plan(la), Some(a)).unwrap();
    mine.set_anno_scale(AnnoView::Plan(c.level), 20.0).unwrap();
    theirs.set_view_crop(ViewKey::Plan(lb), Some(b)).unwrap();
    theirs.set_view_crop(ViewKey::Plan(c.level), Some(b)).unwrap();
    theirs.set_anno_scale(AnnoView::Plan(lb), 50.0).unwrap();
    theirs.set_anno_scale(AnnoView::Plan(c.level), 200.0).unwrap();
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((plan.views, plan.settings_left), (3, 1));
    assert_eq!((rep.views, rep.settings_left), (3, 1));
    let new: i64 = mine.db.query_row("SELECT id FROM level WHERE name='Theirs'", [], |r| r.get(0)).unwrap();
    assert_ne!(new, la);
    let crop = |m: &Model, l: i64| m.view_crop(ViewKey::Plan(l)).unwrap();
    assert_eq!((crop(&mine, la), crop(&mine, new), crop(&mine, c.level)), (Some(a), Some(b), Some(b)));
    let scale = |m: &Model, l: i64| m.anno_scale(AnnoView::Plan(l)).unwrap();
    assert_eq!((scale(&mine, new), scale(&mine, c.level)), (50.0, 20.0));
    let q = prepare(&mine, &d);
    assert!(mine.merge_preview(&q).unwrap().nothing);
    mine.undo().unwrap();
    assert_eq!((crop(&mine, la), crop(&mine, c.level), scale(&mine, c.level)), (Some(a), None, 20.0));
    assert_eq!(count(&mine, "anno_view_scale"), 1);
}

#[test]
fn a_category_keeps_the_default_tag_type_of_this_side() {
    use crate::{TagCat, TagType};
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let ty = |cat, name: &str| TagType { default: true, ..TagType::starter(cat, name) };
    mine.add_tag_type(&ty(TagCat::Wall, "Mine"), &[]).unwrap();
    theirs.add_tag_type(&ty(TagCat::Room, "Rooms"), &[]).unwrap();
    theirs.add_tag_type(&ty(TagCat::Wall, "Theirs"), &[]).unwrap();
    drop(theirs);
    merge(&mut mine, &d);
    let mut got: Vec<(String, bool)> = mine.tag_types().unwrap().into_iter().map(|t| (t.name, t.default)).collect();
    got.sort();
    assert_eq!(got, [("Mine".into(), true), ("Rooms".into(), true), ("Theirs".into(), false)]);
    mine.undo().unwrap();
    assert_eq!(mine.tag_types().unwrap().len(), 1);
}

#[test]
fn a_placed_key_keeps_its_total_line_and_its_part() {
    let mut map = |t: &str, id: i64| Ok(if t == "level" { id + 10 } else { id + 100 });
    for (key, want) in [
        ("sched:5~1+3", "sched:105~11+13"),
        ("walls~2@1", "walls~12@1"),
        ("walls~all", "walls~all"),
        ("sched:n:My ~ list", "sched:n:My ~ list"),
        ("rooms", "rooms"),
    ] {
        assert_eq!(super::super::settings::placed_key(key, &mut map).unwrap(), want);
    }
}

/// The colleague merges a copy of `mine` into their file.
fn sent_there(mine: &Model, theirs: &mut Model, d: &Dir) {
    mine.snapshot_to(&d.file("sent.ddc")).unwrap();
    let p = prepare_merge(&theirs.merge_lineage().unwrap(), &d.file("sent.ddc"), &d.file("their_work")).unwrap();
    let plan = theirs.merge_preview(&p).unwrap();
    theirs.merge_apply(&p, &plan, &[]).unwrap();
}

fn stored(m: &Model, key: &str) -> Option<J> {
    crate::drawq::stored(&m.db, key)
}

fn store(m: &mut Model, key: &str, v: J) {
    let key = key.to_string();
    m.op("drawq_style", move |db| Ok(((), 0, crate::drawq::store(db, &key, Some(&v))?))).unwrap();
}

#[test]
fn drawing_settings_arrive_entry_by_entry() {
    use crate::drawq::{LinePattern, Pen, Seg};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let pen = |name: &str, mm: f32| Pen { name: name.into(), columns: vec![(50, mm)] };
    let mut t = mine.drawq_pens().unwrap();
    assert!(t.set(pen("fine", 0.2)) && t.set(pen("mine", 0.3)));
    mine.set_drawq_pens(&t).unwrap();
    let mut t = theirs.drawq_pens().unwrap();
    assert!(t.set(pen("fine", 0.25)) && t.set(pen("bold", 0.6)) && t.set(pen("theirs", 0.4)) && t.remove("extra"));
    theirs.set_drawq_pens(&t).unwrap();
    let mut l = theirs.drawq_patterns().unwrap();
    assert!(l.set(LinePattern { name: "long".into(), segs: vec![Seg::Dash(6.0), Seg::Gap(2.0)] }));
    theirs.set_drawq_patterns(&l).unwrap();
    let ov = format!("ov:level:{}", c.level);
    let line = |pen: &str| json!({"cut": {"pen": pen, "pattern": "long", "color": null}});
    store(&mut mine, &ov, json!({"walls": line("extra")}));
    store(&mut theirs, &ov, json!({"slabs": line("theirs")}));
    store(&mut theirs, "ov:3d:0", json!({"roofs": line("bold")}));
    store(&mut theirs, &format!("acrop:level:{}", c.level), json!(12.5));
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((plan.nothing, plan.views, plan.settings_left), (false, 3, 0), "{plan:?}");
    assert_eq!(plan.more, [("pens", 2), ("patterns", 1)]);
    assert_eq!(plan.left_out, [("pens", 2)], "one changed on both sides, one still drawn with");
    assert_eq!((rep.views, &rep.more, &rep.left_out), (3, &plan.more, &plan.left_out));
    let pens = mine.drawq_pens().unwrap();
    let mm = |n: &str| pens.get(n).map(|p| p.at(50));
    assert_eq!((mm("fine"), mm("mine"), mm("bold"), mm("theirs")), (Some(0.2), Some(0.3), Some(0.6), Some(0.4)));
    assert!(mm("extra").is_some());
    assert!(mine.drawq_patterns().unwrap().get("long").is_some());
    assert_eq!(stored(&mine, &ov), Some(json!({"walls": line("extra"), "slabs": line("theirs")})));
    assert_eq!(stored(&mine, "ov:3d:0"), Some(json!({"roofs": line("bold")})));
    assert_eq!(stored(&mine, &format!("acrop:level:{}", c.level)), Some(json!(12.5)));
    let q = prepare(&mine, &d);
    assert!(mine.merge_preview(&q).unwrap().nothing);
    mine.undo().unwrap();
    assert_eq!(stored(&mine, &ov), Some(json!({"walls": line("extra")})));
    assert!(stored(&mine, "ov:3d:0").is_none() && stored(&mine, "patterns").is_none());
    assert!(mine.drawq_pens().unwrap().get("theirs").is_none());
}

#[test]
fn what_the_colleague_took_from_here_does_not_come_back() {
    use crate::{phases::ViewKey, AnnoView};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let (view, other) = (ViewKey::Plan(c.level), mine.add_level("Mine", 3.0).unwrap());
    mine.set_view_crop(view, Some([0.0, 0.0, 4.0, 3.0])).unwrap();
    mine.set_anno_scale(AnnoView::Plan(c.level), 20.0).unwrap();
    mine.set_view_crop(ViewKey::Plan(other), Some([0.0, 0.0, 1.0, 1.0])).unwrap();
    mine.add_area_scheme("Rent").unwrap();
    sent_there(&mine, &mut theirs, &d);
    assert!(theirs.view_crop(view).unwrap().is_some() && theirs.area_schemes().unwrap().len() == 1);
    theirs.add_level("Theirs", 9.0).unwrap();
    drop(theirs);
    mine.set_view_crop(view, None).unwrap();
    mine.set_anno_scale(AnnoView::Plan(c.level), 100.0).unwrap();
    mine.set_view_crop(ViewKey::Plan(other), Some([0.0, 0.0, 2.0, 2.0])).unwrap();
    mine.delete_area_scheme("Rent").unwrap();
    let (plan, _) = merge(&mut mine, &d);
    assert_eq!((plan.views, plan.settings_left), (0, 0), "{plan:?}");
    assert_eq!(mine.view_crop(view).unwrap(), None);
    assert_eq!(mine.view_crop(ViewKey::Plan(other)).unwrap(), Some([0.0, 0.0, 2.0, 2.0]));
    assert_eq!(mine.anno_scale(AnnoView::Plan(c.level)).unwrap(), 100.0);
    assert!(mine.area_schemes().unwrap().is_empty());
}

#[test]
fn issues_arrive_with_comments_and_the_elements_they_are_about() {
    use crate::{Topic, TopicEdit, TopicElem};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start_with(&d, |m, _| {
        m.topic_add(&Topic::new("Both")).unwrap();
        m.topic_add(&Topic::new("Gone here")).unwrap();
    });
    let id = |m: &Model, title: &str| -> i64 { m.db.query_row("SELECT id FROM issue WHERE title=?1", [title], |r| r.get(0)).unwrap() };
    let status = |s: &str| TopicEdit { status: Some(s.into()), ..Default::default() };
    let (a, b) = (mine.add_wall(&wall_spec(60.0, c.level, c.types.0)).unwrap(), theirs.add_wall(&wall_spec(70.0, c.level, c.types.0)).unwrap());
    assert_eq!(a, b);
    mine.topic_add(&Topic::new("Mine")).unwrap();
    mine.topic_delete(id(&mine, "Gone here")).unwrap();
    mine.topic_edit(id(&mine, "Both"), &TopicEdit { assignee: Some("Ann".into()), ..Default::default() }).unwrap();
    let mut t = Topic::new("Theirs");
    t.elements = vec![TopicElem::local("wall", b)];
    t.source = "clash".into();
    t.source_key = format!("wall:{b}|wall:{}", c.walls[0]);
    let new = theirs.topic_add(&t).unwrap();
    theirs.topic_comment_add(new, "Ben", "Look here").unwrap();
    let both = id(&theirs, "Both");
    theirs.topic_edit(both, &status("closed")).unwrap();
    theirs.topic_comment_add(both, "Ben", "Done").unwrap();
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!((&plan.more, &rep.more), (&vec![("issues", 2)], &vec![("issues", 2)]));
    assert!(plan.left_out.is_empty(), "{plan:?}");
    let got = mine.topic_get(id(&mine, "Theirs")).unwrap();
    assert_eq!((got.comments.len(), got.comments[0].text.as_str(), got.source_key.as_str()), (1, "Look here", ""));
    let wall = got.elements[0].id;
    assert_ne!(wall, a, "the wall with this number is mine");
    assert_eq!(mine.topic_all().unwrap().len(), 3, "the issue deleted here stays deleted");
    let got = mine.topic_get(id(&mine, "Both")).unwrap();
    assert_eq!((got.status.as_str(), got.assignee.as_str(), got.comments.len()), ("closed", "Ann", 1));
    let q = prepare(&mine, &d);
    let again = mine.merge_preview(&q).unwrap();
    assert!(again.nothing && again.left_out.is_empty(), "{again:?}");
    mine.undo().unwrap();
    let got = mine.topic_get(id(&mine, "Both")).unwrap();
    assert_eq!((got.status.as_str(), got.comments.len(), mine.topic_all().unwrap().len()), ("open", 0, 2));
}

#[test]
fn what_a_merge_leaves_out_is_named() {
    use crate::{phases::ViewKey, MeasureAnchor, MeasureKind, MeasurePin, MeasureSpec, Topic, TopicEdit};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start_with(&d, |m, _| {
        m.topic_add(&Topic::new("Both")).unwrap();
        m.add_attachment("shared.pdf", "application/pdf", b"x").unwrap();
    });
    let pin = |x: f64| MeasurePin { anchor: MeasureAnchor::Point([x, 0.0, 0.0]), fallback: [x, 0.0, 0.0] };
    let spec = MeasureSpec { kind: MeasureKind::Distance, view: ViewKey::Plan(c.level), pins: vec![pin(0.0), pin(2.0)], label: "Gap".into() };
    theirs.add_measures(&[spec]).unwrap();
    theirs.add_attachment("letter.pdf", "application/pdf", b"yy").unwrap();
    for (m, s) in [(&mut mine, "closed"), (&mut theirs, "resolved")] {
        m.topic_edit(1, &TopicEdit { status: Some(s.into()), ..Default::default() }).unwrap();
    }
    drop(theirs);
    let q = prepare(&mine, &d);
    let plan = mine.merge_preview(&q).unwrap();
    assert!(plan.nothing, "{plan:?}");
    assert_eq!(plan.left_out, [("issues", 1), ("measurements", 1), ("attachments", 1)]);
    let (_, rep) = merge(&mut mine, &d);
    assert_eq!(rep.left_out, plan.left_out);
    assert_eq!(mine.topic_get(1).unwrap().status, "closed");
    let q = prepare(&mine, &d);
    let again = mine.merge_preview(&q).unwrap();
    assert_eq!(again.left_out, [("measurements", 1), ("attachments", 1)], "a second look says it again");
}

/// The issue holds what it held before the merge, also in the saved file, and takes the merge again.
#[test]
fn an_undone_merge_of_an_issue_is_saved_and_can_be_done_again() {
    use crate::{Topic, TopicElem};
    let d = Dir::new();
    let on = |walls: &[i64]| walls.iter().map(|w| TopicElem::local("wall", *w)).collect::<Vec<_>>();
    let (mut mine, theirs, c) = start_with(&d, |m, c| {
        let hole = m.topic_add(&Topic { elements: on(&c.walls), ..Topic::new("Hole") }).unwrap();
        m.topic_add(&Topic { elements: on(&c.walls[..1]), ..Topic::new("Both") }).unwrap();
        m.topic_delete(hole).unwrap();
    });
    let id: i64 = theirs.db.query_row("SELECT id FROM issue WHERE title='Both'", [], |r| r.get(0)).unwrap();
    let mut t = theirs.topic_get(id).unwrap();
    t.elements = on(&c.walls[1..]);
    theirs.topic_import(&t).unwrap();
    drop(theirs);
    let before = mine.topic_all().unwrap();
    merge(&mut mine, &d);
    let merged = mine.topic_all().unwrap();
    assert_eq!(merged[0].elements.iter().map(|e| e.id).collect::<Vec<_>>(), c.walls[1..]);
    mine.undo().unwrap();
    assert_eq!(mine.topic_all().unwrap(), before);
    drop(mine);
    let mut mine = open(&d.file("mine.ddc"));
    assert_eq!(mine.topic_all().unwrap(), before);
    merge(&mut mine, &d);
    assert_eq!(mine.topic_all().unwrap(), merged);
    drop(mine);
    assert_eq!(open(&d.file("mine.ddc")).topic_all().unwrap(), merged);
}

#[test]
fn undo_of_a_merge_puts_the_elements_of_an_issue_back_when_row_numbers_were_free() {
    use crate::{Topic, TopicElem};
    let d = Dir::new();
    let about = |title: &str, walls: &[i64]| Topic {
        elements: walls.iter().map(|w| TopicElem::local("wall", *w)).collect(),
        ..Topic::new(title)
    };
    let (mut mine, theirs, c) = start_with(&d, |m, c| {
        m.topic_add(&about("First", &c.walls[..1])).unwrap();
        let hole = m.topic_add(&about("Hole", &c.walls)).unwrap();
        m.topic_add(&about("Both", &c.walls[..1])).unwrap();
        m.topic_delete(hole).unwrap();
    });
    let id: i64 = theirs.db.query_row("SELECT id FROM issue WHERE title='Both'", [], |r| r.get(0)).unwrap();
    let mut t = theirs.topic_get(id).unwrap();
    t.elements = about("", &c.walls[1..]).elements;
    theirs.topic_import(&t).unwrap();
    drop(theirs);
    let (plan, _) = merge(&mut mine, &d);
    assert_eq!(plan.more, [("issues", 1)]);
    let walls = |m: &Model| m.topic_get(id).unwrap().elements.iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(walls(&mine), c.walls[1..]);
    mine.undo().unwrap();
    assert_eq!(walls(&mine), c.walls[..1]);
    assert_eq!(count(&mine, "issue_elem"), 2);
}

#[test]
fn a_param_arriving_does_not_take_the_number_of_one_deleted_here() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let gone = param(&mut mine, "Gone");
    mine.delete_param(gone).unwrap();
    assert_eq!(param(&mut theirs, "New"), gone, "both sides gave the same number");
    drop(theirs);
    merge(&mut mine, &d);
    let got = mine.params().unwrap();
    assert_eq!(got[0].spec.name, "New");
    assert!(got[0].id > gone);
}

#[test]
fn colours_of_a_merged_schedule_are_noted_for_a_save_by_an_older_release() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let mut t = def(1, "Walls");
    t["format"] = json!([{"col": "len", "when": ">3", "color": "red"}]);
    save(&mut theirs, &[t.clone()]);
    drop(theirs);
    merge(&mut mine, &d);
    // 2.1.3 writes the row back without the field
    let bare = json!({"v": 1, "schedules": [def(1, "Walls")]}).to_string();
    mine.sql().execute("UPDATE meta SET value=?2 WHERE key=?1", rusqlite::params![crate::SCHEDULE_DEFS_KEY, bare]).unwrap();
    assert_eq!(list(&mine)[0]["format"], t["format"]);
}

#[test]
fn the_number_of_a_param_deleted_by_the_other_side_is_not_given_again() {
    let d = Dir::new();
    let mut gone = 0;
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| gone = param(m, "Gone"));
    theirs.delete_param(gone).unwrap();
    drop(theirs);
    merge(&mut mine, &d);
    assert!(mine.params().unwrap().is_empty(), "the deletion arrived");
    assert!(param(&mut mine, "New") > gone);
}

#[test]
fn what_the_colleague_hid_in_a_view_is_reported_as_left_out() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let plan_view = crate::phases::ViewKey::Plan(c.level);
    theirs.hide_in_view(plan_view, &[("wall".to_string(), 1)]).unwrap();
    mine.hide_in_view(plan_view, &[("wall".to_string(), 2)]).unwrap();
    drop(theirs);
    let (plan, rep) = merge(&mut mine, &d);
    assert_eq!(plan.left_out, [("view_graphics", 1)]);
    assert_eq!(rep.left_out, plan.left_out);
    assert_eq!(mine.view_hidden(plan_view).unwrap(), [("wall".to_string(), 2)]);
}
