// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_ui::i18n::Lang;

fn app() -> EditorApp {
    EditorApp::new(crate::query::demo_scene(), None, String::new())
}

fn set_country(app: &mut EditorApp, id: &'static str) {
    app.ed.run_op(OpFn(Arc::new(move |m| m.set_hvac_country(id).map(|_| ())))).unwrap();
}

fn cx<'a>(cat: &'a Catalog, th: &'a Theme, units: Units) -> Cx<'a> {
    Cx { cat, th, units }
}

fn field_of(country: &str, key: &str) -> HvacField {
    hvac::shipped(country, hvac::FIELDS.iter().find(|f| f.key == key).unwrap())
}

fn run(app: &mut EditorApp, act: Act) {
    match act {
        Act::Op(f) => app.ed.run_op(f).unwrap(),
        Act::Url(u) => panic!("opens {u}"),
        Act::RoomLoads => panic!("runs room loads"),
    }
}

#[test]
fn a_typed_value_wins_and_undo_brings_the_known_one_back() {
    let mut app = app();
    set_country(&mut app, "de");
    let (cat, th) = (Catalog::new(Lang::En), ddc_ui::theme::of(&ddc_ui::theme::headless_ctx()));
    let cx = cx(&cat, &th, Units::Metric);
    let key = "vent.per_person";
    let before = app.ed.model.hvac_field(key).unwrap();
    let unit = hvac_units::of(before.field.unit, Units::Metric);
    let act = typed("42", &before, &unit, &cx).unwrap().expect("an edit");
    run(&mut app, act);
    let now = app.ed.model.hvac_field(key).unwrap();
    assert_eq!(own(&now).map(|v| (v.value, v.status)), Some((42.0, Status::User)));
    assert_eq!(app.ed.model.hvac_value(key).unwrap().unwrap().value, 42.0);
    // the same text is no edit; an empty one removes the value
    assert!(typed("42", &now, &unit, &cx).unwrap().is_none());
    let act = typed("", &now, &unit, &cx).unwrap().expect("an edit");
    run(&mut app, act);
    assert_eq!(app.ed.model.hvac_field(key).unwrap(), before);
    app.ed.model.undo().unwrap();
    assert_eq!(app.ed.model.hvac_value(key).unwrap().unwrap().value, 42.0);
    app.ed.model.undo().unwrap();
    assert_eq!(app.ed.model.hvac_field(key).unwrap(), before);
}

#[test]
fn imperial_input_is_stored_in_metric_and_bad_input_names_the_range() {
    let app = app();
    let (cat, th) = (Catalog::new(Lang::En), ddc_ui::theme::of(&ddc_ui::theme::headless_ctx()));
    let cx = cx(&cat, &th, Units::Imperial);
    let f = app.ed.model.hvac_field("indoor.heating_temp").unwrap();
    let unit = hvac_units::of(f.field.unit, Units::Imperial);
    assert!(typed("68", &f, &unit, &cx).unwrap().is_some());
    assert!((unit.stored(68.0) - 20.0).abs() < 1e-9);
    for bad in ["abc", "9999", "-9999"] {
        let e = typed(bad, &f, &unit, &cx).err().expect(bad);
        assert!(e.contains("°F") && !e.contains('{'), "{e}");
    }
    // both limits, typed as shown, are taken
    for lim in [f.field.min, f.field.max] {
        let t = unit.num(lim, Lang::En);
        assert!(typed(&t, &f, &unit, &cx).unwrap().is_some(), "{t}");
    }
}

#[test]
fn every_field_code_and_country_has_a_text_in_the_six_bundles() {
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let cat = Catalog::new(lang);
        let has = |k: String| assert_ne!(cat.t(&k), k, "{lang:?}");
        for f in hvac::FIELDS.iter() {
            has(format!("hvac_values.f.{}", f.key));
            let u = hvac_units::of(f.unit, Units::Metric).name(&cat);
            assert!(!u.contains('.'), "{lang:?} {u}");
        }
        for id in hvac::countries() {
            has(format!("hvac_values.country.{id}"));
            for f in hvac::FIELDS.iter() {
                for v in hvac::shipped(id, f).values {
                    if !v.applies.is_empty() {
                        has(format!("hvac_values.a.{}", v.applies));
                    }
                    if !v.note.is_empty() {
                        has(format!("hvac_values.n.{}", v.note));
                    }
                }
            }
        }
    }
}

#[test]
fn no_text_asks_to_open_a_page_that_is_not_there() {
    let cat = Catalog::new(Lang::En);
    let (mut with, mut without) = (0, 0);
    for id in hvac::countries() {
        for f in hvac::FIELDS.iter() {
            let f = hvac::shipped(id, f);
            if !f.rule_not_shipped {
                continue;
            }
            let page = f.links[0].url.is_some();
            let text = cat.t(ask_key(&f));
            assert_eq!(text.contains("Open the page"), page, "{id} {text}");
            if page {
                with += 1;
            } else {
                without += 1;
            }
        }
    }
    assert!(with > 5 && without > 0, "{with} {without}");
}

#[test]
fn every_known_value_shows_its_source_start_date_and_check() {
    let cat = Catalog::new(Lang::En);
    let mut seen = 0;
    for id in hvac::countries() {
        for f in hvac::FIELDS.iter() {
            for v in hvac::shipped(id, f).values {
                let Some(s) = &v.source else { continue };
                let t = origin_text(&v, &cat);
                assert!(t.contains(&s.title), "{t}");
                match &v.valid_from {
                    Some(d) => assert!(t.contains(d.as_str()), "{t}"),
                    None => assert!(t.contains(&cat.t("hvac_values.from_unknown")), "{t}"),
                }
                assert_ne!(cat.t(status_key(v.status)), status_key(v.status));
                seen += 1;
            }
        }
    }
    assert!(seen >= 50, "{seen}");
}

/// Every Arabic line is drawn in the order a reader expects: law numbers, clauses, dates and units.
#[test]
fn arabic_lines_keep_law_numbers_clauses_dates_and_units_in_order() {
    let cat = Catalog::new(Lang::Ar);
    let (mut seen, mut us) = (0, 0);
    for id in hvac::countries() {
        for f in hvac::FIELDS.iter() {
            for v in hvac::shipped(id, f).values {
                let Some(s) = &v.source else { continue };
                let lines = origin_lines(&v, &cat);
                let drawn: Vec<_> =
                    lines.iter().map(|l| ddc_ui::rtl::display_for(l, true).into_owned()).collect();
                assert!(drawn.iter().any(|l| l.contains(&s.title)), "{drawn:?}");
                assert!(drawn.iter().any(|l| l.contains(&v.clause)), "{drawn:?}");
                if let Some(d) = &v.valid_from {
                    let d = d.replace('-', "/");
                    assert!(drawn.iter().any(|l| l.contains(&d)), "{d} {drawn:?}");
                }
                us += usize::from(drawn.iter().any(|l| l.starts_with("40 CFR 84.54")));
                let unit = hvac_units::of(f.unit, Units::Metric);
                for p in head_pieces(&v, &unit, &cat) {
                    let mixed = ddc_ui::rtl::contains_rtl(&p) && p.contains(['°', '≥', '≤', '<', '>']);
                    assert!(!mixed, "{p}");
                }
                seen += 1;
            }
        }
    }
    assert!(seen >= 50 && us >= 1, "{seen} {us}");
    assert!(!cat.t("hvac_values.status.read").contains('\u{64f}'));
    let unit = cat.t("hvac_units.kg");
    let drawn = ddc_ui::rtl::display_for(&unit, true).into_owned();
    assert_ne!(drawn, unit);
}

#[test]
fn a_station_fills_both_outdoor_temperatures_and_credits_its_source() {
    let mut app = app();
    set_country(&mut app, "de");
    let st = hvac::stations("de")[0];
    let id = st.id.clone();
    app.ed.run_op(OpFn(Arc::new(move |m| m.set_hvac_station(&id)))).unwrap();
    let cat = Catalog::new(Lang::En);
    for (key, want) in [("outdoor.heating_temp", st.heating), ("outdoor.cooling_temp", st.cooling)] {
        let f = app.ed.model.hvac_field(key).unwrap();
        let v = own(&f).unwrap();
        assert_eq!((v.value, v.status), (want, Status::Computed));
        assert_eq!(v.origin, st.name);
        assert!(origin_text(v, &cat).contains(&st.name));
        assert!(!v.source.as_ref().unwrap().attribution.is_empty());
    }
    // "Not chosen" clears both in one step, undo brings both back
    app.ed.run_op(OpFn(Arc::new(|m| m.set_hvac_station("")))).unwrap();
    let both = |app: &EditorApp| {
        ["outdoor.heating_temp", "outdoor.cooling_temp"]
            .map(|k| own(&app.ed.model.hvac_field(k).unwrap()).is_some())
    };
    assert_eq!(both(&app), [false, false]);
    app.ed.model.undo().unwrap();
    assert_eq!(both(&app), [true, true]);
}

#[test]
fn the_systems_window_shows_the_units_of_the_project() {
    use ddc_model::{MepDomain, MepSection, MepShape, RunSpec, SystemKind};
    let mut app = app();
    app.sh.cat = Catalog::new(Lang::En);
    let lv = app.ed.level;
    let sys = app.ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let duct = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.254 });
    let pts = vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)];
    app.ed.model.add_mep_run(&RunSpec::new(sys, lv, duct, pts)).unwrap();
    app.ed.revision += 1;
    let mut text = |units: Units| {
        crate::units::set_active_units(units);
        app.mep_browser.open = true;
        let p = crate::layout_contract::probe("mep.browser", |c| crate::mep_browser::window(&mut app, c));
        p.text.join("
")
    };
    let m = text(Units::Metric);
    assert!(m.contains("m³/h") && m.contains("Speed, m/s") && m.contains("Ø254"), "{m}");
    assert!(!m.contains("cfm") && !m.contains("ft/min"), "{m}");
    let i = text(Units::Imperial);
    assert!(i.contains("cfm") && i.contains("Speed, ft/min") && i.contains("Ø10"), "{i}");
    assert!(!i.contains("m³/h") && !i.contains("m/s") && !i.contains("Ø254"), "{i}");
    crate::units::set_active_units(Units::Metric);
}

#[test]
fn esc_closes_the_window() {
    let mut app = app();
    app.hvac_values.open = true;
    crate::ui_kit::run_esc_frames(|c| window(&mut app, c));
    assert!(!app.hvac_values.open);
}

#[test]
fn drawing_the_window_changes_nothing() {
    let mut app = app();
    set_country(&mut app, "us-ca");
    let rev = app.ed.revision;
    app.hvac_values.open = true;
    let ctx = ddc_ui::theme::headless_ctx();
    for _ in 0..4 {
        let _ = ctx.run(egui::RawInput::default(), |c| window(&mut app, c));
    }
    assert!(app.hvac_values.open && app.ed.revision == rev);
}

/// The command only opens the window: in every language its text names the button that calculates.
#[test]
fn the_room_loads_description_names_the_button_in_every_language() {
    let cat = Catalog::new(Lang::En);
    for &l in Lang::ALL {
        let (text, run) = (cat.t_in(l, "cmd.mep.room_loads.desc"), cat.t_in(l, "room_loads.run"));
        assert!(text.contains(&run), "{}: {text}", l.code());
    }
}

/// The command shows the button and writes nothing; the button is one undo step.
#[test]
fn the_room_loads_command_waits_for_the_button() {
    let mut app = app();
    app.sh.cat = Catalog::new(Lang::En);
    let temps = |m: &mut Model| {
        m.set_hvac_value("outdoor.heating_temp", Some(-12.0))?;
        m.set_hvac_value("outdoor.cooling_temp", Some(32.0)).map(|_| ())
    };
    app.ed.run_op(OpFn(Arc::new(temps))).unwrap();
    assert_eq!(crate::room_loads::blocked(&app.ed.model, None), None, "the scene can be calculated");
    let state = |a: &EditorApp| (a.ed.model.content_hash().unwrap(), a.ed.revision, a.ed.undo_len());
    let before = state(&app);

    app.run("mep.room_loads");
    crate::ui_kit::run_esc_frames(|c| window(&mut app, c));
    assert!(!app.hvac_values.open);
    assert_eq!(state(&app), before, "opened and cancelled");

    app.run("mep.room_loads");
    let (ctx, mut th) = crate::layout_contract::driven_ctx();
    let id = egui::Id::new(("ddc.dialog", "hvac.values"));
    let label = app.sh.cat.t("room_loads.run");
    let mut pass = |app: &mut EditorApp, events: Vec<egui::Event>| {
        crate::layout_contract::pass(&ctx, &mut th, id, events, &mut |c: &egui::Context| window(app, c))
    };
    let mut p = pass(&mut app, vec![]);
    for _ in 0..12 {
        p = pass(&mut app, vec![]);
    }
    assert_eq!(state(&app), before, "the open window waits");
    let button = p.spans.iter().find(|s| s.0 == label).expect("the button is drawn").1;
    let inner = p.inner.expect("the window is open");
    assert!(inner.contains_rect(button), "the button is in view: {button:?} in {inner:?}");

    let at = button.center();
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for e in [egui::Event::PointerMoved(at), press(true), press(false)] {
        pass(&mut app, vec![e]);
    }
    let now = state(&app);
    assert!(matches!(app.hvac_values.loads, Some((_, Ok(_)))), "calculated");
    assert!(now.0 != before.0 && now.2 == before.2 + 1, "one undo step: {before:?} {now:?}");
    app.run("edit.undo");
    let back = state(&app);
    assert_eq!((back.0, back.2), (before.0, before.2), "one undo takes all of it back");
}

#[test]
fn a_legal_minimum_is_shown_as_the_law_has_it() {
    let f = field_of("nl", "vent.per_person");
    let head = |lang: Lang| -> Vec<String> {
        let unit = hvac_units::of(f.field.unit, Units::Metric);
        f.values.iter().map(|v| head_pieces(v, &unit, &Catalog::new(lang)).concat()).collect()
    };
    for (lang, want) in [
        (Lang::En, ["23.4", "30.6", "14.4"]),
        (Lang::De, ["23,4", "30,6", "14,4"]),
        (Lang::Es, ["23,4", "30,6", "14,4"]),
        (Lang::Ar, ["23.4", "30.6", "14.4"]),
    ] {
        let got = head(lang);
        assert_eq!(got.len(), want.len(), "{lang:?}");
        for (g, w) in got.iter().zip(want) {
            assert!(g.starts_with(&format!("\u{2265}\u{a0}{w}")), "{lang:?} {g}");
        }
    }
}

#[test]
fn a_whole_number_has_no_closing_zero_and_an_own_value_keeps_its_digits() {
    let mut app = app();
    let th = ddc_ui::theme::of(&ddc_ui::theme::headless_ctx());
    for (v, en, de, ar) in [
        (25.0, "25", "25", "25"),
        (23.4, "23.4", "23,4", "23.4"),
        (12.25, "12.25", "12,25", "12.25"),
    ] {
        let set = move |m: &mut Model| m.set_hvac_value("vent.per_person", Some(v)).map(|_| ());
        app.ed.run_op(OpFn(Arc::new(set))).unwrap();
        let f = app.ed.model.hvac_field("vent.per_person").unwrap();
        for (lang, want) in [(Lang::En, en), (Lang::De, de), (Lang::Ar, ar)] {
            let cat = Catalog::new(lang);
            assert_eq!(own_text(&f, &cx(&cat, &th, Units::Metric)), want, "{lang:?}");
        }
        // what a calculation gets is the stored number
        assert_eq!(app.ed.model.hvac_value("vent.per_person").unwrap().unwrap().value, v);
    }
    let unit = hvac_units::of("m3/h", Units::Metric);
    let cz = field_of("cz", "vent.per_person");
    let t = value_text(&cz.values[0], &unit, &Catalog::new(Lang::En));
    assert_eq!(t, "25\u{a0}m³/h");
}

/// Metric: what is read is what is stored. Imperial: a limit never reads looser than it is.
#[test]
fn no_shipped_value_is_rounded_past_its_limit() {
    let (mut exact, mut limits) = (0, 0);
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
        let cat = Catalog::new(lang);
        let read = |t: &str| field::parse_number(t, NumberFormat::for_lang(lang)).expect("a number");
        for id in hvac::countries() {
            for f in hvac::FIELDS.iter() {
                for v in hvac::shipped(id, f).values {
                    let (n, to) = numbers(&v, &hvac_units::of(f.unit, Units::Metric), &cat);
                    assert!((read(&n) - v.value).abs() < 1e-6, "{id} {} {n}", f.key);
                    if let (Some(a), Some(b)) = (&to, v.to) {
                        assert!((read(a) - b).abs() < 1e-6, "{id} {} {a}", f.key);
                    }
                    exact += 1;
                    let u = hvac_units::of(f.unit, Units::Imperial);
                    let (shown, want) = (read(&numbers(&v, &u, &cat).0), u.shown(v.value));
                    match v.bound.as_str() {
                        "" if f.unit.starts_with("m3") => assert!(shown >= want - 1e-6, "{id} {shown}"),
                        ">=" | ">" => assert!(shown >= want - 1e-6, "{id} {} {shown} {want}", f.key),
                        "<=" | "<" => assert!(shown <= want + 1e-6, "{id} {} {shown} {want}", f.key),
                        _ => continue,
                    }
                    limits += 1;
                }
            }
        }
    }
    assert!(exact > 300 && limits > 50, "{exact} {limits}");
}

fn drawn(lang: Lang, country: &'static str) -> crate::layout_contract::Probe {
    let mut app = app();
    app.sh.cat = Catalog::new(lang);
    set_country(&mut app, country);
    app.hvac_values.open = true;
    crate::layout_contract::probe("hvac.values", |c| window(&mut app, c))
}

/// As `drawn`, with the list scrolled down by `dy` points, so more law rows fit in the window.
fn drawn_scrolled(lang: Lang, country: &'static str, dy: f32) -> crate::layout_contract::Probe {
    drawn_scrolled_on((1600.0, 1000.0), lang, country, dy)
}

fn drawn_scrolled_on(screen: (f32, f32), lang: Lang, country: &'static str, dy: f32) -> crate::layout_contract::Probe {
    let mut app = app();
    app.sh.cat = Catalog::new(lang);
    set_country(&mut app, country);
    app.hvac_values.open = true;
    let (ctx, mut th) = crate::layout_contract::driven_ctx();
    let id = egui::Id::new(("ddc.dialog", "hvac.values"));
    let mut frame = |c: &egui::Context| window(&mut app, c);
    let first = crate::layout_contract::pass_on(&ctx, &mut th, id, screen, vec![], &mut frame);
    let at = first.spans.first().map_or(egui::pos2(800.0, 500.0), |s| s.1.center());
    let mut last = first;
    for _ in 0..8 {
        let events = vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -dy / 8.0),
                modifiers: egui::Modifiers::NONE,
            },
        ];
        last = crate::layout_contract::pass_on(&ctx, &mut th, id, screen, events, &mut frame);
    }
    for _ in 0..4 {
        last = crate::layout_contract::pass_on(&ctx, &mut th, id, screen, vec![], &mut frame);
    }
    last
}

#[test]
fn every_number_of_a_law_says_to_check_it_and_has_its_page() {
    let mut undated = 0;
    for id in hvac::countries() {
        for f in hvac::FIELDS.iter() {
            for v in hvac::shipped(id, f).values.iter().filter(|v| v.status == Status::Read) {
                assert_eq!(check_key(v), Some("hvac_values.check_law"), "{id} {}", f.key);
                let url = v.source.as_ref().and_then(|s| s.url.as_deref()).unwrap_or("");
                assert!(url.starts_with("https://"), "{id} {} {url}", f.key);
                undated += usize::from(v.valid_from.is_none());
            }
        }
    }
    assert!(undated >= 10, "{undated}");
    let cat = Catalog::new(Lang::En);
    let note = cat.t("hvac_values.check_law");
    assert_eq!(note, "Check against the text in force");
    // Notes under unverified numbers push law rows below the window edge: scroll to draw three.
    let p = drawn_scrolled(Lang::En, "jp", 400.0);
    let ys = |t: &str| {
        let mut y: Vec<f32> = p.spans.iter().filter(|s| s.0 == t).map(|s| s.1.center().y).collect();
        y.sort_by(f32::total_cmp);
        y
    };
    let (read, notes) = (ys(&cat.t("hvac_values.status.read")), ys(&note));
    assert!(read.len() >= 3, "{read:?}");
    // The lowest number may have its note below the visible edge.
    for pair in read.windows(2) {
        let between = notes.iter().filter(|y| **y > pair[0] && **y < pair[1]).count();
        assert_eq!(between, 1, "{read:?} {notes:?}");
    }
}

#[test]
fn a_small_screen_still_shows_three_law_rows() {
    let read = Catalog::new(Lang::En).t("hvac_values.status.read");
    let p = drawn_scrolled_on((1280.0, 720.0), Lang::En, "jp", 400.0);
    let n = p.spans.iter().filter(|s| s.0 == read).count();
    assert!(n >= 3, "{n}");
}

/// Arabic reads from the right: names stand right of their fields, values left of them.
#[test]
fn the_arabic_window_is_mirrored() {
    for (lang, rtl) in [(Lang::En, false), (Lang::Ar, true)] {
        let cat = Catalog::new(lang);
        let p = drawn(lang, "jp");
        let x = |key: &str| {
            let t = ddc_ui::rtl::display(&cat.t(key)).into_owned();
            p.spans.iter().find(|s| s.0 == t).unwrap_or_else(|| panic!("{lang:?} {key}")).1.center().x
        };
        let (name, hint) = (x("hvac_values.country_label"), x("hvac_values.own_hint"));
        let (value, title) = (x("hvac_values.status.read"), x("hvac_values.title"));
        assert_eq!(name > hint, rtl, "{lang:?} {name} {hint}");
        assert_eq!(hint > value, rtl, "{lang:?} {hint} {value}");
        assert_eq!(title > hint, rtl, "{lang:?} {title} {hint}");
    }
}

#[test]
fn a_number_not_checked_against_the_source_says_so_in_every_language() {
    let mut seen = 0;
    for id in hvac::countries() {
        for f in hvac::FIELDS.iter() {
            for v in hvac::shipped(id, f).values.iter() {
                let key = unverified_key(v);
                assert_eq!(key.is_some(), v.status == Status::NotVerified, "{id} {}", f.key);
                seen += usize::from(key.is_some());
            }
        }
    }
    assert!(seen > 0, "no unverified number is shipped");
    let en = Catalog::new(Lang::En).t("hvac_values.not_verified_note");
    assert_eq!(en, "Not verified against the official source. Check local regulations.");
    for lang in [Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
        let t = Catalog::new(lang).t("hvac_values.not_verified_note");
        assert!(!t.is_empty() && t != "hvac_values.not_verified_note" && t != en, "{lang:?} {t}");
    }
}

/// The window says that a stored result is older than the model, and undo takes that back.
#[test]
fn the_window_calls_a_structural_result_outdated_after_an_edit_of_its_input() {
    let mut app = app();
    let m = &mut app.ed.model;
    let run = ddc_model::CalcRun {
        id: 0,
        created: 0,
        input_hash: "h1".into(),
        fem_version: "fem".into(),
        status: "ok".into(),
        stats: serde_json::json!({ "input_state": m.calc_input_state().unwrap(), "materials": m.frame_materials().unwrap() }),
        pinned: false,
        src: "manual".into(),
        note: String::new(),
    };
    let id = m.add_calc_run(&run, &[]).unwrap();
    m.review_mark(&ddc_model::scope_run(id), "A. Engineer", "2026-12-28", "h1").unwrap();
    let shown = |m: &Model| {
        let d = load(m).unwrap();
        (d.warnings.contains(&"calc.run_outdated"), d.structural.unwrap().1.is_checked())
    };
    assert_eq!(shown(m), (false, true));
    let case = ddc_model::LoadCase {
        id: 0,
        name: "Zz9 snow".into(),
        category: "snow".into(),
        self_weight: false,
        note: String::new(),
        locked: false,
        src: "manual".into(),
    };
    m.add_load_case(&case).unwrap();
    assert_eq!(shown(m), (true, false));
    m.undo().unwrap();
    assert_eq!(shown(m), (false, true));
}
