// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::rules::{checkable, RULE_PREFIX};
use super::*;
use crate::checks::norm_kinds::{run_pack, PackCtx};
use crate::checks::norm_pack::NormPack;
use crate::checks::{CheckScope, NormLocale};
use crate::{LayerSpec, OpeningSpec, RailingHost, RailingSpec, WallSpec};

const TODAY: &str = "2026-12-06";
const LICENCES: [&str; 14] = [
    "BOE legal notice, reuse licence of 27 Jun 2024",
    "CC BY 4.0",
    "CC0 1.0 (Dutch national law database)",
    "Licence Ouverte 2.0 (etalab-2.0)",
    "NLOD 2.0",
    "OGL 3.0",
    "Oireachtas (Open Data) PSI Licence, CC BY 4.0",
    "Open Data License - Uruguay 0.1",
    "Open Government Data License 1.0 (Taiwan)",
    "Open Government Licence v3.0",
    "Public Data License 1.0 (Japan)",
    "Public domain (US federal law)",
    "Reproduction of Federal Law Order, SI/97-5",
    "US government work (public domain); approved for public release, distribution unlimited",
];

fn model() -> Model {
    Model::open(":memory:").unwrap()
}

fn rows(m: &Model) -> Vec<(String, i64, String, String)> {
    let mut st = m.sql().prepare("SELECT kind, ref, key, CAST(value AS TEXT) FROM prop ORDER BY 1, 2, 3").unwrap();
    let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
    it.collect::<Result<_, _>>().unwrap()
}

fn generic() -> NormPack {
    crate::hvac_profile::packs().resolve("generic").unwrap()
}

#[test]
fn every_shipped_value_fits_its_field_and_names_where_it_was_read() {
    let mut n = 0;
    for t in Topic::ALL {
        assert_eq!(profiles(t).len(), t.files().len(), "{}", t.name());
        for (id, p) in profiles(t) {
            for e in &p.values {
                n += 1;
                let at = format!("{} {id} {} {}", t.name(), e.key, e.applies);
                let f = t.fields().iter().find(|f| f.key == e.key).unwrap_or_else(|| panic!("{at}"));
                let v = e.val().unwrap_or_else(|| panic!("{at}: one value"));
                assert_eq!(problem(f, &v), None, "{at}");
                assert_eq!(e.unit, f.unit, "{at}");
                assert!(["", ">", ">=", "<", "<="].contains(&e.bound.as_str()), "{at}");
                assert!(f.check.is_none_or(|(_, s)| s.fits(&e.bound)), "{at}");
                assert!(!e.clause.trim().is_empty(), "{at}");
                assert!(e.to.is_none_or(|t| v.as_num().is_some_and(|x| t > x)), "{at}");
                assert!(e.from.as_deref().is_none_or(|d| d.len() == 10 && d <= TODAY), "{at}");
                let s = p.sources.get(&e.source).unwrap_or_else(|| panic!("{at}: source"));
                assert!(s.may_ship == "yes" && LICENCES.contains(&s.licence.as_str()), "{at}: {}", s.licence);
                assert!(!s.attribution.is_empty() && !s.edition.is_empty(), "{at}");
                assert!(s.url.as_deref().is_some_and(|u| u.starts_with("https://")), "{at}");
                assert!(s.read_on.len() == 10 && s.read_on.as_str() <= TODAY, "{at}");
            }
        }
    }
    assert!(n > 150, "{n}");
}

#[test]
fn files_sit_under_their_region_and_unshipped_rules_have_no_number() {
    for t in Topic::ALL {
        for (id, p) in profiles(t) {
            assert!(countries().contains(id), "{id}");
            let mut up = hvac::chain(id).into_iter().skip(1);
            assert_eq!(up.next().as_deref(), Some(p.parent.as_str()), "{} {id}", t.name());
            for a in &p.ask {
                assert!(t.fields().iter().any(|f| f.key == a.key), "{id} {}", a.key);
                assert!(p.sources[&a.source].url.is_some(), "{id} {}", a.key);
                assert!(p.values.iter().all(|e| e.key != a.key), "{id} {}", a.key);
            }
            assert!(p.links.iter().all(|l| p.sources.contains_key(l)), "{id}");
        }
    }
    let mut keys: Vec<&str> = Topic::ALL.into_iter().flat_map(Topic::fields).map(|f| f.key).collect();
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all, "a key belongs to one topic");
}

#[test]
fn without_a_country_nothing_is_written_read_or_checked() {
    let mut m = model();
    let before = rows(&m);
    assert_eq!(m.project_country().unwrap(), "");
    assert!(!m.set_project_country("").unwrap());
    for f in Topic::ALL.into_iter().flat_map(Topic::fields) {
        let got = m.country_field(f.key).unwrap();
        assert!(got.values.is_empty() && got.links.is_empty() && !got.rule_not_shipped, "{}", f.key);
        assert_eq!(m.country_word(f.key).unwrap(), None);
    }
    assert!(m.country_rules().unwrap().is_empty());
    for id in crate::hvac_profile::packs().ids() {
        let pack = crate::hvac_profile::packs().resolve(id).unwrap();
        assert_eq!(m.with_country_rules(pack.clone()).unwrap(), pack, "{id}");
    }
    assert_eq!(m.norm_locale().unwrap(), NormLocale::default());
    assert_eq!(m.hvac_country().unwrap(), "generic");
    assert_eq!(rows(&m), before);
    // a number typed without a country is kept and shown, but judges nothing
    assert!(m.set_country_value("guard.height_min", Some(Val::Num(1.1))).unwrap());
    assert!(m.country_rules().unwrap().is_empty());
}

#[test]
fn the_choice_moves_its_followers_in_one_step_and_gives_them_back() {
    let mut m = model();
    let own = NormLocale { pack: "generic".into(), typology: "house".into(), ..NormLocale::default() };
    m.set_norm_locale(&own).unwrap();
    let before = rows(&m);
    assert!(m.set_project_country("no").unwrap());
    assert!(!m.set_project_country("no").unwrap(), "nothing differs");
    assert_eq!(m.project_country().unwrap(), "no");
    assert_eq!(m.hvac_country().unwrap(), "no");
    assert_eq!(m.norm_locale().unwrap().typology, "house");
    m.undo().unwrap();
    assert_eq!(rows(&m), before, "one undo step");

    m.set_project_country("no").unwrap();
    m.set_project_country("jp").unwrap();
    assert_eq!(m.norm_locale().unwrap().pack, pack_of("jp"));
    m.set_project_country("").unwrap();
    assert_eq!(rows(&m), before, "what was there before the first choice");

    // the norm pack chosen by hand after the country stays
    m.set_project_country("jp").unwrap();
    m.set_norm_locale(&NormLocale { pack: "de".into(), ..own }).unwrap();
    m.set_project_country("").unwrap();
    assert_eq!(m.norm_locale().unwrap().pack, "de");
}

#[test]
fn every_country_can_be_chosen_and_an_unknown_one_not() {
    let all = countries();
    assert!(all.windows(2).all(|w| w[0] < w[1]));
    assert!(!all.iter().any(|c| c == "eu" || c == "generic" || c.is_empty()));
    let mut m = model();
    for c in &all {
        assert!(m.set_project_country(c).unwrap(), "{c}");
        assert!(hvac::packs().has(&m.norm_locale().unwrap().pack), "{c}");
        m.with_country_rules(generic()).unwrap();
    }
    assert!(m.set_project_country("xx").is_err());
    assert_eq!(m.project_country().unwrap(), *all.last().unwrap());
    m.sql().execute("UPDATE prop SET value='xx' WHERE kind='country_profile' AND key='country'", []).unwrap();
    assert_eq!(m.project_country().unwrap(), "", "a country from a newer program is none here");
    assert!(m.set_project_country("").unwrap());
    assert!(rows(&m).iter().all(|r| r.0 != "country_profile"));
}

#[test]
fn the_projects_own_value_wins_is_one_step_and_survives_the_file() {
    let dir = std::env::temp_dir().join(format!("ddc_country_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.ddc");
    let path = path.to_string_lossy().into_owned();
    {
        let mut m = Model::open(&path).unwrap();
        m.set_project_country("no").unwrap();
        let f = m.country_field("guard.height_min").unwrap();
        assert_eq!(f.plain().map(|v| (v.value.clone(), v.status)), Some((Val::Num(0.9), Status::Read)));
        assert!(m.set_country_value("guard.height_min", Some(Val::Num(1.05))).unwrap());
        assert!(!m.set_country_value("guard.height_min", Some(Val::Num(1.05))).unwrap());
        m.set_country_value("text.heights", Some(Val::List(vec!["2.5".into(), "3.5".into()]))).unwrap();
        m.set_country_value("plan.scale", Some(Val::Word("1:50".into()))).unwrap();
        m.set_country_value("decimal", Some(Val::Word("comma".into()))).unwrap();
        m.undo().unwrap();
        assert_eq!(m.country_word("decimal").unwrap(), None, "one step back");
    }
    let mut m = Model::open(&path).unwrap();
    assert_eq!(m.project_country().unwrap(), "no");
    let f = m.country_field("guard.height_min").unwrap();
    assert_eq!(f.plain().map(|v| (v.value.clone(), v.layer)), Some((Val::Num(1.05), Layer::Project)));
    assert!(f.values.len() > 1, "the country's value is still listed");
    assert_eq!(m.country_word("plan.scale").unwrap().as_deref(), Some("1:50"));
    assert_eq!(m.country_field("text.heights").unwrap().values[0].value.items(), ["2.5", "3.5"]);
    assert!(m.set_country_value("guard.height_min", None).unwrap());
    assert_eq!(m.country_field("guard.height_min").unwrap().plain().unwrap().value, Val::Num(0.9));
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_values_are_refused_and_bad_rows_are_not_used() {
    let mut m = model();
    let long = "x".repeat(MAX_TEXT + 1);
    for (key, v) in [
        ("guard.height_min", Val::Num(f64::NAN)),
        ("guard.height_min", Val::Num(-1.0)),
        ("guard.height_min", Val::Word("1".into())),
        ("plan.scale", Val::Word("1:3".into())),
        ("text.heights", Val::List(vec![])),
        ("text.heights", Val::List(vec![long])),
        ("no.such_key", Val::Num(1.0)),
    ] {
        assert!(m.set_country_value(key, Some(v)).is_err(), "{key}");
    }
    assert!(m.country_field("no.such_key").is_err());
    for (key, v, unit) in [("guard.height_min", "'tall'", "m"), ("stair.riser_max", "0.2", "mm"), ("plan.scale", "7", "")] {
        let q = format!("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('country_profile',0,'{key}',{v},'{unit}')");
        m.sql().execute(&q, []).unwrap();
        assert!(m.country_field(key).unwrap().values.is_empty(), "{key}");
    }
}

#[test]
fn a_minimum_scale_or_the_rule_of_one_region_is_no_default() {
    let mut m = model();
    for c in countries() {
        m.set_project_country(&c).unwrap();
        for f in Topic::Drawing.fields() {
            let Some(w) = m.country_word(f.key).unwrap() else { continue };
            let values = m.country_field(f.key).unwrap().values;
            let v = values.iter().find(|v| v.value.as_word() == Some(w.as_str())).unwrap();
            assert!(v.bound.is_empty() && v.zone.is_empty() && v.applies.is_empty(), "{c} {}", f.key);
        }
    }
}

#[test]
fn only_what_the_model_can_tell_is_checked() {
    let mut m = model();
    let mut n = 0;
    for c in countries() {
        m.set_project_country(&c).unwrap();
        for r in m.country_rules().unwrap() {
            n += 1;
            assert!(r.id.starts_with(RULE_PREFIX) && checkable(r.field, &r.value), "{}", r.id);
            assert!(r.value.zone.is_empty(), "{}", r.id);
        }
    }
    assert!(n > 40, "{n}");
    // a balcony's guard is not told apart from any other guard
    m.set_project_country("no").unwrap();
    let guards: Vec<_> = m.country_rules().unwrap().into_iter().filter(|r| r.field.key == "guard.height_min").collect();
    assert_eq!(guards.iter().map(|r| r.number).collect::<Vec<_>>(), [0.9]);
}

#[test]
fn added_rules_have_one_id_a_source_and_are_not_added_twice() {
    let mut m = model();
    for c in countries() {
        m.set_project_country(&c).unwrap();
        let pack = m.with_country_rules(generic()).unwrap();
        let mut ids: Vec<&str> = pack.rules.iter().map(|r| r.id.as_str()).collect();
        ids.sort_unstable();
        let all = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), all, "{c}");
        for r in pack.rules.iter().filter(|r| r.id.starts_with(RULE_PREFIX)) {
            assert!(pack.source(&r.source).is_some() && !r.clause.is_empty() && r.verified, "{c} {}", r.id);
        }
        assert_eq!(m.with_country_rules(pack.clone()).unwrap(), pack, "{c}");
    }
    // a pack with the same verified rule under its own id keeps that one
    m.set_project_country("no").unwrap();
    let mut pack = m.with_country_rules(generic()).unwrap();
    let full = pack.rules.len();
    for r in pack.rules.iter_mut().filter(|r| r.id.starts_with(RULE_PREFIX)) {
        r.id = format!("own.{}", r.id);
    }
    assert_eq!(m.with_country_rules(pack).unwrap().rules.len(), full);
}

#[test]
fn the_check_names_the_element_that_breaks_a_rule() {
    let mut m = model();
    let level = m.add_level("L1", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let wall = WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let wall = m.add_wall(&wall).unwrap();
    let op = |along: f64, height: f64| OpeningSpec { along, width: 0.9, sill: 0.0, height, kind: "door".into() };
    let low = m.add_opening(wall, &op(1.0, 1.8)).unwrap();
    m.add_opening(wall, &op(4.0, 2.1)).unwrap();
    let mut rail = RailingSpec::new(level, RailingHost::Path(vec![(0.0, 2.0, 0.0), (3.0, 2.0, 0.0)]));
    rail.height = 0.8;
    let rail = m.add_railing(&rail).unwrap();
    let found = |m: &Model| -> Vec<(String, i64, bool)> {
        let pack = m.with_country_rules(generic()).unwrap();
        let rep = run_pack(m, &pack, &CheckScope::All, &PackCtx::default()).unwrap();
        let mine = rep.findings.into_iter().filter(|f| f.rule_id.starts_with(RULE_PREFIX));
        mine.map(|f| (f.rule_id.clone(), f.elements[0].1, f.hard)).collect()
    };
    assert!(found(&m).is_empty());
    m.set_project_country("no").unwrap();
    let mut got = found(&m);
    got.sort();
    let want = vec![
        ("country.no.door.height_min".to_string(), low, true),
        ("country.no.guard.height_min".to_string(), rail, true),
    ];
    assert_eq!(got, want);
    // the project's own number stands instead
    m.set_country_value("guard.height_min", Some(Val::Num(0.75))).unwrap();
    assert_eq!(found(&m), want[..1]);
    m.set_country_value("door.height_min", Some(Val::Num(2.2))).unwrap();
    assert_eq!(found(&m).len(), 2, "both doors are lower than the project's own 2.2 m");
    m.set_project_country("").unwrap();
    assert!(found(&m).is_empty());
}

#[test]
fn an_empty_model_breaks_no_rule() {
    let mut m = model();
    for c in countries() {
        m.set_project_country(&c).unwrap();
        let pack = m.with_country_rules(generic()).unwrap();
        for t in ["house", "apartment", "office", "school"] {
            let ctx = PackCtx { typology: Some(t.into()), ..PackCtx::default() };
            let rep = run_pack(&m, &pack, &CheckScope::All, &ctx).unwrap();
            assert!(rep.findings.iter().all(|f| !f.rule_id.starts_with(RULE_PREFIX)), "{c} {t}");
        }
    }
}

#[test]
fn values_of_paid_standards_are_named_and_not_shipped() {
    for t in Topic::ALL {
        for f in t.fields() {
            assert_eq!(document(f.key).is_some(), t == Topic::Standards, "{}", f.key);
        }
    }
    let mut m = model();
    for c in countries() {
        m.set_project_country(&c).unwrap();
        for f in Topic::Standards.fields() {
            assert!(m.country_field(f.key).unwrap().values.is_empty(), "{c} {}", f.key);
        }
    }
}

#[test]
fn a_table_column_must_rise_and_stay_in_range() {
    let f = field("cable.group.air").unwrap();
    // example numbers, not those of the standard
    assert!(fits(f, &Val::from_pairs(&[(2.0, 0.9), (4.0, 0.75)])));
    let bad: [&[(f64, f64)]; 5] =
        [&[], &[(4.0, 0.7), (2.0, 0.9)], &[(2.0, 0.9), (2.0, 0.8)], &[(2.0, 9.0)], &[(2.0, f64::NAN)]];
    for rows in bad {
        assert!(!fits(f, &Val::from_pairs(rows)), "{rows:?}");
    }
    assert!(!fits(f, &Val::List(vec!["two".into()])) && !fits(f, &Val::Num(0.9)));
    let mut m = model();
    assert!(m.set_country_value(f.key, Some(Val::Num(0.9))).is_err());
    let v = Val::from_pairs(&[(2.0, 0.9), (4.5, 0.75)]);
    m.set_country_value(f.key, Some(v.clone())).unwrap();
    assert_eq!(m.own_country_values().unwrap().get(f.key), Some(&v));
    assert_eq!(v.pairs().unwrap(), [(2.0, 0.9), (4.5, 0.75)]);
}

#[test]
fn an_office_file_fills_another_project_in_one_undo_step() {
    let mut a = model();
    a.set_country_value("cable.iz.cu.2.c", Some(Val::from_pairs(&[(2.5, 21.0), (4.0, 33.5)]))).unwrap();
    a.set_country_value("water.speed_max", Some(Val::Num(1.35))).unwrap();
    let own = a.own_country_values().unwrap();
    let file: BTreeMap<String, J> = own.iter().map(|(k, v)| (k.to_string(), v.json())).collect();
    let mut b = model();
    b.set_country_value("drain.slope_min", Some(Val::Num(1.7))).unwrap();
    let before = b.own_country_values().unwrap();
    assert_eq!(b.set_country_values(&file).unwrap(), 2);
    let after = b.own_country_values().unwrap();
    assert_eq!(after.len(), 3, "a value the file does not name stays");
    assert!(own.iter().all(|(k, v)| after.get(k) == Some(v)));
    assert_eq!(b.set_country_values(&file).unwrap(), 0, "nothing new, no step");
    b.undo().unwrap();
    assert_eq!(b.own_country_values().unwrap(), before);
    // one bad entry refuses the whole file
    for (key, v) in [("no.such.key", J::from(1.0)), ("acoustic.rw_party", J::from(900.0))] {
        let mut bad = file.clone();
        bad.insert(key.into(), v);
        assert!(b.set_country_values(&bad).is_err(), "{key}");
        assert_eq!(b.own_country_values().unwrap(), before);
    }
}
