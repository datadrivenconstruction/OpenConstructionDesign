// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::*;
use ddc_model::{FootingSpec, FootingStep, Model};

fn case(name: &str, category: &str, self_weight: bool) -> LoadCase {
    LoadCase {
        id: 0,
        name: name.into(),
        category: category.into(),
        self_weight,
        note: String::new(),
        locked: false,
        src: String::new(),
    }
}

#[test]
fn modal_mass_takes_every_permanent_case() {
    let cs = [case("G", "permanent", true), case("G2", "permanent", false), case("Q", "imposed_office", false)];
    assert_eq!(mass_cases(&cs), vec![("G".to_string(), 1.0), ("G2".to_string(), 1.0)]);
    assert!(mass_cases(&[]).is_empty());
}

#[test]
fn modal_refusal_names_the_cause_a_person_fixes_first() {
    assert_eq!(refusal(&["unstable", "no_members"]), "modal.err.no_members");
    assert_eq!(refusal(&["unstable", "no_material"]), "modal.err.no_section");
    assert_eq!(refusal(&["unstable"]), "modal.err.unstable");
    assert_eq!(refusal(&["solver_input"]), "modal.err.other");
    assert_eq!(failure("the model has no mass on free DOFs: give a density"), "modal.err.no_mass");
    assert_eq!(failure("Sturm check: K - shift M stays singular"), "modal.err.unstable");
}

/// The sample house: terrace columns and beams on no footing, the frame floats.
fn sample() -> Model {
    crate::help::sample::build_in(ddc_ui::i18n::Lang::En).expect("sample")
}

fn columns(m: &Model) -> Vec<i64> {
    let a = m.analytical().expect("analytical");
    a.members.iter().filter(|x| x.kind == "column").map(|x| x.id).collect()
}

fn footings(m: &mut Model) {
    let cols = columns(m);
    assert!(!cols.is_empty(), "the sample has load-bearing columns");
    let lvl = m.level_list().expect("levels")[0].0;
    let s = FootingSpec {
        level: lvl,
        column: None,
        at: (0.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.2, l: 1.2, h: 0.5 }],
        top_offset: 0.0,
        material: "concrete".into(),
    };
    m.footings_under_columns(&cols, &s).expect("footings");
}

fn opts(m: &Model) -> RunOptions<'static> {
    RunOptions { modal: Some(spec(m)), ..RunOptions::default() }
}

#[test]
fn modal_run_of_a_frame_without_supports_is_refused_in_plain_words() {
    let m = sample();
    match ddc_calc::run(&m, &opts(&m)) {
        Err(CalcError::Blocked(v)) => {
            let codes: Vec<&str> = v.iter().filter(|i| i.blocking).map(|i| i.code).collect();
            assert_eq!(refusal(&codes), "modal.err.unstable", "{codes:?}");
        }
        Err(e) => panic!("unexpected error {e}"),
        Ok(o) => panic!("a floating frame was solved: modal {:?}", o.modal.is_some()),
    }
    assert!(m.calc_runs().expect("runs").is_empty(), "a refused run stores nothing");
}

#[test]
fn modal_run_of_the_sample_frame_on_footings_stores_real_mode_shapes() {
    let mut m = sample();
    footings(&mut m);
    let out = ddc_calc::run(&m, &opts(&m)).unwrap_or_else(|e| panic!("run refused: {e}"));
    let md = out.modal.as_ref().unwrap_or_else(|| panic!("modal failed: {:?}", out.issues.iter().map(|i| &i.note).collect::<Vec<_>>()));
    assert_eq!(md.modal.modes.len(), MODES);
    let t: Vec<f64> = md.modal.modes.iter().map(|x| x.period).collect();
    assert!(t.iter().all(|p| p.is_finite() && *p > 0.0), "{t:?}");
    assert!(t.windows(2).all(|w| w[0] >= w[1] - 1e-12), "periods fall: {t:?}");
    // the run the window reads: newest, with a modes blob the overlay parses
    let r = m.calc_runs().expect("runs").into_iter().next().expect("stored");
    assert_eq!(Some(r.id), out.run_id);
    let b = m.calc_blob(r.id, "modes").expect("blob").expect("modes blob");
    let s = crate::mode_shapes::Shapes::parse(r.id, &b, &r.stats).expect("parsed");
    assert_eq!(s.count(), MODES);
    assert!(s.peak(0) > 0.0);
    // the analytical nodes move: the shape drawn in 3D is not the rest shape
    let a = m.analytical().expect("analytical");
    let nodes: Vec<[f64; 3]> = a.nodes.iter().map(|p| [p.x, p.y, p.z]).collect();
    let moved = crate::mode_shapes::displaced(&nodes, &a.node_keys, &s, 0, 1.0, 1.0);
    let far = nodes.iter().zip(&moved).map(|(p, q)| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt()).fold(0.0, f64::max);
    assert!((far - 1.0).abs() < 1e-9, "largest drawn move is the amplitude: {far}");
}

#[test]
fn modal_run_solve_and_its_answer_match_the_stored_run() {
    let (key, _) = ensure(&sample()).err().expect("a floating frame is refused");
    assert_eq!(key, "modal.err.unstable");
    let mut m = sample();
    footings(&mut m);
    let out = ddc_calc::run(&m, &opts(&m)).unwrap_or_else(|e| panic!("refused: {e}"));
    let md = out.modal.expect("modes");
    let g = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(Some(g.id), out.run_id, "the stored run answers");
    let j = result_json(&g.stats, 3);
    let modes = j["modes"].as_array().expect("modes");
    assert_eq!(modes.len(), MODES);
    assert_eq!(j["shown_mode"], serde_json::json!(3));
    assert_eq!(j["sturm_ok"], serde_json::json!(md.modal.sturm.ok));
    assert_eq!(j["check"], serde_json::json!(md.modal.check));
    for (i, x) in md.modal.modes.iter().enumerate() {
        let near = |v: &serde_json::Value, w: f64| (v.as_f64().unwrap_or(f64::NAN) - w).abs() < 1e-4;
        assert!(near(&modes[i]["period_s"], x.period) && near(&modes[i]["freq_hz"], x.freq), "{}", modes[i]);
        assert!(near(&modes[i]["ratio"]["x"], x.ratio[0]) && near(&modes[i]["ratio"]["y"], x.ratio[1]), "{}", modes[i]);
    }
    assert!((j["cum_ratio"]["x"].as_f64().unwrap_or(-1.0) - md.modal.cum_ratio[0]).abs() < 1e-4);
}

#[test]
fn modal_run_reuses_the_stored_run_of_an_unchanged_model_and_solves_a_changed_one() {
    let mut m = sample();
    footings(&mut m);
    let a = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(a.fresh, "the first run solves");
    let b = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(!b.fresh, "an unchanged model is not solved again");
    assert_eq!((b.id, &b.hash), (a.id, &a.hash));
    assert_eq!(m.calc_runs().expect("runs").len(), 1, "no new calc_run row");
    assert_eq!(result_json(&b.stats, 1), result_json(&a.stats, 1));
    // a heavier permanent case changes the mass: a new input, a new run
    m.add_load_case(&LoadCase { src: "manual".into(), ..case("Finishes", "permanent", false) }).expect("case");
    assert_ne!(input_hash(&m).as_deref(), Some(a.hash.as_str()), "the mass cases are in the input");
    let c = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(c.fresh && c.id != a.id, "a changed model is solved again");
    assert_eq!(m.calc_runs().expect("runs").len(), 2);
}

#[test]
fn modal_run_carried_to_another_copy_is_stored_once_and_reused_there() {
    let mut m = sample();
    footings(&mut m);
    let g = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    let c = carry(&m, g.id).expect("carry");
    assert!(c.parts.iter().any(|(p, _)| p == "modes"), "the shapes travel");
    // the same building built again: another file with the same solver input and no runs
    let mut other = sample();
    footings(&mut other);
    assert!(other.calc_runs().expect("runs").is_empty());
    let id = adopt(&other, &c).expect("adopt");
    assert_eq!(adopt(&other, &c).expect("again"), id, "stored once");
    assert_eq!(other.calc_runs().expect("runs").len(), 1);
    let h = ensure(&other).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(!h.fresh && h.id == id, "the copy shows the carried run without solving");
}

#[test]
fn modal_run_after_a_material_value_was_taken_back_shows_the_current_values_again() {
    let mut m = sample();
    footings(&mut m);
    let a = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    let name = m.frame_materials().expect("materials").into_keys().next().expect("a material");
    let e = m.frame_material(&name).expect("values").expect("known")[0];
    let set = ddc_model::MatSet { key: ddc_model::MatKey::E, si: Some(e * 0.8), source: String::new() };
    let outdated = |m: &Model| m.review_items().expect("items").iter().find(|i| i.kind == "structural").expect("run").values != ddc_model::RunValues::Same;
    assert!(!outdated(&m));
    m.set_material_values(&name, &[set]).expect("set");
    assert!(outdated(&m), "marked, not calculated again by itself");
    assert_eq!(m.calc_runs().expect("runs").len(), 1);
    ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(!outdated(&m));
    m.undo().expect("undo");
    assert!(outdated(&m));
    let c = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert_eq!(c.hash, a.hash);
    assert!(!outdated(&m), "the newest run is the one of the values the model has now");
}

#[test]
fn a_stored_run_without_its_mass_parts_never_answers() {
    let mut m = sample();
    footings(&mut m);
    let g = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    let mut old = carry(&m, g.id).expect("carry");
    old.row.stats["modal"].as_object_mut().expect("modal").remove("mass");
    let mut other = sample();
    footings(&mut other);
    adopt(&other, &old).expect("adopt");
    assert_eq!(other.calc_runs().expect("runs")[0].notes()[0].key, "calc.modal.old_mass");
    let h = ensure(&other).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(h.fresh, "the old result is solved again");
    let mut new = other.calc_run(h.id).expect("run").expect("stored");
    new.status = "suspect".into();
    new.stats["lost"] = 17280.0.into();
    let line = super::done_text(&ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En), &new);
    assert!(line.contains("17.3") && !line.contains('{'), "the status line names the lost tonnes: {line}");
    assert!(new.notes().iter().all(|n| n.key != "calc.modal.old_mass"), "{:?}", new.notes());
}

/// A run suspect for every reason there is: the longest notice.
fn suspect_run() -> ddc_model::CalcRun {
    let mut m = sample();
    footings(&mut m);
    let g = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    let mut r = m.calc_run(g.id).expect("run").expect("stored");
    r.status = "suspect".into();
    r.stats["lost"] = 17280.0.into();
    r.stats["edge_slabs"] = serde_json::json!([101, 102, 103, 104, 105, 106, 107]);
    r.stats["balanced"] = false.into();
    r
}

#[test]
fn the_notice_of_a_run_takes_the_decimal_mark_of_the_language() {
    let r = suspect_run();
    let t = count_and_period(&r.stats).1;
    for (lang, mark, tonnes) in [(ddc_ui::Lang::En, '.', "17.3"), (ddc_ui::Lang::De, ',', "17,3")] {
        let line = done_text(&ddc_ui::i18n::Catalog::new(lang), &r);
        let period = format!("{t:.3}").replace('.', &mark.to_string());
        assert!(line.contains(tonnes) && line.contains(&period), "{line}");
    }
}

#[test]
fn the_longest_notice_of_a_run_is_shown_whole_in_every_language() {
    let r = suspect_run();
    for &lang in ddc_ui::Lang::ALL {
        let cat = ddc_ui::i18n::Catalog::new(lang);
        let mut q = ddc_ui::notify::Toasts::default();
        q.push(ddc_ui::notify::Level::Warning, done_text(&cat, &r), None);
        let p = crate::layout_contract::probe_id(egui::Id::new("ddc.toasts"), |c| {
            ddc_ui::widgets::toasts::show(c, &ddc_ui::theme::of(c), &cat, &mut q, 24.0);
        });
        assert!(p.text.iter().any(|t| t.chars().count() > 40), "{}: no notice", lang.code());
        let cut: Vec<_> = p.text.iter().filter(|t| t.ends_with('…')).chain(&p.elided).collect();
        assert!(cut.is_empty(), "{}: {cut:?}", lang.code());
    }
}

#[test]
fn modal_runs_go_out_of_date_when_element_loads_are_set_changed_or_deleted() {
    let mut m = sample();
    footings(&mut m);
    let slabs: Vec<(String, i64)> = {
        let mut q = m.sql().prepare("SELECT id FROM slab ORDER BY id").expect("sql");
        let ids = q.query_map([], |r| r.get::<_, i64>(0)).expect("slabs");
        ids.map(|i| ("slab".to_string(), i.expect("id"))).collect()
    };
    assert!(!slabs.is_empty(), "the sample has slabs");
    let mut set = ddc_model::LoadSet {
        targets: slabs.clone(),
        case: "Finishes".into(),
        category: Some("permanent".into()),
        place: ddc_model::LoadPlace::Area,
        value: 2000.0,
        src: "manual".into(),
        why: None,
        add: false,
        filters: vec![],
    };
    let none = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}")).hash;
    m.set_loads(&set).expect("set");
    let loaded = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(loaded.fresh && loaded.hash != none, "a set load is part of the input");
    set.value = 4000.0;
    m.set_loads(&set).expect("change");
    let changed = ensure(&m).unwrap_or_else(|e| panic!("refused: {e:?}"));
    assert!(changed.fresh && changed.hash != loaded.hash, "a changed load is a new input");
    m.delete_loads(&slabs, None, None).expect("delete");
    assert_ne!(input_hash(&m).as_deref(), Some(changed.hash.as_str()), "a deleted load is a new input");
}
