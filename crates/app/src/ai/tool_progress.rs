// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's tool calls report through the shared progress reporter, as a file job does:
//! the worker enters the tool's stage when a call starts and leaves it when the call ends; a
//! tool that counts its work (sheets, levels, elements) counts into [`current`]. The status bar
//! and the task card show a call that runs past the calm delay; Cancel stops the turn.

use std::sync::{Arc, Mutex};

use crate::jobs::{JobView, Progress, Watch};
use crate::shell::EditorApp;

pub const STAGES: &[&str] = &["job.stage.ai_tool"];

/// The call running now, shared by a session's worker and its UI side.
pub type Slot = Arc<Mutex<Option<Watch>>>;

/// A tool call starts on the worker: the reporter it may count into.
pub fn begin(slot: &Slot, tool: &str) -> Arc<Progress> {
    let p = Progress::new();
    p.phase("job.stage.ai_tool", 0.0, 1.0);
    p.set_detail(tool);
    if let Ok(mut g) = slot.lock() {
        *g = Some(Watch::new("job.title.ai", p.clone()));
    }
    p
}

/// The call is over: nothing shows any more.
pub fn end(slot: &Slot) {
    if let Ok(mut g) = slot.lock() {
        *g = None;
    }
}

/// The reporter of the running call, for a tool that counts its work.
pub fn current(slot: &Slot) -> Option<Arc<Progress>> {
    slot.lock().ok()?.as_ref().map(|w| w.ctl.clone())
}

/// The running call of `slot` as the task card shows it, the tool named in the interface language.
pub fn view_of(slot: &Slot) -> Option<JobView> {
    let mut v = slot.lock().ok()?.as_ref().map(|w| w.view(STAGES, None))?;
    let key = super::ui::logic::tool_key(&v.detail);
    let name = crate::tr(&key, &[]);
    if name != key {
        v.detail = name;
    }
    Some(v)
}

/// The call of the open session, for the status bar and the task card.
pub fn view(_a: &EditorApp) -> Option<JobView> {
    super::session::with_session(|s| s.as_ref().and_then(|u| view_of(&u.tools_now)))
}

/// Cancel on the card: the call stops at its next check and the turn ends with it.
pub fn cancel(_a: &mut EditorApp) {
    super::session::with_session(|s| {
        if let Some(u) = s.as_ref() {
            if let Some(p) = current(&u.tools_now) {
                p.cancel();
            }
            u.cancel();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_call_shows_while_it_runs_and_counts_on_the_shared_reporter() {
        let slot = Slot::default();
        assert!(view_of(&slot).is_none(), "no call: nothing shows");
        let p = begin(&slot, "create_drawing_set");
        p.set_total(12);
        p.set(3);
        let v = view_of(&slot).expect("the running call shows");
        assert_eq!((v.title, v.stage), ("job.title.ai", "job.stage.ai_tool"));
        assert_eq!(v.counts, (3, 12));
        assert!(v.cancellable && !v.detail.is_empty());
        assert!(current(&slot).is_some_and(|c| Arc::ptr_eq(&c, &p)));
        end(&slot);
        assert!(view_of(&slot).is_none() && current(&slot).is_none());
    }
}
