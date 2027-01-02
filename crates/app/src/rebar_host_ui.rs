// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Other host" for bar sets: the command or the button of the set's panel arms a bar, the user
//! picks the new host in plan or 3D as usual and moves or copies the sets to it (one undo step).

use crate::off_why::Why as _;
use std::cell::RefCell;
use std::sync::Arc;

use ddc_model::{Error, Model};
use ddc_ui::widgets::Button;

use crate::edit3d::pick::Cat;
use crate::editor::{OpFn, Sel};
use crate::scene_ids::EXT_REBAR;
use crate::shell::EditorApp;
use crate::status::Severity;
use crate::{rebar_ui, tr};

/// Sets looked at for the reason shown on the bar; the action itself checks every set.
const SHOWN: usize = 64;

/// Why the two actions cannot run (None: they can).
#[derive(Clone, Debug, Default, PartialEq)]
struct Blocks {
    to_move: Option<String>,
    to_copy: Option<String>,
}

#[derive(Default)]
struct Pick {
    /// Sets with the host they stood on when the bar was armed.
    sets: Vec<(i64, String, i64)>,
    /// What `blocks` was worked out for: model revision, language, picked hosts.
    seen: Option<(u64, ddc_ui::Lang, Vec<(String, i64)>)>,
    blocks: Blocks,
}

thread_local! {
    static PICK: RefCell<Option<Pick>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Out {
    Wait,
    Move,
    Copy,
    Cancel,
}

/// Bar sets selected in the views on screen.
pub(crate) fn selected(app: &EditorApp) -> Vec<i64> {
    let plan = app.ed.selection.iter().filter_map(|s| match *s {
        Sel::Ext(EXT_REBAR, id) => Some(id),
        _ => None,
    });
    let in3d = crate::view_cmds::sel_3d(app)
        .iter()
        .filter(|t| t.cat == Cat::Ext(EXT_REBAR))
        .map(|t| t.id);
    let mut out: Vec<i64> = vec![];
    for id in plan.chain(in3d) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Starts the pick of a new host for the sets.
pub fn arm(m: &Model, sets: &[i64]) {
    rebar_ui::cancel_pick();
    crate::comp_host_ui::cancel();
    let sets = sets
        .iter()
        .filter_map(|&id| {
            m.rebar_set(id)
                .ok()
                .flatten()
                .map(|s| (id, s.host_kind, s.host))
        })
        .collect();
    PICK.with(|p| {
        *p.borrow_mut() = Some(Pick {
            sets,
            ..Pick::default()
        })
    });
}

pub fn cancel() {
    PICK.with(|p| *p.borrow_mut() = None);
}

pub fn register(app: &mut EditorApp) {
    app.register_command("str.rebar_host", |a| {
        let sets = selected(a);
        if sets.is_empty() {
            a.ed.say(Severity::Refusal, tr("rebar_move.no_sets", &[]));
            return;
        }
        arm(&a.ed.model, &sets);
    });
}

/// Text of a reason code.
fn reason(ru: bool, code: &str) -> String {
    let key = match code {
        "same_host" | "not_host" | "layout" | "free_axes" | "neighbour" | "set_missing" => {
            format!("rebar_move.no.{code}")
        }
        _ => format!("rebar.issue.{code}"),
    };
    crate::tr_lang(ru, &key, &[])
}

/// Text of a refused move or copy for the status line.
fn refusal(ru: bool, e: &Error) -> String {
    match ddc_model::rebar_host_refusal(e) {
        Some(code) => crate::tr_lang(ru, "rebar_move.refused", &[("why", &reason(ru, code))]),
        None => crate::constraints_ui::report(e),
    }
}

fn blocks(ru: bool, m: &Model, sets: &[(i64, String, i64)], hosts: &[(String, i64)]) -> Blocks {
    if hosts.is_empty() {
        let why = Some(crate::tr_lang(ru, "rebar_move.why.no_host", &[]));
        return Blocks {
            to_move: why.clone(),
            to_copy: why,
        };
    }
    let ids: Vec<i64> = sets.iter().take(SHOWN).map(|s| s.0).collect();
    let bad = hosts
        .iter()
        .find_map(|(k, h)| m.rebar_host_block(&ids, k, *h))
        .map(|code| reason(ru, &code));
    let one = (hosts.len() > 1).then(|| crate::tr_lang(ru, "rebar_move.why.one_host", &[]));
    Blocks {
        to_move: one.or_else(|| bad.clone()),
        to_copy: bad,
    }
}

fn bar(ctx: &egui::Context, ru: bool, n: usize, hosts: &[(String, i64)], why: &Blocks) -> Out {
    let mut out = Out::Wait;
    let (can_move, can_copy) = (why.to_move.is_none(), why.to_copy.is_none());
    if !crate::shell::pane_focus::keys_taken(ctx) {
        let key = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        if key(egui::Modifiers::NONE, egui::Key::Escape) {
            out = Out::Cancel;
        } else if can_copy && key(egui::Modifiers::COMMAND, egui::Key::Enter) {
            out = Out::Copy;
        } else if can_move && key(egui::Modifiers::NONE, egui::Key::Enter) {
            out = Out::Move;
        }
    }
    let text = |k: &str| crate::tr_lang(ru, k, &[]);
    let line = if hosts.is_empty() {
        crate::tr_lang(ru, "rebar_move.pick", &[("n", &n.to_string())])
    } else {
        rebar_ui::hosts_summary(ru, hosts)
    };
    // a pick that cannot take the sets says why without a hover
    let under = why.to_copy.clone().filter(|_| !hosts.is_empty());
    let under = under.unwrap_or_else(|| text("rebar_move.keys"));
    let (mv, cp, no) = (
        text("rebar_move.move"),
        text("rebar_move.copy"),
        text("rebar_move.cancel"),
    );
    rebar_ui::corner_bar(ctx, "rebar.host_bar", can_copy, &line, &under, |ui, th| {
        let r = crate::ui_kit::primary_button(ui, mv.as_str(), can_move).why_off("pick");
        let r = r.on_hover_text(text("rebar_move.move_hint"));
        let blocked = why.to_move.clone().unwrap_or_default();
        if r.why_hover(blocked).clicked() {
            out = Out::Move;
        }
        let r = ui
            .add_enabled_ui(can_copy, |ui| Button::secondary(&cp).show(ui, th))
            .inner
            .on_hover_text(text("rebar_move.copy_hint"));
        let blocked = why.to_copy.clone().unwrap_or_default();
        if r.why_hover(blocked).clicked() {
            out = Out::Copy;
        }
        if Button::quiet(&no)
            .show(ui, th)
            .on_hover_text("Esc")
            .clicked()
        {
            out = Out::Cancel;
        }
    });
    out
}

/// Moves or copies as one undo step; false: refused, nothing changed, the reason is in the status.
fn act(app: &mut EditorApp, sets: Vec<i64>, hosts: Vec<(String, i64)>, copy: bool) -> bool {
    let n = (sets.len() * hosts.len()).to_string();
    let done = app.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        if copy {
            return m.copy_rebar_sets(&sets, &hosts).map(|_| ());
        }
        match hosts.as_slice() {
            [(kind, host)] => m.rehost_rebar_sets(&sets, kind, *host),
            _ => Err(Error::Invalid("one host expected".into())),
        }
    })));
    let key = if copy {
        "rebar_move.copied"
    } else {
        "rebar_move.moved"
    };
    match done {
        Ok(()) => {
            app.ed.say(Severity::Info, tr(key, &[("n", &n)]));
            true
        }
        Err(e) => {
            let text = refusal(crate::ui_is_ru(), &e);
            app.ed.say(Severity::Refusal, text);
            false
        }
    }
}

pub fn ui(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut p) = PICK.with(|p| p.borrow_mut().take()) else {
        return;
    };
    let ru = crate::ui_is_ru();
    let hosts = rebar_ui::hosts(app);
    let fresh = (app.ed.revision, crate::ui_lang(), hosts.clone());
    if p.seen.as_ref() != Some(&fresh) {
        let m = &app.ed.model;
        // an undo, a deletion or another project took the set away
        p.sets.retain(|(id, kind, host)| {
            let now = m.rebar_set(*id).ok().flatten();
            now.is_some_and(|s| s.host_kind == *kind && s.host == *host)
        });
        p.blocks = blocks(ru, m, &p.sets, &hosts);
        p.seen = Some(fresh);
    }
    if p.sets.is_empty() {
        return;
    }
    let out = bar(ctx, ru, p.sets.len(), &hosts, &p.blocks);
    let ids = || p.sets.iter().map(|s| s.0).collect::<Vec<_>>();
    let done = match out {
        Out::Wait => false,
        Out::Cancel => true,
        Out::Move => act(app, ids(), hosts, false),
        Out::Copy => act(app, ids(), hosts, true),
    };
    if !done {
        PICK.with(|s| *s.borrow_mut() = Some(p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::bodies::BodyKind;
    use crate::editor::structx::code_of;
    use crate::geom_props::tests::fixture;
    use ddc_model::{RebarHook, RebarLayout, RebarPath, RebarSetSpec};

    struct Fx {
        app: EditorApp,
        set: i64,
        beam: i64,
        far: i64,
        raft: i64,
    }

    /// A beam with stirrups, a second beam of the same size and a raft.
    fn fx() -> Fx {
        cancel();
        let mut f = fixture();
        let (beam, raft) = (f.ids["beam"], f.ids["raft"]);
        let m = &mut f.ed.model;
        let mut spec = m.beam(beam).unwrap();
        spec.a.1 += 500.0;
        spec.b.1 += 500.0;
        let far = m.add_beam(&spec).unwrap();
        let rtype = m.rebar_types().unwrap()[1].id;
        let layout = RebarLayout::Stirrup {
            rule: RebarPath::MaxSpacing(0.2),
            hook: RebarHook::None,
        };
        let s = RebarSetSpec {
            host_kind: "beam".into(),
            host: beam,
            rtype,
            layout,
            mark: None,
        };
        let set = m.add_rebar_sets(&[s]).unwrap()[0];
        f.ed.reload().unwrap();
        let mut app = EditorApp::new(f.ed, None, "test".into());
        rebar_ui::register(&mut app);
        Fx {
            app,
            set,
            beam,
            far,
            raft,
        }
    }

    fn frame(app: &mut EditorApp, key: Option<(egui::Modifiers, egui::Key)>) {
        let ctx = ddc_ui::theme::headless_ctx();
        for k in [None, None, key] {
            let events = k.map(|(modifiers, key)| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                modifiers: k.map(|x| x.0).unwrap_or_default(),
                events: events.into_iter().collect(),
                ..Default::default()
            };
            let _ = ctx.run(input, |c| ui(app, c));
        }
    }

    fn armed() -> bool {
        PICK.with(|p| p.borrow().is_some())
    }

    fn on(app: &EditorApp, beam: i64) -> usize {
        app.ed
            .model
            .rebar_sets_of("beam", Some(beam))
            .unwrap()
            .len()
    }

    const ENTER: Option<(egui::Modifiers, egui::Key)> =
        Some((egui::Modifiers::NONE, egui::Key::Enter));
    const CTRL_ENTER: Option<(egui::Modifiers, egui::Key)> =
        Some((egui::Modifiers::COMMAND, egui::Key::Enter));

    #[test]
    fn without_bars_the_command_refuses_in_words() {
        let mut f = fx();
        let n = f.app.ed.undo_len();
        assert!(f.app.run("str.rebar_host"));
        assert!(!armed());
        assert!(f.app.ed.status.is_some());
        assert_eq!(f.app.ed.undo_len(), n);
    }

    #[test]
    fn bars_selected_in_plan_are_deleted() {
        let mut f = fx();
        f.app.ed.selection = vec![Sel::Ext(EXT_REBAR, f.set)];
        assert!(f.app.run("str.rebar_delete"));
        assert_eq!(on(&f.app, f.beam), 0, "{:?}", f.app.ed.status);
    }

    #[test]
    fn bars_left_selected_in_a_hidden_3d_view_are_not_deleted() {
        use crate::edit3d::pick::Target;
        let mut f = fx();
        let mut spec = f.app.ed.model.rebar_set(f.set).unwrap().unwrap();
        spec.host = f.far;
        let other = f.app.ed.model.add_rebar_sets(&[spec]).unwrap()[0];
        f.app.ed.reload().unwrap();
        f.app.view.e3.sel = vec![Target::new(Cat::Ext(EXT_REBAR), f.set)];
        f.app.ed.selection = vec![Sel::Ext(EXT_REBAR, other)];
        f.app.view3d = true;
        assert_eq!(selected(&f.app), [other, f.set], "3D on screen: both picks count");
        // the plan alone, as the frame after the switch leaves it
        f.app.view3d = false;
        crate::view_cmds::note_rects(egui::Rect::EVERYTHING, egui::Rect::NOTHING);
        assert!(f.app.run("str.rebar_delete"));
        assert_eq!((on(&f.app, f.beam), on(&f.app, f.far)), (1, 0), "{:?}", f.app.ed.status);
        // beside the plan 3D is on screen too
        crate::view_cmds::note_rects(egui::Rect::EVERYTHING, egui::Rect::EVERYTHING);
        f.app.ed.selection.clear();
        assert_eq!(selected(&f.app), [f.set]);
        crate::view_cmds::note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);
    }

    #[test]
    fn enter_moves_the_set_to_the_clicked_beam_in_one_undo_step() {
        let mut f = fx();
        let before = f.app.ed.model.content_hash().unwrap();
        let n = f.app.ed.undo_len();
        f.app.ed.selection = vec![Sel::Ext(EXT_REBAR, f.set)];
        assert!(f.app.run("str.rebar_host"));
        frame(&mut f.app, ENTER);
        assert!(armed(), "Enter without a host waits");
        assert_eq!(f.app.ed.undo_len(), n);

        f.app.ed.selection = vec![Sel::Body(BodyKind::Beam, f.far)];
        frame(&mut f.app, ENTER);
        assert!(!armed());
        assert_eq!((on(&f.app, f.beam), on(&f.app, f.far)), (0, 1));
        assert_eq!(f.app.ed.undo_len(), n + 1);
        f.app.ed.undo();
        assert_eq!(f.app.ed.model.content_hash().unwrap(), before);
    }

    #[test]
    fn ctrl_enter_copies_and_the_source_keeps_its_bars() {
        let mut f = fx();
        f.app.ed.selection = vec![Sel::Ext(EXT_REBAR, f.set)];
        assert!(f.app.run("str.rebar_host"));
        f.app.ed.selection = vec![Sel::Body(BodyKind::Beam, f.far)];
        frame(&mut f.app, CTRL_ENTER);
        assert!(!armed());
        assert_eq!((on(&f.app, f.beam), on(&f.app, f.far)), (1, 1));
    }

    #[test]
    fn a_host_of_the_wrong_kind_is_named_and_the_bar_stays() {
        let mut f = fx();
        arm(&f.app.ed.model, &[f.set]);
        f.app.ed.selection = vec![Sel::Ext(code_of("raft").unwrap(), f.raft)];
        let hosts = rebar_ui::hosts(&f.app);
        assert_eq!(hosts, [("raft".to_string(), f.raft)]);
        let sets = vec![(f.set, "beam".to_string(), f.beam)];
        for ru in [false, true] {
            let b = blocks(ru, &f.app.ed.model, &sets, &hosts);
            assert_eq!(b.to_copy, Some(reason(ru, "layout")));
            assert_eq!(b.to_move, b.to_copy);
        }
        let n = f.app.ed.undo_len();
        frame(&mut f.app, ENTER);
        assert!(armed());
        assert_eq!(f.app.ed.undo_len(), n);
        // the action itself refuses too and says why
        assert!(!act(&mut f.app, vec![f.set], hosts, false));
        assert_eq!(f.app.ed.undo_len(), n);
        assert!(f.app.ed.status.is_some());
        frame(&mut f.app, Some((egui::Modifiers::NONE, egui::Key::Escape)));
        assert!(!armed());
    }

    #[test]
    fn an_undo_that_takes_the_set_away_closes_the_bar() {
        let mut f = fx();
        arm(&f.app.ed.model, &[f.set]);
        frame(&mut f.app, None);
        assert!(armed());
        let set = f.set;
        f.app
            .ed
            .run_op(OpFn(Arc::new(move |m: &mut Model| m.delete_rebar(&[set]))))
            .unwrap();
        frame(&mut f.app, None);
        assert!(!armed());
    }

    #[test]
    fn several_hosts_can_be_copied_to_but_not_moved_to() {
        let f = fx();
        let sets = vec![(f.set, "beam".to_string(), f.beam)];
        let far = [("beam".to_string(), f.far), ("beam".to_string(), f.far + 1)];
        let one = blocks(false, &f.app.ed.model, &sets, &far[..1]);
        assert_eq!(one, Blocks::default());
        let two = blocks(false, &f.app.ed.model, &sets, &far);
        assert_eq!(
            two.to_move,
            Some(crate::tr_lang(false, "rebar_move.why.one_host", &[]))
        );
    }

    #[test]
    fn the_bar_fits_narrow_windows_in_every_supplied_language() {
        for ru in [false, true] {
            for w in [1280.0_f32, 360.0] {
                let ctx = ddc_ui::theme::headless_ctx();
                for _ in 0..3 {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(w, 800.0),
                        )),
                        ..Default::default()
                    };
                    let why = Blocks::default();
                    let _ = ctx.run(input, |c| {
                        let _ = bar(c, ru, 12, &[("beam".into(), 1)], &why);
                    });
                }
                let r = ctx
                    .memory(|m| m.area_rect(egui::Id::new("rebar.host_bar")))
                    .expect("the bar is drawn");
                assert!(
                    r.min.x >= -0.5 && r.max.x <= w + 0.5,
                    "{r:?} in {w} ru={ru}"
                );
            }
        }
    }

    #[test]
    fn texts_exist_in_both_languages() {
        let mut keys: Vec<String> = [
            "no_sets",
            "refused",
            "why.no_host",
            "why.one_host",
            "pick",
            "keys",
            "move",
            "move_hint",
            "copy",
            "copy_hint",
            "cancel",
            "moved",
            "copied",
            "button",
            "hint",
            "no.same_host",
            "no.not_host",
            "no.layout",
            "no.free_axes",
            "no.neighbour",
            "no.set_missing",
        ]
        .iter()
        .map(|k| format!("rebar_move.{k}"))
        .collect();
        for code in [
            "too_small",
            "too_short",
            "empty",
            "host_shape",
            "host_missing",
            "too_many",
        ] {
            keys.push(format!("rebar.issue.{code}"));
        }
        for k in &keys {
            for ru in [false, true] {
                assert_ne!(&crate::tr_lang(ru, k, &[]), k, "{k} ru={ru}");
            }
            assert_ne!(
                crate::tr_lang(false, k, &[]),
                crate::tr_lang(true, k, &[]),
                "{k}"
            );
        }
        let why = crate::tr_lang(false, crate::elem::REBAR_HOST, &[]);
        let button = crate::tr_lang(false, "rebar_move.button", &[]);
        assert!(
            why.contains(&button),
            "the refusal names the way out: {why}"
        );
    }
}
