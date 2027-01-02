// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! After an Apply the created and changed elements glow in the accent colour for a few seconds,
//! so the person sees where the work landed. The glow ends at the next input or fades out on
//! its own; with reduced motion it stays flat and just ends.

use crate::editor::Editor;
use crate::shell::EditorApp;
use ddc_model::ElKey;
use egui::{Color32, Painter, Pos2, Shape, Stroke};
use std::cell::RefCell;

/// Seconds the glow lasts, the last `FADE_S` of them fading.
pub const LIFE_S: f32 = 4.0;
pub const FADE_S: f32 = 1.0;
/// Input in the first moments is the click or key that applied the plan itself.
pub const GRACE_S: f32 = 0.4;
const MAX_BOXES: usize = ddc_ai::limits::GLOW_BOXES.us();
const LINE_PX: f32 = 2.0;
const HALO_PX: f32 = 6.0;
const HALO_ALPHA: f32 = 0.25;

/// Strength 0..=1 of the glow `age` seconds after the Apply.
pub fn strength(age: f32, reduced: bool) -> f32 {
    if !(0.0..LIFE_S).contains(&age) {
        return 0.0;
    }
    if reduced {
        1.0
    } else {
        ((LIFE_S - age) / FADE_S).min(1.0)
    }
}

/// Whether the glow is over: its time is up, or the person did something after the grace time.
pub fn over(age: f32, input: bool) -> bool {
    age >= LIFE_S || (input && age > GRACE_S)
}

struct Glow {
    keys: Vec<ElKey>,
    born: web_time::Instant,
    /// Boxes once the scene has the elements; the scene lags the Apply by a frame.
    boxes: Vec<ddc_render::Aabb>,
}

thread_local! {
    static GLOW: RefCell<Option<Glow>> = const { RefCell::new(None) };
}

/// Starts the glow on the elements an Apply created or changed.
pub fn start(keys: &[ElKey]) {
    if keys.is_empty() {
        return;
    }
    let keys = keys.iter().take(MAX_BOXES).cloned().collect();
    GLOW.with(|g| {
        *g.borrow_mut() = Some(Glow {
            keys,
            born: web_time::Instant::now(),
            boxes: vec![],
        })
    });
}

pub fn active() -> bool {
    GLOW.with(|g| g.borrow().is_some())
}

fn age_of(g: &Glow) -> f32 {
    g.born.elapsed().as_secs_f32()
}

fn input_this_frame(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.raw.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::PointerButton { pressed: true, .. }
                    | egui::Event::Key { pressed: true, .. }
                    | egui::Event::MouseWheel { .. }
                    | egui::Event::Text(_)
            )
        })
    })
}

fn reduced(ctx: &egui::Context) -> bool {
    ctx.style().animation_time <= 0.0
}

/// Once a frame: ends the glow when it is over, otherwise keeps frames coming for the fade.
/// Returns the strength to paint now (0 when there is no glow).
pub fn tick(ctx: &egui::Context) -> f32 {
    let input = input_this_frame(ctx);
    let reduced = reduced(ctx);
    GLOW.with(|g| {
        let mut g = g.borrow_mut();
        let Some(glow) = g.as_ref() else { return 0.0 };
        let age = age_of(glow);
        if over(age, input) {
            *g = None;
            ctx.request_repaint();
            return 0.0;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(if reduced {
            100
        } else {
            33
        }));
        strength(age, reduced)
    })
}

/// Boxes of the glowing elements, looked up in the scene until they are found. In the world: the
/// level shown may change while they glow.
pub(crate) fn boxes(app: &EditorApp) -> Vec<ddc_render::Aabb> {
    GLOW.with(|g| {
        let mut g = g.borrow_mut();
        let Some(glow) = g.as_mut() else {
            return vec![];
        };
        if glow.boxes.is_empty() {
            glow.boxes = glow
                .keys
                .iter()
                .filter_map(|k| crate::ai::preview::hide_of(k).0)
                .filter_map(|s| app.ed.element_range(s))
                .filter_map(|r| app.scene.bounds_of(r))
                .map(|b| app.ed.scene_origin().box_to_world(&b))
                .collect();
        }
        glow.boxes.clone()
    })
}

fn accent(ctx: &egui::Context, k: f32) -> Color32 {
    crate::ai::preview::pal(ctx.style().visuals.dark_mode)
        .ai_accent
        .gamma_multiply(k)
}

/// In 3D: a soft halo and an outline box around each element.
pub fn paint_3d(app: &EditorApp, ctx: &egui::Context) {
    let k = tick(ctx);
    if k <= 0.0 || !app.view3d {
        return;
    }
    let Some(rect) = app.view.frame_rect() else {
        return;
    };
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("ddc.ai.applied_glow"));
    ddc_ui::z::canvas(ctx, layer);
    let p = Painter::new(ctx.clone(), layer, rect);
    let o = app.ed.scene_origin();
    for b in boxes(app) {
        crate::ai::preview::draw_box(
            &p,
            &app.view,
            &b,
            o,
            Stroke::new(HALO_PX, accent(ctx, k * HALO_ALPHA)),
        );
        crate::ai::preview::draw_box(&p, &app.view, &b, o, Stroke::new(LINE_PX, accent(ctx, k)));
    }
}

/// On the plan: the outline of each element in the accent colour.
pub fn paint_plan(p: &Painter, ed: &Editor, k: f32, to_s: &dyn Fn(ddc_geom::V2) -> Pos2) {
    if k <= 0.0 {
        return;
    }
    let keys: Vec<ElKey> = GLOW.with(|g| {
        g.borrow()
            .as_ref()
            .map(|g| g.keys.clone())
            .unwrap_or_default()
    });
    let col = accent(p.ctx(), k);
    for key in keys.iter().take(MAX_BOXES) {
        let own = crate::ai::preview::own_outline(ed, key);
        if own.len() < 2 {
            continue;
        }
        let mut line: Vec<Pos2> = own
            .iter()
            .map(|(x, y)| to_s(ddc_geom::v2(*x, *y)))
            .collect();
        if line.len() > 2 {
            line.push(line[0]);
        }
        p.add(Shape::line(
            line.clone(),
            Stroke::new(HALO_PX, col.gamma_multiply(HALO_ALPHA)),
        ));
        p.add(Shape::line(line, Stroke::new(LINE_PX, col)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_holds_then_fades_and_ends() {
        assert_eq!(strength(0.0, false), 1.0);
        assert_eq!(strength(LIFE_S - FADE_S, false), 1.0);
        let mid = strength(LIFE_S - FADE_S / 2.0, false);
        assert!(mid > 0.4 && mid < 0.6, "{mid}");
        assert_eq!(strength(LIFE_S, false), 0.0);
        assert_eq!(strength(-1.0, false), 0.0);
    }

    #[test]
    fn reduced_motion_is_flat_until_the_end() {
        for age in [0.0, 1.0, LIFE_S - 0.1] {
            assert_eq!(strength(age, true), 1.0);
        }
        assert_eq!(strength(LIFE_S, true), 0.0);
    }

    #[test]
    fn input_ends_it_but_not_the_apply_click_itself() {
        assert!(
            !over(0.1, true),
            "the click that applied is not a reason to stop"
        );
        assert!(over(GRACE_S + 0.1, true));
        assert!(!over(1.0, false));
        assert!(over(LIFE_S, false));
    }

    #[test]
    fn start_arms_it_and_empty_does_nothing() {
        GLOW.with(|g| *g.borrow_mut() = None);
        start(&[]);
        assert!(!active());
        start(&[("wall".to_string(), 1)]);
        assert!(active());
        GLOW.with(|g| *g.borrow_mut() = None);
    }
}
