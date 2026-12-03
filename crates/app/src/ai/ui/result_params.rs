// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The Parameters tab of an applied result.

use super::result_tabs::{Count, ResultInfo};
use super::{Action, Cx};
use crate::shell::EditorApp;
use ddc_model::ElKey;
use egui::Ui;

/// False keeps the tab off the strip.
pub const READY: bool = false;

#[derive(Default)]
pub struct State;

/// What a button of the tab asks for; runs after the draw.
pub enum Do {}

/// Before the draw, every frame with a result: `r.key` differs when the model is another one.
pub fn sync(_st: &mut State, _app: &mut EditorApp, _r: &ResultInfo, _open: bool) {}

pub fn count(_st: &State, _r: &ResultInfo) -> Option<Count> {
    None
}

pub fn show(
    _ui: &mut Ui,
    _cx: &Cx<'_>,
    _st: &State,
    _r: &ResultInfo,
    _acts: &mut Vec<Action>,
    _hot: &mut Option<Vec<ElKey>>,
) {
}

pub fn act(_st: &mut State, _app: &mut EditorApp, _r: &ResultInfo, d: Do) {
    match d {}
}

/// What the open tab previews in the views.
pub fn preview(_st: &State) -> Option<std::sync::Arc<crate::ai::PreviewSet>> {
    None
}
