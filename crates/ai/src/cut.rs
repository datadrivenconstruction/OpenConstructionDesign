// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Twin: the tests of the JSON cut without the cut itself.

#[cfg(test)]
mod tests {
    use serde_json::{json, Value as J};

    fn chars(s: &str) -> usize {
        s.chars().count()
    }

    /// Without the fix the cut is the plain one of the conversation.
    fn cut_json(s: &str, max: usize) -> Option<String> {
        Some(crate::convo::cap_chars(s.to_string(), max))
    }

    fn read(s: &str, max: usize) -> J {
        let out = cut_json(s, max).expect("json");
        assert!(chars(&out) <= max, "{max}: {out}");
        assert_eq!(out.matches("\"cut\":{").count(), 1, "{out}");
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{max}: {e}: {out}"))
    }

    /// A page as `fmt::page` writes it, with the fields tools append behind it.
    fn page() -> String {
        let rows: Vec<J> = (0..40)
            .map(|i| json!([format!("wall:{i}"), "a \"quoted\", [b] {c} \\ \u{044f}"]))
            .collect();
        format!(
            "{{\"untrusted\":\"data\",\"set\":\"s1\",\"total\":100,\"cols\":[\"ref\",\"name\"],\"rows\":{},\
             \"next\":\"s1@40\",\"warnings\":[\"2 meshes were not converted\"],\"critic\":\"check the stair\"}}",
            J::from(rows)
        )
    }

    #[test]
    fn rows_give_way_and_the_cursor_points_at_the_first_one_cut() {
        for max in 500..1500 {
            let v = read(&page(), max);
            let kept = v["rows"].as_array().unwrap().len();
            assert!(kept < 40, "{v}");
            assert_eq!(v["next"], format!("s1@{kept}"), "{v}");
            assert_eq!(v["warnings"][0], "2 meshes were not converted", "{v}");
            assert_eq!(v["critic"], "check the stair", "{v}");
            assert_eq!(v["untrusted"], "data");
        }
    }

    #[test]
    fn an_offset_cursor_and_a_counted_list_follow_the_cut() {
        let hits: Vec<J> = (0..30)
            .map(|i| json!({"ref": format!("door:{i}"), "d": 1.25}))
            .collect();
        let s =
            json!({"total": 90, "returned": 30, "more": 60, "hits": hits, "next": {"offset": 30}})
                .to_string();
        let v = read(&s, 400);
        let kept = v["hits"].as_array().unwrap().len() as u64;
        assert_eq!(v["next"]["offset"], json!(kept), "{v}");
        assert_eq!(v["returned"], json!(kept), "{v}");
        assert_eq!(v["more"], json!(90 - kept), "{v}");
        let s = json!({"levels": (0..50).map(|i| format!("Level {i}")).collect::<Vec<_>>()})
            .to_string();
        let v = read(&s, 300);
        assert_eq!(
            v["levels_more"],
            json!(50 - v["levels"].as_array().unwrap().len()),
            "{v}"
        );
    }

    #[test]
    fn a_huge_text_is_shortened_not_dropped() {
        let s = json!({"item": 1, "text": "\u{044f}".repeat(5000)}).to_string();
        let v = read(&s, 600);
        let text = v["text"].as_str().unwrap();
        assert!(
            text.starts_with('\u{044f}') && text.ends_with("chars cut]"),
            "{v}"
        );
        assert_eq!(v["item"], 1);
        assert_eq!(v["cut"]["shortened"], json!(["text"]));
    }

    #[test]
    fn a_second_cut_adds_up_and_keeps_the_cursor() {
        let first = cut_json(&page(), 1500).unwrap();
        let v = read(&first, 500);
        assert_eq!(
            v["next"],
            format!("s1@{}", v["rows"].as_array().unwrap().len()),
            "{v}"
        );
        let once: J = serde_json::from_str(&first).unwrap();
        assert!(
            v["cut"]["chars_left_out"].as_u64() > once["cut"]["chars_left_out"].as_u64(),
            "{v}"
        );
    }

    #[test]
    fn the_note_of_a_refusal_stays() {
        let s = json!({"refused": {"why": "x".repeat(3000)}, "note": "change course"}).to_string();
        assert_eq!(read(&s, 500)["note"], "change course");
    }

    #[test]
    fn an_array_is_cut_by_items_and_text_is_left_to_the_caller() {
        let full = J::from(vec!["abcdefgh"; 100]).to_string();
        let v = read(&full, 300);
        assert!(
            v.as_array().unwrap().last().unwrap()["cut"].is_object(),
            "{v}"
        );
        assert_eq!(cut_json("plain text", 4), None);
        assert_eq!(cut_json("{not json", 4), None);
    }
}
