// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The strips at the top middle of the view stand one under the other, below the 3D tool row and
//! never over the ribbon or the side panels. The tips deck stands below what is in its corner.
use ddc_ui::theme::space;
use ddc_ui::z::Z;
use egui::{Align2, Area, Context, Id, LayerId, Pos2, Rect};

/// From the top down.
const ORDER: [&str; 6] = [
    "src_watch_strip",
    "recover_banner",
    "fam_inplace.bar",
    "o5.strip",
    "ri2.refusal",
    "save.confirm",
];

/// Things without a fixed area id that report their place in each pass they are drawn.
const CUBE: &str = "layout.v3d_cube";
const TABS: &str = "layout.view_tabs";
const START: &str = "layout.plan_start";
const EMPTY: &str = "layout.empty_card";
const SELECTION: &str = "layout.selection_bar";
/// A lower view has no room for a card beside the work.
const LOW: f32 = 400.0;

/// The strip `key` in its place. Its content is at most [`width`] wide.
pub fn area(ctx: &Context, canvas: Option<Rect>, key: &str) -> Area {
    Area::new(Id::new(key))
        .order(Z::Canvas.order())
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(place(ctx, canvas, key))
}

/// Content width that keeps a strip inside the view area, margins of its frame included.
pub fn width(ctx: &Context, canvas: Option<Rect>, want: f32) -> f32 {
    let view = canvas.unwrap_or_else(|| ctx.screen_rect());
    let room = view.width() - 2.0 * space::LG;
    // left of the cube while that leaves a readable line, else the strip goes below the cube
    let beside = noted(ctx, CUBE)
        .map(|c| 2.0 * (c.left() - space::SM - view.center().x) - 2.0 * space::MD)
        .filter(|w| *w >= BESIDE_MIN);
    want.min(room)
        .min(beside.unwrap_or(f32::INFINITY))
        .max(200.0)
}

/// Narrowest strip that still stands beside the cube.
const BESIDE_MIN: f32 = 320.0;

/// `y`, or the line under the view tabs when they reach lower.
pub fn below_tabs(ctx: &Context, y: f32) -> f32 {
    noted(ctx, TABS).map_or(y, |r| y.max(r.bottom() + space::SM))
}

fn place(ctx: &Context, canvas: Option<Rect>, key: &str) -> Pos2 {
    let bar = ctx.data(|d| d.get_temp::<Rect>(Id::new("layout.v3d_bar")));
    let x = canvas.unwrap_or_else(|| ctx.screen_rect()).center().x;
    let mut y = below_tabs(ctx, crate::source_watch::strip_anchor(canvas, bar));
    for k in ORDER.iter().take_while(|k| **k != key) {
        if let Some(r) = shown(ctx, k) {
            y = y.max(r.bottom() + space::SM);
        }
    }
    let half = ctx
        .memory(|m| m.area_rect(Id::new(key)))
        .map_or(0.0, |r| r.width() / 2.0);
    if let Some(c) = noted(ctx, CUBE) {
        let beside = x + half <= c.left() || x - half >= c.right();
        if !beside && y < c.bottom() {
            // left of the cube when the strip fits there, else below it
            let left = c.left() - space::SM - half;
            let start = canvas.map_or(0.0, |v| v.left());
            if half > 0.0 && left - half >= start + space::SM {
                return egui::pos2(left, y);
            }
            y = c.bottom() + space::SM;
        }
    }
    egui::pos2(x, y)
}

/// The rectangle of a view card that is on screen.
fn shown(ctx: &Context, key: &str) -> Option<Rect> {
    let id = Id::new(key);
    ctx.memory(|m| {
        let on = m.areas().is_visible(&LayerId::new(Z::Canvas.order(), id));
        on.then(|| m.area_rect(id)).flatten()
    })
}

/// The tab row of the views says where it stands in this pass.
pub fn note_tabs(ctx: &Context, r: Rect) {
    note(ctx, TABS, r);
}

/// The 3D view says where its cube stands in this pass.
pub fn note_cube(ctx: &Context, r: Rect) {
    note(ctx, CUBE, r);
}

/// The plan says where its "Start modelling" card stands in this pass.
pub fn note_start(ctx: &Context, r: Rect) {
    note(ctx, START, r);
}

/// A view says where its "nothing here" card stands in this pass.
pub fn note_empty(ctx: &Context, r: Rect) {
    note(ctx, EMPTY, r);
}

/// The tools of the selection say where they float in this pass.
pub fn note_selection(ctx: &Context, r: Rect) {
    note(ctx, SELECTION, r);
}

/// The height under the view tabs down to `foot`.
pub fn height_to(ctx: &Context, foot: f32) -> f32 {
    noted(ctx, TABS).map_or(f32::INFINITY, |r| foot - r.bottom() - space::SM)
}

fn note(ctx: &Context, key: &str, r: Rect) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::new(key), (r, now)));
}

fn noted(ctx: &Context, key: &str) -> Option<Rect> {
    let now = ctx.cumulative_pass_nr();
    let (r, at) = ctx.data(|d| d.get_temp::<(Rect, u64)>(Id::new(key)))?;
    (now.saturating_sub(at) <= 1).then_some(r)
}

/// View cards the tips deck keeps clear of, beside the strips and the corner overlays.
const BESIDE: [&str; 6] = [
    "ddc.fold.clean_exit",
    "ddc.mode.badge",
    "ddc.rail",
    "ddc.dock",
    "constraints_bar",
    "ddc.ai.ghostchip",
];

fn taken(ctx: &Context) -> Vec<Rect> {
    // the buttons of the 3D view stand left of the cube and under it
    let cube = noted(ctx, CUBE).map(|c| Rect::from_min_max(c.min - egui::vec2(64.0, 0.0), c.max + egui::vec2(0.0, 64.0)));
    let painted = [TABS, START, EMPTY, SELECTION]
        .into_iter()
        .filter_map(|k| noted(ctx, k))
        .chain(cube);
    let toasts = LayerId::new(egui::Order::Tooltip, Id::new("ddc.toasts"));
    let toasts = ctx.memory(|m| {
        m.areas()
            .is_visible(&toasts)
            .then(|| m.area_rect(toasts.id))
            .flatten()
    });
    let keys = ORDER.iter().chain(BESIDE.iter());
    let mut out: Vec<Rect> = keys
        .filter_map(|k| shown(ctx, k))
        .chain(painted)
        .chain(toasts)
        .collect();
    out.extend(crate::quick::hud::corner_rects(ctx));
    out.extend(crate::foot::rects(ctx));
    out
}

/// What the recent-commands strip stands above: the start, empty and selection cards, the
/// corner overlays and every floating card of the view, wherever they were drawn last.
pub fn foot_cards(ctx: &Context, view: Rect) -> Vec<Rect> {
    let mut out: Vec<Rect> = [START, EMPTY, SELECTION]
        .into_iter()
        .filter_map(|k| noted(ctx, k))
        .collect();
    out.extend(crate::quick::hud::corner_rects(ctx));
    out.extend(ddc_ui::widgets::toasts::loose_areas(
        ctx,
        &["ddc.quick.bar", "ddc.ai.card", "ddc.z.canvas"],
        view.area() * 0.3,
    ));
    let toasts = LayerId::new(egui::Order::Tooltip, Id::new("ddc.toasts"));
    out.extend(ctx.memory(|m| {
        m.areas().is_visible(&toasts).then(|| m.area_rect(toasts.id)).flatten()
    }));
    out.retain(|r| r.intersects(view));
    out
}

/// Lowest line of what stands at the top of the view above a stack of messages that spans
/// `across` and ends at `foot`.
pub fn top_edge(ctx: &Context, across: egui::Rangef, foot: f32) -> Option<f32> {
    let bar = ctx.data(|d| d.get_temp::<Rect>(Id::new("layout.v3d_bar")));
    let strips = ORDER.iter().filter_map(|k| shown(ctx, k));
    let noted = [TABS, CUBE].into_iter().filter_map(|k| noted(ctx, k));
    strips
        .chain(bar)
        .chain(noted)
        .chain(crate::quick::hud::corner_rects(ctx))
        .filter(|r| r.x_range().intersects(across) && r.bottom() <= foot - CARD)
        .map(|r| r.bottom())
        .reduce(f32::max)
}

/// A message needs this much.
const CARD: f32 = ddc_ui::widgets::toasts::CARD_H;

/// Top left corner for a card of `size` that covers nothing standing in the view: as near to the
/// top right corner as it can be. `None` when there is no such place.
pub fn free_spot(ctx: &Context, view: Rect, size: egui::Vec2, gap: f32) -> Option<Pos2> {
    if view.height() < LOW {
        return None;
    }
    let taken = taken(ctx);
    let room = view.shrink(gap);
    let mut x = room.right() - size.x;
    while x >= room.left() {
        let mut y = room.top();
        while y + size.y <= room.bottom() {
            let card = Rect::from_min_size(egui::pos2(x, y), size);
            if !taken.iter().any(|r| r.expand(space::XS).intersects(card)) {
                return Some(card.min);
            }
            y += space::SM;
        }
        x -= space::LG;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn pass(ctx: &Context, ui: impl FnMut(&Context)) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 700.0))),
            ..Default::default()
        };
        let _ = ctx.run(input, ui);
    }

    #[test]
    fn strips_stand_one_under_the_other_inside_the_view() {
        let ctx = Context::default();
        let view = Rect::from_min_max(pos2(260.0, 150.0), pos2(780.0, 640.0));
        for _ in 0..4 {
            pass(&ctx, |c| {
                for k in ORDER {
                    area(c, Some(view), k).show(c, |ui| {
                        ui.set_max_width(width(c, Some(view), 520.0));
                        ui.label(
                            "a line of text that says what was saved and what was not ".repeat(2),
                        );
                    });
                }
            });
        }
        let rects: Vec<Rect> = ORDER.iter().filter_map(|k| shown(&ctx, k)).collect();
        assert_eq!(rects.len(), ORDER.len());
        assert!(rects[0].top() >= view.top());
        for w in rects.windows(2) {
            assert!(w[1].top() >= w[0].bottom(), "{w:?}");
        }
        assert!(
            rects
                .iter()
                .all(|r| r.left() >= view.left() && r.right() <= view.right()),
            "{rects:?}"
        );
    }

    #[test]
    fn a_strip_leaves_the_view_tabs_and_the_cube() {
        for right in [980.0, 500.0] {
            let ctx = Context::default();
            let view = Rect::from_min_max(pos2(40.0, 200.0), pos2(right, 640.0));
            let tabs = Rect::from_min_size(view.min, vec2(view.width(), 36.0));
            let cube = Rect::from_min_size(pos2(right - 146.0, 250.0), vec2(130.0, 130.0));
            for _ in 0..4 {
                pass(&ctx, |c| {
                    note_tabs(c, tabs);
                    note_cube(c, cube);
                    area(c, Some(view), "o5.strip").show(c, |ui| {
                        ui.set_max_width(width(c, Some(view), f32::INFINITY));
                        ui.label("a line of text that says what was saved and what not ".repeat(3));
                    });
                });
            }
            let r = shown(&ctx, "o5.strip").unwrap();
            assert!(!r.intersects(tabs) && !r.intersects(cube), "{r:?}");
            assert!(view.contains_rect(r), "{r:?}");
        }
    }

    #[test]
    fn a_free_spot_leaves_the_cube_and_comes_back_without_it() {
        let ctx = Context::default();
        let view = Rect::from_min_max(pos2(0.0, 150.0), pos2(1024.0, 640.0));
        let cube = Rect::from_center_size(pos2(944.0, 230.0), vec2(130.0, 130.0));
        let size = vec2(336.0, 140.0);
        let mut at = None;
        for _ in 0..2 {
            pass(&ctx, |c| {
                note_cube(c, cube);
                at = free_spot(c, view, size, 12.0);
            });
        }
        let card = Rect::from_min_size(at.unwrap(), size);
        assert!(
            !card.intersects(cube) && view.contains_rect(card),
            "{card:?}"
        );
        for _ in 0..4 {
            pass(&ctx, |c| at = free_spot(c, view, size, 12.0));
        }
        assert_eq!(at, Some(pos2(1024.0 - 12.0 - 336.0, 162.0)));
        pass(&ctx, |c| at = free_spot(c, view, vec2(336.0, 600.0), 12.0));
        assert_eq!(at, None, "taller than the view");
    }
}
