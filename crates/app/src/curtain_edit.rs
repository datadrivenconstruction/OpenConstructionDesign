// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Curtain-wall editor on the elevation: click a grid segment to remove/restore it, a panel to
//! select it (Shift adds to the selection), "Merge" joins the selected adjacent panels,
//! panel and mullion types per segment from lists, the lock on a line pins/unpins it,
//! "Even spacing" redistributes unpinned lines. Logic: `ddc_geom::curtain_edit`.

use crate::ui_kit::Tokens;
use ddc_geom::curtain::{Axis, Section};
use ddc_geom::curtain_edit::{CurtainEdit, PanelType, Seg};
use ddc_geom::v2;
use egui::{self, Pos2, Rect, Stroke};

/// What is under the cursor on the elevation (coordinates: s along the axis, z height).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Seg(Seg),
    Cell(usize, usize),
    Pin(bool, usize),
}

pub struct CurtainEditor {
    pub axis: Axis,
    pub e: CurtainEdit,
    pub sel: Vec<(usize, usize)>,
    pub sel_seg: Option<Seg>,
    pub status: Option<String>,
    /// Grid line tool: `Some(true)` adds vertical (u) lines, `Some(false)` horizontal (v) ones.
    pub line: Option<bool>,
    /// The locked line someone last tried to drag: its lock is ringed and says why.
    locked_try: Option<(bool, usize)>,
}

/// Width of the column with the buttons, points.
const SIDE: f32 = 260.0;

pub const MULLION: Section = Section::Rect { w: 0.06, d: 0.15 };

impl CurtainEditor {
    /// The window on the grid `e` of a wall with axis `axis`, nothing selected.
    pub fn new(axis: Axis, e: CurtainEdit) -> Self {
        CurtainEditor { axis, e, sel: vec![], sel_seg: None, status: None, line: None, locked_try: None }
    }

    pub fn demo() -> Self {
        let axis = Axis::new(v2(0.0, 0.0), v2(7.5, 0.0), 0.0).unwrap_or_else(|_| unreachable!());
        let mut e = CurtainEdit::new(
            vec![0.0, 1.5, 3.0, 4.5, 6.0, 7.5],
            vec![0.0, 1.2, 2.4, 3.6],
            MULLION,
            Section::Rect { w: 0.08, d: 0.2 },
        );
        let _ = e.merge((2, 0), (2, 1));
        let _ = e.set_panel((2, 0), PanelType::Door);
        let _ = e.merge((0, 2), (1, 2));
        let _ = e.set_panel((0, 2), PanelType::Solid);
        let _ = e.set_panel((4, 1), PanelType::Window);
        let _ = e.set_panel((3, 2), PanelType::Empty);
        let _ = e.set_mullion((false, 1, 4), Section::Circle { d: 0.1 });
        let _ = e.pin(true, 2, true);
        e.corner = [Some(Section::Rect { w: 0.12, d: 0.12 }), None];
        CurtainEditor {
            axis,
            e,
            sel: vec![(4, 0)],
            sel_seg: Some((true, 4, 2)),
            status: None,
            line: None,
            locked_try: None,
        }
    }

    /// Hit test at an elevation point with tolerance `tol` (m): lock, then segment, then cell.
    pub fn hit(&self, s: f64, z: f64, tol: f64) -> Option<Hit> {
        let (u, v) = (&self.e.u, &self.e.v);
        let top = *v.last()?;
        if (s + 0.25).abs() < tol * 2.0 {
            let inner = v.len().saturating_sub(2);
            if let Some(k) = v.iter().skip(1).take(inner).position(|x| (x - z).abs() < tol * 2.0) {
                return Some(Hit::Pin(false, k + 1));
            }
        }
        if (z - (top + 0.25)).abs() < tol * 2.0 {
            if let Some(k) = u.iter().position(|x| (x - s).abs() < tol * 2.0) {
                return Some(Hit::Pin(true, k));
            }
        }
        let i = u.windows(2).position(|w| w[0] <= s && s <= w[1])?;
        let j = v.windows(2).position(|w| w[0] <= z && z <= w[1])?;
        if let Some(k) = u.iter().position(|x| (x - s).abs() < tol) {
            return Some(Hit::Seg((true, k, j)));
        }
        if let Some(k) = v.iter().position(|x| (x - z).abs() < tol) {
            return Some(Hit::Seg((false, k, i)));
        }
        Some(Hit::Cell(i, j))
    }

    /// Click: segment removes/restores, cell selects, lock pins/unpins.
    pub fn click(&mut self, h: Hit, add: bool) -> Result<(), String> {
        match h {
            Hit::Seg(s) => {
                self.sel_seg = Some(s);
                if self.e.removed.contains(&s) {
                    self.e.add_segment(s)
                } else {
                    self.e.remove_segment(s)
                }
            }
            Hit::Cell(i, j) => {
                if !add {
                    self.sel.clear();
                }
                self.sel.push((i, j));
                Ok(())
            }
            Hit::Pin(vert, k) => {
                let pins = if vert { &self.e.pin_u } else { &self.e.pin_v };
                let on = !pins.get(k).copied().unwrap_or(true);
                self.e.pin(vert, k, on)
            }
        }
    }

    /// Mullion type of a segment; a section put on a removed segment brings the segment back.
    pub fn set_segment(&mut self, s: Seg, sec: Section) -> Result<(), String> {
        if sec != Section::None && self.e.removed.contains(&s) {
            self.e.add_segment(s)?;
        }
        self.e.set_mullion(s, sec)
    }

    /// "Even spacing": the unpinned lines of both directions.
    pub fn even(&mut self) {
        self.e.even_out(true);
        self.e.even_out(false);
    }

    /// `at` on the step of a free drag.
    pub(crate) fn rounded(at: f64) -> f64 {
        match crate::units::active_units() {
            crate::units::Units::Metric => (at * 100.0).round() / 100.0,
            crate::units::Units::Imperial => (at / 0.00635).round() * 0.00635,
        }
    }

    /// Where a free drag of line `k` to `at` lands.
    fn snapped(&self, vertical: bool, k: usize, at: f64) -> f64 {
        self.within(vertical, k, Self::rounded(at))
    }

    /// `v` for line `k`, a drag step short of both neighbours.
    fn within(&self, vertical: bool, k: usize, v: f64) -> f64 {
        let step = match crate::units::active_units() {
            crate::units::Units::Metric => 0.01,
            crate::units::Units::Imperial => 0.0254 / 4.0,
        };
        let l = if vertical { &self.e.u } else { &self.e.v };
        match (l.get(k.wrapping_sub(1)), l.get(k + 1)) {
            (Some(a), Some(b)) => v.max(a + step).min(b - step),
            _ => v,
        }
    }

    /// Whether a drag may take line `k`; a locked one stays and says so.
    fn grab_line(&mut self, vertical: bool, k: usize) -> bool {
        let pins = if vertical { &self.e.pin_u } else { &self.e.pin_v };
        let locked = pins.get(k).copied().unwrap_or(false);
        self.locked_try = locked.then_some((vertical, k));
        if locked {
            self.status = Some(cwe_err("line is locked"));
        }
        !locked
    }

    /// Grid line `k` dropped at `at`. The drop locks nothing: only the lock does that.
    pub fn drag_line(&mut self, vertical: bool, k: usize, at: f64) -> Result<(), String> {
        self.place_line(vertical, k, Self::rounded(at))
    }

    /// A typed or snapped place, taken as it is.
    pub fn place_line(&mut self, vertical: bool, k: usize, at: f64) -> Result<(), String> {
        if !self.grab_line(vertical, k) {
            return Err("line is locked".into());
        }
        self.e.move_line(vertical, k, self.within(vertical, k, at))?;
        let _ = self.e.pin(vertical, k, false);
        self.sel_seg = None;
        Ok(())
    }

    /// Drawing area in the window, the screen point of (0, 0) and pixels per metre.
    fn face(&self, full: Rect) -> (Rect, Pos2, f32) {
        let r = Rect::from_min_max(
            full.min + egui::vec2(16.0, 36.0),
            full.max - egui::vec2(SIDE + 24.0, 24.0),
        );
        let len = self.axis.length();
        let top = *self.e.v.last().unwrap_or(&1.0);
        let k = ((r.width() - 60.0) as f64 / len).min((r.height() - 80.0) as f64 / (top + 0.5)) as f32;
        (r, Pos2::new(r.center().x - (len as f32 * k) / 2.0, r.max.y - 30.0), k)
    }

    /// New grid line over the whole wall at `at` (along the wall for u, up for v); the window's
    /// line tool and `curtain_wall.grid_lines` both add through here. Returns its number.
    pub fn add_grid_line(&mut self, vertical: bool, at: f64) -> Result<usize, String> {
        let k = self.e.add_line(vertical, at)?;
        self.sel.clear();
        self.sel_seg = None;
        Ok(k)
    }

    /// Removes inner grid line `k`; the cells on both sides become one.
    pub fn remove_grid_line(&mut self, vertical: bool, k: usize) -> Result<(), String> {
        self.e.remove_line(vertical, k)?;
        self.sel.clear();
        self.sel_seg = None;
        Ok(())
    }

    fn within_cell(&self, a: f64, b: f64, v: f64) -> Option<f64> {
        let step = match crate::units::active_units() {
            crate::units::Units::Metric => 0.01,
            crate::units::Units::Imperial => 0.0254 / 4.0,
        };
        (b - a >= 2.0 * step).then(|| v.clamp(a + step, b - step))
    }

    /// The line the tool would add at `(s, z)`: its place on the drag step and the distances to
    /// the lines on both sides.
    fn line_draft(&self, vertical: bool, s: f64, z: f64, tol: f64) -> Option<(f64, f64, f64)> {
        let Some(Hit::Cell(i, j)) = self.hit(s, z, tol) else {
            return None;
        };
        let (l, k, v) = if vertical { (&self.e.u, i, s) } else { (&self.e.v, j, z) };
        // a step off both lines; in a cell too narrow for that, where the cursor is
        let at = self.within_cell(l[k], l[k + 1], Self::rounded(v)).unwrap_or(v);
        Some((at, at - l[k], l[k + 1] - at))
    }

    /// Line tool click at `(s, z)`: on a line it removes that line, in a cell it adds a line of
    /// the tool's direction there.
    pub fn line_click(&mut self, vertical: bool, s: f64, z: f64, tol: f64) -> Result<(), String> {
        match self.hit(s, z, tol) {
            Some(Hit::Seg((v, k, _))) => self.remove_grid_line(v, k),
            Some(Hit::Cell(..)) => {
                let at = self.line_draft(vertical, s, z, tol).map_or(if vertical { s } else { z }, |d| d.0);
                self.add_grid_line(vertical, at).map(|_| ())
            }
            _ => Ok(()),
        }
    }

    /// Merge the selected cells (each with an adjacent already-merged one).
    pub fn merge_selected(&mut self) -> Result<usize, String> {
        let mut todo = self.sel.clone();
        let Some(first) = todo.first().copied() else {
            return Err(crate::tr("curtain_edit.cwe.err.nothing_selected", &[]));
        };
        let mut done = vec![first];
        todo.remove(0);
        let mut n = 0;
        while !todo.is_empty() {
            let k = todo
                .iter()
                .position(|c| {
                    done.iter()
                        .any(|d| c.0.abs_diff(d.0) + c.1.abs_diff(d.1) == 1)
                })
                .ok_or_else(|| crate::tr("curtain_edit.cwe.err.not_contiguous", &[]))?;
            let c = todo.remove(k);
            let d = *done
                .iter()
                .find(|d| c.0.abs_diff(d.0) + c.1.abs_diff(d.1) == 1)
                .unwrap_or(&first);
            if self.e.kind_of(c) != self.e.kind_of(d) || !self.same_panel(c, d) {
                self.e.merge(d, c)?;
                n += 1;
            }
            done.push(c);
        }
        Ok(n)
    }

    fn same_panel(&self, a: (usize, usize), b: (usize, usize)) -> bool {
        self.e
            .panels(&self.axis)
            .iter()
            .any(|p| p.cells.contains(&a) && p.cells.contains(&b))
    }

    pub fn set_selected_type(&mut self, t: PanelType) -> Result<(), String> {
        for c in self.sel.clone() {
            self.e.set_panel(c, t)?;
        }
        Ok(())
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let full = ui.available_rect_before_wrap();
        let p = ui.painter_at(full);
        p.rect_filled(full, 0.0, t.viewport);
        let (r, o, k) = self.face(full);
        p.rect_filled(r, t.radius as f32, t.paper);
        p.text(
            full.min + egui::vec2(16.0, 28.0),
            egui::Align2::LEFT_BOTTOM,
            &crate::tr("curtain_edit.cwe.title", &[]),
            egui::FontId::proportional(ddc_ui::theme::type_size::TITLE),
            t.text,
        );
        let len = self.axis.length();
        let top = *self.e.v.last().unwrap_or(&1.0);
        let sc = |s: f64, z: f64| Pos2::new(o.x + s as f32 * k, o.y - z as f32 * k);
        let fill = |pt: PanelType| match pt {
            PanelType::Glazed => t.mat[3],
            PanelType::Solid => t.mat[1],
            PanelType::Empty => t.paper,
            PanelType::Door => t.mat[4],
            PanelType::Window => t.mat[3].gamma_multiply(0.7),
        };
        let panels = self.e.panels(&self.axis);
        for pn in &panels {
            for &(i, j) in &pn.cells {
                let rect = Rect::from_two_pos(
                    sc(self.e.u[i], self.e.v[j]),
                    sc(self.e.u[i + 1], self.e.v[j + 1]),
                );
                p.rect_filled(rect, 0.0, fill(pn.kind));
                if self.sel.contains(&(i, j)) {
                    p.rect_filled(rect.shrink(2.0), 0.0, t.accent.gamma_multiply(0.25));
                }
            }
            let (i, j) = pn.cells[0];
            let c = sc(
                (self.e.u[i] + self.e.u[i + 1]) / 2.0,
                (self.e.v[j] + self.e.v[j + 1]) / 2.0,
            );
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                format!(
                    "{}\n{}",
                    crate::tr(&format!("curtain_props.cw.kind.{}", pn.kind.as_str()), &[]),
                    crate::unit_text::area_ui(pn.area)
                ),
                ddc_ui::typo::font(ddc_ui::theme::Role::CanvasTag),
                t.text_dim,
            );
        }
        let (nu, nv) = (self.e.u.len(), self.e.v.len());
        for vert in [true, false] {
            let lines = if vert { nu } else { nv };
            let segs = if vert { nv - 1 } else { nu - 1 };
            for line in 0..lines {
                for sg in 0..segs {
                    let s = (vert, line, sg);
                    let (a, b) = if vert {
                        (
                            sc(self.e.u[line], self.e.v[sg]),
                            sc(self.e.u[line], self.e.v[sg + 1]),
                        )
                    } else {
                        (
                            sc(self.e.u[sg], self.e.v[line]),
                            sc(self.e.u[sg + 1], self.e.v[line]),
                        )
                    };
                    let sec = self.e.section(s);
                    let w = (sec.width() as f32 * k).max(1.0);
                    let col = if self.sel_seg == Some(s) {
                        t.accent
                    } else {
                        t.cut
                    };
                    if sec == Section::None {
                        // a removed segment is a dashed ghost
                        p.add(egui::Shape::dashed_line(
                            &[a, b],
                            Stroke::new(1.0, t.beyond),
                            4.0,
                            4.0,
                        ));
                    } else {
                        p.line_segment([a, b], Stroke::new(w, col));
                        if matches!(sec, Section::Circle { .. }) {
                            p.circle_stroke(a.lerp(b, 0.5), w * 0.6, Stroke::new(1.0, t.panel));
                        }
                    }
                }
            }
        }
        for (k2, c) in self.e.corner.iter().enumerate() {
            if let Some(c) = c {
                let s = if k2 == 0 { 0.0 } else { len };
                let w = c.width() as f32 * k * 1.6;
                p.rect_filled(
                    Rect::from_two_pos(
                        sc(s, 0.0) - egui::vec2(w / 2.0, 0.0),
                        sc(s, top) + egui::vec2(w / 2.0, 0.0),
                    ),
                    0.0,
                    t.cut,
                );
            }
        }
        for (k2, x) in self.e.u.iter().enumerate() {
            let c = sc(*x, top + 0.25);
            let pinned = self.e.pin_u[k2];
            p.circle_filled(c, 7.0, if pinned { t.accent } else { t.panel });
            p.circle_stroke(c, 7.0, Stroke::new(1.0, t.border));
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                if pinned { "■" } else { "□" },
                ddc_ui::typo::font(ddc_ui::theme::Role::CanvasMicro),
                if pinned { t.sem().accent_text_on } else { t.text_dim },
            );
        }
        for (k2, z) in self.e.v.iter().enumerate().skip(1).take(nv.saturating_sub(2)) {
            let c = sc(-0.25, *z);
            let pinned = self.e.pin_v[k2];
            p.circle_filled(c, 7.0, if pinned { t.accent } else { t.panel });
            p.circle_stroke(c, 7.0, Stroke::new(1.0, t.border));
        }
        if let Some((vert, k2)) = self.locked_try {
            let c = if vert { self.e.u.get(k2).map(|x| sc(*x, top + 0.25)) } else { self.e.v.get(k2).map(|z| sc(-0.25, *z)) };
            if let Some(c) = c {
                p.circle_stroke(c, 10.0, Stroke::new(2.0, t.accent));
                p.text(
                    c + egui::vec2(12.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    cwe_err("line is locked"),
                    ddc_ui::typo::font(ddc_ui::theme::Role::CanvasTag),
                    t.text,
                );
            }
        }
        let resp = ui.interact(r, ui.id().with("cw_face"), egui::Sense::click_and_drag());
        let grab = ui.id().with("cw_grab");
        let at = |pos: Pos2| (((pos.x - o.x) / k) as f64, ((o.y - pos.y) / k) as f64);
        if resp.drag_started() && self.line.is_none() {
            let from = ui.input(|i| i.pointer.press_origin()).map(at);
            if let Some(Hit::Seg((vert, line, _))) = from.and_then(|(s, z)| self.hit(s, z, 6.0 / k as f64)) {
                let n = if vert { nu } else { nv };
                if line > 0 && line + 1 < n && self.grab_line(vert, line) {
                    ui.data_mut(|d| d.insert_temp(grab, (vert, line)));
                }
            }
        }
        // Esc drops the drag; a grab left by a closed window is forgotten
        if ui.data(|d| d.get_temp::<(bool, usize)>(grab)).is_some() {
            let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if esc || !(resp.drag_stopped() || ui.input(|i| i.pointer.any_down())) {
                ui.data_mut(|d| d.remove::<(bool, usize)>(grab));
            }
        }
        if let Some((vert, line)) = ui.data(|d| d.get_temp::<(bool, usize)>(grab)) {
            if let Some(pos) = resp.interact_pointer_pos() {
                let (s, z) = at(pos);
                let v = self.snapped(vert, line, if vert { s } else { z });
                let (a, b) = if vert { (sc(v, 0.0), sc(v, top)) } else { (sc(0.0, v), sc(len, v)) };
                p.line_segment([a, b], Stroke::new(1.5, t.accent));
                p.text(
                    pos + egui::vec2(10.0, -10.0),
                    egui::Align2::LEFT_BOTTOM,
                    crate::units::display_length(v, crate::units::active_units()),
                    ddc_ui::typo::font(ddc_ui::theme::Role::CanvasTag),
                    t.text,
                );
                if resp.drag_stopped() {
                    self.status = self.drag_line(vert, line, v).err().map(|e| cwe_err(&e));
                }
            }
            if resp.drag_stopped() {
                ui.data_mut(|d| d.remove::<(bool, usize)>(grab));
            }
        }
        if let (Some(vert), Some(pos)) = (self.line, resp.hover_pos()) {
            let (s, z) = at(pos);
            if let Some((v, before, after)) = self.line_draft(vert, s, z, 6.0 / k as f64) {
                let (a, b) = if vert { (sc(v, 0.0), sc(v, top)) } else { (sc(0.0, v), sc(len, v)) };
                p.line_segment([a, b], Stroke::new(1.0, t.accent));
                let length = |v| crate::units::display_length(v, crate::units::active_units());
                p.text(
                    pos + egui::vec2(10.0, -10.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{} | {}", length(before), length(after)),
                    ddc_ui::typo::font(ddc_ui::theme::Role::CanvasTag),
                    t.text,
                );
            }
        }
        if resp.clicked() {
            self.locked_try = None;
            if let Some(pos) = resp.interact_pointer_pos() {
                let (s, z) = (((pos.x - o.x) / k) as f64, ((o.y - pos.y) / k) as f64);
                if let Some(vert) = self.line {
                    self.status = self.line_click(vert, s, z, 6.0 / k as f64).err().map(|e| cwe_err(&e));
                } else if let Some(h) = self.hit(s, z, 6.0 / k as f64) {
                    let add = ui.input(|i| i.modifiers.shift);
                    self.status = self.click(h, add).err().map(|e| cwe_err(&e));
                }
            }
        }
        // side properties panel
        let sr = Rect::from_min_max(
            Pos2::new(full.max.x - SIDE - 12.0, full.min.y + 36.0),
            full.max - egui::vec2(12.0, 24.0),
        );
        p.rect_filled(sr, t.radius as f32, t.panel);
        p.rect_stroke(
            sr,
            t.radius as f32,
            Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(sr.shrink(10.0)));
        child.label(egui::RichText::new(crate::tr("curtain_edit.cwe.props", &[])).strong());
        child.label(crate::tr(
            "curtain_edit.cwe.counts",
            &[
                ("p", &panels.len().to_string()),
                ("m", &self.e.mullion_count().to_string()),
            ],
        ));
        child.label(crate::tr(
            "curtain_edit.cwe.mullion_len",
            &[(
                "v",
                &mullion_len_text(
                    self.e.mullion_length(&self.axis),
                    crate::units::active_units(),
                ),
            )],
        ));
        child.label(crate::tr(
            "curtain_edit.cwe.selected",
            &[("n", &self.sel.len().to_string())],
        ));
        child.horizontal_wrapped(|ui| {
            for pt in [
                PanelType::Glazed,
                PanelType::Solid,
                PanelType::Empty,
                PanelType::Door,
                PanelType::Window,
            ] {
                if ui.button(crate::tr(&format!("curtain_props.cw.kind.{}", pt.as_str()), &[])).clicked() {
                    self.status = self.set_selected_type(pt).err().map(|e| cwe_err(&e));
                }
            }
        });
        if child.button(crate::tr("curtain_edit.cwe.merge", &[])).clicked() {
            self.status = self.merge_selected().err().map(|e| cwe_err(&e));
        }
        if child.button(crate::tr("curtain_edit.cwe.even", &[])).clicked() {
            self.even();
        }
        child.horizontal_wrapped(|ui| {
            for (vert, key) in [(true, "curtain_edit.cwe.line_v"), (false, "curtain_edit.cwe.line_h")] {
                let on = self.line == Some(vert);
                // design-lint: widget (this window draws with Tokens and has no Theme for the kit)
                if ui.selectable_label(on, crate::tr(key, &[])).clicked() { // design-lint: widget
                    self.line = if on { None } else { Some(vert) };
                }
            }
        });
        if self.line.is_some() {
            child.label(crate::tr("curtain_edit.cwe.line_hint", &[]));
        }
        if let Some(s) = self.sel_seg {
            child.separator();
            let dir = crate::tr(
                if s.0 { "curtain_edit.cwe.dir.v" } else { "curtain_edit.cwe.dir.h" },
                &[],
            );
            child.label(crate::tr(
                "curtain_edit.cwe.segment",
                &[
                    ("dir", &dir),
                    ("line", &s.1.to_string()),
                    ("idx", &s.2.to_string()),
                ],
            ));
            child.horizontal(|ui| {
                for (lab, sec) in [
                    (crate::tr("curtain_edit.cwe.mull.none", &[]), Section::None),
                    ("50×150".to_string(), MULLION),
                    ("Ø100".to_string(), Section::Circle { d: 0.1 }),
                ] {
                    if ui.button(&lab).clicked() {
                        self.status = self.set_segment(s, sec).err().map(|e| cwe_err(&e));
                    }
                }
            });
        }
        if let Some(st) = &self.status {
            child.colored_label(t.accent, st);
        }
    }
}

/// Localise a `ddc_geom::curtain_edit` error by prefix; unknown text passes through.
/// Mullion length in the project's display units (unit suffix included).
pub(crate) fn mullion_len_text(len_m: f64, u: crate::units::Units) -> String {
    crate::units::display_length(len_m, u)
}

pub fn cwe_err(msg: &str) -> String {
    cwe_err_in(crate::ui_lang_now(), msg)
}

pub fn cwe_err_in(ru: bool, msg: &str) -> String {
    use crate::tr_lang as tl;
    let seg = |raw: &str| -> String {
        let n: Vec<&str> = raw
            .trim_matches(|c| c == '(' || c == ')')
            .split(", ")
            .collect();
        match n.as_slice() {
            [v, l, i] if *v == "true" || *v == "false" => {
                let key = if *v == "true" { "curtain_edit.cwe.dir.v" } else { "curtain_edit.cwe.dir.h" };
                format!("{} {l}\u{b7}{i}", tl(ru, key, &[]))
            }
            _ => raw.to_string(),
        }
    };
    let k = |key: &str, a: &[(&str, &str)]| tl(ru, &format!("curtain_edit.cwe.{key}"), a);
    if msg == "line is locked" {
        return k("locked", &[]);
    }
    if let Some(r) = msg.strip_prefix("no segment ") {
        return k("no_segment", &[("seg", &seg(r))]);
    }
    if let Some(r) = msg
        .strip_prefix("grid line at ")
        .and_then(|r| r.strip_suffix(" is outside or duplicates a line"))
    {
        return k("grid_line", &[("at", r)]);
    }
    if let Some(r) = msg.strip_prefix("line ") {
        if let Some(l) = r.strip_suffix(" is a border or missing") {
            return k("line_border", &[("line", l)]);
        }
        if let Some((l, at)) = r.split_once(" cannot move to ") {
            return k("line_move", &[("line", l), ("at", at)]);
        }
    }
    if let Some(r) = msg
        .strip_prefix("segment ")
        .and_then(|r| r.strip_suffix(" is present"))
    {
        return k("segment_present", &[("seg", &seg(r))]);
    }
    if let Some(r) = msg.strip_prefix("no line ") {
        return k("no_line", &[("line", r)]);
    }
    if let Some(r) = msg.strip_prefix("no cell ") {
        return k("no_cell", &[("cell", r)]);
    }
    match msg {
        "tilt must be within \u{b1}60\u{b0}" => k("tilt", &[]),
        "border segments cannot be removed" => k("border_remove", &[]),
        "cells are not adjacent" => k("not_adjacent", &[]),
        "door panel must reach the bottom of the wall" => k("door_bottom", &[]),
        _ => msg.to_string(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const SRC: &str = include_str!("curtain_edit.rs");

    fn keys_in(src: &str) -> Vec<String> {
        let mut v = Vec::new();
        let mut rest = src;
        while let Some(i) = rest.find("curtain_edit.") {
            let tail = &rest[i..];
            let end = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
                .unwrap_or(tail.len());
            if end > "curtain_edit.".len() && !tail[..end].ends_with('.') {
                v.push(tail[..end].to_string());
            }
            rest = &tail[end..];
        }
        v
    }

    fn prod(src: &str) -> &str {
        src.split("#[cfg(test)]").next().unwrap_or("")
    }

    #[test]
    fn qa12g_keys_present_en_ru() {
        let en: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!("../../ui/data/i18n/en/curtain_edit.json")).unwrap();
        let ru: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!("../../ui/data/i18n/ru/curtain_edit.json")).unwrap();
        let mut keys = keys_in(prod(SRC));
        keys.extend(keys_in(prod(include_str!("cw_props.rs"))));
        assert!(keys.len() > 20);
        for k in keys {
            assert!(en.contains_key(&k), "en missing {k}");
            assert!(ru.contains_key(&k), "ru missing {k}");
        }
        assert_eq!(en.len(), ru.len());
    }

    #[test]
    fn mullion_len_follows_active_units_mm() {
        let t = mullion_len_text(6.0, crate::units::Units::Metric);
        assert!(t.contains("000"), "{t}");
        assert!(!t.contains("6.00"), "{t}");
    }

    #[test]
    fn mullion_len_ft_in() {
        let t = mullion_len_text(3.048, crate::units::Units::Imperial);
        assert!(t.contains('\'') && t.contains('"'), "{t}");
    }

    #[test]
    fn mullion_len_key_has_no_hardcoded_unit() {
        for f in [
            include_str!("../../ui/data/i18n/en/curtain_edit.json"),
            include_str!("../../ui/data/i18n/ru/curtain_edit.json"),
        ] {
            let m: std::collections::BTreeMap<String, String> = serde_json::from_str(f).unwrap();
            assert!(m["curtain_edit.cwe.mullion_len"].trim_end().ends_with("{v}"));
        }
    }

    #[test]
    fn no_cyrillic_literals_in_cw_files() {
        for src in [SRC, include_str!("cw_props.rs")] {
            for l in prod(src).lines() {
                let code = l.split("//").next().unwrap_or("");
                assert!(
                    !code.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)),
                    "cyrillic literal: {l}"
                );
            }
        }
    }

    #[test]
    fn hit_and_click_cycle() {
        let mut c = CurtainEditor::demo();
        assert_eq!(c.hit(1.5, 0.5, 0.05), Some(Hit::Seg((true, 1, 0))));
        assert_eq!(c.hit(1.0, 1.2, 0.05), Some(Hit::Seg((false, 1, 0))));
        assert_eq!(c.hit(2.0, 0.5, 0.05), Some(Hit::Cell(1, 0)));
        let n = c.e.mullion_count();
        c.click(Hit::Seg((true, 1, 0)), false).unwrap();
        assert_eq!(c.e.mullion_count(), n - 1);
        c.click(Hit::Seg((true, 1, 0)), false).unwrap();
        assert_eq!(c.e.mullion_count(), n);
        assert!(c.click(Hit::Seg((true, 0, 0)), false).is_err());
        c.click(Hit::Pin(true, 3), false).unwrap();
        assert!(c.e.pin_u[3]);
    }

    #[test]
    fn a_mullion_type_brings_back_the_segment_it_is_put_on() {
        let mut c = CurtainEditor::demo();
        let s = (true, 1, 0);
        c.click(Hit::Seg(s), false).unwrap();
        c.set_segment(s, Section::Circle { d: 0.1 }).unwrap();
        assert_eq!(c.e.section(s), Section::Circle { d: 0.1 });
    }

    #[test]
    fn even_spacing_takes_both_directions() {
        let mut c = CurtainEditor::demo();
        (c.e.u[1], c.e.v[1]) = (1.0, 0.5);
        c.even();
        assert!((c.e.u[1] - 1.5).abs() < 1e-9 && (c.e.v[1] - 1.2).abs() < 1e-9, "{:?} {:?}", c.e.u, c.e.v);
        assert_eq!(c.hit(-0.25, c.e.v[1], 0.05), Some(Hit::Pin(false, 1)));
        c.click(Hit::Pin(false, 1), false).unwrap();
        assert!(c.e.pin_v[1]);
    }

    /// The pointer drags the second vertical line of the drawn window to 1.9 m.
    #[test]
    fn a_grid_line_is_dragged_with_the_mouse() {
        let mut c = CurtainEditor::demo();
        let t = crate::shell::tokens(&ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact));
        let ctx = ddc_ui::theme::headless_ctx();
        let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 700.0));
        let mut full = screen;
        let frame = |c: &mut CurtainEditor, full: &mut Rect, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    *full = ui.available_rect_before_wrap();
                    c.ui(ui, &t);
                });
            });
        };
        frame(&mut c, &mut full, vec![]);
        let (_, o, k) = c.face(full);
        let sc = |s: f64, z: f64| Pos2::new(o.x + s as f32 * k, o.y - z as f32 * k);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let (from, to) = (sc(1.5, 0.6), sc(1.9, 0.6));
        frame(&mut c, &mut full, vec![egui::Event::PointerMoved(from)]);
        frame(&mut c, &mut full, vec![button(from, true)]);
        frame(&mut c, &mut full, vec![egui::Event::PointerMoved(to)]);
        frame(&mut c, &mut full, vec![button(to, false)]);
        assert!((c.e.u[1] - 1.9).abs() < 0.015, "{:?} {:?}", c.e.u, c.status);
        assert!(!c.e.pin_u[1] && c.e.removed == CurtainEditor::demo().e.removed);
        // Esc in the middle of the next drag leaves the line where it is
        let was = c.e.u.clone();
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        let back = sc(1.0, 0.6);
        frame(&mut c, &mut full, vec![egui::Event::PointerMoved(to)]);
        frame(&mut c, &mut full, vec![button(to, true)]);
        frame(&mut c, &mut full, vec![egui::Event::PointerMoved(back)]);
        frame(&mut c, &mut full, vec![esc]);
        frame(&mut c, &mut full, vec![button(back, false)]);
        assert_eq!(c.e.u, was);
    }

    #[test]
    fn the_line_tool_shows_the_place_first_and_lands_on_the_step() {
        let mut w = CurtainEditor::demo();
        let s = w.e.u[1] / 2.0 + 0.00123;
        let (at, before, after) = w.line_draft(true, s, 0.5, 0.02).expect("inside a cell");
        assert!(((at * 100.0).round() - at * 100.0).abs() < 1e-7, "{at}");
        assert!((before + after - w.e.u[1] + w.e.u[0]).abs() < 1e-9);
        w.line_click(true, s, 0.5, 0.02).unwrap();
        assert_eq!(w.e.u[1], at);
        let (at, before, after) = w.line_draft(true, 0.001, 0.5, 0.0005).expect("beside the line");
        assert!(at > 0.0 && before > 0.0 && after > 0.0, "{at}");
    }

    #[test]
    fn a_locked_line_is_not_dragged() {
        let mut c = CurtainEditor::demo();
        let was = c.e.u.clone();
        assert!(c.drag_line(true, 2, was[2] + 0.2).is_err());
        assert_eq!((&c.e.u, c.e.pin_u[2]), (&was, true));
        assert_eq!(c.status, Some(cwe_err("line is locked")));
        c.click(Hit::Pin(true, 2), false).unwrap();
        c.drag_line(true, 2, was[2] + 0.2).unwrap();
        assert!(c.e.u[2] > was[2] + 0.1);
    }

    #[test]
    fn a_dragged_line_stops_short_of_its_neighbour() {
        let mut c = CurtainEditor::demo();
        c.drag_line(true, 1, 99.0).unwrap();
        assert!(c.e.u[1] < c.e.u[2] && c.e.u[1] > c.e.u[2] - 0.02, "{:?}", c.e.u);
    }

    #[test]
    fn merge_selection_area() {
        let mut c = CurtainEditor::demo();
        c.sel.clear();
        for cell in [(3, 0), (4, 0), (4, 1)] {
            c.click(Hit::Cell(cell.0, cell.1), true).unwrap();
        }
        assert_eq!(c.merge_selected().unwrap(), 2);
        let p = c.e.panels(&c.axis);
        let big = p.iter().find(|p| p.cells.contains(&(4, 1))).unwrap();
        assert!((big.area - 3.0 * 1.5 * 1.2).abs() < 1e-9);
        c.sel = vec![(0, 0), (4, 2)];
        assert!(c.merge_selected().is_err());
    }

    /// Panel snapshot in light and dark: docs/design/shots/edit/<name>-<theme>.png.
    pub(crate) fn shoot(name: &str, mut draw: impl FnMut(&mut egui::Ui, &Tokens)) {
        let (pick, _) = crate::gfx::choose(&crate::gfx::candidates(None, false), &mut |_| {})
            .expect("graphics adapter");
        let rs = crate::shot::render_state(pick).unwrap();
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/shots/edit");
        std::fs::create_dir_all(&dir).unwrap();
        let size = (1440u32, 900u32);
        for (theme, mode) in [("light", ddc_ui::Mode::Light), ("dark", ddc_ui::Mode::Dark)] {
            let mut th = ddc_ui::Theme::new(mode, ddc_ui::Density::Compact);
            let tok = crate::shell::tokens(&th);
            let ctx = egui::Context::default();
            let px = crate::shot::frame(&rs, &ctx, size, 1.0, 4, None, |c, _| {
                th.apply(c);
                egui::CentralPanel::default().show(c, |ui| draw(ui, &tok));
            });
            crate::shot::save_png(&dir.join(format!("{name}-{theme}.png")), size, &px).unwrap();
        }
    }

    const GEOM_MSGS: [&str; 12] = [
            "line is locked",
            "no segment (true, 1, 0)",
            "grid line at 1.5 is outside or duplicates a line",
            "line 2 is a border or missing",
            "line 2 cannot move to 3.1",
            "tilt must be within \u{b1}60\u{b0}",
            "border segments cannot be removed",
            "segment (false, 1, 2) is present",
            "no line 7",
            "cells are not adjacent",
            "no cell (3, 4)",
            "door panel must reach the bottom of the wall",
        ];

    #[test]
    fn cwe_err_every_geom_message_has_key() {
        for ru in [false, true] {
            for m in GEOM_MSGS {
                let o = cwe_err_in(ru, m);
                assert_ne!(o, m, "unmapped: {m}");
                assert!(!o.contains("curtain_edit.") && !o.contains('{'), "{o}");
            }
        }
        let o = cwe_err_in(false, "line 2 cannot move to 3.1");
        assert!(o.contains('2') && o.contains("3.1"), "{o}");
    }

    #[test]
    fn cwe_err_ru_no_latin_words() {
        for m in GEOM_MSGS {
            let o = cwe_err_in(true, m);
            assert!(!o.chars().any(|c| c.is_ascii_alphabetic()), "latin in {o}");
        }
    }

    #[test]
    fn cwe_err_unknown_passthrough() {
        assert_eq!(cwe_err_in(true, "something else"), "something else");
        assert_eq!(cwe_err_in(false, ""), "");
    }
}
