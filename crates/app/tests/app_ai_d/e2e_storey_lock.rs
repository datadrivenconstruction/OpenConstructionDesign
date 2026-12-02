// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A storey locked as built stays as built: an assistant edit of anything the project put on it
//! is refused or left out, and the answer names the lock. Every edit tried under the lock is
//! first seen to land without it, so a refusal for another reason cannot pass for the lock.

use crate::e2e_ai_common;

use ddc_ai::fake::{Script, ScriptedProvider};
use ddc_ai::mcp::McpCall;
use ddc_ai::ToolOutcome;
use ddc_app::ai::{project_plan, UiEvent, UiSession};
use ddc_app::editor::Editor;
use ddc_ops::{Actor, Cat, Envelope, Group, Op, Ref, Targets, Xform, V3};
use e2e_ai_common::*;
use serde_json::{json, Value as J};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// What a project puts on a storey: the word of the kind, its table, which rows are of it.
type Kind = (&'static str, &'static str, &'static str);
const KINDS: [Kind; 5] = [
    ("wall", "wall", "1"),
    ("run", "mep_run", "1"),
    (
        "terminal",
        "comp",
        "f.name IN ('Supply Diffuser','Exhaust Grille')",
    ),
    ("fixture", "comp", "f.name IN ('WC','Washbasin')"),
    ("furniture", "comp", "f.name IN ('Desk','Chair','Table')"),
];
/// Candidates of one kind looked at before the fixture counts as unfit.
const TRIES: usize = 24;

fn built() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let spec = json!({"typology": "office", "floors": 3});
    let out = attempt(&mut ed, tool("generate_project", json!({"spec": spec})));
    assert!(out.applied, "{}", out.says);
    ed
}

fn stored_input(ed: &Editor) -> J {
    project_plan::stored(&ed.model)
        .unwrap()
        .last()
        .expect("a stored project")
        .1["input"]
        .clone()
}

/// The level of the ground storey, and of the one above it.
fn levels(ed: &Editor) -> (i64, i64) {
    let ground = project_plan::stored(&ed.model).unwrap().last().unwrap().1["level"]
        .as_i64()
        .unwrap();
    let sql = "SELECT l.id FROM level l WHERE EXISTS (SELECT 1 FROM wall w WHERE w.level = l.id) \
               AND l.elevation > (SELECT elevation FROM level WHERE id = ?1) ORDER BY l.elevation LIMIT 1";
    let next = ed
        .model
        .sql()
        .query_row(sql, [ground], |r| r.get(0))
        .unwrap();
    (ground, next)
}

struct Outcome {
    applied: bool,
    /// What the person or the model was told: tool answers and the issues of the card.
    says: String,
}

/// One tool call of the assistant and the person's Apply of whatever it drafted.
fn attempt(ed: &mut Editor, call: Script) -> Outcome {
    let (mut s, provider) = run(ed, vec![call]);
    let mut says: Vec<String> = tool_results(&provider).into_iter().map(|r| r.0).collect();
    if s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(ed, WAIT));
    }
    if s.plan().is_some() && !s.can_apply() {
        s.allow_large(true);
        assert!(s.wait_idle(ed, WAIT));
    }
    if let Some(p) = s.plan() {
        says.extend(p.issues.iter().map(|i| format!("{i:?}")));
        says.extend(p.items.iter().filter_map(|i| i.conflict.clone()));
    }
    let applied = s.can_apply();
    if applied {
        s.apply(ed).unwrap();
        assert!(s.wait_idle(ed, WAIT));
    }
    Outcome {
        applied,
        says: says.join("\n"),
    }
}

fn names_the_lock(says: &str) -> bool {
    let words = says.split(|c: char| !c.is_alphabetic());
    words
        .map(str::to_lowercase)
        .any(|w| matches!(w.as_str(), "lock" | "locks" | "locked"))
}

fn row(ed: &Editor, table: &str, id: i64) -> Option<String> {
    let m = ed.model.sql();
    let cols: Vec<String> = {
        let mut st = m.prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
        st.query_map([table], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let quoted: Vec<String> = cols.iter().map(|c| format!("quote(\"{c}\")")).collect();
    let sql = format!(
        "SELECT {} FROM {table} WHERE id = ?1",
        quoted.join(" || ',' || ")
    );
    let mut st = m.prepare(&sql).unwrap();
    let mut rows = st.query([id]).unwrap();
    let found = rows.next().unwrap().map(|r| r.get::<_, String>(0).unwrap());
    found
}

fn ids(ed: &Editor, sql: &str, at: i64) -> Vec<i64> {
    let mut st = ed.model.sql().prepare(sql).unwrap();
    st.query_map([at], |r| r.get::<_, i64>(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Rows of a kind on `level` that the stored project wrote. A run counts only when it is flat
/// and between two floors, so it lies on that storey alone.
fn own_rows(ed: &Editor, kind: Kind, level: i64) -> Vec<i64> {
    let (_, table, which) = kind;
    let types = match table {
        "comp" => "JOIN comp_type t ON t.id = x.ctype JOIN comp_family f ON f.id = t.family",
        _ => "",
    };
    let sql =
        format!("SELECT x.id FROM {table} x {types} WHERE x.level = ?1 AND {which} ORDER BY x.id");
    ids(ed, &sql, level)
        .into_iter()
        .filter(|id| table != "mep_run" || flat_run(ed, *id, level))
        .filter(|id| {
            project_plan::slot_of(&ed.model, table, *id)
                .unwrap()
                .is_some()
        })
        .take(TRIES)
        .collect()
}

fn flat_run(ed: &Editor, id: i64, level: i64) -> bool {
    let m = ed.model.sql();
    let lo: f64 = m
        .query_row("SELECT elevation FROM level WHERE id = ?1", [level], |r| {
            r.get(0)
        })
        .unwrap();
    let hi: f64 = m
        .query_row(
            "SELECT min(elevation) FROM level WHERE elevation > (SELECT elevation FROM level WHERE id = ?1)",
            [level],
            |r| r.get(0),
        )
        .unwrap();
    let points: String = m
        .query_row("SELECT points FROM mep_run WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    let z: Vec<f64> = points
        .split(';')
        .filter_map(|p| p.split_whitespace().nth(2)?.parse().ok())
        .collect();
    !z.is_empty()
        && z.iter()
            .all(|v| *v > lo && *v < hi && (v - z[0]).abs() < 1e-3)
}

/// The types `id` could take, the ones of its own family first; none for a run.
fn other_types(ed: &Editor, table: &str, id: i64) -> Vec<i64> {
    let sql = match table {
        "wall" => "SELECT id FROM wall_type WHERE id <> (SELECT wtype FROM wall WHERE id = ?1) ORDER BY id",
        "comp" => {
            "SELECT t.id FROM comp x JOIN comp_type o ON o.id = x.ctype JOIN comp_type t ON t.id <> o.id \
             WHERE x.id = ?1 ORDER BY t.family <> o.family, t.id LIMIT 8"
        }
        _ => return vec![],
    };
    ids(ed, sql, id)
}

/// The calls that do `act` on a row: several when the act has a choice, as a type has.
fn edits(ed: &Editor, act: &str, table: &str, id: i64) -> Vec<Script> {
    let word = if table == "mep_run" { "mep" } else { table };
    let target = json!({"refs": [format!("{word}:{id}")]});
    match act {
        "delete" => vec![tool(
            "delete_elements",
            json!({"title": "Edit", "target": target}),
        )],
        "move" => vec![tool(
            "move_elements",
            json!({"title": "Edit", "target": target, "by": [0.02, 0.0]}),
        )],
        "replace" => other_types(ed, table, id)
            .into_iter()
            .map(|t| {
                let to = format!("{table}_type:{t}");
                tool(
                    "replace_type",
                    json!({"title": "Edit", "target": target, "to": to}),
                )
            })
            .collect(),
        other => panic!("{other}"),
    }
}

/// Does the call change the row in the model as it is now? Undone before the answer.
fn lands(ed: &mut Editor, table: &str, id: i64, call: &Script) -> bool {
    let before = row(ed, table, id);
    let applied = attempt(ed, call.clone()).applied;
    let changed = row(ed, table, id) != before;
    if applied {
        ed.undo();
        assert_eq!(row(ed, table, id), before, "undo gives the row back");
    }
    changed
}

/// A row of the kind on `level` and a call that changes it today.
fn landing_edit(ed: &mut Editor, kind: Kind, act: &str, level: i64) -> (i64, Script) {
    let rows = own_rows(ed, kind, level);
    for id in &rows {
        for call in edits(ed, act, kind.1, *id) {
            if lands(ed, kind.1, *id, &call) {
                return (*id, call);
            }
        }
    }
    panic!(
        "the building offers no {} to {act} on level {level}; looked at {rows:?}",
        kind.0
    )
}

fn lock_ground(ed: &mut Editor) {
    let out = attempt(
        ed,
        tool(
            "lock",
            json!({"targets": [{"storey": 0, "keep": "geometry"}]}),
        ),
    );
    assert!(out.applied, "{}", out.says);
    assert_eq!(stored_input(ed)["locks"].as_array().map(Vec::len), Some(1));
}

fn unlock_all(ed: &mut Editor) {
    let out = attempt(ed, tool("unlock", json!({"all": true})));
    assert!(out.applied, "{}", out.says);
    assert!(stored_input(ed).get("locks").is_none());
}

/// Every kind under one act: it lands without the lock; under the lock the row stays and the
/// answer names the lock; the storey above is free; undoing the lock frees it, unlocking too.
fn a_locked_storey_holds(act: &str, kinds: &[Kind]) {
    let mut ed = built();
    let (ground, above) = levels(&ed);
    let mut picked: Vec<(Kind, i64, Script)> = vec![];
    let mut free: Vec<(Kind, i64, Script)> = vec![];
    for k in kinds {
        let (id, call) = landing_edit(&mut ed, *k, act, ground);
        picked.push((*k, id, call));
        let (id, call) = landing_edit(&mut ed, *k, act, above);
        free.push((*k, id, call));
    }
    lock_ground(&mut ed);

    let mut wrong = vec![];
    for (k, id, call) in &picked {
        let before = row(&ed, k.1, *id);
        let out = attempt(&mut ed, call.clone());
        if row(&ed, k.1, *id) != before {
            wrong.push(format!("{act} {} {id}: changed on the locked storey", k.0));
        }
        if !names_the_lock(&out.says) {
            wrong.push(format!(
                "{act} {} {id}: the answer does not name the lock",
                k.0
            ));
        }
        if out.applied {
            ed.undo();
        }
        assert_eq!(row(&ed, k.1, *id), before, "undo gives the row back");
    }
    for (k, id, call) in &free {
        assert!(
            lands(&mut ed, k.1, *id, call),
            "{act} {} {id}: the storey above is not locked",
            k.0
        );
    }
    // every edit above is undone, so the lock is the last step
    ed.undo();
    assert!(
        stored_input(&ed).get("locks").is_none(),
        "the lock was one undo step"
    );
    for (k, id, call) in &picked {
        assert!(
            lands(&mut ed, k.1, *id, call),
            "{act} {} {id}: free after undoing the lock",
            k.0
        );
    }
    lock_ground(&mut ed);
    unlock_all(&mut ed);
    for (k, id, call) in &picked {
        assert!(
            lands(&mut ed, k.1, *id, call),
            "{act} {} {id}: free after unlock",
            k.0
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The wall has its own test.
#[test]
fn a_locked_storey_keeps_its_services_and_furniture_from_deletion() {
    a_locked_storey_holds("delete", &KINDS[1..]);
}

#[test]
fn a_locked_storey_keeps_its_elements_in_place() {
    a_locked_storey_holds("move", &KINDS);
}

/// A run has no type to replace.
#[test]
fn a_locked_storey_keeps_the_types_of_its_elements() {
    let typed: Vec<Kind> = KINDS.into_iter().filter(|k| k.1 != "mep_run").collect();
    a_locked_storey_holds("replace", &typed);
}

fn mcp_call(s: &mut UiSession, ed: &mut Editor, name: &str, args: J) -> ToolOutcome {
    let (tx, rx) = mpsc::channel();
    s.mcp(ed, McpCall::new("agent", name, args, tx));
    let until = Instant::now() + WAIT;
    loop {
        s.pump_core(ed);
        if let Ok(o) = rx.try_recv() {
            return o;
        }
        assert!(Instant::now() < until, "no answer from the worker");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// An agent's proposal to move the row, and the person's Apply of its card.
fn propose(ed: &mut Editor, table: &str, id: i64) -> Outcome {
    ddc_app::ops_exec::link();
    let cat = match table {
        "wall" => Cat::Wall,
        "mep_run" => Cat::MepRun,
        _ => Cat::Component,
    };
    let target = Targets::one(Ref::id(cat, id));
    let mut env = Envelope::new(Actor::User, "Edit");
    env.groups.push(Group {
        id: 0,
        title: "Edit".into(),
        ops: vec![Op::Transform {
            target,
            xf: Xform::Move {
                by: V3::m(0.02, 0.0, 0.0),
            },
            copy: false,
        }],
        depends_on: vec![],
        why: String::new(),
    });
    let mut s = start(ed, cfg(ScriptedProvider::new(vec![])));
    let args = json!({"envelope": serde_json::to_value(&env).unwrap()});
    let out = mcp_call(&mut s, ed, "ops_propose", args);
    assert!(s.wait_idle(ed, WAIT));
    let mut says = out.text.clone();
    let Some(card) = parsed(&out.text)["proposal"].as_u64() else {
        return Outcome {
            applied: false,
            says,
        };
    };
    let mut applied = false;
    match s.apply_proposal(card as u32) {
        Err(e) => says += &format!("{e:?}"),
        Ok(()) => {
            assert!(s.wait_idle(ed, WAIT));
            for e in s.drain_events() {
                if let UiEvent::ProposalApplied { result, .. } = e {
                    applied = result.is_ok();
                    says += &format!("{result:?}");
                }
            }
        }
    }
    Outcome { applied, says }
}

fn proposal_lands(ed: &mut Editor, table: &str, id: i64) -> bool {
    let before = row(ed, table, id);
    let applied = propose(ed, table, id).applied;
    let changed = row(ed, table, id) != before;
    if applied {
        ed.undo();
        assert_eq!(row(ed, table, id), before, "undo gives the row back");
    }
    changed
}

fn proposable(ed: &mut Editor, kind: Kind, level: i64) -> i64 {
    let rows = own_rows(ed, kind, level);
    for id in &rows {
        if proposal_lands(ed, kind.1, *id) {
            return *id;
        }
    }
    panic!(
        "no {} a proposal moves on level {level}; looked at {rows:?}",
        kind.0
    )
}

#[test]
fn a_locked_storey_holds_against_a_proposal() {
    let mut ed = built();
    let (ground, above) = levels(&ed);
    let mut picked: Vec<(Kind, i64)> = vec![];
    let mut free: Vec<(Kind, i64)> = vec![];
    for k in KINDS {
        picked.push((k, proposable(&mut ed, k, ground)));
        free.push((k, proposable(&mut ed, k, above)));
    }
    lock_ground(&mut ed);

    let mut wrong = vec![];
    for (k, id) in &picked {
        let before = row(&ed, k.1, *id);
        let out = propose(&mut ed, k.1, *id);
        if row(&ed, k.1, *id) != before {
            wrong.push(format!("{} {id}: changed on the locked storey", k.0));
        }
        if !names_the_lock(&out.says) {
            wrong.push(format!("{} {id}: the answer does not name the lock", k.0));
        }
        if out.applied {
            ed.undo();
        }
        assert_eq!(row(&ed, k.1, *id), before, "undo gives the row back");
    }
    for (k, id) in &free {
        assert!(
            proposal_lands(&mut ed, k.1, *id),
            "{} {id}: the storey above is not locked",
            k.0
        );
    }
    ed.undo();
    assert!(
        stored_input(&ed).get("locks").is_none(),
        "the lock was one undo step"
    );
    for (k, id) in &picked {
        assert!(
            proposal_lands(&mut ed, k.1, *id),
            "{} {id}: free after undoing the lock",
            k.0
        );
    }
    lock_ground(&mut ed);
    unlock_all(&mut ed);
    for (k, id) in &picked {
        assert!(
            proposal_lands(&mut ed, k.1, *id),
            "{} {id}: free after unlock",
            k.0
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_wall_of_a_locked_storey_is_not_deleted() {
    a_locked_storey_holds("delete", &KINDS[..1]);
}

/// The same deletion drafted by a connected agent: its card must not offer the locked wall.
#[test]
fn an_agent_draft_does_not_delete_a_wall_of_a_locked_storey() {
    let mut ed = built();
    let (ground, _) = levels(&ed);
    let (id, _) = landing_edit(&mut ed, KINDS[0], "delete", ground);
    let drafted = |ed: &mut Editor| {
        let mut s = start(ed, cfg(ScriptedProvider::new(vec![])));
        let target = json!({"refs": [format!("wall:{id}")]});
        let out = mcp_call(
            &mut s,
            ed,
            "delete_elements",
            json!({"title": "Edit", "target": target}),
        );
        // a refused call leaves no draft, so there is no card to wait for
        let shown = !out.is_error
            && agent_card(&mut s, ed, "mcp:agent")
                .plan
                .diff
                .iter()
                .any(|e| e.key == ("wall".to_string(), id));
        (shown, out.text)
    };
    let (shown, text) = drafted(&mut ed);
    assert!(shown, "without the lock the deletion is drafted: {text}");
    lock_ground(&mut ed);
    let (shown, text) = drafted(&mut ed);
    assert!(
        !shown,
        "the card offers to delete a wall of the locked storey: {text}"
    );
    assert!(
        names_the_lock(&text),
        "the answer does not name the lock: {text}"
    );
}
