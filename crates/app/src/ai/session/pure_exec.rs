// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A `Core` on the caller's thread: tool calls without a worker, a provider or a window. The
//! contract tests run the same call here, over the wire and in the dialog and compare results.

use super::{open_core, src_kind, CallCx, CancelToken, Conversation, Core, SessionCfg, SourceCopy, ToolOutcome, ViewCtx, WorkerInit};
use crate::ai::exec;
use crate::ai::plan::CompiledPlan;
use crate::ai::AiError;
use crate::editor::Editor;
use ddc_ai::Mode;
use ddc_model::ValueSrc;
use serde_json::Value as J;
use std::path::Path;
use std::sync::{mpsc, Arc, OnceLock};

pub struct PureRun {
    core: Core,
    head: u64,
    /// Tools that show pictures may be called.
    sees: bool,
    // the core sends to these until it is dropped; the conversation is not used
    _conv: Conversation,
    from: mpsc::Receiver<super::FromWorker>,
    _to: mpsc::Sender<super::ToWorker>,
}

impl PureRun {
    /// A copy of the project file `base` at change head `head` (`Model::change_head`).
    pub fn open(cfg: SessionCfg, base: &Path, head: u64, view: ViewCtx) -> Result<PureRun, AiError> {
        let (to, rx) = mpsc::channel();
        let (tx, from) = mpsc::channel();
        let init = WorkerInit {
            cfg,
            source: SourceCopy::File(base.to_path_buf()),
            head,
            view,
            rx,
            tx,
            cancel: CancelToken::new(),
            stop: CancelToken::new(),
            live: Default::default(),
            wake: Arc::new(OnceLock::new()),
            memory: false,
            tools_now: Default::default(),
        };
        let (mut core, conv) = open_core(init)?;
        // a file run takes an undo back on the copy it is saved from; it has no redo
        core.hist_open = true;
        core.windowless = true;
        Ok(PureRun {
            core,
            head,
            sees: false,
            _conv: conv,
            from,
            _to: to,
        })
    }

    /// One catalog call as the chat makes it: a write becomes an item on the scratch copy.
    pub fn call(&mut self, name: &str, args: &J) -> ToolOutcome {
        let cancel = CancelToken::new();
        let cx = CallCx {
            mode: Mode::Propose,
            cancel: &cancel,
            actor: "pure",
            lang: self.core.lang,
        };
        self.core.call_tool(name, args, &cx, self.sees)
    }

    /// The steps of every item so far, as the card's Apply would run them.
    pub fn compiled(&self) -> CompiledPlan {
        self.core.plan.compiled(self.head)
    }

    /// Runs the compiled steps on `ed` and records `origin`, with the kind of this plan, on the
    /// values they change: what the card's Apply does.
    pub fn apply(&self, ed: &mut Editor, origin: &ValueSrc) -> Result<(), AiError> {
        let src = ValueSrc { kind: src_kind(&self.core.plan.items), ..origin.clone() };
        exec::apply_merge_verified_src(ed, &self.compiled(), None, Some(src), &mut |_, _| Ok(())).map(|_| ())
    }

    /// The pictures the calls placed under the plan.
    pub fn placed(&self) -> Vec<Arc<crate::ai::place_underlay::Placed>> {
        self.core.placed.clone()
    }

    pub fn items(&self) -> usize {
        self.core.plan.items.len()
    }

    /// Titles of the items so far, in card order.
    pub fn titles(&self) -> Vec<String> {
        self.core.plan.items.iter().map(|i| i.title.clone()).collect()
    }

    /// `text` with the refs of queued elements as the ids they have once applied.
    pub fn real_refs(&self, text: &str) -> String {
        if let Ok(mut v) = serde_json::from_str::<J>(text) {
            if crate::ai::said::real_refs(&mut v, &self.core.plan.slots) {
                return v.to_string();
            }
        }
        text.to_string()
    }

    /// Whether a call since the last ask offered the person a file (export, save): nobody is
    /// here to take the offer.
    pub fn take_offer(&mut self) -> bool {
        use super::FromWorker as F;
        let offers = |m: F| matches!(m, F::ExportOffer { .. } | F::DwgOffer { .. } | F::FamilyExportOffer { .. } | F::SaveOffer { .. } | F::DocsOffer { .. });
        self.from.try_iter().map(offers).fold(false, |a, b| a | b)
    }

    /// The undo the last call accepted, once.
    pub fn take_history_ask(&mut self) -> Option<crate::ai::history::Ask> {
        self.core.hist_ask.take()
    }
}

impl PureRun {
    /// The files the calls see, as the chat's attachments.
    pub fn set_attachments(&mut self, files: Vec<Arc<crate::ai::attach::AttachData>>) {
        self.core.attachments = files;
    }
}

#[cfg(any(test, feature = "gui"))]
impl PureRun {
    /// A scratch copy of `ed`'s project, as a unit test or a UI shot script calls catalog tools on it.
    pub fn of_editor(ed: &crate::editor::Editor, tag: &str) -> PureRun {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        // tests with one tag run at the same time: each run needs its own file
        static RUNS: AtomicU64 = AtomicU64::new(0);
        let n = RUNS.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ddc-pure-{tag}-{}-{n}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&path);
        ed.model.snapshot_to(&path).expect("snapshot");
        let cfg = SessionCfg {
            provider: ddc_ai::fake::ScriptedProvider::new(vec![]),
            profile: ddc_ai::fake::profile(),
            limits: ddc_ai::Limits::default(),
            session: format!("pure-{tag}"),
            allow_snapshots: Arc::new(AtomicBool::new(false)),
            extra_generators: vec![],
            extra_rules: vec![],
            keep_text: false,
            confirm_ttl: super::CONFIRM_TTL,
            target: ddc_ai::catalog::Target::Main,
            auto_replan: false,
        };
        let view = ViewCtx { view: "plan".to_string(), level: ed.level, ..ViewCtx::default() };
        let mut run = PureRun::open(cfg, &path, ed.model.change_head(), view).expect("pure run");
        // the caller stands for the chat window, which has a screen
        run.core.windowless = false;
        run
    }

    /// The calls may return pictures, as to a model the person allowed to see them.
    pub(crate) fn allow_pictures(&mut self) {
        self.sees = true;
        self.core.images = true;
        self.core.allow_snapshots.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
impl PureRun {
    /// The issue drafts the calls so far sent to the window.
    pub fn issue_drafts(&self) -> Vec<ddc_model::Topic> {
        self.from
            .try_iter()
            .filter_map(|m| match m {
                super::FromWorker::IssueDraft(t) => Some(*t),
                _ => None,
            })
            .collect()
    }

    /// Everything the calls so far sent to the window, in order.
    pub fn sent(&self) -> Vec<super::FromWorker> {
        self.from.try_iter().collect()
    }

    pub fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

#[cfg(test)]
#[path = "paged_checks_tests.rs"]
mod paged_checks_tests;

#[cfg(test)]
#[path = "geo_receipt_tests.rs"]
mod geo_receipt_tests;

#[cfg(test)]
#[path = "refusal_contract_tests.rs"]
mod refusal_contract_tests;

#[cfg(test)]
#[path = "own_contract_tests.rs"]
mod own_contract_tests;

#[cfg(test)]
#[path = "stopped_call_tests.rs"]
mod stopped_call_tests;

#[cfg(test)]
#[path = "universal_edit_tests.rs"]
mod universal_edit_tests;

#[cfg(test)]
#[path = "comp_host_tests.rs"]
mod comp_host_tests;

#[cfg(test)]
#[path = "probe_safety_tests.rs"]
mod probe_safety_tests;

#[cfg(test)]
#[path = "edit_gaps_tests.rs"]
mod edit_gaps_tests;
#[cfg(test)]
#[path = "doc_edit_tests.rs"]
mod doc_edit_tests;

#[cfg(test)]
#[path = "create_type_v1_tests.rs"]
mod create_type_v1_tests;

#[cfg(test)]
#[path = "read_args_tests.rs"]
mod read_args_tests;

#[cfg(test)]
#[path = "create_rest_tests.rs"]
mod create_rest_tests;

#[cfg(test)]
#[path = "create_leader_tests.rs"]
mod create_leader_tests;

#[cfg(test)]
#[path = "drawing_words_tests.rs"]
mod drawing_words_tests;

#[cfg(test)]
#[path = "plan_compare_tests.rs"]
mod plan_compare_tests;

#[cfg(test)]
#[path = "create_dim_tests.rs"]
mod create_dim_tests;

#[cfg(test)]
#[path = "create_dormer_tests.rs"]
mod create_dormer_tests;

#[cfg(test)]
#[path = "create_region_tests.rs"]
mod create_region_tests;
