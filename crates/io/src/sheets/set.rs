// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model sheets → drawing: viewports (level plan, section/elevation) at scale with cropping, view captions,
//! schedules, a revision table above the title block, title-block auto fields (name, number, sheet N of M);
//! a sheet set → a multi-page vector PDF.

use std::collections::BTreeMap;

use ddc_model::{
    AnnoView, Model, PlanView, PlanViewSpec, SectionSpec, SheetDef, ViewPlacement, ViewPrim,
    ViewRef, ViewportDef,
};

use super::dset_blocks::{OPENING_TYPES, TOTAL};
use super::dset_content::Content;
use super::output::{builtin_table, listed_sheets, section_marks, stamp_from_project};
use super::stamp_tpl::{is_profile, sheet_template, CellSource, OwnStamp, StampTemplate, STAMP_TEMPLATE_FIELD};
use super::table::{draw_split, Layout, Room, Table};
use super::{
    arc_pts, compose_stamped, data, err, num, pdf, text_w, LengthUnits, Mark, Pen, SheetDrawing,
    SheetError, SheetSpec, ViewStyle, Viewport, DETAIL, DIMS, GRID, LEVELS, NOTES, SCHED, STAMP, TAGS, TITLES,
};

/// Scale denominator from which sections are filled solid (hatching is indistinguishable on paper).
pub const POCHE_FROM: f64 = 200.0;
pub(super) const POCHE_GRAY: u8 = 64;
/// Margin around an uncropped view, sheet mm.
pub(super) const PAD: f64 = 6.0;

/// Build environment: caption units, schedule tables by key, the sheet's position in the issue.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub units: LengthUnits,
    pub schedules: &'a dyn Fn(&str) -> Option<Table>,
    /// (1-based ordinal, total) for the "Sheet"/"Sheets" fields; None — taken from the model's sheet list.
    pub index: Option<(usize, usize)>,
    /// Printing to another format (name, landscape): the whole sheet is fitted and centred.
    pub paper: Option<(&'a str, bool)>,
    /// Catalog string by key: service labels on the sheet and build messages in the UI language.
    pub text: &'a dyn Fn(&str) -> String,
    /// Views and their placements built once for the whole issue; None — read when the sheet is built.
    pub refs: Option<&'a SheetRefs>,
}

/// What section marks on plans need. The query spans all sheets, so when printing a set
/// it is computed once rather than per sheet.
#[derive(Clone, Debug, Default)]
pub struct SheetRefs {
    pub defs: Vec<(i64, SectionSpec)>,
    pub placements: Vec<ViewPlacement>,
    /// Parts of plans and sections drawn larger on another sheet of the set.
    pub callouts: Vec<super::Callout>,
    /// Views drawn in parts, by viewport.
    pub parts: Vec<super::view_part::PlacedPart>,
    /// The sheet a view placed on a set comes from, by viewport.
    pub origins: BTreeMap<i64, (i64, String)>,
}

impl SheetRefs {
    pub fn load(m: &Model) -> Result<SheetRefs, SheetError> {
        Ok(SheetRefs {
            defs: m.view_defs().map_err(me)?,
            placements: m.view_placements().map_err(me)?,
            callouts: super::dset_callout::callouts(m)?,
            parts: super::view_part::placed(m)?,
            origins: super::links::origins(m)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedKind {
    Viewport(i64),
    Schedule(i64),
    Legend(i64),
}

/// A placed object: rectangle [x, y, w, h] on the sheet, mm; for a viewport — the model centre (m)
/// and the scale denominator (sheet point = rect centre + (model − model_c) · 1000 / scale).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub kind: PlacedKind,
    pub rect: [f64; 4],
    pub model_c: [f64; 2],
    pub scale: f64,
}

pub struct Composed {
    /// Stairs and ramps seen on the sheet that cannot be built; their words are in `warnings` too.
    pub unbuilt: Vec<Unbuilt>,
    pub drawing: SheetDrawing,
    pub placed: Vec<Placed>,
    /// What did not fit on the sheet: shown on the canvas, in the preview and in the print report.
    pub warnings: Vec<String>,
    /// Empty tables, "not given" lines, text keys and fields left on the sheet.
    pub unfilled: Vec<String>,
    /// How many of the first `unfilled` are tables the model has nothing to list in.
    pub blank: usize,
    /// Views drawn beside their stored centre to clear the frame and the title block:
    /// viewport, the stored centre, the shift, mm.
    pub moved: Vec<(i64, (f64, f64), [f64; 2])>,
}

impl Composed {
    /// The sheet point the middle of viewport `vp` is drawn at, mm. A centre stored after this
    /// sheet was composed is returned as it is.
    pub fn centre_of(&self, vp: i64, def: &ViewportDef) -> (f64, f64) {
        let c = def.center;
        let shift = self.moved.iter().find(|m| m.0 == vp && m.1 == c).map_or([0.0, 0.0], |m| m.2);
        (c.0 + shift[0], c.1 + shift[1])
    }
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Table and id of an element that cannot be built, and the words that name it.
pub type Unbuilt = (&'static str, i64, String);

/// The stairs and ramps that `views` show as a stand-in, each once.
fn unbuilt_on(vps: &[(i64, ViewportDef)], views: &[PlanView], ctx: &Ctx) -> Vec<Unbuilt> {
    let mut seen = std::collections::BTreeSet::new();
    for ((_, v), d) in vps.iter().zip(views) {
        for p in &d.prims {
            if let ViewPrim::Edge { table, element, class: ddc_model::LineClass::Unbuilt, .. } = p {
                if super::dset::draws_in(p, v.crop) {
                    seen.insert((*table, *element));
                }
            }
        }
    }
    let words = |(table, id): (&'static str, i64)| {
        let (name, why) = match table {
            "ramp" => ("tool.ramp", "core_tools.ramp.broken_mark"),
            _ => ("tool.stair", "stair.broken"),
        };
        let why = (ctx.text)(why);
        let why = why.trim_start_matches(['\u{26a0}', '\u{fe0f}', ' ']);
        (table, id, format!("{} #{id}: {why}", (ctx.text)(name)))
    };
    seen.into_iter().map(words).collect()
}

/// The crop a viewport draws with: its own, the view's crop region, or where both are set the
/// part they share (an empty overlap keeps the viewport's own).
pub fn effective_crop(m: &Model, v: &ViewportDef) -> Result<Option<[f64; 4]>, SheetError> {
    let key = match v.view {
        ViewRef::Plan { level, .. } => ddc_model::ViewKey::Plan(level),
        ViewRef::View(id) => ddc_model::ViewKey::Section(id),
        ViewRef::View3d(_) => ddc_model::ViewKey::ThreeD,
    };
    let view = m.view_crop(key).map_err(me)?;
    Ok(match (v.crop, view) {
        (Some(a), Some(b)) => {
            let c = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
            Some(if c[2] > c[0] && c[3] > c[1] { c } else { a })
        }
        (a, b) => a.or(b),
    })
}

/// [`effective_crop`] of viewport `id` as `v` has it: one placed from a dependent view of a plan
/// keeps the region it has on the sheet, the plan's own does not limit it.
pub fn placed_crop(m: &Model, id: Option<i64>, v: &ViewportDef) -> Result<Option<[f64; 4]>, SheetError> {
    if let (Some(id), Some(_)) = (id, v.crop) {
        if m.viewport_dependent(id).map_err(me)?.is_some() {
            return Ok(v.crop);
        }
    }
    effective_crop(m, v)
}

/// How far, mm, the annotations of a view reach past its crop on paper.
pub(super) fn annotation_crop(m: &Model, view: &ViewRef) -> Result<f64, SheetError> {
    let key = match *view {
        ViewRef::Plan { level, .. } => ddc_model::ViewKey::Plan(level),
        ViewRef::View(id) => ddc_model::ViewKey::Section(id),
        ViewRef::View3d(_) => return Ok(0.0),
    };
    Ok(m.annotation_crop(key).map_err(me)?.unwrap_or(0.0))
}

/// Drawing of a viewport's view in model coordinates.
pub fn view_drawing(m: &Model, v: &ViewportDef) -> Result<PlanView, SheetError> {
    // the views of an assembly sheet show the elements it was made for and nothing else
    let only = super::assembly::sheet_elements(m, v.sheet)?;
    if let (ViewRef::View3d(id), Some(only)) = (&v.view, &only) {
        return m.draw_view3d_only(*id, Some(only)).map_err(me);
    }
    if let (ViewRef::View(id), Some(only)) = (&v.view, &only) {
        // a section or an elevation is built anew from the chosen elements
        let mut d = m.draw_view_def_only(*id, &m.grid_axes(None).map_err(me)?, only).map_err(me)?;
        ddc_model::Model::isolate_prims(&mut d.prims, only);
        d.bbox = extent(&d);
        return Ok(d);
    }
    let mut d = plain_drawing(m, v)?;
    if let ViewRef::Plan { level, .. } = v.view {
        m.apply_plan_phases(level, &mut d).map_err(me)?;
    }
    if let Some(only) = &only {
        ddc_model::Model::isolate_prims(&mut d.prims, only);
        let plan = matches!(v.view, ViewRef::Plan { .. });
        if plan {
            d.prims.retain(|p| !matches!(p, ViewPrim::Anno { .. } | ViewPrim::Annot { .. } | ViewPrim::Measure { .. }));
        }
        d.bbox = extent(&d);
        if plan {
            // the overall size is that of the elements, not of the marks and lines about them
            let own: Vec<ViewPrim> = d
                .prims
                .iter()
                .filter(|p| {
                    matches!(
                        p,
                        ViewPrim::Cut { .. }
                            | ViewPrim::SectionCut { .. }
                            | ViewPrim::Edge { .. }
                            | ViewPrim::DoorLeaf { .. }
                            | ViewPrim::WindowLine { .. }
                            | ViewPrim::CurtainLine { .. }
                    )
                })
                .cloned()
                .collect();
            let dims = super::assembly::overall_dims(extent(&PlanView { prims: own, bbox: d.bbox, dims: None }));
            d.prims.extend(dims);
        }
    }
    Ok(d)
}

fn plain_drawing(m: &Model, v: &ViewportDef) -> Result<PlanView, SheetError> {
    match v.view {
        ViewRef::Plan { level, .. }
            if m.plan_range_saved(level).map_err(me)?.is_some() =>
        {
            m.plan_view_ranged(level, m.grid_axes(Some(level)).map_err(me)?)
                .map_err(me)
        }
        ViewRef::Plan { level, cut } => m
            .plan_view(&PlanViewSpec {
                level,
                cut_height: cut,
                grids: m.grid_axes(Some(level)).map_err(me)?,
            })
            .map_err(me),
        ViewRef::View(id) => m
            .draw_view_def(id, &m.grid_axes(None).map_err(me)?)
            .map_err(me),
        ViewRef::View3d(id) => m.draw_view3d(id).map_err(me),
    }
}

/// The plans, sections and elevations of a drawing set are drawings of the building.
pub(super) fn of_building(s: &SheetDef) -> bool {
    let key = s.fields.get(ddc_model::DSET_FIELD).map_or("", String::as_str);
    ["plan:", "sections", "elevations"].iter().any(|k| key.starts_with(k))
}

/// The plans of sheet `s` have the north arrow of the set: every plan of a set but an enlarged
/// part, which is read beside the plan it comes from.
pub(super) fn north_of_set(s: &SheetDef) -> bool {
    of_building(s) || Content::of(s).is_some_and(|c| c != Content::Enlarged)
}

/// Extents of view primitives (excluding captions), m; an empty view — a 10 m square at the origin.
pub fn extent(d: &PlanView) -> [f64; 4] {
    let mut bb = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut add = |p: (f64, f64)| {
        if p.0.is_finite() && p.1.is_finite() {
            bb = [
                bb[0].min(p.0),
                bb[1].min(p.1),
                bb[2].max(p.0),
                bb[3].max(p.1),
            ];
        }
    };
    for p in &d.prims {
        match p {
            ViewPrim::Cut { ring, .. } => ring.iter().for_each(|&q| add(q)),
            ViewPrim::SectionCut { rings, .. } => rings.iter().for_each(|&q| add(q)),
            ViewPrim::DoorLeaf { a, b, .. }
            | ViewPrim::WindowLine { a, b, .. }
            | ViewPrim::CurtainLine { a, b, .. }
            | ViewPrim::Grid { a, b, .. }
            | ViewPrim::Dim { a, b, .. }
            | ViewPrim::Measure { a, b, .. }
            | ViewPrim::Edge { a, b, .. }
            | ViewPrim::Level { a, b, .. } => {
                add(*a);
                add(*b);
            }
            ViewPrim::DoorSwing { center, radius, .. } => {
                add((center.0 - radius, center.1 - radius));
                add((center.0 + radius, center.1 + radius));
            }
            ViewPrim::RoomTag { pos, .. } => add(*pos),
            ViewPrim::Anno { item } => {
                for q in item.shape.grips() {
                    add(q);
                }
            }
            _ => {}
        }
    }
    if bb[2] - bb[0] > 1e-6 && bb[3] - bb[1] > 1e-6 {
        bb
    } else if bb[0].is_finite() {
        [bb[0] - 1.0, bb[1] - 1.0, bb[2] + 1.0, bb[3] + 1.0]
    } else {
        [-5.0, -5.0, 5.0, 5.0]
    }
}

/// [`extent`] with the level marks' labels: a level line ends in a tick and its labels stand to the
/// right of the end, so the viewport at `scale` must reach past the line by the widest label.
pub fn extent_with_labels(d: &PlanView, scale: f64, standard: &str) -> [f64; 4] {
    extent_with_pens(d, scale, standard, None)
}

/// [`extent_with_labels`] with the label height of the sheet's own pen set.
pub(super) fn extent_with_pens(d: &PlanView, scale: f64, standard: &str, pens: Option<&super::PenSet>) -> [f64; 4] {
    let mut bb = extent(d);
    let Ok(wt) = super::pen_weights(pens, standard, scale) else {
        return bb;
    };
    let th = wt.tag;
    for p in &d.prims {
        if let ViewPrim::Level { name, b, .. } = p {
            // the elevation label is "+0.000" wide at most: sign, digits, separator
            let widest = [name.as_str(), "+000.000"]
                .iter()
                .map(|s| super::dset::mark_box(&Mark::Text {
                    pos: [0.0, 0.0],
                    h: th,
                    rot: 0.0,
                    s: (*s).to_string(),
                    rgb: None,
                    layer: LEVELS,
                })[2])
                .fold(0.0, f64::max);
            let reach_mm = th * 0.8 + 1.0 + widest;
            bb[2] = bb[2].max(b.0 + reach_mm * scale / 1000.0);
        }
    }
    bb
}

/// Viewport rectangle on the sheet from its model box `bx`.
fn rect_of(v: &ViewportDef, bx: [f64; 4]) -> [f64; 4] {
    let pad = if v.crop.is_some() { 0.0 } else { PAD };
    let w = (bx[2] - bx[0]) * 1000.0 / v.scale + 2.0 * pad;
    let h = (bx[3] - bx[1]) * 1000.0 / v.scale + 2.0 * pad;
    [v.center.0 - w / 2.0, v.center.1 - h / 2.0, w, h]
}

/// Windows device names: a file "CON.pdf" and the like cannot be created with any extension.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const MAX_NAME: usize = 120;
/// Most filesystems cap a name at 255 bytes, not characters: CJK takes 3 bytes a character.
const MAX_NAME_BYTES: usize = 180;

/// File name from a template: `{number}`, `{name}`; characters forbidden in names → "_",
/// a Windows device name (CON, NUL, COM1…) gets a "_" prefix; a long name is shortened.
pub fn file_name(pattern: &str, number: &str, name: &str, ext: &str) -> String {
    let raw = pattern.replace("{number}", number).replace("{name}", name);
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    // leaves room for the extension and the temporary name used when writing: the filesystem limit is 255 characters
    let mut bytes = 0;
    let clean: String = clean
        .trim()
        .chars()
        .take(MAX_NAME)
        .take_while(|c| {
            bytes += c.len_utf8();
            bytes <= MAX_NAME_BYTES
        })
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    let base = if clean.is_empty() { "sheet" } else { clean };
    let stem = base.split('.').next().unwrap_or("").trim_end();
    let reserved = RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem));
    format!("{}{base}.{ext}", if reserved { "_" } else { "" })
}

/// A unique name within one export (case-insensitive, as in Windows):
/// a duplicate gets the suffix "-2", "-3"… before the extension.
pub fn unique_name(name: String, used: &mut std::collections::HashSet<String>) -> String {
    if used.insert(name.to_lowercase()) {
        return name;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name.as_str(), ""),
    };
    let mut k = 2;
    loop {
        let n = format!("{stem}-{k}{ext}");
        if used.insert(n.to_lowercase()) {
            return n;
        }
        k += 1;
    }
}

/// Title-block fields the user left empty: name, number, position, scale, latest revision.
fn auto_fields(
    m: &Model,
    id: i64,
    s: &SheetDef,
    vps: &[(i64, ViewportDef)],
    ctx: &Ctx,
) -> Result<BTreeMap<String, String>, SheetError> {
    let mut f = s.fields.clone();
    f.retain(|_, v| !v.trim().is_empty());
    // priority order: the sheet's value, then project fields, then auto values
    let mut project = m.project_fields().map_err(me)?;
    if s.fields.contains_key(ddc_model::DSET_FIELD) {
        project.retain(|k, v| super::dset_blocks::given(k, v, ctx.text));
    }
    for (k, v) in stamp_from_project(&s.standard, &project) {
        f.entry(k).or_insert(v);
    }
    let (pos, total) = match ctx.index {
        Some(x) => x,
        None => {
            let all = m.sheets().map_err(me)?;
            let k = all.iter().position(|x| x.0 == id).unwrap_or(0);
            (k + 1, all.len())
        }
    };
    let revs = m.sheet_revision_rows(id).map_err(me)?;
    let last = revs.last();
    let mut put = |k: &str, v: String| {
        if !v.is_empty() {
            f.entry(k.to_string()).or_insert(v);
        }
    };
    put("title", s.name.clone());
    let mut scales: Vec<f64> = vps.iter().map(|v| v.1.scale).collect();
    scales.sort_by(f64::total_cmp);
    scales.dedup();
    let gost = s.standard == "gost";
    match scales.as_slice() {
        [] => {}
        [one] => put("scale", super::scale_text(*one, ctx.units)),
        _ => put("scale", (ctx.text)("sheets.paper.as_indicated")),
    }
    if gost {
        put("sheet", pos.to_string());
        put("sheets", total.to_string());
        put("date", last.map(|r| r.date.clone()).unwrap_or_default());
    } else {
        put("sheet", format!("{pos}/{total}"));
        put("identification", s.number.clone());
        put("format", s.paper.clone());
        if s.fields.contains_key(ddc_model::DSET_FIELD) {
            const DRAWING: &str = "names.title.document_type";
            put("document_type", Some((ctx.text)(DRAWING)).filter(|t| t != DRAWING).unwrap_or_default());
        }
        put(
            "issue_date",
            last.map(|r| r.date.clone()).unwrap_or_default(),
        );
    }
    put("revision", last.map(|r| r.mark.clone()).unwrap_or_default());
    Ok(f)
}

pub(super) fn clip_seg(a: [f64; 2], b: [f64; 2], r: [f64; 4]) -> Option<(f64, f64)> {
    let (d0, d1) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-d0, a[0] - r[0]),
        (d0, r[0] + r[2] - a[0]),
        (-d1, a[1] - r[1]),
        (d1, r[1] + r[3] - a[1]),
    ] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 < t1).then_some((t0, t1))
}

/// Polygon ∩ rectangle (Sutherland–Hodgman): the rectangle is convex.
fn clip_ring(ring: &[[f64; 2]], r: [f64; 4]) -> Vec<[f64; 2]> {
    let mut pts = ring.to_vec();
    let edges: [(usize, f64, bool); 4] = [
        (0, r[0], true),
        (0, r[0] + r[2], false),
        (1, r[1], true),
        (1, r[1] + r[3], false),
    ];
    for (ax, v, keep_ge) in edges {
        if pts.is_empty() {
            break;
        }
        let inside = |p: &[f64; 2]| if keep_ge { p[ax] >= v } else { p[ax] <= v };
        let mut out = vec![];
        for i in 0..pts.len() {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            let (ip, iq) = (inside(&p), inside(&q));
            if ip {
                out.push(p);
            }
            if ip != iq {
                let t = (v - p[ax]) / (q[ax] - p[ax]);
                out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
        pts = out;
    }
    pts
}

fn inside(p: [f64; 2], r: [f64; 4]) -> bool {
    p[0] >= r[0] && p[0] <= r[0] + r[2] && p[1] >= r[1] && p[1] <= r[1] + r[3]
}

/// Text stays only if its whole box (anchor, line width, height) is inside the crop.
fn text_inside(pos: [f64; 2], h: f64, rot: f64, s: &str, r: [f64; 4]) -> bool {
    let (c, sn) = (rot.to_radians().cos(), rot.to_radians().sin());
    let w = text_w(s, h);
    [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]].iter().all(|q| {
        inside(
            [pos[0] + q[0] * c - q[1] * sn, pos[1] + q[0] * sn + q[1] * c],
            r,
        )
    })
}

impl SheetDrawing {
    /// Crop of view `k` by a sheet rectangle [x, y, w, h]: lines and fills are clipped, texts
    /// that do not fit the box entirely are dropped; view captions (Titles layer) are left alone.
    pub fn clip(&mut self, k: usize, r: [f64; 4]) {
        self.clip_view(k, r, 0.0, false);
    }

    /// [`Self::clip`] where the annotations of the view reach `more` mm past `r`; `areas`: the view
    /// has the room colours of an area plan, which end with the model.
    pub(super) fn clip_view(&mut self, k: usize, r: [f64; 4], more: f64, areas: bool) {
        let wide = [r[0] - more, r[1] - more, r[2] + 2.0 * more, r[3] + 2.0 * more];
        let mut marks = std::mem::take(&mut self.marks);
        // the frame of a tag the edge cuts goes whole, with its words and the leader drawn after it
        let cut: Vec<[f64; 4]> = marks
            .iter()
            .filter_map(|(v, m)| match m {
                Mark::Line { pts, closed: true, layer: TAGS, .. } if *v == Some(k) => Some((super::dset::mark_box(m), pts)),
                _ => None,
            })
            .filter(|(b, pts)| b[2] - b[0] < 30.0 && b[3] - b[1] < 30.0 && pts.iter().any(|&p| inside(p, wide)) && !pts.iter().all(|&p| inside(p, wide)))
            .map(|(b, _)| b)
            .collect();
        let mut framed: Option<[f64; 4]> = None;
        marks.retain(|(v, m)| {
            let b = super::dset::mark_box(m);
            let held = framed.take();
            if let (true, Mark::Line { pts, closed: false, layer: TAGS, .. }, Some(f)) = (*v == Some(k), m, held) {
                if [pts.first(), pts.last()].into_iter().flatten().any(|p| f[0] - 0.05 <= p[0] && p[0] <= f[2] + 0.05 && f[1] - 0.05 <= p[1] && p[1] <= f[3] + 0.05) {
                    return false;
                }
            }
            if matches!(m, Mark::Line { closed: true, layer: TAGS, .. }) && *v == Some(k) {
                framed = cut.iter().find(|c| **c == b).copied();
            }
            let on = |c: &[f64; 4]| c[0] - 0.01 <= b[0] && c[1] - 0.01 <= b[1] && b[2] <= c[2] + 0.01 && b[3] <= c[3] + 0.01;
            *v != Some(k) || super::mask::layer_of(m) != TAGS || !cut.iter().any(on)
        });
        clip_each(marks, &mut self.marks, k, |m| match m {
            Mark::Fill { rgb: Some(_), layer: DETAIL, .. } if areas => r,
            m if [TAGS, DIMS, GRID, LEVELS, DETAIL, NOTES].contains(&super::mask::layer_of(m)) => wide,
            _ => r,
        });
        let r = wide;
        // a figure whose line the crop took away measures nothing
        let gone: Vec<usize> = (0..self.marks.len()).filter(|&i| self.marks[i].0 == Some(k) && lone_figure(&self.marks, i, r)).collect();
        for i in gone.into_iter().rev() {
            self.marks.remove(i);
        }
        // a mark cut away takes its link with it
        self.links.retain(|l| l.view != Some(k) || (inside([l.rect[0], l.rect[1]], r) && inside([l.rect[0] + l.rect[2], l.rect[1] + l.rect[3]], r)));
    }
}

/// Whether mark `i` is the figure of a size at the edge of the crop `r` with no size line left by it.
fn lone_figure(marks: &[(Option<usize>, Mark)], i: usize, r: [f64; 4]) -> bool {
    let (vp, Mark::Text { pos, h, rot, s, layer: DIMS, .. }) = &marks[i] else { return false };
    let b = super::annot::text_rect(*pos, *h, *rot, s);
    let b = [b[0] - h, b[1] - h, b[2] + h, b[3] + h];
    if b[0] > r[0] && b[1] > r[1] && b[2] < r[0] + r[2] && b[3] < r[1] + r[3] {
        return false;
    }
    !marks.iter().any(|(v, m)| {
        let Mark::Line { pts, layer: DIMS, .. } = m else { return false };
        v == vp && pts.windows(2).any(|w| super::declutter::crosses(&(w[0], w[1]), b))
    })
}

/// [`SheetDrawing::clip`] of `marks` into `out`.
pub(super) fn clip_marks(marks: Vec<(Option<usize>, Mark)>, out: &mut Vec<(Option<usize>, Mark)>, k: usize, r: [f64; 4]) {
    clip_each(marks, out, k, |_| r);
}

/// The marks of view `k`, each cut at the rectangle `of` gives for it.
fn clip_each(marks: Vec<(Option<usize>, Mark)>, out: &mut Vec<(Option<usize>, Mark)>, k: usize, of: impl Fn(&Mark) -> [f64; 4]) {
    for (vp, m) in marks {
        if vp != Some(k) {
            out.push((vp, m));
            continue;
        }
        let r = of(&m);
        // an arc the crop crosses is cut as the line through its points
        let m = match m {
            Mark::Arc { .. } if !m.stroke_points(0.05).iter().all(|&p| inside(p, r)) => m.flat(0.05),
            m => m,
        };
        match m {
            Mark::Line {
                pts,
                closed,
                weight,
                rgb,
                layer,
            } => {
                if pts.iter().all(|&p| inside(p, r)) || layer == TITLES {
                    out.push((
                        vp,
                        Mark::Line {
                            pts,
                            closed,
                            weight,
                            rgb,
                            layer,
                        },
                    ));
                    continue;
                }
                let mut path = pts;
                if closed && path.len() > 2 {
                    // begun outside, the outline is broken by the crop only and not at its first corner
                    let out_at = path.iter().position(|&p| !inside(p, r)).unwrap_or(0);
                    path.rotate_left(out_at);
                    path.push(path[0]);
                }
                let mut cur: Vec<[f64; 2]> = vec![];
                let flush = |cur: &mut Vec<[f64; 2]>, out: &mut Vec<(Option<usize>, Mark)>| {
                    if cur.len() >= 2 {
                        out.push((
                            vp,
                            Mark::Line {
                                pts: std::mem::take(cur),
                                closed: false,
                                weight,
                                rgb,
                                layer,
                            },
                        ));
                    }
                    cur.clear();
                };
                for w in path.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    match clip_seg(a, b, r) {
                        None => flush(&mut cur, out),
                        Some((t0, t1)) => {
                            let at =
                                |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                            let (p, q) = (at(t0), at(t1));
                            if t0 > 0.0 || cur.is_empty() {
                                flush(&mut cur, out);
                                cur.push(p);
                            }
                            cur.push(q);
                            if t1 < 1.0 {
                                flush(&mut cur, out);
                            }
                        }
                    }
                }
                flush(&mut cur, out);
            }
            Mark::Fill {
                rings,
                gray,
                rgb,
                layer,
            } => {
                let rings: Vec<Vec<[f64; 2]>> = rings
                    .iter()
                    .map(|g| clip_ring(g, r))
                    .filter(|g| g.len() >= 3)
                    .collect();
                if !rings.is_empty() {
                    out.push((
                        vp,
                        Mark::Fill {
                            rings,
                            gray,
                            rgb,
                            layer,
                        },
                    ));
                }
            }
            Mark::Text {
                pos, h, rot, ref s, ..
            } if !text_inside(pos, h, rot, s, r) => {}
            m => out.push((vp, m)),
        }
    }
}

/// View title geometry, mm: title and scale text heights, the number bubble's radius, the
/// title line's drop below the view and the text's lift above that line.
const TITLE_H: f64 = 3.5;
const SCALE_H: f64 = 2.5;
const BUBBLE_R: f64 = 4.0;
const TITLE_DROP: f64 = 3.0;
const SHEET_REF_H: f64 = 1.8;
const TITLE_LIFT: f64 = 1.2;

/// Title line of a view under `rect`: where the title text starts, and the line's height.
fn title_line(rect: [f64; 4]) -> (f64, f64) {
    (rect[0] + 2.0 * BUBBLE_R + 2.0, rect[1] - TITLE_DROP - BUBBLE_R)
}

/// View caption under the viewport: number in a circle, name on a shelf line, scale under the shelf.
pub(super) fn view_title(pen: &mut Pen, rect: [f64; 4], detail: &str, from: Option<&str>, title: &str, scale: f64, units: super::LengthUnits) {
    if title.is_empty() {
        return;
    }
    let (th, sh, r) = (TITLE_H, SCALE_H, BUBBLE_R);
    let (x, cy) = title_line(rect);
    let c = [rect[0] + r, cy];
    pen.line(arc_pts(c, r, 0.0, 360.0), true, 0.35, TITLES);
    // with the sheet the view comes from: its number above a line, that sheet below it, as in
    // the mark on that sheet
    let from = from.filter(|f| !f.trim().is_empty());
    let mut put = |t: &str, h: f64, w: f64, y: f64| {
        let h = if text_w(t, h) > w { h * w / text_w(t, h) } else { h };
        pen.text([c[0] - text_w(t, h) / 2.0, y - h / 2.0], h, 0.0, t, TITLES);
    };
    match from {
        Some(f) => {
            put(detail, 2.5, 1.6 * r, cy + r * 0.45);
            put(f, SHEET_REF_H, 1.7 * r, cy - r * 0.42);
            pen.line(vec![[c[0] - r, cy], [c[0] + r, cy]], false, 0.25, TITLES);
        }
        None => put(detail, 3.0, 1.6 * r, cy),
    }
    let sc = super::scale_text(scale, units);
    let len = text_w(title, th).max(text_w(&sc, sh)) + 4.0;
    pen.text([x, cy + TITLE_LIFT], th, 0.0, title, TITLES);
    pen.line(vec![[x, cy], [x + len, cy]], false, 0.5, TITLES);
    pen.text([x, cy - TITLE_LIFT - sh], sh, 0.0, &sc, TITLES);
}

/// Finished floor levels of a plan relative to ±0.000, in a frame (GOST 21.501, GOST 21.101),
/// on the title line at the right edge of the view, or past the title when the view is narrow.
/// A typical floor plan lists the levels it stands for, one per line downwards; past
/// [`MARK_LINES`] the first ones, an ellipsis and the last. Returns the right end of the line.
pub(super) fn plan_level_mark(
    pen: &mut Pen,
    rect: [f64; 4],
    standard: &str,
    title: &str,
    zs: &[f64],
    units: LengthUnits,
) -> f64 {
    let (tx, cy) = title_line(rect);
    let after_title = if title.is_empty() {
        rect[0]
    } else {
        tx + text_w(title, TITLE_H) + MARK_GAP
    };
    if zs.is_empty() {
        return after_title.max(rect[0] + rect[2]);
    }
    let sep = super::data()["standards"][standard]["decimal"]
        .as_str()
        .unwrap_or(".")
        .to_string();
    let mut lines: Vec<String> = zs
        .iter()
        .map(|&z| super::annot::elev_text(z, &sep, units))
        .collect();
    if lines.len() > MARK_LINES {
        let last = lines.pop().unwrap_or_default();
        lines.truncate(MARK_LINES - 2);
        lines.push("\u{2026}".into());
        lines.push(last);
    }
    let (th, pad) = (TITLE_H, MARK_PAD);
    let w = lines.iter().map(|s| text_w(s, th)).fold(0.0, f64::max) + 2.0 * pad;
    let x = (rect[0] + rect[2] - w).max(after_title);
    let base = cy + TITLE_LIFT;
    let low = base - MARK_STEP * (lines.len() - 1) as f64;
    let (y0, y1) = (low - pad, base + th + pad);
    let frame = vec![[x, y0], [x + w, y0], [x + w, y1], [x, y1]];
    // the frame is title furniture under the view, past its crop; the values stay level marks
    pen.line(frame, true, 0.25, TITLES);
    for (k, s) in lines.iter().enumerate() {
        pen.text([x + pad, base - MARK_STEP * k as f64], th, 0.0, s, LEVELS);
    }
    x + w
}

/// What a plan shows beside its title: the floor levels it stands for and, on a typical
/// floor plan, the note that reads its room numbers back to every floor's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanMarks {
    pub levels: Vec<f64>,
    pub note: Option<String>,
    /// The north arrow, where the project's country asks for one.
    pub north: Option<super::North>,
}

/// The level mark of a plan and its room number note, under the title and the mark.
pub(super) fn plan_annotations(
    pen: &mut Pen,
    rect: [f64; 4],
    standard: &str,
    title: &str,
    pm: &PlanMarks,
    units: LengthUnits,
) {
    let right = plan_level_mark(pen, rect, standard, title, &pm.levels, units);
    if let Some(n) = &pm.north {
        let note = pm.note.as_ref().map_or(0.0, |s| title_line(rect).0 + text_w(s, SCALE_H));
        super::dset_country::draw_north(pen, right.max(note), rect[1], n);
    }
    let Some(note) = &pm.note else {
        return;
    };
    let (x, cy) = title_line(rect);
    let lines = pm.levels.len().clamp(1, MARK_LINES);
    let mark_low = cy + TITLE_LIFT - MARK_STEP * (lines - 1) as f64 - MARK_PAD;
    let scale_low = cy - TITLE_LIFT - SCALE_H;
    let y = scale_low.min(mark_low) - NOTE_GAP - SCALE_H;
    pen.text([x, y], SCALE_H, 0.0, note, TITLES);
}

/// Gap above a plan's room number note, mm.
const NOTE_GAP: f64 = 2.0;

/// Floor level lines a typical floor plan's mark shows at most.
pub(super) const MARK_LINES: usize = 6;
/// Level mark frame, mm: padding, line pitch, gap after the view title.
const MARK_PAD: f64 = 1.0;
const MARK_STEP: f64 = 5.0;
const MARK_GAP: f64 = 8.0;

/// Floor levels a plan of `level` marks: every level of a typical floor sheet (field
/// `dset_levels`) when the plan is one of them, else the level's own.
fn plan_marks(s: &SheetDef, level: i64, levels: &[(i64, String, f64)]) -> Vec<f64> {
    let z = |id: i64| levels.iter().find(|l| l.0 == id).map(|l| l.2);
    match typical_of(s, level) {
        Some(t) => t.into_iter().filter_map(z).collect(),
        None => z(level).into_iter().collect(),
    }
}

/// The levels of the typical floor sheet `s` when its plan of `level` is one of them.
pub(super) fn typical_of(s: &SheetDef, level: i64) -> Option<Vec<i64>> {
    let t: Vec<i64> = s
        .fields
        .get(ddc_model::DSET_LEVELS)
        .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect())
        .unwrap_or_default();
    (t.len() > 1 && t.contains(&level)).then_some(t)
}

/// Room numbers of a typical floor plan `d`: the part every floor shares and the note
/// (`Ok`), or, when the floors no longer number alike, blank numbers and a warning (`Err`;
/// regenerating the set splits such floors).
fn typical_room_numbers(
    m: &Model,
    v: &ViewportDef,
    typical: &[i64],
    levels: &[(i64, String, f64)],
    d: &mut PlanView,
    ctx: &Ctx,
) -> Result<Result<Option<String>, String>, SheetError> {
    use super::dset_rooms::{room_note, room_numbers, show_rooms, typical_rooms};
    let ViewRef::Plan { cut, .. } = v.view else {
        return Ok(Ok(None));
    };
    let mut floors = vec![];
    for &level in typical {
        let f = ViewportDef {
            view: ViewRef::Plan { level, cut },
            ..v.clone()
        };
        // the numbers need the labels of a floor, not its walls; a view range may add more
        floors.push(match m.plan_range_saved(level).map_err(me)? {
            Some(_) => room_numbers(&view_drawing(m, &f)?),
            None => room_numbers(&PlanView { prims: m.plan_tags(level).map_err(me)?, bbox: [0.0; 4], dims: None }),
        });
    }
    let refs: Vec<_> = floors.iter().collect();
    let name = |id: i64| {
        levels
            .iter()
            .find(|l| l.0 == id)
            .map_or("", |l| l.1.as_str())
    };
    match typical_rooms(&refs) {
        Some(s) => {
            show_rooms(d, &s.marks);
            let (a, b) = (typical[0], typical[typical.len() - 1]);
            Ok(Ok(room_note(ctx.text, &s, name(a), name(b))))
        }
        None => {
            let own = room_numbers(d);
            let blank = own.into_keys().map(|k| (k, String::new())).collect();
            show_rooms(d, &blank);
            Ok(Err((ctx.text)("dset.warn.typical_rooms")))
        }
    }
}

/// Viewport rectangle `rect` reaching down to the lowest mark of view `k`: the title goes
/// below everything the view draws (section heads beyond the dimension chains included).
pub(super) fn title_rect(marks: &[(Option<usize>, Mark)], k: usize, rect: [f64; 4]) -> [f64; 4] {
    let low = marks
        .iter()
        .filter(|(v, _)| *v == Some(k))
        .map(|(_, m)| super::dset::mark_box(m)[1])
        .fold(rect[1], f64::min);
    [rect[0], low, rect[2], rect[3] + rect[1] - low]
}

/// Area unit in the language of the sheet's words.
/// The project's logo for the title block; a stored picture that no longer decodes is skipped.
pub(super) fn project_logo(m: &Model) -> Option<crate::logo::Logo> {
    let bytes = m.project_logo().ok()??;
    crate::logo::Logo::from_png(&bytes).ok()
}

pub(super) fn area_unit(ctx: &Ctx) -> String {
    match ctx.units {
        LengthUnits::Imperial => super::SQ_FT.to_string(),
        LengthUnits::Metric => (ctx.text)("sheets.paper.area_unit"),
    }
}

/// The drawing area of a sheet, mm: inside the frame, the title block in its bottom-right
/// corner excluded.
pub(super) struct DrawArea {
    frame: [f64; 4],
    stamp: [f64; 4],
}

impl DrawArea {
    pub(super) fn of(standard: &str, w: f64, h: f64) -> Self {
        let d = data();
        let st = &d["standards"][standard];
        let fr = &st["frame"];
        let frame = [num(fr, "left"), num(fr, "bottom"), w - num(fr, "right"), h - num(fr, "top")];
        let (sw, sh) = (num(&st["stamp"], "w"), num(&st["stamp"], "h"));
        let stamp = [frame[2] - sw, frame[1], frame[2], frame[1] + sh];
        DrawArea { frame, stamp }
    }

    /// The area beside a stamp template instead of the profile's title block.
    fn own(mut self, t: Option<&StampTemplate>) -> Self {
        if let Some(t) = t {
            let f = self.frame;
            self.stamp = [f[2] - t.w, f[1], f[2], f[1] + t.h];
        }
        self
    }
}

/// Sheet values a stamp template may show beyond those of the sheet's profile: the sheet count,
/// the sheet number and the date of the latest revision, whatever the profile.
fn template_fields(
    m: &Model,
    s: &SheetDef,
    revs: &[ddc_model::Revision],
    ctx: &Ctx,
    f: &mut BTreeMap<String, String>,
) -> Result<(), SheetError> {
    let total = match ctx.index {
        Some((_, n)) => n,
        None => m.sheets().map_err(me)?.len(),
    };
    let date = revs.last().map(|r| r.date.clone()).unwrap_or_default();
    for (k, v) in [
        ("sheets", total.to_string()),
        ("identification", s.number.clone()),
        ("date", date.clone()),
        ("issue_date", date),
    ] {
        if !v.is_empty() {
            f.entry(k.to_string()).or_insert(v);
        }
    }
    Ok(())
}

/// The least shift, mm, that keeps the marks of viewport `k` (view, dimensions, tags, title)
/// inside the frame and clear of the title block; zero when they already are.
pub(super) fn keep_in_area(marks: &[(Option<usize>, Mark)], k: usize, a: &DrawArea) -> [f64; 2] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for (_, m) in marks.iter().filter(|(v, _)| *v == Some(k)) {
        let q = super::dset::mark_box(m);
        b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[2]), b[3].max(q[3])];
    }
    if !b.iter().all(|v| v.is_finite()) {
        return [0.0, 0.0];
    }
    let f = a.frame;
    // into the frame; a box larger than the frame keeps its left and top edges
    let into = |lo: f64, hi: f64, min: f64, max: f64, keep_hi: bool| {
        if hi - lo > max - min {
            if keep_hi { max - hi } else { min - lo }
        } else if lo < min {
            min - lo
        } else if hi > max {
            max - hi
        } else {
            0.0
        }
    };
    let mut dx = into(b[0], b[2], f[0], f[2], false);
    let mut dy = into(b[1], b[3], f[1], f[3], true);
    let s = a.stamp;
    let (x0, y0, x1, y1) = (b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy);
    if x1 > s[0] + 1e-9 && y0 < s[3] - 1e-9 && x0 < s[2] && y1 > s[1] {
        let up = s[3] - y0;
        let left = s[0] - x1;
        let up_ok = y1 + up <= f[3] + 1e-9;
        let left_ok = x0 + left >= f[0] - 1e-9;
        match (up_ok, left_ok) {
            (true, true) if up <= -left => dy += up,
            (_, true) => dx += left,
            _ => dy += up,
        }
    }
    [dx, dy]
}

/// Moves every mark of viewport `k` and its transform by `d`, mm.
pub(super) fn move_viewport(dr: &mut SheetDrawing, k: usize, d: [f64; 2]) {
    let mv = |p: &mut [f64; 2]| {
        p[0] += d[0];
        p[1] += d[1];
    };
    for (_, m) in dr.marks.iter_mut().filter(|(v, _)| *v == Some(k)) {
        match m {
            Mark::Line { pts, .. } => pts.iter_mut().for_each(mv),
            Mark::Arc { c, .. } => mv(c),
            Mark::Fill { rings, .. } => rings.iter_mut().flatten().for_each(mv),
            Mark::Text { pos, .. } => mv(pos),
        }
    }
    if let Some(t) = dr.transforms.get_mut(k) {
        mv(&mut t.0);
    }
    for l in dr.links.iter_mut().filter(|l| l.view == Some(k)) {
        l.rect[0] += d[0];
        l.rect[1] += d[1];
    }
}

/// Letter height and line step of the map data credit, mm.
const CREDIT_H: f64 = 2.0;
const CREDIT_STEP: f64 = 3.0;

/// The credit wrapped to the free width between frame and title block; `true`: that is too
/// narrow (a title block across the sheet), so the lines go above the block, frame to frame.
fn credit_lines(credit: &[String], frame_w: f64, stamp_w: f64) -> (Vec<String>, bool) {
    let beside = frame_w - stamp_w - 4.0;
    let above = beside < 60.0;
    let w = if above { frame_w - 4.0 } else { beside };
    (credit.iter().flat_map(|l| super::table::wrap(l, CREDIT_H, w)).collect(), above)
}

/// The whole model sheet `id`: viewports, captions, revisions, schedules, title-block auto fields.
pub fn compose_sheet(m: &Model, id: i64, ctx: &Ctx) -> Result<Composed, SheetError> {
    let _words = crate::words::in_sheet_language(m, id);
    let s = m.sheet(id).map_err(me)?;
    let mut vps = m.viewports(id).map_err(me)?;
    for (vid, v) in &mut vps {
        v.crop = placed_crop(m, Some(*vid), v)?;
    }
    let levels = m.level_list().map_err(me)?;
    let own;
    let refs = match ctx.refs {
        Some(r) => r,
        None => {
            own = match vps.is_empty() {
                true => SheetRefs::default(),
                false => SheetRefs::load(m)?,
            };
            &own
        }
    };
    let part_of = |vid: i64| refs.parts.iter().find(|p| p.viewport == vid);
    let mut views = vec![];
    let mut wholes: Vec<Option<PlanView>> = vec![];
    let mut notes = vec![];
    let mut warnings = vec![];
    let (mut empty, mut lost) = (vec![], vec![]);
    let (pens, gone) = super::sheet_pens(m, &s)?;
    if let Some(name) = gone {
        warnings.push(fill(ctx, "warn_pens", &name, 0));
    }
    let revs = m.sheet_revision_rows(id).map_err(me)?;
    let tpl = sheet_template(m, &s)?;
    if let (None, Some(n)) = (&tpl, s.fields.get(STAMP_TEMPLATE_FIELD)) {
        if !n.trim().is_empty() && !is_profile(n) {
            warnings.push((ctx.text)("sheets.stamp_tpl.missing").replace("{name}", n.trim()));
        }
    }
    let content = Content::of(&s);
    // the model is the same for every view of the sheet: counted once
    let cuts = vps.iter().any(|(_, v)| matches!(v.view, ViewRef::View(_) | ViewRef::View3d(_)));
    let heavy = if cuts { m.view_overload().map_err(me)? } else { 0 };
    for (vid, v) in &vps {
        if heavy > 0 && matches!(v.view, ViewRef::View(_) | ViewRef::View3d(_)) {
            warnings.push(fill(ctx, "warn_heavy", &v.title, heavy));
        }
        if let ViewRef::View3d(of) = &v.view {
            let only = super::assembly::sheet_elements(m, v.sheet)?;
            let n = m.view3d_simplified(*of, only.as_ref()).map_err(me)?;
            if n > 0 {
                warnings.push(fill(ctx, "warn_simpler", &v.title, n));
            }
        }
        let mut d = ddc_model::perf::timed("sheet.views", || view_drawing(m, v))?;
        // what a set sheet shows of the view; room numbers are read before, off the model's plan
        let rooms = content.as_ref().is_none_or(Content::shows_rooms);
        let typical = match v.view {
            ViewRef::Plan { level, .. } => typical_of(&s, level),
            ViewRef::View(_) | ViewRef::View3d(_) => None,
        };
        let note = match typical.filter(|_| rooms) {
            Some(t) => match typical_room_numbers(m, v, &t, &levels, &mut d, ctx)? {
                Ok(n) => n,
                Err(w) => {
                    warnings.push(w);
                    None
                }
            },
            None => None,
        };
        super::dset_area::localize_finish(&mut d, ctx.text);
        if let Some(c) = &content {
            super::dset_content::show(m, c, &v.view, v.crop, v.scale, &mut d, ctx.text, ctx.units)?;
        }
        wholes.push(match part_of(*vid) {
            Some(p) => {
                let past = annotation_crop(m, &v.view)? * v.scale / 1000.0;
                let part = ddc_model::view_parts::show(&d, &p.part().past(past));
                Some(std::mem::replace(&mut d, part))
            }
            None => None,
        });
        d.bbox = v.crop.unwrap_or_else(|| extent_with_pens(&d, v.scale, &s.standard, pens.as_ref()));
        views.push(d);
        notes.push(note);
    }
    let mut rects: Vec<[f64; 4]> = vps
        .iter()
        .zip(&views)
        .map(|((_, v), d)| rect_of(v, d.bbox))
        .collect();
    let mut fields = auto_fields(m, id, &s, &vps, ctx)?;
    if tpl.is_some() {
        template_fields(m, &s, &revs, ctx, &mut fields)?;
    }
    let spec = SheetSpec {
        paper: s.paper.clone(),
        landscape: s.landscape,
        standard: s.standard.clone(),
        pens: pens.as_ref(),
        fields,
        viewports: views
            .iter()
            .zip(&vps)
            .zip(&rects)
            .map(|((d, (_, v)), r)| Viewport {
                view: d,
                scale: v.scale,
                rect: Some(*r),
                title: String::new(),
            })
            .collect(),
        units: ctx.units,
        area_unit: Some(area_unit(ctx)),
        logo: project_logo(m),
        words: Some(ctx.text),
    };
    let of_building = of_building(&s);
    let site = if of_building { Some(m.site_elements().map_err(me)?) } else { None };
    let styles: Vec<Option<ViewStyle>> = vps
        .iter()
        .map(|(_, v)| -> Result<Option<ViewStyle>, ddc_model::Error> {
            let st = ViewStyle::of(m, &v.view)?.with_scale(v.scale);
            Ok(Some(match &site {
                Some(site) => st.of_building(site.clone()),
                None => st,
            }))
        })
        .collect::<Result<_, _>>()
        .map_err(me)?;
    let own_stamp = tpl.as_ref().map(|t| OwnStamp {
        template: t,
        revisions: &revs,
    });
    let mut dr = compose_stamped(&spec, &styles, own_stamp.as_ref())?;
    warnings.extend(super::family_sheet::redraw(&mut dr.marks, m, &s, ctx)?);
    let unbuilt = unbuilt_on(&vps, &views, ctx);
    warnings.extend(unbuilt.iter().map(|u| u.2.clone()));
    let mut placed = vec![];
    let mut moved = vec![];
    let north = match vps.iter().any(|v| matches!(v.1.view, ViewRef::Plan { .. })) {
        true => super::North::of(m, &s.standard, ctx, north_of_set(&s))?,
        false => None,
    };
    let details = m.viewport_details(id).map_err(me)?;
    let area = DrawArea::of(&s.standard, dr.width, dr.height).own(tpl.as_ref());
    for (k, ((vid, v), d)) in vps.iter().zip(&views).enumerate() {
        // marks go before cropping: whatever does not fit the viewport is clipped together with the view
        // an enlarged stair shows the section that cuts it
        let part = part_of(*vid);
        let through = match (&content, v.crop) {
            (Some(Content::Enlarged), Some(c)) => super::dset_content::sections_through_stairs(d, c, &refs.defs),
            (c, _) if c.as_ref().is_none_or(Content::marks_views) => refs.defs.clone(),
            _ => vec![],
        };
        let through = match part {
            Some(p) => through.into_iter().filter(|d| super::output::on_part(&d.1, p.part())).collect(),
            None => through,
        };
        let edge = part.map_or(rects[k], |p| super::output::part_rect(&dr, k, p, rects[k]));
        if !through.is_empty() {
            section_marks(
                &mut dr,
                k,
                v,
                &s.standard,
                pens.as_ref(),
                &through,
                &refs.placements,
                edge,
            )?;
        }
        if content.as_ref().is_none_or(|c| *c == Content::Floor) {
            let on = match v.view {
                ViewRef::Plan { level, .. } => typical_of(&s, level).unwrap_or_else(|| vec![level]),
                ViewRef::View(_) | ViewRef::View3d(_) => vec![],
            };
            super::dset_callout::draw(&mut dr, k, id, v, &on, &refs.callouts, rects[k]);
        }
        let areas = d.prims.iter().any(|p| matches!(p, ddc_model::ViewPrim::AreaFill { .. }));
        match part {
            Some(p) => {
                p.clip(&mut dr, k, rects[k], annotation_crop(m, &v.view)?, areas);
                p.match_lines(&mut dr, k, rects[k], ctx);
            }
            None if v.crop.is_some() => {
                dr.clip_view(k, rects[k], annotation_crop(m, &v.view)?, areas);
            }
            None => {}
        }
        let below = title_rect(&dr.marks, k, rects[k]);
        let mut pen = Pen {
            out: &mut dr.marks,
            vp: Some(k),
        };
        let detail = details
            .iter()
            .find(|x| x.0 == *vid)
            .map_or("", |x| x.1.as_str());
        let origin = refs.origins.get(vid);
        view_title(&mut pen, below, detail, origin.map(|o| o.1.as_str()), &v.title, v.scale, ctx.units);
        if let Some((sheet, _)) = origin.filter(|_| !v.title.is_empty()) {
            let (x, cy) = title_line(below);
            let r = BUBBLE_R;
            dr.links.push(super::SheetLink {
                view: Some(k),
                rect: [x - 2.0 - 2.0 * r, cy - r, 2.0 * r, 2.0 * r],
                sheet: *sheet,
                viewport: None,
            });
        }
        let mut pen = Pen {
            out: &mut dr.marks,
            vp: Some(k),
        };
        if let ViewRef::Plan { level, .. } = v.view {
            let pm = PlanMarks {
                levels: plan_marks(&s, level, &levels),
                note: notes[k].clone(),
                north: north.clone(),
            };
            plan_annotations(&mut pen, below, &s.standard, &v.title, &pm, ctx.units);
        }
        if let (Some(p), Some(w)) = (part, &wholes[k]) {
            p.key(&mut dr, k, below, w);
        }
        let shift = keep_in_area(&dr.marks, k, &area);
        if shift != [0.0, 0.0] {
            move_viewport(&mut dr, k, shift);
            rects[k][0] += shift[0];
            rects[k][1] += shift[1];
            moved.push((*vid, v.center, shift));
        }
        let of_paper = |w: f64, h: f64| DrawArea::of(&s.standard, w, h).own(tpl.as_ref());
        // the revision table stands on the title block and takes its share of the height
        let over = if revs.is_empty() { 0.0 } else { (revs.len() + 2) as f64 * REV_ROW };
        if let Some(w) = off_frame(&dr, k, v, rects[k], &s, &of_paper, over, ctx) {
            warnings.push(w);
        }
        let b = d.bbox;
        placed.push(Placed {
            kind: PlacedKind::Viewport(*vid),
            rect: rects[k],
            model_c: [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0],
            scale: v.scale,
        });
    }
    let d = data();
    let st = &d["standards"][s.standard.as_str()];
    let fr = &st["frame"];
    // a schedule does not overlap the title block and the revision table above it
    let (frame_left, frame_bottom) = (num(fr, "left"), num(fr, "bottom"));
    let right = dr.width - num(fr, "right");
    let (sw, sh) = match &tpl {
        Some(t) => (t.w, t.h),
        None => (num(&st["stamp"], "w"), num(&st["stamp"], "h")),
    };
    let stamp_top = frame_bottom + sh;
    let mut room_top = stamp_top;
    let mut stamp_left = right - sw;
    // a template with revision rows shows them itself
    let rows_in_stamp = tpl.as_ref().is_some_and(|t| {
        t.cells
            .iter()
            .any(|c| matches!(c.source, CellSource::Revisions(_)))
    });
    if !revs.is_empty() && !rows_in_stamp {
        let t = Table {
            title: (ctx.text)("sheets.paper.revisions"),
            header: ["rev_mark", "rev_date", "rev_desc", "rev_by"]
                .map(|k| (ctx.text)(&format!("sheets.paper.{k}")))
                .to_vec(),
            rows: revs
                .iter()
                .map(|r| {
                    vec![
                        r.mark.clone(),
                        r.date.clone(),
                        r.description.clone(),
                        r.author.clone(),
                    ]
                })
                .collect(),
            swatches: vec![],
        };
        let base = stamp_top + 2.0;
        let max_h = dr.height - num(fr, "top") - base;
        let l = Layout::new(&t, &t.title, 2.5, right - frame_left, max_h);
        // not all revisions fit the frame: the latest stay, the rest are reported in a message
        let mut used = l.head_h();
        let mut start = t.rows.len();
        while start > 0 && used + l.heights[start - 1] <= max_h {
            used += l.heights[start - 1];
            start -= 1;
        }
        if start > 0 {
            warnings.push(fill(ctx, "warn_revisions", "", start));
        }
        if l.clipped > 0 {
            warnings.push(fill(ctx, "warn_clipped", &t.title, l.clipped));
        }
        room_top = base + used;
        let tw = l.width();
        stamp_left = stamp_left.min(right - tw);
        let mut pen = Pen {
            out: &mut dr.marks,
            vp: None,
        };
        let all = start..t.rows.len();
        l.part(&mut pen, [right - tw, room_top], &[], all, &t.title, STAMP);
    }
    // data from open maps is printed with its source and licence
    let credit = crate::site::web::attribution_lines(m);
    if !credit.is_empty() {
        let (lines, above) = credit_lines(&credit, right - frame_left, sw);
        let base = if above { room_top } else { frame_bottom };
        let mut pen = Pen { out: &mut dr.marks, vp: None };
        for (i, l) in lines.iter().rev().enumerate() {
            pen.text([frame_left + 2.0, base + 1.5 + CREDIT_STEP * i as f64], CREDIT_H, 0.0, l, TITLES);
        }
        if above {
            room_top += 1.5 + CREDIT_STEP * lines.len() as f64;
        }
    }
    let room = Room {
        left: 0.0,
        top: dr.height,
        right,
        bottom: frame_bottom,
        stamp: [stamp_left, room_top],
    };
    // frames may share room (a detail in an empty part of a plan); only drawn content is remarked on
    if let Some((a, b)) = drawn_over(&dr.marks) {
        // an untitled view is named by its number on the sheet
        let name = |k: usize| vps.get(k).map(|v| v.1.title.trim()).filter(|t| !t.is_empty()).map_or_else(|| (k + 1).to_string(), str::to_string);
        warnings.push(fill(ctx, "warn_overlap", &format!("{} / {}", name(a), name(b)), 0));
    }
    let mut places = vec![];
    for (pid, p) in m.schedule_places(id).map_err(me)? {
        places.push((pid, p, m.schedule_split(pid).map_err(me)?));
    }
    let of_set = s.fields.contains_key(ddc_model::DSET_FIELD);
    if vps.is_empty() && s.fields.get(ddc_model::DSET_FIELD).is_some_and(|k| k == "cover") {
        let tops: Vec<f64> = places.iter().map(|p| p.1.pos.1).collect();
        let reg = super::dset::Region::of(&s.standard, &s.paper)?;
        super::dset_cover::draw(m, &mut dr.marks, &reg, &s.name, &tops, ctx.text)?;
    }
    // the tables of a set drawn so far: where each was put, and its rectangle
    let mut drawn_at: Vec<((f64, f64), [f64; 4])> = vec![];
    for (n, (pid, p, sp)) in places.iter().enumerate() {
        let pid = *pid;
        // «doors@0-24»: rows 0..24 of the doors schedule, a part split across sheets
        let (key, rows) = super::dset::page_key(&p.schedule);
        if key == OPENING_TYPES {
            let mut pen = Pen {
                out: &mut dr.marks,
                vp: None,
            };
            let at = [p.pos.0, p.pos.1];
            let (rect, hidden) = super::dset_blocks::draw_opening_types(m, &mut pen, at, rows, &room, ctx)?;
            if hidden > 0 {
                warnings.push(fill(ctx, "warn_hidden", &(ctx.text)("dset.sheet.openings"), hidden));
            }
            placed.push(Placed {
                kind: PlacedKind::Schedule(pid),
                rect,
                model_c: [0.0, 0.0],
                scale: 1.0,
            });
            continue;
        }
        let (key, total) = match key.strip_suffix(TOTAL) {
            Some(k) => (k, true),
            None => (key, false),
        };
        let t = match builtin_table(m, key, &s, &vps, ctx)? {
            Some(t) => Some(t),
            None => (ctx.schedules)(key),
        };
        // a sheet without a revision yet is whole, every other table without a row is not
        let revisions = key.starts_with("rev");
        let bare = t.as_ref().is_some_and(|t| t.rows.is_empty()) && !revisions;
        let unknown = t.is_none() && !revisions;
        let t = match t {
            Some(t) if total => Some(super::dset_blocks::with_total(m, key, t, ctx)?),
            t => t.map(|t| super::dset_blocks::without_total(t, ctx)),
        }
        .map(|t| super::dset::page_table(t, rows, ctx.text))
        .unwrap_or_else(|| Table {
            title: p.schedule.clone(),
            header: vec![],
            rows: vec![vec![(ctx.text)("sheets.paper.no_data")]],
            swatches: vec![],
        });
        if bare {
            empty.push(t.title.clone());
        }
        if unknown {
            lost.push(t.title.clone());
        }
        let own = match of_set {
            true => beside(&places, n, &t, &room),
            false => None,
        };
        let (room, max_h) = own.unwrap_or((room, sp.max_h));
        // a table over this one that has grown moves it down
        let over = drawn_at.iter().filter(|(q, r)| of_set && q.1 > p.pos.1 + 1.0 && (q.0 - p.pos.0).abs() < 1.0 && r[1] - TABLE_CLEAR < p.pos.1);
        let top = over.map(|(_, r)| r[1] - TABLE_CLEAR).fold(p.pos.1, f64::min);
        let from = dr.marks.len();
        let mut pen = Pen {
            out: &mut dr.marks,
            vp: None,
        };
        let drawn = draw_split(
            &mut pen,
            [p.pos.0, top],
            &t,
            2.5,
            SCHED,
            max_h,
            sp.gap,
            &room,
            ctx.text,
        );
        drawn_at.push((p.pos, drawn.rect));
        if let Some(list) = listed_sheets(m, key)? {
            let list: Vec<(i64, String)> = list.into_iter().map(|s| (s.0, s.1.number)).collect();
            super::links::list_rows(&mut dr, from, &list);
        }
        if drawn.hidden > 0 {
            warnings.push(fill(ctx, "warn_hidden", &t.title, drawn.hidden));
        }
        if drawn.clipped > 0 {
            warnings.push(fill(ctx, "warn_clipped", &t.title, drawn.clipped));
        }
        placed.push(Placed {
            kind: PlacedKind::Schedule(pid),
            rect: drawn.rect,
            model_c: [0.0, 0.0],
            scale: 1.0,
        });
    }
    for lp in m.legend_places(id).map_err(me)? {
        let view = m.legend_view(lp.legend).map_err(me)?;
        let scale = m.anno_scale(AnnoView::Legend(lp.legend)).map_err(me)?;
        let mut pen = Pen {
            out: &mut dr.marks,
            vp: None,
        };
        super::anno::draw_view(
            &mut pen,
            &view,
            lp.pos,
            scale,
            &super::anno::anno_fmt(&s.standard, Some(ctx.text)).in_units(ctx.units),
        );
        let (b, k) = (view.bbox, 1000.0 / scale);
        placed.push(Placed {
            kind: PlacedKind::Legend(lp.id),
            rect: [
                lp.pos.0 + b[0] * k,
                lp.pos.1 + b[1] * k,
                (b[2] - b[0]) * k,
                (b[3] - b[1]) * k,
            ],
            model_c: [0.0, 0.0],
            scale: 1.0,
        });
    }
    let (unfilled, blank) = super::unfilled::of(&dr, empty, lost, ctx.text);
    Ok(Composed {
        unbuilt,
        drawing: dr,
        placed,
        warnings,
        unfilled,
        blank,
        moved,
    })
}

/// Plan and view scale denominators a view can be drawn at, finest first.
const FITS: [f64; 13] = [20.0, 25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0, 500.0, 1000.0, 2000.0];

/// Height taken by one row of the revision table, mm (rounded up).
const REV_ROW: f64 = 8.0;
/// A proposed scale or paper keeps this much to spare, mm: the estimate is not a composition.
const SPARE: f64 = 2.0;

/// The warning for view `k` when the frame cuts it or the title block covers it: the largest scale that
/// holds it on this paper and the smallest paper that holds it at this scale, if any does.
#[allow(clippy::too_many_arguments)]
fn off_frame(
    dr: &SheetDrawing,
    k: usize,
    v: &ViewportDef,
    rect: [f64; 4],
    s: &SheetDef,
    area: &dyn Fn(f64, f64) -> DrawArea,
    over: f64,
    ctx: &Ctx,
) -> Option<String> {
    let here = area(dr.width, dr.height);
    let (f, mut st) = (here.frame, here.stamp);
    st[3] += over;
    let off = |q: [f64; 4]| q[0] < f[0] - 1.0 || q[1] < f[1] - 1.0 || q[2] > f[2] + 1.0 || q[3] > f[3] + 1.0;
    let under = |q: [f64; 4]| q[2] > st[0] + 1.0 && q[1] < st[3] - 1.0 && q[0] < st[2] - 1.0 && q[3] > st[1] + 1.0;
    let boxes: Vec<[f64; 4]> = dr.marks.iter().filter(|m| m.0 == Some(k)).map(|m| super::dset::mark_box(&m.1)).collect();
    if !boxes.iter().any(|&q| off(q) || under(q)) {
        return None;
    }
    let b = boxes.into_iter().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    // the building shrinks with the scale, the marks around it keep their size
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    // a view that would fit the empty frame was pushed out of it, or is covered, by the title block
    let framed = bw > f[2] - f[0] + 1.0 || bh > f[3] - f[1] + 1.0;
    let at = |d: f64| {
        let k = v.scale / d;
        ((bw - rect[2]).max(0.0) + rect[2] * k, (bh - rect[3]).max(0.0) + rect[3] * k)
    };
    // in the frame, and beside the title block or above it: where the view is then moved to
    let holds = |(w, h): (f64, f64), (pw, ph): (f64, f64)| {
        let a = area(pw, ph);
        let (w, h) = (w + SPARE, h + SPARE);
        w <= a.frame[2] - a.frame[0]
            && h <= a.frame[3] - a.frame[1]
            && (w <= a.stamp[0] - a.frame[0] || h <= a.frame[3] - a.stamp[3] - over)
    };
    let scale = FITS.iter().copied().find(|&d| d > v.scale && holds(at(d), (dr.width, dr.height)));
    let family = |p: &str| p.chars().take_while(char::is_ascii_alphabetic).collect::<String>();
    let paper = super::papers()
        .into_iter()
        .filter(|p| *p != s.paper && family(p) == family(&s.paper))
        .filter_map(|p| super::paper_size(&p, s.landscape).ok().map(|z| (p, z)))
        .filter(|(_, z)| z.0 * z.1 > dr.width * dr.height && holds(at(v.scale), *z))
        .min_by(|a, b| (a.1 .0 * a.1 .1).total_cmp(&(b.1 .0 * b.1 .1)))
        .map(|p| p.0);
    let fits: Vec<String> = scale.map(|d| format!("1:{d:.0}")).into_iter().chain(paper).collect();
    let key = match (framed, fits.is_empty()) {
        (true, false) => "sheets.paper.warn_off_frame",
        (true, true) => "sheets.paper.warn_off_frame_none",
        (false, false) => "sheets.paper.warn_off_stamp",
        (false, true) => "sheets.paper.warn_off_stamp_none",
    };
    Some(
        (ctx.text)(key)
            .replace("{title}", &v.title)
            .replace("{scale}", &format!("{:.0}", v.scale))
            .replace("{paper}", &s.paper)
            .replace("{fit}", &fits.join(", ")),
    )
}

/// Space kept between two tables of a set when one has outgrown its place, mm.
const TABLE_CLEAR: f64 = 2.0;

/// A table of a set that has outgrown its place (a longer room name, a row more) stays off its
/// neighbours: its room ends at the one beside it, so its text wraps, and it grows down as far as
/// the tables below can give way. None: a table without a place of its own height.
fn beside(
    places: &[(i64, ddc_model::SchedulePlace, ddc_model::ScheduleSplit)],
    n: usize,
    t: &Table,
    room: &Room,
) -> Option<(Room, f64)> {
    let (_, p, sp) = &places[n];
    if sp.max_h <= 0.0 {
        return None;
    }
    let low = |y: f64, h: f64| if h > 0.0 { y - h } else { f64::NEG_INFINITY };
    let others = || places.iter().enumerate().filter(move |o| o.0 != n).map(|o| o.1);
    let next = others()
        .filter(|(_, o, s)| o.pos.0 > p.pos.0 + 1.0 && o.pos.1 > low(p.pos.1, sp.max_h) && low(o.pos.1, s.max_h) < p.pos.1)
        .map(|(_, o, _)| o.pos.0 - TABLE_CLEAR)
        .fold(room.right, f64::min);
    let free = p.pos.0 + Layout::new(t, &t.title, 2.5, room.right - p.pos.0, 1e6).width();
    // as wide as it was meant to be it keeps the whole sheet for its columns
    let own = if free <= next { *room } else { Room { right: next, ..*room } };
    let edge = free.min(next);
    let below: Vec<_> = others().filter(|(_, o, _)| o.pos.1 < p.pos.1 - 1.0 && o.pos.0 < edge && o.pos.0 > p.pos.0 - 1.0).collect();
    let floor = if edge > room.stamp[0] { room.stamp[1] } else { room.bottom };
    let kept: f64 = below.iter().map(|(_, _, s)| s.max_h + 2.0 * TABLE_CLEAR).sum();
    let fall = if below.iter().all(|(_, o, s)| (o.pos.0 - p.pos.0).abs() < 1.0 && s.max_h > 0.0) {
        p.pos.1 - floor - kept
    } else {
        below.iter().map(|(_, o, _)| p.pos.1 - o.pos.1 - TABLE_CLEAR).fold(f64::INFINITY, f64::min)
    };
    Some((own, fall.max(sp.max_h)))
}

/// Build message from the catalog: `{title}` — the table, `{n}` — how many rows.
fn fill(ctx: &Ctx, key: &str, title: &str, n: usize) -> String {
    (ctx.text)(&format!("sheets.paper.{key}"))
        .replace("{title}", title)
        .replace("{n}", &n.to_string())
}

/// The first two viewports whose lines or texts share several square millimetres of paper.
fn drawn_over(marks: &[(Option<usize>, Mark)]) -> Option<(usize, usize)> {
    /// Fewer shared cells than this are a touch, not a clash.
    const CLASH: usize = 4;
    let mut owner: std::collections::HashMap<(i32, i32), usize> = Default::default();
    let mut shared: std::collections::HashMap<(usize, usize), std::collections::HashSet<(i32, i32)>> = Default::default();
    let mut found = None;
    for (vp, mark) in marks {
        let Some(vp) = *vp else { continue };
        let mut at = |p: [f64; 2]| {
            let cell = (p[0].floor() as i32, p[1].floor() as i32);
            let first = *owner.entry(cell).or_insert(vp);
            if first != vp {
                let cells = shared.entry((first, vp)).or_default();
                cells.insert(cell);
                if cells.len() >= CLASH {
                    found.get_or_insert((first, vp));
                }
            }
        };
        let mut along = |pts: &[[f64; 2]], closed: bool| {
            let back = pts.first().filter(|_| closed);
            for (a, b) in pts.iter().zip(pts.iter().skip(1).chain(back)) {
                // a sheet is at most a few metres: longer is off it
                let n = ((b[0] - a[0]).hypot(b[1] - a[1]) * 2.0).ceil().clamp(1.0, 8000.0);
                for k in 0..=n as u32 {
                    let t = f64::from(k) / n;
                    at([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                }
            }
        };
        match mark {
            Mark::Line { pts, closed, .. } => along(pts, *closed),
            Mark::Arc { .. } => along(&mark.stroke_points(0.1), false),
            Mark::Fill { rings, .. } => rings.iter().for_each(|r| along(r, true)),
            Mark::Text { pos, h, rot, s, .. } => {
                let c = super::dset::text_corners(*pos, *h, *rot, s);
                along(&c, true);
                along(&[c[0], c[2]], false);
                along(&[c[1], c[3]], false);
            }
        }
        if found.is_some() {
            break;
        }
    }
    found
}

/// Lower limit of line weight when fitting to a smaller format, mm.
const MIN_PRINT_WEIGHT: f64 = 0.1;

impl SheetDrawing {
    /// Fit the sheet into a `w`×`h` mm format: coordinates, weights and text heights share one factor.
    pub fn fit_to(&mut self, w: f64, h: f64) {
        let f = (w / self.width).min(h / self.height);
        let (dx, dy) = ((w - self.width * f) / 2.0, (h - self.height * f) / 2.0);
        let tf = |p: &mut [f64; 2]| *p = [p[0] * f + dx, p[1] * f + dy];
        for (_, m) in &mut self.marks {
            match m {
                Mark::Line { pts, weight, .. } => {
                    pts.iter_mut().for_each(tf);
                    // reduced print: a line thinner than MIN_PRINT_WEIGHT does not print
                    *weight = (*weight * f).max(weight.min(MIN_PRINT_WEIGHT));
                }
                Mark::Arc { c, r, weight, .. } => {
                    tf(c);
                    *r *= f;
                    *weight = (*weight * f).max(weight.min(MIN_PRINT_WEIGHT));
                }
                Mark::Text { pos, h, .. } => {
                    tf(pos);
                    *h *= f;
                }
                Mark::Fill { rings, .. } => rings.iter_mut().flatten().for_each(tf),
            }
        }
        for t in &mut self.transforms {
            tf(&mut t.0);
            t.2 /= f;
        }
        for l in &mut self.links {
            l.rect = [l.rect[0] * f + dx, l.rect[1] * f + dy, l.rect[2] * f, l.rect[3] * f];
        }
        if let Some(lg) = &mut self.logo {
            let mut o = [lg.rect[0], lg.rect[1]];
            tf(&mut o);
            lg.rect = [o[0], o[1], lg.rect[2] * f, lg.rect[3] * f];
        }
        (self.width, self.height) = (w, h);
    }
}

/// A sheet for printing with build messages: if another format is given, the drawing is fitted to it
/// and `placed` stays in sheet coordinates.
pub fn print_composed(m: &Model, id: i64, ctx: &Ctx) -> Result<Composed, SheetError> {
    let mut c = compose_sheet(m, id, ctx)?;
    if let Some((p, landscape)) = ctx.paper {
        let (w, h) = super::paper_size(p, landscape)?;
        c.drawing.fit_to(w, h);
    }
    Ok(c)
}

/// A sheet for printing: build and, if another format is given, fitting to it.
pub fn print_sheet(m: &Model, id: i64, ctx: &Ctx) -> Result<SheetDrawing, SheetError> {
    Ok(print_composed(m, id, ctx)?.drawing)
}

/// Sheets in the order given → one multi-page PDF (a page per sheet). "Sheet N of M" is the sheet's
/// place in the project; the sheets of a saved set, asked for as that set, are numbered within it.
/// Interactive printing goes through `PdfBook` to a file; here it is the same path into memory.
pub fn export_sheets_pdf(m: &Model, ids: &[i64], ctx: &Ctx) -> Result<Vec<u8>, SheetError> {
    if ids.is_empty() {
        return err("no sheets to print");
    }
    let refs = SheetRefs::load(m)?;
    let bad = |e: pdf::PdfError| SheetError(e.to_string());
    let mut book = pdf::PdfBook::new(Vec::new()).map_err(bad)?;
    let pi = m.project_info().unwrap_or_default();
    let title = pi.name.clone();
    book.set_info(if title.trim().is_empty() { "Sheets" } else { title.trim() }, pdf::PRODUCER);
    book.set_credit(&pi.author, &pi.issue_date);
    let mut index = super::SetIndex::of(m, ids)?;
    let all = m.sheets().map_err(me)?;
    // one sheet is "printed alone" even when a set holds only it: it keeps its number
    let set = ids.len() > 1 && m.sheet_sets().map_err(me)?.iter().any(|s| s.2 == ids);
    for (k, id) in ids.iter().enumerate() {
        let at = all.iter().position(|s| s.0 == *id).filter(|_| !set);
        let c = Ctx {
            index: Some(at.map_or((k + 1, ids.len()), |at| (at + 1, all.len()))),
            refs: Some(&refs),
            ..*ctx
        };
        let (page, links) = printed(m, *id, &c)?;
        index.add_page(&mut book, *id, &page, &links).map_err(bad)?;
    }
    index.finish(&mut book);
    book.finish().map_err(bad)
}

/// Name of the PDF layer of open markups.
pub const MARKUP_LAYER: &str = "Markups";

/// Sheet `id` as a PDF page, fitted to the paper of `ctx`, with its open markups on their own
/// layer (resolved and closed ones are left out).
pub fn print_page(m: &Model, id: i64, ctx: &Ctx) -> Result<pdf::Sheet, SheetError> {
    Ok(printed(m, id, ctx)?.0)
}

/// [`print_page`] and the references of the sheet.
fn printed(m: &Model, id: i64, ctx: &Ctx) -> Result<(pdf::Sheet, Vec<super::SheetLink>), SheetError> {
    let mut d = compose_sheet(m, id, ctx)?.drawing;
    let (w0, h0) = (d.width, d.height);
    if let Some((p, landscape)) = ctx.paper {
        let (w, h) = super::paper_size(p, landscape)?;
        d.fit_to(w, h);
    }
    let mut page = d.to_pdf_sheet();
    markup_overlay(m, id, (w0, h0), (page.width_mm, page.height_mm), ctx.units)?.add_to(&mut page);
    Ok((page, d.links))
}

/// Open markups of a sheet, ready for a page: drawn by a worker that has no model.
#[derive(Clone, Debug, Default)]
pub struct MarkupOverlay(Vec<pdf::Item>);

impl MarkupOverlay {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Puts the markups on their own layer of `page`.
    pub fn add_to(&self, page: &mut pdf::Sheet) {
        if self.0.is_empty() {
            return;
        }
        let li = page.layers.len();
        page.layers.push(pdf::SheetLayer { name: MARKUP_LAYER.into(), visible: true });
        for it in &self.0 {
            let mut it = it.clone();
            *it.layer_mut() = li;
            page.items.push(it);
        }
    }
}

/// Size of sheet `id` before any fitting, mm.
pub fn sheet_size(m: &Model, id: i64) -> Result<(f64, f64), SheetError> {
    let s = m.sheet(id).map_err(me)?;
    super::paper_size(&s.paper, s.landscape)
}

/// Open markups of sheet `id` for a page of `page` mm; `sheet` is the sheet before fitting,
/// so the shapes move and scale with the drawing. Lengths over a view are written in `units`.
pub fn markup_overlay(
    m: &Model,
    id: i64,
    sheet: (f64, f64),
    page: (f64, f64),
    units: super::LengthUnits,
) -> Result<MarkupOverlay, SheetError> {
    let (w0, h0) = sheet;
    let q = ddc_model::MarkupQuery { space: Some(ddc_model::MarkupSpace::Sheet(id)), ..Default::default() };
    let rows: Vec<_> = m
        .markup_find(&q)
        .map_err(me)?
        .into_iter()
        .filter(|r| !matches!(r.status.as_str(), "resolved" | "closed"))
        .collect();
    let mut items = vec![];
    if rows.is_empty() || w0 <= 0.0 || h0 <= 0.0 {
        return Ok(MarkupOverlay(items));
    }
    let f = (page.0 / w0).min(page.1 / h0);
    let (dx, dy) = ((page.0 - w0 * f) / 2.0, (page.1 - h0 * f) / 2.0);
    let tf = |p: [f64; 2]| [p[0] * f + dx, p[1] * f + dy];
    let layer = 0;
    for r in &rows {
        let mk = &r.markup;
        for s in mk.strokes() {
            items.push(pdf::Item::Polyline {
                pts: s.pts.iter().map(|p| tf(*p)).collect(),
                closed: s.closed,
                weight_mm: 0.35,
                rgb: mk.rgb,
                layer,
            });
        }
        // bare paper is measured in millimetres
        let label = mk.label(|v| mk.real_unit().map_or_else(|| format!("{v:.1}"), |k| super::format_length(v * k, units)));
        if label.is_empty() {
            continue;
        }
        let p = |i: usize| [mk.pts[i][0], mk.pts[i][1]];
        let (pos, h) = match mk.kind {
            ddc_model::MarkupKind::Text => (p(0), mk.size),
            ddc_model::MarkupKind::Stamp => {
                let (w, _) = ddc_model::markup::stamp_box(&label, mk.size);
                ([p(0)[0] - w / 2.0 + mk.size / 2.0, p(0)[1] - mk.size * 0.35], mk.size)
            }
            ddc_model::MarkupKind::DimCheck => {
                let (a, b) = (p(0), p(1));
                ([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0 + mk.size * 0.3], mk.size * 0.5)
            }
            // beside the tail of an arrow, the first point of a cloud, the end of a stroke
            ddc_model::MarkupKind::Arrow | ddc_model::MarkupKind::Cloud => (p(0), mk.size * 0.5),
            ddc_model::MarkupKind::Freehand => (p(mk.pts.len() - 1), mk.size * 0.5),
        };
        items.push(pdf::Item::Text {
            pos: tf(pos),
            height_mm: h * f,
            rotation: 0.0,
            string: label,
            rgb: mk.rgb,
            layer,
        });
    }
    Ok(MarkupOverlay(items))
}

/// Pages → PDF bytes.
pub fn to_pdf(pages: &[pdf::Sheet]) -> Result<Vec<u8>, SheetError> {
    pdf::export_pdf(pages).map_err(|e| SheetError(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::import::PdfFile;
    use crate::ru_fixtures::ru;
    use crate::sheets::tests_output::ru_text;
    use ddc_model::{
        AnnoShape, CatGfx, GfxOverride, LayerSpec, Leader, LegendRow, LegendSwatch, OpeningSpec,
        RegionFill, Revision, SchedulePlace, SectionSpec, SpotKind, Swing, TextNote, ViewKey,
        ViewKind, WallSpec, DEFAULT_CUT, PAPERS,
    };

    fn house() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "Concrete".into(),
                    thickness: 0.25,
                }],
            )
            .unwrap();
        let c = [(0.0, 0.0), (8.0, 0.0), (8.0, 5.0), (0.0, 5.0)];
        let specs: Vec<WallSpec> = (0..4)
            .map(|k| WallSpec {
                a: c[k],
                b: c[(k + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            })
            .collect();
        let ids = m.add_walls(&specs).unwrap();
        m.add_opening_with(
            ids[0],
            &OpeningSpec {
                along: 2.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
            Swing::default(),
        )
        .unwrap();
        let sec = m
            .add_view_def(&SectionSpec {
                kind: ViewKind::Section,
                name: "1-1".into(),
                a: (4.0, -1.0),
                b: (4.0, 6.0),
                depth: 10.0,
                far_clip: false,
                steps: vec![],
            })
            .unwrap();
        (m, lv, sec)
    }

    fn doors(key: &str) -> Option<Table> {
        (key == "doors").then(|| Table {
            title: ru("doors_schedule").into(),
            header: vec!["№".into(), ru("width_mm").into()],
            rows: vec![vec!["1".into(), "900".into()]],
            swatches: vec![],
        })
    }

    fn ctx(f: &dyn Fn(&str) -> Option<Table>) -> Ctx<'_> {
        Ctx {
            units: LengthUnits::Metric,
            schedules: f,
            index: None,
            paper: None,
            text: &ru_text,
            refs: None,
        }
    }

    fn vp(sheet: i64, view: ViewRef, scale: f64, center: (f64, f64)) -> ViewportDef {
        ViewportDef {
            sheet,
            view,
            scale,
            center,
            crop: None,
            title: ru("plan_floor1").into(),
        }
    }

    #[test]
    fn views_drawn_over_each_other_are_remarked_on_once_and_apart_ones_are_not() {
        let (mut m, lv, _) = house();
        let plan = ViewRef::Plan { level: lv, cut: DEFAULT_CUT };
        let none: &dyn Fn(&str) -> Option<Table> = &|_| None;
        let both = format!("{0} / {0}", ru("plan_floor1"));
        let mut remarks = |number: &str, second: (f64, f64)| {
            let a = m.add_sheet(&SheetDef::new(number, ru("plan_cap"))).unwrap();
            m.add_viewport(&vp(a, plan, 200.0, (110.0, 170.0))).unwrap();
            m.add_viewport(&vp(a, plan, 200.0, second)).unwrap();
            let c = compose_sheet(&m, a, &ctx(none)).unwrap();
            c.warnings.iter().filter(|w| w.contains(&both)).count()
        };
        assert_eq!(remarks("A-1", (111.0, 170.0)), 1);
        assert_eq!(remarks("A-2", (290.0, 170.0)), 0);
    }

    /// A plan placed over the title block is moved so the view, its dimension chains and title
    /// stay inside the frame and clear of the title block.
    #[test]
    fn viewport_and_its_dimensions_stay_off_the_title_block() {
        let (mut m, lv, _) = house();
        let sd = SheetDef::new("A-101", ru("plan_cap"));
        let std = sd.standard.clone();
        let a = m.add_sheet(&sd).unwrap();
        let none: &dyn Fn(&str) -> Option<Table> = &|_| None;
        let empty = compose_sheet(&m, a, &ctx(none)).unwrap().drawing;
        let area = DrawArea::of(&std, empty.width, empty.height);
        let st = area.stamp;
        let plan = ViewRef::Plan { level: lv, cut: DEFAULT_CUT };
        let c = ((st[0] + st[2]) / 2.0, (st[1] + st[3]) / 2.0);
        m.add_viewport(&vp(a, plan, 50.0, c)).unwrap();
        let d = compose_sheet(&m, a, &ctx(none)).unwrap().drawing;
        let dims = d.marks.iter().filter(|(v, mk)| {
            *v == Some(0) && matches!(mk, Mark::Line { layer, .. } if *layer == super::super::DIMS)
        });
        assert!(dims.count() > 0, "the plan has dimension chains");
        let f = area.frame;
        for (_, mk) in d.marks.iter().filter(|(v, _)| *v == Some(0)) {
            let b = super::super::dset::mark_box(mk);
            let inside = b[0] >= f[0] - 1e-6 && b[1] >= f[1] - 1e-6 && b[2] <= f[2] + 1e-6 && b[3] <= f[3] + 1e-6;
            let on_stamp = b[2] > st[0] + 1e-6 && b[1] < st[3] - 1e-6;
            assert!(inside && !on_stamp, "{mk:?} at {b:?}, stamp {st:?}");
        }
        assert_eq!(keep_in_area(&d.marks, 0, &area), [0.0, 0.0]);
    }

    /// A view kept off the title block tells where it is drawn; stored there, it stays there.
    #[test]
    fn a_view_moved_off_the_title_block_tells_its_drawn_centre() {
        let (mut m, lv, _) = house();
        let sd = SheetDef::new("A-101", "Plan");
        let std = sd.standard.clone();
        let a = m.add_sheet(&sd).unwrap();
        let none: &dyn Fn(&str) -> Option<Table> = &|_| None;
        let empty = compose_sheet(&m, a, &ctx(none)).unwrap().drawing;
        let st = DrawArea::of(&std, empty.width, empty.height).stamp;
        let at = ((st[0] + st[2]) / 2.0, (st[1] + st[3]) / 2.0);
        let mut def = vp(a, ViewRef::Plan { level: lv, cut: DEFAULT_CUT }, 50.0, at);
        let id = m.add_viewport(&def).unwrap();
        let middle = |c: &Composed| {
            let r = c.placed[0].rect;
            (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        };
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        let c = compose_sheet(&m, a, &ctx(none)).unwrap();
        let drawn = middle(&c);
        assert!(!near(drawn, at), "the view was not moved off the title block");
        assert!(near(c.centre_of(id, &def), drawn), "{:?} != {drawn:?}", c.centre_of(id, &def));
        def.center = drawn;
        assert_eq!(c.centre_of(id, &def), drawn, "a centre stored later takes no shift");
        m.update_viewport(id, &def).unwrap();
        assert!(near(middle(&compose_sheet(&m, a, &ctx(none)).unwrap()), drawn));
    }

    /// View hiding and overrides reach the sheet, PDF and DXF.
    #[test]
    fn view_graphics_reach_the_sheet() {
        let (mut m, lv, sec) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", ru("plan_cap"))).unwrap();
        let plan = ViewRef::Plan {
            level: lv,
            cut: DEFAULT_CUT,
        };
        m.add_viewport(&vp(a, plan, 50.0, (150.0, 170.0))).unwrap();
        m.add_viewport(&vp(a, ViewRef::View(sec), 100.0, (330.0, 200.0)))
            .unwrap();
        let cut_marks = |d: &SheetDrawing, k: usize| {
            d.marks
                .iter()
                .filter(|(v, mk)| {
                    *v == Some(k)
                        && matches!(mk, Mark::Line { layer, .. } if *layer == super::super::CUT)
                })
                .count()
        };
        let none: &dyn Fn(&str) -> Option<Table> = &|_| None;
        let before = compose_sheet(&m, a, &ctx(none)).unwrap().drawing;
        assert!(cut_marks(&before, 1) > 0, "the section cuts walls");
        assert!(before
            .marks
            .iter()
            .all(|(_, mk)| !matches!(mk, Mark::Line { rgb: Some(_), .. })));

        m.edit_view_gfx(ViewKey::Plan(lv), |g| {
            g.categories.insert(
                "wall".into(),
                CatGfx {
                    visible: true,
                    over: GfxOverride {
                        line: Some(0xFF0000),
                        line_weight: Some(4.0),
                        fill: Some(0x00FF00),
                        transparency: Some(50),
                    },
                },
            );
        })
        .unwrap();
        m.set_view_category_visible(ViewKey::Section(sec), "wall", false)
            .unwrap();
        let after = compose_sheet(&m, a, &ctx(none)).unwrap().drawing;

        assert_eq!(cut_marks(&after, 1), 0, "hidden walls leave the sheet");
        let red_cut = after.marks.iter().any(|(v, mk)| {
            *v == Some(0)
                && matches!(mk, Mark::Line { rgb: Some([255, 0, 0]), weight, layer, .. }
                    if *layer == super::super::CUT && (*weight - 1.0).abs() < 1e-9)
        });
        assert!(red_cut, "line colour and weight override");
        let pdf_sheet = after.to_pdf_sheet();
        assert!(pdf_sheet.items.iter().any(|i| matches!(
            i,
            pdf::Item::Polyline {
                rgb: [255, 0, 0],
                ..
            }
        )));
        assert!(pdf_sheet.items.iter().any(|i| matches!(
            i,
            pdf::Item::Fill {
                rgb: [128, 255, 128],
                ..
            }
        )));
    }

    #[test]
    fn model_papers_are_known() {
        for p in PAPERS {
            assert!(super::super::paper_size(p, true).is_ok(), "{p}");
        }
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(
            file_name("{number} - {name}", "A-101", ru("plan_colon"), "pdf"),
            ru("plan_file_name")
        );
        assert_eq!(file_name("{name}", "", " . ", "dxf"), "sheet.dxf");
        assert_eq!(file_name("{name}", "", "con", "pdf"), "_con.pdf");
        assert_eq!(
            file_name("{name}", "", "LPT1.plan", "pdf"),
            "_LPT1.plan.pdf"
        );
        assert_eq!(file_name("{name}", "", "COM10", "pdf"), "COM10.pdf");
        let long = file_name("{name}", "", &ru("zhe_lc").repeat(1000), "pdf");
        assert!(long.chars().count() <= MAX_NAME + 4, "{long}");
        assert!(long.ends_with(".pdf"));
        // a name of 3-byte characters stays under the 255-byte limit together with its temporary name
        let cjk = file_name("{name}", "", &"\u{5E73}\u{9762}\u{56FE}".repeat(100), "pdf");
        assert!(cjk.len() + ".4294967295.tmp".len() + 1 <= 255, "{}", cjk.len());
        assert!(cjk.starts_with("\u{5E73}\u{9762}\u{56FE}") && cjk.ends_with(".pdf"));
        let mut used = std::collections::HashSet::new();
        let a = file_name("{number}", "A/1", "", "pdf");
        let b = file_name("{number}", "A_1", "", "pdf");
        assert_eq!(unique_name(a, &mut used), "A_1.pdf");
        assert_eq!(unique_name(b, &mut used), "A_1-2.pdf");
        assert_eq!(unique_name("a_1.pdf".into(), &mut used), "a_1-3.pdf");
    }

    #[test]
    fn an_outline_the_crop_cuts_keeps_the_corner_it_begins_at() {
        let ring = [[40.0, 40.0], [200.0, 40.0], [200.0, 60.0], [40.0, 60.0]];
        for first in 0..4 {
            let mut pts = ring.to_vec();
            pts.rotate_left(first);
            let marks = vec![(Some(0), Mark::Line { pts, closed: true, weight: 0.5, rgb: None, layer: 2 })];
            let mut out = vec![];
            clip_marks(marks, &mut out, 0, [0.0, 0.0, 100.0, 100.0]);
            let [(_, Mark::Line { pts, closed: false, .. })] = &out[..] else { panic!("{first}: {out:?}") };
            assert_eq!(pts[..], [[100.0, 60.0], [40.0, 60.0], [40.0, 40.0], [100.0, 40.0]], "begun at {first}");
        }
    }

    #[test]
    fn a_tag_the_crop_cuts_goes_whole() {
        let mut d = SheetDrawing { width: 100.0, height: 100.0, marks: vec![], transforms: vec![], logo: None, links: vec![] };
        for x in [5.0, 50.0] {
            let pts = vec![[x, 40.0], [x + 10.0, 40.0], [x + 10.0, 45.0], [x, 45.0]];
            d.marks.push((Some(0), Mark::Line { pts, closed: true, weight: 0.18, rgb: None, layer: TAGS }));
            d.marks.push((Some(0), Mark::Line { pts: vec![[x + 10.0, 42.0], [x + 20.0, 42.0]], closed: false, weight: 0.18, rgb: None, layer: TAGS }));
            d.marks.push((Some(0), Mark::Text { pos: [x + 6.0, 41.0], h: 2.5, rot: 0.0, s: "W".into(), rgb: None, layer: TAGS }));
        }
        d.clip(0, [10.0, 10.0, 80.0, 80.0]);
        assert_eq!(d.marks.len(), 3, "{:?}", d.marks);
    }

    #[test]
    fn a_figure_goes_with_the_size_line_the_crop_cuts_away() {
        let mut d = SheetDrawing { width: 100.0, height: 100.0, marks: vec![], transforms: vec![], logo: None, links: vec![] };
        for y in [9.0, 50.0] {
            d.marks.push((Some(0), Mark::Line { pts: vec![[0.0, y], [100.0, y]], closed: false, weight: 0.18, rgb: None, layer: DIMS }));
            d.marks.push((Some(0), Mark::Text { pos: [40.0, y + 1.2], h: 2.5, rot: 0.0, s: format!("{y}"), rgb: None, layer: DIMS }));
        }
        d.clip(0, [10.0, 10.0, 80.0, 80.0]);
        let left: Vec<&str> = d.marks.iter().filter_map(|m| if let Mark::Text { s, .. } = &m.1 { Some(s.as_str()) } else { None }).collect();
        assert_eq!(left, ["50"]);
    }

    #[test]
    fn clip_cuts_lines_fills_and_texts_to_the_viewport() {
        let mut d = SheetDrawing {
            width: 100.0,
            height: 100.0,
            marks: vec![
                (
                    Some(0),
                    Mark::Line {
                        pts: vec![[0.0, 50.0], [100.0, 50.0]],
                        closed: false,
                        weight: 0.5,
                        rgb: None,
                        layer: 2,
                    },
                ),
                (
                    Some(0),
                    Mark::Fill {
                        rings: vec![vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]],
                        gray: 0,
                        rgb: None,
                        layer: 2,
                    },
                ),
                (
                    Some(0),
                    Mark::Text {
                        pos: [5.0, 5.0],
                        h: 2.5,
                        rot: 0.0,
                        s: "out".into(),
                        rgb: None,
                        layer: 5,
                    },
                ),
                (
                    None,
                    Mark::Text {
                        pos: [5.0, 5.0],
                        h: 2.5,
                        rot: 0.0,
                        s: "frame".into(),
                        rgb: None,
                        layer: 1,
                    },
                ),
            ],
            transforms: vec![([50.0, 50.0], [0.0, 0.0], 0.1)],
            logo: None,
            links: vec![],
        };
        d.clip(0, [20.0, 20.0, 60.0, 60.0]);
        assert_eq!(d.marks.len(), 3);
        let Mark::Line { pts, .. } = &d.marks[0].1 else {
            panic!()
        };
        assert_eq!(pts.len(), 2);
        assert!(
            (pts[0][0] - 20.0).abs() < 1e-9 && (pts[1][0] - 80.0).abs() < 1e-9,
            "{pts:?}"
        );
        let Mark::Fill { rings, .. } = &d.marks[1].1 else {
            panic!()
        };
        for p in &rings[0] {
            assert!(inside(*p, [20.0, 20.0, 60.0, 60.0]), "{p:?}");
        }
        assert!(matches!(&d.marks[2], (None, Mark::Text { s, .. }) if s == "frame"));
    }

    /// 30 mm of paper on a view at 1:100 print as the 3000 they stand for.
    #[test]
    fn a_dimension_check_prints_the_real_size() {
        use ddc_model::{Markup, MarkupKind, MarkupSpace};
        let (mut m, _lv, _sec) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let mut d = Markup::new(MarkupKind::DimCheck, MarkupSpace::Sheet(a), vec![[20.0, 20.0, 0.0], [50.0, 20.0, 0.0]]);
        (d.scale, d.stated) = (Some(100.0), Some(32.0));
        let paper = Markup { scale: None, stated: None, ..d.clone() };
        m.markup_add("Check", "Ann", &[d, paper], &[]).unwrap();
        let f = doors;
        let words = |units| {
            let page = print_page(&m, a, &Ctx { units, ..ctx(&f) }).unwrap();
            let li = page.layers.iter().position(|l| l.name == MARKUP_LAYER).unwrap();
            page.items
                .iter()
                .filter_map(|i| match i {
                    pdf::Item::Text { layer, string, .. } if *layer == li => Some(string.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        use crate::sheets::LengthUnits::{Imperial, Metric};
        assert_eq!(words(Metric), ["3000 \u{2260} 3200", "30.0"]);
        let ft = ddc_model::feet_inches;
        assert_eq!(words(Imperial)[0], format!("{} \u{2260} {}", ft(3.0), ft(3.2)));
    }

    #[test]
    fn open_markups_print_on_their_own_layer_and_resolved_ones_do_not() {
        use ddc_model::{Markup, MarkupKind, MarkupSpace, TopicEdit};
        let (mut m, _lv, _sec) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let f = doors;
        let hex: String = MARKUP_LAYER.encode_utf16().map(|u| format!("{u:04X}")).collect();
        let layer = |m: &Model| {
            let bytes = export_sheets_pdf(m, &[a], &ctx(&f)).unwrap();
            String::from_utf8_lossy(&bytes).contains(&format!("<FEFF{hex}>"))
        };
        assert!(!layer(&m), "no markup, no layer");
        let sp = MarkupSpace::Sheet(a);
        let cloud = Markup::new(MarkupKind::Cloud, sp, vec![[20.0, 20.0, 0.0], [80.0, 60.0, 0.0]]);
        let mut stamp = Markup::new(MarkupKind::Stamp, sp, vec![[100.0, 100.0, 0.0]]);
        stamp.text = "revise".into();
        let id = m.markup_add("Check", "Ann", &[cloud.clone(), stamp], &[]).unwrap();
        assert!(layer(&m), "an open markup prints on the markup layer");

        let page = print_page(&m, a, &ctx(&f)).unwrap();
        let li = page.layers.iter().position(|l| l.name == MARKUP_LAYER).unwrap();
        let red: Vec<_> = page
            .items
            .iter()
            .filter(|i| matches!(i, pdf::Item::Polyline { layer, rgb, .. } if *layer == li && *rgb == cloud.rgb))
            .collect();
        assert_eq!(red.len(), 2, "cloud and stamp frame");
        assert!(page
            .items
            .iter()
            .any(|i| matches!(i, pdf::Item::Text { layer, string, .. } if *layer == li && string == "revise")));

        // fitted to another paper, the cloud keeps its place on the drawing
        let a4 = Ctx { paper: Some(("A4", true)), ..ctx(&f) };
        let small = print_page(&m, a, &a4).unwrap();
        let full = print_sheet(&m, a, &ctx(&f)).unwrap();
        let k = (small.width_mm / full.width).min(small.height_mm / full.height);
        let first = |p: &pdf::Sheet| match p.items.iter().find(|i| matches!(i, pdf::Item::Polyline { layer, .. } if *layer == p.layers.len() - 1)) {
            Some(pdf::Item::Polyline { pts, .. }) => pts[0],
            _ => panic!("no markup stroke"),
        };
        let (p0, p1) = (first(&page), first(&small));
        let dx = (small.width_mm - full.width * k) / 2.0;
        assert!((p1[0] - (p0[0] * k + dx)).abs() < 1e-9, "{p0:?} -> {p1:?}");

        m.topic_edit(id, &TopicEdit { status: Some("resolved".into()), ..TopicEdit::default() }).unwrap();
        assert!(!layer(&m), "a resolved markup is not printed");
    }

    #[test]
    fn printed_set_names_the_project_author_and_issue_date() {
        let (mut m, _lv, _sec) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let info = ddc_model::ProjectInfo {
            name: "Haus".into(),
            author: "Erika Mustermann".into(),
            issue_date: "2026-12-09".into(),
            ..Default::default()
        };
        m.set_project_info(&info).unwrap();
        let f = doors;
        let bytes = export_sheets_pdf(&m, &[a], &ctx(&f)).unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let hex: String = "Erika Mustermann".encode_utf16().map(|u| format!("{u:04X}")).collect();
        assert!(text.contains(&format!("/Author <FEFF{hex}>")), "author in the document information");
        assert!(text.contains("/CreationDate (D:20261209)"));
    }

    #[test]
    fn sheet_set_prints_to_multipage_vector_pdf() {
        let (mut m, lv, sec) = house();
        let mut s1 = SheetDef::new("A-101", ru("plan_floor1"));
        s1.standard = "gost".into();
        s1.fields.insert("designation".into(), ru("designation_code").into());
        let a = m.add_sheet(&s1).unwrap();
        let b = m.add_sheet(&SheetDef::new("A-102", ru("site_plan"))).unwrap();
        let plan = ViewRef::Plan {
            level: lv,
            cut: DEFAULT_CUT,
        };
        let mut cropped = vp(a, plan, 50.0, (150.0, 170.0));
        cropped.crop = Some([-0.5, -0.5, 4.0, 5.5]);
        m.add_viewport(&cropped).unwrap();
        m.add_viewport(&vp(a, ViewRef::View(sec), 100.0, (330.0, 200.0)))
            .unwrap();
        m.set_revisions(
            a,
            &[Revision {
                mark: "1".into(),
                date: "04.11.26".into(),
                description: ru("issue_word").into(),
                author: ru("initials_ai").into(),
            }],
        )
        .unwrap();
        m.add_viewport(&vp(b, plan, 200.0, (150.0, 170.0))).unwrap();
        m.add_schedule_place(&SchedulePlace {
            sheet: b,
            schedule: "doors".into(),
            pos: (300.0, 280.0),
        })
        .unwrap();

        let f = doors;
        let c = ctx(&f);
        // preview: viewports and schedule are placed, cropping keeps the view in the frame
        let ca = compose_sheet(&m, a, &c).unwrap();
        assert_eq!(ca.placed.len(), 2);
        let r = ca.placed[0].rect;
        assert!(
            (r[2] - 90.0).abs() < 1e-9 && (r[3] - 120.0).abs() < 1e-9,
            "{r:?}"
        );
        for (vp, mk) in &ca.drawing.marks {
            if let (Some(0), Mark::Line { pts, layer, .. }) = (vp, mk) {
                if *layer != TITLES {
                    assert!(pts
                        .iter()
                        .all(|p| inside(*p, [r[0] - 1e-6, r[1] - 1e-6, r[2] + 2e-6, r[3] + 2e-6])));
                }
            }
        }
        let cb = compose_sheet(&m, b, &c).unwrap();
        assert!(matches!(cb.placed[1].kind, PlacedKind::Schedule(_)));

        let bytes = export_sheets_pdf(&m, &[a, b], &c).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        let pdf = PdfFile::parse(&bytes).unwrap();
        assert_eq!(pdf.page_count(), 2);
        let (p1, p2) = (pdf.page(0).unwrap(), pdf.page(1).unwrap());
        assert_eq!((p1.width_mm.round(), p1.height_mm.round()), (420.0, 297.0));
        let texts = |p: &crate::pdf::import::PageDrawing| -> Vec<String> {
            p.texts.iter().map(|t| t.string.clone()).collect()
        };
        let (t1, t2) = (texts(&p1), texts(&p2));
        // title block: auto fields "Sheet 1 of 2", sheet name, scale "as indicated", revisions above the block
        for want in [
            ru("designation_code"),
            ru("plan_floor1"),
            ru("changes_word"),
            ru("issue_word"),
            "1:50",
            "1:100",
        ] {
            assert!(t1.iter().any(|t| t == want), "{want} in {t1:?}");
        }
        // form 3 of the gost title block has no scale cell (scales stand under the view
        // titles): the mixed scales are still named "as indicated" in the stamp fields
        let fa = auto_fields(&m, a, &m.sheet(a).unwrap(), &m.viewports(a).unwrap(), &c).unwrap();
        assert_eq!(fa.get("scale"), Some(&ru_text("sheets.paper.as_indicated")), "{fa:?}");
        assert!(t1.iter().any(|t| t == "2"), "sheets total");
        for want in [ru("doors_schedule"), "900", "A-102", "2/2", "1:200"] {
            assert!(t2.iter().any(|t| t == want), "{want} in {t2:?}");
        }
        // 1:50 — concrete hatching and a heavy section line; 1:200 — solid section fill
        let fills =
            |p: &crate::pdf::import::PageDrawing| p.shapes.iter().filter(|s| s.fill).count();
        assert_eq!(fills(&p1), 0);
        assert!(fills(&p2) >= 4, "{}", fills(&p2));
        let widths: Vec<f64> = p1
            .shapes
            .iter()
            .filter(|s| s.stroke)
            .map(|s| s.width_mm)
            .collect();
        let near = |w: f64| widths.iter().any(|x| (x - w).abs() < 1e-3);
        assert!(
            near(0.8) && near(0.2),
            "gost 1:50 cut and hatch weights: {widths:?}"
        );
        assert!(p1.shapes.iter().filter(|s| s.stroke).count() > 100);
        assert!(export_sheets_pdf(&m, &[], &c).is_err());
        // printing A3 onto A4: an A4 page, content fitted
        let a4 = Ctx {
            paper: Some(("A4", true)),
            ..c
        };
        let d = print_sheet(&m, b, &a4).unwrap();
        assert_eq!((d.width, d.height), (297.0, 210.0));
        for (_, mk) in &d.marks {
            if let Mark::Line { pts, .. } = mk {
                assert!(pts.iter().all(|p| (-1e-6..=297.0 + 1e-6).contains(&p[0])));
            }
        }
        let one = PdfFile::parse(&export_sheets_pdf(&m, &[b], &a4).unwrap()).unwrap();
        assert_eq!(one.page_count(), 1);
    }

    #[test]
    fn shared_refs_give_the_same_marks_as_reading_them_per_sheet() {
        let (mut m, lv, sec) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", ru("plan_cap"))).unwrap();
        let b = m.add_sheet(&SheetDef::new("A-102", ru("section_word"))).unwrap();
        let plan = ViewRef::Plan {
            level: lv,
            cut: DEFAULT_CUT,
        };
        m.add_viewport(&vp(a, plan, 100.0, (150.0, 170.0))).unwrap();
        m.add_viewport(&vp(b, ViewRef::View(sec), 100.0, (150.0, 170.0)))
            .unwrap();
        let f = doors;
        let own = compose_sheet(&m, a, &ctx(&f)).unwrap();
        let refs = SheetRefs::load(&m).unwrap();
        let shared = Ctx {
            refs: Some(&refs),
            ..ctx(&f)
        };
        let got = compose_sheet(&m, a, &shared).unwrap();
        assert_eq!(own.drawing.marks, got.drawing.marks);
    }

    #[test]
    fn revisions_that_do_not_fit_keep_the_newest_and_tell_the_user() {
        let (mut m, _, _) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", ru("sheet_word"))).unwrap();
        let revs: Vec<Revision> = (0..300)
            .map(|k| Revision {
                mark: format!("rev{k}"),
                date: "01.01.26".into(),
                description: format!("{} ", ru("change_desc")).repeat(12),
                author: ru("initials_ai").into(),
            })
            .collect();
        m.set_revisions(a, &revs).unwrap();
        let f = doors;
        let c = compose_sheet(&m, a, &ctx(&f)).unwrap();
        let texts: Vec<&str> = c
            .drawing
            .marks
            .iter()
            .filter_map(|(_, mk)| match mk {
                Mark::Text { s, .. } => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"rev299"));
        assert!(!texts.contains(&"rev0"));
        assert!(
            c.warnings.iter().any(|w| w.contains(ru("revisions_gen"))),
            "{:?}",
            c.warnings
        );
        for (_, mk) in &c.drawing.marks {
            if let Mark::Line { pts, .. } = mk {
                assert!(pts.iter().all(|p| p[1] <= c.drawing.height + 1e-6));
            }
        }
    }

    #[test]
    fn deleted_view_leaves_sheet_printable() {
        let (mut m, _, sec) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", ru("sections_word"))).unwrap();
        m.add_viewport(&vp(a, ViewRef::View(sec), 50.0, (200.0, 150.0)))
            .unwrap();
        let f = doors;
        assert_eq!(compose_sheet(&m, a, &ctx(&f)).unwrap().placed.len(), 1);
        m.delete_view_def(sec).unwrap();
        assert!(compose_sheet(&m, a, &ctx(&f)).unwrap().placed.is_empty());
        m.undo().unwrap();
        assert_eq!(compose_sheet(&m, a, &ctx(&f)).unwrap().placed.len(), 1);
    }

    fn marks_on(d: &SheetDrawing, layer: usize) -> usize {
        d.marks
            .iter()
            .filter(|(_, mk)| match mk {
                Mark::Line { layer: l, .. }
                | Mark::Arc { layer: l, .. }
                | Mark::Text { layer: l, .. }
                | Mark::Fill { layer: l, .. } => *l == layer,
            })
            .count()
    }

    fn dxf_on(d: &SheetDrawing, layer: &str) -> usize {
        let back = crate::dxf::read_str(&crate::dxf::write_string(&d.to_dxf())).unwrap();
        // viewport marks go in the model, sheet marks in the sheet block
        back.entities
            .iter()
            .chain(back.blocks.iter().flat_map(|b| b.entities.iter()))
            .filter(|e| match e {
                crate::dxf::Entity::Line(x) => x.common.layer == layer,
                crate::dxf::Entity::LwPolyline(x) => x.common.layer == layer,
                crate::dxf::Entity::Text(x) => x.common.layer == layer,
                _ => false,
            })
            .count()
    }

    #[test]
    fn annotations_reach_plan_and_section_on_sheet_pdf_and_dxf() {
        let (mut m, lv, sec) = house();
        let mut note = TextNote::new((2.0, 2.0), ru("note_word"));
        note.leaders.push(Leader {
            to: (4.0, 4.0),
            elbow: None,
        });
        let dashed = m
            .line_styles()
            .unwrap()
            .into_iter()
            .find(|s| !s.dash.is_empty())
            .unwrap()
            .id;
        let plan = AnnoView::Plan(lv);
        m.add_anno(plan, &AnnoShape::Text(note), None, None)
            .unwrap();
        m.add_anno(
            plan,
            &AnnoShape::Line {
                pts: vec![(1.0, 1.0), (4.0, 1.0)],
                closed: false,
            },
            None,
            Some(dashed),
        )
        .unwrap();
        m.add_anno(
            plan,
            &AnnoShape::Region {
                rings: vec![vec![(1.0, 2.0), (3.0, 2.0), (3.0, 4.0), (1.0, 4.0)]],
                fill: RegionFill::Hatch {
                    deg: 45.0,
                    step_mm: 2.0,
                    cross: true,
                },
                boundary: true,
            },
            None,
            None,
        )
        .unwrap();
        m.add_anno(
            plan,
            &AnnoShape::Spot {
                kind: SpotKind::Elevation,
                at: (5.0, 2.0),
                head: (6.0, 3.0),
            },
            None,
            None,
        )
        .unwrap();
        m.add_anno(
            plan,
            &AnnoShape::Cloud {
                ring: vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0)],
                mark: ru("grid_b").into(),
            },
            None,
            None,
        )
        .unwrap();
        m.add_anno(
            AnnoView::Section(sec),
            &AnnoShape::Text(TextNote::new((1.0, 2.0), ru("detail_on_section"))),
            None,
            None,
        )
        .unwrap();
        let a = m
            .add_sheet(&SheetDef::new("A-101", ru("plan_and_section")))
            .unwrap();
        let cut = ViewRef::Plan {
            level: lv,
            cut: DEFAULT_CUT,
        };
        m.add_viewport(&vp(a, cut, 100.0, (120.0, 150.0))).unwrap();
        m.add_viewport(&vp(a, ViewRef::View(sec), 100.0, (300.0, 150.0)))
            .unwrap();
        let f = doors;
        let c = ctx(&f);
        let d = compose_sheet(&m, a, &c).unwrap().drawing;
        assert!(marks_on(&d, super::super::DETAIL) > 10);
        assert!(marks_on(&d, super::super::NOTES) >= 3);
        assert!(dxf_on(&d, "Detail") > 10);
        assert!(dxf_on(&d, "Notes") >= 3);
        let pdf = PdfFile::parse(&export_sheets_pdf(&m, &[a], &c).unwrap()).unwrap();
        let page = pdf.page(0).unwrap();
        let all: Vec<&str> = page.texts.iter().map(|t| t.string.as_str()).collect();
        for want in [ru("note_word"), ru("detail_on_section"), "±0", ru("grid_b")] {
            assert!(all.iter().any(|t| t.contains(want)), "{want}: {all:?}");
        }
    }

    /// Lines, prefix, unit and text style of a tag type and the bent leader reach the plan and
    /// the section on the sheet, the PDF and the DXF.
    #[test]
    fn typed_tags_reach_plan_and_section_on_sheet_pdf_and_dxf() {
        use ddc_model::{TagCat, TagPart, TagSrc, TagType, TagUnit, ViewKey};
        let (mut m, lv, sec) = house();
        let big = m.text_styles().unwrap().into_iter().find(|s| s.height_mm == 5.0).unwrap().id;
        let part = |src, prefix: &str, unit| TagPart { prefix: prefix.into(), unit, symbol: false, ..TagPart::new(src) };
        let door = TagType {
            text_style: Some(big),
            default: true,
            rows: vec![
                vec![TagPart::new(TagSrc::Mark)],
                vec![part(TagSrc::Width, "B=", TagUnit::Mm), part(TagSrc::Height, "x", TagUnit::Mm)],
            ],
            ..TagType::starter(TagCat::Door, "Size")
        };
        m.add_tag_type(&door, &[]).unwrap();
        let wall = TagType {
            default: true,
            rows: vec![vec![part(TagSrc::Height, "H=", TagUnit::Cm)]],
            ..TagType::starter(TagCat::Wall, "Wall height")
        };
        m.add_tag_type(&wall, &[]).unwrap();
        let host = m.untagged(lv, &[TagCat::Door]).unwrap()[0];
        m.set_mark(host, "D7").unwrap();
        m.tag_element(lv, host, true).unwrap();
        let tag = m.tags(lv).unwrap()[0].id;
        m.drag_tags(&[(tag, (1.5, 2.5))]).unwrap();
        m.set_tag_elbow(tag, Some((0.0, 2.5))).unwrap();
        assert_eq!(m.tag_all_in(ViewKey::Section(sec), &[TagCat::Wall], true).unwrap().len(), 3, "the two cut walls and the one seen behind them");
        let a = m.add_sheet(&SheetDef::new("A-103", "Tags")).unwrap();
        let cut = ViewRef::Plan { level: lv, cut: DEFAULT_CUT };
        m.add_viewport(&vp(a, cut, 100.0, (120.0, 150.0))).unwrap();
        m.add_viewport(&vp(a, ViewRef::View(sec), 100.0, (300.0, 150.0))).unwrap();
        let f = doors;
        let c = ctx(&f);
        let d = compose_sheet(&m, a, &c).unwrap().drawing;
        let texts: Vec<(&str, f64)> = d
            .marks
            .iter()
            .filter_map(|(_, mk)| match mk {
                Mark::Text { s, h, layer, .. } if *layer == super::super::TAGS => Some((s.as_str(), *h)),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&("D7", 5.0)) && texts.contains(&("B=900 x2100", 5.0)), "{texts:?}");
        let walls = texts.iter().filter(|t| t.0.starts_with("H=300")).count();
        assert!(walls >= 1, "the section's wall tags: {texts:?}");
        let bent = d.marks.iter().any(|(_, mk)| matches!(mk, Mark::Line { pts, closed: false, layer, .. } if *layer == super::super::TAGS && pts.len() == 3));
        assert!(bent, "the leader keeps its elbow");
        assert!(dxf_on(&d, "Tags") > 4);
        let pdf = PdfFile::parse(&export_sheets_pdf(&m, &[a], &c).unwrap()).unwrap();
        let page = pdf.page(0).unwrap();
        for want in ["D7", "B=900 x2100", "H=300"] {
            assert!(page.texts.iter().any(|t| t.string.contains(want)), "{want}");
        }
    }

    /// The whole house under a mask: PDF and CAD lose its walls, the dimensions stay on top.
    #[test]
    fn a_masking_region_hides_the_model_on_paper_and_in_cad() {
        let (mut m, lv, _) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let cut = ViewRef::Plan { level: lv, cut: DEFAULT_CUT };
        m.add_viewport(&vp(a, cut, 100.0, (200.0, 150.0))).unwrap();
        let f = doors;
        let bare = compose_sheet(&m, a, &ctx(&f)).unwrap().drawing;
        assert!(dxf_on(&bare, "Cut") > 0);
        let ring = vec![(-1.0, -1.0), (9.0, -1.0), (9.0, 6.0), (-1.0, 6.0)];
        let mask = AnnoShape::Region { rings: vec![ring], fill: RegionFill::Mask, boundary: false };
        m.add_anno(AnnoView::Plan(lv), &mask, None, None).unwrap();
        let d = compose_sheet(&m, a, &ctx(&f)).unwrap().drawing;
        assert_eq!(dxf_on(&d, "Cut"), 0);
        assert_eq!(dxf_on(&d, "Dims"), dxf_on(&bare, "Dims"));
        let at = d.marks.iter().position(|(_, m)| matches!(m, Mark::Fill { gray: 255, layer: super::super::DETAIL, .. })).unwrap();
        let on = |m: &Mark| super::super::mask::layer_of(m);
        assert!(d.marks[at..].iter().all(|(_, m)| on(m) != super::super::CUT), "walls lie under the mask");
        assert!(d.marks[..at].iter().all(|(_, m)| on(m) != super::super::DIMS), "dimensions lie over it");
    }

    #[test]
    fn annotations_reach_past_the_crop_by_the_annotation_crop_and_the_model_does_not() {
        let (mut m, lv, _) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let cut = ViewRef::Plan { level: lv, cut: DEFAULT_CUT };
        m.add_viewport(&vp(a, cut, 100.0, (200.0, 150.0))).unwrap();
        m.set_view_crop(ViewKey::Plan(lv), Some([-0.5, -0.5, 3.0, 3.0])).unwrap();
        // 5 mm right of the region at 1:100
        let note = AnnoShape::Text(TextNote::new((3.5, 2.0), "x"));
        m.add_anno(AnnoView::Plan(lv), &note, None, None).unwrap();
        let f = doors;
        let notes = |m: &Model| {
            let d = compose_sheet(m, a, &ctx(&f)).unwrap().drawing;
            let n = d.marks.iter().filter(|(_, k)| matches!(k, Mark::Text { s, layer: super::super::NOTES, .. } if s == "x")).count();
            (n, dxf_on(&d, "Cut"))
        };
        let (none, model) = notes(&m);
        assert_eq!(none, 0, "as before: everything ends at the region");
        m.set_annotation_crop(ViewKey::Plan(lv), Some(30.0)).unwrap();
        assert_eq!(notes(&m), (1, model), "the note stands, the walls end where they did");
        m.set_annotation_crop(ViewKey::Plan(lv), Some(1.0)).unwrap();
        assert_eq!(notes(&m).0, 0, "too far out");
    }

    #[test]
    fn a_dependent_view_shows_its_own_region_not_the_one_of_the_plan() {
        let (mut m, lv, _) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        m.set_view_crop(ViewKey::Plan(lv), Some([0.0, 0.0, 4.0, 5.0])).unwrap();
        let east = m.add_dependent_view(lv, "East", [3.0, 0.0, 9.0, 5.0]).unwrap();
        let v = vp(a, ViewRef::Plan { level: lv, cut: DEFAULT_CUT }, 100.0, (200.0, 150.0));
        let id = m.add_dependent_viewport(east, &v).unwrap();
        assert_eq!(placed_crop(&m, Some(id), &m.viewport(id).unwrap()).unwrap(), Some([3.0, 0.0, 9.0, 5.0]));
        assert_eq!(effective_crop(&m, &v).unwrap(), Some([0.0, 0.0, 4.0, 5.0]), "the plan keeps its own");
        // changed by hand on the sheet
        let mine = ViewportDef { crop: Some([2.0, 1.0, 9.0, 4.0]), ..m.viewport(id).unwrap() };
        m.update_viewport(id, &mine).unwrap();
        assert_eq!(placed_crop(&m, Some(id), &mine).unwrap(), mine.crop);
        let f = doors;
        let at = compose_sheet(&m, a, &ctx(&f)).unwrap().placed;
        assert!(at.iter().any(|p| p.kind == PlacedKind::Viewport(id) && p.model_c == [5.5, 2.5]), "{at:?}");
    }

    #[test]
    fn two_plain_viewports_with_the_box_of_a_dependent_one_stay_in_the_region_of_the_plan() {
        let (mut m, lv, _) = house();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        m.set_view_crop(ViewKey::Plan(lv), Some([0.0, 0.0, 4.0, 5.0])).unwrap();
        let mut v = vp(a, ViewRef::Plan { level: lv, cut: DEFAULT_CUT }, 100.0, (100.0, 100.0));
        v.crop = Some([3.0, 0.0, 9.0, 5.0]);
        let one = m.add_viewport(&v).unwrap();
        let two = m.add_viewport(&ViewportDef { center: (200.0, 100.0), ..v.clone() }).unwrap();
        let east = m.add_dependent_view(lv, "East", [3.0, 0.0, 9.0, 5.0]).unwrap();
        let part = m.add_dependent_viewport(east, &ViewportDef { center: (300.0, 100.0), ..v }).unwrap();
        let of = |id: i64| placed_crop(&m, Some(id), &m.viewport(id).unwrap()).unwrap();
        assert_eq!(of(one), Some([3.0, 0.0, 4.0, 5.0]));
        assert_eq!(of(two), Some([3.0, 0.0, 4.0, 5.0]));
        assert_eq!(of(part), Some([3.0, 0.0, 9.0, 5.0]));
        let f = doors;
        let placed = compose_sheet(&m, a, &ctx(&f)).unwrap().placed;
        let mid = |id: i64| placed.iter().find(|p| p.kind == PlacedKind::Viewport(id)).map(|p| p.model_c);
        assert_eq!([mid(one), mid(two), mid(part)], [Some([3.5, 2.5]), Some([3.5, 2.5]), Some([6.0, 2.5])]);
    }

    #[test]
    fn annotation_text_height_is_paper_size_at_any_viewport_scale() {
        let (mut m, lv, _) = house();
        m.add_anno(
            AnnoView::Plan(lv),
            &AnnoShape::Text(TextNote::new((2.0, 2.0), ru("cyr_en"))),
            None,
            None,
        )
        .unwrap();
        let f = doors;
        let height = |m: &mut Model, scale: f64| {
            let a = m
                .add_sheet(&SheetDef::new(&format!("S-{scale}"), ru("cyr_el")))
                .unwrap();
            let cut = ViewRef::Plan {
                level: lv,
                cut: DEFAULT_CUT,
            };
            m.add_viewport(&vp(a, cut, scale, (200.0, 150.0))).unwrap();
            let d = compose_sheet(m, a, &ctx(&f)).unwrap().drawing;
            d.marks
                .iter()
                .find_map(|(_, mk)| match mk {
                    Mark::Text { h, layer, .. } if *layer == super::super::NOTES => Some(*h),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(height(&mut m, 50.0), height(&mut m, 200.0));
    }

    #[test]
    fn annotation_format_and_legend_position_come_from_the_standard() {
        use super::super::{anno_fmt, legend_default_pos, paper_size};
        let (iso, gost) = (anno_fmt("iso", None), anno_fmt("gost", None));
        assert_eq!(
            (iso.sep.as_str(), iso.north.as_str(), iso.east.as_str()),
            (".", "N", "E")
        );
        assert_eq!(
            (gost.sep.as_str(), gost.north.as_str(), gost.east.as_str()),
            (",", ru("cyr_north"), ru("grid_v"))
        );
        let (_, h) = paper_size("A3", true).unwrap();
        let (x, y) = legend_default_pos("A3", true, "iso").unwrap();
        assert!(x > 0.0 && y > 0.0 && y < h);
    }

    #[test]
    fn legend_is_drawn_on_sheet_and_leaves_with_it() {
        let (mut m, _, _) = house();
        let line = m.line_styles().unwrap()[1].id;
        let leg = m.add_legend(ru("legend_word"), 100.0).unwrap();
        m.set_legend_rows(
            leg,
            &[
                LegendRow {
                    swatch: LegendSwatch::Line(line),
                    label: ru("boundary_word").into(),
                },
                LegendRow {
                    swatch: LegendSwatch::Region(RegionFill::Solid { gray: 128 }),
                    label: ru("demolition_word").into(),
                },
            ],
        )
        .unwrap();
        let a = m.add_sheet(&SheetDef::new("A-102", ru("legend_sheet"))).unwrap();
        m.place_legend(a, leg, (30.0, 250.0)).unwrap();
        let f = doors;
        let c = ctx(&f);
        let comp = compose_sheet(&m, a, &c).unwrap();
        let p = comp
            .placed
            .iter()
            .find(|p| matches!(p.kind, PlacedKind::Legend(_)))
            .expect("legend can be selected on the sheet");
        assert!((p.rect[0] - 30.0).abs() < 1e-9 && p.rect[2] > 0.0);
        assert!((p.rect[1] + p.rect[3] - 250.0).abs() < 1e-9 && p.rect[3] > 0.0);
        let d = comp.drawing;
        // Cyrillic in the caption reaches the DXF as is (UTF-8, no \\U+ escapes or code pages)
        assert!(crate::dxf::write_string(&d.to_dxf()).contains(ru("boundary_word")));
        let (mut has_label, mut in_place) = (false, false);
        for (vp, mk) in &d.marks {
            if let Mark::Text { pos, s, layer, .. } = mk {
                if s == ru("boundary_word") && *layer == super::super::NOTES {
                    has_label = vp.is_none();
                    in_place = pos[0] > 30.0 && pos[1] < 250.0;
                }
            }
        }
        assert!(has_label && in_place);
        assert!(dxf_on(&d, "Notes") >= 3);
        let pdf = PdfFile::parse(&export_sheets_pdf(&m, &[a], &c).unwrap()).unwrap();
        let page = pdf.page(0).unwrap();
        assert!(page.texts.iter().any(|t| t.string.contains(ru("demolition_word"))));
        m.delete_legend(leg).unwrap();
        assert_eq!(
            marks_on(
                &compose_sheet(&m, a, &c).unwrap().drawing,
                super::super::NOTES
            ),
            0
        );
    }
}

#[cfg(test)]
mod credit_tests {
    use super::*;

    /// The longest credit stays inside the frame and beside or above the title block, on every
    /// standard and paper width.
    #[test]
    fn the_map_credit_fits_every_title_block() {
        use crate::site::web::{OSM_LICENSE, OSM_TILES, TERRARIUM};
        let credit = [OSM_TILES.attribution, OSM_LICENSE, TERRARIUM.attribution].map(String::from);
        for std in ["iso", "gost"] {
            let st = &data()["standards"][std];
            let (l, r, sw) = (num(&st["frame"], "left"), num(&st["frame"], "right"), num(&st["stamp"], "w"));
            for paper in [210.0, 297.0, 420.0, 594.0, 841.0, 1189.0] {
                let w = paper - l - r;
                let (lines, above) = credit_lines(&credit, w, sw);
                let room = if above { w } else { w - sw };
                assert_eq!(above, paper < 250.0, "{std} {paper}");
                for t in &lines {
                    assert!(2.0 + super::super::annot::text_width(t, CREDIT_H) <= room, "{std} {paper}: {t}");
                }
                assert!(lines.contains(&OSM_LICENSE.to_string()), "the licence address in one piece");
            }
        }
    }
}
