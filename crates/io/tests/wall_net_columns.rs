// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A column in a wall comes off the net volume of the wall once, joined to it or not, and every
//! export gives the same volume. The IFC file states it beside the net volume of the body, which
//! a column without a join does not cut.

use ddc_io::ifc::{export_ifc_with, IfcOptions};
use ddc_model::{ColumnSpec, LayerSpec, MemberShape, Model, RoofKind, RoofSpec, WallSpec};

const THICK: f64 = 0.3;
/// A column of 0.2 x 0.2 x 3 m that stands wholly in the wall.
const WHOLE: f64 = 0.12;

struct House {
    m: Model,
    wall: i64,
    level: i64,
    upper: i64,
    member_type: i64,
    /// The middle of the wall, on its axis.
    mid: (f64, f64),
    bulge: f64,
}

/// A wall of 6 m by 3 m; `bulge` bends it, `gable` raises its middle to 5 m.
fn house(bulge: f64, gable: bool) -> House {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let upper = m.add_level("L2", 3.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.2), layer("Insulation", 0.1)]).unwrap();
    let spec = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = m.add_arc_wall(&spec, bulge).unwrap();
    if gable {
        let len = m.wall_length(wall).unwrap();
        m.set_wall_top_profile(wall, Some(&[(0.0, 3.0), (len / 2.0, 5.0), (len, 3.0)])).unwrap();
    }
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.2, h: 0.2 }, "concrete").unwrap();
    House { m, wall, level, upper, member_type, mid: (3.0, -3.0 * bulge), bulge }
}

impl House {
    /// A column at `along` from the middle of the wall and `off` its axis.
    fn column(&mut self, along: f64, off: f64, joined: bool) -> i64 {
        self.column_to(3.0, along, off, joined)
    }

    /// [`House::column`] with its top at `top`.
    fn column_to(&mut self, top: f64, along: f64, off: f64, joined: bool) -> i64 {
        // away from the middle the axis of an arc turns back to its chord
        let rise = match 3.0 * self.bulge {
            0.0 => 0.0,
            sag => {
                let radius = (9.0 + sag * sag) / (2.0 * sag);
                radius - (radius * radius - along * along).sqrt()
            }
        };
        let spec = ColumnSpec {
            level: self.level,
            top_level: Some(self.upper),
            member_type: self.member_type,
            structural: true,
            at: (self.mid.0 + along, self.mid.1 + rise + off),
            base_offset: 0.0,
            top_offset: top - 3.0,
            rotation: 0.0,
            top_at: None,
        };
        let c = self.m.add_column(&spec).unwrap();
        if joined {
            self.m.join_geometry(("col", c), ("wall", self.wall)).unwrap();
        }
        c
    }

    fn net(&self) -> f64 {
        let q = "SELECT SUM(volume) FROM wall_qty WHERE wall=?1";
        self.m.sql().query_row(q, [self.wall], |r| r.get(0)).unwrap()
    }

    /// `NetVolume`, `GrossVolume` and, where it is stated, `TakeoffVolume` of the IFC file.
    fn ifc(&self) -> (f64, f64, Option<f64>) {
        let (t, _) = export_ifc_with(&self.m, &IfcOptions::default()).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        // a wall writes its volumes right after its net side area
        let at = lines.iter().position(|l| l.contains("'NetSideArea'")).unwrap();
        let value = |line: &str, name: &str| -> f64 {
            let (_, rest) = line.split_once(&format!("IFCQUANTITYVOLUME('{name}',")).unwrap();
            rest.split(',').nth(2).unwrap().parse().unwrap()
        };
        let takeoff = lines.iter().find(|l| l.contains("'TakeoffVolume'")).map(|l| value(l, "TakeoffVolume"));
        (value(lines[at + 1], "NetVolume"), value(lines[at + 2], "GrossVolume"), takeoff)
    }

    /// The wall in the estimate, in the elements for the ERP and in the workbook.
    fn others(&mut self, name: &str) -> [(&'static str, f64); 3] {
        let layers = ddc_io::takeoff::collect_layers_ro(&self.m).unwrap();
        let estimate = layers.iter().filter(|(k, _)| k.0 == "wall").map(|(_, r)| r.volume_m3).sum();
        let rows = ddc_io::elements_parquet::collect(&mut self.m, &Default::default()).unwrap().rows;
        let erp = rows.iter().filter(|r| r.element_type == "Wall").filter_map(|r| r.volume_m3).sum();
        let dir = std::env::temp_dir().join(format!("ocd_wall_net_{}_{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.xlsx");
        ddc_io::xlsx::export_xlsx(&self.m, &path).unwrap();
        let book = {
            use calamine::{open_workbook_auto, Data, Reader};
            let mut wb = open_workbook_auto(&path).unwrap();
            let sheet = wb.worksheet_range("Quantities").unwrap();
            let number = |c: Option<&Data>| match c {
                Some(Data::Float(v)) => *v,
                Some(Data::Int(v)) => *v as f64,
                _ => 0.0,
            };
            // columns: wall, layer, material, plan area, volume; a heading has no number
            let sum: f64 = sheet.rows().map(|r| number(r.get(4))).sum();
            sum
        };
        std::fs::remove_dir_all(&dir).unwrap();
        [("estimate", estimate), ("ERP", erp), ("workbook", book)]
    }

    /// The columns take `part` out of `whole`, `free` of it without a join; net and part make the
    /// gross volume.
    fn check(&mut self, whole: f64, (part, free): (f64, f64), tol: f64, name: &str) {
        let net = self.net();
        assert!((whole - net - part).abs() < tol, "{name}: {} taken, not {part}", whole - net);
        let (body, gross, takeoff) = self.ifc();
        assert_eq!(takeoff.is_some(), free > 0.0, "{name}: takeoff volume {takeoff:?}");
        let ifc_net = takeoff.unwrap_or(body);
        assert!((ifc_net - net).abs() < 1e-5, "{name}: IFC takeoff {ifc_net}, model {net}");
        assert!((body - net - free).abs() < tol, "{name}: IFC net {body}, model {net} + {free}");
        assert!((ifc_net + part - gross).abs() < tol, "{name}: net {ifc_net} + {part}, gross {gross}");
        for (to, v) in self.others(name) {
            assert!((v - net).abs() < 1e-5, "{name}: {to} {v}, model {net}");
        }
    }
}

/// Every set of columns in one wall: along, off the axis, volume in the wall.
fn all_sets(bulge: f64, gable: bool, tol: f64, name: &str) {
    let half = WHOLE / 2.0;
    let edge = THICK / 2.0;
    let mut sets: Vec<(&str, Vec<(f64, f64, bool)>, f64)> = vec![];
    for joined in [false, true] {
        let is = |a, b| if joined { a } else { b };
        sets.push((is("joined", "free"), vec![(0.0, 0.0, joined)], WHOLE));
        sets.push((is("joined_edge", "free_edge"), vec![(0.0, edge, joined)], half));
        sets.push((is("two_joined", "two_free"), vec![(0.0, edge, joined), (1.0, 0.0, joined)], WHOLE + half));
    }
    sets.push(("one_of_two", vec![(0.0, 0.0, true), (1.0, 0.0, false)], 2.0 * WHOLE));
    for (set, columns, part) in sets {
        let mut h = house(bulge, gable);
        let whole = h.net();
        let mut free = 0.0;
        for (along, off, joined) in columns {
            h.column(along, off, joined);
            free += if joined { 0.0 } else if off == 0.0 { WHOLE } else { half };
        }
        h.check(whole, (part, free), tol, &format!("{name}_{set}"));
    }
}

#[test]
fn a_plain_wall_loses_its_columns_once() {
    all_sets(0.0, false, 1e-5, "plain");
}

#[test]
fn a_gable_wall_loses_its_columns_once() {
    all_sets(0.0, true, 1e-5, "gable");
}

#[test]
fn an_arc_wall_loses_its_columns_once() {
    // the body of an arc is made of chords
    all_sets(0.3, false, 1e-3, "arc");
    all_sets(0.3, true, 1e-3, "arc_gable");
}

#[test]
fn a_wall_that_cuts_the_column_stays_whole() {
    let mut h = house(0.0, false);
    let whole = h.net();
    let c = h.column(0.0, THICK / 2.0, false);
    h.m.cut_geometry(("wall", h.wall), ("col", c)).unwrap();
    assert!((h.net() - whole).abs() < 1e-5, "{} of {whole}", h.net());
}

#[test]
fn taking_the_join_away_changes_nothing() {
    let mut h = house(0.0, true);
    let c = h.column(0.5, 0.0, true);
    let joined = h.net();
    h.m.unjoin_geometry(("col", c), ("wall", h.wall)).unwrap();
    assert!((h.net() - joined).abs() < 1e-5, "joined {joined}, free {}", h.net());
}

/// A free column takes `part` out, as much as the joined one, whose cut is the solid itself.
fn check_top(h: &mut House, along: f64, part: f64, name: &str) {
    let whole = h.net();
    let c = h.column_to(6.0, along, 0.0, false);
    h.check(whole, (part, part), 1e-5, name);
    let free = h.net();
    h.m.join_geometry(("col", c), ("wall", h.wall)).unwrap();
    assert!((h.net() - free).abs() < 1e-5, "{name}: free {free}, solid {}", h.net());
}

#[test]
fn a_column_is_taken_out_up_to_the_trimmed_top() {
    // the top rises by 2/3 from 3 m to the ridge at 5 m; the column is 6 m high
    check_top(&mut house(0.0, true), -2.0, 0.04 * (3.0 + 2.0 / 3.0), "slope");
    check_top(&mut house(0.0, true), 0.0, 0.04 * (5.0 - 0.05 * 2.0 / 3.0), "ridge");
    let mut low = house(0.0, false);
    low.m.set_wall_top_profile(low.wall, Some(&[(0.0, 2.0), (6.0, 2.0)])).unwrap();
    check_top(&mut low, 0.0, 0.04 * 2.0, "below_drawn_height");
}

#[test]
fn a_column_is_taken_out_from_the_raised_bottom_up() {
    let mut h = house(0.0, false);
    let p = ddc_geom::sketch::ElevationProfile {
        outer: vec![(0.0, 0.5), (2.0, 0.5), (4.0, 0.0), (6.0, 0.0), (6.0, 3.0), (0.0, 3.0)],
        holes: vec![],
    };
    h.m.set_wall_profile(h.wall, Some(&p)).unwrap();
    let whole = h.net();
    h.column_to(6.0, -2.0, 0.0, false);
    h.check(whole, (0.04 * 2.5, 0.04 * 2.5), 1e-5, "raised_bottom");
}

#[test]
fn a_column_in_an_arc_wall_ends_at_its_trimmed_top() {
    let mut h = house(0.3, true);
    let whole = h.net();
    let c = h.column_to(6.0, 0.0, 0.0, false);
    let free = h.net();
    // the ridge falls by less than 7 cm on the width of the column
    assert!(whole - free > 0.04 * 4.93 && whole - free < 0.04 * 5.0, "{}", whole - free);
    h.m.join_geometry(("col", c), ("wall", h.wall)).unwrap();
    assert!((h.net() - free).abs() < 1e-3, "free {free}, solid {}", h.net());
}

#[test]
fn a_column_under_a_lined_roof_ends_where_each_layer_does() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let upper = m.add_level("L2", 3.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Brick", 0.24), layer("Plaster", 0.02)]).unwrap();
    let spec = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let ids = m
        .add_walls(&[
            spec((0.0, 0.0), (10.0, 0.0)),
            spec((10.0, 0.0), (10.0, 8.0)),
            spec((10.0, 8.0), (0.0, 8.0)),
            spec((0.0, 8.0), (0.0, 0.0)),
        ])
        .unwrap();
    let layers = [layer("Tiles", 0.05), layer("Rafters", 0.15), layer("Gypsum board", 0.02)];
    let slab_type = m.add_slab_type("Roof", &layers).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let wall = ids[1];
    // it covers the whole thickness of the wall, 0.4 m of its length
    let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
    let mut h = House { m, wall, level, upper, member_type, mid: (10.0, 2.0), bulge: 0.0 };
    let layers = |h: &House| -> Vec<f64> {
        let mut st = h.m.sql().prepare("SELECT volume FROM wall_qty WHERE wall=?1 ORDER BY pos").unwrap();
        let rows = st.query_map([h.wall], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    let height = |h: &House, column: &str| -> f64 {
        let q = format!("SELECT {column} FROM wall WHERE id=?1");
        let line: String = h.m.sql().query_row(&q, [h.wall], |r| r.get(0)).unwrap();
        ddc_geom::top::height_at(&ddc_model::parse_top_profile(&line).unwrap(), 2.0)
    };
    // the brick is the core and runs higher into the roof than the plaster
    let (brick, plaster) = (height(&h, "top_core"), height(&h, "top_profile"));
    assert!(brick > plaster + 0.01, "{brick} {plaster}");
    let whole = layers(&h);
    h.column_to(8.0, 0.0, 0.0, false);
    let left = layers(&h);
    for (k, part) in [0.4 * 0.24 * brick, 0.4 * 0.02 * plaster].into_iter().enumerate() {
        assert!((whole[k] - left[k] - part).abs() < 1e-6, "layer {k}: {} taken, not {part}", whole[k] - left[k]);
    }
}
