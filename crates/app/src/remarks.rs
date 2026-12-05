// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one way issues (remarks) are written: the issues window, the assistant's saved card and
//! the BCF import all call [`apply`], so every change is one undo step and gives the same rows.

use crate::editor::Editor;
use crate::tools::Rec;
use ddc_io::bcf::{self, ImportReport};
use ddc_model::{Error, Model, Topic, TopicEdit, Viewpoint};
use std::sync::{atomic::{AtomicI64, Ordering}, Arc, Mutex};

/// Label of the undo step (`tool.remark` in the language files).
const LABEL: &str = "remark";

pub enum Cmd {
    Add(Box<Topic>),
    Edit(i64, TopicEdit),
    Comment { id: i64, author: String, text: String },
    View { id: i64, view: Option<Viewpoint>, snapshot: Option<Vec<u8>> },
    Delete(i64),
}

fn run(ed: &mut Editor, f: impl Fn(&mut Model) -> Result<(), Error> + 'static) -> Result<(), String> {
    let rec = Rec::new(LABEL, move |m: &mut Model| f(m).map(|()| 1));
    ed.apply_remark(rec).map_err(|e| e.to_string())
}

/// Applies `c` as one undo step; gives the id of the issue it made or changed.
pub fn apply(ed: &mut Editor, c: Cmd) -> Result<i64, String> {
    let out = Arc::new(AtomicI64::new(0));
    let o = out.clone();
    match c {
        Cmd::Add(t) => {
            // the first run fixes the guid: a redo brings back the same issue
            let t = Mutex::new(*t);
            run(ed, move |m| {
                let mut t = t.lock().map_err(|_| Error::Invalid("issue draft is locked".into()))?;
                let id = m.topic_add(&t)?;
                if t.guid.is_empty() {
                    t.guid = m.topic_get(id)?.guid;
                }
                o.store(id, Ordering::Relaxed);
                Ok(())
            })?;
        }
        Cmd::Edit(id, e) => {
            o.store(id, Ordering::Relaxed);
            run(ed, move |m| m.topic_edit(id, &e))?;
        }
        Cmd::Comment { id, author, text } => {
            o.store(id, Ordering::Relaxed);
            run(ed, move |m| m.topic_comment_add(id, &author, &text).map(|_| ()))?;
        }
        Cmd::View { id, view, snapshot } => {
            o.store(id, Ordering::Relaxed);
            run(ed, move |m| m.topic_set_view(id, view.as_ref(), snapshot.as_deref()))?;
        }
        Cmd::Delete(id) => {
            o.store(id, Ordering::Relaxed);
            run(ed, move |m| m.topic_delete(id))?;
        }
    }
    Ok(out.load(Ordering::Relaxed))
}

/// Writes a parsed BCF archive as one undo step; redo writes the same topics again.
pub fn import_parsed(ed: &mut Editor, p: bcf::Parsed) -> Result<ImportReport, String> {
    let rep: Arc<Mutex<Option<Result<ImportReport, String>>>> = Arc::default();
    let r = rep.clone();
    let ran = run(ed, move |m| {
        let res = bcf::import_parsed(m, p.clone()).map_err(|e| e.to_string());
        let failed = res.as_ref().err().cloned();
        if let Ok(mut g) = r.lock() {
            *g = Some(res);
        }
        failed.map_or(Ok(()), |e| Err(Error::Invalid(e)))
    });
    let got = rep.lock().ok().and_then(|mut g| g.take());
    match got {
        Some(Err(e)) => Err(e),
        Some(Ok(r)) => ran.map(|()| r),
        None => ran.and(Err("import gave no report".to_string())),
    }
}

/// Imports a BCF file as one undo step.
pub fn import_bcf(ed: &mut Editor, bytes: Vec<u8>) -> Result<ImportReport, String> {
    let rep: Arc<Mutex<Option<Result<ImportReport, String>>>> = Arc::default();
    let r = rep.clone();
    let ran = run(ed, move |m| {
        let res = bcf::import_bytes(m, &bytes).map_err(|e| e.to_string());
        let failed = res.as_ref().err().cloned();
        if let Ok(mut g) = r.lock() {
            *g = Some(res);
        }
        // a failed file rolls its issues back and takes no step
        failed.map_or(Ok(()), |e| Err(Error::Invalid(e)))
    });
    let got = rep.lock().ok().and_then(|mut g| g.take());
    match got {
        Some(Err(e)) => Err(e),
        Some(Ok(r)) => ran.map(|()| r),
        None => ran.and(Err("import gave no report".to_string())),
    }
}
