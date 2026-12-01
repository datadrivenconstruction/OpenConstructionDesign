// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The checks of a plan agree with the card and the model.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::{Limits, Mode};
use ddc_model::{LayerSpec, OpeningSpec, RowKind, Swing, WallSpec};
use rusqlite::types::Value;
use serde_json::{json, Value as J};

use crate::ai::rows::ELEMENT_TABLES;
use crate::ai::validate::{IssueLevel, Tally};
use crate::ai::{SessionCfg, UiSession};
use crate::editor::Editor;

const WAIT: Duration = Duration::from_secs(120);
const WALLS: usize = 5;
const PER_WALL: usize = 12;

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

/// Returns (stay, delete) refs.
pub(super) fn model() -> (Editor, Vec<String>, Vec<String>) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let level = ed.model.add_level("Gate", 50.0).unwrap();
    let layer = LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let ty = ed.model.add_wall_type("Gate wall", &[layer]).unwrap();
    let mut sides = vec![];
    for (side, width) in [(0, 1.0), (1, 0.9)] {
        let walls: Vec<WallSpec> = (0..WALLS)
            .map(|k| {
                let y = (side * WALLS + k) as f64 * 5.0;
                WallSpec { a: (0.0, y), b: (30.0, y), level, base_offset: 0.0, height: 3.0, wall_type: ty, offset0: None }
            })
            .collect();
        let ids = ed.model.add_walls(&walls).unwrap();
        let mut windows = vec![];
        for &w in &ids {
            for k in 0..PER_WALL {
                let spec = OpeningSpec {
                    along: 1.0 + k as f64 * 2.0,
                    width,
                    sill: 0.9,
                    height: 1.2,
                    kind: "window".into(),
                };
                windows.push((w, spec, Swing::default()));
            }
        }
        assert_eq!(ed.model.add_openings_with(&windows).unwrap().len(), WALLS * PER_WALL);
        sides.push(ids.iter().map(|w| format!("wall:{w}")).collect::<Vec<_>>());
    }
    ed.reload().unwrap();
    let gone = sides.pop().unwrap();
    (ed, sides.pop().unwrap(), gone)
}

struct Seen {
    name: &'static str,
    /// The deletion blocks on the card before "Allow large", with their numbers.
    gate: Vec<String>,
    /// What Apply without "Allow large" did.
    first_apply: String,
    /// (deleted, changed, created) of `validate::Tally` over the card, all rows.
    tally: (usize, usize, usize),
    card: usize,
    truncated: bool,
    /// Wall changes the receipt of the Apply counts.
    receipt: usize,
    real: usize,
    retaken: BTreeMap<String, usize>,
}

impl Seen {
    fn line(&self) -> String {
        format!(
            "{}: gate {:?}; Apply without Allow large: {}; tally deleted/changed/created {:?}; card deleted {}{}; really deleted {}, of them retaken {:?}",
            self.name,
            self.gate,
            self.first_apply,
            self.tally,
            self.card,
            if self.truncated { " (first page)" } else { "" },
            self.real,
            self.retaken
        )
    }

    /// Every wall the plan deletes and every one it copies.
    fn walls(&self) -> usize {
        WALLS * (usize::from(self.real > 0) + usize::from(self.name != "control: delete only"))
    }

    fn retook(&self) -> usize {
        self.retaken.values().sum()
    }
}

/// Every turn is one message of the person; its tools run one after another in that turn.
fn scenario(name: &'static str, turns: &[&[&str]]) -> Seen {
    let (mut ed, stay, gone) = model();
    let before = elements(&ed);
    let call = |what: &str| -> Script {
        let (tool, args): (&str, J) = match what {
            "delete" => ("delete_elements", json!({"title": "Delete", "target": {"refs": gone}})),
            _ => ("copy_elements", json!({"title": "Copy", "target": {"refs": stay}, "offsets": [[0.0, 100.0]]})),
        };
        Script::Tool { name: tool.into(), args }
    };
    let mut script = vec![];
    for t in turns {
        script.extend(t.iter().map(|w| vec![call(w)]));
        script.push(vec![Script::Text("done".into())]);
    }
    let provider = ScriptedProvider::new(script);
    let cfg = SessionCfg {
        provider: provider.clone(),
        profile: fake::profile(),
        limits: Limits::default(),
        session: "plan-checks".into(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: crate::ai::session::CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = crate::ai::headless::plain_view(&ed);
    let mut s = UiSession::start(&ed, cfg, view).unwrap();
    assert!(s.wait_idle(&mut ed, WAIT), "setup: {name}: the session did not open");
    for _ in turns {
        let view = crate::ai::headless::plain_view(&ed);
        s.send_turn(&ed, "go".to_string(), view, Mode::Propose).unwrap();
        assert!(s.wait_idle(&mut ed, WAIT), "setup: {name}: {}", s.idle_report());
    }
    assert_eq!(provider.remaining(), 0, "setup: {name}: the script was not used up");
    let plan = s.plan().unwrap_or_else(|| panic!("setup: {name}: no plan")).clone();
    let items: usize = turns.iter().map(|t| t.len()).sum();
    let last = format!("{:?}", provider.requests().last().map(|r| r.messages.clone()));
    assert_eq!(plan.items.len(), items, "setup: {name}: {last}");
    if !plan.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(&mut ed, WAIT));
    }
    let gate: Vec<String> = plan
        .issues
        .iter()
        .filter(|i| i.level == IssueLevel::Block)
        .map(|i| format!("{} {:?}", i.text_key, i.args))
        .collect();
    let mut t = Tally::default();
    t.add(&plan.diff);
    let first_apply = match s.apply(&mut ed) {
        Ok(_) => "applied".to_string(),
        Err(e) => {
            let why = format!("refused {e:?}");
            s.allow_large(true);
            assert!(s.wait_idle(&mut ed, WAIT));
            s.apply(&mut ed).unwrap_or_else(|e| panic!("setup: {name}: Allow large, then Apply: {e:?}"));
            why
        }
    };
    assert!(s.wait_idle(&mut ed, WAIT), "setup: {name}: the worker did not take the Apply");
    s.end();

    let after = elements(&ed);
    let real: BTreeSet<&Key> = before.iter().filter(|(k, r)| after.get(*k) != Some(*r)).map(|(k, _)| k).collect();
    let mut retaken = BTreeMap::new();
    for k in real.iter().filter(|k| after.contains_key(**k)) {
        *retaken.entry(k.0.clone()).or_insert(0) += 1;
    }
    let checked: Vec<u32> = plan.items.iter().filter(|i| i.checked).map(|i| i.id).collect();
    let receipt = crate::ai::ui::receipt::Receipt::summarize(1, &plan.diff, &checked)
        .and_then(|r| r.cats.iter().find(|c| c.0 == "wall").map(|c| c.1))
        .unwrap_or(0);
    let of = |k: RowKind| plan.diff.iter().filter(|e| e.kind == k).count();
    let card = plan
        .diff
        .iter()
        .filter(|e| e.kind == RowKind::Deleted && ELEMENT_TABLES.contains(&e.key.0.as_str()))
        .count();
    Seen {
        name,
        gate,
        first_apply,
        tally: (t.size.deleted, of(RowKind::Changed), t.size.created),
        card,
        truncated: plan.truncated,
        receipt,
        real: real.len(),
        retaken,
    }
}

#[test]
fn checks_card_and_model_agree() {
    let delete = scenario("control: delete only", &[&["delete"]]);
    let copy = scenario("control: copy only", &[&["copy"]]);
    let first = scenario("control: copy, then delete", &[&["copy", "delete"]]);
    let one = scenario("delete, then copy, one turn", &[&["delete", "copy"]]);
    let two = scenario("delete, then copy, two turns", &[&["delete"], &["copy"]]);
    let all: Vec<String> = [&delete, &copy, &first, &one, &two].iter().map(|s| s.line()).collect();
    let all = all.join("\n");

    let n = WALLS + WALLS * PER_WALL;
    assert_eq!((delete.real, delete.retook()), (n, 0), "setup: the deletion\n{all}");
    let fires = |s: &Seen, k: &str, n: usize| s.gate.iter().any(|g| g.starts_with(&format!("ai.issue.{k} [\"{n}\"")));
    let blocks = |s: &Seen| {
        fires(s, "delete_large", s.real)
            && fires(s, "mass_delete", WALLS * PER_WALL)
            && s.first_apply.starts_with("refused")
    };
    assert!(blocks(&delete), "control: the plain deletion asks for Allow large\n{all}");
    assert!(copy.real == 0 && copy.gate.is_empty() && copy.first_apply == "applied", "control: a copy asks nothing\n{all}");
    assert!(first.retook() == 0 && blocks(&first), "control: copy first, then delete\n{all}");

    for s in [&one, &two] {
        assert_eq!(s.real, n, "setup: the deletion\n{all}");
        assert!(s.retook() > 50, "setup: the model\n{all}");
    }
    assert!(blocks(&one) && blocks(&two), "the checks of the plan differ\n{all}");
    for s in [&delete, &copy, &first, &one, &two] {
        assert!(s.truncated || s.card == s.real, "the card names other deletions than the model loses\n{all}");
        assert!(s.truncated || s.receipt == s.walls(), "the receipt counts {} walls\n{all}", s.receipt);
        assert_eq!(s.tally.0, s.real, "the checks count other deletions than the model loses\n{all}");
    }
}
