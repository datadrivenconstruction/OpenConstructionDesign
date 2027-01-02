// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Collapse and expand for every panel through one code path: the registry names each panel, the
//! header chevron and the double-click on the header fold it, a thin strip stands in for it and
//! one click opens it again, and the command `ui.panel.fold.<id>` (palette, keys, the assistant)
//! does the same. Panels that had their own fold keep their state and command; the registry
//! only reads and flips them. The rest is a list of ids in the prefs, so it comes back after a
//! restart.
use super::fold::{self, Edge, RailText};
use super::EditorApp;
use crate::prefs::Prefs;
use ddc_ui::i18n::Catalog;
use ddc_ui::{widgets, Theme};
use egui::{self, pos2, vec2, Rect, Sense};

/// Height of the strip a bottom or top panel leaves when collapsed.
pub const STRIP_H: f32 = 24.0;
const STATUS_TAB_W: f32 = 200.0;

/// Where a panel sits, which way its chevron points and which strip stands in for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    Top,
    Bottom,
    /// A floating window: collapsed it is its title bar.
    Window,
}

pub struct PanelDef {
    pub id: &'static str,
    /// Catalog key of the panel's name; empty for a window, which is named by its own title.
    pub name_key: &'static str,
    pub icon: &'static str,
    pub place: Place,
    /// The command that flips it; empty for a window, whose header carries the control.
    pub cmd: &'static str,
    /// Catalog keys of a control the panel had before this registry: (collapse, expand).
    pub own: Option<(&'static str, &'static str)>,
}

/// Every panel of the application that can be collapsed.
pub const PANELS: &[PanelDef] = &[
    PanelDef {
        id: "ribbon",
        name_key: "cmd.ui.ribbon.toggle.short",
        icon: "properties",
        place: Place::Top,
        cmd: fold::CMD_RIBBON,
        own: Some(("ribbon.collapse", "ribbon.expand")),
    },
    PanelDef {
        id: "options",
        name_key: "cmd.ui.bar.options.short",
        icon: "params",
        place: Place::Top,
        cmd: fold::CMD_OPTIONS,
        own: None,
    },
    PanelDef {
        id: "status",
        name_key: "cmd.ui.bar.status.short",
        icon: "properties",
        place: Place::Bottom,
        cmd: fold::CMD_STATUS,
        own: None,
    },
    PanelDef {
        id: "browser",
        name_key: "browser.title",
        icon: "layers",
        place: Place::Left,
        cmd: fold::CMD_BROWSER,
        own: None,
    },
    PanelDef {
        id: "props",
        name_key: "props.title",
        icon: "params",
        place: Place::Right,
        cmd: fold::CMD_PROPS,
        own: None,
    },
    PanelDef {
        id: "ai_work",
        name_key: "layout_fold.ai.work",
        icon: "fold-ai-work",
        place: Place::Left,
        cmd: fold::CMD_AI_WORK,
        own: Some(("layout_fold.ai.work.hide", "layout_fold.ai.work.show")),
    },
    PanelDef {
        id: "ai_preview",
        name_key: "layout_fold.ai.preview",
        icon: "fold-ai-preview",
        place: Place::Right,
        cmd: fold::CMD_AI_PREVIEW,
        own: Some(("layout_fold.ai.preview.hide", "layout_fold.ai.preview.show")),
    },
    PanelDef {
        id: "ai_chat",
        name_key: "ai.panel.title",
        icon: "spark",
        place: Place::Right,
        cmd: "ui.panel.fold.ai_chat",
        own: None,
    },
    PanelDef {
        id: "table",
        name_key: "panel_fold.name.table",
        icon: "table-open",
        place: Place::Bottom,
        cmd: "ui.panel.fold.table",
        own: None,
    },
    PanelDef {
        id: "help",
        name_key: "help.ref.title",
        icon: "reference",
        place: Place::Right,
        cmd: "ui.panel.fold.help",
        own: None,
    },
    PanelDef {
        id: "window",
        name_key: "",
        icon: "",
        place: Place::Window,
        cmd: "",
        own: None,
    },
];

pub fn def(id: &str) -> Option<&'static PanelDef> {
    PANELS.iter().find(|d| d.id == id)
}

impl PanelDef {
    /// The state lives in the prefs list below, not in a setting the panel had before.
    fn listed(&self) -> bool {
        self.cmd.starts_with("ui.panel.fold.")
    }
}

/// The panel is collapsed to its strip.
pub fn collapsed(p: &Prefs, id: &str) -> bool {
    use fold::{AiFold, RibbonMode};
    match id {
        "ribbon" => RibbonMode::of(p) != RibbonMode::Full,
        "options" => !p.fold.options_bar,
        "status" => !p.fold.status_bar,
        "browser" => !p.browser_open,
        "props" => !p.props_open,
        "ai_work" => p.fold.ai == AiFold::Work,
        "ai_preview" => p.fold.ai == AiFold::Preview,
        _ => p.panels_collapsed.iter().any(|s| s == id),
    }
}

/// Collapses or expands the panel and saves the choice.
pub fn toggle(app: &mut EditorApp, id: &str) -> bool {
    let Some(d) = def(id) else {
        return false;
    };
    if !d.listed() {
        return !d.cmd.is_empty() && app.run(d.cmd);
    }
    flip(app, id);
    true
}

/// The command: a panel that is not on screen opens, one that is folds or unfolds.
fn command(app: &mut EditorApp, id: &str) {
    let shown = match id {
        "table" => app.table_shown(),
        "help" => crate::help::refdock::is_open(),
        _ => crate::ai::ui::quick_panel_shown(),
    };
    if shown || app.chrome_clean() {
        return flip(app, id);
    }
    if collapsed(&app.prefs, id) {
        flip(app, id);
    }
    match id {
        "table" => app.open_table(),
        "help" => {
            app.prefs.help_open = true;
            crate::help::refdock::toggle();
        }
        _ => crate::ai::ui::show_quick_panel(app),
    }
}

fn flip(app: &mut EditorApp, id: &str) {
    if app.wake() {
        return;
    }
    // the assistant as a floating card folds to its button: the same command, its own state
    if id == "ai_chat" && crate::ai::ui::fold_card() {
        return;
    }
    let v = &mut app.prefs.panels_collapsed;
    match v.iter().position(|s| s == id) {
        Some(i) => {
            v.remove(i);
        }
        None => {
            v.push(id.to_string());
            v.sort();
        }
    }
    app.prefs.save();
}

/// Ids from a saved line, without what this version does not know.
pub fn parse_list(v: &str) -> Vec<String> {
    let mut out: Vec<String> = v
        .split(',')
        .map(str::trim)
        .filter(|s| def(s).is_some_and(PanelDef::listed))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What the control of a panel is called and what its tooltip says, in the catalog's language.
pub struct Text {
    pub name: String,
    pub tip: String,
}

/// The control's texts; `title` names a window, which has no name of its own.
pub fn text(cat: &Catalog, d: &PanelDef, now_collapsed: bool, title: Option<&str>) -> Option<Text> {
    text_with(&|k, a| cat.tf(k, a), d, now_collapsed, title)
}

/// The same texts through any lookup (the shared `tr` of code that holds no catalog).
pub fn text_with(
    tr: &dyn Fn(&str, &[(&str, &str)]) -> String,
    d: &PanelDef,
    now_collapsed: bool,
    title: Option<&str>,
) -> Option<Text> {
    let name = match title {
        Some(t) => t.to_string(),
        None => tr(d.name_key, &[]),
    };
    let t = match d.own {
        Some((collapse, expand)) => tr(if now_collapsed { expand } else { collapse }, &[]),
        None => {
            let key = if now_collapsed { "panel_fold.expand" } else { "panel_fold.collapse" };
            tr(key, &[("name", &name)])
        }
    };
    Some(Text { name: t.clone(), tip: t })
}

/// The chevron of a panel's header: a button named for the panel, with a tooltip.
pub fn chevron(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &Catalog,
    keys: &str,
    id: &str,
    title: Option<&str>,
) -> bool {
    chevron_with(ui, th, &|k, a| cat.tf(k, a), keys, id, title)
}

/// The chevron for code that has no catalog at hand: texts by the shared `tr`.
pub fn chevron_tr(ui: &mut egui::Ui, th: &Theme, id: &str) -> bool {
    chevron_with(ui, th, &|k, a| crate::tr(k, a), "", id, None)
}

fn chevron_with(
    ui: &mut egui::Ui,
    th: &Theme,
    tr: &dyn Fn(&str, &[(&str, &str)]) -> String,
    keys: &str,
    id: &str,
    title: Option<&str>,
) -> bool {
    chevron_state(ui, th, tr, keys, id, title, false)
}

/// The chevron of a window collapsed or not, named by its title.
pub fn chevron_window(ui: &mut egui::Ui, th: &Theme, title: &str, folded: bool) -> bool {
    chevron_state(ui, th, &|k, a| crate::tr(k, a), "", "window", Some(title), folded)
}

fn chevron_state(
    ui: &mut egui::Ui,
    th: &Theme,
    tr: &dyn Fn(&str, &[(&str, &str)]) -> String,
    keys: &str,
    id: &str,
    title: Option<&str>,
    now_collapsed: bool,
) -> bool {
    let Some(d) = def(id) else {
        return false;
    };
    let Some(t) = text_with(tr, d, now_collapsed, title) else {
        return false;
    };
    let pointing = match d.place {
        Place::Left => vec2(-1.0, 0.0),
        Place::Right => vec2(1.0, 0.0),
        Place::Top | Place::Window => vec2(0.0, -1.0),
        Place::Bottom => vec2(0.0, 1.0),
    };
    let pointing = if now_collapsed { -pointing } else { pointing };
    let r = fold::fold_button_at(ui, th, pointing, &t.name, keys);
    if d.place != Place::Window {
        carry_focus(id, &r);
    }
    r.clicked()
}

/// Folded or opened by a key, a panel replaces the control that had the focus: its other control
/// takes it, unless the person has gone on meanwhile.
pub(super) fn carry_focus(panel: &str, r: &egui::Response) {
    let key = egui::Id::new(("ddc.panel_fold.focus", panel));
    if r.clicked() {
        let held = r.has_focus();
        r.ctx.data_mut(|d| match held {
            true => d.insert_temp(key, r.id),
            false => d.remove::<egui::Id>(key),
        });
        return;
    }
    let Some(from) = r.ctx.data(|d| d.get_temp::<egui::Id>(key)).filter(|from| *from != r.id) else { return };
    r.ctx.data_mut(|d| d.remove::<egui::Id>(key));
    if r.ctx.memory(|m| m.focused()).is_none_or(|f| f == from) {
        r.request_focus();
        widgets::note_keyboard_focus(&r.ctx);
    }
}

/// The room a bar keeps at its trailing end for the chevron, and the bar without it.
pub fn split_end(bar: Rect) -> (Rect, Rect) {
    const W: f32 = 28.0;
    let (body, end) = if ddc_ui::i18n::rtl() {
        (
            Rect::from_min_max(pos2(bar.left() + W, bar.top()), bar.max),
            Rect::from_min_max(bar.min, pos2(bar.left() + W, bar.bottom())),
        )
    } else {
        (
            Rect::from_min_max(bar.min, pos2(bar.right() - W, bar.bottom())),
            Rect::from_min_max(pos2(bar.right() - W, bar.top()), bar.max),
        )
    };
    (body, Rect::from_center_size(end.center(), vec2(24.0, 24.0f32.min(bar.height()))))
}

/// A double-click on the header strip of `h` points high, registered before the header's
/// children so that their buttons keep their own clicks. Not focusable: the chevron is the
/// keyboard's way in.
pub fn head_hit(ui: &egui::Ui, id: &str, h: f32) -> egui::Response {
    let r = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h));
    ui.interact(r, egui::Id::new(("ddc.panel_fold.head", id)).with(ui.id()), Sense::CLICK)
}

/// The strip of a collapsed panel; true when it was clicked (the panel is to open).
pub fn strip(ctx: &egui::Context, app: &mut EditorApp, id: &str) -> bool {
    let Some(d) = def(id) else {
        return false;
    };
    let keys = if d.cmd.is_empty() { String::new() } else { app.fold_keys(d.cmd) };
    let sh = &mut app.sh;
    let (th, cat, icons) = (&sh.theme, &sh.cat, &mut sh.icons);
    let Some(t) = text(cat, d, true, None) else {
        return false;
    };
    let name = cat.t(d.name_key);
    let strip_id = egui::Id::new(("ddc.panel_fold.strip", id));
    let fill = th.c("bg.panel");
    let mut clicked = false;
    match d.place {
        Place::Left | Place::Right => {
            // the assistant's panel stands on the left where the text reads from the right
            let to_left = (d.place == Place::Left) != (id == "ai_chat" && ddc_ui::i18n::rtl());
            let (side, edge) = if to_left {
                (egui::panel::Side::Left, Edge::Left)
            } else {
                (egui::panel::Side::Right, Edge::Right)
            };
            egui::SidePanel::new(side, strip_id)
                .resizable(false)
                .exact_width(fold::RAIL_W)
                .frame(egui::Frame::new().fill(fill))
                .show(ctx, |ui| {
                    let rt = RailText { panel: d.id, icon: d.icon, title: &t.name, tip: &t.tip, keys: &keys };
                    let mut hold = fold::Hold::default();
                    let out = fold::rail(ui, ui.max_rect(), strip_id.with("b"), th, icons, &rt, edge, &mut hold);
                    clicked = out.clicked;
                });
        }
        // the status bar's tab floats over the canvas, which keeps its whole height
        Place::Bottom if id == "status" => {
            let (w, sr) = (STATUS_TAB_W, ctx.screen_rect());
            let x = if ddc_ui::i18n::rtl() { sr.right() - 8.0 - w } else { sr.left() + 8.0 };
            let rect = Rect::from_min_size(pos2(x, sr.bottom() - STRIP_H), vec2(w, STRIP_H));
            egui::Area::new(strip_id)
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.painter().rect_filled(rect, th.radius("md"), fill);
                    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    clicked = bar_strip(&mut inner, th, icons, d, &t, &name, &keys);
                });
        }
        Place::Top | Place::Bottom => {
            let panel = if d.place == Place::Top {
                egui::TopBottomPanel::top(strip_id)
            } else {
                egui::TopBottomPanel::bottom(strip_id)
            };
            panel
                .resizable(false)
                .exact_height(STRIP_H)
                .frame(egui::Frame::new().fill(fill))
                .show(ctx, |ui| {
                    clicked = bar_strip(ui, th, icons, d, &t, &name, &keys);
                });
        }
        Place::Window => {}
    }
    clicked
}

/// One button the whole width of the bar: the icon, the name and a chevron towards the room
/// the panel takes when it opens.
fn bar_strip(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    d: &PanelDef,
    t: &Text,
    name: &str,
    keys: &str,
) -> bool {
    let rect = ui.max_rect();
    let resp = ui.interact(rect, egui::Id::new(("ddc.panel_fold.bar", d.id)), Sense::click());
    let resp = widgets::once_a_press(resp);
    let label = t.name.clone();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
    let hot = resp.hovered() || resp.has_focus();
    let p = ui.painter_at(rect);
    if hot {
        p.rect_filled(rect.shrink2(vec2(2.0, 1.0)), th.radius("md"), th.hover_fill());
    }
    let ink = if hot { th.c("text.primary") } else { th.c("text.secondary") };
    let ic = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(16.0, 16.0));
    icons.paint(ui, d.icon, th.icon_px(), ic, ink);
    let shown = ddc_ui::rtl::display(name).into_owned();
    let galley = p.layout_no_wrap(shown, th.font(ddc_ui::theme::Role::Label), ink);
    let at = pos2(ic.right() + 8.0, rect.center().y - galley.size().y / 2.0);
    let end = at.x + galley.size().x;
    p.galley(at, galley, ink);
    let c = pos2(end + 16.0, rect.center().y);
    let down = if d.place == Place::Top { 2.0 } else { -2.0 };
    p.add(egui::Shape::line(
        vec![c + vec2(-4.0, -down), c + vec2(0.0, down), c + vec2(4.0, -down)],
        egui::Stroke::new(1.5, ink),
    ));
    carry_focus(d.id, &resp);
    widgets::rich_tooltip(resp, th, &t.tip, "", keys).clicked()
}

macro_rules! handlers {
    ($($f:ident => $id:literal),* $(,)?) => {
        $(fn $f(app: &mut EditorApp) { command(app, $id); })*
        pub fn register(app: &mut EditorApp) {
            $(app.register_command(concat!("ui.panel.fold.", $id), $f);)*
        }
    };
}

handlers! {
    h_ai_chat => "ai_chat",
    h_table => "table",
    h_help => "help",
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_commands_follow_the_id() {
        for (i, d) in PANELS.iter().enumerate() {
            assert!(PANELS[i + 1..].iter().all(|o| o.id != d.id), "{} twice", d.id);
            if d.listed() {
                assert_eq!(d.cmd, format!("ui.panel.fold.{}", d.id));
            }
        }
    }

    #[test]
    fn the_list_round_trips_and_drops_what_is_unknown() {
        let mut p = Prefs::default();
        p.panels_collapsed = vec!["help".into(), "table".into()];
        let back = Prefs::parse(&p.text());
        assert_eq!(back.panels_collapsed, p.panels_collapsed);
        assert_eq!(parse_list("table, nonsense,table,browser"), vec!["table".to_string()]);
        assert!(collapsed(&back, "table") && !collapsed(&back, "ai_chat"));
    }

    #[test]
    fn existing_panels_read_their_own_settings() {
        let mut p = Prefs::default();
        assert!(PANELS.iter().all(|d| !collapsed(&p, d.id)));
        p.browser_open = false;
        p.fold.options_bar = false;
        assert!(collapsed(&p, "browser") && collapsed(&p, "options") && !collapsed(&p, "props"));
    }
}
