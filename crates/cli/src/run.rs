// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc run <project> <script.lua>... --out <new>`: draft each script in the order given and
//! apply it to a private copy of the project, then save once. The input is never touched.
//! Every script is kept in the model as a recipe under its file name, so a later run over the
//! result skips a script that builds what it built, and a changed one replaces its own
//! elements; those a person changed or deleted since are left alone and named.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use web_time::Instant;

use ddc_model::access::Access;
use ddc_model::{Model, Recipe, RecipePart};
use ddc_ops::{Cat, Envelope, Group, Op, Ref, Targets};
use ddc_script::{ErrorKind, GeoScript, Held, Link, PartOut, RerunPlan, RunOpts, Sandbox, ScriptError, ScriptRun, World, EXTRA_KEY, unlinked};
use serde_json::{json, Value};

use crate::export::{self, Format};
use crate::{guarded, load, progress, Step};
use crate::{EXIT_FAILED, EXIT_OK, LOG_SCHEMA};

#[derive(Clone, Debug)]
pub struct RunArgs {
    /// `None` with `--new`: the script runs on a fresh project of `levels` levels.
    pub project: Option<PathBuf>,
    /// Run in this order, one open and one save.
    pub scripts: Vec<PathBuf>,
    pub out: PathBuf,
    /// `name=value`; the value is JSON when it parses, text otherwise.
    pub params: Vec<(String, String)>,
    pub level: Option<String>,
    pub allow_many: bool,
    /// Operations limit of each script; `None` is the engine default.
    pub max_ops: Option<u64>,
    pub levels: u32,
    /// Replace `out` when it exists, and build every script again even if it is unchanged.
    pub force: bool,
    /// Work on `out` when it exists, instead of the project, and write it back.
    pub update: bool,
    /// Add what each script builds beside what the same script built before.
    pub append: bool,
    /// When a script fails, save what the scripts before it built.
    pub keep_done: bool,
    /// A person's word against the project's setting of what agents may change.
    pub ignore_access: bool,
}

fn kind_name(k: ErrorKind) -> &'static str {
    match k {
        ErrorKind::Syntax => "syntax",
        ErrorKind::Runtime => "runtime",
        ErrorKind::Limit(_) => "limit",
        ErrorKind::Assert => "assert",
        ErrorKind::Param => "param",
    }
}

/// Limit errors have no source position and one CLI-worded hint; other errors keep line and column.
fn limit_text(mut e: ScriptError, file: &Path) -> (String, ScriptError) {
    if !matches!(e.kind, ErrorKind::Limit(_)) {
        let text = format!("script error at {}", e.in_file(&file.display().to_string()));
        return (text, e);
    }
    if e.hint.contains("allow many") {
        e.hint = format!(
            "fewer parts (coarser division), or add --allow-many to raise the limit to {}",
            ddc_script::ELEMENTS_HARD
        );
    }
    (format!("script limit reached: {}", e.message), e)
}

fn script_json(e: &ScriptError, file: &Path) -> Value {
    json!({"kind": kind_name(e.kind), "file": file, "line": e.line, "col": e.col,
           "message": e.message, "hint": e.hint})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Created,
    Replaced,
    Unchanged,
    Failed,
    NotRun,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Created => "created",
            Status::Replaced => "replaced",
            Status::Unchanged => "unchanged",
            Status::Failed => "failed",
            Status::NotRun => "not_run",
        }
    }
}

/// What one script of the run did.
struct Report {
    file: String,
    status: Status,
    ms: f64,
    created: usize,
    changed: usize,
    deleted: usize,
    kept: usize,
    held_edited: Vec<String>,
    held_removed: Vec<String>,
}

impl Report {
    fn new(file: &Path, status: Status) -> Report {
        Report {
            file: file.display().to_string(),
            status,
            ms: 0.0,
            created: 0,
            changed: 0,
            deleted: 0,
            kept: 0,
            held_edited: vec![],
            held_removed: vec![],
        }
    }

    fn wrote(&self) -> bool {
        matches!(self.status, Status::Created | Status::Replaced)
    }

    fn to_json(&self) -> Value {
        json!({"script": self.file, "status": self.status.name(), "ms": self.ms,
               "created": self.created, "changed": self.changed, "deleted": self.deleted,
               "kept": self.kept, "held_edited": self.held_edited, "held_removed": self.held_removed})
    }

    fn text(&self, n: usize, total: usize) -> String {
        let what = match self.status {
            Status::Created => format!("{} elements created", self.created),
            Status::Replaced => format!(
                "replaced: {} new, {} changed, {} removed, {} kept",
                self.created, self.changed, self.deleted, self.kept
            ),
            Status::Unchanged => "unchanged, skipped".into(),
            Status::Failed => "failed".into(),
            Status::NotRun => "not run".into(),
        };
        let mut s = format!("[{n}/{total}] {}: {what}", self.file);
        if self.status != Status::NotRun {
            s += &format!(" ({:.2} s)", self.ms / 1000.0);
        }
        s += "\n";
        for (title, keys) in [
            ("kept as changed by hand", &self.held_edited),
            ("deleted by hand, not made again", &self.held_removed),
        ] {
            if !keys.is_empty() {
                s += &format!("    {title} ({}): {}\n", keys.len(), named(keys));
            }
        }
        s
    }
}

/// Keys listed in the text report; the JSON one holds them all.
const NAMED: usize = 20;

fn named(keys: &[String]) -> String {
    let mut s = keys.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
    if keys.len() > NAMED {
        s += &format!(" and {} more (--json lists all)", keys.len() - NAMED);
    }
    s
}

#[derive(Default)]
struct Outcome {
    steps: Vec<Step>,
    script_error: Option<(PathBuf, ScriptError)>,
    reports: Vec<Report>,
    created: usize,
    hash: Option<String>,
    log: Vec<String>,
    /// Parameters the scripts that ran declare, the unchanged ones too.
    declared: BTreeSet<String>,
    /// `None`: nothing was to be written; `Some(false)`: a failure kept it from being written.
    saved: Option<bool>,
}

fn params_json(p: &[(String, String)]) -> Value {
    let mut m = serde_json::Map::new();
    for (k, v) in p {
        let val = serde_json::from_str::<Value>(v).unwrap_or_else(|_| Value::String(v.clone()));
        m.insert(k.clone(), val);
    }
    Value::Object(m)
}

/// The name a script's recipe is stored under: its file name, wherever the file lies.
pub(crate) fn recipe_name(script: &Path) -> String {
    let file = script.file_name().map(|n| n.to_string_lossy().into_owned());
    format!("run {}", file.unwrap_or_else(|| script.display().to_string()))
}

fn latest_recipe(model: &Model, name: &str) -> Result<Option<Recipe>, String> {
    let all = model.recipes().map_err(|e| e.to_string())?;
    Ok(all.into_iter().rev().find(|r| r.name == name))
}

fn table_of(cat: Cat) -> Option<&'static str> {
    match cat {
        Cat::Solid => Some("solid"),
        Cat::Mass => Some("mass"),
        Cat::Gridshell => Some("gridshell"),
        Cat::Topography => Some("toposolid"),
        Cat::Beam => Some("beam"),
        Cat::Brace => Some("brace"),
        Cat::Wall => Some("wall"),
        Cat::Door | Cat::Window | Cat::Opening => Some("opening"),
        Cat::Room => Some("room"),
        Cat::Roof => Some("roof"),
        Cat::Component => Some("comp"),
        Cat::MepRun => Some("mep_run"),
        _ => None,
    }
}

fn cat_of(tbl: &str) -> Result<Cat, String> {
    [Cat::Solid, Cat::Mass, Cat::Gridshell, Cat::Beam, Cat::Brace, Cat::Topography, Cat::Wall, Cat::Opening, Cat::Room, Cat::Roof, Cat::Component, Cat::MepRun]
        .into_iter()
        .find(|c| table_of(*c) == Some(tbl))
        .ok_or_else(|| format!("recipe links an unknown table {tbl}"))
}

/// Takes out of the script's view what this script and the ones after it built before: each
/// script sees the model as the run has made it so far, not its own earlier output.
fn hide_own(world: &mut World, model: &Model, recipes: &[i64]) -> Result<(), String> {
    let (mut beams, mut comps) = (HashSet::new(), HashSet::new());
    for &id in recipes {
        let parts = model.recipe_parts(id).map_err(|e| e.to_string())?;
        beams.extend(parts.iter().filter(|p| p.tbl == "beam").map(|p| p.el));
        comps.extend(model.recipe_role_comps(id).map_err(|e| e.to_string())?);
    }
    world.elements.retain(|e| {
        !(e.cat == "beam" && beams.contains(&e.id) || e.cat == "component" && comps.contains(&e.id))
    });
    Ok(())
}

/// Recipe links for the rows an apply made: parts by their slot, boolean bodies beside them.
fn links_of(parts: &[PartOut], created: &[(u32, Ref)], copied: &[Ref]) -> Vec<RecipePart> {
    let keys: HashMap<u32, &str> = parts.iter().map(|p| (p.slot, p.key.as_str())).collect();
    let row = |key: String, r: &Ref| match r {
        Ref::Id { cat, id } => table_of(*cat).map(|t| RecipePart { key, tbl: t.to_string(), el: *id }),
        _ => None,
    };
    let mut out: Vec<RecipePart> = created
        .iter()
        .filter_map(|(slot, r)| row(keys.get(slot)?.to_string(), r))
        .collect();
    let seen: HashSet<(String, i64)> = out.iter().map(|p| (p.tbl.clone(), p.el)).collect();
    let mut n = 0;
    for r in copied {
        if let Some(p) = row(format!("{EXTRA_KEY}boolean/{n}"), r) {
            if !seen.contains(&(p.tbl.clone(), p.el)) {
                out.push(p);
                n += 1;
            }
        }
    }
    out
}

/// How a script whose recipe is in the model changes it.
enum Change {
    New,
    /// Only what differs, ids kept.
    Rerun(RerunPlan),
    /// Everything the recipe made is built again; hand-changed parts stay.
    Rebuild { gone: Vec<RecipePart> },
}

/// The script's own run, what stands in the model and the way from one to the other.
struct Draft {
    run: ScriptRun,
    change: Change,
    recipe: Option<Recipe>,
    params: String,
    held: Held,
}

struct Ctx<'a> {
    a: &'a RunArgs,
    quiet: bool,
    level: Ref,
}

impl Ctx<'_> {
    fn opts(&self, params: Value, world: &Option<Arc<World>>) -> RunOpts {
        let mut opts = RunOpts::new(self.level.clone(), params);
        opts.limits.allow_many = self.a.allow_many;
        if let Some(n) = self.a.max_ops {
            opts.limits.set_ops(n);
        }
        opts.shared_params = self.a.scripts.len() > 1;
        opts.world = world.clone();
        opts
    }

    /// Runs script `i` against the model as it stands and decides what to do with the result.
    /// `Ok(None)`: it builds what it built, nothing to do.
    fn draft(&self, model: &Model, i: usize, text: &str, o: &mut Outcome) -> Result<Option<Draft>, String> {
        let file = &self.a.scripts[i];
        let recipe = match self.a.append {
            true => None,
            false => latest_recipe(model, &recipe_name(file))?,
        };
        let why = |e: String| format!("cannot read the model for the script: {e}");
        let mut world = World::for_script(text, model).map_err(why)?;
        if let Some(w) = world.as_mut().filter(|_| !self.a.append) {
            let mut own = vec![];
            for f in &self.a.scripts[i..] {
                own.extend(latest_recipe(model, &recipe_name(f))?.map(|r| r.id));
            }
            hide_own(Arc::make_mut(w), model, &own).map_err(why)?;
        }
        let given = params_json(&self.a.params);
        let run = match guarded(|| Ok(Sandbox.run(text, &self.opts(given.clone(), &world))))? {
            Ok(r) => r,
            Err(e) => {
                let (msg, e) = limit_text(e, file);
                o.log.extend(e.log.clone());
                o.script_error = Some((file.clone(), e));
                return Err(msg);
            }
        };
        o.log.extend(run.log.clone());
        o.hash = Some(run.hash.clone());
        let declared: BTreeSet<&str> = run.params.iter().map(|p| p.name.as_str()).collect();
        o.declared.extend(declared.iter().map(|n| n.to_string()));
        let mut kept = given.as_object().cloned().unwrap_or_default();
        kept.retain(|k, _| declared.contains(k.as_str()));
        let params = Value::Object(kept).to_string();
        let Some(rec) = recipe else {
            return Ok(Some(Draft { run, change: Change::New, recipe: None, params, held: Held::default() }));
        };
        let mine = model.recipe_held(rec.id).map_err(|e| e.to_string())?;
        let held = Held {
            edited: mine.edited.into_iter().chain(mine.connected).collect(),
            removed: mine.removed.into_iter().collect(),
            hosting: mine.hosting.into_iter().collect(),
        };
        if !self.a.force && run.hash == rec.hash {
            let mut r = Report::new(file, Status::Unchanged);
            r.held_edited = held.edited.iter().cloned().collect();
            r.held_removed = held.removed.iter().cloned().collect();
            o.reports.push(r);
            return Ok(None);
        }
        let links = model.recipe_parts(rec.id).map_err(|e| e.to_string())?;
        let typed = links
            .iter()
            .map(|p| Ok(Link { key: p.key.clone(), cat: cat_of(&p.tbl)?, id: p.el }))
            .collect::<Result<Vec<_>, String>>()?;
        let old = self.old_run(&rec, &world);
        if unlinked(old.as_ref().unwrap_or(&run), &typed, &held) {
            return Err(format!(
                "{}: its walls, doors or other elements were saved before they could be linked to the script, so \
                 building it again would double them; add a new copy with --append, then delete the old elements",
                file.display()
            ));
        }
        // building elements are only ever changed in place: a rebuild would lose what hangs on them
        let elements = typed.iter().any(|l| is_element(l.cat));
        let change = if elements {
            let old = old.ok_or_else(|| {
                format!("{}: the stored script no longer runs, so its elements cannot be compared; use --append", file.display())
            })?;
            Change::Rerun(ddc_script::rerun_envelope(&old, &run, &typed, &held, old.env.actor.clone(), &rec.name)?)
        } else {
            match old.filter(|o| !self.a.force && o.hash == rec.hash).and_then(|o| {
                ddc_script::rerun_envelope(&o, &run, &typed, &held, o.env.actor.clone(), &rec.name).ok()
            }) {
                Some(plan) => Change::Rerun(plan),
                None => Change::Rebuild {
                    gone: links.into_iter().filter(|p| !held.edited.contains(&p.key)).collect(),
                },
            }
        };
        Ok(Some(Draft { run, change, recipe: Some(rec), params, held }))
    }

    /// The stored script run again as it was run then.
    fn old_run(&self, rec: &Recipe, world: &Option<Arc<World>>) -> Option<ScriptRun> {
        let params: Value = serde_json::from_str(&rec.params_json).ok()?;
        let mut opts = self.opts(params, world);
        opts.limits.allow_many = true;
        // the stored script ran once, maybe under a raised limit
        opts.limits.set_ops(ddc_script::OPS_HARD);
        opts.shared_params = true;
        guarded(|| Sandbox.run(&rec.script, &opts).map_err(|e| e.to_string())).ok()
    }
}

fn is_element(cat: Cat) -> bool {
    matches!(cat, Cat::Wall | Cat::Opening | Cat::Room | Cat::Roof | Cat::Component | Cat::MepRun)
}

/// The new run's envelope with the recipe's old rows deleted first.
fn rebuild_env(run: &ScriptRun, gone: &[RecipePart]) -> Result<Envelope, String> {
    let mut env = run.env.clone();
    if gone.is_empty() {
        return Ok(env);
    }
    let refs = gone
        .iter()
        .map(|p| Ok(Ref::id(cat_of(&p.tbl)?, p.el)))
        .collect::<Result<Vec<_>, String>>()?;
    let del = Op::Delete { target: Targets::Refs { refs } };
    match env.groups.first_mut() {
        Some(g) => g.ops.insert(0, del),
        None => env.groups.push(Group {
            id: 1,
            title: env.title.clone(),
            ops: vec![del],
            depends_on: vec![],
            why: String::new(),
        }),
    }
    Ok(env)
}

/// Applies a draft and stores its recipe as one undo step. A refusal leaves the model as it was.
fn apply(
    model: &mut Model,
    access: &Access,
    file: &Path,
    text: &str,
    d: &Draft,
    tick: &mut dyn FnMut(usize, usize),
) -> Result<Report, String> {
    let env = match &d.change {
        Change::New => d.run.env.clone(),
        Change::Rerun(plan) => match &plan.env {
            Some(e) => e.clone(),
            None => {
                let mut r = Report::new(file, Status::Unchanged);
                r.kept = plan.kept;
                r.held_edited = d.held.edited.iter().cloned().collect();
                r.held_removed = d.held.removed.iter().cloned().collect();
                return Ok(r);
            }
        },
        Change::Rebuild { gone } => rebuild_env(&d.run, gone)?,
    };
    let version = ddc_script::STD_VERSION as i64;
    let mut report = Report::new(file, Status::Created);
    let applied = model.apply_envelope_kept(access, &env, tick, |m, receipt| {
        match (&d.change, &d.recipe) {
            (Change::Rerun(plan), Some(rec)) => {
                let added = links_of(&plan.created, &receipt.created, &[]);
                let refit: Vec<String> = plan.reshaped.iter().chain(&plan.refit).cloned().collect();
                m.recipe_update(rec.id, &d.params, &d.run.hash, version, &plan.deleted, &added, &refit)?;
                m.recipe_set_script(rec.id, text)?;
                report.status = Status::Replaced;
                report.created = plan.created.len() - plan.replaced.len();
                report.changed = plan.reshaped.len() + plan.replaced.len();
                report.deleted = plan.deleted.len();
                report.kept = plan.kept;
            }
            (Change::Rebuild { gone }, Some(rec)) => {
                let held = |k: &str| d.held.edited.contains(k) || d.held.removed.contains(k);
                let mut added = links_of(&d.run.parts, &receipt.created, &receipt.copied);
                // a part the person changed or deleted is not made a second time
                let extra: Vec<Ref> = added
                    .iter()
                    .filter(|p| held(&p.key))
                    .filter_map(|p| Some(Ref::id(cat_of(&p.tbl).ok()?, p.el)))
                    .collect();
                if !extra.is_empty() {
                    let mut del = Envelope::new(env.actor.clone(), &env.title);
                    del.groups.push(Group {
                        id: 1,
                        title: env.title.clone(),
                        ops: vec![Op::Delete { target: Targets::Refs { refs: extra } }],
                        depends_on: vec![],
                        why: String::new(),
                    });
                    m.lower_envelope_in_atomic(&del)
                        .map_err(|e| ddc_model::Error::Invalid(e.to_string()))?;
                }
                added.retain(|p| !held(&p.key));
                let part = |k: &str| !k.starts_with(EXTRA_KEY);
                let old: HashSet<&str> = gone.iter().map(|p| p.key.as_str()).filter(|k| part(k)).collect();
                let new: HashSet<&str> = added.iter().map(|p| p.key.as_str()).filter(|k| part(k)).collect();
                report.status = Status::Replaced;
                report.created = new.difference(&old).count();
                report.changed = new.intersection(&old).count();
                report.deleted = old.difference(&new).count();
                let keys: Vec<String> = gone.iter().map(|p| p.key.clone()).collect();
                m.recipe_update(rec.id, &d.params, &d.run.hash, version, &keys, &added, &[])?;
                m.recipe_set_script(rec.id, text)?;
            }
            _ => {
                let added = links_of(&d.run.parts, &receipt.created, &receipt.copied);
                report.created = receipt.created.len();
                let rec = Recipe {
                    id: 0,
                    name: recipe_name(file),
                    script: text.to_string(),
                    params_json: d.params.clone(),
                    hash: d.run.hash.clone(),
                    version,
                };
                m.recipe_add(&rec, &added)?;
            }
        }
        Ok(())
    });
    if let Err(e) = applied {
        // the op index is the script's: say which line made it
        let shift = match &d.change {
            Change::New => Some(0),
            Change::Rebuild { gone } => Some(usize::from(!gone.is_empty())),
            Change::Rerun(_) => None,
        };
        let at = shift
            .and_then(|s| (e.op? as usize).checked_sub(s))
            .and_then(|i| d.run.line_of_op(i))
            .map(|l| format!(" (made by {}, line {l})", file.display()))
            .unwrap_or_default();
        return Err(format!("rejected: {e}{at}"));
    }
    report.held_edited = d.held.edited.iter().cloned().collect();
    report.held_removed = d.held.removed.iter().cloned().collect();
    Ok(report)
}

pub(crate) fn save(model: &mut ddc_model::Model, out: &Path, force: bool) -> Result<Vec<String>, String> {
    let ext = load::ext_of(out);
    if ext == "ddc" {
        export::check_new(out, &[], force)?;
        let tmp = out.with_extension("ddc.part");
        model
            .save_project_to(&tmp, &mut |_, _| Ok(()))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, out).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })?;
        Ok(vec![])
    } else {
        let f = Format::parse(&ext)
            .map_err(|_| format!("output must be .ddc, .ifc, .xlsx or .csv, got .{ext}"))?;
        export::write(model, f, out, force)
    }
}

fn execute(a: &RunArgs, quiet: bool) -> Outcome {
    let mut o = Outcome::default();
    let t = Instant::now();
    let mut inputs: Vec<&Path> = a.scripts.iter().map(PathBuf::as_path).collect();
    if !a.update {
        inputs.extend(a.project.as_deref());
    }
    let checked = export::check_out(&a.out, &inputs).and_then(|()| {
        if a.update && load::ext_of(&a.out) != "ddc" {
            return Err("--update writes a model back: --out must be a .ddc".into());
        }
        export::check_new(&a.out, &[], a.force || a.update)
    });
    if let Err(e) = checked {
        o.steps.push(Step::fail("check", t, e));
        return o;
    }
    let mut texts = vec![];
    for p in &a.scripts {
        match std::fs::read(p).map_err(|e| e.to_string()).and_then(|b| ddc_script::decode_source(&b)) {
            Ok(s) => texts.push(s),
            Err(e) => {
                let why = format!("cannot read {}: {e}", p.display());
                o.steps.push(Step::fail("script", t, why));
                return o;
            }
        }
    }
    let again = a.update && a.out.exists();
    let source = if again { Some(a.out.as_path()) } else { a.project.as_deref() };
    let loaded = match source {
        Some(p) => {
            progress(quiet, &format!("opening {}", p.display()));
            guarded(|| load::load(p))
        }
        None => guarded(|| crate::new::fresh(a.levels).map(load::Loaded::of)),
    };
    let mut loaded = match loaded {
        Ok(l) => l,
        Err(e) => {
            o.steps.push(Step::fail("open", t, e));
            return o;
        }
    };
    let work = match ddc_model::tool_steps::ToolWork::begin(&loaded.model) {
        Ok(w) => w,
        Err(e) => {
            o.steps.push(Step::fail("open", t, e.to_string()));
            return o;
        }
    };
    o.steps.push(Step::pass("open", t, None, loaded.warnings.clone()));

    let t = Instant::now();
    let level = match &a.level {
        Some(n) => loaded.model.level_list().map(|v| v.into_iter().find(|l| &l.1 == n)),
        None => loaded.model.ground_level(),
    };
    let level = match level {
        Ok(l) => l,
        Err(e) => {
            o.steps.push(Step::fail("script", t, format!("cannot read the levels: {e}")));
            return o;
        }
    };
    let Some(level) = level else {
        let why = match &a.level {
            Some(n) => {
                let names: Vec<String> = loaded
                    .model
                    .level_list()
                    .map(|v| v.into_iter().map(|l| l.1).collect())
                    .unwrap_or_default();
                if names.is_empty() {
                    format!("no level named '{n}'")
                } else {
                    format!("no level named '{n}'; the model has: {}", names.join(", "))
                }
            }
            None => "the model has no level: add one before running a script".into(),
        };
        o.steps.push(Step::fail("script", t, why));
        return o;
    };
    let access = match crate::access_of(&loaded.model, a.ignore_access) {
        Ok(x) => x,
        Err(e) => {
            o.steps.push(Step::fail("script", t, e));
            return o;
        }
    };
    let ctx = Ctx { a, quiet, level: Ref::id(Cat::Level, level.0) };
    let total = a.scripts.len();
    let mut failed = false;
    // names of `--param` no script has declared yet
    let mut unused: BTreeSet<&str> = a.params.iter().map(|p| p.0.as_str()).collect();
    for (i, (file, text)) in a.scripts.iter().zip(&texts).enumerate() {
        if failed {
            o.reports.push(Report::new(file, Status::NotRun));
            continue;
        }
        let t = Instant::now();
        let here = format!("script {}/{total} {}", i + 1, file.display());
        progress(ctx.quiet, &format!("{here}: running"));
        let drafted = ctx.draft(&loaded.model, i, text, &mut o);
        let mut warn = vec![];
        if i == 0 && a.level.is_none() && level.2.abs() > 1e-9 {
            warn.push(format!(
                "no --level given and no level at elevation 0: using '{}' at {} m; solids are placed relative to it",
                level.1, level.2
            ));
        }
        let done = match drafted {
            Ok(None) => {
                o.steps.push(Step::pass("script", t, None, warn));
                None
            }
            Ok(Some(d)) => {
                o.steps.push(Step::pass("script", t, None, warn));
                let t = Instant::now();
                progress(ctx.quiet, &format!("{here}: applying"));
                let mut tick = |done: usize, all: usize| progress(ctx.quiet, &format!("{here}: applying {done}/{all}"));
                match guarded(|| apply(&mut loaded.model, &access, file, text, &d, &mut tick)) {
                    Ok(r) => {
                        o.created += r.created;
                        o.steps.push(Step::pass("apply", t, None, vec![]));
                        Some(r)
                    }
                    Err(e) => {
                        o.steps.push(Step::fail("apply", t, e));
                        failed = true;
                        Some(Report::new(file, Status::Failed))
                    }
                }
            }
            Err(e) => {
                o.steps.push(Step::fail("script", t, e));
                failed = true;
                Some(Report::new(file, Status::Failed))
            }
        };
        if let Some(r) = done {
            o.reports.push(r);
        }
        if let Some(r) = o.reports.last_mut() {
            r.ms = crate::ms(t);
        }
    }
    unused.retain(|n| !o.declared.contains(*n));
    if !failed && total > 1 {
        if let Some(name) = unused.first() {
            let why = format!("`{name}` is not a parameter of any of the scripts");
            o.steps.push(Step::fail("params", Instant::now(), why));
            failed = true;
        }
    }
    let wrote = o.reports.iter().any(Report::wrote);
    if failed && !(a.keep_done && wrote) {
        o.saved = wrote.then_some(false);
        return o;
    }
    if again && !wrote {
        return o;
    }
    let t = Instant::now();
    progress(quiet, &format!("writing {}", a.out.display()));
    let out = a.out.to_string_lossy().into_owned();
    let r = guarded(|| {
        work.end(&loaded.model, true).map_err(|e| e.to_string())?;
        save(&mut loaded.model, &a.out, a.force || a.update)
    })
    .map(|w| (Some(out), w));
    o.saved = Some(r.is_ok());
    o.steps.push(Step::of("save", t, r));
    o
}

/// Returns (stdout text, exit code). A failed script fails the run and nothing is saved,
/// unless `--keep-done` asks for what the scripts before it built.
pub fn run(a: &RunArgs, json_out: bool, quiet: bool) -> (String, i32) {
    let o = execute(a, quiet);
    let code = if o.steps.iter().all(|s| s.ok) {
        EXIT_OK
    } else {
        EXIT_FAILED
    };
    if json_out {
        let scripts: Vec<String> = a.scripts.iter().map(|p| p.display().to_string()).collect();
        let j = json!({
            "schema": LOG_SCHEMA, "command": "run", "exit": code,
            "project": a.project.as_ref().map(|p| p.to_string_lossy()), "script": scripts.first(),
            "scripts": o.reports.iter().map(Report::to_json).collect::<Vec<_>>(),
            "out": a.out.to_string_lossy(), "saved": o.saved == Some(true),
            "created": o.created, "hash": o.hash, "log": o.log,
            "script_error": o.script_error.as_ref().map(|(f, e)| script_json(e, f)),
            "steps": o.steps.iter().map(Step::to_json).collect::<Vec<_>>(),
        });
        return (j.to_string(), code);
    }
    let mut s = String::new();
    for l in &o.log {
        s += &format!("print: {l}\n");
    }
    let total = a.scripts.len();
    for (i, r) in o.reports.iter().enumerate() {
        s += &r.text(i + 1, total);
    }
    // the script's own hint, when it has one, is the next step of the failed step
    let script_hint = o.script_error.as_ref().map(|(_, e)| e.hint.clone()).filter(|h| !h.is_empty());
    let hint = script_hint.unwrap_or_else(|| crate::hint_for("run"));
    let mut failed = false;
    for st in &o.steps {
        if let Some(e) = &st.error {
            s += &crate::error_hint(&st.name, e, &hint);
            failed = true;
        }
    }
    if let Some((_, se)) = o.script_error.as_ref().filter(|_| !failed) {
        if !se.hint.is_empty() {
            s += &format!("hint: {}\n", se.hint);
        }
    }
    let out = a.out.display();
    match (code == EXIT_OK, o.saved) {
        (true, Some(true)) => s += &format!("ok: {} elements created, saved {out}\n", o.created),
        (true, _) => s += &format!("ok: nothing changed, {out} left as it is\n"),
        (false, Some(true)) => s += &format!("saved {out} with what the scripts before the failure built\n"),
        (false, Some(false)) => {
            s += "nothing saved: the scripts before the failure ran, but were not written (--keep-done writes them)\n"
        }
        (false, None) => {}
    }
    (s, code)
}
