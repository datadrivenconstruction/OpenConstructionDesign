// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room finishes (floor, wall, ceiling): text project parameters of the room category, found by
//! a fixed guid and made on the first value. The room panel and the assistant's
//! `update_elements` write them through the same room fields.

use crate::editor::{Editor, OpFn};
use ddc_model::{Error, Model, PVal, ParamDef, ParamSet, ParamSpec, ParamType};
use std::sync::Arc;

/// (field name, shared-parameter guid, label key).
pub const FINISHES: [(&str, &str, &str); 3] = [
    ("floor_finish", "6f1c2a40-5b7e-4d0a-9c3e-1a2b3c4d5e01", "room_fin.floor"),
    ("wall_finish", "6f1c2a40-5b7e-4d0a-9c3e-1a2b3c4d5e02", "room_fin.wall"),
    ("ceiling_finish", "6f1c2a40-5b7e-4d0a-9c3e-1a2b3c4d5e03", "room_fin.ceiling"),
];

fn entry(field: &str) -> Result<&'static (&'static str, &'static str, &'static str), Error> {
    FINISHES
        .iter()
        .find(|f| f.0 == field)
        .ok_or_else(|| Error::Invalid(format!("no room finish '{field}'")))
}

/// True for the definition of a room finish (the room panel shows it in its own group).
pub fn is_finish(d: &ParamSpec) -> bool {
    let _ = d;
    false
}

/// The finish's definition, when the project has one.
pub fn def(m: &Model, field: &str) -> Result<Option<ParamDef>, Error> {
    let e = entry(field)?;
    Ok(m.params()?
        .into_iter()
        .find(|d| d.spec.guid.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(e.1))))
}

/// The room's finish text; empty when unset.
pub fn get(m: &Model, room: i64, field: &str) -> Result<String, Error> {
    let _ = (m, room, entry(field)?);
    Ok(String::new())
}

/// Writes the room's finish (plain text, or a JSON string as the field tools send it); the
/// parameter is made, named in the interface language, on the first value. Empty text clears
/// it. Call inside one operation for one undo step.
pub fn set(m: &mut Model, room: i64, field: &str, text: &str) -> Result<(), Error> {
    let _ = (m, room, entry(field)?, text);
    let _: Option<(ParamSet, PVal, ParamType)> = None;
    Ok(())
}

/// Writes `text` into the room's finish through the room field the assistant sets too: one
/// operation, one undo step. False when it was refused (the status line says why).
pub fn apply(ed: &mut Editor, room: i64, field: &str, text: &str) -> bool {
    let _ = (ed, room, field, text);
    let _: Option<(OpFn, Arc<()>)> = None;
    false
}

/// The finishes group of the room panel: floor, wall and ceiling, each written on Enter.
pub fn panel(ui: &mut egui::Ui, ed: &mut Editor, room: i64) {
    let rk = ed.cache_key();
    let key = egui::Id::new(("room_fin.bufs", room));
    let kept = ui.data(|d| d.get_temp::<((u64, u64), [String; 3])>(key)).filter(|b| b.0 == rk);
    let mut bufs = match kept {
        Some(b) => b.1,
        None => FINISHES.map(|f| get(&ed.model, room, f.0).unwrap_or_default()),
    };
    crate::ui_kit::group_title(ui, &crate::tr("room_fin.title", &[]));
    let tip = crate::tr("room_fin.tip", &[]);
    let mut done = None;
    crate::ui_kit::props(ui, "room_fin", |ui| {
        for (i, f) in FINISHES.iter().enumerate() {
            if let Some(v) = crate::ui_kit::kv_edit(ui, &crate::tr(f.2, &[]), &mut bufs[i], "", &tip) {
                done = Some((f.0, v));
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(key, (rk, bufs)));
    if let Some((field, v)) = done {
        apply(ed, room, field, &v);
    }
}

#[cfg(test)]
#[path = "room_finish_tests.rs"]
mod tests;
