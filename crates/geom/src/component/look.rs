// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How a built family looks: facets that follow the size of a round body, and a triangle budget
//! per level of detail.

use super::{Category, Lod};

/// Segments per turn for a round body of `radius` m, from the level's `base` count.
///
/// Ordinary sizes (15 mm to 0.5 m) keep the base count. Small bodies (bolts, pins) need fewer
/// facets to look round; large ones (tanks, columns, domes) need more, but only from medium
/// level up, so the coarse picture stays cheap. Always a multiple of 4 (quarter turns stay
/// exact), at least 8, at most twice the base and 128.
pub fn scale_segments(base: usize, radius: f64) -> usize {
    let k = if radius <= 0.0 || !radius.is_finite() {
        1.0
    } else if radius <= 0.015 {
        0.5
    } else if radius <= 0.04 {
        0.75
    } else if radius <= 0.5 || base < 32 {
        1.0
    } else if radius <= 1.5 {
        1.5
    } else {
        2.0
    };
    if k == 1.0 {
        return base;
    }
    let n = ((base as f64 * k / 4.0).ceil() as usize * 4).clamp(8, 128);
    n.min(base * 2)
}

/// Farthest a facet of a level may stay off the round body it stands for, m, once the family is
/// over its triangle cap: at 0.5 and 2 mm a round part still looks round, and small parts need a
/// third of the facets.
pub fn view_sag(lod: Lod) -> Option<f64> {
    match lod {
        Lod::Coarse => None,
        Lod::Medium => Some(0.002),
        Lod::Fine => Some(0.0005),
    }
}

/// Fewest segments per turn that keep a round body of `radius` within `sag`: a multiple of 4, at
/// least the 12 of the coarse level.
pub fn sag_segments(radius: f64, sag: f64) -> usize {
    if !(radius.is_finite() && radius > sag) {
        return 12;
    }
    let n = (std::f64::consts::PI / (1.0 - sag / radius).acos()).ceil() as usize;
    (n.div_ceil(4) * 4).max(12)
}

/// `scale_segments`, or the fewer that keep within `sag`.
pub fn facets(base: usize, radius: f64, sag: Option<f64>) -> usize {
    let n = scale_segments(base, radius);
    sag.map_or(n, |s| n.min(sag_segments(radius, s)))
}

/// Most triangles a family may show at a level. One over the cap first drops the facets its round
/// bodies do not need (`view_sag`); still over it, it is drawn at the next coarser level, so one
/// detailed object never stalls a model.
pub fn tri_cap(lod: Lod) -> usize {
    match lod {
        Lod::Coarse => 6_000,
        Lod::Medium => 30_000,
        Lod::Fine => 100_000,
    }
}

/// Words of a part name: split at non-letters and at a capital after a small letter.
fn name_words(name: &str) -> Vec<String> {
    let (mut out, mut cur, mut prev_lower) = (vec![], String::new(), false);
    for c in name.chars() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Material a part is given when the definition names none: by what its name says it is.
/// Names are the library's own (`Steel`, `Rubber`, `Glass`, `Plastic`, `Timber`, ...), so the
/// part shows its look in every view and the schedules read it.
pub fn role_material(part: &str) -> Option<&'static str> {
    const ROLES: [(&str, &[&str]); 8] = [
        ("Rubber", &["gasket", "seal", "oring", "hose", "tyre", "tire", "grommet", "bumper", "boot", "bellows"]),
        ("Glass", &["glass", "pane", "lens", "glazing", "sightglass"]),
        ("Aluminium", &["tap", "spout", "faucet", "mixer", "trap", "siphon", "escutcheon", "chrome", "sash"]),
        ("Ceramic Tile", &["bowl", "basin", "cistern", "urinal", "sink", "porcelain", "ceramic"]),
        ("Light Panel", &["lamp", "bulb", "led", "emitter", "luminaire"]),
        (
            "Timber",
            &["wood", "timber", "plank", "batten", "shelf", "worktop", "tabletop", "board", "drawer", "carcass", "skirting"],
        ),
        ("Plastic", &["knob", "button", "lid", "bezel", "cover", "diffuser", "trim", "label", "key", "switch", "grip"]),
        (
            "Steel",
            &[
                "bolt", "nut", "screw", "washer", "rivet", "stud", "pin", "shaft", "axle", "spindle", "stem", "flange",
                "pipe", "tube", "rod", "bar", "bracket", "spring", "hinge", "blade", "fin", "impeller", "rebar",
                "stirrup", "anchor", "duct", "casing", "wheel",
            ],
        ),
    ];
    let words = name_words(part);
    ROLES
        .iter()
        .find(|(_, list)| {
            words.iter().any(|w| list.contains(&w.as_str()) || w.strip_suffix('s').is_some_and(|x| list.contains(&x)))
        })
        .map(|(m, _)| *m)
}

/// What the parts of a family of this category are made of when their names say nothing.
/// Structural members and stairs stay unset: concrete, steel and timber are all common there.
pub fn category_material(c: Category) -> Option<&'static str> {
    Some(match c {
        Category::Furniture | Category::Casework | Category::Door => "Timber",
        Category::Lighting | Category::Electrical => "Plastic",
        Category::Window => "Aluminium",
        Category::AirTerminal
        | Category::PipeFitting
        | Category::DuctFitting
        | Category::Equipment => "Steel",
        _ => return None,
    })
}

/// The material a form gets when none is given: its role, else its family's category.
pub fn default_material(part: &str, category: Category) -> Option<&'static str> {
    role_material(part).or_else(|| category_material(category))
}

/// Mean and worst angle in degrees between neighbouring triangles that belong to one smooth
/// surface: edges that turn by 60 degrees or more are real corners and left out.
pub fn facet_angles(pos: &[crate::math::V3], tris: &[[u32; 3]]) -> (f64, f64) {
    use std::collections::HashMap;
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| pos[i as usize]);
        (b - a).cross(c - a).normalized()
    };
    let mut seen: HashMap<(u32, u32), usize> = HashMap::new();
    let (mut sum, mut worst, mut n) = (0.0f64, 0.0f64, 0usize);
    for (k, t) in tris.iter().enumerate() {
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            let key = (a.min(b), a.max(b));
            match seen.get(&key) {
                None => {
                    seen.insert(key, k);
                }
                Some(&j) => {
                    let c = normal(t).dot(normal(&tris[j])).clamp(-1.0, 1.0);
                    let deg = c.acos().to_degrees();
                    if deg < 60.0 {
                        sum += deg;
                        worst = worst.max(deg);
                        n += 1;
                    }
                }
            }
        }
    }
    (if n == 0 { 0.0 } else { sum / n as f64 }, worst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{Family, Lod};

    fn built(text: &str, lod: Lod) -> crate::component::Built {
        let f = Family::parse(text).unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), lod).unwrap()
    }

    #[test]
    fn segments_follow_the_size_of_the_round_body() {
        for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
            let b = lod.segments();
            assert_eq!(scale_segments(b, 0.1), b, "ordinary size keeps the base");
            let small = scale_segments(b, 0.005);
            assert!(small < b && small >= 8 && small % 4 == 0, "{b}: {small}");
            assert!(scale_segments(b, 0.03) <= b);
        }
        assert_eq!(scale_segments(Lod::Coarse.segments(), 3.0), 12, "coarse never grows");
        let (m, f) = (Lod::Medium.segments(), Lod::Fine.segments());
        assert!(scale_segments(m, 1.0) > m && scale_segments(m, 3.0) == 2 * m);
        assert!(scale_segments(f, 3.0) == 128, "capped");
        assert_eq!(scale_segments(m, 0.0), m);
        assert_eq!(scale_segments(m, f64::NAN), m);
    }

    #[test]
    fn parts_get_a_material_by_role_and_family_by_category() {
        for (name, want) in [
            ("Bolt", "Steel"),
            ("FlangeBolts", "Steel"),
            ("seal_ring", "Rubber"),
            ("Gasket", "Rubber"),
            ("SightGlass", "Glass"),
            ("Glass", "Glass"),
            ("Knob", "Plastic"),
            ("Shelf", "Timber"),
            ("Bowl", "Ceramic Tile"),
            ("Spout", "Aluminium"),
        ] {
            assert_eq!(role_material(name), Some(want), "{name}");
        }
        assert_eq!(role_material("Top"), None);
        assert_eq!(role_material(""), None);
        assert_eq!(role_material("Column"), None, "a column may be concrete");
        assert_eq!(default_material("Frame", Category::Structural), None);
        // a seal wins over the steel it is named after: the first role in the list
        assert_eq!(role_material("PipeSeal"), Some("Rubber"));
        assert_eq!(default_material("Top", Category::Furniture), Some("Timber"));
        assert_eq!(default_material("Bolt", Category::Furniture), Some("Steel"));
        assert_eq!(default_material("Top", Category::Generic), None);
    }

    #[test]
    fn a_big_tank_is_smoother_than_the_base_and_a_pin_is_cheaper() {
        let tank = "family Tank\nrevolve T rect(0, 0, 2m, 3m)\n";
        let pin = "family Pin\nextrude P circle(0, 0, 4mm) z(0, 60mm)\n";
        let t = built(tank, Lod::Medium);
        assert!(t.mesh.triangles.len() > 5 * Lod::Medium.segments(), "{}", t.mesh.triangles.len());
        let (_, worst) = facet_angles(&t.mesh.positions, &t.mesh.triangles);
        assert!(worst <= 360.0 / 64.0 + 0.1, "tank facet {worst} deg");
        let p = built(pin, Lod::Medium);
        let base = built("family Pin\nextrude P circle(0, 0, 0.1m) z(0, 60mm)\n", Lod::Medium);
        assert!(p.mesh.triangles.len() < base.mesh.triangles.len());
    }

    #[test]
    fn curved_sides_stay_smooth_at_medium_and_fine() {
        let pipe = "family Pipe\nrevolve P rect(0.05m, 0, 0.1m, 0.4m)\n";
        for (lod, limit) in [(Lod::Medium, 360.0 / 32.0), (Lod::Fine, 360.0 / 64.0)] {
            let b = built(pipe, lod);
            let (mean, worst) = facet_angles(&b.mesh.positions, &b.mesh.triangles);
            assert!(worst <= limit + 0.1, "{lod:?}: facet turns {worst} deg");
            assert!(mean > 0.0 && mean <= limit, "{lod:?}: {mean}");
        }
    }

    #[test]
    fn detail_costs_triangles_by_level_and_stays_under_the_cap() {
        let body = "family Drum\nrevolve D rect(0, 0, 0.3m, 0.5m)\nextrude Bolt circle(0.25m, 0, 8mm) z(0.5m, 0.52m) polar(12, 0, 0)\n";
        let n = |l| built(body, l).mesh.triangles.len();
        let (c, m, f) = (n(Lod::Coarse), n(Lod::Medium), n(Lod::Fine));
        assert!(c < m && m < f, "{c} {m} {f}");
        for (lod, k) in [(Lod::Coarse, c), (Lod::Medium, m), (Lod::Fine, f)] {
            assert!(k <= tri_cap(lod), "{lod:?}: {k}");
        }
        assert!(tri_cap(Lod::Coarse) < tri_cap(Lod::Medium) && tri_cap(Lod::Medium) < tri_cap(Lod::Fine));
    }

    #[test]
    fn every_generated_family_fits_the_budget_at_every_level() {
        for text in crate::component::gen::catalog() {
            let f = Family::parse(&text).unwrap();
            for k in 0..f.types.len() {
                let r = f.resolve(&f.types[k].values, &[]).unwrap();
                let n = |l| f.build_view(&r, l).unwrap().0.mesh.triangles.len();
                let (c, m, fi) = (n(Lod::Coarse), n(Lod::Medium), n(Lod::Fine));
                for (lod, t) in [(Lod::Coarse, c), (Lod::Medium, m), (Lod::Fine, fi)] {
                    assert!(t <= tri_cap(lod), "{} {:?}: {t}", f.name, lod);
                }
            }
        }
    }

    #[test]
    fn a_family_of_many_small_round_parts_keeps_its_shape_under_the_cap() {
        // 900 pins of 12 mm on a plate with a detail shown at the fine level only
        let text = "family Pins\nextrude Plate rect(0, 0, 1.2m, 1.2m) z(0, 30mm)\nextrude P circle(0.02m, 0.02m, 6mm) z(30mm, 80mm) grid(30, 30, 40mm, 40mm)\nextrude Mark rect(1.1m, 0, 10mm, 10mm) z(30mm, 32mm) show(fine)\nrevolve Ring circle(0.3m, 0.2m, 5mm)\n";
        let f = Family::parse(text).unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        let full = f.build(&r, Lod::Fine).unwrap();
        assert!(full.mesh.triangles.len() > tri_cap(Lod::Fine), "{}", full.mesh.triangles.len());
        let (view, cut) = f.build_view(&r, Lod::Fine).unwrap();
        assert!(!cut && view.mesh.triangles.len() <= tri_cap(Lod::Fine), "{cut} {}", view.mesh.triangles.len());
        let shown = |b: &crate::component::Built| b.parts.iter().map(|p| (p.name.clone(), p.visible)).collect::<Vec<_>>();
        assert_eq!(shown(&view), shown(&full), "every part of the level stays");
        let lost = 1.0 - view.mesh.volume() / full.mesh.volume();
        assert!(lost.abs() < 0.02, "the drawn shape lost {lost}");
    }

    #[test]
    fn segments_for_a_sag_hold_it() {
        for (rad, sag) in [(0.006, 0.0005), (0.05, 0.0005), (0.3, 0.002), (2.0, 0.0005)] {
            let n = sag_segments(rad, sag);
            let off = |n: usize| rad * (1.0 - (std::f64::consts::PI / n as f64).cos());
            assert!(n % 4 == 0 && off(n) <= sag + 1e-12, "{rad}: {n}");
            assert!(n == 12 || off(n - 4) > sag, "{rad}: {n} is more than needed");
        }
        assert_eq!(sag_segments(0.0001, 0.0005), 12);
    }

    #[test]
    fn a_family_over_the_cap_is_drawn_at_the_coarser_level() {
        // 600 round drums are over the fine and the medium cap, so both show the coarse picture
        let heavy = "family Heavy\nextrude P circle(0, 0, 0.3m) z(0, 1m) grid(30, 20, 1m, 1m)\n";
        let f = Family::parse(heavy).unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        let view = |l| {
            let (b, cut) = f.build_view(&r, l).unwrap();
            (b.mesh.triangles.len(), cut)
        };
        let coarse = f.build(&r, Lod::Coarse).unwrap().mesh.triangles.len();
        let (fine, medium) = (view(Lod::Fine), view(Lod::Medium));
        assert!(fine.0 <= tri_cap(Lod::Fine) && medium.0 <= tri_cap(Lod::Medium), "{fine:?} {medium:?}");
        assert_eq!((fine, medium), ((coarse, true), (coarse, true)), "the view falls back to the coarse picture");
        assert!(!view(Lod::Coarse).1, "nothing is coarser than coarse");
        // exports and schedules build the level they ask for
        let (ef, em) = (f.build(&r, Lod::Fine).unwrap(), f.build(&r, Lod::Medium).unwrap());
        assert!(ef.mesh.triangles.len() > tri_cap(Lod::Fine), "{}", ef.mesh.triangles.len());
        assert!(em.mesh.triangles.len() > tri_cap(Lod::Medium), "{}", em.mesh.triangles.len());
        assert!(ef.mesh.triangles.len() > em.mesh.triangles.len() && em.mesh.triangles.len() > coarse);
    }

    #[test]
    fn chamfer_cuts_a_straight_bevel_and_fillet_a_round_one() {
        let plain = built("family P\nextrude A rect(0, 0, 100mm, 100mm) z(0, 20mm)\n", Lod::Medium);
        let cham = built("family P\nextrude A rect(0, 0, 100mm, 100mm) z(0, 20mm) chamfer(4mm)\n", Lod::Medium);
        let fil = built("family P\nextrude A rect(0, 0, 100mm, 100mm) z(0, 20mm) round(4mm)\n", Lod::Medium);
        assert!(cham.mesh.is_watertight() && fil.mesh.is_watertight());
        let v = |b: &crate::component::Built| b.mesh.volume();
        assert!(v(&cham) < v(&plain), "a bevel removes material");
        assert!(v(&fil) < v(&plain));
        // two bevels remove more than the round of the same size does
        assert!(v(&cham) < v(&fil), "{} {}", v(&cham), v(&fil));
        // a chamfer is one ring step per end: cheaper than the round
        assert!(cham.mesh.triangles.len() < fil.mesh.triangles.len());
        // bevel of 4 mm on each end of the top and bottom edges: 4 * 0.5 * 4mm * 4mm * 100mm each end
        let removed = v(&plain) - v(&cham);
        let want = 2.0 * 4.0 * 0.5 * 0.004 * 0.004 * 0.1;
        assert!((removed - want).abs() < want * 0.1, "{removed} vs {want}");
    }

    #[test]
    fn chamfer_is_refused_when_it_does_not_fit() {
        let f = Family::parse("family P\nextrude A rect(0, 0, 100mm, 100mm) z(0, 6mm) chamfer(4mm)\n").unwrap();
        assert!(f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).is_err());
        assert!(Family::parse("family P\nextrude A rect(0, 0, 1m, 1m) z(0, 1m) chamfer(1mm) round(1mm)\n").is_err());
    }

    /// The families of the look shots (`tests/shots/family-look`): smooth, in several materials,
    /// with details that appear at the finer levels only, all inside the budget.
    #[test]
    fn the_showcase_families_are_rich_and_stay_in_budget() {
        let all = [
        include_str!("../../../../tests/shots/family-look/fam/floor_lamp.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/stool.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/kettle.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/vase.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/planter.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/bollard.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/cabinet.ddcf"),
        include_str!("../../../../tests/shots/family-look/fam/bench.ddcf"),
        ];
        for text in all {
            let f = Family::parse(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
            let r = f.resolve(&f.types[0].values, &[]).unwrap();
            let at = |l| f.build(&r, l).unwrap_or_else(|e| panic!("{} {l:?}: {e}", f.name));
            let (c, m, fi) = (at(Lod::Coarse), at(Lod::Medium), at(Lod::Fine));
            let seen = |b: &crate::component::Built| b.parts.iter().filter(|p| p.visible).count();
            assert!(seen(&c) < seen(&fi), "{}: small details only at the fine level", f.name);
            assert!(c.mesh.triangles.len() < fi.mesh.triangles.len(), "{}", f.name);
            for (lod, b) in [(Lod::Coarse, &c), (Lod::Medium, &m), (Lod::Fine, &fi)] {
                assert!(b.mesh.triangles.len() <= tri_cap(lod), "{} {lod:?}", f.name);
            }
            let mut mats: Vec<&str> = fi.parts.iter().filter(|p| p.visible).map(|p| p.material.as_str()).collect();
            assert!(mats.iter().all(|m| !m.is_empty()), "{}: a part without a material", f.name);
            mats.sort();
            mats.dedup();
            assert!(mats.len() >= 2, "{}: one material only: {mats:?}", f.name);
        }
    }
}
