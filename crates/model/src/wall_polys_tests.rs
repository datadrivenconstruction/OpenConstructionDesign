// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The wall footprints of a level read in a few queries against the full level pass: the same
//! bits on seeded random levels, the same refusal of a broken one.

use super::*;
use crate::{LayerSpec, OpeningSpec, WallSpec};
use ddc_geom::wall_edit::{EndPrefs, JoinKind};

/// The plain form of `room_wall_polys`: the full level pass, every wall read by itself.
fn plain_room_polys(db: &Connection, level: i64, elevation: f64) -> Result<Vec<Vec<ddc_geom::V2>>, Error> {
    match plain_section(db, level, elevation)? {
        Some(p) => Ok(p),
        None => Ok(level_walls(db, level, elevation)?.polys),
    }
}

fn plain_section(
    db: &Connection,
    level: i64,
    elevation: f64,
) -> Result<Option<Vec<Vec<ddc_geom::V2>>>, Error> {
    let walls: Vec<WallRow> = {
        let mut st = db.prepare_cached(&format!("{WALL_SEL} WHERE level=?1 ORDER BY id"))?;
        let rows = st.query_map([level], wall_row)?;
        rows.collect::<Result<_, _>>()?
    };
    let leans: Vec<Lean> = walls
        .iter()
        .map(|w| effective_lean(db, w.0, w.5.is_some()))
        .collect::<Result<_, _>>()?;
    if leans.iter().all(Lean::is_plain) {
        return Ok(None);
    }
    let mut strips = vec![];
    for w in &walls {
        strips.push(wall_strip(db, w, elevation)?.0);
    }
    let bulges: Vec<f64> = walls.iter().map(|w| w.4).collect();
    let ids: Vec<i64> = walls.iter().map(|w| w.0).collect();
    let prefs = crate::wall_edit::join_prefs(db, &ids)?;
    let (cut, cut_b) =
        ddc_geom::wall_lean::section_strips(&strips, &bulges, &leans, elevation + ROOM_CUT);
    let j = join_walls(&cut, &cut_b, &prefs, Tol::default())
        .map_err(|e| Error::Geom(format!("walls at the room cut height: {e}")))?;
    let mut polys: Vec<Vec<ddc_geom::V2>> =
        j.walls.rings.iter().flatten().flatten().map(|r| r.tessellate(CHORD_SAG)).collect();
    polys.extend(j.walls.fillers.iter().cloned());
    Ok(Some(polys))
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn span(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
}

/// What a level got, so that the test can tell it covers every case.
#[derive(Default, Debug)]
struct Got {
    openings: usize,
    arcs: usize,
    joins: usize,
    tops: usize,
    leans: usize,
}

/// A turned grid of walls of three types, some missing or curved, with openings, joint
/// preferences, top profiles and, on every third level, leaning walls.
fn random_level(seed: u64, got: &mut Got) -> (Model, i64) {
    let r = &mut Rng(seed);
    let mut m = Model::open(":memory:").unwrap();
    let l = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    let types = [
        m.add_wall_type("A", &[l("gypsum", 0.0125), l("concrete", 0.15), l("gypsum", 0.0125)]).unwrap(),
        m.add_wall_type("B", &[l("brick", 0.24)]).unwrap(),
        m.add_wall_type("C", &[l("brick", 0.115), l("wool", 0.12)]).unwrap(),
    ];
    let level = m.add_level("L", 3.0).unwrap();
    let (s, c) = if seed % 4 == 0 { (0.0, 1.0) } else { r.span(0.0, std::f64::consts::TAU).sin_cos() };
    let at = |i: usize, j: usize| {
        let (x, y) = (i as f64 * 5.0, j as f64 * 4.0);
        (x * c - y * s + 12.3, x * s + y * c - 4.5)
    };
    let (nx, ny) = (2 + r.below(3), 2 + r.below(2));
    let mut ends = vec![];
    for j in 0..=ny {
        ends.extend((0..nx).map(|i| (at(i, j), at(i + 1, j))));
    }
    for i in 0..=nx {
        ends.extend((0..ny).map(|j| (at(i, j), at(i, j + 1))));
    }
    ends.retain(|_| r.below(10) > 0);
    let mut ids = vec![];
    for (a, b) in ends {
        let offset0 = (r.below(4) == 0).then_some(0.0);
        let w = WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: types[r.below(3)], offset0 };
        if r.below(12) == 0 {
            if let Ok(id) = m.add_arc_wall(&w, 0.2) {
                got.arcs += 1;
                ids.push(id);
            }
        } else if let Ok(v) = m.add_walls(&[w]) {
            ids.extend(v);
        }
    }
    for &id in &ids {
        if r.below(3) == 0 {
            let o = OpeningSpec { along: r.span(0.5, 2.0), width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            got.openings += usize::from(m.add_opening(id, &o).is_ok());
        }
        if r.below(6) == 0 {
            let kind = [JoinKind::Butt, JoinKind::Miter, JoinKind::SquareOff][r.below(3)];
            let p = EndPrefs { kind, allowed: r.below(3) > 0 };
            got.joins += usize::from(m.set_wall_join(id, r.below(2) as u8, p).is_ok());
        }
        if r.below(8) == 0 {
            got.tops += usize::from(m.set_wall_top_profile(id, Some(&[(0.0, 3.0), (2.0, 3.8), (4.0, 3.0)])).is_ok());
        }
        if seed % 3 == 0 && r.below(4) == 0 {
            got.leans += usize::from(m.set_wall_lean(id, Lean::new(r.span(-0.1, 0.1), 1.0)).is_ok());
        }
    }
    (m, level)
}

fn bits(p: &[Vec<ddc_geom::V2>]) -> Vec<Vec<[u64; 2]>> {
    p.iter().map(|r| r.iter().map(|p| [p.x.to_bits(), p.y.to_bits()]).collect()).collect()
}

#[test]
fn seeded_levels_give_the_footprints_of_the_full_pass() {
    let (mut got, mut rings, mut wrong) = (Got::default(), 0, vec![]);
    for seed in 0..60 {
        let (m, level) = random_level(seed, &mut got);
        let want = plain_room_polys(&m.db, level, 3.0).unwrap();
        rings += want.len();
        if bits(&room_wall_polys(&m.db, level, 3.0).unwrap()) != bits(&want) {
            wrong.push(seed);
        }
        let cut = |p: Option<Vec<Vec<ddc_geom::V2>>>| p.map(|p| bits(&p));
        assert_eq!(cut(leaning_section(&m.db, level, 3.0).unwrap()), cut(plain_section(&m.db, level, 3.0).unwrap()));
    }
    eprintln!("WALL-POLYS {rings} rings, {got:?}");
    assert!(wrong.is_empty(), "levels differ: {wrong:?}");
    let all = [got.openings, got.arcs, got.joins, got.tops, got.leans];
    assert!(rings > 1_000 && all.iter().all(|n| *n >= 10), "{got:?}");
}

#[test]
fn an_opening_outside_its_wall_is_refused_in_the_words_of_the_full_pass() {
    let mut got = Got::default();
    let (m, level) = random_level(1, &mut got);
    assert!(got.openings > 0);
    m.db.execute("UPDATE opening SET along=100", []).unwrap();
    let want = plain_room_polys(&m.db, level, 3.0).unwrap_err().to_string();
    assert_eq!(room_wall_polys(&m.db, level, 3.0).unwrap_err().to_string(), want);
}
