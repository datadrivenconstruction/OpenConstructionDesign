// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A model in map coordinates must look, pick and measure like the same model at the origin.
//! Everything is compared relative to the scene's own lower corner, so a scene origin is allowed.

use crate::editor::Editor;
use ddc_model::{ColumnSpec, LayerSpec, WallSpec};
use ddc_render::glam::Vec3;
use ddc_render::{Ray, Scene};

const FAR: f64 = 5_000_000.0;
/// 0.1 mm.
const TOL: f32 = 1e-4;

fn scene_at(off: f64) -> Scene {
    let mut ed = Editor::new_in_memory().unwrap();
    let layer = [LayerSpec {
        material: "c".into(),
        thickness: 0.2,
    }];
    let wt = ed.model.add_wall_type("W far", &layer).unwrap();
    let mt = ed.model.add_catalog_member_type("R 400x400").unwrap();
    ed.reload().unwrap();
    let level = ed.level;
    ed.model
        .add_wall(&WallSpec {
            a: (off + 0.013, off + 0.027),
            b: (off + 5.013, off + 0.027),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        })
        .unwrap();
    ed.model
        .add_column(&ColumnSpec {
            level,
            top_level: None,
            member_type: mt,
            structural: true,
            at: (off + 2.137, off + 3.291),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    ed.reload().unwrap();
    crate::mep3d::scene(&mut ed)
}

fn vertices(s: &Scene) -> Vec<Vec3> {
    let low = s.bounds.expect("the model is in the scene").min;
    s.meshes
        .iter()
        .flat_map(|m| m.positions.iter().map(move |p| Vec3::from(*p) - low))
        .collect()
}

#[test]
fn far_model_has_the_same_relative_vertices() {
    let (near, far) = (vertices(&scene_at(0.0)), vertices(&scene_at(FAR)));
    assert_eq!(near.len(), far.len());
    let worst = near
        .iter()
        .zip(&far)
        .map(|(a, b)| (*a - *b).abs().max_element())
        .fold(0.0, f32::max);
    assert!(worst <= TOL, "a vertex moved by {worst} m");
}

#[test]
fn far_model_measures_the_same_lengths() {
    let size = |s: Scene| {
        s.bounds
            .map(|b| b.max - b.min)
            .expect("the model is in the scene")
    };
    let (near, far) = (size(scene_at(0.0)), size(scene_at(FAR)));
    let worst = (near - far).abs().max_element();
    assert!(worst <= TOL, "extent {near} became {far}");
}

#[test]
fn far_model_is_picked_at_the_same_point() {
    // straight down onto the wall's top, from a point given relative to the lower corner
    let hit = |s: Scene| {
        let low = s.bounds.expect("the model is in the scene").min;
        let origin = low + Vec3::new(1.0, 0.1, 10.0);
        s.pick(&Ray {
            origin,
            dir: Vec3::NEG_Z,
        })
        .map(|h| h.point - low)
    };
    let (near, far) = (hit(scene_at(0.0)), hit(scene_at(FAR)));
    let near = near.expect("the ray meets the wall");
    let far = far.expect("the ray meets the far wall");
    assert!(
        (near - far).abs().max_element() <= TOL,
        "picked {near}, far {far}"
    );
}
