// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Recorded modelling tasks, run without a model: what gets worse shows here.
use serde_json::Value as J;

/// The table a category's elements are rows of.
fn table(cat: &str) -> &str {
    match cat {
        "door" | "window" => "opening",
        "column" => "col",
        "floor" => "slab",
        "curtain" => "curtain_wall",
        other => other,
    }
}

fn rows(m: &ddc_model::Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| r.get(0)).unwrap_or(0)
}

#[test]
fn thirty_recorded_tasks_end_without_a_refusal_and_leave_a_sound_model() {
    let tasks: Vec<J> = serde_json::from_str(include_str!("model_tasks.json")).unwrap();
    assert_eq!(tasks.len(), 33);
    let mut bad = vec![];
    for t in &tasks {
        let fx = crate::geom_props::tests::storey_fixture();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&fx.ed, "model_task");
        let had = super::geometry(&run.core_mut().ed.model);
        // what a multi-step task must have done: a count, and how much it grew
        let count = |m: &ddc_model::Model, sql: &str| m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        let checks = t["check"].as_array().cloned().unwrap_or_default();
        let had_rows: Vec<i64> = checks.iter().map(|c| count(&run.core_mut().ed.model, c[0].as_str().unwrap())).collect();
        for c in t["calls"].as_array().unwrap() {
            let made = (c[0] == "create_elements").then(|| table(c[1]["cat"].as_str().unwrap()).to_string());
            let before = made.as_deref().map(|t| rows(&run.core_mut().ed.model, t));
            let o = run.call(c[0].as_str().unwrap(), &c[1]);
            if o.is_error {
                bad.push(format!("{} {}: {}", t["id"], c[0], o.text));
                break;
            }
            if let (Some(table), Some(before)) = (made, before) {
                let (got, want) = (rows(&run.core_mut().ed.model, &table) - before, c[1]["items"].as_array().unwrap().len() as i64);
                if got != want {
                    bad.push(format!("{}: {got} new rows of {table} for {want} items", t["id"]));
                }
            }
        }
        for (c, had) in checks.iter().zip(had_rows) {
            let grew = count(&run.core_mut().ed.model, c[0].as_str().unwrap()) - had;
            if Some(grew) != c[1].as_i64() {
                bad.push(format!("{}: {} grew by {grew}, not {}", t["id"], c[0], c[1]));
            }
        }
        let broken = super::new_since(&run.core_mut().ed.model, &had);
        bad.extend(broken.into_iter().map(|w| format!("{}: {w}", t["id"])));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
