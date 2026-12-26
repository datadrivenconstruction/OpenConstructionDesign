// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Single validation pipeline for family definition text (including AI-written text): parsing,
//! formulas, sketch via the solver, every catalog type, check mode (flex), kernel bodies, budgets.
//! No code is executed: the text is data only. The report holds stable codes (`CODES`) and 1-based
//! source line numbers; a failing stage stops the pipeline and later stages do not run.
//!
//! Stage order: `limits` (text size) → `parse` → `budget` (body count, types, nesting;
//! cheap, hence before the heavy stages) → `formulas` → `sketch` → `types` → `flex` → `kernel`.
//! The standard rules (`missing_meta`, `no_symbol`, `mep_no_connector`, `literal_material`,
//! `small_body_coarse`) run after the kernel stage as warnings; `missing_meta` is an error for text
//! that declares `ddcf 2`.
//! Between steps the counted work of the builds is checked (`eval_timeout`), the same on every
//! machine; the clock only stops a check that hangs. No killer thread.

use std::collections::BTreeSet;
use std::sync::Arc;
use web_time::{Duration, Instant};

use super::doc::{stmts, Stmt};
use super::ext::Cons;
use super::flex::{self, Failure};
use super::{
    Built, Category, Family, FamilyError, Kind, MatRef, Shape, Value, COARSE, ELEV, MEDIUM, MODEL, OUT_OF_RANGE,
    PLAN,
};
use crate::sketch_solve::Verdict;

/// All report codes; the list is stable (pinned by a test).
pub const CODES: [&str; 17] = [
    "parse_error",
    "unknown_ref",
    "formula_cycle",
    "sketch_conflict",
    "sketch_underconstrained",
    "type_fails",
    "flex_fails",
    "nonmanifold",
    "zero_volume",
    "too_large",
    "budget",
    "eval_timeout",
    "missing_meta",
    "no_symbol",
    "mep_no_connector",
    "literal_material",
    "small_body_coarse",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warn,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub code: &'static str,
    pub severity: Severity,
    /// Source text lines (1-based), ascending, without duplicates.
    pub lines: Vec<usize>,
    /// Detail from the check (English, for machines and AI).
    pub msg: String,
    /// What to fix (English).
    pub hint: String,
}

impl Finding {
    /// i18n key of the title (ru/en); the hint is the same key with the `.hint` suffix.
    pub fn key(&self) -> String {
        format!("fam.val.{}", self.code)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub lines: usize,
    pub bodies: usize,
    pub types: usize,
    pub params: usize,
    /// Last stage started.
    pub stage: &'static str,
    pub ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub ok: bool,
    pub findings: Vec<Finding>,
    pub stats: Stats,
}

impl Report {
    pub fn has(&self, code: &str) -> bool {
        self.findings.iter().any(|f| f.code == code)
    }
    pub fn find(&self, code: &str) -> Option<&Finding> {
        self.findings.iter().find(|f| f.code == code)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub lines: usize,
    pub bodies: usize,
    pub nest_depth: usize,
    pub types: usize,
    /// Largest side of the body's bounding box, m.
    pub extent_m: f64,
    /// Triangles the check may generate, place and pass through booleans: it decides.
    pub work: u64,
    /// The check is cancelled after this long, however far it got.
    pub eval_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            lines: 2000,
            bodies: 200,
            nest_depth: super::ext::MAX_NEST,
            types: 200,
            extent_m: 50.0,
            work: 20_000_000,
            eval_ms: 30_000,
        }
    }
}

struct Run {
    lim: Limits,
    /// Time the finished steps took, and when the one under way began: the clock of the check
    /// counts work only, not the time between steps (a hidden tab).
    worked: Duration,
    began: Instant,
    /// Carries the clock, the work limit and the caller's stop.
    token: crate::cancel::Token,
    findings: Vec<Finding>,
    stats: Stats,
    st: Vec<Stmt>,
    cons_all: Vec<Cons>,
}

fn finding(
    code: &'static str,
    severity: Severity,
    lines: Vec<usize>,
    msg: impl Into<String>,
    hint: &str,
) -> Finding {
    let lines: BTreeSet<usize> = lines.into_iter().collect();
    Finding {
        code,
        severity,
        lines: lines.into_iter().collect(),
        msg: msg.into(),
        hint: hint.into(),
    }
}

const SOLID_HEADS: [&str; 8] = ["extrude", "revolve", "sweep", "blend", "loft", "mesh", "feature", "hole"];

fn is_unknown(msg: &str) -> bool {
    ["unknown name", "unknown or solved name", "unknown plane", "unknown parameter"]
        .iter()
        .any(|k| msg.contains(k))
}

fn nest_depth(f: &Family) -> usize {
    f.ext
        .children
        .iter()
        .map(|c| 1 + nest_depth(c))
        .max()
        .unwrap_or(0)
}

impl Run {
    fn spent(&self) -> Duration {
        self.worked + self.began.elapsed()
    }

    fn deadline(&self) -> Instant {
        self.began + Duration::from_millis(self.lim.eval_ms).saturating_sub(self.worked)
    }

    fn err(&mut self, f: Finding) {
        self.findings.push(f);
    }

    fn has_error(&self) -> bool {
        self.findings.iter().any(|f| f.severity == Severity::Error)
    }

    /// Too much work, or cancelled by the clock.
    fn timed_out(&mut self) -> bool {
        if !self.token.is_cancelled() {
            return false;
        }
        if self.findings.iter().any(|f| f.code == "eval_timeout") {
            return true;
        }
        let msg = if self.token.over_work() {
            format!("checking builds more than {} triangles", self.lim.work)
        } else {
            format!("checking was stopped after {} ms", self.spent().as_millis())
        };
        self.err(finding(
            "eval_timeout",
            Severity::Error,
            vec![],
            msg,
            "Simplify the definition: fewer bodies, types or nested families.",
        ));
        true
    }

    /// Operator lines (1-based) by head and name; a name equal to the head means an unnamed operator.
    fn lines_named(&self, heads: &[&str], name: &str) -> Vec<usize> {
        self.st
            .iter()
            .filter(|s| (heads.is_empty() || heads.contains(&s.head.as_str())) && s.name == name)
            .map(|s| s.first + 1)
            .collect()
    }

    fn lines_by_name(&self, name: &str) -> Vec<usize> {
        self.st
            .iter()
            .filter(|s| s.name == name || s.head == name)
            .map(|s| s.first + 1)
            .collect()
    }

    /// Line of the k-th dimension/equality/alignment/angle operator (index in `Ext::cons`).
    fn cons_line(&self, k: usize) -> Option<usize> {
        self.st
            .iter()
            .filter(|s| matches!(s.head.as_str(), "dim" | "eq" | "align" | "angle"))
            .nth(k)
            .map(|s| s.first + 1)
    }

    /// Family error → finding; `fallback` is the code used when the error is not a special one.
    fn from_error(&self, e: &FamilyError, fallback: &'static str, extra: &[usize]) -> Finding {
        let (code, mut lines, hint): (&'static str, Vec<usize>, &str) = match e {
            FamilyError::Parse { line, msg } => {
                let (c, h) = if is_unknown(msg) {
                    ("unknown_ref", "Declare the name with param or ref, or fix the spelling.")
                } else {
                    ("parse_error", "Fix the statement; one statement per line, see the definition syntax.")
                };
                (c, vec![*line], h)
            }
            FamilyError::Cycle(names) => {
                let mut l = vec![];
                for n in names {
                    l.extend(self.lines_named(&["param", "ref"], n));
                }
                (
                    "formula_cycle",
                    l,
                    "A formula depends on itself through other names; break the loop.",
                )
            }
            FamilyError::Param { name, msg } => {
                if let Some(rest) = msg.strip_prefix("constraints conflict: ") {
                    let mut l = vec![];
                    for label in rest.split("; ") {
                        // labels match `Cons::label`; duplicate labels make both candidates
                        for (k, c) in self.cons_all.iter().enumerate() {
                            if c.label() == label {
                                l.extend(self.cons_line(k));
                            }
                        }
                    }
                    (
                        "sketch_conflict",
                        l,
                        "These dimensions cannot all hold at once; remove or relax one of them.",
                    )
                } else if is_unknown(msg) {
                    (
                        "unknown_ref",
                        self.lines_by_name(name),
                        "Declare the name with param or ref, or fix the spelling.",
                    )
                } else {
                    (
                        fallback,
                        self.lines_by_name(name),
                        "Fix the value or the formula of this parameter.",
                    )
                }
            }
            FamilyError::Geometry { solid, msg } => {
                let zero = ["no area", "no depth", "no volume", "must be positive", "zero-length", "above bottom"];
                let bad = ["crosses itself", "folds back", "reaches outside", "exceed"];
                let (c, h) = if zero.iter().any(|k| msg.contains(k)) {
                    ("zero_volume", "Give the body a positive size in every direction.")
                } else if bad.iter().any(|k| msg.contains(k)) {
                    ("nonmanifold", "Fix the outline or the cut so the body is a valid closed solid.")
                } else {
                    (fallback, "Fix the body definition.")
                };
                (c, self.lines_by_name(solid), h)
            }
        };
        lines.extend_from_slice(extra);
        finding(code, Severity::Error, lines, e.to_string(), hint)
    }
}

/// Validates the whole definition text.
pub fn validate(text: &str, lim: &Limits) -> Report {
    let mut check = Checking::new(text, lim);
    loop {
        if let Some(report) = check.step() {
            return report;
        }
    }
}

/// [`validate`] one step at a time, for a caller that shows progress between the steps or has no
/// thread to wait on: the text first, then as many types as there are threads, one flexed
/// parameter, the rest. It stops with the token of the thread that made it.
pub struct Checking {
    run: Run,
    text: String,
    token: crate::cancel::Token,
    /// Every stage and worker of this check shares the trees it grows.
    grove: Arc<super::plant::Grove>,
    next: Next,
}

enum Next {
    Head,
    Types(Box<Parsed>),
    Flex(Box<Parsed>, usize),
    Rest(Box<Parsed>),
}

struct Parsed {
    f: Family,
    /// Values of the first type, the ones flexed.
    base: Vec<(String, Value)>,
    targets: Vec<(String, Vec<(String, Value)>)>,
    /// The flag: a plant crown of leaf cards, open quads by kind, so the body is not closed.
    built: Vec<(String, Built, bool)>,
    done: usize,
}

impl Checking {
    pub fn new(text: &str, lim: &Limits) -> Self {
        let began = Instant::now();
        let outer = crate::cancel::current().unwrap_or_default();
        // each step sets its own end; this one only keeps the caller's
        let token = outer.part(began + Duration::from_secs(365 * 24 * 3600)).metered(lim.work);
        let stats = Stats { lines: text.lines().count(), ..Stats::default() };
        let worked = Duration::ZERO;
        let run = Run { lim: lim.clone(), worked, began, token: token.clone(), findings: vec![], stats, st: vec![], cons_all: vec![] };
        Checking { run, text: text.to_string(), token, grove: super::plant::Grove::current(), next: Next::Head }
    }

    /// The stage about to run and how far it is (`done` of `total`).
    pub fn at(&self) -> (&'static str, usize, usize) {
        match &self.next {
            Next::Head => ("parse", 0, 1),
            Next::Types(p) => ("types", p.done, p.targets.len()),
            Next::Flex(p, k) => ("flex", *k, p.f.params.len()),
            Next::Rest(_) => ("kernel", 0, 1),
        }
    }

    /// Whether the check was cut short by the clock or by the caller: its report is not one to
    /// keep for the text. The work limit is the same on every run, so its report is.
    pub fn stopped(&self) -> bool {
        self.run.token.is_cancelled() && !self.run.token.over_work()
    }

    /// Does the next step; the report once there is nothing left. Not to be called after that.
    pub fn step(&mut self) -> Option<Report> {
        self.run.began = Instant::now();
        self.run.token = self.token.within(self.run.deadline());
        let Checking { run, text, grove, next, .. } = self;
        let token = run.token.clone();
        let more = crate::cancel::scope(&token, || {
            grove.within(|| -> Option<Next> {
                match std::mem::replace(next, Next::Head) {
                    Next::Head => head(run, text).map(Next::Types),
                    Next::Types(p) => types(run, p),
                    Next::Flex(mut p, k) => {
                        flex_param(run, &mut p, k)?;
                        Some(if k + 1 < p.f.params.len() { Next::Flex(p, k + 1) } else { Next::Rest(p) })
                    }
                    Next::Rest(p) => {
                        rest(run, &p);
                        None
                    }
                    }
            })
        });
        match more {
            Some(n) => {
                self.next = n;
                self.run.worked = self.run.spent();
                None
            }
            None => {
                // a stop in the last step leaves a part of the work unchecked
                let token = self.run.token.clone();
                crate::cancel::scope(&token, || self.run.timed_out());
                self.run.stats.ms = self.run.spent().as_millis() as u64;
                let findings = std::mem::take(&mut self.run.findings);
                let ok = !findings.iter().any(|f| f.severity == Severity::Error);
                Some(Report { ok, findings, stats: self.run.stats.clone() })
            }
        }
    }
}

/// Limits, parse, formulas and the sketch; None ends the check.
fn head(run: &mut Run, text: &str) -> Option<Box<Parsed>> {
    let lim = run.lim.clone();
    run.stats.stage = "limits";
    if run.stats.lines > lim.lines {
        let n = run.stats.lines;
        run.err(finding(
            "budget",
            Severity::Error,
            vec![lim.lines + 1],
            format!("{n} lines, limit {}", lim.lines),
            "Split the family: move parts into nested begin … end blocks or smaller families.",
        ));
        return None;
    }
    run.st = stmts(text);

    run.stats.stage = "parse";
    let f = match Family::parse(text) {
        Ok(f) => f,
        Err(e) => {
            if run.timed_out() {
                return None;
            }
            let fd = run.from_error(&e, "parse_error", &[]);
            run.err(fd);
            return None;
        }
    };
    run.cons_all = f.ext.cons.clone();
    run.stats.bodies = f.solids.len();
    run.stats.types = f.types.len();
    run.stats.params = f.params.len();
    if run.timed_out() {
        return None;
    }

    run.stats.stage = "budget";
    let depth = nest_depth(&f);
    let over: Vec<(bool, String, Vec<&str>)> = vec![
        (f.solids.len() > lim.bodies, format!("{} bodies, limit {}", f.solids.len(), lim.bodies), SOLID_HEADS.to_vec()),
        (f.types.len() > lim.types, format!("{} types, limit {}", f.types.len(), lim.types), vec!["type"]),
        (depth > lim.nest_depth, format!("nesting depth {depth}, limit {}", lim.nest_depth), vec!["begin"]),
    ];
    for (bad, msg, heads) in over {
        if bad {
            let l: Vec<usize> = run.st.iter().filter(|s| heads.contains(&s.head.as_str())).map(|s| s.first + 1).take(5).collect();
            run.err(finding(
                "budget",
                Severity::Error,
                l,
                msg,
                "Reduce the count: use arrays of types, parameters or nested families.",
            ));
        }
    }
    if run.has_error() {
        return None;
    }

    run.stats.stage = "formulas";
    // defaults: formulas, names, limits
    let base: Vec<(String, Value)> = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    let default = f.resolve(&[], &[]);
    run.stats.stage = "sketch";
    if let Err(e) = &default {
        if run.timed_out() {
            return None;
        }
        let fd = run.from_error(e, "parse_error", &[]);
        run.err(fd);
        return None;
    }
    let r0 = default.expect("checked");
    if !f.ext.is_empty_rig() {
        if let Ok(rep) = f.rig_report(&r0) {
            if rep.verdict == Verdict::Under {
                let mut l = vec![];
                for n in &rep.free {
                    l.extend(run.lines_named(&["ref", "refline"], n));
                }
                run.err(finding(
                    "sketch_underconstrained",
                    Severity::Warn,
                    l,
                    format!("free: {}", rep.free.join(", ")),
                    "Add dim, eq or align so the free planes are determined, or pin them with '='.",
                ));
            }
        }
    }
    if run.timed_out() {
        return None;
    }

    let targets: Vec<(String, Vec<(String, Value)>)> = if f.types.is_empty() {
        vec![(String::new(), vec![])]
    } else {
        f.types.iter().map(|t| (t.name.clone(), t.values.clone())).collect()
    };
    Some(Box::new(Parsed { f, base, targets, built: vec![], done: 0 }))
}

/// Builds the next types, one for each thread there is.
fn types(run: &mut Run, mut p: Box<Parsed>) -> Option<Next> {
    run.stats.stage = "types";
    let deadline = run.deadline();
    let lease = crate::pool::lease_for(p.targets.len() - p.done, usize::MAX);
    let upto = (p.done + lease.count() + 1).min(p.targets.len());
    let chunk = &p.targets[p.done..upto];
    let checked = check_types(&p.f, chunk, deadline, lease.count());
    drop(lease);
    // a type left unbuilt was stopped
    if run.timed_out() {
        return None;
    }
    for ((name, _), res) in chunk.iter().zip(checked) {
        let tline = if name.is_empty() { vec![] } else { run.lines_named(&["type"], name) };
        match res {
            Some(Ok((b, cards))) => p.built.push((name.clone(), b, cards)),
            Some(Err(e)) => {
                let mut fd = run.from_error(&e, "type_fails", &tline);
                fd.msg = format!("type '{name}': {}", fd.msg);
                run.err(fd);
            }
            None => {}
        }
    }
    p.done = upto;
    if p.done < p.targets.len() {
        return Some(Next::Types(p));
    }
    if run.has_error() {
        return None;
    }
    run.stats.stage = "flex";
    let flex_base = if p.f.types.is_empty() { vec![] } else { p.base.clone() };
    let flexes = !p.f.params.is_empty() && p.f.resolve(&flex_base, &[]).is_ok();
    p.base = flex_base;
    Some(if flexes { Next::Flex(p, 0) } else { Next::Rest(p) })
}

/// Flexes one parameter; None ends the check.
fn flex_param(run: &mut Run, parsed: &mut Parsed, k: usize) -> Option<()> {
    let Parsed { f, base: flex_base, .. } = parsed;
    let Ok(rb) = f.resolve(flex_base, &[]) else { return Some(()) };
    let p = &f.params[k];
    if run.timed_out() {
        return None;
    }
    let free_to_set = p.formula.is_none() && !f.ext.has_text_formula(&p.name);
    let Some(v) = rb.num(&p.name).filter(|v| *v != 0.0 && free_to_set) else {
        return Some(());
    };
    let trials: Vec<f64> = match p.kind {
        Kind::Length => vec![v * 0.5, v * 2.0],
        Kind::Angle => {
            let d = 15f64.to_radians();
            vec![v - d, v + d]
        }
        _ => return Some(()),
    };
    for t in trials {
        let o = flex::try_check(f, flex_base, &[(p.name.clone(), Value::Num(t))]);
        let Some(fail) = &o.failure else { continue };
        if run.timed_out() {
            return None;
        }
        if matches!(fail, Failure::Resolve(FamilyError::Param { msg, .. }) if msg.starts_with(OUT_OF_RANGE)) {
            continue;
        }
        let l = run.lines_named(&["param"], &p.name);
        run.err(finding(
            "flex_fails",
            Severity::Warn,
            l,
            format!("{} = {t}: {fail}", p.name),
            "Make the dependent geometry follow this parameter, or add a limit to forbid the range.",
        ));
        break;
    }
    Some(())
}

/// The checks of the built bodies and of the standard.
fn rest(run: &mut Run, parsed: &Parsed) {
    let lim = run.lim.clone();
    let Parsed { f, built, .. } = parsed;
    run.stats.stage = "kernel";
    let flat = f.solids.iter().any(|s| matches!(s.shape, Shape::Mesh { .. } | Shape::Feature { .. }));
    for (name, b, cards) in built {
        let who = if name.is_empty() { String::new() } else { format!("type '{name}': ") };
        let tline = if name.is_empty() { vec![] } else { run.lines_named(&["type"], name) };
        if !flat && !cards && !b.mesh.triangles.is_empty() && !b.mesh.is_watertight() {
            run.err(finding(
                "nonmanifold",
                Severity::Error,
                tline.clone(),
                format!("{who}the body mesh is not closed"),
                "Fix the outline or the cut so the body is a valid closed solid.",
            ));
        }
        for (solid, msg) in &b.notes {
            let mut l = run.lines_named(&SOLID_HEADS, solid);
            l.extend(tline.iter().copied());
            run.err(finding(
                "too_large",
                Severity::Warn,
                l,
                format!("{who}body '{solid}': {msg}"),
                "Give a smaller edge size, or keep it: the body is built with the size that fits.",
            ));
        }
        for p in b.parts.iter().filter(|p| !p.void && p.volume <= 1e-12) {
            // a surface mesh has no volume by kind; a grown plant organ without volume is already
            // a build error, so a plant part here is a tone skin or an organ that grows nothing
            let skin = f.solids.iter().any(|s| s.name == p.name && matches!(s.shape, Shape::Mesh { .. } | Shape::Plant { .. }));
            if !skin {
                let mut l = run.lines_named(&SOLID_HEADS, &p.name);
                l.extend(tline.iter().copied());
                run.err(finding(
                    "zero_volume",
                    Severity::Error,
                    l,
                    format!("{who}body '{}' has zero volume", p.name),
                    "Give the body a positive size in every direction.",
                ));
            }
        }
        if !flat && b.volume <= 0.0 && f.solids.iter().any(|s| !s.void) {
            let mut l: Vec<usize> = run.st.iter().filter(|s| SOLID_HEADS.contains(&s.head.as_str())).map(|s| s.first + 1).collect();
            l.extend(tline.iter().copied());
            run.err(finding(
                "zero_volume",
                Severity::Error,
                l,
                format!("{who}the family has zero volume"),
                "Voids must not remove the whole family; check the cut sizes.",
            ));
        }
        let ext = [b.bbox[1].x - b.bbox[0].x, b.bbox[1].y - b.bbox[0].y, b.bbox[1].z - b.bbox[0].z]
            .into_iter()
            .fold(0.0, f64::max);
        if ext > lim.extent_m {
            run.err(finding(
                "too_large",
                Severity::Error,
                tline,
                format!("{who}size {ext:.1} m, limit {} m", lim.extent_m),
                "Check units: lengths take mm, m, in; a family is one product, not a building.",
            ));
        }
        if run.timed_out() {
            return;
        }
    }
    standard(run, f, built);
    file_rules(run, f);
}

/// The family's own `rule` statements, over its types and limits.
fn file_rules(run: &mut Run, f: &Family) {
    for b in super::rules::check_all(f) {
        let line = run.st.iter().filter(|s| s.head == "rule").nth(b.rule).map(|s| s.first + 1);
        let severity = if b.unmeasured { Severity::Warn } else { Severity::Error };
        run.err(finding(
            b.code(),
            severity,
            line.into_iter().collect(),
            b.message(),
            "Change a parameter it names so that the rule holds; change the rule only if the request says otherwise.",
        ));
    }
}

pub(crate) type TypeCheck = Option<Result<(Built, bool), FamilyError>>;

/// Resolves and builds one type: its body and whether it is a plant crown of leaf cards.
fn check_type(f: &Family, vals: &[(String, Value)]) -> Result<(Built, bool), FamilyError> {
    let r = f.resolve(vals, &[])?;
    let cards = super::plant_of(f, &r).is_some_and(|s| super::plant::has_cards(&s, super::Lod::Medium));
    f.build_check(&r, super::Lod::Medium).map(|b| (b, cards))
}

/// Builds every type, in type order, on the calling thread plus `extra` threads (see
/// [`crate::pool`]); the results do not depend on `extra`. A type not started before
/// `deadline` stays `None` and the caller reports the time limit.
pub(crate) fn check_types(
    f: &Family,
    targets: &[(String, Vec<(String, Value)>)],
    deadline: Instant,
    extra: usize,
) -> Vec<TypeCheck> {
    let grove = super::plant::Grove::current();
    crate::pool::each(targets, extra, |(_, vals)| {
        let go = !crate::cancel::requested() && Instant::now() <= deadline;
        let got = go.then(|| grove.within(|| check_type(f, vals)));
        // one that was stopped half way says nothing about the type
        got.filter(|_| !crate::cancel::requested())
    })
}

/// Smallest body size (m) shown at the coarse and the medium level (families_standard 4.3).
const MIN_COARSE_M: f64 = 0.075;
const MIN_MEDIUM_M: f64 = 0.025;

/// Categories whose finish is chosen by the user, so a body takes its material from a parameter.
fn finish_chosen(c: Category) -> bool {
    matches!(
        c,
        Category::Furniture | Category::Casework | Category::Door | Category::Window | Category::Stairs | Category::Structural
    )
}

/// Categories that join a pipe, duct or cable network; equipment counts unless it is a proxy or a
/// transport element by its IFC class.
fn needs_connector(f: &Family) -> bool {
    match f.category {
        Category::Plumbing
        | Category::AirTerminal
        | Category::Electrical
        | Category::Lighting
        | Category::PipeFitting
        | Category::DuctFitting => true,
        Category::Equipment => !matches!(f.ifc.0.as_str(), "IfcTransportElement" | "IfcBuildingElementProxy"),
        _ => false,
    }
}

fn nested_any(f: &Family, pred: &dyn Fn(&Family) -> bool) -> bool {
    pred(f) || f.ext.children.iter().any(|c| nested_any(c, pred))
}

/// Rules of the family standard; `built` holds every catalog type built at the medium level.
fn standard(run: &mut Run, f: &Family, built: &[(String, Built, bool)]) {
    let head = run.lines_by_name("family").into_iter().take(1).collect::<Vec<_>>();
    let text = |n: &str| f.params.iter().any(|p| p.name == n && !p.instance && matches!(&p.default, Value::Text(t) if !t.trim().is_empty()));
    let mut miss: Vec<&str> = vec![];
    if f.meta.version.is_none() {
        miss.push("version");
    }
    if f.meta.uid.is_none() {
        miss.push("uid");
    }
    if f.meta.kind.is_none() {
        miss.push("kind");
    }
    for n in ["Description", "Manufacturer", "CostUnit"] {
        if !text(n) {
            miss.push(n);
        }
    }
    if !f.params.iter().any(|p| p.name.starts_with("Classification.") && text(&p.name)) {
        miss.push("Classification.<system>");
    }
    if !miss.is_empty() {
        // a text that declares the format owes the whole header; an older one is only told
        let sev = if f.meta.format >= 2 { Severity::Error } else { Severity::Warn };
        run.err(finding(
            "missing_meta",
            sev,
            head.clone(),
            format!("missing: {}", miss.join(", ")),
            "Add the header lines and the type data: Description, Manufacturer, CostUnit and a Classification.<system> code.",
        ));
    }
    if !nested_any(f, &|g| g.symbols.iter().any(|s| s.vis & PLAN != 0 && s.vis & COARSE != 0)) {
        run.err(finding(
            "no_symbol",
            Severity::Warn,
            head.clone(),
            "no plan symbol at the coarse level",
            "Add a symbol line: the plan shows a symbol, not the cut body.",
        ));
    }
    if needs_connector(f) && !nested_any(f, &|g| !g.connectors.is_empty()) {
        run.err(finding(
            "mep_no_connector",
            Severity::Warn,
            head,
            format!("category {} has no connector", f.category.name()),
            "Add a connector line so the family joins a pipe, duct or cable network.",
        ));
    }
    if finish_chosen(f.category) {
        let lit: Vec<&str> = f
            .solids
            .iter()
            .filter(|s| !s.void && matches!(s.material, Some(MatRef::Literal(_))))
            .map(|s| s.name.as_str())
            .collect();
        if !lit.is_empty() {
            let l = lit.iter().flat_map(|n| run.lines_named(&SOLID_HEADS, n)).collect();
            run.err(finding(
                "literal_material",
                Severity::Warn,
                l,
                format!("bodies with a fixed material: {}", lit.join(", ")),
                "Give the body a material parameter, mat(Name), so the finish can change.",
            ));
        }
    }
    let mut small: Vec<(String, String)> = vec![];
    for (name, b, _) in built {
        for p in b.parts.iter().filter(|p| !p.void && p.size > 0.0) {
            let Some(s) = f.solids.iter().find(|s| s.name == p.name) else { continue };
            if s.vis & (MODEL | ELEV) == 0 || small.iter().any(|(n, _)| *n == p.name) {
                continue;
            }
            let (level, min) = if s.vis & COARSE != 0 && p.size < MIN_COARSE_M {
                ("coarse", MIN_COARSE_M)
            } else if s.vis & MEDIUM != 0 && p.size < MIN_MEDIUM_M {
                ("medium", MIN_MEDIUM_M)
            } else {
                continue;
            };
            let who = if name.is_empty() { String::new() } else { format!(" (type '{name}')") };
            small.push((p.name.clone(), format!("'{}' is {:.0} mm{who}, minimum at {level} is {:.0} mm", p.name, p.size * 1000.0, min * 1000.0)));
        }
    }
    if !small.is_empty() {
        let l = small.iter().flat_map(|(n, _)| run.lines_named(&SOLID_HEADS, n)).collect();
        let msg: Vec<&str> = small.iter().map(|(_, m)| m.as_str()).collect();
        run.err(finding(
            "small_body_coarse",
            Severity::Warn,
            l,
            msg.join("; "),
            "Show small bodies only at finer levels: add show(fine) or show(medium, fine) to the body.",
        ));
    }
}
