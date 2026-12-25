// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawn wall bodies under a roof against the quantities: the infill of a node, core and finish.

use super::*;
use ddc_model::{RoofKind, RoofSpec};

/// Storey with a two-layer wall type under a hipped roof whose lining hangs below its structure.
fn under_roof(offset: f64, walls: impl Fn(&mut Editor, i64)) -> (Editor, i64) {
    let mut e = Editor::new_in_memory().unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wt = e.model.add_wall_type("Two layers", &[layer("Brick", 0.2), layer("Plaster", 0.02)]).unwrap();
    let slab_type = e.model.add_slab_type("Lined roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15), layer("Board", 0.06)]).unwrap();
    walls(&mut e, wt);
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
    let r = e.model.add_roof(&RoofSpec { level: e.level, slab_type, offset, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    e.reload().unwrap();
    (e, r)
}

fn spec(e: &Editor, wall_type: i64, a: (f64, f64), b: (f64, f64)) -> WallSpec {
    WallSpec { a, b, level: e.level, base_offset: 0.0, height: 6.0, wall_type, offset0: None }
}

fn volume(m: &SceneMesh) -> f64 {
    let p = |i: u32| m.positions[i as usize].map(f64::from);
    m.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(p);
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
        })
        .sum()
}

#[test]
fn the_infill_of_a_wall_node_ends_under_the_roof() {
    let (e, r) = under_roof(1.0, |e, t| {
        let node = (5.0, 3.0);
        let specs = [(9.0, 3.0), (2.0, 6.0), (2.0, 1.5)].map(|b| spec(e, t, node, b));
        e.model.add_walls(&specs).unwrap();
    });
    let (scene, issues) = e.scene_report();
    assert!(issues.is_empty(), "{issues:?}");
    let infill: Vec<&SceneMesh> = scene.meshes.iter().map(|m| &**m).filter(|m| m.element == crate::scene_ids::EDITOR_MISC && m.tag == 3).collect();
    assert!(!infill.is_empty(), "three walls leave a gap at their node");
    let roof = e.model.roof_geometry(r).unwrap();
    for p in infill.iter().flat_map(|m| &m.positions) {
        let z = roof.underside_at(v2(p[0] as f64, p[1] as f64), 0.0).unwrap();
        assert!((p[2] as f64) < z, "infill at {p:?} stands above the roof at {z}");
    }
    let drawn: f64 = scene.meshes.iter().map(|m| &**m).filter(|m| m.element < 3).chain(infill).map(volume).sum();
    let counted: f64 = e.model.sql().query_row("SELECT SUM(volume) FROM wall_qty", [], |x| x.get(0)).unwrap();
    assert!((drawn - counted).abs() < 1e-3, "{drawn} m3 drawn, {counted} m3 in the quantities");
}

#[test]
fn the_core_of_an_arc_wall_is_drawn_up_to_the_roof_structure() {
    for bulge in [0.2, -0.2] {
        let (e, _) = under_roof(2.5, |e, t| {
            let s = spec(e, t, (2.0, 2.0), (8.0, 3.0));
            e.model.add_arc_wall(&s, bulge).unwrap();
        });
        let w = e.walls[0].id;
        let top = |t: Option<Vec<(f64, f64)>>| t.expect("under the roof").iter().fold(f64::MIN, |z, p| z.max(p.1));
        let want = [top(e.model.wall_top_core(w).unwrap()), top(e.model.wall_top_profile(w).unwrap())];
        assert!(want[0] > want[1] + 0.05, "{want:?}");
        let (scene, issues) = e.scene_report();
        assert!(issues.is_empty(), "{issues:?}");
        let got: Vec<f64> = scene
            .meshes
            .iter()
            .filter(|m| m.element == 0)
            .map(|m| m.positions.iter().fold(f64::MIN, |z, p| z.max(p[2] as f64)))
            .collect();
        assert_eq!(got.len(), 2, "a mesh for each layer");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-3, "bulge {bulge}: drawn up to {got:?}, the tops are {want:?}");
        }
    }
}

/// The infill between two tall walls does not stop at the top of a low one drawn before them.
#[test]
fn the_infill_of_a_node_reaches_the_top_of_its_tallest_wall() {
    let mut e = Editor::new_in_memory().unwrap();
    let t = e.model.add_wall_type("Plain", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let specs = [((9.0, 3.0), 1.1), ((2.0, 6.0), 3.0), ((2.0, 1.5), 3.0)].map(|(b, height)| WallSpec { height, ..spec(&e, t, (5.0, 3.0), b) });
    e.model.add_walls(&specs).unwrap();
    e.reload().unwrap();
    let (scene, issues) = e.scene_report();
    assert!(issues.is_empty(), "{issues:?}");
    let infill: Vec<&SceneMesh> = scene.meshes.iter().map(|m| &**m).filter(|m| m.element == crate::scene_ids::EDITOR_MISC && m.tag == 3).collect();
    let top = infill.iter().flat_map(|m| &m.positions).fold(f64::MIN, |z, p| z.max(p[2] as f64));
    assert!((top - 3.0).abs() < 1e-6, "the infill ends at {top}");
    let drawn: f64 = scene.meshes.iter().map(|m| &**m).filter(|m| m.element < 3).chain(infill).map(volume).sum();
    let counted: f64 = e.model.sql().query_row("SELECT SUM(volume) FROM wall_qty", [], |x| x.get(0)).unwrap();
    assert!((drawn - counted).abs() < 1e-3, "{drawn} m3 drawn, {counted} m3 in the quantities");
}
