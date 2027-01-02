// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedule toolbar on the design kit: category tabs with counts, icon buttons with tooltips,
//! kit menus (columns, groups, formulas, export), phase dropdown and the "N of M shown" chip.
//! What the bar offers in each state is a pure function (`toolbar_items`, `visible_tabs`), so it is
//! tested without a frame.

use crate::off_why::Why as _;
use super::*;
use ddc_ui::theme::{control, space};
use ddc_ui::widgets::{self, Button, MenuTone, Tone};

/// A control of the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Filter,
    Columns,
    Groups,
    Formulas,
    Format,
    Phase,
    Copy,
    Import,
    Export,
}

/// One control as the current state allows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolItem {
    pub id: Tool,
    pub enabled: bool,
    /// Catalog key of the tooltip body.
    pub tip_key: &'static str,
    /// Catalog key of the line shown while the control is disabled.
    pub reason_key: Option<&'static str>,
}

impl Tool {
    /// Catalog key of the name (tooltip title and menu button text).
    pub fn label_key(self) -> &'static str {
        match self {
            Tool::Filter => "sch.ui.filter",
            Tool::Columns => "sch.ui.columns",
            Tool::Groups => "sch.ui.groups",
            Tool::Formulas => "sch.ui.formulas",
            Tool::Format => "sch.fmt.title",
            Tool::Phase => "sched_toolbar.phase",
            Tool::Copy => "sch.ui.copy",
            Tool::Import => "sched_import.import",
            Tool::Export => "sch.ui.export",
        }
    }

    pub fn icon(self) -> Option<&'static str> {
        match self {
            Tool::Filter => Some("filter"),
            Tool::Columns => Some("table"),
            Tool::Groups => Some("group"),
            Tool::Formulas | Tool::Format => None,
            Tool::Phase => Some("phases"),
            Tool::Copy => Some("copy"),
            Tool::Import => Some("import"),
            Tool::Export => Some("save-as"),
        }
    }

    /// Shortcut shown in the tooltip.
    pub fn keys(self) -> &'static str {
        match self {
            Tool::Copy => "Ctrl+C",
            _ => "",
        }
    }

    /// Controls at the far end of the bar: file actions.
    pub fn trailing(self) -> bool {
        matches!(self, Tool::Copy | Tool::Import | Tool::Export)
    }

    pub const ALL: [Tool; 9] = [
        Tool::Filter,
        Tool::Columns,
        Tool::Groups,
        Tool::Formulas,
        Tool::Format,
        Tool::Phase,
        Tool::Copy,
        Tool::Import,
        Tool::Export,
    ];
}

/// The bar in reading order: view controls, then file actions (the last three sit at the far end).
/// Phase appears only when the model has phases. A control that needs a table is disabled without
/// one; Import waits for a running file dialog, Export for a running save dialog.
pub fn toolbar_items(
    has_table: bool,
    has_phases: bool,
    saving: bool,
    opening: bool,
) -> Vec<ToolItem> {
    let mut v = Vec::new();
    for id in Tool::ALL {
        if id == Tool::Phase && !has_phases {
            continue;
        }
        let (tip_key, needs_table) = match id {
            Tool::Filter => ("sched_toolbar.filter_tip", false),
            Tool::Columns => ("sched_toolbar.columns_tip", true),
            Tool::Groups => ("sched_toolbar.groups_tip", true),
            Tool::Formulas => ("sched_toolbar.formulas_tip", true),
            Tool::Format => ("sch.fmt.tip", true),
            Tool::Phase => ("sched_toolbar.phase_tip", true),
            Tool::Copy => ("sched_toolbar.copy_tip", true),
            Tool::Import => ("sched_toolbar.import_tip", true),
            Tool::Export => ("sched_toolbar.export_tip", false),
        };
        let reason_key = if needs_table && !has_table {
            Some("sched_toolbar.need_table")
        } else if id == Tool::Import && opening {
            Some("sched_toolbar.busy_open")
        } else if id == Tool::Export && saving {
            Some("sched_toolbar.busy_save")
        } else {
            None
        };
        v.push(ToolItem {
            id,
            enabled: reason_key.is_none(),
            tip_key,
            reason_key,
        });
    }
    v
}

/// Category tabs shown: the basic ones, and the others that have rows or are current.
pub fn visible_tabs(cur: Cat, counts: &[usize]) -> Vec<(Cat, usize)> {
    Cat::ALL
        .iter()
        .enumerate()
        .filter_map(|(k, c)| {
            let n = counts.get(k).copied().unwrap_or(0);
            (c.basic() || n > 0 || *c == cur).then_some((*c, n))
        })
        .collect()
}

/// Phase choices in the dropdown order: all, "in phase" per phase, "demolished in" per phase.
pub fn phase_options(phases: &[(i64, String)]) -> Vec<PhaseMode> {
    let mut v = vec![PhaseMode::All];
    v.extend(phases.iter().map(|(id, _)| PhaseMode::In(*id)));
    v.extend(phases.iter().map(|(id, _)| PhaseMode::Demolished(*id)));
    v
}

/// Whether any column filter has text.
pub fn filters_active(filters: &[String]) -> bool {
    filters.iter().any(|f| !f.trim().is_empty())
}

const CALC_KINDS: [Kind; 6] = [
    Kind::Num,
    Kind::Len,
    Kind::Area,
    Kind::Vol,
    Kind::Int,
    Kind::Pct,
];

fn tool_tip(
    resp: egui::Response,
    th: &Theme,
    it: &ToolItem,
    title: &str,
) -> egui::Response {
    let desc = crate::tr(it.tip_key, &[]);
    let reason = match (it.enabled, it.reason_key) {
        (false, Some(k)) => crate::tr(k, &[]),
        _ => String::new(),
    };
    widgets::rich_tooltip_reason(resp, th, title, &desc, it.id.keys(), &reason)
}

/// Quiet button with the tool's icon that opens a menu.
fn menu_trigger(ui: &mut egui::Ui, th: &Theme, it: &ToolItem, label: &str) -> egui::Response {
    let ctx = ui.ctx().clone();
    let r = crate::off_why::greyed(ui, it.enabled, |ui| {
            widgets::with_icons(&ctx, |icons| {
                let b = Button::quiet(label).small();
                match it.id.icon() {
                    Some(n) => b.show_icon(ui, th, icons, n),
                    None => b.show(ui, th),
                }
            })
        })
        .inner.why_text(&it.reason_key.map(|k| crate::tr(k, &[])).unwrap_or_default());
    tool_tip(r, th, it, label)
}

/// Square icon button; `on` fills it for a toggle that is active.
fn icon_tool(
    ui: &mut egui::Ui,
    th: &Theme,
    it: &ToolItem,
    on: bool,
    title: &str,
) -> egui::Response {
    let ctx = ui.ctx().clone();
    let icon = it.id.icon().unwrap_or("close");
    let r = crate::off_why::greyed(ui, it.enabled, |ui| {
            widgets::with_icons(&ctx, |icons| {
                widgets::icon_button(ui, icons, th, icon, on, "")
            })
        })
        .inner.why_text(&it.reason_key.map(|k| crate::tr(k, &[])).unwrap_or_default());
    tool_tip(r, th, it, title)
}

/// Icon button of the view bar with its tooltip and, while disabled, the reason.
fn bar_icon(
    ui: &mut egui::Ui,
    th: &Theme,
    icon: &str,
    enabled: bool,
    title: &str,
    desc: &str,
    reason: &str,
) -> egui::Response {
    let ctx = ui.ctx().clone();
    let r = crate::off_why::greyed(ui, enabled, |ui| {
            widgets::with_icons(&ctx, |icons| widgets::icon_button(ui, icons, th, icon, false, ""))
        })
        .inner.why_text(reason);
    let reason = if enabled { "" } else { reason };
    widgets::rich_tooltip_reason(r, th, title, desc, "", reason)
}

fn scope_button(text: &str) -> Button<'_> {
    Button::secondary(text).small().menu()
}

/// A button naming the levels a schedule lists; its menu picks the whole building or ticked
/// levels. The new scope, when one was picked.
pub(crate) fn scope_menu(
    ui: &mut egui::Ui,
    lang: ddc_ui::i18n::Lang,
    text: &str,
    hover: &str,
    levels: &[(i64, String)],
    scope: &Scope,
) -> Option<Scope> {
    let mut new = None;
    let th = ddc_ui::theme::of(ui.ctx());
    let button = scope_button(text);
    // a cut label brings its own tooltip with the whole text
    let r = match hover == text {
        true => button.show(ui, &th),
        false => button.tooltip(hover, "").show(ui, &th),
    };
    drop_menu(&r, lang.is_rtl(), false, |ui| {
        let all = tl(lang, "shv.scope_all");
        if ddc_ui::widgets::radio(ui, &th, *scope == Scope::Building, &all).clicked() {
            new = Some(Scope::Building);
        }
        for (id, name) in levels {
            let mut ids = match scope {
                Scope::Levels(v) => v.clone(),
                Scope::Building => vec![],
            };
            let mut on = ids.contains(id);
            if ddc_ui::widgets::checkbox(ui, &th, &mut on, name).changed() {
                ids.retain(|x| x != id);
                ids.extend(on.then_some(*id));
                new = Some(match ids.is_empty() {
                    true => Scope::Building,
                    false => Scope::Levels(ids),
                });
            }
        }
    });
    new
}

/// The menu under a button of a bar: from the button's right edge, its lines too, when the
/// language `turned` reads from there.
fn drop_menu<R>(
    resp: &egui::Response,
    turned: bool,
    keep_open: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let mut menu = egui::Popup::menu(resp).align(widgets::ribbon::popup_align(turned));
    if keep_open {
        menu = menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    }
    let shown = menu.show(|ui| if turned { crate::ui_kit::mirrored_menu(ui, add) } else { add(ui) });
    shown.map(|r| r.inner)
}

impl View {
    /// Category tabs; the category picked this frame, if it changed.
    pub(super) fn tabs_row(&mut self, ui: &mut egui::Ui, th: &Theme) -> Option<Cat> {
        let tabs = visible_tabs(self.cat, &self.counts);
        let labels: Vec<String> = tabs
            .iter()
            .map(|(c, n)| format!("{} {}", c.title(), fmt_num(*n as f64, 0)))
            .collect();
        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut sel = tabs.iter().position(|(c, _)| *c == self.cat).unwrap_or(0);
        widgets::tab_scroll(ui, th, &names, &mut sel)
            .and_then(|i| tabs.get(i))
            .map(|(c, _)| *c)
            .filter(|c| *c != self.cat)
    }

    /// Far end of the tab row, from the edge inwards: close, show in the view, the schedule view.
    pub(super) fn view_bar(&mut self, ui: &mut egui::Ui, th: &Theme, sel: &[Sel], acts: &mut Vec<Action>) {
        let rows: Vec<Sel> = match self.table.as_ref().filter(|t| t.cat == self.cat) {
            Some(tb) => tb
                .rows
                .iter()
                .filter_map(|r| r.sel)
                .filter(|s| sel.contains(s))
                .collect(),
            None => vec![],
        };
        let t = |k: &str| crate::tr(k, &[]);
        if bar_icon(ui, th, "close", true, &t("schv.close"), &t("schv.close_tip"), "").clicked() {
            acts.push(Action::Close);
        }
        if crate::shell::panel_fold::chevron_tr(ui, th, "table") {
            acts.push(Action::Fold);
        }
        let show = bar_icon(ui, th, "zoom-sel", !rows.is_empty(), &t("schv.show"), &t("schv.show_tip"), &t("schv.show_none"));
        if show.clicked() {
            acts.push(Action::Show(rows));
        }
        ui.add_space(space::XS);
        match (&self.view_head, self.open_view.as_ref()) {
            (Some((name, changed)), Some((key, _))) => {
                let desc = crate::tr("schv.save_tip", &[("name", name)]);
                let r = bar_icon(ui, th, "save", *changed, &t("schv.save"), &desc, &t("schv.save_none"));
                if r.clicked() {
                    acts.push(Action::UpdateView(key.clone()));
                }
                let chip = crate::tr("schv.shown", &[("name", name)]);
                widgets::badge(ui, th, &chip, Tone::Neutral).on_hover_text(t("schv.shown_tip"));
            }
            _ => {
                let r = bar_icon(ui, th, "view-save", self.table.is_some(), &t("schv.save_new"), &t("schv.save_new_tip"), &t("sched_toolbar.need_table"));
                if r.clicked() {
                    acts.push(Action::SaveView);
                }
            }
        }
        ui.add_space(space::SM);
    }

    /// Actions row. Menus may change grouping (`dirty`) or formulas (`key` reset).
    pub(super) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        u: Units,
        acts: &mut Vec<Action>,
    ) {
        let (cols, phases) = self
            .table
            .as_ref()
            .map(|t| (t.cols.clone(), t.phases.clone()))
            .unwrap_or_default();
        let items = toolbar_items(
            self.table.is_some(),
            !phases.is_empty(),
            self.save_rx.is_some(),
            self.open_rx.is_some(),
        );
        let ti = self.cat.index();
        let mut rebuild = false;
        let (near, far) = sides(self.lang.is_rtl());
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let (mut narrow, mut level_below, mut level_w) = (false, false, 0.0);
        ui.allocate_ui_with_layout(row, near, |ui| {
            for it in items.iter().filter(|i| !i.id.trailing()) {
                let title = crate::tr(it.id.label_key(), &[]);
                match it.id {
                    Tool::Filter => {
                        if icon_tool(ui, th, it, self.show_filters, &title).clicked() {
                            self.show_filters = !self.show_filters;
                        }
                    }
                    Tool::Columns => {
                        let r = menu_trigger(ui, th, it, &title);
                        self.columns_menu(&r, th, &cols, u);
                    }
                    Tool::Groups => {
                        let n = self.tabs[ti].group.len();
                        let label = if n == 0 {
                            title.clone()
                        } else {
                            crate::tr("sch.ui.groups_n", &[("n", &n.to_string())])
                        };
                        let r = menu_trigger(ui, th, it, &label);
                        self.groups_menu(&r, th, &cols, u);
                    }
                    Tool::Formulas => {
                        let r = menu_trigger(ui, th, it, &title);
                        rebuild |= self.formulas_menu(&r, th, &cols, u);
                    }
                    Tool::Format => {
                        let label = match self.tabs[ti].format.len() {
                            0 => title.clone(),
                            n => format!("{title}: {n}"),
                        };
                        let r = menu_trigger(ui, th, it, &label);
                        self.format_menu(&r, th, &cols, u);
                    }
                    Tool::Phase => self.phase_dropdown(ui, th, it, &phases),
                    _ => {}
                }
            }
            self.shown_chip(ui, th);
            // the field takes what the buttons at the far end leave, else a row of its own
            let gap = ui.spacing().item_spacing.x;
            let files = items.iter().filter(|i| i.id.trailing()).count() as f32 * (th.d().control + space::XS + gap);
            let level = match self.level.is_empty() {
                true => 0.0,
                false => space::SM + gap + scope_button(&self.level).width(ui, th),
            };
            level_below = files + level > ui.available_width();
            level_w = level + gap;
            let room = ui.available_width() - (files + level + gap).max(8.0 * th.d().control);
            if room >= 4.0 * th.d().control {
                self.find_field(ui, u, room.min(7.0 * th.d().control));
            } else {
                narrow = true;
            }
            ui.with_layout(far, |ui| {
                for it in items.iter().rev().filter(|i| i.id.trailing()) {
                    let title = crate::tr(it.id.label_key(), &[]);
                    let r = icon_tool(ui, th, it, false, &title);
                    match it.id {
                        Tool::Copy => {
                            if r.clicked() {
                                acts.push(Action::Copy);
                            }
                        }
                        Tool::Import => {
                            if r.clicked() {
                                self.start_open(ui.ctx());
                            }
                        }
                        Tool::Export => self.export_menu(&r, th, acts),
                        _ => {}
                    }
                }
                if !level_below {
                    self.level_note(ui, th);
                }
            });
        });
        if narrow {
            ui.allocate_ui_with_layout(row, near, |ui| {
                let left = ui.available_width() - if level_below { level_w } else { 0.0 };
                let w = left.clamp(4.0 * th.d().control, 12.0 * th.d().control);
                self.find_field(ui, u, w);
                if level_below {
                    self.level_note(ui, th);
                }
            });
        }
        if rebuild {
            self.key = None;
        }
    }

    fn find_field(&mut self, ui: &mut egui::Ui, u: Units, width: f32) {
        if crate::ui_kit::find::list_search(ui, "schedule.find", &mut self.find, width).changed() {
            self.dirty = true;
            self.reorder(u);
        }
    }

    /// Which levels the rows come from, and the menu that changes them, in the room the buttons
    /// leave: the words with their caption, or the words alone.
    fn level_note(&mut self, ui: &mut egui::Ui, th: &Theme) {
        if self.level.is_empty() {
            return;
        }
        let full = format!("{}: {}", tl(self.lang, "shv.scope"), self.level);
        ui.add_space(space::SM);
        let fits = scope_button(&full).width(ui, th) <= ui.available_width();
        let text = if fits { &full } else { &self.level };
        if let Some(s) = scope_menu(ui, self.lang, text, &full, &self.levels, &self.scope) {
            self.scope = s;
            self.key = None;
        }
    }

    /// "N of M shown" as a quiet chip, with a way back when a column filter causes it.
    fn shown_chip(&mut self, ui: &mut egui::Ui, th: &Theme) {
        let shown = self.ord.len();
        let all = self.table.as_ref().map_or(0, |t| t.rows.len());
        if shown == all {
            return;
        }
        let text = crate::tr(
            "sch.ui.shown",
            &[("shown", &shown.to_string()), ("all", &all.to_string())],
        );
        widgets::badge(ui, th, &text, Tone::Neutral);
        let ti = self.cat.index();
        if filters_active(&self.tabs[ti].filters)
            && Button::quiet(&crate::tr("sched_toolbar.clear_filter", &[]))
                .small()
                .show(ui, th)
                .clicked()
        {
            self.tabs[ti].filters.iter_mut().for_each(String::clear);
            self.find.clear();
            self.dirty = true;
        }
    }

    fn phase_dropdown(
        &mut self,
        ui: &mut egui::Ui,
        th: &Theme,
        it: &ToolItem,
        phases: &[(i64, String)],
    ) {
        let name = |p: i64| {
            phases
                .iter()
                .find(|x| x.0 == p)
                .map_or("?".to_string(), |x| x.1.clone())
        };
        let opts = phase_options(phases);
        let labels: Vec<String> = opts
            .iter()
            .map(|m| match m {
                PhaseMode::All => crate::tr("sch.ui.phase_all", &[]),
                PhaseMode::In(p) => crate::tr("sch.ui.phase_in", &[("name", &name(*p))]),
                PhaseMode::Demolished(p) => {
                    crate::tr("sch.ui.phase_demo", &[("name", &name(*p))])
                }
            })
            .collect();
        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
        let t = &mut self.tabs[self.cat.index()];
        let mut i = opts.iter().position(|m| *m == t.phase).unwrap_or(0);
        let r = crate::off_why::greyed(ui, it.enabled, |ui| {
                ddc_ui::widgets::field::in_row_named(&crate::tr(it.id.label_key(), &[]), || widgets::dropdown(ui, th, "ddc.sch.phase", &mut i, &names, None))
            })
            .inner.why_text(&it.reason_key.map(|k| crate::tr(k, &[])).unwrap_or_default());
        let changed = r.changed();
        let title = crate::tr(it.id.label_key(), &[]);
        tool_tip(r, th, it, &title);
        if changed && opts.get(i).is_some_and(|m| *m != t.phase) {
            t.phase = opts[i];
            self.dirty = true;
        }
    }

    fn columns_menu(&mut self, resp: &egui::Response, th: &Theme, cols: &[Col], u: Units) {
        let turned = self.lang.is_rtl();
        let ti = self.cat.index();
        let t = &mut self.tabs[ti];
        drop_menu(resp, turned, true, |ui| {
            ui.set_min_width(control::DROPDOWN_W);
            for (j, c) in cols.iter().enumerate() {
                let mut on = !t.hidden[j];
                if widgets::checkbox(ui, th, &mut on, &header(c, u)).changed() {
                    t.hidden[j] = !on;
                }
            }
        });
    }

    fn groups_menu(&mut self, resp: &egui::Response, th: &Theme, cols: &[Col], u: Units) {
        let turned = self.lang.is_rtl();
        let ti = self.cat.index();
        let t = &mut self.tabs[ti];
        let mut regroup = false;
        let systems = crate::schedule::extra::classification_cols(cols);
        let mut by_class: Option<String> = None;
        drop_menu(resp, turned, true, |ui| {
            ui.set_min_width(control::DROPDOWN_W);
            if !systems.is_empty() {
                ui.label(th.rich(ddc_ui::theme::Role::Section, &crate::tr("sch.ui.group_by_class", &[])));
                for (sys, _) in &systems {
                    if widgets::menu_item(ui, th, sys, "", MenuTone::Normal, true).clicked() {
                        by_class = Some(sys.clone());
                    }
                }
                widgets::menu_divider(ui, th);
            }
            ui.label(th.rich(
                ddc_ui::theme::Role::Section,
                &crate::tr("sch.ui.group_by", &[]),
            ));
            for c in cols {
                let mut on = t.group.contains(&c.key);
                if widgets::checkbox(ui, th, &mut on, &header(c, u)).changed() {
                    if on {
                        t.group.push(c.key.clone());
                    } else {
                        t.group.retain(|k| *k != c.key);
                    }
                    regroup = true;
                }
            }
            widgets::menu_divider(ui, th);
            if widgets::checkbox(ui, th, &mut t.subtotals, &crate::tr("sch.ui.subtotals", &[]))
                .changed()
            {
                regroup = true;
            }
            if !t.group.is_empty()
                && widgets::menu_item(
                    ui,
                    th,
                    &crate::tr("sch.ui.ungroup", &[]),
                    "",
                    MenuTone::Normal,
                    true,
                )
                .clicked()
            {
                t.group.clear();
                regroup = true;
            }
        });
        if regroup {
            self.dirty = true;
        }
        if let Some(sys) = by_class {
            // the menu lists only systems the table has
            let _ = self.group_by_classification(&sys, u);
        }
    }

    /// Calculated columns editor; `true` when the table has to be rebuilt.
    fn formulas_menu(&mut self, resp: &egui::Response, th: &Theme, cols: &[Col], u: Units) -> bool {
        let turned = self.lang.is_rtl();
        let ti = self.cat.index();
        let t = &mut self.tabs[ti];
        let errs = &self.calc_errs;
        let mut rebuild = false;
        drop_menu(resp, turned, true, |ui| {
            // units read the same in every language
            let help = format!("{}  ·  900mm, 2'6\"", crate::tr("sch.ui.formula_help", &[]));
            ui.label(th.rich(ddc_ui::theme::Role::Body, &help));
            let mut drop = None;
            for (n, c) in t.calcs.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let name_hint = crate::tr("sch.ui.name_hint", &[]);
                    let expr_hint = crate::tr("sch.ui.formula_hint", &[]);
                    widgets::TextField::new(&mut c.name)
                        .id_salt(("ddc.calc.name", n))
                        .hint(&name_hint)
                        .labelled_by(egui::Id::new(("ddc.calc.name.lbl", n)), &name_hint)
                        .width(control::DROPDOWN_W)
                        .show(ui, th);
                    widgets::TextField::new(&mut c.expr)
                        .id_salt(("ddc.calc.expr", n))
                        .hint(&expr_hint)
                        .labelled_by(egui::Id::new(("ddc.calc.expr.lbl", n)), &expr_hint)
                        .width(2.0 * control::DROPDOWN_W)
                        .show(ui, th);
                    let labels: Vec<String> = CALC_KINDS.iter().map(|k| kind_name(*k)).collect();
                    let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                    let mut i = CALC_KINDS.iter().position(|k| *k == c.kind).unwrap_or(0);
                    if ddc_ui::widgets::field::in_row_named(&crate::tr("fe.col.kind", &[]), || widgets::dropdown(ui, th, ("ddc.calc.kind", n), &mut i, &names, None))
                        .changed()
                    {
                        c.kind = CALC_KINDS[i];
                    }
                    if widgets::glyph_button(ui, "delete", true, &crate::tr("sch.ui.delete_col", &[]))
                        .clicked()
                    {
                        drop = Some(n);
                    }
                });
                if u == Units::Imperial {
                    let mut write = None;
                    for b in crate::schedule::formula::bare_numbers(&c.expr, cols) {
                        ui.horizontal(|ui| {
                            ui.label(th.rich(ddc_ui::theme::Role::Body, &b.reading(self.lang)));
                            let label = format!("{t} \u{2192} {t}{}", b.unit(), t = b.text);
                            if Button::secondary(&label).small().show(ui, th).clicked() {
                                write = Some((b.at, b.unit()));
                            }
                        });
                    }
                    if let Some((at, unit)) = write {
                        c.expr.insert_str(at, unit);
                        rebuild = true;
                    }
                }
                if let Some(Some(e)) = errs.get(n) {
                    ui.label(
                        egui::RichText::new(crate::tr("sch.ui.error", &[("e", e)]))
                            .color(th.c("error")),
                    );
                }
            }
            if let Some(n) = drop {
                t.calcs.remove(n);
                rebuild = true;
            }
            ui.horizontal(|ui| {
                if Button::secondary(&crate::tr("sch.ui.add_col", &[]))
                    .small()
                    .show(ui, th)
                    .clicked()
                {
                    t.calcs.push(Calc {
                        name: String::new(),
                        expr: String::new(),
                        kind: Kind::Num,
                    });
                }
                if Button::primary(&crate::tr("sch.ui.apply", &[]))
                    .small()
                    .show(ui, th)
                    .clicked()
                {
                    rebuild = true;
                }
            });
        });
        rebuild
    }

    /// Cell colours by condition. Acts as it is typed.
    fn format_menu(&mut self, resp: &egui::Response, th: &Theme, cols: &[Col], u: Units) {
        let turned = self.lang.is_rtl();
        use crate::schedule::rules_ui;
        use std::hash::{DefaultHasher, Hash, Hasher};
        let ti = self.cat.index();
        let before = self.tabs[ti].format.clone();
        let mut rules = before.clone();
        let table = self.table.as_ref();
        let hidden = &self.tabs[ti].hidden;
        let shown: Vec<usize> = (0..cols.len()).filter(|j| !hidden.get(*j).copied().unwrap_or(false)).collect();
        let ord = &self.ord;
        drop_menu(resp, turned, true, |ui| {
            let mut h = DefaultHasher::new();
            (self.key.map(|k| k.0), ti, ord, &shown).hash(&mut h);
            let src = rules_ui::Source {
                cols,
                shown: &shown,
                rows: ord,
                val: &|i, j| table?.rows.get(i as usize)?.vals.get(j),
                stamp: h.finish(),
            };
            rules_ui::editor(ui, th, "table", &mut rules, &src, u, self.lang);
        });
        if rules != before {
            if let Some(tb) = self.table.as_mut() {
                tb.format = rules.clone();
            }
            self.tabs[ti].format = rules;
        }
    }

    fn export_menu(&mut self, resp: &egui::Response, th: &Theme, acts: &mut Vec<Action>) {
        let idle = self.save_rx.is_none();
        let mut save_as = false;
        drop_menu(resp, self.lang.is_rtl(), false, |ui| {
            ui.set_min_width(2.0 * control::DROPDOWN_W);
            if widgets::menu_item(
                ui,
                th,
                &crate::tr("sch.ui.save_as", &[]),
                "",
                MenuTone::Normal,
                idle,
            )
            .clicked()
            {
                save_as = true;
                ui.close();
            }
            widgets::menu_divider(ui, th);
            let path_lbl = crate::tr("sch.ui.or_path", &[]);
            let path_lr = ui.label(th.rich(ddc_ui::theme::Role::Body, &path_lbl));
            ui.add_space(space::XS);
            widgets::TextField::new(&mut self.export_path)
                .id_salt("ddc.sch.export_path")
                .labelled_by(path_lr.id, &path_lbl)
                .show(ui, th);
            ui.add_space(space::XS);
            if Button::primary(&crate::tr("sch.ui.save", &[]))
                .small()
                .show(ui, th)
                .clicked()
            {
                let (to, exists) = crate::file_pick::export_target(&self.export_path, &super::EXPORT_EXTS);
                if exists {
                    // the system dialog asks before a file is replaced
                    self.export_path = to.to_string_lossy().into_owned();
                    save_as = true;
                } else {
                    acts.push(Action::Export(to));
                }
                ui.close();
            }
        });
        if save_as {
            self.start_save(&resp.ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::Lang;

    fn item(v: &[ToolItem], id: Tool) -> ToolItem {
        v.iter().find(|i| i.id == id).cloned().unwrap()
    }

    #[test]
    fn everything_is_on_with_a_table_and_no_dialog() {
        let v = toolbar_items(true, true, false, false);
        assert_eq!(v.len(), Tool::ALL.len());
        assert!(v.iter().all(|i| i.enabled && i.reason_key.is_none()));
    }

    #[test]
    fn phase_only_with_phases() {
        assert!(toolbar_items(true, false, false, false)
            .iter()
            .all(|i| i.id != Tool::Phase));
        assert!(toolbar_items(true, true, false, false)
            .iter()
            .any(|i| i.id == Tool::Phase));
    }

    #[test]
    fn without_a_table_only_filter_and_export_stay_on() {
        let v = toolbar_items(false, true, false, false);
        for i in &v {
            let on = matches!(i.id, Tool::Filter | Tool::Export);
            assert_eq!(i.enabled, on, "{:?}", i.id);
            if !on {
                assert_eq!(i.reason_key, Some("sched_toolbar.need_table"), "{:?}", i.id);
            }
        }
    }

    #[test]
    fn import_waits_for_the_file_dialog_and_export_for_the_save_dialog() {
        let v = toolbar_items(true, false, false, true);
        let imp = item(&v, Tool::Import);
        assert!(!imp.enabled);
        assert_eq!(imp.reason_key, Some("sched_toolbar.busy_open"));
        assert!(item(&v, Tool::Export).enabled);
        let v = toolbar_items(true, false, true, false);
        let exp = item(&v, Tool::Export);
        assert!(!exp.enabled);
        assert_eq!(exp.reason_key, Some("sched_toolbar.busy_save"));
        assert!(item(&v, Tool::Import).enabled);
    }

    #[test]
    fn file_actions_are_the_trailing_group() {
        let v = toolbar_items(true, true, false, false);
        let lead = v.iter().take_while(|i| !i.id.trailing()).count();
        assert!(v[lead..].iter().all(|i| i.id.trailing()));
        assert_eq!(v.len() - lead, 3);
    }

    #[test]
    fn every_icon_exists() {
        for t in Tool::ALL {
            if let Some(n) = t.icon() {
                assert!(ddc_ui::icons::source(n).is_some(), "{t:?}: icon {n}");
            }
        }
        // icon-only buttons need an icon
        for t in [Tool::Filter, Tool::Copy, Tool::Import, Tool::Export] {
            assert!(t.icon().is_some(), "{t:?}");
        }
    }

    #[test]
    fn tooltips_and_reasons_exist_in_both_languages() {
        let c = crate::catalog();
        let mut keys = vec!["sched_toolbar.clear_filter", "sched_toolbar.fields_title"];
        for t in Tool::ALL {
            keys.push(t.label_key());
        }
        for has_table in [true, false] {
            for (s, o) in [(false, false), (true, true)] {
                for i in toolbar_items(has_table, true, s, o) {
                    keys.push(i.tip_key);
                    keys.extend(i.reason_key);
                }
            }
        }
        for k in keys {
            for lang in [Lang::En, Lang::Ru] {
                let t = c.table(lang).get(k).and_then(|v| v.as_str()).unwrap_or("");
                assert!(!t.trim().is_empty(), "{k} missing in {lang:?}");
            }
        }
    }

    #[test]
    fn only_copy_has_a_shortcut() {
        for t in Tool::ALL {
            assert_eq!(t.keys() == "Ctrl+C", t == Tool::Copy, "{t:?}");
        }
    }

    #[test]
    fn tabs_hide_empty_extra_categories_but_keep_the_current_one() {
        let n = Cat::ALL.len();
        let counts = vec![0usize; n];
        let base = visible_tabs(Cat::Walls, &counts);
        assert!(base.iter().all(|(c, _)| c.basic()));
        let extra = Cat::ALL.iter().copied().find(|c| !c.basic()).unwrap();
        let cur = visible_tabs(extra, &counts);
        assert!(cur.iter().any(|(c, _)| *c == extra));
        let k = Cat::ALL.iter().position(|c| *c == extra).unwrap();
        let mut counts = counts;
        counts[k] = 3;
        let with = visible_tabs(Cat::Walls, &counts);
        assert!(with.contains(&(extra, 3)));
    }

    #[test]
    fn phase_options_cover_all_in_and_demolished() {
        let ph = vec![(1, "A".to_string()), (2, "B".to_string())];
        let o = phase_options(&ph);
        assert_eq!(
            o,
            vec![
                PhaseMode::All,
                PhaseMode::In(1),
                PhaseMode::In(2),
                PhaseMode::Demolished(1),
                PhaseMode::Demolished(2)
            ]
        );
        assert_eq!(phase_options(&[]), vec![PhaseMode::All]);
    }

    #[test]
    fn filters_active_ignores_blank_text() {
        assert!(!filters_active(&[]));
        assert!(!filters_active(&["".into(), "  ".into()]));
        assert!(filters_active(&["".into(), ">5".into()]));
    }

    #[test]
    fn toolbar_and_menus_use_no_raw_egui_widgets() {
        let src = include_str!("toolbar.rs");
        let prod = &src[..src.find("#[cfg(test)]").unwrap()];
        for pat in RAW {
            assert!(!prod.contains(pat), "raw widget {pat} in toolbar.rs");
        }
    }

    const RAW: [&str; 13] = [
        "ui.button(",
        ".small_button(",
        "egui::Button",
        "ComboBox",
        "selectable_label",
        "selectable_value",
        "TextEdit",
        "text_edit_singleline",
        "DragValue",
        "ui.checkbox(",
        ".separator()",
        "menu_button(",
        "toggle_value(",
    ];

    #[test]
    fn schedule_view_keeps_raw_widgets_only_in_the_cell_editor() {
        let src = include_str!("../ui.rs");
        let prod = &src[..src.find("\nmod tests").unwrap()];
        for pat in RAW {
            let n = prod.matches(pat).count();
            let allowed = match pat {
                "TextEdit" | "selectable_label" => 1,
                _ => 0,
            };
            assert_eq!(n, allowed, "raw widget {pat} in ui.rs: {n}");
        }
    }
}
