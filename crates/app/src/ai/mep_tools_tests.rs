// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::{kind_of, schedule_table};
use ddc_model::{CircuitIssue, CircuitKind, CircuitReport, PanelSchedule, SystemKind};
use ddc_ui::{Catalog, Lang};

fn sched() -> PanelSchedule {
    let row = |number: u32, kind, load: f64, issues| CircuitReport {
        id: number as i64,
        number,
        name: format!("P1.{number}"),
        kind,
        poles: 1,
        breaker: 16.0,
        cable: 2.5,
        devices: 4,
        load,
        current: load / 230.0,
        length: 21.5,
        drop: 1.25,
        issues,
        rules: vec![],
        cos_phi: 0.9,
        load_type: "office".into(),
        conductor: ddc_model::Conductor::Cu,
        x0_estimated: number == 1,
        rcd: String::new(),
        cable_type: String::new(),
        laying: "conduit_wall".into(),
        ambient_c: 30.0,
        routed: vec![],
        grouped: 1,
    };
    let over = vec![
        CircuitIssue::Overload {
            current: 18.2,
            breaker: 16.0,
        },
        CircuitIssue::Drop {
            pct: 4.6,
            max: 4.0,
            comp: 9,
        },
    ];
    PanelSchedule {
        panel: 3,
        rows: vec![
            row(1, CircuitKind::Power, 800.0, vec![]),
            row(2, CircuitKind::Lighting, 4200.0, over),
        ],
        load: 5000.0,
        current: 5000.0 / 230.0,
        phases: [5000.0 / 230.0, 0.0, 0.0],
    }
}

#[test]
fn route_replies_name_the_country_and_say_when_it_is_the_base() {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let kinds = [SystemKind::Sanitary, SystemKind::HotWater];
    let j = super::rules_json(&m, &kinds);
    assert_eq!(j["country"], "eu");
    assert!(
        j["notice"].as_str().unwrap().contains("no country chosen"),
        "{j}"
    );
    assert!(j["rules"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["status"] == "advice"));
    m.set_mep_country("de").unwrap();
    let j = super::rules_json(&m, &kinds);
    assert_eq!(j["country"], "de");
    assert!(j["notice"].is_null());
    let status = |k: &str| {
        let all = j["rules"].as_array().unwrap();
        all.iter().find(|r| r["rule"] == k).unwrap()["status"].clone()
    };
    assert_eq!(status("pipe.insulation_warm"), "enforced");
    assert_eq!(status("drain.turn_max_deg"), "advice");
    let all = j["rules"].as_array().unwrap();
    let slope = all.iter().find(|r| r["rule"] == "drain.slope_min").unwrap();
    assert_eq!(slope["status"], "advice", "nothing is asked for: {slope}");
    assert!(
        slope["source"]
            .as_str()
            .unwrap()
            .contains("general recommendation"),
        "{slope}"
    );
    assert!(j.to_string().len() < 2000, "{} bytes", j.to_string().len());
}

#[test]
fn schedule_table_in_every_language_has_no_raw_keys() {
    let s = sched();
    for lang in Lang::ALL.iter().copied() {
        let (head, rows) = schedule_table(&Catalog::new(lang), &s);
        assert_eq!(head.len(), 15);
        assert_eq!(rows.len(), 3, "two circuits and the total");
        assert!(rows.iter().all(|r| r.len() == head.len()));
        let all: Vec<&String> = head.iter().chain(rows.iter().flatten()).collect();
        assert!(
            all.iter().all(|c| !c.contains("mep.") && !c.contains('{')),
            "{all:?}"
        );
        assert_eq!(rows[2][3], "8");
        assert_eq!(rows[2][4], "5000");
        assert!(rows[1][14].contains("18.2") && rows[1][14].contains("16.0"));
        assert_eq!(rows[1][10], "0.9");
        assert_eq!(rows[1][13], "1");
        assert!(rows[1][14].contains("comp:9"));
    }
    let (en, _) = schedule_table(&Catalog::new(Lang::En), &s);
    let (ru, rows) = schedule_table(&Catalog::new(Lang::Ru), &s);
    assert_eq!(en[7], "Cable, mm\u{b2}");
    assert_eq!(ru[2], "\u{422}\u{438}\u{43f}");
    assert_eq!(rows[2][0], "\u{418}\u{442}\u{43e}\u{433}\u{43e}");
    assert_ne!(
        rows[0][2], rows[1][2],
        "power and lighting read differently"
    );
}

#[test]
fn system_kinds_parse_and_unknown_is_refused() {
    assert_eq!(kind_of("waste").unwrap(), SystemKind::Sanitary);
    assert_eq!(kind_of("power").unwrap(), SystemKind::Power);
    assert!(kind_of("steam").is_err());
}

fn fitting(name: &str, port: &str, at: &str, dir: &str) -> String {
    format!(
        "family {name}\ncategory equipment\nhost floor\nparam PipeD length type 80mm\n\
         type \"DN80\" PipeD=80mm\ntype \"DN100\" PipeD=100mm\n\
         extrude Body rect(-100mm, -100mm, 100mm, 100mm) z(0, 400mm)\n\
         connector {port} pipe cold_water at({at}) dir({dir}) size(PipeD)\n"
    )
}

fn placed(
    m: &mut ddc_model::Model,
    lv: i64,
    family: &str,
    ty: &str,
    x: f64,
    y: f64,
    turn: f64,
) -> i64 {
    let f = m.family_id(family).unwrap().unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap();
    let mut s = ddc_model::CompSpec::at(lv, ct, x, y);
    s.rotation = turn;
    m.add_component(&s).unwrap()
}

#[test]
fn pump_discharge_mates_valve_inlet_at_equal_dn_and_refuses_another_with_a_size_hint() {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    m.load_family(&fitting("Pump", "Discharge", "100mm, 0, 300mm", "1, 0, 0"))
        .unwrap();
    m.load_family(&fitting("Valve", "Inlet", "-100mm, 0, 200mm", "-1, 0, 0"))
        .unwrap();
    let pump = placed(&mut m, lv, "Pump", "DN80", 2.0, 3.0, 0.5);
    let valve = placed(&mut m, lv, "Valve", "DN80", 7.0, -1.0, 1.2);
    let big = placed(&mut m, lv, "Valve", "DN100", 9.0, 9.0, 0.0);
    let port = |m: &ddc_model::Model, c: i64| m.component_ports(Some(c)).unwrap().remove(0);

    let e = m
        .mate_connectors((pump, "Discharge"), (big, "Inlet"))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("DN80") && e.contains("DN100") && e.contains("types with Inlet at DN80: DN80"),
        "{e}"
    );
    let e = m
        .mate_connectors((pump, "Discharge"), (valve, "Outlet"))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("no connector Outlet") && e.contains("Inlet"),
        "{e}"
    );
    assert!(m.joints().unwrap().is_empty(), "a refusal changes nothing");

    let (_, joint) = m
        .mate_connectors((pump, "Discharge"), (valve, "Inlet"))
        .unwrap();
    assert!(joint.is_some());
    let (a, b) = (port(&m, pump), port(&m, valve));
    let d = |p: (f64, f64, f64), q: (f64, f64, f64)| {
        ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) + (p.2 - q.2).powi(2)).sqrt()
    };
    assert!(d(a.at, b.at) < 1e-9, "{a:?} {b:?}");
    let dot = a.dir.0 * b.dir.0 + a.dir.1 * b.dir.1 + a.dir.2 * b.dir.2;
    assert!((dot + 1.0).abs() < 1e-9, "axes must be opposed: {dot}");
    assert_eq!(m.joints().unwrap().len(), 1);
}
