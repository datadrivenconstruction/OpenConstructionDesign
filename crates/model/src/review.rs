// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Check by a qualified engineer" status of calculation results (structural runs, room heating
//! and cooling loads, and every later calculation that names a scope).
//!
//! A result is `Unchecked` until a person marks it checked with a name and a date. The mark
//! stores a hash of the result it was given for: when the result changes the state becomes
//! `Changed` (checked once, but not this result), never silently `Checked` again. Marks live in
//! `calc_settings` (content: undo, compare and merge see them); every mark and every removal is
//! also appended to a log kept beside it. The generic settings setter refuses these keys, so a
//! mark is removed only by [`Model::review_clear`], which needs a reason and writes the log.

use serde_json::{json, Value as J};

use crate::{Error, Model};

/// Scope of the room heating and cooling results.
pub const SCOPE_HEATING: &str = "heating";

/// Scope of one structural run.
pub fn scope_run(id: i64) -> String {
    format!("calc.{id}")
}

/// Key prefixes the generic setting setter refuses.
pub const REVIEW_KEYS: [&str; 2] = ["review.", "review_log."];

#[derive(Clone, Debug, PartialEq)]
pub enum ReviewState {
    /// No one has checked this result.
    Unchecked,
    /// Checked, and the result is the one that was checked.
    Checked { by: String, date: String },
    /// Checked before, but the result has changed since: it needs a new check.
    Changed { by: String, date: String },
}

impl ReviewState {
    /// Stable code for exports and tests.
    pub fn code(&self) -> &'static str {
        match self {
            ReviewState::Unchecked => "unchecked",
            ReviewState::Checked { .. } => "checked",
            ReviewState::Changed { .. } => "changed_since_check",
        }
    }
    pub fn is_checked(&self) -> bool {
        matches!(self, ReviewState::Checked { .. })
    }
    pub fn by_date(&self) -> Option<(&str, &str)> {
        match self {
            ReviewState::Unchecked => None,
            ReviewState::Checked { by, date } | ReviewState::Changed { by, date } => Some((by, date)),
        }
    }
}

/// One line of the log: `action` is `check` or `clear`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewEvent {
    pub action: String,
    pub by: String,
    pub date: String,
    pub note: String,
}

/// A result that carries a status.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewItem {
    pub scope: String,
    /// `structural` or `heating`.
    pub kind: &'static str,
    pub state: ReviewState,
    /// Material values it was calculated with, against those of the model now.
    pub values: crate::RunValues,
    /// A material had no density: its own weight is not in the results.
    pub lacks_weight: bool,
    /// Where its material values come from: text keys of what is not the user's sourced word.
    pub origin: Vec<&'static str>,
}

/// Deterministic hash of a result (FNV-1a, 64 bit, hex).
pub fn result_hash(parts: &[String]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.bytes().chain(std::iter::once(0xff)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

fn scope_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

fn text_ok(field: &str, s: &str, max: usize) -> Result<String, Error> {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > max || t.chars().any(char::is_control) {
        return Err(Error::Invalid(format!("review {field}: 1 to {max} characters, no control characters")));
    }
    Ok(t.to_string())
}

fn scope_checked(scope: &str) -> Result<(), Error> {
    match scope_ok(scope) {
        true => Ok(()),
        false => Err(Error::Invalid("review scope: 1 to 40 of A-Z, a-z, 0-9, _ and .".into())),
    }
}

impl Model {
    /// The status of `scope` for the result whose hash is `hash`.
    pub fn review_state(&self, scope: &str, hash: &str) -> Result<ReviewState, Error> {
        scope_checked(scope)?;
        let Some(v) = self.calc_setting(&format!("review.{scope}"))? else {
            return Ok(ReviewState::Unchecked);
        };
        let s = |k: &str| v.get(k).and_then(J::as_str).unwrap_or_default().to_string();
        let (by, date) = (s("by"), s("date"));
        Ok(match v.get("hash").and_then(J::as_str) == Some(hash) {
            true => ReviewState::Checked { by, date },
            false => ReviewState::Changed { by, date },
        })
    }

    /// Marks the result with `hash` as checked by `by` on `date` (text, `YYYY-MM-DD`).
    pub fn review_mark(&mut self, scope: &str, by: &str, date: &str, hash: &str) -> Result<(), Error> {
        scope_checked(scope)?;
        let (by, date) = (text_ok("name", by, 80)?, text_ok("date", date, 32)?);
        let v = json!({ "by": by, "date": date, "hash": hash });
        self.set_calc_setting_raw(&format!("review.{scope}"), Some(&v))?;
        self.review_push(scope, "check", &by, &date, "")
    }

    /// Removes the mark. Needs the person, the date and a reason; the log keeps all three.
    pub fn review_clear(&mut self, scope: &str, by: &str, date: &str, reason: &str) -> Result<(), Error> {
        scope_checked(scope)?;
        let (by, date, reason) = (text_ok("name", by, 80)?, text_ok("date", date, 32)?, text_ok("reason", reason, 400)?);
        if self.calc_setting(&format!("review.{scope}"))?.is_none() {
            return Err(Error::Invalid(format!("review {scope}: there is no mark to remove")));
        }
        self.set_calc_setting_raw(&format!("review.{scope}"), None)?;
        self.review_push(scope, "clear", &by, &date, &reason)
    }

    fn review_push(&mut self, scope: &str, action: &str, by: &str, date: &str, note: &str) -> Result<(), Error> {
        let key = format!("review_log.{scope}");
        let mut all = match self.calc_setting(&key)? {
            Some(J::Array(a)) => a,
            _ => vec![],
        };
        all.push(json!({ "action": action, "by": by, "date": date, "note": note }));
        self.set_calc_setting_raw(&key, Some(&J::Array(all)))
    }

    /// The log of `scope`, oldest first.
    pub fn review_log(&self, scope: &str) -> Result<Vec<ReviewEvent>, Error> {
        scope_checked(scope)?;
        let Some(J::Array(a)) = self.calc_setting(&format!("review_log.{scope}"))? else {
            return Ok(vec![]);
        };
        let s = |e: &J, k: &str| e.get(k).and_then(J::as_str).unwrap_or_default().to_string();
        Ok(a.iter()
            .map(|e| ReviewEvent { action: s(e, "action"), by: s(e, "by"), date: s(e, "date"), note: s(e, "note") })
            .collect())
    }

    /// Every result the project holds, each with its status: the newest structural run and the
    /// room heating and cooling loads.
    pub fn review_items(&self) -> Result<Vec<ReviewItem>, Error> {
        let mut v = vec![];
        if let Some(r) = self.calc_runs()?.into_iter().next() {
            let scope = scope_run(r.id);
            let state = self.review_state(&scope, &r.input_hash)?;
            let (values, lacks_weight) = (self.calc_run_values(&r)?, self.calc_run_lacks_weight(&r)?);
            let origin = self.calc_run_origin_warnings(&r)?;
            v.push(ReviewItem { scope, kind: "structural", state, values, lacks_weight, origin });
        }
        if let Some(h) = self.heating_result_hash()? {
            let state = self.review_state(SCOPE_HEATING, &h)?;
            v.push(ReviewItem { scope: SCOPE_HEATING.into(), kind: "heating", state, values: Default::default(), lacks_weight: false, origin: vec![] });
        }
        Ok(v)
    }

    /// The items as JSON for exports: scope, kind, status code, by, date; a structural run with its
    /// own status and what it leaves out.
    pub fn review_json(&self) -> Result<J, Error> {
        let run = self.calc_runs()?.into_iter().next();
        Ok(J::Array(
            self.review_items()?
                .iter()
                .map(|i| {
                    let (by, date) = i.state.by_date().unwrap_or(("", ""));
                    let mut j = json!({ "scope": i.scope, "kind": i.kind, "status": i.state.code(), "material_values": i.values.code(), "own_weight_missing": i.lacks_weight, "material_origin": i.origin, "by": by, "date": date });
                    if let Some(r) = run.as_ref().filter(|_| i.kind == "structural") {
                        j["run_status"] = json!(r.status);
                        j["notes"] = r.notes().iter().map(crate::RunNote::english).collect();
                    }
                    j
                })
                .collect(),
        ))
    }
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod review_tests;
