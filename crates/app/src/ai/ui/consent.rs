// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What leaves the machine: the consent card, the "what was sent" window, the journal, and the
//! offered schedule export, which goes to a file the person picks and to nowhere else.

use super::kit::{self, space, Button};
use super::{logic, Action, Cx, PanelUi};
use crate::off_why::Why as _;
use crate::query;
use crate::schedule::{self, Cat, Table};
use crate::shell::EditorApp;
use ddc_ui::theme::Role;
use egui::{self, Key, Modifiers, RichText, Ui};
use std::collections::HashSet;

/// Journal rows the window loads; the model keeps its own cap on the table.
pub const AUDIT_ROWS: usize = 2000;

/// Enter takes the primary choice, Esc says no; the text stays in the composer on a no.
pub fn card(ui: &mut Ui, st: &mut PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    let Some(host) = st.consent.clone() else {
        return;
    };
    let focused = kit::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(cat.t("ai.consent.title"))
                .font(th.font(Role::BodyStrong))
                .color(th.c("text.primary")),
        );
        ui.add(
            egui::Label::new(
                RichText::new(&host)
                    .font(th.font(Role::Numeric))
                    .color(th.c("text.primary")),
            )
            .selectable(true)
            .wrap(),
        );
        ui.add_space(space::XS);
        kit::section_title(ui, th, &cat.t("ai.consent.goes"));
        ui.add(
            egui::Label::new(
                RichText::new(cat.t("ai.consent.goes_list"))
                    .font(th.font(Role::Label))
                    .color(th.c("text.primary")),
            )
            .wrap(),
        );
        kit::section_title(ui, th, &cat.t("ai.consent.stays"));
        ui.add(
            egui::Label::new(
                RichText::new(cat.t("ai.consent.stays_list"))
                    .font(th.font(Role::Label))
                    .color(th.c("text.secondary")),
            )
            .wrap(),
        );
        ui.add_space(space::XS);
        kit::checkbox(
            ui,
            th,
            &mut st.consent_snapshots,
            &cat.t("ai.consent.snapshots"),
        );
        kit::caption(ui, th, &cat.t("ai.consent.snapshots_hint"));
        kit::caption(ui, th, &cat.t("ai.consent.snapshots_renders"));
        ui.add_space(space::SM);
        let snapshots = st.consent_snapshots;
        ui.horizontal_wrapped(|ui| {
            if Button::primary(&cat.t("ai.consent.project"))
                .tooltip("", "Enter")
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::ConsentProject { snapshots });
            }
            if Button::secondary(&cat.t("ai.consent.once"))
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::ConsentOnce { snapshots });
            }
            if Button::quiet(&cat.t("ai.consent.no"))
                .tooltip("", "Esc")
                .show(ui, th)
                .clicked()
            {
                acts.push(Action::ConsentNo);
            }
        });
        kit::focus_inside(ui, ui.min_rect())
    });
    // Enter and Esc are the card's only while focus is in it: a stray Enter in the composer
    // must never grant consent.
    if cx.palette_open || st.settings_open || !logic::key_scope(focused) {
        return;
    }
    let snapshots = st.consent_snapshots;
    if ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter)) {
        acts.push(Action::ConsentProject { snapshots });
    } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        acts.push(Action::ConsentNo);
    }
}

/// The question before the first picture goes out, in a window over everything the app shows: the
/// chat keeps its layout, and the address, the text and the answers are read together. It leaves
/// the keyboard alone, only a click on an answer closes it, and it waits while another window
/// stands in its place. Without an answer no picture goes out.
pub(super) fn picture_window(ctx: &egui::Context, st: &PanelUi, cx: &Cx<'_>, running: bool, acts: &mut Vec<Action>) {
    let (th, cat) = (cx.th, cx.cat);
    let Some((key, name)) = st.picture_ask.as_ref() else {
        return;
    };
    let id = window_id();
    let screen = ctx.screen_rect();
    let first = egui::vec2(ddc_ui::theme::layout::DIALOG_CONFIRM, FIRST_H);
    let place = ctx.memory(|m| m.area_rect(id)).unwrap_or_else(|| egui::Rect::from_center_size(screen.center(), first));
    if crate::ui_kit::window_over(ctx, place) || behind_error(ctx) {
        return;
    }
    keep_off_apply(ctx, id, key);
    let mut win = crate::ui_kit::Dialog::new("ddc.ai.pictures", cat.t("ai.pictures.title"), kit::DialogSize::Hud)
        .id(id)
        .size([first.x, 0.0])
        .stable()
        .esc_closes(false);
    if screen.width() < first.x * 2.5 {
        // the middle of a small window is where the plan's buttons are: the far side is free
        let x = if ddc_ui::i18n::rtl() { space::SM } else { screen.right() - first.x - space::XL };
        win = win.first_pos([x, screen.center().y - first.y / 2.0]);
    }
    win.show(ctx, |ui| {
        // the footer's height of the last frame: only the text above it ever scrolls
        let foot_id = id.with("foot");
        let foot = ui.data(|d| d.get_temp::<f32>(foot_id)).unwrap_or(FOOT_GUESS);
        let room = (crate::ui_kit::room_left(ui) - foot).max(0.0);
        let out = egui::ScrollArea::vertical()
            // another address is read from its start
            .id_salt(("ddc.ai.pictures.text", key.as_str()))
            .auto_shrink([false, true])
            .min_scrolled_height(0.0)
            .max_height(room)
            .show(ui, |ui| {
                let room_x = ui.available_width();
                // whatever is wider than the window is cut at its edges, on both sides
                let edge = ui.visuals().clip_rect_margin;
                let clip = ui.clip_rect();
                let x = ui.max_rect().x_range().expand(edge);
                ui.set_clip_rect(clip.intersect(egui::Rect::from_x_y_ranges(x, clip.y_range())));
                let body = |to: &str| cat.tf("ai.pictures.body", &[("to", to)]);
                // right-to-left text breaks at spaces only, whatever the interface language: a
                // longer word would run out of the window
                let by_words = ddc_ui::rtl::contains_rtl(&body(name));
                let (whole, to) = if by_words {
                    let font = th.font(Role::Label);
                    let width = |s: &str| {
                        let s = ddc_ui::rtl::display(s).into_owned();
                        ui.painter().layout_no_wrap(s, font.clone(), th.c("text.primary")).size().x
                    };
                    (broken(name), one_line(name, ui.available_width() * 0.9, width))
                } else {
                    (name.clone(), name.clone())
                };
                kit::say(ui, th, &whole, Role::Numeric, "text.primary");
                ui.add_space(space::XS);
                kit::say(ui, th, &body(&to), Role::Label, "text.primary");
                kit::caption(ui, th, &cat.t("ai.pictures.kept"));
                ui.min_rect().width() <= room_x + 1.0
            });
        crate::ui_kit::mark_scroll(ui, &out);
        // a text that has to scroll is read to its end, and none of it is cut at a side, before it can be allowed
        let read = out.inner && out.state.offset.y + out.inner_rect.height() + 1.0 >= out.content_size.y;
        let top = ui.min_rect().bottom();
        // no key grants it: only a click does
        kit::dialog_footer(ui, |ui| {
            // the lines wrap; should one still be cut at a side, scrolling would not help and the reason says so
            let why = if out.inner { "read_end" } else { "read_width" };
            if Button::primary(&cat.t("ai.pictures.allow")).enabled(read).show(ui, th).why_off(why).clicked() {
                acts.push(Action::Pictures { key: key.clone(), allow: true });
            }
            if Button::quiet(&cat.t("ai.consent.no")).show(ui, th).clicked() {
                acts.push(Action::Pictures { key: key.clone(), allow: false });
            }
            // the window may lie over the chat's own Stop
            if running && Button::secondary(&cat.t("ai.common.stop")).show(ui, th).clicked() {
                acts.push(Action::Cancel);
            }
        });
        let now = ui.min_rect().bottom() - top;
        if (now - foot).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(foot_id, now));
            ui.ctx().request_repaint();
        }
    });
    // nothing that floats may lie over the text while an answer can be clicked
    ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, id));
    if let Some(r) = ctx.memory(|m| m.area_rect(id)) {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(shown_id(), (pass, r)));
    }
}

fn apply_id() -> egui::Id {
    egui::Id::new("ddc.ai.pictures.plan_apply")
}

/// Where the plan card's Apply stands; the question keeps off it.
pub(super) fn plan_apply_at(ctx: &egui::Context, rect: egui::Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(apply_id(), (pass, rect)));
}

/// Moves the question off the plan card's Apply, once per address: after that it is the person's to place.
/// It waits while a button is held or the pointer is in it.
fn keep_off_apply(ctx: &egui::Context, id: egui::Id, key: &str) {
    let pass = ctx.cumulative_pass_nr();
    // a card in a dock is drawn after the question, so its button of the last frame counts too
    let Some((_, apply)) = ctx.data(|d| d.get_temp::<(u64, egui::Rect)>(apply_id())).filter(|(p, _)| p + 1 >= pass) else {
        return;
    };
    let moved = id.with(("off_apply", key));
    let Some(w) = ctx.memory(|m| m.area_rect(id)).filter(|w| w.intersects(apply)) else {
        return;
    };
    if ctx.data(|d| d.get_temp::<bool>(moved)).unwrap_or(false) {
        return;
    }
    // never under the hand: a click on its way must not find another answer; a later frame retries
    let (held, pointer) = ctx.input(|i| (i.pointer.any_down() || i.pointer.any_released(), i.pointer.latest_pos()));
    if held || pointer.is_some_and(|at| w.contains(at)) {
        return;
    }
    let (screen, gap) = (ctx.screen_rect(), space::SM);
    // above it, below it, then beside it: the first place where the whole window fits
    let spots = [
        egui::pos2(w.left(), apply.top() - gap - w.height()),
        egui::pos2(w.left(), apply.bottom() + gap),
        egui::pos2(apply.left() - gap - w.width(), w.top()),
        egui::pos2(apply.right() + gap, w.top()),
    ];
    let free = |p: &egui::Pos2| {
        let to = egui::Rect::from_min_size(*p, w.size());
        screen.contains_rect(to) && !pointer.is_some_and(|at| to.contains(at))
    };
    if let Some(p) = spots.into_iter().find(free) {
        // a centred window is placed by its centre
        let pivot = egui::AreaState::load(ctx, id).map_or(egui::Align2::LEFT_TOP, |a| a.pivot);
        crate::ui_kit::put_at("ddc.ai.pictures", pivot.pos_in_rect(&egui::Rect::from_min_size(p, w.size())));
        ctx.data_mut(|d| d.insert_temp(moved, true));
        ctx.request_repaint();
    }
}

/// `name` for the sentence, no wider than `max`: its start and its end, for the end of a host
/// tells whose it is. The whole name stands above the sentence.
fn one_line(name: &str, max: f32, width: impl Fn(&str) -> f32) -> String {
    if width(name) <= max {
        return name.to_string();
    }
    let cs: Vec<char> = name.chars().collect();
    let cut = |keep: usize| -> String {
        let head = keep / 3;
        cs[..head].iter().chain(&['\u{2026}']).chain(&cs[cs.len() - (keep - head)..]).collect()
    };
    let (mut fits, mut over) = (0, cs.len());
    while over - fits > 1 {
        let mid = (fits + over) / 2;
        if width(&cut(mid)) <= max { fits = mid } else { over = mid }
    }
    cut(fits)
}

/// A right-to-left name with a line break in every word longer than a line; others wrap by themselves.
fn broken(name: &str) -> String {
    const WORD: usize = 24;
    if !ddc_ui::rtl::contains_rtl(name) {
        return name.to_string();
    }
    let (mut out, mut n) = (String::new(), 0);
    for c in name.chars() {
        n = if c.is_whitespace() { 0 } else { n + 1 };
        if n > WORD {
            out.push('\n');
            n = 1;
        }
        out.push(c);
    }
    out
}

fn shown_id() -> egui::Id {
    egui::Id::new("ddc.ai.pictures.shown")
}

/// The question gives way to an error or a warning that has no room beside it.
#[derive(Clone, Copy)]
struct Behind {
    screen: egui::Vec2,
    /// When the last such message went.
    clear: Option<f64>,
}

/// A second click on the message's close button must not land on an answer coming back there.
const BACK_AFTER_S: f64 = 0.5;

fn behind_id() -> egui::Id {
    egui::Id::new("ddc.ai.pictures.behind")
}

fn behind_error(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Behind>(behind_id())).is_some()
}

/// Once a frame after the question: `no_room` says that it keeps the messages off the screen.
pub(super) fn errors_first(ctx: &egui::Context, q: &ddc_ui::notify::Toasts, no_room: bool) {
    use ddc_ui::notify::Level;
    let was = ctx.data(|d| d.get_temp::<Behind>(behind_id()));
    if was.is_none() && !no_room {
        return;
    }
    let (now, screen) = (ctx.input(|i| i.time), ctx.screen_rect().size());
    let bad = q.live.iter().any(|t| matches!(t.level, Level::Error | Level::Warning));
    let next = match was {
        // another window size may have room for both: the question tries again
        Some(b) if bad && b.screen == screen => Some(Behind { screen, clear: None }),
        Some(b) if !bad => {
            let clear = b.clear.unwrap_or(now);
            (now - clear < BACK_AFTER_S).then_some(Behind { screen, clear: Some(clear) })
        }
        _ => (bad && no_room).then_some(Behind { screen, clear: None }),
    };
    ctx.data_mut(|d| match next {
        Some(b) => {
            d.insert_temp(behind_id(), b);
        }
        None => d.remove::<Behind>(behind_id()),
    });
    if next.is_some() != was.is_some() {
        ctx.request_repaint();
    } else if next.is_some_and(|b| b.clear.is_some()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

pub(super) fn window_id() -> egui::Id {
    egui::Id::new("ddc.ai.pictures.window")
}

/// Where the question stands, when this frame draws it.
pub(super) fn picture_window_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, egui::Rect)>(shown_id())).filter(|(p, _)| *p == pass).map(|(_, r)| r)
}

/// Footer height before the first frame has measured it.
const FOOT_GUESS: f32 = 56.0;
/// About the height of the question, before its first frame has measured it.
const FIRST_H: f32 = 240.0;

/// The question drawn alone while a turn runs, for the layout contract.
#[cfg(test)]
pub(crate) fn layout_probe(lang: ddc_ui::Lang) -> crate::layout_contract::Probe {
    let cat = ddc_ui::Catalog::new(lang);
    let ed = crate::editor::Editor::new_in_memory().unwrap();
    let mut st = PanelUi::default();
    let address = "https://api.example.com".to_string();
    st.picture_ask = Some((address.clone(), address));
    let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
    crate::layout_contract::probe_id(window_id(), |ctx| {
        let _ = th.apply(ctx);
        let cx = Cx { th: &th, cat: &cat, ed: &ed, view3d: false, palette_open: false };
        picture_window(ctx, &st, &cx, true, &mut Vec::new());
    })
}

/// On a character boundary.
pub(super) fn clip(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The tool's category names, which are the query's.
/// Category words that have a schedule, in the order of [`schedule_cat`].
pub const SCHEDULE_CATS: [&str; 15] =
    ["wall", "door", "window", "curtain", "panel", "floor", "room", "column", "beam", "roof", "ceiling", "stair", "railing", "mep", "comp"];

/// The refusal of a category without a schedule: the nearest word and every valid one.
pub fn no_schedule(name: &str) -> String {
    let near = ddc_ai::schema::closest_name(name, &SCHEDULE_CATS).map(|n| format!("did you mean {n}? ")).unwrap_or_default();
    ddc_ai::registry::CmdError::wire(
        ddc_ai::registry::ErrorCode::InvalidArgs,
        format!(
            "no schedule for category {}: {near}schedules exist for {}",
            crate::ai::fmt::text(&crate::ai::fmt::clip(name, 40)),
            SCHEDULE_CATS.join(", ")
        ),
    )
}

pub fn schedule_cat(name: &str) -> Option<Cat> {
    Some(match name {
        "wall" => Cat::Walls,
        "door" => Cat::Doors,
        "window" => Cat::Windows,
        "curtain" => Cat::Curtains,
        "panel" => Cat::Panels,
        "floor" | "slab" => Cat::Slabs,
        "room" => Cat::Rooms,
        "column" => Cat::Columns,
        "beam" => Cat::Beams,
        "roof" => Cat::Roofs,
        "ceiling" => Cat::Ceilings,
        "stair" => Cat::Stairs,
        "railing" => Cat::Railings,
        "mep" => Cat::MepRuns,
        "comp" => Cat::Components,
        _ => return None,
    })
}

/// Column indices by key or title (any language: `tbs` share one column order, the first
/// carries the keys). None named: all. Unknown names are an error that lists the valid keys.
pub fn resolve_cols(tbs: &[&Table], names: &[String]) -> Result<Vec<usize>, String> {
    let tb = tbs[0];
    if names.is_empty() {
        return Ok((0..tb.cols.len()).collect());
    }
    let mut cols = vec![];
    let mut unknown = vec![];
    for n in names {
        match find_col(tbs, n) {
            Some(j) => cols.push(j),
            None => unknown.push(n.as_str()),
        }
    }
    if unknown.is_empty() {
        return Ok(cols);
    }
    Err(unknown_names("column(s)", &unknown, tb))
}

/// Alternative words for column keys, tried when a name matches no key or title. Each word
/// lists the keys it can mean; the first one the table has wins.
const ALIASES: &[(&str, &[&str])] = &[
    ("width", &["w"]),
    ("height", &["h"]),
    ("thickness", &["th"]),
    ("length", &["len"]),
    ("volume", &["vol"]),
    ("surface", &["surf"]),
    // a wall's area is its side face, as the quantities tool counts it
    ("area", &["side"]),
    ("name", &["name", "type"]),
    ("fire", &["firerating", "fireresistance"]),
    ("dept", &["department"]),
];

/// The error for names no column answers to: what was asked, the nearest key when one is
/// near, and every valid key.
pub fn unknown_names(what: &str, names: &[&str], tb: &Table) -> String {
    let keys: Vec<&str> = tb.cols.iter().map(|c| c.key.as_str()).collect();
    // words a name can be taken for: the keys, the titles and the synonyms, each leading to a key
    let mut words: Vec<(String, &str)> = vec![];
    for c in &tb.cols {
        words.push((c.key.clone(), c.key.as_str()));
        words.push((c.title.to_lowercase(), c.key.as_str()));
    }
    for (w, ks) in ALIASES {
        if let Some(c) = ks.iter().find_map(|k| tb.cols.iter().find(|c| c.key == *k)) {
            words.push((w.to_string(), c.key.as_str()));
        }
    }
    let list: Vec<&str> = words.iter().map(|w| w.0.as_str()).collect();
    let hints: Vec<String> = names
        .iter()
        .filter_map(|n| {
            let w = ddc_ai::schema::closest_name(n, &list)?;
            let k = words.iter().find(|x| x.0 == w)?.1;
            Some(format!("{} -> {k}", crate::ai::fmt::text(n)))
        })
        .collect();
    let did = if hints.is_empty() { String::new() } else { format!("; did you mean {}", hints.join(", ")) };
    format!(
        "unknown {what}: {}{did}; valid keys: {}",
        names.iter().map(|n| crate::ai::fmt::text(n)).collect::<Vec<_>>().join(", "),
        keys.join(", ")
    )
}

pub fn find_col(tbs: &[&Table], name: &str) -> Option<usize> {
    let name = name.trim();
    let direct = (0..tbs[0].cols.len()).find(|&j| {
        tbs[0].cols[j].key.eq_ignore_ascii_case(name)
            || tbs.iter().any(|t| t.cols.get(j).is_some_and(|c| c.title == name))
    });
    direct.or_else(|| {
        let word = name.to_lowercase().replace([' ', '_', '-'], "");
        let case = (0..tbs[0].cols.len()).find(|&j| {
            tbs.iter().any(|t| t.cols.get(j).is_some_and(|c| c.title.to_lowercase().replace([' ', '_', '-'], "") == word))
        });
        case.or_else(|| {
            let keys = ALIASES.iter().find(|(w, _)| *w == word)?.1;
            keys.iter().find_map(|k| tbs[0].cols.iter().position(|c| c.key == *k))
        })
    })
}

/// Group column by key or title; an unknown name is an error that lists the valid keys.
pub fn resolve_group(tbs: &[&Table], group: Option<&str>) -> Result<Option<usize>, String> {
    let Some(g) = group.map(str::trim).filter(|g| !g.is_empty()) else {
        return Ok(None);
    };
    find_col(tbs, g)
        .map(Some)
        .ok_or_else(|| unknown_names("group column", &[g], tbs[0]))
}

/// Runs `f` on the `first`-language table; only when it fails (a title of the other language)
/// the other variant is built too and `f` runs on both. Saves a second full build per call.
fn with_tables<T>(
    ed: &crate::editor::Editor,
    which: Cat,
    first_ru: bool,
    scope: &schedule::Scope,
    f: impl Fn(&[&Table]) -> Result<T, String>,
) -> Result<(Table, T), String> {
    let lang = |ru: bool| if ru { ddc_ui::i18n::Lang::Ru } else { ddc_ui::i18n::Lang::En };
    let a = schedule::build_scope(ed, which, lang(first_ru), scope);
    match f(&[&a]) {
        Ok(v) => Ok((a, v)),
        Err(_) => {
            let b = schedule::build_scope(ed, which, lang(!first_ru), scope);
            let v = f(&[&a, &b])?;
            Ok((a, v))
        }
    }
}

/// Tool-side check of an export request, so the model gets the error and can retry.
pub fn check_export(
    ed: &crate::editor::Editor,
    cat: &str,
    columns: &[String],
    group: Option<&str>,
    scope: &schedule::Scope,
) -> Result<(), String> {
    let which = schedule_cat(cat).ok_or_else(|| no_schedule(cat))?;
    with_tables(ed, which, false, scope, |tbs| {
        resolve_cols(tbs, columns)?;
        resolve_group(tbs, group).map(|_| ())
    })?;
    Ok(())
}

/// Rows (grouped by the group column, stable inside a group) and columns to save.
pub fn plan_export(
    tbs: &[&Table],
    keep: Option<&HashSet<crate::editor::Sel>>,
    columns: &[String],
    group: Option<&str>,
    units: crate::units::Units,
) -> Result<(Vec<u32>, Vec<usize>), String> {
    let cols = resolve_cols(tbs, columns)?;
    if cols.is_empty() {
        return Err("no columns to export".into());
    }
    let g = resolve_group(tbs, group)?;
    let tb = tbs[0];
    let mut rows: Vec<u32> = schedule::order(tb, &[], None, units)
        .into_iter()
        .filter(|i| match (keep, tb.rows[*i as usize].sel) {
            (Some(k), Some(s)) => k.contains(&s),
            (Some(_), None) => false,
            (None, _) => true,
        })
        .collect();
    if let Some(j) = g {
        schedule::group::sort(tb, &mut rows, &[j], units);
    }
    Ok((rows, cols))
}

/// `Ok(false)`: the person closed the file dialog. Columns match by key or title; none named, all.
pub fn export_offer(
    app: &EditorApp,
    cat: &str,
    filter: Option<&str>,
    columns: &[String],
    group: Option<&str>,
    opts: &crate::ai::sched_tool::ExportOpts,
) -> Result<bool, String> {
    if let Some(p) = &opts.preset {
        return export_preset(app, p, &opts.title, opts.path.as_deref(), opts.links);
    }
    let which =
        schedule_cat(cat).ok_or_else(|| app.sh.cat.tf("ai.export.unknown", &[("cat", cat)]))?;
    let units = app.ed.tool.units;
    let keep: Option<HashSet<crate::editor::Sel>> = match filter.filter(|f| !f.trim().is_empty()) {
        Some(f) => Some(
            query::eval_tool(&app.ed, f)?
                .into_iter()
                .collect(),
        ),
        None => None,
    };
    let ru = app.sh.cat.lang == ddc_ui::Lang::Ru;
    let (tb, (rows, cols)) = with_tables(&app.ed, which, ru, &opts.scope, |tbs| {
        plan_export(tbs, keep.as_ref(), columns, group, units)
    })?;
    let Some(path) = destination(app, opts.path.as_deref(), cat)? else {
        return Ok(false);
    };
    schedule::export_file(None, &tb, &rows, &cols, units, &path, &[])?;
    Ok(true)
}

/// The card of a DWG offer: the command File > Export runs, for the sheets it names (numbers
/// are matched again here: the project may have changed since the offer). With a relative
/// `path` the file goes into the project's folder, else the person picks it.
pub fn dwg_offer(app: &mut EditorApp, numbers: &[String], rel: Option<&str>) -> Result<(), String> {
    let all = app.ed.model.sheets().map_err(|e| e.to_string())?;
    let mut ids = None;
    if !numbers.is_empty() {
        let mut picked = vec![];
        for n in numbers {
            let hit = all.iter().find(|(_, d)| d.number.trim().eq_ignore_ascii_case(n.trim()));
            let Some((id, _)) = hit else {
                return Err(app.sh.cat.tf("dwg.sheet_gone", &[("number", n)]));
            };
            picked.push(*id);
        }
        ids = Some(picked);
    }
    let path = match rel {
        Some(r) => Some(crate::ai::sched_tool::card_file(app.ed.model.db_path().as_deref(), r)?),
        None => None,
    };
    crate::dwg_export::request(ids, path);
    app.run(crate::dwg_export::CMD);
    Ok(())
}

/// The card of a family offer: the family (project or built-in) as glb or STEP, one type. With a
/// relative `path` the file goes into the project's folder, else the person picks it.
/// `Ok(false)`: the file dialog was closed.
pub fn family_export(
    app: &EditorApp,
    name: &str,
    ty: Option<&str>,
    ext: &str,
    rel: Option<&str>,
) -> Result<bool, String> {
    let def = crate::ai::fam_tools::any_def(&app.ed.model, name)
        .ok_or_else(|| format!("no family {name}"))?;
    let bytes = ddc_io::family_export::file_bytes(&def, ext, ty)?;
    let path = match rel {
        Some(r) => crate::ai::sched_tool::card_file(app.ed.model.db_path().as_deref(), r)?,
        None => {
            let label = if ext == "glb" { "glTF" } else { "STEP" };
            let Some(f) = crate::file_pick::Dlg::new()
                .add_filter(label, &[ext])
                .set_file_name(format!("{name}.{ext}"))
                .save_file()
            else {
                return Ok(false);
            };
            f
        }
    };
    ddc_io::fsutil::replace_durably_bytes(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// The AI's schedule as the view shows it (groups and subtotals included) in an .xlsx the
/// person names. `Ok(false)`: the file dialog was closed.
pub fn export_preset(
    app: &EditorApp,
    p: &crate::schedule::ui::preset::Preset,
    title: &str,
    rel: Option<&str>,
    links: bool,
) -> Result<bool, String> {
    let ru = app.sh.cat.lang == ddc_ui::Lang::Ru;
    let lang = if ru { ddc_ui::i18n::Lang::Ru } else { ddc_ui::i18n::Lang::En };
    let Some(path) = destination(app, rel, title)? else {
        return Ok(false);
    };
    crate::ai::sched_tool::write_schedule(&app.ed, p, title, links, lang, &path)?;
    Ok(true)
}

/// The file the card writes: the path the request named (inside the project's folder, made
/// when missing), else the one the person picks. `Ok(None)`: the dialog was closed.
fn destination(app: &EditorApp, rel: Option<&str>, title: &str) -> Result<Option<std::path::PathBuf>, String> {
    if let Some(r) = rel {
        return crate::ai::sched_tool::card_file(app.ed.model.db_path().as_deref(), r).map(Some);
    }
    Ok(crate::file_pick::Dlg::new()
        .add_filter("XLSX", &["xlsx"])
        .add_filter("CSV", &["csv"])
        .add_filter("PDF", &["pdf"])
        .set_file_name(format!("{title}.xlsx"))
        .save_file())
}

/// The last request's task journal as a JSON file the person names. `Ok(false)`: the dialog
/// was closed. No request text beyond the task head, no tool arguments or results.
/// The journal and the dialog's action log: JSON keeps both, CSV is the action log alone.
pub fn export_journal(
    app: &EditorApp,
    j: &ddc_ai::TaskJournal,
    acts: &[super::action_log::Act],
) -> Result<bool, String> {
    let name = format!("{}.json", app.sh.cat.t("ai.journal.file"));
    let Some(path) = crate::file_pick::Dlg::new()
        .add_filter("JSON", &["json"])
        .add_filter("CSV", &["csv"])
        .set_file_name(name)
        .save_file()
    else {
        return Ok(false);
    };
    write_log(j, acts, &path)?;
    Ok(true)
}

fn write_log(j: &ddc_ai::TaskJournal, acts: &[super::action_log::Act], path: &std::path::Path) -> Result<(), String> {
    let csv = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if csv {
        return ddc_io::fsutil::replace_durably_bytes(path, super::action_log::to_csv(acts).as_ref());
    }
    if acts.is_empty() {
        return write_journal(j, path);
    }
    let mut v = j.to_json();
    if let Some(o) = v.as_object_mut() {
        o.insert("actions".into(), super::action_log::to_json(acts));
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    ddc_io::fsutil::replace_durably_bytes(path, text.as_ref())
}

fn write_journal(j: &ddc_ai::TaskJournal, path: &std::path::Path) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&j.to_json()).map_err(|e| e.to_string())?;
    ddc_io::fsutil::replace_durably_bytes(path, text.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_journal_file_is_the_journal_json() {
        let mut j = ddc_ai::TaskJournal::new("four gazebos");
        j.steps.push(ddc_ai::StepRecord {
            n: 1,
            role: ddc_ai::StepRole::Planner,
            model: "m".into(),
            tokens_in: 12_000,
            tokens_cached: 9_000,
            tokens_out: 2_100,
            cost: Some(0.05),
            charged: None,
            ms: 900,
            tools: vec!["create_geometry".into()],
        });
        j.end = Some("answered".into());
        let dir = std::env::temp_dir().join(format!("ddc_journal_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("journal.json");
        write_journal(&j, &path).unwrap();
        let back: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back, j.to_json());
        assert_eq!(back["steps"][0]["tools"][0], "create_geometry");
        assert_eq!(back["totals"]["tokens_cached"], 9000);
        let acts = super::super::action_log::collect(&[], &j, &[]);
        write_log(&j, &acts, &path).unwrap();
        let back: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back["steps"], j.to_json()["steps"]);
        assert_eq!(back["actions"][0]["tokens_out"], 2100, "the action log goes with the journal");
        let csv = dir.join("actions.CSV");
        write_log(&j, &acts, &csv).unwrap();
        assert!(std::fs::read_to_string(&csv).unwrap().starts_with("n,kind,name,ok,ms,"));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&csv);
    }

    #[test]
    fn second_language_table_is_built_only_on_a_miss() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let calls = std::cell::Cell::new(0);
        let (_, n) = with_tables(&ed, Cat::Walls, false, &schedule::Scope::Building, |tbs| {
            calls.set(calls.get() + 1);
            Ok(tbs.len())
        })
        .unwrap();
        assert_eq!((n, calls.get()), (1, 1));
        calls.set(0);
        let (_, n) = with_tables(&ed, Cat::Walls, true, &schedule::Scope::Building, |tbs| {
            calls.set(calls.get() + 1);
            if tbs.len() == 1 { Err("miss".to_string()) } else { Ok(tbs.len()) }
        })
        .unwrap();
        assert_eq!((n, calls.get()), (2, 2));
    }

    fn sample() -> Table {
        use crate::schedule::{col, Edit, Kind, Row, Val};
        let r = |id: i64, ty: &str, len: f64| Row {
            sel: None,
            id,
            sub: 0,
            vals: vec![Val::N(id as f64), Val::T(ty.into()), Val::N(len)],
        };
        Table {
            cat: Cat::Walls,
            cols: vec![
                col("id", "Id", Kind::Int, Edit::No),
                col("type", "Type", Kind::Text, Edit::No),
                col("len", "Length", Kind::Len, Edit::No),
            ],
            rows: vec![r(1, "b", 1.0), r(2, "a", 2.0), r(3, "b", 3.0), r(4, "a", 4.0)],
            row_phase: vec![None; 4], levels: Default::default(), scope: Default::default(),
            phases: vec![],
            format: vec![],
            gaps: Default::default(),
        }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn export_schedule_unknown_column_is_tool_error() {
        let tb = sample();
        let e = resolve_cols(&[&tb], &names(&["len", "lenght", "colour"])).unwrap_err();
        assert!(e.contains("lenght") && e.contains("colour"), "{e}");
        assert!(e.contains("id, type, len"), "{e}");
        let g = resolve_group(&[&tb], Some("tyep")).unwrap_err();
        assert!(g.contains("tyep") && g.contains("id, type, len"), "{g}");
    }

    #[test]
    fn column_names_take_synonyms_and_misspellings_name_the_nearest_key() {
        let tb = sample();
        assert_eq!(resolve_cols(&[&tb], &names(&["Length", "name", "LEN"])).unwrap(), vec![2, 1, 2]);
        let e = resolve_cols(&[&tb], &names(&["lenght"])).unwrap_err();
        assert!(e.contains("did you mean lenght -> len"), "{e}");
        let g = resolve_group(&[&tb], Some("tyep")).unwrap_err();
        assert!(g.contains("tyep -> type"), "{g}");
    }

    #[test]
    fn export_offer_groups_rows() {
        use crate::units::Units;
        let tb = sample();
        let (rows, cols) = plan_export(&[&tb], None, &names(&["id"]), Some("type"), Units::Metric)
            .unwrap();
        assert_eq!(cols, vec![0]);
        // group "a" first, source order kept inside each group
        assert_eq!(rows, vec![1, 3, 0, 2]);
    }

    #[test]
    fn export_offer_zero_columns_refused() {
        use crate::units::Units;
        let mut tb = sample();
        tb.cols.clear();
        let e = plan_export(&[&tb], None, &[], None, Units::Metric).unwrap_err();
        assert!(e.contains("no columns"), "{e}");
        let tb = sample();
        assert!(plan_export(&[&tb], None, &names(&["zzz"]), None, Units::Metric).is_err());
    }

    #[test]
    fn valid_request_unchanged() {
        use crate::units::Units;
        let tb = sample();
        let (rows, cols) =
            plan_export(&[&tb], None, &names(&["Length", "id"]), None, Units::Metric).unwrap();
        assert_eq!(cols, vec![2, 0]);
        assert_eq!(rows, vec![0, 1, 2, 3]);
        let (_, all) = plan_export(&[&tb], None, &[], None, Units::Metric).unwrap();
        assert_eq!(all, vec![0, 1, 2]);
    }

    #[test]
    fn clip_stays_on_a_character() {
        assert_eq!(clip("\u{430}\u{431}\u{432}", 3), "\u{430}");
        assert_eq!(clip("\u{430}\u{431}\u{432}", 100), "\u{430}\u{431}\u{432}");
    }

    #[test]
    fn every_query_category_of_a_schedule_maps() {
        for c in [
            "wall", "door", "window", "curtain", "floor", "room", "column", "beam", "roof",
            "ceiling", "stair", "railing", "mep", "comp",
        ] {
            assert!(schedule_cat(c).is_some(), "{c}");
        }
        assert!(schedule_cat("nonsense").is_none());
    }

    const DESK: &str = "family Desk
category furniture
param Width length type 1200mm
type \"Wide\" Width=1800mm
extrude Board rect(0, 0, Width, 600mm) z(0, 40mm)
";

    fn app_at(file: Option<&std::path::Path>) -> EditorApp {
        let m = ddc_model::Model::open(file.map_or(":memory:", |p| p.to_str().unwrap())).unwrap();
        let mut ed = crate::editor::Editor::seeded(m).unwrap();
        ed.model.load_family(DESK).unwrap();
        EditorApp::new(ed, None, "test".into())
    }

    #[test]
    fn a_family_offer_writes_glb_and_step_into_the_project_folder_and_refuses_the_rest() {
        let d = std::env::temp_dir().join(format!("ddc-fam-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let a = app_at(Some(&d.join("p.ddc")));
        assert_eq!(family_export(&a, "Desk", Some("Wide"), "glb", Some("out/desk.glb")), Ok(true));
        assert!(std::fs::read(d.join("out/desk.glb")).unwrap().starts_with(b"glTF"));
        assert_eq!(family_export(&a, "Desk", None, "step", Some("desk.step")), Ok(true));
        let step = std::fs::read_to_string(d.join("desk.step")).unwrap();
        assert!(step.starts_with("ISO-10303-21"), "{}", &step[..20.min(step.len())]);
        assert_eq!(family_export(&a, "Table", None, "glb", Some("table.glb")), Ok(true), "a built-in library family");
        assert!(family_export(&a, "Ghost", None, "glb", Some("g.glb")).is_err(), "unknown family");
        assert!(family_export(&a, "Desk", Some("Nope"), "glb", Some("n.glb")).is_err(), "unknown type");
        assert!(family_export(&a, "Desk", None, "obj", Some("d.obj")).is_err(), "not a 3D file");
        assert!(!d.join("g.glb").exists() && !d.join("n.glb").exists() && !d.join("d.obj").exists());
        let mem = app_at(None);
        assert!(family_export(&mem, "Desk", None, "glb", Some("x.glb")).is_err(), "unsaved project has no folder");
        let _ = std::fs::remove_dir_all(&d);
    }
}
