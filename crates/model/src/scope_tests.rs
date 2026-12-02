// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Work wanted: round trip, undo, inheritance and override, copies, deletes, unknown subjects.

use super::*;
use crate::wall_types::{Align, LayerFn, TypeLayer};
use crate::{LayerSpec, RoomSpec, WallSpec, ZoneSpec};

struct Fx {
    m: Model,
    walls: [i64; 4],
    wtype: i64,
    room: i64,
    zone: i64,
}

/// A closed 5 x 4 m room in a zone.
fn fx() -> Fx {
    build(Model::open(":memory:").unwrap())
}

fn build(mut m: Model) -> Fx {
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |m: &str, t| LayerSpec { material: m.into(), thickness: t };
    let wtype = m.add_wall_type("w", &[layer("brick", 0.2), layer("plaster", 0.02)]).unwrap();
    let p = [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    let walls = [0, 1, 2, 3].map(|i| {
        m.add_wall(&WallSpec {
            a: p[i],
            b: p[(i + 1) % 4],
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wtype,
            offset0: None,
        })
        .unwrap()
    });
    let room = m
        .add_room(&RoomSpec {
            level,
            name: "R".into(),
            number: "1".into(),
            point: (2.0, 2.0),
            height: 2.7,
        })
        .unwrap();
    let zone = m.add_zone(&ZoneSpec { name: "Z".into(), rooms: vec![room] }).unwrap();
    Fx { m, walls, wtype, room, zone }
}

fn work(m: &mut Model, text: &str, on: Subject) -> i64 {
    m.add_intent(&IntentSpec {
        text: text.into(),
        lang: "en".into(),
        author: "Ann".into(),
        at: 100,
        on: vec![on],
        ..Default::default()
    })
    .unwrap()
}

fn wall(id: i64) -> Subject {
    Subject::new("wall", id)
}

fn texts(m: &Model, s: &Subject) -> Vec<String> {
    let e = m.scope_effective(s).unwrap();
    e.intents.into_iter().map(|x| x.value.text).collect()
}

#[test]
fn text_is_kept_as_written_and_every_step_undoes() {
    let mut f = fx();
    let said = "Reparar \u{e9}l muro; \u{6253}\u{78e8} & \"repaint\" twice";
    let id = work(&mut f.m, said, wall(f.walls[0]));
    let was = f.m.intent(id).unwrap();
    assert_eq!((was.text.as_str(), was.created, was.done), (said, 100, false));
    assert!(!was.uid.is_empty());
    f.m.edit_intent(id, "other words", "Bob", 200).unwrap();
    let now = f.m.intent(id).unwrap();
    assert_eq!((now.author.as_str(), now.created, now.edited), ("Bob", 100, 200));
    assert_eq!(now.uid, was.uid, "the lasting id survives an edit");
    f.m.undo().unwrap();
    assert_eq!(f.m.intent(id).unwrap(), was);
    f.m.set_intent_done(id, true).unwrap();
    f.m.undo().unwrap();
    assert_eq!(f.m.intent(id).unwrap(), was);
    f.m.delete_intent(id).unwrap();
    assert!(f.m.intents().unwrap().is_empty());
    f.m.undo().unwrap();
    assert_eq!(f.m.intent(id).unwrap(), was);
    f.m.undo().unwrap();
    assert!(f.m.intents().unwrap().is_empty());
}

#[test]
fn saved_file_gives_the_same_work_and_facts_back() {
    let p = std::env::temp_dir().join(format!("ddc_scope_rt_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&p);
    let path = p.to_str().unwrap().to_string();
    let mut f = build(Model::open(&path).unwrap());
    let w = wall(f.walls[0]);
    let id = work(&mut f.m, "replace", w.clone());
    f.m.set_intent_on(id, &[wall(f.walls[1])], false).unwrap();
    let mut spec = FactSpec::new(w.clone(), "depth", "", "mm");
    spec.range = Some((20.0, 30.0));
    spec.moment = Moment::Before;
    f.m.set_fact(&spec).unwrap();
    f.m.add_place("road patch").unwrap();
    let tu = f.m.ensure_type_uid("wall_type", f.wtype).unwrap();
    let (a, b, c) = (f.m.intents().unwrap(), f.m.facts().unwrap(), f.m.places().unwrap());
    let wtype = f.wtype;
    drop(f);
    let m = Model::open(&path).unwrap();
    assert_eq!((m.intents().unwrap(), m.facts().unwrap(), m.places().unwrap()), (a, b, c));
    assert_eq!(m.type_uid("wall_type", wtype).unwrap(), Some(tu));
    drop(m);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_file_without_the_tables_opens_and_takes_work() {
    let mut f = fx();
    f.m.sql()
        .execute_batch(
            "DROP TABLE scope_intent; DROP TABLE scope_on; DROP TABLE scope_fact; \
             DROP TABLE scope_place; DROP TABLE scope_type_uid;",
        )
        .unwrap();
    assert!(f.m.intents().unwrap().is_empty() && f.m.facts().unwrap().is_empty());
    migrate(f.m.sql()).unwrap();
    work(&mut f.m, "x", Subject::project());
    assert_eq!(f.m.intents().unwrap().len(), 1);
}

#[test]
fn work_comes_down_from_project_zone_and_group_with_its_origin() {
    let mut f = fx();
    let w = wall(f.walls[0]);
    let (_, inst) = f.m.group_create("G", &[("wall", f.walls[0])]).unwrap();
    let subs = [
        Subject::project(),
        Subject::new(ZONE, f.zone),
        Subject::new(GROUP, inst),
        w.clone(),
    ];
    for (i, s) in subs.iter().enumerate() {
        work(&mut f.m, &format!("t{i}"), s.clone());
    }
    let e = f.m.scope_effective(&w).unwrap();
    let from: Vec<_> = e.intents.iter().map(|x| (x.from.clone(), x.inherited)).collect();
    let want: Vec<_> = subs.iter().map(|s| (s.clone(), *s != w)).collect();
    assert_eq!(from, want);
    // the room is in the zone but not in the group
    assert_eq!(texts(&f.m, &Subject::new("room", f.room)), ["t0", "t1"]);
    // a layer follows its wall
    assert_eq!(texts(&f.m, &Subject::part("wall", f.walls[0], "layer:1")).len(), 4);
}

#[test]
fn switched_off_work_comes_back_when_the_override_is_removed() {
    let mut f = fx();
    let (w0, w1) = (wall(f.walls[0]), wall(f.walls[1]));
    let zone = Subject::new(ZONE, f.zone);
    let id = work(&mut f.m, "paint", zone.clone());
    f.m.set_intent_on(id, std::slice::from_ref(&w0), false).unwrap();
    assert!(texts(&f.m, &w0).is_empty());
    assert_eq!(f.m.scope_effective(&w0).unwrap().excluded.len(), 1);
    assert_eq!(texts(&f.m, &w1), ["paint"]);
    f.m.clear_intent_on(id, std::slice::from_ref(&w0)).unwrap();
    assert_eq!(texts(&f.m, &w0), ["paint"]);
    f.m.undo().unwrap();
    assert!(texts(&f.m, &w0).is_empty());
    f.m.undo().unwrap();
    assert_eq!(texts(&f.m, &w0), ["paint"]);
    assert!(f.m.clear_intent_on(id, &[zone]).is_err());
    assert_eq!(texts(&f.m, &w0), ["paint"], "a refused change leaves everything as it was");
}

#[test]
fn nearest_fact_wins_and_its_removal_brings_the_inherited_one_back() {
    let mut f = fx();
    let w = wall(f.walls[0]);
    f.m.set_fact(&FactSpec::new(Subject::project(), "height", "2", "m")).unwrap();
    let own = f.m.set_fact(&FactSpec::new(w.clone(), "height", "3", "m")).unwrap();
    let get = |m: &Model| {
        let e = m.scope_effective(&w).unwrap();
        (e.facts[0].value.spec.value.clone(), e.facts[0].from.clone(), e.facts.len())
    };
    assert_eq!(get(&f.m), ("3".to_string(), w.clone(), 1));
    f.m.delete_fact(own).unwrap();
    assert_eq!(get(&f.m), ("2".to_string(), Subject::project(), 1));
    f.m.undo().unwrap();
    assert_eq!(get(&f.m), ("3".to_string(), w.clone(), 1));
}

#[test]
fn two_values_at_one_step_are_a_conflict_and_a_nearer_one_settles_it() {
    let mut f = fx();
    let w = wall(f.walls[0]);
    let (_, inst) = f.m.group_create("G", &[("wall", f.walls[0])]).unwrap();
    f.m.set_fact(&FactSpec::new(Subject::new(GROUP, inst), "depth", "1", "m")).unwrap();
    f.m.set_fact(&FactSpec::new(Subject::new("wall_type", f.wtype), "depth", "2", "m")).unwrap();
    let e = f.m.scope_effective(&w).unwrap();
    assert!(e.facts.is_empty());
    assert_eq!((e.conflicts.len(), e.conflicts[0].len()), (1, 2));
    f.m.set_fact(&FactSpec::new(w.clone(), "depth", "3", "m")).unwrap();
    let e = f.m.scope_effective(&w).unwrap();
    assert!(e.conflicts.is_empty());
    assert_eq!(e.facts[0].value.spec.value, "3");
}

#[test]
fn unknown_subjects_parts_and_empty_input_are_refused() {
    let mut f = fx();
    let spec = |on: Vec<Subject>, text: &str| IntentSpec { text: text.into(), on, ..Default::default() };
    let w = f.walls[0];
    for s in [
        wall(9999),
        Subject::new("zone", 9999),
        Subject::new("place", 1),
        Subject::new("nonsense", 1),
        Subject::new("op", 1),
        Subject::new(PROJECT, 3),
        Subject::part("wall", w, "layer:7"),
        Subject::part("wall", w, "layer:x"),
        Subject::part("wall", w, "side"),
        Subject::part("wall", w, "face: "),
    ] {
        assert!(f.m.add_intent(&spec(vec![s.clone()], "t")).is_err(), "{s:?}");
        assert!(f.m.set_fact(&FactSpec::new(s.clone(), "n", "1", "")).is_err(), "{s:?}");
        assert!(f.m.scope_effective(&s).is_err(), "{s:?}");
    }
    assert!(f.m.add_intent(&spec(vec![], "t")).is_err());
    assert!(f.m.add_intent(&spec(vec![Subject::project()], "  ")).is_err());
    let id = work(&mut f.m, "t", Subject::project());
    assert!(f.m.set_intent_on(id, &[wall(9999)], true).is_err());
    assert!(f.m.set_intent_on(id + 1, &[wall(w)], true).is_err());
    assert!(f.m.edit_intent(id, " ", "a", 1).is_err());
    assert!(f.m.set_fact(&FactSpec::new(Subject::project(), "n", "", "")).is_err(), "unknown is no row");
    assert_eq!((f.m.intents().unwrap().len(), f.m.facts().unwrap().len()), (1, 0));
}

#[test]
fn assumed_and_extracted_facts_count_only_once_confirmed() {
    let mut f = fx();
    let mut s = FactSpec::new(wall(f.walls[0]), "area", "4", "m2");
    s.source = FactSource::Extracted;
    assert!(f.m.set_fact(&s).is_err(), "no words, no extracted fact");
    s.evidence = "about 4 m2".into();
    let id = f.m.set_fact(&s).unwrap();
    assert!(!f.m.facts().unwrap()[0].counts());
    assert!(f.m.confirm_fact(id, " ", 5).is_err());
    f.m.confirm_fact(id, "Ann", 5).unwrap();
    let fact = f.m.facts().unwrap().remove(0);
    assert!(fact.counts());
    s.value = "5".into();
    f.m.set_fact(&s).unwrap();
    let now = f.m.facts().unwrap().remove(0);
    assert!(!now.counts(), "a changed value needs a new confirmation");
    assert_eq!(now.spec.uid, fact.spec.uid);
    f.m.undo().unwrap();
    assert_eq!(f.m.facts().unwrap().remove(0), fact);
    assert_eq!(FactSource::parse("measured"), None);
    assert!(evidence_in("it is about 4 m2 large", "about 4 m2"));
    assert!(!evidence_in("it is about 4 m2 large", "4 square") && !evidence_in("x", " "));
}

#[test]
fn deleting_an_element_takes_its_rows_and_undo_returns_them() {
    let mut f = fx();
    let w = wall(f.walls[0]);
    let only = work(&mut f.m, "only here", w.clone());
    let both = work(&mut f.m, "both", w.clone());
    f.m.set_intent_on(both, &[wall(f.walls[1])], true).unwrap();
    f.m.set_fact(&FactSpec::new(w, "n", "1", "")).unwrap();
    let was = (f.m.intents().unwrap(), f.m.facts().unwrap());
    f.m.delete_items("t", &[("wall", f.walls[0])]).unwrap();
    assert!(f.m.intent(only).is_err(), "work left on nothing goes");
    assert_eq!(f.m.intent(both).unwrap().on, vec![wall(f.walls[1])]);
    assert!(f.m.facts().unwrap().is_empty());
    assert!(f.m.check_integrity().unwrap().is_empty());
    f.m.undo().unwrap();
    assert_eq!((f.m.intents().unwrap(), f.m.facts().unwrap()), was);
}

#[test]
fn deleting_a_place_takes_its_work() {
    let mut f = fx();
    let p = f.m.add_place("road patch").unwrap();
    let id = work(&mut f.m, "repair", Subject::new(PLACE, p));
    f.m.delete_place(p).unwrap();
    assert!(f.m.intent(id).is_err());
    f.m.undo().unwrap();
    assert_eq!(f.m.intent(id).unwrap().on, vec![Subject::new(PLACE, p)]);
}

#[test]
fn copy_and_paste_take_no_work_and_no_facts() {
    let mut f = fx();
    let w = wall(f.walls[0]);
    work(&mut f.m, "here only", w.clone());
    f.m.set_fact(&FactSpec::new(w, "n", "1", "")).unwrap();
    let was = (f.m.intents().unwrap(), f.m.facts().unwrap());
    let clip = f.m.clip_copy(&[("wall", f.walls[0])]).unwrap();
    let o = crate::PasteOpts { dx: 20.0, dy: 0.0, level: crate::PlaceLevel::Same };
    let r = f.m.clip_paste(&clip, &o).unwrap();
    let pasted = r.created.iter().find(|c| c.0 == "wall").unwrap().1;
    let copy = f.m.copy_elements(&[crate::Target::Wall(f.walls[0])], &[(0.0, 30.0)]).unwrap();
    let crate::Target::Wall(copied) = copy[0] else { panic!() };
    for id in [pasted, copied] {
        assert!(texts(&f.m, &wall(id)).is_empty());
        assert!(f.m.scope_effective(&wall(id)).unwrap().facts.is_empty());
    }
    assert_eq!((f.m.intents().unwrap(), f.m.facts().unwrap()), was);
}

#[test]
fn type_id_survives_a_rename_and_the_build_hash_follows_the_layers() {
    let mut f = fx();
    let uid = f.m.ensure_type_uid("wall_type", f.wtype).unwrap();
    let h = f.m.build_hash("wall_type", f.wtype).unwrap();
    f.m.rename_wall_type(f.wtype, "other name").unwrap();
    assert_eq!(f.m.ensure_type_uid("wall_type", f.wtype).unwrap(), uid);
    assert_eq!(f.m.build_hash("wall_type", f.wtype).unwrap(), h);
    let two = f.m.duplicate_wall_type(f.wtype, "twin").unwrap();
    assert_ne!(f.m.ensure_type_uid("wall_type", two).unwrap(), uid);
    let layers = [TypeLayer::new("brick", 0.25, LayerFn::Structure)];
    f.m.edit_wall_type(f.wtype, "other name", &layers, Align::Core).unwrap();
    assert_eq!(f.m.type_uid("wall_type", f.wtype).unwrap(), Some(uid));
    assert_ne!(f.m.build_hash("wall_type", f.wtype).unwrap(), h);
    assert!(f.m.ensure_type_uid("wall", f.walls[0]).is_err());
    assert!(f.m.ensure_type_uid("wall_type", 9999).is_err());
}

#[test]
fn the_model_tells_layers_and_whether_it_stands_before_and_after() {
    let mut f = fx();
    let w = wall(f.walls[0]);
    let k = f.m.scope_known(&w).unwrap();
    assert_eq!(k.layers.len(), 2);
    assert_eq!(k.layers[0].material, "brick");
    assert_eq!(k.type_table, Some(("wall_type", f.wtype)));
    let ph = f.m.phases().unwrap();
    let (old, new) = (ph[0].id, ph[2].id);
    f.m.set_current_phase(new).unwrap();
    let mut at = |created: i64, gone: Option<i64>| {
        f.m.sql()
            .execute("DELETE FROM elem_phase WHERE kind='wall' AND ref=?1", [f.walls[0]])
            .unwrap();
        f.m.sql()
            .execute(
                "INSERT INTO elem_phase(kind, ref, created, demolished) VALUES ('wall',?1,?2,?3)",
                params![f.walls[0], created, gone],
            )
            .unwrap();
        let k = f.m.scope_known(&w).unwrap();
        (k.before, k.after)
    };
    assert_eq!(at(old, None), (Some(true), Some(true)), "stays");
    assert_eq!(at(new, None), (Some(false), Some(true)), "new");
    assert_eq!(at(old, Some(new)), (Some(true), Some(false)), "removed");
    assert_eq!(at(new, Some(new)), (Some(false), Some(false)), "temporary");
    assert_eq!(f.m.scope_known(&Subject::project()).unwrap(), Known::default());
}

/// Fourteen everyday requests: the same tables hold every one, whatever the words are.
#[test]
fn fourteen_cases_come_back_as_written() {
    let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("scope_cases.json")).unwrap();
    assert_eq!(cases.len(), 14);
    let p = std::env::temp_dir().join(format!("ddc_scope_cases_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&p);
    let path = p.to_str().unwrap().to_string();
    let mut m = Model::open(&path).unwrap();
    let mut places = vec![];
    for c in &cases {
        let place = Subject::new(PLACE, m.add_place(c["name"].as_str().unwrap()).unwrap());
        work(&mut m, c["text"].as_str().unwrap(), place.clone());
        for f in c["facts"].as_array().unwrap() {
            let t = |i: usize| f[i].as_str().unwrap();
            m.set_fact(&FactSpec::new(place.clone(), t(0), t(1), t(2))).unwrap();
        }
        places.push(place);
    }
    drop(m);
    let m = Model::open(&path).unwrap();
    for (c, place) in cases.iter().zip(&places) {
        assert_eq!(texts(&m, place), [c["text"].as_str().unwrap()]);
        let e = m.scope_effective(place).unwrap();
        let got: std::collections::BTreeSet<[&str; 3]> =
            e.facts.iter().map(|f| [f.value.spec.name.as_str(), &f.value.spec.value, &f.value.spec.unit]).collect();
        let want: std::collections::BTreeSet<[&str; 3]> =
            c["facts"].as_array().unwrap().iter().map(|f| [0, 1, 2].map(|i| f[i].as_str().unwrap())).collect();
        assert_eq!(got, want, "{}", c["name"]);
    }
    drop(m);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn the_document_is_the_same_twice_and_names_things_by_lasting_ids() {
    let mut f = fx();
    let t = f.m.ensure_type_uid("wall_type", f.wtype).unwrap();
    work(&mut f.m, "repaint", Subject::new("wall_type", f.wtype));
    work(&mut f.m, "clean", wall(f.walls[0]));
    f.m.set_fact(&FactSpec::new(wall(f.walls[0]), "coats", "2", "")).unwrap();
    let d = f.m.scope_doc().unwrap();
    assert_eq!(d.to_string(), f.m.scope_doc().unwrap().to_string());
    assert_eq!(d["schema"], "ddc-scope/1");
    let on: Vec<&str> =
        d["intents"].as_array().unwrap().iter().map(|i| i["on"][0]["key"].as_str().unwrap()).collect();
    assert!(on.contains(&t.as_str()), "{on:?}");
    let key = d["facts"][0]["subject"]["key"].as_str().unwrap();
    assert!(on.contains(&key) && key.starts_with("x/wall/"), "{key}");
    assert!(d["intents"][0].get("id").is_none());
}
