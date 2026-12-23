// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::ai::exec::{created_keys, fill, ModelStep};
use crate::ai::plan::{attribute, split_reused, PlanState};
use crate::ai::session::open_editor;
use ddc_model::{Edit, OptionRec, OptionStatus, PVal, ParamSpec, ParamType, WallSpec};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

const LIMIT: usize = 200_000;

/// The live model, its base copy (as the assistant takes it of an unsaved model) and its walls.
struct Fx {
    live: Editor,
    base: PathBuf,
    walls: Vec<i64>,
    tag: String,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.base);
        let _ = std::fs::remove_file(work_of(&self.tag));
    }
}

fn path_of(tag: &str, what: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ddc-xs2-{}-{tag}-{what}.db", std::process::id()))
}

fn work_of(tag: &str) -> PathBuf {
    path_of(tag, "work")
}

fn spec(ed: &Editor, x: f64, h: f64) -> WallSpec {
    WallSpec {
        a: (x, 0.0),
        b: (x + 4.0, 0.0),
        level: ed.level,
        base_offset: 0.0,
        height: h,
        wall_type: ed.types[0].id,
        offset0: None,
    }
}

fn fixture(tag: &str, n: usize) -> Fx {
    let mut live = Editor::new_in_memory().unwrap();
    let specs: Vec<WallSpec> = (0..n).map(|k| spec(&live, k as f64 * 5.0, 3.0)).collect();
    let walls = live.model.add_walls(&specs).unwrap();
    live.reload().unwrap();
    let fx = Fx {
        live,
        base: path_of(tag, "base"),
        walls,
        tag: tag.to_string(),
    };
    resync(&fx);
    fx
}

/// A new base copy of the live model, as a sync or the promote after an Apply makes it.
fn resync(fx: &Fx) {
    let _ = std::fs::remove_file(&fx.base);
    fx.live.model.snapshot_to(&fx.base).unwrap();
}

/// The draft as the worker builds it: steps filled on a copy of the base, the card diffed with
/// the base. Frozen against the live revision of now.
fn draft(fx: &Fx, mut steps: Vec<ModelStep>) -> (CompiledPlan, Vec<ElemDiff>, Tr) {
    let work = work_of(&fx.tag);
    let _ = std::fs::remove_file(&work);
    std::fs::copy(&fx.base, &work).unwrap();
    let mut scratch = open_editor(&work, fx.live.tool.units).unwrap();
    let h = scratch.model.change_head();
    for s in &mut steps {
        fill(&mut scratch.model, s).unwrap();
    }
    let touched = scratch.model.changes_since(h);
    let (raw, scan) = scratch
        .model
        .diff_scan(&fx.base, &touched, 0, LIMIT)
        .unwrap();
    let reused: HashSet<ElKey> = steps.iter().flat_map(created_keys).collect();
    let card = split_reused(group_diff(&raw), &reused);
    let plan = CompiledPlan {
        base_head: fx.live.model.change_head(),
        steps: Arc::new(steps),
    };
    (plan, card, (raw.truncated, scan))
}

/// Whether the card stopped at its page, and the scan of all its rows.
type Tr = (bool, ddc_model::DiffScan);

fn shown<'a>(base: &'a Path, card: &'a [ElemDiff], tr: Tr) -> Shown<'a> {
    Shown {
        base,
        diff: card,
        truncated: tr.0,
        limit: LIMIT,
        scan: tr.1,
    }
}

fn audit() -> AuditEntry {
    AuditEntry {
        session: "xs2".into(),
        actor: "user".into(),
        ..AuditEntry::default()
    }
}

fn next_wall(ed: &Editor) -> i64 {
    ed.model
        .sql()
        .query_row("SELECT coalesce(max(id),0)+1 FROM wall", [], |r| r.get(0))
        .unwrap()
}

fn new_walls(fx: &Fx, xs: &[f64]) -> ModelStep {
    ModelStep::Walls {
        specs: xs.iter().map(|&x| spec(&fx.live, x, 3.0)).collect(),
        expect: vec![],
    }
}

fn set_height(fx: &Fx, k: usize, h: f64) -> ModelStep {
    ModelStep::Edits(vec![Edit::Wall {
        id: fx.walls[k],
        spec: spec(&fx.live, k as f64 * 5.0, h),
        bulge: 0.0,
    }])
}

fn height(ed: &Editor, id: i64) -> f64 {
    ed.model
        .sql()
        .query_row("SELECT height FROM wall WHERE id=?1", [id], |r| r.get(0))
        .unwrap()
}

/// Content hash, journal length, undo depth: what a taken-back Apply leaves as it found.
fn state(ed: &Editor) -> (u64, usize, usize) {
    (
        ed.model.content_hash().unwrap(),
        ed.model.journal_len().unwrap(),
        ed.undo_len(),
    )
}

fn diverged_entries(ed: &Editor) -> Vec<AuditEntry> {
    ed.model
        .audit_list(0, 10_000)
        .unwrap()
        .into_iter()
        .map(|(_, _, e)| e)
        .filter(|e| e.event == "apply_check" && e.status == "diverged")
        .collect()
}

#[test]
fn honest_apply_passes_and_is_one_undo_step() {
    let mut fx = fixture("honest", 2);
    let (p, card, tr) = draft(
        &fx,
        vec![new_walls(&fx, &[20.0, 30.0]), set_height(&fx, 0, 5.0)],
    );
    assert!(!card.is_empty(), "the card shows the draft");
    let s0 = state(&fx.live);
    let next = next_wall(&fx.live);
    let r = apply_verified(
        &mut fx.live,
        &p,
        None,
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert_eq!(r, Ok(None));
    assert!((height(&fx.live, fx.walls[0]) - 5.0).abs() < 1e-9);
    assert_eq!(next_wall(&fx.live), next + 2, "both new walls are in");
    let s1 = state(&fx.live);
    assert_eq!(
        (s1.1, s1.2),
        (s0.1 + 1, s0.2 + 1),
        "one journal entry, one undo step"
    );
    assert!(diverged_entries(&fx.live).is_empty());
    fx.live.undo();
    assert_eq!(state(&fx.live), s0, "Undo takes the whole Apply back");
}

#[test]
fn a_divergent_apply_is_taken_back_with_an_audit_entry() {
    let mut fx = fixture("diverge", 2);
    let (_, card, tr) = draft(&fx, vec![set_height(&fx, 0, 5.0)]);
    // stands in for an Apply bug: the step written is not the one the card was made of
    let (wrong, _, _) = draft(&fx, vec![set_height(&fx, 0, 6.0)]);
    let s0 = state(&fx.live);
    let top = fx.live.model.op_top().unwrap();
    let r = apply_verified(
        &mut fx.live,
        &wrong,
        None,
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    let msg = match r {
        Err(AiError::Diverged(m)) => m,
        other => panic!("not taken back: {other:?}"),
    };
    assert!(
        msg.contains(&format!("wall {}", fx.walls[0])),
        "names the element: {msg}"
    );
    assert!(
        !msg.contains("apply_verify."),
        "a message, not a key: {msg}"
    );
    assert_eq!(state(&fx.live), s0, "model, journal and undo as before");
    assert_eq!(fx.live.model.op_top().unwrap(), top);
    assert!(!fx.live.can_redo(), "the step is not offered again by Redo");
    assert!((height(&fx.live, fx.walls[0]) - 3.0).abs() < 1e-9);
    let e = diverged_entries(&fx.live);
    assert_eq!(e.len(), 1, "one audit entry");
    assert_eq!(e[0].op_seq, None);
    assert!(
        e[0].text.as_deref().unwrap_or("").contains("wall"),
        "{:?}",
        e[0].text
    );
}

#[test]
fn an_extra_element_the_card_does_not_show_is_taken_back() {
    let mut fx = fixture("extra", 1);
    let (_, card, tr) = draft(&fx, vec![new_walls(&fx, &[20.0])]);
    let (wrong, _, _) = draft(&fx, vec![new_walls(&fx, &[20.0, 30.0])]);
    let s0 = state(&fx.live);
    let next = next_wall(&fx.live);
    let r = apply_verified(
        &mut fx.live,
        &wrong,
        None,
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert!(matches!(r, Err(AiError::Diverged(_))), "{r:?}");
    assert_eq!(state(&fx.live), s0);
    assert_eq!(next_wall(&fx.live), next, "no wall stays behind");
    assert_eq!(diverged_entries(&fx.live).len(), 1);
}

fn option(ed: &Editor, name: &str) -> i64 {
    let (base_head, base_stamp) = ed.model.ai_option_head().unwrap();
    ed.model
        .ai_option_add(&OptionRec {
            id: 0,
            set: "Entrance".into(),
            name: name.into(),
            base_head,
            base_stamp,
            envelope: "{}".into(),
            seed: 0,
            params: "{}".into(),
            generator: None,
            metrics: None,
            note: None,
            why: None,
            status: OptionStatus::Draft,
        })
        .unwrap()
}

fn opt_status(ed: &Editor, id: i64) -> (OptionStatus, Option<String>) {
    let r = ed.model.ai_option_get(id).unwrap().unwrap();
    (r.status, r.note)
}

/// Parts of two options on one merge card, then the second option on its own after the sync
/// the first Apply causes: each Apply is checked, each merged mark rides its own journal entry.
#[test]
fn merged_options_are_checked_like_any_draft() {
    let mut fx = fixture("merge", 2);
    let a = option(&fx.live, "A");
    let b = option(&fx.live, "B");
    resync(&fx);
    let (p, card, tr) = draft(&fx, vec![new_walls(&fx, &[20.0]), set_height(&fx, 1, 4.0)]);
    let note = Some("A with the taller back wall of B".to_string());
    let r = apply_verified(
        &mut fx.live,
        &p,
        Some((a, note.clone())),
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert_eq!(r, Ok(None));
    assert_eq!(opt_status(&fx.live, a), (OptionStatus::Merged, note));
    resync(&fx);
    let (p2, card2, tr2) = draft(&fx, vec![set_height(&fx, 0, 4.5)]);
    let r = apply_verified(
        &mut fx.live,
        &p2,
        Some((b, None)),
        &shown(&fx.base, &card2, tr2),
        &audit(),
        false,
    );
    assert_eq!(r, Ok(None));
    assert_eq!(opt_status(&fx.live, b).0, OptionStatus::Merged);
    fx.live.undo();
    assert_eq!(
        opt_status(&fx.live, b).0,
        OptionStatus::Draft,
        "undo reverts the second mark only"
    );
    assert_eq!(opt_status(&fx.live, a).0, OptionStatus::Merged);
}

#[test]
fn a_divergent_merge_leaves_the_option_unmerged() {
    let mut fx = fixture("merge-bad", 1);
    let a = option(&fx.live, "A");
    resync(&fx);
    let (_, card, tr) = draft(&fx, vec![new_walls(&fx, &[20.0])]);
    let (wrong, _, _) = draft(&fx, vec![new_walls(&fx, &[25.0])]);
    let s0 = state(&fx.live);
    let r = apply_verified(
        &mut fx.live,
        &wrong,
        Some((a, Some("x".into()))),
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert!(matches!(r, Err(AiError::Diverged(_))), "{r:?}");
    assert_eq!(state(&fx.live), s0);
    assert_eq!(
        opt_status(&fx.live, a),
        (OptionStatus::Draft, None),
        "the mark went back with the step"
    );
}

/// The person edits the model after the draft was frozen: Apply refuses before writing (the
/// session then takes a new copy and re-previews), even when the edit was undone again.
#[test]
fn an_edit_after_the_draft_refuses_apply() {
    let mut fx = fixture("stale", 1);
    let (p, card, tr) = draft(&fx, vec![set_height(&fx, 0, 5.0)]);
    fx.live
        .model
        .add_walls(&[spec(&fx.live, 40.0, 3.0)])
        .unwrap();
    fx.live.reload().unwrap();
    let s0 = state(&fx.live);
    let r = apply_verified(
        &mut fx.live,
        &p,
        None,
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert_eq!(r, Err(AiError::Stale));
    assert_eq!(state(&fx.live), s0, "nothing written");
    assert!((height(&fx.live, fx.walls[0]) - 3.0).abs() < 1e-9);

    let mut fx = fixture("stale-undo", 1);
    let (p, card, tr) = draft(&fx, vec![set_height(&fx, 0, 5.0)]);
    let next = next_wall(&fx.live);
    let w = spec(&fx.live, 40.0, 3.0);
    fx.live
        .run_op(crate::editor::OpFn(Arc::new(move |m: &mut Model| {
            m.add_walls(std::slice::from_ref(&w)).map(|_| ())
        })))
        .unwrap();
    fx.live.undo();
    assert_eq!(next_wall(&fx.live), next, "the edit is undone");
    let s0 = state(&fx.live);
    let r = apply_verified(
        &mut fx.live,
        &p,
        None,
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert_eq!(
        r,
        Err(AiError::Stale),
        "an edit and its undo still refuse: never applied blindly"
    );
    assert_eq!(state(&fx.live), s0);
    assert!(diverged_entries(&fx.live).is_empty());
}

#[test]
fn no_base_copy_refuses_before_writing() {
    let mut fx = fixture("nobase", 1);
    let (p, card, tr) = draft(&fx, vec![set_height(&fx, 0, 5.0)]);
    let gone = path_of("nobase", "missing");
    let s0 = state(&fx.live);
    let sh = Shown {
        base: &gone,
        diff: &card,
        truncated: tr.0,
        limit: LIMIT,
        scan: tr.1,
    };
    let r = apply_verified(&mut fx.live, &p, None, &sh, &audit(), false);
    assert!(matches!(r, Err(AiError::Diverged(_))), "{r:?}");
    assert_eq!(state(&fx.live), s0);
    assert_eq!(diverged_entries(&fx.live).len(), 1);
}

fn add_type_param(ed: &mut Editor, name: &str) {
    ed.model
        .add_param(&ParamSpec {
            name: name.into(),
            ptype: ParamType::Text,
            per_type: true,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        })
        .unwrap();
}

/// A type parameter set through a wall writes the wall's type: the card shows that type row
/// with every wall of the type, and the check of the honest Apply agrees with it.
#[test]
fn a_type_param_via_an_element_shows_the_type_and_applies() {
    let mut fx = fixture("type", 3);
    add_type_param(&mut fx.live, "Acoustic class");
    fx.live.reload().unwrap();
    resync(&fx);
    let wt: i64 = fx
        .live
        .model
        .sql()
        .query_row("SELECT wtype FROM wall WHERE id=?1", [fx.walls[0]], |r| {
            r.get(0)
        })
        .unwrap();
    let step = ModelStep::Edits(vec![Edit::ParamValue {
        param: "Acoustic class".into(),
        kind: "wall_type".into(),
        id: wt,
        value: Some(PVal::Text("B".into())),
    }]);
    let (p, mut card, tr) = draft(&fx, vec![step]);
    let key: ElKey = ("wall_type".into(), wt);
    assert!(
        card.iter().any(|e| e.key == key),
        "the type row is on the card: {card:?}"
    );
    assert!(
        !card.iter().any(|e| e.key.0 == "wall"),
        "no wall row changes"
    );
    assert_eq!(
        type_users(&fx.live.model, &key),
        Some(3),
        "every wall of the type"
    );
    assert_eq!(
        type_users(&fx.live.model, &("wall".into(), fx.walls[0])),
        None
    );
    attribute(&mut card, &PlanState::default(), &fx.live);
    let row = card.iter().find(|e| e.key == key).unwrap();
    assert_eq!(
        Some(row.label.clone()),
        type_row_label(&fx.live.model, &key),
        "the label counts the walls"
    );
    let r = apply_verified(
        &mut fx.live,
        &p,
        None,
        &shown(&fx.base, &card, tr),
        &audit(),
        false,
    );
    assert_eq!(r, Ok(None));
    let d = fx
        .live
        .model
        .param_by_name("Acoustic class")
        .unwrap()
        .unwrap();
    assert_eq!(
        fx.live.model.param_value_of(&d, "wall_type", wt).unwrap(),
        Some(PVal::Text("B".into()))
    );
}

fn row(key: (&str, i64), kind: RowKind, col: &str, after: &str) -> ElemDiff {
    ElemDiff {
        key: (key.0.to_string(), key.1),
        kind,
        item: None,
        level: None,
        label: String::new(),
        cells: vec![ddc_model::CellDiff {
            col: col.into(),
            before: None,
            after: Some(after.into()),
        }],
    }
}

#[test]
fn first_difference_names_what_differs() {
    let a = vec![row(("wall", 1), RowKind::Changed, "height", "5")];
    assert_eq!(first_difference(&a, &a), None);
    assert_eq!(
        first_difference(&a, &[]),
        Some(Divergence::Missing {
            key: ("wall".into(), 1),
            kind: RowKind::Changed
        })
    );
    let extra = vec![
        a[0].clone(),
        row(("wall", 2), RowKind::Created, "height", "3"),
    ];
    assert_eq!(
        first_difference(&a, &extra),
        Some(Divergence::Extra {
            key: ("wall".into(), 2),
            kind: RowKind::Created
        })
    );
    let other = vec![row(("wall", 1), RowKind::Changed, "height", "6")];
    assert_eq!(
        first_difference(&a, &other),
        Some(Divergence::Value {
            key: ("wall".into(), 1),
            col: "height".into()
        })
    );
    let gone = vec![row(("wall", 1), RowKind::Deleted, "height", "5")];
    assert!(matches!(
        first_difference(&a, &gone),
        Some(Divergence::Kind { .. })
    ));
}

const KEYS: &[&str] = &[
    "apply_verify.err.diverged",
    "apply_verify.rolled_back",
    "apply_verify.diff.missing",
    "apply_verify.diff.extra",
    "apply_verify.diff.kind",
    "apply_verify.diff.value",
    "apply_verify.diff.truncated",
    "apply_verify.diff.unreadable",
    "apply_verify.no_base",
    "apply_verify.take_back_failed",
    "apply_verify.kind.created",
    "apply_verify.kind.changed",
    "apply_verify.kind.deleted",
    "apply_verify.card.type_row",
];

/// Both languages are read explicitly: the global UI language is never switched here.
#[test]
fn messages_exist_in_en_and_ru() {
    for k in KEYS {
        let en = crate::tr_lang(false, k, &[]);
        let ru = crate::tr_lang(true, k, &[]);
        assert!(!en.is_empty() && en != *k, "{k} en");
        assert!(!ru.is_empty() && ru != *k, "{k} ru");
        assert_ne!(en, ru, "{k}: ru falls back to en");
    }
    let d = Divergence::Value {
        key: ("wall".into(), 7),
        col: "height".into(),
    };
    let (en, ru) = (d.text(false), d.text(true));
    assert!(
        en.contains("wall 7") && ru.contains("wall 7"),
        "{en} / {ru}"
    );
    assert_ne!(en, ru);
    assert_eq!(
        crate::ai::ui::logic::classify(&AiError::Diverged(en)),
        crate::ai::ui::logic::ErrKind::Diverged
    );
}

/// A card that lists only its first rows still has every later row compared on Apply: a draft
/// whose last wall differs is taken back, though that wall is not on the card's page.
#[test]
fn a_change_past_the_cards_page_is_caught() {
    let mut fx = fixture("beyond", 1);
    let xs = [20.0, 30.0, 40.0];
    let (_, _, _) = draft(&fx, vec![new_walls(&fx, &xs)]);
    // the card as a one-row page of the same draft
    let work = work_of(&fx.tag);
    let scratch = open_editor(&work, fx.live.tool.units).unwrap();
    let touched = scratch.model.changes_since(fx.live.model.change_head());
    let (raw, scan) = scratch.model.diff_scan(&fx.base, &touched, 0, 1).unwrap();
    drop(scratch);
    assert!(
        raw.truncated && raw.rows.len() == 1 && scan.total >= 3,
        "{scan:?}"
    );
    let card = group_diff(&raw);
    let (wrong, _, _) = draft(&fx, vec![new_walls(&fx, &[20.0, 30.0, 45.0])]);
    let sh = Shown {
        base: &fx.base,
        diff: &card,
        truncated: true,
        limit: 1,
        scan,
    };
    let s0 = state(&fx.live);
    let r = apply_verified(&mut fx.live, &wrong, None, &sh, &audit(), false);
    assert!(matches!(r, Err(AiError::Diverged(_))), "{r:?}");
    assert_eq!(state(&fx.live), s0, "taken back whole");
}

/// No plan size is refused: 700 000 new bodies in one step pass the size gate, the card holds one
/// page of them while all are counted, and Apply writes them with progress in parts within that one
/// step, all in one undo step.
#[test]
fn a_plan_of_700k_bodies_applies_whole_in_one_undo_step() {
    huge(700_000);
}

/// The plan of `total` new columns in one step, drafted and applied as the panel does.
fn huge(total: usize) {
    use crate::ai::validate::{plan_issues, IssueLevel, PlanSize};
    let mut fx = fixture("huge", 1);
    let shape = ddc_model::MemberShape::Rect { b: 0.2, h: 0.2 };
    let mt = fx
        .live
        .model
        .add_member_type("huge-C200", &shape, "Concrete")
        .unwrap();
    fx.live.reload().unwrap();
    resync(&fx);
    let level = fx.live.level;
    let col = |k: usize| ddc_model::ColumnSpec {
        level,
        top_level: None,
        member_type: mt,
        structural: false,
        at: ((k % 1000) as f64, (k / 1000) as f64),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let steps = vec![ModelStep::Columns {
        specs: (0..total).map(col).collect(),
        expect: vec![],
    }];
    let (p, card, tr) = draft(&fx, steps);
    assert!(
        tr.0 && card.len() <= LIMIT,
        "the card holds one page: {}",
        card.len()
    );
    assert!(tr.1.total >= total, "every row is counted: {:?}", tr.1);
    let size = PlanSize {
        touched: total,
        deleted: 0,
        created: total,
    };
    let gate = plan_issues(&[], size, crate::ai::validate::Target::Main, false);
    assert!(
        gate.iter().all(|i| i.level != IssueLevel::Block),
        "{gate:?}"
    );
    let top = fx.live.model.op_top().unwrap();
    let heard = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let h = heard.clone();
    let r = crate::ai::exec::with_progress(Box::new(move |x| h.borrow_mut().push(x)), || {
        apply_verified(
            &mut fx.live,
            &p,
            None,
            &shown(&fx.base, &card, tr),
            &audit(),
            false,
        )
    });
    assert_eq!(r, Ok(None));
    let n: i64 = fx
        .live
        .model
        .sql()
        .query_row("SELECT count(*) FROM col", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n as usize, total, "the model holds every body of the plan");
    assert_eq!(fx.live.model.op_top().unwrap(), top + 1, "one undo step");
    let parts = heard.borrow();
    assert!(
        parts.len() >= total / crate::ai::exec::APPLY_PART,
        "one step reports in parts: {}",
        parts.len()
    );
    assert!(
        parts.windows(2).all(|w| w[0].rows <= w[1].rows),
        "{parts:?}"
    );
    assert!(parts.iter().all(|x| x.steps == 1 && x.step == 1));
    let last = parts[parts.len() - 1];
    assert!(last.last && last.rows >= total, "{last:?}");
}

/// An Apply on a worker is heard part by part while it writes, so the window can show the rows
/// grow; the model comes back with the plan in it whole, in one undo step.
#[test]
fn an_apply_on_a_worker_reports_its_parts_while_it_writes() {
    use crate::ai::exec::APPLY_PART;
    // at least two full parts before the last
    let total = 2 * APPLY_PART + 1;
    let mut fx = fixture("worker", 1);
    let shape = ddc_model::MemberShape::Rect { b: 0.2, h: 0.2 };
    let mt = fx
        .live
        .model
        .add_member_type("worker-C200", &shape, "Concrete")
        .unwrap();
    fx.live.reload().unwrap();
    resync(&fx);
    let level = fx.live.level;
    let col = |k: usize| ddc_model::ColumnSpec {
        level,
        top_level: None,
        member_type: mt,
        structural: false,
        at: ((k % 1000) as f64, (k / 1000) as f64),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    let steps = vec![ModelStep::Columns {
        specs: (0..total).map(col).collect(),
        expect: vec![],
    }];
    let (p, card, tr) = draft(&fx, steps);
    let top = fx.live.model.op_top().unwrap();
    let base = fx.base.clone();
    let verify: Check<'static> =
        Box::new(move |m: &Model, since: u64| check(m, &shown(&base, &card, tr), since));
    let (pending, w) = begin(
        &mut fx.live,
        &p,
        None,
        None,
        &fx.base.clone(),
        verify,
        &audit(),
        false,
    )
    .unwrap();
    let mut job =
        crate::ai::apply_job::spawn(&mut fx.live, w).unwrap_or_else(|_| panic!("no worker"));
    let mut heard_running = 0;
    let (w, done) = loop {
        if let Some(x) = job.poll(&mut fx.live) {
            break x;
        }
        // heard before the write was known to be done
        heard_running = job.parts.iter().filter(|x| !x.last).count();
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(
        heard_running >= 2,
        "parts heard while the Apply wrote: {heard_running} of {:?}",
        job.parts
    );
    let r = finish(&mut fx.live, pending, &w, done, &p, &audit(), false);
    assert_eq!(r, Ok(None));
    let n: i64 = fx
        .live
        .model
        .sql()
        .query_row("SELECT count(*) FROM col", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        n as usize, total,
        "the model came back with every body of the plan"
    );
    assert_eq!(fx.live.model.op_top().unwrap(), top + 1, "one undo step");
    let last = job.parts[job.parts.len() - 1];
    assert!(last.last && last.rows >= total, "{last:?}");
}

/// Polls a worker to its end; a worker that never hands the model back fails the test.
fn finish_job(fx: &mut Fx, mut job: crate::ai::apply_job::Handle) -> (Write<'static>, Written) {
    let t = std::time::Instant::now();
    loop {
        if let Some(x) = job.poll(&mut fx.live) {
            return x;
        }
        assert!(
            t.elapsed().as_secs() < 120,
            "the model was never handed back"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// What stops a write after its first rows are in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stop {
    Refused,
    Panics,
    Unstarted,
    CheckPanics,
}

fn stopped_worker(stop: Stop) {
    let mut fx = fixture(&format!("stop_{stop:?}"), 1);
    let (p, card, tr) = draft(&fx, vec![new_walls(&fx, &[100.0, 110.0])]);
    let before = state(&fx.live);
    let base = fx.base.clone();
    let verify: Check<'static> = Box::new(move |m: &Model, since: u64| {
        assert!(stop != Stop::CheckPanics, "injected");
        check(m, &shown(&base, &card, tr), since)
    });
    let (pending, mut w) = begin(
        &mut fx.live,
        &p,
        None,
        None,
        &fx.base.clone(),
        verify,
        &audit(),
        false,
    )
    .unwrap();
    // the plan's own write runs first, so the rows are there when it stops
    let op = w.op.clone();
    if matches!(stop, Stop::Refused | Stop::Panics) {
        w.op = crate::editor::OpFn(Arc::new(move |m: &mut Model| {
            let n = m.op_top()?;
            (op.0)(m)?;
            assert!(m.op_top()? > n, "half of the write is in");
            if stop == Stop::Panics {
                panic!("injected");
            }
            Err(ddc_model::Error::Invalid("halfway".into()))
        }));
    }
    if stop == Stop::Unstarted {
        crate::jobs::inject_panic("ai-apply");
    }
    let job = crate::ai::apply_job::spawn(&mut fx.live, w).unwrap_or_else(|_| panic!("no worker"));
    assert!(crate::ai::apply_job::away());
    let (w, done) = finish_job(&mut fx, job);
    assert!(!crate::ai::apply_job::away());
    let r = finish(&mut fx.live, pending, &w, done, &p, &audit(), false);
    assert!(r.is_err(), "{stop:?}: {r:?}");
    assert_eq!(state(&fx.live), before, "{stop:?}: the model is as it was");
    // the model that came back is whole: the same Apply goes through
    if stop != Stop::CheckPanics {
        let (p, card, tr) = draft(&fx, vec![new_walls(&fx, &[100.0, 110.0])]);
        let r = apply_verified(
            &mut fx.live,
            &p,
            None,
            &shown(&fx.base, &card, tr),
            &audit(),
            false,
        );
        assert_eq!(r, Ok(None), "{stop:?}");
    }
}

#[test]
fn a_worker_that_fails_halfway_hands_the_model_back_unchanged() {
    stopped_worker(Stop::Refused);
}

#[test]
fn a_worker_that_panics_halfway_hands_the_model_back_unchanged() {
    stopped_worker(Stop::Panics);
}

#[test]
fn a_worker_that_panics_at_its_start_hands_the_model_back() {
    stopped_worker(Stop::Unstarted);
}

#[test]
fn a_check_that_panics_on_the_worker_takes_the_write_back() {
    stopped_worker(Stop::CheckPanics);
}

#[test]
fn a_check_that_panics_is_taken_back_and_says_where_and_why() {
    let mut fx = fixture("panic_check", 2);
    let (p, _, _) = draft(&fx, vec![set_height(&fx, 0, 5.0)]);
    let s0 = state(&fx.live);
    let check: Check<'_> =
        Box::new(|_: &Model, _: u64| -> Result<(), Divergence> { panic!("row 7 vanished") });
    let (pending, w) = begin(
        &mut fx.live,
        &p,
        None,
        None,
        &fx.base,
        check,
        &audit(),
        false,
    )
    .unwrap();
    let done = w.run(&mut fx.live.model);
    let msg = match finish(&mut fx.live, pending, &w, done, &p, &audit(), false) {
        Err(AiError::Diverged(m)) => m,
        other => panic!("not taken back: {other:?}"),
    };
    assert!(
        msg.contains("internal error in the apply check: row 7 vanished"),
        "{msg}"
    );
    assert_eq!(state(&fx.live), s0, "the write is taken back");
}
