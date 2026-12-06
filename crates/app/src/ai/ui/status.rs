// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One set of statuses for the status bar, the card, the AI tab and the window title: each has
//! one word, one shape and one colour, and each is read from state the program already keeps
//! (`Inputs`). Colour never carries a state alone: the shape and the word do. The words and the
//! tips are in `ai_status.json`.

use ddc_ui::theme::{icon_size, Role};
use ddc_ui::{widgets, Catalog, Theme};
use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Sense, Shape as Draw, Stroke, Ui};
use std::cell::RefCell;

/// Share of the context (percent) from which the request is called a limit: `budget::WARN_PCT`.
pub const HEAVY_FROM_PCT: u32 = 50;
/// Model-wide counts are read again at most this often (seconds).
pub const MODEL_EVERY_S: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    Working,
    Waiting,
    Draft,
    Saved,
    Unsaved,
    Background,
    Problems,
    KeyRejected,
    Connected,
    Limit,
    Offline,
    AiMade,
    Unverified,
    ErpData,
}

pub const ALL: [Id; 14] = [
    Id::Working,
    Id::Waiting,
    Id::Draft,
    Id::Saved,
    Id::Unsaved,
    Id::Background,
    Id::Problems,
    Id::KeyRejected,
    Id::Connected,
    Id::Limit,
    Id::Offline,
    Id::AiMade,
    Id::Unverified,
    Id::ErpData,
];

/// Three levels only: it goes on, it wants a look, it stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Go,
    Attention,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Arc,
    Diamond,
    Square,
    Check,
    Dot,
    Bars,
    Triangle,
    Octagon,
    Ring,
    HalfDisc,
    Cross,
    Spark,
    DiamondOutline,
    Plus,
}

impl Id {
    /// Catalog key of the word.
    pub const fn word_key(self) -> &'static str {
        match self {
            Id::Working => "ai.status.working",
            Id::Waiting => "ai.status.waiting",
            Id::Draft => "ai.status.draft",
            Id::Saved => "ai.status.saved",
            Id::Unsaved => "ai.status.unsaved",
            Id::Background => "ai.status.background",
            Id::Problems => "ai.status.problems",
            Id::KeyRejected => "ai.status.key_rejected",
            Id::Connected => "ai.status.connected",
            Id::Limit => "ai.status.limit",
            Id::Offline => "ai.status.offline",
            Id::AiMade => "ai.status.ai_made",
            Id::Unverified => "ai.status.unverified",
            Id::ErpData => "ai.status.erp",
        }
    }

    /// Catalog key of the sentence that says what the state means and what to do.
    pub const fn tip_key(self) -> &'static str {
        match self {
            Id::Working => "ai.status.tip.working",
            Id::Waiting => "ai.status.tip.waiting",
            Id::Draft => "ai.status.tip.draft",
            Id::Saved => "ai.status.tip.saved",
            Id::Unsaved => "ai.status.tip.unsaved",
            Id::Background => "ai.status.tip.background",
            Id::Problems => "ai.status.tip.problems",
            Id::KeyRejected => "ai.status.tip.key_rejected",
            Id::Connected => "ai.status.tip.connected",
            Id::Limit => "ai.status.tip.limit",
            Id::Offline => "ai.status.tip.offline",
            Id::AiMade => "ai.status.tip.ai_made",
            Id::Unverified => "ai.status.tip.unverified",
            Id::ErpData => "ai.status.tip.erp",
        }
    }

    pub const fn shape(self) -> Shape {
        match self {
            Id::Working => Shape::Arc,
            Id::Waiting => Shape::Diamond,
            Id::Draft => Shape::Square,
            Id::Saved => Shape::Check,
            Id::Unsaved => Shape::Dot,
            Id::Background => Shape::Bars,
            Id::Problems => Shape::Triangle,
            Id::KeyRejected => Shape::Octagon,
            Id::Connected => Shape::Ring,
            Id::Limit => Shape::HalfDisc,
            Id::Offline => Shape::Cross,
            Id::AiMade => Shape::Spark,
            Id::Unverified => Shape::DiamondOutline,
            Id::ErpData => Shape::Plus,
        }
    }

    /// Theme colour of the shape; the word stays in the text colours.
    pub const fn token(self) -> &'static str {
        match self {
            Id::Working | Id::AiMade => "ai.accent",
            Id::Draft | Id::ErpData => "accent",
            Id::Background => "text.secondary",
            Id::Saved | Id::Connected => "success",
            Id::Waiting | Id::Unsaved | Id::Problems | Id::Limit | Id::Unverified => "warning",
            Id::KeyRejected | Id::Offline => "error",
        }
    }

    pub const fn severity(self) -> Severity {
        match self {
            Id::Working | Id::Saved | Id::Background | Id::Connected | Id::AiMade => Severity::Go,
            Id::Waiting
            | Id::Draft
            | Id::Unsaved
            | Id::Problems
            | Id::Limit
            | Id::Unverified
            | Id::ErpData => Severity::Attention,
            Id::KeyRejected | Id::Offline => Severity::Stop,
        }
    }

    /// The document's own state, not the assistant's.
    pub const fn is_save(self) -> bool {
        matches!(self, Id::Saved | Id::Unsaved)
    }

    /// Rest states: they are said where there is room and do not call for a look.
    pub const fn calm(self) -> bool {
        matches!(self, Id::Saved | Id::Connected | Id::AiMade)
    }
}

impl Severity {
    pub const fn key(self) -> &'static str {
        match self {
            Severity::Go => "ai.status.sev.go",
            Severity::Attention => "ai.status.sev.attention",
            Severity::Stop => "ai.status.sev.stop",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Local,
    Cloud,
}

/// One status with the numbers its word needs.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Whole seconds of the turn; the step (k of n) once a step ran.
    Working { secs: u64, step: Option<(usize, usize)> },
    Waiting,
    Draft,
    Saved,
    Unsaved,
    /// Catalog key of the task title and its percentage when known.
    Background { title: &'static str, pct: Option<u32> },
    Problems(u64),
    KeyRejected,
    Connected(Where),
    Limit(u32),
    /// Whole seconds until the automatic resend.
    Offline(u32),
    AiMade(u64),
    Unverified(u64),
    ErpData(u64),
}

impl Status {
    pub fn id(&self) -> Id {
        match self {
            Status::Working { .. } => Id::Working,
            Status::Waiting => Id::Waiting,
            Status::Draft => Id::Draft,
            Status::Saved => Id::Saved,
            Status::Unsaved => Id::Unsaved,
            Status::Background { .. } => Id::Background,
            Status::Problems(_) => Id::Problems,
            Status::KeyRejected => Id::KeyRejected,
            Status::Connected(_) => Id::Connected,
            Status::Limit(_) => Id::Limit,
            Status::Offline(_) => Id::Offline,
            Status::AiMade(_) => Id::AiMade,
            Status::Unverified(_) => Id::Unverified,
            Status::ErpData(_) => Id::ErpData,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Save {
    /// A new project without edits, or a save that is running: nothing to say.
    #[default]
    Quiet,
    Saved,
    Unsaved,
}

/// Everything the statuses are read from. Each field is filled from one real source (see
/// `read`); a default value means the state is not there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inputs {
    /// A turn runs: seconds so far and the steps (k, n) of the request.
    pub work: Option<(u64, Option<(usize, usize)>)>,
    /// The last answer holds a question nobody answered.
    pub asking: bool,
    /// A plan waits for Apply: the model is not changed.
    pub draft: bool,
    pub save: Save,
    /// A background task: catalog key of its title and percent when it knows one.
    pub task: Option<(&'static str, Option<u32>)>,
    /// Model faults (errors and warnings).
    pub problems: u64,
    /// The service refused the key.
    pub key_rejected: bool,
    pub connected: Option<Where>,
    /// The next message weighs this share of the context (percent).
    pub limit_pct: Option<u32>,
    /// Seconds to the automatic resend after a network failure.
    pub offline_secs: Option<u32>,
    /// Parameter values the assistant set, and those of them nobody checked.
    pub ai_made: u64,
    pub unverified: u64,
    /// Gaps the ERP package would stop on (needs a link).
    pub erp_gaps: u64,
}

/// All statuses that hold, most urgent first, the document's own last.
pub fn derive(i: &Inputs) -> Vec<Status> {
    let mut out = vec![];
    if i.key_rejected {
        out.push(Status::KeyRejected);
    }
    if let Some(s) = i.offline_secs {
        out.push(Status::Offline(s));
    }
    if let Some(p) = i.limit_pct.filter(|p| *p >= HEAVY_FROM_PCT) {
        out.push(Status::Limit(p));
    }
    if let Some((secs, step)) = i.work {
        out.push(Status::Working { secs, step });
    } else {
        if i.asking {
            out.push(Status::Waiting);
        }
        if i.draft {
            out.push(Status::Draft);
        }
    }
    if let Some((title, pct)) = i.task {
        out.push(Status::Background { title, pct });
    }
    if i.problems > 0 {
        out.push(Status::Problems(i.problems));
    }
    if i.unverified > 0 {
        out.push(Status::Unverified(i.unverified));
    }
    if i.erp_gaps > 0 {
        out.push(Status::ErpData(i.erp_gaps));
    }
    if i.ai_made > 0 {
        out.push(Status::AiMade(i.ai_made));
    }
    if let (Some(w), false) = (i.connected, i.key_rejected) {
        out.push(Status::Connected(w));
    }
    match i.save {
        Save::Unsaved => out.push(Status::Unsaved),
        Save::Saved => out.push(Status::Saved),
        Save::Quiet => {}
    }
    out
}

/// The assistant's first status, rest states included: the status bar's chip.
pub fn first_ai(i: &Inputs) -> Option<Status> {
    derive(i).into_iter().find(|s| !s.id().is_save())
}

/// The first status that calls for a look: the card's strip and the AI tab's mark.
pub fn headline(i: &Inputs) -> Option<Status> {
    derive(i).into_iter().find(|s| !s.id().is_save() && !s.id().calm())
}

pub fn word(cat: &Catalog, s: &Status) -> String {
    let key = s.id().word_key();
    match s {
        Status::Working { secs, step: Some((k, n)) } => cat.tf(
            "ai.status.working_step",
            &[("k", &k.to_string()), ("n", &n.to_string()), ("secs", &secs.to_string())],
        ),
        Status::Working { secs, step: None } => cat.tf(key, &[("secs", &secs.to_string())]),
        Status::Background { title, pct: Some(p) } => cat.tf(
            "ai.status.background_pct",
            &[("name", &cat.t(title)), ("pct", &p.to_string())],
        ),
        Status::Background { title, pct: None } => cat.tf(key, &[("name", &cat.t(title))]),
        Status::Connected(w) => cat.tf(
            key,
            &[("where", &cat.t(if *w == Where::Local { "ai.conn.local" } else { "ai.conn.cloud" }))],
        ),
        Status::Limit(p) => cat.tf(key, &[("pct", &p.to_string())]),
        Status::Offline(s) => cat.tf(key, &[("secs", &s.to_string())]),
        Status::Problems(n) | Status::AiMade(n) | Status::Unverified(n) | Status::ErpData(n) => {
            cat.plural(key, *n)
        }
        Status::Waiting | Status::Draft | Status::Saved | Status::Unsaved | Status::KeyRejected => {
            cat.t(key)
        }
    }
}

/// Hover text: the word, what it means, and its severity in words.
pub fn tip(cat: &Catalog, s: &Status) -> String {
    format!("{}\n{}", cat.t(s.id().tip_key()), cat.t(s.id().severity().key()))
}

/// The "Undo" hover of an applied result: what it takes back and the key that does it.
pub fn undo_tip(ctx: &egui::Context, cat: &Catalog, n: usize, old: &str) -> String {
    let keys = ctx.format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z));
    let what = cat.plural("ai.status.undo_what", n as u64);
    format!("{}\n{old}", cat.tf("ai.status.undo_tip", &[("what", &what), ("keys", &keys)]))
}

/// Causes the hint already names are not repeated in English under the error.
pub fn shows_raw_detail(k: super::logic::ErrKind) -> bool {
    use super::logic::ErrKind as K;
    matches!(k, K::Model | K::Protocol | K::Internal | K::Disk | K::Server | K::Diverged)
}

/// Title of the window: the assistant's progress in front of the project, so a window in the
/// background still tells. Seconds are left out: the title would change every second.
pub fn window_title(cat: &Catalog, i: &Inputs, base: String) -> String {
    let part = match derive(i).into_iter().find(|s| !s.id().is_save()) {
        Some(Status::Working { step: Some((k, n)), .. }) => cat.tf(
            "ai.status.title_working_step",
            &[("k", &k.to_string()), ("n", &n.to_string())],
        ),
        Some(Status::Working { step: None, .. }) => cat.t("ai.status.title_working"),
        Some(Status::Waiting) => cat.t("ai.status.title_waiting"),
        Some(Status::KeyRejected) => cat.t("ai.status.key_rejected"),
        _ => return base,
    };
    format!("{part} \u{b7} {base}")
}

// ---- reading the real state --------------------------------------------------------------------

thread_local! {
    static LATEST: RefCell<Inputs> = RefCell::new(Inputs::default());
    static MODEL: RefCell<ModelCache> = RefCell::new(ModelCache::default());
}

/// The inputs of the last frame of the panel (one frame old for the surfaces drawn before it).
pub fn latest() -> Inputs {
    LATEST.with(|l| l.borrow().clone())
}

pub fn publish(i: Inputs) {
    LATEST.with(|l| *l.borrow_mut() = i);
}

#[derive(Default)]
struct ModelCache {
    key: Option<(u64, u64)>,
    at: f64,
    linked: bool,
    origin: u64,
    /// Wait before the next read: grows with the model, a check of a big one is not free.
    wait: f64,
    counts: (u64, u64, u64),
}

/// Rows per extra `MODEL_EVERY_S` of waiting between two reads.
const SLOW_PER_ROWS: u64 = 2000;
/// The longest wait between two reads of a changing model.
const SLOWEST_WAIT_S: f64 = 30.0;

/// Seconds between two reads of a model with `rows` values of the assistant; bigger models wait longer.
pub fn model_wait(rows: u64) -> f64 {
    (MODEL_EVERY_S * (1 + rows / SLOW_PER_ROWS) as f64).min(SLOWEST_WAIT_S)
}

/// Whether the model-wide counts must be read again: never read, or the model moved and the
/// last read is old enough. A step in the middle of a transaction (`key.0 == MAX`) never asks.
pub fn model_due(prev: Option<(u64, u64)>, key: (u64, u64), since_s: f64) -> bool {
    model_due_after(prev, key, since_s, MODEL_EVERY_S)
}

/// `model_due` with the wait of the last read.
pub fn model_due_after(prev: Option<(u64, u64)>, key: (u64, u64), since_s: f64, wait: f64) -> bool {
    key.0 != u64::MAX && (prev.is_none() || (prev != Some(key) && since_s >= wait))
}

/// (values the assistant set, of them unchecked, ERP gaps) of the model; ERP gaps only with a link.
/// While an Apply holds the stand-in the last counts stay: the stand-in is not the project.
pub fn model_counts(ed: &crate::editor::Editor, linked: bool, now: f64) -> (u64, u64, u64) {
    model_counts_in(ed, linked, now, crate::ai::apply_job::away())
}

fn model_counts_in(ed: &crate::editor::Editor, linked: bool, now: f64, away: bool) -> (u64, u64, u64) {
    let key = ed.cache_key();
    let origin = ed.model.origin();
    MODEL.with(|m| {
        let mut m = m.borrow_mut();
        if away {
            return m.counts;
        }
        // another file or a changed link: the old numbers are not these
        if m.key.is_some() && (m.linked != linked || m.origin != origin) && key.0 != u64::MAX {
            m.key = None;
        }
        if model_due_after(m.key, key, now - m.at, m.wait) {
            let src = ed.model.value_srcs().unwrap_or_default();
            let made = src.iter().filter(|(_, s)| s.kind.by_ai()).count() as u64;
            let open = src.iter().filter(|(_, s)| s.needs_review()).count() as u64;
            let gaps = if linked {
                ddc_model::checks::run_with_build(
                    &ed.model,
                    Some(&["missing_params"]),
                    &ddc_model::checks::CheckScope::All,
                    500,
                )
                .map_or(0, |f| f.len() as u64)
            } else {
                0
            };
            m.key = Some(key);
            m.at = now;
            m.linked = linked;
            m.origin = origin;
            m.wait = model_wait(src.len() as u64);
            m.counts = (made, open, gaps);
        }
        m.counts
    })
}

/// A read of the counts that did not touch the model: for the tests of the cache.
#[cfg(test)]
pub(super) fn cached_origin() -> Option<u64> {
    MODEL.with(|m| m.borrow().key.map(|_| m.borrow().origin))
}
#[cfg(test)]
pub(super) fn counts_in(ed: &crate::editor::Editor, linked: bool, now: f64, away: bool) -> (u64, u64, u64) {
    model_counts_in(ed, linked, now, away)
}
#[cfg(test)]
pub(super) fn forget_counts() {
    MODEL.with(|m| *m.borrow_mut() = ModelCache::default());
}

/// The panel's part of the inputs. `limit_pct` is measured where the chips are known.
pub fn from_panel(
    st: &super::PanelUi,
    f: &super::Facts,
    now: f64,
    limit_pct: Option<u32>,
) -> Inputs {
    let kind = st.error.as_ref().map(super::logic::classify);
    let row = super::stream_status::stream_status(&st.stream, web_time::Instant::now());
    let work = f.busy.then(|| {
        let p = super::card::progress(&st.log, true);
        let step = (!p.segs.is_empty()).then(|| {
            let k = p.running.as_ref().map_or(p.segs.len(), |(i, _)| i + 1);
            (k, p.segs.len())
        });
        (row.secs, step)
    });
    let key_rejected = kind == Some(super::logic::ErrKind::Auth);
    let ready = !st.profiles.is_empty() && st.active_ready();
    Inputs {
        work,
        asking: !f.busy && !st.restored && !super::asks::waiting(&st.log).is_empty(),
        draft: f.plan.as_ref().is_some_and(|p| !p.items.is_empty() || !p.diff.is_empty()),
        key_rejected,
        connected: ready.then(|| {
            if st.profiles.get(st.profile).is_some_and(super::connect::is_local) {
                Where::Local
            } else {
                Where::Cloud
            }
        }),
        limit_pct,
        offline_secs: st
            .error
            .as_ref()
            .filter(|e| super::retry::auto_kind(e) == super::logic::ErrKind::Network)
            .and_then(|_| st.retry.remaining(now)),
        ..Inputs::default()
    }
}

/// All inputs of this frame: the panel's, the document's, the background task, the model's.
pub fn read(
    st: &super::PanelUi,
    f: &super::Facts,
    app: &crate::shell::EditorApp,
    now: f64,
    limit_pct: Option<u32>,
) -> Inputs {
    let mut i = from_panel(st, f, now, limit_pct);
    i.save = crate::shell::status_bar::save_kind(app);
    i.task = crate::shell::tasks_ui::current(app)
        .map(|j| (j.title, (!j.indeterminate).then(|| (j.fraction * 100.0).round() as u32)));
    i.problems = crate::shell::status_bar::fault_total(app);
    let (made, open, gaps) = model_counts(&app.ed, crate::shell::status_bar::erp_linked(app), now);
    i.ai_made = made;
    i.unverified = open;
    i.erp_gaps = gaps;
    i
}

/// Share of the context the next message weighs, from the limit's own start.
pub fn limit_pct(st: &super::PanelUi, cx: &super::Cx<'_>) -> Option<u32> {
    let context = super::budget::context_of(st);
    let chips = super::budget::live_chips(st, cx);
    let b = super::budget::measure(&st.input, &chips, context);
    (b.context > 0).then(|| (b.tokens * 100 / u64::from(b.context)).min(u64::from(u32::MAX)) as u32)
}

// ---- drawing ---------------------------------------------------------------------------------

fn poly(c: Pos2, r: f32, n: usize, turn: f32) -> Vec<Pos2> {
    (0..n)
        .map(|i| {
            let a = turn + std::f32::consts::TAU * i as f32 / n as f32;
            pos2(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

/// Draws `shape` centred at `c`, `size` points high, in `col`. Static: nothing moves, so
/// reduced motion needs no case.
pub fn paint_shape(p: &Painter, c: Pos2, size: f32, shape: Shape, col: Color32) {
    let r = size / 2.0;
    let w = (size / 8.0).max(1.5);
    let line = Stroke::new(w, col);
    let up = -std::f32::consts::FRAC_PI_2;
    match shape {
        Shape::Arc => {
            let pts: Vec<Pos2> = (0..=18)
                .map(|i| {
                    let a = up + 1.5 * std::f32::consts::PI * i as f32 / 18.0;
                    pos2(c.x + (r - w / 2.0) * a.cos(), c.y + (r - w / 2.0) * a.sin())
                })
                .collect();
            p.add(Draw::line(pts, line));
        }
        Shape::Diamond => {
            p.add(Draw::convex_polygon(poly(c, r, 4, up), col, Stroke::NONE));
        }
        Shape::DiamondOutline => {
            p.add(Draw::closed_line(poly(c, r - w / 2.0, 4, up), line));
        }
        Shape::Square => {
            let h = r * 0.8;
            let sq = vec![
                pos2(c.x - h, c.y - h),
                pos2(c.x + h, c.y - h),
                pos2(c.x + h, c.y + h),
                pos2(c.x - h, c.y + h),
            ];
            p.add(Draw::closed_line(sq, line));
        }
        Shape::Check => {
            let pts = vec![
                pos2(c.x - r * 0.75, c.y),
                pos2(c.x - r * 0.2, c.y + r * 0.55),
                pos2(c.x + r * 0.8, c.y - r * 0.55),
            ];
            p.add(Draw::line(pts, line));
        }
        Shape::Dot => {
            p.circle_filled(c, r * 0.55, col);
        }
        Shape::Bars => {
            for dy in [-0.55f32, 0.0, 0.55] {
                let y = c.y + r * dy;
                p.line_segment([pos2(c.x - r * 0.8, y), pos2(c.x + r * 0.8, y)], line);
            }
        }
        Shape::Triangle => {
            p.add(Draw::convex_polygon(poly(c + vec2(0.0, r * 0.1), r, 3, up), col, Stroke::NONE));
        }
        Shape::Octagon => {
            p.add(Draw::convex_polygon(
                poly(c, r, 8, std::f32::consts::PI / 8.0),
                col,
                Stroke::NONE,
            ));
        }
        Shape::Ring => {
            p.circle_stroke(c, r - w / 2.0, line);
        }
        Shape::HalfDisc => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI + std::f32::consts::PI * i as f32 / 12.0;
                    pos2(c.x + r * a.cos(), c.y + r * 0.5 + r * a.sin())
                })
                .collect();
            p.add(Draw::convex_polygon(pts, col, Stroke::NONE));
        }
        Shape::Cross => {
            let d = r * 0.65;
            p.line_segment([pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], line);
            p.line_segment([pos2(c.x - d, c.y + d), pos2(c.x + d, c.y - d)], line);
        }
        Shape::Spark => {
            let pts: Vec<Pos2> = (0..8)
                .map(|i| {
                    let rr = if i % 2 == 0 { r } else { r * 0.35 };
                    let a = up + std::f32::consts::TAU * i as f32 / 8.0;
                    pos2(c.x + rr * a.cos(), c.y + rr * a.sin())
                })
                .collect();
            p.add(Draw::convex_polygon(pts, col, Stroke::NONE));
        }
        Shape::Plus => {
            let d = r * 0.75;
            p.line_segment([pos2(c.x - d, c.y), pos2(c.x + d, c.y)], line);
            p.line_segment([pos2(c.x, c.y - d), pos2(c.x, c.y + d)], line);
        }
    }
}

/// Paints the shape of `s` in its colour.
pub fn paint(p: &Painter, th: &Theme, c: Pos2, size: f32, s: &Status) {
    paint_shape(p, c, size, s.id().shape(), th.c(s.id().token()));
}

/// One status as a line: shape and word, with the hover text. The word is cut to the room that
/// is left after `reserve` (a button the caller puts after it).
pub fn row(ui: &mut Ui, th: &Theme, cat: &Catalog, s: &Status, reserve: f32) -> egui::Response {
    let text = ddc_ui::rtl::display(&word(cat, s)).into_owned();
    let room = vec2((ui.available_width() - reserve).max(icon_size::SM), ui.spacing().interact_size.y);
    let inner = ui.allocate_ui_with_layout(room, ddc_ui::i18n::layout_dir(), |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(icon_size::SM, icon_size::SM), Sense::hover());
        paint(ui.painter(), th, r.center(), icon_size::SM, s);
        ui.add(
            egui::Label::new(
                egui::RichText::new(&text).font(th.font(Role::Label)).color(th.c("text.primary")),
            )
            .selectable(false)
            .truncate(),
        );
    });
    let resp = ui.interact(inner.response.rect, inner.response.id.with("status"), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &text));
    widgets::rich_tooltip(resp, th, &text, &tip(cat, s), "")
}

/// A small mark at the top end of `anchor` (a tab icon): the shape on a disc of the surface.
pub fn mark(p: &Painter, th: &Theme, anchor: Rect, s: &Status) {
    let at = anchor.right_top();
    p.circle_filled(at, icon_size::XS * 0.6, th.c("bg.panel"));
    paint(p, th, at, icon_size::XS, s);
}
