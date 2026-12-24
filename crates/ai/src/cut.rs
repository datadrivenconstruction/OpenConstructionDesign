// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A JSON answer over the size limit is shortened so that it stays JSON and says what is gone:
//! the biggest lists and texts give way first, small fields (cursor, warnings, critic) stay.

use serde::de::IgnoredAny;
use serde_json::{json, Value as J};

const NOTE: &str = "over the size limit: ask for less or read on from next";
/// Fields that are shortened only when nothing else can give way.
const KEPT: [&str; 13] = [
    "untrusted",
    "set",
    "total",
    "next",
    "warnings",
    "critic",
    "note",
    "picture",
    "omitted",
    "why",
    "brief_check",
    "cols",
    // a total missing from a cut table would read as none
    "counts",
];
/// Arrays a reply pages: what is cut from them is read again from the cursor.
const PAGED: [&str; 2] = ["rows", "hits"];
/// Top-level names listed in the notice.
const NAMED: usize = 12;
/// The shortest a text is cut to: a few characters and the mark.
const TEXT_FLOOR: usize = 24;

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// The raw members of a container: `(key as written, value)`; items have an empty key.
fn split(raw: &str) -> Vec<(&str, &str)> {
    let inner = raw.get(1..raw.len().saturating_sub(1)).unwrap_or_default();
    let object = raw.starts_with('{');
    let (mut out, mut depth, mut string, mut escaped) = (vec![], 0usize, false, false);
    let (mut start, mut colon) = (0, None);
    let mut push = |a: usize, colon: Option<usize>, b: usize| {
        let (key, value) = match colon {
            Some(c) => (inner[a..c].trim(), inner[c + 1..b].trim()),
            None => ("", inner[a..b].trim()),
        };
        if !value.is_empty() {
            out.push((key, value));
        }
    };
    for (at, c) in inner.char_indices() {
        if string {
            string = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' => string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth = depth.saturating_sub(1),
            ':' if object && depth == 0 && colon.is_none() => colon = Some(at),
            ',' if depth == 0 => {
                push(start, colon, at);
                (start, colon) = (at + 1, None);
            }
            _ => {}
        }
    }
    push(start, colon, inner.len());
    out
}

fn name(key: &str) -> String {
    serde_json::from_str(key).unwrap_or_default()
}

fn join(members: &[(String, String)]) -> String {
    let body: Vec<String> = members.iter().map(|(k, v)| format!("{k}:{v}")).collect();
    format!("{{{}}}", body.join(","))
}

/// `raw` in at most `max` characters; `None` when this value cannot get that short.
fn shrink(raw: &str, max: usize) -> Option<String> {
    if chars(raw) <= max {
        return Some(raw.to_string());
    }
    match raw.chars().next()? {
        '"' => shrink_text(raw, max),
        '[' => shrink_list(raw, max),
        '{' => {
            let members = split(raw)
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let out = join(&shrink_members(members, max));
            (chars(&out) <= max).then_some(out)
        }
        _ => None,
    }
}

fn shrink_text(raw: &str, max: usize) -> Option<String> {
    let text: String = serde_json::from_str(raw).ok()?;
    let total = chars(&text);
    let cut_to = |keep: usize| {
        let head: String = text.chars().take(keep).collect();
        J::from(format!("{head}\u{2026}[+{} chars cut]", total - keep)).to_string()
    };
    let (mut lo, mut hi) = (0, total.min(max));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        match chars(&cut_to(mid)) <= max {
            true => lo = mid,
            false => hi = mid - 1,
        }
    }
    Some(cut_to(lo)).filter(|s| chars(s) <= max)
}

/// Whole items from the front. A row is never cut; another first item too long for the room is.
fn shrink_list(raw: &str, max: usize) -> Option<String> {
    let (mut kept, mut used): (Vec<String>, usize) = (vec![], 2);
    for (_, item) in split(raw) {
        let n = chars(item) + usize::from(!kept.is_empty());
        if used + n > max {
            if kept.is_empty() && !item.starts_with('[') {
                kept.extend(shrink(item, max.saturating_sub(2)));
            }
            break;
        }
        used += n;
        kept.push(item.to_string());
    }
    (max >= 2).then(|| format!("[{}]", kept.join(",")))
}

/// The members of an object brought under `max`: every list, text and object above a common
/// size is cut down to it, so the small ones stay whole.
fn shrink_members(mut members: Vec<(String, String)>, max: usize) -> Vec<(String, String)> {
    let overhead = 1 + members.iter().map(|m| chars(&m.0) + 2).sum::<usize>();
    for last in [false, true] {
        // (place, length, the least it can be)
        let cands: Vec<(usize, usize, usize)> = members
            .iter()
            .enumerate()
            .filter(|(_, (k, v))| {
                let k = name(k);
                let kept = KEPT.contains(&k.as_str()) || k.ends_with("_more");
                v.starts_with(['"', '[', '{']) && k != "untrusted" && (last || !kept)
            })
            .map(|(i, (_, v))| {
                let floor = if v.starts_with('"') { TEXT_FLOOR } else { 2 };
                (i, chars(v), chars(v).min(floor))
            })
            .collect();
        let fixed = overhead + members.iter().map(|m| chars(&m.1)).sum::<usize>()
            - cands.iter().map(|c| c.1).sum::<usize>();
        let size =
            |level: usize| fixed + cands.iter().map(|c| c.1.min(level.max(c.2))).sum::<usize>();
        if size(0) > max {
            continue;
        }
        let (mut lo, mut hi) = (0, max);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            match size(mid) <= max {
                true => lo = mid,
                false => hi = mid - 1,
            }
        }
        for (i, len, floor) in cands {
            let room = lo.max(floor);
            if len > room {
                if let Some(v) = shrink(&members[i].1, room) {
                    members[i].1 = v;
                }
            }
        }
        if chars(&join(&members)) <= max {
            return members;
        }
    }
    while members.len() > 1 && chars(&join(&members)) > max {
        members.pop();
    }
    members
}

fn get<'a>(members: &'a [(String, String)], key: &str) -> Option<&'a str> {
    members
        .iter()
        .find(|m| name(&m.0) == key)
        .map(|m| m.1.as_str())
}

fn set(members: &mut Vec<(String, String)>, key: &str, value: J) {
    match members.iter_mut().find(|m| name(&m.0) == key) {
        Some(m) => m.1 = value.to_string(),
        None => members.push((J::from(key).to_string(), value.to_string())),
    }
}

fn value(members: &[(String, String)], key: &str) -> Option<J> {
    get(members, key).and_then(|v| serde_json::from_str(v).ok())
}

/// The cursor of a paged reply moves back to the first row that was cut; any other shortened
/// list counts what it lost in `<key>_more`.
fn count_lost(before: &[(String, String)], after: &mut Vec<(String, String)>) {
    for (key, was) in before.iter().filter(|m| m.1.starts_with('[')) {
        let key = name(key);
        let kept = get(after, &key).map_or(0, |v| split(v).len());
        let lost = split(was).len().saturating_sub(kept) as u64;
        if lost == 0 {
            continue;
        }
        let cursor = PAGED
            .contains(&key.as_str())
            .then(|| cursor_back(after, lost, kept as u64))
            .flatten();
        let more = format!("{key}_more");
        let had = value(after, &more).and_then(|v| v.as_u64());
        if had.is_some() || cursor.is_none() {
            set(after, &more, json!(had.unwrap_or(0) + lost));
        }
        let Some(cursor) = cursor else {
            continue;
        };
        set(after, "next", cursor);
        for (field, up) in [("returned", false), ("more", true)] {
            if let Some(n) = value(after, field).and_then(|v| v.as_u64()) {
                set(
                    after,
                    field,
                    json!(if up { n + lost } else { n.saturating_sub(lost) }),
                );
            }
        }
    }
}

fn cursor_back(m: &[(String, String)], lost: u64, kept: u64) -> Option<J> {
    match value(m, "next") {
        Some(J::String(s)) => {
            let (set, at) = s.split_once('@')?;
            Some(json!(format!(
                "{set}@{}",
                at.parse::<u64>().ok()?.saturating_sub(lost)
            )))
        }
        Some(next) => Some(json!({"offset": next["offset"].as_u64()?.saturating_sub(lost)})),
        None => match (value(m, "set"), value(m, "total").and_then(|v| v.as_u64())) {
            (Some(J::String(s)), Some(total)) if get(m, "cols").is_some() => {
                Some(json!(format!("{s}@{}", total.saturating_sub(lost))))
            }
            _ => {
                value(m, "returned")?;
                let from = value(m, "truncated")
                    .and_then(|t| t["offset"].as_u64())
                    .unwrap_or(0);
                Some(json!({"offset": from + kept}))
            }
        },
    }
}

/// `s` in at most `max` characters when it is a JSON object or array, with `cut` naming what
/// is gone; `None` when it is not JSON. Field order is kept.
pub fn cut_json(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    if !s.starts_with(['{', '[']) || serde_json::from_str::<IgnoredAny>(s).is_err() {
        return None;
    }
    let total = chars(s);
    let nothing = json!({"cut": {"chars_left_out": total}}).to_string();
    let mut members: Vec<(String, String)> = split(s)
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    // an answer cut before keeps one notice that adds up
    let before = value(&members, "cut").unwrap_or_default();
    members.retain(|m| name(&m.0) != "cut");
    let mut reserve = 80 + NOTE.len();
    for _ in 0..8 {
        let Some(room) = max.checked_sub(reserve) else {
            break;
        };
        let (out, mut cut) = if s.starts_with('[') {
            let list = shrink_list(s, room).unwrap_or_else(|| "[]".to_string());
            let left = total.saturating_sub(chars(&list));
            (list, json!({"chars_left_out": left, "note": NOTE}))
        } else {
            let mut after = shrink_members(members.clone(), room);
            let kept_len = chars(&join(&after));
            count_lost(&members, &mut after);
            let mut left_out: Vec<String> = vec![];
            let mut shortened: Vec<String> = vec![];
            for (k, v) in &members {
                let k = name(k);
                match get(&after, &k) {
                    None => left_out.push(k),
                    Some(now)
                        if now != v && !["next", "returned", "more"].contains(&k.as_str()) =>
                    {
                        shortened.push(k)
                    }
                    Some(_) => {}
                }
            }
            let left = chars(&join(&members)).saturating_sub(kept_len) as u64
                + before["chars_left_out"].as_u64().unwrap_or(0);
            let mut cut = json!({"chars_left_out": left, "note": NOTE});
            for (field, mut names) in [("left_out", left_out), ("shortened", shortened)] {
                for old in before[field]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(J::as_str)
                {
                    if !names.iter().any(|n| n == old) {
                        names.push(old.to_string());
                    }
                }
                names.truncate(NAMED);
                if !names.is_empty() {
                    cut[field] = json!(names);
                }
            }
            (join(&after), cut)
        };
        let body = &out[..out.len() - 1];
        let sep = if body.len() > 1 { "," } else { "" };
        let full = match s.starts_with('[') {
            true => format!("{body}{sep}{{\"cut\":{}}}]", cut.take()),
            false => format!("{body}{sep}\"cut\":{}}}", cut.take()),
        };
        let over = chars(&full).saturating_sub(max);
        if over == 0 {
            return Some(full);
        }
        reserve += over;
    }
    Some(nothing)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_element_counts_stay_whole_beside_long_lists() {
        let long = json!(vec!["a warning of some length"; 12]);
        let mut v = json!({"counts": {"doors": 200, "grids": 9, "levels": 10, "roofs": 1, "rooms": 207,
            "shafts": 19, "slabs": 10, "stairs": 9, "walls": 612, "windows": 144}});
        for i in 0..12 {
            v[format!("list{i}")] = long.clone();
        }
        let counts = v["counts"].clone();
        for max in [700, 1000, 1500] {
            assert_eq!(read(&v.to_string(), max)["counts"], counts, "{max}");
            let nested = json!({"project": v.clone(), "ms": 5}).to_string();
            assert_eq!(read(&nested, max)["project"]["counts"], counts, "{max}");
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
