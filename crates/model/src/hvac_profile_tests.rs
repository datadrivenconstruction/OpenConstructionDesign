// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::checks::NormLocale;

fn model() -> Model {
    Model::open(":memory:").unwrap()
}

fn num(m: &Model, key: &str) -> Option<f64> {
    m.hvac_value(key).unwrap().map(|v| v.value)
}

#[test]
fn every_shipped_number_names_its_source_licence_and_day() {
    for (id, p) in profiles() {
        assert_eq!(*id, p.id);
        assert!(p.parent == DEFAULT || profiles().contains_key(p.parent.as_str()), "{id}");
        for e in &p.values {
            let f = field(&e.key).unwrap_or_else(|| panic!("{id}: {}", e.key));
            assert_eq!(e.unit, f.unit, "{id} {}", e.key);
            assert!((f.min..=f.max).contains(&e.value), "{id} {}", e.key);
            assert!(e.to.is_none_or(|t| t > e.value && t <= f.max), "{id} {}", e.key);
            let s = &p.sources[&e.source];
            let sourced = s.url.as_deref().is_some_and(|u| u.starts_with("https://"));
            assert!(sourced && !s.licence.is_empty(), "{id} {}", e.source);
            assert!(!s.attribution.is_empty() && s.read_on.len() == 10, "{id} {}", e.source);
            assert!(e.from.as_deref().is_none_or(|d| d <= "2026-12-03"), "{id} {}", e.key);
        }
        for a in &p.ask {
            assert!(field(&a.key).is_some() && p.sources[&a.source].url.is_some(), "{id}");
            assert!(p.values.iter().all(|e| e.key != a.key), "{id} {}", a.key);
        }
    }
}

#[test]
fn only_named_licences_bring_numbers_into_the_program() {
    let ok = [
        "CC BY 4.0",
        "Open Government Licence v3.0",
        "Licence Ouverte / Open Licence 2.0 (LEGI data set)",
        "BOE legal notice, reuse licence of 27 Jun 2024",
        "Oireachtas (Open Data) PSI Licence, CC BY 4.0",
        "Public domain (US federal law)",
        "Reproduction of Federal Law Order, SI/97-5",
    ];
    for (id, p) in profiles() {
        for e in &p.values {
            let l = &p.sources[&e.source].licence;
            assert!(ok.contains(&l.as_str()), "{id} {} {l}", e.key);
        }
    }
    assert_eq!(weather().source.licence, "CC BY 4.0");
}

#[test]
fn lookup_goes_project_state_country_region_default() {
    let mut m = model();
    assert_eq!(m.hvac_country().unwrap(), DEFAULT);
    let d = m.hvac_value("vent.per_person").unwrap().unwrap();
    assert_eq!((d.value, d.layer, d.status), (25.0, Layer::Default, Status::NotVerified));

    m.set_hvac_country("es").unwrap();
    let v = m.hvac_value("vent.per_person").unwrap().unwrap();
    assert_eq!((v.value, v.layer, v.status), (45.0, Layer::Country, Status::Read));
    assert_eq!(v.valid_from.as_deref(), Some("2008-02-29"));
    let g = m.hvac_value("refrigerant.gwp_max").unwrap().unwrap();
    assert_eq!((g.value, g.layer, g.origin.as_str()), (750.0, Layer::Region, "eu"));

    m.set_hvac_country("us-wa").unwrap();
    let g = m.hvac_value("refrigerant.gwp_max").unwrap().unwrap();
    assert_eq!((g.value, g.layer, g.origin.as_str()), (700.0, Layer::Country, "us"));

    m.set_hvac_value("refrigerant.gwp_max", Some(675.0)).unwrap();
    let g = m.hvac_value("refrigerant.gwp_max").unwrap().unwrap();
    assert_eq!((g.value, g.layer, g.status), (675.0, Layer::Project, Status::User));
    // what the country says stays visible below the project's value
    assert_eq!(m.hvac_field("refrigerant.gwp_max").unwrap().values[1].value, 700.0);
}

#[test]
fn a_rule_that_may_not_be_shipped_leaves_the_field_empty_with_its_page() {
    for (c, key) in [
        ("pl", "hot_water.network"),
        ("no", "vent.per_person"),
        ("us-wa", "vent.per_area"),
        ("jp", "velocity.room"),
        ("de", "vent.per_person"),
        ("ae", "outdoor.cooling_temp"),
    ] {
        let f = shipped(c, field(key).unwrap());
        assert!(f.values.is_empty() && f.rule_not_shipped, "{c} {key}: {f:?}");
        assert!(!f.links.is_empty(), "{c} {key}");
    }
    let f = shipped("de", field("noise.room").unwrap());
    assert!(f.values.is_empty() && !f.rule_not_shipped);
}

#[test]
fn the_norm_pack_of_the_project_chooses_the_country() {
    let mut m = model();
    m.set_norm_locale(&NormLocale { pack: "uk".into(), ..Default::default() }).unwrap();
    assert_eq!(num(&m, "hot_water.store"), Some(60.0));
    let v = m.hvac_value("vent.per_person").unwrap().unwrap();
    assert_eq!((v.value, v.note.as_str()), (36.0, "higher_of_both"));
    // the pack's own number, where the country file has none
    let t = m.hvac_value("outdoor.heating_temp").unwrap().unwrap();
    assert_eq!((t.value, t.status, t.layer), (-4.0, Status::NotVerified, Layer::Country));
    // a pack without a country file: its own licence decides, then the default
    m.set_norm_locale(&NormLocale { pack: "vn".into(), ..Default::default() }).unwrap();
    assert!(m.hvac_field("outdoor.heating_temp").is_ok());
}

#[test]
fn a_typed_value_wins_is_one_undo_step_and_survives_the_file() {
    let dir = std::env::temp_dir().join(format!("ddc_hvac_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.ddc").display().to_string();
    let _ = std::fs::remove_file(&path);
    {
        let mut m = Model::open(&path).unwrap();
        m.set_hvac_country("at").unwrap();
        assert_eq!(num(&m, "vent.per_person"), Some(35.0));
        assert!(m.set_hvac_value("vent.per_person", Some(42.0)).unwrap());
        assert!(!m.set_hvac_value("vent.per_person", Some(42.0)).unwrap());
        m.undo().unwrap();
        assert_eq!(num(&m, "vent.per_person"), Some(35.0));
        assert!(m.set_hvac_value("vent.per_person", Some(42.0)).unwrap());
        assert_eq!(num(&m, "vent.per_person"), Some(42.0));
    }
    let mut m = Model::open(&path).unwrap();
    assert_eq!((m.hvac_country().unwrap().as_str(), num(&m, "vent.per_person")), ("at", Some(42.0)));
    m.set_hvac_value("vent.per_person", None).unwrap();
    assert_eq!(num(&m, "vent.per_person"), Some(35.0));
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_values_are_refused_and_bad_rows_are_not_used() {
    let mut m = model();
    for v in [f64::NAN, f64::INFINITY, -1.0, 1.0e9] {
        assert!(m.set_hvac_value("vent.per_person", Some(v)).is_err(), "{v}");
    }
    assert!(m.set_hvac_value("no.such", Some(1.0)).is_err());
    assert!(m.set_hvac_country("eu").is_err() && m.set_hvac_country("xx").is_err());
    for (key, v, unit) in [
        ("vent.per_person", Value::Real(1.0e12), "m3/h"),
        ("vent.per_area", Value::Text("3".into()), "m3/(h.m2)"),
        ("hot_water.store", Value::Real(140.0), "degF"),
        ("country", Value::Text("zz".into()), ""),
    ] {
        m.sql()
            .execute(
                "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('hvac_profile',0,?1,?2,?3)",
                rusqlite::params![key, v, unit],
            )
            .unwrap();
    }
    assert_eq!(num(&m, "vent.per_person"), Some(25.0));
    assert_eq!(num(&m, "vent.per_area"), Some(1.0));
    assert_eq!(num(&m, "hot_water.store"), None);
    assert_eq!(m.hvac_country().unwrap(), DEFAULT);
}

#[test]
fn a_station_fills_both_outdoor_temperatures_with_its_attribution() {
    let mut m = model();
    m.set_hvac_country("de").unwrap();
    assert_eq!(stations("de").len(), 10);
    assert!(stations("es").is_empty());
    let before = num(&m, "outdoor.heating_temp");
    m.set_hvac_station("dwd.00433").unwrap();
    let v = m.hvac_value("outdoor.heating_temp").unwrap().unwrap();
    assert_eq!((v.value, v.status, v.origin.as_str()), (-9.9, Status::Computed, "Berlin-Tempelhof"));
    assert!(v.source.unwrap().attribution.contains("Deutscher Wetterdienst"));
    assert_eq!(num(&m, "outdoor.cooling_temp"), Some(31.2));
    m.undo().unwrap();
    assert_eq!(num(&m, "outdoor.heating_temp"), before);
    // typing over it is the user's value, not the station's any more
    m.set_hvac_station("dwd.00433").unwrap();
    m.set_hvac_value("outdoor.heating_temp", Some(-12.0)).unwrap();
    let v = m.hvac_value("outdoor.heating_temp").unwrap().unwrap();
    assert_eq!((v.value, v.status, v.source), (-12.0, Status::User, None));
}

#[test]
fn duct_sizes_are_the_rounded_r10_numbers() {
    for (k, mm) in ROUND_DUCTS_MM.iter().enumerate() {
        let exact = 63.0957 * 10f64.powf(k as f64 / 10.0);
        assert!((f64::from(*mm) / exact - 1.0).abs() < 0.02, "{mm} {exact}");
    }
}
