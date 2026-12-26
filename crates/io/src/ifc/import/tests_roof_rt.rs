// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Our own roofs through IFC and back: volume, area, position, class and layers.

use super::*;
use crate::ifc::{IfcOptions, IfcSchema};
use ddc_geom::math::v2;
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_model::{LayerSpec, OpeningHost, RoofKind, RoofSpec, ShaftSpec, SkylightSpec};

const SCHEMAS: [IfcSchema; 2] = [IfcSchema::Ifc4, IfcSchema::Ifc2x3];

type Build = fn(&mut Model, i64, i64);

#[derive(Debug)]
struct Shot {
    roofs: usize,
    kinds: Vec<std::mem::Discriminant<RoofKind>>,
    meshes: usize,
    volume: f64,
    area: f64,
    lo: [f64; 3],
    hi: [f64; 3],
    centre: [f64; 3],
    layers: Vec<(String, f64)>,
}

fn roof_ids(m: &Model) -> Vec<i64> {
    let mut st = m.sql().prepare("SELECT id FROM roof ORDER BY id").unwrap();
    let rows = st.query_map([], |r| r.get::<_, i64>(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// Everything that stands for a roof: roof elements and meshes named after one.
fn shot(m: &Model) -> Shot {
    let ids = roof_ids(m);
    let mut bodies: Vec<_> = ids.iter().map(|&i| m.roof_mesh(i).unwrap()).collect();
    let meshes: Vec<_> = m.imported_meshes(None).unwrap().into_iter().filter(|x| x.name.starts_with("Roof")).collect();
    let n = meshes.len();
    bodies.extend(meshes.into_iter().map(|x| x.mesh));
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let (mut volume, mut sum, mut points) = (0.0, [0.0; 3], 0.0);
    for b in &bodies {
        volume += b.volume();
        for t in &b.triangles {
            for &i in t {
                let p = b.positions[i as usize];
                for (k, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                    lo[k] = lo[k].min(c);
                    hi[k] = hi[k].max(c);
                    sum[k] += c;
                }
                points += 1.0;
            }
        }
    }
    let q: Vec<_> = ids.iter().map(|&i| m.roof_quantities(i).unwrap()).collect();
    Shot {
        roofs: ids.len(),
        kinds: ids.iter().map(|&i| std::mem::discriminant(&m.roof(i).unwrap().kind)).collect(),
        meshes: n,
        volume,
        area: q.iter().map(|q| q.geom.area).sum(),
        lo,
        hi,
        centre: sum.map(|s| s / points),
        layers: q.iter().flat_map(|q| q.layers.iter().map(|l| (l.0.clone(), l.1))).collect(),
    }
}

fn close(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} != {b}");
}

/// Volume and place of the body, whatever class holds it.
fn same_body(a: &Shot, b: &Shot, what: &str) {
    close(a.volume, b.volume, 1e-3 * a.volume.abs(), &format!("{what}: volume"));
    for k in 0..3 {
        close(a.lo[k], b.lo[k], 2e-3, &format!("{what}: min {k}"));
        close(a.hi[k], b.hi[k], 2e-3, &format!("{what}: max {k}"));
    }
}

fn same_roof(a: &Shot, b: &Shot, what: &str) {
    assert_eq!((b.roofs, b.meshes), (a.roofs, 0), "{what}: roofs, meshes");
    assert_eq!(a.kinds, b.kinds, "{what}: kind of roof");
    same_body(a, b, what);
    close(a.area, b.area, 1e-3 * a.area, &format!("{what}: area"));
    for k in 0..3 {
        close(a.centre[k], b.centre[k], 1e-2, &format!("{what}: centre {k}"));
    }
    assert_eq!(a.layers.len(), b.layers.len(), "{what}: layers {:?} {:?}", a.layers, b.layers);
    for (x, y) in a.layers.iter().zip(&b.layers) {
        assert_eq!(x.0, y.0, "{what}: layer material");
        close(x.1, y.1, 1e-6, &format!("{what}: layer thickness"));
    }
}

fn model(build: Build) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let layer = |name: &str, thickness| LayerSpec { material: name.into(), thickness };
    let st = m.add_slab_type("Warm roof", &[layer("Tiles", 0.05), layer("Timber", 0.2)]).unwrap();
    build(&mut m, lv, st);
    m
}

fn text(m: &Model, schema: IfcSchema) -> String {
    let opts = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    crate::ifc::export_ifc_with(m, &opts).unwrap().0
}

fn read(text: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    m
}

fn round_trip(build: Build) {
    let m = model(build);
    let want = shot(&m);
    for schema in SCHEMAS {
        let back = read(&text(&m, schema));
        same_roof(&want, &shot(&back), &format!("{schema:?} first trip"));
        let again = read(&text(&back, schema));
        same_roof(&want, &shot(&again), &format!("{schema:?} second trip"));
    }
}

/// What a program that knows nothing of our property sets reads: the plain body.
fn foreign_reader(build: Build) {
    let m = model(build);
    let want = shot(&m);
    for schema in SCHEMAS {
        let plain = text(&m, schema).replace("'DDC_", "'XXX_");
        same_body(&want, &shot(&read(&plain)), &format!("{schema:?} foreign reader"));
    }
}

fn rect(w: f64, d: f64) -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)]
}

fn add(m: &mut Model, level: i64, slab_type: i64, offset: f64, kind: RoofKind) -> i64 {
    m.add_roof(&RoofSpec { level, slab_type, offset, overhang: 0.0, fascia: 0.0, kind }).unwrap()
}

fn pitched(m: &mut Model, lv: i64, st: i64, slopes: [Option<f64>; 4]) -> i64 {
    let kind = RoofKind::Footprint { ring: rect(10.0, 8.0), slopes: slopes.to_vec(), mansard: None };
    add(m, lv, st, 3.0, kind)
}

fn gable(m: &mut Model, lv: i64, st: i64) {
    pitched(m, lv, st, [Some(35.0), None, Some(35.0), None]);
}

fn hip(m: &mut Model, lv: i64, st: i64) {
    pitched(m, lv, st, [Some(30.0); 4]);
}

fn arrow(m: &mut Model, lv: i64, st: i64, rise: f64) {
    let kind = RoofKind::Arrow { ring: rect(10.0, 8.0), tail: (0.0, 4.0), head: (10.0, 4.0), rise };
    add(m, lv, st, 3.0, kind);
}

fn flat(m: &mut Model, lv: i64, st: i64) {
    arrow(m, lv, st, 0.0);
}

fn shed_by_arrow(m: &mut Model, lv: i64, st: i64) {
    arrow(m, lv, st, 1.5);
}

fn vault(m: &mut Model, lv: i64, st: i64) {
    let kind = RoofKind::Extrusion { a: (0.0, 0.0), b: (0.0, 8.0), profile: vec![(0.0, 0.0), (8.0, 0.0)], depth: 10.0 };
    let id = add(m, lv, st, 3.0, kind);
    m.set_roof_arcs(id, &[-0.5], 0.0).unwrap();
}

fn square(x: f64, y: f64, s: f64) -> Sketch {
    let p = [v2(x, y), v2(x + s, y), v2(x + s, y + s), v2(x, y + s)];
    Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() }
}

fn hole(m: &mut Model, lv: i64, st: i64, dormer: bool) {
    let id = pitched(m, lv, st, [Some(35.0), None, Some(35.0), None]);
    m.add_host_opening(OpeningHost::Roof(id), &square(3.0, 1.0, 2.0), dormer).unwrap();
}

fn opening(m: &mut Model, lv: i64, st: i64) {
    hole(m, lv, st, false);
}

fn dormer(m: &mut Model, lv: i64, st: i64) {
    hole(m, lv, st, true);
}

fn skylight(m: &mut Model, lv: i64, st: i64) {
    let roof = pitched(m, lv, st, [Some(35.0), None, Some(35.0), None]);
    m.add_skylight(&SkylightSpec { roof, center: (5.0, 2.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
}

fn joined(m: &mut Model, lv: i64, st: i64) {
    let deg = 0.5f64.atan().to_degrees();
    let main = RoofKind::Footprint { ring: rect(20.0, 10.0), slopes: vec![Some(deg), None, Some(deg), None], mansard: None };
    let main = add(m, lv, st, 3.0, main);
    let wing = RoofKind::Extrusion { a: (8.0, -4.0), b: (12.0, -4.0), profile: vec![(0.0, 0.0), (2.0, 2.0), (4.0, 0.0)], depth: 1.0 };
    let wing = add(m, lv, st, 3.0, wing);
    m.join_roof(wing, main).unwrap();
}

fn shaft_gable(m: &mut Model, lv: i64, st: i64) {
    pitched(m, lv, st, [Some(35.0), None, Some(35.0), None]);
    let top_level = m.add_level("L2", 12.0).unwrap();
    let ring = vec![(3.0, 1.0), (4.0, 1.0), (4.0, 2.0), (3.0, 2.0)];
    m.add_shaft(&ShaftSpec { level: lv, top_level, base_offset: 0.0, top_offset: 0.0, ring }).unwrap();
}

fn eaves(m: &mut Model, lv: i64, st: i64) {
    let id = pitched(m, lv, st, [Some(35.0), None, Some(35.0), None]);
    m.set_roof_edge_overhangs(id, &[Some(0.6), None, Some(0.3), Some(0.2)]).unwrap();
}

macro_rules! cases {
    ($($name:ident: $build:ident),*) => {
        mod ours {
            $(#[test] fn $name() { super::round_trip(super::$build); })*
        }
        mod plain {
            $(#[test] fn $name() { super::foreign_reader(super::$build); })*
        }
    };
}

cases!(
    gable_roof: gable,
    hip_roof: hip,
    flat_roof: flat,
    arrow_slope: shed_by_arrow,
    vaulted_roof: vault,
    roof_with_opening: opening,
    roof_with_dormer: dormer,
    roof_with_skylight: skylight,
    joined_roofs: joined,
    roof_cut_by_a_shaft: shaft_gable,
    roof_with_an_overhang_per_edge: eaves
);

/// The body was moved in another program and our properties were left as they were.
#[test]
fn a_changed_body_wins_over_our_properties() {
    for build in [gable as Build, flat, vault] {
        let m = model(build);
        let mut want = shot(&m);
        want.lo[2] += 1.0;
        want.hi[2] += 1.0;
        for schema in SCHEMAS {
            let moved = raise_bodies(&text(&m, schema), 1.0);
            let mut back = read(&moved);
            same_body(&want, &shot(&back), &format!("{schema:?} moved body"));
            back = read(&text(&back, schema));
            same_body(&want, &shot(&back), &format!("{schema:?} moved body, exported again"));
        }
    }
}

/// Moves the one roof of the file up by `dz` through its placement, as another program would.
fn raise_bodies(text: &str, dz: f64) -> String {
    let roof = text.lines().find(|l| l.contains("=IFCROOF(")).expect("a roof");
    let placement = roof.split(',').nth(5).expect("a placement").to_string();
    let head = format!("{placement}=IFCLOCALPLACEMENT(");
    let mut moved = false;
    let mut out = String::new();
    for line in text.lines() {
        match line.strip_prefix(&head).and_then(|r| r.split_once(',')) {
            Some((parent, _)) => {
                moved = true;
                out += &format!("#9000000=IFCCARTESIANPOINT((0.,0.,{dz:?}));\n#9000001=IFCAXIS2PLACEMENT3D(#9000000,$,$);\n");
                out += &format!("{head}{parent},#9000001);\n");
            }
            None => {
                out += line;
                out.push('\n');
            }
        }
    }
    assert!(moved, "no placement {placement}: {text}");
    out
}

/// `text` with the property `name` taking the value it has in `donor`.
fn with_property_of(text: &str, donor: &str, name: &str) -> String {
    let key = format!("IFCPROPERTYSINGLEVALUE('{name}',");
    let value = |line: &str| line.split_once(&key).map(|x| x.1.to_string());
    let new = donor.lines().find_map(value).unwrap_or_else(|| panic!("no {name} in the donor"));
    let out: Vec<String> = text
        .lines()
        .map(|l| match l.split_once(&key) {
            Some((head, old)) => {
                assert_ne!(old, new, "{name} is the same in both files");
                format!("{head}{key}{new}")
            }
            None => l.to_string(),
        })
        .collect();
    out.join("\n")
}

/// The stated roof has the volume and the bounds of the body but is another shape.
#[test]
fn a_roof_of_the_same_size_and_another_shape_is_not_taken_for_the_body() {
    let turned: Build = |m, lv, st| {
        let kind = RoofKind::Arrow { ring: rect(10.0, 8.0), tail: (10.0, 4.0), head: (0.0, 4.0), rise: 1.5 };
        add(m, lv, st, 3.0, kind);
    };
    let holed: Build = |m, lv, st| {
        let id = add(m, lv, st, 3.0, RoofKind::Arrow { ring: rect(10.0, 8.0), tail: (0.0, 4.0), head: (10.0, 4.0), rise: 0.0 });
        m.add_host_opening(OpeningHost::Roof(id), &square(2.0, 2.0, 2.0), false).unwrap();
    };
    let holed_elsewhere: Build = |m, lv, st| {
        let id = add(m, lv, st, 3.0, RoofKind::Arrow { ring: rect(10.0, 8.0), tail: (0.0, 4.0), head: (10.0, 4.0), rise: 0.0 });
        m.add_host_opening(OpeningHost::Roof(id), &square(6.0, 4.0, 2.0), false).unwrap();
    };
    for (build, donor, name) in [(shed_by_arrow as Build, turned, "Arrow"), (holed, holed_elsewhere, "Openings")] {
        let (m, d) = (model(build), model(donor));
        let want = shot(&m);
        for schema in SCHEMAS {
            let mut back = Model::open(":memory:").unwrap();
            let edited = with_property_of(&text(&m, schema), &text(&d, schema), name);
            let report = import_ifc(&mut back, edited.as_bytes()).unwrap();
            // the body may still be read as a roof by its own shape: never by the stated one
            let got = shot(&back);
            let told = report.warnings.iter().any(|w| w.contains("differs from the roof stated"));
            assert!(told, "{schema:?} {name}: {:?}", report.warnings);
            same_body(&want, &got, &format!("{schema:?} {name}"));
        }
    }
}

/// The main roof was moved elsewhere: the wing cannot stand joined to a mesh, so both keep bodies.
#[test]
fn a_join_to_a_changed_roof_is_not_dropped_silently() {
    let m = model(joined);
    let want = shot(&m);
    for schema in SCHEMAS {
        let mut dst = Model::open(":memory:").unwrap();
        let report = import_ifc(&mut dst, raise_bodies(&text(&m, schema), 1.0).as_bytes()).unwrap();
        let got = shot(&dst);
        assert_eq!((got.roofs, got.meshes), (0, 2), "{schema:?}");
        close(want.volume, got.volume, 1e-3 * want.volume, "volume");
        let told = report.warnings.iter().filter(|w| w.contains("roof '")).count();
        assert_eq!(told, 2, "{schema:?} {:?}", report.warnings);
    }
}

/// A second import of the edited source replaces what the first made, and undo brings it back.
#[test]
fn a_second_import_replaces_what_the_first_made() {
    for (build, edit) in [
        (skylight as Build, (|m, roof| {
            let old = m.skylights(roof).unwrap()[0];
            m.delete_skylight(old).unwrap();
            m.add_skylight(&SkylightSpec { roof, center: (4.0, 6.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
        }) as fn(&mut Model, i64)),
        (vault, |m, roof| m.set_roof_arcs(roof, &[0.0], 0.0).unwrap()),
        (joined, |m, _| {
            let wing = roof_ids(m)[1];
            m.unjoin_roof(wing).unwrap();
        }),
        (opening, |m, roof| {
            let lantern = SkylightSpec { roof, center: (5.0, 6.0), width: 1.0, length: 1.2, curb: 0.15 };
            m.add_skylight(&lantern).unwrap();
        }),
    ] {
        for schema in SCHEMAS {
            let mut src = model(build);
            let first = shot(&src);
            let mut dst = read(&text(&src, schema));
            let roof = roof_ids(&src)[0];
            edit(&mut src, roof);
            let second = shot(&src);
            import_ifc(&mut dst, text(&src, schema).as_bytes()).unwrap();
            same_roof(&second, &shot(&dst), &format!("{schema:?} imported again"));
            dst.undo().unwrap();
            same_roof(&first, &shot(&dst), &format!("{schema:?} undone"));
        }
    }
}

/// 2.1.1 wrote neither arcs nor openings: its vault reads as the body, and says so.
#[test]
fn a_file_without_the_new_properties_keeps_the_body() {
    let m = model(vault);
    let want = shot(&m);
    for schema in SCHEMAS {
        let old = text(&m, schema).replace("IFCPROPERTYSINGLEVALUE('Arcs',", "IFCPROPERTYSINGLEVALUE('XXX_Arcs',");
        let mut dst = Model::open(":memory:").unwrap();
        let report = import_ifc(&mut dst, old.as_bytes()).unwrap();
        let got = shot(&dst);
        assert_eq!((got.roofs, got.meshes), (0, 1), "{schema:?}");
        same_body(&want, &got, &format!("{schema:?}"));
        assert!(report.warnings.iter().any(|w| w.contains("roof '")), "{:?}", report.warnings);
    }
}

/// Meshes and roofs after importing `second` over `first`, and after one undo.
fn replaced(build: Build, first: fn(&str) -> String, second: fn(&str) -> String, want: [(usize, usize); 2]) {
    let m = model(build);
    for schema in SCHEMAS {
        let t = text(&m, schema);
        let mut dst = read(&first(&t));
        import_ifc(&mut dst, second(&t).as_bytes()).unwrap();
        let after = shot(&dst);
        assert_eq!((after.roofs, after.meshes), want[0], "{schema:?} imported again");
        dst.undo().unwrap();
        let back = shot(&dst);
        assert_eq!((back.roofs, back.meshes), want[1], "{schema:?} undone");
    }
}

fn as_is(t: &str) -> String {
    t.to_string()
}

fn without_our_sets(t: &str) -> String {
    t.replace("'DDC_", "'XXX_")
}

fn without_arcs(t: &str) -> String {
    t.replace("IFCPROPERTYSINGLEVALUE('Arcs',", "IFCPROPERTYSINGLEVALUE('XXX_Arcs',")
}

#[test]
fn a_roof_that_changes_kind_is_not_doubled() {
    replaced(gable, as_is, |t| raise_bodies(t, 1.0), [(0, 1), (1, 0)]);
    replaced(vault, without_our_sets, as_is, [(1, 0), (0, 1)]);
    replaced(vault, as_is, without_arcs, [(0, 1), (1, 0)]);
}

#[test]
fn a_moved_outline_comes_with_its_overhangs() {
    for schema in SCHEMAS {
        let mut src = model(eaves);
        let mut dst = read(&text(&src, schema));
        let roof = roof_ids(&src)[0];
        let mut spec = src.roof(roof).unwrap();
        if let RoofKind::Footprint { ring, .. } = &mut spec.kind {
            *ring = rect(11.0, 8.0);
        }
        src.update_roof(roof, &spec).unwrap();
        import_ifc(&mut dst, text(&src, schema).as_bytes()).unwrap();
        same_roof(&shot(&src), &shot(&dst), &format!("{schema:?}"));
    }
}

/// An unchanged file does not undo what was edited here.
#[test]
fn local_edits_stay_when_the_same_file_comes_again() {
    for (build, edit) in [
        (eaves as Build, (|m, roof| {
            m.set_roof_edge_overhangs(roof, &[Some(0.9), None, None, None]).unwrap();
        }) as fn(&mut Model, i64)),
        (vault, |m, roof| m.set_roof_arcs(roof, &[-0.2], 0.0).unwrap()),
        (joined, |m, _| {
            let wing = roof_ids(m)[1];
            m.unjoin_roof(wing).unwrap();
        }),
        (skylight, |m, roof| {
            let old = m.skylights(roof).unwrap()[0];
            m.delete_skylight(old).unwrap();
        }),
    ] {
        for schema in SCHEMAS {
            let t = text(&model(build), schema);
            let mut dst = read(&t);
            let roof = roof_ids(&dst)[0];
            edit(&mut dst, roof);
            let mine = shot(&dst);
            import_ifc(&mut dst, t.as_bytes()).unwrap();
            same_roof(&mine, &shot(&dst), &format!("{schema:?}"));
        }
    }
}

/// Pinning a roof does not forget what was deleted here.
#[test]
fn a_pinned_roof_keeps_the_memory_of_local_edits() {
    for schema in SCHEMAS {
        let t = text(&model(skylight), schema);
        let mut dst = read(&t);
        let roof = roof_ids(&dst)[0];
        let lantern = dst.skylights(roof).unwrap()[0];
        dst.delete_skylight(lantern).unwrap();
        dst.pin(&[("roof", roof)]).unwrap();
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        dst.unpin(&[("roof", roof)]).unwrap();
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        assert!(dst.skylights(roof).unwrap().is_empty(), "{schema:?}");
    }
}

/// A roof the user made from the imported mesh stays when the file now states a roof.
#[test]
fn a_roof_converted_here_from_the_mesh_stays() {
    for schema in SCHEMAS {
        let t = text(&model(vault), schema);
        let mut dst = read(&without_our_sets(&t));
        let mesh = dst.imported_meshes(None).unwrap()[0].id;
        let level: i64 = dst.sql().query_row("SELECT id FROM level ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
        let st = dst.add_slab_type("Own", &[LayerSpec { material: "Timber".into(), thickness: 0.2 }]).unwrap();
        gable(&mut dst, level, st);
        let roof = roof_ids(&dst)[0];
        let db = dst.sql();
        db.execute("UPDATE ext_ref SET kind='roof', ref=?1 WHERE kind='mesh' AND ref=?2", [roof, mesh]).unwrap();
        db.execute("DELETE FROM mesh WHERE id=?1", [mesh]).unwrap();
        db.execute(
            "INSERT INTO prop(kind, ref, key, value, unit) VALUES ('roof', ?1, ?2, ?3, '')",
            rusqlite::params![roof, ddc_model::CONVERTED_FROM, mesh],
        )
        .unwrap();
        let mine = shot(&dst);
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        same_roof(&mine, &shot(&dst), &format!("{schema:?}"));
    }
}

/// The other roof stands as edited here: what was joined to it stays joined.
#[test]
fn a_join_to_a_roof_kept_as_edited_stays() {
    for schema in SCHEMAS {
        let t = text(&model(joined), schema);
        let mut dst = read(&t);
        let main = roof_ids(&dst)[0];
        dst.sql()
            .execute(
                "INSERT INTO prop(kind, ref, key, value, unit) VALUES ('roof', ?1, ?2, ?1, '')",
                rusqlite::params![main, ddc_model::CONVERTED_FROM],
            )
            .unwrap();
        let mine = shot(&dst);
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        same_roof(&mine, &shot(&dst), &format!("{schema:?}"));
    }
}

/// A roof new in the file, joined to one deleted here, names no dead row.
#[test]
fn a_join_to_a_roof_deleted_here_is_not_written() {
    let main_only: Build = |m, lv, st| {
        let deg = 0.5f64.atan().to_degrees();
        let kind = RoofKind::Footprint { ring: rect(20.0, 10.0), slopes: vec![Some(deg), None, Some(deg), None], mansard: None };
        add(m, lv, st, 3.0, kind);
    };
    for schema in SCHEMAS {
        let mut src = model(main_only);
        let mut dst = read(&text(&src, schema));
        dst.delete_roof(roof_ids(&dst)[0]).unwrap();
        let main = roof_ids(&src)[0];
        let spec = src.roof(main).unwrap();
        let kind = RoofKind::Extrusion { a: (8.0, -4.0), b: (12.0, -4.0), profile: vec![(0.0, 0.0), (2.0, 2.0), (4.0, 0.0)], depth: 1.0 };
        let wing = add(&mut src, spec.level, spec.slab_type, 3.0, kind);
        src.join_roof(wing, main).unwrap();
        let t = text(&src, schema);
        let first = import_ifc(&mut dst, t.as_bytes()).unwrap();
        let again = import_ifc(&mut dst, t.as_bytes()).unwrap();
        assert_eq!(lost(&first.warnings), 1, "{schema:?} {:?}", first.warnings);
        assert_eq!(lost(&again.warnings), 0, "{schema:?} {:?}", again.warnings);
        let dangling: i64 = dst
            .sql()
            .query_row("SELECT count(*) FROM roof_ext WHERE join_roof IS NOT NULL AND join_roof NOT IN (SELECT id FROM roof)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(dangling, 0, "{schema:?}");
        assert!(!again.warnings.iter().any(|w| w.contains("changed here and in the file")), "{schema:?} {:?}", again.warnings);
    }
}

fn lost(warnings: &[String]) -> usize {
    warnings.iter().filter(|w| w.contains("the join is lost")).count()
}

fn joins(m: &Model) -> i64 {
    let sql = "SELECT count(*) FROM roof_ext WHERE join_roof IN (SELECT id FROM roof)";
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// A deleted roof taken back from the file is joined to again.
#[test]
fn a_join_comes_back_with_the_roof_taken_from_the_file() {
    for schema in SCHEMAS {
        let mut src = model(joined);
        let (main, wing) = (roof_ids(&src)[0], roof_ids(&src)[1]);
        let t = text(&src, schema);
        let mut dst = read(&t);
        assert_eq!(joins(&dst), 1, "{schema:?}");
        dst.delete_roof(roof_ids(&dst)[0]).unwrap();
        let first = import_ifc(&mut dst, t.as_bytes()).unwrap();
        let again = import_ifc(&mut dst, t.as_bytes()).unwrap();
        assert_eq!((lost(&first.warnings), lost(&again.warnings)), (1, 0), "{schema:?} {:?}", again.warnings);

        src.set_roof_edge_overhangs(main, &[Some(0.5), None, Some(0.5), None]).unwrap();
        let t = text(&src, schema);
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        let picks: Vec<_> = dst.conflicts(None).unwrap().iter().map(|c| (c.id, ddc_model::source::Pick::Theirs)).collect();
        assert!(!picks.is_empty(), "{schema:?}");
        dst.resolve_conflicts(&picks).unwrap();
        let back = import_ifc(&mut dst, t.as_bytes()).unwrap();
        assert_eq!((roof_ids(&dst).len(), joins(&dst)), (2, 1), "{schema:?} {:?}", back.warnings);
        let still = import_ifc(&mut dst, t.as_bytes()).unwrap();
        assert_eq!(joins(&dst), 1, "{schema:?} {:?}", still.warnings);

        // the join counts as written by the file: the file may take it away again
        src.unjoin_roof(wing).unwrap();
        let last = import_ifc(&mut dst, text(&src, schema).as_bytes()).unwrap();
        assert_eq!(joins(&dst), 0, "{schema:?} {:?}", last.warnings);
    }
}

fn import_index(m: &Model) -> i64 {
    let sql = "SELECT count(*) FROM sqlite_master WHERE name='import_prop_ref'";
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// The second import of 4N roofs walks about four times the rows of N, not sixteen.
#[test]
fn a_second_import_grows_with_the_roofs_not_their_square() {
    let steps = |n: i32| {
        let src = {
            let mut m = model(|_, _, _| {});
            let spec = |i: i32| {
                let (x, y) = (f64::from(i % 20) * 15.0, f64::from(i / 20) * 15.0);
                let ring = vec![(x, y), (x + 10.0, y), (x + 10.0, y + 8.0), (x, y + 8.0)];
                RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None }
            };
            let level = m.add_level("L2", 12.0).unwrap();
            let layer = LayerSpec { material: "Timber".into(), thickness: 0.2 };
            let slab_type = m.add_slab_type("Cold roof", &[layer]).unwrap();
            for i in 0..n {
                add(&mut m, level, slab_type, 3.0, spec(i));
            }
            m
        };
        let t = text(&src, SCHEMAS[0]);
        let mut dst = read(&t);
        dst.count_sql().unwrap();
        ddc_model::sql_count::take();
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        let steps = ddc_model::sql_count::take().steps;
        assert_eq!(import_index(&dst), 0);
        // and none is left by a cancelled one
        let ctl = crate::job::Progress::new();
        ctl.cancel();
        let pl = super::plan_bytes(t.as_bytes()).unwrap();
        assert!(crate::ifc::commit_plan_ctl(&mut dst, &pl, &ctl).is_err());
        assert_eq!(import_index(&dst), 0);
        steps
    };
    let (small, big) = (steps(40), steps(160));
    assert!(big < 6 * small, "steps: {small} for 40 roofs, {big} for 160");
}

/// A join removed by hand stays removed when the file moves it to a roof new in the file.
#[test]
fn a_join_removed_here_stays_when_the_file_joins_a_new_roof() {
    for schema in SCHEMAS {
        let mut src = model(joined);
        let (main, wing) = (roof_ids(&src)[0], roof_ids(&src)[1]);
        let mut dst = read(&text(&src, schema));
        dst.unjoin_roof(roof_ids(&dst)[1]).unwrap();
        let spec = src.roof(main).unwrap();
        let other = add(&mut src, spec.level, spec.slab_type, 3.0, spec.kind.clone());
        src.join_roof(wing, other).unwrap();
        let got = import_ifc(&mut dst, text(&src, schema).as_bytes()).unwrap();
        let kept = got.warnings.iter().filter(|w| w.contains("changed here and in the file")).count();
        assert_eq!((joins(&dst), kept, lost(&got.warnings)), (0, 1, 0), "{schema:?} {:?}", got.warnings);
    }
}

/// A join the user removed by hand stays removed when its target is deleted and taken back.
#[test]
fn a_join_removed_by_hand_stays_removed_when_its_target_comes_back() {
    for schema in SCHEMAS {
        let mut src = model(joined);
        let main = roof_ids(&src)[0];
        let t = text(&src, schema);
        let mut dst = read(&t);
        let ids = roof_ids(&dst);
        dst.unjoin_roof(ids[1]).unwrap();
        dst.delete_roof(ids[0]).unwrap();
        let first = import_ifc(&mut dst, t.as_bytes()).unwrap();

        src.set_roof_edge_overhangs(main, &[Some(0.5), None, Some(0.5), None]).unwrap();
        let t = text(&src, schema);
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        let picks: Vec<_> = dst.conflicts(None).unwrap().iter().map(|c| (c.id, ddc_model::source::Pick::Theirs)).collect();
        assert!(!picks.is_empty(), "{schema:?}");
        dst.resolve_conflicts(&picks).unwrap();
        let back = import_ifc(&mut dst, t.as_bytes()).unwrap();
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        // no loss told of when the target went, and no join when it came back
        let got = (lost(&first.warnings), roof_ids(&dst).len(), joins(&dst));
        assert_eq!(got, (0, 2, 0), "{schema:?} {:?} {:?}", first.warnings, back.warnings);
    }
}

#[test]
fn undo_of_a_repeated_import_does_not_bring_a_removed_join_back() {
    for schema in SCHEMAS {
        let mut src = model(joined);
        let main = roof_ids(&src)[0];
        let mut dst = read(&text(&src, schema));
        let ids = roof_ids(&dst);
        dst.unjoin_roof(ids[1]).unwrap();
        src.set_roof_edge_overhangs(main, &[Some(0.5), None, Some(0.5), None]).unwrap();
        let t = text(&src, schema);
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        dst.undo().unwrap();
        assert_eq!(joins(&dst), 0, "{schema:?} after undo");
        import_ifc(&mut dst, t.as_bytes()).unwrap();
        assert_eq!(joins(&dst), 0, "{schema:?} imported again");
    }
}
