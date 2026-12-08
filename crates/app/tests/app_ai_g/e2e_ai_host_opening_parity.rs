// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The openings of a floor, a roof and a ceiling: the opening tools (sketch, Finish, Delete) and
//! the assistant's `elem_set` of the host's `openings` store the same cuts. Moving an opening is
//! the delete and the redraw by hand and one edit of its outline by the assistant.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::v2;
use ddc_model::{CeilingSpec, LayerSpec, OpeningHost, RoofKind, RoofSpec, SlabSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::journal_len;
use serde_json::json;

type Row = (i64, String, i64, i64, String);

/// A floor 20..30 by 0..8, a hip roof over 0..10 by 0..6 and a ceiling 40..50 by 0..8.
fn fixture() -> (Editor, [(&'static str, &'static str, OpeningHost); 3]) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let st = ed.model.add_slab_type("Deck", &[LayerSpec { material: "Deck".into(), thickness: 0.2 }]).unwrap();
    let roof = ed
        .model
        .add_roof(&RoofSpec {
            level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.5,
            fascia: 0.0,
            kind: RoofKind::Footprint {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                slopes: vec![Some(30.0); 4],
                mansard: None,
            },
        })
        .unwrap();
    let slab = ed
        .model
        .add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.0,
            outer: vec![(20.0, 0.0), (30.0, 0.0), (30.0, 8.0), (20.0, 8.0)],
            holes: vec![],
        })
        .unwrap();
    let ceiling = ed
        .model
        .add_ceiling(&CeilingSpec {
            level,
            slab_type: st,
            height: 2.7,
            outer: vec![(40.0, 0.0), (50.0, 0.0), (50.0, 8.0), (40.0, 8.0)],
            holes: vec![],
        })
        .unwrap();
    ed.reload().unwrap();
    // (the api table, the word of an assistant reference, the host)
    (
        ed,
        [
            ("slab", "floor", OpeningHost::Slab(slab)),
            ("roof", "roof", OpeningHost::Roof(roof)),
            ("ceiling", "ceiling", OpeningHost::Ceiling(ceiling)),
        ],
    )
}

fn host_id(h: OpeningHost) -> i64 {
    match h {
        OpeningHost::Slab(i) | OpeningHost::Roof(i) | OpeningHost::Ceiling(i) => i,
    }
}

/// A rectangle of side 2 by 1 inside every host above, `dx` along the host's x from its corner.
fn rect(h: OpeningHost, dx: f64) -> Vec<(f64, f64)> {
    let (x, y) = match h {
        OpeningHost::Slab(_) => (22.0, 2.0),
        OpeningHost::Roof(_) => (3.0, 2.0),
        OpeningHost::Ceiling(_) => (42.0, 2.0),
    };
    let x = x + dx;
    vec![(x, y), (x + 2.0, y), (x + 2.0, y + 1.0), (x, y + 1.0)]
}

fn rows(ed: &Editor) -> Vec<Row> {
    let q = "SELECT o.id, o.host_kind, o.host, o.dormer, s.data FROM host_opening o \
             JOIN sketch s ON s.host_kind = 'host_opening' AND s.host = o.id ORDER BY o.id";
    let mut st = ed.model.sql().prepare(q).unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The rows without the opening's own id, which a redraw by hand takes anew.
fn shape(ed: &Editor) -> Vec<(String, i64, i64, String)> {
    rows(ed).into_iter().map(|r| (r.1, r.2, r.3, r.4)).collect()
}

fn lines(ring: &[(f64, f64)]) -> Sketch {
    let p: Vec<_> = ring.iter().map(|q| v2(q.0, q.1)).collect();
    Sketch { curves: (0..p.len()).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % p.len()] }).collect() }
}

/// The opening tool: the outline drawn in the sketch, Finish.
fn draw(ed: &mut Editor, h: OpeningHost, ring: &[(f64, f64)], dormer: bool) {
    ddc_app::sketch_mode::begin_opening(ed, h, dormer);
    ed.sketch.as_mut().unwrap().sketch = lines(ring);
    ddc_app::sketch_mode::finish_now(ed);
}

fn openings(ed: &Editor, table: &str, id: i64) -> String {
    api::own_value(&ed.model, table, id, "openings").and_then(|r| r.value).expect("openings is listed")
}

fn json_ring(r: &[(f64, f64)]) -> serde_json::Value {
    json!(r.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>())
}

/// The assistant sets `value` on the host of `word:id`; the call must succeed.
fn ai_set(ed: &mut Editor, word: &str, id: i64, value: &str) {
    let (mut s, provider) = run(
        ed,
        vec![tool("elem_set", json!({"title": "Openings", "ref": format!("{word}:{id}"), "name": "openings", "value": value}))],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{word}: {}", results[0].0);
    apply_and_check(&mut s, ed);
}

#[test]
fn an_opening_by_the_tool_and_by_the_assistant_is_the_same() {
    for i in [0usize, 1, 2] {
        let (mut a, hosts) = fixture();
        let (table, word, h) = hosts[i];
        let n = a.undo_len();
        draw(&mut a, h, &rect(h, 0.0), false);
        assert_eq!(a.undo_len(), n + 1, "{table}: one undo step: {:?}", a.status);
        let done = rows(&a);
        assert_eq!(done.len(), 1, "{table}: the tool cut nothing: {:?}", a.status);
        is_openings(&openings(&a, table, host_id(h)), done[0].0, &rect(h, 0.0), false);

        let (mut b, _) = fixture();
        let value = json!([{"ring": json_ring(&rect(h, 0.0))}]).to_string();
        ai_set(&mut b, word, host_id(h), &value);
        assert_eq!(rows(&b), done, "{table}: the assistant stores what the tool stores");
        b.undo();
        assert!(rows(&b).is_empty(), "{table}: one undo takes the opening back");
    }
}

/// `read` lists exactly one opening: this id and flag, these corners (from any first corner).
fn is_openings(read: &str, id: i64, ring: &[(f64, f64)], dormer: bool) {
    let v: serde_json::Value = serde_json::from_str(read).unwrap();
    let list = v.as_array().unwrap();
    assert_eq!(list.len(), 1, "{read}");
    assert_eq!(list[0]["id"].as_i64(), Some(id), "{read}");
    assert_eq!(list[0]["dormer"].as_bool().unwrap_or(false), dormer, "{read}");
    let key = |p: (f64, f64)| ((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64);
    let mut got: Vec<_> =
        list[0]["ring"].as_array().unwrap().iter().map(|p| key((p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))).collect();
    let mut want: Vec<_> = ring.iter().map(|p| key(*p)).collect();
    got.sort();
    want.sort();
    assert_eq!(got, want, "{read}");
}

#[test]
fn a_dormer_opening_by_the_tool_and_by_the_assistant_is_the_same() {
    let (mut a, hosts) = fixture();
    let (_, _, h) = hosts[1];
    draw(&mut a, h, &rect(h, 0.0), true);
    let done = rows(&a);
    assert_eq!((done.len(), done[0].3), (1, 1), "the tool cut a dormer: {:?}", a.status);
    is_openings(&openings(&a, "roof", host_id(h)), done[0].0, &rect(h, 0.0), true);

    let (mut b, _) = fixture();
    let value = json!([{"ring": json_ring(&rect(h, 0.0)), "dormer": true}]).to_string();
    ai_set(&mut b, "roof", host_id(h), &value);
    assert_eq!(rows(&b), done);
}

#[test]
fn a_moved_opening_by_the_tool_and_by_the_assistant_is_the_same() {
    for i in [0usize, 1, 2] {
        let (mut a, hosts) = fixture();
        let (table, word, h) = hosts[i];
        draw(&mut a, h, &rect(h, 0.0), false);
        let first = rows(&a);
        let id = first[0].0;
        // by hand an opening is deleted and drawn again
        a.model.delete_host_opening(id).unwrap();
        a.reload().unwrap();
        draw(&mut a, h, &rect(h, 4.0), false);
        let want = shape(&a);
        assert_eq!(want.len(), 1, "{table}: {:?}", a.status);
        assert_ne!(want[0].3, first[0].4, "{table}: the outline moved");

        let (mut b, _) = fixture();
        draw(&mut b, h, &rect(h, 0.0), false);
        assert_eq!(rows(&b), first);
        let ops = journal_len(&b.model);
        let value = json!([{"id": id, "ring": json_ring(&rect(h, 4.0))}]).to_string();
        ai_set(&mut b, word, host_id(h), &value);
        assert_eq!(journal_len(&b.model), ops + 1, "{table}: one journal entry");
        assert_eq!(shape(&b), want, "{table}: the assistant stores what the hand does");
        assert_eq!(rows(&b)[0].0, id, "{table}: the opening keeps its id");
        is_openings(&openings(&b, table, host_id(h)), id, &rect(h, 4.0), false);
        b.undo();
        assert_eq!(rows(&b), first, "{table}: one undo puts the outline back");
    }
}

#[test]
fn a_deleted_opening_by_the_tool_and_by_the_assistant_is_the_same() {
    for i in [0usize, 1, 2] {
        let (mut a, hosts) = fixture();
        let (table, word, h) = hosts[i];
        // an opening in the other hosts must stay
        for (_, _, o) in hosts {
            draw(&mut a, o, &rect(o, 0.0), false);
        }
        let all = rows(&a);
        assert_eq!(all.len(), 3);
        let mine = all.iter().find(|r| r.1 == table_key(h)).unwrap().0;
        a.model.delete_host_opening(mine).unwrap();
        a.reload().unwrap();
        let want = rows(&a);
        assert_eq!(want.len(), 2);

        let (mut b, _) = fixture();
        for (_, _, o) in hosts {
            draw(&mut b, o, &rect(o, 0.0), false);
        }
        ai_set(&mut b, word, host_id(h), "[]");
        assert_eq!(rows(&b), want, "{table}: the assistant deletes what the hand deletes");
        assert_eq!(openings(&b, table, host_id(h)), "[]");
        b.undo();
        assert_eq!(rows(&b), all, "{table}: undo brings it back");
    }
}

fn table_key(h: OpeningHost) -> String {
    match h {
        OpeningHost::Slab(_) => "slab",
        OpeningHost::Roof(_) => "roof",
        OpeningHost::Ceiling(_) => "ceiling",
    }
    .into()
}

#[test]
fn one_set_adds_moves_and_deletes_in_one_undo_step() {
    let (mut ed, hosts) = fixture();
    let (table, _, h) = hosts[0];
    let id = host_id(h);
    draw(&mut ed, h, &rect(h, 0.0), false);
    draw(&mut ed, h, &rect(h, 3.0), false);
    let start = rows(&ed);
    let keep = start[0].0;
    let ops = journal_len(&ed.model);
    let added = [(22.0, 5.0), (24.0, 5.0), (24.0, 6.0), (22.0, 6.0)];
    let value = json!([{"id": keep, "ring": json_ring(&rect(h, 5.0))}, {"ring": json_ring(&added)}]).to_string();
    api::set(&mut ed.model, table, id, "openings", &value, &TypeScope::Auto).unwrap();
    assert_eq!(journal_len(&ed.model), ops + 1, "one entry for the delete, the move and the add");
    let now = rows(&ed);
    assert_eq!(now.len(), 2);
    // (a new row may take the freed id: the outline tells)
    assert!(now.iter().all(|r| r.4 != start[1].4), "the opening left out is gone");
    assert!(now.iter().any(|r| r.0 == keep && r.4 != start[0].4), "the listed one moved");
    ed.model.undo().unwrap();
    assert_eq!(rows(&ed), start, "one undo takes all three back");
}

#[test]
fn what_is_read_is_taken_back_without_a_write_and_a_wrong_value_changes_nothing() {
    let (mut ed, hosts) = fixture();
    let (table, _, h) = hosts[0];
    let id = host_id(h);
    assert_eq!(openings(&ed, table, id), "[]");
    draw(&mut ed, h, &rect(h, 0.0), false);
    let oid = rows(&ed)[0].0;
    let ops = journal_len(&ed.model);
    let read = openings(&ed, table, id);
    api::set(&mut ed.model, table, id, "openings", &read, &TypeScope::Auto).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "the same openings write nothing");
    // the same outline from another first point and turned the other way is the same opening
    let mut turned = rect(h, 0.0);
    turned.reverse();
    turned.rotate_left(1);
    let value = json!([{"id": oid, "ring": json_ring(&turned)}]).to_string();
    api::set(&mut ed.model, table, id, "openings", &value, &TypeScope::Auto).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "a turned outline is not a change");

    let start = rows(&ed);
    let outside = json_ring(&[(100.0, 100.0), (101.0, 100.0), (101.0, 101.0)]);
    let ok = json_ring(&rect(h, 4.0));
    let bad: Vec<(&str, String)> = vec![
        ("outside the host", json!([{"id": oid, "ring": outside}]).to_string()),
        ("a new one outside after a valid move", json!([{"id": oid, "ring": ok}, {"ring": outside}]).to_string()),
        ("an unknown id", json!([{"id": 99, "ring": ok}]).to_string()),
        ("an id twice", json!([{"id": oid, "ring": ok}, {"id": oid, "ring": ok}]).to_string()),
        ("a dormer in a floor", json!([{"id": oid, "ring": ok}, {"ring": ok, "dormer": true}]).to_string()),
        ("two points", json!([{"id": oid, "ring": [[22, 2], [24, 2]]}]).to_string()),
        ("no ring", json!([{"id": oid}]).to_string()),
        ("not a list", json!({"id": oid}).to_string()),
        ("not json", "openings".into()),
    ];
    for (why, v) in bad {
        assert!(api::set(&mut ed.model, table, id, "openings", &v, &TypeScope::Auto).is_err(), "{why} is refused");
        assert_eq!(rows(&ed), start, "{why} changed the model");
        if !why.starts_with("a new one") {
            // (a half-done set is rolled back by its step; the others never write)
            assert_eq!(journal_len(&ed.model), ops, "{why} wrote the journal");
        }
    }
}

#[test]
fn a_dormer_keeps_its_flag_and_stays_in_the_roof() {
    let (mut ed, hosts) = fixture();
    let (table, _, h) = hosts[1];
    let id = host_id(h);
    draw(&mut ed, h, &rect(h, 0.0), true);
    let start = rows(&ed);
    let oid = start[0].0;
    let ok = json_ring(&rect(h, 2.0));
    let flat = json!([{"id": oid, "ring": ok}]).to_string();
    assert!(api::set(&mut ed.model, table, id, "openings", &flat, &TypeScope::Auto).is_err(), "the flag is not changed by a move");
    assert_eq!(rows(&ed), start);
    let moved = json!([{"id": oid, "ring": ok, "dormer": true}]).to_string();
    api::set(&mut ed.model, table, id, "openings", &moved, &TypeScope::Auto).unwrap();
    let now = rows(&ed);
    assert_eq!((now[0].0, now[0].3), (oid, 1));
    assert_ne!(now[0].4, start[0].4);
}
