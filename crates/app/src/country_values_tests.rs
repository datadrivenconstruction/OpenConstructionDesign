// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::editor::OpFn;
use ddc_ui::i18n::Lang;

const LANGS: [Lang; 6] = [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru];

fn app() -> EditorApp {
    EditorApp::new(crate::query::demo_scene(), None, String::new())
}

fn set_country(app: &mut EditorApp, id: &'static str) {
    app.ed.run_op(OpFn(Arc::new(move |m| m.set_project_country(id).map(|_| ())))).unwrap();
}

fn cx<'a>(cat: &'a Catalog, th: &'a Theme, units: Units) -> Cx<'a> {
    Cx { cat, th, units }
}

fn run(app: &mut EditorApp, act: Act) {
    match act {
        Act::Op(f) => app.ed.run_op(f).unwrap(),
        Act::Url(u) => panic!("opens {u}"),
        Act::RoomLoads => panic!("runs room loads"),
    }
}

fn fields() -> impl Iterator<Item = &'static Field> {
    Topic::ALL.into_iter().flat_map(Topic::fields)
}

/// A word of the program, not a text copied from a source.
fn code(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_lowercase())
        && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[test]
fn every_name_word_and_country_has_a_text_in_the_six_bundles() {
    for lang in LANGS {
        let cat = Catalog::new(lang);
        let has = |k: String| assert_ne!(cat.t(&k), k, "{lang:?}");
        for t in Topic::ALL {
            has(format!("country.topic.{}", t.name()));
        }
        for f in fields() {
            has(format!("country.field.{}", f.key));
            for u in [Units::Metric, Units::Imperial] {
                let k = unit(f.unit, u).2;
                assert!(!k.is_empty() || ["", "ratio", "count"].contains(&f.unit), "{}", f.unit);
                if !k.is_empty() {
                    has(k.into());
                }
            }
            if let Shape::Word(words) = f.shape {
                for w in words.iter().filter(|w| code(w)) {
                    has(format!("country.word.{w}"));
                }
            }
        }
        for id in country::countries() {
            assert!(!country_name(&cat, &id).contains('.'), "{lang:?} {id}");
            for f in fields() {
                for v in country::shipped(&id, f).values {
                    if !v.applies.is_empty() {
                        has(format!("country.applies.{}", v.applies));
                    }
                    if !v.note.is_empty() {
                        has(format!("country.note.{}", v.note));
                    }
                    for w in v.value.items().iter().filter(|w| code(w)) {
                        has(format!("country.word.{w}"));
                    }
                }
            }
        }
    }
}

#[test]
fn a_typed_value_wins_and_undo_brings_the_known_one_back() {
    let mut app = app();
    set_country(&mut app, "no");
    let (cat, th) = (Catalog::new(Lang::En), ddc_ui::theme::of(&ddc_ui::theme::headless_ctx()));
    let cx = cx(&cat, &th, Units::Metric);
    let key = "guard.height_min";
    let before = app.ed.model.country_field(key).unwrap();
    let act = typed("1.05", &before, &cx).unwrap().expect("an edit");
    run(&mut app, act);
    let now = app.ed.model.country_field(key).unwrap();
    assert_eq!(own(&now).map(|v| v.value.clone()), Some(Val::Num(1.05)));
    assert!(typed("1.05", &now, &cx).unwrap().is_none(), "the same text is no edit");
    let act = typed("", &now, &cx).unwrap().expect("an edit");
    run(&mut app, act);
    assert_eq!(app.ed.model.country_field(key).unwrap(), before);
    app.ed.undo();
    assert_eq!(app.ed.model.country_field(key).unwrap(), now);
}

#[test]
fn inches_are_stored_in_metres_and_bad_input_is_refused_in_words() {
    let app = app();
    let (cat, th) = (Catalog::new(Lang::En), ddc_ui::theme::of(&ddc_ui::theme::headless_ctx()));
    let cx = cx(&cat, &th, Units::Imperial);
    let f = |k: &str| app.ed.model.country_field(k).unwrap();
    let mut other = self::app();
    run(&mut other, typed("42", &f("guard.height_min"), &cx).unwrap().unwrap());
    let v = other.ed.model.country_field("guard.height_min").unwrap();
    assert!((v.values[0].value.as_num().unwrap() - 1.0668).abs() < 1e-9);
    assert_eq!(own_text(&v, &cx), "42");
    for bad in ["abc", "9999", "-9"] {
        let e = typed(bad, &f("guard.height_min"), &cx).err().expect(bad);
        assert!(e.contains("in") && !e.contains('{') && !e.contains("country."), "{e}");
    }
    let e = typed(" ; ; ", &f("text.heights"), &cx).err().unwrap();
    assert!(!e.contains('{') && !e.contains("country."), "{e}");
    // both limits of every number, typed as shown, are taken
    for u in [Units::Metric, Units::Imperial] {
        let cx = self::cx(&cat, &th, u);
        for x in fields() {
            let Shape::Num(lo, hi) = x.shape else { continue };
            for (lim, bound) in [(lo, ">="), (hi, "<=")] {
                let t = num(lim, bound, x, &cx);
                assert!(typed(&t, &f(x.key), &cx).is_ok(), "{} {t}", x.key);
            }
        }
    }
}

#[test]
fn every_known_value_shows_where_it_comes_from() {
    let mut seen = 0;
    for lang in [Lang::En, Lang::Ar] {
        let (cat, th) = (Catalog::new(lang), ddc_ui::theme::of(&ddc_ui::theme::headless_ctx()));
        let cx = cx(&cat, &th, Units::Metric);
        for id in country::countries() {
            for f in fields() {
                for v in country::shipped(&id, f).values {
                    let s = v.source.as_ref().unwrap();
                    let t = origin_lines(&v, &cat).join("\n");
                    assert!(t.contains(&s.title) && t.contains(&v.clause), "{t}");
                    for p in head_pieces(&v, f, &cx) {
                        assert!(!p.contains("country.") && !p.is_empty(), "{p}");
                        assert!(!cat.lang.is_rtl() || !p.contains("; "), "the sign would turn around: {p}");
                    }
                    seen += 1;
                }
            }
        }
    }
    assert!(seen > 300, "{seen}");
}

#[test]
fn the_list_of_countries_is_in_order_of_its_names() {
    for lang in LANGS {
        let cat = Catalog::new(lang);
        let mut names: Vec<String> = country::countries().iter().map(|id| country_name(&cat, id)).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n, "{lang:?}: two countries with one name");
    }
}

#[test]
fn esc_closes_the_window_and_drawing_it_changes_nothing() {
    let mut app = app();
    set_country(&mut app, "jp");
    let rev = app.ed.revision;
    let ctx = ddc_ui::theme::headless_ctx();
    for topic in 0..Topic::ALL.len() {
        app.country_values = CountryValues { open: true, topic, ..Default::default() };
        for _ in 0..3 {
            let _ = ctx.run(egui::RawInput::default(), |c| window(&mut app, c));
        }
        assert!(app.country_values.open && app.ed.revision == rev);
    }
    crate::ui_kit::run_esc_frames(|c| window(&mut app, c));
    assert!(!app.country_values.open);
}

#[test]
fn inches_never_read_looser_than_the_source() {
    let (cat, th) = (Catalog::new(Lang::En), ddc_ui::theme::of(&ddc_ui::theme::headless_ctx()));
    let cx = cx(&cat, &th, Units::Imperial);
    let text = |id: &str, key: &str, applies: &str| {
        let f = country::field(key).unwrap();
        let v = country::shipped(id, f).values.into_iter().find(|v| v.applies == applies).unwrap();
        value_text(&v, f, &cx)
    };
    assert_eq!(text("no", "guard.height_min", "balcony"), "≥\u{a0}39.38\u{a0}in");
    assert_eq!(text("us", "corridor.width_min", "exit"), "≥\u{a0}28\u{a0}in");
}

fn note(id: &str, topic: Topic) -> Option<&'static str> {
    let f: Vec<CountryField> = topic.fields().iter().map(|f| country::shipped(id, f)).collect();
    lack_note(id, topic, &f)
}

#[test]
fn a_section_that_only_names_norms_says_so() {
    // a family of standards, or a document that may not be copied
    for id in ["ar", "at", "au", "ca", "fi", "it", "no", "uk"] {
        assert_eq!(note(id, Topic::Structure), Some("country.norms_only"), "{id}");
        assert_eq!(note(id, Topic::Building), None, "{id}: only the section of structures");
    }
}

#[test]
fn a_section_without_norms_and_numbers_says_so() {
    for id in ["cz", "de", "fr", "pl", "uy", "za"] {
        assert_eq!(note(id, Topic::Structure), Some("country.no_norms"), "{id}");
        assert_eq!(note(id, Topic::Drawing), None, "{id}: only the section of structures");
    }
    assert_eq!(note("", Topic::Structure), None, "no country, no note");
}

#[test]
fn the_note_goes_with_the_first_number_of_the_program() {
    let number = |layer| {
        let f = country::field("load.live").unwrap();
        let mut v = country::shipped("jp", f).values.into_iter().next().unwrap();
        v.layer = layer;
        v
    };
    for (id, key) in [("fi", "country.norms_only"), ("de", "country.no_norms")] {
        let mut f: Vec<CountryField> = Topic::Structure.fields().iter().map(|f| country::shipped(id, f)).collect();
        let at = f.iter().position(|f| f.field.key == "load.live").unwrap();
        f[at].values = vec![number(Layer::Project)];
        assert_eq!(lack_note(id, Topic::Structure, &f), Some(key), "{id}: an own value is not the program's");
        f[at].values = vec![number(Layer::Country)];
        assert_eq!(lack_note(id, Topic::Structure, &f), None, "{id}");
    }
    // a state with no file of its own has its country's numbers
    for id in ["es", "es-ct", "jp", "nl", "tw", "us", "us-ca", "us-wa"] {
        assert_eq!(note(id, Topic::Structure), None, "{id}");
    }
}

#[test]
fn the_note_names_its_section_in_the_six_bundles() {
    for lang in LANGS {
        let cat = Catalog::new(lang);
        let section = cat.t("country.topic.structure");
        let t = ["country.norms_only", "country.no_norms"].map(|k| cat.tf(k, &[("section", &section)]));
        assert!(t.iter().all(|t| t.starts_with(&section) && !t.contains('{')), "{lang:?} {t:?}");
        assert_ne!(t[0], t[1]);
    }
}

#[test]
fn a_table_column_is_typed_in_the_marks_of_the_language() {
    let mut app = app();
    let th = ddc_ui::theme::of(&ddc_ui::theme::headless_ctx());
    let key = "cable.iz.cu.2.c";
    // example numbers, not those of the standard
    for (lang, text) in [(Lang::En, "2.5=21; 4=33.5"), (Lang::De, "2,5=21; 4=33,5")] {
        let cat = Catalog::new(lang);
        let cx = cx(&cat, &th, Units::Metric);
        let empty = app.ed.model.country_field(key).unwrap();
        run(&mut app, typed(text, &empty, &cx).unwrap().expect("an edit"));
        let now = app.ed.model.country_field(key).unwrap();
        assert_eq!(own(&now).unwrap().value.pairs().unwrap(), [(2.5, 21.0), (4.0, 33.5)]);
        assert_eq!(own_text(&now, &cx), text);
        assert!(typed(text, &now, &cx).unwrap().is_none(), "the same text is no edit");
        for bad in ["4=33; 2=20", "2=x", "7", "2=0"] {
            let e = typed(bad, &now, &cx).err().expect(bad);
            assert!(!e.contains('{') && !e.contains("country."), "{e}");
        }
        app.ed.undo();
        assert!(app.ed.model.country_field(key).unwrap().values.is_empty());
    }
}

#[test]
fn an_office_file_carries_the_own_values_to_another_project() {
    let mut a = app();
    a.ed.run_op(OpFn(Arc::new(|m| m.set_country_value("water.speed_max", Some(Val::Num(1.35))).map(|_| ())))).unwrap();
    let own = a.ed.model.own_country_values().unwrap();
    let text = office_text(&own);
    let mut b = app();
    assert_eq!(take_office(&mut b, office_values(&text).unwrap()), None);
    assert_eq!(b.ed.model.own_country_values().unwrap(), own);
    b.ed.undo();
    assert!(b.ed.model.own_country_values().unwrap().is_empty());
    for bad in ["", "[]", "{}", "{\"country_values\": 3}"] {
        assert!(office_values(bad).is_none(), "{bad}");
    }
    let odd = office_values("{\"country_values\": {\"no.such\": 1}}").unwrap();
    assert!(take_office(&mut b, odd).is_some_and(|e| e.contains("no.such")));
}
