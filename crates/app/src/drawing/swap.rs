// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Exchange of an underlay for a newer version of its file: the new content takes the place,
//! scale, level and display of the old one. Hand edits go along where the new version still has
//! the piece; otherwise it is asked first. One undo step.

use std::path::PathBuf;
use std::sync::Arc;

use ddc_io::drawing_model::Underlay;

use super::history::Step;
use super::keep::{self, Base, Kept};
use super::{canon_layers, Drawing, Drawings};

fn size(u: &Underlay) -> Option<f64> {
    u.bbox()
        .map(|(a, b)| (b.0 - a.0).hypot(b.1 - a.1))
        .filter(|s| s.is_finite() && *s > 0.0)
}

/// Metres per unit for the new version, read at `own`: those of the old one, scale included,
/// unless the new file is drawn in other units and only `own` gives it a like size.
fn unit_for(old: &Drawing, new: &Underlay, own: f64) -> f64 {
    let (Some(o), Some(n)) = (size(&old.u), size(new)) else {
        return old.unit;
    };
    let off = |unit: f64| (n * unit / own / o).ln().abs();
    if off(own) < 2f64.ln() && off(old.unit) > 5f64.ln() {
        own
    } else {
        old.unit
    }
}

/// A version ready to take the place of drawing `id`.
pub struct Ready {
    id: u64,
    /// Edit generation of the drawing it was made for.
    gen: u64,
    new: Box<Drawing>,
    /// Hand edits that have no place in it.
    lost: usize,
    /// Edits made before the drawing was last opened are not known.
    unknown: bool,
    /// Page taken and pages in the file, when the page of the old version is not there.
    page: Option<(usize, usize)>,
}

/// What became of an exchange.
pub enum Offer {
    Said(String),
    /// Something would be lost: [`Drawings::swap_asks`] says what, [`Drawings::swap_answer`] ends it.
    Asked,
    Gone,
}

impl Drawings {
    /// `u` (m, read at `unit` metres per unit) in the place of drawing `k`, hand edits included;
    /// or why not.
    fn version_of(&self, k: usize, mut u: Underlay, unit: f64, path: PathBuf) -> Result<Ready, String> {
        let name = path.file_name().map_or_else(
            || crate::tr("dlg.dw.default_name", &[]),
            |n| n.to_string_lossy().to_string(),
        );
        if u.bbox().is_none() && u.texts.is_empty() {
            return Err(crate::tr("dwg_edit.swap_empty", &[("name", &name)]));
        }
        canon_layers(&mut u);
        let d = &self.list[k];
        let fit = unit_for(d, &u, unit);
        if fit != unit {
            u.scale((0.0, 0.0), fit / unit);
        }
        u.transform((0.0, 0.0), d.rot, (d.offset.x, d.offset.y));
        let kept = Kept { page: d.kept.page, prev: Some(Arc::new(Base::of(d))), ..Default::default() };
        let mut lost = 0;
        if let Some(base) = d.kept.base.get() {
            let mut before = base.placed(d);
            let plain = Base { u: u.clone(), unit: fit, offset: d.offset, rot: d.rot };
            let map = keep::whole_map(&before, &d.u);
            if let Some(xf) = &map {
                keep::map_all(&mut before, xf);
                keep::map_all(&mut u, xf);
            }
            let e = keep::edits(&before, &d.u);
            lost = keep::merge(&mut u, &before, &d.u, &e);
            if map.is_some() || !e.is_empty() {
                let _ = kept.base.set(Arc::new(plain));
            }
        }
        let gen = d.next_gen + 1;
        let mut new = Drawing {
            id: d.id,
            name,
            path: Some(path),
            level: d.level,
            u,
            unit: fit,
            offset: d.offset,
            rot: d.rot,
            layers: d.layers.clone(),
            visible: d.visible,
            halftone: d.halftone,
            on_sheets: d.on_sheets,
            print_grey: d.print_grey,
            idx: d.idx.clone(),
            cur_layer: d.cur_layer.clone(),
            dirty: false,
            gen,
            saved_gen: gen,
            next_gen: gen,
            parked: d.parked.clone(),
            kept,
        };
        for l in &mut new.layers {
            if let Some(f) = new.u.layers.iter().find(|f| f.name == l.name) {
                l.file_color = f.color;
            }
        }
        new.sync_layers();
        Ok(Ready { id: d.id, gen: d.gen, new: Box::new(new), lost, unknown: d.kept.unknown, page: None })
    }

    fn put_version(&mut self, k: usize, r: Ready) -> String {
        let mut new = *r.new;
        let d = &self.list[k];
        // the question may have stood while the display was changed
        (new.level, new.visible, new.halftone) = (d.level, d.visible, d.halftone);
        (new.on_sheets, new.print_grey) = (d.on_sheets, d.print_grey);
        for l in &mut new.layers {
            if let Some(o) = d.layers.iter().find(|o| o.name == l.name) {
                (l.visible, l.frozen, l.color, l.halftone) = (o.visible, o.frozen, o.color, o.halftone);
            }
        }
        let said = super::summary(&new.name, &new.u, new.layers.len(), new.unit);
        let old = std::mem::replace(&mut self.list[k], new);
        let hash = self.source_hash(r.id, None);
        self.steps.push(Step::version(old, hash));
        self.version_changed(k);
        format!("{} {said}", crate::tr("dwg_edit.swap_done", &[]))
    }

    /// Put `u` (m, read at `unit` metres per unit) in the place of drawing `id`, asking nothing.
    /// Returns what to say; `None` when the drawing is gone.
    pub fn swap_version(&mut self, id: u64, u: Underlay, unit: f64, path: PathBuf) -> Option<String> {
        let k = self.list.iter().position(|d| d.id == id)?;
        Some(match self.version_of(k, u, unit, path) {
            Ok(r) => self.put_version(k, r),
            Err(why) => why,
        })
    }

    /// As [`Self::swap_version`], but asks first when something would be lost. `page` is the page
    /// the content is from (from 0) and the number of pages, for a PDF.
    pub fn swap_offer(&mut self, id: u64, u: Underlay, unit: f64, path: PathBuf, page: Option<(usize, usize)>) -> Offer {
        self.swap_ask = None;
        let Some(k) = self.list.iter().position(|d| d.id == id) else {
            return Offer::Gone;
        };
        let mut r = match self.version_of(k, u, unit, path) {
            Ok(r) => r,
            Err(why) => return Offer::Said(why),
        };
        r.page = page.filter(|p| self.list[k].kept.page.is_some_and(|old| old != p.0));
        r.new.kept.page = page.map(|p| p.0);
        if r.lost == 0 && !r.unknown && r.page.is_none() {
            return Offer::Said(self.put_version(k, r));
        }
        self.swap_ask = Some(r);
        Offer::Asked
    }

    /// The file waiting for an answer and what its exchange would cost. An edit of the drawing
    /// meanwhile takes the question back.
    pub fn swap_asks(&mut self) -> Option<Vec<String>> {
        let r = self.swap_ask.as_ref()?;
        if !self.list.iter().any(|d| d.id == r.id && d.gen == r.gen) {
            self.swap_ask = None;
            return None;
        }
        let mut lines = vec![r.new.name.clone()];
        if let Some((n, of)) = r.page {
            let (n, of) = ((n + 1).to_string(), of.to_string());
            lines.push(crate::tr("dwg_edit.swap_page", &[("n", &n), ("m", &of)]));
        }
        if r.lost > 0 {
            lines.push(crate::tr("dwg_edit.swap_lost", &[("n", &r.lost.to_string())]));
        }
        if r.unknown {
            lines.push(crate::tr("dwg_edit.swap_unknown", &[]));
        }
        Some(lines)
    }

    /// Ends the question: exchanged when `yes`, else the old version stays.
    pub fn swap_answer(&mut self, yes: bool) -> Option<String> {
        let r = self.swap_ask.take().filter(|_| yes)?;
        let k = self.list.iter().position(|d| d.id == r.id && d.gen == r.gen)?;
        Some(self.put_version(k, r))
    }

    /// Pick and recognition of drawing `k` index its old content.
    pub(super) fn version_changed(&mut self, k: usize) {
        if self.pick.as_ref().is_some_and(|p| p.0 == k) {
            self.pick = None;
        }
        if self.recog.as_ref().is_some_and(|r| r.drawing == k) {
            self.recog = None;
        }
        self.edit.align.run = None;
        self.touch();
    }
}

#[cfg(test)]
mod tests {
    use super::super::Origin;
    use super::*;
    use crate::editor::Editor;
    use ddc_geom::v2;
    use ddc_io::drawing_model::{ULayer, ULine};

    /// An L of two lines, `w` by `h` drawing units from (x, y), read at `unit`, on two layers.
    fn plan(x: f64, y: f64, w: f64, h: f64, unit: f64, second: &str) -> Underlay {
        let mut u = Underlay::default();
        for n in ["Walls", second] {
            u.layers.push(ULayer {
                name: n.into(),
                color: None,
                off: false,
                frozen: false,
                linetype: String::new(),
                weight_mm: 0.0,
            });
        }
        let p = |a: f64, b: f64| ((x + a) * unit, (y + b) * unit);
        for (l, a, b) in [("Walls", p(0.0, 0.0), p(w, 0.0)), (second, p(w, 0.0), p(w, h))] {
            u.lines.push(ULine { layer: l.into(), a, b, dashed: false, pen: 0 });
        }
        u
    }

    fn placed() -> (Editor, Drawings) {
        let ed = Editor::new_in_memory().unwrap();
        let mut ds = Drawings::default();
        let u = plan(0.0, 0.0, 10_000.0, 5_000.0, 0.001, "Doors");
        ds.add_underlay(u, 0.001, "a.dxf", Some("a.dxf".into()), ed.level, Origin::AsIs, v2(3.0, 4.0));
        (ed, ds)
    }

    fn end(ds: &Drawings) -> (f64, f64) {
        ds.list[0].u.lines[0].b
    }

    fn at(got: (f64, f64), x: f64, y: f64) {
        assert!((got.0 - x).abs() < 1e-9 && (got.1 - y).abs() < 1e-9, "{got:?} for ({x}, {y})");
    }

    #[test]
    fn a_newer_version_takes_the_place_scale_and_layer_settings_and_undo_returns() {
        let (mut ed, mut ds) = placed();
        ds.list[0].layers[0].visible = false;
        ds.list[0].halftone = true;
        // twice as large about (3, 4), then a quarter turn about it
        ds.place_whole(0, v2(3.0, 4.0), 2.0, std::f64::consts::FRAC_PI_2, v2(3.0, 4.0));
        at(end(&ds), 3.0, 24.0);
        let (id, before) = (ds.list[0].id, ds.list[0].u.clone());
        // the new version is 1 m longer and has windows in place of doors
        let said = ds.swap_version(id, plan(0.0, 0.0, 11_000.0, 5_000.0, 0.001, "Windows"), 0.001, "b.dxf".into());
        assert!(said.is_some());
        let d = &ds.list[0];
        at(end(&ds), 3.0, 26.0);
        assert_eq!((d.name.as_str(), d.id, d.halftone, d.dirty), ("b.dxf", id, true, false));
        let shown: Vec<_> = d.layers.iter().map(|l| (l.name.as_str(), l.visible)).collect();
        assert_eq!(shown, [("Walls", false), ("Windows", true)]);
        ds.sync_undo(&mut ed);
        ed.undo();
        ds.sync_undo(&mut ed);
        assert_eq!((&ds.list[0].u, ds.list[0].name.as_str()), (&before, "a.dxf"));
        ed.redo();
        ds.sync_undo(&mut ed);
        at(end(&ds), 3.0, 26.0);
    }

    #[test]
    fn a_newer_version_in_other_units_keeps_its_size() {
        let (_, mut ds) = placed();
        let id = ds.list[0].id;
        // the same plan in metres, its file says so
        ds.swap_version(id, plan(0.0, 0.0, 10.0, 5.0, 1.0, "Doors"), 1.0, "b.dxf".into()).unwrap();
        at(end(&ds), 13.0, 4.0);
        assert_eq!(ds.list[0].unit, 1.0);
        // read in the wrong unit: the one chosen before stays
        ds.swap_version(id, plan(0.0, 0.0, 12.0, 5.0, 0.0254, "Doors"), 0.0254, "c.dxf".into()).unwrap();
        at(end(&ds), 15.0, 4.0);
    }

    /// Two storeys' worth of lines: `n` walls of 10 m, one a metre, and a text.
    fn rows(n: usize, text: &str) -> Underlay {
        let mut u = plan(0.0, 0.0, 10.0, 5.0, 1.0, "Doors");
        u.lines.clear();
        for i in 0..n {
            let y = i as f64;
            u.lines.push(ULine { layer: "Walls".into(), a: (0.0, y), b: (10.0, y), dashed: false, pen: 0 });
        }
        u.texts.push(ddc_io::drawing_model::UText {
            layer: "Doors".into(),
            pos: (2.0, 0.5),
            height: 0.2,
            rotation: 0.0,
            text: text.into(),
            pen: 0,
            fmt: Default::default(),
        });
        u
    }

    fn placed_rows(n: usize) -> (Editor, Drawings, u64) {
        let ed = Editor::new_in_memory().unwrap();
        let mut ds = Drawings::default();
        ds.add_underlay(rows(n, "T1"), 1.0, "a.dxf", Some("a.dxf".into()), ed.level, Origin::AsIs, v2(0.0, 0.0));
        let id = ds.list[0].id;
        (ed, ds, id)
    }

    fn pick(ds: &mut Drawings, lines: Vec<usize>, texts: Vec<usize>) {
        ds.pick = Some((0, ddc_io::drawing_model::Pick { lines, texts, ..Default::default() }));
    }

    #[test]
    fn a_mirrored_underlay_stays_mirrored_with_its_newer_version() {
        let (_, mut ds, id) = placed_rows(4);
        pick(&mut ds, (0..4).collect(), vec![0]);
        // across the vertical line x = 10: (0, y) goes to (20, y)
        ds.apply_mirror(v2(10.0, 0.0), v2(10.0, 1.0), false).unwrap();
        // five rows now, and the text says more
        ds.swap_version(id, rows(5, "T1 new"), 1.0, "b.dxf".into()).unwrap();
        let u = &ds.list[0].u;
        assert_eq!(u.lines.len(), 5);
        at(u.lines[4].a, 20.0, 4.0);
        at(u.lines[4].b, 10.0, 4.0);
        at(u.texts[0].pos, 18.0, 0.5);
        // and with the one after it
        ds.swap_version(id, rows(6, "T1"), 1.0, "c.dxf".into()).unwrap();
        at(ds.list[0].u.lines[5].a, 20.0, 5.0);
    }

    #[test]
    fn hand_edits_go_along_where_the_new_version_has_the_piece() {
        let (_, mut ds, id) = placed_rows(5);
        // row 1 goes, row 2 moves up by 0.3, a line is added as a copy of row 3 moved by 0.5
        pick(&mut ds, vec![2], vec![]);
        ds.xf = (0.0, 0.3, 0.0);
        ds.apply_xf(false, false);
        pick(&mut ds, vec![3], vec![]);
        ds.xf = (0.0, 0.5, 0.0);
        ds.apply_xf(false, true);
        pick(&mut ds, vec![1], vec![]);
        ds.delete_pick();
        let Offer::Said(_) = ds.swap_offer(id, rows(7, "T1"), 1.0, "b.dxf".into(), None) else {
            panic!("nothing is lost, nothing is asked")
        };
        let mut y: Vec<i64> = ds.list[0].u.lines.iter().map(|l| (l.a.1 * 10.0).round() as i64).collect();
        y.sort();
        assert_eq!(y, [0, 23, 30, 35, 40, 50, 60]);
    }

    #[test]
    fn edits_without_their_piece_are_counted_before_the_exchange() {
        let (_, mut ds, id) = placed_rows(5);
        for i in [3, 4] {
            pick(&mut ds, vec![i], vec![]);
            ds.xf = (0.0, 0.3, 0.0);
            ds.apply_xf(false, false);
        }
        let before = ds.list[0].u.clone();
        // rows 3 and 4 are not in the new version
        let Offer::Asked = ds.swap_offer(id, rows(3, "T1"), 1.0, "b.dxf".into(), None) else {
            panic!("two edits would go without a word")
        };
        let asks = ds.swap_asks().unwrap();
        assert!(asks.iter().any(|l| *l == crate::tr("dwg_edit.swap_lost", &[("n", "2")])), "{asks:?}");
        assert_eq!(ds.list[0].u, before, "the question changes nothing");
        assert!(ds.swap_answer(false).is_none());
        assert!(ds.swap_asks().is_none());
        assert_eq!((&ds.list[0].u, ds.list[0].name.as_str()), (&before, "a.dxf"));
        ds.swap_offer(id, rows(3, "T1"), 1.0, "b.dxf".into(), None);
        assert!(ds.swap_answer(true).is_some());
        assert_eq!((ds.list[0].u.lines.len(), ds.list[0].name.as_str()), (3, "b.dxf"));
    }

    #[test]
    fn hand_edits_are_known_again_after_the_project_was_opened() {
        let (_, mut ds, _) = placed_rows(4);
        pick(&mut ds, (0..4).collect(), vec![0]);
        ds.apply_mirror(v2(10.0, 0.0), v2(10.0, 1.0), false).unwrap();
        pick(&mut ds, vec![1], vec![]);
        ds.delete_pick();
        let rows_now = ds.rows();
        let mut back = Drawings::default();
        back.load_rows(rows_now.clone());
        assert_eq!(back.list[0].u, ds.list[0].u);
        assert_eq!(back.rows(), rows_now, "stored again as it was");
        let id = back.list[0].id;
        assert!(matches!(back.swap_offer(id, rows(5, "T1"), 1.0, "b.dxf".into(), None), Offer::Said(_)));
        let u = &back.list[0].u;
        let mut y: Vec<i64> = u.lines.iter().map(|l| l.a.1.round() as i64).collect();
        y.sort();
        assert_eq!(y, [0, 2, 3, 4], "row 1 stays deleted");
        assert!(u.lines.iter().all(|l| (l.a.0 - 20.0).abs() < 1e-6), "mirrored");
        // a file of an older version does not tell: it is said
        let mut old = rows_now;
        let mut v: serde_json::Value = serde_json::from_str(&old[0].layers).unwrap();
        v[0].as_object_mut().unwrap().remove("kept");
        old[0].layers = v.to_string();
        let mut back = Drawings::default();
        back.load_rows(old);
        let id = back.list[0].id;
        assert!(matches!(back.swap_offer(id, rows(5, "T1"), 1.0, "b.dxf".into(), None), Offer::Asked));
        assert!(back.swap_asks().unwrap().contains(&crate::tr("dwg_edit.swap_unknown", &[])));
    }

    #[test]
    fn a_page_the_new_file_lacks_is_said_before_the_exchange() {
        let (_, mut ds, id) = placed_rows(3);
        ds.list[0].kept.page = Some(2);
        assert!(matches!(ds.swap_offer(id, rows(3, "T1"), 1.0, "b.pdf".into(), Some((1, 2))), Offer::Asked));
        let want = crate::tr("dwg_edit.swap_page", &[("n", "2"), ("m", "2")]);
        assert!(ds.swap_asks().unwrap().contains(&want));
        ds.swap_answer(true).unwrap();
        assert_eq!(ds.list[0].kept.page, Some(1));
        assert!(matches!(ds.swap_offer(id, rows(3, "T1"), 1.0, "c.pdf".into(), Some((1, 4))), Offer::Said(_)));
    }

    #[test]
    fn an_empty_version_leaves_the_old_one() {
        let (_, mut ds) = placed();
        let (id, before) = (ds.list[0].id, ds.list[0].u.clone());
        assert!(ds.swap_version(id, Underlay::default(), 0.001, "b.dxf".into()).is_some());
        assert_eq!((&ds.list[0].u, ds.list[0].name.as_str()), (&before, "a.dxf"));
        assert!(ds.swap_version(id + 9, Underlay::default(), 0.001, "b.dxf".into()).is_none());
    }
}
