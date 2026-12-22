// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Grid models in GeoTIFF files. The files are written here byte by byte from linear functions
//! of the position, so the value at any position is known without the reader (a bilinear
//! interpolation of a linear function is that function). The writer encodes the predictors the
//! TIFF specification and its floating-point supplement describe.

use super::grid;
use super::vgrid::parse_geotiff;

/// One image of a file.
#[derive(Clone)]
struct Img {
    w: usize,
    h: usize,
    /// First node (north-west) and the step in degrees.
    x0: f64,
    y0: f64,
    d: f64,
    /// Values of band, column, row (from the north).
    bands: Vec<fn(f64, f64) -> f64>,
    /// 1 none, 2 horizontal, 3 floating point.
    predictor: u16,
    /// Bands in planes of their own.
    planar: bool,
    tile: Option<usize>,
    deflate: bool,
    point: bool,
    /// Nodes without a value (column, row).
    holes: Vec<(usize, usize)>,
    meta: String,
    /// NewSubfileType: 1 is a reduced copy.
    kind: u32,
}

fn img(bands: Vec<fn(f64, f64) -> f64>) -> Img {
    Img {
        w: 5,
        h: 4,
        x0: 7.0,
        y0: 50.0,
        d: 0.25,
        bands,
        predictor: 1,
        planar: false,
        tile: None,
        deflate: false,
        point: true,
        holes: vec![],
        meta: String::new(),
        kind: 0,
    }
}

const NONE: f32 = -9999.0;

impl Img {
    fn value(&self, b: usize, c: usize, r: usize) -> f32 {
        if c >= self.w || r >= self.h {
            return 0.0;
        }
        if self.holes.contains(&(c, r)) {
            return NONE;
        }
        self.bands[b](self.x0 + c as f64 * self.d, self.y0 - r as f64 * self.d) as f32
    }

    /// The chunk that starts at a column and row, of the given bands, encoded.
    fn chunk(&self, c0: usize, r0: usize, cw: usize, rows: usize, bands: &[usize], le: bool) -> Vec<u8> {
        let mut out = vec![];
        for r in r0..r0 + rows {
            let vals: Vec<f32> = (c0..c0 + cw).flat_map(|c| bands.iter().map(move |b| (*b, c))).map(|(b, c)| self.value(b, c, r)).collect();
            let n = bands.len();
            match self.predictor {
                3 => {
                    // the high bytes of the row first, then byte differences
                    let mut row: Vec<u8> = (0..4).flat_map(|k| vals.iter().map(move |v| v.to_be_bytes()[k])).collect();
                    for i in (n..row.len()).rev() {
                        row[i] = row[i].wrapping_sub(row[i - n]);
                    }
                    out.extend(row);
                }
                p => {
                    let mut ints: Vec<u32> = vals.iter().map(|v| v.to_bits()).collect();
                    if p == 2 {
                        for i in (n..ints.len()).rev() {
                            ints[i] = ints[i].wrapping_sub(ints[i - n]);
                        }
                    }
                    out.extend(ints.iter().flat_map(|v| if le { v.to_le_bytes() } else { v.to_be_bytes() }));
                }
            }
        }
        if self.deflate {
            miniz_oxide::deflate::compress_to_vec_zlib(&out, 6)
        } else {
            out
        }
    }
}

fn tiff(imgs: &[Img], le: bool) -> Vec<u8> {
    let u16b = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let u32b = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let shorts = |v: &[u16]| (3_u16, v.len(), v.iter().flat_map(|x| u16b(*x)).collect::<Vec<u8>>());
    let longs = |v: &[u32]| (4_u16, v.len(), v.iter().flat_map(|x| u32b(*x)).collect::<Vec<u8>>());
    let doubles = |v: &[f64]| (12_u16, v.len(), v.iter().flat_map(|x| if le { x.to_le_bytes() } else { x.to_be_bytes() }).collect::<Vec<u8>>());
    let ascii = |s: &str| (2_u16, s.len() + 1, [s.as_bytes(), &[0]].concat());
    let mut out: Vec<u8> = if le { b"II".to_vec() } else { b"MM".to_vec() };
    out.extend(u16b(42));
    let mut link = out.len();
    out.extend(u32b(0));
    for m in imgs {
        let (cw, ch) = m.tile.map_or((m.w, 2), |t| (t, t));
        let all: Vec<usize> = (0..m.bands.len()).collect();
        let groups: Vec<Vec<usize>> = if m.planar { all.iter().map(|b| vec![*b]).collect() } else { vec![all] };
        let (mut offs, mut counts) = (vec![], vec![]);
        for g in &groups {
            for r0 in (0..m.h).step_by(ch) {
                for c0 in (0..m.w).step_by(cw) {
                    let rows = if m.tile.is_some() { ch } else { ch.min(m.h - r0) };
                    let c = m.chunk(c0, r0, cw, rows, g, le);
                    offs.push(out.len() as u32);
                    counts.push(c.len() as u32);
                    out.extend(c);
                    out.resize(out.len().next_multiple_of(2), 0);
                }
            }
        }
        let n = m.bands.len();
        let half = if m.point { 0.0 } else { m.d / 2.0 };
        let mut tags = vec![
            (254_u16, longs(&[m.kind])),
            (256, longs(&[m.w as u32])),
            (257, longs(&[m.h as u32])),
            (258, shorts(&vec![32; n])),
            (259, shorts(&[if m.deflate { 8 } else { 1 }])),
            (277, shorts(&[n as u16])),
            (284, shorts(&[if m.planar { 2 } else { 1 }])),
            (317, shorts(&[m.predictor])),
            (339, shorts(&vec![3; n])),
            (33550, doubles(&[m.d, m.d, 0.0])),
            (33922, doubles(&[0.0, 0.0, 0.0, m.x0 - half, m.y0 + half, 0.0])),
            (34735, shorts(&[1, 1, 0, 2, 1024, 0, 1, 2, 1025, 0, 1, if m.point { 2 } else { 1 }])),
            (42113, ascii("-9999")),
        ];
        if !m.meta.is_empty() {
            tags.push((42112, ascii(&format!("<GDALMetadata>{}</GDALMetadata>", m.meta))));
        }
        match m.tile {
            Some(t) => tags.extend([(322, longs(&[t as u32])), (323, longs(&[t as u32])), (324, longs(&offs)), (325, longs(&counts))]),
            None => tags.extend([(273, longs(&offs)), (278, longs(&[ch as u32])), (279, longs(&counts))]),
        }
        tags.sort_by_key(|t| t.0);
        let mut dir = u16b(tags.len() as u16).to_vec();
        for (id, (ty, count, bytes)) in tags {
            dir.extend(u16b(id));
            dir.extend(u16b(ty));
            dir.extend(u32b(count as u32));
            if bytes.len() <= 4 {
                dir.extend(&bytes);
                dir.resize(dir.len() + 4 - bytes.len(), 0);
            } else {
                dir.extend(u32b(out.len() as u32));
                out.extend(bytes);
                out.resize(out.len().next_multiple_of(2), 0);
            }
        }
        let at = out.len() as u32;
        out[link..link + 4].copy_from_slice(&u32b(at));
        out.extend(dir);
        link = out.len();
        out.extend(u32b(0));
    }
    out
}

fn height(x: f64, y: f64) -> f64 {
    40.0 + 3.0 * (x - 7.0) - 2.0 * (y - 50.0)
}
fn second(x: f64, y: f64) -> f64 {
    -7.0 + (x - 7.0) + 5.0 * (y - 50.0)
}

/// Positions inside the grid of [`img`]: on a node, between nodes, at both far corners.
const AT: [(f64, f64); 5] = [(7.25, 49.75), (7.1, 49.9), (7.93, 49.31), (7.0, 50.0), (8.0, 49.25)];

#[test]
fn every_layout_of_a_geotiff_grid_gives_the_same_values() {
    let mut n = 0;
    for le in [true, false] {
        for predictor in [1, 2, 3] {
            for planar in [false, true] {
                for tile in [None, Some(16)] {
                    for (deflate, point) in [(false, true), (true, false)] {
                        let m = Img { predictor, planar, tile, deflate, point, ..img(vec![height, second]) };
                        let what = format!("le {le} predictor {predictor} planar {planar} tile {tile:?} deflate {deflate} point {point}");
                        let g = parse_geotiff(&tiff(&[m], le)).unwrap_or_else(|e| panic!("{what}: {e}"));
                        for (x, y) in AT {
                            let v = g.at(x, y).unwrap_or_else(|| panic!("{what}: no value at {x} {y}"));
                            assert!((v[0] - height(x, y)).abs() < 1e-5 && (v[1] - second(x, y)).abs() < 1e-5, "{what}: {v:?} at {x} {y}");
                        }
                        assert!(g.at(6.99, 49.9).is_none() && g.at(7.5, 50.01).is_none() && g.at(8.01, 49.9).is_none());
                        n += 1;
                    }
                }
            }
        }
    }
    assert_eq!(n, 48);
}

#[test]
fn a_detail_grid_wins_a_reduced_copy_is_passed_over_and_holes_give_no_value() {
    fn fine(_: f64, _: f64) -> f64 {
        500.0
    }
    fn wrong(_: f64, _: f64) -> f64 {
        -1.0
    }
    let outer = Img { holes: vec![(4, 3)], ..img(vec![height]) };
    let copy = Img { kind: 1, w: 3, h: 2, d: 0.01, ..img(vec![wrong]) };
    let detail = Img { w: 3, h: 3, x0: 7.25, y0: 49.75, d: 0.05, ..img(vec![fine]) };
    let g = parse_geotiff(&tiff(&[outer, copy, detail], true)).unwrap();
    assert_eq!(g.tiles.len(), 2);
    assert!((g.at(7.3, 49.7).unwrap()[0] - 500.0).abs() < 1e-6);
    assert!((g.at(7.1, 49.9).unwrap()[0] - height(7.1, 49.9)).abs() < 1e-5);
    assert!(g.at(7.005, 49.995).is_some_and(|v| (v[0] - 40.0).abs() < 0.1), "not the reduced copy");
    assert!(g.at(7.9, 49.3).is_none(), "next to the node without a value");
}

#[test]
fn scale_and_offset_apply_and_longitudes_from_180_up_are_moved() {
    let m = Img {
        x0: 352.0,
        meta: "<Item name=\"SCALE\" sample=\"0\" role=\"scale\">0.5</Item><Item name=\"OFFSET\" sample=\"0\" role=\"offset\">10</Item>".into(),
        ..img(vec![|_, y| 4.0 * y])
    };
    let g = parse_geotiff(&tiff(&[m], true)).unwrap();
    assert!((g.at(-7.6, 49.6).unwrap()[0] - (10.0 + 2.0 * 49.6)).abs() < 1e-4);
}

/// Shifts in arc-seconds, longitude counted east, and what the position becomes.
#[test]
fn a_geotiff_shift_grid_moves_a_position_and_back() {
    fn dlat(x: f64, y: f64) -> f64 {
        -5.0 + 0.5 * (x - 7.0) + 0.25 * (y - 50.0)
    }
    fn dlon(x: f64, y: f64) -> f64 {
        -3.0 + 0.5 * (x - 7.0) - 0.75 * (y - 50.0)
    }
    fn dlon_west(x: f64, y: f64) -> f64 {
        -dlon(x, y)
    }
    fn dlat_deg(x: f64, y: f64) -> f64 {
        dlat(x, y) / 3600.0
    }
    let item = |n: &str, s: usize, v: &str| format!("<Item name=\"{n}\" sample=\"{s}\">{v}</Item>");
    let plain = img(vec![dlat, dlon]);
    let west = Img { meta: item("positive_value", 1, "west"), ..img(vec![dlat, dlon_west]) };
    // bands in the other order, named, the latitude in degrees
    let named = Img {
        meta: item("DESCRIPTION", 0, "longitude_offset") + &item("DESCRIPTION", 1, "latitude_offset") + &item("UNITTYPE", 1, "degree"),
        ..img(vec![dlon, dlat_deg])
    };
    for (what, m) in [("plain", plain), ("west", west), ("named", named)] {
        let g = grid::parse_geotiff(&tiff(&[m], false)).unwrap_or_else(|e| panic!("{what}: {e}"));
        for (x, y) in [(7.1, 49.9), (7.93, 49.31), (7.5, 49.6)] {
            let (lon, lat) = g.forward(x, y).unwrap();
            // 1e-9 degrees is a tenth of a millimetre
            assert!((lon - (x + dlon(x, y) / 3600.0)).abs() < 1e-9, "{what}: {lon} at {x} {y}");
            assert!((lat - (y + dlat(x, y) / 3600.0)).abs() < 1e-9, "{what}: {lat} at {x} {y}");
            let (bx, by) = g.inverse(lon, lat).unwrap();
            assert!((bx - x).abs() < 1e-10 && (by - y).abs() < 1e-10, "{what}: back {bx} {by}");
        }
        assert!(g.forward(9.0, 49.6).is_none());
    }
    let hole = Img { holes: vec![(2, 1)], ..img(vec![dlat, dlon]) };
    let g = grid::parse_geotiff(&tiff(&[hole], true)).unwrap();
    assert!(g.forward(7.4, 49.8).is_none() && g.forward(7.9, 49.3).is_some());
}

#[test]
fn a_damaged_or_foreign_grid_file_is_refused_and_never_panics() {
    let ok = tiff(&[Img { deflate: true, predictor: 3, ..img(vec![height, second]) }], true);
    assert!(parse_geotiff(&ok).is_ok());
    for cut in 0..ok.len() {
        let _ = parse_geotiff(&ok[..cut]);
    }
    for i in 0..ok.len() {
        let mut b = ok.clone();
        b[i] ^= 0xFF;
        let _ = parse_geotiff(&b);
        let _ = grid::parse_geotiff(&b);
    }
    // one band is no shift grid; a unit that is no angle is not guessed
    assert!(grid::parse_geotiff(&tiff(&[img(vec![height])], true)).unwrap_err().contains("longitude_offset"));
    let metre = Img { meta: "<Item name=\"UNITTYPE\" sample=\"0\">metre</Item>".into(), ..img(vec![height, second]) };
    assert!(grid::parse_geotiff(&tiff(&[metre], true)).unwrap_err().contains("metre"));
    // a directory chain that runs in a circle ends
    let mut ring = tiff(&[img(vec![height])], true);
    let first = [ring[4], ring[5], ring[6], ring[7]];
    let end = ring.len() - 4;
    ring[end..].copy_from_slice(&first);
    assert!(parse_geotiff(&ring).unwrap_err().contains("chain"));
}
