// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family picker: pictures with name and size, grouped by family, the last used first, a
//! search field. In the Properties panel while a tool takes a family or an element of one is
//! selected, so no part of the plan is covered.

use std::sync::Arc;

use ddc_ui::theme::{space, stroke, Role};
use ddc_ui::{widgets, Theme};
use egui::{pos2, vec2, Rect, Sense};

use super::panels::library_win::{category_label, family_label};
use super::EditorApp;
use crate::editor::{Editor, OpFn, Sel};
use crate::fam_pick::{self, Item, LibType, Scope};

/// Narrowest card: two fit the panel at its default width.
const CARD_MIN_W: f32 = 112.0;
const CARD_H: f32 = 128.0;
const IMG: f32 = 72.0;
const LIST_MIN_H: f32 = 220.0;

/// What the picker changes.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    /// The door or window the tool places next.
    OpeningTool,
    /// The component or device the tool places next.
    ModelTool,
    Opening(i64),
    Comp(i64),
}

struct Context {
    target: Target,
    scope: Scope,
    current: Option<(String, String)>,
}

fn of_type(m: &ddc_model::Model, ctype: i64) -> Option<(String, String)> {
    let q =
        "SELECT f.name, t.name FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id=?1";
    m.sql()
        .query_row(q, [ctype], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()
}

/// The families the running tool takes; `None` without such a tool.
fn tool_scope(ed: &mut Editor) -> Option<Scope> {
    if ed.opening_mode {
        return match ed.otool.ty.kind {
            crate::opening_tool::Kind::Void => None,
            k => Some(Scope::of_opening(k.model_name())),
        };
    }
    ed.model_tool_mut().and_then(|a| crate::tools::family_scope(a.kind))
}

fn context(ed: &mut Editor) -> Option<Context> {
    if ed.opening_mode {
        let ty = ed.otool.ty;
        let scope = match ty.kind {
            crate::opening_tool::Kind::Void => return None,
            k => Scope::of_opening(k.model_name()),
        };
        let current = fam_pick::held(ty.like)
            .map(|l| (l.family, l.ty))
            .or_else(|| ty.like.and_then(|t| of_type(&ed.model, t)));
        return Some(Context {
            target: Target::OpeningTool,
            scope,
            current,
        });
    }
    if let Some(a) = ed.model_tool_mut() {
        let scope = crate::tools::family_scope(a.kind)?;
        let current = a
            .type_name()
            .split_once(" : ")
            .map(|(f, t)| (f.to_string(), t.to_string()));
        return Some(Context {
            target: Target::ModelTool,
            scope,
            current,
        });
    }
    let [only] = ed.selection.as_slice() else {
        return None;
    };
    let (target, comp) = match *only {
        Sel::Opening(id) => (
            Target::Opening(id),
            ed.model.opening_component(id).ok().flatten(),
        ),
        Sel::Comp(id) => (Target::Comp(id), Some(id)),
        _ => return None,
    };
    let ctype = comp
        .and_then(|c| ed.model.component(c).ok())
        .map(|c| c.ctype);
    let current = ctype.and_then(|t| of_type(&ed.model, t));
    let scope = match target {
        Target::Opening(id) => {
            let o = ed.opening(id)?;
            match o.kind {
                crate::opening_tool::Kind::Void => return None,
                k => Scope::of_opening(k.model_name()),
            }
        }
        _ => {
            let fam = current.as_ref()?;
            let id = ed.model.family_id(&fam.0).ok().flatten()?;
            Scope::One(ed.model.family(id).ok()?.category)
        }
    };
    Some(Context {
        target,
        scope,
        current,
    })
}

fn choose(ed: &mut Editor, target: &Target, it: &Item) {
    let id = fam_pick::id_of(it);
    let lib: Option<LibType> = fam_pick::held(Some(id));
    let done = match *target {
        Target::OpeningTool => {
            ed.pick_family_type(id, it.width, it.height, it.sill);
            return;
        }
        Target::ModelTool => {
            let want = it.label();
            if let Some(a) = ed.model_tool_mut() {
                if !a.types.contains(&want) {
                    a.types.push(want.clone());
                }
                a.opts.ty = a.types.iter().position(|t| *t == want).unwrap_or(0);
            }
            return;
        }
        Target::Opening(o) => match lib {
            None => ed.set_opening_type(o, id),
            Some(l) => run(ed, move |m| {
                let t = l.ensure(m)?;
                m.set_opening_component_type(o, t)
            }),
        },
        Target::Comp(c) => run(ed, move |m| {
            let t = match &lib {
                Some(l) => l.ensure(m)?,
                None => id,
            };
            m.swap_comp_to_type(c, t)
        }),
    };
    match done {
        Ok(()) => fam_pick::note_used(&it.family, &it.ty),
        Err(e) => ed.status = Some(crate::tr("edst.not_changed", &[("e", &e)])),
    }
}

fn run(
    ed: &mut Editor,
    f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> Result<(), String> {
    ed.run_op(OpFn(Arc::new(f))).map_err(|e| e.to_string())
}

/// One line of the list.
enum Row {
    Head(String),
    Cards(Vec<usize>),
}

/// Families `query` keeps, as rows of `cols` cards: the last used first, then by family in the
/// order of `items` (the project's before the library's).
fn rows(
    items: &[Item],
    cat: &ddc_ui::Catalog,
    query: &str,
    recent: &[String],
    cols: usize,
    u: crate::units::Units,
) -> Vec<Row> {
    let q = ddc_ui::widgets::type_pick::fold(query);
    let hit = |it: &Item| {
        q.is_empty()
            || [
                family_label(cat, &it.family),
                it.family.clone(),
                it.ty.clone(),
                it.size_text(u, cat.lang),
                category_label(cat, it.category.name()),
            ]
            .iter()
            .any(|s| ddc_ui::widgets::type_pick::fold(s).contains(&q))
    };
    let mut out = vec![];
    let cards = |out: &mut Vec<Row>, ids: &[usize]| {
        out.extend(ids.chunks(cols.max(1)).map(|c| Row::Cards(c.to_vec())));
    };
    let used: Vec<usize> = recent
        .iter()
        .filter_map(|r| items.iter().position(|it| it.label() == *r))
        .filter(|&i| hit(&items[i]))
        .collect();
    if !used.is_empty() {
        out.push(Row::Head(cat.t("fam_pick.recent")));
        cards(&mut out, &used);
    }
    let mixed = items
        .first()
        .is_some_and(|f| items.iter().any(|i| i.category != f.category));
    let mut at = 0;
    while at < items.len() {
        let end = at
            + items[at..]
                .iter()
                .take_while(|i| i.family == items[at].family)
                .count();
        let ids: Vec<usize> = (at..end).filter(|&i| hit(&items[i])).collect();
        if !ids.is_empty() {
            let it = &items[at];
            let mut head = family_label(cat, &it.family);
            if mixed {
                head = format!(
                    "{}  \u{b7}  {head}",
                    category_label(cat, it.category.name())
                );
            }
            if it.type_id.is_none() {
                head = format!("{head}  \u{b7}  {}", cat.t("fam_pick.not_loaded"));
            }
            out.push(Row::Head(head));
            cards(&mut out, &ids);
        }
        at = end;
    }
    out
}

fn card(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &ddc_ui::Catalog,
    u: crate::units::Units,
    it: &Item,
    on: bool,
    w: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, CARD_H), Sense::click());
    note(ui.ctx(), &it.label(), rect);
    let size = it.size_text(u, cat.lang);
    let name = format!("{}, {}, {size}", family_label(cat, &it.family), it.ty);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, &name));
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    let s = th.sem();
    let (fill, line) = if on {
        (s.selection_bg, s.accent)
    } else if resp.hovered() || resp.has_focus() {
        (
            ddc_ui::theme::over_rgba(s.bg_hover, s.bg_panel),
            s.border_strong,
        )
    } else {
        (s.bg_panel, s.border_subtle)
    };
    let width = if on {
        stroke::HAIRLINE * 2.0
    } else {
        stroke::HAIRLINE
    };
    ui.painter().rect(
        rect,
        th.radius("lg"),
        fill,
        egui::Stroke::new(width, line),
        egui::StrokeKind::Inside,
    );
    let img = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + space::XS + IMG / 2.0),
        vec2(IMG, IMG),
    );
    match fam_pick::texture(ui.ctx(), it) {
        Some(t) => {
            ui.painter().image(
                t.id(),
                img,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        None => {
            ui.painter().rect_filled(img, th.radius("lg"), s.bg_hover);
        }
    }
    let text = Rect::from_min_max(
        pos2(rect.left() + space::XS, img.bottom() + space::XS),
        rect.max - vec2(space::XS, space::XS),
    );
    let mut t = ui.new_child(egui::UiBuilder::new().max_rect(text));
    t.spacing_mut().item_spacing.y = 0.0;
    widgets::elided_label(&mut t, &it.ty, th.font(Role::Small), s.text_primary);
    widgets::elided_label(&mut t, &size, th.font(Role::Small), s.text_secondary);
    resp.on_hover_text(name).clicked()
}

/// Where a test clicks: the card of `what` ("Family : Type") or the "search" field.
#[cfg(test)]
fn note(ctx: &egui::Context, what: &str, r: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("fam_pick.rect", what)), (r, pass)));
}

#[cfg(not(test))]
fn note(_: &egui::Context, _: &str, _: Rect) {}

#[cfg(test)]
pub(crate) fn rect_of(ctx: &egui::Context, what: &str) -> Option<Rect> {
    let (r, pass) =
        ctx.data(|d| d.get_temp::<(Rect, u64)>(egui::Id::new(("fam_pick.rect", what))))?;
    (pass + 1 >= ctx.cumulative_pass_nr()).then_some(r)
}

enum Out {
    Choose(usize),
    Library,
}

fn list_ui(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &ddc_ui::Catalog,
    u: crate::units::Units,
    items: &[Item],
    current: Option<(&str, &str)>,
    recent: &[String],
    height: f32,
) -> Option<Out> {
    let mut out = None;
    let key = egui::Id::new("fam_pick.query");
    let mut query: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let hint = cat.t("type_pick.pick.search");
    let search = ui.add(
        egui::TextEdit::singleline(&mut query)
            .id(key)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
    note(ui.ctx(), "search", search.rect);
    if search.changed() {
        ui.data_mut(|d| d.insert_temp(key, query.clone()));
    }
    let avail = ui.available_width() - ui.spacing().scroll.bar_width - space::XS;
    let cols = ((avail + space::XS) / (CARD_MIN_W + space::XS))
        .floor()
        .max(1.0) as usize;
    let w = (avail - space::XS * (cols - 1) as f32) / cols as f32;
    let rows = rows(items, cat, &query, recent, cols, u);
    // Enter in the search field takes the first family it kept
    if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !query.is_empty() {
        out = rows.iter().find_map(|r| match r {
            Row::Cards(c) => c.first().map(|&i| Out::Choose(i)),
            Row::Head(_) => None,
        });
    }
    egui::ScrollArea::vertical()
        .id_salt("fam_pick.list")
        .max_height(height.max(LIST_MIN_H))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XS);
            if rows.is_empty() {
                widgets::elided_label(
                    ui,
                    &cat.t("type_pick.pick.empty"),
                    th.font(Role::Small),
                    th.sem().text_secondary,
                );
            }
            for row in &rows {
                match row {
                    Row::Head(h) => {
                        widgets::elided_label(ui, h, th.font(Role::Small), th.sem().text_secondary);
                    }
                    Row::Cards(ids) => {
                        ui.horizontal(|ui| {
                            for &i in ids {
                                let it = &items[i];
                                if card(ui, th, cat, u, it, current == Some(it.key()), w) {
                                    out = Some(Out::Choose(i));
                                }
                            }
                        });
                    }
                }
            }
        });
    if crate::ui_kit::secondary_button(ui, cat.t("fam_pick.whole")).clicked() {
        out = Some(Out::Library);
    }
    out
}

impl EditorApp {
    /// Opens Properties when a tool that takes a family starts, so the picker is seen at once.
    pub(super) fn family_reveal(&mut self) {
        let scope = tool_scope(&mut self.ed);
        if scope != self.chrome.dock.family_tool {
            self.chrome.dock.family_tool = scope;
            self.chrome.dock.family_open = scope.is_some();
        }
    }

    /// The picker section of the Properties panel, for the running tool (`tool`) or for the
    /// selected element; true when it is shown.
    pub(super) fn family_picker(&mut self, ui: &mut egui::Ui, tool: bool) -> bool {
        if fam_pick::take_used(&mut self.prefs.recent_families) {
            self.prefs.save();
        }
        let Some(cx) = context(&mut self.ed) else {
            return false;
        };
        if tool != matches!(cx.target, Target::OpeningTool | Target::ModelTool) {
            return false;
        }
        let items = fam_pick::list(&self.ed.model, self.ed.cache_key(), cx.scope);
        let (th, cat) = (&self.sh.theme, &self.sh.cat);
        let u = self.ed.tool.units;
        let title = cat.t("fam_pick.title");
        let state = crate::ui_kit::section_id("fam_pick");
        ui.data_mut(|d| d.insert_persisted(state, !self.prefs.fam_pick_closed));
        let open = crate::ui_kit::heading_keyed(ui, "fam_pick", &title, None);
        if open == self.prefs.fam_pick_closed {
            self.prefs.fam_pick_closed = !open;
            self.prefs.save();
        }
        if !open {
            return true;
        }
        let current = cx.current.as_ref().map(|c| (c.0.as_str(), c.1.as_str()));
        // placing: the list takes the panel; a selection keeps room for its values below
        let share = if tool { 0.62 } else { 0.34 };
        let height = ui.ctx().screen_rect().height() * share;
        match list_ui(
            ui,
            th,
            cat,
            u,
            &items,
            current,
            &self.prefs.recent_families,
            height,
        ) {
            Some(Out::Choose(i)) => choose(&mut self.ed, &cx.target, &items[i]),
            Some(Out::Library) => super::panels::browser::open_library_on(cx.scope),
            None => {}
        }
        true
    }
}
