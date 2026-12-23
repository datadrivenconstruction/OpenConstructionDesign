// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The money limit of a project: on by default, and checked before a turn is sent. The panel and
//! `ddc ai` share it, so both stop at the same place with the same numbers.

use crate::ai::ui::{connect, cost_view};
use ddc_model::Model;

/// What a project may spend on the assistant when it has not said otherwise, in the connection's
/// currency. A working session of a few turns fits, a run that loops does not.
pub const DEFAULT_CAP: f64 = ddc_ai::limits::PROJECT_COST_CAP.f() / 100.0;

/// A turn that was not sent because the project's money limit leaves no room for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub spent: f64,
    pub cap: f64,
    /// What a turn of this project usually costs; `None` before there are earlier turns.
    pub estimate: Option<f64>,
    /// The smallest doubling of the limit that lets the turn through.
    pub raise_to: f64,
}

/// The limit a stored value means: unset or unreadable is the default, a number above zero is
/// that limit, zero (or below) is the person's "no limit".
pub fn cap_from(raw: Option<&str>) -> Option<f64> {
    match raw.and_then(ddc_model::parse_invariant) {
        Some(v) if v.is_finite() && v > 0.0 => Some(v),
        Some(v) if v.is_finite() => None,
        _ => Some(DEFAULT_CAP),
    }
}

/// The limit that holds for this project right now; `None` only when the person turned it off.
pub fn effective_cap(m: &Model) -> Option<f64> {
    cap_from(
        m.ai_policy(connect::PROJECT_COST_KEY)
            .ok()
            .flatten()
            .as_deref(),
    )
}

/// Writes the default into a project that has no limit of its own, so the limit the settings
/// show is the one that holds.
pub fn ensure_default(m: &Model) {
    if m.ai_policy(connect::PROJECT_COST_KEY)
        .ok()
        .flatten()
        .is_none()
    {
        let _ = m.set_ai_policy(connect::PROJECT_COST_KEY, &format!("{DEFAULT_CAP:.2}"));
    }
}

/// The upper part of what this project's earlier turns cost; `None` with fewer than two.
pub fn typical_turn(m: &Model) -> Option<f64> {
    cost_view::plan_estimate(&cost_view::turn_rows(m))
        .and_then(|e| e.cost)
        .map(|(_, high)| high)
}

/// The limit doubled until `need` fits, in cents rounded up.
pub fn raised(cap: f64, need: f64) -> f64 {
    let mut c = cap.max(0.01);
    for _ in 0..64 {
        if c > need {
            break;
        }
        c *= 2.0;
    }
    (c * 100.0).ceil() / 100.0
}

/// A stop when nothing is left under the limit, or when a turn like the earlier ones would pass it.
pub fn check(cap: Option<f64>, spent: f64, estimate: Option<f64>) -> Option<Stop> {
    let cap = cap?;
    let est = estimate.filter(|e| e.is_finite() && *e > 0.0);
    if spent < cap && !est.is_some_and(|e| spent + e > cap) {
        return None;
    }
    Some(Stop {
        spent,
        cap,
        estimate: est,
        raise_to: raised(cap, spent + est.unwrap_or(0.0)),
    })
}

/// The check before a turn is sent. `pending` is the money of the running turn not yet written.
pub fn check_turn(m: &Model, pending: f64) -> Option<Stop> {
    ensure_default(m);
    check(
        connect::project_cap_of(m),
        connect::spent_of(m) + pending,
        typical_turn(m),
    )
}

/// Sets the project's limit to `to` (zero is "no limit").
pub fn set_cap(m: &Model, to: f64) {
    let _ = m.set_ai_policy(connect::PROJECT_COST_KEY, &format!("{:.2}", to.max(0.0)));
}

/// The one-click raise of a stop.
pub fn raise(m: &Model, s: &Stop) {
    set_cap(m, s.raise_to);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        Model::open(":memory:").unwrap()
    }

    #[test]
    fn an_unset_limit_is_the_default_and_zero_turns_it_off() {
        assert_eq!(cap_from(None), Some(DEFAULT_CAP));
        assert_eq!(cap_from(Some("")), Some(DEFAULT_CAP));
        assert_eq!(cap_from(Some("abc")), Some(DEFAULT_CAP));
        assert_eq!(cap_from(Some("12.5")), Some(12.5));
        assert_eq!(cap_from(Some("0")), None);
        let m = model();
        assert_eq!(effective_cap(&m), Some(DEFAULT_CAP));
        m.set_ai_policy(connect::PROJECT_COST_KEY, "0").unwrap();
        assert_eq!(effective_cap(&m), None, "the person's zero stays off");
        ensure_default(&m);
        assert_eq!(
            effective_cap(&m),
            None,
            "the default does not overwrite a choice"
        );
    }

    #[test]
    fn the_default_is_written_once_and_spent_money_stops_a_turn() {
        let m = model();
        assert!(check_turn(&m, 0.0).is_none());
        assert_eq!(
            connect::project_cap_of(&m),
            Some(DEFAULT_CAP),
            "the limit the settings show is the one that holds"
        );
        connect::add_spent(&m, 4.0);
        assert!(check_turn(&m, 0.0).is_none());
        let s = check_turn(&m, 1.5).expect("4.00 spent and 1.50 running pass 5.00");
        assert_eq!((s.spent, s.cap), (5.5, DEFAULT_CAP));
        assert_eq!(s.raise_to, 10.0, "5.00 doubled once fits 5.50");
    }

    #[test]
    fn a_turn_like_the_earlier_ones_that_would_pass_the_limit_stops_with_its_estimate() {
        let s = check(Some(5.0), 4.5, Some(0.8)).unwrap();
        assert_eq!(s.estimate, Some(0.8));
        assert_eq!(s.raise_to, 10.0);
        assert!(check(Some(5.0), 4.1, Some(0.8)).is_none());
        assert!(check(None, 99.0, Some(9.0)).is_none(), "no limit, no stop");
    }

    fn request(provider: std::sync::Arc<dyn ddc_ai::Provider>) -> crate::ai::headless::Request {
        let mut profile = ddc_ai::fake::profile();
        profile.price_in_per_mtok = Some(1.0);
        profile.price_out_per_mtok = Some(2.0);
        crate::ai::headless::Request {
            prompt: "draw a wall".into(),
            provider,
            profile,
            budget: None,
            apply: false,
            allow_large: false,
            turn_timeout: std::time::Duration::from_secs(120),
            max_tokens: None,
            max_time_s: None,
            unlimited: false,
            auto_continue: 0,
            apply_partial: false,
        }
    }

    fn editor() -> crate::editor::Editor {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        ed
    }

    fn scripted() -> std::sync::Arc<ddc_ai::fake::ScriptedProvider> {
        ddc_ai::fake::ScriptedProvider::new(vec![vec![ddc_ai::fake::Script::Text("ok".into())]])
    }

    #[test]
    fn a_run_at_the_default_limit_stops_before_the_provider_is_asked() {
        let mut ed = editor();
        connect::add_spent(&ed.model, 5.2);
        let p = scripted();
        let r = crate::ai::headless::run(&mut ed, &request(p.clone()));
        let s = r
            .cost_stop
            .expect("a project over its default limit stops the run");
        assert_eq!((s.spent, s.cap), (5.2, DEFAULT_CAP));
        assert!(p.requests().is_empty(), "nothing is sent to the provider");
        assert!(r.failed.is_none() && r.items.is_empty(), "{r:?}");
    }

    #[test]
    fn the_no_limits_mode_keeps_the_cost_cap_and_still_stops_the_run() {
        use ddc_ai::limits::{Reach, PROJECT_COST_CAP};
        assert_eq!(
            Reach::Unlimited.value(&PROJECT_COST_CAP),
            PROJECT_COST_CAP.value,
            "a mode does not lift money"
        );
        let mut ed = editor();
        connect::set_reach(&ed.model, Reach::Unlimited).unwrap();
        connect::add_spent(&ed.model, 5.2);
        let p = scripted();
        let mut q = request(p.clone());
        q.unlimited = true;
        let r = crate::ai::headless::run(&mut ed, &q);
        let s = r.cost_stop.expect("no limits still stops at the money cap");
        assert_eq!((s.spent, s.cap), (5.2, DEFAULT_CAP));
        assert!(p.requests().is_empty(), "nothing is sent to the provider");
    }

    #[test]
    fn an_earlier_turns_cost_stops_a_run_that_would_pass_the_limit() {
        let mut ed = editor();
        ed.model
            .set_ai_policy(connect::PROJECT_COST_KEY, "5")
            .unwrap();
        connect::add_spent(&ed.model, 4.5);
        for c in [0.6, 0.9] {
            let e = ddc_model::AuditEntry {
                actor: "user".into(),
                event: "turn".into(),
                tok_in: 100,
                tok_out: 10,
                cost: Some(c),
                status: "ok".into(),
                ..ddc_model::AuditEntry::default()
            };
            ed.model.audit_append(&e).unwrap();
        }
        let p = scripted();
        let r = crate::ai::headless::run(&mut ed, &request(p.clone()));
        let s = r.cost_stop.expect("4.50 spent and a 0.90 turn pass 5.00");
        assert_eq!(s.estimate, Some(0.9));
        assert!(p.requests().is_empty());
    }

    #[test]
    fn a_raised_or_removed_limit_lets_the_run_ask_the_provider() {
        let mut ed = editor();
        connect::add_spent(&ed.model, 6.0);
        let first = scripted();
        let r = crate::ai::headless::run(&mut ed, &request(first.clone()));
        raise(&ed.model, &r.cost_stop.unwrap());
        let p = scripted();
        let r = crate::ai::headless::run(&mut ed, &request(p.clone()));
        assert!(r.cost_stop.is_none(), "{r:?}");
        assert!(
            !p.requests().is_empty(),
            "the raised limit lets the turn out"
        );
        let mut ed = editor();
        connect::add_spent(&ed.model, 60.0);
        ed.model
            .set_ai_policy(connect::PROJECT_COST_KEY, "0")
            .unwrap();
        let p = scripted();
        let r = crate::ai::headless::run(&mut ed, &request(p.clone()));
        assert!(
            r.cost_stop.is_none() && !p.requests().is_empty(),
            "zero is no limit"
        );
    }

    #[test]
    fn the_default_limit_also_caps_what_a_running_turn_may_still_spend() {
        let m = model();
        connect::add_spent(&m, 4.0);
        assert!(check_turn(&m, 0.0).is_none());
        let left = connect::turn_limits(&m)
            .max_cost
            .expect("the default reaches the turn's limits");
        assert!((left - 1.0).abs() < 1e-9, "{left}");
    }

    #[test]
    fn a_raise_lets_the_turn_through() {
        let m = model();
        connect::add_spent(&m, 5.0);
        let s = check_turn(&m, 0.0).unwrap();
        raise(&m, &s);
        assert!(check_turn(&m, 0.0).is_none());
        assert_eq!(connect::project_cap_of(&m), Some(s.raise_to));
    }
}
