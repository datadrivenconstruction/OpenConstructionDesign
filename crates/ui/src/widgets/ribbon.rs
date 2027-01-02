// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ribbon: tab strip (always visible) and a collapsible band of command buttons in titled groups
//! (surface R). Button size, collapse priority, split variants and group launchers come from the
//! commands json; geometry is the pure `ribbon_layout`. Commands the host has not implemented stay
//! in place, greyed, with a "coming soon" tooltip; a selection adds the accent-tinted contextual
//! tab "Modify | <category>". Alt alone shows key tips.
use super::ribbon_layout::{self as rl, GroupIn, ItemIn, KeyTips, Size, SplitState, Stage};
use super::ribbon_layout::{TipHit, TipLevel};
use crate::px;
use crate::theme::{ribbon as k, space, stroke, Role, Width};
use crate::icons::{tint, IconCache, Tint};
use crate::{Catalog, Command, Lang, Registry, Theme};
use egui::{pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::collections::{HashMap, HashSet};

pub struct Ribbon {
    pub tab: String,
    pub collapsed: bool,
    /// Tabs only and a tab was clicked: the band shows over the canvas until a command runs,
    /// the pointer presses elsewhere or Esc; the docked height stays the tab strip's.
    pub peek: bool,
    /// Key of the host's fold command, shown in the collapse caret's tooltip.
    pub toggle_keys: String,
    /// Small-buttons mode: no large buttons and no group titles.
    pub small: bool,
    /// Extra band height of the density (touch), set from the theme each frame: `band_extra`.
    pub band_extra: f32,
    /// Commands the host implements; others are drawn disabled. `None` — all enabled.
    pub available: Option<HashSet<String>>,
    /// Commands the current selection cannot take: id to the reason shown as the tooltip.
    pub blocked: HashMap<String, String>,
    /// Commands that mean nothing at this point: the band leaves them out.
    pub hidden: HashSet<String>,
    /// (tab, text): said beside the buttons of that tab while there is room; `\n` ends a line.
    pub note: Option<(String, String)>,
    /// Selection category for the contextual tab (`wall`, `duct`, …) and its caption.
    pub context: Option<(String, String)>,
    /// Tab to return to when the contextual tab goes away.
    prev_tab: Option<String>,
    /// Variant last chosen per split button.
    pub split: SplitState,
    /// Tabs put first on the strip, in this order (the user's focus); the rest keep theirs.
    pub tab_order: Vec<String>,
    /// The host shows the command search itself: the tab row draws no second one.
    pub host_search: bool,
    /// Width the host keeps at the end of the tab row, left of the collapse caret (an update
    /// pill); 0 keeps none.
    pub trailing_w: f32,
    /// Where that room was laid out this frame, for the host to draw into.
    pub trailing: Option<Rect>,
    /// Commands pinned to the host's quick access toolbar (host copies them in each frame).
    pub pins: Vec<String>,
    /// Most pins the toolbar takes; the pin row is disabled with the reason when full.
    pub pins_max: usize,
    /// A pin or unpin picked from a button's context menu: (command, pin). The host takes it.
    pub pin_ask: Option<(String, bool)>,
    /// Types the caret menu of a typed command (wall, door, window) lists, filled by the host.
    pub types: HashMap<String, Vec<TypeChoice>>,
    /// Command whose type list was open last frame: the host refreshes `types` for it.
    pub want_types: Option<String>,
    /// A type picked in a caret menu: (command, type id); the host takes it after the command ran.
    pub picked_type: Option<(String, i64)>,
    tips: KeyTips,
    /// The list whose letters were typed this frame (`list_tip`).
    tip_list: Option<String>,
    /// Commands of a tab that its band folded into a drop-down or the overflow menu last frame.
    folded: Option<(String, HashSet<String>)>,
    measured: Measured,
    /// The language of this frame runs right to left: the whole ribbon is drawn mirrored.
    rtl: bool,
}

/// The groups of the open tab with their arrangements over all widths.
#[derive(Clone)]
struct Band {
    ins: Vec<GroupIn>,
    min: Stage,
    m: rl::Metrics,
    ladder: rl::Ladder,
    last: Option<(f32, rl::Layout)>,
}

/// Text widths and the last layout, kept between frames: a frame at an unchanged width neither
/// measures a caption nor lays the band out again.
#[derive(Clone, Default)]
struct Measured {
    /// Language, pixel density and fonts the widths hold for, with the width of a sample text
    /// (it changes when a font of the language arrives later).
    of: Option<(Lang, f32, FontId, FontId, f32)>,
    text: std::cell::RefCell<HashMap<(bool, String), f32>>,
    band: Option<Band>,
    #[cfg(test)]
    built: usize,
}

impl Measured {
    fn width(&self, s: &str, title: bool, measure: impl FnOnce() -> f32) -> f32 {
        let key = (title, s.to_owned());
        *self.text.borrow_mut().entry(key).or_insert_with(measure)
    }

    fn layout(&mut self, ins: Vec<GroupIn>, avail: f32, min: Stage, m: rl::Metrics) -> rl::Layout {
        if !self.band.as_ref().is_some_and(|b| b.ins == ins && b.min == min && b.m == m) {
            let ladder = rl::Ladder::new(&ins, min, &m);
            self.band = Some(Band { ins, min, m, ladder, last: None });
            #[cfg(test)]
            {
                self.built += 1;
            }
        }
        let Some(b) = &mut self.band else { return rl::Layout::default() };
        match &b.last {
            Some((at, lay)) if *at == avail => lay.clone(),
            _ => {
                let lay = b.ladder.at(&b.ins, avail, &b.m);
                b.last = Some((avail, lay.clone()));
                lay
            }
        }
    }
}

/// Where a drop-down opens under its button: at the start edge, so the right edge in
/// right-to-left languages (the popup grows toward the middle of the window).
pub fn popup_align(rtl: bool) -> egui::RectAlign {
    if rtl {
        egui::RectAlign::BOTTOM_END
    } else {
        egui::RectAlign::BOTTOM_START
    }
}

/// `r` mirrored inside `span` when `rtl`: right-to-left languages read the ribbon from the right.
pub fn mirror(rtl: bool, span: Rect, r: Rect) -> Rect {
    if !rtl {
        return r;
    }
    let s = span.left() + span.right();
    Rect::from_x_y_ranges((s - r.right())..=(s - r.left()), r.y_range())
}

/// `x` mirrored inside `span` when `rtl`.
fn mirror_x(rtl: bool, span: Rect, x: f32) -> f32 {
    if rtl {
        span.left() + span.right() - x
    } else {
        x
    }
}

/// Text anchored at the start of a line: the left end, or the right one in right-to-left text.
fn start_align(rtl: bool) -> Align2 {
    if rtl {
        Align2::RIGHT_CENTER
    } else {
        Align2::LEFT_CENTER
    }
}

/// `tabs` with the known ones of `first` moved to the front in that order.
pub fn ordered_tabs(mut tabs: Vec<String>, first: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(tabs.len());
    for f in first {
        if let Some(i) = tabs.iter().position(|t| t == f) {
            out.push(tabs.remove(i));
        }
    }
    out.extend(tabs);
    out
}

/// Rectangle of a command's button drawn in this or the previous pass (tutorial highlight, F1
/// over a button); a split variant reports its parent's button. Hidden tabs report nothing.
pub fn button_rect(ctx: &egui::Context, id: &str) -> Option<Rect> {
    let (r, pass) = ctx.data(|d| d.get_temp::<(Rect, u64)>(egui::Id::new(("ribbon.rect", id))))?;
    (pass + 1 >= ctx.cumulative_pass_nr()).then_some(r)
}

/// The running tool is one of `cmds` or of their variants: the button they stand behind is lit.
fn holds(reg: &Registry, cmds: &[&Command], active: Option<&str>) -> bool {
    let is = |id: &str| active == Some(reg.resolve(id));
    cmds.iter().any(|c| is(&c.id) || c.variants.iter().any(|v| is(v)))
}

fn note_rect(ctx: &egui::Context, id: &str, r: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("ribbon.rect", id)), (r, pass)));
}

/// Contextual tab id.
pub const CTX_TAB: &str = "ctx";
/// Tab row extras (UI proposal section 05): search field width, icon button, glyph.
pub const SEARCH_W: f32 = 232.0;
pub const STRIP_BTN: f32 = 28.0;
const STRIP_ICON: f32 = 16.0;
/// Tools kept in the one-line ribbon.
pub const PINNED_MAX: usize = 7;
/// Opens the command palette (the search field) and the assistant (Ask AI).
pub const PALETTE_CMD: &str = "app.palette";
pub const ASK_AI_CMD: &str = "ai.home";
/// Tab shown when a requested id is unknown.
pub const DEFAULT_TAB: &str = "arch";

fn tab_is_valid(id: &str, known: &[String], ctx_open: bool) -> bool {
    (id == CTX_TAB && ctx_open) || known.iter().any(|t| t == id)
}

/// Maps a requested tab id to one the ribbon can show: known ids stay, aliases are accepted,
/// anything else becomes `arch` (or the first known tab when `arch` is missing).
pub fn resolve_tab(id: &str, known: &[String], ctx_open: bool) -> String {
    let id = id.trim();
    if tab_is_valid(id, known, ctx_open) {
        return id.to_string();
    }
    let alias = match id.to_ascii_lowercase().as_str() {
        "structure" | "struct" => "struct",
        "architecture" | "arch" => "arch",
        _ => "",
    };
    if known.iter().any(|t| t == alias) {
        return alias.to_string();
    }
    if known.iter().any(|t| t == DEFAULT_TAB) {
        return DEFAULT_TAB.to_string();
    }
    known.first().cloned().unwrap_or_else(|| DEFAULT_TAB.to_string())
}

/// Fill of the contextual tab body: the normal ribbon surface, never a tinted grey band that
/// reads as disabled; the context shows in the tab chip and the accent top rule.
pub fn ctx_body_fill(th: &Theme) -> Color32 {
    th.c("bg.panel")
}
pub const TAB_H: f32 = k::TAB_H;

/// The one fill behind a part of a button; fills are translucent, so a part never gets two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartFill {
    None,
    Hover,
    Selected,
    Pressed,
}

impl PartFill {
    fn color(self, th: &Theme) -> Option<Color32> {
        match self {
            PartFill::None => None,
            PartFill::Hover => Some(th.hover_fill()),
            PartFill::Selected => Some(th.c("accent.subtle")),
            PartFill::Pressed => Some(th.pressed_fill()),
        }
    }
}

/// Caption ink that reads on `fill`: the accent only on its own subtle fill.
fn fill_ink(th: &Theme, fill: PartFill) -> Color32 {
    if fill == PartFill::Selected {
        th.c("accent")
    } else {
        th.c("text.primary")
    }
}

/// Fill of one part, given `(hot, down)`: pressed beats selected beats hover.
fn part_fill(on: bool, (hot, down): (bool, bool)) -> PartFill {
    if down {
        PartFill::Pressed
    } else if on {
        PartFill::Selected
    } else if hot {
        PartFill::Hover
    } else {
        PartFill::None
    }
}

/// Fills of the main part and the caret (`None` caret: a plain button, second fill is none).
fn button_fills(on: bool, main: (bool, bool), caret: Option<(bool, bool)>) -> [PartFill; 2] {
    [part_fill(on, main), caret.map_or(PartFill::None, |c| part_fill(on, c))]
}

impl Default for Ribbon {
    fn default() -> Self {
        Self {
            tab: "arch".into(),
            collapsed: false,
            peek: false,
            toggle_keys: String::new(),
            small: false,
            band_extra: 0.0,
            available: None,
            blocked: Default::default(),
            hidden: HashSet::new(),
            note: None,
            context: None,
            prev_tab: None,
            split: SplitState::with_typed(TYPED),
            types: HashMap::new(),
            want_types: None,
            picked_type: None,
            tab_order: Vec::new(),
            trailing_w: 0.0,
            host_search: false,
            trailing: None,
            pins: Vec::new(),
            pins_max: 0,
            pin_ask: None,
            tips: KeyTips::default(),
            tip_list: None,
            folded: None,
            measured: Measured::default(),
            rtl: false,
        }
    }
}

/// Commands whose icon everyone reads without a caption: the only ones sized `small` (icon
/// only when the band narrows). Every other ribbon command keeps its label.
pub const ICON_ONLY: [&str; 2] = ["mod.cut", "mod.copy_clip"];

/// Ribbon panel of a command: explicit `group` or the id-derived default.
pub fn group_name(c: &Command) -> &str {
    c.group.as_deref().unwrap_or_else(|| group_of(&c.id))
}

/// Ribbon group of a command (caption key `rgroup.<g>`); groups keep registry order.
pub fn group_of(id: &str) -> &'static str {
    match id {
        "arch.wall" | "arch.wall_room" | "arch.curtain_wall" | "str.wall" => "walls",
        "arch.door" | "arch.window" | "arch.opening" => "openings",
        "arch.column" | "arch.floor" | "arch.ceiling" | "arch.roof" => "build",
        "arch.stair" | "arch.ramp" | "arch.railing" => "circ",
        "arch.room" | "arch.room_sep" | "arch.zone" => "rooms",
        "arch.component" | "arch.shaft" => "model",
        "mod.move" | "mod.copy" | "mod.rotate" | "mod.mirror" | "mod.array" => "transform",
        "mod.align" | "mod.offset" | "mod.trim" | "mod.split" | "mod.join" => "geometry",
        "view.plan" | "view.section" | "view.elevation" | "view.3d" | "arch.section" => "views",
        "view.zoom_fit" => "nav",
        "view.style" | "view.filters" | "view.template" | "view.thin_lines" => "graphics",
        "view.tile" | "view.sheet" | "view.place" | "view.schedule" | "view.diff" => "sheets",
        id if id.starts_with("mod.") => "edit",
        _ => "main",
    }
}

/// Rows of the band grow from the density, not from the constants: touch rows are the small
/// control height (32 pt), the rest keep the 24 pt rows. Returns the extra band height.
pub fn band_extra(th: &Theme) -> f32 {
    if is_touch(th) {
        (th.d().control_sm - k::ROW_H).max(0.0) * k::ROWS as f32
    } else {
        0.0
    }
}

/// Large buttons are taller than their content in a taller band: content sits in the middle.
fn large_dy(rect: Rect) -> f32 {
    ((rect.height() - k::BAND_H) / 2.0).max(0.0)
}

/// Body height under the tab strip: button band and group titles.
pub fn body_h(_wc: Width) -> f32 {
    k::PAD_Y + k::BAND_H + k::TITLE_H
}

/// One button: the command it stands for and, for a split button, the variant it runs now.
struct Entry<'a> {
    cmd: &'a Command,
    show: &'a Command,
    label: String,
    words: Vec<String>,
    wrap: rl::Wrap,
    size: Size,
}

impl Entry<'_> {
    /// Place among the main commands of the tab; a guest is none of them.
    fn daily(&self) -> Option<u8> {
        rl::daily(&self.cmd.id).filter(|_| !self.cmd.guest)
    }
}

struct GroupDraw<'a> {
    /// Group key: two groups may share a title in a language, never the key.
    key: &'a str,
    title: String,
    /// The title repeats the only command's name: the caption row stays empty.
    title_hidden: bool,
    title_wrap: rl::Wrap,
    title_words: Vec<String>,
    launcher: Option<&'a Command>,
    entries: Vec<Entry<'a>>,
    /// The folded group's own glyph where its first command's would mislead.
    icon: Option<&'static str>,
}

/// Commands of a tab as ribbon groups (variants and launchers folded in), large ones first in
/// each group, with the measured inputs of the pure layout. `tw(text, title)` measures one line.
fn build_groups<'a>(
    cmds: &[&'a Command],
    reg: &'a Registry,
    cat: &Catalog,
    split: &SplitState,
    tw: &dyn Fn(&str, bool) -> f32,
    m: &rl::Metrics,
) -> (Vec<GroupDraw<'a>>, Vec<GroupIn>) {
    build_groups_in(cmds, reg, cat, cat.lang, split, tw, m)
}

/// As [`build_groups`], with the captions of `lang`.
fn build_groups_in<'a>(
    cmds: &[&'a Command],
    reg: &'a Registry,
    cat: &Catalog,
    lang: Lang,
    split: &SplitState,
    tw: &dyn Fn(&str, bool) -> f32,
    m: &rl::Metrics,
) -> (Vec<GroupDraw<'a>>, Vec<GroupIn>) {
    let folded: HashSet<&str> = cmds
        .iter()
        .flat_map(|c| c.variants.iter().map(String::as_str))
        .collect();
    let space = |title: bool| tw("x x", title) - 2.0 * tw("x", title);
    let mut order: Vec<&str> = Vec::new();
    let mut by_group: HashMap<&str, (Vec<&'a Command>, Option<&'a Command>)> = HashMap::new();
    for c in cmds.iter().copied().filter(|c| !folded.contains(c.id.as_str())) {
        let g = group_name(c);
        if !order.contains(&g) {
            order.push(g);
        }
        let slot = by_group.entry(g).or_default();
        if c.launcher && slot.1.is_none() {
            slot.1 = Some(c);
        } else {
            slot.0.push(c);
        }
    }
    let mut draws = Vec::new();
    let mut ins = Vec::new();
    for g in order {
        let (mut list, mut launcher) = by_group.remove(g).unwrap_or_default();
        if list.is_empty() {
            // a group of only a launcher shows it as a button
            list.extend(launcher.take());
        }
        let mut entries: Vec<Entry> = list
            .into_iter()
            .map(|c| {
                let show = reg
                    .get(split.current(&c.id, &c.variants))
                    .unwrap_or(c);
                let label = short_label_in(cat, lang, show);
                let words: Vec<String> = label.split_whitespace().map(str::to_string).collect();
                let ww: Vec<f32> = words.iter().map(|w| tw(w, false)).collect();
                let mut wrap = rl::wrap2(&ww, space(false), split.is_split(&c.id, &c.variants), m);
                // a button is as wide as its caption: nothing is cut; a ribbon that is too
                // narrow collapses groups instead (see `rl::layout`)
                wrap.w = wrap.w.max(0.0);
                Entry {
                    cmd: c,
                    show,
                    label,
                    words,
                    wrap,
                    size: c.size.unwrap_or_default(),
                }
            })
            .collect();
        // the daily commands first, each at one place whatever the width
        entries.sort_by_key(|e| (std::cmp::Reverse(e.size), e.daily().unwrap_or(u8::MAX)));
        let title = cat.t_in(lang, &format!("rgroup.{g}"));
        let title_words: Vec<String> = title.split_whitespace().map(str::to_string).collect();
        let tws: Vec<f32> = title_words.iter().map(|w| tw(w, false)).collect();
        let title_wrap = rl::wrap2(&tws, space(false), true, m);
        // a lone command that carries the group's name needs no second caption
        let title_hidden = launcher.is_none()
            && entries.len() == 1
            && [&entries[0].label, &cat.t_in(lang, &entries[0].show.label_key())]
                .iter()
                .any(|l| l.trim().to_lowercase() == title.trim().to_lowercase());
        let items: Vec<ItemIn> = entries
            .iter()
            .map(|e| ItemIn {
                size: e.size,
                priority: e
                    .cmd
                    .priority
                    .unwrap_or_else(|| e.size.default_priority())
                    .clamp(1, 9),
                daily: e.daily(),
                split: split.is_split(&e.cmd.id, &e.cmd.variants),
                label_w: tw(&e.label, false),
                large_w: e.wrap.w,
            })
            .collect();
        ins.push(GroupIn {
            title_w: if title_hidden { 0.0 } else { tw(&title, true) },
            launcher: launcher.is_some(),
            collapsed_w: title_wrap.w,
            low_use: GroupIn::is_low_use(&items),
            keeps_tie: entries.iter().any(|e| e.cmd.keeps_tie),
            items,
        });
        draws.push(GroupDraw {
            key: g,
            title_hidden,
            title,
            title_wrap,
            title_words,
            launcher,
            entries,
            icon: (g == "edit3d").then_some("push-pull"),
        });
    }
    (draws, ins)
}

/// Key tip entry of the list button of a group, and of the menu at the end of the band: the one
/// way by keyboard to see what stands in them.
fn list_tip(group: &str) -> String {
    format!("#list.{group}")
}
const END_LIST: &str = "overflow";

/// Key tips of one tab, in group order: of its commands, the mnemonic when it is free, then of the
/// lists a narrow band folds them into. The letters come from the ids, so they are the same in
/// every language.
fn command_tips(groups: &[GroupDraw]) -> Vec<(String, String)> {
    let all: Vec<&Command> = groups
        .iter()
        .flat_map(|g| g.entries.iter().map(|e| e.cmd).chain(g.launcher))
        .collect();
    let lists: Vec<&str> = groups.iter().map(|g| g.key).chain([END_LIST]).collect();
    let items: Vec<(Option<&str>, &str)> = all
        .iter()
        .map(|c| {
            let hint = c.id.split_once('.').map_or(c.id.as_str(), |x| x.1);
            (c.mnemonic.as_deref(), hint)
        })
        .chain(lists.iter().map(|g| (None, *g)))
        .collect();
    let tips = rl::assign_tips(2, &items);
    all.iter().map(|c| c.id.clone()).chain(lists.iter().map(|g| list_tip(g))).zip(tips).collect()
}

/// A key typed while key tips are shown.
enum TipKey {
    Esc,
    Char(char),
}

/// How a type of the caret menu looks: layer bands (colour, thickness) of a wall type, an RGBA
/// thumbnail of a door or window type, or nothing (the row is text only).
#[derive(Clone, Debug)]
pub enum Look {
    Layers(Vec<(Color32, f32)>),
    Thumb { key: String, px: u32, rgba: std::sync::Arc<Vec<u8>> },
    /// Closed loops of (x, y), y up, in any one unit: a section or a footing from above.
    Outline(Vec<Vec<(f32, f32)>>),
    Text,
}

/// One type of a typed command's caret menu.
#[derive(Clone, Debug)]
pub struct TypeChoice {
    pub id: i64,
    pub name: String,
    /// Muted size line: `300 mm · 3 layers`, `900 x 2100`.
    pub detail: String,
    pub look: Look,
    /// The type the next placed element takes.
    pub current: bool,
}

/// The type section of one caret menu.
#[derive(Default)]
struct TypeMenu {
    on: bool,
    cmd: String,
    caption: String,
    none: String,
    hint: String,
    items: Vec<TypeChoice>,
}

/// The id of the row that opens the whole family library: kept whatever the search says.
pub const LIBRARY_ROW: i64 = i64::MIN;
/// The rows that load a type from a file and start a new one: neither starts the tool.
pub const LOAD_ROW: i64 = i64::MIN + 1;
pub const NEW_ROW: i64 = i64::MIN + 2;

/// A row of the list that is an action, not a type.
fn is_tail(id: i64) -> bool {
    matches!(id, LIBRARY_ROW | LOAD_ROW | NEW_ROW)
}

/// Commands whose caret menu lists the project's types: every tool that places a type or a
/// family. The rows come from the host, none are known here.
pub const TYPED: &[&str] = &[
    "arch.wall",
    "arch.door",
    "arch.window",
    "arch.column",
    "arch.floor",
    "arch.roof",
    "arch.ceiling",
    "arch.stair",
    "arch.railing",
    "arch.ramp",
    "arch.component",
    "str.column",
    "str.beam",
    "str.slab",
    "str.brace",
    "str.beam_system",
    "str.footing",
    "str.strip_footing",
    "str.raft",
    "mep.duct",
    "mep.pipe",
    "mep.tray",
    "mep.conduit",
    "mep.terminal",
    "mep.fixture",
    "mep.light",
    "mep.device",
    "mep.equipment",
];
const TYPE_ROW_H: f32 = 40.0;
const SWATCH_W: f32 = 44.0;
const SWATCH_H: f32 = 26.0;
const THUMB_PX: f32 = 32.0;

/// Width of the text beside the buttons: least worth drawing, longest line that reads well.
const NOTE_MIN_W: f32 = 150.0;
const NOTE_MAX_W: f32 = 480.0;

/// A row of a caret, group or overflow menu.
struct Row {
    id: String,
    /// Split button the row belongs to, for remembering the pick.
    parent: Option<(String, Vec<String>)>,
    icon: String,
    label: String,
    keys: String,
    /// Tooltip description (empty when the catalog has none).
    desc: String,
    reason: String,
    live: bool,
    on: bool,
    /// Command definition says a pick runs once (never remembered by the split button).
    once: bool,
    /// The row ends in an arrow that opens the types of the command.
    types: bool,
}

/// List of types opened inside a list of commands.
#[derive(Clone)]
struct SubList {
    cmd: String,
    /// The arrow that opened it by keyboard: the focus goes back there.
    from: Option<egui::Id>,
    fresh: bool,
}

/// Height of a row in the lists of the band: finger-sized in the touch density.
fn list_row_h(th: &Theme) -> f32 {
    if is_touch(th) { th.d().row } else { k::ROW_H + 4.0 }
}

impl Ribbon {
    /// Command is implemented by the host (aliases follow their target).
    pub fn enabled(&self, reg: &Registry, id: &str) -> bool {
        !self.blocked.contains_key(id)
            && !self.blocked.contains_key(reg.resolve(id))
            && self
                .available
                .as_ref()
                .is_none_or(|a| a.contains(id) || a.contains(reg.resolve(id)))
    }

    /// Why a command is disabled by the selection, when it is.
    pub fn blocked_reason(&self, reg: &Registry, id: &str) -> Option<&str> {
        self.blocked
            .get(id)
            .or_else(|| self.blocked.get(reg.resolve(id)))
            .map(String::as_str)
    }

    /// What a greyed command says: the selection's reason, else that it is still to come.
    pub fn off_reason(&self, cat: &Catalog, reg: &Registry, id: &str) -> String {
        self.blocked_reason(reg, id).map_or_else(|| cat.t("ribbon.soon_tip"), str::to_string)
    }

    /// Sets the selection category; the contextual tab opens on the first selection and
    /// closes (back to the previous tab) when the selection is cleared.
    pub fn set_context(&mut self, ctx: Option<(String, String)>) {
        match (&self.context, &ctx) {
            (None, Some(_)) if self.tab != CTX_TAB => {
                self.prev_tab = Some(std::mem::replace(&mut self.tab, CTX_TAB.into()));
            }
            (Some(_), None) if self.tab == CTX_TAB => {
                self.tab = self.prev_tab.take().unwrap_or_else(|| "arch".into());
            }
            _ => {}
        }
        self.context = ctx;
    }

    /// Opens a tab by id from outside (command line, saved layout, palette, tour). An unknown or
    /// stale id (aliases `structure`, `architecture` accepted) falls back to a valid tab.
    pub fn set_tab(&mut self, id: &str, known: &[String]) {
        let ctx_open = self.context.is_some();
        let tab = resolve_tab(id, known, ctx_open);
        if tab != id.trim() && cfg!(debug_assertions) {
            eprintln!("ribbon: tab id {id:?} is not known, using {tab:?}");
        }
        self.tab = tab;
    }

    /// Makes the active tab one the strip can show, so strip and body always agree.
    fn normalize_tab(&mut self, known: &[String]) {
        let ctx_open = self.context.is_some();
        if tab_is_valid(&self.tab, known, ctx_open) {
            return;
        }
        let stale = std::mem::take(&mut self.tab);
        let back = self.prev_tab.take().unwrap_or_default();
        let pick = if tab_is_valid(&back, known, ctx_open) { back } else { stale };
        self.set_tab(&pick, known);
    }

    /// Key tip level shown now (Alt toggles it).
    pub fn key_tips(&self) -> TipLevel {
        self.tips.level
    }

    /// Commands on the current tab, registry order (contextual tab: its own ranking).
    fn tab_commands<'a>(&self, reg: &'a Registry) -> Vec<&'a Command> {
        if self.tab == CTX_TAB {
            let k = self.context.as_ref().map_or("*", |c| c.0.as_str());
            reg.contextual(k)
        } else {
            let mut v = reg.on_tab(&self.tab);
            v.retain(|c| !self.hidden.contains(&c.id));
            if self.tab == "modify" {
                // the contextual tab keeps these groups in this order (stable sort)
                v.sort_by_key(|c| crate::commands::modify_rank(c));
            }
            v
        }
    }

    /// Alt alone toggles the tips; while they show, letters and Esc belong to the ribbon.
    fn tip_input(&mut self, ui: &Ui) -> Vec<TipKey> {
        let (alt, events) = ui.input(|i| (i.modifiers.alt, i.events.clone()));
        let other = events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key { pressed: true, .. }
                    | egui::Event::PointerButton { pressed: true, .. }
                    | egui::Event::MouseWheel { .. }
            )
        });
        self.tips.alt(alt, other);
        if !self.tips.active() {
            return vec![];
        }
        let mut keys = vec![];
        for e in &events {
            match e {
                egui::Event::PointerButton { pressed: true, .. } => self.tips.off(),
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.alt => {
                    if *key == egui::Key::Escape {
                        keys.push(TipKey::Esc);
                    // the letter printed on the key; where the layout has none there, its place
                    } else if let Some(c) = key_char(*key).or_else(|| key_char((*physical_key)?)) {
                        keys.push(TipKey::Char(c));
                    }
                }
                _ => {}
            }
        }
        if self.tips.active() {
            ui.ctx().input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)))
            });
        }
        keys
    }

    /// Returns a clicked command id.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        icons: &mut IconCache,
        active: Option<&str>,
    ) -> Option<String> {
        let wc = th.ribbon_class(ui.ctx().screen_rect().width());
        self.rtl = cat.lang.is_rtl();
        let rtl = self.rtl;
        self.normalize_tab(&reg.tabs());
        ui.spacing_mut().item_spacing.y = 0.0;
        let typed = self.tip_input(ui);
        let (strip, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), k::TAB_H), Sense::hover());
        let font = th.font(Role::Tab);
        let mut tabs: Vec<(String, String)> = ordered_tabs(reg.tabs(), &self.tab_order)
            .into_iter()
            .map(|t| (cat.t(&format!("tab.{t}")), t))
            .collect();
        if let Some((_, label)) = &self.context {
            tabs.push((format!("{} | {label}", cat.t("tab.ctx")), CTX_TAB.into()));
        }
        let tab_tips = rl::assign_tips(
            1,
            &tabs
                .iter()
                .map(|(_, t)| (None, t.as_str()))
                .collect::<Vec<_>>(),
        );
        if self.tips.level == TipLevel::Tabs {
            for key in &typed {
                match key {
                    TipKey::Esc => self.tips.escape(),
                    TipKey::Char(c) => {
                        if let TipHit::Hit(i) = self.tips.feed(*c, &tab_tips) {
                            self.tab = tabs[i].1.clone();
                            self.peek = self.collapsed;
                            self.tips.level = TipLevel::Commands;
                            break;
                        }
                    }
                }
            }
        }
        // measured on the text that is drawn: shaped and reordered in right-to-left languages
        let shown_name = |name: &str| crate::rtl::display_for(name, cat.lang.is_rtl()).into_owned();
        let widths: Vec<f32> = tabs
            .iter()
            .map(|(name, _)| {
                let g = ui.painter().layout_no_wrap(shown_name(name), font.clone(), Color32::PLACEHOLDER);
                g.size().x + 24.0
            })
            .collect();
        let active_tab = tabs.iter().position(|(_, t)| *t == self.tab).unwrap_or(0);
        // the collapse toggle holds the right end of the strip
        let toggle_w = 36.0;
        let end_w = if self.trailing_w > 0.0 { self.trailing_w + crate::theme::space::XS } else { 0.0 };
        self.trailing = (end_w > 0.0).then(|| {
            let x1 = strip.right() - toggle_w;
            mirror(rtl, strip, Rect::from_x_y_ranges((x1 - self.trailing_w)..=x1, strip.y_range()))
        });
        let more_w = 28.0;
        let (shown, hidden) = fit_tabs(&widths, strip.width() - toggle_w - end_w, more_w, active_tab);
        let hidden_tabs: Vec<(String, String)> = hidden.iter().map(|&i| tabs[i].clone()).collect();
        let tips_layer = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("ribbon.tips"),
        ));
        let mut x = strip.left();
        for &i in &shown {
            let (name, t) = &tabs[i];
            let on = self.tab == *t;
            let ctx_tab = t == CTX_TAB;
            let g = ui
                .painter()
                .layout_no_wrap(shown_name(name), font.clone(), Color32::PLACEHOLDER);
            let r = Rect::from_min_size(pos2(x, strip.top()), Vec2::new(widths[i], k::TAB_H));
            x = r.right();
            let r = mirror(rtl, strip, r);
            let resp = ui.interact(r, ui.id().with(("tab", t.as_str())), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name.as_str()));
            let hov = fade(ui, th, resp.id, resp.hovered() && !on);
            let p = ui.painter();
            let pill = r.shrink2(Vec2::new(2.0, 5.0));
            if ctx_tab {
                p.rect_filled(pill, th.radius("sm"), th.c("accent"));
            } else if hov > 0.0 {
                p.rect_filled(pill, th.radius("sm"), th.hover_fill().gamma_multiply(hov));
            }
            let col = if ctx_tab {
                th.c("accent.text_on")
            } else if on {
                th.c("text.primary")
            } else {
                th.c("text.secondary").lerp_to_gamma(th.c("text.primary"), hov)
            };
            p.galley_with_override_text_color(r.center() - g.size() / 2.0, g, col);
            if on && !self.collapsed {
                let u = Rect::from_min_max(
                    pos2(r.left() + 10.0, r.bottom() - stroke::INDICATOR),
                    pos2(r.right() - 10.0, r.bottom()),
                );
                p.rect_filled(u, 1.0, th.c("accent"));
            }
            if resp.has_focus() {
                super::own_focus(p.ctx(), resp.id);
                focus_ring(p, th, pill);
            }
            if self.tips.level == TipLevel::Tabs {
                tip_badge(&tips_layer, th, pos2(r.center().x, r.bottom() - 2.0), &tab_tips[i], "");
            }
            if resp.double_clicked() {
                // a double click on a tab folds the band to the tab names, or opens it again
                self.collapsed = !self.collapsed;
                self.peek = false;
            } else if resp.clicked() {
                if self.collapsed {
                    // tabs only: the band opens over the canvas; the open tab closes it
                    self.peek = !(on && self.peek);
                    self.tab = t.clone();
                } else if !on {
                    self.tab = t.clone();
                }
            }
        }
        if !hidden_tabs.is_empty() {
            let r = Rect::from_min_size(
                pos2(x, strip.top() + 4.0),
                Vec2::new(more_w, k::TAB_H - 8.0),
            );
            let r = mirror(rtl, strip, r);
            let resp = ui.interact(r, ui.id().with("ribbon.tabs.more"), Sense::click());
            let fg = super::paint_state(ui, th, r, &resp, false);
            // painted dots: the UI font has no ellipsis-in-a-box glyph
            for d in [-5.0, 0.0, 5.0] {
                ui.painter()
                    .circle_filled(r.center() + Vec2::new(d, 0.0), 1.5, fg);
            }
            let more = cat.t("ribbon.tabs.more");
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, more.as_str()));
            let resp = super::rich_tooltip(resp, th, &more, "", "");
            egui::Popup::menu(&resp).align(popup_align(rtl)).show(|ui| {
                for (name, t) in &hidden_tabs {
                    if ui.button(crate::rtl::display(name).into_owned()).clicked() {
                        self.tab = t.clone();
                        self.peek = self.collapsed;
                        ui.close();
                    }
                }
            });
        }
        let picked = self.strip_tools(ui, th, cat, reg, icons, x, strip, toggle_w + end_w);
        let cr = mirror(
            rtl,
            strip,
            Rect::from_center_size(strip.right_center() - Vec2::new(16.0, 0.0), Vec2::splat(24.0)),
        );
        let resp = ui.interact(cr, ui.id().with("ribbon.toggle"), Sense::click());
        let fg = super::paint_state(ui, th, cr, &resp, false);
        let s = if self.collapsed { 2.0 } else { -2.0 };
        let c = pos2(
            cr.center().x.round(),
            px::snap(cr.center().y, ui.ctx().pixels_per_point()),
        );
        ui.painter().add(egui::Shape::line(
            vec![
                c + Vec2::new(-4.0, -s),
                c + Vec2::new(0.0, s),
                c + Vec2::new(4.0, -s),
            ],
            Stroke::new(1.5, fg),
        ));
        let key = if self.collapsed {
            "ribbon.expand"
        } else {
            "ribbon.collapse"
        };
        let tname = cat.t(key);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tname.as_str()));
        if super::rich_tooltip(resp, th, &cat.t(key), "", &self.toggle_keys).clicked() {
            self.collapsed = !self.collapsed;
            self.peek = false;
        }
        if self.collapsed {
            if !self.peek {
                return picked;
            }
            return self.peek_band(ui, strip, th, (cat, reg), icons, active, typed, wc).or(picked);
        }
        self.band(ui, th, (cat, reg), icons, active, typed, wc).or(picked)
    }

    /// What the tab row holds right of the tabs in the room they leave: the pinned tools while
    /// collapsed to one line, Ask AI, and the search field that opens the command palette.
    /// Tabs keep priority: these shrink to icons, then go, before any tab moves to «More».
    #[allow(clippy::too_many_arguments)]
    fn strip_tools(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        icons: &mut IconCache,
        tabs_end: f32,
        strip: Rect,
        toggle_w: f32,
    ) -> Option<String> {
        let gap = crate::theme::space::SM;
        let right = strip.right() - toggle_w;
        let room = right - tabs_end - gap;
        let ai_label = cat.t("cmd.ai.home");
        let font = th.font(Role::Tab);
        let ai_full = text_w(ui, &ai_label, &font) + STRIP_ICON + 3.0 * crate::theme::space::SM;
        let can = |id: &str| reg.get(id).is_some() && self.enabled(reg, id);
        let (search_on, ai_on) = (can(PALETTE_CMD) && !self.host_search, can(ASK_AI_CMD));
        // tools a narrow band folded away come before a wide search field: it goes icon-only
        let folded = if self.collapsed { vec![] } else { self.folded_pins(reg) };
        let folded_w = folded.len() as f32 * STRIP_BTN + if folded.is_empty() { 0.0 } else { gap };
        let full = room >= if search_on { SEARCH_W + gap } else { 0.0 } + ai_full + folded_w;
        let icon_only = !full && room >= 2.0 * STRIP_BTN + gap;
        if !(full || icon_only) {
            return None;
        }
        let mut out = None;
        let h = STRIP_BTN;
        let rtl = self.rtl;
        let mut xr = right;
        if search_on {
            let w = if full { SEARCH_W } else { STRIP_BTN };
            let r = Rect::from_min_size(pos2(xr - w, strip.center().y - h / 2.0), vec2(w, h));
            xr = r.left() - crate::theme::space::XS;
            let r = mirror(rtl, strip, r);
            let label = cat.t("ribbon.search");
            let resp = ui.interact(r, ui.id().with("ribbon.search"), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_str()));
            let p = ui.painter();
            let keys = reg.get(PALETTE_CMD).and_then(|c| c.shortcuts.first()).map(|s| crate::commands::os_keys(s)).unwrap_or_default();
            let ic;
            if full {
                p.rect(r, th.control_radius(), th.c("bg.input"), Stroke::new(1.0_f32, th.c("border.subtle")), StrokeKind::Inside);
                if resp.hovered() {
                    p.rect_filled(r, th.control_radius(), th.hover_fill());
                }
                ic = mirror(rtl, r, Rect::from_center_size(pos2(r.left() + crate::theme::space::SM + STRIP_ICON / 2.0, r.center().y), Vec2::splat(STRIP_ICON)));
                let kw = if keys.is_empty() { 0.0 } else { super::keycaps_width(p, th, &keys) };
                if kw > 0.0 {
                    let end = mirror_x(rtl, r, r.right() - crate::theme::space::XS);
                    let right = if rtl { end + kw } else { end };
                    super::paint_keycaps(p, th, pos2(right, r.center().y), &keys);
                }
                let clip = Rect::from_min_max(pos2(r.left() + crate::theme::space::SM + STRIP_ICON + crate::theme::space::SM, r.top()), pos2(r.right() - kw - crate::theme::space::SM, r.bottom()));
                let clip = mirror(rtl, r, clip);
                p.with_clip_rect(clip).text(
                    pos2(if rtl { clip.right() } else { clip.left() }, r.center().y),
                    start_align(rtl),
                    crate::rtl::display(&label),
                    th.font(Role::Body),
                    th.c("text.placeholder"),
                );
            } else {
                super::paint_state(ui, th, r, &resp, false);
                ic = Rect::from_center_size(r.center(), Vec2::splat(STRIP_ICON));
            }
            icons.paint(ui, "find", STRIP_ICON as u32, ic, th.c("text.secondary"));
            if super::rich_tooltip(resp, th, &label, "", &keys).clicked() {
                out = Some(PALETTE_CMD.to_string());
            }
        }
        if ai_on {
            let w = if full { ai_full } else { STRIP_BTN };
            let r = Rect::from_min_size(pos2(xr - w, strip.center().y - h / 2.0), vec2(w, h));
            xr = r.left() - crate::theme::space::XS;
            let r = mirror(rtl, strip, r);
            let resp = ui.interact(r, ui.id().with("ribbon.ask_ai"), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, ai_label.as_str()));
            let fg = super::paint_state(ui, th, r, &resp, false);
            let ic = if full {
                mirror(rtl, r, Rect::from_center_size(pos2(r.left() + crate::theme::space::SM + STRIP_ICON / 2.0, r.center().y), Vec2::splat(STRIP_ICON)))
            } else {
                Rect::from_center_size(r.center(), Vec2::splat(STRIP_ICON))
            };
            // violet only for AI: the glyph carries it, the label stays in the text ink
            icons.paint(ui, crate::icons::ctl::AI, STRIP_ICON as u32, ic, th.c("ai.accent"));
            if full {
                let x = if rtl { ic.left() - crate::theme::space::SM } else { ic.right() + crate::theme::space::SM };
                ui.painter().text(pos2(x, r.center().y), start_align(rtl), crate::rtl::display(&ai_label), font.clone(), fg);
            }
            if super::rich_tooltip(resp, th, &ai_label, "", "").clicked() {
                out = Some(ASK_AI_CMD.to_string());
            }
        }
        // one line: the pinned tools of the open tab (priority 1 first) in what is left; an open
        // band repeats only the first-rank tools its narrow width folded away, one click each
        let pins = if self.collapsed { self.pinned(reg) } else { folded };
        if !pins.is_empty() {
            let fit = (((xr - gap) - (tabs_end + gap)) / STRIP_BTN).floor().max(0.0) as usize;
            let pins: Vec<String> = pins.into_iter().take(fit.min(PINNED_MAX)).collect();
            // the collapsed ribbon names its tools when the row has room for every caption
            let cap_font = th.font(Role::RibbonLabel);
            let caps: Vec<String> =
                pins.iter().filter_map(|id| reg.get(id)).map(|c| short_label(cat, self.shown(reg, c))).collect();
            let cap_ws: Vec<f32> = caps.iter().map(|c| text_w(ui, c, &cap_font) + crate::theme::space::SM).collect();
            // first tools first: each takes its caption while the rest still fit as icons
            let mut budget = (xr - gap) - (tabs_end + gap) - pins.len() as f32 * STRIP_BTN;
            let named: Vec<bool> = (0..pins.len())
                .map(|n| {
                    let fits = self.collapsed && caps.len() == pins.len() && cap_ws[n] <= budget;
                    if fits {
                        budget -= cap_ws[n];
                    } else {
                        budget = -1.0;
                    }
                    fits
                })
                .collect();
            let mut x = tabs_end + gap;
            for (n, id) in pins.into_iter().enumerate() {
                let Some(cmd) = reg.get(&id) else { continue };
                let w = if named[n] { STRIP_BTN + cap_ws[n] } else { STRIP_BTN };
                let r = Rect::from_min_size(pos2(x, strip.center().y - h / 2.0), vec2(w, h));
                x = r.right();
                let r = mirror(rtl, strip, r);
                // the tool a press runs: the variant last picked, as on its band button
                let show = self.shown(reg, cmd);
                let label = cat.t(&show.label_key());
                let on = self.enabled(reg, &show.id);
                let why = if on { String::new() } else { self.off_reason(cat, reg, &show.id) };
                let name = a11y_label(&label, "", (!on).then_some(why.as_str()));
                let resp = ui.interact(r, ui.id().with(("ribbon.pin", id.as_str())), Sense::click());
                note_rect(ui.ctx(), &format!("{id}#pin"), r);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, name.as_str()));
                let fg = super::paint_state(ui, th, r, &resp, false);
                let fg = if on { fg } else { crate::icons::tint(th, crate::icons::Tint::Disabled) };
                let slot = mirror(rtl, r, Rect::from_min_size(r.min, vec2(STRIP_BTN, h)));
                icons.paint(ui, &show.icon, STRIP_ICON as u32, Rect::from_center_size(slot.center(), Vec2::splat(STRIP_ICON)), fg);
                if named[n] {
                    let x = if rtl { slot.left() } else { slot.right() };
                    ui.painter().text(pos2(x, r.center().y), start_align(rtl), crate::rtl::display(&caps[n]), cap_font.clone(), fg);
                }
                let keys = keys_of(reg, show).join(" / ");
                if super::rich_tooltip_reason(resp, th, &label, "", &keys, &why).clicked() {
                    if on {
                        out = Some(show.id.clone());
                    } else {
                        super::field::note_off(ui.ctx(), &why);
                    }
                }
            }
        }
        out
    }

    /// The command a button runs and shows: the variant last picked from its caret, else itself.
    fn shown<'a>(&self, reg: &'a Registry, c: &'a Command) -> &'a Command {
        reg.get(self.split.current(&c.id, &c.variants)).unwrap_or(c)
    }

    /// First-rank tools of the open tab that its band holds only in a drop-down right now:
    /// priority 1, and large tools left at the large default (roof).
    pub fn folded_pins(&self, reg: &Registry) -> Vec<String> {
        let Some((_, ids)) = self.folded.as_ref().filter(|(t, _)| *t == self.tab) else {
            return vec![];
        };
        let mut v: Vec<(u8, &Command)> = self
            .tab_commands(reg)
            .into_iter()
            .filter(|c| !c.launcher && !c.icon.is_empty() && ids.contains(&c.id))
            .filter_map(|c| {
                let size = c.size.unwrap_or(Size::Medium);
                let p = c.priority.unwrap_or_else(|| size.default_priority());
                (p == 1 || (size == Size::Large && p <= 2)).then_some((p, c))
            })
            .collect();
        v.sort_by_key(|(p, _)| *p);
        v.into_iter().map(|(_, c)| c.id.clone()).collect()
    }

    /// Tools of the open tab that stay in the one-line ribbon: priority 1 first, registry order.
    pub fn pinned(&self, reg: &Registry) -> Vec<String> {
        let mut v: Vec<&Command> =
            self.tab_commands(reg).into_iter().filter(|c| !c.launcher && !c.icon.is_empty()).collect();
        v.sort_by_key(|c| c.priority.unwrap_or(5));
        v.into_iter().map(|c| c.id.clone()).take(PINNED_MAX).collect()
    }

    /// The band over the canvas while only the tabs are docked. It goes away after a command,
    /// a press outside it and the tab strip, or Esc.
    #[allow(clippy::too_many_arguments)]
    fn peek_band(
        &mut self,
        ui: &Ui,
        strip: Rect,
        th: &Theme,
        cr: (&Catalog, &Registry),
        icons: &mut IconCache,
        active: Option<&str>,
        typed: Vec<TipKey>,
        wc: Width,
    ) -> Option<String> {
        let ctx = ui.ctx().clone();
        // The floating band lays out like the docked one, with the strip's row spacing.
        let rows = ui.spacing().item_spacing;
        let pad = 6.0;
        let frame = egui::Frame::new()
            .fill(th.c("bg.panel"))
            .shadow(th.shadow(2))
            .inner_margin(egui::Margin::symmetric(pad as i8, 0));
        let shown = egui::Area::new(egui::Id::new("ribbon.peek"))
            .order(egui::Order::Foreground)
            .fixed_pos(strip.left_bottom() - vec2(pad, 0.0))
            .constrain(false)
            .show(&ctx, |ui| {
                frame
                    .show(ui, |ui| {
                        ui.set_min_width(strip.width());
                        ui.set_max_width(strip.width());
                        ui.spacing_mut().item_spacing = rows;
                        self.band(ui, th, cr, icons, active, typed, wc)
                    })
                    .inner
            });
        let out = shown.inner;
        let r = shown.response.rect;
        let menu = egui::Popup::is_any_open(&ctx);
        let away = ctx.input(|i| {
            i.pointer.any_pressed()
                && i
                    .pointer
                    .interact_pos()
                    .is_some_and(|p| !r.contains(p) && !strip.contains(p))
        });
        let esc = !menu
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if out.is_some() || (away && !menu) || esc {
            self.peek = false;
        }
        out
    }

    /// The band of the current tab; returns a clicked command id.
    #[allow(clippy::too_many_arguments)]
    fn band(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        (cat, reg): (&Catalog, &Registry),
        icons: &mut IconCache,
        active: Option<&str>,
        typed: Vec<TipKey>,
        wc: Width,
    ) -> Option<String> {
        let mut out = None;
        self.band_extra = band_extra(th);
        let mut m = rl::Metrics::for_theme(th);
        let cmds = self.tab_commands(reg);
        let caption = th.font(Role::RibbonLabel);
        let more = format!("{} · {}", cat.t("ribbon.overflow"), cmds.len());
        m.overflow_w = rl::overflow_width(text_w(&*ui, &more, &caption), &m);
        let title_font = th.font(Role::GroupTitle);
        let more = cat.t("ribbon.overflow");
        let of = Some((
            cat.lang,
            ui.ctx().pixels_per_point(),
            caption.clone(),
            title_font.clone(),
            text_w(ui, &more, &caption),
        ));
        if self.measured.of != of {
            self.measured = Measured { of, ..Default::default() };
        }
        let tw = |s: &str, title: bool| {
            self.measured.width(s, title, || text_w(&*ui, s, if title { &title_font } else { &caption }))
        };
        m.more_label_w = tw(&more, false);
        let (groups, ins) = build_groups(&cmds, reg, cat, &self.split, &tw, &m);
        let ctips = command_tips(&groups);
        if self.tips.level == TipLevel::Commands {
            let list: Vec<String> = ctips.iter().map(|t| t.1.clone()).collect();
            for key in &typed {
                match key {
                    TipKey::Esc => self.tips.escape(),
                    TipKey::Char(c) => {
                        if let TipHit::Hit(i) = self.tips.feed(*c, &list) {
                            let id = &ctips[i].0;
                            if id.starts_with("#list.") {
                                self.tip_list = Some(id.clone());
                                self.tips.off();
                                break;
                            }
                            let run = reg.get(id).map_or(id.as_str(), |c| {
                                self.split.current(&c.id, &c.variants)
                            });
                            if self.enabled(reg, run) {
                                out = Some(run.to_string());
                            } else {
                                super::field::note_off(ui.ctx(), &self.off_reason(cat, reg, run));
                            }
                            self.tips.off();
                            break;
                        }
                    }
                }
            }
        }
        let tip_of = |id: &str| ctips.iter().find(|t| t.0 == id).map(|t| t.1.as_str());
        let bh = self.body_height(wc);
        let (body, body_resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), bh), Sense::click());
        body_resp.context_menu(|ui| {
            if ui
                .checkbox(&mut self.small, crate::rtl::display(&cat.t("ribbon.small")).into_owned())
                .clicked()
            {
                ui.close();
            }
        });
        let ctx_tab = self.tab == CTX_TAB;
        if ctx_tab {
            ui.painter().rect_filled(body, 0.0, ctx_body_fill(th));
        }
        let ppp = ui.ctx().pixels_per_point();
        let top_rule = th.c(if ctx_tab { "accent" } else { "border.subtle" });
        ui.painter().hline(
            body.x_range(),
            px::snap(body.top(), ppp),
            px::stroke(ppp, top_rule),
        );
        let min = if self.small {
            Stage::NoLarge
        } else {
            Stage::Full
        };
        let avail = body.width() - 2.0 * k::EDGE;
        let lay = self.measured.layout(ins, avail, min, m);
        let folded: HashSet<String> = lay
            .groups
            .iter()
            .zip(&groups)
            .flat_map(|(go, gd)| go.hidden(gd.entries.len()).into_iter().map(|i| &gd.entries[i]))
            .chain(groups.iter().skip(lay.overflow_from).flat_map(|gd| &gd.entries))
            .map(|e| e.cmd.id.clone())
            .collect();
        self.folded = Some((self.tab.clone(), folded));
        let origin = pos2(body.left() + k::EDGE, body.top() + k::PAD_Y);
        let band_bottom = origin.y + m.band_h;
        let rtl = self.rtl;
        let show_tips = self.tips.level == TipLevel::Commands;
        for (gi, (go, gd)) in lay.groups.iter().zip(&groups).enumerate() {
            let gx = origin.x + go.x;
            if gi + 1 < lay.groups.len() || lay.overflow_from < groups.len() {
                let sx = px::snap(mirror_x(rtl, body, gx + go.w + m.group_gap / 2.0), ppp);
                let bottom = if self.small {
                    band_bottom - 4.0
                } else {
                    band_bottom + k::TITLE_H - 8.0
                };
                ui.painter().vline(
                    sx,
                    egui::Rangef::new(origin.y + 6.0, bottom),
                    px::stroke(ppp, th.c("border.subtle")),
                );
            }
            if let Some(cr) = go.collapsed_rect {
                let r = mirror(rtl, body, cr.translate(origin.to_vec2()));
                self.list_button_tip(ui, th, gd.key, r, &ctips);
                out = self
                    .collapsed_group(ui, th, cat, reg, icons, gd, r, active)
                    .or(out);
                continue;
            }
            for p in &go.items {
                let e = &gd.entries[p.item];
                let r = mirror(rtl, body, p.rect.translate(origin.to_vec2()));
                let tip = show_tips.then(|| tip_of(&e.cmd.id)).flatten();
                out = self
                    .button(ui, th, cat, reg, icons, e, p.size, r, active, tip)
                    .or(out);
            }
            if let Some(mr) = go.more {
                let r = mirror(rtl, body, mr.translate(origin.to_vec2()));
                let rest: Vec<&Command> =
                    go.hidden(gd.entries.len()).into_iter().map(|i| gd.entries[i].cmd).collect();
                self.list_button_tip(ui, th, gd.key, r, &ctips);
                out = self.more_list(ui, th, cat, reg, icons, (gd.key, &gd.title, &more), &rest, r, active).or(out);
            }
            if !self.small && !gd.title_hidden {
                let row = mirror(rtl, body, Rect::from_min_size(
                    pos2(gx, band_bottom),
                    vec2(go.w, k::TITLE_H),
                ));
                // start-aligned at the group's edge: read faster than a centred caption
                let tx = if rtl { row.right() - k::TITLE_PAD_X } else { row.left() + k::TITLE_PAD_X };
                ui.painter().text(
                    pos2(tx.round(), row.center().y),
                    start_align(rtl),
                    crate::rtl::display(&gd.title),
                    title_font.clone(),
                    th.c("text.secondary"),
                );
                if let Some(l) = gd.launcher {
                    let lr = mirror(rtl, row, Rect::from_center_size(
                        pos2(row.right() - m.launcher_w / 2.0 - 2.0, row.center().y),
                        Vec2::splat(m.launcher_w),
                    ));
                    let tip = show_tips.then(|| tip_of(&l.id)).flatten();
                    out = self.launcher(ui, th, cat, reg, l, lr, tip).or(out);
                }
            }
        }
        if lay.overflow_from >= groups.len() {
            let room = Rect::from_min_max(
                pos2(origin.x + lay.width + m.group_gap, origin.y),
                pos2(body.right() - k::EDGE, band_bottom),
            );
            self.draw_note(ui, th, mirror(rtl, body, room));
        }
        if lay.overflow_from < groups.len() {
            // the corner arrows of these groups have no title row left: their commands go in too
            let rest: Vec<&Command> = groups[lay.overflow_from..]
                .iter()
                .flat_map(|g| g.entries.iter().map(|e| e.cmd).chain(g.launcher))
                .collect();
            let label = format!("{} · {}", cat.t("ribbon.overflow"), rest.len());
            let r = mirror(rtl, body, Rect::from_min_size(
                pos2(origin.x + avail - m.overflow_w, origin.y),
                vec2(m.overflow_w, k::ROW_H),
            ));
            let resp = ui.interact(r, ui.id().with("ribbon.more"), Sense::click());
            self.list_button_tip(ui, th, END_LIST, r, &ctips);
            self.open_by_tip(&resp, END_LIST);
            for c in &rest {
                for id in std::iter::once(&c.id).chain(&c.variants) {
                    note_rect(ui.ctx(), &format!("{id}#end"), r);
                }
            }
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.as_str()));
            let fg = super::paint_state(ui, th, r, &resp, false);
            ui.painter().text(
                pos2(mirror_x(rtl, r, r.left() + rl::OVERFLOW_PAD_L), r.center().y),
                start_align(rtl),
                crate::rtl::display(&label),
                caption.clone(),
                fg,
            );
            chevron(ui.painter(), pos2(mirror_x(rtl, r, r.right() - 9.0), r.center().y), fg);
            let resp = if egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
                resp
            } else {
                super::rich_tooltip(resp, th, &cat.t("ribbon.more_tip"), "", "")
            };
            let (rows, heads) = self.rows_with_heads(cat, reg, &rest, active);
            out = self.menu(&resp, th, cat, icons, rows, &heads, &TypeMenu::default()).or(out);
        }
        self.tip_list = None;
        out
    }

    /// The letters of the list button of `group` at `r`, while the letters of commands show.
    fn list_button_tip(&self, ui: &Ui, th: &Theme, group: &str, r: Rect, tips: &[(String, String)]) {
        let id = list_tip(group);
        if let (TipLevel::Commands, Some((_, tip))) = (self.tips.level, tips.iter().find(|t| t.0 == id)) {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("ribbon.tips"));
            tip_badge(&ui.ctx().layer_painter(layer), th, r.center(), tip, &self.tips.typed);
        }
    }

    /// The letters of this list were typed: it opens, with the focus on its button, so that the
    /// arrow keys go into it.
    fn open_by_tip(&mut self, resp: &egui::Response, group: &str) {
        if self.tip_list.take_if(|t| *t == list_tip(group)).is_some() {
            resp.request_focus();
            egui::Popup::open_id(&resp.ctx, egui::Popup::default_response_id(resp));
        }
    }

    /// The text of [`Ribbon::note`] in the free part of the band; none when it is too narrow.
    fn draw_note(&self, ui: &mut Ui, th: &Theme, room: Rect) {
        let Some((_, text)) = self.note.as_ref().filter(|n| n.0 == self.tab) else { return };
        if room.width() < NOTE_MIN_W || text.is_empty() {
            return;
        }
        let (font, color) = (th.font(Role::Body), th.c("text.secondary"));
        let w = room.width().min(NOTE_MAX_W);
        let shaped = crate::rtl::display_wrapped(text, self.rtl, w, |t| text_w(&*ui, t, &font));
        let row = ui.fonts(|f| f.row_height(&font));
        let mut job = egui::text::LayoutJob::simple(shaped, font, color, f32::INFINITY);
        job.wrap.max_rows = ((room.height() / row) as usize).max(1);
        job.halign = if self.rtl { egui::Align::RIGHT } else { egui::Align::LEFT };
        let galley = ui.fonts(|f| f.layout_job(job));
        let x = if self.rtl { room.right() } else { room.left() };
        let y = px::snap(room.center().y - galley.size().y / 2.0, ui.ctx().pixels_per_point());
        let resp = ui.interact(room, ui.id().with("ribbon.note"), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.as_str()));
        ui.painter().galley(pos2(x, y), galley, color);
    }

    /// Menu rows of several commands; a tool with three kinds or more gets its name as a
    /// caption over them, so a long group reads in sections.
    fn rows_with_heads(
        &self,
        cat: &Catalog,
        reg: &Registry,
        cmds: &[&Command],
        active: Option<&str>,
    ) -> (Vec<Row>, Vec<(usize, String)>) {
        let mut rows = vec![];
        let mut heads = vec![];
        for c in cmds {
            if c.variants.len() >= 3 {
                heads.push((rows.len(), cat.t(&c.label_key())));
            }
            rows.extend(self.rows_of(cat, reg, c, active));
        }
        for r in &mut rows {
            r.types = r.live && self.split.typed.contains(&r.id);
        }
        (rows, heads)
    }

    /// Menu rows of a command: the command and its variants.
    fn rows_of(&self, cat: &Catalog, reg: &Registry, c: &Command, active: Option<&str>) -> Vec<Row> {
        SplitState::menu(&c.id, &c.variants)
            .into_iter()
            .filter_map(|id| reg.get(id))
            .map(|v| Row {
                id: v.id.clone(),
                parent: (!c.variants.is_empty()).then(|| (c.id.clone(), c.variants.clone())),
                icon: v.icon.clone(),
                label: cat.t(&v.label_key()),
                keys: keys_of(reg, v).first().map(|s| crate::commands::os_keys(s)).unwrap_or_default(),
                desc: {
                    let dk = format!("{}.desc", v.label_key());
                    let d = cat.t(&dk);
                    if d == dk { String::new() } else { d }
                },
                reason: self.off_reason(cat, reg, &v.id),
                live: self.enabled(reg, &v.id),
                on: active == Some(reg.resolve(&v.id)),
                once: v.once,
                types: false,
            })
            .collect()
    }

    /// Type section of the caret menu of `cmd`; off for a command that lists no types.
    fn type_menu(&self, cat: &Catalog, cmd: &str) -> TypeMenu {
        if !self.split.typed.contains(cmd) {
            return TypeMenu::default();
        }
        let kind = cmd.rsplit('.').next().unwrap_or(cmd);
        let items = self.types.get(cmd).cloned().unwrap_or_default();
        let (caption, hint) = match kind {
            "wall" => ("ribbon.types.wall", "type_pick.pick.search"),
            "door" => ("ribbon.types.door", "fam_pick.search_door"),
            "window" => ("ribbon.types.window", "fam_pick.search_window"),
            "duct" | "pipe" | "tray" | "conduit" => ("mep.system", "type_cat.search"),
            _ if items.iter().any(|t| t.id == LIBRARY_ROW) => ("fam_pick.title", "fam_pick.search"),
            _ => ("fam_params.types", "type_cat.search"),
        };
        TypeMenu {
            on: true,
            cmd: cmd.to_string(),
            caption: cat.t(caption),
            none: cat.t("ribbon.types.none"),
            hint: cat.t(hint),
            items,
        }
    }

    /// Drop-down menu under `resp`; returns the picked command and remembers split picks.
    /// `heads` puts a caption over the row at that index (the kinds of one tool). A row with
    /// types turns the list into the types of its command, with a row that leads back.
    #[allow(clippy::too_many_arguments)]
    fn menu(
        &mut self,
        resp: &egui::Response,
        th: &Theme,
        cat: &Catalog,
        icons: &mut IconCache,
        rows: Vec<Row>,
        heads: &[(usize, String)],
        ty: &TypeMenu,
    ) -> Option<String> {
        let mut out = None;
        let mut tpick = None;
        let rtl = self.rtl;
        let sub_at = resp.id.with("types");
        let sub: Option<SubList> = resp.ctx.data(|d| d.get_temp(sub_at));
        let back = sub.as_ref().and_then(|s| rows.iter().find(|r| r.types && r.id == s.cmd));
        let inner = back.map(|r| self.type_menu(cat, &r.id));
        let ty = inner.as_ref().unwrap_or(ty);
        let turn: std::cell::Cell<Option<Option<SubList>>> = Default::default();
        let split = &mut self.split;
        // a list taller than the room under the button wraps into columns: a shifted-up menu
        // would cover the button and hide its first rows
        let row_h = list_row_h(th);
        let arrow = if rows.iter().any(|r| r.types) { row_h } else { 0.0 };
        let room = resp.ctx.screen_rect().bottom() - resp.rect.bottom() - 2.0 * row_h;
        let fit = ((room / row_h).floor() as usize).saturating_sub(usize::from(!heads.is_empty())).max(4);
        let want = if back.is_some() { 1 } else { (rows.len() + heads.len()).div_ceil(fit).max(1) };
        // more columns than a narrow window holds: fewer of them, scrolled
        let cols = want.min((((resp.ctx.screen_rect().width() - 32.0) / k::MENU_W) as usize).max(1));
        let scroll = cols < want;
        let per_col = rows.len().div_ceil(cols).max(1);
        // a column is as wide as its longest row, within the screen; a longer name is cut
        let screen_w = resp.ctx.screen_rect().width();
        let need = rows.iter().map(|r| row_need(&resp.ctx, th, r) + arrow).fold(k::MENU_W, f32::max);
        let need = ty.items.iter().map(|t| type_need(&resp.ctx, th, t)).fold(need, f32::max);
        let col_w = need.min(((screen_w - 32.0) / cols as f32).max(k::MENU_W)).round();
        let mut draw = |ui: &mut Ui, icons: &mut IconCache, start: usize, chunk: &[Row]| {
            for (i, r) in chunk.iter().enumerate() {
                if let Some((_, h)) = heads.iter().find(|(at, _)| *at == start + i) {
                    // painted, not a widget: a caption is no row of the menu
                    let ink = th.c("text.secondary");
                    let g = ui.painter().layout_no_wrap(crate::rtl::display(h).into_owned(), th.font(Role::Caption), ink);
                    let (cap, _) = ui.allocate_exact_size(vec2(g.size().x + 16.0, g.size().y + 2.0 * space::XS), Sense::hover());
                    let x = if rtl { ui.max_rect().right() - 8.0 - g.size().x } else { cap.left() + 8.0 };
                    ui.painter().galley(pos2(x, cap.top() + space::XS), g, ink);
                }
                let (resp, more) = menu_row(ui, th, icons, r, rtl, arrow);
                if let Some(more) = more {
                    let types = cat.t("fam_params.types");
                    let name = format!("{}: {types}", r.label);
                    more.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name.as_str()));
                    if more.clicked() {
                        let from = more.has_focus().then_some(more.id);
                        turn.set(Some(Some(SubList { cmd: r.id.clone(), from, fresh: true })));
                    }
                    super::rich_tooltip(more, th, &types, "", "");
                }
                let resp = if r.live {
                    super::rich_tooltip(resp, th, &r.label, &r.desc, &r.keys)
                } else {
                    super::rich_tooltip_reason(resp, th, &r.label, &r.desc, &r.keys, &r.reason)
                };
                if !r.live && resp.clicked() {
                    super::field::note_off(ui.ctx(), &r.reason);
                    ui.close();
                }
                if r.live && resp.clicked() {
                    if let Some((p, vars)) = &r.parent {
                        split.choose(p, &r.id, vars, r.once);
                    }
                    out = Some(r.id.clone());
                    ui.close();
                }
            }
        };
        // a list with a search field stays open while it is typed into; a pick closes it
        let close = if ty.on || arrow > 0.0 { egui::PopupCloseBehavior::CloseOnClickOutside } else { egui::PopupCloseBehavior::CloseOnClick };
        let open = egui::Popup::menu(resp).align(popup_align(rtl))
            .close_behavior(close)
            .show(|ui| {
                ui.set_min_width(col_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut list = |ui: &mut Ui, icons: &mut IconCache| if cols == 1 {
                    ui.set_max_width(col_w);
                    draw(ui, icons, 0, &rows);
                } else {
                    let chunks: Vec<(usize, &[Row])> = rows.chunks(per_col).enumerate().collect();
                    ui.horizontal_top(|ui| {
                        // right to left: the first column is the right one
                        let order: Vec<&(usize, &[Row])> =
                            if rtl { chunks.iter().rev().collect() } else { chunks.iter().collect() };
                        for (n, chunk) in order {
                            ui.vertical(|ui| {
                                ui.set_width(col_w);
                                draw(ui, icons, n * per_col, chunk);
                            });
                        }
                    });
                };
                if let (Some(r), Some(s)) = (back, &sub) {
                    let resp = back_row(ui, th, cat, icons, r, rtl);
                    if s.fresh {
                        if s.from.is_some() {
                            resp.request_focus();
                        }
                        turn.set(Some(Some(SubList { fresh: false, ..s.clone() })));
                    }
                    if resp.clicked() {
                        if let Some(id) = s.from {
                            ui.ctx().memory_mut(|m| m.request_focus(id));
                        }
                        turn.set(Some(None));
                    }
                } else if scroll {
                    let h = fit as f32 * row_h;
                    egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).show(ui, |ui| list(ui, icons));
                } else {
                    list(ui, icons);
                }
                if ty.on {
                    tpick = type_section(ui, th, ty, col_w, rtl);
                    if tpick.is_some() {
                        ui.close();
                    }
                }
            })
            .is_some();
        match turn.take() {
            Some(Some(next)) => resp.ctx.data_mut(|d| d.insert_temp(sub_at, next)),
            None if open || sub.is_none() => {}
            _ => resp.ctx.data_mut(|d| d.remove::<SubList>(sub_at)),
        }
        if open && ty.on {
            self.want_types = Some(ty.cmd.clone());
        }
        if let Some(id) = tpick {
            self.picked_type = Some((ty.cmd.clone(), id));
            if !matches!(id, LOAD_ROW | NEW_ROW) {
                out = Some(ty.cmd.clone());
            }
        }
        out
    }

    /// Context menu of a button: pin it to the quick access toolbar, or take it off.
    fn pin_menu(&mut self, main: &egui::Response, cat: &Catalog, id: &str) {
        let pinned = self.pins.iter().any(|p| p == id);
        let full = !pinned && self.pins.len() >= self.pins_max;
        let rtl = self.rtl;
        let ask = &mut self.pin_ask;
        egui::Popup::context_menu(main).align(popup_align(rtl)).show(|ui| {
            let label = cat.t(if pinned { "ribbon.unpin" } else { "ribbon.pin" });
            let resp = ui.add_enabled(!full, egui::Button::new(crate::rtl::display(&label).into_owned()));
            let resp = if full {
                resp.on_disabled_hover_text(cat.tf("ribbon.pin_full", &[("max", &self.pins_max.to_string())]))
            } else {
                resp
            };
            if resp.clicked() {
                *ask = Some((id.to_string(), !pinned));
                ui.close();
            }
        });
    }

    /// One command button at its size; a split button adds a caret part with the variants.
    #[allow(clippy::too_many_arguments)]
    fn button(
        &mut self,
        ui: &Ui,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        icons: &mut IconCache,
        e: &Entry,
        size: Size,
        rect: Rect,
        active: Option<&str>,
        tip: Option<&str>,
    ) -> Option<String> {
        let mut out = None;
        let split = self.split.is_split(&e.cmd.id, &e.cmd.variants);
        let live = self.enabled(reg, &e.show.id);
        let on = active.is_some_and(|a| {
            SplitState::menu(&e.cmd.id, &e.cmd.variants)
                .iter()
                .any(|v| a == reg.resolve(v))
        });
        let rtl = self.rtl;
        let words = (e.words[..e.wrap.split].join(" "), e.words[e.wrap.split..].join(" "));
        let (main_r, caret_r) = parts(size, rect, split, rtl, large_caret(rect, e.wrap.line2, !words.1.is_empty(), rtl), is_touch(th));
        let id = ui.id().with(("cmd", e.cmd.id.as_str()));
        let main = ui.interact(
            main_r,
            id,
            // greyed: a press gives the reason, but Tab passes by
            if live { Sense::click() } else { Sense::CLICK },
        );
        let caret = caret_r.map(|r| ui.interact(r, id.with("caret"), Sense::click()));
        note_rect(ui.ctx(), &e.cmd.id, rect);
        for v in &e.cmd.variants {
            note_rect(ui.ctx(), v, caret_r.unwrap_or(rect));
        }
        let caret_hover = caret.as_ref().is_some_and(|c| c.hovered());
        let hover = (main.hovered() && live) || caret_hover;
        let t = fade(ui, th, id, hover || main.has_focus());
        let p = ui.painter();
        let radius = th.radius("md");
        let press_main = main.is_pointer_button_down_on() && live;
        let press_caret = caret.as_ref().is_some_and(|c| c.is_pointer_button_down_on());
        let pressed = press_main || press_caret;
        // one fill per part: the hot part of a split button reads as its own key
        let main_hot = (main.hovered() && live) || main.has_focus();
        let caret_hot = caret_hover || caret.as_ref().is_some_and(|c| c.has_focus());
        let fills = button_fills(
            on,
            (main_hot, press_main),
            caret_r.map(|_| (caret_hot, press_caret)),
        );
        let paint = |r: Rect, f: PartFill| {
            if let Some(c) = f.color(th) {
                let a = if f == PartFill::Hover { t } else { 1.0 };
                p.rect_filled(r, radius, c.gamma_multiply(a));
            }
        };
        match caret_r {
            Some(cr) if fills[0] != fills[1] => {
                paint(main_r, fills[0]);
                paint(cr, fills[1]);
            }
            _ => paint(rect, fills[0]),
        }
        if on {
            let edge = th.c("accent").gamma_multiply(0.35);
            p.rect_stroke(rect, radius, Stroke::new(stroke::HAIRLINE, edge), StrokeKind::Inside);
        }
        if let Some(cr) = caret_r {
            if t > 0.0 || on {
                let a = if on { 0.6 } else { t };
                let ppp = p.ctx().pixels_per_point();
                let line = px::stroke(ppp, th.c("border.subtle").gamma_multiply(a));
                // a large button's arrow is its own small key: its fill marks it, no rule
                if size != Size::Large {
                    let x = if rtl { cr.right() } else { cr.left() };
                    p.vline(px::snap(x, ppp), rect.y_range().shrink(4.0), line);
                }
            }
        }
        if main.has_focus() || caret.as_ref().is_some_and(|c| c.has_focus()) {
            super::own_focus(p.ctx(), main.id);
            if let Some(c) = &caret {
                super::own_focus(p.ctx(), c.id);
            }
            focus_ring(p, th, rect);
        }
        // the accent ink is paired with its own subtle fill only, not with the pressed one
        let sel = on && !pressed;
        // icon colour roles: ink at rest and on hover (the tile fill shows the hover), accent
        // when selected, ink at 40 % when the command cannot run
        let ink = if !live {
            tint(th, Tint::Disabled)
        } else if sel {
            tint(th, Tint::Active)
        } else {
            tint(th, Tint::Rest)
        };
        // caption ink comes from fill_ink so the contrast test covers what is painted
        let text_c = if !live {
            th.c("text.disabled")
        } else {
            fill_ink(th, if sel { PartFill::Selected } else { PartFill::None })
        };
        let caption = th.font(Role::RibbonLabel);
        let icon_at;
        match size {
            Size::Large => {
                let ir = Rect::from_min_size(
                    pos2(
                        (rect.center().x - k::LARGE_ICON / 2.0).round(),
                        rect.top() + large_dy(rect) + k::LARGE_ICON_TOP,
                    ),
                    Vec2::splat(k::LARGE_ICON),
                );
                paint_icon(ui, icons, &e.show.icon, k::LARGE_ICON as u32, ir, ink, on);
                icon_at = pos2(ir.center().x, ir.bottom() - 2.0);
                let cx = rect.center().x;
                let y0 = rect.top() + large_dy(rect) + k::LABEL_TOP + k::LINE_H / 2.0;
                let (l1, l2) = (&words.0, &words.1);
                let room = rect.width() - 2.0 * k::LARGE_PAD_X + 0.5;
                fit_text(p, pos2(cx, y0), Align2::CENTER_CENTER, l1, &caption, text_c, room);
                let y1 = y0 + k::LINE_H;
                if split {
                    let l2w = e.wrap.line2.min(room - k::CARET_W);
                    let lx = (cx - (l2w + k::CARET_W) / 2.0).round();
                    if !l2.is_empty() {
                        // the arrow follows the text: after it, so left of it in right-to-left
                        let at = pos2(if rtl { lx + k::CARET_W } else { lx }, y1);
                        fit_text(p, at, Align2::LEFT_CENTER, l2, &caption, text_c, l2w + 0.5);
                    }
                    let cx2 = large_caret(rect, e.wrap.line2, !l2.is_empty(), rtl).x;
                    chevron(p, pos2(cx2, y1), ink);
                } else if !l2.is_empty() {
                    fit_text(p, pos2(cx, y1), Align2::CENTER_CENTER, l2, &caption, text_c, room);
                }
            }
            Size::Medium => {
                let ir = mirror(rtl, rect, Rect::from_min_size(
                    pos2(rect.left() + k::MEDIUM_PAD_L, rect.center().y - k::MEDIUM_ICON / 2.0),
                    Vec2::splat(k::MEDIUM_ICON),
                ));
                paint_icon(ui, icons, &e.show.icon, 16, ir, ink, on);
                icon_at = ir.center();
                let (x0, room) = if rtl {
                    let x0 = ir.left() - k::MEDIUM_GAP;
                    (x0, x0 - (main_r.left() + k::MEDIUM_PAD_R) + 0.5)
                } else {
                    let x0 = ir.right() + k::MEDIUM_GAP;
                    (x0, main_r.right() - k::MEDIUM_PAD_R - x0 + 0.5)
                };
                let at = pos2(x0, rect.center().y);
                fit_text(p, at, start_align(rtl), &e.label, &caption, text_c, room);
            }
            Size::Small => {
                let ir = Rect::from_center_size(main_r.center(), Vec2::splat(k::MEDIUM_ICON));
                let ir = Rect::from_min_size(
                    pos2(ir.left().round(), ir.top().round()),
                    ir.size(),
                );
                paint_icon(ui, icons, &e.show.icon, 16, ir, ink, on);
                icon_at = ir.center();
            }
        }
        if let Some(cr) = caret_r {
            if size != Size::Large {
                chevron(p, cr.center(), ink);
            }
        }
        if let Some(tip) = tip {
            let layer = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("ribbon.tips"),
            ));
            tip_badge(&layer, th, icon_at, tip, &self.tips.typed);
        }
        let keys = keys_of(reg, e.show);
        let full = cat.t(&e.show.label_key());
        let dk = format!("{}.desc", e.show.label_key());
        let reason = (!live).then(|| self.off_reason(cat, reg, &e.show.id));
        let tip = tip_text(&full, &cat.t(&dk), &dk, &keys, reason);
        let name = a11y_label(&full, keys.first().map_or("", String::as_str), (!live).then_some(tip.reason.as_str()));
        main.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, live, name.as_str()));
        let main = super::rich_tooltip_reason(main, th, &tip.title, &tip.desc, &tip.keys, &tip.reason);
        if main.clicked() {
            if live {
                out = Some(e.show.id.clone());
            } else {
                super::field::note_off(ui.ctx(), &tip.reason);
            }
        }
        if self.pins_max > 0 && live {
            self.pin_menu(&main, cat, &e.cmd.id);
        }
        if let Some(c) = caret {
            let split_name = a11y_label(&format!("{} - {}", full, cat.t("ribbon.split_tip")), "", None);
            c.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, split_name.as_str()));
            let c = if egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&c)) {
                c
            } else {
                super::rich_tooltip(c, th, &cat.t("ribbon.split_tip"), "", "")
            };
            let rows = self.rows_of(cat, reg, e.cmd, active);
            let ty = self.type_menu(cat, &e.cmd.id);
            out = self.menu(&c, th, cat, icons, rows, &[], &ty).or(out);
        }
        out
    }

    /// A group shrunk to one drop-down: the first command's icon over the group title.
    #[allow(clippy::too_many_arguments)]
    fn collapsed_group(
        &mut self,
        ui: &Ui,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        icons: &mut IconCache,
        g: &GroupDraw,
        rect: Rect,
        active: Option<&str>,
    ) -> Option<String> {
        let id = ui.id().with(("group", g.key));
        let resp = ui.interact(rect, id, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, g.title.as_str()));
        self.open_by_tip(&resp, g.key);
        let cmds: Vec<&Command> = g.entries.iter().map(|e| e.cmd).chain(g.launcher).collect();
        for id in cmds.iter().flat_map(|c| std::iter::once(&c.id).chain(&c.variants)) {
            note_rect(ui.ctx(), id, rect);
        }
        let on = holds(reg, &cmds, active);
        let t = fade(ui, th, id, resp.hovered() || resp.has_focus());
        let p = ui.painter();
        if on {
            p.rect_filled(rect, th.radius("md"), th.c("accent.subtle"));
        } else if resp.is_pointer_button_down_on() {
            p.rect_filled(rect, th.radius("md"), th.pressed_fill());
        } else if t > 0.0 {
            p.rect_filled(rect, th.radius("md"), th.hover_fill().gamma_multiply(t));
        }
        if resp.has_focus() {
            super::own_focus(p.ctx(), resp.id);
            focus_ring(p, th, rect);
        }
        let ink = if on { th.c("accent") } else { th.c("text.secondary").lerp_to_gamma(th.c("text.primary"), t) };
        let ir = Rect::from_min_size(
            pos2(
                (rect.center().x - k::LARGE_ICON / 2.0).round(),
                rect.top() + large_dy(rect) + k::LARGE_ICON_TOP,
            ),
            Vec2::splat(k::LARGE_ICON),
        );
        if let Some(e) = g.entries.first() {
            let name = g.icon.unwrap_or(&e.show.icon);
            paint_icon(ui, icons, name, k::LARGE_ICON as u32, ir, ink, on);
        }
        let caption = th.font(Role::RibbonLabel);
        let w = &g.title_wrap;
        let cx = rect.center().x;
        let y0 = rect.top() + large_dy(rect) + k::LABEL_TOP + k::LINE_H / 2.0;
        let y1 = y0 + k::LINE_H;
        let l1 = g.title_words[..w.split].join(" ");
        let l2 = g.title_words[w.split..].join(" ");
        let text_c = th.c("text.primary");
        p.text(pos2(cx, y0), Align2::CENTER_CENTER, crate::rtl::display(&l1), caption.clone(), text_c);
        let lx = (cx - (w.line2 + k::CARET_W) / 2.0).round();
        if !l2.is_empty() {
            let (tx, ax) = if self.rtl {
                (lx + k::CARET_W, lx + k::CARET_W / 2.0)
            } else {
                (lx, lx + w.line2 + k::CARET_W / 2.0)
            };
            p.text(pos2(tx, y1), Align2::LEFT_CENTER, crate::rtl::display(&l2), caption, text_c);
            chevron(p, pos2(ax, y1), ink);
        } else {
            chevron(p, pos2(cx, y1), ink);
        }
        let resp = if egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
            resp
        } else {
            super::rich_tooltip(resp, th, &g.title, "", "")
        };
        let (rows, heads) = self.rows_with_heads(cat, reg, &cmds, active);
        self.menu(&resp, th, cat, icons, rows, &heads, &TypeMenu::default())
    }

    /// The "More" list of a group too wide to show whole: a row like its buttons, with the arrow
    /// in the place of the icon. The list names every command with its icon.
    #[allow(clippy::too_many_arguments)]
    fn more_list(
        &mut self,
        ui: &Ui,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        icons: &mut IconCache,
        (key, group, more): (&str, &str, &str),
        rest: &[&Command],
        rect: Rect,
        active: Option<&str>,
    ) -> Option<String> {
        let rtl = self.rtl;
        let resp = ui.interact(rect, ui.id().with(("group.more", key)), Sense::click());
        let name = format!("{more}: {group}");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name.as_str()));
        self.open_by_tip(&resp, key);
        for id in rest.iter().flat_map(|c| std::iter::once(&c.id).chain(&c.variants)) {
            note_rect(ui.ctx(), id, rect);
        }
        let on = holds(reg, rest, active);
        let fg = super::paint_state(ui, th, rect, &resp, on);
        if resp.has_focus() {
            super::own_focus(ui.ctx(), resp.id);
            focus_ring(ui.painter(), th, rect);
        }
        let slot = mirror(rtl, rect, Rect::from_min_size(
            pos2(rect.left() + k::MEDIUM_PAD_L, rect.center().y - k::MEDIUM_ICON / 2.0),
            Vec2::splat(k::MEDIUM_ICON),
        ));
        chevron(ui.painter(), slot.center(), fg);
        let x = if rtl { slot.left() - k::MEDIUM_GAP } else { slot.right() + k::MEDIUM_GAP };
        ui.painter().text(
            pos2(x, rect.center().y),
            start_align(rtl),
            crate::rtl::display(more),
            th.font(Role::RibbonLabel),
            fg,
        );
        let resp = if egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
            resp
        } else {
            super::rich_tooltip(resp, th, &name, "", "")
        };
        let (rows, heads) = self.rows_with_heads(cat, reg, rest, active);
        self.menu(&resp, th, cat, icons, rows, &heads, &TypeMenu::default())
    }

    /// Group settings launcher: a small corner arrow at the right end of the title row.
    #[allow(clippy::too_many_arguments)]
    fn launcher(
        &self,
        ui: &Ui,
        th: &Theme,
        cat: &Catalog,
        reg: &Registry,
        l: &Command,
        r: Rect,
        tip: Option<&str>,
    ) -> Option<String> {
        let live = self.enabled(reg, &l.id);
        let id = ui.id().with(("launcher", l.id.as_str()));
        let hit = if is_touch(th) { r.expand2(vec2(TOUCH_AIR, 4.0)) } else { r };
        let resp = ui.interact(hit, id, if live { Sense::click() } else { Sense::CLICK });
        let lname = cat.t(&l.label_key());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, live, lname.as_str()));
        note_rect(ui.ctx(), &l.id, r);
        let t = fade(ui, th, id, resp.hovered() && live);
        let p = ui.painter();
        if t > 0.0 {
            p.rect_filled(r, th.radius("sm"), th.hover_fill().gamma_multiply(t));
        }
        if resp.has_focus() {
            super::own_focus(p.ctx(), resp.id);
            focus_ring(p, th, r);
        }
        let ink = if live {
            th.c("text.secondary").lerp_to_gamma(th.c("text.primary"), t)
        } else {
            th.c("text.disabled")
        };
        // a corner bracket with an arrow out of it: "more settings for this group"
        let ppp = ui.ctx().pixels_per_point();
        let c = pos2(px::snap(r.center().x, ppp), px::snap(r.center().y, ppp));
        let s = px::stroke(ppp, ink);
        p.add(egui::Shape::line(
            vec![c + vec2(-3.5, 0.5), c + vec2(-3.5, -3.5), c + vec2(0.5, -3.5)],
            s,
        ));
        p.line_segment([c + vec2(-1.5, -1.5), c + vec2(3.5, 3.5)], s);
        p.add(egui::Shape::line(
            vec![c + vec2(3.5, 0.0), c + vec2(3.5, 3.5), c + vec2(0.0, 3.5)],
            s,
        ));
        if let Some(tip) = tip {
            let layer = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("ribbon.tips"),
            ));
            tip_badge(&layer, th, r.center(), tip, &self.tips.typed);
        }
        let label = cat.t(&l.label_key());
        let dk = format!("{}.desc", l.label_key());
        let reason = (!live).then(|| self.off_reason(cat, reg, &l.id));
        let tip = tip_text(&label, &cat.t(&dk), &dk, &keys_of(reg, l), reason);
        let hit = super::rich_tooltip_reason(resp, th, &tip.title, &tip.desc, &tip.keys, &tip.reason).clicked();
        if hit && !live {
            super::field::note_off(ui.ctx(), &tip.reason);
        }
        (hit && live).then(|| l.id.clone())
    }

    /// Body height: band and group titles; small-buttons mode drops the titles.
    pub fn body_height(&self, wc: Width) -> f32 {
        if self.small {
            k::PAD_Y + k::BAND_H + self.band_extra + k::PAD_Y
        } else {
            body_h(wc) + self.band_extra
        }
    }
}

fn is_touch(th: &Theme) -> bool {
    th.density == crate::theme::Density::Touch
}

/// What a small arrow takes beside itself in the touch density.
const TOUCH_AIR: f32 = 8.0;

/// Main and caret parts of a button; a large split button opens its menu from the arrow only.
/// For a finger the arrow takes the room around it, not only its drawing.
fn parts(size: Size, r: Rect, split: bool, rtl: bool, arrow: Pos2, touch: bool) -> (Rect, Option<Rect>) {
    if !split {
        return (r, None);
    }
    match size {
        // the whole button runs the tool; only the arrow under the caption opens the kinds
        Size::Large => {
            let mut a = Rect::from_center_size(arrow, vec2(k::CARET_W + 8.0, k::LINE_H + 6.0));
            if touch {
                a = a.expand2(vec2(TOUCH_AIR, 0.0));
                a.max.y = r.bottom();
            }
            (r, Some(a.intersect(r)))
        }
        _ => {
            let x = r.right() - k::CARET_W - if touch { k::MEDIUM_PAD_R } else { 0.0 };
            let (main, caret) = (
                Rect::from_min_max(r.min, pos2(x, r.bottom())),
                Rect::from_min_max(pos2(x, r.top()), r.max),
            );
            (mirror(rtl, r, main), Some(mirror(rtl, r, caret)))
        }
    }
}

/// Centre of a large split button's arrow on the second caption line: after the second line's
/// text (before it in right-to-left), or centred when that line is empty.
fn large_caret(r: Rect, line2: f32, has_l2: bool, rtl: bool) -> Pos2 {
    let room = r.width() - 2.0 * k::LARGE_PAD_X + 0.5;
    let y = r.top() + large_dy(r) + k::LABEL_TOP + k::LINE_H / 2.0 + k::LINE_H;
    let cx = r.center().x;
    if !has_l2 || line2 <= 0.0 {
        return pos2(cx, y);
    }
    let l2w = line2.min(room - k::CARET_W);
    let lx = (cx - (l2w + k::CARET_W) / 2.0).round();
    pos2(if rtl { lx + k::CARET_W / 2.0 } else { lx + l2w + k::CARET_W / 2.0 }, y)
}

/// One line anchored at `at`, elided with "…" past `max_w`; the full name is in the tooltip.
fn fit_text(
    p: &egui::Painter,
    at: Pos2,
    align: Align2,
    s: &str,
    font: &FontId,
    color: Color32,
    max_w: f32,
) {
    let fmt = egui::TextFormat::simple(font.clone(), color);
    let shown = crate::rtl::display(s).into_owned();
    let mut job = egui::text::LayoutJob::single_section(shown, fmt);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(1.0));
    let g = p.layout_job(job);
    p.galley(align.anchor_size(at, g.size()).min, g, color);
}

/// Tooltip parts of a ribbon button: title, description, shortcuts, optional disabled reason.
struct TipText {
    title: String,
    desc: String,
    keys: String,
    reason: String,
}

/// The keys a command is reached by: its shortcuts, else those of the command it runs, then the
/// typed code.
pub fn keys_of(reg: &Registry, c: &Command) -> Vec<String> {
    let own = Some(c).filter(|c| !c.shortcuts.is_empty()).or_else(|| reg.get(reg.resolve(&c.id)));
    let mut keys = own.map_or_else(Vec::new, |c| c.shortcuts.clone());
    keys.extend(c.mnemonic.clone());
    keys
}

/// A missing description (the catalog returns the key itself) falls back to the label;
/// a disabled button keeps its description and adds the reason.
fn tip_text(
    label: &str,
    desc: &str,
    desc_key: &str,
    keys: &[String],
    reason: Option<String>,
) -> TipText {
    let desc = if desc.is_empty() || desc == desc_key { label } else { desc };
    TipText {
        title: label.to_string(),
        desc: desc.to_string(),
        keys: keys.join(" / "),
        reason: reason.unwrap_or_default(),
    }
}

fn text_w(ui: &Ui, s: &str, font: &FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(crate::rtl::display(s).into_owned(), font.clone(), Color32::PLACEHOLDER)
        .size()
        .x
}

/// Hover and press fade: about 120 ms, ease-out; instant with reduced motion.
fn fade(ui: &Ui, th: &Theme, id: egui::Id, on: bool) -> f32 {
    let time = if th.reduced_motion { 0.0 } else { k::MOTION_S };
    ui.ctx().animate_bool_with_time_and_easing(
        id.with("ribbon.fade"),
        on,
        time,
        egui::emath::easing::cubic_out,
    )
}

fn focus_ring(p: &egui::Painter, th: &Theme, r: Rect) {
    p.rect_stroke(
        r.expand(1.0),
        th.radius("md") + 1.0,
        Stroke::new(stroke::FOCUS, th.c("focus.ring")),
        StrokeKind::Outside,
    );
}

/// Small down caret, centred on whole pixels.
fn chevron(p: &egui::Painter, c: Pos2, color: Color32) {
    let c = pos2(c.x.round(), px::snap(c.y, p.ctx().pixels_per_point()));
    p.add(egui::Shape::line(
        vec![c + vec2(-3.0, -1.5), c + vec2(0.0, 1.5), c + vec2(3.0, -1.5)],
        Stroke::new(1.25, color),
    ));
}

/// Small caret to the side.
fn side_chevron(p: &egui::Painter, c: Pos2, left: bool, color: Color32) {
    let c = pos2(px::snap(c.x, p.ctx().pixels_per_point()), c.y.round());
    let d = if left { -1.5 } else { 1.5 };
    p.add(egui::Shape::line(
        vec![c + vec2(-d, -3.0), c + vec2(d, 0.0), c + vec2(-d, 3.0)],
        Stroke::new(1.25, color),
    ));
}

/// Key tip badge centred on `at`; tips that no longer match the typed prefix are hidden.
fn tip_badge(p: &egui::Painter, th: &Theme, at: Pos2, tip: &str, typed: &str) {
    if !tip.starts_with(typed) {
        return;
    }
    let font = th.font(Role::Keycap);
    let g = p.layout_no_wrap(tip.to_string(), font, th.c("text.primary"));
    let w = (g.size().x + 8.0).max(k::TIP_H).round();
    let r = Rect::from_center_size(pos2(at.x.round(), at.y.round()), vec2(w, k::TIP_H));
    p.rect(
        r,
        th.radius("sm"),
        th.c("bg.elevated"),
        Stroke::new(stroke::HAIRLINE, th.c("border.overlay")),
        StrokeKind::Inside,
    );
    p.galley(r.center() - g.size() / 2.0, g, th.c("text.primary"));
}

fn key_char(k: egui::Key) -> Option<char> {
    let n = k.name();
    let mut it = n.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase()),
        _ => None,
    }
}

/// Accessible name: "Title (Ctrl+S)", plus the reason when the command is unavailable.
pub(crate) fn a11y_label(title: &str, keys: &str, reason: Option<&str>) -> String {
    let mut s = title.to_string();
    if !keys.is_empty() {
        s.push_str(&format!(" ({keys})"));
    }
    if let Some(r) = reason.filter(|r| !r.is_empty()) {
        s.push_str(&format!(" - {r}"));
    }
    s
}

/// Width a menu row needs to show its name and keys whole.
fn row_need(ctx: &egui::Context, th: &Theme, r: &Row) -> f32 {
    let label = ctx.fonts(|f| f.layout_no_wrap(crate::rtl::display(&r.label).into_owned(), th.font(Role::Body), Color32::PLACEHOLDER).size().x);
    let keys = if r.keys.is_empty() {
        0.0
    } else {
        super::keycaps_width(&ctx.layer_painter(egui::LayerId::background()), th, &r.keys) + 12.0
    };
    6.0 + k::MEDIUM_ICON + 8.0 + label + keys + 8.0
}

/// Width a type row needs: preview, name and the size line.
fn type_need(ctx: &egui::Context, th: &Theme, t: &TypeChoice) -> f32 {
    let w = |s: &str, role: Role| {
        ctx.fonts(|f| f.layout_no_wrap(crate::rtl::display(s).into_owned(), th.font(role), Color32::PLACEHOLDER).size().x)
    };
    let pw = match t.look {
        Look::Layers(_) | Look::Outline(_) => SWATCH_W + 8.0,
        Look::Thumb { .. } => THUMB_PX + 8.0,
        Look::Text => 0.0,
    };
    6.0 + pw + w(&t.name, Role::Body) + 12.0 + w(&t.detail, Role::Caption) + 8.0
}

/// Caption, then one row per type with its preview; a project without types says so.
fn type_section(ui: &mut Ui, th: &Theme, ty: &TypeMenu, w: f32, rtl: bool) -> Option<i64> {
    let ink = th.c("text.secondary");
    ui.add_space(space::XS);
    ui.separator();
    let note: [(&String, Role, bool); 2] = [(&ty.caption, Role::Caption, true), (&ty.none, Role::Small, ty.items.iter().all(|t| is_tail(t.id)))];
    for (text, role, show) in note {
        if !show {
            continue;
        }
        let g = ui.painter().layout_no_wrap(crate::rtl::display(text).into_owned(), th.font(role), ink);
        let (cap, _) = ui.allocate_exact_size(vec2(w.max(g.size().x + 16.0), g.size().y + 2.0 * space::XS), Sense::hover());
        let x = if rtl { cap.right() - 8.0 - g.size().x } else { cap.left() + 8.0 };
        ui.painter().galley(pos2(x, cap.top() + space::XS), g, ink);
    }
    let search = egui::Id::new(("ribbon.types.search", &ty.cmd));
    let mut query: String = ui.data(|d| d.get_temp(search)).unwrap_or_default();
    if ty.items.len() >= super::type_pick::SEARCH_MIN_ITEMS {
        let edit = egui::TextEdit::singleline(&mut query)
            .id(search)
            .hint_text(crate::rtl::display(&ty.hint).into_owned())
            .desired_width(w);
        if ui.add(edit).changed() {
            ui.data_mut(|d| d.insert_temp(search, query.clone()));
        }
    }
    let q = super::type_pick::fold(&query);
    let mut out = None;
    let top = ui.cursor().top();
    let room = (ui.ctx().screen_rect().bottom() - top - 2.0 * TYPE_ROW_H).max(3.0 * TYPE_ROW_H);
    egui::ScrollArea::vertical()
        .id_salt(("ribbon.types", &ty.cmd))
        .max_height(room)
        // a popup offers a scroll area its least height unless told
        .min_scrolled_height(room)
        .show(ui, |ui| {
            let mut group = "";
            // only families are named `Family: Type`; a colon in the name of a type means nothing
            let families = ty.items.iter().any(|t| t.id == LIBRARY_ROW);
            for t in &ty.items {
                let tail = is_tail(t.id);
                if !tail
                    && !q.is_empty()
                    && !super::type_pick::fold(&t.name).contains(&q)
                    && !super::type_pick::fold(&t.detail).contains(&q)
                {
                    continue;
                }
                // `Family: Type` rows stand under their family
                let family = t.name.split_once(": ").filter(|_| families).map_or("", |x| x.0);
                if family != group {
                    group = family;
                    let g = ui.painter().layout_no_wrap(
                        crate::rtl::display(family).into_owned(),
                        th.font(Role::Caption),
                        ink,
                    );
                    let (cap, _) = ui.allocate_exact_size(
                        vec2(w.max(g.size().x + 16.0), g.size().y + 2.0 * space::XS),
                        Sense::hover(),
                    );
                    let x = if rtl {
                        cap.right() - 8.0 - g.size().x
                    } else {
                        cap.left() + 8.0
                    };
                    ui.painter().galley(pos2(x, cap.top() + space::XS), g, ink);
                }
                let r = type_row(ui, th, t, w, rtl);
                note_rect(ui.ctx(), &format!("{}#type{}", ty.cmd, t.id), r.rect);
                if r.clicked() {
                    out = Some(t.id);
                }
            }
        });
    out
}

fn type_row(ui: &mut Ui, th: &Theme, t: &TypeChoice, w: f32, rtl: bool) -> egui::Response {
    let h = if matches!(t.look, Look::Text) { list_row_h(th) } else { TYPE_ROW_H };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(w), h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let name = a11y_label(&format!("{}, {}", t.name, t.detail), "", None);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name.as_str()));
    let fade_t = fade(ui, th, resp.id, resp.hovered());
    let p = ui.painter();
    if fade_t > 0.0 {
        p.rect_filled(rect, th.radius("sm"), th.hover_fill().gamma_multiply(fade_t));
    }
    let text_c = if t.current { th.c("accent") } else { th.c("text.primary") };
    let (pw, ph) = match t.look {
        Look::Layers(_) | Look::Outline(_) => (SWATCH_W, SWATCH_H),
        Look::Thumb { .. } => (THUMB_PX, THUMB_PX),
        Look::Text => (0.0, 0.0),
    };
    let pr = mirror(
        rtl,
        rect,
        Rect::from_min_size(pos2(rect.left() + 6.0, (rect.center().y - ph / 2.0).round()), vec2(pw, ph)),
    );
    match &t.look {
        Look::Layers(bands) => paint_swatch(p, th, pr, bands),
        Look::Outline(loops) => paint_outline(p, th, pr, loops),
        Look::Thumb { key, px, rgba } if rgba.len() == (*px as usize).pow(2) * 4 => {
            let tex = type_texture(ui.ctx(), key, *px, rgba);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(tex.id(), pr, uv, Color32::WHITE); // design-lint: data (identity image tint)
        }
        Look::Thumb { .. } | Look::Text => {}
    }
    let detail_c = th.c("text.secondary");
    let dg = p.layout_no_wrap(crate::rtl::display(&t.detail).into_owned(), th.font(Role::Caption), detail_c);
    let dw = dg.size().x;
    let dx = if rtl { rect.left() + 6.0 } else { rect.right() - 6.0 - dw };
    p.galley(pos2(dx, rect.center().y - dg.size().y / 2.0), dg, detail_c);
    let lead = if pw > 0.0 { 6.0 + pw + 8.0 } else { 8.0 };
    let room = rect.width() - lead - dw - 12.0 - 6.0;
    let x = if rtl { rect.right() - lead } else { rect.left() + lead };
    fit_text(p, pos2(x, rect.center().y), start_align(rtl), &t.name, &th.font(Role::Body), text_c, room);
    super::rich_tooltip(resp, th, &t.name, &t.detail, "")
}

/// Layer bands side by side on paper, widths in proportion to the thicknesses; a type without
/// layers draws an outline only.
fn paint_swatch(p: &egui::Painter, th: &Theme, r: Rect, bands: &[(Color32, f32)]) {
    p.rect_filled(r, th.radius("sm"), th.c("canvas.paper"));
    let total: f32 = bands.iter().map(|b| b.1.max(0.0)).sum();
    if total > 0.0 {
        let inner = r.shrink(3.0);
        let mut x = inner.left();
        for (c, t) in bands {
            let bw = t.max(0.0) / total * inner.width();
            p.rect_filled(Rect::from_min_size(pos2(x, inner.top()), vec2(bw, inner.height())), 0.0, *c);
            x += bw;
        }
    }
    p.rect_stroke(r, th.radius("sm"), Stroke::new(1.0, th.c("text.secondary")), StrokeKind::Inside);
}

/// The loops as lines, fitted into `r` with one scale both ways.
fn paint_outline(p: &egui::Painter, th: &Theme, r: Rect, loops: &[Vec<(f32, f32)>]) {
    let all = || loops.iter().flatten().filter(|q| q.0.is_finite() && q.1.is_finite());
    let b = all().fold(Rect::NOTHING, |b, q| b.union(Rect::from_min_max(pos2(q.0, q.1), pos2(q.0, q.1))));
    if !b.is_finite() || b.width().max(b.height()) <= 0.0 {
        return;
    }
    let room = r.shrink(2.0);
    let k = (room.width() / b.width().max(f32::EPSILON)).min(room.height() / b.height().max(f32::EPSILON));
    let at = |q: &(f32, f32)| room.center() + vec2((q.0 - b.center().x) * k, (b.center().y - q.1) * k);
    for l in loops {
        p.add(egui::Shape::closed_line(l.iter().map(at).collect(), Stroke::new(1.25, th.c("text.primary"))));
    }
}

/// Texture of a type thumbnail, loaded once per key.
fn type_texture(ctx: &egui::Context, key: &str, px: u32, rgba: &[u8]) -> egui::TextureHandle {
    type Cache = HashMap<String, egui::TextureHandle>;
    let id = egui::Id::new("ribbon.type.thumbs");
    if let Some(t) = ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(id).get(key).cloned()) {
        return t;
    }
    let n = px as usize;
    let img = egui::ColorImage::from_rgba_unmultiplied([n, n], rgba);
    let t = ctx.load_texture(format!("ribbon.type.{key}"), img, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(id).insert(key.to_string(), t.clone()));
    t
}

/// The first row of a list of types inside a list of commands: the command, and the way back.
fn back_row(ui: &mut Ui, th: &Theme, cat: &Catalog, icons: &mut IconCache, r: &Row, rtl: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(k::MENU_W), list_row_h(th)), Sense::click());
    note_rect(ui.ctx(), &format!("{}#back", r.id), rect);
    let name = format!("{}: {}", cat.t("type_cat.back"), r.label);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name.as_str()));
    let fg = super::paint_state(ui, th, rect, &resp, false);
    let slot = |at: f32| {
        let left = pos2(rect.left() + at, (rect.center().y - k::MEDIUM_ICON / 2.0).round());
        mirror(rtl, rect, Rect::from_min_size(left, Vec2::splat(k::MEDIUM_ICON)))
    };
    side_chevron(ui.painter(), slot(6.0).center(), !rtl, fg);
    let ir = slot(6.0 + k::MEDIUM_ICON + 4.0);
    paint_icon(ui, icons, &r.icon, 16, ir, tint(th, Tint::Rest), false);
    let x = if rtl { ir.left() - 8.0 } else { ir.right() + 8.0 };
    let room = rect.width() - 6.0 - 2.0 * k::MEDIUM_ICON - 4.0 - 8.0 - 6.0;
    let ink = th.c("text.primary");
    fit_text(ui.painter(), pos2(x, rect.center().y), start_align(rtl), &r.label, &th.font(Role::Body), ink, room);
    resp
}

/// A row of a list and, where it has types, the arrow at its end; `arrow` is the room all rows
/// of the list keep for it.
fn menu_row(
    ui: &mut Ui,
    th: &Theme,
    icons: &mut IconCache,
    r: &Row,
    rtl: bool,
    arrow: f32,
) -> (egui::Response, Option<egui::Response>) {
    let w = ui.available_width().max(k::MENU_W);
    let sense = if r.live { Sense::click() } else { Sense::CLICK };
    let (whole, resp) = ui.allocate_exact_size(vec2(w, list_row_h(th)), sense);
    let side = Rect::from_min_max(pos2(whole.right() - arrow, whole.top()), whole.max);
    let side = mirror(rtl, whole, side);
    let more = r.types.then(|| ui.interact(side, resp.id.with("types"), Sense::click()));
    if let Some(m) = &more {
        note_rect(ui.ctx(), &format!("{}#types", r.id), side);
        let fg = super::paint_state(ui, th, side, m, false);
        side_chevron(ui.painter(), side.center(), rtl, fg);
    }
    let rect = mirror(rtl, whole, Rect::from_min_max(whole.min, pos2(whole.right() - arrow, whole.bottom())));
    note_rect(ui.ctx(), &format!("{}#row", r.id), rect);
    let name = a11y_label(&r.label, &r.keys, (!r.live).then_some(r.reason.as_str()));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, r.live, name.as_str()));
    let t = fade(ui, th, resp.id, resp.hovered() && r.live);
    let p = ui.painter();
    if t > 0.0 {
        p.rect_filled(rect, th.radius("sm"), th.hover_fill().gamma_multiply(t));
    }
    let (ink, text_c) = match (r.live, r.on) {
        (false, _) => (tint(th, Tint::Disabled), th.c("text.disabled")),
        (true, true) => (tint(th, Tint::Active), th.c("accent")),
        _ => (tint(th, Tint::Rest), th.c("text.primary")),
    };
    let ir = mirror(rtl, rect, Rect::from_min_size(
        pos2(rect.left() + 6.0, (rect.center().y - k::MEDIUM_ICON / 2.0).round()),
        Vec2::splat(k::MEDIUM_ICON),
    ));
    paint_icon(ui, icons, &r.icon, 16, ir, ink, r.on);
    let kw = if r.keys.is_empty() { 0.0 } else { super::keycaps_width(p, th, &r.keys) };
    if kw > 0.0 {
        let right = if rtl { rect.left() + 6.0 + kw } else { rect.right() - 6.0 };
        super::paint_keycaps(p, th, pos2(right, rect.center().y), &r.keys);
    }
    // the name stops short of the keys; a cut name reads whole in the tooltip
    let room = rect.width() - 6.0 - k::MEDIUM_ICON - 8.0 - if kw > 0.0 { kw + 12.0 } else { 6.0 };
    let x = if rtl { ir.left() - 8.0 } else { ir.right() + 8.0 };
    fit_text(p, pos2(x, rect.center().y), start_align(rtl), &r.label, &th.font(Role::Body), text_c, room);
    (resp, more)
}

/// Paints a command icon in its slot size: the base direction, or the active one when `on`
/// (`data/icon_style.json`); the cache picks the optical master for the physical pixels.
fn paint_icon(
    ui: &Ui,
    icons: &mut IconCache,
    name: &str,
    logical: u32,
    rect: Rect,
    color: Color32,
    on: bool,
) {
    icons.paint(ui, &super::icon_name(name, on), logical, rect, color);
}

/// Tile caption: the short label (`cmd.<id>.short`) or the full name without the parenthesised
/// note and anything after " / "; the full name is in the tooltip.
pub fn short_label(cat: &Catalog, cmd: &Command) -> String {
    short_label_in(cat, cat.lang, cmd)
}

/// As [`short_label`], in `lang`.
pub fn short_label_in(cat: &Catalog, lang: Lang, cmd: &Command) -> String {
    let key = format!("{}.short", cmd.label_key());
    let s = cat.t_in(lang, &key);
    if s != key {
        return s;
    }
    let full = cat.t_in(lang, &cmd.label_key());
    let cut = full.split(" (").next().unwrap_or(&full);
    cut.split(" / ").next().unwrap_or(cut).trim().to_string()
}

/// Centered label wrapped to two lines at word breaks; longer text ends with "…"
/// (the full name is in the tooltip).
pub fn label_job(
    text: &str,
    font: &egui::FontId,
    color: egui::Color32,
    width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font.clone(), color, width);
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = false;
    job.halign = egui::Align::Center;
    job
}

/// Which tabs fit the strip, in order, and which go to the "more" menu. The active tab always
/// stays visible, taking the place of the last one that would still fit.
pub fn fit_tabs(
    widths: &[f32],
    avail: f32,
    more_w: f32,
    active: usize,
) -> (Vec<usize>, Vec<usize>) {
    let all: Vec<usize> = (0..widths.len()).collect();
    if widths.iter().sum::<f32>() <= avail {
        return (all, vec![]);
    }
    let room = avail - more_w;
    let reserve = widths.get(active).copied().unwrap_or(0.0);
    let mut used = reserve;
    let mut shown: Vec<usize> = vec![];
    for (i, w) in widths.iter().enumerate() {
        if i == active {
            continue;
        }
        if used + w > room {
            break;
        }
        used += w;
        shown.push(i);
    }
    if active < widths.len() {
        shown.push(active);
        shown.sort_unstable();
    }
    let hidden = all.into_iter().filter(|i| !shown.contains(i)).collect();
    (shown, hidden)
}

#[cfg(test)]
mod tests {
    #[test]
    fn drop_downs_open_at_the_start_edge_in_both_directions() {
        let anchor = Rect::from_min_size(pos2(300.0, 40.0), vec2(60.0, 24.0));
        let size = vec2(220.0, 120.0);
        let l = popup_align(false).align_rect(&anchor, size, 0.0);
        assert_eq!((l.left(), l.top()), (anchor.left(), anchor.bottom()));
        let r = popup_align(true).align_rect(&anchor, size, 0.0);
        assert_eq!((r.right(), r.top()), (anchor.right(), anchor.bottom()));
        assert!(r.left() < l.left(), "right to left grows toward the left");
    }
    use super::*;
    use crate::Lang;

    #[test]
    fn tabs_fit_or_go_to_more_with_active_kept() {
        let w = [100.0, 100.0, 100.0, 100.0];
        let (s, h) = fit_tabs(&w, 400.0, 28.0, 0);
        assert_eq!((s.len(), h.len()), (4, 0));
        let (s, h) = fit_tabs(&w, 250.0, 28.0, 0);
        assert_eq!((s, h), (vec![0, 1], vec![2, 3]));
        // the active tab stays, others make room
        let (s, h) = fit_tabs(&w, 250.0, 28.0, 3);
        assert_eq!((s, h), (vec![0, 3], vec![1, 2]));
        // a window narrower than one tab still shows the active one
        let (s, h) = fit_tabs(&w, 50.0, 28.0, 2);
        assert_eq!((s, h), (vec![2], vec![0, 1, 3]));
    }

    #[test]
    fn enabled_tooltip_has_desc_and_keys() {
        let keys = vec!["Ctrl+Z".to_string(), "UN".to_string()];
        let t = tip_text("Undo", "Revert the last action", "k.desc", &keys, None);
        assert_eq!(t.title, "Undo");
        assert_eq!(t.desc, "Revert the last action");
        assert_eq!(t.keys, "Ctrl+Z / UN");
        assert!(t.reason.is_empty());
    }

    #[test]
    fn disabled_tooltip_keeps_desc_and_reason() {
        let t = tip_text("Undo", "Revert", "k.desc", &[], Some("Nothing selected".into()));
        assert_eq!(t.desc, "Revert");
        assert_eq!(t.reason, "Nothing selected");
    }

    #[test]
    fn missing_desc_falls_back_to_label() {
        let t = tip_text("Undo", "k.desc", "k.desc", &[], Some("r".into()));
        assert_eq!(t.desc, "Undo");
        assert_eq!(tip_text("Undo", "", "k.desc", &[], None).desc, "Undo");
    }

    #[test]
    fn split_menu_rows_carry_description() {
        let (cat, reg) = (Catalog::new(Lang::En), Registry::builtin());
        let rb = Ribbon::default();
        let (mut with, mut total) = (0, 0);
        for c in reg.all().iter().filter(|c| !c.variants.is_empty()) {
            for r in rb.rows_of(&cat, &reg, c, None) {
                total += 1;
                let dk = format!("cmd.{}.desc", r.id);
                let has = cat.t(&dk) != dk;
                assert_eq!(!r.desc.is_empty(), has, "{}", r.id);
                with += usize::from(has);
            }
        }
        assert!(total > 0 && with > 0);
    }

    #[test]
    fn caption_ink_stays_in_its_row_in_every_locale() {
        let mut bad = vec![];
        for &l in Lang::ALL {
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, l));
            let _ = ctx.run(Default::default(), |_| {});
            let cat = Catalog::new(l);
            let _ = ctx.run(Default::default(), |ctx| {
                // the caption row is the last of the body: ink past it is cut by the panel edge
                for (role, h) in [(Role::GroupTitle, k::TITLE_H)] {
                    let f = crate::typo::font(role);
                    for (key, v) in cat.table(l) {
                        let Some(t) = v.as_str().filter(|_| key.starts_with("rgroup.")) else { continue };
                        let s = crate::rtl::display_for(t, l.is_rtl()).into_owned();
                        let g = ctx.fonts(|fo| fo.layout_no_wrap(s, f.clone(), Color32::WHITE));
                        // painted centred on the row, as `band` and `button` do
                        let top = -g.size().y / 2.0;
                        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                        for r in &g.rows {
                            for gl in &r.row.glyphs {
                                if gl.uv_rect.size.y <= 0.0 {
                                    continue;
                                }
                                let y = top + r.pos.y + gl.pos.y + gl.uv_rect.offset.y;
                                lo = lo.min(y);
                                hi = hi.max(y + gl.uv_rect.size.y);
                            }
                        }
                        if lo < -h / 2.0 - 0.5 || hi > h / 2.0 + 0.5 {
                            bad.push(format!("{} {role:?} {key}: ink {lo:.1}..{hi:.1} in ±{}", l.code(), h / 2.0));
                        }
                    }
                }
            });
        }
        assert!(bad.is_empty(), "{} captions leave their row:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn ribbon_labels_short() {
        let (cat, reg) = (Catalog::new(Lang::En), Registry::builtin());
        let get = |id: &str| short_label(&cat, reg.get(id).unwrap());
        assert_eq!(get("arch.wall_room"), "Rectangle");
        assert_eq!(get("arch.column"), "Column");
        assert_eq!(get("arch.curtain_wall"), "Curtain wall");
    }

    fn known_tabs() -> Vec<String> {
        Registry::builtin().tabs()
    }

    #[test]
    fn unknown_tab_falls_back_to_arch() {
        let known = known_tabs();
        for bad in ["", "nope", "ctx", "Modify | Walls", "  "] {
            assert_eq!(resolve_tab(bad, &known, false), "arch", "{bad:?}");
        }
        let mut r = Ribbon {
            tab: "view".into(),
            ..Default::default()
        };
        r.set_tab("zzz", &known);
        assert_eq!(r.tab, "arch");
        // a stale contextual tab without a selection also falls back
        r.tab = CTX_TAB.into();
        r.normalize_tab(&known);
        assert_eq!(r.tab, "arch");
        // no `arch` among the known tabs: the first known one
        let only = vec!["view".to_string(), "data".to_string()];
        assert_eq!(resolve_tab("zzz", &only, false), "view");
    }

    #[test]
    fn known_tab_is_unchanged() {
        let known = known_tabs();
        for t in &known {
            assert_eq!(&resolve_tab(t, &known, false), t);
            let mut r = Ribbon::default();
            r.set_tab(t, &known);
            assert_eq!(&r.tab, t);
        }
        assert_eq!(resolve_tab(CTX_TAB, &known, true), CTX_TAB);
    }

    #[test]
    fn alias_structure_opens_struct() {
        let known = known_tabs();
        assert!(known.iter().any(|t| t == "struct"));
        assert_eq!(resolve_tab("structure", &known, false), "struct");
        assert_eq!(resolve_tab("Structure", &known, false), "struct");
        assert_eq!(resolve_tab("architecture", &known, false), "arch");
    }

    #[test]
    fn strip_and_body_agree() {
        let reg = Registry::builtin();
        let known = reg.tabs();
        for bad in ["nope", "structure", CTX_TAB, "view"] {
            let mut r = Ribbon {
                tab: bad.into(),
                ..Default::default()
            };
            r.normalize_tab(&known);
            assert!(known.contains(&r.tab), "{bad}: {}", r.tab);
            assert!(!r.tab_commands(&reg).is_empty(), "{bad}: empty body on {}", r.tab);
        }
    }

    /// Tab captions never draw over each other, in the right-to-left languages too: the strip
    /// measures the shaped text it draws.
    #[test]
    fn tab_captions_do_not_overlap_in_rtl_languages() {
        fn texts(s: &egui::Shape, out: &mut Vec<Rect>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, out)),
                egui::Shape::Text(t) => out.push(t.galley.rect.translate(t.pos.to_vec2())),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let _ = crate::theme::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let reg = Registry::builtin();
        let th = Theme::new(crate::Mode::Light, crate::Density::Comfortable);
        let mut icons = IconCache::default();
        for lang in Lang::ALL.iter().copied().filter(|l| l.is_rtl()) {
            let cat = Catalog::new(lang);
            let mut r = Ribbon::default();
            let mut rects: Vec<Rect> = vec![];
            for _ in 0..2 {
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0))),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            r.show(ui, &th, &cat, &reg, &mut icons, None);
                        });
                    },
                );
                rects.clear();
                for cs in &out.shapes {
                    texts(&cs.shape, &mut rects);
                }
            }
            // the tabs start at the reading side: right of the tools in a mirrored strip
            let mut strip: Vec<Rect> = rects.into_iter().filter(|x| x.center().y < k::TAB_H + 24.0 && x.left() > 1366.0 - 1100.0).collect();
            strip.sort_by(|a, b| a.left().total_cmp(&b.left()));
            assert!(strip.len() >= 6, "{lang:?}: {} tab captions drawn", strip.len());
            for w in strip.windows(2) {
                // each tab slot is its caption plus 24 px, so the gap holds only when measure and draw agree
                let gap = (w[1].center().x - w[0].center().x) - (w[0].width() + w[1].width()) / 2.0;
                assert!(gap >= 24.0 - 0.01, "{lang:?}: {:?} and {:?} are {gap} px apart", w[0], w[1]);
            }
        }
    }

    #[test]
    fn headless_render_with_unknown_tab_keeps_a_body() {
        let ctx = egui::Context::default();
        let _ = crate::theme::install_fonts(&ctx);
        let (cat, reg) = (Catalog::new(Lang::En), Registry::builtin());
        let th = Theme::new(crate::Mode::Light, crate::Density::Comfortable);
        let mut icons = IconCache::default();
        for ctx_on in [false, true] {
            let mut r = Ribbon {
                tab: "no-such-tab".into(),
                ..Default::default()
            };
            if ctx_on {
                r.set_context(Some(("wall".into(), "Walls".into())));
                r.tab = "no-such-tab".into();
            }
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    r.show(ui, &th, &cat, &reg, &mut icons, None);
                });
            });
            assert!(known_tabs().contains(&r.tab));
            assert!(!r.tab_commands(&reg).is_empty());
        }
    }

    #[test]
    fn ctx_body_uses_surface_and_accent_tokens() {
        use crate::theme::contrast;
        for mode in [crate::Mode::Light, crate::Mode::Dark] {
            let th = Theme::new(mode, crate::Density::Comfortable);
            let fill = ctx_body_fill(&th);
            assert_eq!(fill, th.c("bg.panel"));
            // not the flat grey of a disabled band, nor the page background
            assert_ne!(fill, th.c("bg.sunken"), "{mode:?}");
            assert_ne!(fill, th.c("bg.app"), "{mode:?}");
            // the chip is the accent with its text pair
            let (chip, text) = (th.c("accent"), th.c("accent.text_on"));
            assert!(contrast(text, chip) >= 4.5, "{mode:?} chip text contrast");
            // the top rule must stand out from the surface
            assert!(contrast(chip, fill) >= 3.0, "{mode:?} rule contrast");
        }
    }

    #[test]
    fn large_label_single_line() {
        let ctx = egui::Context::default();
        let _ = crate::theme::install_fonts(&ctx);
        let reg = Registry::builtin();
        let m = rl::Metrics::default();
        let mut bad: Vec<String> = vec![];
        let _ = ctx.run(Default::default(), |ctx| {
            let f = crate::typo::font(Role::RibbonLabel);
            let tw = |s: &str| {
                ctx.fonts(|fo| {
                    fo.layout_no_wrap(s.to_owned(), f.clone(), Color32::PLACEHOLDER)
                        .size()
                        .x
                })
            };
            let space = tw("x x") - 2.0 * tw("x");
            for lang in [Lang::En, Lang::Ru] {
                let cat = Catalog::new(lang);
                for c in reg.all() {
                    if !c.on("R") || c.context.is_empty() || c.size != Some(Size::Large) {
                        continue;
                    }
                    let label = short_label(&cat, c);
                    let ww: Vec<f32> = label.split_whitespace().map(|w| tw(w)).collect();
                    let w = rl::wrap2(&ww, space, !c.variants.is_empty(), &m);
                    if w.lines() != 1 {
                        bad.push(format!("{lang:?} {} {label:?}", c.id));
                    }
                }
            }
        });
        assert!(bad.is_empty(), "two-line contextual labels: {bad:?}");
    }

    #[test]
    fn ru_short_keys_pair_up() {
        let keys = |frags: &[(&str, &str)]| -> std::collections::BTreeSet<String> {
            let mut out = std::collections::BTreeSet::new();
            // en keeps ui/commands at the root (not in its fragments): skip them for a like-for-like pair.
            for (name, body) in frags.iter().filter(|f| !matches!(f.0, "ui.json" | "commands.json")) {
                let m: HashMap<String, serde_json::Value> =
                    serde_json::from_str(body).unwrap_or_else(|e| panic!("{name}: {e}"));
                out.extend(m.into_keys().filter(|k| k.ends_with(".short")));
            }
            out
        };
        let (en, ru) = (
            keys(crate::fragments::I18N_EN_FRAGMENTS),
            keys(
                crate::fragments::I18N_ALL
                    .iter()
                    .find(|e| e.0 == "ru")
                    .map_or(&[][..], |e| e.1),
            ),
        );
        assert_eq!(en, ru, "en and ru .short keys differ");
    }

    /// A long caption widens its button: nothing is cut, whatever the caption.
    #[test]
    fn a_planted_long_label_widens_its_button() {
        let m = rl::Metrics::default();
        let it = rl::ItemIn { size: Size::Medium, priority: 5, daily: None, split: false, label_w: 400.0, large_w: 400.0 };
        for size in [Size::Medium, Size::Large] {
            assert!(rl::button_w(&it, size, &m) >= 400.0, "{size:?}");
        }
    }

    #[test]
    fn short_label_falls_back_to_full_and_tooltip_keeps_full() {
        let reg = Registry::builtin();
        let ru = Catalog::new(Lang::Ru);
        // no .short key: the full name, cut at the parenthesised note
        let plain = reg.get("str.brace").unwrap();
        let key = format!("{}.short", plain.label_key());
        assert_eq!(ru.t(&key), key);
        let full = ru.t(&plain.label_key());
        assert_eq!(short_label(&ru, plain), full.split(" (").next().unwrap().trim());
        // with .short: the caption is shorter, the tooltip title stays the full name
        for id in ["arch.room_auto", "data.export_ifc", "view.place_sheet_list"] {
            let c = reg.get(id).unwrap();
            let full = ru.t(&c.label_key());
            let short = short_label(&ru, c);
            assert!(short != full && short.len() < full.len(), "{id}: {short}");
            let tip = tip_text(&full, &ru.t(&format!("{}.desc", c.label_key())), "-", &[], None);
            assert_eq!(tip.title, full, "{id}");
        }
    }

    #[test]
    fn contextual_tab_opens_and_returns() {
        let mut r = Ribbon {
            tab: "view".into(),
            ..Default::default()
        };
        r.set_context(Some(("wall".into(), "Walls".into())));
        assert_eq!(r.tab, CTX_TAB);
        r.set_context(Some(("duct".into(), "Ducts".into())));
        assert_eq!(r.tab, CTX_TAB);
        r.set_context(None);
        assert_eq!(r.tab, "view");
        let reg = Registry::builtin();
        r.available = Some(["arch.level".to_string()].into_iter().collect());
        assert!(r.enabled(&reg, "str.level") && !r.enabled(&reg, "str.beam"));
    }

    #[test]
    fn long_labels_wrap_to_two_rows() {
        let ctx = crate::theme::headless_ctx();
        let _ = ctx.run(Default::default(), |ctx| {
            let f = crate::typo::font(Role::RibbonLabel);
            let g = ctx.fonts(|fo| {
                fo.layout_job(label_job(
                    "Wall by room outline",
                    &f,
                    egui::Color32::WHITE,
                    60.0,
                ))
            });
            assert_eq!(g.rows.len(), 2);
            assert!(g.size().x <= 60.5, "{}", g.size().x);
            let g =
                ctx.fonts(|fo| fo.layout_job(label_job("Door", &f, egui::Color32::WHITE, 60.0)));
            assert_eq!(g.rows.len(), 1);
        });
    }

    /// The caption of every ribbon command fits its button in every shipped locale: a button is
    /// as wide as its caption (medium on one line, large wrapped to at most two), so no label is
    /// cut; at 1366 px a locale may collapse groups but never overflows the ribbon.
    #[test]
    fn every_locale_label_fits_its_button() {
        let reg = Registry::builtin();
        let mut bad: Vec<String> = vec![];
        let mut tabs = reg.tabs();
        tabs.push(CTX_TAB.into());
        for lang in Lang::ALL.iter().copied() {
            let cat = Catalog::new(lang);
            measured(lang, &mut |tw, m| {
                for tab in &tabs {
                    let r = Ribbon {
                        tab: tab.clone(),
                        context: Some(("wall".into(), "Walls".into())),
                        ..Default::default()
                    };
                    let cmds = r.tab_commands(&reg);
                    let (draws, ins) = build_groups(&cmds, &reg, &cat, &r.split, tw, m);
                    for (gd, gi) in draws.iter().zip(&ins) {
                        for (e, it) in gd.entries.iter().zip(&gi.items) {
                            if (it.label_w - tw(&e.label, false)).abs() > 0.01 {
                                bad.push(format!("{lang:?} {} medium {:.1}", e.cmd.id, it.label_w));
                            }
                            if e.wrap.lines() > 2 {
                                bad.push(format!("{lang:?} {} {} lines", e.cmd.id, e.wrap.lines()));
                            }
                        }
                    }
                    let avail = 1366.0 - 12.0 - 2.0 * k::EDGE;
                    let lay = rl::layout(&ins, avail, Stage::Full, m);
                    if lay.overflow_from != ins.len() || lay.width > avail + 0.01 {
                        bad.push(format!("{lang:?} {tab} overflows at 1366: {:.0}", lay.width));
                    }
                    for (go, (gi, gd)) in lay.groups.iter().zip(ins.iter().zip(&draws)) {
                        for p in &go.items {
                            let need = rl::button_w(&gi.items[p.item], p.size, m);
                            if need > p.rect.width() + 0.01 {
                                bad.push(format!("{lang:?} {} cut", gd.entries[p.item].label));
                            }
                        }
                    }
                }
            });
        }
        let msg = bad.join("
");
        assert!(bad.is_empty(), "{} labels cut or overflowing:
{msg}", bad.len());
    }

    /// Variants and launchers in the commands json point at real ribbon commands of the same tab.
    #[test]
    fn ribbon_metadata_consistent() {
        let reg = Registry::builtin();
        let mut owner: HashMap<&str, &str> = HashMap::new();
        for c in reg.all() {
            if let Some(p) = c.priority {
                assert!((1..=9).contains(&p), "{}: priority {p}", c.id);
            }
            for v in &c.variants {
                let vc = reg.get(v).unwrap_or_else(|| panic!("{}: unknown variant {v}", c.id));
                assert!(vc.on("R"), "{v}: variant not on the ribbon");
                assert_eq!(vc.tab, c.tab, "{v}: variant of {} on another tab", c.id);
                assert!(vc.variants.is_empty(), "{v}: nested variants");
                assert!(!vc.launcher, "{v}: a variant cannot be a launcher");
                assert!(owner.insert(v, &c.id).is_none(), "{v}: variant of two buttons");
            }
            if c.launcher || c.size.is_some() {
                assert!(c.on("R"), "{}: ribbon metadata off the ribbon", c.id);
            }
        }
        // the everyday tools are large
        for id in [
            "arch.wall",
            "arch.door",
            "arch.window",
            "arch.floor",
            "arch.roof",
            "arch.column",
            "arch.room",
            "ann.dim",
            "mod.move",
            "mod.copy",
            "mod.rotate",
            "mod.mirror",
            "arch.ceiling",
            "arch.stair",
            "str.beam",
            "str.column",
            "str.slab",
            "str.footing",
            "str.rebar",
            "mep.duct",
            "mep.pipe",
            "mep.light",
            "mep.equipment",
            "view.plan",
            "view.3d",
        ] {
            assert_eq!(reg.get(id).unwrap().size, Some(Size::Large), "{id}");
        }
    }

    /// Width of the band in a window of `w` points: the panel frame and the edge insets are off.
    fn band_w(w: f32) -> f32 {
        w - 12.0 - 2.0 * k::EDGE
    }

    /// Runs `f` with the text measure of the app in `lang`: the faces its script needs, letters
    /// joined and turned as drawn, and the width of its own word for "More".
    fn measured(lang: Lang, f: &mut dyn FnMut(&dyn Fn(&str, bool) -> f32, &rl::Metrics)) {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions_for_lang(crate::theme::UiFont::Sans, lang));
        // fonts load on the first frame; measure from the second
        let _ = ctx.run(Default::default(), |_| {});
        let th = Theme::new(crate::theme::Mode::Light, crate::theme::Density::Compact);
        let fonts = [th.font(Role::RibbonLabel), th.font(Role::GroupTitle)];
        let _ = ctx.run(Default::default(), |ctx| {
            let tw = |s: &str, title: bool| {
                let s = crate::rtl::display_for(s, lang.is_rtl()).into_owned();
                let font = fonts[usize::from(title)].clone();
                ctx.fonts(|fo| fo.layout_no_wrap(s, font, Color32::PLACEHOLDER).size().x)
            };
            let more_label_w = tw(&Catalog::new(lang).t("ribbon.overflow"), false);
            f(&tw, &rl::Metrics { more_label_w, ..Default::default() });
        });
    }

    fn metrics_in(lang: Lang) -> rl::Metrics {
        let mut out = rl::Metrics::default();
        measured(lang, &mut |_, m| out = *m);
        out
    }

    /// Width beside the groups of a layout: the trailing menu takes its part.
    fn free_w(w: f32, lay: &rl::Layout, groups: usize, m: &rl::Metrics) -> f32 {
        let menu = if lay.overflow_from < groups { m.overflow_w + m.group_gap } else { 0.0 };
        band_w(w) - lay.width - menu
    }

    /// Lays out every tab with real labels and the UI font at the standard window widths.
    fn each_layout(lang: Lang, f: &mut dyn FnMut(&str, f32, &[GroupDraw], &[GroupIn], &rl::Layout)) {
        each_layout_at(lang, &[1024.0, 1280.0, 1366.0, 1440.0, 1600.0, 1920.0, 2560.0], f);
    }

    fn each_layout_at(
        lang: Lang,
        widths: &[f32],
        f: &mut dyn FnMut(&str, f32, &[GroupDraw], &[GroupIn], &rl::Layout),
    ) {
        each_layout_from(Stage::Full, lang, widths, f);
    }

    /// The two looks of the band: large buttons, and the small ones a new user starts with.
    const LOOKS: [Stage; 2] = [Stage::Full, Stage::NoLarge];

    fn each_layout_from(
        min: Stage,
        lang: Lang,
        widths: &[f32],
        f: &mut dyn FnMut(&str, f32, &[GroupDraw], &[GroupIn], &rl::Layout),
    ) {
        let cat = Catalog::new(lang);
        let reg = Registry::builtin();
        measured(lang, &mut |tw, m| {
            let mut tabs = reg.tabs();
            tabs.push(CTX_TAB.into());
            for tab in &tabs {
                let r = Ribbon {
                    tab: tab.clone(),
                    context: Some(("wall".into(), "Walls".into())),
                    ..Default::default()
                };
                let cmds = r.tab_commands(&reg);
                let (draws, ins) = build_groups(&cmds, &reg, &cat, &r.split, tw, m);
                let ladder = rl::Ladder::new(&ins, min, m);
                for &w in widths {
                    let lay = ladder.at(&ins, band_w(w), m);
                    f(tab, w, &draws, &ins, &lay);
                }
            }
        });
    }

    /// The groups of a tab, their order and the order of their commands are the same in every
    /// language; how many of them fit depends on the words of the language alone.
    #[test]
    fn every_language_has_the_same_groups_and_commands_in_the_same_order() {
        let mut first: HashMap<String, Vec<Vec<String>>> = HashMap::new();
        for lang in Lang::ALL.iter().copied() {
            each_layout_at(lang, &[1366.0], &mut |tab, _, draws, _, lay| {
                let ids: Vec<Vec<String>> =
                    draws.iter().map(|d| d.entries.iter().map(|e| e.cmd.id.clone()).collect()).collect();
                assert_eq!(first.entry(tab.to_string()).or_insert_with(|| ids.clone()), &ids, "{lang:?} {tab}");
                let xs: Vec<f32> = lay.groups.iter().map(|g| g.x).collect();
                assert!(xs.windows(2).all(|w| w[0] < w[1]), "{lang:?} {tab}: groups out of order");
                for (go, gd) in lay.groups.iter().zip(draws) {
                    let mut seen: Vec<usize> = go.items.iter().map(|p| p.item).collect();
                    seen.extend(go.hidden(gd.entries.len()));
                    seen.sort_unstable();
                    let all: Vec<usize> = (0..gd.entries.len()).collect();
                    assert_eq!(seen, all, "{lang:?} {tab}: {} loses a command", gd.title);
                }
            });
        }
        assert!(first.len() >= 10, "{} tabs", first.len());
    }

    /// Window widths of the usual screens at 100, 125 and 150 percent, in points.
    const SCREENS: [f32; 9] = [
        1366.0, 1600.0, 1920.0,
        1366.0 / 1.25, 1600.0 / 1.25, 1920.0 / 1.25,
        1366.0 / 1.5, 1600.0 / 1.5, 1920.0 / 1.5,
    ];

    /// No group is folded, whole or in part, nor drawn with smaller buttons, while the free width
    /// of the band would hold its next richer form.
    #[test]
    fn no_group_is_folded_while_it_would_fit() {
        let mut bad = vec![];
        for min in LOOKS {
            let mut folded = 0;
            for lang in Lang::ALL.iter().copied() {
                let m = metrics_in(lang);
                each_layout_from(min, lang, &SCREENS, &mut |tab, w, draws, ins, lay| {
                    let free = free_w(w, lay, ins.len(), &m);
                    for (i, go) in lay.groups.iter().enumerate() {
                        folded += usize::from(go.items.len() < ins[i].items.len());
                        let need = rl::next_form(&ins[i], go, min, &m);
                        if need <= go.w + free {
                            let title = &draws[i].title;
                            bad.push(format!("{lang:?} {tab} @{w:.0} from {min:?}: {title} needs {need}, {free} free"));
                        }
                    }
                });
            }
            assert!(folded > 100, "{min:?}: {folded} folded groups looked at");
        }
        assert!(bad.is_empty(), "{} groups folded with room for them: {bad:#?}", bad.len());
    }

    /// The daily commands of [`rl::DAILY`] stay labelled buttons at 1366, whatever the language.
    #[test]
    fn main_commands_are_on_the_band_from_1280_in_every_language() {
        let mut gone: Vec<String> = vec![];
        for lang in Lang::ALL.iter().copied() {
            let mut tabs = 0;
            let widths = [1280.0, 1366.0, 1440.0, 1920.0];
            each_layout_at(lang, &widths, &mut |tab, w, draws, _, lay| {
                let list = if tab == CTX_TAB { "modify" } else { tab };
                let Some((_, daily)) = rl::DAILY.iter().find(|d| d.0 == list) else { return };
                tabs += 1;
                for id in *daily {
                    assert!(
                        draws.iter().any(|d| d.entries.iter().any(|e| e.cmd.id == *id)),
                        "{id} is no button of {tab}"
                    );
                    let labelled = lay.groups.iter().zip(draws).any(|(g, d)| {
                        g.items.iter().any(|p| d.entries[p.item].cmd.id == *id && p.size != Size::Small)
                    });
                    if !labelled {
                        gone.push(format!("{lang:?} {tab} @{w}: {id}"));
                    }
                }
            });
            assert_eq!(tabs, (rl::DAILY.len() + 1) * widths.len(), "{lang:?}");
        }
        assert!(gone.is_empty(), "not on the band: {gone:#?}");
    }

    /// The main commands of the building tabs and of Modify are large buttons with the drawing of
    /// 32 points at 1600 and 1920. One stays small at 1600 only where long words leave no room for
    /// it even with every rare command in a "More" list; at 1920 none does.
    #[test]
    fn main_commands_are_large_from_1600() {
        let mut small: Vec<String> = vec![];
        for lang in Lang::ALL.iter().copied() {
            let (m, cat) = (metrics_in(lang), Catalog::new(lang));
            each_layout_at(lang, &[1600.0, 1920.0], &mut |tab, w, draws, ins, lay| {
                let large: Vec<bool> = lay.groups.iter().zip(ins).map(|(g, i)| i.main_large(g.stage)).collect();
                for (at, ((g, i), d)) in lay.groups.iter().zip(ins).zip(draws).enumerate() {
                    let widths = (0..ins.len()).map(|n| rl::mains_only(&ins[n], n == at || large.get(n) == Some(&true), &m));
                    let need = widths.sum::<f32>() + m.group_gap * (ins.len() - 1) as f32;
                    for (n, e) in d.entries.iter().enumerate() {
                        let main = e.size == Size::Large && i.items[n].daily.is_some();
                        if main && !g.items.iter().any(|p| p.item == n && p.size == Size::Large) {
                            let line = format!("{lang:?} {tab} @{w}: {} lacks {} points", e.cmd.id, need - band_w(w));
                            // it stays a button with its picture, its words and its tooltip
                            let shown = g.items.iter().any(|p| p.item == n && p.size == Size::Medium);
                            assert!(shown && !e.cmd.icon.is_empty() && !e.label.is_empty(), "{line}: not shown");
                            let (key, dk) = (e.cmd.label_key(), format!("{}.desc", e.cmd.label_key()));
                            let tip = tip_text(&cat.t(&key), &cat.t(&dk), &dk, &[], None);
                            assert!(tip.title != key && !tip.title.is_empty() && !tip.desc.is_empty(), "{line}: no tooltip");
                            if w >= 1920.0 || need <= band_w(w) {
                                small.push(line);
                            } else {
                                println!("no room: {line}");
                            }
                        }
                    }
                }
            });
        }
        assert!(small.is_empty(), "not large: {small:#?}");
    }

    /// At 1366 a main command is small only where its large form does not fit even with every
    /// rare command of the tab in a "More" list.
    #[test]
    fn main_commands_are_small_only_without_room_at_1366() {
        let (mut bad, mut seen) = (vec![], 0);
        for lang in Lang::ALL.iter().copied() {
            let m = metrics_in(lang);
            each_layout_at(lang, &[1366.0], &mut |tab, w, draws, ins, lay| {
                let large: Vec<bool> = lay.groups.iter().zip(ins).map(|(g, i)| i.main_large(g.stage)).collect();
                for i in (0..large.len()).filter(|&i| !large[i] && ins[i].items.iter().any(|it| it.daily.is_some())) {
                    seen += 1;
                    let widths = (0..ins.len()).map(|n| rl::mains_only(&ins[n], n == i || large[n], &m));
                    let need = widths.sum::<f32>() + m.group_gap * (ins.len() - 1) as f32;
                    if need <= band_w(w) {
                        bad.push(format!("{lang:?} {tab}: {} needs {need}", draws[i].title));
                    }
                }
            });
        }
        println!("{seen} groups with small main commands at 1366");
        assert!(bad.is_empty(), "small although there is room: {bad:#?}");
    }

    /// From 1280 to 1600, a window that grows by a pixel never puts a button of the most used
    /// groups, or a small group such as Extrusion and Void extrusion, back into a list, in both looks
    /// and every language. Only a main command that turns large may take that room.
    #[test]
    fn a_wider_window_keeps_the_most_used_buttons_and_the_small_groups() {
        let widths: Vec<f32> = (1280u16..=1600).map(f32::from).collect();
        let mains = |g: &GroupIn| g.items.iter().filter(|it| it.daily.is_some()).count();
        let (mut bad, mut looked): (std::collections::BTreeSet<String>, usize) = Default::default();
        for look in LOOKS {
            for lang in Lang::ALL.iter().copied() {
                let mut before: (String, usize, Vec<usize>) = Default::default();
                each_layout_from(look, lang, &widths, &mut |tab, w, draws, ins, lay| {
                    let mut shown: Vec<usize> = lay.groups.iter().map(|g| g.items.len()).collect();
                    shown.resize(ins.len(), 0);
                    let large = |(g, i): &(&rl::GroupOut, &GroupIn)| {
                        mains(i) > 0 && g.stage != Stage::Collapsed && i.main_large(g.stage)
                    };
                    let large = lay.groups.iter().zip(ins).filter(large).count();
                    let first = ins.iter().map(GroupIn::priority).min();
                    if before.0 == tab && large <= before.1 {
                        for (n, i) in ins.iter().enumerate() {
                            let keeps = i.items.len() < mains(i).max(1) + rl::MORE_MIN || Some(i.priority()) == first;
                            if keeps && shown[n] < before.2[n] {
                                let title = &draws[n].title;
                                bad.insert(format!("{lang:?} {look:?} {tab} @{w}: {title} {} -> {}", before.2[n], shown[n]));
                            }
                        }
                        looked += 1;
                    }
                    before = (tab.to_string(), large, shown);
                });
            }
        }
        assert!(looked >= 300 * 2 * Lang::ALL.len(), "{looked} steps");
        assert!(bad.is_empty(), "{} times a button goes back into a list in a wider window: {bad:#?}", bad.len());
    }

    /// Systems shows commands of other tabs too: each once in the tab, with the caption it has at
    /// home, and the band is used at the usual desktop widths in every language.
    #[test]
    fn systems_borrows_commands_and_fills_the_band() {
        let reg = Registry::builtin();
        for (tab, group, ids) in crate::commands::GUESTS {
            for id in ids {
                let home = reg.get(id).unwrap_or_else(|| panic!("{id} is no command"));
                assert!(home.on("R") && home.tab.as_deref().is_some_and(|t| t != tab), "{id} is at home in {tab}");
                let here: Vec<_> = reg.on_tab(tab).into_iter().filter(|c| c.id == *id).collect();
                assert_eq!(here.len(), 1, "{id} in {tab}");
                assert!(here[0].guest && group_name(here[0]) == group, "{id}");
                assert_eq!(here[0].label_key(), home.label_key(), "{id}");
            }
        }
        for lang in Lang::ALL.iter().copied() {
            let m = metrics_in(lang);
            each_layout_at(lang, &[1600.0, 1920.0], &mut |tab, w, draws, ins, lay| {
                if tab != "systems" {
                    return;
                }
                let mut ids: Vec<&str> = draws.iter().flat_map(|d| d.entries.iter().map(|e| e.cmd.id.as_str())).collect();
                let n = ids.len();
                ids.sort_unstable();
                ids.dedup();
                assert_eq!(ids.len(), n, "{lang:?}: a command stands twice");
                let free = free_w(w, lay, ins.len(), &m);
                // short words leave more: then every command has its labelled button already
                let all = lay.overflow_from == ins.len()
                    && lay.groups.iter().zip(ins).all(|(g, i)| {
                        g.items.len() == i.items.len() && g.items.iter().all(|p| p.size != Size::Small)
                    });
                assert!(all || free < 0.12 * band_w(w), "{lang:?} @{w}: {free} points empty");
            });
        }
    }

    /// Push and pull and the most used 3D tools stand beside the "More" list of Modify at 1920.
    #[test]
    fn modify_shows_3d_tools_at_1920() {
        for (lang, least) in [(Lang::En, 6), (Lang::De, 3), (Lang::Ar, 3)] {
            each_layout_at(lang, &[1920.0], &mut |tab, _, draws, _, lay| {
                if tab != "modify" {
                    return;
                }
                let g = draws.iter().position(|d| d.entries.iter().any(|e| e.cmd.id == "e3d.gizmo")).expect("the 3D group");
                let ids: Vec<&str> =
                    lay.groups[g].items.iter().map(|p| draws[g].entries[p.item].cmd.id.as_str()).collect();
                assert!(ids.contains(&"mass.push_pull") && ids.len() >= least, "{lang:?}: {ids:?}");
            });
        }
    }

    /// A window dragged wider point by point: no group folds and opens again within a few points,
    /// and the same width always gives the same band.
    #[test]
    fn dragging_the_window_point_by_point_does_not_flicker() {
        let widths: Vec<f32> = (1200..1700).map(|w| w as f32).collect();
        for (lang, min) in [Lang::En, Lang::De, Lang::Ar].into_iter().flat_map(|l| LOOKS.map(|min| (l, min))) {
            let mut last: HashMap<(String, usize), Vec<((Stage, usize), f32)>> = HashMap::new();
            each_layout_from(min, lang, &widths, &mut |tab, w, draws, _, lay| {
                if !matches!(tab, "arch" | "modify" | "systems") {
                    return;
                }
                for (i, g) in lay.groups.iter().enumerate() {
                    let now = (g.stage, g.items.len());
                    let runs = last.entry((tab.to_string(), i)).or_default();
                    if runs.last().is_some_and(|r| r.0 == now) {
                        continue;
                    }
                    if let [.., before, (_, since)] = runs[..] {
                        assert!(
                            before.0 != now || w - since > 8.0,
                            "{lang:?} {tab} @{w} from {min:?}: {} back at {now:?} after {} points", draws[i].title, w - since
                        );
                    }
                    runs.push((now, w));
                }
            });
            assert!(!last.is_empty());
        }
    }

    /// Neither another frame nor another width measures the band again; another language does.
    #[test]
    fn the_band_is_measured_once_per_language() {
        let ctx = egui::Context::default();
        let _ = crate::theme::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let (reg, mut icons) = (Registry::builtin(), IconCache::default());
        let th = Theme::new(crate::Mode::Light, crate::Density::Compact);
        let mut r = Ribbon::default();
        let mut frame = |r: &mut Ribbon, w: f32, cat: &Catalog| {
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, 768.0));
            let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _ = r.show(ui, &th, cat, &reg, &mut icons, None);
                });
            });
            (r.measured.built, r.measured.text.borrow().len())
        };
        let (en, de) = (Catalog::new(Lang::En), Catalog::new(Lang::De));
        for _ in 0..3 {
            frame(&mut r, 1366.0, &en);
        }
        let was = frame(&mut r, 1366.0, &en);
        assert!(was.1 > 0);
        for _ in 0..5 {
            assert_eq!(frame(&mut r, 1366.0, &en), was, "measured again at the same width");
        }
        let wider = frame(&mut r, 1367.0, &en);
        assert_eq!(wider, was, "a wider window measures again");
        frame(&mut r, 1367.0, &de);
        assert_eq!(r.measured.of.as_ref().map(|o| o.0), Some(Lang::De));
        let caption = (false, de.t("ribbon.overflow"));
        assert!(r.measured.text.borrow().contains_key(&caption), "the other language is not measured");
    }

    /// A tool behind a folded group or a "More" list lights the button it stands behind.
    #[test]
    fn a_button_that_holds_the_running_tool_is_lit() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let th = Theme::new(crate::Mode::Light, crate::Density::Compact);
        let ctx = egui::Context::default();
        let _ = crate::theme::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let mut icons = IconCache::default();
        let (mut groups, mut variants) = (0, 0);
        for tab in ["arch", "modify"] {
            let mut r = Ribbon { tab: tab.into(), ..Default::default() };
            let mut lit = |active: Option<&str>| {
                let mut found = vec![];
                for _ in 0..3 {
                    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(760.0, 600.0));
                    let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    let out = ctx.run(raw, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            r.show(ui, &th, &cat, &reg, &mut icons, active);
                        });
                    });
                    found = out
                        .shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            egui::Shape::Rect(b) if b.fill == th.c("accent.subtle") => Some(b.rect),
                            _ => None,
                        })
                        .collect();
                }
                found
            };
            let idle = lit(None);
            let cmds = reg.on_tab(tab);
            let at = |c: &Command| button_rect(&ctx, &c.id);
            let mut behind: Vec<(Rect, &Command)> = vec![];
            for c in &cmds {
                let Some(b) = at(c) else { continue };
                if cmds.iter().filter(|o| at(o) == Some(b)).count() > 1 {
                    behind.push((b, *c));
                }
            }
            for (b, c) in behind {
                // the first variant that stands behind this button, else the command
                let own = |v: &&String| button_rect(&ctx, v).is_none_or(|r| r == b);
                let run = c.variants.iter().find(own).map_or(c.id.as_str(), |v| v.as_str());
                variants += usize::from(run != c.id);
                let now = lit(Some(reg.resolve(run)));
                // the arrow of a split button lies in the button that is lit
                let within = |lit: &[Rect]| lit.iter().any(|r| r.contains_rect(b));
                assert!(!within(&idle) && within(&now), "{tab}: {run} runs, {b:?} is not lit: {now:?}");
                groups += 1;
            }
        }
        assert!(groups >= 20 && variants >= 1, "{groups} commands behind a button, {variants} variants");
    }

    /// The "More" list opens by a click and from the keyboard, read from either side, names every
    /// command it holds and runs the one picked.
    #[test]
    fn the_more_list_opens_by_mouse_and_keyboard_from_both_sides() {
        let reg = Registry::builtin();
        for (lang, keys) in [(Lang::En, false), (Lang::En, true), (Lang::Ar, false), (Lang::Ar, true)] {
            let tag = format!("{lang:?} keys={keys}");
            let ctx = egui::Context::default();
            let _ = crate::theme::install_fonts(&ctx);
            ctx.enable_accesskit();
            let _ = ctx.run(egui::RawInput::default(), |_| {});
            let cat = Catalog::new(lang);
            let th = Theme::new(crate::Mode::Light, crate::Density::Compact);
            let mut icons = IconCache::default();
            let mut r = Ribbon { tab: "modify".into(), rtl: lang.is_rtl(), ..Default::default() };
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0));
            let mut frame = |r: &mut Ribbon, events: Vec<egui::Event>| {
                let mut picked = None;
                let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
                let out = ctx.run(raw, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        picked = r.show(ui, &th, &cat, &reg, &mut icons, None).or(picked.take());
                    });
                });
                (picked, out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default())
            };
            let click = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let enter = |pressed: bool| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            };
            for _ in 0..3 {
                frame(&mut r, vec![]);
            }
            let (_, nodes) = frame(&mut r, vec![]);
            let head = format!("{}: ", cat.t("ribbon.overflow"));
            let (id, node) = nodes
                .iter()
                .find(|(_, n)| n.label().is_some_and(|l| l.starts_with(&head)))
                .unwrap_or_else(|| panic!("{tag}: no More button"));
            let b = node.bounds().expect("bounds");
            let at = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
            let before: Vec<_> = nodes.iter().map(|(id, _)| *id).collect();
            if keys {
                let ask = egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target: *id,
                    data: None,
                };
                frame(&mut r, vec![egui::Event::AccessKitActionRequest(ask)]);
                frame(&mut r, vec![enter(true)]);
                frame(&mut r, vec![enter(false)]);
            } else {
                frame(&mut r, vec![egui::Event::PointerMoved(at)]);
                frame(&mut r, vec![click(at, true)]);
                frame(&mut r, vec![click(at, false)]);
            }
            for _ in 0..3 {
                frame(&mut r, vec![]);
            }
            let (_, nodes) = frame(&mut r, vec![]);
            let rows: Vec<_> = nodes
                .iter()
                .filter(|(id, n)| !before.contains(id) && !n.is_disabled())
                .filter(|(_, n)| n.label().is_some_and(|l| !l.trim().is_empty()))
                .filter(|(_, n)| n.bounds().is_some_and(|r| r.y0 > b.y1 - 1.0 && r.x0 >= 0.0 && r.x1 <= 1366.0))
                .collect();
            assert!(rows.len() >= rl::MORE_MIN, "{tag}: {} rows in the list", rows.len());
            let row = rows[0].1.bounds().unwrap();
            let at = pos2(((row.x0 + row.x1) / 2.0) as f32, ((row.y0 + row.y1) / 2.0) as f32);
            frame(&mut r, vec![egui::Event::PointerMoved(at)]);
            frame(&mut r, vec![click(at, true)]);
            let (picked, _) = frame(&mut r, vec![click(at, false)]);
            let picked = picked.unwrap_or_else(|| panic!("{tag}: the row runs nothing"));
            assert!(reg.get(&picked).is_some(), "{tag}: {picked}");
        }
    }

    /// Audit 20: a narrowing window never strips captions; a group folds into its labelled
    /// drop-down instead. Only the icons in [`ICON_ONLY`] may go bare.
    #[test]
    fn no_command_loses_its_caption() {
        let reg = Registry::builtin();
        for c in reg.all().iter().filter(|c| c.on("R")) {
            if c.size == Some(Size::Small) {
                assert!(ICON_ONLY.contains(&c.id.as_str()), "{} is icon-only", c.id);
            }
        }
        for lang in [Lang::En, Lang::Ru] {
            each_layout(lang, &mut |tab, w, draws, _, lay| {
                for (go, gd) in lay.groups.iter().zip(draws) {
                    assert_ne!(go.stage, Stage::IconOnly, "{lang:?} {tab} @{w}");
                    for p in go.items.iter().filter(|p| p.size == Size::Small) {
                        let id = gd.entries[p.item].cmd.id.as_str();
                        assert!(ICON_ONLY.contains(&id), "{lang:?} {tab} @{w}: {id} bare");
                    }
                }
            });
        }
    }

    #[test]
    fn layout_fits_without_overlap_or_clipping() {
        for lang in [Lang::En, Lang::Ru] {
            each_layout(lang, &mut |tab, w, draws, ins, lay| {
                let m = rl::Metrics::default();
                let avail = w - 12.0 - 2.0 * k::EDGE;
                let tag = format!("{lang:?} {tab} @{w}");
                assert!(lay.width <= avail + 0.01, "{tag}: {} > {avail}", lay.width);
                if w >= 1280.0 {
                    assert_eq!(lay.overflow_from, ins.len(), "{tag}: overflow menu");
                }
                let mut rects: Vec<Rect> = vec![];
                for (go, (gi, gd)) in lay.groups.iter().zip(ins.iter().zip(draws)) {
                    let frame = Rect::from_min_size(pos2(go.x, 0.0), vec2(go.w, m.band_h));
                    let title_need = gi.title_w + 2.0 * m.title_pad_x
                        + if gi.launcher { 2.0 * m.launcher_w } else { 0.0 };
                    // a collapsed group wraps its title over two lines inside the drop-down
                    let title_need = if go.collapsed_rect.is_some() {
                        gi.collapsed_w + 2.0 * m.large_pad_x
                    } else {
                        title_need
                    };
                    assert!(title_need <= go.w + 0.5, "{tag}: title of {}", gd.title);
                    for p in &go.items {
                        assert!(frame.contains_rect(p.rect), "{tag}: {:?} outside", p.rect);
                        let it = &gi.items[p.item];
                        let e = &gd.entries[p.item];
                        let need = rl::button_w(it, p.size, &m);
                        assert!(need <= p.rect.width() + 0.01, "{tag}: {} clipped", e.label);
                        if p.size == Size::Large {
                            assert!(e.wrap.lines() <= 2, "{tag}: {}", e.label);
                            assert!(
                                e.wrap.w + 2.0 * m.large_pad_x <= p.rect.width() + 0.01,
                                "{tag}: {} wider than its button",
                                e.label
                            );
                        }
                        // whole points: edges on pixels at 1x and 2x
                        assert_eq!(p.rect.min.x.fract(), 0.0, "{tag}: {}", e.label);
                        assert_eq!(p.rect.width().fract(), 0.0, "{tag}: {}", e.label);
                        rects.push(p.rect);
                    }
                    rects.extend(go.collapsed_rect);
                    if let Some(more) = go.more {
                        assert!(frame.contains_rect(more), "{tag}: More of {} outside", gd.title);
                        rects.push(more);
                    }
                }
                for (i, a) in rects.iter().enumerate() {
                    for b in &rects[i + 1..] {
                        let o = a.intersect(*b);
                        assert!(
                            o.width() <= 0.0 || o.height() <= 0.0,
                            "{tag}: {a:?} overlaps {b:?}"
                        );
                    }
                }
            });
        }
    }

    #[test]
    fn structure_groups_keep_footings_together_and_no_lone_button() {
        let reg = Registry::builtin();
        let on_struct: Vec<&Command> = reg
            .all()
            .iter()
            .filter(|c| c.tab.as_deref() == Some("struct") && c.on("R"))
            .collect();
        let group_of_id = |id: &str| {
            let c = on_struct.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id}"));
            group_name(c).to_string()
        };
        let found = group_of_id("str.footing");
        for id in ["str.strip_footing", "str.raft", "str.footing_all"] {
            assert_eq!(group_of_id(id), found, "{id}");
        }
        let ids: Vec<&str> = on_struct
            .iter()
            .filter(|c| group_name(c) == found)
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["str.footing", "str.strip_footing", "str.raft", "str.footing_all"]
        );
        assert_eq!(group_of_id("str.slab_opening"), group_of_id("str.slab"));
        let rebar = group_of_id("str.rebar");
        for id in ["str.rebar_schedule", "str.rebar_toggle", "str.rebar_delete", "str.analytical"] {
            assert_eq!(group_of_id(id), rebar, "{id}");
        }
        let mut count: std::collections::BTreeMap<String, usize> = Default::default();
        for c in &on_struct {
            *count.entry(group_name(c).to_string()).or_default() += 1;
        }
        for (g, n) in &count {
            assert!(*n >= 2, "struct group {g} holds a single command");
        }
        for lang in [Lang::En, Lang::Ru] {
            let cat = Catalog::new(lang);
            for g in count.keys() {
                let key = format!("rgroup.{g}");
                assert_ne!(cat.t(&key), key, "{lang:?}: {key}");
            }
        }
    }

    #[test]
    fn structure_tab_labels_every_button_at_default_width() {
        for lang in [Lang::En, Lang::Ru] {
            let cat = Catalog::new(lang);
            let mut checked = 0;
            each_layout(lang, &mut |tab, w, draws, ins, lay| {
                if tab != "struct" || w < 1600.0 {
                    return;
                }
                assert_eq!(lay.overflow_from, ins.len(), "{lang:?} @{w}");
                for (go, gd) in lay.groups.iter().zip(draws) {
                    assert!(go.stage <= Stage::Full, "{lang:?} @{w}: {} {:?}", gd.title, go.stage);
                    for p in &go.items {
                        let e = &gd.entries[p.item];
                        assert_ne!(p.size, Size::Small, "{lang:?} @{w}: {} has no label", e.label);
                        assert!(!e.label.trim().is_empty(), "{lang:?} @{w}: {}", e.cmd.id);
                        // the tooltip title is the full label whatever the button shows
                        let full = cat.t(&e.show.label_key());
                        assert_eq!(tip_text(&full, "", "", &[], None).title, full);
                        checked += 1;
                    }
                }
            });
            assert!(checked >= 10, "{lang:?}: {checked} buttons checked");
        }
    }

    #[test]
    fn narrow_windows_drop_small_button_labels_before_large_shrink() {
        for lang in [Lang::En, Lang::Ru] {
            each_layout(lang, &mut |tab, w, draws, _ins, lay| {
                for (go, gd) in lay.groups.iter().zip(draws) {
                    let tag = format!("{lang:?} {tab} @{w}: {}", gd.title);
                    for p in &go.items {
                        let e = &gd.entries[p.item];
                        // a small-sized command shows a label only at the widest stage
                        if e.size == Size::Small && p.size != Size::Small {
                            assert_eq!(go.stage, Stage::Full, "{tag}: {}", e.label);
                        }
                        // a large button never shrinks while a label is still being shown on a
                        // small-sized command of its own group
                        if go.stage > Stage::Bare {
                            assert!(
                                go.items.iter().all(|q| gd.entries[q.item].size != Size::Small
                                    || q.size == Size::Small),
                                "{tag}"
                            );
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn main_tabs_have_no_nameless_command_from_1440() {
        for lang in [Lang::En, Lang::Ru] {
            let mut checked = 0;
            each_layout(lang, &mut |tab, w, draws, ins, lay| {
                if w < 1440.0 || !matches!(tab, "arch" | "struct" | "systems") {
                    return;
                }
                let tag = format!("{lang:?} {tab} @{w}");
                assert_eq!(lay.overflow_from, ins.len(), "{tag}: overflow menu");
                for (go, gd) in lay.groups.iter().zip(draws) {
                    // a collapsed group is one drop-down that carries the group title
                    if go.collapsed_rect.is_some() {
                        assert!(!gd.title.trim().is_empty(), "{tag}: untitled drop-down");
                        continue;
                    }
                    for p in &go.items {
                        let e = &gd.entries[p.item];
                        assert_ne!(p.size, Size::Small, "{tag}: {} has no label", e.label);
                        checked += 1;
                    }
                }
                // collapsing keeps every command reachable: nothing is dropped
                let shown: usize = lay.groups.iter().map(|g| g.items.len()).sum();
                let held: usize = lay
                    .groups
                    .iter()
                    .zip(draws)
                    .map(|(g, d)| g.hidden(d.entries.len()).len())
                    .sum();
                let all: usize = draws.iter().map(|d| d.entries.len()).sum();
                assert_eq!(shown + held, all, "{tag}");
            });
            assert!(checked >= 30, "{lang:?}: {checked} buttons checked");
        }
    }

    #[test]
    fn low_use_groups_are_full_or_one_labelled_drop_down() {
        let widths = [1024.0, 1280.0, 1366.0, 1440.0, 1600.0, 1920.0, 2560.0];
        for (lang, min) in [Lang::En, Lang::Ru].into_iter().flat_map(|l| LOOKS.map(|min| (l, min))) {
            let m = metrics_in(lang);
            let mut seen_low = 0;
            each_layout_from(min, lang, &widths, &mut |tab, w, draws, ins, lay| {
                let tag = format!("{lang:?} {tab} @{w} from {min:?}");
                // a group in use that is still folded and would fit without the rare one, with
                // the few points over which the band is left alone
                let free = free_w(w, lay, ins.len(), &m);
                let waits = |room: f32| {
                    lay.groups.iter().zip(ins).any(|(g, i)| {
                        !i.low_use && g.items.len() < i.items.len() && rl::next_form(i, g, min, &m) <= g.w + free + room
                    })
                };
                for (i, (g, gi)) in lay.groups.iter().zip(ins).enumerate() {
                    if !gi.low_use {
                        continue;
                    }
                    seen_low += 1;
                    assert!(
                        (g.stage == min || g.stage == Stage::Collapsed) && g.more.is_none(),
                        "{tag}: {} at {:?}",
                        draws[i].title,
                        g.stage
                    );
                    let gain = g.w - rl::group_at(gi, Stage::Collapsed, &m).0;
                    // from 1280 px on a wider band keeps a small group it has opened
                    // (a_wider_window_keeps_the_most_used_buttons_and_the_small_groups)
                    let daily = gi.items.iter().filter(|it| it.daily.is_some()).count();
                    let kept = w >= 1280.0 && gi.items.len() < daily.max(1) + rl::MORE_MIN;
                    if g.stage == min && gain > 0.0 && !kept {
                        assert!(!waits(gain - 8.0), "{tag}: {} open before a group in use", draws[i].title);
                    }
                }
            });
            assert!(seen_low >= 6, "{lang:?}: {seen_low} low-use group views");
        }
    }

    #[test]
    fn site_and_generic_model_are_low_use_and_collapse_first() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let r = Ribbon::default();
        let cmds = r.tab_commands(&reg);
        let m = rl::Metrics::default();
        let tw = |s: &str, _t: bool| s.chars().count() as f32 * 6.0;
        let (draws, ins) = build_groups(&cmds, &reg, &cat, &r.split, &tw, &m);
        for g in ["site", "gmodel"] {
            let i = draws
                .iter()
                .position(|d| d.entries.iter().any(|e| group_name(e.cmd) == g))
                .unwrap_or_else(|| panic!("group {g} missing on the default tab"));
            assert!(ins[i].low_use, "{g} is not low-use");
        }
        let order = rl::shrink_order(&ins);
        let low: Vec<usize> = (0..ins.len()).filter(|&i| ins[i].low_use).collect();
        assert!(!low.is_empty());
        // the marked groups are the first to give up width
        for (n, &i) in order.iter().take(low.len()).enumerate() {
            assert!(ins[i].low_use, "shrink order position {n} is group {i}");
        }
    }

    #[test]
    fn surface_and_lattice_tools_are_low_use_groups() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let m = rl::Metrics::default();
        let tw = |s: &str, _t: bool| s.chars().count() as f32 * 6.0;
        for (tab, g, ids) in [
            (
                "mass",
                "mass_free",
                &[
                    "mass.freeform",
                    "mass.panelize",
                    "mass.surface_shell",
                    "mass.thicken",
                    "mass.timeline_family",
                ][..],
            ),
            ("struct", "str_space", &["str.truss", "str.gridshell"][..]),
        ] {
            let r = Ribbon {
                tab: tab.into(),
                ..Default::default()
            };
            let cmds = r.tab_commands(&reg);
            let (draws, ins) = build_groups(&cmds, &reg, &cat, &r.split, &tw, &m);
            let i = draws
                .iter()
                .position(|d| d.entries.iter().any(|e| group_name(e.cmd) == g))
                .unwrap_or_else(|| panic!("group {g} missing on {tab}"));
            let got: Vec<&str> = draws[i].entries.iter().map(|e| e.cmd.id.as_str()).collect();
            for id in ids {
                assert!(got.contains(id), "{tab}: {id} not in {g}: {got:?}");
            }
            assert!(ins[i].low_use, "{g} is not low-use");
            // the group gives up width before every other group of its tab
            assert_eq!(rl::shrink_order(&ins).first(), Some(&i), "{tab}");
        }
    }

    #[test]
    fn a_lone_command_does_not_repeat_its_group_title() {
        let reg = Registry::builtin();
        let tw = |s: &str, _t: bool| s.chars().count() as f32 * 6.0;
        let m = rl::Metrics::default();
        for lang in [Lang::En, Lang::Ru] {
            let cat = Catalog::new(lang);
            for tab in reg.tabs() {
                let r = Ribbon { tab, ..Default::default() };
                let cmds = r.tab_commands(&reg);
                let (draws, ins) = build_groups(&cmds, &reg, &cat, &r.split, &tw, &m);
                for (d, i) in draws.iter().zip(&ins) {
                    if d.title_hidden {
                        assert_eq!(d.entries.len(), 1, "{lang:?}: {}", d.title);
                        assert_eq!(i.title_w, 0.0, "{lang:?}: {}", d.title);
                    } else if d.entries.len() == 1 && d.launcher.is_none() {
                        let full = cat.t(&d.entries[0].show.label_key());
                        assert_ne!(
                            full.trim().to_lowercase(),
                            d.title.trim().to_lowercase(),
                            "{lang:?}: {}",
                            d.title
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn wide_windows_keep_the_main_tools_large() {
        each_layout(Lang::En, &mut |tab, w, draws, _ins, lay| {
            if w < 1920.0 || tab != "arch" {
                return;
            }
            // panels named by goal: the building tools lead the tab, floors and roofs follow
            for (gi_want, ids) in [
                (0, &["arch.wall", "arch.door", "arch.window"][..]),
                (1, &["arch.floor", "arch.roof"][..]),
            ] {
                let gi = draws
                    .iter()
                    .position(|d| d.entries.iter().any(|e| e.cmd.id == ids[0]))
                    .expect("tool on the tab");
                assert_eq!(gi, gi_want, "{} in group {gi}", ids[0]);
                let g = &lay.groups[gi];
                // a group may give its secondary tools up (Hero), never its main ones
                assert!(g.stage <= Stage::Hero, "arch @{w}: {:?}", g.stage);
                for id in ids {
                    let p = g
                        .items
                        .iter()
                        .find(|p| draws[gi].entries[p.item].cmd.id == *id)
                        .unwrap_or_else(|| panic!("{id} not in group {gi}"));
                    assert_eq!(p.size, Size::Large, "{id} @{w}");
                }
            }
        });
    }

    /// Ribbon R: Architecture panels are named by the user's goal, titles under the band; at
    /// 1920, 1366 and 1280 in en, de, ru and ar nothing is cut, nothing spills into the
    /// overflow menu, and the walls panel is the last to fold.
    #[test]
    fn architecture_goal_panels_fit_1920_1366_1280_in_four_languages() {
        let want = ["walls", "build", "circ", "rooms", "furnish", "datum"];
        for lang in [Lang::En, Lang::De, Lang::Ru, Lang::Ar] {
            let cat = Catalog::new(lang);
            for g in want {
                let key = format!("rgroup.{g}");
                assert_ne!(cat.t_in(lang, &key), key, "{lang:?}: {key}");
            }
            each_layout(lang, &mut |tab, w, draws, ins, lay| {
                if tab != "arch" || ![1280.0, 1366.0, 1920.0].contains(&w) {
                    return;
                }
                let tag = format!("{lang:?} @{w}");
                assert_eq!(lay.overflow_from, ins.len(), "{tag}: overflow menu");
                let titles: Vec<&str> = draws.iter().map(|d| d.title.as_str()).collect();
                let mut at = 0;
                for g in want {
                    let t = cat.t_in(lang, &format!("rgroup.{g}"));
                    let i = titles.iter().position(|x| *x == t).unwrap_or_else(|| panic!("{tag}: {t}"));
                    assert!(i >= at, "{tag}: {t} out of order in {titles:?}");
                    at = i;
                }
                let walls = &lay.groups[0];
                assert!(walls.collapsed_rect.is_none(), "{tag}: walls panel folded");
                // at 1920 the four building panels stay open; the others fold to titled drop-downs
                if w >= 1920.0 {
                    for (go, gd) in lay.groups.iter().zip(draws) {
                        let goal = want[..4].iter().any(|g| cat.t_in(lang, &format!("rgroup.{g}")) == gd.title);
                        assert!(!goal || go.collapsed_rect.is_none(), "{tag}: {} folded", gd.title);
                    }
                }
                for (go, gd) in lay.groups.iter().zip(draws) {
                    for p in &go.items {
                        let e = &gd.entries[p.item];
                        assert_ne!(p.size, Size::Small, "{tag}: {} lost its caption", e.label);
                    }
                }
            });
        }
    }

    const OPENING_TOOLS: [&str; 3] = ["arch.wall", "arch.door", "arch.window"];

    /// Wall, door and window have a caret that lists the project's types; at 1366 in four
    /// languages the three large buttons keep their captions and the caret under them, side by
    /// side without touching.
    #[test]
    fn typed_split_buttons_fit_at_1366_in_four_languages() {
        for lang in [Lang::En, Lang::De, Lang::Ru, Lang::Ar] {
            each_layout(lang, &mut |tab, w, draws, _ins, lay| {
                if tab != "arch" || w != 1366.0 {
                    return;
                }
                let gi = draws.iter().position(|d| d.entries.iter().any(|e| e.cmd.id == "arch.wall")).unwrap();
                let g = &lay.groups[gi];
                let mut rects: Vec<(String, Rect)> = vec![];
                for p in &g.items {
                    let e = &draws[gi].entries[p.item];
                    if OPENING_TOOLS.contains(&e.cmd.id.as_str()) {
                        assert_eq!(p.size, Size::Large, "{lang:?} {}", e.cmd.id);
                        assert!(p.rect.width() >= e.wrap.w - 0.5, "{lang:?} {}: caption and caret need {}", e.cmd.id, e.wrap.w);
                    }
                    rects.push((e.cmd.id.clone(), p.rect));
                }
                for (i, (a, ra)) in rects.iter().enumerate() {
                    for (b, rb) in &rects[i + 1..] {
                        assert!(!ra.shrink(0.5).intersects(*rb), "{lang:?}: {a} overlaps {b}");
                    }
                }
            });
        }
        let reg = Registry::builtin();
        for id in TYPED {
            let c = reg.get(id).unwrap();
            assert!(Ribbon::default().split.is_split(&c.id, &c.variants), "{id} has a caret");
        }
    }

    /// The ribbon alone in a window, driven with the mouse and the keys.
    struct Rig {
        ctx: egui::Context,
        th: Theme,
        cat: Catalog,
        reg: Registry,
        icons: IconCache,
        r: Ribbon,
        size: Vec2,
        t: f64,
        nodes: Vec<(String, Rect)>,
        texts: Vec<String>,
    }

    impl Rig {
        fn new(lang: Lang, tab: &str, size: Vec2) -> Rig {
            let ctx = egui::Context::default();
            let _ = crate::theme::install_fonts(&ctx);
            ctx.enable_accesskit();
            let _ = ctx.run(egui::RawInput::default(), |_| {});
            Rig {
                ctx,
                th: Theme::new(crate::Mode::Light, crate::Density::Compact),
                cat: Catalog::new(lang),
                reg: Registry::builtin(),
                icons: IconCache::default(),
                r: Ribbon { tab: tab.into(), rtl: lang.is_rtl(), ..Default::default() },
                size,
                t: 0.0,
                nodes: vec![],
                texts: vec![],
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Option<String> {
            fn texts(s: &egui::Shape, out: &mut Vec<String>) {
                match s {
                    egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, out)),
                    egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                    _ => {}
                }
            }
            self.t += 0.3;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.t),
                events,
                ..Default::default()
            };
            let Rig { ctx, th, cat, reg, icons, r, .. } = self;
            let mut picked = None;
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    picked = r.show(ui, th, cat, reg, icons, None).or(picked.take());
                });
            });
            self.texts.clear();
            out.shapes.iter().for_each(|s| texts(&s.shape, &mut self.texts));
            let nodes = out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
            self.nodes = nodes
                .iter()
                .filter_map(|(_, n)| Some((n.label()?.to_string(), n.bounds()?)))
                .map(|(l, b)| (l, Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))))
                .collect();
            picked
        }

        fn rest(&mut self) {
            for _ in 0..4 {
                self.frame(vec![]);
            }
        }

        fn click(&mut self, at: Pos2) -> Option<String> {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![press(true)]);
            let picked = self.frame(vec![press(false)]);
            self.rest();
            picked
        }

        /// What a greyed control said since the last call.
        fn said(&self) -> Option<String> {
            use crate::widgets::field::{take_refusal, Why};
            take_refusal(&self.ctx).map(|r| match r.why {
                Why::Text(t) => t,
                w => panic!("{w:?}"),
            })
        }

        fn rect(&self, id: &str) -> Rect {
            button_rect(&self.ctx, id).unwrap_or_else(|| panic!("{id} is not drawn"))
        }
    }

    /// A greyed command gives its reason to a press wherever it stands: on the band, in the menu
    /// of an arrow, in the one-line ribbon and under a key tip. Nothing runs.
    #[test]
    fn a_greyed_command_says_why_when_pressed() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            let mut g = Rig::new(lang, "arch", vec2(1920.0, 900.0));
            let why = g.cat.t("ribbon.soon_tip");
            for id in ["arch.door", "arch.wall_room"] {
                g.r.blocked.insert(id.into(), why.clone());
            }
            g.rest();
            let b = g.rect("arch.door");
            let at = pos2(b.center().x, b.top() + 8.0);
            let shown = crate::rtl::display(&why).into_owned();
            g.frame(vec![egui::Event::PointerMoved(at)]);
            g.rest();
            assert!(g.texts.contains(&shown), "{lang:?}: {shown:?} is not in the tooltip: {:?}", g.texts);
            assert_eq!(g.said(), None, "{lang:?}: hover alone says nothing");
            // the press puts the tooltip away; the window says the reason in its message instead
            assert_eq!(g.click(at), None, "{lang:?}: a greyed tool runs");
            assert_eq!(g.said().as_ref(), Some(&why), "{lang:?}: button");
            assert!(!g.texts.contains(&shown), "{lang:?}: the tooltip covers the band after a press");

            let arrow = g.rect("arch.wall_room").center();
            g.click(arrow);
            let row = g.rect("arch.wall_room#row").center();
            assert_eq!(g.click(row), None, "{lang:?}: a greyed row runs");
            assert_eq!(g.said().as_ref(), Some(&why), "{lang:?}: row of the menu");

            g.r.collapsed = true;
            g.frame(vec![egui::Event::PointerGone]);
            g.rest();
            let pin = g.rect("arch.door#pin");
            assert_eq!(g.click(pin.left_center() + vec2(8.0, 0.0)), None, "{lang:?}: a greyed pin runs");
            assert_eq!(g.said().as_ref(), Some(&why), "{lang:?}: one-line ribbon");
        }
        let mut g = Rig::new(Lang::En, "arch", vec2(1920.0, 900.0));
        g.r.blocked.insert("arch.wall".into(), "why".into());
        g.rest();
        g.r.tips.level = TipLevel::Commands;
        for key in [egui::Key::W, egui::Key::A] {
            let picked = g.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]);
            assert_eq!(picked, None);
        }
        assert_eq!(g.said().as_deref(), Some("why"), "key tip");
    }

    fn typed_key(key: egui::Key, place: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: Some(place), pressed: true, repeat: false, modifiers: Default::default() }
    }

    /// A key tip is the letter printed on the key: on a keyboard with A and Q or Y and Z swapped
    /// too. Where the layout has no Latin letter on a key, its place counts.
    #[test]
    fn key_tips_follow_the_letters_printed_on_the_keys() {
        use egui::Key;
        for keys in [
            [(Key::W, Key::W), (Key::A, Key::A)],
            [(Key::W, Key::Z), (Key::A, Key::Q)],
            [(Key::Quote, Key::W), (Key::A, Key::A)],
        ] {
            let mut g = Rig::new(Lang::En, "arch", vec2(1920.0, 900.0));
            g.rest();
            g.r.tips.level = TipLevel::Commands;
            let picked: Vec<Option<String>> = keys.iter().map(|(k, at)| g.frame(vec![typed_key(*k, *at)])).collect();
            assert_eq!(picked[1].as_deref(), Some("arch.wall"), "{keys:?}");
        }
    }

    /// The arrow of a split button is a target for a finger in the touch density, and it stays
    /// beside the tool: the rest of the button still runs it.
    #[test]
    fn the_small_arrows_fit_a_finger_in_the_touch_density() {
        let m = rl::Metrics::for_theme(&Theme::new(crate::Mode::Light, crate::Density::Touch));
        for rtl in [false, true] {
            for (size, w, h) in [(Size::Large, 72.0, m.band_h), (Size::Medium, 120.0, m.row_h)] {
                let r = Rect::from_min_size(pos2(10.0, 4.0), vec2(w, h));
                let arrow = large_caret(r, 0.0, false, rtl);
                let (_, flat) = parts(size, r, true, rtl, arrow, false);
                let (main, caret) = parts(size, r, true, rtl, arrow, true);
                let (flat, caret) = (flat.unwrap(), caret.unwrap());
                assert!(caret.width() >= 24.0 && caret.height() >= 32.0, "{rtl} {w}: {caret:?}");
                assert!(r.contains_rect(caret) && caret.contains_rect(flat), "{rtl} {w}: {caret:?} {flat:?}");
                assert!(main.contains(r.center_top() + vec2(0.0, 6.0)) && !caret.contains(r.center_top() + vec2(0.0, 6.0)));
            }
        }
    }

    /// By keyboard alone a narrow band is as open as a wide one: each list it folds commands into
    /// has letters, and they open it.
    #[test]
    fn the_lists_of_a_narrow_band_open_by_their_letters() {
        for lang in [Lang::En, Lang::Ar] {
            let mut g = Rig::new(lang, "arch", vec2(360.0, 900.0));
            g.rest();
            let m = rl::Metrics::default();
            let tw = |s: &str, _t: bool| s.chars().count() as f32 * 6.0;
            let cmds = g.r.tab_commands(&g.reg);
            let (draws, _) = build_groups(&cmds, &g.reg, &g.cat, &g.r.split, &tw, &m);
            let tip = command_tips(&draws).into_iter().find(|t| t.0 == list_tip(END_LIST)).expect("letters of the end menu").1;
            let rows = |g: &Rig| g.reg.all().iter().filter(|c| button_rect(&g.ctx, &format!("{}#row", c.id)).is_some()).count();
            assert_eq!(rows(&g), 0);
            g.r.tips.level = TipLevel::Commands;
            g.frame(vec![]);
            assert!(g.texts.iter().any(|t| *t == tip), "{lang:?}: {tip} is not shown");
            for c in tip.chars() {
                let k = egui::Key::from_name(&c.to_string()).expect("a key");
                assert_eq!(g.frame(vec![typed_key(k, k)]), None);
            }
            g.rest();
            assert!(rows(&g) > 0, "{lang:?}: the list stays closed");
            assert_eq!(g.r.tips.level, TipLevel::Off);
        }
    }

    /// The corner arrow of a group does the same, and gives its reason to the pointer first.
    #[test]
    fn a_greyed_group_arrow_says_why_when_pressed() {
        let mut g = Rig::new(Lang::En, "arch", vec2(5200.0, 900.0));
        let drawn = |g: &Rig| {
            let corner = g.reg.all().iter().filter(|c| c.launcher && c.tab.as_deref() == Some("arch"));
            corner.filter_map(|c| Some((c.id.clone(), button_rect(&g.ctx, &c.id)?))).find(|(_, r)| r.width() < 24.0)
        };
        g.rest();
        let (id, r) = drawn(&g).expect("a group with a corner arrow");
        assert_eq!(g.click(r.center()).as_deref(), Some(id.as_str()), "the arrow runs its command");
        g.frame(vec![egui::Event::PointerGone]);
        g.r.blocked.insert(id.clone(), "why".into());
        // two moves: the first after the pointer was gone counts as no movement
        g.frame(vec![egui::Event::PointerMoved(r.center() - vec2(1.0, 1.0))]);
        g.frame(vec![egui::Event::PointerMoved(r.center())]);
        g.rest();
        assert!(g.texts.iter().any(|t| t == "why"), "{id}: {:?}", g.texts);
        assert_eq!(g.click(r.center()), None, "{id}: a greyed arrow runs");
        assert_eq!(g.said().as_deref(), Some("why"), "{id}");
    }

    /// The one-line ribbon shows the variant it runs.
    #[test]
    fn a_pin_shows_the_variant_it_runs() {
        let mut g = Rig::new(Lang::En, "arch", vec2(1920.0, 900.0));
        let vars = g.reg.get("arch.wall").unwrap().variants.clone();
        assert!(g.r.split.choose("arch.wall", "arch.wall_room", &vars, false));
        g.r.collapsed = true;
        g.rest();
        let name = g.cat.t("cmd.arch.wall_room");
        let pin = g.rect("arch.wall#pin");
        assert!(g.nodes.iter().any(|(l, r)| *l == name && r.center().distance(pin.center()) < 2.0), "{:?}", g.nodes);
        let at = pin.left_center() + vec2(8.0, 0.0);
        assert_eq!(g.click(at).as_deref(), Some("arch.wall_room"));
    }

    /// Two groups with one title in a language stay two lists: a click opens only its own.
    #[test]
    fn groups_with_the_same_title_open_apart() {
        let own = |g: &Rig, group: &str| -> Vec<String> {
            let cmds = g.reg.on_tab("struct");
            cmds.into_iter().filter(|c| group_name(c) == group && !c.launcher).map(|c| c.id.clone()).collect()
        };
        for lang in [Lang::Ar, Lang::Hu] {
            let mut tried = 0;
            for w in (400..1300).step_by(50) {
                let mut g = Rig::new(lang, "struct", vec2(w as f32, 900.0));
                assert_eq!(g.cat.t("rgroup.grids"), g.cat.t("rgroup.str_space"), "{lang:?}: other titles, choose another pair");
                g.rest();
                let (a, b) = (own(&g, "grids"), own(&g, "str_space"));
                // one rect for every command of a group: the group is folded into its drop-down
                let list = |g: &Rig, ids: &[String]| {
                    let r: Vec<Option<Rect>> = ids.iter().map(|i| button_rect(&g.ctx, i)).collect();
                    r[0].filter(|_| r.len() > 1 && r.iter().all(|x| *x == r[0]))
                };
                let (Some(at), Some(_)) = (list(&g, &a), list(&g, &b)) else { continue };
                tried += 1;
                g.click(at.center());
                let open = |g: &Rig, ids: &[String]| ids.iter().any(|i| button_rect(&g.ctx, &format!("{i}#row")).is_some());
                assert!(open(&g, &a), "{lang:?} {w}: the list of the group stays shut");
                assert!(!open(&g, &b), "{lang:?} {w}: the list of the other group opens with it");
            }
            assert!(tried > 0, "{lang:?}: the two groups are folded at no width");
        }
    }

    /// The longest list of a narrow, low window stays between its sides.
    #[test]
    fn a_long_menu_fits_a_narrow_window() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            let mut g = Rig::new(lang, "arch", vec2(360.0, 480.0));
            g.rest();
            let more = format!("{} \u{b7}", g.cat.t("ribbon.overflow"));
            let at = g.nodes.iter().find(|(l, _)| l.starts_with(&more)).map(|n| n.1.center());
            g.click(at.unwrap_or_else(|| g.rect("arch.roof").center()));
            let rows: Vec<Rect> =
                g.reg.all().iter().filter_map(|c| button_rect(&g.ctx, &format!("{}#row", c.id))).collect();
            assert!(rows.len() > 8, "{lang:?}: {} rows", rows.len());
            for r in rows {
                assert!(r.left() >= 0.0 && r.right() <= g.size.x, "{lang:?}: a row at {r:?}");
            }
        }
    }

    /// A button that runs another command names the keys of that command, in the tooltip and in
    /// the menus alike.
    #[test]
    fn every_command_names_the_keys_that_reach_it() {
        let reg = Registry::builtin();
        for c in reg.all() {
            let keys = keys_of(&reg, c);
            let runs = reg.get(reg.resolve(&c.id)).unwrap_or(c);
            for k in c.mnemonic.iter().chain(if c.shortcuts.is_empty() { &runs.shortcuts } else { &c.shortcuts }) {
                assert!(keys.contains(k), "{}: {k} is not among {keys:?}", c.id);
            }
        }
        let r = Ribbon::default();
        let cat = Catalog::new(Lang::En);
        for c in reg.all().iter().filter(|c| !keys_of(&reg, c).is_empty()) {
            assert!(!r.rows_of(&cat, &reg, c, None)[0].keys.is_empty(), "{}: its row shows no keys", c.id);
        }
    }

    /// The caret menu of a typed command lists its types with a thumbnail; a pick returns the
    /// command and the type.
    #[test]
    fn typed_caret_menu_shows_thumbnails_and_returns_the_pick() {
        use std::sync::Arc;
        let ctx = egui::Context::default();
        let _ = crate::theme::install_fonts(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let th = Theme::new(crate::Mode::Light, crate::Density::Comfortable);
        let mut icons = IconCache::default();
        let mut r = Ribbon::default();
        r.types.insert(
            "arch.door".into(),
            vec![TypeChoice {
                id: 7,
                name: "Door Single: 900 x 2100".into(),
                detail: "900 x 2100".into(),
                look: Look::Thumb { key: "test.door7".into(), px: 8, rgba: Arc::new(vec![200; 8 * 8 * 4]) },
                current: false,
            }],
        );
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0));
        let mut frame = |ctx: &egui::Context, r: &mut Ribbon, events: Vec<egui::Event>| {
            let mut picked = None;
            ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    picked = r.show(ui, &th, &cat, &reg, &mut icons, None).or(picked.take());
                });
            });
            picked
        };
        let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for _ in 0..3 {
            frame(&ctx, &mut r, vec![]);
        }
        let b = button_rect(&ctx, "arch.door").expect("door button");
        let at = pos2(b.center().x, b.top() + k::LABEL_TOP + 1.5 * k::LINE_H);
        frame(&ctx, &mut r, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut r, vec![button(at, true)]);
        frame(&ctx, &mut r, vec![button(at, false)]);
        for _ in 0..4 {
            frame(&ctx, &mut r, vec![]);
        }
        assert_eq!(r.want_types.as_deref(), Some("arch.door"), "the door caret menu is open");
        let row = button_rect(&ctx, "arch.door#type7").expect("the door type row is drawn");
        let cache = ctx.data(|d| d.get_temp::<HashMap<String, egui::TextureHandle>>(egui::Id::new("ribbon.type.thumbs")));
        assert!(cache.is_some_and(|c| c.contains_key("test.door7")), "the door thumbnail is a texture");
        let at = row.center();
        frame(&ctx, &mut r, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut r, vec![button(at, true)]);
        let picked = frame(&ctx, &mut r, vec![button(at, false)]);
        assert_eq!(r.picked_type, Some(("arch.door".to_string(), 7)));
        assert_eq!(picked.as_deref(), Some("arch.door"));
    }

    /// "Where is..." rings the button a command stands on or behind: also in the narrowest band
    /// each command of the tab names one.
    #[test]
    fn a_narrow_band_still_says_where_each_command_is() {
        let mut to_the_end = 0;
        for tab in ["arch", "struct", "view", "annotate"] {
            let seen = |w: f32, end: bool| -> std::collections::BTreeSet<String> {
                let mut g = Rig::new(Lang::De, tab, vec2(w, 900.0));
                g.rest();
                let at = |id: &str| button_rect(&g.ctx, id).is_some() || end && button_rect(&g.ctx, &format!("{id}#end")).is_some();
                g.reg.on_tab(tab).into_iter().filter(|c| at(&c.id)).map(|c| c.id.clone()).collect()
            };
            let (wide, narrow) = (seen(4000.0, false), seen(360.0, true));
            assert!(wide.len() > 5, "{tab}: {wide:?}");
            to_the_end += wide.len() - seen(360.0, false).intersection(&wide).count();
            assert!(wide.is_subset(&narrow), "{tab}: {:?}", wide.difference(&narrow).collect::<Vec<_>>());
        }
        assert!(to_the_end > 0, "no command went to the end menu");
    }

    /// A tool folded into the list of its group, into "More" or into the menu at the end of the
    /// band has its list of types there: the arrow of its row opens it, a pick starts the tool.
    #[test]
    fn a_folded_tool_lists_its_types_too() {
        let row = TypeChoice { id: 5, name: "one".into(), detail: String::new(), look: Look::Text, current: false };
        let mut folded = std::collections::BTreeSet::new();
        for lang in [Lang::En, Lang::Ar] {
            for (tab, w) in [("arch", 360.0), ("struct", 360.0), ("systems", 360.0), ("arch", 1100.0), ("systems", 1100.0)] {
                let mut g = Rig::new(lang, tab, vec2(w, 900.0));
                for id in TYPED {
                    g.r.types.insert(id.to_string(), vec![row.clone()]);
                }
                let more = format!("{} \u{b7}", g.cat.t("ribbon.overflow"));
                let own: Vec<String> = g.reg.on_tab(tab).into_iter().map(|c| c.id.clone()).collect();
                for id in own.into_iter().filter(|id| TYPED.contains(&id.as_str())) {
                    egui::Popup::close_all(&g.ctx);
                    g.rest();
                    let end = g.nodes.iter().find(|(l, _)| l.starts_with(&more)).map(|n| n.1);
                    let Some(b) = button_rect(&g.ctx, &id).or(end) else { continue };
                    g.click(b.center_top() + vec2(0.0, 6.0));
                    g.rest();
                    if button_rect(&g.ctx, &format!("{id}#row")).is_none() {
                        continue;
                    }
                    let open = button_rect(&g.ctx, &format!("{id}#types")).unwrap_or_else(|| panic!("{lang:?} {tab} {w}: {id} has no types"));
                    assert_eq!(g.click(open.center()), None, "{id}: the arrow starts the tool");
                    g.rest();
                    assert_eq!(g.r.want_types.as_deref(), Some(id.as_str()));
                    // and back to the commands
                    g.click(g.rect(&format!("{id}#back")).center());
                    g.rest();
                    g.click(g.rect(&format!("{id}#types")).center());
                    g.rest();
                    let at = g.rect(&format!("{id}#type5")).center();
                    assert_eq!(g.click(at).as_deref(), Some(id.as_str()));
                    assert_eq!(g.r.picked_type.take(), Some((id.clone(), 5)));
                    g.rest();
                    assert!(button_rect(&g.ctx, &format!("{id}#type5")).is_none(), "{id}: the list stays after the pick");
                    folded.insert(id);
                }
            }
        }
        assert!(folded.len() >= 12, "only {folded:?} are folded");
    }

    /// The rows that load a type and start a new one are told to the host and start no tool; a
    /// type with a section is drawn by its outline.
    #[test]
    fn load_and_new_rows_do_not_start_the_tool() {
        let row = |id, look| TypeChoice { id, name: format!("row {id}"), detail: String::new(), look, current: false };
        let square = vec![(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)];
        for (id, starts) in [(LOAD_ROW, false), (NEW_ROW, false), (5, true)] {
            let mut g = Rig::new(Lang::En, "arch", vec2(1366.0, 768.0));
            let rows = vec![row(5, Look::Outline(vec![square.clone()])), row(LOAD_ROW, Look::Text), row(NEW_ROW, Look::Text)];
            g.r.types.insert("arch.floor".into(), rows);
            g.rest();
            let b = button_rect(&g.ctx, "arch.floor").expect("the floor button");
            g.click(pos2(b.center().x, b.top() + k::LABEL_TOP + 1.5 * k::LINE_H));
            let at = button_rect(&g.ctx, &format!("arch.floor#type{id}")).expect("the row is drawn").center();
            let picked = g.click(at);
            assert_eq!(g.r.picked_type, Some(("arch.floor".to_string(), id)));
            assert_eq!(picked.as_deref(), starts.then_some("arch.floor"), "row {id}");
        }
    }

    /// Only families are named `Family: Type`: a colon in the name of a type is no heading. Of a
    /// long list only the rows in sight are drawn.
    #[test]
    fn a_colon_heads_families_only_and_hidden_rows_are_not_drawn() {
        let row = |id, name: String| TypeChoice { id, name, detail: String::new(), look: Look::Text, current: false };
        for families in [false, true] {
            let mut g = Rig::new(Lang::En, "arch", vec2(1366.0, 768.0));
            let mut rows: Vec<_> = (1..=2000).map(|i| row(i, format!("Deck: {i} mm"))).collect();
            rows.extend(families.then(|| row(LIBRARY_ROW, "Whole library".into())));
            g.r.types.insert("arch.floor".into(), rows);
            g.rest();
            let b = button_rect(&g.ctx, "arch.floor").expect("the floor button");
            g.click(pos2(b.center().x, b.top() + k::LABEL_TOP + 1.5 * k::LINE_H));
            g.rest();
            assert_eq!(g.texts.iter().any(|t| t == "Deck"), families, "a heading");
            let drawn = g.texts.iter().filter(|t| t.starts_with("Deck: ")).count();
            assert!((3..60).contains(&drawn), "{drawn} rows drawn");
        }
    }

    /// An outline keeps its proportions inside the preview.
    #[test]
    fn an_outline_fits_the_preview_with_one_scale() {
        let ctx = egui::Context::default();
        let th = Theme::new(crate::Mode::Light, crate::Density::Comfortable);
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(SWATCH_W, SWATCH_H));
        let out = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                paint_outline(ui.painter(), &th, r, &[vec![(0.0, 0.0), (0.2, 0.0), (0.2, 0.4), (0.0, 0.4)]]);
                paint_outline(ui.painter(), &th, r, &[vec![], vec![(1.0, 1.0)]]);
            });
        });
        let paths: Vec<Rect> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Path(p) => Some(Rect::from_points(&p.points)),
                _ => None,
            })
            .collect();
        assert_eq!(paths.len(), 1, "nothing to draw draws nothing");
        assert!(r.contains_rect(paths[0]), "{:?}", paths[0]);
        assert!((paths[0].height() / paths[0].width() - 2.0).abs() < 0.01, "{:?}", paths[0]);
    }

    /// Wall swatch: bands in proportion to the layer thicknesses, in the given colours.
    #[test]
    fn wall_swatch_draws_layer_bands_in_proportion() {
        fn walk(s: &egui::Shape, out: &mut Vec<(Color32, f32)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|x| walk(x, out)),
                egui::Shape::Rect(r) => out.push((r.fill, r.rect.width())),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let th = Theme::new(crate::Mode::Light, crate::Density::Comfortable);
        let (c1, c2) = (Color32::from_rgb(11, 22, 33), Color32::from_rgb(44, 55, 66));
        let out = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(SWATCH_W, SWATCH_H));
                paint_swatch(ui.painter(), &th, r, &[(c1, 1.0), (c2, 3.0)]);
            });
        });
        let mut bands: Vec<(Color32, f32)> = vec![];
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut bands));
        let w1 = bands.iter().find(|b| b.0 == c1).expect("first layer").1;
        let w2 = bands.iter().find(|b| b.0 == c2).expect("second layer").1;
        assert!((w2 / w1 - 3.0).abs() < 0.01, "{w1} {w2}");
    }

    /// Hover card of the main tools: the command's name, its one-line description and its keys,
    /// from the catalog texts, in English, German and Russian.
    #[test]
    fn hover_card_shows_title_description_and_keys() {
        fn texts(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|x| texts(x, out)),
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let reg = Registry::builtin();
        let th = Theme::new(crate::Mode::Light, crate::Density::Comfortable);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 768.0));
        for lang in [Lang::En, Lang::De, Lang::Ru] {
            let cat = Catalog::new(lang);
            for id in OPENING_TOOLS {
                let c = reg.get(id).unwrap();
                let title = cat.t(&c.label_key());
                let dk = format!("{}.desc", c.label_key());
                let desc = cat.t(&dk);
                let keys = c.mnemonic.clone().expect("a mnemonic");
                assert_ne!(desc, dk, "{lang:?} {id}: no description");
                assert_ne!(desc, title, "{lang:?} {id}: the description repeats the title");
                let ctx = egui::Context::default();
                let _ = crate::theme::install_fonts(&ctx);
                let _ = ctx.run(egui::RawInput::default(), |_| {});
                let mut r = Ribbon::default();
                let mut icons = IconCache::default();
                let mut frame = |t: f64, events: Vec<egui::Event>| {
                    ctx.run(
                        egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                r.show(ui, &th, &cat, &reg, &mut icons, None);
                            });
                        },
                    )
                };
                for i in 0..3 {
                    frame(f64::from(i) * 0.1, vec![]);
                }
                let b = button_rect(&ctx, id).expect("button");
                let at = pos2(b.center().x, b.top() + 8.0);
                frame(0.4, vec![egui::Event::PointerMoved(at)]);
                let mut all = vec![];
                for i in 0..8 {
                    let out = frame(0.5 + f64::from(i) * 0.3, vec![]);
                    all.clear();
                    out.shapes.iter().for_each(|s| texts(&s.shape, &mut all));
                }
                let has = |needle: &str| all.iter().any(|t| t.contains(needle));
                assert!(has(&title), "{lang:?} {id}: title {title:?} in {all:?}");
                assert!(has(&desc), "{lang:?} {id}: description in {all:?}");
                assert!(has(&keys), "{lang:?} {id}: keys {keys:?} in {all:?}");
            }
        }
    }

    /// What stands on the band, by use: beyond the main tool of its group no rarer command is a
    /// button, and none is large, where folding it would give a more used group its next button.
    #[test]
    fn a_rarer_group_never_takes_the_room_of_a_more_used_one() {
        let (mut bad, mut table, mut pairs) = (vec![], vec![], 0);
        // the groups stand in the same order in every language: the list names them in English
        let mut names: HashMap<String, Vec<String>> = HashMap::new();
        each_layout_at(Lang::En, &[1366.0], &mut |tab, _, draws, _, _| {
            names.insert(tab.into(), draws.iter().map(|d| d.title.clone()).collect());
        });
        for lang in Lang::ALL.iter().copied() {
            let m = metrics_in(lang);
            each_layout_at(lang, &[1024.0, 1280.0, 1366.0, 1600.0, 1920.0], &mut |tab, w, draws, ins, lay| {
                let free = free_w(w, lay, ins.len(), &m);
                let part = |i: usize| {
                    let g = &lay.groups[i];
                    format!("{} p{} {:?} {}/{}", draws[i].title, ins[i].priority(), g.stage, g.items.len(), ins[i].items.len())
                };
                let row = (0..lay.groups.len()).map(part).collect::<Vec<_>>().join(" | ");
                if lang == Lang::En {
                    table.push(format!("{tab} @{w}: {row}"));
                }
                let order: Vec<usize> = rl::shrink_order(ins).into_iter().filter(|i| *i < lay.groups.len()).collect();
                for (at, &b) in order.iter().enumerate() {
                    let (rare, go) = (&ins[b], &lay.groups[b]);
                    // the daily commands of all groups come first: only the others can give way
                    let others = || go.items.iter().filter(|p| rare.items[p.item].daily.is_none());
                    let Some(least) = others().map(|p| (true, rare.items[p.item].priority)).max() else { continue };
                    // every group keeps its main tool, and a list of one row is none
                    let keep = rare.items.iter().filter(|it| it.daily.is_some()).count().max(1);
                    let folds = go.items.len() > keep && keep + rl::MORE_MIN <= rare.items.len();
                    let large = others().any(|p| p.size == Size::Large) && rare.allows(rl::Stage::NoLarge);
                    for &a in &order[at + 1..] {
                        let (used, more) = (&ins[a], &lay.groups[a]);
                        if used.low_use || used.priority() == rare.priority() {
                            continue;
                        }
                        pairs += 1;
                        let key = |i: usize| (used.items[i].daily.is_none(), used.items[i].priority);
                        let waits = more.hidden(used.items.len()).into_iter().map(key).min();
                        let shrunk = more.items.iter().any(|p| {
                            p.size < Size::Large && rl::effective(&used.items[p.item], rl::Stage::Full) == Size::Large
                        });
                        // by use over all groups: a rare command of the more used group may wait
                        if !waits.map_or(large && shrunk, |k| folds && k < least) {
                            continue;
                        }
                        // its large buttons give way as medium ones, its other buttons go into the list
                        let (stage, n) = if waits.is_none() { (rl::Stage::NoLarge, go.items.len().min(keep)) } else { (go.stage, keep) };
                        let folded = rl::lead_w(rare, stage, n, &m);
                        let shown = more.items.len();
                        let next = match (waits, shown) {
                            (None, _) => rl::next_form(used, more, rl::Stage::Full, &m),
                            (_, 0) => rl::lead_w(used, rl::Stage::Full, 1, &m),
                            _ => rl::lead_w(used, more.stage, shown + 1, &m),
                        };
                        let need = next - more.w;
                        // a window dragged by points keeps an arrangement up to 8 points longer
                        if need + 16.0 <= free + go.w - folded {
                            let case = format!("{lang:?} {tab} @{w}: {} before {}", names[tab][b], names[tab][a]);
                            bad.push((case, row.clone()));
                        }
                    }
                }
            });
        }
        println!("{}", table.join("\n"));
        assert!(pairs > 0, "no narrow band was looked at");
        let known = include_str!("../../tests/ribbon_order_known.txt");
        let known: Vec<&str> = known.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        let new: Vec<_> = bad.iter().filter(|(case, _)| !known.contains(&case.as_str())).collect();
        assert!(new.is_empty(), "{} groups in the wrong order: {new:#?}", new.len());
        let gone: Vec<_> = known.iter().filter(|k| !bad.iter().any(|(case, _)| case == *k)).collect();
        assert!(gone.is_empty(), "right by now, take these lines out of ribbon_order_known.txt: {gone:#?}");
    }

    #[test]
    fn narrow_windows_shrink_the_least_important_groups_first() {
        each_layout(Lang::En, &mut |tab, w, _draws, ins, lay| {
            let hero = rl::shrink_order(ins).last().copied();
            if let Some(h) = hero.filter(|&h| h < lay.groups.len()) {
                let hs = lay.groups[h].step;
                for (i, g) in lay.groups.iter().enumerate() {
                    if ins[i].priority() > ins[h].priority() {
                        assert!(
                            g.step >= hs,
                            "{tab} @{w}: group {i} at {:?} behind the hero group at {hs:?}",
                            g.step
                        );
                    }
                    let all = lay.groups.iter().zip(ins).map(|(g, i)| (i.priority(), i.low_use, g.step, g.stage, g.items.len()));
                    assert!(g.step >= g.stage, "{tab} @{w}: group {i} in {:?}", all.collect::<Vec<_>>());
                }
            }
        });
    }

    #[test]
    fn key_tips_unique_per_tab() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let m = rl::Metrics::default();
        let tw = |s: &str, _t: bool| s.chars().count() as f32 * 6.0;
        let tabs = reg.tabs();
        let tt = rl::assign_tips(
            1,
            &tabs.iter().map(|t| (None, t.as_str())).collect::<Vec<_>>(),
        );
        let uniq: HashSet<&String> = tt.iter().collect();
        assert_eq!(uniq.len(), tt.len(), "{tt:?}");
        for tab in &tabs {
            let r = Ribbon {
                tab: tab.clone(),
                ..Default::default()
            };
            let cmds = r.tab_commands(&reg);
            let (draws, _) = build_groups(&cmds, &reg, &cat, &r.split, &tw, &m);
            let tips = command_tips(&draws);
            let uniq: HashSet<&String> = tips.iter().map(|t| &t.1).collect();
            assert_eq!(uniq.len(), tips.len(), "{tab}");
            assert!(tips.iter().all(|t| t.1.len() == 2), "{tab}: {tips:?}");
            // mnemonics stay the tips where they are unique
            if let Some(t) = tips.iter().find(|t| t.0 == "arch.wall") {
                assert_eq!(t.1, "WA");
            }
        }
    }

    #[test]
    fn split_button_runs_the_remembered_variant() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        let m = rl::Metrics::default();
        let tw = |s: &str, _t: bool| s.chars().count() as f32 * 6.0;
        let mut r = Ribbon::default();
        let wall = reg.get("arch.wall").unwrap();
        assert!(r.split.choose("arch.wall", "arch.curtain_wall", &wall.variants, false));
        let cmds = r.tab_commands(&reg);
        let (draws, _) = build_groups(&cmds, &reg, &cat, &r.split, &tw, &m);
        let e = draws
            .iter()
            .flat_map(|g| &g.entries)
            .find(|e| e.cmd.id == "arch.wall")
            .unwrap();
        assert_eq!(e.show.id, "arch.curtain_wall");
        // variants have no button of their own
        assert!(draws
            .iter()
            .flat_map(|g| &g.entries)
            .all(|e| e.cmd.id != "arch.curtain_wall" && e.cmd.id != "arch.wall_room"));
        let rows = r.rows_of(&cat, &reg, wall, Some("arch.curtain_wall"));
        assert_eq!(rows[0].id, "arch.wall");
        assert!(rows.iter().any(|x| x.id == "arch.curtain_wall" && x.on));
        assert!(rows.iter().all(|x| x.parent.as_ref().is_some_and(|p| p.0 == "arch.wall")));
        r.split.choose("arch.wall", "arch.wall", &wall.variants, false);
        assert_eq!(r.split.current("arch.wall", &wall.variants), "arch.wall");
    }

    #[test]
    fn a_removing_or_bulk_variant_is_never_remembered() {
        let reg = Registry::builtin();
        let mut seen = 0;
        for c in reg.all() {
            for v in c.variants.iter().filter(|v| reg.get(v).is_some_and(|d| d.once)) {
                let mut s = SplitState::default();
                assert!(s.choose(&c.id, v, &c.variants, true), "{v}");
                assert_eq!(s.current(&c.id, &c.variants), c.id, "{v} stays on the main part");
                seen += 1;
            }
        }
        // mod.unjoin, mod.group_delete, arch.roof_unjoin, str.footing_all and the like
        assert!(seen >= 4, "{seen}");
    }

    #[test]
    fn every_destructive_command_declares_once() {
        let reg = Registry::builtin();
        let words = ["delete", "remove", "unjoin", "clear", "purge", "reset", "disconnect", "_all"];
        let mut seen = 0;
        for c in reg.all() {
            if words.iter().any(|w| c.id.contains(w)) {
                assert!(c.once, "{} must set once", c.id);
                seen += 1;
            }
        }
        assert!(seen >= 10, "{seen}");
        // the field is explicit: ordinary drawing tools never carry it
        assert!(!reg.get("arch.wall").unwrap().once);
    }

    #[test]
    fn split_main_part_never_repeats_a_once_variant() {
        let reg = Registry::builtin();
        for c in reg.all().iter().filter(|c| !c.variants.is_empty()) {
            for v in &c.variants {
                let once = reg.get(v).is_some_and(|d| d.once);
                let mut s = SplitState::default();
                assert!(s.choose(&c.id, v, &c.variants, once), "{v}");
                let cur = s.current(&c.id, &c.variants);
                assert_eq!(cur == c.id, once, "{} -> {v}", c.id);
            }
        }
    }

    #[test]
    fn one_fill_per_part_and_readable_in_both_themes() {
        use crate::theme::{contrast, over_rgba};
        let states = [(false, false), (true, false), (false, true), (true, true)];
        for mode in [crate::Mode::Light, crate::Mode::Dark] {
            let th = Theme::new(mode, crate::Density::Comfortable);
            let bg = th.c("bg.panel");
            for on in [false, true] {
                for main in states {
                    for caret in states.map(Some).into_iter().chain([None]) {
                        let f = button_fills(on, main, caret);
                        for (i, fill) in f.iter().enumerate() {
                            let part = if i == 0 { Some(main) } else { caret };
                            let want = part.map_or(PartFill::None, |s| match s {
                                (_, true) => PartFill::Pressed,
                                _ if on => PartFill::Selected,
                                (true, _) => PartFill::Hover,
                                _ => PartFill::None,
                            });
                            let ctx = format!("{mode:?} on={on} {main:?} {caret:?} part {i}");
                            assert_eq!(*fill, want, "{ctx}");
                            let Some(c) = fill.color(&th) else { continue };
                            let flat = over_rgba(c, bg);
                            assert!(contrast(fill_ink(&th, *fill), flat) >= 4.5, "{ctx} ink");
                            if *fill != PartFill::Selected {
                                assert!(contrast(th.c("text.secondary"), flat) >= 4.5, "{ctx}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moved_commands_stay_reachable_from_search() {
        let reg = Registry::builtin();
        let cat = Catalog::new(Lang::En);
        for id in ["str.slab_opening", "str.footing_all"] {
            let found = crate::fuzzy::search(&reg, &cat, id);
            assert!(found.iter().any(|c| c.id == id), "{id} not found");
        }
    }

}
