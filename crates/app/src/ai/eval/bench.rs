// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The benchmark on top of the eval harness: versioned task files (`bench/tasks/*.toml`, schema
//! `bench/schema/task.schema.json`), free reference runs, and the result file
//! (`bench/schema/result.schema.json`). Scoring is the oracles only: the result carries
//! tasks solved fully, checks passed and cost per task, and no weighted total.

use super::case::{to_json, Case};
use super::metrics::CaseMetrics;
use super::run::{Made, ProviderFactory};
use ddc_ai::fake::{Script, ScriptedProvider};
use serde::Deserialize;
use serde_json::{json, Value as J};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The `[bench]` table of a task file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Meta {
    pub version: u32,
    pub category: String,
    pub size: String,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub case: Case,
    pub meta: Meta,
}

impl Task {
    pub fn parse(text: &str) -> Result<Task, String> {
        let doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("toml: {e}"))?;
        let j = to_json(&toml_edit::Item::Table(doc.as_table().clone()));
        let b = j.get("bench").cloned().ok_or("task has no [bench] table")?;
        let meta: Meta = serde_json::from_value(b).map_err(|e| format!("bench: {e}"))?;
        let case: Case = serde_json::from_value(j).map_err(|e| format!("case: {e}"))?;
        Ok(Task { case, meta })
    }
}

/// Every `*.toml` of the folder, by id; an unreadable file or a repeated id is an error.
pub fn load_tasks(dir: &Path) -> Result<Vec<Task>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let mut tasks = Vec::new();
    let mut seen = BTreeSet::new();
    for p in files {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let t = Task::parse(&text).map_err(|e| format!("{}: {e}", p.display()))?;
        if !seen.insert(t.case.id.clone()) {
            return Err(format!("{}: task id {} is used twice", p.display(), t.case.id));
        }
        tasks.push(t);
    }
    tasks.sort_by(|a, b| a.case.id.cmp(&b.case.id));
    Ok(tasks)
}

/// Names the exact set of tasks and versions a result was measured on.
pub fn task_set_hash(tasks: &[Task]) -> String {
    let mut lines: Vec<String> = tasks.iter().map(|t| format!("{}@{}", t.case.id, t.meta.version)).collect();
    lines.sort();
    let mut h = Sha256::new();
    h.update(lines.join("\n").as_bytes());
    format!("{:x}", h.finalize())
}

/// `{"replies": [[{"tool": name, "args": {..}} | {"text": ".."}, ..], ..]}`: one inner list per
/// model reply. A hand-written, free transcript.
pub fn scripted_replies(text: &str) -> Result<Vec<Vec<Script>>, String> {
    let j: J = serde_json::from_str(text).map_err(|e| format!("reference: {e}"))?;
    let replies = j["replies"].as_array().ok_or("reference: no replies list")?;
    replies
        .iter()
        .map(|r| -> Result<Vec<Script>, String> {
            let steps = r.as_array().ok_or("reference: a reply is not a list")?;
            steps
                .iter()
                .map(|s| {
                    if let Some(t) = s["text"].as_str() {
                        Ok(Script::Text(t.to_string()))
                    } else if let Some(n) = s["tool"].as_str() {
                        Ok(Script::Tool { name: n.to_string(), args: s["args"].clone() })
                    } else {
                        Err(format!("reference step needs text or tool: {s}"))
                    }
                })
                .collect()
        })
        .collect()
}

/// `<root>/<task id>.json` answers the task: the reference solution, which must score 100 %.
pub struct ReferenceFactory {
    pub root: PathBuf,
}

impl ProviderFactory for ReferenceFactory {
    fn make(&self, case: &Case) -> Result<Made, String> {
        let p = self.root.join(format!("{}.json", case.id));
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let sp = ScriptedProvider::new(scripted_replies(&text).map_err(|e| format!("{}: {e}", p.display()))?);
        Ok(Made { provider: sp, replay: None, rec: None })
    }
}

/// A model that builds nothing and says so: no task may be solved by it.
pub struct EmptyFactory;

impl ProviderFactory for EmptyFactory {
    fn make(&self, _: &Case) -> Result<Made, String> {
        let sp = ScriptedProvider::new(vec![vec![Script::Text("Nothing was built.".into())]]);
        Ok(Made { provider: sp, replay: None, rec: None })
    }
}

/// What a result file says about the run itself.
pub struct RunMeta {
    pub label: String,
    pub mode: String,
    pub model: String,
    pub provider: String,
    pub commit: String,
    pub started_unix: u64,
    pub wall_s: f64,
    pub set_name: String,
}

fn ratio(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        0.0
    } else {
        a / b
    }
}

/// The result file, version 1. `metrics` is in the order of `tasks`.
pub fn result_json(run: &RunMeta, tasks: &[Task], metrics: &[CaseMetrics]) -> J {
    let rows: Vec<J> = tasks
        .iter()
        .zip(metrics)
        .map(|(t, m)| {
            let passed = m.oracles.iter().filter(|o| o.pass).count();
            json!({
                "id": t.case.id,
                "version": t.meta.version,
                "category": t.meta.category,
                "size": t.meta.size,
                "country": t.meta.country,
                "status": m.status.as_str(),
                "solved": m.pass(),
                "checks_passed": passed,
                "checks_total": m.oracles.len(),
                "steps": m.steps,
                "tokens_in": m.tokens_in,
                "tokens_out": m.tokens_out,
                "usd": m.usd,
                "wall_s": m.wall_s,
                "refusals": m.refusals,
                "refusals_total": m.refusals.values().sum::<u32>(),
                "failed_checks": m.oracles.iter().filter(|o| !o.pass)
                    .map(|o| json!({"name": o.name, "expected": o.expected, "measured": o.measured}))
                    .collect::<Vec<_>>(),
                "note": m.note,
            })
        })
        .collect();
    let ran: Vec<&CaseMetrics> = metrics.iter().filter(|m| m.ran()).collect();
    let solved = ran.iter().filter(|m| m.pass()).count();
    let cp: usize = ran.iter().map(|m| m.oracles.iter().filter(|o| o.pass).count()).sum();
    let ct: usize = ran.iter().map(|m| m.oracles.len()).sum();
    let usd: f64 = ran.iter().map(|m| m.usd).sum();
    json!({
        "schema": "ddc-bench-result",
        "schema_version": 1,
        "run": {
            "id": run.label,
            "mode": run.mode,
            "commit": run.commit,
            "started_unix": run.started_unix,
            "wall_s": run.wall_s,
            "tools_only": true,
        },
        "model": {"name": run.model, "provider": run.provider},
        "task_set": {"name": run.set_name, "hash": task_set_hash(tasks), "tasks": tasks.len()},
        "summary": {
            "tasks": tasks.len(),
            "ran": ran.len(),
            "not_run": metrics.len() - ran.len(),
            "solved_fully": solved,
            "checks_passed": cp,
            "checks_total": ct,
            "usd_total": usd,
            "usd_per_task": ratio(usd, ran.len() as f64),
            "tokens_in": ran.iter().map(|m| m.tokens_in).sum::<u64>(),
            "tokens_out": ran.iter().map(|m| m.tokens_out).sum::<u64>(),
            "refusals_total": ran.iter().map(|m| m.refusals.values().sum::<u32>()).sum::<u32>(),
        },
        "tasks": rows,
    })
}
