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
use ddc_model::{LayerSpec, Model, OpeningSpec, WallSpec};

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

    /// An opening of a straight wall in the frame of the wall: its box moved to its place.
    fn hole(&mut self, opening: u32) -> Body {
        let ids = refs(self.line(opening).1);
        let named = |s: &Self, ids: &[u32], kind: &str| ids.iter().copied().find(|&i| s.line(i).0 == kind).unwrap();
        let place = named(self, &ids, "IFCLOCALPLACEMENT");
        let axis = named(self, &refs(self.line(place).1), "IFCAXIS2PLACEMENT3D");
        let point = named(self, &refs(self.line(axis).1), "IFCCARTESIANPOINT");
        let at = self.line(point).1.trim_matches(|c| "(); \r".contains(c));
        let at: Vec<f64> = at.split(',').map(|x| x.trim().parse().unwrap()).collect();
        let shape = named(self, &ids, "IFCPRODUCTDEFINITIONSHAPE");
        let rep = refs(self.line(shape).1)[0];
        let solid = *refs(self.line(rep).1).last().unwrap();
        let mut approx = vec![];
        let m = self.rd.item_mesh(solid, 0, &mut approx).unwrap();
        let positions = m.p.iter().map(|p| v3(p[0] + at[0], p[1] + at[1], p[2] + at[2])).collect();
        Body::from_mesh(&Mesh { positions, face_of: vec![0; m.t.len()], triangles: m.t }, 0)
    }
}

/// Volumes of the wall bodies in the file, by wall in the order written.
fn volumes(t: &str) -> Vec<f64> {
    let f = StepFile::parse(t.as_bytes()).unwrap();
    let rd = Rd { f: &f, scale: 1.0, angle: 1.0, frames: Default::default(), maps: Default::default(), fine: Default::default() };
    let mut file = File { t, rd };
    let of = |kind: &str| -> Vec<(u32, Vec<u32>)> {
        let lines = t.lines().filter(|l| l.contains(kind));
        lines.map(|l| l.split_once('=').unwrap()).map(|(id, l)| (refs(id)[0], refs(l))).collect()
    };
    let voids: Vec<(u32, u32)> = of("=IFCRELVOIDSELEMENT(").iter().map(|v| (v.1[v.1.len() - 2], v.1[v.1.len() - 1])).collect();
    of("=IFCWALL(")
        .into_iter()
        .map(|(wall, w)| {
            let shape = w.into_iter().find(|&i| file.line(i).0 == "IFCPRODUCTDEFINITIONSHAPE").unwrap();
            let reps = refs(file.line(shape).1);
            let body = reps.into_iter().find(|&i| file.line(i).1.contains("'Body'")).unwrap();
            // the context first, then the items
            let items = refs(file.line(body).1)[1..].to_vec();
            let holes: Vec<Body> = voids.iter().filter(|v| v.0 == wall).map(|v| file.hole(v.1)).collect();
            let left = |b: Body| holes.iter().fold(b, |b, h| b.subtract(h, Tol::default())).volume();
            items.into_iter().map(|i| left(file.body(i))).sum()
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

/// Three walls from one point, a door that starts there in each of them in turn.
#[test]
fn the_piece_between_three_walls_leaves_with_its_wall_and_without_the_door() {
    let sloped = |z: f64| vec![(0.0, z), (4.0, 3.4), (4.3, 3.4)];
    let mut wrong = vec![];
    let (c30, s30) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let wide = [(5.0, 0.0), (-3.0, 3.0), (-3.0, -3.0)];
    // 30 degrees between neighbours, and one such gap opposite a third wall
    let sharp = [(5.0, 0.0), (5.0 * c30, 5.0 * s30), (5.0 * s30, 5.0 * c30)];
    let one_sharp = [(5.0, 0.0), (5.0 * c30, 5.0 * s30), (-5.0, 0.0)];
    let cases = [("wide", wide), ("sharp", sharp), ("one sharp", one_sharp)];
    for (name, ends, tops) in cases.into_iter().flat_map(|(n, e)| [(n, e, false), (n, e, true)]) {
        let walls: Vec<W> = ends
            .into_iter()
            .enumerate()
            .map(|(k, e)| ((0.0, 0.0), e, 0.0, 3.0, if tops { sloped(2.6 + 0.1 * k as f64) } else { vec![] }, 0.0))
            .collect();
        for door in [None, Some(0), Some(1), Some(2)] {
            let mut c = case(&walls);
            if let Some(d) = door {
                let o = OpeningSpec { along: 0.0, width: 0.9, sill: 0.0, height: 2.1, kind: "void".into() };
                c.m.add_opening(c.walls[d], &o).unwrap();
            }
            let t = export_ifc_with(&c.m, &IfcOptions::default()).unwrap().0;
            let rep = validate_ifc(t.as_bytes());
            assert!(rep.is_clean(), "{}", rep.brief(12));
            for (g, &w) in volumes(&t).iter().zip(&c.walls) {
                let q: f64 =
                    c.m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap();
                if (g - q).abs() > 1e-5 {
                    wrong.push(format!("{name}, tops {tops}, door {door:?}: wall {w} is {g} in the file, {q} in the quantities"));
                }
            }
            let mut back = Model::open(":memory:").unwrap();
            crate::ifc::import_ifc(&mut back, t.as_bytes()).unwrap();
            let read = |m: &Model| -> Vec<(f64, f64)> {
                let mut st = m.sql().prepare("SELECT along,width FROM opening").unwrap();
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                rows.collect::<Result<_, _>>().unwrap()
            };
            for (i, o) in read(&c.m).iter().zip(read(&back)) {
                assert!((i.0 - o.0).abs() < 1e-6 && (i.1 - o.1).abs() < 1e-6, "{name}: door {i:?} comes back as {o:?}");
            }
            assert_eq!(read(&back).len(), door.iter().count(), "{name}: doors read back");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Two walls of 20 cm, 4 m along their axes and 3 m high, mitred at a corner, a hole of 0.9 x
/// 2.1 m in the first. From the node its 10 x 10 cm corner crosses the mitre: a triangle of
/// 0.005 m2 stands in the neighbour. From the inner face of the neighbour nothing does.
#[test]
fn a_door_past_a_corner_opens_the_neighbour_too_and_one_that_ends_there_does_not() {
    for (along, first, second) in [(0.0, 2.4 - 0.175 * 2.1, 2.4 - 0.005 * 2.1), (0.1, 2.4 - 0.18 * 2.1, 2.4)] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let mut wall = |b: (f64, f64)| {
            let spec = WallSpec { a: (0.0, 0.0), b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            m.add_wall(&spec).unwrap()
        };
        let ids = [wall((4.0, 0.0)), wall((0.0, 4.0))];
        let hole = OpeningSpec { along, width: 0.9, sill: 0.0, height: 2.1, kind: "void".into() };
        m.add_opening(ids[0], &hole).unwrap();
        let file = volumes(&export_ifc_with(&m, &IfcOptions::default()).unwrap().0);
        for ((id, got), want) in ids.into_iter().zip(file).zip([first, second]) {
            let q: f64 = m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [id], |r| r.get(0)).unwrap();
            assert!((q - want).abs() < 1e-6, "from {along}: wall {id} counts {q}, by hand {want}");
            assert!((got - want).abs() < 1e-5, "from {along}: wall {id} is {got} in the file, by hand {want}");
        }
    }
}

/// A stored lean is ignored under a top drawn by hand: such walls are still cut past a joint.
#[test]
fn a_door_cuts_walls_whose_stored_lean_a_drawn_top_overrides() {
    let (c30, s30) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let ends = [(5.0, 0.0), (5.0 * c30, 5.0 * s30), (5.0 * s30, 5.0 * c30)];
    let walls: Vec<W> = ends.into_iter().map(|e| ((0.0, 0.0), e, 0.0, 3.0, vec![], 0.0)).collect();
    let mut c = case(&walls);
    for &w in &c.walls {
        c.m.set_wall_lean(w, ddc_model::Lean::new(7f64.to_radians(), 1.0)).unwrap();
        c.m.set_wall_top_profile(w, Some(&[(0.0, 2.6), (4.0, 3.4)])).unwrap();
    }
    let o = OpeningSpec { along: 0.0, width: 0.9, sill: 0.0, height: 2.1, kind: "void".into() };
    c.m.add_opening(c.walls[0], &o).unwrap();
    let t = export_ifc_with(&c.m, &IfcOptions::default()).unwrap().0;
    for (g, &w) in volumes(&t).iter().zip(&c.walls) {
        let q: f64 = c.m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap();
        assert!((g - q).abs() <= 1e-5, "wall {w} is {g} in the file, {q} in the quantities");
    }
}
