// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's transform and delete tools take every family the table says takes them by
//! hand, refuse the others with a reason, and one undo restores the rows.

use super::matrix::ctx;
use super::{Cap, Family, FAMILIES};
use crate::ai::session::pure_exec::PureRun;
use crate::editor::Editor;
use ddc_model::{SrcKind, ValueSrc};
use serde_json::{json, Value};

fn rows_of(ed: &Editor, table: &str) -> Vec<String> {
    let mut st = ed.model.sql().prepare(&format!("SELECT * FROM {table} ORDER BY id")).unwrap();
    let n = st.column_count();
    let rows = st
        .query_map([], |r| {
            let v = (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i));
            Ok(format!("{:?}", v.collect::<Result<Vec<_>, _>>()?))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

fn probe(f: &Family, op: &str, cap: Cap<()>, tool: &str, args: impl Fn(&str) -> Value) -> Result<(), String> {
    let mut c = ctx(f.table);
    let target = json!({"refs": [format!("{}:{}", f.table, c.id)]});
    let before = rows_of(&c.ed, f.table);
    let mut r = PureRun::of_editor(&c.ed, &format!("aixf_{}_{op}", f.table));
    let mut a = args(f.table);
    a["target"] = target;
    let o = r.call(tool, &a);
    match cap {
        Cap::No(_) => {
            if !o.is_error || o.text.trim().is_empty() {
                return Err(format!("{op}: the table refuses, the tool answered {}: {}", o.is_error, o.text));
            }
            Ok(())
        }
        Cap::Yes(()) => {
            if o.is_error {
                return Err(format!("{op}: refused: {}", o.text));
            }
            r.apply(&mut c.ed, &ValueSrc::new(SrcKind::Ai, 1_700_000_000)).map_err(|e| format!("{op}: apply: {e:?}"))?;
            if rows_of(&c.ed, f.table) == before {
                return Err(format!("{op}: nothing changed"));
            }
            c.ed.undo();
            if rows_of(&c.ed, f.table) != before {
                return Err(format!("{op}: undo does not restore the rows"));
            }
            Ok(())
        }
    }
}

#[test]
fn the_assistant_transforms_and_deletes_every_family_as_the_table_says() {
    let mut bad = vec![];
    for f in FAMILIES {
        let steps: [(&str, Cap<()>, &str, Value); 6] = [
            ("move", f.xf.mv, "move_elements", json!({"title": "t", "by": [1.5, 0.0, 0.0]})),
            ("copy", f.xf.copy, "copy_elements", json!({"title": "t", "offsets": [[0.0, 3.0]]})),
            ("rotate", f.xf.rotate, "rotate_elements", json!({"title": "t", "center": [0.0, 10.0], "angle": 90.0})),
            ("mirror", f.xf.mirror, "mirror_elements", json!({"title": "t", "a": [0.0, -5.0], "b": [10.0, -5.0], "copy": false})),
            ("array", f.xf.array, "array_elements", json!({"title": "t", "mode": "linear", "count": 2, "step": [0.0, 4.0]})),
            ("delete", f.xf.delete, "delete_elements", json!({"title": "t"})),
        ];
        for (op, cap, tool, base) in steps {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| probe(f, op, cap, tool, |_| base.clone())));
            match run {
                Ok(Ok(())) => {}
                Ok(Err(e)) => bad.push(format!("{}: {e}", f.table)),
                Err(_) => bad.push(format!("{}: {op}: panic", f.table)),
            }
        }
    }
    assert!(bad.is_empty(), "{} gaps:\n{}", bad.len(), bad.join("\n"));
}
