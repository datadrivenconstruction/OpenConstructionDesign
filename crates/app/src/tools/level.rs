// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Level: in a section or elevation a click places a level at the cursor elevation with an
//! auto-name, a typed elevation places it exactly there; outside a section the command opens the level dialog. The active level is unchanged.

use crate::editor::Editor;
use crate::shell::EditorApp;
use crate::ui_kit::Tokens;
use crate::units::{format_length, parse_typed_signed, typed_error_text, typed_unfinished, ui_decimal_mark, InputError};
use egui::{self, Pos2, Rect, Stroke};

/// Elevation snap step, m.
const STEP: f64 = 0.05;
/// An elevation counts as taken if a level is closer than this, m.
const TAKEN: f64 = 0.01;

fn snap_z(z: f64) -> f64 {
    (z / STEP).round() * STEP
}

fn taken(ed: &Editor, z: f64) -> bool {
    ed.levels().iter().any(|l| (l.2 - z).abs() < TAKEN)
}

/// New level at an elevation (snapped); None — elevation taken or the model refused.
pub fn place(ed: &mut Editor, z: f64) -> Option<i64> {
    place_exact(ed, snap_z(z))
}

fn place_exact(ed: &mut Editor, z: f64) -> Option<i64> {
    if taken(ed, z) {
        ed.status = Some(crate::tr("tool.err.level_taken", &[]));
        return None;
    }
    let name = ed.next_level_name(z);
    let cur = ed.level;
    let id = ed.add_level(&name, z)?;
    ed.set_level(cur);
    Some(id)
}

/// The typed elevation; None with nothing typed.
pub fn typed(ed: &Editor, text: &str) -> Option<Result<f64, InputError>> {
    (!text.is_empty()).then(|| parse_typed_signed(text, ed.tool.units, ui_decimal_mark()))
}

/// New level exactly at the typed elevation. The text goes once the level is there; a refused one
/// stays to be corrected, with the reason said.
pub fn place_typed(ed: &mut Editor, text: &mut String) -> Option<i64> {
    let id = match typed(ed, text)? {
        Ok(z) => place_exact(ed, z)?,
        Err(e) => {
            ed.say(crate::status::Severity::Refusal, typed_error_text(&e, text, crate::ui_is_ru()));
            return None;
        }
    };
    text.clear();
    Some(id)
}

/// Line of the prospective level: name, elevation, distance to the level below.
pub fn overlay(p: &egui::Painter, rect: Rect, t: &Tokens, ed: &Editor, at: Option<(Pos2, f64)>, text: &str) {
    let Some((h, z)) = at else { return };
    let bad = matches!(typed(ed, text), Some(Err(_))) && !typed_unfinished(text);
    let z = if text.is_empty() { snap_z(z) } else { z };
    let col = match bad {
        true => t.warning,
        false if taken(ed, z) => t.text_dim,
        false => t.accent,
    };
    p.line_segment(
        [Pos2::new(rect.left(), h.y), Pos2::new(rect.right(), h.y)],
        Stroke::new(1.5, col),
    );
    let u = ed.tool.units;
    let name = ed.next_level_name(z);
    let mut label = format!("{name}  {}", format_length(z, u));
    let below = ed
        .levels()
        .iter()
        .map(|l| l.2)
        .filter(|e| *e < z - TAKEN)
        .fold(f64::NEG_INFINITY, f64::max);
    if below.is_finite() {
        label += &format!("  Δ{}", format_length(z - below, u));
    }
    if !text.is_empty() {
        label = format!("{text}▏  {label}");
    }
    p.text(
        Pos2::new(rect.left() + 16.0, h.y - 4.0),
        egui::Align2::LEFT_BOTTOM,
        label,
        ddc_ui::typo::font(ddc_ui::theme::Role::Body),
        col,
    );
}

fn h_level(app: &mut EditorApp) {
    if app.start_level_tool() {
        app.ed.status = Some(crate::tr("hint.level.place", &[]));
    } else {
        app.start_level_edit(None);
    }
}

pub fn register(app: &mut EditorApp) {
    app.register_command("arch.level", h_level);
}

#[cfg(test)]
mod level_help_tests {
    use ddc_ui::i18n::Lang;

    /// On a plan the command opens a window: its help says so.
    #[test]
    fn the_level_help_tells_about_the_plan() {
        for (lang, word) in [(Lang::En, "plan view"), (Lang::De, "Grundriss"), (Lang::Ar, "المسقط")] {
            for id in ["cmd.arch.level.desc", "cmd.str.level.desc", "cmd.mgr.level.desc"] {
                let text = crate::catalog().t_in(lang, id);
                assert!(text.contains(word), "{lang:?} {id}: {text}");
            }
        }
    }
}
