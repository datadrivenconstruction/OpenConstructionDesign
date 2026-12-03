// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schedules, sheets and their helpers follow the interface language (here German), not an
//! English/Russian switch; a language without a text shows English.

use super::*;
use crate::editor::sched_ops::Reason;
use crate::opening_tool::PlaceError;
use ddc_ui::i18n::Catalog;

fn de<R>(f: impl FnOnce() -> R) -> R {
    crate::with_test_locale(Lang::De, f)
}

fn room() -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    test_room(&mut e);
    e
}

fn title(tb: &Table, key: &str) -> String {
    tb.cols.iter().find(|c| c.key == key).unwrap().title.clone()
}

#[test]
fn the_schedule_view_is_built_in_the_interface_language() {
    let ed = room();
    let want = tl(Lang::De, "sched.col.type");
    assert_ne!(want, tl(Lang::En, "sched.col.type"));
    de(|| {
        let mut v = ui::View::default();
        v.sync(&ed);
        assert_eq!(title(v.table.as_ref().unwrap(), "type"), want);
        // the language is part of the cache: switching it rebuilds the table
        crate::with_test_locale(Lang::En, || {
            v.sync(&ed);
            assert_eq!(
                title(v.table.as_ref().unwrap(), "type"),
                tl(Lang::En, "sched.col.type")
            );
        });
    });
}

#[test]
fn the_ai_finds_a_column_by_its_german_title() {
    let ed = room();
    let tb = build_in(&ed, Cat::Walls, Lang::De);
    let (typ, len) = (title(&tb, "type"), title(&tb, "len"));
    assert_ne!(typ, title(&build_in(&ed, Cat::Walls, Lang::En), "type"));
    let cols = vec![typ, len, "h".to_string()];
    de(|| {
        crate::ai::ui::consent::check_export(&ed, "wall", &cols, None)
            .unwrap_or_else(|e| panic!("{e}"));
        let grouped =
            crate::ai::ui::consent::check_export(&ed, "wall", &cols[..1], Some(cols[1].as_str()));
        assert!(grouped.is_ok(), "{grouped:?}");
    });
}

#[test]
fn typed_words_follow_the_interface_language() {
    de(|| {
        let mark = crate::units::DecimalMark::Comma;
        let yes = |t: &str| extra::typed_value(ddc_model::ParamType::YesNo, t, Units::Metric, mark);
        assert_eq!(yes("Ja"), Some(ddc_model::PVal::Bool(true)));
        assert_eq!(yes(" nein "), Some(ddc_model::PVal::Bool(false)));
        assert_eq!(
            yes("yes"),
            Some(ddc_model::PVal::Bool(true)),
            "the stored forms still read"
        );
        assert_eq!(yes("vielleicht"), None);
        let k = PANEL_KINDS[0];
        let word = panel_label_in(k, Lang::De);
        assert_ne!(word, panel_label_in(k, Lang::En));
        assert_eq!(panel_kind_parse(&word), Some(k));
        assert!(is_empty_word(&tl(Lang::De, "sch.filter.empty")));
    });
}

#[test]
fn the_unknown_panel_kind_status_lists_the_kinds_in_the_same_language() {
    de(|| {
        let st = panel_kind_unknown_status(false, "zzz");
        let list = |l: Lang| {
            let v: Vec<String> = PANEL_KINDS.iter().map(|k| panel_label_in(*k, l)).collect();
            v.join(", ")
        };
        assert!(st.contains(&list(Lang::De)), "{st}");
        assert_ne!(list(Lang::De), list(Lang::En));
    });
}

#[test]
fn a_placement_refusal_is_in_the_language_asked_for() {
    let r = Reason::Place {
        id: 7,
        err: PlaceError::Overlap { other: 9 },
    };
    let why = crate::tr_in(Lang::De, "sketch_edit.pe_overlap", &[("other", "9")]);
    assert_ne!(
        why,
        crate::tr_in(Lang::En, "sketch_edit.pe_overlap", &[("other", "9")])
    );
    let want = crate::tr_in(Lang::De, r.key(), &[("id", "7"), ("why", &why)]);
    assert_eq!(r.text(Lang::De, Units::Metric), want);
}

#[test]
fn sheet_items_name_schedules_in_the_interface_language() {
    let ed = room();
    de(|| {
        let key = crate::sheet_view::schedule_key(Cat::Walls);
        assert_eq!(
            crate::sheet_view::item_title(&ed, &key, false),
            tl(Lang::De, "sched.cat.walls")
        );
        let items = crate::sheet_view::place_items(&ed, false);
        let want = format!(
            "{}: {}",
            crate::tr_in(Lang::De, "shv.schedule", &[]),
            tl(Lang::De, "sched.cat.walls")
        );
        assert!(items.iter().any(|i| i.1 == want), "{want}");
    });
}

#[test]
fn a_german_schedule_reads_its_own_book_back() {
    let e = room();
    de(|| {
        let u = Units::Metric;
        let tb = build_in(&e, Cat::Walls, Lang::De);
        let mut head = vec![ddc_io::xlsx::SheetCell::Text(
            xlsx_in::ID_HEADER.to_string(),
        )];
        head.extend(
            tb.cols
                .iter()
                .filter(|c| c.key != "id")
                .map(|c| ddc_io::xlsx::SheetCell::Text(header(c, u))),
        );
        let row: Vec<_> =
            std::iter::once(ddc_io::xlsx::SheetCell::Num(tb.rows[0].id as f64)).collect();
        let pl = xlsx_in::plan(&e, &tb, u, &tb.cat.title_in(Lang::De), &[head, row]).unwrap();
        assert!(
            pl.ignored_cols.is_empty(),
            "every German header is read back: {:?}",
            pl.ignored_cols
        );
    });
}

/// The keys the schedules, sheets and steel texts use exist in the five bundles of this work.
#[test]
fn the_texts_exist_in_de_es_ar_ja() {
    let keys = [
        "sch.agg_tip",
        "schm.refused",
        "schm.ui.change",
        "steel.type.post_cap",
        "steel.type.dowel_seat",
        "steel.role.screw",
        "steel.role.corbel",
        "sheets.std.iso.title",
        "sheets.std.gost.sheet",
    ];
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
        let c = Catalog::new(lang);
        for k in keys {
            assert!(c.table(lang).get(k).is_some(), "{lang:?}: {k}");
        }
    }
}
