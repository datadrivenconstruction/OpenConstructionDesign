// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where the project browser and Properties stand: at the left or right edge, at the bottom, or
//! as a floating window. The grip in a panel's header moves it (drag to an edge of the window,
//! or its menu); the place is kept in the prefs. A floating panel is a dialog window: moved by
//! its title, resized, closed, and kept inside the window.
use super::EditorApp;
use crate::ui_kit::{self, free_spot, Dialog, DialogSize};
use ddc_ui::theme::{space, Role};
use ddc_ui::{widgets, Catalog, Theme};
use egui::panel::Side;
use egui::{pos2, vec2, Align2, Id, LayerId, Order, Rect, Sense};

/// Smallest and default height of a panel at the bottom.
pub const BOTTOM_MIN_H: f32 = 140.0;
pub const BOTTOM_H: f32 = 260.0;
/// A drag shorter than this is a click that slipped: nothing moves.
const DRAG_MIN: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Left,
    Right,
    Bottom,
    Float,
}

impl Spot {
    pub const ALL: [Spot; 4] = [Spot::Left, Spot::Right, Spot::Bottom, Spot::Float];

    pub fn key(self) -> &'static str {
        match self {
            Spot::Left => "left",
            Spot::Right => "right",
            Spot::Bottom => "bottom",
            Spot::Float => "float",
        }
    }

    pub fn parse(s: &str) -> Option<Spot> {
        Self::ALL.into_iter().find(|p| p.key() == s.trim())
    }

    /// A panel at an edge of the window; the others have no rail to fold into.
    pub fn sided(self) -> bool {
        matches!(self, Spot::Left | Spot::Right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Browser,
    Props,
}

impl Which {
    /// Where the panel is born: the browser at the start of the reading direction, Properties at
    /// its end. A place chosen by hand stays where it was put.
    pub fn default_spot(self) -> Spot {
        self.default_for(ddc_ui::i18n::rtl())
    }

    pub fn default_for(self, rtl: bool) -> Spot {
        match (self, rtl) {
            (Which::Browser, false) | (Which::Props, true) => Spot::Left,
            _ => Spot::Right,
        }
    }

    /// egui id of the panel at its default place; the others derive from it.
    pub fn id(self) -> &'static str {
        match self {
            Which::Browser => "ddc-browser",
            Which::Props => "ddc-props",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Which::Browser => "browser",
            Which::Props => "props",
        }
    }

    /// Key of the floating window in the dialog geometry file.
    pub fn window_key(self) -> String {
        format!("dock.{}", self.key())
    }

    fn index(self) -> usize {
        match self {
            Which::Browser => 0,
            Which::Props => 1,
        }
    }
}

/// A panel's saved place: the spot and, at the bottom, how high it is (0: the default).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Where {
    pub spot: Spot,
    pub height: f32,
}

impl Where {
    pub fn parse(text: &str, default: Spot) -> Where {
        let mut parts = text.split(';');
        let spot = parts.next().and_then(Spot::parse).unwrap_or(default);
        let height = parts
            .filter_map(|p| p.trim().strip_prefix("h="))
            .find_map(|v| ddc_model::parse_invariant(v).map(|x| x as f32))
            .filter(|h| h.is_finite())
            .map_or(0.0, |h| h.clamp(BOTTOM_MIN_H, 2000.0));
        Where { spot, height }
    }

    pub fn text(self) -> String {
        if self.height > 0.0 {
            format!("{};h={:.0}", self.spot.key(), self.height)
        } else {
            self.spot.key().to_string()
        }
    }
}

/// egui id of a panel at `spot`: the default place keeps the id it always had.
pub fn panel_id(which: Which, spot: Spot) -> String {
    if spot == which.default_spot() {
        which.id().to_string()
    } else {
        format!("{}.{}", which.id(), spot.key())
    }
}

/// Side of the rail and the motion of a panel: its own edge, else the one it is born at.
pub fn rail_side(which: Which, spot: Spot) -> Side {
    match spot {
        Spot::Left => Side::Left,
        Spot::Right => Side::Right,
        _ => {
            if which.default_spot() == Spot::Right {
                Side::Right
            } else {
                Side::Left
            }
        }
    }
}

/// The part of the window a drag to `spot` is dropped on.
pub fn zone_rect(spot: Spot, screen: Rect) -> Rect {
    let w = (screen.width() * 0.18).clamp(80.0, 260.0).min(screen.width() * 0.4);
    let h = (screen.height() * 0.18).clamp(60.0, 200.0).min(screen.height() * 0.4);
    match spot {
        Spot::Left => Rect::from_min_size(screen.min, vec2(w, screen.height())),
        Spot::Right => Rect::from_min_max(pos2(screen.max.x - w, screen.min.y), screen.max),
        Spot::Bottom => Rect::from_min_max(pos2(screen.min.x + w, screen.max.y - h), pos2(screen.max.x - w, screen.max.y)),
        Spot::Float => Rect::from_min_max(pos2(screen.min.x + w, screen.min.y), pos2(screen.max.x - w, screen.max.y - h)),
    }
}

/// Where a drag released at `p` puts the panel.
pub fn zone_at(p: egui::Pos2, screen: Rect) -> Spot {
    [Spot::Left, Spot::Right, Spot::Bottom]
        .into_iter()
        .find(|s| zone_rect(*s, screen).contains(p))
        .unwrap_or(Spot::Float)
}

fn paint_zones(ctx: &egui::Context, th: &Theme, cat: &Catalog, hot: Option<Spot>) {
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("ddc.dock.zones")));
    let screen = ctx.screen_rect();
    for s in Spot::ALL {
        let r = zone_rect(s, screen).shrink(space::XS);
        let on = hot == Some(s);
        let fill = th.c("accent.subtle");
        painter.rect_filled(r, space::SM, if on { fill } else { fill.gamma_multiply(0.4) });
        if on {
            painter.rect_stroke(r, space::SM, egui::Stroke::new(2.0, th.c("accent")), egui::StrokeKind::Inside);
        }
        let label = ddc_ui::rtl::display(&cat.t(&format!("dock.place.{}", s.key()))).into_owned();
        painter.text(r.center(), Align2::CENTER_CENTER, label, th.font(Role::Caption), th.c("text.primary"));
    }
}

fn start_id() -> Id {
    Id::new("ddc.dock.drag_start")
}

/// What the grip decided: the spot, and where the pointer let go when it was a drag.
pub struct Moved {
    pub spot: Spot,
    pub at: Option<egui::Pos2>,
}

/// The grip of a panel's header. Drag it to an edge (the zones light up), the middle floats the
/// panel; a click opens the same choices as a list, for the keyboard too.
/// `word`: the button says it where the head has room, else it is the icon.
pub fn grip(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, icons: &mut ddc_ui::icons::IconCache, cur: Spot, word: Option<&str>) -> Option<Moved> {
    let tip = cat.t("dock.move.tip");
    let r = match word {
        Some(w) => widgets::Button::quiet(w).small().tooltip(&tip, "").show(ui, th),
        None => widgets::icon_button(ui, icons, th, "dock-side", false, &tip),
    };
    // the same widget senses both: a drag area laid over the button would take its clicks
    let drag = r.interact(Sense::drag());
    let ctx = ui.ctx().clone();
    let mut out = None;
    if drag.drag_started() {
        if let Some(p) = ctx.pointer_latest_pos() {
            ctx.data_mut(|d| d.insert_temp(start_id(), p));
        }
    }
    if drag.dragged() {
        let hot = ctx.pointer_latest_pos().map(|p| zone_at(p, ctx.screen_rect()));
        paint_zones(&ctx, th, cat, hot);
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        ctx.request_repaint();
    }
    if drag.drag_stopped() {
        let from = ctx.data(|d| d.get_temp::<egui::Pos2>(start_id()));
        if let (Some(a), Some(b)) = (from, ctx.pointer_latest_pos()) {
            let to = zone_at(b, ctx.screen_rect());
            if (b - a).length() >= DRAG_MIN && to != cur {
                out = Some(Moved { spot: to, at: Some(b) });
            }
        }
    }
    egui::Popup::menu(&r).show(|ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            for s in Spot::ALL {
                let name = ddc_ui::rtl::display(&cat.t(&format!("dock.place.{}", s.key()))).into_owned();
                let here = s == cur;
                let tip = cat.t(if here { "dock.place.here" } else { "dock.place.go" });
                let b = if here { widgets::Button::secondary(&name) } else { widgets::Button::quiet(&name) };
                if b.tooltip(&tip, "").show(ui, th).clicked() && !here {
                    out = Some(Moved { spot: s, at: None });
                }
            }
        });
    });
    out
}

impl EditorApp {
    pub(crate) fn place(&self, which: Which) -> Where {
        let text = match which {
            Which::Browser => &self.prefs.browser_place,
            Which::Props => &self.prefs.props_place,
        };
        Where::parse(text, which.default_spot())
    }

    fn store_place(&mut self, which: Which, w: Where) {
        let text = w.text();
        match which {
            Which::Browser => self.prefs.browser_place = text,
            Which::Props => self.prefs.props_place = text,
        }
        self.prefs.save();
    }

    /// Puts the panel at `spot`, open; a drop in the middle remembers where it was let go.
    pub(crate) fn move_panel(&mut self, which: Which, m: Moved) {
        let mut w = self.place(which);
        w.spot = m.spot;
        self.store_place(which, w);
        if let (Spot::Float, Some(p)) = (m.spot, m.at) {
            let (key, at) = (which.window_key(), pos2(p.x - 2.0 * space::XL, p.y - space::MD));
            ui_kit::dialog::set_geometry(&key, [at.x, at.y, 0.0, 0.0]);
            ui_kit::dialog::put_at(&key, at);
        }
        match which {
            Which::Browser => {
                self.prefs.browser_open = true;
                self.chrome.dock.peek_browser = false;
            }
            Which::Props => self.unfold_props(),
        }
        self.prefs.save();
    }

    /// The assistant docked at the left or right side as a panel, or closed. Takes effect on the
    /// next frame and is kept for the next start.
    pub fn set_chat_dock(&mut self, d: crate::ai::ui::ChatDock) {
        crate::ai::ui::set_chat_dock(d);
        let open = d != crate::ai::ui::ChatDock::Closed;
        if self.prefs.ai_panel_open != open {
            self.prefs.ai_panel_open = open;
            self.prefs.save();
        }
    }

    /// Back to the places the panels are born at, and their floating windows to where a new one
    /// opens.
    pub(super) fn places_reset(&mut self, ctx: &egui::Context) {
        self.prefs.browser_place.clear();
        self.prefs.props_place.clear();
        for which in [Which::Browser, Which::Props] {
            ui_kit::dialog::forget_geometry_key(&which.window_key());
        }
        ui_kit::dialog::forget_geometry_key(FOCUS_KEY);
        ctx.memory_mut(|m| m.reset_areas());
        self.chrome.dock.floats = [None, None];
        self.chrome.dock.last_vis = None;
    }

    /// The part of the canvas the floating panels leave free: what the selection must stay in.
    /// The view moves just far enough when a panel opens, moves or resizes over the selection.
    pub(super) fn keep_selection_visible(&mut self, ctx: &egui::Context, area: Rect) {
        let covers: Vec<Rect> = self.chrome.dock.floats.iter().flatten().copied().collect();
        let vis = free_spot::visible_part(area, &covers);
        ui_kit::free_spot::set_zone(ctx, Some(vis), self.zone_selection());
        // a resize in progress is judged once it is let go
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let last = self.chrome.dock.last_vis.replace(vis);
        let moved = last.is_some_and(|l| (l.min - vis.min).length() > 0.5 || (l.max - vis.max).length() > 0.5);
        // a section has no screen box of the selection to go by: it is left as it is
        if !moved || crate::sheet_view::active().is_some() || (self.section.is_some() && !self.view3d) {
            return;
        }
        let Some(sel) = self.zone_selection() else {
            return;
        };
        let d = free_spot::reveal_shift(sel, vis);
        if d == egui::Vec2::ZERO {
            return;
        }
        if self.view3d {
            self.view.camera.pan(d.x, d.y, area.height());
        } else {
            let s = self.plan.scale.max(1e-9);
            self.plan.center.x -= f64::from(d.x) / s;
            self.plan.center.y += f64::from(d.y) / s;
        }
        ctx.request_repaint();
    }

    /// The selection's box on screen, unless so much is selected that no spot can be kept free.
    fn zone_selection(&self) -> Option<Rect> {
        if self.ed.selection.is_empty() || self.ed.selection.len() > free_spot::MAX_SELECTED {
            return None;
        }
        self.selection_screen()
    }

    pub(super) fn note_float(&mut self, which: Which, rect: Option<Rect>) {
        self.chrome.dock.floats[which.index()] = rect;
    }
}

/// A panel at an edge or the bottom, with the frame its dock always had.
pub fn dock_panel(
    ctx: &egui::Context,
    which: Which,
    w: Where,
    width: (f32, f32, f32),
    frame: egui::Frame,
    add: impl FnOnce(&mut egui::Ui),
) -> Rect {
    let id = Id::new(panel_id(which, w.spot));
    if w.spot == Spot::Bottom {
        let max_h = (ctx.screen_rect().height() * 0.6).max(BOTTOM_MIN_H);
        let h = if w.height > 0.0 { w.height } else { BOTTOM_H };
        return egui::TopBottomPanel::bottom(id)
            .resizable(true)
            .min_height(BOTTOM_MIN_H)
            .max_height(max_h)
            .default_height(h.clamp(BOTTOM_MIN_H, max_h))
            .frame(frame)
            .show(ctx, add)
            .response
            .rect;
    }
    let (start, min, max) = width;
    let side = if w.spot == Spot::Left { Side::Left } else { Side::Right };
    egui::SidePanel::new(side, id)
        .resizable(true)
        .min_width(min)
        .max_width(max)
        .default_width(start.clamp(min, max))
        .frame(frame)
        .show(ctx, add)
        .response
        .rect
}

/// A panel as a window over the canvas. `open` goes false on the close cross.
pub fn dock_float(
    ctx: &egui::Context,
    which: Which,
    title: &str,
    width: f32,
    open: &mut bool,
    add: impl FnOnce(&mut egui::Ui),
) -> Option<Rect> {
    let tool = DialogSize::Tool.size();
    let key = which.window_key();
    let r = Dialog::new(&key, title, DialogSize::Tool)
        .open(open)
        .esc_closes(false)
        .panel()
        .size(vec2(width.max(tool.x * 0.5), tool.y))
        .min_size(vec2(ui_kit::PROPS_MIN_W, BOTTOM_MIN_H))
        .show(ctx, add)?;
    Some(r.response.rect)
}

/// Key of the Properties window of layouts that have no dock for it.
pub const FOCUS_KEY: &str = "dock.props.focus";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_survives_its_text() {
        for s in Spot::ALL {
            for h in [0.0, 200.0] {
                let w = Where { spot: s, height: h };
                assert_eq!(Where::parse(&w.text(), Spot::Left), w);
            }
        }
    }

    /// A plain click on the grip opens the list of places; a drag does not.
    #[test]
    fn a_click_on_the_grip_opens_the_places() {
        let cat = ddc_ui::Catalog::new(ddc_ui::i18n::Lang::En);
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let theme = th.clone();
        let mut icons = ddc_ui::icons::IconCache::default();
        let id = egui::Id::new("grip.test");
        let at = std::cell::Cell::new(egui::Pos2::ZERO);
        let mut draw = |c: &egui::Context| {
            egui::Area::new(id).fixed_pos(pos2(300.0, 200.0)).show(c, |ui| {
                at.set(ui.cursor().min + vec2(6.0, 6.0));
                grip(ui, &theme, &cat, &mut icons, Spot::Left, None);
            });
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..2 {
            crate::layout_contract::pass(&ctx, &mut th, id, vec![], &mut draw);
        }
        let p = at.get();
        for ev in [egui::Event::PointerMoved(p), button(p, true), button(p, false)] {
            assert!(!egui::Popup::is_any_open(&ctx));
            crate::layout_contract::pass(&ctx, &mut th, id, vec![ev], &mut draw);
        }
        assert!(egui::Popup::is_any_open(&ctx), "the click opens the list");
    }

    #[test]
    fn bad_text_is_the_default_place() {
        for t in ["", "x", "left;h=nan", ";;;", "right;h=", "bottom;h=-5"] {
            let w = Where::parse(t, Spot::Right);
            assert!(Spot::ALL.contains(&w.spot));
            assert!(w.height == 0.0 || w.height >= BOTTOM_MIN_H, "{t}: {}", w.height);
        }
        assert_eq!(Where::parse("", Spot::Right).spot, Spot::Right);
        assert_eq!(Where::parse("sideways", Spot::Left).spot, Spot::Left);
    }

    #[test]
    fn the_default_place_keeps_its_old_id() {
        assert_eq!(panel_id(Which::Browser, Spot::Left), "ddc-browser");
        assert_eq!(panel_id(Which::Props, Spot::Right), "ddc-props");
        assert_ne!(panel_id(Which::Props, Spot::Left), "ddc-props");
        assert_ne!(panel_id(Which::Props, Spot::Bottom), panel_id(Which::Props, Spot::Left));
    }

    #[test]
    fn zones_cover_the_window_without_holes() {
        for (w, h) in [(1366.0, 768.0), (1920.0, 1080.0), (480.0, 800.0), (300.0, 300.0)] {
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
            for x in (0..w as i32).step_by(7) {
                for y in (0..h as i32).step_by(7) {
                    let p = pos2(x as f32, y as f32);
                    let s = zone_at(p, screen);
                    if s != Spot::Float {
                        assert!(zone_rect(s, screen).contains(p));
                    }
                }
            }
            // a window edge reaches its dock; the middle floats
            assert_eq!(zone_at(pos2(2.0, h * 0.5), screen), Spot::Left);
            assert_eq!(zone_at(pos2(w - 2.0, h * 0.5), screen), Spot::Right);
            assert_eq!(zone_at(pos2(w * 0.5, h - 2.0), screen), Spot::Bottom);
            assert_eq!(zone_at(screen.center() - vec2(0.0, h * 0.2), screen), Spot::Float);
        }
    }

    #[test]
    fn the_default_sides_mirror_in_right_to_left() {
        assert_eq!((Which::Browser.default_for(false), Which::Props.default_for(false)), (Spot::Left, Spot::Right));
        assert_eq!((Which::Browser.default_for(true), Which::Props.default_for(true)), (Spot::Right, Spot::Left));
    }

    #[test]
    fn a_rail_stays_at_the_edge_the_panel_was_born_at() {
        assert_eq!(rail_side(Which::Browser, Spot::Float), Side::Left);
        assert_eq!(rail_side(Which::Props, Spot::Bottom), Side::Right);
        assert_eq!(rail_side(Which::Props, Spot::Left), Side::Left);
    }
}
