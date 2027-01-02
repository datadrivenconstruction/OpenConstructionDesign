// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedule widget: category tabs, header with sorting, filter row, virtualized rows
//! (only visible ones are drawn), cell editing on double click, totals;
//! groups with subtotals, computed columns and phase selection are per tab.

use super::extra::PhaseMode;
use super::formula::Calc;
use super::group::Line;
use super::*;
use ddc_ui::Theme;
use egui::{self, Align2, Rect, Sense, Vec2};
use std::collections::{HashMap, HashSet};

/// Window height in points from which the rows area never shows under three rows.
const ROOMY_ROWS_FROM: f32 = 600.0;
/// Narrowest part of a filter field the sideways scroll may show; less is not drawn.
const FILTER_MIN_W: f32 = 24.0;

mod cols;
mod cursor;
pub(crate) mod toolbar;
mod import;
pub mod preset;
pub(crate) mod work;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod turned_tests;
pub(crate) use cols::rgb;
pub(crate) use cursor::grid_focused;

#[derive(Clone, Debug, Default)]
struct TabState {
    /// Dragged column widths by column key; other columns keep the built width.
    widths: std::collections::HashMap<String, f32>,
    sort: Option<(usize, bool)>,
    filters: Vec<String>,
    hidden: Vec<bool>,
    /// Grouping column keys per level.
    group: Vec<String>,
    subtotals: bool,
    calcs: Vec<Calc>,
    phase: PhaseMode,
    /// Cell colours by condition.
    format: Vec<paint::Rule>,
}

#[derive(Clone, Debug)]
enum Editing {
    Text(usize, usize, String, bool),
    Choice(usize, usize),
}

pub enum Action {
    /// New plan/3D selection (rows that have elements).
    Select(Vec<Sel>),
    /// Select these elements and bring them into the view (double click on a read-only cell).
    Show(Vec<Sel>),
    /// Store this tab's layout as a new schedule view of the project.
    SaveView,
    /// Write this tab's layout into the open schedule view.
    UpdateView(String),
    /// Hide the table.
    Close,
    /// Collapse the table to its strip.
    Fold,
    Edit(usize, usize, String),
    Export(std::path::PathBuf),
    Copy,
    /// Ctrl+V: a TSV block from the active cell.
    Paste(String),
    /// Ctrl+D: the active cell down the selected rows.
    Fill,
    /// A book was picked for import: read it and show the counts.
    Import(std::path::PathBuf),
    /// The import preview was accepted: write it as one undo step.
    ImportApply,
}

/// A read book waiting in the import preview.
pub struct Pending {
    pub path: std::path::PathBuf,
    pub sheet: ddc_io::xlsx::ReadSheet,
    pub plan: super::xlsx_in::Plan,
    /// The book's export record; Apply plans three-way against it again.
    pub key: Option<super::xlsx_in::Key>,
    /// The file as it was read: a book saved again since is read anew, never applied stale.
    pub stamp: Option<ddc_io::xlsx::Stamp>,
    /// Above the counts: this preview is of a book saved again after the first one.
    pub note: Option<String>,
}

pub struct View {
    pub cat: Cat,
    tabs: Vec<TabState>,
    pub table: Option<Table>,
    key: Option<work::Key>,
    /// The table being built on a worker, for a big project.
    work: Option<work::Work>,
    /// From this many elements it is built there.
    limit: i64,
    /// The model has moved on from the shown table.
    renewing: bool,
    /// The levels and column filters the shown rows stand for.
    built_for: (Scope, Vec<String>),
    /// Commands given meanwhile that run once the new table is there.
    held: Vec<(Cat, Action)>,
    /// Waiting commands that will not run, to be named.
    pub(crate) lost: Vec<String>,
    /// The elements a row just selected, and the frames to wait before saying what is hidden.
    pub(crate) picked: Option<(Vec<Sel>, u8)>,
    /// Decimal mark the filters and colour rules of `tabs` are written with.
    mark: Option<crate::units::DecimalMark>,
    /// Language of the headers and shared columns: the interface's, set by the shell before `sync`.
    pub lang: ddc_ui::i18n::Lang,
    /// The levels the table lists, in words; empty for a category without levels.
    level: String,
    /// The levels the person chose to list: the whole building until they pick others.
    pub scope: Scope,
    /// Id and name of every level, for the menu of the scope.
    levels: Vec<(i64, String)>,
    /// The model and scope the tab counts were counted for.
    counted: Option<((u64, u64), Scope)>,
    /// The schedule view the table shows (opened from the project browser): its sheet key and
    /// category. Another tab leaves it.
    pub open_view: Option<(String, Cat)>,
    /// The open view's name and whether this tab differs from it: set by the shell each frame.
    pub view_head: Option<(String, bool)>,
    /// Visible rows (indices into `table.rows`) in display order.
    pub ord: Vec<u32>,
    /// Display rows with groups; empty means no grouping (row = position in `ord`).
    lines: Vec<Line>,
    /// Groups the reader folded, by their path of group texts.
    folded: std::collections::HashSet<String>,
    /// Lines on the screen (indices into `lines`; a folded group hides its rows) and the fold
    /// key of each group header among them.
    shown: Vec<(usize, Option<String>)>,
    tot: Vec<Option<f64>>,
    /// Which totals leave rows out; counted with `tot`, it walks every row.
    part: Vec<Option<Partial>>,
    calc_errs: Vec<Option<String>>,
    dirty: bool,
    pub show_filters: bool,
    /// Words looked for in every shown column of the table.
    find: String,
    /// The shown texts of the rows searched, and what they were written with.
    searched: std::collections::HashMap<u32, Vec<String>>,
    searched_as: Option<(Vec<bool>, Units, char, (usize, usize), usize)>,
    /// Field picker window opened from the empty-state action.
    fields_open: bool,
    anchor: Option<usize>,
    /// Active cell: (table row index, column).
    active: Option<(usize, usize)>,
    editing: Option<Editing>,
    /// Selection of rows with no element in the view (rooms).
    local: HashSet<(i64, u32)>,
    last_sel: Vec<Sel>,
    sel_set: HashSet<Sel>,
    own_select: bool,
    /// Scroll offset in points for the next frame.
    pub scroll_to: Option<f32>,
    /// Horizontal scroll offset for the next frame (cursor column into view).
    scroll_x: Option<f32>,
    /// Horizontal viewport of the grid last frame: (offset, width).
    hview: (f32, f32),
    /// The columns of numbers were measured since the rows last changed.
    widened: bool,
    /// Set while the table is read from the right.
    from_right: Option<cols::FromRight>,
    visible: std::ops::Range<usize>,
    pub export_path: String,
    /// Reply of the "Save as" dialog running off the UI thread.
    save_rx: Option<std::sync::mpsc::Receiver<Option<std::path::PathBuf>>>,
    /// Answer of the import "Open" dialog, off the UI thread.
    open_rx: Option<std::sync::mpsc::Receiver<Option<std::path::PathBuf>>>,
    pub import: Option<Pending>,
    /// The import book being read off the UI thread, and a finished read to plan.
    reading: Option<import::Reading>,
    read_done: Option<import::Done>,
    pub counts: Vec<usize>,
    /// Cells applied from each book (by file and project) this session: the base of its next
    /// import, so a value put back in the book after an Apply reads as a change.
    applied: HashMap<(std::path::PathBuf, Option<i64>), super::xlsx_in::Applied>,
}

/// One book, however its path was spelled.
fn book_id(path: &std::path::Path) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Default for View {
    fn default() -> Self {
        let dir = std::env::var_os("USERPROFILE")
            .map(|h| std::path::PathBuf::from(h).join("Documents"))
            .filter(|d| d.is_dir())
            .unwrap_or_else(ddc_model::temp_dir);
        Self {
            cat: Cat::Walls,
            tabs: vec![TabState::default(); Cat::ALL.len()],
            table: None,
            key: None,
            work: None,
            limit: work::BIG,
            renewing: false,
            built_for: Default::default(),
            held: vec![],
            lost: vec![],
            picked: None,
            mark: None,
            lang: crate::start_lang(),
            open_view: None,
            view_head: None,
            ord: vec![],
            lines: vec![],
            folded: Default::default(),
            shown: vec![],
            tot: vec![],
            part: vec![],
            calc_errs: vec![],
            dirty: true,
            show_filters: true,
            find: String::new(),
            searched: Default::default(),
            searched_as: None,
            fields_open: false,
            anchor: None,
            active: None,
            editing: None,
            local: HashSet::new(),
            last_sel: vec![],
            level: String::new(),
            scope: Scope::Building,
            levels: vec![],
            counted: None,
            sel_set: HashSet::new(),
            own_select: false,
            scroll_to: None,
            scroll_x: None,
            hview: (0.0, f32::MAX),
            widened: false,
            from_right: None,
            visible: 0..0,
            export_path: dir.join(crate::tr("sch.ui.file", &[])).to_string_lossy().into_owned(),
            save_rx: None,
            open_rx: None,
            import: None,
            reading: None,
            read_done: None,
            counts: vec![0; Cat::ALL.len()],
            applied: HashMap::new(),
        }
    }
}

impl View {
    /// A cell is being edited: Esc ends the edit, not the table.
    pub(crate) fn editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Clears the marked rows that have no element in the view; false when there were none.
    pub(crate) fn clear_marked(&mut self) -> bool {
        !std::mem::take(&mut self.local).is_empty()
    }

    /// Opens the first cell of the first row that is edited this way, `text` typed in it.
    #[cfg(test)]
    pub(crate) fn edit_first(&mut self, key: Option<&str>, text: &str) {
        let cols = &self.table.as_ref().expect("a table").cols;
        self.editing = Some(match key {
            Some(k) => {
                let j = cols.iter().position(|c| c.key == k && c.edit != Edit::No).expect("a cell to type in");
                Editing::Text(self.ord[0] as usize, j, text.into(), true)
            }
            None => {
                let j = cols.iter().position(|c| c.edit == Edit::Choice).expect("a cell with a list");
                Editing::Choice(self.ord[0] as usize, j)
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn mark_first(&mut self) {
        let r = &self.table.as_ref().expect("a table").rows[self.ord[0] as usize];
        self.local.insert((r.id, r.sub));
    }

    /// After a change of the decimal mark, writes the filters and colour rules of every tab in
    /// the new one: `>4000,5` would be no number, and `>1,234` another one.
    fn follow_mark(&mut self, ed: &Editor) {
        let mark = crate::units::ui_decimal_mark();
        let Some(old) = self.mark.replace(mark).filter(|m| *m != mark) else { return };
        let turn = |t: &str| super::multi::turned_filter(t, old);
        for (cat, t) in Cat::ALL.into_iter().zip(&mut self.tabs) {
            if t.filters.iter().chain(t.format.iter().map(|r| &r.when)).all(|s| turn(s) == *s) {
                continue;
            }
            let mut tb = super::build_scope(ed, cat, self.lang, &self.scope);
            super::formula::append(&mut tb, &t.calcs);
            let mut texts: Vec<(String, String)> =
                tb.cols.iter().zip(&t.filters).map(|(c, f)| (c.key.clone(), f.clone())).collect();
            super::multi::map_filters(&mut texts, &mut t.format, &|k| tb.numeric(k), &turn);
            for (f, (_, new)) in t.filters.iter_mut().zip(texts) {
                *f = new;
            }
        }
        self.key = None;
    }

    /// Rebuild the table if the model, category, units, precision or decimal mark changed.
    pub fn sync(&mut self, ed: &Editor) {
        self.follow_mark(ed);
        let rk = ed.cache_key();
        let key = (rk, self.cat, ed.tool.units, precision(), self.lang);
        self.adopt_level_step(ed, key);
        if self.is_current(key) {
            return;
        }
        let counts = if self.counted.as_ref() != Some(&(rk, self.scope.clone())) || self.counts.iter().all(|c| *c == 0) {
            Cat::ALL.iter().map(|c| count_scope(ed, *c, &self.scope)).collect()
        } else {
            std::mem::take(&mut self.counts)
        };
        let table = super::build_scope(ed, self.cat, self.lang, &self.scope);
        self.install(ed, key, counts, table);
    }

    /// The shown table is the one of `key` and the chosen levels.
    fn is_current(&self, key: work::Key) -> bool {
        self.key == Some(key) && self.counted.as_ref().is_some_and(|c| c.1 == self.scope)
    }

    /// A change of the active level alone leaves a table of all or chosen levels as it is.
    fn adopt_level_step(&mut self, ed: &Editor, key: work::Key) {
        let Some(old) = self.key else { return };
        let rest = |k: work::Key| (k.1, k.2, k.3, k.4);
        if old != key && self.cat.of_level() && rest(old) == rest(key) && ed.level_only(old.0, key.0) {
            self.key = Some(key);
            if let Some(c) = self.counted.as_mut().filter(|c| c.0 == old.0) {
                c.0 = key.0;
            }
        }
    }

    /// Takes a table and the tab counts built for `key` from the model `ed` holds now.
    fn install(&mut self, ed: &Editor, key: work::Key, counts: Vec<usize>, table: Table) {
        self.counts = counts;
        self.counted = Some((key.0, self.scope.clone()));
        self.key = Some(key);
        self.levels = ed.levels().into_iter().map(|l| (l.0, l.1)).collect();
        self.level = if self.cat.of_level() { self.scope.words(ed, self.lang) } else { String::new() };
        self.set_table(table, ed.tool.units);
    }

    pub fn set_table(&mut self, mut tb: Table, u: Units) {
        let t = &mut self.tabs[tb.cat.index()];
        self.calc_errs = super::formula::append(&mut tb, &t.calcs);
        tb.format = t.format.clone();
        t.filters.resize(tb.cols.len(), String::new());
        t.hidden.resize(tb.cols.len(), false);
        // the active cell follows its element and column across rebuilds; gone or other category -> none
        self.active = self.active.and_then(|(ri, j)| {
            let old = self.table.as_ref().filter(|o| o.cat == tb.cat)?;
            let (r, c) = (old.rows.get(ri)?, old.cols.get(j)?);
            let ni = tb.rows.iter().position(|x| x.id == r.id && x.sub == r.sub)?;
            let nj = tb.cols.iter().position(|x| x.key == c.key)?;
            Some((ni, nj))
        });
        // an open cell stays with its element too, or closes with it
        self.editing = self.editing.take().and_then(|e| {
            let old = self.table.as_ref().filter(|o| o.cat == tb.cat)?;
            let at = |ri: usize, j: usize| {
                let (r, c) = (old.rows.get(ri)?, old.cols.get(j)?);
                let ni = tb.rows.iter().position(|x| x.id == r.id && x.sub == r.sub)?;
                Some((ni, tb.cols.iter().position(|x| x.key == c.key)?))
            };
            match e {
                Editing::Text(ri, j, text, first) => at(ri, j).map(|(ri, j)| Editing::Text(ri, j, text, first)),
                Editing::Choice(ri, j) => at(ri, j).map(|(ri, j)| Editing::Choice(ri, j)),
            }
        });
        self.cat = tb.cat;
        self.searched.clear();
        self.table = Some(tb);
        self.dirty = true;
        self.reorder(u);
    }

    fn reorder(&mut self, u: Units) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        self.widened = false;
        let t = &self.tabs[self.cat.index()];
        let Some(tb) = self.table.as_ref() else {
            (self.ord, self.lines, self.tot) = (vec![], vec![], vec![]);
            self.shown.clear();
            self.part.clear();
            return;
        };
        let mut ord = order(tb, &t.filters, t.sort, u);
        if t.phase != PhaseMode::All {
            ord.retain(|&i| super::extra::phase_ok(tb, i as usize, t.phase));
        }
        let words = crate::ui_kit::find::words(&self.find);
        if !words.is_empty() {
            let mark = crate::units::ui_decimal_mark().as_char();
            let as_now = Some((t.hidden.clone(), u, mark, crate::units::precision(), crate::units::frac_denominator()));
            if self.searched_as != as_now {
                self.searched.clear();
                self.searched_as = as_now;
            }
            ord.retain(|&i| {
                // written once: the next letter reads the same texts
                let shown = self.searched.entry(i).or_insert_with(|| {
                    let row = &tb.rows[i as usize];
                    (row.vals.iter().zip(&tb.cols).enumerate())
                        .filter(|(j, _)| !t.hidden.get(*j).copied().unwrap_or(false))
                        .flat_map(|(_, (v, c))| {
                            let text = super::fmt(v, c.kind, u);
                            // "1250" finds a figure shown as "1 250"
                            let plain = matches!(v, super::Val::N(_)).then(|| super::ungrouped(&text, mark));
                            std::iter::once(text).chain(plain)
                        })
                        .collect()
                });
                crate::ui_kit::find::holds(&words, &shown.iter().map(String::as_str).collect::<Vec<_>>())
            });
        }
        let by: Vec<usize> = t
            .group
            .iter()
            .filter_map(|k| tb.cols.iter().position(|c| &c.key == k))
            .collect();
        super::group::sort(tb, &mut ord, &by, u);
        self.lines = super::group::lines(tb, &ord, &by, t.subtotals, u);
        self.reshow();
        self.ord = ord;
        self.tot = self
            .table
            .as_ref()
            .map_or(vec![], |tb| totals(tb, &self.ord));
        self.part = self.table.as_ref().map_or(vec![], |tb| {
            self.tot.iter().enumerate().map(|(j, t)| t.and_then(|_| partial(tb, &self.ord, j))).collect()
        });
    }

    /// One click of the groups menu: rows grouped by the codes of a classification `system`,
    /// with subtotals per code. The assistant's `create_schedule` `classification` lays out the same.
    pub fn group_by_classification(&mut self, system: &str, u: Units) -> Result<(), String> {
        let tb = self.table.as_ref().filter(|tb| tb.cat == self.cat).ok_or("no schedule table")?;
        let key = super::extra::classification_col(&tb.cols, system)?;
        let t = &mut self.tabs[self.cat.index()];
        t.group = vec![key];
        t.subtotals = true;
        self.dirty = true;
        self.reorder(u);
        Ok(())
    }

    /// The cell still being typed, taken out of its editor when it differs from the row.
    pub(crate) fn take_typed(&mut self, u: Units) -> Option<(usize, usize, String)> {
        let Some(Editing::Text(ri, j, text, _)) = &self.editing else {
            return None;
        };
        let (ri, j, text) = (*ri, *j, text.clone());
        self.editing = None;
        let tb = self.table.as_ref()?;
        let was = edit_text(&tb.rows.get(ri)?.vals[j], tb.cols.get(j)?.kind, u);
        (was != text).then_some((ri, j, text))
    }

    /// `text` typed into a cell and not yet accepted.
    #[cfg(test)]
    pub(crate) fn type_cell(&mut self, ri: usize, j: usize, text: &str) {
        self.editing = Some(Editing::Text(ri, j, text.into(), false));
    }

    pub fn visible_cols(&self) -> Vec<usize> {
        let t = &self.tabs[self.cat.index()];
        let n = self.table.as_ref().map_or(0, |tb| tb.cols.len());
        (0..n)
            .filter(|j| !t.hidden.get(*j).copied().unwrap_or(false))
            .collect()
    }

    fn is_on(&self, r: &Row) -> bool {
        on_row(&self.sel_set, &self.local, r)
    }

    /// Selected visible rows in order; if none are selected, all visible rows.
    pub fn copy_rows(&self) -> Vec<u32> {
        let Some(tb) = &self.table else { return vec![] };
        let on: Vec<u32> = self
            .ord
            .iter()
            .copied()
            .filter(|&i| self.is_on(&tb.rows[i as usize]))
            .collect();
        if on.is_empty() {
            self.ord.clone()
        } else {
            on
        }
    }

    pub fn tsv(&self, u: Units) -> String {
        self.table.as_ref().map_or(String::new(), |tb| {
            tsv(tb, &self.copy_rows(), &self.visible_cols(), u)
        })
    }

    /// Active cell place: (row place in view order, column place among visible).
    fn active_pos(&self) -> Option<(usize, usize)> {
        let (ri, j) = self.active?;
        let p = self.ord.iter().position(|&i| i as usize == ri)?;
        let q = self.visible_cols().iter().position(|&c| c == j)?;
        Some((p, q))
    }

    /// Paste a TSV block from the active cell: rows in view order, columns among visible.
    /// Each cell is checked alone; one op (one undo step). Returns the status and a skipped flag.
    pub fn paste(&self, ed: &mut Editor, text: &str) -> (String, bool) {
        let (Some(tb), Some((p0, q0))) = (&self.table, self.active_pos()) else {
            return (crate::tr("sched_edit.no_cell", &[]), true);
        };
        let rows = parse_tsv(text);
        if rows.is_empty() {
            return (crate::tr("sched_edit.nothing", &[]), true);
        }
        let vis = self.visible_cols();
        let mut cells = vec![];
        for (dr, line) in rows.iter().enumerate() {
            let Some(&ri) = self.ord.get(p0 + dr) else { break };
            for (dc, f) in line.iter().enumerate() {
                if let Some(&j) = vis.get(q0 + dc) {
                    cells.push((ri as usize, j, f.clone()));
                }
            }
        }
        let (o, why) = super::extra::write_cells_why(ed, tb, &cells);
        (super::extra::say_why(&o, &why, tb, false), o.skipped() > 0)
    }

    /// Ctrl+D: the active cell value into all selected rows of the same column.
    pub fn fill_down(&self, ed: &mut Editor, u: Units) -> (String, bool) {
        let (Some(tb), Some((ri, j))) = (&self.table, self.active) else {
            return (crate::tr("sched_edit.no_cell", &[]), true);
        };
        let (Some(c), Some(v)) = (tb.cols.get(j), tb.rows.get(ri).and_then(|r| r.vals.get(j))) else {
            return (crate::tr("sched_edit.no_cell", &[]), true);
        };
        let text = edit_text(v, c.kind, u);
        let cells: Vec<(usize, usize, String)> = self
            .ord
            .iter()
            .map(|&i| i as usize)
            .filter(|&i| i != ri && self.is_on(&tb.rows[i]))
            .map(|i| (i, j, text.clone()))
            .collect();
        if cells.is_empty() {
            return (crate::tr("sched_edit.nothing", &[]), true);
        }
        let (o, why) = super::extra::write_cells_why(ed, tb, &cells);
        (super::extra::say_why(&o, &why, tb, true), o.skipped() > 0)
    }

    fn note_selection(&mut self, sel: &[Sel], rh: f32) {
        if sel == self.last_sel.as_slice() {
            return;
        }
        self.last_sel = sel.to_vec();
        self.sel_set = sel.iter().copied().collect();
        if std::mem::take(&mut self.own_select) || sel.is_empty() {
            return;
        }
        let Some(tb) = &self.table else { return };
        let first = self.ord.iter().position(|&i| {
            tb.rows[i as usize]
                .sel
                .is_some_and(|s| self.sel_set.contains(&s))
        });
        let first = first.map(|p| self.line_of(p)).map(|l| self.shown.iter().position(|s| s.0 == l).unwrap_or(l));
        if let Some(p) = first.filter(|p| !self.visible.contains(p)) {
            self.scroll_to = Some(((p as f32 - 2.0).max(0.0)) * rh);
        }
    }

    /// Screenshot: walls grouped by construction phase, group totals, a formula.
    pub fn demo_setup(&mut self) {
        self.cat = Cat::Walls;
        let t = &mut self.tabs[Cat::Walls.index()];
        t.group = vec![super::extra::PH_CREATED.into()];
        t.subtotals = true;
        t.calcs = vec![Calc {
            name: crate::tr("sch.ui.demo_calc", &[]),
            expr: "[side] * 2".into(),
            kind: Kind::Area,
        }];
        self.key = None;
    }

    /// Display row for a position in `ord`.
    /// Group headers and subtotals as shown; empty without grouping.
    pub fn group_lines(&self) -> &[Line] {
        &self.lines
    }

    /// The lines to draw: all of them, minus the rows (and inner groups) of folded groups. A
    /// folded group keeps its header and its subtotal line. Export and copy ignore the folds.
    fn reshow(&mut self) {
        self.shown = display_lines(&self.lines, &self.folded);
    }

    fn toggle_group(&mut self, key: &str) {
        if !self.folded.remove(key) {
            self.folded.insert(key.to_string());
        }
        self.reshow();
    }

    fn line_of(&self, pos: usize) -> usize {
        if self.lines.is_empty() {
            return pos;
        }
        self.lines
            .iter()
            .position(|l| *l == Line::Row(pos))
            .unwrap_or(pos)
    }

    fn click(&mut self, pos: usize, m: egui::Modifiers, sel: &[Sel]) -> Option<Vec<Sel>> {
        let tb = self.table.as_ref()?;
        let row = &tb.rows[self.ord[pos] as usize];
        let range = match (m.shift, self.anchor) {
            (true, Some(a)) => a.min(pos)..=a.max(pos),
            _ => pos..=pos,
        };
        if !m.shift {
            self.anchor = Some(pos);
        }
        let Some(s) = row.sel else {
            let k = (row.id, row.sub);
            if !m.command && !m.shift {
                self.local.clear();
            }
            if m.command && self.local.contains(&k) {
                self.local.remove(&k);
            } else {
                for p in range {
                    let r = &tb.rows[self.ord[p] as usize];
                    self.local.insert((r.id, r.sub));
                }
            }
            return None;
        };
        let mut out: Vec<Sel> = if m.command || m.shift {
            sel.to_vec()
        } else {
            vec![]
        };
        if m.command && !m.shift && out.contains(&s) {
            out.retain(|x| *x != s);
        } else {
            for p in range {
                if let Some(x) = tb.rows[self.ord[p] as usize].sel {
                    if !out.contains(&x) {
                        out.push(x);
                    }
                }
            }
        }
        self.own_select = true;
        Some(out)
    }

    /// Draws the schedule over the whole available area; `sel` is the plan/3D selection.
    pub fn show(&mut self, ui: &mut egui::Ui, th: &Theme, sel: &[Sel], u: Units) -> Vec<Action> {
        let mut acts = vec![];
        if let Some(p) = self.poll_save() {
            acts.push(Action::Export(p));
        }
        if crate::file_pick::ready("ui:schedule") {
            self.start_open(ui.ctx());
        }
        if let Some(p) = self.poll_open() {
            acts.push(Action::Import(p));
        }
        self.poll_read(&mut acts);
        if self.save_rx.is_some() || self.open_rx.is_some() || self.reading.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.reading_window(ui.ctx());
        self.import_window(ui.ctx(), &mut acts);
        let body = egui::TextStyle::Body.resolve(ui.style());
        let rh = (ui.fonts(|f| f.row_height(&body)) + 8.0).round();
        self.note_selection(sel, rh);
        let (sec, pri, acc) = (th.c("text.secondary"), th.c("text.primary"), th.c("accent"));

        // tabs, the schedule view and the close button; then the actions
        let row = egui::vec2(ui.available_width(), ddc_ui::theme::control::TAB_H);
        let turned = self.lang.is_rtl();
        let (near, far) = sides(turned);
        let new_cat = ui
            .allocate_ui_with_layout(row, far, |ui| {
                self.view_bar(ui, th, sel, &mut acts);
                ui.with_layout(near, |ui| {
                    self.tabs_row(ui, th)
                })
                .inner
            })
            .inner;
        self.toolbar(ui, th, u, &mut acts);
        if let Some(c) = new_cat {
            self.cat = c;
            // another category is not the open view any more
            if self.open_view.as_ref().map(|v| v.1) != Some(c) {
                self.open_view = None;
            }
            self.key = None;
            self.find.clear();
            self.editing = None;
            self.anchor = None;
            self.scroll_to = Some(0.0);
        }
        if self.table.as_ref().is_some_and(|t| t.cat == self.cat) {
            self.widen_cols(ui, u, &body);
        }
        self.cursor_keys(ui.ctx(), rh, u);
        let Some(tb) = self.table.as_ref().filter(|t| t.cat == self.cat) else {
            // the grid is not drawn this frame; its keyboard must not go to the window's shortcuts
            if ui.memory(|m| m.has_focus(cursor::focus_id())) {
                cursor::register(ui, ui.available_rect_before_wrap());
            }
            return acts;
        };
        let cols = self.visible_cols();
        let ws = self.col_widths();
        let xs = cols::edges(&ws, &cols);
        let total_w = *xs.last().unwrap();
        let ti = self.cat.index();
        let mut edge = cols::EdgeOut {
            width: None,
            fit: None,
        };
        let mut resort = None;
        let mut refilter = false;
        let mut clicked: Option<(usize, egui::Modifiers)> = None;
        let mut show_row: Option<Vec<Sel>> = None;
        let mut start_edit = None;
        let mut new_active = None;
        let mut commit = None;
        // Tab in an open cell: keep what was typed and go on to the neighbour
        let mut tabbed = None;
        let mut cancel = false;
        // a question lying over the table: its keys and clicks are not the open cell's
        let layer = ui.layer_id();
        let covered = ui.ctx().memory(|m| m.top_modal_layer()).is_some_and(|l| l != layer);
        let stripe = th.c("bg.sunken");
        let sel_bg = th.c("accent.subtle");
        let border = th.c("border.subtle");
        let editing = self.editing.clone();
        // Esc for a window over the table is not for the cell: what is typed there stays
        let esc = crate::ui_kit::canvas_owns_keys(ui.ctx()) && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let active = self.active;
        let (tot, parts) = (&self.tot, &self.part);
        let mut vis = 0..0;
        let (sel_set, local) = (&self.sel_set, &self.local);
        let (ord, lines) = (&self.ord, &self.lines);

        let shown = &self.shown;
        let n_lines = if lines.is_empty() { ord.len() } else { shown.len() };
        let mut toggled: Option<String> = None;
        // an empty table has no rows area: one area scrolls both ways, so its action stays
        // reachable in a short pane. With rows only the rows scroll down, and stay virtual.
        let empty = n_lines == 0;
        let area = if empty { egui::ScrollArea::both() } else { egui::ScrollArea::horizontal() };
        let mut hs = area.id_salt("ddc.table.h").auto_shrink(false);
        let pane = ui.available_rect_before_wrap().x_range();
        // the rows' bar stands over the last column's side: that much stays free beside it
        let gutter = ui.spacing().scroll.allocated_width();
        // a point less than the pane shows: content as wide as the pane may round to wider
        let room = self.from_right.map_or(pane.span(), |f| f.room(pane.span())) - 1.0;
        let wide = match (turned, empty) {
            (true, _) => (total_w + gutter).max(room),
            (false, true) => total_w,
            (false, false) => total_w + gutter,
        };
        let (asked, was) = (self.scroll_x.take(), self.hview.0);
        let to = if turned {
            let from = self.from_right.unwrap_or_default();
            from.offset(wide, pane.span(), asked.unwrap_or(was), asked.is_some())
        } else {
            asked.or(self.from_right.take().map(|_| was))
        };
        if let Some(x) = to {
            hs = hs.horizontal_scroll_offset(x);
        }
        let hout = hs.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_min_width(wide);
                // header
                let (hr, _) = ui.allocate_exact_size(Vec2::new(wide, rh), Sense::hover());
                let start = if turned { hr.right() - total_w } else { hr.left() };
                let hr = Rect::from_x_y_ranges(start..=start + total_w, hr.y_range());
                let lay = cols::Lay { xs: &xs, span: hr.x_range(), turned };
                let p = ui.painter();
                p.line_segment([hr.left_bottom(), hr.right_bottom()], (1.0, border));
                for (k, &j) in cols.iter().enumerate() {
                    let c = &tb.cols[j];
                    let r = lay.cell(k, hr.y_range());
                    let resp = ui.interact(r, ui.id().with(("hdr", j)), Sense::click());
                    if resp.clicked() {
                        resort = Some(j);
                    }
                    let arrow = match self.tabs[ti].sort {
                        Some((s, true)) if s == j => " ▲",
                        Some((s, false)) if s == j => " ▼",
                        _ => "",
                    };
                    let label = format!("{}{arrow}", header(c, u));
                    let col = if c.edit == Edit::No { sec } else { acc };
                    let cut = lay.paint_head(ui, r, &label, body.clone(), col, c.kind.numeric());
                    let hint = match c.edit {
                        Edit::No => crate::tr("sch.ui.hdr_sort", &[("col", &header(c, u))]),
                        _ => crate::tr("sch.ui.hdr_edit", &[("col", &header(c, u))]),
                    };
                    let near_edge = ui
                        .input(|i| i.pointer.hover_pos())
                        .is_some_and(|q| cols::hit_edge(lay.from_start(q.x), &xs, cols::SLOP).is_some());
                    if !near_edge {
                        resp.on_hover_text(if cut {
                            format!("{}\n{hint}", header(c, u))
                        } else {
                            hint
                        });
                    }
                }
                for (k, &j) in cols.iter().enumerate() {
                    cols::edge_widget(ui, hr, (lay.at(xs[k + 1]), turned), j, ws[j], acc, &mut edge);
                }
                // filters
                if self.show_filters {
                    let fh = th.d().control;
                    let (fr, _) = ui.allocate_exact_size(Vec2::new(wide, fh), Sense::hover());
                    let view = ui.clip_rect();
                    for (k, &j) in cols.iter().enumerate() {
                        let full = lay.cell(k, fr.y_range()).shrink2(Vec2::new(2.0, 0.0));
                        // a field is as wide as the part the sideways scroll shows; one
                        // scrolled out is not drawn unless it is being typed in
                        let fid = ui.id().with(("ddc.sch.filter", j));
                        let typing = ui.memory(|m| m.has_focus(fid));
                        let shown = full.intersect(view);
                        let r = if typing {
                            full
                        } else if shown.width() >= FILTER_MIN_W {
                            Rect::from_x_y_ranges(shown.x_range(), full.y_range())
                        } else {
                            continue;
                        };
                        let hint = if tb.cols[j].kind.numeric() {
                            ">0  1..10  =5".to_string()
                        } else {
                            crate::tr("sch.ui.filter_hint", &[])
                        };
                        let buf = &mut self.tabs[ti].filters[j];
                        let out = ui
                            .scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                                ddc_ui::widgets::TextField::new(buf)
                                    .id(fid)
                                    .hint(&hint)
                                    .labelled_by(egui::Id::new(("ddc.sch.filter.lbl", j)), &hint)
                                    .width(r.width())
                                    .show(ui, th)
                            })
                            .inner;
                        if out.changed {
                            refilter = true;
                        }
                    }
                }
                // rows: visible only
                let foot = rh + 2.0;
                let rows_h = (ui.available_height() - foot).max(rh);
                let mut sa = egui::ScrollArea::vertical()
                    .id_salt("ddc.table.rows")
                    .auto_shrink(false)
                    .max_height(rows_h);
                // three rows where the window has the height; egui's own floor is under that
                if ui.ctx().screen_rect().height() >= ROOMY_ROWS_FROM {
                    sa = sa.min_scrolled_height(3.0 * rh + 1.0);
                }
                if let Some(off) = self.scroll_to.take() {
                    sa = sa.vertical_scroll_offset(off);
                }
                let mut totals = true;
                // rows taken off a table being renewed are not an empty schedule
                if empty && !self.renewing {
                    let shown_cols = (0..tb.cols.len())
                        .filter(|j| !self.tabs[ti].hidden.get(*j).copied().unwrap_or(false))
                        .count();
                    let (k, act) = empty_action(tb.rows.len(), shown_cols);
                    let top = ui.cursor().top();
                    let a = match act {
                        EmptyAction::AddField => "empty.schedule.action".to_string(),
                        EmptyAction::ClearFilter => format!("empty.{k}.action"),
                    };
                    // centred in what the pane shows, not in the width of all columns
                    let view = ui.clip_rect().x_range();
                    let room = Rect::from_x_y_ranges(view, top..=top + ui.available_height().max(1.0));
                    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| empty_message(ui, th, k, &a));
                    let clicked = shown.inner;
                    // a pane too low for the header and the message shows the message from its
                    // title, once: a scroll of the person's own back to the header stays
                    let once = egui::Id::new(("sched.empty.seen", k));
                    let msg = shown.response.rect;
                    if !ui.ctx().data(|d| d.get_temp::<bool>(once).unwrap_or(false)) {
                        if !ui.clip_rect().contains_rect(msg) {
                            ui.scroll_to_rect(msg, Some(egui::Align::Min));
                        }
                        // a pass egui throws away was laid out at a size not yet final
                        if !ui.ctx().will_discard() {
                            ui.ctx().data_mut(|d| d.insert_temp(once, true));
                        }
                    }
                    // the totals stay at the foot of a tall pane; a short one has no room for a
                    // zero count under the action
                    totals = ui.available_height() >= foot;
                    if totals {
                        ui.add_space(ui.available_height() - foot);
                    }
                    let area = Rect::from_x_y_ranges(hr.x_range(), top..=ui.cursor().top());
                    cursor::register(ui, area);
                    if clicked {
                        match act {
                            EmptyAction::AddField => self.fields_open = true,
                            EmptyAction::ClearFilter => {
                                self.tabs[ti].filters.iter_mut().for_each(String::clear);
                                self.find.clear();
                                refilter = true;
                            }
                        }
                    }
                }
                if self.fields_open {
                    let mut open = true;
                    crate::ui_kit::Dialog::new(
                        "sch.fields",
                        crate::tr("sched_toolbar.fields_title", &[]),
                        crate::ui_kit::DialogSize::Form,
                    )
                        .id(egui::Id::new("ddc.table.fields"))
                        .open(&mut open)
                        .scroll_body()
                        .show(ui.ctx(), |ui| {
                            for (j, c) in tb.cols.iter().enumerate() {
                                let mut on = !self.tabs[ti].hidden[j];
                                if ddc_ui::widgets::checkbox(ui, th, &mut on, &header(c, u))
                                    .changed()
                                {
                                    self.tabs[ti].hidden[j] = !on;
                                }
                            }
                        });
                    self.fields_open = open;
                }
                if !empty {
                    // read from the right the rows area is what the pane shows, not all columns:
                    // its bar stays at the left edge of the pane
                    let mut place = egui::UiBuilder::new();
                    if turned {
                        let top = ui.cursor().top();
                        place = place.max_rect(Rect::from_x_y_ranges(pane, top..=top + rows_h));
                    }
                    ui.scope_builder(place, |ui| {
                    let plain = if turned { crate::ui_kit::bar_on_left(ui) } else { ui.spacing().scroll };
                    let grid = sa.show_rows(ui, rh, n_lines, |ui, range| {
                        ui.spacing_mut().scroll = plain;
                        if turned && n_lines as f32 * rh > rows_h {
                            let mut clip = ui.clip_rect();
                            clip.min.x = clip.min.x.max(pane.min + gutter);
                            ui.set_clip_rect(clip);
                        }
                        ui.spacing_mut().item_spacing.y = 0.0;
                        vis = range.clone();
                        for li in range {
                            let at = shown.get(li);
                            let pos = match at.and_then(|s| lines.get(s.0)) {
                                None => li,
                                Some(Line::Row(p)) => *p,
                                Some(l) => {
                                    let key = at.and_then(|s| s.1.as_ref());
                                    let sense = if key.is_some() { Sense::click() } else { Sense::hover() };
                                    let (rr, resp) = line(ui, &lay, rh, sense);
                                    let colors = (pri, sec, stripe);
                                    let folded = key.is_some_and(|k| self.folded.contains(k));
                                    let cut = group_line(ui, rr, l, tb, &cols, &lay, &body, colors, u, folded);
                                    if let Some(k) = key {
                                        let tip = crate::tr(if folded { "sch.group_unfold" } else { "sch.group_fold" }, &[]);
                                        let tip = cut.map_or(tip.clone(), |s| format!("{s}\n{tip}"));
                                        if resp.on_hover_text(tip).clicked() {
                                            toggled = Some(k.clone());
                                        }
                                    }
                                    continue;
                                }
                            };
                            let ri = ord[pos] as usize;
                            let row = &tb.rows[ri];
                            let (rr, resp) = line(ui, &lay, rh, Sense::click());
                            let on = on_row(sel_set, local, row);
                            let p = ui.painter();
                            if on {
                                p.rect_filled(rr, 0.0, sel_bg);
                            } else if pos % 2 == 1 {
                                p.rect_filled(rr, 0.0, stripe);
                            }
                            if resp.hovered() && !on {
                                p.rect_stroke(rr, 0.0, (1.0, border), egui::StrokeKind::Inside);
                            }
                            let col_at = resp.interact_pointer_pos().and_then(|q| lay.col_at(q.x));
                            if resp.clicked() || resp.double_clicked() {
                                new_active = col_at.map(|k| (ri, cols[k]));
                            }
                            if resp.double_clicked() {
                                match col_at {
                                    Some(k) if tb.cols[cols[k]].edit != Edit::No => {
                                        start_edit = Some((ri, cols[k]));
                                    }
                                    _ => show_row = row.sel.map(|s| vec![s]),
                                }
                            } else if resp.clicked() {
                                clicked = Some((pos, ui.input(|i| i.modifiers)));
                            }
                            let mut tip = None;
                            let hover = ui.input(|i| i.pointer.hover_pos());
                            // the selection stays one colour across the row
                            let fills = if on { vec![] } else { paint::fills(tb, row, &cols, u) };
                            for (k, &j) in cols.iter().enumerate() {
                                let c = &tb.cols[j];
                                let r = lay.cell(k, rr.y_range());
                                if let Some(Editing::Text(er, ec, _, _)) = &editing {
                                    if *er == ri && *ec == j {
                                        continue;
                                    }
                                }
                                let mut s = fmt(&row.vals[j], c.kind, u);
                                let gap = super::gap_tip(tb, ri, j);
                                if gap.is_some() {
                                    s.push_str(" *");
                                }
                                let fill = fills.iter().find(|f| f.0 == k).map(|f| f.1);
                                if let Some(c) = fill {
                                    ui.painter().rect_filled(r, 0.0, cols::rgb(c));
                                }
                                let cut = lay.paint_cell(
                                    ui,
                                    r,
                                    0.0,
                                    &s,
                                    body.clone(),
                                    if fill.is_some() { cols::rgb(paint::INK) } else { pri },
                                    c.kind.numeric(),
                                );
                                if (cut || gap.is_some()) && hover.is_some_and(|q| r.contains(q)) {
                                    tip = Some(match gap {
                                        Some(why) if cut => format!("{s}\n{why}"),
                                        Some(why) => why,
                                        None => s,
                                    });
                                }
                            }
                            if let (Some(s), true) = (tip, resp.hovered()) {
                                resp.on_hover_text(s);
                            }
                            cursor::paint_active(ui, rr, &lay, &cols, active, ri, th);
                            // cell editor over the row
                            match &editing {
                                Some(Editing::Text(er, ec, _, first)) if *er == ri => {
                                    let k = cols.iter().position(|j| j == ec);
                                    if let (Some(k), Some(Editing::Text(_, _, buf, _))) =
                                        (k, self.editing.as_mut())
                                    {
                                        let r = lay.cell(k, rr.y_range()).shrink(1.0);
                                        let side = if turned { egui::Align::Max } else { egui::Align::Min };
                                        // taken before the field, which would move the focus or type it
                                        let tab = (!covered).then(|| ui.input_mut(|i| {
                                            use egui::{Key, Modifiers as M};
                                            if i.consume_key(M::SHIFT, Key::Tab) {
                                                Some(cursor::NavKey::BackTab)
                                            } else {
                                                i.consume_key(M::NONE, Key::Tab).then_some(cursor::NavKey::Tab)
                                            }
                                        })).flatten();
                                        let out = ui.put(
                                            r,
                                            egui::TextEdit::singleline(buf)
                                                .lock_focus(true)
                                                .desired_width(r.width())
                                                .horizontal_align(side),
                                        );
                                        if *first && !covered {
                                            out.request_focus();
                                        }
                                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                                        if covered {
                                        } else if esc {
                                            cancel = true;
                                        } else if out.lost_focus() || enter || tab.is_some() {
                                            tabbed = tab;
                                            commit = Some((ri, *ec, buf.clone()));
                                        }
                                    }
                                }
                                Some(Editing::Choice(er, ec)) if *er == ri => {
                                    if let Some(k) = cols.iter().position(|j| j == ec) {
                                        if !covered {
                                            crate::ui_kit::hold_esc(ui.ctx());
                                        }
                                        let (corner, at) = lay.under(lay.cell(k, rr.y_range()));
                                        let a = egui::Area::new(ui.id().with("ddc.table.choice"))
                                            .order(egui::Order::Foreground)
                                            .pivot(corner)
                                            .fixed_pos(at)
                                            .show(ui.ctx(), |ui| {
                                                egui::Frame::popup(ui.style()).show(ui, |ui| {
                                                    ui.set_min_width(xs[k + 1] - xs[k]);
                                                    let cur = fmt(&row.vals[*ec], Kind::Text, u);
                                                    for ch in &tb.cols[*ec].choices {
                                                        if ui.selectable_label(*ch == cur, ch).clicked()
                                                        {
                                                            commit = Some((ri, *ec, ch.clone()));
                                                        }
                                                    }
                                                });
                                            });
                                        let outside = ui.input(|i| {
                                            i.pointer.any_pressed()
                                                && i.pointer
                                                    .interact_pos()
                                                    .is_some_and(|q| !a.response.rect.contains(q))
                                        });
                                        // the open list holds Esc back from the canvas, so `esc` is not set for it
                                        if !covered
                                            && (ui.input(|i| i.key_pressed(egui::Key::Escape))
                                                || (outside && commit.is_none()))
                                        {
                                            cancel = true;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    });
                    crate::ui_kit::mark_scroll(ui, &grid);
                    cursor::register(ui, grid.inner_rect);
                    // read by the layout test: rows that fit wholly
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("ddc.table.whole_rows"), (grid.inner_rect.height() / rh) as usize));
                    });
                }
                if !totals {
                    return;
                }
                // totals
                let (fr, _) = ui.allocate_exact_size(Vec2::new(wide, foot), Sense::hover());
                let fr = Rect::from_x_y_ranges(hr.x_range(), fr.y_range());
                let p = ui.painter();
                p.line_segment([fr.left_top(), fr.right_top()], (1.0, border));
                for (k, &j) in cols.iter().enumerate() {
                    let c = &tb.cols[j];
                    let mut r = lay.cell(k, fr.y_range());
                    let tj = tot.get(j).copied().flatten();
                    let part = parts.get(j).and_then(Option::as_ref);
                    let s = match tj {
                        Some(x) if part.is_some() => part.map_or_else(String::new, |p| p.label(&fmt(&Val::N(x), c.kind, u))),
                        Some(x) => fmt(&Val::N(x), c.kind, u),
                        None if k == 0 => {
                            // the count label runs on over the empty cells up to the next total
                            let end = cols
                                .iter()
                                .enumerate()
                                .skip(1)
                                .find(|(_, &j2)| tot.get(j2).copied().flatten().is_some())
                                .map_or(cols.len(), |(k2, _)| k2);
                            r = lay.cells(0, end.min(xs.len() - 1), fr.y_range());
                            crate::tr("sch.total", &[("n", &fmt_num(ord.len() as f64, 0))])
                        }
                        None => continue,
                    };
                    let f = egui::FontId::new(body.size, body.family.clone());
                    let right = c.kind.numeric() && tj.is_some();
                    let cut = lay.paint_cell(ui, r, 0.0, &s, f, pri, right);
                    let tips = cut.then_some(s).into_iter().chain(part.map(|p| p.tip())).collect();
                    cols::cell_tip(ui, r, ui.id().with(("sch_partial", j)), tips);
                }
            });
        let view = hout.inner_rect.width();
        self.hview = (hout.state.offset.x, view - gutter);
        if turned {
            let from = self.from_right.get_or_insert_with(Default::default);
            let at = from.note(wide, pane.span(), view, hout.state.offset.x);
            // a bar beside the content showed less than was reckoned with
            let miss = to.is_some() && at > asked.unwrap_or(was) + 0.5;
            if miss {
                self.scroll_x = Some(asked.unwrap_or(was));
                ui.ctx().request_repaint();
            }
            self.hview = (at, view - gutter);
        }
        crate::ui_kit::mark_hscroll_viewport(ui.ctx(), hout.inner_rect);
        if empty {
            crate::ui_kit::mark_scroll(ui, &hout);
        }
        self.visible = vis;
        if let Some(Editing::Text(_, _, _, first)) = self.editing.as_mut() {
            // takes the focus back once the question is answered
            *first = covered;
        }
        if let Some((ri, j)) = start_edit {
            let c = &tb.cols[j];
            self.editing = Some(match c.edit {
                Edit::Choice => Editing::Choice(ri, j),
                _ => Editing::Text(ri, j, edit_text(&tb.rows[ri].vals[j], c.kind, u), true),
            });
        }
        // a cell scrolled out of sight is not drawn, Esc ends its edit too
        cancel |= editing.is_some() && esc;
        if let Some((ri, j, text)) = commit {
            self.editing = None;
            // an untouched field writes nothing: its text may be rounded
            let shown = self.table.as_ref().and_then(|t| Some(edit_text(t.rows.get(ri)?.vals.get(j)?, t.cols.get(j)?.kind, u)));
            if shown.as_ref() != Some(&text) {
                acts.push(Action::Edit(ri, j, text));
            }
            self.after_edit(ui.ctx(), Some((ri, j)), rh);
            if let Some(k) = tabbed {
                self.step_from(ui.ctx(), (ri, j), k, rh);
            }
        } else if cancel {
            self.editing = None;
            self.after_edit(ui.ctx(), None, rh);
        }
        if let Some(k) = toggled {
            self.toggle_group(&k);
        }
        if new_active.is_some() {
            self.active = new_active;
            cursor::take_focus(ui);
        }
        if let Some((pos, m)) = clicked {
            if let Some(s) = self.click(pos, m, sel) {
                acts.push(Action::Select(s));
            }
        }
        if let Some(s) = show_row {
            self.own_select = true;
            acts.push(Action::Show(s));
        }
        if let Some((j, w)) = edge.width {
            self.set_col_width(j, w);
        }
        if let Some(j) = edge.fit {
            let w = self.fit_width(ui, j, u, &body);
            self.set_col_width(j, w);
        }
        if let Some(j) = resort {
            let t = &mut self.tabs[ti];
            t.sort = match t.sort {
                Some((s, true)) if s == j => Some((j, false)),
                Some((s, false)) if s == j => None,
                _ => Some((j, true)),
            };
            self.dirty = true;
        }
        if refilter {
            self.dirty = true;
        }
        if self.dirty {
            self.anchor = None;
            self.reorder(u);
        }
        acts
    }
}

impl View {
    /// Opens "Save as" on a separate thread so the egui frame is not blocked.
    fn start_save(&mut self, ctx: &egui::Context) {
        if self.save_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (cur, ctx) = (self.export_path.clone(), ctx.clone());
        let wake = ctx.clone();
        // a file dialog only; a crash drops the sender, which poll_save reads as "cancelled"
        let _ = crate::jobs::spawn_or_later(
            "sched-save-dialog",
            move || {
                let _ = tx.send(save_dialog(&cur));
                ctx.request_repaint();
            },
            move |_| wake.request_repaint(),
        );
        self.save_rx = Some(rx);
    }

    /// Takes the dialog result if ready; cancellation or a dropped thread clears the pending state.
    fn poll_save(&mut self) -> Option<std::path::PathBuf> {
        use std::sync::mpsc::TryRecvError::{Disconnected, Empty};
        let got = match self.save_rx.as_ref()?.try_recv() {
            Ok(p) => p,
            Err(Empty) => return None,
            Err(Disconnected) => None,
        };
        self.save_rx = None;
        let p = got?;
        self.export_path = p.to_string_lossy().into_owned();
        Some(p)
    }
}

impl View {
    /// Import "Open" dialog in its own thread: the egui frame is not blocked.
    fn start_open(&mut self, ctx: &egui::Context) {
        if self.open_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (cur, ctx) = (self.export_path.clone(), ctx.clone());
        let wake = ctx.clone();
        // a file dialog only; a crash drops the sender, which poll_open reads as "cancelled"
        let _ = crate::jobs::spawn_or_later(
            "sched-open-dialog",
            move || {
                let _ = tx.send(open_dialog(&cur));
                ctx.request_repaint();
            },
            move |_| wake.request_repaint(),
        );
        self.open_rx = Some(rx);
    }

    fn poll_open(&mut self) -> Option<std::path::PathBuf> {
        use std::sync::mpsc::TryRecvError::{Disconnected, Empty};
        let got = match self.open_rx.as_ref()?.try_recv() {
            Ok(p) => p,
            Err(Empty) => return None,
            Err(Disconnected) => None,
        };
        self.open_rx = None;
        got
    }
}

/// TSV block: lines by newline, fields by tab; a trailing newline is not a line.
fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let t = text.trim_end_matches(['\r', '\n']);
    if t.is_empty() {
        return vec![];
    }
    t.split('\n')
        .map(|l| l.trim_end_matches('\r').split('\t').map(str::to_string).collect())
        .collect()
}

fn kind_name(k: Kind) -> String {
    crate::tr(
        match k {
            Kind::Num | Kind::Text => "sch.kind.num",
            Kind::Int => "sch.kind.int",
            Kind::Len => "sch.kind.len",
            Kind::Area => "sch.kind.area",
            Kind::Vol => "sch.kind.vol",
            Kind::Pct => "sch.kind.pct",
            Kind::Mass => "sch.kind.mass",
        },
        &[],
    )
}

/// Lines on the screen with the fold key of each header: a folded group hides its rows and
/// inner groups but keeps its own header and subtotal.
fn display_lines(lines: &[Line], folded: &std::collections::HashSet<String>) -> Vec<(usize, Option<String>)> {
    let mut out = vec![];
    // open groups: (depth, path, folded)
    let mut stack: Vec<(u8, String, bool)> = vec![];
    for (i, l) in lines.iter().enumerate() {
        match l {
            Line::Head { depth, text, .. } => {
                stack.retain(|e| e.0 < *depth);
                let path = match stack.last() {
                    Some(p) => format!("{}\u{1f}{text}", p.1),
                    None => text.clone(),
                };
                if !stack.iter().any(|e| e.2) {
                    out.push((i, Some(path.clone())));
                }
                let f = folded.contains(&path);
                stack.push((*depth, path, f));
            }
            Line::Row(_) => {
                if !stack.iter().any(|e| e.2) {
                    out.push((i, None));
                }
            }
            Line::Sub { depth, .. } => {
                if !stack.iter().any(|e| e.0 < *depth && e.2) {
                    out.push((i, None));
                }
                stack.retain(|e| e.0 < *depth);
            }
        }
    }
    out
}

/// The layouts of a line of controls: from the side the language reads from, and from the other.
fn sides(turned: bool) -> (egui::Layout, egui::Layout) {
    let (l, r) = (
        egui::Layout::left_to_right(egui::Align::Center),
        egui::Layout::right_to_left(egui::Align::Center),
    );
    if turned { (r, l) } else { (l, r) }
}

/// Room for one line of the table, and the line as wide as its columns.
fn line(ui: &mut egui::Ui, lay: &cols::Lay, h: f32, sense: Sense) -> (Rect, egui::Response) {
    if !lay.turned {
        return ui.allocate_exact_size(Vec2::new(lay.span.span(), h), sense);
    }
    let (id, room) = ui.allocate_space(Vec2::new(ui.available_width(), h));
    let rr = Rect::from_x_y_ranges(lay.span, room.y_range());
    (rr, ui.interact(rr, id, sense))
}

/// A group header or its subtotal. Returns the text of a header that is not shown whole.
#[allow(clippy::too_many_arguments)]
fn group_line(
    ui: &egui::Ui,
    rr: Rect,
    l: &Line,
    tb: &Table,
    cols: &[usize],
    lay: &cols::Lay,
    body: &egui::FontId,
    (pri, sec, fill): (egui::Color32, egui::Color32, egui::Color32),
    u: Units,
    folded: bool,
) -> Option<String> {
    use ddc_ui::widgets::text::paint_shown;
    let p = ui.painter();
    match l {
        Line::Head { depth, text, n } => {
            p.rect_filled(rr, 0.0, fill);
            let indent = 6.0 + *depth as f32 * 14.0;
            let say = format!("{text} · {}", fmt_num(*n as f64, 0));
            let mut r = rr;
            let cut = if lay.turned {
                let at = egui::pos2(rr.right() - indent, rr.center().y);
                let mark = if folded { "◂" } else { "▾" };
                let mark = p.text(at, Align2::RIGHT_CENTER, mark, body.clone(), pri);
                r.max.x = mark.left() - 4.0;
                paint_shown(ui, r, &say, body.clone(), pri, egui::Align::Max)
            } else {
                r.min.x += indent;
                let line = format!("{} {say}", if folded { "▸" } else { "▾" });
                paint_shown(ui, r, &line, body.clone(), pri, egui::Align::Min)
            };
            return cut.then_some(say);
        }
        Line::Sub { depth, tot, n, common, agg, part } => {
            for (k, &j) in cols.iter().enumerate() {
                let c = &tb.cols[j];
                let r = lay.cell(k, rr.y_range());
                let part = part.get(j).and_then(Option::as_ref);
                let (s, right, indent) = match tot.get(j).copied().flatten() {
                    Some(v) => {
                        let s = fmt(&Val::N(v), c.kind, u);
                        (part.map_or(s.clone(), |p| p.label(&s)), true, 0.0)
                    }
                    None if k == 0 => (
                        crate::tr("sch.group_total", &[("n", &fmt_num(*n as f64, 0))]),
                        false,
                        *depth as f32 * 14.0,
                    ),
                    None => (super::common_text(common.get(j)), c.kind.numeric(), 0.0),
                };
                if s.is_empty() {
                    continue;
                }
                let cut = lay.paint_cell(ui, r, indent, &s, body.clone(), sec, right);
                let mut tips: Vec<String> = cut.then_some(s).into_iter().collect();
                if let Some(p) = part {
                    tips.push(p.tip());
                } else if let Some(a) = agg.get(j).copied().flatten().filter(|a| a.count > 0) {
                    let at = |x: f64| fmt(&Val::N(x), c.kind, u);
                    tips.push(crate::tr(
                        "sch.agg_tip",
                        &[
                            ("n", &fmt_num(a.count as f64, 0)),
                            ("min", &at(a.min)),
                            ("max", &at(a.max)),
                        ],
                    ));
                }
                cols::cell_tip(ui, r, ui.id().with(("sch.agg", rr.min.y as i32, j)), tips);
            }
            p.line_segment(
                [rr.left_bottom(), rr.right_bottom()],
                (0.5, sec.gamma_multiply(0.4)),
            );
        }
        Line::Row(_) => {}
    }
    None
}

fn on_row(sel: &HashSet<Sel>, local: &HashSet<(i64, u32)>, r: &Row) -> bool {
    match r.sel {
        Some(s) => sel.contains(&s),
        None => local.contains(&(r.id, r.sub)),
    }
}

/// System "Save as" window (.xlsx); `None` if cancelled or the window is unavailable.
pub(crate) fn save_dialog(current: &str) -> Option<std::path::PathBuf> {
    crate::file_pick::save_checked(current, &EXPORT_EXTS, |at| {
        let cur = std::path::Path::new(at);
        let mut d = crate::file_pick::Dlg::new()
            .set_title(crate::tr("sch.ui.save_title", &[]))
            .add_filter("XLSX", &["xlsx"])
            .add_filter("CSV", &["csv"])
            .add_filter("PDF", &["pdf"]);
        if let Some(dir) = cur.parent().filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        }
        if let Some(n) = cur.file_name() {
            d = d.set_file_name(n.to_string_lossy());
        }
        d.save_file()
    })
}

/// The formats a table is exported to; the first is the one a bare name gets.
pub(crate) const EXPORT_EXTS: [&str; 3] = ["xlsx", "csv", "pdf"];

/// What the empty schedule offers: no rows or no visible fields -> add a field; rows hidden by a
/// filter -> clear the filter. Returns the empty-state key and the action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmptyAction {
    AddField,
    ClearFilter,
}

/// The message of an empty table. A short pane shows it right under the header: the padding that
/// centres it in a tall one would push it out of view.
fn empty_message(ui: &mut egui::Ui, th: &Theme, what: &str, action: &str) -> bool {
    use ddc_ui::{theme::space, widgets};
    if ui.available_height() >= widgets::surface::empty_content_h(false, true, true) + 2.0 * space::XL {
        return crate::ui_kit::empty_state_action(ui, what, action);
    }
    let t = |part: &str| crate::tr(&format!("empty.{what}.{part}"), &[]);
    widgets::empty_state_compact(ui, th, &t("title"), &t("hint"));
    ui.vertical_centered(|ui| widgets::Button::primary(&crate::tr(action, &[])).show(ui, th).clicked()).inner
}

fn empty_action(rows: usize, visible_cols: usize) -> (&'static str, EmptyAction) {
    if visible_cols == 0 {
        ("schedule_fields", EmptyAction::AddField)
    } else if rows == 0 {
        ("schedule", EmptyAction::AddField)
    } else {
        ("schedule_filtered", EmptyAction::ClearFilter)
    }
}

/// System "Open" dialog for a schedule book (.xlsx); `None` when cancelled.
pub(crate) fn open_dialog(current: &str) -> Option<std::path::PathBuf> {
    let cur = std::path::Path::new(current);
    let mut d = crate::file_pick::Dlg::new()
        .set_title(crate::tr("sched_import.open_title", &[]))
        .add_filter("XLSX", &["xlsx"]);
    if let Some(dir) = cur.parent().filter(|d| d.is_dir()) {
        d = d.set_directory(dir);
    }
    d.pick_file_for("ui:schedule")
}

#[cfg(test)]
mod tests {
    #[test]
    fn empty_schedule_action_per_state() {
        use super::{empty_action, EmptyAction::*};
        assert_eq!(empty_action(5, 0), ("schedule_fields", AddField));
        assert_eq!(empty_action(0, 4), ("schedule", AddField));
        assert_eq!(empty_action(5, 4), ("schedule_filtered", ClearFilter));
    }

    use super::*;

    #[test]
    fn a_typed_export_path_gets_its_extension_and_an_existing_file_is_noticed() {
        use crate::file_pick::{export_target, save_checked};
        let dir = ddc_model::temp_dir().join(format!("ddc_export_name_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("walls 2.1");
        let (to, exists) = export_target(&base.to_string_lossy(), &EXPORT_EXTS);
        assert_eq!(to, dir.join("walls 2.1.xlsx"));
        assert!(!exists);
        std::fs::write(&to, b"x").unwrap();
        assert!(export_target(&base.to_string_lossy(), &EXPORT_EXTS).1);
        assert_eq!(export_target("a.CSV", &EXPORT_EXTS).0, std::path::PathBuf::from("a.CSV"));
        // the bare name picked in a dialog: asked again, with the name that would be replaced
        let asked = std::cell::RefCell::new(vec![]);
        let got = save_checked("x", &EXPORT_EXTS, |at| {
            asked.borrow_mut().push(at.to_string());
            Some(if asked.borrow().len() == 1 { base.clone() } else { at.into() })
        });
        assert_eq!(got, Some(to.clone()));
        assert_eq!(asked.borrow()[1], to.to_string_lossy());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_letter_reads_the_texts_already_written() {
        let mut v = View::default();
        v.set_table(synth(3), Units::Metric);
        let search = |v: &mut View, what: &str| {
            v.find = what.into();
            v.dirty = true;
            v.reorder(Units::Metric);
            v.ord.len()
        };
        assert_eq!(search(&mut v, "mason"), 3);
        // changed behind the search: only a new table or an echo writes the texts again
        v.table.as_mut().unwrap().rows[0].vals[1] = Val::T("Timber".into());
        assert_eq!(search(&mut v, "masonr"), 3);
        v.echo(0, 1, "Timber", Units::Metric);
        assert_eq!(search(&mut v, "masonry"), 2);
    }

    #[test]
    fn save_dialog_result_is_polled_without_blocking() {
        let mut v = View::default();
        assert_eq!(v.poll_save(), None);
        let (tx, rx) = std::sync::mpsc::channel();
        v.save_rx = Some(rx);
        assert_eq!(v.poll_save(), None);
        assert!(v.save_rx.is_some(), "waiting for a reply");
        tx.send(Some("a.xlsx".into())).unwrap();
        assert_eq!(v.poll_save(), Some("a.xlsx".into()));
        assert!(v.save_rx.is_none());
        assert_eq!(v.export_path, "a.xlsx");
        let (tx, rx) = std::sync::mpsc::channel::<Option<std::path::PathBuf>>();
        v.save_rx = Some(rx);
        drop(tx);
        assert_eq!(v.poll_save(), None);
        assert!(v.save_rx.is_none(), "a dropped channel clears the wait");
    }

    fn synth(n: usize) -> Table {
        use Edit as E;
        let cols = vec![
            col("id", "№", Kind::Int, E::No),
            col("type", "Type", Kind::Text, E::Choice),
            col("len", "Length", Kind::Len, E::Num),
            col("h", "Height", Kind::Len, E::Num),
            col("th", "Thickness", Kind::Len, E::No),
            col("plan", "Plan area", Kind::Area, E::No),
            col("side", "Side face area", Kind::Area, E::No),
            col("vol", "Volume", Kind::Vol, E::No),
            col("ops", "Openings", Kind::Int, E::No),
        ];
        let rows = (0..n)
            .map(|i| {
                let l = 1.0 + (i % 97) as f64 * 0.137;
                Row {
                    sel: Some(Sel::Wall(i as i64 + 1)),
                    id: i as i64 + 1,
                    sub: 0,
                    vals: vec![
                        Val::N(i as f64 + 1.0),
                        Val::T(format!("Masonry {}", 100 + (i % 7) * 50)),
                        Val::N(l),
                        Val::N(3.0),
                        Val::N(0.2),
                        Val::N(l * 0.2),
                        Val::N(l * 3.0),
                        Val::N(l * 0.6),
                        Val::N((i % 3) as f64),
                    ],
                }
            })
            .collect();
        Table {
            cat: Cat::Walls,
            cols,
            rows,
            row_phase: vec![None; n], levels: Default::default(), scope: Default::default(),
            phases: vec![],
            format: vec![],
            gaps: Default::default(),
        }
    }

    fn input(t: f64) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1600.0, 900.0),
            )),
            time: Some(t),
            ..Default::default()
        }
    }

    /// 100,000 rows: frame-by-frame scrolling fits in 60 fps (UI + tessellation).
    #[test]
    fn scroll_100k_rows_frame_time() {
        scroll_100k(false);
    }

    /// Strict budget, 16.6 ms at p95; runs in `cargo test --release` (wall-clock budgets mean
    /// nothing in a loaded debug build).
    #[test]
    #[cfg(not(debug_assertions))]
    fn scroll_100k_rows_frame_time_release() {
        scroll_100k(true);
    }

    fn scroll_100k(strict: bool) {
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let mut v = View::default();
        let t0 = web_time::Instant::now();
        v.set_table(synth(100_000), Units::Metric);
        let build_ms = t0.elapsed().as_secs_f64() * 1e3;
        let ctx = ddc_ui::theme::headless_ctx();
        let sel = vec![Sel::Wall(5), Sel::Wall(50_000)];
        let mut times = vec![];
        for f in 0..90 {
            v.scroll_to = Some(f as f32 * 1111.0);
            let t = web_time::Instant::now();
            let out = ctx.run(input(f as f64 / 60.0), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    v.show(ui, &th, &sel, Units::Metric);
                });
            });
            let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
            // rows laid out per frame is O(visible) and independent of machine load
            assert!(v.visible.len() < 80, "frame {f}: laid out {:?}", v.visible);
            if f >= 10 {
                times.push(t.elapsed().as_secs_f64() * 1e3);
            }
        }
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let p95 = times[times.len() * 95 / 100];
        println!(
            "100k rows: build+order {build_ms:.1} ms · frame mean {mean:.2} ms · p95 {p95:.2} ms"
        );
        assert!(v.visible.len() < 80, "virtualized: {:?}", v.visible);
        assert!(v.visible.start > 0, "scrolled");
        // A debug build is ~3x slower; the median is robust to machine load.
        let budget = if cfg!(debug_assertions) {
            16.6 * 3.0
        } else {
            16.6
        };
        let med = times[times.len() / 2];
        if strict {
            assert!(p95 < 16.6, "p95 frame {p95:.2} ms");
        } else {
            assert!(med < budget, "median frame {med:.2} ms > {budget:.1}");
        }
        // sort 100k rows by text
        let t = web_time::Instant::now();
        v.tabs[0].sort = Some((1, true));
        v.dirty = true;
        v.reorder(Units::Metric);
        println!(
            "sort 100k by text: {:.1} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        assert_eq!(v.ord.len(), 100_000);
    }

    /// A pane too short for header, filters and a row lays out no more rows than a tall one.
    #[test]
    fn a_short_pane_keeps_100k_rows_virtual() {
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let mut v = View::default();
        v.set_table(synth(100_000), Units::Metric);
        v.show_filters = true;
        let ctx = ddc_ui::theme::headless_ctx();
        for f in 0..20 {
            v.scroll_to = Some(f as f32 * 5000.0);
            let _ = ctx.run(input(f as f64 / 60.0), |ctx| {
                egui::TopBottomPanel::bottom("t").exact_height(140.0).show(ctx, |ui| {
                    v.show(ui, &th, &[], Units::Metric);
                });
            });
            assert!(!v.visible.is_empty() && v.visible.len() < 12, "frame {f}: {:?}", v.visible);
        }
    }

    #[test]
    fn grouped_view_maps_lines_to_rows() {
        let mut v = View::default();
        v.tabs[0].group = vec!["type".into()];
        v.tabs[0].subtotals = true;
        v.tabs[0].calcs = vec![Calc {
            name: "Double".into(),
            expr: "len * 2".into(),
            kind: Kind::Len,
        }];
        v.set_table(synth(21), Units::Metric);
        let tb = v.table.as_ref().unwrap();
        assert_eq!(tb.cols.last().unwrap().title, "Double");
        let groups = v
            .lines
            .iter()
            .filter(|l| matches!(l, Line::Head { .. }))
            .count();
        assert_eq!(groups, 7, "seven types");
        assert_eq!(v.lines.len(), 21 + 2 * 7);
        assert!(matches!(v.lines[v.line_of(0)], Line::Row(0)));
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = ddc_ui::theme::headless_ctx();
        let _ = ctx.run(input(0.0), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                v.show(ui, &th, &[], Units::Metric);
            });
        });
        assert!(v.calc_errs.iter().all(Option::is_none));
    }

    #[test]
    fn click_ctrl_shift_selection() {
        let mut v = View::default();
        v.set_table(synth(10), Units::Metric);
        let none = egui::Modifiers::NONE;
        let s = v.click(2, none, &[]).unwrap();
        assert_eq!(s, vec![Sel::Wall(3)]);
        let s = v.click(5, egui::Modifiers::SHIFT, &s).unwrap();
        assert_eq!(s.len(), 4);
        let s = v.click(3, egui::Modifiers::COMMAND, &s).unwrap();
        assert_eq!(s.len(), 3);
        v.note_selection(&s, 20.0);
        let rows = v.copy_rows();
        assert_eq!(rows, vec![2, 4, 5]);
        assert!(v.tsv(Units::Metric).lines().count() == 4);
    }

    /// Walls with a numeric "Price" parameter; only it and the length column are shown.
    pub(super) fn sheet() -> (Editor, View, usize, usize) {
        let mut e = Editor::new_in_memory().unwrap();
        crate::schedule::test_room(&mut e);
        let pid = e
            .model
            .add_param(&ddc_model::ParamSpec {
                name: "Price".into(),
                ptype: ddc_model::ParamType::Number,
                per_type: false,
                unit: String::new(),
                group: String::new(),
                guid: None,
                categories: vec!["wall".into()],
            })
            .unwrap();
        e.reload().unwrap();
        let mut v = View::default();
        v.sync(&e);
        let tb = v.table.as_ref().unwrap();
        let jp = tb.cols.iter().position(|c| c.key == format!("p:{pid}")).unwrap();
        let jl = tb.cols.iter().position(|c| c.key == "th").unwrap();
        let n = tb.cols.len();
        v.tabs[v.cat.index()].hidden = (0..n).map(|j| j != jp && j != jl).collect();
        (e, v, jp, jl)
    }

    fn prices(e: &Editor, v: &View, jp: usize) -> Vec<Val> {
        let tb = crate::schedule::build(e, Cat::Walls);
        v.ord.iter().map(|&i| tb.rows[i as usize].vals[jp].clone()).collect()
    }

    /// Keep one column visible.
    fn only(v: &mut View, j: usize) {
        let n = v.table.as_ref().unwrap().cols.len();
        v.tabs[v.cat.index()].hidden = (0..n).map(|k| k != j).collect();
    }

    #[test]
    fn table_reads_anew_when_an_older_revision_is_put_back() {
        let (mut e, mut v, jp, _) = sheet();
        only(&mut v, jp);
        v.active = Some((v.ord[0] as usize, jp));
        let rev = e.revision;
        let (msg, warn) = v.paste(&mut e, "7\n");
        assert!(!warn && !msg.starts_with("sched_edit."), "{msg}");
        e.restore_revision(rev);
        v.sync(&e);
        let tb = v.table.as_ref().unwrap();
        assert!(tb.rows.iter().any(|r| r.vals[jp] == Val::N(7.0)), "keyed on cache_key");
    }

    #[test]
    fn table_cache_survives_an_unrelated_frame() {
        let (e, mut v, _, _) = sheet();
        v.sync(&e);
        v.table = None;
        v.sync(&e);
        assert!(v.table.is_none(), "no rebuild without a model change");
    }

    #[test]
    fn paste_block_one_undo() {
        let (mut e, mut v, jp, _) = sheet();
        only(&mut v, jp);
        v.active = Some((v.ord[0] as usize, jp));
        let u0 = e.undo_len();
        let (msg, warn) = v.paste(&mut e, "1\n2\n3\n4\n");
        assert!(!warn && !msg.starts_with("sched_edit."), "{msg}");
        v.sync(&e);
        let want: Vec<Val> = (1..=4).map(|n| Val::N(n as f64)).collect();
        assert_eq!(prices(&e, &v, jp), want);
        assert_eq!(e.undo_len(), u0 + 1, "four cells, one undo step");
        e.undo();
        v.sync(&e);
        assert!(prices(&e, &v, jp).iter().all(|x| *x == Val::T(String::new())));
        e.redo();
        v.sync(&e);
        assert_eq!(prices(&e, &v, jp), want, "redo repeats the whole block");
    }

    #[test]
    fn paste_skips_readonly_and_reports() {
        let (mut e, mut v, jp, jl) = sheet();
        let vis = v.visible_cols();
        v.active = Some((v.ord[0] as usize, vis[0]));
        let line: Vec<&str> = vis.iter().map(|&j| if j == jl { "5" } else { "9" }).collect();
        let text = format!("{0}\n{0}", line.join("\t"));
        let u0 = e.undo_len();
        let (msg, warn) = v.paste(&mut e, &text);
        assert!(warn && !msg.starts_with("sched_edit."), "{msg}");
        v.sync(&e);
        let got = prices(&e, &v, jp);
        assert_eq!(got[0], Val::N(9.0));
        assert_eq!(got[1], Val::N(9.0));
        assert_eq!(got[2], Val::T(String::new()));
        assert_eq!(e.undo_len(), u0 + 1);
        let tb = v.table.as_ref().unwrap();
        let cells: Vec<(usize, usize, String)> = vec![
            (0, jl, "5".into()),
            (1, jl, "5".into()),
            (2, jp, "3".into()),
        ];
        let o = super::super::extra::write_cells(&mut e, tb, &cells);
        assert_eq!((o.done, o.readonly, o.bad), (1, 2, 0));
    }

    #[test]
    fn paste_bad_number_skips_cell_not_block() {
        let (mut e, mut v, jp, _) = sheet();
        only(&mut v, jp);
        v.active = Some((v.ord[0] as usize, jp));
        let u0 = e.undo_len();
        let (_, warn) = v.paste(&mut e, "1\nabc\n3");
        assert!(warn);
        v.sync(&e);
        let got = prices(&e, &v, jp);
        assert_eq!(got[0], Val::N(1.0));
        assert_eq!(got[1], Val::T(String::new()), "bad cell left as it was");
        assert_eq!(got[2], Val::N(3.0));
        assert_eq!(e.undo_len(), u0 + 1);
        let tb = v.table.as_ref().unwrap();
        let o = super::super::extra::write_cells(&mut e, tb, &[(1, jp, "abc".into())]);
        assert_eq!((o.done, o.readonly, o.bad), (0, 0, 1));
    }

    /// Opening a cell and leaving it writes nothing, though the field's text is rounded.
    #[test]
    fn an_untouched_cell_field_writes_nothing() {
        crate::units::set_ui_decimal_mark(crate::units::DecimalMark::Point);
        let (mut e, mut v, jp, _) = sheet();
        let tb = v.table.take().unwrap();
        let r0 = v.ord[0] as usize;
        crate::schedule::apply_edit(&mut e, &tb, r0, jp, "0.3333333333");
        v.table = Some(tb);
        v.sync(&e);
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = ddc_ui::theme::headless_ctx();
        let tb = v.table.as_ref().unwrap();
        let text = edit_text(&tb.rows[r0].vals[jp], tb.cols[jp].kind, Units::Metric);
        v.active = Some((r0, jp));
        v.editing = Some(Editing::Text(r0, jp, text, true));
        let mut acts = vec![];
        for f in 0..4 {
            let mut raw = input(f as f64 / 60.0);
            if f == 2 {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| acts.extend(v.show(ui, &th, &[], Units::Metric)));
            });
        }
        assert!(v.editing.is_none(), "Enter ended the edit");
        assert!(!acts.iter().any(|a| matches!(a, Action::Edit(..))), "nothing was typed");
    }

    #[test]
    fn tab_in_an_open_cell_goes_to_the_next_one() {
        let (_e, mut v, jp, _) = sheet();
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = ddc_ui::theme::headless_ctx();
        let r0 = v.ord[0] as usize;
        v.active = Some((r0, jp));
        v.editing = Some(Editing::Text(r0, jp, "7".into(), true));
        let mut acts = vec![];
        for f in 0..5 {
            let mut raw = input(f as f64 / 60.0);
            if f == 2 {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| acts.extend(v.show(ui, &th, &[], Units::Metric)));
            });
        }
        assert!(v.editing.is_none(), "Tab ended the edit");
        assert!(acts.iter().any(|a| matches!(a, Action::Edit(r, c, t) if (*r, *c) == (r0, jp) && t == "7")));
        assert!(v.active.is_some_and(|a| a != (r0, jp)), "{:?}", v.active);
        assert!(cursor::grid_focused(&ctx), "the keyboard stays with the table");
    }

    /// Tab, then the table is renewed for a while, then typing: the keys stay with the table.
    #[test]
    fn the_keyboard_stays_while_there_is_no_table_to_draw() {
        let (_e, mut v, jp, _) = sheet();
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = ddc_ui::theme::headless_ctx();
        v.active = Some((v.ord[0] as usize, jp));
        let mut kept = None;
        for f in 0..8 {
            if f == 4 {
                kept = v.table.take();
            }
            if f == 6 {
                v.table = kept.take();
            }
            let _ = ctx.run(input(f as f64 / 60.0), |ctx| {
                if f == 1 {
                    ctx.memory_mut(|m| m.request_focus(cursor::focus_id()));
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    v.show(ui, &th, &[], Units::Metric);
                });
            });
        }
        assert!(cursor::grid_focused(&ctx));
    }

    #[test]
    fn an_open_cell_moves_with_its_row() {
        let (_e, mut v, jp, _) = sheet();
        let tb = v.table.clone().unwrap();
        let (r0, id) = (v.ord[0] as usize, tb.rows[v.ord[0] as usize].id);
        v.editing = Some(Editing::Text(r0, jp, "5".into(), false));
        let mut fewer = tb.clone();
        fewer.rows.reverse();
        v.set_table(fewer, Units::Metric);
        let Some(Editing::Text(ri, ..)) = v.editing else { panic!("closed") };
        assert_eq!(v.table.as_ref().unwrap().rows[ri].id, id);
        let mut gone = tb;
        gone.rows.retain(|r| r.id != id);
        v.set_table(gone, Units::Metric);
        assert!(v.editing.is_none());
    }

    #[test]
    fn esc_on_an_open_choice_list_is_not_for_the_canvas() {
        let (_e, mut v, jp, _) = sheet();
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = ddc_ui::theme::headless_ctx();
        let r0 = v.ord[0] as usize;
        v.active = Some((r0, jp));
        v.editing = Some(Editing::Choice(r0, jp));
        let mut canvas = vec![];
        for f in 0..4 {
            let mut raw = input(f as f64 / 60.0);
            if f == 3 {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run(raw, |ctx| {
                crate::ui_kit::keys_frame_begin(ctx, false);
                canvas.push(crate::ui_kit::canvas_owns_keys(ctx));
                egui::CentralPanel::default().show(ctx, |ui| {
                    v.show(ui, &th, &[], Units::Metric);
                });
            });
        }
        assert!(canvas[2] && !canvas[3], "{canvas:?}");
        assert!(v.editing.is_none(), "the list is closed");
    }

    /// Enter answers the question lying over the table, not the cell under it.
    #[test]
    fn a_question_over_an_open_cell_keeps_what_was_typed() {
        let (_e, mut v, jp, _) = sheet();
        let th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let ctx = ddc_ui::theme::headless_ctx();
        let r0 = v.ord[0] as usize;
        v.active = Some((r0, jp));
        v.editing = Some(Editing::Text(r0, jp, "12".into(), true));
        let mut acts = vec![];
        for f in 0..9 {
            let mut raw = input(f as f64 / 60.0);
            if f == 4 {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| acts.extend(v.show(ui, &th, &[], Units::Metric)));
                if (2..6).contains(&f) {
                    crate::ui_kit::modal_dialog("t.ask", ctx, |ui| {
                        ui.label("?");
                    });
                }
            });
        }
        assert!(matches!(&v.editing, Some(Editing::Text(_, _, t, _)) if t == "12"), "the cell is still open");
        assert!(!acts.iter().any(|a| matches!(a, Action::Edit(..))), "nothing was written");
    }

    #[test]
    fn the_cell_field_keeps_the_decimals_of_a_number() {
        crate::units::set_ui_decimal_mark(crate::units::DecimalMark::Point);
        let text = |x, k| edit_text(&Val::N(x), k, Units::Metric);
        assert_eq!(text(0.125, Kind::Num), "0.125");
        assert_eq!(text(8.75, Kind::Pct), "8.75");
        assert_eq!(text(2.0, Kind::Num), "2.00");
        assert_eq!(text(1.0 / 3.0, Kind::Num), "0.333333");
    }

    #[test]
    fn fill_down_selected_rows() {
        let (mut e, mut v, jp, _) = sheet();
        let tb = v.table.take().unwrap();
        let (r0, r1, r2) = (v.ord[0] as usize, v.ord[1] as usize, v.ord[2] as usize);
        crate::schedule::apply_edit(&mut e, &tb, r0, jp, "7");
        v.table = Some(tb);
        v.sync(&e);
        v.active = Some((r0, jp));
        let tb = v.table.as_ref().unwrap();
        v.sel_set = [r0, r1, r2].iter().map(|&i| tb.rows[i].sel.unwrap()).collect();
        let u0 = e.undo_len();
        let (msg, warn) = v.fill_down(&mut e, Units::Metric);
        assert!(!warn && !msg.starts_with("sched_edit."), "{msg}");
        assert_eq!(e.undo_len(), u0 + 1);
        v.sync(&e);
        let got = prices(&e, &v, jp);
        assert_eq!(got[..3], [Val::N(7.0), Val::N(7.0), Val::N(7.0)]);
        assert_eq!(got[3], Val::T(String::new()), "unselected row untouched");
        e.undo();
        v.sync(&e);
        let got = prices(&e, &v, jp);
        assert_eq!(got[0], Val::N(7.0));
        assert_eq!(got[1], Val::T(String::new()));
    }

    fn wall_len(e: &Editor, id: i64) -> f64 {
        let w = e.walls.iter().find(|w| w.id == id).unwrap();
        (w.b - w.a).len()
    }

    /// Show only the named columns of the walls sheet.
    fn show(v: &mut View, keys: &[&str]) {
        let tb = v.table.as_ref().unwrap();
        let hidden: Vec<bool> = tb.cols.iter().map(|c| !keys.contains(&c.key.as_str())).collect();
        v.tabs[v.cat.index()].hidden = hidden;
    }

    #[test]
    fn paste_category_columns_written_one_undo() {
        let (mut e, mut v, jp, _) = sheet();
        let tb = v.table.as_ref().unwrap();
        let key_p = tb.cols[jp].key.clone();
        show(&mut v, &["len", "h", key_p.as_str()]);
        let vis = v.visible_cols();
        let col = |k: &str| v.table.as_ref().unwrap().cols.iter().position(|c| c.key == k).unwrap();
        let (jlen, jh) = (col("len"), col("h"));
        v.active = Some((v.ord[0] as usize, vis[0]));
        let line = |len: &str, h: &str, p: &str| -> String {
            let f: Vec<&str> = vis
                .iter()
                .map(|&j| if j == jlen { len } else if j == jh { h } else { p })
                .collect();
            f.join("\t")
        };
        let text = format!("{}\n{}", line("5000", "2500", "11"), line("4000", "2500", "12"));
        let units = e.tool.units;
        let (l5, l4, h25) = (
            crate::units::parse_edit_length("5000", units).unwrap(),
            crate::units::parse_edit_length("4000", units).unwrap(),
            crate::units::parse_edit_length("2500", units).unwrap(),
        );
        let ids: Vec<i64> = {
            let tb = v.table.as_ref().unwrap();
            v.ord.iter().take(2).map(|&i| tb.rows[i as usize].id).collect()
        };
        let before: Vec<(f64, f64)> = ids
            .iter()
            .map(|&id| (wall_len(&e, id), e.walls.iter().find(|w| w.id == id).unwrap().height))
            .collect();
        let u0 = e.undo_len();
        let (msg, warn) = v.paste(&mut e, &text);
        assert!(!warn && !msg.starts_with("sched_edit."), "{msg}");
        assert_eq!(e.undo_len(), u0 + 1, "len, height and price cells: one undo step");
        for (id, (len, p)) in ids.iter().zip([(l5, 11.0), (l4, 12.0)]) {
            assert!((wall_len(&e, *id) - len).abs() < 1e-6);
            assert!((e.walls.iter().find(|w| w.id == *id).unwrap().height - h25).abs() < 1e-9);
            v.sync(&e);
            let tb = v.table.as_ref().unwrap();
            let r = tb.rows.iter().find(|r| r.id == *id).unwrap();
            assert_eq!(r.vals[jp], Val::N(p));
        }
        e.undo();
        for (id, (len, h)) in ids.iter().zip(before.iter()) {
            assert!((wall_len(&e, *id) - len).abs() < 1e-9, "undo restores the length");
            assert!((e.walls.iter().find(|w| w.id == *id).unwrap().height - h).abs() < 1e-9);
        }
        v.sync(&e);
        assert!(prices(&e, &v, jp).iter().all(|x| *x == Val::T(String::new())));
        e.redo();
        assert!((wall_len(&e, ids[0]) - l5).abs() < 1e-6, "redo repeats the whole block");
    }

    #[test]
    fn paste_equal_values_reports_no_changes() {
        let (mut e, mut v, jp, _) = sheet();
        let jlen = v.table.as_ref().unwrap().cols.iter().position(|c| c.key == "len").unwrap();
        let cells = vec![(0, jp, "7".to_string()), (1, jp, "7".to_string()), (0, jlen, "5000".to_string())];
        let o = super::super::extra::write_cells(&mut e, v.table.as_ref().unwrap(), &cells);
        assert_eq!((o.done, o.readonly, o.bad, o.unchanged), (3, 0, 0, 0));
        v.sync(&e);
        let u0 = e.undo_len();
        let o = super::super::extra::write_cells(&mut e, v.table.as_ref().unwrap(), &cells);
        assert_eq!((o.done, o.readonly, o.bad, o.unchanged), (0, 0, 0, 3), "{:?}", e.status);
        assert_eq!(e.undo_len(), u0, "nothing written, no undo step");
        assert!(!o.say(false).starts_with("sched_edit."));
        assert_eq!(o.skipped(), 0, "equal values are not skipped cells");
        // through the view: no warning flag
        only(&mut v, jp);
        v.active = Some((v.ord[0] as usize, jp));
        let (msg, warn) = v.paste(&mut e, "7\n7");
        assert!(!warn && !msg.starts_with("sched_edit."), "{msg}");
        assert_eq!(e.undo_len(), u0);
        // a mixed block writes the new cell and reports the equal one
        let cells = vec![(0, jp, "7".to_string()), (2, jp, "8".to_string())];
        let o = super::super::extra::write_cells(&mut e, v.table.as_ref().unwrap(), &cells);
        assert_eq!((o.done, o.bad, o.unchanged), (1, 0, 1));
        assert_eq!(e.undo_len(), u0 + 1);
    }

    fn head(depth: u8, text: &str) -> Line {
        Line::Head { depth, text: text.into(), n: 1 }
    }

    fn sub(depth: u8) -> Line {
        Line::Sub { depth, tot: vec![], n: 1, common: vec![], agg: vec![], part: vec![] }
    }

    #[test]
    fn a_folded_group_keeps_its_header_and_subtotal_and_hides_the_rest() {
        let lines = vec![
            head(0, "L1"), head(1, "A"), Line::Row(0), sub(1), head(1, "B"), Line::Row(1), sub(1), sub(0),
            head(0, "L2"), Line::Row(2), sub(0),
        ];
        let at = |f: &[&str]| -> Vec<usize> {
            let set = f.iter().map(|s| s.to_string()).collect();
            display_lines(&lines, &set).iter().map(|s| s.0).collect()
        };
        assert_eq!(at(&[]), (0..11).collect::<Vec<_>>());
        assert_eq!(at(&["L1"]), vec![0, 7, 8, 9, 10], "the group's own header and subtotal stay");
        assert_eq!(at(&["L1\u{1f}A"]), vec![0, 1, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(at(&["L2"]), vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 10]);
        let keys: Vec<Option<String>> = display_lines(&lines, &Default::default()).into_iter().map(|s| s.1).collect();
        assert_eq!(keys[1].as_deref(), Some("L1\u{1f}A"));
        assert_eq!(keys[2], None);
    }
}
