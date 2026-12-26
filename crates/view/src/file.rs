// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A view file as a [`SceneSource`]: per spatial chunk a part of element boxes and, standing on
//! it, the full part; axes and reference planes are one pinned part. Sizes of a part not yet
//! loaded are upper bounds. The geometry is quantised and carries no properties.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use ddc_render::viewfile::{Error, ReadAt, ViewFile};
use ddc_render::Scene;

use crate::*;

/// Part 0 is what is always drawn; then the box parts, then the full parts.
const PINNED: PartId = PartId(0);

pub struct ViewSource<S: ReadAt + Send + Sync> {
    file: ViewFile<S>,
    /// Element to the chunks that hold it, read from the boxes on first use.
    index: OnceLock<HashMap<ElementId, Vec<u32>>>,
}

fn failed(e: Error) -> SourceError {
    match e {
        Error::Io(e) => SourceError::Io(e.to_string()),
        e => SourceError::Damaged(e.to_string()),
    }
}

fn bounds(scene: &Scene) -> Aabb {
    let mut b = Aabb::EMPTY;
    scene
        .boxes()
        .iter()
        .filter(|x| !x.is_empty())
        .for_each(|x| b.union(x));
    b
}

fn part_of(scene: Scene, stamp: u64, held: Held) -> Part {
    // one entry per element: its bodies and placements share a box
    let mut boxes: BTreeMap<ElementId, Aabb> = BTreeMap::new();
    let mut add = |e: ElementId, b: &Aabb| {
        if !b.is_empty() {
            boxes.entry(e).or_insert(Aabb::EMPTY).union(b);
        }
    };
    for (m, b) in scene.meshes.iter().zip(scene.boxes()) {
        add(m.element, b);
    }
    for g in &scene.instanced {
        for i in g.inst.iter() {
            add(i.element, &g.world_bounds(i));
        }
    }
    let elements = boxes.into_iter().collect();
    Part {
        stamp,
        meshes: scene.meshes,
        instanced: scene.instanced,
        cats: scene.cats,
        elements,
        held,
    }
}

impl<S: ReadAt + Send + Sync> ViewSource<S> {
    pub fn new(file: ViewFile<S>) -> Self {
        Self {
            file,
            index: OnceLock::new(),
        }
    }

    fn chunks(&self) -> u32 {
        self.file.chunks.len() as u32
    }

    fn index(&self) -> &HashMap<ElementId, Vec<u32>> {
        self.index.get_or_init(|| {
            let mut out: HashMap<ElementId, Vec<u32>> = HashMap::new();
            // a chunk whose boxes cannot be read names no element; loading it says why
            for c in 0..self.chunks() {
                for (_, m) in self.file.boxes(c as usize).unwrap_or_default() {
                    let at = out.entry(m.element).or_default();
                    if at.last() != Some(&c) {
                        at.push(c);
                    }
                }
            }
            out
        })
    }

    fn info_of(&self, id: PartId) -> Option<PartInfo> {
        let n = self.chunks();
        if id == PINNED {
            let base = self.file.base();
            return Some(PartInfo {
                id,
                bounds: bounds(&base),
                elements: base.meshes.len() as u32,
                triangles: base.triangle_count() as u64,
                vertices: base.triangle_count() as u64 * 3,
                bytes: base.triangle_count() as u64 * 36,
                overview: true,
                pinned: true,
                ..PartInfo::default()
            });
        }
        let k = id.0 - 1;
        let boxes = k < n;
        let c = self
            .file
            .chunks
            .get((if boxes { k } else { k.checked_sub(n)? }) as usize)?;
        let items = u64::from(c.items);
        let triangles = if boxes { items * 12 } else { u64::from(c.tris) };
        Some(PartInfo {
            id,
            bounds: c.bounds,
            elements: c.items,
            triangles,
            vertices: triangles * 3,
            instances: if boxes { 0 } else { items },
            bytes: if boxes {
                triangles * 36 + items * 96
            } else {
                c.bytes()
            },
            stamp: c.stamp(),
            error: if boxes {
                (c.bounds.max - c.bounds.min).length()
            } else {
                0.0
            },
            overview: boxes,
            stand_in: (!boxes).then(|| PartId(k - n + 1)),
            pinned: false,
        })
    }

    fn read(&self, id: PartId) -> Result<Scene, SourceError> {
        if id == PINNED {
            return Ok(self.file.base());
        }
        let n = self.chunks();
        let k = id.0 - 1;
        if k < n {
            let boxes = self.file.boxes(k as usize).map_err(failed)?;
            let (cats, meshes): (Vec<u8>, Vec<_>) = boxes.into_iter().unzip();
            Ok(Scene::shared(meshes).with_cats(cats))
        } else {
            self.file.part((k - n) as usize).map_err(failed)
        }
    }
}

impl<S: ReadAt + Send + Sync> SceneSource for ViewSource<S> {
    fn info(&self) -> Result<SourceInfo, SourceError> {
        let mut all = bounds(&self.file.base());
        for c in &self.file.chunks {
            all.union(&c.bounds);
        }
        Ok(SourceInfo {
            origin: [0.0; 3],
            bounds: all,
            elements: self.index().len() as u64,
        })
    }

    // a view file never changes under its source, so the revision stays 0
    fn parts(&self) -> Result<Vec<PartInfo>, SourceError> {
        Ok((0..=2 * self.chunks())
            .filter_map(|i| self.info_of(PartId(i)))
            .collect())
    }

    fn load(
        &self,
        wants: &[Want],
        budget: &Budget,
        sink: &mut dyn FnMut(PartId, Result<Part, SourceError>),
    ) {
        let mut order: Vec<&Want> = wants.iter().collect();
        order.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        for w in order {
            let part = (|| {
                if w.cancel.is_cancelled() {
                    return Err(SourceError::Cancelled);
                }
                let info = self.info_of(w.part).ok_or(SourceError::NotFound)?;
                let need = info.bytes;
                let held = budget.try_hold(need).ok_or(SourceError::OverBudget {
                    need,
                    free: budget.limit().saturating_sub(budget.used()),
                })?;
                Ok(part_of(self.read(w.part)?, info.stamp, held))
            })();
            sink(w.part, part);
        }
    }

    fn parts_of(&self, element: ElementId) -> Result<Vec<PartId>, SourceError> {
        let n = self.chunks();
        let mut out: Vec<PartId> = self
            .index()
            .get(&element)
            .into_iter()
            .flatten()
            .map(|c| PartId(1 + n + c))
            .collect();
        if self.file.base().meshes.iter().any(|m| m.element == element) {
            out.push(PINNED);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::viewfile::encode;
    use std::sync::Arc;

    fn tri(element: u32, x: f32) -> Arc<SceneMesh> {
        Arc::new(SceneMesh {
            element,
            tag: 0,
            positions: vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 1.0]],
            triangles: vec![[0, 1, 2]],
        })
    }

    fn source(bytes: Vec<u8>) -> ViewSource<Vec<u8>> {
        ViewSource::new(ViewFile::open(bytes, Some(9)).unwrap())
    }

    fn all(
        s: &ViewSource<Vec<u8>>,
        budget: &Budget,
        wants: &[Want],
    ) -> Vec<(PartId, Result<Part, SourceError>)> {
        let mut out = vec![];
        s.load(wants, budget, &mut |id, p| out.push((id, p)));
        out
    }

    #[test]
    fn every_part_loads_and_the_full_one_replaces_its_boxes() {
        let s = source(encode(&Scene::shared(vec![tri(1, 0.0), tri(2, 500.0)]), 9));
        let parts = s.parts().unwrap();
        assert_eq!(parts.len(), 5);
        assert!(parts[0].pinned && parts[0].stand_in.is_none());
        for p in parts.iter().filter(|p| !p.overview) {
            assert!(parts.iter().any(|o| o.overview
                && !o.pinned
                && Some(o.id) == p.stand_in
                && o.bounds == p.bounds));
        }
        let budget = Budget::new(1 << 20);
        let wants: Vec<Want> = parts
            .iter()
            .map(|p| Want {
                part: p.id,
                ..Want::default()
            })
            .collect();
        let got = all(&s, &budget, &wants);
        assert_eq!(got.len(), 5);
        assert!(budget.used() > 0);
        let full = s.parts_of(2).unwrap();
        assert_eq!(full.len(), 1);
        let part = got
            .iter()
            .find(|g| g.0 == full[0])
            .unwrap()
            .1
            .as_ref()
            .unwrap();
        assert_eq!((part.elements.len(), part.elements[0].0), (1, 2));
        assert_eq!(
            part.stamp,
            parts.iter().find(|p| p.id == full[0]).unwrap().stamp
        );
        drop(got);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn what_cannot_be_given_says_why_and_the_rest_still_comes() {
        let mut bytes = encode(&Scene::shared(vec![tri(1, 0.0)]), 9);
        // the first section after the header is the chunk geometry
        bytes[70] ^= 1;
        let s = source(bytes);
        let parts = s.parts().unwrap();
        let stop = Cancel::new();
        stop.cancel();
        let wants = [
            Want {
                part: parts[2].id,
                priority: 2.0,
                ..Want::default()
            },
            Want {
                part: parts[1].id,
                priority: 1.0,
                ..Want::default()
            },
            Want {
                part: parts[1].id,
                cancel: stop,
                ..Want::default()
            },
            Want {
                part: PartId(77),
                priority: -1.0,
                ..Want::default()
            },
        ];
        let got = all(&s, &Budget::new(1 << 20), &wants);
        assert!(matches!(got[0].1, Err(SourceError::Damaged(_))));
        assert!(got[1].1.is_ok());
        assert!(matches!(got[2].1, Err(SourceError::Cancelled)));
        assert!(matches!(got[3].1, Err(SourceError::NotFound)));
        let tight = all(&s, &Budget::new(1), &wants[1..2]);
        assert!(matches!(tight[0].1, Err(SourceError::OverBudget { .. })));
        assert!(matches!(
            s.exact(1, &Cancel::new()),
            Err(SourceError::Unsupported)
        ));
    }

    /// Everything the camera needs, loaded the way the window does it.
    fn paged(s: &ViewSource<Vec<u8>>, cam: &crate::OrbitCamera) -> Scene {
        let mut pager = crate::Pager::new(s.parts().unwrap(), 1 << 30);
        let view = crate::PagingView {
            view_proj: cam.view_proj(1.0),
            eye: cam.eye(),
            size_px: (4000, 4000),
            tolerance_px: 0.01,
            hidden: None,
        };
        for _ in 0..8 {
            let wants = pager.plan(&view, &[]).wants;
            s.load(&wants, &Budget::new(1 << 30), &mut |id, p| {
                pager.loaded(id, p.unwrap())
            });
        }
        pager.scene()
    }

    /// Slabs in a row and the ribbon of an axis beside them.
    fn model(axis: bool) -> Scene {
        let slab = |element: u32, tag: u32, x: f32, w: f32| SceneMesh {
            element,
            tag,
            positions: vec![
                [x, 0.0, 0.0],
                [x + w, 0.0, 0.0],
                [x + w, 4.0, 0.0],
                [x, 4.0, 0.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let mut all: Vec<SceneMesh> = (0..8).map(|e| slab(e, 11, 3.0 * e as f32, 2.0)).collect();
        if axis {
            all.push(slab(8, ddc_render::scene::TAG_AXIS_LINE, -1.0, 0.06));
        }
        Scene::new(all)
    }

    fn framed(scene: &Scene) -> crate::OrbitCamera {
        let mut cam = crate::OrbitCamera::default();
        cam.fit(&scene.bounds.unwrap(), 1.0);
        cam
    }

    #[test]
    fn a_paged_scene_has_the_axes_the_exact_one_has_and_no_others() {
        for on in [false, true] {
            let full = model(on);
            let shown = paged(&source(encode(&full, 9)), &framed(&full));
            let axes = |s: &Scene| {
                s.meshes
                    .iter()
                    .filter(|m| ddc_render::scene::is_datum(m.tag))
                    .map(|m| (m.element, m.tag))
                    .collect::<Vec<_>>()
            };
            assert_eq!(axes(&shown), axes(&full), "axes on: {on}");
            assert!(shown.cut_lines.is_empty());
        }
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn the_paged_picture_is_the_exact_one() {
        use ddc_render::headless::{render_rgba, Look};
        let full = model(true);
        let cam = framed(&full);
        let shown = paged(&source(encode(&full, 9)), &cam);
        let size = (320, 320);
        let Some(exact) =
            ddc_render::test_env::gpu_or_skip(render_rgba(&full, &cam, size, &Look::default()))
        else {
            return;
        };
        let got = render_rgba(&shown, &cam, size, &Look::default()).unwrap();
        // the file holds quantised positions: an edge may move by a pixel
        let off = exact
            .rgba
            .chunks(4)
            .zip(got.rgba.chunks(4))
            .filter(|(a, b)| a.iter().zip(*b).any(|(&a, &b)| a.abs_diff(b) > 8))
            .count();
        assert!(
            off * 200 < (size.0 * size.1) as usize,
            "{off} pixels differ"
        );
    }
}
