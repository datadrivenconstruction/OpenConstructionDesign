// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Describe any element" of the component library: the field above the cards, the card that
//! leads to it, the running request, and the made family before it is saved. The drawing side
//! only writes down what was asked (`Act`); `after` does it with the program at hand.

use crate::fault::Said as _;
use std::cell::RefCell;
use std::collections::HashMap;

use super::library_card;
use super::library_win::{category_label, family_label, pick_of, Library};
use crate::ai::cost_guard::Stop;
use crate::ai::make_family::{self, Job, Like, Made, Order, Seed};
use crate::ai::ui::connect;
use crate::ai::ui::family_link::{self, Way};
use crate::complib::{self, Entry, Source};
use crate::fam_pick::Scope;
use crate::jobs::JobView;
use crate::off_why::Why as _;
use crate::shell::EditorApp;
use crate::ui_kit::{self as kit, KitScroll};
use ddc_ai::family_quick::Why;
use ddc_geom::component::{Category, Hosting, Kind};
use ddc_ui::theme::{icon_size, space, stroke, Role};
use ddc_ui::widgets::{self, Button, TextField, Tone};
use ddc_ui::{Catalog, Theme};
use egui::{self, Layout};

/// Letters of the query an offer button shows.
const QUERY_SHOWN: usize = 32;
/// Room of the parameters beside the pictures, at least.
const PARAMS_W: f32 = 220.0;
const TYPE_MIN_W: f32 = 120.0;

/// What a request makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want {
    New,
    Change,
}

/// What stands under the field until it is answered.
enum Note {
    Consent { host: String, want: Want },
    Money { stop: Stop, want: Want },
    LocalOnly,
    BadAddress(String),
    Failed { why: Why, want: Want },
    Error(String),
}

/// Name and category of the family about to be saved.
struct Keep {
    name: String,
    category: usize,
    error: Option<String>,
    /// The name is one of the person's own families: it may be replaced, once they say so.
    own: bool,
}

/// A saved family of the person under change.
struct Mine {
    name: String,
    /// The new name; `None`: it is about to be deleted.
    to: Option<String>,
    error: Option<String>,
}

enum Act {
    Make(Want),
    Allow { host: String, always: bool, want: Want },
    Raise { stop: Stop, want: Want },
    Cancel,
    Settings,
    Save { replace: bool },
    Place,
    Editor,
    Rename(Box<Entry>, String),
    Delete(Box<Entry>),
}

#[derive(Default)]
struct State {
    text: String,
    seed: Seed,
    connected: bool,
    /// Set by a picture script: the connection as shown, whatever the program has.
    shown_as: Option<bool>,
    job: Option<(Job, Want)>,
    /// Stopped requests whose cost is still to come.
    ending: Vec<Job>,
    made: Option<Made>,
    /// The family before the last change by words.
    before: Option<Made>,
    /// The made family is on screen in place of the cards.
    showing: bool,
    change: String,
    /// Values being typed: text and why it was refused.
    edits: HashMap<usize, (String, Option<String>)>,
    keep: Option<Keep>,
    mine: Option<Mine>,
    note: Option<Note>,
    act: Option<Act>,
    /// The connection settings are open; the library waits behind them.
    away: bool,
    /// Frames that still ask for the keyboard: a window's first ones only measure it.
    focus: u8,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Widget id of the description field.
pub fn field_id() -> egui::Id {
    egui::Id::new("c.lib.ai.text")
}

/// Widget id of the "change by words" field.
pub fn change_id() -> egui::Id {
    egui::Id::new("c.lib.ai.change")
}

/// Example descriptions of a category; one without its own shows the general ones.
fn examples(category: Option<Category>) -> [&'static str; 3] {
    match category {
        Some(Category::Door) => ["library_ai.ex.door1", "library_ai.ex.door2", "library_ai.ex.door3"],
        Some(Category::Window) => ["library_ai.ex.window1", "library_ai.ex.window2", "library_ai.ex.window3"],
        Some(Category::Furniture | Category::Casework) => {
            ["library_ai.ex.furniture1", "library_ai.ex.furniture2", "library_ai.ex.furniture3"]
        }
        Some(Category::Plumbing) => ["library_ai.ex.plumbing1", "library_ai.ex.plumbing2", "library_ai.ex.plumbing3"],
        Some(Category::Lighting | Category::Electrical) => {
            ["library_ai.ex.lighting1", "library_ai.ex.lighting2", "library_ai.ex.lighting3"]
        }
        Some(Category::Equipment | Category::AirTerminal) => {
            ["library_ai.ex.equipment1", "library_ai.ex.equipment2", "library_ai.ex.equipment3"]
        }
        Some(Category::Structural | Category::Stairs) => {
            ["library_ai.ex.structural1", "library_ai.ex.structural2", "library_ai.ex.structural3"]
        }
        _ => ["library_ai.ex.any1", "library_ai.ex.any2", "library_ai.ex.any3"],
    }
}

fn category_of(name: Option<&str>) -> Option<Category> {
    Category::ALL.into_iter().find(|c| Some(c.name()) == name)
}

/// What a tool or an element of `scope` says about a new family.
pub(crate) fn seed_of(scope: Scope, like: Option<Like>) -> Seed {
    let (category, hosting) = match scope {
        Scope::Door => (Some(Category::Door), Some(Hosting::Wall)),
        Scope::Window => (Some(Category::Window), Some(Hosting::Wall)),
        Scope::One(c) => (Some(c), None),
        Scope::Cats([c]) => (Some(*c), None),
        Scope::Cats(_) | Scope::All => (None, None),
    };
    Seed { category, hosting, like }
}

/// Opens the library on the category of `scope` with the field ready; `text` is what the person
/// was looking for.
pub(crate) fn open_create(scope: Scope, like: Option<Like>, text: &str) {
    super::browser::open_library_on(scope);
    let seed = seed_of(scope, like);
    super::browser::with(|s| {
        if let Some(l) = &mut s.library {
            l.category = seed.category.map(|c| c.name().to_string());
        }
    });
    with(|s| {
        s.seed = seed;
        s.showing = false;
        s.focus = 4;
        if !text.trim().is_empty() {
            s.text = text.trim().to_string();
        }
    });
}

/// The library opens without a wish of a tool or an element.
pub(crate) fn forget_seed() {
    with(|s| s.seed = Seed::default());
}

/// The made family is shown in place of the cards.
pub(super) fn showing() -> bool {
    with(|s| s.showing && s.made.is_some())
}

/// The library waits behind the connection settings.
pub(super) fn away() -> bool {
    with(|s| s.away)
}

/// The running request, for the list of tasks.
pub(crate) fn job_view() -> Option<JobView> {
    with(|s| s.job.as_ref().map(|j| j.0.view()))
}

pub(crate) fn cancel() {
    with(|s| {
        if let Some((j, _)) = s.job.take() {
            j.cancel();
            s.ending.push(j);
        }
    });
}

/// Another project is open: its requests are not ours. A made family stays, it is not saved yet.
pub(crate) fn on_model_reset() {
    cancel();
    with(|s| {
        // an unsaved project has no name to tell it from the next one: nothing is booked on it
        s.ending.retain(|j| j.project.as_ref().is_some_and(|p| !p.is_empty()));
        s.note = None;
        s.seed = Seed::default();
    });
}

/// The query as long as a button can hold it.
fn short(q: &str) -> String {
    let q = q.trim();
    if q.chars().count() <= QUERY_SHOWN {
        return q.to_string();
    }
    q.chars().take(QUERY_SHOWN).collect::<String>().trim_end().to_string() + "\u{2026}"
}

/// The field, its examples and what the last request came to, above the cards.
pub(super) fn bar(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &Library) {
    with(|s| {
        if s.job.is_some() {
            running(ui, th, cat, s);
        } else {
            entry(ui, th, cat, lib, s);
        }
        note(ui, th, cat, s);
        ready_strip(ui, th, cat, s);
    });
}

fn entry(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &Library, s: &mut State) {
    let hint = cat.t("library_ai.hint");
    let mut go = false;
    ui.horizontal(|ui| {
        ui.with_layout(kit::from_far_end(ui), |ui| {
            let some = !s.text.trim().is_empty();
            let b = if s.connected {
                let label = cat.t("library_ai.create");
                let b = ui.add_enabled_ui(some, |ui| match some {
                    true => kit::primary_button(ui, label, true),
                    false => kit::secondary_button(ui, label),
                });
                b.inner.why_hover(cat.t("library_ai.create_off")).on_hover_text(cat.t("library_ai.create_tip"))
            } else {
                kit::secondary_button(ui, cat.t("library_ai.connect")).on_hover_text(cat.t("library_ai.connect_tip"))
            };
            go |= b.clicked();
            kit::column_left_over(ui, |ui| {
                let w = ui.available_width();
                let out = TextField::new(&mut s.text)
                    .id(field_id())
                    .hint(&hint)
                    .labelled_by(field_id().with("lbl"), &hint)
                    .width(w)
                    .show(ui, th);
                go |= kit::enter_runs(ui, &out.response) && !s.text.trim().is_empty();
            });
        });
    });
    if s.focus > 0 {
        s.focus -= 1;
        ui.ctx().memory_mut(|m| m.request_focus(field_id()));
        ui.ctx().request_repaint();
    }
    if go {
        s.note = None;
        s.act = Some(if s.connected { Act::Make(Want::New) } else { Act::Settings });
    }
    let sem = th.sem();
    let only = cat.t("library_ai.only_examples");
    widgets::wrapped_label(ui, &only, th.font(Role::Small), sem.text_secondary, 2);
    if !s.connected {
        widgets::wrapped_label(ui, &cat.t("library_ai.no_ai"), th.font(Role::Small), sem.text_primary, 2);
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        let mut room = ui.available_width();
        if let Some(l) = s.seed.like.clone() {
            let name = format!("{} {}", family_label(cat, &l.family), l.sizes);
            let label = cat.tf("library_ai.like", &[("name", name.trim())]);
            let b = Button::secondary(&label).small();
            room -= b.width(ui, th) + space::SM;
            if b.show(ui, th).on_hover_text(cat.t("library_ai.like_tip")).clicked() {
                s.seed.like = None;
            }
        }
        let category = category_of(lib.category.as_deref()).or(s.seed.category);
        for (i, key) in examples(category).into_iter().enumerate() {
            let text = cat.t(key);
            let b = Button::quiet(&text).small();
            let w = b.width(ui, th) + space::SM;
            // whole examples only: one that does not fit the row is left out
            if i > 0 && w > room {
                continue;
            }
            room -= w;
            if b.show(ui, th).on_hover_text(cat.t("library_ai.ex_tip")).clicked() {
                s.text = text.clone();
                s.focus = 1;
            }
        }
    });
}

/// The running request: what it does, for how long, how much came, and Cancel.
fn running(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State) {
    let Some((j, _)) = &s.job else { return };
    let time = crate::jobs::clock(j.seconds() as f64);
    let phase = cat.t(j.phase.key());
    let label = match j.tokens {
        0 => cat.tf("library_ai.progress", &[("phase", &phase), ("time", &time)]),
        n => cat.tf("library_ai.progress_n", &[("phase", &phase), ("time", &time), ("n", &n.to_string())]),
    };
    let mut stop = false;
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(kit::from_far_end(ui), |ui| {
                stop = kit::secondary_button(ui, cat.t("ux_library.cancel")).on_hover_text(cat.t("library_ai.cancel_tip")).clicked();
                kit::column_left_over(ui, |ui| widgets::progress(ui, th, None, &label));
            });
        });
    });
    if stop {
        s.act = Some(Act::Cancel);
    }
}

/// One sentence on a failed request: why, and what to do next.
fn failed_text(cat: &Catalog, why: &Why) -> (String, String) {
    let text = cat.tf("library_ai.failed", &[("why", &cat.t(why.key()))]);
    let next = match why {
        Why::NoAnswer(_) => "library_ai.next.no_answer",
        Why::Cut => "library_ai.next.cut",
        Why::Invalid(_) => "library_ai.next.invalid",
        Why::Cancelled | Why::NotHere => "library_ai.next.again",
    };
    (text, cat.t(next))
}

/// What has to be answered or known before the next request.
fn note(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State) {
    let Some(n) = &s.note else { return };
    let sem = th.sem();
    let (mut act, mut close) = (None, false);
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        let line = |ui: &mut egui::Ui, text: &str, color, rows| {
            widgets::wrapped_label(ui, text, th.font(Role::Body), color, rows);
        };
        match n {
            Note::Consent { host, want } => {
                let title = format!("{} {host}", cat.t("ai.consent.title"));
                widgets::wrapped_label(ui, &title, th.font(Role::BodyStrong), sem.text_primary, 2);
                line(ui, &cat.t("library_ai.goes"), sem.text_secondary, 3);
                ui.horizontal_wrapped(|ui| {
                    for (key, always) in [("ai.consent.once", false), ("ai.consent.project", true)] {
                        if kit::secondary_button(ui, cat.t(key)).clicked() {
                            act = Some(Act::Allow { host: host.clone(), always, want: *want });
                        }
                    }
                    close = kit::secondary_button(ui, cat.t("ai.consent.no")).clicked();
                });
            }
            Note::Money { stop, want } => {
                let (text, raise) = family_link::stop_words(cat, stop);
                line(ui, &text, sem.text_primary, 3);
                ui.horizontal_wrapped(|ui| {
                    if kit::secondary_button(ui, raise).clicked() {
                        act = Some(Act::Raise { stop: *stop, want: *want });
                    }
                    close = kit::secondary_button(ui, cat.t("ux_library.cancel")).clicked();
                });
            }
            Note::LocalOnly | Note::BadAddress(_) => {
                match n {
                    Note::BadAddress(e) => line(ui, &cat.tf("library_ai.bad_address", &[("why", e)]), sem.danger, 3),
                    _ => line(ui, &cat.t("ai.state.local_only.hint"), sem.text_primary, 3),
                }
                ui.horizontal_wrapped(|ui| {
                    if kit::secondary_button(ui, cat.t("library_ai.settings")).clicked() {
                        act = Some(Act::Settings);
                    }
                    close = kit::secondary_button(ui, cat.t("library_ai.close")).clicked();
                });
            }
            Note::Failed { why, want } => {
                let (text, next) = failed_text(cat, why);
                line(ui, &text, sem.danger, 2);
                line(ui, &next, sem.text_primary, 2);
                if let Why::NoAnswer(e) = why {
                    widgets::wrapped_label(ui, e, th.font(Role::Small), sem.text_secondary, 2);
                }
                ui.horizontal_wrapped(|ui| {
                    if kit::secondary_button(ui, cat.t("library_ai.again")).clicked() {
                        act = Some(Act::Make(*want));
                    }
                    if matches!(why, Why::NoAnswer(_)) && kit::secondary_button(ui, cat.t("library_ai.settings")).clicked() {
                        act = Some(Act::Settings);
                    }
                    close = kit::secondary_button(ui, cat.t("library_ai.close")).clicked();
                });
            }
            Note::Error(e) => {
                line(ui, e, sem.danger, 3);
                close = kit::secondary_button(ui, cat.t("library_ai.close")).clicked();
            }
        }
    });
    if close || act.is_some() {
        s.note = None;
    }
    if act.is_some() {
        s.act = act;
    }
}

/// A made family that is neither on screen nor saved.
fn ready_strip(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State) {
    let Some(m) = &s.made else { return };
    let text = cat.tf("library_ai.not_saved", &[("name", m.name())]);
    let (mut show, mut drop) = (false, false);
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(kit::from_far_end(ui), |ui| {
                show = kit::secondary_button(ui, cat.t("library_ai.show")).clicked();
                drop = kit::secondary_button(ui, cat.t("library_ai.discard")).clicked();
                kit::column_left_over(ui, |ui| {
                    widgets::wrapped_label(ui, &text, th.font(Role::Body), th.sem().text_primary, 2)
                });
            });
        });
    });
    s.showing |= show;
    if drop {
        discard(s);
    }
}

fn discard(s: &mut State) {
    s.made = None;
    s.before = None;
    s.keep = None;
    s.edits.clear();
    s.showing = false;
}

/// The first card of every list: it leads to the field, with the search taken along.
pub(super) fn create_card(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, size: egui::Vec2, query: &str) {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let (title, sub) = (cat.t("library_ai.card"), cat.t("library_ai.card_sub"));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &title));
    if ui.is_rect_visible(rect) {
        let s = th.sem();
        let hot = resp.hovered() || resp.has_focus();
        let fill = if hot { ddc_ui::theme::over_rgba(s.bg_hover, s.bg_panel) } else { s.bg_panel };
        let line = egui::Stroke::new(stroke::HAIRLINE, s.accent);
        ui.painter().rect(rect, th.radius("lg"), fill, line, egui::StrokeKind::Inside);
        let side = icon_size::XL;
        let icon = egui::Rect::from_center_size(rect.center_top() + egui::vec2(0.0, rect.height() * 0.3), egui::vec2(side, side));
        widgets::with_icons(ui.ctx(), |icons| icons.paint(ui, "spark", side as u32, icon, s.accent));
        let text = egui::Rect::from_min_max(
            egui::pos2(rect.left() + space::SM, icon.bottom() + space::MD),
            rect.right_bottom() - egui::vec2(space::SM, space::SM),
        );
        let layout = Layout::top_down(kit::text_side(ui));
        let mut tui = ui.new_child(egui::UiBuilder::new().max_rect(text).layout(layout));
        tui.spacing_mut().item_spacing.y = space::XXS;
        widgets::wrapped_label(&mut tui, &title, th.font(Role::BodyStrong), s.text_primary, 2);
        widgets::wrapped_label(&mut tui, &sub, th.font(Role::Small), s.text_secondary, 3);
    }
    if resp.on_hover_text(cat.t("library_ai.create_tip")).clicked() {
        with(|s| {
            if s.text.trim().is_empty() {
                s.text = query.trim().to_string();
            }
            s.focus = 2;
        });
    }
}

/// An empty list: the first button makes what is missing, the second is the old way out. True
/// when that one was pressed.
pub(super) fn empty(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, title: &str, hint: &str, query: &str, other: &str) -> bool {
    let q = short(query);
    let label = match q.is_empty() {
        true => cat.t("library_ai.card"),
        false => cat.tf("library_ai.create_query", &[("query", &q)]),
    };
    if widgets::surface::empty_state(ui, th, None, title, hint, Some(&label)) {
        with(|s| {
            if q.is_empty() {
                s.focus = 2;
                return;
            }
            s.text = query.trim().to_string();
            s.note = None;
            s.act = s.job.is_none().then_some(if s.connected { Act::Make(Want::New) } else { Act::Settings });
        });
    }
    ui.add_space(space::SM);
    ui.vertical_centered(|ui| kit::secondary_button(ui, other).clicked()).inner
}

/// The made family in place of the cards: 3D, plan, parameters, and what to do with it.
pub(super) fn result(ui: &mut egui::Ui, th: &Theme, cat: &Catalog) {
    with(|s| {
        let Some(mut made) = s.made.take() else { return };
        let mut drop = false;
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            match s.keep.take() {
                Some(_) => {}
                None => s.showing = false,
            }
        }
        head(ui, th, cat, s, &made);
        ui.add_space(space::SM);
        if s.job.is_some() {
            running(ui, th, cat, s);
        } else if s.keep.is_some() {
            keep_card(ui, th, cat, s);
        } else {
            change_row(ui, th, cat, s, &mut made);
        }
        note(ui, th, cat, s);
        let side = kit::text_side(ui);
        ui.with_layout(Layout::bottom_up(side), |ui| {
            drop = footer(ui, th, cat, s, &made);
            ui.separator();
            ui.with_layout(Layout::top_down(side), |ui| {
                ui.horizontal_top(|ui| {
                    let h = ui.available_height();
                    let gap = 2.0 * (ui.spacing().item_spacing.x + space::SM);
                    let pic = ((ui.available_width() - 2.0 * gap - PARAMS_W) / 2.0).clamp(TYPE_MIN_W, 256.0);
                    let pane = |ui: &mut egui::Ui, id: &str, w: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.allocate_ui_with_layout(egui::vec2(w, h), Layout::top_down(side), |ui| {
                            ui.set_min_size(egui::vec2(w, h));
                            egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).kit_show(ui, |ui| add(ui));
                        });
                    };
                    pane(ui, "c.lib.ai.3d", pic, &mut |ui| library_card::picture(ui, th, cat, &made.entry, made.ty.as_deref()));
                    ui.separator();
                    pane(ui, "c.lib.ai.plan", pic, &mut |ui| plan(ui, th, cat, &made));
                    ui.separator();
                    let w = ui.available_width();
                    pane(ui, "c.lib.ai.params", w, &mut |ui| params(ui, th, cat, s, &mut made));
                });
            });
        });
        if drop {
            discard(s);
        } else {
            s.made = Some(made);
        }
    });
}

/// Back to the cards, the name and what kind of element it is.
fn head(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State, made: &Made) {
    ui.horizontal(|ui| {
        ui.with_layout(kit::from_far_end(ui), |ui| {
            if kit::secondary_button(ui, cat.t("library_ai.back")).on_hover_text(cat.t("library_ai.back_tip")).clicked() {
                s.showing = false;
                s.keep = None;
            }
            widgets::badge(ui, th, &cat.t("library_ai.unsaved"), Tone::Accent);
            widgets::badge(ui, th, &category_label(cat, made.entry.fam.category.name()), Tone::Neutral);
            kit::column_left_over(ui, |ui| {
                widgets::elided_label(ui, made.name(), th.font(Role::Title), th.sem().text_primary)
            });
        });
    });
}

/// "Change by words", and the way back to the family before the last change.
fn change_row(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State, made: &mut Made) {
    let hint = cat.t("library_ai.change_hint");
    let (mut go, mut undo) = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(kit::from_far_end(ui), |ui| {
            go = kit::secondary_button(ui, cat.t("library_ai.change")).on_hover_text(cat.t("library_ai.change_tip")).clicked();
            if s.before.is_some() {
                undo = kit::secondary_button(ui, cat.t("library_ai.undo")).on_hover_text(cat.t("library_ai.undo_tip")).clicked();
            }
            kit::column_left_over(ui, |ui| {
                let w = ui.available_width();
                let out = TextField::new(&mut s.change)
                    .id(change_id())
                    .hint(&hint)
                    .labelled_by(change_id().with("lbl"), &hint)
                    .width(w)
                    .show(ui, th);
                go |= kit::enter_runs(ui, &out.response);
            });
        });
    });
    if undo {
        if let Some(old) = s.before.take() {
            *made = old;
            s.edits.clear();
        }
    } else if go && s.change.trim().is_empty() {
        ui.ctx().memory_mut(|m| m.request_focus(change_id()));
    } else if go {
        s.note = None;
        s.act = Some(Act::Make(Want::Change));
    }
}

/// Plan symbol of the type, whole in a square.
fn plan(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, made: &Made) {
    let sem = th.sem();
    let side = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let title = cat.t("library_ai.plan");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Image, true, &title));
    ui.painter().rect_filled(rect, th.radius("lg"), sem.bg_sunken);
    let ends = || made.plan.iter().flat_map(|l| [l.0, l.1]);
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in ends() {
        lo = (lo.0.min(p.x), lo.1.min(p.y));
        hi = (hi.0.max(p.x), hi.1.max(p.y));
    }
    if made.plan.is_empty() {
        widgets::wrapped_label(ui, &cat.t("library_ai.no_plan"), th.font(Role::Small), sem.text_secondary, 3);
        return;
    }
    let room = f64::from(side - 2.0 * space::MD).max(1.0);
    let k = room / (hi.0 - lo.0).max(hi.1 - lo.1).max(1e-6);
    let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let at = |p: ddc_geom::V2| rect.center() + egui::vec2(((p.x - mid.0) * k) as f32, ((mid.1 - p.y) * k) as f32);
    let line = egui::Stroke::new(stroke::HAIRLINE, sem.text_primary);
    for l in &made.plan {
        ui.painter().line_segment([at(l.0), at(l.1)], line);
    }
    kit::elided_weak(ui, &title);
    if let Some(size) = library_card::size_fact(&made.entry.fam, made.ty.as_deref()) {
        widgets::wrapped_label(ui, &size, th.font(Role::Small), sem.text_secondary, 2);
    }
}

/// The types and the open values of the family; what a formula gives is not typed.
fn params(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State, made: &mut Made) {
    let sem = th.sem();
    let full = ui.available_width();
    if made.entry.fam.types.len() > 1 {
        let names: Vec<String> = made.entry.fam.types.iter().map(|t| t.name.clone()).collect();
        let shown: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut at = names.iter().position(|n| Some(n) == made.ty.as_ref()).unwrap_or(0);
        kit::elided_weak(ui, &cat.t("type_dialog.library.types"));
        if ddc_ui::widgets::field::in_row_named(&cat.t("type_dialog.library.types"), || widgets::field::dropdown(ui, th, "c.lib.ai.type", &mut at, &shown, Some(full))).changed() {
            match Made::of(made.text(), Some(&names[at])) {
                Ok(m) => *made = m,
                Err(e) => s.note = Some(Note::Error(e)),
            }
            s.edits.clear();
        }
        ui.add_space(space::SM);
    }
    let rows: Vec<(usize, Kind, String)> = made.entry.fam.params.iter().enumerate()
        .filter(|(_, p)| p.formula.is_none())
        .map(|(i, p)| (i, p.kind, made.entry.fam.label(&p.name).to_string()))
        .collect();
    if rows.is_empty() {
        widgets::wrapped_label(ui, &cat.t("library_ai.no_params"), th.font(Role::Small), sem.text_secondary, 3);
    }
    for (i, kind, label) in rows {
        if kind == Kind::Bool {
            let mut on = made.shown(i) != "0";
            if widgets::choice::checkbox(ui, th, &mut on, &label).changed() {
                if let Err(e) = made.set(i, if on { "1" } else { "0" }) {
                    s.note = Some(Note::Error(e));
                }
            }
            continue;
        }
        let (mut text, error) = s.edits.get(&i).cloned().unwrap_or_else(|| (made.shown(i), None));
        let id = egui::Id::new(("c.lib.ai.param", i));
        // the name stands over its field: a long one has the whole column
        widgets::wrapped_label(ui, &label, th.font(Role::Body), sem.text_primary, 2);
        let out = TextField::new(&mut text)
            .id(id)
            .labelled_by(id.with("lbl"), &label)
            .error(error.is_some())
            .width(full)
            .show(ui, th);
        if let Some(e) = &error {
            widgets::wrapped_label(ui, e, th.font(Role::Small), sem.danger, 2);
        }
        if out.cancelled {
            s.edits.remove(&i);
        } else if out.committed {
            match made.set(i, &text) {
                Ok(()) => drop(s.edits.remove(&i)),
                Err(e) => drop(s.edits.insert(i, (text, Some(e)))),
            }
        } else if out.changed {
            s.edits.insert(i, (text, None));
        }
    }
}

/// Save, place, edit, discard; true: discard. Two rows where one does not hold them.
fn footer(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State, made: &Made) -> bool {
    let (save, place) = (cat.t("library_ai.save"), cat.t("library_ai.place"));
    let (editor, discard) = (cat.t("library_ai.editor"), cat.t("library_ai.discard"));
    let gap = ui.spacing().item_spacing.x;
    let need: f32 = [&save, &place, &editor, &discard].iter().map(|t| Button::secondary(t).width(ui, th) + gap).sum();
    let free = s.job.is_none();
    let mut act = None;
    let mut first = |ui: &mut egui::Ui, s: &mut State| {
        let b = s.keep.is_none().then(|| kit::primary_button(ui, save.clone(), free).why_hover(cat.t("library_ai.wait")));
        if b.is_some_and(|b| b.on_hover_text(cat.t("library_ai.save_tip")).clicked()) {
            let category = Category::ALL.iter().position(|c| *c == made.entry.fam.category).unwrap_or(0);
            s.keep = Some(Keep { name: made.name().to_string(), category, error: None, own: false });
        }
        if kit::secondary_button(ui, place.clone()).on_hover_text(cat.t("library_ai.place_tip")).clicked() {
            act = Some(Act::Place);
        }
    };
    let mut drop = false;
    let mut edit = false;
    let mut second = |ui: &mut egui::Ui| {
        edit = kit::secondary_button(ui, editor.clone()).on_hover_text(cat.t("library_ai.editor_tip")).clicked();
        drop = kit::secondary_button(ui, discard.clone()).on_hover_text(cat.t("library_ai.discard_tip")).clicked();
    };
    if need <= ui.available_width() {
        ui.horizontal(|ui| {
            first(ui, s);
            second(ui);
        });
    } else {
        // laid from the bottom up: the lower row goes first
        ui.horizontal(|ui| second(ui));
        ui.horizontal(|ui| first(ui, s));
    }
    if edit {
        act = Some(Act::Editor);
    }
    if act.is_some() {
        s.act = act;
    }
    drop
}

/// Name and category before the family goes to the library; a taken name is never replaced
/// without the person saying so.
fn keep_card(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut State) {
    let Some(k) = &mut s.keep else { return };
    let sem = th.sem();
    let names: Vec<String> = Category::ALL.iter().map(|c| category_label(cat, c.name())).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let id = egui::Id::new("c.lib.ai.name");
    let hint = cat.t("library_ai.name");
    let (mut save, mut replace, mut close) = (false, false, false);
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        let half = (ui.available_width() - space::SM) / 2.0;
        ui.horizontal(|ui| {
            let out = TextField::new(&mut k.name).id(id).hint(&hint).labelled_by(id.with("lbl"), &hint).width(half).show(ui, th);
            save |= kit::enter_runs(ui, &out.response);
            if out.changed {
                (k.error, k.own) = (None, false);
            }
            let w = ui.available_width();
            ddc_ui::widgets::field::in_row_named(&cat.t("draw_quality.styles.category"), || widgets::field::dropdown(ui, th, "c.lib.ai.category", &mut k.category, &names, Some(w)));
        });
        match &k.error {
            Some(e) => widgets::wrapped_label(ui, e, th.font(Role::Small), sem.danger, 2),
            None => widgets::wrapped_label(ui, &cat.t("library_ai.save_where"), th.font(Role::Small), sem.text_secondary, 2),
        };
        ui.horizontal(|ui| {
            let b = kit::primary_button(ui, cat.t("library_ai.save_do"), !k.name.trim().is_empty());
            save |= b.why_hover(cat.t("library_ai.name_needed")).clicked();
            if k.own {
                replace = kit::confirm_danger_button(ui, cat.t("library_ai.replace"), true).clicked();
            }
            close = kit::secondary_button(ui, cat.t("ux_library.cancel")).clicked();
        });
    });
    if close {
        s.keep = None;
    } else if replace || (save && !k.name.trim().is_empty()) {
        s.act = Some(Act::Save { replace });
    }
}

/// Rename and Delete of a family of the person's own library, under its card.
pub(super) fn own_buttons(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry) {
    if e.source != Source::User || e.path.is_none() {
        return;
    }
    with(|s| {
        if s.mine.as_ref().is_none_or(|m| m.name != e.fam.name) {
            s.mine = None;
            ui.horizontal_wrapped(|ui| {
                let name = e.fam.name.clone();
                if kit::secondary_button(ui, cat.t("library_ai.rename")).clicked() {
                    s.mine = Some(Mine { name: name.clone(), to: Some(name.clone()), error: None });
                }
                if kit::danger_button(ui, cat.t("library_ai.delete"), true).clicked() {
                    s.mine = Some(Mine { name, to: None, error: None });
                }
            });
            return;
        }
        let Some(m) = &mut s.mine else { return };
        let (mut act, mut close) = (None, false);
        widgets::card(ui, th, |ui| {
            ui.set_width(ui.available_width());
            let mut go = false;
            match &mut m.to {
                Some(to) => {
                    let (id, hint) = (egui::Id::new("c.lib.ai.rename"), cat.t("library_ai.name"));
                    let w = ui.available_width();
                    let out = TextField::new(to).id(id).hint(&hint).labelled_by(id.with("lbl"), &hint).width(w).show(ui, th);
                    go = kit::enter_runs(ui, &out.response);
                }
                None => {
                    let ask = cat.tf("library_ai.delete_ask", &[("name", &m.name)]);
                    widgets::wrapped_label(ui, &ask, th.font(Role::Body), th.sem().text_primary, 4);
                }
            }
            if let Some(e) = &m.error {
                widgets::wrapped_label(ui, e, th.font(Role::Small), th.sem().danger, 3);
            }
            ui.horizontal_wrapped(|ui| {
                match &m.to {
                    Some(to) => {
                        go |= kit::secondary_button(ui, cat.t("library_ai.rename")).clicked();
                        if go {
                            act = Some(Act::Rename(Box::new(e.clone()), to.clone()));
                        }
                    }
                    None if kit::confirm_danger_button(ui, cat.t("library_ai.delete"), true).clicked() => {
                        act = Some(Act::Delete(Box::new(e.clone())));
                    }
                    None => {}
                }
                close = kit::secondary_button(ui, cat.t("ux_library.cancel")).clicked();
            });
        });
        if act.is_some() {
            s.act = act;
        } else if close {
            s.mine = None;
        }
    });
}

/// Every frame, before the library is drawn: what the workers said, and the connection.
pub(super) fn frame(ctx: &egui::Context, app: &mut EditorApp, open: bool) {
    let (job, ending) = with(|s| (s.job.take(), std::mem::take(&mut s.ending)));
    let mut left = vec![];
    for mut j in ending {
        match j.poll() {
            Some(end) => family_link::book(app, &j.project, &end.steps, "cancelled"),
            None => left.push(j),
        }
    }
    if let Some((mut j, want)) = job {
        let end = j.poll();
        for text in std::mem::take(&mut j.sent) {
            family_link::sent(&j.endpoint, &j.model, &text);
        }
        match end {
            None => with(|s| s.job = Some((j, want))),
            Some(end) => {
                family_link::book(app, &j.project, &end.steps, if end.made.is_ok() { "ok" } else { "failed" });
                finished(app, want, end.made, open);
            }
        }
    }
    let busy = with(|s| {
        s.ending.extend(left);
        s.job.is_some() || !s.ending.is_empty()
    });
    if busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    if !open {
        return;
    }
    if with(|s| s.away) && !family_link::settings_open() {
        with(|s| (s.away, s.focus) = (false, 4));
    }
    let on = family_link::connected(app);
    with(|s| s.connected = s.shown_as.unwrap_or(on));
}

fn finished(app: &mut EditorApp, want: Want, made: Result<Box<Made>, Why>, open: bool) {
    let cat = &app.sh.cat;
    match made {
        Ok(m) => {
            if !open {
                app.ed.status = Some(cat.tf("library_ai.ready", &[("name", m.name())]));
            }
            with(|s| {
                let old = s.made.replace(*m);
                s.before = old.filter(|_| want == Want::Change);
                match want {
                    Want::New => s.text.clear(),
                    Want::Change => s.change.clear(),
                }
                s.edits.clear();
                s.keep = None;
                s.showing = true;
            });
        }
        Err(why) => {
            if !open {
                app.ed.status = Some(failed_text(cat, &why).0);
            }
            with(|s| s.note = Some(Note::Failed { why, want }));
        }
    }
}

/// Does what was asked for in the window drawn just now.
pub(super) fn after(app: &mut EditorApp, lib: &mut Library) {
    let Some(act) = with(|s| s.act.take()) else { return };
    match act {
        Act::Make(want) => make(app, lib, want),
        Act::Cancel => {
            cancel();
            app.ed.status = Some(app.sh.cat.t("library_ai.cancelled"));
        }
        Act::Allow { host, always, want } => match family_link::allow(app, &host, always) {
            Ok(()) => make(app, lib, want),
            Err(e) => with(|s| s.note = Some(Note::Error(e))),
        },
        Act::Raise { stop, want } => {
            crate::ai::cost_guard::raise(&app.ed.model, &stop);
            make(app, lib, want);
        }
        Act::Settings => {
            with(|s| s.away = true);
            family_link::open_settings(app);
        }
        Act::Save { replace } => save(app, lib, replace),
        Act::Place => place(app, lib),
        Act::Editor => {
            let made = with(|s| {
                s.showing = false;
                s.made.clone()
            });
            if let Some(m) = made {
                family_link::open_in_editor(m.name(), m.text());
            }
        }
        Act::Rename(e, to) => rename(app, lib, &e, &to),
        Act::Delete(e) => {
            let done = own_file(&e).and_then(|(dir, path)| complib::change_in_user_dir(&dir, path, &e.fam.name, None));
            settle(app, lib, done, "library_ai.deleted", &e.fam.name, None);
        }
    }
}

/// The wish of the tool holds while the category it opened the library on is shown.
fn seed_now(s: &State, lib: &Library) -> Seed {
    let shown = category_of(lib.category.as_deref());
    if shown == s.seed.category {
        return s.seed.clone();
    }
    Seed { category: shown, hosting: None, like: s.seed.like.clone() }
}

fn make(app: &mut EditorApp, lib: &Library, want: Want) {
    if with(|s| s.job.is_some()) {
        return;
    }
    let link = match family_link::way(app) {
        Way::Ready(l) => l,
        Way::Chat => {
            let text = with(|s| match want {
                Want::New => make_family::brief(&s.text, &seed_now(s, lib)),
                Want::Change => match &s.made {
                    Some(m) => format!("{}\n\n{}", s.change.trim(), m.text()),
                    None => s.change.clone(),
                },
            });
            crate::ai::ui::ask(app, &text);
            return;
        }
        Way::NoConnection => {
            with(|s| s.away = true);
            family_link::open_settings(app);
            return;
        }
        Way::LocalOnly => return with(|s| s.note = Some(Note::LocalOnly)),
        Way::BadAddress(e) => return with(|s| s.note = Some(Note::BadAddress(e))),
        Way::Consent(host) => return with(|s| s.note = Some(Note::Consent { host, want })),
        Way::Money(stop) => return with(|s| s.note = Some(Note::Money { stop, want })),
    };
    let m = &app.ed.model;
    let order = with(|s| match want {
        Want::New if s.text.trim().is_empty() => None,
        Want::New => Some(Order::new(m, &s.text, &seed_now(s, lib))),
        Want::Change => s.made.as_ref().map(|b| Order::change(m, &s.change, &b.entry)),
    });
    let Some(order) = order else { return };
    let job = Job::start(link, order, connect::project_of(m));
    family_link::started();
    with(|s| match job {
        Ok(j) => {
            s.note = None;
            s.job = Some((j, want));
        }
        Err(e) => s.note = Some(Note::Error(e.in_words())),
    });
}

/// Another family stands under this name where it cannot be replaced from here.
fn taken(app: &EditorApp, name: &str, text: &str) -> Option<String> {
    let low = name.to_lowercase();
    let built = ddc_model::library().unwrap_or_default().iter().any(|f| f.name.to_lowercase() == low);
    let key = if built {
        "library_ai.taken_builtin"
    } else if make_family::other_in_project(&app.ed.model, name, text) {
        "library_ai.taken_project"
    } else {
        return None;
    };
    Some(app.sh.cat.tf(key, &[("name", name)]))
}

fn save(app: &mut EditorApp, lib: &mut Library, replace: bool) {
    let asked = with(|s| Some((s.made.as_ref()?.text().to_string(), s.keep.as_ref()?.name.clone(), s.keep.as_ref()?.category)));
    let Some((text, name, category)) = asked else { return };
    let cat = &app.sh.cat;
    let refuse = |error: String, own: bool| {
        with(|s| {
            if let Some(k) = &mut s.keep {
                (k.error, k.own) = (Some(error), own);
            }
        })
    };
    let Some(name) = make_family::clean_name(&name) else {
        return refuse(cat.t("library_ai.name_needed"), false);
    };
    let text = match make_family::named(&text, &name, Category::ALL.get(category).copied()) {
        Ok(t) => t,
        Err(e) => return refuse(e, false),
    };
    if let Some(why) = taken(app, &name, &text) {
        return refuse(why, false);
    }
    let Some(dir) = complib::user_dir() else {
        return refuse(cat.t("ux_library.from_file_off"), false);
    };
    let low = name.to_lowercase();
    let old = complib::user_families(&dir).0.into_iter().find(|f| f.0.name.to_lowercase() == low);
    let done = match old {
        Some(_) if !replace => return refuse(cat.tf("library_ai.taken_own", &[("name", &name)]), true),
        Some((f, _, path)) => complib::change_in_user_dir(&dir, &path, &f.name, Some(&text)),
        None => complib::keep_in_user_dir(&dir, &text).map(|_| ()),
    };
    match done {
        Ok(()) => {
            with(discard);
            shown_in_library(lib, &name);
            app.ed.status = Some(app.sh.cat.tf("library_ai.saved", &[("name", &name)]));
        }
        Err(e) => refuse(e, false),
    }
}

/// The list goes to the person's own families with `name` picked.
fn shown_in_library(lib: &mut Library, name: &str) {
    lib.open_source(Source::User);
    lib.category = None;
    lib.query.clear();
    lib.pick = Some(name.to_string());
    lib.ty = None;
    super::browser::forget_library();
}

fn place(app: &mut EditorApp, lib: &mut Library) {
    let Some(made) = with(|s| s.made.clone()) else { return };
    if let Some(why) = taken(app, made.name(), made.text()) {
        return with(|s| s.note = Some(Note::Error(why)));
    }
    match pick_of(&made.entry, made.ty.as_deref()) {
        Some(p) => lib.place = Some(p),
        None => with(|s| s.note = Some(Note::Error(app.sh.cat.t("library_ai.no_type")))),
    }
}

fn own_file(e: &Entry) -> Result<(std::path::PathBuf, &std::path::Path), String> {
    let dir = complib::user_dir().ok_or("no library folder")?;
    Ok((dir, e.path.as_deref().ok_or("no file")?))
}

fn rename(app: &mut EditorApp, lib: &mut Library, e: &Entry, to: &str) {
    let done = make_family::clean_name(to).ok_or_else(|| app.sh.cat.t("library_ai.name_needed")).and_then(|to| {
        let (dir, path) = own_file(e)?;
        // in the browser another tab may have changed the text since it was listed
        crate::web_library::refresh(&dir);
        let now = complib::user_families(&dir).0.into_iter().find(|f| f.0.name == e.fam.name);
        let text = make_family::named(now.as_ref().map_or(&*e.def, |f| &f.1), &to, None)?;
        if let Some(why) = taken(app, &to, &text) {
            return Err(why);
        }
        if to.to_lowercase() != e.fam.name.to_lowercase() && complib::in_user_dir(&dir, &to) {
            return Err(app.sh.cat.tf("library_ai.taken_own", &[("name", &to)]));
        }
        complib::change_in_user_dir(&dir, path, &e.fam.name, Some(&text)).map(|_| to)
    });
    let name = done.as_ref().ok().cloned();
    settle(app, lib, done.map(|_| ()), "library_ai.renamed", name.as_deref().unwrap_or(to), name.as_deref());
}

/// The end of a rename or a deletion: the list again, or why it did not work.
fn settle(app: &mut EditorApp, lib: &mut Library, done: Result<(), String>, key: &str, name: &str, pick: Option<&str>) {
    match done {
        Ok(()) => {
            with(|s| s.mine = None);
            lib.pick = pick.map(str::to_string);
            lib.ty = None;
            super::browser::forget_library();
            app.ed.status = Some(app.sh.cat.tf(key, &[("name", name)]));
        }
        Err(e) => with(|s| {
            if let Some(m) = &mut s.mine {
                m.error = Some(e);
            }
        }),
    }
}

/// "Create a similar one with AI" of the selected element: the library on its category, its
/// family and sizes taken along.
pub(crate) fn similar_to_selection(app: &mut EditorApp) {
    match crate::shell::fam_pick_view::selected_like(&mut app.ed, app.sh.cat.lang) {
        Some((scope, like)) => open_create(scope, like, ""),
        None => app.ed.status = Some(app.sh.cat.t("library_ai.no_family")),
    }
}

/// Words of the picture script step `library-demo` that belong here.
pub(super) const DEMO: [&str; 4] = ["ai-door", "ai-empty", "ai-made", "ai-none"];

/// Puts the window in the state a picture shows; nothing is sent anywhere.
pub(super) fn demo(cat: &Catalog, lib: &mut Library, word: &str) {
    if !DEMO.contains(&word) {
        return;
    }
    lib.open_source(Source::Builtin);
    lib.category = Some(Category::Door.name().to_string());
    with(|s| {
        s.shown_as = Some(word != "ai-none");
        s.seed = seed_of(Scope::Door, None);
        discard(s);
        s.text.clear();
    });
    match word {
        "ai-empty" => {
            lib.category = None;
            lib.query = cat.t("library_ai.ex.any1");
        }
        "ai-made" => {
            let doors = ddc_model::library_sources();
            let text = doors.into_iter().find(|t| {
                ddc_geom::component::Family::parse(t).is_ok_and(|f| f.category == Category::Door && f.types.len() > 1)
            });
            let name = make_family::clean_name(&cat.t("library_ai.ex.door1")).unwrap_or_default();
            let made = text.and_then(|t| Made::of(&make_family::named(t, &name, None).ok()?, None).ok());
            with(|s| {
                s.showing = made.is_some();
                s.made = made;
            });
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "library_ai_tests.rs"]
mod tests;
