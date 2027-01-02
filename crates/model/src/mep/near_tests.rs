// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors

use ddc_geom::mep::{Domain, Section, Shape, SystemKind};

use crate::{LayerSpec, Model, RunSpec, WallSpec};

#[test]
fn only_what_the_run_can_meet_is_counted_against_the_limit() {
    let mut m = Model::open(":memory:").unwrap();
    let low = m.add_level("L0", 0.0).unwrap();
    let high = m.add_level("L1", 30.0).unwrap();
    let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let wall_type = m.add_wall_type("W", &[layer]).unwrap();
    let wall = |level, x| WallSpec {
        a: (x, -2.0),
        b: (x, 2.0),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    };
    m.add_wall(&wall(low, 1.5)).unwrap();
    for i in 0..20 {
        m.add_wall(&wall(high, f64::from(i))).unwrap();
        m.add_wall(&wall(low, 50.0 + f64::from(i))).unwrap();
    }
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let section = Section { domain: Domain::Duct, shape: Shape::Round { d: 0.3 }, wall: 0.001, insulation: 0.0, lining: 0.0 };
    let spec = RunSpec::new(sa, low, section, vec![(0.0, 0.0, 2.0), (3.0, 0.0, 2.0)]);
    let run = m.add_mep_run(&spec).unwrap();
    assert_eq!(m.mep_run_clashes(run, 1e-4, 2).unwrap(), Some(1), "one run and one wall near it");
    assert_eq!(m.mep_run_clashes(run, 1e-4, 1).unwrap(), None);
}
