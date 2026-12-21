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
    /// Replaces the markup shapes of an issue.
    Markups { id: i64, shapes: Vec<ddc_model::Markup> },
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
        Cmd::Markups { id, shapes } => {
            o.store(id, Ordering::Relaxed);
            run(ed, move |m| m.markup_set(id, &shapes))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::session::pure_exec::PureRun;
    use serde_json::json;

    fn t(title: &str, status: &str, who: &str, due: &str) -> Topic {
        let mut t = Topic::new(title);
        t.status = status.into();
        t.assignee = who.into();
        t.bcf.due = due.into();
        t
    }

    #[test]
    fn each_change_is_one_editor_undo_step_and_redo_brings_it_back() {
        let mut ed = Editor::new_in_memory().unwrap();
        let id = apply(&mut ed, Cmd::Add(Box::new(t("Door", "open", "Ann", "")))).unwrap();
        let guid = ed.model.topic_get(id).unwrap().guid;
        let e = TopicEdit {
            status: Some("in_progress".into()),
            due: Some("2026-12-31".into()),
            ..TopicEdit::default()
        };
        apply(&mut ed, Cmd::Edit(id, e)).unwrap();
        apply(&mut ed, Cmd::Comment { id, author: "Bo".into(), text: "hi".into() }).unwrap();
        assert_eq!(ed.undo_len(), 3);
        ed.undo();
        assert_eq!(ed.model.topic_get(id).unwrap().comments.len(), 0);
        ed.undo();
        let back = ed.model.topic_get(id).unwrap();
        assert_eq!((back.status.as_str(), back.bcf.due.as_str()), ("open", ""));
        ed.redo();
        assert_eq!(ed.model.topic_get(id).unwrap().status, "in_progress");
        ed.undo();
        ed.undo();
        assert!(!ed.model.topic_exists(id));
        ed.redo();
        let again = ed.model.topic_list(None).unwrap();
        assert_eq!(again.len(), 1);
        assert_eq!(ed.model.topic_get(again[0].id).unwrap().guid, guid, "the same issue comes back");
    }

    #[test]
    fn a_bad_date_changes_nothing_and_takes_no_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let id = apply(&mut ed, Cmd::Add(Box::new(t("Door", "open", "", "")))).unwrap();
        let n = ed.undo_len();
        let e = TopicEdit { due: Some("soon".into()), ..TopicEdit::default() };
        assert!(apply(&mut ed, Cmd::Edit(id, e)).is_err());
        assert_eq!(ed.undo_len(), n);
    }

    #[test]
    fn the_assistants_list_answers_in_the_order_the_window_lists() {
        let mut ed = Editor::new_in_memory().unwrap();
        for (title, st, who, due) in [
            ("c-late", "open", "Ann", "2020-01-02T00:00:00Z"),
            ("a-soon", "in_progress", "Ann", "2099-01-01T00:00:00Z"),
            ("b-done", "resolved", "Bo", "2020-01-01T00:00:00Z"),
            ("d-none", "open", "", ""),
        ] {
            apply(&mut ed, Cmd::Add(Box::new(t(title, st, who, due)))).unwrap();
        }
        let mut run = PureRun::of_editor(&ed, "remarks_parity");
        for (args, q) in [
            (json!({"sort": "due"}), ddc_model::TopicQuery { sort: ddc_model::TopicSort::Due, ..Default::default() }),
            (json!({"overdue": true, "sort": "title"}), ddc_model::TopicQuery { overdue_on: Some(ddc_model::topic_today()), sort: ddc_model::TopicSort::Title, ..Default::default() }),
            (json!({"assignee": "ann", "status": "open"}), ddc_model::TopicQuery { assignee: Some("ann".into()), status: Some("open".into()), ..Default::default() }),
        ] {
            let want: Vec<String> = ed.model.topic_find(&q).unwrap().into_iter().map(|r| r.title).collect();
            let o = run.call("list_issues", &args);
            assert!(!o.is_error, "{}", o.text);
            let mut at = 0;
            for title in &want {
                let p = o.text[at..].find(title.as_str()).unwrap_or_else(|| panic!("{title} in order in {}", o.text));
                at += p + title.len();
            }
            for other in ["a-soon", "b-done", "c-late", "d-none"].into_iter().filter(|x| !want.iter().any(|w| w == x)) {
                assert!(!o.text.contains(other), "{other} must not be listed for {args}: {}", o.text);
            }
        }
        assert!(!run.call("list_issues", &json!({})).text.contains("markups"), "plain issues have no markups");
        assert!(run.call("create_issue", &json!({"title": "x", "due": "never"})).is_error);
        assert!(run.call("create_issue", &json!({"title": "x", "status": "weird"})).is_error);
    }

    #[test]
    fn the_assistant_reads_open_markups_with_their_measure_and_links() {
        use ddc_model::{Markup, MarkupKind, MarkupSpace, TopicElem};
        let ed = Editor::new_in_memory().unwrap();
        let mut d = Markup::new(MarkupKind::DimCheck, MarkupSpace::View(2), vec![[0.0, 0.0, 0.0], [3.0, 4.0, 0.0]]);
        d.stated = Some(5.25);
        d.text = "door width".into();
        let open = ed.model.markup_add("Widen door", "Ann", &[d], &[TopicElem::external("2O2Fr$t4X7Zf8NOew3FLOH")]).unwrap();
        let mut s = Markup::new(MarkupKind::Stamp, MarkupSpace::Sheet(1), vec![[1.0, 1.0, 0.0]]);
        s.text = "approved".into();
        let done = ed.model.markup_add("Signed", "Bo", &[s], &[]).unwrap();
        ed.model.topic_edit(done, &TopicEdit { status: Some("closed".into()), ..TopicEdit::default() }).unwrap();
        let mut run = PureRun::of_editor(&ed, "remarks_markups");
        let o = run.call("list_issues", &json!({}));
        assert!(!o.is_error, "{}", o.text);
        for want in ["dim_check", "view:2", "door width", "\"measured\":5.0", "\"stated\":5.25", "2O2Fr$t4X7Zf8NOew3FLOH", "plan them"] {
            assert!(o.text.contains(want), "{want} in {}", o.text);
        }
        assert!(!o.text.contains("approved"), "a closed markup asks for nothing: {}", o.text);
        assert!(ed.model.topic_exists(open));
    }
}
