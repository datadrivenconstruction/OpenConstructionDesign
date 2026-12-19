// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What part of the model a sheet of a drawing set shows. A level has one plan in the model; the
//! site, roof, ceiling, structural and building service plans are that plan with elements taken
//! away and added, chosen by the sheet field [`ddc_model::DSET_CONTENT`] each time the sheet is
//! drawn, so every one of them follows the model.

use std::collections::{BTreeMap, HashMap, HashSet};

use ddc_model::{
    LineClass, Model, PlanView, SheetDef, StructClass, Tag, TagCat, TagHost, TagSpec, TagText, ViewKey, ViewPrim,
    ViewRef, DSET_CONTENT, INNER_CHAIN,
};

use super::SheetError;

type P = (f64, f64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// The floor plan without the runs of the building services, which have their own sheets.
    Floor,
    Site,
    Roof,
    Ceiling,
    Structure,
    /// The runs of one service domain (`duct`, `pipe`, ...) over the walls and rooms.
    Service(String),
    /// A cropped part of a plan at a larger scale.
    Enlarged,
    /// A cropped junction of a section at a larger scale.
    Detail,
}

/// Table names the structural and roof plans draw themselves; a plan that has them already
/// gives them up, so nothing is drawn twice.
const BODIES: [&str; 12] = [
    "col", "column", "beam", "roof", "brace", "truss", "beam_system", "footing", "iso_footing", "strip_footing", "raft",
    "slab",
];
/// A run shorter than this gets no size label, m.
const LABEL_RUN: f64 = 1.5;

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

fn sql(e: rusqlite::Error) -> SheetError {
    SheetError(e.to_string())
}

impl Content {
    pub fn key(&self) -> String {
        match self {
            Content::Floor => "floor".into(),
            Content::Site => "site".into(),
            Content::Roof => "roof".into(),
            Content::Ceiling => "ceiling".into(),
            Content::Structure => "structure".into(),
            Content::Service(d) => format!("service:{d}"),
            Content::Enlarged => "enlarged".into(),
            Content::Detail => "detail".into(),
        }
    }

    /// The content of a sheet; None: its views as the model draws them.
    pub fn of(s: &SheetDef) -> Option<Content> {
        let v = s.fields.get(DSET_CONTENT)?.trim();
        Some(match v {
            "floor" => Content::Floor,
            "site" => Content::Site,
            "roof" => Content::Roof,
            "ceiling" => Content::Ceiling,
            "structure" => Content::Structure,
            "enlarged" => Content::Enlarged,
            "detail" => Content::Detail,
            _ => Content::Service(v.strip_prefix("service:")?.to_string()),
        })
    }

    /// Its plans mark where the sections and elevations are taken.
    pub fn marks_views(&self) -> bool {
        matches!(self, Content::Floor | Content::Roof)
    }

    /// Its plans label rooms, so a typical floor shows the shared part of their numbers.
    pub fn shows_rooms(&self) -> bool {
        matches!(self, Content::Floor | Content::Ceiling | Content::Service(_) | Content::Enlarged)
    }
}

/// The table name of a structural body in paint and hide rules.
fn table_of(kind: &'static str) -> &'static str {
    match kind {
        "column" => "col",
        "footing" => "iso_footing",
        k => k,
    }
}

fn is_body(p: &ViewPrim) -> bool {
    matches!(p, ViewPrim::SectionCut { table, .. } | ViewPrim::Edge { table, .. } if BODIES.contains(table))
}

/// Structural bodies of `level` as plan prims: what the cut goes through filled, the rest lines.
fn bodies(m: &Model, level: i64, cut: f64, keep: &dyn Fn(&str) -> bool) -> Result<Vec<ViewPrim>, SheetError> {
    let mut out = vec![];
    for s in m.struct_plan(level, cut).map_err(me)? {
        if !keep(s.kind) || s.pts.len() < 2 {
            continue;
        }
        let table = table_of(s.kind);
        if s.class == StructClass::Cut && s.closed {
            out.push(ViewPrim::SectionCut {
                table,
                element: s.id,
                material: String::new(),
                rings: s.pts.clone(),
                holes: vec![],
            });
            continue;
        }
        let class = match s.class {
            StructClass::Hidden => LineClass::Beyond,
            _ => LineClass::Projection,
        };
        let n = s.pts.len();
        let last = if s.closed { n } else { n - 1 };
        for i in 0..last {
            out.push(ViewPrim::Edge { table, element: s.id, class, a: s.pts[i], b: s.pts[(i + 1) % n] });
        }
    }
    Ok(out)
}

fn label(level: i64, at: P, off: P, text: String) -> ViewPrim {
    ViewPrim::Tag {
        tag: Tag {
            id: 0,
            spec: TagSpec { level, host: TagHost::Comp(0), offset: off, leader: false },
            cat: TagCat::Comp,
            anchor: at,
            head: (at.0 + off.0, at.1 + off.1),
            text: TagText { mark: text, ..Default::default() },
        },
    }
}

/// A member type of the structure: its mark on the drawings and what the model holds of it.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberType {
    /// Column or beam: `C1`, `B1`, numbered by type name.
    pub mark: String,
    pub beam: bool,
    pub id: i64,
    pub name: String,
    pub material: String,
    pub count: usize,
    pub length: f64,
    pub volume: f64,
}

/// Column and beam types in use, columns first, by name; marks count from 1 in that order.
pub fn member_types(m: &Model) -> Result<Vec<MemberType>, SheetError> {
    let mut out: Vec<MemberType> = vec![];
    for (beam, table, kind, letter) in [(false, "col", "column", "C"), (true, "beam", "beam", "B")] {
        let q = format!(
            "SELECT t.id, t.name, t.material, count(*), COALESCE(sum(q.length),0), COALESCE(sum(q.volume),0)
             FROM {table} e JOIN member_type t ON t.id=e.mtype
             LEFT JOIN member_qty q ON q.ref=e.id AND q.kind='{kind}'
             GROUP BY t.id ORDER BY t.name, t.id"
        );
        let mut st = m.sql().prepare(&q).map_err(sql)?;
        let rows = st
            .query_map([], |r| {
                Ok(MemberType {
                    mark: String::new(),
                    beam,
                    id: r.get(0)?,
                    name: r.get(1)?,
                    material: r.get(2)?,
                    count: r.get::<_, i64>(3)? as usize,
                    length: r.get(4)?,
                    volume: r.get(5)?,
                })
            })
            .map_err(sql)?;
        for (k, r) in rows.enumerate() {
            let mut t = r.map_err(sql)?;
            t.mark = format!("{letter}{}", k + 1);
            out.push(t);
        }
    }
    Ok(out)
}

/// Marks of the columns and beams of a level beside them.
fn member_labels(m: &Model, level: i64) -> Result<Vec<ViewPrim>, SheetError> {
    let types = member_types(m)?;
    let mark = |beam: bool, t: i64| types.iter().find(|x| x.beam == beam && x.id == t).map(|x| x.mark.clone());
    let mut out = vec![];
    let mut st = m.sql().prepare("SELECT mtype, x, y FROM col WHERE level=?1 ORDER BY id").map_err(sql)?;
    let cols: Vec<(i64, f64, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    for (t, x, y) in cols {
        if let Some(s) = mark(false, t) {
            out.push(label(level, (x, y), (0.65, 0.5), s));
        }
    }
    let mut st = m.sql().prepare("SELECT mtype, ax, ay, bx, by FROM beam WHERE level=?1 ORDER BY id").map_err(sql)?;
    let beams: Vec<(i64, f64, f64, f64, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    for (t, ax, ay, bx, by) in beams {
        if let Some(s) = mark(true, t) {
            out.push(label(level, ((ax + bx) / 2.0, (ay + by) / 2.0), (0.0, 0.0), s));
        }
    }
    Ok(out)
}

/// Plan size and depth of the footings of a level beside them, mm: `600 x 500`, `1400 x 1400 x 500`.
fn footing_labels(m: &Model, level: i64) -> Result<Vec<ViewPrim>, SheetError> {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let mut out = vec![];
    let mut st = m
        .sql()
        .prepare("SELECT ax, ay, bx, by, width, depth FROM strip_footing WHERE level=?1 ORDER BY id")
        .map_err(sql)?;
    let strips: Vec<(f64, f64, f64, f64, f64, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    for (ax, ay, bx, by, w, h) in strips {
        let l = (bx - ax).hypot(by - ay);
        if l <= 0.0 {
            continue;
        }
        // a third along: the middle is where axes and other marks meet; beside the wall on it
        let at = (ax + (bx - ax) * 0.3, ay + (by - ay) * 0.3);
        let off = w / 2.0 + 0.5;
        out.push(label(level, at, (-(by - ay) / l * off, (bx - ax) / l * off), format!("{} x {}", mm(w), mm(h))));
    }
    let mut st = m.sql().prepare("SELECT id, x, y FROM iso_footing WHERE level=?1 ORDER BY id").map_err(sql)?;
    let pads: Vec<(i64, f64, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    for (id, x, y) in pads {
        let f = m.footing(id).map_err(me)?;
        let Some(s) = f.steps.first() else { continue };
        let h: f64 = f.steps.iter().map(|s| s.h).sum();
        out.push(label(level, (x, y), (0.0, -s.l / 2.0 - 0.45), format!("{} x {} x {}", mm(s.w), mm(s.l), mm(h))));
    }
    Ok(out)
}

/// The text and leader of a note on a detail: `at` what it names, `head` the middle of the text.
fn note(at: P, head: P, text: String) -> ViewPrim {
    match label(0, at, (head.0 - at.0, head.1 - at.1), text) {
        ViewPrim::Tag { mut tag } => {
            tag.spec.leader = true;
            ViewPrim::Tag { tag }
        }
        p => p,
    }
}

/// Where a vertical line at `x` is inside `ring`: the middle of the widest stretch.
fn mid_at(ring: &[P], x: f64) -> Option<f64> {
    let mut ys: Vec<f64> = vec![];
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a.0 > x) != (b.0 > x) {
            ys.push(a.1 + (x - a.0) / (b.0 - a.0) * (b.1 - a.1));
        }
    }
    ys.sort_by(f64::total_cmp);
    ys.chunks_exact(2).max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0]))).map(|c| (c[0] + c[1]) / 2.0)
}

/// Size of a note on paper: a character and the frame around the text, mm.
const NOTE_CHAR: f64 = 2.5;
const NOTE_STEP: f64 = 8.5;
/// The scale details are drawn at; their notes are laid out for it.
pub(super) const DETAIL_SCALE: f64 = 10.0;

/// What the cut parts of a detail are: wall layers beside the wall, floor layers under the
/// floor, the roof above and the footing at the bottom, each with its thickness, mm.
fn detail_notes(m: &Model, prims: &[ViewPrim], c: [f64; 4]) -> Result<Vec<ViewPrim>, SheetError> {
    let k = DETAIL_SCALE / 1000.0;
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let half = |s: &str| (s.chars().count() as f64 + 1.0) * NOTE_CHAR * k / 2.0;
    let (step, edge) = (NOTE_STEP * k, 3.0 * k);
    // the cut pieces in the detail with their box
    let mut walls: BTreeMap<i64, ([f64; 4], String)> = BTreeMap::new();
    let mut floors: BTreeMap<i64, ([f64; 4], String)> = BTreeMap::new();
    let mut out = vec![];
    let (mut roofs, mut footings) = (HashSet::new(), HashSet::new());
    for p in prims {
        let ViewPrim::SectionCut { table, element, material, rings, .. } = p else { continue };
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for q in rings {
            b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
        }
        if !(b[0] < c[2] && b[2] > c[0] && b[1] < c[3] && b[3] > c[1]) {
            continue;
        }
        match *table {
            // stacked walls repeat their layers: the upper one is named
            "wall" => {
                let e = walls.entry(mm(b[0])).or_insert_with(|| (b, material.clone()));
                if b[3] > e.0[3] {
                    *e = (b, material.clone());
                }
            }
            "slab" => {
                floors.entry(-mm(b[3])).or_insert_with(|| (b, material.clone()));
            }
            "roof" if roofs.insert(*element) => {
                let name: String = m
                    .sql()
                    .query_row("SELECT t.name FROM roof r JOIN slab_type t ON t.id=r.stype WHERE r.id=?1", [element], |r| r.get(0))
                    .map_err(sql)?;
                let x = (b[0].max(c[0]) + b[2].min(c[2])) / 2.0;
                if let Some(y) = mid_at(rings, x) {
                    out.push(note((x, y), (c[0] + edge + half(&name), c[3] - step * roofs.len() as f64), name));
                }
            }
            t if t.contains("footing") && footings.insert(*element) => {
                let s = format!("{material} {} x {}", mm(b[2] - b[0]), mm(b[3] - b[1]));
                let at = (b[0].max(c[0]) + 0.05, b[1].max(c[1]) + 0.1);
                out.push(note(at, (c[0] + edge + half(&s), c[1] + step * 0.6), s));
            }
            _ => {}
        }
    }
    for (i, (b, material)) in walls.values().enumerate() {
        let s = format!("{material} {}", mm(b[2] - b[0]));
        let y = b[3].min(c[3]) - step * (i as f64 + 0.7);
        out.push(note(((b[0] + b[2]) / 2.0, y), (c[2] - edge - half(&s), y), s));
    }
    let under = floors.values().map(|f| f.0[1]).fold(f64::INFINITY, f64::min);
    for (i, (b, material)) in floors.values().enumerate() {
        let s = format!("{material} {}", mm(b[3] - b[1]));
        let at = (c[2] - 0.5 + 0.06 * i as f64, (b[1] + b[3]) / 2.0);
        out.push(note(at, (c[2] - edge - half(&s), under - step * (i as f64 + 0.7)), s));
    }
    // a note the frame would cut says half a word: it goes
    out.retain(|p| match p {
        ViewPrim::Tag { tag } => tag.head.1 - step / 2.0 >= c[1] && tag.head.1 + step / 2.0 <= c[3],
        _ => true,
    });
    Ok(out)
}

/// Door and window marks of an enlarged part stay inside it; those of openings outside go.
fn marks_inside(d: &mut PlanView, c: [f64; 4]) {
    const IN: f64 = 0.3;
    d.prims.retain_mut(|p| {
        let ViewPrim::Tag { tag } = p else { return true };
        if !matches!(tag.cat, TagCat::Door | TagCat::Window) {
            return true;
        }
        let on = |q: P| q.0 >= c[0] && q.0 <= c[2] && q.1 >= c[1] && q.1 <= c[3];
        if !on(tag.anchor) || c[2] - c[0] < 2.0 * IN || c[3] - c[1] < 2.0 * IN {
            return false;
        }
        tag.head = (tag.head.0.clamp(c[0] + IN, c[2] - IN), tag.head.1.clamp(c[1] + IN, c[3] - IN));
        tag.spec.offset = (tag.head.0 - tag.anchor.0, tag.head.1 - tag.anchor.1);
        true
    });
}

/// Size of a service run as written beside it: `DN50`, `400x200`, `D160`, mm.
fn run_size(shape: &str, w: f64, h: f64, dn: Option<i64>) -> String {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    match dn {
        Some(d) if d > 0 => format!("DN{d}"),
        _ if shape == "round" => format!("D{}", mm(w.max(h))),
        _ => format!("{}x{}", mm(w), mm(h)),
    }
}

/// Runs of `domain` on a level: their ids and a size label on the longest stretch of each.
fn runs(m: &Model, level: i64, domain: &str) -> Result<(Vec<i64>, Vec<ViewPrim>), SheetError> {
    let mut st = m
        .sql()
        .prepare("SELECT id, shape, w, h, dn, points FROM mep_run WHERE level=?1 AND domain=?2 ORDER BY id")
        .map_err(sql)?;
    type Row = (i64, String, f64, f64, Option<i64>, String);
    let rows: Vec<Row> = st
        .query_map(rusqlite::params![level, domain], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let (mut ids, mut out) = (vec![], vec![]);
    for (id, shape, w, h, dn, pts) in rows {
        ids.push(id);
        let Some(pts) = ddc_model::parse_points(&pts) else {
            continue;
        };
        let len = |s: &[(f64, f64, f64)]| (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
        if let Some(s) = pts.windows(2).max_by(|a, b| len(a).total_cmp(&len(b))).filter(|s| len(s) >= LABEL_RUN) {
            let at = ((s[0].0 + s[1].0) / 2.0, (s[0].1 + s[1].1) / 2.0);
            out.push(label(level, at, (0.0, 0.0), run_size(&shape, w, h, dn)));
        }
    }
    Ok((ids, out))
}

fn in_ring(p: P, ring: &[P]) -> bool {
    let mut on = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            on = !on;
        }
    }
    on
}

/// Walls of `level` with rooms on both sides: they say nothing on a site or roof plan.
fn inner_walls(m: &Model, level: i64) -> Result<HashSet<i64>, SheetError> {
    let mut st = m.sql().prepare("SELECT id FROM room WHERE level=?1").map_err(sql)?;
    let ids: Vec<i64> = st.query_map([level], |r| r.get(0)).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    let mut rooms: Vec<Vec<P>> = vec![];
    for id in ids {
        rooms.extend(m.room_quantities(id).map_err(me)?.and_then(|q| q.rings.into_iter().next()));
    }
    let mut st = m
        .sql()
        .prepare(
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, (SELECT COALESCE(sum(thickness),0) FROM wall_type_layer l WHERE l.wtype=w.wtype)
             FROM wall w WHERE w.level=?1 AND w.bulge=0",
        )
        .map_err(sql)?;
    type Row = (i64, f64, f64, f64, f64, f64);
    let walls: Vec<Row> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let mut out = HashSet::new();
    for (id, ax, ay, bx, by, t) in walls {
        let l = (bx - ax).hypot(by - ay);
        if l <= 0.0 {
            continue;
        }
        let n = (-(by - ay) / l * (t + 0.15), (bx - ax) / l * (t + 0.15));
        let between = |s: f64| {
            let p = (ax + (bx - ax) * s, ay + (by - ay) * s);
            let room = |q: P| rooms.iter().any(|r| in_ring(q, r));
            room((p.0 + n.0, p.1 + n.1)) && room((p.0 - n.0, p.1 - n.1))
        };
        if [0.2, 0.4, 0.6, 0.8].into_iter().all(between) {
            out.insert(id);
        }
    }
    Ok(out)
}

/// The roofs from above as hidden lines: what the plan is cut under.
fn roof_lines(m: &Model) -> Result<Vec<ViewPrim>, SheetError> {
    let mut st = m.sql().prepare("SELECT DISTINCT level FROM roof ORDER BY level").map_err(sql)?;
    let levels: Vec<i64> = st.query_map([], |r| r.get(0)).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    let mut out = vec![];
    for lv in levels {
        out.extend(bodies(m, lv, 1.0e4, &|k| k == "roof")?);
    }
    Ok(out)
}

/// Contour steps of a site plan, finest first, m; the first with at most `CONTOURS` lines is used.
const CONTOUR_STEPS: [f64; 8] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0];
const CONTOURS: f64 = 12.0;
/// A contour shorter than this has no room for its elevation, m.
const CONTOUR_LABEL: f64 = 4.0;

pub(super) fn has_terrain(m: &Model) -> Result<bool, SheetError> {
    Ok(!m.toposolids().map_err(me)?.is_empty())
}

/// The terrain from above: its edge, its regions and the contours with their elevations.
fn terrain(m: &Model, level: i64, sep: &str) -> Result<Vec<ViewPrim>, SheetError> {
    let mut out = vec![];
    for (id, _) in m.toposolids().map_err(me)? {
        // a surface that does not build is drawn nowhere else either
        let Ok(b) = m.topo_built_shared(id) else { continue };
        let mut line = |class: LineClass, pts: &[P], closed: bool| {
            let n = pts.len();
            for i in 0..(if closed { n } else { n.saturating_sub(1) }) {
                out.push(ViewPrim::Edge { table: "toposolid", element: id, class, a: pts[i], b: pts[(i + 1) % n] });
            }
        };
        if let Some(r) = b.tin.outer_ring() {
            line(LineClass::Projection, &r.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), true);
        }
        for r in m.topo_regions(id).map_err(me)? {
            line(LineClass::Projection, &r.ring, true);
        }
        let Some((lo, hi)) = b.tin.bounds() else { continue };
        let rise = hi.z - lo.z;
        let Some(step) = CONTOUR_STEPS.into_iter().find(|s| rise / s <= CONTOURS) else { continue };
        let lines = b.tin.contours(step, 5);
        let mut labels = vec![];
        for c in &lines {
            let pts: Vec<P> = c.pts.iter().map(|p| (p.x, p.y)).collect();
            line(LineClass::Beyond, &pts, c.closed);
            let long: f64 = pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
            if long >= CONTOUR_LABEL {
                // near the start: the middle of a contour is often under the building
                labels.push(label(level, along(&pts, (long * 0.1).max(1.0)), (0.0, 0.0), format!("{:.2}", c.z).replace('.', sep)));
            }
        }
        out.extend(labels);
    }
    Ok(out)
}

/// The point `s` metres along a line.
fn along(pts: &[P], mut s: f64) -> P {
    for w in pts.windows(2) {
        let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        if l >= s && l > 0.0 {
            return (w[0].0 + (w[1].0 - w[0].0) * s / l, w[0].1 + (w[1].1 - w[0].1) * s / l);
        }
        s -= l;
    }
    pts.last().copied().unwrap_or((0.0, 0.0))
}

/// Ceilings of a level: id, height, rings (the outer one first).
pub(super) fn ceilings(m: &Model, level: i64) -> Result<Vec<(i64, f64, Vec<Vec<P>>)>, SheetError> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT c.id, c.height, v.ring, v.x, v.y FROM ceiling c JOIN ceiling_vertex v ON v.ceiling=c.id
             WHERE c.level=?1 ORDER BY c.id, v.ring, v.idx",
        )
        .map_err(sql)?;
    let rows: Vec<(i64, f64, i64, f64, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let mut by: BTreeMap<i64, (f64, BTreeMap<i64, Vec<P>>)> = BTreeMap::new();
    for (id, h, ring, x, y) in rows {
        by.entry(id).or_insert((h, BTreeMap::new())).1.entry(ring).or_default().push((x, y));
    }
    Ok(by.into_iter().map(|(id, (h, r))| (id, h, r.into_values().collect())).collect())
}

/// Room labels of a ceiling plan: the room, its ceiling finish and clear height.
fn ceiling_plan(m: &Model, level: i64, d: &mut PlanView, text: &dyn Fn(&str) -> String) -> Result<(), SheetError> {
    let pack = super::dset_area::project_pack(m, text)?;
    let finish: HashMap<i64, String> = m.room_finishes(&pack).map_err(me)?.into_iter().map(|f| (f.room, f.ceiling)).collect();
    let mut st = m.sql().prepare("SELECT id, px, py, height FROM room WHERE level=?1").map_err(sql)?;
    let rooms: HashMap<i64, (P, f64)> = st
        .query_map([level], |r| Ok((r.get(0)?, ((r.get(1)?, r.get(2)?), r.get(3)?))))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let hung = ceilings(m, level)?;
    let sep = text("dset.area.decimal");
    let about = |room: i64| {
        let (at, own) = rooms.get(&room).copied().unwrap_or(((0.0, 0.0), 0.0));
        let h = hung
            .iter()
            .filter(|c| c.2.first().is_some_and(|r| in_ring(at, r)))
            .map(|c| c.1)
            .fold(own, f64::min);
        let f = finish.get(&room).map(|f| super::dset_area::finish_name(f, text)).unwrap_or_default();
        let h = format!("h = {h:.2}").replace('.', &sep);
        if f.is_empty() { h } else { format!("{f}, {h}") }
    };
    for p in &mut d.prims {
        let tag = match p {
            ViewPrim::RoomTag { room, name, number, finish, .. } => {
                *name = format!("{number} {name}").trim().to_string();
                *number = about(*room);
                *finish = None;
                continue;
            }
            ViewPrim::Tag { tag } => tag,
            _ => continue,
        };
        if let TagHost::Room(room) = tag.spec.host {
            *p = ViewPrim::RoomTag {
                room,
                pos: tag.head,
                name: format!("{} {}", tag.text.mark, tag.text.name).trim().to_string(),
                number: about(room),
                area: tag.text.area.unwrap_or(0.0),
                finish: None,
                cut: None,
            };
        }
    }
    for (id, _, rings) in hung {
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                d.prims.push(ViewPrim::Edge { table: "ceiling", element: id, class: LineClass::Projection, a, b });
            }
        }
    }
    Ok(())
}

/// Every roof of the building from above, the outer walls under it hidden, and the slope of each.
fn roof_plan(m: &Model, level: i64, d: &mut PlanView, text: &dyn Fn(&str) -> String) -> Result<(), SheetError> {
    let inner = inner_walls(m, level)?;
    let mut prims = vec![];
    for p in std::mem::take(&mut d.prims) {
        match p {
            ViewPrim::Grid { .. } => prims.push(p),
            ViewPrim::Dim { chain, .. } if chain > 0 && chain < INNER_CHAIN => prims.push(p),
            ViewPrim::Cut { wall, ring, .. } if !inner.contains(&wall) => {
                for i in 0..ring.len() {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    prims.push(ViewPrim::Edge { table: "wall", element: wall, class: LineClass::Overhead, a, b });
                }
            }
            _ => {}
        }
    }
    prims.extend(roof_lines(m)?);
    let mut st = m
        .sql()
        .prepare(
            "SELECT r.id, avg(v.x), avg(v.y), max(v.slope), min(v.slope), t.name,
             (SELECT area FROM roof_qty q WHERE q.roof=r.id ORDER BY pos LIMIT 1)
             FROM roof r JOIN roof_vertex v ON v.roof=r.id JOIN slab_type t ON t.id=r.stype
             WHERE r.kind='footprint' GROUP BY r.id ORDER BY r.id",
        )
        .map_err(sql)?;
    type Row = (f64, f64, Option<f64>, Option<f64>, String, Option<f64>);
    let rows: Vec<Row> = st
        .query_map([], |r| Ok((r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    for (x, y, hi, lo, name, area) in rows {
        let slope = match (lo, hi) {
            (Some(a), Some(b)) if (a - b).abs() > 0.05 => format!("{a:.0}\u{b0} / {b:.0}\u{b0}"),
            (_, Some(b)) if b > 0.05 => format!("{b:.0}\u{b0}"),
            _ => text("dset.roof.flat"),
        };
        prims.push(ViewPrim::RoomTag {
            room: 0,
            pos: (x, y),
            name,
            number: slope,
            area: area.unwrap_or(0.0),
            finish: None,
            cut: None,
        });
    }
    d.prims = prims;
    Ok(())
}

/// Turns the model's plan (or section) `d` of `view` into the content the sheet shows; `crop` is
/// the part the viewport is cut to, which marks beside a part have to stay in.
pub(super) fn show(
    m: &Model,
    content: &Content,
    view: &ViewRef,
    crop: Option<[f64; 4]>,
    d: &mut PlanView,
    text: &dyn Fn(&str) -> String,
) -> Result<(), SheetError> {
    let (level, cut) = match *view {
        ViewRef::Plan { level, cut } => (level, cut),
        ViewRef::View(_) => {
            if *content == Content::Detail {
                d.prims.retain(|p| matches!(p, ViewPrim::SectionCut { .. } | ViewPrim::Edge { .. }));
                if let Some(c) = crop {
                    let notes = detail_notes(m, &d.prims, c)?;
                    d.prims.extend(notes);
                }
            }
            return Ok(());
        }
    };
    let outer = |p: &ViewPrim| matches!(p, ViewPrim::Dim { chain, .. } if *chain > 0 && *chain < INNER_CHAIN);
    match content {
        Content::Detail => {}
        Content::Floor => d.prims.retain(|p| !matches!(p, ViewPrim::Edge { table: "mep_run", .. })),
        Content::Enlarged => {
            d.prims.retain(|p| {
                !matches!(p, ViewPrim::Dim { chain, .. } if *chain < INNER_CHAIN)
                    && !matches!(p, ViewPrim::Edge { table: "mep_run", .. })
            });
            if let Some(c) = crop {
                marks_inside(d, c);
            }
        }
        Content::Site => {
            let inner = inner_walls(m, level)?;
            d.prims.retain(|p| match p {
                ViewPrim::Cut { wall, .. } => !inner.contains(wall),
                ViewPrim::Edge { table, .. } => !matches!(*table, "mep_run" | "stair"),
                // the overall size of the building
                ViewPrim::Dim { chain, .. } => *chain == 1,
                _ => matches!(
                    p,
                    ViewPrim::SectionCut { .. } | ViewPrim::CurtainLine { .. } | ViewPrim::AreaFill { .. } | ViewPrim::Anno { .. }
                ),
            });
            d.prims.extend(roof_lines(m)?.into_iter().map(|p| match p {
                ViewPrim::Edge { table, element, a, b, .. } => ViewPrim::Edge { table, element, class: LineClass::Overhead, a, b },
                p => p,
            }));
            d.prims.extend(terrain(m, level, &text("dset.area.decimal"))?);
        }
        Content::Roof => roof_plan(m, level, d, text)?,
        Content::Ceiling => {
            d.prims.retain(|p| {
                matches!(p, ViewPrim::Cut { .. } | ViewPrim::CurtainLine { .. } | ViewPrim::Grid { .. } | ViewPrim::RoomTag { .. })
                    || matches!(p, ViewPrim::Tag { tag } if tag.cat == TagCat::Room)
                    || outer(p)
            });
            ceiling_plan(m, level, d, text)?;
        }
        Content::Structure => {
            d.prims.retain(|p| {
                outer(p)
                    || matches!(p, ViewPrim::Cut { .. } | ViewPrim::Grid { .. })
                    || matches!(p, ViewPrim::Edge { table: "stair", .. })
                    || (matches!(p, ViewPrim::SectionCut { .. }) && !is_body(p))
            });
            d.prims.extend(bodies(m, level, cut, &|k| k != "roof" && k != "mass")?);
            d.prims.extend(member_labels(m, level)?);
            d.prims.extend(footing_labels(m, level)?);
        }
        Content::Service(domain) => {
            let (ids, labels) = runs(m, level, domain)?;
            d.prims.retain(|p| match p {
                ViewPrim::Dim { .. } | ViewPrim::Annot { .. } | ViewPrim::Measure { .. } => false,
                ViewPrim::Tag { tag } => tag.cat == TagCat::Room,
                ViewPrim::Edge { table: "mep_run", element, .. } => ids.contains(element),
                _ => true,
            });
            d.prims.extend(labels);
        }
    }
    if matches!(content, Content::Site | Content::Roof | Content::Structure | Content::Ceiling) {
        m.hide_in_drawing(ViewKey::Plan(level), &mut d.prims).map_err(me)?;
    }
    Ok(())
}

/// Service domains with runs on a level, in the order the sheets follow.
pub(super) fn domains(m: &Model, level: i64) -> Result<Vec<String>, SheetError> {
    let mut st = m
        .sql()
        .prepare("SELECT DISTINCT domain FROM mep_run WHERE level=?1 ORDER BY domain")
        .map_err(sql)?;
    let v = st.query_map([level], |r| r.get(0)).map_err(sql)?.collect::<Result<_, _>>().map_err(sql)?;
    Ok(v)
}

/// The level has members of the structure: a structural plan of it says something.
pub(super) fn has_structure(m: &Model, level: i64) -> Result<bool, SheetError> {
    Ok(m.struct_plan(level, ddc_model::DEFAULT_CUT).map_err(me)?.iter().any(|s| s.kind != "roof" && s.kind != "mass"))
}
