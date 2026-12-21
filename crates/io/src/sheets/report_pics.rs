// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pictures of the text documents, drawn from the model when a document is written: an elevation
//! and the floor plans, each with its name, scale and the sheet that shows it in full.

use std::cell::Cell;
use std::collections::BTreeMap;

use ddc_model::{Model, ViewKind, ViewRef, ViewportDef, DEFAULT_CUT};

use super::report::Document;
use super::report_facts::me;
use super::{compose, set, LengthUnits, SheetError, SheetSpec, Viewport};
use crate::job::{Progress, CANCELLED};
use crate::pdf::{self, Item};

type Text<'a> = &'a dyn Fn(&str) -> String;

/// Largest picture on a page, mm.
const ROOM: [f64; 2] = [170.0, 130.0];
/// Floor plans in a document without a chapter of rooms.
const PLANS: usize = 4;

#[derive(Clone, Debug)]
pub(super) struct Picture {
    /// Chapter it belongs to, and the row it follows; without one it ends the chapter.
    pub section: &'static str,
    pub row: Option<String>,
    /// The drawing alone, its lower left corner at 0, 0.
    pub sheet: pdf::Sheet,
    pub caption: String,
}

thread_local! {
    static DRAWN: Cell<usize> = const { Cell::new(0) };
}

/// Views this thread has drawn for documents: the thread of the window draws none.
#[doc(hidden)]
pub fn pictures_drawn_here() -> usize {
    DRAWN.with(Cell::get)
}

/// The scales of drawings: 1:50, then 1:100, 1:200, 1:250 and 1:500 of every power of ten, so
/// that a site or a line of any length finds one.
fn scales() -> impl Iterator<Item = f64> {
    let decades = (0..8).flat_map(|k| [100.0, 200.0, 250.0, 500.0].map(|s| s * 10f64.powi(k)));
    std::iter::once(50.0).chain(decades)
}

/// One view at the largest scale that fits; `None` when it has nothing to show.
fn draw(m: &Model, view: ViewRef, units: LengthUnits, text: Text) -> Result<Option<(pdf::Sheet, f64)>, SheetError> {
    DRAWN.with(|n| n.set(n.get() + 1));
    let mut v = ViewportDef { sheet: 0, view, scale: 100.0, center: (0.0, 0.0), crop: None, title: String::new() };
    v.crop = set::effective_crop(m, &v)?;
    let mut d = set::view_drawing(m, &v)?;
    if d.prims.is_empty() {
        return Ok(None);
    }
    super::dset_area::localize_finish(&mut d, text);
    for s in scales() {
        v.scale = s;
        d.bbox = v.crop.unwrap_or_else(|| set::extent_with_labels(&d, s, "iso"));
        let size = [(d.bbox[2] - d.bbox[0]) * 1000.0 / s, (d.bbox[3] - d.bbox[1]) * 1000.0 / s];
        if size.iter().any(|s| !s.is_finite() || *s <= 0.0) {
            return Ok(None);
        }
        if size[0] > ROOM[0] || size[1] > ROOM[1] {
            continue;
        }
        let sheet = at_scale(&d, &v, size, units, text)?;
        // grid heads and dimension chains reach past the extent: what is drawn decides
        if sheet.width_mm <= ROOM[0] && sheet.height_mm <= ROOM[1] {
            return Ok(Some((sheet, s)));
        }
    }
    Ok(None)
}

/// The view at the scale of `v` on a sheet as large as what it draws, its lower left at 0, 0.
fn at_scale(
    d: &ddc_model::PlanView,
    v: &ViewportDef,
    size: [f64; 2],
    units: LengthUnits,
    text: Text,
) -> Result<pdf::Sheet, SheetError> {
    let rect = [0.0, 0.0, size[0], size[1]];
    let mut drawn = compose(&SheetSpec {
        paper: "A0".into(),
        landscape: true,
        standard: "iso".into(),
        pens: None,
        fields: BTreeMap::new(),
        viewports: vec![Viewport { view: d, scale: v.scale, rect: Some(rect), title: String::new() }],
        units,
        area_unit: Some(text("sheets.paper.area_unit")),
        logo: None,
        words: Some(text),
    })?;
    // the frame and the title block of the paper belong to no view
    drawn.marks.retain(|(of, _)| of.is_some());
    match v.crop {
        Some(_) => drawn.clip(0, rect),
        // labels next to the building stay; a chain or axis that runs far out does not shrink it
        None => drawn.clip(0, [-REACH, -REACH, size[0] + 2.0 * REACH, size[1] + 2.0 * REACH]),
    }
    let mut sheet = drawn.to_pdf_sheet();
    let b = match v.crop {
        Some(_) => [0.0, 0.0, size[0], size[1]],
        None => bounds(&sheet).unwrap_or([0.0, 0.0, size[0], size[1]]),
    };
    sheet.items = sheet.items.iter().map(|i| super::report::moved(i, [PAD - b[0], PAD - b[1]])).collect();
    (sheet.width_mm, sheet.height_mm) = (b[2] - b[0] + 2.0 * PAD, b[3] - b[1] + 2.0 * PAD);
    Ok(sheet)
}

/// How far past the extent of a view its grid heads and dimensions may stand, mm.
const REACH: f64 = 12.0;
/// White around a picture, mm.
const PAD: f64 = 1.0;

/// [x0, y0, x1, y1] of all a sheet draws, letters included; `None` when it draws nothing.
pub(super) fn bounds(s: &pdf::Sheet) -> Option<[f64; 4]> {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut put = |p: [f64; 2]| {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    };
    for i in &s.items {
        match i {
            Item::Polyline { pts, weight_mm, .. } => {
                let h = weight_mm / 2.0;
                pts.iter().for_each(|p| [[-h, -h], [h, h]].iter().for_each(|o| put([p[0] + o[0], p[1] + o[1]])));
            }
            Item::Fill { rings, .. } => rings.iter().flatten().for_each(|p| put(*p)),
            Item::Text { pos, height_mm: h, rotation, string, .. } => {
                let (w, (sin, cos)) = (super::text_w(string, *h), rotation.to_radians().sin_cos());
                for (x, y) in [(0.0, -0.3 * h), (w, -0.3 * h), (0.0, *h), (w, *h)] {
                    put([pos[0] + x * cos - y * sin, pos[1] + x * sin + y * cos]);
                }
            }
            Item::Arc { c, r, .. } => {
                put([c[0] - r, c[1] - r]);
                put([c[0] + r, c[1] + r]);
            }
            Item::Image { rect, .. } => {
                put([rect[0], rect[1]]);
                put([rect[0] + rect[2], rect[1] + rect[3]]);
            }
            Item::Picture { clip, .. } => {
                put([clip[0], clip[1]]);
                put([clip[0] + clip[2], clip[1] + clip[3]]);
            }
        }
    }
    (b[0] <= b[2] && b[1] <= b[3]).then_some(b)
}

/// A view a document shows: its chapter, the row it follows, the view and its name.
type Wanted = (&'static str, Option<String>, ViewRef, String);

/// The views a document shows, in reading order.
pub(super) fn wanted(m: &Model, d: &Document) -> Result<Vec<Wanted>, SheetError> {
    let has = |id: &str| d.sections.iter().any(|s| s.id == id);
    let mut want: Vec<Wanted> = vec![];
    if has("building") {
        let views = m.view_defs().map_err(me)?;
        if let Some((id, v)) = views.into_iter().find(|(_, v)| v.kind == ViewKind::Elevation) {
            want.push(("building", None, ViewRef::View(id), v.name));
        }
    }
    let mut levels = vec![];
    for (id, name, _) in m.level_list().map_err(me)? {
        let rooms: i64 =
            m.sql().query_row("SELECT count(*) FROM room WHERE level=?1", [id], |r| r.get(0)).map_err(me)?;
        if rooms > 0 {
            levels.push((id, name));
        }
    }
    let plan = |level: i64| ViewRef::Plan { level, cut: DEFAULT_CUT };
    if has("rooms") {
        let of = |(id, name): (i64, String)| ("rooms", Some(format!("rooms.level.{id}")), plan(id), name);
        want.extend(levels.into_iter().map(of));
    } else if has("building") {
        want.extend(levels.into_iter().take(PLANS).map(|(id, name)| ("building", None, plan(id), name)));
    }
    Ok(want)
}

/// The pictures of a document in reading order, numbered as they stand. `ctl` counts the views
/// and stops before the next one.
pub(super) fn pictures(
    m: &Model,
    d: &Document,
    units: LengthUnits,
    text: Text,
    ctl: Option<&Progress>,
) -> Result<Vec<Picture>, SheetError> {
    let placed = m.view_placements().map_err(me)?;
    let same = |a: &ViewRef, b: &ViewRef| match (a, b) {
        (ViewRef::Plan { level: a, .. }, ViewRef::Plan { level: b, .. }) => a == b,
        (a, b) => a == b,
    };
    let mut out = vec![];
    for (section, row, view, name) in wanted(m, d)? {
        if let Some(c) = ctl {
            stop(c)?;
            c.set_detail(&name);
        }
        let drawn = draw(m, view, units, text)?;
        if let Some(c) = ctl {
            c.add(1);
        }
        let Some((sheet, scale)) = drawn else { continue };
        let n = (out.len() + 1).to_string();
        let mut caption = text("doctext.figure")
            .replace("{n}", &n)
            .replace("{what}", &name)
            .replace("{scale}", &scale.to_string());
        if let Some(p) = placed.iter().find(|p| same(&p.view, &view)) {
            caption.push_str(&format!(" ({})", text("doctext.on_sheet").replace("{sheet}", &p.sheet_number)));
        }
        out.push(Picture { section, row, sheet, caption });
    }
    Ok(out)
}

/// An error once the work is cancelled.
pub(super) fn stop(c: &Progress) -> Result<(), SheetError> {
    match c.is_cancelled() {
        true => Err(SheetError(CANCELLED.into())),
        false => Ok(()),
    }
}

/// Tells `ctl` how many views the documents show.
pub(super) fn count(m: &Model, docs: &[Document], ctl: Option<&Progress>) -> Result<(), SheetError> {
    let Some(c) = ctl else { return Ok(()) };
    let mut n = 0;
    for d in docs {
        n += wanted(m, d)?.len() as u64;
    }
    c.set_total(n);
    stop(c)
}
