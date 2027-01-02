// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Edges of the edit tools on the plan: a command left in the middle, odd numbers, one point
//! clicked twice, undo and redo row by row, selections with one element that cannot follow.
use super::{near, scene, Rig};
use crate::editor::Sel;
use crate::interact::sessions::modify;
use crate::units::{DecimalMark, Units};
use ddc_geom::{v2, V2};
use ddc_model::Model;
use egui::{Event, Key, Modifiers, PointerButton};

/// Every row of the project as text; the journal and what is derived from it stay out.
fn rows(m: &Model) -> Vec<(String, Vec<String>)> {
    let c = m.sql();
    let mut st = c
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' \
             AND name NOT LIKE '%cache' AND name NOT IN ('meta','ddc_dirty','op') ORDER BY name",
        )
        .unwrap();
    let names: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let mut out = vec![];
    for t in names {
        let mut st = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let mut q = st.query([]).unwrap();
        let mut v = vec![];
        while let Some(r) = q.next().unwrap() {
            let cell = |i| match r.get_ref(i).unwrap() {
                rusqlite::types::ValueRef::Text(b) => format!("{}|", String::from_utf8_lossy(b)),
                other => format!("{other:?}|"),
            };
            v.push((0..n).map(cell).collect::<String>());
        }
        v.sort();
        // a table made on first use and still empty is no difference
        if !v.is_empty() {
            out.push((t, v));
        }
    }
    out
}

type Rows = Vec<(String, Vec<String>)>;

/// The first difference of two states, none when they are the same.
fn differ(a: &Rows, b: &Rows) -> Option<String> {
    let of = |x: &Rows, t: &str| x.iter().find(|r| r.0 == t).map(|r| r.1.clone()).unwrap_or_default();
    a.iter().chain(b).find_map(|(t, _)| {
        let (x, y) = (of(a, t), of(b, t));
        (x != y).then(|| {
            let gone: Vec<_> = x.iter().filter(|r| !y.contains(r)).take(2).collect();
            let new: Vec<_> = y.iter().filter(|r| !x.contains(r)).take(2).collect();
            format!("table {t}: before {gone:?}, now {new:?}")
        })
    })
}

impl Rig {
    fn right_click(&mut self, x: f64, y: f64) {
        let pos = self.px(x, y);
        self.frame_m(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for pressed in [true, false] {
            let ev = Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
            self.frame_m(vec![ev], Modifiers::NONE);
        }
        self.settle(1);
    }

    fn undo(&mut self) {
        self.key_m(Key::Z, Modifiers::COMMAND);
    }

    fn redo(&mut self) {
        self.key_m(Key::Y, Modifiers::COMMAND);
    }

    /// The sentence `text` is on screen or is the last status.
    fn says(&self, text: &str) -> bool {
        self.a.ed.status.as_deref().is_some_and(|s| s.contains(text)) || self.words().iter().any(|w| w.contains(text))
    }
}

/// Tools that wait for clicks, with free places of the plan for each click.
const TOOLS: [&str; 12] = [
    "mod.move", "mod.copy", "mod.rotate", "mod.mirror", "mod.mirror_draw", "mod.array", "mod.scale", "mod.trim",
    "mod.extend", "mod.align", "ann.dim", "ann.dim_angular",
];

/// Clicks of `cmd` that begin it and write nothing.
fn begin(r: &mut Rig, cmd: &str, clicks: usize) {
    let on_walls = matches!(cmd, "mod.trim" | "mod.extend" | "mod.align" | "ann.dim" | "ann.dim_angular");
    // the walls are at y = -2 and x = 3
    let at = if on_walls { [(-2.0, -2.0), (3.0, 1.0)] } else { [(-1.0, 0.0), (1.0, 0.5)] };
    for (x, y) in at.into_iter().take(clicks) {
        r.tap(x, y);
    }
}

/// How many clicks of `cmd` are only a beginning.
fn free_clicks(cmd: &str) -> usize {
    match cmd {
        // Rotate starts with its centre set: the second click already turns
        "mod.scale" | "ann.dim" => 2,
        _ => 1,
    }
}

/// Begins every tool, leaves it by `leave` and demands: no row changed, no undo step, nothing
/// waits, and the next Move works from its first click.
fn left_midway(what: &str, leave: impl Fn(&mut Rig)) {
    let mut bad = vec![];
    for cmd in TOOLS {
        for clicks in 0..=free_clicks(cmd) {
            let (mut r, low, _, win) = scene();
            let up = r.a.ed.model.add_level("Upper", 3.0).unwrap();
            r.a.ed.reload().unwrap();
            assert_ne!(up, r.a.ed.level);
            r.select(&[low]);
            let (was, undo, level) = (rows(&r.a.ed.model), r.a.ed.undo_len(), r.a.ed.level);
            assert!(r.a.run(cmd), "{cmd}");
            begin(&mut r, cmd, clicks);
            leave(&mut r);
            let mut faults = vec![];
            if let Some(d) = differ(&was, &rows(&r.a.ed.model)) {
                faults.push(d);
            }
            if r.a.ed.undo_len() != undo {
                faults.push(format!("{} undo steps more", r.a.ed.undo_len() as i64 - undo as i64));
            }
            r.escape(5);
            if let Some(c) = r.a.active_command() {
                faults.push(format!("{c} still runs"));
            }
            r.a.ed.set_level(level);
            r.settle(2);
            r.select(&[low]);
            assert!(r.a.run("mod.move"));
            r.tap(-1.0, 0.0);
            r.tap(-1.0, 1.0);
            r.escape(4);
            if !near(r.middle(win), v2(0.5, -1.0)) || r.a.ed.undo_len() != undo + 1 {
                faults.push(format!("the next Move: window at {:?}, undo {}", r.middle(win), r.a.ed.undo_len()));
            }
            if !faults.is_empty() {
                bad.push(format!("{cmd} after {clicks} clicks: {}", faults.join("; ")));
            }
        }
    }
    assert!(bad.is_empty(), "{what}, {} faults:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn esc_in_the_middle_leaves_nothing() {
    left_midway("Esc", |r| r.escape(5));
}

#[test]
fn a_right_click_in_the_middle_leaves_nothing() {
    left_midway("right click", |r| r.right_click(0.0, 1.0));
}

#[test]
fn another_tool_in_the_middle_leaves_nothing() {
    left_midway("another tool", |r| {
        assert!(r.a.run("arch.wall"));
        r.settle(1);
    });
}

/// On the other level the clicks of the begun command change nothing there nor below.
#[test]
fn another_level_in_the_middle_leaves_nothing() {
    left_midway("another level", |r| {
        let ed = &mut r.a.ed;
        let up = ed.levels().iter().map(|l| l.0).find(|l| *l != ed.level).unwrap();
        ed.set_level(up);
        r.settle(2);
        r.tap(1.0, 0.5);
        r.tap(1.0, 1.5);
        r.tap(-1.0, 1.0);
    });
}

const BY_POINTS: [&str; 6] = ["mod.move", "mod.copy", "mod.rotate", "mod.mirror_draw", "mod.array", "mod.scale"];

/// A begun edit ends with its level and says so; a tool that is not begun goes on in silence.
#[test]
fn a_begun_edit_says_that_it_ended_with_its_level() {
    let said = crate::tr("modify_ops.level_ended", &[]);
    for cmd in BY_POINTS {
        for picked in [true, false] {
            let (mut r, low, _, _) = scene();
            let up = r.a.ed.model.add_level("Upper", 3.0).unwrap();
            r.a.ed.reload().unwrap();
            r.select(&[low][..usize::from(picked)]);
            assert!(r.a.run(cmd), "{cmd}");
            if picked {
                begin(&mut r, cmd, 1);
            }
            assert!(modify::running(&r.a.ed), "{cmd}");
            r.a.ed.status = None;
            r.a.ed.set_level(up);
            assert_eq!(modify::running(&r.a.ed), !picked, "{cmd}");
            assert_eq!(r.a.ed.status.as_deref() == Some(said.as_str()), picked, "{cmd}: {:?}", r.a.ed.status);
        }
    }
}

/// The clicks of a begun edit do not reach the project opened in the middle of it.
#[test]
fn another_project_in_the_middle_leaves_nothing() {
    for cmd in BY_POINTS {
        let (mut r, low, _, _) = scene();
        r.select(&[low]);
        assert!(r.a.run(cmd), "{cmd}");
        begin(&mut r, cmd, 1);
        r.a.ed.new_project().unwrap();
        crate::project_ui::after_swap(&mut r.a);
        r.settle(2);
        assert!(!modify::running(&r.a.ed), "{cmd}");
        let was = rows(&r.a.ed.model);
        r.tap(1.0, 0.5);
        r.tap(1.0, 1.5);
        assert_eq!(differ(&was, &rows(&r.a.ed.model)), None, "{cmd}");
        assert_eq!(r.a.ed.undo_len(), 0, "{cmd}");
    }
}

#[test]
fn the_3d_view_in_the_middle_leaves_nothing() {
    left_midway("3D and back", |r| {
        assert!(r.a.run("view.3d"));
        r.settle(3);
        assert!(r.a.run("view.plan"));
        r.settle(3);
    });
}

/// Ctrl+Z takes the clicks of the command back first, one by one, and no edit made before it.
#[test]
fn undo_in_the_middle_takes_the_clicks_back() {
    for cmd in ["mod.move", "mod.copy", "mod.rotate", "mod.mirror_draw", "mod.array", "mod.scale"] {
        for clicks in 1..=free_clicks(cmd) {
            let (mut r, low, _, _) = scene();
            r.select(&[low]);
            let (was, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
            assert!(r.a.run(cmd));
            begin(&mut r, cmd, clicks);
            for _ in 0..clicks {
                r.undo();
            }
            assert_eq!(differ(&was, &rows(&r.a.ed.model)), None, "{cmd} after {clicks}");
            assert_eq!((r.a.ed.undo_len(), r.a.ed.redo_len()), (undo, 0), "{cmd} after {clicks}");
        }
    }
}

/// The same point twice gives no distance and no direction: a sentence, no copy lying on its
/// original, no empty undo step, and the tool still waits for the point.
#[test]
fn one_point_clicked_twice_writes_nothing() {
    let said = crate::tr("drafting_tools.free.zero", &[]);
    for (cmd, clicks) in [("mod.move", 2), ("mod.copy", 2), ("mod.array", 2), ("mod.rotate", 2)] {
        let (mut r, low, _, _) = scene();
        r.select(&[low]);
        let (was, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
        assert!(r.a.run(cmd));
        if cmd == "mod.rotate" {
            // Space takes the centre at the cursor
            r.point(-1.0, 0.0);
            r.write(" ");
        }
        let mut seen = false;
        for _ in 0..clicks {
            r.tap(-1.0, 0.0);
            seen |= r.says(&said);
        }
        assert!(seen, "{cmd}: {:?}", r.a.ed.status);
        assert_eq!(differ(&was, &rows(&r.a.ed.model)), None, "{cmd}");
        assert_eq!(r.a.ed.undo_len(), undo, "{cmd}");
        assert!(modify::running(&r.a.ed), "{cmd} ended");
    }
}

/// A double click on the target makes one copy; on the reference ray it turns and scales nothing.
#[test]
fn the_last_point_clicked_twice_acts_once() {
    let (mut r, low, _, _) = scene();
    r.select(&[low]);
    let undo = r.a.ed.undo_len();
    let n = r.a.ed.walls.len();
    assert!(r.a.run("mod.copy"));
    r.tap(-1.0, 0.0);
    r.tap(-1.0, 1.0);
    r.tap(-1.0, 1.0);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.undo_len()), (n + 1, undo + 1));
    assert!(modify::running(&r.a.ed));
    for cmd in ["mod.rotate", "mod.scale"] {
        let (mut r, low, _, _) = scene();
        r.select(&[low]);
        let (was, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
        assert!(r.a.run(cmd));
        if cmd == "mod.rotate" {
            r.point(-1.0, 0.0);
            r.write(" ");
        } else {
            r.tap(-1.0, 0.0);
        }
        r.tap(-1.0, 1.0);
        r.tap(-1.0, 1.0);
        assert_eq!(differ(&was, &rows(&r.a.ed.model)), None, "{cmd}");
        assert_eq!(r.a.ed.undo_len(), undo, "{cmd}");
        assert!(modify::running(&r.a.ed), "{cmd} ended");
    }
}

/// Two quick clicks are the two points of the tool, not a double click on the selected wall.
#[test]
fn two_quick_clicks_of_a_tool_open_no_editor() {
    let (mut r, low, _, _) = scene();
    r.select(&[low]);
    assert!(r.a.run("mod.move"));
    r.tap(-1.0, 0.0);
    r.tap(-1.0, 1.0);
    r.settle(3);
    assert!(near(r.ends(low).0, v2(-3.0, -1.0)), "{:?} {:?}", r.ends(low), r.a.ed.status);
    assert!(!crate::wall_profile_ui::is_open(), "the wall editor came up");
}

/// Typed distances of Move: (units, mark, text, metres up), none where a sentence refuses it.
#[test]
fn a_typed_distance_is_read_in_every_way_of_writing_it() {
    use DecimalMark::{Comma, Point};
    let table: [(Units, DecimalMark, &str, Option<f64>); 17] = [
        (Units::Metric, Point, "500", Some(0.5)),
        (Units::Metric, Point, "1,000", Some(1.0)),
        (Units::Metric, Point, "1 000", Some(1.0)),
        (Units::Metric, Point, "12.5", Some(0.0125)),
        (Units::Metric, Point, "1.5m", Some(1.5)),
        (Units::Metric, Point, "3'6\"", Some(1.0668)),
        (Units::Metric, Comma, "12,5", Some(0.0125)),
        (Units::Metric, Comma, "1 000,5", Some(1.0005)),
        (Units::Imperial, Point, "3'", Some(0.9144)),
        (Units::Imperial, Point, "3'6\"", Some(1.0668)),
        (Units::Imperial, Point, "3'-6 1/2\"", Some(1.0795)),
        (Units::Imperial, Point, "6", Some(0.1524)),
        (Units::Metric, Point, "0", None),
        (Units::Metric, Point, "-500", None),
        (Units::Metric, Point, "5..0", None),
        (Units::Metric, Point, "99999999999", None),
        (Units::Metric, Point, "5=", None),
    ];
    let mut bad = vec![];
    for (units, mark, text, want) in table {
        for by_click in [false, true] {
            let (mut r, low, _, _) = scene();
            r.a.ed.tool.units = units;
            r.select(&[low]);
            let (was, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
            assert!(r.a.run("mod.move"));
            r.tap(-1.0, 0.0);
            r.point(-1.0, 1.0);
            modify::tool_mut(&mut r.a.ed).unwrap().mark = mark;
            r.a.ed.status = None;
            r.write(text);
            if by_click {
                r.tap(-1.0, 1.0);
            } else {
                r.key(Key::Enter);
            }
            let up = r.ends(low).0.y + 2.0;
            let ok = match want {
                Some(d) => (up - d).abs() < 1e-9 && r.a.ed.undo_len() == undo + 1,
                None => r.a.ed.status.is_some() && r.a.ed.undo_len() == undo && differ(&was, &rows(&r.a.ed.model)).is_none(),
            };
            if !ok {
                bad.push(format!("{units:?} {mark:?} {text:?} click {by_click}: {up} m, {:?}", r.a.ed.status));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Feet and inches typed for a drawn wall, a paste and a dragged end, as for Move.
#[test]
fn feet_and_inches_reach_a_dragged_end_in_the_mark_of_the_language() {
    let (mut r, low, _, _) = scene();
    r.a.ed.tool.units = Units::Imperial;
    r.select(&[low]);
    r.hold((-3.0, -2.0), (-2.5, -2.0));
    r.write("18'6\"");
    r.key(Key::Enter);
    let (a, b) = r.ends(low);
    assert!(((b - a).len() - 5.6388).abs() < 1e-9, "{}", (b - a).len());
    r.let_go(-2.5, -2.0);
    r.undo();

    r.a.ed.tool.units = Units::Metric;
    for (text, want) in [("5,500", 5.5), ("5 500", 5.5), ("5500.5", 5.5005)] {
        r.select(&[low]);
        r.hold((-3.0, -2.0), (-2.5, -2.0));
        r.write(text);
        r.key(Key::Enter);
        r.let_go(-2.5, -2.0);
        let (a, b) = r.ends(low);
        assert!(((b - a).len() - want).abs() < 1e-9, "{text}: {} {:?}", (b - a).len(), r.a.ed.status);
        r.undo();
    }
}

/// The comma of the language is a decimal mark at a grip as it is in Move.
#[test]
fn a_decimal_comma_counts_while_an_end_is_dragged() {
    let de = ddc_ui::i18n::Lang::De;
    // `set_lang` leaves the language of the process alone in a test build
    crate::with_test_locale(de, || {
        let (mut r, low, _, _) = scene();
        r.a.set_lang(de);
        r.settle(2);
        r.select(&[low]);
        r.hold((-3.0, -2.0), (-2.5, -2.0));
        r.write("5500,5");
        r.key(Key::Enter);
        let (a, b) = r.ends(low);
        assert!(((b - a).len() - 5.5005).abs() < 1e-9, "{} {:?}", (b - a).len(), r.a.ed.status);
    });
}

fn mod_clicks(r: &mut Rig, cmd: &str, ids: &[i64], at: &[(f64, f64)]) {
    r.a.ed.selection = ids.iter().map(|i| Sel::Wall(*i)).collect();
    r.settle(2);
    assert!(r.a.run(cmd), "{cmd}");
    for (x, y) in at {
        r.tap(*x, *y);
    }
    r.escape(5);
}

fn short_wall(r: &mut Rig) {
    crate::modify_tools::tests::walls(&mut r.a.ed, &[((2.0, 1.0), (2.0, 1.8))]);
    r.settle(2);
}

/// One edit of each tool on the scene.
const EDITS: [&str; 15] = [
    "mod.move", "mod.copy", "mod.rotate", "mod.mirror_draw", "mod.array", "radial", "mod.scale", "mod.offset",
    "mod.split", "mod.align", "mod.delete", "pull", "group", "mod.pin", "ann.dim",
];

fn edit(r: &mut Rig, what: &str, low: i64, right: i64) {
    match what {
        "mod.move" => mod_clicks(r, what, &[low], &[(-1.0, 0.0), (-1.0, 0.7)]),
        "mod.copy" => mod_clicks(r, what, &[low, right], &[(-1.0, 0.0), (-1.3, 0.7)]),
        "mod.rotate" => {
            r.select(&[right]);
            assert!(r.a.run(what));
            r.point(0.0, 1.0);
            r.write("30");
            r.key(Key::Enter);
            r.escape(4);
        }
        "mod.mirror_draw" => mod_clicks(r, what, &[low], &[(-2.0, 0.0), (2.0, 0.0)]),
        "mod.array" => mod_clicks(r, what, &[low], &[(-1.0, 0.0), (-1.0, 0.5)]),
        "radial" => {
            r.select(&[right]);
            assert!(r.a.run("mod.array"));
            modify::tool_mut(&mut r.a.ed).unwrap().opts.radial = true;
            r.tap(0.0, 0.0);
            r.tap(1.0, 0.0);
            r.tap(0.0, 1.0);
            r.escape(4);
        }
        "mod.scale" => mod_clicks(r, what, &[right], &[(0.0, 0.0), (1.0, 0.0), (1.5, 0.0)]),
        "mod.offset" => mod_clicks(r, what, &[], &[(-2.0, -1.95)]),
        "mod.split" => mod_clicks(r, what, &[], &[(-1.0, -2.0)]),
        // `short_wall` stands beside the right one
        "mod.align" => mod_clicks(r, what, &[], &[(2.0, 1.5), (3.0, 0.5)]),
        "mod.delete" => {
            r.select(&[low]);
            r.point(0.0, 0.0);
            r.key(Key::Delete);
            r.settle(2);
        }
        "pull" => {
            r.select(&[low]);
            r.hold((-3.0, -2.0), (-2.0, -2.0));
            r.let_go(-2.0, -2.0);
        }
        "group" => {
            r.select(&[low, right]);
            let ids = [("wall", low), ("wall", right)].map(|(k, i)| (k.to_string(), i));
            let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut Model| {
                let v: Vec<(&str, i64)> = ids.iter().map(|x| (x.0.as_str(), x.1)).collect();
                m.group_create("Corner", &v).map(|_| ())
            }));
            r.a.ed.run_op(op).unwrap();
        }
        "mod.pin" => {
            r.select(&[low]);
            assert!(r.a.run(what));
        }
        "ann.dim" => mod_clicks(r, what, &[], &[(-2.9, -2.0), (2.5, -2.0), (0.0, -1.0)]),
        _ => unreachable!(),
    }
    r.settle(1);
}

/// Undo gives every row back, redo gives the edit back, and the file opened again is the same.
#[test]
fn undo_and_redo_of_each_edit_give_every_value_back() {
    let mut bad = vec![];
    for what in EDITS {
        let (mut r, low, right, _) = scene();
        if what == "mod.align" {
            short_wall(&mut r);
        }
        let (first, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
        edit(&mut r, what, low, right);
        let steps = r.a.ed.undo_len() - undo;
        let done = rows(&r.a.ed.model);
        if steps == 0 || differ(&first, &done).is_none() {
            bad.push(format!("{what}: nothing was done, {:?}", r.a.ed.status));
            continue;
        }
        for round in 0..2 {
            (0..steps).for_each(|_| r.undo());
            if let Some(d) = differ(&first, &rows(&r.a.ed.model)) {
                bad.push(format!("{what}, undo {round}: {d}"));
            }
            (0..steps).for_each(|_| r.redo());
            if let Some(d) = differ(&done, &rows(&r.a.ed.model)) {
                bad.push(format!("{what}, redo {round}: {d}"));
            }
        }
        if let Some(d) = differ(&done, &reopened(&r.a.ed.model, what)) {
            bad.push(format!("{what}, opened again: {d}"));
        }
    }
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

fn reopened(m: &Model, name: &str) -> Rows {
    let name = name.replace('.', "_");
    let path = std::env::temp_dir().join(format!("ddc-edges-{}-{name}.ddc", std::process::id()));
    m.snapshot_to(&path).unwrap();
    let out = rows(&Model::open(path.to_str().unwrap()).unwrap());
    let _ = std::fs::remove_file(&path);
    out
}

/// Three edits, undone and one redone: exactly the state after the first; a new edit then drops
/// the other two for good.
#[test]
fn three_edits_undone_and_one_redone_is_the_state_after_the_first() {
    for set in [["mod.move", "mod.copy", "mod.mirror_draw"], ["pull", "mod.array", "mod.pin"], ["mod.offset", "group", "mod.scale"]] {
        let (mut r, low, right, _) = scene();
        let mut at = vec![(rows(&r.a.ed.model), r.a.ed.undo_len())];
        for what in set {
            edit(&mut r, what, low, right);
            at.push((rows(&r.a.ed.model), r.a.ed.undo_len()));
        }
        while r.a.ed.undo_len() > at[0].1 {
            let n = r.a.ed.undo_len();
            r.undo();
            assert_eq!(r.a.ed.undo_len(), n - 1, "{set:?}");
        }
        assert_eq!(differ(&at[0].0, &rows(&r.a.ed.model)), None, "{set:?}: all undone");
        while r.a.ed.undo_len() < at[1].1 {
            r.redo();
        }
        assert_eq!(differ(&at[1].0, &rows(&r.a.ed.model)), None, "{set:?}: one redone");
        assert_eq!(differ(&at[1].0, &reopened(&r.a.ed.model, set[0])), None, "{set:?}: opened again");
        edit(&mut r, "mod.move", low, right);
        assert_eq!(r.a.ed.redo_len(), 0, "{set:?}");
    }
}

/// Around a full circle the copies stand where the preview shows them, none on the original.
#[test]
fn a_full_circle_of_copies_stands_where_the_preview_shows_it() {
    for (end, count) in [((1.0, 0.0), 4), ((0.0, 1.0), 3)] {
        let (mut r, _, right, _) = scene();
        r.select(&[right]);
        let axis = r.ends(right);
        let walls = r.a.ed.walls.len();
        assert!(r.a.run("mod.array"));
        modify::tool_mut(&mut r.a.ed).unwrap().opts.radial = true;
        r.write(&count.to_string());
        r.tap(0.0, 0.0);
        r.tap(1.0, 0.0);
        r.point(end.0, end.1);
        let shown: Vec<V2> = modify::tool(&r.a.ed).unwrap().array_xfs(&r.a.ed).iter().map(|f| f(axis.0)).collect();
        assert!(shown.iter().all(|p| !near(*p, axis.0)), "a copy on the original: {shown:?}");
        r.tap(end.0, end.1);
        r.escape(4);
        assert_eq!(r.a.ed.walls.len(), walls + count - 1);
        for p in shown {
            assert!(r.a.ed.walls.iter().any(|w| near(w.a, p)), "no copy at {p:?}");
        }
        r.undo();
        assert_eq!(r.a.ed.walls.len(), walls, "one undo");
    }
}

/// One of the selected walls cannot follow: both stay, and the sentence says why.
#[test]
fn a_selection_with_a_pinned_wall_moves_whole_or_not_at_all() {
    for cmd in ["mod.move", "mod.rotate", "mod.scale"] {
        let (mut r, low, right, _) = scene();
        r.select(&[right]);
        assert!(r.a.run("mod.pin"));
        let (was, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
        r.a.ed.status = None;
        r.select(&[low, right]);
        if r.a.run(cmd) {
            for (x, y) in [(-1.0, 0.0), (0.0, 0.0), (0.0, 1.0)] {
                r.tap(x, y);
            }
        }
        assert!(r.a.ed.status.is_some(), "{cmd}: nothing was said");
        assert_eq!(differ(&was, &rows(&r.a.ed.model)), None, "{cmd}: {:?}", r.a.ed.status);
        assert_eq!(r.a.ed.undo_len(), undo, "{cmd}");
    }
}

/// A member moved while its group is edited: the other place follows on Finish; Cancel keeps it.
#[test]
fn a_member_edited_inside_its_group_changes_the_other_place_on_finish() {
    for finish in [true, false] {
        let (mut r, low, right, _) = scene();
        let items = [("wall", low), ("wall", right)];
        let (group, _) = r.a.ed.model.group_create("Corner", &items).unwrap();
        let level = r.a.ed.level;
        r.a.ed.model.group_place(group, level, 0.0, 8.0).unwrap();
        r.a.ed.reload().unwrap();
        r.settle(2);
        let others = |r: &Rig| -> Vec<(V2, V2)> {
            r.a.ed.walls.iter().filter(|w| w.id != low && w.id != right).map(|w| (w.a, w.b)).collect()
        };
        let far = others(&r);
        assert_eq!(far.len(), 2);
        r.select(&[low]);
        assert!(r.a.run("mod.group_edit"));
        r.select(&[low]);
        r.hold((-3.0, -2.0), (-2.0, -2.0));
        r.let_go(-2.0, -2.0);
        assert!(near(r.ends(low).0, v2(-2.0, -2.0)), "{:?} {:?}", r.ends(low), r.a.ed.status);
        assert!(r.a.run(if finish { "mod.group_finish" } else { "mod.group_cancel" }));
        r.settle(2);
        let now = others(&r);
        let longest = |v: &[(V2, V2)]| v.iter().map(|(a, b)| (*b - *a).len()).fold(0.0, f64::max);
        let want = if finish { 5.0 } else { 6.0 };
        assert!((longest(&now) - want).abs() < 1e-6, "finish {finish}: {far:?} {now:?} {:?}", r.a.ed.status);
    }
}

/// The window "paste to levels" by its own boxes and button: a copy on the ticked level only.
#[test]
fn paste_to_levels_goes_by_the_ticked_boxes() {
    let (mut r, low, _, _) = scene();
    for (name, z) in [("Second", 3.0), ("Third", 6.0)] {
        r.a.ed.model.add_level(name, z).unwrap();
    }
    r.a.ed.reload().unwrap();
    r.select(&[low]);
    assert!(r.a.run("edit.copy"));
    assert!(r.a.run("edit.paste_levels"));
    r.settle(3);
    let undo = r.a.ed.undo_len();
    let press = |r: &mut Rig, label: &str| {
        // the window is drawn last, over the browser with the same names
        let at = r.out.shapes.iter().rev().find_map(|s| super::super::text_rect(&s.shape, label, 0.0));
        let p = at.unwrap_or_else(|| panic!("{label} is not on screen")).center();
        r.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
        r.button(p, true);
        r.button(p, false);
        r.settle(2);
    };
    press(&mut r, "Third");
    press(&mut r, &crate::tr("clip.paste_action", &[]));
    let on = |r: &Rig, name: &str| -> i64 {
        let sql = "SELECT count(*) FROM wall WHERE level=(SELECT id FROM level WHERE name=?1)";
        r.a.ed.model.sql().query_row(sql, [name], |q| q.get(0)).unwrap()
    };
    assert_eq!((on(&r, "Second"), on(&r, "Third")), (0, 1), "{:?}", r.a.ed.status);
    assert_eq!(r.a.ed.undo_len(), undo + 1);
    r.undo();
    assert_eq!(on(&r, "Third"), 0, "one undo");
}

/// A wall under a roof keeps its attachment when it is moved, and one undo restores its top.
#[test]
fn a_wall_moved_under_its_roof_stays_attached() {
    use ddc_model::{RoofKind, RoofSpec};
    let (mut r, low, _, _) = scene();
    let level = r.a.ed.level;
    let sql = "SELECT id FROM slab_type ORDER BY id LIMIT 1";
    let slab_type: i64 = r.a.ed.model.sql().query_row(sql, [], |q| q.get(0)).unwrap();
    let ring = vec![(-4.0, -3.0), (4.0, -3.0), (4.0, 3.0), (-4.0, 3.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let roof = r.a.ed.model.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
    r.a.ed.model.attach_wall_top(low, roof).unwrap();
    r.a.ed.reload().unwrap();
    r.settle(2);
    let was = rows(&r.a.ed.model);
    let height = |r: &Rig| -> f64 {
        let v = r.a.ed.model.wall_top_profile(low).unwrap().expect("a top under the roof");
        v.iter().map(|p| p.1).fold(0.0, f64::max)
    };
    let before = height(&r);
    mod_clicks(&mut r, "mod.move", &[low], &[(-1.0, 0.0), (-1.0, 1.0)]);
    assert!(near(r.ends(low).0, v2(-3.0, -1.0)), "{:?} {:?}", r.ends(low), r.a.ed.status);
    assert_eq!(r.a.ed.model.wall_top_roof(low).unwrap(), Some(roof));
    let rise = height(&r) - before;
    assert!((rise - 30f64.to_radians().tan()).abs() < 1e-6, "one metre inward at 30 degrees: {rise}");
    r.undo();
    assert_eq!(differ(&was, &rows(&r.a.ed.model)), None);
}

/// Esc, Enter, Backspace, Tab and digits mean the same in every edit tool.
#[test]
fn the_same_keys_work_in_every_edit_tool() {
    for cmd in ["mod.move", "mod.copy", "mod.rotate", "mod.array", "mod.offset", "mod.scale", "mod.split"] {
        let (mut r, low, _, _) = scene();
        r.select(&[low]);
        let (was, undo) = (rows(&r.a.ed.model), r.a.ed.undo_len());
        assert!(r.a.run(cmd));
        r.point(-1.0, 1.0);
        r.write("12");
        let input = |r: &Rig| modify::tool(&r.a.ed).map(|t| t.input.clone());
        assert_eq!(input(&r).as_deref(), Some("12"), "{cmd}: digits");
        r.key(Key::Backspace);
        assert_eq!(input(&r).as_deref(), Some("1"), "{cmd}: Backspace");
        r.key(Key::Tab);
        assert!(modify::running(&r.a.ed), "{cmd}: Tab");
        r.escape(1);
        assert_eq!(input(&r).as_deref(), Some(""), "{cmd}: the first Esc takes the number");
        r.escape(1);
        assert!(!modify::running(&r.a.ed), "{cmd}: the second Esc ends the tool");
        assert_eq!(differ(&was, &rows(&r.a.ed.model)), None, "{cmd}");
        assert_eq!(r.a.ed.undo_len(), undo, "{cmd}");
    }
}

/// Double click, a change, Finish: the other place follows; a third click of the run opens nothing more.
#[test]
fn a_double_click_opens_the_group_and_finish_updates_the_other_place() {
    for clicks in [2, 3] {
        let (mut r, low, right, _) = scene();
        let (group, inst) = r.a.ed.model.group_create("Corner", &[("wall", low), ("wall", right)]).unwrap();
        let level = r.a.ed.level;
        r.a.ed.model.group_place(group, level, 0.0, 8.0).unwrap();
        r.a.ed.model.guard_groups(true);
        r.a.ed.reload().unwrap();
        r.settle(2);
        let far: Vec<i64> = r.a.ed.walls.iter().map(|w| w.id).filter(|w| *w != low && *w != right).collect();
        let pos = r.px(-2.0, -2.0);
        r.frame_m(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for _ in 0..clicks {
            r.button(pos, true);
            r.button(pos, false);
        }
        r.settle(1);
        assert_eq!(r.a.ed.model.edited_group(), Some(inst), "{clicks} clicks: {:?}", r.a.ed.status);
        assert_eq!(r.a.ed.status, Some(crate::tr("clip.edit_hint", &[])), "{clicks} clicks");
        r.settle(12);
        r.select(&[low]);
        r.hold((-3.0, -2.0), (-2.0, -2.0));
        r.let_go(-2.0, -2.0);
        assert!(near(r.ends(low).0, v2(-2.0, -2.0)), "{:?} {:?}", r.ends(low), r.a.ed.status);
        assert!(r.a.run("mod.group_finish"));
        r.settle(2);
        let longest = far.iter().map(|w| (r.ends(*w).1 - r.ends(*w).0).len()).fold(0.0, f64::max);
        assert!((longest - 5.0).abs() < 1e-6, "{longest} {:?}", r.a.ed.status);
        assert_eq!(r.a.ed.model.edited_group(), None);
    }
}

/// In an open group a double click on an element of it runs the element's own command, and one on
/// another group says that an edit is under way.
#[test]
fn inside_an_open_group_a_double_click_is_for_the_element() {
    let (mut r, low, right, _) = scene();
    let (_, inst) = r.a.ed.model.group_create("A", &[("wall", low)]).unwrap();
    r.a.ed.model.group_create("B", &[("wall", right)]).unwrap();
    r.a.ed.reload().unwrap();
    r.select(&[low]);
    assert_eq!(crate::edit_here::dbl_here(&r.a.ed), Some("mod.group_edit"));
    r.select(&[low, right]);
    assert_eq!(crate::edit_here::dbl_here(&r.a.ed), None, "two groups");
    r.select(&[low]);
    assert!(r.a.run("mod.group_edit"));
    // opening selects the whole group; the first click of the two takes the wall alone
    r.select(&[low]);
    assert_eq!(crate::edit_here::dbl_here(&r.a.ed), Some("ctx.wall.profile"));
    r.select(&[right]);
    let cmd = crate::edit_here::dbl_here(&r.a.ed).unwrap();
    assert!(r.a.run(cmd));
    assert_eq!(r.a.ed.status, Some(crate::tr("clip.already_editing", &[])));
    assert_eq!(r.a.ed.model.edited_group(), Some(inst));
}

/// The note and its button on the screen: a window on one place, then in both.
#[test]
fn the_button_on_the_screen_adds_a_window_to_every_place() {
    let (mut r, _, right, _) = scene();
    let (group, _) = r.a.ed.model.group_create("Side", &[("wall", right)]).unwrap();
    let level = r.a.ed.level;
    r.a.ed.model.group_place(group, level, 6.0, 0.0).unwrap();
    r.a.ed.model.guard_groups(true);
    r.a.ed.reload().unwrap();
    r.settle(3);
    let was: i64 = r.a.ed.model.sql().query_row("SELECT count(*) FROM opening", [], |q| q.get(0)).unwrap();
    let spec = ddc_model::OpeningSpec { along: 1.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() };
    let op = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut Model| m.add_opening(right, &spec).map(|_| ())));
    r.a.ed.run_op(op).unwrap();
    r.settle(6);
    assert!(r.says(&crate::tr("clip.beside_group", &[("n", "1")])), "{:?}", r.words());
    let label = crate::tr("clip.take_in", &[]);
    let at = r.out.shapes.iter().rev().find_map(|s| super::super::text_rect(&s.shape, &label, 0.0));
    let p = at.expect("the button is on screen").center();
    r.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
    r.button(p, true);
    r.button(p, false);
    r.settle(3);
    let now: i64 = r.a.ed.model.sql().query_row("SELECT count(*) FROM opening", [], |q| q.get(0)).unwrap();
    assert_eq!(now, was + 2, "{:?}", r.a.ed.status);
}
