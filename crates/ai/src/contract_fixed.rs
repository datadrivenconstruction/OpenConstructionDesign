// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Phrases of `contract` that tests fix word for word, and those tests.

pub(crate) fn rename(bad: &str, good: &str) -> String {
    format!("rename field {bad} to {good}")
}

pub(crate) fn missing(field: &str) -> String {
    format!("add the required field {field}")
}

#[cfg(test)]
mod tests {
    use crate::contract::{repair, Repair};
    use crate::schema::{arr, enum_, num, obj, opt, str_, Schema};
    use serde_json::{json, Value as J};

    fn schema() -> Schema {
        obj(vec![
            ("cat", enum_(&["wall", "door", "window"])),
            (
                "items",
                arr(obj(vec![("height", opt(num())), ("name", opt(str_()))])),
            ),
        ])
    }

    fn check(args: J) -> (String, Repair) {
        let err = schema().validate(&args).unwrap_err();
        let r = repair(&schema(), &args, &err).expect("a repair");
        if let Some(fixed) = &r.args {
            assert_eq!(
                schema().validate(fixed),
                Ok(()),
                "the suggestion passes: {fixed}"
            );
        }
        (err, r)
    }

    #[test]
    fn a_bad_enum_suggests_the_nearest_value() {
        let (_, r) = check(json!({"cat": "wal", "items": []}));
        assert!(
            r.hint.contains("cat") && r.hint.contains("wall"),
            "{}",
            r.hint
        );
        assert_eq!(r.args, Some(json!({"cat": "wall", "items": []})));
    }

    #[test]
    fn a_misspelled_field_is_renamed_in_place() {
        let (_, r) = check(json!({"cat": "door", "items": [{"heigth": 2.1}]}));
        assert_eq!(r.hint, "rename field heigth to height");
        assert_eq!(
            r.args,
            Some(json!({"cat": "door", "items": [{"height": 2.1}]}))
        );
    }

    #[test]
    fn a_number_in_a_string_and_a_missing_field() {
        let (_, r) = check(json!({"cat": "door", "items": [{"height": "2.1"}]}));
        assert_eq!(
            r.args,
            Some(json!({"cat": "door", "items": [{"height": 2.1}]}))
        );
        let (_, r) = check(json!({"items": []}));
        assert_eq!(r.args, None, "a word of the list is not picked for the caller");
        assert!(r.hint.contains("required field cat: wall, door, window"), "{}", r.hint);
        let (_, r) = check(json!({"cat": "wall"}));
        assert!(r.hint.contains("items (list), like [{\"height\": number, \"name\": \"text\"}]"), "{}", r.hint);
    }
}
