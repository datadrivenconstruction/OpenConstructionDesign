// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Daylight of the room the camera stands in: the panes of glass around it light its surfaces in
//! the realistic style, and the exposure opens as an eye does indoors.

use glam::Vec3;

use crate::camera::Ray;
use crate::renderer::FrameUniforms;
use crate::scene::{mesh_box, Scene, SceneMesh, TAG_GLASS};

/// Panes the shader adds up (`room` in common.wgsl holds two rows each).
pub const MAX_PANES: usize = 6;
/// Rows of `FrameUniforms::room`.
pub const ROWS: usize = 1 + 2 * MAX_PANES;

/// A pane of glass as a flat light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pane {
    pub centre: Vec3,
    pub normal: Vec3,
    /// Square metres of one side.
    pub area: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    /// The panes that light the room most, the strongest first.
    pub panes: Vec<Pane>,
}

/// Share of the open sky's light that reaches every indoor surface by bounces.
const BOUNCE: f32 = 0.34;
/// Exposure indoors over the exposure outdoors.
const GAIN: f32 = 2.2;
/// Glass farther than this does not light the room.
const REACH: f32 = 25.0;

fn pane_of(m: &SceneMesh, at: &dyn Fn(Vec3) -> Vec3) -> Option<Pane> {
    let face = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| at(Vec3::from(m.positions[i as usize])));
        (b - a).cross(c - a) * 0.5
    };
    let big = m.triangles.iter().map(face).max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
    let normal = big.try_normalize()?;
    // the two sides of a solid pane count once
    let (mut front, mut back) = (0.0_f32, 0.0_f32);
    for t in &m.triangles {
        let d = face(t).dot(normal);
        if d > 0.0 { front += d } else { back -= d }
    }
    let b = mesh_box(m);
    let area = front.max(back);
    (area > 0.05).then(|| Pane { centre: at((b.min + b.max) * 0.5), normal, area })
}

/// Upright panes of glass of a scene.
pub fn panes(s: &Scene) -> Vec<Pane> {
    let glass = |t: u32| crate::style::base_tag(t) == TAG_GLASS;
    let own = s.meshes.iter().filter(|m| glass(m.tag)).filter_map(|m| pane_of(m, &|p| p));
    let placed = s
        .instanced
        .iter()
        .filter(|g| glass(g.proto.tag))
        .flat_map(|g| g.inst.iter().filter_map(|i| pane_of(&g.proto, &|p| i.m.transform_point3(p))));
    own.chain(placed).collect()
}

/// The room around `eye`, `None` outdoors: a ceiling above and walls (or glass) on most sides.
pub fn around(s: &Scene, all: &[Pane], eye: Vec3) -> Option<Room> {
    let near = |dir: Vec3, reach: f32| s.pick(&Ray { origin: eye, dir }).is_some_and(|h| h.t < reach);
    if !s.bounds.is_some_and(|b| eye.cmpge(b.min).all() && eye.cmple(b.max).all()) || !near(Vec3::Z, 12.0) {
        return None;
    }
    let walls = (0..8).filter(|k| {
        let a = *k as f32 * std::f32::consts::FRAC_PI_4 + 0.2;
        near(Vec3::new(a.cos(), a.sin(), 0.0), 40.0)
    });
    if walls.count() < 6 {
        return None;
    }
    let weight = |p: &Pane| p.area / (1.0 + p.centre.distance_squared(eye));
    let mut panes: Vec<Pane> = all.iter().copied().filter(|p| p.centre.distance(eye) < REACH).collect();
    panes.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
    panes.truncate(MAX_PANES);
    for p in &mut panes {
        // lights the side the eye is on
        if (eye - p.centre).dot(p.normal) < 0.0 {
            p.normal = -p.normal;
        }
    }
    Some(Room { panes })
}

impl FrameUniforms {
    /// Light of the room around the camera; `None` (outdoors) keeps the open sky.
    pub fn with_room(mut self, r: Option<&Room>) -> Self {
        self.room = [[0.0; 4]; ROWS];
        if let Some(r) = r {
            self.room[0] = [r.panes.len() as f32, BOUNCE, GAIN, 1.0];
            for (k, p) in r.panes.iter().take(MAX_PANES).enumerate() {
                self.room[1 + 2 * k] = p.centre.extend(p.area).into();
                self.room[2 + 2 * k] = p.normal.extend(0.0).into();
            }
        }
        self
    }

    /// Exposure factor of the place the camera stands in.
    pub(crate) fn room_gain(&self) -> f32 {
        if self.room[0][3] > 0.5 { self.room[0][2] } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(element: u32, tag: u32, p: [[f32; 3]; 4]) -> SceneMesh {
        SceneMesh { element, tag, positions: p.to_vec(), triangles: vec![[0, 1, 2], [0, 2, 3]] }
    }

    /// A closed 4 x 4 x 3 m room with a 2 x 1 m pane in its south wall.
    fn room_scene() -> Scene {
        Scene::new(vec![
            wall(1, 11, [[0., 0., 0.], [4., 0., 0.], [4., 4., 0.], [0., 4., 0.]]),
            wall(2, 11, [[0., 0., 3.], [4., 0., 3.], [4., 4., 3.], [0., 4., 3.]]),
            wall(3, 0, [[0., 0., 0.], [4., 0., 0.], [4., 0., 3.], [0., 0., 3.]]),
            wall(4, 0, [[0., 4., 0.], [4., 4., 0.], [4., 4., 3.], [0., 4., 3.]]),
            wall(5, 0, [[0., 0., 0.], [0., 4., 0.], [0., 4., 3.], [0., 0., 3.]]),
            wall(6, 0, [[4., 0., 0.], [4., 4., 0.], [4., 4., 3.], [4., 0., 3.]]),
            wall(7, TAG_GLASS, [[1., 0.1, 1.], [3., 0.1, 1.], [3., 0.1, 2.], [1., 0.1, 2.]]),
        ])
    }

    #[test]
    fn a_room_is_found_inside_and_its_pane_faces_the_eye() {
        let s = room_scene();
        let p = panes(&s);
        assert_eq!(p.len(), 1);
        assert!((p[0].area - 2.0).abs() < 1e-4, "{p:?}");
        let r = around(&s, &p, Vec3::new(2.0, 2.0, 1.6)).expect("indoors");
        assert!(r.panes[0].normal.y > 0.9, "{r:?}");
        assert_eq!(around(&s, &p, Vec3::new(2.0, -6.0, 1.6)), None, "outdoors");
        assert_eq!(around(&s, &p, Vec3::new(2.0, 2.0, 8.0)), None, "above the roof");
        let u = FrameUniforms::new(&crate::camera::OrbitCamera::default(), 1.0, None);
        assert_eq!(u.room_gain(), 1.0);
        assert!(u.with_room(Some(&r)).room_gain() > 1.5);
        assert_eq!(u.with_room(Some(&r)).with_room(None).room_gain(), 1.0);
    }
}
