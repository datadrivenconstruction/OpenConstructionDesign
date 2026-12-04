// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The tabs under an applied result: Changed, Parameters, Checks, Totals. They stand under the
//! newest receipt whose undo step is still in the model, closed until the person opens one. A tab
//! belongs to its result: it stays open under an older receipt while that one is in the talk. What
//! a tab shows is recomputed whenever the model is another one, so it never outlives an undo.

use super::kit;
use super::receipt::Receipt;
use super::{result_changed, result_checks, result_params, result_totals, Action, Cx, Entry};
use crate::editor::Editor;
use crate::shell::EditorApp;
use ddc_model::{ElKey, OpMark, RowKind};
use ddc_render::Aabb;
use ddc_ui::theme::{control, space, Role};
use ddc_ui::widgets::{text, Tone};
use egui::{self, Align, CornerRadius, EventFilter, Key as K, Rect, Sense, Stroke, Ui, Vec2};
use std::collections::{HashMap, HashSet};

/// Height an open tab takes at most; its list scrolls inside.
pub const BODY_MAX: f32 = 330.0;
/// Results and models up to this many elements are counted and checked without being asked.
pub const AUTO_MAX: usize = 1500;
/// A result with more undo steps on top of it is history, not the current result.
const MAX_NEWER: usize = 100;
/// Frames a jump waits for the 3D scene to catch up with the level or the model.
const GOTO_FRAMES: u8 = 30;
const STRIP: &str = "ddc.ai.result.tabs";
/// Frames a freshly opened tab is scrolled to; one is used up before the first draw.
const SHOW_TOP_FRAMES: u8 = 4;
/// Frames the strip is held in sight after the room of the talk changed.
const HOLD_FRAMES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabId {
    Changed,
    Params,
    Checks,
    Totals,
}

pub const ORDER: [TabId; 4] = [TabId::Changed, TabId::Params, TabId::Checks, TabId::Totals];

impl TabId {
    /// Name on the tab.
    pub const fn name(self) -> &'static str {
        match self {
            TabId::Changed => "ai_result.tab.changed",
            TabId::Params => "ai_result.tab.params",
            TabId::Checks => "ai_result.tab.checks",
            TabId::Totals => "ai_result.tab.totals",
        }
    }

    /// What the tab holds, said on hover.
    pub const fn tip(self) -> &'static str {
        match self {
            TabId::Changed => "ai_result.tip.changed",
            TabId::Params => "ai_result.tip.params",
            TabId::Checks => "ai_result.tip.checks",
            TabId::Totals => "ai_result.tip.totals",
        }
    }

    const fn ready(self) -> bool {
        match self {
            TabId::Changed => result_changed::READY,
            TabId::Params => result_params::READY,
            TabId::Checks => result_checks::READY,
            TabId::Totals => result_totals::READY,
        }
    }
}

/// The number on a tab. `alert` with `n > 0` is drawn as a warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub n: usize,
    pub alert: bool,
}

/// The state of the open document; anything written, undone or reloaded changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelKey {
    pub serial: u64,
    pub head: u64,
    pub rev: u64,
}

impl ModelKey {
    pub fn of(ed: &Editor) -> ModelKey {
        ModelKey { serial: ed.model.serial(), head: ed.model.change_head(), rev: ed.revision }
    }
}

/// The result as it stands in the model now: rows removed since are not in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultInfo {
    /// Undo-log row number the receipt carries; names the receipt in `Action`s.
    pub receipt: i64,
    /// The undo-log row itself; a redo writes a new one.
    pub mark: OpMark,
    pub key: ModelKey,
    /// The step is on the undo stack: the model can go back to before it.
    pub on_stack: bool,
    pub created: Vec<ElKey>,
    pub changed: Vec<ElKey>,
    /// Removed by the result; these rows do not exist any more.
    pub deleted: Vec<ElKey>,
}

impl ResultInfo {
    /// Elements of the result that are in the model: created, then changed.
    pub fn live(&self) -> Vec<ElKey> {
        self.created.iter().chain(&self.changed).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.created.len() + self.changed.len() + self.deleted.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub enum Do {
    /// Opens the tab, or closes it when it is the open one.
    Toggle(TabId),
    /// Selects the elements and brings them into the part of the view the card leaves free.
    Goto(Vec<ElKey>),
    Changed(result_changed::Do),
    Params(result_params::Do),
    Checks(result_checks::Do),
    Totals(result_totals::Do),
    /// The same under the older receipt (`op_seq`, `stamp`).
    At((i64, i64), Box<Do>),
}

/// The rows of one undo step and what became of them.
struct Loaded {
    mark: OpMark,
    rows: Vec<(ElKey, RowKind)>,
    gone: HashMap<ElKey, OpMark>,
}

struct Jump {
    keys: Vec<ElKey>,
    frames: u8,
}

type Sig = (ModelKey, usize, Option<i64>, usize);

#[derive(Default)]
pub struct State {
    sig: Option<Sig>,
    /// Undo-stack entry of each receipt seen on top: finds its step again after undo and redo.
    entries: HashMap<(i64, i64), u64>,
    loaded: Option<Loaded>,
    /// The receipt (`op_seq`, `stamp`) the strip stands under.
    at: Option<(i64, i64)>,
    /// The receipt the open tab belongs to; kept while its step is undone.
    owner: Option<(i64, i64)>,
    /// Earlier results with a tab of their own opened.
    older: Vec<State>,
    info: Option<ResultInfo>,
    open: Option<TabId>,
    jump: Option<Jump>,
    /// Frames the strip is still brought to the top after a tab was opened.
    show_top: u8,
    /// A tab was opened and nothing was said since: the strip stays whole when the room changes.
    hold: bool,
    /// Length of the talk at the last look.
    said: usize,
    pub changed: result_changed::State,
    pub params: result_params::State,
    pub checks: result_checks::State,
    pub totals: result_totals::State,
}

impl State {
    pub fn info(&self) -> Option<&ResultInfo> {
        self.info.as_ref()
    }

    pub fn open(&self) -> Option<TabId> {
        self.open
    }

    /// What a tab previews in the views while nothing else does.
    pub fn preview(&self) -> Option<std::sync::Arc<crate::ai::PreviewSet>> {
        let own = self.info.as_ref().filter(|_| self.open == Some(TabId::Params));
        own.and_then(|_| result_params::preview(&self.params))
            .or_else(|| self.older.iter().rev().find_map(State::preview))
    }

    /// Tabs open under all the receipts.
    fn opened(&self) -> usize {
        usize::from(self.open.is_some()) + self.older.iter().map(State::opened).sum::<usize>()
    }

    fn count(&self, id: TabId) -> Option<Count> {
        let r = self.info.as_ref()?;
        match id {
            TabId::Changed => result_changed::count(&self.changed, r),
            TabId::Params => result_params::count(&self.params, r),
            TabId::Checks => result_checks::count(&self.checks, r),
            TabId::Totals => result_totals::count(&self.totals, r),
        }
    }
}

/// Before the draw: finds the current result and lets each tab follow the model.
pub fn sync(st: &mut State, log: &[Entry], app: &mut EditorApp, ctx: &egui::Context) {
    if crate::ai::apply_job::away() {
        return;
    }
    let key = ModelKey::of(&app.ed);
    if st.sig.is_some_and(|s| s.0.serial != key.serial) {
        *st = State::default();
    }
    if st.said != log.len() {
        st.said = log.len();
        st.hold = false;
        st.older.iter_mut().for_each(|o| o.hold = false);
    }
    let sig = (key, log.len(), super::receipt::latest(log), st.opened());
    if st.sig != Some(sig) {
        st.sig = Some(sig);
        refresh(st, log, app, key);
    }
    jump(st, app, ctx);
    follow(st, app);
    st.older.iter_mut().for_each(|o| follow(o, app));
}

fn follow(st: &mut State, app: &mut EditorApp) {
    st.show_top = st.show_top.saturating_sub(1);
    // throw-away for the site pictures: open the tab named by the environment
    if st.info.is_some() && st.open.is_none() {
        let tab = match std::env::var("DDC_SHOT_TAB").as_deref() {
            Ok("changed") => Some(TabId::Changed),
            Ok("params") => Some(TabId::Params),
            Ok("checks") => Some(TabId::Checks),
            Ok("totals") => Some(TabId::Totals),
            _ => None,
        };
        if tab.is_some() {
            st.open = tab;
            st.show_top = SHOW_TOP_FRAMES;
        }
    }
    let Some(r) = &st.info else { return };
    let open = st.open;
    result_changed::sync(&mut st.changed, app, r, open == Some(TabId::Changed));
    result_params::sync(&mut st.params, app, r, open == Some(TabId::Params));
    result_checks::sync(&mut st.checks, app, r, open == Some(TabId::Checks));
    result_totals::sync(&mut st.totals, app, r, open == Some(TabId::Totals));
}

fn refresh(st: &mut State, log: &[Entry], app: &mut EditorApp, key: ModelKey) {
    let receipts = || {
        log.iter().rev().filter_map(|e| match e {
            Entry::Applied(r) if !r.undone && r.stamp != 0 && !r.cats.is_empty() => Some(r),
            _ => None,
        })
    };
    if let (Some(top), Some(entry)) = (super::receipt::undo_head(&app.ed), app.ed.top_entry()) {
        if receipts().any(|r| (r.op_seq, r.stamp) == top) {
            st.entries.insert(top, entry);
        }
    }
    let found = receipts().find_map(|r| {
        let entry = st.entries.get(&(r.op_seq, r.stamp)).copied();
        live_mark(&app.ed, r, entry).map(|m| (r, m))
    });
    match found {
        Some((r, mark)) => {
            let id = (r.op_seq, r.stamp);
            if st.owner != Some(id) {
                switch(st, id);
            }
            let entry = st.entries.get(&id).copied();
            load(st, r, mark, entry, app, key);
        }
        None => (st.at, st.info, st.loaded) = (None, None, None),
    }
    let mut older = std::mem::take(&mut st.older);
    older.retain_mut(|o| {
        let Some(r) = receipts().find(|r| o.owner == Some((r.op_seq, r.stamp))) else { return false };
        let entry = st.entries.get(&(r.op_seq, r.stamp)).copied();
        match live_mark(&app.ed, r, entry) {
            Some(mark) => load(o, r, mark, entry, app, key),
            None => (o.at, o.info, o.loaded) = (None, None, None),
        }
        true
    });
    st.older = older;
}

/// Another receipt is the newest: it starts closed or as it was left, and the one before it keeps
/// its open tab.
fn switch(st: &mut State, id: (i64, i64)) {
    let left = st.older.iter().position(|o| o.owner == Some(id));
    let next = left.map(|i| st.older.remove(i)).unwrap_or_default();
    let mut was = std::mem::replace(st, next);
    st.owner = Some(id);
    st.older = std::mem::take(&mut was.older);
    st.entries = std::mem::take(&mut was.entries);
    st.sig = was.sig;
    st.jump = was.jump.take();
    st.said = was.said;
    was.show_top = 0;
    was.hold = false;
    if was.open.is_some() {
        st.older.push(was);
    }
}

fn load(st: &mut State, r: &Receipt, mark: OpMark, entry: Option<u64>, app: &mut EditorApp, key: ModelKey) {
    st.at = Some((r.op_seq, r.stamp));
    let known = st.loaded.as_ref().is_some_and(|l| l.mark == mark);
    if !known {
        (st.info, st.loaded) = (None, None);
        if r.n > AUTO_MAX && st.open.is_none() {
            // the strip stands without numbers until a tab is opened
            return;
        }
        let fate = app.ed.model.op_fate(mark.seq, &crate::ai::rows::ELEMENT_TABLES, MAX_NEWER);
        let Ok(Some(fate)) = fate else {
            st.at = None;
            return;
        };
        st.loaded = Some(Loaded { mark, rows: rows_of(r, fate.rows), gone: fate.gone.into_iter().collect() });
    }
    let Some(l) = st.loaded.as_mut() else { return };
    let Ok(mut info) = standing(l, &app.ed, r.op_seq, key) else {
        (st.at, st.info) = (None, None);
        return;
    };
    // the way back walks to the receipt's own row: a redone step has another one
    info.on_stack = (mark.seq, mark.stamp) == (r.op_seq, r.stamp)
        && entry.is_some_and(|e| app.ed.undo_entries().1.contains(&e));
    st.at = st.at.filter(|_| !info.is_empty());
    st.info = Some(info).filter(|i| !i.is_empty());
}

/// Rows of the step that the receipt stands for: a neighbour the model only trimmed is a changed
/// row too, but nothing the person asked for. A receipt that kept all its ids tells them apart.
fn rows_of(r: &Receipt, rows: Vec<(ElKey, RowKind)>) -> Vec<(ElKey, RowKind)> {
    if r.ids.len() >= super::receipt::IDS_CAP {
        return rows;
    }
    let named: HashSet<&ElKey> = r.ids.iter().collect();
    rows.into_iter().filter(|(k, kind)| *kind != RowKind::Changed || named.contains(k)).collect()
}

/// The undo-log row of a receipt's step while the step is in the model.
fn live_mark(ed: &Editor, r: &Receipt, entry: Option<u64>) -> Option<OpMark> {
    let Some(entry) = entry else {
        // not seen on top in this session: the row itself must still be there
        return ed.model.op_mark(r.op_seq).ok().flatten().filter(|m| m.stamp == r.stamp);
    };
    let at = ed.undo_entries().1.iter().position(|e| *e == entry)?;
    let ops = ed.step_ops();
    if ops.get(at).copied()? == 0 {
        return None;
    }
    let above: usize = ops[at + 1..].iter().sum();
    ed.model.op_mark_at(above).ok().flatten()
}

/// The rows as they stand now. A row that is missing is remembered with the step that was on top
/// when it went: while that step stands, whatever has its number is another element.
fn standing(l: &mut Loaded, ed: &Editor, receipt: i64, key: ModelKey) -> Result<ResultInfo, ddc_model::Error> {
    let mut out = ResultInfo {
        receipt,
        mark: l.mark,
        key,
        on_stack: false,
        created: vec![],
        changed: vec![],
        deleted: vec![],
    };
    let keys: Vec<ElKey> =
        l.rows.iter().filter(|r| r.1 != RowKind::Deleted).map(|r| r.0.clone()).collect();
    let there: HashMap<ElKey, bool> =
        keys.iter().cloned().zip(ed.model.rows_exist(&keys)?).collect();
    let top = ed.model.op_mark_at(0)?;
    let mut stands: HashMap<i64, Option<OpMark>> = HashMap::new();
    for (k, kind) in &l.rows {
        if *kind == RowKind::Deleted {
            out.deleted.push(k.clone());
            continue;
        }
        if let Some(by) = l.gone.get(k).copied() {
            let now = match stands.get(&by.seq) {
                Some(m) => *m,
                None => {
                    let m = ed.model.op_mark(by.seq)?;
                    stands.insert(by.seq, m);
                    m
                }
            };
            if now == Some(by) {
                continue;
            }
            l.gone.remove(k);
        }
        if there.get(k) != Some(&true) {
            if let Some(top) = top {
                l.gone.insert(k.clone(), top);
            }
            continue;
        }
        if *kind == RowKind::Created {
            out.created.push(k.clone());
        } else {
            out.changed.push(k.clone());
        }
    }
    Ok(out)
}

/// Runs what a tab asked for.
pub fn act(st: &mut State, app: &mut EditorApp, d: Do) {
    if crate::ai::apply_job::away() {
        // the model is not here: nothing to look at, nothing to write to
        return;
    }
    match d {
        Do::Toggle(id) => {
            st.open = if st.open == Some(id) { None } else { Some(id) };
            // the first frame does not know the height of the tab yet
            st.show_top = if st.open.is_some() { SHOW_TOP_FRAMES } else { 0 };
            st.hold = st.open.is_some();
            return;
        }
        Do::Goto(keys) => {
            goto(st, app, keys);
            return;
        }
        Do::At(id, d) => {
            if st.at == Some(id) || matches!(*d, Do::Goto(_)) {
                act(st, app, *d);
            } else if let Some(o) = st.older.iter_mut().find(|o| o.at == Some(id)) {
                act(o, app, *d);
            }
            return;
        }
        _ => {}
    }
    // written since the frame was drawn: what it shows is no longer the model
    let Some(r) = st.info.as_ref().filter(|r| r.key == ModelKey::of(&app.ed)) else { return };
    match d {
        Do::Changed(d) => result_changed::act(&mut st.changed, app, r, d),
        Do::Params(d) => result_params::act(&mut st.params, app, r, d),
        Do::Checks(d) => result_checks::act(&mut st.checks, app, r, d),
        Do::Totals(d) => result_totals::act(&mut st.totals, app, r, d),
        Do::Toggle(_) | Do::Goto(_) | Do::At(..) => {}
    }
}

// ---- going to an element -------------------------------------------------------------------

fn goto(st: &mut State, app: &mut EditorApp, keys: Vec<ElKey>) {
    let sel: Vec<_> =
        keys.iter().filter_map(|k| crate::clip_tools::sel_of(&k.0, k.1)).collect();
    if sel.is_empty() {
        return;
    }
    if let Some(l) = keys.iter().find_map(|k| app.ed.model.row_level(k)) {
        if l != app.ed.level {
            app.ed.set_level(l);
        }
    }
    app.ed.selection = sel;
    st.jump = Some(Jump { keys, frames: 0 });
}

fn jump(st: &mut State, app: &mut EditorApp, ctx: &egui::Context) {
    let Some(j) = st.jump.as_mut() else { return };
    let b = if app.view3d { box_3d(app, &j.keys) } else { box_plan(&app.ed, &j.keys) };
    if let Some(b) = b {
        super::zoom(app, &b, None);
        st.jump = None;
        return;
    }
    j.frames += 1;
    // the plan has no more to say next frame, the 3D scene may
    if !app.view3d || j.frames >= GOTO_FRAMES {
        st.jump = None;
        crate::open::summary::frame_selection(app);
    } else {
        ctx.request_repaint();
    }
}

fn box_3d(app: &EditorApp, keys: &[ElKey]) -> Option<Aabb> {
    let mut all = Aabb::EMPTY;
    keys.iter()
        .filter_map(|k| crate::clip_tools::sel_of(&k.0, k.1))
        .filter_map(|s| app.ed.element_range(s))
        .filter_map(|r| app.scene.bounds_of(r))
        .for_each(|b| all.union(&b));
    (!all.is_empty()).then_some(all)
}

fn box_plan(ed: &Editor, keys: &[ElKey]) -> Option<Aabb> {
    let mut all = Aabb::EMPTY;
    let z = ed.elevation as f32;
    let mut grow = |x: f64, y: f64| {
        all.grow(ddc_render::glam::Vec3::new(x as f32, y as f32, z));
        all.grow(ddc_render::glam::Vec3::new(x as f32, y as f32, z + 3.0));
    };
    for k in keys {
        for (x, y) in crate::ai::preview::own_outline(ed, k) {
            grow(x, y);
        }
        let body = match crate::clip_tools::sel_of(&k.0, k.1) {
            Some(crate::editor::Sel::Body(kind, id)) => {
                ed.bodies.iter().find(|b| b.kind == kind && b.id == id)
            }
            _ => None,
        };
        for p in body.iter().flat_map(|b| &b.hull) {
            grow(p.x, p.y);
        }
    }
    (!all.is_empty()).then_some(all)
}

// ---- drawing -------------------------------------------------------------------------------

/// Under the receipt `r`: the tabs and the open one's content. Nothing unless it is the result or
/// an earlier one with a tab opened.
pub fn strip(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    r: &Receipt,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    if r.undone {
        return;
    }
    let id = (r.op_seq, r.stamp);
    if st.at == Some(id) {
        one(ui, cx, st, egui::Id::new(STRIP), acts, hot);
    } else if let Some(o) = st.older.iter().find(|o| o.at == Some(id)) {
        let from = acts.len();
        ui.push_id(id, |ui| one(ui, cx, o, egui::Id::new(STRIP).with(id), acts, hot));
        for a in &mut acts[from..] {
            if let Action::Result(d) = a {
                let was = std::mem::replace(d, Do::Goto(vec![]));
                *d = Do::At(id, Box::new(was));
            }
        }
    }
}

fn one(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    base: egui::Id,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let tabs: Vec<(TabId, Option<Count>)> =
        ORDER.iter().filter(|t| t.ready()).map(|t| (*t, st.count(*t))).collect();
    if tabs.is_empty() {
        return;
    }
    ui.add_space(space::XS);
    let top = Rect::from_min_size(ui.cursor().min, Vec2::splat(1.0));
    if let Some(id) = bar(ui, cx, &tabs, st.open, base) {
        acts.push(Action::Result(Do::Toggle(id)));
    }
    let Some(id) = st.open.filter(|id| tabs.iter().any(|t| t.0 == *id)) else { return };
    let Some(info) = &st.info else { return };
    ui.add_space(space::XS);
    kit::card(ui, cx.th, |ui| {
        ui.set_width(ui.available_width());
        ui.set_max_height(BODY_MAX);
        match id {
            TabId::Changed => result_changed::show(ui, cx, &st.changed, info, acts, hot),
            TabId::Params => result_params::show(ui, cx, &st.params, info, acts, hot),
            TabId::Checks => result_checks::show(ui, cx, &st.checks, info, acts, hot),
            TabId::Totals => result_totals::show(ui, cx, &st.totals, info, acts, hot),
        }
    });
    // asked after the tab's own list, which would take the request for itself
    if st.show_top > 0 || (st.hold && cut_by_room(ui, base, top.top())) {
        ui.scroll_to_rect_animation(top, Some(Align::TOP), egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

/// The room of the talk changed (the card grows, the Undo row comes) and its end, which the talk
/// keeps to, pushed the strip out at the top. What the person scrolls away stays away.
fn cut_by_room(ui: &Ui, base: egui::Id, top: f32) -> bool {
    let clip = ui.clip_rect();
    let id = base.with("room");
    let whole = top >= clip.top() - 0.5;
    let (room, was_whole, left) =
        ui.data(|d| d.get_temp::<(f32, bool, u8)>(id)).unwrap_or((clip.height(), whole, 0));
    let moved = ui.input(|i| i.smooth_scroll_delta != Vec2::ZERO || i.pointer.any_down());
    let left = if moved {
        0
    } else if (clip.height() - room).abs() > 0.5 && (was_whole || left > 0) {
        HOLD_FRAMES
    } else {
        left.saturating_sub(1)
    };
    ui.data_mut(|d| d.insert_temp(id, (clip.height(), whole, left)));
    if left > 0 {
        ui.ctx().request_repaint();
    }
    left > 0 && !whole
}

/// Tabs in one row, or in two when the names would be cut.
pub fn per_row(natural: &[f32], avail: f32) -> usize {
    let n = natural.len();
    if n < 3 || natural.iter().sum::<f32>() <= avail {
        n
    } else {
        n.div_ceil(2)
    }
}

/// Cell widths of each row of `cols` tabs: even ones, or uneven ones that still show every name.
pub fn cell_widths(natural: &[f32], cols: usize, avail: f32) -> Vec<f32> {
    let even = avail / cols as f32;
    let mut out = Vec::with_capacity(natural.len());
    for row in natural.chunks(cols) {
        let sum: f32 = row.iter().sum();
        if row.len() < cols || row.iter().all(|n| *n <= even) {
            out.extend(row.iter().map(|_| even));
        } else if sum <= avail {
            let more = (avail - sum) / row.len() as f32;
            out.extend(row.iter().map(|n| n + more));
        } else {
            out.extend(row.iter().map(|n| n * avail / sum));
        }
    }
    out
}

fn badge_w(tw: f32) -> f32 {
    (tw + 2.0 * space::XS).max(control::BADGE_H)
}

/// Draws the tabs; the one clicked. The open tab is not a choice to switch between only: a click
/// on it closes it. Left and Right follow the reading direction, Enter and Space press.
fn bar(
    ui: &mut Ui,
    cx: &Cx<'_>,
    tabs: &[(TabId, Option<Count>)],
    open: Option<TabId>,
    base: egui::Id,
) -> Option<TabId> {
    let (th, cat) = (cx.th, cx.cat);
    let s = th.sem();
    let (font, small) = (th.font(Role::Label), th.font(Role::Caption));
    let width = |ui: &Ui, t: &str, f: &egui::FontId| {
        ui.painter()
            .layout_no_wrap(ddc_ui::rtl::display(t).into_owned(), f.clone(), s.text_primary)
            .size()
            .x
    };
    let names: Vec<String> = tabs.iter().map(|t| cat.t(t.0.name())).collect();
    let counts: Vec<Option<String>> = tabs.iter().map(|t| t.1.map(|c| c.n.to_string())).collect();
    let name_w: Vec<f32> = names.iter().map(|n| width(ui, n, &font)).collect();
    let count_w: Vec<f32> =
        counts.iter().map(|c| c.as_ref().map_or(0.0, |c| space::XS + badge_w(width(ui, c, &small)))).collect();
    let natural: Vec<f32> =
        name_w.iter().zip(&count_w).map(|(n, c)| n + c + 2.0 * space::SM).collect();
    let avail = ui.available_width();
    let cols = per_row(&natural, avail);
    let rows = tabs.len().div_ceil(cols);
    let size = Vec2::new(avail, control::TAB_H * rows as f32);
    let (all, _) = ui.allocate_exact_size(size, Sense::hover());
    // ids fixed by `base` keep the focus while the conversation above the strip grows
    let rtl = ddc_ui::i18n::rtl();
    let cells = cell_widths(&natural, cols, avail);
    let mut out = None;
    let mut focus = None;
    for (i, (id, count)) in tabs.iter().enumerate() {
        let cell = cells[i];
        let before: f32 = cells[i - i % cols..i].iter().sum();
        let left = if rtl { all.right() - before - cell } else { all.left() + before };
        let at = egui::pos2(left, all.top() + control::TAB_H * (i / cols) as f32);
        let rect = Rect::from_min_size(at, Vec2::new(cell, control::TAB_H));
        let r = ui.interact(rect, base.with(i), Sense::click());
        let on = open == Some(*id);
        let spoken = match &counts[i] {
            Some(c) => format!("{} {c}", names[i]),
            None => names[i].clone(),
        };
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), on, spoken.as_str())
        });
        if r.clicked() {
            out = Some(*id);
        }
        if r.has_focus() {
            focus = step(ui, r.id, i, tabs.len(), rtl).or(focus);
        }
        if r.hovered() || r.has_focus() || on {
            let fill = if on { s.accent_subtle } else { s.bg_hover };
            ui.painter().rect_filled(rect.shrink(1.0), th.radius("sm"), fill);
        }
        if r.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                th.radius("sm"),
                Stroke::new(2.0, s.accent),
                egui::StrokeKind::Inside,
            );
        }
        let ink = if on || r.hovered() { s.text_primary } else { s.text_secondary };
        let used = name_w[i] + count_w[i];
        let room = rect.shrink2(Vec2::new(space::XS, 0.0));
        let (x0, x1) = (
            (room.center().x - used / 2.0).max(room.left()),
            (room.center().x + used / 2.0).min(room.right()),
        );
        let (name_at, badge_at) = if rtl {
            ((x0 + count_w[i], x1), (x0, x0 + count_w[i] - space::XS))
        } else {
            ((x0, x1 - count_w[i]), (x1 - count_w[i] + space::XS, x1))
        };
        let across = |(a, b): (f32, f32)| Rect::from_x_y_ranges(a..=b, rect.y_range());
        text::paint_in(ui, across(name_at), &names[i], font.clone(), ink, Align::Min);
        if let (Some(c), Some(t)) = (count, &counts[i]) {
            let tone = if c.alert && c.n > 0 { Tone::Warning } else { Tone::Neutral };
            let b = Rect::from_center_size(
                across(badge_at).center(),
                Vec2::new(badge_at.1 - badge_at.0, control::BADGE_H),
            );
            ui.painter().rect_filled(b, th.radius("sm"), tone.background(s));
            if tone == Tone::Warning {
                // an outline too: the colour alone does not say it
                let line = Stroke::new(1.0, tone.foreground(s));
                ui.painter().rect_stroke(b, th.radius("sm"), line, egui::StrokeKind::Inside);
            }
            text::paint_in(ui, b, t, small.clone(), tone.foreground(s), Align::Center);
        }
        if on {
            let y = rect.bottom() - 1.0;
            ui.painter().rect_filled(
                Rect::from_x_y_ranges(x0..=x1, y - 1.0..=y + 1.0),
                CornerRadius::same(1),
                s.accent,
            );
        }
        r.on_hover_text(cat.t(id.tip()));
    }
    if let Some(i) = focus {
        ui.memory_mut(|m| m.request_focus(base.with(i)));
    }
    out
}

/// The tab an arrow, Home or End moves the focus to.
fn step(ui: &Ui, id: egui::Id, i: usize, n: usize, rtl: bool) -> Option<usize> {
    ui.memory_mut(|m| {
        let filter = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        m.set_focus_lock_filter(id, filter);
    });
    let (fwd, back, home, end) = ui.input(|k| {
        let (next, prev) = if rtl { (K::ArrowLeft, K::ArrowRight) } else { (K::ArrowRight, K::ArrowLeft) };
        (
            k.key_pressed(next) || k.key_pressed(K::ArrowDown),
            k.key_pressed(prev) || k.key_pressed(K::ArrowUp),
            k.key_pressed(K::Home),
            k.key_pressed(K::End),
        )
    });
    if fwd {
        (i + 1 < n).then_some(i + 1)
    } else if back {
        i.checked_sub(1)
    } else if home {
        Some(0)
    } else if end {
        Some(n - 1)
    } else {
        None
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::editor::OpFn;
    use ddc_model::{Model, WallSpec};
    use std::sync::Arc;

    pub fn app() -> EditorApp {
        EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
    }

    pub fn spec(a: &EditorApp, x: f64) -> WallSpec {
        WallSpec {
            a: (x, 0.0),
            b: (x + 4.0, 0.0),
            level: a.ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: a.ed.types[0].id,
            offset0: None,
        }
    }

    pub fn key(id: i64) -> ElKey {
        ("wall".to_string(), id)
    }

    pub fn wall_ids(a: &EditorApp) -> Vec<i64> {
        let mut st = a.ed.model.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        v
    }

    /// Draws walls at `xs` in one undo step; the ids it made.
    pub fn draw(a: &mut EditorApp, xs: &'static [f64]) -> Vec<i64> {
        let specs: Vec<WallSpec> = xs.iter().map(|x| spec(a, *x)).collect();
        let was = wall_ids(a);
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
            for s in &specs {
                m.add_wall(s)?;
            }
            Ok(())
        })))
        .unwrap();
        wall_ids(a).into_iter().filter(|i| !was.contains(i)).collect()
    }

    pub fn delete(a: &mut EditorApp, id: i64) {
        a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.delete_items("wall_x", &[("wall", id)]))))
            .unwrap();
    }

    /// The receipt of the step on top.
    pub fn receipt(a: &EditorApp, ids: &[i64]) -> Receipt {
        let (op_seq, stamp) = a.ed.model.ai_option_head().unwrap();
        Receipt {
            op_seq,
            stamp,
            n: ids.len(),
            cats: vec![("wall".to_string(), ids.len())],
            ids: ids.iter().map(|i| key(*i)).collect(),
            undone: false,
            drafts: vec![],
            keep: vec![],
        }
    }

    pub fn look(st: &mut State, log: &[Entry], a: &mut EditorApp) {
        sync(st, log, a, &egui::Context::default());
    }

    /// An applied result of two walls, seen by the tabs.
    pub fn applied() -> (EditorApp, State, Vec<Entry>, Vec<i64>) {
        let mut a = app();
        draw(&mut a, &[100.0]);
        let ids = draw(&mut a, &[0.0, 20.0]);
        let log = vec![Entry::Applied(receipt(&a, &ids))];
        let mut st = State::default();
        look(&mut st, &log, &mut a);
        (a, st, log, ids)
    }

    /// Every language with texts of its own here.
    pub const LANGS: [ddc_ui::Lang; 6] = [
        ddc_ui::Lang::Ar,
        ddc_ui::Lang::De,
        ddc_ui::Lang::En,
        ddc_ui::Lang::Es,
        ddc_ui::Lang::Ja,
        ddc_ui::Lang::Ru,
    ];

    /// Draws a tab's content in a card `w` wide: its buttons and its texts.
    pub fn drawn(
        a: &EditorApp,
        lang: ddc_ui::Lang,
        w: f32,
        add: impl Fn(&mut Ui, &Cx<'_>, &mut Vec<Action>, &mut Option<Vec<ElKey>>),
    ) -> (Vec<kit::probe::Seen>, Vec<String>) {
        fn texts_of(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|x| texts_of(x, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(lang);
        let (mut seen, mut texts) = (vec![], vec![]);
        for _ in 0..3 {
            let _ = kit::probe::take();
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, 900.0))),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                let _ = th.apply(ctx);
                let cx = Cx { th: &th, cat: &cat, ed: &a.ed, view3d: false, palette_open: false };
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| {
                    kit::card(ui, &th, |ui| {
                        ui.set_width(ui.available_width());
                        let top = ui.cursor().top();
                        add(ui, &cx, &mut vec![], &mut None);
                        assert!(ui.cursor().top() - top <= BODY_MAX, "{lang:?} {w}: too high");
                    });
                });
            });
            seen = kit::probe::take();
            texts.clear();
            out.shapes.iter().for_each(|c| texts_of(&c.shape, &mut texts));
        }
        (seen, texts)
    }

    #[test]
    fn no_tabs_before_a_result_and_closed_after_it() {
        let mut a = app();
        let mut st = State::default();
        draw(&mut a, &[0.0]);
        look(&mut st, &[], &mut a);
        assert!(st.info().is_none() && st.at.is_none());
        let (_, st, _, ids) = applied();
        assert_eq!(st.info().unwrap().created, vec![key(ids[0]), key(ids[1])]);
        assert!(st.info().unwrap().on_stack);
        assert_eq!(st.open(), None);
    }

    #[test]
    fn undo_takes_the_tabs_away_and_redo_brings_them_back() {
        let (mut a, mut st, log, ids) = applied();
        a.ed.undo();
        look(&mut st, &log, &mut a);
        assert!(st.info().is_none() && st.at.is_none(), "an undone result shows nothing");
        a.ed.redo();
        look(&mut st, &log, &mut a);
        let r = st.info().expect("the redone result is back");
        assert_eq!(r.created.len(), ids.len());
        assert_ne!(r.mark.stamp, match &log[0] {
            Entry::Applied(r) => r.stamp,
            _ => 0,
        });
        assert!(!r.on_stack, "the receipt's row is gone, the way back is off");
    }

    #[test]
    fn another_edit_after_an_undo_is_not_the_result() {
        let (mut a, mut st, log, _) = applied();
        a.ed.undo();
        draw(&mut a, &[40.0]);
        look(&mut st, &log, &mut a);
        assert!(st.info().is_none());
    }

    #[test]
    fn a_manual_delete_leaves_the_list_and_its_undo_returns() {
        let (mut a, mut st, log, ids) = applied();
        delete(&mut a, ids[1]);
        look(&mut st, &log, &mut a);
        assert_eq!(st.info().unwrap().created, vec![key(ids[0])]);
        // the next wall takes the free number: not the result's
        let again = draw(&mut a, &[60.0]);
        assert_eq!(again, vec![ids[1]]);
        look(&mut st, &log, &mut a);
        assert_eq!(st.info().unwrap().created, vec![key(ids[0])]);
        a.ed.undo();
        a.ed.undo();
        look(&mut st, &log, &mut a);
        assert_eq!(st.info().unwrap().created, vec![key(ids[0]), key(ids[1])]);
        delete(&mut a, ids[0]);
        delete(&mut a, ids[1]);
        look(&mut st, &log, &mut a);
        assert!(st.at.is_none(), "nothing of it is left");
    }

    #[test]
    fn a_reopened_file_shows_the_result_as_it_stands() {
        let (mut a, _, log, ids) = applied();
        delete(&mut a, ids[1]);
        draw(&mut a, &[60.0]);
        let p = std::env::temp_dir().join(format!("ddc-result-{}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&p);
        a.ed.model.snapshot_to(&p).unwrap();
        a.ed.replace_model(Model::open(&p.to_string_lossy()).unwrap()).unwrap();
        let mut st = State::default();
        look(&mut st, &log, &mut a);
        let r = st.info().expect("the step is in the file");
        assert_eq!(r.created, vec![key(ids[0])], "the number taken again is another wall");
        assert!(!r.on_stack);
        let other = app();
        a.ed.replace_model(other.ed.model).unwrap();
        look(&mut st, &log, &mut a);
        assert!(st.info().is_none(), "another file has no such step");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_neighbour_the_model_only_trimmed_is_not_listed_as_changed() {
        let (a, _, log, ids) = applied();
        let Entry::Applied(r) = &log[0] else { panic!() };
        let rows = vec![(key(ids[0]), RowKind::Changed), (key(999), RowKind::Changed), (key(5), RowKind::Deleted)];
        let got = rows_of(r, rows);
        assert_eq!(got, vec![(key(ids[0]), RowKind::Changed), (key(5), RowKind::Deleted)]);
        drop(a);
    }

    #[test]
    fn names_that_do_not_fit_one_row_take_two() {
        assert_eq!(per_row(&[60.0, 60.0, 60.0, 60.0], 250.0), 4);
        assert_eq!(per_row(&[80.0, 90.0, 60.0, 60.0], 250.0), 2);
        assert_eq!(per_row(&[80.0, 90.0, 100.0], 250.0), 2);
        assert_eq!(per_row(&[200.0, 200.0], 250.0), 2);
        // a long name takes room from the short ones, never past the edge
        let w = cell_widths(&[65.0, 90.0, 80.0, 65.0], 4, 340.0);
        assert!(w[1] >= 90.0 && (w.iter().sum::<f32>() - 340.0).abs() < 0.01, "{w:?}");
        assert_eq!(cell_widths(&[10.0, 20.0, 30.0], 2, 100.0), vec![50.0; 3]);
    }

    #[test]
    fn every_tab_name_fits_its_cell_at_the_narrowest_card() {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        for lang in LANGS {
            let cat = ddc_ui::Catalog::new(lang);
            let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
            let _ = ctx.run(Default::default(), |ctx| {
                let _ = th.apply(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    for avail in [320.0f32, 376.0] {
                        let room = avail - 2.0 * space::LG;
                        let w = |t: &str, role: Role| {
                            ui.painter()
                                .layout_no_wrap(ddc_ui::rtl::display(t).into_owned(), th.font(role), th.c("text.primary"))
                                .size()
                                .x
                        };
                        let count = space::XS + badge_w(w("888", Role::Caption));
                        let natural: Vec<f32> = ORDER
                            .iter()
                            .map(|t| w(&cat.t(t.name()), Role::Label) + count + 2.0 * space::SM)
                            .collect();
                        let cells = cell_widths(&natural, per_row(&natural, room), room);
                        let fit = natural.iter().zip(&cells).all(|(n, c)| *n <= c + 0.01);
                        assert!(fit, "{lang:?} at {avail}: {natural:?} in {cells:?}");
                    }
                });
            });
        }
    }

    fn press(k: K) -> egui::RawInput {
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: k,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn arrows_move_between_the_tabs_and_enter_opens_one() {
        let a = app();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let n = |n| Some(Count { n, alert: false });
        let tabs = [(TabId::Changed, n(3)), (TabId::Checks, n(0)), (TabId::Totals, None)];
        let base = egui::Id::new(STRIP);
        let mut frame = |raw: egui::RawInput, focus: Option<usize>| {
            let mut out = None;
            let _ = ctx.run(raw, |ctx| {
                let _ = th.apply(ctx);
                let cx = Cx { th: &th, cat: &cat, ed: &a.ed, view3d: false, palette_open: false };
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(i) = focus {
                        ui.memory_mut(|m| m.request_focus(base.with(i)));
                    }
                    out = bar(ui, &cx, &tabs, None, base);
                });
            });
            (out, ctx.memory(|m| m.focused()))
        };
        frame(Default::default(), None);
        assert_eq!(frame(Default::default(), Some(0)), (None, Some(base.with(0))));
        frame(Default::default(), None);
        assert_eq!(frame(press(K::ArrowRight), None), (None, Some(base.with(1))));
        assert_eq!(frame(press(K::Enter), None).0, Some(TabId::Checks));
        assert_eq!(frame(press(K::End), None).1, Some(base.with(2)));
        frame(Default::default(), None);
        assert_eq!(frame(press(K::ArrowRight), None).1, Some(base.with(2)), "the last one stays");
        assert_eq!(frame(press(K::Home), None).1, Some(base.with(0)));
    }

    #[test]
    fn a_click_opens_a_tab_a_second_one_closes_it() {
        let (mut a, mut st, _, _) = applied();
        act(&mut st, &mut a, Do::Toggle(TabId::Checks));
        assert_eq!(st.open(), Some(TabId::Checks));
        assert!(st.show_top > 0, "an opened tab is brought into sight");
        act(&mut st, &mut a, Do::Toggle(TabId::Changed));
        assert_eq!(st.open(), Some(TabId::Changed), "one at a time");
        act(&mut st, &mut a, Do::Toggle(TabId::Changed));
        assert_eq!(st.open(), None);
        assert_eq!(st.show_top, 0);
    }

    /// The talk with an opened tab: the strip's top in the room, the talk's height and its offset.
    fn in_talk(a: &EditorApp, st: &State, log: &[Entry], ctx: &egui::Context, room: f32, wheel: f32) -> (f32, f32, f32) {
        let th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::De);
        let Entry::Applied(r) = &log[0] else { panic!() };
        let mut events = vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))];
        if wheel != 0.0 {
            events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, wheel), modifiers: Default::default() });
        }
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(376.0, 900.0))), events, ..Default::default() };
        let mut out = (0.0, 0.0, 0.0);
        let _ = ctx.run(raw, |ctx| {
            let _ = th.clone().apply(ctx);
            let cx = Cx { th: &th, cat: &cat, ed: &a.ed, view3d: false, palette_open: false };
            egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| {
                let o = egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(room).stick_to_bottom(true).show(ui, |ui| {
                    ui.add_space(600.0);
                    let y = ui.cursor().top() + space::XS;
                    strip(ui, &cx, st, r, &mut vec![], &mut None);
                    ui.add_space(60.0);
                    (y, ui.clip_rect().top())
                });
                out = (o.inner.0 - o.inner.1, o.content_size.y, o.state.offset.y);
            });
        });
        out
    }

    fn opened_in_talk() -> (EditorApp, State, Vec<Entry>, egui::Context, f32) {
        let (mut a, mut st, log, _) = applied();
        act(&mut st, &mut a, Do::Toggle(TabId::Changed));
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut out = (0.0, 0.0, 0.0);
        for _ in 0..8 {
            look(&mut st, &log, &mut a);
            out = in_talk(&a, &st, &log, &ctx, 800.0, 0.0);
        }
        // from the strip's top to the end of the talk
        let rest = out.1 - (out.0 + out.2);
        for _ in 0..8 {
            look(&mut st, &log, &mut a);
            out = in_talk(&a, &st, &log, &ctx, rest + 10.0, 0.0);
        }
        assert_eq!(st.show_top, 0);
        assert!((out.0 - 10.0).abs() < 2.0, "the talk keeps to its end: {out:?}");
        (a, st, log, ctx, rest)
    }

    #[test]
    fn the_strip_of_an_opened_tab_is_not_cut_when_the_room_shrinks() {
        let (mut a, mut st, log, ctx, rest) = opened_in_talk();
        let mut top = 0.0;
        for _ in 0..8 {
            look(&mut st, &log, &mut a);
            top = in_talk(&a, &st, &log, &ctx, rest - 20.0, 0.0).0;
        }
        assert!(top >= -0.5, "the strip is cut by {}", -top);
    }

    #[test]
    fn the_talk_follows_its_end_again_after_something_is_said() {
        let (mut a, mut st, mut log, ctx, rest) = opened_in_talk();
        log.push(Entry::Assistant("more".into()));
        let mut top = 0.0;
        for _ in 0..8 {
            look(&mut st, &log, &mut a);
            top = in_talk(&a, &st, &log, &ctx, rest - 20.0, 0.0).0;
        }
        assert!((top + 20.0).abs() < 2.0, "held back from the end: {top}");
    }

    #[test]
    fn a_strip_the_person_scrolled_away_stays_away() {
        let (mut a, mut st, log, ctx, rest) = opened_in_talk();
        for _ in 0..8 {
            look(&mut st, &log, &mut a);
            let _ = in_talk(&a, &st, &log, &ctx, rest - 60.0, 0.0);
        }
        look(&mut st, &log, &mut a);
        let mut top = in_talk(&a, &st, &log, &ctx, rest - 60.0, -50.0).0;
        for _ in 0..20 {
            look(&mut st, &log, &mut a);
            top = in_talk(&a, &st, &log, &ctx, rest - 60.0, 0.0).0;
        }
        assert!(top < -20.0, "the wheel moved nothing: {top}");
        for _ in 0..8 {
            look(&mut st, &log, &mut a);
            top = in_talk(&a, &st, &log, &ctx, rest - 80.0, 0.0).0;
        }
        assert!(top < -20.0, "the strip came back: {top}");
    }

    /// A first result with Changed opened, then a second one: the ids of both.
    fn two(replace: bool) -> (EditorApp, State, Vec<Entry>, Vec<i64>, Vec<i64>) {
        let (mut a, mut st, mut log, one) = applied();
        act(&mut st, &mut a, Do::Toggle(TabId::Changed));
        look(&mut st, &log, &mut a);
        let two = draw(&mut a, &[40.0]);
        if replace {
            log.clear();
        }
        log.push(Entry::Applied(receipt(&a, &two)));
        look(&mut st, &log, &mut a);
        (a, st, log, one, two)
    }

    fn id_of(e: &Entry) -> (i64, i64) {
        let Entry::Applied(r) = e else { panic!() };
        (r.op_seq, r.stamp)
    }

    /// What stands under a receipt: its buttons' labels.
    fn under(a: &EditorApp, st: &State, e: &Entry) -> Vec<String> {
        let Entry::Applied(r) = e else { panic!() };
        let (seen, _) = drawn(a, ddc_ui::Lang::En, 376.0, |ui, cx, acts, hot| strip(ui, cx, st, r, acts, hot));
        seen.into_iter().map(|s| s.label).collect()
    }

    #[test]
    fn a_new_result_starts_closed() {
        let (a, st, log, _, ids) = two(false);
        assert_eq!(st.at, Some(id_of(&log[1])));
        assert_eq!(st.info().unwrap().created, vec![key(ids[0])]);
        assert_eq!(st.open(), None, "the tab of the result before is not this one's");
        assert!(under(&a, &st, &log[1]).iter().all(|l| l != "Back to before this step"));
    }

    #[test]
    fn an_older_card_in_the_talk_keeps_its_open_tab_and_its_own_content() {
        let (mut a, mut st, log, ids, _) = two(false);
        let first = id_of(&log[0]);
        assert_eq!(st.older.len(), 1);
        assert_eq!((st.older[0].at, st.older[0].open), (Some(first), Some(TabId::Changed)));
        assert_eq!(st.older[0].info().unwrap().created, vec![key(ids[0]), key(ids[1])]);
        assert!(under(&a, &st, &log[0]).iter().any(|l| l == "Back to before this step"));
        // it follows the model like the newest one
        delete(&mut a, ids[1]);
        look(&mut st, &log, &mut a);
        assert_eq!(st.older[0].info().unwrap().created, vec![key(ids[0])]);
        // a click under it is its own
        act(&mut st, &mut a, Do::At(first, Box::new(Do::Toggle(TabId::Checks))));
        assert_eq!((st.open(), st.older[0].open), (None, Some(TabId::Checks)));
        act(&mut st, &mut a, Do::At(first, Box::new(Do::Toggle(TabId::Checks))));
        assert_eq!((st.open(), st.older[0].open), (None, None));
    }

    #[test]
    fn an_open_tab_closes_when_a_new_result_replaces_its_card() {
        let (_, st, log, _, ids) = two(true);
        assert_eq!(st.at, Some(id_of(&log[0])));
        assert_eq!(st.info().unwrap().created, vec![key(ids[0])]);
        assert!(st.open().is_none() && st.older.is_empty());
    }

    #[test]
    fn undo_of_the_newer_result_gives_each_card_its_own_tab_back() {
        let (mut a, mut st, log, ids, two) = two(false);
        a.ed.undo();
        look(&mut st, &log, &mut a);
        assert_eq!((st.at, st.open()), (Some(id_of(&log[0])), Some(TabId::Changed)));
        assert_eq!(st.info().unwrap().created.len(), ids.len());
        assert!(st.older.is_empty());
        a.ed.redo();
        look(&mut st, &log, &mut a);
        assert_eq!((st.at, st.open()), (Some(id_of(&log[1])), None));
        assert_eq!(st.info().unwrap().created, vec![key(two[0])]);
        assert_eq!(st.older[0].open, Some(TabId::Changed));
        // its own step undone as well: nothing under it, nothing of it under the other
        a.ed.undo();
        a.ed.undo();
        look(&mut st, &log, &mut a);
        assert!(st.at.is_none() && st.info().is_none());
        assert!(under(&a, &st, &log[0]).is_empty() && under(&a, &st, &log[1]).is_empty());
    }

    #[test]
    fn going_to_an_element_selects_it_and_moves_the_plan() {
        let (mut a, mut st, log, _) = applied();
        a.view3d = false;
        let far = draw(&mut a, &[400.0]);
        act(&mut st, &mut a, Do::Goto(vec![key(far[0])]));
        look(&mut st, &log, &mut a);
        assert_eq!(a.ed.selection, vec![crate::editor::Sel::Wall(far[0])]);
        // the card may push it aside by part of the window
        assert!((a.plan.center.x - 402.0).abs() < 60.0, "{:?}", a.plan.center);
        assert!(st.jump.is_none());
    }
}
