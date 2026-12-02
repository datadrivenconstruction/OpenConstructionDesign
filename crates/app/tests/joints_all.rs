// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! И16: `joints = auto` is true for every kind at detail 2 or more; a truss hall lands with plate
//! and bolt solids, the joint report is saved on the frame, and the nodes left out are listed.

use ddc_gen::{registry, GenOut};
use ddc_model::Model;
use serde_json::json;
use std::time::Instant;

fn metric(m: &[(&'static str, f64)], k: &str) -> usize {
    m.iter().find(|x| x.0 == k).unwrap_or_else(|| panic!("no metric {k}")).1 as usize
}

fn prop(m: &Model, id: i64, k: &str) -> String {
    let v = m.props("col", id).unwrap().into_iter().find(|p| p.0 == k).unwrap_or_else(|| panic!("no prop {k}")).1;
    format!("{v:?}")
}

fn int(n: usize) -> String {
    format!("Integer({n})")
}

#[test]
fn truss_hall_detail_3_lands_with_plates_bolts_and_its_report() {
    let g = registry().iter().find(|g| g.id() == "steel_frame").unwrap();
    let run = |p: serde_json::Value| g.build(&p, 1).unwrap();
    // auto follows the detail for any kind; the explicit choices still win
    for (kind, detail, joints, want) in [
        ("truss_hall", 3, "auto", true),
        ("portal_frame", 2, "auto", true),
        ("braced_frame", 1, "auto", false),
        ("truss_hall", 3, "none", false),
        ("truss_hall", 1, "all", true),
    ] {
        let GenOut::Steel { joints: j, .. } = run(json!({"kind": kind, "detail": detail, "joints": joints})) else { panic!() };
        assert_eq!(j, want, "{kind} detail {detail} joints {joints}");
    }
    let t0 = Instant::now();
    let GenOut::Steel { frame, metrics, joints, .. } = run(json!({"kind": "truss_hall", "detail": 3})) else { panic!() };
    assert!(joints);
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let ids = m.add_steel_frame(lv, &frame).unwrap();
    let (conns, skips) = m.connect_steel_frame_report(&ids).unwrap();
    let rep = ddc_geom::steel::lattice::joint_report(&frame);
    m.record_joint_report(&ids, &rep, conns.len(), &skips).unwrap();
    let secs = t0.elapsed().as_secs_f64();
    let count = |class: &str| -> i64 {
        m.sql()
            .query_row(
                "SELECT count(*) FROM solid s JOIN steel_conn_part p ON p.solid=s.id WHERE s.ifc_class=?1",
                [class],
                |r| r.get(0),
            )
            .unwrap()
    };
    let (plates, bolts) = (count("IfcPlate"), count("IfcMechanicalFastener"));
    eprintln!("truss_hall d3: {} conns, {plates} plates, {bolts} bolts, {} skipped, metrics joints {} rivets {}, {secs:.2} s",
        conns.len(), skips.len(), metric(&metrics, "joints"), metric(&metrics, "rivets"));
    assert!(plates > 0 && bolts > 0, "plates {plates}, bolts {bolts}");
    // the saved report is the metrics' numbers, and the model's own counts beside them
    let anchor = ids.columns.first().copied().expect("a column");
    assert_eq!(prop(&m, anchor, "steel_frame.joints"), int(metric(&metrics, "joints")));
    assert_eq!(prop(&m, anchor, "steel_frame.rivets"), int(metric(&metrics, "rivets")));
    assert_eq!(prop(&m, anchor, "steel_frame.connections"), int(conns.len()));
    assert_eq!(prop(&m, anchor, "steel_frame.skipped_nodes"), int(skips.len()));
    let list = prop(&m, anchor, "steel_frame.skipped");
    // `prop` is the Debug text of the value: a line break reads as the two characters \n
    assert_eq!(list.matches("\\n").count() + usize::from(!skips.is_empty()), skips.len(), "{list}");
    assert!(skips.iter().all(|s| !s.reason.is_empty() && s.at.iter().all(|c| c.is_finite())));
    // bounded: nothing like the 500k bolts of the first tower
    assert!(bolts <= 20 * metric(&metrics, "rivets") as i64 + 1000, "bolts {bolts}");
}
