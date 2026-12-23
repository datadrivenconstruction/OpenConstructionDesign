// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every G case against a scripted build: where the generator or a build of model elements can
//! answer the brief, a scripted model runs it through the real session, the plan is applied and
//! the case's own oracles judge it. The rest wait for a recipe on another branch or a live model.

use super::case::{evals_dir, Case};
use super::gcases;
use super::metrics::Status;
use super::run::{replay_profile, run_case, Made, Opts};
use ddc_ai::fake::{Script, ScriptedProvider};
use serde_json::{json, Value as J};
use std::time::Duration;

fn tool(name: &str, args: J) -> Vec<Script> {
    vec![Script::Tool {
        name: name.into(),
        args,
    }]
}

/// Runs `id` with the scripted answer `steps`: None when every oracle passes, else why not.
fn judged(id: &str, mut steps: Vec<Vec<Script>>) -> Option<String> {
    let case = Case::load(&evals_dir().join("cases").join(format!("{id}.toml")))
        .unwrap_or_else(|e| panic!("{e}"));
    steps.push(vec![Script::Text("Done.".into())]);
    let made = Made {
        provider: ScriptedProvider::new(steps),
        replay: None,
        rec: None,
    };
    let o = Opts {
        out: None,
        profile: replay_profile(),
        price_in: 0.0,
        price_out: 0.0,
        turn_timeout: Duration::from_secs(300),
    };
    let m = run_case(&case, &made, &o, None);
    let failed: Vec<String> = m
        .oracles
        .iter()
        .filter(|r| !r.pass)
        .map(|r| format!("{}: want {}, got {}", r.name, r.expected, r.measured))
        .collect();
    (m.status != Status::Pass).then(|| {
        format!(
            "{id}: {:?} {} refusals {:?} failed {failed:#?}",
            m.status, m.note, m.refusals
        )
    })
}

fn site() -> Vec<Script> {
    tool(
        "create_level",
        json!({"title": "Site", "name": "Site", "elevation": 0.0}),
    )
}

/// How a case is built without a live model.
enum Build {
    /// An answer made of model elements, numbers from the brief (`gcases`).
    Steps(fn() -> Vec<Vec<Script>>),
    /// A recipe that lands with another branch (name, branch): runs once it is here.
    Pending(&'static str, &'static str),
    /// Only a live model builds it, and why.
    Live(&'static str),
}
use Build::*;

const LIVE: &str = "no recipe or generator path: a live model builds it";
const SPIRAL: &str = "a spiral stair item lands with gen/spiral1";

/// Every G case (base file id) and how it is built.
const BUILDS: &[(&str, Build)] = &[
    ("G01_spiral_stair", Live(SPIRAL)),
    ("G02_ribbed_dome", Live(LIVE)),
    ("G03_gridshell_canopy", Steps(gcases::gridshell_canopy)),
    ("G04_hypar_roof", Steps(gcases::hypar_roof)),
    ("G05_twisted_tower", Steps(gcases::twisted_tower)),
    ("G06_cable_net", Live(LIVE)),
    ("G07_vaulted_hall", Steps(gcases::vaulted_hall)),
    ("G08_arch_bridge", Steps(gcases::arch_bridge)),
    ("G09_ship_hull", Live(LIVE)),
    ("G10_chair", Live(LIVE)),
    ("G11_lamp", Live(LIVE)),
    ("G12_sweep_sculpture", Live(LIVE)),
    ("G13_terrain_retaining", Live(LIVE)),
    ("G14_pipe_rack", Live(LIVE)),
    ("G15_tank_nozzles", Live(LIVE)),
    ("G16_fins_facade", Steps(gcases::fin_block)),
    ("G17_voronoi_screen", Steps(gcases::voronoi_screen)),
    ("G18_fractal_tree", Live(LIVE)),
    ("G19_stadium_bowl", Steps(gcases::stadium_bowl)),
    ("G20_amphitheatre", Steps(gcases::amphitheatre)),
    ("G21_minaret_tower", Live(SPIRAL)),
    ("G22_pagoda", Pending("pagoda_tiers", "gen/pagoda1")),
    ("G23_geodesic_sphere", Steps(gcases::geodesic_sphere)),
    ("G24_mobius_pavilion", Steps(gcases::moebius_pavilion)),
    ("G25_wind_turbine", Pending("wind_turbine", "gen/disp2")),
    ("G26_ferris_wheel", Pending("ferris_wheel", "gen/disp2")),
    ("G27_pylon", Live(LIVE)),
    ("G28_cooling_tower", Live(LIVE)),
    ("G29_helical_ramp", Steps(gcases::car_park)),
    ("G30_blob_museum", Live(LIVE)),
    ("G31_suspension_footbridge", Live(LIVE)),
    ("G32_guyed_mast", Live(LIVE)),
    ("G33_lighthouse", Live(LIVE)),
    ("G34_water_tower", Live(LIVE)),
    ("G35_ski_jump", Live(LIVE)),
    ("G36_grain_silos", Live(LIVE)),
    ("G37_arch_hangar", Live(LIVE)),
    ("G38_tensile_sail", Steps(gcases::tensile_sail)),
    ("G39_parabolic_dish", Live(LIVE)),
    ("G39_radio_dish", Live(LIVE)),
    ("G40_stepped_pyramid", Steps(gcases::stepped_pyramid)),
];

fn recipe_steps(name: &str, params: J) -> Option<Vec<Vec<Script>>> {
    let script = super::scenes::scene(name)?;
    Some(vec![
        site(),
        tool(
            "run_script",
            json!({"title": name.replace('_', " "), "script": script, "params": params}),
        ),
    ])
}

/// Base G case ids (no language suffix), sorted.
fn g_ids() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(evals_dir().join("cases"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".toml").map(str::to_string))
        .filter(|n| {
            n.starts_with('G')
                && n.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
                && !n.contains("__")
        })
        .collect();
    v.sort();
    v
}

/// The scripted answers of the cases that have one.
pub(super) fn scripted() -> impl Iterator<Item = (&'static str, Vec<Vec<Script>>)> {
    BUILDS.iter().filter_map(|(id, b)| match b {
        Steps(f) => Some((*id, f())),
        _ => None,
    })
}

/// A new G case must say how it is built; a stale row must go.
#[test]
fn every_g_case_says_how_it_is_built() {
    let have: Vec<&str> = BUILDS.iter().map(|b| b.0).collect();
    assert_eq!(g_ids().iter().map(String::as_str).collect::<Vec<_>>(), have);
}

#[test]
fn every_g_case_with_a_scripted_build_passes_its_oracles() {
    let mut bad = vec![];
    for (id, b) in BUILDS {
        let steps = match b {
            Steps(f) => f(),
            Pending(..) | Live(_) => continue,
        };
        bad.extend(judged(id, steps));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
#[ignore = "recipes from gen/pagoda1 and gen/disp2 are not on this branch yet"]
fn g_cases_with_a_pending_recipe_pass_once_it_lands() {
    let mut bad = vec![];
    for (id, b) in BUILDS {
        let Pending(name, branch) = b else { continue };
        match recipe_steps(name, json!({})) {
            Some(steps) => bad.extend(judged(id, steps)),
            None => bad.push(format!("{id}: recipe {name} is still on {branch}")),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
