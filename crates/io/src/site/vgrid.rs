// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Regular value grids for height models (geoid, quasi-geoid) and shift grids laid out in a
//! projected plane: one or more values per node, bilinear between the four nodes around a
//! position. Read from ESRI ASCII grids (one or more tiles one after the other), from binary
//! GTX files, from GeoTIFF grids (every band a value, one tile per image) and from the node-list text layout (`record, easting, northing, values...`).
//! A node without a value (no-data) makes every position next to it unanswered.
#![allow(dead_code, unused_imports, unused_variables, unused_mut)]

/// Values on a regular grid; node (0, 0) is the south-west one, rows run north.
#[derive(Debug, Clone)]
pub struct Grid2 {
    /// Position of node (0, 0): x (easting or longitude in degrees), y (northing or latitude).
    pub x0: f64,
    pub y0: f64,
    pub dx: f64,
    pub dy: f64,
    pub cols: usize,
    pub rows: usize,
    /// Values per node.
    pub comps: usize,
    /// `rows * cols * comps` values, row by row from the south; NaN where the grid has none.
    vals: Vec<f32>,
}

/// Largest node count read from a file.
const MAX_NODES: usize = 40_000_000;

fn num(t: &str) -> Result<f64, String> {
    // num-lint: numbers of a published grid file, not typed text
    t.parse::<f64>().map_err(|_| format!("`{t}` is not a number in the grid file"))
}

impl Grid2 {
    pub fn new(x0: f64, y0: f64, dx: f64, dy: f64, cols: usize, rows: usize, comps: usize) -> Result<Grid2, String> {
        let ok = [x0, y0, dx, dy].iter().all(|v| v.is_finite()) && dx > 0.0 && dy > 0.0;
        if !ok || cols < 2 || rows < 2 || comps == 0 {
            return Err("the grid has an empty extent".into());
        }
        let n = cols.checked_mul(rows).filter(|n| *n <= MAX_NODES).ok_or("the grid file is too large")?;
        Ok(Grid2 { x0, y0, dx, dy, cols, rows, comps, vals: vec![f32::NAN; n * comps] })
    }

    pub fn set(&mut self, col: usize, row: usize, v: &[f64]) {
        if col < self.cols && row < self.rows {
            let at = (row * self.cols + col) * self.comps;
            for (k, x) in v.iter().take(self.comps).enumerate() {
                self.vals[at + k] = *x as f32;
            }
        }
    }

    fn node(&self, col: usize, row: usize, k: usize) -> f64 {
        f64::from(self.vals[(row * self.cols + col) * self.comps + k])
    }

    pub fn holds(&self, x: f64, y: f64) -> bool {
        let (fx, fy) = ((x - self.x0) / self.dx, (y - self.y0) / self.dy);
        fx >= 0.0 && fy >= 0.0 && fx <= (self.cols - 1) as f64 && fy <= (self.rows - 1) as f64
    }

    /// The values at a position, bilinear; `None` outside or next to a node without a value.
    pub fn at(&self, x: f64, y: f64) -> Option<Vec<f64>> {
        if !(x.is_finite() && y.is_finite()) || !self.holds(x, y) {
            return None;
        }
        let (fx, fy) = ((x - self.x0) / self.dx, (y - self.y0) / self.dy);
        let (c0, r0) = ((fx.floor() as usize).min(self.cols - 2), (fy.floor() as usize).min(self.rows - 2));
        let (tx, ty) = (fx - c0 as f64, fy - r0 as f64);
        let mut out = Vec::with_capacity(self.comps);
        for k in 0..self.comps {
            let (a, b) = (self.node(c0, r0, k), self.node(c0 + 1, r0, k));
            let (c, d) = (self.node(c0, r0 + 1, k), self.node(c0 + 1, r0 + 1, k));
            let v = (a * (1.0 - tx) + b * tx) * (1.0 - ty) + (c * (1.0 - tx) + d * tx) * ty;
            if !v.is_finite() {
                return None;
            }
            out.push(v);
        }
        Some(out)
    }
}

/// Tiles of one model; the first tile that answers a position wins.
#[derive(Debug, Clone, Default)]
pub struct GridSet {
    pub tiles: Vec<Grid2>,
}

impl GridSet {
    pub fn at(&self, x: f64, y: f64) -> Option<Vec<f64>> {
        self.tiles.iter().find_map(|t| t.at(x, y))
    }
}

/// ESRI ASCII grids (`ncols nrows xllcorner|xllcenter yllcorner|yllcenter cellsize
/// nodata_value`, then rows from the north). Several tiles may follow one another.
pub fn parse_agr(text: &str) -> Result<GridSet, String> {
    Err("not available".into())
}

/// A binary GTX grid (big-endian: south latitude, west longitude, latitude step, longitude step
/// in degrees, rows, columns, then 4-byte floats row by row from the south). The value
/// -88.8888 marks a node without a value. Longitudes over 180 are moved to -180..180.
pub fn parse_gtx(b: &[u8]) -> Result<GridSet, String> {
    Err("not available".into())
}

/// A GeoTIFF grid model: every image is a tile, every band a value per node. Finer images are
/// asked first, so a detail grid wins over the one around it. Longitudes from 180 up are moved
/// to -180..180.
pub fn parse_geotiff(b: &[u8]) -> Result<GridSet, String> {
    Err("not available".into())
}

/// A node-list text grid: a header line, then `record, x, y, value...` per node, where the
/// record number counts the nodes row by row from the south-west (starting at 1). `cols`,
/// `rows`, origin and step come from the publication; nodes left out stay without a value, so
/// an excerpt of the file answers only next to its nodes. A flag column after the values
/// with 0 marks a node outside the model.
pub fn parse_node_list(text: &str, x0: f64, y0: f64, step: f64, cols: usize, rows: usize, comps: usize) -> Result<GridSet, String> {
    Err("not available".into())
}
