// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A cached opening too large to hold whole: the picture is paged out of its view file while the
//! model is only looked at. The first edit, tool or other view composes the exact scene as always.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ddc_render::camera::OrbitCamera;
use ddc_render::viewfile::{FileSource, ViewFile};
use ddc_render::Clip;
use ddc_render::Scene;
use ddc_view::{
    Aabb, Budget, Cancel, Loader, Overlay, Pager, PagingView, PartId, Renumbered, SceneSource,
    ViewSource, Want,
};
use web_time::Instant;

use super::viewcache::{self, Stamp, Warm, Warmed};
use crate::edit3d::pick::Target;
use crate::edit3d::{scene3d, scene3d::Cache};
use crate::editor::{Editor, Sel};
use crate::jobs::JobView;

/// View files above this are paged.
pub const PAGE_ABOVE: u64 = 256 << 20;
/// What the loaded parts may take, RAM and GPU together.
const BUDGET: u64 = 1536 << 20;
/// Selected elements kept exact; a larger selection keeps its first ones.
const SELECTED: u32 = 4096;
const STAGES: &[&str] = &["job.stage.read"];

/// Memory the composed model and its caches take per triangle, for the check before the build.
const EXACT_BYTES: u64 = 200;

/// The same element in the numbers of the file and of a composed scene.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Sel(Sel),
    Body(Target),
}

/// What a frame of the build behind the pages brought in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// The composed model, as the pages show it.
    Same,
    /// The same, and the model has moved since: what changed is still to be composed.
    Moved,
    /// A later state than the pages show: they cannot carry it, the scene is composed whole.
    Other,
}

pub struct Paged {
    /// The composed model is being built behind the picture.
    pub(crate) warm: Option<Warm>,
    /// The composed model: edits are the difference from it, drawn over the pages.
    base: Option<Scene>,
    overlay: Overlay,
    /// How the file numbers the elements that are not provider bodies.
    sels: HashMap<u32, Sel>,
    /// Memory the composed model needs, when this computer has not enough free.
    pub view_only: Option<u64>,
    /// The model moved and what changed is not composed yet.
    pub stale: bool,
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
    pub fn open(
        path: &Path,
        key: u64,
        stamp: Stamp,
        head: u64,
    ) -> Option<(Self, Scene, HashMap<u32, Sel>)> {
        let file = ViewFile::open(FileSource::open(path).ok()?, Some(key)).ok()?;
        let (targets, sels) = viewcache::read_extra(&file.extra().ok()?)?;
        let need = file.triangles().saturating_mul(EXACT_BYTES);
        // half of what is free stays for the rest: never swap the computer to death
        let fits = crate::gfx_ui::free_ram().is_none_or(|free| need <= free / 2);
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
        // without the thread the first selection reads the lists itself
        let _ = crate::jobs::spawn_guarded("paged-element-index", move || { index.parts_of(0); }, |_| {});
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
            warm: fits.then(|| Warm::base(stamp, head)),
            base: None,
            overlay: Overlay::default(),
            sels: sels.clone(),
            view_only: (!fits).then_some(need),
            stale: false,
        };
        let scene = paged.step(&OrbitCamera::default(), &[], &Clip::default(), true)?;
        Some((paged, scene, sels))
    }

    /// The composed model is in: edits and tools work on it.
    pub fn exact(&self) -> bool {
        self.base.is_some()
    }

    /// One frame of the build behind the picture.
    pub fn warm_step(&mut self, ed: &mut Editor, cache: &mut Cache) -> Option<Came> {
        // edits are found as the difference from the base, so it must be the state of the pages
        let other = self.warm.as_ref()?.other_state();
        let (scene, targets, came) = match viewcache::warm(&mut self.warm, ed, cache, false) {
            Warmed::Show { scene, targets } => (scene, targets, Came::Same),
            Warmed::Compose { scene, targets } => (scene, targets, Came::Moved),
            _ => return None,
        };
        if other {
            return Some(Came::Other);
        }
        self.adopt(ed, scene, targets);
        Some(came)
    }

    /// From here the pages answer in the numbers of the composed model.
    fn adopt(&mut self, ed: &Editor, scene: Scene, targets: Vec<Target>) {
        let key =
            |e: u32, targets: &[Target], sel: Option<Sel>| match scene3d::target_of(e, targets) {
                Some(t) => t.map(Key::Body),
                None => sel.map(Key::Sel),
            };
        let drawn = scene.meshes.iter().map(|m| m.element).chain(
            scene
                .instanced
                .iter()
                .flat_map(|g| g.inst.iter().map(|i| i.element)),
        );
        let new: HashMap<Key, u32> = drawn
            .filter_map(|e| Some((key(e, &targets, ed.sel_of_element(e))?, e)))
            .collect();
        // the elements the file knows by name move to their new numbers or are gone; the rest
        // (masses, terrain: numbered by the model itself) keep theirs
        let sels = self.sels.iter().map(|(&e, &s)| (e, Key::Sel(s)));
        let bodies = self
            .targets
            .iter()
            .enumerate()
            .map(|(i, &t)| (crate::scene_ids::EXT_BASE + i as u32, Key::Body(t)));
        let (mut map, mut gone) = (HashMap::new(), std::collections::HashSet::new());
        for (e, k) in sels.chain(bodies) {
            match new.get(&k) {
                Some(&n) => {
                    map.insert(e, n);
                }
                None => {
                    gone.insert(e);
                }
            }
        }
        let source: Arc<dyn SceneSource> =
            Arc::new(Renumbered::new(self.source.clone(), map, gone));
        if let Ok(parts) = source.parts() {
            // the old loader's answers are lost with it: ask again, after a Cancel too, since
            // what stays resident has the old numbers
            self.pager.cancel();
            self.stopped = false;
            self.pager.set_parts(parts);
            self.loader = Loader::new(source.clone(), BUDGET);
            self.source = source;
            self.selected = Default::default();
        }
        self.targets = targets;
        self.base = Some(scene);
    }

    /// The model was composed again after an edit: the changed elements are drawn over the pages.
    pub fn follow(&mut self, now: &Scene, targets: Vec<Target>) {
        if let Some(base) = &self.base {
            self.overlay.follow(base, now);
            self.targets = targets;
        }
    }

    fn building(&self) -> bool {
        self.warm
            .as_ref()
            .is_some_and(|w| w.asked() || w.view().is_some())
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
        cut: &Clip,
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
        let held = self.overlay.bytes();
        self.pager.set_limit(BUDGET.saturating_sub(held));
        let planes: Vec<_> = cut.half_spaces().collect();
        let mut wanted = self.pager.cut_by(&planes, BUDGET / 4);
        wanted.extend_from_slice(&self.selected.1);
        wanted.sort();
        wanted.dedup();
        let plan = self.pager.plan(&view, &wanted);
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
            let mut scene = self.overlay.apply(self.pager.scene());
            scene.bounds = Some(self.all);
            scene
        })
    }

    /// Elements drawn as stand-ins: what would be measured on them is not exact.
    pub fn simplified(&self) -> u64 {
        self.simplified
    }

    pub fn loading(&self) -> bool {
        self.building() || (!self.stopped && self.pager.busy())
    }

    /// Loading stops where it is; the stand-ins stay and stay marked.
    pub fn cancel(&mut self) {
        // the build and the pages are stopped one at a time: the first Cancel names a running build
        if let Some(w) = self.warm.as_ref().filter(|w| w.view().is_some()) {
            w.cancel();
            return;
        }
        self.stopped = true;
        self.pager.cancel();
    }

    /// The row of the task list while parts are still on their way.
    pub fn view(&self) -> Option<JobView> {
        if let Some(job) = self.warm.as_ref().and_then(|w| w.view()) {
            return Some(job);
        }
        // a build not started yet has no row of its own, and Cancel cannot name it
        (!self.stopped && self.pager.busy()).then(|| JobView {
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

    /// Pages of two triangles, their loads asked for and not taken; then the composed model comes.
    fn adopted(name: &str, stopped: bool) {
        let tri = |element, x: f32| SceneMesh {
            element,
            tag: 0,
            positions: vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 1.0]],
            triangles: vec![[0, 1, 2]],
        };
        let scene = Scene::new(vec![tri(1, 0.0), tri(2, 100.0)]);
        let path = std::env::temp_dir().join(format!("ddc-{name}-{}.view", std::process::id()));
        std::fs::write(&path, ddc_render::viewfile::encode_extra(&scene, 7, &[0; 8])).expect("write");
        let stamp = (0, 0, 0, false, false, false, 0);
        let (mut p, first, _) = Paged::open(&path, 7, stamp, 0).expect("open");
        assert!(p.pager.busy(), "nothing left to lose");
        p.warm = None;
        if stopped {
            p.cancel();
        }
        p.adopt(&Editor::new_in_memory().expect("editor"), Scene::default(), Vec::new());
        let mut cam = OrbitCamera::default();
        cam.fit(&first.bounds.expect("bounds"), 2.4);
        let mut last = first;
        for _ in 0..500 {
            last = p.step(&cam, &[(1, 3)], &Clip::default(), false).unwrap_or(last);
            if !p.pager.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((p.pager.busy(), p.simplified()), (false, 0), "parts stuck");
        assert_eq!(last.meshes.len(), 2);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn paged_parts_asked_before_the_model_came_still_arrive() {
        adopted("paged-pending", false);
    }

    #[test]
    fn paged_the_model_after_a_cancel_loads_the_parts_again() {
        adopted("paged-stopped", true);
    }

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
            ddc_render::viewfile::encode_extra(&scene, 7, &[0; 8]),
        )
        .expect("write");
        let stamp = (0, 0, 0, false, false, false, 0);
        let (mut p, first, _) = Paged::open(&path, 7, stamp, 0).expect("open");
        assert!(
            first.meshes.is_empty() && p.pager.busy(),
            "nothing was read on this thread"
        );
        let mut cam = OrbitCamera::default();
        cam.fit(&first.bounds.expect("bounds"), 2.4);
        let mut last = first;
        for _ in 0..500 {
            last = p
                .step(&cam, &[(1, 3)], &Clip::default(), false)
                .unwrap_or(last);
            if !p.pager.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(last.meshes.len(), 2);
        assert_eq!(
            (p.simplified(), p.pager.busy()),
            (0, false),
            "the selection is exact"
        );
        p.cancel();
        assert!(p.view().is_none());
        let _ = std::fs::remove_file(path);
    }
}
