// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Apply and Reject on the draft badge of the canvas, so a closed panel never leaves a draft
//! without a way out. Both run the same commands as the card, the palette and the keys.
use crate::off_why::Why as _;
use super::kit::Button;
use super::{plan_card, with, Facts};
use crate::ai::plan::PlanView;
use crate::editor::Editor;
use crate::shell::EditorApp;
use ddc_ui::i18n::Catalog;
use ddc_ui::Theme;
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Apply,
    Reject,
}

/// One badge button as drawn: label, hover hint, keys, and the reason while it is off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Btn {
    pub pick: Pick,
    pub label: String,
    pub hint: String,
    pub keys: String,
    pub off: Option<String>,
}

/// `apply_off` is the catalog key of why Apply is off (`plan_card::apply_why`).
pub fn buttons(cat: &Catalog, apply_off: Option<&str>) -> [Btn; 2] {
    [
        Btn {
            pick: Pick::Apply,
            label: cat.t("ai.draft_badge.apply"),
            hint: cat.t("ai.draft_badge.apply_tip"),
            keys: String::new(),
            off: apply_off.map(|k| cat.t(k)),
        },
        Btn {
            pick: Pick::Reject,
            label: cat.t("ai.draft_badge.reject"),
            hint: cat.t("ai.draft_badge.reject_tip"),
            keys: ddc_ui::commands::os_keys("Ctrl+Z"),
            off: None,
        },
    ]
}

/// The command a pick runs: the one the card's buttons and the palette run.
pub const fn command(p: Pick) -> &'static str {
    match p {
        Pick::Apply => "ai.apply",
        Pick::Reject => "ai.reject",
    }
}

/// The button row under the chip; the pick of this frame.
pub fn row(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, apply_off: Option<&str>) -> Option<Pick> {
    let mut pick = None;
    super::kit::row(ui, |ui| {
        for b in buttons(cat, apply_off) {
            let tip = match &b.off {
                Some(why) => format!("{why}\n{}", b.hint),
                None => b.hint.clone(),
            };
            let btn = match b.pick {
                Pick::Apply => Button::primary(&b.label),
                Pick::Reject => Button::secondary(&b.label),
            };
            if btn.small().enabled(b.off.is_none()).tooltip(&tip, &b.keys).show(ui, th).why_text(&tip).clicked() {
                pick = Some(b.pick);
            }
        }
    });
    pick
}

/// Why Apply is off for the waiting draft: the same rule as the card's Apply.
pub(super) fn apply_off(ed: &Editor, f: &Facts, plan: &PlanView) -> Option<&'static str> {
    let stale = f.stale || ed.model.plan_stale(plan.compiled.base_head);
    let (choosing, cut) = with(|st| (st.values.choosing(f.busy), st.cut_holds()));
    plan_card::apply_why(f, plan, stale, choosing, cut).map(|(k, _)| k)
}

thread_local! {
    static PICKED: Cell<Option<Pick>> = const { Cell::new(None) };
}

/// The overlay reads the app only; the pick runs after it.
pub(super) fn note(p: Option<Pick>) {
    if p.is_some() {
        PICKED.with(|c| c.set(p));
    }
}

/// After the overlay, with the app writable.
pub fn run_picked(app: &mut EditorApp) {
    if let Some(p) = PICKED.with(Cell::take) {
        app.run(command(p));
    }
}

/// A draft on the canvas is not a step: Undo rejects it and the last real step stays.
pub fn undo_rejects() -> bool {
    crate::ai::preview::is_shown() && !crate::ai::preview::compare_shown() && Facts::read().plan.is_some_and(|p| !p.items.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{buttons, command, row, Pick};
    use crate::ai::preview::{self, PreviewMesh, PreviewSet};
    use crate::editor::{Editor, OpFn};
    use ddc_model::RowKind;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(60);

    /// An app with one real undo step, and a chat session whose waiting draft adds a wall.
    fn drafted() -> EditorApp {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.ed.run_op(OpFn(Arc::new(|m: &mut Model| m.add_level("kept", 30.0).map(|_| ())))).unwrap();
        use ddc_ai::fake::Script;
        let wall = serde_json::json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]});
        let provider = ddc_ai::fake::ScriptedProvider::new(vec![
            vec![Script::Tool { name: "create_elements".into(), args: wall }],
            vec![Script::Text("done".into())],
        ]);
        let cfg = crate::ai::SessionCfg {
            provider,
            profile: ddc_ai::fake::profile(),
            limits: ddc_ai::Limits::default(),
            session: format!("draft-badge-{:?}", std::thread::current().id()),
            allow_snapshots: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            extra_generators: vec![],
            extra_rules: vec![],
            keep_text: false,
            confirm_ttl: crate::ai::session::CONFIRM_TTL,
            target: ddc_ai::catalog::Target::Main,
            auto_replan: false,
        };
        let view = crate::ai::ViewCtx {
            view: "plan".to_string(),
            level: a.ed.level,
            units: a.ed.tool.units,
            ..Default::default()
        };
        let mut s = crate::ai::UiSession::start(&a.ed, cfg, view.clone()).unwrap();
        assert!(s.wait_idle(&mut a.ed, WAIT));
        s.send_turn(&a.ed, "a wall".to_string(), view, Mode::Propose).unwrap();
        assert!(s.wait_idle(&mut a.ed, WAIT));
        assert!(s.plan().is_some_and(|p| !p.items.is_empty()), "a draft waits");
        with_session(|x| *x = Some(s));
        a
    }

    /// The draft's shell on the canvas, as the panel publishes it each frame.
    fn show_preview(level: i64) {
        let shell = PreviewMesh {
            kind: RowKind::Created,
            level,
            positions: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 0.2, 3.0]],
            triangles: vec![[0, 1, 2]],
        };
        let set = PreviewSet { meshes: vec![shell], ..Default::default() };
        preview::publish(Some(Arc::new(set)), false);
    }

    fn head(a: &EditorApp) -> (u64, i64) {
        (a.ed.model.change_head(), a.ed.model.op_top().unwrap())
    }

    #[test]
    fn undo_with_a_draft_on_the_canvas_rejects_the_draft_and_keeps_the_last_step() {
        let mut a = drafted();
        show_preview(a.ed.level);
        let before = head(&a);
        assert!(a.run("edit.undo"));
        let after = head(&a);
        let draft = with_session(|x| x.as_ref().and_then(|s| s.plan().map(|p| p.items.len())));
        preview::publish(None, false);
        // the draft is gone, so the next Undo is a plain one again
        let undone = a.run("edit.undo") && head(&a) != before;
        drop(with_session(|x| x.take()));
        assert_eq!(after, before, "Ctrl+Z on a shown draft never undoes the step before it");
        assert_eq!(draft, None, "Ctrl+Z on a shown draft rejects it");
        assert!(undone, "with no draft left, Ctrl+Z undoes the last step");
    }

    #[test]
    fn undo_without_a_shown_preview_is_a_plain_undo() {
        let mut a = drafted();
        preview::publish(None, false);
        let before = head(&a);
        assert!(a.run("edit.undo"));
        let after = head(&a);
        let draft = with_session(|x| x.as_ref().and_then(|s| s.plan().map(|p| p.items.len())));
        drop(with_session(|x| x.take()));
        assert_ne!(after, before, "no draft on the canvas: Undo takes the last step back");
        assert!(draft.is_some_and(|n| n > 0), "the hidden draft still waits");
    }

    #[test]
    fn badge_offers_apply_and_reject_with_hints_in_en_de_es_ar() {
        let en = buttons(&ddc_ui::Catalog::new(ddc_ui::Lang::En), None);
        let mut bad = vec![];
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Es, ddc_ui::Lang::Ar] {
            let cat = ddc_ui::Catalog::new(lang);
            let bs = buttons(&cat, None);
            if bs.iter().map(|b| b.pick).collect::<Vec<_>>() != [Pick::Apply, Pick::Reject] {
                bad.push(format!("{lang:?}: Apply then Reject"));
            }
            for (b, e) in bs.iter().zip(&en) {
                if b.off.is_some() {
                    bad.push(format!("{lang:?} {:?}: off with nothing in the way", b.pick));
                }
                if b.label.is_empty() || b.label.starts_with("ai.draft_badge.") {
                    bad.push(format!("{lang:?} {:?}: label {}", b.pick, b.label));
                }
                if b.hint.len() < 12 || b.hint.starts_with("ai.draft_badge.") {
                    bad.push(format!("{lang:?} {:?}: hint {}", b.pick, b.hint));
                }
                if lang != ddc_ui::Lang::En && (b.label == e.label || b.hint == e.hint) {
                    bad.push(format!("{lang:?} {:?}: English text", b.pick));
                }
            }
            if !bs[1].keys.contains('Z') {
                bad.push(format!("{lang:?}: Reject names its key, {}", bs[1].keys));
            }
            // a stale draft: Apply is off and says why, Reject stays
            let off = buttons(&cat, Some("ai.plan.stale"));
            if off[0].off.as_deref().is_none_or(|w| w.is_empty() || w == "ai.plan.stale") || off[1].off.is_some() {
                bad.push(format!("{lang:?}: disabled reason {:?} / {:?}", off[0].off, off[1].off));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
        assert_eq!(command(Pick::Apply), "ai.apply");
        assert_eq!(command(Pick::Reject), "ai.reject");
    }

    #[test]
    fn badge_row_draws_both_buttons_enabled_and_a_click_picks() {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let mut frame = |events: Vec<egui::Event>| {
            let _ = kit::probe::take();
            let mut pick = None;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 300.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| pick = row(ui, &th, &cat, None));
            });
            (pick, kit::probe::take())
        };
        let (_, seen) = frame(vec![]);
        let (_, seen) = if seen.is_empty() { frame(vec![]) } else { (None, seen) };
        let en = buttons(&cat, None);
        let labels: Vec<_> = seen.iter().map(|s| (s.label.clone(), s.enabled)).collect();
        assert_eq!(labels, vec![(en[0].label.clone(), true), (en[1].label.clone(), true)]);
        let r = &seen[1];
        let at = egui::pos2(r.right - 6.0, (r.top + r.bottom) / 2.0);
        let btn = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(vec![egui::Event::PointerMoved(at)]);
        let _ = frame(vec![btn(true)]);
        let (pick, _) = frame(vec![btn(false)]);
        assert_eq!(pick, Some(Pick::Reject));
    }
}
