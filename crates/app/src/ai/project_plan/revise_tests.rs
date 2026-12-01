// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A revision never writes one element over another, and deletes only what it stored.

use std::collections::{HashMap, HashSet};

use ddc_gen::project::railings::GRailing;
use ddc_model::{CompSpec, MepBuild, MepDomain, MepSection, MepShape, RailingHost, RailingSpec, RunSpec, SysRef, SystemKind};

use super::same::{pair, One};
use super::*;
use crate::ai::sets::Sets;
use crate::editor::Editor;

fn sync_of(recs: &[(u32, Rec)]) -> Sync {
    Sync {
        slot0: 0,
        prev: Stored { recs: recs.iter().cloned().collect(), ..Stored::default() },
        recs: BTreeMap::new(),
        fresh: BTreeSet::new(),
        roles: BTreeMap::new(),
        opens: BTreeMap::new(),
        fires: BTreeMap::new(),
        door_fires: BTreeMap::new(),
        before: BTreeMap::new(),
        keys: BTreeMap::new(),
        stored: None,
        paired: BTreeSet::new(),
        made: BTreeSet::new(),
        ports: BTreeMap::new(),
        roof_was: None,
        roof: None,
    }
}

fn rec(table: &str, id: i64) -> Rec {
    Rec { table: table.into(), id, intent: 1, row: 0, key: None }
}

/// Runs `f` with a compile on `ed`.
fn with_cx<T>(ed: &mut Editor, f: impl FnOnce(&mut CompileCx<'_>) -> T) -> T {
    let (sets, mut slots) = (Sets::default(), HashMap::new());
    let mut cx =
        CompileCx { ed, slots: &mut slots, sets: &sets, gens: &[], rules: &[], declared: HashSet::new(), skips: vec![] };
    f(&mut cx)
}

fn editor() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.model.add_level("Revised", 0.0).unwrap();
    let family = ed.model.load_library_family("Distribution Board").unwrap();
    let ctype = ed.model.comp_types(family).unwrap()[0].0;
    ed.reload().unwrap();
    (ed, level, ctype)
}

fn run(intent: u64, key: Option<u64>, a: same::P3, b: same::P3) -> One {
    One { intent, key, class: "Supply|1|duct".into(), points: vec![a, b] }
}

#[test]
fn routes_that_only_touch_are_two_runs() {
    let gone = run(1, None, (0.0, 0.0, 3.0), (5.0, 0.0, 3.0));
    let neighbour = run(2, None, (5.0, 0.0, 3.0), (5.0, 4.0, 3.0));
    assert_eq!(pair(&[gone], &[neighbour]), [None]);
}

#[test]
fn a_run_of_another_key_takes_no_place() {
    let gone = run(1, Some(10), (0.0, 0.0, 3.0), (5.0, 0.0, 3.0));
    let other = run(2, Some(11), (0.0, 0.0, 3.0), (5.0, 0.0, 3.0));
    assert_eq!(pair(&[gone], &[other]), [None]);
}

/// A house whose only guard rails are `rails` of its first storey, and their first slot.
fn railed(rails: Vec<RailOn>) -> (GProject, u32) {
    let spec = project::parse_spec(&json!({"typology": "house", "floors": 2})).unwrap();
    let mut p = project::build_project(&spec).unwrap();
    p.storeys.iter_mut().for_each(|s| s.railings.clear());
    p.storeys[0].railings = rails.into_iter().map(|on| GRailing { on, height: 1.0 }).collect();
    let at = slots::railing_base(slots::storey_block(0, p.basements.len()));
    (p, at)
}

fn path(y: f64, z: f64) -> Vec<(f64, f64, f64)> {
    vec![(0.0, y, z), (4.0, y, z)]
}

#[test]
fn a_rail_deleted_by_hand_does_not_shift_the_next_one() {
    let (p, at) = railed(vec![RailOn::Path(path(0.0, 0.0)), RailOn::Path(path(5.0, 0.0))]);
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L", 0.0).unwrap();
    let id = m.add_railing(&RailingSpec::new(l, RailingHost::Path(path(5.0, 0.0)))).unwrap();
    let was = [(at, rec("railing", 9001)), (at + 1, rec("railing", id))];
    let mut sy = sync_of(&was);
    settle_rails(&m, &p, &mut sy).unwrap();
    assert_eq!(sy.prev.recs, BTreeMap::from(was));
}

#[test]
fn a_rail_raised_by_hand_does_not_take_the_place_of_the_roof_guard() {
    let (p, at) = railed(vec![RailOn::Path(path(0.0, 0.0)), RailOn::Path(path(5.0, 3.0))]);
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L", 0.0).unwrap();
    let raised = m.add_railing(&RailingSpec::new(l, RailingHost::Path(path(0.0, 1.5)))).unwrap();
    let roof = m.add_railing(&RailingSpec::new(l, RailingHost::Path(path(5.0, 3.0)))).unwrap();
    let was = [(at, rec("railing", raised)), (at + 1, rec("railing", roof))];
    let mut sy = sync_of(&was);
    settle_rails(&m, &p, &mut sy).unwrap();
    assert_eq!(sy.prev.recs, BTreeMap::from(was));
}

#[test]
fn a_rail_moves_to_the_slot_of_its_key_even_when_deleted_by_hand() {
    let (p, at) = railed(vec![RailOn::Stair { stair: 0, side: 0 }, RailOn::Path(path(0.0, 0.0))]);
    let blk = slots::storey_block(0, p.basements.len());
    let m = Model::open(":memory:").unwrap();
    let r = Rec { key: Some(fnv(&format!("rail|run|{blk}|1"))), ..rec("railing", 9001) };
    let mut sy = sync_of(&[(at, r.clone())]);
    settle_rails(&m, &p, &mut sy).unwrap();
    assert_eq!(sy.prev.recs, BTreeMap::from([(at + 1, r)]));
}

#[test]
fn an_element_that_got_a_freed_id_is_not_deleted_for_the_stored_one() {
    let (mut ed, l, ctype) = editor();
    let spec = CompSpec::at(l, ctype, 1.0, 1.0);
    let old = ed.model.add_component(&spec).unwrap();
    let row = row_hash(&ed.model, "comp", old).unwrap().unwrap();
    let at = slots::fixture_base(0);
    let mut sy = sync_of(&[(at, Rec { row, ..rec("comp", old) })]);
    sy.before.insert(("comp".into(), old), row);
    ed.model.delete_component(old).unwrap();
    let new = ed.model.add_component(&spec).unwrap();
    assert_eq!(new, old, "setup: the id is given out again");
    sy.recs.insert(at + 1, rec("comp", new));
    sy.made.insert(new);
    with_cx(&mut ed, |cx| delete_left(cx, &mut vec![], &mut sy, "comp", false)).unwrap();
    assert!(row_hash(&ed.model, "comp", new).unwrap().is_some());
}

#[test]
fn a_run_is_not_paired_with_the_one_that_got_its_id() {
    let (mut ed, l, _) = editor();
    let sec = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.2 });
    let build = |name: &str, y: f64| MepBuild {
        systems: vec![(name.into(), SystemKind::SupplyAir)],
        runs: vec![(SysRef::New(0), RunSpec::new(0, l, sec, vec![(0.0, y, 2.5), (5.0, y, 2.5)]))],
        ..MepBuild::default()
    };
    let duct = ed.model.mep_build(&build("First", 0.0)).unwrap().runs[0];
    let other = build("Second", 3.0);
    // the stored run was deleted by hand, and its id is another run's now
    let intent = fnv(&format!("{:?}", other.runs[0]));
    let mut sy = sync_of(&[(10, Rec { intent, ..rec("mep_run", duct) })]);
    sy.recs.insert(0, rec("mep_run", duct));
    with_cx(&mut ed, |cx| net::sync(cx, &mut vec![], &mut sy, 10..20, 0..0, other, "services")).unwrap();
    assert!(sy.recs.get(&10).is_some_and(|r| r.id != duct), "{:?}", sy.recs);
    assert_eq!(ed.model.mep_runs(None).unwrap().len(), 2);
}

#[test]
fn equal_fixtures_of_a_changed_room_keep_their_rows() {
    let (mut ed, l, ctype) = editor();
    let base = slots::fixture_base(0);
    let mut was = vec![];
    for i in 0..8 {
        let id = ed.model.add_component(&CompSpec::at(l, ctype, f64::from(i), 1.0)).unwrap();
        was.push((base + i, rec("comp", id)));
    }
    let mut sy = sync_of(&was);
    for (_, r) in &was {
        sy.before.insert(("comp".into(), r.id), 0);
    }
    let wants: Vec<Want> = (0..8)
        .map(|i| Want {
            rel: base + i,
            table: "comp",
            elem: NewElem::Comp {
                level: l,
                ctype: type_ref("comp_type", ctype),
                at: (f64::from(i) + 0.3, 2.0, 0.0),
                rotation: 0.0,
                host: None,
                scale: 1.0,
                min_clear: 0.0,
            },
            role: None,
            wall_rel: None,
        })
        .collect();
    let got = with_cx(&mut ed, |cx| claim(cx, &mut sy, &wants)).unwrap();
    assert_eq!(got, was.into_iter().map(|x| Some(x.1)).collect::<Vec<_>>());
}
