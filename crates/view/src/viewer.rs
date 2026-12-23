// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The state of one view over a [`SceneSource`]: loaded parts, camera, cut, selection, measured
//! chain, visibility and colours. A host draws [`Viewer::drawing`] with `ddc_render`.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use ddc_render::caps::{self, Plane};
use ddc_render::glam::Vec3;
use ddc_render::pick::ray_aabb;
use ddc_render::scene::mesh_box;
use ddc_render::{tag_rgb, Aabb, Clip, Hit, OrbitCamera, Ray, Scene};

use crate::chain::Measure;
use crate::select::combine;
use crate::{
    Budget, Cancel, ElementId, Instanced, Part, PartId, PartInfo, SceneMesh, SceneSource,
    SourceError, Want,
};

/// Fill of cut bodies.
const CAP_RGB: [u8; 3] = [96, 96, 96];

#[derive(Default)]
pub struct Viewer {
    pub camera: OrbitCamera,
    /// Section box and section plane.
    pub cut: Clip,
    pub selection: Vec<ElementId>,
    pub measure: Measure,
    parts: Vec<Part>,
    hidden: HashSet<ElementId>,
    colors: BTreeMap<ElementId, u32>,
    scene: Scene,
}

impl Viewer {
    /// Loads the whole source on the calling thread. `progress` gets (parts done, parts asked).
    /// Parts that failed are returned beside the view of the rest; their stand-ins stay.
    pub fn open(
        source: &dyn SceneSource,
        budget: &Budget,
        cancel: &Cancel,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<(Self, Vec<(PartId, SourceError)>), SourceError> {
        let infos = source.parts()?;
        let wants: Vec<Want> = infos
            .iter()
            .map(|p| Want {
                part: p.id,
                priority: if p.overview { 1.0 } else { 0.0 },
                cancel: cancel.clone(),
            })
            .collect();
        let (mut loaded, mut failed) = (BTreeMap::new(), Vec::new());
        source.load(&wants, budget, &mut |id, part| {
            match part {
                Ok(part) => {
                    loaded.insert(id, part);
                }
                Err(e) => failed.push((id, e)),
            }
            progress(loaded.len() + failed.len(), wants.len());
        });
        if cancel.is_cancelled() {
            return Err(SourceError::Cancelled);
        }
        if !failed.is_empty() {
            patch(source, &infos, &mut loaded);
        }
        // a stand-in goes once every part that replaces it is here
        let replaced: Vec<PartId> = infos
            .iter()
            .filter(|o| o.overview && !o.pinned)
            .filter(|o| {
                let mut by = infos.iter().filter(|p| p.stand_in == Some(o.id)).peekable();
                by.peek().is_some() && by.all(|p| loaded.contains_key(&p.id))
            })
            .map(|o| o.id)
            .collect();
        for id in replaced {
            loaded.remove(&id);
        }
        Ok((Self::from_parts(loaded.into_values().collect()), failed))
    }

    /// A view over parts the host has loaded itself.
    pub fn from_parts(parts: Vec<Part>) -> Self {
        let mut view = Self {
            parts,
            ..Self::default()
        };
        view.rebuild();
        view
    }

    /// The visible geometry, coloured, without section fills.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Turns nothing: frames the visible geometry from the current direction.
    pub fn fit(&mut self, aspect: f32) {
        if let Some(b) = self.scene.bounds {
            self.camera.fit(&b, aspect);
        }
    }

    /// What is under pixel (x, y) of a view of `size` pixels, inside the cut. On a section fill
    /// the point lies on the cut face; `Hit::triangle` and `Hit::mesh` are `usize::MAX`.
    pub fn pick(&self, x: f32, y: f32, size: (u32, u32)) -> Option<Hit> {
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let ray = self.camera.ray(2.0 * x / w - 1.0, 1.0 - 2.0 * y / h, w / h);
        // start where the ray enters what the cut keeps
        let entry = self.cut.entry(&ray);
        let skip = entry.map_or(0.0, |t| (t - ddc_render::clip::tolerance(t)).max(0.0));
        let from = Ray {
            origin: ray.at(skip),
            dir: ray.dir,
        };
        let hit = self.scene.pick(&from);
        let mut hit = self.scene.pick_instanced(&from, hit);
        if entry.is_some() {
            // the ray enters through a face of the cut: a filled body there is in front
            let fills = self.fills(|b| ray_aabb(&from, b).is_some());
            let fills = Scene::shared(fills.into_iter().map(Arc::new).collect());
            if let Some(fill) = fills.pick(&from) {
                let tie = ddc_render::clip::tolerance(skip);
                if hit.is_none_or(|h| fill.t <= h.t + tie) {
                    hit = Some(Hit {
                        mesh: usize::MAX,
                        triangle: usize::MAX,
                        ..fill
                    });
                }
            }
        }
        let mut hit = hit?;
        hit.t += skip;
        self.cut.keeps(hit.point).then_some(hit)
    }

    /// A click: Ctrl adds to the selection, Shift removes, otherwise replaces.
    pub fn select_at(&mut self, x: f32, y: f32, size: (u32, u32), ctrl: bool, shift: bool) {
        let hit: Vec<ElementId> = self
            .pick(x, y, size)
            .map(|h| h.element)
            .into_iter()
            .collect();
        self.selection = combine(&self.selection, &hit, ctrl, shift);
    }

    /// Adds the point under the pixel to the measured chain.
    pub fn measure_at(&mut self, x: f32, y: f32, size: (u32, u32)) -> Option<Vec3> {
        let p = self.pick(x, y, size)?.point;
        self.measure.click(p);
        Some(p)
    }

    pub fn hide(&mut self, elements: &[ElementId]) {
        self.hidden.extend(elements);
        self.selection.retain(|e| !elements.contains(e));
        self.rebuild();
    }

    /// Hides everything else.
    pub fn isolate(&mut self, elements: &[ElementId]) {
        self.hidden = self
            .parts
            .iter()
            .flat_map(|p| {
                let placed = p.instanced.iter().flat_map(|g| g.inst.iter());
                p.meshes
                    .iter()
                    .map(|m| m.element)
                    .chain(placed.map(|i| i.element))
            })
            .filter(|e| !elements.contains(e))
            .collect();
        self.selection.retain(|e| elements.contains(e));
        self.rebuild();
    }

    pub fn show_all(&mut self) {
        self.hidden.clear();
        self.rebuild();
    }

    /// Colours elements; `None` gives them back their own.
    pub fn color(&mut self, elements: &[ElementId], rgb: Option<[u8; 3]>) {
        for &e in elements {
            match rgb {
                Some(rgb) => self.colors.insert(e, tag_rgb(rgb, false)),
                None => self.colors.remove(&e),
            };
        }
        self.rebuild();
    }

    /// Fills of the bodies the cut goes through.
    pub fn caps(&self) -> Vec<SceneMesh> {
        self.fills(|_| true)
    }

    /// [`Viewer::caps`] of the bodies whose box `wanted` takes.
    fn fills(&self, wanted: impl Fn(&Aabb) -> bool) -> Vec<SceneMesh> {
        let Some(bounds) = self.scene.bounds else {
            return vec![];
        };
        let gap = (f64::from((bounds.max - bounds.min).length()) * 1e-4).clamp(1e-4, 0.01);
        let faces: Vec<_> = self.cut.half_spaces().collect();
        let mut out = Vec::new();
        for (i, face) in faces.iter().enumerate() {
            let plane = Plane {
                normal: face.n.to_array().map(f64::from),
                dist: f64::from(face.d),
            };
            let mut add = |m: &SceneMesh| {
                let limit = caps::Budget::default();
                let tag = ddc_render::style::cap_tag(CAP_RGB);
                let Ok((Some(fill), _)) = caps::plane_cap(m, &plane, tag, gap, &limit) else {
                    return;
                };
                // the other faces trim the fill
                let mut kept = SceneMesh {
                    element: fill.element,
                    tag: fill.tag,
                    ..SceneMesh::default()
                };
                for t in &fill.triangles {
                    let mut poly = t.map(|v| Vec3::from(fill.positions[v as usize])).to_vec();
                    for (j, other) in faces.iter().enumerate() {
                        if j != i && !poly.is_empty() {
                            poly = other.cut(&poly);
                        }
                    }
                    let first = kept.positions.len() as u32;
                    kept.positions.extend(poly.iter().map(|p| p.to_array()));
                    kept.triangles
                        .extend((2..poly.len() as u32).map(|k| [first, first + k - 1, first + k]));
                }
                if !kept.triangles.is_empty() {
                    out.push(kept);
                }
            };
            for m in &self.scene.meshes {
                let b = mesh_box(m);
                if plane.meets(&b) && wanted(&b) {
                    add(m);
                }
            }
            for group in &self.scene.instanced {
                for inst in group.inst.iter() {
                    let b = group.world_bounds(inst);
                    if !plane.meets(&b) || !wanted(&b) {
                        continue;
                    }
                    add(&SceneMesh {
                        element: inst.element,
                        tag: group.proto.tag,
                        positions: group
                            .proto
                            .positions
                            .iter()
                            .map(|p| inst.m.transform_point3(Vec3::from(*p)).to_array())
                            .collect(),
                        triangles: group.proto.triangles.clone(),
                    });
                }
            }
        }
        out
    }

    /// [`Viewer::scene`] with the section fills, ready to draw.
    pub fn drawing(&self) -> Scene {
        let mut meshes = self.scene.meshes.clone();
        let own = meshes.len();
        meshes.extend(self.caps().into_iter().map(Arc::new));
        let mut cats = self.scene.cats.clone();
        if !cats.is_empty() {
            let fills = meshes.len() - own;
            cats.splice(own..own, std::iter::repeat_n(0, fills));
        }
        Scene::shared(meshes)
            .with_instanced(self.scene.instanced.clone())
            .with_cats(cats)
    }

    /// The selection as the renderer wants it: sorted ranges of element ids.
    #[cfg(feature = "gpu")]
    fn highlight(&self) -> Vec<(u32, u32)> {
        let each = self.selection.iter().map(|&e| (e, e.saturating_add(1)));
        ddc_render::selset::merge_ranges(each.collect())
    }

    /// The view as pixels, the selection highlighted. Opens a graphics device for the call.
    #[cfg(feature = "gpu")]
    pub fn picture(&self, size: (u32, u32)) -> Result<ddc_render::headless::Image, String> {
        use ddc_render::headless::{render_rgba, Look};
        let highlight = self.highlight();
        let bx = |b: Aabb| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
        let look = Look {
            highlight: &highlight,
            clip: self.cut.bx.map(bx),
            turn: self.cut.turn,
            plane: self.cut.plane,
            ..Look::default()
        };
        render_rgba(&self.drawing(), &self.camera, size, &look)
    }

    fn rebuild(&mut self) {
        let (mut meshes, mut cats) = (Vec::new(), Vec::new());
        let (mut groups, mut group_cats) = (Vec::new(), Vec::new());
        for part in &self.parts {
            let cat = |i: usize| part.cats.get(i).copied().unwrap_or(0);
            for (i, m) in part.meshes.iter().enumerate() {
                if self.hidden.contains(&m.element) {
                    continue;
                }
                meshes.push(match self.colors.get(&m.element) {
                    Some(&tag) => painted(m, tag),
                    None => m.clone(),
                });
                cats.push(cat(i));
            }
            for (g, group) in part.instanced.iter().enumerate() {
                for group in self.visible(group) {
                    groups.push(group);
                    group_cats.push(cat(part.meshes.len() + g));
                }
            }
        }
        cats.append(&mut group_cats);
        if cats.iter().all(|&c| c == 0) {
            cats.clear();
        }
        self.scene = Scene::shared(meshes).with_instanced(groups).with_cats(cats);
    }

    /// The group without hidden placements, split by the colour given to them.
    fn visible(&self, group: &Instanced) -> Vec<Instanced> {
        let touched = group
            .inst
            .iter()
            .any(|i| self.hidden.contains(&i.element) || self.colors.contains_key(&i.element));
        if !touched {
            return vec![group.clone()];
        }
        let mut by_tag = BTreeMap::<Option<u32>, Vec<_>>::new();
        for i in group.inst.iter() {
            if !self.hidden.contains(&i.element) {
                by_tag
                    .entry(self.colors.get(&i.element).copied())
                    .or_default()
                    .push(*i);
            }
        }
        by_tag
            .into_iter()
            .map(|(tag, inst)| {
                let mut g = group.clone();
                g.inst = Arc::new(inst);
                if let Some(tag) = tag {
                    // its own key: the renderer tells groups apart by it
                    g.key ^= u64::from(tag) << 32;
                    g.proto = painted(&g.proto, tag);
                    for lod in &mut g.lods {
                        lod.0 = painted(&lod.0, tag);
                    }
                }
                g
            })
            .collect()
    }
}

/// Where a part is missing, its stand-in stays for the elements of that part only: an element is
/// drawn either by the stand-in or by the finer parts, never by both.
fn patch(source: &dyn SceneSource, infos: &[PartInfo], loaded: &mut BTreeMap<PartId, Part>) {
    let missing: HashSet<PartId> = infos
        .iter()
        .filter(|p| !p.overview && !loaded.contains_key(&p.id))
        .map(|p| p.id)
        .collect();
    // an element the source cannot place counts as lost: better coarse twice than a hole
    let lost = |e: ElementId| match source.parts_of(e) {
        Ok(parts) => parts.iter().any(|p| missing.contains(p)),
        Err(_) => true,
    };
    let parent: BTreeMap<PartId, Option<PartId>> =
        infos.iter().map(|p| (p.id, p.stand_in)).collect();
    let is_under = |mut id: PartId, above: PartId| {
        // as many steps as parts: a source with a loop of stand-ins does not hang the view
        for _ in 0..parent.len() {
            match parent.get(&id).copied().flatten() {
                Some(up) if up == above => return true,
                Some(up) => id = up,
                None => break,
            }
        }
        false
    };
    for o in infos.iter().filter(|o| o.overview && !o.pinned) {
        let complete = infos
            .iter()
            .filter(|p| p.stand_in == Some(o.id))
            .all(|p| loaded.contains_key(&p.id));
        if complete || !loaded.contains_key(&o.id) {
            continue;
        }
        let under: Vec<PartId> = loaded
            .keys()
            .copied()
            .filter(|&id| is_under(id, o.id))
            .collect();
        let finer: HashSet<ElementId> = under
            .iter()
            .flat_map(|id| drawn(&loaded[id]))
            .filter(|&e| !lost(e))
            .collect();
        let Some(coarse) = loaded.get_mut(&o.id) else {
            continue;
        };
        without(coarse, &finer);
        let kept: HashSet<ElementId> = drawn(coarse).collect();
        for id in under {
            if let Some(part) = loaded.get_mut(&id) {
                without(part, &kept);
            }
        }
    }
}

/// The elements a part has geometry of.
fn drawn(part: &Part) -> impl Iterator<Item = ElementId> + '_ {
    let placed = part.instanced.iter().flat_map(|g| g.inst.iter());
    part.meshes
        .iter()
        .map(|m| m.element)
        .chain(placed.map(|i| i.element))
}

fn without(part: &mut Part, gone: &HashSet<ElementId>) {
    if !drawn(part).any(|e| gone.contains(&e)) {
        return;
    }
    let cat = |i: usize| part.cats.get(i).copied().unwrap_or(0);
    let (mut meshes, mut cats) = (Vec::new(), Vec::new());
    for (i, m) in part.meshes.iter().enumerate() {
        if !gone.contains(&m.element) {
            meshes.push(m.clone());
            cats.push(cat(i));
        }
    }
    let mut groups = Vec::new();
    for (g, group) in part.instanced.iter().enumerate() {
        let inst: Vec<_> = group
            .inst
            .iter()
            .filter(|i| !gone.contains(&i.element))
            .copied()
            .collect();
        if !inst.is_empty() {
            let mut group = group.clone();
            group.inst = Arc::new(inst);
            groups.push(group);
            cats.push(cat(part.meshes.len() + g));
        }
    }
    part.elements.retain(|(e, _)| !gone.contains(e));
    part.meshes = meshes;
    part.instanced = groups;
    part.cats = cats;
}

fn painted(m: &SceneMesh, tag: u32) -> Arc<SceneMesh> {
    Arc::new(SceneMesh { tag, ..m.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HalfSpace, SourceInfo};

    /// A box wound outwards.
    fn block(element: u32, min: [f32; 3], max: [f32; 3]) -> Arc<SceneMesh> {
        let positions = (0..8)
            .map(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { min[k] } else { max[k] }))
            .collect();
        let q = |a, b, c, d| [[a, b, c], [a, c, d]];
        let triangles = [
            q(0, 2, 3, 1),
            q(4, 5, 7, 6),
            q(0, 1, 5, 4),
            q(2, 6, 7, 3),
            q(0, 4, 6, 2),
            q(1, 3, 7, 5),
        ]
        .concat();
        Arc::new(SceneMesh {
            element,
            positions,
            triangles,
            ..SceneMesh::default()
        })
    }

    #[test]
    fn measuring_on_a_cut_face_gives_points_on_the_face() {
        let mut view = Viewer::from_parts(vec![Part {
            meshes: vec![block(0, [0.0; 3], [4.0, 3.0, 2.0])],
            ..Part::default()
        }]);
        view.fit(4.0 / 3.0);
        let size = (800, 600);
        // the middle pixel looks through the camera's target; cut away the side of the eye
        view.camera.target = Vec3::new(2.0, 1.3, 0.9);
        let look = view.camera.ray(0.0, 0.0, 4.0 / 3.0).dir;
        let out = if look.x < 0.0 { Vec3::X } else { Vec3::NEG_X };
        view.cut.plane = HalfSpace::through(view.camera.target, out);
        for target in [Vec3::new(2.0, 1.3, 0.9), Vec3::new(2.0, 1.3, 0.4)] {
            view.camera.target = target;
            let p = view.measure_at(400.0, 300.0, size).expect("the fill");
            assert!((p - target).length() < 1e-3, "{p}");
        }
        assert!((view.measure.total(None) - 0.5).abs() < 1e-3);
        assert_eq!(view.pick(400.0, 300.0, size).map(|h| h.element), Some(0));
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn the_highlight_is_sorted_and_merged_whatever_the_click_order() {
        let view = Viewer {
            selection: vec![5, 2, 3],
            ..Viewer::default()
        };
        assert_eq!(view.highlight(), vec![(2, 4), (5, 6)]);
    }

    /// An overview of elements 0 and 1, one exact part for each; the second cannot be read.
    struct Torn;

    impl SceneSource for Torn {
        fn info(&self) -> Result<SourceInfo, SourceError> {
            Err(SourceError::Unsupported)
        }

        fn parts(&self) -> Result<Vec<PartInfo>, SourceError> {
            let part = |id, stand_in| PartInfo {
                id: PartId(id),
                overview: stand_in.is_none(),
                stand_in,
                ..PartInfo::default()
            };
            Ok(vec![
                part(0, None),
                part(1, Some(PartId(0))),
                part(2, Some(PartId(0))),
            ])
        }

        fn load(
            &self,
            wants: &[Want],
            _: &Budget,
            sink: &mut dyn FnMut(PartId, Result<Part, SourceError>),
        ) {
            let cube = |e: u32| {
                let x = e as f32 * 2.0;
                block(e, [x, 0.0, 0.0], [x + 1.0, 1.0, 1.0])
            };
            for w in wants {
                let meshes = match w.part.0 {
                    0 => vec![cube(0), cube(1)],
                    1 => vec![cube(0)],
                    _ => {
                        sink(w.part, Err(SourceError::Damaged("torn".into())));
                        continue;
                    }
                };
                sink(
                    w.part,
                    Ok(Part {
                        meshes,
                        ..Part::default()
                    }),
                );
            }
        }

        fn parts_of(&self, element: ElementId) -> Result<Vec<PartId>, SourceError> {
            Ok(vec![PartId(element + 1)])
        }
    }

    #[test]
    fn a_stand_in_stays_only_for_the_part_that_failed() {
        let budget = Budget::new(1 << 20);
        let (view, failed) =
            Viewer::open(&Torn, &budget, &Cancel::new(), &mut |_, _| {}).expect("opens");
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, PartId(2));
        let mut shown: Vec<u32> = view.scene().meshes.iter().map(|m| m.element).collect();
        shown.sort_unstable();
        assert_eq!(shown, vec![0, 1]);
    }
}
