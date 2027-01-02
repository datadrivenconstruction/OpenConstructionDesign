// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Repeated clashes: grouping by system and element type, and one bulk fix per group (one undo).

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use ddc_geom::math::v3;
use ddc_geom::mep::clash::{Aabb, Body};
use rusqlite::OptionalExtension;

use super::clash_set::{
    cat_of, is_mep, net_bodies, ClashFix, ClashHit, ClashInput, ClashItem, ClashParams, ClashSide, ClashStatus, ElKey,
    CLASH_CATS,
};
use crate::{Error, Model, RunSpec};

/// Sleeve clearance around a pipe of this outer size or less; bigger runs get `SLEEVE_CLEAR`.
const SMALL_PIPE: f64 = 0.065;
const SMALL_PIPE_CLEAR: f64 = 0.025;
const SLEEVE_CLEAR: f64 = 0.05;
/// Bulk sleeves are cut in whole steps of this size.
pub const SLEEVE_STEP: f64 = 0.05;
/// Ends this close are one joint for the network (wider than its own tolerance).
const JOINT: f64 = 0.01;
/// A run sloping more than this is a riser, not a run to jog past.
const JOG_MAX_SLOPE: f64 = 0.1;
/// With no ceiling under a run, a jog down keeps this clear height above the floor.
pub const CLEAR_HEIGHT: f64 = 2.1;
/// Who gives way at a run x run crossing, the first never moves.
pub const GIVE_WAY: &str = "gravity drainage > ducts > pipes > trays and conduits";

/// What a bulk fix does to every crossing of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkMode {
    /// Void opening in a wall or a hole in a slab.
    Sleeve,
    /// The run jogs over the obstacle.
    JogUp,
    /// The run jogs under the obstacle.
    JogDown,
    /// Run x run: the run with the lower priority jogs over, else under, the other inside the
    /// ceiling void; run x structure: as `JogUp`.
    Jog,
}

impl BulkMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "sleeve" | "opening" => Some(BulkMode::Sleeve),
            "jog_up" | "up" => Some(BulkMode::JogUp),
            "jog_down" | "down" => Some(BulkMode::JogDown),
            "jog" | "auto" => Some(BulkMode::Jog),
            _ => None,
        }
    }
}

/// One side of a repeated finding: the category and the system (runs) or type (walls, slabs).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupSide {
    pub cat: String,
    pub of: Option<i64>,
}

/// Same system x same element type: a network side first, otherwise in name order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClashGroupKey {
    pub a: GroupSide,
    pub b: GroupSide,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClashGroup {
    pub key: ClashGroupKey,
    /// Positions in the input list.
    pub items: Vec<usize>,
}

/// Counts of a bulk fix; `skipped` names each pair that stays, with the reason.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BulkReport {
    pub found: usize,
    pub fixed: usize,
    pub skipped: Vec<(ElKey, ElKey, String)>,
}

fn side_sql(cat: &str) -> Option<(&'static str, &'static str)> {
    if is_mep(cat) {
        return Some(("SELECT system FROM mep_run WHERE id=?1", "SELECT name FROM mep_system WHERE id=?1"));
    }
    match cat {
        "wall" => Some(("SELECT wtype FROM wall WHERE id=?1", "SELECT name FROM wall_type WHERE id=?1")),
        "slab" => Some(("SELECT stype FROM slab WHERE id=?1", "SELECT name FROM slab_type WHERE id=?1")),
        _ => None,
    }
}

fn members_sql(cat: &str) -> Option<&'static str> {
    if is_mep(cat) {
        return Some("SELECT id FROM mep_run WHERE system=?1");
    }
    match cat {
        "wall" => Some("SELECT id FROM wall WHERE wtype=?1"),
        "slab" => Some("SELECT id FROM slab WHERE stype=?1"),
        _ => None,
    }
}

fn item_of(h: &ClashHit) -> ClashItem {
    ClashItem {
        test: String::new(),
        a: h.a.clone(),
        b: h.b.clone(),
        status: ClashStatus::New,
        comment: String::new(),
        volume: h.volume,
        lo: h.lo,
        hi: h.hi,
        level: h.level,
        present: true,
        first_run: 0,
        last_run: 0,
    }
}

/// Whether point `e` lies on the path `on`.
fn on_path(e: &(f64, f64, f64), on: &[(f64, f64, f64)]) -> bool {
    on.windows(2).any(|w| {
        let (a, b) = (v3(w[0].0, w[0].1, w[0].2), v3(w[1].0, w[1].1, w[1].2));
        let (d, r) = (b - a, v3(e.0, e.1, e.2) - a);
        let t = (r.dot(d) / d.dot(d).max(1e-18)).clamp(0.0, 1.0);
        (r - d * t).len() < JOINT
    })
}

/// An end of one run lies on the other.
fn joined(a: &[(f64, f64, f64)], b: &[(f64, f64, f64)]) -> bool {
    let touches = |p: &[(f64, f64, f64)], on: &[(f64, f64, f64)]| {
        [p.first(), p.last()].into_iter().flatten().any(|e| on_path(e, on))
    };
    touches(a, b) || touches(b, a)
}

/// XY distance from point `q` to segment `p0`-`p1`.
fn seg_dist(q: (f64, f64), p0: (f64, f64, f64), p1: (f64, f64, f64)) -> f64 {
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    let dd = dx * dx + dy * dy;
    let t = if dd > 1e-18 {
        (((q.0 - p0.0) * dx + (q.1 - p0.1) * dy) / dd).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p0.0 + dx * t - q.0).powi(2) + (p0.1 + dy * t - q.1).powi(2)).sqrt()
}

/// Clash key to the key of the element's table (`pipe` 7 -> `mep_run` 7).
pub fn clash_model_key(k: &ElKey) -> ElKey {
    match k.0.as_str() {
        "column" => ("col".to_string(), k.1),
        "footing" => ("iso_footing".to_string(), k.1),
        c if is_mep(c) => ("mep_run".to_string(), k.1),
        _ => k.clone(),
    }
}

/// Every solid and run a jog is weighed against, read once for a whole group of fixes.
pub(crate) type JogScene = OnceCell<Option<ClashInput>>;

impl Model {
    /// Table key back to the clash key (`mep_run` 7 -> `pipe` 7).
    pub fn clash_key_of(&self, k: &ElKey) -> Result<ElKey, Error> {
        Ok(match k.0.as_str() {
            "col" => ("column".to_string(), k.1),
            "iso_footing" => ("footing".to_string(), k.1),
            "mep_run" => {
                let d: String = self.db.query_row("SELECT domain FROM mep_run WHERE id=?1", [k.1], |r| r.get(0))?;
                let d = ddc_geom::mep::Domain::parse(&d)
                    .ok_or_else(|| Error::Invalid(format!("mep_run {}: unknown domain", k.1)))?;
                (super::clash_set::cat_of(d).to_string(), k.1)
            }
            _ => k.clone(),
        })
    }

    /// The category and system or type of one element.
    pub fn clash_group_side(&self, k: &ElKey) -> Result<GroupSide, Error> {
        let of = match side_sql(&k.0) {
            Some((q, _)) => self.db.query_row(q, [k.1], |r| r.get(0)).optional()?,
            None => None,
        };
        Ok(GroupSide { cat: k.0.clone(), of })
    }

    /// Name of the system or type of a side; `None` for a bare category.
    pub fn clash_side_name(&self, s: &GroupSide) -> Result<Option<String>, Error> {
        match (side_sql(&s.cat), s.of) {
            (Some((_, q)), Some(id)) => Ok(self.db.query_row(q, [id], |r| r.get(0)).optional()?),
            _ => Ok(None),
        }
    }

    pub fn clash_group_key(&self, a: &ElKey, b: &ElKey) -> Result<ClashGroupKey, Error> {
        let (sa, sb) = (self.clash_group_side(a)?, self.clash_group_side(b)?);
        let swap = match (is_mep(&a.0), is_mep(&b.0)) {
            (false, true) => true,
            (true, false) => false,
            _ => sb < sa,
        };
        Ok(if swap {
            ClashGroupKey { a: sb, b: sa }
        } else {
            ClashGroupKey { a: sa, b: sb }
        })
    }

    /// Repeated findings together: the biggest group first.
    pub fn clash_groups(&self, pairs: &[(ElKey, ElKey)]) -> Result<Vec<ClashGroup>, Error> {
        let mut at: HashMap<ClashGroupKey, usize> = HashMap::new();
        let mut out: Vec<ClashGroup> = vec![];
        for (i, (a, b)) in pairs.iter().enumerate() {
            let key = self.clash_group_key(a, b)?;
            let g = *at.entry(key.clone()).or_insert_with(|| {
                out.push(ClashGroup { key, items: vec![] });
                out.len() - 1
            });
            out[g].items.push(i);
        }
        out.sort_by(|x, y| y.items.len().cmp(&x.items.len()).then_with(|| x.key.cmp(&y.key)));
        Ok(out)
    }

    fn group_side(&self, s: &GroupSide) -> Result<ClashSide, Error> {
        let mut side = ClashSide::cats(&[super::clash_cat_of(&s.cat)]);
        if let (Some(q), Some(of)) = (members_sql(&s.cat), s.of) {
            let mut st = self.db.prepare(q)?;
            let ids = st.query_map([of], |r| r.get::<_, i64>(0))?;
            let mut only = vec![];
            for id in ids {
                only.push((s.cat.clone(), id?));
            }
            side.only = Some(only);
        }
        Ok(side)
    }

    /// Current crossings of a group, the network side as `a`.
    pub fn clash_group_hits(&self, key: &ClashGroupKey) -> Result<Vec<ClashHit>, Error> {
        let p = ClashParams {
            a: self.group_side(&key.a)?,
            b: self.group_side(&key.b)?,
            ..ClashParams::default()
        };
        let mut seen = std::collections::HashSet::new();
        let mut hits = vec![];
        for h in self.clash_find(&p)? {
            // a group of one system against itself finds each pair from both sides
            let pair = if h.a <= h.b { (h.a.clone(), h.b.clone()) } else { (h.b.clone(), h.a.clone()) };
            if seen.insert(pair) && self.clash_group_key(&h.a, &h.b)? == *key {
                hits.push(h);
            }
        }
        Ok(hits)
    }

    /// Refuses a reroute whose network could not be built (stored, it would export no IFC),
    /// and one that makes the clashes no better: into a new element, or as many as before.
    /// A network that already cannot be built is not held against the fix.
    pub(crate) fn jog_buildable(&self, fix: &ClashFix, scene: &JogScene) -> Result<(), Error> {
        let ClashFix::Reroute { run, spec } = fix else { return Ok(()) };
        let spec = super::dedup_points(spec)?;
        let old = self.mep_run(*run)?;
        let near = self.jog_near(*run, old.system, &spec.points)?;
        let specs: Vec<RunSpec> = near.iter().map(|&id| self.mep_run(id)).collect::<Result<_, _>>()?;
        // a branch in the middle of the stretch that moves would be left hanging where it was
        for (id, s) in near.iter().zip(&specs).filter(|(id, _)| *id != run) {
            let ends = [s.points.first(), s.points.last()];
            if ends.into_iter().flatten().any(|e| on_path(e, &old.points) && !on_path(e, &spec.points)) {
                let cat = cat_of(s.section.domain);
                return Err(Error::Invalid(format!("jog refused, {cat}:{id} joins the stretch that would move")));
            }
        }
        let ports = self.ports_now()?;
        let build = |new: Option<&RunSpec>, strict: Option<i64>| {
            let specs = near
                .iter()
                .zip(&specs)
                .map(|(id, s)| new.filter(|_| id == run).unwrap_or(s).clone())
                .collect();
            self.network_of(near.clone(), specs, &ports.all, strict)
        };
        // a proposed route is built as drawn, unless the old one could not be either
        if let Err(e) = build(Some(&spec), Some(*run)) {
            if build(None, Some(*run)).is_ok() {
                return Err(Error::Invalid(format!("jog refused, the new route cannot be built: {e}")));
            }
        }
        let now = build(None, None);
        let new = match build(Some(&spec), None) {
            Ok(n) => n,
            Err(e) if now.is_ok() => {
                return Err(Error::Invalid(format!("jog refused, the new route cannot be built: {e}")))
            }
            Err(_) => return Ok(()),
        };
        let Ok(now) = now else { return Ok(()) };
        let Some(scene) = scene.get_or_init(|| self.jog_scene()) else { return Ok(()) };
        let key = (cat_of(old.section.domain).to_string(), *run);
        // a run joined to it shares the fitting there: no clash
        let own: HashSet<ElKey> = near
            .iter()
            .zip(&specs)
            .filter(|(id, s)| *id != run && (joined(&old.points, &s.points) || joined(&spec.points, &s.points)))
            .map(|(id, s)| (cat_of(s.section.domain).to_string(), *id))
            .collect();
        let met = |net: &super::MepNetwork| -> HashSet<ElKey> {
            match net_bodies(net, 0.0, |r| r == *run).pop() {
                Some((_, body)) => scene.met_by(&key, body).into_iter().filter(|k| !own.contains(k)).collect(),
                None => HashSet::new(),
            }
        };
        let (before, after) = (met(&now), met(&new));
        if let Some(k) = after.iter().filter(|k| !before.contains(*k)).min() {
            return Err(Error::Invalid(format!("jog refused, the new route would run into {}:{}", k.0, k.1)));
        }
        if !before.is_empty() && after.len() >= before.len() {
            return Err(Error::Invalid(format!("jog refused, it clears no clash: {} before and after", before.len())));
        }
        Ok(())
    }

    fn jog_scene(&self) -> Option<ClashInput> {
        let p = ClashParams {
            a: ClashSide::cats(&[]),
            b: ClashSide::cats(&CLASH_CATS),
            tolerance: 0.01,
            clearance: false,
        };
        self.clash_input(&p).ok()
    }

    /// The body of run `run` as it is stored now.
    fn jog_body(&self, run: i64) -> Result<Option<(ElKey, Body)>, Error> {
        let spec = self.mep_run(run)?;
        let near = self.jog_near(run, spec.system, &spec.points)?;
        let specs: Vec<RunSpec> = near.iter().map(|&id| self.mep_run(id)).collect::<Result<_, _>>()?;
        let ports = self.ports_now()?;
        let key = (cat_of(spec.section.domain).to_string(), run);
        let Ok(net) = self.network_of(near, specs, &ports.all, None) else { return Ok(None) };
        Ok(net_bodies(&net, 0.0, |r| r == run).pop().map(|(_, body)| (key, body)))
    }

    /// The runs whose fittings a new route `points` of `run` can change: two joints away, or the
    /// whole system when it has a fall, where ends one over the other in plan are one joint.
    pub(crate) fn jog_near(&self, run: i64, system: i64, points: &[(f64, f64, f64)]) -> Result<Vec<i64>, Error> {
        let all: Vec<(i64, Vec<(f64, f64, f64)>, f64)> = {
            let mut st = self.db.prepare_cached("SELECT id, points, slope FROM mep_run WHERE system=?1 ORDER BY id")?;
            let rows = st.query_map([system], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))
            })?;
            let read: Result<Vec<_>, _> = rows
                .map(|r| r.map(|(id, p, slope)| (id, super::parse_points(&p).unwrap_or_default(), slope)))
                .collect();
            read?
        };
        if all.iter().any(|r| r.2 != 0.0) {
            return Ok(all.iter().map(|r| r.0).collect());
        }
        let mut near = vec![run];
        for _ in 0..2 {
            let shapes: Vec<&[(f64, f64, f64)]> = all
                .iter()
                .filter(|r| near.contains(&r.0))
                .map(|r| r.1.as_slice())
                .chain([points])
                .collect();
            let more: Vec<i64> = all
                .iter()
                .filter(|r| !near.contains(&r.0) && shapes.iter().any(|s| joined(s, &r.1)))
                .map(|r| r.0)
                .collect();
            near.extend(more);
        }
        near.sort_unstable();
        Ok(near)
    }

    fn bulk_one(&self, it: &ClashItem, mode: BulkMode, gap: f64, scene: &JogScene) -> Result<ClashFix, Error> {
        let fix = self.bulk_plan(it, mode, gap, scene)?;
        // two runs: the run that gives way has been tried already
        if !(is_mep(&it.a.0) && is_mep(&it.b.0)) {
            self.jog_buildable(&fix, scene)?;
        }
        Ok(fix)
    }

    fn bulk_plan(&self, it: &ClashItem, mode: BulkMode, gap: f64, scene: &JogScene) -> Result<ClashFix, Error> {
        let two = is_mep(&it.a.0) && is_mep(&it.b.0);
        match mode {
            BulkMode::Sleeve => self.clash_fix_sleeve_sized(it, gap),
            BulkMode::JogUp if two => self.give_way_in(it, Some(true), gap, scene),
            BulkMode::JogDown if two => self.give_way_in(it, Some(false), gap, scene),
            BulkMode::JogUp => self.clash_fix_reroute(it, true, gap),
            BulkMode::JogDown => self.clash_fix_reroute(it, false, gap),
            BulkMode::Jog if two => self.give_way_in(it, None, gap, scene),
            BulkMode::Jog => self.clash_fix_reroute(it, true, gap),
        }
    }

    /// Clearance of a sleeve by rule: 25 mm around pipes up to DN50, 50 mm around bigger pipes,
    /// ducts, trays and conduits.
    pub fn sleeve_clearance(&self, item: &ClashItem) -> Result<f64, Error> {
        let run = [&item.a, &item.b]
            .into_iter()
            .find(|k| is_mep(&k.0))
            .ok_or_else(|| Error::Invalid("sleeve: no network run in the pair".into()))?;
        let (w, h) = self.mep_run(run.1)?.section.envelope().wh();
        let c = if run.0 == "pipe" && w.max(h) <= SMALL_PIPE { SMALL_PIPE_CLEAR } else { SLEEVE_CLEAR };
        Ok(c)
    }

    /// A bulk sleeve: clearance by rule, sizes rounded up to whole `SLEEVE_STEP`s.
    pub fn clash_fix_sleeve_sized(&self, item: &ClashItem, gap: f64) -> Result<ClashFix, Error> {
        let c = self.sleeve_clearance(item)?.max(gap);
        self.sleeve_fix(item, c, SLEEVE_STEP)
    }

    /// Rank of a run at a run x run crossing: 0 gravity drainage (never moves) .. 3 trays.
    pub fn give_way_rank(&self, k: &ElKey) -> Result<u8, Error> {
        let (kind, slope): (String, f64) = self.db.query_row(
            "SELECT s.kind, r.slope FROM mep_run r JOIN mep_system s ON s.id=r.system WHERE r.id=?1",
            [k.1],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(match k.0.as_str() {
            "pipe" if slope != 0.0 || kind == ddc_geom::mep::SystemKind::Sanitary.name() => 0,
            "duct" => 1,
            "pipe" => 2,
            _ => 3,
        })
    }

    /// Free height for services at point `xy` around height `z`: the top of the ceiling under it
    /// (else `CLEAR_HEIGHT` above the floor), with what bounds it, and the underside of the slab
    /// above. `None`: nothing modelled on that side.
    pub fn service_void(&self, xy: (f64, f64), z: f64) -> Result<(Option<(f64, &'static str)>, Option<f64>), Error> {
        let near = |b: [f64; 4]| xy.0 >= b[0] && xy.0 <= b[2] && xy.1 >= b[1] && xy.1 <= b[3];
        let (mut above, mut floor): (Option<f64>, Option<f64>) = (None, None);
        let mut st = self.db.prepare(
            "SELECT s.id, l.elevation+s.offset, \
             COALESCE((SELECT SUM(thickness) FROM slab_type_layer WHERE stype=s.stype),0), \
             MIN(v.x),MIN(v.y),MAX(v.x),MAX(v.y) FROM slab s JOIN level l ON l.id=s.level \
             JOIN slab_vertex v ON v.slab=s.id AND v.ring=0 GROUP BY s.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, [r.get::<_, f64>(3)?, r.get(4)?, r.get(5)?, r.get(6)?]))
        })?;
        for row in rows {
            let (id, top, t, b) = row?;
            // by the outline (and its openings), not the bounding box: an L-shaped slab does not cover its notch
            if !near(b) || !in_rings(&crate::slabs::rings(&self.db, id)?, xy) {
                continue;
            }
            if top - t >= z - 1e-9 {
                above = Some(above.map_or(top - t, |a: f64| a.min(top - t)));
            } else if top <= z {
                floor = Some(floor.map_or(top, |f: f64| f.max(top)));
            }
        }
        let mut ceil: Option<f64> = None;
        let mut sc = self.db.prepare(
            "SELECT c.id,MIN(v.x),MIN(v.y),MAX(v.x),MAX(v.y) FROM ceiling c \
             JOIN ceiling_vertex v ON v.ceiling=c.id AND v.ring=0 GROUP BY c.id",
        )?;
        let ids = sc.query_map([], |r| Ok((r.get::<_, i64>(0)?, [r.get::<_, f64>(1)?, r.get(2)?, r.get(3)?, r.get(4)?])))?;
        for row in ids {
            let (id, b) = row?;
            if !near(b) || !in_rings(&crate::shafts::ceiling_rings(&self.db, id)?, xy) {
                continue;
            }
            let (_, z1) = crate::shafts::ceiling_z(&self.db, id)?;
            // only this storey's ceiling: one hanging below the floor of the run belongs to the storey under it
            if z1 <= z + 1e-9 && floor.is_none_or(|f| z1 >= f - 1e-9) {
                ceil = Some(ceil.map_or(z1, |c: f64| c.max(z1)));
            }
        }
        let below = match (ceil, floor) {
            (Some(c), _) => Some((c, "the ceiling top")),
            (None, Some(f)) => Some((f + CLEAR_HEIGHT, "the clear height above the floor")),
            _ => None,
        };
        Ok((below, above))
    }

    /// Finds the group "system `system` through type `through`" (a wall or slab type) or
    /// "system `system` x system `with`" by names. `cat` picks the runs of a system that holds
    /// several kinds.
    pub fn clash_group_named(
        &self,
        system: &str,
        cat: Option<&str>,
        through: Option<&str>,
        with: Option<&str>,
    ) -> Result<ClashGroupKey, Error> {
        let a = self.run_side(system, cat)?;
        let b = match (through, with) {
            (Some(t), None) => {
                let wall: Option<i64> =
                    self.db.query_row("SELECT id FROM wall_type WHERE name=?1", [t], |r| r.get(0)).optional()?;
                let slab: Option<i64> =
                    self.db.query_row("SELECT id FROM slab_type WHERE name=?1", [t], |r| r.get(0)).optional()?;
                match (wall, slab) {
                    (Some(id), _) => GroupSide { cat: "wall".into(), of: Some(id) },
                    (None, Some(id)) => GroupSide { cat: "slab".into(), of: Some(id) },
                    _ => {
                        let names = self.names_like("SELECT name FROM wall_type UNION SELECT name FROM slab_type")?;
                        return Err(Error::Invalid(format!("no wall or slab type named {t}; types: {names}")));
                    }
                }
            }
            (None, Some(w)) => self.run_side(w, None)?,
            _ => return Err(Error::Invalid("give through (a wall or slab type) or with (another system), one of them".into())),
        };
        let swap = b.cat != "wall" && b.cat != "slab" && b < a;
        Ok(if swap { ClashGroupKey { a: b, b: a } } else { ClashGroupKey { a, b } })
    }

    fn names_like(&self, sql: &str) -> Result<String, Error> {
        let mut st = self.db.prepare(&format!("{sql} ORDER BY 1 LIMIT 11"))?;
        let mut v: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        if v.len() > 10 {
            v[10] = "...".into();
        }
        Ok(if v.is_empty() { "none".into() } else { v.join(", ") })
    }

    /// The runs of one system as a group side.
    fn run_side(&self, system: &str, cat: Option<&str>) -> Result<GroupSide, Error> {
        let id: Option<i64> =
            self.db.query_row("SELECT id FROM mep_system WHERE name=?1", [system], |r| r.get(0)).optional()?;
        let Some(id) = id else {
            let names = self.names_like("SELECT name FROM mep_system")?;
            return Err(Error::Invalid(format!("no system named {system}; systems: {names}")));
        };
        let mut st = self.db.prepare("SELECT DISTINCT domain FROM mep_run WHERE system=?1 ORDER BY 1")?;
        let mut cats: Vec<&'static str> = vec![];
        for d in st.query_map([id], |r| r.get::<_, String>(0))? {
            if let Some(d) = ddc_geom::mep::Domain::parse(&d?) {
                cats.push(super::clash_set::cat_of(d));
            }
        }
        let pick = match (cat, cats.as_slice()) {
            (_, []) => return Err(Error::Invalid(format!("system {system} has no runs"))),
            (Some(c), _) if cats.iter().any(|x| *x == c) => c,
            (Some(c), _) => return Err(Error::Invalid(format!("system {system} has no {c} runs; it has {}", cats.join(", ")))),
            (None, [one]) => *one,
            (None, _) => {
                return Err(Error::Invalid(format!(
                    "system {system} holds {} runs: give category",
                    cats.join(" and ")
                )))
            }
        };
        Ok(GroupSide { cat: pick.to_string(), of: Some(id) })
    }

    /// What `clash_bulk_apply` would do, without changing the model. Each crossing is planned
    /// alone, so two crossings sharing a sleeve may count twice here.
    pub fn clash_bulk_preview(
        &self,
        key: &ClashGroupKey,
        mode: BulkMode,
        gap: f64,
    ) -> Result<BulkReport, Error> {
        let hits = self.clash_group_hits(key)?;
        let mut r = BulkReport { found: hits.len(), ..BulkReport::default() };
        let scene = JogScene::new();
        for h in &hits {
            match self.bulk_one(&item_of(h), mode, gap, &scene) {
                Ok(_) => r.fixed += 1,
                Err(e) => r.skipped.push((h.a.clone(), h.b.clone(), e.to_string())),
            }
        }
        Ok(r)
    }

    /// Fixes every crossing of a group as one undo step; each fix is planned on the model as
    /// the previous ones left it. Nothing fixable: an error and no undo step.
    pub fn clash_bulk_apply(
        &mut self,
        key: &ClashGroupKey,
        mode: BulkMode,
        gap: f64,
    ) -> Result<BulkReport, Error> {
        self.atomic("clash_bulk_fix", |m| m.clash_bulk_run(key, mode, gap))
    }

    /// Body of `clash_bulk_apply` for a caller that already holds the operation (a plan step).
    pub(crate) fn clash_bulk_run(
        &mut self,
        key: &ClashGroupKey,
        mode: BulkMode,
        gap: f64,
    ) -> Result<BulkReport, Error> {
        {
            let m = self;
            let hits = m.clash_group_hits(key)?;
            let mut r = BulkReport { found: hits.len(), ..BulkReport::default() };
            let mut scene = JogScene::new();
            for h in &hits {
                match m.bulk_one(&item_of(h), mode, gap, &scene) {
                    Ok(f) => {
                        if let ClashFix::Reroute { run, spec } = &f {
                            // weighed already
                            m.update_mep_run(*run, spec)?;
                            if let Some(Some(s)) = scene.get_mut() {
                                if let Some((key, body)) = m.jog_body(*run)? {
                                    s.replace(&key, body);
                                }
                            }
                        } else {
                            m.apply_clash_fix(&f)?;
                        }
                        r.fixed += 1;
                    }
                    Err(e) => r.skipped.push((h.a.clone(), h.b.clone(), e.to_string())),
                }
            }
            if r.fixed == 0 {
                let why = r.skipped.first().map_or("no crossings left".to_string(), |s| s.2.clone());
                return Err(Error::Invalid(format!("bulk fix: nothing fixed: {why}")));
            }
            Ok(r)
        }
    }

    /// Two runs crossing, `up` given: as `clash_fix_give_way` in that direction only.
    pub(crate) fn clash_fix_jog(&self, item: &ClashItem, up: bool, gap: f64) -> Result<ClashFix, Error> {
        self.clash_fix_give_way(item, Some(up), gap)
    }

    /// Two runs crossing: the run of lower priority (`GIVE_WAY`; same priority: the smaller
    /// section) jogs past the other with a short hump at the crossing, over it (`up`), under it,
    /// or over then under (`None`), inside the ceiling void. Same priority: if it cannot, the
    /// other one tries. The run of higher priority never moves; no room is an error with the reason.
    pub fn clash_fix_give_way(&self, item: &ClashItem, up: Option<bool>, gap: f64) -> Result<ClashFix, Error> {
        self.give_way_in(item, up, gap, &JogScene::new())
    }

    fn give_way_in(&self, item: &ClashItem, up: Option<bool>, gap: f64, scene: &JogScene) -> Result<ClashFix, Error> {
        let area = |k: &ElKey| -> Result<f64, Error> {
            let (w, h) = self.mep_run(k.1)?.section.envelope().wh();
            Ok(w * h)
        };
        let (ra, rb) = (self.give_way_rank(&item.a)?, self.give_way_rank(&item.b)?);
        let a_moves = if ra != rb { ra > rb } else { area(&item.b)? >= area(&item.a)? };
        let (first, second) = if a_moves { (&item.a, &item.b) } else { (&item.b, &item.a) };
        let c = ((item.lo[0] + item.hi[0]) / 2.0, (item.lo[1] + item.hi[1]) / 2.0);
        let corners = [(item.lo[0], item.lo[1]), (item.lo[0], item.hi[1]), (item.hi[0], item.lo[1]), (item.hi[0], item.hi[1])];
        let try_one = |mover: &ElKey, other: &ElKey, up: bool| -> Result<ClashFix, Error> {
            let o = self.mep_run(other.1)?;
            let (_, oh) = o.section.envelope().wh();
            let seg = o
                .points
                .windows(2)
                .min_by(|x, y| seg_dist(c, x[0], x[1]).total_cmp(&seg_dist(c, y[0], y[1])))
                .ok_or_else(|| Error::Invalid("jog: the other run has no segment".into()))?;
            let (p0, p1) = (seg[0], seg[1]);
            let lxy = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
            // a drain falls a little along its run; a riser is no obstacle to hump over
            if lxy < 1e-6 || (p1.2 - p0.2).abs() > JOG_MAX_SLOPE * lxy {
                return Err(Error::Invalid("jog: the other run is not horizontal at the crossing".into()));
            }
            let z_at = |q: (f64, f64)| {
                let t = (((q.0 - p0.0) * (p1.0 - p0.0) + (q.1 - p0.1) * (p1.1 - p0.1)) / (lxy * lxy)).clamp(0.0, 1.0);
                p0.2 + (p1.2 - p0.2) * t
            };
            let zs = corners.map(z_at);
            let (z0, z1) = (zs.iter().cloned().fold(f64::INFINITY, f64::min), zs.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
            let ob = Aabb::of([v3(item.lo[0], item.lo[1], z0 - oh / 2.0), v3(item.hi[0], item.hi[1], z1 + oh / 2.0)]);
            let fix = self.reroute_around(mover.1, &ob, up, gap)?;
            let m = self.mep_run(mover.1)?;
            let (_, mh) = m.section.envelope().wh();
            let zm = m
                .points
                .windows(2)
                .min_by(|x, y| seg_dist(c, x[0], x[1]).total_cmp(&seg_dist(c, y[0], y[1])))
                .map_or(z0, |s| s[0].2);
            let (below, above) = self.service_void(c, zm)?;
            if up {
                let top = ob.max.z + gap + mh;
                if let Some(a) = above.filter(|a| top > a + 1e-9) {
                    return Err(Error::Invalid(format!(
                        "jog up: no room in the ceiling void: the {} would reach {top:.3} m, the slab above starts at {a:.3} m",
                        mover.0
                    )));
                }
            } else {
                let bottom = ob.min.z - gap - mh;
                if let Some((b, what)) = below.filter(|b| bottom < b.0 - 1e-9) {
                    return Err(Error::Invalid(format!(
                        "jog down: no room in the ceiling void: the {} would drop to {bottom:.3} m, below {what} at {b:.3} m",
                        mover.0
                    )));
                }
            }
            // after the void, whose refusal says the heights
            self.jog_buildable(&fix, scene)?;
            Ok(fix)
        };
        let dirs: &[bool] = match up {
            Some(true) => &[true],
            Some(false) => &[false],
            None => &[true, false],
        };
        let mut why: Vec<String> = vec![];
        let mut movers = vec![(first, second)];
        if ra == rb {
            movers.push((second, first));
        }
        for (mover, other) in movers {
            for &d in dirs {
                match try_one(mover, other, d) {
                    Ok(f) => return Ok(f),
                    Err(Error::Invalid(m)) => why.push(m),
                    Err(e) => why.push(e.to_string()),
                }
            }
        }
        why.dedup();
        if ra == rb {
            return Err(Error::Invalid(format!("neither run can jog: {}", why.join("; "))));
        }
        Err(Error::Invalid(format!(
            "the {} {} gives way ({GIVE_WAY}) but cannot: {}",
            first.0,
            first.1,
            why.join("; ")
        )))
    }
}

/// Even-odd test of `p` against all rings (outer and openings).
fn in_rings(rings: &[Vec<(f64, f64)>], p: (f64, f64)) -> bool {
    let mut inside = false;
    for ring in rings {
        let n = ring.len();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
        }
    }
    inside
}

#[cfg(test)]
#[path = "clash_bulk_tests.rs"]
mod tests;
