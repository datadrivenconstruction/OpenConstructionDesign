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

    assert!(ana.undo_rows(&a).unwrap());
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
