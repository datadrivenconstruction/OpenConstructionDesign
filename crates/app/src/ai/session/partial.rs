// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The ghost that grows while a turn runs. After a tool call moved the scratch copy, the worker
//! harvests only the elements touched since its last snapshot and sends them on; an element
//! touched again, a new copy or a published card makes the next snapshot a full one. Snapshots
//! are bounded in rate and in shaped elements; the card the turn ends with replaces them.

use super::{AiError, Core, FromWorker, DIFF_LIMIT};
use crate::ai::{plan, preview, rows};
use ddc_model::ElKey;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use web_time::{Duration, Instant};

/// Least time between two snapshots: a few per second keep the view live and the worker free.
const GAP_MS: u64 = 250;
static GAP: AtomicU64 = AtomicU64::new(GAP_MS);

/// Tests set 0 to see every step; the default is `GAP_MS`.
#[doc(hidden)]
pub fn set_gap_ms(ms: u64) {
    GAP.store(ms, Ordering::Relaxed);
}

fn gap() -> Duration {
    Duration::from_millis(GAP.load(Ordering::Relaxed))
}

fn is_element(e: &plan::ElemDiff) -> bool {
    rows::ELEMENT_TABLES.contains(&e.key.0.as_str())
}

/// What the element looks like against the base: a step that replays the plan rewrites rows
/// without changing them.
fn look(e: &plan::ElemDiff) -> u64 {
    let mut h = DefaultHasher::new();
    format!("{:?}{:?}", e.kind, e.cells).hash(&mut h);
    h.finish()
}

/// The elements of `diff` not on show yet; `None` when one on show changed or went away, so
/// the ghost has to be drawn again whole.
fn new_since(
    shown: &HashMap<ElKey, u64>,
    touched: &ddc_model::Changes,
    diff: Vec<plan::ElemDiff>,
) -> Option<Vec<plan::ElemDiff>> {
    let mut fresh = Vec::new();
    let mut seen: HashSet<&ElKey> = HashSet::new();
    for e in &diff {
        if !is_element(e) {
            continue;
        }
        seen.insert(&e.key);
        match shown.get(&e.key) {
            None => fresh.push(e.clone()),
            Some(h) if *h == look(e) => {}
            Some(_) => return None,
        }
    }
    let gone = touched.rows.iter().any(|(t, ids)| {
        rows::ELEMENT_TABLES.contains(&t.as_str())
            && ids.iter().any(|id| {
                let k = (t.clone(), *id);
                shown.contains_key(&k) && !seen.contains(&k)
            })
    });
    (!gone).then_some(fresh)
}

/// One message of the growing ghost.
#[derive(Clone, Debug)]
pub enum PartialMsg {
    /// What the steps since the last snapshot added; `reset`: the whole draft, the shown ghost
    /// is replaced.
    Delta {
        turn: u64,
        seq: u32,
        reset: bool,
        set: Arc<preview::PreviewSet>,
    },
    /// The turn is over: the card (or nothing) is the truth again.
    End { turn: u64 },
}

/// Worker state of the growing ghost; off between turns.
#[derive(Default)]
pub(crate) struct Partial {
    on: bool,
    turn: u64,
    seq: u32,
    /// Change head of the copy at the last snapshot, and the copy it belongs to.
    head: u64,
    copy_head: u64,
    reset: bool,
    /// Every element on show with the look it was drawn with.
    shown: HashMap<ElKey, u64>,
    shaped: usize,
    last: Option<Instant>,
}

type ShapedAt = (u64, u64, i64, usize);

/// The shapes built last with the draft, level, cap and elements they were built for.
#[derive(Default)]
pub(crate) struct Shapes {
    last: Option<(
        ShapedAt,
        Vec<(ElKey, ddc_model::RowKind)>,
        preview::PreviewSet,
    )>,
    pub(crate) built: usize,
}

impl Partial {
    /// A card on show starts the turn with a full snapshot: its elements may change.
    pub(crate) fn begin(&mut self, head: u64, copy_head: u64, card: bool) {
        *self = Partial {
            on: true,
            turn: self.turn + 1,
            head,
            copy_head,
            reset: card,
            ..Partial::default()
        };
    }

    /// The worker drew a card: the next snapshot starts again from the whole draft.
    pub(crate) fn note_card(&mut self) {
        if self.on {
            self.reset = true;
            self.last = None;
        }
    }
}

impl Core {
    pub(super) fn partial_begin(&mut self) {
        let head = self.ed.model.change_head();
        let card = self.published;
        self.partial.begin(head, self.copy_head, card);
    }

    /// After the turn's own card went out.
    pub(super) fn partial_end(&mut self) {
        if !self.partial.on {
            return;
        }
        self.partial.on = false;
        let turn = self.partial.turn;
        self.send(FromWorker::Partial(PartialMsg::End { turn }));
    }

    /// Between tool calls: a snapshot when the copy moved and the last one is old enough.
    pub(super) fn partial_tick(&mut self, cancelled: bool) {
        let p = &self.partial;
        if !p.on || cancelled || self.quiet || self.broken {
            return;
        }
        let head = self.ed.model.change_head();
        if head == p.head && p.copy_head == self.copy_head {
            return;
        }
        if p.last.is_some_and(|t| t.elapsed() < gap()) {
            return;
        }
        let _s = ddc_model::perf::span("draft.partial");
        let mut reset = p.reset || p.copy_head != self.copy_head;
        let mut diff = None;
        if !reset {
            let touched = self.ed.model.changes_since(p.head);
            diff = (!touched.all)
                .then(|| self.partial_diff(&touched))
                .flatten()
                .and_then(|d| new_since(&self.partial.shown, &touched, d));
            reset = diff.is_none();
        }
        if reset {
            let touched = self.ed.model.changes_since(self.copy_head);
            diff = self.partial_diff(&touched);
            self.partial.shown.clear();
            self.partial.shaped = 0;
        }
        let Some(diff) = diff else {
            return;
        };
        let cap = preview::max_elements().saturating_sub(self.partial.shaped);
        let Ok(set) = self.shapes_of(&diff, cap) else {
            return;
        };
        let p = &mut self.partial;
        p.head = head;
        p.copy_head = self.copy_head;
        p.reset = false;
        p.last = Some(Instant::now());
        p.shaped += set.kinds.len();
        p.shown.extend(
            diff.iter()
                .filter(|e| is_element(e))
                .map(|e| (e.key.clone(), look(e))),
        );
        if set.kinds.is_empty() && set.omitted == 0 && !reset {
            return;
        }
        let (turn, seq) = (p.turn, p.seq);
        p.seq += 1;
        self.send(FromWorker::Partial(PartialMsg::Delta {
            turn,
            seq,
            reset,
            set: Arc::new(set),
        }));
    }

    fn partial_diff(&self, touched: &ddc_model::Changes) -> Option<Vec<plan::ElemDiff>> {
        let raw = self
            .ed
            .model
            .diff_from(self.copies.base(), touched, DIFF_LIMIT)
            .ok()?;
        Some(plan::split_reused(
            plan::group_diff(&raw),
            &plan::reused_ids(&self.plan),
        ))
    }

    /// The shapes of `diff`, at most `cap` of them; built here, never on the UI thread, and once
    /// for the same elements of the same draft.
    pub(super) fn shapes_of(
        &mut self,
        diff: &[plan::ElemDiff],
        cap: usize,
    ) -> Result<preview::PreviewSet, AiError> {
        let mut elems: Vec<_> = diff
            .iter()
            .filter(|e| is_element(e))
            .map(|e| (e.key.clone(), e.kind))
            .collect();
        if cap >= elems.len() {
            elems.sort_by(|a, b| a.0.cmp(&b.0));
        }
        let at = (
            self.ed.model.change_head(),
            self.copy_head,
            self.ed.level,
            cap.min(elems.len()),
        );
        if let Some(s) = self
            .shapes
            .last
            .as_ref()
            .filter(|s| s.0 == at && s.1 == elems)
        {
            return Ok(s.2.again());
        }
        // the base is read only for what the plan changes or deletes: a plan that only creates
        // does not open it
        let old = elems.iter().any(|e| e.1 != ddc_model::RowKind::Created);
        if old && self.before.is_none() {
            let _b = ddc_model::perf::span("draft.view.before");
            self.before = Some(super::open_editor(self.copies.base(), self.view.units)?);
        }
        let before = if old { self.before.as_mut() } else { None };
        let set = preview::build_capped(&mut self.ed, before, diff, cap);
        self.shapes.built += 1;
        self.shapes.last = Some((at, elems, set.clone()));
        Ok(set)
    }
}
