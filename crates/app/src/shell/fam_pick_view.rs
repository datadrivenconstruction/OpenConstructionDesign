// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family picker: one row with a picture per family, the last used first, the sizes of the
//! chosen one as chips below it, a search field and a category filter. In the Properties panel while a tool takes a family or an element of one is
//! selected, so no part of the plan is covered.

use std::sync::Arc;

use ddc_ui::theme::{space, stroke, Role};
use ddc_ui::{widgets, Theme};
use egui::{pos2, vec2, Rect, Sense};

use super::panels::library_win::{category_label, family_label};
use super::EditorApp;
use crate::editor::{Editor, OpFn, Sel};
use crate::fam_pick::{self, Item, LibType, Scope};

const ROW_H: f32 = 40.0;
const IMG: f32 = 34.0;
const LIST_MIN_H: f32 = 200.0;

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

/// One family of the list: its items are `items[start..end]`.
#[derive(Clone, Copy)]
struct Fam {
    start: usize,
    end: usize,
}

impl Fam {
    /// The item a click on the family takes: the current one, else the last used, else the first.
    fn pick(self, items: &[Item], current: Option<(&str, &str)>, recent: &[String]) -> usize {
        let of = |want: &dyn Fn(&Item) -> bool| (self.start..self.end).find(|&i| want(&items[i]));
        of(&|it| current == Some(it.key()))
            .or_else(|| recent.iter().find_map(|r| of(&|it| it.label() == *r)))
            .unwrap_or(self.start)
    }
}

/// The families `query` and `category` keep: the last used first, the rest in the order of `items`
/// (the project's before the library's).
fn families(items: &[Item], cat: &ddc_ui::Catalog, query: &str, category: &str, recent: &[String], u: crate::units::Units) -> Vec<Fam> {
    let fold = ddc_ui::widgets::type_pick::fold;
    let q = fold(query);
    let hit = |it: &Item| {
        q.is_empty()
            || [family_label(cat, &it.family), it.family.clone(), it.ty.clone(), it.size_text(u, cat.lang)]
                .iter()
                .any(|s| fold(s).contains(&q))
    };
    let mut out = vec![];
    let mut at = 0;
    while at < items.len() {
        let end = at + items[at..].iter().take_while(|i| i.family == items[at].family).count();
        if (category.is_empty() || items[at].category.name() == category) && items[at..end].iter().any(hit) {
            out.push(Fam { start: at, end });
        }
        at = end;
    }
    out.sort_by_key(|f| {
        let used = |r: &String| items[f.start..f.end].iter().any(|i| i.label() == *r);
        recent.iter().position(used).unwrap_or(usize::MAX)
    });
    out
}

/// A family: picture, its whole name, the number of sizes, a ring when the project lacks it.
fn row(ui: &mut egui::Ui, th: &Theme, cat: &ddc_ui::Catalog, it: &Item, sizes: usize, on: bool) -> bool {
    let w = ui.available_rect_before_wrap().intersect(ui.clip_rect()).width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::click());
    note(ui, &it.family, rect);
    if on {
        note(ui, "current", rect);
    }
    let name = family_label(cat, &it.family);
    let count = cat.plural("fam_pick.sizes", sizes as u64);
    let mut tip = format!("{name}, {count}");
    if it.type_id.is_none() {
        tip = format!("{tip}, {}", cat.t("fam_pick.not_loaded"));
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, &tip));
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
        (ddc_ui::theme::over_rgba(s.bg_hover, s.bg_panel), s.border_strong)
    } else {
        (s.bg_panel, s.border_subtle)
    };
    let width = if on { stroke::HAIRLINE * 2.0 } else { stroke::HAIRLINE };
    ui.painter().rect(rect, th.radius("lg"), fill, egui::Stroke::new(width, line), egui::StrokeKind::Inside);
    let rtl = cat.lang.is_rtl();
    // `x` runs from the leading edge
    let place = |x: f32, width: f32| if rtl { rect.right() - x - width } else { rect.left() + x };
    let img = Rect::from_min_size(pos2(place(space::XS, IMG), rect.center().y - IMG / 2.0), vec2(IMG, IMG));
    match fam_pick::texture(ui.ctx(), it) {
        Some(t) => {
            ui.painter().image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        None => {
            ui.painter().rect_filled(img, th.radius("lg"), s.bg_hover);
        }
    }
    let mark = 3.0 * space::XS;
    let lead = IMG + 2.0 * space::XS + space::XS;
    let room = (w - lead - mark - space::XS).max(1.0);
    let galley = |text: &str, color: egui::Color32, lines: usize| {
        let mut job = egui::text::LayoutJob::simple(ddc_ui::rtl::display(text).into_owned(), th.font(Role::Small), color, room);
        job.wrap.max_rows = lines;
        job.halign = if rtl { egui::Align::RIGHT } else { egui::Align::LEFT };
        ui.fonts(|f| f.layout_job(job))
    };
    let top = galley(&name, s.text_primary, 2);
    let low = galley(&count, s.text_secondary, 1);
    let y = rect.center().y - (top.size().y + low.size().y) / 2.0;
    // a right-aligned galley is placed by its right edge
    let x = if rtl { place(lead, room) + room } else { place(lead, room) };
    let under = y + top.size().y;
    ui.painter().galley(pos2(x, y), top, s.text_primary);
    ui.painter().galley(pos2(x, under), low, s.text_secondary);
    if it.type_id.is_none() {
        let at = pos2(place(w - mark, 0.0), rect.center().y);
        ui.painter().circle_stroke(at, space::XS, egui::Stroke::new(stroke::HAIRLINE, s.text_secondary));
    }
    resp.on_hover_text(tip).clicked()
}

/// The sizes of the chosen family, wrapped; the current one is marked.
fn chips(
    ui: &mut egui::Ui,
    cat: &ddc_ui::Catalog,
    u: crate::units::Units,
    items: &[Item],
    f: Fam,
    current: Option<(&str, &str)>,
) -> Option<usize> {
    let mut out = None;
    let w = ui.available_rect_before_wrap().intersect(ui.clip_rect()).width();
    ui.allocate_ui(vec2(w, 0.0), |ui| {
        ui.set_width(w);
        ui.horizontal_wrapped(|ui| {
            for i in f.start..f.end {
                let it = &items[i];
                let size = it.size_text(u, cat.lang);
                // millimetres once: two chips fit one line of the panel
                let text = if size.is_empty() { it.ty.clone() } else { size.replace(" mm x ", "\u{d7}") };
                let resp = ui.selectable_label(current == Some(it.key()), ddc_ui::rtl::display(&text).into_owned());
                note(ui, &it.label(), resp.rect);
                if resp.on_hover_text(&it.ty).clicked() {
                    out = Some(i);
                }
            }
        });
    });
    out
}

/// Where a test clicks: a family's row, the chip of "Family : Type", the "search" field, the
/// "current" row. With it: inside the panel's sides, and shown whole.
#[cfg(test)]
fn note(ui: &egui::Ui, what: &str, r: Rect) {
    let pass = ui.ctx().cumulative_pass_nr();
    let clip = ui.clip_rect().expand(0.5);
    let sides = clip.left() <= r.left() && r.right() <= clip.right();
    let shown = (r, sides, clip.contains_rect(r), pass);
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("fam_pick.rect", what)), shown));
}

#[cfg(not(test))]
fn note(_: &egui::Ui, _: &str, _: Rect) {}

#[cfg(test)]
pub(crate) fn rect_of(ctx: &egui::Context, what: &str) -> Option<(Rect, bool, bool)> {
    let id = egui::Id::new(("fam_pick.rect", what));
    let (r, sides, whole, pass) = ctx.data(|d| d.get_temp::<(Rect, bool, bool, u64)>(id))?;
    (pass + 1 >= ctx.cumulative_pass_nr()).then_some((r, sides, whole))
}

enum Out {
    Choose(usize),
    Library,
}

#[allow(clippy::too_many_arguments)]
fn list_ui(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &ddc_ui::Catalog,
    u: crate::units::Units,
    scope: Scope,
    items: &[Item],
    current: Option<(&str, &str)>,
    recent: &[String],
) -> Option<Out> {
    let mut out = None;
    let mut categories: Vec<&str> = items.iter().map(|i| i.category.name()).collect();
    categories.sort_unstable();
    categories.dedup();
    let cat_key = egui::Id::new("fam_pick.cat");
    let mut category: String = ui.data(|d| d.get_temp(cat_key)).unwrap_or_default();
    if !categories.contains(&category.as_str()) {
        category.clear();
    }
    if categories.len() > 1 {
        let all = cat.t("complib.all");
        let shown = if category.is_empty() { all.clone() } else { category_label(cat, &category) };
        egui::ComboBox::from_id_salt("fam_pick.category")
            .width(ui.available_width())
            .selected_text(shown)
            .show_ui(ui, |ui| {
                let mut choice = category.clone();
                ui.selectable_value(&mut choice, String::new(), all);
                for c in &categories {
                    ui.selectable_value(&mut choice, c.to_string(), category_label(cat, c));
                }
                if choice != category {
                    category = choice;
                    ui.data_mut(|d| d.insert_temp(cat_key, category.clone()));
                }
            });
    }
    let key = egui::Id::new("fam_pick.query");
    let mut query: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let hint = cat.t(match scope {
        Scope::Window => "fam_pick.search_window",
        Scope::Door => "fam_pick.search_door",
        _ => "fam_pick.search",
    });
    let search = ui.add(egui::TextEdit::singleline(&mut query).id(key).hint_text(hint).desired_width(f32::INFINITY));
    note(ui, "search", search.rect);
    if search.changed() {
        ui.data_mut(|d| d.insert_temp(key, query.clone()));
    }
    let fams = families(items, cat, &query, &category, recent, u);
    // Enter in the search field takes the first family it kept
    if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !query.is_empty() {
        out = fams.first().map(|f| Out::Choose(f.pick(items, current, recent)));
    }
    // down to the status bar, with room for the button below
    let height = ui.ctx().screen_rect().bottom() - ui.cursor().top() - 2.0 * ROW_H - space::MD;
    egui::ScrollArea::vertical()
        .id_salt("fam_pick.list")
        .max_height(height.max(LIST_MIN_H))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XXS);
            if fams.is_empty() {
                widgets::elided_label(ui, &cat.t("type_pick.pick.empty"), th.font(Role::Small), th.sem().text_secondary);
            }
            for &f in &fams {
                let on = items[f.start..f.end].iter().any(|i| current == Some(i.key()));
                let shown = f.pick(items, current, recent);
                if row(ui, th, cat, &items[shown], f.end - f.start, on) {
                    out = Some(Out::Choose(shown));
                }
                if on {
                    if let Some(i) = chips(ui, cat, u, items, f, current) {
                        out = Some(Out::Choose(i));
                    }
                }
            }
        });
    if crate::ui_kit::secondary_button(ui, cat.t("fam_pick.whole")).clicked() {
        out = Some(Out::Library);
    }
    out
}

/// A door or window tool without a chosen type gets one, so the picker marks what a click
/// places: the last used, else the project's, else the plain library one, of the tool's size if
/// the family has it.
fn preselect(ed: &mut Editor, recent: &[String]) {
    if !ed.opening_mode || ed.otool.ty.like.is_some() {
        return;
    }
    let Some(scope) = tool_scope(ed) else { return };
    let items = fam_pick::list(&ed.model, ed.cache_key(), scope);
    let used = recent.iter().find_map(|r| items.iter().find(|i| i.label() == *r));
    let plain = if scope == Scope::Door { "Single Swing Door" } else { "Fixed Window" };
    let Some(family) = used
        .or_else(|| items.iter().find(|i| i.type_id.is_some()))
        .or_else(|| items.iter().find(|i| i.family == plain))
        .map(|i| i.family.clone())
    else {
        return;
    };
    let (w, h) = (ed.otool.ty.width, ed.otool.ty.height);
    let near = |v: Option<f64>, want: f64| v.is_some_and(|v| (v - want).abs() < 1e-3);
    let same = items.iter().find(|i| i.family == family && near(i.width, w) && near(i.height, h));
    if let Some(it) = same.or(used).or_else(|| items.iter().find(|i| i.family == family)) {
        ed.pick_family_type(fam_pick::id_of(it), it.width, it.height, it.sill);
    }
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
            // the size that is already there is not a change (no empty undo step)
            Some(Out::Choose(i)) if current == Some(items[i].key()) => {}
            Some(Out::Choose(i)) => choose(&mut self.ed, &cx.target, &items[i]),
            Some(Out::Library) => super::panels::browser::open_library_on(cx.scope),
            None => {}
        }
        true
    }
}
