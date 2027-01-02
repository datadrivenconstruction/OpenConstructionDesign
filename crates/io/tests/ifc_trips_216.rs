// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Through IFC and back: forms joined across levels, a copied level, a duplicated material, the
//! place of a project and ports no run touches.

use ddc_geom::csg::{BoolOp, Body};
use ddc_io::ifc::{export_ifc, import_ifc};
use ddc_model::{
    CompSpec, Form, LayerSpec, MassSpec, MaterialSpec, Model, OpeningSpec, SiteProps, SlabSpec, SystemKind, WallSpec,
};

fn read(m: &mut Model, text: &str) -> ddc_io::ifc::ImportReport {
    import_ifc(m, text.as_bytes()).unwrap()
}

fn fresh(text: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    read(&mut m, text);
    m
}

fn rows(m: &Model, sql: &str) -> Vec<String> {
    let mut st = m.sql().prepare(sql).unwrap();
    let r = st.query_map([], |r| r.get::<_, String>(0)).unwrap();
    r.map(Result::unwrap).collect()
}

fn form(m: &mut Model, level: i64, void: bool, lo: (f64, f64, f64), hi: (f64, f64, f64)) -> i64 {
    m.add_mass(&MassSpec { level, name: format!("F{level}"), void, inplace: false, form: Form::Cuboid { lo, hi } }).unwrap()
}

/// Volume, lowest and highest point of a body.
fn size(b: &Body) -> [f64; 3] {
    let (lo, hi) = b.bbox().unwrap();
    [b.volume(), lo.z, hi.z].map(|v| (v * 1e4).round() / 1e4)
}

fn solid(m: &Model) -> i64 {
    m.sql().query_row("SELECT id FROM mass WHERE void=0", [], |r| r.get(0)).unwrap()
}

#[test]
fn forms_joined_across_levels_keep_their_shape() {
    let mut m = Model::open(":memory:").unwrap();
    let (low, high) = (m.add_level("L1", 0.5).unwrap(), m.add_level("L2", 3.5).unwrap());
    let a = form(&mut m, low, false, (0., 0., 0.), (4., 4., 3.));
    let b = form(&mut m, high, false, (1., 1., 0.), (3., 3., 2.));
    m.combine_masses(a, b, BoolOp::Union).unwrap();
    assert_eq!(size(&m.mass_body(a).unwrap()), [56.0, 0.5, 5.5]);
    let file = export_ifc(&m).unwrap();
    let mut back = fresh(&file);
    for turn in ["read", "read again"] {
        assert_eq!(size(&back.mass_body(solid(&back)).unwrap()), [56.0, 0.5, 5.5], "{turn}");
        read(&mut back, &file);
    }
}

#[test]
fn a_form_cut_by_a_void_of_another_level_stays_cut() {
    let mut m = Model::open(":memory:").unwrap();
    let (low, high) = (m.add_level("L1", 0.5).unwrap(), m.add_level("L2", 3.5).unwrap());
    let a = form(&mut m, low, false, (0., 0., 0.), (4., 4., 3.));
    let b = form(&mut m, high, true, (1., 1., -1.), (2., 2., 1.));
    m.join_geometry(("mass", a), ("mass", b)).unwrap();
    assert_eq!(size(&m.joined_body("mass", a).unwrap()), [47.0, 0.5, 3.5]);
    let file = export_ifc(&m).unwrap();
    let mut back = fresh(&file);
    for turn in ["read", "read again"] {
        assert_eq!(size(&back.joined_body("mass", solid(&back)).unwrap()), [47.0, 0.5, 3.5], "{turn}");
        read(&mut back, &file);
    }
}

#[test]
fn a_copied_level_comes_back_beside_the_first() {
    let mut m = Model::open(":memory:").unwrap();
    let low = m.add_level("L1", 0.0).unwrap();
    let lay = |n: &str, thickness| LayerSpec { material: n.into(), thickness };
    let wall_type = m.add_wall_type("W", &[lay("Brick", 0.2)]).unwrap();
    let slab_type = m.add_slab_type("S", &[lay("Concrete", 0.25)]).unwrap();
    let wall = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: low, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_wall(&wall).unwrap();
    m.add_opening(w, &OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.5, kind: "window".into() }).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    m.add_slab(&SlabSpec { level: low, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
    let clip = m.clip_level(low).unwrap().unwrap();
    let high = m.add_level("L2", 3.2).unwrap();
    m.clip_paste_levels(&clip, &[high]).unwrap();

    let all = |m: &Model| -> Vec<String> {
        [
            "SELECT 'wall ' || l.name || ' ' || ROUND(w.ax, 4) || ' ' || ROUND(w.bx, 4) || ' ' || ROUND(w.height, 4) FROM wall w JOIN level l ON l.id=w.level ORDER BY 1",
            "SELECT 'opening ' || l.name || ' ' || ROUND(o.along, 4) || ' ' || ROUND(o.sill, 4) || ' ' || o.kind FROM opening o JOIN wall w ON w.id=o.wall \
             JOIN level l ON l.id=w.level ORDER BY 1",
            "SELECT 'slab ' || l.name FROM slab s JOIN level l ON l.id=s.level ORDER BY 1",
        ]
        .iter()
        .flat_map(|q| rows(m, q))
        .collect()
    };
    let want = all(&m);
    assert_eq!(want.len(), 6, "{want:?}");
    let file = export_ifc(&m).unwrap();
    let mut back = fresh(&file);
    for turn in ["read", "read again"] {
        assert_eq!(all(&back), want, "{turn}");
        read(&mut back, &file);
    }
}

#[test]
fn a_duplicated_material_comes_back_with_its_values() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let spec = MaterialSpec { density: Some(1234.0), conductivity: Some(0.37), ..m.material("Brick").unwrap().spec };
    m.set_material("Brick", &spec).unwrap();
    let copy = m.duplicate_material("Brick").unwrap();
    let wall_type = m
        .add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }, LayerSpec { material: copy.clone(), thickness: 0.1 }])
        .unwrap();
    m.add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    let back = fresh(&export_ifc(&m).unwrap());
    for name in ["Brick", copy.as_str()] {
        let (is, was) = (back.material(name).unwrap().spec, m.material(name).unwrap().spec);
        assert_eq!((is.density, is.conductivity, is.specific_heat), (was.density, was.conductivity, was.specific_heat), "{name}");
        assert_eq!(is.density, Some(1234.0), "{name}");
    }
    assert_eq!(rows(&back, "SELECT material FROM wall_type_layer ORDER BY pos"), ["Brick", copy.as_str()]);
}

/// A project with a level in a national grid.
fn placed() -> SiteProps {
    SiteProps {
        north_deg: 20.0,
        base: (691_000.0, 5_335_000.0, 520.0),
        crs_code: "EPSG:25832".into(),
        ..Default::default()
    }
}

#[test]
fn a_project_with_another_place_takes_no_coordinate_system() {
    let mut p = Model::open(":memory:").unwrap();
    p.add_level("L1", 0.0).unwrap();
    p.set_site(&placed()).unwrap();
    let file = export_ifc(&p).unwrap();
    let other_base = (2_600_000.0, 1_200_000.0, 400.0);
    for own in [
        SiteProps { north_deg: 5.0, ..Default::default() },
        SiteProps { base: other_base, ..Default::default() },
        SiteProps { base: other_base, north_deg: 20.0, ..Default::default() },
    ] {
        let mut m = Model::open(":memory:").unwrap();
        m.set_site(&own).unwrap();
        let said = read(&mut m, &file);
        assert_eq!(m.site().unwrap(), own, "the base point and north of the file are not those of the project");
        assert!(!export_ifc(&m).unwrap().contains("IFCMAPCONVERSION("));
        if own.north_deg != 20.0 {
            assert!(said.warnings.iter().any(|w| w.contains("20")), "{:?}", said.warnings);
        }
    }
    // the same place, and a north that is the one of the file
    for own in [SiteProps::default(), SiteProps { north_deg: 20.0, ..Default::default() }, SiteProps { crs_code: String::new(), ..placed() }] {
        let mut m = Model::open(":memory:").unwrap();
        m.set_site(&own).unwrap();
        read(&mut m, &file);
        let s = m.site().unwrap();
        assert_eq!(s.crs_code, "EPSG:25832");
        assert!((s.base.0 - 691_000.0).abs() < 1e-3 && (s.base.1 - 5_335_000.0).abs() < 1e-3 && (s.north_deg - 20.0).abs() < 1e-6, "{s:?}");
        read(&mut m, &file);
        assert_eq!(m.site().unwrap(), s, "read again");
    }
}

/// System, its kind and the own flow of each stored port.
fn ports(m: &Model) -> Vec<String> {
    rows(
        m,
        "SELECT p.connector || ': ' || COALESCE(s.name || ' ' || s.kind, '-') || ' ' || COALESCE(p.flow, '-') \
         FROM mep_port p LEFT JOIN mep_system s ON s.id=p.system ORDER BY p.connector",
    )
}

#[test]
fn a_port_no_run_touches_keeps_its_system_and_flow() {
    let mut p = Model::open(":memory:").unwrap();
    let level = p.add_level("L1", 0.0).unwrap();
    let family = p.load_library_family("Sink").unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    let sink = p.add_component(&CompSpec::at(level, ctype, 2.0, 1.0)).unwrap();
    let names: Vec<String> = p.component_ports(Some(sink)).unwrap().into_iter().map(|c| c.name).collect();
    let free = names.iter().find(|n| *n != "Waste").unwrap().clone();
    let san = p.add_mep_system("SAN", SystemKind::Sanitary).unwrap();
    let put = "INSERT INTO mep_port(comp,connector,system) VALUES (?1,'Waste',?2)";
    p.sql().execute(put, [sink, san]).unwrap();
    p.mep_set_port_flow(sink, &free, Some(0.25)).unwrap();
    let want = ports(&p);
    assert_eq!(want.len(), 2);

    let file = export_ifc(&p).unwrap();
    let mut m = fresh(&file);
    assert_eq!(ports(&m), want, "the flow of a family is no flow of its own");
    read(&mut m, &file);
    assert_eq!(ports(&m), want, "read again");
    assert_eq!(rows(&m, "SELECT name FROM mep_system"), ["SAN"]);
    let id = |t: &str| t.lines().find(|l| l.contains("=IFCDISTRIBUTIONSYSTEM(")).unwrap().split('\'').nth(1).unwrap().to_string();
    let again = export_ifc(&m).unwrap();
    assert_eq!(id(&again), id(&file), "the system keeps its GlobalId");
    assert_eq!(again.matches("=IFCDISTRIBUTIONSYSTEM(").count(), 1);

    // changed here: stays; changed in the file: comes
    m.sql().execute("UPDATE mep_port SET flow=0.5 WHERE flow IS NOT NULL", []).unwrap();
    read(&mut m, &file);
    assert!(ports(&m).iter().any(|r| r.ends_with(" 0.5")), "{:?}", ports(&m));
    p.mep_set_port_flow(sink, &free, Some(0.75)).unwrap();
    p.sql().execute("UPDATE mep_port SET system=NULL", []).unwrap();
    read(&mut m, &export_ifc(&p).unwrap());
    assert!(ports(&m).iter().any(|r| r.ends_with(" 0.75")), "{:?}", ports(&m));
    assert!(ports(&m).iter().all(|r| !r.contains("SAN")), "taken out of its system in the file: {:?}", ports(&m));
}

#[test]
fn ports_read_from_a_file_go_with_undo() {
    let mut p = Model::open(":memory:").unwrap();
    let level = p.add_level("L1", 0.0).unwrap();
    let family = p.load_library_family("Sink").unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    let sink = p.add_component(&CompSpec::at(level, ctype, 2.0, 1.0)).unwrap();
    let san = p.add_mep_system("SAN", SystemKind::Sanitary).unwrap();
    p.sql().execute("INSERT INTO mep_port(comp,connector,system) VALUES (?1,'Waste',?2)", [sink, san]).unwrap();
    let mut m = fresh(&export_ifc(&p).unwrap());
    assert_eq!(ports(&m).len(), 1);
    m.undo().unwrap();
    assert!(ports(&m).is_empty() && rows(&m, "SELECT name FROM mep_system").is_empty());
}
