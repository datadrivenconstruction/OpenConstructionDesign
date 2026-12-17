// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The room programme on a deep plate: what finds no facade takes deep rooms inside, the
//! leftover plate becomes the asked programme, and a refusal names what fits.

use ddc_gen::project::{build_project, check_project, parse_spec, GProject, ProjectSpec, RoomKind};
use serde_json::{json, Value as J};

fn built(v: J) -> (ProjectSpec, GProject) {
    let s = parse_spec(&v).unwrap_or_else(|e| panic!("{e}"));
    let p = build_project(&s).unwrap_or_else(|e| panic!("{v}: {e}"));
    let g = check_project(&s, &p);
    assert!(g.passed(), "{v}: {:?}", g.failures);
    (s, p)
}

fn ring_area(r: &[(f64, f64)]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>().abs() / 2.0
}

/// Areas of the rooms of `kind` on storey `k`.
fn areas(p: &GProject, k: usize, kind: RoomKind) -> Vec<f64> {
    let st = &p.storeys[k];
    st.layout.rooms.iter().zip(&st.rooms).filter(|(_, pr)| pr.kind == kind).map(|(r, _)| ring_area(&r.polygon)).collect()
}

fn total(p: &GProject, k: usize) -> f64 {
    p.storeys[k].layout.rooms.iter().map(|r| ring_area(&r.polygon)).sum()
}

/// Four shops of 300 m2 and a 400 m2 lobby do not fit along 192 m of facade of a 48 x 48 plate
/// (the room bands hold about 1200 of its 2300 m2): the rest takes deep rooms inside.
#[test]
fn four_shops_and_a_lobby_fit_a_square_ground_floor_by_area() {
    let (_, p) = built(json!({"typology": "office", "floors": 1, "footprint": {"shape": "rectangle", "width": 48, "depth": 48},
        "rooms": [{"kind": "retail", "area": 300, "count": 4}, {"kind": "lobby", "area": 400}]}));
    let shops = areas(&p, 0, RoomKind::Retail);
    assert!(shops.len() >= 4, "{shops:?}");
    assert!(shops.iter().sum::<f64>() >= 4.0 * 300.0 * 0.8, "{shops:?}");
    let lobby = areas(&p, 0, RoomKind::Lobby).into_iter().fold(0.0, f64::max);
    assert!(lobby >= 400.0 * 0.8, "{lobby}");
}

/// The leftover behind the corridor was storage (9 % of a tower); it goes to the asked
/// programme, and storage keeps no more than the leftover share of the floor.
#[test]
fn leftover_plate_goes_to_the_asked_programme_not_storage() {
    let (_, p) = built(json!({"typology": "office", "floors": 3, "footprint": {"shape": "rectangle", "width": 48, "depth": 48},
        "rooms": [{"kind": "office", "area": 60, "count": 6}]}));
    for k in 0..3 {
        let store: f64 = areas(&p, k, RoomKind::Storage).iter().sum();
        let share = store / total(&p, k);
        assert!(share <= 0.07, "storey {k}: storage {store:.0} m2 is {share:.2} of the floor");
        let offices: f64 = areas(&p, k, RoomKind::Office).iter().sum();
        assert!(offices > 6.0 * 60.0 * 1.5, "storey {k}: offices {offices:.0} m2");
        // sensible rooms: none under the interior width squared apart from the asked ones
        for a in areas(&p, k, RoomKind::Office) {
            assert!(a >= 12.0, "storey {k}: office of {a:.1} m2");
        }
    }
}

/// A programme larger than the plate is refused with the counts and areas the floor holds, and
/// asking for that count builds.
#[test]
fn a_refusal_returns_numbers_and_the_retry_with_them_builds() {
    let ask = |n: u64| {
        json!({"typology": "office", "floors": 2, "footprint": {"shape": "rectangle", "width": 30, "depth": 24},
            "rooms": [{"kind": "office", "area": 140, "count": n}]})
    };
    let e = build_project(&parse_spec(&ask(8)).unwrap()).unwrap_err().to_string();
    assert!(e.contains("interior behind the corridor") && e.contains("m2 on it") && e.contains("this floor holds"), "{e}");
    let at = e.find("keep at most ").expect(&e) + "keep at most ".len();
    let n: u64 = e[at..].split(' ').next().unwrap().parse().unwrap_or_else(|_| panic!("{e}"));
    assert!((1..8).contains(&n), "{e}");
    built(ask(n));
}
