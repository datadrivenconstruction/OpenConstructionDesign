// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Window "Project schedules": define a multi-category schedule, see its rows, stage cell edits
//! as a draft, read the preview, then Apply (one undo step) or Discard. Export and import go
//! through XLSX; an imported book becomes a draft too.

use super::multi::{self, ColSpec, Draft, Multi, MultiDef};
use super::ui::preset::Laid;
use super::{fmt, header, linked, Cat, Val};
use crate::editor::Editor;
use crate::ui_kit as kit;
use crate::units::Units;
use ddc_ui::theme::space;
use ddc_ui::widgets::{self, Button, Cell, Column, RowState, Table, TextField};
use egui;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct WinState {
    open: bool,
    loaded: bool,
    /// Decimal mark the filters of `defs` are written with.
    mark: Option<crate::units::DecimalMark>,
    defs: Vec<MultiDef>,
    /// Stored schedules this build cannot read.
    lost: Vec<multi::Unread>,
    sel: usize,
    /// Form buffers of the selected definition.
    form: Option<Form>,
    /// Unsaved forms of the other definitions, by sheet key.
    held: Vec<(String, Form)>,
    /// Selected row by element (category, id, panel), never by position.
    row: Option<(Cat, i64, u32)>,
    edit_col: usize,
    edit_text: String,
    draft: Draft,
    /// Counts draft changes; keys the preview cache.
    draft_rev: u64,
    /// Journal head the definitions were read at.
    top: Option<i64>,
    gen: u64,
    cache: Option<Rc<Cache>>,
    /// The schedule with the categories and levels ticked but not saved yet, for the colour rules.
    trial: Option<Rc<Cache>>,
    pv: Option<((u64, u64), Rc<multi::Preview>)>,
    seen: linked::Seen,
    msg: Option<String>,
    /// The book asked for, until the app starts its job.
    export: Option<Book>,
    /// Schedule view (sheet key) to show once the definitions are read: opened from the browser.
    want: Option<String>,
    /// A big project: the schedule is laid out on a worker, the former one stays meanwhile.
    ask: Option<Ask>,
    build: Option<Building>,
    big: bool,
    /// The project all of the above was read from.
    project: String,
    /// From this many elements a project is big.
    limit: Option<i64>,
}

/// What the shown cache is made of.
type Key = (Option<i64>, MultiDef, ddc_ui::i18n::Lang, Units);

struct Ask {
    key: Key,
}

struct Building {
    key: Key,
    /// `None`: ended without a result.
    job: Option<crate::jobs::Job<(Multi, Laid, Fills)>>,
    stopped: bool,
}

/// Coloured cells per shown row.
type Fills = Vec<Vec<(usize, [u8; 3])>>;

fn fills_of(m: &Multi, laid: &Laid, u: Units) -> Fills {
    laid.ord.iter().map(|&i| super::paint::fills(&m.table, &m.table.rows[i as usize], &laid.cols, u)).collect()
}

/// Another project: rows, forms and the layout under way of the former one would meet its ids.
fn follow_project(st: &mut WinState, ed: &Editor, model_no: u64) {
    let now = format!("{}#{model_no}", ed.model.sql().path().unwrap_or(""));
    if st.project != now {
        if !st.project.is_empty() {
            *st = WinState { open: st.open, limit: st.limit, ..Default::default() };
        }
        st.project = now;
    }
}

/// Runs every frame: one layout at a time on a copy of the model, a newer one replaces the
/// one under way once its worker has ended.
fn pump_build(a: &mut crate::shell::EditorApp) {
    use crate::jobs::Poll;
    WIN.with(|w| {
        let st = &mut *w.borrow_mut();
        follow_project(st, &a.ed, a.ed.project.model_no());
        // no copy of a half written model; the window asks again
        if !a.ed.model.sql().is_autocommit() {
            return;
        }
        let ask = st.ask.take();
        if let Some(b) = st.build.as_mut() {
            let same = ask.as_ref().is_some_and(|x| x.key == b.key);
            let Some(job) = b.job.as_mut() else {
                if !same {
                    st.build = None;
                }
                return;
            };
            if !same {
                job.cancel();
            }
            match job.poll() {
                Poll::Running => {}
                Poll::Done((m, laid, fills)) if same => {
                    st.gen += 1;
                    st.cache = Some(Rc::new(Cache { key: b.key.clone(), links: None, gen: st.gen, m, laid, fills }));
                    st.build = None;
                }
                Poll::Failed(e) => {
                    st.msg = Some(e);
                    b.job = None;
                }
                _ if same && b.stopped => b.job = None,
                _ => st.build = None,
            }
            return;
        }
        let Some(Ask { key, .. }) = ask else { return };
        let (def, level, lang, u) = (key.1.clone(), a.ed.level, key.2, key.3);
        let job = crate::export_job::copy_job(a, "job.title.view", &["save.stage.snapshot", "job.stage.kernel"], move |ed, c| {
            ed.set_level(level);
            let m = multi::build_def_until(ed, &def, lang, Some(&def.scope()), &|| c.is_cancelled());
            if c.is_cancelled() {
                return Err(crate::jobs::CANCELLED.to_string());
            }
            let laid = multi::lay(&m, u);
            let fills = fills_of(&m, &laid, u);
            Ok((m, laid, fills))
        });
        match job {
            Ok(job) => st.build = Some(Building { key, job: Some(job), stopped: false }),
            Err(e) => {
                // not tried again every frame: "Read again" does
                st.msg = Some(e);
                st.build = Some(Building { key, job: None, stopped: false });
            }
        }
    });
}

/// Over a schedule of a former state: progress with Cancel, or the way to start again.
fn renewing_row(ui: &mut egui::Ui, th: &ddc_ui::Theme, st: &mut WinState, ru: bool) {
    if st.ask.is_some() {
        ui.ctx().request_repaint();
    }
    let Some(b) = st.build.as_mut() else { return };
    match &b.job {
        Some(job) => {
            let text = crate::tr_str(ru, "job.title.view");
            if crate::ui_kit::progress_row(ui, job.fraction(), text, crate::tr_str(ru, "job.cancel")) {
                job.cancel();
                b.stopped = true;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        None => {
            if Button::secondary(crate::tr_str(ru, "schm.links.again")).show(ui, th).clicked() {
                st.build = None;
                ui.ctx().request_repaint();
            }
        }
    }
}

/// One workbook to write on a worker.
struct Book {
    path: std::path::PathBuf,
    def: MultiDef,
    lang: ddc_ui::i18n::Lang,
    rows: usize,
}

thread_local! {
    /// A row of the window selected its element this frame.
    static PICKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Starts the job of a workbook the window asked for; the window itself holds only the editor.
pub(crate) fn pump_export(a: &mut crate::shell::EditorApp) {
    if PICKED.take() {
        a.note_picked();
    }
    a.pump_picked();
    pump_build(a);
    let Some(b) = WIN.with(|w| w.borrow_mut().export.take()) else { return };
    let (u, level) = (a.ed.tool.units, a.ed.level);
    let Book { path, def, lang, rows } = b;
    let shown = path.display().to_string();
    crate::export_job::start_file(
        a,
        path,
        rows,
        move |ed, c, to| {
            ed.set_level(level);
            let m = multi::build(ed, &def, lang);
            if c.is_cancelled() {
                return Err(crate::jobs::CANCELLED.to_string());
            }
            let laid = multi::lay(&m, u);
            multi::export_xlsx(&ed.model, &m, &laid, u, to)
        },
        move |_, r| {
            let ru = lang == crate::flag_lang(true);
            WIN.with(|w| {
                w.borrow_mut().msg = Some(match r {
                    Ok(()) => crate::tr_lang(ru, "schm.ui.exported", &[("p", &shown)]),
                    Err(e) => e,
                });
            });
        },
    );
}

/// The schedule laid out over the model; rebuilt only when the definition, the language, the
/// units or the model change.
struct Cache {
    key: (Option<i64>, MultiDef, ddc_ui::i18n::Lang, Units),
    /// State of the linked models, when the schedule lists them.
    links: Option<linked::Mark>,
    gen: u64,
    m: Multi,
    laid: Laid,
    /// Coloured cells per shown row.
    fills: Vec<Vec<(usize, [u8; 3])>>,
}

#[derive(Clone, PartialEq)]
struct Form {
    name: String,
    cats: Vec<bool>,
    columns: String,
    group: String,
    sort: String,
    filters: String,
    totals: bool,
    levels: Vec<i64>,
    format: Vec<super::paint::Rule>,
    links: bool,
}

thread_local! {
    static WIN: RefCell<WinState> = RefCell::new(WinState::default());
}

pub fn open_window() {
    WIN.with(|w| {
        let mut w = w.borrow_mut();
        w.open = true;
        w.loaded = false;
    });
}

/// Opens the window on the schedule view with sheet key `key`.
pub fn open_at(key: &str) {
    open_window();
    WIN.with(|w| w.borrow_mut().want = Some(key.to_string()));
}

fn form_of(d: &MultiDef) -> Form {
    Form {
        name: d.name.clone(),
        cats: Cat::ALL.iter().map(|c| d.cats.contains(c)).collect(),
        columns: multi::columns_text(&d.columns),
        group: d.group.join(", "),
        sort: multi::sort_text(&d.sort),
        filters: multi::filters_text(&d.filters),
        totals: d.totals,
        levels: d.levels.clone(),
        format: d.format.clone(),
        links: d.links,
    }
}

/// The next free view number; that of a held form stays its own, also when its view is gone.
fn free_id(ed: &Editor, defs: &[MultiDef], held: &[(String, Form)]) -> u32 {
    let ids = held.iter().filter_map(|h| h.0.strip_prefix(super::views::PREFIX)?.parse::<u32>().ok());
    super::views::new_id(ed, defs).max(ids.max().unwrap_or(0).saturating_add(1))
}

/// The form as a definition; `id` stays the view's own (a view without one gets the next).
fn def_of(ed: &Editor, f: &Form, defs: &[MultiDef], sel: usize, held: &[(String, Form)]) -> MultiDef {
    let id = match defs.get(sel).map_or(0, |d| d.id) {
        0 => free_id(ed, defs, held),
        n => n,
    };
    MultiDef {
        id,
        name: f.name.trim().to_string(),
        cats: ticked_cats(f),
        columns: multi::parse_columns(&f.columns),
        filters: multi::parse_filters(&f.filters),
        sort: multi::parse_sort(&f.sort),
        group: multi::parse_keys(&f.group),
        totals: f.totals,
        levels: f.levels.clone(),
        format: f.format.clone(),
        links: f.links,
    }
}

/// Window; called every frame.
pub fn window(ctx: &egui::Context, ed: &mut Editor, ru: bool) {
    let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    if !st.open {
        WIN.with(|w| *w.borrow_mut() = st);
        return;
    }
    let mut open = true;
    kit::Dialog::new(
        "schedules_multi",
        crate::tr_str(ru, "schm.ui.title"),
        kit::DialogSize::Wide,
    )
    .open(&mut open)
    .scroll_body()
    .show(ctx, |ui| body(ui, &mut st, ed, ru));
    st.open = open;
    WIN.with(|w| *w.borrow_mut() = st);
}

/// Reads the stored definitions again; a form with unsaved edits keeps them, also when its
/// definition is gone.
fn refresh(st: &mut WinState, ed: &Editor) {
    let (dirty, k) = (st.dirty(), st.defs.get(st.sel).map(super::views::key));
    st.defs = multi::load_own(ed);
    st.lost = multi::unread(ed);
    let is = |i: &usize| st.defs.get(*i).map(super::views::key) == k;
    let same = k.as_ref().and_then(|_| std::iter::once(st.sel).chain(0..st.defs.len()).find(is));
    let last = st.defs.len().saturating_sub(1);
    match (dirty, same) {
        (true, Some(i)) => st.sel = i,
        (true, None) => {
            st.held.extend(k.zip(st.form.take()));
            st.enter(st.sel.min(last));
        }
        (false, i) => st.enter(i.unwrap_or(st.sel.min(last))),
    }
    if !st.big {
        st.cache = None;
    }
    st.pv = None;
}

/// The filters and colour rules of an unsaved form, typed with the decimal mark `old`, in the
/// mark of the person now.
fn turn_form(ed: &Editor, f: &mut Form, old: crate::units::DecimalMark) {
    let d = MultiDef {
        cats: Cat::ALL.into_iter().zip(&f.cats).filter(|c| *c.1).map(|c| c.0).collect(),
        filters: multi::parse_filters(&f.filters),
        format: f.format.clone(),
        ..Default::default()
    };
    let new = multi::mapped(ed, &d, &|t| multi::turned_filter(t, old));
    if new.filters != d.filters {
        f.filters = multi::filters_text(&new.filters);
    }
    f.format = new.format;
}

/// An undo, a redo or any other model change may have rewritten the definitions: read them
/// again whenever the journal head moved, so a save never writes over what an undo restored.
fn sync(st: &mut WinState, ed: &Editor) {
    let top = ed.model.op_top().ok();
    let mark = Some(crate::units::ui_decimal_mark());
    if !st.loaded || st.top != top || st.mark != mark {
        if let Some(old) = st.mark.filter(|m| Some(*m) != mark) {
            let open = st.dirty();
            let unsaved = st.form.iter_mut().filter(|_| open).chain(st.held.iter_mut().map(|h| &mut h.1));
            unsaved.for_each(|f| turn_form(ed, f, old));
        }
        st.mark = mark;
        refresh(st, ed);
        st.top = top;
        st.loaded = true;
    }
    if let Some(k) = st.want.take() {
        let at = super::views::find_key(&st.defs, &k).and_then(|d| st.defs.iter().position(|x| x == d));
        if let Some(i) = at {
            st.leave();
            st.enter(i);
            st.row = None;
        }
    }
}

impl WinState {
    /// The draft changed: the preview is asked for again.
    fn touch(&mut self) {
        self.draft_rev += 1;
    }

    /// The form differs from the stored definition.
    fn dirty(&self) -> bool {
        self.form.is_some() && self.form != self.defs.get(self.sel).map(form_of)
    }

    /// Before another definition is shown: an unsaved form is kept for the way back.
    fn leave(&mut self) {
        if self.dirty() {
            let k = self.defs.get(self.sel).map(super::views::key);
            self.held.extend(k.zip(self.form.take()));
        }
    }

    /// Shows the definition `i`, with its unsaved form if it has one.
    fn enter(&mut self, i: usize) {
        self.sel = i;
        self.form = self.defs.get(i).map(|d| {
            let k = super::views::key(d);
            match self.held.iter().position(|h| h.0 == k) {
                Some(n) => self.held.remove(n).1,
                None => form_of(d),
            }
        });
    }
}

fn body(ui: &mut egui::Ui, st: &mut WinState, ed: &mut Editor, ru: bool) {
    let th = ddc_ui::theme::of(ui.ctx());
    let tr = |k: &'static str| crate::tr_str(ru, k);
    sync(st, ed);
    let mut pick = None;
    let mut new = false;
    let mut del = false;
    kit::labeled_row(ui, tr("schm.ui.schedule"), |ui| {
        if !st.defs.is_empty() {
            let names: Vec<String> = st.defs.iter().map(|d| d.name.clone()).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut i = st.sel;
            if widgets::dropdown(ui, &th, "ddc.schm.pick", &mut i, &refs, None).changed() {
                pick = Some(i);
            }
        }
        new = Button::secondary(tr("schm.ui.new")).show(ui, &th).clicked();
        if !st.defs.is_empty() {
            del = Button::quiet(tr("schm.ui.delete")).show(ui, &th).clicked();
        }
    });
    if new {
        let n = (st.defs.len() + 1).to_string();
        let was = st.sel;
        st.leave();
        st.defs.push(MultiDef {
            id: free_id(ed, &st.defs, &st.held),
            name: crate::tr_lang(ru, "schm.ui.default_name", &[("n", &n)]),
            cats: vec![Cat::Walls],
            columns: vec![ColSpec::Param("id".into()), ColSpec::Param("len".into())],
            ..Default::default()
        });
        st.enter(st.defs.len() - 1);
        st.msg = save_defs(ed, st);
        if st.msg.is_some() {
            st.defs.pop();
            st.enter(was);
        }
    } else if del && st.sel < st.defs.len() {
        delete_current(ed, st, ru);
    } else if let Some(i) = pick {
        st.leave();
        st.enter(i);
        st.row = None;
    }
    for u in &st.lost {
        ui.label(u.label());
    }
    let Some(mut form) = st.form.clone() else {
        kit::empty_note(ui, tr("schm.ui.none"), Some(tr("schm.ui.none_hint")));
        if !st.draft.is_empty() {
            let cache = layout_of(st, ed, &MultiDef::default(), ru);
            draft_panel(ui, &th, st, ed, &cache, ru);
        }
        if let Some(msg) = &st.msg {
            kit::hint(ui, msg.clone());
        }
        return;
    };
    let levels: Vec<(i64, String)> = ed.levels().into_iter().map(|l| (l.0, l.1)).collect();
    let u = ed.tool.units;
    let def = st.defs[st.sel].clone();
    let mut cache = layout_of(st, ed, &def, ru);
    let trial = trial_of(st, ed, &def, &form, ru).unwrap_or_else(|| cache.clone());
    let ticked = (form.cats.clone(), form.levels.clone());
    definition_form(ui, &th, &mut form, &trial, &levels, ru);
    if ticked != (form.cats.clone(), form.levels.clone()) {
        ui.ctx().request_repaint();
    }
    let dirty = st.defs.get(st.sel).map(form_of).as_ref() != Some(&form);
    st.form = Some(form.clone());
    ui.horizontal(|ui| {
        if kit::primary_action(
            ui,
            tr("schm.ui.save"),
            (!dirty).then_some(tr("schm.ui.saved")),
        ) {
            // staged cells stay: they name elements, not rows of the old definition
            store_form(st, ed, &form);
            st.touch();
            let def = st.defs[st.sel].clone();
            cache = layout_of(st, ed, &def, ru);
        }
    });
    ui.separator();
    for n in &cache.m.notes {
        ui.label(egui::RichText::new(n).color(th.sem().error));
    }
    links_row(ui, &th, &cache.m, ru);
    renewing_row(ui, &th, st, ru);
    if let Some(t) = grid(ui, &th, st, &cache, u, ru) {
        if show_row(ed, &cache.m, t) {
            PICKED.set(true);
            ui.ctx().request_repaint();
        } else {
            st.msg = Some(crate::tr_lang(ru, "off_why.step", &[]));
        }
    }
    stage_row(ui, &th, st, &cache.m, ru);
    draft_panel(ui, &th, st, ed, &cache, ru);
    if let Some(msg) = &st.msg {
        kit::hint(ui, msg.clone());
    }
}

/// The reading of linked models: stage, tables done, time, Cancel; after a stop, a way back.
fn links_row(ui: &mut egui::Ui, th: &ddc_ui::Theme, m: &Multi, ru: bool) {
    if !m.stale.is_empty() {
        let text = crate::tr_lang(ru, "schm.links.stale", &[("n", &m.stale.join(", "))]);
        ui.label(egui::RichText::new(text).color(th.sem().warning));
    }
    if let Some(v) = linked::view().filter(|_| !m.reading.is_empty()) {
        let label = format!("{}/{} \u{b7} {}", v.counts.0, v.counts.1, crate::jobs::clock(v.elapsed));
        kit::hint(ui, crate::tr_lang(ru, "schm.links.reading", &[("n", &m.reading.join(", "))]));
        ui.horizontal(|ui| {
            kit::hint(ui, crate::tr_str(ru, v.stage));
            if Button::quiet(crate::tr_str(ru, "job.cancel")).show(ui, th).clicked() {
                linked::stop();
            }
        });
        widgets::progress(ui, th, Some(v.fraction), &label);
    }
    if !m.reading.is_empty() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    if !m.stopped.is_empty() && Button::secondary(crate::tr_str(ru, "schm.links.again")).show(ui, th).clicked() {
        linked::again();
    }
}

/// The schedule of `def` laid out over the model, rebuilt only when it, the language, the
/// units or the model changed since the last frame.
fn layout_of(st: &mut WinState, ed: &Editor, def: &MultiDef, ru: bool) -> Rc<Cache> {
    let links = def.links.then(|| st.seen.mark(ed));
    let kept = st.cache.take();
    let c = laid_out(st, ed, def, links, kept, ru);
    st.cache = Some(c.clone());
    c
}

/// The stored schedule with the categories and levels as ticked in the form; `None` when they
/// are the stored ones. The colour rules offer the columns of a new category before a save.
fn trial_of(st: &mut WinState, ed: &Editor, def: &MultiDef, f: &Form, ru: bool) -> Option<Rc<Cache>> {
    let cats = ticked_cats(f);
    // a big project is not laid out a second time for boxes not saved yet
    if st.big || cats.is_empty() || (form_of(def).cats == f.cats && def.levels == f.levels) {
        st.trial = None;
        return None;
    }
    // own elements only: a tick starts no reading of linked models
    let d = MultiDef { cats, levels: f.levels.clone(), links: false, ..def.clone() };
    let kept = st.trial.take();
    let c = laid_out(st, ed, &d, None, kept, ru);
    st.trial = Some(c.clone());
    Some(c)
}

/// `kept` while it still holds, else the schedule built anew.
fn laid_out(st: &mut WinState, ed: &Editor, def: &MultiDef, links: Option<linked::Mark>, kept: Option<Rc<Cache>>, ru: bool) -> Rc<Cache> {
    let u = ed.tool.units;
    // `false` is the interface language here, not English: headers and notes as the window
    let lang = crate::flag_lang(ru);
    let key = (ed.model.op_top().ok(), def.clone(), lang, u);
    if let Some(c) = kept.as_ref().filter(|c| c.key == key && c.links == links) {
        return c.clone();
    }
    // linked models are read in the background as they are; a big project is laid out there too
    st.big = ed.bg && !def.links && super::ui::work::big(ed, st.limit.unwrap_or(super::ui::work::BIG));
    if st.big {
        st.ask = Some(Ask { key });
        if let Some(c) = kept.filter(|c| c.key.1.id == def.id) {
            return c;
        }
        let none = MultiDef { id: def.id, ..Default::default() };
        let m = multi::build(ed, &none, lang);
        let laid = multi::lay(&m, u);
        st.gen += 1;
        return Rc::new(Cache { key: (None, none, lang, u), links, gen: st.gen, m, laid, fills: vec![] });
    }
    let m = linked::live(|| multi::build(ed, def, lang)).0;
    let laid = multi::lay(&m, u);
    let fills = fills_of(&m, &laid, u);
    st.gen += 1;
    Rc::new(Cache {
        key,
        links,
        gen: st.gen,
        m,
        laid,
        fills,
    })
}

fn ticked_cats(f: &Form) -> Vec<Cat> {
    Cat::ALL.iter().zip(&f.cats).filter(|(_, on)| **on).map(|(c, _)| *c).collect()
}

/// What Apply would change; asked again only when the draft or the schedule changed.
fn preview_of(st: &mut WinState, ed: &Editor, c: &Rc<Cache>) -> Rc<multi::Preview> {
    let key = (st.draft_rev, c.gen);
    if let Some((k, p)) = &st.pv {
        if *k == key {
            return p.clone();
        }
    }
    let own = multi::draft_tables(ed, Some(&c.m), &st.draft, c.key.2);
    let p = Rc::new(multi::preview(ed, own.as_ref().unwrap_or(&c.m), &st.draft, c.key.3));
    st.pv = Some((key, p.clone()));
    p
}

/// Removes the open schedule (one undo step) and says which, how to take it back, and on which
/// sheets it stood.
fn delete_current(ed: &mut Editor, st: &mut WinState, ru: bool) {
    let (was, form) = (st.sel, st.form.take());
    let gone = st.defs.remove(was);
    let on: Vec<String> = ed
        .model
        .sheets()
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| {
            let places = ed.model.schedule_places(*id).unwrap_or_default();
            places.iter().any(|(_, p)| super::views::find_key(std::slice::from_ref(&gone), &p.schedule).is_some())
        })
        .map(|(_, s)| s.number)
        .collect();
    let name = gone.name.clone();
    st.enter(was.saturating_sub(1));
    st.msg = save_defs(ed, st);
    if st.msg.is_some() {
        st.leave();
        st.defs.insert(was, gone);
        (st.sel, st.form) = (was, form);
        return;
    }
    let mut note = format!("{} · Ctrl+Z", crate::tr_lang(ru, "roof_edge.deleted_one", &[("name", &name)]));
    if !on.is_empty() {
        note.push_str(&format!(" · {} {}", crate::tr_lang(ru, "shv.on_sheet", &[]), on.join(", ")));
    }
    st.msg = Some(note);
}

/// Stores the definitions as one undo step; the error text on failure.
fn save_defs(ed: &mut Editor, st: &WinState) -> Option<String> {
    multi::save_own(ed, &st.defs).err()
}

/// Stores the form as the selected definition. When that fails the old one stays, so the form still
/// counts as unsaved.
fn store_form(st: &mut WinState, ed: &mut Editor, f: &Form) -> bool {
    let d = def_of(ed, f, &st.defs, st.sel, &st.held);
    let old = std::mem::replace(&mut st.defs[st.sel], d);
    st.msg = save_defs(ed, st);
    if st.msg.is_some() {
        st.defs[st.sel] = old;
    }
    st.msg.is_none()
}

/// Writes the staged cells; what was refused stays staged, its reason in the preview. True when
/// nothing stays.
fn apply_draft(st: &mut WinState, ed: &mut Editor, m: &Multi, ru: bool) -> bool {
    let said = ed.status.take();
    let (o, rest) = multi::apply(ed, m, &st.draft);
    let failed = ed.status.clone().filter(|_| o.done == 0);
    if ed.status.is_none() {
        ed.status = said;
    }
    st.msg = Some(failed.unwrap_or_else(|| crate::tr_lang(ru, "schm.ui.applied", &[("n", &o.done.to_string())])));
    st.draft = rest;
    st.touch();
    st.draft.is_empty()
}

fn definition_form(ui: &mut egui::Ui, th: &ddc_ui::Theme, f: &mut Form, c: &Cache, levels: &[(i64, String)], ru: bool) {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    kit::labeled_row_id(ui, tr("schm.ui.name"), |ui, lid| {
        TextField::new(&mut f.name)
            .id_salt("ddc.schm.name")
            .labelled_by(lid, tr("schm.ui.name"))
            .show(ui, th);
    });
    ui.label(egui::RichText::new(tr("schm.ui.cats")).strong());
    ui.horizontal_wrapped(|ui| {
        for (c, on) in Cat::ALL.iter().zip(f.cats.iter_mut()) {
            widgets::checkbox(ui, th, on, &c.title_in(crate::flag_lang(ru)));
        }
    });
    let lang = crate::flag_lang(ru);
    let scope = match f.levels.is_empty() {
        true => super::Scope::Building,
        false => super::Scope::Levels(f.levels.clone()),
    };
    let named: Vec<&str> = levels.iter().filter(|l| f.levels.contains(&l.0)).map(|l| l.1.as_str()).collect();
    let words = match f.levels.is_empty() {
        true => super::tl(lang, "shv.scope_all"),
        false => named.join(", "),
    };
    kit::labeled_row_id(ui, tr("shv.scope"), |ui, _| {
        if let Some(s) = super::ui::toolbar::scope_menu(ui, lang, &words, &words, levels, &scope) {
            f.levels = match s {
                super::Scope::Building => vec![],
                super::Scope::Levels(ids) => ids,
            };
        }
    });
    kit::labeled_row_id(ui, tr("schm.ui.columns"), |ui, lid| {
        TextField::new(&mut f.columns)
            .id_salt("ddc.schm.cols")
            .labelled_by(lid, tr("schm.ui.columns"))
            .show(ui, th);
    });
    kit::hint(ui, tr("schm.ui.columns_hint"));
    kit::labeled_row_id(ui, tr("schm.ui.filters"), |ui, lid| {
        TextField::new(&mut f.filters)
            .id_salt("ddc.schm.filters")
            .labelled_by(lid, tr("schm.ui.filters"))
            .show(ui, th);
    });
    kit::hint(ui, tr("schm.ui.filters_hint"));
    kit::labeled_row_id(ui, tr("schm.ui.group"), |ui, lid| {
        TextField::new(&mut f.group)
            .id_salt("ddc.schm.group")
            .labelled_by(lid, tr("schm.ui.group"))
            .show(ui, th);
    });
    kit::labeled_row_id(ui, tr("schm.ui.sort"), |ui, lid| {
        TextField::new(&mut f.sort)
            .id_salt("ddc.schm.sort")
            .labelled_by(lid, tr("schm.ui.sort"))
            .show(ui, th);
    });
    widgets::checkbox(ui, th, &mut f.totals, tr("schm.ui.totals"));
    widgets::checkbox(ui, th, &mut f.links, tr("schm.links.on"));
    if f.links {
        kit::hint(ui, tr("schm.links.hint"));
    }
    ui.label(egui::RichText::new(tr("sch.fmt.title")).strong());
    colour_rules(ui, th, f, c, lang);
}

/// Cell colours by condition, tried on the rows of the ticked categories. A rule may read
/// any column of them, also one the schedule does not show.
fn colour_rules(ui: &mut egui::Ui, th: &ddc_ui::Theme, f: &mut Form, c: &Cache, lang: ddc_ui::i18n::Lang) {
    let (tb, own) = (&c.m.table, c.m.table.cols.len());
    let mut cols = tb.cols.clone();
    for p in c.m.parts.iter().flat_map(|p| &p.cols) {
        if !cols.iter().any(|x| x.key == p.key) {
            cols.push(p.clone());
        }
    }
    let src = super::rules_ui::Source {
        cols: &cols,
        shown: &c.laid.cols,
        rows: &c.laid.ord,
        val: &|i, j| match j < own {
            true => tb.rows.get(i as usize)?.vals.get(j),
            false => {
                let &(p, row) = c.m.origin.get(i as usize)?;
                let part = &c.m.parts[p];
                let at = part.cols.iter().position(|x| x.key == cols[j].key)?;
                part.rows.get(row)?.vals.get(at)
            }
        },
        stamp: c.gen,
    };
    super::rules_ui::editor(ui, th, "form", &mut f.format, &src, c.key.3, lang);
}

const GRID_ROWS: f32 = 10.0;

fn grid(ui: &mut egui::Ui, th: &ddc_ui::Theme, st: &mut WinState, c: &Cache, u: Units, ru: bool) -> Option<usize> {
    let (m, laid) = (&c.m, &c.laid);
    if laid.ord.is_empty() {
        kit::empty_note(ui, crate::tr_str(ru, "schm.ui.no_rows"), None);
        return None;
    }
    let titles: Vec<String> = laid
        .cols
        .iter()
        .map(|&j| header(&m.table.cols[j], u))
        .collect();
    let cols: Vec<Column> = titles
        .iter()
        .map(|t| Column::text(t).sortable(false))
        .collect();
    let cur = st.row;
    // a row of a linked model is not an element of this project: nothing selects or edits it
    let ident = |ti: usize| {
        let (p, i) = m.origin[ti];
        let r = &m.parts[p].rows[i];
        m.links[p].is_none().then_some((m.parts[p].cat, r.id, r.sub))
    };
    let fills = &c.fills;
    let mut sort = None;
    let out = Table::new("ddc.schm.grid", &cols, laid.ord.len())
        .max_height(th.d().row * GRID_ROWS)
        .show(
            ui,
            th,
            &mut sort,
            |r| {
                if cur.is_some() && ident(laid.ord[r] as usize) == cur {
                    RowState::Selected
                } else {
                    RowState::Normal
                }
            },
            |r, c| {
                let ti = laid.ord[r] as usize;
                let j = laid.cols[c];
                let (p, _) = m.origin[ti];
                let staged = ident(ti)
                    .zip(m.colmap[p][j])
                    .and_then(|((cat, id, sub), pj)| st.draft.text(cat, id, sub, &m.parts[p].cols[pj].key));
                let fill = fills.get(r).and_then(|f| f.iter().find(|x| x.0 == c)).map(|x| (super::ui::rgb(x.1), super::ui::rgb(super::paint::INK)));
                if let (None, Some(_)) = (staged, fill) {
                    let text = fmt(&m.table.rows[ti].vals[j], m.table.cols[j].kind, u);
                    return Cell::text(text).with_fill(fill);
                }
                match (staged, &m.table.rows[ti].vals[j]) {
                    (Some(s), _) => Cell::text(s.to_string()).with_tone(th.sem().accent),
                    (None, v @ Val::N(_)) => {
                        let text = fmt(v, m.table.cols[j].kind, u);
                        match super::gap_tip(&m.table, ti, j) {
                            Some(why) => Cell::text(format!("{text} *")).with_tip(why),
                            None => Cell::text(text),
                        }
                    }
                    (None, v) => Cell::muted(fmt(v, m.table.cols[j].kind, u)),
                }
            },
        );
    let clicked = out.clicked.or(out.double_clicked).map(|r| laid.ord[r] as usize);
    if let Some(ti) = clicked {
        st.row = ident(ti);
    }
    clicked
}

/// Selects the element of row `ti` in the model, on its own level; a row of a linked model
/// selects nothing.
/// `false`: something is being drawn, and nothing was touched.
fn show_row(ed: &mut Editor, m: &Multi, ti: usize) -> bool {
    if ed.draft_begun() {
        return false;
    }
    let Some(&(p, i)) = m.origin.get(ti) else { return true };
    let (None, Some(t)) = (m.links[p], m.parts.get(p)) else { return true };
    let Some((r, Some(sel))) = t.rows.get(i).map(|r| (r, r.sel)) else { return true };
    if let Some(&level) = t.levels.get(&r.id) {
        ed.set_level(level);
    }
    ed.selection = vec![sel];
    true
}

/// Edit one cell of the selected row: column, new text, Stage.
fn stage_row(ui: &mut egui::Ui, th: &ddc_ui::Theme, st: &mut WinState, m: &Multi, ru: bool) {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    // the selected element may be gone after a delete or an undo
    let Some((cat, id, sub)) = st.row else { return };
    let found = m.parts.iter().position(|t| t.cat == cat).and_then(|p| {
        let i = *m.index[p].get(&(id, sub))?;
        let ti = m.origin.iter().position(|o| *o == (p, i))?;
        Some((p, ti))
    });
    let Some((p, row)) = found else {
        st.row = None;
        return;
    };
    let editable: Vec<usize> = (0..m.table.cols.len())
        .filter(|&j| !multi::is_computed(m, j) && m.colmap[p][j].is_some())
        .collect();
    if editable.is_empty() {
        return;
    }
    let names: Vec<String> = editable
        .iter()
        .map(|&j| m.table.cols[j].title.clone())
        .collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    st.edit_col = st.edit_col.min(editable.len() - 1);
    let mut stage = false;
    kit::labeled_row_id(ui, tr("schm.ui.edit_cell"), |ui, lid| {
        widgets::dropdown(ui, th, "ddc.schm.editcol", &mut st.edit_col, &refs, None);
        TextField::new(&mut st.edit_text)
            .id_salt("ddc.schm.edittext")
            .labelled_by(lid, tr("schm.ui.edit_cell"))
            .show(ui, th);
        stage = Button::secondary(tr("schm.ui.stage"))
            .show(ui, th)
            .clicked();
    });
    if stage {
        let cell = (row, editable[st.edit_col], st.edit_text.clone());
        st.draft.merge(multi::draft_cells(m, &[cell]));
        st.touch();
    }
    ui.add_space(space::XS);
}

fn draft_panel(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    st: &mut WinState,
    ed: &mut Editor,
    c: &Rc<Cache>,
    ru: bool,
) {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let (m, u) = (&c.m, c.key.3);
    let pv = preview_of(st, ed, c);
    ui.separator();
    kit::section_title(ui, tr("schm.ui.draft"));
    if st.draft.is_empty() && st.draft.skipped.is_empty() {
        kit::hint(ui, tr("schm.ui.draft_empty"));
    }
    for c in &pv.changes {
        let line = crate::tr_lang(
            ru,
            "schm.ui.change",
            &[
                ("cat", &c.cat.title_in(crate::flag_lang(ru))),
                ("id", &c.id.to_string()),
                ("col", &c.column),
                ("before", &c.before),
                ("after", &c.after),
            ],
        );
        kit::elided_weak(ui, &line);
    }
    for r in &pv.refused {
        ui.label(egui::RichText::new(r).color(th.sem().error));
    }
    let (mut apply, mut discard, mut export, mut import) = (false, false, false, false);
    ui.horizontal(|ui| {
        let blocked = pv.changes.is_empty().then_some(tr("schm.ui.nothing"));
        apply = kit::primary_action(ui, tr("schm.ui.apply"), blocked);
        discard = Button::quiet(tr("schm.ui.discard")).show(ui, th).clicked();
        // a book belongs to a schedule
        if st.defs.is_empty() {
            return;
        }
        export = Button::secondary(tr("schm.ui.export"))
            .show(ui, th)
            .clicked();
        import = Button::secondary(tr("schm.ui.import"))
            .show(ui, th)
            .clicked();
    });
    if apply {
        let own = multi::draft_tables(ed, Some(m), &st.draft, c.key.2);
        apply_draft(st, ed, own.as_ref().unwrap_or(m), ru);
    }
    if discard {
        st.draft = Draft::default();
        st.touch();
    }
    if export && !(m.reading.is_empty() && m.stopped.is_empty()) {
        // a book without their rows would pass for the whole schedule
        let names: Vec<&str> = m.reading.iter().chain(&m.stopped).map(String::as_str).collect();
        st.msg = Some(crate::tr_lang(ru, "schm.links.reading", &[("n", &names.join(", "))]));
        linked::again();
    } else if export {
        let name = format!("{}.xlsx", multi::sheet_name(&m.def));
        let picked = super::ui::save_dialog(&name);
        if let Some(path) = picked.as_ref().filter(|_| ed.bg) {
            st.export = Some(Book { path: path.clone(), def: m.def.clone(), lang: crate::flag_lang(ru), rows: m.table.rows.len() });
        } else if let Some(path) = picked {
            st.msg = Some(match multi::export_xlsx(&ed.model, m, &c.laid, u, &path) {
                Ok(()) => crate::tr_lang(
                    ru,
                    "schm.ui.exported",
                    &[("p", &path.display().to_string())],
                ),
                Err(e) => e,
            });
        }
    }
    if import {
        if let Some(path) = super::ui::open_dialog("") {
            st.msg = match multi::import_file(ed, m, u, &path) {
                Ok(imp) => {
                    let n = imp.preview.changes.len();
                    // typed cells stay; where the book has the same cell, its text is the newer one
                    st.draft.skipped.clear();
                    st.draft.merge(imp.draft);
                    st.touch();
                    Some(crate::tr_lang(
                        ru,
                        "schm.ui.imported",
                        &[("n", &n.to_string())],
                    ))
                }
                Err(e) => Some(e),
            };
        }
    }
}

/// Unsaved items of the open window for the project question: staged cells plus every definition
/// form that differs from the stored one. Memory only; asked every frame.
pub(crate) fn draft_count() -> usize {
    WIN.with(|w| {
        let Ok(st) = w.try_borrow() else { return 0 };
        st.draft.len() + st.held.len() + usize::from(st.dirty())
    })
}

/// Discard on the project question: staged cells go and the forms return to the stored values.
pub(crate) fn discard_drafts() {
    WIN.with(|w| {
        let Ok(mut st) = w.try_borrow_mut() else { return };
        st.draft = Draft::default();
        st.held.clear();
        st.form = st.defs.get(st.sel).map(form_of);
        st.touch();
    });
}

/// Save on the project question: staged cells go in as one undo step, then the definition forms
/// are stored as another. False when something was refused: that stays, and the window shows why.
pub(crate) fn save_drafts(ed: &mut Editor) -> bool {
    let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
    let ok = commit_drafts(&mut st, ed);
    st.open |= !ok;
    WIN.with(|w| *w.borrow_mut() = st);
    ok
}

/// Cells first: they were staged against the stored definition, not the edited form.
fn commit_drafts(st: &mut WinState, ed: &mut Editor) -> bool {
    if !st.draft.is_empty() {
        let own = multi::draft_tables(ed, None, &st.draft, false);
        let all = own.is_none_or(|m| apply_draft(st, ed, &m, false));
        st.cache = None;
        if !all {
            return false;
        }
    }
    if !st.dirty() && st.held.is_empty() {
        return true;
    }
    let old = st.defs.clone();
    if let Some(f) = st.form.clone().filter(|_| st.dirty()) {
        st.defs[st.sel] = def_of(ed, &f, &st.defs, st.sel, &st.held);
    }
    for (k, f) in &st.held {
        let at = st.defs.iter().position(|d| super::views::key(d) == *k);
        let d = def_of(ed, f, &st.defs, at.unwrap_or(usize::MAX), &st.held);
        // a definition an undo took away comes back as a new one
        match at {
            Some(i) => st.defs[i] = d,
            None => st.defs.push(d),
        }
    }
    st.msg = save_defs(ed, st);
    if st.msg.is_some() {
        st.defs = old;
        return false;
    }
    st.held.clear();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::OpeningSpec;

    fn editor() -> Editor {
        let mut e = Editor::new_in_memory().unwrap();
        crate::schedule::test_room(&mut e);
        e
    }

    fn def(name: &str) -> MultiDef {
        MultiDef {
            name: name.into(),
            cats: vec![Cat::Walls],
            columns: vec![ColSpec::Param("h".into())],
            ..Default::default()
        }
    }

    #[test]
    fn a_deleted_schedule_is_named_with_its_sheets() {
        let mut e = editor();
        multi::save(&mut e, &[def("Doors A")]).unwrap();
        let mut st = WinState::default();
        sync(&mut st, &e);
        st.enter(0);
        let sheet = e.model.add_sheet(&ddc_model::SheetDef::new("07", "S")).unwrap();
        let key = super::super::views::key(&st.defs[0]);
        e.model.add_schedule_place(&ddc_model::SchedulePlace { sheet, schedule: key, pos: (10.0, 10.0) }).unwrap();
        delete_current(&mut e, &mut st, false);
        let msg = st.msg.clone().unwrap();
        assert!(msg.contains("Doors A") && msg.contains("Ctrl+Z") && msg.ends_with("07"), "{msg}");
        e.undo();
        assert_eq!(multi::load(&e).len(), 1);
    }

    #[test]
    fn another_project_keeps_no_rows_of_the_former_one() {
        let e = editor();
        let mut st = WinState { open: true, ..Default::default() };
        follow_project(&mut st, &e, 1);
        layout_of(&mut st, &e, &def("A"), false);
        assert!(st.cache.is_some());
        follow_project(&mut st, &e, 1);
        assert!(st.cache.is_some(), "the same project");
        follow_project(&mut st, &e, 2);
        assert!(st.cache.is_none() && st.open);
    }

    #[test]
    fn a_big_project_is_laid_out_on_a_worker_and_the_former_table_stays() {
        let mut a = crate::shell::EditorApp::new(editor(), None, "test".into());
        a.ed.bg = true;
        let d = def("A");
        let step = |a: &mut crate::shell::EditorApp, st: WinState| {
            WIN.with(|w| *w.borrow_mut() = st);
            pump_build(a);
            WIN.with(|w| std::mem::take(&mut *w.borrow_mut()))
        };
        let wait = |a: &mut crate::shell::EditorApp, mut st: WinState| {
            for _ in 0..2000 {
                let c = layout_of(&mut st, &a.ed, &d, false);
                if c.key.1 == d && c.key.0 == a.ed.model.op_top().ok() {
                    return (st, c.m.table.rows.len());
                }
                st = step(a, st);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("never laid out");
        };
        let st = WinState { limit: Some(1), ..Default::default() };
        let (mut st, rows) = wait(&mut a, st);
        assert!(st.big && rows > 0);
        let w = a.ed.walls[0].id;
        a.ed.selection = vec![crate::editor::Sel::Wall(w)];
        a.ed.delete_selection();
        assert_eq!(layout_of(&mut st, &a.ed, &d, false).m.table.rows.len(), rows, "the former stays");
        assert!(st.ask.is_some());
        let (_, after) = wait(&mut a, st);
        assert_eq!(after, rows - 1);
    }

    #[test]
    fn a_clicked_row_selects_its_element_on_its_level() {
        let mut e = editor();
        let ground = e.level;
        let top = e.add_level("Upper", 3.0).unwrap();
        e.set_level(top);
        let m = multi::build(&e, &def("A"), false);
        show_row(&mut e, &m, 0);
        assert_eq!(e.level, ground);
        assert_eq!(e.selection, vec![m.parts[0].rows[0].sel.unwrap()]);
    }

    /// In a decimal-comma language: the form shows `>2500,5` for the stored `>2500.5`, a changed
    /// schedule is stored with the point, one nobody touched keeps the text it was stored with.
    #[test]
    fn the_form_shows_the_own_mark_and_stores_the_point() {
        let before = crate::units::ui_decimal_mark();
        crate::units::set_ui_decimal_mark(crate::units::DecimalMark::Comma);
        let mut e = editor();
        let of = |id: u32, name: &str, f: &str| MultiDef { id, filters: vec![("h".into(), f.into())], ..def(name) };
        multi::save(&mut e, &[of(1, "A", ">2 500,5"), of(2, "B", ">2500.5")]).unwrap();
        let texts = |e: &Editor| multi::load(e).iter().map(|d| d.filters[0].1.clone()).collect::<Vec<_>>();
        let mut st = WinState::default();
        sync(&mut st, &e);
        st.enter(1);
        assert_eq!(st.form.as_ref().unwrap().filters, "h: >2500,5");
        assert!(!st.dirty());
        let mut f = st.form.clone().unwrap();
        f.filters = "h: 2 500,5..3 500,25".into();
        assert!(store_form(&mut st, &mut e, &f));
        assert_eq!(texts(&e), [">2 500,5", "2500.5..3500.25"]);
        crate::units::set_ui_decimal_mark(before);
    }

    /// The language changes under two unsaved forms, one open and one left: both keep their
    /// numbers, `>2500,5` reads `>2500.5` and back.
    #[test]
    fn unsaved_forms_follow_the_decimal_mark() {
        use crate::units::{set_ui_decimal_mark, ui_decimal_mark, DecimalMark};
        let before = ui_decimal_mark();
        set_ui_decimal_mark(DecimalMark::Comma);
        let mut e = editor();
        let of = |id: u32, name: &str| MultiDef { id, ..def(name) };
        multi::save(&mut e, &[of(1, "A"), of(2, "B")]).unwrap();
        let mut st = WinState::default();
        sync(&mut st, &e);
        st.enter(0);
        st.form.as_mut().unwrap().filters = "h: >1,234".into();
        st.leave();
        st.enter(1);
        st.form.as_mut().unwrap().filters = "h: >2500,5".into();
        for (mark, held, open) in [(DecimalMark::Point, "h: >1.234", "h: >2500.5"), (DecimalMark::Comma, "h: >1,234", "h: >2500,5")] {
            set_ui_decimal_mark(mark);
            sync(&mut st, &e);
            assert_eq!(st.held[0].1.filters, held);
            assert_eq!(st.form.as_ref().unwrap().filters, open);
            assert!(st.dirty());
        }
        set_ui_decimal_mark(before);
    }

    /// An undo that restores the definitions is seen by the open window, so a save cannot
    /// write the old list over it.
    #[test]
    fn definitions_are_read_again_after_an_undo() {
        let mut e = editor();
        let mut st = WinState::default();
        multi::save(&mut e, &[def("A")]).unwrap();
        sync(&mut st, &e);
        assert_eq!(st.defs.len(), 1);
        st.defs.push(def("B"));
        assert!(save_defs(&mut e, &st).is_none());
        sync(&mut st, &e);
        assert_eq!(st.defs.len(), 2);
        e.undo();
        sync(&mut st, &e);
        assert_eq!(st.defs.len(), 1, "the window follows the undo");
        assert_eq!(multi::load(&e), st.defs);
        assert_eq!(st.form.as_ref().map(|f| f.name.as_str()), Some("A"));
        // unsaved form edits survive a refresh
        st.form.as_mut().unwrap().name = "typing".into();
        e.undo();
        sync(&mut st, &e);
        assert!(st.defs.is_empty());
        let mut st = WinState::default();
        multi::save(&mut e, &[def("A")]).unwrap();
        sync(&mut st, &e);
        st.form.as_mut().unwrap().name = "typing".into();
        multi::save(&mut e, &[def("A"), def("C")]).unwrap();
        sync(&mut st, &e);
        assert_eq!(st.defs.len(), 2);
        assert_eq!(st.form.as_ref().map(|f| f.name.as_str()), Some("typing"));
    }

    type Desk = (egui::Context, ddc_ui::Theme);

    fn pass(d: &mut Desk, e: &mut Editor, ev: Vec<egui::Event>) -> crate::layout_contract::Probe {
        let id = egui::Id::new(("ddc.dialog", "schedules_multi"));
        crate::layout_contract::pass_on(&d.0, &mut d.1, id, (1600.0, 1400.0), ev, &mut |c| window(c, e, false))
    }

    fn click(d: &mut Desk, e: &mut Editor, pos: egui::Pos2) {
        pass(d, e, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
            pass(d, e, vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
    }

    /// Opens the list of schedules, the topmost of the window, and picks `name`.
    fn choose(d: &mut Desk, e: &mut Editor, name: &str) {
        pass(d, e, vec![]);
        let p = pass(d, e, vec![]);
        let lists = p.controls.iter().filter(|c| c.role == egui::accesskit::Role::ComboBox);
        let top = lists.min_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).expect("a list of schedules");
        click(d, e, top.rect.center());
        press(d, e, name);
    }

    /// Scrolls to the button `label` of the window and clicks it; the frame after that.
    fn press(d: &mut Desk, e: &mut Editor, label: &str) -> crate::layout_contract::Probe {
        use egui::Event;
        // a button that does not move any more is at the end of the scroll: it shows as it is
        let mut last = None;
        for _ in 0..40 {
            pass(d, e, vec![]);
            let p = pass(d, e, vec![]);
            let hit = p.controls.iter().find(|c| c.label == label).unwrap_or_else(|| panic!("no «{label}»"));
            let pos = hit.rect.center();
            if last.replace(pos) == Some(pos) || p.scrolls.is_empty() || p.scrolls.iter().any(|s| s.shrink(12.0).contains(pos)) {
                click(d, e, pos);
                return pass(d, e, vec![]);
            }
            let mid = p.inner.unwrap().center();
            let delta = egui::vec2(0.0, if pos.y > mid.y { -60.0 } else { 60.0 });
            let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, modifiers: egui::Modifiers::NONE };
            pass(d, e, vec![Event::PointerMoved(mid), wheel]);
        }
        panic!("«{label}» cannot be scrolled to")
    }

    /// The window open on schedule "A" of the walls, the heights `texts` staged on its first rows.
    fn staged_window(e: &mut Editor, texts: &[&str]) -> Desk {
        multi::save(e, &[def("A")]).unwrap();
        WIN.with(|w| *w.borrow_mut() = WinState::default());
        open_window();
        let mut d = crate::layout_contract::driven_ctx();
        pass(&mut d, e, vec![]);
        stage_heights(e, texts);
        d
    }

    fn stage_heights(e: &Editor, texts: &[&str]) {
        let m = multi::build(e, &def("A"), false);
        let h = m.table.cols.iter().position(|c| c.key == "h").unwrap();
        let cells: Vec<_> = texts.iter().enumerate().map(|(r, t)| (r, h, t.to_string())).collect();
        WIN.with(|w| {
            let mut st = w.borrow_mut();
            st.draft.merge(multi::draft_cells(&m, &cells));
            st.touch();
        });
    }

    fn rename(to: &str) {
        WIN.with(|w| w.borrow_mut().form.as_mut().unwrap().name = to.into());
    }

    fn staged_texts() -> Vec<String> {
        WIN.with(|w| w.borrow().draft.cells().iter().map(|c| c.text.clone()).collect())
    }

    /// "Save schedule" stores the definition and leaves the staged cells; a save that fails keeps
    /// the form unsaved, from the button and from the project question.
    #[test]
    fn saving_the_schedule_loses_nothing_typed() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let mut d = staged_window(&mut e, &["3500"]);
            rename("B");
            press(&mut d, &mut e, "Save schedule");
            assert_eq!(multi::load(&e)[0].name, "B");
            assert_eq!(staged_texts(), ["3500"], "the cell waits for Apply");

            rename("C");
            e.model.set_query_only(true).unwrap();
            press(&mut d, &mut e, "Save schedule");
            assert_eq!(multi::load(&e)[0].name, "B");
            assert_eq!(draft_count(), 2, "the cell and the form are still unsaved");
            assert!(WIN.with(|w| w.borrow().msg.is_some()), "the window says why");
            press(&mut d, &mut e, "Discard");
            rename("C");
            assert!(!save_drafts(&mut e));
            assert_eq!(draft_count(), 1, "the form is asked about again");

            e.model.set_query_only(false).unwrap();
            assert!(save_drafts(&mut e));
            assert_eq!((multi::load(&e)[0].name.as_str(), draft_count()), ("C", 0));
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// "Apply" writes what it can; a refused cell stays staged with its reason, and all stay when
    /// the write fails.
    #[test]
    fn apply_keeps_what_was_refused() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let mut d = staged_window(&mut e, &["3500", "tall"]);
            let m = multi::build(&e, &def("A"), false);
            let ids: Vec<i64> = m.parts[0].rows.iter().map(|r| r.id).collect();
            let p = press(&mut d, &mut e, "Apply");
            assert!((wall_h(&e, ids[0]) - 3.5).abs() < 1e-9);
            assert_eq!(staged_texts(), ["tall"]);
            let why = crate::tr("sched_import.why_bad", &[]);
            assert!(p.text.iter().any(|t| t.contains(&why)), "{why}: {:?}", p.text);

            stage_heights(&e, &["3600", "3700"]);
            e.model.set_query_only(true).unwrap();
            press(&mut d, &mut e, "Apply");
            assert_eq!(staged_texts().len(), 2, "nothing was written, nothing goes");
            assert!((wall_h(&e, ids[0]) - 3.5).abs() < 1e-9);
            let applied = crate::tr("schm.ui.applied", &[("n", "0")]);
            assert!(WIN.with(|w| w.borrow().msg.as_ref().is_some_and(|m| *m != applied)), "the reason, not a count");
            e.model.set_query_only(false).unwrap();

            // the project question writes the good one, keeps the other and shows the window
            stage_heights(&e, &["3600", "tall"]);
            WIN.with(|w| w.borrow_mut().open = false);
            assert!(!save_drafts(&mut e));
            assert!((wall_h(&e, ids[0]) - 3.6).abs() < 1e-9);
            assert_eq!(staged_texts(), ["tall"]);
            assert!(WIN.with(|w| w.borrow().open));
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// A staged cell and an unsaved form live through New, Delete and another schedule, and Apply
    /// writes a cell of a category the shown schedule does not list.
    #[test]
    fn another_schedule_keeps_cells_and_forms() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let rooms = MultiDef { id: 2, cats: vec![Cat::Rooms], ..def("R") };
            multi::save(&mut e, &[MultiDef { id: 1, ..def("A") }, rooms]).unwrap();
            WIN.with(|w| *w.borrow_mut() = WinState::default());
            open_window();
            let mut d = crate::layout_contract::driven_ctx();
            pass(&mut d, &mut e, vec![]);
            stage_heights(&e, &["3500"]);
            rename("typed");
            let names = |e: &Editor| multi::load(e).iter().map(|d| d.name.clone()).collect::<Vec<_>>();
            let shown = || WIN.with(|w| w.borrow().form.as_ref().map(|f| f.name.clone()));

            press(&mut d, &mut e, "New");
            assert_eq!((names(&e).len(), draft_count()), (3, 2), "a new schedule");
            press(&mut d, &mut e, "Delete");
            assert_eq!((names(&e), draft_count()), (vec!["A".to_string(), "R".into()], 2), "deleted again");
            assert_eq!(shown().as_deref(), Some("R"));

            let id = multi::build(&e, &def("A"), false).parts[0].rows[0].id;
            press(&mut d, &mut e, "Apply");
            assert!((wall_h(&e, id) - 3.5).abs() < 1e-9, "a wall from the schedule of rooms");
            assert_eq!(draft_count(), 1);

            let key = super::super::views::key(&multi::load(&e)[0]);
            open_at(&key);
            pass(&mut d, &mut e, vec![]);
            assert_eq!(shown().as_deref(), Some("typed"), "the way back");
            open_at(&super::super::views::key(&multi::load(&e)[1]));
            pass(&mut d, &mut e, vec![]);
            assert!(save_drafts(&mut e));
            assert_eq!((names(&e), draft_count()), (vec!["typed".to_string(), "R".into()], 0));
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// Another schedule picked in the list and the first one picked again: the staged cell and the
    /// unsaved form are there.
    #[test]
    fn the_list_of_schedules_keeps_cells_and_forms() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let mut d = staged_window(&mut e, &["3500"]);
            let rooms = MultiDef { id: 2, cats: vec![Cat::Rooms], ..def("R") };
            multi::save(&mut e, &[MultiDef { id: 1, ..def("A") }, rooms]).unwrap();
            pass(&mut d, &mut e, vec![]);
            rename("typed");
            let shown = || WIN.with(|w| w.borrow().form.as_ref().map(|f| f.name.clone()));
            for (pick, name) in [("R", "R"), ("A", "typed")] {
                choose(&mut d, &mut e, pick);
                assert_eq!(shown().as_deref(), Some(name));
                assert_eq!((staged_texts(), draft_count()), (vec!["3500".to_string()], 2), "{pick}");
            }
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// "Import from XLSX" over staged cells: the book wins in the cell both have, the other staged
    /// cell stays, and the preview lists each with the value that will be written.
    #[test]
    fn an_import_joins_the_staged_cells() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let m = multi::build(&e, &def("A"), false);
            let h = m.table.cols.iter().position(|c| c.key == "h").unwrap();
            let ids: Vec<i64> = m.parts[0].rows.iter().map(|r| r.id).collect();
            // a book that differs from the model in the first height only
            multi::apply(&mut e, &m, &multi::draft_cells(&m, &[(0, h, "3600".to_string())]));
            let book = std::env::temp_dir().join(format!("ddc_schm_join_{}.xlsx", std::process::id()));
            let u = e.tool.units;
            let m = multi::build(&e, &def("A"), false);
            multi::export_xlsx(&e.model, &m, &multi::lay(&m, u), u, &book).unwrap();
            e.undo();
            assert!((wall_h(&e, ids[0]) - 3.6).abs() > 1e-9);

            let mut d = staged_window(&mut e, &["3500", "3700"]);
            crate::file_pick::script_picks(vec![book.clone()]);
            let p = press(&mut d, &mut e, "Import from XLSX…");
            crate::file_pick::clear_script();
            let _ = std::fs::remove_file(&book);
            // an imported number carries its unit, as the schedule import always wrote it
            assert_eq!(staged_texts(), ["3600mm", "3700"]);
            for (id, to) in [(ids[0], "3600mm"), (ids[1], "3700")] {
                let line = |t: &String| t.contains(&format!("#{id},")) && t.ends_with(&format!("-> {to}"));
                assert!(p.text.iter().any(line), "#{id} -> {to}: {:?}", p.text);
            }
            press(&mut d, &mut e, "Apply");
            assert!((wall_h(&e, ids[0]) - 3.6).abs() < 1e-9 && (wall_h(&e, ids[1]) - 3.7).abs() < 1e-9);
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// With the last schedule deleted the staged cells still show and apply; a New and a Delete that
    /// fail leave everything as it was.
    #[test]
    fn cells_outlive_the_last_schedule_and_failed_writes_change_nothing() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let mut d = staged_window(&mut e, &["3500"]);
            rename("typed");
            e.model.set_query_only(true).unwrap();
            for label in ["New", "Delete"] {
                press(&mut d, &mut e, label);
                assert_eq!(draft_count(), 2, "{label}");
                assert_eq!(WIN.with(|w| w.borrow().defs.len()), 1, "{label}");
            }
            e.model.set_query_only(false).unwrap();
            let id = multi::build(&e, &def("A"), false).parts[0].rows[0].id;
            press(&mut d, &mut e, "Delete");
            assert!(multi::load(&e).is_empty());
            press(&mut d, &mut e, "Apply");
            assert!((wall_h(&e, id) - 3.5).abs() < 1e-9);
            assert_eq!(draft_count(), 0);
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// An undo that takes the edited definition away keeps what was typed; Save stores it anew.
    #[test]
    fn a_form_outlives_its_definition() {
        let mut e = editor();
        let mut st = WinState::default();
        multi::save(&mut e, &[def("A")]).unwrap();
        sync(&mut st, &e);
        st.form.as_mut().unwrap().name = "typed".into();
        e.undo();
        sync(&mut st, &e);
        assert!(st.defs.is_empty() && st.held.len() == 1);
        assert!(commit_drafts(&mut st, &mut e));
        assert_eq!(multi::load(&e)[0].name, "typed");
    }

    /// The number of a definition an undo took away is not given to another while its form is held:
    /// neither New nor Save puts one form in place of another.
    #[test]
    fn a_held_form_never_lands_on_another_definition() {
        crate::with_test_locale(ddc_ui::i18n::Lang::En, || {
            let mut e = editor();
            let list = |n: u32| (1..=n).map(|i| MultiDef { id: i, ..def(&format!("S{i}")) }).collect::<Vec<_>>();
            multi::save(&mut e, &list(1)).unwrap();
            multi::save(&mut e, &list(3)).unwrap();
            WIN.with(|w| *w.borrow_mut() = WinState::default());
            open_window();
            let mut d = crate::layout_contract::driven_ctx();
            for i in [2, 1] {
                open_at(&super::super::views::key(&list(3)[i]));
                pass(&mut d, &mut e, vec![]);
                rename(&format!("typed {}", i + 1));
            }
            e.undo();
            pass(&mut d, &mut e, vec![]);
            assert_eq!((multi::load(&e).len(), draft_count()), (1, 2));
            press(&mut d, &mut e, "New");
            let name = WIN.with(|w| w.borrow().form.as_ref().unwrap().name.clone());
            assert_eq!((name.as_str(), draft_count()), ("Schedule 2", 2));
            assert!(save_drafts(&mut e));
            let mut names: Vec<String> = multi::load(&e).into_iter().map(|d| d.name).collect();
            names.sort();
            assert_eq!(names, ["S1", "Schedule 2", "typed 2", "typed 3"]);
            WIN.with(|w| *w.borrow_mut() = WinState::default());
        });
    }

    /// The window opened on a schedule with an old rule and one of a later version: a rule added
    /// with the mouse and saved leaves both as they were, in English and German.
    #[test]
    fn a_rule_added_in_the_window_leaves_the_stored_ones_alone() {
        use crate::layout_contract::{driven_ctx, pass_on};
        use ddc_ui::i18n::Lang;
        let old = serde_json::json!([
            { "col": "len", "when": ">5000", "color": "red" },
            { "col": "h", "when": ">1", "color": "pink" },
        ]);
        for (lang, add, save) in [(Lang::En, "Add rule", "Save schedule"), (Lang::De, "Regel hinzufügen", "Liste speichern")] {
            crate::with_test_locale(lang, || {
                assert_eq!(crate::tr_str(false, "schm.ui.save"), save);
                let mut e = editor();
                let d = MultiDef { format: super::super::paint::from_json(&old).unwrap(), ..def("A") };
                multi::save(&mut e, &[d]).unwrap();
                WIN.with(|w| *w.borrow_mut() = WinState::default());
                open_window();
                let (ctx, mut th) = driven_ctx();
                let id = egui::Id::new(("ddc.dialog", "schedules_multi"));
                let mut pass = |ev: Vec<egui::Event>| pass_on(&ctx, &mut th, id, (1600.0, 1400.0), ev, &mut |c| window(c, &mut e, false));
                pass(vec![]);
                let walls = Cat::Walls.title_in(lang);
                assert!(pass(vec![]).controls.iter().any(|c| c.label == walls), "the categories speak {lang:?}: {walls}");
                for label in [add, save] {
                    let mut at = None;
                    for _ in 0..40 {
                        pass(vec![]);
                        let p = pass(vec![]);
                        let c = p.controls.iter().find(|c| c.label == label).unwrap_or_else(|| panic!("no «{label}»")).rect.center();
                        if p.scrolls.is_empty() || p.scrolls.iter().any(|s| s.shrink(12.0).contains(c)) {
                            at = Some(c);
                            break;
                        }
                        let mid = p.inner.unwrap().center();
                        pass(vec![
                            egui::Event::PointerMoved(mid),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, if c.y > mid.y { -60.0 } else { 60.0 }),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]);
                    }
                    let pos = at.unwrap_or_else(|| panic!("«{label}» cannot be scrolled to"));
                    pass(vec![egui::Event::PointerMoved(pos)]);
                    for pressed in [true, false] {
                        pass(vec![egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        }]);
                    }
                }
                let got = super::super::paint::to_json(&multi::load(&e)[0].format);
                assert_eq!((&got[0], &got[1], got.as_array().map(Vec::len)), (&old[0], &old[1], Some(3)), "{lang:?}");
                assert_eq!((&got[2]["when"], &got[2]["color"]), (&serde_json::json!(""), &serde_json::json!("red")));
                WIN.with(|w| *w.borrow_mut() = WinState::default());
            });
        }
    }

    /// Ticking a category offers its columns to the colour rules at once; the stored schedule and
    /// its grid stay as saved, and nothing is built again while the ticks stay.
    #[test]
    fn a_ticked_category_brings_its_columns_before_a_save() {
        let mut e = editor();
        multi::save(&mut e, &[def("A")]).unwrap();
        let mut st = WinState::default();
        sync(&mut st, &e);
        let d = st.defs[0].clone();
        let mut f = form_of(&d);
        assert!(trial_of(&mut st, &e, &d, &f, false).is_none());
        let saved = layout_of(&mut st, &e, &d, false);
        let keys = |c: &Cache| -> Vec<String> { c.m.parts.iter().flat_map(|p| &p.cols).map(|c| c.key.clone()).collect() };
        let rooms = crate::schedule::build_in(&e, Cat::Rooms, crate::flag_lang(false));
        let new = rooms.cols.iter().map(|c| c.key.clone()).find(|k| !keys(&saved).contains(k)).expect("rooms have columns of their own");
        f.cats[Cat::ALL.iter().position(|c| *c == Cat::Rooms).unwrap()] = true;
        let t = trial_of(&mut st, &e, &d, &f, false).unwrap();
        assert!(keys(&t).contains(&new), "{new}");
        assert!(Rc::ptr_eq(&t, &trial_of(&mut st, &e, &d, &f, false).unwrap()));
        assert!(Rc::ptr_eq(&saved, &layout_of(&mut st, &e, &d, false)), "the grid shows the stored schedule");
        f.cats.iter_mut().for_each(|on| *on = false);
        assert!(trial_of(&mut st, &e, &d, &f, false).is_none(), "nothing ticked");
    }

    /// The schedule is built once per model state, not once per frame.
    #[test]
    fn layout_and_preview_are_cached_between_frames() {
        let mut e = editor();
        let mut st = WinState::default();
        let d = def("A");
        let a = layout_of(&mut st, &e, &d, false);
        let b = layout_of(&mut st, &e, &d, false);
        assert!(
            Rc::ptr_eq(&a, &b),
            "same model, same definition: no rebuild"
        );
        let c = layout_of(&mut st, &e, &d, true);
        assert!(!Rc::ptr_eq(&a, &c), "another language rebuilds");
        let p1 = preview_of(&mut st, &e, &c);
        let p2 = preview_of(&mut st, &e, &c);
        assert!(Rc::ptr_eq(&p1, &p2));
        st.touch();
        assert!(
            !Rc::ptr_eq(&p1, &preview_of(&mut st, &e, &c)),
            "a draft change asks again"
        );
        let wall = e.walls[0].id;
        let spec = OpeningSpec {
            along: 1.0,
            width: 1.0,
            sill: 0.0,
            height: 2.0,
            kind: "door".into(),
        };
        e.run_op(crate::editor::OpFn(std::sync::Arc::new(
            move |m: &mut ddc_model::Model| m.add_opening(wall, &spec).map(|_| ()),
        )))
        .unwrap();
        let after = layout_of(&mut st, &e, &d, true);
        assert!(!Rc::ptr_eq(&c, &after), "a model change rebuilds");
        assert!(after.gen > c.gen);
    }

    fn wall_h(e: &Editor, id: i64) -> f64 {
        e.walls.iter().find(|w| w.id == id).unwrap().height
    }

    /// Staged cells and the edited form are counted for the project question; Discard drops
    /// them, Save puts the cells in as one undo step and stores the form.
    #[test]
    fn staged_cells_and_form_are_project_drafts() {
        let mut e = editor();
        multi::save(&mut e, &[def("A")]).unwrap();
        let mut st = WinState::default();
        sync(&mut st, &e);
        let m = multi::build(&e, &st.defs[0], false);
        let h = m.table.cols.iter().position(|c| c.key == "h").unwrap();
        let id = m.parts[0].rows[0].id;
        let stage = |st: &mut WinState| {
            st.draft.merge(multi::draft_cells(&m, &[(0, h, "3500".to_string())]));
        };
        stage(&mut st);
        WIN.with(|w| *w.borrow_mut() = st);
        assert_eq!(draft_count(), 1);
        assert_eq!(crate::project_ui::drafts::count(&e), 1);
        discard_drafts();
        assert_eq!(draft_count(), 0, "discard drops the staged cells");
        assert_eq!(crate::project_ui::drafts::count(&e), 0);

        let mut st = WIN.with(|w| std::mem::take(&mut *w.borrow_mut()));
        stage(&mut st);
        st.form.as_mut().unwrap().name = "B".into();
        WIN.with(|w| *w.borrow_mut() = st);
        assert_eq!(draft_count(), 2, "a cell and the form");
        let (u0, before) = (e.undo_len(), wall_h(&e, id));
        assert!(save_drafts(&mut e));
        assert_eq!(e.undo_len(), u0 + 2, "cells in one step, then the definition");
        assert!((wall_h(&e, id) - 3.5).abs() < 1e-9 && (before - 3.5).abs() > 1e-9);
        assert_eq!(multi::load(&e)[0].name, "B");
        assert_eq!(draft_count(), 0);
        WIN.with(|w| *w.borrow_mut() = WinState::default());
    }
}
