// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use super::stair::{checks, sides};
use crate::elem::api;
use ddc_model::{Error, Model, StairSpec, TypeScope};

/// A straight stair from L0 (0 m) to L1 (3 m).
fn fx() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let id = m.add_stair(&StairSpec::straight(l0, l1, (0.0, 0.0), 0.0)).unwrap();
    (m, id)
}

fn get(m: &Model, id: i64, name: &str) -> String {
    api::own_value(m, "stair", id, name).and_then(|r| r.value).unwrap_or_else(|| panic!("stair.{name}"))
}

fn set(m: &mut Model, id: i64, name: &str, v: &str) -> Result<(), Error> {
    api::set(m, "stair", id, name, v, &TypeScope::Auto)
}

fn refused(m: &mut Model, id: i64, name: &str, v: &str, says: &str) {
    let top = m.op_top().unwrap();
    let e = set(m, id, name, v).unwrap_err().to_string();
    assert!(e.contains(says), "{name} = {v}: '{e}' should say '{says}'");
    assert_eq!(m.op_top().unwrap(), top, "{name} = {v}: a refusal writes nothing");
}

#[test]
fn railings_switched_on_are_those_of_the_country() {
    let mut other = 0;
    for c in ["au", "es", "fi", "fr", "it", "us"] {
        let (mut m, id) = fx();
        assert!(m.set_project_country(c).unwrap());
        set(&mut m, id, "railings", "both").unwrap();
        let host = |side| ddc_model::RailingHost::Stair { stair: id, side };
        let level = m.stair(id).unwrap().level;
        let program = ddc_model::RailingSpec::new(level, host(0));
        for (side, r) in sides(&m, id).unwrap().into_iter().enumerate() {
            let (got, want) = (m.railing(r.unwrap()).unwrap(), m.country_railing(level, host(side as u8)));
            assert_eq!((got.height, got.baluster_spacing), (want.height, want.baluster_spacing), "{c}");
            other += usize::from((want.height, want.baluster_spacing) != (program.height, program.baluster_spacing));
        }
    }
    assert!(other > 0, "a country with numbers of its own");
}

#[test]
fn a_riser_count_splits_the_height_evenly_and_is_one_undo_step() {
    let (mut m, id) = fx();
    assert_eq!(get(&m, id, "risers"), "17");
    for n in [15, 16, 18, 20] {
        set(&mut m, id, "risers", &n.to_string()).unwrap();
        let q = m.stair_quantities(id).unwrap();
        assert_eq!(q.risers, n, "{n} risers asked");
        assert!((q.riser - 3.0 / n as f64).abs() < 1e-9);
        assert_eq!(get(&m, id, "risers"), n.to_string());
    }
    m.undo().unwrap();
    assert_eq!(get(&m, id, "risers"), "18", "one undo takes one count back");
    refused(&mut m, id, "risers", "0", "from 1 to 60");
    refused(&mut m, id, "risers", "61", "from 1 to 60");
    refused(&mut m, id, "risers", "many", "whole number");
    // a typed going that 2R + T no longer allows is refused, not bent
    set(&mut m, id, "tread", "0.28").unwrap();
    assert!(set(&mut m, id, "risers", "12").is_err());
    assert_eq!(get(&m, id, "risers"), "18");
}

/// A tread of 0.25 m in 3.1 m: 18 risers of 0.1722 make 2R + T = 0.594 m, 17 of 0.1824 make 0.615 m.
#[test]
fn a_riser_count_repairs_a_stair_that_cannot_be_built() {
    let (mut m, id) = fx();
    set(&mut m, id, "tread", "0.25").unwrap();
    let top = m.stair(id).unwrap().top_level;
    m.update_level(top, "L1", 3.1).unwrap();
    assert!(m.stair_layout(id).is_err());
    assert_eq!(get(&m, id, "risers"), "18");
    set(&mut m, id, "risers", "17").unwrap();
    let q = m.stair_quantities(id).unwrap();
    assert!(q.risers == 17 && (q.riser - 3.1 / 17.0).abs() < 1e-9, "{q:?}");
}

#[test]
fn railings_follow_the_chosen_edges_and_a_new_one_copies_the_kept_one() {
    let (mut m, id) = fx();
    assert_eq!(get(&m, id, "railings"), "none");
    set(&mut m, id, "railings", "left").unwrap();
    let [l, r] = sides(&m, id).unwrap();
    assert!(l.is_some() && r.is_none());
    let mut spec = m.railing(l.unwrap()).unwrap();
    spec.height = 1.1;
    m.update_railing(l.unwrap(), &spec).unwrap();
    let top = m.op_top().unwrap();
    set(&mut m, id, "railings", "both").unwrap();
    assert_eq!(m.op_top().unwrap(), top + 1, "both edges in one undo step");
    let [l2, r2] = sides(&m, id).unwrap();
    assert_eq!(l2, l, "the kept railing stays");
    assert!((m.railing(r2.unwrap()).unwrap().height - 1.1).abs() < 1e-9, "the new one takes its height");
    set(&mut m, id, "railings", "right").unwrap();
    assert_eq!(get(&m, id, "railings"), "right");
    set(&mut m, id, "railings", "none").unwrap();
    assert_eq!(sides(&m, id).unwrap(), [None, None]);
    m.undo().unwrap();
    assert_eq!(get(&m, id, "railings"), "right");
    refused(&mut m, id, "railings", "middle", "none, left, right or both");
}

#[test]
fn the_checks_measure_riser_going_comfort_width_and_landing() {
    let (mut m, id) = fx();
    let keys = |m: &Model| checks(m, id).unwrap().iter().map(|c| (c.key, c.ok)).collect::<Vec<_>>();
    assert_eq!(
        keys(&m),
        [("stair.check.riser", true), ("stair.check.tread", true), ("stair.check.comfort", true), ("stair.check.width", true)]
    );
    set(&mut m, id, "risers", "14").unwrap();
    set(&mut m, id, "width", "0.8").unwrap();
    let k = keys(&m);
    assert!(k.contains(&("stair.check.riser", false)) && k.contains(&("stair.check.width", false)), "{k:?}");
    set(&mut m, id, "stair_shape", "u").unwrap();
    set(&mut m, id, "landing", "0.6").unwrap();
    assert!(keys(&m).contains(&("stair.check.landing", false)), "a U landing shallower than the flight");
}

#[test]
fn stair_editor_keys_are_translated_everywhere() {
    use ddc_ui::i18n::{Catalog, Lang};
    let en: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(include_str!("../../../ui/data/i18n/en/stair_editor.json")).unwrap();
    assert_eq!(en.len(), 26);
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
