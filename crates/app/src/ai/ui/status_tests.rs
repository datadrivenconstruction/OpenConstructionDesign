// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The statuses: each one is given by exactly the state it is named after, and no two share a
//! word, a shape or (with the same meaning) a way to be told apart.

use super::status::*;
use ddc_ui::{Catalog, Density, Lang, Mode, Theme};
use std::collections::HashSet;

fn ids(i: &Inputs) -> Vec<Id> {
    derive(i).iter().map(Status::id).collect()
}

fn only(i: Inputs, id: Id) {
    assert_eq!(ids(&i), vec![id], "{i:?}");
}

#[test]
fn status_working_comes_from_a_running_turn() {
    only(Inputs { work: Some((12, None)), ..Inputs::default() }, Id::Working);
    let s = derive(&Inputs { work: Some((3, Some((2, 4)))), ..Inputs::default() });
    assert_eq!(s, vec![Status::Working { secs: 3, step: Some((2, 4)) }]);
}

#[test]
fn status_waiting_is_an_unanswered_question_while_no_turn_runs() {
    only(Inputs { asking: true, ..Inputs::default() }, Id::Waiting);
    // a running turn is Working, not Waiting
    let i = Inputs { asking: true, work: Some((1, None)), ..Inputs::default() };
    assert_eq!(ids(&i), vec![Id::Working]);
}

#[test]
fn status_draft_is_a_plan_that_waits_for_apply() {
    only(Inputs { draft: true, ..Inputs::default() }, Id::Draft);
}

#[test]
fn status_saved_and_unsaved_come_from_the_save_state() {
    only(Inputs { save: Save::Saved, ..Inputs::default() }, Id::Saved);
    only(Inputs { save: Save::Unsaved, ..Inputs::default() }, Id::Unsaved);
    assert!(ids(&Inputs::default()).is_empty(), "a new project says nothing");
}

#[test]
fn save_state_maps_to_exactly_one_save_status() {
    use crate::shell::status_bar::{save_of, SaveState};
    assert_eq!(save_of(&SaveState::Unsaved), Save::Unsaved);
    assert_eq!(save_of(&SaveState::Saved(None)), Save::Saved);
    assert_eq!(save_of(&SaveState::Saved(Some("12:00".into()))), Save::Saved);
    assert_eq!(save_of(&SaveState::Saving), Save::Quiet);
    assert_eq!(save_of(&SaveState::Fresh), Save::Quiet);
}

#[test]
fn status_background_is_a_running_task_with_its_percent() {
    let i = Inputs { task: Some(("task.title", Some(40))), ..Inputs::default() };
    assert_eq!(derive(&i), vec![Status::Background { title: "task.title", pct: Some(40) }]);
    let i = Inputs { task: Some(("task.title", None)), ..Inputs::default() };
    assert_eq!(ids(&i), vec![Id::Background]);
}

#[test]
fn status_problems_counts_model_faults() {
    only(Inputs { problems: 3, ..Inputs::default() }, Id::Problems);
    assert_eq!(derive(&Inputs { problems: 3, ..Inputs::default() }), vec![Status::Problems(3)]);
}

#[test]
fn status_key_rejected_hides_connected() {
    let i = Inputs { key_rejected: true, connected: Some(Where::Cloud), ..Inputs::default() };
    assert_eq!(ids(&i), vec![Id::KeyRejected]);
}

#[test]
fn status_connected_needs_a_ready_profile() {
    only(Inputs { connected: Some(Where::Local), ..Inputs::default() }, Id::Connected);
}

#[test]
fn status_limit_starts_at_its_threshold() {
    assert!(ids(&Inputs { limit_pct: Some(HEAVY_FROM_PCT - 1), ..Inputs::default() }).is_empty());
    only(Inputs { limit_pct: Some(HEAVY_FROM_PCT), ..Inputs::default() }, Id::Limit);
    only(Inputs { limit_pct: Some(130), ..Inputs::default() }, Id::Limit);
}

#[test]
fn status_offline_is_a_network_failure_with_a_resend_due() {
    only(Inputs { offline_secs: Some(0), ..Inputs::default() }, Id::Offline);
    assert_eq!(derive(&Inputs { offline_secs: Some(7), ..Inputs::default() }), vec![Status::Offline(7)]);
}

#[test]
fn status_ai_made_counts_values_the_assistant_set() {
    only(Inputs { ai_made: 5, ..Inputs::default() }, Id::AiMade);
}

#[test]
fn status_unverified_counts_ai_values_nobody_checked() {
    only(Inputs { unverified: 2, ..Inputs::default() }, Id::Unverified);
}

#[test]
fn status_erp_data_counts_gaps_of_a_linked_model() {
    only(Inputs { erp_gaps: 4, ..Inputs::default() }, Id::ErpData);
}

#[test]
fn every_status_is_reachable_and_all_14_are_distinct() {
    let full = Inputs {
        work: None,
        asking: true,
        draft: true,
        save: Save::Unsaved,
        task: Some(("t", None)),
        problems: 1,
        key_rejected: false,
        connected: Some(Where::Cloud),
        limit_pct: Some(90),
        offline_secs: Some(1),
        ai_made: 1,
        unverified: 1,
        erp_gaps: 1,
    };
    let mut seen: HashSet<Id> = ids(&full).into_iter().collect();
    seen.extend(ids(&Inputs { work: Some((1, None)), ..full.clone() }));
    seen.extend(ids(&Inputs { key_rejected: true, ..full.clone() }));
    seen.extend(ids(&Inputs { save: Save::Saved, ..full.clone() }));
    assert_eq!(seen.len(), 14, "{seen:?}");
    assert_eq!(ALL.iter().collect::<HashSet<_>>().len(), 14);
    for id in ALL {
        assert!(seen.contains(&id), "{id:?} is never given");
    }
}

#[test]
fn order_puts_the_stop_first_and_the_document_last() {
    let i = Inputs {
        key_rejected: true,
        offline_secs: Some(2),
        work: Some((1, None)),
        problems: 1,
        save: Save::Unsaved,
        ..Inputs::default()
    };
    let o = ids(&i);
    assert_eq!(o.first(), Some(&Id::KeyRejected));
    assert_eq!(o.last(), Some(&Id::Unsaved));
    assert_eq!(first_ai(&i).map(|s| s.id()), Some(Id::KeyRejected));
}

#[test]
fn headline_skips_rest_states_and_the_document() {
    let calm = Inputs {
        connected: Some(Where::Local),
        ai_made: 3,
        save: Save::Saved,
        ..Inputs::default()
    };
    assert_eq!(headline(&calm), None);
    assert_eq!(first_ai(&calm).map(|s| s.id()), Some(Id::AiMade));
    let i = Inputs { draft: true, ..calm };
    assert_eq!(headline(&i).map(|s| s.id()), Some(Id::Draft));
}

#[test]
fn shapes_and_words_are_unique() {
    let shapes: HashSet<_> = ALL.iter().map(|i| i.shape()).collect();
    assert_eq!(shapes.len(), 14);
    let cat = Catalog::new(Lang::En);
    let words: HashSet<String> = ALL
        .iter()
        .map(|i| {
            let s = match i {
                Id::Working => Status::Working { secs: 1, step: None },
                Id::Waiting => Status::Waiting,
                Id::Draft => Status::Draft,
                Id::Saved => Status::Saved,
                Id::Unsaved => Status::Unsaved,
                Id::Background => Status::Background { title: "ai.status.saved", pct: None },
                Id::Problems => Status::Problems(2),
                Id::KeyRejected => Status::KeyRejected,
                Id::Connected => Status::Connected(Where::Cloud),
                Id::Limit => Status::Limit(60),
                Id::Offline => Status::Offline(5),
                Id::AiMade => Status::AiMade(2),
                Id::Unverified => Status::Unverified(2),
                Id::ErpData => Status::ErpData(2),
            };
            assert_eq!(s.id(), *i);
            let w = word(&cat, &s);
            assert!(!w.contains("ai.status") || *i == Id::Background, "{w}");
            w.split(|c: char| c.is_ascii_digit()).collect::<String>()
        })
        .collect();
    assert_eq!(words.len(), 14, "{words:?}");
}

#[test]
fn words_carry_their_numbers_in_en_and_ru() {
    let en = Catalog::new(Lang::En);
    let ru = Catalog::new(Lang::Ru);
    assert_eq!(word(&en, &Status::Problems(1)), "1 problem");
    assert_eq!(word(&en, &Status::Problems(3)), "3 problems");
    assert_eq!(word(&ru, &Status::Problems(1)), "1 проблема");
    assert_eq!(word(&ru, &Status::Problems(3)), "3 проблемы");
    assert_eq!(word(&ru, &Status::Problems(5)), "5 проблем");
    assert_eq!(
        word(&en, &Status::Working { secs: 9, step: Some((2, 5)) }),
        "AI working \u{b7} step 2 of 5 \u{b7} 9 s"
    );
    assert_eq!(word(&en, &Status::Limit(61)), "Limit: 61% of the request");
}

#[test]
fn every_status_colour_exists_and_reads_on_both_surfaces() {
    for mode in [Mode::Light, Mode::Dark] {
        let th = Theme::new(mode, Density::Compact);
        for id in ALL {
            let c = th.c(id.token());
            assert_ne!(c, egui::Color32::from_rgb(255, 0, 255), "{id:?} {} in {mode:?}", id.token());
            for bg in ["bg.panel", "bg.app"] {
                let r = ddc_ui::theme::contrast(c, th.c(bg));
                assert!(r >= 4.5, "{id:?} {} on {bg} {mode:?}: {r:.2}", id.token());
            }
        }
    }
}

#[test]
fn state_is_never_told_by_colour_alone() {
    // two statuses may share a colour, never a shape and a word
    for a in ALL {
        for b in ALL {
            if a != b && a.token() == b.token() {
                assert_ne!(a.shape(), b.shape(), "{a:?} {b:?}");
                assert_ne!(a.word_key(), b.word_key());
            }
        }
    }
}

fn bundle(lang: &str) -> serde_json::Map<String, serde_json::Value> {
    let txt = match lang {
        "en" => include_str!("../../../../ui/data/i18n/en/ai_status.json"),
        "ru" => include_str!("../../../../ui/data/i18n/ru/ai_status.json"),
        "de" => include_str!("../../../../ui/data/i18n/de/ai_status.json"),
        "es" => include_str!("../../../../ui/data/i18n/es/ai_status.json"),
        "ar" => include_str!("../../../../ui/data/i18n/ar/ai_status.json"),
        _ => include_str!("../../../../ui/data/i18n/ja/ai_status.json"),
    };
    serde_json::from_str(txt).expect("ai_status.json")
}

#[test]
fn bundle_holds_every_key_in_all_five_languages() {
    let en = bundle("en");
    let mut need: Vec<&str> = vec![];
    for id in ALL {
        need.push(id.word_key());
        need.push(id.tip_key());
    }
    for k in [
        "ai.status.working_step",
        "ai.status.background_pct",
        "ai.status.sev.go",
        "ai.status.sev.attention",
        "ai.status.sev.stop",
        "ai.status.title_working_step",
        "ai.status.title_working",
        "ai.status.title_waiting",
        "ai.status.auth_hint",
        "ai.status.key_settings",
        "ai.status.undo_tip",
        "ai.status.undo_what",
        "plan.hint.describe",
        "plan.hint.describe.tip",
    ] {
        need.push(k);
    }
    for k in &need {
        assert!(en.contains_key(*k), "en lacks {k}");
    }
    let keys: HashSet<_> = en.keys().collect();
    for lang in ["ru", "de", "es", "ar", "ja"] {
        let b = bundle(lang);
        assert_eq!(b.keys().collect::<HashSet<_>>(), keys, "{lang}");
        for (k, v) in &b {
            match (&en[k], v) {
                (serde_json::Value::String(a), serde_json::Value::String(t)) => {
                    assert!(!t.trim().is_empty(), "{lang} {k}");
                    for ph in ["{secs}", "{k}", "{n}", "{pct}", "{name}", "{where}", "{what}", "{keys}"] {
                        assert_eq!(a.contains(ph), t.contains(ph), "{lang} {k} {ph}");
                    }
                }
                (serde_json::Value::Object(_), serde_json::Value::Object(f)) => {
                    assert!(f.contains_key("other"), "{lang} {k}");
                    assert!(f["other"].as_str().is_some_and(|s| s.contains('#')), "{lang} {k}");
                }
                _ => panic!("{lang} {k}: kind differs from en"),
            }
        }
    }
    let ar = bundle("ar");
    let f = ar["ai.status.problems"].as_object().unwrap();
    for c in ["zero", "one", "two", "few", "many", "other"] {
        assert!(f.contains_key(c), "ar problems lacks {c}");
    }
    let ru = bundle("ru");
    let f = ru["ai.status.problems"].as_object().unwrap();
    for c in ["one", "few", "many", "other"] {
        assert!(f.contains_key(c), "ru problems lacks {c}");
    }
}

#[test]
fn words_are_found_in_every_language() {
    for lang in [Lang::En, Lang::Ru, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
        let cat = Catalog::new(lang);
        for id in ALL {
            assert_ne!(cat.t(id.tip_key()), id.tip_key(), "{lang:?}");
        }
        assert_ne!(cat.plural("ai.status.problems", 2), "ai.status.problems", "{lang:?}");
        for k in ["ai.conn.local", "ai.conn.cloud"] {
            assert_ne!(cat.t(k), k, "{lang:?} {k}");
        }
    }
}

#[test]
fn tip_names_the_meaning_and_the_severity() {
    let cat = Catalog::new(Lang::En);
    let t = tip(&cat, &Status::Offline(3));
    assert!(t.contains("The network is gone"), "{t}");
    assert!(t.ends_with("Stopped"), "{t}");
}

#[test]
fn window_title_shows_the_progress_in_front_of_the_project() {
    let cat = Catalog::new(Lang::En);
    let base = "House.ddc - OCD".to_string();
    let idle = Inputs::default();
    assert_eq!(window_title(&cat, &idle, base.clone()), base);
    let w = Inputs { work: Some((5, Some((2, 4)))), save: Save::Unsaved, ..Inputs::default() };
    assert_eq!(window_title(&cat, &w, base.clone()), format!("AI \u{b7} step 2 of 4 \u{b7} {base}"));
    let w = Inputs { work: Some((5, None)), ..Inputs::default() };
    assert_eq!(window_title(&cat, &w, base.clone()), format!("AI working \u{b7} {base}"));
    let a = Inputs { asking: true, ..Inputs::default() };
    assert_eq!(window_title(&cat, &a, base.clone()), format!("AI waits for you \u{b7} {base}"));
    // a rest state or the document alone leaves the title as the project made it
    let c = Inputs { connected: Some(Where::Local), save: Save::Saved, ..Inputs::default() };
    assert_eq!(window_title(&cat, &c, base.clone()), base);
}

#[test]
fn model_counts_are_read_again_only_when_due() {
    assert!(model_due(None, (1, 1), 0.0));
    assert!(!model_due(Some((1, 1)), (1, 1), 100.0), "same model: no read");
    assert!(!model_due(Some((1, 1)), (1, 2), MODEL_EVERY_S - 0.1), "too soon");
    assert!(model_due(Some((1, 1)), (1, 2), MODEL_EVERY_S));
    assert!(!model_due(None, (u64::MAX, 0), 100.0), "inside a transaction never");
}

#[test]
fn raw_detail_is_kept_only_where_the_hint_does_not_say_it() {
    use super::logic::ErrKind as K;
    assert!(!shows_raw_detail(K::Auth));
    assert!(!shows_raw_detail(K::Network));
    assert!(!shows_raw_detail(K::RateLimit));
    assert!(shows_raw_detail(K::Model));
    assert!(shows_raw_detail(K::Server));
}

#[test]
fn panel_inputs_follow_the_session() {
    use super::{Facts, PanelUi};
    use crate::ai::AiError;
    let mut st = PanelUi::default();
    let none = from_panel(&st, &Facts::default(), 0.0, None);
    assert_eq!(none.work, None);
    assert!(!none.key_rejected && !none.asking && !none.draft);
    let busy = Facts { busy: true, ..Facts::default() };
    assert!(from_panel(&st, &busy, 0.0, None).work.is_some());
    st.error = Some(AiError::Provider("authentication failed".into()));
    let i = from_panel(&st, &Facts::default(), 0.0, Some(70));
    assert!(i.key_rejected);
    assert_eq!(i.limit_pct, Some(70));
    assert_eq!(i.offline_secs, None, "an auth error is not a network error");
}

#[test]
fn every_shape_is_drawn_and_used() {
    let ctx = ddc_ui::theme::headless_ctx();
    let shapes = [
        Shape::Arc,
        Shape::Diamond,
        Shape::Square,
        Shape::Check,
        Shape::Dot,
        Shape::Bars,
        Shape::Triangle,
        Shape::Octagon,
        Shape::Ring,
        Shape::HalfDisc,
        Shape::Cross,
        Shape::Spark,
        Shape::DiamondOutline,
        Shape::Plus,
    ];
    let mut count = 0;
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            for s in shapes {
                paint_shape(ui.painter(), egui::pos2(20.0, 20.0), 14.0, s, egui::Color32::WHITE);
                count += 1;
            }
        });
    });
    assert_eq!(count, shapes.len());
    let used: HashSet<_> = ALL.iter().map(|i| i.shape()).collect();
    assert!(shapes.iter().all(|s| used.contains(s)), "a drawn shape no status uses");
}

#[test]
fn undo_tip_names_the_count_and_the_key() {
    let ctx = egui::Context::default();
    let en = Catalog::new(Lang::En);
    let t = undo_tip(&ctx, &en, 3, "Takes the whole result back");
    assert!(t.starts_with("Undo: 3 changes \u{b7} "), "{t}");
    assert!(t.ends_with("\nTakes the whole result back"), "{t}");
    assert!(undo_tip(&ctx, &en, 1, "x").starts_with("Undo: 1 change \u{b7} "));
}

fn view_with(items: Vec<crate::ai::plan::PlanItem>) -> std::sync::Arc<crate::ai::plan::PlanView> {
    use crate::ai::plan::{CompiledPlan, PlanView};
    std::sync::Arc::new(PlanView {
        items,
        diff: vec![],
        secondary: 0,
        qty: vec![],
        issues: vec![],
        main_issues: vec![],
        preview: std::sync::Arc::new(crate::ai::preview::PreviewSet::default()),
        compiled: CompiledPlan { base_head: 0, steps: std::sync::Arc::new(vec![]) },
        stale: false,
        variants: vec![],
        variant: 0,
        truncated: false,
        scan: ddc_model::DiffScan::default(),
        flagged: 0,
        ack: 0,
        gated: crate::ai::validate::Target::Draft,
        allow_large: false,
        unreviewed: vec![],
        expires_in: None,
        deliver: None,
        self_check: None,
        origin: Default::default(),
    })
}

#[test]
fn an_empty_plan_is_no_draft() {
    use super::{Facts, PanelUi};
    use crate::ai::plan::{PlanItem, PlanOp, Targets};
    let st = PanelUi::default();
    let empty = Facts { plan: Some(view_with(vec![])), ..Facts::default() };
    assert!(!from_panel(&st, &empty, 0.0, None).draft, "nothing to apply");
    let item = PlanItem {
        id: 1,
        title: "Change".into(),
        why: "because".into(),
        op: PlanOp::Delete { target: Targets::Selection },
        checked: true,
        depends_on: vec![],
        actor: "person".into(),
        conflict: None,
        sets: Default::default(),
    };
    let full = Facts { plan: Some(view_with(vec![item])), ..Facts::default() };
    assert!(from_panel(&st, &full, 0.0, None).draft, "a plan with an item waits for Apply");
}

#[test]
fn counts_of_one_model_are_not_shown_for_another_file() {
    use crate::editor::Editor;
    let (a, b) = (Editor::new_in_memory().unwrap(), Editor::new_in_memory().unwrap());
    assert_ne!(a.model.origin(), b.model.origin(), "two files are two origins");
    forget_counts();
    counts_in(&a, false, 0.0, false);
    assert_eq!(cached_origin(), Some(a.model.origin()));
    counts_in(&b, false, 0.5, false);
    assert_eq!(cached_origin(), Some(b.model.origin()), "the other file is read at once, not after 3 s");
}

#[test]
fn counts_are_not_read_from_the_stand_in_of_an_apply() {
    use crate::editor::Editor;
    let (a, away) = (Editor::new_in_memory().unwrap(), Editor::new_in_memory().unwrap());
    forget_counts();
    counts_in(&a, false, 0.0, false);
    counts_in(&away, false, 10.0, true);
    assert_eq!(cached_origin(), Some(a.model.origin()), "the stand-in is not counted");
    forget_counts();
    counts_in(&away, false, 0.0, true);
    assert_eq!(cached_origin(), None, "nothing cached from it either");
}

#[test]
fn a_big_model_is_checked_rarely_while_it_changes_every_frame() {
    assert_eq!(model_wait(0), MODEL_EVERY_S);
    assert!(model_wait(10_000) > model_wait(100));
    // one minute of edits at 60 frames a second on 10 000 rows: reads the check really ran
    let wait = model_wait(10_000);
    let (mut reads, mut last, mut key) = (0, None, 0u64);
    let mut at = 0.0;
    for frame in 0..3600 {
        let now = frame as f64 / 60.0;
        key += 1;
        if model_due_after(last, (1, key), now - at, wait) {
            reads += 1;
            last = Some((1, key));
            at = now;
        }
    }
    assert!(reads <= 4, "{reads} reads of the check in a minute");
}
