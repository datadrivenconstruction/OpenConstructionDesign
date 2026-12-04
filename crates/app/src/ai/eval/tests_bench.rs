// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The benchmark layer: task files, free reference runs, record and replay, the result file.

use super::bench::{load_tasks, result_json, scripted_replies, task_set_hash, EmptyFactory, ReferenceFactory, RunMeta, Task};
use super::case::Case;
use super::metrics::CaseMetrics;
use super::replay;
use super::run::{replay_profile, run_all, Made, Opts, ProviderFactory, ReplayFactory};
use ddc_ai::fake::RecordingProvider;
use serde_json::Value as J;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn bench_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench")
}

fn opts() -> Opts {
    Opts { out: None, profile: replay_profile(), price_in: 0.0, price_out: 0.0, turn_timeout: Duration::from_secs(120) }
}

/// The two harness-check tasks that ship with the harness; other task files are not its business.
fn h0() -> Vec<Task> {
    let mut t = load_tasks(&bench_dir().join("tasks")).unwrap();
    t.retain(|t| t.case.id.starts_with("h0_"));
    t
}

fn cases(t: &[Task]) -> Vec<Case> {
    t.iter().map(|t| t.case.clone()).collect()
}

fn meta(mode: &str) -> RunMeta {
    RunMeta {
        label: "t".into(),
        mode: mode.into(),
        model: "scripted-model".into(),
        provider: mode.into(),
        commit: "abc".into(),
        started_unix: 1,
        wall_s: 1.0,
        set_name: "h0".into(),
    }
}

/// The result file without the clock.
fn stable(mut j: J) -> J {
    j["run"]["wall_s"] = J::from(0);
    for t in j["tasks"].as_array_mut().unwrap() {
        t["wall_s"] = J::from(0);
    }
    j
}

struct Recording(PathBuf);

impl ProviderFactory for Recording {
    fn make(&self, case: &Case) -> Result<Made, String> {
        let inner = ReferenceFactory { root: self.0.clone() }.make(case)?;
        let rec = RecordingProvider::new(inner.provider);
        Ok(Made { provider: rec.clone(), replay: None, rec: Some(rec) })
    }
}

#[test]
fn task_file_gives_case_and_meta() {
    let t = Task::parse(
        "id=\"a_b\"\ntitle=\"T\"\n[bench]\nversion=2\ncategory=\"structure\"\nsize=\"room\"\ncountry=\"de\"\n[[turn]]\nsay=\"x\"\n[[oracle.count]]\nspec=\"wall\"\nmin=1.0\n",
    )
    .unwrap();
    assert_eq!((t.case.id.as_str(), t.meta.version, t.meta.category.as_str(), t.meta.country.as_deref()), ("a_b", 2, "structure", Some("de")));
    assert_eq!(t.case.oracle.count.len(), 1);
    assert!(Task::parse("id=\"a\"\n[[turn]]\nsay=\"x\"\n").unwrap_err().contains("[bench]"));
}

#[test]
fn a_repeated_task_id_is_refused() {
    let d = std::env::temp_dir().join(format!("ddc_bench_dup_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let body = "id=\"same\"\n[bench]\nversion=1\ncategory=\"c\"\nsize=\"element\"\n[[turn]]\nsay=\"x\"\n";
    std::fs::write(d.join("a.toml"), body).unwrap();
    std::fs::write(d.join("b.toml"), body).unwrap();
    assert!(load_tasks(&d).unwrap_err().contains("used twice"));
}

#[test]
fn task_set_hash_changes_with_a_version() {
    let a = h0();
    let mut b = a.clone();
    b[0].meta.version += 1;
    assert_eq!(task_set_hash(&a), task_set_hash(&a.clone()));
    assert_ne!(task_set_hash(&a), task_set_hash(&b));
    assert_eq!(task_set_hash(&a).len(), 64);
}

#[test]
fn scripted_transcript_text_is_checked() {
    let r = scripted_replies(r#"{"replies": [[{"tool": "t", "args": {"a": 1}}], [{"text": "ok"}]]}"#).unwrap();
    assert_eq!(r.len(), 2);
    assert!(scripted_replies(r#"{"replies": [[{"nothing": 1}]]}"#).is_err());
    assert!(scripted_replies("{}").is_err());
}

#[test]
fn every_harness_task_has_a_reference_and_the_reference_solves_it_fully() {
    let tasks = h0();
    assert!(tasks.len() >= 2, "{} harness tasks", tasks.len());
    let m = run_all(&cases(&tasks), &ReferenceFactory { root: bench_dir().join("reference") }, &opts(), 1, None, None);
    for (t, m) in tasks.iter().zip(&m) {
        assert!(m.pass(), "{}: {m:?}", t.case.id);
    }
    let j = result_json(&meta("reference"), &tasks, &m);
    assert_eq!(j["summary"]["solved_fully"], tasks.len());
    assert_eq!(j["summary"]["checks_passed"], j["summary"]["checks_total"]);
    assert!(j["summary"]["checks_total"].as_u64().unwrap() > 0);
}

#[test]
fn an_empty_model_solves_no_task_and_there_is_no_weighted_total() {
    let tasks = h0();
    let m = run_all(&cases(&tasks), &EmptyFactory, &opts(), 1, None, None);
    assert!(m.iter().all(|m| !m.pass()), "{m:?}");
    let j = result_json(&meta("empty"), &tasks, &m);
    assert_eq!(j["summary"]["solved_fully"], 0);
    let s = j["summary"].as_object().unwrap();
    assert!(!s.keys().any(|k| k.contains("score") || k.contains("weighted")), "{s:?}");
}

#[test]
fn a_recorded_transcript_replays_to_the_same_result_file() {
    let tasks = h0();
    let root = std::env::temp_dir().join(format!("ddc_bench_rec_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let recorded = run_all(&cases(&tasks), &Recording(bench_dir().join("reference")), &opts(), 1, None, Some(&root));
    for t in &tasks {
        assert!(replay::exists(&root, &t.case.id), "{} was not recorded", t.case.id);
    }
    let replayed = run_all(&cases(&tasks), &ReplayFactory { root: root.clone() }, &opts(), 1, None, None);
    assert!(replayed.iter().all(CaseMetrics::pass), "{replayed:?}");
    let a = stable(result_json(&meta("replay"), &tasks, &recorded));
    let b = stable(result_json(&meta("replay"), &tasks, &replayed));
    assert_eq!(a, b);
    // a second replay is the same again
    let again = run_all(&cases(&tasks), &ReplayFactory { root }, &opts(), 1, None, None);
    assert_eq!(stable(result_json(&meta("replay"), &tasks, &again)), b);
}

#[test]
fn result_file_names_the_run_the_model_and_every_task() {
    let tasks = h0();
    let m = run_all(&cases(&tasks), &EmptyFactory, &opts(), 1, None, None);
    let j = result_json(&meta("empty"), &tasks, &m);
    assert_eq!((j["schema"].as_str(), j["schema_version"].as_u64()), (Some("ddc-bench-result"), Some(1)));
    assert_eq!(j["model"]["name"], "scripted-model");
    assert_eq!(j["tasks"].as_array().unwrap().len(), tasks.len());
    let first = &j["tasks"][0];
    assert_eq!(first["version"], 1);
    assert!(first["failed_checks"].as_array().is_some_and(|f| !f.is_empty()));
}
