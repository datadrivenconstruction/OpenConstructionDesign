// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_ops::op::LevelOp;
use ddc_ops::{Actor, Envelope, Group, Len, Op};

use super::*;

fn level_env(actor: Actor, name: &str, elev: f64) -> Envelope {
    let mut e = Envelope::new(actor, &format!("Add level {name}"));
    e.why = Some("replay test".into());
    e.groups.push(Group {
        id: 1,
        title: "Levels".into(),
        ops: vec![Op::Level(LevelOp::Create {
            slot: 1,
            name: name.into(),
            elevation: Len::m(elev),
        })],
        depends_on: vec![],
        why: String::new(),
    });
    e
}

fn level_names(m: &Model) -> Vec<(String, i64)> {
    let mut st = m
        .sql()
        .prepare("SELECT name, CAST(round(elevation*1000) AS INTEGER) FROM level ORDER BY name")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn ai() -> Actor {
    Actor::Ai { session: "s-r".into(), model: "any".into() }
}

#[test]
fn replay_rebuilds_the_same_state_and_keeps_actors() {
    let mut a = Model::open(":memory:").unwrap();
    let mut b = Model::open(":memory:").unwrap();
    let base = a.op_top().unwrap();
    for (i, n) in ["L1", "L2", "L3"].iter().enumerate() {
        a.apply_envelope(&level_env(ai(), n, 3.0 * i as f64)).unwrap();
    }
    let r = a.replay_into(base, &mut b).unwrap();
    assert_eq!(r.applied.len(), 3, "{r:?}");
    assert_eq!(r.stop, None);
    assert_eq!(level_names(&b), level_names(&a));
    assert!(level_names(&b).iter().any(|(n, _)| n == "L3"));
    let jb = b.journal(3).unwrap();
    assert!(jb.iter().all(|e| e.actor == Some(ai()) && e.has_src), "{jb:?}");
    assert_eq!(jb[0].title.as_deref(), Some("Add level L3"));
    // replaying again from the new top adds nothing
    let top = a.op_top().unwrap();
    assert_eq!(a.replay_into(top, &mut b).unwrap(), JournalReplay::default());
}

#[test]
fn replay_stops_at_an_entry_without_forward_ops() {
    let mut a = Model::open(":memory:").unwrap();
    let mut b = Model::open(":memory:").unwrap();
    let base = a.op_top().unwrap();
    let mut want = level_names(&b);
    a.apply_envelope(&level_env(Actor::User, "L1", 0.0)).unwrap();
    a.add_level("L2", 3.0).unwrap();
    a.apply_envelope(&level_env(Actor::User, "L3", 6.0)).unwrap();
    let r = a.replay_into(base, &mut b).unwrap();
    assert_eq!(r.applied.len(), 1, "{r:?}");
    assert!(matches!(r.stop, Some(ReplayStop::NoSource { .. })), "{r:?}");
    want.push(("L1".to_string(), 0));
    want.sort();
    assert_eq!(level_names(&b), want, "nothing after the gap");
}

#[test]
fn replay_reports_a_refused_entry_and_writes_nothing_of_it() {
    let mut a = Model::open(":memory:").unwrap();
    let mut b = Model::open(":memory:").unwrap();
    let base = a.op_top().unwrap();
    a.apply_envelope(&level_env(ai(), "L1", 0.0)).unwrap();
    b.apply_envelope(&level_env(Actor::User, "L1", 9.0)).unwrap();
    let before = b.journal_len().unwrap();
    let r = a.replay_into(base, &mut b).unwrap();
    assert!(r.applied.is_empty(), "{r:?}");
    assert!(matches!(r.stop, Some(ReplayStop::Rejected { .. })), "{r:?}");
    assert_eq!(b.journal_len().unwrap(), before);
}

#[test]
fn journal_entry_records_when() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_clock(crate::Clock::System).unwrap();
    let t0 = crate::journal::now_ms();
    m.apply_envelope(&level_env(ai(), "L1", 0.0)).unwrap();
    let t1 = crate::journal::now_ms();
    let ts = m.journal(1).unwrap()[0].ts.expect("ts stamped");
    assert!(t0 <= ts && ts <= t1, "{t0} {ts} {t1}");
}

fn ts_rows(m: &Model) -> Vec<(i64, Option<i64>)> {
    let mut st = m.sql().prepare("SELECT seq, ts FROM op ORDER BY seq").unwrap();
    let v: Vec<(i64, Option<i64>)> =
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    v
}

fn edits(m: &mut Model) {
    m.add_level("U1", 0.0).unwrap();
    m.apply_envelope(&level_env(ai(), "U2", 3.0)).unwrap();
    m.add_level("U3", 6.0).unwrap();
}

#[test]
fn fixed_clock_gives_every_edit_the_same_time_in_two_builds() {
    let (mut a, mut b) = (Model::open(":memory:").unwrap(), Model::open(":memory:").unwrap());
    edits(&mut a);
    edits(&mut b);
    let ra = ts_rows(&a);
    assert!(ra.len() >= 3);
    assert_eq!(ra, ts_rows(&b));
    for (seq, ts) in &ra {
        assert_eq!(*ts, Some(crate::FIXED_EPOCH_MS + seq * 1000), "{ra:?}");
    }
    // undo then the same edit again: the row comes back with the same time
    let before = ts_rows(&a);
    a.undo().unwrap();
    a.add_level("U3", 6.0).unwrap();
    assert_eq!(ts_rows(&a), before);
}

#[test]
fn system_clock_stamps_plain_ui_edits_now() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_clock(crate::Clock::System).unwrap();
    let t0 = crate::journal::now_ms();
    m.add_level("U1", 0.0).unwrap();
    let t1 = crate::journal::now_ms();
    let e = &m.journal(1).unwrap()[0];
    assert!(!e.has_src);
    assert!(e.ts.is_some_and(|t| t0 <= t && t <= t1), "{e:?}");
}
