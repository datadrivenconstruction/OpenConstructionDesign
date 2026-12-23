// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc gen`: a `ddc-brief/1` document becomes a generator spec, the spec becomes a model.
//!
//! Every brief field ends up in one of three places: used (`mapped`), or named in `unsupported`
//! with the reason. Values the mapping had to derive are in `derived`. Nothing is dropped
//! silently and no number is invented: a missing room area is derived from the unit area with
//! the weights of the generator's own apartment template, and said so.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ddc_gen::project::{self, merge_patch, ProjectSpec};
use serde_json::{json, Map, Value};

use crate::ai::plan::{compile_one, CompileCx, PlanOp};
use crate::ai::project_plan::{self, ProjectOp};
use crate::editor::Editor;

#[derive(Debug)]
pub enum GenError {
    /// The brief does not follow `ddc-brief/1`.
    Schema(Vec<String>),
    /// Values the generator needs are not confirmed by a person.
    Unconfirmed(Vec<String>),
    /// The brief asks for something the generator cannot build.
    Unsupported(String),
    /// The generator spec or the building was refused.
    Spec(String),
    Save(String),
}

impl GenError {
    pub fn kind(&self) -> &'static str {
        match self {
            GenError::Schema(_) => "brief_invalid",
            GenError::Unconfirmed(_) => "unconfirmed",
            GenError::Unsupported(_) => "unsupported",
            GenError::Spec(_) => "spec",
            GenError::Save(_) => "save",
        }
    }
}

impl std::fmt::Display for GenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GenError::Schema(v) => write!(f, "the brief does not follow ddc-brief/1: {}", v.join("; ")),
            GenError::Unconfirmed(v) => write!(
                f,
                "values the generator needs are not confirmed (status proposed or default): {}",
                v.join(", ")
            ),
            GenError::Unsupported(s) | GenError::Spec(s) | GenError::Save(s) => f.write_str(s),
        }
    }
}

/// The spec and what became of every brief field.
#[derive(Debug, Default)]
pub struct Mapped {
    pub spec: Value,
    /// JSON pointers of the brief the spec was built from.
    pub mapped: Vec<String>,
    /// Pointers the generator has no input for, with the reason.
    pub unsupported: Vec<Value>,
    /// Values the mapping computed or approximated.
    pub derived: Vec<Value>,
}

/// Room kinds with an area in the generator's two-room apartment template (m2).
fn template_area(kind: &str) -> Option<f64> {
    Some(match kind {
        "living" => 18.0,
        "bedroom" => 13.0,
        "kitchen" => 10.0,
        "bath" => 4.4,
        "wc" => 1.8,
        _ => return None,
    })
}

struct Cx<'a> {
    b: &'a Value,
    used: BTreeSet<String>,
    out: Mapped,
}

impl Cx<'_> {
    fn take(&mut self, ptr: &str) -> Option<Value> {
        let v = self.b.pointer(ptr).filter(|v| !v.is_null()).cloned();
        if v.is_some() {
            self.used.insert(ptr.to_string());
        }
        v
    }

    fn derive(&mut self, ptr: &str, what: impl Into<String>) {
        self.out.derived.push(json!({"pointer": ptr, "what": what.into()}));
    }
}

const KNOWN: [&str; 4] = ["house", "apartment_section", "office", "school"];

fn typology(cx: &mut Cx) -> Result<String, GenError> {
    if let Some(t) = cx.take("/generator/template") {
        let t = t.as_str().unwrap_or_default().to_string();
        return if KNOWN.contains(&t.as_str()) {
            Ok(t)
        } else {
            Err(GenError::Unsupported(format!(
                "generator.template '{t}' has no generator here (known: {})",
                KNOWN.join(", ")
            )))
        };
    }
    let c = cx.take("/use/category").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    Ok(match c.as_str() {
        "residential_single" => "house",
        "residential_multi" => "apartment_section",
        "office" => "office",
        "school" | "kindergarten" => "school",
        other => {
            return Err(GenError::Unsupported(format!(
                "use.category '{other}' has no generator template: pin generator.template to one of {}",
                KNOWN.join(", ")
            )))
        }
    }
    .to_string())
}

fn room(cx: &mut Cx, ptr: &str, r: &Value, area: Option<f64>) -> Value {
    let mut o = Map::new();
    for k in ["kind", "name", "count"] {
        if cx.take(&format!("{ptr}/{k}")).is_some() {
            o.insert(k.into(), r[k].clone());
        }
    }
    if let Some(a) = area {
        o.insert("area".into(), json!(a));
    }
    Value::Object(o)
}

/// Rooms of one unit with their areas: the stated ones, the rest from the generator's own
/// apartment template. The unit area is not an input of the generator (it sizes rooms, then adds
/// hall, walls and circulation); the log compares the two.
fn unit_rooms(cx: &mut Cx, ptr: &str, unit: &Value) -> Vec<Value> {
    let rooms = unit["rooms"].as_array().cloned().unwrap_or_default();
    let mut out = vec![];
    let mut total = 0.0;
    for (j, r) in rooms.iter().enumerate() {
        let rp = format!("{ptr}/rooms/{j}");
        let k = r["kind"].as_str().unwrap_or_default();
        let area = match r["area_m2"].as_f64() {
            Some(a) => {
                cx.used.insert(format!("{rp}/area_m2"));
                a
            }
            None => {
                let (a, how) = match template_area(k) {
                    Some(a) => (a, "area of the generator's apartment template"),
                    None => (
                        project::limits::ROOM_AREA.min,
                        "smallest area the generator accepts; the builder sizes this room",
                    ),
                };
                cx.derive(&format!("{rp}/area_m2"), format!("{a} m2: {how}"));
                a
            }
        };
        if k != "hall" {
            total += area * r["count"].as_u64().unwrap_or(1) as f64;
        }
        out.push(room(cx, &rp, r, Some(area)));
    }
    if let Some(u) = unit["area_m2"].as_f64() {
        let up = format!("{ptr}/area_m2");
        cx.out.unsupported.push(json!({
            "pointer": up,
            "reason": format!("the generator sizes rooms, not units: rooms add up to {total:.1} m2 against {u} m2 asked, hall and walls come on top"),
        }));
        cx.used.insert(up);
    }
    out
}

/// Maps the brief to a generator spec without building anything.
pub fn map_brief(brief: &Value) -> Result<Mapped, GenError> {
    let mut cx = Cx { b: brief, used: BTreeSet::new(), out: Mapped::default() };
    let typ = typology(&mut cx)?;
    let mut spec = Map::new();
    spec.insert("typology".into(), json!(typ));
    if let Some(n) = cx.take("/name") {
        spec.insert("name".into(), n);
    }
    if let Some(l) = cx.take("/locale") {
        let l = l.as_str().unwrap_or_default();
        let lang = if l == "ru" || l.starts_with("ru-") { "ru" } else { "en" };
        if l != lang && !l.starts_with(&format!("{lang}-")) {
            cx.derive("/locale", format!("locale '{l}' is not a generator language: names are written in English"));
        }
        spec.insert("lang".into(), json!(lang));
    }
    let floors = cx.take("/massing/floors_above").and_then(|v| v.as_u64()).unwrap_or(1);
    spec.insert("floors".into(), json!(floors));
    if let Some(h) = cx.take("/massing/floor_height_m") {
        spec.insert("floor_height".into(), h);
    }
    let (w, d) = (cx.take("/massing/footprint/width_m"), cx.take("/massing/footprint/depth_m"));
    if w.is_some() || d.is_some() {
        spec.insert("footprint".into(), json!({"width": w, "depth": d}));
    }
    if let Some(l) = cx.take("/massing/lift") {
        spec.insert("lift".into(), l);
    }
    if let Some(g) = cx.take("/structure/grid_m") {
        spec.insert("grid".into(), g);
    }
    // piles are not built: the pointer stays unused and is reported as such
    let found = brief.pointer("/structure/foundation").and_then(|v| v.as_str()).map(String::from);
    match found.as_deref() {
        Some(k @ ("raft" | "strip")) => {
            cx.take("/structure/foundation");
            spec.insert("foundation".into(), json!(k));
            let what = if k == "raft" { "raft 0.40 m thick under the footprint (brief gives no thickness)" } else { "strips 0.60 m wide, 0.50 m deep under exterior and party walls (brief gives no size)" };
            cx.derive("/structure/foundation", what.to_string());
        }
        Some(_) | None => {}
    }
    if let Some(r) = cx.take("/envelope/roof") {
        let k = r.as_str().unwrap_or_default();
        let kind = if k == "flat" { "flat" } else { "pitched" };
        if k != "flat" && k != "gable" {
            cx.derive("/envelope/roof", format!("'{k}' is built as a pitched roof"));
        }
        let mut roof = Map::new();
        roof.insert("kind".into(), json!(kind));
        if let Some(s) = cx.take("/envelope/roof_slope_deg") {
            roof.insert("slope".into(), s);
        }
        spec.insert("roof".into(), Value::Object(roof));
    } else if let Some(s) = cx.take("/envelope/roof_slope_deg") {
        spec.insert("roof".into(), json!({"slope": s}));
    }

    if let Some(units) = brief.pointer("/programme/units").and_then(|v| v.as_array()).cloned() {
        if typ == "apartment_section" || typ == "house" {
            let mut apts = vec![];
            for (i, u) in units.iter().enumerate() {
                let p = format!("/programme/units/{i}");
                cx.used.insert(format!("{p}/name"));
                cx.used.insert(format!("{p}/count"));
                let total = u["count"].as_u64().unwrap_or(1);
                // the brief counts the units of the whole building, the spec those of one floor
                let per = total.div_ceil(floors.max(1)).max(1);
                if per * floors != total {
                    cx.derive(
                        &format!("{p}/count"),
                        format!("{total} units over {floors} floors: {per} per floor, {} in all", per * floors),
                    );
                }
                let rooms = unit_rooms(&mut cx, &p, u);
                apts.push(json!({"name": u["name"], "count": per, "rooms": rooms}));
            }
            spec.insert("apartments".into(), Value::Array(apts));
        } else {
            for i in 0..units.len() {
                cx.out.unsupported.push(json!({
                    "pointer": format!("/programme/units/{i}"),
                    "reason": format!("the {typ} generator takes rooms, not dwelling units"),
                }));
                cx.used.insert(format!("/programme/units/{i}"));
            }
        }
    }
    if let Some(spaces) = brief.pointer("/programme/spaces").and_then(|v| v.as_array()).cloned() {
        let (mut all, mut ground) = (vec![], vec![]);
        for (i, s) in spaces.iter().enumerate() {
            let p = format!("/programme/spaces/{i}");
            let floors_of: Vec<i64> = s["floors"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            cx.used.insert(format!("{p}/floors"));
            let area = s["area_m2"].as_f64();
            let Some(area) = area else {
                cx.out.unsupported.push(json!({"pointer": p, "reason": "no area_m2: the generator needs the area of every room"}));
                cx.used.insert(p);
                continue;
            };
            cx.used.insert(format!("{p}/area_m2"));
            let r = room(&mut cx, &p, s, Some(area));
            match floors_of.as_slice() {
                [] => all.push(r),
                [0] => ground.push(r),
                f if f.iter().all(|x| *x < 0) => {
                    cx.out.unsupported.push(json!({"pointer": p, "reason": "storeys below ground are not generated"}));
                }
                _ => {
                    cx.out.unsupported.push(json!({"pointer": p, "reason": "the generator places a room on every floor or on the ground floor only"}));
                }
            }
        }
        if !all.is_empty() {
            spec.insert("rooms".into(), Value::Array(all));
        }
        if !ground.is_empty() {
            spec.insert("ground_rooms".into(), Value::Array(ground));
        }
    }
    country_norms(&mut cx, &mut spec);
    // the budget is checked after the build against the rates the model holds, not by the generator
    for p in ["/budget/amount", "/budget/currency", "/budget/includes_vat", "/budget/cost_groups"] {
        cx.take(p);
    }
    let mut spec = Value::Object(spec);
    if let Some(o) = cx.take("/generator/spec_overrides") {
        merge_patch(&mut spec, &o);
        cx.derive("/generator/spec_overrides", "merged into the spec as written, last");
    }

    // every leaf nothing consumed is reported
    let skip: BTreeSet<&str> =
        ["schema", "brief_id", "project_id", "version", "provenance", "questions"].into();
    let mut leaves = vec![];
    if let Some(o) = brief.as_object() {
        for (k, v) in o {
            if !skip.contains(k.as_str()) {
                leaves_of(&format!("/{k}"), v, &mut leaves);
            }
        }
    }
    let have: BTreeSet<String> =
        cx.out.unsupported.iter().filter_map(|u| u["pointer"].as_str().map(String::from)).collect();
    for p in leaves {
        let covered = cx.used.contains(&p)
            || have.iter().any(|h| p == *h || p.starts_with(&format!("{h}/")))
            || cx.used.iter().any(|u| p.starts_with(&format!("{u}/")));
        if !covered {
            cx.out.unsupported.push(json!({"pointer": p, "reason": reason(&p)}));
        }
    }
    cx.out.unsupported.sort_by(|a, b| a["pointer"].as_str().cmp(&b["pointer"].as_str()));
    cx.out.spec = spec;
    cx.out.mapped = cx.used.into_iter().collect();
    Ok(cx.out)
}

/// `/norm_pack`, else the pack nearest to `/country`: the rules the pack sets go in as the
/// spec's `norms`, the lowest layer a brief or the project may still override.
fn country_norms(cx: &mut Cx, spec: &mut Map<String, Value>) {
    use ddc_model::checks::norm_pack::{nearest_pack, PackSet};
    let pack = cx.take("/norm_pack").and_then(|v| v.as_str().map(str::to_string));
    let country = cx.take("/country").and_then(|v| v.as_str().map(str::to_string));
    let (ptr, wanted) = match (&pack, &country) {
        (Some(p), _) => ("/norm_pack", p.to_lowercase()),
        (None, Some(c)) => ("/country", c.to_lowercase()),
        (None, None) => return,
    };
    let set = PackSet::shipped();
    let id = nearest_pack(&set, &wanted);
    if id != wanted {
        cx.derive(ptr, format!("no norm pack '{wanted}': the nearest, '{id}', is used"));
    }
    match set.resolve(&id) {
        Ok(p) => {
            spec.insert("norms".into(), crate::ai::norm_tools::rule_norms(&p));
            cx.derive(ptr, format!("rules of norm pack '{id}' set as the norms layer of the spec"));
        }
        Err(e) => {
            cx.out.unsupported.push(json!({"pointer": ptr, "reason": format!("norm pack '{id}' cannot be read: {e}")}));
        }
    }
}

/// What the build costs against the brief's budget, from the material rates the model holds.
/// `within` is false when the priced part alone is over, true when everything is priced and
/// under, and null when rates are missing: the generator invents no prices.
fn budget_verdict(brief: &Value, m: &mut ddc_model::Model) -> Option<Value> {
    let b = brief.get("budget")?;
    let amount = b["amount"].as_f64()?;
    let layers = ddc_io::takeoff::collect_layers(m).ok()?;
    let rows: Vec<_> = layers.into_iter().map(|(_, l)| l).collect();
    let est = ddc_io::takeoff::estimate(m, &rows).ok()?;
    let within = if est.total > amount {
        Some(false)
    } else if est.unpriced.is_empty() && !est.lines.is_empty() {
        Some(true)
    } else {
        None
    };
    Some(json!({
        "amount": amount,
        "currency": b["currency"],
        "estimated": est.total,
        "priced_lines": est.lines.len(),
        "unpriced_materials": est.unpriced,
        "unpriced": est.gaps.iter().map(|g| json!({
            "material": g.material,
            "reason": match &g.reason {
                ddc_io::takeoff::GapReason::NoRate => "no rate".to_string(),
                ddc_io::takeoff::GapReason::UnitNotAvailable(u) => format!("rate per {u} needs a quantity the layers do not have"),
            },
            "layers": g.layers,
            "area_m2": g.area_m2,
            "volume_m3": g.volume_m3,
        })).collect::<Vec<_>>(),
        "complete": est.complete(),
        "priced_percent": est.priced_percent().floor(),
        "note": est.note(&ddc_io::words::model_lang(m, "en")),
        "within": within,
    }))
}

fn reason(p: &str) -> &'static str {
    match p.split('/').nth(1).unwrap_or_default() {
        "site" => "the generator has no site model: the plot, setbacks and limits are not used",
        "quality_level" => "the generator has no rule that a quality level changes",
        "budget" => "the budget is not an input of the generator",
        "structure" => "the generator builds one structural system",
        "country" | "norm_pack" | "depth_level" => "norms and depth are applied in the editor, not by the generator",
        "generator" => "the generator has no such setting",
        _ => "the generator has no input for this field",
    }
}

fn leaves_of(ptr: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, x) in o {
                leaves_of(&format!("{ptr}/{k}"), x, out);
            }
        }
        Value::Array(a) if !a.is_empty() && a.iter().all(|x| x.is_object()) => {
            for (i, x) in a.iter().enumerate() {
                leaves_of(&format!("{ptr}/{i}"), x, out);
            }
        }
        Value::Null => {}
        _ => out.push(ptr.to_string()),
    }
}

/// Pointers the generator uses whose provenance says a person has not confirmed them.
pub fn unconfirmed(brief: &Value, mapped: &[String]) -> Vec<String> {
    let Some(pv) = brief["provenance"].as_object() else { return vec![] };
    let mut out = BTreeSet::new();
    for (k, v) in pv {
        if v["status"].as_str() == Some("confirmed") {
            continue;
        }
        let hit = mapped.iter().any(|m| m == k || m.starts_with(&format!("{k}/")) || k.starts_with(&format!("{m}/")));
        if hit {
            out.insert(format!("{k} ({})", v["status"].as_str().unwrap_or("unknown")));
        }
    }
    out.into_iter().collect()
}

#[derive(Debug)]
pub struct Report {
    pub spec: Value,
    pub mapped: Vec<String>,
    pub unsupported: Vec<Value>,
    pub derived: Vec<Value>,
    pub summary: Value,
    pub counts: BTreeMap<String, i64>,
    /// What was built under the building (`kind`, `count`, `keys`, sizes); `None` when the brief has none.
    pub foundation: Option<Value>,
    /// Routing metrics of the services, per system.
    pub mep: Value,
    /// The cost of what was built against the brief's budget, when the brief has one.
    pub budget: Option<Value>,
}

/// Checks the brief, maps it, builds the project and saves it to `out` (a `.ddc`).
pub fn generate(brief: &Value, out: &Path) -> Result<Report, GenError> {
    let (mut ed, report) = build(brief)?;
    ed.save_project_as(out).map_err(|e| GenError::Save(e.to_string()))?;
    Ok(report)
}

/// The assistant tool call that drafts `brief` as a plan item for the person's review (preview,
/// then Apply), as the desktop assistant does: `generate_project` on a model without a generated
/// project, else `revise_project` of the newest stored one. Unconfirmed fields are named in `why`.
pub fn brief_tool_call(m: &ddc_model::Model, brief: &Value) -> Result<Value, GenError> {
    ddc_io::contract::validate(ddc_io::contract::Doc::Brief, brief).map_err(GenError::Schema)?;
    let mut mapped = map_brief(brief)?;
    crate::ai::norm_tools::own_over_norms(m, &mut mapped.spec).map_err(|e| GenError::Spec(e.to_string()))?;
    let open = unconfirmed(brief, &mapped.mapped);
    let mut why = if open.is_empty() {
        "Brief confirmed in the ERP".to_string()
    } else {
        format!("Brief from the ERP; not confirmed yet: {}", open.join(", "))
    };
    if why.chars().count() > 290 {
        why = why.chars().take(287).collect::<String>() + "...";
    }
    let stored = project_plan::stored(m).map_err(|e| GenError::Spec(e.to_string()))?;
    Ok(match stored.last() {
        Some((pid, _)) => json!({"name": "revise_project", "args": {"project": pid, "changes": mapped.spec, "why": why}}),
        None => {
            let title: String = brief["name"].as_str().unwrap_or("Project from the ERP brief").chars().take(80).collect();
            json!({"name": "generate_project", "args": {"spec": mapped.spec, "title": title, "why": why}})
        }
    })
}

/// Checks the brief, maps it and builds the project in an in-memory editor (no file).
pub fn build(brief: &Value) -> Result<(Editor, Report), GenError> {
    ddc_io::contract::validate(ddc_io::contract::Doc::Brief, brief).map_err(GenError::Schema)?;
    let m = map_brief(brief)?;
    let bad = unconfirmed(brief, &m.mapped);
    if !bad.is_empty() {
        return Err(GenError::Unconfirmed(bad));
    }
    let (mut ed, summary, mep, foundation) = build_spec(&m.spec)?;
    let mut counts = BTreeMap::new();
    for (k, n) in crate::headless_file::counts(&ed.model) {
        counts.insert(k.to_string(), n);
    }
    let budget = budget_verdict(brief, &mut ed.model);
    let report = Report {
        spec: m.spec,
        mapped: m.mapped,
        unsupported: m.unsupported,
        derived: m.derived,
        summary,
        counts,
        foundation,
        mep,
        budget,
    };
    Ok((ed, report))
}

/// A generator spec (`typology`, `floors`, `footprint` ...) built into a model: the editor,
/// the project summary, the routing metrics and the foundation.
pub fn build_spec(spec: &Value) -> Result<(Editor, Value, Value, Option<Value>), GenError> {
    // the parse, the build and the gates: the full text of what is wrong
    let built = project_plan::build(spec).map_err(GenError::Spec)?;
    let _: &ProjectSpec = &built.spec;
    let summary = project_plan::summary(&built);
    let mep = ddc_gen::project::route_metrics(&built.project, built.spec.origin);
    let mut ed = Editor::new_in_memory().map_err(|e| GenError::Spec(e.to_string()))?;
    ed.reload().map_err(|e| GenError::Spec(e.to_string()))?;
    let op = PlanOp::Project(ProjectOp { input: spec.clone(), level: ed.level, slot0: 0, pid: "P1".into() });
    let mut slots = std::collections::HashMap::new();
    let sets = crate::ai::sets::Sets::default();
    {
        let mut cx = CompileCx {
            ed: &mut ed,
            slots: &mut slots,
            sets: &sets,
            gens: &[],
            rules: &[],
            declared: Default::default(),
            skips: vec![],
        };
        // the scratch copy is the model: the compiled steps are already written to it
        compile_one(&mut cx, &op).map_err(|e| GenError::Spec(e.0))?;
    }
    let foundation = crate::link::foundation::build(&mut ed, &built.spec, &built.project).map_err(GenError::Spec)?;
    Ok((ed, summary, mep, foundation))
}

/// `ddc-app --generate spec.json --out x.ddc [--force]`: a generator spec built and saved with
/// no window; `None` without `--generate`, else the exit code (0 saved, 2 nothing saved).
/// Each phase is announced on stderr with its time; stdout carries the one result line.
pub fn handle_cli(argv: &[String]) -> Option<i32> {
    let i = argv.iter().position(|s| s == "--generate")?;
    let arg = |j: usize| argv.get(j).filter(|s| !s.starts_with("--"));
    let out = argv.iter().position(|s| s == "--out").and_then(|j| arg(j + 1));
    let (Some(spec), Some(out)) = (arg(i + 1), out) else {
        eprintln!("error: --generate <spec.json> --out <model.ddc> [--force]");
        return Some(2);
    };
    let started = web_time::Instant::now();
    let mut say = |phase: &str| eprintln!("[{:5.1}s] {phase}", started.elapsed().as_secs_f64());
    match generate_spec_file_with(Path::new(spec), Path::new(out), argv.iter().any(|s| s == "--force"), &mut say) {
        Ok(counts) => {
            println!("generated {spec} -> {out}: {}", serde_json::to_string(&counts).unwrap_or_default());
            Some(0)
        }
        Err(e) => {
            eprintln!("error: {e}");
            Some(2)
        }
    }
}

/// Builds the generator spec in `spec` and saves it as `out`; an existing `out` stays unless `force`.
pub fn generate_spec_file(spec: &Path, out: &Path, force: bool) -> Result<BTreeMap<String, i64>, String> {
    generate_spec_file_with(spec, out, force, &mut |_| {})
}

/// [`generate_spec_file`] announcing each phase (reading, building, saving) to `say`.
/// Every error names the file and the step it came from, and nothing is written before the
/// build succeeded.
pub fn generate_spec_file_with(
    spec: &Path,
    out: &Path,
    force: bool,
    say: &mut dyn FnMut(&str),
) -> Result<BTreeMap<String, i64>, String> {
    if out.exists() && !force {
        return Err(format!("{} exists: pass --force to replace it", out.display()));
    }
    if std::fs::canonicalize(spec).ok().zip(std::fs::canonicalize(out).ok()).is_some_and(|(a, b)| a == b) {
        return Err(format!("--out {} is the spec itself; give another file", out.display()));
    }
    say(&format!("reading {}", spec.display()));
    let bytes = std::fs::read(spec).map_err(|e| format!("cannot read the spec {}: {e}", spec.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("the spec {} is not valid JSON: {e}", spec.display()))?;
    if !v.is_object() {
        return Err(format!("the spec {} must be a JSON object ({{\"typology\": ..., \"floors\": ...}})", spec.display()));
    }
    say("building the model (levels, walls, rooms, networks, foundation)");
    let (mut ed, ..) = build_spec(&v).map_err(|e| format!("the spec {} is refused: {e}", spec.display()))?;
    let counts: BTreeMap<String, i64> =
        crate::headless_file::counts(&ed.model).into_iter().map(|(k, n)| (k.to_string(), n)).collect();
    let total: i64 = counts.values().sum();
    say(&format!("built {total} elements; saving {}", out.display()));
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty() && !d.exists()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create the folder {}: {e}", dir.display()))?;
    }
    if force && out.exists() {
        std::fs::remove_file(out).map_err(|e| format!("cannot replace {}: {e}", out.display()))?;
    }
    ed.save_project_as(out).map_err(|e| format!("cannot save {}: {e}", out.display()))?;
    say("saved");
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_flag_builds_a_spec_into_a_file() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(handle_cli(&v(&["ddc-app", "--open-project", "x.ddc"])), None);
        assert_eq!(handle_cli(&v(&["ddc-app", "--generate", "spec.json"])), Some(2), "no --out");
        let dir = std::env::temp_dir().join(format!("ddc_gen_flag_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (spec, out) = (dir.join("spec.json"), dir.join("x.ddc"));
        std::fs::write(&spec, r#"{"typology": "house", "floors": 1}"#).unwrap();
        let n = generate_spec_file(&spec, &out, false).unwrap();
        assert!(out.exists() && n.get("wall").copied().unwrap_or(0) > 0, "{n:?}");
        assert!(generate_spec_file(&spec, &out, false).unwrap_err().contains("--force"));
        assert!(generate_spec_file(&spec, &out, true).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generate_flag_reports_phases_and_names_every_failure() {
        let dir = std::env::temp_dir().join(format!("ddc_gen_err_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (spec, out) = (dir.join("spec.json"), dir.join("sub").join("x.ddc"));
        // no spec file
        let e = generate_spec_file(&spec, &out, false).unwrap_err();
        assert!(e.contains("cannot read the spec") && e.contains("spec.json"), "{e}");
        assert!(!out.exists());
        // not JSON, with a byte-order mark in front of valid JSON being fine
        std::fs::write(&spec, "{ typology: house").unwrap();
        let e = generate_spec_file(&spec, &out, false).unwrap_err();
        assert!(e.contains("not valid JSON") && e.contains("line 1"), "{e}");
        std::fs::write(&spec, "[1, 2]").unwrap();
        assert!(generate_spec_file(&spec, &out, false).unwrap_err().contains("must be a JSON object"));
        // the generator refuses the content: named, and nothing written (not even the folder)
        std::fs::write(&spec, r#"{"typology": "no_such_typology", "floors": 1}"#).unwrap();
        let e = generate_spec_file(&spec, &out, false).unwrap_err();
        assert!(e.contains("is refused"), "{e}");
        assert!(!out.exists() && !dir.join("sub").exists());
        // out is the spec
        assert!(generate_spec_file(&spec, &spec, true).unwrap_err().contains("the spec itself"));
        // BOM, phases in order, a missing output folder is made
        std::fs::write(&spec, "\u{feff}{\"typology\": \"house\", \"floors\": 1}").unwrap();
        let mut seen = vec![];
        let n = generate_spec_file_with(&spec, &out, false, &mut |p| seen.push(p.to_string())).unwrap();
        assert!(out.exists() && n["wall"] > 0);
        let order: Vec<&str> = seen.iter().map(|s| s.split_whitespace().next().unwrap()).collect();
        assert_eq!(order, ["reading", "building", "built", "saved"], "{seen:?}");
        assert!(seen[2].contains("elements"), "{seen:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn brief() -> Value {
        json!({
            "schema": "ddc-brief/1", "use": {"category": "residential_single"},
            "country": "DE", "budget": {"amount": 1000.0, "currency": "EUR"}, "quality_level": "high"
        })
    }

    #[test]
    fn country_sets_the_norms_layer_and_no_longer_counts_as_dropped() {
        let m = map_brief(&brief()).unwrap();
        let norms = m.spec["norms"].as_object().expect("norms from the pack of the country");
        assert!(!norms.is_empty());
        let un: Vec<&str> = m.unsupported.iter().filter_map(|u| u["pointer"].as_str()).collect();
        assert!(!un.contains(&"/country") && !un.contains(&"/budget/amount"), "{un:?}");
        // the quality level has no rule to change and is still named
        assert!(un.contains(&"/quality_level"), "{un:?}");
        assert!(m.mapped.contains(&"/country".to_string()));
    }

    #[test]
    fn a_brief_takes_the_values_entered_in_the_project() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let norm = |m: &ddc_model::Model| {
            let brief = include_str!("../../../io/contract/examples/brief.de-residential.json");
            let brief: Value = serde_json::from_str(brief).unwrap();
            brief_tool_call(m, &brief).unwrap()["args"]["spec"]["norms"]["access.route_width"].clone()
        };
        assert!(!norm(&m)["cite"].as_str().unwrap_or("").contains("entered in this project"));
        let own = BTreeMap::from([("access.route_width_min".to_string(), json!(1.45))]);
        m.set_country_values(&own).unwrap();
        assert_eq!(norm(&m)["value"], json!(1.45));
        assert!(norm(&m)["cite"].as_str().unwrap().contains("entered in this project"));
    }

    #[test]
    fn a_pack_named_in_the_brief_wins_and_an_unknown_one_falls_back_with_a_note() {
        let mut b = brief();
        b["norm_pack"] = json!("zz-nowhere");
        let m = map_brief(&b).unwrap();
        assert!(m.derived.iter().any(|d| d["pointer"] == "/norm_pack" && d["what"].as_str().unwrap().contains("nearest")), "{:?}", m.derived);
        assert!(m.spec["norms"].is_object());
    }

    #[test]
    fn the_budget_is_judged_by_the_rates_the_model_holds() {
        use ddc_model::{LayerSpec, MaterialRate, Model, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("EG", 0.0).unwrap();
        let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        m.add_wall(&w).unwrap();
        // no rates: nothing is priced and the verdict says it does not know
        let v = budget_verdict(&brief(), &mut m).unwrap();
        assert_eq!(v["within"], Value::Null);
        assert_eq!(v["unpriced_materials"], json!(["brick"]));
        // the AI is told what is missing: the quantity of each material, that the total is partial, and a sentence
        assert_eq!(v["complete"], json!(false));
        assert_eq!(v["priced_percent"], json!(0.0));
        assert_eq!(v["unpriced"][0]["material"], "brick");
        assert!((v["unpriced"][0]["volume_m3"].as_f64().unwrap() - 3.0).abs() < 1e-6, "{v}");
        assert!(v["note"].as_str().unwrap().contains("brick"), "{v}");
        m.set_material_rate("brick", Some(&MaterialRate { value: 100.0, unit: "m3".into() })).unwrap();
        let v = budget_verdict(&brief(), &mut m).unwrap();
        assert_eq!(v["within"], json!(true), "3 m3 at 100 against 1000: {v}");
        assert_eq!(v["complete"], json!(true));
        assert!(v["note"].is_null(), "{v}");
        m.set_material_rate("brick", Some(&MaterialRate { value: 1000.0, unit: "m3".into() })).unwrap();
        assert_eq!(budget_verdict(&brief(), &mut m).unwrap()["within"], json!(false));
        assert!(budget_verdict(&json!({"schema": "ddc-brief/1"}), &mut m).is_none());
    }

    // the browser build has no `link` feature: the schema gate must hold without it
    #[test]
    fn build_refuses_a_brief_off_the_schema_in_every_build() {
        let e = build(&json!({ "schema": "ddc-brief/1", "nonsense": true })).err().expect("refused");
        assert_eq!(e.kind(), "brief_invalid", "{e}");
    }
}
