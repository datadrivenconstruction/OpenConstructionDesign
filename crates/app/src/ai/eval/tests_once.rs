// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The sample project and every eval building with a scripted answer hold as many doors, windows
//! and components in their IFC files as in the model.

use super::case::{evals_dir, Case};
use super::run::{replay_profile, run_case, Made, Opts};
use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_model::Model;
use std::time::Duration;

#[allow(dead_code)]
#[path = "../../../../io/tests/data/once.rs"]
mod once;

#[test]
fn the_sample_project_is_in_its_ifc_once() {
    let mut m = crate::help::sample::build(false).unwrap();
    let mut bad = once::check(&m);
    // as the editor opens it: each door and window with its component
    assert!(m.migrate_openings_to_components().unwrap() > 0);
    let h = once::held(&m);
    assert!(
        h.linked == h.doors + h.windows && h.doors > 0 && h.windows > 0,
        "{h:?}"
    );
    bad.extend(once::check(&m));
    bad.extend(once::places(&m));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Builds the scripted cases `ids` (all when None) and checks their files: (buildings, findings).
fn scripted_once(ids: Option<&[&str]>) -> (usize, Vec<String>) {
    let dir = std::env::temp_dir().join(format!(
        "ddc_once_{}_{}",
        std::process::id(),
        ids.map_or(0, |v| v.len())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut bad, mut seen) = (vec![], 0);
    for (id, mut steps) in super::tests_gscript::scripted() {
        if ids.is_some_and(|v| !v.contains(&id)) {
            continue;
        }
        let case = Case::load(&evals_dir().join("cases").join(format!("{id}.toml"))).unwrap();
        steps.push(vec![Script::Text("Done.".into())]);
        let made = Made {
            provider: ScriptedProvider::new(steps),
            replay: None,
            rec: None,
        };
        let o = Opts {
            out: Some(dir.clone()),
            profile: replay_profile(),
            price_in: 0.0,
            price_out: 0.0,
            turn_timeout: Duration::from_secs(300),
        };
        run_case(&case, &made, &o, None);
        let m = Model::open(&dir.join(format!("{}.ddc", case.id)).to_string_lossy()).unwrap();
        bad.extend(once::check(&m).into_iter().map(|b| format!("{id}: {b}")));
        seen += 1;
    }
    let _ = std::fs::remove_dir_all(&dir);
    (seen, bad)
}

/// Every scripted building; a heavy test (tests/heavy.txt), the gate runs the three below.
#[test]
fn every_scripted_eval_building_is_in_its_ifc_once() {
    let (seen, bad) = scripted_once(None);
    assert!(
        seen > 10 && bad.is_empty(),
        "{seen} buildings\n{}",
        bad.join("\n")
    );
}

/// Slabs and a roof surface, a facade of walls and fins, a stepped stack of levels.
#[test]
fn three_scripted_eval_buildings_are_in_their_ifc_once() {
    let ids = ["G04_hypar_roof", "G16_fins_facade", "G40_stepped_pyramid"];
    let (seen, bad) = scripted_once(Some(&ids));
    assert!(
        seen == ids.len() && bad.is_empty(),
        "{seen} buildings\n{}",
        bad.join("\n")
    );
}
