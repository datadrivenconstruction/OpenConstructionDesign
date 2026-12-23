// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! ddc-view: what a viewer needs beside the renderer. No UI toolkit, no project database.

mod file;
mod source;

pub use ddc_render::{Aabb, Inst, Instanced, SceneMesh};
pub use file::ViewSource;
pub use source::*;
