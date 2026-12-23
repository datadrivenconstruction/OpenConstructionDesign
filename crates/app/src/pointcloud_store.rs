// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point cloud references saved with the project: written into the model whenever they change,
//! read back (and the files read again) when a project comes in. Nothing of one project's clouds,
//! deviation colors or running reads follows into another project.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_io::pointcloud::PointCloudRef;

use super::{load, next_rev, set_floor_pick, with, Data, Entry, Shared};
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

fn switch(a: &mut EditorApp, id: u64, first: bool) {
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
            s.parked.clear();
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
            let parked = std::mem::take(&mut s.clouds);
            let budget = s.budget;
            *s = Shared {
                budget,
                parked,
                ..super::init()
            };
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

/// Stores the references when they differ from what the model holds; the project then has
/// unsaved changes, and the autosave snapshot carries them.
fn write(a: &mut EditorApp) {
    let json = with(|s| {
        let k = keys(s);
        if s.written.as_ref() == Some(&k) {
            return None;
        }
        s.written = Some(k);
        let refs: Vec<&PointCloudRef> = all(s).collect();
        Some((!refs.is_empty()).then(|| serde_json::to_string(&refs).unwrap_or_default()))
    });
    let Some(json) = json else {
        return;
    };
    if let Err(e) = a.ed.model.set_pointclouds_json(json.as_deref()) {
        eprintln!("point clouds: references not written: {e}");
    }
    a.ed.mark_unsaved();
    a.autosave.note_side_edit();
}

