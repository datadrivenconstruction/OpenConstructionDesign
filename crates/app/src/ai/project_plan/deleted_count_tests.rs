// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The answer of a tool names as many deleted elements as the model really loses, also when a
//! new element of the same item takes the id of a deleted one. The card agrees with the answer.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::{Limits, Mode, Part};
use ddc_model::{Edit, RowKind};
use rusqlite::types::Value;
use serde_json::{json, Value as J};

use crate::ai::exec::ModelStep;
use crate::ai::rows::ELEMENT_TABLES;
use crate::ai::validate::IssueLevel;
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

const WAIT: Duration = Duration::from_secs(120);

type Key = (String, i64);

/// Every element the card can show, with all cells of its own row.
fn elements(ed: &Editor) -> BTreeMap<Key, String> {
    let mut out = BTreeMap::new();
    for t in ELEMENT_TABLES {
        let mut st = ed.model.sql().prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let id = st.column_index("id").unwrap();
        let rows = st
            .query_map([], |r| {
                let cells = (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>()?;
                Ok((r.get::<_, i64>(id)?, format!("{cells:?}")))
            })
            .unwrap();
        out.extend(rows.map(Result::unwrap).map(|(id, c)| ((t.to_string(), id), c)));
    }
    out
}

/// The elements the steps delete by name; what the steps made is not asked.
fn deletes(steps: &[ModelStep]) -> BTreeSet<Key> {
    let mut out = BTreeSet::new();
    let mut add = |t: &str, id: i64| {
        out.insert((t.to_string(), id));
    };
    for s in steps {
        match s {
            ModelStep::Delete { table, id } => add(table, *id),
            ModelStep::Edits(v) => {
                for e in v {
                    match e {
                        Edit::Delete { table, id } => add(table, *id),
                        Edit::DeleteRoom(id) => add("room", *id),
                        Edit::DeleteColumn(id) => add("col", *id),
                        Edit::DeleteBeam(id) => add("beam", *id),
                        Edit::DeleteCurtain(id) => add("curtain_wall", *id),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

struct Seen {
    name: String,
    answer: i64,
    card: BTreeSet<Key>,
    /// The card shows only the first page of the changes.
    truncated: bool,
    real: BTreeSet<Key>,
    /// Those of `real` whose id stands in the model again, under another element.
    retaken: BTreeSet<Key>,
    /// Deletions of the receipt over the same card.
    receipt: usize,
    /// Deletions the audit line of the item names.
    audit: i64,
    /// Blocks before "Allow large", with their numbers.
    gate: Vec<String>,
}

impl Seen {
    fn right(&self) -> bool {
        self.answer == self.real.len() as i64 && (self.truncated || self.card == self.real)
    }

    fn line(&self) -> String {
        format!(
            "{}: answer {}, card {}{}, real {}, of them retaken {}\n  gate: {:?}\n  card {:?}\n  real {:?}\n  retaken {:?}",
            self.name,
            self.answer,
            self.card.len(),
            if self.truncated { " (first page)" } else { "" },
            self.real.len(),
            self.retaken.len(),
            self.gate,
            self.card,
            self.real,
            self.retaken
        )
    }
}

/// One tool call through the chat, then Apply as the person does it.
fn step(ed: &mut Editor, tool: &str, args: J) -> Seen {
    let name = format!("{tool} {args}");
    let before = elements(ed);
    let provider = ScriptedProvider::new(vec![
        vec![Script::Tool { name: tool.into(), args }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = SessionCfg {
        provider: provider.clone(),
        profile: fake::profile(),
        limits: Limits::default(),
        session: "deleted-count".into(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg, view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "setup: the session did not open");
    let view = crate::ai::headless::plain_view(ed);
    s.send_turn(ed, "go".to_string(), view, Mode::Propose).unwrap();
    assert!(s.wait_idle(ed, WAIT), "setup: the turn did not finish: {}", s.idle_report());
    let mut reply = String::new();
    for r in provider.requests().last() {
        for p in r.messages.iter().flat_map(|m| m.parts.iter()) {
            if let Part::ToolResult { content, .. } = p {
                reply = content.clone();
            }
        }
    }
    let parsed: J = serde_json::from_str(&reply).unwrap_or(J::Null);
    let answer = parsed["changes"]["deleted"].as_i64().unwrap_or_else(|| panic!("setup: {name}: {reply}"));
    let plan = s.plan().unwrap_or_else(|| panic!("setup: {name} drafted nothing")).clone();
    let gate: Vec<String> = plan
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Block)
        .map(|i| format!("{} {:?}", i.text_key, i.args))
        .collect();
    if !plan.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(ed, WAIT));
    }
    if !s.can_apply() {
        s.allow_large(true);
        assert!(s.wait_idle(ed, WAIT));
    }
    assert!(s.can_apply(), "setup: {name} cannot be applied: {gate:?}");
    s.apply(ed).unwrap_or_else(|e| panic!("setup: {name}: {e:?}"));
    assert!(s.wait_idle(ed, WAIT), "setup: the worker did not take the Apply");
    s.end();

    let after = elements(ed);
    let named = deletes(&plan.compiled.steps);
    let gone = |k: &Key, row: &String| match after.get(k) {
        None => true,
        Some(now) => named.contains(k) && now != row,
    };
    let real: BTreeSet<Key> = before.iter().filter(|(k, r)| gone(k, r)).map(|(k, _)| k.clone()).collect();
    let card = plan
        .diff
        .iter()
        .filter(|e| e.kind == RowKind::Deleted && ELEMENT_TABLES.contains(&e.key.0.as_str()))
        .map(|e| e.key.clone())
        .collect();
    let receipt = crate::ai::receipt::WriteReceipt::build(&plan.diff, &[], &[], 0, true, "").n_deleted;
    let line: String = ed
        .model
        .sql()
        .query_row(
            "SELECT plan FROM ai_audit WHERE event='tool_write' AND status='ok' ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let audit = line.rsplit_once('-').and_then(|x| x.1.parse().ok()).unwrap_or_else(|| panic!("setup: {line}"));
    let retaken = real.iter().filter(|k| after.contains_key(*k)).cloned().collect();
    Seen { name, answer, card, truncated: plan.truncated, real, retaken, receipt, audit, gate }
}

#[test]
fn the_answer_counts_a_deleted_element_whose_id_a_new_one_took() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    // the brief as it is written: the critic would change it
    ed.model.set_ai_policy(crate::ai::project_tools::POLICY_REFINE, "0").unwrap();
    let mut seen = vec![step(&mut ed, "generate_project", json!({"spec": {"typology": "office", "floors": 2}}))];
    for floors in [3, 2] {
        seen.push(step(&mut ed, "revise_project", json!({"changes": {"floors": floors}})));
    }
    // a deletion that makes nothing: no id can be taken again
    let first: i64 = ed.model.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get(0)).unwrap();
    let target = json!({"title": "Delete", "target": {"refs": [format!("wall:{first}")]}});
    seen.push(step(&mut ed, "delete_elements", target));

    let all: Vec<String> = seen.iter().map(Seen::line).collect();
    let all = all.join("\n");
    let control: Vec<&Seen> = seen.iter().filter(|s| !s.real.is_empty() && s.retaken.is_empty()).collect();
    assert!(!control.is_empty(), "setup: no deletion without a retaken id\n{all}");
    assert!(control.iter().all(|s| s.right()), "control: a plain deletion is counted wrong\n{all}");
    assert!(seen.iter().any(|s| !s.retaken.is_empty()), "setup: no id was taken again\n{all}");
    assert!(seen.iter().all(Seen::right), "the answer, the card and the model disagree on what was deleted\n{all}");
    for s in &seen {
        assert_eq!(s.audit, s.answer, "the audit line: {}", s.line());
        let other = |k: &&Key| ELEMENT_TABLES.contains(&k.0.as_str());
        let card = s.card.iter().filter(other).count();
        assert!(s.receipt >= card, "the receipt names {} of {card}: {}", s.receipt, s.line());
    }
}
