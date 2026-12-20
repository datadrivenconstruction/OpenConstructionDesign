// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Two headless editors in one live session through a local relay: random edits made at the
//! same time on both show at once, rebase on the relay's order and end in the same model;
//! presence and claims reach the other side.

use std::collections::BTreeMap;
use std::time::Duration;

use ddc_app::collab::live::{color_slot, Live};
use ddc_app::editor::Editor;
use ddc_model::live::{Relay, Role};
use ddc_model::Model;
use ddc_ops::op::LevelOp;
use ddc_ops::refs::{Cat, Ref};
use ddc_ops::{Actor, Envelope, Group, Len, Op};

const WAIT: Duration = Duration::from_secs(20);

fn env(op: LevelOp) -> Envelope {
    let mut e = Envelope::new(Actor::User, "live edit");
    e.groups.push(Group { id: 1, title: "Levels".into(), ops: vec![Op::Level(op)], depends_on: vec![], why: String::new() });
    e
}

fn levels(m: &Model) -> Vec<(String, i64)> {
    let mut st = m
        .sql()
        .prepare("SELECT name, CAST(round(elevation*1000) AS INTEGER) FROM level ORDER BY name, elevation")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn random(r: &mut Rng) -> LevelOp {
    let names = ["North", "South", "Roof", "Basement"];
    let n = names[r.next(4) as usize].to_string();
    let target = Ref::Name { cat: Cat::Level, name: n.clone() };
    match r.next(3) {
        0 => LevelOp::Create { slot: 1, name: n, elevation: Len::m(r.next(30) as f64 * 0.5) },
        1 => LevelOp::SetElevation { target, elevation: Len::m(r.next(30) as f64 * 0.5) },
        _ => LevelOp::Rename { target, name: names[r.next(4) as usize].into() },
    }
}

fn session() -> (Relay, [(Editor, Live); 2]) {
    let relay = Relay::start("127.0.0.1:0", BTreeMap::from([("t".to_string(), Role::Editor)])).unwrap();
    let side = |u: &str| {
        let ed = Editor::new_in_memory().unwrap();
        let live = Live::join(relay.addr, "t", u, 0).unwrap();
        (ed, live)
    };
    let pair = [side("ana"), side("ben")];
    (relay, pair)
}

#[test]
fn two_editors_converge_on_random_concurrent_edits() {
    for seed in [3u64, 1234, 98765] {
        let (_relay, mut s) = session();
        assert_eq!(levels(&s[0].0.model), levels(&s[1].0.model), "same start");
        let mut rng = Rng(seed);
        let mut sent = 0;
        let mut refused = vec![Vec::new(); 2];
        for _round in 0..10 {
            for (ed, live) in s.iter_mut() {
                for _ in 0..rng.next(3) {
                    let top = ed.model.op_top().unwrap();
                    if live.edit(ed, &env(random(&mut rng)), &[]).is_ok() {
                        sent += 1;
                        assert!(ed.model.op_top().unwrap() > top, "seed {seed}: edit not shown at once");
                    }
                }
            }
            let k = rng.next(2) as usize;
            let (ed, live) = &mut s[k];
            refused[k].extend(live.tick(ed, 0, WAIT).unwrap());
        }
        assert!(sent > 5, "seed {seed}: {sent}");
        for ((ed, live), r) in s.iter_mut().zip(refused.iter_mut()) {
            r.extend(live.tick(ed, sent, WAIT).unwrap());
            assert_eq!((live.applied(), live.pending()), (sent, 0), "seed {seed}");
        }
        assert_eq!(refused[0], refused[1], "seed {seed}");
        assert_eq!(levels(&s[0].0.model), levels(&s[1].0.model), "seed {seed}");
    }
}

#[test]
fn presence_and_claims_reach_the_other_editor() {
    let (_relay, mut s) = session();
    let [(ea, a), (eb, b)] = &mut s;
    let create = LevelOp::Create { slot: 1, name: "Deck".into(), elevation: Len::m(6.0) };
    a.edit(ea, &env(create), &["level:Deck"]).unwrap();
    a.show([1.5, 2.0, 0.0], vec!["level:Deck".into()]).unwrap();
    let up = LevelOp::SetElevation {
        target: Ref::Name { cat: Cat::Level, name: "Deck".into() },
        elevation: Len::m(7.0),
    };
    for _ in 0..400 {
        b.tick(eb, 1, WAIT).unwrap();
        if b.people(8).first().is_some_and(|p| !p.selection.is_empty() && !p.claims.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let ana = b.people(8);
    assert_eq!(ana.len(), 1, "{ana:?}");
    assert_eq!(ana[0].user, "ana");
    assert_eq!(ana[0].slot, color_slot("ana", 8));
    assert_eq!(ana[0].cursor, [1.5, 2.0, 0.0]);
    assert_eq!(ana[0].selection, ["level:Deck"]);
    assert_eq!(ana[0].claims, ["level:Deck"]);
    assert_eq!(b.holder("level:Deck"), Some("ana"));
    assert_eq!(a.holder("level:Deck"), None, "own claims carry no badge");
    // ben's edit of the held level shows, is refused by the relay, and is taken back
    b.edit(eb, &env(up), &["level:Deck"]).unwrap();
    for _ in 0..400 {
        b.tick(eb, 1, WAIT).unwrap();
        if !b.refused().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(b.refused()[0].1, "locked: level:Deck");
    assert_eq!(b.pending(), 0);
    a.tick(ea, 1, WAIT).unwrap();
    assert_eq!(levels(&eb.model), levels(&ea.model));
    assert!(levels(&eb.model).contains(&("Deck".to_string(), 6000)));
}
