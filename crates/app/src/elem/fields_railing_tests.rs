// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::railing::{checks, host_stairs};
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
    assert_eq!(ce::railing_hosts(&ed.model, &both), vec![st], "both sides follow one stair");
    assert!(ce::railing_hosts(&ed.model, &[("railing", l), ("railing", sk)]).is_empty(), "a sketch railing follows nothing");
    assert!(ce::railing_hosts(&ed.model, &[("railing", sk)]).is_empty());
    assert_eq!(host_stairs(&ed.model, &[l]), vec![st]);

    ed.selection = both.iter().filter_map(|&(k, id)| crate::editor::structx::sel(k, id)).collect();
    let hosts = ce::railing_hosts(&ed.model, &ce::items(&ed.selection));
    ce::select_stairs(&mut ed, &hosts);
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
