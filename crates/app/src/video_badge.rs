// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plate over the 3D view for videos: model, time, tokens, money and element count of the AI work
//! that built the scene. One layout (`plate`) serves the egui frames (`--ui-shot`, the window) and
//! the windowless `--reveal-out` frames, where `stamp` rasterizes the same egui shapes into the image.
use std::sync::Mutex;

use ddc_model::Model;

static LINES: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Switches the plate on with these lines, or off with `None`.
pub fn set(lines: Option<Vec<String>>) {
    if let Ok(mut g) = LINES.lock() {
        *g = lines;
    }
}

static AUTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Plate from the project's journal, filled when the scene is known (`fill_auto`).
pub fn set_auto() {
    AUTO.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// With `set_auto` on: builds the plate from `m` and the scene's element count.
pub fn fill_auto(m: &Model, elements: usize) {
    if AUTO.load(std::sync::atomic::Ordering::Relaxed) {
        set(from_model(m, elements));
    }
}

pub fn lines() -> Option<Vec<String>> {
    LINES.lock().ok().and_then(|g| g.clone())
}

/// Plate text from the project's AI journal: model of the last turn, total time, tokens, money
/// (only when priced) and the number of elements.
pub fn from_model(m: &Model, elements: usize) -> Option<Vec<String>> {
    let rows = crate::ai::ui::cost_view::turn_rows(m);
    let last = rows.last()?;
    let (tok, cost) = crate::ai::ui::cost_view::totals(&rows);
    let secs: u64 = rows.iter().filter_map(|r| r.ms).sum::<u64>() / 1000;
    let mut parts = vec![
        last.model.clone(),
        format!("{}:{:02}", secs / 60, secs % 60),
        format!("{tok} tok"),
    ];
    if let Some(c) = cost {
        parts.push(format!("${c:.2}"));
    }
    if elements > 0 {
        parts.push(format!("{elements} el"));
    }
    Some(vec![parts.join("  \u{b7}  ")])
}

/// Draws the plate at the top of `bounds`, centred and clear of the view-style bar (left) and the
/// navigation cube (right).
pub fn plate(painter: &egui::Painter, bounds: egui::Rect, lines: &[String]) {
    use ddc_ui::theme::{space, Role};
    let th = ddc_ui::theme::of(painter.ctx());
    let s = th.sem();
    let font = th.font(Role::Body);
    let galleys: Vec<_> = lines
        .iter()
        .map(|l| {
            painter.layout_no_wrap(
                ddc_ui::rtl::display(l).into_owned(),
                font.clone(),
                s.text_primary,
            )
        })
        .collect();
    let w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let h: f32 = galleys.iter().map(|g| g.size().y).sum();
    let pad = egui::vec2(space::SM, space::XS);
    let size = egui::vec2(w, h) + pad * 2.0;
    // centred, but right of the view-style bar and left of the navigation cube
    let x = (bounds.center().x - size.x / 2.0)
        .max(bounds.left() + VIEW_BAR_W)
        .min(bounds.right() - size.x - space::SM)
        .max(bounds.left() + space::SM);
    let rect = egui::Rect::from_min_size(egui::pos2(x, bounds.top() + space::SM), size);
    painter.rect_filled(rect, space::SM, s.bg_overlay);
    painter.rect_stroke(
        rect,
        space::SM,
        egui::Stroke::new(1.0, s.border_overlay),
        egui::StrokeKind::Inside,
    );
    let mut y = rect.top() + pad.y;
    for g in galleys {
        let hh = g.size().y;
        painter.galley(egui::pos2(rect.left() + pad.x, y), g, s.text_primary);
        y += hh;
    }
}

/// Width taken by the view-style bar at the canvas' top left (8 px grid).
const VIEW_BAR_W: f32 = 352.0;

fn canvas_id() -> egui::Id {
    egui::Id::new("ddc.video_badge.canvas")
}

/// The 3D view calls this each frame with its canvas, so the plate sits inside it and not over the
/// command line or the status bar.
pub fn note_canvas(ctx: &egui::Context, rect: egui::Rect) {
    ctx.data_mut(|d| d.insert_temp(canvas_id(), rect));
}

/// Egui frames: call at the end of the UI pass; draws nothing while the plate is off.
pub fn paint(ctx: &egui::Context) {
    if let Some(l) = lines() {
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("ddc.video_badge"),
        ));
        let bounds = ctx
            .data(|d| d.get_temp::<egui::Rect>(canvas_id()))
            .unwrap_or_else(|| ctx.available_rect());
        plate(&p, bounds, &l);
    }
}

type Atlas = std::collections::HashMap<egui::TextureId, egui::ColorImage>;

fn feed(atlas: &mut Atlas, out: &egui::FullOutput) {
    for (id, d) in &out.textures_delta.set {
        let egui::ImageData::Color(img) = &d.image;
        match d.pos {
            None => {
                atlas.insert(*id, (**img).clone());
            }
            Some([x, y]) => {
                if let Some(a) = atlas.get_mut(id) {
                    for r in 0..img.size[1] {
                        for c in 0..img.size[0] {
                            if let Some(dst) = a.pixels.get_mut((y + r) * a.size[0] + x + c) {
                                *dst = img.pixels[r * img.size[0] + c];
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Burns the plate into an RGBA frame (`px` = w*h*4, straight alpha). Runs egui for two passes
/// without a GPU (the first builds the font atlas) and rasterizes its triangles with alpha blending.
pub fn stamp(px: &mut [u8], w: u32, h: u32, lines: &[String]) {
    if lines.is_empty() || w == 0 || h == 0 || px.len() < (w * h * 4) as usize {
        return;
    }
    let ctx = egui::Context::default();
    ctx.set_fonts(ddc_ui::theme::font_definitions_for_lang(
        ddc_ui::theme::UiFont::Sans,
        ddc_ui::i18n::current(),
    ));
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(w as f32, h as f32),
        )),
        ..Default::default()
    };
    let mut atlas = Atlas::new();
    let mut out = egui::FullOutput::default();
    for _ in 0..2 {
        out = ctx.run(input.clone(), |c| {
            plate(
                &c.layer_painter(egui::LayerId::background()),
                c.screen_rect(),
                lines,
            )
        });
        feed(&mut atlas, &out);
    }
    for prim in ctx.tessellate(out.shapes, 1.0) {
        let egui::epaint::Primitive::Mesh(mesh) = prim.primitive else {
            continue;
        };
        let tex = atlas.get(&mesh.texture_id);
        for t in mesh.indices.chunks_exact(3) {
            let v = [
                mesh.vertices[t[0] as usize],
                mesh.vertices[t[1] as usize],
                mesh.vertices[t[2] as usize],
            ];
            fill_triangle(px, (w, h), prim.clip_rect, &v, tex);
        }
    }
}

fn fill_triangle(
    px: &mut [u8],
    (w, h): (u32, u32),
    clip: egui::Rect,
    v: &[egui::epaint::Vertex; 3],
    tex: Option<&egui::ColorImage>,
) {
    let (a, b, c) = (v[0].pos, v[1].pos, v[2].pos);
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-6 {
        return;
    }
    let x0 = a.x.min(b.x).min(c.x).max(clip.left()).floor().max(0.0) as u32;
    let x1 = (a.x.max(b.x).max(c.x).min(clip.right()).ceil().max(0.0) as u32).min(w);
    let y0 = a.y.min(b.y).min(c.y).max(clip.top()).floor().max(0.0) as u32;
    let y1 = (a.y.max(b.y).max(c.y).min(clip.bottom()).ceil().max(0.0) as u32).min(h);
    for y in y0..y1 {
        for x in x0..x1 {
            let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
            let w0 = ((b.x - p.x) * (c.y - p.y) - (b.y - p.y) * (c.x - p.x)) / area;
            let w1 = ((c.x - p.x) * (a.y - p.y) - (c.y - p.y) * (a.x - p.x)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let ws = [w0, w1, w2];
            // premultiplied vertex colour, scaled by the sampled texel
            let mut s = [0.0f32; 4];
            for (ch, sv) in s.iter_mut().enumerate() {
                *sv = (0..3)
                    .map(|k| ws[k] * v[k].color.to_array()[ch] as f32)
                    .sum::<f32>()
                    / 255.0;
            }
            if let Some(t) = tex {
                let u: f32 = (0..3).map(|k| ws[k] * v[k].uv.x).sum();
                let vv: f32 = (0..3).map(|k| ws[k] * v[k].uv.y).sum();
                let tx = ((u * t.size[0] as f32) as usize).min(t.size[0] - 1);
                let ty = ((vv * t.size[1] as f32) as usize).min(t.size[1] - 1);
                let tp = t.pixels[ty * t.size[0] + tx].to_array();
                for (ch, sv) in s.iter_mut().enumerate() {
                    *sv *= tp[ch] as f32 / 255.0;
                }
            }
            // premultiplied source over straight-alpha destination
            let i = ((y * w + x) * 4) as usize;
            let a_dst = px[i + 3] as f32 / 255.0;
            let inv = 1.0 - s[3];
            let a_out = s[3] + a_dst * inv;
            for k in 0..3 {
                let d = px[i + k] as f32 / 255.0 * a_dst;
                let o = s[k] + d * inv;
                px[i + k] = if a_out > 0.0 {
                    ((o / a_out) * 255.0).round().clamp(0.0, 255.0) as u8
                } else {
                    0
                };
            }
            px[i + 3] = (a_out * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_paints_the_plate_at_the_top_centre_and_leaves_the_rest() {
        // wide enough for the plate to be centred, not pushed right of the view-style bar clamp
        let (w, h) = (1200u32, 360u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for p in px.chunks_exact_mut(4) {
            p[3] = 255;
        }
        stamp(
            &mut px,
            w,
            h,
            &["model  \u{b7}  0:12  \u{b7}  1200 tok  \u{b7}  $0.05  \u{b7}  7 el".into()],
        );
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize];
        let (plate, bg) = (at(w / 2, 16), at(w / 2, h - 4));
        assert!(
            plate > bg + 15,
            "plate {plate} must stand out of the background {bg} at the top centre"
        );
        assert_eq!(at(5, h - 5), 0, "the far corner is untouched");
        assert_eq!(at(w / 2, h - 5), 0, "so is the bottom");
    }

    #[test]
    fn the_plate_switches_on_and_off() {
        set(Some(vec!["a".into()]));
        assert_eq!(lines().unwrap(), vec!["a".to_string()]);
        set(None);
        assert!(lines().is_none());
    }
}
