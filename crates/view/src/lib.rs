// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! ddc-view: what a viewer needs beside the renderer. No UI toolkit, no project database.

pub mod chain;
pub mod fill;
pub mod measure;
mod memory;
mod paging;
pub mod section;
pub mod select;
mod file;
mod source;
mod viewer;
pub mod visible;

pub use ddc_render::{
    camera, caps, clip, glam, nav, pick, scene, style, tag_rgb, Aabb, Clip, HalfSpace, Hit, Inst,
    Instanced, Move, OrbitCamera, Pose, Ray, Scene, SceneMesh, Transition,
};
pub use file::ViewSource;
pub use memory::MemorySource;
pub use paging::*;
pub use source::*;
pub use viewer::Viewer;
