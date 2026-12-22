// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::railing::{checks, hosts as host_list};
use crate::click_edit as ce;
use crate::elem::api;
use ddc_model::{Error, Model, RailingHost, RailingSpec, StairSpec, TypeScope};

fn fx() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let id = m.add_railing(&RailingSpec::new(l0, RailingHost::Path(vec![(0.0, 0.0, 0.0), (4.0, 0.0, 0.0)]))).unwrap();
    (m, l0, id)
}

fn set(m: &mut Model, id: i64, name: &str, v: &str) -> Result<(), Error> {
    api::set(m, "railing", id, name, v, &TypeScope::Auto)
}

fn oks(m: &Model, id: i64) -> Vec<(&'static str, bool)> {
    checks(m, &[id]).unwrap().iter().map(|c| (c.key, c.ok)).collect()
}

#[test]
fn a_baluster_spacing_is_an_element_value_and_one_undo_step() {
    let (mut m, _, id) = fx();
    assert!(ce::keys("railing").contains(&"baluster_spacing"));
    let top = m.op_top().unwrap();
    set(&mut m, id, "baluster_spacing", "0.14").unwrap();
    assert_eq!(m.op_top().unwrap(), top + 1);
    assert!((m.railing(id).unwrap().baluster_spacing - 0.14).abs() < 1e-9);
    m.undo().unwrap();
    assert!((m.railing(id).unwrap().baluster_spacing - 0.12).abs() < 1e-9);
    assert!(set(&mut m, id, "baluster_spacing", "many").is_err());
    assert_eq!(m.op_top().unwrap(), top, "a refusal writes nothing");
}

#[test]
fn the_checks_flag_a_low_guard_and_a_wide_gap() {
    let (mut m, _, id) = fx();
    assert_eq!(oks(&m, id), [("railing.check.height", true), ("railing.check.gap", true)]);
    set(&mut m, id, "height", "0.85").unwrap();
    assert_eq!(oks(&m, id)[0], ("railing.check.height", false));
    set(&mut m, id, "height", "1.0").unwrap();
    assert_eq!(oks(&m, id)[0], ("railing.check.height", true));
    // gap = spacing - baluster (0.02): 0.17 leaves 0.15, 0.12 leaves 0.10
    set(&mut m, id, "baluster_spacing", "0.17").unwrap();
    let c = checks(&m, &[id]).unwrap();
    assert!(!c[1].ok && (c[1].value - 0.15).abs() < 1e-9, "{c:?}");
    set(&mut m, id, "baluster_spacing", "0.12").unwrap();
    assert!(checks(&m, &[id]).unwrap()[1].ok);
    // several railings: the lowest guard and the widest gap decide
    let l = m.railing(id).unwrap().level;
    let b = m.add_railing(&RailingSpec::new(l, RailingHost::Path(vec![(0.0, 1.0, 0.0), (4.0, 1.0, 0.0)]))).unwrap();
    set(&mut m, b, "height", "0.85").unwrap();
    let c = checks(&m, &[id, b]).unwrap();
    assert!(!c[0].ok && (c[0].value - 0.85).abs() < 1e-9);
}

#[test]
fn a_railing_on_a_stair_follows_it_and_the_action_selects_the_stair() {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let top = ed.model.add_level("L1", 3.0).unwrap();
    let st = ed.model.add_stair(&StairSpec::straight(ed.level, top, (0.0, 0.0), 0.0)).unwrap();
    super::stair::railings_set(&mut ed.model, st, "both").unwrap();
    let sk = ed.model.add_railing(&RailingSpec::new(ed.level, RailingHost::Path(vec![(0.0, 5.0, 0.0), (4.0, 5.0, 0.0)]))).unwrap();
    ed.reload().unwrap();
    let [l, r] = super::stair::sides(&ed.model, st).unwrap();
    let (l, r) = (l.unwrap(), r.unwrap());

    let both = [("railing", l), ("railing", r)];
    assert_eq!(ce::railing_hosts(&ed.model, &both), vec![("stair", st)], "both sides follow one stair");
    assert!(ce::railing_hosts(&ed.model, &[("railing", l), ("railing", sk)]).is_empty(), "a sketch railing follows nothing");
    assert!(ce::railing_hosts(&ed.model, &[("railing", sk)]).is_empty());
    assert_eq!(host_list(&ed.model, &[l]), vec![("stair", st)]);

    ed.selection = both.iter().filter_map(|&(k, id)| crate::editor::structx::sel(k, id)).collect();
    let hosts = ce::railing_hosts(&ed.model, &ce::items(&ed.selection));
    ce::select_hosts(&mut ed, &hosts);
    assert_eq!(ce::items(&ed.selection), vec![("stair", st)]);
}

#[test]
fn railing_editor_keys_are_translated_everywhere() {
    use ddc_ui::i18n::{Catalog, Lang};
    let en: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(include_str!("../../../ui/data/i18n/en/railing_editor.json")).unwrap();
    assert_eq!(en.len(), 8);
    let base = Catalog::new(Lang::En);
    for &l in Lang::listed() {
        let c = Catalog::new(l);
        for k in en.keys() {
            let t = c.t(k);
            assert!(t != *k && !t.is_empty(), "{l:?} {k}");
            if !l.code().starts_with("en") {
                assert_ne!(t, base.t(k), "{l:?} {k}: English copy");
            }
        }
    }
}

const FLOOR: [(f64, f64); 4] = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
const WIDER: [(f64, f64); 4] = [(0.0, 0.0), (9.0, 0.0), (9.0, 4.0), (0.0, 4.0)];

/// A floor with a railing round it, or with `path` as a sketched one.
fn floor(outer: &[(f64, f64)], path: Option<Vec<(f64, f64, f64)>>) -> (crate::editor::Editor, i64, i64) {
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let layer = ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 };
    let st = ed.model.add_slab_type("floor of the test", &[layer]).unwrap();
    let spec = ddc_model::SlabSpec { level: ed.level, slab_type: st, offset: 0.0, outer: outer.to_vec(), holes: vec![] };
    let slab = ed.model.add_slab(&spec).unwrap();
    let host = match path {
        Some(p) => RailingHost::Path(p),
        None => ed.model.railing_edge("slab", slab, 0, None).unwrap(),
    };
    let r = ed.model.add_railing(&RailingSpec::new(ed.level, host)).unwrap();
    ed.reload().unwrap();
    (ed, slab, r)
}

/// Plan, 3D, section, schedule: everything drawn and listed of the project.
fn outputs(ed: &mut crate::editor::Editor) -> Vec<(&'static str, String)> {
    let spec = ddc_model::SectionSpec {
        kind: ddc_model::ViewKind::Section,
        name: "A".into(),
        a: (8.0, -1.0),
        b: (8.0, 5.0),
        depth: 5.0,
        far_clip: true,
        steps: vec![],
    };
    let section = ed.model.section_view(&spec, &[]).unwrap();
    let sched = crate::schedule::build(ed, crate::schedule::Cat::Railings);
    let mut c = crate::edit3d::scene3d::Cache::default();
    vec![
        ("plan", crate::geom_props::tests::plan_sig(ed)),
        ("3D", format!("{:?}", crate::geom_props::tests::scene_fp(ed, &mut c))),
        ("section", format!("{section:?}")),
        ("schedule", format!("{:?}", sched.rows)),
    ]
}

/// After an edit of the floor every output is what a railing drawn at the new edge gives.
#[test]
fn the_outputs_after_a_host_edit_are_those_of_a_railing_drawn_there() {
    let (mut ed, slab, r) = floor(&FLOOR, None);
    let before = outputs(&mut ed);
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut Model| m.set_slab_boundary(slab, &WIDER, &[])))).unwrap();
    let after = outputs(&mut ed);
    let at = [(0.05, 0.05, 0.0), (8.95, 0.05, 0.0), (8.95, 3.95, 0.0), (0.05, 3.95, 0.0), (0.05, 0.05, 0.0)];
    assert_eq!(ed.model.railing_path(r).unwrap().len(), at.len());
    let path = ed.model.railing_path(r).unwrap();
    for (p, q) in path.iter().zip(at) {
        assert!((p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9 && (p.2 - q.2).abs() < 1e-9, "{path:?}");
    }
    let (mut twin, _, _) = floor(&WIDER, Some(path));
    for ((got, want), was) in after.iter().zip(outputs(&mut twin)).zip(&before) {
        assert!(got.1 == want.1, "{}: not as drawn there", got.0);
        assert!(got.1 != was.1, "{}: unchanged by the edit", got.0);
    }
    ed.undo();
    assert!(outputs(&mut ed) == before, "undo");
}

#[test]
fn a_railing_names_its_floor_or_ramp_as_host_and_goes_with_it() {
    let (mut ed, slab, r) = floor(&FLOOR, None);
    let host = |m: &Model, id: i64| api::own_value(m, "railing", id, "host").and_then(|r| r.value).unwrap();
    assert_eq!(host(&ed.model, r), format!("slab {slab} edge"));
    assert_eq!(ce::railing_hosts(&ed.model, &[("railing", r)]), [("slab", slab)]);
    ce::select_hosts(&mut ed, &[("slab", slab)]);
    assert_eq!(ce::items(&ed.selection), [("slab", slab)]);

    let mut s = ddc_model::RampSpec::new(ed.level, None, vec![(0.0, 10.0), (8.0, 10.0)]);
    s.top_offset = 0.5;
    ed.model.fit_ramp(&mut s).unwrap();
    let ramp = ed.model.add_ramp(&s).unwrap();
    set(&mut ed.model, r, "host", &format!("ramp {ramp} right")).unwrap();
    assert_eq!(host(&ed.model, r), format!("ramp {ramp} right"));
    let edge = ed.model.ramp_layout(ramp).unwrap().edge_paths()[1].clone();
    assert!((ed.model.railing_geom(r).unwrap().path[0] - edge[0]).len() < 1e-9);
    for wrong in ["slab 999 edge", "slab 1 hole 3", "ramp 1", "wall 1 left"] {
        assert!(set(&mut ed.model, r, "host", wrong).is_err(), "{wrong}");
    }
    set(&mut ed.model, r, "host", &format!("floor {slab} edge")).unwrap();

    let items = vec![("slab".to_string(), slab)];
    let (list, n) = crate::elem::stairs::delete_list(&ed.model, items.clone());
    assert_eq!((list.len(), n), (2, 1));
    let deps = crate::editor::delete_deps::collect(ed.model.sql(), &items, ed.level);
    assert!(deps.counts.contains(&("railing", 1)), "the delete question counts it: {deps:?}");
}

#[test]
fn the_status_line_names_railings_whose_edge_an_edit_removed() {
    let (mut ed, slab, whole) = floor(&FLOOR, None);
    let host = ed.model.railing_edge("slab", slab, 0, Some([(1.0, 0.0), (5.0, 0.0)])).unwrap();
    let part = ed.model.add_railing(&RailingSpec::new(ed.level, host)).unwrap();
    ed.reload().unwrap();
    let far = [(8.0, 0.0), (12.0, -4.0), (12.0, 4.0)];
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m: &mut Model| m.set_slab_boundary(slab, &far, &[])))).unwrap();
    let want = crate::tr("railing.edge_gone", &[("n", "1")]);
    assert_eq!(ed.status.as_deref(), Some(want.as_str()));
    assert_eq!(ed.status_severity(), Some(crate::status::Severity::Warning));
    assert_eq!(ed.model.railings_on("slab", slab).unwrap(), [whole], "{part} stands on its own");
    // a caller that then says what it did keeps the note, once
    ed.status = Some("done".into());
    ed.settle_status();
    assert_eq!(ed.status, Some(format!("done \u{b7} {want}")));
    ed.status = Some("next".into());
    ed.settle_status();
    assert_eq!(ed.status.as_deref(), Some("next"));
    ed.undo();
    assert_eq!(ed.model.railings_on("slab", slab).unwrap(), [whole, part]);
}
