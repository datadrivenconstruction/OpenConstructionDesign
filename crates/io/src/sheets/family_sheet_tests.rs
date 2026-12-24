// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::collections::BTreeMap;

use ddc_model::{CompSpec, ElKey, Model};

use super::assembly::{family_keys, make_assembly_sheet, AssemblyOptions};
use super::dset_tests::{catalog, ctx_for};
use super::set::{compose_sheet, Ctx};
use super::table::Table;
use super::{LengthUnits, Mark, SheetDrawing};

const JIG: &str = "family Jig
category generic
host none
param A length type 30mm
param B length type 10mm
type \"Std\"
nest Base Plate at(0, 0, 0)
nest Stud Pin at(1m, 1m, 1m)
mate axis Base.Bore Stud.Shank
mate flush Base.Over Stud.Foot
tolerance general 0.2mm
tolerance A 0.05mm
tolerance B +0.021mm 0mm H7
stack Gap A -B
surface Base.Over \"Ra 3.2\"
begin
family Plate
param T length type 10mm
ref Under z = 0mm
ref Over z = T
ref West x = 0mm
ref East x = 100mm
extrude Body rect(0, 0, 100mm, 60mm) z(0, T)
extrude Bore circle(70mm, 30mm, 5mm) z(0, T) void
end
begin
family Pin
ref Foot z = 0mm
ref Side x = -4mm
extrude Shank circle(0, 0, 4mm) z(0, 40mm)
end
";

fn words() -> impl Fn(&str) -> String {
    let mut cat: BTreeMap<String, String> = catalog("en");
    for src in [
        include_str!("../../../ui/data/i18n/en/assembly_sheet.json"),
        include_str!("../../../ui/data/i18n/en/family_sheet.json"),
    ] {
        let own: BTreeMap<String, String> = serde_json::from_str(src).unwrap();
        cat.extend(own);
    }
    move |k: &str| cat.get(k).cloned().unwrap_or_else(|| k.to_string())
}

fn none(_: &str) -> Option<Table> {
    None
}

fn jig() -> (Model, Vec<ElKey>) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let family = m.load_family(JIG).unwrap();
    let ctype = m.comp_types(family).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, ctype, 0.0, 0.0)).unwrap();
    let keys = family_keys(&m, "Jig").unwrap();
    (m, keys)
}

fn texts(d: &SheetDrawing) -> String {
    d.marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Text { s, .. } => Some(s.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn made(ctx: &Ctx) -> SheetDrawing {
    let (mut m, keys) = jig();
    let (id, p) = make_assembly_sheet(&mut m, &keys, &AssemblyOptions::default(), ctx).unwrap();
    assert_eq!(p.parts, 2);
    assert!(m.viewports(id).unwrap().is_empty(), "the drawing is composed with the sheet");
    compose_sheet(&m, id, ctx).unwrap().drawing
}

#[test]
fn a_family_sheet_has_views_parts_holes_tolerances_and_the_chain() {
    let t = words();
    let d = made(&ctx_for(&t, &none));
    let all = texts(&d);
    for want in [
        "Front view",
        "Side view",
        "Top view",
        "Exploded view",
        "Section A-A",
        "Parts list",
        "Holes",
        "Ø10",
        "through",
        "General tolerance ±0.2",
        "-0.05",
        "B H7",
        "+0.021",
        "Gap = A - B = 20",
        "Worst case: +0.05 / -0.071",
        "Statistical",
        "Ra 3.2",
    ] {
        assert!(all.contains(want), "{want}: {all}");
    }
    // the marks reach every export
    let dxf = crate::dxf::write_string(&d.to_dxf());
    assert!(dxf.contains("Gap = A - B = 20"), "DXF");
    let svg = crate::svg::write(&d.to_pdf_sheet(), &crate::svg::Options::default()).unwrap();
    assert!(svg.contains("Gap = A - B = 20"), "SVG");
    assert!(!d.to_pdf().unwrap().is_empty());
    let (dwg, ..) = super::to_dwg(&[("1", "Jig", &d)]).unwrap();
    assert!(!dwg.is_empty());
}

#[test]
fn a_part_left_free_by_its_mates_is_a_note_and_no_warning_of_the_sheet() {
    let t = words();
    let ctx = ctx_for(&t, &none);
    let (mut m, keys) = jig();
    let (id, plan) = make_assembly_sheet(&mut m, &keys, &AssemblyOptions::default(), &ctx).unwrap();
    assert!(plan.warnings.iter().any(|w| w.contains("is free")), "{:?}", plan.warnings);
    let sheet = compose_sheet(&m, id, &ctx).unwrap();
    assert!(sheet.warnings.is_empty(), "{:?}", sheet.warnings);
    assert!(texts(&sheet.drawing).contains("is free"));
}

#[test]
fn the_family_sheet_is_in_inches_when_the_project_is() {
    let t = words();
    let mut ctx = ctx_for(&t, &none);
    ctx.units = LengthUnits::Imperial;
    let all = texts(&made(&ctx));
    assert!(all.contains("3.937\""), "the plate is 100 mm long: {all}");
    assert!(all.contains("Ø0.3937\""), "{all}");
}

#[test]
fn a_family_sheet_made_before_keeps_its_layout() {
    let (mut m, keys) = jig();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let (id, _) = make_assembly_sheet(&mut m, &keys, &AssemblyOptions::default(), &ctx).unwrap();
    // as a sheet made before families had a layout of their own
    let mut def = m.sheet(id).unwrap();
    def.fields.remove(super::FAMILY_FIELD);
    m.update_sheet(id, &def).unwrap();
    let (again, plan) = make_assembly_sheet(&mut m, &keys, &AssemblyOptions::default(), &ctx).unwrap();
    assert_eq!(again, id);
    assert!(!plan.views.is_empty(), "the model views of the earlier layout");
    assert!(!m.sheet(id).unwrap().fields.contains_key(super::FAMILY_FIELD));
}

#[test]
fn datums_and_frames_are_drawn_from_what_the_person_entered() {
    let framed = JIG.replacen(
        "surface Base.Over",
        "datum A Base.Under\ngtol Base.Over parallelism 0.04mm datum A\ngtol Base.Bore position 0.1mm datum A\nsurface Base.Over",
        1,
    );
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let family = m.load_family(&framed).unwrap();
    let ctype = m.comp_types(family).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, ctype, 0.0, 0.0)).unwrap();
    let keys = family_keys(&m, "Jig").unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let (id, _) = make_assembly_sheet(&mut m, &keys, &AssemblyOptions::default(), &ctx).unwrap();
    let all = texts(&compose_sheet(&m, id, &ctx).unwrap().drawing);
    for want in ["0.04", "0.1", "A"] {
        assert!(all.lines().any(|l| l == want), "{want}: {all}");
    }
}

#[test]
fn a_saved_family_naming_a_missing_face_opens_and_warns() {
    let path = std::env::temp_dir().join(format!("family_noface_{}.ocd", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = path.to_str().unwrap();
    let family = Model::open(file).unwrap().load_family(JIG).unwrap();
    let db = rusqlite::Connection::open(file).unwrap();
    let edited = db
        .execute("UPDATE comp_family SET def = replace(def, 'surface Base.Over', 'surface Base.Gone')", [])
        .unwrap();
    assert_eq!(edited, 1);
    drop(db);

    let mut m = Model::open(file).unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let ctype = m.comp_types(family).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, ctype, 0.0, 0.0)).unwrap();
    let saved = m.family_def(family).unwrap();
    assert!(saved.contains("Base.Gone"));
    m.reload_family(family, &saved).unwrap();
    let t = words();
    let ctx = ctx_for(&t, &none);
    let keys = family_keys(&m, "Jig").unwrap();
    let (id, plan) = make_assembly_sheet(&mut m, &keys, &AssemblyOptions::default(), &ctx).unwrap();
    assert!(plan.warnings.iter().any(|w| w.contains("Base.Gone")), "{:?}", plan.warnings);
    compose_sheet(&m, id, &ctx).unwrap();
    // new text is refused
    let new = JIG.replace("family Jig", "family Other").replace("surface Base.Over", "surface Base.Gone");
    let e = m.load_family(&new).unwrap_err().to_string();
    assert!(e.contains("surface Base.Gone"), "{e}");
    drop(m);
    let _ = std::fs::remove_file(&path);
}
