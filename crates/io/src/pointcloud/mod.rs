// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point clouds: readers (XYZ/PTS/CSV, PLY, LAS, LAZ, E57), a referenced layer and an LOD octree.
//! The cloud is never embedded in the project: the project keeps a `PointCloudRef` to the file.
use std::path::Path;

pub mod analysis;
mod las;
pub mod octree;
mod ply;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_analysis;
mod text;

pub use las::MAX_POINTS;
pub use octree::{Aabb, Octree, Selection};

/// Points in local single precision around `origin` (scan coordinates can be 1e6 m large).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cloud {
    pub origin: [f64; 3],
    pub pos: Vec<[f32; 3]>,
    /// Empty when the file has no colors.
    pub rgb: Vec<[u8; 3]>,
    /// Intensity 0..=65535; empty when the file has none.
    pub intensity: Vec<u16>,
    /// Points in the file when it held more than one cloud keeps (evenly thinned); 0: all read.
    pub file_points: u64,
}

impl Cloud {
    pub fn len(&self) -> usize {
        self.pos.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }
    /// World position of point `i`.
    pub fn world(&self, i: usize) -> [f64; 3] {
        let p = self.pos[i];
        [
            self.origin[0] + p[0] as f64,
            self.origin[1] + p[1] as f64,
            self.origin[2] + p[2] as f64,
        ]
    }
    /// Local bounds (min, max); `None` for an empty cloud.
    pub fn bounds(&self) -> Option<Aabb> {
        Aabb::of(&self.pos)
    }
}

/// Builds a `Cloud` point by point; the first point fixes the origin.
#[derive(Default)]
pub(crate) struct Builder {
    cloud: Cloud,
    started: bool,
}

impl Builder {
    pub(crate) fn with_capacity(n: usize) -> Self {
        let mut b = Self::default();
        b.cloud.pos.reserve(n.min(1 << 26));
        b
    }
    pub(crate) fn push(&mut self, p: [f64; 3], rgb: Option<[u8; 3]>, intensity: Option<u16>) {
        if !p.iter().all(|v| v.is_finite()) {
            return;
        }
        if !self.started {
            self.started = true;
            self.cloud.origin = [p[0].floor(), p[1].floor(), p[2].floor()];
        }
        let o = self.cloud.origin;
        let n = self.cloud.pos.len();
        self.cloud.pos.push([
            (p[0] - o[0]) as f32,
            (p[1] - o[1]) as f32,
            (p[2] - o[2]) as f32,
        ]);
        // a channel present on some points only is padded so indices stay aligned
        if let Some(c) = rgb {
            self.cloud.rgb.resize(n, [255, 255, 255]);
            self.cloud.rgb.push(c);
        } else if !self.cloud.rgb.is_empty() {
            self.cloud.rgb.push([255, 255, 255]);
        }
        if let Some(i) = intensity {
            self.cloud.intensity.resize(n, 0);
            self.cloud.intensity.push(i);
        } else if !self.cloud.intensity.is_empty() {
            self.cloud.intensity.push(0);
        }
    }
    pub(crate) fn finish(self) -> Cloud {
        self.cloud
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// XYZ, TXT, CSV, ASC: one point per line, x y z [intensity] [r g b].
    Xyz,
    /// PTS: a point count line, then x y z intensity r g b.
    Pts,
    Ply,
    Las,
    Laz,
    E57,
}

impl Format {
    pub fn from_path(p: &Path) -> Option<Format> {
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "xyz" | "txt" | "csv" | "asc" => Format::Xyz,
            "pts" => Format::Pts,
            "ply" => Format::Ply,
            "las" => Format::Las,
            "laz" => Format::Laz,
            "e57" => Format::E57,
            _ => return None,
        })
    }
    /// File-dialog extensions.
    pub const EXTENSIONS: [&'static str; 9] = [
        "e57", "las", "laz", "ply", "pts", "xyz", "txt", "csv", "asc",
    ];
}

/// Reader progress: `tick(done, total)` returns false to cancel.
pub trait Progress {
    fn tick(&mut self, done: u64, total: u64) -> bool;
}

impl Progress for () {
    fn tick(&mut self, _: u64, _: u64) -> bool {
        true
    }
}

impl<F: FnMut(u64, u64) -> bool> Progress for F {
    fn tick(&mut self, done: u64, total: u64) -> bool {
        self(done, total)
    }
}

pub(crate) const CANCELLED: &str = "cancelled";

/// Reads a cloud from memory (`E57` needs `read_path`).
pub fn read_bytes(fmt: Format, data: &[u8], prog: &mut dyn Progress) -> Result<Cloud, String> {
    match fmt {
        Format::Xyz => text::read(data, false, prog),
        Format::Pts => text::read(data, true, prog),
        Format::Ply => ply::read(data, prog),
        Format::Las | Format::Laz => las::read(data, prog),
        Format::E57 => read_e57(std::io::Cursor::new(data), prog),
    }
}

/// Reads a cloud file; the format comes from the extension.
pub fn read_path(path: &Path, prog: &mut dyn Progress) -> Result<Cloud, String> {
    let fmt = Format::from_path(path)
        .ok_or_else(|| format!("unsupported point cloud file: {}", path.display()))?;
    if fmt == Format::E57 {
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        return read_e57(std::io::BufReader::with_capacity(256 * 1024, f), prog);
    }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    read_bytes(fmt, &data, prog)
}

/// All scans of an E57 file, each placed by its own pose, merged into one cloud.
fn read_e57<R: std::io::Read + std::io::Seek>(
    src: R,
    prog: &mut dyn Progress,
) -> Result<Cloud, String> {
    let mut r = e57::E57Reader::new(src).map_err(|e| format!("E57: {e}"))?;
    let pcs = r.pointclouds();
    let total: u64 = pcs.iter().map(|p| p.records).sum();
    let mut b = Builder::with_capacity(total as usize);
    let mut done = 0u64;
    for pc in &pcs {
        let it = r.pointcloud_simple(pc).map_err(|e| format!("E57: {e}"))?;
        for p in it {
            let p = p.map_err(|e| format!("E57: {e}"))?;
            done += 1;
            if done % 65536 == 0 && !prog.tick(done, total) {
                return Err(CANCELLED.into());
            }
            let e57::CartesianCoordinate::Valid { x, y, z } = p.cartesian else {
                continue;
            };
            let rgb = p
                .color
                .map(|c| [unit_u8(c.red), unit_u8(c.green), unit_u8(c.blue)]);
            let inten = p
                .intensity
                .map(|i| (i.clamp(0.0, 1.0) * 65535.0).round() as u16);
            b.push([x, y, z], rgb, inten);
        }
    }
    prog.tick(done, total);
    Ok(b.finish())
}

fn unit_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// How a referenced cloud is colored in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    /// File colors; intensity, then a single color when the file has none.
    #[default]
    Rgb,
    Intensity,
    Elevation,
    Single,
}

/// A point cloud referenced by the project (the points stay in their file).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PointCloudRef {
    pub name: String,
    /// Path as chosen by the user; relative paths resolve against the project folder.
    pub path: String,
    /// Shift added to file coordinates (meters), e.g. to bring survey coordinates to the project origin.
    #[serde(default)]
    pub offset: [f64; 3],
    /// Rotation about Z in degrees, applied before `offset`, about `pivot`.
    #[serde(default)]
    pub rotation_deg: f64,
    /// File point the rotation turns about (meters); a survey cloud moved near the origin by
    /// `offset` is turned about that corner, not about a point millions of meters away.
    #[serde(default)]
    pub pivot: [f64; 3],
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default)]
    pub color: ColorMode,
    /// Point size on screen, pixels.
    #[serde(default = "two")]
    pub point_px: f32,
}

fn yes() -> bool {
    true
}
fn two() -> f32 {
    2.0
}

impl PointCloudRef {
    pub fn new(path: &str) -> Self {
        let name = Path::new(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cloud")
            .to_string();
        Self {
            name,
            path: path.into(),
            offset: [0.0; 3],
            rotation_deg: 0.0,
            pivot: [0.0; 3],
            visible: true,
            color: ColorMode::Rgb,
            point_px: 2.0,
        }
    }
    /// Project position of a file point.
    pub fn place(&self, p: [f64; 3]) -> [f64; 3] {
        let (s, c) = self.rotation_deg.to_radians().sin_cos();
        let (x, y) = (p[0] - self.pivot[0], p[1] - self.pivot[1]);
        [
            x * c - y * s + self.pivot[0] + self.offset[0],
            x * s + y * c + self.pivot[1] + self.offset[1],
            p[2] + self.offset[2],
        ]
    }
}
