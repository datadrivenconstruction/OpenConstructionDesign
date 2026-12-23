// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lengths, areas and volumes for tool hints in the project's units and the UI language.
//! Thin wrappers over the `units` `*_lang` formatters, which already pick the Russian or the
//! English separators and unit symbols.

use crate::units::{display_length_lang, fmt_area_in_lang, fmt_volume_auto, Units};

/// Length with its unit: «6 000 mm in Russian form» / `6,000 mm` / feet-inches.
// display_length_lang already writes the English style; a second pass made 6,000 into 6.000
pub fn len(m: f64, ru: bool, u: Units) -> String {
    display_length_lang(m, u, crate::units::lang_of(ru))
}

/// Area with its unit: «12,35 m2 in Russian form» / `12.35 m²` / `ft²`.
pub fn area(m2: f64, ru: bool, u: Units) -> String {
    fmt_area_in_lang(m2, u, crate::units::lang_of(ru))
}

/// Volume with its unit: «1,234 m3 in Russian form» / `1.234 m³` / `ft³`; a small one in L, cm³ or in³.
pub fn vol(m3: f64, ru: bool, u: Units) -> String {
    fmt_volume_auto(m3, u, crate::units::precision().1, crate::units::lang_of(ru))
}

/// The UI language for the `*_ui` helpers: any of the locales, so a German panel shows
/// "1,500 m³" beside its "3.000 mm" and never an English "1.500".
fn ui_lang() -> ddc_ui::Lang {
    crate::flag_lang(crate::ui_is_ru())
}

/// Area in the active project units and the current UI language.
pub fn area_ui(m2: f64) -> String {
    fmt_area_in_lang(m2, crate::units::active_units(), ui_lang())
}

/// Volume in the active project units and the current UI language.
pub fn vol_ui(m3: f64) -> String {
    fmt_volume_auto(m3, crate::units::active_units(), crate::units::precision().1, ui_lang())
}

/// One decimal count for a block that lists areas and volumes together: the finer of the two
/// user precisions, at most two, so "4.00 m²" sits above "12.00 m³".
pub fn summary_decimals() -> usize {
    let (a, v) = crate::units::precision();
    a.max(v).min(2)
}

/// Area with `d` decimals in the active units and UI language.
pub fn area_ui_d(m2: f64, d: usize) -> String {
    area_d(m2, d, ui_lang(), crate::units::active_units())
}

/// Volume with `d` decimals in the active units and UI language.
pub fn vol_ui_d(m3: f64, d: usize) -> String {
    vol_d(m3, d, ui_lang(), crate::units::active_units())
}

// the formatters already follow `ru` (number style and symbols): no `loc` pass on top
fn area_d(m2: f64, d: usize, lang: impl crate::doc_lang::AsLang, u: Units) -> String {
    crate::units::fmt_area_lang(m2, u, d, false, lang.lang())
}

fn vol_d(m3: f64, d: usize, lang: impl crate::doc_lang::AsLang, u: Units) -> String {
    fmt_volume_auto(m3, u, d, lang.lang())
}

/// A summed length (members, runs) with `d` decimals: metres, or feet in an imperial project.
pub fn len_sum_ui_d(m: f64, d: usize) -> String {
    let lang = ui_lang();
    match crate::units::active_units() {
        Units::Metric => format!("{}\u{a0}{}", crate::units::fmt_num_lang(m, d, lang), crate::tr_str_in(lang, "unit_fmt.unit.m")),
        Units::Imperial => format!("{}\u{a0}ft", crate::units::fmt_num_en(m / crate::units::FOOT, d)),
    }
}

/// A mass with `d` decimals: kg below a tonne, t above; lb in an imperial project.
pub fn mass_ui_d(kg: f64, d: usize) -> String {
    let lang = ui_lang();
    let n = |v: f64| crate::units::fmt_num_lang(v, d, lang);
    match crate::units::active_units() {
        Units::Metric if kg >= 1000.0 => format!("{}\u{a0}{}", n(kg / 1000.0), crate::tr_str_in(lang, "unit_fmt.unit.t")),
        Units::Metric => format!("{}\u{a0}{}", n(kg), crate::tr_str_in(lang, "unit_fmt.unit.kg")),
        Units::Imperial => format!("{}\u{a0}lb", crate::units::fmt_num_en(kg / 0.453_592_37, d)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_area_and_volume_share_decimals() {
        let d = summary_decimals();
        let a = area_ui_d(4.0, d);
        let v = vol_ui_d(12.0, d);
        let dec = |s: &str| {
            let num = s.split('\u{a0}').next().unwrap_or("");
            num.rsplit_once(['.', ','])
                .map_or(0, |(_, f)| f.chars().filter(char::is_ascii_digit).count())
        };
        assert_eq!(dec(&a), dec(&v), "{a} vs {v}");
    }

    #[test]
    fn summary_shows_at_most_two_decimals() {
        assert!(summary_decimals() <= 2);
        let s = area_ui_d(4.0, summary_decimals());
        let num = s.split('\u{a0}').next().unwrap_or("");
        let frac = num.rsplit_once(['.', ',']).map_or(0, |(_, f)| f.len());
        assert!(frac <= 2, "{s}");
    }

    #[test]
    fn summary_large_values_keep_one_number_style() {
        let m = Units::Metric;
        assert_eq!(area_d(1234.5, 3, false, m), "1,234.500\u{a0}m\u{b2}");
        assert_eq!(vol_d(1234.5, 3, false, m), "1,234.500\u{a0}m\u{b3}");
        assert_eq!(area_d(1234.5, 3, true, m), "1\u{a0}234,500\u{a0}\u{43c}\u{b2}");
        assert_eq!(vol_d(1234.5, 3, true, m), "1\u{a0}234,500\u{a0}\u{43c}\u{b3}");
    }

    #[test]
    fn layer_volume_follows_ui_lang() {
        let en = vol(0.123, false, Units::Metric);
        let ru = vol(0.123, true, Units::Metric);
        assert_eq!(en, "0.123\u{a0}m\u{b3}");
        assert!(ru.contains('\u{43c}'));
    }

    #[test]
    fn area_and_volume_en_vs_ru_explicit_lang() {
        assert_eq!(area(12.5, false, Units::Metric), "12.50\u{a0}m\u{b2}");
        assert_eq!(vol(1234.5, false, Units::Metric), "1,234.500\u{a0}m\u{b3}");
        assert_eq!(area(12.5, true, Units::Metric), "12,50\u{a0}\u{43c}\u{b2}");
        assert_eq!(vol(1.0, true, Units::Metric), "1,000\u{a0}\u{43c}\u{b3}");
    }

    #[test]
    fn panel_area_and_volume_use_the_decimal_mark_of_the_interface() {
        crate::units::set_active_units(Units::Metric);
        let cases = [(ddc_ui::Lang::De, ',', '.'), (ddc_ui::Lang::Es, ',', '.'), (ddc_ui::Lang::En, '.', ',')];
        for (lang, mark, wrong) in cases {
            let shown = crate::with_test_locale(lang, || {
                [area_ui(12.5), vol_ui(1.5), area_ui_d(12.5, 2), vol_ui_d(1.5, 2)]
            });
            for s in &shown {
                let num = s.split('\u{a0}').next().unwrap_or("");
                assert!(num.contains(mark) && !num.contains(wrong), "{lang:?}: {s}");
            }
        }
    }

    #[test]
    fn english_units_have_no_cyrillic() {
        for s in [
            len(6.0, false, Units::Metric),
            len(0.25, false, Units::Metric),
            area(12.5, false, Units::Metric),
            vol(1.234, false, Units::Metric),
        ] {
            assert!(!s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)), "{s}");
        }
        assert_eq!(len(6.0, false, Units::Metric), "6,000\u{a0}mm");
        assert_eq!(len(6.0, true, Units::Metric), "6\u{a0}000\u{a0}\u{43c}\u{43c}");
        assert_eq!(len(0.25, false, Units::Metric), "250\u{a0}mm");
    }
}
