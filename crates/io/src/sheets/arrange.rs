// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Views and tables packed on any sheet, not only those of a drawing set: how much paper a
//! view takes, whether it fits, and where everything on the sheet goes, with what does not fit
//! carried on to further sheets of the same format.

use ddc_model::{Model, PlanView, SectionSpec, SheetDef, ViewRef, ViewportDef};

use super::dset::{flow_tables, footprint, pack_level, page_key, page_table, Foot, Part, Region};
use super::dset_blocks::{cells, opening_types, CELL, OPENING_TYPES, TOTAL};
use super::dset_content::Content;
use super::place::{Reach, SheetArea};
use super::set::{extent_with_pens, view_drawing, Ctx, PlanMarks};
use super::table::{draw_split, Layout, Room, Table};
use super::view_level::{zero_at, Zero};
use super::{Pen, SheetError};

/// Room kept between a view or table and the frame, mm (as the drawing set keeps it).
const EDGE: f64 = 5.0;
/// Room kept about a table put beside views, mm.
const CLEAR: f64 = 8.0;
/// Step of the search for a free place, mm.
const STEP: f64 = 5.0;
const TEXT_H: f64 = 2.5;
/// End row of the last part of a split table.
const OPEN_END: usize = 99_999;

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// The paper a viewport takes with its title and marks. `draw` is the drawing of a view that is
/// not in the model yet; `more` mm are kept free at its left and foot for dimension chains.
pub fn view_foot(
    m: &Model,
    s: &SheetDef,
    v: &ViewportDef,
    draw: Option<&PlanView>,
    more: f64,
    ctx: &Ctx,
) -> Result<Foot, SheetError> {
    placed_foot(m, s, None, v, draw, more, ctx)
}

/// [`view_foot`] of viewport `id`, already on a sheet, as `v` has it.
pub fn placed_foot(
    m: &Model,
    s: &SheetDef,
    id: Option<i64>,
    v: &ViewportDef,
    draw: Option<&PlanView>,
    more: f64,
    ctx: &Ctx,
) -> Result<Foot, SheetError> {
    let own;
    let d = match draw {
        Some(d) => d,
        None => {
            let mut d = view_drawing(m, v)?;
            if let Some(c) = Content::of(s) {
                super::dset_content::show(m, &c, &v.view, v.crop, v.scale, &mut d, ctx.text, ctx.units)?;
            }
            own = d;
            &own
        }
    };
    let crop = super::placed_crop(m, id, v)?;
    let pens = super::sheet_pens(m, s)?.0;
    let (shows, marks) = marks_on(m, s, v, ctx)?;
    let mut f = footprint(d, v.scale, &s.standard, pens.as_ref(), ctx, &v.title, &shows, &marks, crop)?;
    // annotations may stand past the crop
    let past = if crop.is_some() { super::set::annotation_crop(m, &v.view)? } else { 0.0 };
    f.l += more + past;
    f.b += more + past;
    f.r += past;
    f.t += past;
    Ok(f)
}

/// The section lines and level marks a viewport of sheet `s` carries.
pub(super) fn marks_on(m: &Model, s: &SheetDef, v: &ViewportDef, ctx: &Ctx) -> Result<(Vec<SectionSpec>, PlanMarks), SheetError> {
    Ok(match v.view {
        ViewRef::Plan { level, .. } => {
            let z = m.level_list().map_err(me)?.into_iter().find(|l| l.0 == level).map(|l| l.2);
            // only floor and roof plans of a set carry the section and elevation marks
            let defs = match Content::of(s).is_none_or(|c| c.marks_views()) {
                true => m.view_defs().map_err(me)?.into_iter().map(|d| d.1).collect(),
                false => vec![],
            };
            (defs, PlanMarks { levels: z.into_iter().collect(), note: None, north: super::North::of(m, &s.standard, ctx, super::set::north_of_set(s))? })
        }
        ViewRef::View(_) | ViewRef::View3d(_) => (vec![], PlanMarks::default()),
    })
}

/// Where elevation 0 lies in a section or elevation on the sheet; None for a plan or a 3D view.
pub fn view_zero(m: &Model, s: &SheetDef, v: &ViewportDef, draw: Option<&PlanView>) -> Result<Zero, SheetError> {
    if !matches!(v.view, ViewRef::View(_)) {
        return Ok(None);
    }
    let b = match (super::effective_crop(m, v)?, draw) {
        (Some(c), _) => c,
        (None, d) => {
            let own;
            let d = match d {
                Some(d) => d,
                None => {
                    own = view_drawing(m, v)?;
                    &own
                }
            };
            extent_with_pens(d, v.scale, &s.standard, super::sheet_pens(m, s)?.0.as_ref())
        }
    };
    Ok(zero_at((b[1] + b[3]) / 2.0, v.scale))
}

/// The drawing area of a sheet that need not be in the model yet.
pub fn area_of(m: &Model, s: &SheetDef) -> Result<SheetArea, SheetError> {
    let a = SheetArea::of_def(m, s)?;
    let f = a.frame;
    Ok(SheetArea { frame: [f[0] + EDGE, f[1] + EDGE, f[2] - EDGE, f[3] - EDGE], ..a })
}

/// A view of this size can stand on the sheet somewhere.
pub fn fits(a: &SheetArea, f: &Foot) -> bool {
    a.centres(&Reach { l: f.l, r: f.r, b: f.b, t: f.t }).is_some()
}

/// What goes where: views by their place in the list given, tables by key with their top left
/// corner. The first page is the sheet itself, the others are further sheets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub views: Vec<(usize, (f64, f64))>,
    pub tables: Vec<(String, (f64, f64))>,
}

fn hit(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Paper size of a table drawn whole, mm.
pub fn table_size(t: &Table, a: &SheetArea) -> (f64, f64) {
    let l = Layout::new(t, &t.title, TEXT_H, a.frame[2] - a.frame[0], 1e6);
    (l.width(), l.head_h() + l.heights.iter().sum::<f64>())
}

/// The table sheet `s` draws for a schedule key, a part of a split one included; `None`: no such.
pub fn table_on(m: &Model, s: &SheetDef, key: &str, ctx: &Ctx) -> Option<Table> {
    let (key, rows) = page_key(key);
    let base = key.strip_suffix(TOTAL);
    let t = match super::output::builtin_table(m, base.unwrap_or(key), s, &[], ctx).ok()? {
        Some(t) => t,
        None => (ctx.schedules)(base.unwrap_or(key))?,
    };
    let t = match base {
        Some(k) => super::dset_blocks::with_total(m, k, t, ctx).ok()?,
        None => super::dset_blocks::without_total(t, ctx),
    };
    Some(page_table(t, rows, ctx.text))
}

/// A whole table of sheet `s` as parts for new sheets like it; `None`: nothing to move.
pub fn split_over(m: &Model, s: &SheetDef, key: &str, ctx: &Ctx) -> Option<Vec<Part>> {
    let reg = Region::turned(&s.standard, &s.paper, s.landscape).ok()?;
    if key == OPENING_TYPES {
        // drawn as cells, not as rows of a table
        let n = opening_types(m).ok()?.len();
        let per = cells(reg.left(), reg.top(), reg.right(), reg.bottom(), reg.stamp, n).len();
        let part = |k: usize| {
            let key = format!("{key}@{}-{}", k * per, ((k + 1) * per).min(n));
            Part { page: k, key, pos: (reg.left(), reg.top()), h: 0.0 }
        };
        return (n > 0 && per > 0).then(|| (0..n.div_ceil(per)).map(part).collect());
    }
    let mut t = table_on(m, s, key, ctx)?;
    // the list of drawings grows by the sheets it is moved to
    let last = (key == super::SHEET_LIST).then(|| t.rows.last().cloned()).flatten();
    let listed = t.rows.len();
    let mut added = 0;
    loop {
        let parts = flow_tables(&[(key.to_string(), t.clone())], &reg, ctx.text);
        let pages = parts.iter().map(|p| p.page + 1).max()?;
        match &last {
            Some(row) if pages > added => {
                added = pages;
                t.rows.resize(listed + added, row.clone());
            }
            _ => return Some(parts),
        }
    }
}

/// The box sheet `s` draws `key` in when its top left corner is `at`, mm.
pub fn drawn_box(m: &Model, s: &SheetDef, t: Option<&Table>, key: &str, at: [f64; 2], ctx: &Ctx) -> Option<[f64; 4]> {
    let a = SheetArea::of_def(m, s).ok()?;
    let height = super::paper_size(&s.paper, s.landscape).ok()?.1;
    let room = Room { left: 0.0, top: height, right: a.frame[2], bottom: a.frame[1], stamp: [a.stamp[0], a.stamp[3]] };
    if key == OPENING_TYPES {
        let n = opening_types(m).ok()?.len();
        let spots = cells(at[0], at[1], room.right, room.bottom, room.stamp, n);
        let used = &spots[..n.min(spots.len())];
        let right = used.iter().map(|c| c[0] + CELL[0]).fold(at[0], f64::max);
        let low = used.iter().map(|c| c[1] - CELL[1]).fold(at[1], f64::min);
        let left = used.iter().map(|c| c[0]).fold(right, f64::min);
        let top = used.iter().map(|c| c[1]).fold(low, f64::max);
        return Some([left, low, right - left, top - low]);
    }
    let mut marks = vec![];
    let mut pen = Pen { out: &mut marks, vp: None };
    let split = ddc_model::ScheduleSplit::default();
    Some(draw_split(&mut pen, at, t?, 2.5, 0, split.max_h, split.gap, &room, ctx.text).rect)
}

/// The first free top left corner for a `w` × `h` box, from the top left: clear of the title
/// block and of the boxes `taken`.
pub fn free_spot(a: &SheetArea, taken: &[[f64; 4]], w: f64, h: f64) -> Option<(f64, f64)> {
    let f = a.frame;
    let mut x = f[0];
    while x + w <= f[2] + 1e-6 {
        let mut y = f[3];
        while y - h >= f[1] - 1e-6 {
            let b = [x - CLEAR, y - h - CLEAR, x + w + CLEAR, y + CLEAR];
            let over_stamp = hit([x, y - h, x + w, y], a.stamp);
            if !over_stamp && !taken.iter().any(|t| hit(b, *t)) {
                return Some((x, y));
            }
            y -= STEP;
        }
        x += STEP;
    }
    None
}

/// Views packed in rows, then each table whole beside them where it fits; a table that fits
/// nowhere flows over further sheets in parts.
pub fn arrange(
    m: &Model,
    s: &SheetDef,
    feet: &[Foot],
    tables: &[(String, Table)],
    text: &dyn Fn(&str) -> String,
) -> Result<Vec<Page>, SheetError> {
    arrange_level(m, s, feet, &[], tables, text)
}

/// [`arrange`] with the sections and elevations of a row level by their `zeros` ([`view_zero`]).
pub fn arrange_level(
    m: &Model,
    s: &SheetDef,
    feet: &[Foot],
    zeros: &[Zero],
    tables: &[(String, Table)],
    text: &dyn Fn(&str) -> String,
) -> Result<Vec<Page>, SheetError> {
    let full = SheetArea::of_def(m, s)?;
    let reg = Region { frame: full.frame, stamp: [full.stamp[0], full.stamp[3]] };
    let area = area_of(m, s)?;
    let mut pages: Vec<Page> =
        pack_level(feet, zeros, &reg).into_iter().map(|views| Page { views, tables: vec![] }).collect();
    let mut taken: Vec<Vec<[f64; 4]>> = pages
        .iter()
        .map(|p| {
            let around = |&(i, c): &(usize, (f64, f64))| {
                let f = feet[i];
                [c.0 - f.l, c.1 - f.b, c.0 + f.r, c.1 + f.t]
            };
            p.views.iter().map(around).collect()
        })
        .collect();
    let mut long = vec![];
    for (key, t) in tables {
        let (w, h) = table_size(t, &area);
        let spot = taken.iter().enumerate().find_map(|(i, b)| free_spot(&area, b, w, h).map(|p| (i, p)));
        match spot {
            Some((i, p)) => {
                pages[i].tables.push((key.clone(), p));
                taken[i].push([p.0, p.1 - h, p.0 + w, p.1]);
            }
            None => long.push((key.clone(), t.clone())),
        }
    }
    let from = pages.len();
    for part in flow_tables(&long, &reg, text) {
        while pages.len() <= from + part.page {
            pages.push(Page::default());
        }
        pages[from + part.page].tables.push((part.key, part.pos));
    }
    // the last part is open at its end: rows the model adds later show there, or are reported
    for (key, _) in &long {
        let last = pages.iter_mut().flat_map(|p| &mut p.tables).filter(|t| t.0.starts_with(&format!("{key}@"))).next_back();
        if let Some((start, _)) = last.as_ref().and_then(|t| t.0.rsplit_once('-')) {
            let open = format!("{start}-{OPEN_END}");
            if let Some(t) = last {
                t.0 = open;
            }
        }
    }
    if pages.is_empty() {
        pages.push(Page::default());
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::super::dset_fixture::building;
    use super::*;

    fn sheet(paper: &str) -> SheetDef {
        SheetDef { paper: paper.into(), ..SheetDef::new("A-101", "Plans") }
    }

    fn foot(w: f64, h: f64) -> Foot {
        Foot { l: w / 2.0, r: w / 2.0, b: h / 2.0, t: h / 2.0 }
    }

    fn table(rows: usize) -> Table {
        let rows = (0..rows).map(|i| vec![format!("D{i}"), "900".to_string()]).collect();
        Table { title: "Doors".into(), header: vec!["Mark".into(), "Width".into()], rows, swatches: vec![] }
    }

    fn word(k: &str) -> String {
        k.to_string()
    }

    #[test]
    fn views_that_do_not_fit_go_on_to_further_sheets_and_a_table_stands_beside_them() {
        let (m, _) = building(1).unwrap();
        let s = sheet("A2");
        let feet = [foot(250.0, 160.0), foot(250.0, 160.0), foot(250.0, 160.0)];
        let p = arrange(&m, &s, &feet, &[("doors".into(), table(6))], &word).unwrap();
        let placed: usize = p.iter().map(|p| p.views.len()).sum();
        assert_eq!(placed, 3);
        let tables: Vec<&String> = p.iter().flat_map(|p| &p.tables).map(|t| &t.0).collect();
        assert_eq!(tables, ["doors"], "whole, in one place");
        let a = SheetArea::of_def(&m, &s).unwrap();
        for (i, c) in p.iter().flat_map(|p| &p.views) {
            let f = feet[*i];
            let b = [c.0 - f.l, c.1 - f.b, c.0 + f.r, c.1 + f.t];
            assert!(b[0] >= a.frame[0] && b[2] <= a.frame[2] && b[1] >= a.frame[1] && b[3] <= a.frame[3], "{b:?}");
            assert!(!hit(b, a.stamp), "{b:?} on the title block");
        }
    }

    #[test]
    fn a_long_table_flows_in_parts_over_sheets() {
        let (m, _) = building(1).unwrap();
        let p = arrange(&m, &sheet("A4"), &[], &[("doors".into(), table(400))], &word).unwrap();
        assert!(p.len() > 1, "{} pages", p.len());
        assert!(p.iter().flat_map(|p| &p.tables).all(|t| t.0.starts_with("doors@")));
    }

    #[test]
    fn a_finer_scale_takes_more_paper_until_it_does_not_fit() {
        let (m, made) = building(1).unwrap();
        let none = |_: &str| None;
        let ctx = Ctx { units: super::super::LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &word, refs: None };
        let s = sheet("A3");
        let at = |scale: f64| {
            let v = ViewportDef {
                sheet: 0,
                view: ViewRef::Plan { level: made.levels[0], cut: 1.2 },
                scale,
                center: (0.0, 0.0),
                crop: None,
                title: "Level 1".into(),
            };
            view_foot(&m, &s, &v, None, 0.0, &ctx).unwrap()
        };
        let (a, b) = (at(100.0), at(50.0));
        assert!(b.l + b.r > a.l + a.r + 100.0, "{a:?} {b:?}");
        let area = area_of(&m, &s).unwrap();
        assert!(fits(&area, &a) && !fits(&area, &b), "18 m at 1:50 is wider than an A3 sheet leaves");
        assert!(fits(&area_of(&m, &sheet("A1")).unwrap(), &b));
    }
}
