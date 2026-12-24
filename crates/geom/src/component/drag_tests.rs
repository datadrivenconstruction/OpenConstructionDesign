// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

const BOX: &str = "family Box\nparam W length type 600mm\nparam D length type 400mm\nparam H length instance 800mm\nparam Unused length type 5mm\nlimit W 300mm 900mm\nextrude B rect(-W/2, 0, W/2, D) z(0, H)\n";

fn family(t: &str) -> Arc<Family> {
    Arc::new(Family::parse(t).unwrap())
}

#[test]
fn a_signed_offset_is_not_pushed_above_zero() {
    let f = Family::parse("family O\ncategory generic\nparam Offset length type -50mm\nextrude B rect(Offset, 0mm, 100mm, 100mm) z(0mm, 100mm)\n").unwrap();
    assert_eq!(settle(&f, "Offset", -0.07), (-0.07, None));
}

#[test]
fn arrows_go_to_the_parameters_that_move_a_side() {
    let h = handles(&family(BOX), &[], &[]);
    let got: Vec<_> = h.iter().map(|x| (x.param.as_str(), x.axis, x.speed)).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    // centred on x: the held face moves half as fast as the width grows
    assert!(got[0].0 == "W" && got[0].1 == 0 && (got[0].2 - 0.5).abs() < 1e-9, "{got:?}");
    assert!(got[1].0 == "D" && got[1].1 == 1 && (got[1].2 - 1.0).abs() < 1e-9, "{got:?}");
    assert!(got[2].0 == "H" && got[2].1 == 2 && (got[2].2 - 1.0).abs() < 1e-9, "{got:?}");
    assert!((h[0].moving.x - 0.3).abs() < 1e-9 && (h[0].fixed.x + 0.3).abs() < 1e-9, "{h:?}");
}

#[test]
fn a_parameter_at_its_upper_limit_still_has_an_arrow() {
    let h = handles(&family(BOX), &[("W".into(), Value::Num(0.9))], &[]);
    assert!(h.iter().any(|x| x.param == "W" && (x.speed - 0.5).abs() < 1e-9), "{h:?}");
}

#[test]
fn values_snap_and_stop_at_the_limit() {
    let f = family(BOX);
    assert!((snap(0.6234, step_of(false)) - 0.62).abs() < 1e-12);
    assert!((snap(0.6234, step_of(true)) - 0.6223).abs() < 1e-12);
    assert_eq!(settle(&f, "W", 1.2), (0.9, Some(Stop { bound: 0.9, upper: true })));
    assert_eq!(settle(&f, "W", 0.1), (0.3, Some(Stop { bound: 0.3, upper: false })));
    assert_eq!(settle(&f, "W", 0.5), (0.5, None));
    assert_eq!(settle(&f, "D", -1.0), (0.001, None));
}

#[test]
fn only_the_newest_value_is_built() {
    let f = family(BOX);
    let job = |w: f64| Job { family: f.clone(), types: vec![("W".into(), Value::Num(w))], inst: vec![], lod: Lod::Coarse };
    let mut live = Live::default();
    live.ask(job(0.4));
    live.ask(job(0.5));
    live.ask(job(0.7));
    let mut got = vec![];
    let from = Instant::now();
    while live.busy() && from.elapsed() < Duration::from_secs(20) {
        if let Some(d) = live.poll() {
            got.push(d.built.unwrap().bbox[1].x);
        }
        std::thread::yield_now();
    }
    assert_eq!(got.len(), 1, "{got:?}");
    assert!((got[0] - 0.35).abs() < 1e-9, "{got:?}");
}

#[test]
fn a_value_that_does_not_build_is_said() {
    let e = shape(&family(BOX), &[("W".into(), Value::Num(2.0))], &[], Lod::Coarse).unwrap_err();
    assert!(e.contains("out of range"), "{e}");
}

#[test]
fn a_running_rebuild_gives_way_only_while_the_picture_is_fresh() {
    assert!(gives_way(Duration::from_millis(20)));
    assert!(!gives_way(Duration::from_millis(400)));
}

/// Times of one family rebuild after one changed value, per stage: `perf.yml` input `family`.
#[test]
#[ignore = "timing, run by perf.yml"]
fn family_rebuild_time() {
    use std::hint::black_box;
    const FAMILIES: [(&str, &str); 13] = [
        ("endplate", include_str!("endplate_new.ddcf")),
        ("endplate_old", include_str!("endplate_old.ddcf")),
        ("toilet", include_str!("toilet_new.ddcf")),
        ("golden", include_str!("ddcf_golden.ddcf")),
        ("answer_1", include_str!("repair_data/answer_1.ddcf")),
        ("answer_2", include_str!("repair_data/answer_2.ddcf")),
        ("answer_3", include_str!("repair_data/answer_3.ddcf")),
        ("answer_4", include_str!("repair_data/answer_4.ddcf")),
        ("answer_5", include_str!("repair_data/answer_5.ddcf")),
        ("answer_6", include_str!("repair_data/answer_6.ddcf")),
        ("answer_7", include_str!("repair_data/answer_7.ddcf")),
        ("answer_8", include_str!("repair_data/answer_8.ddcf")),
        ("answer_9", include_str!("repair_data/answer_9.ddcf")),
    ];
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    // parts.ddcf holds many families: each built-in part is timed on its own
    for (name, text) in super::super::parts::sources().into_iter().chain(FAMILIES) {
        let Some((f, _)) = super::super::repair::sound(text) else {
            println!("FAMDRAG {name} unreadable");
            continue;
        };
        let tv = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
        let at = Instant::now();
        let h = handles(&f, &tv, &[]);
        let arrows = ms(at);
        // one step of the drag: a value not built before; without an arrow, the same values
        let (t, i) = match h.first() {
            Some(h) => changed(&f, &tv, &[], &h.param, h.value + 0.02),
            None => (tv.clone(), vec![]),
        };
        let at = Instant::now();
        black_box(Family::parse(text).ok());
        let parse = ms(at);
        let at = Instant::now();
        let Ok(r) = f.resolve(&t, &i) else {
            println!("FAMDRAG {name} does not resolve");
            continue;
        };
        let resolve = ms(at);
        let at = Instant::now();
        black_box(f.build_check(&r, Lod::Medium).ok());
        let bodies = ms(at);
        let made = super::super::booleans_made();
        let at = Instant::now();
        let shown = f.build_lenient_shown(&r, Lod::Medium).map(|x| x.0);
        let cut = ms(at);
        let made = super::super::booleans_made() - made;
        let at = Instant::now();
        black_box(f.build_lenient_shown(&r, Lod::Medium).ok());
        let again = ms(at);
        let Ok(shown) = shown else {
            println!("FAMDRAG {name} does not build");
            continue;
        };
        let at = Instant::now();
        let corners: Vec<[f32; 3]> = shown.mesh.triangles.iter().flatten().map(|&k| shown.mesh.positions[k as usize]).map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect();
        let upload = ms(at);
        black_box(corners);
        println!(
            "FAMDRAG {name} handles={} tris={} parse={parse:.2} resolve={resolve:.2} bodies={bodies:.2} shown={cut:.2} booleans={made} memo_hit={again:.2} corners={upload:.2} arrows={arrows:.1} step_before={:.2} step_after={:.2}",
            h.len(),
            shown.mesh.triangles.len(),
            // the editor before: the text parsed and built three times over; a drag step now: one build
            3.0 * (parse + resolve) + bodies + 2.0 * again + cut,
            resolve + cut,
        );
    }
}
