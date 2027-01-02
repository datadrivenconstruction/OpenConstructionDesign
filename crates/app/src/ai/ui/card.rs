// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant as a card over the views: it floats at a corner of the drawing, grows with its
//! content up to a limit, folds to one round button, and can be pinned back to the side panel.
//! Geometry is plain rectangles (`rect_for`, `place_from`, `free_part`) so it is tested without
//! a window; `frame` draws it after the views, from the same `chat::panel` the side panel uses.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use ddc_model::ElKey;
use ddc_ui::icons::IconCache;
use ddc_ui::theme::Role;
use ddc_ui::{widgets, Theme};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, Id, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder,
};

use super::kit::{space, Button};
use super::steps::{self, State};
use super::{chat, logic, Action, Cx, Entry, Facts, PanelUi};
use crate::shell::EditorApp;
use crate::ui_kit::KitScroll;

/// Distance to the edges of the views, and the room kept around the card (`space.md`).
pub const GAP: f32 = 12.0;
pub const DEFAULT_W: f32 = 376.0;
pub const MIN_W: f32 = 320.0;
pub const WIDEST: f32 = 560.0;
pub const MIN_H: f32 = 280.0;
/// A drag that ends this close to a side snaps to `GAP`.
pub const SNAP: f32 = 24.0;
pub const BUTTON: f32 = 44.0;
pub const PILL_H: f32 = 36.0;
/// Views narrower than this start with the card folded.
pub const NARROW: f32 = 640.0;
/// A strip of the views smaller than this is not a place to look at the model.
pub const MIN_FREE: f32 = 160.0;
const HEADER_H: f32 = 36.0;
const EDGE: f32 = 8.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 8.0;
const LINE_H: f32 = 3.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The side panel, as before. The runtime default, so a bare `PanelUi` keeps its old look.
    #[default]
    Pinned,
    Card,
    Collapsed,
}

impl Mode {
    fn key(self) -> &'static str {
        match self {
            Mode::Pinned => "pinned",
            Mode::Card => "card",
            Mode::Collapsed => "collapsed",
        }
    }

    fn of(s: &str) -> Mode {
        match s {
            "pinned" => Mode::Pinned,
            "collapsed" => Mode::Collapsed,
            _ => Mode::Card,
        }
    }
}

/// Where the card stands: a corner of the views, an offset from its two edges, a width and the
/// most height it may take (0: only the views limit it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// At the reading end: right in left-to-right scripts, left in right-to-left ones.
    pub end: bool,
    pub dx: f32,
    pub dy: f32,
    /// The bottom corner is the anchor, so the input stays put while the card grows up.
    pub bottom: bool,
    pub w: f32,
    pub h_max: f32,
}

impl Default for Place {
    fn default() -> Self {
        Place { end: true, dx: GAP, dy: GAP, bottom: true, w: DEFAULT_W, h_max: 0.0 }
    }
}

/// The side the pinned panel docks to, beside the views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dock {
    /// The far end of the reading direction: right in left-to-right scripts.
    #[default]
    End,
    Left,
    Right,
}

impl Dock {
    fn key(self) -> &'static str {
        match self {
            Dock::End => "end",
            Dock::Left => "left",
            Dock::Right => "right",
        }
    }

    fn of(s: &str) -> Dock {
        match s {
            "left" => Dock::Left,
            "right" => Dock::Right,
            _ => Dock::End,
        }
    }
}

/// The screen side of the pinned panel.
pub fn dock_side(d: Dock, rtl: bool) -> egui::panel::Side {
    match d {
        Dock::Left => egui::panel::Side::Left,
        Dock::Right => egui::panel::Side::Right,
        Dock::End if rtl => egui::panel::Side::Left,
        Dock::End => egui::panel::Side::Right,
    }
}

/// W6: a drawing tool that starts folds the open card for its run, so clicks reach the drawing;
/// the end of the tool brings the card back. Returns whether the card stays out of the way.
pub fn tool_away(was: bool, now: bool, away: bool) -> bool {
    match (was, now) {
        (false, true) => true,
        (true, false) => false,
        _ => away,
    }
}

/// What is kept between runs; a file of its own next to the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CardPrefs {
    pub mode: Mode,
    pub place: Place,
    pub dock: Dock,
}

impl CardPrefs {
    /// What a first start gets: the floating card.
    pub fn fresh() -> Self {
        CardPrefs { mode: Mode::Card, place: Place::default(), dock: Dock::End }
    }

    pub fn text(&self) -> String {
        let p = &self.place;
        format!(
            "ai_chat_mode={}\nai_dock_side={}\nai_card_side={}\nai_card_dx={}\nai_card_dy={}\nai_card_anchor={}\nai_card_w={}\nai_card_h_max={}\n",
            self.mode.key(),
            self.dock.key(),
            if p.end { "end" } else { "start" },
            p.dx,
            p.dy,
            if p.bottom { "bottom" } else { "top" },
            p.w,
            p.h_max
        )
    }

    pub fn parse(s: &str) -> Self {
        let mut c = Self::fresh();
        let num = |v: &str| ddc_model::parse_invariant(v).map(|x| x as f32).filter(|x| x.is_finite());
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')) {
            let v = v.trim();
            match k.trim() {
                "ai_chat_mode" => c.mode = Mode::of(v),
                "ai_dock_side" => c.dock = Dock::of(v),
                "ai_card_side" => c.place.end = v != "start",
                "ai_card_anchor" => c.place.bottom = v != "top",
                "ai_card_dx" => c.place.dx = num(v).unwrap_or(c.place.dx),
                "ai_card_dy" => c.place.dy = num(v).unwrap_or(c.place.dy),
                "ai_card_w" => c.place.w = num(v).unwrap_or(c.place.w),
                "ai_card_h_max" => c.place.h_max = num(v).unwrap_or(c.place.h_max),
                _ => {}
            }
        }
        c.place.dx = c.place.dx.clamp(0.0, 10_000.0);
        c.place.dy = c.place.dy.clamp(0.0, 10_000.0);
        c.place.w = c.place.w.clamp(MIN_W, 4000.0);
        c.place.h_max = c.place.h_max.clamp(0.0, 10_000.0);
        c
    }

    /// The file next to the settings file; none for an app that keeps no settings.
    pub fn file_for(prefs: &Path) -> PathBuf {
        prefs.with_file_name("ai_card.prefs")
    }

    pub fn read(file: &Path) -> Option<Self> {
        std::fs::read_to_string(file).ok().map(|s| Self::parse(&s))
    }

    pub fn write(&self, file: &Path) {
        // a settings file that cannot be written leaves the card where it is this run
        let _ = crate::safe_file::write_atomic_mkdir(file, self.text().as_bytes());
    }
}

// ---- geometry -------------------------------------------------------------------------------

/// Width in `v`: at most 560, 45 % of the views and never wider than they are less two gaps;
/// at least 320 where that fits.
pub fn width_for(v: Rect, want: f32) -> f32 {
    let room = (v.width() - 2.0 * GAP).max(1.0);
    let max = (v.width() * 0.45).min(WIDEST).min(room).max(MIN_W.min(room));
    want.clamp(MIN_W.min(max), max)
}

/// Height for `content` tall content: up to the views less two gaps (or the person's limit).
pub fn height_for(v: Rect, content: f32, h_max: f32) -> f32 {
    let mut max = (v.height() - 2.0 * GAP).max(1.0);
    if h_max > 0.0 {
        max = max.min(h_max.max(MIN_H.min(max)));
    }
    content.clamp(MIN_H.min(max), max)
}

/// The side the card stands on, as a screen side: true is right.
pub fn on_right(p: &Place, rtl: bool) -> bool {
    p.end != rtl
}

/// The rectangle of a `size` box at the corner `p` names, always inside `v`.
pub fn rect_of(v: Rect, p: &Place, size: egui::Vec2, rtl: bool) -> Rect {
    let x = if on_right(p, rtl) { v.right() - p.dx - size.x } else { v.left() + p.dx };
    let y = if p.bottom { v.bottom() - p.dy - size.y } else { v.top() + p.dy };
    let x = x.clamp(v.left(), (v.right() - size.x).max(v.left()));
    let y = y.clamp(v.top(), (v.bottom() - size.y).max(v.top()));
    Rect::from_min_size(pos2(x, y), size)
}

/// The open card for `content` tall content.
pub fn rect_for(v: Rect, p: &Place, content: f32, rtl: bool) -> Rect {
    let size = vec2(width_for(v, p.w), height_for(v, content, p.h_max));
    rect_of(v, p, size, rtl)
}

/// The folded button at the same corner.
pub fn button_rect(v: Rect, p: &Place, rtl: bool) -> Rect {
    rect_of(v, p, vec2(BUTTON, BUTTON), rtl)
}

/// `r` moved the least that puts it inside `v`.
pub fn clamp_into(v: Rect, r: Rect) -> Rect {
    let dx = (v.left() - r.left()).max(0.0) - (r.right() - v.right()).max(0.0);
    let dy = (v.top() - r.top()).max(0.0) - (r.bottom() - v.bottom()).max(0.0);
    r.translate(vec2(dx, dy))
}

/// The place a card dropped at `card` takes: the nearest corner, the offsets from it, and
/// whether each offset snapped to `GAP`.
pub fn place_from(v: Rect, p: &Place, card: Rect, rtl: bool) -> (Place, bool, bool) {
    let right = card.center().x > v.center().x;
    let bottom = card.center().y > v.center().y;
    let mut dx = if right { v.right() - card.right() } else { card.left() - v.left() }.max(0.0);
    let mut dy = if bottom { v.bottom() - card.bottom() } else { card.top() - v.top() }.max(0.0);
    let (sx, sy) = (dx <= SNAP, dy <= SNAP);
    if sx {
        dx = GAP;
    }
    if sy {
        dy = GAP;
    }
    (Place { end: right != rtl, dx, dy, bottom, ..*p }, sx, sy)
}

/// The part of `pane` the model can be looked at in with `card` over it: the biggest strip
/// beside or above or below the card (grown by a gap) that is at least 160 by 160, else all of
/// the pane.
pub fn free_of(pane: Rect, card: Rect) -> Rect {
    let c = card.expand(GAP);
    if !c.intersects(pane) {
        return pane;
    }
    [
        Rect::from_min_max(pane.min, pos2(c.left(), pane.max.y)),
        Rect::from_min_max(pos2(c.right(), pane.min.y), pane.max),
        Rect::from_min_max(pane.min, pos2(pane.max.x, c.top())),
        Rect::from_min_max(pos2(pane.min.x, c.bottom()), pane.max),
    ]
    .into_iter()
    .filter(|r| r.width() >= MIN_FREE && r.height() >= MIN_FREE)
    .max_by(|a, b| a.area().total_cmp(&b.area()))
    .unwrap_or(pane)
}

/// A point on the card takes the click; a point outside it belongs to the drawing.
pub fn covers(card: Rect, at: egui::Pos2) -> bool {
    card.contains(at)
}

thread_local! {
    /// The open card of the last frame, where the views can read it.
    static COVER: Cell<Option<Rect>> = const { Cell::new(None) };
}

thread_local! {
    /// The folded card's button and Stop pill in the last frame.
    static PILL: Cell<Option<Rect>> = const { Cell::new(None) };
}

/// The rectangle under the view tabs: neither the card nor its button covers them.
pub fn under_tabs(area: Rect) -> Rect {
    let top = (area.top() + crate::shell::panels::view_tabs_h()).min(area.bottom());
    Rect::from_min_max(pos2(area.left(), top), area.max)
}

pub fn set_pill(r: Option<Rect>) {
    PILL.with(|c| c.set(r));
}

/// How far the chips along the bottom of `free` move up so the Stop pill does not cover them
/// (their row then stands 62 from the bottom).
pub fn hud_lift(free: Rect) -> f32 {
    const ROW: f32 = 62.0;
    const MARGIN: f32 = 12.0;
    const CHIP: f32 = 24.0;
    let row = Rect::from_min_max(pos2(free.left(), free.bottom() - MARGIN - CHIP), pos2(free.right(), free.bottom() - MARGIN));
    match PILL.with(Cell::get) {
        Some(p) if p.intersects(row) => ROW - MARGIN,
        _ => 0.0,
    }
}

/// The keyboard is in the assistant: its input or a widget of the card.
pub fn holds_focus(ctx: &egui::Context) -> bool {
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return false;
    };
    let layers = ["ddc.ai.card", "ddc.ai.card.button", "ddc.ai.card.pill"];
    id == chat::composer_id()
        || ctx.read_response(id).is_some_and(|r| layers.iter().any(|l| r.layer_id.id == Id::new(*l)))
}

thread_local! {
    /// The input of the panel in this frame, open card or pinned.
    static INPUT: Cell<Option<Rect>> = const { Cell::new(None) };
    /// The same for the recent-commands bar, and the work column of an AI tab over the views.
    static UNDER_BAR: Cell<[Option<Rect>; 2]> = const { Cell::new([None; 2]) };
}

pub(crate) fn set_input(r: Rect) {
    INPUT.with(|c| c.set(Some(r)));
    set_bar_input(r);
}

/// An input the recent-commands bar keeps off; one in the middle of its panel is no matter for
/// the messages.
pub(super) fn set_bar_input(r: Rect) {
    UNDER_BAR.with(|c| c.set([Some(r), c.get()[1]]));
}

pub(super) fn set_tab_work(r: Rect) {
    UNDER_BAR.with(|c| c.set([c.get()[0], Some(r)]));
}

/// The input and the AI tab's work column of this frame, for the recent-commands bar.
pub fn take_under_bar() -> [Option<Rect>; 2] {
    UNDER_BAR.with(Cell::take)
}

/// What pop-up messages keep off, best first: the card, or at least its input; the folded button.
pub fn toast_keep() -> Vec<Rect> {
    let input = INPUT.with(Cell::take);
    [cover(), input, PILL.with(Cell::get)].into_iter().flatten().collect()
}

pub fn set_cover(r: Option<Rect>) {
    COVER.with(|c| c.set(r));
}

pub fn cover() -> Option<Rect> {
    COVER.with(Cell::get)
}

/// The free part of `pane` under the card of the last frame; all of it with no card.
pub fn free_part(pane: Rect) -> Rect {
    cover().map_or(pane, |c| free_of(pane, c))
}

/// How far the recent-commands bar in the left bottom corner rises over the folded button.
pub fn bar_lift(area: Rect) -> f32 {
    hud_lift(Rect::from_min_max(area.min, pos2(area.center().x, area.max.y)))
}

/// The room of the recent-commands bar: beside the open card, above the folded button.
pub fn recent_area(area: Rect) -> Rect {
    let mut r = free_part(area);
    r.max.y -= bar_lift(r);
    r
}

/// The open card leaves no part of `area` to work in.
pub fn fills(area: Rect) -> bool {
    cover().is_some_and(|c| free_of(area, c).intersects(c))
}

/// A 3D camera framing `b` inside the free part of `pane` instead of all of it.
pub fn fit_camera(
    cam: &mut ddc_render::OrbitCamera,
    b: &ddc_render::Aabb,
    aspect: f32,
    pane: Option<Rect>,
) {
    let Some(pane) = pane else {
        crate::viewport::frame_box(cam, b, aspect);
        return;
    };
    let free = free_part(pane);
    if free == pane || free.height() < 1.0 || pane.height() < 1.0 {
        crate::viewport::frame_box(cam, b, aspect);
        return;
    }
    crate::viewport::frame_box(cam, b, free.width() / free.height());
    // the field of view is vertical: a shorter free part needs the model smaller
    cam.distance *= pane.height() / free.height();
    let d = free.center() - pane.center();
    cam.pan(d.x, d.y, pane.height());
}

// ---- progress -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seg {
    Done,
    Run,
    Failed,
    Stopped,
}

/// The steps of the turn in progress, one segment each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub segs: Vec<Seg>,
    /// Index and catalog name of the step that runs.
    pub running: Option<(usize, String)>,
    pub busy: bool,
}

impl Progress {
    pub fn done(&self) -> usize {
        self.segs.iter().filter(|s| **s == Seg::Done).count()
    }

    pub fn failed(&self) -> bool {
        self.segs.contains(&Seg::Failed)
    }

    /// Share of finished steps for the ring; 0 while only the model is awaited.
    pub fn share(&self) -> f32 {
        if self.segs.is_empty() {
            0.0
        } else {
            self.done() as f32 / self.segs.len() as f32
        }
    }
}

/// Steps after the last request of the person. A step still marked running when nothing is
/// busy was stopped.
pub fn progress(log: &[Entry], busy: bool) -> Progress {
    let from = log.iter().rposition(|e| matches!(e, Entry::User(_))).map_or(0, |i| i + 1);
    let mut p = Progress { busy, ..Progress::default() };
    for e in &log[from..] {
        let Entry::Tool(s) = e else { continue };
        let seg = match s.state() {
            State::Ok => Seg::Done,
            State::Failed => Seg::Failed,
            State::Cancelled => Seg::Stopped,
            State::Running if busy => {
                p.running = Some((p.segs.len(), s.name.clone()));
                Seg::Run
            }
            State::Running => Seg::Stopped,
        };
        p.segs.push(seg);
    }
    p
}

/// New answers since the card was folded; an open question or a draft counts as one.
pub fn unread(log: &[Entry], seen: usize, waiting: bool) -> usize {
    let n = log.iter().skip(seen).filter(|e| matches!(e, Entry::Assistant(_) | Entry::Applied(_))).count();
    if n == 0 && waiting {
        1
    } else {
        n
    }
}

// ---- state ----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Collapse,
    Expand,
    Pin,
    Unpin,
    Left,
    Right,
    Reset,
    /// Pin the panel to this screen side.
    Dock(Dock),
}

#[derive(Default)]
pub struct CardUi {
    pub prefs: CardPrefs,
    file: Option<PathBuf>,
    /// The settings were read: only an app that went through `init` offers "Unpin".
    ready: bool,
    /// A place was chosen before `init`: it is written there, not read over.
    placed: bool,
    /// The person opened the card by hand in views too narrow for it.
    pub hand_open: bool,
    /// A drawing tool started over the open card: folded until it ends (`tool_away`).
    pub tool_away: bool,
    tool_was: bool,
    /// The card is drawn as the button this frame.
    pub folded_now: bool,
    /// A tool of the drawing takes typed values this frame.
    pub tool_types: bool,
    /// The card is drawn inside the side panel this frame.
    pub in_side: bool,
    /// The panel draws the card's own buttons this frame.
    pub in_card: bool,
    /// How much taller the open card may still get in these views.
    pub grow: f32,
    /// The focused widget of the card that must see Esc before the drawing does.
    pub keep_esc: Option<Id>,
    /// What another panel shows under the tabs, and whose it is.
    pub line: Option<(&'static str, Line)>,
    seen_len: usize,
    drag: Option<Rect>,
    drag_off: bool,
}

impl CardUi {
    pub fn init(&mut self, prefs_file: Option<&Path>) {
        self.file = prefs_file.map(CardPrefs::file_for);
        // a place chosen before the first frame stands over the stored one
        if std::mem::take(&mut self.placed) {
            self.save();
        } else {
            self.prefs = self.file.as_deref().and_then(CardPrefs::read).unwrap_or_else(CardPrefs::fresh);
        }
        self.ready = true;
    }

    /// The card is not pinned: it floats or is folded.
    pub fn floating(&self) -> bool {
        self.prefs.mode != Mode::Pinned
    }

    pub fn pinned(&self) -> bool {
        self.prefs.mode == Mode::Pinned
    }

    /// Puts the assistant back where `p` had it; kept for the next start.
    pub(super) fn place_as(&mut self, p: CardPrefs) {
        self.prefs = p;
        self.placed = !self.ready;
        self.hand_open = false;
        self.save();
    }

    /// Pins the card as a panel at `dock`; kept for the next start.
    pub(super) fn pin_at(&mut self, dock: Dock) {
        self.prefs.mode = Mode::Pinned;
        self.prefs.dock = dock;
        self.placed = !self.ready;
        self.hand_open = false;
        self.save();
    }

    fn save(&self) {
        if let Some(f) = &self.file {
            self.prefs.write(f);
        }
    }

    /// A restored conversation starts folded, for this run only: the saved preference stays.
    pub fn fold_restored(&mut self, log_len: usize) {
        if self.floating() {
            self.prefs.mode = Mode::Collapsed;
            self.hand_open = false;
            self.seen_len = log_len;
        }
    }

    pub fn apply(&mut self, c: Cmd, log_len: usize) {
        let rtl = ddc_ui::i18n::rtl();
        match c {
            Cmd::Collapse => {
                self.prefs.mode = Mode::Collapsed;
                self.hand_open = false;
                self.seen_len = log_len;
            }
            Cmd::Expand => {
                self.prefs.mode = Mode::Card;
                self.hand_open = true;
                self.tool_away = false;
                self.seen_len = log_len;
            }
            Cmd::Pin => self.prefs.mode = Mode::Pinned,
            Cmd::Unpin => self.prefs.mode = Mode::Card,
            Cmd::Left => self.prefs.place.end = rtl,
            Cmd::Right => self.prefs.place.end = !rtl,
            Cmd::Reset => self.prefs.place = Place::default(),
            Cmd::Dock(d) => {
                self.prefs.mode = Mode::Pinned;
                self.prefs.dock = d;
            }
        }
        self.drag = None;
        self.save();
    }
}

// ---- a line of another panel ----------------------------------------------------------------

/// A line another panel shows under the tabs of the assistant: a text and up to two buttons.
/// All texts are already in the app's language.
#[derive(Clone, PartialEq)]
pub struct Line {
    pub tone: ddc_ui::widgets::Tone,
    pub text: String,
    pub buttons: Vec<LineButton>,
}

#[derive(Clone, PartialEq)]
pub struct LineButton {
    pub label: String,
    /// What it does, on hover.
    pub tip: String,
}

const LINE_BUTTONS: usize = 2;

thread_local! {
    static LINE: RefCell<Option<(&'static str, Line)>> = const { RefCell::new(None) };
    static PRESS: Cell<Option<(&'static str, usize)>> = const { Cell::new(None) };
}

/// Shows `line` this frame: call it every frame, before the card is drawn. With no offer the
/// line takes no room. The first offer of a frame wins.
pub fn offer_line(owner: &'static str, line: Line) {
    if !line.text.trim().is_empty() {
        LINE.with(|l| {
            l.borrow_mut().get_or_insert((owner, line));
        });
    }
}

/// The button of `owner`'s line that was pressed since the last call, counted from 0.
pub fn line_pressed(owner: &str) -> Option<usize> {
    let (who, i) = PRESS.with(Cell::get)?;
    (who == owner).then(|| {
        PRESS.with(|p| p.set(None));
        i
    })
}

/// The line under the tabs: in one row, or the buttons under the text where that is too narrow.
pub(super) fn line(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>) {
    let Some((owner, line)) = &st.card.line else {
        return;
    };
    let th = cx.th;
    let ink = match line.tone {
        ddc_ui::widgets::Tone::Neutral => th.c("text.primary"),
        tone => tone.foreground(th.sem()),
    };
    let font = th.font(Role::Label);
    let buttons: Vec<Button<'_>> = line
        .buttons
        .iter()
        .take(LINE_BUTTONS)
        .map(|b| Button::secondary(&b.label).small().tooltip(&b.tip, ""))
        .collect();
    let gutter = ui.spacing().scroll.allocated_width();
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width() - gutter);
        let shaped = ddc_ui::rtl::display(&line.text).into_owned();
        let text_w = ui.painter().layout_no_wrap(shaped.clone(), font.clone(), ink).size().x;
        let gap = ui.spacing().item_spacing.x;
        let buttons_w = buttons.iter().map(|b| b.width(ui, th) + gap).sum::<f32>();
        let mut press = None;
        let mut put = |ui: &mut Ui, i: usize, b: Button<'_>| {
            if b.show(ui, th).clicked() {
                press = Some(i);
            }
        };
        let room = ui.available_width();
        let one_row = text_w + buttons_w <= room;
        if !one_row {
            super::asks::words(ui, &line.text, font.clone(), ink);
        }
        if one_row || (buttons_w - gap <= room && !buttons.is_empty()) {
            super::kit::row(ui, |ui| {
                if one_row {
                    let text = egui::RichText::new(shaped).font(font).color(ink);
                    ui.add(egui::Label::new(text).selectable(false).extend());
                }
                buttons.into_iter().enumerate().for_each(|(i, b)| put(ui, i, b));
            });
        } else {
            // longer labels stand under each other
            for (i, b) in buttons.into_iter().enumerate() {
                super::kit::row(ui, |ui| put(ui, i, b));
            }
        }
        if let Some(i) = press {
            PRESS.with(|p| p.set(Some((*owner, i))));
            ui.ctx().request_repaint();
        }
    });
    ui.add_space(space::XS);
}

// ---- the panel's own buttons ----------------------------------------------------------------

/// Collapse, pin and the position menu, at the far end of the header.
pub(super) fn header_buttons(
    ui: &mut Ui,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    past: bool,
    acts: &mut Vec<Action>,
) {
    let (th, cat) = (cx.th, cx.cat);
    // the registry names the control of every panel; the card is the assistant's floating form
    let name = crate::shell::panel_fold::def("ai_chat")
        .and_then(|d| crate::shell::panel_fold::text(cat, d, false, None))
        .map_or_else(|| cat.t("ai.card.collapse"), |t| t.name);
    let tip = format!("{name}  ·  Ctrl+J");
    if widgets::icon_button(ui, icons, th, "chevron-down", false, &tip).clicked() {
        acts.push(Action::Card(Cmd::Collapse));
    }
    if widgets::icon_button(ui, icons, th, "pin", false, &cat.t("ai.card.pin")).clicked() {
        acts.push(Action::Card(Cmd::Pin));
    }
    let menu = widgets::icon_button(ui, icons, th, "context-menu", false, &cat.t("ai.card.menu"));
    egui::Popup::menu(&menu).show(|ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            let label = ddc_ui::rtl::display(&cat.t("ai.card.new")).into_owned();
            if Button::quiet(&label).show(ui, th).clicked() {
                acts.push(Action::Leave(super::Leave::New));
            }
            if past {
                let label = ddc_ui::rtl::display(&cat.t("ai.card.previous")).into_owned();
                if Button::quiet(&label).show(ui, th).clicked() {
                    acts.push(Action::Leave(super::Leave::Previous));
                }
            }
            ui.separator();
            for (key, cmd) in [
                ("ai.card.left", Cmd::Left),
                ("ai.card.right", Cmd::Right),
                ("ai.card.reset", Cmd::Reset),
            ] {
                let label = ddc_ui::rtl::display(&cat.t(key)).into_owned();
                if Button::quiet(&label).show(ui, th).clicked() {
                    acts.push(Action::Card(cmd));
                }
            }
            ui.separator();
            // M6: a dock beside the views leaves the drawing whole
            for (key, d) in [("ai.dock.left", Dock::Left), ("ai.dock.right", Dock::Right)] {
                let label = ddc_ui::rtl::display(&cat.t(key)).into_owned();
                let tip = cat.t("ai.dock.hint");
                if Button::quiet(&label).tooltip(&tip, "").show(ui, th).clicked() {
                    acts.push(Action::Card(Cmd::Dock(d)));
                }
            }
        });
    });
}

/// The pinned panel's move to the other side of the views.
pub(super) fn dock_swap_button(
    ui: &mut Ui,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    dock: Dock,
    acts: &mut Vec<Action>,
) {
    let (key, to) = match dock_side(dock, ddc_ui::i18n::rtl()) {
        egui::panel::Side::Left => ("ai.dock.right", Dock::Right),
        egui::panel::Side::Right => ("ai.dock.left", Dock::Left),
    };
    if widgets::icon_button(ui, icons, cx.th, super::glyph::DOCK_SWAP, false, &cx.cat.t(key)).clicked() {
        acts.push(Action::Card(Cmd::Dock(to)));
    }
}

/// Leaving this talk would stop an answer or drop a draft: asked first.
pub(super) fn leave_question(ui: &mut Ui, st: &PanelUi, cx: &Cx<'_>, acts: &mut Vec<Action>) {
    if st.leaving.is_none() {
        return;
    }
    let (th, cat) = (cx.th, cx.cat);
    super::kit::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        super::kit::say(ui, th, &cat.t("ai.card.leave"), Role::Body, "text.primary");
        super::kit::row_wrapped(ui, |ui| {
            if Button::secondary(&cat.t("ai.card.leave_yes")).show(ui, th).clicked() {
                acts.push(Action::LeaveAnswer(true));
            }
            if Button::quiet(&cat.t("ai.card.leave_no")).show(ui, th).clicked() {
                acts.push(Action::LeaveAnswer(false));
            }
        });
    });
    ui.add_space(space::XS);
}

/// The side panel's way back to the card.
pub(super) fn unpin_button(
    ui: &mut Ui,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    acts: &mut Vec<Action>,
) {
    if widgets::icon_button(ui, icons, cx.th, "unpin", false, &cx.cat.t("ai.card.unpin")).clicked() {
        acts.push(Action::Card(Cmd::Unpin));
    }
}

/// Seconds of a motion; none with reduced motion.
fn motion(th: &Theme, secs: f32) -> f32 {
    if th.reduced_motion {
        0.0
    } else {
        secs
    }
}

/// 0 to 1 over 160 ms from the frame the card opens; back to 0 while it is folded.
fn appear(ctx: &egui::Context, th: &Theme, open: bool) -> f32 {
    let id = Id::new("ddc.ai.card.appear");
    let secs = motion(th, 0.16);
    if secs == 0.0 {
        ctx.data_mut(|d| d.insert_temp(id, open));
        return if open { 1.0 } else { 0.0 };
    }
    ctx.animate_bool_with_time(id, open, secs)
}

fn need_id() -> Id {
    Id::new("ddc.ai.card.need")
}

/// The panel draws inside the floating card this frame (read by the parts that differ there).
pub fn active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(need_id().with("active"))).unwrap_or(false)
}

pub(super) fn set_active(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(need_id().with("active"), on));
}

/// Height of the header and tabs above the conversation, measured by the dialog.
pub(super) fn note_chrome(ui: &Ui) {
    let h = ui.cursor().min.y - ui.max_rect().min.y;
    ui.ctx().data_mut(|d| d.insert_temp(need_id().with("chrome"), h));
}

/// Height the conversation and the composer want, measured by the dialog.
pub(super) fn note_need(ctx: &egui::Context, h: f32) {
    ctx.data_mut(|d| d.insert_temp(need_id(), h));
}

fn content_height(ctx: &egui::Context) -> f32 {
    let (chrome, need) = ctx.data(|d| {
        (d.get_temp::<f32>(need_id().with("chrome")), d.get_temp::<f32>(need_id()))
    });
    match (chrome, need) {
        (Some(c), Some(n)) => c + n + 2.0 * PAD_Y,
        _ => MIN_H,
    }
}

// ---- markers for what the card hides -------------------------------------------------------

/// Side of a marker tag.
pub const TAG: f32 = 20.0;
const TAG_INSET: f32 = 14.0;
const TAG_MERGE: f32 = 24.0;
const TAGS_SHOWN: usize = 12;
/// A row of a tag's list, and how many of them it shows before it scrolls.
const TAG_ROW: f32 = 24.0;
const TAG_ROWS: f32 = 8.0;
const TAG_LIST_W: f32 = 176.0;

/// A tag at the edge of the free part, for `n` elements that lie under the card.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub at: Pos2,
    pub dir: egui::Vec2,
    pub n: usize,
    /// Model centre of the first element the tag stands for.
    pub to: [f32; 3],
    /// Where the others of the tag are: its list opens them.
    pub rest: Vec<[f32; 3]>,
}

/// Elements whose centre is on `pane` but not on `free` get a tag at the free part's edge,
/// nearest to the element; tags within 24 of each other merge into one that counts. With no room
/// for another tag an element joins the nearest one: none is left out.
pub fn tags(pane: Rect, free: Rect, centres: impl IntoIterator<Item = (Pos2, [f32; 3])>) -> Vec<Tag> {
    let mut out: Vec<Tag> = vec![];
    let card = cover();
    for (c, to) in centres {
        // only a centre under the card or off the pane gets a tag: one in another strip
        // beside the card is visible, though it is not in `free`
        let under = card.filter(|k| k.contains(c));
        if pane.contains(c) && under.is_none() {
            continue;
        }
        let edge = match under {
            // no strip is big enough: the tag stands at the card's edge
            Some(k) if free == pane && pane.contains(c) => card_edge(pane, k, c),
            _ => crate::ai::ghost::edge_arrow(free, c, TAG_INSET),
        };
        // a place on the card moves to the card's edge
        let edge = match (edge, card) {
            (Some(a), Some(k)) if k.expand(TAG / 2.0).contains(a.tip) => card_edge(pane, k, k.clamp(c)),
            (e, _) => e,
        };
        let Some(a) = edge else { continue };
        let full = out.len() >= TAGS_SHOWN;
        let near = out
            .iter_mut()
            .map(|t| ((t.at - a.tip).length(), t))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .filter(|(d, _)| full || *d < TAG_MERGE);
        match near {
            Some((_, t)) => {
                t.n += 1;
                t.rest.push(to);
            }
            None => out.push(Tag { at: a.tip, dir: a.dir, n: 1, to, rest: vec![] }),
        }
    }
    out
}

/// The place outside `card`, on `pane`, nearest to `c` under it.
fn card_edge(pane: Rect, card: Rect, c: Pos2) -> Option<crate::ai::ghost::EdgeArrow> {
    const OUT: f32 = TAG / 2.0 + 10.0;
    let room = pane.shrink(TAG / 2.0);
    [
        (pos2(card.left() - OUT, c.y), vec2(1.0, 0.0)),
        (pos2(card.right() + OUT, c.y), vec2(-1.0, 0.0)),
        (pos2(c.x, card.top() - OUT), vec2(0.0, 1.0)),
        (pos2(c.x, card.bottom() + OUT), vec2(0.0, -1.0)),
    ]
    .into_iter()
    .filter(|(at, _)| room.contains(*at))
    .min_by(|a, b| a.0.distance(c).total_cmp(&b.0.distance(c)))
    .map(|(tip, dir)| crate::ai::ghost::EdgeArrow { tip, dir })
}

/// The view a tag stands in: its click moves that view, and two views never share a tag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TagView {
    pub pane: Rect,
    pub in_3d: bool,
    /// The tag of the selected element, not of an AI element.
    pub selected: bool,
}

thread_local! {
    /// A tag was clicked: the model point to bring into the free part.
    static GOTO: Cell<Option<[f32; 3]>> = const { Cell::new(None) };
    /// The view of that tag.
    static GOTO_IN: Cell<Option<TagView>> = const { Cell::new(None) };
}

pub fn take_goto() -> Option<[f32; 3]> {
    GOTO.with(Cell::take)
}

/// The area of the `i`th tag of a view.
pub fn tag_id(view: Option<TagView>, i: usize) -> Id {
    let (d3, sel) = view.map_or((false, false), |v| (v.in_3d, v.selected));
    Id::new(("ddc.ai.card.tag", d3, sel, i))
}

/// The tags over the drawing: a square with the count (none for one element) and the arrow.
/// A tag has an area of its own above the drawing, so a click on it never reaches the canvas
/// (the selection stays); it asks for the camera to bring its element into the free part.
pub fn paint_tags(p: &egui::Painter, tags: &[Tag], fill: Color32, ink: Color32) {
    paint_tags_in(p, tags, fill, ink, None);
}

/// `paint_tags` in a known view.
pub fn paint_tags_in(p: &egui::Painter, tags: &[Tag], fill: Color32, ink: Color32, view: Option<TagView>) {
    if tags.is_empty() {
        return;
    }
    let ctx = p.ctx();
    for (i, t) in tags.iter().enumerate() {
        let tip = match t.n {
            1 => crate::tr("ai.card.tag", &[]),
            n => crate::tr("ai.card.tag_many", &[("n", &n.to_string())]),
        };
        let count = match t.n {
            1 => String::new(),
            n if n > 99 => "99+".to_owned(),
            n => format!("+{n}"),
        };
        let count = p.layout_no_wrap(count, egui::TextStyle::Small.resolve(&ctx.style()), ink);
        let hit = Rect::from_center_size(t.at, vec2(TAG.max(count.size().x + 6.0), TAG));
        let r = egui::Area::new(tag_id(view, i))
            .order(Order::Middle)
            .fixed_pos(hit.min)
            .constrain(false)
            .sense(Sense::CLICK)
            .show(ctx, |ui| ui.allocate_rect(hit, Sense::click()))
            .inner;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &tip));
        let r = r.on_hover_text(ddc_ui::rtl::display(&tip).into_owned());
        if r.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let go = if t.n == 1 {
            r.clicked().then_some(t.to)
        } else {
            egui::Popup::menu(&r).sense(Sense::CLICK).show(|ui| tag_list(ui, r.id, t)).and_then(|s| s.inner)
        };
        if let Some(to) = go {
            GOTO.with(|g| g.set(Some(to)));
            GOTO_IN.with(|g| g.set(view));
            ctx.request_repaint();
        }
        crate::ai::ghost::paint_arrow(p, &crate::ai::ghost::EdgeArrow { tip: t.at + t.dir * (TAG / 2.0 + 8.0), dir: t.dir }, fill);
        p.rect_filled(hit, 4.0, fill);
        if r.has_focus() {
            p.rect_stroke(hit.expand(2.0), 4.0, Stroke::new(2.0, ink), StrokeKind::Outside);
        }
        p.galley(hit.center() - count.size() / 2.0, count, ink);
    }
}

/// The elements of one tag; the picked one's place. Only the rows in sight and one on each side
/// exist, so Tab walks through thousands.
fn tag_list(ui: &mut Ui, id: Id, t: &Tag) -> Option<[f32; 3]> {
    let mut go = None;
    ui.set_width(TAG_LIST_W);
    egui::ScrollArea::vertical().id_salt(id.with("list")).max_height(TAG_ROW * TAG_ROWS).kit_show(ui, |ui| {
        let whole = Rect::from_min_size(ui.max_rect().min, vec2(ui.available_width(), TAG_ROW * t.n as f32));
        ui.allocate_rect(whole, Sense::hover());
        let seen = |y: f32| ((y - whole.top()) / TAG_ROW).max(0.0) as usize;
        let (first, last) = (seen(ui.clip_rect().top()).saturating_sub(1), (seen(ui.clip_rect().bottom()) + 2).min(t.n));
        let vis = ui.visuals().clone();
        let rtl = ddc_ui::i18n::rtl();
        for k in first..last {
            let row = Rect::from_min_size(whole.min + vec2(0.0, TAG_ROW * k as f32), vec2(whole.width(), TAG_ROW));
            let name = crate::tr("ai.card.tag_row", &[("n", &(k + 1).to_string())]);
            let r = ui.interact(row, id.with(("row", k)), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
            if r.gained_focus() {
                ui.scroll_to_rect(row, None);
            }
            if r.hovered() || r.has_focus() {
                ui.painter().rect_filled(row, 4.0, vis.widgets.hovered.weak_bg_fill);
            }
            if r.has_focus() {
                ui.painter().rect_stroke(row, 4.0, vis.selection.stroke, StrokeKind::Inside);
            }
            let (x, align) = match rtl {
                true => (row.right() - space::SM, Align2::RIGHT_CENTER),
                false => (row.left() + space::SM, Align2::LEFT_CENTER),
            };
            let font = egui::TextStyle::Body.resolve(ui.style());
            let shown = ddc_ui::rtl::display(&name).into_owned();
            ui.painter().text(pos2(x, row.center().y), align, shown, font, vis.text_color());
            if r.clicked() {
                go = std::iter::once(&t.to).chain(&t.rest).nth(k).copied();
                ui.close();
            }
        }
    });
    go
}

// ---- keys -----------------------------------------------------------------------------------

/// What Ctrl+J does to the floating card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JKey {
    /// The assistant is closed: open it and focus the input.
    Open,
    /// Folded: open the card and focus the input.
    Expand,
    /// Open, focus elsewhere: focus the input.
    FocusInput,
    /// Focus in the input: fold.
    Collapse,
}

pub fn ctrl_j(open: bool, folded: bool, composer_focused: bool) -> JKey {
    if !open {
        JKey::Open
    } else if folded {
        JKey::Expand
    } else if composer_focused {
        JKey::Collapse
    } else {
        JKey::FocusInput
    }
}

/// What one Esc does inside the card, first match wins. None of them clears text or folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Esc {
    CloseMenu,
    ClosePreview,
    Stop,
    /// Focus goes back to the drawing.
    Blur,
    Nothing,
}

pub fn esc_step(menu_open: bool, preview_open: bool, running: bool, focus_in_card: bool) -> Esc {
    if menu_open {
        Esc::CloseMenu
    } else if preview_open {
        Esc::ClosePreview
    } else if running {
        Esc::Stop
    } else if focus_in_card {
        Esc::Blur
    } else {
        Esc::Nothing
    }
}

/// The option an arrow key moves to from `cur` among `len`; the ends hold.
pub fn next_option(len: usize, cur: usize, down: bool) -> usize {
    if len == 0 {
        0
    } else if down {
        (cur + 1).min(len - 1)
    } else {
        cur.saturating_sub(1)
    }
}

// ---- jump to latest -------------------------------------------------------------------------

/// How far above the end the talk is scrolled before the "latest" pill shows.
pub const JUMP_AWAY: f32 = 48.0;

/// Distance of the viewport's bottom from the end of the content.
pub fn away_from_end(offset: f32, view_h: f32, content_h: f32) -> f32 {
    (content_h - (offset + view_h)).max(0.0)
}

fn jump_id() -> Id {
    Id::new("ddc.ai.card.jump")
}

/// The talk is asked to go to its end on the next frame.
pub(super) fn jump_wanted(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(jump_id())).unwrap_or(false)
}

/// The talk is scrolled up: the row under it offers the way back. The row makes the talk lower,
/// so it is further from its end with the row than without, and the row does not flicker.
pub(super) fn note_away(ctx: &egui::Context, away: f32, log_len: usize) {
    let (id, far) = (jump_id().with("far"), away > JUMP_AWAY);
    let was = ctx.data_mut(|d| {
        if !far {
            d.insert_temp(jump_id().with("mark"), log_len);
        }
        let was = d.get_temp(id).unwrap_or(false);
        d.insert_temp(id, far);
        was
    });
    if was != far {
        ctx.request_repaint();
    }
}

pub(super) fn jump_shown(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(jump_id().with("far"))).unwrap_or(false)
}

/// The way to the end of the talk, in a row of its own between the talk and the input: over the
/// talk it would lie on text. It counts what came since the person left the end. New text never
/// moves a talk that is scrolled up.
pub(super) fn jump_pill(ui: &mut Ui, cx: &Cx<'_>, log_len: usize) {
    let mark_id = jump_id().with("mark");
    let mark = ui.ctx().data_mut(|d| *d.get_temp_mut_or(mark_id, log_len));
    let new = log_len.saturating_sub(mark);
    let label = if new == 0 {
        cx.cat.t("ai.card.jump")
    } else {
        cx.cat.plural("ai.card.jump_new", new as u64)
    };
    if Button::secondary(&label).small().show(ui, cx.th).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(jump_id(), true));
        ui.ctx().request_repaint();
    }
}

fn undo_id() -> Id {
    Id::new("ddc.ai.card.undo")
}

/// The Undo button of the applied change `op_seq` was drawn, whole in the talk or not.
pub(super) fn note_undo(ctx: &egui::Context, op_seq: i64, seen: bool) {
    let was = ctx.data_mut(|d| {
        let was = d.get_temp::<(i64, bool)>(undo_id());
        d.insert_temp(undo_id(), (op_seq, seen));
        was
    });
    if was != Some((op_seq, seen)) {
        ctx.request_repaint();
    }
}

/// The change the last answer made, when Undo would take back just that and its own button is
/// scrolled out of sight. With the row the talk is lower, so a button seen then is seen without.
pub(super) fn undo_wanted(ctx: &egui::Context, log: &[Entry], top: Option<(i64, i64)>) -> Option<i64> {
    let last = log.iter().rev().take_while(|e| !matches!(e, Entry::User(_))).find_map(|e| match e {
        Entry::Applied(r) => Some(r),
        _ => None,
    })?;
    let noted = ctx.data(|d| d.get_temp::<(i64, bool)>(undo_id()));
    let hidden = noted == Some((last.op_seq, false));
    (hidden && last.gate(top) == super::receipt::Gate::Ready).then_some(last.op_seq)
}

/// The row between the talk and the input: the way to its end, and Undo of the last change.
pub(super) fn jump_row(ui: &mut Ui, cx: &Cx<'_>, log_len: usize, jump: bool, undo: Option<i64>, acts: &mut Vec<Action>) {
    // centred by the width the buttons had in the last frame
    let id = undo_id().with("row_w");
    let last: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let lead = ((ui.available_width() - last) / 2.0).max(0.0);
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, ddc_ui::i18n::layout_dir(), |ui| {
        ui.spacing_mut().item_spacing.x = space::SM;
        ui.add_space(lead);
        let r = ui.scope(|ui| {
            if jump {
                jump_pill(ui, cx, log_len);
            }
            if let Some(seq) = undo {
                let tip = cx.cat.t("ai.receipt.undo.tip");
                if Button::secondary(&cx.cat.t("ai.receipt.undo")).small().tooltip(&tip, "").show(ui, cx.th).clicked() {
                    acts.push(Action::UndoApplied(seq));
                }
            }
        });
        let w = r.response.rect.width();
        if (w - last).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(id, w));
            ui.ctx().request_repaint();
        }
    });
}

// ---- drawing --------------------------------------------------------------------------------

/// The card's fill without its alpha: lines of the drawing never show through the text.
pub fn solid_fill(th: &Theme) -> Color32 {
    let [r, g, b, _] = th.c("bg.overlay").to_srgba_unmultiplied();
    Color32::from_rgb(r, g, b)
}

/// The card's surface: shadow, fill, border, and a rectangle that takes the pointer so nothing
/// under it sees a click, a drag or the wheel. `add` draws the content. Surfaces and handles take
/// no keyboard focus (`Sense::CLICK`, not `click()`): Tab would stop on something unseen.
pub fn shell<R>(ctx: &egui::Context, id: Id, th: &Theme, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    shell_with(ctx, id, th, rect, 1.0, add)
}

/// `shell` at `opacity`, for the fade of an opening card.
fn shell_with<R>(
    ctx: &egui::Context,
    id: Id,
    th: &Theme,
    rect: Rect,
    opacity: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let radius = CornerRadius::same(th.radius("lg").round().clamp(0.0, 255.0) as u8);
    egui::Area::new(id)
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .sense(Sense::CLICK)
        .show(ctx, |ui| {
            ui.set_opacity(opacity);
            let p = ui.painter().clone();
            p.add(th.shadow(3).as_shape(rect, radius));
            p.rect_filled(rect, radius, solid_fill(th));
            let line = th.elevation_outline(3).unwrap_or(Stroke::new(1.0, th.c("border.overlay")));
            p.rect_stroke(rect, radius, line, StrokeKind::Inside);
            ui.allocate_rect(rect, Sense::CLICK);
            add(ui)
        })
        .inner
}

/// The segments along the top edge while a turn runs.
fn paint_line(ui: &Ui, th: &Theme, rect: Rect, p: &Progress) {
    if !p.busy {
        return;
    }
    let segs: Vec<Seg> = if p.segs.is_empty() { vec![Seg::Run] } else { p.segs.clone() };
    let gap = 2.0;
    let (x0, x1) = (rect.left() + PAD_X, rect.right() - PAD_X);
    let w = ((x1 - x0) - gap * (segs.len() as f32 - 1.0)) / segs.len() as f32;
    let t = ui.ctx().input(|i| i.time) as f32;
    let accent = th.c("ai.accent");
    let painter = ui.painter();
    for (i, s) in segs.iter().enumerate() {
        let x = x0 + i as f32 * (w + gap);
        let r = Rect::from_min_size(pos2(x, rect.top() + 1.0), vec2(w.max(1.0), LINE_H));
        let cr = CornerRadius::same(2);
        match s {
            Seg::Done => {
                painter.rect_filled(r, cr, accent);
            }
            Seg::Failed => {
                painter.rect_filled(r, cr, th.c("error"));
            }
            Seg::Stopped => {
                painter.rect_filled(r, cr, th.c("border.strong"));
            }
            Seg::Run => {
                painter.rect_filled(r, cr, accent.gamma_multiply(0.3));
                let part = r.width() * 0.45;
                let at = if th.reduced_motion { 0.0 } else { ((t * 2.2).sin() * 0.5 + 0.5) * (r.width() - part) };
                painter.rect_filled(Rect::from_min_size(pos2(r.left() + at, r.top()), vec2(part, LINE_H)), cr, accent);
            }
        }
    }
    if !th.reduced_motion {
        ui.ctx().request_repaint();
    }
}

#[derive(Default)]
struct Out {
    cmds: Vec<Cmd>,
    /// Width or limit changed by dragging an edge.
    place: Option<Place>,
    save: bool,
}

#[allow(clippy::too_many_arguments)]
fn open_card(
    ctx: &egui::Context,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    facts: &Facts,
    acts: &mut Vec<Action>,
    hot: &mut Option<Vec<ElKey>>,
    area: Rect,
    prog: &Progress,
    out: &mut Out,
    shown: f32,
    closing: bool,
) {
    let (th, rtl) = (cx.th, ddc_ui::i18n::rtl());
    let mut place = st.card.prefs.place;
    // the height follows the content over 120 ms
    let content = ctx.animate_value_with_time(Id::new("ddc.ai.card.h"), content_height(ctx), motion(th, 0.12));
    let rect = match st.card.drag {
        Some(r) => r,
        None => rect_for(area, &place, content, rtl),
    };
    // the free part is where the card stands, not where it is on its way to; a closing one covers nothing
    if !closing {
        set_cover(Some(rect));
    }
    st.card.grow = (height_for(area, f32::INFINITY, place.h_max) - rect.height()).max(0.0);
    let rect = rect.translate(vec2(0.0, (1.0 - shown) * 8.0));
    let id = Id::new("ddc.ai.card");
    let right = on_right(&place, rtl);
    st.card.in_card = true;
    shell_with(ctx, id, th, rect, shown, |ui| {
        // before the content: its buttons sit on top and take their own clicks
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
        let hr = ui.interact(head, id.with("head"), Sense::CLICK | Sense::DRAG);
        if hr.double_clicked() {
            out.cmds.push(Cmd::Reset);
        }
        if hr.drag_started() {
            st.card.drag = Some(rect);
            st.card.drag_off = false;
        }
        if hr.dragged() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                st.card.drag = None;
                st.card.drag_off = true;
            }
            if !st.card.drag_off {
                if let Some(r) = st.card.drag {
                    st.card.drag = Some(clamp_into(area, r.translate(hr.drag_delta())));
                }
            }
        }
        if let (Some(r), true) = (st.card.drag, hr.dragged()) {
            let (_, sx, sy) = place_from(area, &place, r, rtl);
            let line = Stroke::new(2.0, th.c("ai.accent"));
            let p = ui.ctx().layer_painter(egui::LayerId::new(Order::Middle, id.with("snap")));
            if sx {
                let x = if r.center().x > area.center().x { area.right() - GAP } else { area.left() + GAP };
                p.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], line);
            }
            if sy {
                let y = if r.center().y > area.center().y { area.bottom() - GAP } else { area.top() + GAP };
                p.line_segment([pos2(area.left(), y), pos2(area.right(), y)], line);
            }
        }
        if hr.drag_stopped() {
            if let (Some(r), false) = (st.card.drag.take(), st.card.drag_off) {
                st.card.prefs.place = place_from(area, &place, r, rtl).0;
                out.save = true;
            }
            st.card.drag_off = false;
        }
        // the edge towards the middle sets the width, the free edge above or below the limit
        let side = if right {
            Rect::from_min_max(rect.left_top() + vec2(0.0, GAP), rect.left_bottom() + vec2(EDGE, -GAP))
        } else {
            Rect::from_min_max(rect.right_top() + vec2(-EDGE, GAP), rect.right_bottom() - vec2(0.0, GAP))
        };
        let tall = if place.bottom {
            Rect::from_min_max(rect.left_top() + vec2(GAP, 0.0), rect.right_top() + vec2(-GAP, EDGE))
        } else {
            Rect::from_min_max(rect.left_bottom() + vec2(GAP, -EDGE), rect.right_bottom() - vec2(GAP, 0.0))
        };
        let wr = ui.interact(side, id.with("edge.w"), Sense::CLICK | Sense::DRAG);
        let hr2 = ui.interact(tall, id.with("edge.h"), Sense::CLICK | Sense::DRAG);
        if wr.hovered() || wr.dragged() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if hr2.hovered() || hr2.dragged() {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if wr.double_clicked() || hr2.double_clicked() {
            out.cmds.push(Cmd::Reset);
        }
        if wr.dragged() {
            let dx = wr.drag_delta().x;
            place.w = width_for(area, rect.width() + if right { -dx } else { dx });
            out.place = Some(place);
        }
        if hr2.dragged() {
            let dy = hr2.drag_delta().y;
            let now = if place.h_max > 0.0 { place.h_max.min(rect.height()) } else { rect.height() };
            place.h_max = (now + if place.bottom { -dy } else { dy }).max(MIN_H);
            out.place = Some(place);
        }
        if wr.drag_stopped() || hr2.drag_stopped() {
            out.save = true;
        }
        let inner = rect.shrink2(vec2(PAD_X, PAD_Y));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.set_clip_rect(rect);
            crate::shell::pane_focus::anchor(ui, crate::shell::pane_focus::Pane::Chat);
            chat::panel(ui, st, cx, icons, facts, acts, hot);
        });
        paint_line(ui, th, rect, prog);
    });
    st.card.in_card = false;
}

fn arc(center: egui::Pos2, r: f32, from: f32, share: f32) -> Vec<egui::Pos2> {
    let n = ((48.0 * share).ceil() as usize).max(2);
    (0..=n)
        .map(|i| {
            let a = from + std::f32::consts::TAU * share * i as f32 / n as f32;
            pos2(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn folded_card(
    ctx: &egui::Context,
    st: &mut PanelUi,
    cx: &Cx<'_>,
    icons: &mut IconCache,
    facts: &Facts,
    acts: &mut Vec<Action>,
    area: Rect,
    prog: &Progress,
    out: &mut Out,
) {
    let (th, cat, rtl) = (cx.th, cx.cat, ddc_ui::i18n::rtl());
    let place = st.card.prefs.place;
    let r = button_rect(area, &place, rtl);
    let waiting = !super::asks::waiting(&st.log).is_empty()
        || facts.plan.as_deref().is_some_and(|p| !p.items.is_empty());
    let n = unread(&st.log, st.card.seen_len, waiting);
    // a turn in progress is not a failure, whatever the one before it left
    let bad = folded_bad(prog, st.error.is_some() || st.limit.is_some());
    let tip = if bad {
        cat.t("ai.card.error")
    } else if n > 0 {
        cat.plural("ai.card.unread", n as u64)
    } else {
        crate::shell::panel_fold::def("ai_chat")
            .and_then(|d| crate::shell::panel_fold::text(cat, d, true, None))
            .map_or_else(|| cat.t("ai.card.expand"), |t| t.name)
    };
    let clicked = shell_button(ctx, th, icons, r, prog, n, bad, rtl, &tip);
    if clicked {
        out.cmds.push(Cmd::Expand);
    }
    let taken = if prog.busy { r.union(pill(ctx, cx, r, prog, acts)) } else { r };
    set_pill(Some(taken));
}

/// The folded button shows the failure mark.
pub fn folded_bad(prog: &Progress, error: bool) -> bool {
    !prog.busy && (error || prog.failed())
}

#[allow(clippy::too_many_arguments)]
fn shell_button(
    ctx: &egui::Context,
    th: &Theme,
    icons: &mut IconCache,
    r: Rect,
    prog: &Progress,
    unread: usize,
    bad: bool,
    rtl: bool,
    tip: &str,
) -> bool {
    let id = Id::new("ddc.ai.card.button");
    let radius = CornerRadius::same((BUTTON / 2.0) as u8);
    egui::Area::new(id)
        .order(Order::Middle)
        .fixed_pos(r.min)
        .constrain(false)
        .sense(Sense::CLICK)
        .show(ctx, |ui| {
            let resp = ui.allocate_rect(r, Sense::click());
            let p = ui.painter().clone();
            p.add(th.shadow(2).as_shape(r, radius));
            p.rect_filled(r, radius, th.c("bg.overlay"));
            p.rect_stroke(r, radius, Stroke::new(1.0, th.c("border.overlay")), StrokeKind::Inside);
            let c = r.center();
            let ring = BUTTON / 2.0 - 2.0;
            p.circle_stroke(c, ring, Stroke::new(3.0, th.c("border.subtle")));
            let top = -std::f32::consts::FRAC_PI_2;
            let accent = th.c("ai.accent");
            if prog.busy && prog.segs.is_empty() {
                let t = if th.reduced_motion { 0.0 } else { ui.ctx().input(|i| i.time) as f32 * 2.0 };
                p.add(egui::Shape::line(arc(c, ring, top + t, 0.25), Stroke::new(3.0, accent)));
            } else if prog.share() > 0.0 {
                p.add(egui::Shape::line(arc(c, ring, top, prog.share().min(0.999)), Stroke::new(3.0, accent)));
            }
            if prog.busy && !th.reduced_motion {
                ui.ctx().request_repaint();
            }
            let icon = Rect::from_center_size(c, vec2(20.0, 20.0));
            icons.paint(ui, "spark", 20, icon, accent);
            let badge = pos2(if rtl { r.left() + 4.0 } else { r.right() - 4.0 }, r.top() + 4.0);
            let (fill, text, ink) = if bad {
                (Some(th.c("error")), "!".to_string(), th.c("danger.text_on"))
            } else if unread > 0 {
                (Some(accent), unread.min(99).to_string(), th.c("accent.text_on"))
            } else {
                (None, String::new(), accent)
            };
            if let Some(fill) = fill {
                p.circle_filled(badge, 9.0, fill);
                p.text(badge, Align2::CENTER_CENTER, text, th.font(Role::Caption), ink);
            }
            resp.on_hover_text(tip).clicked()
        })
        .inner
}

/// "Step 3 of 4 · Placing the door" and Stop, beside the folded button, while a turn runs.
fn pill(ctx: &egui::Context, cx: &Cx<'_>, btn: Rect, prog: &Progress, acts: &mut Vec<Action>) -> Rect {
    let (th, cat) = (cx.th, cx.cat);
    let text = match &prog.running {
        Some((i, name)) => cat.tf(
            "ai.card.pill",
            &[
                ("k", &(i + 1).to_string()),
                ("n", &prog.segs.len().to_string()),
                ("name", &steps::tool_name(cat, name)),
            ],
        ),
        None => cat.t("ai.card.pill_wait"),
    };
    let text = ddc_ui::rtl::display(&text).into_owned();
    let towards_right = btn.center().x < ctx.screen_rect().center().x;
    let (anchor, pivot) = if towards_right {
        (pos2(btn.right() + 8.0, btn.center().y), Align2::LEFT_CENTER)
    } else {
        (pos2(btn.left() - 8.0, btn.center().y), Align2::RIGHT_CENTER)
    };
    let shown = egui::Area::new(Id::new("ddc.ai.card.pill"))
        .order(Order::Middle)
        .pivot(pivot)
        .fixed_pos(anchor)
        .sense(Sense::CLICK)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(th.c("bg.overlay"))
                .stroke(Stroke::new(1.0, th.c("border.overlay")))
                .corner_radius(CornerRadius::same((PILL_H / 2.0) as u8))
                .shadow(th.shadow(2))
                .inner_margin(egui::Margin::symmetric(space::MD as i8, space::XS as i8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(text).font(th.font(Role::Label)).color(th.c("text.primary")),
                            )
                            .selectable(false),
                        );
                        if Button::secondary(&cat.t("ai.common.stop")).small().show(ui, th).clicked() {
                            acts.push(Action::Cancel);
                        }
                    });
                });
        });
    shown.response.rect
}

/// After the views: draws the card or its button when the assistant floats.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context, area: Rect) {
    let area = under_tabs(area);
    if let Some(p) = take_goto() {
        let from = GOTO_IN.with(Cell::take);
        bring_into_free(app, from.map_or(area, |f| f.pane), from.map_or(app.view3d, |f| f.in_3d), p);
    }
    let mut st = super::take_panel();
    set_cover(None);
    set_pill(None);
    let line = LINE.with(RefCell::take);
    if st.card.line != line {
        // the pinned panel was drawn before the views
        ctx.request_repaint();
        st.card.line = line;
    }
    st.card.in_side = st.side_docked() && st.card.ready;
    let mut offline = vec![];
    if st.floating() && !app.chrome_clean() && area.width() > 1.0 {
        offline = draw(&mut st, app, ctx, area);
    }
    super::put_panel(st);
    for id in offline {
        app.run(id);
    }
}

/// Centre the drawing on a model point in the part of `area` the card leaves free; no zoom.
fn bring_into_free(app: &mut EditorApp, area: Rect, in_3d: bool, p: [f32; 3]) {
    let free = free_part(area);
    if in_3d {
        let at = app.ed.scene_origin().to_scene(p.map(f64::from));
        app.view.nav.centre_animated_in(&mut app.view.camera, at, area);
    } else {
        app.plan.center = ddc_geom::v2(f64::from(p[0]), f64::from(p[1]));
        app.plan.shift_into(area, free);
    }
}

fn draw(st: &mut PanelUi, app: &mut EditorApp, ctx: &egui::Context, area: Rect) -> Vec<&'static str> {
    let facts = Facts::read();
    let busy = facts.busy || st.starting;
    let prog = progress(&st.log, busy);
    let narrow = area.width() < NARROW;
    st.card.tool_types = app.ed.is_busy()
        || app.plan.b.active()
        || app.view.e3.busy()
        || crate::sel_dims::typing().is_some();
    // a point the assistant itself asked for is picked with its question in view
    let tool = !st.point.active() && (app.active_command().is_some() || app.ed.tool_armed());
    st.card.tool_away = tool_away(st.card.tool_was, tool, st.card.tool_away);
    st.card.tool_was = tool;
    let folded = st.card.prefs.mode == Mode::Collapsed || (narrow && !st.card.hand_open) || st.card.tool_away;
    st.card.folded_now = folded;
    if !folded {
        st.card.seen_len = st.log.len();
    }
    let (view3d, palette_open) = (app.view3d, app.sh.palette.open);
    let (mut acts, mut hot, mut out) = (Vec::new(), None, Out::default());
    {
        let sh = &mut app.sh;
        let (th, cat, icons) = (&sh.theme, &sh.cat, &mut sh.icons);
        let cx = Cx { th, cat, ed: &app.ed, view3d, palette_open };
        if folded {
            let left = appear(ctx, th, false);
            // the card fades out over the button for 160 ms
            if left > 0.0 {
                open_card(ctx, st, &cx, icons, &facts, &mut acts, &mut hot, area, &prog, &mut out, left, true);
            }
            folded_card(ctx, st, &cx, icons, &facts, &mut acts, area, &prog, &mut out);
        } else {
            let shown = appear(ctx, th, true);
            open_card(ctx, st, &cx, icons, &facts, &mut acts, &mut hot, area, &prog, &mut out, shown, false);
        }
    }
    super::SHOWN.with(|v| v.set(st.visible() && !folded));
    if let Some(p) = out.place {
        st.card.prefs.place = p;
    }
    let n = st.log.len();
    for c in out.cmds {
        st.card.apply(c, n);
    }
    if out.save {
        st.card.save();
    }
    if let Some(keys) = hot {
        crate::ai::preview::set_hot(logic::hot_set(keys.into_iter()));
    }
    let mut offline = vec![];
    for a in acts {
        match a {
            Action::Offline(id) => offline.push(id),
            a => st.run(app, a),
        }
    }
    st.save_chat(app);
    offline
}
