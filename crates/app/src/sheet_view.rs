// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sheets in a window: the sheet canvas (format, title block, view viewports and scaled schedules),
//! dragging with alignment guides, scale selection, the active viewport with cropping,
//! the "Sheets" section of the browser, sheet sets, printing a set to PDF (single or per sheet) and DXF.

use crate::fault::Said as _;
use crate::doc_lang::doc_lang;
use crate::ui_kit as kit;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use ddc_io::sheets::{self as io, Composed, Ctx, LengthUnits, Mark, PlacedKind};
use ddc_model::{
    Revision, SchedulePlace, SheetDef, ViewPlacement, ViewRef, ViewportDef, DEFAULT_CUT, PAPERS,
    SCALES,
};
use ddc_ui::notify::Level;
use ddc_ui::theme::{control, space, Role};
use ddc_ui::widgets::{menu_divider, menu_item_icon, MenuTone};
use ddc_ui::{Catalog, Lang, Theme};
use egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::editor::{Editor, OpFn};
use crate::mass_tools::Step;
use crate::schedule::{self, Cat};
use crate::shell::EditorApp;
use crate::status::Severity;
use crate::ui_kit::Tokens;
use crate::units::Units;

pub(crate) mod assembly;
mod dirty;
#[cfg(test)]
mod dirty_tests;
mod dset;
pub(crate) use dset::Paced;
#[cfg(test)]
mod dset_tests;
#[cfg(test)]
mod ann_pointer_tests;
mod pens_ui;
#[cfg(test)]
mod pens_ui_tests;
#[cfg(test)]
mod doc_lang_tests;
mod issue;
mod levels_dlg;
mod layers_ui;
mod numbers_ui;
#[cfg(test)]
mod numbers_ui_tests;
mod print;
mod print_job;
pub(crate) use print_job::write_or_beside;
mod print_view;
mod props;
pub mod redline;
pub mod rev_cloud;
mod stamp_tpl;
#[cfg(test)]
mod ux56c_tests;
#[cfg(test)]
mod no_sheets_tests;
#[cfg(test)]
mod place_move_tests;

pub use dset::{
    audit_drawings, audit_made, audit_tables, check_cancel as dset_check_cancel, check_view as dset_check_view, build_drawing_set, default_scope, finding_words, mark_prefix, marks_to_assign, rooms_to_number, today, words_in, plan_drawing_set, plan_drawing_set_in, preview_cancel as dset_preview_cancel,
    preview_view as dset_preview_view, project_standard, DsetDialog,
};
pub use layers_ui::LayersWin;
pub use numbers_ui::NumbersWin;
pub use pens_ui::{delete as delete_pen_set, import_text as import_pen_set_text, save as save_pen_set, PenEditor};
pub use assembly::{make as assembly_make, make_in as assembly_in, plan as assembly_plan, words_of as assembly_words};
use print::print_window;
pub use print::{print_to, Print, PrintDone, PrintRun};
pub(crate) use props::panel;
use props::props_window;
pub use props::Props;
pub use stamp_tpl::{apply_stamp, starter as stamp_starter, TplEditor};

/// What is dragged from the browser onto a sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    View(ViewRef, String),
    /// A dependent view of a plan and its name.
    Dependent(i64, String),
    Schedule(String),
}

struct Drag {
    start: [f64; 2],
    delta: [f64; 2],
    items: Vec<PlacedKind>,
}

struct CropDrag {
    vp: i64,
    edge: usize,
    crop: [f64; 4],
}

#[derive(Default)]
pub struct Place {
    pick: usize,
    /// 0 means fit to the sheet format.
    scale: f64,
}

pub struct Sets {
    cur: Option<i64>,
    name: String,
    members: Vec<i64>,
    err: String,
    /// «Delete set» was pressed: the footer asks before the set goes.
    ask_delete: bool,
}

/// Sheet, revision, units, document language, state of the linked models it lists.
type CanvasKey = (i64, (u64, u64), Units, Lang, Option<schedule::linked::Mark>);

/// Sheet state (UI thread).
#[derive(Default)]
pub struct Sheets {
    pub active: Option<i64>,
    opened: bool,
    cam: Option<(i64, [f64; 2], f32)>,
    /// The views left behind, by sheet.
    trails: crate::view_back::Trails,
    /// Which edits change the shown sheet: its picture key moves only for those.
    track: dirty::Track,
    /// Layouts of a sheet made so far (tests).
    layouts: u32,
    /// Key: (sheet, revision, units, document language).
    cache: Option<(i64, (u64, u64), Units, Lang, Rc<Composed>)>,
    /// Canvas picture built off the UI thread: (sheet, revision, units, language).
    bg: crate::bg_latest::Latest<CanvasKey, Composed>,
    /// The sheet whose schedules list linked models, and what is known of their files.
    linked: Option<i64>,
    seen: schedule::linked::Seen,
    /// View bounds without cropping: (viewport, revision); recomputing a view is expensive for a large model.
    crop_cache: Option<(i64, (u64, u64), [f64; 4])>,
    pub sel: Vec<PlacedKind>,
    drag: Option<Drag>,
    pan: bool,
    guides: Vec<(bool, f64)>,
    pub active_vp: Option<i64>,
    crop: Option<CropDrag>,
    /// Tags and dimensions of the active plan viewport.
    ann: crate::modify_tools::ann_edit::AnnEdit,
    title_buf: Option<(i64, String)>,
    open_view: Option<ViewRef>,
    /// The dependent view to open with it.
    open_dep: Option<i64>,
    pub props: Option<Props>,
    pub place: Option<Place>,
    pub sets: Option<Sets>,
    /// "Sheets for levels": which levels, at what scale.
    levels: Option<levels_dlg::LevelsDlg>,
    pub numbers: Option<numbers_ui::NumbersWin>,
    pub layers: Option<layers_ui::LayersWin>,
    pub print: Option<Print>,
    /// Whether a placed table, at a revision, can move to new sheets.
    split_can: Option<((i64, u64), bool)>,
    /// Rows of the table being dragged in: (sheet, revision, key).
    drag_table: Option<((i64, u64, String), Rc<Option<io::Table>>)>,
    print_last: Option<print::Prefs>,
    issue_last: Option<(u64, u8, Option<i64>)>,
    stamp: Option<issue::StampEdit>,
    issue: Option<issue::Issue>,
    pub dset: Option<DsetDialog>,
    /// Own title block editor, opened from the drawing set window.
    pub stamp_tpl: Option<TplEditor>,
    /// Open the project info window: the only editor of these fields.
    open_project: bool,
    split_buf: Option<(i64, ddc_model::ScheduleSplit)>,
    detail_buf: Option<(i64, String)>,
    /// View placements for plan labels: (revision, placements).
    refs: Option<((u64, u64), Vec<ViewPlacement>)>,
    /// Sheet delete waiting for the user's answer.
    del_ask: Option<DelAsk>,
    /// A revision cloud being drawn: its points on the sheet, mm.
    cloud: Option<Vec<[f64; 2]>>,
    /// A markup being drawn on the sheet.
    redline: Option<redline::Draft>,
}

/// The level of a plan viewport; other views have no tags and dimensions of a level.
fn plan_of(def: &ViewportDef) -> Option<i64> {
    match def.view {
        ViewRef::Plan { level, .. } => Some(level),
        _ => None,
    }
}

/// The viewports with the centres they are drawn at.
fn drawn_at(c: &Composed, vps: &[(i64, ViewportDef)]) -> Vec<(i64, ViewportDef)> {
    vps.iter().map(|(v, d)| (*v, ViewportDef { center: c.centre_of(*v, d), ..d.clone() })).collect()
}

/// The model point (m) under sheet point `s` (mm) of a plan viewport; `def` from [`drawn_at`].
fn model_at(pl: &io::Placed, def: &ViewportDef, s: [f64; 2]) -> ddc_geom::V2 {
    ddc_geom::v2(
        pl.model_c[0] + (s[0] - def.center.0) * pl.scale / 1000.0,
        pl.model_c[1] + (s[1] - def.center.1) * pl.scale / 1000.0,
    )
}

/// The sheet point (mm) of a model point of a plan viewport; `def` from [`drawn_at`].
fn sheet_at(pl: &io::Placed, def: &ViewportDef, q: ddc_geom::V2) -> [f64; 2] {
    [
        def.center.0 + (q.x - pl.model_c[0]) * 1000.0 / pl.scale,
        def.center.1 + (q.y - pl.model_c[1]) * 1000.0 / pl.scale,
    ]
}

/// The pick margin of 8 screen pixels in model metres (`k` pixels to a sheet mm).
fn ann_r(pl: &io::Placed, k: f32) -> f64 {
    8.0 / f64::from(k.max(1e-3)) * pl.scale / 1000.0
}

/// Confirmation card of a sheet delete: what goes away with the sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct DelAsk {
    pub id: i64,
    pub label: String,
    pub viewports: usize,
    pub schedules: usize,
}

/// Asks before deleting: the sheet takes its views and placed schedules with it.
pub fn ask_delete(ed: &Editor, st: &mut Sheets, id: i64) {
    let Ok(d) = ed.model.sheet(id) else {
        return;
    };
    st.del_ask = Some(DelAsk {
        id,
        label: format!("{}  {}", d.number, d.name).trim().to_string(),
        viewports: ed.model.viewports(id).map(|v| v.len()).unwrap_or(0),
        schedules: ed.model.schedule_places(id).map(|v| v.len()).unwrap_or(0),
    });
}

/// The user answered "Delete": one undo step, then a status that names the undo key.
pub fn confirm_delete(ed: &mut Editor, st: &mut Sheets, ru: bool) -> bool {
    let Some(a) = st.del_ask.take() else {
        return false;
    };
    let id = a.id;
    match op_in(ed, ru, move |m| m.delete_sheet(id)) {
        Ok(()) => {
            if st.active == Some(id) {
                st.active = None;
                st.active_vp = None;
                st.sel.clear();
            }
            ed.say(
                crate::status::Severity::Info,
                msg(ru, "shv.del.done", &[("name", &a.label)]),
            );
            ed.offer_undo();
            true
        }
        Err(e) => {
            ed.say(crate::status::Severity::Error, e);
            false
        }
    }
}

/// The user answered "Cancel": nothing changed.
pub fn cancel_delete(st: &mut Sheets) {
    st.del_ask = None;
}

fn plural_msg(ru: bool, key: &str, n: usize) -> String {
    crate::tr_n_lang(ru, key, n as u64)
}

/// Lines of the confirm card: one per kind of content that goes with the sheet.
fn delete_lines(ru: bool, a: &DelAsk) -> Vec<String> {
    let mut v = Vec::new();
    if a.viewports > 0 {
        v.push(plural_msg(ru, "shv.del.viewports", a.viewports));
    }
    if a.schedules > 0 {
        v.push(plural_msg(ru, "shv.del.schedules", a.schedules));
    }
    v
}

fn delete_window(ctx: &egui::Context, ed: &mut Editor, ru: bool) {
    use ddc_ui::widgets::Button;
    let Some(a) = with(|s| s.del_ask.clone()) else {
        return;
    };
    let th = ddc_ui::theme::of(ctx);
    let lines = delete_lines(ru, &a);
    let mut open = true;
    let mut answer: Option<bool> = None;
    kit::Dialog::new("sheet_delete", tr(ru, "shv.del.title"), kit::DialogSize::Confirm)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(msg(ru, "shv.del.lead", &[("name", &a.label)]))
                    .font(th.font(Role::Label))
                    .color(th.c("text.primary")),
            );
            ui.add_space(ddc_ui::sem::space::SM);
            if lines.is_empty() {
                ui.label(RichText::new(tr(ru, "shv.del.empty")).color(th.c("text.secondary")));
            }
            for l in &lines {
                ui.label(RichText::new(format!("\u{2022} {l}")).font(th.font(Role::Numeric)));
            }
            ui.add_space(ddc_ui::sem::space::SM);
            kit::dialog_footer(ui, |ui| {
                if Button::danger(tr(ru, "shv.del.confirm")).show(ui, &th).clicked() {
                    answer = Some(true);
                }
                if Button::secondary(tr(ru, "shv.del.cancel"))
                    .tooltip("", "Esc")
                    .show(ui, &th)
                    .clicked()
                {
                    answer = Some(false);
                }
            });
        });
    match answer {
        Some(true) => {
            with(|s| confirm_delete(ed, s, ru));
        }
        Some(false) => with(cancel_delete),
        None if !open => with(cancel_delete),
        None => {}
    }
}

thread_local! {
    static STATE: RefCell<Sheets> = RefCell::new(Sheets::default());
}

pub fn with<R>(f: impl FnOnce(&mut Sheets) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Open sheet (the canvas replaces the plan).
pub fn active() -> Option<i64> {
    with(|s| s.active)
}

/// A markup or a revision cloud is being drawn on the open sheet.
pub(crate) fn drawing() -> bool {
    with(|s| s.active.is_some() && (s.redline.is_some() || s.cloud.is_some()))
}

/// Dimensions selected in the active plan viewport of the open sheet.
pub(crate) fn selected_dims() -> Vec<i64> {
    with(|s| s.ann.dims.ids())
}

/// The print window is open.
pub(crate) fn printing() -> bool {
    with(|s| s.print.is_some())
}

/// Switching to plan/3D/section closes the sheet canvas.
pub fn deactivate() {
    with(|s| {
        s.active = None;
        s.active_vp = None;
        s.ann = Default::default();
        s.sel.clear();
        s.drag = None;
        s.crop = None;
        s.cloud = None;
    });
}

/// The model was replaced: the tags and the dimension selected on a sheet were the old one's.
pub(crate) fn on_model_reset() {
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            s.ann = Default::default();
        }
    });
}

/// Shows sheet `id` in the view area (go to view); a drafting view gives way to it.
pub fn open(id: i64) {
    with(|s| open_sheet(s, id));
    crate::drafting_view::deactivate();
}

fn open_sheet(st: &mut Sheets, id: i64) {
    if st.active != Some(id) {
        st.sel.clear();
        st.active_vp = None;
        st.ann = Default::default();
        schedule::linked::again();
    }
    st.active = Some(id);
    st.opened = true;
}

fn tr(ru: bool, key: &'static str) -> &'static str {
    crate::tr_str(ru, key)
}

/// Catalog string (`i18n/<lang>/sheets.json`) in the UI language; catalogs are parsed once per thread.
fn msg(ru: bool, key: &str, args: &[(&str, &str)]) -> String {
    msg_in(crate::flag_lang(ru), key, args)
}

/// Catalog string in `lang`, its base language, then English.
fn msg_in(lang: Lang, key: &str, args: &[(&str, &str)]) -> String {
    thread_local! {
        static CAT: Vec<Catalog> = Lang::ALL.iter().map(|l| Catalog::new(*l)).collect();
    }
    CAT.with(|c| c[lang as usize].tf(key, args))
}

/// Plural catalog string for `n` (`#` is the number) on the UI language.
fn msg_n(ru: bool, key: &str, n: u64) -> String {
    crate::tr_n_lang(ru, key, n)
}

pub(crate) fn lu(u: Units) -> LengthUnits {
    match u {
        Units::Imperial => LengthUnits::Imperial,
        Units::Metric => LengthUnits::Metric,
    }
}

pub fn schedule_key(c: Cat) -> String {
    format!("{c:?}").to_lowercase()
}

/// Model schedule for a sheet: the same columns and format as the schedule window, words in the
/// document language; rooms, doors and windows of the whole building ([`schedule::build_building`]).
pub fn schedule_table(ed: &Editor, key: &str) -> Option<io::Table> {
    let lang = doc_lang(&ed.model);
    let _marks = numbers_of(lang);
    if schedule::views::is_key(key) {
        return schedule::views::sheet_table(ed, key, lang);
    }
    schedule_rows(ed, key, lang).map(|(t, tb)| finish_of(&tb, ed.tool.units, lang).apply(t))
}

/// The table a sheet prints for `key`: the rows of [`schedule_table`] and, for a category
/// schedule, its total line as the footer; the sheet keeps it where it prints a total and drops
/// it where it does not, so the rows and the box the layout reserves stay one per element plus one.
pub fn printed_table(ed: &Editor, key: &str) -> Option<io::Table> {
    printed_table_in(ed, key, doc_lang(&ed.model))
}

/// Same, in the language of the sheet words: the sheet knows the total line by its word, so a
/// table in another language would get a second one.
fn printed_table_in(ed: &Editor, key: &str, lang: Lang) -> Option<io::Table> {
    let _marks = numbers_of(lang);
    if schedule::views::is_key(key) {
        return schedule::views::sheet_table(ed, key, lang);
    }
    schedule_rows(ed, key, lang).map(|(t, tb)| finish_of(&tb, ed.tool.units, lang).printed(t))
}

/// A printed schedule writes its numbers as the sheet's language does, like the tags and
/// dimensions beside it, not as the interface does.
fn numbers_of(lang: Lang) -> crate::units::LookGuard {
    let mark = crate::units::DecimalMark::for_lang(lang);
    crate::units::Look { lang, mark, ..crate::units::Look::now() }.enter()
}

/// What a printed category schedule gets beyond its cells: the order a reader looks things up in
/// (by mark or number, unnumbered rows last) and a total line of the quantity columns, by the
/// same rule as the window and the .xlsx.
#[derive(Clone, Debug)]
pub(crate) struct Finish {
    /// Sum per column; `None`: the column is not added up.
    sums: Vec<Option<f64>>,
    /// Per column: the rows its sum leaves out.
    parts: Vec<Option<schedule::Partial>>,
    lang: Lang,
    kinds: Vec<schedule::Kind>,
    sort: Option<usize>,
    /// The column that counts the rows: counted again once they are sorted.
    count: Option<usize>,
    units: Units,
    label: String,
}

pub(crate) fn finish_of(tb: &schedule::Table, u: Units, lang: Lang) -> Finish {
    let all: Vec<u32> = (0..tb.rows.len() as u32).collect();
    Finish {
        sums: (0..tb.cols.len()).map(|j| schedule::sum_col(tb, &all, j)).collect(),
        parts: (0..tb.cols.len()).map(|j| schedule::partial(tb, &all, j)).collect(),
        lang,
        kinds: tb.cols.iter().map(|c| c.kind).collect(),
        sort: tb.cols.iter().position(|c| c.key == "number").or_else(|| tb.cols.iter().position(|c| c.key == "mark")),
        count: tb.cols.iter().position(|c| c.key == "id"),
        units: u,
        // the word of the sheet's own total line: the sheet then keeps this one, not a second
        label: format!("{}: {{n}}", msg_in(lang, "dset.total", &[])),
    }
}

impl Finish {
    /// The rows in reading order; one row per element.
    pub(crate) fn apply(&self, mut t: io::Table) -> io::Table {
        if let Some(c) = self.sort {
            // empty marks after the numbered rows; equal marks keep the model order
            t.rows.sort_by(|a, b| {
                let (x, y) = (a.get(c).map_or("", |s| s.trim()), b.get(c).map_or("", |s| s.trim()));
                x.is_empty().cmp(&y.is_empty()).then_with(|| {
                    if x.is_empty() { std::cmp::Ordering::Equal } else { schedule::natural(x, y) }
                })
            });
        }
        if let Some(c) = self.count {
            for (k, cell) in t.rows.iter_mut().filter_map(|r| r.get_mut(c)).enumerate() {
                *cell = printed_cell(&schedule::Val::N((k + 1) as f64), self.kinds[c], self.units);
            }
        }
        t
    }

    /// [`Self::apply`] and the total line under the rows.
    pub(crate) fn printed(&self, t: io::Table) -> io::Table {
        let mut t = self.apply(t);
        if t.rows.is_empty() || !self.sums.iter().any(Option::is_some) {
            return t;
        }
        let n = t.rows.len().to_string();
        let mut line: Vec<String> = (0..t.header.len())
            .map(|j| match self.sums.get(j).copied().flatten() {
                Some(x) if x.is_nan() => "#".to_string(),
                Some(x) => {
                    let s = printed_cell(&schedule::Val::N(x), self.kinds.get(j).copied().unwrap_or(schedule::Kind::Text), self.units);
                    schedule::sum_text(x, s, self.parts.get(j).and_then(Option::as_ref), self.lang)
                }
                None => String::new(),
            })
            .collect();
        match line.first_mut() {
            Some(first) if first.is_empty() => *first = self.label.replace("{n}", &n),
            // the first column is summed: no room for the label, so no line the sheet knows
            _ => return t,
        }
        t.rows.push(line);
        t
    }
}

/// The title of a placed schedule with the levels it lists, so that one level is not read as
/// the whole house.
fn scoped_title(ed: &Editor, c: Cat, scope: &schedule::Scope, lang: Lang) -> String {
    match c.of_level() {
        true => format!("{} ({})", c.title_in(lang), scope.words(ed, lang)),
        false => c.title_in(lang),
    }
}

/// A category schedule as printed in `lang`, and the one it is printed from.
fn schedule_rows(ed: &Editor, key: &str, lang: Lang) -> Option<(io::Table, schedule::Table)> {
    let (base, scope) = schedule::split_scope(key);
    let c = Cat::ALL.into_iter().find(|c| schedule_key(*c) == base)?;
    let u = ed.tool.units;
    let scope = scope.unwrap_or_else(|| schedule::Scope::placed(ed, c));
    let mut tb = schedule::build_scope(ed, c, lang, &scope);
    on_paper(&mut tb);
    let t = io::Table {
        title: scoped_title(ed, c, &scope, lang),
        header: tb.cols.iter().map(|k| schedule::header_in(k, u, lang)).collect(),
        rows: tb
            .rows
            .iter()
            .map(|r| {
                r.vals
                    .iter()
                    .zip(&tb.cols)
                    .map(|(v, k)| printed_cell(v, k.kind, u))
                    .collect()
            })
            .collect(),
        swatches: vec![],
    };
    Some((t, tb))
}

/// A schedule as it is read on paper: rows numbered from one instead of by the ids the model
/// keeps, no references that only name such an id, no phase column that says nothing: demolition
/// shows whenever anything is demolished, and then so does the phase of creation. The rooms of
/// a door or window print in a schedule view, whose columns are chosen, not here.
pub(crate) fn on_paper(tb: &mut schedule::Table) {
    for (k, r) in tb.rows.iter_mut().enumerate() {
        for (v, c) in r.vals.iter_mut().zip(&tb.cols) {
            if c.key == "id" {
                *v = schedule::Val::N((k + 1) as f64);
            }
        }
    }
    let openings = matches!(tb.cat, Cat::Doors | Cat::Windows);
    let same = |j: usize| tb.rows.windows(2).all(|w| w[0].vals.get(j) == w[1].vals.get(j));
    let none = schedule::Val::T(schedule::extra::NO_DEMOLITION.into());
    let demolished = tb
        .cols
        .iter()
        .position(|c| c.key == schedule::extra::PH_DEMOLISHED)
        .is_some_and(|j| tb.rows.iter().any(|r| r.vals.get(j) != Some(&none)));
    let keep: Vec<bool> = tb
        .cols
        .iter()
        .enumerate()
        .map(|(j, c)| {
            let silent = !demolished
                && (c.key == schedule::extra::PH_DEMOLISHED
                    || c.key == schedule::extra::PH_CREATED && same(j));
            let rooms = schedule::room_cols::KEYS.contains(&c.key.as_str());
            !(openings && (c.key == "wall" || c.key == "along" || rooms) || silent)
        })
        .collect();
    let mut on = keep.iter();
    tb.cols.retain(|_| on.next().copied().unwrap_or(true));
    for r in &mut tb.rows {
        let mut on = keep.iter();
        r.vals.retain(|_| on.next().copied().unwrap_or(true));
    }
}

/// A cell as a printed schedule shows it: metric lengths to the whole millimetre, as walls and
/// openings come, so a computed perimeter does not print as 42,087.478.
pub fn printed_cell(v: &schedule::Val, k: schedule::Kind, u: Units) -> String {
    match v {
        schedule::Val::N(x) if k == schedule::Kind::Len && u == Units::Metric && x.is_finite() => {
            schedule::fmt(&schedule::Val::N((x * 1000.0).round() / 1000.0), k, u)
        }
        _ => schedule::fmt(v, k, u),
    }
}

/// The tables the schedules of `sheets` print, by the key the sheet composer asks for; `lang` is
/// the language of the sheet words.
pub(crate) fn sheet_tables(ed: &Editor, sheets: &[i64], lang: Lang) -> std::collections::HashMap<String, io::Table> {
    let mut out = std::collections::HashMap::new();
    for &id in sheets {
        let _words = ddc_io::words::in_sheet_language(&ed.model, id);
        for (_, p) in ed.model.schedule_places(id).unwrap_or_default() {
            let k = p.schedule.split(['@', '#']).next().unwrap_or_default();
            let key = ddc_io::words::sheet_table_key(k);
            if !out.contains_key(&key) {
                if let Some(t) = printed_table_in(ed, k, crate::doc_lang::of_sheet(lang)) {
                    out.insert(key, t);
                }
            }
        }
    }
    out
}

/// One sheet of a file written without the print window.
pub struct ExportPage {
    pub def: ddc_model::SheetDef,
    pub drawing: io::SheetDrawing,
    pub markups: io::MarkupOverlay,
    pub warnings: Vec<String>,
    /// What the sheet prints empty or unresolved.
    pub unfilled: Vec<String>,
    /// How many of the first `unfilled` are merely empty tables.
    pub blank: usize,
}

impl ExportPage {
    /// The PDF page: the sheet with its open markups.
    pub fn page(&self) -> ddc_io::pdf::Sheet {
        let mut page = self.drawing.to_pdf_sheet();
        self.markups.add_to(&mut page);
        page
    }
}

/// Sheets `ids` as every file of them is composed, the same as the print window: the words of
/// the document language, the project's schedules, the units, and each sheet's place in the project.
pub fn export_pages(ed: &Editor, ids: &[i64]) -> Result<Vec<ExportPage>, String> {
    let mut out = vec![];
    export_pages_each(ed, ids, |p| {
        out.push(p);
        Ok(())
    })?;
    Ok(out)
}

/// [`export_pages`] a sheet at a time, so a large set is not held in memory.
pub fn export_pages_each(ed: &Editor, ids: &[i64], mut each: impl FnMut(ExportPage) -> Result<(), String>) -> Result<(), String> {
    let refs = io::SheetRefs::load(&ed.model).map_err(|e| e.0)?;
    let lang = doc_lang(&ed.model);
    let all = ed.model.sheets().map_err(|e| e.to_string())?;
    for (k, &id) in ids.iter().enumerate() {
        let def = ed.model.sheet(id).map_err(|e| e.to_string())?;
        let index = Some(print::stamp_index(1, &all, ids, k));
        let c = with_ctx_in(ed, lang, index, None, Some(&refs), |ctx| {
            io::print_composed(&ed.model, id, ctx)
        })
        .map_err(|e| format!("{}: {}", def.number, e.0))?;
        let size = (c.drawing.width, c.drawing.height);
        let markups = match print::open_markups_wanted() {
            true => io::markup_overlay(&ed.model, id, size, size, lu(ed.tool.units)).map_err(|e| e.0)?,
            false => Default::default(),
        };
        each(ExportPage { def, drawing: c.drawing, markups, warnings: c.warnings, unfilled: c.unfilled, blank: c.blank })?;
    }
    Ok(())
}

/// The words and tables of a DWG of `sheets`: the document language (English when the project
/// states none, whatever the interface speaks) and the project's schedules.
pub fn dwg_words(ed: &Editor, sheets: &[i64]) -> (io::Words, std::collections::HashMap<String, io::Table>) {
    let lang = crate::doc_lang::doc_lang_in(&ed.model, Lang::En);
    (Box::new(move |k: &str| msg_in(crate::doc_lang::of_sheet(lang), k, &[])), sheet_tables(ed, sheets, lang))
}

fn with_ctx<R>(
    ed: &Editor,
    ru: bool,
    index: Option<(usize, usize)>,
    paper: Option<(&str, bool)>,
    f: impl FnOnce(&Ctx) -> R,
) -> R {
    with_ctx_refs(ed, ru, index, paper, None, f)
}

/// Same, with view placements collected once for the whole issue.
fn with_ctx_refs<R>(
    ed: &Editor,
    ru: bool,
    index: Option<(usize, usize)>,
    paper: Option<(&str, bool)>,
    refs: Option<&io::SheetRefs>,
    f: impl FnOnce(&Ctx) -> R,
) -> R {
    with_ctx_in(ed, crate::doc_lang::doc_lang_in(&ed.model, crate::flag_lang(ru)), index, paper, refs, f)
}

/// Same, the sheet words in any UI language.
fn with_ctx_in<R>(
    ed: &Editor,
    lang: Lang,
    index: Option<(usize, usize)>,
    paper: Option<(&str, bool)>,
    refs: Option<&io::SheetRefs>,
    f: impl FnOnce(&Ctx) -> R,
) -> R {
    crate::modal_run::refresh_filters(ed);
    let sched = |k: &str| printed_table_in(ed, k, crate::doc_lang::of_sheet(lang));
    let text = |k: &str| msg_in(crate::doc_lang::of_sheet(lang), k, &[]);
    let ctx = Ctx {
        units: lu(ed.tool.units),
        schedules: &sched,
        index,
        paper,
        text: &text,
        refs,
    };
    f(&ctx)
}

/// `f` with the sheet words and schedules of the project's document language.
pub(crate) fn with_doc_ctx<R>(ed: &Editor, f: impl FnOnce(&Ctx) -> R) -> R {
    with_ctx_in(ed, doc_lang(&ed.model), None, None, None, f)
}

/// Every table a sheet can carry: its key and its name in the document language.
pub(crate) fn table_items(ed: &Editor) -> Vec<(String, String)> {
    let named = |k: String| {
        let own = with_doc_ctx(ed, |c| io::document_title(&ed.model, &k, c.text));
        let t = own.unwrap_or_else(|| item_title(ed, &k, false));
        (k, t)
    };
    place_items(ed, false)
        .into_iter()
        .filter_map(|(p, ..)| match p {
            Payload::Schedule(k) => Some(named(k)),
            Payload::View(..) | Payload::Dependent(..) => None,
        })
        .collect()
}

/// Where a line of `w` px gets round ends, as the PDF prints it: lines that meet then leave no
/// notch. Cut lines end square, and a hair line shows none.
fn end_caps(pts: &[Pos2], closed: bool, w: f32, layer: usize) -> Vec<Pos2> {
    if closed || w < 1.5 || ddc_io::sheets::LAYERS.get(layer) == Some(&"Cut") {
        return vec![];
    }
    pts.first().into_iter().chain(pts.last()).copied().collect()
}

#[cfg(test)]
mod end_cap_tests {
    use super::*;

    #[test]
    fn a_heavy_edge_line_has_round_ends_and_a_cut_line_none() {
        let pts = [Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0)];
        let layer = |n: &str| ddc_io::sheets::LAYERS.iter().position(|l| *l == n).unwrap();
        assert_eq!(end_caps(&pts, false, 3.0, layer("Projection")), pts.to_vec());
        assert!(end_caps(&pts, false, 3.0, layer("Cut")).is_empty());
        assert!(end_caps(&pts, false, 1.0, layer("Projection")).is_empty());
        assert!(end_caps(&pts, true, 3.0, layer("Projection")).is_empty());
    }
}

/// Sheet `id` composed as the canvas draws it, in the project's document language.
pub fn compose_doc(ed: &Editor, id: i64) -> Result<Composed, String> {
    with_ctx_in(ed, doc_lang(&ed.model), None, None, None, |ctx| io::compose_sheet(&ed.model, id, ctx)).map_err(|e| e.0)
}

/// The drawing set checks of `ids` (numbered in that order) on the sheets as the canvas draws them.
pub fn check_doc_set(ed: &Editor, ids: &[i64]) -> Result<io::DsetReport, String> {
    with_ctx_in(ed, doc_lang(&ed.model), None, None, None, |ctx| io::check_set(&ed.model, ids, ctx)).map_err(|e| e.0)
}

/// Sheets `ids` as one PDF, as the print window writes them.
pub fn doc_pdf(ed: &Editor, ids: &[i64]) -> Result<Vec<u8>, String> {
    with_ctx_in(ed, doc_lang(&ed.model), None, None, None, |ctx| io::export_sheets_pdf(&ed.model, ids, ctx)).map_err(|e| e.0)
}

fn composed(st: &mut Sheets, ed: &Editor, id: i64) -> Result<Rc<Composed>, String> {
    let key = st.track.key(ed, id);
    let lang = doc_lang(&ed.model);
    if let Some((s, r, u, l, c)) = &st.cache {
        if *s == id && *r == key && *u == ed.tool.units && *l == lang {
            return Ok(c.clone());
        }
    }
    st.layouts += 1;
    let (c, linked) = schedule::linked::live(|| {
        with_ctx_in(ed, lang, None, None, None, |ctx| io::compose_sheet(&ed.model, id, ctx))
    });
    let c = Rc::new(c.map_err(|e| e.0)?);
    if linked {
        // the rows of linked models change without an edit of this one
        return Ok(c);
    }
    st.cache = Some((id, key, ed.tool.units, lang, c.clone()));
    Ok(c)
}

/// The running build of the canvas picture for the status bar.
pub(crate) fn canvas_job() -> Option<crate::jobs::JobView> {
    let elapsed = with(|st| st.bg.running())?;
    Some(crate::jobs::JobView {
        title: "job.title.view",
        stage: "job.stage.kernel",
        stages: &["job.stage.kernel"],
        indeterminate: true,
        elapsed,
        cancellable: true,
        ..Default::default()
    })
}

pub(crate) fn canvas_stop() {
    with(|st| st.bg.stop(crate::tr("job.cancelled", &[])));
}

/// The canvas picture: a new sheet is composed in place, a new revision of the shown sheet and
/// any sheet of a large model on a worker over a copy of the model while the last finished
/// picture stays on screen. None: the first picture is still being made.
fn composed_live(
    st: &mut Sheets,
    ed: &Editor,
    id: i64,
    repaint: &egui::Context,
) -> Result<Option<Arc<Composed>>, String> {
    let lang = doc_lang(&ed.model);
    // taken before the tables are made: what arrives meanwhile is another key
    let mark = st.seen.mark(ed);
    let mut key = (id, st.track.key(ed, id), ed.tool.units, lang, (st.linked == Some(id)).then(|| mark.clone()));
    st.bg.poll();
    let same_sheet = st.bg.shown().is_some_and(|s| s.key.0 == id && s.key.2 == key.2 && s.key.3 == lang);
    if !same_sheet && !(ed.bg && ed.large_model()) {
        st.layouts += 1;
        let (c, linked) = schedule::linked::live(|| {
            with_ctx_in(ed, lang, None, None, None, |ctx| io::compose_sheet(&ed.model, id, ctx))
        });
        st.linked = linked.then_some(id);
        key.4 = linked.then_some(mark);
        return Ok(Some(st.bg.put(key, c.map_err(|e| e.0)?)));
    }
    if st.bg.wanted() != Some(&key) {
        st.layouts += 1;
        let copy = ed.model.worker_copy().map_err(|e| e.to_string())?;
        // schedules need the editor: their tables are made here, the drawing on the worker
        let (tables, linked) = schedule::linked::live(|| sheet_tables(ed, &[id], lang));
        st.linked = linked.then_some(id);
        key.4 = linked.then_some(mark);
        let units = lu(ed.tool.units);
        let ctx = repaint.clone();
        st.bg.request(key, move |_stop| {
            let sched = |k: &str| tables.get(&ddc_io::words::sheet_table_key(k)).cloned();
            let text = |k: &str| msg_in(crate::doc_lang::of_sheet(lang), k, &[]);
            let c = Ctx {
                units,
                schedules: &sched,
                index: None,
                paper: None,
                text: &text,
                refs: None,
            };
            let m = copy.open().map_err(|e| e.to_string())?;
            let r = io::compose_sheet(&m, id, &c).map_err(|e| e.0);
            ctx.request_repaint();
            r
        });
        // a small sheet lands within the frame; a large one shows the last picture meanwhile
        let budget = if cfg!(test) { None } else { Some(std::time::Duration::from_millis(8)) };
        st.bg.wait_for(budget);
    }
    let shown = st.bg.shown().filter(|s| s.key.0 == id && s.key.2 == ed.tool.units && s.key.3 == lang);
    match (shown, &st.bg.error) {
        (Some(s), _) => Ok(Some(s.value.clone())),
        (None, Some(e)) => Err(e.clone()),
        (None, None) => Ok(None),
    }
}

fn op(
    ed: &mut Editor,
    f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> Result<(), String> {
    op_in(ed, false, f)
}

/// Like [`op`], the refusal text in the UI language.
fn op_in(
    ed: &mut Editor,
    ru: bool,
    f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static,
) -> Result<(), String> {
    ed.run_op(OpFn(Arc::new(f))).map_err(|e| err_text(ru, &e))
}

/// User text of a model error: sheet refusals come from `sheets.err.*`, never with row ids.
pub(crate) fn err_text(ru: bool, e: &ddc_model::Error) -> String {
    let ddc_model::Error::Sheet(s) = e else {
        return e.to_string();
    };
    let mut args: Vec<(&str, String)> = s.args();
    if let Some(k) = s.what_key() {
        args.push(("what", msg(ru, k, &[])));
    }
    let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    msg(ru, s.key(), &args)
}

/// The word a sheet copy's name ends with; the assistant's `create_views` uses the same.
pub(crate) fn dup_copy_word(ru: bool) -> String {
    msg(ru, "sheets.dup.copy", &[])
}

/// Sheet copy as one undo step; returns the new sheet id.
fn dup_op(ed: &mut Editor, ru: bool, src: i64, with_views: bool) -> Result<i64, String> {
    let out = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let o = out.clone();
    let copy = dup_copy_word(ru);
    op_in(ed, ru, move |m| {
        o.store(
            m.duplicate_sheet(src, with_views, &copy)?,
            std::sync::atomic::Ordering::SeqCst,
        );
        Ok(())
    })?;
    Ok(out.load(std::sync::atomic::Ordering::SeqCst))
}

/// Paper of sheet `id` in mm, for an offscreen picture of it.
pub(crate) fn paper_mm(ed: &Editor, id: i64) -> (f64, f64) {
    paper_of(ed, id)
}

/// The whole sheet is shown on the next frame.
pub fn refit() {
    with(|s| s.cam = None);
}

/// When the view of the open sheet was left last, if there is one to go back to.
pub(crate) fn left_at() -> Option<f64> {
    with(|s| s.trails.left(s.cam.filter(|c| s.active == Some(c.0))?.0))
}

/// Back to the view of the open sheet before this one.
pub(crate) fn back() {
    with(|s| {
        let Some((id, cen, k)) = s.cam else { return };
        if let Some((c, k)) = s.trails.back(id, (ddc_geom::v2(cen[0], cen[1]), f64::from(k))) {
            s.cam = Some((id, [c.x, c.y], k as f32));
        }
    });
}

pub(crate) fn forget_trails() {
    with(|s| s.trails = Default::default());
}

/// Points per millimetre of the open sheet, once it is drawn.
#[cfg(test)]
pub(crate) fn zoom_now() -> Option<f32> {
    with(|s| s.cam.map(|c| c.2))
}

/// Closes the sheet canvas and forgets its camera, after an offscreen picture.
pub(crate) fn release() {
    with(|s| s.cam = None);
    deactivate();
}

fn paper_of(ed: &Editor, id: i64) -> (f64, f64) {
    ed.model
        .sheet(id)
        .ok()
        .and_then(|s| io::paper_size(&s.paper, s.landscape).ok())
        .unwrap_or((420.0, 297.0))
}

/// Centre of the sheet field above the title block.
fn free_center(w: f64, h: f64) -> (f64, f64) {
    (w * 0.42, h * 0.58)
}

/// The crop that keeps a new viewport on the building where site elements stretch its view.
fn framing(ed: &Editor, sheet: &SheetDef, v: &ViewportDef) -> Option<[f64; 4]> {
    with_doc_ctx(ed, |ctx| io::building_crop(&ed.model, sheet, v, ctx)).ok().flatten()
}

/// The scale chosen for the plan, section or elevation itself: it comes onto the sheet with the view.
pub(crate) fn own_scale(m: &ddc_model::Model, view: ViewRef) -> Option<f64> {
    let v = match view {
        ViewRef::Plan { level, .. } => ddc_model::AnnoView::Plan(level),
        ViewRef::View(id) => ddc_model::AnnoView::Section(id),
        ViewRef::View3d(_) => return None,
    };
    m.own_scale(v).ok().flatten()
}

/// Largest standard scale at which the view fits the sheet field.
pub fn auto_scale(ed: &Editor, view: ViewRef, paper: (f64, f64)) -> f64 {
    let v = ViewportDef {
        sheet: 0,
        view,
        scale: 100.0,
        center: (0.0, 0.0),
        crop: None,
        title: String::new(),
    };
    let Ok(d) = io::view_drawing(&ed.model, &v) else {
        return 100.0;
    };
    let e = framing(ed, &SheetDef::new("", ""), &v).unwrap_or_else(|| io::extent(&d));
    fit_scale(e, paper)
}

/// Largest standard scale at which the box `e` fits the sheet field.
fn fit_scale(e: [f64; 4], paper: (f64, f64)) -> f64 {
    let (w, h) = ((e[2] - e[0]) * 1000.0, (e[3] - e[1]) * 1000.0);
    let (aw, ah) = (paper.0 * 0.62, paper.1 * 0.58);
    SCALES
        .into_iter()
        .filter(|s| *s >= 20.0)
        .find(|s| w / s <= aw && h / s <= ah)
        .unwrap_or(1000.0)
}

/// Place a view/schedule on a sheet at point `at` (mm); `scale` 0 means auto-fit.
pub fn place(
    ed: &mut Editor,
    sheet: i64,
    p: &Payload,
    at: (f64, f64),
    scale: f64,
) -> Result<(), String> {
    match p {
        Payload::View(view, title) => {
            let scale = if scale > 0.0 {
                scale
            } else {
                own_scale(&ed.model, *view).unwrap_or_else(|| auto_scale(ed, *view, paper_of(ed, sheet)))
            };
            let mut v = ViewportDef {
                sheet,
                view: *view,
                scale,
                center: at,
                crop: None,
                title: title.clone(),
            };
            v.crop = ed.model.sheet(sheet).ok().and_then(|s| framing(ed, &s, &v));
            op(ed, move |m| m.add_viewport(&v).map(|_| ()))
        }
        Payload::Dependent(id, title) => {
            let id = *id;
            let d = ed.model.dependent_view(id).map_err(|e| e.to_string())?;
            let view = ViewRef::Plan { level: d.level, cut: DEFAULT_CUT };
            let scale = match scale > 0.0 {
                true => scale,
                false => own_scale(&ed.model, view).unwrap_or_else(|| fit_scale(d.crop, paper_of(ed, sheet))),
            };
            let v = ViewportDef { sheet, view, scale, center: at, crop: Some(d.crop), title: title.clone() };
            op(ed, move |m| m.add_dependent_viewport(id, &v).map(|_| ()))
        }
        Payload::Schedule(key) if schedule::views::is_key(key) => {
            // a view without a number gets one with its placement: one undo step
            let Some((key, defs)) = schedule::views::place_key(ed, key) else {
                return Err(crate::tr("schv.gone", &[]));
            };
            let s = SchedulePlace {
                sheet,
                schedule: key,
                pos: at,
            };
            op(ed, move |m| {
                if let Some(t) = &defs {
                    m.set_schedule_defs(t)?;
                }
                m.add_schedule_place(&s).map(|_| ())
            })
        }
        Payload::Schedule(key) => {
            let s = SchedulePlace {
                sheet,
                schedule: key.clone(),
                pos: at,
            };
            op(ed, move |m| m.add_schedule_place(&s).map(|_| ()))
        }
    }
}

/// The title under a view, mm.
const TITLE_H: f64 = 14.0;
/// The room left between what is placed by itself, mm.
const GAP: f64 = 6.0;

/// The title block's corner of a sheet of `paper`.
fn stamp_box(paper: (f64, f64)) -> [f64; 4] {
    [paper.0 - 190.0, 0.0, 190.0, 65.0]
}

/// What `placed` keeps busy on a sheet of `paper`: the views with their titles, the tables and the
/// title block.
fn taken(paper: (f64, f64), placed: &[io::Placed]) -> Vec<[f64; 4]> {
    let mut v: Vec<[f64; 4]> = placed
        .iter()
        .map(|p| {
            let below = if matches!(p.kind, PlacedKind::Viewport(_)) { TITLE_H } else { 0.0 };
            [p.rect[0] - GAP, p.rect[1] - below - GAP, p.rect[2] + 2.0 * GAP, p.rect[3] + below + 2.0 * GAP]
        })
        .collect();
    v.push(stamp_box(paper));
    v
}

/// The box of the size of `want` nearest to it on the paper that covers nothing in `busy`.
fn free_box(paper: (f64, f64), busy: &[[f64; 4]], want: [f64; 4]) -> Option<[f64; 4]> {
    let [wx, wy, w, h] = want;
    let over = |x: f64, y: f64| busy.iter().any(|b| x < b[0] + b[2] && b[0] < x + w && y < b[1] + b[3] && b[1] < y + h);
    let inside = wx >= 0.0 && wy >= 0.0 && wx + w <= paper.0 && wy + h <= paper.1;
    if inside && !over(wx, wy) {
        return Some(want);
    }
    const STEP: f64 = 5.0;
    let mut best: Option<(f64, [f64; 4])> = None;
    for j in 0.. {
        let y = 10.0 + f64::from(j) * STEP;
        if y + h > paper.1 - 10.0 {
            break;
        }
        for i in 0.. {
            let x = 20.0 + f64::from(i) * STEP;
            if x + w > paper.0 - 10.0 {
                break;
            }
            let d = (x - wx).hypot(y - wy);
            if best.is_none_or(|b| d < b.0) && !over(x, y) {
                best = Some((d, [x, y, w, h]));
            }
        }
    }
    best.map(|b| b.1)
}

/// Where `want` goes: the free place nearest to it; on a full sheet, inside the paper and clear of
/// the title block where it can be, stepped by `over` so that what is below still shows (true).
fn room_for(paper: (f64, f64), busy: &[[f64; 4]], want: [f64; 4], over: usize) -> ([f64; 4], bool) {
    if let Some(b) = free_box(paper, busy, want) {
        return (b, false);
    }
    let step = 10.0 * (over % 8) as f64;
    let [x, y, w, h] = [want[0] + step, want[1] - step, want[2], want[3]];
    let b = free_box(paper, &[stamp_box(paper)], [x, y, w, h]).unwrap_or_else(|| {
        // larger than the paper: its left and top edges stay on it
        let y = if h > paper.1 { paper.1 - h } else { y.clamp(0.0, paper.1 - h) };
        [x.clamp(0.0, (paper.0 - w).max(0.0)), y, w, h]
    });
    (b, true)
}

/// Whether `b` leaves the paper or covers anything in `busy`.
fn clashes(paper: (f64, f64), busy: &[[f64; 4]], b: [f64; 4]) -> bool {
    free_box(paper, busy, b) != Some(b)
}

/// The boxes sheet `id` draws after `change`, each against the point its view or table is placed
/// by, a view with its title; the change is taken back.
fn measured(
    ed: &mut Editor,
    id: i64,
    change: impl FnOnce(&mut Editor) -> Result<(), String>,
) -> Result<Vec<(PlacedKind, [f64; 4])>, String> {
    let told = (ed.status.clone(), ed.status_sev.clone(), ed.status_cmd, ed.status_entry);
    change(ed)?;
    let boxes = compose_doc(ed, id).map(|c| {
        let tables = ed.model.schedule_places(id).unwrap_or_default();
        let each = c.placed.iter().filter_map(|p| {
            let (at, below) = match p.kind {
                PlacedKind::Viewport(v) => (c.centre_of(v, &ed.model.viewport(v).ok()?), TITLE_H),
                PlacedKind::Schedule(t) => (tables.iter().find(|x| x.0 == t)?.1.pos, 0.0),
                PlacedKind::Legend(_) => return None,
            };
            Some((p.kind, [p.rect[0] - at.0, p.rect[1] - below - at.1, p.rect[2], p.rect[3] + below]))
        });
        each.collect()
    });
    let steps = ed.undo_len();
    // a half drawn line or pick is let go first, as Ctrl+Z does
    for _ in 0..8 {
        if ed.drop_last_step() || ed.undo_len() < steps {
            break;
        }
    }
    (ed.status, ed.status_sev, ed.status_cmd, ed.status_entry) = told;
    boxes
}

fn say_overlap(ed: &mut Editor, sheet: i64) {
    let number = ed.model.sheet(sheet).map(|s| s.number).unwrap_or_default();
    ed.say(Severity::Warning, crate::tr("sheets.overlap", &[("number", &number)]));
}

/// Places a view or table chosen without a point: in the middle of the field, or else in the
/// nearest free room beside what is there.
fn place_free(st: &mut Sheets, ed: &mut Editor, sheet: i64, p: &Payload, scale: f64) -> Result<(), String> {
    let paper = paper_of(ed, sheet);
    let mut at = free_center(paper.0, paper.1);
    let placed = composed(st, ed, sheet).map(|c| c.placed.clone()).unwrap_or_default();
    let mut over = false;
    if !placed.is_empty() {
        // as the sheet draws it; a table is measured from the top left, where it is cut least
        let probe = match p {
            Payload::Schedule(_) => (20.0, paper.1 - 10.0),
            _ => at,
        };
        let own = |ed: &mut Editor, at: (f64, f64)| -> Result<Option<[f64; 4]>, String> {
            let drawn = measured(ed, sheet, |ed| place(ed, sheet, p, at, scale))?;
            Ok(drawn.into_iter().find(|d| !placed.iter().any(|o| o.kind == d.0)).map(|d| d.1))
        };
        if let Some(mut r) = own(ed, probe)? {
            let busy = taken(paper, &placed);
            let mut want = [at.0 + r[0], at.1 + r[1], r[2], r[3]];
            for _ in 0..3 {
                let (b, full) = room_for(paper, &busy, want, placed.len());
                at = (b[0] - r[0], b[1] - r[1]);
                over = full;
                // a table lower down is cut shorter and so wider: measured where it lands
                let Some(real) = own(ed, at)? else { break };
                r = real;
                want = [at.0 + r[0], at.1 + r[1], r[2], r[3]];
                over = full || clashes(paper, &busy, want);
                if full || !over {
                    break;
                }
            }
        }
    }
    place(ed, sheet, p, at, scale)?;
    if over {
        say_overlap(ed, sheet);
    }
    Ok(())
}

/// The box table `key` would be drawn in with its corner at `at`, mm; its rows are read once.
fn table_box(st: &mut Sheets, ed: &Editor, sheet: i64, key: &str, at: [f64; 2]) -> Option<[f64; 4]> {
    let def = ed.model.sheet(sheet).ok()?;
    let of = (sheet, ed.revision, key.to_string());
    let table = match &st.drag_table {
        Some((o, t)) if *o == of => t.clone(),
        _ => {
            let t = Rc::new(with_doc_ctx(ed, |c| io::table_on(&ed.model, &def, key, c)));
            st.drag_table = Some((of, t.clone()));
            t
        }
    };
    with_doc_ctx(ed, |c| io::drawn_box(&ed.model, &def, table.as_ref().as_ref(), key, at, c))
}

/// Levels with elements that no sheet shows in plan, in a project that has plans on sheets.
pub(super) fn levels_off_sheets(ed: &Editor) -> Vec<String> {
    let mut shown: Vec<i64> = vec![];
    for (id, def) in ed.model.sheets().unwrap_or_default() {
        // one plan of a drawing set may stand for several typical floors
        let typical: Vec<i64> = def
            .fields
            .get(ddc_model::DSET_LEVELS)
            .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect())
            .unwrap_or_default();
        for (_, v) in ed.model.viewports(id).unwrap_or_default() {
            if let ViewRef::Plan { level, .. } = v.view {
                shown.push(level);
                if typical.contains(&level) {
                    shown.extend(&typical);
                }
            }
        }
    }
    if shown.is_empty() {
        return vec![];
    }
    let empty = |id: i64| !ed.model.level_has_elements(id).unwrap_or(false) || !ed.model.level_is_storey(id).unwrap_or(false);
    let all = ed.model.level_list().unwrap_or_default();
    all.into_iter().filter(|l| !shown.contains(&l.0) && !empty(l.0)).map(|l| l.1).collect()
}

/// Sheets a view or table on sheet `from` can be carried to.
fn other_sheets(ed: &Editor, from: i64) -> Vec<(i64, String)> {
    let all = ed.model.sheets().unwrap_or_default();
    all.into_iter().filter(|s| s.0 != from).map(|(id, d)| (id, format!("{}  {}", d.number, d.name))).collect()
}

/// The "Move to sheet" block of a context menu; the sheet chosen.
fn move_menu(ui: &mut egui::Ui, th: &Theme, ru: bool, sheets: &[(i64, String)]) -> Option<i64> {
    let mut to = None;
    ui.label(RichText::new(msg(ru, "sheets.move.to", &[])).color(th.c("text.secondary")));
    egui::ScrollArea::vertical().max_height(LIST_H).show(ui, |ui| {
        for (id, name) in sheets {
            let icon = crate::ctx_menu::verb_icon("open");
            if menu_item_icon(ui, th, icon, name, "", MenuTone::Normal, true).clicked() {
                to = Some(*id);
                ui.close();
            }
        }
    });
    to
}

/// Carries views and tables of sheet `from` to sheet `to` in one undo step and shows them there.
/// Each keeps its place on the paper if that is free.
fn move_to_sheet(st: &mut Sheets, ed: &mut Editor, ru: bool, from: i64, items: &[PlacedKind], to: i64) {
    let Ok(src) = composed(st, ed, from) else { return };
    let paper = paper_of(ed, to);
    let there = composed(st, ed, to).map(|c| c.placed.clone()).unwrap_or_default();
    let tables_of = ed.model.schedule_places(from).unwrap_or_default();
    let (mut views, mut tables, mut old) = (vec![], vec![], vec![]);
    for kind in items {
        match kind {
            PlacedKind::Viewport(v) => match ed.model.viewport(*v) {
                Ok(d) if d.sheet == from => {
                    views.push((*v, free_center(paper.0, paper.1)));
                    old.push((*kind, src.centre_of(*v, &d)));
                }
                _ => continue,
            },
            PlacedKind::Schedule(s) => match tables_of.iter().find(|x| x.0 == *s) {
                Some(x) => {
                    tables.push((*s, (20.0, paper.1 - 10.0)));
                    old.push((*kind, x.1.pos));
                }
                None => continue,
            },
            PlacedKind::Legend(_) => continue,
        }
    }
    if old.is_empty() {
        return;
    }
    // sizes as the other sheet draws them: a long table is cut differently on smaller paper
    // and lower down, so what is chosen is measured again where it lands
    let measure = |ed: &mut Editor, v: &[(i64, (f64, f64))], t: &[(i64, (f64, f64))]| {
        let (v, t) = (v.to_vec(), t.to_vec());
        measured(ed, to, |ed| op_in(ed, ru, move |m| m.move_to_sheet(to, &v, &t)))
    };
    let mut drawn = match measure(ed, &views, &tables) {
        Ok(d) => d,
        Err(e) => {
            ed.say(Severity::Error, e);
            return;
        }
    };
    let mut over = false;
    for _ in 0..3 {
        let mut busy = taken(paper, &there);
        let mut full = false;
        for (kind, at) in &old {
            let Some((_, r)) = drawn.iter().find(|d| d.0 == *kind) else { continue };
            let want = [at.0 + r[0], at.1 + r[1], r[2], r[3]];
            let (b, none) = room_for(paper, &busy, want, busy.len() - 1);
            busy.push(b);
            full |= none;
            let at = (b[0] - r[0], b[1] - r[1]);
            match kind {
                PlacedKind::Viewport(v) => views.iter_mut().filter(|x| x.0 == *v).for_each(|x| x.1 = at),
                PlacedKind::Schedule(s) => tables.iter_mut().filter(|x| x.0 == *s).for_each(|x| x.1 = at),
                PlacedKind::Legend(_) => {}
            }
        }
        let Ok(real) = measure(ed, &views, &tables) else { break };
        let mut seen = taken(paper, &there);
        let mut clash = false;
        for (kind, _) in &old {
            let at = match kind {
                PlacedKind::Viewport(v) => views.iter().find(|x| x.0 == *v).map(|x| x.1),
                PlacedKind::Schedule(s) => tables.iter().find(|x| x.0 == *s).map(|x| x.1),
                PlacedKind::Legend(_) => None,
            };
            let (Some(at), Some((_, r))) = (at, real.iter().find(|d| d.0 == *kind)) else { continue };
            let b = [at.0 + r[0], at.1 + r[1], r[2], r[3]];
            clash |= clashes(paper, &seen, b);
            seen.push(b);
        }
        over = full || clash;
        if full || !clash {
            break;
        }
        drawn = real;
    }
    let moved: Vec<PlacedKind> = old.iter().map(|x| x.0).collect();
    if let Err(e) = op_in(ed, ru, move |m| m.move_to_sheet(to, &views, &tables)) {
        ed.say(Severity::Error, e);
        return;
    }
    open_sheet(st, to);
    st.sel = moved;
    let number = ed.model.sheet(to).map(|s| s.number).unwrap_or_default();
    ed.say(Severity::Info, msg(ru, "sheets.move.done", &[("number", &number)]));
    if over {
        say_overlap(ed, to);
    }
}

/// Beyond edge snapping: a dragged view lines up with another view of the same scale by
/// the model itself (plans in both directions, sections and elevations by height).
fn model_snap(
    placed: &[io::Placed],
    vps: &[(i64, ViewportDef)],
    items: &[PlacedKind],
    raw: [f64; 2],
    tol: f64,
    (mut out, mut guides): ([f64; 2], Vec<(bool, f64)>),
) -> ([f64; 2], Vec<(bool, f64)>) {
    let plan = |kind: PlacedKind| match kind {
        PlacedKind::Viewport(v) => vps.iter().find(|x| x.0 == v).and_then(|x| match x.1.view {
            ViewRef::Plan { .. } => Some(true),
            ViewRef::View(_) => Some(false),
            ViewRef::View3d(_) => None,
        }),
        _ => None,
    };
    let Some(m) = placed.iter().find(|p| items.first() == Some(&p.kind)) else {
        return (out, guides);
    };
    let Some(of_plan) = plan(m.kind) else { return (out, guides) };
    // where the model's zero stands on the paper
    let zero = |p: &io::Placed, ax: usize| p.rect[ax] + p.rect[ax + 2] / 2.0 - p.model_c[ax] * 1000.0 / p.scale;
    for ax in usize::from(!of_plan)..2 {
        let best = placed
            .iter()
            .filter(|p| !items.contains(&p.kind) && plan(p.kind) == Some(of_plan) && p.scale == m.scale)
            .map(|p| (zero(p, ax) - zero(m, ax) - raw[ax], p.rect[ax] + p.rect[ax + 2] / 2.0))
            .filter(|(e, _)| e.abs() <= tol)
            .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
        if let Some((e, line)) = best {
            out[ax] = raw[ax] + e;
            guides.retain(|g| g.0 != (ax == 0));
            guides.push((ax == 0, line));
        }
    }
    (out, guides)
}

/// Everything that can be placed: level plans, sections/elevations, schedules.
/// What the group header counts: drawing views only, not schedules, sheet lists or legends.
pub fn placeable_view_count(items: &[(Payload, String, String)]) -> usize {
    items.iter().filter(|i| matches!(i.0, Payload::View(..) | Payload::Dependent(..))).count()
}

pub fn place_items(ed: &Editor, ru: bool) -> Vec<(Payload, String, String)> {
    let mut out = vec![];
    let sheets = ed.model.sheets().unwrap_or_default();
    let numbers = |p: Vec<(i64, i64)>| -> String {
        p.iter()
            .filter_map(|(_, s)| {
                sheets
                    .iter()
                    .find(|x| x.0 == *s)
                    .map(|x| x.1.number.clone())
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let on = |v: ViewRef| numbers(ed.model.placements(v).unwrap_or_default());
    for (id, name, _) in ed.levels() {
        let v = ViewRef::Plan {
            level: id,
            cut: DEFAULT_CUT,
        };
        let label = format!("{} · {name}", tr(ru, "shv.plan"));
        out.push((Payload::View(v, label.clone()), label, on(v)));
        for d in ed.model.dependent_views(Some(id)).unwrap_or_default() {
            let at = numbers(ed.model.dependent_placements(d.id).unwrap_or_default());
            out.push((Payload::Dependent(d.id, d.name.clone()), d.name, at));
        }
    }
    for (id, spec) in &ed.views {
        let v = ViewRef::View(*id);
        let label = crate::editor::sec::display_name(spec);
        out.push((Payload::View(v, label.clone()), label, on(v)));
    }
    for (id, spec) in ed.model.view3ds().unwrap_or_default() {
        let v = ViewRef::View3d(id);
        let label = format!("{} · {}", tr(ru, "v3d.views"), spec.name);
        out.push((Payload::View(v, label.clone()), label, on(v)));
    }
    // the project's schedule views first: they are what a sheet usually carries
    for d in schedule::views::list(ed) {
        let key = schedule::views::key(&d);
        out.push((Payload::Schedule(key), d.name.clone(), String::new()));
    }
    for c in Cat::ALL {
        let label = format!("{}: {}", tr(ru, "shv.schedule"), c.title_in(crate::flag_lang(ru)));
        // a schedule placed now lists the whole building
        let key = schedule::scoped_key(c, &schedule_key(c), &schedule::Scope::Building);
        out.push((Payload::Schedule(key), label, String::new()));
    }
    let keys = std::iter::once(io::SHEET_LIST.to_string())
        .chain(
            ed.model
                .sheet_sets()
                .unwrap_or_default()
                .into_iter()
                .map(|s| format!("{}:{}", io::SHEET_LIST, s.0)),
        )
        .chain(io::LEGENDS.iter().map(|k| k.to_string()))
        .chain(std::iter::once(io::AREA_PLAN.to_string()))
        .chain(io::scheme_tables(&ed.model).into_iter().map(|t| t.0))
        .chain(io::SET_BLOCKS.iter().map(|k| k.to_string()))
        .chain(std::iter::once(io::OPENING_TYPES.to_string()))
        .chain(io::documents(&ed.model).unwrap_or_default());
    for key in keys {
        let label = item_title(ed, &key, ru);
        out.push((Payload::Schedule(key), label, String::new()));
    }
    out
}

/// Name of a placeable table: schedule, sheet list or legend.
pub fn item_title(ed: &Editor, key: &str, ru: bool) -> String {
    // the part of a schedule on this sheet and its total row do not change what it is
    let key = io::page_key(key).0;
    let key = key.strip_suffix(io::TOTAL_KEY).unwrap_or(key);
    if schedule::views::is_key(key) {
        return schedule::views::title(ed, key)
            .unwrap_or_else(|| msg(ru, "schv.missing", &[]));
    }
    let (base, scope) = schedule::split_scope(key);
    if let Some(c) = Cat::ALL.into_iter().find(|c| schedule_key(*c) == base) {
        let scope = scope.unwrap_or_else(|| schedule::Scope::placed(ed, c));
        return scoped_title(ed, c, &scope, crate::flag_lang(ru));
    }
    let list = msg(ru, "sheets.item.sheet_list", &[]);
    if key == io::SHEET_LIST {
        return list;
    }
    if let Some(id) = key
        .strip_prefix("sheet_list:")
        .and_then(|x| x.parse::<i64>().ok())
    {
        let sets = ed.model.sheet_sets().unwrap_or_default();
        return match sets.iter().find(|s| s.0 == id) {
            Some(s) => format!("{list}: {}", s.1),
            None => list,
        };
    }
    if let Some((_, name)) = io::scheme_tables(&ed.model).into_iter().find(|t| t.0 == key) {
        return format!("{}: {name}", msg(ru, "area_scheme.title", &[]));
    }
    match key {
        io::LEGEND_MATERIALS => msg(ru, "sheets.item.legend_materials", &[]),
        io::LEGEND_WALL_TYPES => msg(ru, "sheets.item.legend_wall_types", &[]),
        io::LEGEND_LINES => msg(ru, "sheets.item.legend_lines", &[]),
        io::AREA_PLAN => msg(ru, "area_plan.title", &[]),
        io::OPENING_TYPES => msg(ru, "dset.sheet.openings", &[]),
        k if io::SET_BLOCKS.contains(&k) => msg(ru, &format!("dset.{k}.title"), &[]),
        _ => io::document_title(&ed.model, key, &|k| msg(ru, k, &[])).unwrap_or_else(|| key.to_string()),
    }
}

/// "View number/sheet" reference for a plan mark; None if the view is not placed.
pub fn xref_label(ed: &Editor, view: i64) -> Option<String> {
    with(|st| {
        let key = ed.cache_key();
        if st.refs.as_ref().is_none_or(|r| r.0 != key) {
            let v = ed.model.view_placements().unwrap_or_default();
            st.refs = Some((key, v));
        }
        let (_, refs) = st.refs.as_ref()?;
        let p = io::view_reference(refs, view)?;
        Some(format!("{}/{}", p.detail, p.sheet_number))
    })
}

fn layer_color(t: &Tokens, layer: usize) -> Color32 {
    match io::LAYERS.get(layer).copied().unwrap_or("") {
        // hatching is a light hairline under the cut outline, as on paper
        "Hatch" => t.text_dim.gamma_multiply(0.5),
        "Grid" | "Levels" | "Dims" => t.text_dim,
        "Projection" | "Unbuilt" => t.projected,
        "Beyond" => t.beyond,
        _ => t.cut,
    }
}

/// The active sheet canvas over the whole view area.
pub fn show(ui: &mut egui::Ui, ed: &mut Editor, t: &Tokens, ru: bool) {
    with(|st| canvas(ui, ed, t, ru, st));
}

fn canvas(ui: &mut egui::Ui, ed: &mut Editor, t: &Tokens, ru: bool, st: &mut Sheets) {
    let Some(id) = st.active else { return };
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), crate::shell::pane_focus::CANVAS);
    crate::shell::pane_focus::land_canvas(ui, &resp);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.viewport);
    let Ok(def) = ed.model.sheet(id) else {
        st.active = None;
        return;
    };
    let c = match composed_live(st, ed, id, ui.ctx()) {
        Ok(Some(c)) => c,
        Ok(None) => {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                let th = ddc_ui::theme::of(ui.ctx());
                ddc_ui::widgets::loading_state(ui, &th, &crate::tr("job.title.view", &[]));
            });
            return;
        }
        Err(e) => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                e,
                egui::FontId::proportional(ddc_ui::theme::type_size::TITLE),
                t.text_dim,
            );
            return;
        }
    };
    let d = &c.drawing;
    let (pw, ph) = (d.width, d.height);
    const BAR: f32 = 40.0;
    let fit = || {
        let k = ((rect.width() - 48.0) / pw as f32).min((rect.height() - BAR - 40.0) / ph as f32);
        let k = k.max(0.05);
        // field under the panel: the sheet centre sits slightly below the middle of the area
        let cy = ph / 2.0 + (BAR / 2.0 / k) as f64;
        (id, [pw / 2.0, cy], k)
    };
    if st.cam.is_none_or(|c| c.0 != id) {
        st.cam = Some(fit());
    }
    let (_, mut cen, mut k) = st.cam.unwrap_or_else(fit);
    if let Some((c, s)) = st.trails.frame(ui, &resp, id, (ddc_geom::v2(cen[0], cen[1]), f64::from(k))) {
        (cen, k) = ([c.x, c.y], s as f32);
    }
    // wheel zooms to the cursor, middle button pans
    // the left drag on empty paper pans in the classic scheme only, as in the other 2D views
    let old_left = st.pan && resp.dragged_by(egui::PointerButton::Primary);
    let nav = crate::nav_cursor::nav_2d(&resp, ui, old_left, crate::nav_cursor::scroll_zoom(0.0025));
    let (c2, k2) = nav.apply(ddc_geom::v2(cen[0], cen[1]), f64::from(k), rect.center(), (0.2, 60.0));
    (cen, k) = ([c2.x, c2.y], k2 as f32);
    if resp.double_clicked_by(egui::PointerButton::Middle) {
        (_, cen, k) = fit();
    }
    st.cam = Some((id, cen, k));
    let c0 = rect.center();
    let to_s = move |p: [f64; 2]| -> Pos2 {
        Pos2::new(
            c0.x + ((p[0] - cen[0]) as f32) * k,
            c0.y - ((p[1] - cen[1]) as f32) * k,
        )
    };
    let to_m = move |p: Pos2| -> [f64; 2] {
        [
            cen[0] + ((p.x - c0.x) / k) as f64,
            cen[1] - ((p.y - c0.y) / k) as f64,
        ]
    };
    let srect = |r: [f64; 4], off: [f64; 2]| {
        Rect::from_two_pos(
            to_s([r[0] + off[0], r[1] + r[3] + off[1]]),
            to_s([r[0] + r[2] + off[0], r[1] + off[1]]),
        )
    };
    let paper = srect([0.0, 0.0, pw, ph], [0.0, 0.0]);
    painter.rect_filled(
        paper.translate(Vec2::new(2.0, 3.0)),
        0.0,
        Color32::from_black_alpha(40),
    );
    painter.rect_filled(paper, 0.0, t.paper);

    let vps: Vec<(i64, ViewportDef)> = ed.model.viewports(id).unwrap_or_default();
    let drawn = drawn_at(&c, &vps);
    let vp_index = |vid: i64| vps.iter().position(|v| v.0 == vid);
    let moving: Vec<PlacedKind> = st
        .drag
        .as_ref()
        .map(|g| g.items.clone())
        .unwrap_or_default();
    let delta = st.drag.as_ref().map_or([0.0, 0.0], |g| g.delta);
    let moving_k: Vec<usize> = moving
        .iter()
        .filter_map(|m| match m {
            PlacedKind::Viewport(v) => vp_index(*v),
            _ => None,
        })
        .collect();
    let act_k = st.active_vp.and_then(vp_index);

    // the reference drawings lie under everything else
    for d in crate::drawing::sheets::of_sheet(&ed.model, id, &c, &ed.underlays) {
        let off = if moving_k.contains(&d.vp()) { delta } else { [0.0, 0.0] };
        let mut p = painter.clone();
        if act_k.is_some_and(|k| k != d.vp()) {
            p.multiply_opacity(0.3);
        }
        d.paint(&p, &|q| to_s([q[0] + off[0], q[1] + off[1]]), (t.cut, t.paper));
    }

    // sheet drawing
    for (vp, m) in &d.marks {
        let off = if vp.is_some_and(|k| moving_k.contains(&k)) {
            delta
        } else {
            [0.0, 0.0]
        };
        let faded = act_k.is_some() && *vp != act_k;
        let tone = |c: Color32| if faded { c.gamma_multiply(0.3) } else { c };
        let sp = |p: &[f64; 2]| to_s([p[0] + off[0], p[1] + off[1]]);
        let m = &m.flat(0.05);
        match m {
            Mark::Line {
                pts,
                closed,
                weight,
                rgb,
                layer,
            } => {
                let w = ddc_io::sheets::screen_width(*weight, f64::from(k));
                let pts: Vec<Pos2> = pts.iter().map(sp).collect();
                let bb = Rect::from_points(&pts);
                if !bb.expand(w).intersects(rect) {
                    continue;
                }
                let c = rgb.map_or_else(
                    || layer_color(t, *layer),
                    |c| Color32::from_rgb(c[0], c[1], c[2]),
                );
                let s = Stroke::new(w, tone(c));
                if !faded {
                    for p in end_caps(&pts, *closed, w, *layer) {
                        painter.circle_filled(p, w / 2.0, c);
                    }
                }
                painter.add(if *closed {
                    egui::Shape::closed_line(pts, s)
                } else {
                    egui::Shape::line(pts, s)
                });
            }
            Mark::Arc { .. } => {}
            Mark::Fill { rings, rgb, .. } => {
                let rs: Vec<Vec<Pos2>> = rings.iter().map(|r| r.iter().map(sp).collect()).collect();
                let c = rgb.map_or(t.poche, |c| Color32::from_rgb(c[0], c[1], c[2]));
                crate::section_view::fill_even_odd(&painter, &rs, tone(c));
            }
            Mark::Text {
                pos,
                h,
                rot,
                s,
                rgb,
                layer,
            } => {
                let px = *h as f32 * k;
                if px < 3.0 {
                    continue;
                }
                let p = sp(pos);
                if !rect.expand(px * 20.0).contains(p) {
                    continue;
                }
                let ink = rgb.map_or_else(|| layer_color(t, *layer), |c| Color32::from_rgb(c[0], c[1], c[2]));
                let g = painter.layout_no_wrap(s.clone(), egui::FontId::proportional(px), tone(ink));
                let a = -(*rot as f32).to_radians();
                let asc = px * 0.9;
                let tl = p + Vec2::new(asc * a.sin(), -asc * a.cos());
                painter.add(egui::epaint::TextShape::new(tl, g, t.cut).with_angle(a));
            }
        }
    }

    // interaction
    let mods = ui.input(|i| i.modifiers);
    let hover = resp.hover_pos();
    let hit = |p: Pos2| -> Option<PlacedKind> {
        c.placed
            .iter()
            .rev()
            .find(|q| srect(q.rect, [0.0, 0.0]).contains(p))
            .map(|q| q.kind)
    };
    let placed_of = |kind: PlacedKind| c.placed.iter().find(|q| q.kind == kind);
    // active viewport: crop frame and side handles
    let act = st.active_vp.and_then(|v| {
        let p = placed_of(PlacedKind::Viewport(v))?;
        let def = drawn.iter().find(|x| x.0 == v)?.1.clone();
        Some((v, p.clone(), def))
    });
    // the selection belongs to one viewport: without it Delete has nothing to take
    match act.as_ref().and_then(|(v, p, def)| Some((*v, plan_of(def)?, p.scale))) {
        Some((v, lv, scale)) => {
            st.ann.bind(v, lv, scale);
            st.ann.sync(ed);
        }
        None => st.ann = Default::default(),
    }
    let crop_key = ed.cache_key();
    let act_crop: Option<[f64; 4]> = act.as_ref().map(|(v, p, def)| match def.crop {
        Some(c) => c,
        None => match st.crop_cache {
            Some((cv, r, c)) if cv == *v && r == crop_key => c,
            _ => {
                let c = io::view_drawing(&ed.model, def)
                    .map(|d| io::extent(&d))
                    .unwrap_or([
                        p.model_c[0] - 1.0,
                        p.model_c[1] - 1.0,
                        p.model_c[0] + 1.0,
                        p.model_c[1] + 1.0,
                    ]);
                st.crop_cache = Some((*v, crop_key, c));
                c
            }
        },
    });
    let to_sheet = |p: &io::Placed, def: &ViewportDef, m: [f64; 2]| -> [f64; 2] {
        [
            def.center.0 + (m[0] - p.model_c[0]) * 1000.0 / p.scale,
            def.center.1 + (m[1] - p.model_c[1]) * 1000.0 / p.scale,
        ]
    };
    let to_model = |p: &io::Placed, def: &ViewportDef, s: [f64; 2]| -> [f64; 2] {
        [
            p.model_c[0] + (s[0] - def.center.0) * p.scale / 1000.0,
            p.model_c[1] + (s[1] - def.center.1) * p.scale / 1000.0,
        ]
    };
    let grips = |p: &io::Placed, def: &ViewportDef, cr: [f64; 4]| -> [Pos2; 4] {
        let (a, b) = (
            to_sheet(p, def, [cr[0], cr[1]]),
            to_sheet(p, def, [cr[2], cr[3]]),
        );
        let (mx, my) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        [
            to_s([a[0], my]),
            to_s([mx, a[1]]),
            to_s([b[0], my]),
            to_s([mx, b[1]]),
        ]
    };

    redline::draw_open(ed, id, &to_s, &painter);
    // a markup being drawn owns the clicks and keys
    if st.redline.is_some() {
        redline::canvas(ui, ed, st, id, &c.placed, &resp, &to_m, &to_s, &painter, ru);
        return;
    }
    // a revision cloud being drawn owns the clicks and keys
    if st.cloud.is_some() {
        rev_cloud::canvas(ui, ed, st, &resp, &c.placed, &drawn, &to_m, &to_s, &painter, t.accent, ru);
        return;
    }
    let press = ui.input(|i| i.pointer.press_origin());
    // the left button pans in the classic scheme only; Space + left and the middle one in all
    let left_pans = crate::nav_scheme::current() == crate::nav_scheme::Scheme::Classic;
    if resp.drag_started_by(egui::PointerButton::Primary) {
        st.pan = false;
        let p = press
            .or(resp.interact_pointer_pos())
            .unwrap_or(rect.center());
        if let Some((v, pl, def)) = &act {
            let cr = st
                .crop
                .as_ref()
                .filter(|c| c.vp == *v)
                .map(|c| c.crop)
                .or(act_crop)
                .unwrap_or_default();
            let g = grips(pl, def, cr);
            match g.iter().position(|q| q.distance(p) < 10.0) {
                Some(edge) => {
                    st.crop = Some(CropDrag {
                        vp: *v,
                        edge,
                        crop: cr,
                    })
                }
                None => {
                    // a tag or a dimension of the plan under the pointer is edited, else the view pans
                    let key_pan = crate::nav_scheme::key_nav(ui);
                    let took = !key_pan && plan_of(def).is_some_and(|_| {
                        st.ann.press(ed, model_at(pl, def, to_m(p)), ann_r(pl, k), mods.shift)
                    });
                    st.pan = left_pans && !took;
                }
            }
        } else if let Some(kind) = hit(p) {
            if !st.sel.contains(&kind) {
                st.sel = vec![kind];
            }
            // the grabbed one leads: snapping and alignment go by it
            let mut items = st.sel.clone();
            items.sort_by_key(|i| *i != kind);
            st.drag = Some(Drag {
                start: to_m(p),
                delta: [0.0, 0.0],
                items,
            });
        } else {
            st.pan = left_pans;
        }
    }
    st.guides.clear();
    if resp.dragged_by(egui::PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            if let (Some(cd), Some((_, pl, def))) = (st.crop.as_mut(), &act) {
                let m = to_model(pl, def, to_m(p));
                let mut c = cd.crop;
                match cd.edge {
                    0 => c[0] = m[0].min(c[2] - 0.2),
                    1 => c[1] = m[1].min(c[3] - 0.2),
                    2 => c[2] = m[0].max(c[0] + 0.2),
                    _ => c[3] = m[1].max(c[1] + 0.2),
                }
                cd.crop = c;
            } else if let (true, Some((_, pl, def))) = (st.ann.active(), &act) {
                st.ann.moved(model_at(pl, def, to_m(p)));
            } else if let Some(g) = st.drag.as_mut() {
                let pm = to_m(p);
                let raw = [pm[0] - g.start[0], pm[1] - g.start[1]];
                let (dl, guides) = if mods.alt {
                    (raw, vec![])
                } else {
                    let tol = 8.0 / k as f64;
                    model_snap(&c.placed, &drawn, &g.items, raw, tol, snap(&c.placed, &g.items, raw, [pw, ph], tol))
                };
                g.delta = dl;
                st.guides = guides;
            }
        }
    }
    if resp.drag_stopped() {
        st.pan = false;
        if st.ann.active() {
            if let Err(m) = st.ann.release(ed) {
                ed.say(Severity::Refusal, m);
            }
        }
        if let Some(cd) = st.crop.take() {
            if let Some((v, pl, def)) = &act {
                let cc = [
                    (cd.crop[0] + cd.crop[2]) / 2.0,
                    (cd.crop[1] + cd.crop[3]) / 2.0,
                ];
                let s = to_sheet(pl, def, cc);
                let mut nd = def.clone();
                nd.crop = Some(cd.crop);
                nd.center = (s[0], s[1]);
                let v = *v;
                if let Err(e) = op_in(ed, ru, move |m| m.update_viewport(v, &nd)) {
                    ed.say(Severity::Error, e);
                }
            }
        }
        if let Some(g) = st.drag.take() {
            if g.delta[0].abs() + g.delta[1].abs() > 1e-3 {
                commit_move(ed, id, &c, &g.items, g.delta);
            }
        }
    }
    if let (true, Some((_, pl, def))) = (resp.clicked(), &act) {
        if let Some(p) = resp.interact_pointer_pos() {
            if plan_of(def).is_some() && !crate::nav_scheme::key_nav(ui) {
                st.ann.click(ed, model_at(pl, def, to_m(p)), ann_r(pl, k), mods.shift);
            }
        }
    }
    if let (true, Some((_, pl, def))) = (resp.secondary_clicked(), &act) {
        if let Some(p) = resp.interact_pointer_pos() {
            if let Some(lv) = plan_of(def) {
                st.ann.pick(ed, lv, p, model_at(pl, def, to_m(p)), ann_r(pl, k));
            }
        }
    }
    if let Some((_, pl, def)) = &act {
        st.ann.draw(ed, &painter, &|q| to_s(sheet_at(pl, def, q)), t);
        st.ann.show_menu(ui, ed, ann_r(pl, k));
    }
    if act.is_none() {
        if let Some(p) = resp.secondary_clicked().then(|| resp.interact_pointer_pos()).flatten() {
            match hit(p) {
                Some(kind) if !st.sel.contains(&kind) => st.sel = vec![kind],
                Some(_) => {}
                None => st.sel.clear(),
            }
        }
        let movable = st.sel.iter().any(|k| !matches!(k, PlacedKind::Legend(_)));
        let sheets = if movable { other_sheets(ed, id) } else { vec![] };
        if !sheets.is_empty() {
            let th = ddc_ui::theme::of(ui.ctx());
            let mut to = None;
            resp.context_menu(|ui| to = move_menu(ui, &th, ru, &sheets));
            if let Some(to) = to {
                let items = st.sel.clone();
                move_to_sheet(st, ed, ru, id, &items, to);
                return;
            }
        }
    }
    if resp.clicked() && act.is_none() {
        if let Some(p) = resp.interact_pointer_pos() {
            match hit(p) {
                Some(kind) if (mods.shift || mods.command) && crate::nav_scheme::is_pro() => {
                    st.sel = crate::selection::combine(&st.sel, &[kind], mods.command, mods.shift);
                }
                None if (mods.shift || mods.command) && crate::nav_scheme::is_pro() => {}
                Some(kind) if mods.shift || mods.command => {
                    if let Some(i) = st.sel.iter().position(|x| *x == kind) {
                        st.sel.remove(i);
                    } else {
                        st.sel.push(kind);
                    }
                }
                Some(kind) => st.sel = vec![kind],
                None => st.sel.clear(),
            }
        }
    }
    if resp.double_clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            match (&act, hit(p)) {
                (Some((_, pl, _)), _) if srect(pl.rect, [0.0, 0.0]).contains(p) => {}
                (Some(_), _) => st.active_vp = None,
                (None, k) => {
                    if let Some(e) = issue::stamp_edit_at(ed, id, &def, to_m(p), ru) {
                        st.stamp = Some(e);
                    } else if let Some(PlacedKind::Viewport(v)) = k {
                        st.active_vp = Some(v);
                        st.sel = vec![PlacedKind::Viewport(v)];
                    }
                }
            }
        }
    }
    let keys_free = crate::ui_kit::canvas_owns_keys(ui.ctx()) && !crate::shell::pane_focus::keys_taken(ui.ctx());
    if let (true, true, Some((_, pl, def))) = (keys_free, st.ann.has_selection(), &act) {
        st.ann.open_by_key(ui, ed, &|q| to_s(sheet_at(pl, def, q)));
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)) {
            if let Err(m) = st.ann.delete(ed) {
                ed.say(Severity::Refusal, m);
            }
        }
    }
    if keys_free && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        // the annotation under edit lets go first, then the viewport
        if st.ann.escape() {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        } else if st.active_vp.take().is_none() {
            st.sel.clear();
        }
        st.crop = None;
    }
    if keys_free && act.is_none() && !st.sel.is_empty() && (hover.is_some() || crate::shell::pane_focus::canvas_focused(&resp)) {
        if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            let (mut vs, mut ss, mut legs) = (vec![], vec![], vec![]);
            // an undo can take away something still selected: it must not refuse the rest
            let here = |k: &PlacedKind| match k {
                PlacedKind::Viewport(v) => ed.model.viewport(*v).is_ok_and(|d| d.sheet == id),
                PlacedKind::Schedule(s) => ed.model.schedule_places(id).is_ok_and(|v| v.iter().any(|x| x.0 == *s)),
                PlacedKind::Legend(l) => ed.model.legend_places(id).is_ok_and(|v| v.iter().any(|x| x.id == *l)),
            };
            for kind in std::mem::take(&mut st.sel).into_iter().filter(here) {
                match kind {
                    PlacedKind::Viewport(v) => vs.push(v),
                    PlacedKind::Schedule(s) => ss.push(s),
                    PlacedKind::Legend(l) => legs.push(l),
                }
            }
            let mut steps: Vec<Step> = vec![];
            if !(vs.is_empty() && ss.is_empty()) {
                steps.push(Box::new(move |m: &mut ddc_model::Model| {
                    m.delete_sheet_items(&vs, &ss)
                }));
            }
            for l in legs {
                steps.push(Box::new(move |m: &mut ddc_model::Model| {
                    m.remove_legend_place(l)
                }));
            }
            run_steps(ed, steps);
        }
        let step = if mods.shift { 10.0 } else { 1.0 };
        let mut nd = [0.0, 0.0];
        ui.input(|i| {
            for (key, v) in [
                (egui::Key::ArrowLeft, [-step, 0.0]),
                (egui::Key::ArrowRight, [step, 0.0]),
                (egui::Key::ArrowUp, [0.0, step]),
                (egui::Key::ArrowDown, [0.0, -step]),
            ] {
                if i.key_pressed(key) {
                    nd = [nd[0] + v[0], nd[1] + v[1]];
                }
            }
        });
        if nd != [0.0, 0.0] {
            commit_move(ed, id, &c, &st.sel.clone(), nd);
        }
    }

    // selection, hover, active viewport
    for q in &c.placed {
        let off = if moving.contains(&q.kind) {
            delta
        } else {
            [0.0, 0.0]
        };
        let r = srect(q.rect, off);
        let selected = st.sel.contains(&q.kind);
        if act.is_some() {
            continue;
        }
        if selected {
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(1.5, t.accent),
                egui::StrokeKind::Outside,
            );
            for p in [
                r.left_top(),
                r.right_top(),
                r.left_bottom(),
                r.right_bottom(),
            ] {
                painter.rect_filled(Rect::from_center_size(p, Vec2::splat(6.0)), 1.0, t.accent);
            }
        } else if st.drag.is_none() && hover.is_some_and(|h| r.contains(h)) {
            let s = Stroke::new(1.0, t.accent.gamma_multiply(0.7));
            let pts = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
                r.left_top(),
            ];
            painter.extend(egui::Shape::dashed_line(&pts, s, 5.0, 3.0));
        }
        if moving.contains(&q.kind)
            && matches!(q.kind, PlacedKind::Schedule(_) | PlacedKind::Legend(_))
        {
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
    }
    for (vertical, v) in &st.guides {
        let s = Stroke::new(1.0, t.accent);
        let pts = if *vertical {
            [to_s([*v, 0.0]), to_s([*v, ph])]
        } else {
            [to_s([0.0, *v]), to_s([pw, *v])]
        };
        painter.extend(egui::Shape::dashed_line(&pts, s, 6.0, 4.0));
    }
    if let Some((v, pl, def)) = &act {
        let cr = st
            .crop
            .as_ref()
            .filter(|c| c.vp == *v)
            .map(|c| c.crop)
            .or(act_crop)
            .unwrap_or_default();
        let (a, b) = (
            to_sheet(pl, def, [cr[0], cr[1]]),
            to_sheet(pl, def, [cr[2], cr[3]]),
        );
        let r = Rect::from_two_pos(to_s(a), to_s(b));
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Middle);
        for g in grips(pl, def, cr) {
            let hot = hover.is_some_and(|h| h.distance(g) < 10.0);
            let gr = Rect::from_center_size(g, Vec2::splat(if hot { 10.0 } else { 8.0 }));
            painter.rect_filled(gr, ddc_ui::theme::radius::SM, t.paper);
            painter.rect_stroke(
                gr,
                2.0,
                Stroke::new(1.5, t.accent),
                egui::StrokeKind::Middle,
            );
        }
        painter.text(
            r.left_top() - Vec2::new(0.0, 6.0),
            egui::Align2::LEFT_BOTTOM,
            tr(ru, "shv.active_view_drag_the_frame_sides_t"),
            egui::FontId::proportional(ddc_ui::theme::type_size::LABEL),
            t.accent,
        );
    }

    // drag from the browser
    if let (Some(pl), Some(h)) = (resp.dnd_hover_payload::<Payload>(), hover) {
        let s = Stroke::new(1.5, t.accent);
        // a table hangs from the point it is dropped at, a view stands around it
        let size = Vec2::new(120.0, 80.0);
        let r = match &*pl {
            Payload::Schedule(key) => match table_box(st, ed, id, key, to_m(h)) {
                Some(b) => Rect::from_two_pos(to_s([b[0], b[1]]), to_s([b[0] + b[2], b[1] + b[3]])),
                None => Rect::from_min_size(h, size),
            },
            _ => Rect::from_center_size(h, size),
        };
        let pts = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ];
        painter.extend(egui::Shape::dashed_line(&pts, s, 6.0, 4.0));
        let name = match &*pl {
            Payload::View(_, n) | Payload::Dependent(_, n) => n.clone(),
            Payload::Schedule(k) => item_title(ed, k, ru),
        };
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            name,
            egui::FontId::proportional(ddc_ui::theme::type_size::LABEL),
            t.accent,
        );
    }
    if let (Some(pl), Some(h)) = (resp.dnd_release_payload::<Payload>(), hover) {
        let m = to_m(h);
        match place(ed, id, &pl, (m[0], m[1]), 0.0) {
            Ok(()) => {
                if let Ok(v) = ed.model.viewports(id) {
                    if matches!(&*pl, Payload::View(..) | Payload::Dependent(..)) {
                        if let Some(last) = v.iter().map(|x| x.0).max() {
                            st.sel = vec![PlacedKind::Viewport(last)];
                        }
                    }
                }
            }
            Err(e) => ed.say(Severity::Error, e),
        }
    }

    toolbar(
        ui,
        ed,
        t,
        ru,
        st,
        rect,
        &def,
        &vps,
        &act.as_ref().map(|a| a.0),
        &c,
    );
}

/// Moving the selection (viewports and schedules) is one undo step.
/// Sheet edits form one undo step; legend placements are separate model operations.
fn run_steps(ed: &mut Editor, steps: Vec<Step>) {
    if steps.is_empty() {
        return;
    }
    if let Err(e) = ed.apply_ext(crate::mass_tools::steps_rec("undo.sheet.items", steps)) {
        ed.say(Severity::Error, e.in_words());
    }
}

fn commit_move(ed: &mut Editor, sheet: i64, c: &Composed, items: &[PlacedKind], d: [f64; 2]) {
    let (mut moves, mut sched, mut legs) = (vec![], vec![], vec![]);
    for kind in items {
        match kind {
            PlacedKind::Viewport(v) => {
                if let Ok(def) = ed.model.viewport(*v) {
                    let at = c.centre_of(*v, &def);
                    moves.push((*v, (at.0 + d[0], at.1 + d[1])));
                }
            }
            PlacedKind::Schedule(s) => {
                let pos = ed
                    .model
                    .schedule_places(sheet)
                    .ok()
                    .and_then(|v| v.into_iter().find(|x| x.0 == *s))
                    .map(|x| x.1.pos);
                if let Some(p) = pos {
                    sched.push((*s, (p.0 + d[0], p.1 + d[1])));
                }
            }
            PlacedKind::Legend(l) => {
                let pos = ed
                    .model
                    .legend_places(sheet)
                    .ok()
                    .and_then(|v| v.into_iter().find(|x| x.id == *l))
                    .map(|x| x.pos);
                if let Some(p) = pos {
                    legs.push((*l, (p.0 + d[0], p.1 + d[1])));
                }
            }
        }
    }
    let mut steps: Vec<Step> = vec![];
    if !(moves.is_empty() && sched.is_empty()) {
        steps.push(Box::new(move |m: &mut ddc_model::Model| {
            m.move_sheet_items(&moves, &sched)
        }));
    }
    for (l, p) in legs {
        steps.push(Box::new(move |m: &mut ddc_model::Model| {
            m.move_legend_place(l, p)
        }));
    }
    run_steps(ed, steps);
}

/// Move snapping: edges and centres of the moved item to edges/centres of the others and to the sheet middle.
/// Returns the adjusted offset and the guides (vertical?, coordinate in mm).
fn snap(
    placed: &[io::Placed],
    items: &[PlacedKind],
    raw: [f64; 2],
    paper: [f64; 2],
    tol: f64,
) -> ([f64; 2], Vec<(bool, f64)>) {
    let Some(m) = placed.iter().find(|p| items.first() == Some(&p.kind)) else {
        return (raw, vec![]);
    };
    let lines = |r: [f64; 4], ax: usize| {
        let (a, l) = (r[ax], r[ax + 2]);
        [a, a + l / 2.0, a + l]
    };
    let mut out = raw;
    let mut guides = vec![];
    for ax in 0..2 {
        let mut targets: Vec<f64> = vec![paper[ax] / 2.0];
        for p in placed.iter().filter(|p| !items.contains(&p.kind)) {
            targets.extend(lines(p.rect, ax));
        }
        let mut best: Option<(f64, f64)> = None;
        for c in lines(m.rect, ax) {
            for tg in &targets {
                let e = tg - (c + raw[ax]);
                if e.abs() <= tol && best.is_none_or(|b| e.abs() < b.0.abs()) {
                    best = Some((e, *tg));
                }
            }
        }
        if let Some((e, tg)) = best {
            out[ax] = raw[ax] + e;
            guides.push((ax == 0, tg));
        }
    }
    (out, guides)
}

#[allow(clippy::too_many_arguments)]
fn toolbar(
    ui: &mut egui::Ui,
    ed: &mut Editor,
    t: &Tokens,
    ru: bool,
    st: &mut Sheets,
    rect: Rect,
    def: &SheetDef,
    vps: &[(i64, ViewportDef)],
    act: &Option<i64>,
    c: &Composed,
) {
    let bar = Rect::from_min_size(
        rect.min + Vec2::new(8.0, 8.0),
        Vec2::new(rect.width() - 16.0, 32.0),
    );
    ui.painter().rect(
        bar,
        t.radius as f32,
        t.panel,
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    let sel_vp = match st.sel.as_slice() {
        [PlacedKind::Viewport(v)] => vps.iter().find(|x| x.0 == *v).cloned(),
        _ => None,
    };
    let sel_schedule = match st.sel.as_slice() {
        [PlacedKind::Schedule(p)] => Some(*p),
        _ => None,
    };
    if sel_vp.is_none() {
        st.title_buf = None;
    }
    let th = ddc_ui::theme::of(ui.ctx());
    let items = sheet_bar(sel_vp.is_some(), act.is_some(), sel_schedule.is_some());
    let cx = BarCx { def, vps, c, act: *act, sel_vp: sel_vp.as_ref(), sel_schedule };
    let inner = bar.shrink2(Vec2::new(10.0, 4.0));
    // the icon group is laid out first and owns its width: nothing on the left runs under it
    let rw = bar_w(ui.ctx(), "right").unwrap_or(4.0 * (th.d().control + space::SM));
    let right = Rect::from_min_max(egui::pos2(inner.right() - rw, inner.top()), inner.max);
    let mut r_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    for it in items.iter().filter(|i| i.right()).rev() {
        bar_item(&mut r_ui, &th, ed, ru, st, *it, &cx);
    }
    let used = inner.right() - r_ui.min_rect().left();
    set_bar_w(ui.ctx(), "right", used);
    let l_right = inner.right() - used - space::SM;
    let left = Rect::from_min_max(inner.min, egui::pos2(l_right, inner.bottom()));
    let mut l_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    l_ui.set_clip_rect(left.intersect(ui.clip_rect()));
    let ui = &mut l_ui;
    let orient = if def.landscape { tr(ru, "shv.landscape") } else { tr(ru, "shv.portrait") };
    let name = format!("{}  {}", def.number, def.name);
    let paper = format!("{} · {orient}", def.paper);
    let body = ddc_ui::typo::font(Role::Body);
    let text_w = |s: &str, f: &egui::FontId| {
        ui.fonts(|x| x.layout_no_wrap(s.to_owned(), f.clone(), Color32::PLACEHOLDER).size().x)
    };
    let sp = ui.spacing().item_spacing.x;
    let (name_w, paper_w) = (text_w(&name, &body), text_w(&paper, &body) + sp);
    // what did not fit the sheet is seen before printing
    let warn = (!c.warnings.is_empty()).then(|| {
        let n = c.warnings.len().to_string();
        msg(ru, "sheets.print.warn_count", &[("n", &n)])
    });
    let warn_w = warn.as_deref().map_or(0.0, |w| text_w(w, &body) + sp);
    let div_w = space::SM + sp;
    let more_w = th.d().control + sp;
    let lefts: Vec<(Item, f32)> = items
        .iter()
        .filter(|i| !i.right())
        .map(|i| (*i, bar_w(ui.ctx(), &format!("{i:?}")).unwrap_or(BAR_ITEM_GUESS)))
        .collect();
    let fixed = warn_w + div_w + sp;
    let kept = bar_keep(left.width() - fixed, name_w.min(BAR_NAME_MIN), &lefts, more_w);
    let items_w: f32 = lefts.iter().filter(|(i, _)| kept.contains(i)).map(|(_, w)| w).sum();
    let gone = kept.len() < lefts.len();
    let head = left.width() - fixed - items_w - if gone { more_w } else { 0.0 };
    let show_paper = head >= name_w + paper_w;
    let name_room = if show_paper { name_w } else { head.max(BAR_NAME_MIN.min(name_w)) };
    ui.allocate_ui(Vec2::new(name_room, inner.height()), |ui| {
        ui.centered_and_justified(|ui| {
            ddc_ui::widgets::elided_label(ui, &name, body.clone(), t.text);
        });
    });
    if show_paper {
        ui.label(RichText::new(paper).color(t.text_dim));
    }
    if let Some(w) = warn {
        ui.label(RichText::new(w).color(ui.visuals().warn_fg_color))
            .on_hover_text(c.warnings.join("\n"));
    }
    ddc_ui::widgets::vdivider(ui, &th, th.d().control);
    for (it, _) in lefts.iter().filter(|(i, _)| kept.contains(i)) {
        let x0 = ui.cursor().min.x;
        bar_item(ui, &th, ed, ru, st, *it, &cx);
        set_bar_w(ui.ctx(), &format!("{it:?}"), ui.cursor().min.x - x0);
    }
    if gone {
        let tip = tr(ru, "sheet_tools.sheet.more");
        let ctx = ui.ctx().clone();
        let more = ddc_ui::widgets::with_icons(&ctx, |icons| {
            ddc_ui::widgets::icon_button(ui, icons, &th, "context-menu", false, &tip)
        });
        more.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &tip));
        egui::Popup::menu(&more).show(|ui| {
            ui.set_min_width(control::DROPDOWN_W);
            for (it, _) in lefts.iter().filter(|(i, _)| !kept.contains(i)) {
                if *it != Item::Divider {
                    bar_item(ui, &th, ed, ru, st, *it, &cx);
                }
            }
        });
    }
}

/// Width given to a toolbar item before it was ever drawn.
const BAR_ITEM_GUESS: f32 = 120.0;
/// The sheet name keeps at least this much (elided) before items leave for the overflow menu.
const BAR_NAME_MIN: f32 = 96.0;

fn bar_w(ctx: &egui::Context, k: &str) -> Option<f32> {
    ctx.data(|d| d.get_temp::<f32>(egui::Id::new(("ddc.sheet.bar.w", k))))
}

fn set_bar_w(ctx: &egui::Context, k: &str, w: f32) {
    if bar_w(ctx, k).is_none_or(|o| (o - w).abs() > 0.5) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(("ddc.sheet.bar.w", k)), w));
        ctx.request_repaint();
    }
}

/// Left toolbar items that fit `avail` beside a sheet name of at least `name_min`: Open view
/// leaves first, then Activate, Detail, Title and Scale; once one leaves, the overflow button
/// (`more`) needs its room too. Order of the kept items is unchanged.
fn bar_keep(avail: f32, name_min: f32, items: &[(Item, f32)], more: f32) -> Vec<Item> {
    const LEAVE: [Item; 5] =
        [Item::OpenView, Item::Activate, Item::Detail, Item::Title, Item::Scale];
    let mut kept: Vec<Item> = items.iter().map(|(i, _)| *i).collect();
    let need = |kept: &[Item]| {
        let w: f32 = items.iter().filter(|(i, _)| kept.contains(i)).map(|(_, w)| w).sum();
        name_min + w + if kept.len() < items.len() { more } else { 0.0 }
    };
    for leave in LEAVE {
        if need(&kept) <= avail {
            break;
        }
        kept.retain(|i| *i != leave);
    }
    if kept.iter().all(|i| *i == Item::Divider) {
        kept.clear();
    }
    kept
}

/// One control of the sheet toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    /// Accent banner: a view is being edited on the sheet.
    Banner,
    ResetCrop,
    Done,
    Scale,
    Title,
    Detail,
    Activate,
    OpenView,
    /// Rest of the selected schedule: column height and gap.
    Split,
    Divider,
    PlaceView,
    Properties,
    Print,
    Fit,
}

impl Item {
    /// Icon-only buttons sit at the right edge.
    fn right(self) -> bool {
        matches!(self, Item::PlaceView | Item::Properties | Item::Print | Item::Fit)
    }

    /// Catalog key of the tooltip, or `None` for items that need none.
    fn tip_key(self) -> Option<&'static str> {
        Some(match self {
            Item::PlaceView => "sheet_place.place_view_tip",
            Item::Properties => "sheet_place.properties_tip",
            Item::Print => "sheet_place.print_tip",
            Item::Fit => "sheet_place.fit_tip",
            Item::Activate => "sheet_place.activate_tip",
            Item::OpenView => "sheet_place.open_view_tip",
            Item::Done => "sheet_place.done_tip",
            Item::ResetCrop => "sheet_place.reset_crop_tip",
            Item::Scale => "sheet_place.scale_tip",
            Item::Title => "sheet_place.title_tip",
            Item::Detail => "sheets.detail.hint",
            Item::Split => "sheets.split.height_hint",
            Item::Banner | Item::Divider => return None,
        })
    }

    /// Icon of a button, or `None` for plain controls.
    fn icon(self) -> Option<&'static str> {
        Some(match self {
            Item::PlaceView => "place-view",
            Item::Properties => "properties",
            Item::Print => "print",
            Item::Fit => "zoom-fit",
            Item::Activate => "edit-points",
            Item::OpenView => "open",
            Item::Done => "check",
            _ => return None,
        })
    }

    /// Shortcut shown in the tooltip.
    fn keys(self) -> &'static str {
        match self {
            Item::Done => "Esc",
            _ => "",
        }
    }
}

/// What the sheet toolbar shows, left to right. The edit group (banner, reset crop, Done) replaces
/// everything while a view is active; scale, title and the rest appear only with a viewport
/// selected, the schedule split only with a schedule.
fn sheet_bar(sel_vp: bool, active_vp: bool, sel_schedule: bool) -> Vec<Item> {
    if active_vp {
        return vec![Item::Banner, Item::ResetCrop, Item::Done];
    }
    let mut v = Vec::new();
    if sel_vp {
        v.extend([Item::Scale, Item::Title, Item::Detail, Item::Activate, Item::OpenView]);
        v.push(Item::Divider);
    }
    if sel_schedule {
        v.extend([Item::Split, Item::Divider]);
    }
    v.extend([Item::PlaceView, Item::Properties, Item::Print, Item::Fit]);
    v
}

/// Height of the scrolling lists in the place-view and sheet-set dialogs.
const LIST_H: f32 = 288.0;

/// Verb (see `ctx_menu::verb_icon`) of a sheet row menu item.
fn sheet_menu_verb(k: u8) -> &'static str {
    match k {
        0 => "open",
        1 => "edit",
        2 => "move_up",
        3 => "move_down",
        4 => "delete",
        _ => "duplicate",
    }
}

/// Sheet row menu: only Delete (4) is destructive.
fn sheet_menu_tone(k: u8) -> MenuTone {
    if k == 4 {
        MenuTone::Danger
    } else {
        MenuTone::Normal
    }
}

/// Facts the toolbar items read.
struct BarCx<'a> {
    def: &'a SheetDef,
    vps: &'a [(i64, ViewportDef)],
    c: &'a Composed,
    act: Option<i64>,
    sel_vp: Option<&'a (i64, ViewportDef)>,
    sel_schedule: Option<i64>,
}

fn bar_tip(resp: egui::Response, th: &Theme, ru: bool, it: Item) -> egui::Response {
    match it.tip_key() {
        Some(k) => ddc_ui::widgets::rich_tooltip(resp, th, tr(ru, k), "", it.keys()),
        None => resp,
    }
}

fn bar_item(
    ui: &mut egui::Ui,
    th: &Theme,
    ed: &mut Editor,
    ru: bool,
    st: &mut Sheets,
    it: Item,
    cx: &BarCx,
) {
    use ddc_ui::widgets::{self, Button};
    let ctx = ui.ctx().clone();
    match it {
        Item::Banner => {
            widgets::badge(ui, th, tr(ru, "sheet_place.banner"), widgets::Tone::Accent);
        }
        Item::Divider => widgets::vdivider(ui, th, th.d().control),
        Item::ResetCrop => {
            let r = Button::quiet(tr(ru, "shv.reset_crop")).small().show(ui, th);
            if bar_tip(r, th, ru, it).clicked() {
                if let Some(v) = cx.act {
                    reset_crop(ed, ru, cx, v);
                }
            }
        }
        Item::Done => {
            let r = widgets::with_icons(&ctx, |icons| {
                Button::primary(tr(ru, "shv.done"))
                    .small()
                    .show_icon(ui, th, icons, "check")
            });
            if bar_tip(r, th, ru, it).clicked() {
                st.active_vp = None;
            }
        }
        Item::Scale => {
            if let Some((vid, v)) = cx.sel_vp {
                let u = ed.tool.units;
                let vals = scale_choices(v.scale, false, u);
                let labels: Vec<String> = vals.iter().map(|s| offered_label(*s, ru, u)).collect();
                let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                let mut i = vals.iter().position(|s| *s == v.scale).unwrap_or(0);
                widgets::form::label(ui, th, tr(ru, "shv.scale"), control::DROPDOWN_W);
                let r = ddc_ui::widgets::field::in_row_named(tr(ru, "shv.scale"), || widgets::dropdown(
                    ui,
                    th,
                    ("sheet.scale", *vid),
                    &mut i,
                    &names,
                    Some(control::BUTTON_MIN_W + space::LG),
                ));
                let changed = r.changed();
                bar_tip(r, th, ru, it);
                if changed && vals[i] != v.scale {
                    let mut nd = v.clone();
                    nd.scale = vals[i];
                    let vid = *vid;
                    if let Err(e) = op_in(ed, ru, move |m| m.update_viewport(vid, &nd)) {
                        ed.say(Severity::Error, e);
                    }
                }
            }
        }
        Item::Title => {
            if let Some((vid, v)) = cx.sel_vp {
                if st.title_buf.as_ref().is_none_or(|b| b.0 != *vid) {
                    st.title_buf = Some((*vid, v.title.clone()));
                }
                let mut buf = st
                    .title_buf
                    .as_ref()
                    .map(|b| b.1.clone())
                    .unwrap_or_default();
                let caption = tr(ru, "shv.view_title");
                let lab = widgets::form::label(ui, th, caption, control::DROPDOWN_W);
                let out = widgets::TextField::new(&mut buf)
                    .labelled_by(lab.id, caption)
                    .id_salt(("sheet.vp_title", *vid))
                    .hint(tr(ru, "shv.view_title"))
                    .width(control::DROPDOWN_W)
                    .show(ui, th);
                // kept only while it is typed: undo and edits made elsewhere show at once
                st.title_buf = out.response.has_focus().then(|| (*vid, buf.clone()));
                bar_tip(out.response, th, ru, it);
                if out.committed && buf != v.title {
                    let mut nd = v.clone();
                    nd.title = buf;
                    let vid = *vid;
                    if let Err(e) = op_in(ed, ru, move |m| m.update_viewport(vid, &nd)) {
                        ed.say(Severity::Error, e);
                    }
                }
            }
        }
        Item::Detail => {
            if let Some((vid, v)) = cx.sel_vp {
                detail_field(ui, th, ed, ru, st, *vid, v.sheet);
            }
        }
        Item::Activate => {
            if let Some((vid, _)) = cx.sel_vp {
                let r = widgets::with_icons(&ctx, |icons| {
                    Button::secondary(tr(ru, "shv.activate"))
                        .small()
                        .show_icon(ui, th, icons, "edit-points")
                });
                if bar_tip(r, th, ru, it).clicked() {
                    st.active_vp = Some(*vid);
                }
            }
        }
        Item::OpenView => {
            if let Some((vid, v)) = cx.sel_vp {
                let r = widgets::with_icons(&ctx, |icons| {
                    Button::secondary(tr(ru, "shv.open_view"))
                        .small()
                        .show_icon(ui, th, icons, "open")
                });
                if bar_tip(r, th, ru, it).clicked() {
                    st.open_view = Some(v.view);
                    st.open_dep = ed.model.viewport_dependent(*vid).ok().flatten();
                }
            }
        }
        Item::Split => {
            if let Some(pid) = cx.sel_schedule {
                schedule_bar(ui, th, ed, ru, st, pid);
            }
        }
        Item::PlaceView | Item::Properties | Item::Print | Item::Fit => {
            let icon = it.icon().unwrap_or_default();
            let r = widgets::with_icons(&ctx, |icons| {
                widgets::icon_button(ui, icons, th, icon, false, "")
            });
            if !bar_tip(r, th, ru, it).clicked() {
                return;
            }
            match it {
                Item::PlaceView => st.place = Some(Place::default()),
                Item::Properties => {
                    st.props = Some(Props::load(ed, cx.def.clone(), st.active));
                }
                Item::Print => st.print = Some(Print::opened(st.active, st.print_last.as_ref(), ed.project_id())),
                _ => st.cam = None,
            }
        }
    }
}

/// Moves the active view's centre back to the middle of its drawing and drops the crop.
fn reset_crop(ed: &mut Editor, ru: bool, cx: &BarCx, v: i64) {
    if let (Some((_, d)), Some(p)) = (
        cx.vps.iter().find(|x| x.0 == v),
        cx.c.placed.iter().find(|p| p.kind == PlacedKind::Viewport(v)),
    ) {
        if let Ok(view) = io::view_drawing(&ed.model, d) {
            let e = io::extent(&view);
            let ec = [(e[0] + e[2]) / 2.0, (e[1] + e[3]) / 2.0];
            let mut nd = d.clone();
            let at = cx.c.centre_of(v, d);
            nd.center = (
                at.0 + (ec[0] - p.model_c[0]) * 1000.0 / p.scale,
                at.1 + (ec[1] - p.model_c[1]) * 1000.0 / p.scale,
            );
            nd.crop = None;
            if let Err(e) = op_in(ed, ru, move |m| m.update_viewport(v, &nd)) {
                ed.say(Severity::Error, e);
            }
        }
    }
}

/// Scales of a feet and inches project: the architect's (48 is 1/4" = 1'-0") and the engineer's
/// (240 is 1" = 20').
const FEET_SCALES: [f64; 20] = [
    1.0, 2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0, 96.0, 120.0, 128.0, 192.0, 240.0, 360.0, 384.0, 480.0,
    600.0, 1200.0,
];

/// A scale in a dropdown, written as the sheet prints it.
fn offered_label(s: f64, ru: bool, u: Units) -> String {
    match u {
        Units::Imperial if s > 0.0 => io::scale_text(s, lu(u)),
        _ => scale_label(s, ru),
    }
}

/// Scales offered by a scale dropdown: the standard ones of the project units, the current
/// custom one first, and «fit to sheet» (0) first when `with_fit`.
fn scale_choices(cur: f64, with_fit: bool, u: Units) -> Vec<f64> {
    let standard: &[f64] = match u {
        Units::Imperial => &FEET_SCALES,
        Units::Metric => &SCALES,
    };
    let mut v: Vec<f64> = Vec::new();
    if with_fit {
        v.push(0.0);
    }
    if cur > 0.0 && !standard.contains(&cur) {
        v.push(cur);
    }
    v.extend_from_slice(standard);
    v
}

fn scale_label(s: f64, ru: bool) -> String {
    if s > 0.0 {
        format!("1:{s}")
    } else {
        tr(ru, "shv.fit_to_sheet").to_string()
    }
}

/// View number on a sheet: an empty value restores automatic numbering.
fn detail_field(
    ui: &mut egui::Ui,
    th: &Theme,
    ed: &mut Editor,
    ru: bool,
    st: &mut Sheets,
    vid: i64,
    sheet: i64,
) {
    let cur = ed
        .model
        .viewport_details(sheet)
        .unwrap_or_default()
        .into_iter()
        .find(|x| x.0 == vid)
        .map(|x| x.1)
        .unwrap_or_default();
    let mut buf = match &st.detail_buf {
        Some((i, b)) if *i == vid => b.clone(),
        _ => cur.clone(),
    };
    let caption = tr(ru, "shv.number");
    let lab = ddc_ui::widgets::form::label(ui, th, caption, control::DROPDOWN_W);
    let out = ddc_ui::widgets::TextField::new(&mut buf)
        .labelled_by(lab.id, caption)
        .id_salt(("sheet.vp_detail", vid))
        .width(control::FIELD_MIN_W)
        .show(ui, th);
    bar_tip(out.response.clone(), th, ru, Item::Detail);
    if out.committed && buf.trim() != cur {
        let value = buf.trim().to_string();
        if let Err(e) = op_in(ed, ru, move |m| m.set_viewport_detail(vid, &value)) {
            ed.say(Severity::Error, e);
        }
    }
    st.detail_buf = out.response.has_focus().then_some((vid, buf));
}

/// Splitting the selected schedule: column height (0 means down to the frame bottom) and gap.
fn schedule_bar(ui: &mut egui::Ui, th: &Theme, ed: &mut Editor, ru: bool, st: &mut Sheets, pid: i64) {
    use ddc_ui::widgets::{NumberField, NumberFormat};
    scope_menu(ui, ed, ru, pid);
    let cur = ed.model.schedule_split(pid).unwrap_or_default();
    let mut b = match st.split_buf {
        Some((i, s)) if i == pid => s,
        _ => cur,
    };
    let mm = msg(ru, "sheets.split.mm", &[]);
    let mm = mm.trim();
    let nf = NumberFormat::for_lang(crate::flag_lang(ru));
    let width = control::FIELD_MIN_W + space::XL;
    let hl_text = msg(ru, "sheets.split.height", &[]);
    let hl = ui.label(&hl_text);
    let h = NumberField::new(("sheet.split.h", pid), &mut b.max_h, nf)
        .labelled_by(hl.id, &hl_text)
        .range(0.0, 1000.0)
        .unit(mm)
        .width(width)
        .show(ui, th);
    bar_tip(h.response.clone(), th, ru, Item::Split);
    let gl_text = msg(ru, "sheets.split.gap", &[]);
    let gl = ui.label(&gl_text);
    let g = NumberField::new(("sheet.split.g", pid), &mut b.gap, nf)
        .labelled_by(gl.id, &gl_text)
        .decimals(1)
        .step(0.5)
        .range(0.0, 100.0)
        .unit(mm)
        .width(width)
        .show(ui, th);
    if (h.committed || g.committed) && b != cur {
        if let Err(e) = op_in(ed, ru, move |m| m.set_schedule_split(pid, b)) {
            ed.say(Severity::Error, e);
        }
    }
    let editing = h.response.has_focus() || g.response.has_focus();
    st.split_buf = editing.then_some((pid, b));
    let can = match st.split_can {
        Some((at, can)) if at == (pid, ed.revision) => can,
        _ => parts_for(ed, st.active, pid).is_some(),
    };
    st.split_can = Some(((pid, ed.revision), can));
    let label = msg(ru, "sheets.split.sheets", &[]);
    if can && ddc_ui::widgets::Button::secondary(&label).show(ui, th).clicked() {
        onto_new_sheets(st, ed, ru, pid);
    }
}

/// The parts of the whole table placed as `pid`; a part is not cut again.
fn parts_for(ed: &Editor, from: Option<i64>, pid: i64) -> Option<(ddc_model::SheetDef, Vec<io::Part>)> {
    let key = ed.model.schedule_place_key(pid).ok().filter(|k| !k.contains('@'))?;
    let def = ed.model.sheet(from?).ok()?;
    let mut parts = with_doc_ctx(ed, |c| io::split_over(&ed.model, &def, &key, c)).filter(|p| !p.is_empty())?;
    // rows added later go on in the last part
    if let Some(last) = parts.last_mut().filter(|p| p.key != key) {
        if let Some(cut) = last.key.rfind('-') {
            last.key.truncate(cut + 1);
            last.key.push_str("99999");
        }
    }
    Some((def, parts))
}

/// A table put onto new sheets like this one, right after it, cut between rows and columns as a
/// drawing set cuts it: one undo step.
fn onto_new_sheets(st: &mut Sheets, ed: &mut Editor, ru: bool, pid: i64) {
    let Some((from, (mut def, parts))) = st.active.and_then(|f| Some((f, parts_for(ed, Some(f), pid)?))) else { return };
    def.fields.remove(ddc_model::DSET_FIELD);
    let before: Vec<i64> = ed.model.sheets().unwrap_or_default().iter().map(|s| s.0).collect();
    let done = op_in(ed, ru, move |m| {
        let mut made = vec![];
        for page in 0..=parts.iter().map(|p| p.page).max().unwrap_or(0) {
            let mut d = def.clone();
            d.number = m.next_sheet_number()?;
            let taken: Vec<String> = m.sheets()?.into_iter().map(|s| s.1.name).collect();
            d.name = (2..).map(|k| format!("{} {k}", def.name)).find(|n| !taken.contains(n)).unwrap_or_default();
            let sheet = m.add_sheet(&d)?;
            made.push(sheet);
            for p in parts.iter().filter(|p| p.page == page) {
                m.add_schedule_place(&SchedulePlace { sheet, schedule: p.key.clone(), pos: p.pos })?;
            }
        }
        let mut order: Vec<i64> = m.sheets()?.into_iter().map(|s| s.0).filter(|s| !made.contains(s)).collect();
        let after = order.iter().position(|s| *s == from).map_or(order.len(), |k| k + 1);
        order.splice(after..after, made);
        m.reorder_sheets(&order)?;
        m.delete_sheet_items(&[], &[pid])
    });
    if let Err(e) = done {
        ed.say(Severity::Error, e);
        return;
    }
    let all = ed.model.sheets().unwrap_or_default();
    if let Some((id, d)) = all.into_iter().find(|s| !before.contains(&s.0)) {
        open_sheet(st, id);
        ed.say(Severity::Info, msg(ru, "sheets.move.done", &[("number", &d.number)]));
    }
}

/// The levels the selected schedule lists: the whole building or the ticked ones.
fn scope_menu(ui: &mut egui::Ui, ed: &mut Editor, ru: bool, pid: i64) {
    use schedule::Scope;
    let Ok(key) = ed.model.schedule_place_key(pid) else { return };
    // the part of the rows and the total line stay as they are
    let (head, tail) = key.split_at(key.find(['#', '@']).unwrap_or(key.len()));
    let (base, scope) = match schedule::split_scope(head) {
        (b, Some(s)) => (b, Some(s)),
        _ => (head, None),
    };
    let lang = crate::flag_lang(ru);
    let (scope, words) = match Cat::ALL.into_iter().find(|c| schedule_key(*c) == base && c.of_level()) {
        Some(c) => {
            let s = scope.unwrap_or_else(|| schedule::Scope::placed(ed, c));
            let words = s.words(ed, lang);
            (s, words)
        }
        None => {
            let defs = schedule::views::list(ed);
            let Some(def) = schedule::views::find_key(&defs, base) else { return };
            let kept = scope.or_else(|| (!def.levels.is_empty()).then(|| def.scope()));
            let words = schedule::multi::scope_words(ed, &def.cats, kept.as_ref(), lang);
            (kept.unwrap_or_else(|| def.cats.first().map_or(Scope::Building, |&c| Scope::placed(ed, c))), words)
        }
    };
    let levels: Vec<(i64, String)> = ed.levels().into_iter().map(|l| (l.0, l.1)).collect();
    ui.label(msg(ru, "shv.scope", &[]));
    let Some(s) = schedule::ui::toolbar::scope_menu(ui, lang, &words, &words, &levels, &scope) else { return };
    let key = format!("{base}{}{}{tail}", schedule::SCOPE_MARK, s.suffix());
    if let Err(e) = op_in(ed, ru, move |m| m.set_schedule_place_key(pid, &key)) {
        ed.say(Severity::Error, e);
    }
}

fn place_window(ctx: &egui::Context, ed: &mut Editor, ru: bool, sheet: i64, p: &mut Place) -> bool {
    let items = place_items(ed, ru);
    let th = ddc_ui::theme::of(ctx);
    let mut keep = true;
    let mut open = true;
    kit::Dialog::new(
        "sheet_place_view",
        tr(ru, "shv.place_view"),
        kit::DialogSize::Confirm,
    )
    .open(&mut open)
    .show(ctx, |ui| {
        if items.is_empty() {
            kit::empty_note(
                ui,
                tr(ru, "shv.no_views_to_place"),
                Some(tr(ru, "shv.create_a_plan_a_section_or_a_sched")),
            );
        }
        egui::ScrollArea::vertical()
            .max_height(LIST_H)
            .show(ui, |ui| {
                for (i, (_, label, on)) in items.iter().enumerate() {
                    let right = if on.is_empty() {
                        String::new()
                    } else {
                        format!("{} {on}", tr(ru, "shv.on_sheet"))
                    };
                    if row(ui, &th, label, &right, p.pick == i, space::SM, Sense::click()).clicked()
                    {
                        p.pick = i;
                    }
                }
            });
        ui.add_space(space::SM);
        ui.horizontal(|ui| {
            ui.label(tr(ru, "shv.scale"));
            let u = ed.tool.units;
            let vals = scale_choices(0.0, true, u);
            let labels: Vec<String> = vals.iter().map(|s| offered_label(*s, ru, u)).collect();
            let names: Vec<&str> = labels.iter().map(String::as_str).collect();
            let mut i = vals.iter().position(|s| *s == p.scale).unwrap_or(0);
            let r = ddc_ui::widgets::field::in_row_named(tr(ru, "shv.scale"), || ddc_ui::widgets::dropdown(ui, &th, "sheet.place.scale", &mut i, &names, None));
            if r.changed() {
                p.scale = vals[i];
            }
        });
        kit::dialog_footer(ui, |ui| {
            let why =
                items
                    .is_empty()
                    .then_some(tr(ru, "shv.no_views_to_place"));
            if kit::primary_action(ui, tr(ru, "shv.place"), why) {
                if let Some((pl, ..)) = items.get(p.pick) {
                    if let Err(e) = with(|st| place_free(st, ed, sheet, pl, p.scale)) {
                        ed.say(Severity::Error, e);
                    }
                }
            }
            if kit::cancel_button(ui, tr(ru, "shv.close")).clicked() {
                keep = false;
            }
        });
    });
    keep && open
}

impl Sets {
    fn new(ed: &Editor, ru: bool) -> Self {
        let first = ed
            .model
            .sheet_sets()
            .ok()
            .and_then(|v| v.into_iter().next());
        match first {
            Some((id, name, members)) => Sets {
                cur: Some(id),
                name,
                members,
                err: String::new(),
                ask_delete: false,
            },
            None => Sets::blank(ed, ru),
        }
    }
    fn blank(ed: &Editor, ru: bool) -> Self {
        Sets {
            cur: None,
            name: msg(ru, "sheets.default_set", &[]),
            members: ed
                .model
                .sheets()
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.0)
                .collect(),
            err: String::new(),
            ask_delete: false,
        }
    }
}

fn sets_window(ctx: &egui::Context, ed: &mut Editor, ru: bool, s: &mut Sets) -> bool {
    let sets = ed.model.sheet_sets().unwrap_or_default();
    let sheets = ed.model.sheets().unwrap_or_default();
    let th = ddc_ui::theme::of(ctx);
    let mut keep = true;
    let mut open = true;
    kit::Dialog::new(
        "sheet_sets",
        tr(ru, "shv.sheet_sets"),
        kit::DialogSize::Form,
    )
    .size([480.0, 0.0])
    .open(&mut open)
    .show(ctx, |ui| {
        ui.horizontal_top(|ui| {
            crate::ui_kit::column(ui, |ui| {
                ui.set_width(control::DROPDOWN_W);
                for (id, name, m) in &sets {
                    if row(ui, &th, name, &m.len().to_string(), s.cur == Some(*id), space::SM, Sense::click())
                        .clicked()
                    {
                        *s = Sets {
                            cur: Some(*id),
                            name: name.clone(),
                            members: m.clone(),
                            err: String::new(),
                            ask_delete: false,
                        };
                    }
                }
                if ddc_ui::widgets::Button::quiet(tr(ru, "shv.new_set"))
                    .small()
                    .tooltip(tr(ru, "sheet_place.new_set_tip"), "")
                    .show(ui, &th)
                    .clicked()
                {
                    *s = Sets::blank(ed, ru);
                }
                let number = msg(ru, "sheet_num.open", &[]);
                if ddc_ui::widgets::Button::quiet(&number).small().show(ui, &th).clicked() {
                    // the ticked sheets, in project order
                    let ids = sheets.iter().map(|x| x.0).filter(|i| s.members.contains(i)).collect();
                    open_numbers(ed, ids);
                }
                let layers = msg(ru, "dwg_layers.open", &[]);
                if ddc_ui::widgets::Button::quiet(&layers).small().show(ui, &th).clicked() {
                    open_layers(ed, ru);
                }
            });
            ddc_ui::widgets::vdivider(ui, &th, LIST_H);
            crate::ui_kit::column(ui, |ui| {
                ui.horizontal(|ui| {
                    let nl = ui.label(tr(ru, "shv.name"));
                    ddc_ui::widgets::TextField::new(&mut s.name)
                        .labelled_by(nl.id, tr(ru, "shv.name"))
                        .id_salt("sheet.set.name")
                        .show(ui, &th);
                });
                egui::ScrollArea::vertical()
                    .max_height(LIST_H)
                    .show(ui, |ui| {
                        if sheets.is_empty() {
                            kit::empty_note(
                                ui,
                                tr(ru, "shv.the_project_has_no_sheets"),
                                None,
                            );
                        }
                        for (id, d) in &sheets {
                            let mut on = s.members.contains(id);
                            if ddc_ui::widgets::checkbox(
                                ui,
                                &th,
                                &mut on,
                                &format!("{}  {}", d.number, d.name),
                            )
                            .changed()
                            {
                                if on {
                                    s.members.push(*id);
                                } else {
                                    s.members.retain(|x| x != id);
                                }
                            }
                        }
                    });
            });
        });
        if !s.err.is_empty() {
            kit::error_note(ui, &s.err);
        }
        let mut del = None;
        if s.ask_delete && s.cur.is_some() {
            // the destructive step asks first and names what goes
            let q = msg(ru, "sheet_tools.sets.delete_ask", &[("name", s.name.trim())]);
            kit::warn_note(ui, q);
        }
        let (cur, asking) = (s.cur, s.ask_delete);
        let mut ask = asking;
        let left = |ui: &mut egui::Ui| {
            let Some(id) = cur else { return };
            if asking {
                if kit::confirm_danger_button(ui, tr(ru, "shv.delete_set"), true).clicked() {
                    del = Some(id);
                }
                if kit::cancel_button(ui, tr(ru, "sheet_tools.keep")).clicked() {
                    ask = false;
                }
            } else if kit::danger_button(ui, tr(ru, "shv.delete_set"), true).clicked() {
                ask = true;
            }
        };
        kit::dialog_footer_split(ui, left, |ui| {
            let why = s.name.trim().is_empty().then_some(tr(ru, "shv.enter_a_set_name"));
            if kit::primary_action(ui, tr(ru, "shv.save"), why) {
                // set order follows the sheet order in the project
                let members: Vec<i64> = sheets
                    .iter()
                    .map(|x| x.0)
                    .filter(|i| s.members.contains(i))
                    .collect();
                let name = s.name.trim().to_string();
                let r = match s.cur {
                    Some(id) => op_in(ed, ru, move |m| m.update_sheet_set(id, &name, &members)),
                    None => op_in(ed, ru, move |m| m.add_sheet_set(&name, &members).map(|_| ())),
                };
                match r {
                    Ok(()) => {
                        s.err.clear();
                        if s.cur.is_none() {
                            s.cur = ed.model.sheet_sets().ok().and_then(|v| {
                                v.into_iter().find(|x| x.1 == s.name.trim()).map(|x| x.0)
                            });
                        }
                    }
                    Err(e) => s.err = e,
                }
            }
            if kit::cancel_button(ui, tr(ru, "shv.close")).clicked() {
                keep = false;
            }
        });
        s.ask_delete = ask && s.cur == cur;
        if let Some(id) = del {
            match op_in(ed, ru, move |m| m.delete_sheet_set(id)) {
                Ok(()) => *s = Sets::new(ed, ru),
                Err(e) => s.err = e,
            }
        }
    });
    keep && open
}

/// "Sheets" section of the browser: sheets, viewports of the active sheet, what to place, sets.
pub fn browser(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    cat: &Catalog,
    ed: &mut Editor,
    query: &str,
) {
    with(|st| browser_in(ui, th, icons, cat, ed, st, query));
}

/// Row of the project browser on the shared row system (one height, one icon and label x).
fn brow(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    icon: Option<&str>,
    (text, right): (&str, &str),
    (on, depth, sense): (bool, u16, Sense),
) -> egui::Response {
    crate::shell::panels::browser_sec::row(ui, th, icons, icon, text, right, on, depth, sense)
}

fn row(
    ui: &mut egui::Ui,
    th: &Theme,
    text: &str,
    right: &str,
    on: bool,
    indent: f32,
    sense: Sense,
) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, control::HIT_MIN), sense);
    let fg = ddc_ui::widgets::paint_state(ui, th, r, &resp, on);
    let p = ui.painter();
    p.text(
        r.left_center() + egui::vec2(indent, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        th.font(if on { Role::BodyStrong } else { Role::Body }),
        if on { th.c("accent") } else { fg },
    );
    if !right.is_empty() {
        p.text(
            r.right_center() - egui::vec2(space::SM, 0.0),
            egui::Align2::RIGHT_CENTER,
            right,
            th.font(Role::Numeric),
            th.c("text.secondary"),
        );
    }
    resp
}

fn browser_in(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    cat: &Catalog,
    ed: &mut Editor,
    st: &mut Sheets,
    query: &str,
) {
    let ru = cat.lang == Lang::Ru;
    // sheet list and viewport counts are read once per (revision, total_changes), not every frame
    let rk = ed.cache_key();
    let ck = egui::Id::new("ddc.browser.sheets");
    type Cached = ((u64, u64), Vec<(i64, ddc_model::SheetDef)>, Vec<(i64, usize)>);
    let (mut sheets, counts) = match ui.data(|d| d.get_temp::<Cached>(ck)).filter(|c| c.0 == rk) {
        Some(c) => (c.1, c.2),
        None => {
            let s = ed.model.sheets().unwrap_or_default();
            let n: Vec<(i64, usize)> = s
                .iter()
                .map(|(id, _)| (*id, ed.model.viewports(*id).map(|v| v.len()).unwrap_or(0)))
                .collect();
            ui.data_mut(|d| d.insert_temp(ck, (rk, s.clone(), n.clone())));
            (s, n)
        }
    };
    let q = query.trim().to_lowercase();
    if !q.is_empty() {
        sheets.retain(|(_, d)| {
            format!("{} {}", d.number, d.name)
                .to_lowercase()
                .contains(&q)
        });
        if sheets.is_empty() {
            return;
        }
    }
    let head = cat.t("browser.sheets");
    let sec = crate::shell::panels::browser_sec::section(
        ui,
        th,
        &head,
        &head,
        Some(sheets.len()),
        Some(tr(ru, "sheet_place.new_sheet_tip")),
    );
    if sec.add {
        st.props = Some(Props::new_with(ed, ru, st.active));
    }
    if sec.open {
        // 0 open, 1 properties, 2 up, 3 down, 4 delete
        let mut act: Option<(i64, u8)> = None;
        let mut carry: Option<(i64, PlacedKind, i64)> = None;
        for (id, d) in &sheets {
            let on = st.active == Some(*id);
            let n = counts.iter().find(|c| c.0 == *id).map_or(0, |c| c.1);
            let r = brow(
                ui,
                th,
                icons,
                Some("sheet"),
                (format!("{}  {}", d.number, d.name).as_str(), n.to_string().as_str()),
                (on, 0, Sense::click()),
            );
            if r.clicked() || r.double_clicked() {
                act = Some((*id, 0));
            }
            r.context_menu(|ui| {
                for (k, label) in [
                    (0, tr(ru, "shv.open").to_string()),
                    (1, tr(ru, "shv.properties").to_string()),
                    (2, tr(ru, "shv.move_up").to_string()),
                    (3, tr(ru, "shv.move_down").to_string()),
                    (5, msg(ru, "sheets.dup.menu_views", &[])),
                    (6, msg(ru, "sheets.dup.menu_title", &[])),
                    (4, tr(ru, "shv.delete").to_string()),
                ] {
                    let tone = sheet_menu_tone(k);
                    if tone == MenuTone::Danger {
                        // destructive item: error ink, set apart from the neutral ones
                        menu_divider(ui, th);
                    }
                    let icon = crate::ctx_menu::verb_icon(sheet_menu_verb(k));
                    if menu_item_icon(ui, th, icon, &label, "", tone, true).clicked() {
                        act = Some((*id, k));
                        ui.close();
                    }
                }
            });
            if on {
                for (vid, v) in ed.model.viewports(*id).unwrap_or_default() {
                    let kind = PlacedKind::Viewport(vid);
                    let name = if v.title.is_empty() {
                        tr(ru, "shv.view").to_string()
                    } else {
                        v.title.clone()
                    };
                    let r = brow(
                        ui,
                        th,
                        icons,
                        Some("plan-view"),
                        (name.as_str(), offered_label(v.scale, ru, ed.tool.units).as_str()),
                        (st.sel.contains(&kind), 1, Sense::click()),
                    );
                    if r.clicked() {
                        st.sel = vec![kind];
                    }
                    if r.double_clicked() {
                        st.active_vp = Some(vid);
                    }
                    let to = other_sheets(ed, *id);
                    if !to.is_empty() {
                        r.context_menu(|ui| carry = move_menu(ui, th, ru, &to).map(|t| (*id, kind, t)).or(carry));
                    }
                }
                for (pid, p) in ed.model.schedule_places(*id).unwrap_or_default() {
                    let kind = PlacedKind::Schedule(pid);
                    let name = item_title(ed, &p.schedule, ru);
                    let sel = st.sel.contains(&kind);
                    let icon = Some("table");
                    let it = (&*name, tr(ru, "shv.schedule_2"));
                    let r = brow(ui, th, icons, icon, it, (sel, 1, Sense::click()));
                    if r.clicked() {
                        st.sel = vec![kind];
                    }
                    let to = other_sheets(ed, *id);
                    if !to.is_empty() {
                        r.context_menu(|ui| carry = move_menu(ui, th, ru, &to).map(|t| (*id, kind, t)).or(carry));
                    }
                }
            }
        }
        // empty or not: one quiet add row, never a block
        let tip = tr(ru, "sheet_place.new_sheet_tip");
        if crate::shell::panels::browser_sec::add_row(ui, th, tr(ru, "shv.new_sheet"), tip) {
            st.props = Some(Props::new_with(ed, ru, st.active));
        }
        if let Some((from, kind, to)) = carry {
            move_to_sheet(st, ed, ru, from, &[kind], to);
        }
        match act {
            Some((id, 0)) => open_sheet(st, id),
            Some((id, 1)) => {
                if let Ok(d) = ed.model.sheet(id) {
                    st.props = Some(Props::load(ed, d, Some(id)));
                }
            }
            Some((id, k @ (2 | 3))) => {
                let dl = if k == 2 { -1 } else { 1 };
                if let Err(e) = op_in(ed, ru, move |m| m.move_sheet(id, dl)) {
                    ed.say(Severity::Error, e);
                }
            }
            Some((id, k @ (5 | 6))) => match dup_op(ed, ru, id, k == 5) {
                Ok(n) => {
                    open_sheet(st, n);
                    let m = dup_message(ed, ru, id, n);
                    ed.say(Severity::Info, m);
                }
                Err(e) => ed.say(Severity::Error, e),
            },
            Some((id, _)) => ask_delete(ed, st, id),
            None => {}
        }
    }
    if let Some(sheet) = st.active {
        let head = cat.t("browser.place");
        let items = place_items(ed, ru);
        let sec = crate::shell::panels::browser_sec::section(
            ui,
            th,
            &head,
            &head,
            Some(placeable_view_count(&items)),
            None,
        );
        if sec.open {
            for (pl, label, on) in items {
                let it = (&*label, &*on);
                let r = brow(ui, th, icons, None, it, (false, 0, Sense::click_and_drag()));
                r.dnd_set_drag_payload(pl.clone());
                if r.dragged() {
                    if let Some(p) = ui.ctx().pointer_latest_pos() {
                        egui::Area::new(egui::Id::new("sheet.dnd"))
                            .order(egui::Order::Tooltip)
                            .fixed_pos(p + egui::vec2(14.0, 8.0))
                            .interactable(false)
                            .show(ui.ctx(), |ui| {
                                egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(&label));
                            });
                    }
                }
                let r = r.on_hover_text(tr(ru, "shv.drag_onto_the_sheet_or_double_clic"));
                if r.double_clicked() {
                    if let Err(e) = place_free(st, ed, sheet, &pl, 0.0) {
                        ed.say(Severity::Error, e);
                    }
                }
            }
        }
    }
    let sets = ed.model.sheet_sets().unwrap_or_default();
    let head = cat.t("browser.sheet_sets");
    let open = !sheets.is_empty()
        && crate::shell::panels::browser_sec::section(
            ui,
            th,
            &head,
            &head,
            Some(sets.len()),
            None,
        )
        .open;
    if open {
        for (id, name, m) in &sets {
            let r = brow(
                ui,
                th,
                icons,
                None,
                (name.as_str(), m.len().to_string().as_str()),
                (false, 0, Sense::click()),
            );
            if r.double_clicked() {
                st.sets = Some(Sets {
                    cur: Some(*id),
                    name: name.clone(),
                    members: m.clone(),
                    err: String::new(),
                    ask_delete: false,
                });
            }
            r.context_menu(|ui| {
                let print_icon = crate::ctx_menu::verb_icon("print");
                if menu_item_icon(ui, th, print_icon, tr(ru, "shv.print"), "", MenuTone::Normal, true)
                    .clicked()
                {
                    let mut p = Print::opened(st.active, st.print_last.as_ref(), ed.project_id());
                    p.range = 3;
                    p.set = Some(*id);
                    st.print = Some(p);
                    ui.close();
                }
                let edit_icon = crate::ctx_menu::verb_icon("edit");
                if menu_item_icon(ui, th, edit_icon, tr(ru, "shv.edit"), "", MenuTone::Normal, true)
                    .clicked()
                {
                    st.sets = Some(Sets {
                        cur: Some(*id),
                        name: name.clone(),
                        members: m.clone(),
                        err: String::new(),
                        ask_delete: false,
                    });
                    ui.close();
                }
            });
        }
        let r = ddc_ui::widgets::Button::quiet(tr(ru, "shv.new_set")).small().show(ui, th);
        if ddc_ui::widgets::rich_tooltip(r, th, tr(ru, "sheet_place.new_set_tip"), "", "").clicked() {
            st.sets = Some(Sets::blank(ed, ru));
        }
    }
}

/// What "Sheets per level" adds: a plan sheet for each level whose plan is on no sheet, modelled
/// on sheet `model` (the open one for the command); the assistant's `create_views` adds the same.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelSheets {
    pub levels: Vec<i64>,
    pub tpl: SheetDef,
    pub scale: f64,
    pub center: (f64, f64),
    pub set: String,
    /// Crop of each level's plan: the building without the site around it, as a placed view has.
    pub crops: Vec<Option<[f64; 4]>>,
}

impl LevelSheets {
    /// The model call of the command: one undo step; the new sheets.
    pub fn add(&self, m: &mut ddc_model::Model) -> Result<Vec<i64>, ddc_model::Error> {
        m.atomic("sheet_add_plan_set", |m| self.add_in(m))
    }

    /// The same settings for the one level `id`.
    pub(crate) fn for_level(&self, id: i64) -> Self {
        Self { levels: vec![id], ..self.clone() }
    }

    /// The same inside a transaction the caller holds (an assistant plan's Apply).
    pub fn add_in(&self, m: &mut ddc_model::Model) -> Result<Vec<i64>, ddc_model::Error> {
        let set = self.set.trim();
        if set.is_empty() {
            return Err(ddc_model::Error::Invalid("sheet set name is empty".into()));
        }
        let sheets = m.plan_sheets_into_set(set, &self.tpl, &self.levels, self.scale, self.center)?.1;
        for (sheet, crop) in sheets.iter().zip(&self.crops) {
            if crop.is_none() {
                continue;
            }
            for (id, mut v) in m.viewports(*sheet)? {
                v.crop = *crop;
                m.update_viewport(id, &v)?;
            }
        }
        Ok(sheets)
    }
}

fn level_plan(level: i64) -> ViewRef {
    ViewRef::Plan { level, cut: DEFAULT_CUT }
}

/// The set level sheets go into: the one there already, also when it was named in another
/// language of the program, so a second run never starts a second set.
fn levels_set(ed: &Editor, ru: bool) -> String {
    let names: Vec<String> = Lang::ALL.iter().map(|l| msg_in(*l, "sheets.levels_set", &[])).collect();
    let sets = ed.model.sheet_sets().unwrap_or_default();
    let own = msg(ru, "sheets.levels_set", &[]);
    if sets.iter().any(|s| s.1 == own) {
        return own;
    }
    sets.into_iter().map(|s| s.1).find(|n| names.contains(n)).unwrap_or(own)
}

/// Title block, paper and first number of new level sheets, modelled on sheet `model`.
fn levels_tpl(ed: &Editor, ru: bool, model: Option<i64>) -> (SheetDef, (f64, f64)) {
    let mut tpl = Props::new_with(ed, ru, model).def;
    tpl.name = tr(ru, "shv.plan").into();
    let paper = io::paper_size(&tpl.paper, tpl.landscape).unwrap_or((420.0, 297.0));
    (tpl, paper)
}

/// The sheets "Sheets per level" would add now; None when every level's plan is on a sheet.
pub fn level_sheets(ed: &Editor, ru: bool, model: Option<i64>) -> Option<LevelSheets> {
    let levels: Vec<i64> = ed.levels().into_iter().map(|l| l.0).filter(|l| on_no_sheet(ed, *l)).collect();
    if levels.is_empty() {
        return None;
    }
    let (_, paper) = levels_tpl(ed, ru, model);
    let scale = levels.iter().map(|l| auto_scale(ed, level_plan(*l), paper)).fold(0.0, f64::max);
    Some(level_sheets_at(ed, ru, model, levels, scale))
}

fn on_no_sheet(ed: &Editor, level: i64) -> bool {
    ed.model.placements(level_plan(level)).map_or(true, |p| p.is_empty())
}

/// Sheets for the given levels at 1:`scale`.
fn level_sheets_at(ed: &Editor, ru: bool, model: Option<i64>, levels: Vec<i64>, scale: f64) -> LevelSheets {
    let (tpl, paper) = levels_tpl(ed, ru, model);
    let center = free_center(paper.0, paper.1);
    let crops = levels.iter().map(|l| level_crop(ed, &tpl, *l, scale, center)).collect();
    LevelSheets { levels, tpl, scale, center, set: levels_set(ed, ru), crops }
}

fn level_crop(ed: &Editor, tpl: &SheetDef, level: i64, scale: f64, center: (f64, f64)) -> Option<[f64; 4]> {
    let view = level_plan(level);
    framing(ed, tpl, &ViewportDef { sheet: 0, view, scale, center, crop: None, title: String::new() })
}

/// The sheet a level at elevation `z` that does not exist yet will get, see [`LevelSheets::for_level`]: at the scale
/// of the level plans already on sheets, else the one that fits the current level. Its plan is
/// still empty, so it is cropped to the building as the nearest level shows it.
pub(crate) fn new_level_sheet(ed: &Editor, ru: bool, z: f64) -> LevelSheets {
    let model = active();
    let last = "SELECT scale FROM viewport WHERE level IS NOT NULL ORDER BY id DESC LIMIT 1";
    let scale = ed.model.sql().query_row(last, [], |r| r.get::<_, f64>(0)).ok();
    let scale = scale.unwrap_or_else(|| auto_scale(ed, level_plan(ed.level), levels_tpl(ed, ru, model).1));
    let mut plan = level_sheets_at(ed, ru, model, vec![], scale);
    let mut near = ed.levels();
    near.sort_by(|a, b| (a.2 - z).abs().total_cmp(&(b.2 - z).abs()));
    plan.crops = vec![near.iter().find_map(|l| level_crop(ed, &plan.tpl, l.0, scale, plan.center))];
    plan
}

/// "Sheets per level" modelled on sheet `model`, as one undo step; the new sheets (empty when
/// every level's plan is on a sheet already).
pub fn add_level_sheets(ed: &mut Editor, ru: bool, model: Option<i64>) -> Result<Vec<i64>, String> {
    match level_sheets(ed, ru, model) {
        Some(plan) => add_sheets(ed, ru, plan),
        None => Ok(vec![]),
    }
}

/// The sheets of `plan` as one undo step; their ids.
fn add_sheets(ed: &mut Editor, ru: bool, plan: LevelSheets) -> Result<Vec<i64>, String> {
    let before: Vec<i64> = ed
        .model
        .sheets()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.0)
        .collect();
    op_in(ed, ru, move |m| plan.add(m).map(|_| ()))?;
    let sheets = ed.model.sheets().unwrap_or_default();
    Ok(sheets.into_iter().map(|s| s.0).filter(|i| !before.contains(i)).collect())
}

fn cmd_new(app: &mut EditorApp) {
    let ru = app.sh.cat.lang == Lang::Ru;
    let p = Props::new_with(&app.ed, ru, active());
    with(|s| s.props = Some(p));
}

/// The open sheet; if there is none, a hint and the new-sheet window.
fn active_or_new(app: &mut EditorApp) -> Option<i64> {
    let id = active();
    if id.is_none() {
        // a project with sheets: take the first, nothing to ask; without: the "new sheet"
        // window is the answer, the hint goes to the status line instead of a second toast
        if let Some((first, _)) = app.ed.model.sheets().ok().and_then(|v| v.into_iter().next()) {
            open(first);
            return Some(first);
        }
        let ru = app.sh.cat.lang == Lang::Ru;
        app.ed.status = Some(tr(ru, "shv.open_a_sheet_or_create_one").to_string());
        cmd_new(app);
    }
    id
}

fn cmd_place(app: &mut EditorApp) {
    if active_or_new(app).is_some() {
        with(|s| s.place = Some(Place::default()));
    }
}

/// Top-left corner of a new table: the first top-left spot that does not overlap placed items.
fn free_spot(w: f64, h: f64, placed: &[[f64; 4]]) -> (f64, f64) {
    const SIZE: (f64, f64) = (100.0, 60.0);
    let hits = |x: f64, y: f64| {
        placed
            .iter()
            .any(|r| x < r[0] + r[2] && x + SIZE.0 > r[0] && y - SIZE.1 < r[1] + r[3] && y > r[1])
    };
    let mut y = h - 15.0;
    while y - SIZE.1 >= 15.0 {
        let mut x = 30.0;
        while x + SIZE.0 <= w - 10.0 {
            if !hits(x, y) {
                return (x, y);
            }
            x += 40.0;
        }
        y -= 40.0;
    }
    (30.0, h - 15.0)
}

/// Where "Place sheet list" puts the list on `sheet`: the first free spot from the top left.
pub fn sheet_list_spot(ed: &Editor, sheet: i64) -> (f64, f64) {
    let paper = paper_of(ed, sheet);
    let placed: Vec<[f64; 4]> = with(|st| composed(st, ed, sheet))
        .map(|c| c.placed.iter().map(|p| p.rect).collect())
        .unwrap_or_default();
    free_spot(paper.0, paper.1, &placed)
}

fn cmd_place_sheet_list(app: &mut EditorApp) {
    let Some(sheet) = active_or_new(app) else {
        return;
    };
    let ed = &mut app.ed;
    let at = sheet_list_spot(ed, sheet);
    let item = Payload::Schedule(io::SHEET_LIST.to_string());
    if let Err(e) = place(ed, sheet, &item, at, 0.0) {
        app.sh.toasts.push(Level::Error, e, None);
    }
}

fn cmd_place_legend(app: &mut EditorApp) {
    if active_or_new(app).is_none() {
        return;
    }
    let ru = app.sh.cat.lang == Lang::Ru;
    let pick = place_items(&app.ed, ru)
        .iter()
        .position(|i| matches!(&i.0, Payload::Schedule(k) if io::LEGENDS.contains(&k.as_str())))
        .unwrap_or(0);
    with(|s| s.place = Some(Place { pick, scale: 0.0 }));
}

fn cmd_issue(app: &mut EditorApp) {
    if app.ed.model.sheets().map(|v| v.is_empty()).unwrap_or(true) {
        offer_sheets(app);
        return;
    }
    let i = issue::Issue::opened(&app.ed, active(), with(|s| s.issue_last));
    with(|s| s.issue = Some(i));
}

/// The copy opens; the message says revisions are not copied.
/// "Duplicate sheet" on sheet `src`, as the command does on the open sheet: one undo step.
pub fn duplicate(ed: &mut Editor, src: i64, with_views: bool) -> Result<i64, String> {
    dup_op(ed, crate::ui_is_ru(), src, with_views)
}

fn duplicate_active(app: &mut EditorApp, with_views: bool) {
    let ru = app.sh.cat.lang == Lang::Ru;
    let Some(src) = active() else {
        let m = msg(ru, "sheets.dup.none", &[]);
        app.sh.toasts.push(Level::Warning, m, None);
        return;
    };
    match dup_op(&mut app.ed, ru, src, with_views) {
        Ok(n) => {
            with(|s| open_sheet(s, n));
            let m = dup_message(&app.ed, ru, src, n);
            app.sh.toasts.push(Level::Success, m, None);
        }
        Err(e) => app.sh.toasts.push(Level::Error, e, None),
    }
}

fn dup_message(ed: &Editor, ru: bool, src: i64, new: i64) -> String {
    let m = &ed.model;
    let views = m.viewports(new).map_or(0, |v| v.len());
    let sched = m.schedule_places(new).map_or(0, |v| v.len());
    let legends: i64 = m
        .sql()
        .query_row(
            "SELECT count(*) FROM anno_legend_place WHERE sheet=?1",
            [new],
            |r| r.get(0),
        )
        .unwrap_or(0);
    msg(
        ru,
        "sheets.dup.done",
        &[
            ("number", &m.sheet(new).map(|s| s.number).unwrap_or_default()),
            ("src", &m.sheet(src).map(|s| s.number).unwrap_or_default()),
            ("views", &views.to_string()),
            ("sched", &(sched as i64 + legends).to_string()),
        ],
    )
}

fn cmd_duplicate(app: &mut EditorApp) {
    duplicate_active(app, true);
}

fn cmd_duplicate_title(app: &mut EditorApp) {
    duplicate_active(app, false);
}

fn open_numbers(ed: &Editor, ids: Vec<i64>) {
    let new = NumbersWin::new(ed, ids.clone());
    with(|st| match &mut st.numbers {
        Some(w) => w.retake(ids),
        none => *none = Some(new),
    });
}

/// An open window keeps its edits.
fn open_layers(ed: &Editor, ru: bool) {
    if with(|st| st.layers.is_none()) {
        let w = LayersWin::new(ed, ru);
        with(|st| st.layers = Some(w));
    }
}

fn cmd_numbers(app: &mut EditorApp) {
    let all = app.ed.model.sheets().unwrap_or_default();
    open_numbers(&app.ed, all.into_iter().map(|s| s.0).collect());
}

fn cmd_layers(app: &mut EditorApp) {
    open_layers(&app.ed, app.sh.cat.lang == Lang::Ru);
}

fn cmd_sets(app: &mut EditorApp) {
    let s = Sets::new(&app.ed, app.sh.cat.lang == Lang::Ru);
    with(|st| st.sets = Some(s));
}

fn cmd_print(app: &mut EditorApp) {
    if app.ed.model.sheets().map(|v| v.is_empty()).unwrap_or(true) {
        offer_sheets(app);
        return;
    }
    with(|s| s.print = Some(Print::opened(s.active, s.print_last.as_ref(), app.ed.project_id())));
}

/// Plan sheets for every level with elements, at once: the assistant's `create_drawing_set`
/// with plans only, the same options and the same build.
pub const PLAN_SHEETS_CMD: &str = "view.plan_sheets";

/// The whole drawing set with the assistant's defaults, as `create_drawing_set` with no
/// options builds it: tags, axes, plans, sections, elevations, schedules; one undo step.
pub fn drawing_set_now(ed: &mut Editor, ui: Lang) -> Result<Vec<i64>, String> {
    drawing_set_at(ed, "", ui)
}

/// [`drawing_set_now`] for a stage; empty: the stage the project has, else permit.
pub fn drawing_set_at(ed: &mut Editor, stage: &str, ui: Lang) -> Result<Vec<i64>, String> {
    let a = match stage {
        "" => serde_json::json!({}),
        s => serde_json::json!({ "stage": s }),
    };
    let (o, _) = crate::ai::dset_tool::options_for(&ed.model, &a, ui.code())?;
    build_drawing_set(ed, o, ui)
}

/// The sheet ids `PLAN_SHEETS_CMD` made, in order; one undo step.
pub fn plan_sheets_now(ed: &mut Editor, ui: Lang) -> Result<Vec<i64>, String> {
    let a = serde_json::json!({ "stage": "basic", "sections": false, "elevations": false, "schedules": false });
    let (o, _) = crate::ai::dset_tool::options_for(&ed.model, &a, ui.code())?;
    build_drawing_set(ed, o, ui)
}

/// Print or a revision with no sheet to take: a way on instead of a dead end.
pub(crate) fn offer_sheets(app: &mut EditorApp) {
    let c = &app.sh.cat;
    let acts = vec![
        ddc_ui::notify::ToastAction::new(c.t("shv.no_sheets.make_plans"), PLAN_SHEETS_CMD, true),
        ddc_ui::notify::ToastAction::new(c.t("shv.no_sheets.new_sheet"), "view.sheet", false),
    ];
    let (title, why) = (c.t("shv.the_project_has_no_sheets"), c.t("shv.no_sheets.why"));
    app.sh.toasts.push_choice(Level::Warning, title, Some(why), acts);
}

fn cmd_plan_sheets(app: &mut EditorApp) {
    let made = plan_sheets_now(&mut app.ed, app.sh.cat.lang);
    let (c, toasts) = (&app.sh.cat, &mut app.sh.toasts);
    match made {
        Ok(ids) if !ids.is_empty() => {
            // the plans were asked for: the first plan sheet, not the set's general sheet
            let plan = |i: &i64| {
                app.ed.model.viewports(*i).is_ok_and(|v| v.iter().any(|(_, d)| matches!(d.view, ViewRef::Plan { .. })))
            };
            let first = ids.iter().copied().find(plan).unwrap_or(ids[0]);
            with(|st| open_sheet(st, first));
            let m = format!("{}: {}", c.t("shv.sheets_created"), ids.len());
            toasts.push_cmd(Level::Success, m, c.t("cmd.view.print_sheets"), "view.print_sheets");
        }
        Ok(_) => toasts.push(Level::Warning, c.t("shv.no_sheets.nothing"), None),
        Err(e) => toasts.push(Level::Error, e, None),
    }
}

pub fn register(app: &mut EditorApp) {
    assembly::register(app);
    app.register_command("view.sheet", cmd_new);
    app.register_command("view.place", cmd_place);
    app.register_command("view.sheet_set", cmd_sets);
    app.register_command("view.sheet_numbers", cmd_numbers);
    app.register_command("view.dwg_layers", cmd_layers);
    app.register_command("view.sheet_duplicate", cmd_duplicate);
    app.register_command("view.sheet_duplicate_title", cmd_duplicate_title);
    app.register_command("view.sheets_for_levels", levels_dlg::open);
    app.register_command("view.drawing_set", dset::cmd_drawing_set);
    app.register_command("view.print_sheets", cmd_print);
    app.register_command("data.export_pdf", cmd_print);
    app.register_command("view.issue_revision", cmd_issue);
    app.register_command(PLAN_SHEETS_CMD, cmd_plan_sheets);
    app.register_command("view.place_sheet_list", cmd_place_sheet_list);
    app.register_command("view.place_legend", cmd_place_legend);
}

/// Sheet windows and deferred navigation; called every frame.
pub fn windows(ctx: &egui::Context, app: &mut EditorApp) {
    let ru = app.sh.cat.lang == Lang::Ru;
    let (opened, open_view, open_dep) = with(|s| (std::mem::take(&mut s.opened), s.open_view.take(), s.open_dep.take()));
    if opened {
        app.view3d = false;
        app.section = None;
        app.ed.selection.clear();
    }
    match open_view {
        Some(ViewRef::Plan { level, .. }) => {
            deactivate();
            crate::dependent_ui::close();
            app.ed.set_level(level);
            if let Some(id) = open_dep {
                crate::dependent_ui::open(&mut app.ed, id);
            }
            app.view3d = false;
            app.section = None;
        }
        Some(ViewRef::View(id)) => {
            deactivate();
            app.open_view(id);
        }
        Some(ViewRef::View3d(id)) => {
            deactivate();
            app.view3d = true;
            app.section = None;
            crate::view3d::saved::apply(app, crate::view3d::Action::Restore(id));
        }
        None => {}
    }
    if let Some(mut p) = with(|s| s.props.take()) {
        match props_window(ctx, &mut app.ed, ru, &mut p) {
            None => with(|s| s.props = Some(p)),
            Some(Some(id)) => with(|s| open_sheet(s, id)),
            Some(None) => {}
        }
    }
    delete_window(ctx, &mut app.ed, ru);
    if let Some(mut p) = with(|s| s.place.take()) {
        if let Some(sheet) = active() {
            if place_window(ctx, &mut app.ed, ru, sheet, &mut p) {
                with(|s| s.place = Some(p));
            }
        }
    }
    if let Some(mut s) = with(|s| s.sets.take()) {
        if sets_window(ctx, &mut app.ed, ru, &mut s) {
            with(|st| st.sets = Some(s));
        }
    }
    if let Some(mut d) = with(|s| s.levels.take()) {
        if levels_dlg::window(ctx, app, ru, &mut d) {
            with(|s| s.levels = Some(d));
        }
    }
    if let Some(mut w) = with(|s| s.numbers.take()) {
        if numbers_ui::window(ctx, &mut app.ed, ru, &mut w) {
            with(|s| s.numbers = Some(w));
        }
    }
    if let Some(mut w) = with(|s| s.layers.take()) {
        if layers_ui::window(ctx, app, ru, &mut w) {
            with(|s| s.layers = Some(w));
        }
    }
    if let Some(mut p) = with(|s| s.print.take()) {
        if print_window(ctx, app, ru, &mut p) {
            with(|s| s.print = Some(p));
        } else {
            with(|s| s.print_last = Some(p.prefs(app.ed.project_id())));
        }
    }
    if let Some(mut e) = with(|s| s.stamp.take()) {
        if issue::stamp_window(ctx, &mut app.ed, ru, &mut e) {
            with(|s| s.stamp = Some(e));
        }
    }
    if let Some(mut i) = with(|s| s.issue.take()) {
        if issue::issue_window(ctx, app, ru, &mut i) {
            with(|s| s.issue = Some(i));
        } else {
            with(|s| s.issue_last = Some(i.target(app.ed.project_id())));
        }
    }
    if let Some(mut d) = with(|s| s.dset.take()) {
        if dset::dset_window(ctx, app, ru, &mut d) {
            with(|s| s.dset = Some(d));
        }
    }
    if let Some(mut d) = with(|s| s.stamp_tpl.take()) {
        if stamp_tpl::stamp_tpl_window(ctx, app, ru, &mut d) {
            with(|s| s.stamp_tpl = Some(d));
        }
    }
    if with(|s| std::mem::take(&mut s.open_project)) && !app.run("mgr.project_info") {
        let m = msg(ru, "sheets.project.missing", &[]);
        app.sh.toasts.push(Level::Warning, m, None);
    }
}

/// Screenshot scenarios `--sheet-demo canvas|active|print|props|sets`: a sheet with a plan, a section,
/// a door schedule and a revision; the second sheet is a 1:200 plan.
/// Scene of `--sheet-demo [canvas|active|print|props|sets]`; a bare flag (or one followed by
/// another flag) is the sheet canvas, not a silently empty plan.
pub fn demo_arg(argv: &[String]) -> Option<&str> {
    let i = argv.iter().position(|s| s == "--sheet-demo")?;
    Some(
        argv.get(i + 1)
            .filter(|v| !v.starts_with("--"))
            .map_or("canvas", |s| s.as_str()),
    )
}

pub fn demo(app: &mut EditorApp, what: &str) -> Result<(), String> {
    let names = crate::create_names::SheetDemoNames::new(&app.sh.cat);
    let (a, set_id, first_vp) = build_demo(&mut app.ed, &names)?;
    with(|st| {
        open_sheet(st, a);
        st.sel = first_vp.map(PlacedKind::Viewport).into_iter().collect();
        match what {
            "active" => st.active_vp = first_vp,
            "print" => {
                let mut p = Print::new(Some(a));
                p.range = 3;
                p.set = set_id;
                st.print = Some(p);
            }
            "props" => {}
            "sets" => {}
            _ => {}
        }
    });
    if what == "cloud" || what == "cloud_draw" {
        demo_cloud(&mut app.ed, a, what == "cloud_draw")?;
    }
    if what == "markups_views" {
        redline::demo_views(&mut app.ed, a)?;
        with(|st| st.active = None);
    }
    if matches!(what, "markups" | "markups_draw" | "markups_panel") {
        let ru = app.sh.cat.lang == Lang::Ru;
        let first = redline::demo(&mut app.ed, ru, a, what == "markups_draw")?;
        crate::issues_ui::show_markups(first, what == "markups_panel");
    }
    match what {
        "props" => {
            let d = app.ed.model.sheet(a).map_err(|e| e.to_string())?;
            let p = Props::load(&app.ed, d, Some(a));
            with(|st| st.props = Some(p));
        }
        "sets" => {
            let s = Sets::new(&app.ed, app.sh.cat.lang == Lang::Ru);
            with(|st| st.sets = Some(s));
        }
        _ => {}
    }
    Ok(())
}

/// The demo sheet with revisions A and B and a B cloud in its first plan view; `drawing` leaves a
/// cloud half drawn on the sheet instead.
fn demo_cloud(ed: &mut Editor, sheet: i64, drawing: bool) -> Result<(), String> {
    let rev = |mark: &str, date: &str, d: &str| ddc_model::Revision {
        mark: mark.into(),
        date: date.into(),
        description: d.into(),
        author: "AB".into(),
    };
    let revs = vec![rev("A", "01.12.26", "Issue"), rev("B", "06.12.26", "Stair moved")];
    op_in(ed, false, move |m| m.set_revisions(sheet, &revs))?;
    let vps = ed.model.viewports(sheet).map_err(|e| e.to_string())?;
    let Some((_, def)) = vps.into_iter().find(|v| matches!(v.1.view, ViewRef::Plan { .. })) else {
        return Ok(());
    };
    let ViewRef::Plan { level, .. } = def.view else { return Ok(()) };
    let e = io::view_drawing(&ed.model, &def).map(|d| io::extent(&d)).map_err(|e| e.to_string())?;
    let (w, h) = (e[2] - e[0], e[3] - e[1]);
    let ring = vec![
        (e[0] + w * 0.35, e[1] + h * 0.3),
        (e[0] + w * 0.65, e[1] + h * 0.3),
        (e[0] + w * 0.65, e[1] + h * 0.7),
        (e[0] + w * 0.35, e[1] + h * 0.7),
    ];
    if drawing {
        let (cx, cy) = (def.center.0, def.center.1);
        with(|st| st.cloud = Some(vec![[cx - 20.0, cy - 15.0], [cx + 20.0, cy - 15.0], [cx + 20.0, cy + 15.0]]));
        return Ok(());
    }
    let view = ddc_model::AnnoView::Plan(level);
    op_in(ed, false, move |m| m.add_revision_cloud(view, &ring, "B", None).map(|_| ()))
}

/// Builds demo sheets with names from `names`; returns the first sheet, the set and the first view.
pub(crate) fn build_demo(
    ed: &mut Editor,
    names: &crate::create_names::SheetDemoNames,
) -> Result<(i64, Option<i64>, Option<i64>), String> {
    let lv = ed
        .levels()
        .first()
        .map(|l| l.0)
        .ok_or_else(|| names.no_levels.clone())?;
    let mut s1 = SheetDef::new("A-101", &names.plan_section);
    s1.paper = "A2".into();
    for (k, v) in names.title_fields() {
        s1.fields.insert(k.into(), v.into());
    }
    let d1 = s1.clone();
    op(ed, move |m| m.add_sheet(&d1).map(|_| ()))?;
    let a = ed
        .model
        .sheets()
        .map_err(|e| e.to_string())?
        .last()
        .map(|s| s.0)
        .ok_or_else(|| names.no_sheet.clone())?;
    let paper = paper_of(ed, a);
    let plan = ViewRef::Plan {
        level: lv,
        cut: DEFAULT_CUT,
    };
    let scale = auto_scale(ed, plan, (paper.0 * 0.6, paper.1));
    place(
        ed,
        a,
        &Payload::View(plan, names.plan_view.clone()),
        (paper.0 * 0.3, paper.1 * 0.6),
        scale,
    )?;
    if let Some((sec, spec)) = ed.views.first().cloned() {
        let name = crate::editor::sec::display_name(&spec);
        place(
            ed,
            a,
            &Payload::View(ViewRef::View(sec), name),
            (paper.0 * 0.72, paper.1 * 0.68),
            scale,
        )?;
    }
    place(
        ed,
        a,
        &Payload::Schedule("doors".into()),
        (paper.0 * 0.58, paper.1 * 0.42),
        0.0,
    )?;
    let revs = vec![Revision {
        mark: "1".into(),
        date: names.revision_date.clone(),
        description: names.revision_description.clone(),
        author: names.revision_author.clone(),
    }];
    op(ed, move |m| m.set_revisions(a, &revs))?;
    let s2 = SheetDef::new("A-102", &names.site_plan);
    op(ed, move |m| m.add_sheet(&s2).map(|_| ()))?;
    let b = ed
        .model
        .sheets()
        .map_err(|e| e.to_string())?
        .last()
        .map(|s| s.0)
        .ok_or_else(|| names.no_sheet.clone())?;
    let pb = paper_of(ed, b);
    place(
        ed,
        b,
        &Payload::View(plan, names.site_plan.clone()),
        free_center(pb.0, pb.1),
        200.0,
    )?;
    let all = ed
        .model
        .sheets()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|s| s.0)
        .collect::<Vec<_>>();
    let set_name = names.set_name.clone();
    op(ed, move |m| m.add_sheet_set(&set_name, &all).map(|_| ()))?;
    ed.status = None;
    let set_id = ed
        .model
        .sheet_sets()
        .ok()
        .and_then(|v| v.first().map(|x| x.0));
    let first_vp = ed
        .model
        .viewports(a)
        .ok()
        .and_then(|v| v.first().map(|x| x.0));
    Ok((a, set_id, first_vp))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_exported_alone_keeps_its_place_in_the_project() {
        let mut ed = Editor::new_in_memory().unwrap();
        let ids: Vec<i64> = ["A-101", "A-102"]
            .iter()
            .map(|n| {
                let mut d = SheetDef::new(n, "s");
                d.standard = "gost".into();
                ed.model.add_sheet(&d).unwrap()
            })
            .collect();
        let words = |p: &ExportPage| {
            let text = |m: &Mark| if let Mark::Text { s, .. } = m { Some(s.clone()) } else { None };
            p.drawing.marks.iter().filter_map(|(_, m)| text(m)).collect::<Vec<_>>()
        };
        let both = export_pages(&ed, &ids).unwrap();
        let alone = export_pages(&ed, &ids[1..]).unwrap();
        assert_eq!(words(&alone[0]), words(&both[1]));
    }

    /// #74: a computed room perimeter prints to the millimetre, like the wall lengths beside it.
    #[test]
    fn printed_lengths_are_whole_millimetres() {
        use schedule::{Kind, Val};
        let p = printed_cell(&Val::N(42.087478), Kind::Len, Units::Metric);
        assert_eq!(p, schedule::fmt(&Val::N(42.087), Kind::Len, Units::Metric));
        assert!(!p.contains("478"), "{p}");
        assert_eq!(printed_cell(&Val::N(21.14), Kind::Len, Units::Metric), schedule::fmt(&Val::N(21.14), Kind::Len, Units::Metric));
        let area = Val::N(12.3456);
        assert_eq!(printed_cell(&area, Kind::Area, Units::Metric), schedule::fmt(&area, Kind::Area, Units::Metric));
    }

    fn placed(kind: PlacedKind, rect: [f64; 4]) -> io::Placed {
        io::Placed {
            kind,
            rect,
            model_c: [0.0, 0.0],
            scale: 100.0,
        }
    }

    #[test]
    fn snap_aligns_edges_and_centres() {
        let a = PlacedKind::Viewport(1);
        let ps = [
            placed(a, [10.0, 10.0, 50.0, 40.0]),
            placed(PlacedKind::Viewport(2), [100.0, 100.0, 60.0, 30.0]),
        ];
        // left edge to the left edge of the second viewport, 2 mm within tolerance
        let (d, g) = snap(&ps, &[a], [88.0, 0.4], [420.0, 297.0], 3.0);
        assert!((d[0] - 90.0).abs() < 1e-9, "{d:?}");
        assert!(g.iter().any(|x| x.0 && (x.1 - 100.0).abs() < 1e-9));
        // outside tolerance: no snapping ((70, 70) aligned the right edge with the other centre)
        let (d, g) = snap(&ps, &[a], [73.0, 67.0], [420.0, 297.0], 1.0);
        assert_eq!(d, [73.0, 67.0]);
        assert!(g.is_empty());
    }

    #[test]
    fn print_range_follows_choice() {
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        let b = ed.model.add_sheet(&SheetDef::new("A-102", "b")).unwrap();
        let s = ed.model.add_sheet_set("S", &[b]).unwrap();
        let mut p = Print::new(None);
        assert_eq!(p.range, 1);
        assert_eq!(p.ids(&ed), vec![a, b]);
        p.range = 2;
        p.chosen = vec![b, a];
        assert_eq!(p.ids(&ed), vec![a, b]);
        p.range = 3;
        p.set = Some(s);
        assert_eq!(p.ids(&ed), vec![b]);
    }

    #[test]
    fn a_view_comes_onto_a_sheet_at_its_own_scale() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        let view = ViewRef::Plan { level: ed.level, cut: DEFAULT_CUT };
        assert_eq!(own_scale(&ed.model, view), None, "nobody chose one yet");
        ed.model.set_anno_scale(ddc_model::AnnoView::Plan(ed.level), 75.0).unwrap();
        place(&mut ed, sheet, &Payload::View(view, "Plan".into()), (200.0, 150.0), 0.0).unwrap();
        place(&mut ed, sheet, &Payload::View(view, "Plan".into()), (300.0, 150.0), 20.0).unwrap();
        let scales: Vec<f64> = ed.model.viewports(sheet).unwrap().iter().map(|v| v.1.scale).collect();
        assert_eq!(scales, vec![75.0, 20.0], "a scale named at placement still wins");
    }

    #[test]
    fn a_dependent_view_is_placed_with_its_region_at_the_scale_of_the_plan() {
        let mut ed = Editor::new_in_memory().unwrap();
        let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        let id = ed.model.add_dependent_view(ed.level, "West", [0.0, 0.0, 6.0, 5.0]).unwrap();
        ed.model.set_anno_scale(ddc_model::AnnoView::Plan(ed.level), 25.0).unwrap();
        let item = place_items(&ed, false).into_iter().find(|i| matches!(i.0, Payload::Dependent(..))).unwrap();
        place(&mut ed, sheet, &item.0, (200.0, 150.0), 0.0).unwrap();
        let (vid, v) = ed.model.viewports(sheet).unwrap().remove(0);
        assert_eq!((v.crop, v.scale, v.title.as_str()), (Some([0.0, 0.0, 6.0, 5.0]), 25.0, "West"));
        assert_eq!(ed.model.viewport_dependent(vid).unwrap(), Some(id));
        let again = place_items(&ed, false).into_iter().find(|i| i.0 == item.0).unwrap();
        assert_eq!(again.2, "A-101", "the browser names the sheet it stands on");
        assert_eq!(fit_scale([0.0, 0.0, 6.0, 5.0], (420.0, 297.0)), 50.0);
    }

    #[test]
    fn place_group_counts_views_not_schedules() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.add_level("L1", 0.0).unwrap();
        ed.reload().unwrap();
        let items = place_items(&ed, false);
        let views = items.iter().filter(|i| matches!(i.0, Payload::View(..))).count();
        assert!(views >= 1 && views < items.len(), "schedules and legends are listed too");
        assert_eq!(placeable_view_count(&items), views);
    }

    #[test]
    fn place_items_offer_sheet_lists_and_legends() {
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        let s = ed.model.add_sheet_set("Issue", &[a]).unwrap();
        let items = place_items(&ed, true);
        let has = |key: &str| {
            items
                .iter()
                .any(|i| matches!(&i.0, Payload::Schedule(k) if k == key))
        };
        assert!(has(io::SHEET_LIST));
        assert!(has(&format!("sheet_list:{s}")));
        assert!(io::LEGENDS.iter().all(|k| has(k)));
        // labels contain no raw keys or missing catalog strings
        assert!(!items
            .iter()
            .any(|i| i.1.contains("legend:") || i.1.contains("sheets.item")));
        assert_eq!(
            item_title(&ed, &format!("sheet_list:{s}"), true),
            format!("{}Issue", crate::app2_fx::fx("sheets_list_prefix"))
        );
        assert_eq!(item_title(&ed, "unknown", true), "unknown");
    }

    #[test]
    fn schedule_on_sheet_follows_the_model() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.model.add_level("L1", 0.0).unwrap();
        // the schedule lists the walls of the level on screen
        ed.level = lv;
        let wt = ed
            .model
            .add_wall_type(
                "W",
                &[ddc_model::LayerSpec {
                    material: "Concrete".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        ed.reload().unwrap();
        let s = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        place(
            &mut ed,
            s,
            &Payload::Schedule("walls".into()),
            (40.0, 250.0),
            0.0,
        )
        .unwrap();
        let rows = |ed: &Editor| {
            with_ctx(ed, true, None, None, |c| io::compose_sheet(&ed.model, s, c))
                .unwrap()
                .drawing
                .marks
                .iter()
                .filter(|(_, m)| matches!(m, Mark::Text { .. }))
                .count()
        };
        let before = rows(&ed);
        ed.model
            .add_walls(&[ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (5.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            }])
            .unwrap();
        ed.reload().unwrap();
        assert!(rows(&ed) > before, "new wall must reach the sheet");
    }

    #[test]
    fn a_schedule_on_a_sheet_takes_the_decimal_mark_of_the_document_language() {
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.model.add_level("L1", 0.0).unwrap();
        ed.level = level;
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let wall_type = ed.model.add_wall_type("W", &[layer]).unwrap();
        ed.model
            .add_walls(&[ddc_model::WallSpec {
                a: (0.0, 0.0),
                b: (5.0, 0.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: Some(0.0),
            }])
            .unwrap();
        let _ = ed.model.set_document_lang(Some("de")).unwrap();
        ed.reload().unwrap();
        let ui = crate::units::ui_decimal_mark();
        for t in [schedule_table(&ed, "walls"), printed_table(&ed, "walls")] {
            let cells: Vec<String> = t.unwrap().rows.concat();
            assert!(cells.iter().any(|c| c == "15,00"), "{cells:?}");
            assert!(!cells.iter().any(|c| c == "15.00"), "{cells:?}");
        }
        assert_eq!(crate::units::ui_decimal_mark(), ui, "the interface keeps its own");
    }

    #[test]
    fn free_spot_avoids_what_is_placed() {
        assert_eq!(free_spot(420.0, 297.0, &[]), (30.0, 282.0));
        let (x, y) = free_spot(420.0, 297.0, &[[20.0, 200.0, 150.0, 90.0]]);
        let clear = x >= 170.0 || y - 60.0 >= 290.0 || y <= 200.0;
        assert!(clear, "{x} {y}");
        // the sheet is fully occupied: there is still somewhere to place it
        assert_eq!(
            free_spot(420.0, 297.0, &[[0.0, 0.0, 420.0, 297.0]]),
            (30.0, 282.0)
        );
    }

    #[test]
    fn printing_without_a_format_is_refused() {
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc_sheets_nofmt_{}", std::process::id()));
        let mut p = Print::new(None);
        p.pdf = false;
        assert!(print_to(&ed, true, &p, &[a], &dir).is_err());
    }

    #[test]
    fn the_print_window_prints_open_markups_on_their_layer() {
        use ddc_model::{Markup, MarkupKind, MarkupSpace, TopicEdit};
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let cloud = Markup::new(MarkupKind::Cloud, MarkupSpace::Sheet(a), vec![[20.0, 20.0, 0.0], [90.0, 60.0, 0.0]]);
        let id = ed.model.markup_add("Check", "Ann", &[cloud], &[]).unwrap();
        let dir = std::env::temp_dir().join(format!("ddc_marks_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hex: String = io::MARKUP_LAYER.encode_utf16().map(|u| format!("{u:04X}")).collect();
        let printed = |name: &str| {
            let one = dir.join(name);
            let mut p = Print::new(None);
            p.separate = false;
            print_to(&ed, true, &p, &[a], &one).unwrap();
            String::from_utf8_lossy(&std::fs::read(&one).unwrap()).contains(&format!("<FEFF{hex}>"))
        };
        assert!(printed("open.pdf"), "an open markup prints on the markup layer");
        ed.model.topic_edit(id, &TopicEdit { status: Some("resolved".into()), ..TopicEdit::default() }).unwrap();
        assert!(!printed("resolved.pdf"), "a resolved markup does not print");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Open markups" switched off leaves them out of the files.
    #[test]
    fn open_markups_can_be_left_out() {
        use ddc_model::{Markup, MarkupKind, MarkupSpace};
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let cloud = Markup::new(MarkupKind::Cloud, MarkupSpace::Sheet(a), vec![[20.0, 20.0, 0.0], [90.0, 60.0, 0.0]]);
        ed.model.markup_add("Check", "Ann", &[cloud], &[]).unwrap();
        let items = |ed: &Editor| export_pages(ed, &[a]).unwrap()[0].page().items.len();
        let with_them = items(&ed);
        print::set_open_markups(false);
        let without = items(&ed);
        let fresh = Print::new(None).markups;
        print::set_open_markups(true);
        assert!(without < with_them && !fresh, "{without} {with_them}");
    }

    #[test]
    fn printing_writes_pdf_per_sheet() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.model.add_level("L1", 0.0).unwrap();
        ed.reload().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let b = ed
            .model
            .add_sheet(&SheetDef::new("A-102", "Schedules"))
            .unwrap();
        let plan = ViewRef::Plan {
            level: lv,
            cut: DEFAULT_CUT,
        };
        place(
            &mut ed,
            a,
            &Payload::View(plan, "Plan".into()),
            (200.0, 150.0),
            100.0,
        )
        .unwrap();
        place(
            &mut ed,
            b,
            &Payload::Schedule("walls".into()),
            (40.0, 250.0),
            0.0,
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("ddc_sheets_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Print::new(None);
        p.separate = true;
        let msg = print_to(&ed, true, &p, &[a, b], &dir).unwrap();
        assert!(msg.contains(&crate::app2_fx::fx("print_files_2")), "{msg}");
        for f in ["A-101 - Plan.pdf", "A-102 - Schedules.pdf"] {
            assert!(dir.join(f).is_file(), "{f}");
        }
        p.separate = false;
        let one = dir.join("all.pdf");
        print_to(&ed, true, &p, &[a, b], &one).unwrap();
        let bytes = std::fs::read(&one).unwrap();
        let n = ddc_io::pdf::import::PdfFile::parse(&bytes)
            .unwrap()
            .page_count();
        assert_eq!(n, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn taken_number_disables_ok_with_localized_reason_ru_en() {
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let en = props::number_block(&ed, false, None, " A-101 ").expect("taken blocks OK");
        let ru = props::number_block(&ed, true, None, "A-101").expect("taken blocks OK");
        assert!(en.contains("A-101 — Plan"), "{en}");
        assert!(ru.contains("A-101 — Plan"), "{ru}");
        assert_ne!(en, ru);
        assert!(!en.contains("sheet number"), "{en}");
        // the sheet's own number and a free number do not block
        assert!(props::number_block(&ed, false, Some(a), "A-101").is_none());
        assert!(props::number_block(&ed, true, None, "A-102").is_none());
        // empty number blocks with its own reason
        assert!(props::number_block(&ed, false, None, "  ").is_some());
    }

    #[test]
    fn renumber_conflict_message_has_no_row_id() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.add_sheet(&SheetDef::new("Qa", "Plan")).unwrap();
        let b = ed.model.add_sheet(&SheetDef::new("Qb", "Section")).unwrap();
        ed.model.add_sheet(&SheetDef::new("Qc", "Detail")).unwrap();
        let e = ed.model.renumber_sheets(&[b], "Qc").unwrap_err();
        assert!(matches!(&e, ddc_model::Error::Sheet(s) if s.kind() == ddc_model::SheetKind::Conflict));
        for ru in [false, true] {
            let t = err_text(ru, &e);
            assert!(t.contains("Qc") && t.contains("Detail"), "{t}");
            assert!(!t.chars().any(|c| c.is_ascii_digit()), "row id leaked: {t}");
        }
        assert!(!e.to_string().chars().any(|c| c.is_ascii_digit()), "{e}");
    }

    #[test]
    fn sheets_err_keys_in_en_and_ru() {
        use ddc_model::SheetErr as E;
        let all = [
            E::NumberEmpty,
            E::NumberTaken { number: "N1".into(), name: "Nm".into() },
            E::UnknownPaper("P9".into()),
            E::UnknownStandard("S9".into()),
            E::NoSuch("sheet"),
            E::NoSuch("sheet set"),
            E::NoSuch("viewport"),
            E::NoSuch("schedule placement"),
            E::NoSuch("level"),
            E::NoSuch("view"),
            E::BadScale(0.0),
            E::BadCut,
            E::BadPosition,
            E::BadCrop,
            E::NoSingleView,
        ];
        for e in all {
            let err = ddc_model::Error::Sheet(e.clone());
            let (en, ru) = (err_text(false, &err), err_text(true, &err));
            for t in [&en, &ru] {
                assert!(!t.starts_with("sheets.err"), "missing key for {e:?}: {t}");
                assert!(!t.contains('{'), "unfilled placeholder: {t}");
            }
            assert_ne!(en, ru, "{e:?}");
            if let Some(k) = e.what_key() {
                for r in [false, true] {
                    assert_ne!(msg(r, k, &[]), k);
                }
            }
        }
    }

    #[test]
    fn viewport_scale_refusal_localized() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.model.add_level("L1", 0.0).unwrap();
        let s = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        let mut v = ViewportDef {
            sheet: s,
            view: ViewRef::Plan { level: lv, cut: DEFAULT_CUT },
            scale: 100.0,
            center: (100.0, 100.0),
            crop: None,
            title: "t".into(),
        };
        let id = ed.model.add_viewport(&v).unwrap();
        v.scale = 0.0;
        let en = op_in(&mut ed, false, move |m| m.update_viewport(id, &v)).unwrap_err();
        assert!(en.contains("1:0") && !en.starts_with("invalid"), "{en}");
        let mut v2 = ed.model.viewport(id).unwrap();
        v2.scale = -5.0;
        let ru = op_in(&mut ed, true, move |m| m.update_viewport(id, &v2)).unwrap_err();
        assert!(ru.contains("1:-5") && !ru.contains("bad scale"), "{ru}");
        assert_ne!(en, ru);
    }

    #[test]
    fn the_first_sheet_of_a_large_model_comes_from_a_worker() {
        let (mut ed, id) = loaded();
        let ctx = egui::Context::default();
        let here = composed_live(&mut Sheets::default(), &ed, id, &ctx).unwrap().unwrap();
        ed.bg = true;
        ed.set_large(0);
        let mut st = Sheets::default();
        let bg = composed_live(&mut st, &ed, id, &ctx).unwrap().unwrap();
        assert_eq!(st.bg.started, 1, "composed on a worker");
        assert!(bg.drawing == here.drawing && bg.placed == here.placed && bg.warnings == here.warnings);
        // stopped before it is there: the canvas says so instead of showing an empty sheet
        let mut st = Sheets::default();
        let key = (id, ed.cache_key(), ed.tool.units, doc_lang(&ed.model), None);
        st.bg.request(key, |_| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            Err("late".into())
        });
        st.bg.stop("stopped".into());
        assert_eq!(composed_live(&mut st, &ed, id, &ctx).err().as_deref(), Some("stopped"));
    }

    #[test]
    fn the_canvas_shows_the_sheet_at_once_and_again_when_a_linked_model_is_read() {
        use crate::schedule::linked::tests as links;
        let mut s = links::site("canvas");
        let id = s.sheet();
        let ctx = egui::Context::default();
        let mut st = Sheets::default();
        links::hold();
        let first = composed_live(&mut st, &s.ed, id, &ctx).unwrap().unwrap();
        let again = composed_live(&mut st, &s.ed, id, &ctx).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &again) && st.layouts == 1, "one layout while it is read");
        links::go();
        links::settled();
        let full = composed_live(&mut st, &s.ed, id, &ctx).unwrap().unwrap();
        assert!(full.placed[0].rect != first.placed[0].rect, "the rows of the link are there");
        composed_live(&mut st, &s.ed, id, &ctx).unwrap();
        assert_eq!(st.layouts, 2);
    }

    /// A sheet with two views and one placed schedule.
    fn loaded() -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.model.add_level("L1", 0.0).unwrap();
        let s = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        for t in ["a", "b"] {
            let v = ViewportDef {
                sheet: s,
                view: ViewRef::Plan { level: lv, cut: DEFAULT_CUT },
                scale: 100.0,
                center: (100.0, 100.0),
                crop: None,
                title: t.into(),
            };
            ed.model.add_viewport(&v).unwrap();
        }
        let p = ddc_model::SchedulePlace {
            sheet: s,
            schedule: "door".into(),
            pos: (10.0, 10.0),
        };
        ed.model.add_schedule_place(&p).unwrap();
        (ed, s)
    }

    #[test]
    fn sheet_delete_asks_confirmation_with_counts() {
        let (ed, s) = loaded();
        let mut st = Sheets::default();
        ask_delete(&ed, &mut st, s);
        let a = st.del_ask.clone().expect("a card is pending");
        assert_eq!((a.viewports, a.schedules), (2, 1));
        assert_eq!(delete_lines(false, &a).len(), 2);
        assert!(delete_lines(false, &a)[0].contains('2'));
        // nothing is deleted before the answer
        assert!(ed.model.sheet(s).is_ok());
        assert_eq!(ed.model.viewports(s).unwrap().len(), 2);
    }

    #[test]
    fn sheet_delete_reports_status_with_undo_hint() {
        let (mut ed, s) = loaded();
        let mut st = Sheets::default();
        st.active = Some(s);
        ask_delete(&ed, &mut st, s);
        assert!(confirm_delete(&mut ed, &mut st, false));
        let t = ed.status.clone().expect("status is set");
        assert!(t.contains("Ctrl+Z") && t.contains("A-101"), "{t}");
        assert!(ed.undo_offer.is_some() && ed.undo_offer == ed.top_entry());
        assert!(st.active.is_none() && st.del_ask.is_none());
        assert!(ed.model.sheet(s).is_err());
    }

    #[test]
    fn sheet_delete_undo_restores_viewports() {
        let (mut ed, s) = loaded();
        let mut st = Sheets::default();
        ask_delete(&ed, &mut st, s);
        assert!(confirm_delete(&mut ed, &mut st, false));
        ed.undo();
        assert!(ed.model.sheet(s).is_ok(), "one undo brings the sheet back");
        assert_eq!(ed.model.viewports(s).unwrap().len(), 2);
        assert_eq!(ed.model.schedule_places(s).unwrap().len(), 1);
    }

    #[test]
    fn sheet_delete_cancel_keeps_sheet() {
        let (mut ed, s) = loaded();
        let mut st = Sheets::default();
        ask_delete(&ed, &mut st, s);
        cancel_delete(&mut st);
        assert!(st.del_ask.is_none());
        assert!(!confirm_delete(&mut ed, &mut st, false), "no pending card");
        assert!(ed.model.sheet(s).is_ok());
        assert_eq!(ed.model.viewports(s).unwrap().len(), 2);
    }

    const ALL_ITEMS: [Item; 14] = [
        Item::Banner,
        Item::ResetCrop,
        Item::Done,
        Item::Scale,
        Item::Title,
        Item::Detail,
        Item::Activate,
        Item::OpenView,
        Item::Split,
        Item::Divider,
        Item::PlaceView,
        Item::Properties,
        Item::Print,
        Item::Fit,
    ];

    #[test]
    fn bar_without_selection_is_the_four_sheet_buttons() {
        assert_eq!(
            sheet_bar(false, false, false),
            vec![Item::PlaceView, Item::Properties, Item::Print, Item::Fit]
        );
    }

    #[test]
    fn done_only_in_active_mode_and_it_replaces_the_rest() {
        for (vp, sch) in [(false, false), (true, false), (false, true), (true, true)] {
            assert!(!sheet_bar(vp, false, sch).contains(&Item::Done));
        }
        let b = sheet_bar(true, true, true);
        assert_eq!(b, vec![Item::Banner, Item::ResetCrop, Item::Done]);
        assert!(b.iter().all(|i| !i.right()), "nothing right-aligned while editing");
    }

    #[test]
    fn viewport_group_only_with_a_viewport() {
        let group = [Item::Scale, Item::Title, Item::Detail, Item::Activate, Item::OpenView];
        let with = sheet_bar(true, false, false);
        let without = sheet_bar(false, false, true);
        for g in group {
            assert!(with.contains(&g), "{g:?}");
            assert!(!without.contains(&g), "{g:?}");
        }
        // the group is set apart from the sheet buttons by one divider
        let pos = with.iter().position(|i| *i == Item::OpenView).unwrap();
        assert_eq!(with[pos + 1], Item::Divider);
        assert_eq!(with.iter().filter(|i| **i == Item::Divider).count(), 1);
    }

    #[test]
    fn split_only_with_a_schedule() {
        assert!(sheet_bar(false, false, true).contains(&Item::Split));
        assert!(!sheet_bar(true, false, false).contains(&Item::Split));
        assert!(!sheet_bar(false, true, true).contains(&Item::Split));
    }

    #[test]
    fn print_button_names_what_it_saves() {
        assert_eq!(msg_n(false, "sheet_tools.print.save", 1), "Save 1 sheet");
        assert_eq!(msg_n(false, "sheet_tools.print.save", 2), "Save 2 sheets");
        let ru = |n| msg_n(true, "sheet_tools.print.save", n);
        let save = "\u{421}\u{43e}\u{445}\u{440}\u{430}\u{43d}\u{438}\u{442}\u{44c}";
        assert_eq!(ru(1), format!("{save} 1 \u{43b}\u{438}\u{441}\u{442}"));
        assert!(ru(2).ends_with("2 \u{43b}\u{438}\u{441}\u{442}\u{430}"), "{}", ru(2));
        assert!(ru(5).ends_with("5 \u{43b}\u{438}\u{441}\u{442}\u{43e}\u{432}"), "{}", ru(5));
        let src = include_str!("sheet_view/print.rs");
        assert!(src.contains("msg_n(ru, \"sheet_tools.print.save\""), "footer uses the counted name");
        assert!(!src.contains("tr(ru, \"shv.print\")"), "the bare Print verb left the footer");
    }

    #[test]
    fn german_sheet_counts_are_german() {
        use ddc_ui::i18n::{Catalog, Lang};
        let want = |k: &str| Catalog::new(Lang::De).plural(k, 2);
        crate::with_test_locale(Lang::De, || {
            assert_eq!(msg_n(false, "sheet_tools.print.save", 2), want("sheet_tools.print.save"));
            assert_ne!(want("sheet_tools.print.save"), Catalog::new(Lang::En).plural("sheet_tools.print.save", 2));
            assert_eq!(plural_msg(false, "shv.del.viewports", 2), want("shv.del.viewports"));
            assert_ne!(want("shv.del.viewports"), Catalog::new(Lang::En).plural("shv.del.viewports", 2));
            assert_eq!(plural_msg(false, "shv.del.schedules", 2), want("shv.del.schedules"));
            assert_ne!(want("shv.del.schedules"), Catalog::new(Lang::En).plural("shv.del.schedules", 2));
        });
    }

    #[test]
    fn narrow_sheet_bar_sends_open_view_to_the_overflow_first() {
        let items: Vec<(Item, f32)> = [
            (Item::Scale, 80.0),
            (Item::Title, 160.0),
            (Item::Detail, 50.0),
            (Item::Activate, 110.0),
            (Item::OpenView, 120.0),
            (Item::Divider, 10.0),
        ]
        .to_vec();
        let all: Vec<Item> = items.iter().map(|i| i.0).collect();
        assert_eq!(bar_keep(1000.0, 96.0, &items, 30.0), all);
        let k = bar_keep(600.0, 96.0, &items, 30.0);
        assert!(!k.contains(&Item::OpenView) && k.contains(&Item::Activate), "{k:?}");
        let k = bar_keep(300.0, 96.0, &items, 30.0);
        assert_eq!(k, [Item::Scale, Item::Divider], "{k:?}");
        assert!(bar_keep(50.0, 96.0, &items, 30.0).is_empty(), "a lone divider goes too");
    }

    #[test]
    fn sheet_buttons_are_right_aligned_icon_buttons() {
        for i in [Item::PlaceView, Item::Properties, Item::Print, Item::Fit] {
            assert!(i.right() && i.icon().is_some(), "{i:?}");
        }
        for i in [Item::Scale, Item::Title, Item::Activate, Item::Done, Item::Banner] {
            assert!(!i.right(), "{i:?}");
        }
    }

    #[test]
    fn every_icon_exists() {
        for i in ALL_ITEMS {
            if let Some(n) = i.icon() {
                assert!(ddc_ui::icons::source(n).is_some(), "{i:?}: icon {n}");
            }
        }
    }

    #[test]
    fn controls_have_tooltips_in_both_languages() {
        let c = crate::catalog();
        for i in ALL_ITEMS {
            let needs = !matches!(i, Item::Banner | Item::Divider);
            assert_eq!(i.tip_key().is_some(), needs, "{i:?}");
            let Some(k) = i.tip_key() else { continue };
            for lang in [Lang::En, Lang::Ru] {
                let t = c.table(lang).get(k).and_then(|v| v.as_str()).unwrap_or("");
                assert!(!t.trim().is_empty(), "{i:?}: {k} missing in {lang:?}");
            }
        }
        for k in ["sheet_place.banner", "sheet_place.new_set_tip", "sheet_place.new_sheet_tip"] {
            for lang in [Lang::En, Lang::Ru] {
                assert!(c.table(lang).get(k).is_some(), "{k} missing in {lang:?}");
            }
        }
    }

    #[test]
    fn done_tooltip_shows_esc_and_others_none() {
        assert_eq!(Item::Done.keys(), "Esc");
        for i in ALL_ITEMS.into_iter().filter(|i| *i != Item::Done) {
            assert_eq!(i.keys(), "", "{i:?}");
        }
    }

    #[test]
    fn scale_choices_keep_a_custom_scale_and_fit() {
        let std = scale_choices(100.0, false, Units::Metric);
        assert_eq!(std, SCALES.to_vec());
        let custom = scale_choices(333.0, false, Units::Metric);
        assert_eq!(custom[0], 333.0);
        assert_eq!(custom.len(), SCALES.len() + 1);
        let fit = scale_choices(0.0, true, Units::Metric);
        assert_eq!(fit[0], 0.0);
        assert_eq!(fit.len(), SCALES.len() + 1);
        assert_eq!(scale_label(0.0, false), tr(false, "shv.fit_to_sheet"));
        assert_eq!(scale_label(50.0, true), "1:50");
    }

    #[test]
    fn a_feet_project_offers_and_names_its_own_scales() {
        let offered = scale_choices(48.0, false, Units::Imperial);
        assert_eq!(offered, FEET_SCALES.to_vec(), "1/4 inch to the foot is a standard one");
        assert_eq!(offered_label(48.0, false, Units::Imperial), "1/4\" = 1'-0\"");
        assert_eq!(offered_label(240.0, false, Units::Imperial), "1\" = 20'");
        assert_eq!(offered_label(48.0, false, Units::Metric), "1:48");
        assert_eq!(scale_choices(100.0, false, Units::Imperial)[0], 100.0, "a metric scale in use stays offered");
    }

    #[test]
    fn only_delete_is_destructive_in_the_sheet_menu() {
        for k in 0..=6u8 {
            assert_eq!(sheet_menu_tone(k) == MenuTone::Danger, k == 4, "{k}");
        }
    }

    #[test]
    fn this_file_has_no_raw_egui_widgets() {
        let src = include_str!("sheet_view.rs");
        let prod = &src[..src.find("#[cfg(test)]").unwrap()];
        for pat in [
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
        ] {
            assert!(!prod.contains(pat), "raw widget {pat} in sheet_view.rs");
        }
    }

    /// Sheet canvas under the mouse schemes with real pointer events: the left drag leaves the
    /// view, the middle drag and Space + left pan, a double middle click fits.
    #[test]
    fn on_a_sheet_only_the_middle_button_or_space_pans() {
        use egui::{Event, Key, PointerButton as B, Pos2};
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
        let (mut ed, id) = loaded();
        with(|st| *st = Sheets::default());
        with(|st| open_sheet(st, id));
        let ctx = ddc_ui::theme::headless_ctx();
        let size = egui::vec2(1200.0, 800.0);
        let t = crate::ui_kit::light();
        let mut frame = |ev: Vec<Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                events: ev,
                ..Default::default()
            };
            let _ = ctx.run(raw, |c| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(c, |ui| show(ui, &mut ed, &t, false));
            });
        };
        let cen = || with(|st| st.cam.map(|c| c.1)).unwrap();
        for _ in 0..3 {
            frame(vec![]);
        }
        let fitted = cen();
        let btn = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let key = |pressed| Event::Key {
            key: Key::Space,
            physical_key: Some(Key::Space),
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        let (a, b) = (Pos2::new(6.0, 6.0), Pos2::new(60.0, 40.0));
        let mut drag = |button: B, space: bool| {
            frame(vec![Event::PointerMoved(a)]);
            if space {
                frame(vec![key(true)]);
            }
            frame(vec![btn(a, button, true)]);
            for k in 1..=6 {
                frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
            }
            frame(vec![btn(b, button, false)]);
            if space {
                frame(vec![key(false)]);
            }
            frame(vec![]);
        };
        drag(B::Primary, false);
        assert_eq!(cen(), fitted, "the left drag moved the sheet");
        drag(B::Middle, false);
        let moved = cen();
        assert_ne!(moved, fitted, "the middle drag did not pan");
        drag(B::Primary, true);
        assert_ne!(cen(), moved, "Space + left did not pan");
        let at = Pos2::new(300.0, 300.0);
        frame(vec![Event::PointerMoved(at)]);
        for _ in 0..2 {
            frame(vec![btn(at, B::Middle, true)]);
            frame(vec![btn(at, B::Middle, false)]);
        }
        frame(vec![]);
        assert_eq!(cen(), fitted, "a double middle click did not fit the sheet");
    }

    /// Default scheme on a sheet: Ctrl adds a view, Shift removes it, with real clicks. The other
    /// schemes toggle with either key.
    #[test]
    fn on_a_sheet_ctrl_adds_and_shift_removes() {
        use crate::nav_scheme::Scheme;
        use egui::{Event, Modifiers as M, PointerButton as B, Pos2};
        const CTRL: M = M { ctrl: true, command: true, ..M::NONE };
        let mut ed = Editor::new_in_memory().unwrap();
        let level = ed.model.add_level("L1", 0.0).unwrap();
        let sheet = ed.model.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        // two views side by side, each nearly half of the A3 sheet
        let [a, b] = [105.0, 315.0].map(|x| {
            let v = ViewportDef {
                sheet,
                view: ViewRef::Plan { level, cut: DEFAULT_CUT },
                scale: 100.0,
                center: (x, 148.0),
                crop: Some([0.0, 0.0, 20.0, 26.0]),
                title: "v".into(),
            };
            PlacedKind::Viewport(ed.model.add_viewport(&v).unwrap())
        });
        let t = crate::ui_kit::light();
        for s in [Scheme::Pro, Scheme::Game] {
            crate::nav_scheme::set(s);
            with(|st| *st = Sheets::default());
            with(|st| open_sheet(st, sheet));
            let ctx = ddc_ui::theme::headless_ctx();
            let mut frame = |modifiers: M, events: Vec<Event>| {
                let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1200.0, 800.0)));
                let raw = egui::RawInput { screen_rect, modifiers, events, ..Default::default() };
                let _ = ctx.run(raw, |c| {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(c, |ui| show(ui, &mut ed, &t, false));
                });
            };
            for _ in 0..4 {
                frame(M::NONE, vec![]);
            }
            let mut click = |modifiers: M, x: f32| {
                let pos = Pos2::new(x, 400.0);
                let btn = |pressed| Event::PointerButton { pos, button: B::Primary, pressed, modifiers };
                frame(modifiers, vec![Event::PointerMoved(pos)]);
                frame(modifiers, vec![btn(true)]);
                frame(modifiers, vec![btn(false)]);
                for _ in 0..30 {
                    frame(M::NONE, vec![]);
                }
                with(|st| st.sel.clone())
            };
            let (left, right) = (400.0, 800.0);
            assert_eq!(click(M::NONE, left), vec![a], "{s:?}");
            assert_eq!(click(CTRL, right), vec![a, b], "{s:?}: Ctrl adds");
            if s == Scheme::Pro {
                assert_eq!(click(CTRL, right), vec![a, b], "Ctrl keeps a selected view");
                assert_eq!(click(M::SHIFT, left), vec![b], "Shift removes");
                assert_eq!(click(M::SHIFT, left), vec![b], "Shift adds nothing");
            } else {
                assert_eq!(click(CTRL, right), vec![a], "{s:?}: Ctrl toggles");
                assert_eq!(click(M::SHIFT, right), vec![a, b], "{s:?}: Shift toggles");
            }
        }
        crate::nav_scheme::set(Scheme::Pro);
    }
}
