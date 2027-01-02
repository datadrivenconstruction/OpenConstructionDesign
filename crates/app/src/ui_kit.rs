// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Thin UI layer: tokens of the light engineering theme and panel primitives.
//! Application code uses only this module, not egui styles directly.

use crate::expr_field::Scope;
use crate::units::{
    edit_length, parse_edit_length, parse_edit_length_lang, DecimalMark,
    InputError, Units,
};
use egui::{self, Color32, CornerRadius, RichText, Stroke};

pub mod autosave;
pub mod banner;
pub mod card;
pub mod dialog;
pub mod element;
pub mod find;
pub mod free_spot;
pub mod pins;
pub mod size;
pub use autosave::{autosave_section, int_field, AutosaveOut};
pub use card::*;
pub use dialog::*;
pub use element::{element_header, figures, group_title};
pub use size::fmt_size;

#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub bg: Color32,
    pub panel: Color32,
    pub viewport: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
    pub warning: Color32,
    pub border: Color32,
    pub radius: u8,
    pub spacing: f32,
    /// Plan drawing: paper, grid levels, cut lines, poche fill.
    pub paper: Color32,
    pub grid_minor: Color32,
    pub grid_major: Color32,
    pub cut: Color32,
    pub poche: Color32,
    /// Section/elevation drawing: projection and beyond lines, poche by material class
    /// (`MAT_CLASSES` order), line weights cut / projection / beyond / level.
    pub projected: Color32,
    pub beyond: Color32,
    pub mat: [Color32; 6],
    pub lw: [f32; 4],
}

/// Material classes of section poche, in `Tokens::mat` order.
pub const MAT_CLASSES: [&str; 6] = [
    "concrete",
    "masonry",
    "insulation",
    "glass",
    "wood",
    "other",
];

/// Canvas colours derived from the shared theme tokens.
pub fn from_theme(th: &ddc_ui::Theme) -> Tokens {
    Tokens {
        bg: th.c("bg.app"),
        panel: th.c("bg.panel"),
        viewport: th.c("bg.viewport"),
        text: th.c("text.primary"),
        text_dim: th.c("text.secondary"),
        accent: th.c("accent"),
        warning: th.c("warning"),
        border: th.c("border.subtle"),
        radius: th
            .tokens
            .radius
            .get("md")
            .copied()
            .unwrap_or(ddc_ui::theme::radius::MD) as u8,
        spacing: th.tokens.space.unit,
        paper: th.c("canvas.paper"),
        grid_minor: th.c("canvas.grid.minor"),
        grid_major: th.c("canvas.grid.major"),
        cut: th.c("canvas.cut"),
        poche: th.c("canvas.poche"),
        projected: th.c("canvas.projected"),
        beyond: th.c("canvas.beyond"),
        mat: MAT_CLASSES.map(|m| th.c(&format!("canvas.mat.{m}"))),
        lw: ["cut", "projection", "beyond", "level"].map(|k| th.line_px(k)),
    }
}

/// Light tokens for code that runs before the shell theme exists.
pub fn light() -> Tokens {
    from_theme(&ddc_ui::Theme::new(
        ddc_ui::Mode::Light,
        ddc_ui::Density::Compact,
    ))
}

impl Tokens {
    /// Semantic palette of the same theme, for canvas colours outside this struct.
    pub fn sem(&self) -> &'static ddc_ui::theme::Sem {
        ddc_ui::theme::sem(self.paper.r() < 128)
    }
}

pub fn apply(ctx: &egui::Context, t: &Tokens) {
    let mut v = egui::Visuals::light();
    v.panel_fill = t.panel;
    v.window_fill = t.panel;
    v.extreme_bg_color = t.bg;
    v.override_text_color = Some(t.text);
    v.selection.bg_fill = t.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, t.accent);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    let r = CornerRadius::same(t.radius);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        w.corner_radius = r;
    }
    ctx.set_visuals(v);
    ctx.style_mut(|s| s.spacing.item_spacing = egui::vec2(t.spacing, t.spacing * 0.7));
}

pub fn top_bar(ctx: &egui::Context, t: &Tokens, add: impl FnOnce(&mut egui::Ui)) {
    egui::TopBottomPanel::top("ddc-top")
        .frame(egui::Frame::new().fill(t.panel).inner_margin(t.spacing))
        .show(ctx, |ui| ui.horizontal(add));
}

/// Properties: no narrower than `PROPS_MIN_W` (labels and numbers do not wrap); the user's width
/// is stored by the egui panel and in settings (`Prefs::props_width`).
pub const PROPS_MIN_W: f32 = 280.0;
pub const PROPS_W: f32 = 280.0;

pub fn side_panel(
    ctx: &egui::Context,
    t: &Tokens,
    width: f32,
    add: impl FnOnce(&mut egui::Ui),
) -> f32 {
    side_panel_from(ctx, t, PROPS_MIN_W, width, add)
}

/// [`side_panel`] that may be as narrow as `min`.
pub fn side_panel_from(
    ctx: &egui::Context,
    t: &Tokens,
    min: f32,
    width: f32,
    add: impl FnOnce(&mut egui::Ui),
) -> f32 {
    use crate::shell::fold::{dock_max, PANEL_MAX_W};
    let max = dock_max(PANEL_MAX_W, min, ctx.screen_rect().width());
    egui::SidePanel::right("ddc-props")
        .resizable(true)
        .min_width(min)
        .max_width(max)
        .default_width(width.clamp(min, max))
        .frame(
            egui::Frame::new()
                .fill(t.panel)
                // the window margin: a panel's rows inset as a dialog's do
                .inner_margin(egui::Margin::same(ddc_ui::theme::space::MD as i8)),
        )
        .show(ctx, add)
        .response
        .rect
        .width()
}

pub fn viewport_panel(
    ctx: &egui::Context,
    t: &Tokens,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.viewport))
        .show(ctx, add)
        .response
        .rect
}

/// Collapsible section header: chevron + small-caps caption; click toggles, state persists for
/// the session. Returns whether the section is open.
pub fn heading(ui: &mut egui::Ui, text: &str) -> bool {
    heading_keyed(ui, text, text, None)
}

/// Memory id of a section's open state: `heading` uses its text, the properties panel a key
/// that includes the element category.
pub fn section_id(state_key: &str) -> egui::Id {
    egui::Id::new(("ddc.section", state_key))
}

/// The rows under a [`heading`]: a closed one with nothing pinned gives none.
pub enum Section<'a> {
    Open(&'a mut egui::Ui),
    /// Closed: the rows run unseen, and those pinned are drawn in their block.
    Shut(Box<egui::Ui>),
}

impl Section<'_> {
    pub fn ui(&mut self) -> &mut egui::Ui {
        match self {
            Section::Open(ui) => ui,
            Section::Shut(ui) => ui,
        }
    }
}

/// [`heading`] and its rows.
pub fn section<'a>(ui: &'a mut egui::Ui, text: &str) -> Option<Section<'a>> {
    section_keyed(ui, text, text, None)
}

/// [`heading_keyed`] and its rows.
pub fn section_keyed<'a>(ui: &'a mut egui::Ui, state_key: &str, text: &str, count: Option<usize>) -> Option<Section<'a>> {
    let open = heading_keyed(ui, state_key, text, count);
    rows_of(ui, open, state_key)
}

/// The rows of a section that is `open` or not; `salt` tells two parts of one section apart.
pub fn rows_of<'a>(ui: &'a mut egui::Ui, open: bool, salt: &str) -> Option<Section<'a>> {
    if open {
        return Some(Section::Open(ui));
    }
    pins::any().then(|| {
        let room = ui.available_rect_before_wrap();
        let mut unseen = ui.new_child(egui::UiBuilder::new().max_rect(room).id_salt(("ddc.section.shut", salt)));
        unseen.set_invisible();
        unseen.set_clip_rect(egui::Rect::NOTHING);
        Section::Shut(Box::new(unseen))
    })
}

/// [`heading`] with its own state key and an optional row count shown after the caption.
pub fn heading_keyed(ui: &mut egui::Ui, state_key: &str, text: &str, count: Option<usize>) -> bool {
    pins::section(state_key, text);
    let text = &match count {
        Some(n) => format!("{text}  {n}"),
        None => text.to_string(),
    };
    ui.add_space(ddc_ui::theme::space::SM);
    let id = section_id(state_key);
    // a search looks into closed sections too and leaves their state alone
    let mut open = find::active() || ui.data_mut(|d| *d.get_persisted_mut_or(id, true));
    let f = ddc_ui::typo::font(ddc_ui::theme::Role::Section);
    // joined letters must touch, so right-to-left text gets no extra spacing
    let spacing = if ddc_ui::rtl::contains_rtl(text) { 0.0 } else { 0.4 };
    let caps = text.to_uppercase();
    let laid = |ui: &egui::Ui, shown: &str, wrap: f32| {
        let format = egui::TextFormat { font_id: f.clone(), color: Color32::PLACEHOLDER, extra_letter_spacing: spacing, ..Default::default() };
        let mut job = egui::text::LayoutJob::single_section(shown.to_owned(), format);
        job.wrap.max_width = wrap;
        ui.fonts(|fo| fo.layout_job(job))
    };
    let mut g = laid(ui, &ddc_ui::rtl::display(&caps), f32::INFINITY);
    let room = (ui.available_width() - 14.0).max(1.0);
    let mut high = 20.0;
    // a title wider than the panel takes a second line: cut, it would lose its count too
    if g.size().x > room {
        g = if ddc_ui::rtl::contains_rtl(text) {
            let lines = ddc_ui::rtl::display_wrapped(&caps, ddc_ui::i18n::rtl(), room, |t| laid(ui, t, f32::INFINITY).size().x);
            laid(ui, &lines, f32::INFINITY)
        } else {
            laid(ui, &caps, room)
        };
        high = (g.size().y + 6.0).max(high);
    }
    let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), high), egui::Sense::click());
    let resp = ddc_ui::widgets::once_a_press(resp);
    let col = if resp.hovered() {
        ui.visuals().widgets.hovered.fg_stroke.color
    } else {
        weak(ui)
    };
    let t = ui
        .ctx()
        .animate_bool_with_time(id, open, ui.style().animation_time);
    let c = egui::pos2(r.left() + 5.0, r.center().y);
    // chevron rotates from ▸ (closed) to ▾ (open)
    let a = (1.0 - t) * -std::f32::consts::FRAC_PI_2;
    let rot = |x: f32, y: f32| c + egui::vec2(x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos());
    ui.painter().add(egui::Shape::line(
        vec![rot(-3.5, -1.75), rot(0.0, 1.75), rot(3.5, -1.75)],
        Stroke::new(1.25, col),
    ));
    // the letters' middle on the row's middle, level with the chevron: centring the line box
    // of the small section font sets the caps 1.5 px off
    ui.painter().galley(
        egui::pos2(r.left() + 14.0, if high > 20.0 { r.center().y - g.size().y / 2.0 } else { r.center().y - x_mid(&g) }),
        g,
        col,
    );
    if resp.clicked() && !find::active() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    ui.add_space(2.0);
    open
}

/// Secondary text colour of the current style.
pub fn weak(ui: &egui::Ui) -> Color32 {
    ui.visuals().widgets.inactive.fg_stroke.color
}

/// Which item gap `no_gap` removes: between rows (`Rows`) or between cells of a row (`Cells`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    Rows,
    Cells,
}

fn zero_gap(sp: &mut egui::style::Spacing, gap: Gap) {
    let g = &mut sp.item_spacing;
    match gap {
        Gap::Rows => g.y = 0.0,
        Gap::Cells => g.x = 0.0,
    }
}

/// Removes one item gap of `ui` (and its children) for virtual lists and fixed cells that
/// place their own padding.
pub fn no_gap(ui: &mut egui::Ui, gap: Gap) {
    zero_gap(ui.spacing_mut(), gap);
}

/// Fixed column widths shared by every property grid of the panel, so units line up
/// across sections. The key column takes what the value and unit columns leave.
const VAL_W: f32 = ddc_ui::theme::layout::PROP_VALUE;
const UNIT_W: f32 = ddc_ui::theme::layout::PROP_UNIT;
const GAP: f32 = ddc_ui::theme::layout::PROP_GAP;

/// Height of a Properties row: the kit form row, so every cell of a row (label, field, unit)
/// shares one centre line.
pub fn row_h(ui: &egui::Ui) -> f32 {
    ddc_ui::widgets::form::row_h(&ddc_ui::theme::of(ui.ctx()))
}

fn key_w(ui: &egui::Ui) -> f32 {
    if let Some(w) = pins::key_w(ui) {
        return w;
    }
    ui.data(|d| d.get_temp::<f32>(egui::Id::new("ddc.props.key_w")))
        .unwrap_or(128.0)
}

/// A grid cell exactly one row high: its content is centred on the row's centre line whatever
/// height the content asks for.
fn cell<R>(
    ui: &mut egui::Ui,
    w: f32,
    layout: egui::Layout,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let h = row_h(ui);
    cell_h(ui, w, h, layout, add)
}

fn cell_h<R>(
    ui: &mut egui::Ui,
    w: f32,
    h: f32,
    layout: egui::Layout,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.allocate_ui_with_layout(egui::vec2(w, h), layout, |ui| {
        ui.set_min_width(w);
        ui.set_max_width(w);
        ui.set_min_height(h);
        ui.set_max_height(h);
        add(ui)
    })
    .inner
}

/// Key column width for a grid that gets `avail` points: the value and unit columns keep
/// their fixed widths, the label takes the rest.
fn key_col_w(avail: f32) -> f32 {
    use ddc_ui::theme::layout::{PROP_KEY_MAX, PROP_KEY_MIN};
    let room = avail - VAL_W - UNIT_W - 2.0 * GAP;
    // the narrow panel of a small screen: the key gives way, or the values leave the window;
    // no width at all (nothing laid out yet) keeps the least key
    let floor = if avail > 0.0 { PROP_KEY_MIN - 40.0 } else { PROP_KEY_MIN };
    room.clamp(floor, PROP_KEY_MAX)
}

/// Label on one line in the key column; text wider than `w` ends with an ellipsis
/// (`Galley::elided`).
fn key_galley(ui: &egui::Ui, k: &str, w: f32, c: Color32) -> std::sync::Arc<egui::Galley> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let shown = ddc_ui::rtl::display(k).into_owned();
    let mut job = egui::text::LayoutJob::single_section(shown, egui::TextFormat::simple(font, c));
    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
    ui.fonts(|f| f.layout_job(job))
}

/// Single-line width of `k` in the key font; the widest key of the language decides whether
/// the shared key column has to elide.
#[cfg(test)]
fn key_natural_w(ui: &egui::Ui, k: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.fonts(|f| f.layout_no_wrap(k.to_owned(), font, Color32::PLACEHOLDER).size().x)
}

/// Test hook: (key text, rect, laid-out rows, elided) of every key cell drawn since the log
/// was cleared.
#[cfg(test)]
pub(crate) type KeyRow = (String, egui::Rect, usize, bool);

#[cfg(test)]
pub(crate) fn key_log_id() -> egui::Id {
    egui::Id::new("ddc.kv.keys")
}

thread_local! {
    static WRAP_KEYS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Rows drawn in `add` wrap a label too long for the key column onto lines of a row of its own,
/// with the field on the row below, instead of cutting it.
pub fn wrapping_keys<R>(add: impl FnOnce() -> R) -> R {
    let was = WRAP_KEYS.with(|w| w.replace(true));
    let out = add();
    WRAP_KEYS.with(|w| w.set(was));
    out
}

/// A column of a row, its lines starting on the side that row starts from.
pub fn stack<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let side = if ui.layout().prefer_right_to_left() { egui::Align::Max } else { egui::Align::Min };
    ui.with_layout(egui::Layout::top_down(side), add).inner
}

/// The order a grid draws its columns in. egui lays them out left to right whatever the
/// language, so read right to left the first column is drawn last.
pub fn grid_order<const N: usize>(ui: &egui::Ui) -> [usize; N] {
    let turned = ui.layout().prefer_right_to_left();
    std::array::from_fn(|i| if turned { N - 1 - i } else { i })
}

/// A column inside a window: `ui.vertical` that keeps the side its lines start from.
pub fn column<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    ddc_ui::widgets::column(ui, add)
}

/// `Grid::show` for every window: egui hands a grid the direction of its lines, and laid out
/// right to left its first row lands off the screen. Read right to left the grid keeps its
/// columns, runs left to right and stands against the right edge, by the width it had last frame.
pub trait GridExt {
    /// A table: its columns keep their order.
    fn show_sided<R>(
        self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R>;

    /// A name and value form, its rows drawn by [`form_row`]: read right to left the name
    /// stands on the right, as in the property rows beside it.
    fn show_form<R>(
        self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R>;
}

/// A turned form while its rows are drawn: the widest name of the last frame and of this one,
/// and the room left for the value.
#[derive(Clone, Copy)]
struct Form {
    names: f32,
    widest: f32,
    room: f32,
}

thread_local! {
    static FORM: std::cell::Cell<Option<Form>> = const { std::cell::Cell::new(None) };
}

/// One row of a [`GridExt::show_form`] grid; `cell(ui, true)` draws the name, `cell(ui, false)`
/// the value.
pub fn form_row(ui: &mut egui::Ui, mut cell: impl FnMut(&mut egui::Ui, bool)) {
    let Some(form) = FORM.get() else {
        cell(ui, true);
        cell(ui, false);
        ui.end_row();
        return;
    };
    let h = ui.spacing().interact_size.y;
    let rtl = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(form.room, h), rtl, |ui| {
        ui.set_min_width(form.room);
        ui.set_max_width(form.room);
        cell(ui, false);
    });
    let name = ui.allocate_ui_with_layout(egui::vec2(form.names, h), rtl, |ui| cell(ui, true));
    let widest = form.widest.max(name.response.rect.width());
    FORM.set(Some(Form { widest, ..form }));
    ui.end_row();
}

impl GridExt for egui::Grid {
    fn show_sided<R>(
        self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        if !ui.layout().prefer_right_to_left() {
            return self.show(ui, add);
        }
        // the caller's salt, not the place in the window: a row appearing above moves nothing
        let key = ui.id().with((salt, "ddc.grid.width"));
        let was = ui.data(|d| d.get_temp::<f32>(key));
        // the first frame has no width yet: the grid takes the whole line to measure itself
        let mut room = ui.available_rect_before_wrap();
        let line = ui.available_width();
        let moved = was.map_or(0.0, |w| (line - w).max(0.0));
        room.min.x += moved;
        // moved, not narrowed: confined to last frame's width a cell that grew is squeezed for good
        room.max.x = room.min.x + line;
        let lay = egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::left_to_right(egui::Align::Min));
        ui.scope_builder(lay, |ui| {
            let out = self.show(ui, add);
            let now = out.response.rect.width();
            if was.is_none_or(|w| (now - w).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(key, now));
                ui.ctx().request_repaint();
            }
            // drawn in the wrong place: this pass is not shown
            if ((line - now).max(0.0) - moved).abs() > 0.5 {
                ui.ctx().request_discard("a table read from the right found its width");
            }
            out
        })
        .inner
    }

    fn show_form<R>(
        self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        if !ui.layout().prefer_right_to_left() {
            return self.show(ui, add);
        }
        let key = ui.id().with((salt, "ddc.form.names"));
        let names = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(WIDGET_W / 2.0);
        // more than any form's column spacing, so the grid never asks its window to grow
        let room = (ui.available_width() - names - ddc_ui::theme::space::XL).max(WIDGET_W);
        let outer = FORM.replace(Some(Form { names, widest: 0.0, room }));
        let ltr = egui::Layout::left_to_right(egui::Align::Min);
        let out = ui.with_layout(ltr, |ui| self.show(ui, add)).inner;
        let widest = FORM.replace(outer).map_or(names, |f| f.widest);
        if (widest - names).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(key, widest));
            ui.ctx().request_repaint();
            ui.ctx().request_discard("a form read from the right found its names");
        }
        out
    }
}

/// Nothing stands in the current line of a row yet, whichever side it runs from.
pub fn at_row_start(ui: &egui::Ui) -> bool {
    let (at, room) = (ui.cursor(), ui.max_rect());
    match ui.layout().prefer_right_to_left() {
        true => at.right() >= room.right() - 0.5,
        false => at.left() <= room.left() + 0.5,
    }
}

/// Side of a window its lines start from.
pub fn text_side(ui: &egui::Ui) -> egui::Align {
    if ui.layout().prefer_right_to_left() { egui::Align::Max } else { egui::Align::Min }
}

/// The column left over in a row laid out by [`from_far_end`]: its lines start from the near side.
pub fn column_left_over<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let side = if ui.layout().prefer_right_to_left() { egui::Align::Min } else { egui::Align::Max };
    ui.with_layout(egui::Layout::top_down(side), add)
}

/// `ui.columns` in reading order: read right to left the first column stands on the right and
/// its lines start there (egui's own columns always run from the left).
pub fn columns<R>(ui: &mut egui::Ui, n: usize, add: impl FnOnce(&mut [egui::Ui]) -> R) -> R {
    if !ui.layout().prefer_right_to_left() {
        return ui.columns(n, add);
    }
    let gap = ui.spacing().item_spacing.x;
    let room = ui.available_rect_before_wrap();
    let w = (room.width() - gap * (n as f32 - 1.0)) / n as f32;
    let layout = egui::Layout::top_down_justified(egui::Align::Max);
    let mut cols: Vec<egui::Ui> = (0..n)
        .map(|i| {
            let right = room.right() - i as f32 * (w + gap);
            let rect = egui::Rect::from_x_y_ranges((right - w)..=right, room.y_range());
            let mut col = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
            col.set_width(w);
            col
        })
        .collect();
    let out = add(&mut cols);
    let h = cols.iter().map(|c| c.min_size().y).fold(0.0, f32::max);
    ui.advance_cursor_after_rect(egui::Rect::from_min_size(room.min, egui::vec2(room.width(), h)));
    out
}

/// Layout of a row filled from the side its lines start from.
pub fn from_near_end(ui: &egui::Ui) -> egui::Layout {
    match ui.layout().prefer_right_to_left() {
        true => egui::Layout::right_to_left(egui::Align::Center),
        false => egui::Layout::left_to_right(egui::Align::Center),
    }
}

/// Layout of a row filled from its far end: the button first, the field takes the rest. Asked
/// again inside such a row it turns back to the near side.
pub fn from_far_end(ui: &egui::Ui) -> egui::Layout {
    match ui.layout().prefer_right_to_left() {
        true => egui::Layout::left_to_right(egui::Align::Center),
        false => egui::Layout::right_to_left(egui::Align::Center),
    }
}

/// True where the lines of `ui` start on the right: property rows are mirrored there.
fn mirrored(ui: &egui::Ui) -> bool {
    let l = ui.layout();
    l.main_dir() == egui::Direction::TopDown && l.horizontal_align() == egui::Align::Max
}

/// The row a property is drawn in where rows are mirrored: name at the right, then value, unit.
/// In a narrow panel the name `k` gets a line of its own above it, which [`key`] takes.
/// A pinned row gets its place in the block of the pins the same way, see [`pins::take`].
fn mirrored_row(ui: &mut egui::Ui, k: &str) -> Option<egui::Ui> {
    if let Some((row, line)) = pins::take(ui, k) {
        NAME_LINE.set(line);
        return Some(row);
    }
    if !mirrored(ui) {
        return None;
    }
    let h = row_h(ui);
    let above = if names_above(ui) && !k.is_empty() { h } else { 0.0 };
    let size = egui::vec2(ui.available_width(), above + h);
    let (all, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let (line, rect) = all.split_top_bottom_at_y(all.top() + above);
    NAME_LINE.set((above > 0.0).then_some(line));
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    let tag = egui::UiStackInfo::default().with_tag_value(MIRRORED_ROW, ());
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout).ui_stack_info(tag));
    row.spacing_mut().item_spacing = egui::vec2(GAP, 0.0);
    Some(row)
}

thread_local! {
    /// The line above the mirrored or pinned row being drawn, until its name takes it.
    static NAME_LINE: std::cell::Cell<Option<egui::Rect>> = const { std::cell::Cell::new(None) };
}

const MIRRORED_ROW: &str = "ddc.kv.mirrored";

/// True inside a [`mirrored_row`]; a right-to-left layout of another kind does not count.
fn in_mirrored_row(ui: &egui::Ui) -> bool {
    ui.layout().main_dir() == egui::Direction::RightToLeft
        && ui.stack().iter().any(|s| s.tags().contains(MIRRORED_ROW))
}

/// The key column is narrower than its least width: names stand above their values.
fn names_above(ui: &egui::Ui) -> bool {
    key_w(ui) < ddc_ui::theme::layout::PROP_KEY_MIN
}

/// Label cell: one line, never wraps; an elided label shows the full text as tooltip.
pub(crate) fn key(ui: &mut egui::Ui, k: &str) -> egui::Response {
    key_spill(ui, k, 0.0)
}

/// [`key`] whose text may run `spill` points into the value cell that its value leaves empty;
/// the cell keeps the shared column width.
fn key_spill(ui: &mut egui::Ui, k: &str, spill: f32) -> egui::Response {
    let c = weak(ui);
    let w = key_w(ui);
    if let Some(line) = NAME_LINE.take().filter(|_| in_mirrored_row(ui) || pins::in_row(ui)) {
        return key_on_line(ui, k, line, c);
    }
    let mut g = key_galley(ui, k, w + spill.max(0.0), c);
    // the narrow panel gives the key less than its least width: there every label takes the
    // whole row, above its value
    let rtl = in_mirrored_row(ui);
    let narrow = !rtl && names_above(ui);
    let mut full = narrow && !k.is_empty();
    if g.elided && !rtl && WRAP_KEYS.with(|x| x.get()) {
        // lines break at spaces only: a column narrower than one of the words gives way too
        full = narrow || k.split_whitespace().any(|word| key_galley(ui, word, w, c).elided);
        let wrap = if full { w + GAP + WIDGET_W } else { w };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let shown = ddc_ui::rtl::display(k).into_owned();
        let mut job = egui::text::LayoutJob::single_section(shown, egui::TextFormat::simple(font, c));
        job.wrap = egui::text::TextWrapping::wrap_at_width(wrap);
        g = ui.fonts(|f| f.layout_job(job));
    } else if full {
        g = key_galley(ui, k, w + GAP + WIDGET_W, c);
    }
    // a label that needs more than one line takes a row of its own; its field goes on the
    // row below, so the field's line never sits beside the middle of a text block
    let own_row = full || g.rows.len() > 1;
    let h = row_h(ui).max(g.size().y);
    let resp = cell_h(
        ui,
        w,
        h,
        match rtl {
            true => egui::Layout::right_to_left(egui::Align::Center),
            false => egui::Layout::left_to_right(egui::Align::Center),
        },
        |ui| {
            let elided = g.elided;
            #[cfg(test)]
            let rows = g.rows.len();
            let size = egui::vec2(g.size().x.min(w), g.size().y);
            let (mut r, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
            match rtl {
                true => r.min.x = r.max.x - g.size().x,
                false => r.max.x = r.min.x + g.size().x,
            }
            #[cfg(test)]
            ui.ctx().data_mut(|d| {
                d.get_temp_mut_or_default::<Vec<KeyRow>>(key_log_id()).push((k.to_owned(), r, rows, elided))
            });
            find::mark(ui, k, r);
            ui.painter().galley(r.min, g, c);
            if elided {
                resp.on_hover_text(k)
            } else {
                resp
            }
        },
    );
    pins::mark(ui, &resp, if own_row { row_h(ui) } else { 0.0 });
    if own_row {
        ui.end_row();
        cell(ui, w, egui::Layout::left_to_right(egui::Align::Center), |_| {});
    }
    resp
}

/// The name of a mirrored or pinned row on `line` above it; its own cell in the row stays empty.
fn key_on_line(ui: &mut egui::Ui, k: &str, line: egui::Rect, c: Color32) -> egui::Response {
    let g = key_galley(ui, k, line.width(), c);
    let r = match in_mirrored_row(ui) {
        true => egui::Align2::RIGHT_CENTER.anchor_size(line.right_center(), g.size()),
        false => egui::Align2::LEFT_CENTER.anchor_size(line.left_center(), g.size()),
    };
    let resp = ui.interact(r, ui.unique_id().with("kv.name"), egui::Sense::click_and_drag());
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<KeyRow>>(key_log_id()).push((k.to_owned(), r, 1, g.elided))
    });
    find::mark(ui, k, r);
    let elided = g.elided;
    ui.painter().galley(r.min, g, c);
    pins::mark(ui, &resp, row_h(ui));
    cell(ui, key_w(ui), egui::Layout::right_to_left(egui::Align::Center), |_| {});
    if elided {
        resp.on_hover_text(k)
    } else {
        resp
    }
}

/// Top-left corner of the canvas option bar in `row` (0 = first slot, 1 = the row below it):
/// every canvas bar takes its row here so two bars never overlap.
pub fn canvas_bar_pos(rect: egui::Rect, row: u8) -> egui::Pos2 {
    use ddc_ui::theme::space;
    rect.left_top() + egui::vec2(space::MD, space::MD + f32::from(row) * space::XXXL)
}

pub fn dim(ui: &mut egui::Ui, t: &Tokens, text: impl Into<String>) {
    let text: String = text.into();
    ddc_ui::widgets::text::state_label(ui, &text, egui::TextStyle::Body.resolve(ui.style()), t.text_dim);
}

/// Distance from a galley's top to the middle of its lower-case letters (baseline less 3/8 of
/// the ascent): where the eye reads the line, unlike the box egui centres.
pub(crate) fn x_mid(g: &egui::Galley) -> f32 {
    let Some(row) = g.rows.first() else { return g.size().y / 2.0 };
    match row.row.glyphs.iter().find(|x| !x.chr.is_whitespace()) {
        Some(gl) => row.pos.y + gl.pos.y - 0.375 * gl.font_ascent,
        None => row.pos.y + row.row.size.y / 2.0,
    }
}

/// A caption whose font differs from the row's controls (`line` is their text font), placed in
/// a centred row so both read on one line: boxes of a larger or bolder font centre lower.
pub fn caption_on_line(ui: &mut egui::Ui, text: egui::RichText, line: &egui::FontId) -> egui::Response {
    let plain = text.text().to_owned();
    let wrap = Some(egui::TextWrapMode::Extend);
    let g = egui::WidgetText::from(text).into_galley(ui, wrap, f32::INFINITY, egui::TextStyle::Body);
    let probe = ui.painter().layout_no_wrap("x".into(), line.clone(), egui::Color32::PLACEHOLDER);
    let dy = (x_mid(&probe) - probe.size().y / 2.0) - (x_mid(&g) - g.size().y / 2.0);
    let (rect, resp) = ui.allocate_exact_size(g.size(), egui::Sense::hover());
    let col = ui.visuals().text_color();
    ui.painter().galley(rect.min + egui::vec2(0.0, dy.round()), g, col);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &plain));
    resp
}

/// A person's own name (a filter, a view) drawn by `resp` in room it may not fit: an ellipsis
/// is allowed there because the tooltip `tip` carries it whole. Interface captions never take
/// this path; the layout contract reads the mark and still flags every other cut caption.
pub fn user_text_tip(
    resp: egui::Response,
    text: &str,
    tip: impl Into<egui::WidgetText>,
) -> egui::Response {
    mark_user_text(&resp.ctx, text);
    resp.on_hover_text(tip)
}

/// The mark alone, for a widget that already shows the whole text on hover when it cuts it.
pub fn mark_user_text(ctx: &egui::Context, text: &str) {
    #[cfg(test)]
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<String>>(user_text_id()).push(text.to_owned())
    });
    #[cfg(not(test))]
    let _ = (ctx, text);
}

/// Where the user texts of the pass are kept for the layout contract.
#[cfg(test)]
pub(crate) fn user_text_id() -> egui::Id {
    egui::Id::new("ddc.kit.user_text")
}

/// The viewport of a kit scroll area this pass: the layout contract lets rows end on its edge
/// (and hide past it) only inside such a viewport, never inside any other nested clip.
pub fn mark_scroll_viewport(ctx: &egui::Context, viewport: egui::Rect) {
    #[cfg(test)]
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<egui::Rect>>(scroll_viewport_id()).push(viewport)
    });
    #[cfg(not(test))]
    let _ = (ctx, viewport);
}

/// Where the scroll viewports of the pass are kept for the layout contract.
#[cfg(test)]
pub(crate) fn scroll_viewport_id() -> egui::Id {
    egui::Id::new("ddc.kit.scroll_viewport")
}

/// A link that stays one for screen readers: egui turns a visible link with selectable text into
/// a plain label in the accessibility tree.
pub fn link(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    let was = std::mem::replace(&mut ui.style_mut().interaction.selectable_labels, false);
    let r = ui.link(text);
    ui.style_mut().interaction.selectable_labels = was;
    r
}

/// `link` whose painted text is already shaped: screen readers get `plain`, the words as written.
pub fn link_named(ui: &mut egui::Ui, shown: &str, plain: &str) -> egui::Response {
    let r = link(ui, shown);
    let on = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, on, plain));
    r
}

/// `link` that opens `url` on click (and in the background on a middle click), as egui's own does.
pub fn hyperlink_to(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>, url: impl ToString) -> egui::Response {
    let was = std::mem::replace(&mut ui.style_mut().interaction.selectable_labels, false);
    // a page holds the person's model: following a link in the same tab would drop it
    let link = egui::Hyperlink::from_label_and_url(text, url).open_in_new_tab(crate::web_files::in_browser());
    let r = ui.add(link);
    ui.style_mut().interaction.selectable_labels = was;
    r
}

/// Opens `url` in the person's browser; where that fails its address goes to the clipboard.
pub fn visit(ctx: &egui::Context, url: &str) {
    // a page starts no program: it asks for a new tab
    if crate::web_files::in_browser() {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    } else if crate::update::open_url(url).is_err() {
        ctx.copy_text(url.to_string());
    }
}

/// `hyperlink_to` that opens `url` in a new tab, for a page that must keep what it holds (the browser editor).
pub fn hyperlink_new_tab(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>, url: impl ToString) -> egui::Response {
    let was = std::mem::replace(&mut ui.style_mut().interaction.selectable_labels, false);
    let r = ui.add(egui::Hyperlink::from_label_and_url(text, url).open_in_new_tab(true));
    ui.style_mut().interaction.selectable_labels = was;
    r
}

/// Shows a scroll area and records it for the layout contract (`mark_scroll`).
pub trait KitScroll {
    fn kit_show<R>(
        self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R>;
}

impl KitScroll for egui::ScrollArea {
    fn kit_show<R>(
        self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::scroll_area::ScrollAreaOutput<R> {
        let out = self.show(ui, add);
        mark_scroll(ui, &out);
        out
    }
}

/// How far outside the view a row of [`lazy_row`] is still laid out: Tab and scrolling find
/// the neighbours of what is seen.
const ROWS_NEAR: f32 = 120.0;

/// One row of a long list: out of view it only keeps the room it took when last drawn, so a
/// list of thousands costs per frame what is seen.
pub fn lazy_row(ui: &mut egui::Ui, id: egui::Id, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    if let Some((_, height)) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).filter(|s| s.0 == width) {
        let room = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, height));
        if !ui.is_rect_visible(room.expand2(egui::vec2(0.0, ROWS_NEAR))) {
            ui.allocate_space(room.size());
            return;
        }
    }
    let height = ui.scope(add).response.rect.height();
    ui.data_mut(|d| d.insert_temp(id, (width, height)));
}

/// `mark_scroll_viewport` for a shown area, plus its vertical bar while it can scroll: the
/// layout contract checks that nothing is drawn under the bar.
pub fn mark_scroll<R>(ui: &egui::Ui, out: &egui::scroll_area::ScrollAreaOutput<R>) {
    mark_scroll_viewport(ui.ctx(), out.inner_rect);
    #[cfg(test)]
    if let Some(bar) = vbar_rect(&ui.spacing().scroll, out.inner_rect, out.content_size) {
        ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Rect>>(scroll_bar_id()).push(bar));
    }
}

/// The rect the vertical bar of a viewport takes at full (hovered) width, as egui places it;
/// `None` while the content fits.
#[cfg(test)]
pub(crate) fn vbar_rect(
    sc: &egui::style::ScrollStyle,
    viewport: egui::Rect,
    content: egui::Vec2,
) -> Option<egui::Rect> {
    if content.y <= viewport.height() + 0.5 {
        return None;
    }
    let right = viewport.right() + sc.allocated_width() - sc.bar_outer_margin;
    let left = if sc.floating { right - sc.bar_width } else { viewport.right() + sc.bar_inner_margin };
    Some(egui::Rect::from_x_y_ranges(left..=right, viewport.y_range()))
}

/// Where the vertical bars of the pass are kept for the layout contract.
#[cfg(test)]
pub(crate) fn scroll_bar_id() -> egui::Id {
    egui::Id::new("ddc.kit.scroll_bar")
}

/// The viewport of a sideways scrolling area this pass (a wide table): the layout contract lets
/// text run past its left and right edges, since scrolling brings it into view.
pub fn mark_hscroll_viewport(ctx: &egui::Context, viewport: egui::Rect) {
    #[cfg(test)]
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<egui::Rect>>(hscroll_viewport_id()).push(viewport)
    });
    #[cfg(not(test))]
    let _ = (ctx, viewport);
}

/// One row of controls in `ui` (a bar over a view), on the row's centre line: what does not
/// fit scrolls sideways, as on the tool option bar, instead of running past the view.
pub fn bar_row<R>(ui: &mut egui::Ui, salt: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope(|ui| {
        // a thin bar along the bar's own bottom padding: a gutter would push the row off centre
        let sc = &mut ui.spacing_mut().scroll;
        sc.bar_width = sc.floating_width;
        sc.bar_outer_margin = 0.0;
        sc.floating_allocated_width = 0.0;
        let out = egui::ScrollArea::horizontal()
            .id_salt(salt)
            // the full bar height, so the row stays on the bar's centre line
            .auto_shrink([true, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), add).inner
            });
        mark_hscroll_viewport(ui.ctx(), out.inner_rect);
        out.inner
    })
    .inner
}

/// Where the sideways scroll viewports of the pass are kept for the layout contract.
#[cfg(test)]
pub(crate) fn hscroll_viewport_id() -> egui::Id {
    egui::Id::new("ddc.kit.hscroll_viewport")
}

/// Empty panel state from `empty.<what>.{title,hint,action}` via the shared widget; true when
/// the action button was clicked.
pub fn empty_state(ui: &mut egui::Ui, what: &str) -> bool {
    empty_state_action(ui, what, &format!("empty.{what}.action"))
}

/// Same as `empty_state` with the action label taken from `action_key` (state-dependent action).
pub fn empty_state_action(ui: &mut egui::Ui, what: &str, action_key: &str) -> bool {
    let th = ddc_ui::theme::of(ui.ctx());
    let action = crate::tr(action_key, &[]);
    ddc_ui::widgets::empty_state(
        ui,
        &th,
        None,
        &crate::tr(&format!("empty.{what}.title"), &[]),
        &crate::tr(&format!("empty.{what}.hint"), &[]),
        Some(&action),
    )
}

/// As `empty_state_action` where the action stands elsewhere: only what is missing and the hint.
pub fn empty_state_told(ui: &mut egui::Ui, what: &str) {
    let th = ddc_ui::theme::of(ui.ctx());
    let t = |part: &str| crate::tr(&format!("empty.{what}.{part}"), &[]);
    ddc_ui::widgets::empty_state(ui, &th, None, &t("title"), &t("hint"), None);
}

/// Designed empty state of `empty_kind::Kind` in an explicit language; `with_action` adds the
/// one-click way out `empty.<what>.action`. True when that action was clicked.
pub fn empty_state_lang(ui: &mut egui::Ui, ru: bool, what: &str, with_action: bool) -> bool {
    empty_state_args(ui, ru, what, with_action, &[])
}

/// As `empty_state_lang`, with `{name}` values for the title, hint and action.
pub fn empty_state_args(ui: &mut egui::Ui, ru: bool, what: &str, with_action: bool, args: &[(&str, &str)]) -> bool {
    let th = ddc_ui::theme::of(ui.ctx());
    let action = with_action.then(|| crate::tr_lang(ru, &format!("empty.{what}.action"), args));
    ddc_ui::widgets::empty_state(
        ui,
        &th,
        None,
        &crate::tr_lang(ru, &format!("empty.{what}.title"), args),
        &crate::tr_lang(ru, &format!("empty.{what}.hint"), args),
        action.as_deref(),
    )
}

/// Compact empty state (no action) for a panel with its form directly below.
pub fn empty_state_compact_lang(ui: &mut egui::Ui, ru: bool, what: &str) {
    let th = ddc_ui::theme::of(ui.ctx());
    ddc_ui::widgets::empty_state_compact(
        ui,
        &th,
        &crate::tr_lang(ru, &format!("empty.{what}.title"), &[]),
        &crate::tr_lang(ru, &format!("empty.{what}.hint"), &[]),
    );
}

const HINT_ID: &str = "ddc.props.hint";

/// Keyboard hint of the current selection: shown once as the panel footer, not body text.
pub fn hint(ui: &mut egui::Ui, text: impl Into<String>) {
    let s: String = text.into();
    ui.data_mut(|d| d.insert_temp(egui::Id::new(HINT_ID), s));
}

/// Below this panel height the keyboard hint footer is left out: rows need the room.
pub const HINT_MIN_PANEL_H: f32 = 480.0;

fn hint_pinned_id() -> egui::Id {
    egui::Id::new(HINT_ID).with("pinned")
}

fn hint_last_id() -> egui::Id {
    egui::Id::new(HINT_ID).with("last")
}

fn hint_line_h() -> f32 {
    (ddc_ui::typo::font(ddc_ui::theme::Role::Caption).size * 1.3).ceil()
}

/// Lines a long hint may take before it is cut short.
const HINT_ROWS: usize = 2;

/// Height of the pinned footer strip: hairline, gap and one caption line.
pub fn hint_strip_h() -> f32 {
    hint_line_h() + 2.0 * ddc_ui::theme::space::XS + 1.0
}

/// A panel whose body scrolls above a pinned keyboard-hint strip: the scroll area ends above
/// the strip, so the hint never lies over a row. The strip is one elided line, left out when
/// the panel is lower than `HINT_MIN_PANEL_H`. `body` calls `hint` as before.
pub fn with_hint_strip(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let full = ui.available_rect_before_wrap();
    let room = full.height() >= HINT_MIN_PANEL_H;
    // lines of the hint last frame, 0 without one
    let had = ui.data(|d| d.get_temp::<usize>(hint_last_id())).unwrap_or(0);
    let strip = if room && had > 0 { hint_strip_h() + (had - 1) as f32 * hint_line_h() } else { 0.0 };
    let foot = egui::pos2(full.right(), full.bottom() - strip);
    let body_rect = egui::Rect::from_min_max(full.min, foot);
    ui.data_mut(|d| {
        d.insert_temp(hint_pinned_id(), true);
        d.remove_temp::<String>(egui::Id::new(HINT_ID));
    });
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
    child.set_clip_rect(body_rect.intersect(ui.clip_rect()));
    body(&mut child);
    let text = ui.data_mut(|d| {
        d.remove_temp::<bool>(hint_pinned_id());
        d.remove_temp::<String>(egui::Id::new(HINT_ID))
    });
    let th = ddc_ui::theme::of(ui.ctx());
    let col = th.sem().text_secondary;
    let line = text.map(|s| {
        let font = ddc_ui::typo::font(ddc_ui::theme::Role::Caption);
        (ddc_ui::widgets::elide_rows(ui, &s, font, col, full.width(), HINT_ROWS), s)
    });
    let has = line.as_ref().filter(|_| room).map_or(0, |(g, _)| g.rows.len().max(1));
    if has != had {
        ui.data_mut(|d| d.insert_temp(hint_last_id(), has));
        ui.ctx().request_repaint();
    }
    if let (Some((g, s)), true) = (line, strip > 0.0) {
        let r = egui::Rect::from_min_max(egui::pos2(full.left(), full.bottom() - strip), full.max);
        let px = 1.0 / ui.pixels_per_point();
        let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
        ui.painter().hline(r.x_range(), r.top() + px / 2.0, Stroke::new(px, line));
        let inner = r.shrink2(egui::vec2(0.0, ddc_ui::theme::space::XS));
        let mut s_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        let (at, resp) = s_ui.allocate_exact_size(g.size(), egui::Sense::hover());
        let cut = g.elided;
        s_ui.painter().galley(at.min, g, col);
        if cut {
            resp.on_hover_text(s);
        }
    }
    ui.advance_cursor_after_rect(full);
}

/// Panel footer: hairline and one caption line pinned to the bottom (elided if long). Inside
/// `with_hint_strip` the strip draws it instead.
pub fn hint_footer(ui: &mut egui::Ui) {
    if ui.data(|d| d.get_temp::<bool>(hint_pinned_id())).unwrap_or(false) {
        return;
    }
    let Some(s) = ui.data_mut(|d| d.remove_temp::<String>(egui::Id::new(HINT_ID))) else {
        return;
    };
    let c = weak(ui);
    // inside a scroll area there is no bottom to anchor to: the hint just follows the rows
    if !ui.max_rect().bottom().is_finite() || ui.max_rect().bottom() > 1e6 {
        ui.add_space(4.0);
        ddc_ui::widgets::text::state_label(ui, &s, ddc_ui::typo::font(ddc_ui::theme::Role::Caption), c);
        return;
    }
    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        ddc_ui::widgets::text::state_label(ui, &s, ddc_ui::typo::font(ddc_ui::theme::Role::Caption), c);
        ui.add_space(4.0);
        let r = ui.available_rect_before_wrap();
        let y = (r.bottom() * ui.pixels_per_point()).round() / ui.pixels_per_point();
        ui.painter().hline(
            r.x_range(),
            y - 0.5 / ui.pixels_per_point(),
            Stroke::new(
                1.0 / ui.pixels_per_point(),
                ui.visuals().widgets.noninteractive.bg_stroke.color,
            ),
        );
    });
}

/// "Key — value — unit" table; rows are added via `kv`/`kv_num`/`kv_edit`.
pub fn props(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    props_at(ui, id, shared_key_w(ui), add);
}

/// Key column width of the panel at the current width; read once per panel and handed to
/// every group, so all value columns start at the same x.
pub fn shared_key_w(ui: &egui::Ui) -> f32 {
    let gutter = ui.data(|d| d.get_temp::<f32>(props_gutter_id())).unwrap_or(0.0);
    key_col_w(ui.available_width() - gutter)
}

fn props_gutter_id() -> egui::Id {
    egui::Id::new("ddc.props.gutter")
}

fn props_scrolled_id() -> egui::Id {
    egui::Id::new("ddc.props.scrolled")
}

/// Whether the Properties rows overflowed their area last frame.
pub fn props_scrolled(ui: &egui::Ui) -> bool {
    ui.data(|d| d.get_temp::<bool>(props_scrolled_id())).unwrap_or(false)
}

pub fn set_props_scrolled(ui: &egui::Ui, on: bool) {
    ui.data_mut(|d| d.insert_temp(props_scrolled_id(), on));
}

/// Called first inside the Properties scroll area, `full` being its width without a bar: while
/// the bar fades in, rows take the width they keep once it is in, so the grid never runs under it.
pub fn props_gutter(ui: &egui::Ui, full: f32, scrolled: bool) {
    let bar = if scrolled { ui.spacing().scroll.allocated_width() } else { 0.0 };
    let gutter = (ui.available_width() - (full - bar)).max(0.0);
    ui.data_mut(|d| d.insert_temp(props_gutter_id(), gutter));
}

pub fn props_gutter_end(ui: &egui::Ui) {
    ui.data_mut(|d| d.remove_temp::<f32>(props_gutter_id()));
}

/// [`props`] with the key column width given by the caller.
pub fn props_at(ui: &mut egui::Ui, id: &str, kw: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.data_mut(|d| d.insert_temp(egui::Id::new("ddc.props.key_w"), kw));
    if mirrored(ui) {
        ui.push_id((id, kw.to_bits()), |ui| {
            no_gap(ui, Gap::Rows);
            add(ui);
        });
        return;
    }
    // a grid places cells by the widths of its last frame: a new key width starts a new grid, or
    // the rows would overflow the panel for a frame when the scroll bar comes in, and widen it
    egui::Grid::new((id, kw.to_bits()))
        .num_columns(3)
        .striped(false)
        .min_col_width(0.0)
        .min_row_height(row_h(ui))
        // rows carry their own air (`form::row_h`): fields of adjacent rows keep 4 points apart
        .spacing([GAP, 0.0])
        .show_sided(ui, (id, kw.to_bits()), add);
}

/// Values use the same font as labels (its digits have equal width — verified by a test).
fn value_text(v: impl Into<String>) -> RichText {
    RichText::new(v.into()).text_style(egui::TextStyle::Body)
}

/// The one value/unit splitter ("12.5 m" into number and unit). Only the last space may split,
/// only before a known unit, and only after a plain number: "3 000 mm" keeps its digit groups,
/// "12 ft 6 in" and "19'-8 1/4\"" stay whole.
pub fn split_unit(s: &str) -> (&str, &str) {
    const GAP: [char; 3] = [' ', '\u{a0}', '\u{202f}'];
    let t = s.trim_end_matches(GAP);
    let Some((n, u)) = t.rsplit_once(GAP) else {
        return (s, "");
    };
    let n = n.trim_end_matches(GAP);
    let plain = n.chars().any(|c| c.is_ascii_digit())
        && n.chars().all(|c| c.is_ascii_digit() || GAP.contains(&c) || ".,+-\u{2212}".contains(c));
    if plain && is_unit_token(u) {
        (n, u)
    } else {
        (s, "")
    }
}

/// Unit words drawn apart from the number (en and ru, with powers).
pub(crate) fn is_unit_token(u: &str) -> bool {
    const UNITS: [&str; 33] = [
        "mm", "cm", "dm", "m", "km", "ft", "in", "yd", "ft-in", "%", "\u{b0}", "kg", "t",
        "\u{43c}\u{43c}", "\u{441}\u{43c}", "\u{434}\u{43c}", "\u{43c}", "\u{43a}\u{43c}",
        "\u{43a}\u{433}", "\u{442}", "kN", "kW", "W", "Pa", "kPa", "MPa", "L", "h", "pcs",
        "\u{b0}C", "\u{b0}F", "\u{43b}", "\u{448}\u{442}",
    ];
    let base = u.trim_end_matches(['\u{b2}', '\u{b3}', '2', '3']);
    UNITS.contains(&u) || UNITS.contains(&base)
}

fn unit_cell(ui: &mut egui::Ui, unit: &str) {
    let c = weak(ui);
    cell(
        ui,
        UNIT_W,
        match in_mirrored_row(ui) {
            true => egui::Layout::right_to_left(egui::Align::Center),
            false => egui::Layout::left_to_right(egui::Align::Center),
        },
        |ui| {
            ui.label(RichText::new(ddc_ui::rtl::display(unit)).color(c));
        },
    );
}

/// Text value: right-aligned across the value and unit columns (long names do not widen
/// the grid).
pub fn kv(ui: &mut egui::Ui, k: &str, v: impl Into<String>) {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv(&mut row, k, v);
    }
    let label = key(ui, k).rect;
    let h = row_h(ui);
    let (r, _) = ui.allocate_exact_size(egui::vec2(VAL_W, h), egui::Sense::hover());
    let font = egui::TextStyle::Body.resolve(ui.style());
    let col = ui.visuals().text_color();
    // the value grows into the label cell only as far as the label leaves it free
    let room = match () {
        // a label with a row of its own leaves the whole cell free
        _ if label.bottom() <= r.top() => key_w(ui),
        _ if in_mirrored_row(ui) => label.left() - r.right(),
        _ => r.left() - label.right(),
    };
    let max = WIDGET_W + (room - GAP).max(0.0);
    let v: String = v.into();
    let shown = ddc_ui::rtl::display(&v).into_owned();
    let mut job = egui::text::LayoutJob::single_section(shown, egui::TextFormat::simple(font, col));
    job.wrap = egui::text::TextWrapping::truncate_at_width(max);
    let g = ui.fonts(|f| f.layout_job(job));
    let x = match in_mirrored_row(ui) {
        true => r.left() - GAP - UNIT_W,
        false => r.right() + GAP + UNIT_W - g.size().x,
    };
    let at = egui::pos2(x, r.center().y - g.size().y / 2.0);
    if g.elided {
        let shown = egui::Rect::from_min_size(at, g.size());
        ui.interact(shown, ui.id().with(("kv.full", k)), egui::Sense::hover()).on_hover_text(&v);
    }
    ui.painter().galley(at, g, col);
    ui.label("");
    ui.end_row();
}

/// Value widget (combo box) spanning the value and unit columns; laid out in a detached child
/// so the grid keeps its shared column widths.
pub fn kv_widget<R>(ui: &mut egui::Ui, k: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    kv_widget_w(ui, k, WIDGET_W, |ui, _| add(ui))
}

/// As `kv_widget` for a value that wants `want` points: a wider one grows left into the free
/// part of its label cell (never over the label), so a long name is not cut; `add` gets the
/// width it may use.
pub fn kv_widget_w<R>(
    ui: &mut egui::Ui,
    k: &str,
    want: f32,
    add: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> R {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv_widget_w(&mut row, k, want, add);
    }
    let label = key(ui, k).rect;
    value_cell(ui, k, Some(label), want, add)
}

/// The value and unit cells of row `k`, its key cell already placed; no `label`: the whole key
/// cell is free for the value.
fn value_cell<R>(
    ui: &mut egui::Ui,
    k: &str,
    label: Option<egui::Rect>,
    want: f32,
    add: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> R {
    let h = row_h(ui);
    let (r, _) = ui.allocate_exact_size(egui::vec2(VAL_W, h), egui::Sense::hover());
    let rtl = in_mirrored_row(ui);
    // under its name the value has the whole row
    let under = label.is_some_and(|l| l.bottom() <= r.top() + 0.5) && (names_above(ui) || pins::in_row(ui));
    let want = if under { f32::INFINITY } else { want };
    let room = match label {
        Some(_) if under => key_w(ui),
        Some(l) if rtl => l.left() - r.max.x - GAP,
        Some(l) => r.min.x - l.right() - GAP,
        None => key_w(ui),
    };
    let w = want.clamp(WIDGET_W, WIDGET_W + room.max(0.0));
    let span = egui::Rect::from_min_size(
        egui::pos2(if rtl { r.max.x - WIDGET_W } else { r.min.x + WIDGET_W - w }, r.min.y),
        egui::vec2(w, h),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(span)
            .layout(from_far_end(ui)),
    );
    // a bare combo box fills the column too, like the kit dropdowns given WIDGET_W
    child.spacing_mut().combo_width = w;
    let out = ddc_ui::widgets::field::in_row_named(k, || add(&mut child, w));
    #[cfg(test)]
    probe(ui, k, child.min_rect());
    ui.label("");
    ui.end_row();
    out
}

/// A yes or no row: the box in the value column; `None` is a multi-selection that disagrees.
/// The new value when the box was clicked.
pub fn kv_check(ui: &mut egui::Ui, k: &str, v: Option<bool>) -> Option<bool> {
    let th = ddc_ui::theme::of(ui.ctx());
    let mut on = v.unwrap_or(false);
    kv_widget(ui, k, |ui| {
        ddc_ui::widgets::checkbox_bare(ui, &th, &mut on, v.is_none(), k).changed().then_some(on)
    })
}

/// A dropdown row: the value grows left into the free label cell until its widest label shows
/// whole (see `kv_widget_w`).
pub fn kv_dropdown(
    ui: &mut egui::Ui,
    k: &str,
    salt: impl std::hash::Hash,
    sel: &mut usize,
    items: &[&str],
) -> egui::Response {
    kv_dropdown_shown(ui, k, salt, sel, items, None)
}

/// As `kv_dropdown`; `closed` is the text the closed control shows for the selection (a list with
/// no current row says so there).
pub fn kv_dropdown_shown(
    ui: &mut egui::Ui,
    k: &str,
    salt: impl std::hash::Hash,
    sel: &mut usize,
    items: &[&str],
    closed: Option<&str>,
) -> egui::Response {
    let th = ddc_ui::theme::of(ui.ctx());
    let mut all = items.to_vec();
    all.extend(closed);
    let want = ddc_ui::widgets::field::dropdown_want(ui, &th, &all, WIDGET_W);
    kv_widget_w(ui, k, want, |ui, w| {
        ddc_ui::widgets::field::dropdown_shown(ui, &th, salt, sel, items, Some(w), None, None, closed)
    })
}

/// As `kv_dropdown_shown` for a value that must be read whole: where the label leaves it too
/// little room, the value takes the next row and grows across the empty label cell.
pub fn kv_dropdown_whole(
    ui: &mut egui::Ui,
    k: &str,
    salt: impl std::hash::Hash,
    sel: &mut usize,
    items: &[&str],
    closed: Option<&str>,
) -> egui::Response {
    let th = ddc_ui::theme::of(ui.ctx());
    let shown = closed.or_else(|| items.get(*sel).copied()).unwrap_or("");
    let want = ddc_ui::widgets::field::dropdown_want(ui, &th, &[shown], WIDGET_W);
    let label_w = key_galley(ui, k, key_w(ui), weak(ui)).size().x;
    if names_above(ui) || want <= WIDGET_W + (key_w(ui) - label_w).max(0.0) {
        return kv_dropdown_shown(ui, k, salt, sel, items, closed);
    }
    let mut row = mirrored_row(ui, k);
    if let Some(row) = row.as_mut().filter(|r| pins::in_row(r)) {
        return kv_dropdown_shown(row, k, salt, sel, items, closed);
    }
    let add = |ui: &mut egui::Ui, w| {
        ddc_ui::widgets::field::in_row_named(k, || ddc_ui::widgets::field::dropdown_shown(ui, &th, salt, sel, items, Some(w), None, None, closed))
    };
    if let Some(mut row) = row {
        key(&mut row, k);
        return kv_widget_w(ui, "", want, add);
    }
    let label = key(ui, k).rect;
    // a label that already took a row of its own has left an empty key cell below it
    if ui.cursor().top() < label.bottom() {
        ui.end_row();
        key(ui, "");
    }
    value_cell(ui, k, None, want, add)
}

/// Test hook: where the value widget of row `k` ended up.
#[cfg(test)]
fn probe(ui: &egui::Ui, k: &str, r: egui::Rect) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("ddc.kv.probe", k.to_string())), r));
}

#[cfg(test)]
pub(crate) fn probed(ctx: &egui::Context, k: &str) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new(("ddc.kv.probe", k.to_string()))))
}

/// Value column width for widgets placed with `kv_widget`.
pub const WIDGET_W: f32 = VAL_W + GAP + UNIT_W;

/// Numeric row: value right-aligned, unit in a separate column.
pub fn kv_num(ui: &mut egui::Ui, k: &str, v: impl Into<String>) {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv_num(&mut row, k, v);
    }
    let v = v.into();
    let (n, u) = split_unit(&v);
    // a short number leaves most of its right-aligned cell empty: a long label may use it
    let font = egui::TextStyle::Body.resolve(ui.style());
    let col = ui.visuals().text_color();
    let num_w = ui.fonts(|f| f.layout_no_wrap(n.to_owned(), font, col).size().x);
    key_spill(ui, k, VAL_W - num_w - GAP);
    // mirrored, the number sits at the unit's end: the end next to the label stays free for it
    let layout = match in_mirrored_row(ui) {
        true => egui::Layout::left_to_right(egui::Align::Center),
        false => egui::Layout::right_to_left(egui::Align::Center),
    };
    cell(
        ui,
        VAL_W,
        layout,
        |ui| {
            ui.label(value_text(n));
        },
    );
    unit_cell(ui, u);
    ui.end_row();
}

/// What a text field does when it loses focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEnd {
    Keep,
    Apply,
    Revert,
}

/// Focus-loss rule of property fields: Esc cancels, Enter always applies, Tab or a click
/// elsewhere applies only a changed text. Nothing happens while the field keeps focus.
pub fn field_end(lost_focus: bool, enter: bool, esc: bool, changed: bool) -> FieldEnd {
    if !lost_focus {
        FieldEnd::Keep
    } else if esc {
        FieldEnd::Revert
    } else if enter || changed {
        FieldEnd::Apply
    } else {
        FieldEnd::Keep
    }
}

/// Esc ended the edit this frame: what was typed is dropped.
pub fn given_up(ui: &egui::Ui) -> bool {
    ui.input(|i| i.key_pressed(egui::Key::Escape))
}

/// True for non-empty text that is not a length (the field shows the reason).
pub fn length_text_invalid(s: &str, u: Units) -> bool {
    !s.trim().is_empty() && parse_edit_length(s, u).is_none()
}

/// Remembers the text at focus gain, so Esc can restore it and blur can tell a change.
pub fn track_field(ui: &egui::Ui, r: &egui::Response, buf: &mut String) -> FieldEnd {
    let id = r.id.with("field_orig");
    if r.gained_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    }
    if !r.lost_focus() {
        return FieldEnd::Keep;
    }
    let orig: Option<String> = ui.data(|d| d.get_temp(id));
    let (enter, esc) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
        )
    });
    let changed = orig.as_ref().is_some_and(|o| o != buf);
    let end = field_end(true, enter, esc, changed);
    if end == FieldEnd::Revert {
        if let Some(o) = orig {
            *buf = o;
        }
    }
    end
}

/// Editable field: Enter, Tab and a click elsewhere apply (returns the text), Esc reverts.
pub fn kv_edit(
    ui: &mut egui::Ui,
    k: &str,
    buf: &mut String,
    unit: &str,
    tip: &str,
) -> Option<String> {
    kv_edit_row(ui, k, buf, unit, tip, "", false)
}

/// [`kv_edit`] with a placeholder (`<varies>`) and the reason `why` of a refused value on a line
/// of its own right under the field.
pub fn kv_edit_said(
    ui: &mut egui::Ui,
    k: &str,
    buf: &mut String,
    tip: &str,
    hint: &str,
    why: Option<&str>,
) -> Option<String> {
    let typed = kv_edit_row(ui, k, buf, "", tip, hint, why.is_some());
    match why {
        Some(why) => refusal_row(ui, why),
        // as many ids as the line takes: the fields below keep theirs, and the focus
        None => ui.skip_ahead_auto_ids(2),
    }
    typed
}

/// The text runs over all columns; the grid only gives it the height, so no column widens.
fn refusal_row(ui: &mut egui::Ui, why: &str) {
    let text = RichText::new(why).color(ddc_ui::theme::of(ui.ctx()).c("error"));
    if mirrored(ui) {
        ui.label(text);
        ui.skip_ahead_auto_ids(1);
        return;
    }
    let w = key_w(ui) + VAL_W + UNIT_W + 2.0 * GAP;
    let at = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(w, 1000.0));
    let mut line = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(egui::Layout::top_down(egui::Align::Min)));
    let h = line.label(text).rect.height();
    ui.allocate_exact_size(egui::vec2(key_w(ui), h + GAP), egui::Sense::hover());
    ui.end_row();
}

fn kv_edit_row(
    ui: &mut egui::Ui,
    k: &str,
    buf: &mut String,
    unit: &str,
    tip: &str,
    hint: &str,
    refused: bool,
) -> Option<String> {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv_edit_row(&mut row, k, buf, unit, tip, hint, refused);
    }
    let kr = key(ui, k);
    let th = ddc_ui::theme::of(ui.ctx());
    let r = cell(
        ui,
        VAL_W,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let r = ddc_ui::widgets::TextField::new(buf)
                .labelled_by(kr.id, k)
                .hint(hint)
                .error(refused)
                .right_aligned()
                .width(VAL_W)
                .show(ui, &th)
                .response
                .on_hover_text(tip);
            // the field frame, not the inset text node, is the row's value edge
            #[cfg(test)]
            probe(ui, k, ui.min_rect());
            r
        },
    );
    unit_cell(ui, unit);
    ui.end_row();
    (track_field(ui, &r, buf) == FieldEnd::Apply).then(|| buf.clone())
}

/// Text field row with a placeholder (`<varies>` of a multi-selection); the caller reads Enter
/// and focus from the response, so an unfocused field can show the stored value again.
pub fn kv_text(
    ui: &mut egui::Ui,
    k: &str,
    buf: &mut String,
    unit: &str,
    tip: &str,
    hint: &str,
    align: egui::Align,
) -> egui::Response {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv_text(&mut row, k, buf, unit, tip, hint, align);
    }
    let kr = key(ui, k);
    let th = ddc_ui::theme::of(ui.ctx());
    let r = cell(
        ui,
        VAL_W,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let mut f = ddc_ui::widgets::TextField::new(buf)
                .labelled_by(kr.id, k)
                .hint(hint)
                .width(VAL_W);
            if align == egui::Align::Max {
                f = f.right_aligned();
            }
            let r = f.show(ui, &th).response.on_hover_text(tip);
            #[cfg(test)]
            probe(ui, k, ui.min_rect());
            r
        },
    );
    unit_cell(ui, unit);
    ui.end_row();
    r
}

/// Number row of one value or of a whole selection. `cur` is the stored value, `None` when the
/// elements differ (an empty field with `hint`). Enter, Tab or a click away commit a changed text,
/// Esc restores; the stepper and a drag of the label move the value. Returns the new value only
/// when it differs; the text being typed is kept only while the field has the focus.
#[allow(clippy::too_many_arguments)]
pub fn kv_opt(ui: &mut egui::Ui, salt: egui::Id, k: &str, cur: Option<f64>, kind: NumKind, lo: f64, hi: f64, unit: &str, tip: &str, hint: &str) -> Option<f64> {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv_opt(&mut row, salt, k, cur, kind, lo, hi, unit, tip, hint);
    }
    let ru = crate::ui_is_ru();
    let cur = cur.filter(|v| !v.is_nan());
    let label = key(ui, k).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let drag_id = salt.with("scrub");
    let mut scrub = ui.data(|d| d.get_temp::<f64>(drag_id));
    if label.dragged() {
        if let Some(v) = scrub.or(cur) {
            let fast = if ui.input(|i| i.modifiers.shift) { 10.0 } else { 1.0 };
            let v = (v + f64::from(label.drag_delta().x) * fast * kind.step() * 0.1).clamp(lo, hi);
            ui.data_mut(|d| d.insert_temp(drag_id, v));
            scrub = Some(v);
        }
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let typed = cell(
        ui,
        VAL_W,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let r = opt_field(ui, &th, salt, scrub.or(cur), kind, lo, hi, ru, label.id, k, VAL_W, hint, tip);
            #[cfg(test)]
            probe(ui, k, ui.min_rect());
            r
        },
    );
    unit_cell(ui, unit);
    ui.end_row();
    if let (true, Some(v)) = (label.drag_stopped(), scrub) {
        ui.data_mut(|d| d.remove_temp::<f64>(drag_id));
        // the value the row showed at the end of the drag
        return match opt_step(&opt_text(Some(v), kind, ru), cur, kind, lo, hi, ru) {
            LenStep::Set(n) => Some(n),
            _ => None,
        };
    }
    typed
}

/// Length field in current units: same format and parsing as in properties and status.
pub fn length_drag(v: &mut f64, u: Units, lo: f64, hi: f64) -> egui::DragValue<'_> {
    egui::DragValue::new(v)
        .speed(0.01)
        .range(lo..=hi)
        .custom_formatter(move |x, _| edit_length(x, u))
        .custom_parser(move |s| {
            let read = len_commit(s, u, f64::NEG_INFINITY, f64::INFINITY, crate::units::ui_decimal_mark());
            drag_read(read.ok(), lo, hi, 0.0005, |x| crate::units::display_length(x, u))
        })
}

thread_local! {
    /// Why the drag number being typed into does not take its text.
    static DRAG_WHY: std::cell::RefCell<Option<ddc_ui::widgets::field::Why>> = const { std::cell::RefCell::new(None) };
}

/// A typed drag number in its range; egui alone would move it to the limit without a word.
fn drag_read(read: Option<f64>, lo: f64, hi: f64, slack: f64, show: impl Fn(f64) -> String) -> Option<f64> {
    use ddc_ui::widgets::field::{within, Why};
    let got = read
        .ok_or(Why::NotNumber)
        .and_then(|v| within(v, lo, hi, slack).ok_or_else(|| Why::Range { lo: show(lo), hi: show(hi) }));
    DRAG_WHY.with(|w| *w.borrow_mut() = got.as_ref().err().cloned());
    got.ok()
}

/// The reason a drag number was left with a text it does not take; none while one still types.
fn drag_refusal(ctx: &egui::Context) -> Option<ddc_ui::widgets::field::Refusal> {
    let why = DRAG_WHY.with(|w| w.borrow_mut().take())?;
    let typing = ctx.memory(|m| m.focused()).is_some_and(|f| ctx.data(|d| d.get_temp::<String>(f).is_some()));
    (!typing).then(|| ddc_ui::widgets::field::Refusal { label: String::new(), why, open: false })
}

/// A drag number that shows and reads the decimal mark of the interface language.
pub fn local_drag(d: egui::DragValue<'_>, lo: f64, hi: f64) -> egui::DragValue<'_> {
    let comma = crate::units::ui_decimal_mark() == DecimalMark::Comma;
    let text = move |s: String| if comma { s.replace('.', ",") } else { s };
    d.range(lo..=hi)
        .custom_formatter(move |v, decimals| text(egui::emath::format_with_decimals_in_range(v, decimals)))
        .custom_parser(move |s| {
            let read = crate::units::parse_field_number(s, crate::units::ui_decimal_mark());
            drag_read(read.ok(), lo, hi, 1e-9, |x| text(x.to_string()))
        })
}

/// Angle field in degrees, between `-max` and `max`.
pub fn angle_drag(v: &mut f64, max: f64) -> egui::DragValue<'_> {
    local_drag(egui::DragValue::new(v).suffix("°").max_decimals(1), -max, max)
}

/// What a Properties number row holds: a length in project units (metres in the model) or a
/// plain number (degrees, percent, counts, site coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NumKind {
    Len(Units),
    Plain { decimals: usize, step: f64 },
}

impl NumKind {
    pub const DEG: Self = Self::Plain { decimals: 2, step: 1.0 };
    pub const PCT: Self = Self::Plain { decimals: 2, step: 0.1 };
    pub const COUNT: Self = Self::Plain { decimals: 0, step: 1.0 };

    /// One press of the stepper: 10 mm for a length.
    fn step(self) -> f64 {
        match self {
            Self::Len(_) => 0.01,
            Self::Plain { step, .. } => step,
        }
    }
}

/// Field text of a length in the locale of `mark`, at the project display precision
/// (whole mm by default, the fraction denominator in imperial). Display only: see `len_step`.
pub fn len_text(m: f64, u: Units, mark: DecimalMark) -> String {
    len_text_prec(m, u, mark, crate::units::length_decimals(), crate::units::frac_denominator())
}

/// [`len_text`] at an explicit precision (`dec` mm decimals, 1/`den` inch).
pub fn len_text_prec(m: f64, u: Units, mark: DecimalMark, dec: usize, den: usize) -> String {
    crate::units::shown_length(m, u, mark, dec, den)
}

/// What a length field does with its text on commit.
#[derive(Clone, Debug, PartialEq)]
pub enum LenStep {
    /// Text equals what the field showed: nothing is written (no silent rounding).
    Keep,
    /// A typed value that differs from the stored one.
    Set(f64),
    Refuse(InputError),
    /// A number, but not one this field takes.
    OutOfRange,
}

/// Decides a commit from the typed `text`, the `shown` text of the stored value `v`.
pub fn len_step(text: &str, shown: &str, v: f64, u: Units, lo: f64, hi: f64, mark: DecimalMark) -> LenStep {
    if text.trim() == shown {
        return LenStep::Keep;
    }
    match len_commit(text, u, f64::NEG_INFINITY, f64::INFINITY, mark) {
        Ok(n) => match ddc_ui::widgets::field::within(n, lo, hi, 0.0005) {
            Some(n) if n == v => LenStep::Keep,
            Some(n) => LenStep::Set(n),
            None => LenStep::OutOfRange,
        },
        Err(e) => LenStep::Refuse(e),
    }
}

/// Number typed with or without the `unit` of its row.
pub fn read_plain(text: &str, unit: &str, mark: DecimalMark) -> Option<f64> {
    let t = text.trim();
    let t = if unit.is_empty() { t } else { t.trim_end_matches(unit) };
    crate::units::parse_field_number(t.trim(), mark).ok()
}

/// Field text of a row's value; different values (`None`) are an empty field.
fn opt_text(v: Option<f64>, kind: NumKind, ru: bool) -> String {
    let Some(v) = v else { return String::new() };
    match kind {
        NumKind::Len(u) => len_text(v, u, crate::units::flag_mark(ru)),
        NumKind::Plain { decimals, .. } => {
            let nf = ddc_ui::widgets::NumberFormat { group: None, ..crate::units::flag_format(ru) };
            let s = ddc_ui::widgets::field::format_number(v, decimals, nf);
            if s.contains(nf.decimal) {
                s.trim_end_matches('0').trim_end_matches(nf.decimal).to_string()
            } else {
                s
            }
        }
    }
}

/// [`len_step`] for any row kind.
fn opt_step(text: &str, cur: Option<f64>, kind: NumKind, lo: f64, hi: f64, ru: bool) -> LenStep {
    let mark = crate::units::flag_mark(ru);
    let shown = opt_text(cur, kind, ru);
    match kind {
        NumKind::Len(u) => len_step(text, &shown, cur.unwrap_or(f64::NAN), u, lo, hi, mark),
        NumKind::Plain { .. } if text.trim() == shown => LenStep::Keep,
        NumKind::Plain { decimals, .. } => {
            let read = ["", "%", "\u{b0}"].iter().find_map(|unit| read_plain(text, unit, mark));
            let Some(n) = read else { return LenStep::Refuse(InputError::NotNumber(1)) };
            let n = if decimals == 0 { n.round() } else { n };
            match ddc_ui::widgets::field::within(n, lo, hi, 0.5 * 0.1f64.powi(decimals as i32)) {
                Some(n) if Some(n) == cur => LenStep::Keep,
                Some(n) => LenStep::Set(n),
                None => LenStep::OutOfRange,
            }
        }
    }
}

/// The reason a typed value was refused, in words; None when it was taken.
fn refused_text(step: &LenStep, kind: NumKind, lo: f64, hi: f64, ru: bool) -> Option<String> {
    match step {
        LenStep::Keep | LenStep::Set(_) => None,
        LenStep::OutOfRange => {
            let f = |x: f64| match kind {
                NumKind::Len(u) => crate::units::display_length(x, u),
                NumKind::Plain { .. } => opt_text(Some(x), kind, ru),
            };
            Some(crate::tr_lang(ru, "geom_props.out_of_range", &[("lo", &f(lo)), ("hi", &f(hi))]))
        }
        LenStep::Refuse(e) => Some(match kind {
            NumKind::Len(_) => e.text(ru),
            NumKind::Plain { .. } => crate::tr_lang(ru, "number_input.bad_number", &[]),
        }),
    }
}

/// Says the refusals the fields of this window met since the last frame.
pub fn say_refusals(ctx: &egui::Context, ed: &mut crate::editor::Editor) {
    use ddc_ui::widgets::field::{take_refusal, Why};
    ddc_ui::widgets::field::sweep(ctx);
    let dragged = drag_refusal(ctx);
    let Some(r) = take_refusal(ctx).or(dragged) else { return };
    let why = match r.why {
        Why::NotNumber => crate::tr("number_input.bad_number", &[]),
        Why::Range { lo, hi } => crate::tr("geom_props.out_of_range", &[("lo", &lo), ("hi", &hi)]),
        Why::Text(t) => t,
    };
    let why = if r.label.is_empty() { why } else { crate::units::named_reason(crate::ui_is_ru(), &r.label, &why) };
    let text = if r.open { why } else { crate::tr("units.err.kept", &[("reason", &why)]) };
    ed.say(crate::status::Severity::Refusal, text);
}

/// Typed length to metres, clamped to `lo..=hi`; refused text gives the reason and no value.
/// A leading minus is read only where the range allows negatives.
pub fn len_commit(text: &str, u: Units, lo: f64, hi: f64, mark: DecimalMark) -> Result<f64, InputError> {
    let sc = Scope::none();
    let v = match parse_edit_length_lang(text, u, &sc, mark) {
        Ok(v) => v,
        // a range that includes zero and below: the positive-only parser refused a zero or a
        // negative value, which are valid here
        Err(InputError::NonPositive) if lo < 0.0 => {
            crate::units::parse_typed_signed(text, u, mark)?
        }
        Err(e) if lo < 0.0 => match text.trim().strip_prefix(['-', '\u{2212}']) {
            Some(rest) => parse_edit_length_lang(rest.trim(), u, &sc, mark)
                .map(|v| -v)
                .map_err(|_| e)?,
            None => return Err(e),
        },
        Err(e) => return Err(e),
    };
    Ok(v.clamp(lo, hi))
}

/// Length field of a Properties row. Enter, Tab or a click away commits what parses; text that
/// does not parse keeps the old value and shows the field error (Enter keeps the field open).
/// Esc restores. An untouched field commits nothing, so a sub-mm value is not rounded.
#[allow(clippy::too_many_arguments)]
pub fn len_field(ui: &mut egui::Ui, th: &ddc_ui::Theme, id: egui::Id, v: &mut f64, u: Units, lo: f64, hi: f64, ru: bool, label_id: egui::Id, k: &str) -> bool {
    len_field_w(ui, th, id, v, u, lo, hi, ru, label_id, k, VAL_W)
}

/// [`len_field`] `w` points wide.
#[allow(clippy::too_many_arguments)]
fn len_field_w(ui: &mut egui::Ui, th: &ddc_ui::Theme, id: egui::Id, v: &mut f64, u: Units, lo: f64, hi: f64, ru: bool, label_id: egui::Id, k: &str, w: f32) -> bool {
    match opt_field(ui, th, id, Some(*v), NumKind::Len(u), lo, hi, ru, label_id, k, w, "", "") {
        Some(n) => {
            *v = n;
            true
        }
        None => false,
    }
}

/// When and over which shown value the text of an [`opt_field`] was last drawn.
#[derive(Clone, Default)]
struct LeftText {
    shown: String,
    pass: u64,
    /// Refused and left behind without the focus.
    held: bool,
}

/// The one typed-number field behind [`len_field`] and [`kv_opt`].
#[allow(clippy::too_many_arguments)]
fn opt_field(ui: &mut egui::Ui, th: &ddc_ui::Theme, id: egui::Id, cur: Option<f64>, kind: NumKind, lo: f64, hi: f64, ru: bool, label_id: egui::Id, k: &str, w: f32, hint: &str, tip: &str) -> Option<f64> {
    use ddc_ui::widgets::field as wf;
    let (buf_id, tried_id, left_id) = (id.with("buf"), id.with("refused"), id.with("left"));
    let (stored, tried) = ui.data(|d| (d.get_temp::<String>(buf_id), d.get_temp::<String>(tried_id)));
    let left = ui.data(|d| d.get_temp::<LeftText>(left_id)).unwrap_or_default();
    let (shown, pass) = (opt_text(cur, kind, ru), ui.ctx().cumulative_pass_nr());
    // a field that vanished lost its text; one left behind belongs to the value it was typed for
    let live = left.pass + 1 >= pass && (!left.held || left.shown == shown);
    let stored = wf::reopened(ui, id, &shown).or(stored.filter(|_| live));
    let edited = stored.is_some();
    // a number on its way into the range is no error until it was refused
    let reason = stored.as_ref().and_then(|s| {
        let step = opt_step(s, cur, kind, lo, hi, ru);
        if step == LenStep::OutOfRange && tried.as_ref() != Some(s) {
            return None;
        }
        refused_text(&step, kind, lo, hi, ru)
    });
    let mut text = stored.unwrap_or_else(|| shown.clone());
    let spoken = reason.as_ref().map(|why| crate::units::named_reason(ru, k, why)).unwrap_or_default();
    let out = ddc_ui::widgets::field::TextField::new(&mut text)
        .id_salt(id)
        .labelled_by(label_id, k)
        .error(reason.is_some())
        .error_text(&spoken)
        .hint(hint)
        .right_aligned()
        .stepper(true)
        .ends(ddc_ui::widgets::field::Ends::of(cur.unwrap_or(f64::NAN), lo, hi, |v| opt_text(Some(v), kind, ru)))
        .width(w)
        .show(ui, th);
    let hover = reason.as_deref().unwrap_or(tip);
    if !hover.is_empty() {
        out.response.clone().on_hover_text(hover);
    }
    if out.step != 0 {
        // 10 mm a press, Shift ×10, as the Up/Down keys of the other number fields
        let fast = if ui.input(|i| i.modifiers.shift) { 10.0 } else { 1.0 };
        ui.data_mut(|d| d.remove_temp::<String>(buf_id));
        wf::let_go(ui, out.response.id);
        return cur
            .map(|v| (v + f64::from(out.step) * kind.step() * fast).clamp(lo, hi))
            .filter(|n| Some(*n) != cur);
    }
    let mut keep = out.response.has_focus();
    let mut done = None;
    let (mut holds, mut held) = (false, false);
    let stays = wf::keeps_refused(ui);
    let field = out.response.id;
    let refusal = |why: String, open: bool| wf::Refusal { label: k.to_string(), why: wf::Why::Text(why), open };
    if keep {
        let step = opt_step(&text, cur, kind, lo, hi, ru);
        if let Some(why) = refused_text(&step, kind, lo, hi, ru) {
            wf::hold(ui, field, id, &text, &shown, false, refusal(why, stays));
            holds = true;
        }
    }
    let gone = out.committed || (edited && !keep && text != shown);
    if gone && !out.cancelled {
        let step = opt_step(&text, cur, kind, lo, hi, ru);
        if let Some(why) = refused_text(&step, kind, lo, hi, ru) {
            // Enter for the window with the focus elsewhere is its action's to judge
            let enter = !left.held && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let r = refusal(why, stays || enter);
            if !left.held {
                wf::note_refusal(ui.ctx(), r.clone());
            }
            ui.data_mut(|d| d.insert_temp(tried_id, text.clone()));
            if stays || !enter {
                wf::hold(ui, field, id, &text, &shown, true, r);
                holds = true;
            }
            if enter {
                // stays open with the error: a dialog must not read this Enter as its action
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                out.response.request_focus();
            }
            held = stays && !enter;
            keep = stays || enter;
        } else if let LenStep::Set(n) = step {
            done = Some(n);
        }
    }
    if edited && !holds {
        wf::let_go(ui, field);
    }
    if keep {
        ui.data_mut(|d| {
            d.insert_temp(buf_id, text);
            d.insert_temp(left_id, LeftText { shown, pass, held });
        });
    } else {
        ui.data_mut(|d| d.remove_temp::<String>(buf_id));
    }
    done
}

/// Number in the Properties grid, in project units and the UI locale, unit in its own column.
/// `salt` names the edited value (include the element id). true: the value was changed by a
/// commit (one per Enter, Tab or blur; Up/Down step); never while typing, never on bad text.
#[allow(clippy::too_many_arguments)]
pub fn kv_field(ui: &mut egui::Ui, salt: egui::Id, k: &str, v: &mut f64, kind: NumKind, lo: f64, hi: f64, unit: &str) -> bool {
    kv_field_lang(ui, salt, k, v, kind, lo, hi, unit, crate::ui_is_ru())
}

/// [`kv_field`] in an explicit language (no global read).
#[allow(clippy::too_many_arguments)]
pub fn kv_field_lang(ui: &mut egui::Ui, salt: egui::Id, k: &str, v: &mut f64, kind: NumKind, lo: f64, hi: f64, unit: &str, ru: bool) -> bool {
    if let Some(mut row) = mirrored_row(ui, k) {
        return kv_field_lang(&mut row, salt, k, v, kind, lo, hi, unit, ru);
    }
    let kr = key(ui, k);
    let th = ddc_ui::theme::of(ui.ctx());
    let done = cell(
        ui,
        VAL_W,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let d = kv_field_body(ui, &th, salt, v, kind, lo, hi, ru, kr.id, k, VAL_W);
            #[cfg(test)]
            probe(ui, k, ui.min_rect());
            d
        },
    );
    unit_cell(ui, unit);
    ui.end_row();
    done
}

/// A number row of a kit form: the field in the form's field column and width, digits on the
/// right, the unit in the form's unit column. Commits as [`kv_field`].
#[allow(clippy::too_many_arguments)]
pub fn form_num(ui: &mut egui::Ui, th: &ddc_ui::Theme, form: &ddc_ui::widgets::form::Form, salt: egui::Id, k: &str, v: &mut f64, kind: NumKind, lo: f64, hi: f64, unit: &str, ru: bool) -> bool {
    form.row(ui, th, k, |ui, lid, w| {
        let done = kv_field_body(ui, th, salt, v, kind, lo, hi, ru, lid, k, w);
        form.unit(ui, th, unit);
        done
    })
}

#[allow(clippy::too_many_arguments)]
fn kv_field_body(ui: &mut egui::Ui, th: &ddc_ui::Theme, salt: egui::Id, v: &mut f64, kind: NumKind, lo: f64, hi: f64, ru: bool, label_id: egui::Id, k: &str, w: f32) -> bool {
    match kind {
            NumKind::Len(u) => len_field_w(ui, th, salt, v, u, lo, hi, ru, label_id, k, w),
            NumKind::Plain { decimals, step } => {
                let nf = crate::units::flag_format(ru);
                let err = crate::tr_lang(ru, "number_input.bad_number", &[]);
                ddc_ui::widgets::NumberField::new(salt, v, nf)
                    .labelled_by(label_id, k)
                    .error_text(&err)
                    .decimals(decimals)
                    .step(step)
                    .range(lo, hi)
                    .stepper(true)
                    .width(w)
                    .show(ui, th)
                    .committed
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::widgets::field::NumberFormat;

    /// A long section title wraps inside the panel and keeps its count.
    #[test]
    fn a_long_heading_stays_inside_the_panel_with_its_count() {
        let ctx = crate::layout_contract::font_ctx();
        let (title, mut right) = ("Arbeiten außerhalb des Terminplans", 0.0);
        let size = egui::vec2(PROPS_W, 400.0);
        let raw = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), ..Default::default() };
        let mut out = None;
        for _ in 0..3 {
            out = Some(ctx.run(raw(), |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    ui.set_max_width(220.0);
                    right = ui.max_rect().right();
                    heading_keyed(ui, "long", title, Some(12));
                });
            }));
        }
        let texts: Vec<_> = out.unwrap().shapes.into_iter().filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some(t) } else { None }).collect();
        let t = texts.iter().find(|t| t.galley.text().ends_with("12")).expect("the title with its count");
        assert!(t.galley.rows.len() > 1, "the title is too wide for one line");
        assert!(t.visual_bounding_rect().right() <= right + 0.5, "{:?} beyond {right}", t.visual_bounding_rect());
    }

    /// Audit 6: in a tall panel the hint gets its own strip under the scrolling body, so it
    /// never lies over a row; a low panel drops it and gives the rows all the room.
    #[test]
    fn hint_strip_sits_below_the_body_and_only_in_tall_panels() {
        for (h, want_strip) in [(640.0, true), (420.0, false)] {
            let ctx = egui::Context::default();
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, h),
                )),
                ..Default::default()
            };
            let mut clip = egui::Rect::NOTHING;
            let mut full = egui::Rect::NOTHING;
            for _ in 0..3 {
                let _ = ctx.run(input(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        full = ui.available_rect_before_wrap();
                        with_hint_strip(ui, |ui| {
                            clip = ui.clip_rect();
                            hint(ui, "Tab next field");
                            hint_footer(ui);
                        });
                    });
                });
            }
            let gap = full.bottom() - clip.bottom();
            if want_strip {
                assert!((gap - hint_strip_h()).abs() < 0.5, "{h}: body ends {gap} above");
            } else {
                assert!(gap.abs() < 0.5, "{h}: low panel keeps a strip of {gap}");
            }
        }
    }

    /// A long read-only value (the description of a door's type) is cut before its name.
    #[test]
    fn a_long_value_stays_clear_of_its_label() {
        for side in [egui::Align::Min, egui::Align::Max] {
            for wide in [260.0, 340.0] {
                let ctx = egui::Context::default();
                ddc_ui::theme::install_fonts(&ctx);
                let long = "Single swing door, hinged, with frame, threshold and closer. ".repeat(3);
                let mut found = Vec::new();
                for _ in 0..3 {
                    let out = ctx.run(egui::RawInput::default(), |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.set_max_width(wide);
                            ui.with_layout(egui::Layout::top_down(side), |ui| {
                                props(ui, "t", |ui| kv(ui, "Description", long.as_str()));
                            });
                        });
                    });
                    found = out
                        .shapes
                        .iter()
                        .filter_map(|c| match &c.shape {
                            egui::Shape::Text(t) => {
                                let r = t.galley.rect.translate(t.pos.to_vec2());
                                Some((t.galley.text().to_owned(), r))
                            }
                            _ => None,
                        })
                        .collect();
                }
                let at = |s: &str| found.iter().find(|x| x.0 == s).map(|x| x.1).expect(s);
                let (label, value) = (at("Description"), at(&long));
                assert!(!label.intersects(value), "{side:?} {wide}: {label:?} under {value:?}");
                assert!(value.width() > VAL_W, "{side:?} {wide}: {value:?}");
            }
        }
    }

    /// A long name borrows the free part of the value cell; mirrored, that part is beside the
    /// name too, so it never runs over the number, and the unit stays at the number.
    #[test]
    fn a_long_label_stays_clear_of_the_number_and_the_unit_stays_at_it() {
        for side in [egui::Align::Min, egui::Align::Max] {
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let mut found = Vec::new();
            let mut name = String::new();
            for _ in 0..3 {
                let out = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.set_max_width(VAL_W + UNIT_W + 2.0 * GAP + 120.0);
                        ui.with_layout(egui::Layout::top_down(side), |ui| {
                            // longer than the key column, shorter than column and free cell
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let width = |ui: &egui::Ui, s: &str| {
                                let col = egui::Color32::WHITE;
                                ui.fonts(|f| f.layout_no_wrap(s.into(), font.clone(), col).size().x)
                            };
                            name = "n".into();
                            while width(ui, &name) < 120.0 + 20.0 {
                                name.push('n');
                            }
                            props_at(ui, "t", 120.0, |ui| kv_num(ui, &name, "7 mm"));
                        });
                    });
                });
                found = out
                    .shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Text(t) => {
                            let r = t.galley.rect.translate(t.pos.to_vec2());
                            Some((t.galley.text().to_owned(), r))
                        }
                        _ => None,
                    })
                    .collect();
            }
            let at = |s: &str| found.iter().find(|x| x.0 == s).map(|x| x.1).expect(s);
            let (label, num, unit) = (at(&name), at("7"), at("mm"));
            assert!(!label.intersects(num), "{side:?}: {label:?} over {num:?}");
            let apart = match side {
                egui::Align::Max => num.left() - unit.right(),
                _ => unit.left() - num.right(),
            };
            assert!((0.0..=GAP + 1.0).contains(&apart), "{side:?}: unit {apart} from its number");
        }
    }

    #[test]
    fn only_the_kit_s_own_row_counts_as_mirrored() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rtl = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(rtl, |ui| assert!(!in_mirrored_row(ui), "any right-to-left row"));
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    let row = mirrored_row(ui, "").expect("mirrored column");
                    assert!(in_mirrored_row(&row));
                });
            });
        });
    }

    #[test]
    fn no_gap_clears_only_the_asked_axis() {
        let mut sp = egui::style::Spacing::default();
        sp.item_spacing = egui::vec2(7.0, 5.0);
        zero_gap(&mut sp, Gap::Rows);
        assert_eq!((sp.item_spacing.x, sp.item_spacing.y), (7.0, 0.0));
        sp.item_spacing = egui::vec2(7.0, 5.0);
        zero_gap(&mut sp, Gap::Cells);
        assert_eq!((sp.item_spacing.x, sp.item_spacing.y), (0.0, 5.0));
    }

    #[test]
    fn no_gap_applies_to_the_ui_style() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let before = ui.spacing().item_spacing.x;
                no_gap(ui, Gap::Rows);
                assert_eq!(ui.spacing().item_spacing.y, 0.0);
                assert_eq!(ui.spacing().item_spacing.x, before);
            });
        });
    }

    #[test]
    fn units_split_into_own_column() {
        assert_eq!(
            split_unit("1\u{a0}234,57\u{a0}\u{43c}\u{b2}"),
            ("1\u{a0}234,57", "\u{43c}\u{b2}")
        );
        assert_eq!(split_unit("4"), ("4", ""));
        assert_eq!(split_unit("#3"), ("#3", ""));
        assert_eq!(split_unit("19'-8 1/4\""), ("19'-8 1/4\"", ""));
    }

    #[test]
    fn split_unit_rules_hold_for_the_kit_callers() {
        assert_eq!(split_unit("3 000 mm"), ("3 000", "mm"));
        assert_eq!(split_unit("3\u{a0}000\u{a0}mm"), ("3\u{a0}000", "mm"));
        assert_eq!(split_unit("3\u{202f}000\u{202f}mm"), ("3\u{202f}000", "mm"));
        assert_eq!(split_unit("1 250,5 m\u{b2}"), ("1 250,5", "m\u{b2}"));
        assert_eq!(split_unit("12 ft 6 in"), ("12 ft 6 in", ""));
        assert_eq!(split_unit("3000"), ("3000", ""));
        assert_eq!(split_unit("3000 mm"), ("3000", "mm"));
        assert_eq!(split_unit("0.5 kN"), ("0.5", "kN"));
        assert_eq!(split_unit("21 \u{b0}C"), ("21", "\u{b0}C"));
        assert_eq!(split_unit("Level 1 m"), ("Level 1 m", ""));
    }

    #[test]
    fn xlsx_head_shares_the_kit_splitter() {
        for s in ["3 000 mm", "3\u{a0}000\u{a0}mm", "1 250,5 m\u{b2}", "12 ft 6 in", "3000", "A 3 m"] {
            assert_eq!(crate::shell::xlsx_head::split_unit(s), split_unit(s));
        }
    }

    #[test]
    fn body_font_digits_are_tabular() {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        ctx.set_style(ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact).style());
        let _ = ctx.run(Default::default(), |ctx| {
            let f = egui::TextStyle::Body.resolve(&ctx.style());
            let w: Vec<f32> = ('0'..='9')
                .map(|c| ctx.fonts(|fo| fo.glyph_width(&f, c)))
                .collect();
            assert!(w.iter().all(|x| (x - w[0]).abs() < 0.01), "{w:?}");
        });
    }

    /// [`with_ui`] drawn twice: a new grid's first pass only sizes it and top-aligns its cells.
    fn with_shown_ui(mut f: impl FnMut(&mut egui::Ui)) {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        ctx.set_style(ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact).style());
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, &mut f);
            });
        }
    }

    fn with_ui(f: impl FnOnce(&mut egui::Ui)) {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        ctx.set_style(ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact).style());
        let mut f = Some(f);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(f) = f.take() {
                    f(ui);
                }
            });
        });
    }

    const SUMMARY_KEYS: [&str; 13] = [
        "type_dialog.warn.levels",
        "type_dialog.warn.walls",
        "type_dialog.warn.wall_area",
        "type_dialog.warn.wall_vol",
        "type_dialog.warn.doors_windows",
        "type_dialog.warn.slabs",
        "type_dialog.warn.slab_area",
        "type_dialog.warn.slab_vol",
        "type_dialog.warn.rooms",
        "type_dialog.warn.room_area",
        "type_dialog.warn.curtains",
        "type_dialog.warn.panel_area",
        "geom.max_riser",
    ];

    /// Russian summary and stair labels at 300 px: one line each; elided exactly when the
    /// single-line width exceeds the column.
    #[test]
    fn ru_summary_labels_stay_on_one_line_at_300px() {
        let w = key_col_w(300.0 - 24.0);
        with_ui(|ui| {
            let c = weak(ui);
            for k in SUMMARY_KEYS {
                let t = crate::tr_lang(true, k, &[]);
                let g = key_galley(ui, &t, w, c);
                assert_eq!(g.rows.len(), 1, "{k}: {t}");
                assert_eq!(g.elided, key_natural_w(ui, &t) > w + 0.5, "{k}: {t}");
                assert!(g.size().x <= w + 0.5, "{k}");
            }
        });
    }

    /// The camera and render labels are never cut, in any language, at the narrowest key column:
    /// a long one wraps onto more lines inside the column.
    #[test]
    fn render_settings_labels_wrap_whole_in_every_language() {
        let en: serde_json::Value = serde_json::from_str(include_str!("../../ui/data/i18n/en/render_pro.json")).unwrap();
        let keys: Vec<String> = en
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| k.matches('.').count() == 1 && !k.ends_with("_tip"))
            // the panel's note is a sentence under the rows, never a key cell: it has its own check
            .filter(|k| *k != "render_pro.tip")
            .cloned()
            .collect();
        assert!(keys.iter().any(|k| k == "render_pro.vertical"));
        for lang in ddc_ui::i18n::Lang::ALL {
            with_ui(|ui| {
                let w = key_col_w(0.0);
                ui.data_mut(|d| d.insert_temp(egui::Id::new("ddc.props.key_w"), w));
                ui.ctx().data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
                wrapping_keys(|| {
                    for k in &keys {
                        key(ui, &crate::tr_locale(lang.code(), k, &[]));
                    }
                });
                let log = ui.ctx().data(|d| d.get_temp::<Vec<KeyRow>>(key_log_id())).unwrap_or_default();
                assert_eq!(log.len(), keys.len());
                for (t, r, _, elided) in log {
                    // a word wider than the column gives the label the whole row
                    let long = t.split_whitespace().any(|word| key_natural_w(ui, word) > w);
                    let room = if long { w + GAP + WIDGET_W } else { w };
                    assert!(!elided && r.width() <= room + 0.5, "{}: {t} cut at {room}", lang.code());
                    let whole = t.split_whitespace().flat_map(unbroken).all(|piece| key_natural_w(ui, &piece) <= w + GAP + WIDGET_W);
                    assert!(whole, "{}: {t} breaks inside a word", lang.code());
                }
            });
        }
    }

    /// What egui's line breaking keeps together in one word: all of it, except beside Chinese
    /// characters and kana, where a line may end unless the next sign may not start one.
    fn unbroken(word: &str) -> Vec<String> {
        let cjk = |c: char| matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{2B740}'..='\u{2B81F}' | '\u{3040}'..='\u{30FF}');
        let not_first = |c: char| ")]｝〕〉》」』】〙〗〟'\"｠»ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻‐゠–〜?!‼⁇⁈⁉・、:;,。.".contains(c);
        let mut out = vec![String::new()];
        let mut chars = word.chars().peekable();
        while let Some(c) = chars.next() {
            out.last_mut().unwrap().push(c);
            let Some(&next) = chars.peek() else { break };
            let after = cjk(c) && !not_first(next);
            let before = !cjk(c) && c != '-' && !c.is_ascii_punctuation() && cjk(next);
            if after || before {
                out.push(String::new());
            }
        }
        out
    }

    #[test]
    fn unbroken_pieces_follow_the_line_breaking_of_egui() {
        assert_eq!(unbroken("Autoexposure"), ["Autoexposure"]);
        assert_eq!(unbroken("自動露出"), ["自", "動", "露", "出"]);
        assert_eq!(unbroken("シャドー"), ["シャ", "ドー"]);
        assert_eq!(unbroken("EV値"), ["EV", "値"]);
    }

    /// The note under the render settings is a sentence: in every language it wraps inside the
    /// compact panel and is never elided.
    #[test]
    fn the_render_settings_note_wraps_whole_in_every_language() {
        fn find(s: &egui::Shape, text: &str, out: &mut Vec<std::sync::Arc<egui::Galley>>) {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => out.push(t.galley.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, text, out)),
                _ => {}
            }
        }
        let width = crate::shell::fold::PROPS_COMPACT_W - 2.0 * ddc_ui::theme::space::MD;
        for &lang in ddc_ui::i18n::Lang::ALL {
            let tip = crate::tr_locale(lang.code(), "render_pro.tip", &[]);
            let mut ed = crate::editor::Editor::new_in_memory().unwrap();
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let mut found = vec![];
            crate::with_test_locale(lang, || {
                for _ in 0..3 {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 4000.0));
                    let out = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.allocate_ui(egui::vec2(width, 3900.0), |ui| crate::render_panel::panel(ui, &mut ed, ddc_model::ViewKey::ThreeD));
                        });
                    });
                    found.clear();
                    out.shapes.iter().for_each(|c| find(&c.shape, &tip, &mut found));
                }
            });
            let note = found.first().unwrap_or_else(|| panic!("{}: the note is not drawn: {tip}", lang.code()));
            assert!(!note.elided && note.rows.len() > 1 && note.size().x <= width + 0.5, "{}: {} rows, {} of {width} wide, elided {}: {tip}", lang.code(), note.rows.len(), note.size().x, note.elided);
        }
    }

    /// A label too long for one line of the key column takes a row of its own: its field and
    /// unit go on the row below, at the field column, never beside the label's text block.
    #[test]
    fn wrapped_label_takes_its_own_row_and_the_field_goes_below() {
        // asserted after the last pass: the first one only sizes the grid
        let curve = crate::tr_lang(true, "render_pro.curve", &[]);
        let long = format!("{curve} {curve}");
        let short = "x";
        let mut seen = None;
        with_shown_ui(|ui| {
            ui.ctx().data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
            let mut a = 1.0;
            let mut b = 2.0;
            props_at(ui, "span_test", key_col_w(0.0), |ui| {
                wrapping_keys(|| {
                    kv_field(ui, egui::Id::new("span_a"), &long, &mut a, NumKind::Plain { decimals: 1, step: 1.0 }, 0.0, 10.0, "m");
                    kv_field(ui, egui::Id::new("span_b"), short, &mut b, NumKind::Plain { decimals: 1, step: 1.0 }, 0.0, 10.0, "m");
                });
            });
            let log = ui.ctx().data(|d| d.get_temp::<Vec<KeyRow>>(key_log_id())).unwrap_or_default();
            seen = Some((log, probed(ui.ctx(), &long), probed(ui.ctx(), short)));
        });
        let (log, field, next) = seen.expect("drawn");
        let (_, lr, rows, _) = log.iter().find(|r| r.0 == long).cloned().expect("long label drawn");
        assert!(rows > 1, "the test label must wrap at {}", key_col_w(0.0));
        let field = field.expect("field drawn");
        assert!(field.top() >= lr.bottom() - 0.5, "field {field:?} beside its label {lr:?}");
        assert!(field.left() > lr.left(), "field {field:?} left of the field column");
        let (_, sr, _, _) = log.iter().find(|r| r.0 == short).cloned().expect("short label drawn");
        let next = next.expect("next field drawn");
        assert!(sr.top() >= field.bottom() - 0.5, "next row overlaps the field");
        assert!((sr.center().y - next.center().y).abs() <= 1.0, "a short label stays on its field's line: {sr:?} {next:?}");
    }

    /// A single word wider than the key column cannot wrap: it takes the row and its field goes below.
    #[test]
    fn a_word_wider_than_the_column_takes_its_own_row() {
        let word = crate::tr_lang(true, "render_pro.auto_exposure", &[]);
        let mut seen = None;
        with_shown_ui(|ui| {
            ui.ctx().data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
            assert!(key_natural_w(ui, &word) > key_col_w(0.0), "the test word must not fit the column");
            let mut v = 1.0;
            props_at(ui, "word_test", key_col_w(0.0), |ui| {
                wrapping_keys(|| {
                    kv_field(ui, egui::Id::new("word"), &word, &mut v, NumKind::Plain { decimals: 1, step: 1.0 }, 0.0, 10.0, "m");
                });
            });
            let log = ui.ctx().data(|d| d.get_temp::<Vec<KeyRow>>(key_log_id())).unwrap_or_default();
            seen = Some((log, probed(ui.ctx(), &word)));
        });
        let (log, field) = seen.expect("drawn");
        let (_, label, rows, elided) = log.iter().find(|r| r.0 == word).cloned().expect("label drawn");
        assert!(!elided && rows == 1, "elided {elided}, rows {rows}");
        let field = field.expect("field drawn");
        assert!(field.top() >= label.bottom() - 0.5, "field {field:?} beside {label:?}");
    }

    /// In the 240 pt panel of a small screen the key, value and unit still fit side by side.
    #[test]
    fn the_key_column_gives_way_in_the_narrow_panel() {
        use ddc_ui::theme::layout::PROP_KEY_MIN;
        let avail = crate::shell::fold::PROPS_COMPACT_W - 2.0 * ddc_ui::theme::space::MD;
        let k = key_col_w(avail);
        assert!(k + GAP + WIDGET_W <= avail && k >= PROP_KEY_MIN - 40.0, "{k} in {avail}");
        assert_eq!(key_col_w(0.0), PROP_KEY_MIN);
    }

    /// The panel of a small screen leaves the key too little room: the label stays whole on a row
    /// of its own and its field goes below.
    #[test]
    fn a_narrow_panel_shows_a_long_label_whole_above_its_field() {
        with_ui(|ui| {
            let k = crate::tr_lang(false, "view_range.depth", &[]);
            ui.ctx().data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
            let mut v = 1.0;
            let narrow = ddc_ui::theme::layout::PROP_KEY_MIN - 40.0;
            props_at(ui, "narrow_test", narrow, |ui| {
                kv_field(ui, egui::Id::new("narrow"), &k, &mut v, NumKind::Plain { decimals: 1, step: 1.0 }, 0.0, 10.0, "m");
            });
            let log = ui.ctx().data(|d| d.get_temp::<Vec<KeyRow>>(key_log_id())).unwrap_or_default();
            let (_, label, rows, elided) = log.iter().find(|r| r.0 == k).cloned().expect("label drawn");
            assert!(!elided && rows == 1, "elided {elided}, rows {rows}");
            let field = probed(ui.ctx(), &k).expect("field drawn");
            assert!(field.top() >= label.bottom() - 0.5, "field {field:?} beside {label:?}");
        });
    }

    #[test]
    fn a_narrow_panel_puts_every_name_above_its_value() {
        for side in [egui::Align::Min, egui::Align::Max] {
            names_stand_above(side);
        }
    }

    fn names_stand_above(side: egui::Align) {
        let mut seen = None;
        with_shown_ui(|ui| ui.with_layout(egui::Layout::top_down(side), |ui| {
            ui.ctx().data_mut(|d| d.remove::<Vec<KeyRow>>(key_log_id()));
            let narrow = ddc_ui::theme::layout::PROP_KEY_MIN - 40.0;
            let mut sel = 0;
            props_at(ui, "narrow_all", narrow, |ui| {
                kv(ui, "Id", "7");
                kv_dropdown(ui, "Type", "narrow_type", &mut sel, &["Masonry wall 250 mm with plaster"]);
            });
            let log = ui.ctx().data(|d| d.get_temp::<Vec<KeyRow>>(key_log_id())).unwrap_or_default();
            seen = Some((log, probed(ui.ctx(), "Type"), narrow));
        }).inner);
        let (log, list, narrow) = seen.expect("drawn");
        let at = |k: &str| log.iter().find(|r| r.0 == k).expect("name drawn").1;
        let list = list.expect("list drawn");
        assert!(list.top() >= at("Type").bottom() - 0.5, "{list:?}");
        assert!(list.width() >= WIDGET_W + narrow - 1.0, "the list takes the row: {list:?}");
        assert!(at("Type").top() - at("Id").bottom() > 12.0, "the value of Id stands between them");
        if side == egui::Align::Max {
            assert!((at("Type").right() - at("Id").right()).abs() < 1.0, "names start at the right");
            assert!(list.right() <= at("Type").right() + 1.0, "{list:?}");
        }
    }

    /// A label wider than the column is elided on one line; `key` then offers the full text.
    #[test]
    fn narrow_key_column_elides_and_a_long_label_keeps_a_tooltip() {
        with_ui(|ui| {
            let c = weak(ui);
            let long = crate::tr_lang(true, "type_dialog.warn.slab_area", &[]).repeat(3);
            let g = key_galley(ui, &long, key_col_w(0.0), c);
            assert!(g.elided);
            assert_eq!(g.rows.len(), 1);
            ui.data_mut(|d| d.insert_temp(egui::Id::new("ddc.props.key_w"), key_col_w(0.0)));
            let r = key(ui, &long);
            assert!(r.rect.width() <= key_col_w(0.0) + 0.5);
        });
    }

    /// Every empty-state place has a title, hint and action in both languages.
    #[test]
    fn every_empty_place_has_an_action() {
        for what in ["props", "totals", "sheets", "schedule", "schedule_filtered", "schedule_fields", "library"] {
            for ru in [false, true] {
                for part in ["title", "hint", "action"] {
                    let k = format!("empty.{what}.{part}");
                    let v = crate::tr_lang(ru, &k, &[]);
                    assert!(!v.is_empty() && v != k, "{k} ru={ru}");
                }
            }
        }
    }

    /// Tab focuses the action, Enter clicks it: `empty_state` reports the click once.
    #[test]
    fn empty_state_returns_true_when_action_is_clicked() {
        use egui::{Event, Key, RawInput};
        let ctx = egui::Context::default();
        ctx.set_fonts(ddc_ui::theme::font_definitions());
        let key = |pressed| RawInput {
            events: vec![Event::Key {
                key: if pressed { Key::Tab } else { Key::Enter },
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        for what in ["props", "sheets", "schedule_filtered"] {
            let mut hits = 0;
            for input in [RawInput::default(), key(true), RawInput::default(), key(false), RawInput::default()] {
                let _ = ctx.run(input, |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        if empty_state(ui, what) {
                            hits += 1;
                        }
                    });
                });
            }
            assert_eq!(hits, 1, "{what}");
        }
    }

    #[test]
    fn commit_on_tab_and_click_away() {
        // changed text applies on blur without Enter; unchanged text does nothing
        assert_eq!(field_end(true, false, false, true), FieldEnd::Apply);
        assert_eq!(field_end(true, false, false, false), FieldEnd::Keep);
        assert_eq!(field_end(true, true, false, false), FieldEnd::Apply);
        assert_eq!(field_end(false, true, false, true), FieldEnd::Keep);
    }

    /// Functions that pass their label on to the list drawn inside their brackets.
    const NAMING: [&str; 12] = [
        "in_row_named", "dropdown_named", "labeled_row", "labeled_row_id", "field_row", "form_row", "row", "row_tip",
        "row_k", "kv_widget", "kv_widget_w", "drop_down",
    ];
    /// Helpers around the shared list: their callers give the label. (file, function)
    const HELPERS: [(&str, &str); 20] = [
        ("annot_text.rs", "combo"),
        ("annot_text/win.rs", "pick"),
        ("country_values.rs", "pick"),
        ("country_values.rs", "word_pick"),
        ("drawing/edit.rs", "layer_dropdown"),
        ("find_replace.rs", "choice"),
        ("loads_ui.rs", "category_box"),
        ("mep3d.rs", "choice"),
        ("phase_ui.rs", "pick"),
        ("ai/ui/kit.rs", "dropdown"),
        ("ai/ui/settings.rs", "pick"),
        ("family_editor/tabs.rs", "combo"),
        ("family_editor/tabs.rs", "pick_idx"),
        ("tools/mep.rs", "bar_dropdown"),
        ("tools/mep_color.rs", "system_dropdown"),
        ("tools/mep_color.rs", "system_dropdown_w"),
        ("tools/mep_color.rs", "system_dropdown_in"),
        ("tools/opt_field.rs", "pick"),
        ("tools/opt_field.rs", "pick_type"),
        ("tools/opt_field.rs", "pick_u8"),
    ];

    /// `src` with strings, chars and comments blanked, every byte at its place.
    fn blanked(src: &str) -> String {
        let b = src.as_bytes();
        let mut out = b.to_vec();
        let mut i = 0;
        while i < b.len() {
            let raw = b[i] == b'r' && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'));
            let hashes = if raw { b[i + 1..].iter().take_while(|c| **c == b'#').count() } else { 0 };
            let end = if b[i..].starts_with(b"//") {
                i + b[i..].iter().position(|c| *c == b'\n').unwrap_or(b.len() - i)
            } else if raw && b.get(i + 1 + hashes) == Some(&b'"') {
                let close = format!("\"{}", "#".repeat(hashes));
                let from = i + 2 + hashes;
                src[from..].find(&close).map_or(b.len(), |k| from + k + close.len())
            } else if b[i] == b'"' {
                let mut k = i + 1;
                while k < b.len() && b[k] != b'"' {
                    k += if b[k] == b'\\' { 2 } else { 1 };
                }
                k + 1
            } else if b[i] == b'\'' && b.get(i + 1) == Some(&b'\\') {
                let from = (i + 3).min(b.len());
                from + b[from..].iter().position(|c| *c == b'\'').unwrap_or(0) + 1
            } else if b[i] == b'\'' {
                // a char, not a lifetime: closed right after one letter
                let len = src[i + 1..].chars().next().map_or(1, char::len_utf8);
                if b.get(i + 1 + len) == Some(&b'\'') { i + len + 2 } else { i + 1 }
            } else {
                i += 1;
                continue;
            };
            for c in &mut out[i..end.min(b.len())] {
                if *c != b'\n' {
                    *c = b' ';
                }
            }
            i = end;
        }
        String::from_utf8(out).expect("whole characters are blanked")
    }

    /// Calls of `name` in `code`: where the name starts and where its brackets open.
    fn calls_of(code: &str, name: &str) -> Vec<(usize, usize)> {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let hits = code.match_indices(&format!("{name}(")).map(|(i, _)| (i, i + name.len())).collect::<Vec<_>>();
        let whole = |i: usize| !code[..i].ends_with(word) && !code[..i].trim_end().ends_with("fn");
        hits.into_iter().filter(|(i, _)| whole(*i)).collect()
    }

    /// Lists of `file` drawn without a label, as `file:line`.
    fn unlabelled(file: &str, src: &str) -> Vec<String> {
        let mut code = blanked(src);
        let tests = code.match_indices("#[cfg(test)]\n").map(|(i, _)| i).find(|i| {
            let next = code[*i..].lines().nth(1).unwrap_or("");
            next.contains("mod ") && next.ends_with('{')
        });
        code.truncate(tests.unwrap_or(code.len()));
        let mut named = vec![];
        for n in NAMING {
            for (at, open) in calls_of(&code, n) {
                // that one draws two plain columns and knows no label
                if n == "form_row" && code[..at].ends_with("ui_kit::") {
                    continue;
                }
                let mut deep = 0;
                let shut = code[open..].bytes().position(|c| {
                    deep += i32::from(c == b'(') - i32::from(c == b')');
                    deep == 0
                });
                named.push(open..open + shut.unwrap_or(0));
            }
        }
        let mut lists: Vec<usize> = ["dropdown", "dropdown_h", "dropdown_marked", "dropdown_shown"]
            .iter()
            .flat_map(|n| calls_of(&code, n))
            .map(|(at, _)| at)
            .collect();
        for (home, n) in HELPERS.iter().filter(|h| h.1 != "dropdown") {
            let common = matches!(*n, "pick" | "choice" | "combo");
            let stem = format!("{}::", home.rsplit('/').next().unwrap_or(home).trim_end_matches(".rs"));
            for (at, _) in calls_of(&code, n) {
                let before = &code[..at];
                if !common || before.ends_with(&stem) || (file == *home && !before.ends_with(['.', ':'])) {
                    lists.push(at);
                }
            }
        }
        lists.sort_unstable();
        lists.dedup();
        let inside = |at: usize| {
            let f = code[..at].rfind("fn ").map_or("", |i| &code[i + 3..at]);
            let f = f.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
            HELPERS.contains(&(file, f))
        };
        lists.retain(|at| !inside(*at) && !named.iter().any(|r| r.contains(at)));
        lists.iter().map(|at| format!("{file}:{}", code[..*at].matches('\n').count() + 1)).collect()
    }

    /// A list tells a screen reader what it sets and what is set: a name that is only the value
    /// ("3,000") says neither. Every place that draws one stands in a labelled row or gives the label.
    #[test]
    fn every_dropdown_has_a_name() {
        let (ctx, th) = crate::layout_contract::driven_ctx();
        let mut named = vec![];
        for _ in 0..2 {
            let out = ctx.run(egui::RawInput::default(), |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    let items = ["Low", "High"];
                    props(ui, "t", |ui| {
                        kv_dropdown(ui, "Quality", "a", &mut 1, &items);
                    });
                    labeled_row(ui, "Level", |ui| {
                        ddc_ui::widgets::field::dropdown(ui, &th, "b", &mut 0, &items, None);
                    });
                    ddc_ui::widgets::field::dropdown_named(ui, &th, "Height", "c", &mut 0, &items, None);
                });
            });
            let nodes = out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
            let lists = nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::ComboBox);
            named = lists.map(|(_, n)| (n.label().unwrap_or("").to_string(), n.value().unwrap_or("").to_string())).collect();
            named.sort();
        }
        let want = [("Height", "Low"), ("Level", "Low"), ("Quality", "High")].map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(named, want);
        assert!(named.iter().all(|(name, value)| name != value));

        let bare = "fn a() { row(ui, |ui| dropdown(ui)); dropdown(ui); } // dropdown(x)";
        assert_eq!(unlabelled("x.rs", bare), ["x.rs:1"], "the search sees a bare list and only that");

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut dirs, mut left, mut read) = (vec![root.clone()], vec![], 0);
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                let file = p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                if file.ends_with(".rs") && !file.contains("test") && !file.contains("layout_contract") {
                    read += 1;
                    left.extend(unlabelled(&file, &std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n")));
                }
            }
        }
        left.sort();
        assert!(read > 100, "the sources are read");
        assert!(left.is_empty(), "{} lists without a label:\n{}", left.len(), left.join("\n"));
    }

    #[test]
    fn esc_reverts() {
        assert_eq!(field_end(true, false, true, true), FieldEnd::Revert);
        assert_eq!(field_end(true, true, true, true), FieldEnd::Revert);
    }

    #[test]
    fn invalid_marks_error() {
        assert!(length_text_invalid("abc", Units::Metric));
        assert!(!length_text_invalid("", Units::Metric));
        assert!(!length_text_invalid("1500", Units::Metric));
    }

    use crate::units::{FOOT, INCH};
    use ddc_ui::widgets::field::{format_number, parse_number};
    const PT: DecimalMark = DecimalMark::Point;
    const CM: DecimalMark = DecimalMark::Comma;

    fn fine(m: f64, u: Units, mark: DecimalMark) -> String {
        len_text_prec(m, u, mark, 3, 16)
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn mm_display_and_edit_round_trip() {
        let m = Units::Metric;
        assert_eq!(fine(0.2405, m, PT), "240.5");
        assert_eq!(fine(0.2405, m, CM), "240,5");
        close(len_commit("240.5", m, 0.0, 100.0, PT).unwrap(), 0.2405);
        close(len_commit("240,5", m, 0.0, 100.0, CM).unwrap(), 0.2405);
        for mark in [PT, CM] {
            for v in [0.0125, 0.2, 2.4005, 3.0] {
                let t = fine(v, m, mark);
                close(len_commit(&t, m, 0.0, 100.0, mark).unwrap(), v);
            }
        }
    }

    #[test]
    fn metres_round_trip_in_project_units() {
        // a metre-sized value is shown in mm with groups and read back from the same text
        assert_eq!(fine(3.0, Units::Metric, PT), "3,000");
        assert_eq!(fine(3.0, Units::Metric, CM), "3\u{a0}000");
        close(len_commit("3 000", Units::Metric, 0.0, 100.0, CM).unwrap(), 3.0);
    }

    #[test]
    fn feet_inches_round_trip() {
        let u = Units::Imperial;
        for v in [5.0 * FOOT + 6.5 * INCH, 10.0 * FOOT, 0.25 * INCH, 19.0 * FOOT + 8.25 * INCH] {
            for mark in [PT, CM] {
                let t = len_text(v, u, mark);
                let back = len_commit(&t, u, 0.0, 100.0, mark).unwrap();
                assert!((back - v).abs() < INCH / 8.0, "{t}: {back} vs {v}");
            }
        }
    }

    #[test]
    fn english_thousands_group_and_comma_decimal_is_refused() {
        let m = Units::Metric;
        close(len_commit("1,000", m, 0.0, 100.0, PT).unwrap(), 1.0);
        close(len_commit("1,000.5", m, 0.0, 100.0, PT).unwrap(), 1.0005);
        assert_eq!(len_commit("1,5", m, 0.0, 100.0, PT), Err(InputError::CommaDecimal));
        assert_eq!(parse_number("1,000", NumberFormat::EN), Some(1000.0));
        assert_eq!(parse_number("1,5", NumberFormat::EN), None);
    }

    #[test]
    fn russian_groups_and_decimal_comma() {
        close(len_commit("1 000,5", Units::Metric, 0.0, 100.0, CM).unwrap(), 1.0005);
        close(len_commit("1\u{a0}000,5", Units::Metric, 0.0, 100.0, CM).unwrap(), 1.0005);
        assert_eq!(parse_number("1 000,5", NumberFormat::RU), Some(1000.5));
        assert_eq!(format_number(2400.5, 1, NumberFormat::RU), "2\u{a0}400,5");
        assert_eq!(format_number(2400.5, 1, NumberFormat::EN), "2,400.5");
    }

    #[test]
    fn refused_text_gives_no_value() {
        let m = Units::Metric;
        assert!(len_commit("abc", m, 0.0, 100.0, PT).is_err());
        assert!(len_commit("", m, 0.0, 100.0, PT).is_err());
        assert!(len_commit("12x", m, 0.0, 100.0, CM).is_err());
        // a minus is read only where the range allows negatives
        assert!(len_commit("-1200", m, 0.0, 100.0, PT).is_err());
        close(len_commit("-1200", m, -10.0, 10.0, PT).unwrap(), -1.2);
        // out of range clamps
        close(len_commit("999999", m, 0.0, 5.0, PT).unwrap(), 5.0);
    }

    #[test]
    fn deg_pct_count_use_the_number_field_rules() {
        assert_eq!(parse_number("12.25", NumberFormat::EN), Some(12.25));
        assert_eq!(parse_number("12,25", NumberFormat::RU), Some(12.25));
        assert_eq!(parse_number("12,25", NumberFormat::EN), None);
        assert_eq!(format_number(12.25, 2, NumberFormat::RU), "12,25");
        assert_eq!(format_number(7.0, 0, NumberFormat::EN), "7");
    }

    #[test]
    fn stair_tread_uses_the_ui_decimal_mark() {
        // 0.277059 m at 3 decimals: a point in English, a comma in Russian
        assert_eq!(fine(0.277059, Units::Metric, PT), "277.059");
        assert_eq!(fine(0.277059, Units::Metric, CM), "277,059");
        assert_eq!(fine(0.28, Units::Metric, PT), "280");
    }

    fn font_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        ctx
    }

    fn frames(ctx: &egui::Context, mut add: impl FnMut(&mut egui::Ui)) {
        for _ in 0..3 {
            let _ = ctx.run(Default::default(), |c| {
                egui::CentralPanel::default().show(c, |ui| add(ui));
            });
        }
    }

    #[test]
    fn value_widgets_of_every_kind_share_one_column() {
        use ddc_model::Phase;
        let ph = |id: i64, n: &str| Phase { id, name: n.into(), seq: id, key: None };
        let phases = vec![ph(1, "Existing"), ph(2, "New construction")];
        for ru in [false, true] {
            let ctx = font_ctx();
            let th = ddc_ui::theme::of(&ctx);
            let (mut c, mut d) = (1i64, None);
            let (mut len, mut ang, mut pct, mut cnt) = (0.277059, 0.5, 2.0, 3.0);
            let mut ix = 0usize;
            let items = ["Rect", "Round"];
            frames(&ctx, |ui| {
                props(ui, "col", |ui| {
                    crate::phase_ui::phase_rows(ui, &phases, Some(1), &mut c, &mut d, ru);
                    kv_widget(ui, "dd", |ui| {
                        ddc_ui::widgets::field::dropdown(ui, &th, "dd", &mut ix, &items, Some(WIDGET_W));
                    });
                    kv_widget(ui, "bare", |ui| {
                        egui::ComboBox::from_id_salt("bare").selected_text("x").show_ui(ui, |_| {});
                    });
                    let m = Units::Metric;
                    let id = |s: &str| egui::Id::new(("col", s));
                    kv_field_lang(ui, id("len"), "len", &mut len, NumKind::Len(m), 0.0, 9.0, "mm", ru);
                    kv_field_lang(ui, id("ang"), "ang", &mut ang, NumKind::DEG, 0.0, 9.0, "d", ru);
                    kv_field_lang(ui, id("pct"), "pct", &mut pct, NumKind::PCT, 0.0, 9.0, "%", ru);
                    kv_field_lang(ui, id("cnt"), "cnt", &mut cnt, NumKind::COUNT, 0.0, 9.0, "", ru);
                });
            });
            let keys = [
                crate::tr_str(ru, "phui.created"),
                crate::tr_str(ru, "phui.demolished"),
                "dd",
                "bare",
            ];
            let left = probed(&ctx, "len").expect("len probed").min.x;
            for k in keys {
                let r = probed(&ctx, k).unwrap_or_else(|| panic!("{k} probed"));
                assert!((r.min.x - left).abs() < 0.5, "{k}: {} vs {left} (ru {ru})", r.min.x);
                assert!((r.width() - WIDGET_W).abs() < 0.5, "{k}: width {} (ru {ru})", r.width());
            }
            for k in ["ang", "pct", "cnt"] {
                let r = probed(&ctx, k).unwrap();
                assert!((r.min.x - left).abs() < 0.5, "{k}: {} vs {left}", r.min.x);
            }
        }
    }

    #[test]
    fn a_dropdown_row_grows_to_show_a_long_label_whole() {
        let ctx = font_ctx();
        let mut ix = 0usize;
        let long = "A rather long hatch name that cannot fit the column";
        let items = ["Rect", long];
        frames(&ctx, |ui| {
            props(ui, "col", |ui| {
                kv_dropdown(ui, "short", "d1", &mut ix, &["Rect", "Round"]);
                kv_dropdown(ui, "long", "d2", &mut ix, &items);
            });
        });
        let short = probed(&ctx, "short").unwrap();
        let wide = probed(&ctx, "long").unwrap();
        assert!((short.width() - WIDGET_W).abs() < 0.5, "short {}", short.width());
        assert!(wide.width() > WIDGET_W + 1.0, "long {}", wide.width());
        assert!((wide.max.x - short.max.x).abs() < 0.5, "grows leftwards only");
    }

    #[test]
    fn lengths_show_at_the_project_precision() {
        let m = Units::Metric;
        // default: whole millimetres, the raw 277.059 is not shown
        assert_eq!(crate::units::LENGTH_DECIMALS, 0);
        assert_eq!(len_text_prec(0.277059, m, PT, 0, 16), "277");
        assert_eq!(len_text_prec(0.277059, m, CM, 0, 16), "277");
        assert_eq!(len_text_prec(3.0, m, PT, 0, 16), "3,000");
        assert_eq!(len_text_prec(3.0, m, CM, 0, 16), "3\u{a0}000");
        // a project that asks for more gets more, trailing zeros dropped
        assert_eq!(len_text_prec(0.277059, m, PT, 1, 16), "277.1");
        assert_eq!(len_text_prec(0.2775, m, CM, 1, 16), "277,5");
        assert_eq!(len_text_prec(0.28, m, CM, 2, 16), "280");
        // imperial follows the fraction denominator
        let u = Units::Imperial;
        let v = 3.0 * FOOT + 4.0 * INCH + 0.3 * INCH;
        assert_eq!(len_text_prec(v, u, PT, 0, 16), "3'-4 5/16\"");
        assert_eq!(len_text_prec(v, u, CM, 0, 4), "3'-4 1/4\"");
        assert_eq!(len_text_prec(v, u, PT, 0, 2), "3'-4 1/2\"");
    }

    #[test]
    fn untouched_length_commits_nothing_and_a_real_edit_commits_once() {
        let cases = [
            (Units::Metric, PT, 0.277059),
            (Units::Metric, CM, 0.277059),
            (Units::Metric, CM, 3.0),
            (Units::Imperial, PT, 3.0 * FOOT + 4.3 * INCH),
            (Units::Imperial, CM, 10.0 * FOOT),
        ];
        for (u, mark, v) in cases {
            let shown = len_text_prec(v, u, mark, 0, 16);
            assert_eq!(len_step(&shown, &shown, v, u, 0.0, 100.0, mark), LenStep::Keep);
            // surrounding blanks are not an edit either
            let padded = format!(" {shown} ");
            assert_eq!(len_step(&padded, &shown, v, u, 0.0, 100.0, mark), LenStep::Keep);
        }
        let shown = len_text_prec(0.277059, Units::Metric, PT, 0, 16);
        match len_step("300", &shown, 0.277059, Units::Metric, 0.0, 100.0, PT) {
            LenStep::Set(n) => close(n, 0.3),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn refused_length_text_is_not_a_commit() {
        let shown = len_text_prec(0.277059, Units::Metric, CM, 0, 16);
        assert!(matches!(
            len_step("abc", &shown, 0.277059, Units::Metric, 0.0, 100.0, CM),
            LenStep::Refuse(_)
        ));
        assert_eq!(
            len_step("1,5", &len_text_prec(1.0, Units::Metric, PT, 0, 16), 1.0, Units::Metric, 0.0, 100.0, PT),
            LenStep::Refuse(InputError::CommaDecimal)
        );
    }

    #[test]
    fn length_field_renders_untouched_without_writing_in_both_languages() {
        for ru in [false, true] {
            for u in [Units::Metric, Units::Imperial] {
                let ctx = font_ctx();
                let mut v = 0.277059;
                let mut any = false;
                frames(&ctx, |ui| {
                    props(ui, "one", |ui| {
                        any |= kv_field_lang(ui, egui::Id::new("one"), "len", &mut v, NumKind::Len(u), 0.0, 9.0, "mm", ru);
                    });
                });
                assert!(!any, "idle frames write nothing (ru {ru}, {u:?})");
                assert_eq!(v.to_bits(), 0.277059f64.to_bits());
            }
        }
    }

    #[test]
    fn properties_callers_have_no_raw_drag_value() {
        let files = [
            ("geom_props", include_str!("geom_props.rs")),
            ("struct_props", include_str!("struct_props.rs")),
            ("elem/rebar", include_str!("elem/rebar.rs")),
            ("elem/roof", include_str!("elem/roof.rs")),
            ("elem/topo_fam", include_str!("elem/topo_fam.rs")),
            ("data_ui", include_str!("data_ui.rs")),
            ("shell/panels", include_str!("shell/panels.rs")),
            ("cw_props", include_str!("cw_props.rs")),
        ];
        for (name, src) in files {
            assert!(!src.contains("kv_drag"), "{name}: kv_drag");
            assert!(!src.contains("len_drag"), "{name}: len_drag");
            assert!(!src.contains("ComboBox"), "{name}: ComboBox");
        }
        for (name, src) in &files[..7] {
            assert!(!src.contains("DragValue"), "{name}: DragValue");
        }
        // split needle: this line itself must not match
        let literal = format!("[VAL_W, {}]", "22.0");
        assert!(!include_str!("ui_kit.rs").contains(&literal));
    }

    /// egui gives a visible link with selectable text the role of a plain label, so screen
    /// readers and the QA probe lose it: every link goes through `ui_kit::link` or `hyperlink_to`.
    #[test]
    fn every_link_in_the_app_goes_through_the_kit() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        // split needles: this test must not match itself
        let raw = [format!("{}.link(", "ui"), format!("{}link(", "."), format!("{}", ".hyperlink"), format!("Link{}new(", "::"), format!("Hyper{}", "link::")];
        let (plain, any_recv, hyper, widget, hyper_w) = (&raw[0], &raw[1], &raw[2], &raw[3], &raw[4]);
        let mut files = vec![];
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        let mut bad = vec![];
        for f in files.iter().filter(|f| !f.ends_with("ui_kit.rs")) {
            let text = std::fs::read_to_string(f).unwrap();
            for (i, line) in text.lines().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                // `ui`, `ui2`, `inner_ui`: a Ui receiver; `model.link(id)` is not one
                let ui_recv = code.match_indices(any_recv.as_str()).any(|(at, _)| {
                    code[..at].rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().is_some_and(|r| r == "ui" || r.starts_with("ui") && r[2..].chars().all(|c| c.is_ascii_digit() || c == '_') || r.ends_with("_ui"))
                });
                if code.contains(plain.as_str()) || ui_recv || code.contains(hyper.as_str()) || code.contains(widget.as_str()) || code.contains(hyper_w.as_str()) {
                    bad.push(format!("{}:{}: {}", f.strip_prefix(env!("CARGO_MANIFEST_DIR")).unwrap().display(), i + 1, code));
                }
            }
        }
        assert!(bad.is_empty(), "use crate::ui_kit::link / hyperlink_to instead:\n{}", bad.join("\n"));
    }
}

#[cfg(test)]
mod lazy_row_tests {
    #[test]
    fn rows_out_of_view_are_not_laid_out() {
        let ctx = ddc_ui::theme::headless_ctx();
        let drawn = std::cell::Cell::new(0);
        for _ in 0..3 {
            drawn.set(0);
            let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for i in 0..1000 {
                            super::lazy_row(ui, egui::Id::new(("row", i)), |ui| {
                                drawn.set(drawn.get() + 1);
                                ui.label(format!("row {i}"));
                            });
                        }
                    });
                });
            });
        }
        assert!(drawn.get() > 0 && drawn.get() < 60, "{} rows laid out", drawn.get());
    }
}

#[cfg(test)]
mod page_link_tests {
    #[test]
    fn a_page_visits_a_link_in_a_new_tab() {
        crate::web_files::play(true);
        let ctx = egui::Context::default();
        let out = ctx.run(egui::RawInput::default(), |c| super::visit(c, "https://example.org/"));
        crate::web_files::play(false);
        let said = out.platform_output.commands;
        assert!(matches!(&said[..], [egui::OutputCommand::OpenUrl(u)] if u.new_tab), "{said:?}");
    }
}
