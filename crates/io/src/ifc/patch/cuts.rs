// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Openings for cuts by joined elements (`export::cuts`) in a source file against those the model
//! needs: a join has no row of an element, so no edit of one tells that it was made or taken away.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use ddc_model::fs::File;
use ddc_model::Model;

use super::lines::{guid_of, parse_ent, split_top, string_arg, upper, Stmts};
use super::{failed, PatchError};
use crate::ifc::export::cuts::{plan, Mark};
use crate::ifc::export::sink::{cuts_not_in, only_elsewhere};
use crate::ifc::import::cuts::OPEN;
use crate::job::{Progress, CANCELLED};

/// One opening to write: a new one, or one of the file whose body changed.
pub(super) struct Put {
    pub guid: String,
    /// GlobalId and row of the element it cuts.
    pub host: String,
    pub row: (String, i64),
    /// Row and GlobalId of the void form that cuts.
    pub form: Option<(i64, String)>,
}

#[derive(Default)]
pub(super) struct Sync {
    pub fresh: Vec<Put>,
    pub changed: Vec<Put>,
    /// GlobalIds of openings whose cut is gone.
    pub gone: Vec<String>,
    /// Lines for the report: cuts that are not in the file and never will be.
    pub left_out: Vec<String>,
}

impl Sync {
    pub fn is_empty(&self) -> bool {
        self.fresh.is_empty() && self.changed.is_empty() && self.gone.is_empty()
    }
}

/// The tags of the openings of `src` that stand for a cut, by GlobalId.
fn marks(src: &Path, ctl: Option<&Arc<Progress>>) -> Result<HashMap<String, Mark>, PatchError> {
    let mut st = Stmts::new(File::open(src).map_err(failed)?);
    let mut out = HashMap::new();
    let mut n = 0u32;
    while let Some(p) = st.next().map_err(failed)? {
        n = n.wrapping_add(1);
        if n % 4096 == 0 && ctl.is_some_and(|c| c.is_cancelled()) {
            return Err(failed(CANCELLED));
        }
        let Some(e) = parse_ent(p.body).filter(|e| e.ty.len() == 17 && upper(e.ty) == "IFCOPENINGELEMENT") else { continue };
        let tag = split_top(e.args).get(7).and_then(|v| string_arg(v));
        if let (Some(g), Some(m)) = (guid_of(e.args), tag.and_then(|t| Mark::parse(&t))) {
            out.insert(g.to_string(), m);
        }
    }
    Ok(out)
}

pub(super) fn sync(model: &Model, source: &str, src: &Path, ctl: Option<&Arc<Progress>>) -> Result<Sync, PatchError> {
    let want = plan(model).map_err(failed)?;
    let mut have = marks(src, ctl)?;
    // openings the import read as openings: they belong to their own rows
    let open: HashSet<String> = {
        let mut st = model.sql().prepare("SELECT guid FROM ext_part WHERE source=?1 AND part=?2").map_err(failed)?;
        let rows = st.query_map([source, OPEN], |r| r.get(0)).map_err(failed)?;
        rows.collect::<Result<_, _>>().map_err(failed)?
    };
    have.retain(|g, _| !open.contains(g));
    let mut lost = want.failed;
    let mut out = Sync::default();
    for c in want.cuts {
        let row = c.piece.host;
        if only_elsewhere(model, source, &row.0, row.1) {
            continue;
        }
        if open.contains(&c.guid) {
            lost.push(row);
            continue;
        }
        let form = c.form.is_some().then(|| (c.piece.by.1, c.mark.by.clone()));
        let put = Put { guid: c.guid, host: c.host, row, form };
        match have.remove(&put.guid) {
            Some(m) if m.same(&c.mark) => {}
            Some(_) => out.changed.push(put),
            None => out.fresh.push(put),
        }
    }
    out.gone = have.into_keys().collect();
    out.gone.sort();
    out.left_out = cuts_not_in(model, Some(source), &lost).map_err(failed)?;
    Ok(out)
}
