// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point cloud references saved with the project: written into the model whenever they change,
//! read back (and the files read again) when a project comes in. Nothing of one project's clouds,
//! deviation colors or running reads follows into another project.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_io::pointcloud::PointCloudRef;

use super::{load, next_rev, set_floor_pick, with, Data, Entry, Shared};
use crate::editor::OpFn;
use crate::jobs::{Job, Poll};
use crate::shell::EditorApp;

/// Result of reading the stored clouds on open, one per reference in order.
pub(super) type Restored = Vec<Result<Arc<Data>, String>>;

/// Once per frame: binds the clouds to the model in the editor, lands the reading of the stored
/// clouds and stores the references when they changed. `true` while the stored clouds are read.
pub fn frame(a: &mut EditorApp) -> bool {
    let id = a.ed.project_id();
    let bound = with(|s| s.bound);
    if bound != Some(id) {
        switch(a, id, bound.is_none());
    }
    poll(a);
    follow_undo(a);
    write(a);
    a.pointcloud.restore.is_some()
}

/// Every reference as stored, sorted: the same set in another order is no change.
pub(super) fn keys(s: &Shared) -> Vec<String> {
    let mut k: Vec<String> = all(s)
        .filter_map(|r| serde_json::to_string(r).ok())
        .collect();
    k.sort();
    k
}

fn all(s: &Shared) -> impl Iterator<Item = &PointCloudRef> {
    s.clouds.iter().map(|e| &e.r).chain(s.missing.iter())
}

fn stored(m: &ddc_model::Model) -> Result<Vec<PointCloudRef>, String> {
    match m.pointclouds_json().map_err(|e| e.to_string())? {
        Some(j) => serde_json::from_str(&j).map_err(|e| e.to_string()),
        None => Ok(vec![]),
    }
}

/// A stored path; a relative one is found next to the project file.
fn resolve(path: &str, project: Option<&Path>) -> PathBuf {
    let p = PathBuf::from(path);
    match project.and_then(Path::parent) {
        Some(dir) if p.is_relative() => dir.join(p),
        _ => p,
    }
}

/// A real open, new or close (never an assistant's copy): the clouds of the project before are
/// let go now and freed off the window's thread. Readers that still hold one keep it.
pub fn project_changed(a: &mut EditorApp) {
    let id = a.ed.project_id();
    let bound = with(|s| s.bound);
    if bound != Some(id) {
        switch(a, id, bound.is_none());
    }
    let old = with(|s| std::mem::take(&mut s.parked));
    #[cfg(not(target_arch = "wasm32"))]
    let _ = crate::jobs::spawn_or_later("drop-old-project", move || drop(old), |_| {});
    #[cfg(target_arch = "wasm32")]
    drop(old);
}

fn switch(a: &mut EditorApp, id: u64, first: bool) {
    let (seen, json) = (a.ed.cache_key(), a.ed.model.pointclouds_json().ok().flatten());
    with(|s| (s.seen, s.stored) = (seen, json.clone()));
    let refs = stored(&a.ed.model).unwrap_or_else(|e| {
        eprintln!("point clouds: stored references not read: {e}");
        vec![]
    });
    let mut want: Vec<String> = refs
        .iter()
        .filter_map(|r| serde_json::to_string(r).ok())
        .collect();
    want.sort();
    // the same references in another model (an assistant's copy, an undo point): the clouds
    // stay; deviation colors only while the project file is the same one
    let at = a.ed.project.path().map(Path::to_path_buf);
    let same = !first && with(|s| keys(s) == want);
    if same {
        with(|s| {
            if s.at != at {
                s.heat = None;
                s.ai_before.clear();
                s.at = at;
                s.rev = next_rev();
            }
            if !want.is_empty() {
                s.parked.clear();
            }
            s.bound = Some(id);
            s.written = Some(want);
        });
        return;
    }
    let ui = &mut a.pointcloud;
    // reads and measurements started for the old project never land in this one
    if let Some((_, j)) = ui.job.take() {
        j.cancel();
    }
    if let Some(j) = ui.measure.take() {
        j.cancel();
    }
    if let Some(j) = ui.restore.take() {
        j.cancel();
    }
    ui.msg = None;
    let unread = with(|s| {
        // the first model keeps clouds added before it (picture runs); another one starts empty
        if !first {
            // through a model without clouds (a copy from before them) the parked ones are kept
            let mut parked = std::mem::take(&mut s.clouds);
            if parked.is_empty() {
                parked = std::mem::take(&mut s.parked);
            }
            let budget = s.budget;
            *s = Shared {
                budget,
                parked,
                ..super::init()
            };
            (s.seen, s.stored) = (seen, json);
            set_floor_pick(false);
        }
        s.bound = Some(id);
        s.at = at;
        // a file still held from a model swapped out just before is not read again
        for r in &refs {
            match s.parked.iter().find(|e| e.r.path == r.path) {
                Some(e) => {
                    let data = e.data.clone();
                    s.clouds.push(Entry { r: r.clone(), data });
                }
                None => s.missing.push(r.clone()),
            }
        }
        if !refs.is_empty() {
            s.parked.clear();
        }
        s.written = Some(keys(s));
        s.rev = next_rev();
        s.missing.clone()
    });
    read(a, unread);
}

/// Reads the files of `unread` (the references listed as not read) off the window's thread.
pub(super) fn read(a: &mut EditorApp, unread: Vec<PointCloudRef>) {
    if unread.is_empty() {
        return;
    }
    let project = a.ed.project.path().map(Path::to_path_buf);
    let paths: Vec<PathBuf> = unread
        .iter()
        .map(|r| resolve(&r.path, project.as_deref()))
        .collect();
    a.pointcloud.restore = Some(Job::spawn("job.title.pointcloud", move |ctl| {
        let mut out: Restored = Vec::with_capacity(paths.len());
        for p in &paths {
            if ctl.is_cancelled() {
                return Err(crate::jobs::CANCELLED.into());
            }
            out.push(load(p, ctl).map(|e| e.data));
        }
        Ok(out)
    }));
    a.ed.status = Some(a.sh.cat.t("pointcloud.restore_started"));
}

fn poll(a: &mut EditorApp) {
    let Some(job) = a.pointcloud.restore.as_mut() else {
        return;
    };
    let done = match job.poll() {
        Poll::Running => return,
        Poll::Done(list) => list,
        Poll::Failed(e) => {
            // the references stay as they are, listed as not read
            a.pointcloud.restore = None;
            a.pointcloud.msg = Some(e);
            return;
        }
        Poll::Cancelled => {
            a.pointcloud.restore = None;
            a.pointcloud.msg = Some(a.sh.cat.t("pointcloud.cancelled"));
            return;
        }
    };
    a.pointcloud.restore = None;
    let notes = with(|s| land(s, done));
    crate::far_note::arrived(a);
    if !notes.is_empty() {
        let cat = &a.sh.cat;
        let text: Vec<String> = notes
            .iter()
            .map(|(name, why)| cat.tf("pointcloud.not_read", &[("name", name), ("why", why)]))
            .collect();
        a.pointcloud.msg = Some(text.join("\n"));
    }
}

/// The read clouds join the list in their stored order; the rest stay listed as not read.
fn land(s: &mut Shared, list: Restored) -> Vec<(String, String)> {
    let pending = std::mem::take(&mut s.missing);
    let mut notes = vec![];
    let mut list = list.into_iter();
    for r in pending {
        match list.next() {
            Some(Ok(data)) => s.clouds.push(Entry { r, data }),
            Some(Err(why)) => {
                notes.push((r.name.clone(), why));
                s.missing.push(r);
            }
            None => s.missing.push(r),
        }
    }
    s.rev = next_rev();
    notes
}

/// Undo and redo change the stored list under the window: the clouds follow it.
fn follow_undo(a: &mut EditorApp) {
    let at = a.ed.cache_key();
    if with(|s| std::mem::replace(&mut s.seen, at) == at) {
        return;
    }
    let json = a.ed.model.pointclouds_json().ok().flatten();
    if with(|s| std::mem::replace(&mut s.stored, json.clone()) == json) {
        return;
    }
    let Ok(refs) = stored(&a.ed.model) else {
        return;
    };
    let want: Vec<String> = refs.iter().filter_map(|r| serde_json::to_string(r).ok()).collect();
    if with(|s| placed(&keys(s)) != placed(&want)) {
        adopt(a, refs, want);
    }
}

/// The clouds of `refs`; one still loaded keeps its points and the way it is shown, one taken
/// out before is read from its file again.
fn adopt(a: &mut EditorApp, refs: Vec<PointCloudRef>, mut want: Vec<String>) {
    if let Some(j) = a.pointcloud.restore.take() {
        j.cancel();
    }
    want.sort();
    let unread = with(|s| {
        let mut have = std::mem::take(&mut s.clouds);
        s.missing.clear();
        for mut r in refs {
            match have.iter().position(|e| e.r.path == r.path) {
                Some(i) => {
                    let e = have.remove(i);
                    (r.visible, r.color, r.point_px) = (e.r.visible, e.r.color, e.r.point_px);
                    s.clouds.push(Entry { r, data: e.data });
                }
                None => s.missing.push(r),
            }
        }
        // as the model holds it: a newer way of showing is written after, with no step
        s.written = Some(want);
        s.rev = next_rev();
        s.missing.clone()
    });
    read(a, unread);
}

/// What undo covers of stored references: the file, its name and where it is put. Visibility,
/// colors and point size are how it is shown.
fn placed(keys: &[String]) -> Vec<String> {
    let mut k: Vec<String> = keys
        .iter()
        .filter_map(|j| serde_json::from_str::<PointCloudRef>(j).ok())
        .map(|r| PointCloudRef { visible: true, color: Default::default(), point_px: 2.0, ..r })
        .filter_map(|r| serde_json::to_string(&r).ok())
        .collect();
    k.sort();
    k
}

/// Stores the references when they differ from what the model holds; the project then has
/// unsaved changes, and the autosave snapshot carries them. Adding, removing and placing a cloud
/// are one undo step each.
fn write(a: &mut EditorApp) {
    if crate::ai::apply_job::away() {
        return;
    }
    let changed = with(|s| {
        let k = keys(s);
        if s.written.as_ref() == Some(&k) {
            return None;
        }
        let refs: Vec<&PointCloudRef> = all(s).collect();
        let json = (!refs.is_empty()).then(|| serde_json::to_string(&refs).unwrap_or_default());
        Some((k, json, s.written.clone().unwrap_or_default()))
    });
    let Some((k, json, was)) = changed else {
        return;
    };
    let count = k.len().cmp(&was.len());
    let step = placed(&k) != placed(&was);
    // a value dragged or typed is one step: written when it is let go
    if step && count.is_eq() && a.pointcloud.holding {
        return;
    }
    let done = if step {
        let save = OpFn(Arc::new(move |m: &mut ddc_model::Model| m.set_pointclouds_json(json.as_deref())));
        let pushes = a.ed.pushes;
        let done = a.ed.run_op(save);
        let named = match count {
            std::cmp::Ordering::Greater => Some("hist.tool_add"),
            std::cmp::Ordering::Less => Some("hist.op_deleted"),
            std::cmp::Ordering::Equal => None,
        };
        if let Some(key) = named.filter(|_| a.ed.pushes != pushes) {
            a.ed.name_top_step(crate::tr(key, &[("what", &crate::tr("hist.n_cloud", &[]))]));
        }
        done
    } else {
        a.ed.model.set_pointclouds_view(json.as_deref())
    };
    if let Err(e) = done {
        eprintln!("point clouds: references not written: {e}");
    }
    let (at, json) = (a.ed.cache_key(), a.ed.model.pointclouds_json().ok().flatten());
    with(|s| (s.written, s.seen, s.stored) = (Some(k), at, json));
    a.ed.mark_unsaved();
    a.autosave.note_side_edit();
}

