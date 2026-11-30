// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The growing ghost: snapshots arrive in order and grow, the card replaces them exactly, Stop
//! clears them, and the UI side stays cheap however many steps a turn takes.

use super::*;
use crate::ai::preview::{absorb, PreviewMesh, PreviewSet};
use ddc_ai::fake::{self, Script, ScriptedProvider};
use ddc_ai::{ChatRequest, Flow, ProviderError, StreamEvent};
use ddc_model::RowKind;
use std::sync::Mutex;

const WAIT: Duration = Duration::from_secs(120);

fn wall_step(i: i64) -> Vec<Script> {
    vec![Script::Tool {
        name: "create_elements".into(),
        args: json!({"title": format!("Wall {i}"), "cat": "wall",
            "items": [{"a": [0, 10 * i], "b": [5, 10 * i]}]}),
    }]
}

fn cfg(provider: Arc<dyn ddc_ai::Provider>) -> SessionCfg {
    SessionCfg {
        provider,
        profile: fake::profile(),
        limits: ddc_ai::Limits::default(),
        session: "partial-ghost".to_string(),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: CONFIRM_TTL,
        target: catalog::Target::Main,
        auto_replan: false,
    }
}

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn open(ed: &mut Editor, provider: Arc<dyn ddc_ai::Provider>) -> UiSession {
    set_partial_gap_ms(0);
    let view = crate::ai::headless::plain_view(ed);
    let mut s = UiSession::start(ed, cfg(provider), view).unwrap();
    assert!(s.wait_idle(ed, WAIT), "the session did not open");
    s
}

fn send(s: &mut UiSession, ed: &Editor, text: &str) {
    let view = crate::ai::headless::plain_view(ed);
    s.send_turn(ed, text.to_string(), view, Mode::Propose)
        .unwrap();
}

fn mesh_vertices(p: &PreviewSet) -> usize {
    p.meshes.iter().map(|m| m.positions.len()).sum()
}

#[test]
fn a_multi_step_turn_grows_the_ghost_in_order_and_the_card_takes_over_exactly() {
    let mut ed = editor();
    let mut turns: Vec<Vec<Script>> = (0..4).map(wall_step).collect();
    turns.push(vec![Script::Text("done".into())]);
    let mut s = open(&mut ed, ScriptedProvider::new(turns));
    send(&mut s, &ed, "four walls");
    assert!(s.wait_idle(&mut ed, WAIT), "the turn did not finish");
    let log = s.partial_log().to_vec();
    assert_eq!(log.len(), 4, "one snapshot per drafting step: {log:?}");
    for (i, n) in log.iter().enumerate() {
        assert_eq!(n.seq as usize, i, "{log:?}");
        assert_eq!(n.turn, log[0].turn);
        assert!(!n.reset, "nothing was touched twice: {log:?}");
        assert_eq!(
            n.shaped,
            i + 1,
            "the ghost grows by the step's wall: {log:?}"
        );
    }
    let last = s.partial_last.clone().expect("the last snapshot");
    assert!(s.partial().is_none(), "the card replaced the partial ghost");
    let card = s.plan().expect("a draft card").preview.clone();
    let keys = |p: &PreviewSet| {
        let mut k: Vec<_> = p
            .kinds
            .iter()
            .map(|(k, v)| (k.clone(), format!("{v:?}")))
            .collect();
        k.sort();
        k
    };
    assert_eq!(keys(&last), keys(&card), "the partial ghost was the draft");
    assert_eq!(last.marks.len(), card.marks.len());
    assert_eq!(mesh_vertices(&last), mesh_vertices(&card));
    assert_eq!(last.omitted, card.omitted);
    s.end();
}

#[test]
fn a_follow_up_starts_from_the_whole_card() {
    let mut ed = editor();
    let turns = vec![
        wall_step(0),
        vec![Script::Text("one".into())],
        wall_step(1),
        vec![Script::Text("two".into())],
    ];
    let mut s = open(&mut ed, ScriptedProvider::new(turns));
    send(&mut s, &ed, "a wall");
    assert!(s.wait_idle(&mut ed, WAIT));
    send(&mut s, &ed, "one more");
    assert!(s.wait_idle(&mut ed, WAIT));
    let log = s.partial_log().to_vec();
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(
        log[0].reset,
        "the card's elements may change: a full snapshot"
    );
    assert_eq!(log[0].shaped, 2, "{log:?}");
    let last = s.partial_last.clone().unwrap();
    assert_eq!(last.fresh.len(), 1, "only the new wall appears");
    assert_eq!(s.plan().unwrap().preview.kinds.len(), 2);
    s.end();
}

/// The scripted model, held before its `hold`-th answer until the test lets it go.
struct Gate {
    inner: Arc<ScriptedProvider>,
    hold: u64,
    calls: Mutex<u64>,
    go: Mutex<mpsc::Receiver<()>>,
}

impl ddc_ai::Provider for Gate {
    fn stream(
        &self,
        req: &ChatRequest<'_>,
        sink: &mut dyn FnMut(StreamEvent) -> Flow,
    ) -> Result<(), ProviderError> {
        let n = {
            let mut c = self.calls.lock().unwrap();
            *c += 1;
            *c
        };
        if n == self.hold {
            let _ = self.go.lock().unwrap().recv_timeout(WAIT);
        }
        self.inner.stream(req, sink)
    }
    fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        self.inner.list_models()
    }
}

#[test]
fn stop_clears_the_partial_ghost_and_the_card_shows_what_the_draft_holds() {
    let mut ed = editor();
    let mut turns: Vec<Vec<Script>> = (0..3).map(wall_step).collect();
    turns.push(vec![Script::Text("done".into())]);
    let (go, rx) = mpsc::channel();
    let gate = Arc::new(Gate {
        inner: ScriptedProvider::new(turns),
        hold: 2,
        calls: Mutex::new(0),
        go: Mutex::new(rx),
    });
    let mut s = open(&mut ed, gate);
    send(&mut s, &ed, "three walls");
    let until = Instant::now() + WAIT;
    while s.partial().is_none() && Instant::now() < until {
        s.wait_idle(&mut ed, Duration::from_millis(20));
    }
    assert_eq!(
        s.partial().map(|p| p.kinds.len()),
        Some(1),
        "the first wall shows while the turn runs"
    );
    s.cancel();
    assert!(s.partial().is_none(), "Stop clears the ghost at once");
    go.send(()).unwrap();
    assert!(s.wait_idle(&mut ed, WAIT), "the cancelled turn ended");
    assert!(s.partial().is_none(), "no partial ghost after the turn");
    let card = s.plan().map_or(0, |p| p.preview.kinds.len());
    assert!(
        card <= 1,
        "the card holds only what was drafted before Stop: {card}"
    );
    s.end();
}

fn mesh(n: usize) -> PreviewMesh {
    PreviewMesh {
        kind: RowKind::Created,
        level: 1,
        positions: vec![[0.0, 0.0, 0.0]; n],
        triangles: (0..n as u32 / 3)
            .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
            .collect(),
    }
}

fn delta(i: i64, verts: usize) -> PreviewSet {
    let key = ("wall".to_string(), i);
    PreviewSet {
        rev: i as u64 + 1,
        meshes: vec![mesh(verts)],
        kinds: [(key.clone(), RowKind::Created)].into_iter().collect(),
        boxes: [(key, Aabb::EMPTY)].into_iter().collect(),
        ..PreviewSet::default()
    }
}

#[test]
fn absorbed_steps_share_their_meshes_and_only_the_last_step_is_fresh() {
    let mut acc = PreviewSet::default();
    for i in 0..10 {
        absorb(&mut acc, &delta(i, 30));
    }
    assert_eq!(
        acc.meshes.len(),
        1,
        "one draw per kind and level, not per step"
    );
    assert_eq!(mesh_vertices(&acc), 300);
    assert_eq!(acc.meshes[0].triangles.last(), Some(&[297, 298, 299]));
    assert_eq!(acc.kinds.len(), 10);
    assert_eq!(acc.fresh.len(), 1);
    assert!(acc.fresh.contains(&("wall".to_string(), 9)));
    assert_eq!(acc.rev, 10);
}

#[test]
fn a_capped_snapshot_counts_without_shapes() {
    let mut ed = editor();
    let diff: Vec<plan::ElemDiff> = (0..5)
        .map(|i| plan::ElemDiff {
            key: ("wall".to_string(), i),
            kind: RowKind::Created,
            item: None,
            level: None,
            label: String::new(),
            cells: vec![],
        })
        .collect();
    let set = preview::build_capped(&mut ed, None, &diff, 0);
    assert!(set.meshes.is_empty() && set.marks.is_empty() && set.kinds.is_empty());
    assert_eq!(set.omitted, 5);
}

/// The budget: 100 steps of 2 000 vertices appended in at most 100 ms, and one step onto
/// 200 000 vertices the view still holds in at most 40 ms.
#[test]
fn absorb_budget() {
    let steps: Vec<PreviewSet> = (0..100).map(|i| delta(i, 2_000)).collect();
    let (mut all, mut one) = (Duration::MAX, Duration::MAX);
    for _ in 0..3 {
        let t = Instant::now();
        let mut acc = Arc::new(PreviewSet::default());
        for d in &steps {
            absorb(Arc::make_mut(&mut acc), d);
        }
        all = all.min(t.elapsed());
        assert_eq!(mesh_vertices(&acc), 200_000);
        assert_eq!(acc.meshes.len(), 1, "{}", acc.meshes.len());
        let shown = acc.clone();
        let t = Instant::now();
        absorb(Arc::make_mut(&mut acc), &delta(100, 2_000));
        one = one.min(t.elapsed());
        drop(shown);
    }
    assert!(all <= Duration::from_millis(100), "{all:?}");
    assert!(one <= Duration::from_millis(40), "{one:?}");
}
