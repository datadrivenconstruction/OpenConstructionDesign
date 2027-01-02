// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Navigation of a printed set: every reference on a sheet (section and elevation heads, frames
//! of enlarged parts, view numbers, rows of the sheet list) leads to its sheet, and the PDF has a
//! bookmark per sheet and per view and names its pages by sheet number.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;

use ddc_model::{Model, ViewRef};

use super::{Mark, SheetDrawing, SheetError};
use crate::pdf::{PdfBook, Place};

/// A reference on a sheet: its rectangle [x, y, w, h], mm, and where it leads.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetLink {
    /// The view it belongs to; it moves with that view.
    pub view: Option<usize>,
    pub rect: [f64; 4],
    pub sheet: i64,
    pub viewport: Option<i64>,
}

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// Links of the sheet list drawn into marks `from..`: a row leads to the sheet it names. The
/// rows stand in the order of `list` (sheet, number), whole or a stretch of it.
pub(super) fn list_rows(dr: &mut SheetDrawing, from: usize, list: &[(i64, String)]) {
    let mut at: Option<usize> = None;
    let mut found: Vec<SheetLink> = vec![];
    for (_, m) in &dr.marks[from.min(dr.marks.len())..] {
        let Mark::Text { pos, h, s, .. } = m else { continue };
        let next = match at {
            Some(k) => list.get(k).filter(|x| x.1 == *s).map(|_| k),
            None => list.iter().position(|x| x.1 == *s),
        };
        if let Some(k) = next {
            let rect = [pos[0], pos[1] - h * 0.6, super::text_w(s, *h), h * 2.2];
            found.push(SheetLink { view: None, rect, sheet: list[k].0, viewport: None });
            at = Some(k + 1);
        } else if let Some(l) = found.last_mut().filter(|l| (l.rect[1] - (pos[1] - h * 0.6)).abs() < 1e-6) {
            // the name beside the number is part of the row
            let (a, b) = (l.rect[0].min(pos[0]), (l.rect[0] + l.rect[2]).max(pos[0] + super::text_w(s, *h)));
            (l.rect[0], l.rect[2]) = (a, b - a);
        }
    }
    dr.links.extend(found);
}

/// Where a printed set can lead: a place per sheet and per titled view of the sheets printed.
#[derive(Clone, Debug, Default)]
pub struct SetIndex {
    places: Vec<Place>,
    labels: Vec<String>,
    sheets: HashMap<i64, usize>,
    views: HashMap<i64, usize>,
    /// Places of each sheet and their heights as shares of the sheet's height.
    of_sheet: BTreeMap<i64, Vec<(usize, f64)>>,
}

impl SetIndex {
    /// The places of the sheets `ids`, in the order they are printed.
    pub fn of(m: &Model, ids: &[i64]) -> Result<SetIndex, SheetError> {
        let mut out = SetIndex::default();
        for id in ids {
            let s = m.sheet(*id).map_err(me)?;
            let (_, h) = super::paper_size(&s.paper, s.landscape)?;
            let title = [s.number.trim(), s.name.trim()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("  ");
            let mut own = vec![(out.places.len(), 1.0)];
            out.sheets.insert(*id, out.places.len());
            out.push(title, false);
            out.labels.push(s.number.trim().to_string());
            let mut views: Vec<(i64, ddc_model::ViewportDef)> = m.viewports(*id).map_err(me)?;
            views.retain(|v| !v.1.title.trim().is_empty());
            // the only view of a sheet is the sheet
            if let [(vid, _)] = views[..] {
                out.views.insert(vid, own[0].0);
            } else {
                for (vid, v) in views {
                    let half = v.crop.map_or(0.0, |c| (c[3] - c[1]) * 500.0 / v.scale);
                    own.push((out.places.len(), ((v.center.1 + half) / h).clamp(0.0, 1.0)));
                    out.views.insert(vid, out.places.len());
                    out.push(v.title.trim().to_string(), true);
                }
            }
            out.of_sheet.insert(*id, own);
        }
        Ok(out)
    }

    fn push(&mut self, title: String, chapter: bool) {
        // no page yet: `add_page` gives it one, a sheet that failed keeps none
        self.places.push(Place { title, page: usize::MAX, y: 0.0, chapter });
    }

    /// The place a link leads to; None: its sheet is not among those printed.
    pub fn target(&self, l: &SheetLink) -> Option<usize> {
        l.viewport.and_then(|v| self.views.get(&v)).or_else(|| self.sheets.get(&l.sheet)).copied()
    }

    /// Adds `page` as the page of sheet `id`, with the links of its drawing.
    pub fn add_page<W: Write>(&mut self, book: &mut PdfBook<W>, id: i64, page: &crate::pdf::Sheet, links: &[SheetLink]) -> Result<(), crate::pdf::PdfError> {
        for l in links {
            if let Some(to) = self.target(l) {
                book.link_on_next_page(l.rect, to);
            }
        }
        let n = book.page_count();
        book.add_page(page)?;
        for (k, share) in self.of_sheet.get(&id).into_iter().flatten() {
            let p = &mut self.places[*k];
            (p.page, p.y) = (n, page.height_mm * share);
        }
        Ok(())
    }

    /// [`add_page`](Self::add_page) for a sheet split over `w`×`h` mm pages: each page carries
    /// the part of every link it shows, and a bookmark opens the page its place is on.
    pub fn add_tiles<W: Write>(&mut self, book: &mut PdfBook<W>, id: i64, page: &crate::pdf::Sheet, links: &[SheetLink], size: (f64, f64)) -> Result<(), crate::pdf::PdfError> {
        let (w, h) = size;
        let origins = crate::pdf::tile_origins(page.width_mm, page.height_mm, w, h);
        let first = book.page_count();
        for (tile, o) in crate::pdf::tiles(page, w, h).iter().zip(&origins) {
            for l in links {
                if let (Some(to), Some(rect)) = (self.target(l), on_tile(l.rect, *o, size)) {
                    book.link_on_next_page(rect, to);
                }
            }
            book.add_page(tile)?;
        }
        for (k, share) in self.of_sheet.get(&id).into_iter().flatten() {
            let y = page.height_mm * share;
            let at = origins.iter().position(|o| o[1] <= y && y <= o[1] + h).unwrap_or(0);
            let p = &mut self.places[*k];
            (p.page, p.y) = (first + at, y - origins[at][1]);
        }
        Ok(())
    }

    /// The bookmarks and the page names of the finished book.
    pub fn finish<W: Write>(self, book: &mut PdfBook<W>) {
        let mut names = vec![String::new(); book.page_count()];
        for (k, l) in self.places.iter().filter(|p| !p.chapter).zip(&self.labels) {
            if let Some(n) = names.get_mut(k.page) {
                n.clone_from(l);
            }
        }
        book.set_page_names(names);
        book.set_places(self.places);
    }
}

/// The part of the link rectangle `r` ([x, y, w, h] of the sheet) seen on the page at `o`.
fn on_tile(r: [f64; 4], o: [f64; 2], size: (f64, f64)) -> Option<[f64; 4]> {
    let (x0, y0) = ((r[0] - o[0]).max(0.0), (r[1] - o[1]).max(0.0));
    let (x1, y1) = ((r[0] + r[2] - o[0]).min(size.0), (r[1] + r[3] - o[1]).min(size.1));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// The sheet each view placed on a set is cut from or called out on: a section or an elevation is
/// marked on the first floor plan, an enlarged part on the first sheet that shows it whole.
pub(super) fn origins(m: &Model) -> Result<BTreeMap<i64, (i64, String)>, SheetError> {
    let mut plans: Vec<(i64, String, Vec<i64>)> = vec![];
    let mut whole: Vec<(i64, ViewRef)> = vec![];
    let mut numbers = HashMap::new();
    let mut all = vec![];
    let mut sheets = m.sheets().map_err(me)?;
    // as view_placements: the set's own sheets are named before hand-made ones
    sheets.sort_by_key(|(_, s)| !s.fields.contains_key(ddc_model::DSET_FIELD));
    for (id, s) in sheets {
        numbers.insert(id, s.number.clone());
        let content = super::Content::of(&s);
        let set = s.fields.contains_key(ddc_model::DSET_FIELD);
        let marks = set && content.as_ref().is_none_or(super::Content::marks_views);
        for (vid, v) in m.viewports(id).map_err(me)? {
            let part = matches!(content, Some(super::Content::Enlarged | super::Content::Detail));
            if let (ViewRef::Plan { level, .. }, true, false) = (v.view, marks, part) {
                let levels = super::set::typical_of(&s, level).unwrap_or_else(|| vec![level]);
                plans.push((id, s.number.clone(), levels));
            }
            if !part {
                whole.push((id, v.view));
            }
            if set {
                all.push((vid, id, v.view, part));
            }
        }
    }
    let mut out = BTreeMap::new();
    for (vid, on, view, part) in all {
        let from = match (view, part) {
            (ViewRef::Plan { level, .. }, true) => plans.iter().find(|p| p.2.contains(&level)).map(|p| p.0),
            (ViewRef::View(v), true) => whole.iter().find(|w| w.1 == ViewRef::View(v)).map(|w| w.0),
            (ViewRef::View(_), false) => plans.first().map(|p| p.0),
            _ => None,
        };
        if let Some(sheet) = from.filter(|s| *s != on) {
            out.insert(vid, (sheet, numbers.get(&sheet).cloned().unwrap_or_default()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tile_tests {
    use super::on_tile;

    #[test]
    fn a_link_shows_on_every_page_that_shows_its_rectangle() {
        let r = [400.0, 10.0, 30.0, 20.0];
        assert_eq!(on_tile(r, [0.0, 0.0], (420.0, 297.0)), Some([400.0, 10.0, 20.0, 20.0]));
        assert_eq!(on_tile(r, [410.0, 0.0], (420.0, 297.0)), Some([0.0, 10.0, 20.0, 20.0]));
        assert_eq!(on_tile(r, [0.0, 287.0], (420.0, 297.0)), None);
    }
}

#[cfg(test)]
mod origin_tests {
    use ddc_model::{Model, SectionSpec, SheetDef, ViewKind, ViewRef, ViewportDef};

    #[test]
    fn a_detail_names_the_sheet_of_the_set_not_a_hand_sheet() {
        let mut m = Model::open(":memory:").unwrap();
        let spec = SectionSpec { kind: ViewKind::Section, name: "1".into(), a: (0.0, -1.0), b: (0.0, 1.0), depth: 5.0, far_clip: false, steps: vec![] };
        let view = ViewRef::View(m.add_view_def(&spec).unwrap());
        let mut on = |number: &str, fields: &[(&str, &str)]| {
            let mut s = SheetDef::new(number, "S");
            s.fields.extend(fields.iter().map(|f| (f.0.to_string(), f.1.to_string())));
            let sheet = m.add_sheet(&s).unwrap();
            let vp = ViewportDef { sheet, view, scale: 50.0, center: (100.0, 100.0), crop: None, title: "1".into() };
            (sheet, m.add_viewport(&vp).unwrap())
        };
        on("A-000", &[]);
        let set = on("A-100", &[(ddc_model::DSET_FIELD, "sections:1")]);
        let detail = on("A-500", &[(ddc_model::DSET_FIELD, "details:1"), (ddc_model::DSET_CONTENT, "detail")]);
        assert_eq!(super::origins(&m).unwrap().get(&detail.1), Some(&(set.0, "A-100".to_string())));
    }
}
