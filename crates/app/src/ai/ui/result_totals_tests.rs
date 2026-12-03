// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::super::result_tabs::tests as t;
use super::*;
use ddc_model::checks::{Fix, Severity};
use ddc_model::scope::{FactSpec, Subject};
use ddc_model::{OpeningSpec, WallSpec};

fn editor() -> (Editor, Vec<ElKey>) {
    let mut ed = Editor::new_in_memory().unwrap();
    let w = WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: ed.level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ed.types[0].id,
        offset0: None,
    };
    // one undo step of the editor
    let f = move |m: &mut Model| m.add_wall(&w).map(|_| ());
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(f))).unwrap();
    let id = ed.model.walls_of_type(ed.types[0].id).unwrap()[0];
    (ed, vec![("wall".into(), id)])
}

fn info(ed: &Editor, ids: &[ElKey]) -> ResultInfo {
    ResultInfo {
        receipt: 1,
        mark: OpMark { seq: 1, stamp: 1, len: 1 },
        key: ModelKey::of(ed),
        on_stack: true,
        created: ids.to_vec(),
        changed: vec![],
        deleted: vec![],
    }
}

fn read(st: &mut State, ed: &Editor, ids: &[ElKey]) -> Shown {
    let r = info(ed, ids);
    st.refresh(ed, &r);
    st.of(&r).expect("just read").clone()
}

fn door(ed: &mut Editor, wall: i64) {
    let f = move |m: &mut Model| {
        let o = OpeningSpec { along: 2.0, width: 1.0, sill: 0.0, height: 2.0, kind: "door".into() };
        m.add_opening(wall, &o).map(|_| ())
    };
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(f))).unwrap();
}

#[test]
fn wall_totals_have_openings_taken_out_and_follow_undo_and_redo() {
    let (mut ed, ids) = editor();
    let mut st = State::default();
    let full = read(&mut st, &ed, &ids).totals;
    assert_eq!((full.lines.len(), full.lines[0].n), (1, 1));
    assert!((full.lines[0].area - 18.0).abs() < 0.2, "{}", full.lines[0].area);
    assert!(full.lines[0].volume > 0.0);
    assert_eq!(Openings::of("wall"), Openings::Deducted);
    door(&mut ed, ids[0].1);
    let cut = read(&mut st, &ed, &ids).totals;
    assert!((full.lines[0].area - cut.lines[0].area - 2.0).abs() < 1e-6, "{}", cut.lines[0].area);
    assert!(cut.lines[0].volume < full.lines[0].volume);
    ed.undo();
    assert_eq!(read(&mut st, &ed, &ids).totals, full);
    ed.redo();
    assert_eq!(read(&mut st, &ed, &ids).totals, cut);
}

#[test]
fn a_taken_back_element_is_not_counted_and_never_a_gap() {
    let (mut ed, ids) = editor();
    let mut st = State::default();
    read(&mut st, &ed, &ids);
    ed.undo();
    let s = read(&mut st, &ed, &ids);
    assert!(s.totals.lines.is_empty());
    assert!(s.gaps.unwrap().is_empty());
}

#[test]
fn a_reopened_model_is_read_again() {
    let (mut ed, ids) = editor();
    let mut st = State::default();
    let before = read(&mut st, &ed, &ids).key;
    let copy = ed.model.worker_copy().unwrap().open().unwrap();
    ed.replace_model(copy).unwrap();
    let s = read(&mut st, &ed, &ids);
    assert_ne!(s.key, before);
    assert_eq!(s.totals.lines[0].n, 1);
    let empty = Editor::new_in_memory().unwrap();
    assert!(read(&mut st, &empty, &ids).totals.lines.is_empty());
    assert!(read(&mut st, &empty, &[]).totals.lines.is_empty());
}

#[test]
fn another_result_of_the_same_model_has_its_own_numbers() {
    let (ed, ids) = editor();
    let mut st = State::default();
    let one = info(&ed, &ids);
    st.refresh(&ed, &one);
    let other = ResultInfo { mark: OpMark { seq: 2, stamp: 2, len: 1 }, created: vec![], ..one.clone() };
    assert_eq!(count(&st, &other), None, "nothing read for it yet");
    st.refresh(&ed, &other);
    assert!(st.of(&other).unwrap().totals.lines.is_empty());
    assert!(st.of(&one).is_none());
}

#[test]
fn an_idle_frame_reads_nothing_again_and_a_closed_tab_nothing_at_all() {
    let mut a = t::app();
    let ids: Vec<ElKey> = t::draw(&mut a, &[0.0]).into_iter().map(t::key).collect();
    let r = info(&a.ed, &ids);
    let mut st = State::default();
    sync(&mut st, &mut a, &r, false);
    assert!(st.shown.is_none());
    sync(&mut st, &mut a, &r, true);
    let p = st.of(&r).unwrap().totals.lines.as_ptr();
    sync(&mut st, &mut a, &r, true);
    assert_eq!(st.of(&r).unwrap().totals.lines.as_ptr(), p);
}

#[test]
fn only_unconfirmed_assumed_facts_of_the_result_are_listed() {
    let (mut ed, ids) = editor();
    let id = ids[0].1;
    let mut f = FactSpec::new(Subject::new("wall", id), "fire rating", "REI 60", "");
    f.source = FactSource::Assumed;
    let fact = ed.model.set_fact(&f).unwrap();
    let mut entered = FactSpec::new(Subject::new("wall", id), "finish", "paint", "");
    entered.source = FactSource::Entered;
    ed.model.set_fact(&entered).unwrap();
    let got = assumed(&ed.model, &ids);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].name.as_str(), got[0].value.as_str()), ("fire rating", "REI 60"));
    assert!(assumed(&ed.model, &[("wall".into(), id + 1)]).is_empty());
    ed.model.confirm_fact(fact, "person", 1).unwrap();
    assert!(assumed(&ed.model, &ids).is_empty(), "confirmed: no longer an assumption");
}

/// The tab and the package ask the same rules, so they never disagree.
#[test]
fn the_gaps_are_those_of_the_package() {
    let (ed, ids) = editor();
    let (stop, rest) = crate::link::qa::run(&ed.model, false).unwrap();
    let mine = gaps(&ed.model, &ids).unwrap();
    assert!(mine.len() <= stop.len() + rest.len());
    let last_stop = mine.iter().rposition(|f| crate::link::qa::blocks(f, false));
    let first_note = mine.iter().position(|f| !crate::link::qa::blocks(f, false));
    assert!(!matches!((last_stop, first_note), (Some(s), Some(n)) if s > n), "what stops comes first");
}

#[test]
fn the_tab_fits_the_card_and_writes_nothing() {
    let mut a = t::app();
    let ids: Vec<ElKey> = t::draw(&mut a, &[0.0, 20.0]).into_iter().map(t::key).collect();
    for i in 0..12 {
        let name = format!("A very long fact name that no one ever made any shorter than this {i}");
        let mut f = FactSpec::new(Subject::new("wall", ids[0].1), &name, "REI 60", "");
        f.source = FactSource::Assumed;
        a.ed.model.set_fact(&f).unwrap();
    }
    let r = info(&a.ed, &ids);
    let mut st = State::default();
    sync(&mut st, &mut a, &r, true);
    let head = a.ed.model.change_head();
    for lang in t::LANGS {
        for w in [320.0f32, 376.0] {
            let (seen, texts) =
                t::drawn(&a, lang, w, |ui, cx, acts, hot| show(ui, cx, &st, &r, acts, hot));
            assert!(texts.len() > 5, "{lang:?}: {texts:?}");
            assert!(seen.iter().all(|s| s.right <= w + 0.5), "{lang:?} {w}: {seen:?}");
            assert!(texts.iter().all(|x| !x.starts_with("ai.")), "{lang:?}: {texts:?}");
        }
    }
    assert_eq!(a.ed.model.change_head(), head, "the tab wrote to the model");
}

fn gap(msg_key: &'static str, args: Vec<(&'static str, String)>, elements: Vec<ElKey>) -> Finding {
    Finding {
        rule: "missing_params",
        severity: Severity::Info,
        elements,
        at: None,
        measure: None,
        msg_key,
        args,
        fix: Fix::None,
    }
}

#[test]
fn a_check_text_has_every_gap_filled_in_every_written_language() {
    let mut a = t::app();
    let ids: Vec<ElKey> = t::draw(&mut a, &[0.0]).into_iter().map(t::key).collect();
    let r = info(&a.ed, &ids);
    let mut st = State::default();
    sync(&mut st, &mut a, &r, true);
    let args = vec![("param", "Rating-X".to_string()), ("category", "wall".to_string()), ("count", "2".to_string())];
    let f = gap("ai.check.param_missing", args, ids.clone());
    st.shown.as_mut().unwrap().gaps = Ok(vec![f]);
    for lang in t::LANGS {
        let (_, texts) = t::drawn(&a, lang, 376.0, |ui, cx, acts, hot| show(ui, cx, &st, &r, acts, hot));
        assert!(texts.iter().any(|x| x.contains("Rating-X")), "{lang:?}: {texts:?}");
        assert!(texts.iter().all(|x| !x.contains('{')), "{lang:?}: {texts:?}");
    }
}

#[test]
fn findings_a_rule_left_out_are_counted_and_never_listed_as_one() {
    let (ed, ids) = editor();
    let more = || gap("ai.check.more", vec![("count", "7".into())], vec![]);
    let (v, over) = listed(vec![gap("ai.check.param_missing", vec![], ids.clone()), more(), more()]);
    assert_eq!((v.len(), over), (1, 14));
    let mut st = State::default();
    let r = info(&ed, &ids);
    st.refresh(&ed, &r);
    let s = st.shown.as_mut().unwrap();
    (s.gaps, s.over) = (Ok(v), over);
    assert_eq!(count(&st, &r).map(|c| c.n), Some(15));
}

#[test]
fn a_result_without_gaps_has_no_zero_on_its_tab() {
    let (ed, ids) = editor();
    let mut st = State::default();
    let r = info(&ed, &ids);
    st.refresh(&ed, &r);
    let s = st.shown.as_mut().unwrap();
    (s.gaps, s.over) = (Ok(vec![]), 0);
    assert_eq!(count(&st, &r), None);
}
