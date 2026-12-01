// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the person wrote on an object stays on that object when a revision of the project moves
//! the fixtures to other slots. An object is its family, type, level and place, never its slot
//! or its row: the row is what the revision may give to another object.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::{Limits, Mode};
use ddc_model::TagHost;
use rusqlite::types::Value;
use serde_json::{json, Value as J};

use crate::ai::validate::IssueLevel;
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

const WAIT: Duration = Duration::from_secs(120);
const FAMILIES: [&str; 2] = ["Sofa", "Armchair"];

/// One tool call through the chat, then Apply as the person does it: the draft is looked at and
/// a large change is allowed on the card. Any other block is a setup error.
fn draft_and_apply(ed: &mut Editor, tool: &str, args: J) {
    let provider = ScriptedProvider::new(vec![
        vec![Script::Tool { name: tool.into(), args }],
        vec![Script::Text("done".into())],
    ]);
    let cfg = SessionCfg {
        provider,
        profile: fake::profile(),
        limits: Limits::default(),
        session: format!("slot-identity-{tool}"),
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
    let plan = s.plan().unwrap_or_else(|| panic!("setup: {tool} drafted nothing")).clone();
    if !plan.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(ed, WAIT));
    }
    if !s.can_apply() {
        s.allow_large(true);
        assert!(s.wait_idle(ed, WAIT));
    }
    let plan = s.plan().expect("setup: a plan").clone();
    let blocks: Vec<_> = plan.issues.iter().filter(|i| i.level == IssueLevel::Block).map(|i| i.text_key).collect();
    assert!(s.can_apply(), "setup: {tool} cannot be applied: {blocks:?}");
    s.apply(ed).unwrap_or_else(|e| panic!("setup: {tool}: {e:?}"));
    assert!(s.wait_idle(ed, WAIT), "setup: the worker did not take the Apply");
    s.end();
}

/// Every component by row id: `family type @ level (x, y)`.
fn objects(ed: &Editor) -> BTreeMap<i64, String> {
    let mut st = ed
        .model
        .sql()
        .prepare(
            "SELECT c.id, f.name, t.name, c.level, c.x, c.y, c.host_wall FROM comp c \
             JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family",
        )
        .unwrap();
    let rows = st
        .query_map([], |r| {
            let (id, f, t): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let (l, x, y): (i64, f64, f64) = (r.get(3)?, r.get(4)?, r.get(5)?);
            let host = r.get::<_, Option<i64>>(6)?.map_or(String::new(), |w| format!(" on wall {w}"));
            Ok((id, format!("{f} {t} @ level {l} ({x:.3}, {y:.3}){host}")))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// Notes by the row that carries them.
fn notes(ed: &Editor) -> BTreeMap<i64, String> {
    let mut st = ed.model.sql().prepare("SELECT ref, value FROM prop WHERE kind='comp' AND key='Note'").unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn a_note_and_a_tag_stay_on_their_sofa_and_armchair_when_the_slots_shift() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    // the brief as it is written: the critic would change it
    ed.model.set_ai_policy(crate::ai::project_tools::POLICY_REFINE, "0").unwrap();
    draft_and_apply(&mut ed, "generate_project", json!({"spec": {"typology": "office", "floors": 2}}));

    let before = objects(&ed);
    let marked: BTreeMap<i64, String> = before
        .iter()
        .filter(|(_, o)| FAMILIES.iter().any(|f| o.starts_with(&format!("{f} "))))
        .map(|(id, o)| (*id, o.clone()))
        .collect();
    let mut tags: BTreeMap<i64, String> = BTreeMap::new();
    for (id, o) in &marked {
        ed.model.set_prop("comp", *id, "Note", Some((Value::Text(o.clone()), ""))).unwrap();
        let level = ed.model.component(*id).unwrap().level;
        let t = ed.model.tag_element(level, TagHost::Comp(*id), false).unwrap();
        tags.insert(t, o.clone());
    }
    ed.reload().unwrap();

    draft_and_apply(&mut ed, "regenerate", json!({"changes": {"floors": 3}}));

    let after = objects(&ed);
    let names: Vec<&String> = after.values().collect();
    for f in FAMILIES {
        let kept = marked.values().filter(|o| o.starts_with(&format!("{f} ")) && names.contains(o)).count();
        assert!(kept > 0, "setup: no marked {f} stands in the same place after the revision: {marked:?}");
    }

    let mut bad = vec![];
    let noted = notes(&ed);
    for (id, note) in &noted {
        let now = after.get(id).map_or("no object", String::as_str);
        if now != note {
            bad.push(format!("note of [{note}] is on [{now}]"));
        }
    }
    for (id, o) in &after {
        if marked.values().any(|m| m == o) && noted.get(id) != Some(o) {
            bad.push(format!("[{o}] lost its note, has {:?}", noted.get(id)));
        }
    }
    let mut tagged = vec![];
    for level in ed.model.level_list().unwrap() {
        for t in ed.model.tags(level.0).unwrap() {
            let Some(o) = tags.get(&t.id) else { continue };
            let now = match t.spec.host {
                TagHost::Comp(c) => after.get(&c).map_or("no object", String::as_str),
                _ => "another kind of element",
            };
            tagged.push(now.to_string());
            if now != o {
                bad.push(format!("tag of [{o}] is on [{now}]"));
            }
        }
    }
    for o in marked.values().filter(|o| names.contains(o) && !tagged.contains(o)) {
        bad.push(format!("[{o}] lost its tag"));
    }
    assert!(bad.is_empty(), "{} of {} marked objects\n{}", bad.len(), marked.len(), bad.join("\n"));
}
