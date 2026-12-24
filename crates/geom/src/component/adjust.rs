// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Makes the plain dimensions of a family adjustable: literals of the solids become named length
//! parameters, and the change is kept only when the shape stays exactly the same.

use super::doc::{mm, FamDoc};
use super::{Built, Kind, Lod};
use std::collections::BTreeSet;

/// One new parameter and the places that will read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub name: String,
    /// Metres.
    pub value: f64,
    /// (solid, clause, argument, expression)
    pub uses: Vec<(String, &'static str, usize, String)>,
}

const MAX_PROPOSALS: usize = 4;
const TOL: f64 = 1e-9;

/// A literal length: `210mm`, `-0.4m` or `0`.
fn literal(s: &str) -> Option<f64> {
    let s = s.trim();
    let (num, k) = match s.strip_suffix("mm") {
        Some(n) => (n, 0.001),
        None => match s.strip_suffix('m') {
            Some(n) => (n, 1.0),
            None => (s, 0.0),
        },
    };
    let v: f64 = num.trim().parse().ok()?; // num-lint: the family language writes numbers invariantly
    (k != 0.0 || v == 0.0).then_some(v * k)
}

/// A place a size is written: axis (0 x, 1 y, 2 z, 3 diameter), size, and its arguments.
struct Seen {
    axis: usize,
    size: f64,
    solid: String,
    args: Vec<(&'static str, usize, &'static str)>,
}

fn seen(doc: &FamDoc) -> Vec<Seen> {
    let mut out = vec![];
    for s in doc.stmts().iter().filter(|s| s.head == "extrude") {
        let arg = |c: &str, i: usize| doc.solid_arg(&s.name, c, i).ok().and_then(|a| literal(&a));
        let mut add = |axis, size: f64, args| out.push(Seen { axis, size, solid: s.name.clone(), args });
        for (axis, lo, hi) in [(0, 0, 2), (1, 1, 3)] {
            let (Some(a), Some(b)) = (arg("rect", lo), arg("rect", hi)) else { continue };
            if b > TOL && (a + b).abs() < TOL {
                add(axis, 2.0 * b, vec![("rect", lo, "-{}/2"), ("rect", hi, "{}/2")]);
            } else if b > TOL && a.abs() < TOL {
                add(axis, b, vec![("rect", hi, "{}")]);
            }
        }
        if let Some(r) = arg("circle", 2).filter(|r| *r > TOL) {
            add(3, 2.0 * r, vec![("circle", 2, "{}/2")]);
        }
        for i in 0..2 {
            if let Some(v) = arg("z", i).filter(|v| *v > TOL) {
                add(2, v, vec![("z", i, "{}")]);
            }
        }
    }
    out
}

fn build(doc: &FamDoc) -> Option<Built> {
    let f = doc.family().ok()?;
    let types = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    super::drag::shape(&f, &types, &[], Lod::Medium).ok()
}

/// What to propose, the overall sizes first. Empty: no size is written as a plain number where a
/// parameter can take its place (nested parts and outlines are left alone).
pub fn propose(doc: &FamDoc) -> Vec<Proposal> {
    let Some(shape) = build(doc) else { return vec![] };
    let extent = shape.bbox[1] - shape.bbox[0];
    let top = shape.bbox[1].z;
    let overall = |axis: usize, size: f64| match axis {
        0 => (size - extent.x).abs() < 1e-6,
        1 => (size - extent.y).abs() < 1e-6,
        2 => (size - top).abs() < 1e-6,
        _ => false,
    };
    // one parameter for one body: equal numbers of two bodies say nothing of one size
    let mut found = seen(doc);
    found.sort_by(|a, b| overall(b.axis, b.size).cmp(&overall(a.axis, a.size)).then(b.size.total_cmp(&a.size)));
    let taken = doc.names();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut out = vec![];
    for x in found.into_iter().take(MAX_PROPOSALS) {
        let part = ["Width", "Depth", "Height", "Diameter"][x.axis];
        // a lower bound raised is not a taller body
        let bottom = x.axis == 2 && x.args.iter().all(|a| a.1 == 0);
        let part = if bottom { "Bottom" } else { part };
        let free = |n: &str| taken.labelled(n).is_none() && doc.find("param", n).is_none() && !used.contains(n);
        // the plain name is the overall size's, and only the first body's
        let base = if !bottom && overall(x.axis, x.size) && free(part) { part.to_string() } else { format!("{}{part}", x.solid) };
        let mut name = base.clone();
        let mut n = 2;
        while !free(&name) {
            name = format!("{base}{n}");
            n += 1;
        }
        used.insert(name.clone());
        let uses = x.args.iter().map(|(c, i, e)| (x.solid.clone(), *c, *i, e.replace("{}", &name))).collect();
        out.push(Proposal { name, value: x.size, uses });
    }
    out
}

fn corners(b: &Built) -> BTreeSet<[i64; 3]> {
    b.mesh.positions.iter().map(|p| [p.x, p.y, p.z].map(|v| (v * 1e7).round() as i64)).collect()
}

/// The text with the proposals applied; `None` when the volume or any corner would move.
pub fn apply(doc: &FamDoc, picks: &[Proposal]) -> Option<String> {
    let before = build(doc)?;
    let mut new = FamDoc::new(doc.text());
    for p in picks {
        new.add_param(&p.name, Kind::Length, false, &mm(p.value)).ok()?;
        for (solid, clause, arg, expr) in &p.uses {
            new.set_solid_arg(solid, clause, *arg, expr).ok()?;
        }
    }
    let after = build(&new)?;
    ((before.volume - after.volume).abs() < 1e-9 && corners(&before) == corners(&after)).then(|| new.text().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = "family Cab\ncategory furniture\nextrude Body rect(-300mm, 0mm, 300mm, 400mm) z(100mm, 800mm)\nextrude Leg rect(-300mm, 0mm, -250mm, 50mm) z(0mm, 100mm)\n";

    #[test]
    fn plain_sizes_become_parameters_and_the_shape_stays() {
        let doc = FamDoc::new(PLAIN);
        let p = propose(&doc);
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert!(["Width", "Depth", "Height"].iter().all(|n| names.contains(n)), "{names:?}");
        let text = apply(&doc, &p).expect("the same shape");
        let new = FamDoc::new(text);
        let (a, b) = (build(&doc).unwrap(), build(&new).unwrap());
        assert!((a.volume - b.volume).abs() < 1e-9 && corners(&a) == corners(&b));
        let f = new.family().unwrap();
        let arrows = super::super::drag::handles(&f, &[], &[]);
        assert!(arrows.iter().any(|h| h.param == "Width"), "{arrows:?}");
    }

    #[test]
    fn equal_sizes_of_two_bodies_stay_two_parameters() {
        let doc = FamDoc::new("family T\ncategory furniture\nextrude Top rect(-300mm, 0mm, 300mm, 400mm) z(700mm, 750mm)\nextrude Shelf rect(-300mm, 0mm, 300mm, 300mm) z(200mm, 220mm)\n");
        let p = propose(&doc);
        assert!(p.iter().all(|p| p.uses.iter().all(|u| u.0 == p.uses[0].0)), "{p:?}");
        let widths: Vec<&Proposal> = p.iter().filter(|p| p.value == 0.6).collect();
        assert_eq!(widths.len(), 2, "{p:?}");
        let new = FamDoc::new(apply(&doc, &p).expect("the same shape"));
        let f = new.family().unwrap();
        let (types, inst) = super::super::drag::changed(&f, &[], &[], &widths[0].name, 0.8);
        let got = super::super::drag::shape(&f, &types, &inst, Lod::Medium).unwrap();
        // one body grew by 200 mm, the other did not
        let grew = if widths[0].uses[0].0 == "Top" { 0.2 * 0.4 * 0.05 } else { 0.2 * 0.3 * 0.02 };
        assert!((got.volume - build(&doc).unwrap().volume - grew).abs() < 1e-9, "{}", got.volume);
    }

    #[test]
    fn a_change_of_shape_is_refused() {
        let doc = FamDoc::new(PLAIN);
        let mut p = propose(&doc);
        p[0].value += 0.05;
        assert_eq!(apply(&doc, &p), None);
    }

    #[test]
    fn outlines_alone_give_nothing_to_propose() {
        let doc = FamDoc::new("family P\ncategory generic\nextrude S poly(0mm,0mm, 100mm,0mm, 0mm,130mm) z(0mm, 0.0mm + 90mm)\n");
        assert!(propose(&doc).is_empty());
    }
}
