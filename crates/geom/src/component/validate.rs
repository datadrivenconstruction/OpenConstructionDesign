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
//! Time is checked between steps (`eval_timeout`), not by a killer thread.

use std::collections::BTreeSet;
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
            eval_ms: 500,
        }
    }
}

struct Run<'a> {
    lim: &'a Limits,
    start: Instant,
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

const SOLID_HEADS: [&str; 7] = ["extrude", "revolve", "sweep", "blend", "loft", "mesh", "feature"];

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

impl Run<'_> {
    fn err(&mut self, f: Finding) {
        self.findings.push(f);
    }

    fn has_error(&self) -> bool {
        self.findings.iter().any(|f| f.severity == Severity::Error)
    }

    fn timed_out(&mut self) -> bool {
        if self.start.elapsed() > Duration::from_millis(self.lim.eval_ms) {
            self.err(finding(
                "eval_timeout",
                Severity::Error,
                vec![],
                format!("checking took longer than {} ms", self.lim.eval_ms),
                "Simplify the definition: fewer bodies, types or nested families.",
            ));
            return true;
        }
        false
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
    let mut run = Run {
        lim,
        start: Instant::now(),
        findings: vec![],
        stats: Stats {
            lines: text.lines().count(),
            ..Stats::default()
        },
        st: vec![],
        cons_all: vec![],
    };
    pipeline(&mut run, text);
    run.stats.ms = run.start.elapsed().as_millis() as u64;
    Report {
        ok: !run.has_error(),
        findings: run.findings,
        stats: run.stats,
    }
}

fn pipeline(run: &mut Run, text: &str) {
    let lim = run.lim;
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
        return;
    }
    run.st = stmts(text);

    run.stats.stage = "parse";
    let f = match Family::parse(text) {
        Ok(f) => f,
        Err(e) => {
            let fd = run.from_error(&e, "parse_error", &[]);
            run.err(fd);
            return;
        }
    };
    run.cons_all = f.ext.cons.clone();
    run.stats.bodies = f.solids.len();
    run.stats.types = f.types.len();
    run.stats.params = f.params.len();
    if run.timed_out() {
        return;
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
        return;
    }

    run.stats.stage = "formulas";
    // defaults: formulas, names, limits
    let base: Vec<(String, Value)> = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    let default = f.resolve(&[], &[]);
    run.stats.stage = "sketch";
    if let Err(e) = &default {
        let fd = run.from_error(e, "parse_error", &[]);
        run.err(fd);
        return;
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
        return;
    }

    run.stats.stage = "types";
    // the flag: a plant crown of leaf cards, open quads by kind, so the body is not closed
    let mut built: Vec<(String, Built, bool)> = vec![];
    let targets: Vec<(String, Vec<(String, Value)>)> = if f.types.is_empty() {
        vec![(String::new(), vec![])]
    } else {
        f.types.iter().map(|t| (t.name.clone(), t.values.clone())).collect()
    };
    let deadline = run.start + Duration::from_millis(lim.eval_ms);
    let checked = check_types(&f, &targets, deadline, workers(targets.len()));
    // as a loop checking the time before each type: only a type left unbuilt is a timeout
    if checked.iter().any(Option::is_none) && run.timed_out() {
        return;
    }
    for ((name, _), res) in targets.iter().zip(checked) {
        let tline = if name.is_empty() { vec![] } else { run.lines_named(&["type"], name) };
        match res {
            Some(Ok((b, cards))) => built.push((name.clone(), b, cards)),
            Some(Err(e)) => {
                let mut fd = run.from_error(&e, "type_fails", &tline);
                fd.msg = format!("type '{name}': {}", fd.msg);
                run.err(fd);
            }
            None => {}
        }
    }
    if run.has_error() {
        return;
    }

    run.stats.stage = "flex";
    let flex_base = if f.types.is_empty() { vec![] } else { base };
    if let Ok(rb) = f.resolve(&flex_base, &[]) {
        for p in &f.params {
            if run.timed_out() {
                return;
            }
            let free_to_set = p.formula.is_none() && !f.ext.has_text_formula(&p.name);
            let Some(v) = rb.num(&p.name).filter(|v| *v != 0.0 && free_to_set) else {
                continue;
            };
            let trials: Vec<f64> = match p.kind {
                Kind::Length => vec![v * 0.5, v * 2.0],
                Kind::Angle => {
                    let d = 15f64.to_radians();
                    vec![v - d, v + d]
                }
                _ => continue,
            };
            for t in trials {
                let o = flex::try_check(&f, &flex_base, &[(p.name.clone(), Value::Num(t))]);
                let Some(fail) = &o.failure else { continue };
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
        }
    }

    run.stats.stage = "kernel";
    let flat = f.solids.iter().any(|s| matches!(s.shape, Shape::Mesh { .. } | Shape::Feature { .. }));
    for (name, b, cards) in &built {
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
    standard(run, &f, &built);
}

pub(crate) type TypeCheck = Option<Result<(Built, bool), FamilyError>>;

/// Resolves and builds one type: its body and whether it is a plant crown of leaf cards.
fn check_type(f: &Family, vals: &[(String, Value)]) -> Result<(Built, bool), FamilyError> {
    let r = f.resolve(vals, &[])?;
    let cards = super::plant_of(f, &r).is_some_and(|s| super::plant::has_cards(&s, super::Lod::Medium));
    f.build_check(&r, super::Lod::Medium).map(|b| (b, cards))
}

/// Fewer types than this are built on the calling thread: threads would not pay off.
const PAR_MIN_TYPES: usize = 8;

/// Spare threads shared by all validations of the process: together they never run more
/// builds than there are cores, so many checks at once (tests, agents) do not crowd each other.
#[cfg(not(target_arch = "wasm32"))]
static SPARE: std::sync::OnceLock<std::sync::atomic::AtomicUsize> = std::sync::OnceLock::new();

/// Takes up to `want` spare threads; 0 when the cores are busy with other checks.
#[cfg(not(target_arch = "wasm32"))]
fn take_spare(want: usize) -> usize {
    use std::sync::atomic::Ordering::AcqRel;
    let pool = SPARE.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        std::sync::atomic::AtomicUsize::new(cores.saturating_sub(1))
    });
    let mut got = 0;
    let _ = pool.fetch_update(AcqRel, AcqRel, |free| {
        got = free.min(want);
        Some(free - got)
    });
    got
}

#[cfg(not(target_arch = "wasm32"))]
fn give_spare(n: usize) {
    if let Some(pool) = SPARE.get() {
        pool.fetch_add(n, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Extra threads for a family of `types` types: none for a short table, else what is spare.
fn workers(types: usize) -> usize {
    if types < PAR_MIN_TYPES {
        return 0;
    }
    #[cfg(not(target_arch = "wasm32"))]
    return take_spare(types - 1);
    #[cfg(target_arch = "wasm32")]
    0
}

/// Builds every type, in type order, on the calling thread plus `extra` threads taken with
/// [`workers`] (given back here); the results do not depend on `extra`. A type not started
/// before `deadline` stays `None` and the caller reports the time limit. Workers keep the
/// caller's stop.
pub(crate) fn check_types(
    f: &Family,
    targets: &[(String, Vec<(String, Value)>)],
    deadline: Instant,
    extra: usize,
) -> Vec<TypeCheck> {
    let one = |vals: &[(String, Value)]| (Instant::now() <= deadline).then(|| check_type(f, vals));
    #[cfg(not(target_arch = "wasm32"))]
    if extra > 0 {
        struct Give(usize);
        impl Drop for Give {
            fn drop(&mut self) {
                give_spare(self.0);
            }
        }
        let _give = Give(extra);
        let token = crate::cancel::current();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            let mut got = vec![];
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, vals)) = targets.get(i) else { break };
                got.push((i, one(vals)));
            }
            got
        };
        let mut done = std::thread::scope(|s| {
            let hs: Vec<_> = (0..extra)
                .map(|_| s.spawn(|| crate::cancel::adopt(token.as_ref(), work)))
                .collect();
            let mut all = work();
            for h in hs {
                all.extend(h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
            }
            all
        });
        done.sort_by_key(|x| x.0);
        return done.into_iter().map(|x| x.1).collect();
    }
    let _ = extra;
    targets.iter().map(|(_, vals)| one(vals)).collect()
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
