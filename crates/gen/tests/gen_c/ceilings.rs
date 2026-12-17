// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Suspended ceilings of office storeys with services: a ceiling in every room, the unrated
//! partitions stopped at it so the sprinkler branches in the void pass over them, and a sleeve
//! wherever a pipe still passes a wall below its top.

use ddc_gen::project::ceiling::wall_tops;
use ddc_gen::project::{build_project, parse_spec, FireRun, GProject, PStorey, RoomKind};
use ddc_gen::WallRole;
use serde_json::{json, Value as J};

fn built(v: J) -> GProject {
    let s = parse_spec(&v).unwrap_or_else(|e| panic!("{e}"));
    build_project(&s).unwrap_or_else(|e| panic!("{e}"))
}

/// The height the walls of a storey stand to when nothing stops them.
fn full(s: &PStorey) -> f64 {
    if s.layout.height > 0.0 {
        s.layout.height
    } else {
        s.height
    }
}

fn office(floors: u32, rules: J) -> GProject {
    built(json!({"typology": "office", "floors": floors, "sprinklers": true, "rules": rules}))
}

/// Where the pipe segment a-b crosses the straight wall axis c-d in plan, at the pipe's height.
fn cross(a: (f64, f64, f64), b: (f64, f64, f64), c: (f64, f64), d: (f64, f64)) -> Option<(f64, f64, f64)> {
    let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
    let den = r.0 * s.1 - r.1 * s.0;
    if den.abs() < 1e-12 {
        return None;
    }
    let q = (c.0 - a.0, c.1 - a.1);
    let (u, v) = ((q.0 * s.1 - q.1 * s.0) / den, (q.0 * r.1 - q.1 * r.0) / den);
    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then(|| (a.0 + r.0 * u, a.1 + r.1 * u, a.2 + (b.2 - a.2) * u))
}

/// Sprinkler pipe x unrated partition clashes: a pipe crossing a partition or corridor wall
/// within its height, outside a door's clear opening. `tops` gives each wall's top; `sleeved`
/// leaves out the crossings a sleeve of the project opens.
fn clashes(p: &GProject, tops: &[Vec<f64>], sleeved: bool) -> usize {
    clash_list(p, tops, sleeved).len()
}

/// The clashes [`clashes`] counts, each named: storey, wall, role, wall top and pipe height.
fn clash_list(p: &GProject, tops: &[Vec<f64>], sleeved: bool) -> Vec<String> {
    let mut n = vec![];
    for r in &p.fire.runs {
        let k = r.run.storey;
        let st = &p.storeys[k];
        let (w, h) = r.run.section.envelope().wh();
        let half = w.max(h) / 2.0;
        for seg in r.run.points.windows(2) {
            for (i, wl) in st.layout.walls.iter().enumerate() {
                if wl.fire.is_some() || wl.bulge != 0.0 || !matches!(wl.role, WallRole::Partition | WallRole::Corridor) {
                    continue;
                }
                let Some(at) = cross(seg[0], seg[1], wl.a, wl.b) else { continue };
                let z = at.2 - st.elevation;
                if z - half >= tops[k][i] || z + half <= 0.0 {
                    continue;
                }
                let s = wl.along((at.0, at.1));
                if st.layout.openings.iter().any(|o| o.wall == i && s >= o.along && s <= o.along + o.width && z + half <= o.sill + o.height) {
                    continue;
                }
                let open = p.fire.sleeves.iter().any(|v| {
                    v.storey == k && v.wall == i && s >= v.along - 1e-6 && s <= v.along + v.width + 1e-6 && z >= v.sill - 1e-6 && z <= v.sill + v.height + 1e-6
                });
                if !(sleeved && open) {
                    let lined = p.services.ceilings.iter().filter(|c| c.storey == k).count();
                    n.push(format!("storey {k} ({lined} ceilings) wall {i} {:?} top {:.2} pipe {:?} at {:.2}", wl.role, tops[k][i], r.kind, z));
                }
            }
        }
    }
    n
}

/// Every room of an office storey with sprinklers takes a ceiling at the ceiling face: under
/// the branches, over the heads' deflectors. The rule turns them off.
#[test]
fn office_storeys_with_services_get_a_ceiling_in_every_room() {
    let p = office(3, json!({}));
    assert!(!p.services.ceilings.is_empty(), "no ceilings");
    let mut checked = 0;
    for (k, st) in p.storeys.iter().enumerate() {
        if !p.fire.runs.iter().any(|r| r.run.storey == k && r.kind == FireRun::Branch) {
            continue;
        }
        let row = p.fire.runs.iter().filter(|r| r.run.storey == k && r.kind == FireRun::Branch).flat_map(|r| r.run.points.iter().map(|q| q.2)).fold(f64::MAX, f64::min) - st.elevation;
        for (i, r) in st.rooms.iter().enumerate() {
            if !matches!(r.kind, RoomKind::Office | RoomKind::Meeting | RoomKind::Corridor) {
                continue;
            }
            let c = p.services.ceilings.iter().find(|c| c.storey == k && c.room == i);
            let c = c.unwrap_or_else(|| panic!("storey {k} room {i} ({:?}) has no ceiling", r.kind));
            assert!(c.height > 0.0 && c.height + c.thickness < row, "storey {k} room {i}: ceiling {} + {} under the branches at {row}", c.height, c.thickness);
            assert_eq!(c.outer, st.layout.rooms[i].polygon, "storey {k} room {i}");
            checked += 1;
        }
        for f in st.layout.fixtures.iter().filter(|f| f.family == "Sprinkler Head") {
            let c = p.services.ceilings.iter().filter(|c| c.storey == k).map(|c| c.height).fold(f64::MAX, f64::min);
            assert!(f.z < c, "storey {k}: a head at {} above the ceiling at {c}", f.z);
        }
    }
    assert!(checked > 10, "{checked} rooms checked");
    let q = office(3, json!({"mep.ceiling.suspended": false}));
    assert!(q.services.ceilings.is_empty() && q.services.wall_tops.is_empty());
    let board = office(3, json!({"mep.ceiling.board": 0.03}));
    assert!(board.services.ceilings.iter().all(|c| (c.thickness - 0.03).abs() < 1e-9));
    assert!(board.services.wall_tops.iter().all(|t| board.services.ceilings.iter().any(|c| c.storey == t.storey && (c.height + 0.03 - t.top).abs() < 1e-9)));
}

/// Branches about 0.4 m under the slab crossed every full-height partition. The unrated
/// partitions now stop at the ceiling: the clashes of a generated office drop by more than 90 %,
/// rated walls keep their full height, and every crossing left takes a sleeve.
#[test]
fn sprinkler_branches_pass_over_partitions_stopped_at_the_ceiling() {
    let p = office(4, json!({}));
    let whole: Vec<Vec<f64>> = p.storeys.iter().map(|s| vec![full(s); s.layout.walls.len()]).collect();
    let tops = wall_tops(&p);
    let before = clashes(&p, &whole, false);
    let after = clashes(&p, &tops, false);
    eprintln!("pipe x partition clashes: {before} at full height, {after} with the stopped partitions, {} sleeves, {} stopped walls", p.fire.sleeves.len(), p.services.wall_tops.len());
    assert!(before >= 50, "{before} clashes at full height: the floor is not a test of it");
    assert!(after * 10 < before, "{after} of {before} pipe x partition clashes left: {:#?}", clash_list(&p, &tops, false));
    assert_eq!(clashes(&p, &tops, true), 0, "a crossing below a wall top without a sleeve");
    for t in &p.services.wall_tops {
        let w = &p.storeys[t.storey].layout.walls[t.wall];
        assert!(w.fire.is_none() && matches!(w.role, WallRole::Partition | WallRole::Corridor), "{t:?} {w:?}");
        assert!(t.top < full(&p.storeys[t.storey]));
    }
    for (k, st) in p.storeys.iter().enumerate() {
        for (i, w) in st.layout.walls.iter().enumerate().filter(|w| w.1.fire.is_some()) {
            assert_eq!(tops[k][i], full(st), "storey {k}: rated wall {i} stopped");
        }
    }
    // a sleeve sits in its wall
    for v in &p.fire.sleeves {
        let st = &p.storeys[v.storey];
        let w = &st.layout.walls[v.wall];
        assert!(v.along >= 0.0 && v.along + v.width <= w.length() + 1e-6 && v.sill >= 0.0 && v.sill + v.height <= tops[v.storey][v.wall] + 1e-6, "{v:?}");
    }
}
