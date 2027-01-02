// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Per-element anchors of the image texture projection. A textured element that has an anchor
//! projects its texture in a frame of its own (origin and rotation about the vertical axis), so
//! moving or turning it carries the pattern along. Elements without one keep the world-fixed
//! projection, which makes neighbours line up. Read by the realistic pipeline only.

use std::sync::{Arc, Mutex};

/// Elements per texel row (two texels each).
pub const PER_ROW: u32 = 1024;
/// Texel row width.
pub const ROW_TEXELS: u32 = PER_ROW * 2;
/// First element number that can carry an anchor: the architecture block of the scene
/// (`scene_ids::ARCH_BASE` in the app, which has a test for the match).
pub const ELEM_BASE: u32 = 0x4800_0000;
/// Elements from `ELEM_BASE` on that can carry an anchor.
pub const MAX_ELEM: u32 = 1 << 16;
/// First number of the walls of storeys that are not active (`scene_ids::AWAY_BASE` in the app),
/// `MAX_ELEM` of them; their rows stand below those of `ELEM_BASE`.
pub const AWAY_BASE: u32 = 0x6800_0000;

/// Anchors of one scene: scene element number (from `ELEM_BASE`), origin in world metres, angle in
/// radians.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnchorSet {
    pub items: Vec<(u32, [f32; 3], f32)>,
    /// Walls whose cross faces (reveals, free ends, tops) are drawn finished: element, the line
    /// between the two sides across the wall in its frame, face tags of the right and left side.
    pub finishes: Vec<(u32, f32, [u32; 2])>,
    /// Arc walls among them: element, centre and radius of the axis, below zero for a clockwise arc.
    pub arcs: Vec<(u32, [f32; 2], f32)>,
    /// Openings of these walls whose sides part elsewhere than in the middle of the wall.
    pub openings: Vec<Parting>,
}

/// How the reveal of one opening is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parting {
    /// The wall.
    pub element: u32,
    /// Its middle on the wall axis, in the plan and in height.
    pub at: [f32; 3],
    /// Half its width and height.
    pub half: [f32; 2],
    /// The line between the two sides, as in `finishes`: where the frame stands.
    pub line: f32,
    /// Right and left side: the layers of the wall return there and are drawn as they are.
    pub built: [bool; 2],
}

/// Face tag as a float the texture holds exactly: plain tags with their layer above zero, colour
/// tags below, 0 when there is none (or the tag is of another kind).
fn tag_code(tag: u32) -> f32 {
    match tag & 0xF000_0000 {
        0 => (tag & 0x00FF_FFFF) as f32 + 1.0,
        crate::scene::TAG_RGB => -((tag & 0x00FF_FFFF) as f32) - 1.0,
        _ => 0.0,
    }
}

impl AnchorSet {
    /// The openings of the finished walls, two texels each, by wall: (wall, x, y, half width),
    /// (line less that of the wall, z, half height, sides drawn as built: 1 right, 2 left).
    pub fn opening_texels(&self) -> Vec<[f32; 8]> {
        let mids: std::collections::HashMap<u32, f32> = self.finishes.iter().map(|f| (f.0, f.1)).collect();
        let mut out: Vec<[f32; 8]> = self
            .openings
            .iter()
            .filter_map(|o| {
                let wall = slot(o.element, ELEM_BASE).or_else(|| Some(slot(o.element, AWAY_BASE)? + MAX_ELEM))?;
                let built = f32::from(u8::from(o.built[0]) + 2 * u8::from(o.built[1]));
                let t = [wall as f32, o.at[0], o.at[1], o.half[0], o.line - mids.get(&o.element)?, o.at[2], o.half[1], built];
                t.iter().all(|v| v.is_finite()).then_some(t)
            })
            .collect();
        out.sort_by(|a, b| a[0].total_cmp(&b[0]));
        out
    }

    fn rows_from(&self, base: u32) -> u32 {
        self.items.iter().filter_map(|i| slot(i.0, base)).max().map_or(0, |m| m / PER_ROW + 1)
    }

    /// Texel rows of the elements from `ELEM_BASE` on (at least one): the row where those from
    /// `AWAY_BASE` on begin.
    pub fn own_rows(&self) -> u32 {
        self.rows_from(ELEM_BASE).max(1)
    }

    /// Texel rows needed for all elements (at least one).
    pub fn rows(&self) -> u32 {
        self.own_rows() + self.rows_from(AWAY_BASE)
    }

    /// RGBA32F texels, `ROW_TEXELS` per row: element `e` is at row `e / PER_ROW`, texels
    /// `(e % PER_ROW) * 2` (origin, 1) and the next (cos, sin, 0, 0). Zero means no anchor. With a
    /// finish the 1 is 100 + its dividing line and the zeros are the tags of the two sides.
    pub fn texels(&self) -> Vec<f32> {
        let mut out = vec![0.0f32; (self.rows() * ROW_TEXELS * 4) as usize];
        let away = self.own_rows();
        for &(e, o, a) in &self.items {
            let Some(t) = first_float(e, away) else { continue };
            if !a.is_finite() || o.iter().any(|v| !v.is_finite()) {
                continue;
            }
            let (s, c) = a.sin_cos();
            out[t..t + 4].copy_from_slice(&[o[0], o[1], o[2], 1.0]);
            out[t + 4..t + 8].copy_from_slice(&[c, s, 0.0, 0.0]);
        }
        for &(e, mid, tags) in &self.finishes {
            let Some(t) = first_float(e, away) else { continue };
            // only with a frame: the sides are told apart in it
            if mid.abs() < 50.0 && out.get(t + 3).is_some_and(|w| *w > 0.5) {
                out[t + 3] = 100.0 + mid;
                out[t + 6] = tag_code(tags[0]);
                out[t + 7] = tag_code(tags[1]);
            }
        }
        for &(e, c, r) in &self.arcs {
            let Some(t) = first_float(e, away) else { continue };
            // the left side of a counter-clockwise arc is the inner one
            let part = |w: f32| r - (w - 100.0);
            if let Some(w) = out.get(t + 3).copied().filter(|w| *w > 50.0 && part(*w) * r > 0.0) {
                out[t..t + 4].copy_from_slice(&[c[0], c[1], part(w), 300.0]);
            }
        }
        out
    }
}

/// The first float of an element's two texels; `away`: the row where `AWAY_BASE` begins.
fn first_float(elem: u32, away: u32) -> Option<usize> {
    let (row, e) = match slot(elem, ELEM_BASE) {
        Some(e) => (0, e),
        None => (away, slot(elem, AWAY_BASE)?),
    };
    Some((((row + e / PER_ROW) * ROW_TEXELS + (e % PER_ROW) * 2) * 4) as usize)
}

/// Number of a scene element among those from `base` on that can carry an anchor.
fn slot(elem: u32, base: u32) -> Option<u32> {
    elem.checked_sub(base).filter(|&s| s < MAX_ELEM)
}

struct Slot {
    rev: u64,
    set: Arc<AnchorSet>,
}

static SLOT: Mutex<Option<Slot>> = Mutex::new(None);

/// Replaces the anchors every renderer uses. The same set again changes nothing, so a scene
/// rebuilt without moving anything does not upload again.
pub fn publish(mut set: AnchorSet) {
    set.items.sort_by_key(|i| i.0);
    if let Ok(mut g) = SLOT.lock() {
        match g.as_ref() {
            Some(s) if *s.set == set => {}
            Some(s) => {
                let rev = s.rev + 1;
                *g = Some(Slot {
                    rev,
                    set: Arc::new(set),
                });
            }
            None => {
                *g = Some(Slot {
                    rev: 1,
                    set: Arc::new(set),
                });
            }
        }
    }
}

/// The published anchors when they are newer than revision `seen`.
pub fn current(seen: u64) -> Option<(u64, Arc<AnchorSet>)> {
    let g = SLOT.lock().ok()?;
    let s = g.as_ref().filter(|s| s.rev != seen)?;
    Some((s.rev, s.set.clone()))
}

/// The published set is one for the process: tests that publish take turns.
#[cfg(test)]
pub(crate) static TURN: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texels_place_origin_and_rotation_by_element() {
        let set = AnchorSet {
            items: vec![
                (ELEM_BASE, [1.0, 2.0, 3.0], 0.0),
                (ELEM_BASE + 1025, [4.0, 5.0, 6.0], std::f32::consts::FRAC_PI_2),
            ],
            ..Default::default()
        };
        assert_eq!(set.rows(), 2);
        let t = set.texels();
        assert_eq!(t.len(), (2 * ROW_TEXELS * 4) as usize);
        assert_eq!(&t[0..4], &[1.0, 2.0, 3.0, 1.0]);
        assert_eq!(&t[4..8], &[1.0, 0.0, 0.0, 0.0]);
        // element 1025: row 1, element 1 of the row, texel 2
        let at = ((ROW_TEXELS + 2) * 4) as usize;
        assert_eq!(&t[at..at + 4], &[4.0, 5.0, 6.0, 1.0]);
        assert!(t[at + 4].abs() < 1e-6 && (t[at + 5] - 1.0).abs() < 1e-6);
        // an element without an anchor reads zero
        assert_eq!(&t[8..12], &[0.0; 4]);
    }

    #[test]
    fn bad_values_and_huge_numbers_are_left_out() {
        let set = AnchorSet {
            items: vec![
                (ELEM_BASE + MAX_ELEM, [0.0; 3], 0.0),
                (ELEM_BASE - 1, [0.0; 3], 0.0),
                (ELEM_BASE + 3, [f32::NAN, 0.0, 0.0], 0.0),
                (ELEM_BASE + 4, [0.0; 3], f32::INFINITY),
            ],
            ..Default::default()
        };
        assert_eq!(set.rows(), 1);
        assert!(set.texels().iter().all(|&v| v == 0.0));
        assert_eq!(AnchorSet::default().rows(), 1);
    }

    #[test]
    fn a_finish_keeps_both_tags_and_needs_a_frame() {
        let rgb = crate::scene::tag_rgb([0xE6, 0xE0, 0xD4], false);
        let set = AnchorSet {
            items: vec![(ELEM_BASE, [1.0, 2.0, 0.0], 0.0)],
            finishes: vec![(ELEM_BASE, -0.05, [rgb, 0x0007_0003]), (ELEM_BASE + 1, 0.0, [rgb, rgb])],
            ..Default::default()
        };
        let t = set.texels();
        assert!((t[3] - 99.95).abs() < 1e-4);
        assert_eq!(t[6], -(0xE6_E0_D4 as f32) - 1.0);
        assert_eq!(t[7], 0x0007_0003 as f32 + 1.0);
        assert_eq!(&t[8..16], &[0.0; 8], "no frame, no finish");
    }

    #[test]
    fn walls_of_other_storeys_stand_in_rows_of_their_own() {
        let set = AnchorSet {
            items: vec![
                (ELEM_BASE + 1025, [1.0, 2.0, 0.0], 0.0),
                (AWAY_BASE + 3, [4.0, 5.0, 0.0], 0.0),
                (AWAY_BASE + MAX_ELEM, [9.0; 3], 0.0),
            ],
            finishes: vec![(AWAY_BASE + 3, 0.0, [7, 8])],
            ..Default::default()
        };
        // two rows of the active storey, then one; wall 3 takes texels 6 and 7 of it
        assert_eq!((set.own_rows(), set.rows()), (2, 3));
        let t = set.texels();
        assert_eq!(t.len(), 3 * 2048 * 4);
        let at = (2 * 2048 + 6) * 4;
        assert_eq!(&t[at..at + 8], &[4.0, 5.0, 0.0, 100.0, 1.0, 0.0, 8.0, 9.0]);
        assert_eq!(&t[24..32], &[0.0; 8], "element 3 of the active storey has none");
    }

    #[test]
    fn an_arc_is_parted_by_a_radius() {
        let set = |r: f32| AnchorSet {
            items: vec![(ELEM_BASE, [1.0, 2.0, 0.0], 0.0)],
            finishes: vec![(ELEM_BASE, 0.25, [1, 2])],
            arcs: vec![(ELEM_BASE, [7.0, 8.0], r), (ELEM_BASE + 1, [7.0, 8.0], r)],
            ..Default::default()
        };
        // left of the axis is towards the centre of a counter-clockwise arc, away from it otherwise
        let t = set(4.0).texels();
        assert_eq!((&t[0..4], &t[6..8]), (&[7.0, 8.0, 3.75, 300.0][..], &[2.0, 3.0][..]));
        assert_eq!(&t[8..16], &[0.0; 8], "no finish, no arc");
        assert_eq!(&set(-4.0).texels()[0..4], &[7.0, 8.0, -4.25, 300.0]);
    }

    #[test]
    fn openings_stand_by_wall_with_the_line_of_their_frame() {
        let o = |element, line, built| Parting { element, at: [2.0, 0.5, 1.6], half: [0.9, 0.7], line, built };
        let set = AnchorSet {
            finishes: vec![(ELEM_BASE + 5, 0.25, [1, 2]), (AWAY_BASE + 5, 0.0, [1, 2])],
            openings: vec![o(AWAY_BASE + 5, -0.125, [true, false]), o(ELEM_BASE + 5, 0.0, [false, true]), o(ELEM_BASE + 6, 0.0, [false; 2])],
            ..Default::default()
        };
        // 0 - 0.25; wall 6 has no finish; walls of other storeys count on from 65536
        let want = [[5.0, 2.0, 0.5, 0.9, -0.25, 1.6, 0.7, 2.0], [65541.0, 2.0, 0.5, 0.9, -0.125, 1.6, 0.7, 1.0]];
        assert_eq!(set.opening_texels(), want);
    }

    #[test]
    fn same_set_keeps_the_revision() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let a = AnchorSet {
            items: vec![(ELEM_BASE + 7, [1.0, 0.0, 0.0], 0.5)],
            ..Default::default()
        };
        publish(a.clone());
        let (rev, got) = current(0).expect("published");
        assert_eq!(*got, a);
        publish(a);
        assert!(current(rev).is_none());
        publish(AnchorSet::default());
        assert!(current(rev).is_some());
    }
}
