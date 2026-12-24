// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Four ways of working, chosen with one click on the first start and switchable at any time.
//! A style is a named bundle of settings that already exist: panel layout and ribbon, the mouse
//! scheme, the hint card, the place of the assistant. Own changes are kept per style; "reset"
//! brings the bundle back. Nothing floats over the canvas in any style.
use super::fold::RibbonMode;
use super::mode_layout::{Layout, WorkMode};
use super::onboard::{focus_card, focus_list, sparkle, tab_order, text_wrap, Focus};
use super::ui_mode::UiMode;
use super::EditorApp;
use crate::nav_scheme::{self, Scheme};
use crate::ui_kit::KitScroll;
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets;
use ddc_ui::Theme;
use egui::{pos2, Pos2, Rect, Sense, Stroke, Vec2};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Key under which the state of a person who never chose a style is kept when they first switch.
pub const OWN: &str = "own";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Style {
    Ai,
    Bim,
    Simple3d,
    Draft2d,
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Ai, Style::Bim, Style::Simple3d, Style::Draft2d];
    /// What Esc and "Skip" choose.
    pub const DEFAULT: Style = Style::Bim;

    pub fn key(self) -> &'static str {
        match self {
            Style::Ai => "ai",
            Style::Bim => "bim",
            Style::Simple3d => "simple3d",
            Style::Draft2d => "draft2d",
        }
    }

    pub fn parse(s: &str) -> Option<Style> {
        Self::ALL.into_iter().find(|x| x.key() == s.trim())
    }

    pub fn command(self) -> &'static str {
        match self {
            Style::Ai => "ui.style.ai",
            Style::Bim => "ui.style.bim",
            Style::Simple3d => "ui.style.simple3d",
            Style::Draft2d => "ui.style.draft2d",
        }
    }

    fn focus(self) -> Focus {
        match self {
            Style::Ai => Focus::Ai,
            Style::Bim | Style::Simple3d => Focus::Model,
            Style::Draft2d => Focus::Drawings,
        }
    }

    /// The bundle: panels and ribbon, mouse scheme, hint card, assistant docked or closed.
    pub fn bundle(self) -> Bundle {
        let mut l = Layout::capture(&crate::prefs::Prefs::default());
        l.browser_open = true;
        l.props_open = true;
        l.table_height = 0.0;
        l.ribbon = RibbonMode::Full;
        l.ribbon_small = true;
        l.ai_panel_open = false;
        let (nav, tips, chat) = match self {
            Style::Ai => {
                l.browser_open = false;
                l.props_open = false;
                l.ribbon = RibbonMode::Tabs;
                l.ai_panel_open = true;
                l.ai_panel_w = 420.0;
                (Scheme::Pro, false, true)
            }
            Style::Bim => (Scheme::Pro, false, false),
            Style::Simple3d => {
                l.browser_open = false;
                l.props_open = false;
                l.ribbon = RibbonMode::Tabs;
                (Scheme::Game, true, false)
            }
            Style::Draft2d => (Scheme::Pro, false, false),
        };
        Bundle { layout: l, nav, tips, chat, shell: None, modes: None, chat_at: None }
    }
}

/// What a style sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Bundle {
    pub layout: Layout,
    pub nav: Scheme,
    /// The hint card with the keys of the current step.
    pub tips: bool,
    /// The assistant is docked at the side (else closed, one button away).
    pub chat: bool,
    /// Kept of the person's own setup only: the shape of the window and the ribbon's tab order.
    pub shell: Option<(UiMode, String)>,
    /// Kept state only: the layout of every work mode.
    pub modes: Option<BTreeMap<WorkMode, Layout>>,
    /// Kept state only: where the open assistant stood (the card's prefs text).
    pub chat_at: Option<String>,
}

impl Bundle {
    pub fn text(&self) -> String {
        let mut v = json!({
            "layout": self.layout.to_json(),
            "nav": self.nav.key(),
            "tips": self.tips,
            "chat": self.chat,
        });
        if let Some((mode, focus)) = &self.shell {
            v["mode"] = json!(mode.key());
            v["focus"] = json!(focus);
        }
        if let Some(m) = &self.modes {
            v["modes"] = Value::Object(m.iter().map(|(m, l)| (m.key().to_string(), l.to_json())).collect());
        }
        if let Some(at) = &self.chat_at {
            v["chat_at"] = json!(at);
        }
        v.to_string()
    }

    pub fn parse(t: &str) -> Option<Bundle> {
        let v: Value = serde_json::from_str(t).ok()?;
        Some(Bundle {
            layout: Layout::from_json(v.get("layout")?)?,
            nav: Scheme::parse(v.get("nav")?.as_str()?)?,
            tips: v.get("tips")?.as_bool()?,
            chat: v.get("chat")?.as_bool()?,
            shell: v.get("mode").and_then(|m| Some((UiMode::parse(m.as_str()?)?, v.get("focus")?.as_str()?.to_string()))),
            modes: v.get("modes").and_then(Value::as_object).map(|o| {
                o.iter().filter_map(|(k, l)| Some((WorkMode::parse(k)?, Layout::from_json(l)?))).collect()
            }),
            chat_at: v.get("chat_at").and_then(Value::as_str).map(str::to_string),
        })
    }
}

/// Catalog key of the short name of a style.
pub fn name_key(s: Style) -> &'static str {
    match s {
        Style::Ai => "wstyle.ai",
        Style::Bim => "wstyle.bim",
        Style::Simple3d => "wstyle.simple3d",
        Style::Draft2d => "wstyle.draft2d",
    }
}

/// Same as `name_key`: the list of the status bar uses the names of the screen.
pub fn label_key(s: Style) -> &'static str {
    name_key(s)
}

impl EditorApp {
    /// The style in force; None until one was chosen.
    pub fn work_style(&self) -> Option<Style> {
        Style::parse(&self.prefs.work_style)
    }

    /// What the settings are now, in the shape of a bundle.
    pub fn style_now(&self) -> Bundle {
        let mut modes = self.prefs.mode_layouts.modes.clone();
        let on_screen = self.chrome.work_mode.unwrap_or_else(|| super::mode_layout::current(self));
        // the store holds a mode's layout as it was last left: the one on screen is newer
        modes.insert(on_screen, Layout::capture(&self.prefs));
        Bundle {
            modes: Some(modes),
            chat_at: self.prefs.ai_panel_open.then(crate::ai::ui::chat_place),
            layout: Layout::capture(&self.prefs),
            nav: nav_scheme::current(),
            tips: self.prefs.hint_card,
            chat: self.prefs.ai_panel_open,
            shell: Some((UiMode::of(&self.prefs), self.prefs.focus.clone())),
        }
    }

    /// Applies style `s` live. The state of the style left is kept; a style that has own changes
    /// comes back with them, else with its bundle. `reset` drops the own changes of `s`. The open
    /// project, the selection and the undo steps are not touched.
    pub fn set_work_style(&mut self, s: Style, reset: bool) {
        let cur = self.work_style();
        if cur == Some(s) && !reset {
            return;
        }
        let left = cur.map_or(OWN, Style::key);
        // a person on their first start has no setup of their own yet
        if cur != Some(s) && (cur.is_some() || self.prefs.onboarded) {
            let t = self.style_now().text();
            self.prefs.work_saved.insert(left.to_string(), t);
        }
        if reset {
            self.prefs.work_saved.remove(s.key());
        }
        let b = self
            .prefs
            .work_saved
            .get(s.key())
            .and_then(|t| Bundle::parse(t))
            .unwrap_or_else(|| s.bundle());
        self.prefs.work_style = s.key().into();
        // a picked style asks for its layout: a narrow window takes the small one
        (self.prefs.compact_default, self.prefs.browser_own, self.prefs.props_own) = (true, false, false);
        self.apply_bundle(Some(s), &b);
        self.prefs.save();
    }

    /// Back to the setup the person had before choosing a way of working; the state of the style
    /// left is kept. Nothing happens without such a setup or while it is in force.
    pub fn restore_own_setup(&mut self) {
        let Some(left) = self.work_style() else { return };
        let Some(b) = self.prefs.work_saved.get(OWN).and_then(|t| Bundle::parse(t)) else { return };
        let t = self.style_now().text();
        self.prefs.work_saved.insert(left.key().to_string(), t);
        self.prefs.work_style.clear();
        self.apply_bundle(None, &b);
        self.prefs.save();
    }

    /// `s` is None for the person's own setup.
    fn apply_bundle(&mut self, s: Option<Style>, b: &Bundle) {
        let layout = match &b.modes {
            Some(m) => {
                self.prefs.mode_layouts.modes = m.clone();
                m.get(&super::mode_layout::current(self)).unwrap_or(&b.layout).clone()
            }
            None => {
                for m in WorkMode::ALL {
                    self.prefs.mode_layouts.modes.insert(m, b.layout.clone());
                }
                b.layout.clone()
            }
        };
        layout.restore(&mut self.prefs);
        self.sh.ribbon.collapsed = self.prefs.ribbon_collapsed;
        self.sh.ribbon.small = self.prefs.ribbon_small;
        // the panels pick their sizes up again on the next frame
        self.chrome.settings.apply_layout = Some(layout);
        self.chrome.work_mode = Some(super::mode_layout::current(self));
        self.set_ui_mode(b.shell.as_ref().filter(|_| s.is_none()).map_or(UiMode::Ribbon, |x| x.0));
        self.prefs.nav_scheme = b.nav;
        nav_scheme::choose(b.nav);
        self.prefs.hint_card = b.tips;
        use crate::ai::ui::ChatDock;
        match &b.chat_at {
            // left or floating: back where the person had it
            Some(at) if b.chat => {
                self.prefs.ai_panel_open = true;
                crate::ai::ui::set_chat_place(at);
            }
            _ => self.set_chat_dock(match (b.chat, ddc_ui::i18n::rtl()) {
                (false, _) => ChatDock::Closed,
                (true, false) => ChatDock::Right,
                (true, true) => ChatDock::Left,
            }),
        }
        let focus = match s {
            Some(s) => s.focus().key().to_string(),
            None => b.shell.as_ref().map_or_else(String::new, |x| x.1.clone()),
        };
        let f = focus_list(&focus);
        self.prefs.focus = focus;
        self.sh.ribbon.tab_order = tab_order(&f);
        let known = self.sh.reg.tabs();
        self.sh.ribbon.set_tab(f.first().map_or("arch", |f| f.start_tab()), &known);
    }

    /// The view a style opens a fresh project in.
    fn style_start_view(&mut self, s: Style) {
        match s {
            Style::Simple3d => {
                self.run("view.3d");
            }
            Style::Draft2d => {
                self.run("view.plan");
            }
            Style::Ai | Style::Bim => {}
        }
    }
}

pub const COMMANDS: &[&str] = &["ui.style.ai", "ui.style.bim", "ui.style.simple3d", "ui.style.draft2d", "ui.style.own", "ui.style.reset"];

pub fn register(app: &mut EditorApp) {
    app.register_command("ui.style.ai", |a| a.set_work_style(Style::Ai, false));
    app.register_command("ui.style.bim", |a| a.set_work_style(Style::Bim, false));
    app.register_command("ui.style.simple3d", |a| a.set_work_style(Style::Simple3d, false));
    app.register_command("ui.style.draft2d", |a| a.set_work_style(Style::Draft2d, false));
    app.register_command("ui.style.own", |a| a.restore_own_setup());
    app.register_command("ui.style.reset", |a| {
        let s = a.work_style().unwrap_or(Style::DEFAULT);
        a.set_work_style(s, true);
    });
}

// ---- the first-start screen -----------------------------------------------------------------

/// Keys the screen reads, so the usage lint sees them.
pub const KEYS: &[&str] = &[
    "wstyle.title",
    "wstyle.sub",
    "wstyle.ai",
    "wstyle.ai.hint",
    "wstyle.ai.send",
    "wstyle.ai.send_tip",
    "wstyle.ai.chip1",
    "wstyle.ai.chip2",
    "wstyle.ai.chip3",
    "wstyle.ai.chip_tip",
    "wstyle.ai.file",
    "wstyle.ai.file_tip",
    "wstyle.ai.none",
    "wstyle.ai.connect",
    "wstyle.ai.connect_tip",
    "wstyle.bim",
    "wstyle.bim.tip",
    "wstyle.simple3d",
    "wstyle.simple3d.tip",
    "wstyle.draft2d",
    "wstyle.draft2d.tip",
    "wstyle.skip",
    "wstyle.skip.tip",
    "wstyle.way",
    "wstyle.way.desc",
    "wstyle.chat",
    "wstyle.chat.desc",
];

const CHIPS: [&str; 3] = ["wstyle.ai.chip1", "wstyle.ai.chip2", "wstyle.ai.chip3"];
const SMALL: [(Style, &str, &str); 3] = [
    (Style::Bim, "wstyle.bim", "wstyle.bim.tip"),
    (Style::Simple3d, "wstyle.simple3d", "wstyle.simple3d.tip"),
    (Style::Draft2d, "wstyle.draft2d", "wstyle.draft2d.tip"),
];

#[derive(Default)]
pub struct Pick {
    /// What was typed in the field: kept until it is sent.
    pub prompt: String,
    opened: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Go {
    Style(Style),
    Send,
    Connect,
    File,
    Skip,
}

fn card_id(i: usize) -> egui::Id {
    egui::Id::new(("ddc.wstyle.card", i))
}

fn prompt_id() -> egui::Id {
    egui::Id::new("ddc.wstyle.prompt")
}

impl EditorApp {
    pub(crate) fn style_screen(&mut self, ctx: &egui::Context) {
        let ready = crate::ai::ui::start_ai::ready(self);
        let rtl = ddc_ui::i18n::rtl();
        let screen = ctx.screen_rect().size();
        let w = (screen.x - 2.0 * space::XL).clamp(300.0, 720.0);
        let typing = ctx.memory(|m| m.focused()) == Some(prompt_id());
        let focused = (1..=3).find(|i| ctx.memory(|m| m.has_focus(card_id(*i))));
        let mut go: Option<Go> = None;
        let mut to: Option<egui::Id> = None;
        ctx.input_mut(|i| {
            use egui::{Key, Modifiers as M};
            if i.consume_key(M::NONE, Key::Escape) {
                go = Some(Go::Skip);
            }
            if !typing {
                for (k, s) in [(Key::Num1, Style::Ai), (Key::Num2, Style::Bim), (Key::Num3, Style::Simple3d), (Key::Num4, Style::Draft2d)] {
                    if i.consume_key(M::NONE, k) {
                        go = Some(Go::Style(s));
                    }
                }
            }
            if i.consume_key(M::NONE, Key::ArrowDown) {
                to = Some(card_id(focused.unwrap_or(0).max(1)));
            }
            if let Some(n) = focused {
                if i.consume_key(M::NONE, Key::ArrowUp) {
                    to = Some(prompt_id());
                }
                let right = i.consume_key(M::NONE, Key::ArrowRight);
                let left = i.consume_key(M::NONE, Key::ArrowLeft);
                if right || left {
                    let step: i32 = if right != rtl { 1 } else { -1 };
                    to = Some(card_id((n as i32 + step).clamp(1, 3) as usize));
                }
            }
        });
        let th = &self.sh.theme;
        let c = &self.sh.cat;
        let pick = &mut self.chrome.onboard.pick;
        // Skip stays outside the scroll: on a low window it must not slide under the fold
        let body_h = (screen.y - 140.0).max(160.0);
        crate::ui_kit::modal_dialog("wstyle", ctx, |ui| {
            ui.set_width(w);
            egui::ScrollArea::vertical()
                .id_salt("wstyle.body")
                .max_height(body_h)
                .auto_shrink([false, true])
                .kit_show(ui, |ui| {
                    ui.label(th.rich(Role::Heading, &c.t("wstyle.title")));
                    ui.label(th.rich(Role::Caption, &c.t("wstyle.sub")).color(th.c("text.secondary")));
                    ui.add_space(space::LG);
                    ai_card(ui, th, c, pick, ready, &mut go);
                    ui.add_space(space::MD);
                    small_cards(ui, th, c, w, rtl, &mut go);
                });
            ui.add_space(space::MD);
            let skip = c.t("wstyle.skip");
            if widgets::Button::quiet(&skip).show(ui, th).on_hover_text(c.t("wstyle.skip.tip")).clicked() {
                go = Some(Go::Skip);
            }
        });
        if let Some(id) = to {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if let Some(g) = go {
            self.style_go(g);
        }
    }

    /// One choice made: the style is applied, the first start is over, the project starts.
    fn style_go(&mut self, g: Go) {
        let text = self.chrome.onboard.pick.prompt.trim().to_string();
        let style = match g {
            Go::Skip => Style::DEFAULT,
            Go::Style(s) => s,
            Go::Send | Go::Connect | Go::File => Style::Ai,
        };
        self.set_work_style(style, false);
        self.chrome.onboard.open = false;
        self.chrome.onboard.style_first = false;
        self.prefs.onboarded = true;
        if g != Go::Skip && self.chrome.start.open {
            self.start_new_default();
        }
        if g != Go::Skip {
            self.style_start_view(style);
        }
        self.prefs.save();
        if !text.is_empty() && matches!(g, Go::Send | Go::Connect | Go::File) {
            crate::ai::ui::start_ai::first_request(self, &text);
            self.chrome.onboard.pick.prompt.clear();
        }
        match g {
            Go::Connect => {
                self.run("ai.settings");
            }
            Go::File => crate::ai::ui::start_ai::attach_files(self),
            _ => {}
        }
    }
}

fn ai_card(ui: &mut egui::Ui, th: &Theme, c: &ddc_ui::Catalog, pick: &mut Pick, ready: bool, go: &mut Option<Go>) {
    egui::Frame::new()
        .fill(th.c("accent.subtle"))
        .stroke(Stroke::new(2.0, th.c("accent")))
        .corner_radius(th.radius("lg"))
        .inner_margin(space::LG)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                sparkle(ui.painter(), r.center(), 10.0, th.c("accent"));
                ui.label(th.rich(Role::Title, &c.t("wstyle.ai")).color(th.c("text.primary")));
            });
            ui.add_space(space::SM);
            let edit = egui::TextEdit::singleline(&mut pick.prompt)
                .id(prompt_id())
                .hint_text(c.t("wstyle.ai.hint"))
                .desired_width(f32::INFINITY);
            let resp = ui.add(edit);
            if !pick.opened {
                resp.request_focus();
                pick.opened = true;
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                *go = Some(Go::Send);
            }
            ui.add_space(space::SM);
            ui.horizontal_wrapped(|ui| {
                for k in CHIPS {
                    let t = c.t(k);
                    if widgets::Button::quiet(&t).show(ui, th).on_hover_text(c.t("wstyle.ai.chip_tip")).clicked() {
                        pick.prompt = t;
                        ui.ctx().memory_mut(|m| m.request_focus(prompt_id()));
                    }
                }
            });
            ui.add_space(space::SM);
            if !ready {
                ui.horizontal_wrapped(|ui| {
                    ui.label(th.rich(Role::Caption, &c.t("wstyle.ai.none")).color(th.c("text.secondary")));
                    let b = c.t("wstyle.ai.connect");
                    if widgets::Button::quiet(&b).show(ui, th).on_hover_text(c.t("wstyle.ai.connect_tip")).clicked() {
                        *go = Some(Go::Connect);
                    }
                });
                ui.add_space(space::XS);
            }
            ui.horizontal_wrapped(|ui| {
                let f = c.t("wstyle.ai.file");
                if widgets::Button::quiet(&f).show(ui, th).on_hover_text(c.t("wstyle.ai.file_tip")).clicked() {
                    *go = Some(Go::File);
                }
                let s = c.t("wstyle.ai.send");
                if widgets::Button::primary(&s).show(ui, th).on_hover_text(c.t("wstyle.ai.send_tip")).clicked() {
                    *go = Some(Go::Send);
                }
            });
        });
}

fn small_cards(ui: &mut egui::Ui, th: &Theme, c: &ddc_ui::Catalog, w: f32, rtl: bool, go: &mut Option<Go>) {
    let gap = space::MD;
    let stack = w < 520.0;
    let cw = if stack { w } else { ((w - 2.0 * gap) / 3.0).floor() };
    let pad = space::MD;
    let art_h = if stack { 64.0 } else { 84.0 };
    let name_h = SMALL
        .iter()
        .map(|(_, k, _)| text_wrap(ui, th, Role::BodyStrong, &c.t(k), cw - 2.0 * pad, "text.primary").size().y)
        .fold(th.line_h(Role::BodyStrong), f32::max);
    let ch = pad + art_h + space::SM + name_h + pad;
    let mut one = |ui: &mut egui::Ui, i: usize| {
        let (s, name_key, tip_key) = SMALL[i];
        let name = c.t(name_key);
        let (r, _) = ui.allocate_exact_size(Vec2::new(cw, ch), Sense::hover());
        let resp = ui.interact(r, card_id(i + 1), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
        focus_card(ui, th, r, false, resp.hovered());
        if resp.has_focus() {
            // the screen moves between the cards itself: egui's arrow walk would step again
            let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, keys));
        }
        let art = Rect::from_min_size(r.min + Vec2::splat(pad), Vec2::new(cw - 2.0 * pad, art_h));
        schematic(ui.painter(), th, s, art, rtl);
        let g = text_wrap(ui, th, Role::BodyStrong, &name, art.width(), "text.primary");
        ui.painter().galley(Pos2::new(art.min.x, art.max.y + space::SM), g, th.c("text.primary"));
        if resp.clicked() {
            *go = Some(Go::Style(s));
        }
        let _ = resp.on_hover_text(c.t(tip_key));
    };
    if stack {
        for i in 0..3 {
            one(ui, i);
            ui.add_space(space::SM);
        }
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for i in 0..3 {
                one(ui, i);
            }
        });
    }
}

/// A tiny drawing of the resulting layout; mirrored in right-to-left scripts.
pub fn schematic(p: &egui::Painter, th: &Theme, s: Style, r: Rect, rtl: bool) {
    let part = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let (a, b) = if rtl { (1.0 - x1, 1.0 - x0) } else { (x0, x1) };
        Rect::from_min_max(
            pos2(r.min.x + r.width() * a, r.min.y + r.height() * y0),
            pos2(r.min.x + r.width() * b, r.min.y + r.height() * y1),
        )
    };
    let at = |x: f32, y: f32| {
        let x = if rtl { 1.0 - x } else { x };
        pos2(r.min.x + r.width() * x, r.min.y + r.height() * y)
    };
    let panel = th.c("bg.hover");
    let line = th.c("border.strong");
    let ink = th.c("accent");
    let soft = Stroke::new(1.5, line);
    let main = Stroke::new(2.0, ink);
    p.rect_filled(r, 4.0, th.c("bg.app"));
    let rows = |q: Rect| {
        for k in 0..3 {
            let y = q.min.y + q.height() * (0.18 + 0.2 * k as f32);
            let (x0, x1) = (q.min.x + q.width() * 0.15, q.min.x + q.width() * (0.85 - 0.2 * (k % 2) as f32));
            p.line_segment([pos2(x0, y), pos2(x1, y)], soft);
        }
    };
    match s {
        Style::Bim => {
            p.rect_filled(part(0.0, 0.0, 1.0, 0.14), 2.0, panel);
            let tree = part(0.0, 0.14, 0.24, 1.0);
            p.rect_filled(tree, 0.0, panel);
            rows(tree);
            let props = part(0.76, 0.14, 1.0, 1.0);
            p.rect_filled(props, 0.0, panel);
            rows(props);
            let pts = [at(0.34, 0.8), at(0.34, 0.4), at(0.66, 0.4), at(0.66, 0.8)];
            for k in 0..3 {
                p.line_segment([pts[k], pts[k + 1]], main);
            }
        }
        Style::Ai => {
            p.rect_filled(part(0.0, 0.0, 1.0, 0.1), 2.0, panel);
            let chat = part(0.66, 0.1, 1.0, 1.0);
            p.rect_filled(chat, 0.0, th.c("accent.subtle"));
            rows(chat);
            let pts = [at(0.12, 0.8), at(0.12, 0.4), at(0.5, 0.4), at(0.5, 0.8)];
            for k in 0..3 {
                p.line_segment([pts[k], pts[k + 1]], main);
            }
        }
        Style::Simple3d => {
            let (a, b, cc, d) = (at(0.5, 0.22), at(0.74, 0.38), at(0.5, 0.54), at(0.26, 0.38));
            let (e, f, g) = (at(0.26, 0.7), at(0.5, 0.86), at(0.74, 0.7));
            p.add(egui::Shape::convex_polygon(vec![a, b, cc, d], th.c("accent.subtle"), main));
            p.add(egui::Shape::convex_polygon(vec![d, cc, f, e], panel, main));
            p.add(egui::Shape::convex_polygon(vec![cc, b, g, f], panel, main));
            for k in 0..3 {
                p.circle_filled(at(0.06, 0.3 + 0.16 * k as f32), 2.5, line);
            }
            p.rect_filled(part(0.2, 0.92, 0.8, 0.98), 2.0, panel);
        }
        Style::Draft2d => {
            p.rect_filled(part(0.0, 0.0, 1.0, 0.1), 2.0, panel);
            let layers = part(0.8, 0.1, 1.0, 0.82);
            p.rect_filled(layers, 0.0, panel);
            rows(layers);
            p.rect_filled(part(0.0, 0.86, 0.78, 1.0), 2.0, panel);
            let q = part(0.12, 0.24, 0.62, 0.7);
            p.rect_stroke(q, 0.0, main, egui::StrokeKind::Inside);
            p.line_segment([q.left_center(), q.right_center()], soft);
        }
    }
    p.rect_stroke(r, 4.0, soft, egui::StrokeKind::Inside);
}
