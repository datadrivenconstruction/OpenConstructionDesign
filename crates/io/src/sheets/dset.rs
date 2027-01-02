// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing set planner: from the model to a `DsetPlan` of floor plans per level, two sections
//! (through the stair and across the main span), four elevations, room, door and window
//! schedules split across sheets, and the sheet list on the first sheet. Views and schedule
//! parts are packed on sheets without overlaps and clear of the title block. Same model and
//! options, same plan; the stable sheet keys let a second run update the same sheets.

#[path = "dset_stage.rs"]
mod stage;
pub(super) use stage::raw_plan;
pub use stage::{left_out, not_enlarged, scope_of, set_levels, Stage, DISCIPLINES};

use super::dset_step as step;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use ddc_model::{
    DsetPlan, DsetRef, DsetSchedule, DsetSheet, DsetViewport, GridAxis, LineClass, Model, PlanView,
    SectionSpec, SheetDef, TagHost, ViewKey, ViewKind, ViewPrim, ViewRef, ViewportDef, COMPASS, DEFAULT_CUT,
    DSET_CONTENT, DSET_LEVELS, DSET_SCOPE, DSET_SET, MarkPrefix, Revision,
};

use super::output::stamp_from_project;
use super::dset_content::Content;
use super::dset_count as count;
use super::dset_services as services;
use super::dset_country::{within, Limits};
use super::dset_rooms::{room_note, room_numbers, show_rooms, typical_rooms, Numbers};
use super::dset_tags::settle_tags;
use super::set::{
    area_unit, extent, extent_with_pens, plan_annotations, title_rect, view_drawing, view_title, Ctx, PlanMarks,
    PAD,
};
use super::view_level::{self, Zero};
use super::table::{continued_title, Layout, Table};
use super::{
    compose_styled, data, num, paper_size, Mark, Pen, SheetDrawing, SheetError, SheetSpec,
    Viewport,
};

/// Model schedules a set carries, in sheet order; curtain walls are the glazing that has no
/// window row.
pub const SCHEDULES: [&str; 6] = ["rooms", "doors", "windows", "curtains~all", "areas", "finishes"];
/// Paper and scales a set chooses from, by the units of the project.
pub(super) struct Ladder {
    /// Paper sizes tried when none is given, smallest first (all landscape).
    pub papers: &'static [&'static str],
    /// The paper below them for a sheet with little on it.
    pub small: &'static str,
    /// The scale a sheet's views take instead of the first one when its paper has the room.
    pub fine: f64,
    /// Scales tried when none is given, finest first.
    pub scales: [f64; 4],
    /// The row a view goes up when it fits no paper at its own scale.
    pub steps: [f64; 8],
    /// Scales of a site plan, of an enlarged room and stair and of a junction, finest first.
    pub site: [f64; 5],
    pub room: [f64; 3],
    pub stair: [f64; 2],
    pub detail: [f64; 2],
}

const METRIC: Ladder = Ladder {
    papers: &["A3", "A2", "A1", "A0"],
    small: "A4",
    fine: 50.0,
    scales: [100.0, 200.0, 400.0, 500.0],
    steps: [10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 400.0, 500.0],
    site: [100.0, 200.0, 250.0, 500.0, 1000.0],
    room: [20.0, 25.0, 50.0],
    stair: [50.0, 100.0],
    detail: super::dset_content::DETAIL_SCALES,
};

/// Inch scales: 96 is 1/8" = 1'-0", 48 is 1/4", 240 is 1" = 20'.
const FEET: Ladder = Ladder {
    papers: &["ARCH B", "ARCH C", "ARCH D"],
    small: "ARCH A",
    fine: 48.0,
    scales: [96.0, 192.0, 384.0, 480.0],
    steps: [12.0, 16.0, 24.0, 48.0, 96.0, 192.0, 384.0, 480.0],
    site: [120.0, 240.0, 360.0, 480.0, 960.0],
    room: [24.0, 32.0, 48.0],
    stair: [48.0, 96.0],
    detail: [8.0, 12.0],
};

pub(super) fn ladder(units: super::LengthUnits) -> &'static Ladder {
    match units {
        super::LengthUnits::Metric => &METRIC,
        super::LengthUnits::Imperial => &FEET,
    }
}
/// Rows of all schedules together up to which every paper is tried for them.
const ROWS_TRIED: usize = 1500;
/// What one more sheet weighs against its paper, m².
const SHEET_COST: f64 = 0.06;
/// Space kept inside the frame, between views, and between schedule parts, mm.
const MARGIN: f64 = 5.0;
const GAP: f64 = 12.0;
/// Least clear room to the title block, as to the frame; a view is centred with `GAP` where it can.
const CLEAR: f64 = MARGIN;
const TABLE_GAP: f64 = 8.0;
/// Fewest rows of a part of a split table.
const KEEP: usize = 2;
/// Schedule text height on a sheet, mm (as the sheet draws it).
const TEXT_H: f64 = 2.5;
/// Section lines run this far past the building, m.
const SECTION_OVER: f64 = 1.5;
/// How far a section moves from the middle of its bay to leave the walls running along it, m.
const BAY_REACH: f64 = 1.5;
/// Elevation lines stand this far off the building, m.
const ELEVATION_OFF: f64 = 2.0;

#[derive(Clone, Debug, PartialEq)]
pub struct DsetOptions {
    pub plans: bool,
    pub sections: bool,
    pub elevations: bool,
    pub schedules: bool,
    /// Scale denominator of the plans, and the finest for sections and elevations; None:
    /// 1:100, coarser only when a view fits no paper.
    pub scale: Option<f64>,
    /// Paper name; None: the smallest of A3..A0 every view fits, and in a permit or construction
    /// set for each sheet the one its content needs up to that.
    pub paper: Option<String>,
    /// Title block profile: `gost` (GOST R 21.101 form 3) or `iso`; empty: the one of the
    /// project's country, ISO without a country.
    pub standard: String,
    /// Project fields (`name`, `number`, `author`, ...) the sheets' title blocks take instead of
    /// the project information, for the keys given; the others stay as the project has them.
    pub stamp: BTreeMap<String, String>,
    /// Pen set the sheets draw with (sheet field `pens`); empty: their title block's own.
    pub pens: String,
    /// A pen set saved before the sheets are drawn, replacing one of its name; `pens` names it.
    pub pen_set: Option<super::PenSet>,
    /// Also plans of levels with no building element of their own: only the site, or what
    /// other levels show through.
    pub empty_levels: bool,
    /// How much the set holds.
    pub stage: Stage,
    /// Which of [`DISCIPLINES`] the set has sheets of; empty: what the stage asks for.
    pub disciplines: Vec<String>,
    /// The revision the sheets are issued with.
    pub issue: Option<Revision>,
    /// Axes are added on the walls of a model without any, before the set is laid out.
    pub axes: bool,
}

impl Default for DsetOptions {
    fn default() -> Self {
        Self {
            plans: true,
            sections: true,
            elevations: true,
            schedules: true,
            scale: None,
            paper: None,
            standard: String::new(),
            stamp: BTreeMap::new(),
            pens: String::new(),
            pen_set: None,
            empty_levels: false,
            stage: Stage::Basic,
            disciplines: vec![],
            issue: None,
            axes: true,
        }
    }
}

/// A plan and what the planner chose or noticed.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub plan: DsetPlan,
    /// Scale denominator of the floor plans: the coarsest; a plan that fits finer has its own.
    pub plan_scale: f64,
    /// Scale denominator of sections and elevations: the plans' or coarser, so a tall
    /// building does not push its plans to a coarse scale; the coarsest of them, as above.
    pub view_scale: f64,
    /// Papers of the sheets, smallest first: `A3, A2`.
    pub paper: String,
    pub warnings: Vec<String>,
    /// Sheets of the stage the model has nothing for, in words.
    pub skipped: Vec<String>,
}

/// Paper extent of a view around its viewport centre, mm: left, right, bottom, top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    pub l: f64,
    pub r: f64,
    pub b: f64,
    pub t: f64,
}

impl Foot {
    fn w(&self) -> f64 {
        self.l + self.r
    }
    fn h(&self) -> f64 {
        self.b + self.t
    }
}

/// Drawing room of a sheet: frame inside [x0, y0, x1, y1] and the title block's left and top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub frame: [f64; 4],
    pub stamp: [f64; 2],
}

impl Region {
    pub fn of(standard: &str, paper: &str) -> Result<Region, SheetError> {
        Self::turned(standard, paper, true)
    }
    /// [`Region::of`] for paper turned either way.
    pub fn turned(standard: &str, paper: &str, landscape: bool) -> Result<Region, SheetError> {
        let st = &data()["standards"][standard];
        if st.is_null() {
            return Err(SheetError(format!("unknown standard '{standard}'")));
        }
        let (w, h) = paper_size(paper, landscape)?;
        let fr = &st["frame"];
        let f = [
            num(fr, "left"),
            num(fr, "bottom"),
            w - num(fr, "right"),
            h - num(fr, "top"),
        ];
        let sp = &st["stamp"];
        Ok(Region {
            frame: f,
            stamp: [f[2] - num(sp, "w"), f[1] + num(sp, "h")],
        })
    }
    /// The region with `h` mm above the title block taken by the revision table.
    fn under(mut self, h: f64) -> Region {
        self.stamp[1] += h;
        self
    }
    pub(super) fn left(&self) -> f64 {
        self.frame[0] + MARGIN
    }
    pub(super) fn right(&self) -> f64 {
        self.frame[2] - MARGIN
    }
    pub(super) fn bottom(&self) -> f64 {
        self.frame[1] + MARGIN
    }
    pub(super) fn top(&self) -> f64 {
        self.frame[3] - MARGIN
    }
    /// A box [x0, y0, x1, y1] lies in the frame and clear of the title block (by `gap`).
    fn holds(&self, b: [f64; 4], gap: f64) -> bool {
        let e = 1e-6;
        b[0] >= self.left() - e
            && b[2] <= self.right() + e
            && b[1] >= self.bottom() - e
            && b[3] <= self.top() + e
            && !(b[2] > self.stamp[0] - gap + e && b[1] < self.stamp[1] + gap - e)
    }
    /// A single view of this size can stand on the sheet somewhere.
    fn fits(&self, f: &Foot) -> bool {
        let (w, h) = (self.right() - self.left(), self.top() - self.bottom());
        let beside = self.stamp[0] - CLEAR - self.left();
        let above = self.top() - self.stamp[1] - CLEAR;
        f.w() <= w && f.h() <= h && (f.w() <= beside || f.h() <= above)
    }
}

/// «doors@0-24» → ("doors", Some(0..24)); any other key is whole.
pub fn page_key(key: &str) -> (&str, Option<Range<usize>>) {
    let Some((base, r)) = key.rsplit_once('@') else {
        return (key, None);
    };
    let Some((a, b)) = r.split_once('-') else {
        return (key, None);
    };
    match (a.parse::<usize>(), b.parse::<usize>()) {
        (Ok(a), Ok(b)) if a <= b => (base, Some(a..b)),
        _ => (key, None),
    }
}

/// The rows of one part; a part after the first gets the «continued» title.
pub fn page_table(t: Table, rows: Option<Range<usize>>, text: &dyn Fn(&str) -> String) -> Table {
    let Some(r) = rows else {
        return t;
    };
    let n = t.rows.len();
    let r = r.start.min(n)..r.end.min(n);
    let title = if r.start > 0 {
        continued_title(&t.title, &text("sheets.paper.continued"))
    } else {
        t.title.clone()
    };
    let swatches = if t.swatches.len() == n {
        t.swatches[r.clone()].to_vec()
    } else {
        t.swatches
    };
    Table {
        title,
        header: t.header,
        rows: t.rows[r].to_vec(),
        swatches,
    }
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

fn grow(bb: &mut [f64; 4], p: [f64; 2]) {
    if p[0].is_finite() && p[1].is_finite() {
        *bb = [
            bb[0].min(p[0]),
            bb[1].min(p[1]),
            bb[2].max(p[0]),
            bb[3].max(p[1]),
        ];
    }
}

/// Paper box of a mark, mm: lines and fills by their points, text by its rotated box.
pub fn mark_box(m: &Mark) -> [f64; 4] {
    let mut bb = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    match m {
        Mark::Line { pts, .. } => pts.iter().for_each(|p| grow(&mut bb, *p)),
        Mark::Arc { .. } => m.stroke_points(0.05).iter().for_each(|p| grow(&mut bb, *p)),
        Mark::Fill { rings, .. } => rings.iter().flatten().for_each(|p| grow(&mut bb, *p)),
        Mark::Text { pos, h, rot, s, .. } => {
            for q in text_corners(*pos, *h, *rot, s) {
                grow(&mut bb, q);
            }
        }
    }
    bb
}

/// Corners of a text box: baseline start `pos`, height `h`, turned `rot` degrees.
pub fn text_corners(pos: [f64; 2], h: f64, rot: f64, s: &str) -> [[f64; 2]; 4] {
    let w = super::text_w(s, h);
    let (sn, cs) = rot.to_radians().sin_cos();
    let at = |x: f64, y: f64| [pos[0] + x * cs - y * sn, pos[1] + x * sn + y * cs];
    [at(0.0, -0.2 * h), at(w, -0.2 * h), at(w, h), at(0.0, h)]
}

/// View `d` alone at 1:`scale` in the middle of an A0 sheet as viewport 0, with its title,
/// the marks of `views` and the plan `marks`; also the viewport rectangle.
#[allow(clippy::too_many_arguments)]
pub(super) fn lone_view(
    d: &PlanView,
    scale: f64,
    standard: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    title: &str,
    views: &[SectionSpec],
    marks: &PlanMarks,
    clip: bool,
    titles: bool,
    part: Option<&PartOf>,
) -> Result<(SheetDrawing, [f64; 4]), SheetError> {
    let mut shown = d.clone();
    super::dset_area::localize_finish(&mut shown, ctx.text);
    let d = &shown;
    let views: Vec<SectionSpec> = views.iter().filter(|s| part.is_none_or(|p| super::output::on_part(s, p.placed.part()))).cloned().collect();
    let bx = d.bbox;
    let w = (bx[2] - bx[0]) * 1000.0 / scale + 2.0 * PAD;
    let h = (bx[3] - bx[1]) * 1000.0 / scale + 2.0 * PAD;
    let (pw, ph) = paper_size("A0", true)?;
    let c = [pw / 2.0, ph / 2.0];
    let rect = [c[0] - w / 2.0, c[1] - h / 2.0, w, h];
    let spec = SheetSpec {
        paper: "A0".into(),
        landscape: true,
        standard: standard.into(),
        pens,
        fields: BTreeMap::new(),
        viewports: vec![Viewport {
            view: d,
            scale,
            rect: Some(rect),
            title: String::new(),
        }],
        units: ctx.units,
        area_unit: Some(area_unit(ctx)),
        logo: None,
        words: Some(ctx.text),
    };
    let mut dr = compose_styled(&spec, &[])?;
    let edge = part.map(|p| super::output::part_rect(&dr, 0, &p.placed, rect));
    super::output::plan_view_marks(&mut dr, 0, standard, pens, scale, &views, edge)?;
    go_on()?;
    match part {
        Some(p) => {
            let areas = d.prims.iter().any(|q| matches!(q, ViewPrim::AreaFill { .. }));
            p.placed.clip(&mut dr, 0, rect, p.more, areas);
            p.placed.match_lines(&mut dr, 0, rect, ctx);
        }
        None if clip => dr.clip(0, rect),
        None => {}
    }
    if !titles {
        return Ok((dr, rect));
    }
    let below = title_rect(&dr.marks, 0, rect);
    let mut pen = Pen {
        out: &mut dr.marks,
        vp: Some(0),
    };
    view_title(&mut pen, below, "00", None, title, scale, ctx.units);
    plan_annotations(&mut pen, below, standard, title, marks, ctx.units);
    if let Some(p) = part {
        p.placed.key(&mut dr, 0, below, &p.whole);
    }
    Ok((dr, rect))
}

/// Paper extent of view `d` at 1:`scale` with its title, measured by drawing it once; `views`
/// are the sections and elevations a plan marks, `marks` the floor levels and the room
/// number note a plan shows beside its title; `crop` the model box the viewport is cut to.
#[allow(clippy::too_many_arguments)]
pub fn footprint(
    d: &PlanView,
    scale: f64,
    standard: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    title: &str,
    views: &[SectionSpec],
    marks: &PlanMarks,
    crop: Option<[f64; 4]>,
) -> Result<Foot, SheetError> {
    foot_of(d, scale, standard, pens, ctx, title, views, marks, crop, None)
}

/// [`footprint`] of a whole view or of one part of it.
#[allow(clippy::too_many_arguments)]
fn foot_of(
    d: &PlanView,
    scale: f64,
    standard: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    title: &str,
    views: &[SectionSpec],
    marks: &PlanMarks,
    crop: Option<[f64; 4]>,
    part: Option<&PartOf>,
) -> Result<Foot, SheetError> {
    let mut d = d.clone();
    d.bbox = match crop {
        // the lone view pads its box, a cropped viewport has no pad
        Some(c) => {
            let p = (PAD * scale / 1000.0).min((c[2] - c[0]) / 2.0).min((c[3] - c[1]) / 2.0).max(0.0);
            [c[0] + p, c[1] + p, c[2] - p, c[3] - p]
        }
        None => extent_with_pens(&d, scale, standard, pens),
    };
    let (dr, rect) = lone_view(&d, scale, standard, pens, ctx, title, views, marks, crop.is_some(), true, part)?;
    let c = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
    let mut bb = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]];
    for (vp, m) in &dr.marks {
        if *vp == Some(0) {
            let b = mark_box(m);
            grow(&mut bb, [b[0], b[1]]);
            grow(&mut bb, [b[2], b[3]]);
        }
    }
    Ok(Foot {
        l: c[0] - bb[0],
        r: bb[2] - c[0],
        b: c[1] - bb[1],
        t: bb[3] - c[1],
    })
}

/// Shelf packing of views on sheets: rows from the top left, a new row when the next view
/// does not fit beside, a new sheet when no row fits; a view never reaches the title block.
/// Each sheet's group is then centred where it can be. Returns per sheet (item, centre).
pub fn pack_views(feet: &[Foot], reg: &Region) -> Vec<Vec<(usize, (f64, f64))>> {
    pack_by(feet, &[], reg, &centre)
}

/// [`pack_views`] with the views of one row level by their `zeros` (see `view_level`).
pub fn pack_level(feet: &[Foot], zeros: &[Zero], reg: &Region) -> Vec<Vec<(usize, (f64, f64))>> {
    pack_by(feet, zeros, reg, &centre)
}

type Boxes = [(usize, [f64; 4])];

fn pack_by(feet: &[Foot], zeros: &[Zero], reg: &Region, centre: &dyn Fn(&Boxes, &Region) -> (f64, f64)) -> Vec<Vec<(usize, (f64, f64))>> {
    let mut pages: Vec<Vec<(usize, [f64; 4])>> = vec![];
    let mut cur: Vec<(usize, [f64; 4])> = vec![];
    let (mut x, mut row_top, mut row_h) = (reg.left(), reg.top(), 0.0f64);
    // where the row begins in `cur`
    let mut from = 0;
    for (i, f) in feet.iter().enumerate() {
        loop {
            let b = [x, row_top - f.h(), x + f.w(), row_top];
            let mut row = cur[from..].to_vec();
            row.push((i, b));
            view_level::level(&mut row, feet, zeros, row_top);
            if row.iter().enumerate().all(|(k, r)| cur.get(from + k) == Some(r) || reg.holds(r.1, CLEAR)) {
                row_h = row.iter().map(|r| row_top - r.1[1]).fold(row_h, f64::max);
                cur.truncate(from);
                cur.extend(row);
                x += f.w() + GAP;
                break;
            }
            if x > reg.left() + 1e-9 {
                row_top -= row_h + GAP;
                x = reg.left();
                row_h = 0.0;
                from = cur.len();
                if row_top - f.h() >= reg.bottom() - 1e-9 {
                    continue;
                }
            }
            if !cur.is_empty() {
                pages.push(std::mem::take(&mut cur));
                from = 0;
                (x, row_top, row_h) = (reg.left(), reg.top(), 0.0);
                continue;
            }
            // larger than any free place: top left, the caller has warned
            cur.push((i, [x, row_top - f.h(), x + f.w(), row_top]));
            x += f.w() + GAP;
            row_h = row_h.max(f.h());
            break;
        }
    }
    if !cur.is_empty() {
        pages.push(cur);
    }
    pages
        .into_iter()
        .map(|p| {
            let p = evened(p, feet, reg);
            let (dx, dy) = centre(&p, reg);
            p.into_iter()
                .map(|(i, b)| {
                    let f = &feet[i];
                    (i, (b[0] + dx + f.l, b[3] + dy - f.t))
                })
                .collect()
        })
        .collect()
}

/// The same views in as many rows with as even a count in each, their left edges in columns;
/// the boxes as they were where the rows are even already or the even ones have no room.
fn evened(p: Vec<(usize, [f64; 4])>, feet: &[Foot], reg: &Region) -> Vec<(usize, [f64; 4])> {
    let mut rows: Vec<usize> = vec![];
    for (k, (_, b)) in p.iter().enumerate() {
        match rows.last_mut().filter(|_| k > 0 && b[3] >= p[k - 1].1[3] - 1e-9) {
            Some(n) => *n += 1,
            None => rows.push(1),
        }
    }
    let per = p.len().div_ceil(rows.len().max(1));
    if rows.len() < 2 || rows.iter().max() == Some(&per) {
        return p;
    }
    let mut wide = vec![0.0f64; per];
    for (k, (i, _)) in p.iter().enumerate() {
        wide[k % per] = wide[k % per].max(feet[*i].w());
    }
    let mut out = vec![];
    let mut top = reg.top();
    for row in p.chunks(per) {
        let mut x = reg.left();
        for (c, (i, _)) in row.iter().enumerate() {
            out.push((*i, [x, top - feet[*i].h(), x + feet[*i].w(), top]));
            x += wide[c] + GAP;
        }
        top -= row.iter().map(|(i, _)| feet[*i].h()).fold(0.0, f64::max) + GAP;
    }
    let (dx, dy) = centre_near(&out, reg);
    match out.iter().all(|(_, b)| reg.holds([b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy], CLEAR)) {
        true => out,
        false => p,
    }
}

/// Shift that centres a sheet's group: in the free room beside the title block (full height),
/// above it, or on the whole sheet, whichever first keeps every box clear; none if none does.
fn centre(p: &Boxes, reg: &Region) -> (f64, f64) {
    let bb = around(p);
    let mid = |lo: f64, hi: f64, a: f64, b: f64| (lo + hi) / 2.0 - (a + b) / 2.0;
    let full_x = mid(reg.left(), reg.right(), bb[0], bb[2]);
    let full_y = mid(reg.bottom(), reg.top(), bb[1], bb[3]);
    let above_y = mid(reg.stamp[1] + GAP, reg.top(), bb[1], bb[3]);
    let beside_x = mid(reg.left(), reg.stamp[0] - GAP, bb[0], bb[2]);
    let ok = |dx: f64, dy: f64| {
        p.iter()
            .all(|(_, b)| reg.holds([b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy], CLEAR))
    };
    let tries = [
        (beside_x, full_y),
        (full_x, above_y),
        (full_x, full_y),
        (beside_x, 0.0),
        (full_x, 0.0),
        (0.0, full_y),
    ];
    tries
        .into_iter()
        .find(|&(dx, dy)| ok(dx, dy))
        .unwrap_or((0.0, 0.0))
}

/// Shift to the place nearest to the middle of the sheet that keeps every box clear.
fn centre_near(p: &Boxes, reg: &Region) -> (f64, f64) {
    let bb = around(p);
    let full = (
        (reg.left() + reg.right() - bb[0] - bb[2]) / 2.0,
        (reg.bottom() + reg.top() - bb[1] - bb[3]) / 2.0,
    );
    let ok = |d: &(f64, f64)| p.iter().all(|(_, b)| reg.holds([b[0] + d.0, b[1] + d.1, b[2] + d.0, b[3] + d.1], CLEAR));
    let mut tries = vec![full];
    for (_, b) in p {
        // just above the title block, or just beside it
        for gap in [GAP, CLEAR] {
            tries.push((full.0, full.1.max(reg.stamp[1] + gap - b[1])));
            tries.push((full.0.min(reg.stamp[0] - gap - b[2]), full.1));
        }
    }
    let far = |d: &(f64, f64)| (d.0 - full.0).hypot(d.1 - full.1);
    tries.into_iter().filter(ok).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or_else(|| centre(p, reg))
}

fn around(p: &Boxes) -> [f64; 4] {
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for (_, b) in p {
        grow(&mut bb, [b[0], b[1]]);
        grow(&mut bb, [b[2], b[3]]);
    }
    bb
}

/// A paper a sheet may take: its name, drawing room and cost.
#[derive(Clone, Debug)]
pub(super) struct PaperRoom {
    pub name: String,
    pub reg: Region,
    pub cost: f64,
}

/// The papers of a set whose largest is `paper`: that one, and with `each` the size below it for
/// the sheets with less on them. Two sizes at most: a set is folded and bound as one.
fn paper_rooms(standard: &str, paper: &str, rev_h: f64, each: bool, l: &Ladder) -> Result<Vec<PaperRoom>, SheetError> {
    let room = |p: &str| -> Result<PaperRoom, SheetError> {
        let (w, h) = paper_size(p, true)?;
        Ok(PaperRoom { name: p.into(), reg: Region::of(standard, p)?.under(rev_h), cost: w * h / 1e6 + SHEET_COST })
    };
    let last = room(paper)?;
    let mut out = vec![];
    if each {
        for p in std::iter::once(l.small).chain(l.papers.iter().copied()) {
            let r = room(p)?;
            if r.cost < last.cost - 1e-9 {
                out = vec![r];
            }
        }
    }
    out.push(last);
    Ok(out)
}

/// Views on one sheet: index into the papers, and each view with its centre.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Page {
    pub paper: usize,
    pub views: Vec<(usize, (f64, f64))>,
}

/// The views on the sheets that cost least: few large ones or more small ones, each cut down to
/// the smallest paper that still holds it. With one paper the views are packed on it.
pub(super) fn pages(feet: &[Foot], zeros: &[Zero], papers: &[PaperRoom]) -> Vec<Page> {
    let last = papers.len().saturating_sub(1);
    if last == 0 {
        let pack = papers.first().map(|p| pack_level(feet, zeros, &p.reg)).unwrap_or_default();
        return pack.into_iter().map(|views| Page { paper: 0, views }).collect();
    }
    let mut best: Option<(f64, Vec<Page>)> = None;
    for (n, p) in papers.iter().enumerate() {
        if n < last && !feet.iter().all(|f| p.reg.fits(f)) {
            continue;
        }
        let set: Vec<Page> = pack_by(feet, zeros, &p.reg, &centre_near)
            .into_iter()
            .map(|views| {
                let own: Vec<Foot> = views.iter().map(|v| feet[v.0]).collect();
                let level: Vec<Zero> = views.iter().map(|v| zeros.get(v.0).copied().flatten()).collect();
                papers[..n]
                    .iter()
                    .enumerate()
                    .filter(|(_, q)| own.iter().all(|f| q.reg.fits(f)))
                    .find_map(|(k, q)| {
                        let mut on = pack_by(&own, &level, &q.reg, &centre_near);
                        (on.len() == 1).then(|| Page {
                            paper: k,
                            views: on.remove(0).into_iter().map(|(i, c)| (views[i].0, c)).collect(),
                        })
                    })
                    .unwrap_or(Page { paper: n, views: views.clone() })
            })
            .collect();
        let cost: f64 = set.iter().map(|s| papers[s.paper].cost).sum();
        if best.as_ref().is_none_or(|b| cost < b.0 - 1e-9) {
            best = Some((cost, set));
        }
    }
    best.map(|b| b.1).unwrap_or_default()
}

/// One schedule part on a sheet: sheet index in the flow, key, top left, height.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub page: usize,
    pub key: String,
    pub pos: (f64, f64),
    pub h: f64,
}

fn part_h(t: &Table, rows: Range<usize>, max_w: f64, text: &dyn Fn(&str) -> String) -> (f64, f64) {
    let p = page_table(t.clone(), Some(rows), text);
    let l = Layout::new(&p, &p.title, TEXT_H, max_w, 1e6);
    (l.head_h() + l.heights.iter().sum::<f64>(), l.width())
}

/// Schedules flowed down columns, then across, then onto further sheets; a schedule taller
/// than the room left is cut between rows and goes on with the «continued» title.
pub fn flow_tables(
    tables: &[(String, Table)],
    reg: &Region,
    text: &dyn Fn(&str) -> String,
) -> Vec<Part> {
    flow_under(tables, reg, 0.0, text)
}

/// [`flow_tables`] with `head` mm left free at the top of the first sheet.
fn flow_under(tables: &[(String, Table)], reg: &Region, head: f64, text: &dyn Fn(&str) -> String) -> Vec<Part> {
    /// A table of up to this many rows that has room in one column is not cut.
    const WHOLE: usize = 24;
    let max_w = reg.right() - reg.left();
    let top_of = |page: usize| if page == 0 { reg.top() - head } else { reg.top() };
    let bottom_at = |x1: f64| {
        if x1 > reg.stamp[0] - TABLE_GAP {
            reg.stamp[1] + TABLE_GAP
        } else {
            reg.bottom()
        }
    };
    let mut out = vec![];
    // what is left at the foot of the closed columns: page, left edge, top, width
    let mut feet: Vec<(usize, f64, f64, f64)> = vec![];
    let (mut page, mut x, mut y, mut col_w) = (0usize, reg.left(), top_of(0), 0.0f64);
    for (key, t) in tables {
        let full = Layout::new(t, &t.title, TEXT_H, max_w, 1e6);
        let n = t.rows.len();
        let mut start = 0;
        let mut guard = 0;
        loop {
            guard += 1;
            let width = full.width();
            let fresh_col = y >= top_of(page) - 1e-9;
            if x + width > reg.right() + 1e-9 && !(fresh_col && x <= reg.left() + 1e-9) {
                (page, x, y, col_w) = (page + 1, reg.left(), top_of(page + 1), 0.0);
                continue;
            }
            let avail = y - bottom_at(x + width);
            let mut end = start;
            let mut used = full.head_h();
            while end < n && used + full.heights[end] <= avail + 1e-9 {
                used += full.heights[end];
                end += 1;
            }
            // the exact part (its own widths, a continued title) may be taller: back off
            let mut fit = part_h(t, start..end, max_w, text);
            while end > start + 1 && fit.0 > avail + 1e-9 {
                end -= 1;
                fit = part_h(t, start..end, max_w, text);
            }
            // no part of a split table holds a single row: one row is left at the foot or moved over
            if end < n && n - end < KEEP && end - start > KEEP {
                end = n - KEEP;
                fit = part_h(t, start..end, max_w, text);
            }
            let alone = end < n && n - start > 1 && (end - start < KEEP || n - end < KEEP);
            let cut = end < n && start == 0 && n <= WHOLE && !fresh_col && full.head_h() + full.heights.iter().sum::<f64>() <= reg.top() - reg.stamp[1] - TABLE_GAP;
            let fits = fit.0 <= avail + 1e-9 && (end > start || n == 0) && !alone && !cut;
            if !fits && start == 0 {
                let whole = part_h(t, 0..n, max_w, text);
                if let Some(f) = feet.iter_mut().find(|f| whole.1 <= f.3 + 1e-9 && whole.0 <= f.2 - bottom_at(f.1 + whole.1) + 1e-9) {
                    out.push(Part { page: f.0, key: key.clone(), pos: (f.1, f.2), h: whole.0 });
                    f.2 -= whole.0 + TABLE_GAP;
                    break;
                }
            }
            if !fits && guard < 4 * (n + 4) {
                if !fresh_col {
                    feet.push((page, x, y, col_w));
                    x += col_w + TABLE_GAP;
                    (y, col_w) = (top_of(page), 0.0);
                } else {
                    (page, x, y, col_w) = (page + 1, reg.left(), top_of(page + 1), 0.0);
                }
                continue;
            }
            if !fits {
                // not even one row fits an empty sheet: place it anyway, cut by the sheet
                end = (start + 1).min(n);
                fit = part_h(t, start..end, max_w, text);
            }
            let k = if start == 0 && end == n {
                key.clone()
            } else {
                format!("{key}@{start}-{end}")
            };
            out.push(Part {
                page,
                key: k,
                pos: (x, y),
                h: fit.0,
            });
            col_w = col_w.max(fit.1);
            y -= fit.0 + TABLE_GAP;
            start = end;
            if start >= n {
                break;
            }
        }
    }
    out.sort_by_key(|p| p.page);
    out
}

/// Sheet list table as the sheet draws it (number, name, revision, date).
fn sheet_list(rows: &[(String, String)], issued: Option<&Revision>, text: &dyn Fn(&str) -> String) -> Table {
    let tr = |k: &str| text(&format!("sheets.paper.{k}"));
    Table {
        title: tr("sheet_list"),
        header: ["col_sheet", "col_name", "col_rev", "col_date"]
            .map(tr)
            .to_vec(),
        rows: rows
            .iter()
            .map(|(n, s)| {
                let (mark, date) = issued.map(|r| (r.mark.clone(), r.date.clone())).unwrap_or_default();
                vec![n.clone(), s.clone(), mark, date]
            })
            .collect(),
        swatches: vec![],
    }
}

fn unit(p: (f64, f64)) -> (f64, f64) {
    let l = p.0.hypot(p.1).max(1e-12);
    (p.0 / l, p.1 / l)
}

fn dot(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// A section line along `dir` through `at`, across the building box `bb` and past it; looks to
/// the side with more building, clipped there.
pub fn section_through(name: &str, at: (f64, f64), dir: (f64, f64), bb: [f64; 4]) -> SectionSpec {
    let d = unit(dir);
    let n = (-d.1, d.0);
    let m = SECTION_OVER;
    let corners = [
        (bb[0] - m, bb[1] - m),
        (bb[2] + m, bb[1] - m),
        (bb[2] + m, bb[3] + m),
        (bb[0] - m, bb[3] + m),
    ];
    let rel = |c: (f64, f64)| (c.0 - at.0, c.1 - at.1);
    let ts: Vec<f64> = corners.iter().map(|&c| dot(rel(c), d)).collect();
    let ns: Vec<f64> = corners.iter().map(|&c| dot(rel(c), n)).collect();
    let t0 = ts.iter().copied().fold(f64::INFINITY, f64::min);
    let t1 = ts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let left = ns.iter().copied().fold(0.0, f64::max);
    let right = -ns.iter().copied().fold(0.0, f64::min);
    let pa = (at.0 + d.0 * t0, at.1 + d.1 * t0);
    let pb = (at.0 + d.0 * t1, at.1 + d.1 * t1);
    let (a, b, depth) = if left >= right {
        (pa, pb, left)
    } else {
        (pb, pa, right)
    };
    SectionSpec {
        kind: ViewKind::Section,
        name: name.into(),
        a,
        b,
        depth: depth.max(1.0),
        far_clip: true,
        steps: vec![],
    }
}

/// Middle of the widest bay between axes square to `vertical` inside `[lo, hi]`; the middle
/// of `[lo, hi]` without two such axes.
fn bay_middle(grids: &[GridAxis], vertical: bool, lo: f64, hi: f64) -> f64 {
    let mut v: Vec<f64> = grids
        .iter()
        .filter_map(|g| {
            let d = unit((g.b.0 - g.a.0, g.b.1 - g.a.1));
            if vertical && d.0.abs() < 1e-3 {
                Some(g.a.0)
            } else if !vertical && d.1.abs() < 1e-3 {
                Some(g.a.1)
            } else {
                None
            }
        })
        .filter(|t| *t > lo - 1e-6 && *t < hi + 1e-6)
        .collect();
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let best = v.windows(2).max_by(|a, b| {
        (a[1] - a[0])
            .total_cmp(&(b[1] - b[0]))
            .then(b[0].total_cmp(&a[0]))
    });
    match best {
        Some(w) => (w[0] + w[1]) / 2.0,
        None => (lo + hi) / 2.0,
    }
}

/// [`bay_middle`], but where that place lies in the open between two buildings, the middle bay of
/// the larger one: a section there would cut nothing.
fn middle_in(grids: &[GridAxis], vertical: bool, bb: [f64; 4], bodies: &[[f64; 4]]) -> f64 {
    let x = usize::from(!vertical);
    let at = bay_middle(grids, vertical, bb[x], bb[x + 2]);
    let mut spans: Vec<(f64, f64, f64)> = bodies.iter().map(|b| (b[x], b[x + 2], (b[2] - b[0]) * (b[3] - b[1]))).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    // from, to and floor area of each run of bodies that meet
    let mut runs: Vec<(f64, f64, f64)> = vec![];
    for s in spans {
        match runs.last_mut() {
            Some(r) if s.0 <= r.1 + 0.05 => *r = (r.0, r.1.max(s.1), r.2 + s.2),
            _ => runs.push(s),
        }
    }
    if runs.is_empty() || runs.iter().any(|r| at > r.0 && at < r.1) {
        return at;
    }
    let main = runs.iter().fold(runs[0], |m, r| if r.2 > m.2 + 1e-9 { *r } else { m });
    bay_middle(grids, vertical, main.0, main.1)
}

/// Snaps a direction within 2 degrees of an axis onto it.
fn snap(d: (f64, f64)) -> (f64, f64) {
    let d = unit(d);
    let lim = 2f64.to_radians().sin();
    if d.1.abs() < lim {
        (d.0.signum(), 0.0)
    } else if d.0.abs() < lim {
        (0.0, d.1.signum())
    } else {
        d
    }
}

/// Views for a model that has none (an imported one): the two sections through the middle
/// bays and the four compass elevations the drawing set would place. Level plans need no row.
/// Returns how many were added; a model with views or with nothing in plan is left alone.
pub fn add_default_views(m: &mut Model) -> Result<usize, SheetError> {
    if !m.view_defs().map_err(me)?.is_empty() {
        return Ok(0);
    }
    let Some((bb, body)) = view_bounds(m)? else {
        return Ok(0);
    };
    let grids = m.grid_axes(None).map_err(me)?;
    let mut specs = sections(m, bb, &grids)?;
    specs.extend(Stand::of(m, body)?.elevations());
    m.atomic("default_views", |m| {
        for s in &specs {
            m.add_view_def(s)?;
        }
        Ok(())
    })
    .map_err(me)?;
    Ok(specs.len())
}

/// The extents `level_plans` gives (whole plan, model body) without drawing a plan per level:
/// the cuts and edges of a plan lie within the outlines of the scene solids, which
/// `building_bbox` already covers. A model with no solid outline, or no level, takes the plans;
/// so does one with site elements, which only a drawing frames out.
fn view_bounds(m: &Model) -> Result<Option<([f64; 4], [f64; 4])>, SheetError> {
    let site = m.site_elements().map_err(me)?;
    if let Some(all) = m.building_bbox().map_err(me)?.filter(|_| site.is_empty()) {
        if !m.level_list().map_err(me)?.is_empty() {
            return Ok(Some((all, all)));
        }
    }
    let (plans, bb, body) = step::finish(level_plans(m, &site, false))?;
    Ok((!plans.is_empty()).then_some((bb, body)))
}

/// Walls of every level as bands across a line of direction `d`: for each wall running with it,
/// the span its thickness takes along the normal of `d` and its length.
fn wall_bands(m: &Model, d: (f64, f64)) -> Result<Vec<(f64, f64, f64)>, SheetError> {
    let e = |e: rusqlite::Error| SheetError(e.to_string());
    let mut st = m
        .sql()
        .prepare(
            "SELECT w.ax, w.ay, w.bx, w.by, w.offset0, (SELECT SUM(thickness) FROM wall_type_layer l WHERE l.wtype = w.wtype) \
             FROM wall w WHERE w.bulge IS NULL OR w.bulge = 0 ORDER BY w.id",
        )
        .map_err(e)?;
    let rows = st
        .query_map([], |r| {
            let t: f64 = r.get::<_, Option<f64>>(5)?.unwrap_or(0.0);
            Ok(([r.get::<_, f64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?], r.get::<_, Option<f64>>(4)?.unwrap_or(-t / 2.0), t))
        })
        .map_err(e)?;
    let n = (-d.1, d.0);
    let mut out = vec![];
    for r in rows {
        let ([ax, ay, bx, by], off, t) = r.map_err(e)?;
        let len = (bx - ax).hypot(by - ay);
        let u = unit((bx - ax, by - ay));
        if len < 1e-6 || dot(u, n).abs() > 0.02 {
            continue;
        }
        // the layers stand to the left of the wall's own direction
        let left = (-u.1, u.0);
        let s: Vec<f64> = [off, off + t].iter().map(|o| dot((ax + left.0 * o, ay + left.1 * o), n)).collect();
        out.push((s[0].min(s[1]), s[0].max(s[1]), len));
    }
    Ok(out)
}

/// `at` moved across a section line of direction `d`, by `reach` at most, off the walls that run
/// along it: a wall cut lengthwise hides the rooms the section is drawn for.
fn off_walls(at: (f64, f64), d: (f64, f64), reach: f64, bands: &[(f64, f64, f64)]) -> (f64, f64) {
    /// Clear space to a wall face, and the step of the search, m.
    const CLEAR: f64 = 0.1;
    const STEP: f64 = 0.05;
    let n = (-d.1, d.0);
    let s0 = dot(at, n);
    let inside = |s: f64| -> f64 { bands.iter().filter(|b| s > b.0 - CLEAR && s < b.1 + CLEAR).map(|b| b.2).sum() };
    let mut best = (inside(s0), 0.0);
    let steps = (reach / STEP).floor().max(0.0) as i64;
    for k in 1..=steps {
        if best.0 < 1e-9 {
            break;
        }
        for t in [k as f64 * STEP, -(k as f64) * STEP] {
            let l = inside(s0 + t);
            if l < best.0 - 1e-9 {
                best = (l, t);
            }
        }
    }
    (at.0 + n.0 * best.1, at.1 + n.1 * best.1)
}

/// How the building stands: its angle to the sheet, radians within an eighth of a turn, and its
/// box in its own directions. An upright building has angle zero and the box it is given.
struct Stand {
    turn: f64,
    own: [f64; 4],
}

impl Stand {
    /// By the direction most of the wall length runs in; walls that stand upright win over a
    /// wing not clearly longer than they are.
    fn of(m: &Model, bb: [f64; 4]) -> Result<Stand, SheetError> {
        let e = |e: rusqlite::Error| SheetError(e.to_string());
        let mut st = m.sql().prepare("SELECT ax, ay, bx, by FROM wall WHERE bulge IS NULL OR bulge = 0 ORDER BY id").map_err(e)?;
        let walls: Vec<[f64; 4]> =
            st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        let turn = ddc_model::views_axes::building_turn(walls.iter().map(|w| ((w[0], w[1]), (w[2], w[3]))));
        let s = Stand { turn, own: bb };
        if turn == 0.0 {
            return Ok(s);
        }
        let box_of = |p: &dyn Fn((f64, f64)) -> (f64, f64)| {
            walls.iter().flat_map(|w| [(w[0], w[1]), (w[2], w[3])]).map(p).fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
                [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
            })
        };
        // what stands out past the wall lines: half the walls, eaves, balconies
        let ends = box_of(&|p| p);
        let over = [ends[0] - bb[0], ends[1] - bb[1], bb[2] - ends[2], bb[3] - ends[3]].into_iter().fold(0.0, f64::max);
        let b = box_of(&|p| s.inward(p));
        Ok(Stand { own: [b[0] - over, b[1] - over, b[2] + over, b[3] + over], ..s })
    }

    fn outward(&self, p: (f64, f64)) -> (f64, f64) {
        ddc_model::views_axes::turned(p, self.turn)
    }

    fn inward(&self, p: (f64, f64)) -> (f64, f64) {
        ddc_model::views_axes::turned(p, -self.turn)
    }

    fn placed(&self, mut s: SectionSpec) -> SectionSpec {
        (s.a, s.b) = (self.outward(s.a), self.outward(s.b));
        s
    }

    /// The four elevations, square to the sides of the building.
    fn elevations(&self) -> Vec<SectionSpec> {
        ddc_model::compass_elevations_around(self.own, ELEVATION_OFF).into_iter().map(|s| self.placed(s)).collect()
    }
}

/// Section 1-1 along the first flight of the lowest stair, 2-2 across it through the middle of
/// the widest bay; with no stair, 1-1 across the short side and 2-2 along the long one. The
/// lines run along the sides of the building, whichever way it stands.
fn sections(m: &Model, bb: [f64; 4], grids: &[GridAxis]) -> Result<Vec<SectionSpec>, SheetError> {
    let st = Stand::of(m, bb)?;
    let bb = st.own;
    let own: Vec<GridAxis> = grids.iter().map(|g| GridAxis { a: st.inward(g.a), b: st.inward(g.b), ..g.clone() }).collect();
    let mut stair = None;
    for (lv, ..) in m.level_list().map_err(me)? {
        if let Some(id) = m.stairs(lv).map_err(me)?.first() {
            let s = m.stair(*id).map_err(me)?;
            stair = Some((s.origin, snap(st.inward((s.angle.cos(), s.angle.sin()))), s.width));
            break;
        }
    }
    // the bodies in the building's own frame, as the axes are
    let bodies = m.building_boxes(st.turn).map_err(me)?;
    let mid = (middle_in(&own, true, bb, &bodies), middle_in(&own, false, bb, &bodies));
    // `at` in the model, `d` along the building
    let line = |name: &str, at: (f64, f64), d: (f64, f64), reach: f64| -> Result<SectionSpec, SheetError> {
        let out = st.outward(d);
        let at = off_walls(at, out, reach, &wall_bands(m, out)?);
        Ok(st.placed(section_through(name, st.inward(at), d, bb)))
    };
    let along_y = |name: &str| line(name, st.outward(mid), (0.0, 1.0), BAY_REACH);
    let along_x = |name: &str| line(name, st.outward(mid), (1.0, 0.0), BAY_REACH);
    Ok(match stair {
        Some((at, d, width)) => {
            // within the flight, so the section still cuts its steps
            let first = line("1-1", at, d, (width / 2.0 - 0.15).max(0.0))?;
            let second = if d.0.abs() >= d.1.abs() { along_y("2-2")? } else { along_x("2-2")? };
            vec![first, second]
        }
        None if bb[2] - bb[0] >= bb[3] - bb[1] => vec![along_y("1-1")?, along_x("2-2")?],
        None => vec![along_x("1-1")?, along_y("2-2")?],
    })
}

/// The sections of a set with the lines the model already has for them: a line drawn or moved by
/// hand stays, with its depth and steps. One that no longer meets the plan is placed anew.
fn own_lines(m: &Model, mut made: Vec<SectionSpec>, bb: [f64; 4]) -> Result<Vec<SectionSpec>, SheetError> {
    let have = m.view_defs().map_err(me)?;
    let r = [bb[0], bb[1], bb[2] - bb[0], bb[3] - bb[1]];
    for s in &mut made {
        let old = have.iter().find(|(_, d)| d.kind == s.kind && d.name == s.name);
        if let Some((_, d)) = old.filter(|(_, d)| super::set::clip_seg([d.a.0, d.a.1], [d.b.0, d.b.1], r).is_some()) {
            s.clone_from(d);
        }
    }
    Ok(made)
}

/// The elevations of a set with those the model already has for them: one moved by hand stays.
/// A set of an earlier version has no record of its lines; its elevation stays while it still
/// sees the whole building.
fn own_elevations(m: &Model, mut made: Vec<SectionSpec>, bb: [f64; 4]) -> Result<Vec<SectionSpec>, SheetError> {
    let have = m.view_defs().map_err(me)?;
    let sheets = m.sheets().map_err(me)?;
    for s in &mut made {
        let Some((_, old)) = have.iter().find(|(_, d)| d.kind == s.kind && d.name == s.name) else { continue };
        let (key, line) = ddc_model::dset_line(old);
        let record = sheets
            .iter()
            .filter(|(_, d)| !d.fields.contains_key(ddc_model::DSET_COPY))
            .find_map(|(_, d)| d.fields.get(&key));
        if record.map_or_else(|| sees_all(old, s, bb), |r| *r != line) {
            s.clone_from(old);
        }
    }
    Ok(made)
}

/// Whether the whole box `bb` lies before elevation `old` as it does before `fresh`.
fn sees_all(old: &SectionSpec, fresh: &SectionSpec, bb: [f64; 4]) -> bool {
    let corners = [(bb[0], bb[1]), (bb[2], bb[1]), (bb[2], bb[3]), (bb[0], bb[3])];
    let off = |s: &SectionSpec, p: (f64, f64)| {
        let u = unit((s.b.0 - s.a.0, s.b.1 - s.a.1));
        let q = (p.0 - s.a.0, p.1 - s.a.1);
        (dot(q, u), u.0 * q.1 - u.1 * q.0)
    };
    let len = (old.b.0 - old.a.0).hypot(old.b.1 - old.a.1);
    let side = off(fresh, corners[0]).1.signum();
    corners.iter().all(|&p| {
        let (along, away) = off(old, p);
        along >= -1e-6 && along <= len + 1e-6 && away * side > 0.0 && (!old.far_clip || away.abs() <= old.depth)
    })
}

/// Elevation title by its end axes («1-5») when grid axes cross it, else by compass side.
fn elevation_title(s: &SectionSpec, grids: &[GridAxis], text: &dyn Fn(&str) -> String) -> String {
    let u = unit((s.b.0 - s.a.0, s.b.1 - s.a.1));
    let mut on: Vec<(f64, &str)> = grids
        .iter()
        .filter(|g| dot(unit((g.b.0 - g.a.0, g.b.1 - g.a.1)), u).abs() < 0.3)
        .map(|g| (dot((g.a.0 - s.a.0, g.a.1 - s.a.1), u), g.label.as_str()))
        .collect();
    on.sort_by(|a, b| a.0.total_cmp(&b.0));
    match (on.first(), on.last()) {
        (Some(a), Some(b)) if on.len() >= 2 && !a.1.is_empty() => text("dset.title.elevation_axes")
            .replace("{a}", a.1)
            .replace("{b}", b.1),
        _ => {
            let side = s.name.to_lowercase();
            text(&format!("dset.title.elevation_{side}"))
        }
    }
}

/// A view to place: what it shows, its title, the drawing.
/// What a viewport is cut to: the building alone (its drawing holds no site element), or
/// the crop region its view was given, model box.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Crop {
    Building,
    /// The view's own crop region and how far its annotations stand past it, sheet mm.
    View([f64; 4], f64),
    /// A part of the view at a larger scale: the viewport's own crop.
    Own([f64; 4]),
}

/// Site elements a drawing frames out, by (table, id).
type Site = HashSet<(&'static str, i64)>;

fn is_site(p: &ViewPrim, site: &Site) -> bool {
    match p {
        ViewPrim::Edge { table, element, .. } | ViewPrim::SectionCut { table, element, .. } => {
            *table == "toposolid" || site.contains(&(*table, *element))
        }
        _ => false,
    }
}

/// View drawing `d` of the building alone, and whether a site element went; a drawing of
/// nothing but the site stays whole.
fn building_only(d: &PlanView, site: &Site) -> (PlanView, bool) {
    if !d.prims.iter().any(|p| is_site(p, site)) {
        return (d.clone(), false);
    }
    let mut b = d.clone();
    b.prims.retain(|p| !is_site(p, site));
    if !b.prims.iter().any(draws_element) {
        return (d.clone(), false);
    }
    b.bbox = extent(&b);
    (b, true)
}

/// The crop region of a view: of a plan by its level, of a section or elevation by the view of
/// the model it updates (same kind and name); with its annotation crop, mm.
fn view_crop(m: &Model, view: &DsetRef, spec: Option<&SectionSpec>) -> Result<Option<([f64; 4], f64)>, SheetError> {
    let key = match (view, spec) {
        (DsetRef::Plan { level, .. }, _) => ViewKey::Plan(*level),
        (DsetRef::Def(_), Some(s)) => {
            let have = m.view_defs().map_err(me)?;
            match have.iter().find(|(_, d)| d.kind == s.kind && d.name == s.name) {
                Some((id, _)) => ViewKey::Section(*id),
                None => return Ok(None),
            }
        }
        (DsetRef::Def(_), None) | (DsetRef::View3d(_), _) => return Ok(None),
    };
    let Some(c) = m.view_crop(key).map_err(me)? else { return Ok(None) };
    Ok(Some((c, m.annotation_crop(key).map_err(me)?.unwrap_or(0.0))))
}

/// The drawing an item shows and its crop: the view's own crop region if it has one, else the
/// building without the site elements around it.
fn framed(m: &Model, view: &DsetRef, spec: Option<&SectionSpec>, d: &PlanView, site: &Site) -> Result<(PlanView, Option<Crop>), SheetError> {
    if let Some((c, more)) = view_crop(m, view, spec)? {
        return Ok((d.clone(), Some(Crop::View(c, more))));
    }
    let (b, cut) = building_only(d, site);
    Ok((b, cut.then_some(Crop::Building)))
}

/// Views finer than this are framed to the building; 1:200 and coarser are site plans.
const FRAMED_SCALE: f64 = 100.0;

/// The crop that keeps viewport `v` on the building where site elements (paving, trees, terrain)
/// stretch its view. `None`: a site plan scale, a view with a crop of its own, or nothing to cut.
pub fn building_crop(m: &Model, s: &SheetDef, v: &ViewportDef, ctx: &Ctx) -> Result<Option<[f64; 4]>, SheetError> {
    if v.scale > FRAMED_SCALE || v.crop.is_some() || matches!(v.view, ViewRef::View3d(_)) {
        return Ok(None);
    }
    let site = m.site_elements().map_err(me)?;
    if site.is_empty() || super::effective_crop(m, v)?.is_some() {
        return Ok(None);
    }
    let (d, cut) = building_only(&super::view_drawing(m, v)?, &site);
    if !cut {
        return Ok(None);
    }
    let (shows, marks) = super::arrange::marks_on(m, s, v, ctx)?;
    let pens = super::sheet_pens(m, s)?.0;
    marked_box(&d, v.scale, &s.standard, pens.as_ref(), ctx, &v.title, &shows, &marks).map(Some)
}

/// The part of a view an item is, and the view drawn whole, for its key.
pub(super) struct PartOf {
    placed: super::view_part::PlacedPart,
    whole: std::rc::Rc<PlanView>,
    /// How far annotations stand past the view, sheet mm.
    more: f64,
}

struct Item {
    view: DsetRef,
    title: String,
    /// Without the site elements when `crop` is `Building`.
    draw: PlanView,
    crop: Option<Crop>,
    /// One part of a view that does not fit a sheet whole.
    part: Option<PartOf>,
    /// Footprints and crops measured so far, by scale: each one composes the view once.
    seen: std::cell::RefCell<Vec<(f64, Foot, Option<[f64; 4]>)>>,
    /// Sections and elevations a plan marks.
    shows: Vec<SectionSpec>,
    /// Floor levels a plan marks (one, or every level of a typical floor) and its note.
    marks: PlanMarks,
    /// An item drawn again at another scale, or a part of one: the count has it already.
    redrawn: bool,
    /// How to draw it at another scale; None: the drawing is the same at every scale.
    again: Option<stage::Again>,
}

/// A long set ends once a stop is asked for; a loop below that met one may have left its view
/// short, so neither the view nor the plan is handed on then.
pub(super) fn go_on() -> Result<(), SheetError> {
    match ddc_geom::cancel::requested() || ddc_geom::cancel::met() {
        true => Err(SheetError(ddc_geom::cancel::Cancelled.to_string())),
        false => Ok(()),
    }
}

/// The drawing of item `i` alone, without its marks, has room on the sheet at 1:`scale`: it
/// bounds the footprint from below, so a scale it does not fit at is not composed.
fn may_fit(i: &Item, scale: f64, reg: &Region) -> bool {
    let b = match i.crop {
        Some(Crop::View(c, _) | Crop::Own(c)) => c,
        _ => extent(&i.draw),
    };
    let k = 1000.0 / scale;
    (b[2] - b[0]) * k <= reg.right() - reg.left() && (b[3] - b[1]) * k <= reg.top() - reg.bottom()
}

fn foot(i: &Item, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<Foot, SheetError> {
    Ok(measured(i, scale, std, pens, ctx)?.0)
}

/// Footprint and crop of item `i` at 1:`scale`, measured once per scale (one set uses the same
/// pen set and standard throughout).
fn measured(i: &Item, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<(Foot, Option<[f64; 4]>), SheetError> {
    if let Some(&(_, f, c)) = i.seen.borrow().iter().find(|x| x.0 == scale) {
        return Ok((f, c));
    }
    go_on()?;
    step::interrupt()?;
    let crop = crop_box(i, scale, std, pens, ctx)?;
    let mut f = foot_of(&i.draw, scale, std, pens, ctx, &i.title, &i.shows, &i.marks, crop, i.part.as_ref())?;
    // room for what stands past the crop; a part is drawn with it
    if let Some(Crop::View(_, more)) = i.crop {
        f = Foot { l: f.l + more, r: f.r + more, b: f.b + more, t: f.t + more };
    }
    count::measured();
    if !i.redrawn && i.seen.borrow().is_empty() {
        count::step();
    }
    i.seen.borrow_mut().push((scale, f, crop));
    Ok((f, crop))
}

/// Where elevation 0 lies in a section or elevation at 1:`scale`, as it is placed on a sheet.
fn zero(i: &Item, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<Zero, SheetError> {
    if !matches!(i.view, DsetRef::Def(_)) {
        return Ok(None);
    }
    let b = crop_at(i, scale, std, pens, ctx)?.unwrap_or_else(|| extent_with_pens(&i.draw, scale, std, pens));
    Ok(view_level::zero_at((b[1] + b[3]) / 2.0, scale))
}

fn crop_at(i: &Item, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<Option<[f64; 4]>, SheetError> {
    Ok(measured(i, scale, std, pens, ctx)?.1)
}

/// The model box the viewport of item `i` is cut to at 1:`scale`. The building's box takes in
/// every mark of the view but its title and notes under it (axis bubbles, dimension chains,
/// section heads), as a cut viewport drops whatever crosses its edge.
fn crop_box(i: &Item, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<Option<[f64; 4]>, SheetError> {
    match i.crop {
        None => Ok(None),
        Some(Crop::View(c, _) | Crop::Own(c)) => Ok(Some(c)),
        Some(Crop::Building) => whole_box(i, scale, std, pens, ctx).map(Some),
    }
}

/// The model box of view `i` at 1:`scale` with every mark but its title and the notes under it.
fn whole_box(i: &Item, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<[f64; 4], SheetError> {
    marked_box(&i.draw, scale, std, pens, ctx, &i.title, &i.shows, &i.marks)
}

#[allow(clippy::too_many_arguments)]
fn marked_box(draw: &PlanView, scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx, title: &str, shows: &[SectionSpec], marks: &PlanMarks) -> Result<[f64; 4], SheetError> {
    let mut d = draw.clone();
    d.bbox = extent_with_pens(&d, scale, std, pens);
    let (dr, rect) = lone_view(&d, scale, std, pens, ctx, title, shows, marks, false, false, None)?;
    let mut bb = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]];
    for (vp, mk) in &dr.marks {
        if *vp == Some(0) {
            let b = mark_box(mk);
            grow(&mut bb, [b[0], b[1]]);
            grow(&mut bb, [b[2], b[3]]);
        }
    }
    // paper mm about the viewport centre to model metres about the view's centre
    let c = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
    let mc = [(d.bbox[0] + d.bbox[2]) / 2.0, (d.bbox[1] + d.bbox[3]) / 2.0];
    let k = scale / 1000.0;
    // a hair more, so a text on the edge is not dropped by rounding
    let e = 0.5;
    Ok([
        mc[0] + (bb[0] - e - c[0]) * k,
        mc[1] + (bb[1] - e - c[1]) * k,
        mc[0] + (bb[2] + e - c[0]) * k,
        mc[1] + (bb[3] + e - c[1]) * k,
    ])
}

fn feet(items: &[&Item], scale: f64, std: &str, pens: Option<&super::PenSet>, ctx: &Ctx) -> Result<Vec<Foot>, SheetError> {
    items.iter().map(|i| foot(i, scale, std, pens, ctx)).collect()
}

/// A level's plan: id, name, elevation, drawing.
type LevelPlan = (i64, String, f64, PlanView);

/// A sheet of views.
#[derive(Clone, Debug, Default)]
struct ViewSheet {
    key: String,
    name: String,
    viewports: Vec<DsetViewport>,
    /// Ids of the levels of a typical floor.
    typical: Option<String>,
    content: Option<Content>,
    blocks: Vec<DsetSchedule>,
    paper: String,
    /// Catalog key of the number prefix; empty: the set's own.
    prefix: &'static str,
}

/// Scales of the plans and of the other views, and the paper of every sheet.
struct Fit {
    plan_scale: f64,
    view_scale: f64,
    paper: String,
}

/// The drawing set plan for the model; see the module note. `ctx.schedules` gives the model
/// schedules by key, `ctx.text` every word on the sheets.
pub fn plan_drawing_set(m: &Model, opt: &DsetOptions, ctx: &Ctx) -> Result<Planned, SheetError> {
    step::finish(plan_drawing_set_stepped(m, opt, ctx))
}

/// [`plan_drawing_set`] in steps: under [`step::paced`] it stays pending between them.
pub async fn plan_drawing_set_stepped(m: &Model, opt: &DsetOptions, ctx: &Ctx<'_>) -> Result<Planned, SheetError> {
    let titled;
    let opt = if opt.standard.trim().is_empty() {
        titled = DsetOptions { standard: super::draw_std::title_standard(m)?, ..opt.clone() };
        &titled
    } else {
        opt
    };
    let text = ctx.text;
    let mut warnings = vec![];
    super::check_pens_name(m, &opt.pens, opt.pen_set.as_ref())?;
    let pens = layout_pens(m, opt)?;
    let scope = stage::Scope::of(m, opt)?;
    let revisions = stage::set_revisions(m, opt)?;
    let rev_h = stage::revisions_height(&revisions, ctx);
    let grids = m.grid_axes(None).map_err(me)?;
    let site = m.site_elements().map_err(me)?;
    // every level read, its plan measured and tagged; every section, elevation and service plan
    let levels = m.level_list().map_err(me)?.len();
    let mut cuts = 0;
    if scope.architecture() {
        cuts += if opt.sections { 2 } else { 0 } + if opt.elevations { COMPASS.len() } else { 0 };
    }
    let units = match scope.services() {
        true => services::units(m)?,
        false => vec![],
    };
    // the plant room's sections and the isometric, when there is something to show
    let plant = services::plant_sections(&units).filter(|_| opt.sections);
    let iso = match scope.services() && opt.plans {
        true => services::isometric(m, &units, text("dset.title.isometric"))?,
        false => None,
    };
    cuts += plant.as_ref().map_or(0, |p| p.0.len());
    count::start(3 * levels + 2 * cuts + scope.service_plans(m)?);
    let (plans, bb, body) = level_plans(m, &site, opt.empty_levels).await?;
    if plans.is_empty() {
        return Err(SheetError(text("dset.err.empty")));
    }
    // a set without architecture has no sheet for a section or an elevation: it stores none
    let secs = if opt.sections && scope.architecture() {
        own_lines(m, sections(m, bb, &grids)?, bb)?
    } else {
        vec![]
    };
    let elevs = if opt.elevations && scope.architecture() {
        own_elevations(m, Stand::of(m, body)?.elevations(), body)?
    } else {
        vec![]
    };
    let ends: Vec<SectionSpec> = secs.iter().chain(&elevs).cloned().collect();
    let mut plan_items = if opt.plans {
        plan_items(m, &plans, &ends, text, super::North::of(m, &opt.standard, ctx, true)?, &site)?
    } else {
        vec![]
    };
    count::less(2 * levels.saturating_sub(plan_items.len()));
    scope.floors(m, &mut plan_items, text, ctx.units)?;
    let views: Vec<SectionSpec> = secs.iter().chain(&elevs).cloned().collect();
    let (sec_items, elev_items) = view_items(m, &views, &grids, text, &site).await?;
    let plan_refs: Vec<&Item> = plan_items.iter().map(|(i, _)| i).collect();
    let view_refs: Vec<&Item> = sec_items.iter().chain(&elev_items).collect();
    let limits = match opt.scale {
        Some(_) => Limits::default(),
        None => Limits::of(m)?,
    };
    let view_limit = limits.views(!sec_items.is_empty(), !elev_items.is_empty());
    let fit = match limits.any() {
        true => step::retry(|| fit_country(opt, rev_h, pens.as_ref(), ctx, &plan_refs, &view_refs, limits.plan, view_limit)).await?,
        false => None,
    };
    let fit = match fit {
        Some(f) => f,
        None => {
            let (f, said) = step::retry(|| {
                let mut said = warnings.clone();
                Ok((choose_fit(opt, rev_h, pens.as_ref(), ctx, &plan_refs, &view_refs, &mut said)?, said))
            })
            .await?;
            warnings = said;
            warnings.extend(country_warning(&f, &limits, &plan_items, view_limit, text));
            f
        }
    };
    let reg = Region::of(&opt.standard, &fit.paper)?.under(rev_h);
    // each view at the finest scale it fits the paper at alone, never coarser than the set's
    let finest = opt.scale.unwrap_or(ladder(ctx.units).scales[0]);
    let own = |items: &[&Item], cap: f64| own_scales(items, finest, cap, &reg, &opt.standard, pens.as_ref(), ctx);
    let plan_scales = step::retry(|| own(&plan_refs[..], fit.plan_scale)).await?;
    let sec_scales = step::retry(|| own(&sec_items.iter().collect::<Vec<_>>()[..], fit.view_scale)).await?;
    let elev_scales = step::retry(|| own(&elev_items.iter().collect::<Vec<_>>()[..], fit.view_scale)).await?;
    // a basic set keeps one paper; the sheets of a fuller one take the paper they need
    let papers = paper_rooms(&opt.standard, &fit.paper, rev_h, scope.fits_each_sheet() && opt.paper.is_none(), ladder(ctx.units))?;
    let lay = stage::Lay {
        reg: &reg,
        papers: &papers,
        fine: papers.len() > 1 && opt.scale.is_none(),
        free: opt.scale.is_none(),
        m,
        std: &opt.standard,
        pens: pens.as_ref(),
        ctx,
        site: &site,
    };
    let names: Vec<&str> = secs.iter().map(|s| s.name.as_str()).collect();
    let (mut view_sheets, plan_scales, mut cut) = step::retry(|| {
        let mut cut = Cut::default();
        let (mut sheets, scales) = plan_sheets(&plan_items, &plan_scales, &lay, &mut cut)?;
        sheets.extend(packed_sheets(&sec_items, "sections", &names, &sec_scales, &lay, &mut cut)?);
        sheets.extend(packed_sheets(&elev_items, "elevations", &[], &elev_scales, &lay, &mut cut)?);
        Ok((sheets, scales, cut))
    })
    .await?;
    if !cut.notes.is_empty() && !cut.over {
        let too_big = text("dset.warn.too_big");
        warnings.retain(|w| *w != too_big);
    }
    warnings.append(&mut cut.notes);
    let (skipped, all) = step::retry(|| {
        let mut all = view_sheets.clone();
        Ok((scope.add_sheets(m, &lay, &plans, &plan_items, &ends, &sec_items, &mut all)?, all))
    })
    .await?;
    view_sheets = all;
    let mut skipped = skipped;
    let mut views = views;
    let mut service_views = vec![];
    if let Some((made, room)) = plant {
        let made = own_lines(m, made, room)?;
        let (mut items, _) = view_items(m, &made, &[], text, &site).await?;
        for i in &mut items {
            if let DsetRef::Def(k) = &mut i.view {
                *k += views.len();
            }
        }
        let names: Vec<&str> = made.iter().map(|s| s.name.as_str()).collect();
        let scales = step::retry(|| own(&items.iter().collect::<Vec<_>>()[..], fit.view_scale)).await?;
        service_views = step::retry(|| packed_sheets(&items, "service_sections", &names, &scales, &lay, &mut Cut::default())).await?;
        views.extend(made);
    } else if scope.services() && opt.sections && !m.mep_runs(None).map_err(me)?.is_empty() {
        skipped.push(text("dset.skip.plant_sections"));
    }
    if let Some(spec) = &iso {
        let items = [Item {
            view: DsetRef::View3d(0),
            title: spec.name.clone(),
            draw: m.draw_view3d_spec(spec, None).map_err(me)?,
            crop: None,
            part: None,
            seen: Default::default(),
            shows: vec![],
            marks: PlanMarks::default(),
            redrawn: true,
            again: None,
        }];
        let scales = step::retry(|| own(&items.iter().collect::<Vec<_>>()[..], fit.view_scale)).await?;
        service_views.extend(step::retry(|| packed_sheets(&items, "service_iso", &[], &scales, &lay, &mut Cut::default())).await?);
    }
    service_views.iter_mut().for_each(|s| s.prefix = "dset.prefix_services");
    view_sheets.extend(service_views);
    if scope.enlarges() {
        let levels: Vec<i64> = plans.iter().map(|p| p.0).collect();
        let (drawn, rest) = not_enlarged(m, &levels, text)?;
        if rest > 0 {
            warnings.push(text("dset.warn.rooms_max").replace("{n}", &drawn.to_string()).replace("{rest}", &rest.to_string()));
        }
    }
    let mut project = m.project_fields().map_err(me)?;
    project.retain(|k, v| super::dset_blocks::given(k, v, text));
    project.extend(opt.stamp.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())));
    let fields = with_pens(stamp_from_project(&opt.standard, &project), &opt.pens);
    let def = |number: String, name: String, paper: &str| SheetDef {
        number,
        name,
        paper: if paper.is_empty() { fit.paper.clone() } else { paper.to_string() },
        landscape: true,
        standard: opt.standard.clone(),
        fields: fields.clone(),
    };
    let mut tables = scope.tables(m, ctx, schedule_tables(opt, m, ctx)?)?;
    if opt.stage != Stage::Basic && opt.schedules {
        // after the schedules: the tables before keep main's flow, so a schedule that grows wraps beside its neighbour
        tables.extend(legend_tables(m, &def(String::new(), String::new(), ""), ctx)?);
    }
    let series = numbering(m, opt)? == NCS;
    let mut sheets = number_sheets(view_sheets, &tables, &papers, revisions.last(), series, text, &def);
    if let (Some(s), Some(c)) = (scope.stored(), sheets.first_mut()) {
        c.def.fields.insert(DSET_SCOPE.into(), s);
    }
    let mut tags = vec![];
    // the frames of the parts drawn larger elsewhere: a callout's dashed frame is a line too
    let enlarged: Vec<(i64, [f64; 4])> = sheets
        .iter()
        .filter(|s| s.key.starts_with("enlarged:") || s.key.starts_with("details:"))
        .flat_map(|s| s.viewports.iter())
        .filter_map(|v| match (&v.view, v.crop) {
            (DsetRef::Plan { level, .. }, Some(c)) => Some((*level, c)),
            _ => None,
        })
        .collect();
    for ((i, _), &sc) in plan_items.iter().zip(&plan_scales) {
        go_on()?;
        step::pause().await;
        let std = &opt.standard;
        let rooms = room_rings(m, &i.draw)?;
        let frames: Vec<[f64; 4]> = match &i.view {
            DsetRef::Plan { level, .. } => enlarged.iter().filter(|e| e.0 == *level).map(|e| e.1).collect(),
            DsetRef::Def(_) | DsetRef::View3d(_) => vec![],
        };
        tags.extend(step::retry(|| settle_tags(&i.draw, &rooms, sc, std, pens.as_ref(), ctx, &i.title, &i.shows, &i.marks, &frames)).await?);
        count::step();
    }
    let coarsest = |of: &[&str], set: f64| {
        let on = sheets.iter().filter(|s| lay.fine && of.iter().any(|k| s.key.starts_with(k)));
        on.flat_map(|s| s.viewports.iter().map(|v| v.scale)).reduce(f64::max).unwrap_or(set)
    };
    let (plan_scale, view_scale) = (coarsest(&["plan:"], fit.plan_scale), coarsest(&["sections", "elevations"], fit.view_scale));
    let used: Vec<&str> = papers.iter().map(|p| p.name.as_str()).filter(|p| sheets.iter().any(|s| s.def.paper == *p)).collect();
    let paper = used.join(", ");
    go_on()?;
    count::end();
    Ok(Planned {
        plan: DsetPlan {
            set_name: text("dset.set_name"),
            views,
            views3d: iso.into_iter().collect(),
            sheets,
            tags,
            issue: opt.issue.clone(),
        },
        plan_scale,
        view_scale,
        paper,
        warnings,
        skipped,
    })
}

/// Outlines of the closed rooms tagged on plan `d`, by room id.
fn room_rings(m: &Model, d: &PlanView) -> Result<HashMap<i64, Vec<Vec<(f64, f64)>>>, SheetError> {
    let mut out = HashMap::new();
    for p in &d.prims {
        if let ViewPrim::Tag { tag } = p {
            if let TagHost::Room(id) = tag.spec.host {
                if let Some(q) = m.room_quantities(id).map_err(me)? {
                    out.insert(id, q.rings);
                }
            }
        }
    }
    Ok(out)
}

/// The pen set the sheets will draw with, for the layout to measure with: a set given with the
/// options, else one of the project, else a built-in profile; without a name, the graphic
/// standard of the project's country, as the sheets will draw.
fn layout_pens(m: &Model, opt: &DsetOptions) -> Result<Option<super::PenSet>, SheetError> {
    let name = opt.pens.trim();
    if name.is_empty() {
        return Ok(Some(super::DrawStd::of_model(m, &opt.standard)?.pens));
    }
    if let Some(p) = opt.pen_set.as_ref().filter(|p| p.name.trim() == name) {
        return Ok(Some(p.clone()));
    }
    if super::standards().iter().any(|b| b == name) {
        return Ok(Some(super::PenSet::from_profile(name, name)?));
    }
    super::pen_set(m, name)
}

/// Sheet fields naming the set's pen set; an empty name leaves the title block's own weights.
fn with_pens(mut fields: BTreeMap<String, String>, pens: &str) -> BTreeMap<String, String> {
    if !pens.trim().is_empty() {
        fields.insert(ddc_model::PENS_FIELD.into(), pens.trim().to_string());
    }
    fields
}

/// Plans of the levels that draw any model element (walls, forms, components, slabs...), in
/// level order; the extent of the drawings, and of the elements alone, both with every
/// element of the building: the `site` elements are left out of both.
/// Levels a drawing set leaves without a plan unless `empty_levels` is on (no element of the
/// building of their own: nothing, only the site, or what other levels show), in level order.
pub fn levels_without_plan(m: &Model) -> Result<Vec<String>, SheetError> {
    let site = m.site_elements().map_err(me)?;
    let (plans, ..) = step::finish(level_plans(m, &site, false))?;
    Ok(m.level_list()
        .map_err(me)?
        .into_iter()
        .filter(|l| !plans.iter().any(|p| p.0 == l.0))
        .map(|l| l.1)
        .collect())
}

/// A level that shows no element of its own (`shows_building`) is left out, unless `keep_empty`.
async fn level_plans(m: &Model, site: &Site, keep_empty: bool) -> Result<(Vec<LevelPlan>, [f64; 4], [f64; 4]), SheetError> {
    let mut plans = vec![];
    let empty = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let (mut bb, mut body) = (empty, empty);
    for (lv, name, z) in m.level_list().map_err(me)? {
        go_on()?;
        step::pause().await;
        let vp = ViewportDef {
            sheet: 0,
            view: ViewRef::Plan {
                level: lv,
                cut: DEFAULT_CUT,
            },
            scale: 100.0,
            center: (0.0, 0.0),
            crop: None,
            title: String::new(),
        };
        let d = view_drawing(m, &vp)?;
        count::step();
        let own = d.prims.iter().any(|p| shows_building(p, site));
        // walls of the storey below that reach up under a roof make no storey of a roof level
        let roof_only = !m.level_is_storey(lv).map_err(me)? && m.level_has_elements(lv).map_err(me)?;
        let own = own && !roof_only;
        if !own && !(keep_empty && d.prims.iter().any(draws_element)) {
            continue;
        }
        let (b, _) = building_only(&d, site);
        grow(&mut bb, [b.bbox[0], b.bbox[1]]);
        grow(&mut bb, [b.bbox[2], b.bbox[3]]);
        for p in b.prims.iter().filter(|p| !is_site(p, site)) {
            element_points(p, &mut |q| grow(&mut body, [q.0, q.1]));
        }
        plans.push((lv, name, z, d));
    }
    if let Some(all) = m.building_bbox().map_err(me)? {
        for b in [&mut bb, &mut body] {
            grow(b, [all[0], all[1]]);
            grow(b, [all[2], all[3]]);
        }
    }
    if !body[0].is_finite() {
        body = bb;
    }
    Ok((plans, bb, body))
}

/// Points of a model element's outline in plan; door leaves swing out of the body, so not them.
fn element_points(p: &ViewPrim, f: &mut dyn FnMut((f64, f64))) {
    match p {
        ViewPrim::Cut { ring, .. } => ring.iter().for_each(|&q| f(q)),
        ViewPrim::SectionCut { rings, .. } => rings.iter().for_each(|&q| f(q)),
        ViewPrim::Edge { a, b, .. }
        | ViewPrim::WindowLine { a, b, .. }
        | ViewPrim::CurtainLine { a, b, .. } => {
            f(*a);
            f(*b);
        }
        _ => {}
    }
}

/// An element of the building at a plan's own level: not of the site, nor seen beyond the
/// plan's depth on a level below. A level of nothing but a slab or a roof needs no plan.
fn shows_building(p: &ViewPrim, site: &Site) -> bool {
    draws_element(p) && !is_site(p, site) && !matches!(p, ViewPrim::Edge { class: LineClass::Beyond, .. } | ViewPrim::Edge { table: "slab" | "roof", .. })
}

/// `p` draws an element at least partly inside `crop`.
pub(super) fn draws_in(p: &ViewPrim, crop: Option<[f64; 4]>) -> bool {
    let Some(c) = crop else {
        return draws_element(p);
    };
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    element_points(p, &mut |q| grow(&mut b, [q.0, q.1]));
    draws_element(p) && b[0] <= c[2] && b[2] >= c[0] && b[1] <= c[3] && b[3] >= c[1]
}

/// A primitive of a model element, not an axis, level line, dimension or note.
fn draws_element(p: &ViewPrim) -> bool {
    matches!(
        p,
        ViewPrim::Cut { .. }
            | ViewPrim::SectionCut { .. }
            | ViewPrim::Edge { .. }
            | ViewPrim::DoorLeaf { .. }
            | ViewPrim::WindowLine { .. }
            | ViewPrim::CurtainLine { .. }
    )
}

/// Plan items with the levels each stands for: alike neighbours make one typical floor.
/// `ends` are the sections and elevations the plans mark.
fn plan_items(
    m: &Model,
    plans: &[LevelPlan],
    ends: &[SectionSpec],
    text: &dyn Fn(&str) -> String,
    north: Option<super::North>,
    site: &Site,
) -> Result<Vec<(Item, Vec<i64>)>, SheetError> {
    let rooms: Vec<Numbers> = plans.iter().map(|p| room_numbers(&p.3)).collect();
    let mut out = vec![];
    for group in typical_floors(plans, &rooms) {
        let (lv, name, _, d) = &plans[group[0]];
        let mut draw = d.clone();
        let mut note = None;
        let title = match group[..] {
            [_] => text("dset.title.plan").replace("{level}", name),
            [.., last] => {
                let floors: Vec<&Numbers> = group.iter().map(|&k| &rooms[k]).collect();
                if let Some(s) = typical_rooms(&floors) {
                    show_rooms(&mut draw, &s.marks);
                    note = room_note(text, &s, name, &plans[last].1);
                }
                let range = level_range(name, &plans[last].1);
                text("dset.title.plan_typical").replace("{levels}", &range)
            }
            [] => continue,
        };
        let view = DsetRef::Plan {
            level: *lv,
            cut: DEFAULT_CUT,
        };
        let (draw, crop) = framed(m, &view, None, &draw, site)?;
        let item = Item {
            view,
            title,
            draw,
            crop,
            part: None,
            seen: Default::default(),
            shows: ends.to_vec(),
            marks: PlanMarks {
                levels: group.iter().map(|&k| plans[k].2).collect(),
                note,
                north: north.clone(),
            },
            redrawn: false,
            again: None,
        };
        out.push((item, group.iter().map(|&k| plans[k].0).collect()));
    }
    Ok(out)
}

/// Section and elevation items of `views` (indices are `DsetRef::Def`), sections first.
async fn view_items(
    m: &Model,
    views: &[SectionSpec],
    grids: &[GridAxis],
    text: &dyn Fn(&str) -> String,
    site: &Site,
) -> Result<(Vec<Item>, Vec<Item>), SheetError> {
    let (mut secs, mut elevs) = (vec![], vec![]);
    for (k, s) in views.iter().enumerate() {
        go_on()?;
        step::pause().await;
        let section = s.kind == ViewKind::Section;
        let view = DsetRef::Def(k);
        let (draw, crop) = framed(m, &view, Some(s), &m.section_view(s, grids).map_err(me)?, site)?;
        count::step();
        let item = Item {
            view,
            title: if section {
                text("dset.title.section").replace("{name}", &s.name)
            } else {
                elevation_title(s, grids, text)
            },
            draw,
            crop,
            part: None,
            seen: Default::default(),
            shows: vec![],
            marks: PlanMarks::default(),
            redrawn: false,
            again: None,
        };
        if section {
            secs.push(item);
        } else {
            elevs.push(item);
        }
    }
    Ok((secs, elevs))
}

/// Plans lead: the finest scale, then the smallest paper, at which every plan fits a sheet
/// alone; sections and elevations then take the finest scale, not finer than the plans', at
/// which each fits that paper. A view that fits nowhere adds the `too_big` warning once.
fn choose_fit(
    opt: &DsetOptions,
    rev_h: f64,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    plans: &[&Item],
    views: &[&Item],
    warnings: &mut Vec<String>,
) -> Result<Fit, SheetError> {
    let scales: Vec<f64> = match opt.scale {
        Some(s) => vec![s],
        None => ladder(ctx.units).scales.to_vec(),
    };
    let papers: Vec<String> = match &opt.paper {
        Some(p) => vec![p.clone()],
        None => ladder(ctx.units).papers.iter().map(|p| p.to_string()).collect(),
    };
    let lead = if plans.is_empty() { views } else { plans };
    let mut chosen = None;
    'find: for &s in &scales {
        let f = feet(lead, s, &opt.standard, pens, ctx)?;
        for p in &papers {
            let reg = Region::of(&opt.standard, p)?.under(rev_h);
            if f.iter().all(|f| reg.fits(f)) {
                chosen = Some((s, p.clone()));
                break 'find;
            }
        }
    }
    let too_big = (ctx.text)("dset.warn.too_big");
    let (plan_scale, paper) = match chosen {
        Some(c) => c,
        None => {
            warnings.push(too_big.clone());
            let s = *scales.last().unwrap_or(&100.0);
            (s, papers.last().cloned().unwrap_or_default())
        }
    };
    let reg = Region::of(&opt.standard, &paper)?.under(rev_h);
    let coarser = ladder(ctx.units).scales.into_iter().filter(|&s| s > plan_scale);
    let mut view_scale = None;
    // a scale asked for is kept: a view too large for it is drawn in parts
    for s in std::iter::once(plan_scale).chain(coarser.filter(|_| opt.scale.is_none())) {
        if feet(views, s, &opt.standard, pens, ctx)?
            .iter()
            .all(|f| reg.fits(f))
        {
            view_scale = Some(s);
            break;
        }
    }
    // a view that fits the plans' paper at no scale: the next paper that has room for it
    let mut paper = paper;
    if view_scale.is_none() && opt.paper.is_none() {
        let larger: Vec<String> = papers.iter().skip_while(|p| **p != paper).skip(1).cloned().collect();
        'larger: for p in larger {
            let reg = Region::of(&opt.standard, &p)?.under(rev_h);
            let from = ladder(ctx.units).scales.into_iter().filter(|&s| s >= plan_scale - 1e-9);
            for s in from.filter(|_| opt.scale.is_none()).chain(opt.scale) {
                if feet(views, s, &opt.standard, pens, ctx)?.iter().all(|f| reg.fits(f)) {
                    (view_scale, paper) = (Some(s), p);
                    break 'larger;
                }
            }
        }
    }
    let view_scale = view_scale.unwrap_or_else(|| {
        if !warnings.contains(&too_big) {
            warnings.push(too_big);
        }
        match opt.scale {
            Some(s) => s,
            None => ladder(ctx.units).scales.into_iter().fold(plan_scale, f64::max),
        }
    });
    Ok(Fit {
        plan_scale,
        view_scale,
        paper,
    })
}

/// The fit with no scale coarser than the project's country allows: a larger paper instead.
/// None: the views fit no paper so.
#[allow(clippy::too_many_arguments)]
fn fit_country(
    opt: &DsetOptions,
    rev_h: f64,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
    plans: &[&Item],
    views: &[&Item],
    plan_limit: Option<f64>,
    view_limit: Option<f64>,
) -> Result<Option<Fit>, SheetError> {
    let papers: Vec<String> = match &opt.paper {
        Some(p) => vec![p.clone()],
        None => ladder(ctx.units).papers.iter().map(|p| p.to_string()).collect(),
    };
    let lead = if plans.is_empty() { view_limit } else { plan_limit };
    for s in within(ladder(ctx.units).scales.to_vec(), lead) {
        let f = feet(plans, s, &opt.standard, pens, ctx)?;
        let coarser = ladder(ctx.units).scales.into_iter().filter(|&x| x > s);
        let mut tries = vec![];
        for v in within(std::iter::once(s).chain(coarser).collect(), view_limit) {
            tries.push((v, feet(views, v, &opt.standard, pens, ctx)?));
        }
        for p in &papers {
            let reg = Region::of(&opt.standard, p)?.under(rev_h);
            let fits = |f: &[Foot]| f.iter().all(|f| reg.fits(f));
            if !fits(&f) {
                continue;
            }
            if let Some((v, _)) = tries.iter().find(|(_, t)| fits(t)) {
                return Ok(Some(Fit { plan_scale: s, view_scale: *v, paper: p.clone() }));
            }
        }
    }
    Ok(None)
}

/// The scales of `f` that are coarser than the project's country asks, in words.
fn country_warning(
    f: &Fit,
    limits: &Limits,
    plans: &[(Item, Vec<i64>)],
    view_limit: Option<f64>,
    text: &dyn Fn(&str) -> String,
) -> Option<String> {
    let plan = limits.plan.filter(|&x| !plans.is_empty() && f.plan_scale > x);
    let view = view_limit.filter(|&x| f.view_scale > x);
    let limit = plan.into_iter().chain(view).reduce(f64::min)?;
    Some(text("dset.warn.country_scale").replace("{scale}", &format!("1:{limit}")))
}

/// Per item the finest scale from `finest` up, finer than `cap`, at which it fits the paper
/// alone; `cap` (the set's, at which all of them fit) when none does.
fn own_scales(
    items: &[&Item],
    finest: f64,
    cap: f64,
    reg: &Region,
    std: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
) -> Result<Vec<f64>, SheetError> {
    let mut out = vec![];
    for i in items {
        let mut got = cap;
        for s in ladder(ctx.units).scales.into_iter().filter(|&s| s >= finest - 1e-9 && s < cap - 1e-9) {
            if may_fit(i, s, reg) && reg.fits(&foot(i, s, std, pens, ctx)?) {
                got = s;
                break;
            }
        }
        out.push(got);
    }
    Ok(out)
}

/// The viewport of item `i` at 1:`scale`, its centre on the sheet at `center` (as
/// [`pack_views`] gives it); one of the building alone is cut to it, so the site around draws
/// nothing. A view crop region is not repeated: the model applies it.
fn viewport(
    i: &Item,
    center: (f64, f64),
    scale: f64,
    std: &str,
    pens: Option<&super::PenSet>,
    ctx: &Ctx,
) -> Result<DsetViewport, SheetError> {
    let crop = match i.crop {
        Some(Crop::Building | Crop::Own(_)) => crop_at(i, scale, std, pens, ctx)?,
        _ => None,
    };
    Ok(DsetViewport {
        view: i.view,
        scale,
        center,
        crop,
        title: i.title.clone(),
    })
}

/// `items` on sheets, each on its own with `apart`, and the scales they are drawn at. Every view
/// is measured as it is printed, with its dimensions, marks and title; one that fits no paper of
/// the set takes the next coarser scale, and all take 1:50 instead of 1:100 where the paper they
/// need anyway has the room.
fn arrange(items: &[&Item], scales: &[f64], apart: bool, lay: &stage::Lay) -> Result<(Vec<Page>, Vec<f64>), SheetError> {
    let sizes = |scales: &[f64]| -> Result<Vec<Foot>, SheetError> {
        items.iter().zip(scales).map(|(i, &s)| lay.foot(i, s)).collect()
    };
    let at = |f: &[Foot], scales: &[f64]| -> Result<Vec<Page>, SheetError> {
        if !apart {
            let zeros = items.iter().zip(scales).map(|(i, &s)| lay.zero(i, s)).collect::<Result<Vec<_>, _>>()?;
            return Ok(pages(f, &zeros, lay.papers));
        }
        let mut out = vec![];
        for (k, f) in f.iter().enumerate() {
            let one = pages(std::slice::from_ref(f), &[], lay.papers);
            out.extend(one.into_iter().map(|p| Page { views: p.views.into_iter().map(|v| (k, v.1)).collect(), ..p }));
        }
        Ok(out)
    };
    let cost = |p: &[Page]| p.iter().map(|p| lay.papers[p.paper].cost).sum::<f64>();
    let fits = |f: &Foot| lay.papers.iter().any(|p| p.reg.fits(f));
    let (mut scales, mut feet) = (scales.to_vec(), sizes(scales)?);
    for (k, item) in items.iter().enumerate() {
        let own = scales[k];
        for s in ladder(lay.ctx.units).steps.into_iter().filter(|s| lay.free && *s > own + 1e-9) {
            if fits(&feet[k]) {
                break;
            }
            let last = s == ladder(lay.ctx.units).steps[7];
            if !last && !lay.papers.iter().any(|p| may_fit(item, s, &p.reg)) {
                continue;
            }
            let f = lay.foot(item, s)?;
            if fits(&f) || last {
                (scales[k], feet[k]) = (s, f);
            }
        }
    }
    let base = at(&feet, &scales)?;
    // sections and elevations that leave more than half of each sheet empty may take a larger one
    let filled = |p: &Page| {
        let r = &lay.papers[p.paper].reg;
        p.views.iter().map(|v| feet[v.0].w() * feet[v.0].h()).sum::<f64>() / ((r.right() - r.left()) * (r.top() - r.bottom()))
    };
    let sparse = !apart && items.iter().all(|i| matches!(i.view, DsetRef::Def(_))) && base.iter().all(|p| filled(p) < 0.5);
    // a set of one paper takes the finer scale for such a sheet only
    if !(lay.fine || (sparse && lay.free)) || items.is_empty() || scales.iter().any(|s| (s - ladder(lay.ctx.units).scales[0]).abs() > 1e-9) {
        return Ok((base, scales));
    }
    let closer = ladder(lay.ctx.units).fine;
    // a drawing larger than the sheet without any of its marks is not composed to find that out
    let big = base.iter().flat_map(|p| p.views.iter().map(|v| (v.0, &lay.papers[p.paper].reg))).any(|(i, r)| !may_fit(items[i], closer, r) && !(sparse && lay.papers.iter().any(|p| may_fit(items[i], closer, &p.reg))));
    if big {
        return Ok((base, scales));
    }
    let fine = vec![closer; items.len()];
    let feet = sizes(&fine)?;
    // a view larger than every paper is placed all the same, so its size decides first
    if !feet.iter().all(fits) {
        return Ok((base, scales));
    }
    let got = at(&feet, &fine)?;
    Ok(match got.len() <= base.len() && (sparse || cost(&got) <= cost(&base) + 1e-9) {
        true => (got, fine),
        false => (base, scales),
    })
}

/// What became of the views larger than every paper: a note on each one drawn in parts, and
/// whether one is left that runs over its sheet.
#[derive(Default)]
struct Cut {
    notes: Vec<String>,
    over: bool,
}

/// The most sheets one view is spread over.
const MOST_PARTS: usize = 24;

/// The parts of each view that fits no paper at its scale (nor, where the scale is free, at any
/// coarser one), and their scale; None for a view that is drawn whole.
fn in_parts(items: &[&Item], scales: &[f64], lay: &stage::Lay, cut: &mut Cut) -> Result<Vec<Option<(f64, Vec<Item>)>>, SheetError> {
    let fits = |i: &Item, s: f64| -> Result<bool, SheetError> {
        for p in lay.papers {
            if may_fit(i, s, &p.reg) && p.reg.fits(&lay.foot(i, s)?) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut out = vec![];
    for (i, &own) in items.iter().zip(scales) {
        let last = ladder(lay.ctx.units).steps[7].max(own);
        let scale = if lay.free { last } else { own };
        if fits(i, own)? || (scale > own && fits(i, scale)?) {
            out.push(None);
            continue;
        }
        let made = match i.crop {
            Some(Crop::Own(_)) => None,
            _ => parts_of(i, scale, lay)?,
        };
        match &made {
            Some(p) => {
                let s = (lay.ctx.text)("dset.note.parts");
                cut.notes.push(s.replace("{view}", &i.title).replace("{scale}", &format!("1:{scale}")).replace("{n}", &p.len().to_string()));
            }
            None => cut.over = true,
        }
        out.push(made.map(|p| (scale, p)));
    }
    Ok(out)
}

/// View `i` at 1:`scale` in the fewest parts that each have a sheet. They take one place on it, or
/// where that needs more parts one height by rows and one side by columns, so the drawing runs on
/// level from sheet to sheet.
fn parts_of(i: &Item, scale: f64, lay: &stage::Lay) -> Result<Option<Vec<Item>>, SheetError> {
    let drawn = lay.at(i, scale)?;
    let i = drawn.as_deref().unwrap_or(i);
    let all = match i.crop {
        Some(Crop::View(c, _) | Crop::Own(c)) => c,
        _ => whole_box(i, scale, lay.std, lay.pens, lay.ctx)?,
    };
    let mm = scale / 1000.0;
    let whole = std::rc::Rc::new(i.draw.clone());
    let fills = lay.m.opening_fills().map_err(me)?;
    // the least a part was seen to take beside its crop, mm: across and down, where not cut and where cut
    let mut around: [[Option<f64>; 2]; 2] = Default::default();
    for count in 2..=MOST_PARTS {
        for ny in (1..=count).filter(|ny| count % ny == 0) {
            let nx = count / ny;
            for p in lay.papers {
                let r = &p.reg;
                let (w, h) = (r.right() - r.left(), r.top() - r.bottom());
                // above the title block or beside it; a second try knows what the parts take
                let above = (w, r.top() - r.stamp[1] - CLEAR);
                let beside = (r.stamp[0] - CLEAR - r.left(), h);
                let at = [usize::from(nx > 1), usize::from(ny > 1)];
                let known = [0, 1].map(|x| around[x][at[x]].unwrap_or(0.0));
                let mut own = known;
                // the first try has the least room to spare, the later ones what these parts take
                for (k, (w, h)) in [above, above, above, beside, beside, beside].into_iter().enumerate() {
                    if k % 3 == 0 {
                        own = known;
                    }
                    let less = (own[0], own[1]);
                    let room = ((w - less.0) * mm, (h - less.1) * mm);
                    let Some(parts) = ddc_model::view_parts::split(&i.draw, all, nx, ny, room, super::view_part::LAP * mm, mm, &fills) else {
                        continue;
                    };
                    let items: Vec<Item> = parts.iter().enumerate().map(|(k, q)| part_item(i, k, q, &parts, &whole, scale, lay)).collect();
                    let feet = items.iter().map(|x| lay.foot(x, scale)).collect::<Result<Vec<_>, _>>()?;
                    let one = feet.iter().fold(Foot { l: 0.0, r: 0.0, b: 0.0, t: 0.0 }, |a, f| Foot { l: a.l.max(f.l), r: a.r.max(f.r), b: a.b.max(f.b), t: a.t.max(f.t) });
                    // where one place for all does not do, the parts of a row stand level and those of a column flush
                    let most: Vec<Foot> = (0..feet.len())
                        .map(|k| {
                            let row = feet.iter().enumerate().filter(|(j, _)| j / nx == k / nx).map(|f| f.1);
                            let column = feet.iter().enumerate().filter(|(j, _)| j % nx == k % nx).map(|f| f.1);
                            let (b, t) = row.fold((0.0, 0.0), |a: (f64, f64), f| (a.0.max(f.b), a.1.max(f.t)));
                            let (l, r) = column.fold((0.0, 0.0), |a: (f64, f64), f| (a.0.max(f.l), a.1.max(f.r)));
                            Foot { l, r, b, t }
                        })
                        .collect();
                    let taken = if p.reg.fits(&one) { vec![one; feet.len()] } else { most.clone() };
                    if taken.iter().all(|f| p.reg.fits(f)) {
                        for (x, f) in items.iter().zip(&taken) {
                            x.seen.borrow_mut().iter_mut().for_each(|s| s.1 = *f);
                        }
                        return Ok(Some(items));
                    }
                    let beyond = |x: usize| {
                        let over = most.iter().zip(&parts).map(|(f, q)| [f.w(), f.h()][x] - (q.crop[x + 2] - q.crop[x]) / mm);
                        over.fold(0.0, f64::max)
                    };
                    for x in 0..2 {
                        own[x] = beyond(x);
                        let a = &mut around[x][at[x]];
                        *a = Some(a.map_or(own[x], |v| v.min(own[x])));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Part `k` of view `i` as an item of its own.
fn part_item(i: &Item, k: usize, part: &ddc_model::view_parts::Part, parts: &[ddc_model::view_parts::Part], whole: &std::rc::Rc<PlanView>, scale: f64, lay: &stage::Lay) -> Item {
    let title = (lay.ctx.text)("dset.part.title");
    let more = if let Some(Crop::View(_, more)) = i.crop { more } else { 0.0 };
    let mut draw = ddc_model::view_parts::show(&i.draw, &part.past(more * scale / 1000.0));
    draw.bbox = part.crop;
    Item {
        view: i.view,
        title: title.replace("{name}", &i.title).replace("{n}", &(k + 1).to_string()).replace("{total}", &parts.len().to_string()),
        draw,
        crop: Some(Crop::Own(part.crop)),
        part: Some(PartOf { placed: super::view_part::PlacedPart::planned(k, parts), whole: whole.clone(), more }),
        seen: Default::default(),
        shows: i.shows.clone(),
        marks: i.marks.clone(),
        redrawn: true,
        again: None,
    }
}

/// The views as they are placed, a view in parts by its parts: each with the view it comes from
/// and its scale.
fn spread<'a>(items: &[&'a Item], scales: &[f64], made: &'a [Option<(f64, Vec<Item>)>]) -> (Vec<&'a Item>, Vec<usize>, Vec<f64>) {
    let (mut refs, mut of, mut at) = (vec![], vec![], vec![]);
    for (k, i) in items.iter().enumerate() {
        match &made[k] {
            Some((s, parts)) => {
                for p in parts {
                    refs.push(p);
                    of.push(k);
                    at.push(*s);
                }
            }
            None => {
                refs.push(*i);
                of.push(k);
                at.push(scales[k]);
            }
        }
    }
    (refs, of, at)
}

/// The viewports of a page of `items`.
fn on_page(p: &Page, items: &[&Item], scales: &[f64], lay: &stage::Lay) -> Result<Vec<DsetViewport>, SheetError> {
    p.views.iter().map(|&(i, c)| lay.viewport(items[i], c, scales[i])).collect()
}

/// One sheet per plan item, keyed by its first level; a typical floor lists its levels. Also the
/// scales of the plans.
fn plan_sheets(items: &[(Item, Vec<i64>)], scales: &[f64], lay: &stage::Lay, cut: &mut Cut) -> Result<(Vec<ViewSheet>, Vec<f64>), SheetError> {
    let refs: Vec<&Item> = items.iter().map(|i| &i.0).collect();
    let made = in_parts(&refs, scales, lay, cut)?;
    let (refs, of, scales) = spread(&refs, scales, &made);
    let (pages, scales) = arrange(&refs, &scales, true, lay)?;
    let mut out = vec![];
    let mut own = vec![0.0; items.len()];
    for (k, p) in pages.iter().enumerate() {
        let (i, lvs) = (refs[k], &items[of[k]].1);
        let first = k == 0 || of[k - 1] != of[k];
        if first {
            own[of[k]] = scales[k];
        }
        let nth = k - of.partition_point(|&o| o < of[k]);
        let typical = (lvs.len() > 1).then(|| {
            let ids: Vec<String> = lvs.iter().map(|l| l.to_string()).collect();
            ids.join(",")
        });
        out.push(ViewSheet {
            key: if first { format!("plan:{}", lvs[0]) } else { format!("plan:{}:{}", lvs[0], nth + 1) },
            name: i.title.clone(),
            viewports: on_page(p, &refs, &scales, lay)?,
            typical,
            paper: lay.papers[p.paper].name.clone(),
            ..Default::default()
        });
    }
    Ok((out, own))
}

/// Views packed onto as few sheets as they fit, each at its own scale (`scales`, by item
/// index), keyed `<key>:<page>`; section sheets name the sections they hold (`names`, likewise).
fn packed_sheets(items: &[Item], key: &str, names: &[&str], scales: &[f64], lay: &stage::Lay, cut: &mut Cut) -> Result<Vec<ViewSheet>, SheetError> {
    let refs: Vec<&Item> = items.iter().collect();
    let made = in_parts(&refs, scales, lay, cut)?;
    let (refs, of, scales) = spread(&refs, scales, &made);
    let (pages, scales) = arrange(&refs, &scales, false, lay)?;
    let mut out = vec![];
    for (k, page) in pages.iter().enumerate() {
        let mut nm = (lay.ctx.text)(&format!("dset.sheet.{key}"));
        if !names.is_empty() {
            let mut on: Vec<&str> = page.views.iter().map(|&(i, _)| names[of[i]]).collect();
            on.dedup();
            nm = format!("{nm} {}", on.join(", "));
        }
        out.push(ViewSheet {
            key: format!("{key}:{}", k + 1),
            name: nm,
            viewports: on_page(page, &refs, &scales, lay)?,
            paper: lay.papers[page.paper].name.clone(),
            ..Default::default()
        });
    }
    Ok(out)
}

/// Sheet numbering of the US National CAD Standard: a series digit by sheet type.
pub const NCS: &str = "ncs";
/// Project field choosing the numbering: `ncs` or `sequential`; missing: the standard's own.
pub const NUMBERING_FIELD: &str = "sheet_numbering";
const SERIES_SCHEDULES: usize = 6;

/// The numbering the set takes: the project's field (or the options' stamp value), else the
/// drawing standard's, else sequential.
fn numbering(m: &Model, opt: &DsetOptions) -> Result<String, SheetError> {
    let own = opt.stamp.get(NUMBERING_FIELD).cloned().or(m.project_fields().map_err(me)?.remove(NUMBERING_FIELD));
    let std = data()["standards"][opt.standard.as_str()]["numbering"].as_str().map(str::to_string);
    let n = own.or(std).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).unwrap_or_else(|| "sequential".into());
    match n.as_str() {
        NCS | "sequential" => Ok(n),
        _ => Err(SheetError(format!("unknown sheet numbering '{n}', one of {NCS}, sequential"))),
    }
}

/// NCS sheet type of a sheet key: 1 plans, 2 elevations, 3 sections, 4 large scale views,
/// 5 details, 6 schedules.
fn series_of(key: &str) -> usize {
    match key.split(':').next().unwrap_or("") {
        "elevations" => 2,
        "sections" | "service_sections" => 3,
        "enlarged" => 4,
        "details" => 5,
        "opening_types" | "schedules" => SERIES_SCHEDULES,
        _ => 1,
    }
}

/// The legends of a permit or construction set, those with rows: wall types with their
/// hatches and the line weights, as a sheet with the set's title block draws them.
fn legend_tables(m: &Model, def: &SheetDef, ctx: &Ctx) -> Result<Vec<(String, Table)>, SheetError> {
    let mut out = vec![];
    for k in [super::LEGEND_WALL_TYPES, super::LEGEND_LINES] {
        if let Some(t) = super::output::builtin_table(m, k, def, &[], ctx)?.filter(|t| !t.rows.is_empty()) {
            out.push((k.to_string(), t));
        }
    }
    Ok(out)
}

/// The model schedules the set lists, those with rows; the area and finishes schedules are
/// built from the model itself, the others come from `ctx.schedules`.
fn schedule_tables(
    opt: &DsetOptions,
    m: &Model,
    ctx: &Ctx,
) -> Result<Vec<(String, Table)>, SheetError> {
    if !opt.schedules {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for k in SCHEDULES {
        let t = match k {
            super::dset_area::AREAS => Some(super::dset_area::areas(m, ctx.text, ctx.units)?),
            super::dset_area::FINISHES => Some(super::dset_area::finishes(m, ctx.text, ctx.units)?),
            _ => (ctx.schedules)(k),
        };
        if let Some(t) = t.filter(|t| !t.rows.is_empty()) {
            out.push((k.to_string(), t));
        }
    }
    Ok(out)
}

/// All sheets in order: the cover with the sheet list, the view sheets, then schedule sheets
/// as many as the sheet list and `tables` flow over; numbered with the set's prefix.
fn number_sheets(
    view_sheets: Vec<ViewSheet>,
    tables: &[(String, Table)],
    papers: &[PaperRoom],
    issued: Option<&Revision>,
    series: bool,
    text: &dyn Fn(&str) -> String,
    def: &dyn Fn(String, String, &str) -> SheetDef,
) -> Vec<DsetSheet> {
    // very long schedules are laid out on the set's paper at once
    let many = tables.iter().map(|t| t.1.rows.len()).sum::<usize>() > ROWS_TRIED;
    let papers = if many { &papers[papers.len().saturating_sub(1)..] } else { papers };
    let flow_on = |flow: &[(String, Table)]| -> (Vec<Part>, String) {
        let mut best: Option<(f64, Vec<Part>, String)> = None;
        for p in papers {
            let w = p.reg.right() - p.reg.left();
            let wide = |t: &Table| Layout::new(t, &t.title, TEXT_H, 1e6, 1e6).width() > w;
            // a table is never squeezed to save paper
            if papers.len() > 1 && p.name != papers[papers.len() - 1].name && flow.iter().any(|t| wide(&t.1)) {
                continue;
            }
            let parts = flow_under(flow, &p.reg, super::dset_cover::HEAD, text);
            let n = parts.iter().map(|x| x.page + 1).max().unwrap_or(1);
            let cost = n as f64 * p.cost;
            if best.as_ref().is_none_or(|b| cost < b.0 - 1e-9) {
                best = Some((cost, parts, p.name.clone()));
            }
        }
        best.map(|b| (b.1, b.2)).unwrap_or_default()
    };
    let prefix = text("dset.prefix");
    let cover = text("dset.sheet.cover");
    let sched = text("dset.sheet.schedules");
    // sheets of another discipline follow the schedules, each counting from 1 under its prefix
    let (mut view_sheets, mut others): (Vec<ViewSheet>, Vec<ViewSheet>) = view_sheets.into_iter().partition(|v| v.prefix.is_empty());
    if series {
        view_sheets.sort_by_key(|v| series_of(&v.key));
        others.sort_by_key(|v| (v.prefix, series_of(&v.key)));
    }
    // sequential: 1, 2, 3...; NCS: series digit and two-digit count (A-001, A-101, A-201)
    let mut counts: BTreeMap<(String, usize), usize> = BTreeMap::new();
    let mut next = |pre: &str, s: usize| -> String {
        let n = counts.entry((pre.to_string(), if series { s } else { 0 })).or_default();
        *n += 1;
        if series { format!("{pre}{s}{n:02}") } else { format!("{pre}{n}") }
    };
    let cover_no = next(&prefix, 0);
    let view_nos: Vec<String> = view_sheets.iter().map(|v| next(&prefix, series_of(&v.key))).collect();
    let others: Vec<(String, ViewSheet)> = others.into_iter().map(|v| (next(&text(v.prefix), series_of(&v.key)), v)).collect();
    let mut sched_nos: Vec<String> = vec![];
    let mut sched_no = |k: usize, sched_nos: &mut Vec<String>| -> String {
        while sched_nos.len() < k {
            sched_nos.push(next(&prefix, SERIES_SCHEDULES));
        }
        sched_nos[k - 1].clone()
    };
    // the sheet list grows with the sheet count it lists: settle in a few rounds
    let mut pages = 1;
    let (mut parts, mut paper) = (vec![], String::new());
    for _ in 0..4 {
        let mut rows = vec![(cover_no.clone(), cover.clone())];
        for (n, v) in view_nos.iter().zip(&view_sheets) {
            rows.push((n.clone(), v.name.clone()));
        }
        for k in 1..pages {
            rows.push((sched_no(k, &mut sched_nos), sched.clone()));
        }
        rows.extend(others.iter().map(|(n, v)| (n.clone(), v.name.clone())));
        let mut flow = vec![(format!("sheet_list:{DSET_SET}"), sheet_list(&rows, issued, text))];
        flow.extend(tables.iter().cloned());
        (parts, paper) = flow_on(&flow);
        let need = parts.iter().map(|p| p.page + 1).max().unwrap_or(1);
        if need == pages {
            break;
        }
        pages = need;
    }
    let sched_of = |page: usize| -> Vec<DsetSchedule> {
        parts
            .iter()
            .filter(|p| p.page == page)
            .map(|p| DsetSchedule {
                key: p.key.clone(),
                pos: p.pos,
                max_h: p.h + 1.0,
            })
            .collect()
    };
    let mut sheets = vec![DsetSheet {
        key: "cover".into(),
        def: def(cover_no, cover.clone(), &paper),
        viewports: vec![],
        schedules: sched_of(0),
    }];
    let sheet = |number: String, v: ViewSheet| {
        let mut d = def(number, v.name, &v.paper);
        if let Some(t) = v.typical {
            d.fields.insert(DSET_LEVELS.into(), t);
        }
        if let Some(c) = v.content {
            d.fields.insert(DSET_CONTENT.into(), c.key());
        }
        DsetSheet { key: v.key, def: d, viewports: v.viewports, schedules: v.blocks }
    };
    sheets.extend(view_nos.into_iter().zip(view_sheets).map(|(n, v)| sheet(n, v)));
    for p in 1..pages {
        sheets.push(DsetSheet {
            key: format!("schedules:{p}"),
            def: def(sched_no(p, &mut sched_nos), sched.clone(), &paper),
            viewports: vec![],
            schedules: sched_of(p),
        });
    }
    sheets.extend(others.into_iter().map(|(n, v)| sheet(n, v)));
    sheets
}

/// Hash of a plan drawing: every primitive with its geometry to the millimetre and its words,
/// without element ids, which differ from floor to floor, in any order. Room numbers are left
/// out (they carry the floor); room names and areas, opening marks and tag places stay in.
pub(super) fn plan_signature(d: &PlanView) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::mem::discriminant;
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let pt = |p: (f64, f64)| (mm(p.0), mm(p.1));
    let ring = |r: &[(f64, f64)], h: &mut DefaultHasher| {
        r.len().hash(h);
        r.iter().for_each(|&p| pt(p).hash(h));
    };
    let mut each: Vec<u64> = d
        .prims
        .iter()
        .map(|p| {
            let h = &mut DefaultHasher::new();
            discriminant(p).hash(h);
            match p {
                ViewPrim::Cut {
                    layer,
                    material,
                    ring: r,
                    ..
                } => {
                    (layer, material).hash(h);
                    ring(r.as_slice(), &mut *h);
                }
                ViewPrim::DoorLeaf { a, b, .. }
                | ViewPrim::WindowLine { a, b, .. }
                | ViewPrim::CurtainLine { a, b, .. }
                | ViewPrim::Level { a, b, .. } => (pt(*a), pt(*b)).hash(h),
                ViewPrim::DoorSwing {
                    center,
                    radius,
                    a0,
                    a1,
                    ..
                } => (pt(*center), mm(*radius), mm(*a0), mm(*a1)).hash(h),
                ViewPrim::RoomTag {
                    pos,
                    name,
                    area,
                    finish,
                    ..
                } => (pt(*pos), name, mm(*area), finish).hash(h),
                ViewPrim::Grid {
                    label,
                    a,
                    b,
                    bubbles,
                } => (label, pt(*a), pt(*b), bubbles).hash(h),
                ViewPrim::Dim {
                    side,
                    chain,
                    a,
                    b,
                    value,
                } => {
                    discriminant(side).hash(h);
                    (chain, pt(*a), pt(*b), mm(*value)).hash(h);
                }
                ViewPrim::Measure { a, b, value, reason, follows, .. } => {
                    (pt(*a), pt(*b), value.map(mm), reason, follows).hash(h);
                }
                ViewPrim::Tag { tag } => {
                    let t = &tag.text;
                    if tag.cat != ddc_model::TagCat::Room {
                        t.mark.hash(h);
                    }
                    (tag.cat, &t.name, t.area.map(mm), &t.finish, tag.spec.leader).hash(h);
                    if t.rows.is_some() {
                        format!("{:?} {:?}", t.rows, t.height_mm).hash(h);
                    }
                    (pt(tag.head), pt(tag.anchor)).hash(h);
                }
                ViewPrim::SectionCut {
                    table,
                    material,
                    rings,
                    holes,
                    ..
                } => {
                    (table, material).hash(h);
                    ring(rings.as_slice(), &mut *h);
                    holes.len().hash(h);
                    holes.iter().for_each(|r| ring(r.as_slice(), &mut *h));
                }
                ViewPrim::Edge {
                    table, class, a, b, ..
                } => {
                    discriminant(class).hash(h);
                    (table, pt(*a), pt(*b)).hash(h);
                }
                // model dimensions and view annotations carry their ids: such a plan stands alone
                other => format!("{other:?}").hash(h),
            }
            h.finish()
        })
        .collect();
    each.sort_unstable();
    let mut h = DefaultHasher::new();
    (each, d.bbox.map(mm), format!("{:?}", d.dims)).hash(&mut h);
    h.finish()
}

/// Runs of neighbouring levels whose plans draw alike and whose room numbers one plan shows
/// truly for every floor (`rooms`, see [`typical_rooms`]), as indices into `plans`, in order.
fn typical_floors(plans: &[LevelPlan], rooms: &[Numbers]) -> Vec<Vec<usize>> {
    let sigs: Vec<u64> = plans.iter().map(|p| plan_signature(&p.3)).collect();
    let mut out: Vec<Vec<usize>> = vec![];
    for (k, sig) in sigs.iter().enumerate() {
        let joins = |g: &[usize]| {
            let floors: Vec<&Numbers> = g.iter().chain([&k]).map(|&i| &rooms[i]).collect();
            sigs[g[0]] == *sig && typical_rooms(&floors).is_some()
        };
        match out.last_mut() {
            Some(g) if joins(g.as_slice()) => g.push(k),
            _ => out.push(vec![k]),
        }
    }
    out
}

/// "Level 2" and "Level 40" give "Level 2\u{2013}40": the shared words once, then the range.
pub(super) fn level_range(first: &str, last: &str) -> String {
    let common: usize = first
        .char_indices()
        .zip(last.chars())
        .take_while(|((_, a), b)| a == b)
        .map(|((i, a), _)| i + a.len_utf8())
        .last()
        .unwrap_or(0);
    // keep whole numbers: "Level 12" and "Level 13" share "Level ", not "Level 1"
    let cut = first[..common]
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .len();
    if cut == 0 || cut == first.len() || cut == last.len() {
        return format!("{first} \u{2013} {last}");
    }
    // the first name whole, then what the last one adds after the shared words
    format!("{first}\u{2013}{}", &last[cut..])
}

/// Door and window mark prefixes of the drawings' language (catalog `dset.mark.*`).
pub fn mark_prefix(text: &dyn Fn(&str) -> String) -> MarkPrefix {
    MarkPrefix {
        door: text("dset.mark.door"),
        window: text("dset.mark.window"),
    }
}

/// Levels a drawing set tags: those with walls cut by their plan.
pub fn tag_levels(m: &Model) -> Result<Vec<i64>, SheetError> {
    let mut out = vec![];
    for (lv, ..) in m.level_list().map_err(me)? {
        let on = m.level_contents(lv).map_err(me)?;
        if on.iter().any(|(t, _)| *t == "wall") {
            out.push(lv);
        }
    }
    Ok(out)
}

/// Compass names a set titles elevations by, for the catalogue check.
pub fn compass_keys() -> Vec<String> {
    COMPASS
        .iter()
        .map(|c| format!("dset.title.elevation_{}", c.to_lowercase()))
        .collect()
}

#[cfg(test)]
mod bounds_tests {
    use super::*;
    use crate::sheets::dset_fixture::{building, typical_building};
    use ddc_model::{LayerSpec, WallSpec};

    /// A feet project gets ARCH paper and inch scales.
    #[test]
    fn a_set_in_feet_has_arch_paper_and_inch_scales() {
        let m = building(2).unwrap().0;
        let text = |k: &str| k.to_string();
        let sched = |_: &str| None;
        let ctx = Ctx { units: super::super::LengthUnits::Imperial, schedules: &sched, index: None, paper: None, text: &text, refs: None };
        for stage in [Stage::Basic, Stage::Construction] {
            let opt = DsetOptions { standard: "us".into(), stage, ..Default::default() };
            let p = plan_drawing_set(&m, &opt, &ctx).unwrap().plan;
            for s in &p.sheets {
                assert!(s.def.paper.starts_with("ARCH "), "{}: {}", s.key, s.def.paper);
                for v in s.viewports.iter().filter(|v| !matches!(v.view, DsetRef::View3d(_))) {
                    assert!(!super::super::scale_text(v.scale, ctx.units).starts_with("1:"), "{}: 1:{}", s.key, v.scale);
                }
            }
        }
    }

    fn same(a: [f64; 4], b: [f64; 4], what: &str) {
        for i in 0..4 {
            assert!((a[i] - b[i]).abs() < 1e-6, "{what}: {a:?} against {b:?}");
        }
    }

    /// The bounds of `add_default_views` are the ones the per-level plans gave.
    fn assert_as_plans(m: &Model, name: &str) {
        let (plans, bb, body) = step::finish(level_plans(m, &m.site_elements().unwrap(), false)).unwrap();
        let got = view_bounds(m).unwrap();
        if plans.is_empty() {
            assert!(got.is_none(), "{name}: nothing drawn, yet bounds {got:?}");
            return;
        }
        let (gbb, gbody) = got.unwrap_or_else(|| panic!("{name}: no bounds"));
        same(gbb, bb, &format!("{name} plan"));
        same(gbody, body, &format!("{name} body"));
    }

    fn walls(levels: usize, per_level: usize) -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let t = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "masonry".into(),
                    thickness: 0.25,
                }],
            )
            .unwrap();
        for l in 0..levels {
            let lv = m.add_level(&format!("L{l}"), l as f64 * 3.0).unwrap();
            for k in 0..per_level {
                let (x, y) = (-4.0 + k as f64 * 5.5, 2.0 + l as f64 * 1.5);
                m.add_wall(&WallSpec {
                    a: (x, y),
                    b: (x + 5.0, y + k as f64),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: t,
                    offset0: None,
                })
                .unwrap();
            }
        }
        m
    }

    #[test]
    fn default_view_bounds_equal_those_of_the_level_plans() {
        assert_as_plans(&Model::open(":memory:").unwrap(), "empty");
        assert_as_plans(&walls(1, 1), "one wall");
        assert_as_plans(&walls(3, 4), "walls on three levels");
        let mut empty_level = walls(2, 3);
        empty_level.add_level("Roof", 9.0).unwrap();
        assert_as_plans(&empty_level, "level with nothing");
        assert_as_plans(&building(1).unwrap().0, "office, one floor");
        assert_as_plans(&building(3).unwrap().0, "office, three floors");
        assert_as_plans(&typical_building(4).unwrap().0, "typical office");
    }

    /// Two sections and four elevations, once.
    #[test]
    fn default_views_of_a_model_are_added_from_the_bounds() {
        let mut m = building(2).unwrap().0;
        assert_eq!(add_default_views(&mut m).unwrap(), 6);
        assert_eq!(add_default_views(&mut m).unwrap(), 0, "a model with views is left alone");
    }

    #[test]
    fn a_section_steps_off_the_walls_running_along_it() {
        // a wall 5 m long along x between y = 1.9 and 2.1
        let bands = [(1.9, 2.1, 5.0)];
        let at = off_walls((3.0, 2.0), (1.0, 0.0), 1.5, &bands);
        assert_eq!(at.0, 3.0);
        let gone = (at.1 - 2.0).abs();
        assert!((0.2 - 1e-9..0.3).contains(&gone), "{at:?}");
        // clear already: it stays; no way out within reach: it stays too
        assert_eq!(off_walls((3.0, 4.0), (1.0, 0.0), 1.5, &bands), (3.0, 4.0));
        assert_eq!(off_walls((3.0, 2.0), (1.0, 0.0), 0.1, &bands), (3.0, 2.0));
    }
}
