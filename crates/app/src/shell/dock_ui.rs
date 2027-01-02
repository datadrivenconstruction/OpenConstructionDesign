// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Collapsible side docks: a thin rail when folded, by the user or for lack of room; widths
//! and folded state live in prefs. A click on an automatic rail opens the panel just for now.
use super::dock_place::{self, panel_id, rail_side, Spot, Which};
use super::{fold, EditorApp};
use crate::ui_kit::{self, Tokens};
use ddc_ui::notify::Level;
use egui::{self, panel::Side};

pub const RAIL_W: f32 = fold::RAIL_W;
/// Default browser width: its captions fit, and with `PROPS_W` the canvas keeps over half of a
/// 1920 x 1080 window.
pub const BROWSER_W: f32 = 268.0;
pub const BROWSER_MIN_W: f32 = 240.0;
pub const PANEL_HEAD_H: f32 = 40.0;

/// A side panel's header: a fixed 40 px row so both docks share one baseline.
pub fn head<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let size = egui::vec2(ui.available_width(), PANEL_HEAD_H);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), add)
        .inner
}

#[derive(Default)]
pub struct DockUi {
    pub(super) peek_browser: bool,
    peek_props: bool,
    /// The running tool takes a family: Properties, with the picker, stand open whatever their
    /// setting says. The scope it was opened for; closing the panel lasts until the next tool.
    pub(super) family_tool: Option<crate::fam_pick::Scope>,
    pub(super) family_open: bool,
    /// Drawn expanded in the last frame (not folded, not on a rail, not unplaced).
    shown_browser: bool,
    shown_props: bool,
    /// Folded to a rail for lack of room in the last frame; a new fold drops a peek.
    auto_browser: bool,
    auto_props: bool,
    /// Narrow window, default layout (`fold::Shown`).
    pub(super) browser_compact: bool,
    pub(super) props_compact: bool,
    /// The browser of this frame is drawn over the canvas.
    pub(super) browser_over: bool,
    /// Rectangles of the panels floating over the canvas in the last frame: browser, properties.
    pub(super) floats: [Option<egui::Rect>; 2],
    /// The canvas part the floats leave free in the last settled frame.
    pub(super) last_vis: Option<egui::Rect>,
    /// Properties of a layout without a dock for them were closed for this selection.
    pub(super) focus_closed: Option<Vec<crate::editor::Sel>>,
    pub browser_drag: DragSize,
    pub props_drag: DragSize,
    pub browser_h: DragSize,
    pub props_h: DragSize,
    pub table_drag: DragSize,
}

/// A panel size worth saving is one the user dragged: a small window or a scale change also
/// squeezes panels, and that must not overwrite the saved size.
#[derive(Default)]
pub struct DragSize {
    last: f32,
    moved: bool,
}

impl DockUi {
    /// Panes drawn expanded since the last call; read once per frame by the F6 cycle.
    pub fn take_shown(&mut self) -> (bool, bool) {
        (
            std::mem::take(&mut self.shown_browser),
            std::mem::take(&mut self.shown_props),
        )
    }

    /// Rails opened over their auto fold: (browser, properties).
    pub fn peeks(&self) -> (bool, bool) {
        (self.peek_browser, self.peek_props)
    }
}

impl DockUi {
    /// egui remembers the panel's width: it is dropped when the default changes with the window.
    pub(super) fn set_props_compact(&mut self, ctx: &egui::Context, on: bool) {
        if self.props_compact != on {
            self.props_compact = on;
            ctx.memory_mut(|m| m.data.remove::<egui::panel::PanelState>(egui::Id::new("ddc-props")));
        }
    }
}

impl DragSize {
    /// Per frame. `Some` once, on release, after the size changed under a held pointer.
    pub fn update(&mut self, size: f32, held: bool) -> Option<f32> {
        let changed = self.last > 0.0 && (size - self.last).abs() > 0.5;
        self.last = size;
        if held {
            self.moved |= changed;
            return None;
        }
        std::mem::take(&mut self.moved).then_some(size)
    }
}

/// The panel is drawn in full: not folded by the user, and either has room or was asked for.
pub fn expanded(user_open: bool, auto_rail: bool, peek: bool) -> bool {
    user_open && (!auto_rail || peek)
}

/// One side dock as the rail and the motion see it.
struct Dock<'a> {
    rail_id: &'static str,
    side: Side,
    icon: &'static str,
    title: &'a str,
    tip: &'a str,
    keys: &'a str,
}

/// The folded dock: a rail with its icon and title that opens it on a click or a rest.
fn rail(ctx: &egui::Context, app: &mut EditorApp, d: &Dock<'_>, hold: Hold) -> bool {
    let s = &mut app.sh;
    let th = &s.theme;
    let icons = &mut s.icons;
    let mut out = fold::RailOut::default();
    let edge = match d.side {
        Side::Left => fold::Edge::Left,
        Side::Right => fold::Edge::Right,
    };
    let holds = &mut app.chrome.fold;
    let h = match hold {
        Hold::Browser => &mut holds.hold_browser,
        Hold::Props => &mut holds.hold_props,
    };
    egui::SidePanel::new(d.side, egui::Id::new(d.rail_id))
        .resizable(false)
        .exact_width(RAIL_W)
        .frame(egui::Frame::new().fill(th.c("bg.panel")))
        .show(ctx, |ui| {
            let text = fold::RailText {
                panel: match hold {
                    Hold::Browser => "browser",
                    Hold::Props => "props",
                },
                icon: d.icon,
                title: d.title,
                tip: d.tip,
                keys: d.keys,
            };
            let id = egui::Id::new(d.rail_id).with("button");
            out = fold::rail(ui, ui.max_rect(), id, th, icons, &text, edge, h);
        });
    out.clicked || out.held
}

#[derive(Clone, Copy)]
enum Hold {
    Browser,
    Props,
}

/// While a dock folds or unfolds: an empty panel moving between the rail and its width.
fn slide(ctx: &egui::Context, app: &EditorApp, id: &str, side: Side, w: f32, k: f32) {
    let w = RAIL_W + (w - RAIL_W) * k;
    egui::SidePanel::new(side, egui::Id::new(id).with("slide"))
        .resizable(false)
        .exact_width(w)
        .frame(egui::Frame::new().fill(app.sh.theme.c("bg.panel")))
        .show(ctx, |_| {});
}

/// The inner edge of the dock drawn as `id`: a double-click there folds it.
fn edge_double_clicked(ctx: &egui::Context, id: &str, side: Side) -> bool {
    let Some(r) = egui::panel::PanelState::load(ctx, egui::Id::new(id)).map(|s| s.rect) else {
        return false;
    };
    let x = match side {
        Side::Left => r.right(),
        Side::Right => r.left(),
    };
    fold::splitter_double_click(ctx, x, r.y_range())
}

impl EditorApp {
    /// How open the dock `id` is drawn: 0 a rail, 1 full, between while it moves.
    fn dock_motion(&self, ctx: &egui::Context, id: &str, open: bool) -> f32 {
        let calm = fold::calm(&self.sh.theme, ctx);
        fold::anim(ctx, egui::Id::new(id).with("fold"), open, calm)
    }

    pub(super) fn dock_browser(&mut self, ctx: &egui::Context, auto_rail: bool) {
        let place = self.place(Which::Browser);
        // lack of width folds a side dock; a panel at the bottom or afloat takes none
        let auto_rail = auto_rail && place.spot.sided();
        if auto_rail && !self.chrome.dock.auto_browser {
            self.chrome.dock.peek_browser = false;
        }
        self.chrome.dock.auto_browser = auto_rail;
        let open = self.prefs.browser_open;
        let full = expanded(open, auto_rail, self.chrome.dock.peek_browser);
        let side = rail_side(Which::Browser, place.spot);
        let over = full && auto_rail && self.chrome.dock.browser_compact;
        let k = if place.spot.sided() { self.dock_motion(ctx, "ddc-browser", full && !over) } else { f32::from(u8::from(full)) };
        if full && !over && k >= 1.0 {
            self.chrome.dock.shown_browser = true;
            self.browser(ctx);
            if place.spot.sided() && edge_double_clicked(ctx, &panel_id(Which::Browser, place.spot), side) {
                self.fold_browser();
            }
            return;
        }
        if k > 0.0 && !over {
            slide(ctx, self, "ddc-browser", side, self.prefs.browser_width, k);
            return;
        }
        let (title, tip) = (self.sh.cat.t("browser.title"), self.sh.cat.t("dock.show_browser"));
        let keys = self.fold_keys(fold::CMD_BROWSER);
        let d = Dock {
            rail_id: "ddc-rail-browser",
            side,
            icon: "layers",
            title: &title,
            tip: &tip,
            keys: &keys,
        };
        if rail(ctx, self, &d, Hold::Browser) {
            self.prefs.browser_open = true;
            self.chrome.dock.peek_browser = auto_rail;
            self.prefs.save();
        }
        if over {
            self.chrome.dock.shown_browser = true;
            self.chrome.dock.browser_over = true;
            self.browser(ctx);
        }
    }

    pub(super) fn fold_browser(&mut self) {
        self.prefs.browser_open = false;
        self.chrome.dock.peek_browser = false;
        self.prefs.save();
    }

    /// Width Properties are drawn at, and the least they can be dragged to.
    fn props_w(&self) -> (f32, f32) {
        if self.chrome.dock.props_compact {
            (fold::PROPS_COMPACT_W, fold::PROPS_COMPACT_W)
        } else {
            (self.prefs.props_width, self.prefs.props_min_w())
        }
    }

    pub(super) fn dock_props(&mut self, ctx: &egui::Context, t: &Tokens, auto_rail: bool) {
        let place = self.place(Which::Props);
        let auto_rail = auto_rail && place.spot.sided();
        if auto_rail && !self.chrome.dock.auto_props {
            self.chrome.dock.peek_props = false;
        }
        self.chrome.dock.auto_props = auto_rail;
        let open = self.prefs.props_open;
        let full = self.chrome.dock.family_open || expanded(open, auto_rail, self.chrome.dock.peek_props);
        let side = rail_side(Which::Props, place.spot);
        let k = if place.spot.sided() { self.dock_motion(ctx, "ddc-props", full) } else { f32::from(u8::from(full)) };
        if k > 0.0 && (k < 1.0 || !full) {
            slide(ctx, self, "ddc-props", side, self.props_w().0, k);
            return;
        }
        if full {
            self.chrome.dock.shown_props = true;
            let (width, min) = self.props_w();
            let held = ctx.input(|i| i.pointer.any_down());
            let max = fold::dock_max(fold::PANEL_MAX_W, min, ctx.screen_rect().width());
            let frame = egui::Frame::new().fill(t.panel).inner_margin(egui::Margin::same(ddc_ui::theme::space::MD as i8));
            let title = self.sh.cat.t(if self.erp_page.shown { "erp_panel.title" } else { "props.title" });
            let body = |ui: &mut egui::Ui| {
                let first = super::pane_focus::tabbed_in(ui.ctx(), super::pane_focus::Pane::Props);
                super::pane_focus::anchor(ui, super::pane_focus::Pane::Props);
                ddc_ui::help_ctx::tag(ui.ctx(), ui.max_rect(), "panel.properties");
                ui_kit::with_hint_strip(ui, |ui| {
                    let searched = !self.erp_page.shown && !self.ed.selection.is_empty();
                    let full = ui.available_width();
                    let scrolled = ui_kit::props_scrolled(ui);
                    let out = egui::ScrollArea::vertical()
                        .id_salt("ddc-props.scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui_kit::props_gutter(ui, full, scrolled);
                            if searched {
                                ui_kit::find::want_slot(ui.ctx(), first);
                                let pins = self.prefs.props_pins.clone();
                                let new = ui_kit::pins::pinning(ui, &pins, |ui| {
                                    ui_kit::find::finding(ui, |ui| self.props_or_erp(ui, t));
                                });
                                if let Some(pins) = new {
                                    self.prefs.props_pins = pins;
                                    self.prefs.save();
                                }
                            } else {
                                self.props_or_erp(ui, t);
                            }
                            ui_kit::props_gutter_end(ui);
                        });
                    ui_kit::mark_scroll(ui, &out);
                    ui_kit::set_props_scrolled(ui, out.content_size.y > out.inner_rect.height() + 0.5);
                });
            };
            match place.spot {
                Spot::Right if Which::Props.default_spot() == Spot::Right => {
                    let w = ui_kit::side_panel_from(ctx, t, min, width, body);
                    if let Some(w) = self.chrome.dock.props_drag.update(w, held) {
                        self.prefs.props_width = w;
                        self.prefs.props_own = true;
                        self.prefs.save();
                    }
                }
                Spot::Left | Spot::Right => {
                    let r = dock_place::dock_panel(ctx, Which::Props, place, (width, min, max), frame, body);
                    if let Some(w) = self.chrome.dock.props_drag.update(r.width(), held) {
                        self.prefs.props_width = w;
                        self.prefs.props_own = true;
                        self.prefs.save();
                    }
                }
                Spot::Bottom => {
                    let r = dock_place::dock_panel(ctx, Which::Props, place, (width, min, max), frame, body);
                    if let Some(h) = self.chrome.dock.props_h.update(r.height(), held) {
                        self.prefs.props_place = dock_place::Where { height: h, ..place }.text();
                        self.prefs.save();
                    }
                }
                Spot::Float => {
                    let mut open = true;
                    let r = dock_place::dock_float(ctx, Which::Props, &title, width, &mut open, body);
                    self.note_float(Which::Props, r);
                    if !open {
                        self.fold_props();
                    }
                }
            }
            if place.spot.sided() && edge_double_clicked(ctx, &panel_id(Which::Props, place.spot), side) {
                self.fold_props();
            }
            return;
        }
        let name = if self.erp_page.shown { "erp_panel.title" } else { "props.title" };
        let (title, tip) = (self.sh.cat.t(name), self.sh.cat.t("dock.show_props"));
        let keys = self.fold_keys(fold::CMD_PROPS);
        let d = Dock {
            rail_id: "ddc-rail-props",
            side,
            icon: "params",
            title: &title,
            tip: &tip,
            keys: &keys,
        };
        if rail(ctx, self, &d, Hold::Props) {
            self.prefs.props_open = true;
            self.chrome.dock.peek_props = auto_rail;
            self.prefs.save();
        }
    }

    /// The right dock's page: Properties, or the ERP page when it was asked for.
    pub(super) fn props_or_erp(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        if self.erp_page.shown {
            crate::erp_panel::page::draw(self, ui);
        } else {
            self.props(ui, t);
        }
    }

    /// The right dock is drawn in full, not as a rail.
    pub(crate) fn props_expanded(&self) -> bool {
        let d = &self.chrome.dock;
        !self.chrome_clean() && (d.family_open || expanded(self.prefs.props_open, d.auto_props, d.peek_props))
    }

    /// Unfolds the right dock, also from a rail or the clean screen.
    pub(crate) fn unfold_props(&mut self) {
        self.wake();
        self.chrome.dock.peek_props = true;
        if !self.prefs.props_open {
            self.prefs.props_open = true;
            self.prefs.save();
        }
    }

    pub(crate) fn fold_props(&mut self) {
        self.prefs.props_open = false;
        self.chrome.dock.peek_props = false;
        self.chrome.dock.family_open = false;
        self.prefs.save();
    }

    /// Back to default sizes; egui's own panel state goes too, or the old width would win.
    pub(super) fn panels_reset(&mut self, ctx: &egui::Context) {
        let was = self.prefs.clone();
        let p = &mut self.prefs;
        p.browser_open = true;
        p.props_open = true;
        p.browser_width = BROWSER_W;
        p.props_width = ui_kit::PROPS_W;
        (p.compact_default, p.browser_own, p.props_own) = (true, false, false);
        p.table_height = 0.0;
        p.browser_place.clear();
        p.props_place.clear();
        p.ribbon_collapsed = false;
        p.fold = Default::default();
        p.save();
        if self.prefs == was {
            let msg = self.sh.cat.t("cmd_buttons.look.same");
            self.sh.toasts.push(ddc_ui::notify::Level::Info, msg, None);
        }
        self.sh.ribbon.collapsed = false;
        self.sh.ribbon.peek = false;
        self.chrome.fold = Default::default();
        self.chrome.dock = DockUi::default();
        self.places_reset(ctx);
        ctx.memory_mut(|m| {
            for which in [Which::Browser, Which::Props] {
                for spot in Spot::ALL {
                    m.data.remove::<egui::panel::PanelState>(egui::Id::new(panel_id(which, spot)));
                }
            }
            m.data.remove::<egui::panel::PanelState>(
                ddc_ui::workspace::PanelId::DataTable.egui_id().into(),
            );
        });
    }
}

/// Nothing [`EditorApp::panels_reset`] puts back was changed.
fn panels_as_new(app: &EditorApp) -> bool {
    let (p, f, d) = (&app.prefs, &app.chrome.fold, &app.chrome.dock);
    let kept = p.browser_open && p.props_open && p.compact_default && !p.browser_own && !p.props_own;
    let sizes = (p.browser_width, p.props_width, p.table_height) == (BROWSER_W, ui_kit::PROPS_W, 0.0);
    let docked = p.browser_place.is_empty() && p.props_place.is_empty();
    let folds = !p.ribbon_collapsed && p.fold == fold::FoldPrefs::default() && !f.clean && !f.reveal;
    kept && sizes && docked && folds && d.peeks() == (false, false)
}

/// A dock's key: a full dock folds; a rail, folded by the person or for lack of room, opens;
/// on the clean screen the chrome comes back with this dock open.
fn toggle(open: bool, auto: bool, peek: bool, woke: bool) -> (bool, bool) {
    let full = expanded(open, auto, peek);
    if full && !woke {
        (false, false)
    } else {
        (true, true)
    }
}

fn h_browser(app: &mut EditorApp) {
    let woke = app.wake();
    let d = &mut app.chrome.dock;
    (app.prefs.browser_open, d.peek_browser) =
        toggle(app.prefs.browser_open, d.auto_browser, d.peek_browser, woke);
    app.prefs.save();
}

fn h_props(app: &mut EditorApp) {
    let woke = app.wake();
    let d = &mut app.chrome.dock;
    // shown for the tool only: the key closes it and leaves the setting alone
    if std::mem::take(&mut d.family_open) && !woke && !expanded(app.prefs.props_open, d.auto_props, d.peek_props) {
        return;
    }
    (app.prefs.props_open, d.peek_props) =
        toggle(app.prefs.props_open, d.auto_props, d.peek_props, woke);
    app.prefs.save();
}

/// Opens or reveals Properties wherever they stand; an open panel stays as it is.
fn h_props_show(app: &mut EditorApp) {
    if !app.props_expanded() {
        app.unfold_props();
    }
}

fn h_reset(app: &mut EditorApp) {
    if panels_as_new(app) {
        app.say_outcome("ui.panels.reset", "off_why.done");
    }
    app.chrome.settings.reset_panels = true;
}

fn h_start(app: &mut EditorApp) {
    app.open_start();
}

/// Ctrl+=/ Ctrl+-: the interface scale goes through the saved setting, never around it.
fn scale_by(app: &mut EditorApp, up: bool) {
    let s = super::settings_win::step_scale(app.prefs.ui_scale, up);
    app.prefs.ui_scale = s;
    app.sh.theme.set_scale(s);
    app.prefs.save();
    let pct = format!("{:.0}", s * 100.0);
    crate::quick::toast(app, ddc_ui::notify::Level::Info, "ui.scale.set", &[("pct", &pct)]);
}

fn h_scale_up(app: &mut EditorApp) {
    scale_by(app, true);
}

fn h_scale_down(app: &mut EditorApp) {
    scale_by(app, false);
}

/// F11: the frame loop sends the viewport command when `full` differs from `full_sent`.
fn h_maximize(app: &mut EditorApp) {
    app.chrome.full = !app.chrome.full;
}

fn h_issues(app: &mut EditorApp) {
    app.warnings_open = !app.warnings_open;
}

/// Table, schedule: the data layout shows the table beside the model; `ui.layout.back` returns.
/// Pressed again while the table is shown, it hides the table.
fn h_data_layout(app: &mut EditorApp) {
    if hide_shown_table(app) {
        return;
    }
    app.set_layout("data");
    // the button opened a table: say that, with the same way back, not which layout it picked
    let text = app.sh.cat.t("cmd_buttons.table.opened");
    for t in &mut app.sh.toasts.live {
        if t.command.as_deref() == Some(super::chrome::LAYOUT_BACK) {
            t.text = text.clone();
        }
    }
}

/// The table is on screen: it goes, with a word on how it comes back. False when it was hidden.
fn hide_shown_table(app: &mut EditorApp) -> bool {
    if !app.table_shown() {
        return false;
    }
    app.close_table();
    let text = app.sh.cat.t("ux_layout.table_hidden");
    match app.sh.toasts.live.iter_mut().find(|t| t.command.as_deref() == Some(super::chrome::LAYOUT_BACK)) {
        Some(t) => t.text = text,
        None => app.sh.toasts.push(Level::Info, text, None),
    }
    true
}

/// «Close table» (Window menu, palette): the table goes; with none open, it says so.
fn h_close_table(app: &mut EditorApp) {
    if !hide_shown_table(app) {
        let text = app.sh.cat.t("ux_layout.no_table");
        app.sh.toasts.push(Level::Info, text, None);
    }
}

fn shows_table(w: &ddc_ui::workspace::Workspace) -> bool {
    use ddc_ui::workspace::{PanelId, Side as WSide, ViewArrangement};
    w.docks.iter().any(|d| d.panel == PanelId::DataTable && d.side != WSide::Hidden)
        || matches!(w.views, ViewArrangement::ModelTable { .. })
}

impl EditorApp {
    /// The schedule table is on screen: a dock of the layout or the model + table arrangement.
    pub(crate) fn table_shown(&self) -> bool {
        shows_table(&self.workspace())
    }

    /// Hides the table: back to the layout before it, or the classic one when that one shows
    /// the table too. The table's height stays saved for the next time.
    pub(crate) fn close_table(&mut self) {
        let back = self
            .layout_prev
            .clone()
            .filter(|p| p != &self.layout)
            .filter(|p| {
                let w = self.layouts.iter().find(|w| &w.id == p).cloned();
                w.or_else(|| ddc_ui::workspace::preset(p)).is_some_and(|w| !shows_table(&w))
            })
            .unwrap_or_else(|| "classic".to_string());
        self.set_layout(&back);
    }

    /// No tool, selection, menu or cell edit that Esc has to end first. A window is not asked
    /// about here: it holds the keys (`canvas_owns_keys`) or, a floating panel too, is left alone.
    pub(super) fn nothing_runs(&self, ctx: &egui::Context) -> bool {
        self.table_shown()
            && !egui::Popup::is_any_open(ctx)
            && self.seq_ready()
            && self.active_command().is_none()
            && self.ed.selection.is_empty()
            && self.ed.chain().is_empty()
            && !self.table.editing()
    }

    /// Esc with nothing else to stop (no tool, selection, menu, dialog or typing) closes the
    /// table and returns to the view before it.
    pub(super) fn table_esc(&mut self, ctx: &egui::Context) {
        if !self.table_shown()
            || self.chrome.fold.clean
            || crate::shell::pane_focus::keys_taken(ctx)
            || !ui_kit::canvas_owns_keys(ctx)
            || !self.nothing_runs(ctx)
        {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) && !self.table.clear_marked() {
            hide_shown_table(self);
        }
    }

    /// Shows the table if it is hidden.
    pub(super) fn open_table(&mut self) {
        if !self.table_shown() {
            self.set_layout("data");
        }
    }

    /// Selects `sel` and frames it in the view; rows without an element select nothing.
    pub(crate) fn show_rows(&mut self, sel: Vec<crate::editor::Sel>) {
        if sel.is_empty() || self.refuse_row_while_drawing() {
            return;
        }
        // a row of another level: the plan goes there first
        let level = self.table.table.as_ref().and_then(|tb| {
            tb.rows.iter().find(|r| r.sel == sel.first().copied()).and_then(|r| tb.levels.get(&r.id).copied())
        });
        if let Some(l) = level {
            self.ed.set_level(l);
        }
        self.ed.selection = sel;
        self.note_picked();
        self.run("view.zoom_sel");
    }

    /// A click on schedule rows selects their elements. When all stand on one other level, that
    /// level opens first, so the selection can be seen.
    pub(crate) fn select_rows(&mut self, sel: Vec<crate::editor::Sel>) {
        if self.refuse_row_while_drawing() {
            return;
        }
        let level = self.table.table.as_ref().and_then(|tb| {
            let at: std::collections::HashMap<_, _> =
                tb.rows.iter().filter_map(|r| Some((r.sel?, *tb.levels.get(&r.id)?))).collect();
            let l = *at.get(sel.first()?)?;
            sel.iter().all(|s| at.get(s) == Some(&l)).then_some(l)
        });
        if let Some(l) = level {
            self.ed.set_level(l);
        }
        self.ed.selection = sel;
        self.note_picked();
    }

    /// While something is being drawn a row selects nothing, and says why.
    fn refuse_row_while_drawing(&mut self) -> bool {
        let busy = self.ed.draft_begun();
        if busy {
            self.sh.toasts.push(Level::Info, crate::tr("off_why.step", &[]), None);
        }
        busy
    }

    /// The selection just made from a row: once the view has been drawn for it, say what is hidden.
    pub(crate) fn note_picked(&mut self) {
        self.table.picked = Some((self.ed.selection.clone(), 1));
    }

    /// Runs every frame. A hidden element stays selected; the message says by what it is hidden
    /// and offers to show it where that can be done.
    pub(crate) fn pump_picked(&mut self) {
        match self.table.picked.take() {
            Some((sel, 0)) => {
                let why = sel.iter().find_map(|s| self.plan.b.vis.hidden_why(&self.ed, *s, self.view3d));
                let Some((key, show)) = why.filter(|_| sel == self.ed.selection) else { return };
                let mut text = crate::tr(key, &[]);
                if key != "iso.hide" {
                    text = format!("{}: {text}", crate::tr("fe.vis.hidden", &[]));
                }
                match show {
                    Some(cmd) => self.sh.toasts.push_cmd(Level::Info, text, crate::tr("where.show", &[]), cmd),
                    None => self.sh.toasts.push(Level::Info, text, None),
                }
            }
            Some((sel, wait)) => self.table.picked = Some((sel, wait - 1)),
            None => {}
        }
    }

    /// Opens schedule view `key`: one category in the table as the view lays it out, several
    /// (or formula columns) in the project schedules window.
    pub(crate) fn open_schedule_view(&mut self, key: &str) {
        use crate::schedule::views;
        let Some(def) = views::find(&self.ed, key) else {
            crate::quick::toast(self, Level::Warning, "schv.gone", &[]);
            return;
        };
        match views::preset_of_def(&def) {
            Some(p) => {
                self.table.lang = self.sh.cat.lang;
                for k in self.table.apply_preset(&self.ed, &p) {
                    crate::quick::toast(self, Level::Warning, "schm.filter_lost", &[("k", &k)]);
                }
                self.table.open_view = Some((views::key(&def), p.cat));
                self.open_table();
            }
            None => crate::schedule::multi_ui::open_at(key),
        }
    }

    /// The table's current tab as a new schedule view of the project, opened at once.
    pub(crate) fn save_table_view(&mut self) {
        use crate::schedule::views;
        self.table.lang = self.sh.cat.lang;
        self.table.sync(&self.ed);
        let name = views::default_name(self.table.cat, self.sh.cat.lang);
        let Some(def) = self.table.tab_def(&name) else {
            crate::quick::toast(self, Level::Warning, "sched_toolbar.need_table", &[]);
            return;
        };
        match views::create(&mut self.ed, def) {
            Ok(d) => {
                self.table.open_view = Some((views::key(&d), self.table.cat));
                crate::quick::toast(self, Level::Info, "schv.saved", &[("name", &d.name)]);
            }
            Err(e) => crate::quick::toast(self, Level::Warning, "schv.not_saved", &[("e", &e)]),
        }
    }

    /// A new schedule of `cat` with all its columns, opened in the table.
    pub(crate) fn new_schedule(&mut self, cat: crate::schedule::Cat) {
        use crate::schedule::{ui::preset::Preset, views};
        let lang = self.sh.cat.lang;
        let p = Preset { cat, columns: vec![], group: vec![], sort: None, filters: vec![], subtotals: false, scope: Default::default(), format: vec![] };
        let def = views::def_of_preset(&p, &crate::schedule::build_in(&self.ed, cat, lang), &views::default_name(cat, lang));
        match views::create(&mut self.ed, def) {
            Ok(d) => {
                self.open_schedule_view(&views::key(&d));
                crate::quick::toast(self, Level::Info, "schv.saved", &[("name", &d.name)]);
            }
            Err(e) => crate::quick::toast(self, Level::Warning, "schv.not_saved", &[("e", &e)]),
        }
    }

    /// A laid-out schedule (the assistant's card) as a view of the project, opened in the table.
    /// The same layout opened again is the same view, not a second one.
    pub(crate) fn open_preset_view(&mut self, p: &crate::schedule::ui::preset::Preset, name: &str) {
        use crate::schedule::views;
        let tb = crate::schedule::build_in(&self.ed, p.cat, self.sh.cat.lang);
        let def = views::def_of_preset(p, &tb, name);
        let same = views::list(&self.ed).into_iter().find(|d| !differs(&def, &views::plain(d, &tb)));
        let made = match same {
            Some(d) => Ok(d),
            None => views::create(&mut self.ed, def),
        };
        match made {
            Ok(d) => {
                let k = views::key(&d);
                self.open_schedule_view(&k);
                crate::quick::toast(self, Level::Info, "schv.saved", &[("name", &d.name)]);
            }
            Err(e) => crate::quick::toast(self, Level::Warning, "schv.not_saved", &[("e", &e)]),
        }
    }

    /// `sched-demo save|show|changed|sheet|browser|colours|colours-form` for pictures: the walls
    /// tab stored as a view and opened; then two walls selected, the sort changed, the view placed
    /// on a new sheet, a rooms view saved too and the table closed so the browser lists both, or
    /// colour rules in the table (`-form`: in the project schedules window).
    pub(crate) fn sched_demo(&mut self, what: &str) -> Result<(), String> {
        use crate::schedule::{views, Cat};
        if views::list(&self.ed).is_empty() {
            self.table.cat = Cat::Walls;
            self.save_table_view();
        }
        let k = views::key(views::list(&self.ed).first().ok_or("no schedule view")?);
        self.open_schedule_view(&k);
        match what {
            "save" => {}
            "show" => {
                self.ed.selection = self.ed.walls.iter().take(2).map(|w| crate::editor::Sel::Wall(w.id)).collect();
            }
            "changed" => {
                let d = views::find(&self.ed, &k).ok_or("no schedule view")?;
                let mut p = views::preset_of_def(&d).ok_or("not a table view")?;
                p.sort = Some(("len".into(), false));
                self.table.apply_preset(&self.ed, &p);
            }
            "sheet" => {
                let name = crate::tr("schv.browser", &[]);
                let s = ddc_model::SheetDef::new("A-601", &name);
                let id = self.ed.model.add_sheet(&s).map_err(|e| e.to_string())?;
                self.ed.reload().map_err(|e| e.to_string())?;
                crate::sheet_view::place(&mut self.ed, id, &crate::sheet_view::Payload::Schedule(k), (40.0, 250.0), 0.0)?;
                crate::sheet_view::open(id);
            }
            "browser" => {
                // a second view, then the table closes: the browser lists both
                self.table.cat = Cat::Rooms;
                self.save_table_view();
                self.close_table();
            }
            "colours" | "colours-form" => {
                let mut d = views::find(&self.ed, &k).ok_or("no schedule view")?;
                d.format = crate::schedule::paint::from_json(&serde_json::json!([
                    { "col": "len", "when": "<4000", "color": "orange" },
                    { "col": "len", "when": "4000..8000", "color": "green", "row": true },
                    { "col": "type", "when": "empty", "color": "red" },
                    { "col": "len", "when": ">8000", "color": "pink" },
                ]))?;
                let (k, _) = views::update(&mut self.ed, &k, &d)?;
                self.open_schedule_view(&k);
                if what == "colours-form" {
                    crate::schedule::multi_ui::open_at(&k);
                }
            }
            _ => return Err("sched-demo save|show|changed|sheet|browser|colours|colours-form".into()),
        }
        Ok(())
    }

    /// Writes the table's tab into the open view `key`.
    pub(crate) fn update_table_view(&mut self, key: &str) {
        use crate::schedule::views;
        let Some(def) = self.table.tab_def("") else { return };
        match views::update(&mut self.ed, key, &def) {
            Ok((k, _)) => {
                let name = views::title(&self.ed, &k).unwrap_or_default();
                self.table.open_view = Some((k, self.table.cat));
                crate::quick::toast(self, Level::Info, "schv.updated", &[("name", &name)]);
            }
            Err(e) => {
                self.table.open_view = None;
                crate::quick::toast(self, Level::Warning, "schv.not_saved", &[("e", &e)]);
            }
        }
    }

    /// Deletes view `key` with its placements on sheets (one undo step).
    pub(crate) fn delete_schedule_view(&mut self, key: &str) {
        match crate::schedule::views::remove(&mut self.ed, key) {
            Ok(name) => {
                if self.table.open_view.as_ref().is_some_and(|v| v.0 == key) {
                    self.table.open_view = None;
                }
                crate::quick::toast(self, Level::Info, "schv.removed", &[("name", &name)]);
            }
            Err(e) => crate::quick::toast(self, Level::Warning, "schv.not_saved", &[("e", &e)]),
        }
    }

    /// Name and changed flag of the view open in the table, for its bar; a deleted or undone
    /// view closes.
    pub(crate) fn table_view_head(&mut self) {
        use crate::schedule::views;
        let Some((key, _)) = self.table.open_view.clone() else {
            self.table.view_head = None;
            return;
        };
        let Some(stored) = views::find(&self.ed, &key) else {
            self.table.open_view = None;
            self.table.view_head = None;
            return;
        };
        let changed = self.table.tab_differs(&stored);
        self.table.view_head = Some((stored.name, changed));
    }
}

/// A tab differs from its stored view by layout only: the number and name are the view's own.
fn differs(tab: &crate::schedule::multi::MultiDef, stored: &crate::schedule::multi::MultiDef) -> bool {
    let tab = crate::schedule::multi::MultiDef { id: stored.id, name: stored.name.clone(), ..tab.clone() };
    tab != *stored
}

pub fn register(app: &mut EditorApp) {
    app.register_command("ui.scale_up", h_scale_up);
    app.register_command("ui.scale_down", h_scale_down);
    app.register_command("view.maximize", h_maximize);
    app.register_command("panel.issues", h_issues);
    app.register_command("data.table", h_data_layout);
    app.register_command("view.schedule", h_data_layout);
    app.register_command("view.schedule.close", h_close_table);
    app.register_command("ui.panel.browser", h_browser);
    app.register_command("ui.panel.props", h_props);
    app.register_command("ui.panel.props_show", h_props_show);
    app.register_command("ui.panels.reset", h_reset);
    app.register_command("ui.start", h_start);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_grid_contract() {
        assert_eq!(RAIL_W, 40.0, "collapsed rail");
        assert_eq!(super::super::status_bar::BAR_H, 28.0, "single-line status bar");
        assert_eq!(PANEL_HEAD_H, 40.0);
        assert!(BROWSER_MIN_W <= BROWSER_W && BROWSER_W <= fold::PANEL_MAX_W);
        assert_eq!(fold::SPLIT_GRAB * 2.0, 8.0, "splitter hit zone");
        for v in [RAIL_W, BROWSER_W, BROWSER_MIN_W, fold::PANEL_MAX_W, PANEL_HEAD_H] {
            assert_eq!(v % 4.0, 0.0, "{v} is off the 4 px grid");
        }
    }

    #[test]
    fn only_a_drag_changes_the_saved_size() {
        let mut d = DragSize::default();
        assert_eq!(d.update(300.0, false), None);
        assert_eq!(d.update(200.0, false), None, "squeezed by the window");
        assert_eq!(d.update(200.0, true), None);
        assert_eq!(d.update(240.0, true), None);
        assert_eq!(d.update(240.0, false), Some(240.0));
        assert_eq!(d.update(240.0, false), None);
    }

    #[test]
    fn shown_flags_are_read_once() {
        let mut d = DockUi::default();
        d.shown_props = true;
        assert_eq!(d.take_shown(), (false, true));
        assert_eq!(d.take_shown(), (false, false));
    }

    #[test]
    fn panel_shows_when_open_and_has_room_or_peek() {
        assert!(expanded(true, false, false));
        assert!(!expanded(false, false, false));
        assert!(!expanded(true, true, false));
        assert!(expanded(true, true, true));
        assert!(!expanded(false, true, true));
    }

    #[test]
    fn the_key_folds_a_full_dock_and_opens_any_rail() {
        assert_eq!(toggle(true, false, false, false), (false, false), "full folds");
        assert_eq!(toggle(false, false, false, false), (true, true), "own rail opens");
        assert_eq!(toggle(true, true, false, false), (true, true), "narrow rail opens");
        assert_eq!(toggle(true, true, true, false), (false, false), "peek folds");
        assert_eq!(toggle(true, false, false, true), (true, true), "clean screen: shown");
    }

    /// The room is drawn before the app arms Select.
    fn app_with_room() -> EditorApp {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        crate::schedule::test_room(&mut ed);
        EditorApp::new(ed, None, "test".into())
    }

    #[test]
    fn a_row_clicked_while_drawing_changes_nothing() {
        use crate::wall_tool::{Event, Mode};
        let mut a = app_with_room();
        let top = a.ed.add_level("Upper", 3.0).unwrap();
        a.table.sync(&a.ed);
        let row = a.table.table.as_ref().unwrap().rows[0].sel.unwrap();
        a.ed.set_level(top);
        a.ed.set_mode(Mode::Polyline);
        a.ed.handle(Event::Click(ddc_geom::v2(0.0, 0.0)));
        a.select_rows(vec![row]);
        a.show_rows(vec![row]);
        assert_eq!(a.ed.level, top);
        assert!(a.ed.selection.is_empty() && !a.ed.wall_idle(), "the drawing goes on");
        assert!(!a.sh.toasts.live.is_empty());
    }

    #[test]
    fn a_hidden_element_of_a_row_is_selected_and_said() {
        let mut a = app_with_room();
        a.table.sync(&a.ed);
        let row = a.table.table.as_ref().unwrap().rows[0].sel.unwrap();
        a.plan.b.vis.hide(&[row]);
        a.select_rows(vec![row]);
        assert_eq!(a.ed.selection, vec![row]);
        a.pump_picked();
        a.pump_picked();
        assert!(a.sh.toasts.live.iter().any(|t| t.command.as_deref() == Some("mod.reveal")));
    }

    #[test]
    fn a_clicked_row_of_another_level_is_seen() {
        let mut a = app_with_room();
        let ground = a.ed.level;
        let top = a.ed.add_level("Upper", 3.0).unwrap();
        a.ed.set_level(top);
        a.table.sync(&a.ed);
        let row = a.table.table.as_ref().unwrap().rows[0].sel.unwrap();
        a.select_rows(vec![row]);
        assert_eq!(a.ed.level, ground, "the level of the row opens");
        assert_eq!(a.ed.selection, vec![row]);
    }
}
