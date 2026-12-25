// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Partial regeneration equals full regeneration: random edits of all kinds with undo, and after
//! each one the derived tables are compared with a full regeneration (`set_verify`).
//! `DDC_REGEN_SEQS` is the number of sequences. The single-edit timing on 10k walls / 500
//! columns runs with `--ignored`.

use std::time::Instant;

use super::{diff, near_passes, set_verify, snapshot, stats};
use crate::{
    BeamJoin, BeamSpec, ColumnSpec, DimKind, DimRef, DimSpec, LayerSpec, Model, OpeningSpec,
    RoomSpec, SepSpec, ShaftSpec, SlabSpec, StairSpec, Target, WallSpec,
};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn f(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() % 10_000) as f64 / 10_000.0
    }
}

struct Base {
    lv: [i64; 3],
    wt: i64,
    st: i64,
    ct: i64,
    bt: i64,
}

fn base() -> (Model, Base) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = [
        m.add_level("L1", 0.0).unwrap(),
        m.add_level("L2", 3.0).unwrap(),
        m.add_level("L3", 6.0).unwrap(),
    ];
    let lay = |t| LayerSpec {
        material: "Concrete".into(),
        thickness: t,
    };
    let wt = m.add_wall_type("W", &[lay(0.2), lay(0.05)]).unwrap();
    let st = m.add_slab_type("S", &[lay(0.2)]).unwrap();
    let ct = m.add_catalog_member_type("R 400x400").unwrap();
    let bt = m.add_catalog_member_type("IPE 300").unwrap();
    (m, Base { lv, wt, st, ct, bt })
}

fn ids(m: &Model, table: &str) -> Vec<i64> {
    let mut st = m
        .sql()
        .prepare(&format!("SELECT id FROM {table} ORDER BY id"))
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

fn pick(r: &mut Rng, v: &[i64]) -> Option<i64> {
    (!v.is_empty()).then(|| v[r.below(v.len())])
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

/// A point on a one-metre grid: walls often meet and close rooms.
fn node(r: &mut Rng) -> (f64, f64) {
    (r.below(13) as f64 - 6.0, r.below(13) as f64 - 6.0)
}

fn wall(r: &mut Rng, b: &Base) -> WallSpec {
    let a = node(r);
    let len = (2 + r.below(6)) as f64;
    let bb = if r.below(2) == 0 {
        (a.0 + len, a.1)
    } else {
        (a.0, a.1 + len)
    };
    WallSpec {
        a,
        b: bb,
        level: b.lv[r.below(2)],
        base_offset: 0.0,
        height: 3.0,
        wall_type: b.wt,
        offset0: None,
    }
}

fn column(r: &mut Rng, b: &Base) -> ColumnSpec {
    let k = r.below(2);
    ColumnSpec {
        level: b.lv[k],
        top_level: Some(b.lv[k + 1]),
        member_type: b.ct,
        structural: r.below(2) == 0,
        at: node(r),
        base_offset: 0.0,
        top_offset: r.f(-0.5, 0.0),
        rotation: r.f(0.0, 1.5),
        top_at: None,
    }
}

fn beam(r: &mut Rng, b: &Base) -> BeamSpec {
    let a = node(r);
    // on the grid, endpoints often land on the axes of other beams (T joints)
    let e = match r.below(3) {
        0 => (a.0 + (1 + r.below(5)) as f64, a.1),
        1 => (a.0, a.1 + (1 + r.below(5)) as f64),
        _ => (a.0 + r.f(1.0, 6.0), a.1 + r.f(-2.0, 2.0)),
    };
    BeamSpec {
        top_level: None,
        level: b.lv[1 + r.below(2)],
        member_type: b.bt,
        a: (a.0, a.1, -0.1),
        b: (e.0, e.1, -0.1),
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        // trimming the flanges yields a joint deduction that partial regeneration must preserve
        join_end: [BeamJoin::Auto, BeamJoin::Butt, BeamJoin::Cope][r.below(3)],
    }
}

fn slab_ring(r: &mut Rng) -> Vec<(f64, f64)> {
    let (x, y) = node(r);
    rect(x, y, r.f(2.0, 8.0), r.f(2.0, 8.0))
}

fn opening(r: &mut Rng) -> OpeningSpec {
    OpeningSpec {
        along: r.f(0.3, 0.8),
        width: r.f(0.5, 0.9),
        sill: if r.below(2) == 0 { 0.0 } else { 0.9 },
        height: 1.2,
        kind: if r.below(2) == 0 { "door" } else { "window" }.into(),
    }
}

fn room(r: &mut Rng, b: &Base) -> RoomSpec {
    let (x, y) = node(r);
    RoomSpec {
        level: b.lv[r.below(2)],
        name: "R".into(),
        number: format!("{}", r.below(100)),
        point: (x + 0.5, y + 0.5),
        height: r.f(2.5, 3.0),
    }
}

fn dim(r: &mut Rng, b: &Base, w: i64) -> DimSpec {
    DimSpec {
        level: b.lv[0],
        kind: DimKind::Linear,
        refs: vec![
            DimRef::WallEnd {
                wall: w,
                face: 0,
                end: 0,
            },
            DimRef::WallEnd {
                wall: w,
                face: 0,
                end: 1,
            },
        ],
        dir: (1.0, 0.0),
        side: 1.0,
        offset: r.f(0.3, 1.5),
        tier: 0,
        auto: false,
    }
}

/// One random edit (a model rejection is also an outcome: the transaction rolls back).
fn step(r: &mut Rng, m: &mut Model, b: &Base) {
    let walls = ids(m, "wall");
    let any = |r: &mut Rng, m: &Model, t: &str| pick(r, &ids(m, t));
    let _ = match r.below(30) {
        0..=2 => m.add_wall(&wall(r, b)).map(drop),
        3 => match pick(r, &walls) {
            Some(w) => m.delete_wall(w),
            None => Ok(()),
        },
        4 => match pick(r, &walls) {
            Some(w) => {
                let s = wall(r, b);
                m.set_wall_axis(w, s.a, s.b)
            }
            None => Ok(()),
        },
        5 => match pick(r, &walls) {
            Some(w) => m.add_opening(w, &opening(r)).map(drop),
            None => Ok(()),
        },
        6 => match any(r, m, "opening") {
            Some(o) => m.update_opening(o, &opening(r)),
            None => Ok(()),
        },
        7 => match any(r, m, "opening") {
            Some(o) => m.delete_opening(o),
            None => Ok(()),
        },
        8 => match pick(r, &walls) {
            Some(w) => {
                let mut t = vec![Target::Wall(w)];
                if let Some(s) = any(r, m, "slab") {
                    t.push(Target::Slab(s));
                }
                m.move_elements(&t, (r.f(-1.0, 1.0), r.f(-1.0, 1.0)))
            }
            None => Ok(()),
        },
        9 | 10 => m.add_column(&column(r, b)).map(drop),
        11 => match any(r, m, "col") {
            Some(c) => m.update_column(c, &column(r, b)),
            None => Ok(()),
        },
        12 => match any(r, m, "col") {
            Some(c) => m.delete_column(c),
            None => Ok(()),
        },
        13 => m.add_beam(&beam(r, b)).map(drop),
        14 => match any(r, m, "beam") {
            Some(c) => m.update_beam(c, &beam(r, b)),
            None => Ok(()),
        },
        15 => match any(r, m, "beam") {
            Some(c) => m.delete_beam(c),
            None => Ok(()),
        },
        16 => m
            .add_slab(&SlabSpec {
                level: b.lv[r.below(3)],
                slab_type: b.st,
                offset: if r.below(2) == 0 { 0.0 } else { -0.1 },
                outer: slab_ring(r),
                holes: vec![],
            })
            .map(drop),
        17 => match any(r, m, "slab") {
            Some(s) => m.set_slab_boundary(s, &slab_ring(r), &[]),
            None => Ok(()),
        },
        18 => match any(r, m, "slab") {
            Some(s) => m.delete_slab(s),
            None => Ok(()),
        },
        19 => m.add_room(&room(r, b)).map(drop),
        20 => match any(r, m, "room") {
            Some(x) => m.update_room(x, &room(r, b)),
            None => Ok(()),
        },
        21 => match any(r, m, "room") {
            Some(x) => m.delete_room(x),
            None => Ok(()),
        },
        22 => {
            let a = node(r);
            m.add_room_sep(&SepSpec {
                level: b.lv[r.below(2)],
                a,
                b: (a.0 + r.f(1.0, 4.0), a.1),
            })
            .map(drop)
        }
        23 => match any(r, m, "room_sep") {
            Some(x) => m.delete_room_sep(x),
            None => Ok(()),
        },
        24 => match any(r, m, "stair") {
            Some(x) if r.below(2) == 0 => m.delete_stair(x),
            _ => m
                .add_stair(&StairSpec::straight(
                    b.lv[0],
                    b.lv[1],
                    node(r),
                    r.f(0.0, 6.0),
                ))
                .map(drop),
        },
        25 => match (any(r, m, "dim"), pick(r, &walls)) {
            (Some(d), _) if r.below(2) == 0 => m.delete_dim(d),
            (_, Some(w)) => m.add_dim(&dim(r, b, w)).map(drop),
            _ => Ok(()),
        },
        // shaft: full regeneration, then partial ones with deduction from beams
        26 if r.below(4) == 0 => {
            let (x, y) = node(r);
            m.add_shaft(&ShaftSpec {
                level: b.lv[0],
                top_level: b.lv[2],
                base_offset: 0.0,
                top_offset: 0.0,
                ring: rect(x, y, 1.0, 1.0),
            })
            .map(drop)
        }
        _ => m.undo(),
    };
}

#[test]
fn incremental_matches_full_on_random_edits() {
    set_verify(true);
    let seqs: u64 = std::env::var("DDC_REGEN_SEQS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);
    let (i0, _) = stats();
    for seed in 0..seqs {
        let (mut m, b) = base();
        let mut r = Rng(0x9E37_79B9_7F4A_7C15 ^ (seed + 1).wrapping_mul(0x2545_F491_4F6C_DD1D));
        for _ in 0..80 {
            step(&mut r, &mut m, &b);
        }
    }
    let (i1, _) = stats();
    assert!(i1 - i0 > seqs * 25, "incremental passes: {}", i1 - i0);
    set_verify(false);
}

#[test]
fn undo_restores_derived_tables() {
    set_verify(true);
    let (mut m, b) = base();
    let mut r = Rng(7);
    for _ in 0..30 {
        let _ = m.add_wall(&wall(&mut r, &b));
        let _ = m.add_column(&column(&mut r, &b));
    }
    let _ = m.add_slab(&SlabSpec {
        level: b.lv[1],
        slab_type: b.st,
        offset: 0.0,
        outer: rect(-6.0, -6.0, 12.0, 12.0),
        holes: vec![],
    });
    let before = snapshot(m.sql()).unwrap();
    let c = ids(&m, "col")[0];
    m.update_column(c, &column(&mut r, &b)).unwrap();
    let w = ids(&m, "wall")[0];
    m.set_wall_axis(w, (-6.0, -6.0), (6.0, -6.0)).unwrap();
    m.undo().unwrap();
    m.undo().unwrap();
    let after = snapshot(m.sql()).unwrap();
    assert_eq!(diff(&after, &before), None);
    set_verify(false);
}

#[test]
fn unrelated_ops_keep_index() {
    let (mut m, b) = base();
    let mut r = Rng(11);
    let w = m.add_wall(&wall(&mut r, &b)).unwrap();
    let (i0, f0) = stats();
    m.set_wall_axis(w, (0.0, 0.0), (5.0, 0.0)).unwrap();
    m.add_room(&room(&mut r, &b)).unwrap();
    let (i1, f1) = stats();
    assert_eq!(
        (i1 - i0, f1 - f0),
        (2, 0),
        "wall and room edits are incremental"
    );
    // wall type: full regeneration
    let lay = LayerSpec {
        material: "Brick".into(),
        thickness: 0.3,
    };
    let t = m.add_wall_type("W2", &[lay]).unwrap();
    m.set_wall_type(w, t).unwrap();
    let (_, f2) = stats();
    assert!(f2 > f1);
}

/// A full regeneration writes only the quantities that change: the walls it did not alter keep
/// their rows out of the change set (the editor reloads by that set).
#[test]
fn full_regeneration_leaves_unchanged_quantities_alone() {
    let (mut m, b) = base();
    let w = m.add_wall(&WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: b.lv[0], base_offset: 0.0, height: 3.0, wall_type: b.wt, offset0: None }).unwrap();
    for i in 0..10 {
        let y = 10.0 + 3.0 * i as f64;
        m.add_wall(&WallSpec { a: (0.0, y), b: (5.0, y), level: b.lv[0], base_offset: 0.0, height: 3.0, wall_type: b.wt, offset0: None }).unwrap();
    }
    // a new wall type regenerates in full (the type rows are a whole-table change); the type
    // change of one wall after it is partial
    let (head, (_, f0)) = (m.change_head(), stats());
    let lay = LayerSpec { material: "Brick".into(), thickness: 0.3 };
    let t = m.add_wall_type("W2", &[lay]).unwrap();
    m.set_wall_type(w, t).unwrap();
    assert!(stats().1 > f0, "the new type takes the full regeneration");
    let n = m.changes_since(head).rows.get("wall_qty").map_or(0, |s| s.len());
    assert!(n <= 3, "{n} quantity rows changed, only the edited wall's may");
}

/// Wall neighbourhood equals full regeneration: a grid of thick and thin walls (corners, T joints,
/// 3+ way joints with fillers), columns at joints, rooms in cells; only neighbouring walls are edited.
#[test]
fn neighbourhood_matches_full_on_grid() {
    set_verify(true);
    let near0 = near_passes();
    let seqs: u64 = std::env::var("DDC_REGEN_SEQS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);
    for seed in 0..seqs {
        let (mut m, b) = base();
        let lay = |t| LayerSpec {
            material: "Brick".into(),
            thickness: t,
        };
        let thick = m.add_wall_type("T", &[lay(0.4)]).unwrap();
        let mut r = Rng(0xD1B5_4A32_D192_ED03 ^ (seed + 1).wrapping_mul(0x9E37_79B9));
        let (n, step) = (5i32, 3.0);
        let spec = |r: &mut Rng, a: (f64, f64), e: (f64, f64)| WallSpec {
            a,
            b: e,
            level: b.lv[0],
            base_offset: 0.0,
            height: 3.0,
            wall_type: if r.below(3) == 0 { thick } else { b.wt },
            offset0: None,
        };
        let mut ws = vec![];
        for i in 0..n {
            for j in 0..=n {
                let (x, y) = (i as f64 * step, j as f64 * step);
                ws.push(spec(&mut r, (x, y), (x + step, y)));
                ws.push(spec(&mut r, (y, x), (y, x + step)));
            }
        }
        m.add_walls(&ws).unwrap();
        for k in 0..12 {
            let at = (
                r.below(n as usize + 1) as f64 * step,
                r.below(n as usize + 1) as f64 * step,
            );
            m.add_column(&ColumnSpec {
                level: b.lv[0],
                top_level: Some(b.lv[1]),
                member_type: b.ct,
                structural: k % 2 == 0,
                at,
                base_offset: 0.0,
                top_offset: 0.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        }
        for k in 0..10 {
            let p = (r.below(n as usize) as f64 + 0.5) * step;
            let q = (r.below(n as usize) as f64 + 0.5) * step;
            m.add_room(&RoomSpec {
                level: b.lv[0],
                name: "R".into(),
                number: format!("{k}"),
                point: (p, q),
                height: 3.0,
            })
            .unwrap();
        }
        // a shift across the axis puts endpoints on other axes (T), shortening frees an endpoint: the
        // level stays free of overlaps, otherwise the edit falls back to regenerating the whole level
        for _ in 0..40 {
            let walls = ids(&m, "wall");
            let w = walls[r.below(walls.len())];
            let (a, e): ((f64, f64), (f64, f64)) = m
                .sql()
                .query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [w], |q| {
                    Ok(((q.get(0)?, q.get(1)?), (q.get(2)?, q.get(3)?)))
                })
                .unwrap();
            let (x, y) = (
                r.below(n as usize) as f64 * step,
                r.below(n as usize) as f64 * step,
            );
            let _ = match r.below(8) {
                0 | 1 => {
                    let off = if r.below(2) == 0 { 0.5 } else { -0.5 } * step;
                    let shift = |p: (f64, f64)| {
                        if a.1 == e.1 {
                            (p.0, p.1 + off)
                        } else {
                            (p.0 + off, p.1)
                        }
                    };
                    m.set_wall_axis(w, shift(a), shift(e))
                }
                2 => {
                    let t = r.f(0.4, 0.9);
                    m.set_wall_axis(w, a, (a.0 + (e.0 - a.0) * t, a.1 + (e.1 - a.1) * t))
                }
                3 => m.delete_wall(w),
                4 => {
                    let half = y + step / 2.0;
                    m.add_wall(&spec(&mut r, (x, half), (x + step, half)))
                        .map(drop)
                }
                5 => m.add_opening(w, &opening(&mut r)).map(drop),
                6 => match pick(&mut r, &ids(&m, "col")) {
                    Some(c) => {
                        let mut s = m.column(c).unwrap();
                        s.at = (x + r.f(-0.3, 0.3), y + r.f(-0.3, 0.3));
                        m.update_column(c, &s)
                    }
                    None => Ok(()),
                },
                _ => m.undo(),
            };
        }
    }
    assert!(
        near_passes() - near0 > seqs * 10,
        "local passes: {}",
        near_passes() - near0
    );
    set_verify(false);
}

/// Arc walls on a level keep the neighbourhood recompute (an arc's box covers its bulge), and
/// it still equals the full one: bulging, straightening, openings and undo on a grid with arcs.
#[test]
fn neighbourhood_with_arcs_matches_full() {
    set_verify(true);
    let (mut m, b) = base();
    let (n, step) = (4i32, 3.0);
    let spec = |a: (f64, f64), e: (f64, f64)| WallSpec {
        a,
        b: e,
        level: b.lv[0],
        base_offset: 0.0,
        height: 3.0,
        wall_type: b.wt,
        offset0: None,
    };
    let mut ws = vec![];
    for i in 0..n {
        for j in 0..=n {
            let (x, y) = (i as f64 * step, j as f64 * step);
            ws.push(spec((x, y), (x + step, y)));
            ws.push(spec((y, x), (y, x + step)));
        }
    }
    let walls = m.add_walls(&ws).unwrap();
    m.add_room(&RoomSpec {
        level: b.lv[0],
        name: "R".into(),
        number: "1".into(),
        point: (1.5, 1.5),
        height: 3.0,
    })
    .unwrap();
    for k in 0..6 {
        m.set_wall_bulge(walls[(k * 7) % walls.len()], 0.1).unwrap();
    }
    let near0 = near_passes();
    let mut r = Rng(0x5DEE_CE66_D1CE_4E5B);
    let mut done = 0;
    for _ in 0..30 {
        let w = walls[r.below(walls.len())];
        let k = r.below(4);
        if k == 3 {
            // only this test's own edits are undone
            if done > 0 {
                m.undo().unwrap();
                done -= 1;
            }
            continue;
        }
        let res = match k {
            0 => m.set_wall_bulge(w, if r.below(2) == 0 { 0.1 } else { -0.1 }),
            1 => m.set_wall_bulge(w, 0.0),
            _ => m.add_opening(w, &opening(&mut r)).map(drop),
        };
        if res.is_ok() {
            done += 1;
        }
    }
    assert!(near_passes() - near0 > 10, "local passes: {}", near_passes() - near0);
    set_verify(false);
}

/// Timing: 10k walls on 20 levels, 500 columns, one slab per level; single edits.
#[test]
#[ignore]
fn bench_single_edits_on_10k_walls() {
    // 20 levels × 544 walls (16×16 grid of 5 m cells), 25 columns per level
    let (levels, n) = (20usize, 16usize);
    let mut m = Model::open(":memory:").unwrap();
    let lay = |t| LayerSpec {
        material: "Concrete".into(),
        thickness: t,
    };
    let wt = m.add_wall_type("W", &[lay(0.2)]).unwrap();
    let st = m.add_slab_type("S", &[lay(0.2)]).unwrap();
    let ct = m.add_catalog_member_type("R 400x400").unwrap();
    let lv: Vec<i64> = (0..levels)
        .map(|i| m.add_level(&format!("L{i}"), 3.0 * i as f64).unwrap())
        .collect();
    let step = 5.0;
    let mut ws = vec![];
    for &l in &lv {
        for i in 0..n {
            for j in 0..=n {
                let (x, y) = (i as f64 * step, j as f64 * step);
                ws.push(WallSpec {
                    a: (x, y),
                    b: (x + step, y),
                    level: l,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: wt,
                    offset0: None,
                });
                ws.push(WallSpec {
                    a: (y, x),
                    b: (y, x + step),
                    level: l,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: wt,
                    offset0: None,
                });
            }
        }
    }
    let t = Instant::now();
    m.add_walls(&ws).unwrap();
    eprintln!("{} walls: {:?}", ws.len(), t.elapsed());
    let side = n as f64 * step;
    let slabs: Vec<SlabSpec> = lv
        .iter()
        .map(|&l| SlabSpec {
            level: l,
            slab_type: st,
            offset: 0.0,
            outer: rect(0.0, 0.0, side, side),
            holes: vec![],
        })
        .collect();
    m.add_slabs(&slabs).unwrap();
    let mut cs = vec![];
    for (k, &l) in lv.iter().enumerate() {
        for i in 0..25 {
            let at = ((i % 5) as f64 * 3.0 * step, (i / 5) as f64 * 3.0 * step);
            cs.push(ColumnSpec {
                level: l,
                top_level: lv.get(k + 1).copied(),
                member_type: ct,
                structural: true,
                at,
                base_offset: 0.0,
                top_offset: if k + 1 < lv.len() { 0.0 } else { 3.0 },
                rotation: 0.0,
                top_at: None,
            });
        }
    }
    let t = Instant::now();
    m.add_columns(&cs).unwrap();
    eprintln!("{} columns: {:?}", cs.len(), t.elapsed());
    // 256 rooms on one level: editing a wall there rebuilds its rooms
    for i in 0..n {
        for j in 0..n {
            m.sql()
                .execute(
                    "INSERT INTO room(level,name,number,px,py,height) VALUES (?1,'R','1',?2,?3,3.0)",
                    rusqlite::params![
                        lv[2],
                        (i as f64 + 0.5) * step,
                        (j as f64 + 0.5) * step
                    ],
                )
                .unwrap();
        }
    }
    let t = Instant::now();
    crate::regenerate(m.sql()).unwrap();
    eprintln!("full regenerate: {:?}", t.elapsed());
    // the first edit after a direct write is a full regeneration, later ones are partial
    let w = ids(&m, "wall")[0];
    m.set_wall_axis(w, (0.0, 0.0), (step, 0.0)).unwrap();
    let c = ids(&m, "col")[260];
    let mut moved = cs[260].clone();
    moved.at.0 += 1.0;
    let roomy: i64 = m
        .sql()
        .query_row("SELECT min(id) FROM wall WHERE level=?1", [lv[2]], |r| {
            r.get(0)
        })
        .unwrap();
    let (axis_a, axis_b): ((f64, f64), (f64, f64)) = m
        .sql()
        .query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [roomy], |r| {
            Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))
        })
        .unwrap();
    let slab: i64 = ids(&m, "slab")[5];
    let hole = OpeningSpec {
        along: 1.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    let (i0, _) = stats();
    let mut worst = std::time::Duration::ZERO;
    let mut calls = 0u64;
    let mut timed = |name: &str, f: &mut dyn FnMut(&mut Model)| {
        let t = Instant::now();
        f(&mut m);
        let d = t.elapsed();
        worst = worst.max(d);
        calls += 1;
        eprintln!("{name}: {d:?}");
    };
    timed("move column", &mut |m: &mut Model| {
        m.update_column(c, &moved).unwrap()
    });
    timed("undo column", &mut |m: &mut Model| m.undo().unwrap());
    timed("wall axis", &mut |m: &mut Model| {
        m.set_wall_axis(w, (0.0, 0.0), (step - 0.5, 0.0)).unwrap()
    });
    timed("undo wall", &mut |m: &mut Model| m.undo().unwrap());
    let room = RoomSpec {
        level: lv[3],
        name: "R".into(),
        number: "1".into(),
        point: (step / 2.0, step / 2.0),
        height: 3.0,
    };
    timed("add room", &mut |m: &mut Model| {
        m.add_room(&room).unwrap();
    });
    timed("undo room", &mut |m: &mut Model| m.undo().unwrap());
    timed("add opening", &mut |m: &mut Model| {
        m.add_opening(w, &hole).unwrap();
    });
    timed("undo opening", &mut |m: &mut Model| m.undo().unwrap());
    timed("slab boundary", &mut |m: &mut Model| {
        m.set_slab_boundary(slab, &rect(0.0, 0.0, side - 1.0, side), &[])
            .unwrap()
    });
    timed("undo slab", &mut |m: &mut Model| m.undo().unwrap());
    timed("wall axis, 256 rooms", &mut |m: &mut Model| {
        let shorter = (axis_b.0 - 0.5, axis_b.1);
        m.set_wall_axis(roomy, axis_a, shorter).unwrap()
    });
    timed("undo wall, 256 rooms", &mut |m: &mut Model| {
        m.undo().unwrap()
    });
    let (i1, _) = stats();
    eprintln!(
        "incremental passes: {}, worst single edit: {worst:?}",
        i1 - i0
    );
    assert_eq!(i1 - i0, if super::force_full() { 0 } else { calls });
}

/// The first edits and undos of a model just opened recompute only their neighbourhood, and
/// every one of them leaves the tables a full recompute gives (`set_verify` compares).
#[test]
fn the_first_edits_after_opening_are_partial_and_right() {
    set_verify(true);
    let (i0, f0) = stats();
    let mut opened = 0;
    for seed in 1..7u64 {
        let (mut m, b) = base();
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        for _ in 0..40 {
            step(&mut r, &mut m, &b);
        }
        for k in 0..10 {
            m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
            opened += 1;
            if k % 4 == 3 {
                let _ = m.undo();
            }
            step(&mut r, &mut m, &b);
            step(&mut r, &mut m, &b);
        }
    }
    let (i1, f1) = stats();
    assert!(2 * (i1 - i0) > opened, "partial {} full {} of {opened} openings", i1 - i0, f1 - f0);
    set_verify(false);
}

/// Columns edited first: the walls of every storey they reach are not in the index yet.
#[test]
fn a_column_edited_first_takes_its_deduction_from_the_walls() {
    let (mut m, b) = base();
    let w = m.add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: b.lv[0], base_offset: 0.0, height: 3.0, wall_type: b.wt, offset0: None }).unwrap();
    let mut c = column(&mut Rng(3), &b);
    (c.level, c.top_level, c.structural, c.at) = (b.lv[0], Some(b.lv[1]), true, (50.0, 50.0));
    (c.top_offset, c.rotation) = (0.0, 0.0);
    let id = m.add_column(&c).unwrap();
    let vol = |m: &Model| m.sql().query_row("SELECT sum(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get::<_, f64>(0)).unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    set_verify(true);
    let (i0, f0) = stats();
    let was = vol(&m);
    c.at = (3.0, 0.0);
    m.update_column(id, &c).unwrap();
    let (i1, f1) = stats();
    assert_eq!((i1 - i0, f1 - f0), (1, 0));
    assert!(vol(&m) < was, "{} of {was}", vol(&m));
    set_verify(false);
}

fn file(name: &str) -> String {
    let p = std::env::temp_dir().join(format!("ddc-owed-{name}-{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p.to_str().unwrap().to_string()
}

/// A program that ends between a held operation and its recompute: the file says that the
/// recompute is owed and the next opening does it, before anything can read the old quantities.
#[test]
fn an_owed_recompute_is_done_at_the_next_opening() {
    let edit = |path: &str, hold: bool| {
        let mut m = Model::open(path).unwrap();
        let (_, b) = base();
        let lay = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let wt = m.add_wall_type("W", &[lay]).unwrap();
        let lv = m.add_level("A", 0.0).unwrap();
        let mut r = Rng(9);
        let ids: Vec<i64> = (0..8)
            .filter_map(|_| m.add_wall(&WallSpec { level: lv, wall_type: wt, ..wall(&mut r, &b) }).ok())
            .collect();
        if hold {
            m.hold_derived();
        }
        m.set_wall_axis(ids[0], (0.0, 0.0), (7.5, 0.0)).unwrap();
        // the process ends here: nothing settles
        assert_eq!(super::stamp(m.sql()).unwrap() == super::OWED, hold);
        assert_eq!(super::is_sealed(m.sql()).unwrap(), !hold);
    };
    let (held, plain, unmarked) = (file("held"), file("plain"), file("unmarked"));
    edit(&held, true);
    edit(&plain, false);
    edit(&unmarked, true);
    rusqlite::Connection::open(&unmarked).unwrap().execute_batch("PRAGMA user_version=0").unwrap();
    let rows = |p: &str| snapshot(Model::open(p).unwrap().sql()).unwrap();
    let want = rows(&plain);
    assert!(diff(&rows(&unmarked), &want).is_some(), "without the mark the old quantities stay");
    // a copy of the file or of the model is right too
    let m = Model::open(&held).unwrap();
    assert_eq!(diff(&snapshot(m.sql()).unwrap(), &want), None);
    assert!(super::is_sealed(m.sql()).unwrap(), "done once");
    let copy = m.worker_copy().unwrap().open().unwrap();
    assert_eq!(diff(&snapshot(copy.sql()).unwrap(), &want), None);
    drop((m, copy));
    for p in [held, plain, unmarked] {
        let _ = std::fs::remove_file(p);
    }
}

/// A copy taken while operations are held recomputes by itself.
#[test]
fn a_copy_of_a_model_with_held_operations_is_right() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&mut Rng(4), &b)).unwrap();
    m.hold_derived();
    m.set_wall_axis(w, (0.0, 0.0), (7.5, 0.0)).unwrap();
    let copies = [m.worker_copy().unwrap().open().unwrap(), Model::from_bytes(&m.to_bytes().unwrap()).unwrap()];
    m.settle_derived().unwrap();
    for c in &copies {
        assert_eq!(diff(&snapshot(c.sql()).unwrap(), &snapshot(m.sql()).unwrap()), None);
    }
}

#[test]
fn opening_a_file_that_owes_nothing_writes_nothing() {
    for sealed in [true, false] {
        let p = file(&format!("still{sealed}"));
        {
            let mut m = Model::open(&p).unwrap();
            m.add_level("A", 0.0).unwrap();
            m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
            assert!(super::is_sealed(m.sql()).unwrap());
            if !sealed {
                m.sql().execute_batch("PRAGMA user_version=0").unwrap();
            }
        }
        drop(Model::open(&p).unwrap());
        let was = std::fs::read(&p).unwrap();
        let m = Model::open(&p).unwrap();
        drop(m);
        assert!(std::fs::read(&p).unwrap() == was, "sealed: {sealed}");
        let _ = std::fs::remove_file(&p);
    }
}

/// A version that does not know the mark edits the file: whatever it left in the derived
/// tables, also after a crash inside its own held run, the mark no longer fits.
#[test]
fn an_edit_by_a_version_without_the_mark_is_noticed() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&mut Rng(4), &b)).unwrap();
    m.set_wall_axis(w, (0.0, 0.0), (3.0, 0.0)).unwrap();
    let top: i64 = m.sql().query_row("SELECT max(seq) FROM op", [], |r| r.get(0)).unwrap();
    let edits = [
        "UPDATE wall SET bx=7.5 WHERE id=?1",
        "INSERT INTO op(element, kind, inv) VALUES (?1, 'wall_axis', '[]')",
    ];
    for k in 0..3 {
        let mut old = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
        assert!(!old.derived_unknown(), "sealed as it is");
        match k {
            0 => edits.iter().for_each(|q| {
                old.sql().execute(q, [w]).unwrap();
            }),
            // its undo takes the last journal row away
            1 => drop(old.sql().execute("DELETE FROM op WHERE seq=(SELECT max(seq) FROM op)", []).unwrap()),
            _ => crate::ops::rewind(&mut old.db, top - 1).unwrap(),
        }
        let mut new = Model::from_bytes(&old.to_bytes().unwrap()).unwrap();
        assert!(new.derived_unknown(), "case {k}");
        // the next operation recomputes the whole model and seals it
        set_verify(true);
        new.add_wall(&WallSpec { a: (20.0, 20.0), b: (25.0, 20.0), ..wall(&mut Rng(4), &b) }).unwrap();
        set_verify(false);
        assert!(super::is_sealed(new.sql()).unwrap());
    }
}

/// Merging the journal rows of one Apply keeps the mark: the next opening needs no check.
#[test]
fn merged_journal_rows_keep_the_mark() {
    let (mut m, b) = base();
    let seq: i64 = m.sql().query_row("SELECT max(seq) FROM op", [], |r| r.get(0)).unwrap();
    for y in [0.0, 5.0] {
        m.add_wall(&WallSpec { a: (0.0, y), b: (5.0, y), ..wall(&mut Rng(4), &b) }).unwrap();
    }
    crate::ops::merge_ops(&mut m.db, "ai_apply", seq).unwrap();
    assert!(super::is_sealed(m.sql()).unwrap());
    m.sql().execute_batch("PRAGMA user_version=0").unwrap();
    crate::ops::merge_ops(&mut m.db, "ai_apply", 0).unwrap();
    assert!(!super::is_sealed(m.sql()).unwrap(), "what was not known stays so");
}

/// A file of another version: unmarked, with a volume its rules gave.
fn old_project() -> (Vec<u8>, i64) {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&mut Rng(4), &b)).unwrap();
    m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    (m.to_bytes().unwrap(), w)
}

fn volume(m: &Model, w: i64) -> f64 {
    m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap()
}

#[test]
fn opening_computes_nothing_and_recalculating_says_what_changed() {
    let (bytes, w) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    assert!(m.old_figures() && !m.newer_file() && m.take_refigured().is_none());
    let old = volume(&m, w);
    m.recalculate().unwrap();
    assert!(!m.old_figures() && volume(&m, w) < old);
    let said = m.take_refigured().unwrap();
    assert!(said.changes.iter().any(|c| c.kind == "wall" && c.id == w && (c.old - old).abs() < 1e-6));
    m.undo().unwrap();
    assert!(m.old_figures() && (volume(&m, w) - old).abs() < 1e-9, "undo brings figures and line back");
}

#[test]
fn the_first_edit_of_old_figures_says_what_changed_and_is_undone_with_them() {
    let (bytes, w) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    let old = volume(&m, w);
    m.set_wall_axis(w, (0.0, 0.0), (3.0, 0.0)).unwrap();
    assert!(!m.old_figures() && m.take_refigured().is_some_and(|r| !r.changes.is_empty()));
    m.undo().unwrap();
    assert!(m.old_figures() && (volume(&m, w) - old).abs() < 1e-9);
}

/// Every table of `now` is as in `was`, rounding apart.
fn assert_tables(was: &crate::old_figures::Tables, now: &crate::old_figures::Tables) {
    for ((t, _, a), (_, _, b)) in was.iter().zip(now) {
        assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>(), "{t}");
        for (x, y) in a.values().zip(b.values()) {
            assert!(x.iter().zip(y).all(|(u, v)| super::same(u, v)), "{t}: {x:?} != {y:?}");
        }
    }
}

#[test]
fn undo_brings_back_every_table_of_walls_under_a_roof_and_a_slab() {
    let (mut m, b) = base();
    let at = |y: f64| WallSpec { a: (0.0, y), b: (10.0, y), level: b.lv[0], ..wall(&mut Rng(4), &b) };
    let under_roof = m.add_wall(&at(0.0)).unwrap();
    let under_slab = m.add_wall(&at(20.0)).unwrap();
    let ring = |y: f64| vec![(0.0, y), (10.0, y), (10.0, y + 6.0), (0.0, y + 6.0)];
    let roof = m
        .add_roof(&crate::RoofSpec {
            level: b.lv[0],
            slab_type: b.st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: crate::RoofKind::Footprint {
                ring: ring(0.0),
                slopes: vec![Some(30.0), None, Some(30.0), None],
                mansard: None,
            },
        })
        .unwrap();
    m.attach_wall_top(under_roof, roof).unwrap();
    let slab = m
        .add_slab(&SlabSpec { level: b.lv[1], slab_type: b.st, offset: 0.0, outer: ring(19.0), holes: vec![] })
        .unwrap();
    m.attach_wall_to_slab(under_slab, crate::WallSide::Top, slab).unwrap();
    let follower = m.add_wall(&at(23.0)).unwrap();
    m.attach_wall_to_slab(follower, crate::WallSide::Top, slab).unwrap();
    // a top still in step with its slab would give the recompute nothing to move
    let lost = m.sql().execute("UPDATE wall SET top_profile=NULL WHERE id=?1 AND top_profile IS NOT NULL", [follower]);
    assert_eq!(lost.unwrap(), 1);
    // other rules: walls that did not follow, another volume, no mark
    m.sql().execute_batch("UPDATE wall SET height=height+0.5; UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    let bytes = m.to_bytes().unwrap();
    for edit in [false, true] {
        let mut m = Model::from_bytes(&bytes).unwrap();
        let was = crate::old_figures::tables(m.sql()).unwrap();
        if edit {
            m.set_wall_axis(under_slab, (0.0, 20.0), (8.0, 20.0)).unwrap();
        } else {
            m.recalculate().unwrap();
        }
        assert!(m.take_refigured().is_some_and(|r| r.moved.contains(&("wall".to_string(), follower))));
        m.undo().unwrap();
        assert!(m.old_figures());
        assert_tables(&was, &crate::old_figures::tables(m.sql()).unwrap());
    }
}

#[test]
fn an_edit_while_old_figures_are_checked_stays_partial() {
    let (mut m, b) = base();
    let at = |y: f64| WallSpec { a: (0.0, y), b: (10.0, y), ..wall(&mut Rng(4), &b) };
    // a step on a file just opened rewrites the whole storey it touches
    let w: Vec<i64> = (0..3).map(|i| m.add_wall(&WallSpec { level: b.lv[i / 2], ..at(20.0 * i as f64) }).unwrap()).collect();
    m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let far = |m: &Model| -> f64 {
        m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w[2]], |r| r.get(0)).unwrap()
    };
    let before = far(&m);
    m.derived_checking();
    m.set_wall_axis(w[0], (0.0, 0.0), (8.0, 0.0)).unwrap();
    assert_eq!(far(&m), before);
    assert!(m.old_figures());
    m.derived_checked(true);
    assert!(!m.old_figures());
}

#[test]
fn undo_of_old_figures_holds_after_edits_in_between() {
    let (mut m, b) = base();
    let at = |y: f64| WallSpec { a: (0.0, y), b: (10.0, y), ..wall(&mut Rng(4), &b) };
    let w: Vec<i64> = (0..3).map(|i| m.add_wall(&at(20.0 * i as f64)).unwrap()).collect();
    m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    let bytes = m.to_bytes().unwrap();
    for at_once in [false, true] {
        let mut m = Model::from_bytes(&bytes).unwrap();
        let was = crate::old_figures::tables(m.sql()).unwrap();
        let top: i64 = m.sql().query_row("SELECT COALESCE(MAX(seq), 0) FROM op", [], |r| r.get(0)).unwrap();
        for (i, len) in [(0, 8.0), (1, 7.0), (0, 6.0)] {
            m.set_wall_axis(w[i], (0.0, 20.0 * i as f64), (len, 20.0 * i as f64)).unwrap();
        }
        if at_once {
            m.rollback_to(top).unwrap();
        } else {
            for _ in 0..3 {
                m.undo().unwrap();
            }
        }
        assert!(m.old_figures());
        assert_tables(&was, &crate::old_figures::tables(m.sql()).unwrap());
    }
}

#[test]
fn the_undo_of_a_recalculation_does_not_repeat_its_statement_for_every_row() {
    let (mut m, b) = base();
    let w: Vec<WallSpec> = (0..600)
        .map(|i| {
            let (x, y) = ((i % 30) as f64 * 10.0, (i / 30) as f64 * 10.0);
            WallSpec { a: (x, y), b: (x + 6.0, y), level: b.lv[0], ..wall(&mut Rng(4), &b) }
        })
        .collect();
    m.add_walls(&w).unwrap();
    m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let was = crate::old_figures::tables(m.sql()).unwrap();
    m.recalculate().unwrap();
    let inv: String = m.sql().query_row("SELECT inv FROM op ORDER BY seq DESC LIMIT 1", [], |r| r.get(0)).unwrap();
    let rows: i64 = m.sql().query_row("SELECT count(*) FROM wall_qty", [], |r| r.get(0)).unwrap();
    let said = inv.matches("INSERT INTO \\\"wall_qty\\\"").count() as i64;
    assert!(rows >= 600 && said >= 1 && said <= rows / 500 + 1, "{said} statements for {rows} rows");
    m.undo().unwrap();
    assert_tables(&was, &crate::old_figures::tables(m.sql()).unwrap());
}

#[test]
fn an_edit_during_the_check_with_the_index_from_the_worker_leaves_its_storey_alone() {
    let (mut m, b) = base();
    let at = |y: f64| WallSpec { a: (0.0, y), b: (10.0, y), level: b.lv[0], ..wall(&mut Rng(4), &b) };
    let w: Vec<i64> = (0..3).map(|i| m.add_wall(&at(20.0 * i as f64)).unwrap()).collect();
    m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    m.derived_checking();
    let mut warm = None;
    let current = m.worker_copy().unwrap().derived_current(&mut || true, &mut |w| warm = Some(w)).unwrap();
    assert!(!current);
    m.adopt_warm(warm.unwrap());
    let (near, far) = (volume(&m, w[0]), volume(&m, w[2]));
    m.set_wall_axis(w[0], (0.0, 0.0), (8.0, 0.0)).unwrap();
    assert!(volume(&m, w[0]) != near);
    assert_eq!(volume(&m, w[2]), far, "a wall that nothing touched keeps its stored figure");
}

#[test]
fn undo_of_an_edit_made_while_old_figures_are_checked_brings_them_back() {
    let (mut m, b) = base();
    let at = |y: f64| WallSpec { a: (0.0, y), b: (10.0, y), ..wall(&mut Rng(4), &b) };
    let w: Vec<i64> = (0..3).map(|i| m.add_wall(&WallSpec { level: b.lv[i / 2], ..at(20.0 * i as f64) }).unwrap()).collect();
    m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    let was = crate::old_figures::tables(m.sql()).unwrap();
    m.derived_checking();
    m.set_wall_axis(w[0], (0.0, 0.0), (8.0, 0.0)).unwrap();
    m.set_wall_axis(w[1], (0.0, 20.0), (7.0, 20.0)).unwrap();
    m.undo().unwrap();
    m.undo().unwrap();
    assert!(m.old_figures());
    assert_tables(&was, &crate::old_figures::tables(m.sql()).unwrap());
}

#[test]
fn the_answer_of_the_check_still_counts_after_an_undo_during_it() {
    let (bytes, w) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    m.derived_checking();
    let mut warm = None;
    m.derived_copy().unwrap().derived_current(&mut || true, &mut |i| warm = Some(i)).unwrap();
    m.set_wall_axis(w, (0.0, 0.0), (8.0, 0.0)).unwrap();
    m.set_wall_axis(w, (0.0, 0.0), (7.0, 0.0)).unwrap();
    m.undo().unwrap();
    assert!(m.old_figures() && m.derived_awaits());
    m.adopt_warm(warm.unwrap());
    assert!(m.derived_unknown(), "the wall is not where the worker's index has it");
    m.derived_checked(true);
    assert!(!m.derived_unknown() && !m.old_figures());
}

#[test]
fn the_answer_of_the_check_does_not_cover_figures_from_before_the_file() {
    let (bytes, _) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    m.recalculate().unwrap();
    m.sql().execute_batch("PRAGMA user_version=0").unwrap();
    let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
    m.derived_checking();
    let _copy = m.derived_copy().unwrap();
    m.undo().unwrap();
    m.derived_checked(true);
    assert!(m.old_figures(), "the worker compared other figures than these");
}

#[test]
fn an_edit_made_before_the_copy_and_undone_after_it_is_not_covered_by_the_check() {
    let (bytes, w) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    m.derived_checking();
    m.set_wall_axis(w, (0.0, 0.0), (8.0, 0.0)).unwrap();
    m.undo().unwrap();
    assert!(m.derived_awaits(), "nothing was copied yet");
    m.set_wall_axis(w, (0.0, 0.0), (7.0, 0.0)).unwrap();
    let _copy = m.derived_copy().unwrap();
    m.undo().unwrap();
    m.derived_checked(true);
    assert!(m.old_figures(), "the worker compared the edited model");
}

#[test]
fn undo_of_a_note_on_old_figures_computes_nothing() {
    let (bytes, w) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    let was = crate::old_figures::tables(m.sql()).unwrap();
    let top: i64 = m.sql().query_row("SELECT COALESCE(MAX(seq), 0) FROM op", [], |r| r.get(0)).unwrap();
    let layer = m.add_layer("notes", 7, "CONTINUOUS", 0.25).unwrap();
    m.add_text(layer, None, (0.0, 0.0), 2.5, 0.0, "note").unwrap();
    m.undo().unwrap();
    assert!(m.old_figures());
    m.rollback_to(top).unwrap();
    assert!(m.old_figures() && volume(&m, w) > 0.0);
    assert_tables(&was, &crate::old_figures::tables(m.sql()).unwrap());
}

#[test]
fn a_rollback_over_held_edits_keeps_old_figures() {
    let (bytes, w) = old_project();
    let mut m = Model::from_bytes(&bytes).unwrap();
    let was = crate::old_figures::tables(m.sql()).unwrap();
    let top: i64 = m.sql().query_row("SELECT COALESCE(MAX(seq), 0) FROM op", [], |r| r.get(0)).unwrap();
    m.hold_derived();
    m.set_wall_axis(w, (0.0, 0.0), (8.0, 0.0)).unwrap();
    m.set_wall_axis(w, (0.0, 0.0), (7.0, 0.0)).unwrap();
    m.settle_derived().unwrap();
    m.rollback_to(top).unwrap();
    assert!(m.old_figures());
    assert_tables(&was, &crate::old_figures::tables(m.sql()).unwrap());
}

#[test]
fn old_figures_are_fresh_or_as_stored_after_any_edits_undos_and_crashes() {
    for seed in 1..=8u64 {
        let mut r = Rng(seed * 7919);
        let (mut m, b) = base();
        let at = |y: f64, len: f64| WallSpec { a: (0.0, y), b: (len, y), ..wall(&mut Rng(4), &b) };
        let w: Vec<i64> = (0..3).map(|i| m.add_wall(&at(20.0 * i as f64, 10.0)).unwrap()).collect();
        let layer = m.add_layer("notes", 7, "CONTINUOUS", 0.25).unwrap();
        m.sql().execute_batch("UPDATE wall_qty SET volume=volume+1; PRAGMA user_version=0").unwrap();
        let mut m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
        let top = |m: &Model| -> i64 { m.sql().query_row("SELECT COALESCE(MAX(seq), 0) FROM op", [], |r| r.get(0)).unwrap() };
        let first = top(&m);
        let mut stored = std::collections::BTreeMap::from([(first, snapshot(m.sql()).unwrap())]);
        // edits that an undo took back, to be made again
        let mut undone: Vec<(usize, f64)> = vec![];
        let edit = |m: &mut Model, (i, len): (usize, f64)| m.set_wall_axis(w[i], (0.0, 20.0 * i as f64), (len, 20.0 * i as f64)).unwrap();
        let mut said = vec![];
        for step in 0..20 {
            let what = r.below(8);
            said.push(what);
            let pick = (r.below(3), r.f(4.0, 9.0));
            match what {
                0 => edit(&mut m, pick),
                1 => {
                    m.add_text(layer, None, (0.0, 0.0), 2.5, 0.0, "note").unwrap();
                }
                2 => {
                    m.hold_derived();
                    for i in 0..2 {
                        edit(&mut m, ((pick.0 + i) % 3, pick.1));
                        stored.insert(top(&m), snapshot(m.sql()).unwrap());
                    }
                    m.settle_derived().unwrap();
                }
                3 if top(&m) > first => {
                    m.undo().unwrap();
                    undone.push(pick);
                }
                4 => {
                    let to: Vec<i64> = stored.range(..top(&m)).map(|x| *x.0).collect();
                    if !to.is_empty() {
                        m.rollback_to(to[r.below(to.len())]).unwrap();
                    }
                }
                5 => {
                    if let Some(again) = undone.pop() {
                        edit(&mut m, again);
                    }
                }
                6 => m.derived_checking(),
                // the program stops inside a held run and the file is opened again
                7 => {
                    m.hold_derived();
                    edit(&mut m, pick);
                    m = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
                }
                _ => {}
            }
            let now = snapshot(m.sql()).unwrap();
            // a step taken is what it stored; after one is taken back the figures are judged
            let kept = stored.get(&top(&m)).is_some_and(|s| diff(&now, s).is_none());
            if matches!(what, 3 | 4) && !kept {
                let mut full = Model::from_bytes(&m.to_bytes().unwrap()).unwrap();
                full.recalculate().unwrap();
                let off = diff(&now, &snapshot(full.sql()).unwrap());
                assert!(off.is_none(), "seed {seed} step {step} {said:?}: {off:?}");
            }
            if matches!(what, 0 | 1 | 2 | 5 | 7) {
                stored.insert(top(&m), now);
            }
        }
    }
}

/// Not a check: what an edit made while old figures are checked adds on the window's thread
/// (the tables read before the step and compared after it), by the number of walls.
/// `--nocapture` shows the lines; 16 ms is one frame at 60 Hz.
#[test]
fn print_the_cost_of_the_table_snapshot_by_size() {
    let mut felt = None;
    for n in [100usize, 500, 2000, 8000] {
        let (mut m, b) = base();
        let w: Vec<WallSpec> = (0..n)
            .map(|i| {
                let (x, y) = ((i % 100) as f64 * 10.0, (i / 100) as f64 * 10.0);
                WallSpec { a: (x, y), b: (x + 6.0, y), level: b.lv[0], ..wall(&mut Rng(4), &b) }
            })
            .collect();
        m.add_walls(&w).unwrap();
        let t = std::time::Instant::now();
        let was = crate::old_figures::tables(m.sql()).unwrap();
        let _ = crate::old_figures::back_to(m.sql(), &was).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!("table snapshot: {n} walls, {ms:.1} ms");
        felt = felt.or((ms > 16.0).then_some(n));
    }
    println!("table snapshot: over one frame from {felt:?} walls");
}

/// Columns, ring beams and diagonal braces: foot plates, pinned ends and gussets.
fn joints() -> (Model, Vec<crate::SteelConnSpec>) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let pipe = |d: f64, t: f64| ddc_geom::member::Shape::Pipe { d, t };
    let col = m.add_member_type("CHS 168x8", &pipe(0.1683, 0.008), "S355").unwrap();
    let ring = m
        .add_member_type("IPE 200", &ddc_geom::member::Shape::I { h: 0.2, b: 0.1, tw: 0.0056, tf: 0.0085 }, "S355")
        .unwrap();
    let diag = m.add_member_type("CHS 76x4", &pipe(0.0761, 0.004), "S355").unwrap();
    let at = [(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)];
    let cols: Vec<ColumnSpec> = at
        .iter()
        .map(|&at| ColumnSpec {
            level: lv,
            top_level: None,
            member_type: col,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: 3.2,
            rotation: 0.0,
            top_at: None,
        })
        .collect();
    m.add_columns(&cols).unwrap();
    let beams: Vec<BeamSpec> = (0..4)
        .map(|i| {
            let (a, b) = (at[i], at[(i + 1) % 4]);
            BeamSpec {
                top_level: None,
                level: lv,
                member_type: ring,
                a: (a.0, a.1, 2.4),
                b: (b.0, b.1, 2.4),
                bulge: 0.0,
                yjust: Default::default(),
                zjust: Default::default(),
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::None,
                join_end: BeamJoin::None,
            }
        })
        .collect();
    m.add_beams(&beams).unwrap();
    let braces: Vec<crate::BraceSpec> = (0..4)
        .map(|i| {
            let (a, b) = (at[i], at[(i + 1) % 4]);
            crate::BraceSpec { level: lv, member_type: diag, a: (a.0, a.1, 0.3), b: (b.0, b.1, 2.0), start: None, end: None, rotation: 0.0 }
        })
        .collect();
    m.add_braces(&braces).unwrap();
    let specs = m.steel_conn_candidates(None, None).unwrap();
    assert!(specs.len() > 6, "{specs:?}");
    (m, specs)
}

fn rows_as_text(m: &Model, table: &str) -> Vec<String> {
    let mut st = m.db.prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2")).unwrap();
    let n = st.column_count();
    st.query_map([], |r| {
        Ok((0..n).map(|i| format!("{:?}|", r.get::<_, rusqlite::types::Value>(i))).collect::<String>())
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn a_batch_of_connections_too_long_to_list_regenerates_in_part() {
    set_verify(true);
    let batch = |few: bool| {
        let (mut m, specs) = joints();
        if few {
            crate::changes::COALESCE_AT.with(|c| c.set(2));
        }
        let (partial, full) = stats();
        // the batch and its recompute are one undo step, as the app makes it
        let (ids, _) = m
            .step(|m| {
                m.hold_derived();
                let ids = m.add_steel_conns(&specs)?;
                m.settle_derived()?;
                Ok(ids)
            })
            .unwrap();
        assert_eq!(stats(), (partial + 1, full), "added");
        crate::changes::COALESCE_AT.with(|c| c.set(1 << 12));
        let rows: Vec<_> = ["steel_conn", "steel_conn_part", "solid", "solid_qty", "struct_issue"]
            .iter()
            .map(|t| rows_as_text(&m, t))
            .collect();
        assert!(!ids.is_empty() && !rows[2].is_empty());
        // one undo step takes the batch back, derived tables as a full recompute has them
        m.undo().unwrap();
        assert!(rows_as_text(&m, "steel_conn").is_empty() && rows_as_text(&m, "solid").is_empty());
        rows
    };
    assert_eq!(batch(true), batch(false));
    set_verify(false);
}
