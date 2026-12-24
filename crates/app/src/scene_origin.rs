// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The 3D scene is f32 and holds positions relative to one origin per model. World coordinates
//! stay f64: the origin is subtracted before the cast and added back after it.

use crate::editor::Editor;
use ddc_render::glam::Vec3;

/// Largest |x| or |y| of the model centre that keeps the world frame, metres.
const NEAR: f64 = 8_000.0;
/// An origin away from zero is kept while the centre stays this close to it, metres.
const MOVE: f64 = 10_000.0;
/// A new origin is a whole multiple of this, metres.
const GRID: f64 = 1_000.0;

/// World point of the scene's zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneOrigin {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl SceneOrigin {
    pub fn to_scene(self, p: [f64; 3]) -> Vec3 {
        Vec3::new((p[0] - self.x) as f32, (p[1] - self.y) as f32, (p[2] - self.z) as f32)
    }

    /// A plan point of the world in the scene, `z` already a scene height.
    pub fn at(self, x: f64, y: f64, z: f32) -> Vec3 {
        Vec3::new((x - self.x) as f32, (y - self.y) as f32, z)
    }

    /// Level height only, plan origin at zero: for callers whose plan coordinates are the model's.
    pub fn level(z: f64) -> SceneOrigin {
        SceneOrigin { x: 0.0, y: 0.0, z }
    }

    pub fn to_world(self, p: Vec3) -> [f64; 3] {
        [f64::from(p.x) + self.x, f64::from(p.y) + self.y, f64::from(p.z) + self.z]
    }

    /// The origin for a model whose plan centre is `centre`, with `self` in use now. It moves
    /// seldom, because every move rebuilds the whole scene.
    pub fn follow(self, centre: [f64; 2]) -> SceneOrigin {
        let [cx, cy] = centre;
        if !(cx.is_finite() && cy.is_finite()) {
            return self;
        }
        let far = cx.abs().max(cy.abs());
        let keeps = if self.x == 0.0 && self.y == 0.0 {
            far <= NEAR
        } else {
            (cx - self.x).abs().max((cy - self.y).abs()) <= MOVE
        };
        if keeps {
            return self;
        }
        // + 0.0 turns -0.0 into 0.0, so equal origins have equal keys
        let snap = |c: f64| if far <= NEAR { 0.0 } else { (c / GRID).round() * GRID + 0.0 };
        SceneOrigin { x: snap(cx), y: snap(cy), z: self.z }
    }

    /// Where `new` lies from `self`, in the scene: what scene positions kept across the change lose.
    pub fn moved(self, new: SceneOrigin) -> Vec3 {
        Vec3::new((new.x - self.x) as f32, (new.y - self.y) as f32, (new.z - self.z) as f32)
    }

    /// A plan point in the scene's x, y, still f64.
    pub fn plan(&self, p: (f64, f64)) -> (f64, f64) {
        (p.0 - self.x, p.1 - self.y)
    }

    /// The part of a cache key: scene data built for another origin must not be reused.
    pub fn key(self) -> [u64; 3] {
        [self.x.to_bits(), self.y.to_bits(), self.z.to_bits()]
    }
}

impl Editor {
    /// Origin of this model's 3D scene: in height, the current level.
    pub fn scene_origin(&self) -> SceneOrigin {
        SceneOrigin { z: self.elevation, ..self.plan_origin }
    }

    /// Origin the 3D scene on screen was built at (its level may still be on the way).
    pub fn shown_origin(&self) -> SceneOrigin {
        SceneOrigin { z: self.scene_elevation(), ..self.plan_origin }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> SceneOrigin {
        SceneOrigin { x, y, z: 0.0 }
    }

    #[test]
    fn a_far_model_has_the_same_scene_positions_as_a_near_one() {
        let corners = [[0.0, 0.0, 0.0], [12.345, -0.015, 3.2], [-40.001, 25.0005, -1.5]];
        for d in [500_000.0, 5_000_000.0] {
            let o = at(d, -d).follow([d, -d]);
            for p in corners {
                let far = o.to_scene([p[0] + d, p[1] - d, p[2]]);
                let near = SceneOrigin::default().to_scene(p);
                assert!((far - near).length() < 1e-5, "{d}: {far} {near}");
                let back = o.to_world(far);
                assert!((back[0] - d - p[0]).abs() < 1e-5 && (back[1] + d - p[1]).abs() < 1e-5, "{back:?}");
            }
        }
    }

    #[test]
    fn the_origin_stays_at_zero_near_it_and_moves_seldom() {
        let zero = SceneOrigin::default();
        assert_eq!(zero.follow([7_999.0, -8_000.0]), zero);
        assert_eq!(zero.follow([f64::NAN, 1e9]), zero);
        let far = zero.follow([500_400.0, -300.0]);
        assert_eq!(far, at(500_000.0, 0.0));
        assert_eq!(far.key(), at(500_000.0, 0.0).key());
        assert_eq!(far.follow([509_000.0, 9_000.0]), far);
        assert_eq!(far.follow([510_600.0, 0.0]), at(511_000.0, 0.0));
        assert_eq!(far.follow([20.0, 20.0]), zero);
    }

    #[test]
    fn the_height_of_the_origin_is_the_current_level() {
        let mut ed = Editor::seeded(ddc_model::Model::open(":memory:").unwrap()).unwrap();
        ed.elevation = 6.0;
        assert_eq!(ed.scene_origin(), SceneOrigin { x: 0.0, y: 0.0, z: 6.0 });
        assert_eq!(ed.scene_origin().to_scene([1.0, 2.0, 9.0]), Vec3::new(1.0, 2.0, 3.0));
    }
}
