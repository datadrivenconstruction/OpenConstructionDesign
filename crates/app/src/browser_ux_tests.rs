// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_model::AnnoView;

#[test]
fn a_plan_view_duplicates_into_one_undo_step_with_a_unique_name() {
    crate::set_ui_lang(ddc_ui::i18n::Lang::En);
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let line = ddc_model::AnnoShape::Line { pts: vec![(0.0, 0.0), (1.0, 0.0)], closed: false };
    ed.model.add_anno(AnnoView::Plan(level), &line, None, None).unwrap();
    let before = ed.undo_len();
    let a = duplicate_plan(&mut ed, level);
    assert!(a.is_some(), "the plan view duplicates");
    let a = a.unwrap();
    assert_eq!(ed.undo_len(), before + 1, "one undo step");
    assert_eq!(ed.model.annos(AnnoView::Drafting(a)).unwrap().len(), 1, "annotations are copied");
    let b = duplicate_plan(&mut ed, level).expect("a second copy");
    let (na, nb) = (ed.model.drafting(a).unwrap().name, ed.model.drafting(b).unwrap().name);
    assert_ne!(na, nb, "every copy gets its own name");
    ed.undo();
    assert!(ed.model.drafting(b).is_err() && ed.model.drafting(a).is_ok());
    assert!(duplicate_plan(&mut ed, level + 1000).is_none(), "no such level");
}

#[test]
fn the_plan_menu_offers_duplicate_and_properties_with_hints() {
    crate::set_ui_lang(ddc_ui::i18n::Lang::En);
    let rows = plan_menu_entries();
    let acts: Vec<PlanAct> = rows.iter().map(|r| r.0).collect();
    assert_eq!(acts, [PlanAct::Duplicate, PlanAct::Properties]);
    for (_, _, label, tip) in rows {
        for k in [label, tip] {
            let key = format!("ux_browser.{k}");
            let s = crate::tr(&key, &[]);
            assert!(!s.is_empty() && s != key, "{key} has a text");
        }
    }
}

#[test]
fn properties_request_reaches_the_shell_once() {
    let ctx = egui::Context::default();
    assert!(!crate::view_props::take_open(&ctx));
    crate::view_props::ask_open(&ctx);
    assert!(crate::view_props::take_open(&ctx));
    assert!(!crate::view_props::take_open(&ctx), "taken once");
}

#[test]
fn ux_browser_texts_exist_in_every_locale_and_are_translated() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/data/i18n");
    let read = |dir: &std::path::Path| -> std::collections::BTreeMap<String, String> {
        let t = std::fs::read_to_string(dir.join("ux_browser.json"));
        t.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    };
    let en = read(&root.join("en"));
    assert!(en.len() >= 5, "english source: {}", en.len());
    let mut bad = vec![];
    let mut n = 0;
    for e in std::fs::read_dir(&root).unwrap().flatten() {
        if !e.path().is_dir() {
            continue;
        }
        n += 1;
        let code = e.file_name().to_string_lossy().to_string();
        let tr = read(&e.path());
        for (k, v) in &en {
            match tr.get(k) {
                None => bad.push(format!("{code}: {k} missing")),
                Some(t) if t.trim().is_empty() => bad.push(format!("{code}: {k} empty")),
                Some(t) if !code.starts_with("en") && t == v => bad.push(format!("{code}: {k} is english")),
                Some(t) if t.contains("{name}") != v.contains("{name}") => bad.push(format!("{code}: {k} slot")),
                _ => {}
            }
        }
    }
    assert!(n >= 45, "{n} locale folders");
    assert!(bad.is_empty(), "{bad:?}");
}
