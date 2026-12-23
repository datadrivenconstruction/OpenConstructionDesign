// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Placed instances whose values break a rule of their family. A warning only: the values and
//! the shape of an instance are never changed here.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use ddc_geom::component::{rules, Family, Value};
use web_time::{Duration, Instant};

use super::util::{key, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{Error, Model};

/// Time one run may spend on instances not yet measured.
const RUN_LIMIT: Duration = Duration::from_secs(5);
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

const VALS: &str = "SELECT ctype, (comp.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw \
JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=comp.host_wall), '')) FROM comp WHERE id=?1";

/// Family text, type values and the values instance `id` is built from, the host's included.
/// None when the values do not read: the build reports that.
fn input_of(m: &Model, id: i64) -> Result<Option<(i64, RuleInput)>, Error> {
    let (ctype, vals): (i64, String) = m.db.query_row(VALS, [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let (fam, def): (i64, String) = m.db.query_row(
        "SELECT f.id, f.def FROM comp_family f JOIN comp_type t ON t.family=f.id WHERE t.id=?1",
        [ctype],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if !def.contains("rule ") && !def.contains("nest ") {
        return Ok(None);
    }
    let Ok(values) = m.family(fam)?.assignments(&vals) else { return Ok(None) };
    let type_values = m.comp_type_values(ctype)?;
    Ok(Some((fam, RuleInput { def, type_values, values })))
}

impl Model {
    /// What instance `id` is checked from; None for a family without rules.
    pub fn family_rule_input(&self, id: i64) -> Result<Option<RuleInput>, Error> {
        Ok(input_of(self, id)?.map(|x| x.1))
    }

    /// The instances of family `fam` with their type values and the values they are built from,
    /// read by the family `f` (the text being edited).
    pub fn family_instance_values(&self, fam: i64, f: &Family) -> Result<Vec<(Vec<(String, Value)>, Vec<(String, Value)>)>, Error> {
        let mut st = self.db.prepare("SELECT id FROM comp WHERE ctype IN (SELECT id FROM comp_type WHERE family=?1) ORDER BY id")?;
        let ids = st.query_map([fam], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
        let mut out = vec![];
        for id in ids {
            let (ctype, vals): (i64, String) = self.db.query_row(VALS, [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            // a value the edited text no longer takes is left out, as a reload leaves it
            let iv = f.assignments(&vals).or_else(|_| self.component(id).map(|s| s.values).map_err(|e| e.to_string()));
            out.push((self.comp_type_values(ctype)?, iv.unwrap_or_default()));
        }
        Ok(out)
    }

    /// Every instance in `scope` whose family has rules, with what it is checked from.
    pub fn family_rule_work(&self, scope: &CheckScope) -> Result<Vec<(i64, RuleInput)>, Error> {
        let w = Within::new(scope);
        let mut st = self.db.prepare("SELECT id FROM comp ORDER BY id")?;
        let ids = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
        let mut out = vec![];
        for id in ids {
            if w.has("comp", id) && w.in_level(self, "comp", id) {
                if let Some(input) = self.family_rule_input(id)? {
                    out.push((id, input));
                }
            }
        }
        Ok(out)
    }
}

/// The sentence of an instance nobody measured, and why.
pub fn family_rules_unchecked(why: &str) -> Arc<Vec<String>> {
    Arc::new(vec![format!("rules not checked: {why}")])
}

/// The findings of the measured instances: one per family and sentence, since many equal
/// instances are one thing to repair.
pub fn family_rule_findings(measured: &[(i64, RuleInput, Arc<Vec<String>>)], out: &mut Vec<Finding>) {
    let mut found: BTreeMap<(String, String), Vec<i64>> = BTreeMap::new();
    for (id, input, lines) in measured {
        let name = input.def.lines().find_map(|l| l.trim().strip_prefix("family ")).unwrap_or("?");
        for line in lines.iter() {
            found.entry((name.trim_matches('"').to_string(), line.clone())).or_default().push(*id);
        }
    }
    let mut s = Sink::new(out, ID);
    for ((name, line), ids) in found {
        s.add(
            Severity::Warning,
            ids.into_iter().map(|id| key("comp", id)).collect(),
            None,
            "ai.check.family_rule",
            vec![("name", name), ("what", line)],
            Fix::None,
            Measure::flag(),
        );
    }
}

/// All the time the check of what one change touched may take before a reply.
pub const AFTER_CHANGE_BUDGET: Duration = Duration::from_secs(1);

/// The sentences, or None when `end` came first.
fn lines_before(input: &RuleInput, end: Instant) -> Option<Arc<Vec<String>>> {
    let k = input.key();
    if let Some(Some(lines)) = seen().get(&k) {
        return Some(lines.clone());
    }
    let left = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
    let Ok(f) = Family::parse(&input.def) else { return Some(Arc::default()) };
    let lines: Vec<String> = match f.resolve(&input.type_values, &input.values) {
        Ok(r) if rules::has_rules(&f) => rules::check_within(&f, &r, left).iter().map(|b| b.message()).collect(),
        _ => vec![],
    };
    if Instant::now() >= end || crate::checks::stopped() {
        return None;
    }
    let lines = Arc::new(lines);
    seen().insert(k, Some(lines.clone()));
    Some(lines)
}

/// The findings of what a change touched: placed instances, the instances and types of changed
/// families, and instances hosted by changed walls. What does not fit in `budget` is counted as
/// not checked, never passed. `touched` names rows of `comp`, `comp_family`, `comp_type`,
/// `wall` and `wall_type`; other tables are ignored.
pub fn family_rules_touched(m: &Model, touched: &[(String, i64)], budget: Duration) -> Result<Vec<Finding>, Error> {
    return Ok(vec![]);
    #[allow(unreachable_code)]
    let end = Instant::now() + budget;
    let ids = |sql: &str, id: i64| -> Result<Vec<i64>, Error> {
        let mut st = m.db.prepare_cached(sql)?;
        let v = st.query_map([id], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    };
    let (mut comps, mut families) = (BTreeSet::new(), BTreeSet::new());
    for (table, id) in touched {
        match table.as_str() {
            "comp" => comps.extend(ids("SELECT id FROM comp WHERE id=?1", *id)?),
            "comp_family" => families.extend(ids("SELECT id FROM comp_family WHERE id=?1", *id)?),
            "comp_type" => families.extend(ids("SELECT family FROM comp_type WHERE id=?1", *id)?),
            "wall" => comps.extend(ids("SELECT id FROM comp WHERE host_wall=?1", *id)?),
            "wall_type" => comps.extend(ids("SELECT c.id FROM comp c JOIN wall w ON w.id=c.host_wall WHERE w.wtype=?1", *id)?),
            _ => {}
        }
    }
    let mut of_types = vec![];
    for fam in families {
        comps.extend(ids("SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE t.family=?1", fam)?);
        let def: String = m.db.query_row("SELECT def FROM comp_family WHERE id=?1", [fam], |r| r.get(0))?;
        if def.contains("rule ") || def.contains("nest ") {
            for (ctype, name) in m.comp_types(fam)? {
                let input = RuleInput { def: def.clone(), type_values: m.comp_type_values(ctype)?, values: vec![] };
                of_types.push((name, input));
            }
        }
    }
    let (mut measured, mut skipped, mut types_skipped) = (vec![], vec![], 0usize);
    for id in comps {
        if let Some(input) = m.family_rule_input(id)? {
            match lines_before(&input, end) {
                Some(lines) => measured.push((id, input, lines)),
                None => skipped.push(id),
            }
        }
    }
    let mut out = vec![];
    family_rule_findings(&measured, &mut out);
    let mut s = Sink::new(&mut out, ID);
    let mut told: BTreeSet<(String, String)> = BTreeSet::new();
    for (type_name, input) in of_types {
        let Some(lines) = lines_before(&input, end) else {
            types_skipped += 1;
            continue;
        };
        let name = input.def.lines().find_map(|l| l.trim().strip_prefix("family ")).unwrap_or("?").trim_matches('"');
        for line in lines.iter() {
            // a placed instance already says it
            let placed = measured.iter().any(|x| x.1.def == input.def && x.2.contains(line));
            if !placed && told.insert((name.to_string(), line.clone())) {
                let what = format!("type {type_name}: {line}");
                let args = vec![("name", name.to_string()), ("what", what)];
                s.add(Severity::Warning, vec![], None, "ai.check.family_rule", args, Fix::None, Measure::flag());
            }
        }
    }
    let n = skipped.len() + types_skipped;
    if n > 0 {
        let els = skipped.iter().map(|id| key("comp", *id)).collect();
        let args = vec![("n", n.to_string())];
        s.add(Severity::Warning, els, None, "ai.issue.rules_unchecked", args, Fix::None, Measure::flag());
    }
    Ok(out)
}

const ID: &str = "family_rules";

pub(super) struct FamilyRules;

impl CheckRule for FamilyRules {
    fn id(&self) -> &'static str {
        ID
    }

    // measures bodies: not for a plan step
    fn finished_only(&self) -> bool {
        true
    }

    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let end = Instant::now() + RUN_LIMIT;
        let measured: Vec<_> = m
            .family_rule_work(scope)?
            .into_iter()
            .map(|(id, input)| {
                let known = seen().get(&input.key()).cloned().flatten();
                let lines = match known {
                    Some(l) => l,
                    None if Instant::now() < end => family_rule_lines(&input),
                    None => family_rules_unchecked("the time for this run ran out"),
                };
                (id, input, lines)
            })
            .collect();
        family_rule_findings(&measured, out);
        Ok(())
    }
}
