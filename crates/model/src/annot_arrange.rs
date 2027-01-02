// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Arrange labels": the tags of a level plan not placed by hand are set clear of each other,
//! of the walls and of the lines of the plan. Only on request, as one undo step.

use std::collections::BTreeMap;

use ddc_geom::{v2, V2};

use super::{bins, far_ring, host_to_place, near_cands, tag_size, Ctx, Fronts, TagCat, TagSpec, TagText, P};
use crate::{Error, Model, PlanViewSpec, ViewPrim};

/// Segments of the plan lines: the heavy ones (cut walls, door leaves) and the light ones.
fn lines(prims: &[ViewPrim]) -> (Vec<(V2, V2, f64)>, Vec<(V2, V2, f64)>) {
    let (mut heavy, mut light) = (vec![], vec![]);
    let seg = |a: P, b: P| (v2(a.0, a.1), v2(b.0, b.1), 0.0);
    for p in prims {
        match p {
            ViewPrim::Cut { ring, .. } => {
                for k in 0..ring.len() {
                    heavy.push(seg(ring[k], ring[(k + 1) % ring.len()]));
                }
            }
            ViewPrim::DoorLeaf { a, b, .. } => heavy.push(seg(*a, *b)),
            ViewPrim::WindowLine { a, b, .. }
            | ViewPrim::CurtainLine { a, b, .. }
            | ViewPrim::Edge { a, b, .. } => light.push(seg(*a, *b)),
            ViewPrim::DoorSwing {
                center,
                radius,
                a0,
                a1,
                ..
            } => {
                let at = |k: usize| {
                    let t = (a0 + (a1 - a0) * k as f64 / 8.0).to_radians();
                    (center.0 + radius * t.cos(), center.1 + radius * t.sin())
                };
                for k in 0..8 {
                    light.push(seg(at(k), at(k + 1)));
                }
            }
            _ => {}
        }
    }
    (heavy, light)
}

impl Model {
    /// Sets the tags of the level plan not placed by hand clear of each other and of the plan's
    /// lines; the same model gives the same places. The count of tags moved.
    pub fn arrange_labels(&mut self, level: i64) -> Result<usize, Error> {
        let view = self.plan_view(&PlanViewSpec {
            level,
            cut_height: 1.2,
            grids: vec![],
        })?;
        let (heavy, light) = lines(&view.prims);
        let (heavy, light) = (bins::Obstacles::new(heavy), bins::Obstacles::new(light));
        let tags = self.tags(level)?;
        let specs = {
            let mut cx = Ctx {
                db: &self.db,
                walls: BTreeMap::new(),
            };
            let mut taken = bins::Obstacles::new(vec![]);
            let around =
                |c: V2, (w, h): (f64, f64)| (c - v2(w / 2.0, h / 2.0), c + v2(w / 2.0, h / 2.0));
            for t in tags.iter().filter(|t| t.hand) {
                taken.add_box(around(v2(t.head.0, t.head.1), tag_size(t.cat, &t.text)));
            }
            // the names of rooms without a tag stay where the plan writes them
            for p in &view.prims {
                if let ViewPrim::RoomTag {
                    pos, name, number, ..
                } = p
                {
                    let text = TagText {
                        mark: number.clone(),
                        name: name.clone(),
                        ..Default::default()
                    };
                    taken.add_box(around(v2(pos.0, pos.1), tag_size(TagCat::Room, &text)));
                }
            }
            let mut specs = vec![];
            let mut buf = vec![];
            let mut fronts = Fronts::default();
            for t in tags.iter().filter(|t| !t.hand) {
                if ddc_geom::cancel::requested() {
                    return Err(Error::Cancelled);
                }
                let Some(info) = host_to_place(&mut cx, &mut fronts, t.spec.host)? else {
                    continue;
                };
                let size = tag_size(t.cat, &t.text);
                let near = near_cands(&info, size.0, size.1);
                let close = near.len();
                let ring = far_ring(&info, size.0, size.1);
                let mut best: Option<((bool, bool, bool), V2, bool)> = None;
                for (k, &o) in near.iter().chain(ring.iter()).enumerate() {
                    let (lo, hi) = around(info.anchor + o, size);
                    let cost = (
                        !taken.clear_of_tags(lo, hi, &mut buf),
                        !heavy.clear_of_walls(lo, hi, &mut buf),
                        !light.clear_of_walls(lo, hi, &mut buf),
                    );
                    if best.is_none_or(|b| cost < b.0) {
                        best = Some((cost, o, k >= close));
                    }
                    if cost == (false, false, false) {
                        break;
                    }
                }
                let Some((_, o, far)) = best else { continue };
                taken.add_box(around(info.anchor + o, size));
                specs.push(TagSpec {
                    offset: (o.x, o.y),
                    leader: t.spec.leader || far,
                    ..t.spec
                });
            }
            specs
        };
        self.place_tags(&specs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::tests::room_6x4;

    /// Pairs of tags that overlap, plus tags that a cut wall line runs through.
    fn clashes(m: &Model, level: i64) -> usize {
        let view = m
            .plan_view(&PlanViewSpec {
                level,
                cut_height: 1.2,
                grids: vec![],
            })
            .unwrap();
        let walls = bins::Obstacles::new(lines(&view.prims).0);
        let mut seen = bins::Obstacles::new(vec![]);
        let (mut n, mut buf) = (0, vec![]);
        for t in m.tags(level).unwrap() {
            let (w, h) = tag_size(t.cat, &t.text);
            let c = v2(t.head.0, t.head.1);
            let (lo, hi) = (c - v2(w / 2.0, h / 2.0), c + v2(w / 2.0, h / 2.0));
            n += usize::from(!seen.clear_of_tags(lo, hi, &mut buf))
                + usize::from(!walls.clear_of_walls(lo, hi, &mut buf));
            seen.add_box((lo, hi));
        }
        n
    }

    #[test]
    fn arranged_labels_leave_walls_and_each_other_and_hand_ones_stay() {
        let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
        m.tag_all(lv, &[TagCat::Door, TagCat::Window, TagCat::Wall], false)
            .unwrap();
        // every tag on its host point, as a careless move leaves them
        let flat: Vec<TagSpec> = m
            .tags(lv)
            .unwrap()
            .iter()
            .map(|t| TagSpec {
                offset: (0.0, 0.0),
                ..t.spec
            })
            .collect();
        m.place_tags(&flat).unwrap();
        let held = m
            .tags(lv)
            .unwrap()
            .iter()
            .find(|t| t.cat == TagCat::Wall)
            .unwrap()
            .id;
        m.move_tag(held, (0.0, 0.0)).unwrap();
        let before = clashes(&m, lv);
        assert!(before >= 3, "{before}");
        assert!(m.arrange_labels(lv).unwrap() > 0);
        let kept = m
            .tags(lv)
            .unwrap()
            .into_iter()
            .find(|t| t.id == held)
            .unwrap();
        assert_eq!(kept.spec.offset, (0.0, 0.0));
        // only the tag held on its wall still clashes
        assert_eq!(clashes(&m, lv), 1, "before {before}");
        assert_eq!(
            m.arrange_labels(lv).unwrap(),
            0,
            "a second run changes nothing"
        );
        m.assert_integrity();
    }
    /// Whatever way the walls are drawn, arranged window tags stand on the outside.
    #[test]
    fn arranged_window_tags_stand_outside_for_either_wall_direction() {
        use crate::{LayerSpec, OpeningSpec, WallSpec};
        for ccw in [true, false] {
            let mut m = Model::open(":memory:").unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
            let mut c = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
            if !ccw {
                c.reverse();
            }
            for k in 0..4 {
                let (a, b) = (c[k], c[(k + 1) % 4]);
                let w = WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
                let w = m.add_wall(&w).unwrap();
                let len = (b.0 - a.0).abs() + (b.1 - a.1).abs();
                let o = OpeningSpec { along: len / 2.0 - 0.5, width: 1.0, sill: 0.9, height: 1.5, kind: "window".into() };
                m.add_opening(w, &o).unwrap();
            }
            m.tag_all(lv, &[TagCat::Window], false).unwrap();
            let flat: Vec<TagSpec> =
                m.tags(lv).unwrap().iter().map(|t| TagSpec { offset: (0.0, 0.0), ..t.spec }).collect();
            m.place_tags(&flat).unwrap();
            assert_eq!(m.arrange_labels(lv).unwrap(), 4);
            for t in m.tags(lv).unwrap() {
                let inside = t.head.0 > 0.0 && t.head.0 < 8.0 && t.head.1 > 0.0 && t.head.1 < 6.0;
                assert!(!inside, "ccw={ccw}: window tag at {:?} is inside", t.head);
            }
        }
    }
}
