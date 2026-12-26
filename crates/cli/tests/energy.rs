// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The analytical energy export on the sample projects the generator makes: a housing block from
//! the example brief and an office from the same brief with the office template. Counts and areas
//! of the surfaces are checked against the rooms, both files pass the schema-level checks, and with
//! `DDC_ENERGY_OUT` set the files are left in that folder for the schema validation of the CI job
//! (xmllint against the gbXML XSD, EnergyPlus on the IDF).
#![cfg(feature = "link")]

use std::path::{Path, PathBuf};

use ddc_cli::export::{write, Format};
use ddc_cli::gen::{run, GenArgs};
use ddc_io::energy::{self, SurfKind};
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("../../io/contract/examples/brief.de-residential.json");

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_energy_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn housing() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn office() -> Value {
    let mut b = housing();
    b["use"] = json!({"category": "office"});
    b["generator"] = json!({"template": "office"});
    b.as_object_mut().unwrap().remove("programme");
    b["programme"] = json!({"spaces": [{"kind": "office", "area_m2": 25, "count": 6}, {"kind": "wc", "area_m2": 4, "count": 2}]});
    b
}

fn generate(brief: &Value, d: &Path) -> PathBuf {
    let b = d.join("brief.json");
    std::fs::write(&b, brief.to_string()).unwrap();
    let out = d.join("m.ddc");
    let (text, code) = run(&GenArgs { brief: b, out: out.clone(), force: true, metrics: None }, true, true);
    assert_eq!(code, 0, "{text}");
    out
}

/// Where the CI job collects the files, if it asked for them.
fn keep(from: &Path, name: &str) {
    if let Some(to) = std::env::var_os("DDC_ENERGY_OUT") {
        let to = PathBuf::from(to);
        std::fs::create_dir_all(&to).unwrap();
        std::fs::copy(from, to.join(name)).unwrap();
    }
}

/// TEST NUMBERS: the generated project names no design numbers and some materials have no
/// data; the export invents none, so the test gives them (they stand for nothing).
fn give_numbers(m: &ddc_model::Model) {
    m.sql()
        .execute_batch(
            "UPDATE material SET conductivity=COALESCE(conductivity,1.0), density=COALESCE(density,1000.0), \
             specific_heat=COALESCE(specific_heat,1000.0); DELETE FROM prop WHERE kind='project' AND ref=0 AND key LIKE 'Energy.%'; \
             INSERT INTO prop(kind,ref,key,value,unit) VALUES ('project',0,'Energy.U.Wall',0.4,'test'),('project',0,'Energy.U.Roof',0.3,'test'),\
             ('project',0,'Energy.U.Floor',0.5,'test'),('project',0,'Energy.U.Window',1.5,'test'),('project',0,'Energy.U.Door',2.0,'test'),\
             ('project',0,'Energy.SHGC',0.5,'test');",
        )
        .unwrap();
}

fn check_project(name: &str, brief: &Value) {
    let d = dir(name);
    let file = generate(brief, &d);
    let loaded = ddc_cli::load::load(&file).unwrap();
    let m = &loaded.model;
    give_numbers(m);

    // the CLI writes both files through the export path every `ddc open --export` takes
    let gb = d.join(format!("{name}.gbxml"));
    let idf = d.join(format!("{name}.idf"));
    let w1 = write(m, Format::parse("gbxml").unwrap(), &gb, false).unwrap();
    let w2 = write(m, Format::parse("idf").unwrap(), &idf, false).unwrap();
    assert_eq!(w1, w2, "both files say the same about what was assumed");
    keep(&gb, &format!("{name}.gbxml"));
    keep(&idf, &format!("{name}.idf"));

    let e = energy::build(m).unwrap();
    let rooms: f64 = m.sql().query_row("SELECT SUM(area) FROM room_qty", [], |r| r.get(0)).unwrap();
    let n_rooms: i64 = m.sql().query_row("SELECT COUNT(*) FROM room_qty WHERE area > 0", [], |r| r.get(0)).unwrap();
    assert!(n_rooms >= 8, "{name}: the sample has rooms ({n_rooms})");
    assert_eq!(e.spaces.len() as i64, n_rooms, "{name}: a space for every room");
    assert!((e.spaces.iter().map(|s| s.area).sum::<f64>() - rooms).abs() < 1e-6 * rooms.max(1.0));

    // every space has one floor, and one top of its own or the floor of the room above
    let floors = e.surfaces.iter().filter(|s| s.kind.is_floor()).count();
    assert_eq!(floors, e.spaces.len(), "{name}: one floor for each space");
    // a room under a sloped roof has one roof surface for each facet it spans
    let roofed: std::collections::BTreeSet<usize> =
        e.surfaces.iter().filter(|s| matches!(s.kind, SurfKind::Roof | SurfKind::Ceiling)).map(|s| s.space).collect();
    let shared = e.surfaces.iter().filter(|s| s.kind == SurfKind::InteriorFloor && matches!(s.boundary, energy::Boundary::Space(_))).count();
    assert_eq!(roofed.len() + shared, e.spaces.len(), "{name}: one top for each space, own or shared");
    // floor area is the net outline area of the spaces: the outline less its holes
    let shoelace = |r: &[(f64, f64)]| (0..r.len()).map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1).sum::<f64>().abs() / 2.0;
    let outline: f64 = e.spaces.iter().map(|s| shoelace(&s.outline) - s.holes.iter().map(|h| shoelace(h)).sum::<f64>()).sum();
    let floor_area: f64 = e.surfaces.iter().filter(|s| s.kind.is_floor()).map(|s| s.area).sum();
    assert!((floor_area - outline).abs() < 1e-6 * outline.max(1.0), "{name}: {floor_area} vs {outline}");
    // walls: the length along the room outlines is written once for an outside wall and shared
    // between two rooms for an inside one
    let length = |r: &[(f64, f64)]| (0..r.len()).map(|i| (r[(i + 1) % r.len()].0 - r[i].0).hypot(r[(i + 1) % r.len()].1 - r[i].1)).sum::<f64>();
    let perimeter: f64 = e.spaces.iter().map(|s| length(&s.outline) + s.holes.iter().map(|h| length(h)).sum::<f64>()).sum();
    let written: f64 = e
        .surfaces
        .iter()
        .filter(|s| s.kind.is_wall() || s.kind == SurfKind::Air)
        .map(|s| s.width * if matches!(s.boundary, energy::Boundary::Space(_)) { 2.0 } else { 1.0 })
        .sum();
    assert!((written - perimeter).abs() < 1e-6 * perimeter.max(1.0), "{name}: wall length {written} of {perimeter}");
    assert!(e.area_of(SurfKind::ExteriorWall) > 0.0 && e.area_of(SurfKind::Roof) > 0.0);
    // openings: at most the model's windows and doors, and the sample has some
    let in_model: i64 = m.sql().query_row("SELECT COUNT(*) FROM opening WHERE kind IN ('window','door')", [], |r| r.get(0)).unwrap();
    let s = e.summary();
    assert!(s.openings > 0 && s.openings as i64 <= in_model, "{name}: {} of {in_model} openings", s.openings);
    assert!(s.window_area > 0.0);
    // constructions of the sample's types have layers and a U-value
    let typed: Vec<_> = e.constructions.iter().filter(|c| !c.default).collect();
    assert!(!typed.is_empty(), "{name}: the wall and slab types are the constructions");
    for c in typed {
        let u = c.u.unwrap_or_else(|| panic!("{name}: {} has no U-value: {:?}", c.name, e.warnings));
        assert!(u > 0.0 && u < 100.0, "{name}: {} U {u}", c.name);
        assert!(!c.layers.is_empty());
    }

    // both files pass the checks of their formats and say what the model says
    let g = energy::gbxml::check(&std::fs::read_to_string(&gb).unwrap()).unwrap();
    assert_eq!((g.spaces, g.surfaces, g.openings), (e.spaces.len(), e.surfaces.len(), s.openings));
    let c = energy::idf::check(&std::fs::read_to_string(&idf).unwrap()).unwrap();
    let pairs = e.surfaces.iter().filter(|s| matches!(s.boundary, energy::Boundary::Space(_))).count();
    assert_eq!(c["BuildingSurface:Detailed"], e.surfaces.len() + pairs);
    assert_eq!(c["Zone"], e.spaces.len());
}

#[test]
fn the_housing_sample_exports_to_gbxml_and_idf() {
    check_project("housing", &housing());
}

#[test]
fn the_office_sample_exports_to_gbxml_and_idf() {
    check_project("office", &office());
}

#[test]
fn the_export_is_the_same_every_time() {
    let d = dir("det");
    let file = generate(&office(), &d);
    let loaded = ddc_cli::load::load(&file).unwrap();
    give_numbers(&loaded.model);
    let a = energy::export_gbxml(&loaded.model).unwrap().0;
    let b = energy::export_gbxml(&loaded.model).unwrap().0;
    assert_eq!(a, b);
    assert_eq!(energy::export_idf(&loaded.model).unwrap().0, energy::export_idf(&loaded.model).unwrap().0);
}

#[test]
fn the_cli_names_a_wrong_extension_and_keeps_an_existing_file() {
    let d = dir("ext");
    let file = generate(&office(), &d);
    let loaded = ddc_cli::load::load(&file).unwrap();
    let e = write(&loaded.model, Format::parse("gbxml").unwrap(), &d.join("a.idf"), false).unwrap_err();
    assert!(e.contains(".gbxml"), "{e}");
    let e = write(&loaded.model, Format::parse("idf").unwrap(), &d.join("a.txt"), false).unwrap_err();
    assert!(e.contains(".idf"), "{e}");
    let out = d.join("a.xml");
    write(&loaded.model, Format::parse("gbxml").unwrap(), &out, false).unwrap();
    assert!(write(&loaded.model, Format::parse("gbxml").unwrap(), &out, false).is_err(), "an existing file is kept");
    assert!(Format::parse("energyplus").is_ok());
}
