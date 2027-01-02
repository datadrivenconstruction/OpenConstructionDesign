// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The quantities a check of the model sees are the ones a check of its exported file sees.

use std::collections::{BTreeMap, BTreeSet};

use ddc_geom::host::{Axes, Host};
use ddc_geom::nurbs::{self, Curve};
use ddc_geom::sweep::{library, SweepKind};
use ddc_geom::{v2, v3};
use ddc_model::*;

use super::ifcfacts::{read, Scope};
use super::{Kept, *};
use crate::ifc::{export_ifc_with, IfcOptions};

fn layer(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec { material: material.into(), thickness }
}

fn rect(x: f64, y: f64, w: f64, l: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + l), (x, y + l)]
}

/// Walls round a room with a door and a window, a slab, a raft, a pad and a strip footing, a
/// column, a beam, a ceiling and a roof: each is one entity of the file.
fn plain() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("brick", 0.2)]).unwrap();
    let slab_type = m.add_slab_type("S", &[layer("Concrete", 0.25)]).unwrap();
    let p = rect(0.0, 0.0, 6.0, 5.0);
    let walls: Vec<i64> = (0..4)
        .map(|k| {
            let (a, b) = (p[k], p[(k + 1) % 4]);
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
        })
        .collect();
    for (wall, kind, sill, height) in [(walls[0], "door", 0.0, 2.1), (walls[1], "window", 0.9, 1.2)] {
        m.add_opening(wall, &OpeningSpec { along: 1.0, width: 0.9, sill, height, kind: kind.into() }).unwrap();
    }
    m.add_room(&RoomSpec { level, name: "R".into(), number: "1".into(), point: (3.0, 2.0), height: 2.7 }).unwrap();
    m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: rect(20.0, 0.0, 6.0, 5.0), holes: vec![rect(21.0, 1.0, 1.0, 1.0)] }).unwrap();
    let material = || "Concrete".to_string();
    let (thickness, edge_width, edge_depth, top_offset) = (0.3, 0.0, 0.0, 0.0);
    m.add_raft(&RaftSpec { level, ring: rect(40.0, 0.0, 8.0, 6.0), thickness, edge_width, edge_depth, top_offset, material: material() }).unwrap();
    let steps = vec![FootingStep { w: 1.5, l: 1.2, h: 0.4 }];
    m.add_footing(&FootingSpec { level, column: None, at: (60.0, 0.0), rotation: 0.0, round: false, steps, top_offset, material: material() }).unwrap();
    let (a, b) = ((70.0, 0.0), (76.0, 0.0));
    m.add_strip_footings(&[StripFootingSpec { level, wall: None, a, b, bulge: 0.0, width: 0.6, depth: 0.35, ecc: 0.0, top_offset, material: material() }]).unwrap();
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.4 }, "Concrete").unwrap();
    m.add_column(&ColumnSpec { level, top_level: None, member_type, structural: true, at: (80.0, 0.0), base_offset: 0.0, top_offset: 3.0, rotation: 0.0, top_at: None }).unwrap();
    m.add_beam(&BeamSpec { level, member_type, a: (90.0, 0.0, 3.0), b: (94.5, 0.0, 3.0), ..Default::default() }).unwrap();
    m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.7, outer: rect(100.0, 0.0, 6.0, 4.0), holes: vec![] }).unwrap();
    let kind = RoofKind::Footprint { ring: rect(120.0, 0.0, 10.0, 6.0), slopes: vec![Some(30.0); 4], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.5, fascia: 0.0, kind }).unwrap();
    m
}

/// The other kinds of element, also those written as an assembly of parts.
fn other() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let top = m.add_level("L2", 3.0).unwrap();
    let steel = m.add_catalog_member_type("SHS 200x200x10").unwrap();
    m.add_brace(&BraceSpec { level, member_type: steel, a: (0.0, 0.0, 0.0), b: (4.0, 0.0, 3.0), start: None, end: None, rotation: 0.0 }).unwrap();
    let (web, chord) = (TrussWeb::Warren, TrussChord::Flat);
    let (a, b) = ((0.0, 20.0, 6.0), (12.0, 20.0, 6.0));
    m.add_truss(&TrussSpec { level, web, chord, a, b, height: 1.5, heel: 0.0, panels: 6, chord_type: steel, web_type: steel }).unwrap();
    m.add_beam_system(&BeamSystemSpec {
        level,
        member_type: steel,
        ring: rect(0.0, 40.0, 6.0, 4.0),
        holes: vec![],
        start_edge: None,
        z: 3.0,
        angle: std::f64::consts::FRAC_PI_2,
        spacing: 1.5,
        layout: BeamLayout::FixedStart,
        end_gap: 0.01,
        zjust: Just::Pos,
    })
    .unwrap();
    m.add_gridshell(&GridShellSpec {
        level,
        kind: GridKind::Diagrid,
        host: Host::Plane { ax: Axes::world(), w: 9.0, h: 6.0 },
        pattern: GridPattern::Quad,
        nu: 3,
        nv: 2,
        supports: GridSupports::Edges,
        member_type: steel,
        edge_type: None,
        node_d: 0.3,
    })
    .unwrap();
    m.add_stair(&StairSpec::straight(level, top, (30.0, 0.0), 0.0)).unwrap();
    m.add_ramp(&RampSpec::new(level, Some(top), vec![(40.0, 0.0), (46.0, 0.0)])).unwrap();
    m.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(50.0, 0.0, 0.0), (54.0, 0.0, 0.0)]))).unwrap();
    let bar = MullionSection::Rect { w: 0.05, d: 0.1 };
    m.add_curtain_wall(&CurtainSpec {
        level,
        name: "CW".into(),
        a: (60.0, 0.0),
        b: (64.0, 0.0),
        bulge: 0.0,
        base_offset: 0.0,
        height: 3.0,
        u: GridLines::Spacing(1.0),
        v: GridLines::Spacing(1.5),
        interior: bar,
        border: bar,
        lines: Default::default(),
        top: vec![],
    })
    .unwrap();
    let system = m.add_mep_system("SA-1", SystemKind::SupplyAir).unwrap();
    let section = MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.4, h: 0.2 });
    m.add_mep_run(&RunSpec::new(system, level, section, vec![(70.0, 0.0, 2.7), (76.0, 0.0, 2.7)])).unwrap();
    let family = m.load_library_family("Sink").unwrap();
    let comp_type = m.comp_types(family).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, comp_type, 80.0, 0.0)).unwrap();
    m.add_solid(&SolidSpec {
        level,
        name: "Block".into(),
        void: false,
        material: "steel".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion {
            profile: SolidSection::polygon(vec![v2(90.0, 0.0), v2(91.0, 0.0), v2(91.0, 1.0), v2(90.0, 1.0)]),
            start: 0.0,
            end: 0.5,
        },
    })
    .unwrap();
    let form = Form::Cuboid { lo: (100.0, 0.0, 0.0), hi: (102.0, 3.0, 4.0) };
    m.add_mass(&MassSpec { level, name: "Tower".into(), void: false, inplace: false, form }).unwrap();
    let points = (0..30).map(|k| (110.0 + f64::from(k / 5) * 4.0, f64::from(k % 5) * 5.0, 0.2 * f64::from(k / 5))).collect();
    m.add_toposolid(&TopoSpec { name: "Ground".into(), thickness: 1.5, material: "earth".into(), points, breaklines: vec![], boundary: vec![] }).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("brick", 0.2)]).unwrap();
    let curve = [(0.0, 65.0), (4.0, 67.5), (9.0, 64.0), (13.0, 66.5)];
    let spline = m.add_spline_wall(&SplineWallSpec::through(level, wall_type, &curve, 3.0).unwrap()).unwrap();
    let pieces = m.spline_wall_pieces(spline).unwrap();
    m.strip_footings_under_walls(&pieces, 0.6, 0.5, "Concrete").unwrap();
    let slab_type = m.add_slab_type("Roof", &[layer("deck", 0.2)]).unwrap();
    let kind = RoofKind::Footprint { ring: rect(0.0, 80.0, 10.0, 6.0), slopes: vec![Some(30.0); 4], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.5, fascia: 0.0, kind }).unwrap();
    let gutter = library().into_iter().find(|p| p.1 == SweepKind::Gutter).unwrap().0;
    let host = SweepHost::Roof { roof, rakes: false };
    m.add_sweep(&SweepSpec { kind: SweepKind::Gutter, profile: gutter.into(), host, side: -1, z: 0.0, dx: 0.0, dy: 0.0, material: None }).unwrap();
    m.add_soffit(roof, 0.0, 0.05, None).unwrap();
    m.add_skylight(&SkylightSpec { roof, center: (5.0, 81.0), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
    m.add_shaft(&ShaftSpec { level, top_level: top, base_offset: 0.0, top_offset: 0.0, ring: rect(20.0, 80.0, 2.0, 1.0) }).unwrap();
    let line = Curve::polyline(&[v3(2.0, 0.0, 0.0), v3(2.0, 0.0, 3.0)]).unwrap();
    let surface = nurbs::revolve(&line, v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 1.0), std::f64::consts::PI).unwrap();
    let canopy = FreeformSpec {
        level,
        name: "Canopy".into(),
        material: "Glulam".into(),
        surface,
        thickness: 0.12,
        side: ShellSide::Normal,
        trim: Default::default(),
        origin: "revolve".into(),
    };
    let canopy = m.add_freeform(&canopy).unwrap();
    let layers = vec![ShellLayer { name: "Concrete".into(), material: "Concrete".into(), thickness: 0.1 }];
    let skin = m.shell_on_host(canopy, ShellKind::Roof, layers, ShellSide::Normal, vec![], "Skin").unwrap();
    m.add_shell_elem(&skin).unwrap();
    m
}

/// What the check itself once named after the class, whatever the file had.
const NAMES: [&str; 6] = ["Length", "NetArea", "GrossArea", "NetVolume", "GrossVolume", "NetWeight"];

type Said = BTreeMap<(String, String), Vec<String>>;

/// (class, quantity) -> the values found by a specification no value holds: in the model, and in
/// the file it exports.
fn both(m: &mut Model) -> (Said, Said, Report) {
    let (text, _) = export_ifc_with(m, &IfcOptions::default()).unwrap();
    let file = read(text.as_bytes(), Scope::Rooted).unwrap().elems;
    let mut asked: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for e in &file {
        let of = asked.entry(&e.entity).or_insert_with(|| NAMES.into());
        of.extend(e.props.iter().filter(|p| p.set.ends_with("Quantities")).map(|p| p.name.as_str()));
    }
    let asked: Vec<(String, String)> =
        asked.iter().flat_map(|(c, names)| names.iter().map(|n| (c.to_string(), n.to_string()))).collect();
    let specs: String = asked
        .iter()
        .map(|(class, name)| {
            format!(
                r#"<specification name="{class} {name}"><applicability minOccurs="0" maxOccurs="unbounded">
                <entity><name><simpleValue>{class}</simpleValue></name></entity></applicability>
                <requirements><property><propertySet><restriction><pattern value=".*Quantities"/></restriction></propertySet>
                <baseName><simpleValue>{name}</simpleValue></baseName><value><simpleValue>no value</simpleValue></value></property>
                </requirements></specification>"#
            )
        })
        .collect();
    let ids = parse(&format!("<ids><specifications>{specs}</specifications></ids>")).unwrap();
    let found = |r: &Report| -> Said {
        let of = |s: &SpecResult| {
            // `on_parts` names quantities of the parts and has no values
            let of = |f: &Fail| -> Vec<String> {
                f.reasons.iter().filter(|r| r.code != "on_parts").flat_map(|r| r.found.clone()).collect()
            };
            let mut v: Vec<String> = s.fails.iter().flat_map(of).collect();
            v.sort();
            v
        };
        asked.iter().cloned().zip(r.specs.iter().map(of)).filter(|x| !x.1.is_empty()).collect()
    };
    let model = check(m, &ids).unwrap();
    (found(&model), found(&check_facts(&ids, &file)), model)
}

#[test]
fn a_check_of_the_model_finds_the_quantities_of_its_file() {
    let mut m = plain();
    let (model, file, report) = both(&mut m);
    for class in ["IFCWALL", "IFCDOOR", "IFCWINDOW", "IFCSPACE", "IFCSLAB", "IFCFOOTING", "IFCCOLUMN", "IFCBEAM", "IFCCOVERING", "IFCROOF"] {
        let of = |s: &Said| -> Said { s.iter().filter(|x| x.0 .0 == class).map(|(k, v)| (k.clone(), v.clone())).collect() };
        assert!(!of(&file).is_empty(), "{class}: the file states quantities");
        assert_eq!(of(&model), of(&file), "{class}");
    }
    // each value belongs to its own element: the raft is 0.3 m thick, the slab 0.25 m
    let raft: i64 = m.sql().query_row("SELECT id FROM raft", [], |r| r.get(0)).unwrap();
    let width = report.specs.iter().find(|s| s.name == "IFCSLAB Width").expect("asked");
    let of = |key: (String, i64)| width.fails.iter().find(|f| f.key == key).expect("the element").reasons[0].found.clone();
    let said = of(("raft".into(), raft));
    assert!(said.len() == 1 && (said[0].parse::<f64>().unwrap() - 0.3).abs() < 1e-9, "{said:?}");
}

/// Of a truss or a stair the file measures the parts, of a spline wall one wall for all pieces:
/// here no element has a quantity the file does not state.
#[test]
fn no_element_has_a_quantity_its_file_lacks() {
    let (model, file, _) = both(&mut other());
    let mut only: Vec<String> = vec![];
    for ((class, name), values) in &model {
        let there = file.get(&(class.clone(), name.clone()));
        only.extend(values.iter().filter(|v| !there.is_some_and(|t| t.contains(v))).map(|v| format!("{class} {name} {v}")));
    }
    assert!(only.is_empty(), "not in the file: {}", only.join("; "));
    for class in ["IFCWALL", "IFCMEMBER", "IFCFOOTING", "IFCROOF"] {
        assert!(model.keys().any(|k| k.0 == class), "{class} has its quantities");
    }
}

fn asks(entity: &str, set: &str, name: &str) -> String {
    format!(
        r#"<specification name="{entity} {name}"><applicability minOccurs="0" maxOccurs="unbounded">
        <entity><name><restriction><pattern value="{entity}"/></restriction></name></entity></applicability>
        <requirements><property><propertySet><restriction><pattern value="{set}"/></restriction></propertySet>
        <baseName><restriction><pattern value="{name}"/></restriction></baseName></property></requirements></specification>"#
    )
}

fn ids_of(specs: &[String]) -> Ids {
    parse(&format!("<ids><specifications>{}</specifications></ids>", specs.concat())).unwrap()
}

#[test]
fn one_export_serves_every_specification_until_the_model_changes() {
    let mut m = plain();
    let kept = Kept::default();
    let run = |m: &mut Model, ids: &Ids| {
        let state = State::of(m, &[]);
        assert!(state.is_some());
        crate::sheets::finish(check_steps(m, ids, &kept, state, &|_, _, _| {})).unwrap()
    };
    let plainly = ids_of(&[asks("IFCWALL", "Pset_WallCommon", "FireRating")]);
    run(&mut m, &plainly);
    assert_eq!(kept.exports(), 0, "no quantity is asked for");
    let quantities = ids_of(&[
        asks("IFCWALL", "Qto_.*", "Length"),
        asks("IFCSLAB", "Qto_.*", "Width"),
        asks("IFCBEAM", "Qto_.*", "Length"),
    ]);
    let first = run(&mut m, &quantities);
    assert_eq!(kept.exports(), 1, "one for three specifications");
    assert_eq!(run(&mut m, &quantities), first);
    run(&mut m, &plainly);
    assert_eq!(kept.exports(), 1, "nothing was changed");
    m.add_level("L9", 30.0).unwrap();
    run(&mut m, &quantities);
    assert_eq!(kept.exports(), 2);
    m.undo().unwrap();
    assert_eq!(run(&mut m, &quantities), first);
    assert_eq!(kept.exports(), 3, "an undo is a change too");
}

#[test]
fn a_quantity_only_the_parts_have_is_named_as_such() {
    let mut m = other();
    let rep = check(&mut m, &ids_of(&[asks(".*", ".*Quantities", ".*"), asks(".*", ".*Quantities", "Nothing")])).unwrap();
    for table in ["truss", "beam_system", "gridshell", "stair", "ramp"] {
        let why = |i: usize| {
            let fail = rep.specs[i].fails.iter().find(|f| f.key.0 == table).unwrap_or_else(|| panic!("{table} fails"));
            fail.reasons[0].clone()
        };
        let r = why(0);
        assert_eq!(r.code, "on_parts", "{table}");
        assert!(!r.found.is_empty() && r.found.iter().all(|q| q.contains("Quantities.")), "{table}: {:?}", r.found);
        assert!(report::Labels::default().reason_text(&r).contains("only on the parts"), "{table}");
        assert_eq!(why(1).code, "missing", "{table}: no part has it either");
    }
}

/// A part whose export fails is named, its elements are not said to lack the quantity, and the
/// others are checked.
#[test]
fn a_failed_part_of_the_export_does_not_end_the_check() {
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            crate::ifc::fail_part(None);
        }
    }
    let _off = Off;
    let mut m = plain();
    let ids = ids_of(&[asks("IFCWALL", "Qto_.*", "Length"), asks("IFCROOF", "Qto_.*", ".*"), asks("IFCROOF", "Pset_X", "Y")]);
    crate::ifc::fail_part(Some("roofs, columns and beams"));
    assert!(export_ifc_with(&m, &IfcOptions::default()).is_err(), "a file to be saved is whole or not at all");
    let rep = check(&mut m, &ids).unwrap();
    assert!(rep.unread.len() == 1 && rep.unread[0].starts_with("roofs, columns and beams: "), "{:?}", rep.unread);
    assert!(rep.specs[0].ok() && rep.specs[0].applicable.len() == 4, "{:?}", rep.specs[0].fails);
    let code = |i: usize| rep.specs[i].fails[0].reasons[0].code;
    assert_eq!((code(1), code(2)), ("unread", "missing"));
}

/// A specification of IFC2X3 alone meets the quantity sets under the one name they have there.
#[test]
fn a_specification_of_ifc2x3_meets_the_names_of_that_schema() {
    let mut m = plain();
    let of = |versions: &str, set: &str| {
        asks("IFCWALL", set, "Length").replacen("<specification ", &format!("<specification ifcVersion=\"{versions}\" "), 1)
    };
    let all = [
        ("IFC2X3", "BaseQuantities", true),
        ("IFC2X3", "Qto_WallBaseQuantities", false),
        ("IFC4", "Qto_WallBaseQuantities", true),
        ("IFC4X3_ADD2", "Qto_WallBaseQuantities", true),
        ("IFC2X3 IFC4", "Qto_WallBaseQuantities", true),
        ("IFC4", "BaseQuantities", false),
    ];
    let specs: Vec<String> = all.iter().map(|(v, set, _)| of(v, set)).collect();
    let rep = check(&mut m, &ids_of(&specs)).unwrap();
    for ((version, set, ok), s) in all.iter().zip(&rep.specs) {
        assert_eq!(s.ok(), *ok, "{version} {set}: {:?}", s.fails.first());
    }
    // the exported files say the same
    for (schema, set) in [(crate::ifc::IfcSchema::Ifc2x3, "BaseQuantities"), (crate::ifc::IfcSchema::Ifc4x3, "Qto_WallBaseQuantities")] {
        let (text, _) = export_ifc_with(&m, &IfcOptions { schema, ..Default::default() }).unwrap();
        let file = read(text.as_bytes(), Scope::Rooted).unwrap().elems;
        let wall = file.iter().find(|e| e.entity == "IFCWALL" || e.entity == "IFCWALLSTANDARDCASE").expect("a wall");
        assert!(wall.props.iter().any(|p| p.set == set && p.name == "Length"), "{set}: {:?}", wall.sets);
    }
}

/// A copy at the same journal entry uses the elements its model left, and they can be let go.
#[test]
fn a_copy_uses_the_elements_of_its_model() {
    let mut m = plain();
    let kept = Kept::default();
    let ids = ids_of(&[asks("IFCWALL", "Qto_.*", "Length")]);
    let run = |m: &mut Model, state| crate::sheets::finish(check_steps(m, &ids, &kept, state, &|_, _, _| {})).unwrap();
    let state = State::of(&m, &[]);
    let first = run(&mut m, state);
    let mut copy = plain();
    let at = State::of(&copy, &[]).map(|s| s.at_head(m.change_head()));
    assert_eq!(run(&mut copy, at), first);
    assert_eq!(kept.exports(), 1);
    let own = State::of(&copy, &[]);
    run(&mut copy, own);
    assert_eq!(kept.exports(), 2, "another model");
    kept.clear();
    assert!(kept.is_empty());
}
