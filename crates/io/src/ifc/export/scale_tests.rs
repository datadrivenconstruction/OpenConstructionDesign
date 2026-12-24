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

/// Adds one storey; returns its walls.
fn storey(m: &mut Model, level: i64, types: (i64, i64, i64), nx: usize, ny: usize) -> Vec<i64> {
    let (wt, st, mt) = types;
    let wall = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.2, wall_type: wt, offset0: None };
    let at = |i: usize, j: usize| (i as f64 * CX, j as f64 * CY);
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
            at: (i as f64 * CX + 0.8, j as f64 * CY + 0.8),
            base_offset: 0.0,
            top_offset: 3.2,
            rotation: 0.0,
            top_at: None,
        })
        .collect();
    m.add_columns(&cols).unwrap();
    let (w, h) = at(nx, ny);
    m.add_slab(&SlabSpec { level, slab_type: st, offset: 0.0, outer: vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)], holes: vec![] })
        .unwrap();
    let rooms: Vec<_> = (0..nx)
        .flat_map(|i| (0..ny).map(move |j| (i, j)))
        .map(|(i, j)| RoomSpec {
            level,
            name: "Office".into(),
            number: format!("{level}.{}", i * ny + j + 1),
            point: ((i as f64 + 0.5) * CX, (j as f64 + 0.5) * CY),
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
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let mut k = 0;
    while count(&m) < target {
        let lv = m.add_level(&format!("L{k}"), k as f64 * STOREY).unwrap();
        storey(&mut m, lv, ty, nx, ny);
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
    let t = Instant::now();
    let m = office(n, 50, 45);
    eprintln!("IFC-PROFILE built {} elements in {:.1} s", count(&m), t.elapsed().as_secs_f64());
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

/// Every wall that bounds a room is related to it, as the model's own boundaries say.
#[test]
fn the_space_boundaries_are_the_models_room_boundaries() {
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let lv = m.add_level("L0", 0.0).unwrap();
    storey(&mut m, lv, ty, 6, 5);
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

/// The writer as the header named it when the hashes were taken: a release changes only this name.
const PINNED_WRITER: &str = "DDC OpenConstructionDesign 2.0.8";

/// Lines, bytes, hash of the normalised lines in order, and an order-free hash.
type Sums = (u64, u64, String, u64);

/// The sums of the export of `m`.
fn digest(m: &Model, n: i64) -> Sums {
    let path = std::env::temp_dir().join(format!("ddc_ifc_digest_{}_{n}.ifc", std::process::id()));
    crate::ifc::export_ifc_file(m, &path, "digest.ifc", None).unwrap();
    let bytes = std::fs::metadata(&path).unwrap().len();
    let sums = digest_of(std::io::BufReader::new(std::fs::File::open(&path).unwrap()), bytes);
    let _ = std::fs::remove_file(&path);
    sums
}

fn digest_of(text: impl std::io::BufRead, mut bytes: u64) -> Sums {
    use sha2::{Digest, Sha256};
    let writer = format!("{} {}", crate::ifc::step::SOFTWARE, crate::ifc::step::VERSION);
    let (mut ordered, mut multiset, mut lines) = (Sha256::new(), 0u64, 0u64);
    for l in text.lines() {
        let l = l.unwrap();
        let named = l.matches(writer.as_str()).count() as u64;
        bytes = bytes + named * PINNED_WRITER.len() as u64 - named * writer.len() as u64;
        let l = normalise(&l.replace(&writer, PINNED_WRITER));
        ordered.update(l.as_bytes());
        ordered.update(b"\n");
        let h = Sha256::digest(l.as_bytes());
        multiset = multiset.wrapping_add(u64::from_le_bytes(h[..8].try_into().unwrap()));
        lines += 1;
    }
    let ordered: String = ordered.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();
    (lines, bytes, ordered, multiset)
}

/// The sample model's export, normalised, is what the exporter wrote before the room boundaries
/// came from one grid index and the per-wall queries became per-level ones (hash taken from the
/// pre-fix code on the same build, `fix/ifc-export-speed-209-ref3`; the release build on Linux has
/// other counts, the hash is only comparable on one build). A deliberate change of the exporter's output
/// changes these numbers: update them in the same commit and say why.
/// 2.1.1 adds one line: the IfcSIUnit of mass in the unit assignment; later ids move up by one.
#[test]
fn the_sample_export_is_the_one_the_exporter_wrote_before_the_speed_fixes() {
    let m = office(1_500, 8, 6);
    let (lines, bytes, ordered, multiset) = digest(&m, 1_500);
    assert_eq!(
        (lines, bytes, ordered.as_str(), multiset),
        (69_223, 4_404_443, "23d7c8936eb510d5", 10_440_273_219_927_416_091),
    );
}

/// `text` as it was before the mass unit: its line and its place in the assignment taken out, the
/// later ids moved back by one. Ids inside quoted text are left alone.
fn without_mass_unit(text: &str) -> String {
    let unit = text.lines().find(|l| l.ends_with("=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);")).expect("no mass unit");
    let id: u64 = unit[1..unit.find('=').unwrap()].parse().unwrap();
    let mut out = String::with_capacity(text.len());
    for l in text.split_inclusive('\n').filter(|l| l.trim_end() != unit) {
        let l = if l.contains("=IFCUNITASSIGNMENT(") { l.replace(&format!(",#{id})"), ")") } else { l.to_string() };
        let (mut quoted, mut rest) = (false, l.as_str());
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            out.push(c);
            quoted ^= c == '\'';
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            if c == '#' && !quoted && end > 0 {
                let n: u64 = rest[..end].parse().unwrap();
                assert_ne!(n, id, "the mass unit is used elsewhere: {l}");
                out.push_str(&(n - u64::from(n > id)).to_string());
                rest = &rest[end..];
            }
        }
    }
    out
}

/// Without its mass unit the export is, byte for byte after `normalise`, the one of 2.1.0.
#[test]
fn the_mass_unit_is_all_that_changed_in_the_sample_export() {
    let path = std::env::temp_dir().join(format!("ddc_ifc_mass_{}.ifc", std::process::id()));
    crate::ifc::export_ifc_file(&office(1_500, 8, 6), &path, "digest.ifc", None).unwrap();
    let old = without_mass_unit(&std::fs::read_to_string(&path).unwrap());
    let _ = std::fs::remove_file(&path);
    let (lines, bytes, ordered, multiset) = digest_of(old.as_bytes(), old.len() as u64);
    assert_eq!(
        (lines, bytes, ordered.as_str(), multiset),
        (69_222, 4_404_390, "61f9f843bba41654", 6_524_792_651_122_610_390),
    );
}

/// One line per size (`IFC-DIGEST`): run on two commits, equal lines mean the same file.
#[test]
#[ignore = "heavy, release: perf job"]
fn ifc_export_digest() {
    let big: i64 = std::env::var("DDC_IFC_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    for (n, nx, ny) in [(1_500, 8, 6), (big, 50, 45)] {
        let m = office(n, nx, ny);
        let (lines, bytes, ordered, multiset) = digest(&m, n);
        eprintln!("IFC-DIGEST n={n} lines={lines} bytes={bytes} ordered={ordered} multiset={multiset:016x}");
    }
}

/// Everything a reader gets from the sample: entity counts, and the rows its import makes.
#[test]
fn a_placement_without_axis_loses_nothing() {
    let path = std::env::temp_dir().join(format!("ddc_ifc_axis_{}.ifc", std::process::id()));
    crate::ifc::export_ifc_file(&office(1_500, 8, 6), &path, "digest.ifc", None).unwrap();
    let new = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let z = new.lines().find(|l| l.ends_with("=IFCDIRECTION((0.,0.,1.));")).expect("no +z");
    let z = &z[..z.find('=').unwrap()];
    let mut old = String::with_capacity(new.len() + 100_000);
    let (mut restored, mut types) = (0, std::collections::BTreeMap::<&str, usize>::new());
    for l in new.split_inclusive('\n') {
        if let Some((_, r)) = l.split_once('=') {
            *types.entry(r.split('(').next().unwrap_or_default()).or_default() += 1;
        }
        match l.trim_end().strip_suffix(",$,$);").filter(|h| h.contains("=IFCAXIS2PLACEMENT3D(#")) {
            Some(head) => {
                restored += 1;
                old.push_str(&format!("{head},{z},$);{}", &l[l.trim_end().len()..]));
            }
            None => old.push_str(l),
        }
    }
    for (t, n) in &types {
        eprintln!("IFC-TYPE {t} {n}");
    }
    eprintln!("IFC-AXIS restored={restored} of {}", types["IFCAXIS2PLACEMENT3D"]);
    // printed: the raw line of a tree without f3623d37d must equal the restored line here
    for (what, text) in [("RAW", &new), ("RESTORED", &old)] {
        let (lines, bytes, ordered, multiset) = digest_of(text.as_bytes(), text.len() as u64);
        eprintln!("IFC-{what} lines={lines} bytes={bytes} ordered={ordered} multiset={multiset}");
    }
    let read = |text: &str| {
        let mut m = Model::open(":memory:").unwrap();
        crate::ifc::import_ifc(&mut m, text.as_bytes()).unwrap();
        m
    };
    let (a, b) = (read(&new), read(&old));
    let dump = |m: &Model, t: &str| -> Vec<String> {
        let mut q = m.sql().prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = q.column_count();
        let mut rows: Vec<String> = q
            .query_map([], |r| Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|")))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.sort();
        rows
    };
    let mut q = a.sql().prepare("SELECT name FROM sqlite_master WHERE type='table'").unwrap();
    let tables: Vec<String> = q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let mut differ = vec![];
    for t in &tables {
        let (x, y) = (dump(&a, t), dump(&b, t));
        eprintln!("IFC-ROWS {t} {} {}", x.len(), y.len());
        if x != y {
            differ.push(t.clone());
        }
    }
    eprintln!("IFC-DIFFER {differ:?}");
    assert!(dump(&a, "wall").len() > 0);
    assert!(differ.iter().all(|t| t.contains("log") || t.contains("meta") || t.contains("undo")), "{differ:?}");
    panic!("probe: shows the printed lines");
}

/// Axis is left out only where it was +z: a sloped beam and a leaning column come back as made.
#[test]
fn a_placement_without_axis_keeps_a_tilted_element() {
    use ddc_model::{BeamJoin, BeamSpec, Just, MemberShape};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let mt = m.add_member_type("B", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
    let beam = BeamSpec {
        top_level: None,
        level: lv,
        member_type: mt,
        a: (0.0, 1.0, 3.0),
        b: (4.0, 2.0, 4.5),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Center,
        rotation: 0.3,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    };
    m.add_beam(&beam).unwrap();
    let column = ColumnSpec { level: lv, top_level: None, member_type: mt, structural: true, at: (6.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: Some((6.8, 0.5)) };
    m.add_column(&column).unwrap();
    let new = crate::ifc::export_ifc(&m).unwrap();
    let z = new.lines().find(|l| l.ends_with("=IFCDIRECTION((0.,0.,1.));")).expect("no +z");
    let z = &z[..z.find('=').unwrap()];
    let (mut old, mut tilted) = (String::new(), 0);
    for l in new.split_inclusive('\n') {
        if let Some((_, args)) = l.trim_end().split_once("=IFCAXIS2PLACEMENT3D(") {
            let a: Vec<&str> = args.trim_end_matches(");").split(',').collect();
            assert_eq!(a[1] == "$", a[2] == "$", "Axis and RefDirection both or neither: {l}");
            tilted += usize::from(a[1] != "$" && a[1] != z);
        }
        match l.trim_end().strip_suffix(",$,$);").filter(|h| h.contains("=IFCAXIS2PLACEMENT3D(#")) {
            Some(head) => old.push_str(&format!("{head},{z},$);{}", &l[l.trim_end().len()..])),
            None => old.push_str(l),
        }
    }
    eprintln!("IFC-TILTED {tilted}");
    assert!(new.contains(",$,$);"), "no placement without axes");
    for text in [&new, &old] {
        let mut back = Model::open(":memory:").unwrap();
        crate::ifc::import_ifc(&mut back, text.as_bytes()).unwrap();
        let id = |table: &str| -> i64 { back.sql().query_row(&format!("SELECT id FROM {table}"), [], |r| r.get(0)).unwrap() };
        let b = back.beam(id("beam")).unwrap();
        let c = back.column(id("col")).unwrap();
        let near = |p: (f64, f64, f64), q: (f64, f64, f64)| (p.0 - q.0).abs() + (p.1 - q.1).abs() + (p.2 - q.2).abs() < 1e-6;
        assert!(near(b.a, beam.a) && near(b.b, beam.b) && (b.rotation - beam.rotation).abs() < 1e-9, "{b:?}");
        assert_eq!((c.at, c.top_at, c.top_offset), (column.at, column.top_at, column.top_offset));
    }
}
