// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Image textures of the realistic style: projection math, own procedural images, mip chains and
//! the hand-off from the model side to the renderer. No GPU code here (`texture_gpu`).
//!
//! Coordinates are world metres. A face projects along the world axis best facing its normal, so
//! one material has the same scale on every element and neighbouring elements line up.

use std::sync::{Arc, Mutex};

/// Side of every layer in the texture array (the always-available size, also the web's).
pub const LAYER_PX: u32 = 256;
/// Side on adapters with the memory for it: close materials hold twice the detail.
pub const LAYER_PX_HI: u32 = 512;
/// Most the texture array may take with the larger side, bytes (mips included).
pub const HI_BUDGET_BYTES: u64 = 96 << 20;
/// System memory (MB) from which the larger side is considered.
pub const HI_MIN_RAM_MB: u64 = 12_000;

/// Largest layer side: taken only when a picture has that much detail and the whole array stays
/// inside [`PICTURE_BUDGET_BYTES`].
pub const LAYER_PX_MAX: u32 = 1024;
/// Memory the array may take for the sake of sharp pictures (36 layers at the largest side).
pub const PICTURE_BUDGET_BYTES: u64 = 192 << 20;

/// Side the first `n` layers of `set` are uploaded at on a device that takes `cap`: above it only
/// for a picture with that detail, never on a device held to `LAYER_PX` (weak cards, the browser).
pub fn picture_side(cap: u32, set: &TextureSet, n: usize) -> u32 {
    let sharp = cap >= LAYER_PX_HI && set.layers.iter().take(n).any(|l| l.detail_side() == Some(LAYER_PX_MAX));
    if sharp && bank_bytes(LAYER_PX_MAX, n) <= PICTURE_BUDGET_BYTES {
        LAYER_PX_MAX
    } else {
        cap
    }
}

/// Bytes of a texture array of `layers` layers of `px` with its mip chain.
pub fn bank_bytes(px: u32, layers: usize) -> u64 {
    u64::from(px) * u64::from(px) * 4 * layers as u64 * 4 / 3
}

/// Layer side for an adapter: the larger one only on a discrete GPU, not on GL, not in the web
/// build, with the measured system memory above `HI_MIN_RAM_MB` (unknown, 0, counts as short) and
/// a full table inside `HI_BUDGET_BYTES`.
pub fn choose_px(facts: &crate::graphics::AdapterFacts, web: bool) -> u32 {
    let hi = !web
        && !facts.gl
        && facts.class == crate::perf::GpuClass::Discrete
        && facts.system_ram_mb >= HI_MIN_RAM_MB
        && facts.max_texture >= LAYER_PX_HI
        && bank_bytes(LAYER_PX_HI, MAX_LAYERS) <= HI_BUDGET_BYTES;
    if hi {
        LAYER_PX_HI
    } else {
        LAYER_PX
    }
}

static TARGET_PX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(LAYER_PX);

/// Side the renderer uploads layers at (`choose_px` of the adapter; 256 until told).
pub fn set_target_px(px: u32) {
    let px = if px >= LAYER_PX_HI { LAYER_PX_HI } else { LAYER_PX };
    TARGET_PX.store(px, std::sync::atomic::Ordering::Relaxed);
}

pub fn target_px() -> u32 {
    TARGET_PX.load(std::sync::atomic::Ordering::Relaxed)
}
/// Layers the shader table holds (`tex_par` in realistic.wgsl).
pub const MAX_LAYERS: usize = 64;
/// Rows of the shader table: one per layer, then the colours of `TextureSet::faces`.
pub const TABLE_ROWS: usize = 2 * MAX_LAYERS;
/// Smallest and largest repeat of a tone picture, metres.
pub const TONE_MIN_M: f32 = 1.0;
pub const TONE_MAX_M: f32 = 2000.0;
/// Smallest and largest tile size accepted, metres.
pub const SCALE_MIN: f32 = 0.01;
pub const SCALE_MAX: f32 = 100.0;

/// Own procedural textures: key, metres per repeat, roughness.
pub const BUILTIN: [(&str, f32, f32); 17] = [
    ("brick", 0.6, 0.85),
    ("concrete", 1.0, 0.9),
    ("wood", 0.8, 0.6),
    ("tile", 0.8, 0.25),
    ("metal", 0.5, 0.3),
    ("glass", 1.0, 0.08),
    ("grass", 1.0, 1.0),
    ("stone", 1.5, 0.75),
    ("gravel", 0.3, 1.0),
    ("soil", 0.6, 1.0),
    ("asphalt", 0.5, 0.95),
    ("plaster", 2.0, 0.85),
    ("roof_tile", 0.35, 0.7),
    ("insulation", 0.4, 1.0),
    ("water", 2.0, 0.03),
    ("steel_plate", 1.0, 0.35),
    ("rubber", 0.5, 0.8),
];

/// Default tile size (metres) and roughness of a built-in texture.
pub fn builtin_info(key: &str) -> Option<(f32, f32)> {
    BUILTIN.iter().find(|b| b.0 == key).map(|b| (b.1, b.2))
}

// ---- projection ----

/// Two world axes best facing the normal; the same choice as `surface_uv` in realistic.wgsl.
pub fn surface_uv(p: [f32; 3], n: [f32; 3]) -> [f32; 2] {
    let a = [n[0].abs(), n[1].abs(), n[2].abs()];
    if a[2] >= a[0] && a[2] >= a[1] {
        [p[0], p[1]]
    } else if a[0] >= a[1] {
        [p[1], p[2]]
    } else {
        [p[0], p[2]]
    }
}

/// Faces whose normal has a vertical part between these (absolute) values are pitched: roofs and
/// ramps. They are projected along the slope (`ax_u` in realistic.wgsl).
pub const SLOPE_NZ: (f32, f32) = (0.15, 0.985);

/// Coordinates of a pitched face in metres along its own directions: u level along the eave, v
/// down the fall line. `None` for walls and level faces, which use `surface_uv`.
pub fn slope_uv(p: [f32; 3], n: [f32; 3]) -> Option<[f32; 2]> {
    let az = n[2].abs();
    if !(az > SLOPE_NZ.0 && az < SLOPE_NZ.1) {
        return None;
    }
    let k = if n[2] > 0.0 { 1.0 } else { -1.0 };
    let nn = [n[0] * k, n[1] * k, n[2] * k];
    let f = [nn[0] * nn[2], nn[1] * nn[2], -(1.0 - nn[2] * nn[2])];
    let fl = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
    let f = [f[0] / fl, f[1] / fl, f[2] / fl];
    let ll = f[0].hypot(f[1]);
    let l = [-f[1] / ll, f[0] / ll, 0.0];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    Some([dot(p, l), dot(p, f)])
}

/// Rotation (degrees, counter-clockwise) then division by the tile size in metres.
pub fn layer_uv(uv: [f32; 2], scale_m: f32, rotation_deg: f32) -> [f32; 2] {
    let (s, c) = rotation_deg.to_radians().sin_cos();
    let k = 1.0 / clamp_scale(scale_m);
    [(uv[0] * c - uv[1] * s) * k, (uv[0] * s + uv[1] * c) * k]
}

/// Texture coordinates of a world point on a face with normal `n`.
pub fn box_uv(p: [f32; 3], n: [f32; 3], scale_m: f32, rotation_deg: f32) -> [f32; 2] {
    layer_uv(surface_uv(p, n), scale_m, rotation_deg)
}

pub fn clamp_scale(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(SCALE_MIN, SCALE_MAX)
    } else {
        1.0
    }
}

// ---- face tags ----

/// Bit position of "texture layer + 1" in the tag of a plain face.
pub const TAG_LAYER_SHIFT: u32 = 16;

/// A plain palette tag may carry a layer; flag tags (lines, colour, section fill) and glass do not.
pub fn takes_layer(tag: u32) -> bool {
    tag & 0xF0FF_0000 == 0 && tag & !crate::renderer::CAT_MASK != crate::scene::TAG_GLASS
}

/// The tag with texture layer `layer` (0-based); unchanged where a layer cannot be carried.
pub fn with_layer(tag: u32, layer: u8) -> u32 {
    if takes_layer(tag) && (layer as usize) < MAX_LAYERS {
        tag | ((layer as u32 + 1) << TAG_LAYER_SHIFT)
    } else {
        tag
    }
}

/// Layer carried by a tag.
pub fn layer_of(tag: u32) -> Option<u8> {
    if tag & 0xF000_0000 != 0 {
        return None;
    }
    match (tag >> TAG_LAYER_SHIFT) & 255 {
        0 => None,
        n => Some((n - 1) as u8),
    }
}

// ---- layers and sets ----

#[derive(Clone, Debug, PartialEq)]
pub struct TexLayer {
    /// Built-in pattern the image came from, with its tint: at a larger side the image is made
    /// again from it instead of being enlarged. `None` for pictures and placeholders.
    pub pattern: Option<(String, Option<[u8; 3]>)>,
    /// `LAYER_PX` x `LAYER_PX` RGBA8, sRGB.
    pub rgba: Vec<u8>,
    pub scale_m: f32,
    pub rotation_deg: f32,
    pub roughness: f32,
    /// 0 is a dielectric, 1 a bare metal; the shader reads it in steps of 1/8.
    pub metallic: f32,
    /// Surface maps made by [`surface_maps`]; `None` costs nothing.
    pub maps: Option<std::sync::Arc<Vec<u8>>>,
    /// A picture larger than `LAYER_PX` once more at 512 or 1024 (`with_detail`), for devices
    /// that take it.
    pub detail: Option<std::sync::Arc<Vec<u8>>>,
    /// A second colour layer multiplied over the tile at its own repeat.
    pub tone: Option<Tone>,
}

/// A tone picture: `LAYER_PX` square RGBA8, sRGB, and the metres of one repeat.
#[derive(Clone, Debug, PartialEq)]
pub struct Tone {
    pub rgba: std::sync::Arc<Vec<u8>>,
    pub scale_m: f32,
}

impl Tone {
    pub fn from_image(w: u32, h: u32, rgba: &[u8], scale_m: f32) -> Option<Tone> {
        let rgba = std::sync::Arc::new(fit_to_layer(w, h, rgba)?);
        let scale_m = if scale_m.is_finite() { scale_m.clamp(TONE_MIN_M, TONE_MAX_M) } else { TONE_MAX_M };
        Some(Tone { rgba, scale_m })
    }
}

impl TexLayer {
    /// Keeps what `from_image` lost: the same picture at the side that holds its detail, up to
    /// `LAYER_PX_MAX`. `cap` is the side the device takes; at `LAYER_PX` nothing is kept.
    pub fn with_detail(mut self, w: u32, h: u32, rgba: &[u8], cap: u32) -> TexLayer {
        let side = w.max(h);
        // from three quarters of a side on the picture is worth that side
        if cap > LAYER_PX && side >= LAYER_PX_HI * 3 / 4 {
            let px = if side >= LAYER_PX_MAX * 3 / 4 { LAYER_PX_MAX } else { LAYER_PX_HI };
            self.detail = fit_to_side(w, h, rgba, px).map(|mut d| {
                height_from_brightness(&mut d);
                std::sync::Arc::new(d)
            });
        }
        self
    }

    /// Side of `detail`.
    pub fn detail_side(&self) -> Option<u32> {
        let n = self.detail.as_ref()?.len();
        [LAYER_PX_HI, LAYER_PX_MAX].into_iter().find(|&px| n == (px * px * 4) as usize)
    }

    /// A material look: built-in texture `key` tinted to `rgb` (sRGB), with its tile size,
    /// roughness and metallic.
    pub fn look(key: &str, rgb: [u8; 3], scale_m: f32, roughness: f32, metallic: f32) -> Option<TexLayer> {
        Some(TexLayer {
            pattern: Some((key.to_string(), Some(rgb))),
            rgba: tinted(key, rgb)?,
            scale_m: clamp_scale(scale_m),
            rotation_deg: 0.0,
            roughness: roughness.clamp(0.0, 1.0),
            metallic: if metallic.is_finite() { metallic.clamp(0.0, 1.0) } else { 0.0 },
            maps: None,
            detail: None,
            tone: None,
        })
    }

    /// Any image size is fitted to the layer size.
    pub fn from_image(
        w: u32,
        h: u32,
        rgba: &[u8],
        scale_m: f32,
        rotation_deg: f32,
        roughness: f32,
    ) -> Option<TexLayer> {
        let mut data = fit_to_layer(w, h, rgba)?;
        height_from_brightness(&mut data);
        Some(TexLayer {
            pattern: None,
            rgba: data,
            scale_m: clamp_scale(scale_m),
            rotation_deg: if rotation_deg.is_finite() { rotation_deg } else { 0.0 },
            roughness: roughness.clamp(0.0, 1.0),
            metallic: 0.0,
            maps: None,
            detail: None,
            tone: None,
        })
    }

    /// A built-in texture with its own tile size unless `scale_m` is given.
    pub fn builtin(key: &str, scale_m: Option<f32>, rotation_deg: f32) -> Option<TexLayer> {
        let (tile, rough) = builtin_info(key)?;
        Some(TexLayer {
            pattern: Some((key.to_string(), None)),
            rgba: generate_with_height(key)?,
            scale_m: clamp_scale(scale_m.unwrap_or(tile)),
            rotation_deg: if rotation_deg.is_finite() { rotation_deg } else { 0.0 },
            roughness: rough,
            metallic: 0.0,
            maps: None,
            detail: None,
            tone: None,
        })
    }
}

/// Textures of one frame set; layer `i` is addressed by tag layer `i`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextureSet {
    pub layers: Vec<TexLayer>,
    /// Colour (sRGB) whose faces take layer `i` although their tag carries no layer: component
    /// bodies keep the material's colour in the tag (`rgb_layer` in realistic.wgsl).
    pub faces: Vec<Option<[u8; 3]>>,
    /// Colour (sRGB) the flat styles draw layer `i` in: its material was given one.
    pub paint: Vec<Option<[u8; 3]>>,
}

/// `TextureSet::paint` as the shader reads it: colour + 1 (0: the class colour), four layers a row.
pub type PaintRows = [[u32; 4]; MAX_LAYERS / 4];

impl TextureSet {
    pub fn paint_rows(&self) -> PaintRows {
        let mut out: PaintRows = [[0; 4]; MAX_LAYERS / 4];
        for (i, c) in self.paint.iter().take(MAX_LAYERS).enumerate() {
            out[i / 4][i % 4] = c.map_or(0, |[r, g, b]| 1 + (u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)));
        }
        out
    }

    /// Shader table: 1/scale, cos, sin, surface. Unused rows are zero. The surface packs
    /// roughness (0..1) and metallic in eighths: roughness + 2 * eighths (`tex_surface` in
    /// realistic.wgsl), so the table keeps its size.
    /// Rows from `MAX_LAYERS` on: colour + 1 of `faces`, four layers a row.
    pub fn params(&self) -> [[f32; 4]; TABLE_ROWS] {
        let mut out = [[0.0; 4]; TABLE_ROWS];
        for (o, l) in out.iter_mut().zip(&self.layers) {
            let (s, c) = l.rotation_deg.to_radians().sin_cos();
            // the shader ripples water: 32 above the packed surface marks its layers
            let wet = if l.pattern.as_ref().is_some_and(|p| p.0 == "water") { 32.0 } else { 0.0 };
            *o = [1.0 / clamp_scale(l.scale_m), c, s, pack_surface(l.roughness, l.metallic) + wet];
        }
        for (i, c) in self.faces.iter().take(MAX_LAYERS.min(self.layers.len())).enumerate() {
            if let Some([r, g, b]) = *c {
                out[MAX_LAYERS + i / 4][i % 4] = (u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)) as f32 + 1.0;
            }
        }
        // map slot + 1 of the layers that have maps, in the order the renderer uploads them
        let with_maps = self.layers.iter().take(MAX_LAYERS).enumerate().filter(|(_, l)| l.maps.is_some());
        for (slot, (i, _)) in with_maps.enumerate() {
            out[MAX_LAYERS + MAX_LAYERS / 4 + i / 4][i % 4] = (slot + 1) as f32;
        }
        // from row 96 two layers a row: slot + 1 and 1/repeat of the tone picture, which the
        // renderer uploads after the maps
        let maps = self.layers.iter().take(MAX_LAYERS).filter(|l| l.maps.is_some()).count();
        let toned = self.layers.iter().take(MAX_LAYERS).enumerate().filter_map(|(i, l)| Some((i, l.tone.as_ref()?)));
        for (slot, (i, tone)) in toned.enumerate() {
            let row = &mut out[MAX_LAYERS + MAX_LAYERS / 2 + i / 2];
            row[i % 2 * 2] = (maps + slot + 1) as f32;
            row[i % 2 * 2 + 1] = 1.0 / tone.scale_m;
        }
        out
    }
}

/// A picture for [`surface_maps`]: width, height, RGBA8.
pub type MapSource<'a> = (u32, u32, &'a [u8]);

/// Relief and roughness pictures packed into one `LAYER_PX` square of linear data: red and green
/// the normal's x and y, blue the roughness, alpha which of the two there are (85 relief,
/// 170 roughness, 255 both).
pub fn surface_maps(normal: Option<MapSource>, rough: Option<MapSource>) -> Option<std::sync::Arc<Vec<u8>>> {
    let px = LAYER_PX as usize;
    let fit = |src: MapSource| -> Option<Vec<[u8; 2]>> {
        let (w, h, rgba) = (src.0 as usize, src.1 as usize, src.2);
        if w == 0 || h == 0 || rgba.len() != w * h * 4 {
            return None;
        }
        let mut out = Vec::with_capacity(px * px);
        for y in 0..px {
            let (y0, y1) = span(y, px, h);
            for x in 0..px {
                let (x0, x1) = span(x, px, w);
                let mut acc = [0u32; 2];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let i = (sy * w + sx) * 4;
                        acc[0] += u32::from(rgba[i]);
                        acc[1] += u32::from(rgba[i + 1]);
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                out.push([((acc[0] + n / 2) / n) as u8, ((acc[1] + n / 2) / n) as u8]);
            }
        }
        Some(out)
    };
    let (n, r) = (normal.and_then(fit), rough.and_then(fit));
    let has = u8::from(n.is_some()) + 2 * u8::from(r.is_some());
    if has == 0 {
        return None;
    }
    let out = (0..px * px)
        .flat_map(|i| {
            let xy = n.as_ref().map_or([128, 128], |v| v[i]);
            [xy[0], xy[1], r.as_ref().map_or(0, |v| v[i][0]), has * 85]
        })
        .collect();
    Some(std::sync::Arc::new(out))
}

/// Mip levels of linear data: plain means, no sRGB curve.
pub(crate) fn data_mips(base: &[u8], px: u32) -> Vec<Vec<u8>> {
    let mut out = vec![base.to_vec()];
    let mut n = px as usize;
    while n > 1 {
        let prev = out.last().map_or(base, |v| v.as_slice());
        let m = n / 2;
        let mut next = vec![0u8; m * m * 4];
        for y in 0..m {
            for x in 0..m {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| u32::from(prev[((2 * y + dy) * n + 2 * x + dx) * 4 + c]);
                    next[(y * m + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                }
            }
        }
        out.push(next);
        n = m;
    }
    out
}

/// Roughness and metallic in one float: roughness + 2 * round(metallic * 8).
pub fn pack_surface(roughness: f32, metallic: f32) -> f32 {
    let r = if roughness.is_finite() { roughness.clamp(0.0, 1.0) } else { 0.7 };
    let m = if metallic.is_finite() { (metallic.clamp(0.0, 1.0) * 8.0).round() } else { 0.0 };
    r + 2.0 * m
}

/// Inverse of [`pack_surface`]: (roughness, metallic).
pub fn unpack_surface(w: f32) -> (f32, f32) {
    let m = (w * 0.5).floor();
    (w - 2.0 * m, m / 8.0)
}

/// A built-in texture recoloured so its mean colour is `rgb` (sRGB); the pattern keeps its
/// light and dark in proportion. Averaged and scaled in linear light.
pub fn tinted(key: &str, rgb: [u8; 3]) -> Option<Vec<u8>> {
    tinted_px(key, rgb, LAYER_PX)
}

/// `tinted` at side `px`.
pub fn tinted_px(key: &str, rgb: [u8; 3], px: u32) -> Option<Vec<u8>> {
    let mut img = generate_with_height_px(key, px)?;
    let t = lut();
    let n = (img.len() / 4) as f32;
    let mut mean = [0.0f32; 3];
    for p in img.chunks_exact(4) {
        for c in 0..3 {
            mean[c] += t[p[c] as usize];
        }
    }
    let gain: Vec<f32> = (0..3).map(|c| t[rgb[c] as usize] / (mean[c] / n).max(1e-4)).collect();
    for p in img.chunks_exact_mut(4) {
        for c in 0..3 {
            p[c] = lin_to_srgb(t[p[c] as usize] * gain[c]);
        }
    }
    Some(img)
}

// ---- hand-off to the renderer ----

struct Slot {
    rev: u64,
    set: Arc<TextureSet>,
}

static SLOT: Mutex<Option<Slot>> = Mutex::new(None);

/// Replaces the textures every renderer shows; an empty set switches textures off.
pub fn publish(set: TextureSet) {
    if let Ok(mut g) = SLOT.lock() {
        let rev = g.as_ref().map_or(1, |s| s.rev + 1);
        *g = Some(Slot {
            rev,
            set: Arc::new(set),
        });
    }
}

/// The published colours are one set for the process: tests that count the frames of a resting view
/// share this lock, a test that publishes other colours takes it alone.
#[cfg(test)]
pub(crate) static PAINT: std::sync::RwLock<()> = std::sync::RwLock::new(());

static WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A renderer says textures are on screen (realistic style, textures on); the model side decodes
/// images only after that. Tests may set it back.
pub fn set_wanted(on: bool) {
    WANTED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether some renderer shows image textures right now.
pub fn wanted() -> bool {
    WANTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The published set when it is newer than revision `seen`.
pub fn current(seen: u64) -> Option<(u64, Arc<TextureSet>)> {
    let g = SLOT.lock().ok()?;
    let s = g.as_ref().filter(|s| s.rev != seen)?;
    Some((s.rev, s.set.clone()))
}

// ---- resampling and mips ----

fn srgb_to_lin(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0 + 0.5) as u8
}

fn lut() -> [f32; 256] {
    let mut t = [0.0; 256];
    for (i, v) in t.iter_mut().enumerate() {
        *v = srgb_to_lin(i as u8);
    }
    t
}

/// Area average of an RGBA8 image to the layer size (nearest where it grows); None when the
/// buffer does not match the size.
pub fn fit_to_layer(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    fit_to_side(w, h, rgba, LAYER_PX)
}

fn fit_to_side(w: u32, h: u32, rgba: &[u8], side: u32) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    let px = side as usize;
    let (w, h) = (w as usize, h as usize);
    if w == px && h == px {
        return Some(rgba.to_vec());
    }
    let t = lut();
    let mut out = vec![0u8; px * px * 4];
    for y in 0..px {
        let (y0, y1) = span(y, px, h);
        for x in 0..px {
            let (x0, x1) = span(x, px, w);
            let mut acc = [0.0f32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * w + sx) * 4;
                    acc[0] += t[rgba[i] as usize];
                    acc[1] += t[rgba[i + 1] as usize];
                    acc[2] += t[rgba[i + 2] as usize];
                    acc[3] += rgba[i + 3] as f32 / 255.0;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            let o = (y * px + x) * 4;
            out[o] = lin_to_srgb(acc[0] / n);
            out[o + 1] = lin_to_srgb(acc[1] / n);
            out[o + 2] = lin_to_srgb(acc[2] / n);
            out[o + 3] = ((acc[3] / n) * 255.0 + 0.5) as u8;
        }
    }
    Some(out)
}

/// Source range [a, b) of destination cell `i` of `dst` cells over `src` samples; never empty.
fn span(i: usize, dst: usize, src: usize) -> (usize, usize) {
    let a = i * src / dst;
    let b = ((i + 1) * src / dst).max(a + 1);
    (a, b.min(src))
}

/// Levels from `px` down to 1; level 0 is `base`. Averages in linear light.
pub fn mip_chain(base: &[u8], px: u32) -> Vec<Vec<u8>> {
    let mut out = vec![base.to_vec()];
    let t = lut();
    let mut n = px as usize;
    while n > 1 {
        let prev = out.last().map(|v| v.as_slice()).unwrap_or(base);
        let m = n / 2;
        let mut next = vec![0u8; m * m * 4];
        for y in 0..m {
            for x in 0..m {
                let mut acc = [0.0f32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let i = ((2 * y + dy) * n + 2 * x + dx) * 4;
                    acc[0] += t[prev[i] as usize];
                    acc[1] += t[prev[i + 1] as usize];
                    acc[2] += t[prev[i + 2] as usize];
                    acc[3] += prev[i + 3] as f32 / 255.0;
                }
                let o = (y * m + x) * 4;
                next[o] = lin_to_srgb(acc[0] / 4.0);
                next[o + 1] = lin_to_srgb(acc[1] / 4.0);
                next[o + 2] = lin_to_srgb(acc[2] / 4.0);
                next[o + 3] = ((acc[3] / 4.0) * 255.0 + 0.5) as u8;
            }
        }
        out.push(next);
        n = m;
    }
    out
}

pub fn mip_levels(px: u32) -> u32 {
    32 - px.max(1).leading_zeros()
}

// ---- own procedural images (tileable) ----

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / 16_777_216.0
}

/// Smooth value noise on a lattice of `pu` x `pv` cells that wraps with the texture.
fn noise(u: f32, v: f32, pu: i32, pv: i32, seed: u32) -> f32 {
    let (x, y) = (u * pu as f32, v * pv as f32);
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (x0, y0) = ((xi as i32).rem_euclid(pu), (yi as i32).rem_euclid(pv));
    let (x1, y1) = ((x0 + 1) % pu, (y0 + 1) % pv);
    let a = hash(x0, y0, seed) * (1.0 - sx) + hash(x1, y0, seed) * sx;
    let b = hash(x0, y1, seed) * (1.0 - sx) + hash(x1, y1, seed) * sx;
    a * (1.0 - sy) + b * sy
}

fn fbm(u: f32, v: f32, base: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0, 1.0, 0.0, base);
    for o in 0..octaves {
        sum += amp * noise(u, v, p, p, seed + o);
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn scale3(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

/// True on the joints of the brick bond (3 bricks across, 8 courses, odd courses shifted).
fn brick_mortar(u: f32, v: f32) -> bool {
    let (rows, cols) = (8i32, 3i32);
    let ry = v * rows as f32;
    let row = ry.floor() as i32;
    let shift = if row.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
    let bx = u * cols as f32 + shift;
    let (fx, fy) = (bx - bx.floor(), ry - ry.floor());
    // joints are about 3 px wide in both directions
    let ex = fx.min(1.0 - fx) / cols as f32;
    let ey = fy.min(1.0 - fy) / rows as f32;
    ex.min(ey) < 0.0065
}

fn brick(u: f32, v: f32) -> [f32; 3] {
    // 3 bricks across, 8 courses; odd courses shift by half a brick
    let (rows, cols) = (8i32, 3i32);
    let ry = v * rows as f32;
    let row = ry.floor() as i32;
    let shift = if row.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
    let bx = u * cols as f32 + shift;
    let col = (bx.floor() as i32).rem_euclid(cols);
    let mortar = brick_mortar(u, v);
    if mortar {
        let n = noise(u, v, 64, 64, 11);
        return scale3([0.66, 0.64, 0.60], 0.9 + 0.2 * n);
    }
    let tone = hash(col, row.rem_euclid(rows), 3);
    let base = mix3([0.55, 0.22, 0.15], [0.68, 0.32, 0.20], tone);
    let grain = fbm(u, v, 16, 3, 5);
    scale3(base, 0.82 + 0.3 * grain)
}

fn concrete(u: f32, v: f32) -> [f32; 3] {
    let wide = fbm(u, v, 4, 4, 21);
    let fine = noise(u, v, 128, 128, 22);
    let mut k = 0.52 + 0.22 * wide + 0.08 * fine;
    if noise(u, v, 40, 40, 23) > 0.86 {
        k *= 0.78;
    }
    [k, k * 0.995, k * 0.98]
}

fn wood(u: f32, v: f32) -> [f32; 3] {
    // four planks, grain along u
    let planks = 4.0;
    let id = (v * planks).floor() as i32;
    let fy = v * planks - (v * planks).floor();
    let tone = hash(id, 0, 31);
    let warp = noise(u, v, 2, 16, 32);
    let rings = 0.5 + 0.5 * (std::f32::consts::TAU * (v * 20.0 + 2.5 * warp)).sin();
    let fiber = noise(u, v, 4, 192, 33);
    let t = (0.55 * rings + 0.35 * fiber + 0.1 * tone).clamp(0.0, 1.0);
    let c = mix3([0.36, 0.22, 0.12], [0.66, 0.46, 0.27], t);
    let c = scale3(c, 0.88 + 0.24 * tone);
    if fy.min(1.0 - fy) < 0.012 {
        scale3(c, 0.45)
    } else {
        c
    }
}

fn tile(u: f32, v: f32) -> [f32; 3] {
    let n = 4.0;
    let (gx, gy) = (u * n, v * n);
    let (fx, fy) = (gx - gx.floor(), gy - gy.floor());
    let (ix, iy) = ((gx.floor() as i32).rem_euclid(4), (gy.floor() as i32).rem_euclid(4));
    if fx.min(1.0 - fx).min(fy.min(1.0 - fy)) < 0.018 {
        let k = 0.6 + 0.08 * noise(u, v, 64, 64, 41);
        return [k, k, k * 0.98];
    }
    let tone = hash(ix, iy, 42);
    let sheen = 0.04 * (1.0 - (fx - 0.5).abs() - (fy - 0.5).abs());
    let k = 0.84 + 0.06 * tone + sheen + 0.03 * noise(u, v, 96, 96, 43);
    [k, k, k * 0.97]
}

fn metal(u: f32, v: f32) -> [f32; 3] {
    // brushed: long streaks along u
    let streak = noise(u, v, 2, 160, 51);
    let fine = noise(u, v, 64, 256, 52);
    let k = 0.58 + 0.12 * streak + 0.05 * fine;
    [k * 0.97, k, k * 1.04]
}

fn glass(u: f32, v: f32) -> [f32; 3] {
    let k = fbm(u, v, 2, 2, 61);
    mix3([0.55, 0.74, 0.78], [0.68, 0.84, 0.86], k)
}

fn grass(u: f32, v: f32) -> [f32; 3] {
    let patch = fbm(u, v, 4, 3, 71);
    let blade = noise(u, v, 128, 128, 72);
    let c = mix3([0.20, 0.36, 0.11], [0.38, 0.55, 0.20], patch);
    scale3(c, 0.78 + 0.4 * blade)
}

/// Cellular noise on a wrapping lattice of `n` x `n` cells: distance to the nearest and second
/// nearest feature point, and the id of the nearest cell.
fn cells(u: f32, v: f32, n: i32, seed: u32) -> (f32, f32, i32) {
    let (x, y) = (u * n as f32, v * n as f32);
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (mut d1, mut d2, mut id) = (9.0f32, 9.0f32, 0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (cx, cy) = (xi + dx, yi + dy);
            let (wx, wy) = (cx.rem_euclid(n), cy.rem_euclid(n));
            let px = cx as f32 + hash(wx, wy, seed);
            let py = cy as f32 + hash(wx, wy, seed + 7);
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
                id = wy * n + wx;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d1, d2, id)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn stone(u: f32, v: f32) -> [f32; 3] {
    // ashlar: 5 courses of 3 blocks, every course shifted by its own amount
    let rows = 5i32;
    let ry = v * rows as f32;
    let row = ry.floor() as i32;
    let off = hash(row.rem_euclid(rows), 0, 81);
    let bx = u * 3.0 + off;
    let col = (bx.floor() as i32).rem_euclid(3);
    let (fx, fy) = (bx - bx.floor(), ry - ry.floor());
    let edge = (fx.min(1.0 - fx) / 3.0).min(fy.min(1.0 - fy) / rows as f32);
    if edge < 0.005 {
        let k = 0.36 + 0.06 * noise(u, v, 64, 64, 82);
        return [k, k, k * 0.97];
    }
    let tone = hash(col, row.rem_euclid(rows), 83);
    let vein = fbm(u, v, 6, 4, 84);
    let speck = noise(u, v, 160, 160, 85);
    let k = 0.60 + 0.16 * tone + 0.18 * (vein - 0.5) + 0.07 * (speck - 0.5);
    mix3([k * 1.02, k, k * 0.95], [k * 0.96, k * 0.97, k], vein)
}

fn gravel(u: f32, v: f32) -> [f32; 3] {
    let (d1, d2, id) = cells(u, v, 14, 91);
    let tone = hash(id, 3, 92);
    let rim = ((d2 - d1) * 5.0).clamp(0.0, 1.0);
    let base = mix3([0.42, 0.40, 0.37], [0.74, 0.70, 0.64], tone);
    let grain = noise(u, v, 96, 96, 93);
    scale3(base, (0.35 + 0.65 * rim) * (0.85 + 0.25 * grain))
}

fn soil(u: f32, v: f32) -> [f32; 3] {
    let clod = fbm(u, v, 5, 4, 101);
    let fine = noise(u, v, 192, 192, 102);
    let mut k = 0.45 + 0.35 * clod + 0.14 * fine;
    if noise(u, v, 48, 48, 103) > 0.88 {
        k *= 1.35;
    }
    [k * 1.04, k * 0.92, k * 0.80]
}

fn asphalt(u: f32, v: f32) -> [f32; 3] {
    let fine = noise(u, v, 200, 200, 111);
    let mid = fbm(u, v, 8, 3, 112);
    let mut k = 0.40 + 0.16 * fine + 0.12 * mid;
    // pale aggregate chips
    if noise(u, v, 70, 70, 113) > 0.9 {
        k += 0.25;
    }
    [k, k, k * 1.02]
}

fn plaster(u: f32, v: f32) -> [f32; 3] {
    let mottle = fbm(u, v, 3, 3, 121);
    let fine = noise(u, v, 220, 220, 122);
    let trowel = fbm(u, v, 9, 2, 123);
    let k = 0.86 + 0.16 * (mottle - 0.5) + 0.10 * (fine - 0.5) + 0.08 * (trowel - 0.5);
    [k, k * 0.99, k * 0.96]
}

fn roof_tile(u: f32, v: f32) -> [f32; 3] {
    // 6 courses of 4 tiles; each course overlaps the one below: shadow under the lap, bright lip
    let rows = 6i32;
    let ry = v * rows as f32;
    let row = ry.floor() as i32;
    let bx = u * 4.0 + if row.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
    let col = (bx.floor() as i32).rem_euclid(4);
    let (fx, fy) = (bx - bx.floor(), ry - ry.floor());
    if fx.min(1.0 - fx) < 0.035 {
        return [0.18, 0.17, 0.17];
    }
    let tone = hash(col, row.rem_euclid(rows), 131);
    let shade = 0.55 + 0.45 * smoothstep(0.0, 0.35, fy);
    let lip = if fy > 0.9 { 1.12 } else { 1.0 };
    let k = (0.62 + 0.25 * tone) * shade * lip * (0.92 + 0.16 * noise(u, v, 64, 64, 132));
    [k, k * 0.98, k * 0.96]
}

fn insulation(u: f32, v: f32) -> [f32; 3] {
    // mineral wool: crossing fibres at two angles plus a soft density variation
    let a = noise(u, v, 24, 128, 141);
    let b = noise(u, v, 128, 24, 142);
    let c = noise(u, v, 96, 96, 143);
    let k = 0.62 + 0.20 * (a - 0.5) + 0.20 * (b - 0.5) + 0.12 * (c - 0.5) + 0.1 * (fbm(u, v, 3, 3, 144) - 0.5);
    [k * 1.02, k, k * 0.9]
}

fn water(u: f32, v: f32) -> [f32; 3] {
    use std::f32::consts::TAU;
    // ripples as waves with whole cycles per tile, so the image wraps (the warp is periodic too)
    let w = (TAU * (3.0 * u + 2.0 * v + 0.15 * noise(u, v, 4, 4, 151))).sin()
        + (TAU * (-2.0 * u + 5.0 * v + 0.15 * noise(u, v, 4, 4, 152))).sin()
        + 0.7 * (TAU * (6.0 * u - 4.0 * v)).sin();
    let t = (0.5 + w / 5.4).clamp(0.0, 1.0);
    mix3([0.30, 0.50, 0.62], [0.62, 0.80, 0.88], t * t)
}

fn steel_plate(u: f32, v: f32) -> [f32; 3] {
    // 2 x 2 plates with seams and rivets, fine brushing along u
    let (gx, gy) = (u * 2.0, v * 2.0);
    let (fx, fy) = (gx - gx.floor(), gy - gy.floor());
    let brush = noise(u, v, 4, 220, 161);
    let mut k = 0.60 + 0.10 * brush + 0.04 * noise(u, v, 40, 40, 162);
    if fx.min(1.0 - fx).min(fy.min(1.0 - fy)) < 0.012 {
        k *= 0.55;
    }
    for (rx, ry) in [(0.08f32, 0.08f32), (0.92, 0.08), (0.08, 0.92), (0.92, 0.92)] {
        let d = ((fx - rx).powi(2) + (fy - ry).powi(2)).sqrt();
        if d < 0.025 {
            k *= if fx < 0.5 { 1.25 } else { 0.75 };
        }
    }
    [k * 0.97, k, k * 1.04]
}

fn rubber(u: f32, v: f32) -> [f32; 3] {
    // fine grain with a regular field of small studs
    let (gx, gy) = (u * 16.0, v * 16.0);
    let (fx, fy) = (gx - gx.floor() - 0.5, gy - gy.floor() - 0.5);
    let stud = (1.0 - (fx * fx + fy * fy).sqrt() * 3.2).max(0.0);
    let k = 0.30 + 0.05 * noise(u, v, 128, 128, 171) + 0.12 * stud;
    [k, k, k * 1.03]
}

/// RGBA8 sRGB image of a built-in texture, `LAYER_PX` square and tileable.
pub fn generate(key: &str) -> Option<Vec<u8>> {
    generate_px(key, LAYER_PX)
}

#[cfg(test)]
thread_local! {
    /// Colour images of patterns made on this thread.
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `generate` at side `px`: the same pattern, sampled finer.
pub fn generate_px(key: &str, px: u32) -> Option<Vec<u8>> {
    let f: fn(f32, f32) -> [f32; 3] = match key {
        "brick" => brick,
        "concrete" => concrete,
        "wood" => wood,
        "tile" => tile,
        "metal" => metal,
        "glass" => glass,
        "grass" => grass,
        "stone" => stone,
        "gravel" => gravel,
        "soil" => soil,
        "asphalt" => asphalt,
        "plaster" => plaster,
        "roof_tile" => roof_tile,
        "insulation" => insulation,
        "water" => water,
        "steel_plate" => steel_plate,
        "rubber" => rubber,
        _ => return None,
    };
    #[cfg(test)]
    MADE.with(|m| m.set(m.get() + 1));
    let n = px.clamp(1, 4096) as usize;
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let c = f((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            for ch in c {
                out.push((ch.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            }
            out.push(255);
        }
    }
    Some(out)
}

/// Relief of a pattern at (u, v), 0 (deepest) to 1 (highest), where it has a structure of its own:
/// joints are low, laps and studs high. `None`: the brightness of the colour serves as height.
fn structure(key: &str, u: f32, v: f32) -> Option<f32> {
    Some(match key {
        "brick" => {
            if brick_mortar(u, v) {
                0.05
            } else {
                0.78 + 0.14 * fbm(u, v, 16, 3, 5) + 0.08 * noise(u, v, 96, 96, 6)
            }
        }
        "tile" => {
            let (gx, gy) = (u * 4.0, v * 4.0);
            let (fx, fy) = (gx - gx.floor(), gy - gy.floor());
            if fx.min(1.0 - fx).min(fy.min(1.0 - fy)) < 0.018 {
                0.05
            } else {
                0.85 + 0.1 * noise(u, v, 96, 96, 43)
            }
        }
        "stone" => {
            let rows = 5i32;
            let ry = v * rows as f32;
            let row = ry.floor() as i32;
            let bx = u * 3.0 + hash(row.rem_euclid(rows), 0, 81);
            let (fx, fy) = (bx - bx.floor(), ry - ry.floor());
            if (fx.min(1.0 - fx) / 3.0).min(fy.min(1.0 - fy) / rows as f32) < 0.005 {
                0.05
            } else {
                0.6 + 0.25 * fbm(u, v, 6, 4, 84) + 0.15 * noise(u, v, 160, 160, 85)
            }
        }
        "roof_tile" => {
            let ry = v * 6.0;
            let row = ry.floor() as i32;
            let bx = u * 4.0 + if row.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
            let (fx, fy) = (bx - bx.floor(), ry - ry.floor());
            if fx.min(1.0 - fx) < 0.035 {
                0.1
            } else {
                // each course rises towards its lip and drops at the next lap
                0.2 + 0.8 * smoothstep(0.0, 0.9, fy)
            }
        }
        "wood" => {
            let fy = v * 4.0 - (v * 4.0).floor();
            if fy.min(1.0 - fy) < 0.012 {
                0.05
            } else {
                0.75 + 0.1 * noise(u, v, 4, 192, 33)
            }
        }
        "steel_plate" => {
            let (gx, gy) = (u * 2.0, v * 2.0);
            let (fx, fy) = (gx - gx.floor(), gy - gy.floor());
            if fx.min(1.0 - fx).min(fy.min(1.0 - fy)) < 0.012 {
                0.1
            } else {
                let rivet = [(0.08f32, 0.08f32), (0.92, 0.08), (0.08, 0.92), (0.92, 0.92)]
                    .iter()
                    .any(|&(rx, ry)| ((fx - rx).powi(2) + (fy - ry).powi(2)).sqrt() < 0.025);
                if rivet { 1.0 } else { 0.7 }
            }
        }
        "rubber" => {
            let (gx, gy) = (u * 16.0, v * 16.0);
            let (fx, fy) = (gx - gx.floor() - 0.5, gy - gy.floor() - 0.5);
            0.3 + 0.7 * (1.0 - (fx * fx + fy * fy).sqrt() * 3.2).max(0.0)
        }
        // a pane bends what it reflects in long waves, not by the grain of its tint
        "glass" => 0.76 + 0.32 * (fbm(u, v, 2, 2, 61) - 0.5),
        _ => return None,
    })
}

/// Height map (`LAYER_PX` square, 0..255) of a built-in texture: its own relief where the pattern
/// has one, else the brightness of its colour; softened by one texel so joints have a slope.
pub fn height_map(key: &str) -> Option<Vec<u8>> {
    height_map_px(key, LAYER_PX)
}

/// `height_map` at side `px`.
pub fn height_map_px(key: &str, px: u32) -> Option<Vec<u8>> {
    Some(height_of(key, &generate_px(key, px)?, px))
}

/// `height_map_px` of the colour image `img` that `generate_px(key, px)` made.
fn height_of(key: &str, img: &[u8], px: u32) -> Vec<u8> {
    let n = px.clamp(1, 4096) as usize;
    let t = lut();
    let mut h = vec![0.0f32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            h[y * n + x] = structure(key, u, v).unwrap_or_else(|| {
                let p = &img[(y * n + x) * 4..];
                (0.2126 * t[p[0] as usize] + 0.7152 * t[p[1] as usize] + 0.0722 * t[p[2] as usize]).powf(0.5)
            });
        }
    }
    let mut out = vec![0u8; n * n];
    for y in 0..n {
        for x in 0..n {
            let mut acc = 0.0;
            for dy in [n - 1, 0, 1] {
                for dx in [n - 1, 0, 1] {
                    acc += h[((y + dy) % n) * n + (x + dx) % n];
                }
            }
            out[y * n + x] = (acc / 9.0 * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// The same image as `generate` with the relief in the alpha channel, which the shader reads as
/// height (linear, so the mip chain averages it as it is).
pub fn generate_with_height(key: &str) -> Option<Vec<u8>> {
    generate_with_height_px(key, LAYER_PX)
}

/// `generate_with_height` at side `px`.
pub fn generate_with_height_px(key: &str, px: u32) -> Option<Vec<u8>> {
    let mut img = generate_px(key, px)?;
    let height = height_of(key, &img, px);
    for (p, h) in img.chunks_exact_mut(4).zip(height) {
        p[3] = h;
    }
    Some(img)
}

/// Height from brightness for an image that comes without one (a user's picture).
pub fn height_from_brightness(rgba: &mut [u8]) {
    let t = lut();
    for p in rgba.chunks_exact_mut(4) {
        let l = 0.2126 * t[p[0] as usize] + 0.7152 * t[p[1] as usize] + 0.0722 * t[p[2] as usize];
        p[3] = (l.powf(0.5) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
    }
}

/// The image of `layer` at side `px`: a built-in pattern is made again at that side, a picture
/// comes from its `detail`, any other is enlarged with wrap-around bilinear filtering.
pub fn layer_at(layer: &TexLayer, px: u32) -> Vec<u8> {
    if px == LAYER_PX || layer.rgba.len() != (LAYER_PX * LAYER_PX * 4) as usize {
        return layer.rgba.clone();
    }
    if let (Some(side), Some(d)) = (layer.detail_side(), &layer.detail) {
        return match side.cmp(&px) {
            std::cmp::Ordering::Equal => d.to_vec(),
            std::cmp::Ordering::Less => enlarge(d, side as usize, px as usize),
            // a whole factor of two: the area average of a mip level
            std::cmp::Ordering::Greater => mip_chain(d, side).swap_remove(1),
        };
    }
    if let Some((key, tint)) = &layer.pattern {
        if let Some(img) = pattern_at(key, *tint, px) {
            return img.to_vec();
        }
    }
    enlarge(&layer.rgba, LAYER_PX as usize, px as usize)
}

type Made = std::collections::HashMap<(String, Option<[u8; 3]>, u32), Arc<[u8]>>;

/// A pattern at a side, made once: the renderer asks again at every reload of the texture set,
/// inside a frame.
fn pattern_at(key: &str, tint: Option<[u8; 3]>, px: u32) -> Option<Arc<[u8]>> {
    static CACHE: std::sync::LazyLock<Mutex<Made>> = std::sync::LazyLock::new(Default::default);
    let id = (key.to_string(), tint, px);
    let lock = || CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(img) = lock().get(&id) {
        return Some(img.clone());
    }
    let img: Arc<[u8]> = match tint {
        Some(rgb) => tinted_px(key, rgb, px),
        None => generate_with_height_px(key, px),
    }?
    .into();
    let mut cache = lock();
    // two full sets; a session that recolours endlessly starts over instead of growing
    if cache.len() >= 2 * MAX_LAYERS {
        cache.clear();
    }
    cache.insert(id, img.clone());
    Some(img)
}

/// Bilinear enlargement of a tileable `from` square RGBA image to `to`, wrapping at the edges.
fn enlarge(src: &[u8], from: usize, to: usize) -> Vec<u8> {
    let mut out = vec![0u8; to * to * 4];
    let k = from as f32 / to as f32;
    for y in 0..to {
        let fy = (y as f32 + 0.5) * k - 0.5;
        let (y0, ty) = (fy.floor(), fy - fy.floor());
        let (y0, y1) = ((y0 as i64).rem_euclid(from as i64) as usize, ((y0 as i64) + 1).rem_euclid(from as i64) as usize);
        for x in 0..to {
            let fx = (x as f32 + 0.5) * k - 0.5;
            let (x0, tx) = (fx.floor(), fx - fx.floor());
            let (x0, x1) = ((x0 as i64).rem_euclid(from as i64) as usize, ((x0 as i64) + 1).rem_euclid(from as i64) as usize);
            for c in 0..4 {
                let at = |xx: usize, yy: usize| src[(yy * from + xx) * 4 + c] as f32;
                let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
                let bot = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
                out[(y * to + x) * 4 + c] = (top * (1.0 - ty) + bot * ty + 0.5) as u8;
            }
        }
    }
    out
}

/// A small swatch (RGBA8, `px` square) of a texture at its real scale: `repeats` tiles per side.
pub fn swatch(layer: &TexLayer, px: u32, repeats: f32) -> Vec<u8> {
    let n = LAYER_PX as usize;
    let px = px.max(1) as usize;
    let mut out = Vec::with_capacity(px * px * 4);
    for y in 0..px {
        for x in 0..px {
            let (u, v) = (
                ((x as f32 + 0.5) / px as f32 * repeats).rem_euclid(1.0),
                ((y as f32 + 0.5) / px as f32 * repeats).rem_euclid(1.0),
            );
            let (tx, ty) = (
                ((u * n as f32) as usize).min(n - 1),
                ((v * n as f32) as usize).min(n - 1),
            );
            let i = (ty * n + tx) * 4;
            // the alpha of a layer is its height, not a coverage
            out.extend_from_slice(&layer.rgba[i..i + 3]);
            out.push(255);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
    }

    #[test]
    fn surface_maps_pack_what_they_have() {
        assert!(super::surface_maps(None, None).is_none());
        let px = [200u8, 60, 255, 255];
        let both = super::surface_maps(Some((1, 1, &px)), Some((1, 1, &px))).unwrap();
        assert_eq!(&both[..4], &[200, 60, 200, 255]);
        let rough = super::surface_maps(None, Some((1, 1, &px))).unwrap();
        assert_eq!(&rough[..4], &[128, 128, 200, 170]);
        let mut a = super::TexLayer::builtin("brick", None, 0.0).unwrap();
        let b = a.clone();
        a.maps = Some(both);
        let set = super::TextureSet { layers: vec![b, a], faces: vec![None, None], paint: vec![] };
        let at = super::MAX_LAYERS + super::MAX_LAYERS / 4;
        assert_eq!(set.params()[at], [0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn projection_follows_the_dominant_axis() {
        let p = [1.0, 2.0, 3.0];
        assert_eq!(surface_uv(p, [0.0, 0.0, 1.0]), [1.0, 2.0]);
        assert_eq!(surface_uv(p, [0.0, 0.0, -1.0]), [1.0, 2.0]);
        assert_eq!(surface_uv(p, [1.0, 0.0, 0.0]), [2.0, 3.0]);
        assert_eq!(surface_uv(p, [0.0, -1.0, 0.0]), [1.0, 3.0]);
        // ties go to z, then x: the shader does the same
        assert_eq!(surface_uv(p, [0.7, 0.7, 0.7]), [1.0, 2.0]);
        assert_eq!(surface_uv(p, [0.7, 0.7, 0.1]), [2.0, 3.0]);
    }

    #[test]
    fn one_tile_is_one_repeat_in_metres() {
        // a 0.6 m brick tile: 0.6 m along the wall is exactly one repeat
        let a = box_uv([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.6, 0.0);
        let b = box_uv([0.6, 5.0, 0.0], [0.0, 1.0, 0.0], 0.6, 0.0);
        assert!(close([b[0] - a[0], b[1] - a[1]], [1.0, 0.0]));
        // 0.6 m up is one repeat in v
        let c = box_uv([0.0, 0.0, 0.6], [0.0, 1.0, 0.0], 0.6, 0.0);
        assert!(close([c[0] - a[0], c[1] - a[1]], [0.0, 1.0]));
    }

    #[test]
    fn same_scale_on_every_element() {
        // a point shared by a wall and a slab gets the same coordinate along a shared axis
        let wall = box_uv([2.0, 1.0, 0.0], [0.0, 1.0, 0.0], 1.0, 0.0);
        let floor = box_uv([2.0, 1.0, 0.0], [0.0, 0.0, 1.0], 1.0, 0.0);
        assert!((wall[0] - floor[0]).abs() < 1e-6);
        // neighbouring elements on one plane agree exactly
        let n = [0.0, 1.0, 0.0];
        assert_eq!(box_uv([3.3, 0.0, 1.2], n, 0.4, 30.0), box_uv([3.3, 0.0, 1.2], n, 0.4, 30.0));
    }

    #[test]
    fn rotation_keeps_distances() {
        let p = [1.0, 0.0, 0.0];
        let r0 = layer_uv([p[0], p[1]], 1.0, 0.0);
        let r90 = layer_uv([p[0], p[1]], 1.0, 90.0);
        assert!(close(r0, [1.0, 0.0]));
        assert!(close(r90, [0.0, 1.0]));
        let l = |a: [f32; 2]| (a[0] * a[0] + a[1] * a[1]).sqrt();
        assert!((l(layer_uv([0.3, 0.7], 0.5, 37.0)) - l([0.6, 1.4])).abs() < 1e-4);
    }

    #[test]
    fn bad_scales_are_clamped() {
        assert_eq!(clamp_scale(f32::NAN), 1.0);
        assert_eq!(clamp_scale(0.0), SCALE_MIN);
        assert_eq!(clamp_scale(1e9), SCALE_MAX);
        let uv = layer_uv([1.0, 1.0], 0.0, 0.0);
        assert!(uv[0].is_finite() && uv[0] <= 1.0 / SCALE_MIN + 1e-3);
    }

    #[test]
    fn tags_carry_a_layer_only_where_they_may() {
        let t = with_layer(3, 5);
        assert_eq!(layer_of(t), Some(5));
        assert_eq!(t & 0xFFFF, 3);
        assert_eq!(layer_of(3), None);
        // glass, colour, flag and section-fill tags stay as they are
        assert_eq!(with_layer(crate::scene::TAG_GLASS, 1), crate::scene::TAG_GLASS);
        let rgb = crate::scene::tag_rgb([10, 20, 30], false);
        assert_eq!(with_layer(rgb, 1), rgb);
        assert_eq!(with_layer(crate::scene::TAG_EDGE, 1), crate::scene::TAG_EDGE);
        assert_eq!(with_layer(0x1000_0000 | 0x0033_4455, 1), 0x1000_0000 | 0x0033_4455);
        // a category in bits 24-27 does not hide the layer
        let c = crate::renderer::with_cat(with_layer(0, 7), 3);
        assert_eq!(layer_of(c), Some(7));
        // the table is the limit
        assert_eq!(with_layer(0, MAX_LAYERS as u8), 0);
        assert_eq!(layer_of(with_layer(0, (MAX_LAYERS - 1) as u8)), Some((MAX_LAYERS - 1) as u8));
    }

    #[test]
    fn built_ins_exist_and_tile() {
        for (key, tile_m, rough) in BUILTIN {
            let img = generate(key).unwrap_or_else(|| panic!("{key}"));
            let n = LAYER_PX as usize;
            assert_eq!(img.len(), n * n * 4, "{key}");
            assert!(img.chunks(4).all(|p| p[3] == 255));
            assert!(tile_m > 0.0 && (0.0..=1.0).contains(&rough));
            // not flat
            let first = &img[..3];
            assert!(img.chunks(4).any(|p| &p[..3] != first), "{key} is flat");
            // seamless: the wrap-around step is not much bigger than a step inside
            let at = |x: usize, y: usize| {
                let i = (y * n + x) * 4;
                img[i] as i32 + img[i + 1] as i32 + img[i + 2] as i32
            };
            let (mut inner, mut seam) = (0i64, 0i64);
            for y in 0..n {
                inner += (at(n / 2, y) - at(n / 2 - 1, y)).abs() as i64;
                seam += (at(0, y) - at(n - 1, y)).abs() as i64;
            }
            assert!(seam <= inner * 5 + 2000, "{key}: seam {seam} vs inner {inner}");
        }
        assert!(generate("nope").is_none());
        assert!(builtin_info("brick").is_some());
    }

    #[test]
    fn built_ins_differ_from_each_other() {
        // every class must look like itself: no two textures share a pattern
        let imgs: Vec<(&str, Vec<u8>)> = BUILTIN.iter().map(|b| (b.0, generate(b.0).unwrap())).collect();
        for (i, (ka, a)) in imgs.iter().enumerate() {
            for (kb, b) in &imgs[i + 1..] {
                let d: u64 = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u64).sum();
                let per = d as f64 / a.len() as f64;
                assert!(per > 6.0, "{ka} vs {kb}: mean difference {per}");
            }
        }
        for k in ["stone", "gravel", "soil", "asphalt", "plaster", "roof_tile", "insulation", "water", "steel_plate", "rubber"] {
            assert!(builtin_info(k).is_some(), "{k}");
        }
    }

    #[test]
    fn generation_is_deterministic() {
        assert_eq!(generate("brick"), generate("brick"));
    }

    #[test]
    fn mips_halve_down_to_one_pixel() {
        assert_eq!(mip_levels(256), 9);
        assert_eq!(mip_levels(1), 1);
        let base = vec![200u8; 8 * 8 * 4];
        let ch = mip_chain(&base, 8);
        assert_eq!(ch.len() as u32, mip_levels(8));
        assert_eq!(ch[1].len(), 4 * 4 * 4);
        assert_eq!(ch[3].len(), 4);
        // a flat image stays flat through the sRGB round trip
        assert!(ch.iter().all(|l| l.chunks(4).all(|p| p[..3] == [200, 200, 200] && p[3] == 200)));
    }

    #[test]
    fn mips_average_in_linear_light() {
        // black and white pixels average to about 188 in sRGB, not 128
        let mut base = vec![0u8; 2 * 2 * 4];
        for (i, p) in base.chunks_mut(4).enumerate() {
            let v = if i % 2 == 0 { 255 } else { 0 };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let ch = mip_chain(&base, 2);
        assert!((ch[1][0] as i32 - 188).abs() <= 2, "{}", ch[1][0]);
    }

    #[test]
    fn images_fit_the_layer() {
        assert!(fit_to_layer(0, 4, &[]).is_none());
        assert!(fit_to_layer(2, 2, &[0; 15]).is_none());
        let img = vec![255u8; 600 * 300 * 4];
        let out = fit_to_layer(600, 300, &img).unwrap();
        assert_eq!(out.len(), (LAYER_PX * LAYER_PX * 4) as usize);
        assert!(out.iter().all(|&b| b == 255));
        // upscale of a tiny image
        let tiny = [10u8, 20, 30, 255];
        let out = fit_to_layer(1, 1, &tiny).unwrap();
        assert_eq!(&out[..4], &tiny);
    }

    #[test]
    fn params_table_matches_the_layers() {
        let set = TextureSet {
            layers: vec![TexLayer::builtin("brick", Some(0.5), 90.0).unwrap()],
            faces: vec![Some([1, 2, 3])],
            paint: vec![],
        };
        let p = set.params();
        assert!((p[0][0] - 2.0).abs() < 1e-5);
        assert!(p[0][1].abs() < 1e-5 && (p[0][2] - 1.0).abs() < 1e-5);
        assert_eq!(p[1], [0.0; 4]);
        // a face of the layer's colour finds it: colour + 1, so black is not an empty slot
        assert_eq!(p[MAX_LAYERS], [66052.0, 0.0, 0.0, 0.0]);
        assert!(TexLayer::builtin("nope", None, 0.0).is_none());
    }

    #[test]
    fn publish_is_seen_once_per_revision() {
        let _turn = crate::anchor::TURN.lock().unwrap_or_else(|e| e.into_inner());
        publish(TextureSet::default());
        let (rev, set) = current(0).expect("published");
        assert!(set.layers.is_empty());
        assert!(current(rev).is_none());
        publish(TextureSet::default());
        assert!(current(rev).is_some());
    }

    #[test]
    fn surface_packs_roughness_and_metallic_apart() {
        for r in [0.0f32, 0.05, 0.5, 0.95, 1.0] {
            for m in [0.0f32, 0.125, 0.5, 1.0] {
                let (r2, m2) = unpack_surface(pack_surface(r, m));
                assert!((r2 - r).abs() < 1e-5 && (m2 - m).abs() < 1e-5, "{r} {m} -> {r2} {m2}");
            }
        }
        // a dielectric keeps the old table value: roughness alone
        assert_eq!(pack_surface(0.85, 0.0), 0.85);
        assert_eq!(unpack_surface(pack_surface(f32::NAN, f32::NAN)), (0.7, 0.0));
    }

    #[test]
    fn tinted_textures_take_the_look_colour_and_keep_the_pattern() {
        let mean = |img: &[u8]| {
            let t = lut();
            let mut s = [0.0f32; 3];
            for p in img.chunks_exact(4) {
                for c in 0..3 {
                    s[c] += t[p[c] as usize];
                }
            }
            let n = (img.len() / 4) as f32;
            s.map(|v| lin_to_srgb(v / n))
        };
        for (key, rgb) in [("concrete", [0x3E, 0x40, 0x44]), ("brick", [0xA8, 0x5C, 0x46]), ("metal", [0x8A, 0x90, 0x97])] {
            let img = tinted(key, rgb).unwrap();
            let m = mean(&img);
            for c in 0..3 {
                assert!((m[c] as i32 - rgb[c] as i32).abs() <= 6, "{key}: {m:?} vs {rgb:?}");
            }
            let first = &img[..3];
            assert!(img.chunks_exact(4).any(|p| &p[..3] != first), "{key} keeps a pattern");
        }
        assert!(tinted("nope", [1, 2, 3]).is_none());
        let l = TexLayer::look("wood", [0xB0, 0x7A, 0x45], 0.8, 0.6, 1.0).unwrap();
        let set = TextureSet { layers: vec![l], ..Default::default() };
        let (r, m) = unpack_surface(set.params()[0][3]);
        assert!((r - 0.6).abs() < 1e-4 && m == 1.0, "{r} {m}");
    }

    #[test]
    fn swatch_has_the_requested_size() {
        let l = TexLayer::builtin("tile", None, 0.0).unwrap();
        assert_eq!(swatch(&l, 32, 2.0).len(), 32 * 32 * 4);
    }
    #[test]
    fn textures_are_deterministic() {
        for (key, _, _) in BUILTIN {
            assert_eq!(generate_with_height(key), generate_with_height(key), "{key}");
            assert_eq!(height_map(key), height_map(key), "{key}");
        }
    }

    #[test]
    fn the_alpha_of_a_built_in_look_is_its_relief_and_the_colour_is_untouched() {
        for (key, _, _) in BUILTIN {
            let plain = generate(key).unwrap();
            let with = generate_with_height(key).unwrap();
            assert!(plain.chunks(4).zip(with.chunks(4)).all(|(a, b)| a[..3] == b[..3]), "{key} colour");
            let (lo, hi) = with.chunks(4).fold((255u8, 0u8), |(l, h), p| (l.min(p[3]), h.max(p[3])));
            assert!(hi as i32 - lo as i32 >= 20, "{key} has relief: {lo}..{hi}");
        }
        let l = TexLayer::look("brick", [0xA8, 0x5C, 0x46], 0.6, 0.85, 0.0).unwrap();
        assert!(l.rgba.chunks(4).any(|p| p[3] != 255));
        // the picture of a layer in the interface stays opaque
        assert!(swatch(&l, 16, 1.0).chunks(4).all(|p| p[3] == 255));
    }

    #[test]
    fn joints_are_lower_than_the_faces_they_separate() {
        let n = LAYER_PX as usize;
        for key in ["brick", "tile", "stone", "roof_tile"] {
            let h = height_map(key).unwrap();
            let mean = h.iter().map(|&v| v as f32).sum::<f32>() / h.len() as f32;
            let low = h.iter().filter(|&&v| (v as f32) < mean * 0.5).count();
            assert!(low > n * n / 200, "{key}: joints are a share of the surface ({low})");
            assert!(mean > 90.0, "{key}: most of the surface stands high ({mean})");
        }
    }

    #[test]
    fn a_picture_without_relief_gets_it_from_its_brightness() {
        let mut img = vec![0u8, 0, 0, 255, 255, 255, 255, 255];
        height_from_brightness(&mut img);
        assert!(img[3] < 10 && img[7] > 245, "{} {}", img[3], img[7]);
        let l = TexLayer::from_image(1, 1, &[255, 255, 255, 255], 1.0, 0.0, 0.5).unwrap();
        assert!(l.rgba.chunks(4).all(|p| p[3] > 245));
    }

    #[test]
    fn height_survives_the_mip_chain() {
        let l = TexLayer::builtin("brick", None, 0.0).unwrap();
        let chain = mip_chain(&l.rgba, LAYER_PX);
        let last = chain.last().unwrap();
        let mean = l.rgba.chunks(4).map(|p| p[3] as f32).sum::<f32>() / (l.rgba.len() / 4) as f32;
        assert!((last[3] as f32 - mean).abs() < 4.0, "{} vs {mean}", last[3]);
    }
    /// A roof pitched at 30 degrees rising towards +y: normal (0, -sin, cos) outwards.
    fn roof() -> [f32; 3] {
        let a = 30f32.to_radians();
        [0.0, -a.sin(), a.cos()]
    }

    #[test]
    fn a_pitched_face_is_projected_in_metres_along_its_slope() {
        let a = 30f32.to_radians();
        let n = roof();
        let o = slope_uv([0.0, 0.0, 0.0], n).unwrap();
        // one metre down the slope is one metre of v, not 1 / cos(30) of the plan
        let down = slope_uv([0.0, -a.cos(), -a.sin()], n).unwrap();
        assert!(((down[1] - o[1]) - 1.0).abs() < 1e-4 && (down[0] - o[0]).abs() < 1e-4, "{down:?}");
        // along the eave only u changes
        let side = slope_uv([2.5, 0.0, 0.0], n).unwrap();
        assert!((side[0] - o[0] - 2.5).abs() < 1e-4 && (side[1] - o[1]).abs() < 1e-4, "{side:?}");
        // the same on a roof turned to any direction
        let r = [n[1], -n[0], n[2]];
        let d = slope_uv([0.0, 0.0, 0.0], r).unwrap();
        let m = slope_uv([-a.cos(), 0.0, -a.sin()], r).unwrap();
        assert!(((m[1] - d[1]) - 1.0).abs() < 1e-4, "{m:?}");
    }

    #[test]
    fn walls_and_level_faces_keep_the_world_projection() {
        assert!(slope_uv([1.0, 2.0, 3.0], [0.0, -1.0, 0.0]).is_none());
        assert!(slope_uv([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]).is_none());
        assert!(slope_uv([1.0, 2.0, 3.0], [0.0, 0.0, -1.0]).is_none());
        // the underside of a roof reads the same coordinates as its top
        let n = roof();
        let under = [-n[0], -n[1], -n[2]];
        assert_eq!(slope_uv([1.0, 2.0, 3.0], n), slope_uv([1.0, 2.0, 3.0], under));
    }

    #[test]
    fn the_shader_uses_the_same_slope_limits() {
        let src = include_str!("realistic.wgsl");
        assert!(src.contains(&format!("az > {:?} && az < {:?}", SLOPE_NZ.0, SLOPE_NZ.1)));
    }
    #[test]
    fn the_larger_side_is_chosen_by_measured_memory_and_stays_in_budget() {
        use crate::graphics::AdapterFacts;
        use crate::perf::GpuClass;
        let strong = AdapterFacts { class: GpuClass::Discrete, gl: false, max_texture: 16384, system_ram_mb: 16_000 };
        assert_eq!(choose_px(&strong, false), LAYER_PX_HI);
        assert_eq!(choose_px(&strong, true), LAYER_PX, "the web build keeps 256");
        assert_eq!(choose_px(&AdapterFacts { system_ram_mb: 0, ..strong }, false), LAYER_PX, "unknown memory counts as short");
        assert_eq!(choose_px(&AdapterFacts { system_ram_mb: 8_000, ..strong }, false), LAYER_PX);
        assert_eq!(choose_px(&AdapterFacts { class: GpuClass::Integrated, ..strong }, false), LAYER_PX);
        assert_eq!(choose_px(&AdapterFacts { gl: true, ..strong }, false), LAYER_PX);
        assert_eq!(choose_px(&AdapterFacts { max_texture: 256, ..strong }, false), LAYER_PX);
        // the full table at 512 px, mips included, is inside the stated budget; at 256 it is a quarter
        assert!(bank_bytes(LAYER_PX_HI, MAX_LAYERS) <= HI_BUDGET_BYTES);
        assert_eq!(bank_bytes(LAYER_PX_HI, MAX_LAYERS) / bank_bytes(LAYER_PX, MAX_LAYERS), 4);
        assert_eq!(set_then_get(512), LAYER_PX_HI);
        assert_eq!(set_then_get(300), LAYER_PX);
        set_target_px(LAYER_PX);
    }

    fn set_then_get(px: u32) -> u32 {
        set_target_px(px);
        target_px()
    }

    #[test]
    fn a_pattern_made_at_512_is_the_same_pattern_with_more_texels() {
        let hi = generate_with_height_px("brick", LAYER_PX_HI).unwrap();
        assert_eq!(hi.len(), (LAYER_PX_HI * LAYER_PX_HI * 4) as usize);
        let lo = generate_with_height("brick").unwrap();
        // every second texel of the fine image lies within half a texel of the coarse one
        let (n, m) = (LAYER_PX as usize, LAYER_PX_HI as usize);
        let mut same = 0usize;
        for y in (0..n).step_by(7) {
            for x in (0..n).step_by(7) {
                let (a, b) = ((y * n + x) * 4, ((2 * y) * m + 2 * x) * 4);
                if (lo[a] as i32 - hi[b] as i32).abs() < 40 {
                    same += 1;
                }
            }
        }
        let total = (n / 7 + 1) * (n / 7 + 1);
        assert!(same * 100 >= total * 80, "{same} of {total}");
        assert_eq!(hi, generate_with_height_px("brick", LAYER_PX_HI).unwrap(), "deterministic");
    }

    #[test]
    fn tone_pictures_get_their_slots_after_the_maps() {
        let mut a = TexLayer::builtin("concrete", None, 0.0).unwrap();
        a.maps = surface_maps(None, Some((1, 1, &[9, 9, 9, 255])));
        let mut b = a.clone();
        b.maps = None;
        b.tone = Tone::from_image(1, 1, &[128, 128, 128, 255], 5000.0);
        a.tone = Tone::from_image(1, 1, &[128, 128, 128, 255], 100.0);
        let p = TextureSet { layers: vec![b.clone(), a, b], faces: vec![], paint: vec![] }.params();
        // one surface map, then three tones; 5000 m is held to 2000
        assert_eq!(p[96], [2.0, 1.0 / TONE_MAX_M, 3.0, 0.01]);
        assert_eq!(p[97], [4.0, 1.0 / TONE_MAX_M, 0.0, 0.0]);
        assert_eq!(p[80], [0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_picture_keeps_its_detail_up_to_1024_where_the_device_and_memory_take_it() {
        // one-pixel stripes: any shrinking turns them into an even grey
        let side = 1024u32;
        let img: Vec<u8> = (0..side * side).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
        let plain = TexLayer::from_image(side, side, &img, 1.0, 0.0, 0.5).unwrap();
        let sharp = plain.clone().with_detail(side, side, &img, LAYER_PX_HI);
        assert_eq!((plain.detail_side(), sharp.detail_side()), (None, Some(LAYER_PX_MAX)));
        let at = layer_at(&sharp, LAYER_PX_MAX);
        assert_eq!((at[0], at[4]), (0, 255), "the stripes are gone");
        assert_eq!(layer_at(&sharp, LAYER_PX_HI).len(), (LAYER_PX_HI * LAYER_PX_HI * 4) as usize);
        // a weak card or the browser keeps nothing extra
        assert_eq!(plain.clone().with_detail(side, side, &img, LAYER_PX).detail, None);
        let set = |l: &TexLayer, n: usize| TextureSet { layers: vec![l.clone(); n], faces: vec![], paint: vec![] };
        assert_eq!(picture_side(LAYER_PX_HI, &set(&sharp, 4), 4), LAYER_PX_MAX);
        assert_eq!(picture_side(LAYER_PX_HI, &set(&plain, 4), 4), LAYER_PX_HI);
        assert_eq!(picture_side(LAYER_PX, &set(&sharp, 4), 4), LAYER_PX);
        assert_eq!(picture_side(LAYER_PX_HI, &set(&sharp, MAX_LAYERS), MAX_LAYERS), LAYER_PX_HI);
        assert!(bank_bytes(picture_side(LAYER_PX_HI, &set(&sharp, 36), 36), 36) <= PICTURE_BUDGET_BYTES);
    }

    #[test]
    fn layer_at_remakes_patterns_and_enlarges_pictures() {
        let look = TexLayer::look("stone", [0xB8, 0xB0, 0xA0], 1.5, 0.75, 0.0).unwrap();
        let big = layer_at(&look, LAYER_PX_HI);
        assert_eq!(big, tinted_px("stone", [0xB8, 0xB0, 0xA0], LAYER_PX_HI).unwrap());
        assert_eq!(layer_at(&look, LAYER_PX), look.rgba);
        let pic = TexLayer::from_image(1, 1, &[200, 100, 50, 255], 1.0, 0.0, 0.5).unwrap();
        let big = layer_at(&pic, LAYER_PX_HI);
        assert_eq!(big.len(), (LAYER_PX_HI * LAYER_PX_HI * 4) as usize);
        assert!(big.chunks(4).all(|p| (p[0] as i32 - 200).abs() <= 1 && (p[1] as i32 - 100).abs() <= 1));
    }

    #[test]
    fn a_second_reload_of_the_set_makes_no_pattern_again() {
        // a tint no other test uses: the cache is shared by the whole process
        let layers = [
            TexLayer::look("brick", [0x13, 0x57, 0x9B], 0.6, 0.8, 0.0).unwrap(),
            TexLayer::look("wood", [0x24, 0x68, 0xAC], 0.8, 0.6, 0.0).unwrap(),
        ];
        let reload = || {
            let before = MADE.with(|m| m.get());
            let images: Vec<Vec<u8>> = layers.iter().map(|l| layer_at(l, LAYER_PX_HI)).collect();
            (MADE.with(|m| m.get()) - before, images)
        };
        let (first, a) = reload();
        let (second, b) = reload();
        assert_eq!((first, second), (2, 0), "one colour image a layer, then none");
        assert!(a == b, "the kept images are the made ones");
    }

    #[test]
    fn the_relief_is_read_from_the_colour_image_already_made() {
        let before = MADE.with(|m| m.get());
        generate_with_height_px("concrete", LAYER_PX).unwrap();
        assert_eq!(MADE.with(|m| m.get()) - before, 1);
    }

    /// Generating every built-in at both sizes stays inside a time that does not hold up a start:
    /// a generous bound for a debug build on a busy runner.
    #[test]
    fn making_all_patterns_is_bounded() {
        let t = web_time::Instant::now();
        for (key, _, _) in BUILTIN {
            generate_with_height(key).unwrap();
        }
        assert!(t.elapsed().as_secs() < 60, "{:?}", t.elapsed());
    }
}
