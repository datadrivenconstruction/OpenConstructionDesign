// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where a window may stand so that it leaves the selection free, and how far the view has to
//! move so that the selection stays in the part of the canvas nothing covers.
use egui::{pos2, vec2, Context, Id, Pos2, Rect, Vec2};

/// Gap kept between a window and the selection it must not cover.
pub const GAP: f32 = 12.0;
/// Margin the selection keeps to the edge of the free canvas when the view moves for it.
pub const EDGE: f32 = 16.0;
/// A selection of more elements than this fills the view anyway: no spot is kept free for it.
pub const MAX_SELECTED: usize = 200;

fn area(r: Rect) -> f32 {
    r.width().max(0.0) * r.height().max(0.0)
}

fn overlap(a: Rect, b: Rect) -> f32 {
    let w = a.max.x.min(b.max.x) - a.min.x.max(b.min.x);
    let h = a.max.y.min(b.max.y) - a.min.y.max(b.min.y);
    w.max(0.0) * h.max(0.0)
}

fn inside(r: Rect, bounds: Rect) -> bool {
    r.min.x >= bounds.min.x - 0.5
        && r.min.y >= bounds.min.y - 0.5
        && r.max.x <= bounds.max.x + 0.5
        && r.max.y <= bounds.max.y + 0.5
}

fn into(r: Rect, bounds: Rect) -> Rect {
    let size = r.size().min(bounds.size());
    let min = r.min.clamp(bounds.min, bounds.max - size);
    Rect::from_min_size(min, size)
}

/// A window of `size` inside `bounds`: in the middle when that leaves `avoid` free, else beside
/// it (right, left, below, above), whichever is nearest the middle. When no side has room it is
/// the placement that covers the least of `avoid`.
pub fn free_spot(size: Vec2, bounds: Rect, avoid: Option<Rect>) -> Rect {
    let size = size.min(bounds.size());
    let centre = into(Rect::from_center_size(bounds.center(), size), bounds);
    let Some(a) = avoid.filter(|a| a.is_positive()) else {
        return centre;
    };
    let a = a.expand(GAP);
    if overlap(centre, a) <= 0.0 {
        return centre;
    }
    let beside = [
        pos2(a.max.x, centre.min.y),
        pos2(a.min.x - size.x, centre.min.y),
        pos2(centre.min.x, a.max.y),
        pos2(centre.min.x, a.min.y - size.y),
    ]
    .map(|p| Rect::from_min_size(p, size));
    let dist = |r: &Rect| (r.center() - centre.center()).length();
    let free = beside
        .iter()
        .filter(|r| inside(**r, bounds) && overlap(**r, a) <= 0.0)
        .min_by(|x, y| dist(x).total_cmp(&dist(y)));
    if let Some(r) = free {
        return *r;
    }
    let least = beside
        .iter()
        .map(|r| into(*r, bounds))
        .chain([centre])
        .min_by(|x, y| overlap(*x, a).total_cmp(&overlap(*y, a)));
    least.unwrap_or(centre)
}

/// The largest part of `canvas` that none of `covers` stands on; the whole canvas when they
/// leave less than a usable strip.
pub fn visible_part(canvas: Rect, covers: &[Rect]) -> Rect {
    let mut best = canvas;
    for c in covers {
        if overlap(best, *c) <= 0.0 {
            continue;
        }
        let strips = [
            Rect::from_min_max(best.min, pos2(c.min.x.max(best.min.x), best.max.y)),
            Rect::from_min_max(pos2(c.max.x.min(best.max.x), best.min.y), best.max),
            Rect::from_min_max(best.min, pos2(best.max.x, c.min.y.max(best.min.y))),
            Rect::from_min_max(pos2(best.min.x, c.max.y.min(best.max.y)), best.max),
        ];
        best = strips
            .into_iter()
            .max_by(|x, y| area(*x).total_cmp(&area(*y)))
            .unwrap_or(best);
    }
    if best.width() < 3.0 * EDGE || best.height() < 3.0 * EDGE {
        canvas
    } else {
        best
    }
}

fn shift_axis(lo: f32, hi: f32, from: f32, to: f32) -> f32 {
    if hi - lo >= to - from {
        // larger than the room: its middle goes to the middle of the room
        return (from + to) * 0.5 - (lo + hi) * 0.5;
    }
    if lo < from {
        from - lo
    } else if hi > to {
        to - hi
    } else {
        0.0
    }
}

/// The smallest move (screen points) that brings `sel` into `visible`, with a margin.
pub fn reveal_shift(sel: Rect, visible: Rect) -> Vec2 {
    let room = if visible.width() > 4.0 * EDGE && visible.height() > 4.0 * EDGE {
        visible.shrink(EDGE)
    } else {
        visible
    };
    vec2(
        shift_axis(sel.min.x, sel.max.x, room.min.x, room.max.x),
        shift_axis(sel.min.y, sel.max.y, room.min.y, room.max.y),
    )
}

fn zone_id() -> Id {
    Id::new("ddc.free_spot.zone")
}

/// The shell tells the dialogs, once a frame, where the canvas is and what is selected on it.
pub fn set_zone(ctx: &Context, canvas: Option<Rect>, selection: Option<Rect>) {
    ctx.data_mut(|d| d.insert_temp(zone_id(), (canvas, selection)));
}

/// What is selected on the canvas, in screen points, as the shell told it last frame.
pub fn selection(ctx: &Context) -> Option<Rect> {
    ctx.data(|d| d.get_temp::<(Option<Rect>, Option<Rect>)>(zone_id())).and_then(|z| z.1)
}

/// A dialog's first spot, when the middle of the window would cover the selection.
pub fn first_pos(ctx: &Context, size: Vec2) -> Option<Pos2> {
    let (canvas, sel) = ctx.data(|d| d.get_temp::<(Option<Rect>, Option<Rect>)>(zone_id()))?;
    let sel = sel?;
    let bounds = canvas.filter(|c| c.is_positive()).unwrap_or_else(|| ctx.screen_rect());
    let spot = free_spot(size, bounds, Some(sel));
    let middle = Rect::from_center_size(bounds.center(), size.min(bounds.size()));
    (spot.min != into(middle, bounds).min).then_some(spot.min)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
    }

    #[test]
    fn nothing_selected_keeps_the_middle() {
        let b = r(0.0, 0.0, 1000.0, 700.0);
        let s = free_spot(vec2(400.0, 300.0), b, None);
        assert_eq!(s.center(), b.center());
    }

    #[test]
    fn a_dialog_stands_beside_the_selection_in_the_middle() {
        let b = r(0.0, 0.0, 1400.0, 800.0);
        let sel = r(560.0, 300.0, 840.0, 500.0);
        let s = free_spot(vec2(400.0, 300.0), b, Some(sel));
        assert!(overlap(s, sel) <= 0.0, "{s:?} covers {sel:?}");
        assert!(inside(s, b));
    }

    #[test]
    fn a_small_selection_off_the_middle_changes_nothing() {
        let b = r(0.0, 0.0, 1400.0, 800.0);
        let sel = r(10.0, 10.0, 60.0, 60.0);
        let s = free_spot(vec2(400.0, 300.0), b, Some(sel));
        assert_eq!(s.center(), b.center());
    }

    #[test]
    fn no_room_beside_covers_the_least() {
        let b = r(0.0, 0.0, 600.0, 400.0);
        let sel = r(100.0, 100.0, 500.0, 300.0);
        let s = free_spot(vec2(560.0, 360.0), b, Some(sel));
        assert!(inside(s, b));
        assert!(overlap(s, sel) <= overlap(Rect::from_center_size(b.center(), s.size()), sel));
    }

    #[test]
    fn a_window_larger_than_the_bounds_is_cut_to_them() {
        let b = r(0.0, 0.0, 300.0, 200.0);
        let s = free_spot(vec2(900.0, 900.0), b, Some(r(10.0, 10.0, 100.0, 100.0)));
        assert!(inside(s, b));
    }

    #[test]
    fn visible_part_leaves_what_a_float_does_not_cover() {
        let canvas = r(0.0, 0.0, 1000.0, 600.0);
        let v = visible_part(canvas, &[r(700.0, 0.0, 1000.0, 600.0)]);
        assert_eq!(v, r(0.0, 0.0, 700.0, 600.0));
        assert_eq!(visible_part(canvas, &[]), canvas);
        // covered whole: the canvas is kept, nothing to reveal in
        assert_eq!(visible_part(canvas, &[canvas]), canvas);
    }

    #[test]
    fn selection_under_a_panel_moves_into_the_free_part() {
        let visible = r(0.0, 0.0, 700.0, 600.0);
        let under = r(760.0, 200.0, 900.0, 300.0);
        let d = reveal_shift(under, visible);
        assert!(d.x < 0.0 && d.y == 0.0);
        let moved = under.translate(d);
        assert!(visible.contains_rect(moved), "{moved:?}");
        // already in view: no move
        assert_eq!(reveal_shift(r(100.0, 100.0, 200.0, 200.0), visible), Vec2::ZERO);
    }

    #[test]
    fn a_selection_larger_than_the_room_is_centred() {
        let visible = r(0.0, 0.0, 400.0, 300.0);
        let sel = r(-300.0, -100.0, 900.0, 500.0);
        let d = reveal_shift(sel, visible);
        assert_eq!(sel.translate(d).center(), visible.center());
    }

    #[test]
    fn first_pos_needs_a_selection_under_the_middle() {
        let ctx = egui::Context::default();
        let screen = r(0.0, 0.0, 1366.0, 768.0);
        let _ = ctx.run(
            egui::RawInput { screen_rect: Some(screen), ..Default::default() },
            |c| {
                set_zone(c, Some(screen), None);
                assert!(first_pos(c, vec2(400.0, 300.0)).is_none());
                set_zone(c, Some(screen), Some(r(500.0, 300.0, 860.0, 470.0)));
                let p = first_pos(c, vec2(400.0, 300.0)).expect("the middle is covered");
                assert!(overlap(Rect::from_min_size(p, vec2(400.0, 300.0)), r(500.0, 300.0, 860.0, 470.0)) <= 0.0);
                set_zone(c, Some(screen), Some(r(20.0, 20.0, 80.0, 80.0)));
                assert!(first_pos(c, vec2(400.0, 300.0)).is_none());
            },
        );
    }
}
