// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family picker: one row with a picture per family, the last used first, the sizes of the
//! chosen one as chips below it, a search field and a category filter. In the Properties panel while a tool takes a family or an element of one is
//! selected, so no part of the plan is covered.

use std::sync::Arc;

use ddc_ui::theme::{space, stroke, Role};
use ddc_ui::widgets::{Button, Variant};
use ddc_ui::{widgets, Theme};
use egui::{pos2, vec2, Rect, Sense};

use super::panels::library_win::{category_label, family_label};
use super::EditorApp;
use crate::ai::make_family::Like;
use crate::editor::{Editor, OpFn, Sel};
use crate::fam_pick::{self, Item, LibType, Scope};

const ROW_H: f32 = 36.0;
const IMG: f32 = 32.0;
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
    let row = match *target {
        Target::Opening(o) => Some(("opening", o)),
        Target::Comp(c) => Some(("comp", c)),
        Target::OpeningTool | Target::ModelTool => None,
    };
    if let (Some(l), Some(row)) = (&lib, row) {
        let checks = crate::family_load::new_family(&ed.model, &l.family, &l.def);
        let (t, i) = (target.clone(), it.clone());
        if crate::family_load::later_on(&ed.model, &[row], &l.family, checks, move |ed| choose(ed, &t, &i)) {
            return;
        }
    }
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
            if let Some(l) = &lib {
                crate::family_load::warm(ed, &l.family, &l.def);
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

/// What a row of the list says.
struct Line<'a> {
    /// Name a test clicks it by.
    key: &'a str,
    name: String,
    second: String,
    /// `second` is a size.
    size: bool,
    /// How many sizes; 0 on the plain row.
    count: usize,
    /// The project does not have the family yet; said in the tooltip only, placing loads it.
    unloaded: bool,
}

/// A picture, the whole name, one line under it; as high as the name needs.
fn row(ui: &mut egui::Ui, th: &Theme, cat: &ddc_ui::Catalog, it: &Item, line: Line, on: bool) -> bool {
    let w = ui.available_rect_before_wrap().intersect(ui.clip_rect()).width();
    let s = th.sem();
    let rtl = cat.lang.is_rtl();
    let lead = IMG + 2.0 * space::XS + space::XS;
    let room = (w - lead - space::XS).max(1.0);
    let galley = |ui: &egui::Ui, text: String, color: egui::Color32, lines: usize| {
        let mut job = egui::text::LayoutJob::simple(text, th.font(Role::Small), color, room);
        job.wrap.max_rows = lines;
        job.halign = if rtl { egui::Align::RIGHT } else { egui::Align::LEFT };
        ui.fonts(|f| f.layout_job(job))
    };
    let mut top = galley(ui, ddc_ui::rtl::display(&line.name).into_owned(), s.text_primary, 2);
    // a name of two lines takes the count behind it, so every row keeps one height
    let tall = top.rows.len() > 1 && !line.size;
    if tall {
        let both = galley(ui, ddc_ui::rtl::display(&format!("{}  \u{b7}  {}", line.name, line.count)).into_owned(), s.text_primary, 2);
        if !both.elided {
            top = both;
        }
    }
    // a size reads left to right in every language
    let second = if line.size { ddc_ui::rtl::display_for(&line.second, false) } else { ddc_ui::rtl::display(&line.second) };
    let low = galley(ui, if tall { String::new() } else { second.into_owned() }, s.text_secondary, 1);
    let below = if tall { 0.0 } else { low.size().y };
    let high = (top.size().y + below + 2.0 * space::XXS).max(ROW_H);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, high), Sense::click());
    note(ui, line.key, rect);
    if on {
        note(ui, "current", rect);
    }
    let mut tip = format!("{}, {}", line.name, line.second);
    if line.unloaded {
        tip = format!("{tip}, {}", cat.t("fam_pick.not_loaded"));
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, &tip));
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    let (fill, edge) = if on {
        (s.selection_bg, s.accent)
    } else if resp.hovered() || resp.has_focus() {
        (ddc_ui::theme::over_rgba(s.bg_hover, s.bg_panel), s.border_strong)
    } else {
        (s.bg_panel, s.border_subtle)
    };
    let width = if on { stroke::HAIRLINE * 2.0 } else { stroke::HAIRLINE };
    ui.painter().rect(rect, th.radius("lg"), fill, egui::Stroke::new(width, edge), egui::StrokeKind::Inside);
    // `x` runs from the leading edge
    let place = |x: f32, width: f32| if rtl { rect.right() - x - width } else { rect.left() + x };
    let img = Rect::from_min_size(pos2(place(space::XS, IMG), rect.center().y - IMG / 2.0), vec2(IMG, IMG));
    match fam_pick::texture(ui.ctx(), it) {
        Some(t) => {
            ui.painter().image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE); // design-lint: data
        }
        None => {
            ui.painter().rect_filled(img, th.radius("lg"), s.bg_hover);
        }
    }
    let y = rect.center().y - (top.size().y + below) / 2.0;
    // a right-aligned galley is placed by its right edge
    let x = if rtl { place(lead, room) + room } else { place(lead, room) };
    let under = y + top.size().y;
    ui.painter().galley(pos2(x, y), top, s.text_primary);
    ui.painter().galley(pos2(x, under), low, s.text_secondary);
    resp.on_hover_text(tip).clicked()
}

/// The sizes of the chosen family, wrapped; the current one is marked.
fn chips(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &ddc_ui::Catalog,
    u: crate::units::Units,
    items: &[Item],
    f: Fam,
    current: Option<(&str, &str)>,
) -> Option<usize> {
    let mut out = None;
    let w = ui.available_rect_before_wrap().intersect(ui.clip_rect()).width();
    // types of one size are told apart only by name: then the whole family goes by names
    let named = (f.start..f.end).any(|i| {
        let size = items[i].size_text(u, cat.lang);
        (i + 1..f.end).any(|o| items[o].size_text(u, cat.lang) == size)
    });
    let texts: Vec<String> = (f.start..f.end).map(|i| chip_text(&items[i], u, cat.lang, named)).collect();
    // two equal columns; a text that does not fit one takes the whole row
    let half = (w - space::XS) / 2.0;
    let wide: Vec<bool> = texts.iter().map(|t| Button::new(t, Variant::Secondary).small().width(ui, th) > half).collect();
    let mut at = 0;
    while at < texts.len() {
        let n = if !wide[at] && wide.get(at + 1) == Some(&false) { 2 } else { 1 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            for k in at..at + n {
                let it = &items[f.start + k];
                let variant = if current == Some(it.key()) { Variant::Primary } else { Variant::Secondary };
                let resp = Button::new(&texts[k], variant).small().min_width(if wide[k] { w } else { half }).show(ui, th);
                note(ui, &it.label(), resp.rect);
                if resp.on_hover_text(format!("{}\n{}", it.ty, it.size_text(u, cat.lang))).clicked() {
                    out = Some(f.start + k);
                }
            }
        });
        at += n;
    }
    out
}

/// The size in numbers (the unit stands on the plain row and in the options bar), or with `named`
/// the type's name; a name that is only numbers is said with the unit.
fn chip_text(it: &Item, u: crate::units::Units, lang: ddc_ui::Lang, named: bool) -> String {
    let size = it.size_short(u, lang);
    if size.is_empty() || (named && !it.ty.chars().all(|c| c.is_ascii_digit() || "x\u{d7}. ".contains(c))) {
        return it.ty.clone();
    }
    if named {
        // the mark keeps width before height in a right-to-left language
        return format!("\u{200e}{size}");
    }
    size.split_once('\u{a0}').map_or(size.as_str(), |s| s.0).to_string()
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
    /// The plain door or window.
    Simple,
    /// The Component tool with the roof window.
    Roof,
    Library,
    /// The library, to make one from a description; with what was searched for.
    Create(String),
}

/// The type `current` as a new family may be like it.
fn like_of(items: &[Item], current: Option<(&str, &str)>, u: crate::units::Units, lang: ddc_ui::Lang) -> Option<Like> {
    let it = items.iter().find(|i| current == Some(i.key()))?;
    let def = it.def.as_ref().map(|d| d.to_string());
    Some(Like { family: it.family.clone(), ty: it.ty.clone(), sizes: it.size_text(u, lang), def })
}

/// The category and the type of the one selected element that is made of a family.
pub(crate) fn selected_like(ed: &mut Editor, lang: ddc_ui::Lang) -> Option<(Scope, Option<Like>)> {
    let cx = context(ed).filter(|c| matches!(c.target, Target::Opening(_) | Target::Comp(_)))?;
    let items = fam_pick::list(&ed.model, ed.cache_key(), cx.scope);
    let current = cx.current.as_ref().map(|c| (c.0.as_str(), c.1.as_str()));
    Some((cx.scope, like_of(&items, current, ed.tool.units, lang)))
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
    plain: Option<(&Item, bool)>,
    tall: bool,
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
        let names: Vec<String> = std::iter::once(all).chain(categories.iter().map(|c| category_label(cat, c))).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut at = categories.iter().position(|c| *c == category).map_or(0, |i| i + 1);
        let width = Some(ui.available_width());
        if ddc_ui::widgets::field::in_row_named(&cat.t("complib.categories"), || widgets::field::dropdown(ui, th, "fam_pick.category", &mut at, &names, width)).changed() {
            category = at.checked_sub(1).map_or(String::new(), |i| categories[i].to_string());
            ui.data_mut(|d| d.insert_temp(cat_key, category.clone()));
        }
    }
    let key = egui::Id::new("fam_pick.query");
    let mut query: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let hint = cat.t(match scope {
        Scope::Window => "fam_pick.search_window",
        Scope::Door => "fam_pick.search_door",
        _ => "fam_pick.search",
    });
    let search = ui.add(egui::TextEdit::singleline(&mut query).id(key).hint_text(ddc_ui::rtl::display(&hint).into_owned()).desired_width(f32::INFINITY));
    note(ui, "search", search.rect);
    if search.changed() {
        ui.data_mut(|d| d.insert_temp(key, query.clone()));
    }
    let fams = families(items, cat, &query, &category, recent, u);
    // Enter in the search field takes the first family it kept
    if crate::ui_kit::enter_left(ui, &search) && !query.is_empty() {
        out = fams.first().map(|f| Out::Choose(f.pick(items, current, recent)));
    }
    // roof windows and skylights sit on a face, not in a wall: the Component tool has them
    let roof = (scope == Scope::Window).then(|| cat.t("fam_pick.roof"));
    // the list ends above the lines under it, so that none of them is covered
    let gap = ui.spacing().item_spacing.y;
    let roof_h = roof.as_ref().map_or(0.0, |t| {
        let w = ui.available_width();
        // laid out as the link below lays it out
        let wrap = Some(egui::TextWrapMode::Wrap);
        egui::WidgetText::from(ddc_ui::rtl::display(t).into_owned()).into_galley(ui, wrap, w, egui::FontSelection::Default).size().y + gap
    });
    // the two ways on share a line where they fit: the list keeps the room for its families
    let whole = cat.t("fam_pick.whole");
    let make = cat.t(if current.is_some() { "library_ai.similar" } else { "library_ai.card" });
    let wide: f32 = [&whole, &make]
        .iter()
        .map(|t| {
            let text = egui::WidgetText::from(ddc_ui::rtl::display(t).into_owned());
            text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::FontSelection::Default).size().x
        })
        .sum();
    let lines = if wide + ui.spacing().item_spacing.x <= ui.available_width() { 1.0 } else { 2.0 };
    let under = roof_h + lines * (ui.spacing().interact_size.y + gap) + space::MD;
    let height = ui.clip_rect().bottom() - ui.cursor().top() - under;
    // the scroll bar floats over the rows: they end where the search field does, scrolled or not
    let bar = ui.spacing().scroll;
    ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
    egui::ScrollArea::vertical()
        .id_salt("fam_pick.list")
        // under a selected element the list stays short: its properties follow
        .max_height(if tall { height.max(LIST_MIN_H) } else { LIST_MIN_H })
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(space::XS, space::XXS);
            if let Some((it, on)) = plain {
                let key = if scope == Scope::Door { "fam_pick.simple_door" } else { "fam_pick.simple_window" };
                let line = Line { key: "simple", name: cat.t(key), second: it.size_short(u, cat.lang), size: true, count: 0, unloaded: false };
                if query.is_empty() {
                    let top = ui.cursor().top();
                    if row(ui, th, cat, it, line, on) {
                        out = Some(Out::Simple);
                    }
                    if on {
                        reveal(ui, top, current, 0);
                    }
                }
            }
            if fams.is_empty() {
                widgets::elided_label(ui, &cat.t("type_pick.pick.empty"), th.font(Role::Small), th.sem().text_secondary);
            }
            for (at, &f) in fams.iter().enumerate() {
                let top = ui.cursor().top();
                let on = items[f.start..f.end].iter().any(|i| current == Some(i.key()));
                let shown = f.pick(items, current, recent);
                let it = &items[shown];
                let line = Line {
                    key: &it.family,
                    name: family_label(cat, &it.family),
                    second: cat.plural("fam_pick.sizes", (f.end - f.start) as u64),
                    size: false,
                    count: f.end - f.start,
                    unloaded: it.type_id.is_none(),
                };
                if row(ui, th, cat, it, line, on) {
                    out = Some(Out::Choose(shown));
                }
                if on {
                    if let Some(i) = chips(ui, th, cat, u, items, f, current) {
                        out = Some(Out::Choose(i));
                    }
                    reveal(ui, top, current, at + 1);
                }
            }
        });
    ui.spacing_mut().scroll = bar;
    if let Some(text) = roof {
        let link = crate::ui_kit::link_named(ui, &ddc_ui::rtl::display(&text), &text);
        note(ui, "roof", link.rect);
        if link.clicked() {
            out = Some(Out::Roof);
        }
    }
    ui.horizontal_wrapped(|ui| {
        if crate::ui_kit::link_named(ui, &ddc_ui::rtl::display(&whole), &whole).clicked() {
            out = Some(Out::Library);
        }
        let link = crate::ui_kit::link_named(ui, &ddc_ui::rtl::display(&make), &make);
        note(ui, "create", link.rect);
        if link.on_hover_text(cat.t("library_ai.create_tip")).clicked() {
            out = Some(Out::Create(query.clone()));
        }
    });
    out
}

/// Scrolls the list to the chosen family and its sizes (from `top` down to here) when the
/// choice or its place changes and when the picker appears; else the person's scroll stays.
fn reveal(ui: &mut egui::Ui, top: f32, current: Option<(&str, &str)>, place: usize) {
    let key = egui::Id::new("fam_pick.seen");
    let pass = ui.ctx().cumulative_pass_nr();
    let now = (current.map(|c| format!("{} : {}", c.0, c.1)).unwrap_or_default(), place);
    let seen: Option<(u64, (String, usize))> = ui.data(|d| d.get_temp(key));
    if !seen.is_some_and(|(at, what)| at + 1 >= pass && what == now) {
        let block = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.min_rect().bottom());
        let align = (block.height() > ui.clip_rect().height()).then_some(egui::Align::TOP);
        ui.scroll_to_rect_animation(block, align, egui::style::ScrollAnimation::none());
    }
    ui.data_mut(|d| d.insert_temp(key, (pass, now)));
}

/// A door or window tool without a chosen type takes the one used last, if that was a family.
fn preselect(ed: &mut Editor, recent: &[String]) {
    if !ed.opening_mode || ed.otool.ty.like.is_some() {
        return;
    }
    let Some(scope) = tool_scope(ed) else { return };
    let plain = format!("{} : {}", fam_pick::SIMPLE, ed.otool.ty.kind.model_name());
    let items = fam_pick::list(&ed.model, ed.cache_key(), scope);
    for r in recent {
        if *r == plain {
            return;
        }
        if let Some(it) = items.iter().find(|i| i.label() == *r) {
            ed.pick_family_type(fam_pick::id_of(it), it.width, it.height, it.sill);
            return;
        }
    }
}

/// Starts the Component tool with the built-in roof window, its category alone listed.
fn arm_roof(ed: &mut Editor, ctx: &egui::Context, lang: ddc_ui::Lang) {
    let items = fam_pick::list(&ed.model, ed.cache_key(), Scope::All);
    let Some(it) = items.iter().find(|i| i.family == "Roof Window") else { return };
    let pick = crate::tools::component::Pick { family: it.family.clone(), ty: it.ty.clone(), def: it.def.clone() };
    let category = it.category.name().to_string();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("fam_pick.cat"), category));
    crate::tools::component::arm_with(ed, &pick, lang);
}

impl EditorApp {
    /// Opens Properties when a tool that takes a family starts, so the picker is seen at once.
    pub(super) fn family_reveal(&mut self, ctx: &egui::Context) {
        let scope = tool_scope(&mut self.ed);
        if scope != self.chrome.dock.family_tool {
            self.chrome.dock.family_tool = scope;
            self.chrome.dock.family_open = scope.is_some();
            // the words typed for one tool do not filter the next
            ctx.data_mut(|d| d.remove::<String>(egui::Id::new("fam_pick.query")));
        }
    }

    /// The picker section of the Properties panel, for the running tool (`tool`) or for the
    /// selected element; true when its list is shown.
    pub(super) fn family_picker(&mut self, ui: &mut egui::Ui, tool: bool) -> bool {
        crate::family_keep::note_placed(&self.ed, &fam_pick::used_families());
        if fam_pick::take_used(&mut self.prefs.recent_families) {
            self.prefs.save();
        }
        if tool {
            preselect(&mut self.ed, &self.prefs.recent_families);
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
        // folded, the list leaves the panel to the rows it stood in for
        if !open {
            return false;
        }
        let current = cx.current.as_ref().map(|c| (c.0.as_str(), c.1.as_str()));
        let ty = &self.ed.otool.ty;
        let plain = (cx.target == Target::OpeningTool).then(|| fam_pick::simple(cx.scope, ty.width, ty.height)).flatten();
        let plain_on = ty.like.is_none();
        let plain = plain.as_ref().map(|p| (p, plain_on));
        match list_ui(ui, th, cat, u, cx.scope, &items, current, &self.prefs.recent_families, plain, tool) {
            // the size that is already there is not a change (no empty undo step)
            Some(Out::Choose(i)) if current == Some(items[i].key()) => {
                self.ed.say(crate::status::Severity::Info, cat.t("off_why.done"));
            }
            Some(Out::Choose(i)) => choose(&mut self.ed, &cx.target, &items[i]),
            Some(Out::Simple) => {
                self.ed.otool.ty.like = None;
                fam_pick::note_used(fam_pick::SIMPLE, self.ed.otool.ty.kind.model_name());
            }
            Some(Out::Roof) => arm_roof(&mut self.ed, ui.ctx(), self.sh.cat.lang),
            Some(Out::Library) => super::panels::browser::open_library_on(cx.scope),
            Some(Out::Create(query)) => {
                let like = like_of(&items, current, u, cat.lang).or_else(|| {
                    let (it, _) = plain.filter(|p| p.1)?;
                    let name = if cx.scope == Scope::Door { "fam_pick.simple_door" } else { "fam_pick.simple_window" };
                    Some(Like { family: cat.t(name), ty: String::new(), sizes: it.size_text(u, cat.lang), def: None })
                });
                super::panels::library_ai::open_create(cx.scope, like, &query);
            }
            None => {}
        }
        true
    }
}
