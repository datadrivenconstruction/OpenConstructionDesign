// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placed instances whose values break a rule of their family. A warning only: the values and
//! the shape of an instance are never changed here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ddc_geom::component::{rules, Family, Value};
use web_time::{Duration, Instant};

use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{Error, Model};

/// Time one run may spend on instances not yet measured.
const RUN_LIMIT: Duration = Duration::from_secs(30);
const KEPT: usize = 256;

/// What an instance is checked from: family text, type values, instance values.
#[derive(Clone, Debug)]
pub struct RuleInput {
    pub def: String,
    pub type_values: Vec<(String, Value)>,
    pub values: Vec<(String, Value)>,
}

impl RuleInput {
    fn key(&self) -> String {
        format!("{}\u{0}{:?}{:?}", self.def, self.type_values, self.values)
    }
}

/// None: being measured.
static SEEN: Mutex<BTreeMap<String, Option<Arc<Vec<String>>>>> = Mutex::new(BTreeMap::new());

fn seen() -> std::sync::MutexGuard<'static, BTreeMap<String, Option<Arc<Vec<String>>>>> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sentences of the broken rules, measured now or remembered.
pub fn family_rule_lines(input: &RuleInput) -> Arc<Vec<String>> {
    let k = input.key();
    if let Some(Some(lines)) = seen().get(&k) {
        return lines.clone();
    }
    let lines = Arc::new(measure(input));
    let mut all = seen();
    if crate::checks::stopped() {
        all.remove(&k);
    } else {
        if all.len() >= KEPT {
            all.clear();
        }
        all.insert(k, Some(lines.clone()));
    }
    lines
}

/// For a view that must not wait: the remembered sentences, or whether the caller has to start
/// [`family_rule_lines`] on a worker (`Err(true)`) or it already runs (`Err(false)`).
pub fn family_rule_seen(input: &RuleInput) -> Result<Arc<Vec<String>>, bool> {
    let mut all = seen();
    match all.get(&input.key()) {
        Some(Some(lines)) => Ok(lines.clone()),
        Some(None) => Err(false),
        None => {
            all.insert(input.key(), None);
            Err(true)
        }
    }
}

fn measure(input: &RuleInput) -> Vec<String> {
    let Ok(f) = Family::parse(&input.def) else { return vec![] };
    if !rules::has_rules(&f) {
        return vec![];
    }
    match f.resolve(&input.type_values, &input.values) {
        Ok(r) => rules::check(&f, &r).iter().map(|b| b.message()).collect(),
        // a value that does not resolve is reported by the build
        Err(_) => vec![],
    }
}

impl Model {
    /// What instance `id` is checked from; None for a family without rules.
    pub fn family_rule_input(&self, id: i64) -> Result<Option<RuleInput>, Error> {
        let spec = self.component(id)?;
        let def: String = self.db.query_row(
            "SELECT f.def FROM comp_family f JOIN comp_type t ON t.family=f.id WHERE t.id=?1",
            [spec.ctype],
            |r| r.get(0),
        )?;
        if !def.contains("rule ") && !def.contains("nest ") {
            return Ok(None);
        }
        let type_values = self.comp_type_values(spec.ctype)?;
        Ok(Some(RuleInput { def, type_values, values: spec.values }))
    }

    /// The instances of family `fam` with their type and own values.
    pub fn family_instance_values(&self, fam: i64) -> Result<Vec<(Vec<(String, Value)>, Vec<(String, Value)>)>, Error> {
        let mut st = self.db.prepare("SELECT id FROM comp WHERE ctype IN (SELECT id FROM comp_type WHERE family=?1) ORDER BY id")?;
        let ids = st.query_map([fam], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
        ids.into_iter()
            .map(|id| {
                let spec = self.component(id)?;
                Ok((self.comp_type_values(spec.ctype)?, spec.values))
            })
            .collect()
    }
}

pub(super) struct FamilyRules;

impl CheckRule for FamilyRules {
    fn id(&self) -> &'static str {
        "family_rules"
    }

    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let ids = {
            let mut st = m.db.prepare("SELECT id FROM comp ORDER BY id")?;
            let ids = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
            ids
        };
        let end = Instant::now() + RUN_LIMIT;
        // one finding per family and sentence: many equal instances are one thing to repair
        let mut found: BTreeMap<(String, String), Vec<(String, i64)>> = BTreeMap::new();
        for id in ids {
            if !w.has("comp", id) || !w.in_level(m, "comp", id) {
                continue;
            }
            let Some(input) = m.family_rule_input(id)? else { continue };
            let known = seen().get(&input.key()).cloned().flatten();
            let lines = match known {
                Some(l) => l,
                None if Instant::now() < end => family_rule_lines(&input),
                None => Arc::new(vec!["rules not checked: the time for this run ran out".to_string()]),
            };
            let name = input.def.lines().find_map(|l| l.trim().strip_prefix("family ")).unwrap_or("?");
            for line in lines.iter() {
                found.entry((name.trim_matches('"').to_string(), line.clone())).or_default().push(("comp".to_string(), id));
            }
        }
        let mut s = Sink::new(out, self.id());
        for ((name, line), els) in found {
            s.add(
                Severity::Warning,
                els.iter().map(|e| key("comp", e.1)).collect(),
                None,
                "ai.check.family_rule",
                vec![("name", name), ("what", line)],
                Fix::None,
                Measure::flag(),
            );
        }
        Ok(())
    }
}
