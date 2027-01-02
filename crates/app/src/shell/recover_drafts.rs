// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family edits that are not in the model yet. They are kept beside the working file, every
//! recovery copy takes them along, and a restore opens them again.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use web_time::Instant;

use crate::family_editor::keep as docs;
use crate::family_inplace::{self as inplace, KeptEdit};
use crate::shell::EditorApp;

/// Typing is written at most this often; the start and the end of an edit in place at once.
const EVERY: Duration = Duration::from_secs(2);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Drafts {
    docs: Vec<docs::KeptDoc>,
    in_place: Option<KeptEdit>,
    /// Name and text of a Properties field that was not entered yet.
    typed: Option<(String, String)>,
}

/// What lies beside the working file now.
#[derive(Default)]
pub(crate) struct Written {
    work: Option<PathBuf>,
    /// `None`: no drafts.
    mark: Option<u64>,
    in_place: Option<(i64, i64)>,
    at: Option<Instant>,
    failed: bool,
    typed: Option<(String, String)>,
}

fn mark_now(typed: &Option<(String, String)>) -> Option<u64> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let edited = docs::mark(&mut h);
    let edit = inplace::session_key();
    edit.hash(&mut h);
    typed.hash(&mut h);
    (edited || edit.is_some() || typed.is_some()).then(|| h.finish())
}

fn write(work: &Path, typed: &Option<(String, String)>) -> bool {
    let d = Drafts { docs: docs::collect(), in_place: inplace::kept(), typed: typed.clone() };
    let some = !d.docs.is_empty() || d.in_place.is_some() || typed.is_some();
    let body = some.then(|| serde_json::to_string(&d).ok()).flatten();
    let done = ddc_model::write_drafts(work, body.as_deref());
    if let Err(e) = &done {
        eprintln!("drafts beside {}: {e}", work.display());
    }
    done.is_ok()
}

/// Every frame: the file beside the working copy follows the open drafts.
pub(crate) fn tick(a: &mut EditorApp, ctx: &egui::Context) {
    let Some(work) = a.ed.project.work_path().map(Path::to_path_buf) else {
        return;
    };
    let w = &mut a.autosave.drafts;
    if w.work.as_ref() != Some(&work) {
        *w = Written { work: Some(work.clone()), ..Default::default() };
    }
    w.typed = ddc_ui::widgets::field::typing(ctx);
    let mark = mark_now(&w.typed);
    if mark == w.mark {
        return;
    }
    let edit = inplace::session_key();
    let gone = w.at.map_or(EVERY, |t| t.elapsed());
    if (w.failed || (mark.is_some() && edit == w.in_place)) && gone < EVERY {
        ctx.request_repaint_after(EVERY - gone);
        return;
    }
    w.failed = !write(&work, &w.typed);
    w.at = Some(Instant::now());
    if w.failed {
        ctx.request_repaint_after(EVERY);
    } else {
        (w.mark, w.in_place) = (mark, edit);
    }
}

/// After a caught panic. The family window may have been taken apart by it: then the last
/// file stays as it is.
pub(crate) fn on_crash(a: &EditorApp) {
    if let Some(work) = a.ed.project.work_path() {
        if !docs::collect().is_empty() {
            write(work, &a.autosave.drafts.typed);
        }
    }
}

/// Whether edits are open that only a recovery copy would keep.
pub(crate) fn any(a: &EditorApp) -> bool {
    a.autosave.drafts.mark.is_some() || mark_now(&a.autosave.drafts.typed).is_some()
}

/// The drafts a recovery copy carries.
pub(crate) fn of_copy(snap: &Path) -> Drafts {
    ddc_model::snapshot_drafts(snap)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Drafts of the copy this version cannot read, put into a file beside it: the copy goes after
/// a restore.
pub(crate) fn keep_unread(snap: &Path) -> Option<PathBuf> {
    let body = ddc_model::snapshot_drafts(snap).filter(|s| serde_json::from_str::<Drafts>(s).is_err())?;
    let mut to = snap.as_os_str().to_owned();
    to.push(".drafts.unread");
    let to = PathBuf::from(to);
    std::fs::write(&to, body).ok().map(|()| to)
}

/// The open edits by name; empty when there are none.
pub(crate) fn told(c: &ddc_ui::i18n::Catalog, d: &Drafts) -> String {
    let mut parts = vec![];
    if !d.docs.is_empty() {
        parts.push(format!("{}: {}", c.t("family_editor.unsaved"), docs::names(&d.docs).join(", ")));
    }
    if d.in_place.is_some() {
        parts.push(c.t("fam_inplace.bar_title"));
    }
    if let Some((field, text)) = &d.typed {
        parts.push(format!("{}: {field} = {text}", c.t("family_editor.unsaved")));
    }
    parts.join("\n")
}

/// Opens them again on the model restored from that copy.
pub(crate) fn bring_back(a: &mut EditorApp, d: Drafts) {
    docs::bring_back(&a.ed.model, d.docs);
    if let Some(k) = d.in_place {
        inplace::resume(a, k);
    }
}
