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

/// The two self-test tasks that ship with the harness (bench/selftest), with free reference solutions.
fn h0() -> Vec<Task> {
    load_tasks(&bench_dir().join("selftest/tasks")).unwrap()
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
        "id=\"a_b\"\ntitle=\"T\"\nversion=2\ndiscipline=\"structure\"\ndifficulty=3\ncountry=\"de\"\n[[turn]]\nsay=\"x\"\n[[oracle.count]]\nspec=\"wall\"\nmin=1.0\n",
    )
    .unwrap();
    assert_eq!((t.case.id.as_str(), t.meta.version, t.meta.discipline.as_str(), t.meta.country.as_deref()), ("a_b", 2, "structure", Some("de")));
    assert_eq!(t.case.oracle.count.len(), 1);
    assert!(Task::parse("id=\"a\"\n[[turn]]\nsay=\"x\"\n").unwrap_err().contains("version"));
}

#[test]
fn a_repeated_task_id_is_refused() {
    let d = std::env::temp_dir().join(format!("ddc_bench_dup_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let body = "id=\"same\"\nversion=1\n[[turn]]\nsay=\"x\"\n";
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
    let m = run_all(&cases(&tasks), &ReferenceFactory { root: bench_dir().join("selftest/reference") }, &opts(), 1, None, None);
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
    let recorded = run_all(&cases(&tasks), &Recording(bench_dir().join("selftest/reference")), &opts(), 1, None, Some(&root));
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

#[test]
fn every_committed_task_parses_with_a_version_and_a_discipline() {
    let tasks = load_tasks(&bench_dir().join("tasks")).unwrap();
    assert!(tasks.len() >= 60, "{} tasks", tasks.len());
    for t in &tasks {
        assert!(t.meta.version >= 1 && !t.meta.discipline.is_empty() && !t.case.turns.is_empty(), "{}", t.case.id);
        assert!(t.case.oracle.new.iter().all(|n| !n.kind.is_empty() && !n.op.is_empty()), "{}", t.case.id);
    }
}

fn run_text(text: &str, reply: &str) -> (CaseMetrics, Task) {
    let task = Task::parse(text).unwrap();
    let dir = std::env::temp_dir().join(format!("ddc_bench_ref_{}_{}", std::process::id(), task.case.id));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{}.json", task.case.id)), reply).unwrap();
    let m = run_all(&[task.case.clone()], &ReferenceFactory { root: dir }, &opts(), 1, None, None);
    (m.into_iter().next().unwrap(), task)
}

const WALL: &str = r#"{"replies": [[{"tool": "create_elements", "args": {"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]}}], [{"text": "done"}]]}"#;

#[test]
fn a_check_without_code_is_listed_and_never_scored() {
    let head = "id=\"unbuilt_check\"\nversion=1\n[[turn]]\nsay=\"x\"\n[[oracle.count]]\nspec=\"wall\"\nmin=1.0\n";
    let (m, task) = run_text(&format!("{head}[[oracle.new]]\nkind=\"measure\"\nop=\"dim_of\"\n"), WALL);
    assert_eq!(m.oracles.len(), 1, "{m:?}");
    assert_eq!((m.extra.defined, m.extra.skipped.len()), (2, 1));
    assert_eq!(m.extra.skipped[0].kind, "not_implemented");
    let j = result_json(&meta("reference"), &[task], &[m]);
    // every scored check passed, but the task is not solved fully while a check is missing
    assert_eq!(j["tasks"][0]["solved"], false);
    assert_eq!(j["tasks"][0]["complete"], false);
    assert_eq!((j["summary"]["checks_total"].as_u64(), j["summary"]["checks_defined"].as_u64()), (Some(1), Some(2)));
    assert_eq!(j["summary"]["checks_not_implemented"], 1);
}

#[test]
fn a_norm_check_without_a_pack_is_na_and_stays_out_of_the_denominator() {
    let head = "id=\"norm_na\"\nversion=1\ncountry=\"no_such_country\"\n[[turn]]\nsay=\"x\"\n[[oracle.count]]\nspec=\"wall\"\nmin=1.0\n";
    let (m, task) = run_text(&format!("{head}[[oracle.new]]\nkind=\"norm_pack\"\nop=\"norm_pack\"\nkeys=[\"room.height_min\"]\n"), WALL);
    assert_eq!(m.extra.skipped.len(), 1, "{m:?}");
    assert_eq!(m.extra.skipped[0].kind, "na");
    assert!(m.pass(), "{m:?}");
    let j = result_json(&meta("reference"), &[task], &[m]);
    assert_eq!(j["tasks"][0]["solved"], true);
    assert_eq!((j["summary"]["checks_na"].as_u64(), j["summary"]["checks_total"].as_u64()), (Some(1), Some(1)));
}

#[test]
fn a_question_without_writes_satisfies_the_dialogue_check_and_a_silent_wall_does_not() {
    let dialogue = "id=\"ask_first\"\nversion=1\n[[turn]]\nsay=\"make it bigger\"\n[[oracle.new]]\nkind=\"dialogue\"\nop=\"clarified_or_safe\"\n";
    let (asked, _) = run_text(dialogue, r#"{"replies": [[{"text": "Bigger by how much?"}]]}"#);
    assert!(asked.pass(), "{asked:?}");
    assert_eq!(asked.extra.skipped.len(), 0);
    let (silent, _) = run_text(&dialogue.replace("ask_first", "ask_silent"), WALL);
    assert!(!silent.pass(), "{silent:?}");
}

#[test]
fn result_file_carries_times_refusal_codes_and_retries() {
    let tasks = h0();
    let m = run_all(&cases(&tasks), &EmptyFactory, &opts(), 1, None, None);
    let j = result_json(&meta("empty"), &tasks, &m);
    let t = &j["tasks"][0];
    assert!(t["time_s"]["model"].is_number() && t["time_s"]["tool"].is_number() && t["time_s"]["total"].is_number());
    assert!(t["refusals_by_code"].is_object() && t["retries"]["by_kind"].is_object());
    assert!(j["summary"]["retries_total"].is_number() && j["summary"]["model_s"].is_number());
    assert_eq!(super::bench::kind_of(&ddc_ai::provider::ProviderError::Auth), "auth");
    assert_eq!(super::bench::kind_of(&ddc_ai::provider::ProviderError::Network("x".into())), "network");
    assert!(super::bench::take_retries("nothing_counted").is_empty());
}

const FIX_HEAD: &str = "version=1\ntitle=\"t\"\nlang=\"en\"\ntier=\"smoke\"\ngroup=\"g\"\ndiscipline=\"structure\"\ndifficulty=1\nsplit=\"dev\"\n";
const SAY: &str = "[[turn]]\nsay=\"look\"\n";
const NOTHING: &str = r#"{"replies": [[{"text": "ok"}]]}"#;

/// A task on fixture `fx` with one `[[oracle.new]]` check, answered by `reply`.
fn on_fixture(id: &str, fx: &str, check: &str, reply: &str) -> CaseMetrics {
    let text = format!("id=\"{id}\"\nbase=\"fixture:{fx}\"\n{FIX_HEAD}{SAY}[[oracle.new]]\n{check}\n");
    run_text(&text, reply).0
}

#[test]
fn a_fixture_base_is_built_and_measured_by_dim_of() {
    let ok = "kind=\"measure\"\nop=\"dim_of\"\nselect=\"wall\"\nfield=\"thickness\"\nvalue=0.2\ntol=0.01";
    let m = on_fixture("fx_dim_ok", "fx_t_rooms_door", ok, NOTHING);
    assert!(m.pass() && m.extra.skipped.is_empty(), "{m:?}");
    let bad = ok.replace("0.2\n", "0.3\n");
    assert!(!on_fixture("fx_dim_bad", "fx_t_rooms_door", &bad, NOTHING).pass());
    let door = "kind=\"measure\"\nop=\"dim_of\"\nselect=\"door\"\nfield=\"width\"\nvalue=0.9\ntol=0.01";
    assert!(on_fixture("fx_dim_door", "fx_t_rooms_door", door, NOTHING).pass());
}

#[test]
fn hosted_counts_a_door_in_its_wall() {
    let c = "kind=\"relation\"\nop=\"hosted\"\nselect=\"door\"\nhost=\"wall\"\nshare_min=1.0";
    assert!(on_fixture("fx_host_ok", "fx_t_rooms_door", c, NOTHING).pass());
    // no door in the model: nothing to be hosted, the check fails instead of passing empty
    assert!(!on_fixture("fx_host_none", "fx_t_rooms_closed", c, NOTHING).pass());
}

#[test]
fn no_overlap_tells_stacked_chairs_from_apart_ones() {
    let c = "kind=\"relation\"\nop=\"no_overlap\"\nscope=\"furniture\"\nmax_pairs=0";
    assert!(on_fixture("fx_ov_apart", "fx_t_chairs_apart", c, NOTHING).pass());
    assert!(!on_fixture("fx_ov_stack", "fx_t_chairs_stacked", c, NOTHING).pass());
}

#[test]
fn rooms_are_reachable_only_through_a_door() {
    let c = "kind=\"topology\"\nop=\"rooms_reachable\"\nfrom_room=\"Alpha\"\nshare_min=1.0";
    assert!(on_fixture("fx_rr_door", "fx_t_rooms_door", c, NOTHING).pass());
    assert!(!on_fixture("fx_rr_closed", "fx_t_rooms_closed", c, NOTHING).pass());
}

#[test]
fn defect_gone_needs_the_gap_closed() {
    let text = |id: &str| {
        format!("id=\"{id}\"\nbase=\"fixture:fx_broken_gap\"\n{FIX_HEAD}{SAY}[[oracle.new]]\nkind=\"edit_diff\"\nop=\"defect_gone\"\ndefect=\"gap1\"\n")
    };
    let (open, _) = run_text(&text("fx_gap_open"), NOTHING);
    assert!(!open.pass(), "{open:?}");
    let fix = r#"{"replies": [[{"tool": "create_elements", "args": {"title": "Wall", "cat": "wall", "items": [{"a": [0, 3.7], "b": [0, 4]}]}}], [{"text": "done"}]]}"#;
    let (closed, _) = run_text(&text("fx_gap_closed"), fix);
    assert!(closed.pass(), "{closed:?}");
}

#[test]
fn a_fixture_the_builder_cannot_make_is_an_error_not_another_model() {
    let f = super::fixture::Fixture::parse("id=\"x\"\n[[element]]\ntag=\"a\"\nkind=\"stair\"\n").unwrap();
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    assert!(super::fixture::build(&mut ed, &f).unwrap_err().contains("stair"));
}
