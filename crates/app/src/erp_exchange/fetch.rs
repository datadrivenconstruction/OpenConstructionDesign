// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revisions of the linked project and what changed in each, read from the ERP over the routes
//! it has today. Only on a press; nothing is sent and no lock is taken.

use serde::Deserialize;

use super::doc::Revision;

/// Where revisions come from: the ERP, or a fixed list in a test.
pub trait Source {
    fn revisions(&self) -> Result<Vec<Revision>, String>;
    /// `diff.json` of a revision; `None` when the revision has none (the first one).
    fn diff(&self, revision_id: &str) -> Result<Option<Vec<u8>>, String>;
}

#[derive(Deserialize)]
struct Change {
    element_key: String,
}

/// The part of `ddc-diff/1` the colours need.
#[derive(Deserialize)]
struct Diff {
    schema: String,
    added: Vec<String>,
    changed: Vec<Change>,
    removed: Vec<String>,
}

/// Newest first.
pub fn list(s: &dyn Source) -> Result<Vec<Revision>, String> {
    let mut v = s.revisions()?;
    v.sort_by(|a, b| b.number.cmp(&a.number));
    Ok(v)
}

/// `r` with the element keys its `diff.json` names.
pub fn with_diff(s: &dyn Source, mut r: Revision) -> Result<Revision, String> {
    let Some(bytes) = s.diff(&r.revision_id)? else {
        return Ok(r);
    };
    let d: Diff = serde_json::from_slice(&bytes).map_err(|e| format!("diff.json: {e}"))?;
    if d.schema != "ddc-diff/1" {
        return Err(format!(
            "diff.json: {}",
            d.schema.chars().take(40).collect::<String>()
        ));
    }
    r.added = Some(d.added);
    r.changed = Some(d.changed.into_iter().map(|k| k.element_key).collect());
    r.removed = Some(d.removed);
    Ok(r)
}

#[cfg(feature = "link")]
pub use linked::Erp;

#[cfg(feature = "link")]
mod linked {
    use std::path::Path;

    use ddc_link::{Client, ErpUrl, LinkError, RevisionView, TokenStore};

    use super::Source;
    use crate::erp_exchange::doc::{RevStatus, Revision};
    use crate::erp_exchange::store;

    /// The ERP the model was opened from, with the key kept on this computer.
    pub struct Erp {
        client: Client,
        project: String,
    }

    impl Erp {
        /// `Ok(None)`: this computer keeps no key for the project.
        pub fn open(model: &Path, keys: &dyn TokenStore) -> Result<Option<Erp>, String> {
            let (Some(base), Some(project)) =
                (store::linked_base(model), store::linked_project(model))
            else {
                return Ok(None);
            };
            let text = |e: LinkError| e.to_string();
            let url = ErpUrl::parse(&base).map_err(text)?;
            let linked = ddc_link::resume(&url, &project, keys).map_err(text)?;
            Ok(linked.map(|l| Erp {
                client: l.client,
                project,
            }))
        }
    }

    fn revision(v: RevisionView) -> Result<Revision, String> {
        let status = match v.status.as_str() {
            "shared" => RevStatus::Shared,
            "published" => RevStatus::Published,
            "rejected" => RevStatus::Rejected,
            "archived" => RevStatus::Archived,
            s => {
                return Err(format!(
                    "revision {}: {}",
                    v.number,
                    s.chars().take(40).collect::<String>()
                ))
            }
        };
        Ok(Revision {
            revision_id: v.revision_id,
            number: v.number,
            status,
            created_at: v.created_at,
            message: Some(v.message).filter(|m| !m.is_empty()),
            by: None,
            decided_at: None,
            comment: None,
            added: None,
            changed: None,
            removed: None,
        })
    }

    impl Source for Erp {
        fn revisions(&self) -> Result<Vec<Revision>, String> {
            let all = self
                .client
                .revisions(&self.project)
                .map_err(|e| e.to_string())?;
            all.into_iter().map(revision).collect()
        }

        fn diff(&self, revision_id: &str) -> Result<Option<Vec<u8>>, String> {
            match self.client.download(revision_id, "diff.json") {
                Ok(b) => Ok(Some(b)),
                Err(LinkError::NotFound(_)) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}
