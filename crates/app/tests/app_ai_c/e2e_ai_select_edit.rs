// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edits of an existing model by description: the set is named in words (level, side of the
//! building, room, kind), the change is one chat turn, and the model ends with exactly that set
//! changed. Each case checks the reply's counts, every row outside the set, and one undo step.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, count, dump_except};
use ddc_ai::fake::ScriptedProvider;
use ddc_app::ai::UiSession;
use ddc_app::editor::Editor;
use ddc_model::{CompSpec, OpeningSpec, RoomSpec, WallSpec};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

struct Site {
    ed: Editor,
    levels: Vec<i64>,
    names: Vec<String>,
    /// Per built level: exterior walls (south, east, north, west), interior walls.
    ext: Vec<Vec<i64>>,
    inner: Vec<Vec<i64>>,
}

fn turn_of(ed: &mut Editor, calls: Vec<(&str, J)>) -> (UiSession, Vec<(String, bool)>) {
    let n = calls.len() as u32;
    let provider = ScriptedProvider::new(script(calls.into_iter().map(|(t, a)| tool(t, a)).collect()));
    let mut c = cfg(provider.clone());
    c.limits.max_steps = c.limits.max_steps.max(n + 1);
    c.limits.max_tool_calls = c.limits.max_tool_calls.max(n + 1);
    let mut s = start(ed, c);
    turn(&mut s, ed, "go", ddc_ai::Mode::Propose);
    let res = tool_results(&provider);
    assert_eq!(res.len(), n as usize, "{res:?}");
    (s, res)
}

/// Every call runs; Apply is one undo step, undone and redone exactly. The replies, parsed.
fn ok(ed: &mut Editor, calls: Vec<(&str, J)>) -> Vec<J> {
    let (mut s, res) = turn_of(ed, calls);
    for (t, e) in &res {
        assert!(!e, "{t}");
    }
    apply_and_check(&mut s, ed);
    res.iter().map(|(t, _)| parsed(t)).collect()
}

fn changes(reply: &J) -> (i64, i64, i64) {
    let c = &reply["changes"];
    let n = |k: &str| c[k].as_i64().unwrap_or_else(|| panic!("no changes.{k}: {reply}"));
    (n("created"), n("changed"), n("deleted"))
}

/// Every row of a table as text, by id.
fn snap(ed: &Editor, table: &str) -> BTreeMap<i64, String> {
    let mut st = ed.model.sql().prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
    let n = st.column_count();
    let id = st.column_names().into_iter().position(|c| c == "id").unwrap_or(0);
    let rows = st
        .query_map([], |r| {
            let cells: Vec<String> = (0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect();
            Ok((r.get::<_, i64>(id)?, cells.join("|")))
        })
        .unwrap();
    let out = rows.map(|x| x.unwrap()).collect();
    out
}

/// The rows that differ between two snapshots (changed, new or gone).
fn moved(before: &BTreeMap<i64, String>, after: &BTreeMap<i64, String>) -> Vec<i64> {
    let mut out: Vec<i64> = after.iter().filter(|(k, v)| before.get(*k) != Some(*v)).map(|(k, _)| *k).collect();
    out.extend(before.keys().filter(|k| !after.contains_key(*k)));
    out.sort_unstable();
    out
}

fn q<T: rusqlite::types::FromSql>(ed: &Editor, sql: &str) -> T {
    ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"))
}

fn ids(ed: &Editor, sql: &str) -> Vec<i64> {
    let mut st = ed.model.sql().prepare(sql).unwrap();
    let v = st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
    v
}

fn lv(names: &[String], k: usize) -> String {
    format!("level=\"{}\"", names[k])
}

/// A 12 x 8 m floor: four exterior walls, a corridor between two interior walls (each in two
/// pieces), a partition on either side of it, five doors (four onto the corridor), five windows
/// (two south, one on each other side) and five rooms numbered `N01`..`N04` and `N00`.
fn floor(ed: &mut Editor, level: i64, n: usize) -> (Vec<i64>, Vec<i64>) {
    let seg = |ed: &mut Editor, a: (f64, f64), b: (f64, f64)| add_wall(ed, level, a, b);
    let ext = vec![
        seg(ed, (0.0, 0.0), (12.0, 0.0)),
        seg(ed, (12.0, 0.0), (12.0, 8.0)),
        seg(ed, (12.0, 8.0), (0.0, 8.0)),
        seg(ed, (0.0, 8.0), (0.0, 0.0)),
    ];
    let inner = vec![
        seg(ed, (0.0, 3.0), (6.0, 3.0)),
        seg(ed, (6.0, 3.0), (12.0, 3.0)),
        seg(ed, (0.0, 5.0), (6.0, 5.0)),
        seg(ed, (6.0, 5.0), (12.0, 5.0)),
        seg(ed, (6.0, 0.0), (6.0, 3.0)),
        seg(ed, (6.0, 5.0), (6.0, 8.0)),
    ];
    for w in &inner[..4] {
        add_door(ed, *w, 3.0);
    }
    add_door(ed, inner[4], 1.5);
    let win = |ed: &mut Editor, w: i64, along: f64| {
        let s = OpeningSpec { along, width: 1.2, sill: 0.9, height: 1.2, kind: "window".to_string() };
        ed.model.add_opening(w, &s).unwrap();
    };
    win(ed, ext[0], 3.0);
    win(ed, ext[0], 9.0);
    win(ed, ext[1], 4.0);
    win(ed, ext[2], 6.0);
    win(ed, ext[3], 4.0);
    let rooms = [
        ("Corridor", format!("{n}00"), (6.0, 4.0)),
        ("Room", format!("{n}01"), (3.0, 1.5)),
        ("Room", format!("{n}02"), (9.0, 1.5)),
        ("Room", format!("{n}03"), (3.0, 6.5)),
        ("Room", format!("{n}04"), (9.0, 6.5)),
    ];
    for (name, number, point) in rooms {
        let name = if name == "Room" { format!("Room {number}") } else { name.to_string() };
        ed.model.add_room(&RoomSpec { level, name, number, point, height: 3.0 }).unwrap();
    }
    ed.reload().unwrap();
    (ext, inner)
}

fn table(ed: &mut Editor, level: i64, x: f64, y: f64) -> i64 {
    let fam = ed.model.load_library_family("Table").unwrap();
    let ct = ed.model.comp_types(fam).unwrap()[0].0;
    let id = ed.model.add_component(&CompSpec::at(level, ct, x, y)).unwrap();
    ed.reload().unwrap();
    id
}

/// `built` furnished floors, then `empty` levels above them.
fn site(built: usize, empty: usize) -> Site {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut levels = vec![ed.level];
    for k in 1..built + empty {
        levels.push(add_level(&mut ed, &format!("Level {}", k + 1), 3.0 * k as f64));
    }
    let (mut ext, mut inner) = (vec![], vec![]);
    for (k, l) in levels[..built].iter().enumerate() {
        let (e, i) = floor(&mut ed, *l, k + 1);
        ext.push(e);
        inner.push(i);
        table(&mut ed, *l, 9.5, 6.5);
    }
    if built >= 2 {
        table(&mut ed, levels[1], 10.5, 7.0);
        table(&mut ed, levels[1], 3.0, 6.5);
    }
    let names = levels.iter().map(|l| q::<String>(&ed, &format!("SELECT name FROM level WHERE id={l}"))).collect();
    Site { ed, levels, names, ext, inner }
}

fn openings_of(ed: &Editor, level: i64, kind: &str) -> Vec<i64> {
    ids(ed, &format!("SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level={level} AND o.kind='{kind}' ORDER BY o.id"))
}

fn windows_on(ed: &Editor, wall: i64) -> Vec<i64> {
    ids(ed, &format!("SELECT id FROM opening WHERE wall={wall} AND kind='window' ORDER BY id"))
}

// ---- cases ----

#[test]
fn exterior_walls_of_one_level_become_300_brick() {
    let mut s = site(3, 0);
    let (walls, openings) = (snap(&s.ed, "wall"), count(&s.ed.model, "opening"));
    let calls = vec![
        ("create_type", json!({"title": "Brick", "cat": "wall", "name": "Brick 300", "fields": {"layers": [{"material": "Brick", "thickness": 0.3}]}})),
        ("replace_type", json!({"title": "Retype", "target": {"filter": format!("walls is_external=true {}", lv(&s.names, 2))}, "to": "wall_type:n1"})),
    ];
    let r = ok(&mut s.ed, calls);
    assert_eq!(changes(&r[1]).1, 4, "{}", r[1]);
    let wt: i64 = q(&s.ed, "SELECT id FROM wall_type WHERE name='Brick 300'");
    let on = ids(&s.ed, &format!("SELECT id FROM wall WHERE wtype={wt} ORDER BY id"));
    let mut want = s.ext[2].clone();
    want.sort_unstable();
    assert_eq!(on, want, "only the four exterior walls of the third level");
    assert_eq!(moved(&walls, &snap(&s.ed, "wall")), want, "no other wall row changed");
    assert_eq!(count(&s.ed.model, "opening"), openings, "the openings stay");
    let thick: f64 = q(&s.ed, &format!("SELECT sum(thickness) FROM wall_type_layer WHERE wtype={wt}"));
    assert!((thick - 0.3).abs() < 1e-9, "{thick}");
}

#[test]
fn doors_of_the_corridor_move_200_mm_and_no_other_door_does() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "opening");
    let corridor = openings_of(&s.ed, s.levels[1], "door");
    let r = ok(
        &mut s.ed,
        vec![("move_elements", json!({"title": "Shift", "target": {"filter": format!("doors room=Corridor {}", lv(&s.names, 1))}, "by": [-0.2, 0.0]}))],
    );
    assert_eq!(changes(&r[0]).1, 4, "{}", r[0]);
    let after = snap(&s.ed, "opening");
    let hit = moved(&before, &after);
    let want: Vec<i64> = corridor.iter().copied().filter(|d| s.inner[1][..4].iter().any(|w| q::<i64>(&s.ed, &format!("SELECT wall FROM opening WHERE id={d}")) == *w)).collect();
    assert_eq!(want.len(), 4);
    assert_eq!(hit, want, "the four corridor doors of level 2, nothing else");
    for d in want {
        let along: f64 = q(&s.ed, &format!("SELECT along FROM opening WHERE id={d}"));
        assert!((along - 2.8).abs() < 1e-6, "door {d} at {along}");
    }
}

#[test]
fn furniture_in_one_room_is_deleted_and_the_rest_stays() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "comp");
    assert_eq!(before.len(), 5);
    let r = ok(&mut s.ed, vec![("delete_elements", json!({"title": "Clear 204", "target": {"filter": "components room=204"}}))]);
    assert_eq!(changes(&r[0]).2, 2, "{}", r[0]);
    let after = snap(&s.ed, "comp");
    assert_eq!(after.len(), 3);
    let gone = moved(&before, &after);
    assert_eq!(gone.len(), 2);
    assert_eq!(count(&s.ed.model, "room"), 15, "rooms are not furniture");
}

#[test]
fn a_big_delete_waits_for_the_person_and_is_one_undo_step() {
    let mut s = site(6, 0);
    let before = dump_except(&s.ed.model, NOT_MODEL);
    let (mut sess, res) = turn_of(&mut s.ed, vec![("delete_elements", json!({"title": "Strip", "target": {"filter": "windows or doors"}}))]);
    assert!(!res[0].1, "{}", res[0].0);
    assert_eq!(changes(&parsed(&res[0].0)).2, 60, "{}", res[0].0);
    let keys: Vec<&str> = plan_of(&sess).issues.iter().map(|i| i.text_key).collect();
    assert!(keys.iter().any(|k| k.contains("mass")), "{keys:?}");
    assert!(!sess.can_apply(), "sixty of a hundred and fifty needs the person");
    assert_same(&dump_except(&s.ed.model, NOT_MODEL), &before, "a blocked plan changed the model");
    sess.allow_large(true);
    assert!(sess.wait_idle(&mut s.ed, WAIT));
    apply_and_check(&mut sess, &mut s.ed);
    assert_eq!(count(&s.ed.model, "opening"), 0);
    assert_eq!(count(&s.ed.model, "wall"), 60);
}

#[test]
fn a_small_delete_needs_no_confirmation() {
    let mut s = site(6, 0);
    let (mut sess, res) = turn_of(&mut s.ed, vec![("delete_elements", json!({"title": "Top doors", "target": {"filter": format!("doors {}", lv(&s.names, 5))}}))]);
    assert_eq!(changes(&parsed(&res[0].0)).2, 5, "{}", res[0].0);
    assert!(sess.can_apply(), "{:?}", plan_of(&sess).issues);
    apply_and_check(&mut sess, &mut s.ed);
    assert_eq!(count(&s.ed.model, "opening"), 55);
}

#[test]
fn levels_are_renamed_l00_to_l05_in_one_step() {
    let mut s = site(2, 4);
    let before = snap(&s.ed, "level");
    let calls: Vec<(&str, J)> = s
        .levels
        .iter()
        .enumerate()
        .map(|(k, l)| ("edit_level", json!({"title": format!("Rename {k}"), "level": format!("level:{l}"), "name": format!("L{k:02}")})))
        .collect();
    ok(&mut s.ed, calls);
    let names: Vec<String> = {
        let mut st = s.ed.model.sql().prepare("SELECT name FROM level ORDER BY elevation").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        v
    };
    assert_eq!(names, ["L00", "L01", "L02", "L03", "L04", "L05"]);
    assert_eq!(moved(&before, &snap(&s.ed, "level")).len(), 6);
    assert_eq!(count(&s.ed.model, "wall"), 20, "the walls stay on their levels");
}

#[test]
fn south_windows_of_the_whole_building_become_1_8_high() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "opening");
    let r = ok(&mut s.ed, vec![("update_elements", json!({"title": "Tall", "target": {"filter": "windows facade=south"}, "set": {"height": 1.8}}))]);
    assert_eq!(changes(&r[0]).1, 6, "{}", r[0]);
    let mut want: Vec<i64> = (0..3).flat_map(|k| windows_on(&s.ed, s.ext[k][0])).collect();
    want.sort_unstable();
    assert_eq!(want.len(), 6);
    assert_eq!(moved(&before, &snap(&s.ed, "opening")), want);
    for w in &want {
        let (h, sill): (f64, f64) = (q(&s.ed, &format!("SELECT height FROM opening WHERE id={w}")), q(&s.ed, &format!("SELECT sill FROM opening WHERE id={w}")));
        assert!((h - 1.8).abs() < 1e-9 && (sill - 0.9).abs() < 1e-9, "{h} {sill}");
    }
}

#[test]
fn south_windows_of_one_level_leave_the_other_levels_alone() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "opening");
    let r = ok(&mut s.ed, vec![("update_elements", json!({"title": "Tall", "target": {"filter": format!("windows facade=south {}", lv(&s.names, 2))}, "set": {"height": 1.8}}))]);
    assert_eq!(changes(&r[0]).1, 2, "{}", r[0]);
    assert_eq!(moved(&before, &snap(&s.ed, "opening")), windows_on(&s.ed, s.ext[2][0]));
}

#[test]
fn every_side_of_the_building_is_found_by_its_facade() {
    let mut s = site(3, 0);
    let want = [("south", 6, 3), ("east", 3, 3), ("north", 3, 3), ("west", 3, 3)];
    for (side, windows, walls) in want {
        for (cat, n) in [("windows", windows), ("walls", walls)] {
            let (sess, res) = turn_of(&mut s.ed, vec![("query_elements", json!({"filter": format!("{cat} facade={side}")}))]);
            drop(sess);
            assert!(!res[0].1, "{}", res[0].0);
            assert_eq!(parsed(&res[0].0)["total"], n, "{cat} {side}: {}", res[0].0);
        }
    }
    let (_s, res) = turn_of(&mut s.ed, vec![("query_elements", json!({"filter": "doors facade=south"}))]);
    assert_eq!(parsed(&res[0].0)["total"], 0, "no door is in an exterior wall: {}", res[0].0);
}

#[test]
fn a_wing_is_mirrored_about_its_axis_and_the_rest_is_untouched() {
    let mut s = site(1, 0);
    let level = s.levels[0];
    let wt = s.ed.model.add_wall_type("Wing", &concrete(0.2)).unwrap();
    let pts = [(14.0, 0.0), (20.0, 0.0), (20.0, 6.0), (14.0, 6.0)];
    let spec = |k: usize| WallSpec { a: pts[k], b: pts[(k + 1) % 4], level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let wing = s.ed.model.add_walls(&(0..4).map(spec).collect::<Vec<_>>()).unwrap();
    let door = s.ed.model.add_opening(wing[0], &OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
    s.ed.reload().unwrap();
    let walls = snap(&s.ed, "wall");
    // the opening's centre in plan: `along` is its start edge on the wall
    let x_of = |ed: &Editor, d: i64| -> f64 {
        let wall: i64 = q(ed, &format!("SELECT wall FROM opening WHERE id={d}"));
        let (ax, bx): (f64, f64) = (q(ed, &format!("SELECT ax FROM wall WHERE id={wall}")), q(ed, &format!("SELECT bx FROM wall WHERE id={wall}")));
        let (al, wd): (f64, f64) = (q(ed, &format!("SELECT along FROM opening WHERE id={d}")), q(ed, &format!("SELECT width FROM opening WHERE id={d}")));
        let len: f64 = q(ed, &format!("SELECT abs(bx-ax)+abs(by-ay) FROM wall WHERE id={wall}"));
        ax + (bx - ax) * (al + wd / 2.0) / len
    };
    assert!((x_of(&s.ed, door) - 16.45).abs() < 1e-9);
    let r = ok(
        &mut s.ed,
        vec![("mirror_elements", json!({"title": "Flip wing", "target": {"filter": "walls type=Wing"}, "a": [20.0, 0.0], "b": [20.0, 1.0]}))],
    );
    assert_eq!(changes(&r[0]).1, 5, "four walls and the door in one of them: {}", r[0]);
    let mut want = wing.clone();
    want.sort_unstable();
    assert_eq!(moved(&walls, &snap(&s.ed, "wall")), want, "only the wing's walls");
    let xs: Vec<f64> = ids(&s.ed, &format!("SELECT id FROM wall WHERE id IN ({})", wing.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")))
        .iter()
        .flat_map(|w| [q::<f64>(&s.ed, &format!("SELECT ax FROM wall WHERE id={w}")), q::<f64>(&s.ed, &format!("SELECT bx FROM wall WHERE id={w}"))])
        .collect();
    assert!(xs.iter().all(|x| (20.0 - 1e-9..=26.0 + 1e-9).contains(x)), "{xs:?}");
    assert!((x_of(&s.ed, door) - 23.55).abs() < 1e-6, "the door follows its wall: {}", x_of(&s.ed, door));
}

#[test]
fn level_two_is_copied_onto_levels_three_to_six() {
    let mut s = site(2, 4);
    let counts = |ed: &Editor, l: i64| -> [i64; 4] {
        [
            q(ed, &format!("SELECT count(*) FROM wall WHERE level={l}")),
            q(ed, &format!("SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level={l}")),
            q(ed, &format!("SELECT count(*) FROM comp WHERE level={l}")),
            q(ed, &format!("SELECT count(*) FROM room WHERE level={l}")),
        ]
    };
    let src = counts(&s.ed, s.levels[1]);
    assert_eq!(src, [10, 10, 3, 5]);
    let first = counts(&s.ed, s.levels[0]);
    let targets: Vec<String> = s.names[2..].to_vec();
    let r = ok(&mut s.ed, vec![("paste_elements", json!({"title": "Copy L2", "target": {"filter": lv(&s.names, 1)}, "levels": targets}))]);
    for l in &s.levels[2..] {
        assert_eq!(counts(&s.ed, *l), src, "level {l}");
    }
    assert_eq!(counts(&s.ed, s.levels[1]), src, "the source stays");
    assert_eq!(counts(&s.ed, s.levels[0]), first, "level 1 is untouched");
    let made: i64 = 4 * src.iter().sum::<i64>();
    assert_eq!(changes(&r[0]).0, made, "{}", r[0]);
}

/// The chat does not undo by itself: it names the step and says the person presses Undo, which
/// takes back the whole edit in one step.
#[test]
fn undo_that_is_one_press_of_undo_and_the_chat_says_so() {
    let mut s = site(3, 0);
    let before = dump_except(&s.ed.model, NOT_MODEL);
    let edit = json!({"title": "Tall", "target": {"filter": "windows facade=south"}, "set": {"height": 1.8}});
    let (mut done, res) = turn_of(&mut s.ed, vec![("update_elements", edit)]);
    assert!(!res[0].1, "{}", res[0].0);
    done.apply(&mut s.ed).unwrap();
    assert!(done.wait_idle(&mut s.ed, WAIT));
    let after = dump_except(&s.ed.model, NOT_MODEL);
    let step = s.ed.model.op_top().unwrap();
    let (sess, res) = turn_of(&mut s.ed, vec![("history_recent", json!({})), ("undo_step", json!({"step": step}))]);
    assert!(!res[0].1, "{}", res[0].0);
    assert_eq!(parsed(&res[0].0)["steps"][0]["by"], "assistant", "{}", res[0].0);
    assert!(res[1].1 && res[1].0.contains("presses Undo"), "{}", res[1].0);
    assert!(sess.plan().is_none_or(|p| p.items.is_empty()), "a refused undo queues nothing");
    assert_same(&dump_except(&s.ed.model, NOT_MODEL), &after, "the refusal changed the model");
    s.ed.undo();
    assert_same(&dump_except(&s.ed.model, NOT_MODEL), &before, "one Undo takes the whole edit back");
}

#[test]
fn a_description_that_matches_nothing_changes_nothing() {
    let mut s = site(3, 0);
    let before = dump_except(&s.ed.model, NOT_MODEL);
    let (mut sess, res) = turn_of(&mut s.ed, vec![("delete_elements", json!({"title": "None", "target": {"filter": "doors room=999"}}))]);
    let r = parsed(&res[0].0);
    assert!(res[0].1 || r["changes"]["deleted"] == 0, "must refuse or say zero: {}", res[0].0);
    if sess.can_apply() && sess.plan().is_some_and(|p| !p.items.is_empty()) {
        sess.apply(&mut s.ed).unwrap();
        assert!(sess.wait_idle(&mut s.ed, WAIT));
    }
    assert_same(&dump_except(&s.ed.model, NOT_MODEL), &before, "nothing matched, nothing changed");
}

#[test]
fn interior_walls_of_one_level_get_a_new_height_and_exterior_ones_keep_theirs() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "wall");
    let r = ok(&mut s.ed, vec![("update_elements", json!({"title": "Lower", "target": {"filter": format!("walls interior=true {}", lv(&s.names, 1))}, "set": {"height": 2.8}}))]);
    assert_eq!(changes(&r[0]).1, 6, "{}", r[0]);
    let mut want = s.inner[1].clone();
    want.sort_unstable();
    assert_eq!(moved(&before, &snap(&s.ed, "wall")), want);
    for w in &s.ext[1] {
        assert!((q::<f64>(&s.ed, &format!("SELECT height FROM wall WHERE id={w}")) - 3.0).abs() < 1e-9);
    }
}

#[test]
fn doors_of_one_level_are_widened_and_windows_stay() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "opening");
    let want = openings_of(&s.ed, s.levels[1], "door");
    let r = ok(&mut s.ed, vec![("update_elements", json!({"title": "Wide", "target": {"filter": format!("doors {}", lv(&s.names, 1))}, "set": {"width": 1.0}}))]);
    assert_eq!(changes(&r[0]).1, 5, "{}", r[0]);
    assert_eq!(moved(&before, &snap(&s.ed, "opening")), want);
}

#[test]
fn the_window_of_one_side_and_level_is_deleted_alone() {
    let mut s = site(3, 0);
    let west = windows_on(&s.ed, s.ext[0][3]);
    let r = ok(&mut s.ed, vec![("delete_elements", json!({"title": "No west window", "target": {"filter": format!("windows facade=west {}", lv(&s.names, 0))}}))]);
    assert_eq!(changes(&r[0]).2, 1, "{}", r[0]);
    assert_eq!(count(&s.ed.model, "opening"), 29);
    assert!(ids(&s.ed, &format!("SELECT id FROM opening WHERE id={}", west[0])).is_empty());
    assert_eq!(count(&s.ed.model, "wall"), 30, "walls are kept");
}

#[test]
fn furniture_of_a_room_moves_and_the_other_rooms_keep_theirs() {
    let mut s = site(3, 0);
    let before = snap(&s.ed, "comp");
    let r = ok(&mut s.ed, vec![("move_elements", json!({"title": "Shift", "target": {"filter": "components room=203"}, "by": [0.5, 0.0]}))]);
    assert_eq!(changes(&r[0]).1, 1, "{}", r[0]);
    assert_eq!(moved(&before, &snap(&s.ed, "comp")).len(), 1);
}

// ---- facade on awkward plans ----

/// Closed walls through `pts` in the order given, a window in the middle of each; the walls.
fn ring(ed: &mut Editor, pts: &[(f64, f64)]) -> Vec<i64> {
    let level = ed.level;
    let mut out = vec![];
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        let w = add_wall(ed, level, a, b);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let s = OpeningSpec { along: len / 2.0 - 0.6, width: 1.2, sill: 0.9, height: 1.2, kind: "window".to_string() };
        ed.model.add_opening(w, &s).unwrap();
        out.push(w);
    }
    ed.reload().unwrap();
    out
}

/// For each compass side the windows of `build`'s walls that face it: the filter finds exactly those.
fn facades_match(build: impl Fn() -> (Editor, Vec<(i64, &'static str)>), north: f64) {
    windows_face(
        || {
            let (ed, walls) = build();
            let by_window = walls.iter().flat_map(|w| windows_on(&ed, w.0).into_iter().map(|o| (o, w.1))).collect();
            (ed, by_window)
        },
        north,
    );
}

/// The same for windows named one by one: (window, side it looks to by true north `north`).
fn windows_face(build: impl Fn() -> (Editor, Vec<(i64, &'static str)>), north: f64) {
    for side in ["north", "south", "east", "west"] {
        let (mut ed, windows) = build();
        if north != 0.0 {
            let e = ddc_model::GeoEdit { north_deg: Some(north), ..Default::default() };
            ed.model.edit_georef(&e).unwrap();
        }
        let mut want: Vec<i64> = windows.iter().filter(|w| w.1 == side).map(|w| w.0).collect();
        want.sort_unstable();
        let before = snap(&ed, "opening");
        let filter = format!("windows facade={side}");
        if want.is_empty() {
            let (_s, res) = turn_of(&mut ed, vec![("query_elements", json!({"filter": filter}))]);
            assert_eq!(parsed(&res[0].0)["total"], 0, "{side}: {}", res[0].0);
            continue;
        }
        ok(&mut ed, vec![("update_elements", json!({"title": "Mark", "target": {"filter": filter}, "set": {"height": 1.1}}))]);
        assert_eq!(moved(&before, &snap(&ed, "opening")), want, "windows facing {side}");
    }
}

fn l_shape(reverse: bool) -> (Editor, Vec<(i64, &'static str)>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut pts = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 4.0), (6.0, 4.0), (6.0, 8.0), (0.0, 8.0)];
    let mut sides = vec!["south", "east", "north", "east", "north", "west"];
    if reverse {
        // the same outline drawn the other way round: each wall now runs from its old end
        pts.reverse();
        sides.reverse();
        sides.rotate_left(1);
    }
    let walls = ring(&mut ed, &pts);
    (ed, walls.into_iter().zip(sides).collect())
}

#[test]
fn an_l_shaped_plan_has_the_same_facades_drawn_either_way() {
    facades_match(|| l_shape(false), 0.0);
    facades_match(|| l_shape(true), 0.0);
}

#[test]
fn a_courtyard_wall_faces_the_courtyard() {
    facades_match(
        || {
            let mut ed = Editor::new_in_memory().unwrap();
            let mut walls = ring(&mut ed, &[(0.0, 0.0), (12.0, 0.0), (12.0, 12.0), (0.0, 12.0)]);
            walls.extend(ring(&mut ed, &[(4.0, 4.0), (4.0, 8.0), (8.0, 8.0), (8.0, 4.0)]));
            let sides = ["south", "east", "north", "west", "east", "south", "west", "north"];
            (ed, walls.into_iter().zip(sides).collect())
        },
        0.0,
    );
}

#[test]
fn two_buildings_on_one_level_each_face_all_four_ways() {
    facades_match(
        || {
            let mut ed = Editor::new_in_memory().unwrap();
            let mut walls = ring(&mut ed, &[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]);
            walls.extend(ring(&mut ed, &[(20.0, 6.0), (30.0, 6.0), (30.0, 0.0), (20.0, 0.0)]));
            let sides = ["south", "east", "north", "west", "north", "east", "south", "west"];
            (ed, walls.into_iter().zip(sides).collect())
        },
        0.0,
    );
}

#[test]
fn the_facade_follows_the_true_north_of_the_site() {
    // north turned 90 degrees: the plan's +x side looks to survey south, +y to survey west
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let walls = ring(&mut ed, &[(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)]);
        (ed, walls.into_iter().zip(["west", "south", "east", "north"]).collect())
    };
    facades_match(build, 90.0);
}

#[test]
fn a_building_turned_in_the_plan_faces_by_true_north_30_degrees_off() {
    // the plan is turned 50 degrees and the site's north 30: by plan +y the sides would read
    // east, north, west, south; by true north they are south, east, north, west
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let (s, c) = 50f64.to_radians().sin_cos();
        let pts: Vec<(f64, f64)> = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)].iter().map(|p| (p.0 * c - p.1 * s, p.0 * s + p.1 * c)).collect();
        let walls = ring(&mut ed, &pts);
        (ed, walls.into_iter().zip(["south", "east", "north", "west"]).collect())
    };
    facades_match(build, 30.0);
}

// ---- true north: 0, 37, 90 and 180 degrees ----
//
// Sign convention, the one the north arrow, the cube's compass, IfcTrueNorth and the sun loads use:
// `site_info.north_deg` turns true north counter-clockwise from plan +y. A plan direction that
// points b degrees clockwise from plan +y therefore points b + north degrees clockwise from true
// north (room_loads adds `north_deg` to the plan bearing for the sun). The expected sides below
// are worked out that way, from bearings, not by the code under test.

fn side_of_bearing(b: f64) -> &'static str {
    match b.rem_euclid(360.0) {
        x if !(45.0..315.0).contains(&x) => "north",
        x if x < 135.0 => "east",
        x if x < 225.0 => "south",
        _ => "west",
    }
}

/// A 12 x 8 building turned `turn` degrees counter-clockwise in the plan, its walls in the order
/// south, east, north, west before the turn, each with the side it looks to under `north`.
fn turned_box(turn: f64, north: f64) -> (Editor, Vec<(i64, &'static str)>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let (s, c) = turn.to_radians().sin_cos();
    let pts: Vec<(f64, f64)> = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)].iter().map(|p| (p.0 * c - p.1 * s, p.0 * s + p.1 * c)).collect();
    let walls = ring(&mut ed, &pts);
    // turning the plan counter-clockwise takes degrees off every bearing from plan +y
    let sides = [180.0, 90.0, 0.0, 270.0].map(|b: f64| side_of_bearing(b - turn + north));
    (ed, walls.into_iter().zip(sides).collect())
}

#[test]
fn straight_walls_face_by_true_north_at_0_37_90_and_180_degrees() {
    for north in [0.0, 37.0, 90.0, 180.0] {
        facades_match(|| turned_box(0.0, north), north);
    }
    // the table the bearings give, written out: at 90 the plan's east wall looks south, at 180 the
    // plan's south wall looks north
    let sides = |north: f64| turned_box(0.0, north).1.iter().map(|w| w.1).collect::<Vec<_>>();
    assert_eq!(sides(0.0), ["south", "east", "north", "west"]);
    assert_eq!(sides(37.0), ["south", "east", "north", "west"]);
    assert_eq!(sides(90.0), ["west", "south", "east", "north"]);
    assert_eq!(sides(180.0), ["north", "west", "south", "east"]);
}

#[test]
fn a_turned_plan_faces_by_true_north_at_0_37_90_and_180_degrees() {
    // 50 degrees off the plan axes the sides move on a quarter at north 0 and 37 apart
    for north in [0.0, 37.0, 90.0, 180.0] {
        facades_match(|| turned_box(50.0, north), north);
    }
    let sides = |north: f64| turned_box(50.0, north).1.iter().map(|w| w.1).collect::<Vec<_>>();
    assert_eq!(sides(0.0), ["east", "north", "west", "south"]);
    assert_eq!(sides(37.0), ["south", "east", "north", "west"]);
    assert_eq!(sides(90.0), ["south", "east", "north", "west"]);
    assert_eq!(sides(180.0), ["west", "south", "east", "north"]);
}

#[test]
fn when_project_north_and_true_north_agree_the_plan_sides_are_the_compass_sides() {
    // north 0 and a full turn of 360 are the same: plan +y is north, nothing is rotated
    for north in [0.0, 360.0] {
        facades_match(|| turned_box(0.0, 0.0), north);
    }
    facades_match(|| l_shape(false), 360.0);
}

/// Bulge 0.6 on a 8 m chord: an arc of 123.8 degrees and 9.797 m, whose outward normal runs from
/// 151.9 to 28.1 degrees clockwise from plan +y (the chord's is 90).
const BOW_FROM: f64 = 151.9;
const BOW_SWEEP: f64 = 123.8;
const BOW_LEN: f64 = 9.797;

/// The east wall bowed outwards, with windows 2 m and 6.5 m along it, and a window in the middle of
/// each straight wall; every window with the side it looks to under `north`.
fn bowed_east(north: f64) -> (Editor, Vec<(i64, &'static str)>, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let pts = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)];
    let walls: Vec<i64> = (0..4).map(|k| add_wall(&mut ed, level, pts[k], pts[(k + 1) % 4])).collect();
    ed.model.set_wall_bulge(walls[1], 0.6).unwrap();
    let window = |centre: f64| OpeningSpec { along: centre - 0.6, width: 1.2, sill: 0.9, height: 1.2, kind: "window".to_string() };
    let mut all = vec![];
    for s in [2.0, 6.5] {
        let o = ed.model.add_opening(walls[1], &window(s)).unwrap();
        // a normal b degrees from plan +y looks to the side of b + north
        all.push((o, side_of_bearing(BOW_FROM - BOW_SWEEP * s / BOW_LEN + north)));
    }
    for (k, plan_bearing) in [(0, 180.0), (2, 0.0), (3, 270.0)] {
        let len = (pts[(k + 1) % 4].0 - pts[k].0).hypot(pts[(k + 1) % 4].1 - pts[k].1);
        all.push((ed.model.add_opening(walls[k], &window(len / 2.0)).unwrap(), side_of_bearing(plan_bearing + north)));
    }
    ed.reload().unwrap();
    (ed, all, walls[1])
}

#[test]
fn a_curved_wall_faces_by_each_segment_not_by_its_chord() {
    for north in [0.0, 37.0, 90.0, 180.0] {
        windows_face(
            || {
                let (ed, w, _) = bowed_east(north);
                (ed, w)
            },
            north,
        );
    }
    // at 37 the chord (127 degrees) says east, the window 2 m along looks to 164 degrees: south
    assert_eq!(bowed_east(37.0).1[0].1, "south");
}

#[test]
fn a_curved_wall_is_found_on_every_side_it_looks_to() {
    for north in [0.0, 37.0, 90.0, 180.0] {
        let (mut ed, ..) = bowed_east(north);
        if north != 0.0 {
            ed.model.edit_georef(&ddc_model::GeoEdit { north_deg: Some(north), ..Default::default() }).unwrap();
        }
        for side in ["north", "south", "east", "west"] {
            // the arc looks to a side where a fine walk along its normals reaches it (every span is
            // wider than one segment); the straight walls run south, north and west before north turns
            let bow = (0..=1239).any(|k| side_of_bearing(BOW_FROM - BOW_SWEEP * f64::from(k) / 1239.0 + north) == side);
            let flat = [180.0, 0.0, 270.0].iter().filter(|b| side_of_bearing(**b + north) == side).count();
            let (_s, res) = turn_of(&mut ed, vec![("query_elements", json!({"filter": format!("walls facade={side}")}))]);
            assert_eq!(parsed(&res[0].0)["total"].as_i64().unwrap(), i64::from(bow) + flat as i64, "north {north}, {side}: {}", res[0].0);
        }
    }
}
