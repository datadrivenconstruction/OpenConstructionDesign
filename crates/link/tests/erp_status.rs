// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! ERP → editor feedback `ddc-element-status/1`: paging, contract checks, 4D state, safe links.

use std::path::PathBuf;

use ddc_link::mock::MockErp;
use ddc_link::{connect, BuildState, ClientInfo, ElementStatus, LinkError, MemoryTokens, WorkStatus};
use serde_json::json;

fn linked(erp: &MockErp, name: &str) -> ddc_link::Linked {
    let dir: PathBuf = std::env::temp_dir().join(format!("ddc_status_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("p.ddclink");
    std::fs::write(&f, erp.link_file("new", None)).unwrap();
    connect(&f, &MemoryTokens::new(), &ClientInfo::editor("0.0.1-test")).unwrap().0
}

fn elem(i: usize) -> serde_json::Value {
    json!({"key": format!("wall/{i}"), "status": "in_progress", "progress": "40.5",
           "planned_start": "2027-03-01", "planned_finish": "2027-03-10", "actual_start": "2027-03-02",
           "actual_finish": null, "cost": format!("{i}.25"),
           "activities": [{"id": "a1", "name": "Walls level 1"}], "url": format!("/projects/p/elements?key=wall%2F{i}")})
}

#[test]
fn status_pages_join_into_one_book_without_duplicates() {
    let erp = MockErp::start();
    let l = linked(&erp, "pages");
    {
        let mut s = erp.state();
        s.statuses = (0..12).map(elem).collect();
        s.statuses.push(elem(3)); // the ERP repeats a key: last entry wins, no duplicate
        s.status_limit = Some(5);
    }
    let book = l.client.element_status(&l.project_id).unwrap();
    assert_eq!(book.by_key.len(), 12);
    assert_eq!(book.currency, "EUR");
    assert_eq!(book.schedule_start.as_deref(), Some("2027-03-01"));
    let w = book.get("wall/7").unwrap();
    assert_eq!((w.status, w.cost_value(), w.activities.len()), (WorkStatus::InProgress, Some(7.25), 1));
    assert_eq!(book.cost_range(), Some((0.25, 11.25)));
    assert_eq!(book.date_range(), Some(("2027-03-01".to_string(), "2027-03-10".to_string())));
    let e = erp.state().contract_errors.clone();
    assert!(e.is_empty(), "{e:#?}");
    let pages = erp.state().requests.iter().filter(|r| r.path.contains("/element-status")).count();
    assert_eq!(pages, 3, "13 items in pages of 5");
}

#[test]
fn an_erp_without_the_route_is_not_found_and_an_empty_project_is_an_empty_book() {
    let erp = MockErp::start();
    let l = linked(&erp, "empty");
    let book = l.client.element_status(&l.project_id).unwrap();
    assert!(book.by_key.is_empty() && book.cost_range().is_none() && book.date_range().is_none());
    erp.state().no_status = true;
    assert!(matches!(l.client.element_status(&l.project_id), Err(LinkError::NotFound(_))));
}

fn st(status: WorkStatus, ps: Option<&str>, pf: Option<&str>, a_s: Option<&str>, af: Option<&str>) -> ElementStatus {
    let o = |x: Option<&str>| x.map(String::from);
    ElementStatus {
        key: "k".into(),
        status,
        progress: None,
        planned_start: o(ps),
        planned_finish: o(pf),
        actual_start: o(a_s),
        actual_finish: o(af),
        cost: None,
        activities: vec![],
        url: None,
    }
}

#[test]
fn state_on_a_day_prefers_actual_dates() {
    use BuildState::*;
    let planned = st(WorkStatus::NotStarted, Some("2027-03-05"), Some("2027-03-10"), None, None);
    assert_eq!(planned.state_on("2027-03-04"), Future);
    assert_eq!(planned.state_on("2027-03-05"), UnderConstruction);
    assert_eq!(planned.state_on("2027-03-10"), Built);
    // started early, finished late
    let real = st(WorkStatus::Done, Some("2027-03-05"), Some("2027-03-10"), Some("2027-03-01"), Some("2027-03-20"));
    assert_eq!(real.state_on("2027-03-02"), UnderConstruction);
    assert_eq!(real.state_on("2027-03-15"), UnderConstruction);
    assert_eq!(real.state_on("2027-03-20"), Built);
    assert_eq!(st(WorkStatus::Done, None, None, None, None).state_on("2000-01-01"), Built);
    assert_eq!(st(WorkStatus::OnHold, None, None, None, None).state_on("2000-01-01"), Unknown);
    assert_eq!(st(WorkStatus::NotStarted, None, Some("2027-03-10"), None, None).state_on("2027-03-01"), Future);
}

#[test]
fn open_in_erp_only_for_paths_inside_the_erp() {
    let mut e = st(WorkStatus::Done, None, None, None, None);
    assert_eq!(e.open_url("https://erp.example/"), None);
    e.url = Some("/projects/p/elements?key=wall%2F7".into());
    assert_eq!(e.open_url("https://erp.example/").as_deref(), Some("https://erp.example/projects/p/elements?key=wall%2F7"));
    for bad in ["https://evil.example/x", "//evil.example/x", "/a/../../x", "/a\\b", "/a b", "relative", "/a\n", "javascript:alert(1)"] {
        e.url = Some(bad.into());
        assert_eq!(e.open_url("https://erp.example"), None, "{bad}");
    }
}

#[test]
fn a_page_for_another_project_or_schema_is_refused() {
    let erp = MockErp::start();
    let l = linked(&erp, "foreign");
    // the mock answers for its own project only; any other id is a 404, never another project's data
    assert!(l.client.element_status("00000000-0000-0000-0000-000000000000").is_err());
    let page: ddc_link::StatusPage = serde_json::from_value(json!({
        "schema": "ddc-element-status/2", "project_id": l.project_id, "as_of": "2027-01-01T00:00:00Z",
        "currency": "", "items": [], "total": 0, "offset": 0, "limit": 1})).unwrap();
    assert_eq!(page.schema, "ddc-element-status/2");
    let bad: Result<ElementStatus, _> = serde_json::from_value(json!({"key": "k", "status": "demolished"}));
    assert!(bad.is_err(), "an unknown status is an error, not a silent default");
}
