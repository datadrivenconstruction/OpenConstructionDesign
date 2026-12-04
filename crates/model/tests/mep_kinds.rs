// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! System kinds beyond water and air, pipe size series by country, the old gas systems.

use ddc_geom::mep::{PipeMaterial, PipeSeries};
use ddc_model::{Model, RunSpec, SystemKind};

#[test]
fn the_new_kinds_are_stored_and_read_back_by_name() {
    let mut m = Model::open(":memory:").unwrap();
    for (name, k) in [
        ("G-1", SystemKind::Gas),
        ("R-1", SystemKind::Refrigerant),
        ("V-1", SystemKind::SanitaryVent),
        ("C-1", SystemKind::Condensate),
        ("F-1", SystemKind::Flue),
    ] {
        m.add_mep_system(name, k).unwrap();
    }
    let got: Vec<SystemKind> = m.mep_systems().unwrap().iter().map(|s| s.kind).collect();
    assert_eq!(
        got,
        [SystemKind::Gas, SystemKind::Refrigerant, SystemKind::SanitaryVent, SystemKind::Condensate, SystemKind::Flue]
    );
}

#[test]
fn a_us_project_names_pipes_by_the_inch_and_a_eu_one_by_dn() {
    let mut m = Model::open(":memory:").unwrap();
    assert_eq!(m.pipe_series().unwrap(), PipeSeries::Metric);
    m.set_mep_country("us").unwrap();
    assert_eq!(m.pipe_series().unwrap(), PipeSeries::Inch);
    m.set_mep_country("de").unwrap();
    assert_eq!(m.pipe_series().unwrap(), PipeSeries::Metric);
}

#[test]
fn an_inch_run_takes_the_inch_wall_not_the_metric_one() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let s = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pts = vec![(0.0, 0.0, 1.0), (3.0, 0.0, 1.0)];
    let metric = RunSpec::pipe(s, l, PipeMaterial::Copper, 15, pts.clone()).unwrap();
    let inch = RunSpec::pipe_in(PipeSeries::Inch, s, l, PipeMaterial::Copper, 15, pts).unwrap();
    assert_ne!(format!("{:?}", metric.section), format!("{:?}", inch.section));
}

#[test]
fn a_file_with_a_gas_coloured_water_system_gets_the_gas_kind_once() {
    let p = std::env::temp_dir().join(format!("ddc_gas_kind_{}.ddc", std::process::id()));
    let p = p.to_str().unwrap().to_string();
    let _ = std::fs::remove_file(&p);
    {
        let mut m = Model::open(&p).unwrap();
        m.add_mep_system("Gas line", SystemKind::Heating).unwrap();
        m.add_mep_system("Radiators", SystemKind::Heating).unwrap();
        let id = m.mep_systems().unwrap()[0].id;
        let rgb: i64 = 0xF5 << 16 | 0xE6 << 8 | 0x4B;
        m.sql().execute("UPDATE mep_system SET color=?1 WHERE id=?2", [rgb, id]).unwrap();
        m.sql().execute_batch("UPDATE meta SET value=1 WHERE key='schema_version';").unwrap();
    }
    let m = Model::open(&p).unwrap();
    let k: Vec<(String, SystemKind)> = m.mep_systems().unwrap().into_iter().map(|s| (s.name, s.kind)).collect();
    drop(m);
    for s in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{p}{s}"));
    }
    assert_eq!(k, [("Gas line".to_string(), SystemKind::Gas), ("Radiators".to_string(), SystemKind::Heating)]);
}
