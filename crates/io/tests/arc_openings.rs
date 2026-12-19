// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door in a curved wall stands in one place: the plan symbol, the cut in plan, the
//! component of a family door and the IFC opening and door agree on the chord of its hole.

use std::collections::HashMap;

use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol, V2};
use ddc_io::ifc::{export_ifc, import_ifc};
use ddc_model::{LayerSpec, Model, OpeningSpec, PlanViewSpec, Swing, ViewPrim, WallSpec};

const T: f64 = 0.3;

/// (radius, sweep, along, width): tight and wide, both directions, near an end.
const HOLES: [(f64, f64, f64, f64); 5] = [
    (1.4, 2.4, 1.2, 0.9),
    (1.4, -2.4, 1.2, 0.9),
    (25.0, 0.3, 4.0, 1.4),
    (25.0, -0.3, 4.0, 1.4),
    (5.0, 1.0, 0.05, 0.9),
];

fn wall(r: f64, sweep: f64) -> (Model, i64, i64, ArcAxis) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let ty = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: T }]).unwrap();
    let (a, b) = ((2.0 + r, 1.0), (2.0 + r * sweep.cos(), 1.0 + r * sweep.sin()));
    let s = WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None };
    let bulge = (sweep / 4.0).tan();
    let w = m.add_arc_wall(&s, bulge).unwrap();
    let ax = ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).unwrap();
    (m, lv, w, ax)
}

fn door(along: f64, width: f64) -> OpeningSpec {
    OpeningSpec { along, width, sill: 0.0, height: 2.1, kind: "door".into() }
}

fn near(a: V2, b: V2, eps: f64, what: &str) {
    assert!((a - b).len() < eps, "{what}: {a:?} vs {b:?}");
}

/// Entities of a file: name and top-level arguments by id.
fn entities(t: &str) -> HashMap<u32, (String, Vec<String>)> {
    let mut out = HashMap::new();
    for l in t.lines().filter(|l| l.starts_with('#')) {
        let (Some((id, rest)), Some(end)) = (l[1..].split_once('='), l.rfind(')')) else { continue };
        let Some((name, _)) = rest.split_once('(') else { continue };
        let body = &l[l.find('(').unwrap() + 1..end];
        let (mut depth, mut text, mut args, mut cur) = (0, false, vec![], String::new());
        for c in body.chars() {
            match c {
                '\'' => text = !text,
                '(' if !text => depth += 1,
                ')' if !text => depth -= 1,
                ',' if !text && depth == 0 => {
                    args.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(c);
        }
        args.push(cur);
        out.insert(id.trim().parse().unwrap(), (name.trim().to_string(), args));
    }
    out
}

type File = HashMap<u32, (String, Vec<String>)>;

fn arg(f: &File, id: u32, k: usize) -> Option<u32> {
    f[&id].1[k].strip_prefix('#')?.parse().ok()
}

fn nums(f: &File, id: u32) -> V2 {
    let a = f[&id].1[0].trim_matches(|c| c == '(' || c == ')');
    let v: Vec<f64> = a.split(',').map(|x| x.parse().unwrap()).collect();
    v2(v[0], v[1])
}

/// Origin and x axis in plan of a local placement, through its parents.
fn frame(f: &File, id: u32) -> (V2, V2) {
    let ax = arg(f, id, 1).unwrap();
    let o = nums(f, arg(f, ax, 0).unwrap());
    let x = arg(f, ax, 2).map_or(v2(1.0, 0.0), |d| nums(f, d));
    match arg(f, id, 0) {
        Some(p) => {
            let (po, px) = frame(f, p);
            let py = v2(-px.y, px.x);
            (po + px * o.x + py * o.y, px * x.x + py * x.y)
        }
        None => (o, x),
    }
}

#[test]
fn plan_family_door_and_ifc_stand_on_the_chord_of_the_hole() {
    for (r, sweep, along, width) in HOLES {
        for swing in [(false, false), (true, false), (false, true), (true, true)] {
            for family in [false, true] {
                let (mut m, lv, w, ax) = wall(r, sweep);
                let swing = Swing { side: swing.0, hinge: swing.1 };
                let o = door(along, width);
                let id = match family {
                    true => m.add_opening_typed(w, &o, swing, None).unwrap().0,
                    false => m.add_opening_with(w, &o, swing).unwrap(),
                };
                let mid = along + width / 2.0;
                let (c, d) = (ax.chord_point(mid, width), ax.tangent_at(mid));
                let n = v2(-d.y, d.x);

                // plan: the leaf hangs on a jamb at the wall face, square to the wall
                let v = m.plan_view(&PlanViewSpec { level: lv, cut_height: 1.2, grids: vec![] }).unwrap();
                let side = if swing.side { -1.0 } else { 1.0 };
                let jamb = c + d * (if swing.hinge { 0.5 } else { -0.5 } * width) + n * (side * T / 2.0);
                let leaf = v.prims.iter().find_map(|p| match p {
                    ViewPrim::DoorLeaf { a, b, .. } => Some((v2(a.0, a.1), v2(b.0, b.1))),
                    _ => None,
                });
                if let Some((a, b)) = leaf {
                    near(a, jamb, 1e-9, "hinge");
                    near(b, jamb + n * (side * width), 1e-9, "open leaf");
                } else {
                    assert!(family, "a built-in door has its leaf in plan");
                }
                // plan: no wall in the hole, and its sides are the box's
                let (mut left, mut right) = (f64::NEG_INFINITY, f64::INFINITY);
                for p in &v.prims {
                    let ViewPrim::Cut { ring, .. } = p else { continue };
                    for q in ring {
                        let u = (v2(q.0, q.1) - c).dot(d);
                        assert!(u.abs() > width / 2.0 - 1e-6, "r {r}: wall in the hole at {q:?}");
                        if u < 0.0 { left = left.max(u) } else { right = right.min(u) }
                    }
                }
                assert!((left + width / 2.0).abs() < 1e-6 && (right - width / 2.0).abs() < 1e-6, "{left} {right}");

                if family {
                    let p: (f64, f64, f64) = m
                        .sql()
                        .query_row(
                            "SELECT q.wx, q.wy, q.wrot FROM comp_qty q JOIN opening_comp l ON l.comp=q.comp WHERE l.opening=?1",
                            [id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .unwrap();
                    let off = (v2(p.0, p.1) - c).dot(d);
                    assert!(off.abs() < 1e-9, "family door {off} off along the wall");
                    assert!((v2(p.0, p.1) - c).dot(n).abs() < T, "family door across the wall");
                    assert!(v2(p.2.cos(), p.2.sin()).cross(d).abs() < 1e-9);
                }

                let text = export_ifc(&m).unwrap();
                let f = entities(&text);
                let at = |name: &str| {
                    let id = *f.iter().find(|e| e.1 .0 == name).unwrap().0;
                    frame(&f, arg(&f, id, 5).unwrap())
                };
                let (o, x) = at("IFCOPENINGELEMENT");
                near(o, c, 1e-6, "IFC opening");
                near(x, d, 1e-6, "IFC opening axis");
                let (o, x) = at("IFCDOOR");
                assert!((o - c).dot(d).abs() < 1e-6, "IFC door along the wall");
                assert!(x.cross(d).abs() < 1e-6, "IFC door axis");

                let mut back = Model::open(":memory:").unwrap();
                let rep = import_ifc(&mut back, text.as_bytes()).unwrap();
                assert_eq!(rep.openings, 1, "{:?}", rep.skipped);
                let got: (f64, f64) = back
                    .sql()
                    .query_row("SELECT along, width FROM opening", [], |r| Ok((r.get(0)?, r.get(1)?)))
                    .unwrap();
                assert!((got.0 - along).abs() < 1e-5 && (got.1 - width).abs() < 1e-5, "{got:?}");
            }
        }
    }
}

/// The box of a hole in a curved wall can leave the wall although the opening's length fits.
#[test]
fn a_hole_leaving_a_curved_wall_is_refused_with_its_room() {
    let (mut m, _, w, ax) = wall(1.4, 2.4);
    let margin = m.opening_margin(w, 0.9).unwrap();
    assert!((margin - ax.opening_margin(0.9, -T / 2.0, T / 2.0)).abs() < 1e-12 && margin > 0.02);
    let len = ax.length();
    for (along, width, fits) in [
        (0.0, 0.9, false),
        (margin, 0.9, true),
        (len - 0.9 - margin, 0.9, true),
        (len - 0.9, 0.9, false),
        // wider than the inner face of the wall
        (0.3, 2.6, false),
    ] {
        let o = door(along, width);
        assert_eq!(m.opening_fits(w, &o).is_ok(), fits, "{along} {width}");
        assert_eq!(m.opening_fit_rejection(w, &o).unwrap().is_none(), fits, "{along} {width}");
        assert_eq!(m.add_opening_typed(w, &o, Swing::default(), None).is_ok(), fits, "{along} {width}");
    }
    // a straight wall needs nothing beyond the opening
    let (mut m, _, w, _) = wall(1.4, 2.4);
    m.set_wall_bulge(w, 0.0).unwrap();
    assert_eq!(m.opening_margin(w, 0.9).unwrap(), 0.0);
    assert!(m.opening_fits(w, &door(0.0, 0.9)).is_ok());
}
