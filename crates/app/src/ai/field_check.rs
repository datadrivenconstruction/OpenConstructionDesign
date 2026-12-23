// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Fields of a create item that the tool does not read: the reply names them, so a model does
//! not take a dropped value for a set one. The keys are what `new_elem` reads per category;
//! `describe_category` lists the same words.
use super::session::Done;
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// Keys every item may carry: the level and a type under its table word.
const EVERY: [&str; 5] = [
    "level",
    "wall_type",
    "slab_type",
    "member_type",
    "comp_type",
];

/// The keys an item of `cat` is read by; `None` for a category this check does not know.
pub(super) fn create_keys(cat: &str) -> Option<&'static [&'static str]> {
    Some(match cat {
        "wall" => &["a", "b", "type", "height", "base_offset", "bulge"],
        "door" | "window" => &["wall", "along", "type", "width", "height", "sill"],
        "floor" => &["type", "offset", "outer", "holes"],
        "room" => &["name", "number", "point", "height", "kind"],
        "column" => &[
            "top_level",
            "type",
            "at",
            "base_offset",
            "top_offset",
            "rotation",
            "structural",
            "top_at",
        ],
        "beam" => &["type", "a", "b"],
        "comp" => &[
            "type",
            "family",
            "values",
            "at",
            "rotation",
            "host",
            "scale",
            "min_clear",
        ],
        "ceiling" => &["type", "height", "outer", "holes"],
        "roof" => &["type", "offset", "overhang", "ring", "slope", "vault"],
        "stair" => &[
            "top_level",
            "origin",
            "angle",
            "shape",
            "left",
            "first",
            "gap",
            "radius",
            "core",
            "turn",
            "top_offset",
            "width",
            "max_riser",
            "landing",
        ],
        "mep" => &[
            "points", "domain", "diameter", "width", "height", "system", "material", "dn",
        ],
        "curtain" => &[
            "name",
            "a",
            "b",
            "base_offset",
            "height",
            "spacing",
            "mullion",
            "spandrel",
            "bulge",
        ],
        _ => return None,
    })
}

/// How many items carry each key the category does not read.
pub(super) fn ignored(cat: &str, items: &[J]) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    let Some(keys) = create_keys(cat) else {
        return found;
    };
    for o in items.iter().filter_map(J::as_object) {
        for k in o
            .keys()
            .filter(|k| !keys.contains(&k.as_str()) && !EVERY.contains(&k.as_str()))
        {
            *found.entry(k.clone()).or_insert(0) += 1;
        }
    }
    found
}

/// `done` with `ignored_fields` in its reply when the items of `a` carry keys that were not read.
pub(super) fn warn(mut done: Done, cat: &str, a: &J) -> Done {
    let Some(items) = a["items"].as_array() else {
        return done;
    };
    let found = ignored(cat, items);
    if found.is_empty() {
        return done;
    }
    let note = json!({
        "cat": cat,
        "fields": found,
        "hint": format!("not created: {cat} reads no such field; describe_category {cat} lists the fields; a parameter is set with update_elements or elem_set"),
    });
    let Some(head) = done.reply.text.trim_end().strip_suffix('}') else {
        return done;
    };
    let text = format!("{head},\"ignored_fields\":{note}}}");
    done.reply.text = text;
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tools_read::category_fields;

    /// The words describe_category names for a create item are the words the check lets through.
    #[test]
    fn every_create_field_the_schema_names_is_read() {
        for cat in [
            "wall", "door", "window", "floor", "room", "column", "beam", "comp", "ceiling", "roof",
            "stair", "mep", "curtain",
        ] {
            let keys = create_keys(cat).unwrap_or_else(|| panic!("{cat}: no keys"));
            for f in category_fields(cat).unwrap()["create"].as_array().unwrap() {
                let word = f
                    .as_str()
                    .unwrap()
                    .split(|c: char| c.is_whitespace() || c == ':' || c == '(')
                    .next()
                    .unwrap();
                // the domain words of a run section name keys of their own
                if ["level", "pipe", "duct/tray", "conduit"].contains(&word) {
                    continue;
                }
                assert!(
                    keys.contains(&word),
                    "{cat}: describe_category names {word}, the check would drop it"
                );
            }
        }
    }

    /// Angles are degrees in every field the sheet names, create or edit.
    #[test]
    fn every_angle_the_sheet_names_is_in_degrees() {
        for cat in [
            "wall", "door", "window", "floor", "room", "column", "beam", "comp", "ceiling", "roof",
            "stair", "mep", "curtain",
        ] {
            let sheet = category_fields(cat).unwrap();
            for part in ["create", "edit"] {
                for f in sheet[part].as_array().unwrap().iter().filter_map(J::as_str) {
                    let low = f.to_lowercase();
                    let angle = ["angle", "rotation", "slope", "lean", "turn"]
                        .iter()
                        .any(|w| low.contains(w));
                    assert!(
                        !angle || low.contains("deg") || low.contains("percent"),
                        "{cat} {part}: {f}"
                    );
                }
            }
        }
    }

    #[test]
    fn unknown_keys_are_counted_per_category() {
        let items = [
            json!({"a": [0, 0], "b": [1, 0], "name": "N", "level": 1}),
            json!({"a": [0, 0], "b": [1, 0], "name": "M", "wall_type": "x"}),
        ];
        let f = ignored("wall", &items);
        assert_eq!(f.len(), 1);
        assert_eq!(f["name"], 2);
        assert!(
            ignored("grid", &items).is_empty(),
            "a category the check does not know is not judged"
        );
    }
}
