// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A section that folds. egui's own header lays header and body in a `vertical`, so in a window
//! read right to left both start on the left; there the section is drawn here, mirrored.

use egui::collapsing_header::{CollapsingHeader, CollapsingResponse, CollapsingState};
use egui::{Id, Layout, Sense, Ui, WidgetText};

/// The builder of `egui::CollapsingHeader`, as far as the editor uses it.
pub struct Collapsing {
    title: WidgetText,
    salt: Option<Id>,
    default_open: bool,
    open: Option<bool>,
}

impl Collapsing {
    pub fn new(title: impl Into<WidgetText>) -> Self {
        Self { title: title.into(), salt: None, default_open: false, open: None }
    }

    pub fn id_salt(mut self, salt: impl std::hash::Hash) -> Self {
        self.salt = Some(Id::new(salt));
        self
    }

    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self
    }

    pub fn open(mut self, open: Option<bool>) -> Self {
        self.open = open;
        self
    }

    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> CollapsingResponse<R> {
        if !ui.layout().prefer_right_to_left() {
            let mut head = CollapsingHeader::new(self.title).default_open(self.default_open).open(self.open);
            if let Some(salt) = self.salt {
                head = head.id_salt(salt);
            }
            return head.show(ui, add);
        }
        super::column(ui, |ui| self.show_mirrored(ui, add)).inner
    }

    fn show_mirrored<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> CollapsingResponse<R> {
        let id = ui.make_persistent_id(self.salt.unwrap_or_else(|| Id::new(self.title.text())));
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, self.default_open);
        if let Some(open) = self.open {
            state.set_open(open);
        }
        let openness = state.openness(ui.ctx());
        let indent = ui.spacing().indent;
        let name = self.title.text().to_owned();
        // a row of its own height: `with_layout` would centre the header in all the room left
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let row = ui.allocate_ui_with_layout(size, Layout::right_to_left(egui::Align::Center), |ui| {
            let (arrow, _) = ui.allocate_exact_size(egui::vec2(indent, ui.spacing().interact_size.y), Sense::hover());
            ui.add(egui::Label::new(self.title).selectable(false));
            arrow
        });
        let head = row.response.rect.intersect(ui.max_rect());
        let header_response = super::once_a_press(ui.interact(head, id.with("head"), Sense::click()));
        header_response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, ui.is_enabled(), &name)
        });
        if header_response.clicked() && self.open.is_none() {
            state.toggle(ui);
        }
        // closed it points left, towards where the text goes on
        let c = row.inner.center();
        let turn = egui::emath::Rot2::from_angle(-openness * std::f32::consts::FRAC_PI_2);
        let points = [egui::vec2(3.0, -4.0), egui::vec2(-3.0, 0.0), egui::vec2(3.0, 4.0)];
        let fill = ui.style().interact(&header_response).fg_stroke.color;
        ui.painter().add(egui::Shape::convex_polygon(
            points.iter().map(|p| c + turn * *p).collect(),
            fill,
            egui::Stroke::NONE,
        ));
        let body = state.show_body_unindented(ui, |ui| {
            let inset = egui::Margin { right: indent as i8, ..Default::default() };
            egui::Frame::new().inner_margin(inset).show(ui, |ui| super::column(ui, add).inner).inner
        });
        let (body_response, body_returned) = match body {
            Some(b) => (Some(b.response), Some(b.inner)),
            None => (None, None),
        };
        CollapsingResponse { header_response, body_response, body_returned, openness }
    }
}
