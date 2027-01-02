// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Favourite rows of the Properties. A pinned row moves into a block under "Find property" and is
//! drawn there instead of in its section, with the same code, so it edits, undoes and shows
//! "varies" as before. A closed section runs unseen for its pinned rows, see [`super::rows_of`].
//!
//! A pin is `section>row`: catalog keys, never shown texts, or `=name` for a name a person gave.

use ddc_ui::theme::space;
use egui::{self, Id, Rect};
use std::collections::HashSet;

/// The margin the panel keeps beside its rows.
const GUTTER: f32 = space::MD;
/// The button reaches this far over the start of the name.
const OVER: f32 = 3.0;
const PINNED_ROW: &str = "ddc.kv.pinned";

/// A pin as this frame compares it: with the texts of the current language.
struct Pin {
    raw: String,
    section: String,
    title: String,
    own: Option<String>,
    name: String,
}

/// The row whose name is drawn next.
#[derive(Clone, Default, PartialEq)]
struct Row {
    /// Its place in the pins; none: the row can be pinned.
    pin: Option<usize>,
    section: String,
    title: String,
    name: String,
    own: Option<String>,
}

/// Where the focus goes in the frame after a Tab that left `from`.
#[derive(Clone, Copy)]
struct Go {
    from: Id,
    /// Only when egui put it here.
    at: Option<Id>,
    to: Id,
}

/// What one frame leaves for the next.
#[derive(Clone, Default)]
struct Memo {
    /// Height of the block.
    h: f32,
    /// Pins whose own section was there: a row of that name elsewhere stays where it is.
    exact: Vec<String>,
    /// Tab stops of the layer as they are drawn, and as a person reads them.
    drawn: Vec<Id>,
    read: Vec<Id>,
    go: Option<Go>,
    /// The row to pin: its catalog key is noted while it is drawn again.
    ask: Option<Row>,
}

#[derive(Default)]
struct Pass {
    pins: Vec<Pin>,
    done: Vec<bool>,
    exact: Vec<bool>,
    memo: Memo,
    block: Option<egui::Ui>,
    layer: Option<egui::LayerId>,
    kw: f32,
    top: f32,
    rows: usize,
    /// Tab stops drawn above the block.
    above: usize,
    /// Tab left the last stop of the frame: egui gives the focus to the next one drawn, so it
    /// is put right once the rows are there.
    moved: Option<Id>,
    section: (String, String),
    seen: HashSet<(String, String)>,
    own: Option<String>,
    row: Option<Row>,
    ask: Option<Row>,
    out: Option<Vec<String>>,
}

thread_local! {
    static PASS: std::cell::RefCell<Option<Pass>> = const { std::cell::RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Pass) -> R) -> Option<R> {
    PASS.with(|p| p.borrow_mut().as_mut().map(f))
}

fn memo_id() -> Id {
    Id::new("ddc.props.pins")
}

fn enc(s: &str) -> String {
    s.replace('%', "%25").replace('|', "%7C").replace('\n', "%0A").replace('\r', "%0D")
}

fn dec(s: &str) -> String {
    s.replace("%0D", "\r").replace("%0A", "\n").replace("%7C", "|").replace("%25", "%")
}

fn read_pin(raw: &str) -> Pin {
    let (section, row) = raw.split_once('>').unwrap_or(("", raw));
    let own = row.strip_prefix('=').map(dec);
    Pin {
        raw: raw.to_owned(),
        section: section.to_owned(),
        title: if section.is_empty() { String::new() } else { crate::tr(section, &[]) },
        name: own.clone().unwrap_or_else(|| crate::tr(row, &[])),
        own,
    }
}

fn write_pin(r: &Row) -> String {
    let row = match &r.own {
        Some(n) => format!("={}", enc(n)),
        None => crate::key_of_text(&r.name).unwrap_or_else(|| format!("={}", enc(&r.name))),
    };
    // a section without a key of its own goes by its title
    let section = match r.section == r.title {
        true => crate::key_of_text(&r.title).unwrap_or_default(),
        false => r.section.clone(),
    };
    format!("{}>{row}", section.replace(['>', '|', '\n'], " "))
}

/// The stop that came after `last` in the frame before, round to the first one from the end.
fn after(ctx: &egui::Context, layer: egui::LayerId, last: Id) -> Option<Id> {
    let stop = |w: &&egui::WidgetRect| w.enabled && w.sense.is_focusable();
    let all: Vec<Id> = ctx.viewport(|v| v.prev_pass.widgets.get_layer(layer).filter(stop).map(|w| w.id).collect());
    let i = all.iter().position(|x| *x == last)?;
    all.get(i + 1).or(all.first()).copied()
}

fn stops(ctx: &egui::Context, layer: egui::LayerId) -> Vec<(Id, Rect)> {
    let stop = |w: &&egui::WidgetRect| w.enabled && w.sense.is_focusable();
    ctx.viewport(|v| v.this_pass.widgets.get_layer(layer).filter(stop).map(|w| (w.id, w.rect)).collect())
}

/// Draws the rows with `pins` moved into the block of [`slot`]; the new pins when a person
/// changed them.
pub fn pinning(ui: &mut egui::Ui, pins: &[String], add: impl FnOnce(&mut egui::Ui)) -> Option<Vec<String>> {
    let mut memo: Memo = ui.data(|d| d.get_temp(memo_id())).unwrap_or_default();
    let ask = memo.ask.take();
    ddc_ui::i18n::note_texts(ask.is_some());
    let n = pins.len();
    let pass = Pass {
        pins: pins.iter().map(|p| read_pin(p)).collect(),
        done: vec![false; n],
        exact: vec![false; n],
        memo,
        ask,
        ..Default::default()
    };
    let outer = PASS.with(|p| p.borrow_mut().replace(pass));
    add(ui);
    let pass = PASS.with(|p| std::mem::replace(&mut *p.borrow_mut(), outer));
    ddc_ui::i18n::note_texts(false);
    let mut pass = pass?;
    if let Some(to) = pass.moved {
        ui.memory_mut(|m| m.request_focus(to));
    }
    let mut memo = std::mem::take(&mut pass.memo);
    let mut h = 0.0;
    let mut block = Rect::NOTHING;
    if let Some(mut b) = pass.block.take().filter(|_| pass.rows > 0) {
        b.add_space(space::XS);
        let line = b.visuals().widgets.noninteractive.bg_stroke;
        let all = b.min_rect();
        b.painter().hline(all.x_range(), all.bottom(), line);
        b.add_space(space::XS);
        block = b.min_rect();
        h = block.bottom() - pass.top;
    }
    (memo.drawn, memo.read) = Default::default();
    if let Some(layer) = pass.layer.filter(|_| pass.rows > 0) {
        let all = stops(ui.ctx(), layer);
        memo.drawn = all.iter().map(|w| w.0).collect();
        let (above, below) = all.split_at(pass.above.min(all.len()));
        let (mine, rest): (Vec<_>, Vec<_>) = below.iter().partition(|w| block.contains(w.1.center()));
        memo.read = above.iter().chain(mine).chain(rest).map(|w| w.0).collect();
    }
    let exact: Vec<String> = pass.pins.iter().zip(&pass.exact).filter(|(_, e)| **e).map(|(p, _)| p.raw.clone()).collect();
    if (h - memo.h).abs() > 0.5 || exact != memo.exact {
        ui.ctx().request_discard("pinned rows moved");
        ui.ctx().request_repaint();
    }
    (memo.h, memo.exact) = (h, exact);
    ui.data_mut(|d| d.insert_temp(memo_id(), memo));
    pass.out
}

/// Tab goes through the pinned rows where they stand, though their sections draw them later:
/// the stop is put right in the frame after the key. Call before the search field is drawn.
pub(super) fn tab(ui: &egui::Ui) {
    let ctx = ui.ctx();
    let now = ctx.memory(|m| m.focused());
    let (tab, back) = ui.input(|i| (i.key_pressed(egui::Key::Tab), i.modifiers.shift));
    let to = with(|p| {
        // unmoved focus: the field kept the key for itself
        let to = p.memo.go.take().filter(|g| now != Some(g.from) && g.at.is_none_or(|at| now == Some(at)));
        if let (true, Some(f)) = (tab, now) {
            let next = |list: &[Id]| {
                let i = list.iter().position(|x| *x == f)?;
                if back { i.checked_sub(1).map(|i| list[i]) } else { list.get(i + 1).copied() }
            };
            let (read, drawn) = (next(&p.memo.read), next(&p.memo.drawn));
            let ends = p.memo.drawn.last().copied().zip(p.memo.read.last().copied());
            p.memo.go = match (read, drawn) {
                (Some(to), _) => (read != drawn).then_some(Go { from: f, at: None, to }),
                // the last row a person reads: on to what is drawn after all rows
                (None, Some(_)) if !back => {
                    let to = ends.and_then(|(last, _)| after(ctx, ui.layer_id(), last));
                    to.map(|to| Go { from: f, at: None, to })
                }
                // back into the panel from below: at its last row, not at the last one drawn
                (None, _) if back => ends.filter(|e| e.0 != e.1).map(|(at, to)| Go { from: f, at: Some(at), to }),
                _ => None,
            };
            if p.memo.go.is_some() {
                ctx.request_repaint();
            }
        }
        to
    });
    if let Some(to) = to.flatten() {
        ctx.memory_mut(|m| m.request_focus(to.to));
        if now.is_none() {
            with(|p| p.moved = Some(to.to));
        }
        ddc_ui::widgets::note_keyboard_focus(ctx);
    }
}

/// The place of the block, under the search field; its height is that of the last frame.
pub(super) fn slot(ui: &mut egui::Ui) {
    let Some(h) = with(|p| p.memo.h) else { return };
    let room = ui.available_rect_before_wrap();
    let layout = *ui.layout();
    let mut b = ui.new_child(egui::UiBuilder::new().max_rect(room).id_salt("ddc.props.pins").layout(layout));
    super::no_gap(&mut b, super::Gap::Rows);
    let above = stops(ui.ctx(), ui.layer_id()).len();
    if h > 0.0 {
        ui.allocate_space(egui::vec2(room.width(), h));
    }
    let (kw, layer) = (super::shared_key_w(&b), b.layer_id());
    with(|p| {
        (p.kw, p.layer, p.above, p.top) = (kw, Some(layer), above, room.top());
        p.block = Some(b);
    });
}

/// The rows drawn next belong to this section.
pub(super) fn section(key: &str, title: &str) {
    with(|p| p.section = (key.to_owned(), title.to_owned()));
}

/// The row drawn next has a name a person gave: it is kept as it is, without what is shown beside it.
pub fn own_name(name: &str) {
    with(|p| p.own = Some(name.to_owned()));
}

/// Closed sections run unseen: a pinned row may be inside.
pub(super) fn any() -> bool {
    with(|p| !p.pins.is_empty()).unwrap_or(false)
}

/// True inside a row of the block.
pub(super) fn in_row(ui: &egui::Ui) -> bool {
    PASS.with(|p| p.borrow().is_some()) && ui.stack().iter().any(|s| s.tags().contains(PINNED_ROW))
}

/// Key column of the block, for a row drawn in it.
pub(super) fn key_w(ui: &egui::Ui) -> Option<f32> {
    if !in_row(ui) {
        return None;
    }
    with(|p| p.kw)
}

/// The place of row `k` in the block, with the rect its name takes above it; none: the row
/// stays in its section.
pub(super) fn take(ui: &egui::Ui, k: &str) -> Option<(egui::Ui, Option<Rect>)> {
    if k.is_empty() || in_row(ui) || super::in_mirrored_row(ui) {
        return None;
    }
    let (mut b, id, kw, first) = with(|p| {
        if p.layer != Some(ui.layer_id()) {
            return None;
        }
        let own = p.own.take();
        let (key, title) = p.section.clone();
        let mut row = Row { pin: None, section: key.clone(), title, name: k.to_owned(), own };
        let mut at = None;
        for (i, q) in p.pins.iter().enumerate() {
            let named = match (&q.own, &row.own) {
                (Some(a), Some(b)) => a == b,
                (None, Some(_)) => false,
                _ => q.name == k,
            };
            if !named {
                continue;
            }
            let here = match q.section.is_empty() {
                true => key.is_empty(),
                false => q.section == key || q.title == row.title,
            };
            p.exact[i] |= here;
            if !p.done[i] && (here || !p.memo.exact.contains(&q.raw)) && (here || at.is_none()) {
                at = Some(i);
            }
        }
        let first = p.seen.insert((key, k.to_owned()));
        let Some(i) = at else {
            if first && p.ask.as_ref() == Some(&row) {
                p.ask = None;
                let mut pins: Vec<String> = p.pins.iter().map(|q| q.raw.clone()).collect();
                let new = write_pin(&row);
                if !pins.contains(&new) {
                    pins.push(new);
                    p.out = Some(pins);
                }
            }
            // of rows with one name in one section only the first can be told again
            p.row = first.then_some(row);
            return None;
        };
        let b = p.block.take()?;
        p.done[i] = true;
        p.rows += 1;
        row.pin = Some(i);
        p.row = Some(row);
        Some((b, p.pins[i].raw.clone(), p.kw, p.rows == 1))
    })??;
    let h = super::row_h(&b);
    let c = super::weak(&b);
    if first {
        b.label(egui::RichText::new(crate::tr("props.pins.title", &[])).text_style(egui::TextStyle::Small).color(c));
    }
    let rtl = super::mirrored(&b);
    let above = kw < ddc_ui::theme::layout::PROP_KEY_MIN || super::key_galley(&b, k, kw, c).elided;
    let above = if above { h } else { 0.0 };
    let (all, _) = b.allocate_exact_size(egui::vec2(b.available_width(), above + h), egui::Sense::hover());
    let (line, rect) = all.split_top_bottom_at_y(all.top() + above);
    let side = if rtl { egui::Layout::right_to_left } else { egui::Layout::left_to_right };
    let mut tags = egui::UiStackInfo::default().with_tag_value(PINNED_ROW, ());
    if rtl {
        tags = tags.with_tag_value(super::MIRRORED_ROW, ());
    }
    let place = egui::UiBuilder::new().max_rect(rect).id_salt(id).layout(side(egui::Align::Center)).ui_stack_info(tags);
    let mut row = b.new_child(place);
    row.spacing_mut().item_spacing = egui::vec2(super::GAP, 0.0);
    with(|p| p.block = Some(b));
    Some((row, (above > 0.0).then_some(line)))
}

fn paint_pin(p: &egui::Painter, c: egui::Pos2, col: egui::Color32, full: bool) {
    let line = egui::Stroke::new(1.0, col);
    let head = Rect::from_center_size(c - egui::vec2(0.0, 2.0), egui::vec2(4.0, 5.0));
    if full {
        p.rect_filled(head, 1.0, col);
    }
    p.rect_stroke(head, 1.0, line, egui::StrokeKind::Middle);
    p.hline(c.x - 3.0..=c.x + 3.0, c.y + 1.0, line);
    p.vline(c.x, c.y + 1.0..=c.y + 5.0, line);
}

/// The pin of the row whose name was drawn at `label`: a small button beside the row, filled on a
/// pinned row and shown on another under the pointer, and the menu of the right button on the
/// name. `below`: height of the row's value under the name.
pub(super) fn mark(ui: &mut egui::Ui, label: &egui::Response, below: f32) {
    let Some(row) = with(|p| p.row.take()).flatten() else { return };
    let h = super::row_h(ui);
    let y = label.rect.center().y;
    let left = ui.max_rect().left();
    // the outer part of the margin is the edge that sizes the panel
    let outer = left - GUTTER + ui.style().interaction.resize_grab_radius_side;
    let hit = Rect::from_min_max(egui::pos2(outer, y - h / 2.0), egui::pos2(left + OVER, y + h / 2.0));
    let line = Rect::from_min_max(hit.min, egui::pos2(ui.max_rect().right(), hit.bottom() + below));
    let clip = ui.clip_rect();
    // the margin lies outside the clip of the scrolled rows
    let wide = if clip.is_positive() { clip.with_min_x(clip.left() - GUTTER) } else { clip };
    let hot = ui.is_enabled() && ui.ctx().rect_contains_pointer(ui.layer_id(), line.intersect(wide));
    let pinned = row.pin.is_some();
    let text = crate::tr(if pinned { "props.pins.unpin" } else { "props.pins.pin" }, &[]);
    let mut turn = false;
    if pinned || hot {
        ui.set_clip_rect(wide);
        let id = Id::new(("ddc.props.pin", &row.section, &row.name));
        // no Tab stop: one more on every row would double the way through the panel
        let r = ui.interact(hit, id, egui::Sense::CLICK);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
        let v = ui.visuals();
        let col = match (r.hovered(), pinned) {
            (true, _) => v.text_color(),
            (_, true) => v.selection.stroke.color,
            _ => super::weak(ui),
        };
        paint_pin(ui.painter(), egui::pos2((outer + left) / 2.0, y), col, pinned);
        ui.set_clip_rect(clip);
        turn = r.on_hover_text(ddc_ui::rtl::display(&text)).clicked();
    }
    if label.secondary_clicked() || label.context_menu_opened() {
        let th = ddc_ui::theme::of(ui.ctx());
        label.context_menu(|ui| {
            if crate::ctx_menu::item_icon(ui, &th, Some("pin"), &text, "").clicked() {
                turn = true;
                ui.close();
            }
        });
    }
    if !turn {
        return;
    }
    with(|p| match row.pin {
        Some(i) => p.out = Some(p.pins.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, q)| q.raw.clone()).collect()),
        None => p.memo.ask = Some(row),
    });
    ui.ctx().request_repaint();
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
