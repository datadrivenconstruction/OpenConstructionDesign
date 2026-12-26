// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a section cuts hides the lines behind it, whatever kind of element it is.

use ddc_geom::gsolid::{Form, Frame, Section};
use ddc_geom::member::Shape;
use ddc_geom::{v2, v3};
use ddc_model::{BeamSpec, ColumnSpec, LayerSpec, Model, RoofKind, RoofSpec, SectionSpec, SolidSpec, StairSpec, ViewKind, ViewPrim};

/// Two levels and, 4 m behind the section line y = 0, a row of thin posts over the full height.
fn posts() -> (Model, i64, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let thin = m.add_member_type("post", &Shape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap();
    let ids = (0..24).map(|i| m.add_column(&column(l1, l2, thin, (i as f64 * 0.25 + 0.07, 4.0), 4.0)).unwrap()).collect();
    (m, l1, l2, ids)
}

fn column(level: i64, top: i64, member_type: i64, at: (f64, f64), top_offset: f64) -> ColumnSpec {
    ColumnSpec {
        level,
        top_level: Some(top),
        member_type,
        structural: true,
        at,
        base_offset: 0.0,
        top_offset,
        rotation: 0.0,
        top_at: None,
    }
}

thread_local! {
    static PRINTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn inside(p: (f64, f64), r: &[(f64, f64)]) -> bool {
    let mut c = false;
    for (i, a) in r.iter().enumerate() {
        let b = r[(i + 1) % r.len()];
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) {
            c = !c;
        }
    }
    c
}

/// Samples of the edges of the posts: inside the cut fill of `table`, beside it, in its holes.
fn through(m: &Model, table: &str, posts: &[i64]) -> (usize, usize, usize) {
    let s = SectionSpec { kind: ViewKind::Section, name: "S".into(), a: (-3.0, 0.0), b: (10.0, 0.0), depth: 20.0, far_clip: false, steps: vec![] };
    let v = m.section_view(&s, &[]).unwrap();
    PRINTED.with(|n| n.set(n.get() + 1));
    let nth = PRINTED.with(std::cell::Cell::get);
    for p in &v.prims {
        eprintln!("PRIM {table}{nth} {p:?}");
    }
    let cut: Vec<_> = v
        .prims
        .iter()
        .filter_map(|p| match p {
            ViewPrim::SectionCut { table: t, rings, holes, .. } if *t == table => Some((rings.clone(), holes.clone())),
            _ => None,
        })
        .collect();
    assert!(!cut.is_empty(), "{table} is not cut");
    let (mut hit, mut beside, mut open) = (0, 0, 0);
    for p in &v.prims {
        let ViewPrim::Edge { table: "col", element, a, b, .. } = p else { continue };
        if !posts.contains(element) {
            continue;
        }
        for k in 1..200 {
            let t = k as f64 / 200.0;
            let q = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let far = [(-2e-3, 0.0), (2e-3, 0.0), (0.0, -2e-3), (0.0, 2e-3)];
            let fill = cut.iter().any(|(r, hs)| far.iter().all(|d| inside((q.0 + d.0, q.1 + d.1), r)) && !hs.iter().any(|h| inside(q, h)));
            if fill {
                hit += 1;
            } else if cut.iter().any(|(_, hs)| hs.iter().any(|h| inside(q, h))) {
                open += 1;
            } else {
                beside += 1;
            }
        }
    }
    (hit, beside, open)
}

#[test]
fn a_cut_element_hides_the_lines_behind_it() {
    let mut seen = vec![];
    for table in ["col", "beam", "roof", "stair", "solid", "mesh"] {
        let (mut m, l1, l2, ids) = posts();
        match table {
            "col" => {
                let thick = m.add_member_type("thick", &Shape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
                m.add_column(&column(l1, l2, thick, (2.0, 0.0), 0.0)).unwrap();
            }
            "beam" => {
                let member_type = m.add_member_type("thick", &Shape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
                m.add_beam(&BeamSpec { level: l2, member_type, a: (2.0, -2.0, 0.0), b: (2.0, 2.0, 0.0), ..Default::default() }).unwrap();
            }
            "roof" => {
                let slab_type = m.add_slab_type("R", &[LayerSpec { material: "Concrete".into(), thickness: 0.4 }]).unwrap();
                let ring = vec![(0.5, -2.0), (5.5, -2.0), (5.5, 2.0), (0.5, 2.0)];
                let kind = RoofKind::Footprint { ring, slopes: vec![None, Some(30.0), None, Some(30.0)], mansard: None };
                m.add_roof(&RoofSpec { level: l1, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
            }
            "stair" => {
                m.add_stair(&StairSpec::straight(l1, l2, (1.0, 0.0), 0.0)).unwrap();
            }
            _ => {
                let ring = vec![v2(1.0, -1.0), v2(3.0, -1.0), v2(3.0, 1.0), v2(1.0, 1.0)];
                let form = Form::Extrusion { profile: Section::polygon(ring), start: 0.0, end: 2.0 };
                if table == "solid" {
                    m.add_solid(&SolidSpec {
                        level: l1,
                        name: "s".into(),
                        void: false,
                        material: "Concrete".into(),
                        frame: Frame::default(),
                        form,
                        ifc: None,
                    })
                    .unwrap();
                } else {
                    let p = |i: usize| v3(if i & 1 == 0 { 1.0 } else { 3.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { 0.0 } else { 2.0 });
                    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
                    let triangles = quads.iter().flat_map(|q: &[u32; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
                    m.add_mesh(Some(l1), "Generic", "box", &ddc_geom::mesh::Mesh { positions: (0..8).map(p).collect(), triangles, ..Default::default() }).unwrap();
                }
            }
        }
        let (hit, beside, _) = through(&m, table, &ids);
        assert!(beside > 0, "{table}: no post is seen beside the cut");
        if hit > 0 {
            seen.push(format!("{table}: {hit} samples of the posts behind it"));
        }
    }
    if seen.is_empty() {
        panic!("pictures");
    }
    assert!(seen.is_empty(), "seen through the cut face:\n{}", seen.join("\n"));
}

/// A block with a window through it, also one wound inside out as some programs write it: the
/// posts are seen through the window and nowhere in the solid part.
#[test]
fn an_imported_block_hides_by_its_solid_part_whatever_its_winding() {
    let corner = |k: usize, r: [f64; 4]| [(r[0], r[2]), (r[1], r[2]), (r[1], r[3]), (r[0], r[3])][k];
    let (outer, hole) = ([1.0, 3.0, 0.0, 2.0], [1.6, 2.4, 0.5, 1.5]);
    // 0..4 outer front, 4..8 hole front, 8..12 outer back, 12..16 hole back
    let positions: Vec<_> = (0..16)
        .map(|i| {
            let (x, z) = corner(i % 4, if i % 8 < 4 { outer } else { hole });
            v3(x, if i < 8 { -1.0 } else { 1.0 }, z)
        })
        .collect();
    let mut quads: Vec<[u32; 4]> = vec![];
    for k in 0..4 {
        let n = (k + 1) % 4;
        quads.push([k, n, 4 + n, 4 + k]);
        quads.push([8 + n, 8 + k, 12 + k, 12 + n]);
        quads.push([n, k, 8 + k, 8 + n]);
        quads.push([4 + k, 4 + n, 12 + n, 12 + k]);
    }
    let out: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    let inward = out.iter().map(|t| [t[0], t[2], t[1]]).collect();
    for (name, triangles) in [("outward", out), ("inside out", inward)] {
        let (mut m, l1, _, ids) = posts();
        m.add_mesh(Some(l1), "Generic", "block", &ddc_geom::mesh::Mesh { positions: positions.clone(), triangles, ..Default::default() }).unwrap();
        let (hit, beside, open) = through(&m, "mesh", &ids);
        assert!(beside > 0 && open > 0, "{name}: seen beside {beside}, through the window {open}");
        assert_eq!(hit, 0, "{name}: samples of posts seen through the solid part");
    }
    panic!("pictures");
}
