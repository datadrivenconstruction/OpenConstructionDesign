// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tag types window: what the tags of a category say, line by line, and which tags have the type.
//! A type is edited as a draft and written by Save as one undo step; every tag of it follows.

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn};
use crate::off_why::Why as _;
use crate::status::Severity;
use crate::ui_kit::{self as kit, Unsaved as Choice};
use ddc_model::{ParamType, Tag, TagCat, TagPart, TagSrc, TagType, TagUnit};
use ddc_ui::theme::{control, space, Role};
use ddc_ui::widgets::{self, Button, TextField};
use ddc_ui::Theme;
use std::cell::RefCell;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

const PICK_W: f32 = control::DROPDOWN_W;
const AFFIX_W: f32 = control::FIELD_MIN_W * 1.2;
const UNIT_W: f32 = control::DROPDOWN_W * 0.7;
/// Decimals offered.
const MOST_DECIMALS: u8 = 4;
/// Height a window may take, the part of it round the lines, and the least the lines get.
const LINES_ROOM: f32 = 640.0;
const LINES_ROUND: f32 = 260.0;
const LINES_MIN: f32 = 120.0;

thread_local! {
    static ST: RefCell<Option<Dlg>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug)]
pub(crate) struct Dlg {
    /// The model it was opened for: ids of another one mean nothing.
    model: u64,
    pub cat: TagCat,
    /// The tags it was opened on.
    pub ids: Vec<i64>,
    /// The edited type; None: the built-in text.
    pub draft: Option<TagType>,
    /// The draft as the model has it.
    saved: Option<TagType>,
    /// The draft before the first edit; differs from `saved` for a new type.
    start: Option<TagType>,
    /// What waits for the answer about an edited draft.
    ask: Option<Next>,
    /// Delete was pressed and waits for the answer.
    ask_delete: bool,
}

/// A step that leaves the draft.
#[derive(Clone, Debug)]
pub(crate) enum Next {
    Close,
    Cat(TagCat),
    /// Another type; None: the built-in text.
    Type(Option<i64>),
    /// A new type; true: a copy of the shown one.
    New(bool),
    /// The window opened again on other tags.
    Open(Box<Dlg>),
}

/// Opens the window for the selected tags (their first gives category and type), or for doors.
pub fn open(ed: &Editor, tags: &[Tag]) {
    let new = Dlg::new(ed, tags);
    ST.with(|s| {
        let mut s = s.borrow_mut();
        match s.as_mut() {
            Some(d) if d.model == new.model && d.dirty() => d.ask = Some(Next::Open(Box::new(new))),
            _ => *s = Some(new),
        }
    });
}

pub fn close() {
    ST.with(|s| *s.borrow_mut() = None);
}

/// For the layout probe: the shown type becomes an edited new one.
#[cfg(test)]
pub(crate) fn probe_edit(ed: &Editor) {
    ST.with(|s| {
        if let Some(d) = s.borrow_mut().as_mut() {
            d.start(&ed.model.tag_types().unwrap_or_default(), false);
            if let Some(t) = &mut d.draft {
                t.name.push_str(" mine");
            }
        }
    });
}

/// The name of the edited type that nobody saved, for the unsaved-changes question.
pub(crate) fn draft_name() -> Option<String> {
    ST.with(|s| s.borrow().as_ref().filter(|d| d.dirty()).and_then(|d| d.draft.as_ref().map(|t| t.name.clone())))
}

pub(crate) fn discard_drafts() {
    if draft_name().is_some() {
        close();
    }
}

/// False when the draft cannot be saved; the window stays and says why.
pub(crate) fn save_drafts(ed: &mut Editor) -> bool {
    if draft_name().is_none() {
        return true;
    }
    let Some(mut d) = ST.with(|s| s.borrow_mut().take()) else { return true };
    let types = ed.model.tag_types().unwrap_or_default();
    let done = d.model == ed.model.serial() && d.blocked(&types).is_none() && d.save(ed).is_ok();
    if done {
        d.ask = None;
    }
    ST.with(|s| *s.borrow_mut() = Some(d));
    done
}

fn t(key: &str) -> String {
    crate::tr(key, &[])
}

fn write<R: 'static>(ed: &mut Editor, f: impl Fn(&mut ddc_model::Model) -> Result<R, ddc_model::Error> + Send + Sync + 'static, seen: impl Fn(R) + Send + Sync + 'static) -> Result<(), String> {
    let op = OpFn(Arc::new(move |m| {
        seen(f(m)?);
        Ok(())
    }));
    ed.run_op(op).map_err(|e| crate::tr("tagt.failed", &[("e", &e.in_words())]))
}

impl Dlg {
    pub fn new(ed: &Editor, tags: &[Tag]) -> Self {
        let cat = tags.first().map_or(TagCat::Door, |t| t.cat);
        let mut d = Dlg { model: ed.model.serial(), cat, ids: tags.iter().map(|t| t.id).collect(), draft: None, saved: None, start: None, ask: None, ask_delete: false };
        let types = ed.model.tag_types().unwrap_or_default();
        let kind = tags.first().and_then(|t| t.text.kind);
        d.choose(types.into_iter().find(|t| Some(t.id) == kind));
        d
    }

    fn choose(&mut self, ty: Option<TagType>) {
        self.ask_delete = false;
        self.saved = ty.clone();
        self.start = ty.clone();
        self.draft = ty;
    }

    /// The draft has edits nobody saved.
    pub fn dirty(&self) -> bool {
        self.draft != self.start
    }

    /// Takes the step, or asks first when it would lose edits. False: the window closes.
    pub fn leave(&mut self, next: Next, types: &[TagType]) -> bool {
        if self.dirty() {
            self.ask = Some(next);
            return true;
        }
        match next {
            Next::Close => return false,
            Next::Cat(c) => {
                self.cat = c;
                self.ids.clear();
                self.choose(None);
            }
            Next::Type(id) => self.choose(types.iter().find(|t| Some(t.id) == id).cloned()),
            Next::New(copy) => self.start(types, copy),
            Next::Open(d) => *self = *d,
        }
        true
    }

    /// The answer to the question; a refused save keeps the draft. Ok(false): the window closes.
    fn answer(&mut self, ed: &mut Editor, c: Choice) -> Result<bool, String> {
        let Some(next) = self.ask.take() else { return Ok(true) };
        match c {
            Choice::Keep => return Ok(true),
            Choice::Save => self.save(ed)?,
            Choice::Discard => self.choose(self.saved.clone()),
        }
        Ok(self.leave(next, &ed.model.tag_types().unwrap_or_default()))
    }

    /// A type changed elsewhere (undo, another window) shows as it is now.
    fn sync(&mut self, types: &[TagType]) {
        let Some(id) = self.saved.as_ref().map(|t| t.id) else { return };
        let now = types.iter().find(|t| t.id == id);
        if now == self.saved.as_ref() {
            return;
        }
        if !self.dirty() {
            return self.choose(now.cloned());
        }
        // the edits stay; those of a type that is gone become a new one
        if let (None, Some(d)) = (now, &mut self.draft) {
            d.id = 0;
        }
        self.saved = now.cloned();
        self.start = self.saved.clone();
    }

    /// A draft of a new type: the text of the built-in tag, or a copy of the shown type.
    pub fn start(&mut self, types: &[TagType], copy: bool) {
        let name = (1..).map(|n: usize| crate::tr("tagt.new_name", &[("n", &n.to_string())])).find(|n| !types.iter().any(|t| t.name == *n));
        let name = name.unwrap_or_default();
        let new = match self.draft.take().filter(|_| copy) {
            Some(t) => TagType { id: 0, name, default: false, ..t },
            None => TagType::starter(self.cat, &name),
        };
        self.ask_delete = false;
        self.saved = None;
        self.start = Some(new.clone());
        self.draft = Some(new);
    }

    /// Why the draft cannot be saved: a text key.
    pub fn blocked(&self, types: &[TagType]) -> Option<&'static str> {
        let d = self.draft.as_ref()?;
        if d.name.trim().is_empty() {
            Some("fe.name.empty")
        } else if types.iter().any(|t| t.id != d.id && t.name == d.name.trim()) {
            Some("view_gfx.name_taken")
        } else if d.rows.iter().all(Vec::is_empty) {
            Some("tagt.empty")
        } else {
            None
        }
    }

    /// One undo step. A new type goes to the selected tags at once.
    pub fn save(&mut self, ed: &mut Editor) -> Result<(), String> {
        let Some(mut d) = self.draft.clone() else { return Ok(()) };
        d.name = d.name.trim().to_string();
        d.rows.retain(|r| !r.is_empty());
        if d.id == 0 {
            let (id, ids, new) = (Arc::new(AtomicI64::new(0)), self.ids.clone(), d.clone());
            let seen = id.clone();
            write(ed, move |m| m.add_tag_type(&new, &ids), move |i| seen.store(i, Ordering::Relaxed))?;
            d.id = id.load(Ordering::Relaxed);
        } else {
            let new = d.clone();
            write(ed, move |m| m.edit_tag_type(&new), |_| ())?;
        }
        self.choose(Some(d));
        Ok(())
    }

    pub fn delete(&mut self, ed: &mut Editor) -> Result<(), String> {
        let Some(id) = self.saved.as_ref().map(|t| t.id) else { return Ok(()) };
        write(ed, move |m| m.delete_tag_type(id), |_| ())?;
        self.choose(None);
        Ok(())
    }

    /// Gives `ids` the shown type; the count of tags that changed.
    pub fn give(&self, ed: &mut Editor, ids: Vec<i64>) -> Result<i64, String> {
        let (n, to) = (Arc::new(AtomicI64::new(0)), self.saved.as_ref().map(|t| t.id));
        let seen = n.clone();
        write(ed, move |m| m.set_tag_type(&ids, to), move |k| seen.store(k as i64, Ordering::Relaxed))?;
        Ok(n.load(Ordering::Relaxed))
    }
}

/// A parameter the category can show, with the kind of its values.
struct Source {
    src: TagSrc,
    label: String,
    measure: Measure,
}

#[derive(Clone, Copy, PartialEq)]
enum Measure {
    Text,
    Number,
    Length,
    /// Area or volume: metres and feet only.
    Size,
}

fn built_in(s: &TagSrc) -> (&'static str, Measure) {
    match s {
        TagSrc::Mark => ("find_replace.field.mark", Measure::Text),
        TagSrc::Name => ("props.name", Measure::Text),
        TagSrc::Type => ("props.type", Measure::Text),
        TagSrc::Level => ("ai.proposal.el.level", Measure::Text),
        TagSrc::Area => ("props.area", Measure::Size),
        TagSrc::Finish => ("room_fin.floor", Measure::Text),
        TagSrc::Width => ("props.width", Measure::Length),
        TagSrc::Height => ("props.height", Measure::Length),
        TagSrc::Sill => ("sched.col.sill", Measure::Length),
        TagSrc::Length => ("props.length", Measure::Length),
        TagSrc::Thickness => ("props.thickness", Measure::Length),
        TagSrc::Param(..) | TagSrc::Prop(_) => ("pe.parameter_2", Measure::Text),
    }
}

fn sources(ed: &Editor, cat: TagCat) -> Vec<Source> {
    let mut out: Vec<Source> = TagSrc::of(cat)
        .iter()
        .map(|s| {
            let (key, measure) = built_in(s);
            Source { src: s.clone(), label: t(key), measure }
        })
        .collect();
    for p in ed.model.params().unwrap_or_default() {
        if p.spec.categories.iter().any(|c| c == cat.key()) {
            let measure = match p.spec.ptype {
                ParamType::Length => Measure::Length,
                ParamType::Area | ParamType::Volume => Measure::Size,
                ParamType::Number => Measure::Number,
                _ => Measure::Text,
            };
            out.push(Source { label: p.spec.name.clone(), src: TagSrc::Param(p.id, p.spec.name), measure });
        }
    }
    out
}

/// The place of `s` in `list`; a parameter renamed since is still its id.
fn source_at(list: &[Source], s: &TagSrc) -> Option<usize> {
    list.iter().position(|x| x.src == *s).or_else(|| {
        let TagSrc::Param(id, name) = s else { return None };
        let by = |f: &dyn Fn(i64, &str) -> bool| list.iter().position(|x| matches!(&x.src, TagSrc::Param(i, n) if f(*i, n)));
        by(&|_, n| n == name).or_else(|| by(&|i, _| i == *id))
    })
}

fn caption(ui: &mut egui::Ui, th: &Theme, text: &str) -> egui::Id {
    ui.label(egui::RichText::new(text).font(th.font(Role::TableHeader)).color(th.sem().text_secondary)).id
}

/// A drop-down list; `name` says what it sets, for a screen reader.
fn pick(ui: &mut egui::Ui, th: &Theme, name: &str, salt: impl std::hash::Hash, at: &mut usize, items: &[String], w: f32) -> bool {
    let caps: Vec<&str> = items.iter().map(String::as_str).collect();
    // a wrapped line does not break before a list by itself
    if ui.layout().main_wrap() && ui.available_size_before_wrap().x < widgets::field::dropdown_want(ui, th, &caps, w) {
        ui.end_row();
    }
    ddc_ui::widgets::field::in_row_named(name, || widgets::dropdown(ui, th, salt, at, &caps, Some(w))).changed()
}

fn unit_label(u: TagUnit) -> String {
    t(match u {
        TagUnit::Project => "units_win.title",
        TagUnit::Mm => "dlg.dw.unit.mm",
        TagUnit::Cm => "dlg.dw.unit.cm",
        TagUnit::M => "dlg.dw.unit.m",
        TagUnit::Ft => "drawing_kit.unit.ft",
    })
}

enum Act {
    Save,
    AskDelete(bool),
    Delete,
    Give(Vec<i64>),
    Leave(Next),
}

/// The window, over any view; nothing when it is closed.
pub fn show(ctx: &egui::Context, ed: &mut Editor) {
    let Some(mut dlg) = ST.with(|s| s.borrow_mut().take()) else { return };
    if dlg.model != ed.model.serial() {
        return;
    }
    let types = ed.model.tag_types().unwrap_or_default();
    dlg.sync(&types);
    let (mut opened, mut act, asked) = (true, None, dlg.ask.is_some());
    kit::Dialog::new("tag_types", t("tagt.title"), kit::DialogSize::Wide)
        .open(&mut opened)
        .scroll_body()
        .show(ctx, |ui| act = body(ui, ed, &mut dlg, &types));
    if asked {
        // the window under the question takes no input, Esc included
        (opened, act) = (true, None);
        let name = dlg.draft.as_ref().map(|d| d.name.trim()).filter(|n| !n.is_empty());
        let title = name.map_or_else(|| t("tagt.title"), str::to_string);
        let why = dlg.blocked(&types).map(t);
        if let Some(c) = kit::ask_unsaved(ctx, "tag_types.ask", title, why.as_deref()) {
            match dlg.answer(ed, c) {
                Ok(stay) => opened = stay,
                Err(m) => ed.say(Severity::Refusal, m),
            }
        }
    } else if !opened {
        opened = dlg.leave(Next::Close, &types);
        act = None;
    }
    let done = match act {
        Some(Act::Leave(next)) => {
            opened = dlg.leave(next, &types);
            Ok(())
        }
        Some(Act::Save) => dlg.save(ed),
        Some(Act::AskDelete(on)) => {
            dlg.ask_delete = on;
            Ok(())
        }
        Some(Act::Delete) => dlg.delete(ed),
        Some(Act::Give(ids)) => dlg.give(ed, ids).map(|n| ed.say(Severity::Info, crate::tr("tagt.given", &[("n", &n.to_string())]))),
        None => Ok(()),
    };
    if let Err(m) = done {
        ed.say(Severity::Refusal, m);
    }
    if opened {
        ST.with(|s| *s.borrow_mut() = Some(dlg));
    }
}

fn body(ui: &mut egui::Ui, ed: &Editor, dlg: &mut Dlg, types: &[TagType]) -> Option<Act> {
    let th = ddc_ui::theme::of(ui.ctx());
    let th = &*th;
    let mut act = None;
    ui.horizontal_wrapped(|ui| {
        caption(ui, th, &t("draw_quality.styles.category"));
        let cats: Vec<String> = TagCat::ALL.iter().map(|c| t(super::tags::cat_key(*c))).collect();
        let mut at = TagCat::ALL.iter().position(|c| *c == dlg.cat).unwrap_or(0);
        if pick(ui, th, &t("draw_quality.styles.category"), "tagt.cat", &mut at, &cats, PICK_W) && TagCat::ALL[at] != dlg.cat {
            act = Some(Act::Leave(Next::Cat(TagCat::ALL[at])));
        }
        caption(ui, th, &t("tagt.type"));
        let mine: Vec<&TagType> = types.iter().filter(|t| t.cat == dlg.cat).collect();
        let mut names = vec![t("tagt.builtin")];
        names.extend(mine.iter().map(|t| t.name.clone()));
        let mut at = match &dlg.draft {
            None => 0,
            Some(d) if d.id != 0 => mine.iter().position(|t| t.id == d.id).map_or(0, |i| i + 1),
            Some(d) => {
                names.push(d.name.clone());
                names.len() - 1
            }
        };
        if pick(ui, th, &t("tagt.type"), "tagt.type", &mut at, &names, PICK_W) && at <= mine.len() {
            act = Some(Act::Leave(Next::Type(at.checked_sub(1).map(|i| mine[i].id))));
        }
        if Button::secondary(&t("wall_type.swap.to")).show(ui, th).clicked() {
            act = Some(Act::Leave(Next::New(false)));
        }
        if dlg.draft.is_some() && Button::quiet(&t("drafting_view.duplicate")).show(ui, th).clicked() {
            act = Some(Act::Leave(Next::New(true)));
        }
    });
    ui.add_space(space::SM);
    if let Some(d) = &mut dlg.draft {
        // the lines scroll, the buttons below them stay in reach
        let room = (ui.ctx().screen_rect().height() * 0.9).min(LINES_ROOM) - LINES_ROUND;
        egui::ScrollArea::vertical()
            .id_salt("tagt.lines")
            .max_height(room.max(LINES_MIN))
            .auto_shrink([false, true])
            .show(ui, |ui| edit(ui, th, ed, d));
    } else {
        kit::quiet_note(ui, t("tagt.builtin_hint"));
    }
    ui.add_space(space::SM);
    // only a type the tags would really show can be given
    let ready = dlg.draft == dlg.saved;
    let sel_why = if ready { dlg.ids.is_empty().then(|| t("tagt.no_tags")) } else { Some(t("tagt.save_first")) };
    ui.horizontal_wrapped(|ui| {
        let label = crate::tr("tagt.give_sel", &[("n", &dlg.ids.len().to_string())]);
        let r = ui.add_enabled_ui(sel_why.is_none(), |ui| Button::secondary(&label).show(ui, th)).inner;
        let r = match &sel_why {
            Some(w) => r.why_hover(w.clone()),
            None => r,
        };
        if r.clicked() {
            act = Some(Act::Give(dlg.ids.clone()));
        }
        let r = ui.add_enabled_ui(ready, |ui| Button::secondary(&t("tagt.give_all")).show(ui, th)).inner;
        let r = if ready { r } else { r.why_hover(t("tagt.save_first")) };
        if r.clicked() {
            act = Some(Act::Give(ed.model.tags_of(dlg.cat).unwrap_or_default()));
        }
    });
    if dlg.draft.is_some() {
        let why = dlg.blocked(types).map(t);
        let (stored, asking) = (dlg.saved.as_ref(), dlg.ask_delete);
        if let (true, Some(s)) = (asking, stored) {
            let n = ed.model.tag_type_usage(s.id).unwrap_or(0).to_string();
            kit::warn_note(ui, crate::tr("tagt.delete_ask", &[("name", &s.name), ("n", &n)]));
        }
        let (del, save) = kit::dialog_footer_split(
            ui,
            |ui| {
                stored?;
                if !asking {
                    return kit::danger_button(ui, t("annot_text.legend.delete"), true).clicked().then_some(Act::AskDelete(true));
                }
                let yes = kit::confirm_danger_button(ui, t("annot_text.legend.delete"), true).clicked();
                let no = Button::quiet(&t("sheet_tools.keep")).show(ui, th).clicked();
                if yes { Some(Act::Delete) } else { no.then_some(Act::AskDelete(false)) }
            },
            |ui| kit::primary_action(ui, t("dlg.save"), why.as_deref()),
        );
        if del.is_some() {
            act = del;
        } else if save {
            act = Some(Act::Save);
        }
    }
    act
}

fn edit(ui: &mut egui::Ui, th: &Theme, ed: &Editor, d: &mut TagType) {
    ui.horizontal_wrapped(|ui| {
        let label = t("props.name");
        let id = caption(ui, th, &label);
        TextField::new(&mut d.name).id_salt("tagt.name").width(PICK_W).labelled_by(id, &label).show(ui, th);
        caption(ui, th, &t("text_style.lbl.text_style"));
        let styles = ed.model.text_styles().unwrap_or_default();
        let mut names = vec![t("tagt.usual")];
        names.extend(styles.iter().map(|s| crate::annot_text::text_style_name(&s.name)));
        let mut at = d.text_style.and_then(|id| styles.iter().position(|s| s.id == id)).map_or(0, |i| i + 1);
        if pick(ui, th, &t("text_style.lbl.text_style"), "tagt.style", &mut at, &names, PICK_W) {
            d.text_style = at.checked_sub(1).and_then(|i| styles.get(i)).map(|s| s.id);
        }
    });
    widgets::checkbox(ui, th, &mut d.default, &t("tagt.default"));
    if d.id != 0 {
        let n = ed.model.tag_type_usage(d.id).unwrap_or(0);
        kit::quiet_note(ui, crate::tr("tagt.used", &[("n", &n.to_string())]));
    }
    let list = sources(ed, d.cat);
    let mut gone = None;
    for (i, row) in d.rows.iter_mut().enumerate() {
        ui.add_space(space::XS);
        caption(ui, th, &crate::tr("tagt.line", &[("n", &(i + 1).to_string())]));
        for (j, p) in row.iter_mut().enumerate() {
            if part(ui, th, &list, (i, j), p) {
                gone = Some((i, j));
            }
        }
        if Button::quiet(&t("tagt.add_part")).small().show(ui, th).clicked() {
            row.push(TagPart::new(TagSrc::of(d.cat)[0].clone()));
        }
    }
    if let Some((i, j)) = gone {
        d.rows[i].remove(j);
        if d.rows[i].is_empty() {
            d.rows.remove(i);
        }
    }
    if Button::quiet(&t("annot_text.legend.add_row")).show(ui, th).clicked() {
        d.rows.push(vec![TagPart::new(TagSrc::of(d.cat)[0].clone())]);
    }
}

/// One parameter of a line. True: remove it.
fn part(ui: &mut egui::Ui, th: &Theme, list: &[Source], at: (usize, usize), p: &mut TagPart) -> bool {
    // the fields wrap in a column of their own, so the cross stands at the end of the first line
    ui.horizontal_top(|ui| {
        let (row, side) = (ui.available_rect_before_wrap(), th.d().control_sm);
        let w = row.width() - side - ui.spacing().item_spacing.x;
        let x = if ui.layout().prefer_right_to_left() { row.left() } else { row.right() - side };
        let end = egui::Rect::from_min_size(egui::pos2(x, row.top()), egui::Vec2::splat(side));
        let fields = egui::vec2(w, ui.spacing().interact_size.y);
        ui.allocate_ui(fields, |ui| {
            kit::column(ui, |ui| {
                ui.set_width(w);
                ui.horizontal_wrapped(|ui| part_fields(ui, th, list, at, p));
            });
        });
        // at a fixed place: a wrapped line may end a little past its width
        ui.put(end, |ui: &mut egui::Ui| widgets::close_button(ui, &t("annot_text.legend.remove"))).clicked()
    })
    .inner
}

fn part_fields(ui: &mut egui::Ui, th: &Theme, list: &[Source], at: (usize, usize), p: &mut TagPart) {
    let now = source_at(list, &p.src);
    let mut names: Vec<String> = list.iter().map(|s| s.label.clone()).collect();
    // a source this category does not list stays until another is chosen
    if now.is_none() {
        names.push(match &p.src {
            TagSrc::Param(_, n) | TagSrc::Prop(n) => n.clone(),
            s => t(built_in(s).0),
        });
    }
    let mut k = now.unwrap_or(names.len() - 1);
    if pick(ui, th, &t("complib.source"), ("tagt.src", at), &mut k, &names, PICK_W) {
        if let Some(s) = list.get(k) {
            p.src = s.src.clone();
        }
    }
    for (key, buf) in [("tagt.prefix", &mut p.prefix), ("tagt.suffix", &mut p.suffix)] {
        let label = t(key);
        TextField::new(buf)
            .id_salt((key, at))
            .hint(&label)
            .width(AFFIX_W)
            .labelled_by(egui::Id::new((key, at, "label")), &label)
            .show(ui, th);
    }
    let measure = list.get(k).map_or(Measure::Text, |s| s.measure);
    if matches!(measure, Measure::Length | Measure::Size) {
        let units: Vec<TagUnit> =
            TagUnit::ALL.into_iter().filter(|u| measure == Measure::Length || !matches!(u, TagUnit::Mm | TagUnit::Cm)).collect();
        let labels: Vec<String> = units.iter().map(|u| unit_label(*u)).collect();
        let mut u = units.iter().position(|u| *u == p.unit).unwrap_or(0);
        if pick(ui, th, &t("dim_style.units"), ("tagt.unit", at), &mut u, &labels, UNIT_W) {
            p.unit = units[u];
        }
        widgets::checkbox(ui, th, &mut p.symbol, &t("tagt.symbol"));
    }
    if measure != Measure::Text {
        caption(ui, th, &t("tagt.decimals"));
        let mut names = vec![t("dset.dlg.auto")];
        names.extend((0..=MOST_DECIMALS).map(|n| n.to_string()));
        let mut n = p.decimals.map_or(0, |n| usize::from(n.min(MOST_DECIMALS)) + 1);
        if pick(ui, th, &t("tagt.decimals"), ("tagt.dec", at), &mut n, &names, UNIT_W) {
            p.decimals = n.checked_sub(1).map(|n| n as u8);
        }
    }
}

/// The window with a stored type of several lines, at the question before a delete.
#[cfg(any(test, feature = "gui"))]
pub(crate) fn open_asking(ed: &mut Editor) -> Result<(), String> {
    let mut d = Dlg::new(ed, &[]);
    d.start(&[], false);
    if let Some(t) = &mut d.draft {
        t.rows.extend(TagSrc::of(d.cat).iter().map(|s| vec![TagPart::new(s.clone())]));
    }
    d.save(ed)?;
    d.ask_delete = true;
    ST.with(|s| *s.borrow_mut() = Some(d));
    Ok(())
}

#[cfg(test)]
#[path = "tag_types_ui_tests.rs"]
mod tests;
