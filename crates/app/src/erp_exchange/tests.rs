// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ERP answer: the strict reader against its schema, what may replace what, the file beside
//! the model, the states and colours, the mark of one element and the revisions.

use super::doc::{parse, Refusal, RevStatus, VERSION};
use super::*;
use crate::modify_tools::tests::walls;
use ddc_ui::{Catalog, Lang};
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("../../data/erp_return/erp-return.example.json");
const SCHEMA: &str = include_str!("../../data/erp_return/erp-return.schema.json");
const LANGS: [Lang; 5] = [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja];

fn example() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

/// The example with the value at `at` replaced.
fn with(at: &str, v: Value) -> Value {
    let mut e = example();
    let (parent, name) = at.rsplit_once('/').unwrap();
    let p = e.pointer_mut(parent).unwrap_or_else(|| panic!("{at}"));
    match p {
        Value::Array(a) => a[name.parse::<usize>().unwrap()] = v,
        o => o[name] = v,
    }
    e
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc-erp-answer-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_example_is_read_and_follows_the_schema() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    ddc_io::contract::validate_with(&schema, &example()).unwrap();
    let a = parse(EXAMPLE.as_bytes()).unwrap();
    assert_eq!((a.revision_number, a.seq, a.day()), (3, 7, "2026-11-20"));
    assert_eq!(a.works.as_ref().unwrap().len(), 2);
    assert_eq!(a.person("p1"), "Site office");
    assert_eq!(
        a.person("p9"),
        "p9",
        "someone the answer does not list keeps the id"
    );
    // a byte order mark is not a mistake
    assert!(parse(&[b"\xef\xbb\xbf", EXAMPLE.as_bytes()].concat()).is_ok());
}

/// Each change breaks one rule; the schema and the reader must both refuse it.
#[test]
fn what_the_schema_refuses_the_reader_refuses() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let long = "x".repeat(2001);
    let cases = [
        ("/price", json!(1)),
        ("/works/0/price", json!("10")),
        ("/works/0/state", json!("paused")),
        ("/works/0/id", json!("")),
        ("/works/0/text", json!(long)),
        ("/works/0/text", Value::Null),
        ("/works/0/link", Value::Null),
        ("/works/0/link", json!("https://elsewhere.example/x")),
        ("/works/0/link", json!("//elsewhere.example/x")),
        ("/works/0/element_keys", json!("wall")),
        ("/works/0/element_keys/0", json!("")),
        ("/works", json!({})),
        ("/works", Value::Null),
        ("/seq", json!(0)),
        ("/seq", json!("7")),
        ("/revision_number", json!(0)),
        ("/project_id", json!("me")),
        ("/schedule/0/progress_percent", json!(101)),
        ("/schedule/0/progress_percent", json!(-1)),
        ("/remarks/0/point", json!([1, 2])),
        ("/remarks/0/kind", json!("note")),
        ("/documents/0/sha256", json!("AB")),
        ("/documents/0/media_type", json!("text/html")),
        ("/documents/0/bytes", json!(1u64 << 31)),
        (
            "/products/0/properties/0/unit",
            json!("a unit that is far too long"),
        ),
        ("/answers/0/result", json!("maybe")),
        ("/lock", json!({"held_by": "x"})),
        ("/history/0/status", json!("draft")),
        ("/people/0/role", json!("owner")),
        ("/people/0", json!(["p1", "Site office", "site"])),
        ("/works/0/state", json!({"planned": null})),
        ("/lock", json!(["Site", "2026-11-20T08:00:00Z"])),
    ];
    for (at, v) in cases {
        let bad = with(at, v);
        assert!(
            ddc_io::contract::validate_with(&schema, &bad).is_err(),
            "schema takes {at}"
        );
        assert!(
            matches!(parse(&bytes(&bad)), Err(Refusal::Broken(_))),
            "reader takes {at}"
        );
    }
}

/// Rules a schema cannot say.
#[test]
fn money_false_dates_and_double_answers_are_refused() {
    for (at, v) in [
        ("/products/0/properties/0/unit", json!("EUR/m2")),
        ("/products/0/properties/0/unit", json!("€")),
        ("/products/0/properties/0/unit", json!("usd")),
        ("/as_of", json!("2026-02-30T08:00:00Z")),
        ("/as_of", json!("2026-11-20 08:00")),
        ("/schedule/0/planned_start", json!("2026-13-01")),
        ("/answers/1/element_key", json!("wall/ext#1")),
    ] {
        assert!(
            matches!(parse(&bytes(&with(at, v.clone()))), Err(Refusal::Broken(_))),
            "{at} {v}"
        );
    }
    // a unit that only holds the letters of a currency is a unit
    assert!(parse(&bytes(&with(
        "/products/0/properties/0/unit",
        json!("W/(m K)")
    )))
    .is_ok());
    // the same field twice
    let twice = EXAMPLE.replacen("\"seq\": 7,", "\"seq\": 7, \"seq\": 8,", 1);
    assert!(matches!(parse(twice.as_bytes()), Err(Refusal::Broken(_))));
}

#[test]
fn another_version_is_named_in_every_language_and_a_foreign_file_is_not_an_answer() {
    let newer = with("/schema", json!("ddc-erp-return/2"));
    let r = parse(&bytes(&newer)).unwrap_err();
    assert_eq!(r, Refusal::Version("2".into()));
    for l in LANGS {
        let t = r.text(&Catalog::new(l));
        assert!(
            t.contains('2') && t.contains(VERSION) && !t.contains('{') && !t.contains("erp_back"),
            "{l:?}: {t}"
        );
    }
    // a newer answer with fields of its own is still a version matter
    let mut more = newer;
    more["weather"] = json!("rain");
    assert!(matches!(parse(&bytes(&more)), Err(Refusal::Version(_))));
    for text in [
        "",
        "{}",
        "[1]",
        "not json",
        "{\"schema\": \"ddc-diff/1\"}",
        "{\"schema\": 1}",
    ] {
        assert_eq!(parse(text.as_bytes()), Err(Refusal::Foreign), "{text}");
    }
    assert_eq!(
        parse(&vec![b' '; doc::MAX_BYTES as usize + 1]),
        Err(Refusal::TooBig)
    );
}

#[test]
fn every_refusal_reads_as_a_sentence_in_every_language() {
    let all = [
        Refusal::Unreadable("x".into()),
        Refusal::TooBig,
        Refusal::Foreign,
        Refusal::Version("2".into()),
        Refusal::Broken("x".into()),
        Refusal::OtherProject,
        Refusal::Older(7, 6),
        Refusal::Changed(7),
    ];
    for l in LANGS {
        let c = Catalog::new(l);
        for r in &all {
            let t = r.text(&c);
            assert!(
                !t.contains('{') && !t.contains("erp_back"),
                "{l:?} {r:?}: {t}"
            );
        }
        for v in View::ALL {
            assert!(!c.t(v.name()).contains("erp_back"), "{l:?} {v:?}");
            let words: std::collections::HashSet<String> =
                v.classes().iter().map(|k| k.text(&c)).collect();
            assert_eq!(
                words.len(),
                v.classes().len(),
                "{l:?} {v:?}: two states read the same"
            );
        }
    }
}

fn kept(v: &Value) -> Kept {
    Kept {
        answer: Arc::new(parse(&bytes(v)).unwrap()),
        bytes: Arc::new(bytes(v)),
    }
}

#[test]
fn an_older_changed_or_foreign_answer_does_not_replace_the_kept_one() {
    let old = kept(&example());
    let ok = |v: &Value| store::may_replace(Some(&old), &kept(v), None);
    assert_eq!(ok(&with("/seq", json!(8))), Ok(()));
    assert_eq!(
        ok(&example()),
        Ok(()),
        "the same answer again changes nothing"
    );
    assert_eq!(ok(&with("/seq", json!(6))), Err(Refusal::Older(7, 6)));
    assert_eq!(
        ok(&with("/works/0/state", json!("done"))),
        Err(Refusal::Changed(7))
    );
    let other = with("/project_id", json!("00000000-0000-4000-8000-0000000000ff"));
    assert_eq!(ok(&other), Err(Refusal::OtherProject));
    // the first answer is held against the project the model was opened from
    assert_eq!(
        store::may_replace(None, &old, Some("00000000-0000-4000-8000-0000000000ff")),
        Err(Refusal::OtherProject)
    );
    assert_eq!(
        store::may_replace(None, &old, Some("00000000-0000-4000-8000-000000000002")),
        Ok(())
    );
    assert_eq!(store::may_replace(None, &old, None), Ok(()));
}

fn wait(app: &mut EditorApp) {
    let ctx = egui::Context::default();
    for _ in 0..1000 {
        frame(app, &ctx);
        if app.erp_exchange.job.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the worker did not come back");
}

/// Two walls; the first carries the key the example answers for.
fn house() -> (Editor, Vec<i64>) {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(
        &mut ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((0.0, 3.0), (6.0, 3.0))],
    );
    let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    for (id, key) in ids.iter().zip(["wall/ext#1", "wall/ext#2"]) {
        let v = rusqlite::types::Value::Text(key.into());
        ed.model
            .set_prop("wall", *id, ddc_model::KEY_PROP, Some((v, "")))
            .unwrap();
    }
    (ed, ids)
}

fn app_of(ed: Editor) -> EditorApp {
    view_state::forget();
    let mut app = EditorApp::new(ed, None, "test".into());
    app.sh.cat = Catalog::new(Lang::En);
    app
}

#[test]
fn an_answer_is_kept_beside_the_model_and_comes_back_with_it() {
    let dir = tmp("beside");
    let model = dir.join("House.ddc");
    let (mut ed, _) = house();
    ed.save_project_as(&model).unwrap();
    let before = std::fs::read(&model).unwrap();
    let mut app = app_of(ed);
    let head = app.ed.model.change_head();
    let from = dir.join("from erp.json");
    std::fs::write(&from, EXAMPLE).unwrap();
    wait(&mut app);
    read_file(&mut app.erp_exchange, from.clone());
    wait(&mut app);
    assert_eq!(app.erp_exchange.kept.as_ref().unwrap().answer.seq, 7);
    assert_eq!(
        std::fs::read(store::sidecar(&model)).unwrap(),
        EXAMPLE.as_bytes(),
        "kept as it came"
    );
    assert_eq!(
        std::fs::read_to_string(&from).unwrap(),
        EXAMPLE,
        "the picked file is only read"
    );
    assert_eq!(
        std::fs::read(&model).unwrap(),
        before,
        "nothing goes into the model"
    );
    assert_eq!(app.ed.model.change_head(), head, "no step to undo");

    // a newer version is refused: the kept answer and both files stay
    let newer = dir.join("newer.json");
    std::fs::write(&newer, bytes(&with("/schema", json!("ddc-erp-return/2")))).unwrap();
    read_file(&mut app.erp_exchange, newer.clone());
    wait(&mut app);
    assert_eq!(
        app.erp_exchange.refused,
        Some(("newer.json".into(), Refusal::Version("2".into())))
    );
    assert_eq!(app.erp_exchange.kept.as_ref().unwrap().answer.seq, 7);
    assert!(newer.is_file());
    assert_eq!(
        std::fs::read(store::sidecar(&model)).unwrap(),
        EXAMPLE.as_bytes()
    );

    // saved under another name: the answer goes along
    let copy = dir.join("House 2.ddc");
    app.ed.save_project_as(&copy).unwrap();
    wait(&mut app);
    assert_eq!(
        std::fs::read(store::sidecar(&copy)).unwrap(),
        EXAMPLE.as_bytes()
    );

    // another model has no answer; the first one brings its own back
    let bare = dir.join("Bare.ddc");
    Editor::new_in_memory()
        .unwrap()
        .save_project_as(&bare)
        .unwrap();
    app.ed.open_project(&bare).unwrap();
    wait(&mut app);
    assert!(app.erp_exchange.kept.is_none() && app.erp_exchange.revisions.is_empty());
    app.ed.open_project(&model).unwrap();
    wait(&mut app);
    assert_eq!(app.erp_exchange.kept.as_ref().unwrap().answer.seq, 7);

    store::remove(&model).unwrap();
    assert!(!store::sidecar(&model).exists() && from.is_file());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_answer_to_an_unsaved_model_is_written_once_it_has_a_file() {
    let dir = tmp("unsaved");
    let (ed, _) = house();
    let mut app = app_of(ed);
    let from = dir.join("a.json");
    std::fs::write(&from, EXAMPLE).unwrap();
    wait(&mut app);
    read_file(&mut app.erp_exchange, from);
    wait(&mut app);
    assert!(app.erp_exchange.kept.is_some() && app.erp_exchange.unsaved.is_none());
    let model = dir.join("New.ddc");
    app.ed.save_project_as(&model).unwrap();
    wait(&mut app);
    assert_eq!(
        std::fs::read(store::sidecar(&model)).unwrap(),
        EXAMPLE.as_bytes()
    );
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn late_is_measured_against_the_day_of_the_answer() {
    let class = |t: Value, day: &str| {
        let mut t = t;
        (t["id"], t["text"], t["element_keys"]) = (json!("s"), json!("x"), json!([]));
        state::time_class(&serde_json::from_value(t).unwrap(), day)
    };
    assert_eq!(
        class(json!({"planned_finish": "2026-11-13"}), "2026-11-13"),
        2,
        "the last day is not late"
    );
    assert_eq!(
        class(json!({"planned_finish": "2026-11-13"}), "2026-11-14"),
        0
    );
    assert_eq!(
        class(
            json!({"planned_finish": "2026-11-13", "actual_start": "2026-11-04"}),
            "2026-11-20"
        ),
        0
    );
    assert_eq!(
        class(
            json!({"planned_finish": "2026-11-13", "actual_finish": "2026-11-19"}),
            "2026-11-20"
        ),
        3
    );
    assert_eq!(
        class(json!({"actual_start": "2026-11-04"}), "2026-11-20"),
        1
    );
    assert_eq!(class(json!({}), "2026-11-20"), 2);
}

#[test]
fn a_missing_list_is_not_an_empty_one() {
    let c = Catalog::new(Lang::En);
    let a = parse(&bytes(&with("/works", json!([])))).unwrap();
    assert_eq!(state::lines(&a, View::Works, None, &c), Lines::Told(vec![]));
    let mut v = example();
    v.as_object_mut().unwrap().remove("works");
    let a = parse(&bytes(&v)).unwrap();
    assert_eq!(state::lines(&a, View::Works, None, &c), Lines::Untold);
    assert_eq!(
        state::time_text("2026-11-20T08:00:00.5Z"),
        "2026-11-20 08:00 UTC"
    );
    assert_eq!(
        state::time_text("2026-11-20T08:00:00+02:00"),
        "2026-11-20 08:00 +02:00"
    );
}

#[test]
fn the_line_that_needs_attention_colours_the_element() {
    let c = Catalog::new(Lang::En);
    let a = parse(EXAMPLE.as_bytes()).unwrap();
    let told = state::lines(&a, View::Works, None, &c);
    let all = [true; 6];
    let of = state::by_key(told.all(), &all);
    assert_eq!(
        (of["wall/ext#1"], of["wall/ext#2"]),
        (1, 0),
        "in work, blocked"
    );
    // the filter takes blocked away: the second wall is in work as well
    let of = state::by_key(told.all(), &[false, true, true, true, true, true]);
    assert_eq!(of["wall/ext#2"], 1);

    let (ed, ids) = house();
    let here = present(&ed, &rows::rows(&ed));
    let lg = state::legend(View::Works, told.all(), &all, &here, &c);
    assert_eq!(lg.by, "Works");
    let rows: Vec<(&str, usize)> = lg
        .rows
        .iter()
        .map(|r| (r.value.as_str(), r.keys.len()))
        .collect();
    assert_eq!(&rows[..2], &[("! blocked", 1), ("~ in work", 1)]);
    assert_eq!(lg.rows[0].keys[0].id, ids[1]);
    assert_eq!(
        lg.count(),
        here.values().map(Vec::len).sum::<usize>(),
        "every element is in one row"
    );
}

#[test]
fn the_views_take_the_colours_and_give_them_back() {
    let (ed, ids) = house();
    let mut app = app_of(ed);
    wait(&mut app);
    let mut s = std::mem::take(&mut app.erp_exchange);
    s.take(kept(&example()));
    s.set_view(View::Works);
    s.tint = true;
    retint(&mut app, &mut s);
    let lg = view_state::legend().expect("coloured");
    assert!(lg.rows.iter().any(|r| r.value == "! blocked"));
    // a filter change keeps the camera where the person put it
    app.plan.scale = 77.0;
    s.on[0] = false;
    s.touch();
    retint(&mut app, &mut s);
    assert_eq!(app.plan.scale, 77.0);
    assert!(view_state::legend()
        .unwrap()
        .rows
        .iter()
        .all(|r| r.value != "! blocked"));
    // showing a line selects its elements, and the model is not edited
    show(
        &mut app,
        &mut s,
        &["wall/ext#1".to_string(), "gone#9".to_string()],
    );
    assert_eq!(app.ed.selection, vec![crate::editor::Sel::Wall(ids[0])]);
    // Reset view turns the switch off
    view_state::reset(&mut app);
    follow_view(&mut s);
    assert!(!s.tint && s.mine.is_none());
    // only the listed ones stay; a view that lists none hides nothing
    s.only = true;
    retint(&mut app, &mut s);
    follow_view(&mut s);
    assert!(s.only && s.isolated && view_state::legend().is_none());
    s.take(kept(&with("/works", json!([]))));
    retint(&mut app, &mut s);
    follow_view(&mut s);
    assert!(!s.isolated && !s.only && !view_state::active());
    s.take(kept(&example()));
    // the colours go when only they are switched off
    (s.tint, s.only) = (true, true);
    retint(&mut app, &mut s);
    s.tint = false;
    retint(&mut app, &mut s);
    follow_view(&mut s);
    assert!(s.only && s.isolated && view_state::legend().is_none());
    s.only = false;
    retint(&mut app, &mut s);
    // and our own switch off takes the colours off
    s.tint = true;
    retint(&mut app, &mut s);
    assert!(view_state::legend().is_some());
    s.tint = false;
    retint(&mut app, &mut s);
    assert!(view_state::legend().is_none());
    view_state::forget();
}

#[test]
fn one_element_has_one_mark() {
    let (ed, ids) = house();
    let mut app = app_of(ed);
    wait(&mut app);
    let el = |id: i64| ("wall".to_string(), id);
    assert_eq!(badge(&app, &el(ids[0])), None);
    app.erp_exchange.take(kept(&example()));
    let b = badge(&app, &el(ids[0])).unwrap();
    assert_eq!(
        (b.text.as_str(), b.sign),
        ("Answers by element: accepted", "\u{2713}")
    );
    // without a verdict the late date speaks
    let mut v = example();
    v.as_object_mut().unwrap().remove("answers");
    app.erp_exchange.take(kept(&v));
    assert_eq!(badge(&app, &el(ids[0])).unwrap().text, "Schedule: late");
    assert_eq!(badge(&app, &el(ids[1])).unwrap().text, "Works: blocked");
    app.erp_exchange.drop_answer();
    assert_eq!(badge(&app, &el(ids[0])), None);
}

struct Fixed(Vec<Revision>, Result<Option<Vec<u8>>, String>);

impl fetch::Source for Fixed {
    fn revisions(&self) -> Result<Vec<Revision>, String> {
        Ok(self.0.clone())
    }
    fn diff(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
        self.1.clone()
    }
}

#[test]
fn differences_of_a_revision_are_read_from_diff_json() {
    let revs = parse(EXAMPLE.as_bytes()).unwrap().history.unwrap();
    let diff = include_bytes!("../../../io/contract/examples/diff.json").to_vec();
    let src = Fixed(revs, Ok(Some(diff.clone())));
    let list = fetch::list(&src).unwrap();
    assert_eq!(
        list.iter().map(|r| r.number).collect::<Vec<_>>(),
        [3, 2],
        "newest first"
    );
    assert_eq!(list[1].status, RevStatus::Published);
    let r = fetch::with_diff(&src, list[0].clone()).unwrap();
    let n = |v: &Option<Vec<String>>| v.as_ref().unwrap().len();
    assert_eq!((n(&r.added), n(&r.changed), n(&r.removed)), (1, 1, 3));
    let told = state::changes_of(View::Changes, Some(&r));
    assert_eq!(
        told.all().iter().map(|l| l.class).collect::<Vec<_>>(),
        [0, 1, 2, 2, 2]
    );
    // no diff.json: the revision stays as it was; another format is refused
    let none = fetch::with_diff(&Fixed(vec![], Ok(None)), list[1].clone()).unwrap();
    assert_eq!(none, list[1]);
    let mut v: Value = serde_json::from_slice(&diff).unwrap();
    v["schema"] = json!("ddc-diff/2");
    assert!(fetch::with_diff(&Fixed(vec![], Ok(Some(bytes(&v)))), list[0].clone()).is_err());
    assert!(fetch::with_diff(&Fixed(vec![], Ok(Some(b"{}".to_vec()))), list[0].clone()).is_err());
}

#[test]
fn revisions_read_again_keep_the_differences_already_known() {
    let mut s = State::default();
    s.take(kept(&example()));
    let mut again = s.revisions.clone();
    for r in &mut again {
        (r.added, r.changed, r.removed) = (None, None, None);
    }
    s.take_revisions(again);
    assert_eq!(
        s.revisions[0].added.as_deref(),
        Some(&["door/d#2".to_string()][..])
    );
    assert_eq!(s.revision().unwrap().number, 3);
}

#[test]
fn a_page_opens_only_inside_the_erp_of_the_model() {
    let dir = tmp("link");
    let model = dir.join("m.ddc");
    let base = |url: &str| {
        std::fs::write(
            dir.join("link.json"),
            json!({"erp_url": url, "project_id": "p"}).to_string(),
        )
        .unwrap();
        store::linked_base(&model)
    };
    assert_eq!(
        base("https://erp.example/"),
        Some("https://erp.example".into())
    );
    assert_eq!(base("javascript:alert(1)"), None);
    assert_eq!(base("https://a@elsewhere.example"), None);
    assert_eq!(
        win::link_url(Some("https://erp.example"), "/works/w1"),
        Some("https://erp.example/works/w1".into())
    );
    for bad in ["//elsewhere.example", "/\\elsewhere", "works", "", "/a\nb"] {
        assert_eq!(
            win::link_url(Some("https://erp.example"), bad),
            None,
            "{bad:?}"
        );
    }
    assert_eq!(win::link_url(None, "/works/w1"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The differences come with the answer: the newest revision first, one line per element.
#[test]
fn the_changes_of_a_revision_are_listed_by_state() {
    let c = Catalog::new(Lang::En);
    let mut s = State::default();
    s.take(kept(&example()));
    assert_eq!(s.revision().unwrap().number, 3);
    let r = s.revision().unwrap().clone();
    let n = |v: &Option<Vec<String>>| v.as_ref().map_or(0, Vec::len);
    let want = [n(&r.added), n(&r.changed), n(&r.removed)];
    assert!(want[0] > 0);
    s.set_view(View::Changes);
    s.refresh(&c);
    assert_eq!(s.shown.counts, want);
    assert_eq!(s.lines().all()[0].keys, r.added.clone().unwrap()[..1]);
    // a revision told without differences is not one without changes
    let bare = doc::Revision {
        added: None,
        changed: None,
        removed: None,
        ..r
    };
    let a = s.kept.as_ref().unwrap().answer.clone();
    assert_eq!(
        state::lines(&a, View::Changes, Some(&bare), &c),
        Lines::Untold
    );
}

/// A long answer on a big model stays quick enough to draw: the work per frame is the visible
/// rows, and the list and the colours are made once.
#[test]
fn ten_thousand_lines_are_made_once() {
    let mut v = example();
    let one = v["works"][0].clone();
    let line = |i: usize| {
        let mut w = one.clone();
        w["id"] = json!(format!("w{i}"));
        w["element_keys"] = json!([format!("k{i}")]);
        w
    };
    v["works"] = (0..10_000).map(line).collect();
    let c = Catalog::new(Lang::En);
    let mut s = State::default();
    s.take(kept(&v));
    s.refresh(&c);
    let first = s.lines();
    assert_eq!((first.all().len(), s.shown.visible.len()), (10_000, 10_000));
    s.refresh(&c);
    assert!(
        Rc::ptr_eq(&first, &s.lines()),
        "not made again without a change"
    );
    s.on[1] = false;
    s.touch();
    s.refresh(&c);
    assert!(s.shown.visible.is_empty() && s.shown.counts[1] == 10_000);
}

/// Whether anybody connected since the last look.
#[cfg(feature = "link")]
fn knocked(l: &std::net::TcpListener) -> bool {
    std::iter::from_fn(|| l.accept().ok()).count() > 0
}

/// A bare listener stands for the ERP: it counts connections, also those that send nothing.
#[cfg(feature = "link")]
#[test]
fn nobody_is_contacted_before_the_person_agrees_to_the_address() {
    use crate::link::ask;
    use ddc_link::{store_id, ErpUrl, MemoryTokens, Secret, TokenStore};

    let project = "00000000-0000-4000-8000-000000000002";
    let dir = tmp("ask");
    let model = dir.join("House.ddc");
    let erp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    erp.set_nonblocking(true).unwrap();
    let base = format!("http://{}", erp.local_addr().unwrap());
    let link = json!({"erp_url": base, "project_id": project});
    std::fs::write(dir.join("link.json"), link.to_string()).unwrap();
    let keys = MemoryTokens::new();
    let id = store_id(&ErpUrl::parse(&base).unwrap(), project);
    keys.set(&id, &Secret::new("test")).unwrap();

    let (mut ed, _) = house();
    ed.save_project_as(&model).unwrap();
    let mut app = app_of(ed);
    app.prefs.erp_link = true;
    app.erp_exchange.keys = Some(Arc::new(keys));
    wait(&mut app);
    let idle = |app: &mut EditorApp, why: &str| {
        for _ in 0..20 {
            wait(app);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!knocked(&erp), "{why}");
    };
    let press = |app: &mut EditorApp| {
        let mut s = std::mem::take(&mut app.erp_exchange);
        assert!(can_ask(app, &s));
        ask_erp(app, &s, None);
        app.erp_exchange = std::mem::take(&mut s);
    };
    idle(&mut app, "a linked model is open");
    app.erp_exchange.open = true;
    let drawn = |ctx: &egui::Context| frame(&mut app, ctx);
    let _ = crate::layout_contract::probe("erp_answer", drawn);
    app.erp_exchange.open = false;
    idle(&mut app, "its window was drawn");
    press(&mut app);
    let shown = ask::asked(&app);
    assert_eq!(shown, Some(base.as_str()), "the address is shown");
    idle(&mut app, "the question is on screen");
    ask::answer(&mut app, false);
    idle(&mut app, "the person said no");

    // a question about another address than the one of the model now
    press(&mut app);
    app.erp_exchange.base = Some("http://127.0.0.1:9".into());
    ask::answer(&mut app, true);
    idle(&mut app, "the address changed under the question");
    app.erp_exchange.base = Some(base.clone());

    press(&mut app);
    ask::answer(&mut app, true);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !knocked(&erp) {
        assert!(std::time::Instant::now() < until, "a yes connects");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window on the example answer with a line picked under a refused file, or empty.
pub(crate) fn app_for_layout(lang: Lang, full: bool) -> EditorApp {
    let (ed, _) = house();
    let mut app = app_of(ed);
    app.sh.cat = Catalog::new(lang);
    app.erp_exchange.model = app.ed.project_id();
    app.erp_exchange.open = true;
    if full {
        app.erp_exchange.take(kept(&example()));
        app.erp_exchange.set_view(View::Works);
        app.erp_exchange.pick = Some(0);
        app.erp_exchange.refused = Some(("answer.json".into(), Refusal::Version("2".into())));
    }
    app
}
