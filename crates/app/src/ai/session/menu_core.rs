// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Generator commands from the app's own windows (rules window, quick generator). The chat and
//! outside agents have no way in: their calls are checked against the AI catalog, which holds
//! none of these names.

use super::*;

/// One command a window sends; the answer goes back on `reply`.
pub struct MenuCall {
    /// Names the draft in the review card.
    pub window: &'static str,
    pub name: String,
    pub args: J,
    pub reply: std::sync::mpsc::Sender<ToolOutcome>,
}

impl Core {
    pub(super) fn on_menu(&mut self, call: MenuCall) {
        let out = self.menu_outcome(call.window, &call.name, &call.args);
        let _ = call.reply.send(out);
        self.send(FromWorker::McpDone);
    }

    /// Checks a menu command and runs it into the window's draft; only Apply writes the model.
    pub(crate) fn menu_outcome(&mut self, window: &str, name: &str, args: &J) -> ToolOutcome {
        let found = catalog::find_menu(name).zip(menu_handlers().find(|h| h.0 == name));
        let Some((spec, &(_, run))) = found else {
            return CmdError::from_text(&format!("unknown menu command: {name}")).outcome();
        };
        if let Err(e) = catalog::validate(spec, args) {
            return CmdError::from_text(&e).outcome();
        }
        let actor = format!("{ACTOR_PREFIX}{window}");
        if self.group_open(&actor) {
            return mcp_core::busy_because("changeset_open");
        }
        self.draft_of_window(&actor);
        self.draft_write_by(&actor, |c, cx| c.run_tool(spec.name, args, cx, true, run))
    }
}
