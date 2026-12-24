// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A revision keeps the runs of the networks, and all else as it was kept before.

use std::collections::{HashMap, HashSet};

use ddc_gen::project::dc::{DcLink, DcRun, DcUnit, GDc, Kind, Net};
use ddc_model::{CompHost, MemberShape, MepBuild, MepDomain, MepSection, MepShape, RunSpec, SysRef, SystemKind};

use super::*;
use crate::ai::plan::{compile_one, PlanOp};
use crate::ai::sets::Sets;
use crate::editor::Editor;

type P3 = (f64, f64, f64);
type Recs = BTreeMap<u32, Rec>;

fn compiling<T>(ed: &mut Editor, f: impl FnOnce(&mut CompileCx<'_>) -> T) -> T {
    let (sets, mut slots) = (Sets::default(), HashMap::new());
    let mut cx = CompileCx {
        ed,
        slots: &mut slots,
        sets: &sets,
        gens: &[],
        rules: &[],
        declared: HashSet::new(),
        skips: vec![],
    };
    f(&mut cx)
}

/// One step of a revision: `f` with the records of the step before. Gives the records as the
/// next step reads them, and what was left out.
fn step(
    ed: &mut Editor,
    prev: &Recs,
    f: impl FnOnce(&mut CompileCx<'_>, &mut Sync) -> Result<(), PlanError>,
) -> (Recs, Vec<String>) {
    try_step(ed, prev, f).unwrap_or_else(|e| panic!("{e}"))
}

/// [`step`] that gives the sync's refusal back instead of failing the test.
fn try_step(
    ed: &mut Editor,
    prev: &Recs,
    f: impl FnOnce(&mut CompileCx<'_>, &mut Sync) -> Result<(), PlanError>,
) -> Result<(Recs, Vec<String>), String> {
    let mut sy = Sync {
        slot0: 0,
        prev: Stored { recs: prev.clone(), ..Stored::default() },
        recs: BTreeMap::new(),
        held: BTreeSet::new(),
        fresh: BTreeSet::new(),
        roles: BTreeMap::new(),
        sem: BTreeMap::new(),
        opens: BTreeMap::new(),
        fires: BTreeMap::new(),
        door_fires: BTreeMap::new(),
        given: BTreeSet::new(),
        ports: BTreeMap::new(),
        storeys: BTreeMap::new(),
    };
    let skips: Vec<String> = compiling(ed, |cx| {
        f(cx, &mut sy).map(|()| cx.skips.iter().map(|s| format!("{} {}: {}", s.cat, s.id, s.why)).collect())
    })
    .map_err(|e| e.0)?;
    ed.model.settle_derived().unwrap();
    let mut out = Recs::new();
    for (rel, mut r) in sy.recs {
        if sy.fresh.contains(&rel) {
            r.row = row_hash(&ed.model, &r.table, r.id).unwrap().unwrap_or(0);
        }
        let read = Rec::parse(&r.line(rel)).unwrap();
        assert_eq!(read, (rel, r));
        out.insert(read.0, read.1);
    }
    Ok((out, skips))
}

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    ed
}

fn ids(recs: &Recs) -> Vec<i64> {
    recs.values().map(|r| r.id).collect()
}

fn types(ed: &mut Editor, family: &str) -> Vec<i64> {
    let fam = ed.model.load_library_family(family).unwrap();
    ed.model.comp_types(fam).unwrap().into_iter().map(|t| t.0).collect()
}

fn comp(rel: u32, level: i64, ctype: i64, at: P3) -> Want {
    let ctype = type_ref("comp_type", ctype);
    let elem = NewElem::Comp { level, ctype, at, rotation: 0.0, host: None, scale: 1.0, min_clear: 0.0, values: vec![], named: None };
    Want { rel, table: "comp", elem, role: None, wall_rel: None }
}

fn beam(rel: u32, level: i64, mtype: i64, z: f64) -> Want {
    let mtype = Some(type_ref("member_type", mtype));
    let elem = NewElem::Beam { level, mtype, a: (0.0, 0.0, z), b: (5.0, 0.0, z) };
    Want { rel, table: "beam", elem, role: None, wall_rel: None }
}

fn section(ed: &mut Editor, b: f64) -> i64 {
    ed.model.add_member_type(&format!("revise-{b}"), &MemberShape::Rect { b, h: 0.4 }, "Concrete").unwrap()
}

fn duct(level: i64, d: f64, a: P3, b: P3) -> RunSpec {
    RunSpec::new(0, level, MepSection::new(MepDomain::Duct, MepShape::Round { d }), vec![a, b])
}

fn net(name: &str, runs: &[RunSpec]) -> MepBuild {
    net_of(name, SystemKind::SupplyAir, runs)
}

fn net_of(name: &str, kind: SystemKind, runs: &[RunSpec]) -> MepBuild {
    MepBuild {
        systems: vec![(name.to_string(), kind)],
        runs: runs.iter().map(|r| (SysRef::New(0), r.clone())).collect(),
        ..MepBuild::default()
    }
}

fn sync_net(ed: &mut Editor, prev: &Recs, build: MepBuild) -> (Recs, Vec<String>) {
    step(ed, prev, |cx, sy| sync_mep(cx, &mut vec![], sy, [slots::WATER, slots::CIRCUITS], build))
}

fn kind_of(ed: &Editor, name: &str) -> SystemKind {
    ed.model.mep_systems().unwrap().into_iter().find(|s| s.name == name).unwrap().kind
}

/// The sync's refusal, or None when it went through.
fn refusal(ed: &mut Editor, prev: &Recs, build: MepBuild) -> Option<String> {
    try_step(ed, prev, |cx, sy| sync_mep(cx, &mut vec![], sy, [slots::WATER, slots::CIRCUITS], build)).err()
}

#[test]
fn a_system_the_project_made_takes_the_kind_the_revision_asks() {
    let mut ed = editor();
    let run = duct(ed.level, 0.2, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5));
    let (was, _) = sync_net(&mut ed, &Recs::new(), net_of("E1", SystemKind::ExhaustAir, &[run.clone()]));
    let (now, skips) = sync_net(&mut ed, &was, net_of("E1", SystemKind::ReturnAir, &[run]));
    assert!(skips.is_empty(), "{skips:?}");
    assert_eq!(kind_of(&ed, "E1"), SystemKind::ReturnAir);
    assert_eq!(ids(&now), ids(&was), "the run keeps its id");
}

#[test]
fn a_system_made_or_changed_by_hand_keeps_its_kind_and_the_revision_says_why() {
    let mut ed = editor();
    let run = duct(ed.level, 0.2, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5));
    ed.model.add_mep_system("E1", SystemKind::ExhaustAir).unwrap();
    let why = refusal(&mut ed, &Recs::new(), net_of("E1", SystemKind::ReturnAir, &[run.clone()])).expect("refused");
    assert!(why.contains("made or changed by hand") && why.contains("Rename"), "{why}");
    assert_eq!(kind_of(&ed, "E1"), SystemKind::ExhaustAir);
    // made by the project, then recoloured by hand: kept as well
    let mut ed = editor();
    let (was, _) = sync_net(&mut ed, &Recs::new(), net_of("E2", SystemKind::ExhaustAir, &[run.clone()]));
    ed.model.sql().execute("UPDATE mep_system SET color=8421504 WHERE name='E2'", []).unwrap();
    let why = refusal(&mut ed, &was, net_of("E2", SystemKind::ReturnAir, &[run])).expect("refused");
    assert!(why.contains("made or changed by hand"), "{why}");
    assert_eq!(kind_of(&ed, "E2"), SystemKind::ExhaustAir);
}

#[test]
fn a_run_of_another_size_and_length_keeps_its_id_and_its_lock() {
    let mut ed = editor();
    let l = ed.level;
    let of = |d: f64, x: f64| net("Revised", &[duct(l, d, (0.0, 0.0, 2.5), (x, 0.0, 2.5))]);
    let (was, _) = sync_net(&mut ed, &Recs::new(), of(0.2, 5.0));
    let id = ids(&was)[0];
    ed.model.set_param_lock(&[("mep_run", id, "Note")]).unwrap();
    let (now, skips) = sync_net(&mut ed, &was, of(0.25, 6.0));
    assert_eq!(ids(&now), [id]);
    assert!(skips.is_empty(), "{skips:?}");
    assert!(ed.model.param_locked("mep_run", id, "Note").unwrap());
    let run = ed.model.mep_run(id).unwrap();
    assert_eq!((run.section.shape, run.points[1]), (MepShape::Round { d: 0.25 }, (6.0, 0.0, 2.5)));
    // and again, from the record of the run written over
    let (again, skips) = sync_net(&mut ed, &now, of(0.2, 5.0));
    assert_eq!(ids(&again), [id]);
    assert!(skips.is_empty(), "{skips:?}");
}

#[test]
fn a_run_next_to_the_one_that_goes_is_another_run() {
    let mut ed = editor();
    let l = ed.level;
    let first = duct(l, 0.2, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5));
    let next = duct(l, 0.2, (5.0, 0.0, 2.5), (9.0, 0.0, 2.5));
    let (was, _) = sync_net(&mut ed, &Recs::new(), net("Revised", &[first]));
    let stays = duct(l, 0.2, (0.0, 9.0, 2.5), (5.0, 9.0, 2.5));
    // the id of the run that goes is not the last: it is not given out again
    ed.model.mep_build(&net("Drawn", &[stays])).unwrap();
    let (now, _) = sync_net(&mut ed, &was, net("Revised", &[next]));
    assert_eq!(now.len(), 1);
    assert_ne!(ids(&now), ids(&was));
    assert_eq!(ed.model.mep_runs(None).unwrap().len(), 2);
}

fn note(ed: &mut Editor, id: i64, text: &str) {
    ed.model.set_prop("mep_run", id, "Note", Some((Value::Text(text.into()), ""))).unwrap();
}

/// The number of the run that goes is the last one: the other run still does not get it, and
/// the note made by hand is named, not lost in silence.
#[test]
fn the_note_on_a_replaced_run_is_named_and_no_other_run_gets_its_number() {
    let mut ed = editor();
    let l = ed.level;
    let at = |y: f64| net("Revised", &[duct(l, 0.2, (0.0, y, 2.5), (5.0, y, 2.5))]);
    let (was, _) = sync_net(&mut ed, &Recs::new(), at(0.0));
    let id = ids(&was)[0];
    note(&mut ed, id, "check the hanger");
    let (now, skips) = sync_net(&mut ed, &was, at(9.0));
    assert_eq!(now.len(), 1);
    assert_ne!(ids(&now), [id]);
    assert!(ed.model.mep_run(id).is_err());
    assert!(ed.model.props("mep_run", id).unwrap().is_empty());
    assert!(ed.model.props("mep_run", ids(&now)[0]).unwrap().is_empty());
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert!(skips[0].contains(&format!("mep_run {id}")) && skips[0].contains("Note = check the hanger"), "{skips:?}");
}

/// Not named: a run nobody edited.
#[test]
fn a_replaced_run_without_edits_is_not_named() {
    let mut ed = editor();
    let l = ed.level;
    let at = |y: f64| net("Revised", &[duct(l, 0.2, (0.0, y, 2.5), (5.0, y, 2.5))]);
    let (was, _) = sync_net(&mut ed, &Recs::new(), at(0.0));
    let (_, skips) = sync_net(&mut ed, &was, at(9.0));
    assert!(skips.is_empty(), "{skips:?}");
}

#[test]
fn every_note_on_a_run_that_stays_or_is_resized_stays_on_it() {
    let mut ed = editor();
    let l = ed.level;
    let of = |d: f64| net("Revised", &[duct(l, d, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5)), duct(l, 0.2, (0.0, 4.0, 2.5), (5.0, 4.0, 2.5))]);
    let (was, _) = sync_net(&mut ed, &Recs::new(), of(0.2));
    for id in ids(&was) {
        note(&mut ed, id, "mine");
    }
    let (now, skips) = sync_net(&mut ed, &was, of(0.25));
    assert_eq!(ids(&now), ids(&was));
    assert!(skips.is_empty(), "{skips:?}");
    assert!(ids(&now).iter().all(|id| ed.model.props("mep_run", *id).unwrap().len() == 1));
}

/// A generated house with a storey more: every note is on the run it was made on (same system and
/// storey) or named as gone; none moves to another run.
#[test]
fn a_house_with_a_storey_more_moves_no_note_to_another_run() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, floors: u32| -> Vec<(i64, String)> {
        let input = json!({"typology": "house", "floors": floors, "services": true});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| {
            compile_one(cx, &op).map(|_| ()).map_err(|e| e.0).unwrap();
            cx.skips.iter().map(|s| (s.id, s.why.clone())).collect()
        })
    };
    let place = |ed: &Editor, id: i64| {
        let s = ed.model.mep_run(id).unwrap();
        let sys = ed.model.mep_systems().unwrap().into_iter().find(|x| x.id == s.system).unwrap().name;
        (sys, s.level)
    };
    set(&mut ed, 2);
    let mut was = vec![];
    for id in ed.model.mep_runs(None).unwrap() {
        note(&mut ed, id, &format!("run {id}"));
        was.push((id, place(&ed, id)));
    }
    assert!(!was.is_empty());
    let named = set(&mut ed, 3);
    for (id, at) in &was {
        if ed.model.mep_run(*id).is_ok() {
            assert_eq!(&place(&ed, *id), at, "run {id} is another run now");
            assert_eq!(ed.model.props("mep_run", *id).unwrap().len(), 1, "run {id}");
        } else {
            assert!(named.iter().any(|n| n.0 == *id && n.1.contains(&format!("run {id}"))), "run {id} went unnamed");
            assert!(ed.model.props("mep_run", *id).unwrap().is_empty(), "run {id}");
        }
    }
}

#[test]
fn a_run_stored_by_an_earlier_program_is_built_anew() {
    let mut ed = editor();
    let l = ed.level;
    let of = |d: f64| net("Revised", &[duct(l, d, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5))]);
    let (mut was, _) = sync_net(&mut ed, &Recs::new(), of(0.2));
    for r in was.values_mut() {
        r.what = None;
    }
    let (now, _) = sync_net(&mut ed, &was, of(0.25));
    assert_eq!(ed.model.mep_runs(None).unwrap(), ids(&now));
    assert!(now.values().all(|r| r.what.is_some()));
}

/// The id of the run deleted by hand is given to a run of another network, which is neither
/// claimed nor deleted for the stored one, in this revision and in the next.
#[test]
fn the_last_run_deleted_by_hand_leaves_no_double_after_two_revisions() {
    let mut ed = editor();
    let l = ed.level;
    let a = duct(l, 0.2, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5));
    let b = duct(l, 0.2, (0.0, 3.0, 2.5), (5.0, 3.0, 2.5));
    let more = duct(l, 0.2, (0.0, 6.0, 2.5), (5.0, 6.0, 2.5));
    let both = |ed: &mut Editor, prev: &Recs, first: &[RunSpec]| {
        let (first, second) = (net("First", first), net("Second", std::slice::from_ref(&b)));
        step(ed, prev, |cx, sy| {
            sync_mep(cx, &mut vec![], sy, [slots::WATER, slots::CIRCUITS], first)?;
            sync_mep(cx, &mut vec![], sy, [slots::SPRINKLER, slots::CIRCUITS], second)
        })
    };
    let (mut recs, _) = both(&mut ed, &Recs::new(), std::slice::from_ref(&a));
    let last = *ed.model.mep_runs(None).unwrap().last().unwrap();
    ed.model.delete_mep_run(last).unwrap();
    for _ in 0..2 {
        let (now, skips) = both(&mut ed, &recs, &[a.clone(), more.clone()]);
        assert!(skips.is_empty(), "{skips:?}");
        let mut of = ids(&now);
        of.sort_unstable();
        assert_eq!(of, ed.model.mep_runs(None).unwrap(), "one record for every run");
        assert_eq!(of.len(), 3);
        recs = now;
    }
}

#[test]
fn a_pinned_run_the_plan_changes_stays_and_is_named() {
    let mut ed = editor();
    let l = ed.level;
    let of = |d: f64| net("Revised", &[duct(l, d, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5))]);
    let (was, _) = sync_net(&mut ed, &Recs::new(), of(0.2));
    let id = ids(&was)[0];
    ed.model.pin(&[("mep_run", id)]).unwrap();
    let (now, skips) = sync_net(&mut ed, &was, of(0.25));
    assert_eq!(ids(&now), [id]);
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert_eq!(ed.model.mep_run(id).unwrap().section.shape, MepShape::Round { d: 0.2 });
    assert!(ed.model.is_pinned("mep_run", id).unwrap());
}

/// Components and beams are written in place by their slot.
#[test]
fn a_higher_storey_keeps_its_two_equal_fixtures_and_its_beam() {
    let mut ed = editor();
    let l3 = ed.model.add_level("Revised", 3.0).unwrap();
    let l33 = ed.model.add_level("Higher", 3.3).unwrap();
    let ctype = types(&mut ed, "CRAH Unit")[0];
    let mtype = section(&mut ed, 0.2);
    let all = |ed: &mut Editor, prev: &Recs, l: i64, z: f64| {
        step(ed, prev, |cx, sy| {
            let two = vec![comp(0, l, ctype, (1.0, 1.0, 0.0)), comp(1, l, ctype, (2.0, 1.0, 0.0))];
            sync_group(cx, &mut vec![], sy, two)?;
            sync_group(cx, &mut vec![], sy, vec![beam(10, l, mtype, z)])
        })
    };
    let (was, _) = all(&mut ed, &Recs::new(), l3, 2.8);
    let (now, skips) = all(&mut ed, &was, l33, 3.1);
    assert!(skips.is_empty(), "{skips:?}");
    assert_eq!(ids(&now), ids(&was));
    assert_eq!(ed.model.component(now[&1].id).unwrap().level, l33);
    assert_eq!(ed.model.beam(now[&10].id).unwrap().level, l33);
}

#[test]
fn a_beam_of_another_section_is_the_same_beam_pinned_or_not() {
    let mut ed = editor();
    let l = ed.level;
    let (thin, thick) = (section(&mut ed, 0.2), section(&mut ed, 0.3));
    let set = |ed: &mut Editor, prev: &Recs, t: i64| {
        step(ed, prev, |cx, sy| sync_group(cx, &mut vec![], sy, vec![beam(0, l, t, 2.8)]))
    };
    let (was, _) = set(&mut ed, &Recs::new(), thin);
    let id = ids(&was)[0];
    let (now, _) = set(&mut ed, &was, thick);
    assert_eq!(ids(&now), [id]);
    assert_eq!(ed.model.beam(id).unwrap().member_type, thick);
    ed.model.pin(&[("beam", id)]).unwrap();
    let (now, _) = set(&mut ed, &now, thin);
    assert_eq!(ids(&now), [id]);
    assert_eq!(ed.model.beam(id).unwrap().member_type, thin);
    assert!(ed.model.is_pinned("beam", id).unwrap());
}

#[test]
fn a_vav_box_of_another_type_is_the_same_box() {
    let mut ed = editor();
    let l = ed.level;
    let t = types(&mut ed, "VAV Box");
    let set = |ed: &mut Editor, prev: &Recs, t: i64| {
        step(ed, prev, |cx, sy| sync_group(cx, &mut vec![], sy, vec![comp(0, l, t, (1.0, 1.0, 2.4))]))
    };
    let (was, _) = set(&mut ed, &Recs::new(), t[0]);
    let (now, _) = set(&mut ed, &was, t[1]);
    assert_eq!(ids(&now), ids(&was));
    assert_eq!(ed.model.component(ids(&now)[0]).unwrap().ctype, t[1]);
}

#[test]
fn the_first_pipe_to_a_standing_data_centre_unit_joins_its_port() {
    let mut ed = editor();
    let l = ed.level;
    let sql = "SELECT elevation FROM level WHERE id=?1";
    let z: f64 = ed.model.sql().query_row(sql, [l], |r| r.get(0)).unwrap();
    let spec = project::parse_spec(&json!({"typology": "office", "floors": 1})).unwrap();
    let unit = DcUnit {
        kind: Kind::Crah,
        family: "CRAH Unit".into(),
        ty: "CRAH 100 kW".into(),
        storey: 0,
        at: (5.0, 5.0),
        z: 0.0,
        rot: 0.0,
        path: 0,
    };
    let mut dc = GDc { units: vec![unit], ..GDc::default() };
    let set = |ed: &mut Editor, prev: &Recs, dc: &GDc| {
        step(ed, prev, |cx, sy| dc_plan::sync(cx, &mut vec![], sy, &spec, dc, &[l]))
    };
    let (was, _) = set(&mut ed, &Recs::new(), &dc);
    let id = ids(&was)[0];
    let ports = ed.model.component_ports(Some(id)).unwrap();
    let at = ports.iter().find(|p| p.name == "CHWS").unwrap().at;
    let from = (at.0, at.1, at.2 - z);
    dc.runs.push(DcRun {
        net: Net::ChwSupply,
        storey: 0,
        points: vec![from, (from.0, from.1 - 3.0, from.2)],
        dn: 80,
        tray: (0.0, 0.0),
        caps: (false, true),
    });
    dc.links.push(DcLink { unit: 0, connector: "CHWS".into(), net: Net::ChwSupply });
    let (now, _) = set(&mut ed, &was, &dc);
    assert!(ids(&now).contains(&id));
    assert_eq!(ed.model.mep_runs(None).unwrap().len(), 1);
    let links = ed.model.mep_port_links(None).unwrap();
    assert!(links.iter().any(|x| x.comp == id && x.connector == "CHWS" && x.system.is_some()));
}

/// The record of a pinned run keeps its old intent: the same plan changes it once it is free.
#[test]
fn a_pinned_data_centre_run_is_revised_once_it_is_unpinned() {
    let mut ed = editor();
    let l = ed.level;
    let spec = project::parse_spec(&json!({"typology": "office", "floors": 1})).unwrap();
    let set = |ed: &mut Editor, prev: &Recs, dn: u32| {
        let points = vec![(0.0, 0.0, 2.5), (5.0, 0.0, 2.5)];
        let run = DcRun { net: Net::ChwSupply, storey: 0, points, dn, tray: (0.0, 0.0), caps: (true, true) };
        let dc = GDc { runs: vec![run], ..GDc::default() };
        step(ed, prev, |cx, sy| dc_plan::sync(cx, &mut vec![], sy, &spec, &dc, &[l]))
    };
    let (was, _) = set(&mut ed, &Recs::new(), 80);
    let id = ids(&was)[0];
    ed.model.pin(&[("mep_run", id)]).unwrap();
    let (held, skips) = set(&mut ed, &was, 100);
    assert_eq!((ids(&held), skips.len()), (vec![id], 1), "{skips:?}");
    assert_eq!(ed.model.mep_run(id).unwrap().dn, Some(80));
    ed.model.unpin(&[("mep_run", id)]).unwrap();
    let (now, skips) = set(&mut ed, &held, 100);
    assert!(skips.is_empty(), "{skips:?}");
    assert_eq!(ids(&now), [id]);
    assert_eq!(ed.model.mep_run(id).unwrap().dn, Some(100));
}

/// A generated house with higher storeys: runs the plan changed keep their id and their lock.
#[test]
fn a_house_with_higher_storeys_keeps_locks_on_runs_that_changed() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, height: f64| {
        let input = json!({"typology": "house", "floors": 2, "services": true, "floor_height": height});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
    };
    set(&mut ed, 3.0);
    let runs = ed.model.mep_runs(None).unwrap();
    let was: Vec<(i64, RunSpec)> = runs.into_iter().map(|i| (i, ed.model.mep_run(i).unwrap())).collect();
    assert!(!was.is_empty());
    for (id, _) in &was {
        ed.model.set_param_lock(&[("mep_run", *id, "Note")]).unwrap();
    }
    set(&mut ed, 3.3);
    let m = &ed.model;
    let kept = was.iter().filter(|(id, s)| {
        m.param_locked("mep_run", *id, "Note").unwrap() && m.mep_run(*id).is_ok_and(|now| now.points != s.points)
    });
    assert!(kept.count() > 0, "every run that changed lost its lock");
    let recs = load(m, "P1").unwrap().recs;
    let mut runs: Vec<i64> = recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    runs.sort_unstable();
    assert_eq!(runs, m.mep_runs(None).unwrap(), "one record for every run");
}

fn block(ed: &mut Editor, floors: u32) {
    let input = json!({"typology": "apartment_section", "floors": floors});
    let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
    compiling(ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
}

/// The cover of the stair head changed by hand stays at its old height, over the stair of the new
/// top storey: that stair opens it.
#[test]
fn a_stair_of_a_new_storey_opens_the_cover_changed_by_hand() {
    let mut ed = editor();
    block(&mut ed, 9);
    let row = |ed: &Editor, id: i64| -> (i64, f64) {
        let q = "SELECT level, offset FROM slab WHERE id=?1";
        ed.model.sql().query_row(q, [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    };
    let q = "SELECT id FROM slab ORDER BY offset DESC LIMIT 1";
    let cover: i64 = ed.model.sql().query_row(q, [], |r| r.get(0)).unwrap();
    ed.model.sql().execute("UPDATE slab SET offset=offset-0.01 WHERE id=?1", [cover]).unwrap();
    let was = row(&ed, cover);
    assert!(was.1 > 1.0, "not the cover of the stair head: {was:?}");
    block(&mut ed, 10);
    assert_eq!(row(&ed, cover), was, "changed by hand: kept");
    let q = "SELECT CAST(p.value AS INTEGER) FROM prop p JOIN shaft s ON s.id=p.ref \
             WHERE p.kind='stair_well' AND p.key='stair' AND s.level=?1 AND s.top_offset=?2 LIMIT 1";
    let stair: i64 = ed.model.sql().query_row(q, rusqlite::params![was.0, was.1], |r| r.get(0)).expect("an opening in the cover");
    assert!(ed.model.cut_stair_well(stair, 0.05).unwrap().is_empty(), "the stair runs into a closed slab");
}

/// The stair of a new top storey is added while the cover of the old stair head is still at its
/// old height: the project moves that cover and opens its slabs itself.
#[test]
fn a_block_with_a_storey_more_has_the_shafts_of_one_built_so() {
    let shafts = |floors: &[u32]| {
        let mut ed = editor();
        for n in floors {
            block(&mut ed, *n);
        }
        let q = "SELECT count(*) FROM prop WHERE kind='stair_well' AND key='stair'";
        let wells: i64 = ed.model.sql().query_row(q, [], |r| r.get(0)).unwrap();
        (ed.model.shaft_ids().unwrap().len(), wells)
    };
    assert_eq!(shafts(&[9, 10]), shafts(&[10]));
}

/// One item as the draft runs it; its steps.
fn item(ed: &mut Editor, floors: u32, height: f64) -> Vec<ModelStep> {
    let input = json!({"typology": "house", "floors": floors, "services": true, "floor_height": height});
    let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
    compiling(ed, |cx| compile_one(cx, &op).map_err(|e| e.0)).unwrap()
}

fn all_runs(ed: &Editor) -> String {
    let m = &ed.model;
    let runs: Vec<(i64, RunSpec)> = m.mep_runs(None).unwrap().into_iter().map(|i| (i, m.mep_run(i).unwrap())).collect();
    format!("{runs:?}")
}

fn applied(ed: &mut Editor, steps: Vec<ModelStep>) {
    let base_head = ed.model.change_head();
    let plan = crate::ai::plan::CompiledPlan { base_head, steps: std::sync::Arc::new(steps) };
    crate::ai::exec::apply(ed, &plan).unwrap();
}

/// A device moved after a revision in the same plan takes its run along on Apply as in the draft.
#[test]
fn a_device_moved_after_a_revision_in_one_plan_is_followed_on_apply_as_in_the_draft() {
    let (mut draft, mut real) = (editor(), editor());
    for ed in [&mut draft, &mut real] {
        let steps = item(&mut editor(), 2, 3.0);
        applied(ed, steps);
    }
    let mut steps = item(&mut draft, 2, 3.3);
    let devices: Vec<i64> = load(&draft.model, "P1").unwrap().recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect();
    let mut followed = false;
    for id in devices {
        let (top, before) = (draft.model.op_top().unwrap(), all_runs(&draft));
        let mut spec = draft.model.component(id).unwrap();
        spec.at.0 += 0.05;
        let mut moved = vec![];
        let res = compiling(&mut draft, |cx| crate::ai::plan::push(cx, &mut moved, ModelStep::Comp { id, spec }).map(|_| ()));
        if res.is_ok() && all_runs(&draft) != before {
            steps.extend(moved);
            followed = true;
            break;
        }
        draft.model.rollback_to(top).unwrap();
    }
    assert!(followed, "no device of the house has a run that follows it");
    applied(&mut real, steps);
    assert_eq!(all_runs(&real), all_runs(&draft));
}

/// A project created and revised in one plan lands as the draft showed it.
#[test]
fn a_project_created_and_revised_in_one_plan_applies_as_drafted() {
    let (mut draft, mut real) = (editor(), editor());
    let mut steps = item(&mut draft, 2, 3.0);
    steps.extend(item(&mut draft, 2, 3.3));
    applied(&mut real, steps);
    assert_eq!(all_runs(&real), all_runs(&draft));
    let recs = load(&real.model, "P1").unwrap().recs;
    let mut runs: Vec<i64> = recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    runs.sort_unstable();
    assert_eq!(runs, real.model.mep_runs(None).unwrap(), "one record for every run");
}

/// A higher storey moves the levels and rewrites the walls on them: the revision still changes
/// those walls, and their openings fit.
#[test]
fn a_higher_storey_revises_the_walls_the_level_move_rewrote() {
    let mut ed = editor();
    for height in [3.0, 3.3] {
        let input = json!({"typology": "house", "floors": 2, "services": false, "floor_height": height});
        let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
        let kept = compiling(&mut ed, |cx| compile_one(cx, &op).map(|_| cx.skips.iter().map(|s| s.why.clone()).collect::<Vec<_>>()).map_err(|e| e.0));
        let kept = kept.unwrap_or_else(|e| panic!("{height}: {e}"));
        assert!(!kept.iter().any(|w| w.contains("by hand")), "{height}: {kept:?}");
    }
}

/// A wall changed by hand before a level move stays the person's own, revision after revision;
/// every other wall follows, and one Undo takes a revision back with its records.
#[test]
fn a_wall_changed_by_hand_stays_across_level_moves() {
    let revise = |ed: &mut Editor, height: f64| {
        let input = json!({"typology": "house", "floors": 2, "services": false, "floor_height": height});
        let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| {
            let steps = compile_one(cx, &op).map_err(|e| e.0).unwrap();
            let kept: Vec<(String, i64)> = cx.skips.iter().filter(|s| s.why.contains("by hand")).map(|s| (s.cat.clone(), s.id)).collect();
            (steps, kept)
        })
    };
    let one = |ed: &Editor, sql: &str| ed.model.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    let (mut draft, mut real) = (editor(), editor());
    let first = revise(&mut editor(), 3.0).0;
    applied(&mut draft, first.clone());
    applied(&mut real, first);
    // a wall without openings, so the revised openings have nothing to fit into it
    let wall = one(&draft, "SELECT min(id) FROM wall WHERE id NOT IN (SELECT wall FROM opening)");
    let other = one(&draft, &format!("SELECT min(id) FROM wall_type WHERE id<>(SELECT wtype FROM wall WHERE id={wall})"));
    for ed in [&mut draft, &mut real] {
        ed.model.set_wall_type(wall, other).unwrap();
    }
    let mut before = load(&real.model, "P1").unwrap().recs;
    for height in [3.3, 3.4] {
        before = load(&real.model, "P1").unwrap().recs;
        let (steps, kept) = revise(&mut draft, height);
        assert_eq!(kept, vec![("wall".to_string(), wall)], "{height}");
        applied(&mut real, steps);
        assert_eq!(one(&real, &format!("SELECT wtype FROM wall WHERE id={wall}")), other, "{height}");
    }
    assert_ne!(load(&real.model, "P1").unwrap().recs, before);
    real.undo();
    assert_eq!(load(&real.model, "P1").unwrap().recs, before);
    assert_eq!(one(&real, &format!("SELECT wtype FROM wall WHERE id={wall}")), other);
}

/// One house of two storeys without services, revised to `height`: its steps and what was kept.
fn house(ed: &mut Editor, height: f64) -> (Vec<ModelStep>, Vec<(String, i64)>) {
    let input = json!({"typology": "house", "floors": 2, "services": false, "floor_height": height});
    let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
    compiling(ed, |cx| {
        let steps = compile_one(cx, &op).map_err(|e| e.0).unwrap_or_else(|e| panic!("{height}: {e}"));
        let kept = cx.skips.iter().filter(|s| s.why.contains("by hand")).map(|s| (s.cat.clone(), s.id)).collect();
        (steps, kept)
    })
}

/// The openings on the walls `walls`, as stored.
fn openings_on(ed: &Editor, walls: &str) -> String {
    let sql = format!("SELECT group_concat(id||' '||wall||' '||along||' '||width||' '||sill||' '||height, ';') \
        FROM (SELECT * FROM opening WHERE wall IN ({walls}) ORDER BY id)");
    ed.model.sql().query_row(&sql, [], |r| r.get::<_, String>(0)).unwrap()
}

/// Every wall with an opening is changed by hand, then the storeys get higher twice: their
/// openings stay where they are and are listed, and one Undo takes a revision back.
fn openings_stay_with_hand_walls(change: impl Fn(&mut Editor, i64)) {
    let (mut draft, mut real) = (editor(), editor());
    let first = house(&mut editor(), 3.0).0;
    applied(&mut draft, first.clone());
    applied(&mut real, first);
    let ids = |ed: &Editor| -> Vec<i64> {
        let mut st = ed.model.sql().prepare("SELECT DISTINCT wall FROM opening ORDER BY wall").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        v
    };
    let walls = ids(&draft);
    for ed in [&mut draft, &mut real] {
        for w in &walls {
            change(ed, *w);
        }
    }
    let list = walls.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let held = openings_on(&real, &list);
    let mut before = load(&real.model, "P1").unwrap().recs;
    for height in [3.3, 3.4] {
        before = load(&real.model, "P1").unwrap().recs;
        let (steps, kept) = house(&mut draft, height);
        assert!(kept.iter().any(|k| k.0 == "opening"), "{height}: {kept:?}");
        applied(&mut real, steps);
        assert_eq!(openings_on(&real, &list), held, "{height}");
    }
    real.undo();
    assert_eq!(load(&real.model, "P1").unwrap().recs, before);
    assert_eq!(openings_on(&real, &list), held);
}

#[test]
fn openings_stay_with_walls_retyped_by_hand() {
    openings_stay_with_hand_walls(|ed, wall| {
        let sql = "SELECT min(id) FROM wall_type WHERE id<>(SELECT wtype FROM wall WHERE id=?1)";
        let other = ed.model.sql().query_row(sql, [wall], |r| r.get(0)).unwrap();
        ed.model.set_wall_type(wall, other).unwrap();
    });
}

#[test]
fn openings_stay_with_walls_raised_by_hand() {
    openings_stay_with_hand_walls(|ed, wall| {
        let sql = "SELECT ax, ay, bx, by, level, base_offset, height, wtype FROM wall WHERE id=?1";
        let spec = ed.model.sql().query_row(sql, [wall], |r| {
            Ok(WallSpec {
                a: (r.get(0)?, r.get(1)?),
                b: (r.get(2)?, r.get(3)?),
                level: r.get(4)?,
                base_offset: r.get(5)?,
                height: r.get::<_, f64>(6)? + 0.2,
                wall_type: r.get(7)?,
                offset0: None,
            })
        });
        let before = row_hash(&ed.model, "wall", wall).unwrap();
        ed.model.apply_edits(&[Edit::Wall { id: wall, spec: spec.unwrap(), bulge: 0.0 }]).unwrap();
        assert_ne!(row_hash(&ed.model, "wall", wall).unwrap(), before, "wall {wall} was not raised");
    });
}

#[test]
fn a_new_opening_goes_into_a_hand_wall_only_where_it_fits() {
    let mut ed = editor();
    house(&mut ed, 3.0);
    let prev = load(&ed.model, "P1").unwrap().recs;
    let sql = "SELECT id FROM wall WHERE id NOT IN (SELECT wall FROM opening) ORDER BY id LIMIT 1";
    let wall: i64 = ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap();
    let len = ed.model.wall_length(wall).unwrap();
    let want = |rel: u32, along: f64| Want {
        rel,
        table: "opening",
        elem: NewElem::Opening { wall: type_ref("wall", wall), along, width: 0.6, height: 1.0, sill: 0.9, kind: "window".into() },
        role: None,
        wall_rel: Some(900_000),
    };
    let (recs, skips) = step(&mut ed, &prev, |cx, sy| {
        sy.held.insert(wall);
        cx.slots.insert(900_000, wall);
        let mut out = vec![];
        sync_group(cx, &mut out, sy, vec![want(900_001, len - 0.2), want(900_002, 0.2)])
    });
    assert!(!recs.contains_key(&900_001), "{skips:?}");
    assert!(recs.contains_key(&900_002), "{skips:?}");
    assert!(skips.iter().any(|s| s.starts_with(&format!("wall {wall}: ")) && s.contains("left out")), "{skips:?}");
}

#[test]
fn an_opening_the_revision_removes_stays_in_a_hand_wall_and_is_named() {
    let mut ed = editor();
    house(&mut ed, 3.0);
    let prev = load(&ed.model, "P1").unwrap().recs;
    let on = |id: i64| ed.model.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
    let openings: Vec<(u32, i64, i64)> = prev.iter().filter(|(_, r)| r.table == "opening").map(|(rel, r)| (*rel, r.id, on(r.id))).collect();
    let (kept_rel, kept, wall) = openings[0];
    let &(gone_rel, gone, _) = openings.iter().find(|o| o.2 != wall).unwrap();
    let asked: BTreeSet<u32> = prev.keys().copied().filter(|rel| *rel != kept_rel && *rel != gone_rel).collect();
    let (recs, skips) = step(&mut ed, &prev, |cx, sy| {
        sy.held.insert(wall);
        delete_gone(cx, &mut vec![], sy, &asked)
    });
    let exists = |id: i64| ed.model.sql().query_row("SELECT count(*) FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!((exists(kept), exists(gone)), (1, 0), "{skips:?}");
    assert_eq!(recs.get(&kept_rel).map(|r| r.id), Some(kept), "{skips:?}");
    let named = format!("opening {kept}: its wall {wall} was changed by hand: kept although the revision removes it");
    assert_eq!(skips, vec![named]);
}

/// Two cooling units, their records, and the places of their chilled water connectors.
fn two_units(ed: &mut Editor) -> (Recs, [i64; 2], [P3; 2]) {
    let l = ed.level;
    let spec = project::parse_spec(&json!({"typology": "office", "floors": 1})).unwrap();
    let unit = |x: f64| DcUnit {
        kind: Kind::Crah,
        family: "CRAH Unit".into(),
        ty: "CRAH 100 kW".into(),
        storey: 0,
        at: (x, 5.0),
        z: 0.0,
        rot: 0.0,
        path: 0,
    };
    let dc = GDc { units: vec![unit(5.0), unit(25.0)], ..GDc::default() };
    let (recs, _) = step(ed, &Recs::new(), |cx, sy| dc_plan::sync(cx, &mut vec![], sy, &spec, &dc, &[l]));
    let comps: Vec<i64> = recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect();
    let units = [comps[0], comps[1]];
    let at = units.map(|u| ed.model.component_ports(Some(u)).unwrap().into_iter().find(|p| p.name == "CHWS").unwrap().at);
    (recs, units, at)
}

/// Chilled water runs linked to the connectors of both units.
fn piped(level: i64, units: [i64; 2], runs: &[Vec<P3>]) -> MepBuild {
    let section = MepSection::new(MepDomain::Pipe, MepShape::Round { d: 0.08 });
    let specs: Vec<RunSpec> = runs.iter().map(|p| RunSpec::new(0, level, section.clone(), p.clone())).collect();
    let mut build = net_of("CHW", SystemKind::ChilledWater, &specs);
    build.links = units.iter().map(|u| (*u, "CHWS".to_string(), SysRef::New(0))).collect();
    build
}

fn route(a: P3, b: P3, side: f64) -> Vec<P3> {
    vec![a, (a.0, a.1 + side, a.2), (b.0, b.1 + side, b.2), b]
}

/// A step that reads the keys, moves the units `dy` and syncs the network.
fn after_a_move(ed: &mut Editor, prev: &Recs, units: [i64; 2], dy: f64, build: MepBuild) -> Recs {
    step(ed, prev, |cx, sy| {
        net::keys_before(cx, sy)?;
        for u in units {
            let mut s = cx.ed.model.component(u)?;
            s.at.1 += dy;
            cx.ed.model.update_component(u, &s)?;
        }
        sync_mep(cx, &mut vec![], sy, [slots::WATER, slots::CIRCUITS], build)
    })
    .0
}

fn shifted(p: P3, dy: f64) -> P3 {
    (p.0, p.1 + dy, p.2)
}

fn runs_of(recs: &Recs) -> Vec<i64> {
    recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect()
}

/// A first build stores no key, as 2.1.0 wrote it: the revision reads it before devices move.
#[test]
fn a_run_without_a_stored_key_follows_its_two_connectors() {
    let mut ed = editor();
    let l = ed.level;
    let (units_recs, units, [a, b]) = two_units(&mut ed);
    let (mut was, _) = sync_net(&mut ed, &Recs::new(), piped(l, units, &[route(a, b, -3.0)]));
    assert!(was.values().all(|r| matches!(r.what, Some((_, None)))));
    let id = runs_of(&was);
    was.extend(units_recs);
    let next = piped(l, units, &[route(shifted(a, 10.0), shifted(b, 10.0), -3.0)]);
    let now = after_a_move(&mut ed, &was, units, 10.0, next);
    assert_eq!(runs_of(&now), id);
    assert_eq!(ed.model.mep_runs(None).unwrap(), id);
}

#[test]
fn the_twin_of_a_run_changed_by_hand_has_no_key_of_its_own() {
    let mut ed = editor();
    let l = ed.level;
    let (units_recs, units, [a, b]) = two_units(&mut ed);
    let build = piped(l, units, &[route(a, b, -3.0), route(a, b, 3.0)]);
    let (mut was, _) = sync_net(&mut ed, &Recs::new(), build);
    let ids = runs_of(&was);
    // the row of the second no longer is the stored one
    was.values_mut().find(|r| r.id == ids[1]).unwrap().row ^= 1;
    was.extend(units_recs);
    let next = piped(l, units, &[route(shifted(a, 10.0), shifted(b, 10.0), -3.0)]);
    let now = after_a_move(&mut ed, &was, units, 10.0, next);
    assert!(ed.model.mep_run(ids[1]).is_ok(), "the run changed by hand stays");
    assert!(runs_of(&now).iter().all(|id| !ids.contains(id) || *id == ids[1]), "{now:?}");
}

#[test]
fn a_run_moved_by_hand_off_its_connector_is_not_grabbed() {
    let mut ed = editor();
    let l = ed.level;
    let (units_recs, units, [a, _]) = two_units(&mut ed);
    let stub = |a: P3| vec![a, (a.0, a.1 - 3.0, a.2)];
    let (mut was, _) = sync_net(&mut ed, &Recs::new(), piped(l, units, &[stub(a)]));
    let id = runs_of(&was)[0];
    let mut off = ed.model.mep_run(id).unwrap();
    off.points[0].1 -= 1.0;
    ed.model.update_mep_run(id, &off).unwrap();
    let hand = ed.model.mep_run(id).unwrap();
    was.extend(units_recs);
    let next = piped(l, units, &[stub(shifted(a, 10.0))]);
    let now = after_a_move(&mut ed, &was, units, 10.0, next);
    assert_eq!(ed.model.mep_run(id).unwrap(), hand);
    assert_eq!(ed.model.mep_runs(None).unwrap().len(), 2, "{now:?}");
}

/// The first revision of a project with more storeys keeps the ids of the lower runs. It does not
/// prove the keys: the lower storeys do not move, so their runs are the stored ones unchanged.
#[test]
fn a_first_revision_with_more_storeys_keeps_the_runs_of_the_lower_ones() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, floors: u32| {
        let input = json!({"typology": "house", "floors": floors, "services": true});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
    };
    set(&mut ed, 2);
    let lower = |ed: &Editor| -> Vec<i64> {
        let sql = "SELECT r.id FROM mep_run r JOIN level l ON l.id=r.level \
                   WHERE l.elevation < 1.0 ORDER BY r.id";
        let mut st = ed.model.sql().prepare(sql).unwrap();
        st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    let was = lower(&ed);
    assert!(!was.is_empty());
    set(&mut ed, 3);
    let now = lower(&ed);
    assert!(was.iter().all(|id| now.contains(id)), "{was:?} {now:?}");
}

/// A project stored without keys (as 2.1.0 wrote it) whose layout the revision shifts far: its
/// runs between two connectors keep their ids and the note made by hand, by their keys alone.
#[test]
fn a_shifted_layout_keeps_the_runs_between_two_connectors_of_a_project_without_keys() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor| {
        let input = json!({"typology": "office", "floors": 2, "services": true});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
    };
    set(&mut ed);
    let stored = load(&ed.model, "P1").unwrap();
    let ids = |t: &str| -> Vec<i64> { stored.recs.values().filter(|r| r.table == t).map(|r| r.id).collect() };
    let comps: Vec<i64> =
        ids("comp").into_iter().filter(|c| ed.model.component(*c).unwrap().host == CompHost::None).collect();
    let ports: Vec<P3> =
        ed.model.component_ports(None).unwrap().into_iter().filter(|p| comps.contains(&p.comp)).map(|p| p.at).collect();
    let on = |e: &P3| ports.iter().any(|p| (p.0 - e.0).abs() + (p.1 - e.1).abs() + (p.2 - e.2).abs() < 0.005);
    let between: Vec<i64> = ids("mep_run")
        .into_iter()
        .filter(|id| {
            let p = ed.model.mep_run(*id).unwrap().points;
            on(&p[0]) && on(&p[p.len() - 1])
        })
        .collect();
    assert!(!between.is_empty(), "the office has no run between two connectors");
    for id in &between {
        note(&mut ed, *id, "mine");
    }
    // the model as if an earlier layout had put devices and runs 200 m away
    let away = |p: P3| (p.0 + 200.0, p.1 + 200.0, p.2);
    let before = ed.model.component(comps[0]).unwrap().at;
    for c in &comps {
        let mut s = ed.model.component(*c).unwrap();
        s.at = away(s.at);
        ed.model.update_component(*c, &s).unwrap();
    }
    for id in ids("mep_run") {
        let mut s = ed.model.mep_run(id).unwrap();
        s.points = s.points.into_iter().map(away).collect();
        ed.model.update_mep_run(id, &s).unwrap();
    }
    ed.model.settle_derived().unwrap();
    // records of that layout: the rows are as stored, the intents are not the planned ones
    let mut blocks: BTreeMap<u32, String> = BTreeMap::new();
    for (rel, mut r) in stored.recs.clone() {
        if r.table == "comp" || r.table == "mep_run" {
            assert!(r.what.is_none_or(|w| w.1.is_none()), "a first build stores no key");
            r.intent ^= 1;
            r.row = row_hash(&ed.model, &r.table, r.id).unwrap().unwrap();
        }
        let b = blocks.entry(rel / slots::PER_STOREY).or_default();
        b.push_str(&r.line(rel));
        b.push('\n');
    }
    for (b, t) in blocks {
        ed.model.set_prop(RECIPE, 0, &format!("P1|b{b}"), Some((Value::Text(t), ""))).unwrap();
    }
    set(&mut ed);
    assert_eq!(ed.model.component(comps[0]).unwrap().at, before, "the revision moves the devices back");
    for id in between {
        let p = ed.model.mep_run(id).expect("the run keeps its id").points;
        assert!(p[0].0 < 100.0, "run {id} was not written over");
        assert_eq!(ed.model.props("mep_run", id).unwrap().len(), 1, "run {id} lost the note");
    }
}
