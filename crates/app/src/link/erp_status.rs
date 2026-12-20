// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! ERP feedback in 3D: element colours by work status, by cost, or by build state on a day (4D),
//! and the lines of the element card. Values come from the ERP (`ddc-element-status/1`) and are
//! only shown; nothing here edits them.

use std::collections::HashMap;
use std::sync::Arc;

use ddc_link::{BuildState, ElementStatus, StatusBook, WorkStatus};

use crate::ai::sets::{table_of, Key};
use crate::ai::view_tools::{Bucket, Legend, LegendRow, EMPTY_RGB};

/// `Legend::by` of the ERP tints, so the view can tell them from other colourings.
pub const STATUS_BY: &str = "erp:status";
pub const COST_BY: &str = "erp:cost";
pub const DAY_BY: &str = "erp:4d";

/// Categories with a 3D element and an element key (as in `link::pick`).
const CATS: [&str; 14] = [
    "wall", "door", "curtain", "floor", "room", "mep", "comp", "column", "beam", "ceiling", "imported", "roof", "stair",
    "railing",
];

const STATUS_RGB: [(WorkStatus, u32); 4] = [
    (WorkStatus::Done, 0x2e9e5b),       // design-lint: data
    (WorkStatus::InProgress, 0xe0a21f), // design-lint: data
    (WorkStatus::OnHold, 0xd64545),     // design-lint: data
    (WorkStatus::NotStarted, 0x4a90b8), // design-lint: data
];

const DAY_RGB: [(BuildState, u32); 3] = [
    (BuildState::Built, 0x2e9e5b),             // design-lint: data
    (BuildState::UnderConstruction, 0xe0a21f), // design-lint: data
    (BuildState::Future, 0x9db7d5),            // design-lint: data
];

/// Cost scale, low to high (sequential, one hue).
const COST_RGB: [u32; 5] = [0xdbe8f5, 0x9cc3e6, 0x5b9bd5, 0x2f6fb0, 0x1b4580]; // design-lint: data

/// Model elements by element key: stored keys, else the key the next package mints. `cat_of`
/// refines a category that shares its table (a window is an opening like a door).
pub fn keys_by_element(stored: &HashMap<(String, i64), String>, ids_of: &dyn Fn(&str) -> Vec<i64>, cat_of: &dyn Fn(&'static str, i64) -> &'static str) -> HashMap<String, Key> {
    let mut out = HashMap::new();
    for cat in CATS {
        let table = table_of(cat);
        for id in ids_of(table) {
            let key = stored.get(&(table.to_string(), id)).cloned().unwrap_or_else(|| ddc_model::minted_key(table, id));
            out.insert(key, Key { cat: cat_of(cat, id), id });
        }
    }
    out
}

fn row(value: String, bucket: Bucket, rgb: u32, keys: Vec<Key>) -> LegendRow {
    LegendRow { value, bucket, rgb, keys: Arc::new(keys) }
}

/// Elements of the model the ERP does not know form the last, neutral row.
fn finish(by: &str, mut rows: Vec<LegendRow>, unknown: Vec<Key>) -> Legend {
    rows.retain(|r| !r.keys.is_empty());
    if !unknown.is_empty() {
        rows.push(row(String::new(), Bucket::Empty, EMPTY_RGB, unknown));
    }
    Legend { by: by.to_string(), rows, folded: 0 }
}

fn sorted(mut v: Vec<Key>) -> Vec<Key> {
    v.sort_by_key(|k| (k.cat, k.id));
    v
}

/// Colours by work status; `label` names each status in the user's language.
pub fn status_legend(model: &HashMap<String, Key>, book: &StatusBook, label: &dyn Fn(WorkStatus) -> String) -> Legend {
    let mut by: HashMap<WorkStatus, Vec<Key>> = HashMap::new();
    let mut unknown = vec![];
    for (ek, k) in model {
        match book.get(ek) {
            Some(e) => by.entry(e.status).or_default().push(*k),
            None => unknown.push(*k),
        }
    }
    let rows = STATUS_RGB.iter().map(|(s, rgb)| row(label(*s), Bucket::Value, *rgb, sorted(by.remove(s).unwrap_or_default()))).collect();
    finish(STATUS_BY, rows, sorted(unknown))
}

/// Colours by build state on `day` (`YYYY-MM-DD`), the 4D view over the ERP schedule.
pub fn day_legend(model: &HashMap<String, Key>, book: &StatusBook, day: &str, label: &dyn Fn(BuildState) -> String) -> Legend {
    let mut by: HashMap<BuildState, Vec<Key>> = HashMap::new();
    let mut unknown = vec![];
    for (ek, k) in model {
        match book.get(ek).map(|e| e.state_on(day)) {
            Some(BuildState::Unknown) | None => unknown.push(*k),
            Some(s) => by.entry(s).or_default().push(*k),
        }
    }
    let rows = DAY_RGB.iter().map(|(s, rgb)| row(label(*s), Bucket::Value, *rgb, sorted(by.remove(s).unwrap_or_default()))).collect();
    finish(DAY_BY, rows, sorted(unknown))
}

/// Colours by cost in five equal-count classes (quantiles), so a few very expensive elements do
/// not leave everything else in one colour. `money` formats a bound for the row text.
pub fn cost_legend(model: &HashMap<String, Key>, book: &StatusBook, money: &dyn Fn(f64) -> String) -> Legend {
    let mut priced: Vec<(f64, Key)> = vec![];
    let mut unknown = vec![];
    for (ek, k) in model {
        match book.get(ek).and_then(ElementStatus::cost_value) {
            Some(c) => priced.push((c, *k)),
            None => unknown.push(*k),
        }
    }
    priced.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1.cat, a.1.id).cmp(&(b.1.cat, b.1.id))));
    let n = priced.len();
    let classes = COST_RGB.len().min(n.max(1));
    let mut rows = vec![];
    let mut start = 0;
    for c in 0..classes {
        let mut end = (c + 1) * n / classes;
        // equal costs never straddle two classes
        while end < n && end > start && priced[end].0 == priced[end - 1].0 {
            end += 1;
        }
        if end <= start {
            continue;
        }
        let part = &priced[start..end];
        let (lo, hi) = (part[0].0, part[part.len() - 1].0);
        let text = if lo == hi { money(lo) } else { format!("{} – {}", money(lo), money(hi)) };
        let rgb = COST_RGB[(c * (COST_RGB.len() - 1)) / (classes - 1).max(1)];
        rows.push(row(text, Bucket::Value, rgb, part.iter().map(|p| p.1).collect()));
        start = end;
    }
    finish(COST_BY, rows, sorted(unknown))
}

/// Card lines of one element: (catalog key of the label, value). Empty values are left out.
pub fn card_lines(e: &ElementStatus, currency: &str) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    let mut put = |k: &'static str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.trim().is_empty()) {
            out.push((k, v));
        }
    };
    put("erp_status.progress", e.progress.as_ref().map(|p| format!("{p} %")));
    let span = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (None, None) => None,
        (a, b) => Some(format!("{} → {}", a.as_deref().unwrap_or("…"), b.as_deref().unwrap_or("…"))),
    };
    put("erp_status.planned", span(&e.planned_start, &e.planned_finish));
    put("erp_status.actual", span(&e.actual_start, &e.actual_finish));
    put("erp_status.cost", e.cost.as_ref().map(|c| format!("{c} {currency}").trim().to_string()));
    let acts: Vec<&str> = e.activities.iter().map(|a| a.name.as_str()).filter(|n| !n.trim().is_empty()).collect();
    put("erp_status.activities", (!acts.is_empty()).then(|| acts.join(", ")));
    out
}

/// Catalog key of a status name.
pub fn status_key(s: WorkStatus) -> &'static str {
    match s {
        WorkStatus::NotStarted => "erp_status.not_started",
        WorkStatus::InProgress => "erp_status.in_progress",
        WorkStatus::Done => "erp_status.done",
        WorkStatus::OnHold => "erp_status.on_hold",
    }
}

pub fn state_key(s: BuildState) -> &'static str {
    match s {
        BuildState::Built => "erp_status.built",
        BuildState::UnderConstruction => "erp_status.under_construction",
        BuildState::Future => "erp_status.future",
        BuildState::Unknown => "erp_status.no_dates",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(key: &str, status: WorkStatus, cost: Option<&str>, ps: Option<&str>, pf: Option<&str>) -> ElementStatus {
        ElementStatus {
            key: key.into(),
            status,
            progress: Some("50".into()),
            planned_start: ps.map(String::from),
            planned_finish: pf.map(String::from),
            actual_start: None,
            actual_finish: None,
            cost: cost.map(String::from),
            activities: vec![ddc_link::Activity { id: "a".into(), name: "Walls L1".into() }],
            url: None,
        }
    }

    fn book(items: Vec<ElementStatus>) -> StatusBook {
        StatusBook { by_key: items.into_iter().map(|e| (e.key.clone(), e)).collect(), currency: "EUR".into(), ..Default::default() }
    }

    fn model(n: i64) -> HashMap<String, Key> {
        (1..=n).map(|i| (format!("wall/{i}"), Key { cat: "wall", id: i })).collect()
    }

    fn count(lg: &Legend) -> usize {
        lg.rows.iter().map(|r| r.keys.len()).sum()
    }

    #[test]
    fn status_colours_every_element_once_and_unknown_ones_neutral() {
        let b = book(vec![st("wall/1", WorkStatus::Done, None, None, None), st("wall/2", WorkStatus::InProgress, None, None, None), st("gone/9", WorkStatus::Done, None, None, None)]);
        let lg = status_legend(&model(3), &b, &|s| format!("{s:?}"));
        assert_eq!(lg.by, STATUS_BY);
        assert_eq!(count(&lg), 3, "keys of the ERP not in this model are not counted");
        let names: Vec<&str> = lg.rows.iter().map(|r| r.value.as_str()).collect();
        assert_eq!(names, ["Done", "InProgress", ""]);
        assert_eq!(lg.rows[2].bucket, Bucket::Empty);
        assert_eq!(*lg.rows[2].keys, vec![Key { cat: "wall", id: 3 }]);
    }

    #[test]
    fn day_legend_moves_elements_from_future_to_built() {
        let b = book((1..=4).map(|i| st(&format!("wall/{i}"), WorkStatus::NotStarted, None, Some(&format!("2027-03-0{i}")), Some(&format!("2027-03-0{}", i + 2)))).collect());
        let on = |d: &str| {
            let lg = day_legend(&model(5), &b, d, &|s| format!("{s:?}"));
            lg.rows.iter().map(|r| (r.value.clone(), r.keys.len())).collect::<Vec<_>>()
        };
        assert_eq!(on("2027-02-28"), [("Future".to_string(), 4), (String::new(), 1)]);
        assert_eq!(on("2027-03-04"), [("Built".to_string(), 2), ("UnderConstruction".to_string(), 2), (String::new(), 1)]);
        assert_eq!(on("2027-03-09"), [("Built".to_string(), 4), (String::new(), 1)]);
    }

    #[test]
    fn cost_classes_are_quantiles_and_equal_costs_stay_together() {
        let mut items: Vec<ElementStatus> = (1..=10).map(|i| st(&format!("wall/{i}"), WorkStatus::Done, Some(&format!("{}", i * 100)), None, None)).collect();
        items[9].cost = Some("1000000".into());
        items[1].cost = Some("100".into());
        let lg = cost_legend(&model(11), &book(items), &|x| format!("{x:.0}"));
        assert_eq!(lg.by, COST_BY);
        assert_eq!(count(&lg), 11);
        let priced: Vec<usize> = lg.rows.iter().filter(|r| r.bucket == Bucket::Value).map(|r| r.keys.len()).collect();
        assert_eq!(priced.iter().sum::<usize>(), 10);
        assert!(priced.len() >= 4, "an outlier must not swallow the scale: {priced:?}");
        assert_eq!(lg.rows[0].value, "100", "two equal lowest costs form the first class");
        assert!(lg.rows.iter().filter(|r| r.bucket == Bucket::Value).last().unwrap().value.ends_with("1000000"));
        // a single priced element, and none
        assert_eq!(cost_legend(&model(1), &book(vec![st("wall/1", WorkStatus::Done, Some("5"), None, None)]), &|x| format!("{x}")).rows.len(), 1);
        let none = cost_legend(&model(2), &book(vec![]), &|x| format!("{x}"));
        assert_eq!((none.rows.len(), none.rows[0].bucket), (1, Bucket::Empty));
    }

    #[test]
    fn ten_thousand_elements_with_the_same_cost_are_one_class() {
        let items: Vec<ElementStatus> = (1..=10_000).map(|i| st(&format!("wall/{i}"), WorkStatus::Done, Some("7.5"), None, None)).collect();
        let lg = cost_legend(&model(10_000), &book(items), &|x| format!("{x}"));
        assert_eq!(lg.rows.len(), 1);
        assert_eq!(lg.rows[0].keys.len(), 10_000);
    }

    #[test]
    fn card_lines_skip_what_the_erp_left_empty() {
        let mut e = st("wall/1", WorkStatus::InProgress, Some("1234.50"), Some("2027-03-01"), None);
        let lines = card_lines(&e, "EUR");
        let keys: Vec<&str> = lines.iter().map(|l| l.0).collect();
        assert_eq!(keys, ["erp_status.progress", "erp_status.planned", "erp_status.cost", "erp_status.activities"]);
        assert_eq!(lines[1].1, "2027-03-01 → …");
        assert_eq!(lines[2].1, "1234.50 EUR");
        e.progress = None;
        e.cost = None;
        e.activities.clear();
        e.planned_start = None;
        assert!(card_lines(&e, "").is_empty());
    }

    #[test]
    fn windows_keep_their_own_category() {
        let ids = |t: &str| if t == table_of("door") { vec![1, 2] } else { vec![] };
        let m = keys_by_element(&HashMap::new(), &ids, &|c, id| if c == "door" && id == 2 { "window" } else { c });
        let mut cats: Vec<&str> = m.values().map(|k| k.cat).collect();
        cats.sort();
        assert_eq!(cats, ["door", "window"]);
    }

    #[test]
    fn minted_keys_find_elements_without_a_stored_key() {
        let stored: HashMap<(String, i64), String> = [((table_of("wall").to_string(), 1), "wall/a".to_string())].into();
        let ids = |t: &str| if t == table_of("wall") { vec![1, 2] } else { vec![] };
        let m = keys_by_element(&stored, &ids, &|c, _| c);
        assert_eq!(m.get("wall/a"), Some(&Key { cat: "wall", id: 1 }));
        assert_eq!(m.get(&ddc_model::minted_key(table_of("wall"), 2)), Some(&Key { cat: "wall", id: 2 }));
    }
}
