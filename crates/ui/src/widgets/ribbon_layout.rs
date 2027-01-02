// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ribbon geometry and keyboard state as pure functions: button sizes, three-high stacks,
//! balanced two-line labels, adaptive collapse (large, medium, small, then one drop-down per
//! group), split-button memory and key tips. No egui context, no fonts: callers pass widths.
use crate::theme::ribbon as k;
use egui::{pos2, vec2, Rect};
use serde::Deserialize;
use std::collections::HashMap;

/// Button size of a command (`size` in the commands json).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    /// 16 px icon only, label in the tooltip; stacks three high.
    Small,
    /// 16 px icon with the label on the right; stacks three high.
    #[default]
    Medium,
    /// 32 px icon over a label of at most two lines; full band height.
    Large,
}

impl Size {
    /// Collapse priority when the command sets none: 1 keeps its size longest, 9 shrinks first.
    pub fn default_priority(self) -> u8 {
        match self {
            Size::Large => 2,
            Size::Medium => 5,
            Size::Small => 7,
        }
    }
}

/// Collapse stage of one group; each step only makes the group narrower or keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Like `Full`, and every command of [`DAILY`] is large: only where width would stay empty.
    Wide,
    /// Every button at its own size; icon-only (small) buttons get their label while the tab has
    /// room.
    Full,
    /// Icon-only buttons are icon-only again; everything else as before. First step of a
    /// narrowing window, so labels of small buttons go before any large button shrinks.
    Bare,
    /// Large buttons below priority 1 become medium.
    Hero,
    /// No large buttons.
    NoLarge,
    /// Icons only.
    IconOnly,
    /// The whole group is one drop-down button.
    Collapsed,
}

impl Stage {
    pub const ALL: [Stage; 7] = [
        Stage::Wide,
        Stage::Full,
        Stage::Bare,
        Stage::Hero,
        Stage::NoLarge,
        Stage::IconOnly,
        Stage::Collapsed,
    ];
}

/// Geometry in points; `Default` reads the `theme::ribbon` tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub band_h: f32,
    pub row_h: f32,
    pub rows: usize,
    pub large_min_w: f32,
    pub large_pad_x: f32,
    pub one_line_max: f32,
    pub medium_icon: f32,
    pub medium_pad_l: f32,
    pub medium_gap: f32,
    pub medium_pad_r: f32,
    pub small_w: f32,
    pub caret_w: f32,
    pub col_gap: f32,
    pub group_pad_x: f32,
    pub group_gap: f32,
    pub launcher_w: f32,
    pub title_pad_x: f32,
    pub overflow_w: f32,
    /// Label width of the "More" list of a group that shows only its most used buttons.
    pub more_label_w: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            band_h: k::BAND_H,
            row_h: k::ROW_H,
            rows: k::ROWS,
            large_min_w: k::LARGE_MIN_W,
            large_pad_x: k::LARGE_PAD_X,
            one_line_max: k::ONE_LINE_MAX,
            medium_icon: k::MEDIUM_ICON,
            medium_pad_l: k::MEDIUM_PAD_L,
            medium_gap: k::MEDIUM_GAP,
            medium_pad_r: k::MEDIUM_PAD_R,
            small_w: k::SMALL_W,
            caret_w: k::CARET_W,
            col_gap: k::COL_GAP,
            group_pad_x: k::GROUP_PAD_X,
            group_gap: k::GROUP_GAP,
            launcher_w: k::LAUNCHER_W,
            title_pad_x: k::TITLE_PAD_X,
            overflow_w: k::OVERFLOW_W,
            more_label_w: k::MORE_LABEL_W,
        }
    }
}

impl Metrics {
    /// The tokens with the band and rows of the theme's density.
    pub fn for_theme(th: &crate::Theme) -> Self {
        let extra = super::ribbon::band_extra(th);
        let mut m = Self::default();
        m.band_h += extra;
        m.row_h += extra / m.rows as f32;
        m
    }
}

/// A label set in at most two lines: words `[..split]` on line 1, the rest on line 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wrap {
    pub split: usize,
    pub line1: f32,
    pub line2: f32,
    /// Block width, with the caret of a split button after the last line.
    pub w: f32,
}

impl Wrap {
    pub fn lines(&self) -> usize {
        if self.line2 > 0.0 {
            2
        } else {
            1
        }
    }
}

/// Two-line label of a large button. A label up to `one_line_max` stays on one line; a longer one
/// breaks at the word boundary that gives the narrowest block (balanced, not greedy). A split
/// button puts its caret after the last line, or alone on line 2 under a one-line label.
pub fn wrap2(words: &[f32], space: f32, split_btn: bool, m: &Metrics) -> Wrap {
    let line = |ws: &[f32]| -> f32 {
        if ws.is_empty() {
            0.0
        } else {
            ws.iter().sum::<f32>() + space * (ws.len() - 1) as f32
        }
    };
    let caret = if split_btn { m.caret_w } else { 0.0 };
    let one = line(words);
    if words.len() < 2 || one <= m.one_line_max {
        return Wrap {
            split: words.len(),
            line1: one,
            line2: 0.0,
            w: one.max(caret),
        };
    }
    let mut best: Option<Wrap> = None;
    for s in 1..words.len() {
        let (a, b) = (line(&words[..s]), line(&words[s..]));
        let w = a.max(b + caret);
        // ties go to the longer first line: the block reads top-heavy, like a title
        if best.is_none_or(|x| w <= x.w + 0.01) {
            best = Some(Wrap {
                split: s,
                line1: a,
                line2: b,
                w,
            });
        }
    }
    best.expect("two or more words")
}

/// The commands a designer reaches for all day, per tab, the most used first, whatever group
/// they are in. The tab of a selection shares the list of Modify.
pub const DAILY: [(&str, &[&str]); 5] = [
    (
        "arch",
        &[
            "arch.wall", "arch.door", "arch.window", "arch.column", "arch.floor", "arch.roof", "arch.ceiling",
            "arch.stair", "arch.room", "arch.grid", "arch.level", "arch.component",
        ],
    ),
    (
        "struct",
        &[
            "str.beam", "str.column", "str.slab", "str.footing", "str.rebar", "str.wall", "str.grid", "str.level",
            "str.strip_footing", "str.raft", "str.brace",
        ],
    ),
    (
        "systems",
        &[
            "mep.duct", "mep.pipe", "mep.light", "mep.equipment", "mep.terminal", "mep.fixture", "mep.device",
            "mep.fitting", "mep.tray", "mep.conduit", "mep.connect", "mep.system", "mep.route", "mep.browser",
        ],
    ),
    (
        "modify",
        &[
            "mod.move", "mod.copy", "mod.rotate", "mod.mirror", "mod.trim", "mod.align", "mod.offset", "mod.delete",
        ],
    ),
    ("data", &["data.export_xlsx", "data.import_xlsx", "data.sync_xlsx", "data.export_ifc", "data.table"]),
];

/// Place of a command in its list of [`DAILY`].
pub fn daily(id: &str) -> Option<u8> {
    DAILY.iter().find_map(|d| d.1.iter().position(|x| *x == id)).map(|at| at as u8)
}

/// One command as the layout sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemIn {
    pub size: Size,
    pub priority: u8,
    /// Place in [`DAILY`]: these commands stand outside the "More" lists before any other.
    pub daily: Option<u8>,
    pub split: bool,
    /// One-line label width (medium buttons).
    pub label_w: f32,
    /// Two-line label block width (large buttons), from [`wrap2`].
    pub large_w: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupIn {
    pub title_w: f32,
    pub launcher: bool,
    /// Label block of the collapsed drop-down (the title, wrapped by [`wrap2`] with a caret).
    pub collapsed_w: f32,
    pub items: Vec<ItemIn>,
    /// Rarely used group (see [`LOW_USE_PRIORITY`]): it is either shown in full or collapsed to
    /// one labelled drop-down, never as bare icons, and collapses before any other group loses
    /// a label.
    pub low_use: bool,
    /// A button used as much as one that waits elsewhere stays here: these tools are worked with
    /// side by side.
    pub keeps_tie: bool,
}

/// Groups whose most important command has at least this priority number are low-use.
pub const LOW_USE_PRIORITY: u8 = 6;

impl GroupIn {
    /// True for a group of two or more commands that all rank [`LOW_USE_PRIORITY`] or lower.
    pub fn is_low_use(items: &[ItemIn]) -> bool {
        items.len() >= 2 && items.iter().all(|i| i.priority >= LOW_USE_PRIORITY)
    }
    /// Stages this group may be drawn at. Never icons only: a narrowing window folds a whole
    /// group into its labelled drop-down instead, so no command loses its caption (only icons
    /// everyone reads, sized `Small` in the data, go bare at [`Stage::Bare`]).
    pub fn allows(&self, s: Stage) -> bool {
        s != Stage::IconOnly && (!self.low_use || matches!(s, Stage::Full | Stage::Collapsed))
    }
    /// The same for a band that starts at `min`: with small buttons that stage is the one that
    /// shows a rare group whole.
    pub fn allows_from(&self, s: Stage, min: Stage) -> bool {
        s >= min && (self.allows(s) || (self.low_use && s == min))
    }
    /// Every main command (a daily one, large in the data) is large at `s`.
    pub fn main_large(&self, s: Stage) -> bool {
        let main = |it: &&ItemIn| it.daily.is_some() && it.size == Size::Large;
        self.items.iter().filter(main).all(|it| effective(it, s) == Size::Large)
    }
    /// Most important priority in the group: the group shrinks when its turn comes.
    pub fn priority(&self) -> u8 {
        self.items.iter().map(|i| i.priority).min().unwrap_or(9)
    }
}

/// A placed button, relative to the band's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub item: usize,
    pub size: Size,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupOut {
    /// Stage the group is drawn at.
    pub stage: Stage,
    /// Furthest stage of the group: the last collapse step offered, or the stage drawn where the
    /// free room handed out by use folded it past that; so `step >= stage`.
    pub step: Stage,
    /// Group frame, band coordinates: `x` from the band's left edge.
    pub x: f32,
    pub w: f32,
    /// Buttons; empty when collapsed (the drop-down is `collapsed_rect`).
    pub items: Vec<Placed>,
    pub collapsed_rect: Option<Rect>,
    /// The "More" list of a group too wide to show whole: it holds the buttons not in `items`.
    pub more: Option<Rect>,
}

impl GroupOut {
    /// Commands of a group of `n` that stand in its drop-down or its "More" list.
    pub fn hidden(&self, n: usize) -> Vec<usize> {
        (0..n).filter(|i| self.items.iter().all(|p| p.item != *i)).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub groups: Vec<GroupOut>,
    /// Groups from this index on did not fit even collapsed and go to the trailing menu.
    pub overflow_from: usize,
    /// Width used, without the trailing menu.
    pub width: f32,
}

/// Size of an item at a stage.
pub fn effective(it: &ItemIn, stage: Stage) -> Size {
    match stage {
        Stage::Wide if it.daily.is_some() => Size::Large,
        Stage::Wide | Stage::Full if it.size == Size::Small => Size::Medium,
        Stage::Wide => it.size,
        Stage::Full | Stage::Bare => it.size,
        Stage::Hero if it.size == Size::Large && it.priority > 1 => Size::Medium,
        Stage::Hero => it.size,
        Stage::NoLarge => it.size.min(Size::Medium),
        Stage::IconOnly | Stage::Collapsed => Size::Small,
    }
}

/// Button width at a size; whole points so edges stay on pixels.
pub fn button_w(it: &ItemIn, size: Size, m: &Metrics) -> f32 {
    let caret = if it.split { m.caret_w } else { 0.0 };
    match size {
        Size::Large => (it.large_w + 2.0 * m.large_pad_x).max(m.large_min_w),
        Size::Medium => {
            m.medium_pad_l + m.medium_icon + m.medium_gap + it.label_w + m.medium_pad_r + caret
        }
        Size::Small => m.small_w + caret,
    }
    .ceil()
}

/// Columns of a group: a large button alone, medium or small ones stacked `rows` high; a run of
/// one size never shares a column with another size.
pub fn columns(sizes: &[Size], rows: usize) -> Vec<(Size, Vec<usize>)> {
    let mut out: Vec<(Size, Vec<usize>)> = Vec::new();
    for (i, &s) in sizes.iter().enumerate() {
        match out.last_mut() {
            Some((ls, v)) if s != Size::Large && *ls == s && v.len() < rows => v.push(i),
            _ => out.push((s, vec![i])),
        }
    }
    out
}

/// Minimum frame width for the title row (title centred, launcher at the right end).
fn title_need(g: &GroupIn, m: &Metrics) -> f32 {
    let launcher = if g.launcher { 2.0 * m.launcher_w } else { 0.0 };
    (g.title_w + 2.0 * m.title_pad_x + launcher).ceil()
}

/// Group content at a stage: frame width and the buttons, x from the frame's left edge.
pub fn group_at(g: &GroupIn, stage: Stage, m: &Metrics) -> (f32, Vec<Placed>, Option<Rect>) {
    let (w, items, collapsed, _) = group_form(g, Form { stage, lead: g.items.len() }, m);
    (w, items, collapsed)
}

/// What a group shows: every button at `stage`, or only its `lead` most used ones.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Form {
    stage: Stage,
    lead: usize,
}

/// Fewest buttons a "More" list is worth.
pub(crate) const MORE_MIN: usize = 2;

type Formed = (f32, Vec<Placed>, Option<Rect>, Option<Rect>);

fn group_form(g: &GroupIn, f: Form, m: &Metrics) -> Formed {
    let stage = f.stage;
    if stage == Stage::Collapsed {
        // a drop-down with a caption is never as narrow as an icon-only pair
        let bw = (g.collapsed_w + 2.0 * m.large_pad_x)
            .max(m.large_min_w + m.large_pad_x)
            .ceil();
        let w = bw + 2.0 * m.group_pad_x;
        let r = Rect::from_min_size(pos2(m.group_pad_x, 0.0), vec2(bw, m.band_h));
        return (w, vec![], Some(r), None);
    }
    let shown: Vec<usize> = if f.lead < g.items.len() {
        let mut by_use: Vec<usize> = (0..g.items.len()).collect();
        by_use.sort_by_key(|&i| (g.items[i].daily.unwrap_or(u8::MAX), g.items[i].priority, i));
        by_use.truncate(f.lead);
        by_use.sort_unstable();
        by_use
    } else {
        (0..g.items.len()).collect()
    };
    let sizes: Vec<Size> = shown.iter().map(|&i| effective(&g.items[i], stage)).collect();
    let cols = columns(&sizes, m.rows);
    let more_w = (m.medium_pad_l + m.medium_icon + m.medium_gap + m.more_label_w + m.medium_pad_r).ceil();
    // under the last medium buttons while their column has a free row, else in its own column
    let more_joins = cols.last().is_some_and(|(s, v)| *s == Size::Medium && v.len() < m.rows);
    let mut more = None;
    let mut placed = Vec::new();
    let mut x = 0.0;
    for (ci, (s, idx)) in cols.iter().enumerate() {
        if ci > 0 {
            x += m.col_gap;
        }
        let cw = idx
            .iter()
            .map(|&i| button_w(&g.items[shown[i]], *s, m))
            .fold(0.0, f32::max);
        let joined = f.lead < g.items.len() && more_joins && ci + 1 == cols.len();
        let cw = if joined { cw.max(more_w) } else { cw };
        if joined {
            more = Some(Rect::from_min_size(pos2(x, idx.len() as f32 * m.row_h), vec2(cw, m.row_h)));
        }
        for (row, &i) in idx.iter().enumerate() {
            let rect = if *s == Size::Large {
                Rect::from_min_size(pos2(x, 0.0), vec2(cw, m.band_h))
            } else {
                Rect::from_min_size(pos2(x, row as f32 * m.row_h), vec2(cw, m.row_h))
            };
            placed.push(Placed {
                item: shown[i],
                size: *s,
                rect,
            });
        }
        x += cw;
    }
    if f.lead < g.items.len() && more.is_none() {
        x += m.col_gap;
        more = Some(Rect::from_min_size(pos2(x, 0.0), vec2(more_w, m.row_h)));
        x += more_w;
    }
    let content = x + 2.0 * m.group_pad_x;
    let w = content.max(title_need(g, m)).ceil();
    // content centred in a frame widened by its title, on whole points; a group without a large
    // button and with free rows is centred in height too, in line with its neighbours
    let dx = ((w - x) / 2.0).floor();
    let mut rows: Vec<usize> = cols.iter().map(|(s, v)| if *s == Size::Large { m.rows } else { v.len() }).collect();
    if let (true, Some(last)) = (more.is_some() && more_joins, rows.last_mut()) {
        *last += 1;
    }
    let tallest = rows.into_iter().max().unwrap_or(m.rows);
    let dy = (m.rows.saturating_sub(tallest) as f32 * m.row_h / 2.0).floor();
    for p in &mut placed {
        p.rect = p.rect.translate(vec2(dx, dy));
    }
    (w, placed, None, more.map(|r| r.translate(vec2(dx, dy))))
}

/// Width of the narrowest form that shows more of the group than `out` does, on a band that starts
/// at `min`.
#[cfg(test)]
pub(crate) fn next_form(g: &GroupIn, out: &GroupOut, min: Stage, m: &Metrics) -> f32 {
    let (all, shown) = (g.items.len(), out.items.len());
    let large = shown > 0 && g.main_large(out.stage);
    let end = if shown < all { Stage::Collapsed } else { out.stage };
    let mut forms: Vec<Form> = (Stage::ALL.into_iter())
        .filter(|&s| s < end && g.allows_from(s, min) && (!large || g.main_large(s)))
        .filter(|&s| s != Stage::Wide || g.items.iter().any(|it| it.daily.is_some()))
        .map(|stage| Form { stage, lead: all })
        .collect();
    if shown > 0 && shown + MORE_MIN < all {
        forms.push(Form { stage: out.stage, lead: shown + 1 });
    }
    if shown > 0 && shown < all && g.items.iter().any(|it| it.daily.is_some()) {
        let larger = Stage::ALL.into_iter().filter(|&s| s < out.stage && g.allows_from(s, min));
        forms.extend(larger.filter(|&s| g.main_large(s) && !large).map(|stage| Form { stage, lead: shown }));
    }
    forms.into_iter().map(|f| group_form(g, f, m).0).fold(f32::INFINITY, f32::min)
}

/// Least width of the group with its main commands beside the "More" list, `large` or not; a group
/// without main commands folded.
#[cfg(test)]
pub(crate) fn mains_only(g: &GroupIn, large: bool, m: &Metrics) -> f32 {
    let (all, n) = (g.items.len(), g.items.iter().filter(|it| it.daily.is_some()).count());
    let lead = if n + MORE_MIN > all { all } else { n };
    let folded = group_form(g, Form { stage: Stage::Collapsed, lead: all }, m).0;
    if n == 0 {
        return folded.min(group_form(g, Form { stage: Stage::Full, lead: all }, m).0);
    }
    (Stage::ALL.into_iter())
        .filter(|&s| s < Stage::Bare && g.allows(s) && (!large || g.main_large(s)))
        .map(|stage| group_form(g, Form { stage, lead }, m).0)
        .fold(f32::INFINITY, f32::min)
}

/// Width of the group at `stage` with its `n` most used buttons beside the "More" list.
#[cfg(test)]
pub(crate) fn lead_w(g: &GroupIn, stage: Stage, n: usize, m: &Metrics) -> f32 {
    let lead = if n + MORE_MIN > g.items.len() { g.items.len() } else { n };
    group_form(g, Form { stage, lead }, m).0
}

/// Width of the trailing menu's button for its label: the label, then its arrow, never over each other.
pub fn overflow_width(label_w: f32, m: &Metrics) -> f32 {
    (OVERFLOW_PAD_L + label_w + m.caret_w + 2.0).ceil().max(m.overflow_w)
}

/// Left inset of the trailing menu's label.
pub const OVERFLOW_PAD_L: f32 = 8.0;

fn total(widths: &[f32], m: &Metrics) -> f32 {
    widths.iter().sum::<f32>() + m.group_gap * widths.len().saturating_sub(1) as f32
}

/// Order in which groups give up width at each stage: least important first (largest priority
/// number), then the rightmost.
pub fn shrink_order(groups: &[GroupIn]) -> Vec<usize> {
    let mut v: Vec<usize> = (0..groups.len()).collect();
    v.sort_by(|&a, &b| {
        groups[b]
            .priority()
            .cmp(&groups[a].priority())
            .then(b.cmp(&a))
    });
    v
}

/// When a step happens: its stage plus half a point per level of importance, so a priority-1
/// group gives up its large buttons only after priority-3 groups went icon-only and priority-7
/// groups collapsed. Ties: less important, then rightmost, first.
fn step_key(g: &GroupIn, s: Stage) -> f32 {
    let rank = (9 - g.priority().min(9)) as f32 * 0.5;
    if g.low_use && s == Stage::Collapsed {
        // before the first label of any group goes (keys of the other steps start at 1)
        rank * 0.1
    } else {
        s as u8 as f32 + rank
    }
}

/// Adaptive ribbon layout for `avail` points; it depends on the arguments only. No group stays
/// folded that would fit. `min` raises the starting stage (small-buttons mode). Groups that do
/// not fit collapsed go to the trailing menu. [`Ladder`] answers for many widths at once.
pub fn layout(groups: &[GroupIn], avail: f32, min: Stage, m: &Metrics) -> Layout {
    Ladder::new(groups, min, m).at(groups, avail, m)
}

/// Points of width within which no group folds and opens again: a window dragged by single
/// points does not flicker.
const CALM: f32 = 8.0;

/// A little less than the band of the narrowest window.
const NARROW: f32 = 700.0;

/// From about the band of a 1280 px window on, a wider band keeps the buttons it shows (see [`lost`]).
const LAPTOP: f32 = 1250.0;

/// The arrangements of a band over all widths, each with the width it starts at.
#[derive(Clone, Debug, Default)]
pub struct Ladder(Vec<(f32, Plan)>);

impl Ladder {
    pub fn new(groups: &[GroupIn], min: Stage, m: &Metrics) -> Ladder {
        let known = Widths { groups, m, of: Default::default(), next: Default::default() };
        let mut left: Vec<Vec<(Form, f32)>> = vec![vec![]; groups.len()];
        let mut at = 0.0;
        known.next.set(f32::INFINITY);
        let mut steps = vec![(at, arrange(&known, at, min))];
        // since when the earlier arrangement is kept although another one is due
        let mut held: Option<f32> = None;
        // up to this width the trailing menu would change once more
        let mut unsteady = 0.0;
        while known.next.get() < f32::INFINITY {
            at = known.next.replace(f32::INFINITY);
            let now = &steps[steps.len() - 1].1;
            let mut plan = arrange(&known, at, min);
            // a main command does not wait in a list for longer than that
            let due = held.is_some_and(|since| at - since > CALM) && known.mains(&plan) > known.mains(now) && {
                let later: Vec<Plan> = (1..=CALM as u8).map(|d| arrange(&known, at + f32::from(d), min)).collect();
                (0..groups.len()).all(|i| plan.form[i] == now.form[i] || later.iter().all(|l| l.form[i] != now.form[i]))
            };
            // groups enter and leave the trailing menu only for longer than a few points
            let same = plan.overflow_from == now.overflow_from;
            let mut take = (same || at > unsteady) && calm(&known, now, &plan, &left, at, due);
            if at >= LAPTOP && !lost(&known, now, &plan).is_empty() {
                let kept = if same { keeping(&known, now, &plan, at, min) } else { None };
                take = kept.as_ref().is_some_and(|p| calm(&known, now, p, &left, at, due));
                if let (true, Some(p)) = (take, kept) {
                    plan = p;
                }
            }
            if take && !same {
                let other = |w: &f32| arrange(&known, *w, min).overflow_from != plan.overflow_from;
                if let Some(w) = (1..=CALM as u8).rev().map(|d| at + f32::from(d)).find(other) {
                    (unsteady, take) = (w, false);
                }
            }
            if take {
                held = None;
            } else {
                held.get_or_insert(at);
                plan = opened(&known, now, at, min);
                known.next.set(known.next.get().min(at + 1.0));
            }
            if plan == *now {
                continue;
            }
            for (i, left) in left.iter_mut().enumerate() {
                if plan.form[i] != now.form[i] {
                    left.retain(|l| at - l.1 <= CALM);
                    left.push((now.form[i], at));
                }
            }
            steps.push((at, plan));
        }
        Ladder(steps)
    }

    pub fn at(&self, groups: &[GroupIn], avail: f32, m: &Metrics) -> Layout {
        let n = self.0.partition_point(|s| s.0 <= avail).max(1);
        self.0.get(n - 1).map(|(_, plan)| place(groups, plan, m)).unwrap_or_default()
    }
}

/// `next` may follow `now`: no group returns to a form it left a moment ago, and none folds that
/// would have room again a few points further on; the latter only while the change is not `due`.
fn calm(known: &Widths, now: &Plan, next: &Plan, left: &[Vec<(Form, f32)>], at: f32, due: bool) -> bool {
    let back = |i: usize| left[i].iter().any(|l| l.0 == next.form[i] && at - l.1 <= CALM);
    let width = |plan: &Plan, i: usize| known.get(i, plan.form[i]);
    let end = next.overflow_from;
    let menu = if end < left.len() { known.m.overflow_w + known.m.group_gap } else { 0.0 };
    let used = menu + total(&(0..end).map(|i| width(next, i)).collect::<Vec<_>>(), known.m);
    let both = end.min(now.overflow_from);
    (0..both).filter(|&i| now.form[i] != next.form[i]).all(|i| {
        let gain = width(now, i) - width(next, i);
        !back(i) && (due || gain <= 0.0 || used + gain > at + CALM)
    })
}

/// Groups that would show fewer buttons in the wider `next` although they have to keep them: the
/// most used ones, and those so small that they are either whole or a single button. Only a main
/// command that turns large may take their room.
fn lost(known: &Widths, now: &Plan, next: &Plan) -> Vec<usize> {
    let (groups, was, is) = (known.groups, now.leads(), next.leads());
    let daily = |g: &GroupIn| g.items.iter().filter(|it| it.daily.is_some()).count();
    let large = |plan: &Plan| {
        let shown = |g: &GroupIn, f: &Form| daily(g) > 0 && f.stage != Stage::Collapsed && g.main_large(f.stage);
        groups.iter().zip(&plan.form).filter(|(g, f)| shown(g, f)).count()
    };
    if large(next) > large(now) {
        return vec![];
    }
    let first = groups.iter().map(GroupIn::priority).min();
    let keeps = |g: &GroupIn| g.items.len() < daily(g).max(1) + MORE_MIN || Some(g.priority()) == first;
    (0..groups.len()).filter(|&i| is[i] < was[i] && keeps(&groups[i])).collect()
}

/// The arrangement `next` with the buttons of [`lost`] kept as in `now`: they get their room
/// first, the rest is handed out by use. None when that does not fit.
fn keeping(known: &Widths, now: &Plan, next: &Plan, avail: f32, min: Stage) -> Option<Plan> {
    let (end, m, was) = (now.overflow_from, known.m, now.leads());
    let menu = if end < now.form.len() { m.overflow_w + m.group_gap } else { 0.0 };
    let part = Widths { groups: &known.groups[..end], m, of: known.of.clone(), next: f32::INFINITY.into() };
    let mut order = shrink_order(part.groups);
    order.reverse();
    let mut floor = vec![0; end];
    let mut plan = Plan { form: next.form[..end].to_vec(), step: next.step.clone(), overflow_from: end };
    let fits = loop {
        let short = lost(&part, now, &plan);
        if short.is_empty() {
            break true;
        }
        short.into_iter().for_each(|i| floor[i] = was[i]);
        let folded = |g: &GroupIn| Form { stage: Stage::Collapsed, lead: g.items.len() };
        let form: Vec<Form> = part.groups.iter().map(folded).collect();
        let widths = (0..end).map(|i| part.get(i, form[i])).collect();
        let mut fill = Fill { known: &part, avail: avail - menu, min, form, widths };
        let kept = order.iter().all(|&i| floor[i] == 0 || fill.narrowest(i, floor[i]));
        if kept {
            fill.hand_out(&floor);
        }
        plan.form = fill.form;
        if !kept || plan.leads().iter().zip(&floor).any(|(is, least)| is < least) {
            break false;
        }
    };
    known.next.set(known.next.get().min(part.next.get() + menu));
    plan.form.extend_from_slice(&now.form[end..]);
    fits.then_some(plan)
}

/// `now` with every group opened that fits in `avail` points, nothing folded.
fn opened(known: &Widths, now: &Plan, avail: f32, min: Stage) -> Plan {
    let (end, m) = (now.overflow_from, known.m);
    let menu = if end < now.form.len() { m.overflow_w + m.group_gap } else { 0.0 };
    let part = Widths { groups: &known.groups[..end], m, of: known.of.clone(), next: f32::INFINITY.into() };
    let mut form = now.form.clone();
    let hidden = form.split_off(end);
    let widths = (0..end).map(|i| part.get(i, form[i])).collect();
    let mut fill = Fill { known: &part, avail: avail - menu, min, form, widths };
    fill.open();
    let mut form = fill.form;
    form.extend(hidden);
    known.next.set(known.next.get().min(part.next.get() + menu));
    Plan { form, ..now.clone() }
}

/// How the groups stand from one width on.
#[derive(Clone, Debug, PartialEq)]
struct Plan {
    form: Vec<Form>,
    step: Vec<Stage>,
    overflow_from: usize,
}

impl Plan {
    /// Buttons of each group on the band, without its lists.
    fn leads(&self) -> Vec<usize> {
        let shown = |(i, f): (usize, &Form)| {
            if f.stage == Stage::Collapsed || i >= self.overflow_from { 0 } else { f.lead }
        };
        self.form.iter().enumerate().map(shown).collect()
    }
}

/// Widths of the groups in every form asked for, each measured once per layout.
struct Widths<'a> {
    groups: &'a [GroupIn],
    m: &'a Metrics,
    of: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<(usize, u8, usize), f32>>>,
    /// The next width at which anything can change: the least one asked for and not given.
    next: std::cell::Cell<f32>,
}

impl Widths<'_> {
    fn get(&self, i: usize, f: Form) -> f32 {
        let key = (i, f.stage as u8, f.lead);
        *self.of.borrow_mut().entry(key).or_insert_with(|| group_form(&self.groups[i], f, self.m).0)
    }

    /// Main commands of the tab that are buttons in `plan`.
    fn mains(&self, plan: &Plan) -> usize {
        let shown = |g: &GroupIn, f: &Form| {
            let n = g.items.iter().filter(|it| it.daily.is_some()).count();
            if f.stage == Stage::Collapsed { 0 } else { n.min(f.lead) }
        };
        self.groups.iter().zip(&plan.form).map(|(g, f)| shown(g, f)).sum()
    }

    fn fits(&self, need: f32, avail: f32) -> bool {
        if need > avail {
            self.next.set(self.next.get().min(need));
        }
        need <= avail
    }
}

/// The arrangement for exactly `avail` points. Before a main command waits in a "More" list the
/// rare groups at the end of the band go to the trailing menu, as few of them as help most.
fn arrange(known: &Widths, avail: f32, min: Stage) -> Plan {
    let mut plan = arrange_all(known, avail, min);
    let (groups, m) = (known.groups, known.m);
    let all: usize = groups.iter().map(|g| g.items.iter().filter(|it| it.daily.is_some()).count()).sum();
    let mut best = known.mains(&plan);
    let menu = m.overflow_w + m.group_gap;
    let mut end = groups.len();
    // below the least window width nobody sees the band
    while avail >= NARROW && best < all && plan.overflow_from >= end && end > 1 && groups[end - 1].low_use {
        end -= 1;
        let part = Widths { groups: &groups[..end], m, of: known.of.clone(), next: f32::INFINITY.into() };
        let mut short = arrange_all(&part, avail - menu, min);
        known.next.set(known.next.get().min(part.next.get() + menu));
        if short.overflow_from < end {
            break;
        }
        let shown = part.mains(&short);
        if shown > best {
            best = shown;
            let lead = |i: usize| groups[i].items.len();
            short.form.extend((end..groups.len()).map(|i| Form { stage: Stage::Collapsed, lead: lead(i) }));
            short.step.extend((end..groups.len()).map(|_| Stage::Collapsed));
            plan = short;
        }
    }
    plan
}

/// [`arrange`] with every group on the band as long as they fit. Collapse steps (one group, one stage) run in
/// [`step_key`] order until the band fits; then [`Fill`] gives the free width back.
fn arrange_all(known: &Widths, avail: f32, min: Stage) -> Plan {
    let (groups, m) = (known.groups, known.m);
    let min = min.min(Stage::IconOnly);
    let mut stage: Vec<Stage> = vec![min; groups.len()];
    let mut step = stage.clone();
    let width_of = |i: usize, s: Stage| known.get(i, Form { stage: s, lead: groups[i].items.len() });
    let mut widths: Vec<f32> = (0..groups.len()).map(|i| width_of(i, stage[i])).collect();
    let mut steps: Vec<(usize, Stage)> = (0..groups.len())
        .flat_map(|i| Stage::ALL[1..].iter().map(move |&s| (i, s)))
        .collect();
    steps.sort_by(|&(a, sa), &(b, sb)| {
        step_key(&groups[a], sa)
            .total_cmp(&step_key(&groups[b], sb))
            .then(groups[b].priority().cmp(&groups[a].priority()))
            .then(b.cmp(&a))
    });
    for (i, s) in steps {
        if known.fits(total(&widths, m), avail) {
            break;
        }
        if step[i] >= s || !groups[i].allows(s) {
            continue;
        }
        step[i] = s;
        let w = width_of(i, s);
        // a step that would widen the group (restacking, a long title) keeps the earlier
        // geometry; a one-button group never turns into a menu
        let collapse_useless =
            s == Stage::Collapsed && (groups[i].items.len() < 2 || w >= widths[i]);
        // dropping labels that were never promoted gains nothing: stay at Full
        if w > widths[i] || collapse_useless || (s == Stage::Bare && w >= widths[i]) {
            continue;
        }
        stage[i] = s;
        widths[i] = w;
    }
    let form = (0..groups.len()).map(|i| Form { stage: stage[i], lead: groups[i].items.len() }).collect();
    let mut fill = Fill { known, avail, min, form, widths };
    fill.run();
    let Fill { form, widths, .. } = fill;
    let mut overflow_from = groups.len();
    let (mut form, mut widths) = (form, widths);
    if !known.fits(total(&widths, m), avail) {
        overflow_from = fitting(known, &widths, avail);
        // the groups beside the trailing menu take what the others left
        let menu = m.overflow_w + m.group_gap;
        let part = Widths { groups: &groups[..overflow_from], m, of: Default::default(), next: f32::INFINITY.into() };
        let hidden = (form.split_off(overflow_from), widths.split_off(overflow_from));
        let mut fill = Fill { known: &part, avail: avail - menu, min, form, widths };
        fill.open();
        form = fill.form;
        form.extend(hidden.0);
        known.next.set(known.next.get().min(part.next.get() + menu));
    }
    Plan { form, step, overflow_from }
}

/// Hands the free width of the band out again after the collapse steps.
struct Fill<'a> {
    known: &'a Widths<'a>,
    avail: f32,
    min: Stage,
    form: Vec<Form>,
    widths: Vec<f32>,
}

impl Fill<'_> {
    /// Commands come back by use over all groups: a rank of every group before the next rank,
    /// the more important group first. Rarely used groups open last.
    fn run(&mut self) {
        let mut order = shrink_order(self.known.groups);
        order.reverse();
        order.retain(|&i| !self.known.groups[i].low_use);
        // something had to give way: the room is given out anew, by command and not by group
        if (0..self.form.len()).any(|i| self.folded(i) || !self.rich(i, self.form[i].stage)) {
            for &i in &order {
                let lead = self.known.groups[i].items.len();
                let folded = Form { stage: Stage::Collapsed, lead };
                let w = self.known.get(i, folded);
                if lead > 1 && w < self.widths[i] {
                    self.form[i] = folded;
                    self.widths[i] = w;
                }
            }
        }
        self.hand_out(&vec![0; self.form.len()]);
    }

    /// Hands the room out by use to folded groups; `have` of each group stand on the band already.
    fn hand_out(&mut self, have: &[usize]) {
        let mut order = shrink_order(self.known.groups);
        order.reverse();
        order.retain(|&i| !self.known.groups[i].low_use);
        // the daily commands first, in their order over all groups and in the narrowest form
        let mut daily: Vec<(u8, usize)> = (order.iter())
            .flat_map(|&i| self.known.groups[i].items.iter().filter_map(move |it| Some((it.daily?, i))))
            .collect();
        daily.sort_unstable();
        let mut count = vec![0; self.form.len()];
        for &(_, i) in &daily {
            count[i] += 1;
            if count[i] > have[i] && !self.narrowest(i, count[i]) {
                break;
            }
        }
        // then with large buttons, the group of the most used command first
        for &(_, i) in &daily {
            self.enlarge_lead(i);
        }
        // then the main tool of every group, then the rest of all groups by their rank: one fixed
        // order, cut off where the room ends
        let tops = order.iter().map(|&i| (i, 0));
        let rest = (1..=9).flat_map(|r| order.iter().map(move |&i| (i, r)));
        for (i, rank) in tops.chain(rest).collect::<Vec<_>>() {
            let shown = |it: &&ItemIn| it.daily.is_some() || it.priority <= rank;
            let n = self.known.groups[i].items.iter().filter(shown).count().max(1);
            if !self.lead(i, n) {
                break;
            }
        }
        self.open();
        self.share(have);
    }

    /// `reclaim`; with a group that keeps ties, once more for it, kept where the band loses
    /// nothing by it.
    fn share(&mut self, floor: &[usize]) {
        let start = (self.form.clone(), self.widths.clone());
        self.reclaim(floor, false);
        self.mains_large(floor);
        if !self.known.groups.iter().any(|g| g.keeps_tie) {
            return;
        }
        let base = (std::mem::replace(&mut self.form, start.0), std::mem::replace(&mut self.widths, start.1));
        self.reclaim(floor, true);
        let whole = (self.form.clone(), self.widths.clone());
        self.trim(floor);
        let cut: Vec<usize> = (0..self.form.len()).filter(|&i| self.form[i].lead < whole.0[i].lead).collect();
        self.mains_large(floor);
        // a button leaves its group only when others use its room
        let refits = cut.iter().any(|&i| self.refits(i));
        if refits {
            (self.form, self.widths) = whole;
            self.mains_large(floor);
        }
        let shown = |forms: &[Form]| -> usize { forms.iter().filter(|f| f.stage != Stage::Collapsed).map(|f| f.lead).sum() };
        if shown(&self.form) < shown(&base.0) || (!refits && !self.fair(&base.0)) {
            (self.form, self.widths) = base;
        }
    }

    /// The free width would hold the next richer form of group `i`.
    fn refits(&self, i: usize) -> bool {
        let (groups, m) = (self.known.groups, self.known.m);
        let step = self.form.iter().map(|f| f.stage).collect();
        let now = place(groups, &Plan { form: self.form.clone(), step, overflow_from: groups.len() }, m);
        let free = self.avail - total(&self.widths, m);
        next_form(&groups[i], &now.groups[i], self.min, m) <= self.widths[i] + free
    }

    /// In a group that keeps ties, a button used less than a command that waits above goes into "More";
    /// a group keeps the `floor` buttons a narrower window already showed.
    fn trim(&mut self, floor: &[usize]) {
        let groups = self.known.groups;
        for (b, g) in groups.iter().enumerate() {
            while g.keeps_tie && !g.low_use && self.form[b].stage != Stage::Collapsed {
                let Form { stage, lead } = self.form[b];
                let Some(below) = lead.checked_sub(1) else { break };
                let n = below.min(g.items.len().saturating_sub(MORE_MIN + 1));
                if n < g.items.iter().filter(|it| it.daily.is_some()).count().max(1).max(floor[b]) {
                    break;
                }
                let key = self.keys(b)[n];
                let waits = (groups.iter().enumerate())
                    .filter(|(_, h)| h.priority() < g.priority() && !h.low_use)
                    .filter_map(|(a, _)| self.waiting(a))
                    .min();
                if key.0 != u8::MAX || waits.is_none_or(|w| key <= w) {
                    break;
                }
                let less = Form { stage, lead: n };
                self.form[b] = less;
                self.widths[b] = self.known.get(b, less);
            }
        }
    }

    /// No group that has more buttons than in `base` shows one used less than a command that waits
    /// in a more important group.
    fn fair(&self, base: &[Form]) -> bool {
        let groups = self.known.groups;
        groups.iter().enumerate().all(|(b, g)| {
            let Form { stage, lead } = self.form[b];
            if stage == Stage::Collapsed || (base[b].stage != Stage::Collapsed && lead <= base[b].lead) {
                return true;
            }
            let Some(last) = self.keys(b).into_iter().take(lead).filter(|k| k.0 == u8::MAX).max() else {
                return true;
            };
            (groups.iter().enumerate())
                .filter(|(_, h)| h.priority() < g.priority() && !h.low_use)
                .all(|(a, _)| self.waiting(a).is_none_or(|w| w >= last))
        })
    }

    /// The main commands are small only without room: the largest look goes first, then the
    /// rarely used buttons of their own group.
    fn mains_large(&mut self, floor: &[usize]) {
        if self.min != Stage::Full {
            return;
        }
        let groups = self.known.groups;
        for i in shrink_order(groups).into_iter().rev() {
            let (g, f) = (&groups[i], self.form[i]);
            let daily = g.items.iter().filter(|it| it.daily.is_some()).count();
            if daily == 0 || f.stage == Stage::Collapsed || g.main_large(f.stage) {
                continue;
            }
            let few = if daily + MORE_MIN > g.items.len() { g.items.len() } else { daily };
            if few > f.lead || few < floor[i] {
                continue;
            }
            let large = (Stage::ALL.into_iter())
                .filter(|&s| s < Stage::Bare && g.allows(s) && g.main_large(s))
                .map(|stage| Form { stage, lead: few })
                .min_by(|a, b| self.known.get(i, *a).total_cmp(&self.known.get(i, *b)));
            let Some(large) = large else { continue };
            let (form, widths) = (self.form.clone(), self.widths.clone());
            if self.take(i, large) {
                continue;
            }
            for j in (0..groups.len()).filter(|&j| j != i) {
                let Form { stage, lead } = self.form[j];
                if stage == Stage::Wide {
                    self.take(j, Form { stage: Stage::Full, lead });
                }
            }
            if !self.take(i, large) {
                (self.form, self.widths) = (form, widths);
            }
        }
    }

    /// Hands out what is left until nothing fits any more: single buttons out of the "More" lists
    /// by use, folded groups whole, larger stages, the rare groups, then large buttons for the
    /// other daily commands.
    fn open(&mut self) {
        let mut order = shrink_order(self.known.groups);
        order.reverse();
        let (rare, order): (Vec<usize>, Vec<usize>) =
            order.into_iter().partition(|&i| self.known.groups[i].low_use);
        // a larger stage can be narrower (restacked buttons), so what it frees is offered again
        loop {
            let before = self.form.clone();
            while self.next_by_use(&order) {}
            order.iter().for_each(|&i| self.whole(i));
            order.iter().for_each(|&i| self.enlarge(i));
            if self.form != before {
                continue;
            }
            for &i in &order {
                if self.folded(i) {
                    self.enlarge_lead(i);
                }
            }
            while self.next_by_use(&order) {}
            for &i in &rare {
                self.whole(i);
                self.enlarge(i);
            }
            order.iter().for_each(|&i| self.widen(i));
            if self.form == before {
                break;
            }
        }
    }

    /// The most used command that waits in a "More" list and fits comes out; false when none does.
    fn next_by_use(&mut self, order: &[usize]) -> bool {
        let mut waiting: Vec<((u8, u8), usize)> = (order.iter()).filter_map(|&i| self.waiting(i).map(|k| (k, i))).collect();
        waiting.sort_by_key(|w| w.0);
        waiting.into_iter().any(|(_, i)| {
            // the last commands of a list come out together
            let last = self.form[i].lead + MORE_MIN >= self.known.groups[i].items.len();
            if last { self.stage(i, Stage::Collapsed) } else { self.one_more(i) }
        })
    }

    /// The buttons of group `i` by use: daily rank (none: `u8::MAX`), then priority.
    fn keys(&self, i: usize) -> Vec<(u8, u8)> {
        let items = &self.known.groups[i].items;
        let mut keys: Vec<(u8, u8)> = items.iter().map(|it| (it.daily.unwrap_or(u8::MAX), it.priority)).collect();
        keys.sort_unstable();
        keys
    }

    /// The most used command that waits in the "More" list of group `i`.
    fn waiting(&self, i: usize) -> Option<(u8, u8)> {
        if self.form[i].stage == Stage::Collapsed {
            return None;
        }
        self.keys(i).get(self.form[i].lead).copied()
    }

    /// A command that waits takes the room back from the less important groups that show a less
    /// used one; such a group folds as far as needed, never past its daily commands.
    /// With `keep_ties`, a group that keeps ties gives only a button used less than the waiting one.
    fn reclaim(&mut self, floor: &[usize], keep_ties: bool) {
        let groups = self.known.groups;
        let Some(first) = groups.iter().map(GroupIn::priority).min() else { return };
        let keep = |g: &GroupIn| g.items.iter().filter(|it| it.daily.is_some()).count().max(1);
        // buttons the group can give down to and still have a "More" list
        let after = |g: &GroupIn, lead: usize| (lead.saturating_sub(1)).min(g.items.len().saturating_sub(MORE_MIN + 1));
        let mut order = shrink_order(groups);
        order.retain(|&i| !groups[i].low_use);
        'again: loop {
            let mut waiting: Vec<((u8, u8), u8, usize)> =
                order.iter().filter_map(|&i| self.waiting(i).map(|k| (k, groups[i].priority(), i))).collect();
            waiting.sort_unstable();
            for (key, priority, a) in waiting {
                let (form, widths) = (self.form.clone(), self.widths.clone());
                let Form { stage, lead } = self.form[a];
                // less important groups that show a command less used than the waiting one
                let give: Vec<usize> = (0..groups.len())
                    .filter(|&b| {
                        let (g, f) = (&groups[b], self.form[b]);
                        g.priority() > priority
                            && g.priority() != first
                            && self.keys(b).iter().take(f.lead).any(|k| k.0 == u8::MAX && *k > key)
                    })
                    .collect();
                loop {
                    let donor = (give.iter().copied())
                        .filter_map(|b| {
                            let (g, f) = (&groups[b], self.form[b]);
                            if f.stage == Stage::Collapsed {
                                return None;
                            }
                            // a rarely used group is whole or one drop-down, never in between
                            let (less, shown) = if g.low_use {
                                (Form { stage: Stage::Collapsed, lead: f.lead }, 0)
                            } else {
                                let n = after(g, f.lead);
                                (Form { stage: f.stage, lead: n }, n)
                            };
                            let keys = self.keys(b);
                            // daily commands are never given
                            let spare = keys.get(shown).is_some_and(|k| k.0 == u8::MAX && (!keep_ties || !g.keeps_tie || *k > key));
                            let room = if g.low_use {
                                floor[b] == 0 && self.known.get(b, less) < self.widths[b]
                            } else {
                                shown >= keep(g).max(floor[b]) && shown < f.lead
                            };
                            let last = *keys.get(f.lead.checked_sub(1)?)?;
                            (spare && room).then_some((last, g.priority(), b, less))
                        })
                        .max_by_key(|d| (d.0, d.1, d.2));
                    let Some((_, _, b, less)) = donor else { break };
                    self.form[b] = less;
                    self.widths[b] = self.known.get(b, less);
                    let done = if lead + 1 + MORE_MIN > groups[a].items.len() {
                        self.stage(a, Stage::Collapsed)
                    } else {
                        self.take(a, Form { stage, lead: lead + 1 })
                    };
                    if done {
                        self.open();
                        continue 'again;
                    }
                }
                (self.form, self.widths) = (form, widths);
            }
            return;
        }
    }

    /// One button more beside the "More" list.
    fn one_more(&mut self, i: usize) -> bool {
        let Form { stage, lead } = self.form[i];
        stage != Stage::Collapsed
            && lead + MORE_MIN < self.known.groups[i].items.len()
            && self.take(i, Form { stage, lead: lead + 1 })
    }

    fn widen(&mut self, i: usize) {
        let (g, now, stage) = (&self.known.groups[i], self.form[i], Stage::Wide);
        if self.min != Stage::Full || g.items.iter().all(|it| it.daily.is_none()) {
            return;
        }
        if !self.take(i, Form { stage, lead: g.items.len() }) && now.stage == Stage::Full {
            self.take(i, Form { stage, lead: now.lead });
        }
    }

    /// A group shown whole goes back to the first stage that fits.
    fn enlarge(&mut self, i: usize) {
        if !self.folded(i) {
            self.stage(i, self.form[i].stage);
        }
    }

    fn take(&mut self, i: usize, f: Form) -> bool {
        let w = self.known.get(i, f);
        let fits = self.known.fits(total(&self.widths, self.known.m) - self.widths[i] + w, self.avail);
        if fits {
            self.form[i] = f;
            self.widths[i] = w;
        }
        fits
    }

    fn folded(&self, i: usize) -> bool {
        self.form[i].stage == Stage::Collapsed || self.form[i].lead < self.known.groups[i].items.len()
    }

    /// The main commands keep their large buttons at `s`: rare ones go into "More" before that.
    fn rich(&self, i: usize, s: Stage) -> bool {
        self.min > Stage::Full || self.known.groups[i].main_large(s)
    }

    /// All buttons of group `i` at the first stage before `end` that fits.
    fn stage(&mut self, i: usize, end: Stage) -> bool {
        let lead = self.known.groups[i].items.len();
        let (min, groups, now) = (self.min, self.known.groups, self.form[i].stage);
        let rich = now != Stage::Collapsed && self.rich(i, now);
        let stages: Vec<Stage> = (Stage::ALL.into_iter())
            .filter(|&s| s < end && groups[i].allows_from(s, min) && (!rich || self.rich(i, s)))
            .collect();
        (stages.into_iter())
            .any(|stage| self.take(i, Form { stage, lead }))
    }

    /// Opens a folded group when all of it fits.
    fn whole(&mut self, i: usize) {
        if self.folded(i) {
            self.stage(i, Stage::Collapsed);
        }
    }

    /// The `n` most used buttons of a folded group, the rest in its "More" list; false when the
    /// room ended before the last of them.
    fn lead(&mut self, i: usize, n: usize) -> bool {
        let len = self.known.groups[i].items.len();
        if n == 0 || !self.folded(i) {
            return true;
        }
        if n + MORE_MIN > len {
            return self.stage(i, Stage::Collapsed);
        }
        let have = if self.form[i].stage == Stage::Collapsed { 0 } else { self.form[i].lead };
        let stage = if have == 0 { self.min } else { self.form[i].stage };
        (have + 1..=n).all(|lead| self.take(i, Form { stage, lead }))
    }

    /// The `n` most used buttons of a folded group in the narrowest labelled form.
    fn narrowest(&mut self, i: usize, n: usize) -> bool {
        let len = self.known.groups[i].items.len();
        let lead = if n + MORE_MIN > len { len } else { n };
        if !self.folded(i) {
            return true;
        }
        let (min, known) = (self.min, self.known);
        // two large buttons can be narrower than one above a small one
        let forms = Stage::ALL.into_iter().filter(|&s| {
            (s >= min || min == Stage::Full) && s != Stage::Collapsed && known.groups[i].allows(s)
        });
        let narrow = forms
            .map(|stage| Form { stage, lead })
            .min_by(|a, b| known.get(i, *a).total_cmp(&known.get(i, *b)));
        narrow.is_some_and(|f| self.take(i, f))
    }

    /// The buttons a partly shown group has, at the first stage that fits.
    fn enlarge_lead(&mut self, i: usize) {
        let now = self.form[i];
        if now.stage == Stage::Collapsed {
            return;
        }
        let (min, groups) = (self.min, self.known.groups);
        Stage::ALL
            .into_iter()
            .filter(|&s| s >= min && s < now.stage && groups[i].allows(s))
            .any(|stage| self.take(i, Form { stage, lead: now.lead }));
    }
}

/// Groups `[..n]` that fit beside the trailing menu.
fn fitting(known: &Widths, widths: &[f32], avail: f32) -> usize {
    let m = known.m;
    let mut used = 0.0;
    let mut n = 0;
    for (i, w) in widths.iter().enumerate() {
        let next = used + if i > 0 { m.group_gap } else { 0.0 } + w;
        if !known.fits(next + m.overflow_w + m.group_gap, avail) {
            break;
        }
        used = next;
        n = i + 1;
    }
    n
}

/// Frames and buttons of groups `[..overflow_from]` at their stages, left to right.
fn place(
    groups: &[GroupIn],
    Plan { form, step, overflow_from }: &Plan,
    m: &Metrics,
) -> Layout {
    let overflow_from = *overflow_from;
    let mut out = Vec::new();
    let mut x = 0.0;
    for (i, g) in groups.iter().enumerate().take(overflow_from) {
        let (w, items, collapsed_rect, more) = group_form(g, form[i], m);
        let shift = vec2(x, 0.0);
        out.push(GroupOut {
            stage: form[i].stage,
            step: step[i].max(form[i].stage),
            x,
            w,
            items: items
                .into_iter()
                .map(|p| Placed {
                    rect: p.rect.translate(shift),
                    ..p
                })
                .collect(),
            collapsed_rect: collapsed_rect.map(|r| r.translate(shift)),
            more: more.map(|r| r.translate(shift)),
        });
        x += w + m.group_gap;
    }
    let width = (x - m.group_gap).max(0.0);
    Layout {
        groups: out,
        overflow_from,
        width,
    }
}

/// Split buttons remember the variant last chosen from the caret menu; the main part runs it.
#[derive(Clone, Debug, Default)]
pub struct SplitState {
    last: HashMap<String, String>,
    /// Commands whose caret lists the project's types (wall, door, window) even without variants.
    pub typed: std::collections::HashSet<String>,
}

impl SplitState {
    /// A state whose `ids` list types in their caret menu.
    pub fn with_typed(ids: &[&str]) -> Self {
        Self { typed: ids.iter().map(|s| s.to_string()).collect(), ..Self::default() }
    }
    /// The button has a caret: it has variants or lists types.
    pub fn is_split(&self, id: &str, variants: &[String]) -> bool {
        !variants.is_empty() || self.typed.contains(id)
    }
    /// Command the main part runs: the remembered variant while it is still offered, else the
    /// parent itself.
    pub fn current<'a>(&'a self, parent: &'a str, variants: &[String]) -> &'a str {
        match self.last.get(parent) {
            Some(v) if variants.iter().any(|x| x == v) => v.as_str(),
            _ => parent,
        }
    }
    /// Records a pick from the caret menu; the parent itself resets the memory, and so does a
    /// `once` command (its definition says a pick must never repeat unasked). Unknown ids
    /// change nothing and return false.
    pub fn choose(&mut self, parent: &str, picked: &str, variants: &[String], once: bool) -> bool {
        if picked == parent || (variants.iter().any(|x| x == picked) && once) {
            self.last.remove(parent);
            true
        } else if variants.iter().any(|x| x == picked) {
            self.last.insert(parent.to_string(), picked.to_string());
            true
        } else {
            false
        }
    }
    /// Caret menu entries: the parent first, then its variants in json order.
    pub fn menu<'a>(parent: &'a str, variants: &'a [String]) -> Vec<&'a str> {
        std::iter::once(parent)
            .chain(variants.iter().map(String::as_str))
            .collect()
    }
}

/// Key tips of one level, all `len` characters long (so none is a prefix of another): the
/// preferred tip when it is free (a command's mnemonic), else letters taken from `hint` in order,
/// else the first free combination.
pub fn assign_tips(len: usize, items: &[(Option<&str>, &str)]) -> Vec<String> {
    const ALPHA: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ123456789";
    let mut taken: Vec<String> = Vec::new();
    let ok = |t: &str, taken: &[String]| {
        t.chars().count() == len
            && t.chars().all(|c| ALPHA.contains(c))
            && !taken.iter().any(|x| x == t)
    };
    for (pref, hint) in items {
        let mut cands: Vec<String> = Vec::new();
        if let Some(p) = pref {
            cands.push(p.to_ascii_uppercase());
        }
        let letters: Vec<char> = hint
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if let Some(&first) = letters.first() {
            if len == 1 {
                cands.extend(letters.iter().map(|c| c.to_string()));
            } else {
                // initials of words first, then the first letter with each later one
                let initials: String = hint
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter_map(|w| w.chars().next())
                    .map(|c| c.to_ascii_uppercase())
                    .take(len)
                    .collect();
                cands.push(initials);
                cands.extend(letters[1..].iter().map(|c| format!("{first}{c}")));
                cands.extend(ALPHA.chars().map(|c| format!("{first}{c}")));
            }
        }
        let pick = cands
            .into_iter()
            .find(|t| ok(t, &taken))
            .or_else(|| combos(ALPHA, len).find(|t| ok(t, &taken)))
            .unwrap_or_default();
        taken.push(pick);
    }
    taken
}

fn combos(alpha: &'static str, len: usize) -> Box<dyn Iterator<Item = String>> {
    if len <= 1 {
        Box::new(alpha.chars().map(|c| c.to_string()))
    } else {
        Box::new(alpha.chars().flat_map(move |c| {
            combos(alpha, len - 1).map(move |rest| format!("{c}{rest}"))
        }))
    }
}

/// Key tip level: Alt shows tab letters, a tab letter opens its tab and shows command letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TipLevel {
    #[default]
    Off,
    Tabs,
    Commands,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipHit {
    /// Typed so far is the start of a tip.
    Pending,
    /// Tip `i` is complete.
    Hit(usize),
    /// No tip starts like this; the typed text is dropped.
    Miss,
}

#[derive(Clone, Debug, Default)]
pub struct KeyTips {
    pub level: TipLevel,
    pub typed: String,
    alt_down: bool,
    alt_solo: bool,
}

impl KeyTips {
    pub fn active(&self) -> bool {
        self.level != TipLevel::Off
    }
    /// Feeds the Alt state of a frame and whether any other key or button went down; Alt pressed
    /// and released alone toggles the tips. Returns true when it toggled.
    pub fn alt(&mut self, alt_now: bool, other_pressed: bool) -> bool {
        let mut toggled = false;
        if alt_now && !self.alt_down {
            self.alt_solo = !other_pressed;
        } else if alt_now && other_pressed {
            self.alt_solo = false;
        } else if !alt_now && self.alt_down && self.alt_solo {
            self.level = if self.active() {
                TipLevel::Off
            } else {
                TipLevel::Tabs
            };
            self.typed.clear();
            toggled = true;
        }
        self.alt_down = alt_now;
        toggled
    }
    /// One typed character against the tips of the current level.
    pub fn feed(&mut self, c: char, tips: &[String]) -> TipHit {
        self.typed.push(c.to_ascii_uppercase());
        if let Some(i) = tips.iter().position(|t| *t == self.typed) {
            self.typed.clear();
            return TipHit::Hit(i);
        }
        if tips.iter().any(|t| t.starts_with(&self.typed)) {
            TipHit::Pending
        } else {
            self.typed.clear();
            TipHit::Miss
        }
    }
    /// Esc: half-typed tip first, then one level up.
    pub fn escape(&mut self) {
        if !self.typed.is_empty() {
            self.typed.clear();
            return;
        }
        self.level = match self.level {
            TipLevel::Commands => TipLevel::Tabs,
            _ => TipLevel::Off,
        };
    }
    pub fn off(&mut self) {
        self.level = TipLevel::Off;
        self.typed.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(size: Size, prio: u8, label_w: f32) -> ItemIn {
        let m = Metrics::default();
        ItemIn {
            size,
            priority: prio,
            daily: None,
            split: false,
            label_w,
            large_w: wrap2(&[label_w], 4.0, false, &m).w,
        }
    }

    fn grp(items: Vec<ItemIn>) -> GroupIn {
        GroupIn {
            keeps_tie: false,
            title_w: 40.0,
            launcher: false,
            collapsed_w: 40.0,
            low_use: GroupIn::is_low_use(&items),
            items,
        }
    }

    #[test]
    fn balanced_two_lines() {
        let m = Metrics::default();
        // short: one line
        let w = wrap2(&[30.0], 3.0, false, &m);
        assert_eq!((w.lines(), w.w), (1, 30.0));
        // greedy would put 3 words on line 1; balanced splits 40+3+20 | 40
        let w = wrap2(&[40.0, 20.0, 40.0], 3.0, false, &m);
        assert_eq!((w.split, w.line1, w.line2), (2, 63.0, 40.0));
        // two words: one per line
        let w = wrap2(&[50.0, 30.0], 3.0, false, &m);
        assert_eq!((w.split, w.w), (1, 50.0));
        // split button: caret after line 2, or alone under one line
        let w = wrap2(&[50.0, 45.0], 3.0, true, &m);
        assert_eq!(w.w, 45.0 + m.caret_w);
        let w = wrap2(&[30.0], 3.0, true, &m);
        assert_eq!(w.w, 30.0);
    }

    #[test]
    fn stacks_three_high_without_mixing() {
        use Size::*;
        let cols = columns(&[Large, Medium, Medium, Medium, Medium, Small, Small, Large], 3);
        let shape: Vec<(Size, usize)> = cols.iter().map(|(s, v)| (*s, v.len())).collect();
        assert_eq!(
            shape,
            vec![(Large, 1), (Medium, 3), (Medium, 1), (Small, 2), (Large, 1)]
        );
    }

    #[test]
    fn group_steps_down_through_the_stages() {
        let m = Metrics::default();
        let g = grp(vec![
            it(Size::Large, 1, 30.0),
            it(Size::Large, 3, 50.0),
            it(Size::Medium, 5, 70.0),
            it(Size::Medium, 5, 40.0),
            it(Size::Small, 7, 40.0),
        ]);
        let gs = vec![g];
        let mut seen = vec![];
        for avail in (0..400).rev().step_by(4) {
            let l = layout(&gs, avail as f32, Stage::Full, &m);
            assert!(l.width <= avail as f32, "avail {avail}: {}", l.width);
            seen.push(l.groups.first().map(|g| g.stage));
        }
        assert!(seen.contains(&Some(Stage::Hero)) && seen.contains(&Some(Stage::Collapsed)));
        // a group never drops its captions; it collapses into its labelled menu
        assert!(!seen.contains(&Some(Stage::IconOnly)), "{seen:?}");
    }

    #[test]
    fn collapse_order_least_important_first() {
        let m = Metrics::default();
        let hero = grp(vec![it(Size::Large, 1, 30.0), it(Size::Large, 1, 30.0)]);
        let side = grp(vec![
            it(Size::Large, 4, 40.0),
            it(Size::Medium, 6, 60.0),
            it(Size::Medium, 6, 60.0),
        ]);
        let tail = grp(vec![
            it(Size::Medium, 8, 80.0),
            it(Size::Medium, 8, 80.0),
            it(Size::Medium, 8, 80.0),
            it(Size::Medium, 8, 80.0),
        ]);
        let gs = vec![hero, tail, side];
        assert_eq!(shrink_order(&gs), vec![1, 2, 0]);
        let full = layout(&gs, 10_000.0, Stage::Full, &m);
        assert!(full.groups.iter().all(|g| g.stage == Stage::Full));
        let mut prev: Vec<Stage> = vec![Stage::Full; 3];
        let mut w = full.width;
        while w > 0.0 {
            w -= 8.0;
            let l = layout(&gs, w, Stage::Full, &m);
            let st: Vec<Stage> = (0..3)
                .map(|i| l.groups.get(i).map_or(Stage::Collapsed, |g| g.step))
                .collect();
            // narrower never un-collapses anything
            for i in 0..3 {
                assert!(st[i] >= prev[i], "w {w}: {st:?} after {prev:?}");
            }
            // the hero group is never further along than the less important ones
            assert!(st[0] <= st[1] && st[0] <= st[2], "w {w}: {st:?}");
            if l.overflow_from == 3 {
                assert!(l.width <= w, "w {w}: {}", l.width);
            }
            prev = st;
        }
    }

    #[test]
    fn a_group_with_free_rows_stands_in_the_middle_of_the_band() {
        let m = Metrics::default();
        let tops = |items: Vec<ItemIn>| -> Vec<f32> {
            group_at(&grp(items), Stage::Full, &m).1.iter().map(|p| p.rect.top()).collect()
        };
        let med = || it(Size::Medium, 5, 60.0);
        assert_eq!(tops(vec![med()]), [m.row_h]);
        assert_eq!(tops(vec![med(), med()]), [0.5 * m.row_h, 1.5 * m.row_h]);
        assert_eq!(tops(vec![med(), med(), med()]), [0.0, m.row_h, 2.0 * m.row_h]);
        // beside a large button or a full column the rows start at the top
        assert_eq!(tops(vec![it(Size::Large, 1, 30.0), med()]), [0.0, 0.0]);
        assert_eq!(tops(vec![med(), med(), med(), med()])[3], 0.0);
    }

    /// The "More" list is a row of its group: it moves with the buttons and never lies on one.
    #[test]
    fn the_more_list_moves_with_the_rows_of_its_group() {
        let m = Metrics::default();
        for n in 2..9 {
            let g = grp((0..n).map(|_| it(Size::Medium, 5, 60.0)).collect());
            for lead in 1..n {
                let (_, placed, _, more) = group_form(&g, Form { stage: Stage::Full, lead }, &m);
                let more = more.expect("a list");
                assert!(more.bottom() <= m.rows as f32 * m.row_h + 0.01, "{lead} of {n}: {more:?}");
                for p in &placed {
                    let o = p.rect.intersect(more);
                    assert!(o.width() <= 0.0 || o.height() <= 0.0, "{lead} of {n}: {:?} on {more:?}", p.rect);
                }
            }
        }
    }

    #[test]
    fn the_overflow_label_ends_before_its_arrow() {
        let m = Metrics::default();
        for label_w in [20.0, 57.3, 64.0, 120.0] {
            let w = overflow_width(label_w, &m);
            assert!(w >= m.overflow_w && OVERFLOW_PAD_L + label_w <= w - m.caret_w, "{label_w}: {w}");
        }
    }

    #[test]
    fn hero_stays_large_longest() {
        let m = Metrics::default();
        let g = grp(vec![it(Size::Large, 1, 30.0), it(Size::Large, 3, 30.0)]);
        let (_, p, _) = group_at(&g, Stage::Hero, &m);
        assert_eq!((p[0].size, p[1].size), (Size::Large, Size::Medium));
        let (_, p, _) = group_at(&g, Stage::NoLarge, &m);
        assert_eq!(p[0].size, Size::Medium);
    }

    #[test]
    fn small_buttons_get_labels_while_there_is_room() {
        let m = Metrics::default();
        let g = grp(vec![
            it(Size::Large, 2, 40.0),
            it(Size::Small, 7, 50.0),
            it(Size::Small, 7, 50.0),
        ]);
        let sizes = |s: Stage| -> Vec<Size> { group_at(&g, s, &m).1.iter().map(|p| p.size).collect() };
        assert_eq!(sizes(Stage::Full), vec![Size::Large, Size::Medium, Size::Medium]);
        assert_eq!(sizes(Stage::Bare), vec![Size::Large, Size::Small, Size::Small]);
        assert!(group_at(&g, Stage::Bare, &m).0 < group_at(&g, Stage::Full, &m).0);
        let gs = vec![g];
        let wide = layout(&gs, 10_000.0, Stage::Full, &m);
        assert_eq!(wide.groups[0].stage, Stage::Full);
        // small-buttons mode never promotes
        let small = layout(&gs, 10_000.0, Stage::NoLarge, &m);
        assert!(small.groups[0].items.iter().all(|p| p.size != Size::Medium || p.item == 0));
        // narrowing: labels go first, the large button keeps its size
        let need = wide.width;
        let l = layout(&gs, need - 1.0, Stage::Full, &m);
        let g0 = &l.groups[0];
        assert_eq!(g0.stage, Stage::Bare);
        assert_eq!(g0.items[0].size, Size::Large);
        assert!(g0.items[1..].iter().all(|p| p.size == Size::Small));
    }

    /// A rare group takes no room a group in use needs: it is open beside a reduced one only
    /// where folding it would not make the other whole, or would for less than [`CALM`] points.
    #[test]
    fn low_use_group_collapses_before_any_label_goes() {
        let m = Metrics::default();
        let main = grp(vec![
            it(Size::Large, 1, 40.0),
            it(Size::Small, 7, 50.0),
            it(Size::Small, 7, 50.0),
        ]);
        let rare = grp(vec![
            it(Size::Medium, 6, 60.0),
            it(Size::Medium, 7, 60.0),
            it(Size::Small, 8, 60.0),
        ]);
        assert!(!main.low_use && rare.low_use);
        let gs = vec![main, rare];
        let wide = layout(&gs, 10_000.0, Stage::Full, &m);
        assert!(wide.groups.iter().all(|g| g.stage == Stage::Full));
        let mut collapsed = false;
        let mut w = wide.width;
        while w > 0.0 {
            w -= 3.0;
            let l = layout(&gs, w, Stage::Full, &m);
            if l.overflow_from < 2 {
                break;
            }
            // the low-use group is never icon-only, whatever the width
            assert!(matches!(l.groups[1].stage, Stage::Full | Stage::Collapsed), "w {w}");
            collapsed |= l.groups[1].stage == Stage::Collapsed;
            if l.groups[0].stage > Stage::Full && l.groups[1].stage == Stage::Full {
                let whole = group_at(&gs[0], Stage::Full, &m).0;
                let folded = group_at(&gs[1], Stage::Collapsed, &m).0;
                assert!(whole + m.group_gap + folded > w - CALM, "w {w}: label lost first");
            }
        }
        assert!(collapsed);
    }

    /// Point by point over all widths: nothing overflows the band, no folded group would fit, and
    /// none returns to the form it had a few points before.
    #[test]
    fn a_ladder_fits_and_does_not_flicker() {
        let m = Metrics::default();
        let gs: Vec<GroupIn> = (0..7u8)
            .map(|g| {
                let button = |i: u8| {
                    let size = if i == 0 { Size::Large } else { Size::Medium };
                    it(size, 1 + (g + i) % 6, 30.0 + ((u32::from(g) * 31 + u32::from(i) * 17) % 47) as f32)
                };
                grp((0..3 + g % 4 * 2).map(button).collect())
            })
            .collect();
        let ladder = Ladder::new(&gs, Stage::Full, &m);
        let mut runs: Vec<Vec<((Stage, usize), f32)>> = vec![vec![]; gs.len()];
        for w in (0..12_000).map(|w| w as f32 * 0.25) {
            let l = ladder.at(&gs, w, &m);
            if w % 250.0 == 0.0 {
                assert_eq!(l, layout(&gs, w, Stage::Full, &m), "w {w}");
            }
            if l.overflow_from < gs.len() {
                continue;
            }
            assert!(l.width <= w, "w {w}: {}", l.width);
            for (i, g) in l.groups.iter().enumerate() {
                if g.items.len() < gs[i].items.len() {
                    for s in Stage::ALL.into_iter().filter(|&s| s != Stage::Collapsed && gs[i].allows(s)) {
                        let need = group_at(&gs[i], s, &m).0 - g.w;
                        assert!(l.width + need > w, "w {w}: group {i} folded, {s:?} fits");
                    }
                }
                let now = (g.stage, g.items.len());
                if runs[i].last().is_some_and(|r| r.0 == now) {
                    continue;
                }
                if let [.., before, (_, since)] = runs[i][..] {
                    assert!(before.0 != now || w - since > CALM, "w {w}: group {i} back at {now:?}");
                }
                runs[i].push((now, w));
            }
        }
        assert!(runs.iter().all(|r| r.len() > 1));
    }

    /// Daily commands take the small labelled form and stay outside while the others, of their
    /// own group or another, are in the "More" lists.
    #[test]
    fn daily_commands_go_into_the_more_list_last() {
        let m = Metrics::default();
        let group = |first: u8| {
            let button = |i: u8| ItemIn {
                daily: (i < 2).then_some(first + i),
                ..it(if i < 2 { Size::Large } else { Size::Medium }, 2 + i % 3, 60.0)
            };
            grp((0..8).map(button).collect())
        };
        let gs = vec![group(0), group(2)];
        let whole = layout(&gs, 10_000.0, Stage::Full, &m).width;
        let small = Form { stage: Stage::NoLarge, lead: 2 };
        let least = gs.iter().map(|g| group_form(g, small, &m).0).sum::<f32>() + m.group_gap;
        assert!(least < whole);
        let (mut large, mut medium) = (false, false);
        for w in (least as usize + 1)..=(whole as usize + 1) {
            let l = layout(&gs, w as f32, Stage::Full, &m);
            for g in &l.groups {
                for i in 0..2 {
                    let p = g.items.iter().find(|p| p.item == i).unwrap_or_else(|| panic!("w {w}: {i} hidden"));
                    large |= p.size == Size::Large;
                    medium |= p.size == Size::Medium;
                }
            }
        }
        assert!(large && medium, "both forms are used");
    }

    #[test]
    fn small_mode_starts_without_large() {
        let m = Metrics::default();
        let gs = vec![grp(vec![it(Size::Large, 1, 30.0), it(Size::Medium, 5, 30.0)])];
        let l = layout(&gs, 10_000.0, Stage::NoLarge, &m);
        assert!(l.groups[0].items.iter().all(|p| p.size != Size::Large));
    }

    #[test]
    fn overflow_when_nothing_else_helps() {
        let m = Metrics::default();
        let gs: Vec<GroupIn> = (0..6)
            .map(|_| grp(vec![it(Size::Medium, 5, 60.0), it(Size::Medium, 5, 60.0)]))
            .collect();
        let l = layout(&gs, 200.0, Stage::Full, &m);
        assert!(l.overflow_from < 6);
        assert!(l.width + m.group_gap + m.overflow_w <= 200.0, "{}", l.width);
    }

    #[test]
    fn split_remembers_the_last_variant() {
        let vars = vec!["arch.wall_room".to_string(), "arch.curtain_wall".to_string()];
        let mut s = SplitState::default();
        assert_eq!(s.current("arch.wall", &vars), "arch.wall");
        assert!(s.choose("arch.wall", "arch.curtain_wall", &vars, false));
        assert_eq!(s.current("arch.wall", &vars), "arch.curtain_wall");
        assert!(!s.choose("arch.wall", "arch.door", &vars, false));
        assert_eq!(s.current("arch.wall", &vars), "arch.curtain_wall");
        // a variant that is no longer offered falls back to the parent
        assert_eq!(s.current("arch.wall", &vars[..1]), "arch.wall");
        assert!(s.choose("arch.wall", "arch.wall", &vars, false));
        assert_eq!(s.current("arch.wall", &vars), "arch.wall");
        assert_eq!(
            SplitState::menu("arch.wall", &vars),
            vec!["arch.wall", "arch.wall_room", "arch.curtain_wall"]
        );
    }

    #[test]
    fn key_tips_unique_and_prefix_free() {
        let tabs = assign_tips(
            1,
            &[
                (None, "arch"),
                (None, "struct"),
                (None, "systems"),
                (None, "annotate"),
                (None, "modify"),
                (None, "view"),
                (None, "manage"),
                (None, "data"),
                (None, "erp"),
                (None, "mass"),
            ],
        );
        assert_eq!(tabs[..3], ["A", "S", "Y"]);
        let cmds = assign_tips(
            2,
            &[
                (Some("WA"), "wall"),
                (Some("WA"), "wall_room"),
                (None, "door"),
                (None, "door frame"),
                (Some("x"), "x"),
            ],
        );
        assert_eq!(cmds[..3], ["WA", "WR", "DO"]);
        assert_eq!(cmds[3], "DF");
        for set in [&tabs, &cmds] {
            for (i, a) in set.iter().enumerate() {
                assert!(!a.is_empty());
                for b in &set[i + 1..] {
                    assert!(a != b && !b.starts_with(a.as_str()), "{set:?}");
                }
            }
        }
    }

    #[test]
    fn key_tips_flow() {
        let mut t = KeyTips::default();
        // Alt with another key is a shortcut, not the tips
        assert!(!t.alt(true, false));
        assert!(!t.alt(true, true));
        assert!(!t.alt(false, false));
        assert!(!t.active());
        // Alt alone shows the tab letters
        t.alt(true, false);
        assert!(t.alt(false, false));
        assert_eq!(t.level, TipLevel::Tabs);
        let tips = vec!["WA".to_string(), "WR".to_string(), "DO".to_string()];
        assert_eq!(t.feed('w', &tips), TipHit::Pending);
        assert_eq!(t.feed('r', &tips), TipHit::Hit(1));
        assert_eq!(t.feed('q', &tips), TipHit::Miss);
        assert!(t.typed.is_empty());
        t.level = TipLevel::Commands;
        t.feed('d', &tips);
        t.escape();
        assert_eq!((t.level, t.typed.as_str()), (TipLevel::Commands, ""));
        t.escape();
        assert_eq!(t.level, TipLevel::Tabs);
        t.escape();
        assert_eq!(t.level, TipLevel::Off);
        // Alt alone again while shown hides them
        t.alt(true, false);
        t.alt(false, false);
        t.alt(true, false);
        assert!(t.alt(false, false));
        assert!(!t.active());
    }
}
