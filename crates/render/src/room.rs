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
const BOUNCE: f32 = 0.42;
/// Exposure indoors over the exposure outdoors.
const GAIN: f32 = 2.5;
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

/// Seconds in which the eye covers about two thirds of the way to the light of a new place.
const ADAPT: f32 = 0.25;
/// Metres of one step that count as a cut to another view, not as a walk.
const CUT: f32 = 4.0;

/// An eye that adapts: a step through a door fades between daylight and room light.
#[derive(Clone, Debug, Default)]
pub struct Adapt {
    eye: Option<Vec3>,
    /// The room last seen, kept while its light fades.
    room: Option<Room>,
    inside: bool,
    share: f32,
}

impl Adapt {
    /// The eye the last answer belongs to.
    pub fn eye(&self) -> Option<Vec3> {
        self.eye
    }

    /// The eye stands at `eye`, in `room` or outdoors.
    pub fn stand(&mut self, eye: Vec3, room: Option<Room>) {
        let cut = self.eye.is_none_or(|e| e.distance(eye) > CUT);
        self.eye = Some(eye);
        self.inside = room.is_some();
        if self.inside {
            self.room = room;
        }
        if cut {
            self.share = f32::from(u8::from(self.inside));
        }
    }

    /// Moves on by `dt` seconds; true while the light still changes.
    pub fn step(&mut self, dt: f32) -> bool {
        let goal = f32::from(u8::from(self.inside));
        self.share += (goal - self.share) * (1.0 - (-dt.max(0.0) / ADAPT).exp());
        if (goal - self.share).abs() < 0.01 {
            self.share = goal;
        }
        self.share != goal
    }
}

impl FrameUniforms {
    /// Light of the room around the camera; `None` (outdoors) keeps the open sky.
    pub fn with_room(self, r: Option<&Room>) -> Self {
        self.with_room_share(r, 1.0)
    }

    /// Light of the place an adapting eye sees.
    pub fn with_adapted(self, a: &Adapt) -> Self {
        self.with_room_share(a.room.as_ref().filter(|_| a.share > 0.0), a.share)
    }

    fn with_room_share(mut self, r: Option<&Room>, share: f32) -> Self {
        self.room = [[0.0; 4]; ROWS];
        if let Some(r) = r {
            self.room[0] = [r.panes.len() as f32, BOUNCE, GAIN, share];
            for (k, p) in r.panes.iter().take(MAX_PANES).enumerate() {
                self.room[1 + 2 * k] = p.centre.extend(p.area).into();
                self.room[2 + 2 * k] = p.normal.extend(0.0).into();
            }
        }
        self
    }

    /// Exposure factor of the place the camera stands in.
    pub(crate) fn room_gain(&self) -> f32 {
        if self.room[0][3] > 0.0 { self.room[0][2].powf(self.room[0][3]) } else { 1.0 }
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

    #[test]
    fn a_step_through_a_door_fades_the_light() {
        let s = room_scene();
        let (out, inn) = (Vec3::new(2.0, -0.5, 1.6), Vec3::new(2.0, 0.5, 1.6));
        let room = around(&s, &panes(&s), inn);
        assert!(room.is_some());
        let u = FrameUniforms::new(&crate::camera::OrbitCamera::default(), 1.0, None);
        let full = u.with_room(room.as_ref()).room_gain();
        let mut a = Adapt::default();
        a.stand(out, None);
        assert!(!a.step(0.016), "the first place needs no fade");
        // in and out again at 60 frames a second: no frame may jump
        for (eye, r, goal) in [(inn, room.clone(), full), (out, None, 1.0)] {
            let mut last = u.with_adapted(&a).room_gain();
            a.stand(eye, r);
            let mut frames = 0;
            loop {
                let on = a.step(1.0 / 60.0);
                let g = u.with_adapted(&a).room_gain();
                assert!((g / last).max(last / g) < 1.08, "{last} to {g}");
                assert_eq!(g > last, goal > 1.5, "one way only: {last} to {g}");
                last = g;
                frames += 1;
                if !on { break; }
            }
            assert!((30..120).contains(&frames), "{frames} frames");
            assert!((last - goal).abs() < 1e-4, "{last} {goal}");
        }
        // another view is a cut
        a.stand(Vec3::new(2.0, -60.0, 1.6), None);
        a.stand(inn, room);
        assert!(!a.step(0.0));
        assert_eq!(u.with_adapted(&a).room_gain(), full);
    }
}
