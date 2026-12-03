// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A book exported in any interface language reads back: its total lines are not edits.

use super::*;
use ddc_ui::i18n::Lang;

#[test]
fn total_lines_are_known_in_every_language() {
    for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja] {
        for key in ["sch.total", "sch.group_total"] {
            let line = crate::tr_in(lang, key, &[("n", "12")]);
            assert!(is_total_label(&line), "{lang:?}: {line}");
        }
    }
    assert!(!is_total_label("Summe"));
    assert!(!is_total_label("12"));
}
