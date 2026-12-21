// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text a frame paints, with its place. The browser editor draws on one canvas, so a page test
//! (tools/web/editor_test.py) and support read the panels, labels and values through this.

use egui::{Context, LayerId, Rect, Shape};

/// One painted text and where: the whole string of a label, a button, a field.
#[derive(Clone, Debug, PartialEq)]
pub struct Painted {
    pub text: String,
    pub rect: Rect,
}

fn gather(s: &Shape, clip: Rect, out: &mut Vec<Painted>) {
    match s {
        Shape::Text(t) if t.opacity_factor > 0.0 => {
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            let text = t.galley.text().trim();
            if !text.is_empty() && clip.intersects(rect) {
                out.push(Painted { text: text.to_string(), rect });
            }
        }
        Shape::Vec(v) => v.iter().for_each(|x| gather(x, clip, out)),
        _ => {}
    }
}

/// Every text painted so far in this frame whose box is not wholly clipped away, in paint order.
/// Call it inside the frame (the shapes leave egui when the frame ends).
pub fn painted(ctx: &Context) -> Vec<Painted> {
    let mut ids: Vec<LayerId> = ctx.memory(|m| m.layer_ids().collect());
    // panels paint on the background layer, which is not an area
    if !ids.contains(&LayerId::background()) {
        ids.push(LayerId::background());
    }
    let mut out = Vec::new();
    ctx.graphics(|g| {
        for id in ids {
            for c in g.get(id).into_iter().flat_map(|l| l.all_entries()) {
                gather(&c.shape, c.clip_rect, &mut out);
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new area is laid out in a first pass and shown from the second: run until it settles.
    fn frame(mut add: impl FnMut(&Context) -> Vec<Painted>) -> Vec<Painted> {
        let ctx = Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
            ..Default::default()
        };
        let mut got = Vec::new();
        for _ in 0..4 {
            let _ = ctx.run(raw.clone(), |ctx| got = add(ctx));
        }
        got
    }

    #[test]
    fn panel_area_and_hidden_texts_are_told_apart() {
        let got = frame(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Plan label");
            });
            egui::Area::new(egui::Id::new("props")).fixed_pos(egui::pos2(300.0, 40.0)).show(ctx, |ui| {
                ui.label("Wall length 4.20");
            });
            // a text whose whole box is outside its clip is not on the screen
            egui::Area::new(egui::Id::new("clipped")).fixed_pos(egui::pos2(10.0, 300.0)).show(ctx, |ui| {
                ui.set_clip_rect(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(5.0, 5.0)));
                ui.label("cut away");
            });
            painted(ctx)
        });
        let has = |s: &str| got.iter().any(|p| p.text == s);
        assert!(has("Plan label"), "{got:?}");
        assert!(has("Wall length 4.20"), "{got:?}");
        assert!(!has("cut away"), "{got:?}");
        let at = got.iter().find(|p| p.text == "Plan label").unwrap().rect;
        assert!(at.width() > 20.0 && at.height() > 5.0, "{at:?}");
        let area = got.iter().find(|p| p.text == "Wall length 4.20").unwrap().rect;
        assert!(area.min.x >= 300.0, "{area:?}");
    }

    #[test]
    fn nothing_painted_gives_no_text() {
        assert!(frame(painted).is_empty());
    }
}
