// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mode shapes block: blob reading, displacement, playback speed.

use super::*;

fn blob(keys: &[&str], periods: &[f64], data: &[f64]) -> Vec<u8> {
    let h = serde_json::json!({ "v": 1, "part": "modes", "rows": keys, "periods": periods,
        "cols": ["ux", "uy", "uz", "rx", "ry", "rz"] })
    .to_string();
    let mut b = b"DDCB".to_vec();
    b.extend_from_slice(&1u32.to_le_bytes());
    b.extend_from_slice(&(h.len() as u32).to_le_bytes());
    b.extend_from_slice(h.as_bytes());
    for v in data {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

fn two_modes() -> Shapes {
    // mode 1: node b sways 2 in X; mode 2: node b moves 1 in Y and 1 in Z
    let d = [0., 0., 0., 0., 0., 0., 2., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 1., 1., 0., 0., 0.];
    let stats = serde_json::json!({ "modal": { "modes": [ { "ratio": [0.8, 0.0, 0.0] } ] } });
    Shapes::parse(7, &blob(&["a", "b"], &[0.5, 0.25], &d), &stats).unwrap()
}

#[test]
fn a_modes_blob_is_read_with_periods_and_mass_ratios() {
    let s = two_modes();
    assert_eq!((s.run, s.count(), s.keys.clone()), (7, 2, vec!["a".to_string(), "b".into()]));
    assert_eq!(s.ratios, vec![[0.8, 0.0, 0.0], [0.0; 3]]);
    assert_eq!(s.peak(0), 2.0);
    assert!((s.peak(1) - 2f64.sqrt()).abs() < 1e-12);
    let good = blob(&["a"], &[1.0], &[0.0; 6]);
    assert!(Shapes::parse(1, &good[..good.len() - 8], &serde_json::Value::Null).is_none(), "short data");
    assert!(Shapes::parse(1, b"XXXX", &serde_json::Value::Null).is_none());
}

#[test]
fn displaced_nodes_follow_the_shape_scaled_to_the_amplitude_and_phase() {
    let s = two_modes();
    let nodes = [[0.0, 0.0, 0.0], [0.0, 0.0, 3.0], [9.0, 9.0, 9.0]];
    let keys: Vec<String> = ["a", "b", "new"].iter().map(|k| k.to_string()).collect();
    let at = displaced(&nodes, &keys, &s, 0, 0.5, 1.0);
    assert_eq!(at, vec![[0.0, 0.0, 0.0], [0.5, 0.0, 3.0], [9.0, 9.0, 9.0]], "peak is the amplitude; unknown node stays");
    assert_eq!(displaced(&nodes, &keys, &s, 0, 0.5, -1.0)[1], [-0.5, 0.0, 3.0]);
    let y = displaced(&nodes, &keys, &s, 1, 2f64.sqrt(), 1.0)[1];
    assert!((y[1] - 1.0).abs() < 1e-12 && (y[2] - 4.0).abs() < 1e-12);
    assert_eq!(displaced(&nodes, &keys, &s, 5, 1.0, 1.0), nodes.to_vec(), "no such mode: still");
}

#[test]
fn the_screenshot_run_reads_back_and_sways_the_top_most() {
    let a = ddc_model::Analytical {
        nodes: vec![ddc_geom::v3(0.0, 0.0, 0.0), ddc_geom::v3(0.0, 0.0, 6.0)],
        node_keys: vec!["n0".into(), "n1".into()],
        ..Default::default()
    };
    let (b, stats) = shot_run(&a);
    let s = Shapes::parse(3, &b, &stats).unwrap();
    assert_eq!((s.count(), s.ratios[1]), (3, [0.0, 0.74, 0.0]));
    let nodes = [[0.0, 0.0, 0.0], [0.0, 0.0, 6.0]];
    assert_eq!(displaced(&nodes, &a.node_keys, &s, 0, 0.3, 1.0), vec![[0.0, 0.0, 0.0], [0.3, 0.0, 6.0]]);
}

#[test]
fn reduced_motion_and_pause_show_the_still_extreme() {
    assert_eq!(phase(0.3, 2.0, true, true), 1.0);
    assert_eq!(phase(0.3, 2.0, false, false), 1.0);
    assert!(phase(0.0, 2.0, true, false).abs() < 1e-12);
    assert!((phase(0.5, 2.0, true, false) - 1.0).abs() < 1e-12);
    assert!((phase(1.5, 2.0, true, false) + 1.0).abs() < 1e-12);
}

#[test]
fn the_real_period_is_slowed_or_sped_by_a_power_of_ten_and_labelled() {
    let (shown, rate) = playback(0.25);
    assert!((shown - 2.5).abs() < 1e-12 && (rate - 0.1).abs() < 1e-15);
    assert_eq!(rate_text(rate, Lang::En), "\u{00d7}0.1");
    assert_eq!(rate_text(rate, Lang::De), "\u{00d7}0,1");
    let (shown, rate) = playback(0.03);
    assert!((shown - 3.0).abs() < 1e-9 && (rate - 0.01).abs() < 1e-15);
    let (shown, rate) = playback(4.0);
    assert!((shown - 4.0).abs() < 1e-12 && rate == 1.0);
    let (shown, rate) = playback(25.0);
    assert!((shown - 2.5).abs() < 1e-12 && rate == 10.0);
    assert_eq!(rate_text(rate, Lang::En), "\u{00d7}10");
    assert_eq!(playback(0.0), (SWING_S, 1.0));
    // One shown swing is one real swing: phase at t on screen = phase at t * rate in reality.
    let (shown, rate) = playback(0.4);
    assert!((phase(0.7, shown, true, false) - (std::f64::consts::TAU * 0.7 * rate / 0.4).sin()).abs() < 1e-12);
}

#[test]
fn a_new_run_opens_on_the_wanted_mode_within_its_modes() {
    assert_eq!(pick_mode(true, 4, None, 6), 0, "a new run starts at its first mode");
    assert_eq!(pick_mode(false, 4, None, 6), 4, "the same run keeps the chosen mode");
    assert_eq!(pick_mode(true, 0, Some(2), 6), 2, "the tool's mode wins over the reset");
    assert_eq!(pick_mode(false, 1, Some(9), 3), 2, "a mode past the run is its last");
    assert_eq!(pick_mode(true, 3, Some(1), 0), 0, "a run without modes");
}

#[test]
fn the_rest_outline_is_faint_and_the_moving_frame_opaque() {
    for dark in [false, true] {
        let p = crate::overlay::pal(dark);
        let [still, moving] = styles(p);
        assert_eq!(moving.color, Color32::from_rgb(p.selection.r(), p.selection.g(), p.selection.b()));
        assert_eq!(moving.color.a(), 255);
        assert!(moving.width > still.width, "the frame that moves is the stronger line");
        let _ = still;
    }
}

fn luma(c: Color32) -> f64 {
    let u = c.to_srgba_unmultiplied();
    (0.2126 * f64::from(u[0]) + 0.7152 * f64::from(u[1]) + 0.0722 * f64::from(u[2])) / 255.0
}

#[test]
fn the_rest_outline_is_dark_on_the_light_theme_and_light_on_the_dark() {
    assert_eq!(STILL_ALPHA, (0.45_f64 * 255.0).round() as u8);
    let [light, _] = styles(crate::overlay::pal(false));
    let [dark, _] = styles(crate::overlay::pal(true));
    for s in [light, dark] {
        assert_eq!(s.color.a(), STILL_ALPHA, "half seen in both themes");
    }
    assert!(luma(light.color) < 0.2, "near black on light paper: {:?}", light.color.to_srgba_unmultiplied());
    assert!(luma(dark.color) > 0.7, "light on dark paper: {:?}", dark.color.to_srgba_unmultiplied());
    // against the paper of its theme the outline is the far end of the scale
    assert!(luma(crate::overlay::pal(false).paper) - luma(light.color) > 0.6);
    assert!(luma(dark.color) - luma(crate::overlay::pal(true).paper) > 0.5);
}

#[test]
fn the_window_says_in_every_language_what_a_modal_run_leaves_out() {
    use ddc_model::RunNote;
    use ddc_ui::i18n::Catalog;
    let note = |key: &'static str, t, names: &[&str]| RunNote { key, t, names: names.iter().map(|s| s.to_string()).collect() };
    let all = [
        note("calc.modal.old_mass", None, &[]),
        note("calc.suspect_lost", Some(12.34), &[]),
        note("calc.suspect_balance", None, &[]),
        note("calc.no_density", None, &["Zz9", "Zz8"]),
        note("calc.modal.mass_basis", Some(12.34), &[]),
    ];
    let en = notes_text(&Catalog::new(Lang::En), &all);
    let files: Vec<String> = all.iter().map(RunNote::english).collect();
    assert_eq!(en, files, "the text of files and of the assistant is the English one");
    for &l in Lang::ALL {
        let got = notes_text(&Catalog::new(l), &all);
        for (g, e) in got.iter().zip(&en) {
            assert!(!g.contains("calc.") && !g.contains('{') && (l.code().starts_with("en") || g != e), "{}: {g}", l.code());
        }
        let n = fmt_num_lang(12.34, 1, l);
        assert!(got[1].contains(&n) && got[4].contains(&n) && got[3].contains("Zz9, Zz8"), "{}", l.code());
    }
}

/// German writes 64,8 t and 0,500 s, English 64.8 t and 0.500 s.
#[test]
fn the_figures_of_the_shapes_take_the_decimal_mark_of_the_language() {
    use ddc_ui::i18n::Catalog;
    let lost = [ddc_model::RunNote { key: "calc.suspect_lost", t: Some(64.8), names: vec![] }];
    for (lang, t, f, x, n) in
        [(Lang::En, "T 0.500", "f 2.00", "X 80.0\u{a0}%", "64.8 t"), (Lang::De, "T 0,500", "f 2,00", "X 80,0\u{a0}%", "64,8 t")]
    {
        let cat = Catalog::new(lang);
        let line = mode_text(&cat, &two_modes(), 0);
        assert!(line.contains(t) && line.contains(f) && line.contains(x), "{line}");
        let note = &notes_text(&cat, &lost)[0];
        assert!(note.contains(n), "{note}");
    }
}

/// The closed list is as wide as its figures; where the window is narrower they stand below it.
#[test]
fn the_list_of_shapes_shows_its_figures_whole() {
    use ddc_ui::i18n::Catalog;
    let cat = Catalog::new(Lang::De);
    let shapes = Some(Arc::new(two_modes()));
    let whole = mode_text(&cat, &two_modes(), 0);
    for width in [700.0, 260.0] {
        let p = crate::layout_contract::probe("t.shapes", |c| {
            let th = ddc_ui::theme::of(c);
            let size = egui::vec2(width + 40.0, 300.0);
            crate::ui_kit::Dialog::new("t.shapes", "T", crate::ui_kit::DialogSize::Wide).size(size).min_size(egui::vec2(200.0, 100.0)).show(c, |ui| {
                ui.set_width(width);
                let cx = crate::hvac_values::Cx { cat: &cat, th: &th, units: crate::units::Units::Metric };
                block(ui, &cx, &shapes);
            });
        });
        let one_line = |s: &String| s.replace('\n', " ") == whole;
        let drawn = p.spans.iter().filter(|s| one_line(&s.0)).count();
        let cut = p.elided.iter().filter(|s| one_line(s)).count();
        assert!(drawn > cut, "{width}: {drawn} drawn, {cut} cut, {:?}", p.elided);
    }
}
