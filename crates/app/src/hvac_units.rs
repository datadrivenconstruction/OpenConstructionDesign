// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Air, water and temperature numbers in the project's unit system. The model always holds
//! metric numbers; only what a person reads or types is converted.

use crate::units::{fmt_num_lang, Units, INCH};
use ddc_model::parse_invariant;
use ddc_ui::i18n::{Catalog, Lang};

/// Cubic metres in a cubic foot, litres in a US gallon, kilograms in a pound.
const FT3_M3: f64 = 0.028_316_846_592;
const GAL_L: f64 = 3.785_411_784;
const LB_KG: f64 = 0.453_592_37;
const FT_M: f64 = 0.3048;

/// How a stored number is shown: `shown = stored * factor + offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HvacUnit {
    factor: f64,
    offset: f64,
    pub decimals: usize,
    key: &'static str,
}

const fn unit(factor: f64, decimals: usize, key: &'static str) -> HvacUnit {
    HvacUnit { factor, offset: 0.0, decimals, key }
}

/// The unit a stored `unit` is shown in.
pub fn of(stored: &str, u: Units) -> HvacUnit {
    let cfm = 1.0 / (FT3_M3 * 60.0);
    match (stored, u) {
        ("m3/h", Units::Metric) => unit(1.0, 0, "mep.unit.air"),
        ("m3/h", Units::Imperial) => unit(cfm, 0, "hvac_units.cfm"),
        ("m3/(h.m2)", Units::Metric) => unit(1.0, 2, "hvac_units.m3hm2"),
        ("m3/(h.m2)", Units::Imperial) => unit(cfm * FT_M * FT_M, 3, "hvac_units.cfmft2"),
        ("l/s", Units::Metric) => unit(1.0, 2, "mep.unit.water"),
        ("l/s", Units::Imperial) => unit(60.0 / GAL_L, 1, "hvac_units.gpm"),
        ("m/s", Units::Metric) => unit(1.0, 2, "hvac_units.ms"),
        ("m/s", Units::Imperial) => unit(60.0 / FT_M, 0, "hvac_units.fpm"),
        ("degC", Units::Metric) => unit(1.0, 1, "hvac_units.degc"),
        ("degC", Units::Imperial) => {
            HvacUnit { offset: 32.0, ..unit(1.8, 1, "hvac_units.degf") }
        }
        ("kg", Units::Metric) => unit(1.0, 2, "hvac_units.kg"),
        ("kg", Units::Imperial) => unit(1.0 / LB_KG, 2, "hvac_units.lb"),
        ("dB(A)", _) => unit(1.0, 0, "hvac_units.dba"),
        ("W", _) => unit(1.0, 0, "mep.unit.power"),
        _ => unit(1.0, 0, "hvac_units.gwp"),
    }
}

/// The unit of a system's flow, from its `mep.unit.*` key. Electrical power stays in watts.
pub fn of_flow(unit_key: &str, u: Units) -> HvacUnit {
    let stored = match unit_key {
        "mep.unit.water" => "l/s",
        "mep.unit.power" => "W",
        _ => "m3/h",
    };
    of(stored, u)
}

impl HvacUnit {
    pub fn shown(&self, stored: f64) -> f64 {
        stored * self.factor + self.offset
    }

    /// The number to store for a typed one.
    pub fn stored(&self, shown: f64) -> f64 {
        (shown - self.offset) / self.factor
    }

    pub fn name(&self, cat: &Catalog) -> String {
        cat.t(self.key)
    }

    /// Number in the style of the language, at most `decimals` digits and no closing zeros.
    pub fn num(&self, stored: f64, lang: Lang) -> String {
        let v = self.shown(stored);
        let d = (0..self.decimals)
            .find(|d| {
                let p = 10f64.powi(*d as i32);
                ((v * p).round() / p - v).abs() < 0.5 * 10f64.powi(-(self.decimals as i32))
            })
            .unwrap_or(self.decimals);
        fmt_num_lang(v, d, lang)
    }

    /// A design value with every digit it is stored with. A number that a conversion made endless
    /// is rounded to the safe side of its `bound`, so a limit never reads looser than it is.
    pub fn exact(&self, stored: f64, bound: &str, lang: Lang) -> String {
        if !bound.contains('!') {
            return self.num(stored, lang);
        }
        let v = self.shown(stored);
        if let Some(d) = digits(v) {
            return fmt_num_lang(v, d, lang);
        }
        let most = self.decimals.max(1);
        let p = 10f64.powi(most as i32);
        let v = match bound {
            ">=" | ">" => (v * p).ceil() / p,
            "<=" | "<" => (v * p).floor() / p,
            _ => (v * p).round() / p,
        };
        fmt_num_lang(v, digits(v).unwrap_or(most), lang)
    }
}

/// Fewest decimals that show `v` completely; `None`: it has more than six.
fn digits(v: f64) -> Option<usize> {
    (0..=6usize).find(|d| {
        let p = 10f64.powi(*d as i32);
        ((v * p).round() / p - v).abs() <= 1e-9 * v.abs().max(1.0)
    })
}

/// Size text of a run ("DN100", "Ø200", "400x200", "400x200 oval") in the project units. A text
/// that is not such a size is left as it is.
pub fn size_text(size: &str, u: Units, cat: &Catalog) -> String {
    if u == Units::Metric {
        return size.to_string();
    }
    if let Some(dn) = size.strip_prefix("DN").and_then(|d| d.parse::<u32>().ok()) {
        return crate::tools::mep_size_label(dn, u, cat);
    }
    let inch = |mm: f64| fmt_num_lang(mm / 1000.0 / INCH, 2, cat.lang);
    let name = cat.t("mep_units.unit.in");
    if let Some(d) = size.strip_prefix('Ø').and_then(parse_invariant) {
        return format!("Ø{}\u{a0}{name}", inch(d));
    }
    let (wh, tail) = match size.split_once(' ') {
        Some((a, b)) => (a, format!(" {b}")),
        None => (size, String::new()),
    };
    let pair = wh.split_once('x').and_then(|(w, h)| Some((parse_invariant(w)?, parse_invariant(h)?)));
    match pair {
        Some((w, h)) => format!("{}x{}\u{a0}{name}{tail}", inch(w), inch(h)),
        None => size.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NB: char = '\u{a0}';

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-3 * b.abs().max(1.0), "{a} {b}");
    }

    #[test]
    fn imperial_numbers_are_the_known_ones() {
        let i = Units::Imperial;
        near(of("m3/h", i).shown(1699.0108), 1000.0);
        near(of("m3/(h.m2)", i).shown(18.288), 1.0);
        near(of("l/s", i).shown(1.0), 15.8503);
        near(of("m/s", i).shown(1.0), 196.8504);
        near(of("degC", i).shown(-40.0), -40.0);
        near(of("degC", i).shown(20.0), 68.0);
        near(of("kg", i).shown(1.0), 2.2046);
    }

    #[test]
    fn what_is_typed_is_what_is_shown_again() {
        for stored in ["m3/h", "m3/(h.m2)", "l/s", "m/s", "degC", "kg", "dB(A)", "GWP", "W"] {
            for u in [Units::Metric, Units::Imperial] {
                let x = of(stored, u);
                for v in [0.0, 0.35, 72.0, 5000.0] {
                    assert!((x.shown(x.stored(v)) - v).abs() < 1e-9, "{stored} {v}");
                }
            }
        }
    }

    #[test]
    fn numbers_follow_the_language_and_drop_closing_zeros() {
        let x = of("degC", Units::Metric);
        assert_eq!(x.num(21.0, Lang::En), "21");
        assert_eq!(x.num(17.5, Lang::En), "17.5");
        assert_eq!(x.num(17.5, Lang::De), "17,5");
        assert_eq!(of("degC", Units::Imperial).num(17.5, Lang::En), "63.5");
    }

    #[test]
    fn duct_and_pipe_sizes_are_shown_in_inches() {
        let en = Catalog::new(Lang::En);
        let i = Units::Imperial;
        assert_eq!(size_text("DN25", i, &en), format!("0.98{NB}in"));
        let (n20, n10) = (fmt_num_lang(20.0, 2, Lang::En), fmt_num_lang(10.0, 2, Lang::En));
        assert_eq!(size_text("Ø254", i, &en), format!("Ø{n10}{NB}in"));
        assert_eq!(size_text("508x254", i, &en), format!("{n20}x{n10}{NB}in"));
        assert!(size_text("508x254 oval", i, &en).ends_with("oval"));
        assert_eq!(size_text("own text", i, &en), "own text");
        for s in ["DN25", "Ø254", "508x254", "508x254 oval"] {
            assert_eq!(size_text(s, Units::Metric, &en), s);
        }
    }
}
