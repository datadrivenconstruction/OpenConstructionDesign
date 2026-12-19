// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The row digest that `apply_and_check` keeps instead of the whole model as text: it sees what the
//! dump sees, ignores the order of rows and notices a changed cell.

use crate::e2e_ai_common::NOT_MODEL;
use crate::e2e_common::{digest_except, dump_except};
use ddc_app::editor::Editor;

#[test]
fn the_digest_sees_every_row_the_dump_sees_and_a_changed_cell() {
    let ed = Editor::new_in_memory().unwrap();
    let db = ed.model.sql();
    db.execute_batch(
        "CREATE TABLE probe_a(x); CREATE TABLE probe_b(x); CREATE TABLE probe_empty(x);
         INSERT INTO probe_a VALUES (1), (2); INSERT INTO probe_b VALUES (2), (1);",
    )
    .unwrap();
    let digest = |m| digest_except(m, NOT_MODEL, true);
    let d = digest(&ed.model);
    let sizes: Vec<_> = d.iter().map(|t| (t.0.clone(), t.1)).collect();
    let dumped: Vec<_> = dump_except(&ed.model, NOT_MODEL).into_iter().map(|t| (t.0, t.1.len())).collect();
    assert_eq!(sizes, dumped, "the digest and the dump list the same tables with the same rows");
    let of = |name: &str| d.iter().find(|t| t.0 == name).cloned();
    assert_eq!(of("probe_a").unwrap().1, 2);
    assert_eq!(of("probe_a"), of("probe_b").map(|b| ("probe_a".to_string(), b.1, b.2)), "the order of rows does not matter");
    assert!(of("probe_empty").is_none(), "an empty table is left out, as in the dump");
    db.execute("UPDATE probe_a SET x = 3 WHERE x = 2", []).unwrap();
    let after = digest(&ed.model);
    let find = |v: &[(String, usize, u64)], n: &str| v.iter().find(|t| t.0 == n).cloned();
    assert_ne!(find(&after, "probe_a"), of("probe_a"), "a changed cell changes the digest");
    assert_eq!(find(&after, "probe_b"), of("probe_b"), "other tables keep theirs");
}
