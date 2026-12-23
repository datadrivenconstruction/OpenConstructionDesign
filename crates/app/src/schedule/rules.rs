// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one rule of what a schedule column is: it decides, for every output (window, group
//! subtotals, .xlsx, .csv, clipboard, sheets, the assistant's sums), whether the column is added up.
//! A quantity is summed; a size, a reference number or a rate is never summed.

use super::{Col, Kind};
use crate::units::Units;

/// Integer reference columns (number, wall, curtain wall): not quantities.
pub const REFS: [&str; 3] = ["id", "wall", "cw"];

/// Sizes and offsets of one element: a sum of widths, heights or thicknesses says nothing, unlike
/// a sum of lengths, perimeters, areas or volumes.
pub const SIZES: [&str; 9] = ["h", "th", "w", "sill", "along", "top", "base", "riser", "tread"];

/// Words of the same kind in the assistant's and the table's own field names.
const SIZE_WORDS: [&str; 7] = ["width", "height", "thickness", "depth", "diameter", "elevation", "offset"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Text,
    /// Count, length, area, volume, mass: added up.
    Quantity,
    /// Width, height, thickness, offset: min and max make sense, a sum does not.
    Size,
    /// Number of an element or of the one it sits in.
    Reference,
    /// Percent, price, coefficient or formula result.
    Rate,
}

pub fn role(key: &str, kind: Kind) -> Role {
    if REFS.contains(&key) {
        return Role::Reference;
    }
    match kind {
        Kind::Text => Role::Text,
        Kind::Len if SIZES.contains(&key) => Role::Size,
        Kind::Pct | Kind::Num => Role::Rate,
        _ => Role::Quantity,
    }
}

pub fn role_of(c: &Col) -> Role {
    role(&c.key, c.kind)
}

/// Whether the column is added up in totals and subtotals.
pub fn additive(c: &Col) -> bool {
    role_of(c) == Role::Quantity
}

/// The same rule for a field the assistant names (`volume`, `width`, `id`, a property).
pub fn field_sums(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    !(REFS.contains(&n.as_str())
        || SIZES.contains(&n.as_str())
        || SIZE_WORDS.iter().any(|w| n == *w || n.starts_with(&format!("{w}_")) || n.ends_with(&format!("_{w}")))
        || matches!(n.as_str(), "mark" | "number" | "ref" | "level" | "lvl"))
}

/// Number format of an exported column: whole mm, counts, area and volume at the project's
/// decimals (0.01 m2 and 0.001 m3 by default), feet to 0.001, percent to 0.1. Values are written
/// exactly and only shown rounded, so a total is the sum of the exact values.
pub fn number_format(kind: Kind, u: Units) -> String {
    let (ad, vd) = crate::units::precision();
    let zeros = |d: usize| format!("0.{}", "0".repeat(d));
    match kind {
        Kind::Int => "0".into(),
        Kind::Len if u == Units::Metric => "0".into(),
        Kind::Len => "0.000".into(),
        Kind::Area if ad > 0 => zeros(ad),
        Kind::Vol if vd > 0 => zeros(vd),
        Kind::Pct => "0.0".into(),
        _ => String::new(),
    }
}

/// [`number_format`] as the exports write it: a volume the project's decimals would show as zero
/// gets more of them.
pub fn export_format(kind: Kind, u: Units) -> String {
    match kind {
        Kind::Vol => super::vol_format(crate::units::precision().1),
        _ => number_format(kind, u),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::{col, Edit};

    #[test]
    fn quantities_are_summed_and_sizes_refs_and_rates_are_not() {
        let c = |k: &str, kind| col(k, k, kind, Edit::No);
        assert!(additive(&c("area", Kind::Area)));
        assert!(additive(&c("len", Kind::Len)));
        assert!(additive(&c("vol", Kind::Vol)));
        assert!(additive(&c("count", Kind::Int)));
        assert!(additive(&c("mass", Kind::Mass)));
        for k in SIZES {
            assert!(!additive(&c(k, Kind::Len)), "{k}");
            assert_eq!(role(k, Kind::Len), Role::Size);
        }
        assert_eq!(role("id", Kind::Int), Role::Reference);
        assert_eq!(role("price", Kind::Num), Role::Rate);
        assert_eq!(role("pct", Kind::Pct), Role::Rate);
        assert_eq!(role("name", Kind::Text), Role::Text);
    }

    #[test]
    fn the_assistant_sums_quantities_only() {
        for f in ["volume", "area", "length", "count", "Net_Area"] {
            assert!(field_sums(f), "{f}");
        }
        for f in ["id", "w", "width", "Height", "wall_thickness", "mark", "level", "sill"] {
            assert!(!field_sums(f), "{f}");
        }
    }

    #[test]
    fn export_formats_follow_the_unit_and_the_project_decimals() {
        let (ad, vd) = crate::units::precision();
        assert_eq!(number_format(Kind::Len, Units::Metric), "0");
        assert_eq!(number_format(Kind::Len, Units::Imperial), "0.000");
        assert_eq!(number_format(Kind::Int, Units::Metric), "0");
        assert_eq!(number_format(Kind::Text, Units::Metric), "");
        assert_eq!(number_format(Kind::Area, Units::Metric).matches('0').count(), if ad > 0 { 1 + ad } else { 0 });
        assert_eq!(number_format(Kind::Vol, Units::Metric).matches('0').count(), if vd > 0 { 1 + vd } else { 0 });
    }
}
