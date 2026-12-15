// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revisions of the linked project and what changed in each, read from the ERP over the routes
//! it has today. Only on a press; nothing is sent and no lock is taken.

use std::path::Path;

use ddc_link::{Client, ErpUrl, Impact, LinkError, RevisionView, TokenStore};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevStatus {
    Shared,
    Published,
    Rejected,
    Archived,
}

/// Differences left out are not known; an empty list says there are none.
#[derive(Clone, Debug, PartialEq)]
pub struct Revision {
    pub revision_id: String,
    pub number: u32,
    pub status: RevStatus,
    pub created_at: String,
    pub message: Option<String>,
    pub added: Option<Vec<String>>,
    pub changed: Option<Vec<String>>,
    pub removed: Option<Vec<String>>,
    /// What the revision does to the estimate in the ERP; `None` until asked.
    pub cost: Option<Cost>,
}

/// The answer of the ERP about the estimate of a revision.
#[derive(Clone, Debug, PartialEq)]
pub enum Cost {
    /// The ERP has no such route (an older one).
    NoRoute,
    Failed(String),
    /// Positions with the largest change of cost first.
    Told(Impact),
}

/// A decimal the ERP wrote; 0 when it is not one.
pub fn dec(s: &str) -> f64 {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn link_json(model: &Path) -> Option<serde_json::Value> {
    let raw = std::fs::read(model.parent()?.join("link.json")).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// The project of the ERP work folder the model lies in.
pub fn linked_project(model: &Path) -> Option<String> {
    link_json(model)?["project_id"].as_str().map(String::from)
}

/// Address of the ERP of the work folder the model lies in.
pub fn linked_base(model: &Path) -> Option<String> {
    let v = link_json(model)?;
    Some(ErpUrl::parse(v["erp_url"].as_str()?).ok()?.base)
}

/// Where revisions come from: the ERP, or a fixed list in a test.
pub trait Source {
    fn revisions(&self) -> Result<Vec<Revision>, String>;
    /// `diff.json` of a revision; `None` when the revision has none (the first one).
    fn diff(&self, revision_id: &str) -> Result<Option<Vec<u8>>, String>;
    /// `ddc-impact/1` of a revision; `None` when the ERP has no such route.
    fn impact(&self, _revision_id: &str) -> Result<Option<Impact>, String> {
        Ok(None)
    }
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

/// `r` with what it does to the estimate. A failure here leaves the differences as they are.
pub fn with_cost(s: &dyn Source, mut r: Revision) -> Revision {
    r.cost = Some(match s.impact(&r.revision_id) {
        Ok(None) => Cost::NoRoute,
        Err(e) => Cost::Failed(e),
        Ok(Some(mut i)) => {
            let size = |x: &ddc_link::ImpactRow| dec(&x.cost_delta).abs();
            i.rows.sort_by(|a, b| size(b).total_cmp(&size(a)));
            Cost::Told(i)
        }
    });
    r
}

/// The ERP the model was opened from, with the key kept on this computer.
pub struct Erp {
    client: Client,
    project: String,
}

impl Erp {
    /// `base`: the address the person agreed to. `Ok(None)`: no key for it on this computer.
    pub fn open(base: &str, project: &str, keys: &dyn TokenStore) -> Result<Option<Erp>, String> {
        let text = |e: LinkError| e.to_string();
        let url = ErpUrl::parse(base).map_err(text)?;
        let linked = ddc_link::resume(&url, project, keys).map_err(text)?;
        Ok(linked.map(|l| Erp {
            client: l.client,
            project: project.to_string(),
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
        added: None,
        changed: None,
        removed: None,
        cost: None,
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

    fn impact(&self, revision_id: &str) -> Result<Option<Impact>, String> {
        match self.client.impact(revision_id) {
            Ok(i) => Ok(Some(i)),
            Err(LinkError::NotFound(_)) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}
