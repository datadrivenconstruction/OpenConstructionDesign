// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A number field reads what it shows in every language; `1.200` is a thousand two hundred where
//! a point groups thousands, and expressions, the command line and files keep their reading.

use crate::ui_kit::{kv_field, NumKind};
use crate::units::*;
use ddc_ui::widgets::field::{format_number, parse_number};

/// `f` with the texts, the marks and the fields of `l` on this thread.
fn in_lang<R>(l: Lang, f: impl FnOnce() -> R) -> R {
    struct Back(DecimalMark);
    impl Drop for Back {
        fn drop(&mut self) {
            set_ui_decimal_mark(self.0);
        }
    }
    let _back = Back(ui_decimal_mark());
    set_ui_decimal_mark(DecimalMark::for_lang(l));
    crate::with_test_locale(l, f)
}

const SHOWN: [(f64, usize); 8] =
    [(0.12, 2), (1.5, 1), (1.125, 3), (1200.0, 0), (1200.0, 3), (1234.5, 1), (1_234_567.0, 0), (12_345.678, 3)];

/// Millimetres read from the text of a length field.
fn mm(s: &str) -> Option<f64> {
    parse_edit_length(s, Units::Metric).map(|m| m * 1000.0)
}

fn near(got: Option<f64>, want: f64, what: &str) {
    assert!(got.is_some_and(|g| (g - want).abs() < 1e-6), "{what}: {got:?}, not {want}");
}

#[test]
fn every_language_reads_the_number_it_shows() {
    assert_eq!(Lang::ALL.len(), 45);
    for &l in Lang::ALL {
        in_lang(l, || {
            let nf = NumberFormat::for_lang(l);
            for (v, d) in SHOWN {
                for v in [v, -v] {
                    let s = format_number(v, d, nf);
                    near(parse_number(&s, nf), v, &format!("{l:?} number {s:?}"));
                    near(parse_field_number(&s, ui_decimal_mark()).ok(), v, &format!("{l:?} plain {s:?}"));
                    for s in [s.clone(), format!("{s} mm"), format!("{s}\u{a0}mm")] {
                        let text = edit_text_canonical(&s, ui_decimal_mark()).expect("a number");
                        let z = parse_signed_unbounded(&text, Units::Metric).ok().map(|m| m * 1000.0);
                        near(z, v, &format!("{l:?} signed {s:?}"));
                        if v > 0.0 && v < 1e6 {
                            near(mm(&s), v, &format!("{l:?} length {s:?}"));
                        }
                    }
                }
            }
        });
    }
}

#[test]
fn a_length_field_reads_its_own_text_in_every_language() {
    for &l in Lang::ALL {
        in_lang(l, || {
            for v in [0.12, 1.5, 1.125, 1200.0, 1234.5, 123_456.0] {
                let s = edit_length_mark(v / 1000.0, Units::Metric, flag_mark(crate::ui_is_ru()));
                near(mm(&s), v, &format!("{l:?} {s:?}"));
            }
        });
    }
}

#[test]
fn point_groups_are_thousands_only_where_the_language_writes_them() {
    for l in [Lang::De, Lang::It, Lang::Nl, Lang::Es, Lang::Tr, Lang::PtBr] {
        in_lang(l, || {
            for (s, v) in [
                ("1.200", 1200.0),
                ("1.200 mm", 1200.0),
                ("12.500", 12_500.0),
                ("1.234,5", 1234.5),
                ("1,125", 1.125),
                ("1.2", 1.2),
                ("2.50", 2.5),
                ("0.250", 0.25),
                ("1200.125", 1200.125),
                ("1 200", 1200.0),
            ] {
                near(mm(s), v, &format!("{l:?} {s:?}"));
            }
            for s in ["1.20.0", "12.34,5", "1.200.00", "1.2,5"] {
                assert_eq!(mm(s), None, "{l:?} {s:?}");
                assert_eq!(parse_number(s, NumberFormat::for_lang(l)), None, "{l:?} {s:?}");
            }
        });
    }
    // Russian, French and English read as before
    for (l, s, v) in [
        (Lang::Ru, "1.200", 1.2),
        (Lang::Ru, "1 200,5", 1200.5),
        (Lang::Fr, "1.200", 1.2),
        (Lang::Pl, "1.200", 1.2),
        (Lang::En, "1.200", 1.2),
        (Lang::En, "1,200", 1200.0),
    ] {
        in_lang(l, || near(mm(s), v, &format!("{l:?} {s:?}")));
    }
}

#[test]
fn expressions_commands_and_filters_keep_the_point_as_decimal() {
    in_lang(Lang::De, || {
        near(mm("1200/2"), 600.0, "1200/2");
        near(mm("1.200/2"), 0.6, "1.200/2");
        near(mm("1.200+150"), 151.2, "1.200+150");
        near(mm("(1.200)"), 1.2, "(1.200)");
        let cmd = ddc_ui::cmdargs::number_in("1.200", ui_decimal_mark());
        assert_eq!(cmd.and_then(Result::ok).map(|n| n.0), Some(1.2), "the command line");
        assert_eq!(parse_locale_number("1.200", ui_decimal_mark()), Ok(1.2));
        {
            let _file = plain_points();
            near(mm("1.200 mm"), 1.2, "text of a file");
        }
        near(mm("1.200 mm"), 1200.0, "a field again");
    });
}

fn key(k: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// The value a Properties row stores after `text` is typed over it and Enter is pressed.
fn typed_into_a_row(kind: NumKind, start: f64, text: &str) -> f64 {
    let all = key(egui::Key::A, egui::Modifiers::COMMAND);
    row_after(kind, start, vec![all, egui::Event::Text(text.into())])
}

/// The value a Properties row stores after a click into it, `events` one a frame, and Enter.
fn row_after(kind: NumKind, start: f64, events: Vec<egui::Event>) -> f64 {
    let ctx = ddc_ui::theme::headless_ctx();
    let mut v = start;
    let mut frame = |events: Vec<egui::Event>| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let _ = ctx.run(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |c| {
            egui::CentralPanel::default().show(c, |ui| {
                egui::Grid::new("row").show(ui, |ui| {
                    kv_field(ui, egui::Id::new("one"), "len", &mut v, kind, -1e6, 1e6, "mm");
                });
            });
        });
    };
    frame(vec![]);
    frame(vec![]);
    let at = crate::ui_kit::probed(&ctx, "len").expect("the row was drawn").center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(at)]);
    frame(vec![button(true)]);
    frame(vec![button(false)]);
    for e in events {
        frame(vec![e]);
    }
    frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    frame(vec![]);
    v
}

#[test]
fn a_properties_row_stores_the_number_the_user_typed() {
    let len = NumKind::Len(Units::Metric);
    let plain = NumKind::Plain { decimals: 3, step: 1.0 };
    for (l, text, want) in [
        (Lang::De, "1.200", 1200.0),
        (Lang::De, "1.234,5", 1234.5),
        (Lang::De, "1,125", 1.125),
        (Lang::De, "2,5", 2.5),
        (Lang::Fr, "2,5", 2.5),
        (Lang::Fr, "1,125", 1.125),
        (Lang::Ru, "1,125", 1.125),
        (Lang::Ru, "1.200", 1.2),
        (Lang::En, "1,125", 1125.0),
        (Lang::En, "1.200", 1.2),
    ] {
        in_lang(l, || {
            let got = typed_into_a_row(len, 0.3, text) * 1000.0;
            assert!((got - want).abs() < 1e-6, "{l:?} length {text:?}: {got}, not {want}");
            let got = typed_into_a_row(plain, 7.0, text);
            assert!((got - want).abs() < 1e-9, "{l:?} number {text:?}: {got}, not {want}");
        });
    }
    // refused text stores nothing
    in_lang(Lang::De, || assert_eq!(typed_into_a_row(len, 0.3, "1.20.0"), 0.3));
}

/// A length shown in groups with a digit added or taken away is right or refused, never small.
#[test]
fn one_digit_more_or_less_in_a_length_is_never_read_small() {
    let end = || key(egui::Key::End, egui::Modifiers::NONE);
    for l in [Lang::De, Lang::It, Lang::Es, Lang::Nl, Lang::Fr, Lang::Ru, Lang::En] {
        in_lang(l, || {
            let short = row_after(NumKind::Len(Units::Metric), 0.5, vec![end(), egui::Event::Text("0".into())]);
            assert!((short - 5.0).abs() < 1e-9, "{l:?}: 500 with a 0 added gives {short} m");
            let mm = |e| row_after(NumKind::Len(Units::Metric), 1.2, vec![end(), e]) * 1000.0;
            let more = mm(egui::Event::Text("0".into()));
            let less = mm(key(egui::Key::Backspace, egui::Modifiers::NONE));
            let is = |got: f64, right: f64| (got - right).abs() < 1e-6 || (got - 1200.0).abs() < 1e-6;
            assert!(is(more, 12000.0), "{l:?}: 1200 with a 0 added gives {more}");
            assert!(is(less, 120.0), "{l:?}: 1200 with a 0 deleted gives {less}");
        });
    }
}

#[test]
fn a_stored_point_number_is_shown_so_that_it_reads_back() {
    for &l in Lang::ALL {
        in_lang(l, || {
            for v in [1.234, 0.035, 2400.0, 7850.125] {
                let s = field_text(v.to_string());
                near(parse_field_number(&s, ui_decimal_mark()).ok(), v, &format!("{l:?} {s:?}"));
            }
        });
    }
}

/// Enter on an untouched field: the text a parameter or the click bar prefills reads back as
/// the stored number, also where a point groups thousands.
#[test]
fn a_prefilled_parameter_or_click_bar_number_reads_back_as_stored() {
    use crate::click_edit::{shown as bar_text, to_si};
    use crate::params_ui::shown;
    use crate::schedule::extra::typed_value;
    use ddc_model::{PVal, ParamType};
    for l in [Lang::De, Lang::It, Lang::Es, Lang::Nl, Lang::Da, Lang::El, Lang::En, Lang::Ru, Lang::Fr] {
        in_lang(l, || {
            for x in [1.125, 22.125, -999.875, 0.125, 1.5, 12_345.0] {
                let v = Some(PVal::Num(x));
                for t in [ParamType::Number, ParamType::Area, ParamType::Volume] {
                    let s = shown(&v, t, Units::Metric, false);
                    let got = typed_value(t, &s, Units::Metric, ui_decimal_mark());
                    assert_eq!(got, v, "{l:?} {t:?} {s:?}");
                }
                for kind in ["angle", "number"] {
                    let s = bar_text(kind, &format!("{x}"), Units::Metric);
                    let got = to_si(kind, &s, Units::Metric);
                    assert_eq!(got, Ok(format!("{x}")), "{l:?} {kind} {s:?}");
                }
            }
        });
    }
}
