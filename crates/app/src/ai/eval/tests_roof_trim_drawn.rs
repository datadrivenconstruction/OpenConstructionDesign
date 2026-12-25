// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The wall bodies the 3D view draws stay under the roof: no point of a wall stands more than
//! `POKE` above the roof's top surface on the same vertical. The stored top profile alone does not
//! show this: the drawn body is cut from it separately.

use super::tests::editor;
use crate::editor::Editor;
use ddc_geom::roof::Roof;
use ddc_geom::{v2, V2};
use ddc_model::{LayerSpec, OpeningSpec, RoofKind, RoofSpec, Target, WallSpec};

const POKE: f64 = 1e-3;
/// A wall face this close beside a roof edge is judged by that edge.
const BESIDE: f64 = 0.6;
const EAVE: f64 = 3.0;

type Ring = Vec<(f64, f64)>;

fn rect(x: f64, y: f64, l: f64, w: f64) -> Ring {
    vec![(x, y), (x + l, y), (x + l, y + w), (x, y + w)]
}

/// Outlines (each gets its own walls) with the roof kind over each.
fn outlines(name: &str) -> Vec<(Ring, RoofKind)> {
    let foot = |ring: Ring, slopes: Vec<Option<f64>>, mansard| (ring.clone(), RoofKind::Footprint { ring, slopes, mansard });
    let gable = |ring: Ring| foot(ring, vec![Some(35.0), None, Some(35.0), None], None);
    let house = rect(0.0, 0.0, 10.0, 8.0);
    match name {
        "gable" => vec![gable(house)],
        "hip" => vec![foot(house, vec![Some(35.0); 4], None)],
        "shed" => vec![foot(house, vec![Some(15.0), None, None, None], None)],
        "l hip" => {
            let l = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (6.0, 6.0), (6.0, 12.0), (0.0, 12.0)];
            vec![foot(l, vec![Some(35.0); 6], None)]
        }
        "mansard" => vec![foot(house, vec![Some(70.0); 4], Some((1.5, Some(25.0))))],
        "two" => vec![gable(house), gable(rect(12.0, 1.0, 6.0, 5.0))],
        _ => unreachable!("{name}"),
    }
}

#[derive(Clone, Copy)]
struct Case {
    form: &'static str,
    roof_first: bool,
    openings: bool,
    overhang: f64,
    /// Layer thicknesses; one layer is a plain wall.
    layers: &'static [f64],
    height: f64,
}

const LAYERED: &[f64] = &[0.02, 0.25, 0.1, 0.01];
const FORMS: [&str; 6] = ["gable", "hip", "shed", "l hip", "mansard", "two"];

impl std::fmt::Display for Case {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (order, holes) = (if self.roof_first { "roof first" } else { "walls first" }, if self.openings { "openings" } else { "plain" });
        write!(f, "{}, {order}, {holes}, overhang {}, layers {:?}, walls {} m", self.form, self.overhang, self.layers, self.height)
    }
}

/// Walls along `ring`; wall `arc` bows 0.35 m outwards, inside an overhang of 0.6 m.
fn walls(ed: &mut Editor, ring: &Ring, wall_type: i64, height: f64, arc: Option<usize>) -> Vec<i64> {
    let level = ed.level;
    (0..ring.len())
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let spec = WallSpec { a, b, level, base_offset: 0.0, height, wall_type, offset0: None };
            if arc == Some(i) {
                ed.model.add_arc_wall(&spec, 0.7 / (b.0 - a.0).hypot(b.1 - a.1)).unwrap()
            } else {
                ed.model.add_wall(&spec).unwrap()
            }
        })
        .collect()
}

/// The case's model and its walls, outline by outline.
fn build(c: &Case) -> (Editor, Vec<Vec<i64>>) {
    build_bowed(c, None)
}

/// [`build`] with wall `arc` of every outline bowed.
fn build_bowed(c: &Case, arc: Option<usize>) -> (Editor, Vec<Vec<i64>>) {
    let mut ed = editor();
    let layers: Vec<LayerSpec> = c.layers.iter().map(|&thickness| LayerSpec { material: "masonry".into(), thickness }).collect();
    let wall_type = ed.model.add_wall_type("trim case", &layers).unwrap();
    let slab_type: i64 = ed.model.sql().query_row("SELECT id FROM slab_type LIMIT 1", [], |r| r.get(0)).unwrap();
    let level = ed.level;
    let parts = outlines(c.form);
    let roofs = |ed: &mut Editor| {
        for (_, kind) in &parts {
            let spec = RoofSpec { level, slab_type, offset: EAVE, overhang: c.overhang, fascia: 0.0, kind: kind.clone() };
            ed.model.add_roof(&spec).unwrap();
        }
    };
    if c.roof_first {
        roofs(&mut ed);
    }
    let ids: Vec<Vec<i64>> = parts.iter().map(|(ring, _)| walls(&mut ed, ring, wall_type, c.height, arc)).collect();
    if !c.roof_first {
        roofs(&mut ed);
    }
    if c.openings {
        for w in &ids {
            for (wall, along, width, sill, height, kind) in
                [(w[0], 1.0, 1.2, 0.9, 1.2, "window"), (w[0], 3.5, 0.9, 0.0, 2.1, "door"), (w[1], 2.0, 1.2, 0.9, 1.2, "window")]
            {
                ed.model.add_opening(wall, &OpeningSpec { along, width, sill, height, kind: kind.into() }).unwrap();
            }
        }
    }
    (ed, ids)
}

/// Top of the roof over `p`, or at its nearest edge when `p` lies just beside it.
fn roof_top(g: &Roof, p: V2) -> Option<f64> {
    g.top_at(p).or_else(|| {
        let mut best: Option<(f64, f64)> = None;
        for f in g.faces.iter().filter(|f| f.sloped) {
            for (i, a) in f.pts.iter().enumerate() {
                let b = f.pts[(i + 1) % f.pts.len()];
                let (s, d) = (v2(a.x, a.y), v2(b.x - a.x, b.y - a.y));
                let t = ((p - s).dot(d) / d.dot(d).max(1e-30)).clamp(0.0, 1.0);
                let (away, z) = ((s + d * t - p).len(), a.z + (b.z - a.z) * t);
                if away <= BESIDE && best.is_none_or(|x| away < x.0 - 1e-9 || (away < x.0 + 1e-9 && z > x.1)) {
                    best = Some((away, z));
                }
            }
        }
        best.map(|x| x.1)
    })
}

/// The highest drawn wall point above the roof top, m, with the wall and the point.
fn poke(ed: &mut Editor) -> (f64, i64, [f64; 3]) {
    ed.reload().unwrap();
    let ids: Vec<i64> = ed.model.sql().prepare("SELECT id FROM roof").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let roofs: Vec<Roof> = ids.iter().map(|&id| ed.model.roof_geometry(id).unwrap()).collect();
    let mut worst = (f64::NEG_INFINITY, 0, [0.0; 3]);
    let mut seen = std::collections::HashSet::new();
    for m in &ed.scene().meshes {
        let Some(w) = ed.walls.get(m.element as usize) else { continue };
        seen.insert(w.id);
        for t in &m.triangles {
            let q = t.map(|i| m.positions[i as usize].map(f64::from));
            const N: usize = 6;
            for i in 0..=N {
                for j in 0..=N - i {
                    let k = [i, j, N - i - j].map(|x| x as f64 / N as f64);
                    let p: [f64; 3] = std::array::from_fn(|a| k[0] * q[0][a] + k[1] * q[1][a] + k[2] * q[2][a]);
                    // a wall between two roofs is judged by the higher one
                    let top = roofs.iter().filter_map(|g| roof_top(g, v2(p[0], p[1]))).fold(f64::NEG_INFINITY, f64::max);
                    if top.is_finite() && p[2] - top > worst.0 {
                        worst = (p[2] - top, w.id, p);
                    }
                }
            }
        }
    }
    assert_eq!(seen.len(), ed.walls.len(), "every wall has a drawn body");
    worst
}

/// Checks every case before failing, so one run names all the forms that poke through.
fn check(cases: impl IntoIterator<Item = (String, Editor)>) {
    let mut bad = vec![];
    for (what, mut ed) in cases {
        let (up, wall, at) = poke(&mut ed);
        assert!(up.is_finite(), "{what}: no wall point under a roof");
        if up > POKE {
            bad.push(format!("{what}: wall {wall} stands {:.0} mm above the roof at {at:.2?}", up * 1000.0));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn drawn_walls_stay_under_the_roof_in_any_order_with_openings_and_overhang() {
    for form in FORMS {
        let mut cases = vec![];
        for roof_first in [false, true] {
            for openings in [false, true] {
                for overhang in [0.0, 0.6] {
                    let c = Case { form, roof_first, openings, overhang, layers: LAYERED, height: 9.0 };
                    cases.push((c.to_string(), build(&c).0));
                }
            }
        }
        check(cases);
    }
}

#[test]
fn drawn_walls_of_any_build_up_and_at_eave_height_stay_under_the_roof() {
    let mut cases = vec![];
    for form in FORMS {
        let c = Case { form, roof_first: false, openings: false, overhang: 0.6, layers: LAYERED, height: 9.0 };
        cases.push(Case { height: EAVE, ..c });
        cases.push(Case { height: EAVE, roof_first: true, openings: true, ..c });
        cases.push(Case { layers: &[0.2], ..c });
        // across a 70 degree slope a 500 mm wall is wider than the roof covers
        if form != "mansard" {
            cases.push(Case { layers: &[0.5], ..c });
        }
    }
    check(cases.iter().map(|c| (c.to_string(), build(c).0)));
}

#[test]
fn drawn_walls_edited_after_the_roof_stay_under_it() {
    let height = crate::geom_props::rows().into_iter().find(|r| r.kind == "wall" && r.key == "geom.height").expect("wall height row");
    let mut cases = vec![];
    for form in FORMS {
        let c = Case { form, roof_first: false, openings: false, overhang: 0.6, layers: LAYERED, height: EAVE };
        let (mut ed, ids) = build(&c);
        for w in ids.iter().flatten() {
            (height.set)(&mut ed.model, *w, 9.0).unwrap();
        }
        cases.push((format!("{c}, then raised to 9 m"), ed));

        // the first wall steps 1 m into the house and its neighbours shorten with it
        let c = Case { height: 9.0, ..c };
        let (mut ed, ids) = build(&c);
        let (ring, w) = (outlines(form).remove(0).0, &ids[0]);
        let n = ring.len();
        let (a, b) = ((ring[0].0, ring[0].1 + 1.0), (ring[1].0, ring[1].1 + 1.0));
        ed.model.set_wall_axis(w[0], a, b).unwrap();
        ed.model.set_wall_axis(w[1], b, ring[2]).unwrap();
        ed.model.set_wall_axis(w[n - 1], ring[n - 1], a).unwrap();
        cases.push((format!("{c}, then wall 1 moved in"), ed));
    }
    check(cases);
}

/// Moving one wall drags the ends of its neighbours to the new corners: their tops follow too.
#[test]
fn the_neighbours_of_a_wall_moved_under_the_roof_stay_under_it() {
    let mut cases = vec![];
    for form in FORMS {
        let c = Case { form, roof_first: false, openings: false, overhang: 0.6, layers: LAYERED, height: 9.0 };
        let (mut ed, ids) = build(&c);
        ed.model.move_elements(&[Target::Wall(ids[0][0])], (0.0, 1.0)).unwrap();
        cases.push((format!("{c}, then wall 1 moved with its neighbours"), ed));
    }
    check(cases);
}

#[test]
fn drawn_arc_walls_stay_under_the_roof() {
    let c = Case { form: "gable", roof_first: false, openings: false, overhang: 0.6, layers: LAYERED, height: 9.0 };
    let hip = Case { form: "hip", openings: true, ..c };
    check([
        (format!("{c}, gable end bowed"), build_bowed(&c, Some(1)).0),
        (format!("{hip}, long side bowed"), build_bowed(&hip, Some(0)).0),
    ]);
}
