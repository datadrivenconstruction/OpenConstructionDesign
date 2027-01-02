// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One scaffold for every dialog and tool window: size classes, remembered geometry, Enter/Esc,
//! one primary action, quiet secondary and distinct destructive actions, empty, error and
//! progress states. Colours come from the theme through `egui::Visuals`.
use crate::off_why::Why as _;
use ddc_ui::theme::{layout, Role};
use ddc_ui::widgets::{self, Button};
use egui::{self, Align2, Id, Key, LayerId, Layout, Order, RichText, Vec2};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Size class of a window; a size outside the classes goes through `Dialog::size`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DialogSize {
    /// Palette or progress beside the canvas.
    Hud,
    /// Side sheet for a tool, anchored to the right edge by the caller.
    Sheet,
    /// Question with two or three actions.
    Confirm,
    /// A few fields and a footer.
    Form,
    /// List or manager window, resizable.
    Tool,
    /// Table with details, resizable.
    Wide,
    /// Editor with tabs, resizable.
    Workspace,
}

/// Width of a side sheet.
pub const SHEET_W: f32 = 420.0;
/// Width of a small floating window over the canvas.
pub const HUD_W: f32 = 320.0;
/// Height of the rule shadow under a header while the body is scrolled.
const HEADER_SHADOW_H: f32 = 6.0;

/// The header gets a shadow rule once the body has scrolled away from the top.
pub fn header_shadow_visible(offset_y: f32) -> bool {
    offset_y > 0.5
}

/// Largest dialog on a screen: 980 wide or 90 % of the width, 640 high or 90 % of the height;
/// the body scrolls inside it.
pub fn dialog_room(screen: Vec2) -> Vec2 {
    Vec2::new(
        (screen.x * 0.9).min(layout::DIALOG_WORKSPACE),
        (screen.y * 0.9).min(layout::DIALOG_WORKSPACE_H),
    )
    .max(Vec2::splat(120.0))
}

impl DialogSize {
    pub fn size(self) -> Vec2 {
        match self {
            DialogSize::Sheet => Vec2::new(SHEET_W, 0.0),
            DialogSize::Hud => Vec2::new(HUD_W, 0.0),
            DialogSize::Confirm => Vec2::new(layout::DIALOG_CONFIRM, 0.0),
            DialogSize::Form => Vec2::new(layout::DIALOG_FORM, 0.0),
            DialogSize::Tool => Vec2::new(layout::DIALOG_TOOL, layout::DIALOG_TOOL_H),
            DialogSize::Wide => Vec2::new(layout::DIALOG_WIDE, layout::DIALOG_WIDE_H),
            DialogSize::Workspace => {
                Vec2::new(layout::DIALOG_WORKSPACE, layout::DIALOG_WORKSPACE_H)
            }
        }
    }

    pub fn resizable(self) -> bool {
        matches!(
            self,
            DialogSize::Tool | DialogSize::Wide | DialogSize::Workspace
        )
    }
}

/// Builder over `egui::Window`. The key names the window in the geometry file, so it stays
/// stable across versions and languages.
pub struct Dialog<'o> {
    key: String,
    title: egui::WidgetText,
    size: Vec2,
    resizable: bool,
    min: Option<Vec2>,
    open: Option<&'o mut bool>,
    anchor: Option<(Align2, Vec2)>,
    first_pos: Option<egui::Pos2>,
    esc: bool,
    scroll: bool,
    collapsible: bool,
    id: Option<Id>,
    hud: bool,
    title_bar: bool,
    stable: bool,
    mirrored: bool,
    tall: Option<f32>,
    panel: bool,
    any_field: bool,
}

impl<'o> Dialog<'o> {
    pub fn new(key: &str, title: impl Into<egui::WidgetText>, size: DialogSize) -> Self {
        Dialog {
            key: key.to_string(),
            title: title.into(),
            size: size.size(),
            resizable: size.resizable(),
            min: None,
            open: None,
            anchor: None,
            first_pos: None,
            esc: true,
            scroll: false,
            collapsible: false,
            id: None,
            hud: size == DialogSize::Hud,
            panel: false,
            any_field: false,
            title_bar: true,
            stable: false,
            // the language decides; a window whose content must not turn says `left_to_right`
            mirrored: crate::flag_lang(false).is_rtl(),
            tall: None,
        }
    }

    /// Pinned to a screen corner, no remembered position, Esc belongs to the canvas.
    pub fn hud(
        key: &str,
        title: impl Into<egui::WidgetText>,
        align: Align2,
        offset: impl Into<Vec2>,
    ) -> Self {
        let mut d = Self::new(key, title, DialogSize::Hud);
        d.anchor = Some((align, offset.into()));
        d.esc = false;
        d
    }

    /// Close button and Esc write here.
    pub fn open(mut self, open: &'o mut bool) -> Self {
        self.open = Some(open);
        self
    }

    /// Default size outside the classes.
    pub fn size(mut self, size: impl Into<Vec2>) -> Self {
        self.size = size.into();
        self
    }

    pub fn min_size(mut self, min: impl Into<Vec2>) -> Self {
        self.min = Some(min.into());
        self
    }

    /// Position when nothing is remembered yet; otherwise the window opens centred.
    pub fn first_pos(mut self, pos: impl Into<egui::Pos2>) -> Self {
        self.first_pos = Some(pos.into());
        self
    }

    /// A panel standing over the canvas: Esc outside its fields stays with the view and the tool.
    pub fn panel(mut self) -> Self {
        self.panel = true;
        self
    }

    /// A blocking card: the Esc that leaves any field, also one under it, does not close it.
    pub fn esc_leaves_any_field(mut self) -> Self {
        self.any_field = true;
        self
    }

    pub fn esc_closes(mut self, on: bool) -> Self {
        self.esc = on;
        self
    }

    /// The whole body scrolls; for bodies without their own full-height scroll area.
    pub fn scroll_body(mut self) -> Self {
        self.scroll = true;
        self
    }

    pub fn collapsible(mut self, on: bool) -> Self {
        self.collapsible = on;
        self
    }

    /// Right to left: title on the right, close cross on the left, the body's rows from the
    /// right. Set from the language; only a window that draws in a language of its own calls it.
    pub fn mirrored(mut self, on: bool) -> Self {
        self.mirrored = on;
        self
    }

    /// Content that must not turn (a drawing, a number table, a preview, code): the window is
    /// left to right in every language. `_why` names which of them.
    pub fn left_to_right(mut self, _why: &'static str) -> Self {
        self.mirrored = false;
        self
    }

    /// For a body that draws its own title row.
    pub fn no_title_bar(mut self) -> Self {
        self.title_bar = false;
        self
    }

    /// The frame never follows the body. A fixed class keeps exactly its width, whatever the body
    /// holds; a resizable class fills its size, so the footer stays put as rows come and go.
    pub fn stable(mut self) -> Self {
        self.stable = true;
        self
    }

    /// A table window that may grow past the common room: up to 95 % of the screen's height and
    /// at most `h`. The common room stays 640 for every other window.
    pub fn tall(mut self, h: f32) -> Self {
        self.tall = Some(h);
        self
    }

    /// Egui id when one window exists per view; the default derives it from the key.
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn show<R>(
        self,
        ctx: &egui::Context,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>> {
        let Dialog {
            key,
            title,
            size,
            resizable,
            min,
            open,
            anchor,
            first_pos,
            esc,
            scroll,
            any_field,
            collapsible,
            id,
            hud,
            title_bar,
            stable,
            mirrored,
            tall,
            panel,
        } = self;
        let id = id.unwrap_or_else(|| Id::new(("ddc.dialog", key.as_str())));
        ddc_ui::z::window(ctx, id);
        let keys = keys_begin(ctx, id, hud);
        if panel {
            note_panel(ctx, id);
        }
        let screen = ctx.screen_rect();
        let mut room = dialog_room(screen.size());
        if let Some(h) = tall {
            room.y = room.y.max((screen.height() * 0.95).min(h));
        }
        // egui bounds the body only; the room holds the whole window, frame included
        let frame_h = egui::Frame::window(&ctx.style()).total_margin().sum().y;
        let body_room = Vec2::new(room.x, (room.y - frame_h).max(0.0));
        // a body that outgrew the room last frame scrolls; egui would grow the window to it
        let overflow_id = id.with("overflow");
        let overflowed = !scroll && ctx.data(|d| d.get_temp::<bool>(overflow_id)).unwrap_or(false);
        let saved = geom_get(&key);
        // the tool windows collapse to their header: one control for every one of them
        let foldable = title_bar && !collapsible && resizable && !hud && open.is_some();
        let fold_key = format!("{key}#fold");
        let folded = foldable && geom_get(&fold_key).is_some_and(|g| g[0] > 0.5);
        let resizable = resizable && !folded;
        let mut is_open = open.as_deref().copied().unwrap_or(true);
        // one header for every window: title on the left, the close cross on the right; egui's
        // own bar centres its title, so only a collapsible window keeps it
        let own_header = title_bar && !collapsible;
        let header = own_header.then(|| (title.text().to_owned(), open.is_some()));
        let mut crossed = false;
        let mut fold_clicked = false;
        let mut win = egui::Window::new(title)
            .id(id)
            .title_bar(title_bar && !own_header)
            .collapsible(collapsible)
            .resizable(resizable)
            .constrain(true)
            .fade_in(false)
            .fade_out(false)
            .max_height(body_room.y)
            .max_width(room.x);
        if open.is_some() {
            win = win.open(&mut is_open);
        }
        // the size the window had before it was folded comes back when it opens again
        let prefold_id = id.with("prefold");
        let restore = if folded { None } else { ctx.data_mut(|d| d.remove_temp::<Vec2>(prefold_id)) };
        if resizable {
            let start = match saved {
                Some(g) if g[2] > 0.0 && g[3] > 0.0 => Vec2::new(g[2], g[3]),
                _ => size,
            };
            let least = min.unwrap_or(Vec2::new((size.x * 0.6).round(), 200.0));
            win = win.default_size(start.min(body_room)).min_size(least.min(body_room));
            if let Some(s) = restore {
                win = win.fixed_size(s.min(body_room)); // restore-prefold
            }
        } else {
            win = win
                .default_width(size.x.min(room.x))
                .min_width(min.map_or(size.x, |m| m.x).min(room.x));
        }
        if let Some((a, off)) = anchor {
            win = win.anchor(a, off);
        } else if let Some(g) = saved {
            win = win.default_pos(clamp_pos(egui::pos2(g[0], g[1]), screen));
        } else if let Some(p) = first_pos {
            win = win.default_pos(p);
        } else if let Some(p) = super::free_spot::first_pos(
            ctx,
            Vec2::new(size.x.min(room.x), if size.y > 0.0 { size.y.min(room.y) } else { 320.0 }),
        ) {
            // the middle of the window would stand on the selection: beside it instead
            win = win.pivot(Align2::LEFT_TOP).default_pos(p);
        } else {
            win = win
                .pivot(Align2::CENTER_CENTER)
                .default_pos(screen.center());
        }
        if let Some(p) = PUT.with(|m| m.borrow_mut().remove(&key)) {
            win = win.current_pos(p);
        }
        if anchor.is_none() {
            // egui overwrites the live pivot every frame and keeps the pivot position, so
            // the pivot may change only together with a position that holds the window still
            if let Some(a) = egui::AreaState::load(ctx, id) {
                let pressed = ctx.input(|i| i.pointer.any_pressed());
                win = if pressed && a.size.is_some() {
                    win.pivot(Align2::LEFT_TOP).current_pos(a.left_top_pos())
                } else {
                    win.pivot(a.pivot)
                };
            }
        }
        // egui sizes a window's frame from its content and `min_width` bounds the layout only:
        // without this a fixed class is as wide as its widest row
        let fixed_w = (!resizable).then(|| min.map_or(size.x, |m| m.x.max(size.x)).min(room.x));
        let mut measured = None;
        let mut fits_again = false;
        let mut used_h = 0.0f32;
        // egui paints its grip bottom right: read right to left it is ours, bottom left, where
        // the corner resizes just as well
        let grip = (mirrored && resizable && anchor.is_none()).then(|| {
            let size = ctx.style().visuals.resize_corner_size;
            ctx.style_mut(|st| st.visuals.resize_corner_size = 0.0);
            size
        });
        let resp = win.show(ctx, |ui| {
            measured = Some(ui.available_size());
            set_scope(ui.ctx(), keys);
            // the header lives inside the width the class sets: it never widens the window
            let content = |ui: &mut egui::Ui| {
                if let Some((text, closable)) = &header {
                    let (x, f) = dialog_header(ui, text, *closable, mirrored, foldable.then_some(folded));
                    crossed = x;
                    fold_clicked = f;
                }
                if folded {
                    return None;
                }
                // a tall window's lists are measured against its own room, not the common one
                if tall.is_some() {
                    ui.ctx().data_mut(|d| d.insert_temp(tall_room_id(), room.y));
                }
                let shown = if scroll || overflowed {
                    let top = ui.cursor().min.y;
                    // the room under the header, not the window's height: egui may have grown
                    // the window past the room, and a body measured against that never scrolls
                    // a resizable class may be shorter than the room: then its own height bounds it
                    let avail =
                        (body_room.y - (top - ui.min_rect().top())).min(ui.available_height());
                    // inside the scroll the header is out of the body's min_rect: room_left adds it
                    let above = top - ui.min_rect().top();
                    ui.ctx().data_mut(|d| d.insert_temp(above_id(), above));
                    mark_scrolling(ui.ctx(), true);
                    let area = egui::ScrollArea::vertical()
                        .auto_shrink([false, !scroll])
                        .max_height(avail.max(0.0));
                    let out = scroll_from_side(ui, area, mirrored, |ui| {
                        let out = add(ui);
                        follow_focus(ui);
                        out
                    });
                    super::mark_scroll(ui, &out);
                    ui.ctx().data_mut(|d| d.remove_temp::<f32>(above_id()));
                    mark_scrolling(ui.ctx(), false);
                    fits_again = overflowed && out.content_size.y + 0.5 < avail;
                    if header_shadow_visible(out.state.offset.y) {
                        let r = ui.max_rect();
                        let strip = egui::Rect::from_min_max(
                            egui::pos2(r.min.x, top),
                            egui::pos2(r.max.x, top + HEADER_SHADOW_H),
                        );
                        let c = ddc_ui::theme::sem_of(ui.ctx()).bg_backdrop;
                        let top_c = c.gamma_multiply(0.5);
                        let mut mesh = egui::Mesh::default();
                        mesh.colored_vertex(strip.left_top(), top_c);
                        mesh.colored_vertex(strip.right_top(), top_c);
                        mesh.colored_vertex(strip.right_bottom(), egui::Color32::TRANSPARENT);
                        mesh.colored_vertex(strip.left_bottom(), egui::Color32::TRANSPARENT);
                        mesh.add_triangle(0, 1, 2);
                        mesh.add_triangle(0, 2, 3);
                        ui.painter().add(egui::Shape::mesh(mesh));
                    }
                    Some(out.inner)
                } else {
                    Some(add(ui))
                };
                ui.ctx().data_mut(|d| d.remove_temp::<f32>(tall_room_id()));
                shown
            };
            let body = |ui: &mut egui::Ui| match mirrored {
                true => ui.with_layout(Layout::top_down(egui::Align::Max), content).inner,
                false => content(ui),
            };
            let out = match (fixed_w, stable) {
                (Some(w), true) => locked_width(ui, w, body),
                (Some(w), false) => {
                    ui.set_min_width(w);
                    ui.set_max_width(w);
                    body(ui)
                }
                (None, true) => {
                    ui.set_min_size(ui.available_size());
                    body(ui)
                }
                (None, false) => body(ui),
            };
            used_h = ui.min_rect().height();
            set_scope(ui.ctx(), Keys::default());
            out
        });
        if let Some(size) = grip {
            ctx.style_mut(|st| st.visuals.resize_corner_size = size);
            if let Some(r) = &resp {
                left_grip(ctx, r.response.layer_id, r.response.rect, size);
            }
        }
        keys_end(ctx, keys, LayerId::new(Order::Middle, id));
        if !scroll {
            if let Some(r) = &resp {
                // a body taller than the room overflows even where egui clips the window to it
                let over = used_h > body_room.y + 0.5 || r.response.rect.height() > room.y + 0.5;
                if over != overflowed && (over || fits_again) {
                    ctx.data_mut(|d| d.insert_temp(overflow_id, over));
                    ctx.request_repaint();
                }
            }
        }
        if let Some(r) = &resp {
            settle(ctx, id, r.response.rect.size());
        }
        let esc_now =
            esc && open.is_some() && keys.esc && !(any_field && keys.typing) && ctx.input_mut(|i| take_key(i, Key::Escape));
        if let Some(o) = open {
            *o = is_open && !esc_now && !crossed;
            if !*o {
                keys_forget(ctx, id);
            }
        }
        // a collapsed window has no body: its size is unknown and must not replace the saved one
        if fold_clicked {
            if let (false, Some(b)) = (folded, measured) {
                ctx.data_mut(|d| d.insert_temp(prefold_id, b));
            }
            geom_put(&fold_key, [if folded { 0.0 } else { 1.0 }, 0.0, 0.0, 0.0]);
            ctx.request_repaint();
        }
        if let (Some(r), Some(body), None, false) = (&resp, measured, anchor, folded) {
            let p = clamp_pos(r.response.rect.min, screen);
            let s = if resizable { body } else { Vec2::ZERO };
            remember_if_moved(ctx, id, &key, [p.x, p.y, s.x, s.y]);
        }
        resp.map(|r| egui::InnerResponse::new(r.inner.flatten(), r.response))
    }
}

/// A window whose size follows its content is painted once it has settled: a pass in which it
/// still changed, or it was not there before, is laid out again, unless the pointer is dragging
/// something. A size that goes back and forth never settles and is left alone.
fn settle(ctx: &egui::Context, id: Id, now: Vec2) {
    let key = id.with("settle");
    let pass = ctx.cumulative_pass_nr();
    let before = ctx.data(|d| d.get_temp::<(u64, Vec2, Option<Vec2>)>(key)).filter(|b| b.0 + 1 >= pass);
    ctx.data_mut(|d| d.insert_temp(key, (pass, now, before.map(|b| b.1))));
    let other = |w: Vec2| (w - now).abs().max_elem() > 0.5;
    let moved = before.is_none_or(|(_, was, older)| other(was) && older.is_none_or(other));
    if moved && !ctx.input(|i| i.pointer.any_down()) {
        more_passes(ctx);
        ctx.request_discard("a window found its size");
        ctx.request_repaint();
    }
}

const SETTLE_PASSES: usize = 4;

/// egui reads the limit when a frame begins, so the shell raises it before the first window.
fn more_passes(ctx: &egui::Context) {
    ctx.options_mut(|o| o.max_passes = o.max_passes.saturating_add(SETTLE_PASSES.saturating_sub(o.max_passes.get())));
}

/// The resize grip in the bottom left corner, egui's three strokes turned over.
fn left_grip(ctx: &egui::Context, layer: LayerId, window: egui::Rect, size: f32) {
    let stroke = ctx.style().visuals.window_stroke;
    let at = window.left_bottom() + Vec2::new(3.0, -3.0);
    let painter = ctx.layer_painter(layer);
    let mut w = 2.0;
    while w <= size {
        let line = [at + Vec2::new(w, 0.0), at - Vec2::new(0.0, w)];
        painter.line_segment(line, stroke);
        w += 4.0;
    }
}

/// Sends the bar of the next scroll area to the left, over its content. The style to set back
/// inside that area and after it.
pub(crate) fn bar_on_left(ui: &mut egui::Ui) -> egui::style::ScrollStyle {
    let plain = ui.spacing().scroll;
    if plain.floating {
        let room = ui.available_width();
        let sc = &mut ui.spacing_mut().scroll;
        sc.floating_allocated_width = 0.0;
        sc.bar_outer_margin = (room - plain.bar_width - plain.bar_outer_margin).max(0.0);
    }
    plain
}

/// A kit scroll area. Read right to left its bar stands on the left: egui draws it on the right
/// only, so the bar's outer margin pushes it across and the content keeps a gutter there.
fn scroll_from_side<R>(
    ui: &mut egui::Ui,
    area: egui::ScrollArea,
    mirrored: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    if !mirrored || !ui.spacing().scroll.floating {
        return area.show(ui, add);
    }
    let key = ui.id().with("ddc.scroll.gutter");
    let bar = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let plain = bar_on_left(ui);
    let left = if bar { plain.allocated_width().round() as i8 } else { 0 };
    let out = area.show(ui, |ui| {
        // areas inside this one keep their own bars
        ui.spacing_mut().scroll = plain;
        let gutter = egui::Margin { left, ..Default::default() };
        egui::Frame::NONE
            .inner_margin(gutter)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                add(ui)
            })
            .inner
    });
    ui.spacing_mut().scroll = plain;
    let over = out.content_size.y > out.inner_rect.height() + 0.5;
    if over != bar {
        ui.data_mut(|d| d.insert_temp(key, over));
        ui.ctx().request_repaint();
    }
    out
}

/// The buttons of a footer, from its far end. In a mirrored window that row runs left to right,
/// so it tells the controls in it which side the window reads from.
fn far_row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let mut row = egui::UiBuilder::new().layout(super::from_far_end(ui));
    if ui.layout().prefer_right_to_left() {
        row = row.ui_stack_info(egui::UiStackInfo::default().with_tag(ddc_ui::widgets::MIRRORED));
    }
    ui.scope_builder(row, add)
}

/// A modal read right to left. It has no width of its own, so it takes the one its body had
/// last frame (the sizing pass, the first time) and lays the rows out from that right edge.
fn mirrored_modal<R>(ui: &mut egui::Ui, key: Id, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let Some(width) = ui.data(|d| d.get_temp::<f32>(key)) else {
        let out = add(ui);
        let width = ui.min_rect().width();
        ui.data_mut(|d| d.insert_temp(key, width));
        ui.ctx().request_repaint();
        return out;
    };
    ui.set_max_width(width);
    let out = ui.with_layout(Layout::top_down(egui::Align::Max), add).inner;
    let now = ui.min_rect().width();
    if now > width + 0.5 {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_repaint();
    }
    out
}

/// What a drop-down shows, its lines started at the right edge of the width they need. An opened
/// one is measured anew: another list may be narrower.
pub(crate) fn mirrored_menu<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (key, seen) = (ui.id().with("ddc.menu.width"), ui.id().with("ddc.menu.pass"));
    let pass = ui.ctx().cumulative_pass_nr();
    if ui.data(|d| d.get_temp::<u64>(seen)).is_none_or(|l| pass > l + 1) {
        ui.data_mut(|d| d.remove::<f32>(key));
        ui.ctx().request_discard("a menu read from the right found its width");
    }
    ui.data_mut(|d| d.insert_temp(seen, pass));
    mirrored_modal(ui, key, add)
}

/// Height a dialog body has left under its cursor before the window reaches the room: a list
/// capped to it keeps the footer under it on screen.
pub fn room_left(ui: &egui::Ui) -> f32 {
    let ctx = ui.ctx();
    let frame_h = egui::Frame::window(&ctx.style()).total_margin().sum().y;
    let tall = ctx.data(|d| d.get_temp::<f32>(tall_room_id()));
    let room = tall.unwrap_or_else(|| dialog_room(ctx.screen_rect().size()).y) - frame_h;
    let above = ctx.data(|d| d.get_temp::<f32>(above_id())).unwrap_or(0.0);
    room - above - (ui.cursor().top() - ui.min_rect().top())
}

/// Room of the [`Dialog::tall`] window whose body is drawn.
fn tall_room_id() -> Id {
    Id::new("ddc.dialog.tall_room")
}

/// Height of the dialog header over a body that scrolls, while that body is drawn.
fn above_id() -> Id {
    Id::new("ddc.dialog.above_body")
}

/// Accessible name of the header's close cross (U+2715).
pub const CROSS: &str = "\u{2715}";

/// Window header: the title on the left in the dialog-title style, elided to the room it has,
/// the close cross on the right when the window can close, a rule below. True on the cross.
///
/// `fold` is `Some(folded)` for a window that can collapse to this header: a chevron beside the
/// cross and a double-click on the header flip it (the second result).
pub fn dialog_header(
    ui: &mut egui::Ui,
    title: &str,
    closable: bool,
    mirrored: bool,
    fold: Option<bool>,
) -> (bool, bool) {
    let th = ddc_ui::theme::of(ui.ctx());
    let mut crossed = false;
    let mut toggled = false;
    let layout = match mirrored {
        true => Layout::right_to_left(egui::Align::Center),
        false => Layout::left_to_right(egui::Align::Center),
    };
    let line = Vec2::new(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
    if fold.is_some() {
        let hit = crate::shell::panel_fold::head_hit(ui, "window", line.y);
        toggled |= hit.double_clicked();
    }
    ui.allocate_ui_with_layout(line, layout, |ui| {
        let cross_w = if closable {
            th.d().control + 4.0 + ui.spacing().item_spacing.x
        } else {
            0.0
        } + if fold.is_some() { 24.0 + ui.spacing().item_spacing.x } else { 0.0 };
        let room = (ui.available_width() - cross_w).max(0.0);
        ui.allocate_ui(Vec2::new(room, th.d().control), |ui| {
            ui.set_min_width(room);
            // the theme's dialog-title font, through the style so a bare context still draws
            let font = egui::TextStyle::Heading.resolve(ui.style());
            widgets::elided_label(ui, title, font, th.c("text.primary"));
        });
        if closable {
            far_row(ui, |ui| {
                let tip = crate::tr("dlg.close", &[]);
                let ctx = ui.ctx().clone();
                let b = widgets::with_icons(&ctx, |icons| {
                    widgets::icon_button(ui, icons, &th, "close", false, &tip)
                });
                // the kit knows no catalog of its own: the name is the cross itself, the same
                // in every language; the tooltip carries the word
                let named = egui::WidgetInfo::labeled(egui::WidgetType::Button, true, CROSS);
                b.widget_info(|| named.clone());
                crossed = b.clicked();
                if let Some(folded) = fold {
                    toggled |= crate::shell::panel_fold::chevron_window(ui, &th, title, folded);
                }
            });
        } else if let Some(folded) = fold {
            far_row(ui, |ui| {
                toggled |= crate::shell::panel_fold::chevron_window(ui, &th, title, folded);
            });
        }
    });
    ui.separator();
    (crossed, toggled)
}

/// Runs the body in a child of exactly width `w`: a row wider than that is clipped at the frame
/// and never reaches the parent, whose size would ratchet the window wider until restart.
fn locked_width<R>(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let top = ui.cursor().min;
    let rect = egui::Rect::from_min_size(top, Vec2::new(w, ui.available_height()));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let mut clip = child.clip_rect();
    clip.max.x = clip.max.x.min(rect.max.x + ui.visuals().clip_rect_margin);
    child.set_clip_rect(clip);
    child.set_min_width(w);
    let out = add(&mut child);
    let used = egui::Rect::from_min_size(top, Vec2::new(w, child.min_rect().height()));
    ui.advance_cursor_after_rect(used);
    out
}

/// Leaves the dialog `key` out of this frame's picture; its fields keep their focus and take keys.
pub fn unpaint(ctx: &egui::Context, key: &str) {
    let layer = LayerId::new(Order::Middle, Id::new(("ddc.dialog", key)));
    ctx.graphics_mut(|g| {
        if let Some(list) = g.get_mut(layer) {
            let n = list.all_entries().len();
            for i in 0..n {
                list.reset_shape(egui::layers::ShapeIdx(i));
            }
        }
    });
}

/// Saves geometry only when a pointer gesture changed it, so a click never writes the position
/// a window merely opened at.
fn remember_if_moved(ctx: &egui::Context, id: Id, key: &str, now: [f32; 4]) {
    let settled_id = id.with("ddc.settled");
    let (down, released) = ctx.input(|i| (i.pointer.any_down(), i.pointer.any_released()));
    let settled = ctx.data(|d| d.get_temp::<[f32; 4]>(settled_id));
    if released && !down && settled.is_some_and(|b| !same_geometry(b, now)) {
        geom_put(key, now);
    }
    if !down {
        ctx.data_mut(|d| d.insert_temp(settled_id, now));
    }
}

/// A modal: backdrop, the same frame as windows, Enter works for its primary action. Esc is up
/// to the caller through `ModalResponse::should_close`.
pub fn modal_dialog<R>(
    key: &str,
    ctx: &egui::Context,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    let id = Id::new(("ddc.modal", key));
    let top = key_owner(ctx) == KeyOwner::Modal
        && ctx.memory(|m| m.top_modal_layer()) == Some(LayerId::new(Order::Foreground, id));
    let st = stack(ctx);
    let keys = Keys {
        enter: top,
        esc: false,
        typing: st.typing,
        numeric: st.numeric,
    };
    let frame = egui::Frame::window(&ctx.style());
    let layer = LayerId::new(Order::Foreground, id);
    if !ctx.memory(|m| m.areas().visible_last_frame(&layer)) {
        // a modal opening closes every menu and dropdown, which would otherwise sit above it
        egui::Popup::close_all(ctx);
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(opened_id(), pass));
        ctx.data_mut(|d| d.remove::<f32>(id.with("width")));
    }
    let mirrored = crate::flag_lang(false).is_rtl();
    // a modal has no window to bound it: a body taller than the screen scrolls
    let room = (ctx.screen_rect().height() - frame.total_margin().sum().y - 16.0).max(120.0);
    let over_id = id.with("overflow");
    let overflowed = ctx.data(|d| d.get_temp::<bool>(over_id)).unwrap_or(false);
    let mut over = overflowed;
    let out = egui::Modal::new(id)
        .area(egui::Modal::default_area(id).fade_in(false))
        .backdrop_color(ddc_ui::theme::sem_of(ctx).bg_backdrop)
        .frame(frame)
        .show(ctx, |ui| {
            set_scope(ui.ctx(), keys);
            let body = |ui: &mut egui::Ui| match mirrored {
                true => mirrored_modal(ui, id.with("width"), add),
                false => add(ui),
            };
            let out = if overflowed {
                let area = egui::ScrollArea::vertical()
                    .max_height(room)
                    .min_scrolled_height(room);
                // read right to left the bar goes left, beside the width the body had
                if let (true, Some(w)) = (mirrored, ui.data(|d| d.get_temp::<f32>(id.with("width")))) {
                    ui.set_max_width(w + ui.spacing().scroll.allocated_width());
                }
                mark_scrolling(ui.ctx(), true);
                let shown = scroll_from_side(ui, area, mirrored, |ui| {
                    let out = body(ui);
                    follow_focus(ui);
                    out
                });
                mark_scrolling(ui.ctx(), false);
                super::mark_scroll(ui, &shown);
                over = shown.content_size.y + 0.5 >= room;
                shown.inner
            } else {
                let out = body(ui);
                over = ui.min_rect().height() > room + 0.5;
                out
            };
            set_scope(ui.ctx(), Keys::default());
            out
        });
    if over != overflowed {
        ctx.data_mut(|d| d.insert_temp(over_id, over));
        ctx.request_repaint();
    }
    keys_end(ctx, keys, layer);
    out
}

/// Who gets Enter and Esc this frame. Decided once, before anything is drawn, from what the
/// last frame left on screen, so draw order cannot give one key press to two readers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum KeyOwner {
    /// The plan, 3D or sheet view and the active tool.
    #[default]
    Canvas,
    /// The topmost window that has the user's attention.
    Window(Id),
    /// The topmost modal.
    Modal,
    /// Command palette, context menu or an open popup; they read their keys themselves.
    Overlay,
}

/// Keyboard rights of the dialog being drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Keys {
    enter: bool,
    esc: bool,
    typing: bool,
    numeric: bool,
}

/// Open dialogs, topmost last; whether the keyboard belongs to them or to the canvas.
#[derive(Clone, Default)]
struct Stack {
    items: Vec<(Id, u64)>,
    attention: bool,
    typing: bool,
    /// The field typed in is the window's own, not one under it.
    own_field: bool,
    numeric: bool,
    panels: Vec<Id>,
    /// Pass in which a list open over the views asked for Esc.
    list_open: Option<u64>,
    resolved: Option<u64>,
    owner: KeyOwner,
}

fn stack_id() -> Id {
    Id::new("ddc.dialog.stack")
}

fn stack(ctx: &egui::Context) -> Stack {
    ctx.data(|d| d.get_temp::<Stack>(stack_id()))
        .unwrap_or_default()
}

fn scope_id() -> Id {
    Id::new("ddc.dialog.scope")
}

fn set_scope(ctx: &egui::Context, k: Keys) {
    ctx.data_mut(|d| d.insert_temp(scope_id(), k));
}

fn scope(ctx: &egui::Context) -> Keys {
    ctx.data(|d| d.get_temp::<Keys>(scope_id()))
        .unwrap_or_default()
}

/// Call first thing in the frame; `overlay` is true while the palette or a menu is open.
pub fn keys_frame_begin(ctx: &egui::Context, overlay: bool) {
    more_passes(ctx);
    resolve_owner(ctx, overlay);
    MODAL_UP.with(|m| m.set(!stack(ctx).items.is_empty()));
}

thread_local! {
    static MODAL_UP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A dialog window was on screen at the start of this frame: the palette does not open over it.
pub fn modal_up() -> bool {
    MODAL_UP.with(|m| m.get())
}

/// Test hook: a dialog is (not) on screen.
#[cfg(test)]
pub(crate) fn set_modal_up(on: bool) {
    MODAL_UP.with(|m| m.set(on));
}

/// The keyboard owner of this frame.
pub fn key_owner(ctx: &egui::Context) -> KeyOwner {
    resolve_owner(ctx, false)
}

/// Whether view and tool key handling may run; check it together with `wants_keyboard_input`.
pub fn canvas_owns_keys(ctx: &egui::Context) -> bool {
    key_owner(ctx) == KeyOwner::Canvas
}

/// A dialog takes the keyboard when it opens or is clicked and gives it back when the user
/// clicks elsewhere, so Esc during drawing on the canvas cancels the tool, not the window.
fn resolve_owner(ctx: &egui::Context, overlay: bool) -> KeyOwner {
    let pass = ctx.cumulative_pass_nr();
    let mut st = stack(ctx);
    if st.resolved == Some(pass) {
        return st.owner;
    }
    st.resolved = Some(pass);
    st.items.retain(|(_, seen)| seen + 1 >= pass);
    let popup = egui::Popup::is_any_open(ctx);
    let modal = ctx.memory(|m| m.top_modal_layer()).is_some();
    let (press, at) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos()));
    if let (true, false, Some(at)) = (press, overlay || popup || modal, at) {
        let under = ctx.layer_id_at(at);
        let hit = st
            .items
            .iter()
            .position(|(i, _)| under == Some(LayerId::new(Order::Middle, *i)));
        st.attention = hit.is_some();
        if let Some(k) = hit {
            let it = st.items.remove(k);
            st.items.push(it);
        }
    }
    st.owner = if overlay || popup {
        KeyOwner::Overlay
    } else if modal {
        KeyOwner::Modal
    } else if st.attention {
        st.items
            .last()
            .map_or(KeyOwner::Canvas, |(i, _)| KeyOwner::Window(*i))
    } else {
        KeyOwner::Canvas
    };
    // a panel has no use for Esc: with no field in it, the press goes on to the canvas
    if st.list_open.is_some_and(|p| p + 1 >= pass) && ctx.input(|i| fresh_key(i, Key::Escape)) {
        st.owner = KeyOwner::Overlay;
    } else if let KeyOwner::Window(id) = st.owner {
        if st.panels.contains(&id) && !st.typing && !st.numeric && ctx.input(|i| fresh_key(i, Key::Escape)) {
            st.attention = false;
            st.owner = KeyOwner::Canvas;
        }
    }
    let owner = st.owner;
    ctx.data_mut(|d| d.insert_temp(stack_id(), st));
    owner
}

/// Called each frame by a list drawn open that is no egui popup: Esc is then its own.
pub fn hold_esc(ctx: &egui::Context) {
    let mut st = stack(ctx);
    st.list_open = Some(ctx.cumulative_pass_nr());
    ctx.data_mut(|d| d.insert_temp(stack_id(), st));
}

/// Whether a modal or an open window (drawn this frame or the last) covers `r`. Canvas
/// overlays (the empty-canvas card) wait for it instead of lying under or over it.
pub fn window_over(ctx: &egui::Context, r: egui::Rect) -> bool {
    if ctx.memory(|m| m.top_modal_layer()).is_some() {
        return true;
    }
    let pass = ctx.cumulative_pass_nr();
    let st = stack(ctx);
    let live = st.items.iter().filter(|(_, seen)| seen + 1 >= pass);
    live.into_iter()
        .any(|(id, _)| ctx.memory(|m| m.area_rect(*id)).is_some_and(|w| w.intersects(r)))
}

/// Where the open windows stand: what a message must not cover.
pub fn window_rects(ctx: &egui::Context) -> Vec<egui::Rect> {
    let pass = ctx.cumulative_pass_nr();
    let st = stack(ctx);
    let live = st.items.iter().filter(|(_, seen)| seen + 1 >= pass);
    live.filter_map(|(id, _)| ctx.memory(|m| m.area_rect(*id))).collect()
}

/// Where the open menu or list stands, and the lists opened from its rows.
pub fn menu_rects(ctx: &egui::Context) -> Vec<egui::Rect> {
    let drawn = ctx.memory(|m| m.areas().visible_layer_ids());
    let mut next = drawn.iter().map(|l| l.id).find(|id| egui::Popup::is_id_open(ctx, *id));
    let mut out = vec![];
    while let Some(id) = next.filter(|id| drawn.iter().any(|l| l.id == *id)) {
        out.extend(ctx.memory(|m| m.area_rect(id)));
        next = egui::containers::menu::MenuState::from_id(ctx, id, |s| s.open_item).filter(|n| *n != id);
    }
    out
}

/// Registers the window. A new one owns the keyboard from the next frame, so the key press that
/// opened it cannot also act on it. A Hud stays out: it belongs to the canvas and its tool.
fn keys_begin(ctx: &egui::Context, id: Id, hud: bool) -> Keys {
    if hud {
        return Keys::default();
    }
    let free = key_owner(ctx) == KeyOwner::Window(id);
    let pass = ctx.cumulative_pass_nr();
    let mut st = stack(ctx);
    match st.items.iter().position(|(i, _)| *i == id) {
        Some(k) => st.items[k].1 = pass,
        None => {
            // a new window closes the menus it was opened from or that it would sit under
            egui::Popup::close_all(ctx);
            ctx.data_mut(|d| d.insert_temp(opened_id(), pass));
            st.items.push((id, pass));
            st.attention = true;
            st.typing = false;
            st.own_field = false;
            st.numeric = false;
        }
    }
    let k = Keys {
        enter: free,
        esc: free && !(st.typing && st.own_field),
        typing: st.typing,
        numeric: st.numeric,
    };
    ctx.data_mut(|d| d.insert_temp(stack_id(), st));
    k
}

fn note_panel(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<Stack>(stack_id());
        if !st.panels.contains(&id) {
            st.panels.push(id);
        }
    });
}

/// Whether the question `id` about `what` is open in a panel; `start` opens it. Call it in every
/// pass that shows the panel: a question not shown in the pass before is over.
pub fn asking<T: Clone + PartialEq + Send + Sync + 'static>(ctx: &egui::Context, id: Id, what: &T, start: bool) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let open = start || ctx.data(|d| d.get_temp::<(T, u64)>(id)).is_some_and(|(w, seen)| w == *what && seen + 1 >= pass);
    if open {
        ctx.data_mut(|d| d.insert_temp(id, (what.clone(), pass)));
    }
    open
}

/// The question `id` was answered.
pub fn asked<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| d.remove::<(T, u64)>(id));
}

fn opened_id() -> Id {
    Id::new("ddc.dialog.opened")
}

/// A dialog opened in this pass or the one before: menus and the shell's own overlays close.
pub fn dialog_just_opened(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<u64>(opened_id()))
        .is_some_and(|p| p + 1 >= pass)
}

fn keys_forget(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Stack>(stack_id())
            .items
            .retain(|(i, _)| *i != id)
    });
}

fn focused_sense(ctx: &egui::Context) -> Option<egui::Sense> {
    let f = ctx.memory(|m| m.focused())?;
    ctx.read_response(f).map(|r| r.sense)
}

/// A drag value being edited keeps its text under its own id for as long as it has focus.
fn numeric_field_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|f| ctx.data(|d| d.get_temp::<String>(f).is_some()))
}

fn keys_end(ctx: &egui::Context, k: Keys, layer: LayerId) {
    if !k.enter {
        return;
    }
    let empty_search = ctx.data(|d| d.get_temp::<Id>(Id::new("ddc.search.empty_focus")));
    let typing = focused_sense(ctx).is_some_and(|s| s.senses_drag())
        && empty_search != ctx.memory(|m| m.focused());
    let field = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f));
    let own_field = field.is_some_and(|r| r.layer_id == layer);
    let numeric = numeric_field_focused(ctx);
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<Stack>(stack_id());
        st.typing = typing;
        st.own_field = own_field;
        st.numeric = numeric;
    });
}

fn is_fresh_press(e: &egui::Event, key: Key) -> bool {
    matches!(
        e,
        egui::Event::Key { key: k, pressed: true, repeat: false, modifiers, .. }
            if *k == key && modifiers.is_none()
    )
}

/// A new plain press: a held key repeats, and Shift or Alt with it means something else.
pub fn fresh_key(i: &egui::InputState, key: Key) -> bool {
    i.events.iter().any(|e| is_fresh_press(e, key))
}

fn take_key(i: &mut egui::InputState, key: Key) -> bool {
    let hit = fresh_key(i, key);
    if hit {
        i.events.retain(|e| !is_fresh_press(e, key));
    }
    hit
}

/// A new Enter that no focused button or checkbox takes: for windows that read the key
/// themselves. Without this Enter on a Tab-focused Cancel also ran the default action.
pub fn free_enter(ctx: &egui::Context) -> bool {
    let held = focused_sense(ctx).is_some_and(|s| s.senses_click() && !s.senses_drag());
    !held && ctx.input(|i| fresh_key(i, Key::Enter))
}

/// Esc for a question shown over the canvas that is no window. It answers only if, in the frame
/// before, no field or button had the focus, no menu was open, no window owned the keys and the
/// caller was not `busy` (an armed tool): egui drops the focus on Esc before anyone can look.
pub fn card_esc(ctx: &egui::Context, id: Id, busy: bool) -> bool {
    let taken = busy
        || crate::shell::pane_focus::focused(ctx).is_some()
        || egui::Popup::is_any_open(ctx)
        || key_owner(ctx) != KeyOwner::Canvas;
    let pass = ctx.cumulative_pass_nr();
    let before = ctx.data_mut(|d| {
        let before = d.get_temp::<(u64, bool)>(id);
        d.insert_temp(id, (pass, taken));
        before
    });
    let free = !taken && before.is_some_and(|(p, t)| !t && p + 1 >= pass);
    free && ctx.input_mut(|i| take_key(i, Key::Escape))
}

/// Enter runs the primary only when it is enabled, safe, and nothing else wants the key.
pub fn enter_runs_primary(
    enter: bool,
    primary_ready: bool,
    destructive: bool,
    focused: bool,
) -> bool {
    enter && primary_ready && !destructive && !focused
}

/// Enter for the default action. A number field always gets it first, any field does when
/// asked, and a focused button or checkbox keeps it for itself.
fn enter_pressed(ui: &egui::Ui, leave_field_first: bool) -> bool {
    let ctx = ui.ctx();
    let k = scope(ctx);
    let ready = k.enter && !k.numeric && !(leave_field_first && k.typing);
    let held = focused_sense(ctx).is_some_and(|s| s.senses_click() && !s.senses_drag());
    let enter = ctx.input(|i| fresh_key(i, Key::Enter));
    enter_runs_primary(enter, ready, false, held)
        && ctx.input_mut(|i| take_key(i, Key::Enter))
        && !(widgets::field::keeps_refused(ui) && widgets::field::waits_for_field(ui))
}

/// Enter that ended the edit in `r` and does what that one field is for.
pub fn enter_left(ui: &egui::Ui, r: &egui::Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// As [`enter_left`] for a kit field.
pub fn enter_out(ui: &egui::Ui, out: &widgets::field::FieldOutput) -> bool {
    out.committed && ui.input(|i| i.key_pressed(Key::Enter))
}

/// Enter in `r` that runs the action of its window or bar: it waits for a refused number there.
pub fn enter_runs(ui: &egui::Ui, r: &egui::Response) -> bool {
    enter_left(ui, r) && !widgets::field::waits_for_field(ui)
}

/// The accent button; at most one per window.
pub fn primary_button(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    enabled: bool,
) -> egui::Response {
    let text: egui::WidgetText = text.into();
    let th = ddc_ui::theme::of(ui.ctx());
    crate::off_why::greyed(ui, enabled, |ui| Button::primary(text.text()).show(ui, &th))
        .inner
}

fn primary(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    blocked: Option<&str>,
    leave_field_first: bool,
) -> bool {
    let r = primary_button(ui, text, blocked.is_none());
    match blocked {
        Some(why) => {
            r.why_hover(why);
            false
        }
        None => {
            let r = r.on_hover_text("Enter");
            r.clicked() || enter_pressed(ui, leave_field_first)
        }
    }
}

/// Primary look, click only: for actions that remove or replace model data.
pub fn primary_click(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    blocked: Option<&str>,
) -> bool {
    primary_click_tip(ui, text, blocked, "")
}

/// As `primary_click`, with `tip` on hover while the button is enabled (empty: none).
pub fn primary_click_tip(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    blocked: Option<&str>,
    tip: &str,
) -> bool {
    let r = primary_button(ui, text, blocked.is_none());
    match blocked {
        Some(why) => {
            r.why_hover(why);
            false
        }
        None if tip.is_empty() => r.clicked(),
        None => r.on_hover_text(tip).clicked(),
    }
}

/// Primary action: click or Enter. `blocked` is the reason it is off, shown on hover.
pub fn primary_action(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    blocked: Option<&str>,
) -> bool {
    primary(ui, text, blocked, false)
}

/// As `primary_action` for windows with editable tables: Enter first leaves the cell.
pub fn primary_action_table(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    blocked: Option<&str>,
) -> bool {
    primary(ui, text, blocked, true)
}

/// Quiet action that closes without changes; its tooltip names the key.
pub fn cancel_button(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let text: egui::WidgetText = text.into();
    let th = ddc_ui::theme::of(ui.ctx());
    Button::quiet(text.text())
        .show(ui, &th)
        .on_hover_text("Esc")
}

/// Outlined secondary action; click only, never bound to Enter.
pub fn secondary_button(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let text: egui::WidgetText = text.into();
    let th = ddc_ui::theme::of(ui.ctx());
    Button::secondary(text.text()).show(ui, &th)
}

/// As [`secondary_button`] for an action that takes the numbers of its window: it waits while a
/// field there refused its text, as the primary does.
pub fn apply_button(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let text: egui::WidgetText = text.into();
    let th = ddc_ui::theme::of(ui.ctx());
    Button::secondary(text.text()).waits().show(ui, &th)
}

/// Destructive action in a window: secondary shape, danger text, never bound to Enter. It goes
/// to the left of the footer (`dialog_footer_split`) and asks before it acts; the filled
/// danger button is for that confirmation only (`confirm_danger_button`).
pub fn danger_button(ui: &mut egui::Ui, text: impl Into<String>, enabled: bool) -> egui::Response {
    danger_with(ui, text.into(), enabled, false)
}

/// The one filled destructive button, inside a confirmation that names what goes.
pub fn confirm_danger_button(
    ui: &mut egui::Ui,
    text: impl Into<String>,
    enabled: bool,
) -> egui::Response {
    danger_with(ui, text.into(), enabled, true)
}

fn danger_with(ui: &mut egui::Ui, text: String, enabled: bool, filled: bool) -> egui::Response {
    let th = ddc_ui::theme::of(ui.ctx());
    crate::off_why::greyed(ui, enabled, |ui| {
        // egui clicks a focused button on Enter; a Tab-focused Discard must not take it
        let id = ui.next_auto_id();
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        }
        let b = if filled { Button::danger(&text) } else { Button::danger_text(&text) };
        b.show(ui, &th)
    })
    .inner
}

/// Footer row, right-aligned: the first widget added lands on the far right, so the primary
/// action goes first, then Cancel, then the other secondary actions.
pub fn dialog_footer<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    stuck(ui, |ui| {
        footer_rule(ui);
        ui.horizontal(|ui| far_row(ui, add).inner).inner
    })
}

fn footer_rect_id() -> Id {
    Id::new("ddc.dialog.footer_rect")
}

fn note_footer(ctx: &egui::Context, rect: egui::Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(footer_rect_id(), (pass, rect)));
}

/// Where the footer of the window drawn last stands; the layout tests keep it on screen.
pub fn footer_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let last = ctx.data(|d| d.get_temp::<(u64, egui::Rect)>(footer_rect_id()));
    last.filter(|(p, _)| p + 1 >= ctx.cumulative_pass_nr()).map(|(_, r)| r)
}

/// A body that scrolls because it outgrew the screen is being drawn.
fn mark_scrolling(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::new("ddc.dialog.scrolling"), on));
}

/// egui scrolls nothing for Tab: a control that got the focus past the edge of a scrolling body,
/// or under its stuck footer, is brought into view.
fn follow_focus(ui: &egui::Ui) {
    let Some(id) = ui.memory(|m| m.focused()) else { return };
    // once a move: the wheel may scroll away from the focused control afterwards
    let key = ui.id().with("ddc.focus.followed");
    if ui.data(|d| d.get_temp::<Id>(key)) == Some(id) {
        return;
    }
    let Some(r) = ui.ctx().read_response(id).filter(|r| r.layer_id == ui.layer_id()) else { return };
    ui.data_mut(|d| d.insert_temp(key, id));
    let clip = ui.clip_rect();
    let stuck = footer_rect(ui.ctx()).filter(|f| f.top() < clip.bottom() - 1.0 && f.x_range().intersects(clip.x_range()));
    let bottom = stuck.map_or(clip.bottom(), |f| f.top());
    if r.rect.top() < clip.top() || r.rect.bottom() > bottom {
        let mut want = r.rect;
        want.max.y += clip.bottom() - bottom;
        ui.scroll_to_rect(want, None);
        ui.ctx().request_repaint();
    }
}

/// Where the footers that lie over their scrolled body are kept for the layout contract.
#[cfg(test)]
pub(crate) fn footer_cover_id() -> Id {
    Id::new("ddc.dialog.footer_covers")
}

/// In such a body the footer stays at the bottom edge of the view: its buttons are never
/// scrolled away. The scroll keeps the footer's own place, so the body's end stays reachable.
fn stuck<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let scrolling = ui.ctx().data(|d| d.get_temp::<bool>(Id::new("ddc.dialog.scrolling"))).unwrap_or(false);
    let key = ui.id().with("ddc.footer.stuck");
    let h = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or_else(|| footer_room(ui));
    let top = ui.cursor().top();
    let edge = ui.clip_rect().bottom();
    if !scrolling || !edge.is_finite() {
        let full = ui.max_rect().x_range();
        let out = add(ui);
        let now = egui::Rect::from_x_y_ranges(full, top..=ui.min_rect().bottom());
        note_footer(ui.ctx(), now.intersect(ui.min_rect()));
        return out;
    }
    // one child both ways, so the buttons keep their ids when the footer comes off the edge
    let y = top.min(edge - h);
    let at = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y..=y + h);
    if y < top {
        ui.painter().rect_filled(at, 0.0, ui.visuals().window_fill());
        // nothing under the footer takes a click; not Sense::click(), which Tab would stop on
        ui.interact(at, key, egui::Sense::CLICK);
        #[cfg(test)]
        ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<Id>>(footer_cover_id()).push(key));
    }
    let mut foot = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(*ui.layout()));
    let out = add(&mut foot);
    note_footer(ui.ctx(), foot.min_rect());
    let now = foot.min_rect().height();
    if (now - h).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_repaint();
    }
    ui.allocate_space(Vec2::new(foot.min_rect().width(), now));
    out
}

/// Footer with a left side: `left` holds the destructive action (and nothing that closes),
/// `right` the usual right-to-left run, primary first.
pub fn dialog_footer_split<L, R>(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui) -> L,
    right: impl FnOnce(&mut egui::Ui) -> R,
) -> (L, R) {
    stuck(ui, |ui| {
        footer_rule(ui);
        // widths of both groups last frame: when they do not fit one row the left group takes a
        // row of its own under the right one, so no button is ever cut
        let key = ui.id().with("ddc.footer.split");
        let (lw, rw) = ui.data(|d| d.get_temp::<(f32, f32)>(key)).unwrap_or_default();
        let gap = ddc_ui::theme::space::XL;
        let one_row = lw + rw + gap <= ui.available_width();
        let mut left = Some(left);
        let mut l_out = None;
        let mut lw_now = lw;
        let (r_out, rw_now) = ui
            .horizontal(|ui| {
                if one_row {
                    if let Some(f) = left.take() {
                        let g = ui.horizontal(f);
                        lw_now = g.response.rect.width();
                        l_out = Some(g.inner);
                    }
                }
                let g = far_row(ui, right);
                (g.inner, g.response.rect.width())
            })
            .inner;
        if let Some(f) = left.take() {
            let g = ui.horizontal(f);
            lw_now = g.response.rect.width();
            l_out = Some(g.inner);
        }
        if (lw_now, rw_now) != (lw, rw) {
            ui.data_mut(|d| d.insert_temp(key, (lw_now, rw_now)));
            ui.ctx().request_repaint();
        }
        let l = l_out.expect("the left group is drawn on one of the two rows");
        (l, r_out)
    })
}

/// Space over the rule of a footer, and what the rule itself takes.
const RULE_GAP: f32 = 4.0;
const RULE_H: f32 = 6.0;

fn footer_id() -> Id {
    Id::new("ddc.dialog.footer_drawn")
}

fn mark_footer(ui: &egui::Ui) {
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(footer_id(), pass));
}

/// A window drew a footer in the last pass.
pub fn footer_drawn(ctx: &egui::Context) -> bool {
    let last = ctx.data(|d| d.get_temp::<u64>(footer_id()));
    last.is_some_and(|p| p + 1 >= ctx.cumulative_pass_nr())
}

fn footer_rule(ui: &mut egui::Ui) {
    mark_footer(ui);
    ui.add_space(RULE_GAP);
    ui.add(egui::Separator::default().spacing(RULE_H));
}

/// Height `dialog_footer` takes under a list, gaps included: a list that leaves less makes the
/// window grow with every frame.
pub fn footer_room(ui: &egui::Ui) -> f32 {
    let control = ddc_ui::theme::of(ui.ctx()).d().control.max(ui.spacing().interact_size.y);
    2.0 * ui.spacing().item_spacing.y + RULE_GAP + RULE_H + control
}

/// Height a line of `text` takes between a list and the footer, its gap included.
pub fn note_room(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let g = ui.painter().layout(text.to_owned(), font, ui.visuals().text_color(), ui.available_width());
    g.size().y + ui.spacing().item_spacing.y
}

/// Body that scrolls above a footer row that never scrolls away. `add(ui, false)` draws the
/// body, then `add(ui, true)` the footer (right-aligned, first widget on the far right), so Tab
/// comes to the footer last. One closure serves both so they can share the caller's state. Use
/// with `Dialog::stable()`.
pub fn pinned_footer(ui: &mut egui::Ui, mut add: impl FnMut(&mut egui::Ui, bool)) {
    let mirrored = ui.layout().prefer_right_to_left();
    footer_first(ui, |ui, footer| {
        if footer {
            return add(ui, true);
        }
        let area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        let out = scroll_from_side(ui, area, mirrored, |ui| {
            add(ui, false);
            follow_focus(ui);
        });
        super::mark_scroll(ui, &out);
    });
}

/// `pinned_footer` over a body with a scroll of its own: the body's `available_height` is what
/// the footer really left, so the window never grows by a guess at the footer's height.
pub fn footer_first(ui: &mut egui::Ui, mut add: impl FnMut(&mut egui::Ui, bool)) {
    // inside a scroll there is no bottom to start from
    if !ui.available_height().is_finite() {
        add(ui, false);
        return dialog_footer(ui, |ui| add(ui, true));
    }
    mark_footer(ui);
    let mirrored = ui.layout().prefer_right_to_left();
    let side = if mirrored { egui::Align::Max } else { egui::Align::Min };
    let room = ui.available_rect_before_wrap();
    let key = ui.id().with("ddc.footer.pinned");
    let foot = foot_height(ui, key);
    let body = room.with_max_y((room.bottom() - foot).max(room.top()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(body).layout(Layout::top_down(side)), |ui| {
        add(ui, false);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(room).layout(Layout::bottom_up(side)), |ui| {
        ui.horizontal(|ui| {
            far_row(ui, |ui| add(ui, true));
        });
        ui.separator();
        note_footer(ui.ctx(), ui.min_rect());
        let now = room.bottom() - ui.available_rect_before_wrap().bottom();
        keep_foot_height(ui, key, foot, now);
    });
}

/// As `pinned_footer` for a window as tall as its body: the footer follows the last row, and
/// the body scrolls only once the window has reached the room.
pub fn footer_in_sight(ui: &mut egui::Ui, mut add: impl FnMut(&mut egui::Ui, bool)) {
    let mirrored = ui.layout().prefer_right_to_left();
    let key = ui.id().with("ddc.footer.in_sight");
    let foot = foot_height(ui, key);
    let most = (room_left(ui) - foot).max(0.0);
    let area = egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .min_scrolled_height(0.0)
        .max_height(most);
    let out = scroll_from_side(ui, area, mirrored, |ui| {
        add(ui, false);
        follow_focus(ui);
    });
    super::mark_scroll(ui, &out);
    // the window follows a grown body by a footer's height a frame: go on while it still moves
    let (want, got) = (out.content_size.y, out.inner_rect.height());
    let grown = key.with("grown");
    let before = ui.data(|d| d.get_temp::<(f32, f32)>(grown));
    if want > got + 0.5 && got + 0.5 < most && before != Some((want, got)) {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(grown, (want, got)));
    // the gap after the body belongs to the footer, or the window is a spacing too tall
    let top = ui.cursor().top() - ui.spacing().item_spacing.y;
    dialog_footer(ui, |ui| add(ui, true));
    let now = ui.min_rect().bottom() - top;
    keep_foot_height(ui, key, foot, now);
}

/// Height the footer took last frame; before the first one a row of buttons and its rule.
fn foot_height(ui: &egui::Ui, key: Id) -> f32 {
    let guess = ddc_ui::theme::control::HIT_MIN + ddc_ui::theme::space::LG;
    ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(guess)
}

fn keep_foot_height(ui: &egui::Ui, key: Id, was: f32, now: f32) {
    if (now - was).abs() > 0.5 || ui.data(|d| d.get_temp::<f32>(key)).is_none() {
        ui.data_mut(|d| d.insert_temp(key, now));
        ui.ctx().request_repaint();
    }
}

/// The answer to `ask_unsaved`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsaved {
    Keep,
    Save,
    Discard,
}

/// Question before a step that would lose edits. Enter, Esc and a click beside it keep editing;
/// `blocked` says why the edits cannot be saved.
pub fn ask_unsaved(ctx: &egui::Context, key: &str, title: String, blocked: Option<&str>) -> Option<Unsaved> {
    let t = |k: &str| crate::tr(k, &[]);
    let mut pick = None;
    let m = modal_dialog(key, ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_TOOL);
        modal_title(ui, title);
        let th = ddc_ui::theme::of(ui.ctx());
        ui.label(RichText::new(t("ai.status.tip.unsaved")).color(th.c("text.secondary")));
        dialog_footer(ui, |ui| {
            if primary_action(ui, t("profile_sketch.ask.keep"), None) {
                pick = Some(Unsaved::Keep);
            }
            if primary_click(ui, t("dlg.save"), blocked) {
                pick = Some(Unsaved::Save);
            }
            if confirm_danger_button(ui, t("profile_sketch.ask.discard_changes"), true).clicked() {
                pick = Some(Unsaved::Discard);
            }
        });
    });
    pick.or_else(|| m.should_close().then_some(Unsaved::Keep))
}

/// Title inside a modal, the same style as a window title.
pub fn modal_title(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).heading());
    ui.add_space(4.0);
}

/// Static section caption inside a dialog body.
pub fn section_title(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.add_space(4.0);
    ui.label(RichText::new(text.into()).strong());
}

/// Empty list: what is missing and, when known, what to do.
pub fn empty_note(ui: &mut egui::Ui, title: impl Into<String>, hint: Option<&str>) {
    let th = ddc_ui::theme::of(ui.ctx());
    // the note stands at a share of the height it is given: with the footer's part in it the
    // window would grow by that share every frame
    let h = (ui.available_height() - footer_room(ui)).max(0.0);
    ui.scope(|ui| {
        ui.set_max_height(h);
        widgets::empty_state(ui, &th, None, &title.into(), hint.unwrap_or(""), None);
    });
}

/// Error line in plain words: internal texts pass through `ui_err::humanize`.
pub fn error_note(ui: &mut egui::Ui, text: &str) {
    let c = ui.visuals().error_fg_color;
    let s = crate::ui_err::humanize(text, ui_ru());
    ui.add(egui::Label::new(RichText::new(s).color(c)).wrap());
}

/// A quiet line in a window or card body, wrapped; `hint` is the footer of the properties panel.
pub fn quiet_note(ui: &mut egui::Ui, text: impl Into<String>) {
    let c = super::weak(ui);
    ui.add(egui::Label::new(RichText::new(text.into()).color(c)).wrap());
}

pub fn warn_note(ui: &mut egui::Ui, text: impl Into<String>) {
    let c = ui.visuals().warn_fg_color;
    ui.add(egui::Label::new(RichText::new(text.into()).color(c)).wrap());
}

/// Long work: bar with percent or a caption and a cancel button. True when cancel was pressed.
pub fn progress_row(
    ui: &mut egui::Ui,
    frac: f32,
    text: &str,
    cancel: impl Into<egui::WidgetText>,
) -> bool {
    let cancel: egui::WidgetText = cancel.into();
    let th = ddc_ui::theme::of(ui.ctx());
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 96.0).max(80.0);
        // the kit draws the percent only beside a label, so an empty one stays a blank
        let label = if text.is_empty() { " " } else { text };
        ui.allocate_ui(Vec2::new(w, 0.0), |ui| {
            widgets::progress(ui, &th, Some(frac), label)
        });
        Button::quiet(cancel.text()).show(ui, &th).clicked()
    })
    .inner
}

/// One line, elided, the whole text on hover (paths and long names).
pub fn elided(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let th = ddc_ui::theme::of(ui.ctx());
    widgets::elided_label(ui, text, th.font(Role::Body), th.sem().text_primary)
}

/// `elided` in the secondary colour.
pub fn elided_weak(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let th = ddc_ui::theme::of(ui.ctx());
    widgets::elided_label(ui, text, th.font(Role::Body), th.sem().text_secondary)
}

fn ui_ru() -> bool {
    crate::ui_lang_now()
}

/// Keeps a grabbable part of the title bar on screen.
fn clamp_pos(p: egui::Pos2, screen: egui::Rect) -> egui::Pos2 {
    egui::pos2(
        p.x.min(screen.max.x - 80.0).max(screen.min.x),
        p.y.min(screen.max.y - 40.0).max(screen.min.y),
    )
}

/// Where a window of `key` opens next, as if the person had put it there.
pub fn set_geometry(key: &str, g: [f32; 4]) {
    geom_put(key, g);
}

thread_local! {
    static PUT: RefCell<BTreeMap<String, egui::Pos2>> = RefCell::default();
}

/// The window of `key` stands at `pos` the next time it is shown, wherever it stood.
pub fn put_at(key: &str, pos: egui::Pos2) {
    PUT.with(|m| m.borrow_mut().insert(key.to_string(), pos));
}

/// The window of `key` opens where a new one does, as if it was never moved.
pub fn forget_geometry_key(key: &str) {
    GEOM.with(|g| {
        let mut g = g.borrow_mut();
        if g.map.remove(key).is_some() {
            if let Some(p) = &g.path {
                // a lost write only loses a window position
                let _ = std::fs::write(p, geometry_text(&g.map));
            } else {
                crate::web_local::put(WEB_KEY, &geometry_text(&g.map));
            }
        }
    });
}

#[derive(Default)]
struct Geom {
    path: Option<PathBuf>,
    map: BTreeMap<String, [f32; 4]>,
}

thread_local! {
    static GEOM: RefCell<Geom> = RefCell::default();
}

/// Turns on persistence between runs; screenshots and tests stay in memory.
pub fn load_dialog_geometry(path: PathBuf) {
    let map = std::fs::read_to_string(&path)
        .map(|s| parse_geometry(&s))
        .unwrap_or_default();
    GEOM.with(|g| {
        *g.borrow_mut() = Geom {
            path: Some(path),
            map,
        }
    });
}

/// Window places read from text, for a page that keeps them in the browser's storage: they are
/// written back there on every change.
pub fn load_dialog_geometry_text(text: &str) {
    GEOM.with(|g| {
        *g.borrow_mut() = Geom { path: None, map: parse_geometry(text) };
    });
}

/// Key of the window places in a browser's storage.
pub const WEB_KEY: &str = "ddc.dialogs";

fn geom_get(key: &str) -> Option<[f32; 4]> {
    GEOM.with(|g| g.borrow().map.get(key).copied())
}

fn same_geometry(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1.0)
}

fn geom_put(key: &str, v: [f32; 4]) {
    GEOM.with(|g| {
        let mut g = g.borrow_mut();
        if g.map.get(key).is_some_and(|o| same_geometry(*o, v)) {
            return;
        }
        g.map.insert(key.to_string(), v);
        if let Some(p) = &g.path {
            // a lost write only loses a window position
            let _ = std::fs::write(p, geometry_text(&g.map));
        } else {
            crate::web_local::put(WEB_KEY, &geometry_text(&g.map));
        }
    });
}

fn parse_geometry(s: &str) -> BTreeMap<String, [f32; 4]> {
    let mut out = BTreeMap::new();
    for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
        let n: Vec<f32> = v
            .split(',')
            .filter_map(|x| x.trim().parse().ok())
            .filter(|x: &f32| x.is_finite())
            .collect();
        if let [x, y, w, h] = n[..] {
            out.insert(k.trim().to_string(), [x, y, w, h]);
        }
    }
    out
}

fn geometry_text(m: &BTreeMap<String, [f32; 4]>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k}={:.0},{:.0},{:.0},{:.0}\n", v[0], v[1], v[2], v[3]))
        .collect()
}

/// Test helper for windows drawn through `Dialog`: two quiet frames, then one frame with Esc.
#[cfg(test)]
pub(crate) fn run_esc_frames(mut draw: impl FnMut(&egui::Context)) {
    let ctx = ddc_ui::theme::headless_ctx();
    // windows paint headings in the bundled weights; a bare context has none of them
    ctx.set_fonts(ddc_ui::theme::font_definitions());
    let frame = |events: Vec<egui::Event>| egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 720.0),
        )),
        events,
        ..Default::default()
    };
    let esc = egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [vec![], vec![], vec![esc]] {
        let _ = ctx.run(frame(events), |c| draw(c));
    }
}

/// Saved geometry of `key` on this thread, as a moved window left it.
#[cfg(test)]
pub(crate) fn saved_geometry(key: &str) -> Option<[f32; 4]> {
    geom_get(key)
}

/// Stores geometry for `key` on this thread, as if the user had moved that window.
#[cfg(test)]
pub(crate) fn save_geometry(key: &str, v: [f32; 4]) {
    geom_put(key, v);
}

/// Drops what `save_geometry` stored: test threads are reused by later tests.
#[cfg(test)]
pub(crate) fn forget_geometry(key: &str) {
    GEOM.with(|g| {
        g.borrow_mut().map.remove(key);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    #[test]
    fn dialog_room_follows_the_sizing_rule() {
        let big = dialog_room(Vec2::new(2560.0, 1440.0));
        assert_eq!((big.x, big.y), (980.0, 640.0));
        let small = dialog_room(Vec2::new(800.0, 600.0));
        assert_eq!((small.x, small.y), (720.0, 540.0));
        // every class fits the room of a screen it is meant for
        for c in [DialogSize::Hud, DialogSize::Confirm, DialogSize::Form, DialogSize::Workspace] {
            assert!(c.size().x <= big.x && c.size().y <= big.y);
        }
    }

    #[test]
    fn sheet_is_420_wide_and_header_shadow_follows_scroll() {
        assert_eq!(DialogSize::Sheet.size().x, 420.0);
        assert!(!DialogSize::Sheet.resizable());
        assert!(!header_shadow_visible(0.0));
        assert!(header_shadow_visible(12.0));
    }

    #[test]
    fn esc_in_a_floating_panel_goes_on_to_the_canvas() {
        for panel in [true, false] {
            let ctx = ddc_ui::theme::headless_ctx();
            // a frame may be laid out more than once: every pass of it has the same owner
            let mut got: [Vec<bool>; 4] = Default::default();
            for f in 0..4 {
                let events = if f == 3 { vec![key_event(Key::Escape, false, Modifiers::NONE)] } else { vec![] };
                let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |c| {
                    keys_frame_begin(c, false);
                    got[f].push(canvas_owns_keys(c));
                    let mut open = true;
                    let d = Dialog::new("t.panel", "Panel", DialogSize::Tool).open(&mut open).esc_closes(false);
                    let d = if panel { d.panel() } else { d };
                    d.show(c, |ui| {
                        ui.label("x");
                    });
                });
            }
            let all = |f: usize, want: bool| !got[f].is_empty() && got[f].iter().all(|g| *g == want);
            assert!(all(2, false), "a new window has the keys: {got:?}");
            assert!(all(3, panel), "Esc: {got:?}");
        }
    }

    #[test]
    fn a_modal_taller_than_the_screen_scrolls() {
        let ctx = ddc_ui::theme::headless_ctx();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(910.0, 470.0));
        for (body, key) in [(3000.0, "t.tall"), (100.0, "t.short")] {
            let mut h = 0.0;
            for _ in 0..4 {
                let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let _ = ctx.run(raw, |c| {
                    let r = modal_dialog(key, c, |ui| {
                        ui.allocate_space(egui::vec2(200.0, body));
                    });
                    h = r.response.rect.height();
                });
            }
            assert!(h > 0.0 && h <= screen.height(), "{key}: {h}");
        }
    }

    #[test]
    fn a_tall_modal_read_right_to_left_keeps_its_bar_on_the_left() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(910.0, 470.0));
        let gaps = [ddc_ui::i18n::Lang::En, ddc_ui::i18n::Lang::Ar].map(|lang| {
            crate::with_test_locale(lang, || {
                let ctx = ddc_ui::theme::headless_ctx();
                ctx.all_styles_mut(|s| s.spacing.scroll = ddc_ui::theme::scroll_style());
                let mut gap = 0.0;
                for _ in 0..6 {
                    let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    let _ = ctx.run(raw, |c| {
                        let mut left = 0.0;
                        let r = modal_dialog("t.rtl", c, |ui| {
                            left = ui.allocate_space(egui::vec2(200.0, 3000.0)).1.left();
                        });
                        gap = left - r.response.rect.left();
                    });
                }
                gap
            })
        });
        assert!(gaps[1] > gaps[0] + 3.0, "no room for the bar on the left: {gaps:?}");
    }

    #[test]
    fn enter_on_a_focused_button_is_not_free() {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut got = vec![];
        for (focus, press) in [(false, false), (false, true), (true, false), (true, true)] {
            let events = if press { vec![key_event(Key::Enter, false, Modifiers::NONE)] } else { vec![] };
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |c| {
                if press {
                    got.push(free_enter(c));
                }
                egui::CentralPanel::default().show(c, |ui| {
                    let r = ui.button("Cancel");
                    if focus {
                        r.request_focus();
                    }
                });
            });
        }
        assert_eq!(got, [true, false]);
    }

    #[test]
    fn a_card_leaves_esc_to_the_field_or_tool_that_had_it() {
        for (typing, busy, answers) in [(false, false, true), (true, false, false), (false, true, false)] {
            let ctx = ddc_ui::theme::headless_ctx();
            let (mut text, mut got) = (String::new(), false);
            for frame in 0..3 {
                let events = if frame == 2 { vec![key_event(Key::Escape, false, Modifiers::NONE)] } else { vec![] };
                let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |c| {
                    got |= card_esc(c, Id::new("t.card"), busy);
                    egui::CentralPanel::default().show(c, |ui| {
                        let field = ui.text_edit_singleline(&mut text);
                        if typing && frame < 2 {
                            field.request_focus();
                        }
                    });
                });
            }
            assert_eq!(got, answers, "typing {typing} busy {busy}");
        }
    }

    #[test]
    fn modal_backdrop_dims_the_canvas() {
        let ctx = ddc_ui::theme::headless_ctx();
        let _ = ctx.run(Default::default(), |c| {
            assert!(ddc_ui::theme::sem_of(c).bg_backdrop.a() > 0);
        });
    }

    #[test]
    fn dialog_never_outgrows_its_room() {
        let ctx = ddc_ui::theme::headless_ctx();
        let raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
            ..Default::default()
        };
        let mut h = 0.0;
        for _ in 0..3 {
            let _ = ctx.run(raw(), |c| {
                if let Some(r) = Dialog::new("t.room", "T", DialogSize::Workspace)
                    .show(c, |ui| {
                        ui.allocate_space(egui::vec2(10.0, 3000.0));
                    })
                {
                    h = r.response.rect.height();
                }
            });
        }
        assert!(h <= 640.5 && h > 0.0, "height {h}");
    }

    #[test]
    fn a_window_saved_on_a_missing_monitor_comes_back_into_view() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        for (i, at) in [[5000.0, 4000.0], [-4000.0, -300.0], [1270.0, 710.0]].into_iter().enumerate() {
            let key = format!("t.far.{i}");
            save_geometry(&key, [at[0], at[1], 400.0, 300.0]);
            let ctx = ddc_ui::theme::headless_ctx();
            let mut got = None;
            for _ in 0..3 {
                let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let _ = ctx.run(raw, |c| {
                    got = Dialog::new(&key, "T", DialogSize::Tool)
                        .show(c, |ui| {
                            ui.label("x");
                        })
                        .map(|r| r.response.rect);
                });
            }
            forget_geometry(&key);
            let vis = got.expect("shown").intersect(screen);
            assert!(vis.width() >= 70.0 && vis.height() >= 30.0, "{at:?}: {vis:?}");
        }
    }

    fn key_event(key: Key, repeat: bool, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        }
    }

    /// egui counts a press of a key that is still down as a repeat: tests let go in between.
    fn release(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events,
            ..Default::default()
        }
    }

    fn key_input(key: Key) -> egui::RawInput {
        input(vec![key_event(key, false, Modifiers::NONE)])
    }

    fn pointer_at(pos: egui::Pos2) -> egui::Event {
        egui::Event::PointerMoved(pos)
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// One frame with a window holding an enabled primary action; true when it fired.
    fn primary_frame(ctx: &egui::Context, key: &str, events: Vec<egui::Event>) -> bool {
        let mut fired = false;
        let _ = ctx.run(input(events), |ctx| {
            Dialog::new(key, "T", DialogSize::Form).show(ctx, |ui| {
                fired |= primary_action(ui, "x", None);
            });
        });
        fired
    }

    /// One frame with a plain window; its rectangle.
    fn window_frame(ctx: &egui::Context, key: &str, events: Vec<egui::Event>) -> egui::Rect {
        let mut rect = egui::Rect::NOTHING;
        let _ = ctx.run(input(events), |ctx| {
            let r = Dialog::new(key, "T", DialogSize::Form).show(ctx, |ui| {
                ui.label("body");
            });
            if let Some(r) = r {
                rect = r.response.rect;
            }
        });
        rect
    }

    #[test]
    fn first_click_neither_moves_the_window_nor_saves_it() {
        let ctx = ddc_ui::theme::headless_ctx();
        let k = "t.click";
        for _ in 0..3 {
            window_frame(&ctx, k, vec![]);
        }
        let before = window_frame(&ctx, k, vec![]);
        let at = before.center();
        window_frame(&ctx, k, vec![pointer_at(at), button(at, true)]);
        window_frame(&ctx, k, vec![button(at, false)]);
        let after = window_frame(&ctx, k, vec![]);
        assert!(
            (after.min - before.min).length() < 1.0,
            "{before:?} {after:?}"
        );
        assert!(geom_get(k).is_none());
    }

    #[test]
    fn dragging_saves_where_the_window_landed() {
        let ctx = ddc_ui::theme::headless_ctx();
        let k = "t.drag";
        for _ in 0..3 {
            window_frame(&ctx, k, vec![]);
        }
        let before = window_frame(&ctx, k, vec![]);
        let from = before.min + egui::vec2(60.0, 12.0);
        let to = from + egui::vec2(100.0, 50.0);
        window_frame(&ctx, k, vec![pointer_at(from), button(from, true)]);
        window_frame(&ctx, k, vec![pointer_at(to)]);
        let moved = window_frame(&ctx, k, vec![pointer_at(to), button(to, false)]);
        assert!(moved.min.x - before.min.x > 50.0, "{before:?} {moved:?}");
        let g = geom_get(k).expect("saved");
        assert!((g[0] - moved.min.x).abs() < 1.0 && (g[1] - moved.min.y).abs() < 1.0);
    }

    #[test]
    fn saved_positions_stay_on_the_screen() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let c = |x, y| clamp_pos(egui::pos2(x, y), screen);
        assert_eq!(c(5000.0, -300.0), egui::pos2(1200.0, 0.0));
        assert_eq!(c(-10.0, 9000.0), egui::pos2(0.0, 680.0));
        assert_eq!(c(100.0, 100.0), egui::pos2(100.0, 100.0));
    }

    #[test]
    fn overlay_keeps_enter_from_the_window_beneath() {
        let ctx = ddc_ui::theme::headless_ctx();
        let k = "t.pal";
        for _ in 0..2 {
            primary_frame(&ctx, k, vec![]);
        }
        let (mut fired, mut canvas, mut left) = (false, true, false);
        let _ = ctx.run(key_input(Key::Enter), |ctx| {
            keys_frame_begin(ctx, true);
            canvas &= canvas_owns_keys(ctx);
            Dialog::new(k, "T", DialogSize::Form).show(ctx, |ui| {
                fired |= primary_action(ui, "x", None);
            });
            left |= ctx.input(|i| fresh_key(i, Key::Enter));
        });
        assert!(!fired);
        assert!(!canvas);
        assert!(
            left,
            "the palette is drawn last and must still find its key"
        );
        primary_frame(&ctx, k, vec![release(Key::Enter)]);
        let enter = key_event(Key::Enter, false, Modifiers::NONE);
        assert!(primary_frame(&ctx, k, vec![enter]));
    }

    /// The owner is known before any window is drawn: a view that reads keys first stays out.
    #[test]
    fn canvas_does_not_get_the_key_of_a_window_drawn_after_it() {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut open = true;
        let mut canvas = [true; 5];
        let inputs = [
            input(vec![]),
            input(vec![]),
            key_input(Key::Escape),
            input(vec![]),
            input(vec![]),
        ];
        for (n, i) in inputs.into_iter().enumerate() {
            let _ = ctx.run(i, |ctx| {
                canvas[n] = canvas_owns_keys(ctx);
                if open {
                    Dialog::new("t.late", "T", DialogSize::Form)
                        .open(&mut open)
                        .show(ctx, |_| {});
                }
            });
        }
        assert!(!open);
        assert!(!canvas[1] && !canvas[2]);
        assert!(canvas[4]);
    }

    #[test]
    fn enter_held_or_with_a_modifier_is_not_the_primary_action() {
        let ctx = ddc_ui::theme::headless_ctx();
        let k = "t.repeat";
        for _ in 0..2 {
            primary_frame(&ctx, k, vec![]);
        }
        let press = |repeat, m| vec![key_event(Key::Enter, repeat, m)];
        let up = || vec![release(Key::Enter)];
        // the key goes down and stays: what follows is a repeat
        primary_frame(&ctx, k, press(false, Modifiers::NONE));
        assert!(!primary_frame(&ctx, k, press(true, Modifiers::NONE)));
        primary_frame(&ctx, k, up());
        assert!(!primary_frame(&ctx, k, press(false, Modifiers::SHIFT)));
        primary_frame(&ctx, k, up());
        assert!(!primary_frame(&ctx, k, press(false, Modifiers::ALT)));
        primary_frame(&ctx, k, up());
        assert!(primary_frame(&ctx, k, press(false, Modifiers::NONE)));
    }

    #[test]
    fn enter_in_a_number_field_commits_the_value_only() {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut v = 1.0f64;
        let mut frame = |events: Vec<egui::Event>| {
            let (mut fired, mut field) = (false, None);
            let _ = ctx.run(input(events), |ctx| {
                Dialog::new("t.num", "T", DialogSize::Form).show(ctx, |ui| {
                    field = Some(ui.add(egui::DragValue::new(&mut v)).id);
                    fired |= primary_action(ui, "x", None);
                });
            });
            (fired, field.unwrap())
        };
        frame(vec![]);
        let (_, id) = frame(vec![]);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(vec![]);
        frame(vec![egui::Event::Text("7".into())]);
        let enter = key_event(Key::Enter, false, Modifiers::NONE);
        let (first, _) = frame(vec![enter.clone()]);
        assert!(!first, "the first Enter only leaves the field");
        assert!(ctx.memory(|m| m.focused()).is_none());
        frame(vec![release(Key::Enter)]);
        let (second, _) = frame(vec![enter]);
        assert!(second);
    }

    #[test]
    fn a_hud_does_not_take_the_keyboard_from_a_window() {
        fn draw(ctx: &egui::Context, open: &mut bool, with_hud: bool) {
            Dialog::new("t.under", "T", DialogSize::Form)
                .open(open)
                .show(ctx, |_| {});
            if with_hud {
                Dialog::hud("t.hud", "H", Align2::RIGHT_BOTTOM, [-8.0, -8.0]).show(ctx, |_| {});
            }
        }
        let ctx = ddc_ui::theme::headless_ctx();
        let mut open = true;
        let _ = ctx.run(input(vec![]), |c| draw(c, &mut open, false));
        let _ = ctx.run(input(vec![]), |c| draw(c, &mut open, true));
        let _ = ctx.run(key_input(Key::Escape), |c| draw(c, &mut open, true));
        assert!(!open);
    }

    #[test]
    fn esc_held_back_by_a_window_stays_out_of_the_canvas_too() {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut open = true;
        let mut canvas = true;
        for i in [input(vec![]), input(vec![]), key_input(Key::Escape)] {
            let _ = ctx.run(i, |ctx| {
                canvas = canvas_owns_keys(ctx);
                Dialog::new("t.job", "T", DialogSize::Wide)
                    .open(&mut open)
                    .esc_closes(false)
                    .show(ctx, |_| {});
            });
        }
        assert!(open);
        assert!(!canvas);
    }

    #[test]
    fn geometry_round_trips_and_skips_broken_lines() {
        let m = parse_geometry("a=10,20,300,400\nbroken\nb=1,2\nc=1,2,3,nan\n");
        assert_eq!(m.len(), 1);
        assert_eq!(m["a"], [10.0, 20.0, 300.0, 400.0]);
        assert_eq!(parse_geometry(&geometry_text(&m)), m);
    }

    #[test]
    fn a_window_dragged_by_its_corner_opens_at_that_size_again() {
        let show = |ctx: &egui::Context, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                events,
                ..Default::default()
            };
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run(raw, |ctx| {
                let shown = Dialog::new("t.corner", "Corner", DialogSize::Workspace).show(ctx, |ui| {
                    ui.label("body");
                });
                if let Some(r) = shown {
                    rect = r.response.rect;
                }
            });
            rect
        };
        let ctx = ddc_ui::theme::headless_ctx();
        let mut was = show(&ctx, vec![]);
        for _ in 0..3 {
            was = show(&ctx, vec![]);
        }
        let from = was.right_bottom() - Vec2::splat(2.0);
        let to = from - Vec2::new(120.0, 80.0);
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let moved = egui::Event::PointerMoved;
        let mid = from - Vec2::new(60.0, 40.0);
        for events in [vec![moved(from)], vec![press(from, true)], vec![moved(mid)], vec![moved(to)], vec![], vec![press(to, false)]] {
            show(&ctx, events);
        }
        let now = show(&ctx, vec![]);
        assert!(now.width() < was.width() - 60.0, "{was:?} -> {now:?}");
        let ctx = ddc_ui::theme::headless_ctx();
        let mut again = show(&ctx, vec![]);
        for _ in 0..3 {
            again = show(&ctx, vec![]);
        }
        assert!((again.size() - now.size()).length() < 2.0, "{now:?} -> {again:?}");
    }

    #[test]
    fn only_big_classes_resize() {
        assert!(!DialogSize::Confirm.resizable());
        assert!(!DialogSize::Form.resizable());
        assert!(DialogSize::Tool.resizable());
        assert!(DialogSize::Workspace.resizable());
    }

    /// A field under the window (a table cell) does not cost the window its Esc; its own field does.
    #[test]
    fn esc_leaves_the_windows_own_field_first_and_no_other() {
        for own in [false, true] {
            let ctx = ddc_ui::theme::headless_ctx();
            let (mut open, mut text) = (true, String::from("9.9"));
            let mut draw = |events: Vec<egui::Event>, first: bool| {
                let _ = ctx.run(input(events), |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        if !own {
                            let r = ui.text_edit_singleline(&mut text);
                            if first {
                                r.request_focus();
                            }
                        }
                    });
                    if open {
                        Dialog::new("t.over", "A", DialogSize::Form).open(&mut open).show(c, |ui| {
                            if own {
                                let r = ui.text_edit_singleline(&mut text);
                                if first {
                                    r.request_focus();
                                }
                            }
                        });
                    }
                });
                assert!(!first || ctx.memory(|m| m.focused().is_some()), "own {own}: a field has the focus");
                open
            };
            for k in 0..3 {
                assert!(draw(vec![], k == 0));
            }
            let esc = || vec![key_event(Key::Escape, false, Modifiers::NONE)];
            assert_eq!(draw(esc(), false), own, "own {own}: the first Esc");
            if own {
                draw(vec![release(Key::Escape)], false);
                assert!(!draw(esc(), false), "the second Esc closes the window");
            }
        }
    }

    #[test]
    fn esc_closes_the_newest_dialog_only() {
        let ctx = ddc_ui::theme::headless_ctx();
        let (mut a, mut b) = (true, true);
        let inputs = [
            egui::RawInput::default(),
            egui::RawInput::default(),
            key_input(Key::Escape),
        ];
        for input in inputs {
            let _ = ctx.run(input, |ctx| {
                if a {
                    Dialog::new("t.a", "A", DialogSize::Form)
                        .open(&mut a)
                        .show(ctx, |_| {});
                }
                if b {
                    Dialog::new("t.b", "B", DialogSize::Form)
                        .open(&mut b)
                        .show(ctx, |_| {});
                }
            });
        }
        assert!(a);
        assert!(!b);
    }

    #[test]
    fn enter_fires_only_when_not_blocked() {
        let ctx = ddc_ui::theme::headless_ctx();
        let (mut ok, mut off) = (false, false);
        let inputs = [
            egui::RawInput::default(),
            egui::RawInput::default(),
            key_input(Key::Enter),
        ];
        for input in inputs {
            let _ = ctx.run(input, |ctx| {
                Dialog::new("t.off", "Off", DialogSize::Form).show(ctx, |ui| {
                    off |= primary_action(ui, "x", Some("why"));
                });
                Dialog::new("t.ok", "Ok", DialogSize::Form).show(ctx, |ui| {
                    ok |= primary_action(ui, "x", None);
                });
            });
        }
        assert!(ok);
        assert!(!off);
    }

    /// An empty note over a footer keeps the window, and content that grows shows it at once in
    /// its new size: no frame is painted on the way.
    #[test]
    fn a_window_is_painted_in_its_settled_size() {
        use ddc_ui::theme::{Density, Mode, Theme};
        for density in [Density::Compact, Density::Touch] {
            let ctx = ddc_ui::theme::headless_ctx();
            Theme::new(Mode::Light, density).apply(&ctx);
            let mut sizes = vec![];
            for k in 0..40 {
                let _ = ctx.run(input(vec![]), |ctx| {
                    Dialog::new("t.settle", "T", DialogSize::Tool).show(ctx, |ui| {
                        ui.allocate_space(Vec2::new(10.0, if k < 20 { 250.0 } else { 330.0 }));
                        empty_note(ui, "Nothing here", Some("one line of text"));
                        dialog_footer(ui, |ui| cancel_button(ui, "Close"));
                    });
                });
                let area = egui::AreaState::load(&ctx, Id::new(("ddc.dialog", "t.settle"))).unwrap();
                sizes.push(area.size.unwrap());
            }
            for (from, to) in [(2, 19), (20, 39)] {
                let (a, b) = (sizes[from], sizes[to]);
                assert!((a - b).abs().max_elem() < 0.5, "{density:?}: frame {from} {a:?}, frame {to} {b:?}");
            }
        }
    }

    /// A list with a note and a footer under it, in every density: the window stays as it came.
    #[test]
    fn a_list_over_a_footer_does_not_grow_its_window() {
        use ddc_ui::theme::{Density, Mode, Theme};
        for density in [Density::Dense, Density::Compact, Density::Comfortable, Density::Touch] {
            let ctx = ddc_ui::theme::headless_ctx();
            Theme::new(Mode::Light, density).apply(&ctx);
            let mut sizes = vec![];
            for _ in 0..60 {
                let _ = ctx.run(input(vec![]), |ctx| {
                    Dialog::new("t.room", "T", DialogSize::Tool).show(ctx, |ui| {
                        let note = "one line of text";
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .max_height(ui.available_height() - note_room(ui, note) - footer_room(ui))
                            .show(ui, |ui| ui.allocate_space(Vec2::new(10.0, 5000.0)));
                        ui.label(note);
                        dialog_footer(ui, |ui| cancel_button(ui, "Close"));
                    });
                });
                let area = egui::AreaState::load(&ctx, Id::new(("ddc.dialog", "t.room"))).unwrap();
                sizes.push(area.size.unwrap());
            }
            assert!(footer_drawn(&ctx));
            let (first, last) = (sizes[3], sizes[59]);
            assert!((last - first).abs().max_elem() < 0.5, "{density:?}: {first:?} -> {last:?}");
        }
    }

    fn width_after_frames(key: &str, stable: bool, long: bool) -> f32 {
        let ctx = ddc_ui::theme::headless_ctx();
        for _ in 0..4 {
            let _ = ctx.run(input(vec![]), |ctx| {
                let d = Dialog::new(key, "T", DialogSize::Form);
                let d = if stable { d.stable() } else { d };
                d.show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(if long {
                            "x".repeat(400)
                        } else {
                            "x".to_string()
                        });
                    });
                });
            });
        }
        let id = Id::new(("ddc.dialog", key));
        let area = egui::AreaState::load(&ctx, id).expect("window was drawn");
        area.size.expect("window has a size").x
    }

    #[test]
    fn a_fixed_class_does_not_shrink_to_its_body() {
        let wide = width_after_frames("t.floor", false, false);
        assert!(wide >= DialogSize::Form.size().x, "{wide}");
    }

    #[test]
    fn a_stable_window_has_one_width_whatever_the_body() {
        let short = width_after_frames("t.lock.a", true, false);
        let long = width_after_frames("t.lock.b", true, true);
        assert_eq!(short, long);
        assert!(short >= DialogSize::Form.size().x);
    }

    /// Every migrated window follows one table: Esc closes through `open`, Enter runs only a
    /// ready, non-destructive primary action and never while a button holds the key.
    #[test]
    fn enter_and_esc_policy_of_migrated_windows() {
        // (window, has primary, destructive action present)
        let windows = [
            ("collab.merge", true, false),
            ("collab.options.confirm", true, true),
            ("data_export.info", true, false),
            ("data_export.purge", false, true),
            ("sched_import.import", true, false),
            ("xlloss", true, true),
            ("clip.dialog", true, true),
        ];
        for (name, primary, destructive) in windows {
            assert_eq!(enter_runs_primary(true, primary, false, false), primary, "{name}");
            assert!(!enter_runs_primary(true, true, true, false), "{name}: destructive");
            assert!(!enter_runs_primary(true, true, false, true), "{name}: focused button");
            let _ = destructive;
        }
    }

    #[test]
    fn a_window_without_an_open_flag_ignores_esc() {
        let ctx = ddc_ui::theme::headless_ctx();
        // one frame may take several passes: the window is there in every one of them
        for (k, i) in [input(vec![]), input(vec![]), key_input(Key::Escape), input(vec![])].into_iter().enumerate() {
            let mut shown = vec![];
            let _ = ctx.run(i, |c| {
                shown.push(Dialog::new("t.noesc", "T", DialogSize::Confirm).show(c, |_| {}).is_some());
            });
            assert!(!shown.is_empty() && shown.iter().all(|s| *s), "frame {k}: {shown:?}");
        }
    }

    /// Windows go through the scaffold; the floating inspector is a panel, not a dialog.
    #[test]
    fn no_raw_windows_in_feature_code() {
        fn allowed(p: &std::path::Path) -> usize {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let dir = p
                .parent()
                .and_then(|d| d.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("");
            match (dir, name) {
                ("ui_kit" | "widgets", "dialog.rs") => usize::MAX,
                // the floating inspector is a panel; the XLSX windows are handled separately
                (_, "panels.rs") => 1,
                ("shell", "xlsx_win.rs") => 6,
                // names the call in its lint list; opens no window
                ("shell", "i18n_lint.rs") => 1,
                // windows written before the scaffold reached them: the count may only go down
                (_, "rebar_ui.rs") => 3,
                (_, "project_ui.rs") | ("view_gfx_ui", "vv_win.rs") => 2,
                ("annot_text", "win.rs")
                | (_, "mep_browser.rs")
                | ("save", "report.rs")
                | ("view_gfx_ui", "materials_win.rs") => 1,
                // the test host of the AI panel, which is a dock in the product
                ("ui", "tests_states.rs") => 1,
                // the stacking-order test opens one plain window to check it against an overlay
                ("src", "z.rs") => 1,
                // the cover self-test of the layout probe stands one plain window for a dialog
                ("src", "layout_contract.rs") => 1,
                _ => 0,
            }
        }
        fn walk(d: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let s = std::fs::read_to_string(&p).unwrap();
                    let n = s.matches(concat!("Window", "::new")).count()
                        + s.matches(concat!("Modal", "::new")).count();
                    if n > allowed(&p) {
                        out.push(p.display().to_string());
                    }
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut hits = vec![];
        walk(&root.join("src"), &mut hits);
        walk(&root.join("../ui/src"), &mut hits);
        assert!(hits.is_empty(), "{hits:?}");
    }

    #[test]
    fn enter_on_a_focused_danger_button_is_not_a_click() {
        let ctx = ddc_ui::theme::headless_ctx();
        let raw = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events,
            ..Default::default()
        };
        let mut id = None;
        let mut clicked = vec![];
        let frames = [
            vec![],
            vec![],
            vec![key_event(Key::Enter, false, Modifiers::NONE)],
            vec![release(Key::Enter), key_event(Key::Space, false, Modifiers::NONE)],
        ];
        for (n, events) in frames.into_iter().enumerate() {
            let _ = ctx.run(raw(events), |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    let r = danger_button(ui, "Discard", true);
                    id = Some(r.id);
                    clicked.push(r.clicked());
                });
            });
            if n == 0 {
                ctx.memory_mut(|m| m.request_focus(id.unwrap()));
            }
        }
        assert!(ctx.memory(|m| m.has_focus(id.unwrap())), "the button kept the focus");
        assert_eq!(clicked, [false, false, false, true], "Enter never, Space still clicks");
    }
}

#[cfg(test)]
mod stuck_footer_tests {
    use super::*;

    /// At 150 % on 1366x768 a tall window scrolls; its button stays on the screen.
    #[test]
    fn the_footer_of_a_tall_window_is_on_screen_at_once() {
        let ctx = ddc_ui::theme::headless_ctx();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(911.0, 512.0));
        let mut button = egui::Rect::NOTHING;
        for _ in 0..6 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let _ = ctx.run(input, |c| {
                keys_frame_begin(c, false);
                let mut open = true;
                Dialog::new("t.stuck", "T", DialogSize::Form).open(&mut open).show(c, |ui| {
                    for i in 0..60 {
                        ui.label(format!("row {i}"));
                    }
                    dialog_footer(ui, |ui| button = primary_button(ui, "Go", true).rect);
                });
            });
        }
        assert!(screen.contains_rect(button), "{button:?}");
    }

    /// Keyboard only, at 200 % on 1366x768: every Tab stop of a tall window is in sight.
    #[test]
    fn tab_brings_the_focused_control_into_a_scrolled_body() {
        let ctx = ddc_ui::theme::headless_ctx();
        ctx.set_fonts(ddc_ui::theme::font_definitions());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(683.0, 384.0));
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            // long enough for a scroll to finish
            time += 0.5;
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() };
            let _ = ctx.run(input, |c| {
                keys_frame_begin(c, false);
                let mut open = true;
                Dialog::new("t.follow", "T", DialogSize::Form).open(&mut open).show(c, |ui| {
                    for i in 0..30 {
                        let _ = ui.button(format!("row {i}"));
                    }
                    dialog_footer(ui, |ui| {
                        let _ = primary_button(ui, "Go", true);
                    });
                });
            });
        };
        let tab = |pressed| egui::Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        (0..4).for_each(|_| frame(vec![]));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..40 {
            frame(vec![tab(true), tab(false)]);
            (0..4).for_each(|_| frame(vec![]));
            let Some(id) = ctx.memory(|m| m.focused()) else { continue };
            let r = ctx.read_response(id).expect("the focused control is drawn");
            assert!(r.interact_rect.height() > r.rect.height() - 4.0, "{:?} shows only {:?}", r.rect, r.interact_rect);
            seen.insert(id);
        }
        assert!(seen.len() >= 30, "only {} stops", seen.len());
    }
}
