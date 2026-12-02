// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Swatch of a material as it looks in the realistic 3D style: the class texture tinted to the
//! material colour at its real tile size, with a soft sheen for smooth and metallic classes. One
//! picture per (class, colour), shared by the material list, the properties panel and legends.
//! Where the window has a GPU, the flat tile is replaced, one picture per frame, by a sphere lit
//! by the 3D renderer (`headless::render_rgba_on`) with the class texture as its detail; until
//! that picture exists, and without a GPU, the tile is what shows.

use std::cell::RefCell;
use std::collections::HashMap;

use ddc_model::material_look::{resolve, Resolved};
use ddc_render::texture::{self, TexLayer};

/// Pixels of one swatch image; the layout size follows the UI scale.
pub const SWATCH_PX: u32 = 48;

/// (class, colour, roughness and metal bucket): one picture of each.
type Key = (&'static str, u32, u32);

/// Pixels of a lit sphere picture.
pub const SPHERE_PX: u32 = 96;

#[derive(Default)]
struct Swatches {
    tiles: HashMap<Key, egui::TextureHandle>,
    lit: HashMap<Key, egui::TextureHandle>,
    /// Keys whose sphere is wanted, oldest first; a key is here once.
    queue: Vec<(Key, Resolved)>,
    /// Keys the GPU could not draw: the tile stays for good.
    failed: Vec<Key>,
}

thread_local! {
    static CACHE: RefCell<Swatches> = RefCell::new(Swatches::default());
}

/// RGBA8 picture of a resolved look, `px` square: texture at real scale plus sheen.
pub fn look_rgba(r: &Resolved, px: u32) -> Option<Vec<u8>> {
    let rgb = [(r.rgb >> 16) as u8, (r.rgb >> 8) as u8, r.rgb as u8];
    let layer = TexLayer::look(r.look.texture, rgb, r.look.tile_m, r.roughness, r.metallic)?;
    // a swatch shows about half a metre, so a 0.5 m brick shows its bond and a 2 m render stays calm
    let repeats = (0.6 / layer.scale_m.max(0.05)).clamp(0.5, 4.0);
    let mut img = texture::swatch(&layer, px, repeats);
    add_sheen(&mut img, px, r.roughness, r.metallic);
    Some(img)
}

/// Diagonal highlight in the upper left, stronger for smooth and metallic surfaces.
fn add_sheen(img: &mut [u8], px: u32, roughness: f32, metallic: f32) {
    let strength =
        ((1.0 - roughness).clamp(0.0, 1.0) * 0.55 + metallic.clamp(0.0, 1.0) * 0.2).min(0.6);
    if strength < 0.05 {
        return;
    }
    let n = px as f32;
    for y in 0..px {
        for x in 0..px {
            let d = (x as f32 + y as f32) / (2.0 * n);
            // band across the upper-left corner, fading out by the middle
            let k = (1.0 - (d / 0.45)).clamp(0.0, 1.0).powi(2) * strength;
            let i = ((y * px + x) * 4) as usize;
            for c in 0..3 {
                let v = img[i + c] as f32;
                img[i + c] = (v + (255.0 - v) * k).round() as u8;
            }
        }
    }
}

/// The swatch of the material: its lit sphere when drawn, else the class tile (the sphere is
/// queued for [`pump`]). None when the name and colour name no class (the caller paints the
/// plain colour).
pub fn look_swatch(ctx: &egui::Context, name: &str, color: Option<u32>) -> Option<egui::TextureId> {
    look_picture(ctx, name, color).map(|(id, _)| id)
}

/// As [`look_swatch`], with whether the picture is the round sphere (drawn square, no frame) or
/// the flat tile (fills its rectangle, framed).
pub fn look_picture(
    ctx: &egui::Context,
    name: &str,
    color: Option<u32>,
) -> Option<(egui::TextureId, bool)> {
    let r = resolve(name, color)?;
    let key: Key = (
        r.look.key,
        r.rgb,
        (r.roughness * 100.0) as u32 * 2 + u32::from(r.metallic > 0.5),
    );
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(h) = c.lit.get(&key) {
            return Some((h.id(), true));
        }
        if !c.tiles.contains_key(&key) {
            let rgba = look_rgba(&r, SWATCH_PX)?;
            let img = egui::ColorImage::from_rgba_unmultiplied([SWATCH_PX as usize; 2], &rgba);
            let h = ctx.load_texture(
                format!("mat_swatch.{}.{:06x}", key.0, key.1),
                img,
                egui::TextureOptions::LINEAR,
            );
            c.tiles.insert(key, h);
        }
        if !c.failed.contains(&key) && !c.queue.iter().any(|(k, _)| *k == key) {
            c.queue.push((key, r));
        }
        c.tiles.get(&key).map(|h| (h.id(), false))
    })
}

/// Pictures waiting for their sphere.
pub fn pending() -> usize {
    CACHE.with(|c| c.borrow().queue.len())
}

/// Draws the oldest queued sphere on the window's GPU and keeps it; one per call, so a long
/// material list fills in over a few frames. Nothing to do without a GPU: the tiles stay.
pub fn pump(ctx: &egui::Context, rs: Option<&crate::RenderState>) {
    let Some(rs) = rs else { return };
    let Some((key, r)) = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        (!c.queue.is_empty()).then(|| c.queue.remove(0))
    }) else {
        return;
    };
    let lit = sphere_rgba(rs, &r, SPHERE_PX);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        match lit {
            Some(rgba) => {
                let img = egui::ColorImage::from_rgba_unmultiplied([SPHERE_PX as usize; 2], &rgba);
                let h = ctx.load_texture(
                    format!("mat_sphere.{}.{:06x}", key.0, key.1),
                    img,
                    egui::TextureOptions::LINEAR,
                );
                c.lit.insert(key, h);
            }
            None => c.failed.push(key),
        }
    });
    // the new picture shows next frame, and the next queued one is drawn then
    ctx.request_repaint();
}

#[cfg(feature = "gui")]
fn sphere_rgba(rs: &crate::RenderState, r: &Resolved, px: u32) -> Option<Vec<u8>> {
    use ddc_render::headless::{self, Look};
    let rgb = [(r.rgb >> 16) as u8, (r.rgb >> 8) as u8, r.rgb as u8];
    let (scene, cam) = sphere_scene(rgb);
    let info = rs.adapter.get_info();
    let img = headless::render_rgba_on(
        &rs.device,
        &rs.queue,
        &info,
        &scene,
        &cam,
        (px, px),
        &Look::default(),
    )
    .ok()?;
    let detail = look_rgba(r, px);
    Some(compose(
        &img.rgba,
        px,
        detail.as_deref(),
        r.look.texture.is_empty(),
    ))
}

#[cfg(not(feature = "gui"))]
fn sphere_rgba(rs: &crate::RenderState, _: &Resolved, _: u32) -> Option<Vec<u8>> {
    match *rs {}
}

/// A unit sphere of one colour and the camera that frames it: orthographic, the disc fills the
/// picture with a margin of about a tenth.
pub fn sphere_scene(rgb: [u8; 3]) -> (ddc_render::Scene, ddc_render::OrbitCamera) {
    use ddc_render::{tag_rgb, OrbitCamera, SceneMesh};
    let (rings, sectors) = (20u32, 32u32);
    let mut positions = vec![];
    for i in 0..=rings {
        let phi = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=sectors {
            let th = std::f32::consts::TAU * j as f32 / sectors as f32;
            positions.push([phi.sin() * th.cos(), phi.sin() * th.sin(), phi.cos()]);
        }
    }
    let mut triangles = vec![];
    let w = sectors + 1;
    for i in 0..rings {
        for j in 0..sectors {
            let (a, b, c, d) = (
                i * w + j,
                i * w + j + 1,
                (i + 1) * w + j,
                (i + 1) * w + j + 1,
            );
            triangles.push([a, b, c]);
            triangles.push([b, d, c]);
        }
    }
    let mesh = SceneMesh {
        element: 1,
        tag: tag_rgb(rgb, false),
        positions,
        triangles,
    };
    let scene = ddc_render::Scene::new(vec![mesh]);
    let half = 1.12_f32;
    let mut cam = OrbitCamera::default();
    cam.ortho = true;
    cam.distance = half / (cam.fov_y * 0.5).tan();
    cam.scene_radius = 2.0;
    cam.yaw = -2.2;
    cam.pitch = 0.45;
    (scene, cam)
}

/// The lit render as a picture with a round alpha: the disc of the sphere, edge softened, the
/// outer pixel ring dropped (it carries the background). `detail` is the class tile: where the
/// class has a texture its light and dark show through the lighting.
pub fn compose(lit: &[u8], px: u32, detail: Option<&[u8]>, plain: bool) -> Vec<u8> {
    let n = px as f32;
    let (c, rad) = (n * 0.5, n * 0.5 / 1.12 - 1.0);
    let lum = |p: &[u8]| 0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32;
    let mean = detail
        .filter(|_| !plain)
        .map(|d| (d.chunks_exact(4).map(lum).sum::<f32>() / (d.len() / 4) as f32).max(1.0));
    let mut out = vec![0u8; (px * px * 4) as usize];
    for y in 0..px {
        for x in 0..px {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let cover = (rad - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let i = ((y * px + x) * 4) as usize;
            let k = match (mean, detail) {
                (Some(m), Some(d)) => (lum(&d[i..i + 4]) / m).clamp(0.7, 1.3),
                _ => 1.0,
            };
            for ch in 0..3 {
                out[i + ch] = (lit[i + ch] as f32 * k).round().min(255.0) as u8;
            }
            out[i + 3] = (cover * 255.0).round() as u8;
        }
    }
    out
}

/// The thin frame of a flat swatch.
pub fn framed(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, ui.visuals().weak_text_color()),
        egui::StrokeKind::Inside,
    );
}

/// A properties row: the material's swatch and its (localised) name.
pub fn material_row(ui: &mut egui::Ui, key: &str, name: &str) {
    crate::ui_kit::kv_widget(ui, key, |ui| {
        ui.horizontal(|ui| {
            let side = ui.spacing().interact_size.y - 4.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            match look_picture(ui.ctx(), name, None) {
                Some((id, true)) => {
                    ui.painter().image(id, rect, uv, egui::Color32::WHITE); // design-lint: data
                }
                Some((id, false)) => {
                    ui.painter().image(id, rect, uv, egui::Color32::WHITE); // design-lint: data
                    framed(ui, rect);
                }
                None => {
                    ui.painter()
                        .rect_filled(rect, 0.0, ui.visuals().widgets.inactive.bg_fill);
                    framed(ui, rect);
                }
            }
            ui.add(egui::Label::new(super::materials_win::label(name)).truncate());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mean(img: &[u8]) -> [f32; 3] {
        let n = (img.len() / 4) as f32;
        let mut s = [0.0f32; 3];
        for p in img.chunks_exact(4) {
            for c in 0..3 {
                s[c] += p[c] as f32;
            }
        }
        s.map(|v| v / n)
    }

    #[test]
    fn swatch_of_a_class_is_not_flat_and_follows_the_colour() {
        let red = resolve("brick", Some(0xB03020)).unwrap();
        let img = look_rgba(&red, 32).unwrap();
        assert_eq!(img.len(), 32 * 32 * 4);
        let first = &img[..3];
        assert!(
            img.chunks_exact(4).any(|p| &p[..3] != first),
            "pattern shows"
        );
        let m = mean(&img);
        assert!(m[0] > m[2] + 20.0, "reddish: {m:?}");
        let blue = resolve("brick", Some(0x2030B0)).unwrap();
        let mb = mean(&look_rgba(&blue, 32).unwrap());
        assert!(mb[2] > mb[0] + 20.0, "{mb:?}");
    }

    #[test]
    fn classes_have_different_pictures() {
        let a = look_rgba(&resolve("stone", None).unwrap(), 32).unwrap();
        let b = look_rgba(&resolve("concrete", None).unwrap(), 32).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn smooth_classes_get_a_sheen_and_rough_ones_do_not() {
        let mut flat = vec![100u8; 16 * 16 * 4];
        add_sheen(&mut flat, 16, 1.0, 0.0);
        assert!(flat.iter().all(|&b| b == 100));
        let mut shiny = vec![100u8; 16 * 16 * 4];
        add_sheen(&mut shiny, 16, 0.1, 1.0);
        assert!(shiny[0] > 150 && shiny[(15 * 16 + 15) * 4] == 100);
    }

    #[test]
    fn a_swatch_is_the_tile_until_its_sphere_is_drawn_and_the_sphere_is_queued_once() {
        let ctx = egui::Context::default();
        let before = pending();
        let a = look_swatch(&ctx, "brick", Some(0xB03020)).expect("tile");
        let b = look_swatch(&ctx, "brick", Some(0xB03020)).expect("tile");
        assert_eq!(a, b, "the fallback is cached");
        assert_eq!(
            look_picture(&ctx, "brick", Some(0xB03020)),
            Some((a, false)),
            "the tile is flat, framed, not round"
        );
        assert_eq!(pending(), before + 1, "queued once");
        look_swatch(&ctx, "brick", Some(0x2030B0)).unwrap();
        assert_eq!(pending(), before + 2, "another colour is another picture");
        // no GPU: pump leaves the queue and the tile alone
        pump(&ctx, None);
        assert_eq!(pending(), before + 2);
        assert_eq!(look_swatch(&ctx, "brick", Some(0xB03020)), Some(a));
    }

    #[test]
    fn the_round_picture_is_clear_outside_the_disc_and_keeps_the_light_inside() {
        let lit: Vec<u8> = (0..16 * 16)
            .flat_map(|i| {
                [
                    (i % 16 * 10) as u8,
                    (i % 16 * 10) as u8,
                    (i % 16 * 10) as u8,
                    255,
                ]
            })
            .collect();
        let img = compose(&lit, 16, None, true);
        assert_eq!(img[3], 0, "corner is clear");
        let mid = (8 * 16 + 8) * 4;
        assert_eq!(img[mid + 3], 255);
        assert_eq!(&img[mid..mid + 3], &lit[mid..mid + 3]);
        // a textured class modulates the light with the tile, within bounds
        let tile: Vec<u8> = (0..16 * 16)
            .flat_map(|i| {
                let v = if i % 2 == 0 { 40 } else { 200 };
                [v, v, v, 255]
            })
            .collect();
        let t = compose(&lit, 16, Some(&tile), false);
        assert_ne!(&t[mid..mid + 3], &img[mid..mid + 3]);
    }

    #[test]
    fn the_sphere_scene_is_one_closed_mesh_in_the_frame() {
        let (scene, cam) = sphere_scene([200, 40, 30]);
        assert_eq!(scene.meshes.len(), 1);
        assert!(cam.ortho);
        let m = &scene.meshes[0];
        assert!(m
            .positions
            .iter()
            .all(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2] - 1.0).abs() < 1e-4));
        assert_eq!(m.triangles.len(), 20 * 32 * 2);
    }

    #[cfg(feature = "gui")]
    #[test]
    fn a_drawn_sphere_is_lit_and_round_when_a_gpu_exists() {
        use ddc_render::headless::{render_rgba, Look};
        let (scene, cam) = sphere_scene([200, 40, 30]);
        let Ok(img) = render_rgba(&scene, &cam, (96, 96), &Look::default()) else {
            return;
        };
        let out = compose(&img.rgba, 96, None, true);
        let at = |x: usize, y: usize| &out[(y * 96 + x) * 4..(y * 96 + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0);
        assert_eq!(at(48, 48)[3], 255);
        let (a, b) = (at(36, 36), at(62, 62));
        assert_ne!(a[..3], b[..3], "shading shows");
        assert!(a[0] > a[2] && b[0] >= b[2]);
    }

    #[test]
    fn an_unknown_text_has_no_swatch_and_a_colour_makes_one() {
        assert!(resolve("zzz unknown", None).is_none());
        assert!(resolve("zzz unknown", Some(0x123456)).is_some());
    }
}
