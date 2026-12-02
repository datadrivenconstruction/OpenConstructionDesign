// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which plans the assistant applies without waiting for the person's Apply (`ai.autonomy`).
//! A plan that deletes more than the mass-delete size, wipes the model or needs "Allow large"
//! always waits, in every mode.

use super::plan::{PlanOp, PlanView};
use super::validate::{IssueLevel, PlanSize, LARGE_DELETE};
use ddc_ai::catalog::Autonomy;
use ddc_model::Model;

/// In `Small`, a plan changing more elements than this waits (the project may set `ai.auto_small`).
pub const SMALL_MAX: usize = ddc_ai::limits::AUTO_SMALL.us();

pub const SMALL_KEY: &str = "ai.auto_small";

/// The project's mode; `ai.tier3` still counts while `ai.autonomy` is unset.
pub fn read(m: &Model) -> Autonomy {
    let get = |k: &str| m.ai_policy(k).ok().flatten();
    Autonomy::from_settings(get(Autonomy::KEY).as_deref(), get(ddc_ai::catalog::TierPolicy::KEY).as_deref())
}

pub fn set(m: &Model, a: Autonomy) -> Result<(), ddc_model::Error> {
    m.set_ai_policy(Autonomy::KEY, a.key())
}

/// The largest plan `Small` applies alone; a missing, zero or unreadable value is the default.
pub fn small_max(m: &Model) -> usize {
    m.ai_policy(SMALL_KEY)
        .ok()
        .flatten()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(SMALL_MAX)
}

/// What a card says about the plan, as far as the decision needs it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    pub size: PlanSize,
    /// The card holds only the first page of the changes: the counts are not whole.
    pub truncated: bool,
    /// The plan makes or edits types, levels or families, or builds a whole project.
    pub structural: bool,
    /// The card needs the person's "Allow large", or has a blocking finding (size, mass delete).
    pub large: bool,
}

impl Gate {
    pub fn of(v: &PlanView) -> Gate {
        Gate {
            size: PlanSize::of(&v.diff),
            truncated: v.truncated,
            structural: v.items.iter().filter(|i| i.checked).any(|i| structural(&i.op)),
            // every size and mass-delete finding is a block until the person allows it
            large: v.allow_large
                || v.issues.iter().chain(&v.main_issues).any(|i| i.level == IssueLevel::Block),
        }
    }
}

fn structural(op: &PlanOp) -> bool {
    use super::modify_plan::ToolAct;
    match op {
        PlanOp::NewType(_)
        | PlanOp::NewParam(_)
        | PlanOp::LoadFamily { .. }
        | PlanOp::DefineFamily { .. }
        | PlanOp::WallType(_)
        | PlanOp::Generate { .. }
        | PlanOp::Project(_)
        | PlanOp::Plant(_) => true,
        PlanOp::Tool(t) => matches!(
            t,
            ToolAct::AddLevel { .. } | ToolAct::EditLevel { .. } | ToolAct::DeleteLevel { .. }
        ),
        _ => false,
    }
}

/// Whether the assistant presses Apply for this plan. The caller has checked that Apply is
/// possible at all (`UiSession::can_apply`).
pub fn applies_alone(mode: Autonomy, g: &Gate, small_max: usize) -> bool {
    if mode == Autonomy::Ask || g.size.touched == 0 {
        return false;
    }
    // the mass-delete guard of every mode
    if g.large || g.truncated || g.size.deleted > LARGE_DELETE {
        return false;
    }
    match mode {
        Autonomy::Auto => true,
        _ => g.size.deleted == 0 && !g.structural && g.size.touched <= small_max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(touched: usize, deleted: usize) -> Gate {
        Gate { size: PlanSize { touched, deleted, created: 0 }, ..Gate::default() }
    }

    #[test]
    fn ask_never_applies_alone() {
        for g in [gate(1, 0), gate(5, 5), gate(500, 0)] {
            assert!(!applies_alone(Autonomy::Ask, &g, SMALL_MAX));
        }
    }

    #[test]
    fn small_applies_only_small_plans_without_deletions_or_types() {
        let m = Autonomy::Small;
        assert!(applies_alone(m, &gate(1, 0), 20));
        assert!(applies_alone(m, &gate(20, 0), 20));
        assert!(!applies_alone(m, &gate(21, 0), 20), "over the size");
        assert!(applies_alone(m, &gate(21, 0), 30), "the project's own size");
        assert!(!applies_alone(m, &gate(3, 1), 20), "a deletion asks");
        assert!(!applies_alone(m, &Gate { structural: true, ..gate(2, 0) }, 20), "types and levels ask");
        assert!(!applies_alone(m, &gate(0, 0), 20), "nothing to apply");
    }

    #[test]
    fn auto_applies_big_plans_and_deletions() {
        let m = Autonomy::Auto;
        assert!(applies_alone(m, &gate(400, 0), 20));
        assert!(applies_alone(m, &gate(30, 10), 20));
        assert!(applies_alone(m, &Gate { structural: true, ..gate(4, 0) }, 20));
    }

    #[test]
    fn a_big_delete_asks_in_every_mode() {
        for m in Autonomy::ALL {
            assert!(!applies_alone(m, &gate(60, 51), 20), "{m:?}: over the delete size");
            assert!(!applies_alone(m, &Gate { large: true, ..gate(10, 0) }, 20), "{m:?}: card needs Allow large");
            assert!(!applies_alone(m, &Gate { truncated: true, ..gate(900, 0) }, 20), "{m:?}: counts are not whole");
        }
        assert!(applies_alone(Autonomy::Auto, &gate(60, 50), 20), "50 is not above the size");
    }

    #[test]
    fn small_size_reads_the_project_and_keeps_a_sane_default() {
        let m = Model::open(":memory:").unwrap();
        assert_eq!(small_max(&m), SMALL_MAX);
        m.set_ai_policy(SMALL_KEY, "7").unwrap();
        assert_eq!(small_max(&m), 7);
        m.set_ai_policy(SMALL_KEY, "0").unwrap();
        assert_eq!(small_max(&m), SMALL_MAX);
    }

    #[test]
    fn mode_is_stored_in_the_project_and_the_old_switch_maps() {
        let m = Model::open(":memory:").unwrap();
        assert_eq!(read(&m), Autonomy::Ask);
        m.set_ai_policy("ai.tier3", "on").unwrap();
        assert_eq!(read(&m), Autonomy::Small);
        set(&m, Autonomy::Auto).unwrap();
        assert_eq!(read(&m), Autonomy::Auto);
        set(&m, Autonomy::Ask).unwrap();
        assert_eq!(read(&m), Autonomy::Ask, "the new setting wins over the old one");
    }
}
