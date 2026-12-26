// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IFC export -> import -> export is lossless: the second export equals the first one by the
//! normalized comparison of `ifc::diff` (GlobalIds, classes, predefined types, property and
//! quantity sets, classification references, relations, placements).

use ddc_io::ifc::{diff, export_ifc_with, import_ifc, IfcOptions, IfcSchema};
use ddc_model::{
    LayerSpec, MepDomain, MepSection, MepShape, Model, OpeningSpec, PipeMaterial, RoofKind,
    RoofSpec, RunSpec, SlabSpec, StairSpec, SystemKind, WallSpec,
};

fn opts(schema: IfcSchema) -> IfcOptions {
    IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() }
}

fn reexport(text: &str, schema: IfcSchema) -> String {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    export_ifc_with(&m, &opts(schema)).unwrap().0
}

fn sample(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/data/ifc_samples/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn lay(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec { material: material.into(), thickness }
}

fn native() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.5).unwrap();
    let wt = m.add_wall_type("W200", &[lay("brick", 0.2)]).unwrap();
    let st = m.add_slab_type("S250", &[lay("concrete", 0.25)]).unwrap();
    let p = [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    let w: Vec<i64> = (0..4)
        .map(|k| {
            let spec = WallSpec { a: p[k], b: p[(k + 1) % 4], level: l1, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            m.add_wall(&spec).unwrap()
        })
        .collect();
    for (i, kind) in ["door", "window"].into_iter().enumerate() {
        let (sill, height) = if i == 0 { (0.0, 2.1) } else { (0.9, 1.2) };
        m.add_opening(w[i], &OpeningSpec { along: 1.0, width: 0.9, sill, height, kind: kind.into() }).unwrap();
    }
    m.add_slab(&SlabSpec { level: l1, slab_type: st, offset: 0.0, outer: p.to_vec(), holes: vec![] }).unwrap();
    m.add_stair(&StairSpec::straight(l1, l2, (6.0, 0.0), 0.0)).unwrap();
    let kind = RoofKind::Footprint { ring: p.to_vec(), slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    m.add_roof(&RoofSpec { level: l1, slab_type: st, offset: 3.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
    let sa = m.add_mep_system("SA-1", SystemKind::SupplyAir).unwrap();
    let cw = m.add_mep_system("CW-1", SystemKind::ColdWater).unwrap();
    let duct = MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.4, h: 0.2 });
    m.add_mep_run(&RunSpec::new(sa, l1, duct, vec![(0.0, 0.0, 2.7), (6.0, 0.0, 2.7), (6.0, 4.0, 2.7)])).unwrap();
    let main = RunSpec::pipe(cw, l1, PipeMaterial::Copper, 25, vec![(0.0, 2.0, 0.5), (8.0, 2.0, 0.5)]).unwrap();
    m.add_mep_run(&main).unwrap();
    let branch = RunSpec::pipe(cw, l1, PipeMaterial::Copper, 15, vec![(4.0, 2.0, 0.5), (4.0, 4.0, 0.5)]).unwrap();
    m.add_mep_run(&branch).unwrap();
    let text = |t: &str| Some((rusqlite::types::Value::Text(t.into()), ""));
    m.set_prop("wall", w[0], "Classification.Uniclass 2015", text("EF_25_10")).unwrap();
    m.set_prop("wall", w[0], "Pset_Custom.Note", text("north face")).unwrap();
    m
}

/// The diff as text, cut for an assert message.
fn shown(d: &diff::IfcDiff) -> String {
    let t = d.to_string();
    let n = t.lines().count();
    let mut out: Vec<&str> = t.lines().take(80).collect();
    if n > 80 {
        out.push("...");
    }
    format!("{:?}
{}", d.counts(), out.join("
"))
}

/// Second export of `first` (an export of this exporter) equals it.
fn assert_lossless(name: &str, first: &str, schema: IfcSchema) {
    let second = reexport(first, schema);
    // the re-export notes the file it came from: a stamp of the round trip, not model data
    let o = diff::DiffOptions { ignore_sets: vec!["DDC_Provenance".into()], ..Default::default() };
    let d = diff::compare_with(first, &second, &o).unwrap();
    assert!(d.objects_a > 5, "{name}: too few objects");
    assert!(d.lossless(), "{name}: second export differs from the first
{}", shown(&d));
}

/// Relations whose loss is a loss of model data.
const KEPT_RELS: [&str; 7] = [
    "IFCRELVOIDSELEMENT",
    "IFCRELFILLSELEMENT",
    "IFCRELCONTAINEDINSPATIALSTRUCTURE",
    "IFCRELAGGREGATES",
    "IFCRELNESTS",
    "IFCRELCONNECTSPORTS",
    "IFCRELASSIGNSTOGROUP",
];

/// What of a source file's data the first export lost: objects, property values (with their
/// IFC types), quantities, classification references and the relations of `KEPT_RELS`.
fn lost(src: &str, first: &str) -> Vec<String> {
    let d = diff::compare(src, first).unwrap();
    let mut out: Vec<String> = d.removed.iter().map(|o| format!("- {} {} {:?}", o.guid, o.class, o.name)).collect();
    for c in &d.changed {
        let keep = match c.field {
            diff::Field::Pset | diff::Field::Classification => c.a.is_some(),
            // computed quantities may differ from the file's; a quantity must not vanish
            diff::Field::Qto => c.a.is_some() && c.b.is_none(),
            diff::Field::Relation => c.a.as_deref().is_some_and(|a| KEPT_RELS.iter().any(|r| a.starts_with(&format!("{r}[")))),
            _ => false,
        };
        if keep {
            out.push(format!("~ {} {} {} {}: {:?} -> {:?}", c.guid, c.class, c.field.name(), c.key, c.a, c.b));
        }
    }
    out
}

fn assert_kept(name: &str, src: &str, first: &str) {
    let l = lost(src, first);
    assert!(l.is_empty(), "{name}: {} items of the source lost
{}", l.len(), l.iter().take(80).cloned().collect::<Vec<_>>().join("
"));
}

fn foreign(name: &str, schema: IfcSchema) {
    let src = sample(name);
    let first = reexport(&src, schema);
    assert_lossless(name, &first, schema);
}

#[test]
fn native_model_ifc4_is_lossless() {
    let (first, _) = export_ifc_with(&native(), &opts(IfcSchema::Ifc4)).unwrap();
    assert_lossless("native IFC4", &first, IfcSchema::Ifc4);
}

#[test]
fn native_model_ifc2x3_is_lossless() {
    let (first, _) = export_ifc_with(&native(), &opts(IfcSchema::Ifc2x3)).unwrap();
    assert_lossless("native IFC2X3", &first, IfcSchema::Ifc2x3);
}

#[test]
fn style_a_ifc4_round_trip_is_lossless() {
    foreign("style_a_ifc4.ifc", IfcSchema::Ifc4);
}

#[test]
fn style_b_ifc2x3_round_trip_is_lossless() {
    foreign("style_b_ifc2x3.ifc", IfcSchema::Ifc2x3);
}

#[test]
fn style_a_ifc4_keeps_the_source_data() {
    let src = sample("style_a_ifc4.ifc");
    assert_kept("style A", &src, &reexport(&src, IfcSchema::Ifc4));
}

#[test]
fn style_b_ifc2x3_keeps_the_source_data() {
    let src = sample("style_b_ifc2x3.ifc");
    assert_kept("style B", &src, &reexport(&src, IfcSchema::Ifc2x3));
}

#[test]
fn sample_wall_opening_round_trip_is_lossless() {
    foreign("wall-with-opening-and-window.ifc", IfcSchema::Ifc4);
}

#[test]
fn sample_wall_opening_keeps_the_source_data() {
    let src = sample("wall-with-opening-and-window.ifc");
    assert_kept("wall-with-opening-and-window.ifc", &src, &reexport(&src, IfcSchema::Ifc4));
}

#[test]
fn sample_hvac_round_trip_is_lossless() {
    foreign("building-hvac.ifc", IfcSchema::Ifc4);
}

#[test]
fn sample_hvac_keeps_the_source_data() {
    let src = sample("building-hvac.ifc");
    assert_kept("building-hvac.ifc", &src, &reexport(&src, IfcSchema::Ifc4));
}

#[test]
fn sample_architecture_round_trip_is_lossless() {
    foreign("building-architecture.ifc", IfcSchema::Ifc4);
}

#[test]
fn sample_architecture_keeps_the_source_data() {
    let src = sample("building-architecture.ifc");
    assert_kept("building-architecture.ifc", &src, &reexport(&src, IfcSchema::Ifc4));
}

/// The text with every quoted GlobalId replaced: new ones differ from import to import.
fn without_ids(text: &str) -> String {
    let id = |s: &str| s.len() == 22 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$');
    text.split('\'').map(|s| if id(s) { "G" } else { s }).collect::<Vec<_>>().join("'")
}

/// Hash maps take a new order in every import, so an order that leaks into the model shows here.
#[test]
fn a_file_imported_again_gives_the_same_export() {
    let mut wrong = vec![];
    for name in ["building-architecture.ifc", "building-hvac.ifc", "style_a_ifc4.ifc", "style_b_ifc2x3.ifc"] {
        let src = sample(name);
        let first = without_ids(&reexport(&src, IfcSchema::Ifc4));
        let other = (0..16).filter(|_| without_ids(&reexport(&src, IfcSchema::Ifc4)) != first).count();
        if other > 0 {
            wrong.push(format!("{name}: {other} of 16"));
        }
    }
    assert!(wrong.is_empty(), "exports differ from the first one: {wrong:?}");
}

#[test]
fn fixtures_are_valid_ifc() {
    for s in ["style_a_ifc4.ifc", "style_b_ifc2x3.ifc"] {
        let rep = ddc_io::ifc::validate_ifc(sample(s).as_bytes());
        assert!(rep.errors.is_empty(), "{s}: {:?}", rep.errors);
    }
}

/// GlobalIds of the entities of `classes` in an IFC text, with the class.
fn ids_of(text: &str, classes: &[&str]) -> std::collections::BTreeSet<(String, String)> {
    let mut out = std::collections::BTreeSet::new();
    for l in text.lines() {
        let Some((_, rest)) = l.split_once('=') else { continue };
        let Some((class, args)) = rest.split_once('(') else { continue };
        if classes.contains(&class) {
            let g = args.split(',').next().unwrap_or_default().trim_matches('\'').to_string();
            out.insert((class.to_string(), g));
        }
    }
    out
}

/// What of the source a first export lost, for the objects of `classes` only.
fn lost_of(src: &str, first: &str, classes: &[&str]) -> Vec<String> {
    lost(src, first)
        .into_iter()
        .filter(|l| l.split_whitespace().nth(2).is_some_and(|c| classes.contains(&c)))
        .collect()
}

const DERIVED: [&str; 13] = [
    "IFCWALLTYPE",
    "IFCSLABTYPE",
    "IFCROOFTYPE",
    "IFCDOORTYPE",
    "IFCWINDOWTYPE",
    "IFCDOORSTYLE",
    "IFCWINDOWSTYLE",
    "IFCDISTRIBUTIONPORT",
    "IFCPIPEFITTING",
    "IFCDUCTFITTING",
    "IFCFLOWFITTING",
    "IFCDISTRIBUTIONSYSTEM",
    "IFCSYSTEM",
];

#[test]
fn types_ports_fittings_and_systems_keep_their_global_ids() {
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (first, _) = export_ifc_with(&native(), &opts(schema)).unwrap();
        let a = ids_of(&first, &DERIVED);
        // a tee, an elbow, two systems, six ports and the types of walls, slabs, doors, windows
        assert!(a.len() >= 14, "{schema:?}: {a:?}");
        let second = reexport(&first, schema);
        assert_eq!(a, ids_of(&second, &DERIVED), "{schema:?}: ids differ after a round trip");
        assert_eq!(a, ids_of(&reexport(&second, schema), &DERIVED), "{schema:?}: third export");
    }
    // a file of another tool: its ports, systems and types keep the file's ids
    for (name, schema) in [("style_a_ifc4.ifc", IfcSchema::Ifc4), ("style_b_ifc2x3.ifc", IfcSchema::Ifc2x3)] {
        let src = sample(name);
        let l = lost_of(&src, &reexport(&src, schema), &DERIVED);
        assert!(l.is_empty(), "{name}: {}", l.join("
"));
        let second = reexport(&reexport(&src, schema), schema);
        let l = lost_of(&src, &second, &DERIVED);
        assert!(l.is_empty(), "{name}, second round trip: {}", l.join("\n"));
    }
}

#[test]
fn walls_under_a_roof_keep_their_height() {
    let (first, _) = export_ifc_with(&native(), &opts(IfcSchema::Ifc4)).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let rows: Vec<(f64, Option<String>)> = {
        let mut st = m.sql().prepare("SELECT height, top_profile FROM wall ORDER BY id").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(rows.len(), 4);
    for (h, top) in &rows {
        assert!((h - 3.0).abs() < 1e-6, "nominal height 3 m kept: {rows:?}");
        assert!(top.is_some(), "the top under the roof is kept: {rows:?}");
    }
    let second = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    let d = diff::compare(&first, &second).unwrap();
    let walls: Vec<_> = d.changed.iter().filter(|c| c.class == "IFCWALL" && c.field == diff::Field::Qto).collect();
    assert!(walls.is_empty(), "wall quantities after a round trip: {walls:?}");
}

/// Axis length and top of every wall, in the order of their axes.
fn tops(m: &Model) -> Vec<(f64, Vec<(f64, f64)>)> {
    let mut st = m.sql().prepare("SELECT id, ax, ay, bx, by FROM wall ORDER BY ax, ay, bx, by").unwrap();
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?))).unwrap();
    rows.map(|r| r.unwrap())
        .map(|(id, ax, ay, bx, by)| ((bx - ax).hypot(by - ay), m.wall_top_profile(id).unwrap().expect("under the roof")))
        .collect()
}

fn assert_same_tops(what: &str, m: &Model, back: &Model) {
    let (before, after) = (tops(m), tops(back));
    assert_eq!(before.len(), after.len(), "{what}");
    for ((len, a), (_, b)) in before.iter().zip(&after) {
        for u in [-0.1, -0.05, 0.001, len / 3.0, len / 2.0, len - 0.001, len + 0.05, len + 0.1] {
            let (x, y) = (ddc_geom::top::height_at(a, u), ddc_geom::top::height_at(b, u));
            assert!((x - y).abs() < 1e-4, "{what}: at {u} m the top was {x}, it came back as {y}: {a:?}, {b:?}");
        }
    }
}

/// A corner carries the wall past the end of its axis; the top keeps its slope there, also in a
/// project saved after the import and opened again.
#[test]
fn wall_tops_keep_their_slope_in_the_corners() {
    let m = native();
    assert!(tops(&m).iter().any(|(_, t)| t[0].0 < -0.05), "a top reaches past its axis");
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (first, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc-ifc-corner-tops-{}-{schema:?}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("back.ddc");
        let path = file.to_str().unwrap();
        {
            let mut back = Model::open(path).unwrap();
            import_ifc(&mut back, first.as_bytes()).unwrap();
            assert_same_tops(&format!("{schema:?} imported"), &m, &back);
        }
        let back = Model::open(path).unwrap();
        assert_same_tops(&format!("{schema:?} opened again"), &m, &back);
        drop(back);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Tops that end with the axis, as versions up to 2.1.1 wrote them, come back unchanged.
#[test]
fn wall_tops_that_end_with_the_axis_come_back_as_they_were() {
    let mut m = native();
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    for id in ids {
        let (len, t) = (m.wall_length(id).unwrap(), m.wall_top_profile(id).unwrap().expect("under the roof"));
        let end = |u: f64| (u, ddc_geom::top::height_at(&t, u));
        let mut cut = vec![end(0.0)];
        cut.extend(t.iter().copied().filter(|p| p.0 > 1e-6 && p.0 < len - 1e-6));
        cut.push(end(len));
        m.set_wall_top_profile(id, Some(&cut)).unwrap();
    }
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (first, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, first.as_bytes()).unwrap();
        assert_same_tops(&format!("{schema:?}"), &m, &back);
        for (len, t) in tops(&back) {
            assert!(t[0].0 > -1e-6 && t[t.len() - 1].0 < len + 1e-6, "{schema:?}: no points past the axis: {t:?}");
        }
        assert_lossless("tops that end with the axis", &first, schema);
    }
}

/// A file written by version 2.1.1: two eave walls and two gables under a roof of 30 degrees. The
/// expected tops and volumes are those of the project it was exported from.
#[test]
fn a_gable_house_of_version_2_1_1_keeps_its_tops_and_volumes() {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, sample("gable_house_2_1_1.ifc").as_bytes()).unwrap();
    let mut st = m.sql().prepare("SELECT w.id, SUM(q.volume) FROM wall w JOIN wall_qty q ON q.wall=w.id GROUP BY w.id").unwrap();
    let rows: Vec<(i64, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 4);
    let (eave, ridge) = (2.769059892, 3.923760431);
    for (id, volume) in rows {
        let (len, top) = (m.wall_length(id).unwrap(), m.wall_top_profile(id).unwrap().expect("under the roof"));
        let gable = len < 4.5;
        let mid = if gable { ridge } else { eave };
        for (u, h) in [(0.0, eave), (len / 2.0, mid), (len, eave)] {
            let got = ddc_geom::top::height_at(&top, u);
            assert!((got - h).abs() < 1e-6, "wall {id} at {u} m: {got}, not {h}: {top:?}");
        }
        let want = if gable { 2.67693568 } else { 2.76905989 };
        assert!((volume - want).abs() < 1e-6, "wall {id}: {volume} m3, not {want}");
    }
}

#[test]
fn stairs_keep_their_properties() {
    const STAIR: [&str; 2] = ["IFCSTAIR", "IFCSTAIRFLIGHT"];
    for (name, schema) in [("style_a_ifc4.ifc", IfcSchema::Ifc4), ("style_b_ifc2x3.ifc", IfcSchema::Ifc2x3)] {
        let src = sample(name);
        let first = reexport(&src, schema);
        let l = lost_of(&src, &first, &STAIR);
        assert!(l.is_empty(), "{name}: {}", l.join("
"));
        // the standard sets give counts as IfcCountMeasure
        assert!(first.contains("'NumberOfRiser',$,IFCCOUNTMEASURE(17)"), "{name}");
    }
    let (first, _) = export_ifc_with(&native(), &opts(IfcSchema::Ifc4)).unwrap();
    assert!(first.contains("'Pset_StairFlightCommon'"), "flights get their common set");
    let d = diff::compare(&first, &reexport(&first, IfcSchema::Ifc4)).unwrap();
    let stair: Vec<_> = d.changed.iter().filter(|c| STAIR.contains(&c.class.as_str()) && c.field == diff::Field::Pset)
        .filter(|c| !c.key.starts_with("DDC_Provenance")).collect();
    assert!(stair.is_empty(), "{stair:?}");
}

#[test]
fn site_zone_and_type_objects_are_kept() {
    for (name, kept) in [
        ("building-architecture.ifc", &["IFCZONE", "IFCSPACETYPE", "IFCFURNITURETYPE", "IFCBUILDINGELEMENTPROXYTYPE", "IFCWALLTYPE", "IFCSLABTYPE"][..]),
        ("building-hvac.ifc", &["IFCAIRTERMINALTYPE", "IFCDUCTSEGMENTTYPE", "IFCBUILDINGELEMENTPROXYTYPE"][..]),
    ] {
        let src = sample(name);
        let first = reexport(&src, IfcSchema::Ifc4);
        // slab type property sets: `type_objects_keep_their_property_sets`
        let l: Vec<_> = lost_of(&src, &first, kept).into_iter().filter(|l| !l.contains(" IFCSLABTYPE pset ")).collect();
        assert!(l.is_empty(), "{name}: {}", l.join("\n"));
        // the site and its map conversion as the file gave them
        let site = first.lines().find(|l| l.contains("IFCSITE('23sFQGRy90RxVbRHD9iSE2'")).unwrap_or_default();
        assert!(site.contains(",'environment - site',"), "{name}: site name in {site}");
        assert!(first.contains("'EPSG:32760','EPSG:32760 - WGS 84 / UTM zone 60S','WGS 84'"), "{name}: datum");
        let mc = first.lines().find(|l| l.contains("IFCMAPCONVERSION(")).unwrap_or_default();
        assert!(mc.trim_end_matches(");").ends_with(",0.001"), "{name}: scale in {mc}");
        // and the project does not carry them a second time as property sets
        let twice = first.lines().filter(|l| l.contains("IFCPROPERTYSET(") && (l.contains(",'Site',") || l.contains(",'Georef',")));
        assert_eq!(twice.count(), 0, "{name}");
        let d = diff::compare(&first, &reexport(&first, IfcSchema::Ifc4)).unwrap();
        let site: Vec<_> = d.changed.iter().filter(|c| matches!(c.class.as_str(), "IFCSITE" | "IFCPROJECT" | "IFCZONE")).collect();
        assert!(site.is_empty(), "{name}: {site:?}");
    }
}

/// The property sets of a type object stay on the type, not on its elements.
#[test]
fn type_objects_keep_their_property_sets() {
    let src = sample("building-architecture.ifc");
    let l = lost_of(&src, &reexport(&src, IfcSchema::Ifc4), &["IFCSLABTYPE", "IFCWALLTYPE", "IFCSPACETYPE"]);
    assert!(l.is_empty(), "{}", l.join("
"));
}
