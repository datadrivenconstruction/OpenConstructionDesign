// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Favourite and recently used families of the library: two lists over every source, and the
//! star on a card. The names live in the preferences (`families.fav`, `families.recent`).
use crate::complib::{Entry, Source};
use ddc_ui::theme::space;
use ddc_ui::{Catalog, Theme};
use egui::{Color32, Pos2, Rect, Vec2};

/// Most favourites kept.
pub const FAV_MAX: usize = 60;
/// Side of the star's click area.
const STAR_HIT: f32 = 32.0;

/// A list of families from every source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    Favourites,
    Recent,
}

/// Family names of both lists, as the preferences hold them.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    pub fav: Vec<String>,
    pub recent: Vec<String>,
    /// `fav` changed in this frame: the preferences take it.
    pub changed: bool,
}

impl Marks {
    /// The marks of the preferences; `recent` holds "Family : Type".
    pub fn read(fav: &[String], recent: &[String]) -> Self {
        let mut names: Vec<String> = vec![];
        for r in recent {
            let family = r.split(" : ").next().unwrap_or(r);
            if !names.iter().any(|n| n == family) {
                names.push(family.to_string());
            }
        }
        Self { fav: fav.to_vec(), recent: names, changed: false }
    }

    pub fn is_fav(&self, name: &str) -> bool {
        self.fav.iter().any(|n| n == name)
    }

    /// Adds `name` to the favourites or takes it out; the oldest leaves a full list.
    pub fn toggle(&mut self, name: &str) {
        if self.is_fav(name) {
            self.fav.retain(|n| n != name);
        } else {
            self.fav.push(name.to_string());
            if self.fav.len() > FAV_MAX {
                self.fav.remove(0);
            }
        }
        self.changed = true;
    }

    /// Entries of `shelf`, a family once: the project's own before the built-in and the user's.
    /// Recent ones keep their order, favourites stand by category and name.
    pub fn entries(&self, shelf: Shelf, all: &[Entry]) -> Vec<usize> {
        let names = match shelf {
            Shelf::Favourites => &self.fav,
            Shelf::Recent => &self.recent,
        };
        let rank = |s: Source| match s {
            Source::Project => 0,
            Source::Builtin => 1,
            Source::User => 2,
        };
        let best = |n: &String| {
            (0..all.len()).filter(|&i| all[i].fam.name == *n).min_by_key(|&i| rank(all[i].source))
        };
        let mut out: Vec<usize> = names.iter().filter_map(best).collect();
        if shelf == Shelf::Favourites {
            let key = |i: usize| (all[i].fam.category.name(), all[i].fam.name.as_str());
            out.sort_by(|&a, &b| key(a).cmp(&key(b)));
        }
        out
    }
}

/// Id of the star of the card `card`.
pub fn star_id(card: egui::Id) -> egui::Id {
    card.with("star")
}

/// The star in the far upper corner of a card; true when it was clicked.
pub fn star(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, card: &egui::Response, on: bool) -> bool {
    let r = card.rect;
    let x = if cat.lang.is_rtl() { r.left() } else { r.right() - STAR_HIT };
    let hit = Rect::from_min_size(Pos2::new(x, r.top()), Vec2::splat(STAR_HIT));
    star_at(ui, th, cat, hit, star_id(card.id), on, egui::Sense::click())
}

/// The star in the area `hit`; true when it was clicked.
pub fn star_at(ui: &egui::Ui, th: &Theme, cat: &Catalog, hit: Rect, id: egui::Id, on: bool, sense: egui::Sense) -> bool {
    let resp = ui.interact(hit, id, sense);
    let tip = cat.t(if on { "complib.fav_drop" } else { "complib.fav_add" });
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, &tip));
    if ui.is_rect_visible(hit) {
        let ink = match (on, resp.hovered() || resp.has_focus()) {
            (true, _) => th.c("warning"),
            (false, true) => th.c("text.secondary"),
            (false, false) => th.c("text.disabled"),
        };
        ui.painter().add(star_shape(hit.center(), STAR_HIT / 2.0 - space::SM, ink));
    }
    let clicked = resp.clicked();
    resp.on_hover_text(tip);
    clicked
}

/// A solid five-pointed star of outer radius `r`.
fn star_shape(c: Pos2, r: f32, ink: Color32) -> egui::Shape {
    let mut m = egui::Mesh::default();
    m.colored_vertex(c, ink);
    for k in 0..10u32 {
        let a = std::f32::consts::PI * (k as f32 / 5.0 - 0.5);
        let d = if k % 2 == 0 { r } else { r * 0.42 };
        m.colored_vertex(c + Vec2::angled(a) * d, ink);
        m.add_triangle(0, k + 1, (k + 1) % 10 + 1);
    }
    egui::Shape::mesh(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shelf_shows_a_family_once_and_recent_ones_in_their_order() {
        let m = ddc_model::Model::open(":memory:").unwrap();
        let (mut all, _) = crate::complib::gather(&m, None);
        let name = |i: usize| all[i].fam.name.clone();
        let (a, b) = (name(0), name(3));
        let used = [format!("{b} : Big"), format!("{a} : Small"), format!("{b} : Small")];
        let mut marks = Marks::read(&[a.clone()], &used);
        assert_eq!(marks.recent, [b.clone(), a.clone()]);
        assert_eq!(marks.entries(Shelf::Recent, &all), [3, 0]);
        let mut own = all[0].clone();
        own.source = Source::Project;
        all.push(own);
        assert_eq!(marks.entries(Shelf::Favourites, &all), [all.len() - 1], "the project's own one");
        marks.toggle(&a);
        assert!(marks.changed && marks.entries(Shelf::Favourites, &all).is_empty());
        marks.toggle(&b);
        assert!(marks.is_fav(&b));
    }
}
