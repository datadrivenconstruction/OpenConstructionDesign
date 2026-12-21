// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family thumbnail: software rasterization of a mesh (front-right-top isometric view,
//! z-buffer, flat shading), RGBA with a transparent background. No GPU, so it works in the model and in tests.

use crate::pm::Pm;
use super::{Family, FamilyError, Lod, Value};
use crate::math::{v3, V3};
use crate::mesh::Mesh;

pub const SIZE: u32 = 96;

/// Effective image size: `render` and `thumbnail` return `clamp_size(size)²·4` bytes.
pub fn clamp_size(size: u32) -> u32 {
    size.clamp(8, 512)
}

/// RGBA `n × n`, n = `clamp_size(size)` (rows top to bottom). An empty mesh gives a transparent image.
pub fn render(mesh: &Mesh, size: u32, rgb: [u8; 3]) -> Vec<u8> {
    render_view(mesh, size, rgb, 0.0)
}

/// `render` with the model turned `yaw_deg` degrees about the vertical axis (the camera and
/// light stay put); 0 is the default view.
pub fn render_view(mesh: &Mesh, size: u32, rgb: [u8; 3], yaw_deg: f64) -> Vec<u8> {
    let (sy, cy) = yaw_deg.to_radians().sin_cos_p();
    let rot = |p: V3| v3(p.x * cy - p.y * sy, p.x * sy + p.y * cy, p.z);
    draw(mesh, size, v3(-1.0, 1.0, -0.8), &rot, &|_| (rgb, false))
}

/// The mesh seen along `look` (z up; straight down keeps y up), each triangle in the colour of
/// its `face_of`; `true` beside the colour lets what lies behind show through (glass).
pub fn render_along(mesh: &Mesh, size: u32, look: V3, paint: &dyn Fn(u32) -> ([u8; 3], bool)) -> Vec<u8> {
    draw(mesh, size, look, &|p| p, paint)
}

fn draw(mesh: &Mesh, size: u32, look: V3, rot: &dyn Fn(V3) -> V3, paint: &dyn Fn(u32) -> ([u8; 3], bool)) -> Vec<u8> {
    let n = clamp_size(size) as usize;
    let mut img = vec![0u8; n * n * 4];
    if mesh.triangles.is_empty() {
        return img;
    }
    // view: the camera looks along d; screen axes u (right) and w (up)
    let d = look.normalized();
    let flat = v3(d.y, -d.x, 0.0);
    let u = if flat.len() < 1e-9 { v3(1.0, 0.0, 0.0) } else { flat.normalized() };
    let w = u.cross(d).normalized() * -1.0;
    let w = if w.z < 0.0 { w * -1.0 } else { w };
    let proj = |p: V3| (p.dot(u), p.dot(w), p.dot(d));
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in &mesh.positions {
        let (a, b, _) = proj(rot(*p));
        lo = (lo.0.min(a), lo.1.min(b));
        hi = (hi.0.max(a), hi.1.max(b));
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(1e-9);
    let k = (n as f64 - 4.0) / span;
    let (cx, cy) = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let scr = |p: V3| {
        let (a, b, z) = proj(p);
        (
            (a - cx) * k + n as f64 / 2.0,
            n as f64 / 2.0 - (b - cy) * k,
            z,
        )
    };
    let light = v3(0.4, -0.5, 0.9).normalized();
    let mut zb = vec![f64::MAX; n * n];
    for (ti, t) in mesh.triangles.iter().enumerate() {
        let (rgb, clear) = paint(mesh.face_of.get(ti).copied().unwrap_or(0));
        let [a, b, c] =
            t.map(|i| mesh.positions.get(i as usize).copied().map(rot).unwrap_or_default());
        let nrm = (b - a).cross(c - a);
        if nrm.len() < 1e-15 {
            continue;
        }
        let nrm = nrm.normalized();
        // a normal pointing away from the camera is a back face; open meshes are drawn on both sides
        let nl = nrm.dot(light).abs();
        let shade = 0.35 + 0.65 * nl;
        let col = rgb.map(|c| (c as f64 * shade).round().clamp(0.0, 255.0) as u8);
        let (p0, p1, p2) = (scr(a), scr(b), scr(c));
        let minx = p0.0.min(p1.0).min(p2.0).floor().max(0.0) as usize;
        let maxx = (p0.0.max(p1.0).max(p2.0).ceil() as usize).min(n - 1);
        let miny = p0.1.min(p1.1).min(p2.1).floor().max(0.0) as usize;
        let maxy = (p0.1.max(p1.1).max(p2.1).ceil() as usize).min(n - 1);
        let area = (p1.0 - p0.0) * (p2.1 - p0.1) - (p2.0 - p0.0) * (p1.1 - p0.1);
        if area.abs() < 1e-12 {
            continue;
        }
        for y in miny..=maxy {
            for x in minx..=maxx {
                if clear && (x + y) % 2 == 0 {
                    continue;
                }
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((p1.0 - px) * (p2.1 - py) - (p2.0 - px) * (p1.1 - py)) / area;
                let w1 = ((p2.0 - px) * (p0.1 - py) - (p0.0 - px) * (p2.1 - py)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                    continue;
                }
                let z = w0 * p0.2 + w1 * p1.2 + w2 * p2.2;
                let i = y * n + x;
                if z < zb[i] {
                    zb[i] = z;
                    img[i * 4..i * 4 + 4].copy_from_slice(&[col[0], col[1], col[2], 255]);
                }
            }
        }
    }
    img
}

/// Family thumbnail from the first type (or the default values).
pub fn thumbnail(f: &Family, size: u32) -> Result<Vec<u8>, FamilyError> {
    let tv: Vec<(String, Value)> = f
        .types
        .first()
        .map(|t| t.values.clone())
        .unwrap_or_default();
    let r = f.resolve(&tv, &[])?;
    let b = f.build_shown(&r, Lod::Medium)?;
    Ok(render(&b.mesh, size, [176, 160, 140]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_view_differs_and_yaw_zero_is_the_default() {
        let f = Family::parse("family Box
param L length type 2m
param W length type 0.5m
extrude B rect(0, 0, L, W) z(0, 1m)
").unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        let m = f.build(&r, Lod::Medium).unwrap().mesh;
        let base = render(&m, 64, [176, 160, 140]);
        assert_eq!(base, render_view(&m, 64, [176, 160, 140], 0.0));
        assert_ne!(base, render_view(&m, 64, [176, 160, 140], 90.0));
    }

    #[test]
    fn a_view_holds_the_whole_family_whatever_its_proportions() {
        for size in ["rect(0, 0, 0.5m, 0.5m) z(0, 9m)", "rect(0, 0, 9m, 0.5m) z(0, 0.5m)", "rect(3m, 0, 3.5m, 7m) z(5m, 5.5m)"] {
            let f = Family::parse(&format!("family Long\nextrude A {size}\n")).unwrap();
            let m = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap().mesh;
            for look in [v3(0.0, 1.0, 0.0), v3(-1.0, 0.0, 0.0), v3(0.0, 0.0, -1.0), v3(-1.0, 1.0, -0.8)] {
                let n = 64usize;
                let img = render_along(&m, n as u32, look, &|_| ([200, 0, 0], false));
                let on: Vec<(usize, usize)> = (0..n * n).filter(|i| img[i * 4 + 3] > 0).map(|i| (i % n, i / n)).collect();
                assert!(!on.is_empty(), "{size} {look:?}");
                let cut = on.iter().any(|&(x, y)| x == 0 || y == 0 || x == n - 1 || y == n - 1);
                assert!(!cut, "{size} {look:?} reaches the edge of its picture");
            }
        }
    }

    #[test]
    fn a_view_along_an_axis_shows_that_side_and_glass_lets_the_back_through() {
        let f = Family::parse("family Two
extrude Front rect(0, 0, 1m, 0.1m) z(0, 1m)
extrude Back rect(0, 0.5m, 1m, 0.6m) z(0, 1m)
").unwrap();
        let m = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap().mesh;
        let at = |look: V3, clear: bool, dx: usize| {
            let img = render_along(&m, 64, look, &|k| if k == 0 { ([200, 0, 0], clear) } else { ([0, 0, 200], false) });
            let i = (32 * 64 + 32 + dx) * 4;
            [img[i], img[i + 2]]
        };
        assert!(at(v3(0.0, 1.0, 0.0), false, 0)[0] > 0 && at(v3(0.0, 1.0, 0.0), false, 1)[0] > 0);
        assert!(at(v3(0.0, -1.0, 0.0), false, 0)[1] > 0, "from behind the back part is in front");
        let (p, q) = (at(v3(0.0, 1.0, 0.0), true, 0), at(v3(0.0, 1.0, 0.0), true, 1));
        assert!((p[1] > 0) != (q[1] > 0), "{p:?} {q:?}");
    }

    #[test]
    fn thumbnail_has_opaque_center_and_clear_corner() {
        let f = Family::parse(
            "family Cube\nparam S length type 1m\nextrude B rect(0, 0, S, S) z(0, S)\n",
        )
        .unwrap();
        let img = thumbnail(&f, 64).unwrap();
        assert_eq!(img.len(), 64 * 64 * 4);
        let a = |x: usize, y: usize| img[(y * 64 + x) * 4 + 3];
        assert_eq!(a(32, 32), 255);
        assert_eq!(a(0, 0), 0);
        // out of range: the size is clamped and the buffer length matches it
        for (ask, n) in [(2u32, 8usize), (4000, 512)] {
            assert_eq!(clamp_size(ask) as usize, n);
            assert_eq!(thumbnail(&f, ask).unwrap().len(), n * n * 4);
        }
    }
}
