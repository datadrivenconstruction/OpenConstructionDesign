// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `run_modal_analysis` as the chat calls it: the sample house on footings, the frame without
//! supports, and the mode to show.
use super::FromWorker;
use crate::ai::session::pure_exec::PureRun;
use crate::ai::view_tools::ViewCmd;
use crate::editor::Editor;
use ddc_model::{FootingSpec, FootingStep, Model};
use serde_json::{json, Value as J};

fn sample() -> Model {
    crate::help::sample::build_in(ddc_ui::i18n::Lang::En).expect("sample")
}

fn on_footings() -> Model {
    let mut m = sample();
    let a = m.analytical().expect("analytical");
    let cols: Vec<i64> = a
        .members
        .iter()
        .filter(|x| x.kind == "column")
        .map(|x| x.id)
        .collect();
    let level = m.level_list().expect("levels")[0].0;
    let s = FootingSpec {
        level,
        column: None,
        at: (0.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep {
            w: 1.2,
            l: 1.2,
            h: 0.5,
        }],
        top_offset: 0.0,
        material: "concrete".into(),
    };
    m.footings_under_columns(&cols, &s).expect("footings");
    m
}

fn editor(m: Model) -> Editor {
    let mut ed = Editor::new_in_memory().expect("editor");
    ed.replace_model(m).expect("model");
    ed
}

fn call(ed: &Editor, args: J) -> (Result<J, String>, Vec<FromWorker>) {
    let mut r = PureRun::of_editor(ed, "modal");
    let o = r.call("run_modal_analysis", &args);
    let v = if o.is_error {
        Err(o.text.clone())
    } else {
        Ok(serde_json::from_str(&o.text).expect("json"))
    };
    (v, r.sent())
}

fn shown(sent: &[FromWorker]) -> Vec<usize> {
    sent.iter()
        .filter_map(|m| match m {
            FromWorker::View(ViewCmd::ModalRun { mode, .. }) => Some(*mode),
            _ => None,
        })
        .collect()
}

#[test]
fn modal_tool_answers_periods_ratios_sturm_and_shows_the_asked_mode() {
    let ed = editor(on_footings());
    let (v, sent) = call(&ed, json!({ "mode": 2 }));
    let v = v.unwrap_or_else(|e| panic!("refused: {e}"));
    let modes = v["modes"].as_array().expect("modes");
    assert_eq!(modes.len(), crate::modal_run::MODES, "{v}");
    let mut last = f64::INFINITY;
    for (i, m) in modes.iter().enumerate() {
        assert_eq!(m["mode"], json!(i + 1));
        let t = m["period_s"].as_f64().expect("period");
        let f = m["freq_hz"].as_f64().expect("freq");
        assert!(t > 0.0 && t <= last + 1e-4, "periods fall: {v}");
        assert!((t * f - 1.0).abs() < 2e-3, "f = 1 / T: {m}");
        for d in ["x", "y", "z"] {
            let r = m["ratio"][d].as_f64().expect("ratio");
            assert!((0.0..=1.0001).contains(&r), "{d}: {m}");
        }
        last = t;
    }
    for d in ["x", "y", "z"] {
        let sum: f64 = modes
            .iter()
            .map(|m| m["ratio"][d].as_f64().unwrap_or(0.0))
            .sum();
        let cum = v["cum_ratio"][d].as_f64().expect("cum");
        assert!(
            (sum - cum).abs() < 1e-3,
            "{d}: cumulative {cum} is the sum {sum}"
        );
    }
    assert!(
        v["sturm_ok"].is_boolean() && v["sturm"]["found"].is_u64(),
        "{v}"
    );
    assert!(
        !v["check"].as_str().unwrap_or("").is_empty(),
        "the review note: {v}"
    );
    assert_eq!(v["shown_mode"], json!(2));
    assert_eq!(
        shown(&sent),
        vec![1],
        "the open project shows mode 2 (index 1)"
    );
}

#[test]
fn modal_tool_shows_the_first_mode_by_default_and_refuses_a_mode_past_the_run() {
    let ed = editor(on_footings());
    let (v, sent) = call(&ed, json!({}));
    assert_eq!(v.expect("run")["shown_mode"], json!(1));
    assert_eq!(shown(&sent), vec![0]);
    let (v, sent) = call(&ed, json!({ "mode": crate::modal_run::MODES + 1 }));
    let e = v.expect_err("a mode the run does not have");
    assert!(e.contains("args.mode") && e.contains("out of range"), "{e}");
    assert!(shown(&sent).is_empty(), "nothing is shown on a refusal");
}

#[test]
fn modal_tool_refuses_a_frame_without_supports_in_plain_words() {
    let ed = editor(sample());
    let (v, sent) = call(&ed, json!({ "mode": 1 }));
    let e = v.expect_err("a floating frame");
    assert!(e.contains("not supported or is unstable"), "{e}");
    assert!(shown(&sent).is_empty());
    assert_eq!(
        super::super::modal_tool::refusal_text("modal.err.no_mass"),
        "the model has no mass: give the materials a density or add permanent loads"
    );
}

#[test]
fn modal_tool_run_is_stored_in_the_open_project_and_not_solved_again() {
    let ed = editor(on_footings());
    let (v, sent) = call(&ed, json!({ "mode": 1 }));
    let v = v.unwrap_or_else(|e| panic!("refused: {e}"));
    let runs: Vec<_> = sent
        .iter()
        .filter_map(|m| match m {
            FromWorker::View(ViewCmd::ModalRun { run, .. }) => Some(run.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(runs.len(), 1, "the run goes to the open project");
    let c = &runs[0];
    let id = crate::modal_run::adopt(&ed.model, c).expect("adopt");
    assert_eq!(crate::modal_run::adopt(&ed.model, c).expect("again"), id);
    assert_eq!(
        ed.model.calc_runs().expect("runs").len(),
        1,
        "one calc_run row"
    );
    let g = crate::modal_run::ensure(&ed.model).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(
        !g.fresh && g.id == id,
        "the project reuses the tool's run for the same model"
    );
    assert_eq!(
        crate::modal_run::result_json(&g.stats, 1)["modes"],
        v["modes"]
    );
    // asked again on the unchanged project: the copy holds the run, nothing new is stored
    let (_, sent) = call(&ed, json!({ "mode": 2 }));
    for m in &sent {
        if let FromWorker::View(ViewCmd::ModalRun { run, .. }) = m {
            assert_eq!(run.row.input_hash, c.row.input_hash);
            assert_eq!(crate::modal_run::adopt(&ed.model, run).expect("adopt"), id);
        }
    }
    assert_eq!(ed.model.calc_runs().expect("runs").len(), 1);
}
