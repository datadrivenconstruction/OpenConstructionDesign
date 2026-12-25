// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A column in a wall comes off the net volume of the wall once, joined to it or not, and every
//! export gives the same volume.

use ddc_io::ifc::{export_ifc_with, IfcOptions};
use ddc_model::{ColumnSpec, LayerSpec, MemberShape, Model, WallSpec};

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
    House { m, wall, level, upper, member_type, mid: (3.0, -3.0 * bulge) }
}

impl House {
    /// A column at `along` from the middle of the wall and `off` its axis.
    fn column(&mut self, along: f64, off: f64, joined: bool) -> i64 {
        let spec = ColumnSpec {
            level: self.level,
            top_level: Some(self.upper),
            member_type: self.member_type,
            structural: true,
            at: (self.mid.0 + along, self.mid.1 + off),
            base_offset: 0.0,
            top_offset: 0.0,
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

    /// `NetVolume` and `GrossVolume` of the IFC file.
    fn ifc(&self) -> (f64, f64) {
        let (t, _) = export_ifc_with(&self.m, &IfcOptions::default()).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        // a wall writes its volumes right after its net side area
        let at = lines.iter().position(|l| l.contains("'NetSideArea'")).unwrap();
        let value = |line: &str, name: &str| -> f64 {
            let (_, rest) = line.split_once(&format!("IFCQUANTITYVOLUME('{name}',")).unwrap();
            rest.split(',').nth(2).unwrap().parse().unwrap()
        };
        (value(lines[at + 1], "NetVolume"), value(lines[at + 2], "GrossVolume"))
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

    /// The columns take `part` out of `whole`; net and part make the gross volume.
    fn check(&mut self, whole: f64, part: f64, tol: f64, name: &str) {
        let net = self.net();
        assert!((whole - net - part).abs() < tol, "{name}: {} taken, not {part}", whole - net);
        let (ifc_net, gross) = self.ifc();
        assert!((ifc_net - net).abs() < 1e-5, "{name}: IFC net {ifc_net}, model {net}");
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
        if bulge == 0.0 {
            sets.push((is("joined_edge", "free_edge"), vec![(0.0, edge, joined)], half));
            sets.push((is("two_joined", "two_free"), vec![(0.0, 0.0, joined), (1.0, edge, joined)], WHOLE + half));
        }
    }
    if bulge == 0.0 {
        sets.push(("one_of_two", vec![(0.0, 0.0, true), (1.0, 0.0, false)], 2.0 * WHOLE));
    }
    for (set, columns, part) in sets {
        let mut h = house(bulge, gable);
        let whole = h.net();
        for (along, off, joined) in columns {
            h.column(along, off, joined);
        }
        h.check(whole, part, tol, &format!("{name}_{set}"));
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
