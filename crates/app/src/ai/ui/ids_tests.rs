// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use ddc_ui::Lang;

const IDS: &str = r#"<ids xmlns="http://standards.buildingsmart.org/IDS"><info><title>T</title></info><specifications>
<specification name="Walls need a fire rating"><applicability minOccurs="1"><entity><name><simpleValue>IFCWALL</simpleValue></name></entity></applicability>
<requirements><property><propertySet><simpleValue>Pset_WallCommon</simpleValue></propertySet><baseName><simpleValue>FireRating</simpleValue></baseName></property></requirements>
</specification></specifications></ids>"#;

fn wall_model() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("w", &[ddc_model::LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let s = ddc_model::WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
    m.add_wall(&s).unwrap();
    m
}

fn file(name: &str, text: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ddc_ids_ui_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn render(st: &mut IdsState, source: Option<&str>, lang: Lang) -> Vec<Action> {
    let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
    let cat = Catalog::new(lang);
    let ctx = ddc_ui::theme::headless_ctx();
    let mut acts = vec![];
    for _ in 0..2 {
        acts.clear();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            th.apply(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut hot = None;
                view(ui, st, source, (&th, &cat), &mut acts, &mut hot);
            });
        });
    }
    acts
}

#[test]
fn loading_keeps_the_ids_and_reports_the_failing_wall() {
    let mut m = wall_model();
    let mut st = IdsState::default();
    assert!(load(&mut st, &m, &file("client.ids", IDS)));
    st.check(&mut m);
    assert_eq!(st.refused, None);
    assert_eq!(st.source(&m).as_deref(), Some("client.ids"));
    let Some(Ok(rep)) = &st.report else { panic!("no report") };
    let s = &rep.specs[0];
    assert_eq!((s.applicable.len(), s.fails.len()), (1, 1));
    assert_eq!(s.fails[0].reasons[0].code, "missing");
}

#[test]
fn a_broken_file_is_refused_and_nothing_is_kept() {
    let m = wall_model();
    let mut st = IdsState::default();
    load(&mut st, &m, &file("broken.ids", "<ids><specifications/></ids>"));
    assert!(st.refused.is_some());
    assert_eq!(st.source(&m), None);
}

#[test]
fn every_state_renders_in_every_language() {
    let mut m = wall_model();
    let mut full = IdsState::default();
    assert!(load(&mut full, &m, &file("client.ids", IDS)));
    full.check(&mut m);
    full.open = vec![0];
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let acts = render(&mut IdsState::default(), None, lang);
        assert!(acts.is_empty());
        let mut refused = IdsState { refused: Some("line 3: bad".into()), ..Default::default() };
        render(&mut refused, None, lang);
        let mut failed = IdsState { report: Some(Err("x".into())), ..Default::default() };
        render(&mut failed, Some("a.ids"), lang);
        render(&mut full, Some("client.ids"), lang);
    }
}

#[test]
fn reasons_read_in_the_language_with_the_facet_kept() {
    let r = Reason { code: "wrong", facet: "Pset_WallCommon.FireRating = EI30".into(), found: vec!["EI60".into()] };
    for lang in [Lang::En, Lang::De, Lang::Ja] {
        let t = reason_line(&Catalog::new(lang), &r);
        assert!(t.contains("Pset_WallCommon.FireRating = EI30") && t.contains("EI60"), "{t}");
        assert!(!t.contains("ids.why"), "{t}");
    }
}

#[test]
fn the_filter_and_the_search_pick_specifications() {
    let mut m = wall_model();
    let mut st = IdsState::default();
    assert!(load(&mut st, &m, &file("client.ids", IDS)));
    st.check(&mut m);
    let Some(Ok(rep)) = &st.report else { panic!("no report") };
    let s = &rep.specs[0];
    assert!(!s.ok());
    assert!(visible(s, Filter::All, ""));
    assert!(visible(s, Filter::Failing, "FIRE"));
    assert!(!visible(s, Filter::Passing, ""));
    assert!(!visible(s, Filter::All, "door"));
}

/// An IDS that asks for a quantity of walls no wall reaches.
const QUANTITY: &str = r#"<ids><specifications><specification name="Long walls"><applicability minOccurs="0" maxOccurs="unbounded">
<entity><name><simpleValue>IFCWALL</simpleValue></name></entity></applicability>
<requirements><property><propertySet><simpleValue>Qto_WallBaseQuantities</simpleValue></propertySet><baseName><simpleValue>Length</simpleValue></baseName>
<value><restriction><minInclusive value="50"/></restriction></value></property></requirements></specification></specifications></ids>"#;

fn app_with_a_wall() -> EditorApp {
    let mut a = crate::layout_contract::app_in(Lang::En);
    a.ed.commit_walls(vec![(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0))]);
    ids::store(&a.ed.model, "long.ids", QUANTITY).unwrap();
    a
}

fn held() -> Arc<std::sync::atomic::AtomicBool> {
    let go = Arc::new(std::sync::atomic::AtomicBool::new(false));
    crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
    go
}

fn until_done(a: &mut EditorApp, st: &mut IdsState) {
    let t = std::time::Instant::now();
    while a.export_job.is_some() {
        assert!(t.elapsed().as_secs() < 60, "the check never ended");
        crate::export_job::pump(a);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    st.update(&a.ed);
}

fn found(st: &IdsState) -> f64 {
    let Some(Ok(rep)) = &st.report else { panic!("no report: {:?}", st.report) };
    rep.specs[0].fails[0].reasons[0].found[0].parse().unwrap()
}

#[test]
fn a_check_runs_off_the_frame_and_a_second_one_makes_no_export() {
    let mut a = app_with_a_wall();
    let mut st = IdsState::default();
    let go = held();
    start(&mut st, &mut a);
    assert!(st.running() && st.report.is_none(), "the worker is held: nothing was checked here");
    let card = crate::shell::tasks_ui::current(&a).expect("a card");
    assert!(card.title == TITLE && card.cancellable);
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    until_done(&mut a, &mut st);
    assert!(!st.running() && !st.stale);
    assert!((found(&st) - 6.0).abs() < 1e-6);
    assert_eq!(st.kept.exports(), 1);

    start(&mut st, &mut a);
    until_done(&mut a, &mut st);
    assert!((found(&st) - 6.0).abs() < 1e-6);
    assert_eq!(st.kept.exports(), 1, "nothing was changed");

    a.ed.commit_walls(vec![(ddc_geom::v2(0.0, 9.0), ddc_geom::v2(4.0, 9.0))]);
    st.update(&a.ed);
    assert!(st.stale, "a wall came after the check");
    start(&mut st, &mut a);
    until_done(&mut a, &mut st);
    assert_eq!((st.stale, st.kept.exports()), (false, 2));
    let Some(Ok(rep)) = &st.report else { panic!("no report") };
    assert_eq!(rep.specs[0].fails.len(), 2);
}

#[test]
fn a_change_during_the_check_marks_its_result_out_of_date() {
    let mut a = app_with_a_wall();
    let mut st = IdsState::default();
    let go = held();
    start(&mut st, &mut a);
    a.ed.commit_walls(vec![(ddc_geom::v2(0.0, 9.0), ddc_geom::v2(4.0, 9.0))]);
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    until_done(&mut a, &mut st);
    assert!(matches!(st.report, Some(Ok(_))) && st.stale);
}

#[test]
fn a_cancelled_check_keeps_the_earlier_result() {
    let mut a = app_with_a_wall();
    let mut st = IdsState::default();
    start(&mut st, &mut a);
    until_done(&mut a, &mut st);
    let before = st.report.clone();
    a.ed.commit_walls(vec![(ddc_geom::v2(0.0, 9.0), ddc_geom::v2(4.0, 9.0))]);
    let go = held();
    start(&mut st, &mut a);
    crate::shell::tasks_ui::cancel(&mut a);
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    until_done(&mut a, &mut st);
    assert!(!st.running() && st.stale);
    assert_eq!(st.report, before);
}

/// Another IDS while a check runs: that check is stopped and the new IDS is checked after it.
#[test]
fn an_ids_loaded_during_a_check_is_checked_after_it() {
    let mut a = app_with_a_wall();
    let mut st = IdsState::default();
    let go = held();
    start(&mut st, &mut a);
    assert!(load(&mut st, &a.ed.model, &file("client.ids", IDS)));
    start(&mut st, &mut a);
    assert!(st.due && !st.running() && st.report.is_none());
    let asked = |st: &mut IdsState| render(st, Some("client.ids"), Lang::En).iter().any(|x| matches!(x, Action::Ids(Do::Check)));
    assert!(asked(&mut st), "the tab asks again each frame");
    start(&mut st, &mut a);
    assert!(st.due, "the first check has not ended");
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    until_done(&mut a, &mut st);
    assert!(st.report.is_none(), "the result of the earlier IDS is not shown");
    start(&mut st, &mut a);
    assert!(st.running() && !st.due);
    until_done(&mut a, &mut st);
    let Some(Ok(rep)) = &st.report else { panic!("no report") };
    assert_eq!(rep.specs[0].name, "Walls need a fire rating");
    assert!(!asked(&mut st));
}

#[test]
fn another_project_lets_the_elements_go() {
    let mut a = app_with_a_wall();
    let mut st = IdsState::default();
    st.follow(1);
    start(&mut st, &mut a);
    until_done(&mut a, &mut st);
    let elements = Arc::downgrade(&st.inbox);
    st.follow(1);
    assert!(st.has_report() && !st.kept.is_empty());
    st.follow(2);
    assert!(!st.has_report() && st.kept.is_empty() && elements.upgrade().is_none());
}

#[test]
fn a_step_the_page_waits_for_is_named_in_the_tab() {
    let mut st = IdsState::default();
    let hold = st.inbox.clone();
    *st.stage.lock().unwrap() = Some((STAGES[1], true));
    let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
    let cat = Catalog::new(Lang::En);
    let shown = |st: &mut IdsState| {
        let ctx = ddc_ui::theme::headless_ctx();
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| view(ui, st, Some("a.ids"), (&th, &cat), &mut vec![], &mut None));
        });
        fn text(s: &egui::Shape, o: &mut String) {
            match s {
                egui::Shape::Text(t) => o.push_str(t.galley.text()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| text(s, o)),
                _ => {}
            }
        }
        let mut o = String::new();
        out.shapes.iter().for_each(|s| text(&s.shape, &mut o));
        o
    };
    let wait = cat.t("ids.page_waits");
    assert!(shown(&mut st).contains(&cat.t(STAGES[1])) && shown(&mut st).contains(&wait));
    drop(hold);
    assert!(!shown(&mut st).contains(&wait), "no check runs");
}
