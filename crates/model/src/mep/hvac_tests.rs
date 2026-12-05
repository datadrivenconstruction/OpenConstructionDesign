// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Air systems: terminal flows, equal-friction sizing, plenum routing, critical path.
use super::*;
use crate::{CompSpec, LayerSpec, SlabSpec};

/// One storey 12 x 8 m, slab above at 3.6 (underside 3.4), an air handling unit on the floor
/// and four 300x300 diffusers in the ceiling at 2.7, each set to 200 m3/h.
fn office() -> (Model, i64, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.6).unwrap();
    let st = m
        .add_slab_type(
            "S200",
            &[LayerSpec {
                material: "Concrete".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    m.add_slab(&SlabSpec {
        level: l2,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)],
        holes: vec![],
    })
    .unwrap();
    let put = |m: &mut Model, family: &str, ty: &str, at: (f64, f64, f64)| {
        let mut place = CompSpec::at(l1, 0, at.0, at.1);
        place.at.2 = at.2;
        m.mep_place(&DeviceSpec {
            family: family.into(),
            ty: ty.into(),
            place,
            system: None,
            flow: None,
        })
        .unwrap()
        .comp
    };
    let ahu = put(&mut m, "Air Handling Unit", "2000x1000", (1.5, 4.0, 0.0));
    let mut d = vec![];
    for (x, y) in [(5.0, 2.0), (5.0, 6.0), (9.0, 2.0), (9.0, 6.0)] {
        let c = put(&mut m, "Supply Diffuser", "300x300", (x, y, 2.7));
        m.mep_set_port_flow(c, "Air", Some(200.0)).unwrap();
        d.push(c);
    }
    (m, l1, ahu, d)
}

fn req(l: i64, ahu: i64, d: &[i64]) -> NetReq {
    let mut r = NetReq::new(
        "SA",
        SystemKind::SupplyAir,
        l,
        RouteFrom::Port {
            comp: ahu,
            connector: "Supply".into(),
        },
    );
    r.to = d.iter().map(|c| (*c, "Air".to_string())).collect();
    r.friction = Some(1.0);
    r.plenum = Some((2.7, 3.4));
    r
}

fn round_d(s: &Section) -> f64 {
    match s.shape {
        Shape::Round { d } => d,
        _ => panic!("round expected"),
    }
}

#[test]
fn four_terminals_size_the_main_for_their_sum() {
    let (m, l, ahu, d) = office();
    assert!((m.mep_port_flow(d[0], "Air").unwrap() - 200.0).abs() < 1e-9);
    let p = m.mep_plan_net(&req(l, ahu, &d)).unwrap();
    assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
    assert_eq!(p.metrics.clashes, 0);
    let ds: Vec<f64> = p.build.runs.iter().map(|(_, r)| round_d(&r.section)).collect();
    // 800 m3/h at 1 Pa/m: D250 gives 1.065 Pa/m, so D315 (0.341); one terminal: D160 (0.752)
    let max = ds.iter().cloned().fold(0.0, f64::max);
    assert!((max - 0.315).abs() < 1e-9, "{ds:?}");
    let min = ds.iter().cloned().fold(1.0, f64::min);
    assert!((min - 0.16).abs() < 1e-9, "{ds:?}");
    let pa = p.metrics.critical_pa.expect("critical path");
    assert!(pa > 0.0 && pa < 100.0, "{pa}");
    assert!(d.contains(&p.metrics.critical_to.clone().unwrap().0));

    let mut m = m;
    m.mep_build(&p.build).unwrap();
    let sa = m.mep_systems().unwrap()[0].id;
    let c = m.mep_check(sa).unwrap();
    assert!((c.total - 800.0).abs() < 1e-6, "{}", c.total);
}

/// A D315 main under the slab serves D160 diffusers: each port's own run leaves it straight up
/// at the neck size of the family type and reduces from the bigger run at the fitting it joins.
#[test]
fn terminal_branches_take_the_neck_size_and_reduce_at_the_main() {
    use ddc_geom::math::v3;
    use ddc_geom::mep::FittingKind;
    let (mut m, l, ahu, d) = office();
    let p = m.mep_plan_net(&req(l, ahu, &d)).unwrap();
    assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
    m.mep_build(&p.build).unwrap();
    let sa = m.mep_systems().unwrap()[0].id;
    let runs: Vec<(i64, RunSpec)> = m
        .mep_runs(Some(sa))
        .unwrap()
        .into_iter()
        .map(|id| (id, read_run(m.sql(), id).unwrap()))
        .collect();
    let main = runs.iter().map(|(_, r)| round_d(&r.section)).fold(0.0, f64::max);
    assert!((main - 0.315).abs() < 1e-9, "{main}");
    let size = |id: i64| runs.iter().find(|x| x.0 == id).map_or(0.0, |x| round_d(&x.1.section));
    let net = m.mep_network(Some(sa)).unwrap();
    for c in &d {
        let ports = m.component_ports(Some(*c)).unwrap();
        let port = ports.into_iter().find(|p| p.name == "Air").unwrap();
        let at = v3(port.at.0, port.at.1, port.at.2);
        let (id, run) = runs
            .iter()
            .find(|(_, r)| {
                let q = r.pts();
                (q[0] - at).len() < 1e-6 || (q[q.len() - 1] - at).len() < 1e-6
            })
            .expect("a run at the port");
        assert!((round_d(&run.section) - port.size).abs() < 1e-9, "{:?}", run.section);
        let q = run.pts();
        let (a, b) = if (q[0] - at).len() < 1e-6 {
            (q[0], q[1])
        } else {
            (q[q.len() - 1], q[q.len() - 2])
        };
        assert!(b.z > a.z + 1e-6 && (b.x - a.x).abs() < 1e-6 && (b.y - a.y).abs() < 1e-6);
        let reduced = net.fittings.iter().any(|f| {
            matches!(f.kind, FittingKind::Tee | FittingKind::Cross | FittingKind::Transition)
                && f.runs.contains(id)
                && f.runs.iter().any(|r| size(*r) > port.size + 1e-9)
        });
        assert!(reduced, "no reduction from the main at the branch of {c}");
    }
}

#[test]
fn horizontal_runs_stay_in_the_plenum_with_insulation() {
    let (m, l, ahu, d) = office();
    let mut r = req(l, ahu, &d);
    r.insulation = 0.025;
    let p = m.mep_plan_net(&r).unwrap();
    assert!(p.metrics.failed.is_empty());
    let mut horizontal = 0;
    for (_, run) in &p.build.runs {
        assert!((run.section.insulation - 0.025).abs() < 1e-12);
        let half = round_d(&run.section) / 2.0 + 0.025;
        for w in run.pts().windows(2) {
            if (w[0].z - w[1].z).abs() < 1e-6 {
                horizontal += 1;
                assert!(w[0].z - half >= 2.7 - 1e-6, "below the ceiling: {}", w[0].z);
                assert!(w[0].z + half <= 3.4 + 1e-6, "into the slab: {}", w[0].z);
            }
        }
    }
    assert!(horizontal > 0);
}

#[test]
fn shallow_plenum_is_refused() {
    let (m, l, ahu, d) = office();
    let mut r = req(l, ahu, &d);
    // D315 trunk + 2 x 50 mm gap does not fit 200 mm
    r.plenum = Some((2.6, 2.8));
    let e = m.mep_plan_net(&r).unwrap_err().to_string();
    assert!(e.contains("mep.err.plenum_low"), "{e}");
    // the void and the need travel with the key, so the text can name them
    let nums: Vec<&str> = e.rsplit("mep.err.plenum_low").next().unwrap().split_whitespace().collect();
    assert_eq!(nums.len(), 2, "{e}");
    assert!(nums.iter().all(|n| n.parse::<f64>().is_ok()), "{e}");
}

#[test]
fn velocity_sizing_stays_when_no_friction_is_given() {
    let (m, l, ahu, d) = office();
    let mut r = req(l, ahu, &d);
    r.friction = None;
    r.plenum = None;
    let p = m.mep_plan_net(&r).unwrap();
    // 800 m3/h at 5 m/s needs 0.0444 m2: D250 (0.0491)
    let max = p
        .build
        .runs
        .iter()
        .map(|(_, r)| round_d(&r.section))
        .fold(0.0, f64::max);
    assert!((max - 0.25).abs() < 1e-9, "{max}");
}

#[test]
fn library_has_air_equipment_with_flows() {
    let (mut m, l, _, _) = office();
    let mut place = CompSpec::at(l, 0, 3.0, 3.0);
    place.at.2 = 2.9;
    let vav = m
        .mep_place(&DeviceSpec {
            family: "VAV Box".into(),
            ty: "250".into(),
            place: place.clone(),
            system: None,
            flow: None,
        })
        .unwrap()
        .comp;
    assert!((m.mep_port_flow(vav, "Inlet").unwrap() - 600.0).abs() < 1e-9);
    place.at = (7.0, 3.0, 2.8);
    let fcu = m
        .mep_place(&DeviceSpec {
            family: "Fan Coil Unit".into(),
            ty: "FC-04".into(),
            place,
            system: None,
            flow: None,
        })
        .unwrap()
        .comp;
    assert!((m.mep_port_flow(fcu, "Supply").unwrap() - 680.0).abs() < 1e-9);
    assert!((m.mep_port_flow(fcu, "Return").unwrap() - 680.0).abs() < 1e-9);
}

#[test]
fn a_planned_duct_goes_round_equipment_in_its_way() {
    let (mut m, l, ahu, d) = office();
    let free = m.mep_plan_net(&req(l, ahu, &d)).unwrap();
    assert!(free.metrics.failed.is_empty());
    // a unit hung in the plenum on the longest level leg
    let (a, b) = free
        .build
        .runs
        .iter()
        .flat_map(|(_, r)| r.pts().windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>())
        .filter(|(a, b)| (a.z - b.z).abs() < 1e-6)
        .max_by(|x, y| (x.1 - x.0).len().total_cmp(&(y.1 - y.0).len()))
        .unwrap();
    let mid = (a + b) * 0.5;
    let mut place = CompSpec::at(l, 0, mid.x, mid.y);
    place.at.2 = mid.z - 0.1;
    m.mep_place(&DeviceSpec {
        family: "Fan Coil Unit".into(),
        ty: "FC-04".into(),
        place,
        system: None,
        flow: None,
    })
    .unwrap();
    let bodies = m.route_bodies().unwrap();
    let last = &bodies[bodies.len() - 1].1;
    assert!(last.hit(a, b, 0.05), "the unit stands in the way");
    let round = m.mep_plan_net(&req(l, ahu, &d)).unwrap();
    assert!(round.metrics.failed.is_empty(), "{:?}", round.metrics.failed);
    let hits = round
        .build
        .runs
        .iter()
        .flat_map(|(_, r)| r.pts().windows(2).map(|w| last.hit(w[0], w[1], 0.05)).collect::<Vec<_>>())
        .filter(|h| *h)
        .count();
    assert!(hits == 0 || round.metrics.clashes > 0, "a hit is never silent: {hits}");
}

/// The office with two diffusers on the network "SA"; the other two are free.
fn half_office() -> (Model, i64, i64, Vec<i64>) {
    let (mut m, l, ahu, d) = office();
    let p = m.mep_plan_net(&req(l, ahu, &d[..2])).unwrap();
    assert!(p.metrics.failed.is_empty(), "{:?}", p.metrics.failed);
    m.mep_build(&p.build).unwrap();
    let sa = m.mep_systems().unwrap()[0].id;
    let run = m.mep_runs(Some(sa)).unwrap()[0];
    (m, l, run, d[2..].to_vec())
}

#[test]
fn a_route_from_a_run_of_another_system_is_refused_with_both_names() {
    let (m, l, run, free) = half_office();
    let mut r = req(l, 0, &free);
    r.from = RouteFrom::Run(run);
    r.name = "SB".into();
    let e = m.mep_plan_net(&r).unwrap_err().to_string();
    assert!(e.contains("\"SA\"") && e.contains("\"SB\""), "{e}");
    // from every run of the network: all targets in the run's own system, or a refusal in words
    r.name = "SA".into();
    let sa = m.mep_systems().unwrap()[0].id;
    let (mut all, mut bad) = (vec![], 0);
    for run in m.mep_runs(Some(sa)).unwrap() {
        r.from = RouteFrom::Run(run);
        let spec = m.mep_run(run).unwrap();
        let len = ddc_geom::mep::route3d::poly_len(&spec.pts());
        let (ok, what) = match m.mep_plan_net(&r) {
            Err(e) => {
                let e = e.to_string();
                (e.contains(' ') && !e.contains("mep.err."), format!("refused: {e}"))
            }
            Ok(p) => {
                let b = &p.build;
                let ok = b.systems.is_empty() && !b.runs.is_empty() && p.metrics.failed.is_empty();
                let text = format!(
                    "systems {:?}, {} runs, not reached {:?}, clashes {}",
                    b.systems, b.runs.len(), p.metrics.failed, p.metrics.clashes
                );
                (ok, text)
            }
        };
        bad += usize::from(!ok);
        all.push(format!("run {run}, {len:.3} m, {:?}, {:?}: {what}", spec.section, spec.pts()));
    }
    assert!(all.iter().any(|l| l.contains("too short for a branch")), "{all:?}");
    assert!(!all.is_empty() && bad == 0, "{bad} of {} runs:
{}", all.len(), all.join("
"));
}
