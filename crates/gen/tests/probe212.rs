// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe only, never merged: the escape figures of two plans.
use ddc_gen::project::{build_project, fire, nav, parse_spec, RoomKind};
use std::io::Write;

fn say(s: String) {
    let _ = writeln!(std::io::stderr(), "PROBE {s}");
}

#[test]
fn probe() {
    let school: serde_json::Value = serde_json::from_str(include_str!("data/school.json")).unwrap();
    let office = serde_json::json!({"typology": "office", "floors": 4, "design": {"massing": "l", "facade": "fins"}});
    for (name, v) in [("data_school", school), ("office_l", office)] {
        let s = parse_spec(&v).unwrap();
        let p = build_project(&s).unwrap();
        let limit = |id: &str| s.rules.get(id);
        say(format!("{name} limits travel {} dead_end {} stair_per_person {} spec_stair_width {}", limit("egress.max_travel"), limit("egress.dead_end"), limit("egress.stair_per_person"), s.stair_width));
        say(format!("{name} footprint {:?} head_issues {:?} exits_missing {:?}", p.footprint, p.fire.head_issues, fire::exits_missing(&s, &p)));
        for f in nav::check(&s, &p) {
            say(format!("{name} finding {} st{:?} hard {} {}", f.rule, f.storey, f.hard, f.msg));
        }
        for (k, (st, f)) in p.storeys.iter().zip(fire::measure(&s, &p)).enumerate() {
            let d = nav::exit_distances(st, k);
            let stair_rooms: Vec<usize> = st.rooms.iter().enumerate().filter(|(_, m)| m.kind == RoomKind::Stair).map(|(i, _)| i).collect();
            let at: Vec<String> = stair_rooms
                .iter()
                .map(|&i| {
                    let r = &st.layout.rooms[i].polygon;
                    let n = r.len() as f64;
                    format!("({:.0},{:.0})", r.iter().map(|q| q.0).sum::<f64>() / n, r.iter().map(|q| q.1).sum::<f64>() / n)
                })
                .collect();
            let cut = |d: &[Option<f64>], kinds: &[RoomKind]| d.iter().zip(kinds).filter(|(t, k)| t.is_none() && !matches!(k, RoomKind::Stair | RoomKind::Lift)).count();
            let kinds: Vec<RoomKind> = st.rooms.iter().map(|m| m.kind).collect();
            let far = |d: &[Option<f64>]| d.iter().flatten().fold(0.0_f64, |a, &b| a.max(b));
            // one stair lost: it stops being a way out
            let (mut worst_cut, mut worst_far) = (0, 0.0_f64);
            for &i in &stair_rooms {
                let mut one = st.clone();
                one.rooms[i].kind = RoomKind::Technical;
                let d = nav::exit_distances(&one, k);
                worst_cut = worst_cut.max(cut(&d, &kinds));
                worst_far = worst_far.max(far(&d));
            }
            say(format!(
                "{name} st{k} stairs {} at {at:?} people {} need_exits {} exits {} exit_width {:.2} stair_width {:?} need_width {:.2} longest {:.1} no_way {} dead_end {:.1} separation {:?} crowded {} | one stair lost: no_way {worst_cut} longest {worst_far:.1}",
                st.layout.stairs.len(), f.people, f.need, f.exits, f.exit_width, f.stair_width, f64::from(f.people) * limit("egress.stair_per_person"),
                far(&d), cut(&d, &kinds), f.dead_end, f.separation, f.crowded.len()
            ));
        }
    }
    panic!("probe: read the log");
}
