// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc-element-status/1` read by this client from a live ERP.

use std::path::PathBuf;

use ddc_link::{connect, ClientInfo, MemoryTokens};

// Only the ERP e2e workflow sets ERP_LIVE_LINK (tools/e2e/test_75_element_status.py); elsewhere this test is a no-op.
#[test]
fn live_erp_element_status() {
    let Some(path) = std::env::var_os("ERP_LIVE_LINK").map(PathBuf::from) else {
        eprintln!("ERP_LIVE_LINK unset: no live ERP to read, skipped");
        return;
    };
    let min: usize = std::env::var("ERP_LIVE_EXPECT_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let (linked, _) = connect(&path, &MemoryTokens::new(), &ClientInfo::editor("e2e")).expect("open the .ddclink");
    let book = linked.client.element_status(&linked.project_id).expect("element status from the ERP");
    assert!(book.by_key.len() >= min, "{} elements, expected at least {min}", book.by_key.len());
    for (key, e) in &book.by_key {
        assert!(!key.is_empty() && *key == e.key, "key {key:?}");
        if let Some(c) = &e.cost {
            assert!(e.cost_value().is_some(), "{key}: cost {c:?} does not parse");
        }
        if e.url.is_some() {
            assert!(e.open_url(&linked.erp.base).is_some(), "{key}: url {:?} not opened", e.url);
        }
    }
    eprintln!("live ERP: {} elements", book.by_key.len());
}
