// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A draft blocked by a family the model lacks: one line in the person's language and the ways out.
use super::*;

fn missing_family_plan(ed: &Editor, near: bool) -> Arc<PlanView> {
    let Some(mut p) = Arc::try_unwrap(plan(ed, 2, false, false)).ok() else { unreachable!() };
    let c = if near { "no family Sliding door 2; closest in the library: Single door" } else { "no family Sliding door 2" };
    for it in &mut p.items {
        it.conflict = Some(c.to_string());
    }
    let size = crate::ai::validate::PlanSize::of(&p.diff);
    p.issues = crate::ai::validate::plan_issues(&p.items, size, Target::Draft, false);
    Arc::new(p)
}

/// `drawn` carries `what`: as it is, or in right-to-left text as the drawing pass shapes it
/// (letters joined, runs in visual order, wrapped lines), every word of it present.
fn says(drawn: &str, what: &str, rtl: bool) -> bool {
    if drawn.contains(what) {
        return true;
    }
    if !rtl {
        return false;
    }
    // letters and digits only: a wrap moves bidi marks and neutrals like « » . to other run ends
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
    };
    let mut have = words(drawn);
    words(&ddc_ui::rtl::display_for(what, true)).iter().all(|w| match have.iter().position(|h| h == w) {
        Some(i) => {
            have.swap_remove(i);
            true
        }
        None => false,
    })
}

fn missing_family_is_said_once_with_its_ways_out(lang: ddc_ui::Lang) {
    let ed = Editor::new_in_memory().unwrap();
    let cat = ddc_ui::Catalog::new(lang);
    let p = missing_family_plan(&ed, true);
    assert!(!p.issues.is_empty(), "the conflict blocks");
    let what = logic::issue_text(&cat, &p.issues[0]);
    let f = facts(p, true, false);
    let mut st = base(false);
    let o = render(&ed, &mut st, &f, lang, ddc_ui::Mode::Light);
    let tag = format!("{lang:?}");
    check(&tag, &o);
    let n = o.texts.iter().filter(|(t, _, _)| says(t, &what, lang.is_rtl())).count();
    let near: Vec<&String> = o.texts.iter().map(|(t, _, _)| t).filter(|t| t.contains("Sliding") || t.contains("door")).collect();
    assert_eq!(n, 1, "{tag}: {what:?} said {n} times; drawn near it: {near:?}");
    assert!(what.contains("Sliding door 2") && what.contains("Single door"), "{tag}: {what}");
    if lang != ddc_ui::Lang::En {
        assert!(!o.texts.iter().any(|(t, _, _)| t.contains("no family") || t.contains("closest in the library")), "{tag}: English leaks");
    }
    // the label carries the name in a bidi isolate; the button draws it through display() (the bench sets no UI language), so it reads in order and shows no mark
    let use_it = cat.tf_iso("ai.issue.no_family.use", &[("name", "Single door")]);
    let drawn = ddc_ui::rtl::display(&use_it).into_owned();
    assert!(drawn.contains("Single door") && !drawn.contains(['\u{2066}', '\u{2068}', '\u{2069}']), "{tag}: {drawn:?}");
    assert!(o.texts.iter().any(|(t, _, _)| *t == drawn), "{tag}: {drawn:?} is not on the button");
    for label in [use_it, cat.t("ai.issue.no_family.find"), cat.t("ai.issue.no_family.make")] {
        assert!(o.buttons.iter().any(|b| b.label == label && b.enabled), "{tag}: {label:?} missing or disabled");
    }
    let apply = cat.plural("ai.items.apply", 2);
    if let Some(b) = o.buttons.iter().find(|b| b.label == apply) {
        assert!(!b.enabled, "{tag}: Apply stays off while blocked");
    }
}

#[test]
fn missing_family_is_said_once_with_its_ways_out_in_four_languages() {
    for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Es, ddc_ui::Lang::Ar] {
        missing_family_is_said_once_with_its_ways_out(lang);
    }
}

#[test]
fn missing_family_without_a_near_one_offers_find_and_make() {
    let ed = Editor::new_in_memory().unwrap();
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let f = facts(missing_family_plan(&ed, false), true, false);
    let mut st = base(false);
    let o = render(&ed, &mut st, &f, ddc_ui::Lang::En, ddc_ui::Mode::Dark);
    for label in [cat.t("ai.issue.no_family.find"), cat.t("ai.issue.no_family.make")] {
        assert!(o.buttons.iter().any(|b| b.label == label && b.enabled), "{label:?}");
    }
}

#[test]
fn a_run_left_open_is_read_on_the_card_with_the_notes_closed() {
    let ed = Editor::new_in_memory().unwrap();
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    let warn = |text_key, args: &[&str]| PlanIssue {
        level: IssueLevel::Warn,
        item: None,
        el: None,
        text_key,
        args: args.iter().map(|a| a.to_string()).collect(),
        names: vec![],
    };
    let mut p = owned(plan(&ed, 1, false, false));
    p.issues = vec![warn("ai.issue.torn_blocked", &["12", "L1", "Diffuser #7"]), warn("ai.issue.integrity", &[])];
    let open = logic::issue_text(&cat, &p.issues[0]);
    let note = logic::issue_text(&cat, &p.issues[1]);
    let f = facts(Arc::new(p), true, false);
    let mut st = base(false);
    let o = render(&ed, &mut st, &f, ddc_ui::Lang::En, ddc_ui::Mode::Light);
    let shown = |what: &str| o.texts.iter().any(|(t, _, _)| says(t, what, false));
    assert!(shown(&open), "{open:?} is folded away: {:?}", o.texts);
    assert!(!shown(&note), "an ordinary warning stays behind the notes line: {note:?}");
}
