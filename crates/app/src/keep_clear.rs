// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a floating bar may not stand on: views report the marks they draw, the bar asks for a
//! free spot near the one it wants.
use egui::{Id, Pos2, Rect, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Bottom row of a view (chips and scale bar), or the bar over the selection.
    Row,
    /// Dimension value of the selected elements.
    Dim,
    /// Text at the cursor; it follows the pointer, so it counts only when a spot is chosen.
    Cursor,
}

/// More dimension values than this (many selected walls) leave no free spot anyway.
const MAX: usize = 24;
/// Gap between a bar and a mark.
const GAP: f32 = ddc_ui::theme::space::SM;

type Marks = (u64, Vec<(Mark, Rect)>);

fn id(ctx: &egui::Context) -> Id {
    Id::new("ddc.canvas.keep_clear").with(ctx.viewport_id())
}

/// A view drew `mark` at `rect` this frame.
pub fn note(ctx: &egui::Context, mark: Mark, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let (id, pass) = (id(ctx), ctx.cumulative_pass_nr());
    ctx.data_mut(|d| {
        let v = d.get_temp_mut_or_default::<Marks>(id);
        if v.0 != pass {
            *v = (pass, vec![]);
        }
        if mark == Mark::Row || v.1.len() < 4 * MAX {
            v.1.push((mark, rect));
        }
    });
}

/// Marks of this frame or the last one; nothing once no such view is drawn.
pub fn marks(ctx: &egui::Context) -> Vec<(Mark, Rect)> {
    let (id, pass) = (id(ctx), ctx.cumulative_pass_nr());
    let mut v = ctx.data(|d| d.get_temp::<Marks>(id)).filter(|(p, _)| *p + 1 >= pass).map(|(_, v)| v).unwrap_or_default();
    let bid = bar_id(ctx);
    let bar = ctx.data(|d| d.get_temp::<(u64, Rect)>(bid)).filter(|(p, _)| *p + 1 >= pass);
    v.extend(bar.map(|(_, r)| (Mark::Row, r)));
    v
}

/// The top of the lowest row the views drew near the bottom of `area` (view name, scale): a
/// floating bar stays above it.
pub fn floor(ctx: &egui::Context, area: Rect) -> f32 {
    let bid = bar_id(ctx);
    let bar = ctx.data(|d| d.get_temp::<(u64, Rect)>(bid)).map(|b| b.1);
    let low = area.bottom() - area.height() * 0.2;
    marks(ctx)
        .into_iter()
        .filter(|(m, r)| *m == Mark::Row && Some(*r) != bar && r.top() > low && r.intersects(area))
        .fold(area.bottom(), |y, (_, r)| y.min(r.top()))
}

fn bar_id(ctx: &egui::Context) -> Id {
    Id::new("ddc.canvas.keep_clear.bar").with(ctx.viewport_id())
}

/// The bar over the selection stood at `rect` this frame. It is drawn after the bars that ask,
/// so it is kept apart from the views' marks, which each frame starts afresh.
pub fn note_bar(ctx: &egui::Context, rect: Rect) {
    if rect.is_positive() {
        let (id, pass) = (bar_id(ctx), ctx.cumulative_pass_nr());
        ctx.data_mut(|d| d.insert_temp(id, (pass, rect)));
    }
}

/// The marks of these kinds that reach into `inner`, at most `MAX` of them; the bottom row first.
pub fn of(all: &[(Mark, Rect)], kinds: &[Mark], inner: Rect) -> Vec<Rect> {
    let mut out: Vec<(usize, Rect)> = all
        .iter()
        .filter(|(_, r)| r.intersects(inner))
        .filter_map(|(m, r)| Some((kinds.iter().position(|k| k == m)?, *r)))
        .collect();
    out.sort_by_key(|(k, _)| *k);
    out.truncate(MAX);
    out.into_iter().map(|(_, r)| r).collect()
}

pub fn touches(r: Rect, taken: &[Rect]) -> bool {
    taken.iter().any(|t| t.expand(GAP - 0.5).intersects(r))
}

/// Top-left corner for a bar of `size`, inside `inner` and clear of `taken`, nearest to `want`.
/// None when there is no such spot.
pub fn spot(want: Pos2, size: Vec2, inner: Rect, taken: &[Rect]) -> Option<Pos2> {
    let max = inner.max - size;
    if max.x < inner.min.x || max.y < inner.min.y {
        return None;
    }
    let want = want.clamp(inner.min, max);
    let (mut xs, mut ys) = (vec![want.x], vec![want.y]);
    for t in taken {
        xs.extend([t.left() - GAP - size.x, t.right() + GAP]);
        ys.extend([t.top() - GAP - size.y, t.bottom() + GAP]);
    }
    xs.retain(|x| (inner.min.x..=max.x).contains(x));
    ys.retain(|y| (inner.min.y..=max.y).contains(y));
    let all = xs.iter().flat_map(|x| ys.iter().map(|y| Pos2::new(*x, *y)));
    all.filter(|p| !touches(Rect::from_min_size(*p, size), taken))
        .min_by(|a, b| a.distance_sq(want).total_cmp(&b.distance_sq(want)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    const SIZE: Vec2 = Vec2::new(300.0, 34.0);

    #[test]
    fn a_free_bar_stays_and_a_covering_one_takes_the_nearest_free_spot() {
        let inner = r(0.0, 0.0, 1000.0, 600.0);
        let row = [r(10.0, 570.0, 200.0, 24.0), r(880.0, 570.0, 110.0, 24.0)];
        assert_eq!(spot(pos2(100.0, 100.0), SIZE, inner, &row), Some(pos2(100.0, 100.0)));
        let p = spot(pos2(100.0, 560.0), SIZE, inner, &row).unwrap();
        assert_eq!(p, pos2(100.0, 570.0 - GAP - SIZE.y), "just above the chips");
        // outside the view: first moved inside, then clear of the row
        let p = spot(pos2(5000.0, 5000.0), SIZE, inner, &row).unwrap();
        let at = Rect::from_min_size(p, SIZE);
        assert!(inner.contains_rect(at) && !touches(at, &row), "{at:?}");
    }

    #[test]
    fn no_room_is_said_and_not_guessed() {
        let inner = r(0.0, 0.0, 320.0, 60.0);
        assert_eq!(spot(pos2(0.0, 0.0), SIZE, inner, &[r(0.0, 20.0, 320.0, 20.0)]), None);
        assert_eq!(spot(pos2(0.0, 0.0), vec2(400.0, 34.0), inner, &[]), None);
    }

    #[test]
    fn many_marks_keep_the_bottom_row_and_stay_few() {
        let inner = r(0.0, 0.0, 1000.0, 600.0);
        let mut all: Vec<_> = (0..10_000).map(|i| (Mark::Dim, r((i % 900) as f32, 10.0, 40.0, 20.0))).collect();
        all.push((Mark::Row, r(10.0, 570.0, 200.0, 24.0)));
        all.push((Mark::Cursor, r(10.0, 300.0, 200.0, 24.0)));
        let got = of(&all, &[Mark::Row, Mark::Dim], inner);
        assert_eq!(got.len(), MAX);
        assert_eq!(got[0], r(10.0, 570.0, 200.0, 24.0));
    }

    #[test]
    fn marks_of_a_view_that_is_gone_are_forgotten() {
        let ctx = egui::Context::default();
        let a = r(0.0, 0.0, 10.0, 10.0);
        let _ = ctx.run(Default::default(), |c| note(c, Mark::Row, a));
        let mut seen = vec![];
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), |c| seen.push(marks(c).len()));
        }
        assert_eq!(seen, [1, 0]);
    }
}
