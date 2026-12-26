// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Relative values in tool text ("+0.5 m", "-10%", "x1.2") for numeric parameters and sizes,
//! and the elements an edit skipped with their reasons (shown on the plan card).

use super::plan::PlanState;
use super::validate::{IssueLevel, PlanIssue};
use crate::query::Val;
use ddc_model::{Model, PVal, ParamType, Torn, TypeKind, TypeRef};

/// An element a plan item left out, with the reason; the rest of the item still applies.
#[derive(Clone, Debug, PartialEq)]
pub struct Skip {
    pub cat: String,
    pub id: i64,
    pub why: String,
}

/// Skips listed one by one on the card; the rest are counted.
const SHOWN: usize = 20;

fn starts_number(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.')
}

fn plain(s: &str) -> bool {
    // num-lint: tool arguments are machine text with a dot, never locale input
    starts_number(s) && s.parse::<f64>().is_ok_and(f64::is_finite)
}

/// `+0.5 m`, `-0.5 m`, `+10%`, `-10%`, `x1.2`. A bare `-3` stays a literal (a negative offset);
/// a minus is relative only when it has a unit or a percent sign. `None`: not relative.
pub fn parse(raw: &str) -> Option<Val> {
    let t = raw.trim();
    let mut ch = t.chars();
    let first = ch.next()?;
    let rest = ch.as_str().trim_start();
    match first {
        '\u{d7}' | '*' | 'x' | 'X' => plain(rest).then(|| Val::Rel('*', rest.to_string())),
        '+' | '-' | '\u{2212}' => {
            if !starts_number(rest) {
                return None;
            }
            let minus = first != '+';
            if let Some(p) = rest.strip_suffix('%') {
                let p = p.trim_end();
                return plain(p).then(|| {
                    Val::Rel('%', if minus { format!("-{p}") } else { p.to_string() })
                });
            }
            let unit = rest.trim_start_matches(|c: char| c.is_ascii_digit() || ".,".contains(c));
            if minus && unit.trim().is_empty() {
                return None;
            }
            Some(Val::Rel(if minus { '-' } else { '+' }, rest.to_string()))
        }
        _ => None,
    }
}

/// Parameter types a relative value may change.
pub fn numeric(t: ParamType) -> bool {
    matches!(
        t,
        ParamType::Int | ParamType::Number | ParamType::Length | ParamType::Area | ParamType::Volume
    )
}

/// The new value of a numeric parameter from its current one. `Err` is the reason to skip.
pub fn param_value(
    t: ParamType,
    cur: Option<PVal>,
    op: char,
    by: &str,
    units: crate::units::Units,
) -> Result<PVal, String> {
    let cur = cur
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "no value to change".to_string())?;
    // a length reads its unit; any other number is plain
    let key = if t == ParamType::Length { "width" } else { "count" };
    let a = crate::query::Assign {
        key: key.into(),
        val: Val::Rel(op, by.to_string()),
    };
    let x = crate::query::new_num(&a, cur, units, crate::query::NumIn::Tool)
        .map_err(|e| e.to_string())?;
    if !x.is_finite() {
        return Err("result is not a number".to_string());
    }
    if t != ParamType::Number && x < 0.0 {
        return Err("result would be negative".to_string());
    }
    if t == ParamType::Int {
        if (x - x.round()).abs() > 1e-9 {
            return Err("result is not a whole number".to_string());
        }
        return Ok(PVal::Int(x.round() as i64));
    }
    Ok(PVal::Num(x))
}

/// What a run the plan could not take along is told with: the run, its storey, the device.
struct Open {
    run: Option<i64>,
    level: String,
    device: String,
    gone: bool,
    /// The refusal of a run left larger than its connector.
    misfit: Option<String>,
}

fn open_runs(m: &Model, torn: &[Torn]) -> Result<Vec<Open>, ddc_model::Error> {
    let torn = m.torn_runs(torn)?;
    let levels = m.level_list()?;
    Ok(torn
        .into_iter()
        .map(|t| {
            let c = m.component(t.comp).ok();
            let ty = c.as_ref().and_then(|c| m.type_info(TypeRef::new(TypeKind::Comp, c.ctype)).ok().flatten());
            let level = t.run.and_then(|r| m.mep_run(r).ok()).map(|r| r.level).or(c.map(|c| c.level));
            Open {
                run: t.run,
                level: level.and_then(|l| levels.iter().find(|x| x.0 == l)).map_or_else(|| "-".into(), |x| x.1.clone()),
                device: ty.map_or_else(|| format!("#{}", t.comp), |ty| format!("{} #{}", ty.name, t.comp)),
                gone: t.gone,
                misfit: t.run.zip(t.misfit).and_then(|(r, (connector, why))| {
                    let (run_mm, port_mm) = m.mep_misfit(r, t.comp, &connector)?;
                    let text = crate::elem::mep::explain(&ddc_model::Error::Invalid(why));
                    Some(format!("{text} [#{r}: \u{d8}{run_mm:.0} \u{2192} \u{d8}{port_mm:.0} mm]"))
                }),
            }
        })
        .collect())
}

/// Refuses when a run the plan noted is still larger than its connector.
pub(super) fn refuse_misfit(m: &Model, torn: &[Torn]) -> Result<(), ddc_model::Error> {
    match open_runs(m, torn)?.into_iter().find_map(|o| o.misfit) {
        Some(refusal) => Err(ddc_model::Error::Invalid(refusal)),
        None => Ok(()),
    }
}

/// The runs the plan leaves unconnected, as a tool answers them.
pub fn torn_answer(m: &Model, torn: &[Torn]) -> Vec<serde_json::Value> {
    let open = open_runs(m, torn).unwrap_or_default();
    let more = open.len().saturating_sub(SHOWN);
    let mut out: Vec<serde_json::Value> = open
        .into_iter()
        .take(SHOWN)
        .map(|o| {
            let why = match &o.misfit {
                Some(refusal) => refusal.as_str(),
                None if o.gone => "its connector no longer exists",
                None => "it cannot follow the device",
            };
            serde_json::json!({"run": o.run, "level": o.level, "device": o.device, "why": why})
        })
        .collect();
    if more > 0 {
        out.push(serde_json::json!({"more": more}));
    }
    out
}

/// Card warnings for those runs, and the confirm a plan needs that leaves more than a quarter
/// of all runs unconnected.
pub fn torn_issues(m: &Model, torn: &[Torn], allow_large: bool) -> (Vec<PlanIssue>, Option<PlanIssue>) {
    let issue = |level, el, text_key, args| PlanIssue { level, item: None, el, text_key, args, names: vec![] };
    let open = open_runs(m, torn).unwrap_or_default();
    // a run too large for its connector is refused, not named: every one blocks the plan
    let (wrong, open): (Vec<Open>, Vec<Open>) = open.into_iter().partition(|o| o.misfit.is_some());
    let mut out: Vec<PlanIssue> = open
        .iter()
        .take(SHOWN)
        .map(|o| {
            let el = o.run.map(|r| ("mep_run".to_string(), r));
            let (key, args) = match o.run {
                Some(r) if o.gone => ("ai.issue.torn_gone", vec![r.to_string(), o.level.clone(), o.device.clone()]),
                Some(r) => ("ai.issue.torn_blocked", vec![r.to_string(), o.level.clone(), o.device.clone()]),
                None => ("ai.issue.torn_cable", vec![o.level.clone(), o.device.clone()]),
            };
            issue(IssueLevel::Warn, el, key, args)
        })
        .collect();
    if open.len() > SHOWN {
        out.push(issue(IssueLevel::Warn, None, "ai.issue.torn_more", vec![(open.len() - SHOWN).to_string()]));
    }
    out.extend(wrong.into_iter().take(SHOWN).filter_map(|o| {
        let el = o.run.map(|r| ("mep_run".to_string(), r));
        Some(issue(IssueLevel::Block, el, "ai.issue.conflict", vec![o.misfit?]))
    }));
    // a run open at both ends is one run
    let n = open.iter().filter_map(|o| o.run).collect::<std::collections::BTreeSet<_>>().len();
    let of = if n == 0 { 0 } else { m.mep_runs(None).map_or(0, |r| r.len()) };
    let many = (!allow_large && n * 4 > of).then(|| issue(IssueLevel::Block, None, "ai.issue.torn_many", vec![n.to_string(), of.to_string()]));
    (out, many)
}

/// What the question about a mass deletion adds for a project revision: the generated runs it
/// replaces and draws besides, those edited by hand (named) or pinned, and what else goes.
/// `deleted` is every element the plan deletes. Other deletions keep the ordinary text alone.
pub fn run_issues(st: &PlanState, deleted: usize) -> Vec<PlanIssue> {
    let (mut gone, mut drawn, mut pinned, mut hand) = (0usize, 0usize, 0usize, 0usize);
    let mut noted: Vec<String> = vec![];
    for it in st.items.iter().filter(|it| it.checked) {
        let Some(&(g, d)) = st.redrawn.get(&it.id) else { continue };
        (gone, drawn) = (gone + g, drawn + d);
        for s in st.skips.get(&it.id).into_iter().flatten().filter(|s| s.cat == "mep_run") {
            if s.why.starts_with(super::project_plan::REPLACED) {
                let edits = s.why.split_once("go with it: ").map_or("", |x| x.1);
                noted.push(format!("{} ({edits})", s.id));
            } else if s.why.starts_with("changed by hand") {
                hand += 1;
            } else if s.why.starts_with("pinned") {
                pinned += 1;
            }
        }
    }
    let warn = |text_key, args| PlanIssue { level: IssueLevel::Warn, item: None, el: None, text_key, args, names: vec![] };
    let mut out = vec![];
    // fewer new runs than old ones is a removal, which "rebuilt" would hide
    if gone > 0 && drawn >= gone {
        let counts = [gone, drawn - gone, noted.len() + hand, pinned].map(|n| n.to_string()).to_vec();
        out.push(warn("ai.issue.runs_rebuilt", counts));
        if deleted > gone {
            out.push(warn("ai.issue.delete_other", vec![(deleted - gone).to_string()]));
        }
    }
    if !noted.is_empty() {
        let more = noted.len().saturating_sub(SHOWN);
        noted.truncate(SHOWN);
        if more > 0 {
            noted.push(format!("+{more}"));
        }
        out.push(warn("ai.issue.runs_noted", vec![noted.join(", ")]));
    }
    out
}

/// Card warnings for the elements the plan's items skipped.
pub fn skip_issues(st: &PlanState) -> Vec<PlanIssue> {
    let mut out = vec![];
    let mut more = 0usize;
    for it in &st.items {
        let Some(list) = st.skips.get(&it.id) else { continue };
        if !it.checked {
            continue;
        }
        for s in list {
            if out.len() >= SHOWN {
                more += 1;
                continue;
            }
            let table = if s.cat == "door" || s.cat == "window" { "opening" } else { &s.cat };
            out.push(PlanIssue {
                level: IssueLevel::Warn,
                item: Some(it.id),
                el: Some((table.to_string(), s.id)),
                text_key: "ai.issue.skipped",
                args: vec![s.cat.clone(), s.id.to_string(), s.why.clone()],
                names: vec![],
            });
        }
    }
    if more > 0 {
        out.push(PlanIssue {
            level: IssueLevel::Warn,
            item: None,
            el: None,
            text_key: "ai.issue.skipped_more",
            args: vec![more.to_string()],
            names: vec![],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(s: &str) -> Option<(char, String)> {
        match parse(s)? {
            Val::Rel(c, b) => Some((c, b)),
            Val::Lit(_) | Val::Metres(_) => None,
        }
    }

    #[test]
    fn signed_and_unit_values_are_relative() {
        assert_eq!(rel("+0.5 m"), Some(('+', "0.5 m".into())));
        assert_eq!(rel(" + 50 mm "), Some(('+', "50 mm".into())));
        assert_eq!(rel("-0.5 m"), Some(('-', "0.5 m".into())));
        assert_eq!(rel("\u{2212}20mm"), Some(('-', "20mm".into())));
        assert_eq!(rel("+3"), Some(('+', "3".into())));
    }

    #[test]
    fn percent_keeps_its_sign() {
        assert_eq!(rel("-10%"), Some(('%', "-10".into())));
        assert_eq!(rel("+10 %"), Some(('%', "10".into())));
        assert_eq!(rel("+2.5%"), Some(('%', "2.5".into())));
    }

    #[test]
    fn factors() {
        assert_eq!(rel("\u{d7}1.2"), Some(('*', "1.2".into())));
        assert_eq!(rel("x 2"), Some(('*', "2".into())));
        assert_eq!(rel("*0.5"), Some(('*', "0.5".into())));
    }

    #[test]
    fn plain_values_are_not_relative() {
        for s in ["", "1.5", "-3", "-0.25", "800 mm", "abc", "+", "x", "x1a", "+a", "-%", "10%", "xx2"] {
            assert_eq!(rel(s), None, "{s:?}");
        }
    }

    #[test]
    fn parameter_values_follow_the_type() {
        let u = crate::units::Units::Metric;
        let go = |t, cur: f64, op, by| param_value(t, Some(PVal::Num(cur)), op, by, u);
        assert_eq!(go(ParamType::Number, 10.0, '%', "-10"), Ok(PVal::Num(9.0)));
        assert_eq!(go(ParamType::Number, 4.0, '*', "1.5"), Ok(PVal::Num(6.0)));
        assert_eq!(go(ParamType::Number, 1.0, '+', "0.5"), Ok(PVal::Num(1.5)));
        match go(ParamType::Length, 2.0, '+', "0.5 m") {
            Ok(PVal::Num(x)) => assert!((x - 2.5).abs() < 1e-9, "{x}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            param_value(ParamType::Int, Some(PVal::Int(4)), '*', "2", u),
            Ok(PVal::Int(8))
        );
        assert!(param_value(ParamType::Int, Some(PVal::Int(3)), '*', "1.5", u).is_err());
        assert!(go(ParamType::Area, 1.0, '-', "2").is_err());
        assert!(param_value(ParamType::Number, None, '+', "1", u).is_err());
    }

    #[test]
    fn the_question_counts_replaced_and_additional_runs_apart() {
        let st = |redrawn: Option<(usize, usize)>| {
            let mut st = PlanState::default();
            st.items.push(super::super::plan::PlanItem {
                id: 1,
                title: String::new(),
                why: String::new(),
                op: super::super::plan::PlanOp::Delete { target: super::super::plan::Targets::Refs(vec![]) },
                checked: true,
                depends_on: vec![],
                actor: String::new(),
                conflict: None,
                sets: Default::default(),
            });
            st.redrawn.extend(redrawn.map(|n| (1, n)));
            st
        };
        let said = |redrawn, deleted| {
            run_issues(&st(redrawn), deleted).into_iter().map(|i| (i.text_key, i.args.join(" "))).collect::<Vec<_>>()
        };
        // a revision alone
        assert_eq!(said(Some((333, 483)), 333), [("ai.issue.runs_rebuilt", "333 150 0 0".to_string())]);
        // a deletion outside a revision keeps the ordinary text
        assert_eq!(said(None, 200), []);
        // both: each number is named apart
        assert_eq!(
            said(Some((333, 483)), 350),
            [("ai.issue.runs_rebuilt", "333 150 0 0".to_string()), ("ai.issue.delete_other", "17".to_string())]
        );
        // fewer drawn than taken away is a removal
        assert_eq!(said(Some((300, 100)), 300), []);
    }

    #[test]
    fn only_so_many_noted_runs_are_named_one_by_one() {
        let mut st = PlanState::default();
        st.items.push(super::super::plan::PlanItem {
            id: 1,
            title: String::new(),
            why: String::new(),
            op: super::super::plan::PlanOp::Delete { target: super::super::plan::Targets::Refs(vec![]) },
            checked: true,
            depends_on: vec![],
            actor: String::new(),
            conflict: None,
            sets: Default::default(),
        });
        st.redrawn.insert(1, (30, 30));
        let why = format!("{} or removed; its edits made by hand go with it: pin", super::super::project_plan::REPLACED);
        let noted = (0..SHOWN as i64 + 3).map(|id| Skip { cat: "mep_run".into(), id, why: why.clone() });
        st.skips.insert(1, noted.collect());
        let v = run_issues(&st, 30);
        assert_eq!(v[1].text_key, "ai.issue.runs_noted");
        assert!(v[1].args[0].ends_with(", +3"), "{}", v[1].args[0]);
    }

    #[test]
    fn skips_become_warnings_with_a_cap() {
        let mut st = PlanState::default();
        st.items.push(super::super::plan::PlanItem {
            id: 1,
            title: String::new(),
            why: String::new(),
            op: super::super::plan::PlanOp::Delete {
                target: super::super::plan::Targets::Refs(vec![]),
            },
            checked: true,
            depends_on: vec![],
            actor: String::new(),
            conflict: None,
            sets: Default::default(),
        });
        let list: Vec<Skip> = (0..SHOWN as i64 + 3)
            .map(|i| Skip { cat: "door".into(), id: i, why: "too wide".into() })
            .collect();
        st.skips.insert(1, list);
        let v = skip_issues(&st);
        assert_eq!(v.len(), SHOWN + 1);
        assert_eq!(v[0].text_key, "ai.issue.skipped");
        assert_eq!(v[0].el, Some(("opening".to_string(), 0)));
        assert_eq!(v[SHOWN].text_key, "ai.issue.skipped_more");
        assert_eq!(v[SHOWN].args, vec!["3".to_string()]);
        st.items[0].checked = false;
        assert!(skip_issues(&st).is_empty());
    }
}

#[cfg(test)]
mod torn_tests {
    use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
    use ddc_model::{CompSpec, DeviceSpec, Model, RunSpec, Target};

    use super::{torn_answer, torn_issues};

    #[test]
    fn a_run_left_open_is_on_the_card_and_in_the_answer_and_many_ask_first() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let main = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
        m.add_mep_run(&RunSpec::new(sa, l, main, vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)])).unwrap();
        let mut place = CompSpec::at(l, 0, 3.0, 2.0);
        place.at.2 = 2.7;
        let p = m.mep_place(&DeviceSpec { family: "Supply Diffuser".into(), ty: "600x600".into(), place, system: Some(sa), flow: None }).unwrap();
        // onto the main: the stub has no way to follow
        let (r, torn) = ddc_model::with_deferred_follow(|| m.move_elements(&[Target::Component(p.comp)], (0.0, -2.0)));
        r.unwrap();
        let (warns, many) = torn_issues(&m, &torn, false);
        assert_eq!(warns.iter().map(|i| i.text_key).collect::<Vec<_>>(), ["ai.issue.torn_blocked"]);
        assert_eq!(warns[0].args[..2], [p.runs[0].to_string(), "L1".to_string()]);
        assert_eq!(many.map(|i| i.text_key), Some("ai.issue.torn_many"), "one run of two");
        assert!(torn_issues(&m, &torn, true).1.is_none());
        assert_eq!(torn_answer(&m, &torn)[0]["run"], p.runs[0]);
        m.undo().unwrap();
        assert!(torn_issues(&m, &torn, false).0.is_empty());
    }

    /// A DN200 valve with a branch too close for a reducer, set to DN100 as one plan step.
    fn valve_made_smaller() -> (Model, i64, Vec<ddc_model::Torn>) {
        use ddc_model::PipeMaterial::Steel;
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
        m.add_mep_run(&RunSpec::pipe(cw, l, Steel, 200, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]).unwrap()).unwrap();
        let mut place = CompSpec::at(l, 0, 5.0, 0.0);
        place.at.2 = 2.92;
        let valve = m.mep_place(&DeviceSpec { family: "Linear Valve".into(), ty: "DN200".into(), place, system: None, flow: None }).unwrap().comp;
        let branch = vec![(4.7, 0.0, 3.0), (4.7, 3.0, 3.0)];
        m.add_mep_run(&RunSpec::pipe(cw, l, Steel, 25, branch).unwrap()).unwrap();
        let ty = m.component(valve).unwrap().ctype;
        let family: i64 = m.sql().query_row("SELECT family FROM comp_type WHERE id=?1", [ty], |r| r.get(0)).unwrap();
        let small = m.comp_type_id(family, "DN100").unwrap().unwrap();
        // by hand the change is refused
        assert!(m.set_components_type(&[valve], small).is_err());
        assert_eq!(m.component(valve).unwrap().ctype, ty, "rolled back whole");
        let (r, torn) = ddc_model::with_deferred_follow(|| m.set_components_type(&[valve], small));
        r.unwrap();
        (m, valve, torn)
    }

    #[test]
    fn a_run_a_plan_leaves_too_large_for_its_connector_is_refused() {
        let (m, _, torn) = valve_made_smaller();
        for allow_large in [false, true] {
            let (issues, _) = torn_issues(&m, &torn, allow_large);
            let blocks: Vec<_> = issues.iter().filter(|i| i.level == super::IssueLevel::Block).collect();
            assert_eq!(blocks.len(), 1, "{issues:?}");
            assert_eq!(blocks[0].text_key, "ai.issue.conflict");
            assert!(blocks[0].args[0].contains("\u{d8}200 \u{2192} \u{d8}100 mm"), "{}", blocks[0].args[0]);
        }
    }

    #[test]
    fn a_plan_that_replaces_the_run_later_is_not_refused() {
        let (mut m, _, torn) = valve_made_smaller();
        let run = torn[0].run.unwrap();
        let had = m.mep_run(run).unwrap();
        let new = RunSpec::pipe(had.system, had.level, ddc_model::PipeMaterial::Steel, 100, had.points.clone()).unwrap();
        m.update_mep_run(run, &new).unwrap();
        assert!(torn_issues(&m, &torn, false).0.iter().all(|i| i.level != super::IssueLevel::Block));
    }

    #[test]
    fn a_run_open_at_both_ends_counts_once() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let sec = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
        let ids: Vec<i64> = [0.0, 10.0, 20.0, 30.0, 40.0]
            .iter()
            .map(|&y| m.add_mep_run(&RunSpec::new(sa, l, sec, vec![(0.0, y, 2.9), (8.0, y, 2.9)])).unwrap())
            .collect();
        let end = |x| ddc_model::Torn { run: Some(ids[0]), comp: 1, at: (x, 0.0, 2.9), domain: Domain::Duct, gone: true, misfit: None };
        let (warns, many) = torn_issues(&m, &[end(0.0), end(8.0)], false);
        assert_eq!(warns.len(), 2, "both places are named");
        assert!(many.is_none(), "one run of five");
    }
}
