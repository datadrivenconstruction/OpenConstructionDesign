// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls that run through each other leave with bodies that share no space: evaluated from the
//! file, each has the volume of its quantities.

use super::Rd;
use crate::ifc::reader::StepFile;
use crate::ifc::{export_ifc_with, validate_ifc, IfcOptions, IfcSchema};
use ddc_geom::csg::Body;
use ddc_geom::mesh::Mesh;
use ddc_geom::{v3, Tol};
use ddc_model::{LayerSpec, Model, WallSpec};

fn refs(s: &str) -> Vec<u32> {
    s.split('#').skip(1).filter_map(|x| x.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
}

struct File<'a> {
    t: &'a str,
    rd: Rd<'a>,
}

impl File<'_> {
    /// Entity name and arguments.
    fn line(&self, id: u32) -> (&str, &str) {
        let l = self.t.lines().find(|x| x.starts_with(&format!("#{id}="))).unwrap();
        l.split_once('=').unwrap().1.split_once('(').unwrap()
    }

    fn body(&mut self, id: u32) -> Body {
        let (kind, args) = self.line(id);
        let ids = refs(args);
        if kind == "IFCCSGSOLID" {
            return self.body(ids[0]);
        }
        let half = |s: &Self, i: u32| s.line(i).0 == "IFCHALFSPACESOLID";
        if kind == "IFCBOOLEANRESULT" && !half(self, ids[1]) {
            let cut = args.contains(".DIFFERENCE.");
            let (a, b) = (self.body(ids[0]), self.body(ids[1]));
            return if cut { a.subtract(&b, Tol::default()) } else { a.intersect(&b, Tol::default()) };
        }
        let mut approx = vec![];
        let m = self.rd.item_mesh(id, 0, &mut approx).unwrap();
        assert!(approx.is_empty(), "{approx:?}");
        let mesh = Mesh {
            positions: m.p.iter().map(|p| v3(p[0], p[1], p[2])).collect(),
            face_of: vec![0; m.t.len()],
            triangles: m.t,
        };
        Body::from_mesh(&mesh, 0)
    }
}

/// Volumes of the wall bodies in the file, by wall in the order written.
fn volumes(t: &str) -> Vec<f64> {
    let f = StepFile::parse(t.as_bytes()).unwrap();
    let rd = Rd { f: &f, scale: 1.0, angle: 1.0, frames: Default::default(), maps: Default::default(), fine: Default::default() };
    let mut file = File { t, rd };
    let walls: Vec<Vec<u32>> = t.lines().filter(|l| l.contains("=IFCWALL(")).map(|l| refs(l.split_once('=').unwrap().1)).collect();
    walls
        .into_iter()
        .map(|w| {
            let shape = w.into_iter().find(|&i| file.line(i).0 == "IFCPRODUCTDEFINITIONSHAPE").unwrap();
            let reps = refs(file.line(shape).1);
            let body = reps.into_iter().find(|&i| file.line(i).1.contains("'Body'")).unwrap();
            // the context first, then the items
            let items = refs(file.line(body).1)[1..].to_vec();
            items.into_iter().map(|i| file.body(i).volume()).sum()
        })
        .collect()
}

struct Case {
    m: Model,
    walls: Vec<i64>,
}

/// Walls (a, b, base, height, top profile, bulge) of a two-layer type.
type W = ((f64, f64), (f64, f64), f64, f64, Vec<(f64, f64)>, f64);

fn case(walls: &[W]) -> Case {
    ranked(walls, 1)
}

/// The same with the priority of the plaster; the brick has 1.
fn ranked(walls: &[W], plaster: u8) -> Case {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.5).unwrap();
    let layer = |n: &str, t| LayerSpec { material: n.into(), thickness: t };
    let wall_type = m.add_wall_type("W", &[layer("Plaster", 0.05), layer("Brick", 0.15)]).unwrap();
    m.set_wall_layer_flags(wall_type, 1, true, Some(1)).unwrap();
    if plaster != 1 {
        m.set_wall_layer_flags(wall_type, 0, false, Some(plaster)).unwrap();
    }
    let ids = walls
        .iter()
        .map(|w| {
            let spec = WallSpec { a: w.0, b: w.1, level, base_offset: w.2, height: w.3, wall_type, offset0: None };
            let id = m.add_wall(&spec).unwrap();
            if w.5 != 0.0 {
                m.set_wall_bulge(id, w.5).unwrap();
            }
            if !w.4.is_empty() {
                m.set_wall_top_profile(id, Some(&w.4)).unwrap();
            }
            id
        })
        .collect();
    Case { m, walls: ids }
}

/// The file bodies agree with the quantities, and those lost `shared` by crossing.
fn agree(name: &str, walls: &[W], shared: f64, tol: f64) {
    agree_in(name, case(walls), walls, shared, tol);
}

fn agree_in(name: &str, c: Case, walls: &[W], shared: f64, tol: f64) {
    let t = export_ifc_with(&c.m, &IfcOptions::default()).unwrap().0;
    let rep = validate_ifc(t.as_bytes());
    assert!(rep.is_clean(), "{name}: {}", rep.brief(12));
    let qty = |m: &Model, w: i64| -> f64 {
        m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap()
    };
    let got = volumes(&t);
    assert_eq!(got.len(), c.walls.len(), "{name}");
    let mut lost = 0.0;
    for ((g, &w), one) in got.iter().zip(&c.walls).zip(walls) {
        let q = qty(&c.m, w);
        let alone = case(std::slice::from_ref(one));
        let g1 = volumes(&export_ifc_with(&alone.m, &IfcOptions::default()).unwrap().0)[0];
        // a curved wall leaves in chords, with or without a crossing: compare what each lost
        let round = g1 - qty(&alone.m, alone.walls[0]);
        assert!(one.5 != 0.0 || round.abs() < tol, "{name}: wall {w} alone is off by {round}");
        assert!((g - q - round).abs() < tol, "{name}: wall {w} is {g} in the file, {q} in the quantities, alone off by {round}");
        lost += g1 - g;
    }
    assert!((lost - shared).abs() < 2.0 * tol, "{name}: {lost} lost, {shared} shared");
}

#[test]
fn crossing_walls_leave_with_bodies_that_share_no_space() {
    let run = |h: f64| ((0.0, 0.0), (8.0, 0.0), 0.0, h, vec![], 0.0);
    let across = |z: f64, h: f64| ((4.0, -5.0), (4.0, 5.0), z, h, vec![], 0.0);
    agree("cross", &[run(3.0), across(0.0, 3.0)], 0.12, 1e-6);
    agree("lower", &[run(3.0), across(0.0, 2.0)], 0.08, 1e-6);
    agree("raised", &[run(3.0), across(1.0, 1.0)], 0.04, 1e-6);
    // the square between the two slopes: the lower one is 3.5 - 0.1 |y|
    let a = ((0.0, 0.0), (8.0, 0.0), 0.0, 3.0, vec![(0.0, 3.0), (8.0, 5.0)], 0.0);
    let b = ((4.0, -5.0), (4.0, 5.0), 0.0, 3.0, vec![(0.0, 3.0), (5.0, 3.5), (10.0, 3.0)], 0.0);
    agree("slopes", &[a, b], 0.04 * (3.5 - 0.1 * 0.05), 1e-5);
}

#[test]
fn a_curved_wall_leaves_without_the_space_of_the_one_it_crosses() {
    let across = ((4.0, -5.0), (4.0, 5.0), 0.0, 3.0, vec![], 0.0);
    let arc = ((0.0, 0.0), (8.0, 0.0), 0.0, 3.0, vec![], 0.2);
    agree("arc", &[across, arc], 0.12, 5e-3);
}

/// Over a lower wall the taller one loses its plaster for part of its height and keeps its brick
/// whole: one body of cut and whole layers, valid in every schema.
#[test]
fn a_wall_cut_in_one_layer_only_is_valid_in_every_schema() {
    let walls =
        [((0.0, 0.0), (8.0, 0.0), 0.0, 3.0, vec![], 0.0), ((4.0, -5.0), (4.0, 5.0), 0.0, 2.0, vec![], 0.0)];
    let c = ranked(&walls, 4);
    for schema in [IfcSchema::Ifc2x3, IfcSchema::Ifc4, IfcSchema::Ifc4x3] {
        let t = export_ifc_with(&c.m, &IfcOptions { schema, ..Default::default() }).unwrap().0;
        assert!(t.contains("=IFCCSGSOLID("), "{schema:?}: a whole layer beside a cut one");
        let rep = validate_ifc(t.as_bytes());
        assert!(rep.is_clean(), "{schema:?}: {}", rep.brief(12));
    }
    agree_in("one layer", c, &walls, 0.08, 1e-6);
}
