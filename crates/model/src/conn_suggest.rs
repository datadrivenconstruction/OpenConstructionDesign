// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connections of any material: member material classes for the connection params, and
//! typed proposals (base, bearing, end to face, hanger, splice, crossing, bracing) for a set
//! of members, each with the family its materials take and the reason.

use std::collections::{HashMap, HashSet};

use ddc_geom::steel::joinery::{propose, propose_base, Joined, Mat, Topo};
use ddc_geom::steel::ConnKind;
use rusqlite::Connection;

use crate::steel_conn::{conn_members, SteelConnSpec};
use crate::{Error, Model};

/// Material class of every column, beam and brace by (kind, id).
pub(crate) fn mats(db: &Connection) -> Result<HashMap<(String, i64), Mat>, Error> {
    let mut out = HashMap::new();
    for (tbl, kind) in [("col", "column"), ("beam", "beam"), ("brace", "brace")] {
        let q = format!(
            "SELECT x.id, coalesce(t.material, '') FROM {tbl} x LEFT JOIN member_type t ON t.id = x.mtype"
        );
        let mut st = db.prepare(&q)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for r in rows {
            let (id, m) = r?;
            out.insert((kind.to_string(), id), Mat::of_material(&m));
        }
    }
    Ok(out)
}

/// Sets the member materials of a spec that does not name them (joinery families always,
/// steel families when a member is not steel).
pub(crate) fn fill_mats(db: &Connection, s: &mut SteelConnSpec) -> Result<(), Error> {
    if s.params.mat.is_none() {
        fill_from(&mats(db)?, s);
    }
    Ok(())
}

/// [`fill_mats`] with the materials already read.
pub(crate) fn fill_from(m: &HashMap<(String, i64), Mat>, s: &mut SteelConnSpec) {
    if s.params.mat.is_some() {
        return;
    }
    let v: Vec<Mat> = s.members.iter().map(|k| m.get(k).copied().unwrap_or(Mat::Steel)).collect();
    if s.kind.is_joinery() || v.iter().any(|x| *x != Mat::Steel) {
        s.params.mat = Some(v);
    }
}

/// A proposed connection: its topology, the spec to place (None when the materials take no
/// part, e.g. a monolithic concrete joint) and why.
#[derive(Clone, Debug)]
pub struct ConnSuggestion {
    pub topo: Topo,
    pub members: Vec<(String, i64)>,
    pub spec: Option<SteelConnSpec>,
    pub reason: String,
}

/// Most members a suggestion looks at (pairs grow with the square).
pub const SUGGEST_MAX: usize = 400;

impl Model {
    /// Material class of a column, beam or brace.
    pub fn member_mat(&self, kind: &str, id: i64) -> Result<Mat, Error> {
        Ok(mats(&self.db)?.get(&(kind.to_string(), id)).copied().unwrap_or(Mat::Steel))
    }

    /// Typed connections the members suggest (all, `only` these, or those at `level`),
    /// leaving out member sets that already have one.
    pub fn conn_suggest(
        &self,
        only: Option<&[(String, i64)]>,
        level: Option<i64>,
    ) -> Result<Vec<ConnSuggestion>, Error> {
        let built = conn_members(&self.db)?;
        let mats = mats(&self.db)?;
        let pick: Option<HashSet<(String, i64)>> = only.map(|o| o.iter().cloned().collect());
        let ms: Vec<_> = built
            .iter()
            .filter(|b| match &pick {
                Some(p) => p.contains(&(b.kind.to_string(), b.id)),
                None => level.is_none_or(|l| l == b.level),
            })
            .collect();
        if ms.len() > SUGGEST_MAX {
            return Err(Error::Invalid(format!(
                "{} members: name at most {SUGGEST_MAX} (a level or a selection)",
                ms.len()
            )));
        }
        let have: HashSet<Vec<(String, i64)>> = self
            .steel_conns()?
            .into_iter()
            .map(|(_, s)| {
                let mut v = s.members;
                v.sort();
                v
            })
            .collect();
        let key = |b: &crate::structure::Built| (b.kind.to_string(), b.id);
        let joined: Vec<Joined> = ms
            .iter()
            .map(|b| Joined {
                m: &b.m,
                mat: mats.get(&key(b)).copied().unwrap_or(Mat::Steel),
                column: b.kind == "column",
                brace: b.kind == "brace",
            })
            .collect();
        let mut out = vec![];
        let mut push = |refs: Vec<(String, i64)>, level: i64, p: ddc_geom::steel::joinery::Proposal| {
            let mut sorted = refs.clone();
            sorted.sort();
            if have.contains(&sorted) {
                return;
            }
            out.push(ConnSuggestion {
                topo: p.topo,
                spec: p.kind.map(|kind: ConnKind| SteelConnSpec {
                    level,
                    kind,
                    members: refs.clone(),
                    params: p.params.clone(),
                }),
                members: refs,
                reason: p.reason,
            });
        };
        // column feet with no column under them
        for (i, b) in ms.iter().enumerate() {
            if b.kind != "column" {
                continue;
            }
            let Some((foot, _)) = crate::steel_conn::ends(&b.m) else { continue };
            let below = built.iter().any(|o| {
                o.kind == "column"
                    && o.id != b.id
                    && crate::steel_conn::ends(&o.m).is_some_and(|(_, t)| (t - foot).len() < 0.02)
            });
            if !below {
                push(vec![key(b)], b.level, propose_base(&joined[i]));
            }
        }
        for i in 0..ms.len() {
            for j in i + 1..ms.len() {
                if let Some(p) = propose(&joined[i], &joined[j]) {
                    let pair = [ms[i], ms[j]];
                    let refs: Vec<(String, i64)> = p.order.iter().map(|k| key(pair[*k])).collect();
                    let level = pair[p.order[0]].level;
                    push(refs, level, p);
                }
            }
        }
        Ok(out)
    }
}
