// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Connections of any material: member material classes for the connection params, and
//! typed proposals (base, bearing, end to face, hanger, splice, crossing, bracing) for a set
//! of members, each with the family its materials take and the reason.

use std::collections::{HashMap, HashSet};

use ddc_geom::steel::bar::seg_dist;
use ddc_geom::steel::joinery::{propose, propose_base, Joined, Mat, Topo};
use ddc_geom::steel::check::{check, errors};
use ddc_geom::member::{Member, Shape};
use ddc_geom::steel::{build, ConnKind, Params};
use rusqlite::Connection;

use crate::steel_conn::{conn_members, ends, SteelConnSpec};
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

/// The joints of a whole frame and what was left out, as (reason, count).
#[derive(Clone, Debug, Default)]
pub struct FrameJoints {
    pub specs: Vec<SteelConnSpec>,
    pub left: Vec<(String, usize)>,
}

impl FrameJoints {
    fn leave(&mut self, why: &str) {
        match self.left.iter_mut().find(|l| l.0 == why) {
            Some(l) => l.1 += 1,
            None => self.left.push((why.to_string(), 1)),
        }
    }
}

type Key = (String, i64);

/// The parameters with the largest bolts whose connection passes the detailing rules, if any:
/// small sections have no room for the bolts a kind takes by itself.
fn fitting(kind: ConnKind, ms: &[Member], base: &Params) -> Option<Params> {
    let bolts = [base.bolt, Some(0.016), Some(0.012)];
    bolts.into_iter().map(|bolt| Params { bolt, ..base.clone() }).find(|p| build(kind, ms, p).is_ok_and(|c| errors(&check(&c, ms)) == 0))
}

impl Model {
    /// One connection at every member end of the frame (at `level`, or all): what
    /// [`Model::steel_conn_candidates`] offers for steel, and for the ends it leaves out (beams on
    /// column tops, beams on beams, members of timber or precast concrete) the family their
    /// materials take. A kind that cannot be built there gives way to the next one that can.
    /// Cast in place concrete is monolithic and gets none unless `precast`.
    pub fn conn_frame(&self, level: Option<i64>, precast: bool) -> Result<FrameJoints, Error> {
        let built = conn_members(&self.db)?;
        let mats = mats(&self.db)?;
        let key = |b: &crate::structure::Built| (b.kind.to_string(), b.id);
        let mat = |k: &Key| mats.get(k).copied().unwrap_or(Mat::Steel);
        let mut out = FrameJoints::default();
        // a pair that shares a connection is joined, whatever else the connection holds
        let mut joined: HashSet<(Key, Key)> = HashSet::new();
        let pair = |a: &Key, b: &Key| if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
        let mark = |joined: &mut HashSet<(Key, Key)>, m: &[Key]| {
            for (i, a) in m.iter().enumerate() {
                joined.extend(m[i..].iter().map(|b| pair(a, b)));
            }
        };
        let at: Vec<_> = built.iter().map(|b| ends(&b.m)).collect();
        let size = |i: usize| {
            let (w, h) = built[i].m.shape.size();
            w.max(h)
        };
        let index: HashMap<Key, usize> = built.iter().enumerate().map(|(i, b)| (key(b), i)).collect();
        // the end of member `i` that stops at member `j`: one joint is enough for it
        let end_at = |i: usize, j: usize| -> Option<bool> {
            let ((a, b), (c, d)) = (at[i]?, at[j]?);
            let (p, q) = (seg_dist(c, d, a, a), seg_dist(c, d, b, b));
            (p.min(q) <= (size(i) + size(j)) / 2.0 + 0.05).then_some(q < p)
        };
        // a third member runs through the point where two meet in line: they frame into it
        let parted = |i: usize, j: usize| {
            let (Some((a, b)), Some((c, d))) = (at[i], at[j]) else { return false };
            let near = [(a, c), (a, d), (b, c), (b, d)].into_iter().min_by(|x, y| (x.0 - x.1).len().total_cmp(&(y.0 - y.1).len()));
            let (Some((p, _)), u) = (near, (b - a).normalized()) else { return false };
            (0..built.len()).any(|k| {
                let Some((e, f)) = at[k].filter(|_| k != i && k != j && built[k].kind != "brace") else { return false };
                let r = size(k) / 2.0 + 0.02;
                seg_dist(e, f, p, p) <= r && (e - p).len() > r && (f - p).len() > r && (f - e).normalized().dot(u).abs() < 0.9
            })
        };
        let mut held: HashSet<(usize, bool)> = HashSet::new();
        // what a connection settles: its pairs and the ends it holds; a gusset only those of
        // its braces, the beam and column at its corner still need their own joint
        let take = |joined: &mut HashSet<(Key, Key)>, held: &mut HashSet<(usize, bool)>, m: &[Key]| {
            let braces: Vec<&Key> = m.iter().filter(|k| k.0 == "brace").collect();
            if braces.is_empty() || m.len() < 3 {
                mark(joined, m);
            } else {
                for b in &braces {
                    joined.extend(m.iter().map(|k| pair(b, k)));
                }
            }
            let ix: Vec<usize> = m.iter().filter_map(|k| index.get(k).copied()).collect();
            if let Some((host, rest)) = ix.split_first() {
                let mine = rest.iter().filter(|i| braces.is_empty() || built[**i].kind == "brace");
                held.extend(mine.filter_map(|i| end_at(*i, *host).map(|e| (*i, e))));
            }
        };
        for (_, s) in self.steel_conns()? {
            take(&mut joined, &mut held, &s.members);
        }
        for mut s in self.steel_conn_candidates(None, level)? {
            // a brace end at a node of two hosts comes up with either: the first one has it
            let host = s.members.first().and_then(|k| index.get(k).copied());
            let braced = s.members.iter().any(|k| k.0 == "brace");
            s.members.retain(|k| {
                let end = host.zip(index.get(k).copied()).filter(|(h, i)| h != i && k.0 == "brace").and_then(|(h, i)| end_at(i, h).map(|e| (i, e)));
                end.is_none_or(|e| !held.contains(&e))
            });
            if s.members.len() < 2 || (braced && !s.members.iter().any(|k| k.0 == "brace")) {
                continue;
            }
            let steel = s.members.iter().all(|k| mat(k) == Mat::Steel);
            // a steel brace takes a gusset on any host; other pairs go by their materials below
            let gusset = s.members.iter().any(|k| k.0 == "brace" && mat(k) == Mat::Steel);
            if !(steel || gusset) {
                continue;
            }
            let ms: Vec<Member> = s.members.iter().filter_map(|k| built.iter().find(|b| key(b) == *k)).map(|b| b.m.clone()).collect();
            // a ball joins tubes; open sections meet by pairs below
            if s.kind == ConnKind::SphereNode && !ms.iter().all(|m| matches!(m.shape, Shape::Pipe { .. })) {
                continue;
            }
            let ix: Vec<usize> = s.members.iter().filter_map(|k| index.get(k).copied()).collect();
            if s.kind == ConnKind::BeamSplice && ix.len() == 2 && parted(ix[0], ix[1]) {
                continue;
            }
            if let Some(params) = fitting(s.kind, &ms, &s.params) {
                take(&mut joined, &mut held, &s.members);
                out.specs.push(SteelConnSpec { params, ..s });
            }
        }
        let posts: Vec<_> = built.iter().zip(&at).filter(|(b, _)| b.kind == "column").filter_map(|(b, e)| e.map(|e| (b.id, e))).collect();
        let view: Vec<Joined> = built
            .iter()
            .map(|b| Joined { m: &b.m, mat: mat(&key(b)), column: b.kind == "column", brace: b.kind == "brace" })
            .collect();
        for (i, b) in built.iter().enumerate() {
            let Some((foot, _)) = at[i] else { continue };
            let k = key(b);
            if b.kind != "column" || level.is_some_and(|l| l != b.level) || joined.contains(&pair(&k, &k)) {
                continue;
            }
            if posts.iter().any(|(id, (_, t))| *id != b.id && (*t - foot).len() < 0.02) {
                continue;
            }
            let p = propose_base(&view[i]);
            match p.kind {
                Some(kind) => out.specs.push(SteelConnSpec { level: b.level, kind, members: vec![k], params: p.params }),
                None => out.leave(&p.reason),
            }
        }
        // members whose boxes come near each other, found along x
        let mut order: Vec<(f64, f64, usize)> = (0..built.len())
            .filter_map(|i| at[i].map(|(a, b)| (a.x.min(b.x) - size(i), a.x.max(b.x) + size(i), i)))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        let mut near: Vec<(usize, usize)> = vec![];
        for (n, x) in order.iter().enumerate() {
            for y in order[n + 1..].iter().take_while(|y| y.0 <= x.1) {
                let (i, j) = (x.2.min(y.2), x.2.max(y.2));
                let (Some((a, b)), Some((c, d))) = (at[i], at[j]) else { continue };
                if seg_dist(a, b, c, d) <= size(i) + size(j) {
                    near.push((i, j));
                }
            }
        }
        near.sort_unstable();
        for (i, j) in near {
            let (ki, kj) = (key(&built[i]), key(&built[j]));
            if joined.contains(&pair(&ki, &kj)) || (built[i].kind == "column" && built[j].kind == "column" && view[i].mat == Mat::Concrete) {
                continue;
            }
            if built[i].kind == "brace" && built[j].kind == "brace" {
                continue;
            }
            let (Some((a, b)), Some((c, d))) = (at[i], at[j]) else { continue };
            if !precast && view[i].mat == Mat::Concrete && view[j].mat == Mat::Concrete {
                if propose(&view[i], &view[j]).is_some() {
                    out.leave("cast in place concrete: monolithic, joined by reinforcement");
                }
                continue;
            }
            let beams = built[i].kind == "beam" && built[j].kind == "beam";
            let meet = [(a, c), (a, d), (b, c), (b, d)].into_iter().find(|(p, q)| (*p - *q).len() <= size(i).max(size(j)) + 0.02);
            if let (true, Some((p, _))) = (beams, meet) {
                // two beams that end at one column are joined to it, not to each other
                let r = size(i).max(size(j));
                if posts.iter().any(|(_, (f, t))| seg_dist(*f, *t, p, p) <= r / 2.0 + 0.3) {
                    continue;
                }
            }
            let steel = view[i].mat == Mat::Steel && view[j].mat == Mat::Steel;
            let (u, v) = ((b - a).normalized(), (d - c).normalized());
            let (members, params, kinds) = match propose(&view[i], &view[j]) {
                Some(p) => {
                    let post = p.topo == Topo::Crossing && (view[i].column || view[j].column);
                    let Some(kind) = p.kind.filter(|_| !post) else { continue };
                    let pair = [&ki, &kj];
                    let members: Vec<Key> = p.order.iter().map(|k| pair[*k].clone()).collect();
                    let kinds = match kind {
                        // the end plate of a stiff knee for an inclined rafter, a fin plate else
                        ConnKind::PostCap if steel && u.z.abs().min(v.z.abs()) > 0.02 => vec![ConnKind::RigidEndPlate, ConnKind::Pinned, kind],
                        ConnKind::PostCap if steel => vec![ConnKind::Pinned, ConnKind::RigidEndPlate, kind],
                        // an end that lies on the other member, not against its face
                        ConnKind::Pinned if steel && beams && seg_dist(a, b, c, d) > 0.4 * (size(i) + size(j)) => vec![ConnKind::PurlinCleat, kind],
                        ConnKind::Pinned => vec![kind, ConnKind::RigidEndPlate, ConnKind::PurlinCleat],
                        ConnKind::MortiseTenon => vec![kind, ConnKind::BeamBracket],
                        _ => vec![kind],
                    };
                    (members, if steel { Params::default() } else { p.params }, kinds)
                }
                // two rafters that meet at an angle: a bolted end plate splice
                None if beams && steel && meet.is_some() && u.cross(v).normalized().z.abs() < 0.2 => {
                    (vec![ki.clone(), kj.clone()], Params::default(), vec![ConnKind::BeamSplice, ConnKind::RigidEndPlate])
                }
                // ends that meet across each other, a ridge or edge beam at a rafter end
                None if beams && steel && meet.is_some() && u.dot(v).abs() < 0.9 => {
                    let (sup, mem) = if size(i) >= size(j) { (&ki, &kj) } else { (&kj, &ki) };
                    (vec![sup.clone(), mem.clone()], Params::default(), vec![ConnKind::Pinned, ConnKind::RigidEndPlate])
                }
                None => continue,
            };
            let (sup, mem) = if members[0] == ki { (i, j) } else { (j, i) };
            let end = end_at(mem, sup).map(|e| (mem, e));
            if end.is_some_and(|e| held.contains(&e)) || (kinds.contains(&ConnKind::BeamSplice) && u.dot(v).abs() > 0.98 && parted(i, j)) {
                continue;
            }
            let lvl = built.iter().find(|b| key(b) == members[0]).map_or(built[i].level, |b| b.level);
            if level.is_some_and(|l| l != lvl) {
                continue;
            }
            let of = |k: &Key| if *k == ki { built[i].m.clone() } else { built[j].m.clone() };
            let ms: Vec<_> = members.iter().map(of).collect();
            let cut = kinds.iter().any(|k| k.cut_not_made().is_some());
            match kinds.into_iter().find_map(|k| fitting(k, &ms, &params).map(|p| (k, p))) {
                Some((kind, params)) => {
                    take(&mut joined, &mut held, &members);
                    out.specs.push(SteelConnSpec { level: lvl, kind, members, params });
                }
                None if cut => out.leave("timber lap: its notches are not modelled, the joint is left to the carpenter's drawing"),
                None => out.leave("no connection part fits these sections there"),
            }
        }
        Ok(out)
    }
}
