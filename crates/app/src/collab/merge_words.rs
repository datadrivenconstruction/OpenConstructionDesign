// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The words of a merge conflict: what differs, and both values in the units of the project.

use ddc_ui::i18n::Catalog;
use serde_json::Value as J;

/// What a column or a group of part rows (`#table`, `#table:key`) is called.
pub(super) fn field(cat: &Catalog, f: &str) -> String {
    if let Some(part) = f.strip_prefix('#') {
        let (table, key) = part.split_once(':').unwrap_or((part, ""));
        return cat.t(match table {
            // a property is called what its author called it
            "prop" if !key.is_empty() => return key.to_string(),
            "wall_type_layer" | "slab_type_layer" => "props.layers",
            "sketch" | "boundary_link" | "wall_profile" => "why.profile",
            t if t.ends_with("_vertex") => "why.profile",
            "elem_phase" => "why.phase",
            "param" | "pparam_val" => "cmd.mgr.params.short",
            _ => "src.field.kids",
        });
    }
    for key in [format!("click.f.{f}"), format!("src.field.{f}")] {
        let t = cat.t(&key);
        if t != key {
            return t;
        }
    }
    // the two ends and the two axes of a position stay apart
    let axis = match f {
        "ax" => Some("X1"),
        "ay" => Some("Y1"),
        "bx" => Some("X2"),
        "by" => Some("Y2"),
        "x" | "px" => Some("X"),
        "y" | "py" => Some("Y"),
        _ => None,
    };
    if let Some(axis) = axis {
        return format!("{} {axis}", cat.t("click.f.along"));
    }
    cat.t(match f {
        "wtype" | "stype" | "mtype" | "ctype" => "click.type",
        "top_level" => "core_tools.ramp.top",
        "base_level" => "why.level",
        "z" | "az" => "click.f.z_start",
        "bz" => "click.f.z_end",
        "points" => "why.profile",
        "vals" => "cmd.mgr.params.short",
        "material" => "doctext.material",
        "angle" => "drawing_kit.angle",
        "system" => "cls.system",
        "note" => "ai.check.info",
        "kind" => "collab_diff.diff.col.group",
        _ => return format!("{} ({f})", cat.t("mat.other")),
    })
}

/// The table whose row a column points at.
fn refers(column: &str) -> Option<&'static str> {
    Some(match column {
        "level" | "top_level" | "base_level" => "level",
        "wtype" => "wall_type",
        "stype" => "slab_type",
        "ctype" => "comp_type",
        "mtype" => "member_type",
        "system" => "mep_system",
        _ => return None,
    })
}

const LENGTHS: &[&str] = &[
    "ax", "ay", "az", "bx", "by", "bz", "x", "y", "z", "px", "py", "height", "width", "thickness", "sill", "along",
    "base_offset", "top_offset", "offset", "offset0", "elevation", "overhang", "fascia", "depth", "w", "h", "wall",
    "insulation", "lining", "landing", "gap", "tread", "max_riser", "start_ext", "end_ext", "bend", "stringer_w",
    "stringer_h", "mansard_h",
];

/// A value of `field` as a person reads it; `name` gives the name of a row of a table.
pub(super) fn value(cat: &Catalog, name: &dyn Fn(&str, i64) -> Option<String>, field: &str, v: &J) -> String {
    let geometry = matches!(v, J::String(s) if s.starts_with('\u{0}'))
        || matches!(v, J::Object(o) if o.contains_key("blob"));
    match field {
        _ if v.is_null() => return "\u{2014}".into(),
        "rings" | "points" => return cat.t("why.profile"),
        "vals" => return cat.t("cmd.mgr.params.short"),
        _ if geometry => return cat.t("why.profile"),
        _ => {}
    }
    if let Some(part) = field.strip_prefix('#') {
        return rows(cat, part, v);
    }
    if let Some(n) = v.as_f64() {
        if let (Some(table), Some(id)) = (refers(field), v.as_i64()) {
            return name(table, id).unwrap_or_else(|| format!("#{id}"));
        }
        if LENGTHS.contains(&field) {
            return length(n);
        }
        match field {
            "rotation" | "angle" => return format!("{}\u{b0}", crate::units::fmt_num(n.to_degrees(), 1)),
            "structural" | "mirror" | "bubbles" => {
                return cat.t(if n == 0.0 { "country.word.no" } else { "country.word.yes" })
            }
            _ => {}
        }
    }
    ddc_model::source::show(v)
}

fn length(m: f64) -> String {
    crate::shell::drawing_kit::fmt_len(m, crate::units::active_units(), crate::ui_is_ru())
}

/// The part rows of one side: the layers of a type as material and thickness, one row by its last
/// value, else how many rows there are.
fn rows(cat: &Catalog, part: &str, v: &J) -> String {
    let (table, key) = part.split_once(':').unwrap_or((part, ""));
    let Some(list) = v.as_array() else {
        return ddc_model::source::show(v);
    };
    if !key.is_empty() {
        // prop is (kind, ref, key, value, ..)
        let at = if table == "prop" { list.get(3) } else { list.last() };
        return at.map_or_else(String::new, |x| value(cat, &|_, _| None, "", x));
    }
    if matches!(table, "wall_type_layer" | "slab_type_layer") {
        let mut layers: Vec<Vec<J>> = list.iter().filter_map(|r| serde_json::from_str(r.as_str()?).ok()).collect();
        layers.sort_by_key(|r| r.get(1).and_then(J::as_i64));
        let one = |r: &Vec<J>| {
            let material = r.get(2).and_then(J::as_str).unwrap_or_default();
            format!("{material} {}", r.get(3).and_then(J::as_f64).map_or_else(String::new, length))
        };
        return layers.iter().map(one).collect::<Vec<_>>().join(", ");
    }
    list.len().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::i18n::Lang;

    #[test]
    fn a_conflict_is_told_in_words_and_project_units() {
        let cat = Catalog::new(Lang::De);
        for column in [
            "name", "level", "wtype", "ax", "base_offset", "height", "offset0", "along", "width", "sill", "stype",
            "top_level", "mtype", "rotation", "number", "material",
        ] {
            let said = field(&cat, column);
            assert!(said != column && !said.contains('.'), "{column}: {said}");
        }
        assert_eq!(field(&cat, "thickness"), cat.t("click.f.thickness"));
        assert_eq!(field(&cat, "#prop:Fire rating"), "Fire rating");
        assert_eq!(field(&cat, "#slab_vertex"), cat.t("why.profile"));
        assert_eq!(field(&cat, "zz_q"), format!("{} (zz_q)", cat.t("mat.other")));
        let name = |t: &str, id: i64| (t == "level" && id == 2).then(|| "Roof".to_string());
        let thick = value(&cat, &name, "thickness", &J::from(0.25));
        assert!(thick.ends_with("mm") && thick.contains("250"), "{thick}");
        assert_eq!(value(&cat, &name, "level", &J::from(2)), "Roof");
        assert_eq!(value(&cat, &name, "level", &J::from(9)), "#9");
        assert!(value(&cat, &name, "rotation", &J::from(std::f64::consts::PI)).starts_with("180"));
        let layers = serde_json::json!(["[1,1,\"Plaster\",0.015]", "[1,0,\"Brick\",0.25]"]);
        let said = value(&cat, &name, "#wall_type_layer", &layers);
        assert!(said.starts_with("Brick 250") && said.contains("Plaster 15"), "{said}");
    }

    #[test]
    fn two_fields_of_one_conflict_are_told_apart() {
        let cat = ddc_ui::Catalog::new(Lang::En);
        for (a, b) in [("ax", "bx"), ("ax", "ay"), ("zz_one", "zz_two")] {
            assert_ne!(super::field(&cat, a), super::field(&cat, b), "{a} {b}");
        }
    }
}
