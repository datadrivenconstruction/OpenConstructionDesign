// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How much the assistant asks before it acts: one setting per person (`Prefs`), a project may
//! override it (`ai_policy`). The level steers the prompt, and in code the confirm gate of a plan
//! and the one retry of a reply that only asks.

use super::session::UiSession;
use super::validate::{self, Confirm, PlanCaps, PlanSize};
use crate::editor::Editor;
use ddc_model::Model;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AskLevel {
    /// No questions: defaults, assumptions listed, the plan applied without a confirm step.
    JustDo,
    /// Asks only for a required value without a safe default; confirms deleting or large plans.
    #[default]
    Balanced,
    /// Asks about ambiguities first; every plan waits for the person's Apply.
    AskMore,
}

/// The project's override in its `ai_policy`; an empty value means none.
pub const PROJECT_KEY: &str = "ai.ask_level";

/// Sent once in "Just do it" after a reply that only asked: the next turn builds.
pub const DECIDE_TEXT: &str = "Do not ask: decide every open point with a sensible default now, build the change, and list each assumption in your summary.";

impl AskLevel {
    pub const ALL: [AskLevel; 3] = [AskLevel::JustDo, AskLevel::Balanced, AskLevel::AskMore];

    pub fn key(self) -> &'static str {
        match self {
            AskLevel::JustDo => "just_do",
            AskLevel::Balanced => "balanced",
            AskLevel::AskMore => "ask_more",
        }
    }

    /// `just_do`, `balanced`, `ask_more` (also with `-`, any case); anything else is none.
    pub fn parse(s: &str) -> Option<AskLevel> {
        let k = s.trim().to_ascii_lowercase().replace('-', "_");
        AskLevel::ALL.into_iter().find(|l| l.key() == k)
    }

    pub fn label_key(self) -> &'static str {
        match self {
            AskLevel::JustDo => "ai.ask.just_do",
            AskLevel::Balanced => "ai.ask.balanced",
            AskLevel::AskMore => "ai.ask.ask_more",
        }
    }

    pub fn tip_key(self) -> &'static str {
        match self {
            AskLevel::JustDo => "ai.ask.just_do_tip",
            AskLevel::Balanced => "ai.ask.balanced_tip",
            AskLevel::AskMore => "ai.ask.ask_more_tip",
        }
    }

    /// The line the system prompt carries for this level.
    pub fn directive(self) -> &'static str {
        match self {
            AskLevel::JustDo => "Interaction level: just do it. Ask no clarifying questions: choose a sensible default for every open point, build the change, and list each assumption in your summary. The program applies the plan without a confirm step.",
            AskLevel::Balanced => "Interaction level: balanced. Ask only when a required value is missing and has no safe default; otherwise choose a default and name it. The program asks the person to confirm only plans that delete or change a lot.",
            AskLevel::AskMore => "Interaction level: ask more. Before building, ask about every ambiguity (sizes, positions, types, scope) in one short list of questions. The program always shows the plan and waits for the person's confirm.",
        }
    }

    /// Whether a plan of `size` under `confirm` waits for the person's Apply. A large plan waits
    /// at every level: its switch is the person's own ("Allow large"), as in the command line.
    pub fn waits(self, confirm: Confirm, size: PlanSize) -> bool {
        match self {
            AskLevel::AskMore => true,
            AskLevel::Balanced => confirm == Confirm::AllowLarge || size.deleted > 0,
            AskLevel::JustDo => confirm == Confirm::AllowLarge,
        }
    }
}

/// The project's override, if it has one.
pub fn of_project(m: &Model) -> Option<AskLevel> {
    m.ai_policy(PROJECT_KEY)
        .ok()
        .flatten()
        .and_then(|v| AskLevel::parse(&v))
}

/// Sets (`Some`) or clears (`None`) the project's override.
pub fn set_project(m: &Model, l: Option<AskLevel>) -> Result<(), ddc_model::Error> {
    m.set_ai_policy(PROJECT_KEY, l.map_or("", AskLevel::key))
}

/// The level in force: the project's override, else the person's own.
pub fn resolve(user: AskLevel, m: &Model) -> AskLevel {
    of_project(m).unwrap_or(user)
}

/// A reply that only asks: it ends on a question mark (Latin, Arabic or full-width) or offers
/// the choices block of open questions.
pub fn only_asks(text: &str) -> bool {
    let t = text
        .trim_end()
        .trim_end_matches(['*', '_', ')', '"', '\u{bb}', '\u{201d}']);
    t.ends_with(['?', '\u{61f}', '\u{ff1f}']) || text.contains("```choices")
}

/// Whether the turn just ended should be followed by one `DECIDE_TEXT` turn.
pub fn retry_after(
    level: AskLevel,
    retried: bool,
    added_items: bool,
    answered: bool,
    reply: &str,
) -> bool {
    level == AskLevel::JustDo && !retried && answered && !added_items && only_asks(reply)
}

/// Whether the plan on the card waits for the person's Apply under `level`; `None`: no plan.
pub fn plan_waits(s: &UiSession, ed: &Editor, level: AskLevel) -> Option<bool> {
    let p = s.plan().filter(|p| !p.items.is_empty())?;
    let m = &ed.model;
    let caps = PlanCaps::read(m).under(m, crate::ai::ui::connect::reach_of(m));
    let size = PlanSize::of(&p.diff);
    let confirm = validate::confirm_with(&caps, p.gated, ddc_ai::catalog::Tier::T2Apply, size);
    Some(level.waits(confirm, size))
}

/// The plan on the card may be applied now without the person's press: it is applicable as it
/// stands and `level` does not make it wait. Files are written only after the person's own Apply.
pub fn auto_apply_ok(s: &UiSession, ed: &Editor, level: AskLevel) -> bool {
    s.plan().is_some_and(|p| !p.stale && p.deliver.is_none())
        && s.can_apply()
        && plan_waits(s, ed, level) == Some(false)
}

#[cfg(test)]
#[path = "ask_level_tests.rs"]
mod tests;
