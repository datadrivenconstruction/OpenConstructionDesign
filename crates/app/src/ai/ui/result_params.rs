// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Parameters tab of a result: sliders for the values its elements have and the editor can
//! write. A moved slider changes a copy of the model on a worker; the model itself changes only
//! on Apply, as one undo step. Everything shown belongs to one `ModelKey`.

use super::kit::{self, space, Button};
use super::result_tabs::{self, Count, ModelKey, ResultInfo, AUTO_MAX, BODY_MAX};
use super::{Action, Cx};
use crate::ai::plan::ElemDiff;
use crate::ai::preview::{self, PreviewSet};
use crate::edit3d::grips::wall_spec;
use crate::editor::{Editor, OpFn};
use crate::geom_props::{self, Row, Unit};
use crate::shell::EditorApp;
use crate::ui_kit::{self, FieldEnd};
use crate::units::{self, Units};
use ddc_model::{Align, ElKey, Error, LayerFn, Model, RowKind, TypeKind, TypeRef, WorkerCopy};
use ddc_ui::theme::Role;
use ddc_ui::widgets::field::{slider_track, TextField};
use ddc_ui::widgets::radio;
use ddc_ui::{Catalog, Lang};
use egui::Ui;
use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use web_time::Instant;

/// False keeps the tab off the strip.
pub const READY: bool = true;
const SAME: f64 = 1e-9;
/// Wall types with a thickness slider; a result of more types has none.
const TYPES: usize = 4;
/// Thickest layer the number field takes; the editor has its own limits below it.
const LAYER_MAX: f64 = 5.0;
const LAYER_MIN: f64 = 0.001;
/// Height kept free under the list for the state text and the buttons.
const FOOT: f32 = 140.0;
/// The state text inside it; a longer one scrolls, so the buttons never move.
const NOTE: f32 = 56.0;
/// Repaint while the preview is on its way, seconds.
const POLL_S: f32 = 0.03;
/// Width of the number field beside a track.
const FIELD_W: f32 = 120.0;

/// What a slider writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Row(&'static str, &'static str),
    /// Wall type, layer position.
    Layer(i64, usize),
}

/// A thickness that other walls share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    /// Every wall of the type changes.
    All,
    /// The walls of this result get a copy of the type.
    NewType,
}

#[derive(Clone)]
enum What {
    Row(Row),
    Layer { type_name: String, material: String, others: usize, stacks: usize },
}

/// One slider. Values are in model units (metres, radians).
#[derive(Clone)]
pub struct Ctl {
    pub key: Key,
    what: What,
    pub ids: Vec<i64>,
    /// `None`: the elements have different values.
    pub value: Option<f64>,
    lo: f64,
    hi: f64,
}

impl Ctl {
    fn unit(&self) -> Unit {
        match &self.what {
            What::Row(r) => r.unit,
            What::Layer { .. } => Unit::Len,
        }
    }

    fn table(&self) -> &'static str {
        match self.key {
            Key::Row(t, _) => t,
            Key::Layer(..) => "wall",
        }
    }

    /// Elements outside the result that a change of the shared type would also change.
    pub fn others(&self) -> usize {
        match &self.what {
            What::Layer { others, stacks, .. } => others + stacks,
            What::Row(_) => 0,
        }
    }

    fn label(&self, cat: &Catalog) -> String {
        match &self.what {
            What::Row(r) => cat.t(r.key),
            What::Layer { type_name, material, .. } => {
                cat.tf("ai.params.layer", &[("type", type_name), ("material", material)])
            }
        }
    }
}

/// One write of an Apply, replayable on redo.
#[derive(Clone)]
pub struct Write {
    key: Key,
    row: Option<Row>,
    ids: Vec<i64>,
    v: f64,
    new_type: bool,
}

/// Values of the result's elements that the editor can write, in a stable order.
pub fn controls(m: &Model, live: &[ElKey]) -> Vec<Ctl> {
    let mut by: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for (t, id) in live {
        by.entry(t).or_default().push(*id);
    }
    let mut out = vec![];
    for (table, ids) in &mut by {
        ids.sort_unstable();
        ids.dedup();
        for r in rows_of(table) {
            // a value only some elements have (a slope of a sloped roof) goes to those
            let has: Vec<(i64, f64)> =
                ids.iter().filter_map(|&id| (r.get)(m, id).ok().map(|v| (id, v))).collect();
            let Some(&(_, first)) = has.first() else { continue };
            let same = first.is_finite() && has.iter().all(|(_, v)| (v - first).abs() <= SAME);
            out.push(Ctl {
                key: Key::Row(r.kind, r.key),
                what: What::Row(r),
                ids: has.iter().map(|x| x.0).collect(),
                value: same.then_some(first),
                lo: model_of(r.unit, r.lo),
                hi: model_of(r.unit, r.hi),
            });
        }
        if *table == "wall" {
            out.extend(layers(m, ids));
        }
    }
    out
}

/// Number rows of a table: the panel's, the ones the element's own panel shows, and the ones
/// only a selection has.
fn rows_of(table: &str) -> Vec<Row> {
    let mut v: Vec<Row> = geom_props::rows().into_iter().filter(|r| r.kind == table).collect();
    for r in geom_props::multi_rows(table) {
        if !v.iter().any(|x| x.key == r.key) {
            v.push(r);
        }
    }
    v.retain(|r| !matches!(r.unit, Unit::Type(_) | Unit::Choice(_)));
    v
}

/// The bearing layer of each wall type in the result; none when the types are many.
fn layers(m: &Model, walls: &[i64]) -> Vec<Ctl> {
    let mut by: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for &id in walls {
        let Ok(s) = wall_spec(m, id) else { continue };
        by.entry(s.wall_type).or_default().push(id);
    }
    if by.len() > TYPES {
        return vec![];
    }
    let usage = m.wall_type_usage().unwrap_or_default();
    let mut out = vec![];
    for (t, ids) in by {
        let (Ok(ls), Some(u)) = (m.wall_type_layers_full(t), usage.iter().find(|u| u.id == t)) else {
            continue;
        };
        let thickest = |only: Option<LayerFn>| {
            ls.iter()
                .enumerate()
                .filter(|(_, l)| only.is_none_or(|f| l.function == f))
                .max_by(|a, b| a.1.thickness.total_cmp(&b.1.thickness))
                .map(|(i, l)| (i, l.clone()))
        };
        let Some((pos, l)) = thickest(Some(LayerFn::Structure)).or_else(|| thickest(None)) else {
            continue;
        };
        out.push(Ctl {
            key: Key::Layer(t, pos),
            what: What::Layer {
                type_name: u.name.clone(),
                material: l.material,
                others: u.walls.saturating_sub(ids.len()),
                stacks: u.stacks,
            },
            ids,
            value: Some(l.thickness),
            lo: LAYER_MIN,
            hi: LAYER_MAX,
        });
    }
    out
}

/// The value of a control in the model `m`; `None` when its elements differ or are not there.
fn read(m: &Model, c: &Ctl) -> Option<f64> {
    match (&c.what, c.key) {
        (What::Row(r), _) => {
            let first = c.ids.first().and_then(|&id| (r.get)(m, id).ok())?;
            let same = c.ids.iter().all(|&id| (r.get)(m, id).is_ok_and(|v| (v - first).abs() <= SAME));
            (first.is_finite() && same).then_some(first)
        }
        (_, Key::Layer(t, pos)) => {
            // the walls had this type then; a type made later says nothing about the AI
            let same = c.ids.iter().all(|&id| wall_spec(m, id).is_ok_and(|s| s.wall_type == t));
            m.wall_type_layers_full(t).ok().filter(|_| same)?.get(pos).map(|l| l.thickness)
        }
        _ => None,
    }
}

/// The values right after the AI's step, read from the undo log: later edits do not hide them.
fn ai_values(m: &mut Model, r: &ResultInfo, ctls: &[Ctl]) -> BTreeMap<Key, f64> {
    let take = |m: &Model| ctls.iter().filter_map(|c| read(m, c).map(|v| (c.key, v))).collect();
    if m.op_top().ok() == Some(r.mark.seq) {
        return take(m);
    }
    let seq = r.mark.seq;
    m.trial(|m| {
        m.rollback_to(seq)?;
        Ok(take(m))
    })
    .unwrap_or_default()
}

/// Runs the writes; the caller wraps it in one undo step.
fn run(m: &mut Model, ws: &[Write]) -> Result<(), Error> {
    for w in ws {
        match (w.key, &w.row) {
            (Key::Row(..), Some(r)) => {
                for &id in &w.ids {
                    // a value that is already there stays out of the undo step
                    if !(r.get)(m, id).is_ok_and(|c| (c - w.v).abs() <= SAME) {
                        (r.set)(m, id, w.v)?;
                    }
                }
            }
            (Key::Layer(t, pos), _) => layer(m, t, pos, w)?,
            (Key::Row(..), None) => {}
        }
    }
    Ok(())
}

fn layer(m: &mut Model, t: i64, pos: usize, w: &Write) -> Result<(), Error> {
    let gone = || Error::Invalid(crate::tr("geom_props.no_type", &[]));
    let mut ls = m.wall_type_layers_full(t)?;
    ls.get_mut(pos).ok_or_else(gone)?.thickness = w.v;
    let mut name = m.type_info(TypeRef::new(TypeKind::Wall, t))?.ok_or_else(gone)?.name;
    let mut id = t;
    if w.new_type {
        name = m.free_wall_type_name(&name)?;
        id = m.duplicate_wall_type(t, &name)?;
        // first the same thickness, so that the edit keeps the core where it was
        m.set_instances_type("wall", &w.ids, TypeRef::new(TypeKind::Wall, id))?;
    }
    m.edit_wall_type(id, &name, &ls, Align::Core)?;
    Ok(())
}

/// The worker's copy of the model and its line to the panel.
struct Live {
    tx: Sender<Ask>,
    rx: Receiver<Made>,
}

struct Ask {
    n: u64,
    writes: Vec<Write>,
    keys: Vec<ElKey>,
}

/// A preview the worker made: the shape, or why the editor refuses.
pub struct Made {
    n: u64,
    pub set: Result<Arc<PreviewSet>, String>,
    /// Time of one rebuild on the copy.
    pub ms: f64,
}

fn start(copy: WorkerCopy, sys: Units) -> std::io::Result<Live> {
    let (tx, asks) = channel::<Ask>();
    let (out, rx) = channel::<Made>();
    let mark = units::ui_decimal_mark();
    let work = move || {
        // numbers in a refusal are written as on the panel: the mark belongs to a thread
        units::set_ui_decimal_mark(mark);
        serve(copy, sys, &asks, &out)
    };
    crate::jobs::spawn_guarded("ai-params-preview", work, |_| {})?;
    Ok(Live { tx, rx })
}

/// One rebuild at a time, always of the newest values: this is the throttle.
fn serve(copy: WorkerCopy, units: Units, asks: &Receiver<Ask>, out: &Sender<Made>) {
    let mut open = open_copy(copy, units);
    while let Ok(mut ask) = asks.recv() {
        while let Ok(newer) = asks.try_recv() {
            ask = newer;
        }
        let t = Instant::now();
        let set = match &mut open {
            Ok((ed, top)) => make(ed, *top, &ask).map(Arc::new),
            Err(e) => Err(e.clone()),
        };
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if out.send(Made { n: ask.n, set, ms }).is_err() {
            return;
        }
    }
}

fn open_copy(copy: WorkerCopy, units: Units) -> Result<(Editor, i64), String> {
    let err = |e: Error| e.to_string();
    let m = copy.open().map_err(err)?;
    let mut ed = Editor::new_in_memory().map_err(err)?;
    ed.replace_model(m).map_err(err)?;
    ed.set_units(units);
    let top = ed.model.op_top().map_err(err)?;
    Ok((ed, top))
}

/// Puts the copy back to the model, writes the values and builds the shapes.
fn make(ed: &mut Editor, top: i64, ask: &Ask) -> Result<PreviewSet, String> {
    let err = |e: Error| e.to_string();
    ed.model.rollback_to(top).map_err(err)?;
    let wrote = ed.model.step(|m| run(m, &ask.writes));
    // also after a refusal: the editor must not show the values of the ask before
    ed.reload().map_err(err)?;
    wrote.map_err(err)?;
    let diff: Vec<ElemDiff> = ask
        .keys
        .iter()
        .map(|k| ElemDiff {
            key: k.clone(),
            kind: RowKind::Changed,
            item: None,
            level: None,
            label: String::new(),
            cells: vec![],
        })
        .collect();
    Ok(preview::build(ed, None, &diff))
}

/// What a button or a slider asks for; runs after the draw.
pub enum Do {
    /// `None`: back to the model's own value.
    Set(Key, Option<f64>),
    Share(i64, Share),
    Reset,
    Apply,
}

/// Throw-away, for pictures.
pub fn shot_do(st: &State, pic: &str) -> Option<Do> {
    let layer = st.ctls.iter().find(|c| c.others() > 0);
    if pic == "params_all" && !st.pending.is_empty() {
        let Key::Layer(t, _) = layer?.key else { return None };
        return st.share.is_empty().then_some(Do::Share(t, Share::All));
    }
    if !st.pending.is_empty() {
        return None;
    }
    let row = st.ctls.iter().find(|c| matches!(c.key, Key::Row(..)) && c.unit() == Unit::Len && c.value.is_some_and(|v| v > 0.0));
    match pic {
        "params_moved" => row.map(|c| Do::Set(c.key, c.value.map(|v| v * 1.1))),
        "params_refused" => row.map(|c| Do::Set(c.key, Some(c.hi * 100.0))),
        "params_share" | "params_all" => layer.map(|c| Do::Set(c.key, c.value.map(|v| v + 0.05))),
        _ => None,
    }
}

#[derive(Default)]
pub struct State {
    key: Option<(ModelKey, ddc_model::OpMark)>,
    ctls: Vec<Ctl>,
    pending: BTreeMap<Key, f64>,
    share: BTreeMap<i64, Share>,
    /// Values right after the AI's step.
    ai: BTreeMap<Key, f64>,
    live: Option<Live>,
    /// The newest ask; an older answer is dropped.
    asked: u64,
    /// An ask is out and not answered.
    waiting: bool,
    shown: Option<Arc<PreviewSet>>,
    refused: Option<String>,
    /// New after every reset: texts left in the fields go with the values.
    epoch: u64,
    /// Time of the last rebuild, for the measurement.
    pub last_ms: Option<f64>,
}

/// Before the draw, every frame with a result. A closed tab holds no copy and no values.
pub fn sync(st: &mut State, app: &mut EditorApp, r: &ResultInfo, open: bool) {
    if !open {
        if st.key.is_some() {
            st.close();
        }
        return;
    }
    if st.key != Some((r.key, r.mark)) {
        st.close();
        let live = r.live();
        // each slider reads every element: a huge result would hold up the window
        st.ctls = if live.len() > AUTO_MAX { vec![] } else { controls(&app.ed.model, &live) };
        st.ai = ai_values(&mut app.ed.model, r, &st.ctls);
        st.key = Some((r.key, r.mark));
    }
    st.poll();
}

/// None: only an open tab holds values, and a number that comes and goes would move the strip.
pub fn count(_st: &State, _r: &ResultInfo) -> Option<Count> {
    None
}

pub fn act(st: &mut State, app: &mut EditorApp, r: &ResultInfo, d: Do) {
    if st.key != Some((r.key, r.mark)) {
        return;
    }
    match d {
        Do::Set(k, v) => {
            match v {
                Some(v) => st.pending.insert(k, v),
                None => st.pending.remove(&k),
            };
            st.ask(&app.ed);
        }
        Do::Share(t, s) => {
            st.share.insert(t, s);
            st.ask(&app.ed);
        }
        Do::Reset => st.reset(),
        Do::Apply => {
            let Ok(ws) = st.writes() else { return };
            let n = st.touched(&app.ed.model, &ws).len().to_string();
            if st.apply(&mut app.ed, ws).is_ok() {
                app.ed.status = Some(crate::tr("geom_props.changed", &[("n", n.as_str())]));
            }
        }
    }
}

/// What the open tab previews in the views.
pub fn preview(st: &State) -> Option<Arc<PreviewSet>> {
    st.shown.clone()
}

impl State {
    /// The tab or the card closed: no preview, no worker, no unsaved values.
    pub fn close(&mut self) {
        self.reset();
        self.live = None;
        self.key = None;
        self.ai.clear();
    }

    /// Back to the model's values.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.share.clear();
        self.shown = None;
        self.refused = None;
        self.waiting = false;
        // an answer still on its way is for values that are gone
        self.asked += 1;
        self.epoch += 1;
    }

    /// Tabs of two results may be open at once: a field belongs to its own.
    fn id_of(&self, k: Key) -> egui::Id {
        egui::Id::new(("ai.params", self.key.map(|(_, m)| (m.seq, m.stamp)), k))
    }

    /// Why Apply is off, or the writes it would run.
    fn writes(&self) -> Result<Vec<Write>, &'static str> {
        if self.pending.is_empty() {
            return Err("ai.params.apply.none");
        }
        if self.ctls.iter().any(|c| self.unanswered(c)) {
            return Err("ai.params.apply.choose");
        }
        Ok(self
            .pending
            .iter()
            .filter_map(|(k, v)| self.ctls.iter().find(|c| c.key == *k).map(|c| (c, *v)))
            .map(|(c, v)| Write {
                key: c.key,
                row: match &c.what {
                    What::Row(r) => Some(*r),
                    What::Layer { .. } => None,
                },
                ids: c.ids.clone(),
                v,
                new_type: self.share_of(c) == Some(Share::NewType),
            })
            .collect())
    }

    fn share_of(&self, c: &Ctl) -> Option<Share> {
        match c.key {
            Key::Layer(t, _) => self.share.get(&t).copied(),
            Key::Row(..) => None,
        }
    }

    /// A moved thickness that other walls share, with no word yet on what happens to them.
    fn unanswered(&self, c: &Ctl) -> bool {
        self.pending.contains_key(&c.key) && c.others() > 0 && self.share_of(c).is_none()
    }

    /// Elements a preview shows: the changed ones, with the other walls when they change too.
    fn touched(&self, m: &Model, ws: &[Write]) -> Vec<ElKey> {
        let mut out: Vec<ElKey> = vec![];
        let mut seen: HashSet<(&'static str, i64)> = HashSet::new();
        for w in ws {
            let table = match w.key {
                Key::Row(t, _) => t,
                Key::Layer(..) => "wall",
            };
            let all = match w.key {
                Key::Layer(t, _) if !w.new_type => m.walls_of_type(t).unwrap_or_default(),
                _ => vec![],
            };
            for id in w.ids.iter().copied().chain(all) {
                if seen.insert((table, id)) {
                    out.push((table.to_string(), id));
                }
            }
        }
        out
    }

    /// Sends the values to the worker; the first one gives it the copy.
    fn ask(&mut self, ed: &Editor) {
        self.asked += 1;
        self.refused = None;
        let Ok(writes) = self.writes() else {
            self.shown = None;
            self.waiting = false;
            return;
        };
        // out of range and pinned are known here, without the copy
        if let Some(why) = refusal(&ed.model, &writes) {
            self.refused = Some(why);
            self.shown = None;
            self.waiting = false;
            return;
        }
        if self.live.is_none() {
            let copy = ed.model.worker_copy().map_err(|e| e.to_string());
            match copy.and_then(|c| start(c, units::active_units()).map_err(|e| e.to_string())) {
                Ok(l) => self.live = Some(l),
                Err(e) => {
                    self.refused = Some(e);
                    self.shown = None;
                    self.waiting = false;
                    return;
                }
            }
        }
        let ask = Ask { n: self.asked, keys: self.touched(&ed.model, &writes), writes };
        self.waiting = self.live.as_ref().is_some_and(|l| l.tx.send(ask).is_ok());
        if !self.waiting {
            // the worker died: the next move starts a new one
            self.live = None;
            self.shown = None;
        }
    }

    fn poll(&mut self) {
        let Some(l) = &self.live else { return };
        loop {
            let m = match l.rx.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => return,
                // it stopped without an answer: the next move starts a new one
                Err(TryRecvError::Disconnected) => {
                    self.waiting = false;
                    self.live = None;
                    return;
                }
            };
            self.last_ms = Some(m.ms);
            if m.n != self.asked {
                continue;
            }
            self.waiting = false;
            match m.set {
                Ok(s) => self.shown = Some(s),
                Err(e) => {
                    self.refused = Some(e);
                    self.shown = None;
                }
            }
        }
    }

    /// Writes the values as one undo step; the count of values written. A refusal leaves the
    /// model as it was and stays on the tab with its reason.
    pub fn apply(&mut self, ed: &mut Editor, ws: Vec<Write>) -> Result<usize, String> {
        // the model moved since the frame that offered the button
        if self.key.is_none_or(|k| k.0 != ModelKey::of(ed)) {
            self.close();
            return Err(crate::tr("ai.params.stale", &[]));
        }
        let n = ws.len();
        let res = match refusal(&ed.model, &ws) {
            Some(why) => Err(why),
            None => {
                let top = ed.model.op_top().ok();
                let op = OpFn(Arc::new(move |m: &mut Model| run(m, &ws)));
                match ed.run_op(op) {
                    // written, and only the reload failed
                    Err(e) if ed.model.op_top().ok() == top => Err(e.to_string()),
                    _ => Ok(n),
                }
            }
        };
        match &res {
            Ok(_) => self.reset(),
            Err(e) => {
                self.shown = None;
                self.refused = Some(e.clone());
            }
        }
        res
    }
}

fn refusal(m: &Model, ws: &[Write]) -> Option<String> {
    let u = units::active_units();
    ws.iter().find_map(|w| w.row.as_ref().and_then(|r| geom_props::refusal(m, r, &w.ids, w.v, u)))
}

/// Degrees on screen, radians in the model; other units are the same.
fn shown_of(u: Unit, v: f64) -> f64 {
    if u == Unit::Deg { v.to_degrees() } else { v }
}

fn model_of(u: Unit, v: f64) -> f64 {
    if u == Unit::Deg { v.to_radians() } else { v }
}

/// A value with its unit, in the language of the panel.
fn value_text(u: Unit, v: f64, sys: Units, lang: Lang) -> String {
    let s = shown_of(u, v);
    match u {
        Unit::Len => units::display_length_lang(v, sys, lang),
        Unit::Deg => format!("{}\u{b0}", units::fmt_num_lang(s, 1, lang)),
        Unit::Pct => format!("{}\u{a0}%", units::fmt_num_lang(s, 1, lang)),
        _ => units::fmt_num_lang(s, 0, lang),
    }
}

fn field_text(u: Unit, v: f64, sys: Units) -> String {
    let mark = units::ui_decimal_mark();
    let s = shown_of(u, v);
    match u {
        Unit::Len => units::edit_length(v, sys),
        Unit::Count => units::fmt_fixed_mark(s, 0, mark),
        _ => units::fmt_fixed_mark(s, 1, mark),
    }
}

fn parse_field(u: Unit, t: &str, sys: Units) -> Option<f64> {
    match u {
        // an offset may be zero or below; what a row allows is its own rule
        Unit::Len => units::parse_edit_length(t, sys)
            .or_else(|| units::parse_typed_signed(t, sys, units::ui_decimal_mark()).ok()),
        _ => {
            let v = units::parse_locale_number(t.trim(), units::ui_decimal_mark()).ok()?;
            Some(model_of(u, if u == Unit::Count { v.round() } else { v }))
        }
    }
}

fn unit_text(u: Unit, sys: Units, lang: Lang) -> &'static str {
    match u {
        Unit::Len => units::unit_label_in(sys, lang),
        Unit::Deg => "\u{b0}",
        Unit::Pct => "%",
        _ => "",
    }
}

/// Track range and step, on screen units, around the model's value.
fn track(u: Unit, v: f64, lo: f64, hi: f64, sys: Units) -> (f64, f64, f64) {
    let (v, lo, hi) = (shown_of(u, v), shown_of(u, lo), shown_of(u, hi));
    let (reach, step) = match u {
        Unit::Len => {
            let step = match sys {
                Units::Metric if v.abs() < 0.5 => 0.005,
                Units::Metric => 0.01,
                Units::Imperial => 0.0254 / 2.0,
            };
            // a size moves by half of itself, a position by a metre or more
            ((v.abs() * 0.5).max(if lo > 0.0 { 0.1 } else { 1.0 }), step)
        }
        Unit::Deg => (45.0, 0.5),
        Unit::Pct => (25.0, 0.5),
        _ => ((v.abs() * 0.5).max(10.0).round(), 1.0),
    };
    let snap = |x: f64| (x / step).round() * step;
    let (a, b) = (snap(v - reach).max(lo), snap(v + reach).min(hi));
    (a, b.max(a + step), step)
}

pub fn show(
    ui: &mut Ui,
    cx: &Cx<'_>,
    st: &State,
    r: &ResultInfo,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
) {
    let (th, cat) = (cx.th, cx.cat);
    if st.key != Some((r.key, r.mark)) {
        return;
    }
    if r.created.len() + r.changed.len() > AUTO_MAX {
        let n = units::fmt_num_lang(AUTO_MAX as f64, 0, cat.lang);
        kit::caption(ui, th, &cat.tf("ai.params.many", &[("n", &n)]));
        return;
    }
    if st.ctls.is_empty() {
        kit::caption(ui, th, &cat.t("ai.params.empty"));
        return;
    }
    let mut out: Vec<Do> = vec![];
    egui::ScrollArea::vertical()
        .id_salt("ai.params")
        .scroll_offset(egui::vec2(0.0, if matches!(std::env::var("DDC_SHOT_TAB").as_deref(), Ok("params_share" | "params_all")) { 9000.0 } else { 0.0 }))
        .max_height(BODY_MAX - FOOT)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let mut head = "";
            for c in &st.ctls {
                if c.table() != head {
                    head = c.table();
                    kit::say(ui, th, &super::ctx_chips::cat_name(cat, head), Role::BodyStrong, "text.primary");
                }
                let top = ui.cursor().top();
                control(ui, st, cx, c, &mut out);
                let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
                if ui.rect_contains_pointer(row) {
                    *hot = Some(c.ids.iter().map(|id| (c.table().to_string(), *id)).collect());
                }
                ui.add_space(space::XS);
            }
        });
    ui.add_space(space::XS);
    foot(ui, st, cx, &mut out);
    if st.waiting {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f32(POLL_S));
    }
    acts.extend(out.into_iter().map(|d| Action::Result(result_tabs::Do::Params(d))));
}

/// A red or amber line. The shared one leaves right-to-left text unshaped.
pub(super) fn note(ui: &mut Ui, th: &ddc_ui::Theme, bad: bool, text: &str) {
    if !ddc_ui::rtl::contains_rtl(text) {
        return if bad { kit::error_note(ui, th, text) } else { kit::warn_note(ui, th, text) };
    }
    let color = if bad { ui.visuals().error_fg_color } else { ui.visuals().warn_fg_color };
    let text = if bad { crate::ui_err::humanize(text, false) } else { text.to_owned() };
    ui.with_layout(egui::Layout::top_down(egui::Align::RIGHT), |ui| {
        ddc_ui::widgets::text::state_label(ui, &text, th.font(Role::Body), color)
    });
}

/// The state line and the buttons, always there so that the first move shifts nothing.
fn foot(ui: &mut Ui, st: &State, cx: &Cx<'_>, out: &mut Vec<Do>) {
    let (th, cat) = (cx.th, cx.cat);
    let moved = !st.pending.is_empty();
    let ws = st.writes();
    egui::ScrollArea::vertical()
        .id_salt("ai.params.note")
        .max_height(NOTE)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_min_height(NOTE);
            if let Some(why) = &st.refused {
                note(ui, th, true, &cat.tf("ai.params.refused", &[("e", why)]));
            } else if let (true, Err(why)) = (moved, &ws) {
                note(ui, th, false, &cat.t(why));
            } else if st.waiting && st.shown.is_none() {
                kit::caption(ui, th, &cat.t("ai.params.waiting"));
            } else if moved {
                note(ui, th, false, &cat.t("ai.params.unwritten"));
            } else {
                kit::caption(ui, th, &cat.t("ai.params.hint"));
            }
        });
    kit::row_wrapped(ui, |ui| {
        let (apply, reset) = (cat.t("ai.params.apply"), cat.t("ai.params.reset"));
        let on = ws.is_ok() && st.refused.is_none();
        let tip = match &ws {
            Ok(_) if on => cat.t("ai.params.apply.tip"),
            Ok(_) => cat.t("ai.params.apply.refused"),
            Err(why) => cat.t(why),
        };
        if Button::primary(&apply).small().enabled(on).tooltip(&tip, "").show(ui, th).clicked() {
            out.push(Do::Apply);
        }
        let tip = cat.t(if moved { "ai.params.reset.tip" } else { "ai.params.apply.none" });
        if Button::secondary(&reset).small().enabled(moved).tooltip(&tip, "").show(ui, th).clicked() {
            out.push(Do::Reset);
        }
    });
}

/// One slider with its field.
fn control(ui: &mut Ui, st: &State, cx: &Cx<'_>, c: &Ctl, out: &mut Vec<Do>) {
    let (th, cat) = (cx.th, cx.cat);
    let (u, sys) = (c.unit(), units::active_units());
    let label = c.label(cat);
    let now = st.pending.get(&c.key).copied().or(c.value);
    let name = kit::say(ui, th, &label, Role::Body, "text.primary");
    let id = st.id_of(c.key);
    let mut set: Option<f64> = None;
    kit::row(ui, |ui| {
        let w = (ui.available_width() - FIELD_W - space::SM).max(space::XL);
        let base = c.value.unwrap_or_else(|| c.lo.max(0.0));
        let (a, b, step) = track(u, base, c.lo, c.hi, sys);
        // the thumb stays on the track while the field holds a value past its end
        let mut v = shown_of(u, now.unwrap_or(base)).clamp(a, b);
        let mixed = now.is_none();
        let (resp, hit) = ui
            .add_enabled_ui(!mixed, |ui| slider_track(ui, th, id, w, &mut v, (a, b), step))
            .inner;
        resp.labelled_by(name.id)
            .on_hover_text(cat.t("ai.params.slider.tip"))
            .on_disabled_hover_text(cat.t("ai.params.varies.tip"));
        if hit {
            set = Some(model_of(u, v));
        }
        set = field(ui, st, cx, c, now, (id, name.id, &label)).or(set);
    });
    if let Some(v) = set {
        // back on the model's own value is not a change
        let own = c.value.is_some_and(|x| (x - v).abs() <= SAME);
        let next = (!own).then_some(v);
        if next != st.pending.get(&c.key).copied() {
            out.push(Do::Set(c.key, next));
        }
    }
    let ai = st.ai.get(&c.key).copied();
    // both lines stay while the value moves: the rows under it keep their place
    if c.value.is_none() {
        kit::caption(ui, th, &cat.t("ai.params.varies"));
    }
    if let Some(v) = ai {
        kit::caption(ui, th, &cat.tf("ai.params.ai_set", &[("v", &value_text(u, v, sys, cat.lang))]));
    }
    if st.pending.contains_key(&c.key) && c.others() > 0 {
        shared(ui, st, cx, c, out);
    }
}

/// The number field; the value once it is entered. Its unfinished text is kept by egui.
fn field(
    ui: &mut Ui,
    st: &State,
    cx: &Cx<'_>,
    c: &Ctl,
    now: Option<f64>,
    (id, label_id, label): (egui::Id, egui::Id, &str),
) -> Option<f64> {
    let (th, cat) = (cx.th, cx.cat);
    let (u, sys) = (c.unit(), units::active_units());
    let buf_id = id.with(("buf", st.epoch));
    let typed: Option<String> = ui.data(|d| d.get_temp(buf_id));
    let mut buf = typed.unwrap_or_else(|| now.map(|v| field_text(u, v, sys)).unwrap_or_default());
    let bad = !buf.trim().is_empty() && parse_field(u, &buf, sys).is_none();
    let (err, tip) = (cat.t("ai.params.bad_number"), cat.t("ai.params.field.tip"));
    let f = TextField::new(&mut buf)
        .id(id.with("field"))
        .labelled_by(label_id, label)
        .unit(unit_text(u, sys, cat.lang))
        .error(bad)
        .error_text(if bad { &err } else { "" })
        .right_aligned()
        .width(FIELD_W)
        .show(ui, th)
        .response
        .on_hover_text(if bad { &err } else { &tip });
    let end = ui_kit::track_field(ui, &f, &mut buf);
    if matches!(end, FieldEnd::Keep) && f.has_focus() {
        ui.data_mut(|d| d.insert_temp(buf_id, buf));
        return None;
    }
    ui.data_mut(|d| d.remove::<String>(buf_id));
    matches!(end, FieldEnd::Apply).then(|| parse_field(u, &buf, sys)).flatten()
}

/// What happens to the other walls of a shared type: the person says it, there is no default.
fn shared(ui: &mut Ui, st: &State, cx: &Cx<'_>, c: &Ctl, out: &mut Vec<Do>) {
    let (th, cat) = (cx.th, cx.cat);
    let (Key::Layer(t, _), What::Layer { others, stacks, .. }) = (c.key, &c.what) else {
        return;
    };
    if *others > 0 {
        kit::say(ui, th, &cat.plural("ai.params.shared", *others as u64), Role::Body, "text.primary");
    }
    if *stacks > 0 {
        kit::say(ui, th, &cat.plural("ai.params.shared_stacks", *stacks as u64), Role::Body, "text.primary");
    }
    for (s, key, tip) in [
        (Share::All, "ai.params.share_all", "ai.params.share_all.tip"),
        (Share::NewType, "ai.params.share_new", "ai.params.share_new.tip"),
    ] {
        let on = st.share.get(&t) == Some(&s);
        if radio(ui, th, on, &cat.t(key)).on_hover_text(cat.t(tip)).clicked() && !on {
            out.push(Do::Share(t, s));
        }
    }
}

#[cfg(test)]
#[path = "result_params_tests.rs"]
mod tests;
