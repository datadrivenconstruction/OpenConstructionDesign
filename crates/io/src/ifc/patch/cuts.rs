// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Openings for cuts by joined elements (`export::cuts`) in a source file against those the model
//! needs: a join has no row of an element, so no edit of one tells that it was made or taken away.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use ddc_model::fs::File;
use ddc_model::source::CUT_PART;
use ddc_model::Model;

use super::lines::{guid_of, parse_ent, split_top, string_arg, upper, Stmts};
use super::{failed, PatchError};
use crate::ifc::export::cuts::{plan, Mark};
use crate::ifc::export::sink::{cuts_not_in, only_elsewhere};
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
    /// Every opening of ours the file holds once this is written, as `SourceRebase::cuts`.
    pub held: Vec<(String, String, String)>,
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

/// An opening of the file that is ours: the element it cuts, the `ext_part` key, the row cut.
struct Own {
    host: String,
    part: String,
    row: Option<(String, i64)>,
}

/// The openings an import read as a cut or a save wrote. One with our tag that is not among them
/// was read as an opening or a hole, also by a version that knew no cuts: it is not ours to change.
fn own(model: &Model, source: &str) -> Result<HashMap<String, Own>, PatchError> {
    let q = "SELECT p.guid, p.parent, p.part, r.kind, r.ref FROM ext_part p \
             LEFT JOIN ext_ref r ON r.source=p.source AND r.guid=p.parent \
             WHERE p.source=?1 AND substr(p.part, 1, 4)=?2";
    let mut st = model.sql().prepare(q).map_err(failed)?;
    let rows = st
        .query_map([source, CUT_PART], |r| {
            let row = r.get::<_, Option<String>>(3)?.zip(r.get::<_, Option<i64>>(4)?);
            Ok((r.get(0)?, Own { host: r.get(1)?, part: r.get(2)?, row }))
        })
        .map_err(failed)?;
    rows.collect::<Result<_, _>>().map_err(failed)
}

pub(super) fn sync(model: &Model, source: &str, src: &Path, ctl: Option<&Arc<Progress>>) -> Result<Sync, PatchError> {
    let want = plan(model).map_err(failed)?;
    let mut have = marks(src, ctl)?;
    let own = own(model, source)?;
    let mut lost = want.failed.clone();
    let mut out = Sync::default();
    for c in &want.cuts {
        let row = c.piece.host.clone();
        if only_elsewhere(model, source, &row.0, row.1) {
            continue;
        }
        let mark = have.remove(&c.guid);
        if mark.is_some() && !own.contains_key(&c.guid) {
            lost.push(row);
            continue;
        }
        let form = c.form.is_some().then(|| (c.piece.by.1, c.mark.by.clone()));
        let put = Put { guid: c.guid.clone(), host: c.host.clone(), row, form };
        out.held.push((c.host.clone(), format!("{CUT_PART}{}", c.mark.by), c.guid.clone()));
        match mark {
            Some(m) if m.same(&c.mark) => {}
            Some(_) => out.changed.push(put),
            None => out.fresh.push(put),
        }
    }
    for (g, o) in own.into_iter().filter(|(g, _)| have.contains_key(g)) {
        // a cut that cannot be made now: the file keeps the last one that could
        if o.row.is_some_and(|r| want.failed.contains(&r)) {
            out.held.push((o.host, o.part, g));
        } else {
            out.gone.push(g);
        }
    }
    out.gone.sort();
    out.left_out = cuts_not_in(model, Some(source), &lost).map_err(failed)?;
    Ok(out)
}
