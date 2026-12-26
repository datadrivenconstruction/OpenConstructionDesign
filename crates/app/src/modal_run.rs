// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Command "Run modal analysis": the analytical model of the building, mass from the member
//! densities, the slabs and the permanent load cases, a real modal run stored with the project. The shapes
//! then show in the Design values window and over the 3D view.

use ddc_calc::{CalcError, ModalSpec, RunOptions};
use ddc_model::LoadCase;

use crate::shell::EditorApp;
use crate::status::Severity;

/// Natural modes asked for: enough for the sway and twist of a small building.
pub const MODES: usize = 6;

/// Load cases whose loads become mass, full weight: the permanent ones. The run takes their loads
/// without the own weight, which members and slabs give in every modal run.
pub fn mass_cases(cases: &[LoadCase]) -> Vec<(String, f64)> {
    cases.iter().filter(|c| c.category == "permanent").map(|c| (c.name.clone(), 1.0)).collect()
}

/// Text key of the reason a run was refused, from the codes of its blocking issues: the cause a
/// person fixes first wins.
pub fn refusal(codes: &[&str]) -> &'static str {
    let has = |c: &[&str]| codes.iter().any(|x| c.contains(x));
    if has(&["no_members"]) {
        "modal.err.no_members"
    } else if has(&["no_section", "no_material"]) {
        "modal.err.no_section"
    } else if has(&["unstable", "unsupported"]) {
        "modal.err.unstable"
    } else {
        "modal.err.other"
    }
}

/// Text key of a modal step that failed after the static run, from the solver's note.
pub fn failure(note: &str) -> &'static str {
    if note.contains("no mass") || note.contains("no mode with mass") {
        "modal.err.no_mass"
    } else if note.contains("singular") {
        "modal.err.unstable"
    } else {
        "modal.err.other"
    }
}

fn spec(m: &ddc_model::Model) -> ModalSpec {
    ModalSpec {
        modes: MODES,
        mass: ddc_fem::MassModel::Consistent,
        mass_cases: mass_cases(&m.load_cases().unwrap_or_default()),
        // the spectrum only when the country profile names every value it needs
        seismic: ddc_calc::seismic_from_profile(m).ok(),
    }
}

/// A stored modal run: the row with its parts, as the assistant's copy hands it to the open project.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub row: ddc_model::CalcRun,
    pub parts: Vec<(String, Vec<u8>)>,
}

/// The run that answers: its id, the stats the answer reads, and whether it was solved now.
#[derive(Clone, Debug)]
pub struct Got {
    pub id: i64,
    pub hash: String,
    pub stats: serde_json::Value,
    pub fresh: bool,
}

/// Parts a run may store, all carried along with it.
const PARTS: [&str; 6] = ["input", "nodes", "reactions", "members", "modes", "design"];

fn options(m: &ddc_model::Model) -> RunOptions<'static> {
    RunOptions { modal: Some(spec(m)), ..RunOptions::default() }
}

/// The newest stored run when it has mode shapes for this exact solver input: windows and
/// reports show the newest run only, so an older match would leave them on other values.
fn usable(m: &ddc_model::Model, hash: &str) -> Option<Got> {
    let r = m.calc_runs().ok()?.into_iter().next().filter(|r| r.input_hash == hash)?;
    let id = r.id;
    // a run without its mass parts comes from a version that left out the slabs
    if !r.stats["modal"]["mass"].is_object() || m.calc_blob(id, "modes").ok()?.is_none() {
        return None;
    }
    Some(Got { id, hash: hash.to_string(), stats: r.stats, fresh: false })
}

fn filter_keys(filters: &ddc_model::LoadFilters, q: &str) -> Result<Vec<String>, String> {
    filters.iter().find(|f| f.0 == q).map_or_else(|| Err("the query was not run".to_string()), |f| f.1.clone())
}

/// Hash of the input a modal run of `m` solves; none when the input is refused before solving.
pub fn input_hash(m: &ddc_model::Model) -> Option<String> {
    let filters = m.load_filters();
    let resolve = |q: &str| filter_keys(&filters, q);
    let o = options(m);
    let inp = ddc_calc::build_input(m, Some(&resolve)).ok()?;
    if inp.blocking() {
        return None;
    }
    let j = ddc_calc::run::hashed_json(&inp, &o.fem, o.modal.as_ref());
    Some(ddc_calc::run::input_hash(j.to_string().as_bytes()))
}

/// The run behind the command and the `run_modal_analysis` tool: the stored run for the current
/// input when there is one, else a new run stored now; or the text key of the refusal with why.
pub fn ensure(m: &ddc_model::Model) -> Result<Got, (&'static str, String)> {
    if let Some(why) = m.filter_load_failure() {
        return Err(("modal.err.other", why));
    }
    if let Some(g) = input_hash(m).and_then(|h| usable(m, &h)) {
        return Ok(g);
    }
    let filters = m.load_filters();
    let resolve = |q: &str| filter_keys(&filters, q);
    match ddc_calc::run(m, &RunOptions { resolver: Some(&resolve), ..options(m) }) {
        Ok(out) => {
            if out.modal.is_none() {
                let note = out.issues.iter().find(|i| i.code == "modal_failed").map_or("", |i| i.note.as_str());
                return Err((failure(note), note.to_string()));
            }
            let id = out.run_id.ok_or(("modal.err.other", "the run was not stored".to_string()))?;
            let r = m.calc_run(id).ok().flatten().ok_or(("modal.err.other", "the stored run is missing".to_string()))?;
            Ok(Got { id, hash: out.input_hash, stats: r.stats, fresh: true })
        }
        Err(CalcError::Blocked(v)) => {
            let codes: Vec<&str> = v.iter().filter(|i| i.blocking).map(|i| i.code).collect();
            let notes: Vec<String> = v.iter().filter(|i| i.blocking).map(|i| format!("{} {}", i.key, i.note)).collect();
            Err((refusal(&codes), notes.join("; ")))
        }
        Err(e) => Err(("modal.err.other", e.to_string())),
    }
}

/// The stored run `id` of `m` with all its parts.
pub fn carry(m: &ddc_model::Model, id: i64) -> Result<Carried, String> {
    let row = m.calc_run(id).map_err(|e| e.to_string())?.ok_or("no such run")?;
    let mut parts = vec![];
    for p in PARTS {
        if let Some(b) = m.calc_blob(id, p).map_err(|e| e.to_string())? {
            parts.push((p.to_string(), b));
        }
    }
    Ok(Carried { row, parts })
}

/// Stores a carried run in `m` unless a run with mode shapes for the same input is there already;
/// the id of the run `m` now holds.
pub fn adopt(m: &ddc_model::Model, c: &Carried) -> Result<i64, String> {
    if let Some(g) = usable(m, &c.row.input_hash) {
        return Ok(g.id);
    }
    let parts: Vec<(&str, &[u8])> = c.parts.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let id = m.add_calc_run(&c.row, &parts).map_err(|e| e.to_string())?;
    m.retain_calc_runs().map_err(|e| e.to_string())?;
    Ok(id)
}

/// What the tool answers, from the stored run's stats: per mode period, frequency and
/// participating mass ratio X, Y, Z; the cumulative ratios, the Sturm check and the review note.
/// `shown` counts from 1.
pub fn result_json(stats: &serde_json::Value, shown: usize) -> serde_json::Value {
    let md = &stats["modal"];
    let r = |x: &serde_json::Value| (x.as_f64().unwrap_or(0.0) * 1e4).round() / 1e4;
    let xyz = |v: &serde_json::Value| serde_json::json!({ "x": r(&v[0]), "y": r(&v[1]), "z": r(&v[2]) });
    let empty = vec![];
    let modes: Vec<_> = md["modes"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .enumerate()
        .map(|(i, x)| serde_json::json!({ "mode": i + 1, "period_s": r(&x["period"]), "freq_hz": r(&x["freq"]), "ratio": xyz(&x["ratio"]) }))
        .collect();
    serde_json::json!({
        "modes": modes,
        "cum_ratio": xyz(&md["cum_ratio"]),
        "sturm_ok": md["sturm"]["ok"],
        "sturm": { "below": md["sturm"]["below"], "found": md["sturm"]["found"] },
        "converged": md["converged"],
        "check": md["check"],
        "shown_mode": shown,
    })
}

/// Number of modes and first period of a run's stats.
pub fn count_and_period(stats: &serde_json::Value) -> (usize, f64) {
    let modes = stats["modal"]["modes"].as_array().map_or(&[][..], Vec::as_slice);
    (modes.len(), modes.first().and_then(|x| x["period"].as_f64()).unwrap_or(0.0))
}

/// The status line after a run: its first period, and why the run is suspect.
pub fn done_text(cat: &ddc_ui::i18n::Catalog, r: &ddc_model::CalcRun) -> String {
    let num = |v, places| crate::units::fmt_num_lang(v, places, cat.lang);
    let (n, t) = count_and_period(&r.stats);
    let mut out = cat.tf("modal.done", &[("n", &n.to_string()), ("t", &num(t, 3))]);
    for x in r.notes().iter().filter(|x| x.key.starts_with("calc.suspect")) {
        out = format!("{out} {}", x.fill(&cat.t(x.key), &x.names, |t| num(t, 1)));
    }
    out
}

fn show(a: &mut EditorApp, mode: Option<usize>, id: i64) {
    a.hvac_values.forget();
    a.hvac_values.open = true;
    a.hvac_values.seek_loads = crate::room_loads::SEEK_FRAMES;
    crate::mode_shapes::with(|v| {
        v.on = true;
        v.want = mode;
    });
    if let Ok(Some(r)) = a.ed.model.calc_run(id) {
        let text = done_text(&a.sh.cat, &r);
        a.ed.say(Severity::Warning, text);
    }
}

/// Runs on the open project (or reuses its stored run for the same input) and shows the shapes;
/// `mode` (from 0) is the one to show.
pub fn run_and_show(a: &mut EditorApp, mode: Option<usize>) {
    a.ed.model.set_load_filters(crate::ai::modify_plan::load_filters(&a.ed));
    match ensure(&a.ed.model) {
        Ok(g) => show(a, mode, g.id),
        Err((key, why)) => a.ed.say(Severity::Refusal, crate::tr(key, &[("why", &why)])),
    }
}

/// Shows a run the assistant solved on its copy: stored in the open project, not solved again.
pub fn adopt_and_show(a: &mut EditorApp, mode: usize, c: &Carried) {
    match adopt(&a.ed.model, c) {
        Ok(id) => show(a, Some(mode), id),
        Err(why) => a.ed.say(Severity::Refusal, crate::tr("modal.err.other", &[("why", &why)])),
    }
}

fn h_run(a: &mut EditorApp) {
    run_and_show(a, None);
}

pub fn register(a: &mut EditorApp) {
    a.register_command("str.modal_run", h_run);
}

#[cfg(test)]
#[path = "modal_run_tests.rs"]
mod tests;
