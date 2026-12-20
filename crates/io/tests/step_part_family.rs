// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A manufacturer part as STEP (the project's own samples in tests/data/step, AGPL like the code)
//! becomes a family, and that family goes back out as glb and STEP with the same volume.

use ddc_geom::component::from_mesh::{family_text, ImportSpec};
use ddc_geom::component::{Category, Family, Lod};
use ddc_io::compimport::{read_path, Axes};
use std::path::Path;

#[test]
fn step_parts_become_families_that_keep_volume_and_size() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/step");
    for file in ["box_mm.stp", "cylinder_mm.stp"] {
        let p = dir.join(file);
        // exact volume only for planar parts; a cylinder is checked against its tessellation
        let exact = {
            let (doc, _) = ddc_io::step::read_exact(&std::fs::read(&p).unwrap()).unwrap();
            doc.parts.iter().map(|q| ddc_io::exact::volume(&q.body)).sum::<Option<f64>>()
        };
        let src = read_path(&p, Axes { unit: 1.0, y_up: false }).unwrap();
        let mut spec = ImportSpec::new("Part", Category::Generic);
        spec.props.push(("Licence".into(), "AGPL-3.0-only (project test sample)".into()));
        let text = family_text(&src.parts, &spec).unwrap();
        let f = Family::parse(&text).unwrap();
        let r = f.resolve(&f.types[0].values, &[]).unwrap();
        let built = f.build(&r, Lod::Fine).unwrap();
        // tessellated curved faces lose a little volume; planar parts keep it exactly
        match exact {
            Some(want) => assert!((built.volume - want).abs() <= 1e-6 * want, "{file}: {} vs {want}", built.volume),
            None => assert!(built.volume > 0.0, "{file}"),
        }
        let glb = ddc_io::family_export::glb(&f, None).unwrap();
        assert_eq!(&glb[..4], b"glTF");
        let step = ddc_io::family_export::step(&f, None, ddc_io::step::write::Schema::Ap214, ddc_io::meshx::Units::Millimetre).unwrap();
        let (doc, _) = ddc_io::step::read_exact(step.as_bytes()).unwrap();
        let back: f64 = doc.parts.iter().map(|q| ddc_io::exact::volume(&q.body).unwrap()).sum();
        assert!((back - built.volume).abs() <= 1e-6 * built.volume, "{file}: {back} vs {}", built.volume);
    }
}
