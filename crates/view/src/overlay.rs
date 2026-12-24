// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Exact bodies over a paged scene: an edited element is drawn and picked from here, whatever the
//! pages say about it, so its old shape never shows.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ddc_render::glam::Mat4;
use ddc_render::{Aabb, Inst, Scene, SceneMesh};

use crate::{cost, ElementId, PartInfo};

struct Body {
    mesh: Arc<SceneMesh>,
    cat: u8,
    bounds: Aabb,
}

/// The elements a paged scene must not show from its pages, with what stands for them.
#[derive(Default)]
pub struct Overlay {
    owned: BTreeMap<ElementId, Vec<Body>>,
    revision: u64,
    /// Placement lists with the owned ones left out, per group: the source list, the revision.
    rows: HashMap<u64, (Arc<Vec<Inst>>, u64, Arc<Vec<Inst>>)>,
}

impl Overlay {
    /// `element` is now exactly `bodies`; none: deleted or hidden.
    pub fn replace(&mut self, element: ElementId, bodies: Vec<(Arc<SceneMesh>, u8)>) {
        let bodies = bodies
            .into_iter()
            .map(|(mesh, cat)| {
                let mut bounds = Aabb::EMPTY;
                mesh.positions.iter().for_each(|p| bounds.grow((*p).into()));
                Body { mesh, cat, bounds }
            })
            .collect();
        self.owned.insert(element, bodies);
        self.revision += 1;
    }

    /// The pages hold `element` as it is again.
    pub fn release(&mut self, element: ElementId) {
        if self.owned.remove(&element).is_some() {
            self.revision += 1;
        }
    }

    pub fn owns(&self, element: ElementId) -> bool {
        self.owned.contains_key(&element)
    }

    pub fn is_empty(&self) -> bool {
        self.owned.is_empty()
    }

    /// Higher after every change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Memory the bodies take, counted like a part's; the pager gets what is left of the budget.
    pub fn bytes(&self) -> u64 {
        let mut held = PartInfo::default();
        for b in self.owned.values().flatten() {
            held.vertices += b.mesh.positions.len() as u64;
            held.triangles += b.mesh.triangles.len() as u64;
        }
        held.bytes = (held.vertices + held.triangles) * 12;
        cost(&held)
    }

    /// Owns every element whose drawn geometry in `now` differs from `base`, both exact scenes
    /// with the same element numbers, and releases the ones equal to `base` again. Neighbours
    /// reshaped by an edit differ too, so they need no list of their own.
    pub fn follow(&mut self, base: &Scene, now: &Scene) {
        let (was, is) = (pieces(base), pieces(now));
        let gone: Vec<ElementId> = was
            .keys()
            .filter(|e| !is.contains_key(e))
            .copied()
            .collect();
        for e in gone {
            if self.owned.get(&e).is_none_or(|b| !b.is_empty()) {
                self.replace(e, vec![]);
            }
        }
        let back: Vec<ElementId> = self
            .owned
            .keys()
            .filter(|e| match (was.get(e), is.get(e)) {
                (Some(a), Some(b)) => same(a, b),
                (None, None) => true,
                (Some(_), None) | (None, Some(_)) => false,
            })
            .copied()
            .collect();
        back.into_iter().for_each(|e| self.release(e));
        for (e, now) in &is {
            if was.get(e).is_some_and(|a| same(a, now)) {
                continue;
            }
            let bodies: Vec<(Arc<SceneMesh>, u8)> = now.iter().map(Piece::baked).collect();
            let held = self.owned.get(e).is_some_and(|h| {
                h.len() == bodies.len() && h.iter().zip(&bodies).all(|(h, b)| equal(&h.mesh, &b.0))
            });
            if !held {
                self.replace(*e, bodies);
            }
        }
    }

    /// `paged` without the owned elements, plus their bodies. Their contours go with them: the
    /// host draws those again from the returned scene. Focus stays.
    pub fn apply(&mut self, paged: Scene) -> Scene {
        if self.owned.is_empty() {
            return paged;
        }
        let (mut meshes, mut boxes, mut cats) = (vec![], vec![], vec![]);
        for (i, (m, b)) in paged.meshes.iter().zip(paged.boxes()).enumerate() {
            if !self.owned.contains_key(&m.element) {
                meshes.push(m.clone());
                boxes.push(*b);
                cats.push(paged.cats.get(i).copied().unwrap_or(0));
            }
        }
        for body in self.owned.values().flatten() {
            meshes.push(body.mesh.clone());
            boxes.push(body.bounds);
            cats.push(body.cat);
        }
        let mut rows = HashMap::new();
        let mut instanced = Vec::with_capacity(paged.instanced.len());
        for (g, group) in paged.instanced.iter().enumerate() {
            let cat = paged.cats.get(paged.meshes.len() + g).copied();
            let mut group = group.clone();
            if group
                .inst
                .iter()
                .any(|i| self.owned.contains_key(&i.element))
            {
                // the same list while nothing changed: the renderer uploads by identity
                let kept = match self.rows.remove(&group.key) {
                    Some((from, rev, kept))
                        if rev == self.revision && Arc::ptr_eq(&from, &group.inst) =>
                    {
                        kept
                    }
                    _ => Arc::new(
                        group
                            .inst
                            .iter()
                            .filter(|i| !self.owned.contains_key(&i.element))
                            .copied()
                            .collect(),
                    ),
                };
                rows.insert(group.key, (group.inst.clone(), self.revision, kept.clone()));
                group.inst = kept;
            }
            if !group.inst.is_empty() {
                cats.push(cat.unwrap_or(0));
                instanced.push(group);
            }
        }
        self.rows = rows;
        let mut lines = paged.cut_lines;
        if lines.iter().any(|l| self.owned.contains_key(&l.element)) {
            let kept = lines
                .iter()
                .filter(|l| !self.owned.contains_key(&l.element));
            lines = Arc::new(kept.copied().collect());
        }
        let mut scene = Scene::from_parts(meshes, boxes)
            .with_instanced(instanced)
            .with_cats(cats);
        scene.cut_lines = lines;
        for (kept, was) in [
            (&mut scene.bounds, paged.bounds),
            (&mut scene.focus, paged.focus),
        ] {
            if let Some(was) = was {
                kept.get_or_insert(was).union(&was);
            }
        }
        scene
    }
}

/// One drawn body of an element: a mesh, or a placement of a shared one.
struct Piece<'a> {
    mesh: &'a Arc<SceneMesh>,
    place: Option<Mat4>,
    element: ElementId,
    cat: u8,
    /// The group of a placement, and whether its mesh still stands in for the exact one.
    shared: Option<(u64, bool)>,
}

impl Piece<'_> {
    fn baked(&self) -> (Arc<SceneMesh>, u8) {
        let mesh = match self.place {
            None => self.mesh.clone(),
            Some(m) => Arc::new(SceneMesh {
                element: self.element,
                positions: self
                    .mesh
                    .positions
                    .iter()
                    .map(|&p| m.transform_point3(p.into()).into())
                    .collect(),
                ..(**self.mesh).clone()
            }),
        };
        (mesh, self.cat)
    }
}

fn pieces(s: &Scene) -> BTreeMap<ElementId, Vec<Piece<'_>>> {
    let mut out: BTreeMap<ElementId, Vec<Piece<'_>>> = BTreeMap::new();
    let cat = |i: usize| s.cats.get(i).copied().unwrap_or(0);
    for (i, mesh) in s.meshes.iter().enumerate() {
        out.entry(mesh.element).or_default().push(Piece {
            mesh,
            place: None,
            element: mesh.element,
            cat: cat(i),
            shared: None,
        });
    }
    for (g, group) in s.instanced.iter().enumerate() {
        for i in group.inst.iter() {
            out.entry(i.element).or_default().push(Piece {
                mesh: &group.proto,
                place: Some(i.m),
                element: i.element,
                cat: cat(s.meshes.len() + g),
                shared: Some((group.key, group.approx > 0.0)),
            });
        }
    }
    out
}

fn equal(a: &Arc<SceneMesh>, b: &Arc<SceneMesh>) -> bool {
    Arc::ptr_eq(a, b)
        || (a.tag == b.tag && a.positions == b.positions && a.triangles == b.triangles)
}

fn same(a: &[Piece<'_>], b: &[Piece<'_>]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.cat == b.cat && a.place == b.place && (equal(a.mesh, b.mesh) || refined(a, b))
        })
}

/// One shared body at two detail levels: the window loads finer ones than the base was built
/// with, and that is no edit.
fn refined(a: &Piece<'_>, b: &Piece<'_>) -> bool {
    matches!((a.shared, b.shared), (Some((k, x)), Some((l, y))) if k == l && x != y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instanced, Pager, PagingView, Part, PartId, Ray};
    use ddc_render::glam::Vec3;

    const PER_PART: u32 = 16;
    const PARTS: u32 = 6;

    /// Where element `e` stands (x) and how high its top is; `None`: deleted.
    type Model = BTreeMap<u32, Option<(f32, f32)>>;

    fn slab(element: u32, x: f32, z: f32) -> Arc<SceneMesh> {
        Arc::new(SceneMesh {
            element,
            tag: 0,
            positions: vec![
                [x, 0.0, z],
                [x + 1.0, 0.0, z],
                [x + 1.0, 1.0, z],
                [x, 1.0, z],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        })
    }

    fn start() -> Model {
        (0..PER_PART * PARTS)
            .map(|e| (e, Some((2.0 * e as f32, 0.0))))
            .collect()
    }

    /// Part 0: every element 1 m low (the simplified picture). Parts 1..: exact, the even
    /// elements as meshes, the odd ones as placements of one body.
    fn pages() -> (Vec<PartInfo>, Vec<Part>) {
        let (model, mut infos, mut parts) = (start(), vec![], vec![]);
        let at = |e: u32| model[&e].expect("there").0;
        for id in 0..=PARTS {
            let elements: Vec<u32> = match id {
                0 => model.keys().copied().collect(),
                _ => ((id - 1) * PER_PART..id * PER_PART).collect(),
            };
            let mut part = Part {
                stamp: 1,
                ..Part::default()
            };
            if id == 0 {
                part.meshes = elements.iter().map(|&e| slab(e, at(e), -1.0)).collect();
            } else {
                part.meshes = elements
                    .iter()
                    .filter(|&&e| e % 2 == 0)
                    .map(|&e| slab(e, at(e), 0.0))
                    .collect();
                let mut local = Aabb::EMPTY;
                local.grow(Vec3::ZERO);
                local.grow(Vec3::new(1.0, 1.0, 0.0));
                let inst = elements
                    .iter()
                    .filter(|&&e| e % 2 == 1)
                    .map(|&e| Inst {
                        m: Mat4::from_translation(Vec3::new(at(e), 0.0, 0.0)),
                        element: e,
                    })
                    .collect();
                part.instanced = vec![Instanced {
                    key: 7,
                    proto: slab(0, 0.0, 0.0),
                    inst: Arc::new(inst),
                    local,
                    lods: vec![],
                    approx: 0.0,
                    screen: vec![],
                    own: false,
                }];
            }
            infos.push(PartInfo {
                id: PartId(id),
                bounds: Aabb {
                    min: Vec3::new(at(elements[0]), 0.0, -1.0),
                    max: Vec3::new(at(*elements.last().expect("some")) + 1.0, 1.0, 0.0),
                },
                bytes: if id == 0 { 10_000 } else { 100_000 },
                stamp: 1,
                error: if id == 0 { 10.0 } else { 0.0 },
                stand_in: (id > 0).then_some(PartId(0)),
                pinned: id == 0,
                ..PartInfo::default()
            });
            parts.push(part);
        }
        (infos, parts)
    }

    /// Plans and delivers until the pager is content.
    fn settle(pager: &mut Pager) {
        let x = (PER_PART * PARTS) as f32;
        let eye = Vec3::new(x, 0.5, 150.0);
        let view_proj = Mat4::perspective_infinite_reverse_rh(2.0, 1.0, 0.1)
            * Mat4::look_at_rh(eye, Vec3::new(x, 0.5, 0.0), Vec3::Y);
        let view = PagingView {
            view_proj,
            eye,
            size_px: (1000, 1000),
            tolerance_px: 2.0,
            hidden: None,
        };
        for _ in 0..8 {
            for w in pager.plan(&view, &[]).wants {
                let (_, mut parts) = pages();
                pager.loaded(w.part, parts.swap_remove(w.part.0 as usize));
            }
        }
    }

    fn down(x: f32) -> Ray {
        Ray {
            origin: Vec3::new(x + 0.7, 0.3, 50.0),
            dir: Vec3::new(0.0, 0.0, -1.0),
        }
    }

    fn pick(scene: &Scene, x: f32) -> Option<(u32, f32)> {
        let r = down(x);
        let first = scene.pick(&r);
        scene.pick_instanced(&r, first).map(|h| (h.element, h.t))
    }

    #[test]
    fn after_random_edits_the_overlaid_picture_and_picks_are_the_exact_ones() {
        let mut model = start();
        let (infos, _) = pages();
        let mut pager = Pager::new(infos, 0);
        let mut over = Overlay::default();
        let mut seed = 1u64;
        let mut random = move |n: u32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) % u64::from(n)) as u32
        };
        let (mut exact_seen, mut stand_in_seen) = (false, false);
        for step in 0..60 {
            let e = random(PER_PART * PARTS);
            // moved, deleted, or moved to another part of the model
            let now = match random(3) {
                0 => None,
                1 => Some((2.0 * e as f32, 1.0 + step as f32 * 0.01)),
                _ => Some((-2.0 * (step + 1) as f32, 0.5)),
            };
            model.insert(e, now);
            over.replace(
                e,
                now.map(|(x, z)| (slab(e, x, z), 0)).into_iter().collect(),
            );
            // by turns room for every part and only for the simplified picture
            let limit: u64 = if step % 8 < 4 { 700_000 } else { 150_000 };
            pager.set_limit(limit.saturating_sub(over.bytes()));
            settle(&mut pager);
            let shown = over.apply(pager.scene());
            assert!(
                pager.resident_bytes() + over.bytes() <= limit,
                "over budget at step {step}"
            );

            // every element once, exact unless its part is not in
            let mut seen: BTreeMap<u32, Vec<(f32, f32)>> = BTreeMap::new();
            for m in &shown.meshes {
                let p = m.positions[0];
                seen.entry(m.element).or_default().push((p[0], p[2]));
            }
            for g in &shown.instanced {
                for i in g.inst.iter() {
                    seen.entry(i.element).or_default().push((i.m.w_axis.x, 0.0));
                }
            }
            for (&e, &now) in &model {
                let got = seen.remove(&e).unwrap_or_default();
                let Some((x, z)) = now else {
                    assert!(got.is_empty(), "deleted {e} shows at step {step}");
                    continue;
                };
                assert_eq!(got.len(), 1, "element {e} at step {step}");
                let paged_out = !over.owns(e) && got[0] == (x, -1.0);
                assert!(
                    got[0] == (x, z) || paged_out,
                    "old shape of {e} at step {step}"
                );
                exact_seen |= !over.owns(e) && !paged_out;
                stand_in_seen |= paged_out;
                if !paged_out {
                    let exact = Scene::shared(vec![slab(e, x, z)]);
                    assert_eq!(
                        pick(&shown, x),
                        pick(&exact, x),
                        "pick of {e} at step {step}"
                    );
                } else {
                    assert_eq!(pick(&shown, x).map(|h| h.0), Some(e));
                }
            }
            assert!(seen.is_empty(), "nothing extra at step {step}");
        }
        assert!(!over.is_empty());
        assert!(exact_seen && stand_in_seen, "both pictures were met");
    }

    #[test]
    fn following_the_composed_scene_takes_what_changed_and_gives_it_back() {
        let scene =
            |m: &[(u32, f32)]| Scene::shared(m.iter().map(|&(e, x)| slab(e, x, 0.0)).collect());
        let base = scene(&[(1, 0.0), (2, 3.0), (3, 6.0)]);
        let mut over = Overlay::default();
        over.follow(&base, &scene(&[(1, 0.0), (2, 3.0), (3, 6.0)]));
        assert!(over.is_empty(), "equal content is no change");
        let edited = scene(&[(1, 0.5), (2, 3.0), (4, 9.0)]);
        over.follow(&base, &edited);
        assert_eq!(
            [1, 2, 3, 4].map(|e| over.owns(e)),
            [true, false, true, true]
        );
        let at = over.revision();
        over.follow(&base, &edited);
        assert_eq!(over.revision(), at, "nothing new, nothing redrawn");
        over.follow(&base, &base);
        assert!(over.is_empty(), "undone");
    }

    #[test]
    fn a_finer_shared_body_is_no_edit() {
        let placed = |approx: f32, z: f32| {
            let group = Instanced {
                key: 7,
                proto: slab(0, 0.0, z),
                inst: Arc::new(vec![Inst {
                    m: Mat4::IDENTITY,
                    element: 1,
                }]),
                local: Aabb::EMPTY,
                lods: vec![],
                approx,
                screen: vec![],
                own: false,
            };
            Scene::shared(vec![]).with_instanced(vec![group])
        };
        let mut over = Overlay::default();
        over.follow(&placed(0.1, 0.0), &placed(0.0, 0.01));
        assert!(over.is_empty());
        over.follow(&placed(0.0, 0.0), &placed(0.0, 0.01));
        assert!(over.owns(1), "a reshaped exact body is one");
    }

    #[test]
    fn a_released_element_comes_from_the_pages_again() {
        let (infos, _) = pages();
        let mut pager = Pager::new(infos, 1 << 20);
        settle(&mut pager);
        let mut over = Overlay::default();
        over.replace(1, vec![]);
        let hidden = over.apply(pager.scene());
        let again = over.apply(pager.scene());
        assert!(
            Arc::ptr_eq(&hidden.instanced[0].inst, &again.instanced[0].inst),
            "no new upload without a change"
        );
        assert_eq!(pick(&hidden, 2.0), None);
        let line = |element| ddc_render::cutlines::CutLine {
            a: [0.0; 3],
            width: 1.0,
            b: [1.0, 0.0, 0.0],
            step: [0.0; 3],
            element,
            tag: 0,
        };
        let mut cut = pager.scene();
        cut.cut_lines = Arc::new(vec![line(1), line(2)]);
        let left: Vec<u32> = over
            .apply(cut)
            .cut_lines
            .iter()
            .map(|l| l.element)
            .collect();
        assert_eq!(left, [2], "no contour of the old shape");
        over.release(1);
        assert_eq!(pick(&over.apply(pager.scene()), 2.0).map(|h| h.0), Some(1));
    }
}
