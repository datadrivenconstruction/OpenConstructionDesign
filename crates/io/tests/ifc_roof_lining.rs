// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A roof with a lining is as large in the exported file as in the view and in the quantities.

use ddc_geom::mesh::Mesh;
use ddc_geom::v3;
use ddc_io::ifc::export_ifc;
use ddc_model::{LayerSpec, Model, RoofKind, RoofSpec, WallSpec};

/// Numbers of the innermost brackets of `text`, bracket by bracket.
fn triples(text: &str) -> Vec<[f64; 3]> {
    text.split('(')
        .filter_map(|p| p.split_once(')').map(|q| q.0))
        .filter_map(|p| {
            let n: Vec<f64> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            n.try_into().ok()
        })
        .collect()
}

/// Volumes of all triangulated bodies of the file.
fn bodies(t: &str) -> Vec<f64> {
    let line = |id: &str| t.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap();
    t.lines()
        .filter_map(|l| l.split_once("=IFCTRIANGULATEDFACESET("))
        .map(|(_, args)| {
            let points = triples(line(args.split(',').next().unwrap()));
            let triangles: Vec<[u32; 3]> = triples(args).iter().map(|t| t.map(|i| i as u32 - 1)).collect();
            let positions = points.iter().map(|p| v3(p[0], p[1], p[2])).collect();
            Mesh { positions, face_of: vec![0; triangles.len()], triangles }.volume()
        })
        .collect()
}

#[test]
fn a_lined_roof_is_as_large_in_the_file_as_in_the_quantities() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let slab_type = m.add_slab_type("Roof", &[layer("Roofing membrane", 0.01), layer("Concrete", 0.18), layer("Gypsum Board", 0.1)]).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.4), layer("Plaster", 0.02)]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
    let roof = m.add_roof(&RoofSpec { level, slab_type, offset: 2.5, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let counted = |m: &Model| m.roof_quantities(roof).unwrap().layers.iter().map(|l| l.3).sum::<f64>();
    let whole = counted(&m);
    for b in [(9.0, 4.0), (3.0, 1.0), (3.0, 7.0)] {
        m.add_wall(&WallSpec { a: (5.0, 4.0), b, level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    }
    let (now, drawn) = (counted(&m), m.roof_mesh(roof).unwrap().volume());
    assert!(now < 0.99 * whole, "the cores take a part of the lining: {now} of {whole} m3");
    assert!((drawn - now).abs() < 1e-3 * now, "{drawn} m3 drawn, {now} m3 counted");
    let file = bodies(&export_ifc(&m).unwrap());
    assert!(file.iter().any(|v| (v.abs() - now).abs() < 1e-3 * now), "{file:?} m3 in the file, {now} m3 counted");
}
