// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Help window (F1): topic search on the left, the topic on the right (what it is, steps, keys, tips);
//! topic commands are buttons that run the command; links to other topics.
use crate::off_why::Why as _;
use crate::ui_kit as kit;
use ddc_ui::commands::os_keys;
use ddc_ui::help::{Block, Inline, Library, Topic, REQUIRED};
use ddc_ui::theme::{self, layout, space, Role};
use ddc_ui::widgets::table::{row_colors, RowState};
use ddc_ui::widgets::{self, Button, TextField};
use ddc_ui::{Catalog, Registry, Theme};
use egui::{self, Align, RichText, Sense, Vec2};
use crate::ui_kit::KitScroll;

/// Shortcut shown in the back button tooltip; the key itself is handled in `show`.
const BACK_KEYS: &str = "Alt+Left";
const SEARCH_ID: &str = "ddc.help.search";
/// Places outside the program (the same as in SUPPORT.md): text key and address.
pub(crate) const LINKS: [(&str, &str); 3] = [
    (
        "help_nav.help.guide",
        "https://github.com/datadrivenconstruction/OpenConstructionDesign/blob/main/docs/USER_GUIDE.md",
    ),
    (
        "help_nav.help.ask",
        "https://github.com/datadrivenconstruction/OpenConstructionDesign/discussions",
    ),
    (
        "help_nav.help.bug",
        "https://github.com/datadrivenconstruction/OpenConstructionDesign/issues/new/choose",
    ),
];

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    pub query: String,
    pub topic: Option<String>,
    /// Navigation history for "Back".
    pub back: Vec<String>,
    /// F1 was pressed: pick a topic by context this frame.
    pub want_context: bool,
    focus: bool,
}

/// An action from the help window, run by the host after the frame.
#[derive(Debug, PartialEq)]
pub enum Act {
    Run(String),
    /// Open a web page in the browser.
    Open(&'static str),
}

impl Panel {
    pub fn show_topic(&mut self, id: &str) {
        if self.topic.as_deref() != Some(id) {
            if let Some(cur) = self.topic.take() {
                self.back.push(cur);
            }
            self.topic = Some(id.to_string());
        }
        self.open = true;
    }
    pub fn focus_search(&mut self) {
        self.focus = true;
    }
    /// One step back in the history; false when there is nothing to go back to.
    pub fn go_back(&mut self) -> bool {
        match self.back.pop() {
            Some(prev) => {
                self.topic = Some(prev);
                true
            }
            None => false,
        }
    }
}

/// What a command chip shows: icon, label, shortcut keys, whether it can run and why not.
#[derive(Debug, Clone, PartialEq)]
pub struct ChipParts {
    pub icon: String,
    pub label: String,
    pub keys: String,
    pub enabled: bool,
    pub reason: String,
}

/// Chip of a command from a topic. An id the registry does not know gives a disabled chip with
/// the reason; a command without a drawn icon falls back to the help icon.
pub fn chip_parts(cat: &Catalog, reg: &Registry, id: &str) -> ChipParts {
    match reg.get(id) {
        None => ChipParts {
            icon: "warning".into(),
            label: id.into(),
            keys: String::new(),
            enabled: false,
            reason: cat.t("help_nav.help.unknown_cmd"),
        },
        Some(c) => {
            let (label, keys) = cmd_label(cat, reg, id);
            let icon = if ddc_ui::icons::source(&c.icon).is_some() {
                c.icon.clone()
            } else {
                "help".into()
            };
            ChipParts {
                icon,
                label,
                keys,
                enabled: true,
                reason: String::new(),
            }
        }
    }
}

/// Tooltip of the back button: title and shortcut in the kit's tooltip form.
pub fn back_tip(cat: &Catalog) -> String {
    format!("{}  ·  {BACK_KEYS}", cat.t("help_nav.help.back_tip"))
}

/// Hover text of a see-also link: the topic title, never its id.
pub fn see_hover(t: &Topic) -> &str {
    &t.title
}

/// Command chip: icon and label on a kit button, shortcut keycaps after it. Disabled chips
/// explain why in the tooltip. Returns true when the chip was clicked.
fn chip(ui: &mut egui::Ui, th: &Theme, p: &ChipParts) -> bool {
    let ctx = ui.ctx().clone();
    // the kit button shrinks to the rest of the row; its whole width makes the row wrap instead
    let whole = Button::secondary(&p.label).small().icon_width(ui, th);
    // the button sits in its own scope, which never wraps: the row breaks here when the chip
    // and its keycaps would run past the room, or the window grows to the unbroken row
    let keys_w = if p.enabled && !p.keys.is_empty() {
        ui.spacing().item_spacing.x + widgets::keycaps_width(ui.painter(), th, &p.keys)
    } else {
        0.0
    };
    let row_start = kit::at_row_start(ui);
    // a wrapping Ui reports the whole line as its available width; the rest is before the wrap
    if !row_start && ui.available_rect_before_wrap().width() < whole + keys_w {
        ui.end_row();
    }
    let resp = crate::off_why::greyed(ui, p.enabled, |ui| {
            widgets::with_icons(&ctx, |icons| {
                Button::secondary(&p.label)
                    .small()
                    .min_width(whole)
                    .show_icon(ui, th, icons, &p.icon)
            })
        })
        .inner.why_text(&p.reason);
    if p.enabled && !p.keys.is_empty() {
        ui.scope(|ui| widgets::keycap(ui, th, &p.keys));
    }
    if !p.enabled {
        widgets::rich_tooltip_reason(resp, th, &p.label, "", "", &p.reason);
        return false;
    }
    resp.clicked()
}

/// Selectable row of the topic list on the row tokens of the kit tables.
fn topic_row(ui: &mut egui::Ui, th: &Theme, title: &str, selected: bool) -> egui::Response {
    let size = Vec2::new(ui.available_width(), th.d().control);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let state = if selected {
        RowState::Selected
    } else {
        RowState::Normal
    };
    let (fill, text, _) = row_colors(th.sem(), state, resp.hovered());
    let enabled = ui.is_enabled();
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, selected, title)
    });
    ui.painter().rect_filled(rect, th.radius("sm"), fill);
    let inner = rect.shrink2(Vec2::new(space::SM, 0.0));
    let cut = widgets::text::paint_in(ui, inner, title, th.font(Role::Body), text, Align::Min);
    if cut {
        resp.on_hover_text(title)
    } else {
        resp
    }
}

/// A command label and its key (a chord or a two-letter one).
pub fn cmd_label(cat: &Catalog, reg: &Registry, id: &str) -> (String, String) {
    let keys = reg
        .get(id)
        .and_then(|c| c.shortcuts.first().cloned().or(c.mnemonic.clone()))
        .unwrap_or_default();
    (cat.t(&format!("cmd.{id}")), keys)
}

pub fn show(
    ctx: &egui::Context,
    p: &mut Panel,
    lib: &Library,
    cat: &Catalog,
    reg: &Registry,
    acts: &mut Vec<Act>,
) {
    if !p.open {
        return;
    }
    let mut open = true;
    let mut go: Option<String> = None;
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowLeft)) {
        p.go_back();
    }
    kit::Dialog::new("help", cat.t("help.title"), kit::DialogSize::Wide)
        .open(&mut open)
        .show(ctx, |ui| {
            let th = theme::of(ui.ctx());
            // the window keeps to the screen whatever a topic holds: columns are sized from
            // this width and never from what the rows ask for
            let total = ui.available_width().min(ui.ctx().screen_rect().width() - 64.0);
            ui.set_max_width(total.max(layout::PROP_KEY_MAX));
            ui.horizontal_wrapped(|ui| {
                let can_back = !p.back.is_empty();
                if widgets::glyph_button(ui, "arrow-left", can_back, &back_tip(cat)).clicked() {
                    p.go_back();
                }
                let hint = cat.t("help.search");
                let name = cat.t("help_nav.help.search_label");
                let field_id = egui::Id::new(SEARCH_ID);
                TextField::new(&mut p.query)
                    .id(field_id)
                    .hint(&hint)
                    .width(layout::PROP_KEY_MAX)
                    .labelled_by(egui::Id::new("ddc.help.search.label"), &name)
                    .show(ui, &th);
                if std::mem::take(&mut p.focus) {
                    ui.memory_mut(|m| m.request_focus(field_id));
                }
                for id in [
                    "help.tutorial",
                    "help.sample",
                    "help.reference",
                    "help.whats_new",
                    "ui.onboarding",
                ] {
                    if chip(ui, &th, &chip_parts(cat, reg, id)) {
                        acts.push(Act::Run(id.into()));
                    }
                }
                let tour = ChipParts {
                    icon: "help".into(),
                    label: cat.t("ui_tour.chip"),
                    keys: String::new(),
                    enabled: true,
                    reason: String::new(),
                };
                if chip(ui, &th, &tour) {
                    super::ui_tour::start();
                }
                for (key, url) in LINKS {
                    let parts = ChipParts {
                        icon: "help".into(),
                        label: cat.t(key),
                        keys: String::new(),
                        enabled: true,
                        reason: String::new(),
                    };
                    if chip(ui, &th, &parts) {
                        acts.push(Act::Open(url));
                    }
                }
                let feedback = ChipParts {
                    icon: "issues".into(),
                    label: cat.t("feedback.button"),
                    keys: String::new(),
                    enabled: true,
                    reason: String::new(),
                };
                if chip(ui, &th, &feedback) {
                    acts.push(Act::Run(crate::shell::feedback_win::COMMAND.into()));
                }
            });
            if !ddc_ui::help::has_help(cat.lang) {
                ui.label(th.rich(Role::Caption, &cat.t("help_nav.help.english_only")));
            }
            ui.separator();
            let h = ui.available_height();
            let list_w = layout::PROP_KEY_MAX + layout::PROP_KEY_MIN;
            ui.horizontal_top(|ui| {
                crate::ui_kit::column(ui, |ui| {
                    // wide enough for the longest topic title in both languages
                    ui.set_width(list_w);
                    // rows stay out of the topic beside them
                    let x = ui.max_rect().x_range().expand(ui.visuals().clip_rect_margin);
                    let clip = ui.clip_rect();
                    ui.set_clip_rect(clip.intersect(egui::Rect::from_x_y_ranges(x, clip.y_range())));
                    egui::ScrollArea::vertical()
                        .id_salt("ddc.help.list")
                        .max_height(h)
                        .auto_shrink([false, false])
                        .kit_show(ui, |ui| {
                            let found = lib.search(&p.query);
                            if found.is_empty() {
                                let msg = th.rich(Role::Body, &cat.t("help.empty"));
                                ui.label(msg.color(th.c("text.secondary")));
                            }
                            ui.spacing_mut().item_spacing.y = space::XXS;
                            for t in found {
                                let on = p.topic.as_deref() == Some(t.id.as_str());
                                if topic_row(ui, &th, &t.title, on).clicked() && !on {
                                    go = Some(t.id.clone());
                                }
                            }
                        });
                });
                // egui's own takes 6 points: the row outgrew the window and widened it each frame
                ui.add(egui::Separator::default().vertical().spacing(DIVIDER_W));
                crate::ui_kit::column(ui, |ui| {
                    // what the list and the divider left, or the far edge of the topic is cut
                    ui.set_width(ui.available_width().max(layout::PROP_KEY_MIN));
                    egui::ScrollArea::vertical()
                        .id_salt("ddc.help.body")
                        .max_height(h)
                        .auto_shrink([false, false])
                        .kit_show(ui, |ui| {
                            let topic = p
                                .topic
                                .as_deref()
                                .and_then(|id| lib.get(id))
                                .or_else(|| lib.get("interface"))
                                .or(lib.topics.first());
                            if let Some(t) = topic {
                                if let Some(id) = body(ui, t, lib, cat, reg, acts) {
                                    go = Some(id);
                                }
                            }
                        });
                });
            });
        });
    if let Some(id) = go {
        p.show_topic(&id);
    }
    if !open {
        p.open = false;
    }
}

/// Width of the line between the list and the topic.
const DIVIDER_W: f32 = 1.0;

/// A whole topic; returns the topic whose link was clicked.
pub fn body(
    ui: &mut egui::Ui,
    t: &Topic,
    lib: &Library,
    cat: &Catalog,
    reg: &Registry,
    acts: &mut Vec<Act>,
) -> Option<String> {
    // a topic shown in English reads left to right in a mirrored window too
    if !ddc_ui::help::has_help(cat.lang) && ui.layout().prefer_right_to_left() {
        let english = egui::Layout::top_down(egui::Align::Min);
        return ui.with_layout(english, |ui| body(ui, t, lib, cat, reg, acts)).inner;
    }
    let mut go = None;
    let th = theme::of(ui.ctx());
    ui.heading(&t.title);
    ui.add_space(space::XS);
    for b in &t.blocks {
        match b {
            Block::Heading(h) => {
                ui.add_space(space::SM);
                let text = if REQUIRED.contains(&h.as_str()) {
                    cat.t(&format!("help.sec.{h}"))
                } else {
                    h.clone()
                };
                ui.label(
                    RichText::new(text)
                        .strong()
                        .size(ddc_ui::theme::type_size::TITLE),
                );
            }
            Block::Para(s) => {
                if let Some(id) = spans(ui, None, s, lib, cat, reg, acts) {
                    go = Some(id);
                }
            }
            Block::Step(n, s) => {
                if let Some(id) = spans(ui, Some(format!("{n}.")), s, lib, cat, reg, acts) {
                    go = Some(id);
                }
            }
            Block::Bullet(s) => {
                if let Some(id) = spans(ui, Some("•".into()), s, lib, cat, reg, acts) {
                    go = Some(id);
                }
            }
        }
    }
    if !t.commands.is_empty() {
        ui.add_space(space::MD);
        ui.label(
            RichText::new(cat.t("help.commands"))
                .strong()
                .size(ddc_ui::theme::type_size::TITLE),
        );
        ui.horizontal_wrapped(|ui| {
            for id in &t.commands {
                if chip(ui, &th, &chip_parts(cat, reg, id)) {
                    acts.push(Act::Run(id.clone()));
                }
            }
        });
    }
    let see: Vec<&Topic> = t.see.iter().filter_map(|id| lib.get(id)).collect();
    if !see.is_empty() {
        ui.add_space(space::MD);
        ui.label(
            RichText::new(cat.t("help.see"))
                .strong()
                .size(ddc_ui::theme::type_size::TITLE),
        );
        ui.horizontal_wrapped(|ui| {
            for s in see {
                let r = Button::quiet(&s.title).small().show(ui, &th);
                if r.on_hover_text(see_hover(s)).clicked() {
                    go = Some(s.id.clone());
                }
            }
        });
    }
    go
}

/// The pieces a right-to-left line flows as, each with "a space stands before it": every word on
/// its own, a run of left-to-right words together so they keep their order.
fn words(t: &str) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let (mut spaced, mut ltr_before) = (false, false);
    for (i, w) in t.split(' ').enumerate() {
        spaced |= i > 0;
        if w.is_empty() {
            continue;
        }
        let ltr = !ddc_ui::rtl::contains_rtl(w);
        match out.last_mut() {
            Some(last) if ltr && ltr_before && spaced => {
                last.1.push(' ');
                last.1.push_str(w);
            }
            _ => out.push((spaced, w.to_string())),
        }
        (spaced, ltr_before) = (false, ltr);
    }
    out
}

/// Text and bold runs of a line. Right to left a wrapped label would stand apart from the caps
/// around it, so the words are laid one by one; `space` carries to what follows.
fn flow(ui: &mut egui::Ui, t: &str, strong: bool, turned: bool, space: &mut bool) {
    let rich = |s: String| if strong { RichText::new(s).strong() } else { RichText::new(s) };
    if !turned {
        ui.label(rich(t.to_string()));
        return;
    }
    for (before, w) in words(t) {
        gap(ui, before || *space);
        *space = false;
        // shaped before it is measured, or the joined letters leave holes between words; a word
        // with no right-to-left letter still needs its brackets and full stop on the right side
        let w = if ddc_ui::rtl::contains_rtl(&w) {
            ddc_ui::rtl::display_for(&w, true).into_owned()
        } else {
            ddc_ui::rtl::reorder_line(&w, true)
        };
        ui.add(egui::Label::new(rich(w)).wrap_mode(egui::TextWrapMode::Extend));
    }
    *space |= t.ends_with(' ');
}

fn gap(ui: &mut egui::Ui, wanted: bool) {
    if wanted && !kit::at_row_start(ui) {
        space_in_row(ui);
    }
}

/// A space only where the row has room for it: egui widens the column by what does not fit, and
/// every later row runs that much further past the window's edge.
fn space_in_row(ui: &mut egui::Ui) {
    if ui.available_rect_before_wrap().width() > space::XS {
        ui.add_space(space::XS);
    }
}

/// A markup line: text wraps, commands are buttons, topics are links.
fn spans(
    ui: &mut egui::Ui,
    lead: Option<String>,
    s: &[Inline],
    lib: &Library,
    cat: &Catalog,
    reg: &Registry,
    acts: &mut Vec<Act>,
) -> Option<String> {
    // read right to left a long text takes lines of its own: the mark stands beside its column
    let turned = ui.layout().prefer_right_to_left();
    if let Some(l) = lead.as_ref().filter(|_| turned) {
        return ui
            .horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = space::XS;
                ui.label(RichText::new(l).strong());
                kit::column(ui, |ui| spans(ui, None, s, lib, cat, reg, acts)).inner
            })
            .inner;
    }
    let mut go = None;
    let th = theme::of(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if let Some(l) = lead {
            ui.label(RichText::new(format!("{l} ")).strong());
        }
        let mut spaced = false;
        for x in s {
            if !matches!(x, Inline::Text(_) | Inline::Bold(_)) {
                gap(ui, std::mem::take(&mut spaced));
            }
            match x {
                Inline::Text(t) => flow(ui, &os_keys(t), false, turned, &mut spaced),
                Inline::Bold(t) => flow(ui, &os_keys(t), true, turned, &mut spaced),
                Inline::Key(k) => {
                    // the caps sit in a scope of their own, which never wraps
                    let w = widgets::keycaps_width(ui.painter(), &th, k);
                    if !kit::at_row_start(ui) && ui.available_rect_before_wrap().width() < w {
                        ui.end_row();
                    }
                    ui.scope(|ui| widgets::keycap(ui, &th, k));
                }
                Inline::Cmd(id) => {
                    space_in_row(ui);
                    if chip(ui, &th, &chip_parts(cat, reg, id)) {
                        acts.push(Act::Run(id.clone()));
                    }
                    space_in_row(ui);
                }
                Inline::Topic(id) => {
                    let title = lib.get(id).map_or(id.as_str(), |t| t.title.as_str());
                    if crate::ui_kit::link(ui, title).clicked() {
                        go = Some(id.clone());
                    }
                }
            }
        }
    });
    go
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::widgets::split_tip;
    use ddc_ui::Lang;

    fn langs() -> [Catalog; 2] {
        [Catalog::new(Lang::En), Catalog::new(Lang::Ru)]
    }

    #[test]
    fn unknown_command_gives_a_disabled_chip_with_a_reason() {
        let reg = Registry::builtin();
        for cat in langs() {
            let p = chip_parts(&cat, &reg, "no.such.command");
            assert!(!p.enabled);
            assert_eq!(p.label, "no.such.command");
            assert!(p.keys.is_empty());
            assert_ne!(p.reason, "help_nav.help.unknown_cmd", "string is translated");
            assert!(!p.reason.is_empty());
            assert!(ddc_ui::icons::source(&p.icon).is_some());
        }
    }

    #[test]
    fn known_command_chip_takes_keys_from_the_registry() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let c = reg
            .all()
            .iter()
            .find(|c| !c.shortcuts.is_empty())
            .expect("a command with a shortcut");
        let p = chip_parts(&cat, &reg, &c.id);
        assert!(p.enabled && p.reason.is_empty());
        assert_eq!(p.keys, c.shortcuts[0]);
        assert_eq!(p.label, cat.t(&format!("cmd.{}", c.id)));
    }

    #[test]
    fn every_chip_icon_is_drawn() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        for c in reg.all() {
            let p = chip_parts(&cat, &reg, &c.id);
            assert!(ddc_ui::icons::source(&p.icon).is_some(), "{}", c.id);
        }
    }

    #[test]
    fn every_command_of_a_topic_makes_an_enabled_chip() {
        let reg = Registry::builtin();
        for cat in langs() {
            let lib = Library::builtin(cat.lang);
            for t in &lib.topics {
                for id in &t.commands {
                    assert!(chip_parts(&cat, &reg, id).enabled, "{}: {id}", t.id);
                }
            }
        }
    }

    #[test]
    fn back_walks_the_history_and_stops_at_its_start() {
        let mut p = Panel::default();
        assert!(!p.go_back());
        p.show_topic("a");
        p.show_topic("b");
        p.show_topic("b");
        assert_eq!(p.back, vec!["a".to_string()]);
        assert!(p.go_back());
        assert_eq!(p.topic.as_deref(), Some("a"));
        assert!(!p.go_back());
        assert_eq!(p.topic.as_deref(), Some("a"));
    }

    #[test]
    fn back_tip_names_the_shortcut() {
        for cat in langs() {
            let tip = back_tip(&cat);
            let (title, keys) = split_tip(&tip);
            assert_eq!(title, cat.t("help_nav.help.back_tip"));
            assert_ne!(title, "help_nav.help.back_tip", "string is translated");
            assert_eq!(keys, "Alt+Left");
        }
    }

    #[test]
    fn see_also_hover_is_the_title_not_the_id() {
        let lib = Library::builtin(Lang::En);
        let mut n = 0;
        for t in &lib.topics {
            for s in t.see.iter().filter_map(|id| lib.get(id)) {
                assert_eq!(see_hover(s), s.title);
                assert_ne!(see_hover(s), s.id);
                n += 1;
            }
        }
        assert!(n > 0, "the library has see-also links");
    }

    /// On a Mac neither a help page nor the key editor names Ctrl; elsewhere both do.
    #[test]
    fn help_and_the_key_editor_name_the_mac_key() {
        use crate::quick::keys_win::{chord_label, conflict_text};
        use ddc_ui::keymap::KeyConflict;
        let drawn = |mac: bool| {
            let cat = Catalog::new(Lang::En);
            let lib = Library::builtin(Lang::En);
            let reg = Registry::builtin();
            let ctx = theme::headless_ctx();
            let app = crate::shell::EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, "test".into());
            ddc_ui::commands::KEYBOARD_HERE.with(|k| k.set(Some((mac, Lang::En))));
            let line = [
                Inline::Text("Press Ctrl+K here".into()),
                Inline::Bold("Ctrl+Z".into()),
                Inline::Key("Ctrl".into()),
                Inline::Key("Ctrl+O".into()),
            ];
            let out = ctx.run(egui::RawInput::default(), |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    spans(ui, None, &line, &lib, &cat, &reg, &mut vec![]);
                });
            });
            let mut all: Vec<String> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect();
            assert!(!all.is_empty(), "nothing is drawn");
            all.push(chord_label(&cat, false, "Ctrl+Shift+Z / Ctrl+Y"));
            all.push(conflict_text(&app, &KeyConflict::Reserved { cmd: "app.history".into(), key: "Ctrl+K".into() }));
            ddc_ui::commands::KEYBOARD_HERE.with(|k| k.set(None));
            all
        };
        let mac = drawn(true);
        assert!(mac.iter().all(|t| !t.contains("Ctrl")), "{mac:?}");
        assert!(mac.iter().filter(|t| t.contains("Cmd")).count() >= 6, "{mac:?}");
        let pc = drawn(false);
        assert!(pc.iter().all(|t| !t.contains("Cmd")), "{pc:?}");
        assert!(pc.iter().filter(|t| t.contains("Ctrl")).count() >= 6, "{pc:?}");
    }

    /// The mark of a list entry stands on the first line of its text, on the side reading starts
    /// from, however long the text is.
    #[test]
    fn the_mark_of_a_long_entry_stands_beside_its_first_line() {
        let word = |lang| if lang == Lang::Ar { "\u{62c}\u{62f}\u{627}\u{631}" } else { "wall" };
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            let (cat, lib, reg) = (Catalog::new(lang), Library::builtin(Lang::En), Registry::builtin());
            for words in [2, 60] {
                let line = [Inline::Text(vec![word(lang); words].join(" "))];
                let ctx = theme::headless_ctx();
                let out = ctx.run(egui::RawInput::default(), |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        ui.set_width(320.0);
                        let side = if lang.is_rtl() { egui::Align::Max } else { egui::Align::Min };
                        ui.with_layout(egui::Layout::top_down(side), |ui| {
                            spans(ui, Some("\u{2022}".into()), &line, &lib, &cat, &reg, &mut vec![]);
                        });
                    });
                });
                let texts: Vec<(bool, egui::Rect)> = (out.shapes.iter())
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => {
                            // a wrapped text starts its first row after what stands before it
                            let first = t.galley.rows.first()?;
                            let mut row = first.rect().translate(t.pos.to_vec2());
                            let x = t.pos.x + first.pos.x;
                            (row.min.x, row.max.x) = (x + first.glyphs.first()?.pos.x, x + first.glyphs.last()?.max_x());
                            Some((t.galley.text().trim() == "\u{2022}", row))
                        }
                        _ => None,
                    })
                    .collect();
                let mark = texts.iter().find(|t| t.0).expect("the mark").1;
                let text = texts.iter().find(|t| !t.0).expect("the text").1;
                let tag = format!("{lang:?} {words} words: mark {mark:?} text {text:?}");
                assert!((mark.center().y - text.center().y).abs() < 4.0, "{tag}");
                assert!(if lang.is_rtl() { mark.left() >= text.right() - 1.0 } else { mark.right() <= text.left() + 1.0 }, "{tag}");
            }
        }
    }

    /// Words and caps of an Arabic line share its rows in reading order.
    #[test]
    fn a_right_to_left_line_flows_around_its_keys() {
        let ar = "\u{62c}\u{62f}\u{627}\u{631}";
        let line = [
            Inline::Text(format!("{} ", vec![ar; 12].join(" "))),
            Inline::Key("Ctrl".into()),
            Inline::Text(format!(" {}", vec![ar; 30].join(" "))),
        ];
        let (cat, lib, reg) = (Catalog::new(Lang::Ar), Library::builtin(Lang::En), Registry::builtin());
        let ctx = theme::headless_ctx();
        let out = ctx.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                ui.set_width(320.0);
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    spans(ui, None, &line, &lib, &cat, &reg, &mut vec![]);
                });
            });
        });
        let texts: Vec<(usize, egui::Rect, String)> = (out.shapes.iter())
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.rows.len(), t.galley.rect.translate(t.pos.to_vec2()), t.galley.text().to_string()))
                }
                _ => None,
            })
            .collect();
        assert!(texts.iter().all(|t| t.0 == 1), "a word wraps inside itself: {texts:?}");
        let unjoined = |t: &str| t.chars().any(|c| ('\u{621}'..='\u{64a}').contains(&c));
        assert!(!texts.iter().any(|t| unjoined(&t.2)), "measured before shaping: {texts:?}");
        let cap = texts.iter().position(|t| t.2 == "Ctrl").expect("the cap");
        let (before, at) = (&texts[cap - 1].1, &texts[cap].1);
        assert!((before.center().y - at.center().y).abs() < 6.0, "{before:?} {at:?}");
        assert!(at.right() <= before.left(), "the cap follows the word before it: {before:?} {at:?}");
    }

    #[test]
    fn a_topic_in_english_reads_left_to_right_in_a_mirrored_window() {
        let (cat, lib, reg) = (Catalog::new(Lang::He), Library::builtin(Lang::He), Registry::builtin());
        let topic = lib.search("").into_iter().next().expect("a topic");
        let ctx = theme::headless_ctx();
        let mut left = 0.0;
        let out = ctx.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                ui.set_width(600.0);
                left = ui.max_rect().left();
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    body(ui, topic, &lib, &cat, &reg, &mut vec![]);
                });
            });
        });
        let title = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == topic.title => Some(t.galley.rect.translate(t.pos.to_vec2())),
            _ => None,
        });
        let title = title.expect("the title");
        assert!((title.left() - left).abs() < 1.0, "{title:?} from {left}");
    }

    #[test]
    fn a_mirrored_help_window_cuts_no_topic_line() {
        let (cat, lib, reg) = (Catalog::new(Lang::He), Library::builtin(Lang::He), Registry::builtin());
        let title = lib.get("interface").expect("the default topic").title.clone();
        let mut p = Panel::default();
        p.open = true;
        let ctx = crate::layout_contract::font_ctx();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        let mut seen = Vec::new();
        for _ in 0..4 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let out = ctx.run(input, |c| show(c, &mut p, &lib, &cat, &reg, &mut vec![]));
            seen = (out.shapes.iter())
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == title => Some((t.pos.x, s.clip_rect.left())),
                    _ => None,
                })
                .collect();
        }
        assert!(!seen.is_empty(), "the topic is drawn");
        assert!(seen.iter().all(|(text, clip)| text >= clip), "cut at the left: {seen:?}");
    }

    #[test]
    fn a_left_to_right_run_stays_one_piece() {
        let got = words("\u{62c} MCP server, \u{62f} ");
        let want = [(false, "\u{62c}"), (true, "MCP server,"), (true, "\u{62f}")];
        assert_eq!(got, want.map(|(b, w)| (b, w.to_string())).to_vec());
    }

    #[test]
    fn panel_has_no_raw_egui_controls() {
        let src = include_str!("panel.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        for raw in [
            "small_button(",
            "selectable_label(",
            "egui::Button::new(",
            "ui.button(",
            "TextEdit::singleline(",
            "desired_width(",
            "add_space(4.0",
            "add_space(8.0",
            "add_space(10.0",
        ] {
            assert!(!prod.contains(raw), "raw control left: {raw}");
        }
    }
}
