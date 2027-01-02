// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an element keeps beside its own row: values, outline curves, shape points, openings cut
//! into it, sweeps. A copy takes them along; a plan move or turn moves their coordinates.

use ddc_geom::arc::ArcAxis;
use ddc_geom::sketch::SketchCurve;
use ddc_geom::{v2, v3, Tol, V2, V3};
use rusqlite::{params, Connection, OptionalExtension};

use super::{dup_rows, Target, Xf, P};
use crate::ops::Snapshots;
use crate::Error;

fn host_kinds(table: &str) -> impl Iterator<Item = &'static str> + '_ {
    let all = crate::rebar::REBAR_HOSTS.into_iter().chain(crate::rebar::EXTRA_HOSTS);
    all.filter(move |h| h.1 == table).map(|h| h.0)
}

fn bar_ids(db: &Connection, kind: &str, host: i64, free: bool) -> Result<Vec<i64>, Error> {
    if !has(db, "rebar_set")? {
        return Ok(vec![]);
    }
    let only = if free { " AND layout='free'" } else { "" };
    let sql = format!("SELECT id FROM rebar_set WHERE host_kind=?1 AND host=?2{only} ORDER BY id");
    let ids = db.prepare(&sql)?.query_map(params![kind, host], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

/// Sets and covers of the host, in the current phase like the copy and in the option of each set.
fn copy_bars(db: &Connection, s: &mut Snapshots, kind: &str, old: i64, new: i64) -> Result<(), Error> {
    if !has(db, "rebar_set")? {
        return Ok(());
    }
    super::line_ops::dup_side(db, s, "rebar_cover", ("host_kind", "host"), (kind, old, new))?;
    let ids = bar_ids(db, kind, old, false)?;
    if !ids.is_empty() {
        s.watermark(db, "rebar_set")?;
    }
    for id in ids {
        for (_, n) in dup_rows(db, "rebar_set", "id", id, &[("host", new)])? {
            copy(db, s, "rebar_set", id, n)?;
            super::line_ops::dup_side(db, s, "option_member", ("kind", "ref"), ("rebar_set", id, n))?;
        }
    }
    Ok(())
}

fn ends(db: &Connection, set: i64) -> Result<[f64; 6], Error> {
    let sql = "SELECT ax,ay,az,bx,by,bz FROM rebar_set WHERE id=?1";
    Ok(db.query_row(sql, [set], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?]))?)
}

fn set_ends(db: &Connection, set: i64, e: [f64; 6]) -> Result<(), Error> {
    let sql = "UPDATE rebar_set SET ax=?2,ay=?3,az=?4,bx=?5,by=?6,bz=?7 WHERE id=?1";
    db.execute(sql, params![set, e[0], e[1], e[2], e[3], e[4], e[5]])?;
    Ok(())
}

/// What the coordinates of a free bar are measured in.
pub(super) enum Basis {
    /// Plan coordinates (slab, raft).
    Plan,
    /// Axes of the host in the world, and the distance of its origin from the axis along the third.
    Host([V3; 3], f64),
    /// Plan origin and axes of a frame taken from the built outline (strip footing).
    Outline(V3, V3, V3),
}

fn basis(db: &Connection, kind: &str, id: i64) -> Result<Option<Basis>, Error> {
    let up = v3(0.0, 0.0, 1.0);
    let frame = |ex: V3, rotation: f64| {
        let (ey, ez) = crate::rebar::member_frame(ex, rotation);
        Basis::Host([ex, ey, ez], 0.0)
    };
    let along = |sql: &str| -> Result<Option<V3>, Error> {
        let d: Option<(f64, f64, f64)> =
            db.query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        Ok(d.map(|d| v3(d.0, d.1, d.2)).filter(|d| d.len() > 1e-9).map(|d| d.normalized()))
    };
    Ok(match kind {
        "slab" | "raft" => Some(Basis::Plan),
        "column" => db
            .query_row("SELECT rotation FROM col WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .map(|a| frame(up, a)),
        "beam" => {
            let rot: Option<f64> = db.query_row("SELECT rotation FROM beam WHERE id=?1", [id], |r| r.get(0)).optional()?;
            let ex = along("SELECT bx-ax, by-ay, bz-az FROM beam WHERE id=?1")?;
            rot.zip(ex).map(|(a, ex)| frame(ex, a))
        }
        "wall" => {
            let t: f64 = db.query_row(
                "SELECT total(t.thickness) FROM wall w JOIN wall_type_layer t ON t.wtype=w.wtype WHERE w.id=?1",
                [id],
                |r| r.get(0),
            )?;
            along("SELECT bx-ax, by-ay, 0.0 FROM wall WHERE id=?1")?.map(|ex| Basis::Host([ex, up, ex.cross(up)], t / 2.0))
        }
        "footing" => db
            .query_row("SELECT CASE WHEN col IS NULL THEN rotation ELSE frot END FROM iso_footing WHERE id=?1", [id], |r| {
                r.get::<_, f64>(0)
            })
            .optional()?
            .map(|a| Basis::Host([v3(a.cos(), a.sin(), 0.0), v3(-a.sin(), a.cos(), 0.0), up], 0.0)),
        "pile" => Some(Basis::Host([up, v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0)], 0.0)),
        "strip_footing" => crate::rebar::strip_frame(db, id)?.map(|(o, ex, ey)| Basis::Outline(o, ex, ey)),
        _ => None,
    })
}

/// The bases of the hosts `table`:`id` that have free bars, taken before the element is transformed.
pub(super) fn bar_bases(db: &Connection, table: &str, id: i64) -> Result<Vec<(&'static str, Basis)>, Error> {
    let mut out = vec![];
    for kind in host_kinds(table) {
        if !bar_ids(db, kind, id, true)?.is_empty() {
            out.extend(basis(db, kind, id)?.map(|b| (kind, b)));
        }
    }
    Ok(out)
}

/// Free bars stay where they are in their host through a move, turn or mirror. `kept`: the rows
/// existed before the step, so undo needs them.
pub(super) fn turn_bars(
    db: &Connection,
    s: &mut Snapshots,
    xf: &Xf,
    id: i64,
    before: Vec<(&'static str, Basis)>,
    kept: bool,
) -> Result<(), Error> {
    for (kind, was) in before {
        let Some(now) = basis(db, kind, id)? else { continue };
        for set in bar_ids(db, kind, id, true)? {
            let e = ends(db, set)?;
            let map = |p: &[f64]| match (&was, &now) {
                (Basis::Host(a, ha), Basis::Host(b, hb)) => {
                    let v = a[0] * p[0] + a[1] * p[1] + a[2] * (p[2] - ha);
                    let flat = xf.dir((v.x, v.y));
                    let v = v3(flat.0, flat.1, v.z);
                    [v.dot(b[0]), v.dot(b[1]), v.dot(b[2]) + hb]
                }
                // the corner the frame starts at may be another one afterwards: go by the world
                (Basis::Outline(o, ex, ey), Basis::Outline(q, fx, fy)) => {
                    let w = *o + *ex * p[0] + *ey * p[1];
                    let at = xf.p((w.x, w.y));
                    let d = v3(at.0, at.1, q.z) - *q;
                    [d.dot(*fx), d.dot(*fy), p[2]]
                }
                _ => {
                    let q = xf.p((p[0], p[1]));
                    [q.0, q.1, p[2]]
                }
            };
            let (a, b) = (map(&e[..3]), map(&e[3..]));
            let new = [a[0], a[1], a[2], b[0], b[1], b[2]];
            if new.iter().zip(&e).any(|(a, b)| (a - b).abs() > 1e-9) {
                if kept {
                    s.save(db, "rebar_set", "id", set)?;
                }
                set_ends(db, set, new)?;
            }
        }
    }
    Ok(())
}

/// Whether the part with this outline holds some of the plan segment.
fn holds(outline: &[P], e: &[f64; 6]) -> bool {
    let (a, b) = (v2(e[0], e[1]), v2(e[3], e[4]));
    let l = (b - a).len();
    if l < 1e-9 {
        return inside(outline, (a.x, a.y));
    }
    let ring: Vec<V2> = outline.iter().map(|p| v2(p.0, p.1)).collect();
    ddc_geom::rebar::clip_region(a, b, &[ring], 0.0).is_some_and(|(t0, t1)| (t1 - t0) * l > 0.01)
}

/// (element table, table of its rows, column naming the element).
const ROWS: &[(&str, &str, &str)] = &[
    ("wall", "wall_stack", "wall"),
    ("wall", "wall_sweep", "wall"),
    ("wall", "wall_join", "wall"),
    ("wall", "wall_attach", "wall"),
    ("wall", "wall_attach_level", "wall"),
    ("curtain_wall", "curtain_edit", "cw"),
    ("slab", "slab_shape", "slab"),
    ("roof", "roof_ext", "roof"),
];

/// Hosts whose sketch and cut openings are drawn in plan coordinates.
const DRAWN: [&str; 4] = ["slab", "roof", "ceiling", "shaft"];

fn has(db: &Connection, table: &str) -> Result<bool, Error> {
    let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)";
    Ok(db.query_row(sql, [table], |r| r.get(0))?)
}

fn openings(db: &Connection, table: &str, id: i64) -> Result<Vec<(i64, i64)>, Error> {
    if !has(db, "host_opening")? {
        return Ok(vec![]);
    }
    let mut st = db.prepare_cached("SELECT id,dormer FROM host_opening WHERE host_kind=?1 AND host=?2 ORDER BY id")?;
    let v = st
        .query_map(params![table, id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// User values, parameters and the sketch of `old`, given to `new`. An element key names one
/// element and an opening's number is its own: neither is copied.
fn values(db: &Connection, s: &mut Snapshots, table: &str, old: i64, new: i64) -> Result<(), Error> {
    s.watermark(db, "prop")?;
    db.execute(
        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) SELECT kind,?3,key,value,unit FROM prop \
         WHERE kind=?1 AND ref=?2 AND key NOT IN (?4,?5,?6) AND NOT (kind='opening' AND key='mark')",
        params![table, old, new, crate::keys::KEY_PROP, crate::keys::MINTED_PROP, crate::keys::IMPORT_MADE_PROP],
    )?;
    if has(db, "pparam_val")? {
        s.watermark(db, "pparam_val")?;
        db.execute(
            "INSERT OR REPLACE INTO pparam_val(param,kind,ref,value) \
             SELECT param,kind,?3,value FROM pparam_val WHERE kind=?1 AND ref=?2",
            params![table, old, new],
        )?;
    }
    // a copy of a variant element stays in its variant: else it would be counted in the main model
    if has(db, "option_member")? {
        s.watermark(db, "option_member")?;
        db.execute(
            "INSERT OR REPLACE INTO option_member(kind,ref,option_id) \
             SELECT kind,?3,option_id FROM option_member WHERE kind=?1 AND ref=?2",
            params![table, old, new],
        )?;
    }
    if has(db, "sketch")? {
        s.watermark(db, "sketch")?;
        db.execute(
            "INSERT OR REPLACE INTO sketch(host_kind,host,data) \
             SELECT host_kind,?3,data FROM sketch WHERE host_kind=?1 AND host=?2",
            params![table, old, new],
        )?;
    }
    Ok(())
}

/// Everything element `old` of `table` keeps beside its row, copied for its copy `new`.
pub(super) fn copy(db: &Connection, s: &mut Snapshots, table: &str, old: i64, new: i64) -> Result<(), Error> {
    values(db, s, table, old, new)?;
    for kind in host_kinds(table) {
        copy_bars(db, s, kind, old, new)?;
    }
    if let Some(kind) = adj_kind(db, table)? {
        super::line_ops::dup_side(db, s, "analytical_adj", ("kind", "ref"), (kind, old, new))?;
    }
    for &(of, t, col) in ROWS {
        if of == table && has(db, t)? {
            s.watermark(db, t)?;
            s.save(db, t, col, new)?;
            db.execute(&format!("DELETE FROM {t} WHERE {col}=?1"), [new])?;
            dup_rows(db, t, col, old, &[(col, new)])?;
        }
    }
    if DRAWN.contains(&table) {
        for (o, dormer) in openings(db, table, old)? {
            s.watermark(db, "host_opening")?;
            db.execute(
                "INSERT INTO host_opening(host_kind,host,dormer) VALUES (?1,?2,?3)",
                params![table, new, dormer],
            )?;
            let n = db.last_insert_rowid();
            values(db, s, "host_opening", o, n)?;
        }
    }
    Ok(())
}

/// Profiles along the edges of `host` (and the soffit of a roof, the insulation of a slab),
/// copied for its copy `new`.
pub(super) fn edges(db: &Connection, host: &str, old: i64, new: i64) -> Result<(), Error> {
    let on: Vec<i64> = db
        .prepare_cached("SELECT id FROM sweep WHERE host_kind=?1 AND hosts=?2 ORDER BY id")?
        .query_map(params![host, format!("[{old}]")], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in on {
        edge(db, id, &[new])?;
    }
    if host == "roof" {
        dup_rows(db, "soffit", "roof", old, &[("roof", new)])?;
    } else {
        for (taper, copy) in dup_rows(db, "roof_taper", "slab", old, &[("slab", new)])? {
            dup_rows(db, "roof_drain", "taper", taper, &[("taper", copy)])?;
        }
    }
    Ok(())
}

/// Mouldings and reveals whose walls were all copied (`walls`: old to new) go to the copies.
pub(super) fn wall_edges(db: &Connection, walls: &std::collections::HashMap<i64, i64>) -> Result<(), Error> {
    if walls.is_empty() {
        return Ok(());
    }
    let rows: Vec<(i64, String)> = db
        .prepare_cached("SELECT id, hosts FROM sweep WHERE host_kind='wall' ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, hosts) in rows {
        let new: Option<Vec<i64>> =
            serde_json::from_str::<Vec<i64>>(&hosts).ok().and_then(|h| h.iter().map(|w| walls.get(w).copied()).collect());
        if let Some(new) = new.filter(|n| !n.is_empty()) {
            edge(db, id, &new)?;
        }
    }
    Ok(())
}

fn edge(db: &Connection, id: i64, hosts: &[i64]) -> Result<(), Error> {
    db.execute(
        "INSERT INTO sweep(kind,level,profile,host_kind,hosts,edges,side,z,dx,dy,material) \
         SELECT kind,level,profile,host_kind,?2,edges,side,z,dx,dy,material FROM sweep WHERE id=?1",
        params![id, serde_json::to_string(hosts)?],
    )?;
    Ok(())
}

/// The name elements of `table` have among the analytical adjustments, if they can have any.
fn adj_kind(db: &Connection, table: &str) -> Result<Option<&'static str>, Error> {
    let kind = crate::analytical::ADJ_KINDS.iter().find(|k| k.1 == table).map(|k| k.0);
    Ok(if kind.is_some() && has(db, "analytical_adj")? { kind } else { None })
}

/// End offsets are in world axes: they turn with the element. A mirrored wall swaps its ends.
fn turn_adj(db: &Connection, xf: &Xf, table: &str, id: i64) -> Result<(), Error> {
    if xf.m == [[1.0, 0.0], [0.0, 1.0]] {
        return Ok(());
    }
    let Some(kind) = adj_kind(db, table)? else { return Ok(()) };
    if table == "wall" && xf.mirrored() {
        db.execute(
            "UPDATE analytical_adj SET dax=dbx,day=dby,daz=dbz,dbx=dax,dby=day,dbz=daz,rel_a=rel_b,rel_b=rel_a \
             WHERE kind=?1 AND ref=?2",
            params![kind, id],
        )?;
    }
    let read = "SELECT dax,day,dbx,dby FROM analytical_adj WHERE kind=?1 AND ref=?2";
    let row: Option<(P, P)> = db
        .query_row(read, params![kind, id], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))
        .optional()?;
    if let Some((a, b)) = row {
        let (a, b) = (xf.dir(a), xf.dir(b));
        db.execute(
            "UPDATE analytical_adj SET dax=?3,day=?4,dbx=?5,dby=?6 WHERE kind=?1 AND ref=?2",
            params![kind, id, a.0, a.1, b.0, b.1],
        )?;
    }
    Ok(())
}

/// Connections of the copied devices. A copy is in a system only together with a run of it, and on
/// the copy of its feeder; else it starts free with the flow set by hand.
pub(super) fn ports(db: &Connection, s: &mut Snapshots, copies: &[(&str, i64, i64)]) -> Result<(), Error> {
    if !has(db, "mep_port")? {
        return Ok(());
    }
    let (mut runs, mut systems) = (std::collections::HashMap::new(), std::collections::HashSet::new());
    for c in copies.iter().filter(|c| c.0 == "mep_run") {
        runs.insert(c.1, c.2);
        systems.insert(db.query_row("SELECT system FROM mep_run WHERE id=?1", [c.2], |r| r.get::<_, i64>(0))?);
    }
    type Port = (String, Option<i64>, Option<f64>, Option<i64>);
    for &(_, old, new) in copies.iter().filter(|c| c.0 == "comp") {
        let rows: Vec<Port> = db
            .prepare_cached("SELECT connector,system,flow,stub FROM mep_port WHERE comp=?1 ORDER BY id")?
            .query_map([old], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?;
        if !rows.is_empty() {
            s.watermark(db, "mep_port")?;
        }
        for (connector, system, flow, stub) in rows {
            let feeder = stub.and_then(|r| runs.get(&r)).copied();
            let system = system.filter(|y| systems.contains(y) && (stub.is_none() || feeder.is_some()));
            // a free copy with no flow of its own has nothing to keep
            if system.is_none() && flow.is_none() {
                continue;
            }
            db.execute(
                "INSERT OR IGNORE INTO mep_port(comp,connector,system,flow,stub) VALUES (?1,?2,?3,?4,?5)",
                params![new, connector, system, flow, feeder.filter(|_| system.is_some())],
            )?;
        }
    }
    Ok(())
}

/// The second part `new` of wall `wall` cut at `t` is the same wall: values, phase, stacked type,
/// attachments and the sweeps lying past the cut. `frames`: [`footing_frames`] from before the cut.
pub(super) fn split_wall(
    db: &Connection,
    s: &mut Snapshots,
    wall: i64,
    new: i64,
    t: f64,
    frames: &Frames,
) -> Result<(), Error> {
    super::line_ops::copy_sides(db, s, "wall", wall, new)?;
    split_wall_bars(db, s, wall, new, t)?;
    split_footings(db, s, wall, new, t, frames)?;
    for table in ["wall_stack", "wall_attach", "wall_attach_level"] {
        if has(db, table)? {
            s.watermark(db, table)?;
            dup_rows(db, table, "wall", wall, &[("wall", new)])?;
        }
    }
    if !has(db, "wall_sweep")? {
        return Ok(());
    }
    let runs: Vec<(i64, f64, f64)> = db
        .prepare("SELECT id,s0,s1 FROM wall_sweep WHERE wall=?1 ORDER BY id")?
        .query_map([wall], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    if runs.is_empty() {
        return Ok(());
    }
    s.watermark(db, "wall_sweep")?;
    s.save(db, "wall_sweep", "wall", wall)?;
    for (id, s0, s1) in runs {
        if s1 > t {
            db.execute(
                "INSERT INTO wall_sweep(wall,reveal,left_,s0,s1,profile) \
                 SELECT ?2,reveal,left_,?3,?4,profile FROM wall_sweep WHERE id=?1",
                params![id, new, (s0 - t).max(0.0), s1 - t],
            )?;
        }
        if s0 < t {
            db.execute("UPDATE wall_sweep SET s1=?2 WHERE id=?1", params![id, s1.min(t)])?;
        } else {
            db.execute("DELETE FROM wall_sweep WHERE id=?1", [id])?;
        }
    }
    Ok(())
}

/// Strip footings of a wall, each with the frame its free bars are measured in.
pub(super) type Frames = Vec<(i64, Option<(V3, V3, V3)>)>;

/// To be taken before the wall is cut: a hosted strip is built from the wall row.
pub(super) fn footing_frames(db: &Connection, wall: i64) -> Result<Frames, Error> {
    if !has(db, "strip_footing")? {
        return Ok(vec![]);
    }
    let ids: Vec<i64> = db
        .prepare("SELECT id FROM strip_footing WHERE wall=?1 ORDER BY id")?
        .query_map([wall], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    ids.into_iter().map(|id| Ok((id, crate::rebar::strip_frame(db, id)?))).collect()
}

/// The strip footing runs under both parts: its row is cut at the same share of the length as the
/// wall, now, so that the bars are written in the frames the two rows end up with.
fn split_footings(db: &Connection, s: &mut Snapshots, wall: i64, new: i64, t: f64, frames: &Frames) -> Result<(), Error> {
    if frames.is_empty() {
        return Ok(());
    }
    let w = super::wall_row(db, new)?;
    let rest = if w.bulge == 0.0 { super::len(super::sub(w.b, w.a)) } else { super::arc_of(&w, Target::Wall(new))?.length() };
    let f = t / (t + rest);
    s.watermark(db, "strip_footing")?;
    for &(id, was) in frames {
        let sql = "SELECT ax,ay,bx,by,bulge FROM strip_footing WHERE id=?1";
        let [ax, ay, bx, by, bulge]: [f64; 5] =
            db.query_row(sql, [id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]))?;
        let arc = if bulge == 0.0 {
            None
        } else {
            let a = ArcAxis::new(v2(ax, ay), v2(bx, by), bulge, Tol::default());
            Some(a.map_err(|e| Error::Geom(format!("strip footing {id}: {e}")))?)
        };
        let (p, first, second) = match &arc {
            None => (v2(ax + (bx - ax) * f, ay + (by - ay) * f), 0.0, 0.0),
            Some(a) => {
                let part = |k: f64| (a.sweep * k / 4.0).tan();
                (a.point_at(a.length() * f), part(f), part(1.0 - f))
            }
        };
        for (_, n) in dup_rows(db, "strip_footing", "id", id, &[("wall", new)])? {
            s.save(db, "strip_footing", "id", id)?;
            db.execute("UPDATE strip_footing SET bx=?2, by=?3, bulge=?4 WHERE id=?1", params![id, p.x, p.y, first])?;
            db.execute("UPDATE strip_footing SET ax=?2, ay=?3, bulge=?4 WHERE id=?1", params![n, p.x, p.y, second])?;
            super::line_ops::copy_sides(db, s, "strip_footing", id, n)?;
            // share of the footing's length at a plan point
            let station = |q: V2| match &arc {
                None => ((q.x - ax) * (bx - ax) + (q.y - ay) * (by - ay)) / ((bx - ax).powi(2) + (by - ay).powi(2)),
                Some(a) => a.param_of(q) / a.length(),
            };
            split_strip_bars(db, s, (id, n), was, station, f)?;
        }
    }
    Ok(())
}

/// [`split_wall_bars`] for the footing, whose free bars are measured from a corner of its joined
/// outline and not from the start of the wall. A kept bar is written again too: `strips_after` does
/// that only for sets older than this edit.
fn split_strip_bars(
    db: &Connection,
    s: &mut Snapshots,
    (id, new): (i64, i64),
    was: Option<(V3, V3, V3)>,
    station: impl Fn(V2) -> f64,
    cut: f64,
) -> Result<(), Error> {
    copy_bars(db, s, "strip_footing", id, new)?;
    let old = bar_ids(db, "strip_footing", id, false)?;
    let now = crate::rebar::strip_frame(db, new)?;
    let kept = crate::rebar::strip_frame(db, id)?;
    for (o, n) in old.into_iter().zip(bar_ids(db, "strip_footing", new, false)?) {
        if let (true, Some((p, ex, ey)), Some((q, fx, fy))) =
            (bar_ids(db, "strip_footing", id, true)?.contains(&o), was, now)
        {
            let e = ends(db, o)?;
            let world = [p + ex * e[0] + ey * e[1], p + ex * e[3] + ey * e[4]];
            let [a, b] = world.map(|w| station(v2(w.x, w.y)));
            let into = |(q, fx, fy): (V3, V3, V3)| {
                let [u, v] = world.map(|w| {
                    let d = v3(w.x, w.y, q.z) - q;
                    (d.dot(fx), d.dot(fy))
                });
                [u.0, u.1, e[2], v.0, v.1, e[5]]
            };
            if let Some(frame) = kept.filter(|_| a.min(b) < cut) {
                s.save(db, "rebar_set", "id", o)?;
                set_ends(db, o, into(frame))?;
            }
            if a.max(b) <= cut {
                db.execute("DELETE FROM rebar_set WHERE id=?1", [n])?;
                continue;
            }
            set_ends(db, n, into((q, fx, fy)))?;
            if a.min(b) >= cut {
                s.save(db, "rebar_set", "id", o)?;
                db.execute("DELETE FROM rebar_set WHERE id=?1", [o])?;
            }
        }
        same_phase(db, s, "rebar_set", o, n)?;
    }
    Ok(())
}

/// Meshes reinforce both parts; a free bar goes to the part it lies in, across the cut to both.
fn split_wall_bars(db: &Connection, s: &mut Snapshots, wall: i64, new: i64, t: f64) -> Result<(), Error> {
    copy_bars(db, s, "wall", wall, new)?;
    let old = bar_ids(db, "wall", wall, false)?;
    for (o, n) in old.into_iter().zip(bar_ids(db, "wall", new, false)?) {
        if bar_ids(db, "wall", wall, true)?.contains(&o) {
            let mut e = ends(db, o)?;
            let (lo, hi) = (e[0].min(e[3]), e[0].max(e[3]));
            if hi <= t {
                db.execute("DELETE FROM rebar_set WHERE id=?1", [n])?;
                continue;
            }
            e[0] -= t;
            e[3] -= t;
            set_ends(db, n, e)?;
            if lo >= t {
                s.save(db, "rebar_set", "id", o)?;
                db.execute("DELETE FROM rebar_set WHERE id=?1", [o])?;
            }
        }
        same_phase(db, s, "rebar_set", o, n)?;
    }
    Ok(())
}

/// Whether an element of `table` has reinforcement of its own.
pub(super) fn has_bars(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    for kind in host_kinds(table) {
        if !bar_ids(db, kind, id, false)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The rows of a query on `args` as text, sorted: to compare what two elements carry.
fn told(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<String>, Error> {
    let mut st = db.prepare(sql)?;
    let n = st.column_count();
    let rows = st.query_map(args, |r| (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i)).collect::<Result<Vec<_>, _>>())?;
    let mut out = rows.map(|r| Ok(format!("{:?}", r?))).collect::<Result<Vec<_>, Error>>()?;
    out.sort();
    Ok(out)
}

/// Bars of piece `n`, which starts at station `at` of wall `k`, reinforce that wall: the same mesh
/// in both is one, a free bar stays where it lies. False, when the two are reinforced differently.
pub(super) fn unite_bars(db: &Connection, s: &mut Snapshots, k: i64, n: i64, at: f64) -> Result<bool, Error> {
    if let Some(kind) = adj_kind(db, "wall")? {
        let sql = "SELECT dax,day,daz,dbx,dby,dbz,rel_a,rel_b FROM analytical_adj WHERE kind=?1 AND ref=?2";
        if told(db, sql, params![kind, k])? != told(db, sql, params![kind, n])? {
            return Ok(false);
        }
    }
    if has(db, "rebar_cover")? {
        let sql = "SELECT face, cover FROM rebar_cover WHERE host_kind='wall' AND host=?1";
        if told(db, sql, [k])? != told(db, sql, [n])? {
            return Ok(false);
        }
    }
    if !has(db, "rebar_set")? {
        return Ok(true);
    }
    let own = ["id", "host", "pos", "count", "mark", "ax", "bx"];
    let cols: Vec<String> = db
        .prepare("SELECT name FROM pragma_table_info('rebar_set')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .filter(|c| c.as_ref().map_or(true, |c| !own.contains(&c.as_str())))
        .collect::<Result<_, _>>()?;
    let sql = format!("SELECT {} FROM rebar_set WHERE id=?1", cols.join(","));
    let free = bar_ids(db, "wall", n, true)?;
    let mesh = |wall: i64| -> Result<Vec<String>, Error> {
        let free = bar_ids(db, "wall", wall, true)?;
        let mut v = vec![];
        for id in bar_ids(db, "wall", wall, false)? {
            if !free.contains(&id) {
                v.extend(told(db, &sql, [id])?);
            }
        }
        v.sort();
        Ok(v)
    };
    if mesh(k)? != mesh(n)? {
        return Ok(false);
    }
    for id in bar_ids(db, "wall", n, false)? {
        s.save(db, "rebar_set", "id", id)?;
        let mut twin = !free.contains(&id);
        if !twin {
            let mut e = ends(db, id)?;
            e[0] += at;
            e[3] += at;
            // a bar across the cut was given to both parts
            for o in bar_ids(db, "wall", k, true)? {
                let near = ends(db, o)?.iter().zip(&e).all(|(a, b)| (a - b).abs() < 1e-6);
                twin |= near && told(db, &sql, [o])? == told(db, &sql, [id])?;
            }
            set_ends(db, id, e)?;
        }
        if twin {
            db.execute("DELETE FROM rebar_set WHERE id=?1", [id])?;
        } else {
            db.execute("UPDATE rebar_set SET host=?2 WHERE id=?1", [id, k])?;
        }
    }
    Ok(true)
}

/// A part cut off was built and demolished when the whole was: no row means the first phase, and
/// without one of its own the part would get the current one.
fn same_phase(db: &Connection, s: &mut Snapshots, table: &str, old: i64, new: i64) -> Result<(), Error> {
    let first = crate::phases::first(db)?;
    s.watermark(db, "elem_phase")?;
    let n = db.execute(
        "INSERT OR IGNORE INTO elem_phase(kind,ref,created,demolished) \
         SELECT kind,?3,created,demolished FROM elem_phase WHERE kind=?1 AND ref=?2",
        params![table, old, new],
    )?;
    if let (0, Some(f)) = (n, first) {
        if crate::phases::current(db)? != Some(f) {
            db.execute(
                "INSERT OR IGNORE INTO elem_phase(kind,ref,created,demolished) VALUES (?1,?2,?3,NULL)",
                params![table, new, f],
            )?;
        }
    }
    Ok(())
}

/// How far off a slab's outline a wall may stand and still rest on it (a facade wall on the edge).
const BY_EDGE: f64 = 0.3;

/// Whether slab `slab` still reaches under or over wall `wall`.
fn slab_reaches(db: &Connection, slab: i64, wall: i64) -> Result<bool, Error> {
    let (ax, ay, bx, by): (f64, f64, f64, f64) =
        db.query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [wall], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
    let rings = super::slab_rings(db, slab)?;
    let Some((_, ring)) = rings.iter().find(|r| r.0 == 0) else { return Ok(false) };
    let near = |p: P| {
        let next = ring.iter().cycle().skip(1);
        ring.iter().zip(next).any(|(a, b)| {
            let (d, w) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
            let t = ((w.0 * d.0 + w.1 * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-12)).clamp(0.0, 1.0);
            (w.0 - d.0 * t).hypot(w.1 - d.1 * t) <= BY_EDGE
        })
    };
    Ok([0.1, 0.5, 0.9].iter().any(|k| {
        let p = (ax + (bx - ax) * k, ay + (by - ay) * k);
        inside(ring, p) || near(p)
    }))
}

/// Notes a copy that came without an attachment of its original, for [`Model::take_let_go`].
fn let_go(db: &Connection, wall: i64) -> Result<(), Error> {
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS ddc_let_go(wall INTEGER PRIMARY KEY)")?;
    db.execute("INSERT OR IGNORE INTO temp.ddc_let_go(wall) VALUES (?1)", [wall])?;
    Ok(())
}

/// A copied wall hangs on the copy of its roof or slab; copied alone it stays on the original
/// where that still reaches it, and elsewhere keeps the height it was seen with. A copied roof
/// joins the copy of the roof it joined.
pub(super) fn relink(db: &Connection, copies: &[(&str, i64, i64)]) -> Result<(), Error> {
    let twin = |table: &str, old: i64| copies.iter().find(|c| c.0 == table && c.1 == old).map(|c| c.2);
    for &(table, old, new) in copies {
        if table == "comp" {
            // a fitting copied with its floor or ceiling stands on the copy
            for (col, host) in [("host_slab", "slab"), ("host_ceiling", "ceiling")] {
                let on: Option<i64> =
                    db.query_row(&format!("SELECT {col} FROM comp WHERE id=?1"), [new], |r| r.get(0))?;
                if let Some(n) = on.and_then(|h| twin(host, h)) {
                    db.execute(&format!("UPDATE comp SET {col}=?2 WHERE id=?1"), [new, n])?;
                }
            }
        }
        if table == "wall" {
            relink_slabs(db, old, new, &twin)?;
            relink_roof(db, new, &twin)?;
        }
        if table == "roof" && has(db, "roof_ext")? {
            let target: Option<i64> = db
                .query_row("SELECT join_roof FROM roof_ext WHERE roof=?1", [new], |r| r.get(0))
                .optional()?
                .flatten();
            if let Some(n) = target.and_then(|t| twin("roof", t)) {
                db.execute("UPDATE roof_ext SET join_roof=?2 WHERE roof=?1", [new, n])?;
            }
        }
    }
    Ok(())
}

fn relink_slabs(db: &Connection, old: i64, new: i64, twin: &dyn Fn(&str, i64) -> Option<i64>) -> Result<(), Error> {
    if !has(db, "wall_attach")? {
        return Ok(());
    }
    let held: Vec<(String, i64)> = db
        .prepare_cached("SELECT side,slab FROM wall_attach WHERE wall=?1")?
        .query_map([new], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (side, slab) in held {
        if let Some(n) = twin("slab", slab) {
            db.execute("UPDATE wall_attach SET slab=?3 WHERE wall=?1 AND side=?2", params![new, side, n])?;
        } else if !slab_reaches(db, slab, new)? {
            if side == "base" {
                keep_bottom(db, new, crate::cuts::flat_base(db, old)?.unwrap_or(0.0))?;
            }
            db.execute("DELETE FROM wall_attach WHERE wall=?1 AND side=?2", params![new, side])?;
            let_go(db, new)?;
        }
    }
    Ok(())
}

fn relink_roof(db: &Connection, new: i64, twin: &dyn Fn(&str, i64) -> Option<i64>) -> Result<(), Error> {
    let (roof, auto): (Option<i64>, i64) = db.query_row(
        "SELECT top_roof, COALESCE(top_auto,0) FROM wall WHERE id=?1",
        [new],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    // a top the roof rule sets is set again by the rule
    let Some(roof) = roof.filter(|_| auto != 1) else { return Ok(()) };
    let target = twin("roof", roof).unwrap_or(roof);
    match crate::roofs::top_under(db, new, target) {
        Ok(top) => {
            db.execute(
                "UPDATE wall SET top_roof=?2, top_profile=?3, top_core=NULL WHERE id=?1",
                params![new, target, crate::walls::top_profile_text(&top)],
            )?;
        }
        Err(Error::Invalid(_)) => {
            db.execute("UPDATE wall SET top_roof=NULL, top_core=NULL, top_auto=0 WHERE id=?1", [new])?;
            let_go(db, new)?;
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

/// The bottom of an attached wall is not stored in its row: a wall let go of its floor takes the
/// level offset `dz` into its base, and its top, measured from there, stays where it was.
fn keep_bottom(db: &Connection, wall: i64, dz: f64) -> Result<(), Error> {
    let top: Option<String> = db.query_row("SELECT top_profile FROM wall WHERE id=?1", [wall], |r| r.get(0))?;
    let top = top.as_deref().and_then(crate::walls::parse_top_profile).map(|p| {
        crate::walls::top_profile_text(&p.iter().map(|q| (q.0, q.1 - dz)).collect::<Vec<_>>())
    });
    db.execute(
        "UPDATE wall SET base_offset=base_offset+?2, height=height-?2, top_profile=?3 WHERE id=?1",
        params![wall, dz, top],
    )?;
    Ok(())
}

/// Copies raised to another height hold on only to what was raised with them.
pub(super) fn detach_raised(db: &Connection, made: &[Target], rise: f64) -> Result<(), Error> {
    let slabs: Vec<i64> = made.iter().filter_map(|t| if let Target::Slab(i) = t { Some(*i) } else { None }).collect();
    let roofs: Vec<i64> = made.iter().filter_map(|t| if let Target::Roof(i) = t { Some(*i) } else { None }).collect();
    for t in made {
        let Target::Wall(w) = t else { continue };
        let mut lost = 0;
        if has(db, "wall_attach_level")? {
            lost += db.execute("DELETE FROM wall_attach_level WHERE wall=?1", [w])?;
        }
        if has(db, "wall_attach")? {
            let held: Vec<(String, i64)> = db
                .prepare_cached("SELECT side,slab FROM wall_attach WHERE wall=?1")?
                .query_map([w], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            for (side, slab) in held.into_iter().filter(|x| !slabs.contains(&x.1)) {
                // the floor stayed below: its offset from the raised base, less the rise
                if side == "base" {
                    if let Some(dz) = crate::cuts::flat_base(db, *w)? {
                        keep_bottom(db, *w, dz + rise)?;
                    }
                }
                lost += db.execute("DELETE FROM wall_attach WHERE wall=?1 AND slab=?2", [*w, slab])?;
            }
        }
        let roof: Option<i64> = db.query_row("SELECT top_roof FROM wall WHERE id=?1", [w], |r| r.get(0))?;
        if roof.is_some_and(|r| !roofs.contains(&r)) {
            lost += db.execute("UPDATE wall SET top_roof=NULL, top_core=NULL, top_auto=0 WHERE id=?1", [w])?;
        }
        if lost > 0 {
            let_go(db, *w)?;
        }
    }
    Ok(())
}

/// The walls [`let_go`] noted in the operation just written; the notes go with it.
pub(super) fn drain(db: &Connection) -> usize {
    let count = "SELECT count(*) FROM temp.ddc_let_go";
    let n = db.query_row(count, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    if n > 0 {
        let _ = db.execute("DELETE FROM temp.ddc_let_go", []);
    }
    n as usize
}

impl crate::Model {
    /// How many copied walls came without an attachment of their original since the last call.
    pub fn take_let_go(&mut self) -> usize {
        std::mem::take(&mut self.let_go)
    }
}

/// A mirrored wall runs the other way: what is measured from its start is measured from the other end.
pub(crate) fn flip(db: &Connection, wall: i64) -> Result<(), Error> {
    if has(db, "wall_join")? {
        db.execute("UPDATE wall_join SET end_=-1-end_ WHERE wall=?1", [wall])?;
        db.execute("UPDATE wall_join SET end_=end_+2 WHERE wall=?1", [wall])?;
    }
    if has(db, "wall_sweep")? {
        let (ax, ay, bx, by, bulge): (f64, f64, f64, f64, f64) = db.query_row(
            "SELECT ax,ay,bx,by,bulge FROM wall WHERE id=?1",
            [wall],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        // arc length of a bulge = tan(sweep / 4) over the chord
        let chord = (bx - ax).hypot(by - ay);
        let half = 2.0 * bulge.abs().atan();
        let len = if bulge == 0.0 { chord } else { chord * half / half.sin() };
        db.execute(
            "UPDATE wall_sweep SET s0=max(?2-s1,0.0), s1=?2-s0 WHERE wall=?1 AND s0<?2",
            params![wall, len],
        )?;
    }
    Ok(())
}

/// Snapshot of what [`turn`] rewrites.
pub(super) fn save(db: &Connection, s: &mut Snapshots, table: &str, id: i64) -> Result<(), Error> {
    if table == "wall" {
        for t in ["wall_sweep", "wall_join"] {
            if has(db, t)? {
                s.save(db, t, "wall", id)?;
            }
        }
    }
    if adj_kind(db, table)?.is_some() {
        s.save(db, "analytical_adj", "ref", id)?;
    }
    if !DRAWN.contains(&table) {
        return Ok(());
    }
    if has(db, "sketch")? {
        s.save(db, "sketch", "host", id)?;
        for (o, _) in openings(db, table, id)? {
            s.save(db, "sketch", "host", o)?;
        }
    }
    if table == "slab" && has(db, "slab_shape")? {
        s.save(db, "slab_shape", "slab", id)?;
    }
    Ok(())
}

fn point(xf: &Xf, p: V2) -> V2 {
    let q = xf.p((p.x, p.y));
    v2(q.0, q.1)
}

/// Angle of the image of the direction at angle `a`.
fn angle(xf: &Xf, a: f64) -> f64 {
    let d = xf.dir((a.cos(), a.sin()));
    d.1.atan2(d.0)
}

fn curve(xf: &Xf, c: &SketchCurve) -> SketchCurve {
    let way = if xf.mirrored() { -1.0 } else { 1.0 };
    match c {
        SketchCurve::Line { a, b } => SketchCurve::Line { a: point(xf, *a), b: point(xf, *b) },
        SketchCurve::Arc { c, r, a0, sweep } => SketchCurve::Arc {
            c: point(xf, *c),
            r: r * xf.k,
            a0: angle(xf, *a0),
            sweep: sweep * way,
        },
        SketchCurve::Ellipse { c, rx, ry, rot, t0, sweep } => SketchCurve::Ellipse {
            c: point(xf, *c),
            rx: rx * xf.k,
            ry: ry * xf.k,
            rot: angle(xf, *rot),
            t0: t0 * way,
            sweep: sweep * way,
        },
        SketchCurve::Spline { ctrl } => SketchCurve::Spline { ctrl: ctrl.iter().map(|p| point(xf, *p)).collect() },
    }
}

fn turn_sketch(db: &Connection, xf: &Xf, kind: &str, id: i64) -> Result<(), Error> {
    let old: Option<String> = db
        .query_row("SELECT data FROM sketch WHERE host_kind=?1 AND host=?2", params![kind, id], |r| r.get(0))
        .optional()?;
    let Some(old) = old else { return Ok(()) };
    let mut sk = crate::sketch::parse_sketch(&old)?;
    for c in &mut sk.curves {
        *c = curve(xf, c);
    }
    let new = crate::sketch::sketch_text(&sk);
    if new != old {
        db.execute("UPDATE sketch SET data=?3 WHERE host_kind=?1 AND host=?2", params![kind, id, new])?;
    }
    Ok(())
}

/// Shape rows: points and lines move; a mirror reverses the rings, so their vertex numbers turn too.
fn turn_shape(db: &Connection, xf: &Xf, slab: i64) -> Result<(), Error> {
    let old: Option<String> =
        db.query_row("SELECT data FROM slab_shape WHERE slab=?1", [slab], |r| r.get(0)).optional()?;
    let Some(old) = old else { return Ok(()) };
    let mut out = vec![];
    for line in old.lines() {
        let mut it = line.split_whitespace();
        let k = it.next().unwrap_or("");
        let v: Vec<f64> = it.filter_map(|x| x.parse().ok()).collect();
        let at = |x: f64, y: f64| -> P { xf.p((x, y)) };
        out.push(match (k, v.as_slice()) {
            ("R", [ring, i, dz]) if xf.mirrored() => {
                let sql = "SELECT count(*) FROM slab_vertex WHERE slab=?1 AND ring=?2";
                let n: i64 = db.query_row(sql, params![slab, *ring as i64], |r| r.get(0))?;
                format!("R {ring} {} {dz}", (n - 1 - *i as i64).max(0))
            }
            ("P", [x, y, z]) => {
                let p = at(*x, *y);
                format!("P {} {} {z}", p.0, p.1)
            }
            ("S", [ax, ay, bx, by, za, zb]) => {
                let (a, b) = (at(*ax, *ay), at(*bx, *by));
                format!("S {} {} {} {} {za} {zb}", a.0, a.1, b.0, b.1)
            }
            _ => line.to_string(),
        });
    }
    let new = out.join("\n");
    if new != old {
        db.execute("UPDATE slab_shape SET data=?2 WHERE slab=?1", params![slab, new])?;
    }
    Ok(())
}

/// The sketch, cut openings and shape of a host that has just been moved, turned or mirrored.
pub(super) fn turn(db: &Connection, xf: &Xf, table: &str, id: i64) -> Result<(), Error> {
    if table == "wall" && xf.mirrored() {
        flip(db, id)?;
    }
    turn_adj(db, xf, table, id)?;
    if !DRAWN.contains(&table) {
        return Ok(());
    }
    if has(db, "sketch")? {
        turn_sketch(db, xf, table, id)?;
        for (o, _) in openings(db, table, id)? {
            turn_sketch(db, xf, "host_opening", o)?;
        }
    }
    if table == "slab" && has(db, "slab_shape")? {
        turn_shape(db, xf, id)?;
    }
    Ok(())
}

/// Even-odd test of a point against one ring.
fn inside(ring: &[P], p: P) -> bool {
    let next = ring.iter().cycle().skip(1);
    let crossed = ring.iter().zip(next).filter(|(a, b)| {
        (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0)
    });
    crossed.count() % 2 == 1
}

/// After slab `new` was cut off `slab` with copies of everything: each opening stays with the part
/// its middle lies on, and neither part keeps the sketch of the whole outline.
pub(super) fn split(
    db: &Connection,
    s: &mut Snapshots,
    slab: i64,
    new: i64,
    left: &[P],
    right: &[P],
) -> Result<(), Error> {
    // the copies are in the order of their originals
    let old = bar_ids(db, "slab", slab, false)?;
    for (o, n) in old.into_iter().zip(bar_ids(db, "slab", new, false)?) {
        let e = bar_ids(db, "slab", slab, true)?.contains(&o).then(|| ends(db, o)).transpose()?;
        if e.is_some_and(|e| !holds(left, &e)) {
            db.execute("DELETE FROM rebar_set WHERE id=?1", [n])?;
            continue;
        }
        same_phase(db, s, "rebar_set", o, n)?;
        if e.is_some_and(|e| !holds(right, &e)) {
            s.save(db, "rebar_set", "id", o)?;
            db.execute("DELETE FROM rebar_set WHERE id=?1", [o])?;
        }
    }
    if has(db, "host_opening")? {
        let had = crate::cuts::openings_of(db, "slab", slab)?;
        for (old, copy) in had.iter().zip(crate::cuts::openings_of(db, "slab", new)?) {
            let n = old.ring.len().max(1) as f64;
            let mid = old.ring.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
            let gone = if inside(left, mid) { old.id } else { copy.id };
            if gone == old.id {
                s.save(db, "host_opening", "id", gone)?;
                s.save(db, "sketch", "host", gone)?;
            }
            db.execute("DELETE FROM sketch WHERE host_kind='host_opening' AND host=?1", [gone])?;
            db.execute("DELETE FROM host_opening WHERE id=?1", [gone])?;
        }
    }
    same_phase(db, s, "slab", slab, new)?;
    if has(db, "sketch")? {
        s.save(db, "sketch", "host", slab)?;
        db.execute("DELETE FROM sketch WHERE host_kind='slab' AND host IN (?1,?2)", [slab, new])?;
    }
    Ok(())
}
