// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clipboard and group properties: paste + undo restore the exact previous hash, repeated paste
//! leaves no dangling references, and the integrity check is clean after every step.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ddc_model::{
    BeamJoin, BeamSpec, CeilingSpec, Clip, ClipText, ColumnSpec, DimKind, DimRef, DimSpec, Edit,
    Form, GridSpec, LayerSpec, MassSpec, Model, OpeningSpec, PasteOpts, PlaceLevel, RoofKind,
    RoofSpec, SlabSpec, Target, WallSpec, CLIP_TEXT_MAX, JOIN_PAIRS_MAX,
};
use rusqlite::types::Value;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * ((self.next() % 10_000) as f64 / 10_000.0)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

struct Base {
    l1: i64,
    l2: i64,
    l3: i64,
    wt: i64,
    st: i64,
    ct: i64,
    bt: i64,
}

fn base() -> (Model, Base) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let l3 = m.add_level("L3", 6.0).unwrap();
    let lay = |t| LayerSpec {
        material: "Concrete".into(),
        thickness: t,
    };
    let wt = m.add_wall_type("W", &[lay(0.2)]).unwrap();
    let st = m.add_slab_type("S", &[lay(0.2)]).unwrap();
    let ct = m.add_catalog_member_type("R 400x400").unwrap();
    let bt = m.add_catalog_member_type("IPE 300").unwrap();
    (
        m,
        Base {
            l1,
            l2,
            l3,
            wt,
            st,
            ct,
            bt,
        },
    )
}

fn dump(m: &Model) -> Vec<(String, Vec<String>)> {
    let db = m.sql();
    let mut st = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap();
    // caches and quantities are recomputed from the content, not part of it
    let tables: Vec<String> = st
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|x| x.unwrap())
        .filter(|n| n != "join_cache" && !n.ends_with("_qty"))
        .collect();
    let mut out = vec![];
    for t in tables {
        let mut v = vec![];
        let mut q = db
            .prepare(&format!("SELECT * FROM \"{t}\" ORDER BY {}", row_order(db, &t)))
            .unwrap();
        let n = q.column_count();
        let mut rows = q.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            let cells: Vec<String> = (0..n)
                .map(|i| format!("{:?}", r.get::<_, Value>(i).unwrap()))
                .collect();
            v.push(cells.join("|"));
        }
        out.push((t, v));
    }
    out
}

/// `rowid`, or every column in order for a WITHOUT ROWID table (it has no rowid to sort by).
fn row_order(db: &rusqlite::Connection, t: &str) -> String {
    let (keyed, n): (bool, i64) = db
        .query_row(
            "SELECT (SELECT sql LIKE '%WITHOUT ROWID%' FROM sqlite_master WHERE name=?1),
                    (SELECT count(*) FROM pragma_table_info(?1))",
            [t],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    if keyed {
        (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(",")
    } else {
        "rowid".into()
    }
}

fn content_hash(m: &Model) -> u64 {
    let mut h = DefaultHasher::new();
    dump(m).hash(&mut h);
    h.finish()
}

fn clean(m: &Model) {
    let bad = m.check_integrity().unwrap();
    assert!(bad.is_empty(), "{bad:?}");
}

fn count(m: &Model, t: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
        .unwrap()
}

fn wall(b: &Base, level: i64, a: (f64, f64), to: (f64, f64)) -> WallSpec {
    WallSpec {
        a,
        b: to,
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: b.wt,
        offset0: Some(0.0),
    }
}

fn door(along: f64) -> OpeningSpec {
    OpeningSpec {
        along,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    }
}

fn square(x: f64, y: f64, w: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + w), (x, y + w)]
}

fn column(b: &Base, at: (f64, f64)) -> ColumnSpec {
    ColumnSpec {
        level: b.l1,
        top_level: Some(b.l2),
        member_type: b.ct,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    }
}

fn beam(b: &Base, a: (f64, f64), to: (f64, f64)) -> BeamSpec {
    BeamSpec {
        top_level: None,
        level: b.l2,
        member_type: b.bt,
        a: (a.0, a.1, 0.0),
        b: (to.0, to.1, 0.0),
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    }
}

/// A random model and a random selection from it.
fn random_model(r: &mut Rng) -> (Model, Base, Vec<(&'static str, i64)>) {
    let (mut m, b) = base();
    let mut sel = vec![];
    for i in 0..(2 + r.below(4)) {
        let y = i as f64 * 6.0;
        let len = r.f(4.0, 9.0);
        let w = m.add_wall(&wall(&b, b.l1, (0.0, y), (len, y))).unwrap();
        for k in 0..r.below(3) {
            m.add_opening(w, &door(0.3 + k as f64 * 1.3)).unwrap();
        }
        if r.below(2) == 0 {
            sel.push(("wall", w));
        }
    }
    for i in 0..r.below(3) {
        let s = m
            .add_slab(&SlabSpec {
                level: b.l1,
                slab_type: b.st,
                offset: 0.0,
                outer: square(30.0 + i as f64 * 8.0, 0.0, r.f(3.0, 6.0)),
                holes: vec![],
            })
            .unwrap();
        if r.below(2) == 0 {
            sel.push(("slab", s));
        }
    }
    for i in 0..r.below(3) {
        let c = m.add_column(&column(&b, (-5.0, i as f64 * 3.0))).unwrap();
        if r.below(2) == 0 {
            sel.push(("col", c));
        }
    }
    for i in 0..r.below(3) {
        let y = -5.0 - i as f64 * 2.0;
        let x = m.add_beam(&beam(&b, (0.0, y), (r.f(2.0, 6.0), y))).unwrap();
        if r.below(2) == 0 {
            sel.push(("beam", x));
        }
    }
    if r.below(2) == 0 {
        let c = m
            .add_ceiling(&CeilingSpec {
                level: b.l1,
                slab_type: b.st,
                height: 2.5,
                outer: square(70.0, 0.0, r.f(3.0, 6.0)),
                holes: vec![],
            })
            .unwrap();
        sel.push(("ceiling", c));
    }
    if r.below(2) == 0 {
        let x = m
            .add_roof(&RoofSpec {
                level: b.l2,
                slab_type: b.st,
                offset: 0.0,
                overhang: r.f(0.0, 0.5),
                fascia: 0.0,
                kind: RoofKind::Footprint {
                    ring: square(90.0, 0.0, r.f(4.0, 7.0)),
                    slopes: vec![Some(0.5), None, Some(0.5), None],
                    mansard: None,
                },
            })
            .unwrap();
        sel.push(("roof", x));
    }
    if sel.is_empty() {
        let w = m
            .add_wall(&wall(&b, b.l1, (-20.0, 0.0), (-15.0, 0.0)))
            .unwrap();
        sel.push(("wall", w));
    }
    (m, b, sel)
}

#[test]
fn paste_then_undo_restores_the_exact_hash() {
    for seed in 1..=24u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (mut m, b, sel) = random_model(&mut r);
        let clip = m.clip_copy(&sel).unwrap();
        let before = content_hash(&m);
        let o = PasteOpts {
            dx: r.f(-40.0, 40.0),
            dy: r.f(40.0, 80.0),
            level: PlaceLevel::Base(if r.below(2) == 0 { b.l1 } else { b.l2 }),
        };
        let rep = m.clip_paste(&clip, &o).unwrap();
        assert!(!rep.created.is_empty(), "seed {seed}");
        clean(&m);
        m.undo().unwrap();
        assert_eq!(before, content_hash(&m), "seed {seed}");
        clean(&m);
    }
}

#[test]
fn copy_writes_nothing_to_the_model() {
    let (m, b) = {
        let (mut m, b) = base();
        m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (5.0, 0.0))).unwrap();
        (m, b)
    };
    let _ = b;
    let before = content_hash(&m);
    m.clip_copy(&[("wall", 1)]).unwrap();
    assert_eq!(before, content_hash(&m));
}

#[test]
fn paste_twice_leaves_no_dangling_references() {
    for seed in 1..=12u64 {
        let mut r = Rng(seed.wrapping_mul(0xD134_2543_DE82_EF95) | 1);
        let (mut m, b, sel) = random_model(&mut r);
        let clip = m.clip_copy(&sel).unwrap();
        for k in 1..=2 {
            let o = PasteOpts {
                dx: 0.0,
                dy: 100.0 * k as f64,
                level: PlaceLevel::Base(b.l1),
            };
            m.clip_paste(&clip, &o).unwrap();
            clean(&m);
        }
        let dangling: i64 = m
            .sql()
            .query_row(
                "SELECT count(*) FROM opening WHERE wall NOT IN (SELECT id FROM wall)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dangling, 0);
    }
}

#[test]
fn host_and_its_openings_travel_together() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    m.add_opening(w, &door(1.0)).unwrap();
    m.add_opening(w, &door(4.0)).unwrap();
    let clip = m.clip_copy(&[("wall", w)]).unwrap();
    let rep = m
        .clip_paste(
            &clip,
            &PasteOpts {
                dx: 0.0,
                dy: 5.0,
                level: PlaceLevel::Base(b.l1),
            },
        )
        .unwrap();
    let new = rep.created[0].1;
    assert_ne!(new, w);
    let n: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM opening WHERE wall=?1", [new], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n, 2);
    let y: f64 = m
        .sql()
        .query_row("SELECT ay FROM wall WHERE id=?1", [new], |r| r.get(0))
        .unwrap();
    assert!((y - 5.0).abs() < 1e-9);
}

#[test]
fn lone_opening_finds_a_new_host() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let other = m.add_wall(&wall(&b, b.l1, (0.0, 5.0), (8.0, 5.0))).unwrap();
    let o = m.add_opening(w, &door(1.0)).unwrap();
    let clip = m.clip_copy(&[("opening", o)]).unwrap();
    m.clip_paste(
        &clip,
        &PasteOpts {
            dx: 0.0,
            dy: 5.0,
            level: PlaceLevel::Base(b.l1),
        },
    )
    .unwrap();
    let n: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM opening WHERE wall=?1", [other], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n, 1);
    clean(&m);
    // an opening is not placed onto itself at the same position
    let same = PasteOpts {
        dx: 0.0,
        dy: 0.0,
        level: PlaceLevel::Same,
    };
    assert!(m.clip_paste(&clip, &same).is_err());
    clean(&m);
}

#[test]
fn paste_to_levels_is_one_undo_step() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    m.add_opening(w, &door(1.0)).unwrap();
    m.add_slab(&SlabSpec {
        level: b.l1,
        slab_type: b.st,
        offset: 0.0,
        outer: square(0.0, 0.0, 6.0),
        holes: vec![],
    })
    .unwrap();
    let clip = m.clip_copy(&[("wall", w), ("slab", 1)]).unwrap();
    let before = content_hash(&m);
    m.clip_paste_levels(&clip, &[b.l2, b.l3]).unwrap();
    assert_eq!(count(&m, "wall"), 3);
    assert_eq!(count(&m, "opening"), 3);
    assert_eq!(count(&m, "slab"), 3);
    let at_top: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM wall WHERE level=?1", [b.l3], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(at_top, 1);
    clean(&m);
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
}

#[test]
fn paste_aligned_keeps_coordinates() {
    let (mut m, b) = base();
    let c = m.add_column(&column(&b, (3.0, 4.0))).unwrap();
    let clip = m.clip_copy(&[("col", c)]).unwrap();
    let rep = m
        .clip_paste(
            &clip,
            &PasteOpts {
                dx: 0.0,
                dy: 0.0,
                level: PlaceLevel::Same,
            },
        )
        .unwrap();
    let id = rep.created[0].1;
    let (x, y, l): (f64, f64, i64) = m
        .sql()
        .query_row("SELECT x,y,level FROM col WHERE id=?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!((x, y, l), (3.0, 4.0, b.l1));
    clean(&m);
}

#[test]
fn clipboard_text_round_trips_between_projects() {
    let (mut a, ba) = base();
    let w = a
        .add_wall(&wall(&ba, ba.l1, (0.0, 0.0), (6.0, 0.0)))
        .unwrap();
    a.add_opening(w, &door(1.0)).unwrap();
    let lay = LayerSpec {
        material: "Brick".into(),
        thickness: 0.3,
    };
    let special = a.add_wall_type("Only in A", &[lay]).unwrap();
    let w2 = a
        .add_wall(&WallSpec {
            wall_type: special,
            ..wall(&ba, ba.l2, (0.0, 3.0), (6.0, 3.0))
        })
        .unwrap();
    let clip = a.clip_copy(&[("wall", w), ("wall", w2)]).unwrap();
    let text = clip.to_text();
    let back = ddc_model::Clip::from_text(&text).unwrap();
    assert_eq!(back, clip);

    // a different model: different ids, no type and no second level
    let mut b = Model::open(":memory:").unwrap();
    b.add_level("Ground", 0.0).unwrap();
    let before = content_hash(&b);
    let o = PasteOpts {
        dx: 0.0,
        dy: 0.0,
        level: PlaceLevel::Same,
    };
    b.clip_paste(&back, &o).unwrap();
    clean(&b);
    assert_eq!(count(&b, "wall"), 2);
    assert_eq!(count(&b, "opening"), 1);
    let (tn, lv): (String, f64) = b
        .sql()
        .query_row(
            "SELECT t.name,l.elevation FROM wall w JOIN wall_type t ON t.id=w.wtype JOIN level l ON l.id=w.level \
             ORDER BY w.id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(tn, "Only in A");
    assert!((lv - 3.0).abs() < 1e-9);
    b.undo().unwrap();
    assert_eq!(before, content_hash(&b));
    assert!(ddc_model::Clip::from_text("just text").is_none());
}

#[test]
fn cut_is_one_undo_step() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    m.add_opening(w, &door(1.0)).unwrap();
    let c = m.add_column(&column(&b, (10.0, 0.0))).unwrap();
    let before = content_hash(&m);
    let clip = m.clip_cut(&[("wall", w), ("col", c)]).unwrap();
    assert_eq!(count(&m, "wall"), 0);
    assert_eq!(count(&m, "col"), 0);
    clean(&m);
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
    assert!(!clip.is_empty());
}

#[test]
fn match_properties_copies_type_not_geometry() {
    let (mut m, b) = base();
    let lay = LayerSpec {
        material: "Brick".into(),
        thickness: 0.4,
    };
    let thick = m.add_wall_type("Thick", &[lay]).unwrap();
    let sample = m
        .add_wall(&WallSpec {
            wall_type: thick,
            height: 4.0,
            ..wall(&b, b.l1, (0.0, 0.0), (5.0, 0.0))
        })
        .unwrap();
    let t = m.add_wall(&wall(&b, b.l1, (0.0, 3.0), (5.0, 3.0))).unwrap();
    let before = content_hash(&m);
    assert_eq!(
        m.match_properties(("wall", sample), &[("wall", t)])
            .unwrap(),
        1
    );
    let (ty, h, ay): (i64, f64, f64) = m
        .sql()
        .query_row("SELECT wtype,height,ay FROM wall WHERE id=?1", [t], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!((ty, h, ay), (thick, 4.0, 3.0));
    clean(&m);
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
    assert!(m.match_properties(("wall", sample), &[("col", 1)]).is_err());
}

#[test]
fn pin_blocks_moves_and_deletes_until_unpinned() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (5.0, 0.0))).unwrap();
    let s = m
        .add_slab(&SlabSpec {
            level: b.l1,
            slab_type: b.st,
            offset: 0.0,
            outer: square(0.0, 5.0, 4.0),
            holes: vec![],
        })
        .unwrap();
    m.pin(&[("wall", w), ("slab", s)]).unwrap();
    assert!(m.is_pinned("wall", w).unwrap());
    let pinned = content_hash(&m);
    assert!(m.move_elements(&[Target::Wall(w)], (1.0, 0.0)).is_err());
    assert!(m.move_elements(&[Target::Slab(s)], (1.0, 0.0)).is_err());
    assert!(m.delete_walls(&[w]).is_err());
    assert_eq!(pinned, content_hash(&m));
    clean(&m);
    m.unpin(&[("wall", w), ("slab", s)]).unwrap();
    m.move_elements(&[Target::Wall(w)], (1.0, 0.0)).unwrap();
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(pinned, content_hash(&m));
    m.undo().unwrap();
    assert!(!m.is_pinned("wall", w).unwrap());
    clean(&m);
}

fn apartment(m: &mut Model, b: &Base) -> Vec<(&'static str, i64)> {
    let w = m.add_wall(&wall(b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    m.add_opening(w, &door(1.0)).unwrap();
    let c = m.add_column(&column(b, (6.0, 2.0))).unwrap();
    vec![("wall", w), ("col", c)]
}

#[test]
fn group_edit_updates_every_instance_and_keeps_attached_detail() {
    let (mut m, b) = base();
    let items = apartment(&mut m, &b);
    let (g, first) = m.group_create("Apartment", &items).unwrap();
    assert_eq!(m.groups().unwrap()[0].instances, 1);
    let second = m.group_place(g, b.l1, 3.0, 21.0).unwrap();
    clean(&m);
    let second_walls: Vec<i64> = m
        .group_members(second)
        .unwrap()
        .into_iter()
        .filter(|x| x.0 == "wall")
        .map(|x| x.1)
        .collect();
    assert_eq!(second_walls.len(), 1);
    let sw = second_walls[0];
    // size of the second instance: an attached detail, not part of the definition
    let dim = m
        .add_dim(&DimSpec {
            level: b.l1,
            kind: DimKind::Linear,
            refs: vec![
                DimRef::WallEnd {
                    wall: sw,
                    face: 0,
                    end: 0,
                },
                DimRef::WallEnd {
                    wall: sw,
                    face: 0,
                    end: 1,
                },
            ],
            dir: (1.0, 0.0),
            side: 1.0,
            offset: 1.0,
            tier: 0,
            auto: false,
        })
        .unwrap();
    // edit of the first instance: a new opening and a taller wall
    let fw = items[0].1;
    let new_op = m.add_opening(fw, &door(3.0)).unwrap();
    m.sql()
        .execute("UPDATE wall SET height=4.5 WHERE id=?1", [fw])
        .unwrap();
    let before = content_hash(&m);
    let before_dump = dump(&m);
    m.group_finish_edit(first, &[("opening", new_op)], &[])
        .unwrap();
    clean(&m);
    let (h, n): (f64, i64) = m
        .sql()
        .query_row(
            "SELECT height,(SELECT count(*) FROM opening WHERE wall=wall.id) FROM wall WHERE id=?1",
            [sw],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(h, 4.5, "same wall id, new height");
    assert_eq!(n, 2, "new opening reached the other instance");
    let d: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM dim WHERE id=?1", [dim], |r| r.get(0))
        .unwrap();
    assert_eq!(d, 1, "attached dimension stays");
    m.undo().unwrap();
    if before != content_hash(&m) {
        let now = dump(&m);
        for (a, b) in before_dump.iter().zip(&now) {
            if a != b {
                eprintln!(
                    "DIFF table {}: before {:?} now {:?}",
                    a.0,
                    a.1.iter().filter(|x| !b.1.contains(x)).collect::<Vec<_>>(),
                    b.1.iter().filter(|x| !a.1.contains(x)).collect::<Vec<_>>()
                );
            }
        }
        panic!("hash");
    }
    clean(&m);
}

#[test]
fn group_keeps_a_moved_instance_in_place_on_edit() {
    let (mut m, b) = base();
    let items = apartment(&mut m, &b);
    let (g, first) = m.group_create("Flat", &items).unwrap();
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let targets: Vec<Target> = m
        .group_members(second)
        .unwrap()
        .into_iter()
        .filter_map(|x| match x.0.as_str() {
            "wall" => Some(Target::Wall(x.1)),
            "col" => Some(Target::Column(x.1)),
            _ => None,
        })
        .collect();
    let wall_id = m
        .group_members(second)
        .unwrap()
        .into_iter()
        .find(|x| x.0 == "wall")
        .unwrap()
        .1;
    m.move_elements(&targets, (2.0, 1.0)).unwrap();
    let was: f64 = m
        .sql()
        .query_row("SELECT ax FROM wall WHERE id=?1", [wall_id], |r| r.get(0))
        .unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    let now: f64 = m
        .sql()
        .query_row("SELECT ax FROM wall WHERE id=?1", [wall_id], |r| r.get(0))
        .unwrap();
    assert!((was - now).abs() < 1e-6, "{was} {now}");
    clean(&m);
}

#[test]
fn group_place_undo_ungroup_and_delete() {
    let (mut m, b) = base();
    let items = apartment(&mut m, &b);
    let (g, first) = m.group_create("Unit", &items).unwrap();
    let before = content_hash(&m);
    let inst = m.group_place(g, b.l2, 0.0, 40.0).unwrap();
    clean(&m);
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
    m.group_ungroup(first).unwrap();
    assert_eq!(count(&m, "group_inst"), 0);
    assert_eq!(count(&m, "wall"), 1, "elements stay");
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
    // deleting a member removes it from the instance in the same journal entry
    let wall_id = items[0].1;
    let col_id = items[1].1;
    m.delete_items("wall_del", &[("wall", wall_id), ("col", col_id)])
        .unwrap();
    assert_eq!(count(&m, "group_inst"), 0);
    clean(&m);
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
    assert!(m.group_delete(g).is_err());
    let _ = inst;
}

#[test]
fn copying_a_whole_instance_creates_a_new_instance() {
    let (mut m, b) = base();
    let items = apartment(&mut m, &b);
    let (_, first) = m.group_create("Copied", &items).unwrap();
    let members = m.group_members(first).unwrap();
    let list: Vec<(&str, i64)> = members.iter().map(|x| (x.0.as_str(), x.1)).collect();
    let clip = m.clip_copy(&list).unwrap();
    assert_eq!(clip.instances.len(), 1);
    m.clip_paste(
        &clip,
        &PasteOpts {
            dx: 0.0,
            dy: 25.0,
            level: PlaceLevel::Base(b.l1),
        },
    )
    .unwrap();
    assert_eq!(count(&m, "group_inst"), 2);
    assert_eq!(count(&m, "el_group"), 1);
    clean(&m);
}

#[test]
fn a_group_definition_is_the_same_in_a_copy_of_the_model_and_foreign_in_another() {
    let def = |m: &Model| -> String {
        m.sql().query_row("SELECT def FROM el_group", [], |r| r.get(0)).unwrap()
    };
    // two in-memory models stand for the model and the assistant's draft copy of it
    let (mut a, ba) = base();
    let (mut b, bb) = base();
    let items_a = apartment(&mut a, &ba);
    let items_b = apartment(&mut b, &bb);
    let (_, first) = a.group_create("Unit", &items_a).unwrap();
    b.group_create("Unit", &items_b).unwrap();
    assert_eq!(def(&a), def(&b), "the definition names no file or connection");

    // an instance pasted into another model brings its definition marked as from the source
    let (mut other, bo) = base();
    other.add_wall(&wall(&bo, bo.l1, (50.0, 0.0), (55.0, 0.0))).unwrap();
    let members = a.group_members(first).unwrap();
    let list: Vec<(&str, i64)> = members.iter().map(|x| (x.0.as_str(), x.1)).collect();
    let clip = a.clip_copy(&list).unwrap();
    let pasted = PasteOpts { dx: 0.0, dy: 25.0, level: PlaceLevel::Base(bo.l1) };
    other.clip_paste(&clip, &pasted).unwrap();
    let there = Clip::from_text(&def(&other)).unwrap();
    assert_eq!(there.project, clip.project);
    assert_ne!(def(&other), def(&a));
    clean(&other);
}

#[test]
fn group_members_refuse_rotation() {
    let (mut m, b) = base();
    let items = apartment(&mut m, &b);
    m.group_create("Turn", &items).unwrap();
    assert!(m
        .rotate_elements(&[Target::Wall(items[0].1)], (0.0, 0.0), 1.0, false)
        .is_err());
    assert!(m
        .rotate_elements(&[Target::Wall(items[0].1)], (0.0, 0.0), 1.0, true)
        .is_ok());
    clean(&m);
}

#[test]
fn join_selected_is_one_step_and_respects_priority() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let c = m.add_column(&column(&b, (3.0, 0.0))).unwrap();
    let far = m.add_column(&column(&b, (50.0, 50.0))).unwrap();
    let before = content_hash(&m);
    let before_dump = dump(&m);
    let n = m
        .join_selected(&[("wall", w), ("col", c), ("col", far)])
        .unwrap();
    assert_eq!(n, 1, "only the intersecting pair");
    let joins = m.joins().unwrap();
    assert_eq!(joins[0].0, ("col".to_string(), c), "columns cut walls");
    clean(&m);
    m.switch_joins(&[("wall", w), ("col", c)]).unwrap();
    assert_eq!(m.joins().unwrap()[0].0, ("wall".to_string(), w));
    m.undo().unwrap();
    m.unjoin_selected(&[("wall", w), ("col", c)]).unwrap();
    assert!(m.joins().unwrap().is_empty());
    m.undo().unwrap();
    m.undo().unwrap();
    if before != content_hash(&m) {
        let now = dump(&m);
        for (a, b) in before_dump.iter().zip(&now) {
            if a != b {
                eprintln!(
                    "DIFF table {}: before {:?} now {:?}",
                    a.0,
                    a.1.iter().filter(|x| !b.1.contains(x)).collect::<Vec<_>>(),
                    b.1.iter().filter(|x| !a.1.contains(x)).collect::<Vec<_>>()
                );
            }
        }
        panic!("hash");
    }
}

/// 30 storeys of 34 columns on a slab: 1020 columns. A column stands on its slab and reaches up
/// to the next one, so every column but those of the top storey meets two slabs and the column on it.
fn tower(m: &mut Model, b: &Base) -> Vec<(&'static str, i64)> {
    let mut items = vec![];
    for s in 0..30 {
        let level = m.add_level(&format!("T{s}"), 10.0 + 3.0 * s as f64).unwrap();
        let specs: Vec<ColumnSpec> = (0..34)
            .map(|i| ColumnSpec {
                level,
                top_level: None,
                top_offset: 3.0,
                ..column(b, (2.0 + 5.0 * (i % 17) as f64, 2.0 + 6.0 * (i / 17) as f64))
            })
            .collect();
        let ids = m.add_columns(&specs).unwrap();
        items.extend(ids.into_iter().map(|id| ("col", id)));
        let outer = vec![(0.0, 0.0), (84.0, 0.0), (84.0, 10.0), (0.0, 10.0)];
        let slab = m.add_slab(&SlabSpec { level, slab_type: b.st, offset: 0.0, outer, holes: vec![] }).unwrap();
        items.push(("slab", slab));
    }
    items
}

#[test]
fn join_selected_takes_a_tower_of_a_thousand_columns_in_one_step() {
    let (mut m, b) = base();
    let items = tower(&mut m, &b);
    let (before, top) = (content_hash(&m), m.op_top().unwrap());
    let n = m.join_selected(&items).unwrap();
    assert_eq!(n, 30 * 34 + 2 * 29 * 34, "own slab, the slab above, the column above");
    assert_eq!((m.joins().unwrap().len(), m.op_top().unwrap()), (n, top + 1), "one journal entry");
    assert!(m.joins().unwrap().iter().all(|j| j.0 .0 == "col"), "columns cut slabs");
    assert!(m.join_selected(&items).is_err(), "nothing is left to join");
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
}

#[test]
fn join_selected_names_the_most_pairs_and_a_stop_leaves_nothing() {
    let (mut m, b) = base();
    // 150 copies on one spot: every copy meets every other
    let pile = m.add_columns(&vec![column(&b, (0.0, 0.0)); 150]).unwrap();
    let pile: Vec<(&str, i64)> = pile.into_iter().map(|id| ("col", id)).collect();
    let before = content_hash(&m);
    let e = m.join_selected(&pile).unwrap_err().to_string();
    assert!(e.contains(&format!("1 to {JOIN_PAIRS_MAX} pairs")) && e.contains("150 elements"), "{e}");
    assert_eq!(before, content_hash(&m));
    let checks = |m: &mut Model, at: Option<u64>| {
        let t = ddc_geom::cancel::Token::new();
        let c0 = ddc_geom::cancel::checks();
        ddc_geom::cancel::trip_at(at.map(|n| c0 + n));
        let r = ddc_geom::cancel::scope(&t, || m.join_selected(&pile[..12]));
        ddc_geom::cancel::trip_at(None);
        (r, ddc_geom::cancel::checks() - c0)
    };
    let (r, all) = checks(&mut m, None);
    assert_eq!(r.unwrap(), 66);
    m.undo().unwrap();
    for at in [1, all / 4, all / 2, all * 3 / 4] {
        let (r, _) = checks(&mut m, Some(at));
        assert!(r.is_err(), "stopped at check {at} of {all}");
        assert_eq!(before, content_hash(&m), "check {at} of {all}");
    }
}

#[test]
fn dim_between_copied_walls_goes_along() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let d = m
        .add_dim(&DimSpec {
            level: b.l1,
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
            offset: 1.0,
            tier: 0,
            auto: false,
        })
        .unwrap();
    let clip = m.clip_copy(&[("wall", w)]).unwrap();
    let rep = m
        .clip_paste(
            &clip,
            &PasteOpts {
                dx: 0.0,
                dy: 9.0,
                level: PlaceLevel::Base(b.l1),
            },
        )
        .unwrap();
    let new = rep.created[0].1;
    let refs: String = m
        .sql()
        .query_row("SELECT refs FROM dim WHERE id<>?1", [d], |r| r.get(0))
        .unwrap();
    assert!(refs.contains(&format!("W {new} ")), "{refs}");
    clean(&m);
}

/// A wall and two columns: most members stay in place when one column is edited.
fn flat(m: &mut Model, b: &Base) -> (i64, i64) {
    let w = m.add_wall(&wall(b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let c1 = m.add_column(&column(b, (3.0, 2.0))).unwrap();
    let c2 = m.add_column(&column(b, (6.0, 2.0))).unwrap();
    m.group_create("Flat", &[("wall", w), ("col", c1), ("col", c2)])
        .unwrap()
}

fn member(m: &Model, inst: i64, kind: &str) -> Vec<i64> {
    let list = m.group_members(inst).unwrap();
    list.into_iter()
        .filter(|x| x.0 == kind)
        .map(|x| x.1)
        .collect()
}

fn anchor(m: &Model, inst: i64) -> (f64, f64) {
    let w = member(m, inst, "wall")[0];
    m.sql()
        .query_row("SELECT ax,ay FROM wall WHERE id=?1", [w], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
}

/// The instance's columns relative to its wall, in order.
fn local_cols(m: &Model, inst: i64) -> Vec<(i64, i64)> {
    let a = anchor(m, inst);
    let mut out: Vec<(i64, i64)> = member(m, inst, "col")
        .into_iter()
        .map(|c| {
            let (x, y): (f64, f64) = m
                .sql()
                .query_row("SELECT x,y FROM col WHERE id=?1", [c], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            (
                ((x - a.0) * 1e3).round() as i64,
                ((y - a.1) * 1e3).round() as i64,
            )
        })
        .collect();
    out.sort_unstable();
    out
}

fn far_col(m: &Model, inst: i64) -> i64 {
    let a = anchor(m, inst);
    let at_x = |c: &i64| -> i64 {
        let x: f64 = m
            .sql()
            .query_row("SELECT x FROM col WHERE id=?1", [*c], |r| r.get(0))
            .unwrap();
        ((x - a.0) * 1e3).round() as i64
    };
    member(m, inst, "col")
        .into_iter()
        .max_by_key(|c| at_x(c))
        .unwrap()
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

#[test]
fn editing_a_later_instance_updates_the_others_where_they_stand() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let third = m.group_place(g, b.l1, 40.0, 0.0).unwrap();
    let (a1, a2, a3) = (anchor(&m, first), anchor(&m, second), anchor(&m, third));
    m.move_elements(&[Target::Column(far_col(&m, second))], (1.0, 0.0))
        .unwrap();
    m.group_finish_edit(second, &[], &[]).unwrap();
    assert!(near(anchor(&m, first), a1), "the first instance stays put");
    assert!(near(anchor(&m, second), a2));
    assert!(near(anchor(&m, third), a3));
    let want = vec![(3000, 2000), (7000, 2000)];
    for i in [first, second, third] {
        assert_eq!(local_cols(&m, i), want, "instance {i}");
    }
    clean(&m);
    m.undo().unwrap();
    assert_eq!(local_cols(&m, third), vec![(3000, 2000), (6000, 2000)]);
    clean(&m);
}

#[test]
fn editing_after_the_author_moved_keeps_the_author_moved() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let mut all: Vec<Target> = member(&m, first, "col")
        .into_iter()
        .map(Target::Column)
        .collect();
    all.push(Target::Wall(member(&m, first, "wall")[0]));
    m.move_elements(&all, (5.0, 1.0)).unwrap();
    let (a1, a2) = (anchor(&m, first), anchor(&m, second));
    m.move_elements(&[Target::Column(far_col(&m, second))], (0.0, 1.0))
        .unwrap();
    m.group_finish_edit(second, &[], &[]).unwrap();
    assert!(near(anchor(&m, first), a1));
    assert!(near(anchor(&m, second), a2));
    assert_eq!(local_cols(&m, first), vec![(3000, 2000), (6000, 3000)]);
    // once more, now from the new definition and with a different instance
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert!(near(anchor(&m, second), a2));
    assert_eq!(local_cols(&m, second), vec![(3000, 2000), (6000, 3000)]);
    clean(&m);
}

#[test]
fn editing_an_instance_on_another_level_leaves_each_on_its_level() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l2, 0.0, 30.0).unwrap();
    m.move_elements(&[Target::Column(far_col(&m, second))], (1.0, 0.0))
        .unwrap();
    m.group_finish_edit(second, &[], &[]).unwrap();
    let level = |m: &Model, i: i64| -> i64 {
        let w = member(m, i, "wall")[0];
        m.sql()
            .query_row("SELECT level FROM wall WHERE id=?1", [w], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(level(&m, first), b.l1);
    assert_eq!(level(&m, second), b.l2);
    assert_eq!(local_cols(&m, first), vec![(3000, 2000), (7000, 2000)]);
    // definition captured on L2: the next edit does not move the first instance to this level
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert_eq!(level(&m, first), b.l1);
    assert_eq!(level(&m, second), b.l2);
    clean(&m);
}

#[test]
fn a_door_removed_from_a_group_stays_out_on_the_next_edit() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let o = m.add_opening(w, &door(1.0)).unwrap();
    let c = m.add_column(&column(&b, (6.0, 2.0))).unwrap();
    let (g, first) = m.group_create("Flat", &[("wall", w), ("col", c)]).unwrap();
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    assert_eq!(member(&m, second, "opening").len(), 1);
    m.group_finish_edit(first, &[], &[("opening", o)]).unwrap();
    assert_eq!(member(&m, second, "opening").len(), 0);
    assert_eq!(member(&m, first, "opening").len(), 0);
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert_eq!(member(&m, second, "opening").len(), 0);
    assert_eq!(member(&m, first, "opening").len(), 0);
    assert_eq!(count(&m, "opening"), 1, "the door itself stays in its wall");
    clean(&m);
}

#[test]
fn a_member_deleted_in_one_instance_is_not_recreated() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let c = far_col(&m, second);
    m.delete_items("wall_cut", &[("col", c)]).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert_eq!(member(&m, second, "col").len(), 1);
    assert_eq!(member(&m, first, "col").len(), 2);
    clean(&m);
}

#[test]
fn a_grid_in_a_group_keeps_its_name_on_edit() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let gr = m
        .add_grid(&GridSpec::line("A", (0.0, -5.0), (0.0, 5.0)))
        .unwrap();
    let (g, first) = m
        .group_create("Flat", &[("wall", w), ("grid", gr)])
        .unwrap();
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let name = |m: &Model, i: i64| -> String {
        let id = member(m, i, "grid")[0];
        m.sql()
            .query_row("SELECT name FROM grid WHERE id=?1", [id], |r| r.get(0))
            .unwrap()
    };
    let (n1, n2) = (name(&m, first), name(&m, second));
    assert_ne!(n1, n2);
    m.group_finish_edit(first, &[], &[]).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert_eq!((name(&m, first), name(&m, second)), (n1, n2));
    clean(&m);
}

#[test]
fn another_instances_link_to_an_outside_mass_survives_an_edit() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let w = member(&m, second, "wall")[0];
    let tower = m
        .add_mass(&MassSpec {
            level: b.l1,
            name: "Tower".into(),
            void: false,
            inplace: false,
            form: Form::Extrude {
                ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                z0: 0.0,
                h: 9.0,
                ids: vec![],
            },
        })
        .unwrap();
    m.sql()
        .execute(
            "INSERT INTO mass_host(kind,ref,mass,face) VALUES ('wall',?1,?2,0)",
            rusqlite::params![w, tower],
        )
        .unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    let n: i64 = m
        .sql()
        .query_row(
            "SELECT count(*) FROM mass_host WHERE kind='wall' AND ref=?1",
            [w],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn a_door_pasted_to_another_level_lands_in_the_wall_of_that_level() {
    let (mut m, b) = base();
    let w1 = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let w2 = m.add_wall(&wall(&b, b.l2, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let o = m.add_opening(w1, &door(1.0)).unwrap();
    let clip = m.clip_copy(&[("opening", o)]).unwrap();
    let rep = m
        .clip_paste(
            &clip,
            &PasteOpts {
                dx: 0.0,
                dy: 0.0,
                level: PlaceLevel::Base(b.l2),
            },
        )
        .unwrap();
    assert_eq!(rep.created.len(), 1, "{:?}", rep.skipped);
    let on = |m: &Model, w: i64| -> i64 {
        m.sql()
            .query_row("SELECT count(*) FROM opening WHERE wall=?1", [w], |r| {
                r.get(0)
            })
            .unwrap()
    };
    assert_eq!((on(&m, w1), on(&m, w2)), (1, 1));
    clean(&m);
    m.undo().unwrap();
    assert_eq!((on(&m, w1), on(&m, w2)), (1, 0));
}

#[test]
fn a_door_pasted_to_another_level_lands_in_the_curved_wall_of_that_level() {
    let (mut m, b) = base();
    let arc = |m: &mut Model, l: i64| {
        let w = m.add_wall(&wall(&b, l, (0.0, 0.0), (8.0, 0.0))).unwrap();
        m.set_wall_bulge(w, 0.5).unwrap();
        w
    };
    let (w1, w2) = (arc(&mut m, b.l1), arc(&mut m, b.l2));
    let o = m.add_opening(w1, &door(2.0)).unwrap();
    let clip = m.clip_copy(&[("opening", o)]).unwrap();
    let opts = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(b.l2) };
    let rep = m.clip_paste(&clip, &opts).unwrap();
    assert_eq!(rep.created.len(), 1, "{:?}", rep.skipped);
    let along: f64 = m.sql().query_row("SELECT along FROM opening WHERE wall=?1", [w2], |r| r.get(0)).unwrap();
    assert!((along - 2.0).abs() < 1e-6, "{along}");
    clean(&m);
    // the place is taken now: a second door is not laid over the first
    assert!(m.clip_paste(&clip, &opts).is_err());
    assert_eq!(count(&m, "opening"), 2);
}

/// Pasted twice, a plane and a section each take the next free name.
#[test]
fn pasted_planes_and_sections_take_the_next_free_name() {
    let (mut m, b) = base();
    let p = m.add_ref_plane("Reference plane 1", (0.0, 0.0), (0.0, 5.0)).unwrap();
    let s = ddc_model::SectionSpec {
        kind: ddc_model::ViewKind::Section,
        name: "Section 1".into(),
        a: (0.0, 0.0),
        b: (4.0, 0.0),
        depth: 5.0,
        far_clip: false,
        steps: vec![],
    };
    let s = m.add_view_def(&s).unwrap();
    let clip = m.clip_copy(&[("ref_plane", p), ("view_def", s)]).unwrap();
    for x in [2.0, 4.0] {
        m.clip_paste(&clip, &PasteOpts { dx: x, dy: 0.0, level: PlaceLevel::Base(b.l1) }).unwrap();
    }
    let names = |t: &str| -> Vec<String> {
        let mut st = m.sql().prepare(&format!("SELECT name FROM {t} ORDER BY id")).unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        v
    };
    assert_eq!(names("ref_plane"), ["Reference plane 1", "Reference plane 2", "Reference plane 3"]);
    assert_eq!(names("view_def"), ["Section 1", "Section 2", "Section 3"]);
}

/// The place (wall, along, sill) of opening `o` copied from L1 straight onto L2; None: no room.
fn pasted_up(m: &mut Model, b: &Base, o: i64) -> Option<(i64, f64, f64)> {
    let clip = m.clip_copy(&[("opening", o)]).unwrap();
    let n = count(m, "opening");
    let opts = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(b.l2) };
    if m.clip_paste(&clip, &opts).is_err() {
        assert_eq!(count(m, "opening"), n);
        return None;
    }
    assert_eq!(count(m, "opening"), n + 1);
    clean(m);
    let sql = "SELECT wall,along,sill FROM opening ORDER BY id DESC LIMIT 1";
    let (w, along, sill): (i64, f64, f64) =
        m.sql().query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    let mm = |v: f64| (v * 1e3).round() / 1e3;
    Some((w, mm(along), mm(sill)))
}

fn window(along: f64, sill: f64, height: f64) -> OpeningSpec {
    OpeningSpec { along, width: 1.0, sill, height, kind: "window".into() }
}

/// The door is 2.1 high: a window from 2.3 finds room over it, one from 2.0 does not.
#[test]
fn a_window_is_pasted_over_a_door_with_room_above_it() {
    let (mut m, b) = base();
    let w1 = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let w2 = m.add_wall(&wall(&b, b.l2, (0.0, 0.0), (8.0, 0.0))).unwrap();
    m.add_opening(w2, &door(1.0)).unwrap();
    let low = m.add_opening(w1, &window(1.0, 2.0, 0.2)).unwrap();
    let high = m.add_opening(w1, &window(1.0, 2.3, 0.5)).unwrap();
    assert_eq!(pasted_up(&mut m, &b, low), None);
    assert_eq!(pasted_up(&mut m, &b, high), Some((w2, 1.0, 2.3)));
}

/// A wall 1.2 high, straight or curved, takes no door of 2.1; one 0.3 m beside it does.
#[test]
fn a_door_is_not_pasted_into_a_wall_lower_than_itself() {
    for bulge in [0.0, 0.5] {
        let (mut m, b) = base();
        let mut add = |level: i64, y: f64, height: f64| {
            let w = m.add_wall(&WallSpec { height, ..wall(&b, level, (0.0, y), (8.0, y)) }).unwrap();
            if bulge != 0.0 {
                m.set_wall_bulge(w, bulge).unwrap();
            }
            w
        };
        let (w1, _) = (add(b.l1, 0.0, 3.0), add(b.l2, 0.0, 1.2));
        let o = m.add_opening(w1, &door(3.0)).unwrap();
        assert_eq!(pasted_up(&mut m, &b, o), None);
        if bulge == 0.0 {
            let beside = m.add_wall(&wall(&b, b.l2, (0.0, 0.3), (8.0, 0.3))).unwrap();
            assert_eq!(pasted_up(&mut m, &b, o), Some((beside, 3.0, 0.0)));
        }
    }
}

/// The wall above is 1.2 high, so the window goes into the one 0.3 m beside it with its body; with
/// no such wall neither of them is pasted.
#[test]
fn the_body_of_a_pasted_window_goes_where_its_opening_goes() {
    let (mut m, b) = base();
    let w1 = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    m.add_wall(&WallSpec { height: 1.2, ..wall(&b, b.l2, (0.0, 0.0), (8.0, 0.0)) }).unwrap();
    let (o, _) = m.add_opening_typed(w1, &window(3.0, 0.9, 1.5), Default::default(), None).unwrap();
    let body = m.opening_component(o).unwrap().unwrap();
    let clip = m.clip_copy(&[("opening", o), ("comp", body)]).unwrap();
    let opts = PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(b.l2) };
    assert!(m.clip_paste(&clip, &opts).is_err());
    assert_eq!((count(&m, "opening"), count(&m, "comp")), (1, 1));
    let beside = m.add_wall(&wall(&b, b.l2, (0.0, 0.3), (8.0, 0.3))).unwrap();
    m.clip_paste(&clip, &opts).unwrap();
    let (n, body): (i64, i64) = m
        .sql()
        .query_row("SELECT o.id,l.comp FROM opening o JOIN opening_comp l ON l.opening=o.id WHERE o.wall=?1", [beside], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_ne!(n, o);
    let (w, x): (i64, f64) =
        m.sql().query_row("SELECT host_wall,x FROM comp WHERE id=?1", [body], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(w == beside && (x - 3.5).abs() < 1e-9, "{w} {x}");
    assert_eq!((count(&m, "opening"), count(&m, "comp")), (2, 2));
    clean(&m);
}

/// The gable is 3.0 high at its start and 4.75 or more over 3.5..4.5; the head comes to 3.5.
#[test]
fn a_window_is_pasted_under_the_slope_of_a_gable_only() {
    let (mut m, b) = base();
    let tall = WallSpec { height: 5.0, ..wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0)) };
    let w1 = m.add_wall(&tall).unwrap();
    let w2 = m.add_wall(&wall(&b, b.l2, (0.0, 0.0), (8.0, 0.0))).unwrap();
    m.set_wall_top_profile(w2, Some(&[(0.0, 3.0), (4.0, 5.0), (8.0, 3.0)])).unwrap();
    let corner = m.add_opening(w1, &window(0.0, 2.0, 1.5)).unwrap();
    let middle = m.add_opening(w1, &window(3.5, 2.0, 1.5)).unwrap();
    assert_eq!(pasted_up(&mut m, &b, corner), None);
    assert_eq!(pasted_up(&mut m, &b, middle), Some((w2, 3.5, 2.0)));
}

#[test]
fn a_door_pasted_into_another_project_finds_a_wall_there() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let o = m.add_opening(w, &door(1.0)).unwrap();
    let text = m.clip_copy(&[("opening", o)]).unwrap().to_text();
    let (mut other, ob) = base();
    let there = other
        .add_wall(&wall(&ob, ob.l2, (0.0, 0.0), (8.0, 0.0)))
        .unwrap();
    let clip = Clip::from_text(&text).unwrap();
    let rep = other
        .clip_paste(
            &clip,
            &PasteOpts {
                dx: 0.0,
                dy: 0.0,
                level: PlaceLevel::Base(ob.l2),
            },
        )
        .unwrap();
    assert_eq!(rep.created.len(), 1, "{:?}", rep.skipped);
    let n: i64 = other
        .sql()
        .query_row("SELECT count(*) FROM opening WHERE wall=?1", [there], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n, 1);
    clean(&other);
}

fn tamper(text: &str, f: impl FnOnce(&mut serde_json::Value)) -> String {
    let (head, body) = text.rsplit_once('\n').unwrap();
    let mut v: serde_json::Value = serde_json::from_str(body).unwrap();
    f(&mut v);
    format!("{head}\n{v}")
}

#[test]
fn clipboard_text_starts_with_a_readable_line_and_still_parses() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let clip = m.clip_copy(&[("wall", w)]).unwrap();
    let text = clip.to_text();
    let first = text.lines().next().unwrap();
    assert!(first.starts_with("DDC elements: 1 wall"), "{first}");
    assert!(!first.contains('{'));
    assert!(matches!(Clip::parse(&text).unwrap(), ClipText::Clip(_)));
    assert!(Clip::from_text(&text).is_some());
    let big = clip.marker_for("7-1");
    assert_eq!(Clip::parse(&big).unwrap(), ClipText::Marker("7-1".to_string()));
    let chat = Clip::chat_text(&text).unwrap();
    assert!(chat.contains("1 wall") && chat.contains(&format!("wall:{w}")), "{chat}");
    assert!(!chat.contains("DDC-CLIP") && !chat.contains('{'));
    assert_eq!(Clip::chat_text("plain text"), None);
}

#[test]
fn a_malformed_clipboard_text_is_refused_without_a_panic() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    m.add_opening(w, &door(1.0)).unwrap();
    let good = m.clip_copy(&[("wall", w)]).unwrap().to_text();
    assert!(matches!(Clip::parse(&good).unwrap(), ClipText::Clip(_)));
    assert_eq!(Clip::parse("plain text").unwrap(), ClipText::Foreign);
    assert_eq!(
        Clip::parse(&Clip::marker("7-1")).unwrap(),
        ClipText::Marker("7-1".to_string())
    );

    let bad = [
        "DDC-CLIP/1\n{".to_string(),
        "DDC-CLIP/1\n[]".to_string(),
        "DDC-CLIP/1\n{\"tables\":7}".to_string(),
        tamper(&good, |v| {
            v["tables"][0][1]["rows"][0] = serde_json::json!([1])
        }),
        tamper(&good, |v| {
            v["tables"][0][1]["rows"] = serde_json::json!("x")
        }),
        tamper(&good, |v| {
            v["tables"][0][1]["cols"][0] = serde_json::json!(5)
        }),
        tamper(&good, |v| v["hosts"] = serde_json::json!([[1, 2]])),
        tamper(&good, |v| v["roots"] = serde_json::json!([["wall"]])),
        tamper(&good, |v| v["schema"] = serde_json::json!(i64::MAX)),
    ];
    for t in &bad {
        assert!(Clip::parse(t).is_err(), "{}", &t[..t.len().min(120)]);
        assert!(Clip::from_text(t).is_none());
    }
    let huge = format!("DDC-CLIP/1\n{}", "x".repeat(CLIP_TEXT_MAX));
    assert!(Clip::parse(&huge).is_err());
    assert_eq!(count(&m, "wall"), 1);
}

#[test]
fn a_clipboard_text_from_before_the_schema_field_still_pastes() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let text = m.clip_copy(&[("wall", w)]).unwrap().to_text();
    let old = tamper(&text, |v| {
        let o = v.as_object_mut().unwrap();
        for k in ["schema", "unsupported", "except"] {
            o.remove(k);
        }
    });
    let clip = Clip::from_text(&old).unwrap();
    m.clip_paste(
        &clip,
        &PasteOpts {
            dx: 0.0,
            dy: 5.0,
            level: PlaceLevel::Base(b.l1),
        },
    )
    .unwrap();
    assert_eq!(count(&m, "wall"), 2);
}

/// Tables of other modules with their columns; in a real project they come from migrations.
fn module_tables(m: &Model) {
    m.sql()
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS ramp(id INTEGER PRIMARY KEY, level INTEGER NOT NULL, top_level INTEGER, path TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS zone(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS zone_room(room INTEGER PRIMARY KEY, zone INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS anno_text_style(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
             CREATE TABLE IF NOT EXISTS anno_line_style(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
             CREATE TABLE IF NOT EXISTS anno(id INTEGER PRIMARY KEY, view_kind TEXT NOT NULL, view_id INTEGER NOT NULL,
               kind TEXT NOT NULL, text_style INTEGER, line_style INTEGER, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS rebar_type(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
             CREATE TABLE IF NOT EXISTS rebar_set(id INTEGER PRIMARY KEY, host_kind TEXT NOT NULL, host INTEGER NOT NULL,
               rtype INTEGER NOT NULL, rtype2 INTEGER);
             CREATE TABLE IF NOT EXISTS rebar_cover(id INTEGER PRIMARY KEY, host_kind TEXT NOT NULL, host INTEGER NOT NULL,
               cover REAL NOT NULL);
             CREATE TABLE IF NOT EXISTS analytical_adj(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, ref INTEGER NOT NULL,
               dz REAL NOT NULL);",
        )
        .unwrap();
}

#[test]
fn tables_of_other_modules_are_copied_undone_and_deleted_through_the_registry() {
    let (mut m, b) = base();
    module_tables(&m);
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let db = m.sql();
    db.execute(
        "INSERT INTO ramp(id,level,top_level,base_offset,top_offset,width,slope,thickness,landing,max_run,path,material) VALUES (1,?1,?2,0,0,1.2,0.083,0.2,1.2,9,'0,0;4,0','')",
        [b.l1, b.l2],
    )
    .unwrap();
    db.execute_batch("INSERT INTO zone(id,name) VALUES (1,'North');")
        .unwrap();
    db.execute_batch("INSERT INTO anno_text_style(id,name,height_mm,bold,underline,frame) VALUES (55,'T',2.5,0,0,0);")
        .unwrap();
    db.execute(
        "INSERT INTO anno(id,view_kind,view_id,kind,text_style,data) \
         VALUES (1,'plan',?1,'text',55,'{\"at\":[1.0,1.0],\"text\":\"note\"}')",
        [b.l1],
    )
    .unwrap();
    db.execute_batch("INSERT INTO rebar_type(id,name,d,grade) VALUES (333,'D12x',0.012,'B500');")
        .unwrap();
    db.execute(
        "INSERT INTO rebar_set(id,host_kind,host,layout,rtype) VALUES (1,'wall',?1,'{}',333)",
        [w],
    )
    .unwrap();
    db.execute(
        "INSERT INTO rebar_cover(id,host_kind,host,face,cover) VALUES (1,'wall',?1,'all',0.03)",
        [w],
    )
    .unwrap();
    db.execute(
        "INSERT INTO analytical_adj(id,kind,ref,daz) VALUES (1,'wall',?1,0.1)",
        [w],
    )
    .unwrap();

    let clip = m
        .clip_copy(&[("ramp", 1), ("zone", 1), ("anno", 1), ("wall", w)])
        .unwrap();
    assert!(clip.unsupported.is_empty(), "{:?}", clip.unsupported);
    let before = content_hash(&m);
    let rep = m
        .clip_paste(
            &clip,
            &PasteOpts {
                dx: 0.0,
                dy: 5.0,
                level: PlaceLevel::Base(b.l2),
            },
        )
        .unwrap();
    assert_eq!(rep.created.len(), 4, "{:?}", rep.skipped);
    for (t, n) in [
        ("ramp", 2),
        ("zone", 2),
        ("anno", 2),
        ("rebar_set", 2),
        ("rebar_cover", 2),
        ("analytical_adj", 2),
    ] {
        assert_eq!(count(&m, t), n, "{t}");
    }
    let new_wall = rep.created.iter().find(|x| x.0 == "wall").unwrap().1;
    let db = m.sql();
    let path: String = db
        .query_row("SELECT path FROM ramp ORDER BY id DESC", [], |r| r.get(0))
        .unwrap();
    assert_eq!(path, "0,5;4,5");
    let (view, data): (i64, String) = db
        .query_row("SELECT view_id,data FROM anno ORDER BY id DESC", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(view, b.l2);
    let v: serde_json::Value = serde_json::from_str(&data).unwrap();
    assert_eq!(
        (v["at"][1].as_f64(), v["text"].as_str()),
        (Some(6.0), Some("note"))
    );
    let host: i64 = db
        .query_row("SELECT host FROM rebar_set ORDER BY id DESC", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        host, new_wall,
        "rebar follows its wall by the alias-free host kind"
    );
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));

    m.delete_items("wall_cut", &[("zone", 1), ("ramp", 1)])
        .unwrap();
    assert_eq!((count(&m, "zone"), count(&m, "ramp")), (0, 0));
    m.undo().unwrap();
    assert_eq!(before, content_hash(&m));
}

#[test]
fn an_element_kind_nobody_can_copy_is_reported_not_fatal() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let clip = m.clip_copy(&[("wall", w), ("no_such_table", 3)]).unwrap();
    assert_eq!(clip.unsupported, vec![("no_such_table".to_string(), 3)]);
    assert_eq!(clip.roots.len(), 1);
    assert!(m.clip_copy(&[("no_such_table", 3)]).is_err());
}

#[test]
fn pasting_to_levels_skips_the_source_level() {
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (6.0, 0.0))).unwrap();
    let clip = m.clip_copy(&[("wall", w)]).unwrap();
    assert!(m.clip_paste_levels(&clip, &[b.l1]).is_err());
    assert_eq!(count(&m, "wall"), 1);
    m.clip_paste_levels(&clip, &[b.l1, b.l2]).unwrap();
    assert_eq!(count(&m, "wall"), 2);
    let on_source: i64 = m
        .sql()
        .query_row("SELECT count(*) FROM wall WHERE level=?1", [b.l1], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(on_source, 1);
    clean(&m);
}

#[test]
fn pin_covers_rotation_and_a_pin_can_be_undone() {
    let (mut m, b) = base();
    let c = m.add_column(&column(&b, (1.0, 1.0))).unwrap();
    assert!(m.can_pin("col"));
    assert!(!m.can_pin("no_such_table"));
    m.pin(&[("col", c)]).unwrap();
    let refused = m.sql().execute("UPDATE col SET rotation=1.0 WHERE id=?1", [c]).unwrap_err();
    assert_eq!(ddc_model::Error::from(refused).to_string(), "element is pinned: col", "a refusal, not a database failure");
    m.undo().unwrap();
    m.move_elements(&[Target::Column(c)], (1.0, 0.0)).unwrap();
    clean(&m);
}

#[test]
fn a_pinned_slab_does_not_block_what_leaves_it_alone() {
    let (mut m, b) = base();
    let s = m
        .add_slab(&SlabSpec {
            level: b.l1,
            slab_type: b.st,
            offset: 0.0,
            outer: square(0.0, 0.0, 6.0),
            holes: vec![],
        })
        .unwrap();
    m.pin(&[("slab", s)]).unwrap();
    m.update_level(b.l1, "L1", 0.5).unwrap();
    let same = Edit::SlabBoundary {
        id: s,
        outer: square(0.0, 0.0, 6.0),
        holes: vec![],
    };
    m.apply_edits(&[same]).unwrap();
    let moved = Edit::SlabBoundary {
        id: s,
        outer: square(1.0, 0.0, 6.0),
        holes: vec![],
    };
    assert!(m.apply_edits(&[moved]).is_err());
}

#[test]
fn a_batch_keeps_going_without_the_pinned_rows() {
    let (mut m, b) = base();
    let pinned = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (8.0, 0.0))).unwrap();
    let hosts_pin = m.add_wall(&wall(&b, b.l1, (0.0, 4.0), (8.0, 4.0))).unwrap();
    let free = m.add_wall(&wall(&b, b.l1, (0.0, 8.0), (8.0, 8.0))).unwrap();
    let o = m.add_opening(hosts_pin, &door(1.0)).unwrap();
    m.pin(&[("wall", pinned), ("opening", o)]).unwrap();
    let edits = [
        Edit::Delete { table: "wall", id: pinned },
        Edit::Delete { table: "wall", id: hosts_pin },
        Edit::Delete { table: "wall", id: free },
    ];
    let (keep, skipped) = m.split_pinned(&edits).unwrap();
    assert_eq!(keep.len(), 1);
    assert_eq!(
        skipped,
        vec![
            ("wall".to_string(), pinned),
            ("wall".to_string(), hosts_pin)
        ]
    );
    m.apply_edits(&keep).unwrap();
    assert_eq!(count(&m, "wall"), 2);
}

#[test]
fn rotating_a_group_member_is_refused_on_every_path() {
    let (mut m, b) = base();
    let (_, first) = flat(&mut m, &b);
    let c = member(&m, first, "col")[0];
    assert!(m.reject_group_turn(&[("col", c)]).is_err());
    let free = m.add_column(&column(&b, (20.0, 20.0))).unwrap();
    assert!(m.reject_group_turn(&[("col", free)]).is_ok());
}

#[test]
fn schema_step_is_applied() {
    let m = Model::open(":memory:").unwrap();
    let v: i64 = m
        .sql()
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(v, ddc_model::SCHEMA_VERSION);
    for t in ["el_group", "group_inst", "group_member", "el_pin"] {
        assert_eq!(count(&m, t), 0);
    }
}

fn push_mesh(m: &mut Model, level: i64) -> i64 {
    let pos: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let idx: Vec<u8> = [0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
    m.sql()
        .execute(
            "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'Doors','n',?2,?3)",
            rusqlite::params![level, pos, idx],
        )
        .unwrap();
    m.sql().last_insert_rowid()
}

fn cherry(note: &str) -> ddc_model::MaterialSpec {
    ddc_model::MaterialSpec {
        name: "Cherry".into(),
        color: Some(0x336699),
        hatch: "cross".into(),
        density: Some(700.0),
        conductivity: Some(0.15),
        specific_heat: Some(1600.0),
        note: note.into(),
    }
}

/// Mesh with the material "Cherry" (own properties, embedded image) in a fresh project.
fn mesh_source() -> (Model, i64, Clip) {
    let (mut m, b) = base();
    let mesh = push_mesh(&mut m, b.l1);
    m.set_mesh_material(ddc_model::MeshScope::Element, &[mesh.to_string()], Some("Cherry"))
        .unwrap();
    m.set_material("Cherry", &cherry("grain")).unwrap();
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&[1, 2, 3, 4]);
    let tex = ddc_model::MaterialTexture {
        source: ddc_model::TextureSource::Embedded,
        scale_m: 0.5,
        rotation_deg: 0.0,
    };
    m.set_material_texture("Cherry", Some((tex, Some(png)))).unwrap();
    let clip = Clip::from_text(&m.clip_copy(&[("mesh", mesh)]).unwrap().to_text()).unwrap();
    (m, mesh, clip)
}

fn here(l: i64) -> PasteOpts {
    PasteOpts {
        dx: 0.0,
        dy: 0.0,
        level: PlaceLevel::Base(l),
    }
}

fn material_row(m: &Model, name: &str) -> Option<ddc_model::Material> {
    m.material_rows()
        .unwrap()
        .into_iter()
        .find(|x| x.spec.name == name)
}

#[test]
fn paste_to_other_project_keeps_material_props() {
    let (_src, _mesh, clip) = mesh_source();
    let (mut other, ob) = base();
    assert!(material_row(&other, "Cherry").is_none());
    let rep = other.clip_paste(&clip, &here(ob.l1)).unwrap();
    assert_eq!(rep.materials_created, vec!["Cherry".to_string()]);
    assert!(rep.materials_differ.is_empty());
    assert_eq!(material_row(&other, "Cherry").unwrap().spec, cherry("grain"));
    assert_eq!(count(&other, "material_image"), 1);
    assert!(other.material_texture_image("Cherry").unwrap().is_some());
    let new = rep.created.iter().find(|c| c.0 == "mesh").unwrap().1;
    let (own, _) = other.mesh_material_of(new).unwrap();
    assert_eq!(own.as_deref(), Some("Cherry"));
    clean(&other);
}

#[test]
fn paste_keeps_existing_target_material_and_reports_diff() {
    let (_src, _mesh, clip) = mesh_source();
    let (mut other, ob) = base();
    other.add_material(&cherry("mine")).unwrap();
    let rep = other.clip_paste(&clip, &here(ob.l1)).unwrap();
    assert_eq!(rep.materials_differ, vec!["Cherry".to_string()]);
    assert!(rep.materials_created.is_empty());
    assert_eq!(material_row(&other, "Cherry").unwrap().spec.note, "mine");
    clean(&other);
}

/// Two walls demolished in a renamed phase, one created in an added one, one in phases both have.
#[test]
fn a_paste_names_the_phases_the_other_project_lacks() {
    let (mut m, b) = base();
    let ph = m.phases().unwrap();
    let demolition = ph.iter().find(|p| p.key.as_deref() == Some("demolition")).unwrap().id;
    m.rename_phase(demolition, "Strip out").unwrap();
    let stage = m.add_phase("Stage 2", None).unwrap();
    let ws: Vec<i64> = (0..4)
        .map(|i| m.add_wall(&wall(&b, b.l1, (0.0, i as f64 * 2.0), (5.0, i as f64 * 2.0))).unwrap())
        .collect();
    m.set_element_phases(&[("wall", ws[0]), ("wall", ws[1])], Some(ph[0].id), Some(Some(demolition))).unwrap();
    m.set_element_phases(&[("wall", ws[2])], Some(stage), None).unwrap();
    let items: Vec<(&str, i64)> = ws.iter().map(|w| ("wall", *w)).collect();
    let clip = Clip::from_text(&m.clip_copy(&items).unwrap().to_text()).unwrap();
    let named = |a: usize, b: usize| vec![("Strip out".to_string(), a), ("Stage 2".to_string(), b)];

    let (mut other, ob) = base();
    let phases = other.phases().unwrap();
    let rep = other.clip_paste(&clip, &here(ob.l1)).unwrap();
    assert_eq!((rep.created.len(), rep.phases_missing), (4, named(2, 1)));
    // no phase is made, and the copies stand in the current one
    assert_eq!(other.phases().unwrap(), phases);
    let now = other.current_phase().unwrap();
    for (_, id) in &rep.created {
        let e = other.element_phase("wall", *id).unwrap();
        assert_eq!((e.created, e.demolished), (now, None));
    }
    // onto two levels: every copy counts
    let rep = other.clip_paste_levels(&clip, &[ob.l2, ob.l3]).unwrap();
    assert_eq!(rep.phases_missing, named(4, 2));

    // the same names there, or the same project: nothing to tell
    let (mut twin, tb) = base();
    let d = twin.phases().unwrap().iter().find(|p| p.key.as_deref() == Some("demolition")).unwrap().id;
    twin.rename_phase(d, "Strip out").unwrap();
    twin.add_phase("Stage 2", None).unwrap();
    assert!(twin.clip_paste(&clip, &here(tb.l1)).unwrap().phases_missing.is_empty());
    let own = PasteOpts { dx: 20.0, dy: 0.0, level: PlaceLevel::Same };
    assert!(m.clip_paste(&clip, &own).unwrap().phases_missing.is_empty());
}

/// A copy of a demolished wall stands in the current phase: the report says so where the phase is
/// known, and leaves it to the missing phases where it is not.
#[test]
fn a_paste_names_the_demolition_it_leaves_behind() {
    let strip_out = |m: &mut Model| {
        let ph = m.phases().unwrap();
        let d = ph.iter().find(|p| p.key.as_deref() == Some("demolition")).unwrap().id;
        m.rename_phase(d, "Strip out").unwrap();
        (ph[0].id, d)
    };
    let (mut m, b) = base();
    let (first, demolition) = strip_out(&mut m);
    let ws: Vec<i64> = (0..3)
        .map(|i| m.add_wall(&wall(&b, b.l1, (0.0, i as f64 * 2.0), (5.0, i as f64 * 2.0))).unwrap())
        .collect();
    m.set_element_phases(&[("wall", ws[0]), ("wall", ws[1])], Some(first), Some(Some(demolition))).unwrap();
    let items: Vec<(&str, i64)> = ws.iter().map(|w| ("wall", *w)).collect();
    let clip = Clip::from_text(&m.clip_copy(&items).unwrap().to_text()).unwrap();
    let named = |n: usize| vec![("Strip out".to_string(), n)];

    let own = PasteOpts { dx: 20.0, dy: 0.0, level: PlaceLevel::Same };
    let rep = m.clip_paste(&clip, &own).unwrap();
    assert_eq!((rep.created.len(), rep.phases_missing, rep.demolition_dropped), (3, vec![], named(2)));

    let (mut twin, tb) = base();
    strip_out(&mut twin);
    let rep = twin.clip_paste(&clip, &here(tb.l1)).unwrap();
    assert_eq!((rep.phases_missing, rep.demolition_dropped), (vec![], named(2)));
    let rep = twin.clip_paste_levels(&clip, &[tb.l2, tb.l3]).unwrap();
    assert_eq!(rep.demolition_dropped, named(4));

    let (mut other, ob) = base();
    let rep = other.clip_paste(&clip, &here(ob.l1)).unwrap();
    assert_eq!((rep.phases_missing, rep.demolition_dropped), (named(2), vec![]));

    let clip = m.clip_copy(&[("wall", ws[2])]).unwrap();
    assert_eq!(m.clip_paste(&clip, &own).unwrap().demolition_dropped, vec![]);
}

#[test]
fn paste_undo_removes_created_materials() {
    let (_src, _mesh, clip) = mesh_source();
    let (mut other, ob) = base();
    let (mats, imgs, links) = (
        count(&other, "material"),
        count(&other, "material_image"),
        count(&other, "mesh_material"),
    );
    other.clip_paste(&clip, &here(ob.l1)).unwrap();
    assert_eq!(count(&other, "material"), mats + 1);
    other.undo().unwrap();
    assert_eq!(count(&other, "material"), mats);
    assert_eq!(count(&other, "material_image"), imgs);
    assert_eq!(count(&other, "mesh_material"), links);
    assert_eq!(count(&other, "mesh"), 0);
    clean(&other);
}

#[test]
fn same_project_paste_unchanged() {
    let (mut src, mesh, _clip) = mesh_source();
    let clip = src.clip_copy(&[("mesh", mesh)]).unwrap();
    let before = (count(&src, "material"), count(&src, "material_image"));
    let l: i64 = src
        .sql()
        .query_row("SELECT min(id) FROM level", [], |r| r.get(0))
        .unwrap();
    let rep = src.clip_paste(&clip, &here(l)).unwrap();
    assert!(rep.materials_created.is_empty() && rep.materials_differ.is_empty());
    assert_eq!(before, (count(&src, "material"), count(&src, "material_image")));
    clean(&src);
}

#[test]
fn clip_images_stay_within_the_clipboard_budget() {
    let (mut m, b) = base();
    let mut meshes = vec![];
    for (i, &name) in ["Oak", "Ash", "Elm"].iter().enumerate() {
        let mesh = push_mesh(&mut m, b.l1);
        m.set_mesh_material(ddc_model::MeshScope::Element, &[mesh.to_string()], Some(name))
            .unwrap();
        m.set_material(name, &ddc_model::MaterialSpec { name: name.into(), ..cherry("") })
            .unwrap();
        // 3 MB each and distinct: three of them are over the 8 MB budget
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, i as u8];
        png.resize(3 * 1024 * 1024, i as u8 + 1);
        let tex = ddc_model::MaterialTexture {
            source: ddc_model::TextureSource::Embedded,
            scale_m: 0.5,
            rotation_deg: 0.0,
        };
        m.set_material_texture(name, Some((tex, Some(png)))).unwrap();
        meshes.push(("mesh", mesh));
    }
    let clip = m.clip_copy(&meshes).unwrap();
    let rows = |t: &str| clip.materials.iter().find(|(n, _)| n == t).map(|(_, r)| r);
    let images = rows("material_image").unwrap();
    assert_eq!(images.rows.len(), 2);
    let mats = rows("material").unwrap();
    assert_eq!(mats.rows.len(), 3);
    let at = mats.cols.iter().position(|c| c == "tex_ref").unwrap();
    let bare = mats.rows.iter().filter(|r| r[at] == Value::Null).count();
    assert_eq!(bare, 1);
}

/// A deleted element is no copy root: copying only it is refused, with others it is left out.
#[test]
fn a_deleted_element_is_not_copied() {
    let (mut m, b) = base();
    let roof = |m: &mut Model, x: f64| {
        m.add_roof(&RoofSpec {
            level: b.l1,
            slab_type: b.st,
            offset: 0.0,
            overhang: 0.25,
            fascia: 0.2,
            kind: RoofKind::Footprint {
                ring: square(x, 0.0, 6.0),
                slopes: vec![Some(30.0), None, Some(30.0), None],
                mansard: None,
            },
        })
        .unwrap()
    };
    let (gone, kept) = (roof(&mut m, 0.0), roof(&mut m, 20.0));
    m.delete_roof(gone).unwrap();
    assert!(m.clip_copy(&[("roof", gone)]).is_err(), "a copy of a deleted roof");
    let clip = m.clip_copy(&[("roof", gone), ("roof", kept)]).unwrap();
    assert_eq!(clip.roots, vec![("roof".to_string(), kept)]);
}

fn col_xy(m: &Model, inst: i64, nth: usize) -> (f64, f64) {
    let mut ids = member(m, inst, "col");
    ids.sort_unstable();
    m.sql()
        .query_row("SELECT x,y FROM col WHERE id=?1", [ids[nth]], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
}

fn wall_ab(m: &Model, inst: i64) -> [f64; 4] {
    let w = member(m, inst, "wall")[0];
    m.sql()
        .query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [w], |r| {
            Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
        })
        .unwrap()
}

/// Linear part of an instance turn: flip x when mirrored, then rotate.
fn lin(rot: f64, mirror: bool, v: (f64, f64)) -> (f64, f64) {
    let v = if mirror { (-v.0, v.1) } else { v };
    let (s, c) = rot.sin_cos();
    (c * v.0 - s * v.1, s * v.0 + c * v.1)
}

fn near3(a: (f64, f64), b: (f64, f64), what: &str) {
    assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{what}: {a:?} vs {b:?}");
}

fn turn_of(m: &Model, inst: i64) -> (f64, bool) {
    m.sql()
        .query_row("SELECT rot,mirror<>0 FROM group_inst WHERE id=?1", [inst], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
}

#[test]
fn group_rotated_instance_follows_definition_edit() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let rot = 0.6;
    let second = m.group_place_turned(g, b.l1, 0.0, 30.0, rot, false).unwrap();
    clean(&m);
    assert_eq!(turn_of(&m, second), (rot, false));
    // the placed instance is the definition turned about its anchor
    let (w1, w2) = (wall_ab(&m, first), wall_ab(&m, second));
    let len = |w: [f64; 4]| (w[2] - w[0]).hypot(w[3] - w[1]);
    assert!((len(w1) - len(w2)).abs() < 1e-9);
    let d1 = (w1[2] - w1[0], w1[3] - w1[1]);
    near3((w2[2] - w2[0], w2[3] - w2[1]), lin(rot, false, d1), "wall direction");
    // edit the first instance: a column moves
    let (before1, before2) = (col_xy(&m, first, 1), col_xy(&m, second, 1));
    let walls2 = wall_ab(&m, second);
    let c = {
        let mut ids = member(&m, first, "col");
        ids.sort_unstable();
        ids[1]
    };
    m.move_elements(&[Target::Column(c)], (1.0, 2.0)).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    clean(&m);
    let now1 = col_xy(&m, first, 1);
    near3(now1, (before1.0 + 1.0, before1.1 + 2.0), "edited instance");
    let v = lin(rot, false, (1.0, 2.0));
    near3(col_xy(&m, second, 1), (before2.0 + v.0, before2.1 + v.1), "rotated instance follows");
    let w = wall_ab(&m, second);
    for i in 0..4 {
        assert!((w[i] - walls2[i]).abs() < 1e-6, "untouched wall stays");
    }
    assert_eq!(turn_of(&m, second), (rot, false));
    // edit the rotated instance: the straight one follows by the inverse turn
    let c2 = {
        let mut ids = member(&m, second, "col");
        ids.sort_unstable();
        ids[0]
    };
    let (p1, p2) = (col_xy(&m, first, 0), col_xy(&m, second, 0));
    m.move_elements(&[Target::Column(c2)], (0.0, 3.0)).unwrap();
    m.group_finish_edit(second, &[], &[]).unwrap();
    clean(&m);
    near3(col_xy(&m, second, 0), (p2.0, p2.1 + 3.0), "edited rotated instance");
    let back = lin(-rot, false, (0.0, 3.0));
    near3(col_xy(&m, first, 0), (p1.0 + back.0, p1.1 + back.1), "straight instance follows");
    // undo restores everything in one step
    let h = content_hash(&m);
    m.group_finish_edit(first, &[], &[]).unwrap();
    m.undo().unwrap();
    assert_eq!(h, content_hash(&m));
}

#[test]
fn group_mirrored_instance_follows_definition_edit() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let rot = -0.4;
    let mir = m.group_place_turned(g, b.l1, 20.0, 30.0, rot, true).unwrap();
    let plain = m.group_place(g, b.l1, 40.0, 30.0).unwrap();
    clean(&m);
    assert_eq!(turn_of(&m, mir), (rot, true));
    let wall_mirrored = wall_ab(&m, mir);
    let (before_m, before_p) = (col_xy(&m, mir, 1), col_xy(&m, plain, 1));
    let c = {
        let mut ids = member(&m, first, "col");
        ids.sort_unstable();
        ids[1]
    };
    m.move_elements(&[Target::Column(c)], (1.5, -2.0)).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    clean(&m);
    let v = lin(rot, true, (1.5, -2.0));
    near3(col_xy(&m, mir, 1), (before_m.0 + v.0, before_m.1 + v.1), "mirrored instance follows");
    near3(col_xy(&m, plain, 1), (before_p.0 + 1.5, before_p.1 - 2.0), "plain instance follows");
    let w = wall_ab(&m, mir);
    for i in 0..4 {
        assert!((w[i] - wall_mirrored[i]).abs() < 1e-6, "untouched wall stays");
    }
    assert_eq!(turn_of(&m, mir), (rot, true));
}

#[test]
fn rotating_or_mirroring_a_whole_instance_keeps_it_in_the_group() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let all = |m: &Model, i| -> Vec<Target> {
        m.group_members(i)
            .unwrap()
            .into_iter()
            .filter_map(|x| match x.0.as_str() {
                "wall" => Some(Target::Wall(x.1)),
                "col" => Some(Target::Column(x.1)),
                _ => None,
            })
            .collect()
    };
    let center = (3.0, 31.0);
    m.rotate_elements(&all(&m, second), center, 0.5, false).unwrap();
    assert!((turn_of(&m, second).0 - 0.5).abs() < 1e-9);
    m.mirror_elements(&all(&m, second), (5.0, 0.0), (5.0, 1.0), false).unwrap();
    let (rot, mirror) = turn_of(&m, second);
    assert!(mirror);
    // the recorded turn reproduces the elements: an edit of the straight instance lands turned
    let before = col_xy(&m, second, 1);
    let c = {
        let mut ids = member(&m, first, "col");
        ids.sort_unstable();
        ids[1]
    };
    m.move_elements(&[Target::Column(c)], (1.0, 0.0)).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    clean(&m);
    let v = lin(rot, mirror, (1.0, 0.0));
    near3(col_xy(&m, second, 1), (before.0 + v.0, before.1 + v.1), "turned by hand, still follows");
    // a member alone is still refused
    let w = member(&m, second, "wall")[0];
    assert!(m.rotate_elements(&[Target::Wall(w)], center, 0.3, false).is_err());
}

#[test]
fn pasted_turned_instance_stays_turned_and_follows() {
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place_turned(g, b.l1, 0.0, 30.0, 0.7, true).unwrap();
    let items: Vec<(String, i64)> = m.group_members(second).unwrap();
    let refs: Vec<(&str, i64)> = items.iter().map(|x| (x.0.as_str(), x.1)).collect();
    let clip = m.clip_copy(&refs).unwrap();
    let o = PasteOpts { dx: 10.0, dy: 0.0, level: PlaceLevel::Same };
    m.clip_paste(&clip, &o).unwrap();
    clean(&m);
    let insts = m.group_instances(g).unwrap();
    assert_eq!(insts.len(), 3);
    let pasted = insts.iter().map(|i| i.id).max().unwrap();
    assert_eq!(turn_of(&m, pasted), (0.7, true));
    let before = col_xy(&m, pasted, 1);
    let c = {
        let mut ids = member(&m, first, "col");
        ids.sort_unstable();
        ids[1]
    };
    m.move_elements(&[Target::Column(c)], (0.0, 1.0)).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    clean(&m);
    let v = lin(0.7, true, (0.0, 1.0));
    near3(col_xy(&m, pasted, 1), (before.0 + v.0, before.1 + v.1), "pasted follows");
}

#[test]
fn group_instance_takes_parameters_and_loses_them_with_the_instance() {
    use ddc_model::{PVal, ParamSet, ParamSpec, ParamType};
    let (mut m, b) = base();
    let (g, first) = flat(&mut m, &b);
    let second = m.group_place(g, b.l1, 0.0, 30.0).unwrap();
    let pid = m
        .add_param(&ParamSpec {
            name: "Unit number".into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["group".into()],
        })
        .unwrap();
    let set = |id: i64, v: &str| ParamSet {
        param: pid,
        kind: "group_inst".into(),
        id,
        value: Some(PVal::Text(v.into())),
    };
    m.set_param_values(&[set(first, "A1"), set(second, "A2")]).unwrap();
    // a member element is not a group: the parameter is refused there
    let w = member(&m, first, "wall")[0];
    let on_wall = ParamSet { kind: "wall".into(), id: w, ..set(first, "x") };
    assert!(m.set_param_values(&[on_wall]).is_err());
    // values stay with their instance across a definition edit
    let c = member(&m, first, "col")[0];
    m.move_elements(&[Target::Column(c)], (1.0, 0.0)).unwrap();
    m.group_finish_edit(first, &[], &[]).unwrap();
    let val = |m: &Model, id: i64| m.param_value(pid, "group_inst", id).unwrap();
    assert_eq!(val(&m, first), Some(PVal::Text("A1".into())));
    assert_eq!(val(&m, second), Some(PVal::Text("A2".into())));
    // ungrouping takes the value along, undo brings it back
    let h = content_hash(&m);
    m.group_ungroup(second).unwrap();
    assert_eq!(val(&m, second), None);
    clean(&m);
    m.undo().unwrap();
    assert_eq!(val(&m, second), Some(PVal::Text("A2".into())));
    assert_eq!(h, content_hash(&m));
}

/// Plan place and member axes of the kinds below, one column at a time: none moves while the element is pinned.
#[test]
fn a_pin_holds_the_plan_place_and_member_axes() {
    use ddc_model::{FootingSpec, FootingStep, TrussChord, TrussSpec, TrussWeb};
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (5.0, 0.0))).unwrap();
    let c = m.add_column(&column(&b, (9.0, 1.0))).unwrap();
    let bm = m.add_beam(&beam(&b, (0.0, 4.0), (5.0, 4.0))).unwrap();
    let foot = FootingSpec {
        level: b.l1,
        column: None,
        at: (20.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.2, l: 0.8, h: 0.5 }],
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    let f = m.add_footing(&foot).unwrap();
    let t = m
        .add_truss(&TrussSpec {
            level: b.l2,
            web: TrussWeb::parse("pratt"),
            chord: TrussChord::parse("flat"),
            a: (0.0, 8.0, 0.0),
            b: (8.0, 8.0, 0.0),
            height: 1.2,
            heel: 0.2,
            panels: 4,
            chord_type: b.bt,
            web_type: b.bt,
        })
        .unwrap();
    let g = m.add_grid(&GridSpec::line("7", (30.0, 0.0), (30.0, 9.0))).unwrap();
    let cols: [(&str, i64, &[&str]); 6] = [
        ("wall", w, &["ax", "ay", "bx", "by", "bulge"]),
        ("col", c, &["x", "y", "tx", "ty", "rotation"]),
        ("beam", bm, &["ax", "ay", "az", "bx", "by", "bz", "bulge", "rotation"]),
        ("iso_footing", f, &["x", "y", "frot"]),
        ("truss", t, &["ax", "ay", "az", "bx", "by", "bz"]),
        ("grid", g, &["ax", "ay", "bx", "by", "bulge"]),
    ];
    let pins: Vec<(&str, i64)> = cols.iter().map(|x| (x.0, x.1)).collect();
    m.pin(&pins).unwrap();
    let held = content_hash(&m);
    for (table, id, names) in cols {
        for n in names {
            let sql = format!("UPDATE {table} SET {n}=0.125 WHERE id=?1");
            assert!(m.sql().execute(&sql, [id]).is_err(), "{table}.{n} is not held");
        }
    }
    assert!(m.set_wall_bulge(w, 0.2).is_err());
    assert_eq!(held, content_hash(&m));
    m.unpin(&pins).unwrap();
    m.set_wall_bulge(w, 0.2).unwrap();
    clean(&m);
}

/// The heights only a hand edits, one at a time, and every lift in place.
#[test]
fn a_pin_holds_the_heights_a_hand_edits() {
    use ddc_model::{
        BeamLayout, BeamSystemSpec, BraceSpec, CurtainSpec, FootingSpec, FootingStep, GridLines,
        Just, MullionSection, RaftSpec, RampSpec, ShaftSpec, StairSpec,
    };
    let (mut m, b) = base();
    let w = m.add_wall(&wall(&b, b.l1, (0.0, 0.0), (5.0, 0.0))).unwrap();
    let door = m.add_opening(w, &door(1.0)).unwrap();
    let c = m.add_column(&column(&b, (9.0, 1.0))).unwrap();
    let (l1, st) = (b.l1, b.st);
    let slab = SlabSpec { level: l1, slab_type: st, offset: 0.0, outer: square(0.0, 20.0, 4.0), holes: vec![] };
    let s = m.add_slab(&slab).unwrap();
    let ceiling =
        CeilingSpec { level: l1, slab_type: st, height: 2.5, outer: square(10.0, 20.0, 4.0), holes: vec![] };
    let ce = m.add_ceiling(&ceiling).unwrap();
    let roof = RoofSpec {
        level: b.l2,
        slab_type: st,
        offset: 0.0,
        overhang: 0.25,
        fascia: 0.2,
        kind: RoofKind::Footprint {
            ring: square(20.0, 20.0, 6.0),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    };
    let r = m.add_roof(&roof).unwrap();
    let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
    let curtain = CurtainSpec {
        level: l1,
        name: "CW".into(),
        a: (0.0, 40.0),
        b: (6.0, 40.0),
        bulge: 0.0,
        base_offset: 0.0,
        height: 3.0,
        u: GridLines::Spacing(1.5),
        v: GridLines::Spacing(1.0),
        interior: sec,
        border: sec,
        lines: Default::default(),
        top: vec![],
    };
    let cw = m.add_curtain_wall(&curtain).unwrap();
    let stair = m.add_stair(&StairSpec::straight(l1, b.l2, (10.0, 40.0), 0.0)).unwrap();
    let shaft = ShaftSpec {
        level: l1,
        top_level: b.l2,
        base_offset: -0.5,
        top_offset: 0.5,
        ring: square(30.0, 40.0, 1.0),
    };
    let sh = m.add_shaft(&shaft).unwrap();
    let raft = RaftSpec {
        level: l1,
        ring: square(40.0, 0.0, 5.0),
        thickness: 0.3,
        edge_width: 0.0,
        edge_depth: 0.0,
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    let rf = m.add_raft(&raft).unwrap();
    let mut ramp = RampSpec::new(l1, None, vec![(50.0, 0.0), (60.0, 0.0)]);
    ramp.top_offset = 0.5;
    let rm = m.add_ramp(&ramp).unwrap();
    let system = BeamSystemSpec {
        level: l1,
        member_type: b.bt,
        ring: square(50.0, 20.0, 5.0),
        holes: vec![],
        start_edge: None,
        z: 3.0,
        angle: 0.0,
        spacing: 1.5,
        layout: BeamLayout::FixedStart,
        end_gap: 0.01,
        zjust: Just::Pos,
    };
    let bs = m.add_beam_system(&system).unwrap();
    let brace = BraceSpec {
        level: l1,
        member_type: b.bt,
        a: (70.0, 0.0, 0.0),
        b: (73.0, 0.0, 3.0),
        start: None,
        end: None,
        rotation: 0.0,
    };
    let br = m.add_brace(&brace).unwrap();
    let foot = FootingSpec {
        level: l1,
        column: None,
        at: (80.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.2, l: 0.8, h: 0.5 }],
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    let f = m.add_footing(&foot).unwrap();
    // (table, id, lift target, columns the pin holds at the row)
    let rows: [(&str, i64, Target, &[&str]); 14] = [
        ("wall", w, Target::Wall(w), &["base_offset"]),
        ("curtain_wall", cw, Target::Curtain(cw), &["base_offset"]),
        ("col", c, Target::Column(c), &["base_offset"]),
        ("slab", s, Target::Slab(s), &["offset"]),
        ("ceiling", ce, Target::Ceiling(ce), &["height"]),
        ("roof", r, Target::Roof(r), &["offset"]),
        ("stair", stair, Target::Stair(stair), &["base_offset"]),
        ("shaft", sh, Target::Shaft(sh), &["base_offset"]),
        ("raft", rf, Target::Raft(rf), &["top_offset"]),
        ("ramp", rm, Target::Ramp(rm), &["base_offset"]),
        ("beam_system", bs, Target::BeamSystem(bs), &["z"]),
        ("brace", br, Target::Brace(br), &["az", "bz"]),
        // their height follows a host or is a size: only a lift is refused
        ("iso_footing", f, Target::Footing(f), &[]),
        ("opening", door, Target::Opening(door), &[]),
    ];
    let pins: Vec<(&str, i64)> = rows.iter().map(|x| (x.0, x.1)).collect();
    m.pin(&pins).unwrap();
    let held = content_hash(&m);
    let mut loose = vec![];
    for (table, id, target, names) in rows {
        for n in names {
            let sql = format!("UPDATE {table} SET {n}=0.125 WHERE id=?1");
            if m.sql().execute(&sql, [id]).is_ok() {
                loose.push(format!("{table}.{n}"));
            }
        }
        if m.lift_elements(&[target], 0.25).is_ok() {
            loose.push(format!("lift {table}"));
        }
    }
    assert!(loose.is_empty(), "not held: {loose:?}");
    assert_eq!(held, content_hash(&m));
    // a pinned one refuses the lift of the whole selection
    m.unpin(&[("slab", s)]).unwrap();
    let held = content_hash(&m);
    assert!(m.lift_elements(&[Target::Slab(s), Target::Wall(w)], 0.25).is_err());
    assert_eq!(held, content_hash(&m));
    m.unpin(&pins).unwrap();
    let free = content_hash(&m);
    let all: Vec<Target> = rows.iter().map(|x| x.2).collect();
    m.lift_elements(&all, 0.25).unwrap();
    clean(&m);
    m.undo().unwrap();
    assert_eq!(free, content_hash(&m));
}

/// The end of a pinned brace on a host follows the height of the host; its free end is held.
#[test]
fn a_pinned_brace_follows_its_host_in_height() {
    use ddc_model::{Anchor, BraceSpec, MemberHost};
    let (mut m, b) = base();
    let bm = m.add_beam(&beam(&b, (0.0, 4.0), (6.0, 4.0))).unwrap();
    let brace = BraceSpec {
        level: b.l1,
        member_type: b.bt,
        a: (0.0, 0.0, 0.0),
        b: (3.0, 4.0, 0.0),
        start: None,
        end: Some(Anchor { host: MemberHost::Beam, id: bm, t: 0.5 }),
        rotation: 0.0,
    };
    let br = m.add_brace(&brace).unwrap();
    // any later edit brings the stored end onto the beam
    m.lift_elements(&[Target::Beam(bm)], 0.25).unwrap();
    m.pin(&[("brace", br)]).unwrap();
    let ends = |m: &Model| -> (f64, f64) {
        m.sql()
            .query_row("SELECT az,bz FROM brace WHERE id=?1", [br], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    };
    let before = ends(&m);
    m.lift_elements(&[Target::Beam(bm)], 0.5).unwrap();
    let after = ends(&m);
    assert_eq!(after.0, before.0);
    assert!((after.1 - before.1 - 0.5).abs() < 1e-9, "{before:?} {after:?}");
    assert!(m.sql().execute("UPDATE brace SET az=0.125 WHERE id=?1", [br]).is_err());
    clean(&m);
}

/// These edits rewrite the whole row: the pin holds its place and lets the rest through.
#[test]
fn a_pin_holds_the_place_when_an_edit_rewrites_the_row() {
    use ddc_model::{FootingSpec, FootingStep};
    let (mut m, b) = base();
    let bm = m.add_beam(&beam(&b, (0.0, 4.0), (5.0, 4.0))).unwrap();
    let mut turned = column(&b, (9.0, 1.0));
    turned.rotation = 0.5;
    let c = m.add_column(&turned).unwrap();
    let foot = FootingSpec {
        level: b.l1,
        column: Some(c),
        at: (0.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.2, l: 0.8, h: 0.5 }],
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    let f = m.add_footing(&foot).unwrap();
    m.pin(&[("beam", bm), ("iso_footing", f)]).unwrap();
    let held = content_hash(&m);
    let spec = m.beam(bm).unwrap();
    type Change = fn(&mut BeamSpec);
    let moves: [Change; 4] = [
        |s| s.a.2 = 0.5,
        |s| s.b.0 = 6.0,
        |s| s.bulge = 0.2,
        |s| s.rotation = 0.3,
    ];
    for (k, change) in moves.into_iter().enumerate() {
        let mut s = spec.clone();
        change(&mut s);
        assert!(m.update_beam(bm, &s).is_err(), "change {k} went through");
    }
    let mut s = foot.clone();
    s.rotation = 0.3;
    assert!(m.update_footing(f, &s).is_err());
    assert_eq!(held, content_hash(&m));
    // what is not its place is edited as before
    let mut s = spec.clone();
    s.member_type = b.ct;
    m.update_beam(bm, &s).unwrap();
    m.undo().unwrap();
    assert_eq!(held, content_hash(&m));
    // the footing stays where it is when its column goes
    m.delete_column(c).unwrap();
    clean(&m);
    m.undo().unwrap();
    m.undo().unwrap();
    s = spec;
    s.a.2 = 0.5;
    m.update_beam(bm, &s).unwrap();
    assert_eq!(m.beam(bm).unwrap().a.2, 0.5);
    clean(&m);
}

#[test]
fn a_group_definition_does_not_depend_on_the_file_of_its_model() {
    let def = || {
        let (mut m, b) = base();
        let items = apartment(&mut m, &b);
        let (g, _) = m.group_create("Unit", &items).unwrap();
        m.sql().query_row("SELECT def FROM el_group WHERE id=?1", [g], |r| r.get::<_, String>(0)).unwrap()
    };
    // two models, two clipboard tokens: the stored definitions are the same text
    assert_eq!(def(), def());
}

#[test]
fn a_pasted_parameter_does_not_take_the_number_of_a_deleted_one() {
    use ddc_model::{PVal, ParamSet, ParamSpec, ParamType};
    let param = |m: &mut Model, name: &str| {
        m.add_param(&ParamSpec {
            name: name.into(),
            ptype: ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        })
        .unwrap()
    };
    let (mut from, b) = base();
    let w = from.add_wall(&wall(&b, b.l1, (0.0, 0.0), (5.0, 0.0))).unwrap();
    let p = param(&mut from, "Pasted");
    let set = ParamSet { param: p, kind: "wall".into(), id: w, value: Some(PVal::Text("x".into())) };
    from.set_param_values(&[set]).unwrap();
    let clip = from.clip_copy(&[("wall", w)]).unwrap();

    let (mut m, b) = base();
    let gone = param(&mut m, "Gone");
    m.delete_param(gone).unwrap();
    let before = content_hash(&m);
    m.clip_paste(&clip, &PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(b.l1) }).unwrap();
    let got = m.params().unwrap();
    assert_eq!(got[0].spec.name, "Pasted");
    assert!(got[0].id > gone);
    let new: i64 = m.sql().query_row("SELECT max(id) FROM wall", [], |r| r.get(0)).unwrap();
    assert_eq!(m.param_value(got[0].id, "wall", new).unwrap(), Some(PVal::Text("x".into())));
    m.undo().unwrap();
    assert_eq!(content_hash(&m), before);
}
