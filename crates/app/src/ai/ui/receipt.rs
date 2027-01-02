// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The receipt an Apply leaves in the chat: what changed by category, the touched elements, and
//! the two things a person wants next: see them (Show) and take exactly this apply back (Undo).

use crate::off_why::Why as _;
use super::kit::{self, space, Button};
use super::{Action, Cx, Entry};
use crate::ai::plan::ElemDiff;
use crate::ai::preview;
use crate::editor::Sel;
use crate::shell::EditorApp;
use ddc_model::{ElKey, RowKind};
use ddc_ui::theme::Role;
use egui::{self, RichText, Ui};
use std::collections::{BTreeMap, HashSet};

/// Touched elements kept per receipt (and per stored chat row).
pub const IDS_CAP: usize = ddc_ai::limits::RECEIPT_IDS.us();
/// Categories named on the card; the rest fold into "+N more".
pub const TOP_CATS: usize = 3;

/// One applied plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// Undo-log row the Apply wrote; the receipt can undo only while it is the newest.
    pub op_seq: i64,
    /// Random stamp of that row: an undone apply's number is reused by the next edit, the stamp
    /// is not. 0 (old rows, unknown) never matches, so such a receipt cannot undo.
    pub stamp: i64,
    pub n: usize,
    /// (table, changes), most first.
    pub cats: Vec<(String, usize)>,
    /// Created and changed elements, at most `IDS_CAP`.
    pub ids: Vec<ElKey>,
    pub undone: bool,
    /// Draft families this apply wrote; the person's "Make working" promotes them.
    pub drafts: Vec<String>,
    /// Families this apply wrote that the person may keep in the own library.
    pub keep: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Ready,
    Undone,
    /// A later edit sits on top of the undo stack.
    Later,
}

/// The card's state mark: icon, ink token and the words beside the title (none when applied:
/// the title already says it). Same icons as the step rows, so a state reads the same everywhere.
pub fn state_mark(g: Gate) -> (&'static str, &'static str, Option<&'static str>) {
    match g {
        Gate::Ready => (super::glyph::STEP_OK, "success", None),
        Gate::Undone => (super::glyph::RECEIPT_UNDONE, "text.secondary", Some("ai.receipt.undone")),
        Gate::Later => (super::glyph::RECEIPT_LATER, "text.secondary", Some("ai.receipt.later")),
    }
}

impl Receipt {
    /// Counts the checked items' element rows. `None` when the apply touched no element.
    pub fn summarize(op_seq: i64, diff: &[ElemDiff], checked: &[u32]) -> Option<Receipt> {
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        let mut ids: Vec<ElKey> = Vec::new();
        let mut seen: HashSet<&ElKey> = HashSet::new();
        let mut n = 0;
        for e in diff {
            let Some(item) = e.item else { continue };
            if !checked.contains(&item) || !crate::ai::plan::counted(&e.key.0) {
                continue;
            }
            if !seen.insert(&e.key) {
                continue;
            }
            n += 1;
            *by.entry(e.key.0.as_str()).or_default() += 1;
            if e.kind != RowKind::Deleted && ids.len() < IDS_CAP {
                ids.push(e.key.clone());
            }
        }
        if n == 0 {
            return None;
        }
        let mut cats: Vec<(String, usize)> = by.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        cats.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Some(Receipt {
            op_seq,
            stamp: 0,
            n,
            cats,
            ids,
            undone: false,
            drafts: Vec::new(),
            keep: Vec::new(),
        })
    }

    /// The receipt of an apply that only loaded families; `None` when it loaded none.
    pub fn of_families(op_seq: i64, n: usize) -> Option<Receipt> {
        (n > 0).then(|| Receipt {
            op_seq,
            stamp: 0,
            n,
            cats: vec![],
            ids: vec![],
            undone: false,
            drafts: vec![],
            keep: vec![],
        })
    }

    /// The receipt of the apply that wrote journal row `head` = (seq, stamp).
    pub fn of_head(mut self, head: (i64, i64)) -> Receipt {
        if head.0 == self.op_seq {
            self.stamp = head.1;
        }
        self
    }

    /// The categories named on the card and the changes left in the others.
    pub fn top(&self) -> (&[(String, usize)], usize) {
        let k = self.cats.len().min(TOP_CATS);
        let more = self.cats[k..].iter().map(|c| c.1).sum();
        (&self.cats[..k], more)
    }

    /// `top`: see [`undo_head`].
    pub fn gate(&self, top: Option<(i64, i64)>) -> Gate {
        if self.undone {
            Gate::Undone
        } else if self.stamp != 0 && top == Some((self.op_seq, self.stamp)) {
            Gate::Ready
        } else {
            Gate::Later
        }
    }

    /// The stored chat row text.
    pub fn to_row(&self) -> String {
        let cats: Vec<_> = self.cats.iter().map(|(k, n)| serde_json::json!([k, n])).collect();
        let ids: Vec<_> = self.ids.iter().map(|(k, id)| serde_json::json!([k, id])).collect();
        serde_json::json!({
            "v": 1, "seq": self.op_seq, "stamp": self.stamp, "n": self.n,
            "cats": cats, "ids": ids, "undone": self.undone, "drafts": self.drafts,
            "keep": self.keep,
        })
        .to_string()
    }

    pub fn from_row(text: &str) -> Option<Receipt> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let pairs = |key: &str| -> Option<Vec<(String, i64)>> {
            v.get(key)?
                .as_array()?
                .iter()
                .map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_i64()?)))
                .collect()
        };
        let cats = pairs("cats")?
            .into_iter()
            .map(|(k, n)| (k, n.max(0) as usize))
            .collect();
        let mut ids = pairs("ids")?;
        ids.truncate(IDS_CAP);
        Some(Receipt {
            op_seq: v.get("seq")?.as_i64()?,
            stamp: v.get("stamp").and_then(|s| s.as_i64()).unwrap_or(0),
            n: v.get("n")?.as_u64()? as usize,
            cats,
            ids,
            undone: v.get("undone")?.as_bool()?,
            drafts: texts(&v, "drafts"),
            keep: texts(&v, "keep"),
        })
    }
}

fn texts(v: &serde_json::Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(|d| d.as_array())
        .map(|d| d.iter().filter_map(|n| n.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Selection for the elements that have one (roofs, stairs and railings pick no row).
pub fn selection_of(ids: &[ElKey]) -> Vec<Sel> {
    ids.iter().filter_map(|k| preview::hide_of(k).0).collect()
}

/// Show: selects the touched elements and frames them. False when none can be selected.
pub fn show(app: &mut EditorApp, ids: &[ElKey]) -> bool {
    let sel = selection_of(ids);
    if sel.is_empty() {
        return false;
    }
    app.ed.selection = sel;
    crate::open::summary::frame_selection(app);
    true
}

/// Play build: runs the reveal of exactly this apply, the camera follows the batch being built.
/// False when no touched element can be shown.
pub fn play_build(ids: &[ElKey]) -> bool {
    let steps = crate::reveal::steps_of_ids(ids);
    if selection_of(ids).is_empty() {
        return false;
    }
    crate::reveal::request(steps, false);
    true
}

/// The newest receipt that has not been undone.
pub fn latest(log: &[Entry]) -> Option<i64> {
    log.iter().rev().find_map(|e| match e {
        Entry::Applied(r) if !r.undone => Some(r.op_seq),
        _ => None,
    })
}

/// The journal row (seq, stamp) Ctrl+Z would take back now; `None` when the editor's next undo
/// step owns no journal row (empty stack after a reopen, a section box or underlay step on top).
pub fn undo_head(ed: &crate::editor::Editor) -> Option<(i64, i64)> {
    if !ed.top_owns_ops() {
        return None;
    }
    ed.model.ai_option_head().ok().filter(|h| h.0 > 0)
}

/// Undo: takes back the receipt's own apply, only while it is the top of the undo stack.
pub fn undo(app: &mut EditorApp, log: &mut [Entry], op_seq: i64) -> bool {
    let top = undo_head(&app.ed);
    let Some(r) = log.iter_mut().rev().find_map(|e| match e {
        Entry::Applied(r) if r.op_seq == op_seq && !r.undone => Some(r),
        _ => None,
    }) else {
        return false;
    };
    if r.gate(top) != Gate::Ready {
        return false;
    }
    app.ed.undo();
    if app.ed.model.ai_option_head().ok() == Some((op_seq, r.stamp)) {
        return false;
    }
    r.undone = true;
    true
}

/// Rolls the model back to just before the receipt's apply: takes back the later steps on the
/// undo stack and then the apply itself. All or nothing: when the walk meets a step that owns no
/// journal row, or the apply is not on the stack any more, the steps already taken come back.
/// Returns how many undo steps it took (Ctrl+Y brings each back). An element pinned after the
/// apply refuses the whole walk: `Err` names it, the person unpins it first.
pub fn rollback_or_pins(
    app: &mut EditorApp,
    log: &mut [Entry],
    op_seq: i64,
) -> Result<Option<usize>, Vec<ElKey>> {
    let pins = |app: &EditorApp| app.ed.model.pinned().unwrap_or_default();
    let now = pins(app);
    let Some(stamp) = log.iter().rev().find_map(|e| match e {
        Entry::Applied(r) if r.op_seq == op_seq && !r.undone && r.stamp != 0 => Some(r.stamp),
        _ => None,
    }) else {
        return Ok(None);
    };
    let mut lost: Vec<ElKey> = vec![];
    let mut taken = 0;
    let depth = app.ed.undo_len();
    let reached = loop {
        let Some(top) = undo_head(&app.ed) else {
            // a cut of the 3D view on top is no edit: it goes back on the way
            if app.ed.top_is_cut() && taken < depth {
                app.ed.undo();
                taken += 1;
                continue;
            }
            break false;
        };
        // the journal grows upward: a lower top means the apply is no longer on the stack
        if top.0 < op_seq || taken >= depth {
            break false;
        }
        let hit = top == (op_seq, stamp);
        if hit {
            let then = pins(app);
            lost = now.iter().filter(|p| !then.contains(p)).cloned().collect();
            if !lost.is_empty() {
                break false;
            }
        }
        app.ed.undo();
        taken += 1;
        if hit {
            break app.ed.model.ai_option_head().ok() != Some((op_seq, stamp));
        }
    };
    if !reached {
        for _ in 0..taken {
            app.ed.redo();
        }
        return if lost.is_empty() { Ok(None) } else { Err(lost) };
    }
    for e in log.iter_mut() {
        if let Entry::Applied(r) = e {
            if r.op_seq >= op_seq {
                r.undone = true;
            }
        }
    }
    Ok(Some(taken))
}

/// The card: quiet, one title line, categories, a collapsed element list, two small actions.
pub fn card(
    ui: &mut Ui,
    cx: &Cx<'_>,
    r: &Receipt,
    top: Option<(i64, i64)>,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat) = (cx.th, cx.cat);
    kit::card(ui, th, |ui| {
        let gate = r.gate(top);
        let (icon, ink, words) = state_mark(gate);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            let said = cat.t(words.unwrap_or("ai.step.state.ok"));
            super::steps::mark(ui, th, icon, th.c(ink), &said);
            kit::say(ui, th, &cat.plural("ai.receipt.title", r.n as u64), Role::BodyStrong, "text.primary");
            if let Some(k) = words {
                kit::caption(ui, th, &cat.t(k));
            }
        });
        let (named, more) = r.top();
        let mut parts: Vec<String> = named
            .iter()
            .map(|(t, n)| format!("{}: {n}", super::ctx_chips::cat_name(cat, t)))
            .collect();
        if more > 0 {
            parts.push(cat.tf("ai.receipt.more", &[("n", &more.to_string())]));
        }
        kit::caption(ui, th, &parts.join("  \u{b7}  "));
        if !r.ids.is_empty() {
            ddc_ui::widgets::Collapsing::new(
                RichText::new(ddc_ui::rtl::display(&cat.t("ai.receipt.list")))
                    .font(th.font(Role::Caption))
                    .color(th.c("text.secondary")),
            )
            .id_salt(("ddc.ai.receipt", r.op_seq))
            .default_open(false)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for k in &r.ids {
                        let text = format!("{} #{}", super::ctx_chips::cat_name(cat, &k.0), k.1);
                        let row = kit::say(ui, th, &text, Role::Label, "text.primary");
                        if row.hovered() {
                            *hot = Some(vec![k.clone()]);
                        }
                    }
                });
            });
        }
        ui.add_space(space::XS);
        // three actions do not fit a narrow panel side by side: the last ones wrap under
        kit::row_wrapped(ui, |ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            // undone: the created elements are gone, selecting them would pick nothing
            let can_show = !r.undone && !selection_of(&r.ids).is_empty();
            // a disabled button says why it is off
            let tip = if r.undone { cat.t("ai.receipt.undone") } else { cat.t("ai.receipt.show.tip") };
            let show = cat.t("ai.receipt.show");
            // the panel keeps one primary (Send or Apply): Show stays secondary
            let b = Button::secondary(&show)
                .small()
                .enabled(can_show)
                .tooltip(&tip, "")
                .show(ui, th).why_off(if r.undone { "done" } else { "deleted" });
            if b.hovered() && can_show {
                *hot = Some(r.ids.clone());
            }
            if b.clicked() {
                acts.push(Action::ShowApplied(r.ids.clone()));
            }
            let play_tip = if r.undone { cat.t("ai.receipt.undone") } else { cat.t("ai.receipt.play.tip") };
            if Button::secondary(&cat.t("ai.receipt.play"))
                .small()
                .enabled(can_show)
                .tooltip(&play_tip, "")
                .show(ui, th).why_off(if r.undone { "done" } else { "deleted" })
                .clicked()
            {
                acts.push(Action::PlayBuild(r.ids.clone()));
            }
            // a later edit on top: the exact undo is off, the rollback takes its place
            let (label, tip, act) = match gate {
                Gate::Ready => ("ai.receipt.undo", super::status::undo_tip(ui.ctx(), cat, r.n, &cat.t("ai.receipt.undo.tip")), Action::UndoApplied(r.op_seq)),
                Gate::Undone => ("ai.receipt.undone", cat.t("ai.receipt.undone"), Action::UndoApplied(r.op_seq)),
                Gate::Later => (
                    "ai.receipt.rollback",
                    format!("{}. {}", cat.t("ai.receipt.later"), cat.t("ai.receipt.rollback.tip")),
                    Action::RollbackApplied(r.op_seq),
                ),
            };
            let b = Button::secondary(&cat.t(label))
                .small()
                .enabled(gate != Gate::Undone)
                .tooltip(&tip, "")
                .show(ui, th).why_off("done");
            if gate == Gate::Ready {
                super::card::note_undo(ui.ctx(), r.op_seq, ui.clip_rect().contains_rect(b.rect));
            }
            if b.clicked() {
                acts.push(act);
            }
        });
        if !r.drafts.is_empty() {
            let note = cat.tf_iso("ai.receipt.draft_family", &[("name", &r.drafts.join(", "))]);
            kit::caption(ui, th, &note);
            let tip = cat.t("ai.receipt.promote.tip");
            if Button::secondary(&cat.t("ai.receipt.promote"))
                .small()
                .enabled(!r.undone)
                .tooltip(&tip, "")
                .show(ui, th).why_off("done")
                .clicked()
            {
                acts.push(Action::PromoteFamilies(r.op_seq));
            }
        }
        if !r.keep.is_empty() {
            kit::caption(ui, th, &cat.tf_iso("ai.receipt.keep_family", &[("name", &r.keep.join(", "))]));
            let tip = cat.t("ai.receipt.keep.tip");
            if Button::secondary(&cat.t("ai.receipt.keep"))
                .small()
                .enabled(!r.undone)
                .tooltip(&tip, "")
                .show(ui, th).why_off("done")
                .clicked()
            {
                acts.push(Action::KeepFamilies(r.op_seq));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Editor, OpFn};
    use ddc_model::Model;
    use std::sync::Arc;

    fn row(table: &str, id: i64, kind: RowKind, item: Option<u32>) -> ElemDiff {
        ElemDiff {
            key: (table.to_string(), id),
            kind,
            item,
            level: None,
            label: String::new(),
            cells: Vec::new(),
        }
    }

    fn rollback(app: &mut EditorApp, log: &mut [Entry], op_seq: i64) -> Option<usize> {
        rollback_or_pins(app, log, op_seq).unwrap()
    }

    fn app() -> EditorApp {
        EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
    }

    fn edit(a: &mut EditorApp, name: &'static str) -> i64 {
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.add_level(name, 3.0).map(|_| ()))))
            .unwrap();
        a.ed.model.last_op_seq().unwrap().unwrap()
    }

    fn sample() -> Vec<ElemDiff> {
        let mut d = Vec::new();
        for i in 1..=8 {
            d.push(row("wall", i, RowKind::Created, Some(1)));
        }
        for i in 1..=4 {
            d.push(row("opening", i, RowKind::Changed, Some(1)));
        }
        d.push(row("slab", 1, RowKind::Deleted, Some(1)));
        d.push(row("room", 1, RowKind::Changed, Some(1)));
        d.push(row("beam", 1, RowKind::Changed, Some(1)));
        d
    }

    #[test]
    fn counts_by_kind_top_three_and_more() {
        let r = Receipt::summarize(5, &sample(), &[1]).unwrap();
        assert_eq!(r.n, 15);
        assert_eq!(r.cats[0], ("wall".to_string(), 8));
        assert_eq!(r.cats[1], ("opening".to_string(), 4));
        let (named, more) = r.top();
        assert_eq!(named.len(), 3);
        assert_eq!(named[2], ("beam".to_string(), 1));
        assert_eq!(more, 2, "room and slab fold into +N more");
        // a deleted element is counted but cannot be shown
        assert_eq!(r.ids.len(), 14);
        assert!(!r.ids.contains(&("slab".to_string(), 1)));
    }

    #[test]
    fn types_and_secondary_rows_are_not_counted() {
        let mut d = sample();
        d.push(row("wall_type", 1, RowKind::Created, Some(1)));
        d.push(row("wall", 99, RowKind::Changed, None));
        let r = Receipt::summarize(5, &d, &[1]).unwrap();
        assert_eq!(r.n, 15);
        assert!(Receipt::summarize(5, &[row("wall_type", 1, RowKind::Created, Some(1))], &[1]).is_none());
    }

    #[test]
    fn an_apply_of_ramps_braces_and_solids_leaves_a_receipt() {
        let d = [
            row("ramp", 1, RowKind::Created, Some(1)),
            row("brace", 2, RowKind::Created, Some(1)),
            row("solid", 3, RowKind::Created, Some(1)),
            row("wall", 4, RowKind::Changed, Some(1)),
        ];
        assert_eq!(Receipt::summarize(5, &d[..1], &[1]).map(|r| r.n), Some(1));
        let r = Receipt::summarize(5, &d, &[1]).unwrap();
        assert_eq!((r.n, r.ids.len(), r.cats.len()), (4, 4, 4));
    }

    #[test]
    fn a_section_box_set_after_the_apply_does_not_hold_its_way_back() {
        let mut a = app();
        let start = a.ed.model.last_op_seq().unwrap();
        let seq = edit(&mut a, "applied");
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        a.ed.push_section_box(Default::default(), Default::default());
        assert_eq!(rollback(&mut a, &mut log, seq), Some(2));
        assert_eq!(a.ed.model.last_op_seq().unwrap(), start);
        assert!(matches!(&log[0], Entry::Applied(r) if r.undone));
    }

    #[test]
    fn ids_are_capped() {
        let d: Vec<_> = (0..IDS_CAP as i64 + 40)
            .map(|i| row("wall", i, RowKind::Created, Some(1)))
            .collect();
        let r = Receipt::summarize(1, &d, &[1]).unwrap();
        assert_eq!(r.n, IDS_CAP + 40);
        assert_eq!(r.ids.len(), IDS_CAP);
    }

    #[test]
    fn partial_apply_counts_only_checked_items() {
        let mut d = sample();
        d.push(row("door", 1, RowKind::Created, Some(2)));
        d.push(row("col", 7, RowKind::Created, Some(2)));
        d.push(row("col", 8, RowKind::Created, Some(3)));
        let r = Receipt::summarize(9, &d, &[2]).unwrap();
        assert_eq!(r.n, 1);
        assert_eq!(r.cats, vec![("col".to_string(), 1)]);
        assert_eq!(r.ids, vec![("col".to_string(), 7)]);
    }

    #[test]
    fn play_build_queues_a_build_of_exactly_the_touched_elements() {
        let _ = crate::reveal::take_request();
        assert!(!play_build(&[("roof".to_string(), 5)]), "nothing selectable, nothing to play");
        assert!(crate::reveal::take_request().is_none());
        let ids = vec![("wall".to_string(), 3), ("opening".to_string(), 4)];
        assert!(play_build(&ids));
        let (steps, preview) = crate::reveal::take_request().expect("queued");
        assert!(!preview, "the elements are in the model already");
        let keys: Vec<_> = steps.iter().map(|s| s.key.clone()).collect();
        assert_eq!(keys, ids);
        assert!(steps.iter().all(|s| format!("{:?}", s.change) == "Added"));
    }

    #[test]
    fn play_build_is_off_after_apply_unless_the_project_says_so() {
        let a = app();
        assert!(!super::super::connect::policy_flag(&a.ed.model, super::super::connect::PLAY_BUILD_KEY, false));
        a.ed.model.set_ai_policy(super::super::connect::PLAY_BUILD_KEY, "1").unwrap();
        assert!(super::super::connect::policy_flag(&a.ed.model, super::super::connect::PLAY_BUILD_KEY, false));
    }

    #[test]
    fn show_selects_exactly_the_touched_elements() {
        let ids = vec![
            ("wall".to_string(), 3),
            ("opening".to_string(), 4),
            ("roof".to_string(), 5),
        ];
        assert_eq!(selection_of(&ids), vec![Sel::Wall(3), Sel::Opening(4)]);
        let mut a = app();
        a.ed.selection = vec![Sel::Wall(99)];
        assert!(!show(&mut a, &[("roof".to_string(), 5)]));
        assert_eq!(a.ed.selection, vec![Sel::Wall(99)], "nothing to select keeps the selection");
    }

    #[test]
    fn show_frames_the_added_elements_not_the_whole_model() {
        let mut a = app();
        let wall = |a: &mut EditorApp, x: f64, y: f64| {
            let spec = ddc_model::WallSpec {
                a: (x, y),
                b: (x + 4.0, y),
                level: a.ed.level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: a.ed.types[0].id,
                offset0: None,
            };
            a.ed.model.add_wall(&spec).unwrap()
        };
        for i in 0..40 {
            wall(&mut a, (i % 8) as f64 * 30.0, (i / 8) as f64 * 30.0);
        }
        let added: Vec<ElKey> = [(300.0, 300.0), (306.0, 300.0), (312.0, 300.0)]
            .iter()
            .map(|(x, y)| ("wall".to_string(), wall(&mut a, *x, *y)))
            .collect();
        a.ed.reload().unwrap();
        a.scene = a.ed.scene();
        a.view3d = true;
        a.view.nav.aspect = 1.8;
        let whole = a.scene.bounds.expect("scene bounds");
        assert!(show(&mut a, &added));
        let to = a.view.nav.anim.as_ref().expect("a zoom animation").to;
        let mid = (whole.min + whole.max) * 0.5;
        assert!((to.target.x - 310.0).abs() < 8.0 && (to.target.y - 300.0).abs() < 8.0, "{:?}", to.target);
        assert!((to.target - mid).length() > 100.0, "camera is not on the whole model: {:?}", to.target);
        let whole_d = a.view.camera.fit_pose(&whole, 1.8, to.yaw, to.pitch).distance;
        assert!(to.distance < whole_d * 0.3, "{} vs {}", to.distance, whole_d);
    }

    #[test]
    fn undo_takes_back_exactly_the_apply() {
        let mut a = app();
        let earlier = edit(&mut a, "before");
        let seq = edit(&mut a, "applied");
        assert!(seq > earlier);
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        assert_eq!(latest(&log), Some(seq));
        assert!(undo(&mut a, &mut log, seq));
        assert_eq!(a.ed.model.last_op_seq().unwrap(), Some(earlier), "the earlier edit stays");
        assert!(matches!(&log[0], Entry::Applied(r) if r.undone));
        assert_eq!(latest(&log), None);
        assert!(!undo(&mut a, &mut log, seq), "a second press does nothing");
    }

    #[test]
    fn undo_refused_after_a_later_edit() {
        let mut a = app();
        let seq = edit(&mut a, "applied");
        let mut r = receipt_of(&a, seq);
        assert_eq!(r.gate(undo_head(&a.ed)), Gate::Ready);
        edit(&mut a, "later");
        let top = undo_head(&a.ed);
        assert_eq!(r.gate(top), Gate::Later);
        let mut log = vec![Entry::Applied(r.clone())];
        let head = a.ed.model.change_head();
        assert!(!undo(&mut a, &mut log, seq));
        assert_eq!(a.ed.model.change_head(), head, "the model is untouched");
        assert!(matches!(&log[0], Entry::Applied(x) if !x.undone));
        r.undone = true;
        assert_eq!(r.gate(top), Gate::Undone);
    }

    fn receipt_of(a: &EditorApp, seq: i64) -> Receipt {
        let head = a.ed.model.ai_option_head().unwrap();
        let r = Receipt::summarize(seq, &sample(), &[1]).unwrap().of_head(head);
        assert_ne!(r.stamp, 0, "the journal row carries a stamp");
        r
    }

    #[test]
    fn reused_journal_number_is_not_the_apply() {
        let mut a = app();
        edit(&mut a, "before");
        let seq = edit(&mut a, "applied");
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        // Ctrl+Z outside the card, then an unrelated edit takes the freed number
        a.ed.undo();
        let other = edit(&mut a, "unrelated");
        assert_eq!(other, seq, "the undo log reuses the number");
        let head = a.ed.model.change_head();
        assert!(!undo(&mut a, &mut log, seq), "the person's edit is not undone");
        assert_eq!(a.ed.model.change_head(), head);
        assert_eq!(a.ed.model.last_op_seq().unwrap(), Some(other));
        assert!(matches!(&log[0], Entry::Applied(r) if r.gate(undo_head(&a.ed)) == Gate::Later));
    }

    #[test]
    fn journal_row_without_an_editor_step_cannot_undo() {
        // after a reopen the journal row is still there but the editor stack is empty
        let mut a = app();
        let seq = edit(&mut a, "applied");
        let r = receipt_of(&a, seq);
        let mut b = app();
        b.ed.model.add_level("applied", 3.0).unwrap();
        let mut stored = r.clone();
        stored.op_seq = b.ed.model.last_op_seq().unwrap().unwrap();
        stored.stamp = b.ed.model.ai_option_head().unwrap().1;
        assert_eq!(undo_head(&b.ed), None);
        assert_eq!(stored.gate(undo_head(&b.ed)), Gate::Later);
        let at = stored.op_seq;
        let mut log = vec![Entry::Applied(stored)];
        assert!(!undo(&mut b, &mut log, at));
        assert!(b.ed.model.last_op_seq().unwrap().is_some(), "the row stays");
    }

    #[test]
    fn row_round_trip_and_bad_rows() {
        let mut r = Receipt::summarize(5, &sample(), &[1]).unwrap().of_head((5, 41));
        assert_eq!(r.stamp, 41);
        r.undone = true;
        assert_eq!(Receipt::from_row(&r.to_row()), Some(r));
        assert_eq!(Receipt::from_row("not json"), None);
        assert_eq!(Receipt::from_row("{\"v\":1}"), None);
        // a row written before stamps loads, but can never undo
        let old = "{\"v\":1,\"seq\":5,\"n\":1,\"cats\":[[\"wall\",1]],\"ids\":[[\"wall\",1]],\"undone\":false}";
        let o = Receipt::from_row(old).unwrap();
        assert_eq!(o.stamp, 0);
        assert_eq!(o.gate(Some((5, 0))), Gate::Later);
    }

    #[test]
    fn rollback_takes_back_later_edits_and_the_apply() {
        let mut a = app();
        let before = edit(&mut a, "before");
        let seq = edit(&mut a, "applied");
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        edit(&mut a, "later 1");
        edit(&mut a, "later 2");
        assert_eq!(rollback(&mut a, &mut log, seq), Some(3));
        assert_eq!(a.ed.model.last_op_seq().unwrap(), Some(before), "the model as before the apply");
        assert!(matches!(&log[0], Entry::Applied(r) if r.undone));
        assert_eq!(a.ed.redo_len(), 3, "Ctrl+Y brings each step back");
    }

    #[test]
    fn rollback_keeps_a_pin_set_after_the_apply_and_names_it() {
        let mut a = app();
        let seq = edit(&mut a, "applied");
        let lv: i64 = a.ed.model.sql().query_row("SELECT max(id) FROM level", [], |r| r.get(0)).unwrap();
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        edit(&mut a, "later");
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.pin(&[("level", lv)]).map(|_| ())))).unwrap();
        let pin = ("level".to_string(), lv);
        let (top, steps) = (a.ed.model.last_op_seq().unwrap(), a.ed.undo_len());
        assert_eq!(rollback_or_pins(&mut a, &mut log, seq), Err(vec![pin.clone()]));
        assert_eq!(a.ed.model.pinned().unwrap(), vec![pin]);
        assert_eq!((a.ed.model.last_op_seq().unwrap(), a.ed.undo_len()), (top, steps));
        assert!(matches!(&log[0], Entry::Applied(r) if !r.undone));
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.unpin(&[("level", lv)]).map(|_| ())))).unwrap();
        assert_eq!(rollback(&mut a, &mut log, seq), Some(4));
    }

    #[test]
    fn rollback_keeps_a_pin_set_before_the_apply() {
        let mut a = app();
        edit(&mut a, "before");
        let lv: i64 = a.ed.model.sql().query_row("SELECT max(id) FROM level", [], |r| r.get(0)).unwrap();
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.pin(&[("level", lv)]).map(|_| ())))).unwrap();
        let seq = edit(&mut a, "applied");
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        assert_eq!(rollback(&mut a, &mut log, seq), Some(1));
        assert!(a.ed.model.is_pinned("level", lv).unwrap());
    }

    #[test]
    fn rollback_of_the_top_apply_is_one_step() {
        let mut a = app();
        let start = a.ed.model.last_op_seq().unwrap();
        let seq = edit(&mut a, "applied");
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        assert_eq!(rollback(&mut a, &mut log, seq), Some(1));
        assert_eq!(a.ed.model.last_op_seq().unwrap(), start);
    }

    #[test]
    fn rollback_marks_every_later_receipt_undone_and_keeps_earlier_ones() {
        let mut a = app();
        let first = edit(&mut a, "first");
        let r1 = receipt_of(&a, first);
        let second = edit(&mut a, "second");
        let r2 = receipt_of(&a, second);
        let third = edit(&mut a, "third");
        let r3 = receipt_of(&a, third);
        let mut log = vec![Entry::Applied(r1), Entry::Applied(r2), Entry::Applied(r3)];
        assert_eq!(rollback(&mut a, &mut log, second), Some(2));
        let undone: Vec<bool> = log
            .iter()
            .map(|e| matches!(e, Entry::Applied(r) if r.undone))
            .collect();
        assert_eq!(undone, vec![false, true, true]);
        assert_eq!(latest(&log), Some(first));
        assert_eq!(a.ed.model.last_op_seq().unwrap(), Some(first));
    }

    #[test]
    fn rollback_refused_when_the_apply_left_the_stack_changes_nothing() {
        let mut a = app();
        edit(&mut a, "before");
        let seq = edit(&mut a, "applied");
        let mut log = vec![Entry::Applied(receipt_of(&a, seq))];
        // Ctrl+Z outside the card, then an unrelated edit reuses the number
        a.ed.undo();
        edit(&mut a, "unrelated");
        edit(&mut a, "more");
        let top = a.ed.model.last_op_seq().unwrap();
        let undo_len = a.ed.undo_len();
        assert_eq!(rollback(&mut a, &mut log, seq), None);
        assert_eq!(a.ed.model.last_op_seq().unwrap(), top, "the steps taken came back");
        assert_eq!(a.ed.redo_len(), 0);
        assert_eq!(a.ed.undo_len(), undo_len);
        assert!(matches!(&log[0], Entry::Applied(r) if !r.undone));
    }

    #[test]
    fn rollback_of_an_undone_or_unknown_receipt_does_nothing() {
        let mut a = app();
        let seq = edit(&mut a, "applied");
        let mut r = receipt_of(&a, seq);
        r.undone = true;
        let mut log = vec![Entry::Applied(r)];
        assert_eq!(rollback(&mut a, &mut log, seq), None);
        assert_eq!(rollback(&mut a, &mut log, seq + 100), None);
        assert_eq!(a.ed.model.last_op_seq().unwrap(), Some(seq));
    }

    #[test]
    fn rollback_after_a_reopen_cannot_reach_the_row() {
        let mut a = app();
        let seq = edit(&mut a, "applied");
        let r = receipt_of(&a, seq);
        let mut b = app();
        b.ed.model.add_level("applied", 3.0).unwrap();
        let mut stored = r;
        stored.op_seq = b.ed.model.last_op_seq().unwrap().unwrap();
        stored.stamp = b.ed.model.ai_option_head().unwrap().1;
        let at = stored.op_seq;
        let mut log = vec![Entry::Applied(stored)];
        assert_eq!(rollback(&mut b, &mut log, at), None);
        assert!(b.ed.model.last_op_seq().unwrap().is_some(), "the row stays");
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn every_receipt_state_has_its_own_mark() {
        let marks: Vec<_> = [Gate::Ready, Gate::Undone, Gate::Later].map(state_mark).to_vec();
        assert_eq!(marks[0], ("check-mark", "success", None));
        assert_eq!(marks[1], ("undo", "text.secondary", Some("ai.receipt.undone")));
        assert_eq!(marks[2], ("history", "text.secondary", Some("ai.receipt.later")));
    }
}
