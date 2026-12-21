// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layout variants on the sample briefs: plans that really differ, every one gated, metrics
//! that agree with a recount done another way, deterministic, and a storey mix that holds.

use ddc_gen::project::layout_variants::{build_on_core, build_strategy, compare, core, mix_brief, layout_variants, metrics, mix, plan_iou, shafts, strategies, Metrics, Strategy};
use ddc_gen::project::typology_names;
use ddc_gen::project::{build_project, check_project, parse_spec, GProject, RoomKind};
use serde_json::{json, Value as J};

const SAMPLES: [&str; 4] = ["office", "hotel", "school", "apartment_block"];

/// A sample brief, held to three storeys so each strategy builds in seconds.
fn sample(name: &str) -> J {
    let path = format!("{}/tests/data/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let mut v: J = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let floors = v["floors"].as_u64().unwrap_or(3).min(3);
    v["floors"] = floors.into();
    v
}

fn inside(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

/// Area by counting 0.1 m cells: (slab minus holes, circulation rooms, all rooms).
fn raster(p: &GProject) -> (f64, f64, f64) {
    let h = 0.1;
    let (mut slab, mut circ, mut all) = (0usize, 0usize, 0usize);
    for st in &p.storeys {
        let s = &st.layout.slab;
        let (x0, x1) = s.iter().fold((f64::MAX, f64::MIN), |m, q| (m.0.min(q.0), m.1.max(q.0)));
        let (y0, y1) = s.iter().fold((f64::MAX, f64::MIN), |m, q| (m.0.min(q.1), m.1.max(q.1)));
        let mut y = y0 + h / 2.0;
        while y < y1 {
            let mut x = x0 + h / 2.0;
            while x < x1 {
                let q = (x, y);
                if inside(q, s) && !st.layout.slab_holes.iter().any(|o| inside(q, o)) {
                    slab += 1;
                }
                if let Some(r) = st.layout.rooms.iter().zip(&st.rooms).find(|(g, _)| inside(q, &g.polygon)).map(|x| x.1) {
                    all += 1;
                    if r.kind.circulation() || r.kind == RoomKind::Stair || r.kind == RoomKind::Lift {
                        circ += 1;
                    }
                }
                x += h;
            }
            y += h;
        }
    }
    let c = h * h;
    (slab as f64 * c, circ as f64 * c, all as f64 * c)
}

#[test]
fn every_sample_gives_three_gated_plans_that_really_differ() {
    let mut short = vec![];
    for name in SAMPLES {
        let v = layout_variants(&sample(name), 3, 0.8, &[]).unwrap();
        if v.chosen.len() < 3 {
            short.push(format!("{name}: {} chosen, refused {:?}", v.chosen.len(), v.refused));
        }
        for (i, a) in v.chosen.iter().enumerate() {
            let gates = check_project(&a.spec, &a.project);
            assert!(gates.passed(), "{name} {}: {:?}", a.strategy.id, gates.failures);
            // applying the variant's brief rebuilds the very same plan
            let again = build_project(&parse_spec(&a.brief).unwrap()).unwrap();
            assert_eq!(plan_iou(&again, &a.project), 1.0, "{name} {}", a.strategy.id);
            for b in &v.chosen[i + 1..] {
                let iou = plan_iou(&a.project, &b.project);
                assert!(iou < 0.8, "{name}: {} vs {} overlap {iou}", a.strategy.id, b.strategy.id);
            }
        }
        assert!(v.chosen[0].strategy.rules.is_empty(), "{name}: the brief as given comes first");
    }
    assert!(short.is_empty(), "{short:#?}");
}

#[test]
fn the_same_brief_gives_the_same_variants() {
    let b = sample("office");
    let ids = |v: &ddc_gen::project::layout_variants::LayoutVariants| -> Vec<(String, String)> {
        v.chosen.iter().map(|x| (x.strategy.id.clone(), format!("{:?}", x.metrics))).collect()
    };
    assert_eq!(ids(&layout_variants(&b, 3, 0.8, &[]).unwrap()), ids(&layout_variants(&b, 3, 0.8, &[]).unwrap()));
}

#[test]
fn metrics_agree_with_a_cell_count() {
    for name in SAMPLES {
        let s = parse_spec(&sample(name)).unwrap();
        let p = build_project(&s).unwrap();
        let m = metrics(&s, &p);
        let (gfa, circ, all) = raster(&p);
        assert!((m.gfa - gfa).abs() / gfa < 0.02, "{name}: gfa {} vs cells {gfa}", m.gfa);
        assert!((m.circulation - circ / all).abs() < 0.02, "{name}: circulation {} vs cells {}", m.circulation, circ / all);
        assert!(m.net_gross > 0.3 && m.net_gross < 1.0, "{name}: {}", m.net_gross);
        assert!(m.facade > 0.0 && m.daylight_mean > 0.0 && m.mep_route > 0.0, "{name}: {m:?}");
        assert!((0.0..=1.0).contains(&m.grid_regularity), "{name}: {m:?}");
        // the facade axis runs inside the slab edge, never past it
        let edge: f64 = p
            .storeys
            .iter()
            .map(|st| {
                let ring = |r: &[(f64, f64)]| (0..r.len()).map(|i| {
                    let (a, b) = (r[i], r[(i + 1) % r.len()]);
                    (b.0 - a.0).hypot(b.1 - a.1)
                }).sum::<f64>();
                ring(st.layout.slab.as_slice()) + st.layout.slab_holes.iter().map(|h| ring(h.as_slice())).sum::<f64>()
            })
            .sum();
        assert!(m.facade <= edge + 1e-6 && m.facade > 0.5 * edge, "{name}: facade {} slab edge {edge}", m.facade);
    }
}

#[test]
fn units_count_every_apartment_once() {
    let s = parse_spec(&sample("apartment_block")).unwrap();
    let p = build_project(&s).unwrap();
    let m = metrics(&s, &p);
    let n: u32 = m.units.values().sum();
    assert!(n > 0, "{m:?}");
    assert_eq!(n, p.apartments, "{:?}", m.units);
}

#[test]
fn a_storey_mix_keeps_the_rest_or_names_why_not() {
    let mut done = vec![];
    let mut why = vec![];
    for name in SAMPLES {
        let v = sample(name);
        let s = parse_spec(&v).unwrap();
        let fp = build_project(&s).ok().map(|p| p.footprint);
        let built: Vec<_> = strategies(&v, &s, &[], fp).iter().filter_map(|x| build_strategy(&v, x).ok()).collect();
        'pairs: for a in &built {
            for b in &built {
                if a.strategy == b.strategy || a.project.storeys.get(1) == b.project.storeys.get(1) {
                    continue;
                }
                let x = match mix(a, b, 1) {
                    Ok(x) => x,
                    Err(e) => {
                        why.push(format!("{name} {}+{}: {e}", a.strategy.id, b.strategy.id));
                        continue;
                    }
                };
                assert_eq!(x.project.storeys[1], b.project.storeys[1]);
                assert_eq!(x.project.storeys[0], a.project.storeys[0]);
                assert!(check_project(&a.spec, &x.project).passed());
                assert!(plan_iou(&x.project, &a.project) < 1.0 && plan_iou(&x.project, &b.project) < 1.0);
                done.push(format!("{name}: {}", x.strategy.id));
                break 'pairs;
            }
        }
        // a storey of another slab is refused with the reason
        let other = sample(if name == "school" { "hotel" } else { "school" });
        let o = build_strategy(&other, &strategies(&other, &parse_spec(&other).unwrap(), &[], None)[0]).unwrap();
        let e = mix(&built[0], &o, 0).unwrap_err();
        assert!(["slab", "core", "level"].iter().any(|r| e.contains(r)), "{e}");
    }
    // on the samples every strategy that keeps the slab also keeps the plan, so a swap is
    // refused for the slab; a swap that does happen is checked above
    assert!(done.is_empty() || why.iter().all(|w| ["slab", "core", "shaft", "level", "board", "gates"].iter().any(|r| w.contains(r))), "{why:#?}");
    println!("mixed: {done:?}");
}

#[test]
fn the_table_marks_the_best_of_each_metric() {
    let v = layout_variants(&sample("hotel"), 3, 0.8, &[]).unwrap();
    let j = compare(&v);
    let rows = j["variants"].as_array().unwrap();
    assert_eq!(rows.len(), v.chosen.len());
    for (key, best) in j["best"].as_object().unwrap() {
        let Some(k) = best.as_u64() else { continue };
        let up = Metrics::higher_is_better(key).unwrap();
        let x = rows[k as usize - 1]["metrics"][key].as_f64().unwrap();
        for r in rows {
            let y = r["metrics"][key].as_f64().unwrap();
            assert!(if up { x >= y } else { x <= y }, "{key}: {x} vs {y}");
        }
    }
    assert_eq!(j["plan_iou"].as_array().unwrap().len(), rows.len() * (rows.len() - 1) / 2);
}

/// Two unit mixes of one tower built freely may move the core; a swap is then refused for it.
#[test]
fn a_storey_of_another_unit_mix_is_refused_when_its_core_moves() {
    let v = json!({"typology": "residential_tower", "floors": 3});
    let s = parse_spec(&v).unwrap();
    let all = strategies(&v, &s, &[], None);
    let pick = |id: &str| -> Strategy { all.iter().find(|x| x.id == id).cloned().unwrap_or_else(|| panic!("no {id}: {all:?}")) };
    let a = build_strategy(&v, &pick("small_units")).unwrap();
    let b = build_strategy(&v, &pick("family_units")).unwrap();
    assert_ne!(a.metrics.units, b.metrics.units);
    if core(&a.project.storeys[1]) != core(&b.project.storeys[1]) {
        assert!(mix(&a, &b, 1).unwrap_err().contains("core"));
    }
}

/// Two unit mixes of one tower, the second laid out round the first one's core: storey 1 of
/// the other mix moves in, the cores, lifts and every shaft stack, the gates pass, and the mix's
/// brief builds the mixed project again.
#[test]
fn a_storey_of_another_unit_mix_moves_in_over_the_kept_cores() {
    let v = json!({"typology": "residential_tower", "floors": 3});
    let s = parse_spec(&v).unwrap();
    let all = strategies(&v, &s, &[], None);
    let pick = |id: &str| -> Strategy { all.iter().find(|x| x.id == id).cloned().unwrap_or_else(|| panic!("no {id}: {all:?}")) };
    let a = build_strategy(&v, &pick("small_units")).unwrap();
    let b = build_on_core(&v, &pick("family_units"), &a).unwrap();
    assert_ne!(a.metrics.units, b.metrics.units, "the mixes differ");
    for (x, y) in a.project.storeys.iter().zip(&b.project.storeys) {
        assert_eq!(format!("{:.2?}", core(x)), format!("{:.2?}", core(y)), "the core stays");
    }
    let x = mix(&a, &b, 1).unwrap();
    assert_eq!(x.project.storeys[1], b.project.storeys[1]);
    assert_eq!(x.project.storeys[0], a.project.storeys[0]);
    assert_eq!(x.project.storeys[2], a.project.storeys[2]);
    assert!(check_project(&a.spec, &x.project).passed());
    for st in &x.project.storeys[1..] {
        assert_eq!(format!("{:.2?}", core(st)), format!("{:.2?}", core(&x.project.storeys[0])));
        assert_eq!(format!("{:.2?}", shafts(st)), format!("{:.2?}", shafts(&x.project.storeys[0])));
    }
    let on = |p: &GProject, k: usize| p.hvac.ducts.iter().filter(|d| d.storey == k).count();
    assert_eq!(on(&x.project, 1), on(&b.project, 1));
    assert_eq!(on(&x.project, 0), on(&a.project, 0));
    assert_ne!(x.metrics.units, a.metrics.units);
    let again = build_project(&parse_spec(&mix_brief(&a, &b, 1).unwrap()).unwrap()).unwrap();
    assert_eq!(plan_iou(&again, &x.project), 1.0, "the mix's brief builds the mix");
}

/// A storey with its own room program, laid out round the core of the project built without
/// it, moves in: that storey and its services are the other's, the rest stay, the core and every
/// shaft stack through.
#[test]
fn a_storey_of_another_program_moves_in_and_the_core_and_risers_stack() {
    // a fixed plate: the program of one storey must not change the slab
    let base = json!({"typology": "office", "floors": 3, "footprint": {"width": 60.0, "depth": 15.0}});
    let mut other = base.clone();
    other["storey_rooms"] = json!({"1": [{"kind": "meeting", "area": 40, "count": 3}, {"kind": "office", "area": 16, "count": 6}]});
    let plain = Strategy { id: "as_briefed".into(), rules: vec![] };
    let a = build_strategy(&base, &plain).unwrap();
    let b = build_on_core(&other, &plain, &a).unwrap();
    assert_ne!(a.project.storeys[1], b.project.storeys[1], "the storey program changes the storey");
    let x = mix(&a, &b, 1).unwrap();
    assert_eq!(x.project.storeys[1], b.project.storeys[1]);
    assert_eq!(x.project.storeys[0], a.project.storeys[0]);
    assert_eq!(x.project.storeys[2], a.project.storeys[2]);
    assert!(check_project(&a.spec, &x.project).passed());
    for st in &x.project.storeys[1..] {
        assert_eq!(format!("{:.2?}", core(st)), format!("{:.2?}", core(&x.project.storeys[0])));
        assert_eq!(format!("{:.2?}", shafts(st)), format!("{:.2?}", shafts(&x.project.storeys[0])));
    }
    // services of storey 1 are b's, of the others a's
    let on = |p: &GProject, k: usize| p.hvac.ducts.iter().filter(|d| d.storey == k).count();
    assert_eq!(on(&x.project, 1), on(&b.project, 1));
    assert_eq!(on(&x.project, 0), on(&a.project, 0));
    assert!(x.metrics.net != a.metrics.net || x.metrics.circulation != a.metrics.circulation, "{:?}", x.metrics);
    assert!(plan_iou(&x.project, &a.project) < 1.0 && plan_iou(&x.project, &b.project) < 1.0);
}

/// Another program round a fixed core gets its air through the vent shafts that stand: no storey
/// has one more, and every riser of the new layout runs inside one of them.
#[test]
fn another_program_is_ventilated_through_the_kept_vent_shafts() {
    let base = json!({"typology": "office", "floors": 3, "footprint": {"width": 60.0, "depth": 15.0}});
    let mut other = base.clone();
    other["storey_rooms"] = json!({"1": [{"kind": "meeting", "area": 40, "count": 3}, {"kind": "office", "area": 16, "count": 6}]});
    let plain = Strategy { id: "as_briefed".into(), rules: vec![] };
    let a = build_strategy(&base, &plain).unwrap();
    let b = build_on_core(&other, &plain, &a).unwrap();
    let boxes = |p: &GProject, k: usize| -> Vec<[f64; 4]> {
        let of = |r: &Vec<(f64, f64)>| r.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)]);
        p.storeys[k].layout.shafts.iter().filter(|s| s.kind == ddc_gen::ShaftKind::Duct).map(|s| of(&s.ring)).collect()
    };
    let kept = boxes(&a.project, 0);
    assert!(!kept.is_empty(), "the base is ventilated");
    for k in 0..3 {
        assert_eq!(boxes(&b.project, k), kept, "floor {k}");
    }
    let risers: Vec<_> = b
        .project
        .hvac
        .ducts
        .iter()
        .filter(|d| d.storey < 3)
        .flat_map(|d| d.points.windows(2).map(|w| (w[0], w[1])))
        .filter(|(p, q)| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6 && (p.2 - q.2).abs() > 1.0)
        .collect();
    assert!(!risers.is_empty(), "the new layout is ventilated");
    for (p, _) in &risers {
        assert!(kept.iter().any(|r| p.0 > r[0] && p.0 < r[2] && p.1 > r[1] && p.1 < r[3]), "a riser at {p:?} stands outside {kept:?}");
    }
}

fn rnd(st: &mut u64) -> u64 {
    *st = st.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *st;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A program drawn from a fixed seed: any typology, storeys, and for a typology without
/// apartments a list of rooms of any asked kind.
fn random_brief(st: &mut u64) -> J {
    let names = typology_names();
    let t = names[(rnd(st) % names.len() as u64) as usize].to_string();
    let mut v = json!({"typology": t, "floors": 1 + rnd(st) % 3});
    let kinds = ["office", "meeting", "storage", "classroom", "staff", "kitchen", "wc", "lab", "dining", "retail"];
    if !matches!(t.as_str(), "apartment_section" | "house") && rnd(st) % 2 == 0 {
        let n = 2 + rnd(st) % 4;
        let rooms: Vec<J> = (0..n)
            .map(|_| json!({"kind": kinds[(rnd(st) % kinds.len() as u64) as usize], "area": 10 + rnd(st) % 30, "count": 1 + rnd(st) % 3}))
            .collect();
        v["rooms"] = J::Array(rooms);
    }
    v
}

#[test]
fn random_programs_give_distinct_gated_variants() {
    let mut st = 20_261_220u64;
    let (mut built, mut multi, mut skipped) = (0, 0, vec![]);
    for _ in 0..20 {
        let b = random_brief(&mut st);
        let Ok(s) = parse_spec(&b) else { skipped.push(b); continue };
        // a program the generator itself cannot build and gate is not a variant question
        if !build_project(&s).is_ok_and(|p| check_project(&s, &p).passed()) {
            skipped.push(b);
            continue;
        }
        built += 1;
        let v = layout_variants(&b, 3, 0.8, &[]).unwrap();
        assert!(!v.chosen.is_empty(), "{b}");
        if v.chosen.len() >= 2 {
            multi += 1;
        }
        for (i, a) in v.chosen.iter().enumerate() {
            assert!(check_project(&a.spec, &a.project).passed(), "{b} {}", a.strategy.id);
            let (gfa, circ, all) = raster(&a.project);
            assert!((a.metrics.gfa - gfa).abs() / gfa < 0.02, "{b} {}: gfa {} vs {gfa}", a.strategy.id, a.metrics.gfa);
            assert!((a.metrics.circulation - circ / all).abs() < 0.02, "{b} {}", a.strategy.id);
            for c in &v.chosen[i + 1..] {
                assert!(plan_iou(&a.project, &c.project) < 0.8, "{b}: {} vs {}", a.strategy.id, c.strategy.id);
            }
        }
    }
    assert!(built >= 8, "only {built} of 20 random programs build: {skipped:#?}");
    assert!(multi * 4 >= built * 3, "{multi} of {built} programs gave more than one variant");
}

/// Twenty random programs from a fixed seed, each a storey with its own rooms laid out round
/// the core of the project built without them: it builds with every stair and lift where the
/// base has them, every shaft stacking and the gates (egress among them) passing, or it is
/// refused with a reason that names the fixed core.
#[test]
fn random_programs_build_round_a_fixed_core_or_say_why() {
    let mut st = 20_261_221u64;
    let plain = Strategy { id: "as_briefed".into(), rules: vec![] };
    let kinds = ["office", "meeting", "storage", "classroom", "staff", "kitchen", "wc", "lab", "dining", "retail"];
    let (mut built, mut refused) = (0, vec![]);
    for _ in 0..400 {
        if built + refused.len() == 20 {
            break;
        }
        let mut v = random_brief(&mut st);
        v["floors"] = (2 + rnd(&mut st) % 2).into();
        let Ok(a) = build_strategy(&v, &plain) else { continue };
        if a.metrics.units.values().any(|n| *n > 0) {
            continue;
        }
        let n = 2 + rnd(&mut st) % 3;
        let rooms: Vec<J> = (0..n)
            .map(|_| json!({"kind": kinds[(rnd(&mut st) % kinds.len() as u64) as usize], "area": 10 + rnd(&mut st) % 30, "count": 1 + rnd(&mut st) % 3}))
            .collect();
        let mut other = v.clone();
        other["storey_rooms"] = json!({"1": rooms});
        match build_on_core(&other, &plain, &a) {
            Ok(b) => {
                for (x, y) in a.project.storeys.iter().zip(&b.project.storeys) {
                    assert_eq!(format!("{:.2?}", core(x)), format!("{:.2?}", core(y)), "{other}");
                }
                for s in &b.project.storeys[1..] {
                    assert_eq!(format!("{:.2?}", shafts(s)), format!("{:.2?}", shafts(&b.project.storeys[0])), "{other}");
                }
                let g = check_project(&b.spec, &b.project);
                assert!(g.passed(), "{other}: {:?}", g.failures);
                built += 1;
            }
            Err(e) => {
                assert!(e.contains("fixed core"), "{other}: {e}");
                refused.push(e);
            }
        }
    }
    assert_eq!(built + refused.len(), 20, "twenty programs drawn");
    assert!(built >= 10, "{built} built, refused: {refused:?}");
}

/// The mix's brief stays a brief: a later change of it (a higher floor) reaches
/// the storey taken from the other layout too, and a storey named twice is refused.
#[test]
fn a_mixed_brief_can_still_be_edited() {
    let base = json!({"typology": "office", "floors": 3, "footprint": {"width": 60.0, "depth": 15.0}});
    let mut other = base.clone();
    other["storey_rooms"] = json!({"1": [{"kind": "meeting", "area": 40, "count": 3}, {"kind": "office", "area": 16, "count": 6}]});
    let plain = Strategy { id: "as_briefed".into(), rules: vec![] };
    let a = build_strategy(&base, &plain).unwrap();
    let b = build_on_core(&other, &plain, &a).unwrap();
    let mut brief = mix_brief(&a, &b, 1).unwrap();
    let mixed = build_project(&parse_spec(&brief).unwrap()).unwrap();
    assert_eq!(mixed.storeys[1], b.project.storeys[1]);
    brief["floor_height"] = json!(3.9);
    let s = parse_spec(&brief).unwrap();
    let p = build_project(&s).unwrap();
    assert!(p.storeys.iter().all(|x| (x.height - 3.9).abs() < 1e-9), "every storey is higher");
    let meeting = |p: &GProject, k: usize| p.storeys[k].rooms.iter().filter(|r| r.kind == RoomKind::Meeting && r.asked == Some(40.0)).count();
    assert_eq!(meeting(&p, 1), 3, "the storey keeps its own program");
    assert!(check_project(&s, &p).passed());
    let twice = brief["storeys_from"][0].clone();
    brief["storeys_from"].as_array_mut().unwrap().push(twice);
    assert!(parse_spec(&brief).unwrap_err().to_string().contains("storeys_from[1]"));
}
