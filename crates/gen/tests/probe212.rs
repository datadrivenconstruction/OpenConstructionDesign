// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe only, never merged: ways out per wing of the large plans.
use ddc_gen::project::{build_project, nav, parse_spec, PStorey, RoomKind};
use serde_json::{json, Value as J};
use std::io::Write;

type P = (f64, f64);

fn say(s: String) {
    let _ = writeln!(std::io::stderr(), "PROBE {s}");
}

fn bb(poly: &[P]) -> [f64; 4] {
    poly.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)])
}

fn mid(poly: &[P]) -> P {
    let b = bb(poly);
    ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
}

fn box_s(poly: &[P]) -> String {
    let b = bb(poly);
    format!("[{:.1},{:.1} {:.1},{:.1}]", b[0], b[1], b[2], b[3])
}

fn centre(st: &PStorey, o: &ddc_gen::GOpening) -> P {
    let w = &st.layout.walls[o.wall];
    let t = (o.along + o.width / 2.0) / w.length();
    (w.a.0 + (w.b.0 - w.a.0) * t, w.a.1 + (w.b.1 - w.a.1) * t)
}

fn on(poly: &[P], q: P) -> bool {
    (0..poly.len()).any(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let l2 = (b.0 - a.0).powi(2) + (b.1 - a.1).powi(2);
        let t = (((q.0 - a.0) * (b.0 - a.0) + (q.1 - a.1) * (b.1 - a.1)) / l2.max(1e-12)).clamp(0.0, 1.0);
        (q.0 - a.0 - t * (b.0 - a.0)).hypot(q.1 - a.1 - t * (b.1 - a.1)) < 1e-4
    })
}

/// Doors on room `r`: place and the rooms beyond.
fn doors_of(st: &PStorey, r: usize) -> String {
    let l = &st.layout;
    l.openings
        .iter()
        .filter(|o| o.door)
        .map(|o| (centre(st, o), o))
        .filter(|(c, _)| on(&l.rooms[r].polygon, *c))
        .map(|(c, o)| {
            let to: Vec<String> = (0..l.rooms.len())
                .filter(|&q| q != r && on(&l.rooms[q].polygon, c))
                .map(|q| format!("{:?}:{}", st.rooms[q].kind, st.rooms[q].number))
                .collect();
            format!("({:.1},{:.1})w{:.1}{}{to:?}", c.0, c.1, o.width, if l.walls[o.wall].role == ddc_gen::WallRole::Exterior { "ext" } else { "" })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn probe() {
    let data = |s: &str| -> J { serde_json::from_str(s).unwrap() };
    let l = |t: &str, floors: u32, m: &str| json!({"typology": t, "floors": floors, "design": {"massing": m}});
    let cases: Vec<(&str, J)> = vec![
        ("office_l", json!({"typology": "office", "floors": 4, "design": {"massing": "l", "facade": "fins"}})),
        ("data_school", data(include_str!("data/school.json"))),
        ("data_office", data(include_str!("data/office.json"))),
        ("data_hotel", data(include_str!("data/hotel.json"))),
        ("data_mixed", data(include_str!("data/mixed_use.json"))),
        ("data_block", data(include_str!("data/apartment_block.json"))),
        ("office_9", json!({"typology": "office", "floors": 9, "lift": true})),
        ("office_court", json!({"typology": "office", "floors": 3, "design": {"massing": "courtyard"}})),
        ("office_u", l("office", 4, "u")),
        ("school_l", l("school", 3, "l")),
        ("school_u", l("school", 3, "u")),
        ("hotel_l", l("hotel", 5, "l")),
    ];
    for (name, v) in cases {
        let s = match parse_spec(&v) {
            Ok(s) => s,
            Err(e) => {
                say(format!("{name} ERR {e}"));
                continue;
            }
        };
        let p = match build_project(&s) {
            Ok(p) => p,
            Err(e) => {
                say(format!("{name} ERR {e}"));
                continue;
            }
        };
        say(format!("== {name} copies {} footprint {:?} limits travel {} dead {}", p.copies, p.footprint, s.rules.get("egress.max_travel"), s.rules.get("egress.dead_end")));
        for r in std::iter::once(&p.roof).chain(&p.extra_roofs) {
            say(format!("{name} wing {}", box_s(&r.ring)));
        }
        for f in nav::check(&s, &p) {
            if f.rule.starts_with("egress") {
                say(format!("{name} finding {} st{:?} {}", f.rule, f.storey, f.msg));
            }
        }
        for (k, st) in p.storeys.iter().enumerate() {
            let d = nav::exit_distances(st, k);
            let stairs: Vec<usize> = (0..st.rooms.len()).filter(|&i| st.rooms[i].kind == RoomKind::Stair).collect();
            // stairs closer than 10 m are one way out
            let mut groups: Vec<Vec<usize>> = vec![];
            for &i in &stairs {
                let c = mid(&st.layout.rooms[i].polygon);
                let near = |g: &Vec<usize>| {
                    g.iter().any(|&j| {
                        let o = mid(&st.layout.rooms[j].polygon);
                        (c.0 - o.0).hypot(c.1 - o.1) < 10.0
                    })
                };
                match groups.iter().position(near) {
                    Some(g) => groups[g].push(i),
                    None => groups.push(vec![i]),
                }
            }
            let at: Vec<String> = groups
                .iter()
                .map(|g| g.iter().map(|&i| box_s(&st.layout.rooms[i].polygon)).collect::<Vec<_>>().join("+"))
                .collect();
            let far = d.iter().flatten().fold(0.0_f64, |a, &b| a.max(b));
            let dead: Vec<usize> = (0..d.len()).filter(|&r| d[r].is_none() && !matches!(st.rooms[r].kind, RoomKind::Stair | RoomKind::Lift)).collect();
            say(format!("{name} st{k} longest {far:.1} no_way {} groups {} {at:?}", dead.len(), groups.len()));
            if k > 0 {
                for g in &groups {
                    let mut one = st.clone();
                    for &i in g {
                        one.rooms[i].kind = RoomKind::Technical;
                    }
                    let x = nav::exit_distances(&one, k);
                    let cut = (0..x.len()).filter(|&r| x[r].is_none() && d[r].is_some() && !g.contains(&r)).count();
                    let far = x.iter().flatten().fold(0.0_f64, |a, &b| a.max(b));
                    say(format!("{name} st{k} without group at {} : newly cut {cut} longest {far:.1}", box_s(&st.layout.rooms[g[0]].polygon)));
                }
            }
            if k <= 1 {
                for &r in &dead {
                    let m = &st.rooms[r];
                    say(format!("{name} st{k} NOWAY {:?}:{} owner {:?} {} doors {}", m.kind, m.number, m.owner, box_s(&st.layout.rooms[r].polygon), doors_of(st, r)));
                }
                if name == "office_l" || name == "data_school" {
                    for (r, m) in st.rooms.iter().enumerate() {
                        if matches!(m.kind, RoomKind::Corridor | RoomKind::Lobby | RoomKind::Stair) {
                            say(format!("{name} st{k} CIRC {:?}:{} {} doors {}", m.kind, m.number, box_s(&st.layout.rooms[r].polygon), doors_of(st, r)));
                        }
                    }
                }
            }
        }
    }
    panic!("probe: read the log");
}
