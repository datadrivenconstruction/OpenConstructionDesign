// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::super::result_tabs::tests as t;
use super::*;
use ddc_model::{OpMark, WallSpec};
use std::time::Duration;

/// `n` walls as one AI step: the app, the keys and the step's undo-log row.
fn applied(n: i64) -> (EditorApp, Vec<ElKey>, OpMark) {
    let mut a = t::app();
    let specs: Vec<WallSpec> = (0..n)
        .map(|i| WallSpec { a: (0.0, i as f64), b: (4.0, i as f64), ..t::spec(&a, 0.0) })
        .collect();
    a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.add_walls(&specs).map(|_| ())))).unwrap();
    let keys = t::wall_ids(&a).into_iter().map(t::key).collect();
    let mark = a.ed.model.op_mark_at(0).unwrap().unwrap();
    (a, keys, mark)
}

fn info(a: &EditorApp, keys: &[ElKey], mark: OpMark) -> ResultInfo {
    ResultInfo {
        receipt: mark.seq,
        mark,
        key: ModelKey::of(&a.ed),
        on_stack: true,
        created: keys.to_vec(),
        changed: vec![],
        deleted: vec![],
    }
}

/// One frame of the open tab.
fn frame(st: &mut State, a: &mut EditorApp, keys: &[ElKey], mark: OpMark) -> ResultInfo {
    let r = info(a, keys, mark);
    sync(st, a, &r, true);
    r
}

fn open(a: &mut EditorApp, keys: &[ElKey], mark: OpMark) -> State {
    let mut st = State::default();
    frame(&mut st, a, keys, mark);
    st
}

fn height(st: &State) -> Ctl {
    st.ctls.iter().find(|c| c.key == Key::Row("wall", "geom.height")).expect("height").clone()
}

fn thickness(st: &State) -> Ctl {
    st.ctls.iter().find(|c| matches!(c.key, Key::Layer(..))).expect("layer").clone()
}

fn set(st: &mut State, c: &Ctl, v: f64) {
    st.pending.insert(c.key, v);
}

fn wait(st: &mut State) {
    let t = Instant::now();
    while st.waiting {
        st.poll();
        assert!(t.elapsed() < Duration::from_secs(120), "no answer from the preview worker");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_result_has_only_the_values_its_elements_have() {
    let (mut a, keys, r) = applied(2);
    let st = open(&mut a, &keys, r);
    assert!(st.ctls.iter().all(|c| c.table() == "wall"));
    assert_eq!(height(&st).value, Some(3.0));
    assert!(!st.ctls.iter().any(|c| matches!(c.unit(), Unit::Type(_) | Unit::Choice(_))));
    let empty = open(&mut a, &[], r);
    assert!(empty.ctls.is_empty(), "no element: no slider");
}

#[test]
fn apply_is_one_undo_step_for_all_values_and_redo_brings_them_back() {
    let (mut a, keys, r) = applied(3);
    let mut st = open(&mut a, &keys, r);
    let (h, t) = (height(&st), thickness(&st));
    set(&mut st, &h, 4.0);
    set(&mut st, &t, 0.31);
    let steps = a.ed.undo_len();
    let ws = st.writes().unwrap();
    assert_eq!(st.apply(&mut a.ed, ws).unwrap(), 2);
    assert_eq!(a.ed.undo_len(), steps + 1);
    let st = open(&mut a, &keys, r);
    assert_eq!(height(&st).value, Some(4.0));
    assert!((thickness(&st).value.unwrap() - 0.31).abs() < 1e-9);
    a.ed.undo();
    let st = open(&mut a, &keys, r);
    assert_eq!(height(&st).value, Some(3.0));
    assert!((thickness(&st).value.unwrap() - t.value.unwrap()).abs() < 1e-9);
    a.ed.redo();
    let st = open(&mut a, &keys, r);
    assert_eq!(height(&st).value, Some(4.0));
    assert!((thickness(&st).value.unwrap() - 0.31).abs() < 1e-9);
}

#[test]
fn unsaved_values_go_away_after_undo_redo_and_a_manual_edit() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    let moves: [fn(&mut Editor, i64); 3] = [
        |ed, id| {
            let op = OpFn(Arc::new(move |m: &mut Model| {
                let row = rows_of("wall").into_iter().find(|r| r.key == "geom.height").unwrap();
                (row.set)(m, id, 3.5)
            }));
            ed.run_op(op).unwrap();
        },
        |ed, _| ed.undo(),
        |ed, _| ed.redo(),
    ];
    let want = [None, Some(3.0), None];
    for (go, want) in moves.into_iter().zip(want) {
        frame(&mut st, &mut a, &keys, r);
        set(&mut st, &h, 9.0);
        st.shown = Some(Arc::new(PreviewSet::default()));
        go(&mut a.ed, keys[0].1);
        frame(&mut st, &mut a, &keys, r);
        assert!(st.pending.is_empty(), "a value of the model before the step");
        assert!(preview(&st).is_none(), "a preview of the model before the step");
        assert_eq!(height(&st).value, want, "one wall is 3.5 m, the other 3 m: different values");
    }
}

#[test]
fn a_reopened_model_shows_its_own_values_and_never_a_wrong_ai_value() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    set(&mut st, &h, 4.0);
    let ws = st.writes().unwrap();
    st.apply(&mut a.ed, ws).unwrap();
    frame(&mut st, &mut a, &keys, r);
    set(&mut st, &h, 9.0);
    let copy = a.ed.model.worker_copy().unwrap().open().unwrap();
    a.ed.replace_model(copy).unwrap();
    frame(&mut st, &mut a, &keys, r);
    assert!(st.pending.is_empty());
    assert_eq!(height(&st).value, Some(4.0));
    assert!(st.ai.get(&h.key).is_none_or(|v| *v == 3.0), "the person's 4 m is not the AI's value");
}

#[test]
fn the_ai_value_stays_while_the_person_changes_it() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    set(&mut st, &h, 4.0);
    let ws = st.writes().unwrap();
    st.apply(&mut a.ed, ws).unwrap();
    frame(&mut st, &mut a, &keys, r);
    assert_eq!(height(&st).value, Some(4.0));
    assert_eq!(st.ai.get(&h.key), Some(&3.0), "the 4 m are the person's");
    a.ed.undo();
    frame(&mut st, &mut a, &keys, r);
    assert_eq!(st.ai.get(&h.key), Some(&3.0));
    // reading the older state wrote nothing
    let head = a.ed.model.change_head();
    let _ = open(&mut a, &keys, r);
    assert_eq!(a.ed.model.change_head(), head);
}

#[test]
fn a_shared_type_never_changes_without_an_answer() {
    let (mut a, keys, r) = applied(3);
    let mine = &keys[..1];
    let mut st = open(&mut a, mine, r);
    let t = thickness(&st);
    assert_eq!(t.others(), 2);
    set(&mut st, &t, 0.4);
    assert_eq!(st.writes().err(), Some("ai.params.apply.choose"));
    // a copy of the type for this wall only
    let Key::Layer(ty, _) = t.key else { unreachable!() };
    st.share.insert(ty, Share::NewType);
    let ws = st.writes().unwrap();
    assert_eq!(st.touched(&a.ed.model, &ws).len(), 1);
    st.apply(&mut a.ed, ws).unwrap();
    assert_eq!(a.ed.model.walls_of_type(ty).unwrap().len(), 2, "the others keep their type");
    let old = open(&mut a, &keys[1..], r);
    assert_eq!(thickness(&old).value, t.value);
    let new = open(&mut a, mine, r);
    assert!((thickness(&new).value.unwrap() - 0.4).abs() < 1e-9);
    assert_eq!(thickness(&new).others(), 0);
    // one undo step takes back the new type too
    a.ed.undo();
    assert_eq!(a.ed.model.walls_of_type(ty).unwrap().len(), 3);
}

#[test]
fn changing_the_type_itself_previews_and_changes_every_wall() {
    let (mut a, keys, r) = applied(3);
    let mut st = open(&mut a, &keys[..1], r);
    let t = thickness(&st);
    let Key::Layer(ty, _) = t.key else { unreachable!() };
    set(&mut st, &t, 0.4);
    st.share.insert(ty, Share::All);
    let ws = st.writes().unwrap();
    assert_eq!(st.touched(&a.ed.model, &ws).len(), 3);
    st.apply(&mut a.ed, ws).unwrap();
    let all = open(&mut a, &keys, r);
    assert!((thickness(&all).value.unwrap() - 0.4).abs() < 1e-9);
}

#[test]
fn a_refusal_gives_its_reason_and_leaves_the_model() {
    let (mut a, keys, r) = applied(2);
    let ids: Vec<(&str, i64)> = vec![("wall", keys[0].1)];
    a.ed.model.pin(&ids).unwrap();
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    let head = a.ed.model.op_top().unwrap();
    // pinned
    set(&mut st, &h, 4.0);
    let ws = st.writes().unwrap();
    let why = st.apply(&mut a.ed, ws).unwrap_err();
    assert!(!why.is_empty());
    assert_eq!(st.refused.as_deref(), Some(why.as_str()));
    assert!(preview(&st).is_none());
    // out of range
    st.reset();
    set(&mut st, &h, 1e6);
    let ws = st.writes().unwrap();
    assert!(st.apply(&mut a.ed, ws).is_err());
    // refused by the type itself
    st.reset();
    let t = thickness(&st);
    set(&mut st, &t, -1.0);
    let ws = st.writes().unwrap();
    assert!(st.apply(&mut a.ed, ws).is_err());
    assert_eq!(a.ed.model.op_top().unwrap(), head, "a refused value wrote nothing");
    assert_eq!(height(&open(&mut a, &keys, r)).value, Some(3.0));
}

#[test]
fn a_stale_offer_is_not_written() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    set(&mut st, &h, 4.0);
    let ws = st.writes().unwrap();
    // the walls are still there: only the check of the model state stops the write
    t::draw(&mut a, &[500.0]);
    let top = a.ed.model.op_top().unwrap();
    assert!(st.apply(&mut a.ed, ws).is_err());
    assert_eq!(a.ed.model.op_top().unwrap(), top);
    assert_eq!(height(&open(&mut a, &keys, r)).value, Some(3.0));
}

#[test]
fn the_preview_shows_the_newest_value_and_the_model_stays() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    let (top, head) = (a.ed.model.op_top().unwrap(), a.ed.model.change_head());
    for v in [4.0, 5.0, 6.0] {
        set(&mut st, &h, v);
        st.ask(&a.ed);
    }
    wait(&mut st);
    let p = preview(&st).expect("a preview");
    let b = p.boxes.get(&keys[0]).expect("the wall");
    assert!((b.max.z - b.min.z - 6.0).abs() < 1e-3, "height {}", b.max.z - b.min.z);
    assert_eq!(a.ed.model.op_top().unwrap(), top);
    assert_eq!(a.ed.model.change_head(), head, "the preview wrote to the model");
    // the same copy again, a lower value: the last ask is undone first
    set(&mut st, &h, 2.5);
    st.ask(&a.ed);
    wait(&mut st);
    let b = preview(&st).unwrap().boxes[&keys[0]];
    assert!((b.max.z - b.min.z - 2.5).abs() < 1e-3);
    st.reset();
    assert!(preview(&st).is_none());
}

#[test]
fn a_value_the_copy_refuses_shows_the_reason_before_apply() {
    let (mut a, keys, r) = applied(1);
    let mut st = open(&mut a, &keys, r);
    let t = thickness(&st);
    set(&mut st, &t, -1.0);
    st.ask(&a.ed);
    wait(&mut st);
    assert!(st.refused.is_some());
    assert!(preview(&st).is_none());
}

/// The time is printed, not judged: the runner sets it.
#[test]
fn the_preview_of_ten_thousand_walls_is_measured() {
    let (mut a, keys, r) = applied(10_000);
    let mut st = open(&mut a, &keys[..200], r);
    let t = Instant::now();
    frame(&mut st, &mut a, &keys[..200], r);
    let idle = t.elapsed().as_secs_f64() * 1e3;
    let h = height(&st);
    let t = Instant::now();
    set(&mut st, &h, 4.0);
    st.ask(&a.ed);
    let ui = t.elapsed().as_secs_f64() * 1e3;
    wait(&mut st);
    let first = st.last_ms.unwrap();
    set(&mut st, &h, 4.5);
    st.ask(&a.ed);
    wait(&mut st);
    eprintln!(
        "params preview, 10000 walls, 200 in the result: idle {idle:.2} ms, first ask on the UI thread \
         {ui:.1} ms, first build {first:.0} ms, next build {:.0} ms",
        st.last_ms.unwrap()
    );
    assert!(preview(&st).is_some(), "{:?}", st.refused);
}

#[test]
fn track_range_holds_the_value_and_stays_inside_the_row() {
    for (u, v, lo, hi) in [
        (Unit::Len, 3.0, 0.001, 1e3),
        (Unit::Len, 0.0, -1e4, 1e4),
        (Unit::Len, -0.2, -1e4, 1e4),
        (Unit::Len, 1.500125, -1e4, 1e4),
        (Unit::Len, 0.004, 0.001, 5.0),
        (Unit::Deg, 0.5, 1f64.to_radians(), 88f64.to_radians()),
        (Unit::Count, 1.0, 1.0, 50.0),
        (Unit::Pct, 2.0, 0.0, 30.0),
    ] {
        for sys in [Units::Metric, Units::Imperial] {
            let (a, b, step) = track(u, v, lo, hi, sys);
            let s = shown_of(u, v);
            assert!(a < b && step > 0.0, "{u:?}");
            assert!(a <= s + 1e-9 && s <= b + 1e-9, "{u:?}: {s} not in {a}..{b}");
            assert!(a >= shown_of(u, lo) - 1e-9, "{u:?}");
            let f = field_text(u, v, sys);
            let back = parse_field(u, &f, sys).unwrap_or_else(|| panic!("{u:?} {sys:?}: {f} is not read"));
            assert!((back - v).abs() < 0.01, "{u:?}: {f} reads {back}");
        }
    }
}

#[test]
fn a_closed_tab_drops_the_preview_and_the_values() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let h = height(&st);
    set(&mut st, &h, 4.0);
    st.ask(&a.ed);
    wait(&mut st);
    assert!(preview(&st).is_some());
    let i = info(&a, &keys, r);
    assert_eq!(count(&st, &i), None, "a number would move the strip");
    sync(&mut st, &mut a, &i, false);
    assert!(preview(&st).is_none() && st.pending.is_empty() && st.live.is_none());
    assert_eq!(count(&st, &i), None);
}

#[test]
fn the_buttons_write_through_the_same_path() {
    let (mut a, keys, r) = applied(2);
    let mut st = State::default();
    let i = frame(&mut st, &mut a, &keys, r);
    let h = height(&st);
    act(&mut st, &mut a, &i, Do::Set(h.key, Some(4.0)));
    act(&mut st, &mut a, &i, Do::Set(h.key, None));
    assert!(st.pending.is_empty(), "back on the model's value");
    act(&mut st, &mut a, &i, Do::Set(h.key, Some(4.0)));
    act(&mut st, &mut a, &i, Do::Reset);
    act(&mut st, &mut a, &i, Do::Apply);
    assert_eq!(height(&open(&mut a, &keys, r)).value, Some(3.0), "nothing to write after a reset");
    act(&mut st, &mut a, &i, Do::Set(h.key, Some(4.0)));
    act(&mut st, &mut a, &i, Do::Apply);
    assert_eq!(height(&open(&mut a, &keys, r)).value, Some(4.0));
    // the frame of the buttons is over: the model is another one
    let now = frame(&mut st, &mut a, &keys, r);
    act(&mut st, &mut a, &i, Do::Set(h.key, Some(7.0)));
    assert!(st.pending.is_empty());
    act(&mut st, &mut a, &now, Do::Set(h.key, Some(5.0)));
    assert_eq!(st.pending.get(&h.key), Some(&5.0));
}

#[test]
fn a_result_over_the_limit_has_no_sliders_and_says_so() {
    let (mut a, keys, r) = applied(1);
    let many: Vec<ElKey> = keys.iter().cycle().take(AUTO_MAX + 1).cloned().collect();
    let mut st = State::default();
    let i = frame(&mut st, &mut a, &many, r);
    assert!(st.ctls.is_empty());
    let (_, texts) = t::drawn(&a, Lang::En, 320.0, |ui, cx, acts, hot| show(ui, cx, &st, &i, acts, hot));
    let said = texts.join(" ").replace('\n', " ");
    assert!(said.contains("too many"), "{said}");
}

#[test]
fn the_tab_fits_the_card_in_every_written_language() {
    let (mut a, keys, r) = applied(3);
    let long = "Exterior wall with a very long type name that nobody shortened".repeat(2);
    a.ed.model.rename_wall_type(a.ed.types[0].id, &long).unwrap();
    a.ed.reload().unwrap();
    let why = "a reason that is long enough to need several lines on the card ".repeat(4);
    for lang in t::LANGS {
        for w in [320.0f32, 376.0] {
            for state in 0..4 {
                let mut st = State::default();
                let i = frame(&mut st, &mut a, &keys[..1], r);
                let th = thickness(&st);
                if state > 0 {
                    set(&mut st, &th, 0.4);
                }
                if let (Key::Layer(ty, _), true) = (th.key, state > 1) {
                    st.share.insert(ty, Share::All);
                }
                if state > 2 {
                    st.refused = Some(why.clone());
                }
                let (seen, texts) =
                    t::drawn(&a, lang, w, |ui, cx, acts, hot| show(ui, cx, &st, &i, acts, hot));
                let cat = Catalog::new(lang);
                let b = |k: &str| seen.iter().find(|s| s.label == cat.t(k)).unwrap_or_else(|| panic!("{lang:?}: {k}"));
                assert_eq!(b("ai.params.apply").enabled, state == 2, "{lang:?} {w} {state}");
                assert_eq!(b("ai.params.reset").enabled, state > 0, "{lang:?} {w} {state}");
                assert!(seen.iter().all(|s| s.right <= w + 0.5), "{lang:?} {w} {state}: {seen:?}");
                assert!(texts.iter().all(|x| !x.starts_with("ai.")), "{lang:?}: {texts:?}");
            }
        }
    }
}

#[test]
fn fields_of_two_open_results_are_never_the_same() {
    let (mut a, keys, r) = applied(1);
    let first = open(&mut a, &keys, r);
    t::draw(&mut a, &[40.0]);
    let mark = a.ed.model.op_mark_at(0).unwrap().unwrap();
    assert_ne!(mark, r);
    let second = open(&mut a, &keys, mark);
    let k = height(&first).key;
    assert_eq!(k, height(&second).key, "the same value in both");
    assert_ne!(first.id_of(k), second.id_of(k));
}

#[test]
fn a_moved_value_keeps_the_lines_under_the_slider() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let i = info(&a, &keys, r);
    let cat = Catalog::new(Lang::En);
    let ai = cat.t("ai.params.ai_set");
    let ai = ai.split('{').next().unwrap();
    let rows = |st: &State| {
        let (_, texts) = t::drawn(&a, Lang::En, 376.0, |ui, cx, acts, hot| show(ui, cx, st, &i, acts, hot));
        texts.iter().filter(|x| x.starts_with(ai)).count()
    };
    let before = rows(&st);
    assert!(before > 0);
    let h = height(&st);
    set(&mut st, &h, 4.0);
    assert_eq!(rows(&st), before);
}

#[test]
fn different_values_are_said_on_a_line_of_their_own() {
    let (mut a, keys, r) = applied(2);
    let id = keys[0].1;
    a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let row = geom_props::rows().into_iter().find(|x| x.kind == "wall" && x.key == "geom.height").unwrap();
        (row.set)(m, id, 5.0).map(|_| ())
    })))
    .unwrap();
    let st = open(&mut a, &keys, r);
    let i = info(&a, &keys, r);
    assert_eq!(height(&st).value, None);
    let cat = Catalog::new(Lang::En);
    let (_, texts) = t::drawn(&a, Lang::En, 376.0, |ui, cx, acts, hot| show(ui, cx, &st, &i, acts, hot));
    assert!(texts.contains(&cat.t("ai.params.varies")), "{texts:?}");
}

#[test]
fn notes_are_shaped_in_a_right_to_left_language() {
    let (mut a, keys, r) = applied(2);
    let mut st = open(&mut a, &keys, r);
    let i = info(&a, &keys, r);
    let cat = Catalog::new(Lang::Ar);
    let h = height(&st);
    set(&mut st, &h, 4.0);
    let check = |st: &State, raw: &str| {
        let (_, texts) = t::drawn(&a, Lang::Ar, 376.0, |ui, cx, acts, hot| show(ui, cx, st, &i, acts, hot));
        let word = raw.split_whitespace().next().unwrap();
        let shaped = ddc_ui::rtl::display_for(word, true);
        assert_ne!(word, shaped);
        assert!(texts.iter().any(|x| x.contains(&*shaped)), "{texts:?}");
        assert!(texts.iter().all(|x| !x.contains(raw)), "{texts:?}");
    };
    check(&st, &cat.t("ai.params.unwritten"));
    st.refused = Some("E7".into());
    check(&st, &cat.tf("ai.params.refused", &[("e", "E7")]));
}
