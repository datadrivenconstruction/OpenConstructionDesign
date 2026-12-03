// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The answer is kept in a file beside the model, never in it: it is another program's data
//! and no edit of the project. The file a person opened is only read.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::doc::{self, Answer, Refusal};

/// An answer with the bytes it came in.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub answer: Arc<Answer>,
    pub bytes: Arc<Vec<u8>>,
}

/// `Tower.ddc` -> `Tower.ddc.erp-answer.json`.
pub fn sidecar(model: &Path) -> PathBuf {
    let mut s = model.as_os_str().to_os_string();
    s.push(".erp-answer.other.json");
    PathBuf::from(s)
}

/// The project of the ERP work folder the model lies in.
pub fn linked_project(model: &Path) -> Option<String> {
    let raw = std::fs::read(model.parent()?.join("link.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    v["project_id"].as_str().map(String::from)
}

/// Address of the ERP of the work folder the model lies in.
pub fn linked_base(model: &Path) -> Option<String> {
    let raw = std::fs::read(model.parent()?.join("link.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let base = v["erp_url"].as_str()?.trim_end_matches('/');
    let host = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))?;
    let ok = !host.is_empty()
        && !host.contains(['@', '?', '#', '\\'])
        && !host.contains(char::is_whitespace);
    ok.then(|| base.to_string())
}

pub fn read(path: &Path) -> Result<Kept, Refusal> {
    let no = |e: std::io::Error| Refusal::Unreadable(e.to_string());
    let f = std::fs::File::open(path).map_err(no)?;
    let mut bytes = vec![];
    f.take(doc::MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(no)?;
    let answer = Arc::new(doc::parse(&bytes)?);
    Ok(Kept {
        answer,
        bytes: Arc::new(bytes),
    })
}

/// Whether `new` may take the place of `old`.
pub fn may_replace(old: Option<&Kept>, new: &Kept, project: Option<&str>) -> Result<(), Refusal> {
    if new.answer.seq > 0 {
        return Ok(());
    }
    let known = old.map(|k| k.answer.project_id.as_str()).or(project);
    if known.is_some_and(|p| p != new.answer.project_id) {
        return Err(Refusal::OtherProject);
    }
    if let Some(o) = old {
        let (have, got) = (o.answer.seq, new.answer.seq);
        if got < have {
            return Err(Refusal::Older(have, got));
        }
        if got == have && o.answer != new.answer {
            return Err(Refusal::Changed(got));
        }
    }
    Ok(())
}

pub fn write(model: &Path, k: &Kept) -> std::io::Result<()> {
    crate::safe_file::write_atomic(&sidecar(model), &k.bytes)
}

/// Takes the kept answer away; the file it was read from stays.
pub fn remove(model: &Path) -> std::io::Result<()> {
    let p = sidecar(model);
    let mut bak = p.as_os_str().to_os_string();
    bak.push(".bak");
    let _ = std::fs::remove_file(PathBuf::from(bak));
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
