// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A `Core` on the caller's thread: tool calls without a worker, a provider or a window. The
//! contract tests run the same call here, over the wire and in the dialog and compare results.

use super::{open_core, CallCx, CancelToken, Conversation, Core, SessionCfg, SourceCopy, ToolOutcome, ViewCtx, WorkerInit};
use crate::ai::plan::CompiledPlan;
use crate::ai::AiError;
use ddc_ai::Mode;
use serde_json::Value as J;
use std::path::Path;
use std::sync::{mpsc, Arc, OnceLock};

pub struct PureRun {
    core: Core,
    head: u64,
    // the core sends to these until it is dropped; the conversation is not used
    _conv: Conversation,
    _from: mpsc::Receiver<super::FromWorker>,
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
        };
        let (core, conv) = open_core(init)?;
        Ok(PureRun {
            core,
            head,
            _conv: conv,
            _from: from,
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
        self.core.call_tool(name, args, &cx, false)
    }

    /// The steps of every item so far, as the card's Apply would run them.
    pub fn compiled(&self) -> CompiledPlan {
        self.core.plan.compiled(self.head)
    }

    pub fn items(&self) -> usize {
        self.core.plan.items.len()
    }
}

#[cfg(test)]
impl PureRun {
    /// A scratch copy of `ed`'s project, as a unit test calls catalog tools on it.
    pub fn of_editor(ed: &crate::editor::Editor, tag: &str) -> PureRun {
        use std::sync::atomic::AtomicBool;
        let path = std::env::temp_dir().join(format!("ddc-pure-{tag}-{}.ddc", std::process::id()));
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
        PureRun::open(cfg, &path, ed.model.change_head(), view).expect("pure run")
    }

    /// Cheap fingerprint of the scratch copy: plan items and the change head.
    pub fn fast(&self) -> (usize, u64) {
        (self.core.plan.items.len(), self.core.ed.model.change_head())
    }

    /// Content hash and the count of integrity problems of the scratch copy (slow).
    pub fn deep(&self) -> (u64, usize) {
        let m = &self.core.ed.model;
        let issues = m.check_integrity().expect("integrity check").len();
        // content_hash leaves out view and preference keys by design; a refused call must not
        // write those either, so the whole meta table is read as well. A failed read panics:
        // an empty hash on both sides would let the sweep pass blind.
        let mut meta = String::new();
        let mut st = m.sql().prepare("SELECT key, value FROM meta ORDER BY key").expect("meta read");
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, rusqlite::types::Value>(1)?)))
            .expect("meta read");
        for row in rows {
            let (k, v) = row.expect("meta row");
            meta.push_str(&format!("{k}={v:?};"));
        }
        let content = m.content_hash().expect("content hash");
        let fnv = meta.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        (content.rotate_left(17) ^ fnv, issues)
    }
}

#[cfg(test)]
#[path = "paged_checks_tests.rs"]
mod paged_checks_tests;
