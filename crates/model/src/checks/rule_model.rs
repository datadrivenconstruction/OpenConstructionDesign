// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rules built on existing model checks: integrity, wall warnings, clashes,
//! element levels.

use super::util::{key, measured, Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{ClashHit, ClashItem, ClashParams, ClashSide, ClashStatus, ElKey, Error, Model};

pub(super) struct Integrity;

impl CheckRule for Integrity {
    fn id(&self) -> &'static str {
        "integrity"
    }
    fn heavy(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        for i in m.check_integrity()? {
            if !w.has(&i.table, i.id) || !w.in_level(m, &i.table, i.id) {
                continue;
            }
            let k = key(&i.table, i.id);
            // an opening without a wall can only be removed; a person decides the rest
            let fix = if i.table == "opening" {
                Fix::Delete(vec![k.clone()])
            } else {
                Fix::None
            };
            s.add(
                Severity::Error,
                vec![k],
                None,
                "ai.check.integrity",
                vec![("table", i.table), ("problem", i.problem)],
                fix,
                Measure::flag(),
            );
        }
        s.done();
        Ok(())
    }
}

pub(super) struct WallWarnings;

impl CheckRule for WallWarnings {
    fn id(&self) -> &'static str {
        "wall_warnings"
    }
    fn heavy(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        for e in m.wall_warnings()?.into_iter().chain(m.cut_warnings()?) {
            if w.has(e.table, e.id) && w.in_level(m, e.table, e.id) {
                s.add(
                    Severity::Warning,
                    vec![key(e.table, e.id)],
                    None,
                    "ai.check.wall_warning",
                    vec![("problem", e.message)],
                    Fix::None,
                    Measure::flag(),
                );
            }
        }
        s.done();
        Ok(())
    }
}

pub(super) struct LevelMismatch;

impl CheckRule for LevelMismatch {
    fn id(&self) -> &'static str {
        "level_mismatch"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        let mut s = Sink::new(out, self.id());
        for table in ["col", "stair", "shaft"] {
            let sql = format!(
                "SELECT t.id, (a.elevation+t.base_offset)-(b.elevation+t.top_offset) FROM {table} t JOIN level a ON a.id=t.level JOIN level b ON b.id=t.top_level \
                 WHERE b.elevation+t.top_offset <= a.elevation+t.base_offset+1e-6{} ORDER BY t.id",
                w.level_sql("t.level")
            );
            // measured: top minus base, must exceed 0 m
            for (id, below) in measured(m, &sql)? {
                if w.has(table, id) {
                    s.add(
                        Severity::Error,
                        vec![key(table, id)],
                        None,
                        "ai.check.level_top_below_base",
                        vec![("table", table.to_string())],
                        Fix::None,
                        Measure::new(-below, 0.0, "m"),
                    );
                }
            }
        }
        let sql = format!(
            "SELECT id, height FROM wall WHERE height<=1e-6{} ORDER BY id",
            w.level_sql("level")
        );
        for (id, height) in measured(m, &sql)? {
            if w.has("wall", id) {
                s.add(
                    Severity::Error,
                    vec![key("wall", id)],
                    None,
                    "ai.check.level_top_below_base",
                    vec![("table", "wall".to_string())],
                    Fix::None,
                    Measure::new(height, 0.0, "m"),
                );
            }
        }
        for (column, host) in [
            ("host_wall", "wall"),
            ("host_slab", "slab"),
            ("host_ceiling", "ceiling"),
        ] {
            let sql = format!(
                "SELECT c.id, ABS((SELECT elevation FROM level WHERE id=c.level)-(SELECT elevation FROM level WHERE id=h.level)) FROM comp c JOIN {host} h ON h.id=c.{column} WHERE c.level<>h.level{} ORDER BY c.id",
                w.level_sql("c.level")
            );
            for (id, apart) in measured(m, &sql)? {
                if w.has("comp", id) {
                    s.add(
                        Severity::Warning,
                        vec![key("comp", id)],
                        None,
                        "ai.check.level_host_differs",
                        vec![("host", host.to_string())],
                        Fix::None,
                        Measure::new(apart, 0.0, "m"),
                    );
                }
            }
        }
        s.done();
        Ok(())
    }
}

/// Least clear height over a stair's flights and landings, m.
const STAIR_HEADROOM: f64 = 2.0;
/// A stair point is taken this far in towards the stair's middle before it is tested: a flight
/// along the edge of its floor hole stays in the hole.
const STAIR_INSET: f64 = 0.03;

/// Stairs that a floor above runs into: a point of the stair less than [`STAIR_HEADROOM`] under
/// the underside of a floor slab that is not cut away there (by a hole, an opening or a shaft).
/// One finding per stair and slab: (stair, slab, point, clear height there).
fn stair_hits(m: &Model, w: &Within) -> Result<Vec<(i64, i64, [f64; 3], f64)>, Error> {
    use ddc_geom::predicates::point_in_ring;
    use ddc_geom::{poly, v2, V2};
    let stairs = super::util::ids(m, &format!("SELECT id FROM stair WHERE 1=1{} ORDER BY id", w.level_sql("level")))?;
    if stairs.is_empty() {
        return Ok(vec![]);
    }
    let slabs = super::util::ids(m, "SELECT id FROM slab ORDER BY id")?;
    let mut floors = vec![];
    for id in slabs {
        let (top, t) = crate::sketch::slab_top_t(&m.db, id)?;
        let mut rings: Vec<Vec<V2>> =
            crate::slabs::rings(&m.db, id)?.iter().map(|r| r.iter().map(|p| v2(p.0, p.1)).collect()).collect();
        let mut cuts: Vec<Vec<V2>> = crate::shafts::shaft_rings(&m.db, "slab", top - t, top)?.into_iter().map(|x| x.1).collect();
        cuts.extend(crate::cuts::openings_of(&m.db, "slab", id)?.iter().map(|o| o.ring.iter().map(|p| v2(p.0, p.1)).collect()));
        if rings.is_empty() {
            continue;
        }
        rings.retain(|r| r.len() >= 3);
        floors.push((id, top - t, rings, cuts));
    }
    let mut out = vec![];
    for id in stairs {
        if !w.has("stair", id) {
            continue;
        }
        // a stair that cannot be laid out shows up in the integrity check
        let Ok(meshes) = m.stair_meshes(id) else { continue };
        let pts: Vec<ddc_geom::V3> = meshes.iter().flat_map(|x| x.positions.iter().copied()).collect();
        if pts.is_empty() {
            continue;
        }
        let n = pts.len() as f64;
        let mid = v2(pts.iter().map(|p| p.x).sum::<f64>() / n, pts.iter().map(|p| p.y).sum::<f64>() / n);
        for (slab, under, rings, cuts) in &floors {
            let hit = pts.iter().find_map(|p| {
                let clear = under - p.z;
                if clear <= 1e-6 || clear >= STAIR_HEADROOM {
                    return None;
                }
                let d = mid - v2(p.x, p.y);
                let len = d.x.hypot(d.y);
                let q = if len > STAIR_INSET { v2(p.x, p.y) + d * (STAIR_INSET / len) } else { mid };
                let cut = cuts.iter().any(|c| point_in_ring(q, c) >= 0);
                (poly::contains(rings, q) && !rings.iter().skip(1).any(|h| point_in_ring(q, h) >= 0) && !cut)
                    .then_some(([q.x, q.y, p.z], clear))
            });
            if let Some((at, clear)) = hit {
                out.push((id, *slab, at, clear));
            }
        }
    }
    Ok(out)
}

/// How many clash fixes to compute: each is a trace, and only the first few get looked at.
const CLASH_FIXES: usize = 100;
const CLASH_GAP: f64 = 0.05;

pub(super) struct Clashes;

/// Below this the two bodies only touch.
const TOUCH_VOLUME: f64 = 1e-9;

/// A run that enters a host is an error measured by its overlap volume; one that only touches
/// (no volume) is a warning measured by its contact length, so the card never reads
/// "measured 0 against limit 0" as an error. The text key says which.
pub(super) fn clash_grade(volume: f64, lo: [f64; 3], hi: [f64; 3]) -> (Severity, Measure, &'static str) {
    if volume > TOUCH_VOLUME {
        return (Severity::Error, Measure::new(volume, 0.0, "m3"), "ai.check.clash");
    }
    let length = (0..3).map(|i| (hi[i] - lo[i]).max(0.0)).fold(0.0, f64::max);
    (Severity::Warning, Measure::new(length, 0.0, "m"), "ai.check.clash_touch")
}

/// Floors that lie in each other and beams that lie along one another. Where a floor or a beam
/// meets a wall, a column or a roof is how it is carried, so those pairs are not asked; the
/// copies the duplicates rule reports are left to it.
fn lying_in_each_other(m: &Model, scope: &CheckScope) -> Result<Vec<ClashHit>, Error> {
    // a floor seam or two beams touching within this are the drawing, not doubled material
    const LAP: f64 = 0.05;
    const SIDE: f64 = 0.01;
    // shorter than this, two beams on one line only meet at their joint
    const ALONG: f64 = 0.1;
    // side a is what the scope names, side b the whole model
    let find = |cat: &str| -> Result<Vec<ClashHit>, Error> {
        let mut a = ClashSide::cats(&[cat]);
        match scope {
            CheckScope::All => {}
            CheckScope::Level(l) => a.level = Some(*l),
            CheckScope::Elements(list) => {
                let only: Vec<ElKey> = list.iter().filter(|k| k.0 == cat).cloned().collect();
                if only.is_empty() {
                    return Ok(vec![]);
                }
                a.only = Some(only);
            }
        }
        m.clash_find(&ClashParams { a, b: ClashSide::cats(&[cat]), tolerance: 0.02, ..ClashParams::default() })
    };
    let mut joined = m.db.prepare(
        "SELECT EXISTS(SELECT 1 FROM geom_join WHERE winner_kind=?1 AND loser_kind=?1 \
         AND ((winner=?2 AND loser=?3) OR (winner=?3 AND loser=?2)))",
    )?;
    let mut is_joined = |kind: &str, a: i64, b: i64| joined.query_row(rusqlite::params![kind, a, b], |r| r.get::<_, bool>(0));
    let mut out = vec![];
    // what the duplicates rule groups by: the level and the outer outline to 1 mm
    let mut level = m.db.prepare("SELECT level FROM slab WHERE id=?1")?;
    let mut ring = m.db.prepare("SELECT printf('%.3f,%.3f', x, y) FROM slab_vertex WHERE slab=?1 AND ring=0 ORDER BY idx")?;
    let mut outline = |id: i64| -> Result<(i64, Vec<String>), Error> {
        let l = level.query_row([id], |r| r.get(0))?;
        let rows = ring.query_map([id], |r| r.get(0))?;
        let points = rows.collect::<Result<_, _>>()?;
        Ok((l, points))
    };
    for h in find("slab")? {
        let (high, long) = (h.hi[2] - h.lo[2], (h.hi[0] - h.lo[0]).max(h.hi[1] - h.lo[1]));
        // area over length is the width of a seam at any angle; a box around it is not
        if high <= SIDE || h.volume / (high * long) <= LAP {
            continue;
        }
        if is_joined("slab", h.a.1, h.b.1)? || outline(h.a.1)? == outline(h.b.1)? {
            continue;
        }
        out.push(h);
    }
    let mut st = m.db.prepare(
        "SELECT level, printf('%.3f,%.3f,%.3f,%.3f,%.3f,%.3f', ax, ay, az, bx, by, bz), \
         ax, ay, az, bx, by, bz FROM beam WHERE id=?1 AND bulge=0",
    )?;
    let mut axis = |id: i64| {
        st.query_row([id], |r| {
            let same: (i64, String) = (r.get(0)?, r.get(1)?);
            let a: [f64; 3] = [r.get(2)?, r.get(3)?, r.get(4)?];
            let b: [f64; 3] = [r.get(5)?, r.get(6)?, r.get(7)?];
            Ok((same, a, b))
        })
        .ok()
    };
    for h in find("beam")? {
        let (Some((one, a, b)), Some((two, c, d))) = (axis(h.a.1), axis(h.b.1)) else { continue };
        let sub = |p: [f64; 3], q: [f64; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
        let (u, v) = (sub(b, a), sub(d, c));
        let (lu, lv) = (dot(u, u).sqrt(), dot(v, v).sqrt());
        if one == two || lu < 1e-3 || lv < 1e-3 || dot(u, v).abs() < 0.9999 * lu * lv {
            continue;
        }
        let (t0, t1) = (dot(sub(c, a), u) / lu, dot(sub(d, a), u) / lu);
        let along = t0.max(t1).min(lu) - t0.min(t1).max(0.0);
        if along <= ALONG || is_joined("beam", h.a.1, h.b.1)? {
            continue;
        }
        // the height they share, without what a slope adds to the box
        let high = h.hi[2] - h.lo[2] - along * u[2].abs() / lu;
        if high > SIDE && h.volume / (along * high) > SIDE {
            out.push(h);
        }
    }
    Ok(out)
}

fn model_key(k: &ElKey) -> ElKey {
    match k.0.as_str() {
        "column" => key("col", k.1),
        "duct" | "pipe" | "tray" | "conduit" => key("mep_run", k.1),
        _ => k.clone(),
    }
}

impl CheckRule for Clashes {
    fn id(&self) -> &'static str {
        "clashes"
    }
    fn heavy(&self) -> bool {
        true
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let w = Within::new(scope);
        // a moving part is compared where it is drawn: its own cap, so neither list pushes the other out
        let mut s = Sink::new(out, self.id());
        for u in m.swing_unchecked()? {
            if !w.has("comp", u.comp) {
                continue;
            }
            s.add(
                Severity::Info,
                vec![key("comp", u.comp)],
                None,
                if u.unbounded { crate::MOTION_UNBOUNDED } else { crate::MOTION_SKIPPED },
                vec![("a", "comp".to_string())],
                Fix::None,
                Measure::flag(),
            );
        }
        s.done();
        let mut s = Sink::new(out, self.id());
        for b in m.swing_blocked()? {
            let Some(first) = b.meets.first() else { continue };
            if !w.has("comp", b.comp) {
                continue;
            }
            s.add(
                Severity::Warning,
                vec![key("comp", b.comp), first.clone()],
                None,
                crate::MOTION_BLOCKED,
                vec![("a", "comp".to_string()), ("b", first.0.clone())],
                Fix::None,
                Measure::flag(),
            );
        }
        s.done();
        let mut s = Sink::new(out, self.id());
        // structural elements against each other: the same selection as the clash tool with wall/column
        for h in m.clash_find(&ClashParams::structure())? {
            let (a, b) = (model_key(&h.a), model_key(&h.b));
            if !(w.has(&a.0, a.1) || w.has(&b.0, b.1)) {
                continue;
            }
            if let (Some(l), Some(hit)) = (w.level, h.level) {
                if l != hit {
                    continue;
                }
            }
            s.add(
                Severity::Warning,
                vec![a, b],
                Some(h.at()),
                "ai.check.clash",
                vec![("a", h.a.0.clone()), ("b", h.b.0.clone())],
                Fix::None,
                Measure::new(h.volume, 0.0, "m3"),
            );
        }
        // a sink of its own: many doubled floors must not use up the cap of the stairs and runs
        s.done();
        let mut s = Sink::new(out, self.id());
        let off = std::env::var_os("DDC_NO_LYING").is_some();
        for h in if off { vec![] } else { lying_in_each_other(m, scope)? } {
            s.add(
                Severity::Warning,
                vec![model_key(&h.a), model_key(&h.b)],
                Some(h.at()),
                "ai.check.clash",
                vec![("a", h.a.0.clone()), ("b", h.b.0.clone())],
                Fix::None,
                Measure::new(h.volume, 0.0, "m3"),
            );
        }
        s.done();
        let mut s = Sink::new(out, self.id());
        for (stair, slab, at, clear) in stair_hits(m, &w)? {
            s.add(
                Severity::Warning,
                vec![key("stair", stair), key("slab", slab)],
                Some(at),
                "ai.check.clash",
                vec![("a", "stair".to_string()), ("b", "slab".to_string())],
                Fix::None,
                Measure::new(clear, STAIR_HEADROOM, "m"),
            );
        }
        let any: bool =
            m.db.query_row("SELECT EXISTS(SELECT 1 FROM mep_run)", [], |r| r.get(0))?;
        if !any {
            s.done();
            return Ok(());
        }
        // runs cannot be tested without bodies: say so instead of failing with no finding
        let broken = m.mep_unbuildable()?;
        if !broken.is_empty() {
            for message in broken {
                s.add(
                    Severity::Error,
                    vec![],
                    None,
                    "mep.issue.network",
                    vec![("message", message)],
                    Fix::None,
                    Measure::flag(),
                );
            }
            s.done();
            return Ok(());
        }
        let p = ClashParams {
            a: ClashSide::cats(&["duct", "pipe", "tray", "conduit"]),
            b: ClashSide::cats(&["wall", "slab", "column", "beam"]),
            ..ClashParams::default()
        };
        let test = p.test_key();
        let scene = Default::default();
        let mut fixes = 0;
        for h in m.clash_find(&p)? {
            let (a, b) = (model_key(&h.a), model_key(&h.b));
            if !(w.has(&a.0, a.1) || w.has(&b.0, b.1)) {
                continue;
            }
            if let (Some(l), Some(hit)) = (w.level, h.level) {
                if l != hit {
                    continue;
                }
            }
            let mut fix = Fix::None;
            if fixes < CLASH_FIXES && !s.full() {
                fixes += 1;
                let item = ClashItem {
                    test: test.clone(),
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
                };
                let host_cut = h.b.0 == "wall" || h.b.0 == "slab";
                let made = if host_cut {
                    m.clash_fix_sleeve(&item, CLASH_GAP)
                } else {
                    // not offered when applying it would be refused
                    m.clash_fix_reroute(&item, true, CLASH_GAP)
                        .and_then(|f| m.jog_buildable(&f, &scene).map(|()| f))
                };
                if let Ok(c) = made {
                    fix = Fix::Clash(c);
                }
            }
            let at = [
                (h.lo[0] + h.hi[0]) / 2.0,
                (h.lo[1] + h.hi[1]) / 2.0,
                (h.lo[2] + h.hi[2]) / 2.0,
            ];
            let (severity, measure, text) = clash_grade(h.volume, h.lo, h.hi);
            s.add(
                severity,
                vec![a, b],
                Some(at),
                text,
                vec![("a", h.a.0.clone()), ("b", h.b.0.clone())],
                fix,
                measure,
            );
        }
        s.done();
        Ok(())
    }
}
