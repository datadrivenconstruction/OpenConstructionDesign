// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The AI workspace: designing through the assistant. The `ai` layout (a column of essential
//! tools, the project browser, no inspector) plus the assistant docked wide on the right, its
//! plan card and Apply at the foot of the chat, and the checks in a strip under the model.
//! Entering keeps the panel layout it replaces (`Back`, saved in prefs.txt); leaving by any way
//! (the command, the mode group, another layout, a restart in another layout) puts it back.
//! Layout only: nothing here reads or writes the model.
use super::mode_layout::Layout;
use super::panel_fold;
use super::EditorApp;
use ddc_ui::widgets;
use ddc_ui::workspace::{PanelId, AI_ID, PRESET_IDS};
use serde_json::{json, Value};

/// Enters the workspace, or leaves it for the layout it replaced.
pub const CMD: &str = "ui.layout.ai";
/// Panel-fold id of the results strip; its command is `ui.panel.fold.ai_results`.
pub const RESULTS: &str = "ai_results";
pub(super) const PREF_KEY: &str = "ws.ai_back";
/// Icon of the workspace: the assistant's mark.
pub const ICON: &str = "spark";

/// The tool column after Select, group by group: edit, history, views, look and measure.
pub const TOOLS: [&[&str]; 4] = [
    &["mod.move", "mod.rotate", "mod.delete"],
    &["edit.undo", "edit.redo"],
    &["view.plan", "view.3d", "view.section"],
    &["ann.measure_distance", "view.zoom_fit", "mod.hide", "mod.isolate"],
];

/// Commands of the column that act on the selection: greyed out with nothing selected.
const ON_SELECTION: [&str; 5] = ["mod.move", "mod.rotate", "mod.delete", "mod.hide", "mod.isolate"];

/// Chat width: this share of the window, within these points.
const CHAT_SHARE: f32 = 0.22;
const CHAT_W: (f32, f32) = (360.0, 480.0);
/// Results strip height: this share of the window, within these points; below `RESULTS_OPEN_FROM`
/// points of height it starts folded so the model keeps its room.
const RESULTS_SHARE: f32 = 0.24;
const RESULTS_H: (f32, f32) = (120.0, 260.0);
const RESULTS_OPEN_FROM: f32 = 1200.0;
/// Project browser width in the workspace (its narrowest).
pub const BROWSER_W: f32 = super::dock_ui::BROWSER_MIN_W;

/// Sizes of the workspace's own panels for a window of `screen` points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub chat_w: f32,
    pub results_h: f32,
    pub results_open: bool,
}

pub fn fit(screen: egui::Vec2) -> Fit {
    Fit {
        chat_w: (screen.x * CHAT_SHARE).clamp(CHAT_W.0, CHAT_W.1),
        results_h: (screen.y * RESULTS_SHARE).clamp(RESULTS_H.0, RESULTS_H.1),
        results_open: screen.y >= RESULTS_OPEN_FROM,
    }
}

/// What entering changed, to give back on leaving: the layout left, its panels, the chat fold
/// and how the assistant was shown (pinned, card or folded).
#[derive(Clone, Debug, PartialEq)]
pub struct Back {
    pub prev: String,
    pub layout: Layout,
    pub chat_folded: bool,
    pub card: String,
}

impl Back {
    pub fn to_json(&self) -> Value {
        json!({"prev": self.prev, "layout": self.layout.to_json(), "chat_folded": self.chat_folded, "card": self.card})
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let prev = v.get("prev")?.as_str()?.trim();
        Some(Self {
            prev: if prev.is_empty() || prev == AI_ID { PRESET_IDS[0].into() } else { prev.into() },
            layout: Layout::from_json(v.get("layout")?)?,
            chat_folded: v.get("chat_folded").and_then(Value::as_bool).unwrap_or(false),
            card: v.get("card").and_then(Value::as_str).unwrap_or("pinned").into(),
        })
    }
}

/// The panels of the workspace on top of `base`: chat open and wide, inspector closed, browser
/// at its narrowest (it folds to its rail by itself in narrow windows), the AI tabs unfolded.
pub fn layout_for(base: &Layout, screen: egui::Vec2) -> Layout {
    let f = fit(screen);
    Layout {
        ai_panel_open: true,
        ai_panel_w: f.chat_w,
        props_open: false,
        browser_open: true,
        browser_width: BROWSER_W,
        ai_fold: super::fold::AiFold::Open,
        ..base.clone()
    }
}

fn set_listed(list: &mut Vec<String>, id: &str, on: bool) {
    list.retain(|s| s != id);
    if on {
        list.push(id.to_string());
        list.sort();
    }
}

impl EditorApp {
    pub fn in_ai_workspace(&self) -> bool {
        self.layout == AI_ID
    }

    /// `ui.layout.ai`: in the workspace, back to the layout it replaced; else into it.
    pub(crate) fn toggle_ai_workspace(&mut self) {
        if !cfg!(test) && self.in_ai_workspace() {
            let prev = self.prefs.mode_layouts.ai_back.as_ref().map(|b| b.prev.clone());
            let prev = prev
                .or_else(|| self.layout_prev.clone())
                .filter(|p| p != AI_ID && self.layouts.iter().any(|w| w.id == *p))
                .unwrap_or_else(|| PRESET_IDS[0].into());
            self.set_layout(&prev);
        } else {
            self.set_layout(AI_ID);
        }
    }

    /// Once per frame: the panels follow the layout id, however it changed.
    pub(crate) fn sync_ai_workspace(&mut self, ctx: &egui::Context) {
        if cfg!(test) {
            return;
        }
        let has = self.prefs.mode_layouts.ai_back.is_some();
        if self.in_ai_workspace() && !has {
            self.ai_ws_enter(ctx);
        } else if !self.in_ai_workspace() && has {
            self.ai_ws_leave(ctx);
        }
    }

    fn ai_ws_enter(&mut self, ctx: &egui::Context) {
        let prev = self
            .layout_prev
            .clone()
            .filter(|p| p != AI_ID)
            .unwrap_or_else(|| PRESET_IDS[0].into());
        let screen = ctx.screen_rect().size();
        let back = Back {
            prev,
            layout: Layout::capture(&self.prefs),
            chat_folded: panel_fold::collapsed(&self.prefs, "ai_chat"),
            card: crate::ai::ui::ws_enter(self),
        };
        self.apply_mode_layout(ctx, &layout_for(&back.layout, screen));
        set_listed(&mut self.prefs.panels_collapsed, "ai_chat", false);
        set_listed(&mut self.prefs.panels_collapsed, RESULTS, !fit(screen).results_open);
        self.prefs.mode_layouts.ai_back = Some(back);
        self.prefs.save();
    }

    fn ai_ws_leave(&mut self, ctx: &egui::Context) {
        let Some(b) = self.prefs.mode_layouts.ai_back.take() else {
            return;
        };
        self.apply_mode_layout(ctx, &b.layout);
        set_listed(&mut self.prefs.panels_collapsed, "ai_chat", b.chat_folded);
        // the strip lives in the workspace only; each entry folds it for the window anew
        set_listed(&mut self.prefs.panels_collapsed, RESULTS, false);
        crate::ai::ui::ws_leave(self, &b.card, b.layout.ai_panel_open);
        self.prefs.save();
    }

    /// Label key of the column's last button: where it leads.
    fn ai_back_key(&self) -> &'static str {
        let prev = self.prefs.mode_layouts.ai_back.as_ref().map(|b| b.prev.as_str());
        let ribbon = prev
            .and_then(|p| self.layouts.iter().find(|w| w.id == p))
            .is_none_or(|w| w.surface == ddc_ui::workspace::Surface::Ribbon);
        if ribbon {
            "ai_ws.back.ribbon"
        } else {
            "ai_ws.back.layout"
        }
    }

    /// The workspace's tool column: Select, the essential tools, and the way back.
    pub(super) fn panel_ai_toolbar(&mut self, ctx: &egui::Context, width: f32, fire: &mut Vec<String>) {
        egui::SidePanel::left(PanelId::CommandSurface.egui_id())
            .resizable(false)
            .exact_width(width)
            .frame(
                egui::Frame::new()
                    .fill(self.sh.theme.c("bg.panel"))
                    .inner_margin(egui::Margin::symmetric(6, 8)),
            )
            .show(ctx, |ui| {
                // a short window scrolls the column rather than cut its last buttons
                egui::ScrollArea::vertical()
                    .id_salt("ddc.ai_ws.tools")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| ui.vertical_centered(|ui| self.ai_tools(ui, fire)));
            });
    }

    fn ai_tools(&mut self, ui: &mut egui::Ui, fire: &mut Vec<String>) {
        let select_on = !self.ed.tool_armed() && !self.ed.opening_mode;
        let tip = self.sh.cat.t("opt.select_tip");
        let s = &mut self.sh;
        if widgets::icon_button(ui, &mut s.icons, &s.theme, "select", select_on, &tip).clicked() {
            self.ed.set_mode(crate::wall_tool::Mode::Select);
        }
        let picked = !self.ed.selection.is_empty();
        for group in TOOLS {
            ui.separator();
            for &id in group {
                let enabled = match id {
                    "edit.undo" => self.ed.can_undo(),
                    "edit.redo" => self.ed.can_redo(),
                    _ => picked || !ON_SELECTION.contains(&id),
                };
                let on = match id {
                    "view.plan" => !self.view3d && self.section.is_none(),
                    "view.3d" => self.view3d,
                    _ => self.active_command() == Some(id),
                };
                let resp = self.icon_cmd_resp(ui, id, on, enabled);
                if !enabled {
                    let why = self.sh.cat.t(if id.starts_with("edit.") { "ai_ws.why.history" } else { "ai_ws.why.select" });
                    resp.clone().on_disabled_hover_text(why);
                }
                if resp.clicked() && !(on && id.starts_with("view.")) {
                    fire.push(id.into());
                }
            }
        }
        ui.separator();
        let keys = ddc_ui::commands::os_keys(&crate::quick::keys_text(self, CMD));
        let label = self.sh.cat.t(self.ai_back_key());
        let tip = if keys.is_empty() { label } else { format!("{label}  ·  {keys}") };
        let s = &mut self.sh;
        if widgets::icon_button(ui, &mut s.icons, &s.theme, "layout-ribbon", false, &tip).clicked() {
            fire.push(CMD.into());
        }
    }
}

#[cfg(test)]
#[path = "ai_ws_tests.rs"]
mod tests;
