// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A cached opening too large to hold whole: the picture is paged out of its view file while the
//! model is only looked at. The first edit, tool or other view composes the exact scene as always.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ddc_render::camera::OrbitCamera;
use ddc_render::viewfile::{FileSource, ViewFile};
use ddc_render::Scene;
use ddc_view::{
    Aabb, Budget, Cancel, Loader, Pager, PagingView, PartId, SceneSource, ViewSource, Want,
};
use web_time::Instant;

use super::viewcache::{self, Stamp};
use crate::edit3d::pick::Target;
use crate::editor::Sel;
use crate::jobs::JobView;

/// View files above this are paged.
pub const PAGE_ABOVE: u64 = 256 << 20;
/// What the loaded parts may take, RAM and GPU together.
const BUDGET: u64 = 1536 << 20;
/// Selected elements kept exact; a larger selection keeps its first ones.
const SELECTED: u32 = 4096;
const STAGES: &[&str] = &["job.stage.read"];

pub struct Paged {
    source: Arc<dyn SceneSource>,
    pager: Pager,
    loader: Loader,
    pub stamp: Stamp,
    pub targets: Vec<Target>,
    elements: HashMap<PartId, u32>,
    selected: (Vec<(u32, u32)>, Vec<PartId>),
    started: Instant,
    resident: usize,
    wanted: usize,
    simplified: u64,
    stopped: bool,
    /// Of the whole model, so that the camera is fitted before the parts are there.
    all: Aabb,
}

/// Wants still queued are not read for a picture nobody shows.
impl Drop for Paged {
    fn drop(&mut self) {
        self.pager.cancel();
    }
}

impl Paged {
    /// The view file at `path` with its datums loaded, the rest on its way; `None` when it cannot be read.
    pub fn open(path: &Path, key: u64, stamp: Stamp) -> Option<(Self, Scene, HashMap<u32, Sel>)> {
        let file = ViewFile::open(FileSource::open(path).ok()?, Some(key)).ok()?;
        let (targets, sels) = viewcache::read_extra(&file.extra().ok()?)?;
        let source = Arc::new(ViewSource::new(file));
        let parts = source.parts().ok()?;
        let pinned: Vec<Want> = parts
            .iter()
            .filter(|p| p.pinned)
            .map(|p| Want {
                part: p.id,
                priority: 0.0,
                cancel: Cancel::new(),
            })
            .collect();
        let mut all = Aabb::EMPTY;
        parts
            .iter()
            .filter(|p| !p.bounds.is_empty())
            .for_each(|p| all.union(&p.bounds));
        let elements = parts.iter().map(|p| (p.id, p.elements)).collect();
        let mut pager = Pager::new(parts, BUDGET);
        source.load(&pinned, &Budget::new(BUDGET), &mut |id, r| match r {
            Ok(part) => pager.loaded(id, part),
            Err(e) => pager.failed(id, &e),
        });
        // the element index reads every box list: ready before the first selection asks for it
        let index = source.clone();
        std::thread::spawn(move || index.parts_of(0));
        let loader = Loader::new(source.clone(), BUDGET);
        let mut paged = Self {
            source,
            pager,
            loader,
            stamp,
            targets,
            elements,
            selected: Default::default(),
            started: Instant::now(),
            resident: 0,
            wanted: 0,
            simplified: 0,
            stopped: false,
            all,
        };
        let scene = paged.step(&OrbitCamera::default(), &[], true)?;
        Some((paged, scene, sels))
    }

    /// Widens `bounds` to the whole model: the camera is not fitted to the parts that happen to be in.
    pub fn cover(&self, bounds: &mut Option<Aabb>) {
        bounds.get_or_insert(self.all).union(&self.all);
    }

    /// Asks for what the camera and the selection need, takes what arrived; the scene when it
    /// changed, or when `again` asks for it.
    pub fn step(
        &mut self,
        cam: &OrbitCamera,
        selected: &[(u32, u32)],
        again: bool,
    ) -> Option<Scene> {
        if self.selected.0 != selected {
            let elements = selected
                .iter()
                .flat_map(|&(a, b)| a..b)
                .take(SELECTED as usize);
            let mut parts: Vec<PartId> = elements
                .flat_map(|e| self.source.parts_of(e).unwrap_or_default())
                .collect();
            parts.sort();
            parts.dedup();
            self.selected = (selected.to_vec(), parts);
        }
        self.loader.pump(&mut self.pager);
        // wider than any window: what is just outside the picture is ready when the camera turns
        let view = PagingView {
            view_proj: cam.view_proj(2.4),
            eye: cam.eye(),
            size_px: (2400, 1000),
            tolerance_px: 2.0,
            hidden: None,
        };
        let plan = self.pager.plan(&view, &self.selected.1);
        if self.stopped {
            self.pager.cancel();
        } else {
            self.loader.ask(plan.wants);
        }
        (self.resident, self.wanted) = (plan.resident, plan.wanted);
        self.simplified = plan
            .simplified
            .iter()
            .map(|id| u64::from(self.elements.get(id).copied().unwrap_or(0)))
            .sum();
        (plan.changed || again).then(|| {
            let mut scene = self.pager.scene();
            scene.bounds = Some(self.all);
            scene
        })
    }

    /// Elements drawn as stand-ins: what would be measured on them is not exact.
    pub fn simplified(&self) -> u64 {
        self.simplified
    }

    pub fn loading(&self) -> bool {
        !self.stopped && self.pager.busy()
    }

    /// Loading stops where it is; the stand-ins stay and stay marked.
    pub fn cancel(&mut self) {
        self.stopped = true;
        self.pager.cancel();
    }

    /// The row of the task list while parts are still on their way.
    pub fn view(&self) -> Option<JobView> {
        self.loading().then(|| JobView {
            size: None,
            detail: String::new(),
            bytes: false,
            title: "job.title.open",
            stage: STAGES[0],
            stages: STAGES,
            fraction: self.resident as f32 / self.wanted.max(1) as f32,
            indeterminate: false,
            elapsed: self.started.elapsed().as_secs_f64(),
            eta: None,
            counts: (self.resident as u64, self.wanted as u64),
            cancelling: false,
            cancellable: true,
            file: None,
            end: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_render::SceneMesh;

    #[test]
    fn a_view_file_pages_in_and_can_be_stopped() {
        let tri = |element, x: f32| SceneMesh {
            element,
            tag: 0,
            positions: vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 1.0]],
            triangles: vec![[0, 1, 2]],
        };
        let scene = Scene::new(vec![tri(1, 0.0), tri(2, 100.0)]);
        let path = std::env::temp_dir().join(format!("ddc-paged-{}.view", std::process::id()));
        std::fs::write(
            &path,
            ddc_render::viewfile::encode_extra(&scene, 7, &[0; 4]),
        )
        .expect("write");
        let stamp = (0, 0, 0, false, false, 0);
        let (mut p, first, _) = Paged::open(&path, 7, stamp).expect("open");
        assert!(
            first.meshes.is_empty() && p.loading(),
            "nothing was read on this thread"
        );
        let mut cam = OrbitCamera::default();
        cam.fit(&first.bounds.expect("bounds"), 2.4);
        let mut last = first;
        for _ in 0..500 {
            last = p.step(&cam, &[(1, 3)], false).unwrap_or(last);
            if !p.loading() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(last.meshes.len(), 2);
        assert_eq!(
            (p.simplified(), p.loading()),
            (0, false),
            "the selection is exact"
        );
        p.cancel();
        assert!(p.view().is_none());
        let _ = std::fs::remove_file(path);
    }
}
