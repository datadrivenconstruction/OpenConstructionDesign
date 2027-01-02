// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Clashes of host elements with link elements (a standalone simple check; the general
//! clash tool is separate). Host bodies are every element of the project (`bodies`, as for links),
//! built from a model copy off the UI thread together with the `ddc_model::links::clash` check,
//! with the shared task card; the editor (level, selection, revision) is not touched.

use std::collections::BTreeMap;
use std::sync::Arc;

use ddc_io::job::Progress;

use ddc_model::links::{clash, Body, Transform};
use ddc_model::Model;

use super::derive::body_in_host;
use super::load::Elem;
use crate::editor::{Editor, Sel};
use crate::shell::EditorApp;

/// Touch tolerance, m: a smaller overlap is not a clash.
pub const TOL: f64 = 0.001;
/// No more than this many rows in the list; the count by kind covers every pair.
pub const LIMIT: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub struct ClashRow {
    /// A host element and its level.
    pub sel: Sel,
    pub level: i64,
    /// A link element: kind, id in the link model, source guid.
    pub kind: &'static str,
    pub id: i64,
    pub guid: String,
    /// Shared AABB (host world), m.
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// Result of a check: the list, cut at [`LIMIT`], and how many pairs each kind of link element has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub rows: Vec<ClashRow>,
    pub kinds: BTreeMap<&'static str, usize>,
}

impl Found {
    pub fn total(&self) -> usize {
        self.kinds.values().sum()
    }
}

/// Model element bodies across all levels in world coordinates (its own editor, in a thread).
pub fn host_bodies(model: Model) -> Result<(Vec<(Sel, i64)>, Vec<Body>), ddc_model::Error> {
    let mut ed = Editor::new_in_memory()?;
    ed.model = model;
    host_bodies_in(&mut ed, None)
}

/// Same, on an editor of the worker's own; `ctl` counts levels and stops at a Cancel.
pub fn host_bodies_in(
    ed: &mut Editor,
    ctl: Option<&Progress>,
) -> Result<(Vec<(Sel, i64)>, Vec<Body>), ddc_model::Error> {
    let all = super::bodies::collect(ed, &mut |done, total, name| {
        ctl.is_none_or(|c| {
            c.set_total(total);
            c.set(done);
            c.set_detail(name);
            !c.is_cancelled()
        })
    })?;
    let own = all.into_iter().filter(|i| super::bodies::clashes(i.kind));
    Ok(own.filter_map(|i| Some(((i.sel()?, i.level), i.body))).unzip())
}

/// Host x link pairs (link elements are moved into the host world by placement `xf`).
pub fn run(items: &[(Sel, i64)], host: &[Body], elems: &[Elem], xf: &Transform) -> Found {
    check(items, host, elems, xf, LIMIT, None).unwrap_or_default()
}

/// [`run`] with a list of at most `limit` rows; `ctl` counts parts of the host and stops at a Cancel.
pub fn check(
    items: &[(Sel, i64)],
    host: &[Body],
    elems: &[Elem],
    xf: &Transform,
    limit: usize,
    ctl: Option<&Progress>,
) -> Result<Found, String> {
    let idx: Vec<usize> = (0..elems.len())
        .filter(|&i| super::bodies::clashes(elems[i].kind))
        .collect();
    let lb: Vec<Body> = idx
        .iter()
        .map(|&i| body_in_host(&elems[i].body, xf))
        .collect();
    // few parts: each goes over the boxes of all link bodies again
    let part = (host.len() / 32).max(64);
    if let Some(c) = ctl {
        c.set_total(host.len().div_ceil(part) as u64);
    }
    let mut out = Found::default();
    for (k, bodies) in host.chunks(part).enumerate() {
        if let Some(c) = ctl {
            if c.is_cancelled() {
                return Err(crate::jobs::CANCELLED.into());
            }
            c.set(k as u64);
        }
        for c in clash(bodies, &lb, TOL, usize::MAX) {
            let (sel, level) = items[k * part + c.host];
            let e = &elems[idx[c.link]];
            *out.kinds.entry(e.kind).or_default() += 1;
            if out.rows.len() < limit {
                out.rows.push(ClashRow {
                    sel,
                    level,
                    kind: e.kind,
                    id: e.id,
                    guid: e.guid.clone(),
                    min: c.min,
                    max: c.max,
                });
            }
        }
    }
    Ok(out)
}

/// Open the copy, then host bodies, then the check; any error is returned, not hidden in an empty list.
fn compute(
    opened: Result<Model, ddc_model::Error>,
    elems: &[Elem],
    xf: &Transform,
) -> Result<Found, String> {
    let (items, host) = opened.and_then(host_bodies).map_err(|e| e.to_string())?;
    Ok(run(&items, &host, elems, xf))
}

/// Title and stages of a link clash check in the task card.
pub const TITLE: &str = "clash.title";
pub const STAGES: &[&str] = &["save.stage.snapshot", "job.stage.meshes", "links.clash.running"];

/// Starts the check on a copy of the host project off the UI thread, with its card, count of
/// levels and Cancel; `done` gets the rows on the UI thread. The model is only read.
pub fn start(
    a: &mut EditorApp,
    link: i64,
    elems: Arc<Vec<Elem>>,
    xf: Transform,
    done: impl FnOnce(&mut EditorApp, i64, Result<Found, String>) + 'static,
) -> bool {
    let started = crate::export_job::start_copy(
        a,
        TITLE,
        STAGES,
        None,
        move |ed, c| {
            let (items, host) = host_bodies_in(ed, Some(c)).map_err(|e| e.to_string())?;
            c.phase(STAGES[2], 0.85, 1.0);
            check(&items, &host, &elems, &xf, LIMIT, Some(c))
        },
        move |a, r| done(a, link, r),
    );
    crate::export_job::writes_project(a, started)
}

/// A link clash check runs.
pub fn running(a: &EditorApp) -> bool {
    crate::export_job::runs(a, TITLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident() -> Transform {
        Transform::default()
    }

    #[test]
    fn open_failure_is_error_not_empty() {
        let r = compute(Err(ddc_model::Error::NothingToUndo), &[], &ident());
        assert!(r.is_err());
    }

    #[test]
    fn host_bodies_failure_is_error_not_empty() {
        let dir = std::env::temp_dir().join(format!("ddc-clash-t-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.db");
        std::fs::write(&bad, b"not a database, just garbage bytes").unwrap();
        let r = compute(Model::open(&bad.to_string_lossy()), &[], &ident());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.is_err());
    }

    #[test]
    fn healthy_empty_model_is_ok_empty() {
        let m = Model::open(":memory:").unwrap();
        let r = compute(Ok(m), &[], &ident());
        assert_eq!(r, Ok(Found::default()));
    }

    #[test]
    fn a_cancel_between_levels_stops_the_bodies() {
        let mut ed = Editor::new_in_memory().unwrap();
        let c = Progress::new();
        c.cancel();
        assert!(host_bodies_in(&mut ed, Some(&c)).is_err());
    }
}
