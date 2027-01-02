// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What part of the model a sheet of a drawing set shows. A level has one plan in the model; the
//! site, roof, ceiling, structural and building service plans are that plan with elements taken
//! away and added, chosen by the sheet field [`ddc_model::DSET_CONTENT`] each time the sheet is
//! drawn, so every one of them follows the model.

use std::collections::{BTreeMap, HashMap, HashSet};

use ddc_model::{
    LineClass, Model, PlanView, SectionSpec, Side, SheetDef, StructClass, Tag, TagCat, TagHost, TagSpec, TagText, ViewKey, ViewKind, ViewPrim,
    ViewRef, DSET_CONTENT, INNER_CHAIN,
};

use super::dset_draft::{self, Draft};
use super::dset_notes::{Name, Room, Set};
use super::{LengthUnits, SheetError};

type P = (f64, f64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// The floor plan without the runs of the building services, which have their own sheets.
    Floor,
    Site,
    Roof,
    Ceiling,
    Structure,
    /// Footings with their sizes, the walls on them thin.
    Foundation,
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
            Content::Foundation => "foundation".into(),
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
            "foundation" => Content::Foundation,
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
            hand: false,
            elbow: None,
            orient: Default::default(),
            angle: 0.0,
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

/// Marks of the columns and beams of a level beside them, clear of the lines of `prims` and of
/// each other at 1:`scale`.
fn member_labels(m: &Model, level: i64, prims: &[ViewPrim], scale: f64) -> Result<Vec<ViewPrim>, SheetError> {
    let types = member_types(m)?;
    let mm = scale / 1000.0;
    let mut room = Room::of_plan(prims, scale);
    let half = |s: &String| -> P {
        let (w, h) = super::tag_half(TagCat::Comp, std::slice::from_ref(s), super::tag_h(scale));
        ((w + 0.5) * mm, (h + 0.5) * mm)
    };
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
            let r = 0.1;
            let size = half(&s);
            let ways = Room::about([x - r, y - r, x + r, y + r], size, [2.0, 3.5, 5.0, 8.0].map(|g| g * mm));
            // at a corner first: axes run through the middle
            let (sides, corners): (Vec<_>, Vec<_>) = ways.into_iter().partition(|w| (w.0 .0 - x).abs() < 1e-6 || (w.0 .1 - y).abs() < 1e-6);
            if let Some((at, _)) = room.one(size, corners.into_iter().chain(sides)) {
                out.push(label(level, (x, y), (at.0 - x, at.1 - y), s));
            }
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
            let l = (bx - ax).hypot(by - ay).max(1e-9);
            let n = (-(by - ay) / l, (bx - ax) / l);
            let size = half(&s);
            let off = size.0 * n.0.abs() + size.1 * n.1.abs();
            let ways = [0.0, 1.5, 3.0, 5.0].iter().flat_map(|g| {
                [0.5, 0.35, 0.65, 0.2, 0.8].iter().flat_map(move |k| {
                    [1.0, -1.0].map(|sg| {
                        let p = (ax + (bx - ax) * k, ay + (by - ay) * k);
                        let o = sg * (off + g * mm);
                        ((p.0 + n.0 * o, p.1 + n.1 * o), p)
                    })
                })
            });
            if let Some((at, to)) = room.one(size, ways) {
                out.push(label(level, to, (at.0 - to.0, at.1 - to.1), s));
            }
        }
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
const NOTE_STEP: f64 = 7.0;
/// The line a level mark of a detail stands on, paper mm.
const LEVEL_LINE: f64 = 18.0;
/// Scales a detail is drawn at, the larger first.
pub(super) const DETAIL_SCALES: [f64; 2] = [5.0, 10.0];

/// Room between a crop edge and the break line for the wall's dimension chains, paper mm.
const DIM_ROOM: f64 = 24.0;
/// How far inside the crop a break line stands and how far its notch reaches, paper mm.
const BREAK_IN: f64 = 3.0;
const BREAK_NOTCH: f64 = 2.5;
/// How deep under its face the ground is broken off, paper mm.
const GROUND_SHOWN: f64 = 14.0;

/// Half the width a note takes on paper, mm.
pub(super) fn note_half(s: &str) -> f64 {
    (s.chars().count() as f64 + 1.0) * NOTE_CHAR / 2.0
}

/// The tag is a note of a detail: words beside the drawing, not a mark in a frame.
pub(super) fn is_note(tag: &Tag) -> bool {
    tag.cat == TagCat::Comp && tag.spec.leader && tag.spec.host == TagHost::Comp(0)
}

/// What a cut part is called that is no layer of the junction: its kind, else its material.
fn part_name(table: &str, material: &str, text: &dyn Fn(&str) -> String) -> String {
    let key = match table {
        "stair" => "cmd.arch.stair",
        "ramp" => "cmd.arch.ramp",
        "ceiling" => "cmd.arch.ceiling",
        "col" | "column" => "cmd.arch.column",
        "beam" => "cmd.str.beam",
        "brace" => "cmd.str.brace",
        _ => return material_name(material),
    };
    Some(text(key)).filter(|s| s != key).unwrap_or_else(|| material_name(material))
}

/// What the cut parts of a detail are: wall layers beside the wall, floor layers under the
/// floor, the roof and the footing, each with its thickness, mm, where they cover the least, the
/// names of walls and floors in one left-aligned column; a dimension chain over the wall layers, break lines where the cut runs
/// out of the crop and the marks of the `levels` (name, elevation) it shows.
#[allow(clippy::too_many_arguments)]
fn detail_notes(prims: &[ViewPrim], roof: &[dset_draft::Band], thick: &dset_draft::Thick, levels: &[(String, f64)], c: [f64; 4], units: LengthUnits, scale: f64, text: &dyn Fn(&str) -> String) -> Vec<ViewPrim> {
    let k = scale / 1000.0;
    // stacked pieces are told apart by their millimetre; the notes read in the sheet's units
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let size = |v: f64| super::format_length(v, units);
    let half = |s: &str| note_half(s) * k;
    let (step, edge) = (NOTE_STEP * k, 3.0 * k);
    // the cut pieces in the detail with their box
    let mut walls: BTreeMap<i64, ([f64; 4], String, i64)> = BTreeMap::new();
    let mut floors: BTreeMap<i64, ([f64; 4], String)> = BTreeMap::new();
    let mut out = vec![];
    let mut footings = HashSet::new();
    // the footing, and what else the cut meets here: a stair, a column
    let mut pads: Vec<(String, [f64; 4], &'static str)> = vec![];
    let seen = |b: [f64; 4]| [b[0].max(c[0]), b[1].max(c[1]), b[2].min(c[2] - BREAK_IN * k), b[3].min(c[3])];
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
                let e = walls.entry(mm(b[0])).or_insert_with(|| (b, material.clone(), *element));
                if b[3] > e.0[3] {
                    *e = (b, material.clone(), *element);
                }
            }
            "slab" => {
                floors.entry(-mm(b[3])).or_insert_with(|| (b, material.clone()));
            }
            t if t.contains("footing") && footings.insert((*table, *element)) => {
                let what = format!("{} {} x {}", material_name(material), size(b[2] - b[0]), size(b[3] - b[1]));
                pads.push((what, seen(b), t));
            }
            "roof" | "toposolid" => {}
            t if footings.insert((t, *element)) => pads.push((part_name(t, material, text), seen(b), t)),
            _ => {}
        }
    }
    let wall_text = |b: &[f64; 4], m: &str, wall: i64| format!("{} {}", material_name(m), size(thick.of(wall, m, b[2] - b[0])));
    let floor_text = |b: &[f64; 4], m: &str| format!("{} {}", material_name(m), size(b[3] - b[1]));
    // one column for the wall and floor names, its left edge in line
    let widest = walls
        .values()
        .map(|(b, m, e)| wall_text(b, m, *e))
        .chain(floors.values().map(|(b, m)| floor_text(b, m)))
        .map(|s| 2.0 * half(&s))
        .fold(0.0, f64::max);
    let col = c[2] - edge - widest;
    // the lines as they are drawn: parts joined, none inside another
    let whole = ddc_model::cut_join::join(prims).prims;
    let chain = detail_chain(&walls.values().map(|w| w.0).collect::<Vec<_>>(), c, DIM_ROOM * k);
    // the cut ends at a break line under the chain, so no figure stands on a hatch
    let c = match chain.first() {
        Some(ViewPrim::Dim { side: Side::North, .. }) => [c[0], c[1], c[2], c[3] - (DIM_ROOM - BREAK_IN) * k],
        Some(_) => [c[0], c[1] + (DIM_ROOM - BREAK_IN) * k, c[2], c[3]],
        None => c,
    };
    // the first leader leaves the break line alone
    // the ground is free to write on
    let body: Vec<ViewPrim> = whole.iter().filter(|p| !matches!(p, ViewPrim::SectionCut { table: "toposolid", .. })).cloned().collect();
    let mut room = Room::of_detail(&body, [c[0], c[1], c[2], c[3] - (BREAK_IN + 3.0) * k], k);
    // what is seen of the cut at a point is of this material
    let own = |p: P, part: &str, of: &str| {
        whole.iter().any(|q| match q {
            ViewPrim::SectionCut { table, material, rings, holes, .. } => *table == part && material == of && in_ring(p, rings) && !holes.iter().any(|h| in_ring(p, h)),
            _ => false,
        })
    };
    for p in chain {
        if let ViewPrim::Dim { side, chain, a, b, .. } = &p {
            // the lines of both chains with their figures, as the sheet sets them out
            let out = if *side == Side::North { 1.0 } else { -1.0 };
            let y = a.1 + out * (10.0 + 8.0 * *chain as f64) * k;
            room.take([a.0.min(b.0) - 5.0 * k, y - 2.0 * k, a.0.max(b.0) + 5.0 * k, y + 4.0 * k]);
        }
        out.push(p);
    }
    // level marks stand outside the wall, clear of the name column, where the wall goes on above
    let face = walls.values().map(|w| w.0[0]).fold(f64::INFINITY, f64::min);
    if face.is_finite() {
        for (name, z) in levels {
            // a footing in the way moves the mark out beside it
            let beside = pads.iter().filter(|(_, f, t)| t.contains("footing") && f[1] < z + 5.0 * k && f[3] > z - 5.0 * k).map(|(_, f, _)| f[0]).fold(face, f64::min);
            if beside - (LEVEL_LINE + 2.5) * k < c[0] {
                continue;
            }
            let above = walls.values().any(|w| w.0[1] <= *z && w.0[3] > z + 0.3);
            if above && *z > c[1] + 15.0 * k && *z < c[3] - 8.0 * k {
                let a = (beside - 2.0 * k, *z);
                room.take([a.0 - LEVEL_LINE * k, z - 6.0 * k, a.0, z + 5.0 * k]);
                // the name goes where a footing or a line runs under it: the height is enough
                let th = super::tag_h(scale);
                let from = a.0 - LEVEL_LINE * k + (th * 0.8 + 1.0) * k;
                let under = [from, z - (1.6 * th + 1.2) * k, from + super::text_w(name, th) * k, z - 0.3 * k];
                let name = if room.on_line(under) { String::new() } else { name.clone() };
                out.push(ViewPrim::Level { name, elevation: *z, a, b: (a.0 - LEVEL_LINE * k, *z) });
            }
        }
    }
    out.extend(break_lines(prims, c, k));
    let name = |s: &String| Name { half: (half(s), step / 2.0) };
    // walls that end above the free ground have their names under them: there the right-hand
    // wall takes the upper name, so no leader runs through a name or across another
    let mut walls: Vec<([f64; 4], String, i64)> = walls.into_values().collect();
    if walls.iter().all(|w| w.0[1] > c[1] + (c[3] - c[1]) / 4.0) {
        walls.reverse();
    }
    // walls: straight across to the layer where it can be; the lower a floor layer, the further
    // its leader reaches, so no two leaders cross
    let (texts, names): (Vec<String>, Vec<Name>) = walls.iter().map(|(b, m, e)| wall_text(b, m, *e)).map(|s| (s.clone(), name(&s))).unzip();
    let boxes: Vec<[f64; 4]> = walls.iter().map(|w| w.0).collect();
    let stuff: Vec<String> = walls.iter().map(|w| w.1.clone()).collect();
    let ways = room.columns(&names, &[col], |i, at, _| {
        let b = boxes[i];
        let x = (b[0] + b[2]) / 2.0;
        let y = (at[3] - step * (i as f64 + 0.5)).clamp(b[1].max(c[1]).min(b[3]), b[3]);
        // the leader ends inside the layer, not on its corner; where a floor or a sloped roof
        // takes that place, lower or higher
        let d = (2.0 * k).min((b[2] - b[0]) / 3.0);
        let inside = |p: P| [(0.0, 0.0), (-d, 0.0), (d, 0.0), (0.0, -d), (0.0, d)].iter().all(|o| own((p.0 + o.0, p.1 + o.1), "wall", &stuff[i]));
        (0..60).flat_map(|n| [-1.0, 1.0].map(|way| (x, y + way * n as f64 * step / 4.0))).find(|p| inside(*p)).or(Some((x, y)))
    });
    for (s, (head, at)) in texts.into_iter().zip(room.place(&names, ways).unwrap_or_default()) {
        out.push(note(at, head, s));
    }
    let (texts, names): (Vec<String>, Vec<Name>) = floors.values().map(|(b, m)| floor_text(b, m)).map(|s| (s.clone(), name(&s))).unzip();
    let boxes: Vec<[f64; 4]> = floors.values().map(|w| w.0).collect();
    let (under, over) = boxes.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, b| (m.0.min(b[1]), m.1.max(b[3])));
    let n = names.len();
    // where each floor layer comes out of the wall and the footing
    let from: Vec<f64> = floors
        .values()
        .map(|(b, m)| {
            let y = (b[1] + b[3]) / 2.0;
            let mut x = b[0].max(c[0]);
            while x < c[2] && !own((x, y), "slab", m) {
                x += k;
            }
            if x < c[2] { x } else { b[0] }
        })
        .collect();
    let ways = room.columns(&names, &[col], |i, at, _| {
        let r = if at[3] <= under { i } else if at[1] >= over { n - 1 - i } else { return None };
        let b = boxes[i];
        let y = (b[1] + b[3]) / 2.0;
        // the further down it goes, the further out: past the names between
        let fall = 0.3 * (at[3] - step * (i as f64 + 0.5) - y).abs();
        let out = if r == 0 { 4.0 * k } else { fall.max(4.0 * k) + 4.0 * r as f64 * k };
        // never past the end of its layer
        let end = (b[2] - 6.0 * k).max((from[i] + b[2]) / 2.0);
        Some(((col - out).max(from[i] + (2.0 + 4.0 * (n - 1 - r) as f64) * k).min(end), y))
    });
    for (s, (head, at)) in texts.into_iter().zip(room.place(&names, ways).unwrap_or_default()) {
        out.push(note(at, head, s));
    }
    // the roof's layers stand beside the stretch their leaders point to
    let (texts, names): (Vec<String>, Vec<Name>) =
        roof.iter().map(|b| format!("{} {}", material_name(&b.material), size(b.thickness))).map(|s| (s.clone(), name(&s))).unzip();
    let wide = names.iter().map(|n| 2.0 * n.half.0).fold(0.0, f64::max);
    let n = names.len();
    let mut ways = vec![];
    for right in [true, false] {
        ways.extend(room.columns(&names, &room.lefts(wide), |i, at, back| {
            let far = if back { n - 1 - i } else { i };
            let by = (6.0 + 6.0 * far as f64) * k;
            let x = if right { at[2] + by } else { at[0] - by };
            mid_at(&roof[i].ring, x).filter(|_| x > c[0] && x < c[2]).map(|h| (x, h))
        }));
    }
    // straight across to each layer of a sloped roof where that can be: such leaders never meet
    let level: Vec<Vec<Set>> = room
        .lefts(wide)
        .into_iter()
        .flat_map(|x| {
            room.columns(&names, &[x], |i, at, _| {
                let y = at[3] - step * (i as f64 + 0.5);
                let ring = &roof[i].ring;
                let n = ((c[2] - c[0]) / k) as usize;
                let hit = |s: f64| mid_at(ring, s).is_some_and(|h| (h - y).abs() < 1.5 * k);
                (0..n)
                    .map(|j| c[0] + j as f64 * k)
                    .filter(|s| hit(*s) && (*s < at[0] - 3.0 * k || *s > at[2] + 3.0 * k))
                    .min_by(|a, b| (a - at[0]).abs().total_cmp(&(b - at[0]).abs()))
                    .and_then(|s| mid_at(ring, s).map(|h| (s, h)))
            })
        })
        .collect();
    let set = room.place(&names, level).or_else(|| room.place(&names, ways));
    for (s, (head, at)) in texts.into_iter().zip(set.unwrap_or_default()) {
        out.push(note(at, head, s));
    }
    for (s, b, part) in pads {
        // where the part is seen, a little inside it
        let on = |p: P| {
            whole.iter().any(|q| match q {
                ViewPrim::SectionCut { table, rings, holes, .. } => *table == part && in_ring(p, rings) && !holes.iter().any(|h| in_ring(p, h)),
                _ => false,
            })
        };
        let grid = |i: usize, lo: f64, hi: f64| lo + (hi - lo) * (i as f64 + 0.5) / 16.0;
        let air = 1.5 * k;
        let spots: Vec<P> = (0..256)
            .map(|i| (grid(i % 16, b[0], b[2]), grid(i / 16, b[1], b[3])))
            .filter(|p| [(-air, 0.0), (air, 0.0), (0.0, -air), (0.0, air)].iter().all(|d| on((p.0 + d.0, p.1 + d.1))))
            .collect();
        let names = [name(&s)];
        let at = |r: [f64; 4]| {
            let (x, y) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            let far = |p: &P| (p.0 - x).hypot(p.1 - y);
            spots.iter().copied().min_by(|p, q| far(p).total_cmp(&far(q)))
        };
        // in line with the other names; a footing where it stands best
        let lefts = room.lefts(2.0 * names[0].half.0);
        let (first, rest) = if part.contains("footing") { (lefts, vec![]) } else { (vec![col], lefts) };
        let set = [first, rest].iter().find_map(|x| {
            let ways = room.columns(&names, x, |_, r, _| at(r));
            room.place(&names, ways)
        });
        for (head, at) in set.unwrap_or_default() {
            out.push(note(at, head, s.clone()));
        }
    }
    out
}

/// The dimension chains of the wall layers `walls` (boxes, outside first): one figure per layer
/// and the whole wall, over the wall where it runs out at the top of crop `c`, else under it
/// where it runs out at the bottom; nothing when it does neither.
pub(super) fn detail_chain(walls: &[[f64; 4]], c: [f64; 4], room: f64) -> Vec<ViewPrim> {
    let top = walls.iter().any(|b| b[3] >= c[3] - 1e-6);
    let bottom = walls.iter().any(|b| b[1] <= c[1] + 1e-6);
    let (side, y) = match (top, bottom) {
        (true, _) => (Side::North, c[3] - room),
        (false, true) => (Side::South, c[1] + room),
        _ => return vec![],
    };
    let mut cut: Vec<[f64; 4]> = walls.iter().filter(|b| b[1] <= y && b[3] >= y && b[2] - b[0] > 1e-4).copied().collect();
    cut.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let (Some(first), Some(last)) = (cut.first(), cut.last()) else {
        return vec![];
    };
    let dim = |chain: u8, x0: f64, x1: f64| ViewPrim::Dim { side, chain, a: (x0, y), b: (x1, y), value: x1 - x0 };
    let mut out: Vec<ViewPrim> = cut.iter().map(|b| dim(0, b[0], b[2])).collect();
    if cut.len() > 1 {
        out.push(dim(1, first[0], last[2]));
    }
    out
}

/// Break lines where the cut parts run out of crop `c`: one across each run of touching parts
/// at each edge, a straight thin line with a notch in its middle, standing just inside the edge.
pub(super) fn break_lines(prims: &[ViewPrim], c: [f64; 4], k: f64) -> Vec<ViewPrim> {
    let rings: Vec<&Vec<P>> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { table, rings, .. } if *table != "toposolid" => Some(rings),
            _ => None,
        })
        .collect();
    let soil: Vec<&Vec<P>> = prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { table: "toposolid", rings, .. } => Some(rings),
            _ => None,
        })
        .collect();
    let mut out = vec![];
    // (edge coordinate, inward sign, whether the edge is horizontal)
    let edges: [(f64, f64, bool); 4] = [(c[3], -1.0, true), (c[1], 1.0, true), (c[0], 1.0, false), (c[2], -1.0, false)];
    for (at, inward, horizontal) in edges {
        let line = at + inward * BREAK_IN * k;
        // where each outline crosses the break line, also one that ends at the edge itself
        let (lo, hi) = if horizontal { (c[0], c[2]) } else { (c[1], c[3]) };
        let across = |r: &[P]| -> Vec<[f64; 2]> {
            let mut xs: Vec<f64> = vec![];
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let (pa, pb, qa, qb) = if horizontal { (a.1, b.1, a.0, b.0) } else { (a.0, b.0, a.1, b.1) };
                if (pa > line) != (pb > line) {
                    xs.push(qa + (line - pa) / (pb - pa) * (qb - qa));
                }
            }
            xs.sort_by(f64::total_cmp);
            xs.chunks_exact(2).map(|w| [w[0].max(lo), w[1].min(hi)]).filter(|r| r[1] - r[0] > 1e-4).collect()
        };
        let mut runs: Vec<[f64; 2]> = rings.iter().flat_map(|r| across(r)).collect();
        runs.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut merged: Vec<[f64; 2]> = vec![];
        for r in runs {
            match merged.last_mut() {
                Some(m) if r[0] <= m[1] + 1e-3 => m[1] = m[1].max(r[1]),
                _ => merged.push(r),
            }
        }
        // the ground has no end to show: a short line where its open face runs out at a side
        for s in soil.iter().filter(|_| !horizontal).flat_map(|r| across(r)) {
            if s[1] < hi - 1e-6 && !merged.iter().any(|m| m[0] <= s[1] + 1e-3 && m[1] >= s[1] - 1e-3) {
                merged.push([s[0].max(s[1] - GROUND_SHOWN * k), s[1]]);
            }
        }
        let pt = |s: f64, o: f64| if horizontal { (s, line + o) } else { (line + o, s) };
        for [s0, s1] in merged {
            let mid = (s0 + s1) / 2.0;
            let w = BREAK_NOTCH * k * 0.5;
            let pts = [
                pt(s0 - 3.0 * k, 0.0),
                pt(mid - w, 0.0),
                pt(mid - w / 2.0, BREAK_NOTCH * k),
                pt(mid + w / 2.0, -BREAK_NOTCH * k),
                pt(mid + w, 0.0),
                pt(s1 + 3.0 * k, 0.0),
            ];
            for w in pts.windows(2) {
                out.push(ViewPrim::Edge { table: "break", element: 0, class: LineClass::Beyond, a: w[0], b: w[1] });
            }
        }
    }
    out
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

pub(super) fn in_ring(p: P, ring: &[P]) -> bool {
    let mut on = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            on = !on;
        }
    }
    on
}

/// Contour steps of a site plan, finest first, m; the first with at most `CONTOURS` lines is used.
const CONTOUR_STEPS: [f64; 8] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 50.0];
/// The contour intervals of a sheet in feet and inches, m.
const CONTOUR_STEPS_FT: [f64; 8] = [0.1524, 0.3048, 0.6096, 1.524, 3.048, 6.096, 15.24, 30.48];
const CONTOURS: f64 = 12.0;
/// A contour shorter than this has no room for its elevation, m.
const CONTOUR_LABEL: f64 = 4.0;

pub(super) fn has_terrain(m: &Model) -> Result<bool, SheetError> {
    Ok(!m.toposolids().map_err(me)?.is_empty())
}

/// The terrain from above: its edge, its regions and the contours with their elevations.
fn terrain(m: &Model, level: i64, sep: &str, units: LengthUnits) -> Result<Vec<ViewPrim>, SheetError> {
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
        let steps = match units {
            LengthUnits::Imperial => CONTOUR_STEPS_FT,
            LengthUnits::Metric => CONTOUR_STEPS,
        };
        let Some(step) = steps.into_iter().find(|s| rise / s <= CONTOURS) else { continue };
        let lines = b.tin.contours(step, 5);
        let mut labels = vec![];
        for c in &lines {
            let pts: Vec<P> = c.pts.iter().map(|p| (p.x, p.y)).collect();
            line(LineClass::Beyond, &pts, c.closed);
            let long: f64 = pts.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
            if long >= CONTOUR_LABEL {
                // near the start: the middle of a contour is often under the building
                let z = match units {
                    LengthUnits::Imperial => super::format_length(c.z, units),
                    LengthUnits::Metric => format!("{:.2}", c.z).replace('.', sep),
                };
                labels.push(label(level, along(&pts, (long * 0.1).max(1.0)), (0.0, 0.0), z));
            }
        }
        out.extend(labels);
    }
    Ok(out)
}

/// The parts of a segment outside every ring.
fn outside(a: P, b: P, rings: &[Vec<P>]) -> Vec<(P, P)> {
    let d = (b.0 - a.0, b.1 - a.1);
    let at = |t: f64| (a.0 + d.0 * t, a.1 + d.1 * t);
    let mut cuts = vec![0.0, 1.0];
    for r in rings {
        for i in 0..r.len() {
            let (p, q) = (r[i], r[(i + 1) % r.len()]);
            let e = (q.0 - p.0, q.1 - p.1);
            let den = d.0 * e.1 - d.1 * e.0;
            if den.abs() < 1e-12 {
                continue;
            }
            let w = (p.0 - a.0, p.1 - a.1);
            let (t, s) = ((w.0 * e.1 - w.1 * e.0) / den, (w.0 * d.1 - w.1 * d.0) / den);
            if t > 0.0 && t < 1.0 && (0.0..=1.0).contains(&s) {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let open = |w: &&[f64]| w[1] - w[0] > 1e-9 && !rings.iter().any(|r| in_ring(at((w[0] + w[1]) / 2.0), r));
    cuts.windows(2).filter(open).map(|w| (at(w[0]), at(w[1]))).collect()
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

/// The room names of a service plan, without their floors, beside the runs instead of on them.
fn clear_rooms(m: &Model, scale: f64, d: &mut PlanView) -> Result<(), SheetError> {
    let mut free = Room::of_plan(&d.prims, scale);
    let (mm, th) = (scale / 1000.0, super::tag_h(scale));
    let walls = super::declutter::cut_edges(&d.prims, &|p| [p.0 / mm, p.1 / mm]);
    let runs: Vec<(P, P)> = d
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Edge { table: "mep_run", a, b, .. } => Some((*a, *b)),
            _ => None,
        })
        .collect();
    let off_runs = |at: P, half: P| {
        let b = [at.0 - half.0, at.1 - half.1, at.0 + half.0, at.1 + half.1];
        !runs.iter().any(|r| super::dset_notes::hits(*r, b))
    };
    for p in &mut d.prims {
        let ViewPrim::Tag { tag } = p else { continue };
        let TagHost::Room(room) = tag.spec.host else { continue };
        tag.text.finish = None;
        let Some(q) = m.room_quantities(room).map_err(me)? else { continue };
        let th = super::tag_th(tag, th);
        let words = super::tag_lines(tag, "m\u{b2}", ".", false);
        let (w, h) = super::tag_half(TagCat::Room, &words, th);
        let mut half = ((w + 0.5) * mm, (h + 0.5) * mm);
        let all = Room::inside(&q.rings, half, tag.head, 2.0 * mm);
        let mut ways: Vec<_> = all.iter().copied().filter(|s| off_runs(s.0, half)).collect();
        if ways.is_empty() {
            // no room beside the run for two lines: where the sheet sets the name in one
            let (w, h) = super::tag_half(TagCat::Room, &[words.join(" ")], th);
            let flat = ((w + 0.5) * mm, (h + 0.1) * mm);
            let one_line = |c: P| super::declutter::tag_words(tag, "m\u{b2}", ".", false, th, [c.0 / mm, c.1 / mm], &walls).0.len() == 1;
            ways = Room::inside(&q.rings, flat, tag.head, mm).into_iter().filter(|s| off_runs(s.0, flat) && one_line(s.0)).collect();
            if ways.is_empty() {
                ways = all;
            } else {
                half = flat;
            }
        }
        if let Some((at, _)) = free.one(half, ways) {
            tag.head = at;
            tag.spec.offset = (at.0 - tag.anchor.0, at.1 - tag.anchor.1);
            tag.spec.leader = false;
        }
    }
    Ok(())
}

/// Room labels of a ceiling plan: the room, its ceiling finish and clear height.
fn ceiling_plan(m: &Model, level: i64, scale: f64, d: &mut PlanView, text: &dyn Fn(&str) -> String) -> Result<(), SheetError> {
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
    let grids: Vec<i64> = hung.iter().map(|c| c.0).collect();
    for (id, _, rings) in hung {
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                d.prims.push(ViewPrim::Edge { table: "ceiling", element: id, class: LineClass::Projection, a, b });
            }
        }
    }
    // the finish makes a label wider than on the floor plan: it finds its own place in the room
    let mut free = Room::of_plan(&d.prims, scale);
    let (mm, th) = (scale / 1000.0, super::tag_h(scale));
    for p in &mut d.prims {
        let ViewPrim::RoomTag { room, pos, name, number, .. } = p else { continue };
        let w = [name.as_str(), number.as_str()].map(|s| super::text_w(s, th)).into_iter().fold(0.0, f64::max);
        // its three lines reach further under the tag's point than over it
        let half = ((w / 2.0 + 0.8) * mm, (th * 2.1 + 0.3) * mm);
        let up = th * 0.5 * mm;
        let Some(q) = m.room_quantities(*room).map_err(me)? else { continue };
        if let Some((at, _)) = free.one(half, Room::inside(&q.rings, half, (pos.0, pos.1 - up), 2.0 * mm)) {
            *pos = (at.0, at.1 + up);
        }
    }
    // the tile joints come last: a label keeps the place it has without them
    for id in grids {
        for (a, b) in m.ceiling_tiles(id).map_err(me)?.unwrap_or_default().lines {
            d.prims.push(ViewPrim::Edge { table: "ceiling", element: id, class: LineClass::Projection, a, b });
        }
    }
    Ok(())
}

/// Turns the model's plan (or section) `d` of `view` at 1:`scale` into the content the sheet shows;
/// `crop` is the part the viewport is cut to, which marks beside a part have to stay in.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    m: &Model,
    content: &Content,
    view: &ViewRef,
    crop: Option<[f64; 4]>,
    scale: f64,
    d: &mut PlanView,
    text: &dyn Fn(&str) -> String,
    units: LengthUnits,
) -> Result<(), SheetError> {
    let (level, cut) = match *view {
        ViewRef::Plan { level, cut } => (level, cut),
        ViewRef::View(_) => {
            if *content == Content::Detail {
                let levels: Vec<(String, f64)> = d
                    .prims
                    .iter()
                    .filter_map(|p| match p {
                        ViewPrim::Level { name, elevation, .. } => Some((name.clone(), *elevation)),
                        _ => None,
                    })
                    .collect();
                d.prims.retain(|p| matches!(p, ViewPrim::SectionCut { .. } | ViewPrim::Edge { .. }));
                if let Some(c) = crop {
                    let roof = dset_draft::roof_layers(m, &mut d.prims, c)?;
                    let notes = detail_notes(&d.prims, &roof, &dset_draft::Thick::read(m)?, &levels, c, units, scale, text);
                    d.prims.extend(notes);
                }
            }
            return Ok(());
        }
        // a 3D view is shown whole: the set's plan filters do not apply to it
        ViewRef::View3d(_) => return Ok(()),
    };
    let outer = |p: &ViewPrim| matches!(p, ViewPrim::Dim { chain, .. } if *chain > 0 && *chain < INNER_CHAIN);
    let mut dr = Draft::new(level, scale, units);
    match content {
        Content::Detail => {}
        Content::Floor => {
            d.prims.retain(|p| !matches!(p, ViewPrim::Edge { table: "mep_run", .. }));
        }
        Content::Enlarged => {
            d.prims.retain(|p| {
                !matches!(p, ViewPrim::Dim { chain, .. } if *chain < INNER_CHAIN)
                    && !matches!(p, ViewPrim::Edge { table: "mep_run", .. })
            });
            if let Some(c) = crop {
                // a size the edge cuts through says nothing here
                let on = |q: &P| q.0 >= c[0] && q.0 <= c[2] && q.1 >= c[1] && q.1 <= c[3];
                d.prims.retain(|p| !matches!(p, ViewPrim::Dim { a, b, .. } if !(on(a) && on(b))));
                marks_inside(d, c);
                dset_draft::stair_sizes(m, level, c, d, &mut dr, text)?;
            }
        }
        Content::Site => {
            let rings = m.storey_outlines(level).map_err(me)?;
            let inside = |p: P| rings.iter().any(|r| in_ring(p, r));
            d.prims.retain(|p| match p {
                // a building without a closed outline keeps its walls
                ViewPrim::Cut { .. } => rings.is_empty(),
                ViewPrim::Edge { table, a, b, .. } => {
                    !matches!(*table, "mep_run" | "stair" | "wall")
                        && !BODIES.contains(table)
                        && !inside(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0))
                }
                ViewPrim::SectionCut { rings: r, .. } => !is_body(p) && !r.iter().all(|q| inside(*q)),
                _ => matches!(p, ViewPrim::Dim { .. } | ViewPrim::AreaFill { .. } | ViewPrim::Anno { .. }),
            });
            dset_draft::overall_only(d);
            let mut plot = vec![];
            for (id, _) in m.toposolids().map_err(me)? {
                let ring = m.topo_built_shared(id).ok().and_then(|b| b.tin.outer_ring());
                plot.extend(ring.map(|r| r.iter().map(|p| (p.x, p.y)).collect::<Vec<P>>()));
            }
            // the ground goes under the building: its lines stop at the walls
            for p in terrain(m, level, &text("dset.area.decimal"), units)? {
                match p {
                    ViewPrim::Edge { table, element, class, a, b } => {
                        for (a, b) in outside(a, b, &rings) {
                            d.prims.push(ViewPrim::Edge { table, element, class, a, b });
                        }
                    }
                    p => d.prims.push(p),
                }
            }
            let door = dset_draft::building(m, level, &rings, &plot, &mut dr, text)?;
            // the word at the entrance has its side of the building to itself
            let busy = door.map(|n| match (n.0.abs() > n.1.abs(), n.0 > 0.0, n.1 > 0.0) {
                (true, true, _) => Side::East,
                (true, false, _) => Side::West,
                (false, _, true) => Side::North,
                (false, _, false) => Side::South,
            });
            dset_draft::one_side(d, busy);
        }
        Content::Roof => {
            let mut all = vec![];
            for lv in m.level_list().map_err(me)? {
                all.extend(bodies(m, lv.0, 1.0e4, &|k| k == "roof")?);
            }
            m.hide_in_drawing(ViewKey::Plan(level), &mut all).map_err(me)?;
            let shown = all
                .iter()
                .filter_map(|p| match p {
                    ViewPrim::Edge { element, .. } | ViewPrim::SectionCut { element, .. } => Some(*element),
                    _ => None,
                })
                .collect();
            d.prims.retain(|p| matches!(p, ViewPrim::Grid { .. }) || outer(p));
            dset_draft::one_side(d, None);
            dset_draft::roofs(m, level, &shown, &mut dr, text)?;
        }
        Content::Ceiling => {
            d.prims.retain(|p| {
                matches!(p, ViewPrim::Cut { .. } | ViewPrim::CurtainLine { .. } | ViewPrim::Grid { .. } | ViewPrim::RoomTag { .. })
                    || matches!(p, ViewPrim::Tag { tag } if tag.cat == TagCat::Room)
                    || outer(p)
            });
            dset_draft::axes_only(d);
            dset_draft::one_side(d, None);
            ceiling_plan(m, level, scale, d, text)?;
        }
        Content::Structure => {
            d.prims.retain(|p| {
                outer(p)
                    || matches!(p, ViewPrim::Cut { .. } | ViewPrim::Grid { .. })
                    || matches!(p, ViewPrim::Edge { table: "stair", .. })
                    || (matches!(p, ViewPrim::SectionCut { .. }) && !is_body(p))
            });
            dset_draft::one_side(d, None);
            d.prims.extend(bodies(m, level, cut, &is_frame)?);
            let marks = member_labels(m, level, &d.prims, scale)?;
            d.prims.extend(marks);
        }
        Content::Foundation => {
            d.prims.retain(|p| outer(p) || matches!(p, ViewPrim::Grid { .. }));
            dset_draft::one_side(d, None);
            for r in m.wall_shapes(level).map_err(me)? {
                for i in 0..r.len() {
                    let (a, b) = (r[i], r[(i + 1) % r.len()]);
                    d.prims.push(ViewPrim::Edge { table: "wall", element: 0, class: LineClass::Beyond, a, b });
                }
            }
            // under the floor, yet the subject of this plan: drawn as seen
            d.prims.extend(bodies(m, level, cut, &dset_draft::is_foundation)?.into_iter().map(|p| match p {
                ViewPrim::Edge { table, element, a, b, .. } => ViewPrim::Edge { table, element, class: LineClass::Projection, a, b },
                p => p,
            }));
            d.prims.extend(bodies(m, level, cut, &|k| k == "column")?);
            dset_draft::footing_sizes(m, level, &d.prims, &mut dr, text)?;
        }
        Content::Service(domain) => {
            let ids = dset_draft::runs(m, level, domain, &mut dr, text)?;
            d.prims.retain(|p| match p {
                ViewPrim::Dim { .. } | ViewPrim::Annot { .. } | ViewPrim::Measure { .. } => false,
                ViewPrim::Tag { tag } => tag.cat == TagCat::Room,
                ViewPrim::Edge { table: "mep_run", element, .. } => ids.contains(element),
                _ => true,
            });
            clear_rooms(m, scale, d)?;
        }
    }
    d.prims.extend(dr.out);
    if matches!(content, Content::Site | Content::Roof | Content::Structure | Content::Foundation | Content::Ceiling) {
        m.hide_in_drawing(ViewKey::Plan(level), &mut d.prims).map_err(me)?;
    }
    Ok(())
}

/// Columns, beams and floors: what a structural plan shows beside the foundations.
fn is_frame(kind: &str) -> bool {
    kind != "roof" && kind != "mass" && !dset_draft::is_foundation(kind)
}

/// The section lines that cross a stair drawn inside `c`.
pub(super) fn sections_through_stairs(d: &PlanView, c: [f64; 4], defs: &[(i64, SectionSpec)]) -> Vec<(i64, SectionSpec)> {
    let mut by: BTreeMap<i64, [f64; 4]> = BTreeMap::new();
    for p in &d.prims {
        if let ViewPrim::Edge { table: "stair", element, class: LineClass::Projection | LineClass::Overhead | LineClass::Beyond, a, b } = p {
            let e = by.entry(*element).or_insert([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]);
            for q in [a, b] {
                *e = [e[0].min(q.0), e[1].min(q.1), e[2].max(q.0), e[3].max(q.1)];
            }
        }
    }
    let boxes: Vec<[f64; 4]> = by.into_values().filter(|b| b[0] < c[2] && b[2] > c[0] && b[1] < c[3] && b[3] > c[1]).collect();
    let crosses = |s: &SectionSpec| {
        boxes.iter().any(|b| {
            let line = ddc_model::section_steps::path(s);
            line.windows(2).any(|w| super::set::clip_seg([w[0].0, w[0].1], [w[1].0, w[1].1], [b[0], b[1], b[2] - b[0], b[3] - b[1]]).is_some())
        })
    };
    defs.iter().filter(|(_, s)| s.kind == ViewKind::Section && crosses(s)).cloned().collect()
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

/// The level has a frame (columns, beams) and footings: (structural plan, foundation plan).
pub(super) fn has_structure(m: &Model, level: i64) -> Result<(bool, bool), SheetError> {
    let all = m.struct_plan(level, ddc_model::DEFAULT_CUT).map_err(me)?;
    Ok((all.iter().any(|s| is_frame(s.kind)), all.iter().any(|s| dset_draft::is_foundation(s.kind))))
}

/// A material as printed: names typed in lower case begin with a capital like the others.
pub(super) fn material_name(s: &str) -> String {
    let mut c = s.trim().chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod leader_tests {
    use super::*;

    /// A leader ends inside the layer it names, and the walls standing on a floor give the upper
    /// name to the one nearest the names.
    #[test]
    fn a_leader_of_a_detail_ends_inside_its_layer() {
        let cut = |table: &'static str, element: i64, material: &str, b: [f64; 4]| ViewPrim::SectionCut {
            table,
            element,
            material: material.into(),
            rings: vec![(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])],
            holes: vec![],
        };
        let (left, right, floor) = ([0.0, 0.0, 0.1, 0.6], [0.3, 0.0, 0.4, 0.6], [0.05, -0.2, 0.9, 0.0]);
        let prims = [cut("wall", 1, "brick", left), cut("wall", 2, "gypsum", right), cut("slab", 3, "concrete", floor)];
        let c = [-0.3, -0.6, 1.1, 0.6];
        let notes = detail_notes(&prims, &[], &dset_draft::Thick::default(), &[], c, LengthUnits::Metric, 5.0, &|k| k.to_string());
        let mut got: Vec<(P, P)> = notes
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Tag { tag } => Some((tag.anchor, tag.head)),
                _ => None,
            })
            .collect();
        assert_eq!(got.len(), 3, "{got:?}");
        for (a, _) in &got {
            let well_inside = [left, right, floor].iter().any(|b| a.0 > b[0] + 0.005 && a.0 < b[2] - 0.005 && a.1 > b[1] + 0.005 && a.1 < b[3] - 0.005);
            assert!(well_inside, "{got:?}");
        }
        // a layer shorter than 6 mm on the sheet still has its leader on it
        let short = [0.9, -0.2, 0.92, 0.0];
        let prims = [cut("wall", 1, "brick", left), cut("slab", 3, "concrete", short)];
        let notes = detail_notes(&prims, &[], &dset_draft::Thick::default(), &[], c, LengthUnits::Metric, 5.0, &|k| k.to_string());
        let on = |p: &ViewPrim| matches!(p, ViewPrim::Tag { tag } if tag.anchor.0 > short[0] && tag.anchor.0 < short[2] && tag.anchor.1 < 0.0);
        assert!(notes.iter().any(on), "{notes:?}");
        got.retain(|(a, _)| a.1 > 0.0);
        got.sort_by(|p, q| p.0 .0.total_cmp(&q.0 .0));
        assert!(got.len() == 2 && got[1].1 .1 > got[0].1 .1, "{got:?}");
    }
}
