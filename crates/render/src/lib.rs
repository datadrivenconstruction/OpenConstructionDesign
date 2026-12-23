// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! ddc-render: wgpu viewport renderer (scene, chunks with culling and instancing, camera, picking,
//! offscreen). No UI dependencies.

pub mod accum;
pub mod anchor;
pub mod buflimit;
pub mod camera;
pub mod city;
#[cfg(feature = "gpu")]
pub mod gfx_probe;
pub mod graphics;
#[cfg(feature = "gpu")]
mod chunk_build;
#[cfg(feature = "gpu")]
mod share;
pub mod feature_edges;
pub mod chunks;
pub mod clip;
#[cfg(feature = "gpu")]
pub mod headless;
#[cfg(feature = "gpu")]
pub mod hiz;
pub mod leaves;
pub mod perf;
pub mod pick;
// progressive path tracer for presentation stills ("Beautiful shot")
pub mod pathtrace;
pub mod points;
pub mod prelink;
pub mod renderer;
pub mod reveal;
pub mod reveal_export;
pub mod gpu_cull;
pub mod grade;
pub mod grain;
pub mod room;
pub mod round;
pub mod stream;
pub mod scene;
pub mod selset;
mod shade;
pub mod sky;
#[cfg(feature = "gpu")]
mod soft_device;
#[cfg(feature = "gpu")]
pub mod synth;
#[doc(hidden)]
pub mod test_env;
pub mod texture;
#[cfg(feature = "gpu")]
mod texture_gpu;
pub mod viewfile;
pub mod vpack;

pub use camera::{OrbitCamera, Ray};
pub use chunks::{Inst, Instanced};
pub use clip::{Clip, HalfSpace};
pub use glam;
pub use graphics::{
    AdapterFacts, Adaptive, AoMode, Budgets, FrameFx, Health, Limits, PerfLevel, Rung, Tier,
};
pub use perf::{FrameStats, PerfConfig};
pub use pick::Hit;
pub use renderer::{FrameUniforms, Quality};
#[cfg(feature = "gpu")]
pub use renderer::{init_resolve_target, Renderer, Targets};
pub use scene::{
    is_card, is_foliage, is_translucent, tag_foliage, tag_rgb, Aabb, Scene, SceneMesh, Vertex, NO_SELECTION, TAG_DOOR,
    TAG_FOLIAGE, TAG_GLASS, TAG_MULLION, TAG_PANEL, TAG_RGB, TAG_SLAB, TAG_TRANSLUCENT, TAG_WINDOW,
};
#[cfg(feature = "gpu")]
pub use wgpu;

// 3D views: navigation, styles, section fill
pub mod caps;
pub mod cascades;
pub mod cutlines;
pub mod nav;
pub mod style;
pub mod sun;
pub use nav::{Move, Pose, Transition};
pub use style::{SkyPreset, VisualStyle};
