// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::thread;

use ddc_ops::op::LevelOp;
use ddc_ops::refs::{Cat, Ref};
use ddc_ops::{Actor, Group, Len, Op};

use super::*;

const WAIT: Duration = Duration::from_secs(20);

fn env(op: Op) -> Envelope {
    let mut e = Envelope::new(Actor::User, "live edit");
    e.groups.push(Group { id: 1, title: "Levels".into(), ops: vec![op], depends_on: vec![], why: String::new() });
    e
}

fn level(name: &str) -> Ref {
    Ref::Name { cat: Cat::Level, name: name.into() }
}

fn state(m: &Model) -> Vec<(String, i64)> {
    let mut st = m
        .sql()
        .prepare("SELECT name, CAST(round(elevation*1000) AS INTEGER) FROM level ORDER BY name")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

fn relay() -> Relay {
    let tokens = BTreeMap::from([
        ("ed".to_string(), Role::Editor),
        ("view".to_string(), Role::Viewer),
    ]);
    Relay::start("127.0.0.1:0", tokens).unwrap()
}

/// Deterministic xorshift: the test is random but reproducible per seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn random_op(r: &mut Rng) -> Op {
    let names = ["A", "B", "C", "D"];
    let n = names[r.next(4) as usize];
    Op::Level(match r.next(3) {
        0 => LevelOp::Create { slot: 1, name: n.into(), elevation: Len::m(r.next(20) as f64) },
        1 => LevelOp::SetElevation { target: level(n), elevation: Len::m(r.next(20) as f64) },
        _ => LevelOp::Rename { target: level(n), name: names[r.next(4) as usize].into() },
    })
}

#[test]
fn random_concurrent_edits_converge_on_every_peer() {
    for seed in [7u64, 99, 2026] {
        let relay = relay();
        let mut rng = Rng(seed);
        let mut models: Vec<Model> = (0..3).map(|_| Model::open(":memory:").unwrap()).collect();
        let mut peers: Vec<Peer> =
            (0..3).map(|i| Peer::connect(relay.addr, "ed", &format!("u{i}"), 0).unwrap()).collect();
        let mut sent = 0;
        // refused seqs per peer over all pumps: a peer may meet a seq in any pump
        let mut refusals = vec![Vec::new(); 3];
        for _round in 0..6 {
            // every peer edits before seeing the others' edits of this round
            for p in peers.iter_mut() {
                for _ in 0..rng.next(4) {
                    p.submit(&env(random_op(&mut rng)), &[]).unwrap();
                    sent += 1;
                }
            }
            let k = rng.next(3) as usize;
            refusals[k].extend(peers[k].pump(&mut models[k], 0, WAIT));
        }
        for ((p, m), r) in peers.iter_mut().zip(models.iter_mut()).zip(refusals.iter_mut()) {
            r.extend(p.pump(m, sent, WAIT));
            assert_eq!(p.applied, sent, "seed {seed}");
        }
        assert!(sent > 10, "seed {seed}: {sent}");
        assert!(!state(&models[0]).is_empty());
        for m in &models[1..] {
            assert_eq!(state(m), state(&models[0]), "seed {seed}");
        }
        assert_eq!(refusals[1..], refusals[..2], "every peer refuses the same seqs");
    }
}

#[test]
fn late_joiner_and_reconnect_catch_up() {
    let relay = relay();
    let (mut ma, mut mb) = (Model::open(":memory:").unwrap(), Model::open(":memory:").unwrap());
    let mut a = Peer::connect(relay.addr, "ed", "a", 0).unwrap();
    let create = LevelOp::Create { slot: 1, name: "L1".into(), elevation: Len::m(0.0) };
    a.submit(&env(Op::Level(create)), &[]).unwrap();
    a.pump(&mut ma, 1, WAIT);
    let mut b = Peer::connect(relay.addr, "ed", "b", 0).unwrap();
    b.pump(&mut mb, 1, WAIT);
    let since = b.applied;
    drop(b);
    let up = LevelOp::SetElevation { target: level("L1"), elevation: Len::m(4.0) };
    a.submit(&env(Op::Level(up)), &[]).unwrap();
    a.pump(&mut ma, 2, WAIT);
    let mut b = Peer::connect(relay.addr, "ed", "b", since).unwrap();
    b.pump(&mut mb, 2, WAIT);
    assert_eq!(state(&mb), vec![("L1".to_string(), 4000)]);
    assert_eq!(state(&mb), state(&ma));
}

/// Pumps until `done` holds; frames of different peers have no order between them.
fn settle(p: &mut Peer, m: &mut Model, done: impl Fn(&Peer) -> bool) {
    for _ in 0..400 {
        p.pump(m, 0, WAIT);
        if done(p) {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("peer never settled");
}

#[test]
fn viewers_claims_presence_and_tokens() {
    let relay = relay();
    assert_eq!(Peer::connect(relay.addr, "nope", "x", 0).err().as_deref(), Some("bad token"));
    let (mut ma, mut mv) = (Model::open(":memory:").unwrap(), Model::open(":memory:").unwrap());
    let mut a = Peer::connect(relay.addr, "ed", "a", 0).unwrap();
    let mut b = Peer::connect(relay.addr, "ed", "b", 0).unwrap();
    let mut v = Peer::connect(relay.addr, "view", "v", 0).unwrap();
    assert_eq!(v.role, Role::Viewer);
    let mk = |n: &str| env(Op::Level(LevelOp::Create { slot: 1, name: n.into(), elevation: Len::m(0.0) }));
    let lv = v.submit(&mk("V"), &[]).unwrap();
    a.submit(&mk("L1"), &["level:L1"]).unwrap();
    a.pump(&mut ma, 1, WAIT);
    let lb = b.submit(&mk("L2"), &["level:L1"]).unwrap();
    let mut mb = Model::open(":memory:").unwrap();
    settle(&mut b, &mut mb, |p| !p.refused.is_empty());
    v.presence([1.0, 2.0, 0.0], vec!["level:L1".into()]).unwrap();
    settle(&mut a, &mut ma, |p| p.presence.contains_key("v"));
    a.release(&["level:L1"]).unwrap();
    a.presence([0.0; 3], vec![]).unwrap();
    settle(&mut b, &mut mb, |p| p.presence.contains_key("a"));
    b.submit(&mk("L2"), &["level:L1"]).unwrap();
    for (p, m) in [(&mut a, &mut ma), (&mut b, &mut mb), (&mut v, &mut mv)] {
        p.pump(m, 2, WAIT);
    }
    assert_eq!(v.refused, vec![(lv, "viewer".to_string())]);
    assert_eq!(b.refused, vec![(lb, "locked: level:L1".to_string())]);
    assert_eq!(a.presence.get("v").map(|p| p.0), Some([1.0, 2.0, 0.0]));
    let names = |m: &Model| state(m).into_iter().map(|s| s.0).collect::<Vec<_>>();
    assert_eq!(names(&mv), ["L1", "L2"]);
    assert_eq!(names(&ma), names(&mv));
    assert_eq!(names(&mb), names(&mv));
}

#[test]
fn optimistic_edits_show_at_once_and_rebase_to_the_same_state() {
    for seed in [5u64, 41, 777] {
        let relay = relay();
        let mut rng = Rng(seed);
        let mut models: Vec<Model> = (0..3).map(|_| Model::open(":memory:").unwrap()).collect();
        let mut peers: Vec<Peer> =
            (0..3).map(|i| Peer::connect(relay.addr, "ed", &format!("u{i}"), 0).unwrap()).collect();
        let mut sent = 0;
        for _round in 0..8 {
            for (p, m) in peers.iter_mut().zip(models.iter_mut()) {
                for _ in 0..rng.next(3) {
                    let before = m.op_top().unwrap();
                    if p.edit(m, &env(random_op(&mut rng)), &[]).is_ok() {
                        sent += 1;
                        assert!(m.op_top().unwrap() > before, "seed {seed}: own edit not shown at once");
                    }
                }
            }
            let k = rng.next(3) as usize;
            peers[k].pump(&mut models[k], 0, WAIT);
        }
        for (p, m) in peers.iter_mut().zip(models.iter_mut()) {
            p.pump(m, sent, WAIT);
            assert_eq!((p.applied, p.pending()), (sent, 0), "seed {seed}");
        }
        assert!(sent > 8, "seed {seed}: {sent}");
        for m in &models[1..] {
            assert_eq!(state(m), state(&models[0]), "seed {seed}");
        }
    }
}

#[test]
fn undo_takes_back_only_own_edits_and_rebases_the_later_ones() {
    let relay = relay();
    let (mut ma, mut mb) = (Model::open(":memory:").unwrap(), Model::open(":memory:").unwrap());
    let mut a = Peer::connect(relay.addr, "ed", "a", 0).unwrap();
    let mut b = Peer::connect(relay.addr, "ed", "b", 0).unwrap();
    let mk = |n: &str, z: f64| env(Op::Level(LevelOp::Create { slot: 1, name: n.into(), elevation: Len::m(z) }));
    a.edit(&mut ma, &mk("A", 0.0), &[]).unwrap();
    a.pump(&mut ma, 1, WAIT);
    b.pump(&mut mb, 1, WAIT);
    b.edit(&mut mb, &mk("B", 3.0), &[]).unwrap();
    let up = LevelOp::SetElevation { target: level("A"), elevation: Len::m(1.0) };
    b.edit(&mut mb, &env(Op::Level(up)), &[]).unwrap();
    for (p, m) in [(&mut a, &mut ma), (&mut b, &mut mb)] {
        p.pump(m, 3, WAIT);
    }
    // a takes back its level A: b's later edit of A no longer applies, b's level B stays
    assert_eq!(a.undo_mine().unwrap(), Some(1));
    assert_eq!(a.undo_mine().unwrap(), None, "nothing else of a's to undo");
    for (p, m) in [(&mut a, &mut ma), (&mut b, &mut mb)] {
        p.pump(m, 4, WAIT);
    }
    assert_eq!(state(&ma), vec![("B".to_string(), 3000)]);
    assert_eq!(state(&mb), state(&ma));
    // b undoes its newest edit (the refused move of A) and then level B
    assert_eq!(b.undo_mine().unwrap(), Some(3));
    for (p, m) in [(&mut a, &mut ma), (&mut b, &mut mb)] {
        p.pump(m, 5, WAIT);
    }
    assert_eq!(b.undo_mine().unwrap(), Some(2));
    for (p, m) in [(&mut a, &mut ma), (&mut b, &mut mb)] {
        p.pump(m, 6, WAIT);
    }
    assert!(state(&ma).is_empty(), "{:?}", state(&ma));
    assert_eq!(state(&mb), state(&ma));
}

#[test]
fn random_edits_and_undos_converge() {
    let mut undos = 0;
    for seed in [11u64, 303, 4242] {
        let relay = relay();
        let mut rng = Rng(seed);
        let mut models: Vec<Model> = (0..3).map(|_| Model::open(":memory:").unwrap()).collect();
        let mut peers: Vec<Peer> =
            (0..3).map(|i| Peer::connect(relay.addr, "ed", &format!("u{i}"), 0).unwrap()).collect();
        let mut sent = 0;
        for _round in 0..8 {
            for (p, m) in peers.iter_mut().zip(models.iter_mut()) {
                for _ in 0..rng.next(3) {
                    if rng.next(4) == 0 {
                        // an undo names an ordered edit: this peer first takes in what was sent so far
                        p.pump(m, sent, WAIT);
                        if p.undo_mine().unwrap().is_some() {
                            sent += 1;
                            undos += 1;
                        }
                    } else if p.edit(m, &env(random_op(&mut rng)), &[]).is_ok() {
                        sent += 1;
                    }
                }
            }
            let k = rng.next(3) as usize;
            peers[k].pump(&mut models[k], 0, WAIT);
        }
        for (p, m) in peers.iter_mut().zip(models.iter_mut()) {
            p.pump(m, sent, WAIT);
            assert_eq!((p.applied, p.pending()), (sent, 0), "seed {seed}");
        }
        for m in &models[1..] {
            assert_eq!(state(m), state(&models[0]), "seed {seed}");
        }
    }
    assert!(undos >= 3, "{undos}");
}

#[test]
fn peers_over_websocket_converge_like_over_tcp() {
    let hub = std::sync::Arc::new(std::sync::Mutex::new(ddc_relay::Hub::default()));
    let tokens = std::sync::Arc::new(BTreeMap::from([("ed".to_string(), Role::Editor)]));
    let addr = ddc_relay::ws::serve_ws("127.0.0.1:0", hub, tokens).unwrap();
    let url = format!("ws://{addr}");
    assert!(!crate::live_wire::insecure(&url));
    let mut models: Vec<Model> = (0..2).map(|_| Model::open(":memory:").unwrap()).collect();
    let mut peers: Vec<Peer> = (0..2).map(|i| Peer::connect_url(&url, "ed", &format!("w{i}"), 0).unwrap()).collect();
    assert!(Peer::connect_url(&url, "nope", "x", 0).is_err());
    let mut rng = Rng(77);
    let mut sent = 0;
    for _round in 0..5 {
        for (p, m) in peers.iter_mut().zip(models.iter_mut()) {
            for _ in 0..2 {
                if p.edit(m, &env(random_op(&mut rng)), &[]).is_ok() {
                    sent += 1;
                }
            }
        }
    }
    for (p, m) in peers.iter_mut().zip(models.iter_mut()) {
        p.pump(m, sent, WAIT);
        assert_eq!((p.applied, p.pending()), (sent, 0));
    }
    assert!(sent > 3);
    assert_eq!(state(&models[0]), state(&models[1]));
}
