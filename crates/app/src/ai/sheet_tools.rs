// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sheet layout as plan items. `place_viewport`: a view on a sheet moved, rescaled or centred,
//! refused where it would leave the frame or cover the title block, with the centres it may take.
//! `dimension_view`: height and width dimension chains on a section or elevation (levels, the
//! overall size, the grids), real annotations of the view that print on every sheet showing it.

use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_io::sheets::{self as io, Reach, SheetArea};
use ddc_model::{AnnoShape, AnnoView, Model, PlanView, ViewKey, ViewPrim, ViewRef, ViewportDef};
use serde_json::{json, Value as J};

use super::fmt;
use super::modify_cmds::{add_op, bad, finite};
use super::modify_plan::{Made, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done};

/// Scales offered when a view does not fit, finest first.
pub(super) const FIT_SCALES: [f64; 10] = [20.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 250.0, 400.0, 500.0];
/// Paper distance of the first and the second chain from the drawing, mm.
const TIER_MM: [f64; 2] = [10.0, 18.0];
/// Room kept about a chain for its labels when a crop must show it, mm.
const LABEL_MM: f64 = 8.0;
/// Level lines run this far past the drawing on both sides (`Model::section_view`), m.
const LEVEL_RUN: f64 = 1.0;
/// Points closer than this are one point of a chain, m.
const SAME: f64 = 0.01;

pub(super) fn coded(code: ErrorCode, why: impl std::fmt::Display) -> String {
    CmdError::wire(code, why)
}

fn r1(x: f64) -> J {
    fmt::num((x * 10.0).round() / 10.0)
}

/// The JSON answer `text` with `key` set to `v` at its end, cleaned as every answer is.
pub(super) fn with_json(done: &mut Done, key: &str, v: &J) {
    let mut flagged = 0;
    let clean = fmt::sanitize(v, &mut flagged);
    if let Some(head) = done.reply.text.trim_end().strip_suffix('}') {
        done.reply.text = format!("{head},{}:{clean}}}", J::from(key));
        done.reply.flagged += flagged;
    }
}

/// `view:ID` or `level:ID`, and the name of what a viewport shows.
pub(super) fn label_of(m: &Model, v: &ViewportDef) -> (String, String) {
    match v.view {
        ViewRef::Plan { level, .. } => {
            let name = m.level_list().ok().and_then(|l| l.into_iter().find(|x| x.0 == level)).map(|x| x.1);
            (format!("level:{level}"), name.unwrap_or_default())
        }
        ViewRef::View(id) => {
            let name = m.view_def(id).ok().map(|s| s.name);
            (format!("view:{id}"), name.unwrap_or_default())
        }
        ViewRef::View3d(id) => {
            let name = m.view3d(id).ok().map(|s| s.name);
            (format!("view3d:{id}"), name.unwrap_or_default())
        }
    }
}

/// The viewport of `sheet` that `want` names: view:ID, level:ID, the name of its view or its title.
fn viewport_of(m: &Model, sheet: i64, number: &str, want: &str) -> Result<(i64, ViewportDef), String> {
    let vps = m.viewports(sheet).map_err(|e| e.to_string())?;
    let w = want.trim().to_lowercase();
    let hit = vps.iter().find(|(_, v)| {
        let (key, name) = label_of(m, v);
        key == w.replace(' ', "") || name.trim().to_lowercase() == w || (!v.title.trim().is_empty() && v.title.trim().to_lowercase() == w)
    });
    if let Some((id, v)) = hit {
        return Ok((*id, v.clone()));
    }
    let on: Vec<String> = vps
        .iter()
        .take(30)
        .map(|(_, v)| {
            let (key, name) = label_of(m, v);
            format!("{key} {}", fmt::text(&name)).trim().to_string()
        })
        .collect();
    let list = if on.is_empty() { "none".to_string() } else { on.join(", ") };
    Err(coded(ErrorCode::NotFound, format!("no view {} on sheet {}; its views: {list}", fmt::text(want), fmt::text(number))))
}

/// The sheet named by `sheet`: id, number or name.
fn sheet_of(m: &Model, a: &J) -> Result<(i64, String, String), String> {
    let sheets: Vec<(i64, String, String)> =
        m.sheets().map_err(|e| e.to_string())?.into_iter().map(|(id, d)| (id, d.number, d.name)).collect();
    let req = super::render_req::parse_sheet(&json!({"sheet": a["sheet"]}), &sheets).map_err(|e| {
        let code = if sheets.is_empty() || a["sheet"].is_null() { ErrorCode::InvalidArgs } else { ErrorCode::NotFound };
        coded(code, format!("args.sheet: {e}"))
    })?;
    let s = sheets.iter().find(|s| s.0 == req.sheet).cloned();
    s.ok_or_else(|| coded(ErrorCode::NotFound, "no such sheet"))
}

/// The paper size [w, h] in metres of what viewport `v` draws: its crop, or the whole view.
fn model_size(m: &Model, v: &ViewportDef) -> Result<[f64; 2], String> {
    let b = match io::effective_crop(m, v).map_err(|e| e.0)? {
        Some(c) => c,
        None => io::extent(&io::view_drawing(m, v).map_err(|e| e.0)?),
    };
    Ok([b[2] - b[0], b[3] - b[1]])
}

fn range_text(area: &SheetArea, e: &Reach, scale: f64, paper: &str) -> String {
    match area.centres(e) {
        Some(r) => format!(
            "at 1:{} the view with its title and marks is {} x {} mm; on this {paper} sheet its centre may stand at x {}..{} mm and y {}..{} mm from the lower-left corner, and at x <= {} or y >= {} to keep off the title block",
            scale, r1(e.w()), r1(e.h()), r1(r.x[0]), r1(r.x[1]), r1(r.y[0]), r1(r.y[1]), r1(r.left_of), r1(r.above)
        ),
        None => format!("at 1:{} the view with its title and marks is {} x {} mm, too large for this {paper} sheet", scale, r1(e.w()), r1(e.h())),
    }
}

/// `place_viewport`: the view's viewport on the sheet moved to `at` or the middle of the free
/// area, at `scale`; refused, with the centres it may take, where any of it would leave the
/// frame or cover the title block.
pub fn place_viewport(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if a["at"].is_null() && a["scale"].is_null() {
        return Err(coded(ErrorCode::InvalidArgs, bad("at", "give at ([x, y] mm or \"center\"), scale, or both")));
    }
    let m = &c.ed.model;
    let (sheet, number, name) = sheet_of(m, a)?;
    let want = a["view"].as_str().filter(|s| !s.trim().is_empty());
    let want = want.ok_or_else(|| coded(ErrorCode::InvalidArgs, bad("view", "needs the view on the sheet: view:ID, level:ID or its name")))?;
    let (vp, old) = viewport_of(m, sheet, &number, want)?;
    let scale = match &a["scale"] {
        J::Null => old.scale,
        v => finite(v)
            .filter(|s| (1.0..=5000.0).contains(s))
            .ok_or_else(|| coded(ErrorCode::InvalidArgs, bad("scale", "needs a scale denominator from 1 to 5000, such as 100")))?,
    };
    let paper = m.sheet(sheet).map(|s| s.paper).unwrap_or_default();
    let area = SheetArea::of(m, sheet).map_err(|e| e.0)?;
    let composed = crate::sheet_view::compose_doc(&c.ed, sheet)?;
    let (rect, now) = io::viewport_reach(&composed, vp).ok_or_else(|| coded(ErrorCode::NotFound, "the viewport is not drawn on its sheet"))?;
    let reach = if (scale - old.scale).abs() < 1e-9 { now } else { now.rescaled(rect, model_size(m, &old)?, old.scale, scale) };
    let Some(range) = area.centres(&reach) else {
        let fits = FIT_SCALES
            .iter()
            .filter(|s| **s > scale)
            .find(|s| area.centres(&now.rescaled(rect, model_size(m, &old).unwrap_or([0.0, 0.0]), old.scale, **s)).is_some());
        let hint = fits.map_or(String::new(), |s| format!("; 1:{s} fits"));
        let why = format!("args.scale: {}{hint}", range_text(&area, &reach, scale, &paper));
        return Err(coded(ErrorCode::InvalidArgs, why));
    };
    let center = match &a["at"] {
        J::Null => old.center,
        J::String(s) if s == "center" => area.centred(&reach).ok_or_else(|| {
            coded(ErrorCode::InvalidArgs, format!("args.at: {}; it fits neither beside nor above the title block", range_text(&area, &reach, scale, &paper)))
        })?,
        v => match v.as_array().map(|x| x.iter().map(finite).collect::<Option<Vec<f64>>>()) {
            Some(Some(p)) if p.len() == 2 => (p[0], p[1]),
            _ => return Err(coded(ErrorCode::InvalidArgs, bad("at", "needs [x, y] in mm from the sheet's lower-left corner, or \"center\""))),
        },
    };
    if (center.0 - old.center.0).abs() < 0.05 && (center.1 - old.center.1).abs() < 0.05 && (scale - old.scale).abs() < 1e-9 {
        return Err(coded(ErrorCode::NoEffect, "the viewport stands there at that scale already"));
    }
    if !range.holds(center) {
        let why = format!("args.at: [{}, {}] puts it past the frame or over the title block: {}", r1(center.0), r1(center.1), range_text(&area, &reach, scale, &paper));
        return Err(coded(ErrorCode::InvalidArgs, why));
    }
    let bx = reach.around(center);
    let overlaps: Vec<String> = m
        .viewports(sheet)
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|(id, _)| *id != vp)
        .filter_map(|(id, v)| {
            let (r, e) = io::viewport_reach(&composed, *id)?;
            let o = e.around((r[0] + r[2] / 2.0, r[1] + r[3] / 2.0));
            let hit = bx[0] < o[2] && o[0] < bx[2] && bx[1] < o[3] && o[1] < bx[3];
            hit.then(|| {
                let (key, name) = label_of(m, v);
                format!("{key} {}", fmt::text(&name)).trim().to_string()
            })
        })
        .collect();
    let (key, vname) = label_of(m, &old);
    let def = ViewportDef { center, scale, ..old };
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Viewport { id: vp, def }))?;
    c.show_sheet = Some(sheet);
    with_json(&mut done, "sheet", &json!(format!("{} {}", fmt::text(&number), fmt::text(&name))));
    with_json(&mut done, "view", &json!(format!("{key} {}", fmt::text(&vname)).trim()));
    with_json(&mut done, "scale", &fmt::num(scale));
    with_json(&mut done, "center", &json!([r1(center.0), r1(center.1)]));
    with_json(&mut done, "box", &json!(bx.map(r1)));
    if !overlaps.is_empty() {
        with_json(&mut done, "overlaps", &json!(overlaps));
    }
    with_json(&mut done, "next", &json!(format!("render_sheet {} and look at it before you finish", fmt::text(&number))));
    Ok(done)
}

/// Dimension chains of one section or elevation: the old chains of the same direction they
/// replace, the new ones, and the crops grown so they print.
#[derive(Clone, Debug, PartialEq)]
pub struct DimsStep {
    pub view: i64,
    pub drop: Vec<i64>,
    pub add: Vec<AnnoShape>,
    pub vp_crops: Vec<(i64, [f64; 4])>,
    pub view_crop: Option<[f64; 4]>,
}

impl DimsStep {
    pub fn run(&self, m: &mut Model) -> Result<Made, ddc_model::Error> {
        if !self.drop.is_empty() {
            m.delete_annos(&self.drop)?;
        }
        let mut made = vec![];
        for s in &self.add {
            made.push(("anno", m.add_anno(AnnoView::Section(self.view), s, None, None)?));
        }
        for (id, crop) in &self.vp_crops {
            let mut v = m.viewport(*id)?;
            v.crop = Some(*crop);
            m.update_viewport(*id, &v)?;
        }
        if let Some(crop) = self.view_crop {
            m.set_view_crop(ViewKey::Section(self.view), Some(crop))?;
        }
        Ok(made)
    }
}

/// What a section or elevation shows, in view metres: the drawing's span across and up, the
/// level elevations and the grid positions.
struct Extent {
    x: [f64; 2],
    z: [f64; 2],
    levels: Vec<f64>,
    grids: Vec<f64>,
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < SAME);
    v
}

/// The building's extent: across from the level lines (they span the building, not the site),
/// else from the drawing; up from what is drawn within that span, terrain left out.
fn extent_of(d: &PlanView) -> Option<Extent> {
    let mut levels = vec![];
    let mut lx = [f64::INFINITY, f64::NEG_INFINITY];
    for p in &d.prims {
        if let ViewPrim::Level { elevation, a, b, .. } = p {
            levels.push(*elevation);
            lx = [lx[0].min(a.0.min(b.0) + LEVEL_RUN), lx[1].max(a.0.max(b.0) - LEVEL_RUN)];
        }
    }
    let mut pts: Vec<(f64, f64)> = vec![];
    for p in &d.prims {
        match p {
            ViewPrim::Edge { table, a, b, .. } if *table != "toposolid" => pts.extend([*a, *b]),
            ViewPrim::SectionCut { table, rings, .. } if *table != "toposolid" => pts.extend(rings.iter().copied()),
            ViewPrim::Cut { ring, .. } => pts.extend(ring.iter().copied()),
            _ => {}
        }
    }
    pts.retain(|p| p.0.is_finite() && p.1.is_finite());
    let x = if lx[0] < lx[1] {
        lx
    } else {
        let xs = pts.iter().map(|p| p.0);
        [xs.clone().fold(f64::INFINITY, f64::min), xs.fold(f64::NEG_INFINITY, f64::max)]
    };
    if x[0] >= x[1] {
        return None;
    }
    let inside = pts.iter().filter(|p| p.0 >= x[0] - SAME && p.0 <= x[1] + SAME);
    let z = inside.fold([f64::INFINITY, f64::NEG_INFINITY], |z, p| [z[0].min(p.1), z[1].max(p.1)]);
    let z = if z[0] <= z[1] { z } else { [levels.iter().copied().fold(f64::INFINITY, f64::min), levels.iter().copied().fold(f64::NEG_INFINITY, f64::max)] };
    let grids = d
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::Grid { a, .. } if a.0 >= x[0] - 0.5 && a.0 <= x[1] + 0.5 => Some(a.0),
            _ => None,
        })
        .collect();
    Some(Extent { x, z, levels: sorted(levels), grids: sorted(grids) })
}

/// The chains of `axis` for a view drawn at 1:`scale`: (direction is up, points, each chain).
fn chains(e: &Extent, up: bool, scale: f64) -> Vec<AnnoShape> {
    let k = scale / 1000.0;
    let mut tiers: Vec<Vec<f64>> = vec![];
    if up {
        let mut zs = e.levels.clone();
        if e.z[0].is_finite() && e.z[1].is_finite() {
            zs.extend(e.z);
        }
        let zs = sorted(zs);
        if zs.len() >= 2 {
            if zs.len() >= 3 {
                tiers.push(zs.clone());
            }
            tiers.push(vec![zs[0], zs[zs.len() - 1]]);
        }
    } else {
        if e.grids.len() >= 2 {
            tiers.push(e.grids.clone());
        }
        tiers.push(vec![e.x[0], e.x[1]]);
    }
    let low = e.levels.first().map_or(e.z[0], |l| l.min(e.z[0]));
    let low = if low.is_finite() { low } else { 0.0 };
    tiers
        .into_iter()
        .zip(TIER_MM)
        .map(|(t, mm)| {
            let off = mm * k;
            if up {
                AnnoShape::Dims { pts: t.iter().map(|z| (e.x[0], *z)).collect(), at: (e.x[0] - off, t[0]) }
            } else {
                AnnoShape::Dims { pts: t.iter().map(|x| (*x, low)).collect(), at: (t[0], low - off) }
            }
        })
        .collect()
}

/// The box of the chains with room for their labels, view metres.
fn chains_box(shapes: &[AnnoShape], scale: f64) -> Option<[f64; 4]> {
    let pad = LABEL_MM * scale / 1000.0;
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in shapes.iter().flat_map(AnnoShape::grips) {
        b = [b[0].min(p.0 - pad), b[1].min(p.1 - pad), b[2].max(p.0 + pad), b[3].max(p.1 + pad)];
    }
    (b[0] <= b[2]).then_some(b)
}

/// The scale denominator chains are spaced for: the coarsest placement, 100 when there is none.
fn coarsest(scales: impl Iterator<Item = f64>) -> f64 {
    let s = scales.filter(|s| s.is_finite() && *s > 0.0).fold(0.0, f64::max);
    if s > 0.0 { s } else { 100.0 }
}

fn covers(c: [f64; 4], b: [f64; 4]) -> bool {
    c[0] <= b[0] && c[1] <= b[1] && c[2] >= b[2] && c[3] >= b[3]
}

fn union(c: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [c[0].min(b[0]), c[1].min(b[1]), c[2].max(b[2]), c[3].max(b[3])]
}

/// What dimensioning a view comes to: the step, and per direction the spans in millimetres.
pub struct Dims {
    pub step: DimsStep,
    report: Vec<J>,
    places: Vec<(i64, i64)>,
}

/// The chains of section or elevation `view` as the model stands: in height (`true`) and width.
pub fn dims_of(m: &Model, view: i64, axes: &[bool]) -> Result<Dims, String> {
    let places = m.placements(ViewRef::View(view)).map_err(|e| e.to_string())?;
    // chains belong to the view, not to one sheet: space them for the coarsest scale it is placed at
    let scale = coarsest(places.iter().filter_map(|p| m.viewport(p.0).ok()).map(|v| v.scale));
    let d = m.draw_view_def(view, &m.grid_axes(None).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let e = extent_of(&d).ok_or_else(|| coded(ErrorCode::NoEffect, "the view draws nothing to dimension"))?;
    let old = m.annos(AnnoView::Section(view)).map_err(|e| e.to_string())?;
    let mut add = vec![];
    let mut drop = vec![];
    let mut report = vec![];
    for &up in axes {
        let new = chains(&e, up, scale);
        if new.is_empty() {
            continue;
        }
        let was: Vec<&ddc_model::Anno> = old.iter().filter(|x| x.shape.dims_vertical() == Some(up)).collect();
        let same = was.len() == new.len() && was.iter().zip(&new).all(|(w, n)| w.shape == *n);
        let spans: Vec<Vec<J>> = new
            .iter()
            .map(|s| match s {
                AnnoShape::Dims { pts, .. } => pts.windows(2).map(|w| fmt::num((((w[1].0 - w[0].0) + (w[1].1 - w[0].1)) * 1000.0).round())).collect(),
                _ => vec![],
            })
            .collect();
        report.push(json!({"axis": if up { "height" } else { "width" }, "mm": spans, "unchanged": same}));
        if !same {
            drop.extend(was.iter().map(|w| w.id));
            add.extend(new);
        }
    }
    if add.is_empty() {
        let why = if report.is_empty() { "the view has no two levels or edges to measure between" } else { "the view has these chains already" };
        return Err(coded(ErrorCode::NoEffect, why));
    }
    let mut vp_crops = vec![];
    let mut view_crop = None;
    if let Some(b) = chains_box(&add, scale) {
        for (vp, _) in &places {
            if let Ok(v) = m.viewport(*vp) {
                if let Some(crop) = v.crop.filter(|c| !covers(*c, b)) {
                    vp_crops.push((*vp, union(crop, b)));
                }
            }
        }
        view_crop = m.view_crop(ViewKey::Section(view)).map_err(|e| e.to_string())?.filter(|c| !covers(*c, b)).map(|c| union(c, b));
    }
    Ok(Dims { step: DimsStep { view, drop, add, vp_crops, view_crop }, report, places })
}

/// `dimension_view`: a height chain (every level, the drawing's top and bottom, then the
/// overall height) and a width chain (the grids, then the overall width) on a section or
/// elevation; a rerun replaces the chains of the same direction.
pub fn dimension_view(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let view = match super::view_cmds::view_arg(c, a)? {
        ViewKey::Section(id) => id,
        _ => {
            let why = bad("view", "needs a section or elevation (view:ID or its name); plans get their chains from annotate_plans");
            return Err(coded(ErrorCode::InvalidArgs, why));
        }
    };
    let axes: &[bool] = match a["axis"].as_str().unwrap_or("both") {
        "both" => &[true, false],
        "height" => &[true],
        "width" => &[false],
        _ => return Err(coded(ErrorCode::InvalidArgs, bad("axis", "needs height, width or both"))),
    };
    let Dims { step, report, places } = dims_of(&c.ed.model, view, axes)?;
    let m = &c.ed.model;
    let mut sheets: Vec<String> = places
        .iter()
        .filter_map(|p| m.sheet(p.1).ok().map(|s| fmt::text(&s.number)))
        .collect();
    sheets.sort();
    sheets.dedup();
    let widened = step.vp_crops.len() + usize::from(step.view_crop.is_some());
    let mut done = add_op(c, a, cx, PlanOp::Tool(ToolAct::ViewDims(Box::new(step))))?;
    with_json(&mut done, "chains", &J::Array(report));
    c.show_sheet = places.first().map(|p| p.1);
    if widened > 0 {
        with_json(&mut done, "crops_widened", &json!(widened));
    }
    let next = match sheets.is_empty() {
        true => "the view is on no sheet yet; place it, then render_sheet that sheet before you finish".to_string(),
        false => format!("render_sheet {} and look at the chains before you finish", sheets.join(", ")),
    };
    with_json(&mut done, "next", &json!(next));
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_are_spaced_for_the_coarsest_placement() {
        assert_eq!(coarsest([50.0, 200.0, 100.0].into_iter()), 200.0);
        assert_eq!(coarsest(std::iter::empty()), 100.0);
    }

    fn ext(levels: &[f64], grids: &[f64]) -> Extent {
        Extent { x: [0.0, 12.0], z: [-0.5, 7.2], levels: levels.to_vec(), grids: grids.to_vec() }
    }

    #[test]
    fn a_height_chain_runs_through_every_level_to_the_top_then_overall() {
        let s = chains(&ext(&[0.0, 3.0, 6.0], &[]), true, 100.0);
        assert_eq!(s.len(), 2);
        let AnnoShape::Dims { pts, at } = &s[0] else { panic!("{s:?}") };
        let zs: Vec<f64> = pts.iter().map(|p| p.1).collect();
        assert_eq!(zs, vec![-0.5, 0.0, 3.0, 6.0, 7.2]);
        assert!(pts.iter().all(|p| p.0 == 0.0));
        assert!((at.0 + 1.0).abs() < 1e-9, "10 mm left at 1:100: {at:?}");
        let AnnoShape::Dims { pts, at } = &s[1] else { panic!() };
        assert_eq!(pts, &vec![(0.0, -0.5), (0.0, 7.2)]);
        assert!((at.0 + 1.8).abs() < 1e-9);
        assert!(s.iter().all(|x| x.dims_vertical() == Some(true)));
    }

    #[test]
    fn a_width_chain_takes_the_grids_then_the_overall_width_below_the_drawing() {
        let s = chains(&ext(&[0.0, 3.0], &[1.0, 6.0, 11.0]), false, 200.0);
        assert_eq!(s.len(), 2);
        let AnnoShape::Dims { pts, at } = &s[0] else { panic!() };
        assert_eq!(pts, &vec![(1.0, -0.5), (6.0, -0.5), (11.0, -0.5)]);
        assert!((at.1 - (-0.5 - 2.0)).abs() < 1e-9, "10 mm below at 1:200: {at:?}");
        let AnnoShape::Dims { pts, .. } = &s[1] else { panic!() };
        assert_eq!(pts, &vec![(0.0, -0.5), (12.0, -0.5)]);
        // no grids: the overall width alone, on the first tier
        let s = chains(&ext(&[0.0], &[]), false, 100.0);
        assert_eq!(s.len(), 1);
        assert!(s.iter().all(|x| x.dims_vertical() == Some(false)));
    }

    #[test]
    fn a_crop_grows_only_to_take_the_chains_in() {
        let s = chains(&ext(&[0.0, 3.0, 6.0], &[]), true, 100.0);
        let b = chains_box(&s, 100.0).unwrap();
        assert!(b[0] < -1.8 && b[3] > 7.2);
        let crop = [-0.5, -1.0, 12.5, 8.0];
        assert!(!covers(crop, b));
        let grown = union(crop, b);
        assert!(covers(grown, b) && covers(grown, crop));
        assert_eq!(grown[2], 12.5, "the far side stays");
    }
}
