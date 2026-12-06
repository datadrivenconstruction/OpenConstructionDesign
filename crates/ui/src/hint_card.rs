// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hint card: the keys of the current step and the values they use. The host builds
//! the rows from one table; this widget knows nothing about the editor. Colours come from the
//! egui style the tokens already set, so the card follows light/dark and density.
use egui::{Frame, Margin, RichText, Ui};

/// Widest the card may be, in points (a narrow phone-class window).
pub const MAX_W: f32 = 320.0;
/// Text width inside the card frame.
const W: f32 = MAX_W - 16.0;

/// One key line: the chord as the user reads it and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HintRow {
    pub chord_label: String,
    pub text: String,
}

/// One current value: «Snap: end».
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueRow {
    pub label: String,
    pub value: String,
}

/// Right-to-left text shaped, wrapped and ordered for drawing within `max` points.
fn shown(ui: &Ui, t: &str, max: f32) -> String {
    let font = egui::TextStyle::Body.resolve(ui.style());
    crate::rtl::display_wrapped(t, crate::i18n::rtl(), max, |l| {
        ui.painter().layout_no_wrap(l.to_owned(), font.clone(), egui::Color32::WHITE).size().x
    })
}

/// Draw the card; returns its rect. Empty input draws nothing.
pub fn draw(ui: &mut Ui, rows: &[HintRow], values: &[ValueRow], refusal: Option<&str>) -> Option<egui::Rect> {
    draw_step(ui, None, rows, values, refusal)
}

/// The card with the line of the current step of the tool on top of the key rows.
pub fn draw_step(
    ui: &mut Ui,
    step: Option<&str>,
    rows: &[HintRow],
    values: &[ValueRow],
    refusal: Option<&str>,
) -> Option<egui::Rect> {
    if rows.is_empty() && values.is_empty() && refusal.is_none() && step.is_none() {
        return None;
    }
    let v = ui.visuals().clone();
    let fill = v.window_fill.gamma_multiply(0.94);
    let r = Frame::new()
        .fill(fill)
        .stroke(v.window_stroke)
        .corner_radius(6.0)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_max_width(MAX_W - 16.0);
            if let Some(t) = refusal {
                ui.label(RichText::new(shown(ui, t, W)).color(v.error_fg_color).strong());
            }
            if let Some(t) = step {
                ui.label(RichText::new(shown(ui, t, W)).strong());
            }
            for h in rows {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&h.chord_label).monospace().strong());
                    ui.label(shown(ui, &h.text, W - 80.0));
                });
            }
            for x in values {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(shown(ui, &format!("{}:", x.label), W - 80.0)).color(v.weak_text_color()));
                    ui.label(shown(ui, &x.value, W - 80.0));
                });
            }
        })
        .response
        .rect;
    Some(r)
}

/// Text of the compact form (status line, tooltip): `Click — next point · Esc — cancel`.
pub fn line(rows: &[HintRow]) -> String {
    rows.iter().map(|r| format!("{} — {}", r.chord_label, r.text)).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(c: &str, t: &str) -> HintRow {
        HintRow { chord_label: c.into(), text: t.into() }
    }

    /// The widest realistic card (long Russian labels) stays inside 320 points.
    #[test]
    fn layout_fits_320px() {
        use crate::test_fx::fx;
        let rows = vec![
            row(fx("hc_k1"), fx("hc_t1")),
            row(fx("hc_k2"), fx("hc_t2")),
            row("A", fx("hc_t3")),
            row("C", fx("hc_t4")),
            row("Esc", fx("hc_t5")),
        ];
        let vals = vec![
            ValueRow { label: fx("hc_l1").into(), value: fx("hc_v1").into() },
            ValueRow { label: fx("hc_l2").into(), value: fx("hc_v2").into() },
        ];
        let ctx = egui::Context::default();
        let mut got = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                got = draw(ui, &rows, &vals, Some(fx("hc_warn")));
            });
        });
        let r = got.expect("card drawn");
        assert!(r.width() <= MAX_W + 0.5, "card is {} wide", r.width());
        assert!(r.height() > 0.0);
        assert_eq!(draw_none(), None);
    }

    fn draw_none() -> Option<egui::Rect> {
        let ctx = egui::Context::default();
        let mut got = Some(egui::Rect::NOTHING);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| got = draw(ui, &[], &[], None));
        });
        got
    }

    #[test]
    fn line_joins_rows() {
        assert_eq!(line(&[row("Esc", "cancel"), row("A", "arc")]), "Esc — cancel · A — arc");
    }

    /// Arabic card text is joined and ordered for drawing like the rest of the interface
    /// (shot ar-dark showed it as loose reversed letters).
    #[test]
    fn arabic_card_text_is_shaped() {
        let ctx = egui::Context::default();
        let mut out = String::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| out = shown(ui, "تحريك: اختر نقطة النهاية", W));
        });
        assert!(out.chars().any(|c| matches!(c as u32, 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)), "{out:?}");
        let ctx = egui::Context::default();
        let mut en = String::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| en = shown(ui, "Move: pick the end point", W));
        });
        assert_eq!(en, "Move: pick the end point");
    }
}
