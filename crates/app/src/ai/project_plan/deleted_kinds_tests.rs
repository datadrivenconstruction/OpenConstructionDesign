// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Deleted elements whose ids rows of another kind of step take: the card and the receipt of an
//! agent's draft name every one, and the deletion blocks of the draft see them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use ddc_ai::fake::{self, ScriptedProvider};
use ddc_ai::mcp::McpCall;
use ddc_ai::Limits;
use ddc_model::{
    CompHost, CompSpec, LayerSpec, MepDomain, MepSection, MepShape, RowKind, RunSpec, SystemKind, WallSpec,
};
use rusqlite::types::Value;
use serde_json::{json, Value as J};

use crate::ai::rows::ELEMENT_TABLES;
use crate::ai::validate::IssueLevel;
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

const WAIT: Duration = Duration::from_secs(120);
const ACTOR: &str = "mcp:agent";

type Key = (String, i64);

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

struct Seen {
    /// Deletion blocks of the draft.
    gate: Vec<String>,
    applied: bool,
    card: BTreeSet<Key>,
    /// (created, deleted) of the receipt the agent reads.
    receipt: (i64, i64),
    /// Sum of `changes.deleted` over the answers of the tools.
    answer: i64,
    real: BTreeSet<Key>,
    retaken: BTreeMap<String, usize>,
}

impl Seen {
    fn line(&self) -> String {
        format!(
            "gate {:?}; applied {}; answers {}; receipt created/deleted {:?}; card {:?}; real {:?}; retaken {:?}",
            self.gate, self.applied, self.answer, self.receipt, self.card, self.real, self.retaken
        )
    }
}

/// Writes of one agent changeset, then Apply of the agent's draft as the person presses it.
fn agent(ed: &mut Editor, calls: &[(&str, J)], gone: &BTreeSet<Key>) -> Seen {
    let before = elements(ed);
    let cfg = SessionCfg {
        provider: ScriptedProvider::new(vec![]),
        profile: fake::profile(),
        limits: Limits::default(),
        session: "deleted-kinds".into(),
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
    let mut call = |ed: &mut Editor, name: &str, args: J| -> J {
        let (tx, rx) = mpsc::channel();
        s.mcp(ed, McpCall::new("agent", name, args, tx));
        let until = Instant::now() + WAIT;
        loop {
            s.pump_core(ed);
            if let Ok(o) = rx.try_recv() {
                assert!(!o.is_error, "setup: {name}: {}", o.text);
                return serde_json::from_str(&o.text).unwrap_or_else(|e| panic!("setup: {name}: {e}: {}", o.text));
            }
            assert!(Instant::now() < until, "setup: {name}: no answer from the worker");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let group = call(ed, "changeset_begin", json!({"title": "Group"}))["changeset"].clone();
    let mut answer = 0;
    for (name, args) in calls {
        let mut args = args.clone();
        args["changeset"] = group.clone();
        let o = call(ed, name, args);
        // an agent reads the answer of the tool inside the note that it is queued
        let o: J = serde_json::from_str(o["result"].as_str().unwrap_or_default()).unwrap_or(o);
        answer += o["changes"]["deleted"].as_i64().unwrap_or_else(|| panic!("setup: {name}: {o}"));
    }
    let done = call(ed, "changeset_commit", json!({"changeset": group}));
    let n = |k: &str| {
        let c = done.pointer(&format!("/receipt/counts/{k}")).and_then(J::as_i64);
        c.unwrap_or_else(|| panic!("setup: no receipt: {done}"))
    };
    let receipt = (n("created"), n("deleted"));
    let until = Instant::now() + WAIT;
    while !s.agent_ready() || s.agent_draft(ACTOR).is_none() {
        s.pump_core(ed);
        assert!(Instant::now() < until, "setup: no draft on show");
        std::thread::sleep(Duration::from_millis(2));
    }
    let d = s.agent_draft(ACTOR).unwrap().clone();
    let gate = d
        .plan
        .issues
        .iter()
        .chain(&d.plan.main_issues)
        .filter(|i| i.level == IssueLevel::Block)
        .map(|i| format!("{} {:?}", i.text_key, i.args))
        .collect();
    let card: BTreeSet<Key> = d
        .plan
        .diff
        .iter()
        .filter(|e| e.kind == RowKind::Deleted && ELEMENT_TABLES.contains(&e.key.0.as_str()))
        .map(|e| e.key.clone())
        .collect();
    let applied = s.apply_agent_draft(ed, ACTOR, d.rev).is_ok();
    s.end();
    let after = elements(ed);
    let real: BTreeSet<Key> = match applied {
        true => gone.iter().filter(|k| after.get(*k) != before.get(*k)).cloned().collect(),
        false => gone.clone(),
    };
    let mut retaken = BTreeMap::new();
    for k in real.iter().filter(|k| applied && after.contains_key(*k)) {
        *retaken.entry(k.0.clone()).or_insert(0) += 1;
    }
    Seen { gate, applied, card, receipt, answer, real, retaken }
}

fn delete(refs: Vec<String>) -> (&'static str, J) {
    ("delete_elements", json!({"title": "Delete", "target": {"refs": refs}}))
}

fn walls(ed: &mut Editor, n: usize) -> (i64, Vec<i64>) {
    ed.reload().unwrap();
    let level = ed.model.add_level("Kinds", 50.0).unwrap();
    let layer = LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wall_type = ed.model.add_wall_type("Kinds wall", &[layer]).unwrap();
    let specs: Vec<WallSpec> = (0..n)
        .map(|k| {
            let y = k as f64 * 5.0;
            WallSpec { a: (0.0, y), b: (10.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
        })
        .collect();
    (level, ed.model.add_walls(&specs).unwrap())
}

/// All numbers name the same deletions as the model loses, and the new elements are named too.
fn agree(s: &Seen) -> bool {
    let n = s.real.len() as i64;
    s.card == s.real && s.receipt.1 == n && s.answer == n && s.receipt.0 >= s.retaken.values().sum::<usize>() as i64
}

#[test]
fn rows_hosted_on_a_copied_wall_that_take_freed_ids_are_not_changes() {
    let build = || {
        let mut ed = Editor::new_in_memory().unwrap();
        let (level, ids) = walls(&mut ed, 12);
        let family = ed.model.load_library_family("Washbasin").unwrap();
        let ty = ed.model.comp_types(family).unwrap()[0].0;
        let mut comps = vec![];
        for (k, &w) in ids.iter().enumerate() {
            let mut c = CompSpec::at(level, ty, 1.0 + 0.5 * k as f64, 0.1);
            c.host = CompHost::Wall(w);
            comps.push(ed.model.add_component(&c).unwrap());
        }
        ed.reload().unwrap();
        let gone: BTreeSet<Key> =
            [("wall".to_string(), ids[11]), ("comp".to_string(), comps[11])].into_iter().collect();
        (ed, ids, gone)
    };
    let (mut ed, ids, gone) = build();
    let control = agent(&mut ed, &[delete(vec![format!("wall:{}", ids[11])])], &gone);
    assert!(control.applied && control.real.len() == 2, "setup: the deletion: {}", control.line());
    assert!(control.retaken.is_empty() && control.card == control.real, "control: {}", control.line());

    let (mut ed, ids, gone) = build();
    let copy = json!({"title": "Copy", "target": {"refs": [format!("wall:{}", ids[0])]}, "offsets": [[0.0, 100.0]]});
    let calls = [delete(vec![format!("wall:{}", ids[11])]), ("copy_elements", copy)];
    let s = agent(&mut ed, &calls, &gone);
    assert!(s.applied && s.retaken.get("comp") == Some(&1), "setup: the copy did not take the ids: {}", s.line());
    assert_eq!(s.card, s.real, "{}", s.line());
    assert!(agree(&s), "{}", s.line());
}

#[test]
fn a_run_a_placed_device_adds_that_takes_a_freed_id_is_not_a_change() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, _) = walls(&mut ed, 2);
    let mut runs = vec![];
    let mut systems = vec![];
    for (k, name) in ["Main", "Spare"].into_iter().enumerate() {
        let sys = ed.model.add_mep_system(name, SystemKind::SupplyAir).unwrap();
        systems.push(sys);
        for j in 0..if k == 0 { 1 } else { 4 } {
            let y = 200.0 * k as f64 + 10.0 * j as f64;
            let points = vec![(0.0, y, 52.9), (8.0, y, 52.9)];
            let section = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.4 });
            runs.push(ed.model.add_mep_run(&RunSpec::new(sys, level, section, points)).unwrap());
        }
    }
    ed.reload().unwrap();
    let last = *runs.last().unwrap();
    let gone: BTreeSet<Key> = [("mep_run".to_string(), last)].into_iter().collect();
    let place = json!({
        "title": "Diffuser",
        "level": level,
        "items": [{"family": "Supply Diffuser", "type": "600x600", "at": [3.0, 2.0, 52.7], "level": level,
                   "system": format!("system:{}", systems[0])}],
    });
    let calls = [delete(vec![format!("mep:{last}")]), ("place_fixtures", place)];
    let s = agent(&mut ed, &calls, &gone);
    assert!(s.applied && s.retaken.get("mep_run") == Some(&1), "setup: the stub did not take the id: {}", s.line());
    assert_eq!(s.card, s.real, "{}", s.line());
    assert!(agree(&s), "{}", s.line());
}

#[test]
fn an_agent_draft_whose_copy_takes_the_freed_ids_is_blocked_as_the_deletion_alone() {
    let run = |copy: bool| {
        let (mut ed, stay, gone) = super::deleted_gate_tests::model();
        let all = elements(&ed);
        let walls: BTreeSet<i64> = gone.iter().map(|r| r["wall:".len()..].parse().unwrap()).collect();
        let ids: BTreeSet<Key> = all
            .keys()
            .filter(|k| match k.0.as_str() {
                "wall" => walls.contains(&k.1),
                "opening" => {
                    let q = "SELECT wall FROM opening WHERE id=?1";
                    let w: i64 = ed.model.sql().query_row(q, [k.1], |r| r.get(0)).unwrap();
                    walls.contains(&w)
                }
                _ => false,
            })
            .cloned()
            .collect();
        let mut calls = vec![delete(gone)];
        if copy {
            calls.push(("copy_elements", json!({"title": "Copy", "target": {"refs": stay}, "offsets": [[0.0, 100.0]]})));
        }
        agent(&mut ed, &calls, &ids)
    };
    let (alone, both) = (run(false), run(true));
    let fires = |s: &Seen, k: &str| s.gate.iter().any(|g| g.starts_with(&format!("ai.issue.{k} ")));
    let all = format!("delete: {}\ndelete, copy: {}", alone.line(), both.line());
    assert!(!alone.applied && fires(&alone, "mass_delete"), "control: the deletion alone is blocked\n{all}");
    assert!(!both.applied && fires(&both, "mass_delete"), "the copy lifted the block\n{all}");
    assert_eq!(both.card, both.real, "{all}");
    assert_eq!(both.answer, alone.answer, "{all}");
}
