// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Regular value grids for height models (geoid, quasi-geoid) and shift grids laid out in a
//! projected plane: one or more values per node, bilinear between the four nodes around a
//! position. Read from ESRI ASCII grids (one or more tiles one after the other), from binary
//! GTX files, from GeoTIFF grids (every band a value, one tile per image) and from the node-list text layout (`record, easting, northing, values...`).
//! A node without a value (no-data) makes every position next to it unanswered.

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
    let mut it = text.split_ascii_whitespace().peekable();
    let mut tiles = vec![];
    while it.peek().is_some() {
        let mut head = std::collections::BTreeMap::new();
        while let Some(k) = it.peek() {
            // num-lint: a header word ends where the numbers of a published grid file begin
            if k.parse::<f64>().is_ok() {
                break;
            }
            let k = it.next().unwrap_or_default().to_ascii_lowercase();
            let v = it.next().ok_or("the grid header is cut short")?;
            head.insert(k, num(v)?);
        }
        let get = |k: &str| head.get(k).copied();
        let (Some(nc), Some(nr), Some(cs)) = (get("ncols"), get("nrows"), get("cellsize")) else {
            return Err("not an ASCII grid: ncols, nrows or cellsize is missing".into());
        };
        let (cols, rows) = (nc as usize, nr as usize);
        // a corner names the outer edge of the first cell; the node is the cell centre
        let x0 = get("xllcenter").or_else(|| get("xllcorner").map(|v| v + cs / 2.0)).ok_or("the grid names no x origin")?;
        let y0 = get("yllcenter").or_else(|| get("yllcorner").map(|v| v + cs / 2.0)).ok_or("the grid names no y origin")?;
        let nodata = get("nodata_value");
        let mut g = Grid2::new(x0, y0, cs, cs, cols, rows, 1)?;
        for r in 0..rows {
            for c in 0..cols {
                let v = num(it.next().ok_or("the grid file is cut short")?)?;
                if nodata != Some(v) {
                    g.set(c, rows - 1 - r, &[v]);
                }
            }
        }
        tiles.push(g);
    }
    if tiles.is_empty() {
        return Err("the grid file is empty".into());
    }
    Ok(GridSet { tiles })
}

/// A binary GTX grid (big-endian: south latitude, west longitude, latitude step, longitude step
/// in degrees, rows, columns, then 4-byte floats row by row from the south). The value
/// -88.8888 marks a node without a value. Longitudes over 180 are moved to -180..180.
pub fn parse_gtx(b: &[u8]) -> Result<GridSet, String> {
    let f8 = |o: usize| b.get(o..o + 8).and_then(|s| s.try_into().ok()).map(f64::from_be_bytes);
    let i4 = |o: usize| b.get(o..o + 4).and_then(|s| s.try_into().ok()).map(i32::from_be_bytes);
    let (Some(lat0), Some(mut lon0), Some(dlat), Some(dlon), Some(rows), Some(cols)) = (f8(0), f8(8), f8(16), f8(24), i4(32), i4(36)) else {
        return Err("not a GTX grid file".into());
    };
    if rows < 2 || cols < 2 {
        return Err("not a GTX grid file".into());
    }
    if lon0 >= 180.0 {
        lon0 -= 360.0;
    }
    let (rows, cols) = (rows as usize, cols as usize);
    let mut g = Grid2::new(lon0, lat0, dlon, dlat, cols, rows, 1)?;
    if b.len() < 40 + rows * cols * 4 {
        return Err("the grid file is cut short".into());
    }
    for r in 0..rows {
        for c in 0..cols {
            let o = 40 + (r * cols + c) * 4;
            let v = f32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
            if (v + 88.8888).abs() > 1e-3 {
                g.set(c, r, &[f64::from(v)]);
            }
        }
    }
    Ok(GridSet { tiles: vec![g] })
}

/// A GeoTIFF grid model: every image is a tile, every band a value per node. Finer images are
/// asked first, so a detail grid wins over the one around it. Longitudes from 180 up are moved
/// to -180..180.
pub fn parse_geotiff(b: &[u8]) -> Result<GridSet, String> {
    let mut tiles = vec![];
    for r in crate::topo::geotiff::read_rasters(b)? {
        if r.items.iter().any(|i| i.0 == "constant_offset") {
            return Err("a grid with a constant offset is not supported".into());
        }
        let (mut x0, y0) = (r.x0.min(r.x0 + (r.w - 1) as f64 * r.dx), r.y0.min(r.y0 + (r.h - 1) as f64 * r.dy));
        if r.geographic && x0 >= 180.0 {
            x0 -= 360.0;
        }
        let mut g = Grid2::new(x0, y0, r.dx.abs(), r.dy.abs(), r.w, r.h, r.bands.len())?;
        let mut v = vec![0.0; r.bands.len()];
        for row in 0..r.h {
            for col in 0..r.w {
                for (o, b) in v.iter_mut().zip(&r.bands) {
                    *o = b[row * r.w + col];
                }
                let c = if r.dx > 0.0 { col } else { r.w - 1 - col };
                g.set(c, if r.dy > 0.0 { row } else { r.h - 1 - row }, &v);
            }
        }
        tiles.push(g);
    }
    tiles.sort_by(|a, b| a.dy.total_cmp(&b.dy));
    Ok(GridSet { tiles })
}

/// A node-list text grid: a header line, then `record, x, y, value...` per node, where the
/// record number counts the nodes row by row from the south-west (starting at 1). `cols`,
/// `rows`, origin and step come from the publication; nodes left out stay without a value, so
/// an excerpt of the file answers only next to its nodes. A flag column after the values
/// with 0 marks a node outside the model.
pub fn parse_node_list(text: &str, x0: f64, y0: f64, step: f64, cols: usize, rows: usize, comps: usize) -> Result<GridSet, String> {
    let mut g = Grid2::new(x0, y0, step, step, cols, rows, comps)?;
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() < 3 + comps {
            continue;
        }
        let rec = num(f[0])? as usize;
        if rec == 0 || rec > cols * rows {
            return Err(format!("record {rec} is outside the grid"));
        }
        let (c, r) = ((rec - 1) % cols, (rec - 1) / cols);
        // the record's own position must be the node it names
        if (num(f[1])? - (x0 + c as f64 * step)).abs() > 1e-6 || (num(f[2])? - (y0 + r as f64 * step)).abs() > 1e-6 {
            return Err(format!("record {rec} does not sit on its grid node"));
        }
        // a flag column after the values: 0 marks a node outside the model
        if f.get(3 + comps).is_some_and(|t| num(t).ok() == Some(0.0)) {
            continue;
        }
        let v: Result<Vec<f64>, String> = f[3..3 + comps].iter().map(|t| num(t)).collect();
        g.set(c, r, &v?);
    }
    Ok(GridSet { tiles: vec![g] })
}
