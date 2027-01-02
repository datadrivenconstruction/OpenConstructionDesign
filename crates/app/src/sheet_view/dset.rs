// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Drawing set: what to put on the sheets, the sheet list it will make, and Apply as one undo
//! step that tags rooms, doors and windows, lays the sheets out and fills the title blocks.
//! A second run updates the same sheets.

use crate::off_why::Why as _;
use super::props::pick_row;
use super::*;
use crate::doc_lang::AsLang;
use ddc_io::sheets::{DsetOptions, Stage, DISCIPLINES};
use ddc_ui::widgets;

/// Scales and paper the window offers, in a metric and in a feet project.
const SCALES: [&[f64]; 2] = [&[50.0, 100.0, 200.0, 250.0, 400.0, 500.0], &[48.0, 96.0, 192.0, 240.0, 384.0, 480.0]];
const PAPERS: [&[&str]; 2] = [&["A3", "A2", "A1", "A0"], &["ARCH B", "ARCH C", "ARCH D"]];
/// Title blocks in list order: the international one, then the national ones.
pub(super) const STANDARDS: [&str; 3] = ["iso", "gost", "us"];

/// Place of a stored title block in the lists; one no list has reads as the international one.
pub(super) fn standard_at(key: &str) -> usize {
    STANDARDS.iter().position(|s| *s == key).unwrap_or(0)
}

pub(super) fn standard_names(ru: bool) -> [String; 3] {
    STANDARDS.map(|s| msg(ru, &format!("dset.dlg.std_{s}"), &[]))
}

/// Words of a finding and the element a click on it leads to.
pub(super) type Found = (String, Option<(&'static str, i64)>);

/// The dialog state; `scale` and `paper` 0 is automatic.
pub struct DsetDialog {
    plans: bool,
    sections: bool,
    elevations: bool,
    schedules: bool,
    /// Index in [`Stage::ALL`] and the disciplines of [`DISCIPLINES`] with sheets.
    stage: usize,
    of: [bool; 3],
    /// Axes are added where the model has none.
    axes: bool,
    /// Findings of the last self-check of the sheets, in words.
    found: Option<Vec<Found>>,
    /// The self-check was asked for.
    check: bool,
    scale: usize,
    paper: usize,
    standard: usize,
    feet: bool,
    /// Pen set the sheets draw with; empty: the title block's own.
    pens: String,
    /// The project's own pen sets, read again every frame.
    pen_names: Vec<String>,
    /// The pen set editor while it is open.
    editor: Option<super::pens_ui::PenEditor>,
    /// Saved own title blocks; `tpl` 0 is the profile's stamp, else `tpls[tpl - 1]`.
    tpls: Vec<String>,
    tpl: usize,
    /// The set's sheets draw a template now: going back to the profile needs saying so.
    had_tpl: bool,
    open_tpl: bool,
    /// Sheet number and name of the preview, with the summary line; refreshed on change.
    pub(super) preview: Option<Result<(String, Vec<(String, String)>), String>>,
    pub(super) err: String,
}

impl Default for DsetDialog {
    fn default() -> Self {
        Self {
            plans: true,
            sections: true,
            elevations: true,
            schedules: true,
            stage: 0,
            of: [true, false, false],
            axes: true,
            found: None,
            check: false,
            scale: 0,
            paper: 0,
            standard: 0,
            feet: false,
            pens: String::new(),
            pen_names: Vec::new(),
            editor: None,
            tpls: vec![],
            tpl: 0,
            had_tpl: false,
            open_tpl: false,
            preview: None,
            err: String::new(),
        }
    }
}

impl DsetDialog {
    /// The dialog with the pen set editor open on a new set (layout probe).
    #[cfg(test)]
    pub(crate) fn with_pen_editor(m: &ddc_model::Model, ru: bool) -> Self {
        Self { editor: Some(super::pens_ui::PenEditor::fresh(m, "iso", ru)), ..Self::default() }
    }
}

/// Title block of a new set: the one most sheets of the project have (on a tie that of the
/// newest of them), ISO in a project without sheets.
pub fn project_standard(m: &ddc_model::Model) -> Result<String, ddc_model::Error> {
    let mut seen = std::collections::BTreeMap::<String, (usize, i64)>::new();
    for (id, s) in m.sheets()? {
        let e = seen.entry(s.standard).or_insert((0, id));
        *e = (e.0 + 1, e.1.max(id));
    }
    let best = seen.into_iter().max_by_key(|(_, count_and_newest)| *count_and_newest);
    Ok(best.map_or_else(|| STANDARDS[0].to_string(), |(s, _)| s))
}

impl DsetDialog {
    /// Starts with the title block of the project's sheets (see `project_standard`).
    pub fn for_project(m: &ddc_model::Model) -> Self {
        let std = project_standard(m).unwrap_or_default();
        let tpls = io::template_names(m);
        let now = io::drawing_set_template(m);
        let (stage, of) = default_scope(m).unwrap_or_default();
        let mut d = Self::default();
        d.set_stage(stage);
        if !of.is_empty() {
            d.of = DISCIPLINES.map(|x| of.iter().any(|o| o == x));
        }
        Self {
            standard: standard_at(&std),
            pens: set_pens(m).unwrap_or_default(),
            tpl: now.as_ref().and_then(|n| tpls.iter().position(|x| x == n)).map_or(0, |k| k + 1),
            had_tpl: now.is_some(),
            tpls,
            ..d
        }
    }

    /// A feet project offers inch scales and ARCH paper, and starts on the US title block.
    pub fn in_units(mut self, m: &ddc_model::Model, units: Units) -> Self {
        self.feet = units == Units::Imperial;
        if self.feet && m.sheets().is_ok_and(|s| s.is_empty()) {
            self.standard = standard_at("us");
        }
        self
    }

    /// The stage and the disciplines it asks for.
    pub fn set_stage(&mut self, s: Stage) {
        self.stage = Stage::ALL.iter().position(|x| *x == s).unwrap_or(0);
        let full = s == Stage::Construction;
        self.of = [true, full, full];
        self.preview = None;
    }

    /// The title block is ISO in every language.
    #[cfg(test)]
    pub fn for_lang(_ru: bool) -> Self {
        Self::default()
    }

    pub fn options(&self) -> DsetOptions {
        DsetOptions {
            plans: self.plans,
            sections: self.sections,
            elevations: self.elevations,
            schedules: self.schedules,
            scale: (self.scale > 0).then(|| SCALES[usize::from(self.feet)][self.scale - 1]),
            paper: (self.paper > 0).then(|| PAPERS[usize::from(self.feet)][self.paper - 1].to_string()),
            standard: STANDARDS[self.standard].to_string(),
            stamp: self.stamp_choice(),
            pens: self.pens.clone(),
            pen_set: None,
            empty_levels: false,
            stage: Stage::ALL[self.stage],
            disciplines: DISCIPLINES.iter().zip(self.of).filter(|(_, on)| *on).map(|(d, _)| d.to_string()).collect(),
            issue: None,
            axes: self.axes,
        }
    }

    /// The own title block as a sheet value of the set: a template name, or the profile's name
    /// when the sheets drew a template (a second run keeps old values it is not given).
    fn stamp_choice(&self) -> std::collections::BTreeMap<String, String> {
        let pick = match self.tpls.get(self.tpl.wrapping_sub(1)) {
            Some(n) => n.clone(),
            None if self.had_tpl => STANDARDS[self.standard].to_string(),
            None => return Default::default(),
        };
        [(io::STAMP_TEMPLATE_FIELD.to_string(), pick)].into()
    }

    /// Follows templates saved or deleted while the dialog is open.
    fn sync_templates(&mut self, m: &ddc_model::Model) {
        let names = io::template_names(m);
        if names != self.tpls {
            let was = self.tpls.get(self.tpl.wrapping_sub(1)).cloned();
            self.tpl = was.and_then(|n| names.iter().position(|x| *x == n)).map_or(0, |k| k + 1);
            self.tpls = names;
            self.preview = None;
        }
    }

    /// Picks a pen set of the project by name; empty: the title block's own.
    pub fn set_pens(&mut self, name: &str) {
        self.pens = name.to_string();
        self.preview = None;
    }
}

/// The pen set the sheets of the drawing set draw with now, if they name one.
fn set_pens(m: &ddc_model::Model) -> Result<String, ddc_model::Error> {
    let set: std::collections::BTreeSet<i64> = m.drawing_set_sheets()?.into_iter().map(|s| s.0).collect();
    Ok(m.sheets()?
        .into_iter()
        .find(|(id, _)| set.contains(id))
        .and_then(|(_, s)| s.fields.get(ddc_model::PENS_FIELD).cloned())
        .unwrap_or_default())
}

fn sheet_error(e: io::SheetError) -> ddc_model::Error {
    ddc_model::Error::Invalid(e.0)
}

/// Model schedules a set carries, as the schedule window shows them, in the set's language.
fn set_tables(ed: &Editor, lang: Lang) -> Vec<SetTable> {
    let of = |k: &&str| {
        let (table, from) = super::schedule_rows(ed, k, lang)?;
        let col = from.cols.iter().position(|c| c.key == if *k == "rooms" { "number" } else { "mark" });
        let ids = from.rows.iter().map(|r| r.id).collect();
        let finish = super::finish_of(&from, ed.tool.units, lang);
        Some(SetTable { key: k.to_string(), table, named: col.map(|c| (c, ids)), finish })
    };
    io::SCHEDULES.iter().filter_map(of).collect()
}

/// A schedule read before the set is made, and the column with the elements of its rows that the
/// set writes marks and numbers into.
struct SetTable {
    key: String,
    table: io::Table,
    named: Option<(usize, Vec<i64>)>,
    finish: super::Finish,
}

/// The tables with the marks and numbers `m` has now: they are printed with them, so the layout
/// counts their width.
fn named_tables(m: &ddc_model::Model, tables: &[SetTable]) -> Result<Vec<(String, io::Table)>, ddc_model::Error> {
    let mut out = vec![];
    for t in tables {
        let mut table = t.table.clone();
        if let Some((col, ids)) = t.named.as_ref().filter(|_| ["rooms", "doors", "windows"].contains(&t.key.as_str())) {
            for (row, &id) in table.rows.iter_mut().zip(ids) {
                let name = m.mark(match t.key == "rooms" {
                    true => ddc_model::TagHost::Room(id),
                    false => ddc_model::TagHost::Opening(id),
                })?;
                if let Some(c) = row.get_mut(*col) {
                    *c = name;
                }
            }
        }
        out.push((t.key.clone(), t.finish.printed(table)));
    }
    Ok(out)
}

/// The plan for the model as it stands, words in the UI language of `ru`.
pub fn plan_drawing_set(ed: &Editor, o: &DsetOptions, ru: bool) -> Result<io::Planned, String> {
    plan_drawing_set_in(ed, o, if ru { Lang::Ru } else { Lang::En })
}

/// Same, words in any UI language.
pub fn plan_drawing_set_in(ed: &Editor, o: &DsetOptions, lang: Lang) -> Result<io::Planned, String> {
    with_ctx_in(ed, lang, None, None, None, |ctx| io::plan_drawing_set(&ed.model, o, ctx)).map_err(|e| e.0)
}

/// Doors and windows the set will mark by type: those without a mark on the levels it tags.
pub fn marks_to_assign(ed: &Editor) -> Result<usize, String> {
    let lv = io::tag_levels(&ed.model).map_err(|e| e.0)?;
    ed.model.unmarked_openings(&lv).map_err(|e| e.to_string())
}

/// Rooms the set will number: those without a number on the levels it tags.
pub fn rooms_to_number(ed: &Editor) -> Result<usize, String> {
    let lv = io::tag_levels(&ed.model).map_err(|e| e.0)?;
    ed.model.unnumbered_rooms(&lv).map_err(|e| e.to_string())
}

/// Stage and disciplines of the set the project has; a permit set in a project without one.
pub fn default_scope(m: &ddc_model::Model) -> Result<(Stage, Vec<String>), String> {
    if let Some(s) = io::scope_of(m).map_err(|e| e.0)? {
        return Ok(s);
    }
    let have = !m.drawing_set_sheets().map_err(|e| e.to_string())?.is_empty();
    Ok((if have { Stage::Basic } else { Stage::Permit }, vec![]))
}

/// Today as the revisions are dated: `2026-03-01`; empty where the clock gives no day.
pub fn today() -> String {
    io::today_local().map_or_else(String::new, |(y, m, d)| format!("{y:04}-{m:02}-{d:02}"))
}

/// A catalog text in `lang`.
pub fn words_in(lang: Lang, key: &str) -> String {
    msg_in(lang, key, &[])
}

/// The documentation checked against the model: sheets `ids`, or the drawing set; `progress`
/// hears (done, total) and stops the check by returning false.
pub fn audit_drawings(
    ed: &Editor,
    ids: &[i64],
    lang: Lang,
    progress: &mut dyn FnMut(usize, usize) -> bool,
) -> Result<io::AuditReport, String> {
    with_ctx_in(ed, lang, None, None, None, |ctx| io::audit_set(&ed.model, ids, ctx, progress)).map_err(|e| e.0)
}

/// What is wrong on the sheets of tables among `ids`, as they are printed; quick enough to run
/// each time a set is made.
pub fn audit_tables(ed: &Editor, ids: &[i64]) -> Result<Vec<io::Finding>, String> {
    with_ctx_in(ed, doc_lang(&ed.model), None, None, None, |ctx| io::audit_tables(&ed.model, ids, ctx)).map_err(|e| e.0)
}

/// What is wrong on the sheets just made: the tables, and where the paper or the scale was
/// asked for (`forced`) whether every view lies inside its frame.
pub fn audit_made(ed: &Editor, ids: &[i64], forced: bool, lang: Lang) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = audit_tables(ed, ids)?.iter().map(|f| finding_words(f, lang)).collect();
    // a set made again keeps the axes it finds: say those the building has left
    let names = io::loose_axes(&ed.model).map_err(|e| e.0)?;
    if !names.is_empty() {
        let f = io::Finding { code: "axis_loose", sheet: String::new(), at: String::new(), count: names.len(), names, element: None };
        out.push(finding_words(&f, lang));
    }
    if forced {
        let views: Vec<i64> = ids.iter().copied().filter(|&id| ed.model.viewports(id).is_ok_and(|v| !v.is_empty())).collect();
        let r = with_ctx_in(ed, lang, None, None, None, |ctx| io::check_set(&ed.model, &views, ctx)).map_err(|e| e.0)?;
        out.extend(r.warnings);
    }
    Ok(out)
}

/// A finding of the self-check in words.
pub fn finding_words(f: &io::Finding, lang: Lang) -> String {
    f.words(&|k: &str| msg_in(lang, k, &[]))
}

/// Door and window mark prefixes in a UI language.
pub fn mark_prefix(lang: Lang) -> ddc_model::MarkPrefix {
    io::mark_prefix(&|k: &str| msg_in(lang, k, &[]))
}

/// Tags the levels the set draws and plans it on `m`; words in the document language `lang`.
async fn tag_and_plan(
    m: &mut ddc_model::Model,
    o: &DsetOptions,
    lang: Lang,
    tables: &[SetTable],
    units: LengthUnits,
) -> Result<ddc_model::DsetPlan, ddc_model::Error> {
    tag(m, lang, o.axes)?;
    let tables = named_tables(m, tables)?;
    let text = |k: &str| msg_in(lang, k, &[]);
    let sched = |k: &str| tables.iter().find(|t| t.0 == k).map(|t| t.1.clone());
    let ctx = Ctx {
        units,
        schedules: &sched,
        index: None,
        paper: None,
        text: &text,
        refs: None,
    };
    Ok(io::plan_drawing_set_stepped(m, o, &ctx).await.map_err(sheet_error)?.plan)
}

fn tag(m: &mut ddc_model::Model, lang: Lang, axes: bool) -> Result<(), ddc_model::Error> {
    let lv = io::tag_levels(m).map_err(sheet_error)?;
    let text = |k: &str| msg_in(lang, k, &[]);
    m.tag_for_drawings_with(&lv, &io::mark_prefix(&text), axes).map(|_| ())
}

/// The sheets of the set, in sheet order.
fn set_ids(ed: &Editor) -> Result<Vec<i64>, String> {
    let mut ids = ed.model.drawing_set_sheets().map_err(|e| e.to_string())?;
    let order = ed.model.sheets().map_err(|e| e.to_string())?;
    ids.sort_by_key(|(id, _)| order.iter().position(|s| s.0 == *id));
    Ok(ids.into_iter().map(|(id, _)| id).collect())
}

/// Tags, plans and writes the set in one undo step; the sheet ids in order. Sheet words and
/// tags in the project's document language (else `ui`); a refusal in the interface language `ui`.
pub fn build_drawing_set(ed: &mut Editor, o: DsetOptions, ui: impl AsLang) -> Result<Vec<i64>, String> {
    let ui = ui.lang();
    let ru = ui == Lang::Ru;
    let lang = crate::doc_lang::doc_lang_in(&ed.model, ui);
    let tables = set_tables(ed, lang);
    let units = lu(ed.tool.units);
    op_in(ed, ru, move |m| {
        m.atomic("drawing_set", |m| {
            let p = io::finish(tag_and_plan(m, &o, lang, &tables, units))?;
            m.apply_drawing_set(&p)?;
            Ok(())
        })
    })?;
    set_ids(ed)
}

/// Stages of the dialog's Apply in the task card: the copy, then the layout on it.
pub const DSET_STAGES: &[&str] = &["save.stage.snapshot", "job.stage.plan"];

/// The dialog's Apply: the set is tagged and laid out on a copy of the project off the UI thread;
/// the tags and sheets are then written here as one undo step. A Cancel or a model that changed
/// meanwhile writes nothing. False when nothing started.
pub(crate) fn start_drawing_set(app: &mut EditorApp, o: DsetOptions, marks: usize) -> bool {
    let ui = app.sh.cat.lang;
    let ru = ui == Lang::Ru;
    let base = app.ed.model.change_head();
    let added = Added { marks, rooms: rooms_to_number(&app.ed).unwrap_or(0), axes: app.ed.model.grids().map_or(0, |g| g.len()), forced: o.scale.is_some() || o.paper.is_some(), kept: 0 };
    let axes = o.axes;
    let started = crate::export_job::start_copy_steps(
        app,
        "dset.dlg.title",
        DSET_STAGES,
        None,
        move |mut ed, c| {
            let work = async move {
            let lang = crate::doc_lang::doc_lang_in(&ed.model, ui);
            let tables = set_tables(&ed, lang);
            let units = lu(ed.tool.units);
            // the card shows how many views are done of how many
            let card = c.clone();
            let tell = std::rc::Rc::new(move |done: usize, total: usize| {
                card.set_total(total as u64);
                card.set(done as u64);
            });
            // the copy is thrown away: no transaction around the tags
            let planned = Counted(io::Counter::new(tell), Box::pin(tag_and_plan(&mut ed.model, &o, lang, &tables, units)));
            planned.await.map_err(|e| err_text(ru, &e))
            };
            Box::pin(Paced(Box::pin(work)))
        },
        move |app, r| write_planned(app, r, base, added, axes, ui),
    );
    crate::export_job::writes_project(app, started)
}

/// What the set adds to the model besides its sheets: marks, room numbers; `axes` are those
/// there before.
#[derive(Clone, Copy)]
struct Added {
    marks: usize,
    rooms: usize,
    axes: usize,
    /// The paper or the scale was asked for, so it may not hold the views.
    forced: bool,
    /// What was placed by hand and left as it was.
    kept: usize,
}

fn write_planned(
    app: &mut EditorApp,
    planned: Result<ddc_model::DsetPlan, String>,
    base: u64,
    mut added: Added,
    axes: bool,
    ui: Lang,
) {
    let ru = ui == Lang::Ru;
    let written = planned.and_then(|plan| {
        if app.ed.model.change_head() != base {
            return Err(crate::tr("job.stale", &[]));
        }
        let lang = crate::doc_lang::doc_lang_in(&app.ed.model, ui);
        let plan = Arc::new(plan);
        let kept = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = kept.clone();
        op_in(&mut app.ed, ru, move |m| {
            m.atomic("drawing_set", |m| {
                tag(m, lang, axes)?;
                count.store(m.apply_drawing_set(&plan)?.kept, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            })
        })?;
        added.kept = kept.load(std::sync::atomic::Ordering::Relaxed);
        set_ids(&app.ed)
    });
    match written {
        Ok(ids) => {
            added.axes = app.ed.model.grids().map_or(0, |g| g.len()).saturating_sub(added.axes);
            set_done(app, ru, added, &ids)
        }
        Err(e) => {
            app.ed.status = Some(e.clone());
            app.sh.toasts.push(Level::Warning, e, None);
        }
    }
}

fn set_done(app: &mut EditorApp, ru: bool, added: Added, ids: &[i64]) {
    let n = ids.len().to_string();
    let mut m = msg(ru, "dset.dlg.done", &[("n", &n)]);
    for (k, key) in [
        (added.marks, "dset.marks_assigned"),
        (added.rooms, "dset.rooms_numbered"),
        (added.axes, "dset.axes_added"),
        (added.kept, "dset.kept_by_hand"),
    ] {
        if k > 0 {
            m = format!("{m}; {}", msg(ru, key, &[("n", &k.to_string())]));
        }
    }
    app.sh.toasts.push(Level::Info, m, None);
    let lang = app.sh.cat.lang;
    let wrong = match audit_made(&app.ed, ids, added.forced, lang) {
        Ok(v) => v.join("\n"),
        Err(e) => e,
    };
    if !wrong.is_empty() {
        app.sh.toasts.push(Level::Warning, wrong, None);
    }
    if let Some(&first) = ids.first() {
        with(|s| open_sheet(s, first));
    }
}

/// The preview: the summary line and the sheets' numbers and names.
pub(super) type Preview = Result<(String, Vec<(String, String)>), String>;

fn preview(ed: &Editor, o: &DsetOptions, ui: Lang) -> Preview {
    let ru = ui == Lang::Ru;
    let p = plan_drawing_set_in(ed, o, crate::doc_lang::doc_lang_in(&ed.model, ui))?;
    let rows: Vec<(String, String)> = p
        .plan
        .sheets
        .iter()
        .map(|s| (s.def.number.clone(), s.def.name.clone()))
        .collect();
    let n = rows.len().to_string();
    let (plan, views) = (
        format!("{:.0}", p.plan_scale),
        format!("{:.0}", p.view_scale),
    );
    let args = [
        ("n", n.as_str()),
        ("plan", plan.as_str()),
        ("views", views.as_str()),
        ("paper", p.paper.as_str()),
    ];
    let mut line = msg(ru, "dset.dlg.summary", &args);
    let marks = marks_to_assign(ed)?;
    if marks > 0 {
        let n = marks.to_string();
        line = format!("{line}
{}", msg(ru, "dset.marks_assigned", &[("n", &n)]));
    }
    let rooms = rooms_to_number(ed)?;
    if rooms > 0 {
        line = format!("{line}\n{}", msg(ru, "dset.rooms_numbered", &[("n", &rooms.to_string())]));
    }
    if o.axes && ed.model.grids().map_err(|e| e.to_string())?.is_empty() {
        line = format!("{line}\n{}", msg(ru, "dset.axes_will", &[]));
    }
    for w in p.warnings.iter().chain(&p.skipped) {
        line = format!("{line}\n{w}");
    }
    Ok((line, rows))
}

pub(super) fn cmd_drawing_set(app: &mut EditorApp) {
    let d = DsetDialog::for_project(&app.ed.model).in_units(&app.ed.model, app.ed.tool.units);
    with(|s| s.dset = Some(d));
}

impl DsetDialog {
    /// Builds the preview when an option changed since the last one; `ui` is the interface
    /// language, the sheet words take the document language.
    pub fn refresh(&mut self, ed: &Editor, ui: impl AsLang) {
        if self.preview.is_none() {
            self.preview = Some(preview(ed, &self.options(), ui.lang()));
        }
    }

    /// Sheets the preview lists; `None` while it is missing or failed.
    pub fn sheet_count(&self) -> Option<usize> {
        match &self.preview {
            Some(Ok((_, rows))) => Some(rows.len()),
            _ => None,
        }
    }

    /// The preview's line: sheets, scales and paper, then any warnings.
    pub fn summary(&self) -> Option<&str> {
        match &self.preview {
            Some(Ok((line, _))) => Some(line),
            _ => None,
        }
    }

    /// Why no set can be made, from the preview.
    pub fn preview_error(&self) -> Option<&str> {
        match &self.preview {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    /// Content, scale, paper and title block, then the preview; the preview resets on a change.
    pub fn controls(&mut self, ui: &mut egui::Ui, ru: bool) {
        options_ui(ui, ru, self);
        preview_ui(ui, ru, self.preview.as_ref());
    }
}

fn options_ui(ui: &mut egui::Ui, ru: bool, d: &mut DsetDialog) {
    let auto = msg(ru, "dset.dlg.auto", &[]);
    let scales: Vec<String> = std::iter::once(auto.clone())
        .chain(SCALES[usize::from(d.feet)].iter().map(|&s| io::scale_text(s, if d.feet { LengthUnits::Imperial } else { LengthUnits::Metric })))
        .collect();
    let papers: Vec<String> = std::iter::once(auto)
        .chain(PAPERS[usize::from(d.feet)].iter().map(|s| s.to_string()))
        .collect();
    let stds = standard_names(ru);
    let th = ddc_ui::theme::of(ui.ctx());
    let mut changed = false;
    let stages: Vec<String> = Stage::ALL.iter().map(|s| msg(ru, &format!("dset.stage.{}", s.key()), &[])).collect();
    let mut at = d.stage;
    // the field holds the name, what the stage adds wraps below it: long languages are never cut
    let parts: Vec<(&str, &str)> = stages.iter().map(|s| s.split_once([':', '\u{ff1a}']).unwrap_or((s.as_str(), ""))).collect();
    let names: Vec<&str> = parts.iter().map(|p| p.0.trim()).collect();
    if pick_row(ui, &th, &msg(ru, "dset.dlg.stage", &[]), "dset.stage", &mut at, &names, "") {
        d.set_stage(Stage::ALL[at]);
    }
    let adds = parts.get(at).map_or("", |p| p.1.trim());
    if !adds.is_empty() {
        ui.add(egui::Label::new(th.rich(ddc_ui::theme::Role::Caption, adds).color(th.c("text.secondary"))).wrap());
    }
    for (on, key) in d.of.iter_mut().zip(DISCIPLINES) {
        changed |= widgets::checkbox(ui, &th, on, &msg(ru, &format!("dset.discipline.{key}"), &[])).changed();
    }
    ui.add_space(space::SM);
    ui.label(RichText::new(msg(ru, "dset.dlg.content", &[])).strong());
    for (on, key) in [
        (&mut d.plans, "dset.dlg.plans"),
        (&mut d.sections, "dset.dlg.sections"),
        (&mut d.elevations, "dset.dlg.elevations"),
        (&mut d.schedules, "dset.dlg.schedules"),
        (&mut d.axes, "dset.dlg.axes"),
    ] {
        changed |= widgets::checkbox(ui, &th, on, &msg(ru, key, &[])).changed();
    }
    ui.add_space(space::SM);
    fn refs(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }
    let rows = [
        ("dset.dlg.scale", "dset.scale", &mut d.scale, refs(&scales)),
        ("dset.dlg.paper", "dset.paper", &mut d.paper, refs(&papers)),
        ("dset.dlg.standard", "dset.standard", &mut d.standard, refs(&stds)),
    ];
    for (label, salt, at, items) in rows {
        changed |= pick_row(ui, &th, &msg(ru, label, &[]), salt, at, &items, "");
    }
    changed |= pens_row(ui, ru, d);
    if !d.tpls.is_empty() {
        let items: Vec<String> = std::iter::once(msg(ru, "sheets.stamp_tpl.dset_none", &[]))
            .chain(d.tpls.iter().cloned())
            .collect();
        let label = msg(ru, "sheets.stamp_tpl.dset_pick", &[]);
        changed |= pick_row(ui, &th, &label, "dset.stamp_tpl", &mut d.tpl, &refs(&items), "");
    }
    let open = msg(ru, "sheets.stamp_tpl.open", &[]);
    let tip = msg(ru, "sheets.stamp_tpl.open_tip", &[]);
    if widgets::Button::quiet(&open).show(ui, &th).on_hover_text(tip).clicked() {
        d.open_tpl = true;
    }
    // the title blocks of every sheet are filled from here, once
    let project = msg(ru, "sheets.project.open", &[]);
    if widgets::Button::quiet(&project).show(ui, &th).clicked() {
        with(|s| s.open_project = true);
    }
    if changed {
        d.preview = None;
    }
}

/// Line weights: the title block's own or an own pen set; a set gone from the project shows as
/// itself, so the choice is not lost silently.
fn pens_row(ui: &mut egui::Ui, ru: bool, d: &mut DsetDialog) -> bool {
    let th = ddc_ui::theme::of(ui.ctx());
    let mut names = d.pen_names.clone();
    if !d.pens.is_empty() && !names.contains(&d.pens) {
        names.push(d.pens.clone());
    }
    let own = msg(ru, "pens.pick.own", &[]);
    let items: Vec<&str> = std::iter::once(own.as_str()).chain(names.iter().map(String::as_str)).collect();
    let mut at = names.iter().position(|n| *n == d.pens).map_or(0, |i| i + 1);
    let note = msg(ru, "pens.pick.note", &[]);
    if pick_row(ui, &th, &msg(ru, "pens.pick", &[]), "dset.pens", &mut at, &items, &note) {
        d.pens = if at == 0 { String::new() } else { names[at - 1].clone() };
        return true;
    }
    false
}

/// Edit, New and Import of pen sets; Edit needs an own set picked.
fn pens_actions(ui: &mut egui::Ui, app: &mut EditorApp, ru: bool, d: &mut DsetDialog) {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.horizontal(|ui| {
        let saved = d.pen_names.contains(&d.pens);
        let r = ui
            .add_enabled_ui(saved, |ui| widgets::Button::secondary(&msg(ru, "pens.edit", &[])).small().show(ui, &th))
            .inner
            .why_hover(msg(ru, "pens.edit.none", &[]));
        if r.on_hover_text(msg(ru, "pens.edit.tip", &[])).clicked() {
            if let Ok(Some(p)) = io::pen_set(&app.ed.model, &d.pens) {
                d.editor = Some(super::pens_ui::PenEditor::of(p));
            }
        }
        let new = widgets::Button::secondary(&msg(ru, "pens.new", &[])).small().show(ui, &th);
        if new.on_hover_text(msg(ru, "pens.new.tip", &[])).clicked() {
            let base = STANDARDS[d.standard];
            d.editor = Some(super::pens_ui::PenEditor::fresh(&app.ed.model, base, ru));
        }
        let imp = widgets::Button::secondary(&msg(ru, "pens.import", &[])).small().show(ui, &th);
        if imp.on_hover_text(msg(ru, "pens.import.tip", &[])).clicked() {
            super::pens_ui::import(app, ru);
        }
    });
}

/// The preview takes the same room before and after it is there: it comes from another thread, and
/// the window must not grow under the pointer.
pub(super) fn preview_ui(ui: &mut egui::Ui, ru: bool, preview: Option<&Preview>) {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.add_space(space::SM);
    ui.label(RichText::new(msg(ru, "dset.dlg.preview", &[])).strong());
    let room = space::XXXL * 5.0;
    egui::ScrollArea::vertical()
        .id_salt("dset.preview")
        .auto_shrink(false)
        .min_scrolled_height(room)
        .max_height(room)
        .show(ui, |ui| match preview {
            Some(Ok((line, rows))) => {
                ui.label(RichText::new(line).color(th.sem().text_secondary));
                for (n, name) in rows {
                    ui.label(format!("{n}  {name}"));
                }
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).color(th.sem().error));
            }
            None => {
                ui.label(RichText::new(msg(ru, "job.stage.plan", &[])).color(th.sem().text_secondary));
            }
        });
}

/// Stages of the preview in the task card: the copy, then the layout.
pub const PREVIEW_STAGES: &[&str] = &["save.stage.snapshot", "job.stage.plan"];

thread_local! {
    /// The preview being laid out off the UI thread, with the options it was asked for.
    static PREVIEW: std::cell::RefCell<Option<(DsetOptions, crate::jobs::Job<Preview>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The dialog's preview: laid out on a copy of the project off the UI thread with the task card
/// and Cancel; a change of the options drops a run for the old ones and starts anew.
pub(crate) fn refresh_off_thread(app: &EditorApp, d: &mut DsetDialog) {
    use crate::jobs::Poll;
    let want = d.options();
    let polled = PREVIEW.with(|p| {
        let mut p = p.borrow_mut();
        let stale = p.as_ref().is_some_and(|(o, _)| *o != want || d.preview.is_some());
        if stale {
            if let Some((_, j)) = p.take() {
                j.cancel();
            }
        }
        let r = match p.as_mut() {
            None => return None,
            Some((_, j)) => j.poll(),
        };
        if !matches!(r, Poll::Running) {
            *p = None;
        }
        Some(r)
    });
    match polled {
        Some(Poll::Running) => {}
        Some(Poll::Done(r)) => d.preview = Some(r),
        Some(Poll::Failed(e)) => d.preview = Some(Err(e)),
        Some(Poll::Cancelled) => d.preview = Some(Err(crate::tr("job.cancelled", &[]))),
        None if d.preview.is_none() => {
            let ui = app.sh.cat.lang;
            let o = want.clone();
            match crate::export_job::copy_job(app, "dset.dlg.title", PREVIEW_STAGES, move |ed, _c| {
                Ok(preview(ed, &o, ui))
            }) {
                Ok(j) => PREVIEW.with(|p| *p.borrow_mut() = Some((want, j))),
                Err(e) => d.preview = Some(Err(e)),
            }
        }
        None => {}
    }
}

/// Stages of the self-check in the task card: the copy, then the sheets one by one.
pub const CHECK_STAGES: &[&str] = &["save.stage.snapshot", "dset.check.stage"];

thread_local! {
    static CHECK: std::cell::RefCell<Option<crate::jobs::Job<Vec<Found>>>> = const { std::cell::RefCell::new(None) };
}

/// The self-check the dialog asked for, on a copy of the project off the UI thread.
fn check_off_thread(app: &EditorApp, d: &mut DsetDialog) {
    use crate::jobs::Poll;
    if std::mem::take(&mut d.check) && CHECK.with(|c| c.borrow().is_none()) {
        d.found = None;
        let lang = app.sh.cat.lang;
        let job = crate::export_job::copy_job(app, "dset.check.title", CHECK_STAGES, move |ed, p| {
            let r = audit_drawings(ed, &[], lang, &mut |done, total| {
                p.set_total(total as u64);
                p.set(done as u64);
                !p.is_cancelled()
            })?;
            Ok(found_of(&r, lang))
        });
        match job {
            Ok(j) => CHECK.with(|c| *c.borrow_mut() = Some(j)),
            Err(e) => d.err = e,
        }
    }
    let polled = CHECK.with(|c| c.borrow_mut().as_mut().map(|j| j.poll()));
    let Some(r) = polled.filter(|r| !matches!(r, Poll::Running)) else {
        return;
    };
    CHECK.with(|c| *c.borrow_mut() = None);
    match r {
        Poll::Done(v) => d.found = Some(v),
        Poll::Failed(e) => d.err = e,
        _ => {}
    }
}

pub(super) fn found_of(r: &io::AuditReport, lang: Lang) -> Vec<Found> {
    r.findings.iter().map(|f| (finding_words(f, lang), f.element)).collect()
}

/// The running self-check for the status bar and the task card.
pub fn check_view(_a: &EditorApp) -> Option<crate::jobs::JobView> {
    CHECK.with(|c| c.borrow().as_ref().map(|j| j.view(CHECK_STAGES, None)))
}

pub fn check_cancel(_a: &mut EditorApp) {
    CHECK.with(|c| {
        if let Some(j) = c.borrow().as_ref() {
            j.cancel();
        }
    });
}

/// What the self-check found, or that the sheets agree with the model; the element clicked on.
fn found_ui(ui: &mut egui::Ui, ru: bool, d: &DsetDialog) -> Option<(&'static str, i64)> {
    let v = d.found.as_ref()?;
    let th = ddc_ui::theme::of(ui.ctx());
    ui.add_space(space::SM);
    if v.is_empty() {
        ui.label(RichText::new(msg(ru, "dset.check.clean", &[])).color(th.sem().success));
        return None;
    }
    let mut go = None;
    ui.label(RichText::new(msg(ru, "dset.check.found", &[("n", &v.len().to_string())])).strong());
    egui::ScrollArea::vertical().id_salt("dset.found").max_height(space::XXXL * 4.0).show(ui, |ui| {
        for (s, element) in v {
            match element {
                Some(e) => {
                    if crate::ui_kit::link(ui, s.as_str()).clicked() {
                        go = Some(*e);
                    }
                }
                None => {
                    ui.label(s);
                }
            }
        }
    });
    go
}

/// The running preview for the status bar and the task card.
pub fn preview_view(_a: &EditorApp) -> Option<crate::jobs::JobView> {
    PREVIEW.with(|p| p.borrow().as_ref().map(|(_, j)| j.view(PREVIEW_STAGES, None)))
}

/// Cancel on the card: the preview says so; a change of the options asks again.
pub fn preview_cancel(_a: &mut EditorApp) {
    PREVIEW.with(|p| {
        if let Some((_, j)) = p.borrow().as_ref() {
            j.cancel();
        }
    });
}

/// The dialog; false when it closes.
pub(super) fn dset_window(
    ctx: &egui::Context,
    app: &mut EditorApp,
    ru: bool,
    d: &mut DsetDialog,
) -> bool {
    let (mut keep, mut open, mut apply, mut go) = (true, true, false, None);
    d.pen_names = io::pen_sets(&app.ed.model).unwrap_or_default().into_iter().map(|p| p.name).collect();
    if let Some(mut e) = d.editor.take() {
        let mut saved = None;
        if super::pens_ui::pens_window(ctx, app, ru, &mut e, &mut saved) {
            d.editor = Some(e);
        }
        if let Some(name) = saved {
            d.set_pens(&name);
            d.pen_names = io::pen_sets(&app.ed.model).unwrap_or_default().into_iter().map(|p| p.name).collect();
        }
    }
    d.sync_templates(&app.ed.model);
    refresh_off_thread(app, d);
    check_off_thread(app, d);
    // the pen editor is a step of this dialog: it stands in its place until Save or Cancel,
    // so the taller form behind never shows its edges and buttons around the editor
    if d.editor.is_some() {
        return true;
    }
    kit::Dialog::new(
        "drawing_set",
        msg(ru, "dset.dlg.title", &[]),
        kit::DialogSize::Form,
    )
    .open(&mut open)
    .show(ctx, |ui| {
        let th = ddc_ui::theme::of(ui.ctx());
        d.controls(ui, ru);
        pens_actions(ui, app, ru, d);
        go = found_ui(ui, ru, d).or(go);
        if !d.err.is_empty() {
            ui.label(RichText::new(&d.err).color(th.sem().error));
        }
        kit::dialog_footer(ui, |ui| {
            // the button stands from the first frame: off, with the reason, until the preview is there
            let why = match &d.preview {
                Some(Ok(_)) => None,
                Some(Err(e)) => Some(e.clone()),
                None => Some(msg(ru, "job.stage.plan", &[])),
            };
            if kit::primary_action(ui, msg(ru, "dset.dlg.apply", &[]), why.as_deref()) {
                apply = true;
            }
            if kit::cancel_button(ui, msg(ru, "sheets.cancel", &[])).clicked() {
                keep = false;
            }
            let have = app.ed.model.drawing_set_sheets().is_ok_and(|v| !v.is_empty());
            if have {
                let b = widgets::Button::secondary(&msg(ru, "dset.check.run", &[])).show(ui, &th);
                d.check |= b.on_hover_text(msg(ru, "dset.check.tip", &[])).clicked();
            }
        });
    });
    if std::mem::take(&mut d.open_tpl) {
        let e = super::TplEditor::open(&app.ed.model, ru);
        with(|s| s.stamp_tpl = Some(e));
    }
    if let Some((table, id)) = go {
        app.show_warning(table, id);
        keep = false;
    }
    if apply {
        // the layout runs off the UI thread with its card; the dialog closes once it started
        match marks_to_assign(&app.ed) {
            Ok(marks) => {
                if start_drawing_set(app, d.options(), marks) {
                    keep = false;
                }
            }
            Err(e) => d.err = e,
        }
    }
    if !(keep && open) {
        // a closed dialog wants no preview
        if let Some((_, j)) = PREVIEW.with(|p| p.borrow_mut().take()) {
            j.cancel();
        }
        if let Some(j) = CHECK.with(|c| c.borrow_mut().take()) {
            j.cancel();
        }
    }
    keep && open
}

/// The planner's count of views, heard on each poll.
struct Counted<F>(io::Counter, std::pin::Pin<Box<F>>);

impl<F: std::future::Future> std::future::Future for Counted<F> {
    type Output = F::Output;
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<F::Output> {
        let Counted(count, work) = &mut *self;
        count.within(|| work.as_mut().poll(cx))
    }
}

/// In the browser, gives the frame back once a poll has run [`crate::web_files::FRAME_BUDGET`].
/// Only planners that pause between their pieces notice.
pub(crate) struct Paced<F>(pub(crate) std::pin::Pin<Box<F>>);

impl<F: std::future::Future> std::future::Future for Paced<F> {
    type Output = F::Output;
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<F::Output> {
        // a desktop job has a thread of its own: no stage is cut and run again there
        if cfg!(not(target_arch = "wasm32")) {
            return self.0.as_mut().poll(cx);
        }
        let t0 = web_time::Instant::now();
        let over: io::Over = std::rc::Rc::new(move |attempt: u32| t0.elapsed() >= crate::web_files::FRAME_BUDGET * (1 << attempt.min(16)));
        io::paced(over, || self.0.as_mut().poll(cx))
    }
}
