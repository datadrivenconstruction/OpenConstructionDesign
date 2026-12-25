// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls 10 m long and 0.2 m thick cut in ways the native wall cannot keep: the report names them.

use super::*;

const N: f64 = 0.2;

impl B {
    fn block(&mut self, x: [f64; 2], y: [f64; 2], z0: f64, depth: f64) -> u32 {
        let p = self.rect([(x[0] + x[1]) / 2.0, (y[0] + y[1]) / 2.0], x[1] - x[0], y[1] - y[0]);
        let at = self.axis3([0.0, 0.0, z0], None, None);
        self.extrude(p, at, depth)
    }
    /// A side view (x, z) extruded across the wall, from y0 towards smaller y.
    fn side(&mut self, view: &[[f64; 2]], y0: f64, depth: f64) -> u32 {
        let mut p: Vec<&[f64]> = view.iter().map(|p| &p[..]).collect();
        p.push(&view[0]);
        let ring = self.polyline(&p);
        let prof = self.add(&format!("IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#{ring})"));
        let at = self.axis3([0.0, y0, 0.0], Some([0.0, -1.0, 0.0]), Some([1.0, 0.0, 0.0]));
        self.extrude(prof, at, depth)
    }
    /// Takes away what lies on the side `n` points to, within `x` when given.
    fn cut(&mut self, body: u32, o: [f64; 3], n: [f64; 3], x: Option<[f64; 2]>) -> u32 {
        let at = self.axis3(o, Some(n), Some(if n[0] == 0.0 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let plane = self.add(&format!("IFCPLANE(#{at})"));
        let half = match x {
            None => self.add(&format!("IFCHALFSPACESOLID(#{plane},.F.)")),
            Some([x0, x1]) => {
                let ring = self.polyline(&[&[x0, -1.0], &[x1, -1.0], &[x1, 1.0], &[x0, 1.0], &[x0, -1.0]]);
                let at = self.axis3([0.0; 3], None, None);
                self.add(&format!("IFCPOLYGONALBOUNDEDHALFSPACE(#{plane},.F.,#{at},#{ring})"))
            }
        };
        self.minus(body, half)
    }
    fn minus(&mut self, body: u32, tool: u32) -> u32 {
        self.add(&format!("IFCBOOLEANRESULT(.DIFFERENCE.,#{body},#{tool})"))
    }
}

fn plain(b: &mut B, h: f64) -> u32 {
    b.block([0.0, 10.0], [-N / 2.0, N / 2.0], 0.0, h)
}

const GABLE: [[f64; 2]; 5] = [[0.0, 0.0], [10.0, 0.0], [10.0, 3.0], [5.0, 5.5], [0.0, 3.0]];

/// Lines of the report on the one wall with this body; `win`: an opening 1.5 x 1.2 m at 2 m.
fn said(win: bool, body: impl Fn(&mut B) -> u32) -> Vec<String> {
    let mut b = B::new();
    let ax = b.polyline(&[&[0.0, 0.0], &[10.0, 0.0]]);
    let axis = b.rep("Axis", "Curve2D", &[ax]);
    let x = body(&mut b);
    let shape = b.rep("Body", "CSG", &[x]);
    let at = b.place([0.0; 3]);
    let wall = b.product("IFCWALL", "north", at, &[axis, shape], ",$,$");
    if win {
        let hole = b.block([2.0, 3.5], [-0.5, 0.5], 0.9, 1.2);
        void_in(&mut b, wall, [0.0; 3], &[hole]);
    }
    let p = plan_of(&b.finish("IFC4"));
    assert_eq!((p.walls.len(), p.openings.len()), (1, win as usize), "{:?}", p.report);
    p.report.warnings.into_iter().filter(|w| w.contains("simplified")).collect()
}

#[test]
fn a_wall_that_loses_its_shape_is_named_in_the_report() {
    type Case = (&'static str, fn(&mut B) -> u32);
    let cases: [Case; 11] = [
        ("two planes, each over its half, low in the middle", |b| {
            let w = plain(b, 6.0);
            let w = b.cut(w, [0.0, 0.0, 5.0], [0.5, 0.0, 1.0], Some([-1.0, 5.0]));
            b.cut(w, [10.0, 0.0, 5.0], [-0.5, 0.0, 1.0], Some([5.0, 11.0]))
        }),
        ("a low part", |b| {
            let w = plain(b, 3.0);
            b.cut(w, [6.0, 0.0, 2.0], [0.0, 0.0, 1.0], Some([6.0, 11.0]))
        }),
        ("a solid notch", |b| {
            let w = plain(b, 3.0);
            let t = b.block([6.0, 11.0], [-1.0, 1.0], 2.0, 2.0);
            b.minus(w, t)
        }),
        ("a gable cut by a solid", |b| {
            let w = plain(b, 6.0);
            let t = b.side(&[[-1.0, 2.5], [5.0, 5.5], [11.0, 2.5], [11.0, 9.0], [-1.0, 9.0]], 1.0, 2.0);
            b.minus(w, t)
        }),
        ("a triangle that ends at zero", |b| {
            let w = plain(b, 3.0);
            b.cut(w, [0.0; 3], [-0.3, 0.0, 1.0], None)
        }),
        ("a shortened end", |b| {
            let w = plain(b, 3.0);
            b.cut(w, [8.0, 0.0, 0.0], [1.0, 0.0, 0.0], None)
        }),
        ("a cut from below", |b| {
            let w = plain(b, 3.0);
            b.cut(w, [0.0; 3], [0.1, 0.0, -1.0], None)
        }),
        ("a side view", |b| b.side(&GABLE, N / 2.0, N)),
        ("a gable of plain faces", |b| {
            let mut pts: Vec<u32> = vec![];
            for y in [-N / 2.0, N / 2.0] {
                pts.extend(GABLE.map(|p| b.point(&[p[0], y, p[1]])));
            }
            let mut loops: Vec<Vec<usize>> = vec![(0..5).collect(), (5..10).rev().collect()];
            loops.extend((0..5).map(|i| vec![(i + 1) % 5, i, i + 5, (i + 1) % 5 + 5]));
            let faces: Vec<String> = loops
                .iter()
                .map(|l| {
                    let l: Vec<String> = l.iter().map(|i| format!("#{}", pts[*i])).collect();
                    let l = b.add(&format!("IFCPOLYLOOP(({}))", l.join(",")));
                    let o = b.add(&format!("IFCFACEOUTERBOUND(#{l},.T.)"));
                    format!("#{}", b.add(&format!("IFCFACE((#{o}))")))
                })
                .collect();
            let shell = b.add(&format!("IFCCLOSEDSHELL(({}))", faces.join(",")));
            b.add(&format!("IFCFACETEDBREP(#{shell})"))
        }),
        ("a top that slopes across, axis on a face", |b| {
            let w = b.block([0.0, 10.0], [0.0, 0.4], 0.0, 3.0);
            b.cut(w, [0.0, 0.0, 2.5], [0.0, -0.7, 1.0], None)
        }),
        ("a body with a window but no opening", |b| {
            let w = plain(b, 3.0);
            let t = b.block([2.0, 3.5], [-1.0, 1.0], 0.9, 1.2);
            b.minus(w, t)
        }),
    ];
    let silent: Vec<&str> = cases
        .iter()
        .filter(|(_, body)| {
            let v = said(false, body);
            !(v.len() == 1 && v[0].contains("north"))
        })
        .map(|c| c.0)
        .collect();
    assert!(silent.is_empty(), "not named: {silent:?}");
}

#[test]
fn a_wall_that_keeps_its_shape_is_not_named() {
    type Case = (&'static str, bool, fn(&mut B) -> u32);
    let cases: [Case; 7] = [
        ("plain", false, |b| plain(b, 3.0)),
        ("an opening", true, |b| plain(b, 3.0)),
        ("an opening cut in the body as well", true, |b| {
            let w = plain(b, 3.0);
            let t = b.block([2.0, 3.5], [-1.0, 1.0], 0.9, 1.2);
            b.minus(w, t)
        }),
        ("a slope", false, |b| {
            let w = plain(b, 6.0);
            b.cut(w, [0.0, 0.0, 3.0], [-0.2, 0.0, 1.0], None)
        }),
        ("a gable of two planes", false, |b| {
            let w = plain(b, 6.0);
            let w = b.cut(w, [0.0, 0.0, 3.0], [-0.5, 0.0, 1.0], Some([-1.0, 5.0]));
            b.cut(w, [10.0, 0.0, 3.0], [0.5, 0.0, 1.0], Some([5.0, 11.0]))
        }),
        ("a mitred end", false, |b| {
            let w = b.block([-0.1, 10.1], [-N / 2.0, N / 2.0], 0.0, 3.0);
            b.cut(w, [10.0, 0.0, 0.0], [1.0, 1.0, 0.0], None)
        }),
        ("ends short of the axis", false, |b| b.block([0.1, 9.9], [-N / 2.0, N / 2.0], 0.0, 3.0)),
    ];
    for (what, win, body) in cases {
        let v = said(win, body);
        assert!(v.is_empty(), "{what}: {v:?}");
    }
}
