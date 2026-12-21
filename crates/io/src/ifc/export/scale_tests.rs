// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Export time at 100k and 250k elements: the same office storeys as the app's scale budget
//! (walls, doors and windows, columns, a slab and rooms per storey). `ifc_export_profile` prints
//! the time of every export phase (`IFC-PROFILE`), run in release by the perf job.

use ddc_model::{ColumnSpec, LayerSpec, Model, OpeningSpec, RoomSpec, SlabSpec, Swing, WallSpec};
use web_time::Instant;

/// Room cells of a storey along x and y, and the cell size, m.
const CX: f64 = 6.0;
const CY: f64 = 5.0;
const STOREY: f64 = 3.5;

/// Adds one storey, turned by `turn` degrees about the origin; returns its walls.
fn storey(m: &mut Model, level: i64, types: (i64, i64, i64), nx: usize, ny: usize, turn: f64) -> Vec<i64> {
    let (wt, st, mt) = types;
    let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.2, wall_type: wt, offset0: None };
    let (s, c) = turn.to_radians().sin_cos();
    let turned = |x: f64, y: f64| (x * c - y * s, x * s + y * c);
    let at = |i: usize, j: usize| turned(i as f64 * CX, j as f64 * CY);
    let (mut walls, mut inner) = (vec![], vec![]);
    for j in 0..=ny {
        for i in 0..nx {
            walls.push(wall(at(i, j), at(i + 1, j)));
            inner.push(j > 0 && j < ny);
        }
    }
    for i in 0..=nx {
        for j in 0..ny {
            walls.push(wall(at(i, j), at(i, j + 1)));
            inner.push(i > 0 && i < nx);
        }
    }
    let ids = m.add_walls(&walls).unwrap();
    let open = |along, width, sill, height, kind: &str| OpeningSpec { along, width, sill, height, kind: kind.into() };
    let ops: Vec<_> = ids
        .iter()
        .zip(&inner)
        .enumerate()
        .filter(|(k, (_, inner))| !**inner || k % 2 == 0)
        .map(|(_, (w, inner))| {
            let o = if *inner { open(2.0, 0.9, 0.0, 2.1, "door") } else { open(1.5, 1.8, 0.9, 1.5, "window") };
            (*w, o, Swing::default())
        })
        .collect();
    m.add_openings_with(&ops).unwrap();
    let cols: Vec<_> = (0..=nx)
        .flat_map(|i| (0..=ny).map(move |j| (i, j)))
        .map(|(i, j)| ColumnSpec {
            level,
            top_level: None,
            member_type: mt,
            structural: true,
            at: turned(i as f64 * CX + 0.8, j as f64 * CY + 0.8),
            base_offset: 0.0,
            top_offset: 3.2,
            rotation: turn.to_radians(),
            top_at: None,
        })
        .collect();
    m.add_columns(&cols).unwrap();
    m.add_slab(&SlabSpec { level, slab_type: st, offset: 0.0, outer: vec![at(0, 0), at(nx, 0), at(nx, ny), at(0, ny)], holes: vec![] })
        .unwrap();
    let rooms: Vec<_> = (0..nx)
        .flat_map(|i| (0..ny).map(move |j| (i, j)))
        .map(|(i, j)| RoomSpec {
            level,
            name: "Office".into(),
            number: format!("{level}.{}", i * ny + j + 1),
            point: turned((i as f64 + 0.5) * CX, (j as f64 + 0.5) * CY),
            height: 3.0,
        })
        .collect();
    m.add_rooms(&rooms).unwrap();
    ids
}

/// The types every storey uses.
fn types(m: &mut Model) -> (i64, i64, i64) {
    let l = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
    (
        m.add_wall_type("Bench W", &[l("gypsum", 0.0125), l("concrete", 0.15), l("gypsum", 0.0125)]).unwrap(),
        m.add_slab_type("Bench S", &[l("concrete", 0.25)]).unwrap(),
        m.add_catalog_member_type("R 400x400").unwrap(),
    )
}

fn count(m: &Model) -> i64 {
    ["wall", "opening", "col", "slab", "room"]
        .iter()
        .filter_map(|t| m.sql().query_row(&format!("SELECT COUNT(*) FROM \"{t}\""), [], |r| r.get::<_, i64>(0)).ok())
        .sum()
}

/// A model of at least `target` elements, storeys of `nx` x `ny` rooms.
pub(super) fn office(target: i64, nx: usize, ny: usize) -> Model {
    office_turned(target, nx, ny, 0.0)
}

fn office_turned(target: i64, nx: usize, ny: usize, turn: f64) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let mut k = 0;
    while count(&m) < target {
        let lv = m.add_level(&format!("L{k}"), k as f64 * STOREY).unwrap();
        storey(&mut m, lv, ty, nx, ny, turn);
        k += 1;
    }
    m
}

fn export_secs(m: &Model) -> f64 {
    let path = std::env::temp_dir().join(format!("ddc_ifc_speed_{}.ifc", std::process::id()));
    let t = Instant::now();
    crate::ifc::export_ifc_file(m, &path, "speed.ifc", None).unwrap();
    let secs = t.elapsed().as_secs_f64();
    let _ = std::fs::remove_file(&path);
    secs
}

#[test]
#[ignore = "heavy, release: perf job"]
fn ifc_export_profile() {
    let n: i64 = std::env::var("DDC_IFC_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    for turn in [0.0, 27.3] {
        profile_of(n, turn);
    }
}

fn profile_of(n: i64, turn: f64) {
    let t = Instant::now();
    let m = office_turned(n, 50, 45, turn);
    eprintln!("IFC-PROFILE turned {turn}: built {} elements in {:.1} s", count(&m), t.elapsed().as_secs_f64());
    ddc_model::perf::enable(true);
    let _ = ddc_model::perf::take();
    let secs = export_secs(&m);
    let mut ph = ddc_model::perf::take();
    ph.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    for p in ph.iter().take(25) {
        eprintln!("IFC-PROFILE {:<22} {:>9.0} ms x{}", p.name, p.ms, p.calls);
    }
    eprintln!("IFC-PROFILE export of {n}: {secs:.2} s");
}

/// The regions of a level take the same few queries on a small storey and on a big one.
#[test]
fn the_wall_regions_of_a_level_take_a_fixed_number_of_queries() {
    use ddc_model::sql_count;
    let count = |nx, ny| {
        let mut m = office(1, nx, ny);
        let walls: i64 = m.sql().query_row("SELECT COUNT(*) FROM wall", [], |r| r.get(0)).unwrap();
        let level: i64 = m.sql().query_row("SELECT id FROM level WHERE name='L0'", [], |r| r.get(0)).unwrap();
        m.count_sql().unwrap();
        sql_count::take();
        assert_eq!(m.wall_regions(level).unwrap().len(), nx * ny);
        let n = sql_count::take().statements;
        eprintln!("WALL-REGIONS {walls} walls: {n} statements");
        n
    };
    let (small, big) = (count(3, 2), count(12, 10));
    assert!(small > 0 && small == big, "{small} statements on a small storey, {big} on a big one");
}

/// Levels read in one pass give the regions each gives alone, also when their walls' ids mix.
#[test]
fn the_regions_of_all_levels_are_those_of_each_level() {
    let m = office_turned(300, 4, 3, 27.3);
    let levels: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM level ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
    };
    let same = || {
        let all = m.wall_regions_many(&levels).unwrap();
        let alone: Vec<_> = levels.iter().map(|l| m.wall_regions(*l).unwrap()).collect();
        assert_eq!(all, alone);
        all.iter().map(Vec::len).collect::<Vec<_>>()
    };
    let before = same();
    assert!(before.iter().filter(|n| **n == 12).count() >= 3, "{before:?}");
    // every seventh wall of the last two levels changes places
    let (a, b) = (levels[levels.len() - 1], levels[levels.len() - 2]);
    m.sql().execute("UPDATE wall SET level=CASE level WHEN ?1 THEN ?2 ELSE ?1 END WHERE level IN (?1,?2) AND id%7=0", [a, b]).unwrap();
    assert_ne!(same(), before);
}

/// Every wall that bounds a room is related to it, as the model's own boundaries say.
#[test]
fn the_space_boundaries_are_the_models_room_boundaries() {
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let lv = m.add_level("L0", 0.0).unwrap();
    storey(&mut m, lv, ty, 6, 5, 0.0);
    let rooms: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM room ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
    };
    assert_eq!(rooms.len(), 30);
    let expected: usize = rooms.iter().map(|r| m.room_boundaries(*r).unwrap().len()).sum();
    assert_eq!(expected, 30 * 4, "every room of the grid has four walls");
    let text = crate::ifc::export_ifc(&m).unwrap();
    assert_eq!(text.matches("=IFCRELSPACEBOUNDARY(").count(), expected);
}

/// `'<22 GlobalId characters>'` becomes `'G'`: ids differ between two builds of the same model.
fn normalise(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < b.len() {
        let is_id = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
        if b[i] == b'\'' && i + 23 < b.len() && b[i + 1..i + 23].iter().all(|c| is_id(*c)) && b[i + 23] == b'\'' {
            out.push_str("'G'");
            i += 24;
        } else {
            let ch = line[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[test]
fn global_ids_are_normalised_and_other_text_is_kept() {
    let id = "0aB_$9zZ0aB_$9zZ0aB_$9";
    assert_eq!(id.len(), 22);
    let line = format!("#5=IFCWALL('{id}',#2,'Wall 22 chars xxxxxxxxxx',$);");
    assert_eq!(normalise(&line), "#5=IFCWALL('G',#2,'Wall 22 chars xxxxxxxxxx',$);");
    assert_eq!(normalise("#1=IFCLABEL('Grüße');"), "#1=IFCLABEL('Grüße');");
}

/// Lines, bytes, hash of the normalised lines in order, and an order-free hash of the export of `m`.
fn digest(m: &Model, n: i64) -> (u64, u64, String, u64) {
    use sha2::{Digest, Sha256};
    use std::io::BufRead;
    let path = std::env::temp_dir().join(format!("ddc_ifc_digest_{}_{n}.ifc", std::process::id()));
    crate::ifc::export_ifc_file(m, &path, "digest.ifc", None).unwrap();
    let (mut ordered, mut multiset, mut lines) = (Sha256::new(), 0u64, 0u64);
    for l in std::io::BufReader::new(std::fs::File::open(&path).unwrap()).lines() {
        let l = normalise(&l.unwrap());
        ordered.update(l.as_bytes());
        ordered.update(b"\n");
        let h = Sha256::digest(l.as_bytes());
        multiset = multiset.wrapping_add(u64::from_le_bytes(h[..8].try_into().unwrap()));
        lines += 1;
    }
    let bytes = std::fs::metadata(&path).unwrap().len();
    let _ = std::fs::remove_file(&path);
    let ordered: String = ordered.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();
    (lines, bytes, ordered, multiset)
}

/// The sample model's export, normalised, is what the exporter wrote before the room boundaries
/// came from one grid index and the per-wall queries became per-level ones (hash taken from the
/// pre-fix code on the same build, `fix/ifc-export-speed-209-ref3`; the release build on Linux has
/// other counts, the hash is only comparable on one build). A deliberate change of the exporter's output
/// changes these numbers: update them in the same commit and say why.
#[test]
fn the_sample_export_is_the_one_the_exporter_wrote_before_the_speed_fixes() {
    let m = office(1_500, 8, 6);
    let (lines, bytes, ordered, multiset) = digest(&m, 1_500);
    assert_eq!(
        (lines, bytes, ordered.as_str(), multiset),
        (69_222, 4_404_390, "61f9f843bba41654", 6_524_792_651_122_610_390),
    );
}

/// One line per size (`IFC-DIGEST`): run on two commits, equal lines mean the same file.
#[test]
#[ignore = "heavy, release: perf job"]
fn ifc_export_digest() {
    // Files written by other programs (tests/data/ifc_samples). The import of some starts a ring at
    // another vertex on every run, so all the exports a file can give are listed.
    for name in ["building-architecture.ifc", "building-hvac.ifc", "style_a_ifc4.ifc", "style_b_ifc2x3.ifc"] {
        let file = std::path::Path::new("tests/data/ifc_samples").join(name);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..400 {
            let mut m = Model::open(":memory:").unwrap();
            crate::ifc::import_ifc_file(&mut m, &file).unwrap();
            let levels: Vec<i64> = {
                let mut st = m.sql().prepare("SELECT id FROM level ORDER BY id").unwrap();
                st.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect()
            };
            let regions: usize = m.wall_regions_many(&levels).unwrap().iter().map(Vec::len).sum();
            let walls: i64 = m.sql().query_row("SELECT COUNT(*) FROM wall", [], |r| r.get(0)).unwrap();
            let (lines, bytes, ordered, multiset) = digest(&m, 0);
            seen.insert(format!("walls={walls} regions={regions} lines={lines} bytes={bytes} ordered={ordered} multiset={multiset:016x}"));
        }
        for d in seen {
            eprintln!("IFC-DIGEST {name} {d}");
        }
    }
    let big: i64 = std::env::var("DDC_IFC_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    for (n, nx, ny, turn) in [(1_500, 8, 6, 0.0), (1_500, 8, 6, 27.3), (big, 50, 45, 0.0), (big, 50, 45, 27.3)] {
        let m = office_turned(n, nx, ny, turn);
        let (lines, bytes, ordered, multiset) = digest(&m, n);
        eprintln!("IFC-DIGEST n={n} turned={turn} lines={lines} bytes={bytes} ordered={ordered} multiset={multiset:016x}");
    }
}
