// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Revisions and their differences read from the in-process ERP (`ddc-link` feature `mock-erp`)
//! over the routes it has, without taking the lock or sending anything.

use ddc_app::editor::Editor;
use ddc_app::erp_revisions::fetch::{list, with_cost, with_diff, Cost, Erp, RevStatus};
use ddc_app::link::erp;
use ddc_link::mock::{example_brief, MockErp};
use ddc_link::MemoryTokens;
use serde_json::json;

#[test]
fn revisions_and_differences_come_from_the_erp_without_a_lock() {
    let base = std::env::temp_dir().join(format!("ddc-link-revisions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let erp = MockErp::start();
    let mut brief = example_brief();
    brief["provenance"]["/structure/system"] =
        json!({"status": "confirmed", "sources": [{"kind": "document"}]});
    erp.state().brief = Some(brief);
    let store = MemoryTokens::new();
    let f = base.join("generate.ddclink");
    std::fs::write(&f, erp.link_file("generate", None)).unwrap();
    let o = erp::open_link(&f, &store, &base).unwrap();
    let (mut s, model) = (o.session, o.model.unwrap());
    let r1 = s
        .publish_job(&model, Some("first".into()))
        .unwrap()
        .run(&mut |_| {});
    s.published(&r1);
    let r1 = r1.unwrap();

    // one wall less, published as the second revision
    let edited = s.work.join("model.ddc");
    let mut ed = Editor::new_in_memory().unwrap();
    ed.open_project(&model).unwrap();
    let wall = ed.walls[0].id;
    let key = ed
        .model
        .element_key("wall", wall)
        .unwrap()
        .expect("a keyed wall")
        .0;
    ed.model.delete_wall(wall).unwrap();
    ed.save_project_as(&edited).unwrap();
    drop(ed);
    let r2 = s
        .publish_job(&edited, Some("second".into()))
        .unwrap()
        .run(&mut |_| {});
    s.published(&r2);
    let r2 = r2.unwrap();
    erp.accept(&r1.revision_id);
    s.close().unwrap();

    let before = erp.state().requests.len();
    let (url, project) = (erp.url.clone(), erp.project_id.clone());
    let src = Erp::open(&url, &project, &store)
        .unwrap()
        .expect("the key is kept");
    let revs = list(&src).unwrap();
    assert_eq!(revs.iter().map(|r| r.number).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(
        (revs[0].status, revs[1].status),
        (RevStatus::Shared, RevStatus::Published)
    );
    assert_eq!(revs[0].message.as_deref(), Some("second"));
    let two = with_diff(&src, revs[0].clone()).unwrap();
    assert_eq!(two.revision_id, r2.revision_id);
    assert!(two.removed.as_ref().unwrap().contains(&key), "{two:?}");
    assert_eq!(two.added.as_deref(), Some(&[][..]));
    let first = with_diff(&src, revs[1].clone()).unwrap();
    assert!(first.added.is_none(), "the first revision has no diff.json");
    // what the revision does to the estimate: none in the project yet, then the ERP's own answer
    let cost = |r| match with_cost(&src, r).cost {
        Some(Cost::Told(i)) => i,
        c => panic!("{c:?}"),
    };
    assert!(!cost(two.clone()).estimate);
    let mut doc: serde_json::Value =
        serde_json::from_str(include_str!("../../io/contract/examples/impact.json")).unwrap();
    doc["revision_id"] = json!(r2.revision_id);
    erp.state().impacts.insert(r2.revision_id.clone(), doc);
    let told = cost(two.clone());
    assert_eq!(told.totals.unwrap().after, "900.0000");
    assert_eq!(told.rows[0].unit_rate, "10.0000");
    erp.state().no_impact = true;
    assert_eq!(with_cost(&src, two.clone()).cost, Some(Cost::NoRoute));

    let st = erp.state();
    assert!(st.requests.len() > before);
    assert!(
        st.requests[before..].iter().all(|r| r.method == "GET"),
        "nothing is sent"
    );
    assert!(st.lock.is_none(), "no lock is taken");
    assert!(st.contract_errors.is_empty(), "{:?}", st.contract_errors);
    drop(st);
    // without a key on this computer there is nothing to ask with
    let none = Erp::open(&url, &project, &MemoryTokens::new()).unwrap();
    assert!(none.is_none());
    let _ = std::fs::remove_dir_all(&base);
}
