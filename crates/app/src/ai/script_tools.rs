// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The chat tools `run_script` and `rerun_recipe`: a geometry script runs in the sandbox of
//! `ddc-script` and its ops envelope becomes one plan item, checked, previewed and diffed like
//! any other. Apply writes the elements and the recipe (script, params, hash) in one step; a
//! rerun with new params touches only the elements the recipe made.

use super::exec::ModelStep;
use super::fmt::{self, Out};
use super::plan::{push, CompileCx, PlanError, PlanOp};
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_ops::{Cat, Envelope, Op, Ref};
use ddc_script::{ErrorKind, GeoScript, LimitKind, Link, RunOpts, Sandbox, ScriptError, ScriptRun};
use serde_json::{json, Map, Value as J};
use std::collections::HashMap;
use std::sync::Arc;

/// Part keys listed in a reply; the counts carry the rest.
const KEYS_SHOWN: usize = 12;

/// One script item of the plan. Slots in `env` are local to the item (0..`slots`).
#[derive(Debug)]
pub struct ScriptItem {
    pub env: Envelope,
    /// Local slot of each op that creates a row, with its part key.
    pub keys: Vec<(u32, String)>,
    /// The recipe a rerun updates; `None` stores a new one.
    pub recipe: Option<i64>,
    /// Keys whose elements the rerun deletes for good.
    pub gone: Vec<String>,
    pub name: String,
    pub script: String,
    pub params_json: String,
    pub hash: String,
    pub slots: u32,
    /// Keys of parts a rerun reshapes in place: their prints are taken anew on Apply.
    pub refit: Vec<String>,
}

/// The active level; the lowest one only when the editor holds none that exists.
fn level_of(ed: &crate::editor::Editor) -> Result<Ref, String> {
    if ed.levels().iter().any(|l| l.0 == ed.level) {
        return Ok(Ref::id(Cat::Level, ed.level));
    }
    ed.model
        .lowest_level()
        .map_err(|e| e.to_string())?
        .map(|l| Ref::id(Cat::Level, l.0))
        .ok_or_else(|| "the model has no level: add one before running a script".to_string())
}

fn script_err(e: ScriptError) -> String {
    let printed: String = e.log.iter().map(|l| format!("
print: {l}")).collect();
    format!("script error at {e}{printed}")
}

/// Runs `script` against the model of `ed` with `params`.
pub fn run(
    ed: &crate::editor::Editor,
    script: &str,
    params: &J,
    allow_many: bool,
) -> Result<ScriptRun, String> {
    run_at(ed, level_of(ed)?, script, params, allow_many, false).map_err(|e| e.1)
}

/// The level a recipe was built on: that of its first element still in the model.
fn recipe_level(ed: &crate::editor::Editor, id: i64) -> Result<Ref, String> {
    let parts = ed.model.recipe_parts(id).map_err(|e| e.to_string())?;
    for p in parts {
        let level: Option<i64> = ed
            .model
            .sql()
            .query_row(&format!("SELECT level FROM {} WHERE id=?1", p.tbl), [p.el], |r| {
                r.get(0)
            })
            .ok()
            .flatten();
        if let Some(l) = level {
            return Ok(Ref::id(Cat::Level, l));
        }
    }
    level_of(ed)
}

fn run_at(
    ed: &crate::editor::Editor,
    level: Ref,
    script: &str,
    params: &J,
    allow_many: bool,
    raised: bool,
) -> Result<ScriptRun, (Option<LimitKind>, String)> {
    let mut opts = RunOpts::new(level, params.clone());
    opts.limits.allow_many = allow_many;
    if raised {
        opts.limits.set_ops(ddc_script::OPS_HARD);
    }
    opts.world = ddc_script::World::for_script(script, &ed.model).map_err(|e| (None, e))?;
    let r = Sandbox.run(script, &opts).map_err(|e| {
        let limit = match e.kind {
            ErrorKind::Limit(k) => Some(k),
            _ => None,
        };
        (limit, script_err(e))
    })?;
    if let Some(i) = r.env.check().first() {
        return Err((None, format!("script output failed the envelope check: {i:?}")));
    }
    Ok(r)
}

fn slots_of(env: &Envelope) -> Vec<u32> {
    env.groups
        .iter()
        .flat_map(|g| g.ops.iter())
        .filter_map(|o| match o {
            // the rows the step lists come in this order (`exec::script_rows`)
            Op::Geometry(g) if g.made_cat().is_some() => o.slot(),
            Op::Create { slot, .. } => Some(*slot),
            _ => None,
        })
        .collect()
}

fn shift(v: &mut J, by: u32) {
    match v {
        J::Object(o) => {
            // a ref to a new element and the element itself (`wall{}`) move together
            let new_ref = matches!(o.get("by").or(o.get("op")).and_then(|b| b.as_str()), Some("new" | "create"));
            let maker = matches!(
                o.get("action").and_then(|a| a.as_str()),
                Some("solid" | "mass" | "gridshell" | "member" | "plate")
            );
            if new_ref || maker {
                if let Some(s) = o.get("slot").and_then(|s| s.as_u64()) {
                    o.insert("slot".into(), json!(s + by as u64));
                }
            }
            o.values_mut().for_each(|x| shift(x, by));
        }
        J::Array(a) => a.iter_mut().for_each(|x| shift(x, by)),
        _ => {}
    }
}

/// The item's envelope with its slots moved to `slot0..`.
pub fn env_at(env: &Envelope, slot0: u32) -> Result<Envelope, String> {
    if slot0 == 0 {
        return Ok(env.clone());
    }
    let mut v = serde_json::to_value(env).map_err(|e| e.to_string())?;
    shift(&mut v, slot0);
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// The ops of the item at `slot0`, as the v1 lowering lists them.
pub fn ops_at(slot0: u32, item: &ScriptItem) -> Result<Vec<Op>, String> {
    Ok(env_at(&item.env, slot0)?
        .groups
        .into_iter()
        .flat_map(|g| g.ops)
        .collect())
}

pub(super) fn compile(
    cx: &mut CompileCx<'_>,
    slot0: u32,
    item: &Arc<ScriptItem>,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let env = env_at(&item.env, slot0).map_err(PlanError)?;
    let makers = slots_of(&env);
    let step = ModelStep::Script {
        env: Box::new(env),
        made: vec![],
        slot0,
        item: item.clone(),
    };
    let ids = push(cx, out, step)?;
    for (slot, id) in makers.into_iter().zip(ids) {
        cx.slots.insert(slot, id);
    }
    if let Some(ModelStep::Script { made, .. }) = out.last() {
        cx.declared.extend(made.iter().cloned());
    }
    Ok(())
}

fn params_out(r: &ScriptRun) -> J {
    let mut o = Map::new();
    for p in &r.params {
        let mut e = Map::new();
        e.insert("value".into(), p.value.clone());
        e.insert("default".into(), p.default.clone());
        if let Some(u) = p.unit {
            e.insert("unit".into(), json!(u));
        }
        o.insert(p.name.clone(), J::Object(e));
    }
    J::Object(o)
}

fn measures_out(r: &ScriptRun) -> J {
    r.measures
        .iter()
        .map(|m| json!({"line": m.line, "value": m.value, "unit": m.unit}))
        .collect()
}

fn keys_out(keys: &[String]) -> J {
    let mut v: Vec<J> = keys
        .iter()
        .take(KEYS_SHOWN)
        .map(|k| json!(fmt::text(k)))
        .collect();
    if keys.len() > KEYS_SHOWN {
        v.push(json!(format!("... {} of {}", KEYS_SHOWN, keys.len())));
    }
    J::Array(v)
}

/// What the draft would do to the model, in one shape an agent can check: nothing is applied
/// before the person's Apply.
fn script_diff(names: &[String], changes: &J) -> J {
    json!({"add": keys_out(names), "change": changes["changed"], "remove": changes["deleted"],
        "counts": changes, "applied": false})
}

fn add(c: &mut Core, a: &J, cx: &CallCx<'_>, item: ScriptItem) -> Result<(u32, J), String> {
    let id = c.next_item_id();
    let slot0 = c.plan.reserve_slots(item.slots.max(1), id);
    let title = super::tools_write::title_of(a);
    let why = super::tools_write::why_of(a);
    let (n, counts) = c.add_item(
        title,
        why,
        PlanOp::Script {
            slot0,
            item: Arc::new(item),
        },
        cx.actor,
    )?;
    let changes = json!({"created": counts.0, "changed": counts.1, "deleted": counts.2});
    Ok((n, changes))
}

/// Lines of a script's output the model sees first.
const LOG_HEAD: usize = 20;
/// Later check, note and audit lines kept after the head.
const LOG_MARKED: usize = 20;

/// The script's output for the model: the first lines, then later check, note and audit lines
/// (a section pick cut short says so in a note), and how many lines were left out.
fn log_out(log: &[String]) -> J {
    let marked = |l: &String| [" check:", " note:", "audit:"].iter().any(|m| l.contains(m));
    let mut out: Vec<String> = log.iter().take(LOG_HEAD).cloned().collect();
    out.extend(log.iter().skip(LOG_HEAD).filter(|l| marked(l)).take(LOG_MARKED).cloned());
    if out.len() < log.len() {
        out.push(format!("({} more lines not shown)", log.len() - out.len()));
    }
    J::from(out)
}

fn stats_out(r: &ScriptRun) -> J {
    json!({
        "elements": r.stats.elements,
        "ops": r.stats.ops,
        "cpu_ms": (r.stats.cpu_ms * 10.0).round() / 10.0,
        "memory_mb": (r.stats.memory_peak as f64 / 1048576.0 * 10.0).round() / 10.0,
    })
}

/// Most characters of a script built from parts.
const MAX_JOINED: usize = ddc_ai::limits::SCRIPT_JOINED.us();

/// A call's script text with the parts kept before it. `None`: a part was kept (`more`) and
/// nothing runs yet. A model whose reply is cut by its output limit cannot send a long
/// script in one call, so it sends it in parts at line boundaries.
pub fn join_parts(parts: &mut String, text: &str, more: bool) -> Result<Option<String>, String> {
    {
        let mut all = std::mem::take(parts);
        if !all.is_empty() && !all.ends_with('\n') {
            all.push('\n');
        }
        all.push_str(text);
        if all.len() > MAX_JOINED {
            return Err(format!("the parts add up to more than {MAX_JOINED} characters"));
        }
        if more {
            *parts = all;
            Ok(None)
        } else {
            Ok(Some(all))
        }
    }
}

/// `run_script{script, params, allow_many}`: a new recipe as a draft item.
pub fn run_script(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let text = a["script"].as_str().ok_or("script must be text")?;
    let more = a["more"].as_bool().unwrap_or(false);
    let Some(script) = join_parts(&mut c.script_parts, text, more)? else {
        let mut o = Out::new(c.max_chars);
        o.put("kept", &json!(true));
        o.put(
            "next",
            &json!("part stored, nothing ran; send the next part with run_script, more=true until the last part, which has more=false"),
        );
        return Ok(o.finish().into());
    };
    let params = match &a["params"] {
        J::Null => json!({}),
        p => p.clone(),
    };
    let r = run(
        &c.ed,
        &script,
        &params,
        a["allow_many"].as_bool().unwrap_or(false),
    )?;
    let keys: Vec<(u32, String)> = r.parts.iter().map(|p| (p.slot, p.key.clone())).collect();
    let slots = r.env.groups.iter().map(|g| g.ops.len() as u32).sum();
    let names: Vec<String> = keys.iter().map(|k| k.1.clone()).collect();
    let plants = names.len() >= PLANT_PARTS && mentions_plants(&format!("{} {script}", super::tools_write::title_of(a)));
    let item = ScriptItem {
        env: r.env.clone(),
        keys,
        recipe: None,
        gone: vec![],
        name: super::tools_write::title_of(a),
        script,
        params_json: params.to_string(),
        hash: r.hash.clone(),
        slots,
        refit: vec![],
    };
    let (n, mut changes) = add(c, a, cx, item)?;
    // solids and masses are not in the element tables the plan counts: count the parts
    changes["created"] = json!(names.len());
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(n));
    o.put("changes", &changes);
    o.put("diff", &script_diff(&names, &changes));
    o.put("parts", &keys_out(&names));
    o.put("params", &params_out(&r));
    o.put("measures", &measures_out(&r));
    o.put("constraints_checked", &json!(r.constraints));
    o.put("hash", &json!(r.hash));
    o.put("stats", &stats_out(&r));
    if !r.log.is_empty() {
        o.put("log", &log_out(&r.log));
    }
    if plants {
        o.put("hint", &json!(super::tool_progress::PLANT_HINT));
    }
    Ok(o.finish().into())
}

/// Parts of one script past which modelled plants get the Tree family hint (#57).
const PLANT_PARTS: usize = 20;

/// The script or its title is about trees or planting, in the languages briefs come in.
fn mentions_plants(text: &str) -> bool {
    const WORDS: [&str; 16] = [
        "tree", "plant", "shrub", "bush", "forest", "foliage", "baum", "pflanz", "árbol", "arbol", "arbre",
        "\u{434}\u{435}\u{440}\u{435}\u{432}", "\u{43f}\u{43e}\u{441}\u{430}\u{434}", "\u{43a}\u{443}\u{441}\u{442}\u{430}\u{440}", "樹", "植栽",
    ];
    let low = text.to_lowercase();
    WORDS.iter().any(|w| low.contains(w))
}

fn merged(old: &J, new: &J) -> Result<J, String> {
    let mut o = old.as_object().cloned().unwrap_or_default();
    match new {
        J::Null => {}
        J::Object(n) => o.extend(n.iter().map(|(k, v)| (k.clone(), v.clone()))),
        _ => return Err("params must be an object {name: value}".into()),
    }
    Ok(J::Object(o))
}

fn cat_of(tbl: &str) -> Result<Cat, String> {
    match tbl {
        "solid" => Ok(Cat::Solid),
        "beam" => Ok(Cat::Beam),
        "brace" => Ok(Cat::Brace),
        "mass" => Ok(Cat::Mass),
        "gridshell" => Ok(Cat::Gridshell),
        "toposolid" => Ok(Cat::Topography),
        "wall" => Ok(Cat::Wall),
        "opening" => Ok(Cat::Opening),
        "room" => Ok(Cat::Room),
        "roof" => Ok(Cat::Roof),
        "comp" => Ok(Cat::Component),
        "mep_run" => Ok(Cat::MepRun),
        t => Err(format!(
            "recipe links a {t} row; only solids, masses, grid structures, walls, openings, rooms, roofs, family instances and runs rerun"
        )),
    }
}

/// What a rerun of recipe `id` with `params` changes, as a plan item and its summary. Parts a
/// person edited are held unless `overwrite_edited`; deleted ones are always held.
pub fn rerun_item(
    ed: &crate::editor::Editor,
    id: i64,
    params: &J,
    overwrite_edited: bool,
    script: Option<&str>,
) -> Result<(ScriptItem, ddc_script::RerunPlan, ScriptRun), String> {
    let rec = ed
        .model
        .recipe(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no recipe {id}"))?;
    let old_params: J = serde_json::from_str(&rec.params_json).map_err(|e| {
        format!(
            "recipe {id}: the stored params are not valid JSON ({e}); \
             run the script again as a new recipe"
        )
    })?;
    let new_params = merged(&old_params, params)?;
    let level = recipe_level(ed, id)?;
    // the usual limits first: raised ones only for a recipe that needs them (`ddc run --max-ops`),
    // so one that loops on new params is still refused at once
    let (old, raised) = match run_at(ed, level.clone(), &rec.script, &old_params, true, false) {
        Ok(r) => (r, false),
        Err((Some(LimitKind::Ops | LimitKind::Cpu), _)) => {
            let again = run_at(ed, level.clone(), &rec.script, &old_params, true, true);
            (again.map_err(|e| e.1)?, true)
        }
        Err((_, e)) => return Err(e),
    };
    if old.hash != rec.hash {
        return Err(format!(
            "recipe {id} no longer builds what it built (stored hash {}, now {}): the script, \
             the library or the level it ran on changed. Run the script again as a new recipe",
            &rec.hash[..rec.hash.len().min(12)],
            &old.hash[..old.hash.len().min(12)]
        ));
    }
    // a script given now keeps the default limits
    let raised = raised && script.is_none();
    let script = script.map_or_else(|| rec.script.clone(), str::to_string);
    let new = run_at(ed, level, &script, &new_params, true, raised).map_err(|e| e.1)?;
    let links = ed
        .model
        .recipe_parts(id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| {
            Ok(Link {
                key: p.key,
                cat: cat_of(&p.tbl)?,
                id: p.el,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mh = ed.model.recipe_held(id).map_err(|e| e.to_string())?;
    let mut edited: std::collections::BTreeSet<String> =
        if overwrite_edited { Default::default() } else { mh.edited.into_iter().collect() };
    // never overwritten: it would break what the person connected
    edited.extend(mh.connected);
    let held = ddc_script::Held {
        edited,
        removed: mh.removed.into_iter().collect(),
        hosting: mh.hosting.into_iter().collect(),
    };
    let plan = ddc_script::rerun_envelope(
        &old,
        &new,
        &links,
        &held,
        old.env.actor.clone(),
        &rec.name,
    )?;
    let env = plan.env.clone().unwrap_or_else(|| new.env.clone());
    let slots = plan.created.iter().map(|p| p.slot + 1).max().unwrap_or(0);
    let item = ScriptItem {
        env,
        keys: plan
            .created
            .iter()
            .map(|p| (p.slot, p.key.clone()))
            .collect(),
        recipe: Some(id),
        gone: plan.deleted.clone(),
        name: rec.name,
        script,
        params_json: new_params.to_string(),
        hash: new.hash.clone(),
        slots,
        refit: plan.reshaped.iter().chain(&plan.refit).cloned().collect(),
    };
    Ok((item, plan, new))
}

/// `rerun_recipe{recipe, params}`: new params for a stored recipe, as a draft item.
pub fn rerun_recipe(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = a["recipe"].as_i64().ok_or("recipe must be a recipe id")?;
    let overwrite = a["overwrite_edited"].as_bool().unwrap_or(false);
    let (item, plan, new) = rerun_item(&c.ed, id, &a["params"], overwrite, a["script"].as_str())?;
    let mut o = Out::new(c.max_chars);
    let held = json!({
        "edited": keys_out(&plan.held_edited),
        "removed": keys_out(&plan.held_removed),
    });
    let any_held = !plan.held_edited.is_empty() || !plan.held_removed.is_empty();
    if plan.env.is_none() {
        o.put("recipe", &json!(id));
        o.put("unchanged", &json!(plan.kept));
        if any_held {
            o.put("held", &held);
            o.put(
                "note",
                &json!("the only parts the new params change were edited or deleted by the person: they stay as they are"),
            );
            return Ok(o.finish().into());
        }
        o.put(
            "note",
            &json!("the new params build the same parts: nothing to change"),
        );
        return Ok(o.finish().into());
    }
    let (n, _) = add(c, a, cx, item)?;
    let created: Vec<String> = plan
        .created
        .iter()
        .map(|p| p.key.clone())
        .filter(|k| !plan.replaced.contains(k))
        .collect();
    // solids are not in the element tables the plan counts: count from the recipe diff
    let changes = json!({
        "created": created.len(),
        "changed": plan.reshaped.len() + plan.replaced.len(),
        "deleted": plan.deleted.len(),
    });
    o.put("item", &json!(n));
    o.put("recipe", &json!(id));
    o.put("changes", &changes);
    o.put(
        "diff",
        &json!({
            "kept": plan.kept,
            "reshaped": keys_out(&plan.reshaped),
            "replaced": keys_out(&plan.replaced),
            "created": keys_out(&created),
            "deleted": keys_out(&plan.deleted),
        }),
    );
    if any_held {
        o.put("held", &held);
        o.put(
            "held_note",
            &json!("edited or deleted by the person since the recipe built them, or connected to what they drew: left as they are; tell the person"),
        );
    }
    o.put("params", &params_out(&new));
    o.put("measures", &measures_out(&new));
    o.put("hash", &json!(new.hash));
    o.put("stats", &stats_out(&new));
    Ok(o.finish().into())
}

/// Recipe rows for what a step created: `created` pairs a shifted slot with the new row.
pub fn parts_of(
    item: &ScriptItem,
    slot0: u32,
    created: &[(u32, Ref)],
) -> Vec<ddc_model::RecipePart> {
    let keys: HashMap<u32, &str> = item
        .keys
        .iter()
        .map(|k| (k.0 + slot0, k.1.as_str()))
        .collect();
    created
        .iter()
        .filter_map(|(slot, r)| match r {
            Ref::Id { cat, id } => Some(ddc_model::RecipePart {
                key: keys.get(slot)?.to_string(),
                tbl: match cat {
                    Cat::Mass => "mass",
                    Cat::Beam => "beam",
                    Cat::Brace => "brace",
                    Cat::Gridshell => "gridshell",
                    Cat::Topography => "toposolid",
                    Cat::Wall => "wall",
                    Cat::Door | Cat::Window | Cat::Opening => "opening",
                    Cat::Room => "room",
                    Cat::Roof => "roof",
                    Cat::Component => "comp",
                    Cat::MepRun => "mep_run",
                    _ => "solid",
                }
                .to_string(),
                el: *id,
            }),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// #57: a script that models trees is pointed at the bundled Tree family.
    #[test]
    fn planting_scripts_are_told_about_the_tree_family() {
        for t in ["Site planting", "row of trees", "Bäume pflanzen", "\u{43f}\u{43e}\u{441}\u{430}\u{434}\u{43a}\u{430} \u{434}\u{435}\u{440}\u{435}\u{432}\u{44c}\u{435}\u{432}", "樹木の配置"] {
            assert!(mentions_plants(t), "{t}");
        }
        for t in ["Tower core", "facade panels", "木造の壁"] {
            assert!(!mentions_plants(t), "{t}");
        }
        assert!(super::super::tool_progress::PLANT_HINT.contains("\"Tree\""));
    }

    use super::*;

    #[test]
    fn a_long_script_arrives_in_parts_and_runs_whole() {
        let mut p = String::new();
        assert_eq!(join_parts(&mut p, "local a = 1", true), Ok(None));
        assert_eq!(join_parts(&mut p, "local b = a + 1\n", true), Ok(None));
        let whole = join_parts(&mut p, "part('p', nil)", false).unwrap().unwrap();
        assert_eq!(whole, "local a = 1\nlocal b = a + 1\npart('p', nil)");
        assert_eq!(join_parts(&mut p, "x", false), Ok(Some("x".to_string())));
        assert!(join_parts(&mut p, &"y".repeat(MAX_JOINED + 1), true).is_err());
        assert_eq!(join_parts(&mut p, "z", false), Ok(Some("z".to_string())), "an error clears the buffer");
    }

    #[test]
    fn a_note_after_the_first_lines_of_output_still_reaches_the_model() {
        let mut log: Vec<String> = (0..30).map(|i| format!("line {i}")).collect();
        log.push("beam check: ratio 0.91, passes".into());
        log.push("beam note: the section pick stopped at the largest of 12 sizes".into());
        let out = log_out(&log);
        let lines: Vec<&str> = out.as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        assert_eq!(lines.len(), 23, "{lines:?}");
        assert_eq!(lines[0], "line 0");
        assert!(lines.contains(&"beam note: the section pick stopped at the largest of 12 sizes"));
        assert_eq!(lines[22], "(10 more lines not shown)");
        let short = log_out(&log[..3]);
        assert_eq!(short.as_array().unwrap().len(), 3, "a short output arrives whole");
    }

    /// Walls of a fresh model after one agent call, applied as the plan card's Apply does.
    fn walls_after(call: &str, args: J) -> Result<Vec<[i64; 5]>, String> {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "wall_args");
        let o = run.call(call, &args);
        if o.is_error {
            return Err(o.text);
        }
        crate::ai::exec::apply(&mut ed, &run.compiled()).unwrap();
        let mut st = ed.model.sql().prepare("SELECT ax, ay, bx, by, height FROM wall ORDER BY id").unwrap();
        let mm = |r: &rusqlite::Row, i| r.get::<_, f64>(i).map(|x| (x * 1000.0).round() as i64);
        let rows = st.query_map([], |r| Ok([mm(r, 0)?, mm(r, 1)?, mm(r, 2)?, mm(r, 3)?, mm(r, 4)?])).unwrap();
        Ok(rows.map(Result::unwrap).collect())
    }

    #[test]
    fn a_recipe_built_under_a_raised_ops_limit_can_be_rerun() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "ring");
        let script = "part('p', extrude(profile.rect(0.2, 0.2), vec3(0, 0, 0), vec3(2, 0, 0)))";
        let o = run.call("run_script", &json!({"title": "p", "script": script}));
        assert!(!o.is_error, "{}", o.text);
        crate::ai::exec::apply(&mut ed, &run.compiled()).unwrap();
        // as `ddc run --max-ops` leaves it: the same parts, after more lines than the default allows
        ed.model
            .sql()
            .execute("UPDATE recipe SET script = 'for i = 1, 300000 do\nend\n' || script", [])
            .unwrap();
        let id = ed.model.recipes().unwrap()[0].id;
        rerun_item(&ed, id, &json!({}), false, None).map(|_| ()).unwrap();
    }

    /// An applied one-part recipe whose loop runs `param('n')` times.
    fn looping_recipe() -> (crate::editor::Editor, i64) {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "loop");
        let script = "for i = 1, param('n', 1, {min = 1}) do\nend\npart('p', extrude(profile.rect(0.2, 0.2), vec3(0, 0, 0), vec3(2, 0, 0)))";
        let o = run.call("run_script", &json!({"title": "p", "script": script}));
        assert!(!o.is_error, "{}", o.text);
        crate::ai::exec::apply(&mut ed, &run.compiled()).unwrap();
        let id = ed.model.recipes().unwrap()[0].id;
        (ed, id)
    }

    #[test]
    fn params_that_make_a_stored_recipe_loop_are_refused_at_the_usual_limit() {
        let (ed, id) = looping_recipe();
        let e = rerun_item(&ed, id, &json!({"n": 300000}), false, None).map(|_| ()).unwrap_err();
        assert!(e.contains("operations limit of 200000"), "{e}");
    }

    #[test]
    fn an_endless_stored_recipe_stops_on_cancel() {
        let (ed, id) = looping_recipe();
        ed.model
            .sql()
            .execute("UPDATE recipe SET script = 'while true do end\n' || script", [])
            .unwrap();
        let t = ddc_geom::cancel::Token::new()
            .until(web_time::Instant::now() + std::time::Duration::from_millis(100));
        let e = ddc_geom::cancel::scope(&t, || rerun_item(&ed, id, &json!({}), false, None).map(|_| ()))
            .unwrap_err();
        assert!(e.contains("cancelled"), "{e}");
    }

    fn lua(script: &str) -> Result<Vec<[i64; 5]>, String> {
        walls_after("run_script", json!({"title": "wall", "script": script}))
    }

    #[test]
    fn a_lua_wall_and_the_create_elements_wall_take_the_same_a_and_b() {
        let tool = walls_after(
            "create_elements",
            json!({"title": "wall", "cat": "wall", "items": [{"a": [1, 2], "b": [7, 2], "height": 3}]}),
        )
        .unwrap();
        assert_eq!(tool, vec![[1000, 2000, 7000, 2000, 3000]]);
        let new = lua("wall{a = vec3(1, 2, 0), b = vec3(7, 2, 0), height = 3}").unwrap();
        assert_eq!(new, tool, "Lua a and b give the element the tool gives");
        let old = lua("wall{from = vec3(1, 2, 0), to = vec3(7, 2, 0), height = 3}").unwrap();
        assert_eq!(old, tool, "from and to stay as older names");
        let both = lua("wall{a = vec3(1, 2, 0), from = vec3(1, 2, 0), b = vec3(7, 2, 0), height = 3}").unwrap_err();
        assert!(both.contains("a or from"), "{both}");
    }
}
