// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Toast stack, bottom-right above the status bar; never takes focus.
use crate::notify::{Level, Toast, Toasts};
use crate::theme::{control, icon_size, layout, space, ControlSize, Role};
use crate::{Catalog, Theme};
use super::{Button, Variant};
use egui::{Color32, Painter, Pos2, Rect, Sense, Vec2};

const CARD_W: f32 = layout::TOAST_W;
/// Widths of a choice toast cut to its title, tried in this order.
const LINE_W: [f32; 2] = [244.0, 180.0];
/// Its height, for the tests of places without a screen.
#[cfg(test)]
const LINE_H: f32 = 44.0;
/// What the frame of a card adds to its width.
const FRAME_W: f32 = 2.0 * (space::MD + crate::theme::stroke::HAIRLINE);
/// The width a stack of whole cards takes.
pub const STACK_W: f32 = CARD_W + FRAME_W;
const ICON_W: f32 = icon_size::SM;
const CLOSE_W: f32 = control::HIT_MIN;
/// A choice cut to its title breaks it over up to this many lines rather than lose its end.
const TITLE_ROWS: usize = 3;

/// Icon of a level. The shapes differ (circle with i, check, triangle, cross), so the level
/// is readable without colour.
pub fn toast_icon(level: Level) -> &'static str {
    match level {
        Level::Info => "level-info",
        Level::Success => "level-success",
        Level::Warning => "warning",
        Level::Error => "level-error",
    }
}

/// Catalog key of the level's name (tooltip of the icon).
pub fn level_label_key(level: Level) -> &'static str {
    match level {
        Level::Info => "toast.level.info",
        Level::Success => "toast.level.success",
        Level::Warning => "toast.level.warning",
        Level::Error => "toast.level.error",
    }
}

/// Where toast `i`'s button `which` ("action" or "copy") was drawn last frame.
pub(crate) fn button_rect_id(i: usize, which: &str) -> egui::Id {
    egui::Id::new(("ddc.toast.button", i, which))
}

/// Stable id of toast `i`'s close target.
pub(crate) fn close_id(i: usize) -> egui::Id {
    egui::Id::new(("ddc.toast.close", i))
}

/// Card height used to reserve room above the stack (one text line plus an action row).
pub const CARD_H: f32 = 72.0;
const MORE_H: f32 = 24.0;
const ENTER_S: f32 = 0.2;
const SLIDE_PX: f32 = 8.0;

/// Horizontal shift of the stack at enter `progress` (0..=1): 8 px to the right, none at rest
/// and none at all with reduced motion.
pub fn slide_offset(progress: f32, reduced: bool) -> f32 {
    if reduced {
        0.0
    } else {
        SLIDE_PX * (1.0 - progress.clamp(0.0, 1.0))
    }
}

/// Height of the toast stack for `rows` visible cards, with the "+n more" line when
/// `more` is set. Zero without toasts. Other bottom-right windows stack above this.
pub fn stack_height(rows: usize, more: bool) -> f32 {
    if rows == 0 {
        return 0.0;
    }
    let lines = rows + usize::from(more);
    let gap = space::SM * (lines - 1) as f32;
    rows as f32 * CARD_H + if more { MORE_H } else { 0.0 } + gap
}

fn measured_id() -> egui::Id {
    egui::Id::new("ddc.toasts.measured_h")
}

/// The heights the messages on screen have in each form, see [`Heights`].
fn heights_id() -> egui::Id {
    egui::Id::new("ddc.toasts.heights")
}

/// Time of the last aging frame and the wait asked for after it.
fn clock_id() -> egui::Id {
    egui::Id::new("ddc.toasts.clock")
}

/// Repaint a little after the expiry so the frame finds the toast already run out.
const EXPIRY_SLACK: f64 = 0.02;
/// Longest step of an unplanned frame (one that came before the asked wait).
const MAX_STEP: f64 = 0.25;
/// Rows an error's message and a toast's details take at most: an error can carry a whole dump.
pub const TEXT_ROWS: usize = 4;
/// Rows of any other message: the longest notice of a calculation stands whole.
pub const NOTE_ROWS: usize = 16;
pub const DETAIL_ROWS: usize = 3;
/// Height of a card besides its message: margins, details and one row of buttons.
const CARD_REST_H: f32 = 108.0;

/// Rows a message may take when `cards` share the height `room`: a tall window shows
/// [`NOTE_ROWS`], a low one fewer, so that the top card never leaves the window.
pub fn note_rows(room: f32, cards: usize, row_h: f32) -> usize {
    let card = (room - MORE_H) / cards.max(1) as f32 - space::SM - CARD_REST_H;
    ((card / row_h.max(1.0)).floor().max(0.0) as usize).clamp(TEXT_ROWS, NOTE_ROWS)
}

/// A choice toast also says where its choice is kept.
const CHOICE_ROWS: usize = 5;

/// Life to take off the toasts for `elapsed` seconds since the last frame, when that frame
/// asked to be woken after `asked` seconds: a frame later than that (a stall) counts only
/// `asked` plus a short step.
pub fn age_step(elapsed: f64, asked: f64) -> f64 {
    elapsed.clamp(0.0, asked.max(0.0) + MAX_STEP)
}

/// Stack height for stacking other bottom-right windows: the height measured last frame by
/// `show`, or the estimate before the first frame. Zero without toasts.
pub fn stack_height_in(ctx: &egui::Context, rows: usize, more: bool) -> f32 {
    if rows == 0 {
        return 0.0;
    }
    ctx.data(|d| d.get_temp::<f32>(measured_id()))
        .unwrap_or_else(|| stack_height(rows, more))
}

/// Where the right bottom corner of a stack of `size` goes: the window's corner, or beside or
/// above the first of `keep` it can clear. `keep` runs from the most to the least that is worth
/// keeping free, the last being what must stay free.
pub fn corner(screen: Rect, bottom: f32, size: Vec2, keep: &[Rect]) -> Pos2 {
    corner_for(screen, bottom, keep, &|_| size)
}

/// As [`corner`], for a stack whose size follows its place: each place is judged by the size the
/// stack has there.
fn corner_for(screen: Rect, bottom: f32, keep: &[Rect], size: &dyn Fn(Pos2) -> Vec2) -> Pos2 {
    let home = egui::pos2(screen.right() - space::MD, screen.bottom() - bottom - space::SM);
    let at = |p: Pos2| Rect::from_min_max(p - size(p), p);
    let clear = |p: Pos2, k: Rect| !at(p).intersects(k);
    let last = keep.last().copied();
    for k in keep.iter().filter(|k| k.is_positive()) {
        if clear(home, *k) && last.is_none_or(|l| clear(home, l)) {
            return home;
        }
        let beside = egui::pos2(k.left() - space::SM, home.y.min(k.bottom()));
        let above = egui::pos2(home.x, k.top() - space::SM);
        for p in [beside, above] {
            let r = at(p);
            let inside = r.left() >= screen.left() + space::MD && r.top() >= screen.top() + space::MD;
            if inside && keep.iter().skip_while(|x| *x != k).all(|x| clear(p, *x)) {
                return p;
            }
        }
    }
    home
}

/// Whether a stack of `size` stands inside `room` and clear of all of `keep`.
pub fn fits(room: Rect, bottom: f32, size: Vec2, keep: &[Rect]) -> bool {
    fits_for(room, bottom, keep, &|_| size)
}

fn fits_for(room: Rect, bottom: f32, keep: &[Rect], size: &dyn Fn(Pos2) -> Vec2) -> bool {
    let p = corner_for(room, bottom, keep, size);
    let r = Rect::from_min_max(p - size(p), p);
    r.left() >= room.left() && r.top() >= room.top() && !keep.iter().any(|k| k.is_positive() && r.intersects(*k))
}

/// The width of the cards: whole, or the first title width that fits; the narrowest if none does.
/// `whole` and `line` are the heights of the stack in both forms. With nothing to
/// keep off only the width counts: a low window does not cut it.
pub fn width_in(room: Rect, bottom: f32, whole: f32, line: f32, keep: &[Rect]) -> f32 {
    width_for(room, bottom, keep, &|w, _| if w < CARD_W { line } else { whole })
}

/// As [`width_in`], with the height of the stack for a card width at a place.
fn width_for(room: Rect, bottom: f32, keep: &[Rect], high: &dyn Fn(f32, Pos2) -> f32) -> f32 {
    let ok = |w: f32| fits_for(room, bottom, keep, &|p| Vec2::new(w + FRAME_W, high(w, p)));
    let alone = !keep.iter().any(|k| k.is_positive());
    if alone && CARD_W + FRAME_W + space::MD <= room.width() || ok(CARD_W) {
        return CARD_W;
    }
    LINE_W.into_iter().find(|w| ok(*w)).unwrap_or(LINE_W[1])
}

/// Stack heights of the same messages by card width and row limit: as drawn, or as summed up
/// before that. Kept, so that one place never changes the height judged at another.
#[derive(Clone, Default)]
struct Heights {
    of: u64,
    seen: Vec<(f32, usize, f32)>,
}

impl Heights {
    fn load(ctx: &egui::Context, of: u64) -> Self {
        ctx.data(|d| d.get_temp::<Self>(heights_id())).filter(|h| h.of == of).unwrap_or(Self { of, seen: vec![] })
    }

    fn get(&self, w: f32, rows: usize) -> Option<f32> {
        self.seen.iter().find(|x| x.0 == w && x.1 == rows).map(|x| x.2)
    }

    fn set(&mut self, w: f32, rows: usize, h: f32) {
        self.seen.retain(|x| x.0 != w || x.1 != rows);
        self.seen.push((w, rows, h));
    }
}

/// What the height of the stack depends on besides card width and row limit.
fn content_key(ctx: &egui::Context, th: &Theme, row_h: f32, q: &Toasts, shown: &[usize]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (q.overflow(), ctx.pixels_per_point().to_bits()).hash(&mut h);
    // another density or text size
    for x in [row_h, th.control_h(ControlSize::Small), th.control_h(ControlSize::Medium)] {
        x.to_bits().hash(&mut h);
    }
    for t in shown.iter().map(|i| &q.live[*i]) {
        (&t.text, t.count, &t.details, &t.action, &t.also, toast_icon(t.level)).hash(&mut h);
        for a in &t.actions {
            (&a.label, a.primary).hash(&mut h);
        }
    }
    h.finish()
}

/// The message with how often it came.
fn told(t: &Toast) -> String {
    if t.count > 1 { format!("{}  ×{}", t.text, t.count) } else { t.text.clone() }
}

/// `g` with its lines set against the right edge, where a right-to-left reader starts them.
fn from_right(painter: &Painter, g: &egui::Galley) -> std::sync::Arc<egui::Galley> {
    let mut job = (*g.job).clone();
    job.halign = egui::Align::RIGHT;
    painter.layout_job(job)
}

/// [`super::text::wrapped_label`], read from the right in a right-to-left language.
fn said(ui: &mut egui::Ui, text: &str, font: egui::FontId, color: Color32, rows: usize, rtl: bool) {
    if !rtl {
        super::text::wrapped_label(ui, text, font, color, rows);
        return;
    }
    let g = super::text::elide_rows(ui, text, font, color, ui.available_width(), rows);
    let cut = g.elided || g.text().ends_with('…') && !text.ends_with('…');
    let g = from_right(ui.painter(), &g);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), g.size().y), Sense::hover());
    ui.painter().galley(r.right_top(), g, color);
    if cut {
        resp.on_hover_text(text);
    }
}

/// A row of a card: it runs from the right, and breaks there, in a right-to-left language.
fn row_of(ui: &mut egui::Ui, rtl: bool, wrap: bool, add: impl FnOnce(&mut egui::Ui)) {
    let row = if rtl { egui::Layout::right_to_left(egui::Align::Min) } else { egui::Layout::left_to_right(egui::Align::Min) };
    let row = if wrap { row.with_cross_align(egui::Align::Center).with_main_wrap(true) } else { row };
    let size = Vec2::new(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, row, add);
}

/// The height of a card before it is drawn.
fn card_height(painter: &Painter, th: &Theme, t: &Toast, card_w: f32, rows: usize) -> f32 {
    let w = card_w - ICON_W - CLOSE_W - space::LG;
    let line = card_w < CARD_W;
    let title = line && t.actions.iter().any(|a| a.primary);
    let tall = |s: &str, role: Role, rows: usize| super::text::elide_rows_on(painter, s, th.font(role), Color32::PLACEHOLDER, w, rows).size().y;
    let role = if t.actions.is_empty() { Role::Body } else { Role::BodyStrong };
    let rows = if title { TITLE_ROWS } else if t.level == Level::Error { TEXT_ROWS } else { rows };
    let mut body = tall(&told(t), role, rows);
    if let Some(d) = t.details.as_deref().filter(|d| !d.is_empty() && !title) {
        body += space::XS + tall(d, Role::Caption, detail_rows(t, line));
    }
    let mut h = 2.0 * (space::SM + crate::theme::stroke::HAIRLINE) + body.max(CLOSE_W).max(control::BADGE_H);
    if t.action.is_some() || t.also.is_some() || t.level == Level::Error {
        h += space::XS + th.control_h(ControlSize::Medium);
    }
    if !t.actions.is_empty() && !title {
        let start = ICON_W + space::SM;
        let (mut x, mut lines) = (start, 1);
        for a in &t.actions {
            let text = painter.layout_no_wrap(crate::rtl::display(&a.label).into_owned(), th.font(Role::Label), Color32::PLACEHOLDER);
            let least = if a.primary { control::BUTTON_MIN_W } else { 0.0 };
            let b = (text.size().x.ceil() + 2.0 * super::button::pad_x(ControlSize::Small)).max(least);
            if x > start && x + b > card_w {
                (x, lines) = (0.0, lines + 1);
            }
            x += b + space::SM;
        }
        h += 2.0 * space::XS + lines as f32 * th.control_h(ControlSize::Small) + (lines - 1) as f32 * space::XS;
    }
    h
}

/// Rows of a message's details; a narrow choice without a first button still says all of it.
fn detail_rows(t: &Toast, line: bool) -> usize {
    match (t.actions.is_empty(), line) {
        (true, _) => DETAIL_ROWS,
        (false, false) => CHOICE_ROWS,
        (false, true) => 4 * CHOICE_ROWS,
    }
}

/// How and where the stack is drawn this frame. It follows from the messages and from what is
/// around them alone, never from the frame before: a stack that did would change places in turn.
struct Form {
    card_w: f32,
    /// Rows a message that is no error may take.
    rows: usize,
    rect: Rect,
    heights: Heights,
}

/// `one_line`: a choice may be cut to its title.
fn form_in(ctx: &egui::Context, q: &Toasts, one_line: bool, bottom: f32, room: Rect, keep: &[Rect]) -> Form {
    let th = crate::theme::of(ctx);
    let shown = q.visible_idx();
    let row_h = ctx.fonts(|f| f.row_height(&th.font(Role::Body)));
    let heights = std::cell::RefCell::new(Heights::load(ctx, content_key(ctx, &th, row_h, q, &shown)));
    let top = ctx.screen_rect().top();
    let rows = |p: Pos2| note_rows(p.y - top, shown.len(), row_h);
    let painter = ctx.debug_painter();
    let high = |w: f32, p: Pos2| {
        let n = rows(p);
        if let Some(h) = heights.borrow().get(w, n) {
            return h;
        }
        let cards: f32 = shown.iter().map(|i| card_height(&painter, &th, &q.live[*i], w, n)).sum();
        let more = if q.overflow() > 0 { th.control_h(ControlSize::Small) + space::SM } else { 0.0 };
        let h = cards + more + space::SM * shown.len().saturating_sub(1) as f32;
        heights.borrow_mut().set(w, n, h);
        h
    };
    let card_w = if one_line { width_for(room, bottom, keep, &high) } else { CARD_W };
    let size = |p: Pos2| Vec2::new(card_w + FRAME_W, high(card_w, p));
    let p = corner_for(room, bottom, keep, &size);
    let (rect, rows) = (Rect::from_min_max(p - size(p), p), rows(p));
    let heights = heights.into_inner();
    ctx.data_mut(|d| d.insert_temp(heights_id(), heights.clone()));
    Form { card_w, rows, rect, heights }
}

/// Where [`show_clear`] draws the messages.
pub fn place(ctx: &egui::Context, q: &Toasts, bottom: f32, room: Rect, keep: &[Rect]) -> Rect {
    form_in(ctx, q, q.one_line, bottom, room, keep).rect
}

/// The room the messages want before their place is known: whole cards, with all rows a window of
/// this height gives them.
pub fn wanted(ctx: &egui::Context, q: &Toasts) -> Vec2 {
    if q.live.is_empty() {
        return Vec2::new(STACK_W, CARD_H);
    }
    form_in(ctx, q, false, 0.0, ctx.screen_rect(), &[]).rect.size()
}

/// Whether the messages stay clear of `ask` where [`show_clear`] would draw them.
pub fn clear_of(ctx: &egui::Context, q: &Toasts, bottom: f32, room: Rect, keep: &[Rect], ask: Rect) -> bool {
    !place(ctx, q, bottom, room, keep).intersects(ask)
}

/// Not drawn this frame, and no older for it: their time goes on when they are shown again.
pub fn hold(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<(f64, f64)>(clock_id()));
}

/// Draw and age toasts. Returns what a clicked action runs: the toast's command when it has
/// one, otherwise its label.
pub fn show(
    ctx: &egui::Context,
    th: &Theme,
    cat: &Catalog,
    q: &mut Toasts,
    bottom: f32,
) -> Option<String> {
    show_clear(ctx, th, cat, q, bottom, ctx.screen_rect(), &[])
}

/// As `show`, in the corner of `room` and keeping the stack off `keep` (see [`corner`]).
pub fn show_clear(
    ctx: &egui::Context,
    th: &Theme,
    cat: &Catalog,
    q: &mut Toasts,
    bottom: f32,
    room: Rect,
    keep: &[Rect],
) -> Option<String> {
    if q.live.is_empty() {
        ctx.data_mut(|d| {
            d.remove::<f32>(measured_id());
            d.remove::<(f64, f64)>(clock_id());
            d.remove::<Heights>(heights_id());
        });
        return None;
    }
    let before = q.live.len();
    let mut hovered = None;
    let mut action = None;
    let mut fired: Option<Option<u64>> = None;
    let mut close = None;
    let mut chose = None;
    let mut open_history = false;
    let shown = q.visible_idx();
    // a new card slides in 8 px from the right over 200 ms; reduced motion shows it at once
    let enter_id = egui::Id::new(("ddc.toast.enter", q.live.len()));
    // egui jumps to the target on an id's first use: seed it with 0
    if !ctx.data(|d| d.get_temp::<bool>(enter_id).unwrap_or(false)) {
        ctx.data_mut(|d| d.insert_temp(enter_id, true));
        ctx.animate_value_with_time(enter_id, 0.0, 0.0);
    }
    let enter = ctx.animate_value_with_time(
        enter_id,
        1.0,
        if th.reduced_motion { 0.0 } else { ENTER_S },
    );
    let slide = slide_offset(enter, th.reduced_motion);
    let screen = ctx.screen_rect();
    let Form { card_w, rows: note, rect, mut heights } = form_in(ctx, q, q.one_line, bottom, room, keep);
    let line = card_w < CARD_W;
    let rtl = cat.lang.is_rtl();
    // by its own corner and size: an anchor would place this frame by the size of the last one
    let area = egui::Area::new(egui::Id::new("ddc.toasts"))
        .fixed_pos(rect.min.max(screen.min) + Vec2::new(slide, 0.0))
        .default_size(rect.size())
        .constrain(false)
        .order(crate::z::Z::Toast.order())
        .interactable(true)
        .show(ctx, |ui| {
            let begun = ui.max_rect().size();
            ui.spacing_mut().item_spacing.y = space::SM;
            let more = q.overflow();
            if more > 0 {
                let n = more.to_string();
                let label = cat.tf("toast.more", &[("n", &n)]);
                let b = Button::new(&label, Variant::Quiet).small().show(ui, th);
                if b.on_hover_text(cat.t("toast.more_tip")).clicked() {
                    open_history = true;
                }
            }
            for (i, &li) in shown.iter().enumerate() {
                let t = &q.live[li];
                let col = super::surface::Tone::of_level(t.level).foreground(th.sem());
                let mut body_rect = Rect::NOTHING;
                let r = egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::symmetric(space::MD as i8, space::SM as i8))
                    .corner_radius(th.radius("lg"))
                    .shadow(th.shadow(2))
                    .show(ui, |ui| {
                        ui.set_width(card_w);
                        ui.spacing_mut().item_spacing = Vec2::new(space::SM, space::XS);
                        row_of(ui, rtl, false, |ui| {
                            // the level is told by the icon shape, the colour only backs it up
                            let (mark, mark_resp) = ui
                                .allocate_exact_size(Vec2::new(ICON_W, control::BADGE_H), Sense::hover());
                            let ic = Rect::from_center_size(mark.center(), Vec2::splat(icon_size::SM));
                            let ctx = ui.ctx().clone();
                            super::with_icons(&ctx, |icons| {
                                icons.paint(ui, toast_icon(t.level), icon_size::SM as u32, ic, col)
                            });
                            mark_resp.on_hover_text(cat.t(level_label_key(t.level)));
                            let text = told(t);
                            ui.scope(|ui| {
                                ui.set_width(card_w - ICON_W - CLOSE_W - space::LG);
                                let side = if rtl { egui::Align::Max } else { egui::Align::Min };
                                let body = ui.with_layout(egui::Layout::top_down(side), |ui| {
                                    if let Some(a) = t.actions.iter().find(|a| a.primary).filter(|_| line) {
                                        // the title alone: it opens what the first button does
                                        let g = super::text::elide_rows(ui, &text, th.font(Role::BodyStrong), th.c("accent"), ui.available_width(), TITLE_ROWS);
                                        let g = if rtl { from_right(ui.painter(), &g) } else { g };
                                        let h = g.size().y.max(CLOSE_W);
                                        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
                                        let x = if rtl { r.right() } else { r.left() };
                                        ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, th.c("accent"));
                                        ui.ctx().data_mut(|d| d.insert_temp(button_rect_id(i, &a.command), r));
                                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
                                        let tip = format!("{text}\n{}", t.details.as_deref().unwrap_or_default());
                                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip.trim_end()).clicked() {
                                            action = Some(a.command.clone());
                                            chose = Some(li);
                                        }
                                        return;
                                    }
                                    // a choice toast leads with a title, its line explains it
                                    let role = if t.actions.is_empty() { Role::Body } else { Role::BodyStrong };
                                    // a long error is cut to a few rows; the full text is on hover and on Copy
                                    let rows = if t.level == Level::Error { TEXT_ROWS } else { note };
                                    said(ui, &text, th.font(role), th.c("text.primary"), rows, rtl);
                                    if let Some(d) = t.details.as_deref().filter(|d| !d.is_empty()) {
                                        said(ui, d, th.font(Role::Caption), th.c("text.secondary"), detail_rows(t, line), rtl);
                                    }
                                });
                                body_rect = body.response.rect;
                                if rtl {
                                    body_rect.min.x = ui.max_rect().left();
                                } else {
                                    body_rect.max.x = ui.max_rect().right();
                                }
                            });
                            let (cr, _) =
                                ui.allocate_exact_size(Vec2::splat(CLOSE_W), Sense::hover());
                            let resp =
                                ui.interact(cr, close_id(i), Sense::click());
                            let fg = super::paint_state(ui, th, cr, &resp, false);
                            let ic = Rect::from_center_size(cr.center(), Vec2::splat(icon_size::SM));
                            let ctx = ui.ctx().clone();
                            super::with_icons(&ctx, |icons| {
                                icons.paint(ui, "close", icon_size::SM as u32, ic, fg)
                            });
                            if resp.on_hover_text(cat.t("toast.dismiss")).clicked() {
                                close = Some(li);
                            }
                        });
                        let copyable = t.level == Level::Error;
                        if t.action.is_some() || t.also.is_some() || copyable {
                            row_of(ui, rtl, true, |ui| {
                                ui.add_space(ICON_W + space::SM);
                                if let Some(a) = &t.action {
                                    let b = Button::new(a, Variant::Quiet).show(ui, th);
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(button_rect_id(i, "action"), b.rect)
                                    });
                                    if b.clicked() {
                                        action =
                                            Some(t.command.clone().unwrap_or_else(|| a.clone()));
                                        fired = Some(t.entry);
                                    }
                                }
                                if let Some((label, command)) = &t.also {
                                    let b = Button::new(label, Variant::Quiet).show(ui, th);
                                    ui.ctx().data_mut(|d| d.insert_temp(button_rect_id(i, "also"), b.rect));
                                    if b.clicked() {
                                        action = Some(command.clone());
                                    }
                                }
                                if copyable {
                                    let label = cat.t("toast.copy");
                                    let b = Button::new(&label, Variant::Quiet).show(ui, th);
                                    ui.ctx()
                                        .data_mut(|d| d.insert_temp(button_rect_id(i, "copy"), b.rect));
                                    if b.clicked() {
                                        ui.ctx().copy_text(t.copy_text());
                                    }
                                }
                            });
                        }
                        if !t.actions.is_empty() && !(line && t.actions.iter().any(|a| a.primary)) {
                            ui.add_space(space::XS);
                            row_of(ui, rtl, true, |ui| {
                                ui.add_space(ICON_W + space::SM);
                                for a in &t.actions {
                                    let v = if a.primary { Variant::Primary } else { Variant::Quiet };
                                    let b = Button::new(&a.label, v).small().show(ui, th);
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(button_rect_id(i, &a.command), b.rect)
                                    });
                                    if b.clicked() {
                                        action = Some(a.command.clone());
                                        chose = Some(li);
                                    }
                                }
                            });
                        }
                    });
                if r.response.contains_pointer() {
                    hovered = Some(i);
                    // a click on the text closes a message that goes by itself; an error and a
                    // choice wait for their own buttons
                    let passing = t.level != Level::Error && t.actions.is_empty();
                    let at = ui.input(|x| x.pointer.primary_clicked().then(|| x.pointer.interact_pos()).flatten());
                    if passing && at.is_some_and(|p| body_rect.contains(p)) {
                        close = Some(li);
                    }
                }
            }
            // egui takes the clicks of an area by the size of its last frame: at a new place that
            // would reach over what the messages have just made room for
            let drawn = ui.min_rect();
            if (drawn.size() - begun).abs().max_elem() > 0.5 {
                ui.interact(drawn, ui.layer_id().id.with("move"), Sense::hover());
            }
        });
    let h = area.response.rect.height();
    let known = heights.get(card_w, note).is_some_and(|x| (x - h).abs() < 0.5);
    heights.set(card_w, note, h);
    ctx.data_mut(|d| {
        d.insert_temp(measured_id(), h);
        d.insert_temp(heights_id(), heights);
    });
    if !known {
        // the place was judged by a height that was off: once more with the drawn one
        ctx.request_repaint();
    }
    // Esc over a toast closes only that toast: consumed so a tool or dialog drawn later keeps
    // its state (handlers that ran earlier this frame already saw the key)
    if let Some(k) = hovered {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            close = shown.get(k).copied();
        }
    }
    // a choice is made once: the card goes with the click
    if let Some(li) = close.or(chose) {
        q.dismiss(li);
        hovered = None;
    }
    // frames come only on input or at the next expiry, so age by the real time since the last
    // frame, capped by what was asked for (a stalled frame does not eat a toast's life)
    let now = ctx.input(|i| i.time);
    let clock = clock_id();
    let (last, asked) = ctx
        .data(|d| d.get_temp::<(f64, f64)>(clock))
        .unwrap_or((now, 0.0));
    q.tick(age_step(now - last, asked), hovered);
    if q.live.len() != before {
        // the expired card was drawn this frame: one more frame takes it off the screen
        ctx.request_repaint();
    }
    let next = q.next_expiry(hovered);
    ctx.data_mut(|d| d.insert_temp(clock, (now, next.unwrap_or(0.0))));
    if let Some(s) = next {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(s + EXPIRY_SLACK));
    }
    if open_history {
        q.release_hidden_errors();
        return Some(crate::notify::HISTORY_CMD.to_string());
    }
    if let Some(f) = fired {
        q.fired_entry = f;
        // a step toast is spent once clicked: a second click must not step another entry
        if let Some(e) = f {
            q.live.retain(|t| t.entry != Some(e));
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::Level;
    use egui::{Event, Key, RawInput};

    #[test]
    fn a_choice_shrinks_to_its_title_only_where_the_whole_one_covers_something() {
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        let width = |room: Rect, keep: &[Rect]| width_in(room, 24.0, 130.0, LINE_H, keep);
        // the plan of a 1366 x 768 window with the right panel open
        let room = rect(40.0, 150.0, 1125.0, 740.0);
        assert_eq!(width(room, &[]), CARD_W);
        assert_eq!(width(rect(40.0, 150.0, 1125.0, 200.0), &[]), CARD_W, "a low room");
        let slim = rect(300.0, 150.0, 600.0, 740.0);
        let got = width(slim, &[]);
        assert!(got < CARD_W && fits(slim, 24.0, Vec2::new(got + FRAME_W, LINE_H), &[]), "a narrow plan: {got}");
        assert_eq!(width(room, &[rect(737.0, 162.0, 1113.0, 728.0)]), CARD_W, "beside the card in its corner");
        // the card at every place and width it can have there: something always fits
        for w in [320.0, 376.0, 488.0] {
            for k in 0..=20 {
                let x = 52.0 + (1113.0 - 52.0 - w) * k as f32 / 20.0;
                let card = rect(x, 162.0, x + w, 728.0);
                let got = width(room, &[card]);
                assert!(fits(room, 24.0, Vec2::new(got + FRAME_W, if got < CARD_W { LINE_H } else { 130.0 }), &[card]), "{card:?}");
            }
        }
        assert!(width(room, &[rect(394.0, 162.0, 770.0, 728.0)]) < CARD_W, "a card in the middle");
    }

    #[test]
    fn the_stack_keeps_off_what_must_stay_free() {
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        let size = Vec2::new(406.0, 150.0);
        let lies = |screen: Rect, keep: &[Rect]| {
            let p = corner(screen, 24.0, size, keep);
            let r = Rect::from_min_max(p - size, p);
            assert!(screen.contains_rect(r), "{r:?} is out of the window");
            r
        };
        let wide = rect(0.0, 0.0, 1280.0, 800.0);
        let home = lies(wide, &[]);
        // beside the card at the right, over nothing of it
        let (card, input) = (rect(592.0, 256.0, 968.0, 732.0), rect(600.0, 600.0, 960.0, 724.0));
        let r = lies(wide, &[card, input]);
        assert!(!r.intersects(card) && r.right() < card.left() && r.bottom() <= card.bottom());
        // a card at the left leaves the stack where it was
        assert_eq!(lies(wide, &[rect(52.0, 256.0, 428.0, 732.0), rect(60.0, 600.0, 420.0, 724.0)]), home);
        // no room beside a tall card of a narrow window: over its talk, never over its input
        let narrow = rect(0.0, 0.0, 760.0, 600.0);
        let (card, input) = (rect(372.0, 60.0, 748.0, 560.0), rect(380.0, 430.0, 740.0, 552.0));
        let r = lies(narrow, &[card, input]);
        assert!(!r.intersects(input), "{r:?} lies on the input");
        // a folded card's button alone
        let button = rect(924.0, 688.0, 968.0, 732.0);
        assert!(!lies(wide, &[button]).intersects(button));
    }

    #[test]
    fn toast_slides_8px_and_not_with_reduced_motion() {
        assert_eq!(slide_offset(0.0, false), 8.0);
        assert_eq!(slide_offset(1.0, false), 0.0);
        assert_eq!(slide_offset(0.0, true), 0.0);
        assert_eq!(MORE_H, 24.0);
    }

    fn tab() -> RawInput {
        RawInput {
            events: vec![Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn close_target_is_24_and_both_controls_take_keyboard_focus() {
        let ctx = crate::theme::headless_ctx();
        let mut th = Theme::new(crate::theme::Mode::Light, crate::theme::Density::Compact);
        let cat = Catalog::new(crate::Lang::En);
        let mut q = Toasts::default();
        q.push_step(Level::Info, "done", "Undo", "edit.undo", Some(1));
        let mut seen = Vec::new();
        for i in 0..4 {
            let input = if i == 0 { RawInput::default() } else { tab() };
            let _ = ctx.run(input, |c| {
                th.apply(c);
                show(c, &th, &cat, &mut q, 0.0);
            });
            seen.push(ctx.memory(|m| m.focused()));
        }
        let r = ctx.read_response(close_id(0)).expect("close target drawn");
        assert!(r.rect.width() >= control::HIT_MIN && r.rect.height() >= control::HIT_MIN);
        assert!(r.sense.is_focusable());
        let ids: std::collections::HashSet<_> = seen.iter().flatten().collect();
        assert!(ids.len() >= 2, "tab reaches the close target and the action: {seen:?}");
    }

    #[test]
    fn stack_grows_with_rows() {
        assert_eq!(stack_height(0, true), 0.0);
        assert!(stack_height(3, false) > stack_height(1, false));
        assert!(stack_height(3, true) > stack_height(3, false));
    }

    fn frames(ctx: &egui::Context, q: &mut Toasts) {
        let (th, cat) = (
            Theme::new(crate::Mode::Light, crate::Density::Compact),
            Catalog::new(crate::Lang::En),
        );
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1280.0, 720.0),
            )),
            ..Default::default()
        };
        for _ in 0..3 {
            let _ = ctx.run(input.clone(), |c| {
                show(c, &th, &cat, q, 24.0);
            });
        }
    }

    #[test]
    fn measured_stack_height_two_line_toast() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push(crate::notify::Level::Info, "Saved", None);
        frames(&ctx, &mut q);
        let one = stack_height_in(&ctx, 1, false);
        let mut q2 = Toasts::default();
        let long = "A long message that needs several lines to fit inside one toast card ".repeat(3);
        q2.push(crate::notify::Level::Info, long, Some("Undo".into()));
        let ctx2 = crate::theme::headless_ctx();
        frames(&ctx2, &mut q2);
        let two = stack_height_in(&ctx2, 1, false);
        assert!(one > 0.0 && two > one);
        assert_ne!(two, stack_height(1, false));
    }

    #[test]
    fn stack_height_zero_without_toasts() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push(crate::notify::Level::Info, "Saved", None);
        frames(&ctx, &mut q);
        q.live.clear();
        frames(&ctx, &mut q);
        assert_eq!(stack_height_in(&ctx, 0, false), 0.0);
        assert_eq!(stack_height_in(&ctx, 1, false), stack_height(1, false));
    }

    const LEVELS: [Level; 4] = [Level::Info, Level::Success, Level::Warning, Level::Error];

    #[test]
    fn every_level_has_a_distinct_existing_icon_and_name() {
        let icons: std::collections::HashSet<_> = LEVELS.iter().map(|l| toast_icon(*l)).collect();
        assert_eq!(icons.len(), LEVELS.len());
        for l in LEVELS {
            let n = toast_icon(l);
            assert!(crate::icons::source(n).is_some(), "{n}");
            assert!(crate::icons::source(&format!("{n}.fill")).is_some(), "{n}.fill");
            assert!(crate::icons::rasterize(n, icon_size::SM as u32).is_ok(), "{n}");
        }
        let cat = Catalog::new(crate::Lang::En);
        let ru = Catalog::new(crate::Lang::Ru);
        for l in LEVELS {
            let k = level_label_key(l);
            assert!(cat.table(crate::Lang::En).contains_key(k), "{k}");
            assert!(ru.table(crate::Lang::Ru).contains_key(k), "{k}");
        }
        assert!(cat.table(crate::Lang::En).contains_key("toast.copy"));
        assert!(ru.table(crate::Lang::Ru).contains_key("toast.copy"));
    }

    #[test]
    fn level_tones_are_distinct_and_readable_in_both_themes() {
        use super::super::surface::Tone;
        for mode in [crate::Mode::Light, crate::Mode::Dark] {
            let th = Theme::new(mode, crate::Density::Compact);
            let bg = th.c("bg.panel");
            let cols: Vec<_> = LEVELS
                .iter()
                .map(|l| Tone::of_level(*l).foreground(th.sem()))
                .collect();
            for (l, c) in LEVELS.iter().zip(&cols) {
                let r = crate::theme::contrast(*c, bg);
                assert!(r >= 3.0, "{mode:?} {l:?}: {r:.2}");
            }
            let uniq: std::collections::HashSet<_> = cols.iter().collect();
            assert_eq!(uniq.len(), LEVELS.len(), "{mode:?}");
        }
    }

    /// Runs frames, then a click at `p`; returns (command of a clicked action, copied text).
    fn click(ctx: &egui::Context, q: &mut Toasts, p: egui::Pos2) -> (Option<String>, Option<String>) {
        let (th, cat) = (
            Theme::new(crate::Mode::Light, crate::Density::Compact),
            Catalog::new(crate::Lang::En),
        );
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 720.0)));
        let btn = |pressed| Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut got = (None, None);
        for ev in [Event::PointerMoved(p), btn(true), btn(false)] {
            let input = RawInput {
                screen_rect: screen,
                events: vec![ev],
                ..Default::default()
            };
            let out = ctx.run(input, |c| {
                if let Some(a) = show(c, &th, &cat, q, 24.0) {
                    got.0 = Some(a);
                }
            });
            for c in out.platform_output.commands {
                if let egui::OutputCommand::CopyText(s) = c {
                    got.1 = Some(s);
                }
            }
        }
        got
    }

    fn rect_of(ctx: &egui::Context, i: usize, which: &str) -> Option<egui::Rect> {
        ctx.data(|d| d.get_temp::<egui::Rect>(button_rect_id(i, which)))
    }

    #[test]
    fn a_huge_error_is_a_card_of_a_few_rows_and_copies_whole() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        let long = "Import failed: unexpected token in a very long line of the source file ".repeat(60);
        let det = "row 3: bad unit
".repeat(80);
        q.push_details(Level::Error, long.clone(), det.clone());
        frames(&ctx, &mut q);
        let h = stack_height_in(&ctx, 1, false);
        let mut q2 = Toasts::default();
        q2.push_details(Level::Error, "Import failed", "row 3: bad unit");
        let ctx2 = crate::theme::headless_ctx();
        frames(&ctx2, &mut q2);
        let short = stack_height_in(&ctx2, 1, false);
        assert!(h < short + 160.0, "card of {h} px for a huge error, short one {short}");
        let r = rect_of(&ctx, 0, "copy").expect("Copy");
        let (_, copied) = click(&ctx, &mut q, r.center());
        assert_eq!(copied.unwrap(), format!("{long}
{det}"));
    }

    #[test]
    fn error_toast_copies_exact_text_with_details() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push_details(Level::Error, "Import failed", "line 1\nline 2");
        frames(&ctx, &mut q);
        let r = rect_of(&ctx, 0, "copy").expect("error toast has Copy");
        let (act, copied) = click(&ctx, &mut q, r.center());
        assert_eq!(copied.as_deref(), Some("Import failed\nline 1\nline 2"));
        assert_eq!(act, None);
        assert_eq!(q.live.len(), 1, "copying does not dismiss");
    }

    #[test]
    fn only_errors_get_copy_and_undo_action_still_runs() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push_step(Level::Success, "Deleted", "Undo", "edit.undo", Some(7));
        frames(&ctx, &mut q);
        assert!(rect_of(&ctx, 0, "copy").is_none());
        let r = rect_of(&ctx, 0, "action").expect("action drawn");
        let (act, copied) = click(&ctx, &mut q, r.center());
        assert_eq!(act.as_deref(), Some("edit.undo"));
        assert_eq!(q.fired_entry, Some(7), "the host learns which entry to step");
        assert!(q.live.is_empty(), "a clicked step toast is spent");
        assert_eq!(copied, None);

        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push_cmd(Level::Error, "Save failed", "Retry", "file.save");
        frames(&ctx, &mut q);
        let a = rect_of(&ctx, 0, "action").unwrap();
        let c = rect_of(&ctx, 0, "copy").unwrap();
        assert!(a.max.x <= c.min.x, "action first, Copy after it");
        let (act, copied) = click(&ctx, &mut q, a.center());
        assert_eq!(act.as_deref(), Some("file.save"));
        assert_eq!(copied, None);
    }

    #[test]
    fn choice_toast_runs_the_clicked_command_and_closes() {
        use crate::notify::ToastAction;
        let acts = || {
            vec![
                ToastAction::new("What's new", "x.news", true),
                ToastAction::new("Later", "x.later", false),
                ToastAction::new("Skip this version", "x.skip", false),
            ]
        };
        for (k, want) in ["x.news", "x.later", "x.skip"].into_iter().enumerate() {
            let ctx = crate::theme::headless_ctx();
            let mut q = Toasts::default();
            q.push_choice(Level::Info, "Version 2 is available", Some("Faster".into()), acts());
            frames(&ctx, &mut q);
            let rects: Vec<_> = ["x.news", "x.later", "x.skip"]
                .iter()
                .map(|c| rect_of(&ctx, 0, c).expect("choice drawn"))
                .collect();
            assert!(rects[0].max.x <= rects[1].min.x || rects[0].max.y <= rects[1].min.y);
            let (act, _) = click(&ctx, &mut q, rects[k].center());
            assert_eq!(act.as_deref(), Some(want));
            assert!(q.live.is_empty(), "the card closes on a choice");
        }
        let mut q = Toasts::default();
        q.push_choice(Level::Info, "Version 2 is available", None, acts());
        q.push_choice(Level::Info, "Version 2 is available", None, acts());
        assert_eq!(q.live.len(), 1, "one choice toast per title");
        assert!(q.live[0].left > crate::notify::LIFE_ACTION);
        q.dismiss_command("x.skip");
        assert!(q.live.is_empty());
    }

    #[test]
    fn choice_row_is_concentric_with_the_card() {
        // small buttons (radius sm) sit one card padding (SM) inside the card corner (lg)
        for mode in [crate::Mode::Light, crate::Mode::Dark] {
            let th = Theme::new(mode, crate::Density::Compact);
            assert_eq!(th.radius("lg"), th.radius("sm") + space::SM, "{mode:?}");
        }
        for v in [ICON_W, space::SM, space::XS, space::MD, CLOSE_W] {
            assert_eq!(v % space::XS, 0.0, "{v} off the 4-pt grid");
        }
    }

    #[test]
    fn escape_dismisses_the_hovered_toast() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push(Level::Error, "bad", None);
        frames(&ctx, &mut q);
        let r = ctx.read_response(close_id(0)).expect("drawn").rect;
        let (th, cat) = (
            Theme::new(crate::Mode::Light, crate::Density::Compact),
            Catalog::new(crate::Lang::En),
        );
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 720.0)));
        let esc = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        for events in [vec![Event::PointerMoved(r.center())], vec![esc]] {
            let input = RawInput {
                screen_rect: screen,
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |c| {
                show(c, &th, &cat, &mut q, 24.0);
            });
        }
        assert!(q.live.is_empty());
    }

    /// One idle frame at `time`; returns the repaint the frame asked for.
    fn idle_at(ctx: &egui::Context, q: &mut Toasts, time: f64) -> std::time::Duration {
        idle_with(ctx, q, time, vec![])
    }

    fn idle_with(ctx: &egui::Context, q: &mut Toasts, time: f64, events: Vec<Event>) -> std::time::Duration {
        let (th, cat) = (
            Theme::new(crate::Mode::Light, crate::Density::Compact),
            Catalog::new(crate::Lang::En),
        );
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 720.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let out = ctx.run(input, |c| {
            show(c, &th, &cat, q, 24.0);
        });
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    #[test]
    fn an_error_toast_alone_asks_for_no_repaint() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push(Level::Error, "bad", None);
        for i in 0..4 {
            idle_at(&ctx, &mut q, i as f64 * 0.1);
        }
        assert_eq!(idle_at(&ctx, &mut q, 60.0), std::time::Duration::MAX);
        assert_eq!(q.live.len(), 1, "the error stays until dismissed");
    }

    #[test]
    fn a_timed_toast_wakes_once_at_its_expiry_then_stops() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push(Level::Info, "Saved", None);
        for i in 0..4 {
            idle_at(&ctx, &mut q, i as f64 * 0.01);
        }
        // the card slides in over ENTER_S and egui keeps an immediate repaint for one frame
        // after the last animated one, so the first idle frame comes one frame after the slide
        let end = f64::from(ENTER_S);
        idle_at(&ctx, &mut q, end);
        let idle = end + 0.05;
        let d = idle_at(&ctx, &mut q, idle).as_secs_f64();
        assert!(d > 3.0 && d <= crate::notify::LIFE + EXPIRY_SLACK, "wake at expiry: {d}");
        // the asked wake comes: the toast is gone and nothing more is asked
        let d = idle_at(&ctx, &mut q, idle + d);
        assert!(q.live.is_empty(), "expired on the planned frame");
        idle_at(&ctx, &mut q, 4.5);
        assert_eq!(idle_at(&ctx, &mut q, 4.6), std::time::Duration::MAX, "after {d:?}");
    }

    /// Where the text of the first card stands: left of its close target.
    fn text_of_first(ctx: &egui::Context) -> egui::Pos2 {
        let close = ctx.read_response(close_id(0)).expect("close target drawn").rect;
        egui::pos2(close.left() - 200.0, close.center().y)
    }

    #[test]
    fn the_time_of_a_message_stands_still_under_the_pointer() {
        let ctx = crate::theme::headless_ctx();
        let mut q = Toasts::default();
        q.push(Level::Info, "The sheet was saved in the folder of the project", None);
        for i in 0..40 {
            idle_at(&ctx, &mut q, f64::from(i) * 0.02);
        }
        let on = text_of_first(&ctx);
        idle_with(&ctx, &mut q, 0.9, vec![Event::PointerMoved(on)]);
        idle_at(&ctx, &mut q, 1.0);
        let left = q.live[0].left;
        for i in 0..60 {
            idle_at(&ctx, &mut q, 1.0 + f64::from(i));
        }
        assert_eq!(q.live[0].left, left, "a minute under the pointer");
        idle_with(&ctx, &mut q, 60.0, vec![Event::PointerMoved(egui::pos2(5.0, 5.0))]);
        for i in 0..80 {
            idle_at(&ctx, &mut q, 60.0 + f64::from(i) * 0.1);
        }
        assert!(q.live.is_empty(), "it goes once the pointer is away");
    }

    #[test]
    fn three_long_messages_stay_inside_a_low_window() {
        let (th, cat) = (
            Theme::new(crate::Mode::Light, crate::Density::Compact),
            Catalog::new(crate::Lang::En),
        );
        let long = "Check this result before use, some loads found no support. ".repeat(20);
        for h in [600.0, 700.0, 1000.0] {
            let ctx = crate::theme::headless_ctx();
            let mut q = Toasts::default();
            for i in 0..4 {
                q.push(Level::Warning, format!("{i} {long}"), Some("Undo".into()));
                q.push_details(Level::Warning, format!("d{i} {long}"), long.clone());
            }
            let input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, h))),
                ..Default::default()
            };
            for _ in 0..3 {
                let _ = ctx.run(input.clone(), |c| {
                    show(c, &th, &cat, &mut q, 24.0);
                });
            }
            let stack = stack_height_in(&ctx, 3, true);
            assert!(stack > 200.0 && stack <= h - 24.0 - space::SM, "{stack} in {h}");
        }
        assert_eq!(note_rows(850.0, 1, 18.0), NOTE_ROWS);
        assert_eq!(note_rows(100.0, 3, 18.0), TEXT_ROWS);
    }

    #[test]
    fn a_click_on_the_text_closes_a_message_but_no_error_and_no_choice() {
        use crate::notify::ToastAction;
        let after = |push: &dyn Fn(&mut Toasts)| {
            let ctx = crate::theme::headless_ctx();
            let mut q = Toasts::default();
            push(&mut q);
            frames(&ctx, &mut q);
            let p = text_of_first(&ctx);
            let (act, _) = click(&ctx, &mut q, p);
            assert_eq!(act, None);
            q.live.len()
        };
        assert_eq!(after(&|q| q.push(Level::Warning, "Check the loads of the frame before use", None)), 0);
        assert_eq!(after(&|q| q.push(Level::Error, "The file could not be read to its end", None)), 1);
        let later = || vec![ToastAction::new("Later", "x.later", false)];
        assert_eq!(after(&|q| q.push_choice(Level::Info, "A new version is available now", None, later())), 1);
    }

    #[test]
    fn a_stack_that_shrinks_takes_no_click_beside_it() {
        let (th, cat) = (
            Theme::new(crate::Mode::Light, crate::Density::Compact),
            Catalog::new(crate::Lang::En),
        );
        let ctx = crate::theme::headless_ctx();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 720.0));
        let bottom = 200.0;
        // a button just under the messages
        let end = screen.bottom() - bottom - space::SM;
        let under = Rect::from_min_size(egui::pos2(1000.0, end + 8.0), Vec2::new(100.0, 20.0));
        let run = |q: &mut Toasts, events: Vec<Event>| {
            let mut hit = false;
            let input = RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(input, |c| {
                let area = egui::Area::new(egui::Id::new("under")).fixed_pos(under.min);
                hit |= area.show(c, |ui| ui.allocate_exact_size(under.size(), Sense::click()).1.clicked()).inner;
                show(c, &th, &cat, q, bottom);
            });
            (hit, stack_rect(&ctx))
        };
        let mut q = Toasts::default();
        q.push(Level::Info, "The sheet was saved", None);
        q.push(Level::Info, "The view was saved", None);
        let mut two = Rect::NOTHING;
        for _ in 0..4 {
            two = run(&mut q, vec![]).1;
        }
        q.dismiss(0);
        let at = under.center();
        let btn = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let one = run(&mut q, vec![Event::PointerMoved(at)]).1;
        assert!(one.top() + two.height() > under.bottom() && one.bottom() < under.top(), "{two:?}, then {one:?}");
        let pressed = run(&mut q, vec![btn(true)]).0;
        let released = run(&mut q, vec![btn(false)]).0;
        assert!(pressed || released, "the click under {one:?} went nowhere");
    }

    fn stack_rect(ctx: &egui::Context) -> Rect {
        ctx.memory(|m| m.area_rect(egui::Id::new("ddc.toasts"))).expect("the messages are drawn")
    }

    #[test]
    fn a_late_frame_ages_by_the_asked_wait_and_a_stall_is_capped() {
        assert_eq!(age_step(0.1, 4.0), 0.1);
        assert_eq!(age_step(4.0, 4.0), 4.0);
        assert_eq!(age_step(30.0, 4.0), 4.0 + MAX_STEP);
        assert_eq!(age_step(30.0, 0.0), MAX_STEP);
        assert_eq!(age_step(-1.0, 1.0), 0.0);
        let mut q = Toasts::default();
        q.push(Level::Info, "a", None);
        q.push(Level::Error, "b", None);
        let left = q.next_expiry(None).unwrap();
        assert!((left - crate::notify::LIFE).abs() < 1e-9);
        // the hovered card is paused; the error never expires
        assert_eq!(q.next_expiry(Some(0)), None);
    }
}
