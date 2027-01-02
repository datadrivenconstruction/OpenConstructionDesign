// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family editor (schema 29): separate tabbed documents in their own window. The definition text is
//! the source of truth (`FamDoc`, its own undo history), a reference-plane sketch with dragging,
//! parameters, a type catalog, constraints, visibility, nesting, value checks (flex).
//! Into the project only via "Load into project": one `run_op` operation, instances are rebuilt.
//! Drafts are saved bypassing the project journal (a document has its own undo history).

pub mod ai_draft;
mod canvas;
pub mod catalog_import;
mod chrome;
pub(crate) mod keep;
pub(crate) mod load_set;
mod overwrite;
mod profile_sketch;
mod tab_strip;
pub(crate) mod size_tables;
pub(crate) mod tabs;
mod view3d;

use crate::fault::Said as _;
use crate::off_why::Why as _;
pub use overwrite::Resume;

use crate::ui_kit as kit;
use std::cell::RefCell;

use ddc_geom::component::doc::FamDoc;
use ddc_geom::component::rig::{self, RigReport};
use ddc_geom::component::rules::{Broken, RuleKind};
use ddc_geom::component::{expr, flex, thumb, Built, Category, Family, Hosting, Lod, Resolved, Value};
use ddc_geom::sketch_solve::Verdict;
use ddc_ui::theme::{ControlSize, Role};
use ddc_ui::widgets::{self, Button};
use ddc_ui::{Catalog, Theme};
use egui::{self, RichText};

use crate::editor::Editor;
use crate::shell::EditorApp;
use crate::ui_kit::KitScroll;

pub const HOSTS: [Hosting; 5] = [
    Hosting::None,
    Hosting::Wall,
    Hosting::Floor,
    Hosting::Ceiling,
    Hosting::Face,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Params,
    Types,
    Tables,
    Constraints,
    Solids,
    Visibility,
    Nested,
    Flex,
    Text,
}

impl Tab {
    pub const ALL: [Tab; 9] = [
        Tab::Params,
        Tab::Types,
        Tab::Tables,
        Tab::Constraints,
        Tab::Solids,
        Tab::Visibility,
        Tab::Nested,
        Tab::Flex,
        Tab::Text,
    ];
    fn short_key(self) -> &'static str {
        match self {
            Tab::Params => "fe.tab.params.short",
            Tab::Types => "fe.tab.types.short",
            Tab::Tables => "fe.tab.tables.short",
            Tab::Constraints => "fe.tab.constraints.short",
            Tab::Solids => "fe.tab.solids.short",
            Tab::Visibility => "fe.tab.visibility.short",
            Tab::Nested => "fe.tab.nested.short",
            Tab::Flex => "fe.tab.flex.short",
            Tab::Text => "fe.tab.text.short",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Tab::Params => "fe.tab.params",
            Tab::Types => "fe.tab.types",
            Tab::Tables => "fe.tab.tables",
            Tab::Constraints => "fe.tab.constraints",
            Tab::Solids => "fe.tab.solids",
            Tab::Visibility => "fe.tab.visibility",
            Tab::Nested => "fe.tab.nested",
            Tab::Flex => "fe.tab.flex",
            Tab::Text => "fe.tab.text",
        }
    }
}

/// Parse, evaluation by the preview type, the sketch and the body of the current text.
#[derive(Default)]
pub struct Eval {
    pub text: String,
    pub ty: Option<String>,
    pub family: Option<Family>,
    pub error: Option<String>,
    pub resolved: Option<Resolved>,
    pub rig: Option<RigReport>,
    pub built: Option<Built>,
}

/// Type and own values of one placed instance.
type Placed = (Vec<(String, Value)>, Vec<(String, Value)>);

#[derive(Default)]
struct Checked {
    found: Vec<Broken>,
    broken: usize,
    unchecked: usize,
}

/// The `rule` check of the shown text, off the UI thread: it starts when the text rests, an
/// outdated run is cancelled, and `pending` marks what is on screen as being checked.
#[derive(Default)]
pub struct RuleCheck {
    key: (String, Option<String>),
    since: f64,
    running: Option<(std::sync::mpsc::Receiver<Checked>, ddc_geom::cancel::Token)>,
    pub broken: Vec<Broken>,
    /// Type and own values of the instances of the edited family placed in the project, and how
    /// many of them the shown text's rules do not hold for.
    pub placed: Vec<Placed>,
    pub placed_broken: usize,
    /// Instances nobody measured: never counted as kept, nor as broken.
    pub placed_unchecked: usize,
    pub pending: bool,
    pub failed: bool,
}

impl RuleCheck {
    const REST_S: f64 = 0.3;

    pub fn poll(&mut self, eval: &Eval, now: f64) {
        use std::sync::mpsc::TryRecvError;
        let has = eval.error.is_none() && eval.family.as_ref().is_some_and(ddc_geom::component::rules::has_rules);
        if self.key.0 != eval.text || self.key.1 != eval.ty {
            self.stop();
            self.key = (eval.text.clone(), eval.ty.clone());
            self.since = now;
            self.failed = false;
            self.pending = has;
        }
        if !has {
            self.stop();
            self.pending = false;
            self.broken.clear();
            (self.placed_broken, self.placed_unchecked) = (0, 0);
            return;
        }
        if !self.pending {
            return;
        }
        match &self.running {
            Some((rx, _)) => match rx.try_recv() {
                Ok(found) => self.finish(found, false),
                Err(TryRecvError::Disconnected) => self.finish(Checked::default(), true),
                Err(TryRecvError::Empty) => {}
            },
            None if now - self.since >= Self::REST_S => {
                let (Some(f), Some(r)) = (eval.family.clone(), eval.resolved.clone()) else { return };
                // the browser has no worker threads: there the check runs where it is
                if cfg!(target_arch = "wasm32") {
                    let found = Self::run(&f, &r, &self.placed);
                    return self.finish(found, false);
                }
                let (tx, rx) = std::sync::mpsc::channel();
                let token = ddc_geom::cancel::Token::new();
                let own = token.clone();
                let placed = self.placed.clone();
                let spawned = crate::jobs::spawn_guarded(
                    "family-rules",
                    move || {
                        let found = ddc_geom::cancel::scope(&own, || Self::run(&f, &r, &placed));
                        let _ = tx.send(found);
                    },
                    |_| {},
                );
                match spawned {
                    Ok(_) => self.running = Some((rx, token)),
                    Err(_) => self.finish(Checked::default(), true),
                }
            }
            None => {}
        }
    }

    /// What the shown values break, and how the placed instances stand.
    fn run(f: &Family, r: &Resolved, placed: &[Placed]) -> Checked {
        use ddc_geom::component::rules::check;
        let found = check(f, r);
        let end = web_time::Instant::now() + ddc_geom::component::rules::LIMIT * 3;
        // (first instance with these values, broken, unchecked)
        let mut known: Vec<(usize, bool, bool)> = vec![];
        let mut out = Checked { found, broken: 0, unchecked: 0 };
        for (i, p) in placed.iter().enumerate() {
            let same = known.iter().find(|k| placed[k.0] == *p).map(|k| (k.1, k.2));
            let (broken, unchecked) = match same {
                Some(k) => k,
                None if ddc_geom::cancel::requested() || web_time::Instant::now() >= end => (false, true),
                None => {
                    let k = f.resolve(&p.0, &p.1).map_or((false, true), |r| {
                        let found = check(f, &r);
                        let broken = found.iter().any(|b| !b.unmeasured);
                        (broken, !broken && !found.is_empty())
                    });
                    known.push((i, k.0, k.1));
                    k
                }
            };
            out.broken += usize::from(broken);
            out.unchecked += usize::from(unchecked);
        }
        out
    }

    fn finish(&mut self, done: Checked, failed: bool) {
        self.running = None;
        self.pending = false;
        (self.broken, self.placed_broken, self.placed_unchecked) = (done.found, done.broken, done.unchecked);
        self.failed = failed;
    }

    fn stop(&mut self) {
        if let Some((_, token)) = self.running.take() {
            token.cancel();
        }
    }
}

impl Drop for RuleCheck {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The error with each bad line, its reason and its fix.
fn named(text: &str, e: ddc_geom::component::FamilyError) -> String {
    let notes = ddc_geom::component::repair::repair(text).notes;
    let l: Vec<String> = notes.iter().take(5).map(|n| n.to_string()).collect();
    if l.is_empty() {
        e.to_string()
    } else {
        l.join("\n")
    }
}

impl Eval {
    pub fn compute(text: &str, ty: Option<&str>) -> Eval {
        let mut e = Eval {
            text: text.to_string(),
            ty: ty.map(str::to_string),
            ..Default::default()
        };
        let f = match Family::parse(text) {
            Ok(f) => f,
            Err(x) => {
                e.error = Some(named(text, x));
                let r = ddc_geom::component::repair::sound(text).and_then(|(f, _)| {
                    let tv = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
                    let r = f.resolve(&tv, &[]).ok()?;
                    Some(f.pictured(&r, f.build_lenient(&r, Lod::Medium).ok()?.0))
                });
                e.built = r;
                return e;
            }
        };
        let tv = ty
            .and_then(|t| f.type_values(t))
            .map(|v| v.to_vec())
            .or_else(|| f.types.first().map(|t| t.values.clone()))
            .unwrap_or_default();
        match f.resolve(&tv, &[]) {
            Err(x) => e.error = Some(x.to_string()),
            Ok(r) => {
                if !f.ext.is_empty_rig() {
                    e.rig = f.rig_report(&r).ok();
                }
                match f.build(&r, Lod::Medium) {
                    Ok(b) => e.built = Some(f.pictured(&r, b)),
                    Err(x) => {
                        e.error = Some(named(text, x));
                        e.built = f.build_lenient(&r, Lod::Medium).ok().map(|b| f.pictured(&r, b.0));
                    }
                }
                e.resolved = Some(r);
            }
        }
        e.family = Some(f);
        e
    }
}

/// Text key of a size no product has after an edit: a length or a body beyond the family limit, a
/// body without volume, a dimension of zero. Looks at the type in view and at the plain defaults,
/// which a type may hide. What does not build at all is the document's own error.
fn size_fault(text: &str, ty: Option<&str>) -> Option<&'static str> {
    use ddc_geom::component::{ext::Cons, validate::Limits, Kind, Shape};
    let f = Family::parse(text).ok()?;
    let max = Limits::default().extent_m;
    let seen = ty.and_then(|t| f.type_values(t)).map(|v| v.to_vec()).or_else(|| f.types.first().map(|t| t.values.clone()));
    for tv in [seen.unwrap_or_default(), vec![]] {
        let Ok(r) = f.resolve(&tv, &[]) else { continue };
        let b = f.build_lenient(&r, Lod::Medium).ok().map(|b| b.0);
        let long = f.params.iter().any(|p| p.kind == Kind::Length && r.num(&p.name).is_some_and(|v| v.abs() > max));
        let d = b.as_ref().filter(|b| !b.parts.is_empty()).map(|b| b.bbox[1] - b.bbox[0]);
        if long || d.is_some_and(|d| d.x.max(d.y).max(d.z) > max) {
            return Some("fam.val.too_large");
        }
        // surface meshes and plant parts have no volume by kind
        let thin = |n: &str| f.solids.iter().any(|s| s.name == n && matches!(s.shape, Shape::Mesh { .. } | Shape::Plant { .. } | Shape::Feature { .. }));
        if b.is_some_and(|b| b.parts.iter().any(|p| !p.void && p.volume <= 1e-12 && !thin(&p.name))) {
            return Some("fam.val.zero_volume");
        }
        let env = |s: &str| r.nums.get(s).copied();
        if f.ext.cons.iter().any(|c| matches!(c, Cons::Dim { value, .. } if value.eval(&env).is_ok_and(|q| q.v <= 1e-9))) {
            return Some("units.err.non_positive");
        }
    }
    None
}

/// Check mode: trial values and a parameter sweep.
#[derive(Default)]
pub struct FlexUi {
    pub trial: Vec<(String, String)>,
    pub last: Option<flex::Outcome>,
    pub param: String,
    /// Sweep bounds in model units (metres, radians).
    pub from: f64,
    pub to: f64,
    pub steps: usize,
    /// Selected row of the trial table.
    pub sel: usize,
    pub series: Vec<(f64, flex::Outcome)>,
    /// The sketch shows the last probe, not the type.
    pub show: bool,
}

/// Tab form fields.
#[derive(Default)]
pub struct Forms {
    pub p_name: String,
    /// Identifier of the parameter picked in the table; `p_name` is the name people read.
    pub p_id: String,
    pub p_kind: usize,
    pub p_inst: bool,
    pub p_val: String,
    pub r_name: String,
    pub r_axis: usize,
    pub r_free: bool,
    pub r_val: String,
    pub c_kind: usize,
    pub c_val: String,
    pub c_a: String,
    pub c_b: String,
    pub c_list: String,
    pub l_name: String,
    pub l_x: String,
    pub l_y: String,
    pub l_angle: String,
    pub k_solid: String,
    pub k_clause: String,
    pub k_arg: usize,
    pub k_ref: String,
    pub s_kind: usize,
    pub s_name: String,
    pub s_json: String,
    /// Solid form bounds in model units (metres, radians).
    pub s_a: f64,
    pub s_b: f64,
    /// Name of the selected solid definition.
    pub s_sel: String,
    pub vis: Vec<(String, String)>,
    pub vis_for: String,
    pub vis_sel: Option<usize>,
    pub vis_always: bool,
    pub vis_cond: String,
    pub n_name: String,
    pub n_child: String,
    pub n_type: String,
    pub n_param: String,
    pub n_by_param: bool,
    pub n_at: String,
    pub n_rot: String,
    pub n_set: String,
    pub o: [String; 3],
    pub csv: String,
    /// Type catalog import waiting for Apply.
    pub csv_preview: Option<catalog_import::Preview>,
    /// Why the box text was refused, kept with that text.
    pub csv_error: Option<(String, String)>,
    /// Tables tab.
    pub tb: size_tables::Panel,
    pub raw: String,
    pub raw_for: String,
}

pub struct Session {
    /// Stable identity of the document for the life of the window.
    pub serial: u64,
    pub doc: FamDoc,
    /// The project family the document is linked to.
    pub family: Option<i64>,
    pub draft: Option<i64>,
    /// The assistant's draft: what it is compared with and its report.
    pub ai: Option<ai_draft::Meta>,
    pub tab: Tab,
    /// (error?, text) of the last edit.
    pub msg: Option<(bool, String)>,
    pub eval: Eval,
    pub rules: RuleCheck,
    pub ty: Option<String>,
    pub view: canvas::View,
    pub f: Forms,
    pub flex: FlexUi,
    pub overwrite_types: bool,
    /// Profile sketch of the Solids tab (own undo history).
    pub psk: profile_sketch::Panel,
    thumb: Option<(String, egui::TextureHandle)>,
    view3d: view3d::State,
}

impl Session {
    pub fn new(doc: FamDoc, family: Option<i64>) -> Self {
        Self {
            serial: NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            doc,
            family,
            draft: None,
            ai: None,
            tab: Tab::default(),
            msg: None,
            eval: Eval::default(),
            rules: RuleCheck::default(),
            ty: None,
            view: canvas::View::default(),
            f: Forms {
                p_val: "100mm".into(),
                r_val: "0mm".into(),
                k_clause: "rect".into(),
                s_json: "{\"closed\": true, \"pts\": [[0, 0, 0], [0.5, 0, 0], [0.5, 0.5, 0], [0, 0.5, 0]]}".into(),
                s_b: 0.5,
                n_at: "0, 0, 0".into(),
                o: ["0".into(), "0".into(), "0".into()],
                ..Default::default()
            },
            flex: FlexUi {
                steps: 10,
                ..Default::default()
            },
            overwrite_types: false,
            psk: profile_sketch::Panel::default(),
            thumb: None,
            view3d: Default::default(),
        }
    }

    pub fn name(&self) -> String {
        self.eval
            .family
            .as_ref()
            .map(|f| f.name.clone())
            .unwrap_or_else(|| {
                let t = self.doc.text();
                t.lines()
                    .find_map(|l| l.trim().strip_prefix("family "))
                    .unwrap_or("?")
                    .trim()
                    .to_string()
            })
    }

    /// Recompute after a text edit or a preview type change.
    pub fn refresh(&mut self) {
        if self.eval.text != self.doc.text() || self.eval.ty != self.ty {
            self.eval = Eval::compute(self.doc.text(), self.ty.as_deref());
            // a probe tells about the text and type it ran on
            self.flex.last = None;
            self.flex.series.clear();
        }
    }

    /// Takes the local repair of the text as one undo step and names every change.
    pub fn repair(&mut self) {
        let fixed = ddc_geom::component::repair::repair(self.doc.text());
        let said: Vec<String> = fixed.notes.iter().map(|n| n.to_string()).collect();
        self.msg = Some(match self.doc.set_text(fixed.text) {
            Ok(()) => (!fixed.ok, said.join("\n")),
            Err(e) => (true, e.to_string()),
        });
        if let Some(m) = &mut self.ai {
            m.touched();
        }
        self.refresh();
    }

    /// Result of a document edit: an error stays in the message line, the document is unchanged.
    pub fn apply(&mut self, cat: &Catalog, r: Result<(), ddc_geom::component::FamilyError>) {
        self.msg = match r {
            Ok(()) => size_fault(self.doc.text(), self.ty.as_deref()).map(|k| {
                let hint = if k.starts_with("fam.val.") { format!(". {}", cat.t(&format!("{k}.hint"))) } else { String::new() };
                (true, cat.t(k) + &hint)
            }),
            Err(e) => Some((true, cat.tf("fe.err.edit", &[("msg", &e.in_words())]))),
        };
        self.refresh();
    }

    /// Text typed in the Text tab and not applied yet.
    fn typed(&self) -> bool {
        !self.f.raw_for.is_empty() && self.f.raw_for == self.doc.text() && self.f.raw != self.f.raw_for
    }

    /// Unloaded edits, applied or only typed.
    fn edited(&self) -> bool {
        self.doc.dirty || self.typed()
    }

    /// Applies the typed text before anything reads the document; Err leaves it where it is.
    fn settle(&mut self) -> Result<(), String> {
        if !self.typed() {
            return Ok(());
        }
        if let Err(e) = ddc_geom::component::ddcf::check(&self.f.raw) {
            return Err(e.to_string());
        }
        self.doc.set_text(self.f.raw.clone()).map_err(|e| e.to_string())?;
        self.f.raw = self.doc.text().to_string();
        self.f.raw_for = self.f.raw.clone();
        self.refresh();
        Ok(())
    }

    /// Ctrl+Z (`redo` false) or Ctrl+Y. One rule: inside the sketch panel the key belongs to
    /// the sketch history, elsewhere to the family document; an empty sketch history never
    /// falls through to the document.
    pub fn undo_key(&mut self, redo: bool, in_sketch: bool) -> bool {
        if in_sketch {
            return if redo { self.psk.redo() } else { self.psk.undo() };
        }
        // the typed text becomes a step of its own, so undo never drops it
        if self.settle().is_err() {
            return false;
        }
        let r = if redo { self.doc.redo() } else { self.doc.undo() };
        self.refresh();
        r
    }
}

/// Close request waiting for an answer. A tab is named by its document serial, never by
/// its index, so the question stays with the same family when tabs shift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Tab(u64),
    Window,
}

/// Answer to the close question; Keep is the default and the Esc key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Load,
    Discard,
    Keep,
}

static NEXT_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A load that waits for the checks of its families.
#[derive(Debug)]
pub struct Held {
    id: u64,
    q: overwrite::OwAsk,
    /// Its families had edits when it was asked for.
    dirty: bool,
    /// How its own checks ended; `false`: they were stopped.
    end: Option<bool>,
}

/// Documents and the active tab (UI thread).
#[derive(Default)]
pub struct State {
    pub docs: Vec<Session>,
    pub active: usize,
    pub open: bool,
    /// Window rect and layer of the last frame: undo keys over it belong to the editor.
    pub win: Option<(egui::Rect, egui::LayerId)>,
    /// Undo keys taken from the shell this frame (`true` = redo).
    pub keys: Vec<bool>,
    pub ask: Option<Ask>,
    /// Serial of the document whose draft name is held by another draft (save is pending).
    pub clash: Option<u64>,
    /// Load waiting for the "replace project type values" answer.
    pub ow: Option<overwrite::OwAsk>,
    /// How the overwrite question raised by the project's Save ended; read by `project_answer`.
    pub resume: Option<overwrite::Resume>,
    /// Loads whose families are still checked, in the order they were asked for.
    pub held: Vec<Held>,
    /// Project lists and the model revision they were read at (no SQL on every frame).
    pub project: Project,
    pub project_rev: Option<(u64, u64)>,
    /// The name typed for a new family; `Some` while its dialog is open.
    pub naming: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// `Some(redo)` for Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y presses.
fn undo_press(e: &egui::Event) -> Option<bool> {
    let egui::Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = e
    else {
        return None;
    };
    if !modifiers.command || modifiers.alt {
        return None;
    }
    match key {
        egui::Key::Z => Some(modifiers.shift),
        egui::Key::Y if !modifiers.shift => Some(true),
        _ => None,
    }
}

/// Removes undo presses from the input; repeats are removed but not returned.
fn take_undo_keys(i: &mut egui::InputState) -> Vec<bool> {
    let mut out = vec![];
    i.events.retain(|e| match undo_press(e) {
        Some(redo) => {
            if !matches!(e, egui::Event::Key { repeat: true, .. }) {
                out.push(redo);
            }
            false
        }
        None => true,
    });
    out
}

fn focus_inside(ctx: &egui::Context, r: egui::Rect) -> bool {
    ctx.memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .is_some_and(|w| r.contains_rect(w.rect))
}

fn pointer_in(ctx: &egui::Context, r: egui::Rect) -> bool {
    ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| r.contains(p))
}

/// Called by the shell before its shortcuts: while the pointer or focus is in the editor
/// window, Ctrl+Z/Ctrl+Y belong to it and never reach the project undo. A text field being
/// edited keeps its own undo.
pub fn grab_keys(ctx: &egui::Context) {
    with(|st| {
        let Some((rect, layer)) = st.win.filter(|_| st.open) else {
            return;
        };
        if crate::shell::pane_focus::keys_taken(ctx) {
            return;
        }
        if st.ask.is_some() || st.ow.is_some() {
            ctx.input_mut(take_undo_keys);
            return;
        }
        let over = ctx
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| rect.contains(p) && ctx.layer_id_at(p) == Some(layer));
        if over || focus_inside(ctx, rect) {
            let k = ctx.input_mut(take_undo_keys);
            st.keys.extend(k);
        }
    });
}

/// A document that would lose work when dropped: unloaded edits or a sketch.
fn needs_ask(d: &Session) -> bool {
    d.edited() || !d.psk.is_empty()
}

fn pos(st: &State, serial: u64) -> Option<usize> {
    st.docs.iter().position(|d| d.serial == serial)
}

/// Tab close: a document with unloaded edits or a sketch asks first, a clean one closes at once.
fn close_tab(st: &mut State, i: usize) {
    if i >= st.docs.len() {
        return;
    }
    if needs_ask(&st.docs[i]) {
        st.ask = Some(Ask::Tab(st.docs[i].serial));
        return;
    }
    st.docs.remove(i);
    st.active = st.active.min(st.docs.len().saturating_sub(1));
    if st.docs.is_empty() {
        st.open = false;
    }
}

/// Window close: asks once while any family has unloaded edits or a sketch.
fn close_window(st: &mut State) {
    if st.docs.iter().any(needs_ask) {
        st.open = true;
        st.ask = Some(Ask::Window);
    } else {
        st.open = false;
    }
}

/// Puts the documents at the given indices into the project as one undo step, all or none;
/// Err is the index of the refused family.
type Load<'a> = dyn FnMut(&mut [Session], &[usize]) -> Result<(), usize> + 'a;

/// Indices of the documents with unloaded edits, in tab order.
fn dirty_ix(st: &State) -> Vec<usize> {
    (0..st.docs.len()).filter(|&i| st.docs[i].edited()).collect()
}

/// Answer to the close question. `load` commits documents to the project; a document is
/// closed only after the model took it.
fn answer(st: &mut State, choice: Choice, load: &mut Load<'_>) {
    let Some(a) = st.ask.take() else {
        return;
    };
    let shown = match a {
        Ask::Tab(sn) => pos(st, sn),
        Ask::Window => st.docs.iter().position(needs_ask),
    };
    match (choice, a) {
        (Choice::Keep, _) => {
            if let Some(i) = shown {
                if !st.docs[i].psk.is_empty() {
                    st.docs[i].tab = Tab::Solids;
                }
                st.active = i;
            }
        }
        (Choice::Discard, Ask::Tab(_)) => {
            if let Some(i) = shown {
                st.docs.remove(i);
            }
        }
        (Choice::Discard, Ask::Window) => {
            st.docs.retain(|d| !d.edited());
            for d in &mut st.docs {
                d.psk = profile_sketch::Panel::default();
            }
            st.open = false;
        }
        (Choice::Load, Ask::Tab(_)) => {
            if let Some(i) = shown {
                if load(&mut st.docs, &[i]).is_ok() {
                    st.docs.remove(i);
                } else {
                    st.active = i;
                }
            }
        }
        (Choice::Load, Ask::Window) => {
            // all edited families in one step: a refusal loads none and keeps the window open
            let dirty = dirty_ix(st);
            if let Err(i) = load(&mut st.docs, &dirty) {
                st.active = i;
                return;
            }
            for d in &mut st.docs {
                d.psk = profile_sketch::Panel::default();
            }
            st.open = false;
        }
    }
    st.active = st.active.min(st.docs.len().saturating_sub(1));
    if st.docs.is_empty() {
        st.open = false;
    }
}

fn ask_modal(ctx: &egui::Context, th: &Theme, cat: &Catalog, st: &mut State) -> Option<Choice> {
    let a = st.ask?;
    let (body, title, dirty) = match a {
        Ask::Tab(sn) => {
            let Some(d) = st.docs.iter().find(|d| d.serial == sn) else {
                st.ask = None; // the family is gone; nothing to ask about
                return None;
            };
            if d.doc.dirty {
                let name = d.name();
                (cat.tf("profile_sketch.ask.body_dirty", &[("name", &name)]), "profile_sketch.ask.title_dirty", true)
            } else {
                (cat.tf("profile_sketch.ask.body", &[("name", &d.name())]), "profile_sketch.ask.title", false)
            }
        }
        Ask::Window => {
            let names = dirty_names(st);
            if names.is_empty() {
                (cat.t("profile_sketch.ask.body_window").to_string(), "profile_sketch.ask.title", false)
            } else {
                (
                    cat.tf("profile_sketch.ask.body_window_dirty", &[("names", &names.join(", "))]),
                    "profile_sketch.ask.title_dirty",
                    true,
                )
            }
        }
    };
    let mut pick = None;
    let m = kit::modal_dialog("profile_sketch.ask", ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_TOOL);
        kit::modal_title(ui, cat.t(title));
        ui.label(RichText::new(body).color(th.c("text.secondary")));
        kit::dialog_footer(ui, |ui| {
            if kit::primary_action(ui, cat.t("profile_sketch.ask.keep"), None) {
                pick = Some(Choice::Keep);
            }
            if dirty && kit::primary_click(ui, cat.t("profile_sketch.ask.load"), None) {
                pick = Some(Choice::Load);
            }
            let discard = if dirty {
                "profile_sketch.ask.discard_changes"
            } else {
                "profile_sketch.ask.discard"
            };
            if kit::confirm_danger_button(ui, cat.t(discard), true).clicked() {
                pick = Some(Choice::Discard);
            }
        });
    });
    // Esc or a click on the backdrop keeps editing
    if pick.is_none() && m.should_close() {
        pick = Some(Choice::Keep);
    }
    pick
}

/// Text that does not parse stays typed; the load that follows refuses it with the reason.
fn settle_all(st: &mut State) {
    for d in &mut st.docs {
        let _ = d.settle();
    }
}

/// Names of the families with unloaded edits, in tab order.
fn dirty_names(st: &State) -> Vec<String> {
    st.docs
        .iter()
        .filter(|d| d.edited())
        .map(|d| d.name())
        .collect()
}

/// Families a project close or swap would lose (unloaded edits or a sketch), in tab order.
pub fn draft_names() -> Vec<String> {
    STATE.with(|s| s.try_borrow().map_or_else(|_| vec![], |st| draft_list(&st)))
}

fn draft_list(st: &State) -> Vec<String> {
    st.docs.iter().filter(|d| needs_ask(d)).map(|d| d.name()).collect()
}

/// Another project is open: families and drafts are numbered from the start in every file, so
/// a tab that stays is an unsaved document there.
pub(crate) fn unlink_docs() {
    with(|st| {
        for d in &mut st.docs {
            (d.family, d.draft) = (None, None);
        }
        st.clash = None;
    });
}

/// Discard on the project question: the same drop as Discard on the window question.
pub fn discard_drafts() {
    with(drop_drafts);
}

fn drop_drafts(st: &mut State) {
    st.ask = None;
    // the dropped edits were what the overwrite question or the waiting load was about
    st.ow = None;
    st.held.clear();
    st.resume = None;
    st.docs.retain(|d| !d.edited());
    for d in &mut st.docs {
        d.psk = profile_sketch::Panel::default();
    }
    st.active = st.active.min(st.docs.len().saturating_sub(1));
    if st.docs.is_empty() {
        st.open = false;
    }
}

/// Drops the sketches, as Load on the window question does: called only once the project save
/// that followed `save_drafts` succeeded (or had nothing to write).
pub fn drop_sketches() {
    with(|st| {
        for d in &mut st.docs {
            d.psk = profile_sketch::Panel::default();
        }
    });
}

/// Save on the project question: loads every edited family into the model; sketches stay
/// until `drop_sketches`. One undo step for all; a refusal loads none, shows that family and
/// returns false. Values it would replace are asked in the window first (`asks_overwrite`):
/// false then too, and the answer comes through `project_answer`.
pub fn save_drafts(ed: &mut Editor, cat: &Catalog) -> bool {
    // taken out like `windows` does: the model op never runs under the state borrow
    let mut st = with(std::mem::take);
    st.resume = None;
    settle_all(&mut st);
    // replacing project type values is asked in the window first, never done silently
    if let Some(mut q) = close_overwrites(&ed.model, &st, Ask::Window) {
        q.then = overwrite::Then::Project;
        st.active = pos(&st, q.first).unwrap_or(st.active);
        st.open = true;
        st.ask = None;
        st.ow = Some(q);
        with(|s| *s = st);
        return false;
    }
    let q = overwrite::OwAsk::plain(overwrite::Then::Project, 0);
    if waits(ed, cat, &mut st, &q) {
        st.open = true;
        with(|s| *s = st);
        return false;
    }
    let ok = load_all(&mut st, &mut |d, w| load_set::load_set(ed, cat, d, w));
    with(|s| *s = st);
    ok
}

/// The documents the load `q` writes.
fn docs_of(st: &State, q: &overwrite::OwAsk) -> Vec<usize> {
    match q.then {
        overwrite::Then::Load(sn) | overwrite::Then::Close(Ask::Tab(sn)) => pos(st, sn).into_iter().collect(),
        overwrite::Then::Close(Ask::Window) | overwrite::Then::Project => dirty_ix(st),
    }
}

/// The families of the load `q` are still checked: `true`, and the load goes on by itself
/// (`windows`) once they are. Nothing is written until then.
fn waits(ed: &Editor, cat: &Catalog, st: &mut State, q: &overwrite::OwAsk) -> bool {
    // asked for again while it waits: the one that waits loads the text as it is then
    if st.held.iter().any(|h| h.q.then == q.then) {
        return true;
    }
    let which = docs_of(st, q);
    let dirty = which.iter().any(|&i| st.docs[i].doc.dirty);
    let id = NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let names: Vec<String> = which.iter().map(|&i| st.docs[i].name()).collect();
    let checks = load_set::checks(&ed.model, &st.docs, &which);
    let on = crate::family_load::later_or(&names.join(", "), checks, move |_, whole| {
        with(|s| {
            if let Some(h) = s.held.iter_mut().find(|h| h.id == id) {
                h.end = Some(whole);
            }
        });
    });
    if on {
        let text = |n: &str| cat.tf("ux_library.loading", &[("file", n), ("stage", &cat.t("ux_library.stage.check"))]);
        for &i in &which {
            st.docs[i].msg = Some((false, text(&st.docs[i].name())));
        }
        st.held.push(Held { id, q: q.clone(), dirty, end: None });
    }
    on
}

/// Runs the load `q`, its question answered: at once, or when its families are checked.
fn go(ed: &mut Editor, cat: &Catalog, st: &mut State, q: overwrite::OwAsk) {
    if !waits(ed, cat, st, &q) {
        confirm_overwrite(st, q, true, &mut |d, w| load_set::load_set(ed, cat, d, w));
    }
}

/// Loads whose own checks have ended go on, or are dropped with every edit kept; the others wait.
fn go_held(ed: &mut Editor, cat: &Catalog) {
    let ended = |s: &mut State| s.held.iter().position(|h| h.end.is_some()).map(|i| s.held.remove(i));
    while let Some(Held { q, dirty, end, .. }) = with(ended) {
        let mut st = with(std::mem::take);
        let which = docs_of(&st, &q);
        // another load wrote the same edits first: only the closing is left to do
        let written = dirty && which.iter().all(|&i| !st.docs[i].doc.dirty);
        // a question that is up stays up
        let ask = st.ask.take();
        if !written {
            for i in which {
                st.docs[i].msg = None;
            }
        }
        match end == Some(true) {
            true if written => confirm_overwrite(&mut st, q, true, &mut |_, _| Ok(())),
            true => go(ed, cat, &mut st, q),
            false => confirm_overwrite(&mut st, q, false, &mut |_, _| Ok(())),
        }
        st.ask = st.ask.take().or(ask);
        with(|s| *s = st);
    }
}

/// The project's Save stopped on the overwrite question, which the family window now shows.
pub fn asks_overwrite() -> bool {
    with(|st| asks_project(st))
}

fn asks_project(st: &State) -> bool {
    st.ow.iter().chain(st.held.iter().map(|h| &h.q)).any(|q| q.then == overwrite::Then::Project)
}

/// The project's Save waits for families that are still checked, not for an answer.
pub fn waits_for_checks() -> bool {
    with(|st| st.held.iter().any(|h| h.q.then == overwrite::Then::Project))
}

/// How that question ended; None while it is still shown. A question gone without an answer
/// counts as Back, so the project action never runs unasked.
pub fn project_answer() -> Option<Resume> {
    with(|st| {
        if asks_project(st) {
            None
        } else {
            Some(st.resume.take().unwrap_or(Resume::Back))
        }
    })
}

/// The overwrite question for Load on a close question; `None` when no value changes.
fn close_overwrites(m: &ddc_model::Model, st: &State, a: Ask) -> Option<overwrite::OwAsk> {
    let docs = st.docs.iter().filter(|d| match a {
        Ask::Tab(sn) => d.serial == sn,
        Ask::Window => d.doc.dirty,
    });
    let then = overwrite::Then::Close(a);
    overwrite::ask(docs, then, &mut |def| m.type_overwrites(def).unwrap_or_default())
}

/// Answer to the overwrite question: Replace runs the waiting load, Back shows the family and
/// leaves the model as it was. The project's question learns the end through `st.resume`.
fn confirm_overwrite(st: &mut State, a: overwrite::OwAsk, yes: bool, load: &mut Load<'_>) {
    if !yes {
        st.active = pos(st, a.first).unwrap_or(st.active);
        if a.then == overwrite::Then::Project {
            st.resume = Some(Resume::Back);
        }
        return;
    }
    match a.then {
        overwrite::Then::Load(sn) => {
            if let Some(i) = pos(st, sn) {
                st.active = i;
                let _ = load(&mut st.docs, &[i]);
            }
        }
        overwrite::Then::Close(q) => {
            st.ask = Some(q);
            answer(st, Choice::Load, load);
        }
        overwrite::Then::Project => {
            // the window stays: sketches go only once the project file is written
            let ok = load_all(st, load);
            st.resume = Some(if ok { Resume::Go } else { Resume::Refused });
        }
    }
}

fn load_all(st: &mut State, load: &mut Load<'_>) -> bool {
    let dirty = dirty_ix(st);
    match load(&mut st.docs, &dirty) {
        Ok(()) => true,
        Err(i) => {
            st.active = i;
            st.open = true;
            false
        }
    }
}

/// A constant expression with its dimension: a bare number is still to be read in project units.
pub(crate) fn parse_quantity(s: &str) -> Result<expr::Q, String> {
    expr::parse(s.trim())
        .map_err(|e| e.to_string())?
        .eval(&|_| None)
}

/// Opens the window; with no document open it offers recent families, open and new.
fn open_editor(_app: &mut EditorApp) {
    with(|s| s.open = true);
}

/// Opens the project family `id` in the family editor (its open tab if there is one).
pub(crate) fn open_family(app: &mut EditorApp, id: i64) {
    let Ok(def) = app.ed.model.family_def(id) else {
        return;
    };
    with(|s| {
        s.open = true;
        if let Some(i) = s.docs.iter().position(|d| d.family == Some(id)) {
            s.active = i;
            return;
        }
        s.docs.push(Session::new(FamDoc::new(def), Some(id)));
        s.active = s.docs.len() - 1;
    });
}

/// A blank family by the typed name (spaces become `_`); `None` for an empty name.
fn blank_named(name: &str) -> Option<FamDoc> {
    let name = name.trim().replace(char::is_whitespace, "_");
    (!name.is_empty()).then(|| FamDoc::blank(&name, Category::Generic, Hosting::None))
}

/// Asks for the name first; the document opens once it is given.
fn ask_name(st: &mut State) {
    st.naming = Some(String::new());
}

/// The new family by `name` as the active document; false for an empty name.
fn create_named(st: &mut State, name: &str) -> bool {
    let Some(d) = blank_named(name) else {
        return false;
    };
    st.naming = None;
    st.docs.push(Session::new(d, None));
    st.active = st.docs.len() - 1;
    true
}

fn new_family(_app: &mut EditorApp) {
    with(|s| {
        s.open = true;
        ask_name(s);
    });
}

/// The name dialog of a new family.
fn name_modal(ctx: &egui::Context, th: &Theme, cat: &Catalog, st: &mut State) {
    let Some(mut name) = st.naming.take() else {
        return;
    };
    let mut done = None;
    let m = kit::modal_dialog("fe.name", ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_TOOL);
        kit::modal_title(ui, cat.t("fe.name.title"));
        ui.label(RichText::new(cat.t("fe.name.label")).color(th.c("text.secondary")));
        let r = ui.add(egui::TextEdit::singleline(&mut name).id(egui::Id::new("fe.name.edit")).desired_width(f32::INFINITY));
        // only while nothing holds the keys: Tab must be able to leave the field
        if !r.lost_focus() && ui.memory(|m| m.focused().is_none()) {
            r.request_focus();
        }
        let label = cat.t("fe.name.label");
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, &label));
        let enter = crate::ui_kit::enter_left(ui, &r);
        let empty = blank_named(&name).is_none();
        let why = cat.t("fe.name.empty");
        kit::dialog_footer(ui, |ui| {
            if kit::primary_action(ui, cat.t("fe.name.create"), empty.then_some(why.as_str())) || enter && !empty {
                done = Some(true);
            }
            if kit::cancel_button(ui, cat.t("fe.name.cancel")).clicked() {
                done = Some(false);
            }
        });
    });
    if done.is_none() && m.should_close() {
        done = Some(false);
    }
    match done {
        Some(true) => {
            create_named(st, &name);
        }
        Some(false) => {}
        None => st.naming = Some(name),
    }
}

/// With no document open: the project's families and drafts, newest first, and a new family.
fn start(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, project: &Project, acts: &mut Vec<Action>) {
    ui.add_space(ddc_ui::theme::space::SM);
    kit::modal_title(ui, cat.t("fe.start.title"));
    if Button::primary(&cat.t("fe.start.new")).show(ui, th).clicked() {
        acts.push(Action::New);
    }
    if project.families.is_empty() && project.drafts.is_empty() {
        kit::empty_note(ui, cat.t("fe.empty"), None);
        return;
    }
    ui.add_space(ddc_ui::theme::space::SM);
    ui.label(RichText::new(cat.t("fe.start.recent")).font(th.font(Role::Caption)).color(th.c("text.secondary")));
    let drafts = project.drafts.iter().rev().map(|(id, n, _)| (Action::OpenDraft(*id), n));
    let families = project.families.iter().rev().map(|(id, n)| (Action::OpenFamily(*id), n));
    for (a, n) in drafts.chain(families).take(START_ROWS) {
        if Button::quiet(n).show(ui, th).clicked() {
            acts.push(a);
        }
    }
}

/// Rows of the start list; the rest is in the open menu of the tab strip.
const START_ROWS: usize = 8;

fn open_flex(app: &mut EditorApp) {
    open_editor(app);
    with(|s| {
        if let Some(d) = s.docs.get_mut(s.active) {
            d.tab = Tab::Flex;
        }
    });
}

#[cfg(test)]
pub(crate) fn open_for_layout(app: &mut EditorApp) {
    open_editor(app);
    with(|s| {
        if s.docs.is_empty() {
            create_named(s, &app.sh.cat.t("fe.new_name"));
        }
    });
}

#[cfg(test)]
pub(crate) use overwrite::layout_project_modal;

/// The name question of a new family alone, for the layout contract.
#[cfg(test)]
pub(crate) fn layout_name_modal(ctx: &egui::Context, cat: &Catalog) {
    let th = ddc_ui::theme::of(ctx);
    with(|st| {
        st.naming.get_or_insert_with(String::new);
        name_modal(ctx, &th, cat, st);
    });
}

pub fn register(app: &mut EditorApp) {
    app.register_command("mgr.family_editor", open_editor);
    app.register_command("mgr.family_new", new_family);
    app.register_command("mgr.family_flex", open_flex);
}

/// Window actions that need the model (run after drawing).
pub enum Action {
    Load,
    SaveDraft,
    OpenFamily(i64),
    OpenDraft(i64),
    Embed(i64),
    New,
    Close(usize),
}

/// Project lists for the window: families and drafts.
#[derive(Clone, Debug, Default)]
pub struct Project {
    pub families: Vec<(i64, String)>,
    pub drafts: Vec<(i64, String, Option<i64>)>,
    /// Project units: a catalog length with no unit in its header is read in these.
    pub imperial: bool,
}

impl Project {
    pub fn length_unit(&self) -> &'static str {
        if self.imperial {
            "in"
        } else {
            "mm"
        }
    }
}

/// The editor window; called every frame from `panel_docks`.
/// `--family-draft demo`: a draft of the assistant that edits the project's table, with the six
/// changed statements and one finding in its report.
/// Opens `text` with its 3D view, for `dim-demo`.
pub(crate) fn open_3d(text: &str) -> Result<(), String> {
    let doc = ddc_geom::component::doc::FamDoc::new(text);
    doc.family().map_err(|e| e.to_string())?;
    with(|st| {
        let mut s = Session::new(doc, None);
        s.view3d.open = true;
        st.open = true;
        st.docs.push(s);
        st.active = st.docs.len() - 1;
    });
    Ok(())
}

pub(crate) fn hold_3d(f: impl FnOnce(&mut crate::dim_drag::DimDrag) -> Result<(), String>) -> Result<(), String> {
    with(|st| match st.docs.get_mut(st.active) {
        Some(s) => f(&mut s.view3d.dims),
        None => Err("no family is open".into()),
    })
}

pub(crate) fn hold_joint_3d(share: f64) -> Result<(), String> {
    with(|st| match st.docs.get_mut(st.active) {
        Some(s) => s.view3d.joints.hold(share),
        None => Err("no family is open".into()),
    })
}

pub fn demo_draft(app: &mut EditorApp) -> Result<(), String> {
    const BASE: &str = "family Table
category furniture
param Width length type 1200mm
param Depth length type 600mm
param Height length type 740mm
ref Left x = -Width / 2
ref Right x = Width / 2
ref Front y = -Depth / 2
ref Back y = Depth / 2
type \"1200x600\" Width=1200mm
extrude Top rect(Left, Front, Right, Back) z(Height - 40mm, Height)
extrude LegA rect(Left, Front, Left + 50mm, Front + 50mm) z(0, Height - 40mm)
";
    let new = BASE
        .replace("Width length type 1200mm", "Width length type 1400mm")
        .replace("Depth length type 600mm", "Depth length type 800mm")
        .replace("Height - 40mm, Height)", "Height - 30mm, Height)")
        .replace("Left + 50mm, Front + 50mm) z(0, Height - 40mm)", "Left + 60mm, Front + 60mm) z(0, Height - 30mm)")
        + "param Overhang length type 30mm
extrude Rail rect(Left, Front, Right, Rear) z(0, 20mm)
";
    app.ed.model.load_family(BASE).map_err(|e| e.to_string())?;
    let drafts = vec![("Table".to_string(), new, Some("Table".to_string()), (2u32, 3100u64))];
    with(|st| ai_draft::open(st, &app.ed, drafts));
    Ok(())
}

pub fn windows(ctx: &egui::Context, app: &mut EditorApp) {
    crate::ai::ui::answer_family_offer(ctx);
    let offered = crate::ai::ui::take_family_drafts();
    if !offered.is_empty() {
        with(|st| ai_draft::open(st, &app.ed, offered));
    }
    go_held(&mut app.ed, &app.sh.cat);
    if !with(|s| s.open) {
        return;
    }
    let mut st = with(std::mem::take);
    let pkey = app.ed.cache_key();
    if st.project_rev != Some(pkey) {
        st.project = Project {
            families: app.ed.model.families().unwrap_or_default(),
            drafts: app.ed.model.fam_docs().unwrap_or_default(),
            imperial: false,
        };
        st.project_rev = Some(pkey);
    }
    st.project.imperial = app.ed.tool.units == crate::units::Units::Imperial;
    let project = std::mem::take(&mut st.project);
    if let Some(s) = st.docs.get_mut(st.active) {
        // read where the model is at hand, and only when the text to check has changed
        if s.rules.key.0 != s.doc.text() || s.rules.key.1 != s.ty {
            s.rules.placed = s
                .family
                .zip(Family::parse(s.doc.text()).ok())
                .and_then(|(id, f)| app.ed.model.family_instance_values(id, &f).ok())
                .unwrap_or_default();
        }
    }
    let keys = std::mem::take(&mut st.keys);
    if let Some(s) = st.docs.get_mut(st.active) {
        let in_sketch = s
            .psk
            .area
            .is_some_and(|r| pointer_in(ctx, r) || focus_inside(ctx, r));
        for redo in keys {
            s.undo_key(redo, in_sketch);
        }
    }
    for d in &mut st.docs {
        d.psk.area = None;
    }
    if ai_draft::pump_all(&mut st.docs, ctx.cumulative_pass_nr() as usize) {
        ctx.request_repaint();
    }
    let mut acts = vec![];
    let mut open = true;
    let cat = &app.sh.cat;
    let th = &app.sh.theme;
    let shown = kit::Dialog::new(
        "family_editor",
        cat.t("fe.title"),
        kit::DialogSize::Workspace,
    ).left_to_right("drawing")
    .open(&mut open)
    .collapsible(true)
    .show(ctx, |ui| body(ui, th, cat, &mut st, &project, &mut acts));
    st.win = shown.map(|r| (r.response.rect, r.response.layer_id));
    if !open && st.ask.is_none() {
        close_window(&mut st);
    }
    st.project = project;
    // drafts are written bypassing the journal (the revision does not change): lists are re-read after actions
    if !acts.is_empty() {
        st.project_rev = None;
    }
    for a in acts {
        if let Some(s) = st.docs.get_mut(st.active) {
            let _ = s.settle();
        }
        act(&mut app.ed, &app.sh.cat, &mut st, a);
    }
    if let Some(c) = ask_modal(ctx, &app.sh.theme, &app.sh.cat, &mut st) {
        let close = st.ask.filter(|_| c == Choice::Load);
        if close.is_some() {
            settle_all(&mut st);
        }
        let q = close.and_then(|a| close_overwrites(&app.ed.model, &st, a));
        if let Some(q) = q {
            st.ask = None;
            st.ow = Some(q);
        } else {
            let (ed, cat) = (&mut app.ed, &app.sh.cat);
            match st.ask {
                Some(a) if c == Choice::Load => {
                    st.ask = None;
                    go(ed, cat, &mut st, overwrite::OwAsk::plain(overwrite::Then::Close(a), 0));
                }
                _ => answer(&mut st, c, &mut |d, w| load_set::load_set(ed, cat, d, w)),
            }
        }
    }
    let yes = st.ow.as_ref().and_then(|q| overwrite::modal(ctx, &app.sh.theme, &app.sh.cat, q));
    if let Some(yes) = yes {
        if let Some(q) = st.ow.take() {
            let (ed, cat) = (&mut app.ed, &app.sh.cat);
            match yes {
                true => go(ed, cat, &mut st, q),
                false => confirm_overwrite(&mut st, q, false, &mut |_, _| Ok(())),
            }
        }
    }
    name_modal(ctx, &app.sh.theme, &app.sh.cat, &mut st);
    if let Some(replace) = clash_modal(ctx, &app.sh.theme, &app.sh.cat, &mut st) {
        if let Some(sn) = st.clash.take() {
            if let Some(i) = pos(&st, sn) {
                st.active = i;
                if replace {
                    st.project_rev = None;
                    save_draft(&mut app.ed, &app.sh.cat, &mut st, true);
                }
            }
        }
    }
    with(|s| *s = st);
}

fn body(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &Catalog,
    st: &mut State,
    project: &Project,
    acts: &mut Vec<Action>,
) {
    // document tabs
    chrome::doc_tabs(ui, th, cat, &st.docs, &mut st.active, project, acts);
    st.active = st.active.min(st.docs.len().saturating_sub(1));
    let Some(s) = st.docs.get_mut(st.active) else {
        start(ui, th, cat, project, acts);
        return;
    };
    s.refresh();
    ui.separator();
    toolbar(ui, th, cat, s, acts);
    header(ui, th, cat, s);
    if let Some((err, m)) = &s.msg {
        if *err {
            kit::error_note(ui, m);
        } else {
            ui.label(RichText::new(m).color(th.c("text.secondary")));
        }
    }
    if let Some(e) = &s.eval.error {
        kit::warn_note(ui, cat.tf("fe.err.family", &[("msg", e)]));
        if Button::quiet(&cat.t("clash.fixes")).show(ui, th).clicked() {
            s.repair();
        }
    }
    // a broken rule is told, never enforced: the person's text stays and saves as it is
    s.rules.poll(&s.eval, ui.input(|i| i.time));
    if s.rules.pending {
        // what stands below is of the text before: not yet checked, never taken as kept
        ui.label(RichText::new(cat.t("fam.val.rule_pending")).color(th.c("text.secondary")));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    if s.rules.failed {
        kit::warn_note(ui, format!("{}: {}", cat.t("fam.val.rule_unmeasured"), crate::jobs::internal_error()));
    }
    if s.rules.placed_broken > 0 {
        kit::warn_note(ui, cat.tf("fam.val.rule_placed", &[("n", &s.rules.placed_broken.to_string())]));
    }
    if s.rules.placed_unchecked > 0 {
        kit::warn_note(ui, cat.tf("fam.val.rule_placed_unchecked", &[("n", &s.rules.placed_unchecked.to_string())]));
    }
    // a wall or an overlap that was not found may still be there, between the sampled points
    let sampled = s.eval.family.as_ref().is_some_and(|f| f.rules.iter().any(|r| !matches!(r.kind, RuleKind::Holds(_))));
    if sampled && !s.rules.pending && !s.rules.failed && s.rules.broken.is_empty() {
        ui.label(RichText::new(cat.t("fam.val.rule_sampled")).font(th.font(Role::Caption)).color(th.c("text.secondary")));
    }
    for b in s.rules.broken.iter().take(5) {
        kit::warn_note(ui, format!("{}: {}", cat.t(&format!("fam.val.{}", b.code())), b.message()));
    }
    ai_draft::panel(ui, th, cat, s);
    ui.separator();
    crate::ui_kit::columns(ui, 2, |cols| {
        let mut sel = usize::from(s.view3d.open);
        let views = ["2D".to_string(), "3D".to_string()];
        if let Some(i) = tab_strip::show(&mut cols[0], th, &views, &views, &cat.t("fe.tab.more"), &mut sel) {
            s.view3d.open = i == 1;
        }
        if s.view3d.open {
            let units = if project.imperial { crate::units::Units::Imperial } else { crate::units::Units::Metric };
            view3d::show(&mut cols[0], th, cat, s, units);
        } else if let Some((name, v)) = canvas::show(&mut cols[0], th, cat, s) {
            drop_plane(cat, s, &name, v);
        }
        let ui = &mut cols[1];
        let labels: Vec<String> = Tab::ALL.iter().map(|t| cat.t(t.key())).collect();
        let short: Vec<String> = Tab::ALL.iter().map(|t| cat.t(t.short_key())).collect();
        let mut sel = Tab::ALL.iter().position(|t| *t == s.tab).unwrap_or(0);
        if let Some(i) = tab_strip::show(ui, th, &labels, &short, &cat.t("fe.tab.more"), &mut sel) {
            s.tab = Tab::ALL[i];
        }
        let out = egui::ScrollArea::vertical()
            .id_salt("g11.fe.tab")
            .kit_show(ui, |ui| tabs::show(ui, th, cat, s, project, acts));
        widgets::scroll_hint::scroll_fade(ui, th, &out);
    });
}

/// End of a plane drag: if constraints determine its position, the plane does not
/// silently "bounce back"; the message names the minimal set of constraints that holds it.
fn drop_plane(cat: &Catalog, s: &mut Session, name: &str, v: f64) {
    let consistent = s
        .eval
        .rig
        .as_ref()
        .is_some_and(|g| g.verdict != Verdict::Conflict);
    if let (true, Some(f), Some(r)) = (consistent, &s.eval.family, &s.eval.resolved) {
        if let Ok(Some(by)) = rig::drag_check(f, r, name, v) {
            let list = if by.is_empty() {
                cat.t("fe.drag.planes")
            } else {
                by.join("; ")
            };
            s.msg = Some((
                true,
                cat.tf("fe.drag.determined", &[("name", name), ("list", &list)]),
            ));
            return;
        }
    }
    let r = s.doc.move_ref(name, v);
    s.apply(cat, r);
}

fn toolbar(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, acts: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let tip = cat.t("profile_sketch.doc_undo_tip");
        let r = ui
            .add_enabled_ui(s.doc.can_undo(), |ui| {
                Button::quiet(&cat.t("fe.undo")).show(ui, th)
            })
            .inner;
        if r.on_hover_text(&tip).why_hover(&tip).clicked() {
            if s.settle().is_ok() {
                s.doc.undo();
                s.refresh();
            }
        }
        let tip = cat.t("profile_sketch.doc_redo_tip");
        let r = ui
            .add_enabled_ui(s.doc.can_redo(), |ui| {
                Button::quiet(&cat.t("fe.redo")).show(ui, th)
            })
            .inner;
        if r.on_hover_text(&tip).why_hover(&tip).clicked() {
            if s.settle().is_ok() {
                s.doc.redo();
                s.refresh();
            }
        }
        widgets::vdivider(ui, th, th.control_h(ControlSize::Medium));
        let text = s.doc.text().to_string();
        let why = s.ai.as_mut().and_then(|m| m.blocked(&text));
        let ok = s.eval.error.is_none() && why.is_none();
        let r = ui
            .add_enabled_ui(ok, |ui| {
                Button::primary(&cat.t("fe.load")).show(ui, th)
            })
            .inner;
        if r.on_hover_text(cat.t("fe.load.tip"))
            .why_hover(why.unwrap_or_else(|| cat.t("fe.load.blocked")))
            .clicked()
        {
            acts.push(Action::Load);
        }
        widgets::checkbox(ui, th, &mut s.overwrite_types, &cat.t("fe.overwrite_types"))
            .on_hover_text(cat.t("fe.overwrite_types.tip"));
        if Button::secondary(&cat.t("fe.save_draft"))
            .show(ui, th)
            .clicked()
        {
            acts.push(Action::SaveDraft);
        }
        if let Some(fid) = s.family {
            ui.label(
                RichText::new(cat.tf("fe.linked", &[("id", &fid.to_string())]))
                    .font(th.font(Role::Caption))
                    .color(th.c("text.secondary")),
            );
        }
    });
}

fn verdict_badge(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &Session) {
    let Some(rig) = &s.eval.rig else {
        return;
    };
    let (key, col) = match rig.verdict {
        Verdict::Well => ("fe.verdict.well", th.c("success")),
        Verdict::Under => ("fe.verdict.under", th.c("warning")),
        Verdict::Over => ("fe.verdict.over", th.c("warning")),
        Verdict::Conflict => ("fe.verdict.conflict", th.c("error")),
    };
    let text = cat.tf(key, &[("dof", &rig.dof.to_string())]);
    let mut tip = vec![];
    if !rig.free.is_empty() {
        tip.push(cat.tf("fe.verdict.free", &[("list", &rig.free.join(", "))]));
    }
    if !rig.redundant.is_empty() {
        tip.push(cat.tf(
            "fe.verdict.redundant",
            &[("list", &rig.redundant.join("; "))],
        ));
    }
    if !rig.conflicting.is_empty() {
        let l: Vec<String> = rig.conflicting.iter().map(|c| c.0.clone()).collect();
        tip.push(cat.tf("fe.verdict.conflicting", &[("list", &l.join("; "))]));
    }
    let r = ui.label(RichText::new(text).color(col).strong());
    if !tip.is_empty() {
        r.on_hover_text(tip.join("\n"));
    }
}

fn header(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session) {
    let Some(f) = s.eval.family.clone() else {
        return;
    };
    ui.horizontal(|ui| {
        thumbnail(ui, s, &f);
        crate::ui_kit::column(ui, |ui| {
            ui.label(RichText::new(&f.name).font(th.font(Role::Title)));
            ui.horizontal(|ui| {
                let cats: Vec<String> = Category::ALL
                    .iter()
                    .map(|k| crate::shell::panels::library_win::category_label(cat, k.name()))
                    .collect();
                let ci = Category::ALL
                    .iter()
                    .position(|k| *k == f.category)
                    .unwrap_or(0);
                if let Some(i) = chrome::picker(
                    ui,
                    th,
                    "g11.fe.cat",
                    &cat.t("family_editor.cap_category"),
                    ci,
                    &cats,
                ) {
                    let r = s.doc.set_category(Category::ALL[i]);
                    s.apply(cat, r);
                }
                let hosts: Vec<String> = HOSTS
                    .iter()
                    .map(|k| cat.t(&format!("fe.host.{}", k.name())))
                    .collect();
                let hi = HOSTS.iter().position(|k| *k == f.hosting).unwrap_or(0);
                if let Some(i) =
                    chrome::picker(ui, th, "g11.fe.host", &cat.t("family_editor.cap_host"), hi, &hosts)
                {
                    let r = s.doc.set_host(HOSTS[i]);
                    s.apply(cat, r);
                }
                if matches!(f.hosting, Hosting::None | Hosting::Floor | Hosting::Face) {
                    let mut plumb = f.plumb;
                    if widgets::checkbox(ui, th, &mut plumb, &cat.t("fe.host.plumb")).changed() {
                        let r = s.doc.set_plumb(plumb);
                        s.apply(cat, r);
                    }
                }
                let shown = s
                    .ty
                    .clone()
                    .or_else(|| f.types.first().map(|t| t.name.clone()));
                let (tys, ti): (Vec<String>, usize) = if f.types.is_empty() {
                    (vec![cat.t("fe.defaults")], 0)
                } else {
                    (
                        f.types.iter().map(|t| t.name.clone()).collect(),
                        f.types
                            .iter()
                            .position(|t| Some(&t.name) == shown.as_ref())
                            .unwrap_or(0),
                    )
                };
                if let Some(i) =
                    chrome::picker(ui, th, "g11.fe.ty", &cat.t("family_editor.cap_type"), ti, &tys)
                {
                    if let Some(t) = f.types.get(i) {
                        s.ty = Some(t.name.clone());
                        s.refresh();
                    }
                }
                verdict_badge(ui, th, cat, s);
                profile_sketch::status_label(ui, th, cat, &s.psk);
            });
            let preview = s.view3d.dims.preview().and_then(|_| s.view3d.dims.shape());
            let mark = preview.map(|_| format!(" ({})", crate::tr("fe.drag.preview", &[]))).unwrap_or_default();
            if let Some(b) = preview.or(s.eval.built.as_ref()) {
                let stats = chrome::stats_text(cat, b.volume, b.parts.len(), crate::units::active_units(), crate::ui_is_ru());
                ui.label(
                    RichText::new(format!("{stats}{mark}"))
                    .font(th.font(Role::Caption))
                    .color(th.c("text.secondary")),
                );
            }
        });
    });
}

fn thumbnail(ui: &mut egui::Ui, s: &mut Session, f: &Family) {
    let key = s.eval.text.clone();
    if s.thumb.as_ref().is_none_or(|t| t.0 != key) {
        if let Some(b) = &s.eval.built {
            let n = thumb::SIZE;
            let rgba = thumb::render(&b.mesh, n, [176, 160, 140]);
            let img = egui::ColorImage::from_rgba_unmultiplied([n as usize, n as usize], &rgba);
            let tex = ui.ctx().load_texture(
                format!("g11.thumb.{}", f.name),
                img,
                egui::TextureOptions::LINEAR,
            );
            s.thumb = Some((key, tex));
        }
    }
    if let Some((_, t)) = &s.thumb {
        let n = thumb::SIZE as f32 * 0.75;
        ui.image((t.id(), egui::vec2(n, n)));
    }
}

/// Saves the active document as a draft by its own row. A name held by another draft asks
/// first (`st.clash`) and writes nothing until `replace` is chosen.
fn save_draft(ed: &mut Editor, cat: &Catalog, st: &mut State, replace: bool) {
    let Some(s) = st.docs.get_mut(st.active) else {
        return;
    };
    if let Err(e) = s.settle() {
        s.msg = Some((true, cat.tf("fe.err.edit", &[("msg", &e)])));
        return;
    }
    // a draft is not a project edit: it bypasses the journal, and project undo does not touch it
    let (name, def, fam) = (s.name(), s.doc.text().to_string(), s.family);
    match ed.model.save_fam_doc_as(s.draft, &name, &def, fam, replace) {
        Ok(ddc_model::DocSave::Saved(id)) => {
            s.draft = Some(id);
            s.msg = Some((false, cat.tf("fe.saved", &[("name", &name)])));
            // another tab of this row, or of the row it replaced, asks by its name next time
            let rows = ed.model.fam_docs().unwrap_or_default();
            for (k, d) in st.docs.iter_mut().enumerate() {
                if k != st.active && d.draft.is_some_and(|x| x == id || !rows.iter().any(|r| r.0 == x)) {
                    d.draft = None;
                }
            }
        }
        Ok(ddc_model::DocSave::NameTaken(_)) => st.clash = Some(s.serial),
        Err(e) => s.msg = Some((true, crate::said(&e))),
    }
}

/// Name-taken question: true = replace the other draft, false = go back and rename.
fn clash_modal(ctx: &egui::Context, th: &Theme, cat: &Catalog, st: &mut State) -> Option<bool> {
    let sn = st.clash?;
    let Some(d) = st.docs.iter().find(|d| d.serial == sn) else {
        st.clash = None;
        return None;
    };
    let body = cat.tf("fe.clash.body", &[("name", &d.name())]);
    let mut pick = None;
    let m = kit::modal_dialog("fe.clash", ctx, |ui| {
        ui.set_width(ddc_ui::theme::layout::DIALOG_TOOL);
        kit::modal_title(ui, cat.t("fe.clash.title"));
        ui.label(RichText::new(body).color(th.c("text.secondary")));
        kit::dialog_footer(ui, |ui| {
            if kit::primary_action(ui, cat.t("fe.clash.rename"), None) {
                pick = Some(false);
            }
            if kit::confirm_danger_button(ui, cat.t("fe.clash.replace"), true).clicked() {
                pick = Some(true);
            }
        });
    });
    // Esc or a click on the backdrop goes back to editing
    if pick.is_none() && m.should_close() {
        pick = Some(false);
    }
    pick
}

fn act(ed: &mut Editor, cat: &Catalog, st: &mut State, a: Action) {
    match a {
        Action::New => ask_name(st),
        Action::Close(i) => close_tab(st, i),
        Action::OpenFamily(id) => {
            if let Some(k) = st.docs.iter().position(|d| d.family == Some(id)) {
                st.active = k;
                return;
            }
            match ed.model.family_def(id) {
                Ok(def) => {
                    st.docs.push(Session::new(FamDoc::new(def), Some(id)));
                    st.active = st.docs.len() - 1;
                }
                Err(e) => ed.status = Some(crate::said(&e)),
            }
        }
        Action::OpenDraft(id) => match ed.model.fam_doc(id) {
            Ok(def) => {
                let fam = ed
                    .model
                    .fam_docs()
                    .ok()
                    .and_then(|v| v.into_iter().find(|d| d.0 == id).and_then(|d| d.2));
                let mut s = Session::new(FamDoc::new(def), fam);
                s.draft = Some(id);
                st.docs.push(s);
                st.active = st.docs.len() - 1;
            }
            Err(e) => ed.status = Some(crate::said(&e)),
        },
        Action::Embed(id) => {
            let Some(s) = st.docs.get_mut(st.active) else {
                return;
            };
            match ed.model.family_def(id) {
                Ok(def) => {
                    let r = s.doc.add_nested(&def);
                    s.apply(cat, r);
                }
                Err(e) => s.msg = Some((true, crate::said(&e))),
            }
        }
        Action::SaveDraft => save_draft(ed, cat, st, false),
        Action::Load => {
            let Some(sn) = st.docs.get(st.active).map(|s| s.serial) else {
                return;
            };
            let m = &ed.model;
            let one = st.docs.iter().filter(|d| d.serial == sn);
            let then = overwrite::Then::Load(sn);
            let q = overwrite::ask(one, then, &mut |d| m.type_overwrites(d).unwrap_or_default());
            match q {
                Some(q) => st.ow = Some(q),
                None => go(ed, cat, st, overwrite::OwAsk::plain(then, sn)),
            }
        }
    }
}


/// Loads a document into the project; true only when the model committed it.
#[cfg(test)]
fn load_doc(ed: &mut Editor, cat: &Catalog, s: &mut Session) -> bool {
    load_set::load_set(ed, cat, std::slice::from_mut(s), &[0]).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_num(s: &str) -> Result<f64, String> {
        parse_quantity(s).map(|q| q.v)
    }

    /// A size of zero or of kilometres is taken back by hand, so the editor says so at once, also
    /// when the only type hides the default the edit changed.
    #[test]
    fn a_placed_instance_nobody_measured_is_not_counted_as_broken() {
        let e = Eval::compute("family T\nextrude A ring(0, 0, 10mm, 9mm) z(0, 20mm)\nrule wall A >= 3\n", None);
        let done = RuleCheck::run(e.family.as_ref().unwrap(), e.resolved.as_ref().unwrap(), &[(vec![], vec![])]);
        assert_eq!((done.broken, done.unchecked), (0, 1));
    }

    #[test]
    fn rules_are_checked_after_a_rest_and_off_the_ui_thread() {
        let e = Eval::compute("family T\nextrude A ring(0, 0, 10mm, 9.5mm) z(0, 20mm)\nrule wall A >= 1mm\n", None);
        let mut c = RuleCheck::default();
        c.poll(&e, 0.0);
        assert!(c.pending && c.broken.is_empty() && c.running.is_none());
        let start = web_time::Instant::now();
        while c.pending && start.elapsed().as_secs() < 60 {
            c.poll(&e, 1.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!c.pending && !c.failed && c.broken.len() == 1, "{:?}", c.broken);
    }

    #[test]
    fn an_edit_to_a_size_no_product_has_is_said() {
        let body = "family A\nparam Width length type 1m\nref C x = 0\nref R x ~ 1m\ndim Width C R\n\
                    extrude B rect(0, 0, 1m, 1m) z(0, 1m)\n";
        let typed = format!("{body}type T Width=600mm\n");
        for lang in [ddc_ui::i18n::Lang::En, ddc_ui::i18n::Lang::De, ddc_ui::i18n::Lang::Ar] {
            let cat = Catalog::new(lang);
            for text in [body, &typed] {
                for (v, key) in [("0mm", "units.err.non_positive"), ("99999999999mm", "fam.val.too_large"), ("900mm", "")] {
                    let mut s = Session::new(FamDoc::new(text), None);
                    let r = s.doc.set_param("Width", ddc_geom::component::Kind::Length, false, v);
                    assert!(r.is_ok(), "{v}: {r:?}");
                    s.apply(&cat, r);
                    let said = s.msg.as_ref().map(|m| m.1.clone()).unwrap_or_default();
                    assert_eq!(said.is_empty(), key.is_empty(), "{v}: {said}");
                    assert!(said.starts_with(&cat.t(key)) || key.is_empty(), "{v}: {said}");
                }
            }
        }
        assert_eq!(size_fault("family A\nextrude B rect(0, 0, 80m, 1m) z(0, 1m)\n", None), Some("fam.val.too_large"));
    }

    /// Every category reads as a name, never as the key of a text that does not exist.
    #[test]
    fn every_category_has_a_name() {
        for lang in [ddc_ui::i18n::Lang::En, ddc_ui::i18n::Lang::De, ddc_ui::i18n::Lang::Ar] {
            let cat = Catalog::new(lang);
            for c in Category::ALL {
                let t = crate::shell::panels::library_win::category_label(&cat, c.name());
                assert!(!t.contains('.') && !t.contains('_') && t != c.name(), "{lang:?} {}: {t}", c.name());
            }
        }
    }

    #[test]
    fn the_editor_shows_a_thread() {
        let rod = "family Rod\nparam P length type 2mm\nsweep Rod poly(4mm, 0, 5mm, P / 2, 4mm, P) helix(P) z(0, 40mm) core(4mm)\n";
        let n = |t: &str| Eval::compute(t, None).built.unwrap().mesh.triangles.len();
        assert!(n(rod) > 1000, "{}", n(rod));
        // also while another line of the text is wrong
        assert!(n(&format!("{rod}extrude B rect(0, 0, 1m, 1m) z(1m, 1m)\n")) > 1000);
        let plain = "family Pin\nextrude Pin circle(0, 0, 0.1m) z(0, 40mm)\n";
        let f = Family::parse(plain).unwrap();
        assert_eq!(n(plain), f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap().mesh.triangles.len());
    }

    #[test]
    fn a_probe_goes_when_the_family_or_the_type_changes() {
        let text = "family A\nparam W length type 1m\nextrude B rect(0, 0, W, 1m) z(0, 1m)\ntype T W=2m\n";
        let mut s = Session::new(FamDoc::new(text), None);
        s.refresh();
        let f = Family::parse(text).unwrap();
        let probe = |s: &mut Session| {
            s.flex.last = Some(ddc_geom::component::flex::try_values(&f, &[], &[]));
            s.flex.series = ddc_geom::component::flex::sweep(&f, &[], "W", 1.0, 2.0, 2);
        };
        probe(&mut s);
        s.refresh();
        assert!(s.flex.last.is_some() && !s.flex.series.is_empty(), "nothing changed");
        s.ty = Some("T".into());
        s.refresh();
        assert!(s.flex.last.is_none() && s.flex.series.is_empty());
        probe(&mut s);
        s.doc.add_stmt("param D length type 1m").unwrap();
        s.refresh();
        assert!(s.flex.last.is_none() && s.flex.series.is_empty());
    }

    #[test]
    fn eval_reports_rig_and_errors() {
        let e = Eval::compute(
            "family A\nparam W length type 1m\nref C x = 0\nref L x ~ -1m\nref R x ~ 1m\n\
             eq L C R\ndim W L R\nextrude B rect(L, 0, R, 1m) z(0, 1m)\n",
            None,
        );
        assert!(e.error.is_none(), "{:?}", e.error);
        assert_eq!(e.rig.as_ref().unwrap().verdict, Verdict::Well);
        assert!((e.built.unwrap().volume - 1.0).abs() < 1e-9);
        let e = Eval::compute("family A\nnonsense\n", None);
        assert!(e.error.is_some() && e.family.is_none());
        let t = "family A\nextrude B rect(0, 0, 1m, 1m) z(0, 1m)\nextrude C rect(0, 0, 1m, 1m) z(1m, 1m)\n";
        let mut s = Session::new(FamDoc::new(t), None);
        s.refresh();
        let e = s.eval.error.clone().unwrap();
        assert!(e.contains("line 3, C"), "{e}");
        assert!((s.eval.built.as_ref().unwrap().volume - 1.0).abs() < 1e-9, "the sound body shows");
        s.repair();
        assert!(s.eval.error.is_none() && s.msg.as_ref().unwrap().1.contains("line 3, C"), "{:?}", s.msg);
        s.doc.undo();
        assert_eq!(s.doc.text(), t, "one undo step");
        assert!((parse_num("2 * 150mm").unwrap() - 0.3).abs() < 1e-12);
        assert!(parse_num("Width").is_err());
    }

    fn session() -> Session {
        let doc = FamDoc::blank("A", Category::Generic, Hosting::None);
        let mut s = Session::new(doc, None);
        s.doc.move_ref("CenterLR", 0.25).unwrap();
        s
    }

    fn draw(s: &mut Session) {
        s.psk
            .act(|sk| {
                sk.point(0.0, 0.0);
                sk.point(1.0, 0.0);
                Ok::<_, ()>(sk.analyze())
            })
            .unwrap();
    }

    #[test]
    fn ctrl_z_in_sketch_undoes_sketch_not_doc() {
        let mut s = session();
        draw(&mut s);
        let text = s.doc.text().to_string();
        assert!(s.undo_key(false, true));
        assert!(s.psk.is_empty(), "sketch step undone");
        assert_eq!(s.doc.text(), text, "document untouched");
        assert!(s.doc.can_undo() && !s.doc.can_redo());
        // an empty sketch history does not fall through to the document
        assert!(!s.undo_key(false, true));
        assert_eq!(s.doc.text(), text);
        assert!(s.undo_key(true, true), "Ctrl+Y redoes the sketch");
        assert!(!s.psk.is_empty());
        assert!(!s.doc.can_redo());
    }

    #[test]
    fn ctrl_z_outside_sketch_undoes_doc() {
        let mut s = session();
        draw(&mut s);
        let edited = s.doc.text().to_string();
        let pts = s.psk.sk.pts.clone();
        assert!(s.undo_key(false, false));
        assert_ne!(s.doc.text(), edited, "document step undone");
        assert_eq!(s.psk.sk.pts, pts, "sketch untouched");
        assert!(s.psk.can_undo() && !s.psk.can_redo());
        assert!(s.undo_key(true, false), "Ctrl+Y redoes the document");
        assert_eq!(s.doc.text(), edited);
        assert!(s.psk.can_undo() && !s.psk.can_redo());
    }

    /// Unedited document: nothing to lose.
    fn clean() -> Session {
        Session::new(FamDoc::blank("A", Category::Generic, Hosting::None), None)
    }

    fn dirty() -> Session {
        let mut s = session();
        s.doc.dirty = true;
        s
    }

    fn state(docs: Vec<Session>) -> State {
        State {
            open: true,
            docs,
            ..Default::default()
        }
    }

    fn no_load(_: &mut [Session], _: &[usize]) -> Result<(), usize> {
        panic!("load must not run")
    }

    /// A load that the model takes: the documents become clean.
    fn take(d: &mut [Session], w: &[usize]) {
        for &i in w {
            d[i].doc.dirty = false;
        }
    }

    #[test]
    fn typed_text_is_asked_about_and_survives_undo() {
        let mut s = clean();
        let was = s.doc.text().to_string();
        s.f.raw_for = was.clone();
        s.f.raw = format!("{was}param Gap length type 5mm\n");
        let mut st = state(vec![s]);
        close_tab(&mut st, 0);
        assert!(st.ask.is_some(), "typed text is not dropped silently");
        let s = &mut st.docs[0];
        assert!(s.undo_key(false, false), "undo takes the typed text back as a step");
        assert_eq!(s.doc.text(), was);
        assert!(s.undo_key(true, false));
        assert!(s.doc.text().contains("param Gap"), "and redo returns it");
    }

    #[test]
    fn clean_tab_closes_at_once() {
        let mut st = state(vec![clean(), clean()]);
        close_tab(&mut st, 0);
        assert_eq!(st.ask, None);
        assert_eq!(st.docs.len(), 1);
        close_window(&mut st);
        assert_eq!(st.ask, None);
        assert!(!st.open);
    }

    #[test]
    fn close_dirty_tab_asks() {
        let mut st = state(vec![clean(), dirty()]);
        let sn = st.docs[1].serial;
        close_tab(&mut st, 1);
        assert_eq!(st.ask, Some(Ask::Tab(sn)));
        assert_eq!(st.docs.len(), 2, "nothing dropped before the answer");
        // Keep editing (also Esc) keeps the document and shows it
        st.active = 0;
        answer(&mut st, Choice::Keep, &mut no_load);
        assert_eq!(st.ask, None);
        assert_eq!(st.docs.len(), 2);
        assert_eq!(st.active, 1);
        assert!(st.docs[1].doc.dirty);
        // a sketch alone asks too, and keep shows the sketch tab
        let mut st = state(vec![clean(), clean()]);
        draw(&mut st.docs[1]);
        close_tab(&mut st, 1);
        assert!(st.ask.is_some());
        answer(&mut st, Choice::Keep, &mut no_load);
        assert_eq!(st.docs[1].tab, Tab::Solids);
        assert!(!st.docs[1].psk.is_empty());
    }

    #[test]
    fn discard_drops_only_that_doc() {
        let mut st = state(vec![dirty(), dirty(), clean()]);
        let (a, c) = (st.docs[0].serial, st.docs[2].serial);
        close_tab(&mut st, 1);
        answer(&mut st, Choice::Discard, &mut no_load);
        let ids: Vec<u64> = st.docs.iter().map(|d| d.serial).collect();
        assert_eq!(ids, vec![a, c]);
        assert!(st.docs[0].doc.dirty, "the other edits survive");
        assert!(st.open);
    }

    #[test]
    fn load_then_close_commits_once() {
        let mut st = state(vec![dirty(), clean()]);
        let sn = st.docs[0].serial;
        close_tab(&mut st, 0);
        let mut calls = vec![];
        answer(&mut st, Choice::Load, &mut |d, w| {
            calls.extend(w.iter().map(|&i| d[i].serial));
            Ok(())
        });
        assert_eq!(calls, vec![sn], "one load, for that document");
        assert_eq!(st.docs.len(), 1);
        // a refused load keeps the document open and in view
        let mut st = state(vec![clean(), dirty()]);
        close_tab(&mut st, 1);
        answer(&mut st, Choice::Load, &mut |_, w| Err(w[0]));
        assert_eq!(st.docs.len(), 2);
        assert_eq!(st.active, 1);
        assert_eq!(st.ask, None);
    }

    #[test]
    fn ask_follows_doc_when_tabs_shift() {
        let mut st = state(vec![clean(), dirty(), clean()]);
        let sn = st.docs[1].serial;
        close_tab(&mut st, 1);
        // the tab before it goes away while the question is open
        st.docs.remove(0);
        assert_eq!(pos(&st, sn), Some(0));
        let mut loaded = vec![];
        answer(&mut st, Choice::Load, &mut |d, w| {
            loaded.extend(w.iter().map(|&i| d[i].serial));
            Ok(())
        });
        assert_eq!(loaded, vec![sn], "the asked family, not whatever took its index");
        assert_eq!(st.docs.len(), 1);
        assert_ne!(st.docs[0].serial, sn);
        // the asked family vanishes: the answer touches nothing
        let mut st = state(vec![dirty(), dirty()]);
        close_tab(&mut st, 1);
        st.docs.remove(1);
        answer(&mut st, Choice::Discard, &mut no_load);
        assert_eq!(st.docs.len(), 1);
    }

    #[test]
    fn window_close_names_dirty_families() {
        let named = |n: &str| {
            let mut s = Session::new(FamDoc::blank(n, Category::Generic, Hosting::None), None);
            s.doc.dirty = true;
            s
        };
        let (a, b) = (named("Alpha"), named("Beta"));
        let mut st = state(vec![a, clean(), b]);
        close_window(&mut st);
        assert_eq!(st.ask, Some(Ask::Window));
        assert!(st.open);
        let names = dirty_names(&st);
        assert_eq!(names, vec!["Alpha", "Beta"], "both dirty families, not the clean one");
        // Keep leaves the window open on the first one
        st.active = 1;
        answer(&mut st, Choice::Keep, &mut no_load);
        assert!(st.open);
        assert_eq!(st.active, 0);
        // Load commits every dirty family in one call (one undo step), then closes
        close_window(&mut st);
        let mut calls = vec![];
        answer(&mut st, Choice::Load, &mut |d, w| {
            calls.push(w.to_vec());
            take(d, w);
            Ok(())
        });
        assert_eq!(calls, vec![vec![0, 2]]);
        assert!(!st.open);
        assert_eq!(st.docs.len(), 3);
        // a refusal of the second loads none, keeps the window open on it, edits and sketches
        let mut st = state(vec![dirty(), clean(), dirty()]);
        draw(&mut st.docs[1]);
        let texts: Vec<String> = st.docs.iter().map(|d| d.doc.text().to_string()).collect();
        close_window(&mut st);
        answer(&mut st, Choice::Load, &mut |_, w| Err(w[1]));
        assert!(st.open && st.ask.is_none());
        assert_eq!(st.active, 2, "the refused family is shown");
        assert_eq!(st.docs.len(), 3);
        assert!(st.docs[0].doc.dirty && st.docs[2].doc.dirty, "every edit kept");
        assert!(!st.docs[1].psk.is_empty(), "the sketch kept");
        let now: Vec<String> = st.docs.iter().map(|d| d.doc.text().to_string()).collect();
        assert_eq!(now, texts);
        // Discard drops the dirty ones and closes
        let mut st = state(vec![dirty(), clean()]);
        close_window(&mut st);
        answer(&mut st, Choice::Discard, &mut no_load);
        assert!(!st.open);
        assert_eq!(st.docs.len(), 1);
    }

    #[test]
    fn undo_presses_are_taken_from_input() {
        let key = |key, shift, repeat| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers {
                command: true,
                ctrl: true,
                shift,
                ..Default::default()
            },
        };
        let mut i = egui::InputState::default();
        i.events.extend([
            key(egui::Key::Z, false, false),
            key(egui::Key::Z, true, false),
            key(egui::Key::Y, false, false),
            key(egui::Key::Z, false, true),
            key(egui::Key::S, false, false),
        ]);
        assert_eq!(take_undo_keys(&mut i), vec![false, true, true]);
        assert_eq!(i.events.len(), 1, "other keys stay for the shell");
    }

    fn blank_text(name: &str) -> String {
        FamDoc::blank(name, Category::Generic, Hosting::None).text().to_string()
    }

    fn put_draft(ed: &mut Editor, name: &str) -> i64 {
        match ed.model.save_fam_doc_as(None, name, &blank_text(name), None, false).unwrap() {
            ddc_model::DocSave::Saved(id) => id,
            other => panic!("{name}: {other:?}"),
        }
    }

    /// Drafts are numbered from the start in every project.
    #[test]
    fn a_tab_of_another_project_does_not_write_over_a_draft_of_this_one() {
        let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
        let cat = Catalog::new(ddc_ui::i18n::Lang::En);
        with(|st| *st = State::default());
        let old = put_draft(&mut a.ed, "Old");
        with(|st| act(&mut a.ed, &cat, st, Action::OpenDraft(old)));
        let next = Editor::new_in_memory().unwrap().model.to_bytes().unwrap();
        a.ed.replace_model(ddc_model::Model::from_bytes(&next).unwrap()).unwrap();
        crate::project_ui::after_swap(&mut a);
        let mine = put_draft(&mut a.ed, "Mine");
        assert_eq!(mine, old, "else the test says nothing");
        with(|st| {
            assert_eq!(st.docs.len(), 1, "the tab stays open");
            save_draft(&mut a.ed, &cat, st, false);
        });
        assert_eq!(a.ed.model.fam_doc(mine).unwrap(), blank_text("Mine"), "the other draft is written over");
        let mut names: Vec<String> = a.ed.model.fam_docs().unwrap().into_iter().map(|d| d.1).collect();
        names.sort();
        assert_eq!(names, ["Mine", "Old"]);
        with(|st| *st = State::default());
    }

    /// Replace deletes a draft row; the next new draft takes its number.
    #[test]
    fn a_tab_of_a_replaced_draft_does_not_write_over_the_next_one() {
        let mut ed = Editor::new_in_memory().unwrap();
        let cat = Catalog::new(ddc_ui::i18n::Lang::En);
        let (first, last) = (put_draft(&mut ed, "A"), put_draft(&mut ed, "B"));
        let mut st = State::default();
        for id in [first, last] {
            act(&mut ed, &cat, &mut st, Action::OpenDraft(id));
        }
        // the first tab is named "B" now and takes the place of that draft
        st.docs[0].doc = FamDoc::new(blank_text("B"));
        st.active = 0;
        save_draft(&mut ed, &cat, &mut st, true);
        let next = put_draft(&mut ed, "C");
        assert_eq!(next, last, "else the test says nothing");
        st.docs[1].doc = FamDoc::new(blank_text("D"));
        st.active = 1;
        save_draft(&mut ed, &cat, &mut st, false);
        assert_eq!(ed.model.fam_doc(next).unwrap(), blank_text("C"), "the draft of another family is written over");
        assert_eq!(ed.model.fam_docs().unwrap().len(), 3);
    }

    #[test]
    fn project_drafts_name_edited_and_sketched_families() {
        let mut st = state(vec![clean(), dirty(), clean()]);
        draw(&mut st.docs[2]);
        assert_eq!(draft_list(&st).len(), 2);
        assert!(draft_list(&state(vec![clean()])).is_empty(), "a clean tab is no draft");
        drop_drafts(&mut st);
        assert!(draft_list(&st).is_empty());
        assert_eq!(st.docs.len(), 2, "clean tabs stay open");
        assert!(st.docs.iter().all(|d| !d.doc.dirty && d.psk.is_empty()));
    }

    #[test]
    fn project_save_loads_edited_families_at_once_or_none() {
        let mut st = state(vec![dirty(), clean(), dirty()]);
        draw(&mut st.docs[1]);
        let mut calls = vec![];
        assert!(load_all(&mut st, &mut |d, w| {
            calls.push(w.to_vec());
            take(d, w);
            Ok(())
        }));
        assert_eq!(calls, vec![vec![0, 2]], "one load for both edited families");
        assert_eq!(draft_list(&st).len(), 1, "the sketch waits for the project save");
        assert!(!st.docs[1].psk.is_empty());
        let mut st = state(vec![clean(), dirty()]);
        draw(&mut st.docs[0]);
        st.open = false;
        assert!(!load_all(&mut st, &mut |_, w| Err(w[0])));
        assert_eq!((st.active, st.open), (1, true), "the refused family is shown");
        assert!(st.docs[1].doc.dirty, "a refused draft is kept");
        assert!(!st.docs[0].psk.is_empty(), "a refusal keeps the sketches");
    }
}

/// Puts one edited family tab into this thread's editor (tests of the project question).
#[cfg(test)]
pub(crate) fn seed_draft_for_test() {
    let mut doc = FamDoc::blank("Seeded", Category::Generic, Hosting::None);
    doc.dirty = true;
    with(|s| {
        s.docs.push(Session::new(doc, None));
        s.open = true;
    });
}

#[cfg(test)]
const OW_BOX: &str = "family Crate\ncategory generic\nparam W length type 1m\n\
    ref L x ~ -400mm\nref R x ~ 400mm\nref C x = 0\neq L C R\ndim W L R\n\
    extrude B rect(L, 0, R, 1m) z(0, 1m)\ntype \"Std\" W=1m\n";

/// Loads family "Crate" (type "Std", W = 1 m) into the project, then opens an edited tab of
/// it with W = 2 m and "replace type values" ticked. Returns the family id.
#[cfg(test)]
pub(crate) fn seed_overwrite_for_test(ed: &mut Editor, cat: &Catalog) -> i64 {
    let mut s = Session::new(FamDoc::new(OW_BOX.to_string()), None);
    s.doc.dirty = true;
    assert!(load_doc(ed, cat, &mut s), "the project family loads");
    let mut e = Session::new(FamDoc::new(OW_BOX.replace("W=1m", "W=2m")), None);
    e.doc.dirty = true;
    e.overwrite_types = true;
    with(|st| {
        st.docs.push(e);
        st.open = true;
    });
    s.family.expect("loaded")
}

/// Adds an edited tab the model refuses to load.
#[cfg(test)]
pub(crate) fn seed_broken_for_test() {
    let mut s = Session::new(FamDoc::new("family Broken\nnonsense\n".to_string()), None);
    s.doc.dirty = true;
    with(|st| st.docs.push(s));
}

/// W of the first type of `fam` as stored in the project.
#[cfg(test)]
pub(crate) fn type_w_for_test(m: &ddc_model::Model, fam: i64) -> f64 {
    use ddc_geom::component::Value;
    match m.family_types(fam).unwrap()[0].values.as_slice() {
        [(k, Value::Num(v))] if k == "W" => *v,
        other => panic!("{other:?}"),
    }
}

/// Answers the overwrite question as its buttons do: true = Replace values, false = Back.
#[cfg(test)]
pub(crate) fn answer_overwrite_for_test(ed: &mut Editor, cat: &Catalog, yes: bool) {
    let mut st = with(std::mem::take);
    let q = st.ow.take().expect("the overwrite question is up");
    confirm_overwrite(&mut st, q, yes, &mut |d, w| load_set::load_set(ed, cat, d, w));
    with(|s| *s = st);
}

/// The text the overwrite question shows now, in `cat`'s language.
#[cfg(test)]
pub(crate) fn overwrite_text_for_test(cat: &Catalog) -> Option<String> {
    with(|st| st.ow.as_ref().map(|q| overwrite::body(cat, q)))
}

#[cfg(test)]
mod held_tests;

/// The editor opens on a choice, and a new family is named before it opens.
#[cfg(test)]
mod start_tests {
    use super::*;
    use crate::layout_contract::{app_in, driven_ctx, pass_on, Probe};

    fn frames(app: &mut EditorApp, ctx: &egui::Context, th: &mut Theme, ev: Vec<Vec<egui::Event>>) -> Probe {
        let mut p = Probe::default();
        for e in ev {
            p = pass_on(ctx, th, egui::Id::new("fe.start"), (1280.0, 800.0), e, &mut |c| windows(c, app));
        }
        p
    }

    #[test]
    fn the_editor_offers_recent_open_and_new_instead_of_the_last_family() {
        with(|s| *s = State::default());
        let mut app = app_in(ddc_ui::Lang::En);
        let mut s = Session::new(FamDoc::new(OW_BOX.to_string()), None);
        assert!(load_doc(&mut app.ed, &app.sh.cat, &mut s), "the project family loads");
        assert!(app.run("mgr.family_editor"));
        assert!(with(|s| s.open && s.docs.is_empty()), "no family opens by itself");
        let (ctx, mut th) = driven_ctx();
        let p = frames(&mut app, &ctx, &mut th, vec![vec![]; 4]);
        let new = app.sh.cat.t("fe.start.new");
        assert!(p.text.contains(&new), "{:?}", p.text);
        let row = p.spans.iter().find(|s| s.0 == "Crate").map(|s| s.1).unwrap_or_else(|| panic!("no recent row in {:?}", p.text));
        let b = |pressed| egui::Event::PointerButton {
            pos: row.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frames(&mut app, &ctx, &mut th, vec![vec![egui::Event::PointerMoved(row.center())], vec![b(true)], vec![b(false)], vec![]]);
        assert_eq!(with(|s| s.docs.iter().map(|d| d.family).collect::<Vec<_>>()), vec![s.family], "the picked family opens");
        with(|s| *s = State::default());
    }

    #[test]
    fn a_new_family_asks_for_its_name_first() {
        with(|s| *s = State::default());
        let mut app = app_in(ddc_ui::Lang::En);
        assert!(app.run("mgr.family_new"));
        let (ctx, mut th) = driven_ctx();
        let p = frames(&mut app, &ctx, &mut th, vec![vec![]; 4]);
        assert!(with(|s| s.docs.is_empty()), "nothing opens before the name");
        let title = app.sh.cat.t("fe.name.title");
        assert!(p.text.contains(&title), "{:?}", p.text);
        let enter = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frames(&mut app, &ctx, &mut th, vec![vec![enter(true)], vec![enter(false)], vec![]]);
        assert!(with(|s| s.docs.is_empty()), "an empty name creates nothing");
        let typed = vec![vec![egui::Event::Text("Pump housing".into())], vec![enter(true)], vec![enter(false)], vec![]];
        frames(&mut app, &ctx, &mut th, typed);
        assert_eq!(with(|s| s.docs.iter().map(|d| d.name()).collect::<Vec<_>>()), vec!["Pump_housing".to_string()]);
        with(|s| *s = State::default());
    }
}
