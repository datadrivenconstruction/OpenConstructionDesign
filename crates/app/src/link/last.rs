// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The last revision package in a few lines: what the ERP decided, when it was sent and by whom.
//! Only what the protocol carries: the ERP gives the decider as an id, so no decider name is shown.

use ddc_link::LatestRevision;
use ddc_link::RevisionView;
use ddc_ui::i18n::Catalog;
use ddc_ui::notify::Level;

/// Longest decision comment shown; the ERP keeps the whole text.
const COMMENT_MAX: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Last {
    pub number: u32,
    pub status: String,
    pub sent_at: Option<String>,
    pub sent_by: Option<String>,
    pub decided_at: Option<String>,
    pub comment: Option<String>,
}

fn text(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

impl Last {
    pub fn of(v: &RevisionView) -> Last {
        Last {
            number: v.number,
            status: v.status.clone(),
            sent_at: text(Some(&v.created_at)),
            sent_by: text(v.manifest["author"]["display_name"].as_str()),
            decided_at: text(v.decided_at.as_deref()),
            comment: text(v.decision_comment.as_deref()),
        }
    }

    /// From the context only: number and status.
    pub fn latest(l: &LatestRevision) -> Last {
        Last { number: l.number, status: l.status.clone(), sent_at: None, sent_by: None, decided_at: None, comment: None }
    }

    fn decided(&self) -> bool {
        self.status == "published" || self.status == "rejected"
    }
}

/// The colour of the status line: accepted green, refused red, waiting amber.
pub fn level(status: &str) -> Level {
    match status {
        "published" => Level::Success,
        "rejected" => Level::Error,
        "shared" => Level::Warning,
        _ => Level::Info,
    }
}

/// A status the editor does not know is shown as the ERP wrote it.
pub fn status_text(c: &Catalog, status: &str) -> String {
    match status {
        "shared" | "published" | "rejected" | "archived" => c.t(&format!("erp.status.{status}")),
        other => other.to_string(),
    }
}

/// The lines under the project name: status first, then sent, decided and the comment.
pub fn lines(c: &Catalog, l: &Last) -> Vec<String> {
    let when = |at: &str| crate::erp_revisions::win::time_text(at);
    let mut v = vec![c.tf("erp.revision", &[("n", &l.number.to_string()), ("status", &status_text(c, &l.status))])];
    match (&l.sent_at, &l.sent_by) {
        (Some(at), Some(by)) => v.push(c.tf("erp.last.sent_by", &[("when", &when(at)), ("name", by)])),
        (Some(at), None) => v.push(c.tf("erp.last.sent", &[("when", &when(at))])),
        _ => {}
    }
    if let (true, Some(at)) = (l.decided(), &l.decided_at) {
        v.push(c.tf("erp.last.decided", &[("when", &when(at))]));
    }
    if let (true, Some(t)) = (l.decided(), &l.comment) {
        let mut t: String = t.chars().take(COMMENT_MAX).collect();
        if t.chars().count() < l.comment.as_ref().map_or(0, |s| s.chars().count()) {
            t.push('…');
        }
        v.push(c.tf("erp.last.comment", &[("text", &t)]));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;
    use serde_json::json;

    fn view(status: &str, decided: Option<&str>, comment: Option<&str>, author: Option<&str>) -> RevisionView {
        serde_json::from_value(json!({
            "revision_id": "00000000-0000-4000-8000-000000000001", "project_id": "p", "number": 4,
            "parent_revision_id": null, "status": status, "source_kind": "editor", "brief_version": null,
            "depth_level": "LOD300", "message": "", "bim_model_id": null, "package_sha256": "a", "package_bytes": 1,
            "created_at": "2026-12-10T08:05:00Z", "decided_at": decided, "decision_comment": comment,
            "manifest": {"author": {"display_name": author}},
        }))
        .unwrap()
    }

    #[test]
    fn an_accepted_revision_says_who_sent_it_when_and_when_it_was_decided() {
        let c = Catalog::new(Lang::En);
        let l = Last::of(&view("published", Some("2026-12-10T09:30:00Z"), Some("ok"), Some("Anna Weber")));
        let t = lines(&c, &l);
        assert_eq!(t.len(), 4, "{t:?}");
        assert!(t[0].contains('4') && t[0].contains(&c.t("erp.status.published")), "{t:?}");
        assert!(t[1].contains("2026-12-10 08:05 UTC") && t[1].contains("Anna Weber"), "{t:?}");
        assert!(t[2].contains("2026-12-10 09:30 UTC"), "{t:?}");
        assert!(t[3].contains("ok"), "{t:?}");
        assert_eq!(level(&l.status), Level::Success);
    }

    #[test]
    fn a_waiting_revision_has_no_decision_lines_even_if_the_erp_sends_them() {
        let c = Catalog::new(Lang::En);
        let l = Last::of(&view("shared", Some("2026-12-10T09:30:00Z"), Some("x"), None));
        let t = lines(&c, &l);
        assert_eq!(t.len(), 2, "status and sent only: {t:?}");
        assert!(!t[1].contains("{name}") && t[1].contains("08:05"), "{t:?}");
        assert_eq!(level("shared"), Level::Warning);
        assert_eq!(level("rejected"), Level::Error);
    }

    #[test]
    fn a_long_refusal_comment_is_cut_and_marked_and_an_unknown_status_is_shown_as_sent() {
        let c = Catalog::new(Lang::De);
        let long = "w".repeat(1000);
        let l = Last::of(&view("rejected", None, Some(&long), Some("  ")));
        let t = lines(&c, &l);
        assert_eq!(t.len(), 3, "{t:?}");
        assert!(t[2].ends_with('…') && t[2].chars().count() < 400, "{}", t[2].chars().count());
        assert_eq!(l.sent_by, None, "a blank name is no name");
        assert_eq!(status_text(&c, "on_hold"), "on_hold");
        let only = lines(&c, &Last::latest(&LatestRevision { revision_id: "r".into(), number: 2, status: "archived".into() }));
        assert_eq!(only.len(), 1);
    }
}
