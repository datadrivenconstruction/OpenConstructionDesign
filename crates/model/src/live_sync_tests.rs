// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two participants of one project over a relay on 127.0.0.1: joining, ordinary edits, undo of
//! own edits, the same element changed by both.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::live::{Identity, Lost, Peer, Relay, Role};
use crate::walls::{LayerSpec, WallSpec};
use crate::Model;

const WAIT: Duration = Duration::from_secs(20);

fn project() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("Ground", 0.0).unwrap();
    let ty = m
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "brick".into(),
                thickness: 0.3,
            }],
        )
        .unwrap();
    (m, lv, ty)
}

fn wall(level: i64, wall_type: i64, y: f64) -> WallSpec {
    WallSpec {
        a: (0.0, y),
        b: (4.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    }
}

fn copy_of(m: &Model) -> Model {
    Model::from_bytes(&m.to_bytes().unwrap()).unwrap()
}

fn relay() -> Relay {
    let tokens = BTreeMap::from([("t".to_string(), Role::Editor)]);
    Relay::start("127.0.0.1:0", tokens).unwrap()
}

fn join(r: &Relay, m: &mut Model, user: &str) -> Result<Peer, String> {
    let mut id: Identity = m.live_identity().unwrap();
    (id.copy, id.tab) = (user.into(), user.into());
    let mut p = Peer::connect_for(&format!("tcp://{}", r.addr), "t", user, 0, &id)?;
    p.send_own(m, &[]);
    Ok(p)
}

fn step(p: &mut Peer, m: &mut Model, seq: u64) {
    p.send_own(m, &[]);
    p.pump(m, seq, WAIT);
    assert_eq!((p.applied, p.broken()), (seq, None));
}

fn walls(m: &Model) -> Vec<(i64, i64)> {
    let mut st = m
        .sql()
        .prepare("SELECT id, CAST(round(ay*1000) AS INTEGER) FROM wall ORDER BY id")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn another_project_or_another_state_is_refused_and_nothing_is_written() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let mut same_project = copy_of(&a);
    let _ana = join(&relay, &mut a, "ana").unwrap();

    let (mut other, _, _) = project();
    let before = other.content_hash().unwrap();
    assert_eq!(
        join(&relay, &mut other, "ben").err().as_deref(),
        Some("other-project")
    );
    assert_eq!(other.content_hash().unwrap(), before);

    same_project.add_wall(&wall(lv, ty, 9.0)).unwrap();
    let before = same_project.content_hash().unwrap();
    assert_eq!(
        join(&relay, &mut same_project, "cid").err().as_deref(),
        Some("other-state")
    );
    assert_eq!(same_project.content_hash().unwrap(), before);

    let nameless = Peer::connect(relay.addr, "t", "old", 0);
    assert_eq!(nameless.err().as_deref(), Some("other-project"));
}

#[test]
fn ordinary_edits_arrive_and_undo_takes_back_only_ones_own() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let mut b = copy_of(&a);
    let mut ana = join(&relay, &mut a, "ana").unwrap();
    let mut ben = join(&relay, &mut b, "ben").unwrap();

    a.add_wall(&wall(lv, ty, 0.0)).unwrap();
    step(&mut ana, &mut a, 1);
    step(&mut ben, &mut b, 1);
    b.add_wall(&wall(lv, ty, 5.0)).unwrap();
    step(&mut ben, &mut b, 2);
    step(&mut ana, &mut a, 2);
    assert_eq!(walls(&a), walls(&b));
    assert_eq!(walls(&a).len(), 2);

    a.undo().unwrap();
    step(&mut ana, &mut a, 3);
    step(&mut ben, &mut b, 3);
    assert_eq!(walls(&a), walls(&b));
    assert_eq!(
        walls(&a).iter().map(|w| w.1).collect::<Vec<_>>(),
        vec![5000]
    );
    assert!(ana.take_lost().is_empty() && ben.take_lost().is_empty());
}

#[test]
fn of_two_edits_of_one_wall_the_first_stays_and_the_other_author_is_told() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let id = a.add_wall(&wall(lv, ty, 0.0)).unwrap();
    let mut b = copy_of(&a);
    let mut ana = join(&relay, &mut a, "ana").unwrap();
    let mut ben = join(&relay, &mut b, "ben").unwrap();

    a.sql()
        .execute("UPDATE wall SET ay=1.0, \"by\"=1.0 WHERE id=?1", [id])
        .unwrap();
    b.sql()
        .execute("UPDATE wall SET ay=2.0, \"by\"=2.0 WHERE id=?1", [id])
        .unwrap();
    ana.send_own(&mut a, &[]);
    ana.pump(&mut a, 1, WAIT);
    ben.send_own(&mut b, &[]);
    step(&mut ben, &mut b, 2);
    step(&mut ana, &mut a, 2);

    assert_eq!(walls(&a), vec![(id, 1000)]);
    assert_eq!(walls(&b), vec![(id, 1000)]);
    assert!(ana.take_lost().is_empty());
    let lost = ben.take_lost();
    assert!(
        matches!(&lost[..], [Lost::Conflict { by, items }] if by == "ana" && items.contains(&format!("wall #{id}"))),
        "{lost:?}"
    );
}

#[test]
fn no_way_back_takes_what_another_changed_since() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let mut b = copy_of(&a);
    let mut ana = join(&relay, &mut a, "ana").unwrap();
    let mut ben = join(&relay, &mut b, "ben").unwrap();
    let id = a.add_wall(&wall(lv, ty, 0.0)).unwrap();
    step(&mut ana, &mut a, 1);
    step(&mut ben, &mut b, 1);
    b.sql()
        .execute("UPDATE wall SET ay=2.0, \"by\"=2.0 WHERE id=?1", [id])
        .unwrap();
    step(&mut ben, &mut b, 2);
    step(&mut ana, &mut a, 2);
    let step_of_the_add = a.op_top().unwrap();
    let why = a.undo().unwrap_err().to_string();
    assert!(
        why.contains(crate::BACK_REFUSED) && why.contains("ben"),
        "{why}"
    );
    assert!(a.revert_op(step_of_the_add).is_err());
    assert_eq!(walls(&a), vec![(id, 2000)]);
}

#[test]
fn a_watcher_cannot_write_and_still_receives() {
    let tokens = BTreeMap::from([
        ("t".to_string(), Role::Editor),
        ("v".to_string(), Role::Viewer),
    ]);
    let relay = Relay::start("127.0.0.1:0", tokens).unwrap();
    let (mut a, lv, ty) = project();
    let mut b = copy_of(&a);
    let mut ana = join(&relay, &mut a, "ana").unwrap();
    let mut id = b.live_identity().unwrap();
    (id.copy, id.tab) = ("vic".into(), "vic".into());
    let mut vic = Peer::connect_for(&format!("tcp://{}", relay.addr), "v", "vic", 0, &id).unwrap();
    vic.send_own(&mut b, &[]);
    let why = b.add_wall(&wall(lv, ty, 7.0)).unwrap_err().to_string();
    assert!(why.contains(crate::VIEW_ONLY), "{why}");
    assert!(walls(&b).is_empty());
    a.add_wall(&wall(lv, ty, 0.0)).unwrap();
    step(&mut ana, &mut a, 1);
    step(&mut vic, &mut b, 1);
    assert_eq!(walls(&a), walls(&b));
}

#[test]
fn edits_made_offline_arrive_after_reconnect_also_from_the_kept_file() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let mut b = copy_of(&a);
    // the same name at both
    let mut ana = join(&relay, &mut a, "sam").unwrap();
    let mut id = b.live_identity().unwrap();
    (id.copy, id.tab) = ("other".into(), "other".into());
    let url = format!("tcp://{}", relay.addr);
    let mut ben = Peer::connect_for(&url, "t", "sam", 0, &id).unwrap();
    ben.send_own(&mut b, &[]);

    ana.cut();
    a.add_wall(&wall(lv, ty, 0.0)).unwrap();
    ana.send_own(&mut a, &[]);
    assert_eq!(ana.pending_rows(), 1);
    b.add_wall(&wall(lv, ty, 5.0)).unwrap();
    step(&mut ben, &mut b, 1);

    // through the kept form, as after a restart
    let kept = serde_json::to_string(&ana.resume_state()).unwrap();
    let kept: crate::live::Resume = serde_json::from_str(&kept).unwrap();
    drop(ana);
    // the file saved with the edit in it
    let mut a = copy_of(&a);
    let mut id = a.live_identity().unwrap();
    (id.state, id.copy, id.tab, id.author, id.epoch) = (
        kept.state.clone(),
        kept.copy.clone(),
        "again".into(),
        kept.author.clone(),
        kept.epoch,
    );
    let mut ana = Peer::connect_for(&url, "t", "sam", kept.applied, &id).unwrap();
    ana.restore(&mut a, &kept, false);
    step(&mut ana, &mut a, 2);
    step(&mut ben, &mut b, 2);
    assert_eq!(walls(&a), walls(&b));
    assert_eq!(walls(&a).len(), 2);

    // and a dropped line without a restart
    ana.cut();
    a.add_wall(&wall(lv, ty, 9.0)).unwrap();
    ana.send_own(&mut a, &[]);
    ana.reconnect().unwrap();
    ana.pump(&mut a, 3, WAIT);
    step(&mut ben, &mut b, 3);
    assert_eq!(walls(&a), walls(&b));
    assert_eq!(walls(&a).len(), 3);
}

#[test]
fn a_model_opened_anew_gets_nothing_of_the_others() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let mut b = copy_of(&a);
    let mut ana = join(&relay, &mut a, "ana").unwrap();
    let mut ben = join(&relay, &mut b, "ben").unwrap();
    b.add_wall(&wall(lv, ty, 5.0)).unwrap();
    step(&mut ben, &mut b, 1);
    let (mut other, _, _) = project();
    ana.pump(&mut other, 1, WAIT);
    assert_eq!(ana.broken(), Some("replaced"));
    assert!(walls(&other).is_empty());
}

#[test]
fn closed_unsaved_the_kept_edits_go_over_the_log_they_were_made_on() {
    let relay = relay();
    let (mut a, lv, ty) = project();
    let start = a.to_bytes().unwrap();
    let mut ana = join(&relay, &mut a, "ana").unwrap();
    let id = a.add_wall(&wall(lv, ty, 0.0)).unwrap();
    step(&mut ana, &mut a, 1);
    ana.cut();
    // edits what the log, not the saved file, holds
    a.sql()
        .execute("UPDATE wall SET ay=2.0, \"by\"=2.0 WHERE id=?1", [id])
        .unwrap();
    ana.send_own(&mut a, &[]);
    let kept = ana.resume_state();
    drop(ana);

    let mut a = Model::from_bytes(&start).unwrap();
    let mut who = a.live_identity().unwrap();
    (who.copy, who.tab, who.author, who.epoch) = (
        kept.copy.clone(),
        "again".into(),
        kept.author.clone(),
        kept.epoch,
    );
    let url = format!("tcp://{}", relay.addr);
    let mut ana = Peer::connect_for(&url, "t", "ana", 0, &who).unwrap();
    ana.restore(&mut a, &kept, true);
    step(&mut ana, &mut a, 2);
    assert!(ana.take_lost().is_empty());
    assert_eq!(walls(&a), vec![(id, 2000)]);
}

#[test]
fn a_restarted_relay_refuses_a_place_in_a_log_it_never_had() {
    let relay = relay();
    let (mut a, _, _) = project();
    let id = a.live_identity().unwrap();
    let url = format!("tcp://{}", relay.addr);
    let refused = Peer::connect_for(&url, "t", "ana", 3, &id).err();
    assert_eq!(refused.as_deref(), Some("history-lost"));
    // nor a replay of another run's log from its start
    let old = Identity { epoch: 7, ..id };
    let refused = Peer::connect_for(&url, "t", "ana", 0, &old).err();
    assert_eq!(refused.as_deref(), Some("history-lost"));
}
