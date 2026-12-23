// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The state of one view over a [`SceneSource`]: loaded parts, camera, cut, selection, measured
//! chain, visibility and colours. A host draws [`Viewer::drawing`] with `ddc_render`.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use ddc_render::caps::{self, Plane};
use ddc_render::glam::Vec3;
use ddc_render::scene::mesh_box;
use ddc_render::{tag_rgb, Clip, Hit, OrbitCamera, Ray, Scene};

use crate::chain::Measure;
use crate::select::combine;
use crate::{
    Budget, Cancel, ElementId, Instanced, Part, PartId, SceneMesh, SceneSource, SourceError,
    Want,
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
        let mut view = Self {
            parts: loaded.into_values().collect(),
            ..Self::default()
        };
        view.rebuild();
        Ok((view, failed))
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

    /// What is under pixel (x, y) of a view of `size` pixels, inside the cut.
    pub fn pick(&self, x: f32, y: f32, size: (u32, u32)) -> Option<Hit> {
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let ray = self
            .camera
            .ray(2.0 * x / w - 1.0, 1.0 - 2.0 * y / h, w / h);
        // start where the ray enters what the cut keeps
        let skip = self
            .cut
            .entry(&ray)
            .map_or(0.0, |t| (t - ddc_render::clip::tolerance(t)).max(0.0));
        let from = Ray {
            origin: ray.at(skip),
            dir: ray.dir,
        };
        let hit = self.scene.pick(&from);
        let mut hit = self.scene.pick_instanced(&from, hit)?;
        hit.t += skip;
        self.cut.keeps(hit.point).then_some(hit)
    }

    /// A click: Ctrl adds to the selection, Shift removes, otherwise replaces.
    pub fn select_at(&mut self, x: f32, y: f32, size: (u32, u32), ctrl: bool, shift: bool) {
        let hit: Vec<ElementId> = self.pick(x, y, size).map(|h| h.element).into_iter().collect();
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
            .flat_map(|p| p.elements.iter().map(|(e, _)| *e))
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
                    kept.triangles.extend(
                        (2..poly.len() as u32).map(|k| [first, first + k - 1, first + k]),
                    );
                }
                if !kept.triangles.is_empty() {
                    out.push(kept);
                }
            };
            for m in &self.scene.meshes {
                if plane.meets(&mesh_box(m)) {
                    add(m);
                }
            }
            for group in &self.scene.instanced {
                for inst in group.inst.iter() {
                    if !plane.meets(&group.world_bounds(inst)) {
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

    /// The view as pixels, the selection highlighted. Opens a graphics device for the call.
    #[cfg(feature = "gpu")]
    pub fn picture(&self, size: (u32, u32)) -> Result<ddc_render::headless::Image, String> {
        use crate::Aabb;
        use ddc_render::headless::{render_rgba, Look};
        let highlight: Vec<(u32, u32)> = self
            .selection
            .iter()
            .map(|&e| (e, e.saturating_add(1)))
            .collect();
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
        self.scene = Scene::shared(meshes)
            .with_instanced(groups)
            .with_cats(cats);
    }

    /// The group without hidden placements, split by the colour given to them.
    fn visible(&self, group: &Instanced) -> Vec<Instanced> {
        let touched = group.inst.iter().any(|i| {
            self.hidden.contains(&i.element) || self.colors.contains_key(&i.element)
        });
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

fn painted(m: &SceneMesh, tag: u32) -> Arc<SceneMesh> {
    Arc::new(SceneMesh { tag, ..m.clone() })
}
