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
    load(&mut st, &mut m, &file("client.ids", IDS));
    assert_eq!(st.refused, None);
    assert_eq!(st.source(&m).as_deref(), Some("client.ids"));
    let Some(Ok(rep)) = &st.report else { panic!("no report") };
    let s = &rep.specs[0];
    assert_eq!((s.applicable.len(), s.fails.len()), (1, 1));
    assert_eq!(s.fails[0].reasons[0].code, "missing");
}

#[test]
fn a_broken_file_is_refused_and_nothing_is_kept() {
    let mut m = wall_model();
    let mut st = IdsState::default();
    load(&mut st, &mut m, &file("broken.ids", "<ids><specifications/></ids>"));
    assert!(st.refused.is_some());
    assert_eq!(st.source(&m), None);
}

#[test]
fn every_state_renders_in_every_language() {
    let mut m = wall_model();
    let mut full = IdsState::default();
    load(&mut full, &mut m, &file("client.ids", IDS));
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
    load(&mut st, &mut m, &file("client.ids", IDS));
    let Some(Ok(rep)) = &st.report else { panic!("no report") };
    let s = &rep.specs[0];
    assert!(!s.ok());
    assert!(visible(s, Filter::All, ""));
    assert!(visible(s, Filter::Failing, "FIRE"));
    assert!(!visible(s, Filter::Passing, ""));
    assert!(!visible(s, Filter::All, "door"));
}
