// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Align a whole underlay by two points: two points of the drawing, then the places where they
//! belong. Works for pictures and scans too, which have no lines to pick. One undo step.

use ddc_geom::V2;
use ddc_ui::widgets::{self, field::format_number, Button, NumberFormat, TextField};
use egui::{self, Color32, Painter, Pos2, RichText, Stroke};

use super::Drawings;
use crate::editor::Editor;
use crate::expr_field::Scope;
use crate::snap::SnapKind;
use crate::status::Severity;
use crate::units::{edit_length_mark, parse_edit_length_lang, DecimalMark, Units};

/// Two points closer than this (m) give no direction.
const SAME: f64 = 1e-6;
const NUM_W: f32 = 96.0;

fn tr(key: &str) -> String {
    crate::tr(key, &[])
}

#[derive(Default)]
pub struct AlignUi {
    /// Drawing id and the points clicked so far: two of the drawing, then their places.
    pub run: Option<(u64, Vec<V2>)>,
    /// Move and turn only.
    pub keep_scale: bool,
    len_text: String,
}

impl Drawings {
    fn align_on(&self, level: i64) -> Option<(usize, &[V2])> {
        let (id, pts) = self.edit.align.run.as_ref()?;
        let d = self.list.get(self.sel)?;
        (d.id == *id && d.level == level && d.visible).then_some((self.sel, pts.as_slice()))
    }

    /// Where a click at `p` lands: on the drawing for its own points; for a place the model goes
    /// first, then the other drawings.
    fn align_snap(&self, ed: &Editor, p: V2, tol: f64, own: bool) -> (V2, SnapKind) {
        let id = self.edit.align.run.as_ref().map_or(0, |r| r.0);
        if !own {
            let model = ed.snap_list(p, None, tol, None).into_iter().find(|s| s.kind != SnapKind::Free);
            if let Some(s) = model {
                return (s.p, s.kind);
            }
        }
        self.snap_among(ed.level, p, tol, &|d| (d == id) == own)
    }

    /// Click while aligning. `true` when the click was taken.
    pub fn align_click(&mut self, ed: &mut Editor, p: V2, tol: f64) -> bool {
        let Some((i, pts)) = self.align_on(ed.level) else {
            return false;
        };
        let n = pts.len();
        let before = (n % 2 == 1).then(|| pts[n - 1]);
        let (q, _) = self.align_snap(ed, p, tol, n < 2);
        if before.is_some_and(|b| (q - b).len() < SAME) {
            ed.say(Severity::Refusal, tr("dwg_edit.align_same"));
            return true;
        }
        let Some((_, pts)) = self.edit.align.run.as_mut() else {
            return false;
        };
        pts.push(q);
        if let [a, b, c, d] = pts[..] {
            let keep = self.edit.align.keep_scale;
            let said = self.align_to(i, [a, b], [c, d], keep);
            ed.say(Severity::Info, said);
        }
        true
    }

    /// Drawing `i` with `from[0]` on `to[0]` and `from[1]` towards `to[1]`. The run ends.
    fn align_to(&mut self, i: usize, from: [V2; 2], to: [V2; 2], keep_scale: bool) -> String {
        let (f, t) = (from[1] - from[0], to[1] - to[0]);
        let k = if keep_scale { 1.0 } else { t.len() / f.len() };
        let rot = f.cross(t).atan2(f.dot(t));
        self.place_whole(i, from[0], k, rot, to[0]);
        self.edit.align.run = None;
        let nf = NumberFormat::for_lang(crate::ui_lang());
        let (k, deg) = (format_number(k, 4, nf), format_number(rot.to_degrees(), 2, nf));
        crate::tr("dwg_edit.align_done", &[("k", &k), ("deg", &deg)])
    }

    /// The first two points are really `len` metres apart: scaled about the first one.
    pub fn align_len(&mut self, len: f64) -> Option<String> {
        let (id, pts) = self.edit.align.run.clone()?;
        let [a, b] = pts[..] else { return None };
        let i = self.list.iter().position(|d| d.id == id)?;
        let to = a + (b - a) * (len / (b - a).len());
        Some(self.align_to(i, [a, b], [a, to], false))
    }

    /// The clicked points, each pair joined, and the snapped cursor.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_align(
        &self,
        p: &Painter,
        to_s: &dyn Fn(V2) -> Pos2,
        ed: &Editor,
        accent: Color32,
        hover: Option<V2>,
        tol: f64,
        ov: &crate::overlay::Palette,
    ) {
        let Some((_, pts)) = self.align_on(ed.level) else {
            return;
        };
        let mut pts = pts.to_vec();
        if let Some((h, kind)) = hover.map(|h| self.align_snap(ed, h, tol, pts.len() < 2)) {
            crate::overlay::snap_glyph(p, to_s(h), crate::plan_view::snap_glyph(kind), ov);
            pts.push(h);
        }
        for pair in pts.chunks(2) {
            if let [a, b] = pair {
                p.line_segment([to_s(*a), to_s(*b)], Stroke::new(2.0, accent));
            }
        }
        for q in &pts {
            p.circle_filled(to_s(*q), 3.0, accent);
        }
    }

    /// The tool in the layers window. Returns a status line.
    pub(super) fn align_ui(&mut self, ui: &mut egui::Ui, units: Units) -> Option<String> {
        let id = self.list.get(self.sel)?.id;
        let stale = self.edit.align.run.as_ref().is_some_and(|r| r.0 != id);
        if stale || self.edit.draw.is_some() || self.pick_mode {
            self.edit.align.run = None;
        }
        let th = ddc_ui::theme::of(ui.ctx());
        let mut on = self.edit.align.run.is_some();
        if widgets::checkbox(ui, &th, &mut on, &tr("dwg_edit.align"))
            .on_hover_text(tr("dwg_edit.align_tip"))
            .changed()
        {
            self.edit.align.run = on.then(|| (id, vec![]));
            self.edit.align.len_text.clear();
            if on {
                self.edit.draw = None;
                self.pick_mode = false;
                self.pick = None;
                self.trace = None;
                self.rearm_tool();
            }
        }
        let pts = self.edit.align.run.as_ref()?.1.clone();
        let (key, n) = if pts.len() < 2 {
            ("dwg_edit.align_from", pts.len() + 1)
        } else {
            ("dwg_edit.align_to", pts.len() - 1)
        };
        ui.label(RichText::new(crate::tr(key, &[("n", &n.to_string())])).color(th.sem().text_secondary));
        widgets::checkbox(ui, &th, &mut self.edit.align.keep_scale, &tr("dwg_edit.align_keep"));
        let [a, b] = pts[..] else { return None };
        let ru = crate::ui_is_ru();
        let mark = crate::units::flag_mark(ru);
        if self.edit.align.len_text.is_empty() {
            self.edit.align.len_text = edit_length_mark((b - a).len(), units, mark);
        }
        let mut said = None;
        ui.horizontal(|ui| {
            let name = tr("dwgmir.len");
            let lbl = ui.label(&name);
            let typed = self.align_typed(units, mark);
            let unit = match units {
                Units::Metric => tr("unit_fmt.unit.mm"),
                Units::Imperial => String::new(),
            };
            TextField::new(&mut self.edit.align.len_text)
                .id_salt("dwg.align.len")
                .labelled_by(lbl.id, &name)
                .unit(&unit)
                .right_aligned()
                .width(NUM_W)
                .error(typed.is_none())
                .error_text(&tr("dwgmir.st.len_parse"))
                .show(ui, &th);
            if Button::secondary(&tr("dwgmir.len_apply")).small().show(ui, &th).clicked() {
                said = match self.align_typed(units, mark) {
                    Some(len) => self.align_len(len),
                    None => Some(unread_len()),
                };
            }
        });
        said
    }

    fn align_typed(&self, units: Units, mark: DecimalMark) -> Option<f64> {
        parse_edit_length_lang(&self.edit.align.len_text, units, &Scope::none(), mark)
            .ok()
            .filter(|t| t.is_finite() && *t > 0.0)
    }
}

/// The refusal of an unreadable typed length, led by the field name.
fn unread_len() -> String {
    let field = tr(crate::units::UnitField::Distance.key());
    crate::tr("unit_fmt.units.in_field", &[("field", &field), ("why", &tr("dwgmir.st.len_parse"))])
}

#[cfg(test)]
mod tests {
    use super::super::Origin;
    use super::*;
    use ddc_geom::v2;
    use ddc_io::drawing_model::{UImage, Underlay};

    /// A scan of 10 x 10 m: a picture and nothing else.
    fn scan() -> (Editor, Drawings) {
        let ed = Editor::new_in_memory().unwrap();
        let mut u = Underlay::default();
        u.images.push(UImage {
            layer: "0".into(),
            corners: [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)],
            uv: [(0.0, 0.0), (1.0, 1.0)],
            path: "scan.png".into(),
            data: Default::default(),
        });
        let mut ds = Drawings::default();
        ds.add_underlay(u, 0.1, "scan.png", None, ed.level, Origin::AsIs, v2(0.0, 0.0));
        ds.edit.align.run = Some((ds.list[0].id, vec![]));
        (ed, ds)
    }

    fn corners(ds: &Drawings) -> [(f64, f64); 4] {
        ds.list[0].u.images[0].corners
    }

    fn near(got: [(f64, f64); 4], want: [(f64, f64); 4]) {
        for (g, w) in got.iter().zip(want) {
            assert!((g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9, "{got:?} for {want:?}");
        }
    }

    #[test]
    fn a_scan_is_moved_turned_and_scaled_by_two_points() {
        let (mut ed, mut ds) = scan();
        let before = corners(&ds);
        // the lower edge (0,0)-(10,0) belongs to (50,50)-(50,70): twice as long, a quarter turn
        for p in [v2(0.0, 0.0), v2(10.0, 0.0), v2(50.0, 50.0), v2(50.0, 70.0)] {
            assert!(ds.align_click(&mut ed, p, 0.01));
        }
        near(corners(&ds), [(50.0, 50.0), (50.0, 70.0), (30.0, 70.0), (30.0, 50.0)]);
        assert!((ds.list[0].unit - 0.2).abs() < 1e-12);
        assert!(ds.edit.align.run.is_none(), "the tool is done");
        assert!(!ds.align_click(&mut ed, v2(0.0, 0.0), 0.01));
        ds.sync_undo(&mut ed);
        ed.undo();
        ds.sync_undo(&mut ed);
        near(corners(&ds), before);
        assert!((ds.list[0].unit - 0.1).abs() < 1e-12);
    }

    #[test]
    fn a_scan_takes_the_real_distance_of_two_points_or_keeps_its_scale() {
        let (mut ed, mut ds) = scan();
        ds.align_click(&mut ed, v2(2.0, 0.0), 0.01);
        ds.align_click(&mut ed, v2(6.0, 0.0), 0.01);
        // 4 m on the scan are 6 m: 1.5 times about (2, 0)
        assert!(ds.align_len(6.0).is_some());
        near(corners(&ds), [(-1.0, 0.0), (14.0, 0.0), (14.0, 15.0), (-1.0, 15.0)]);

        let (mut ed, mut ds) = scan();
        ds.edit.align.keep_scale = true;
        for p in [v2(0.0, 0.0), v2(10.0, 0.0), v2(50.0, 50.0), v2(50.0, 70.0)] {
            ds.align_click(&mut ed, p, 0.01);
        }
        near(corners(&ds), [(50.0, 50.0), (50.0, 60.0), (40.0, 60.0), (40.0, 50.0)]);
    }

    #[test]
    fn the_same_point_twice_is_refused_and_a_drawing_of_another_level_takes_no_click() {
        let (mut ed, mut ds) = scan();
        ds.align_click(&mut ed, v2(2.0, 0.0), 0.01);
        assert!(ds.align_click(&mut ed, v2(2.0, 0.0), 0.01));
        assert_eq!(ds.edit.align.run.as_ref().unwrap().1.len(), 1);
        ds.list[0].level += 1;
        assert!(!ds.align_click(&mut ed, v2(5.0, 0.0), 0.01));
    }
}
