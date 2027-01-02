// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A revision keeps the runs of the networks, and all else as it was kept before.

use std::collections::{HashMap, HashSet};

use ddc_gen::project::dc::{DcLink, DcRun, DcUnit, GDc, Kind, Net};
use ddc_model::{MemberShape, MepBuild, MepDomain, MepSection, MepShape, RunSpec, SysRef, SystemKind};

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
        rearranged: Default::default(),
        fresh: BTreeSet::new(),
        roles: BTreeMap::new(),
        sem: BTreeMap::new(),
        opens: BTreeMap::new(),
        fires: BTreeMap::new(),
        door_fires: BTreeMap::new(),
        given: BTreeSet::new(),
        own_key: Default::default(),
        ports: BTreeMap::new(),
        storeys: BTreeMap::new(),
        storey_more: false,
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
    let elem = NewElem::Comp { level, ctype, at, rotation: 0.0, host: None, scale: 1.0, min_clear: 0.0, plumb: None, values: vec![], named: None };
    Want { rel, table: "comp", elem, role: None, wall_rel: None }
}

fn beam(rel: u32, level: i64, mtype: i64, z: f64) -> Want {
    let mtype = Some(type_ref("member_type", mtype));
    let elem = NewElem::Beam { level, mtype, a: (0.0, 0.0, z), b: (5.0, 0.0, z), zjust: Some(ddc_model::Just::Center) };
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

fn row_of_ducts(level: i64, d: f64, rows: &[u32]) -> MepBuild {
    let at = |k: &u32| f64::from(*k) * 4.0;
    let runs: Vec<RunSpec> = rows.iter().map(|k| duct(level, d, (0.0, at(k), 2.5), (5.0, at(k), 2.5))).collect();
    net("Revised", &runs)
}

fn diameter(ed: &Editor, id: i64) -> MepShape {
    ed.model.mep_run(id).unwrap().section.shape
}

#[test]
fn one_refused_rewrite_leaves_all_other_runs_and_the_pinned_one() {
    let (mut draft, mut real) = (editor(), editor());
    let l = draft.level;
    let rows: Vec<u32> = (0..8).collect();
    let mut was = Recs::new();
    for ed in [&mut draft, &mut real] {
        was = sync_net(ed, &Recs::new(), row_of_ducts(l, 0.2, &rows)).0;
    }
    let of = ids(&was);
    let (pinned, forced) = (of[0], of[3]);
    for ed in [&mut draft, &mut real] {
        ed.model.pin(&[("mep_run", pinned)]).unwrap();
        let sql = format!("CREATE TEMP TRIGGER forced BEFORE UPDATE ON mep_run WHEN OLD.id = {forced} BEGIN SELECT RAISE(ABORT, 'forced'); END");
        ed.model.sql().execute_batch(&sql).unwrap();
    }
    let before = all_runs(&real);
    let mut steps = vec![];
    let build = row_of_ducts(l, 0.25, &rows);
    let (now, skips) = step(&mut draft, &was, |cx, sy| sync_mep(cx, &mut steps, sy, [slots::WATER, slots::CIRCUITS], build));
    assert_eq!(ids(&now), of, "every run keeps its id");
    assert_eq!(draft.model.mep_runs(None).unwrap(), of);
    for id in &of {
        let d = if *id == pinned || *id == forced { 0.2 } else { 0.25 };
        assert_eq!(diameter(&draft, *id), MepShape::Round { d }, "run {id}");
    }
    assert_eq!(skips.len(), 2, "{skips:?}");
    assert!(skips.iter().any(|s| s.starts_with(&format!("mep_run {forced}:")) && s.contains("could not be updated")), "{skips:?}");
    applied(&mut real, steps);
    assert_eq!(all_runs(&real), all_runs(&draft));
    real.undo();
    assert_eq!(all_runs(&real), before);
}

#[test]
fn a_pinned_run_the_plan_no_longer_has_stays_and_is_named() {
    let mut ed = editor();
    let l = ed.level;
    let (was, _) = sync_net(&mut ed, &Recs::new(), row_of_ducts(l, 0.2, &[0, 1]));
    let of = ids(&was);
    ed.model.pin(&[("mep_run", of[1])]).unwrap();
    let (now, skips) = sync_net(&mut ed, &was, row_of_ducts(l, 0.2, &[0]));
    assert_eq!(ids(&now), of);
    assert_eq!(ed.model.mep_runs(None).unwrap(), of);
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert!(skips[0].contains("pinned"), "{skips:?}");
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

/// While a storey is added the old roof may still cut a wall of it: the project's own openings go
/// in, one asked for by itself is refused.
#[test]
fn an_opening_of_the_project_waits_for_its_roof() {
    use crate::ai::exec::fill;
    let mut ed = editor();
    let wall_type = ed.types[0].id;
    let spec = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let m = &mut ed.model;
    let wall = m.add_wall(&spec).unwrap();
    let door = |height: f64| OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height, kind: "door".into() };
    let put = |project: bool| ModelStep::Openings { specs: vec![(wall, door(2.1), Swing::default())], project, expect: vec![] };
    fill(m, &mut ModelStep::WallTop { id: wall, top: vec![(0.0, 1.5), (6.0, 1.5)] }).unwrap();
    assert!(matches!(fill(m, &mut put(false)), Err(ddc_model::Error::OpeningOutsideHost { .. })));
    let id = fill(m, &mut put(true)).unwrap()[0];
    let higher = vec![Edit::Opening { id, wall, spec: door(2.2) }];
    assert!(matches!(fill(m, &mut ModelStep::Edits(higher.clone())), Err(ddc_model::Error::OpeningOutsideHost { .. })));
    fill(m, &mut ModelStep::ProjectEdits(higher)).unwrap();
    let now: f64 = m.sql().query_row("SELECT height FROM opening WHERE id=?1", [id], |r| r.get(0)).unwrap();
    assert!((now - 2.2).abs() < 1e-9, "{now}");
}

/// A wall whose sloped top is 1.5 m high, and a window of it in slot 1 with its head at 0.2 m
/// plus the height.
fn low_wall(ed: &mut Editor) -> i64 {
    let wall_type = ed.types[0].id;
    let spec = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = ed.model.add_wall(&spec).unwrap();
    ed.model.set_wall_top_profile(wall, Some(&[(0.0, 1.5), (6.0, 1.5)])).unwrap();
    wall
}

fn window(wall: i64, height: f64) -> Vec<Want> {
    let elem = NewElem::Opening { wall: type_ref("wall", wall), along: 1.0, width: 0.9, height, sill: 0.2, kind: "window".into() };
    vec![Want { rel: 1, table: "opening", elem, role: None, wall_rel: Some(0) }]
}

fn window_height(ed: &Editor) -> Vec<f64> {
    let mut st = ed.model.sql().prepare("SELECT height FROM opening ORDER BY id").unwrap();
    st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

/// Head at 0.2 + 1.8 = 2.0 m over a top of 1.5 m, no storey more: refused, new or changed.
#[test]
fn a_window_above_the_slope_is_refused_without_a_new_storey() {
    let mut ed = editor();
    let wall = low_wall(&mut ed);
    let write = |ed: &mut Editor, prev: &Recs, height: f64| {
        try_step(ed, prev, |cx, sy| {
            cx.slots.insert(0, wall);
            sync_group(cx, &mut vec![], sy, window(wall, height))?;
            name_above_top(cx, sy)
        })
    };
    assert!(write(&mut ed, &Recs::new(), 1.8).is_err());
    assert!(window_height(&ed).is_empty());
    let (was, _) = write(&mut ed, &Recs::new(), 1.0).unwrap();
    assert!(write(&mut ed, &was, 1.8).is_err());
    assert_eq!(window_height(&ed), [1.0]);
}

/// The same window with a storey more goes in; it is named when the top is still at 1.5 m in the
/// end, and not when the roof has gone up to 3 m.
#[test]
fn a_window_above_the_slope_is_named_once_the_new_storey_stands() {
    for (raised, named) in [(false, 1), (true, 0)] {
        let mut ed = editor();
        let wall = low_wall(&mut ed);
        let (was, _) = step(&mut ed, &Recs::new(), |cx, sy| {
            cx.slots.insert(0, wall);
            sync_group(cx, &mut vec![], sy, window(wall, 1.0))
        });
        let (now, skips) = step(&mut ed, &was, |cx, sy| {
            cx.slots.insert(0, wall);
            sy.storey_more = true;
            sync_group(cx, &mut vec![], sy, window(wall, 1.8))?;
            if raised {
                cx.ed.model.set_wall_top_profile(wall, Some(&[(0.0, 3.0), (6.0, 3.0)]))?;
            }
            name_above_top(cx, sy)
        });
        assert_eq!(window_height(&ed), [1.8]);
        assert_eq!(skips.len(), named, "{skips:?}");
        assert!(skips.iter().all(|s| s.starts_with(&format!("opening {}:", ids(&now)[0]))), "{skips:?}");
    }
}

/// A roof changed by hand stays where it is, now through the new storey: the storey is built all
/// the same, and the openings that stand above the roof are named.
#[test]
fn a_storey_more_under_a_roof_changed_by_hand_names_its_openings_above_it() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, floors: u32| -> BTreeSet<i64> {
        let input = json!({"typology": "house", "floors": floors});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| {
            compile_one(cx, &op).map(|_| ()).map_err(|e| e.0).unwrap();
            cx.skips.iter().filter(|s| s.cat == "opening").map(|s| s.id).collect()
        })
    };
    assert!(set(&mut ed, 2).is_empty());
    let above = |ed: &Editor| -> BTreeSet<i64> { ed.model.opening_warnings().unwrap().into_iter().map(|w| w.id).collect() };
    let before = above(&ed);
    ed.model.sql().execute("UPDATE roof SET offset=offset-0.01", []).unwrap();
    let named = set(&mut ed, 3);
    assert!(!named.is_empty(), "the old roof stands through the new storey");
    assert!(above(&ed).difference(&before).all(|id| named.contains(id)), "an opening above the roof went unnamed");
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

/// A theatre more on one storey of a hospital wing adds air boxes there: a box of another storey
/// or room does not become one of them, and a person's note on one is not on another.
#[test]
fn a_note_on_an_air_box_stays_on_its_storey_when_another_storey_gets_a_room_more() {
    let mut ed = editor();
    let level = ed.level;
    let theatre = json!({"name": "Operating theatre", "kind": "technical", "area": 48, "tags": ["operating"]});
    let set = |ed: &mut Editor, input: serde_json::Value| -> Vec<(i64, String)> {
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| {
            compile_one(cx, &op).map(|_| ()).map_err(|e| e.0).unwrap();
            cx.skips.iter().map(|s| (s.id, s.why.clone())).collect()
        })
    };
    let boxes = |ed: &Editor| -> BTreeMap<i64, i64> {
        let sql = "SELECT c.id, c.level FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE t.name LIKE 'VAV %'";
        let mut st = ed.model.sql().prepare(sql).unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap()
    };
    // the storey and the room a plan has each stored box for
    let served = |ed: &Editor, input: &serde_json::Value| -> HashMap<i64, (Option<u32>, Option<String>)> {
        let b = build(input).unwrap();
        let p = super::super::gen_arcs::merge(&b.project).0;
        let (dc, timber) = (ddc_gen::project::dc::design(&b.spec, &p), ddc_gen::project::timber::design(&b.spec, &p));
        let units = numbered::units(&p, &key_map(&p, 1), numbered::mech_plan(&b.spec, &p).as_ref(), &dc, &timber);
        let recs = load(&ed.model, "P1").unwrap().recs;
        units.into_iter().filter_map(|(rel, u)| Some((recs.get(&rel)?.id, (u.floor, u.room)))).collect()
    };
    let (first, second) = (
        json!({"typology": "hospital_wing", "floors": 4}),
        json!({"typology": "hospital_wing", "floors": 4, "storey_rooms": {"2": [theatre]}}),
    );
    set(&mut ed, first.clone());
    let (was, room_was) = (boxes(&ed), served(&ed, &first));
    assert!(was.keys().filter(|id| room_was[*id].1.is_some()).count() > 1, "the boxes serve rooms");
    let storeys: BTreeSet<i64> = was.values().copied().collect();
    assert!(storeys.len() > 1, "boxes on one storey alone prove nothing");
    for id in was.keys() {
        let text = Value::Text(format!("box {id}"));
        ed.model.set_prop("comp", *id, "Note", Some((text, ""))).unwrap();
    }
    let named = set(&mut ed, second.clone());
    let (now, room_now) = (boxes(&ed), served(&ed, &second));
    let mut stay = BTreeSet::new();
    for (id, at) in &was {
        match now.get(id) {
            Some(level) => {
                assert_eq!(level, at, "box {id} is a box of another storey now");
                assert_eq!(room_now[id], room_was[id], "box {id} is the box of another room now");
                stay.insert(*at);
            }
            None => assert!(named.iter().any(|n| n.0 == *id && n.1.contains(&format!("box {id}"))), "box {id} went unnamed"),
        }
    }
    assert!(stay.len() > 1, "boxes stay on their storeys: {stay:?}");
}

/// A pinned box the plan has moved is no sign of another numbering: a box deleted by hand is still
/// known by its number. An unchanged box elsewhere is such a sign.
#[test]
fn a_pinned_box_the_plan_moved_leaves_the_numbers_of_the_others_valid() {
    let mut ed = editor();
    let input = json!({"typology": "hospital_wing", "floors": 2});
    let op = PlanOp::Project(ProjectOp { input: input.clone(), level: ed.level, slot0: 0, pid: "P1".into() });
    compiling(&mut ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
    let b = build(&input).unwrap();
    let p = super::super::gen_arcs::merge(&b.project).0;
    let (dc, timber) = (ddc_gen::project::dc::design(&b.spec, &p), ddc_gen::project::timber::design(&b.spec, &p));
    let mut planned = numbered::units(&p, &key_map(&p, 1), numbered::mech_plan(&b.spec, &p).as_ref(), &dc, &timber);
    let was = load(&ed.model, "P1").unwrap();
    let mut rels = planned.keys().copied().filter(|rel| was.recs.contains_key(rel));
    let (pinned, deleted) = (rels.next().unwrap(), rels.next().unwrap());
    drop(rels);
    ed.model.delete_component(was.recs[&deleted].id).unwrap();
    planned.get_mut(&pinned).unwrap().at.0 += 3.0;
    let known = |ed: &Editor| numbered::stored(&ed.model, &was, &planned).unwrap();
    assert!(!known(&ed).contains_key(&deleted), "an unchanged box elsewhere: another numbering");
    ed.model.pin(&[("comp", was.recs[&pinned].id)]).unwrap();
    let got = known(&ed);
    assert!(got.contains_key(&pinned) && got.contains_key(&deleted));
}

/// Higher storeys give every cable another way: a circuit stays the same circuit, one whose values
/// a person changed keeps them, a load given to a device by hand stays with the device.
/// The cables are asked for: `true` alone lays none, and the circuits then have no way to follow.
#[test]
fn a_circuit_with_a_changed_cable_keeps_its_id_and_what_a_person_set() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, height: f64| -> Vec<(i64, String)> {
        let input = json!({"typology": "house", "floors": 2, "services": {"traces": true}, "floor_height": height});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| {
            compile_one(cx, &op).map(|_| ()).map_err(|e| e.0).unwrap();
            cx.skips.iter().map(|s| (s.id, s.why.clone())).collect()
        })
    };
    let all = |ed: &Editor| ed.model.circuits(None).unwrap();
    set(&mut ed, 3.0);
    let first = all(&ed);
    let mut fed = first.iter().filter(|c| !c.spec.devices.is_empty() && !c.spec.trace.is_empty());
    let (hand, load) = (fed.next().unwrap().clone(), fed.next().unwrap().clone());
    let mut mine = hand.spec.clone();
    (mine.name, mine.breaker, mine.cable) = ("Mine".into(), hand.spec.breaker + 4.0, 10.0);
    ed.model.update_circuit(hand.id, &mine).unwrap();
    let mut loaded = load.spec.clone();
    loaded.devices[0].load = Some(123.0);
    ed.model.update_circuit(load.id, &loaded).unwrap();
    let mut was = first;
    let start = was.clone();
    for height in [3.3, 3.4] {
        let notes = set(&mut ed, height);
        let now = all(&ed);
        for c in &was {
            let there = now.iter().find(|n| (n.spec.panel, n.spec.number) == (c.spec.panel, c.spec.number));
            assert_eq!(there.map(|n| n.id), Some(c.id), "{height}: way {} of panel {}", c.spec.number, c.spec.panel);
        }
        let of = |list: &[ddc_model::Circuit], id: i64| list.iter().find(|c| c.id == id).unwrap().spec.clone();
        let kept = of(&now, hand.id);
        assert_eq!((kept.name.as_str(), kept.breaker, kept.cable), ("Mine", mine.breaker, 10.0), "{height}");
        assert_ne!(kept.trace, of(&was, hand.id).trace, "{height}: the cable follows the storeys");
        assert!(notes.iter().any(|n| n.0 == hand.id && n.1.contains("by hand")), "{height}: {notes:?}");
        let d = &loaded.devices[0];
        let given = now.iter().flat_map(|c| &c.spec.devices).find(|x| x.comp == d.comp && x.connector == d.connector);
        assert_eq!(given.and_then(|x| x.load), Some(123.0), "{height}");
        let recs = load_circuits(&ed);
        assert_eq!(recs, now.iter().map(|c| c.id).collect::<BTreeSet<_>>(), "{height}: one record for every circuit");
        was = now;
    }
    // and down again: every circuit of the first apply is still itself
    set(&mut ed, 3.0);
    let back = all(&ed);
    for c in &start {
        let there = back.iter().find(|n| (n.spec.panel, n.spec.number) == (c.spec.panel, c.spec.number));
        assert_eq!(there.map(|n| n.id), Some(c.id), "back: way {} of panel {}", c.spec.number, c.spec.panel);
    }
    let kept = &back.iter().find(|c| c.id == hand.id).unwrap().spec;
    assert_eq!((kept.name.as_str(), kept.breaker), ("Mine", mine.breaker), "back");
}

/// Devices decide which circuit goes on as which: cable and sizes take no part.
#[test]
fn revised_circuits_are_paired_by_panel_and_devices() {
    use ddc_model::{CircuitDevice, CircuitKind, CircuitSpec};
    let of = |panel: i64, number: u32, name: &str, comps: &[i64]| {
        let devices = comps.iter().map(|c| CircuitDevice { comp: *c, connector: "Power".into(), load: None }).collect();
        let mut s = CircuitSpec::new(panel, CircuitKind::Power, devices);
        (s.number, s.name) = (number, name.into());
        s
    };
    let pair = |old: &[CircuitSpec], new: &[CircuitSpec]| {
        let old: Vec<(&CircuitSpec, bool)> = old.iter().map(|c| (c, false)).collect();
        let new: Vec<(usize, &CircuitSpec)> = new.iter().enumerate().collect();
        super::net::partners(&old, &new)
    };
    let old = [of(1, 1, "a", &[10, 11]), of(1, 2, "b", &[12, 13])];
    // numbered and named anew, a device more and a device less: the devices decide
    assert_eq!(pair(&old, &[of(1, 1, "a", &[12, 13, 14]), of(1, 2, "b", &[10])]), [Some(1), Some(0)]);
    // two become one: the one with more of its devices goes on, the other has no partner
    assert_eq!(pair(&old, &[of(1, 1, "c", &[10, 12, 13])]), [None, Some(0)]);
    // equally shared: the lower old way
    assert_eq!(pair(&old, &[of(1, 5, "c", &[11, 12])]), [Some(0), None]);
    // devices built anew: the name is what is left
    assert_eq!(pair(&old, &[of(1, 4, "b", &[22, 23])]), [None, Some(0)]);
    // another panel or nothing in common is another circuit
    assert_eq!(pair(&old, &[of(2, 1, "a", &[10, 11]), of(1, 1, "z", &[30])]), [None, None]);
}

/// Circuits a person split or replaced by their own stay so, a deleted number is not given again.
#[test]
fn a_revision_keeps_the_circuits_a_person_rearranged() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, height: f64| {
        let input = json!({"typology": "house", "floors": 2, "services": {"traces": true}, "floor_height": height});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
    };
    set(&mut ed, 3.0);
    let first = ed.model.circuits(None).unwrap();
    let mut many = first.iter().filter(|c| c.spec.devices.len() > 3);
    let (split, gone) = (many.next().unwrap().clone(), many.next().unwrap().clone());
    let top = first.iter().map(|c| c.id).max().unwrap();
    // half of one circuit becomes a circuit of the person's own, another is replaced whole
    let own = |ed: &mut Editor, of: &ddc_model::CircuitSpec, name: &str, devices: &[ddc_model::CircuitDevice]| {
        let mut s = of.clone();
        (s.name, s.number, s.devices, s.trace) = (name.into(), 0, devices.to_vec(), vec![]);
        ed.model.add_circuit(&s).unwrap()
    };
    let half = own(&mut ed, &split.spec, "Half", &split.spec.devices[..2]);
    ed.model.delete_circuit(gone.id).unwrap();
    let whole = own(&mut ed, &gone.spec, "Whole", &gone.spec.devices);
    assert!(half > top && whole > half, "{top} {half} {whole}");
    let devices = |ed: &Editor, id: i64| -> BTreeSet<i64> {
        let all = ed.model.circuits(None).unwrap();
        all.iter().find(|c| c.id == id).map(|c| c.spec.devices.iter().map(|d| d.comp).collect()).unwrap_or_default()
    };
    let was = [split.id, half, whole].map(|id| devices(&ed, id));
    ed.model.delete_circuit(whole).unwrap();
    let again = own(&mut ed, &gone.spec, "Whole", &gone.spec.devices);
    assert!(again > whole, "a deleted number was given again");
    for height in [3.3, 3.0] {
        set(&mut ed, height);
        assert_eq!(devices(&ed, half), was[1], "{height}");
        assert_eq!(devices(&ed, again), was[2], "{height}");
        assert!(devices(&ed, split.id).is_superset(&was[0]), "{height}");
        assert!(devices(&ed, split.id).is_disjoint(&was[1]), "{height}");
        assert!(ed.model.circuits(None).unwrap().iter().all(|c| c.id != gone.id), "{height}");
    }
}

/// A value a person set does not make the devices theirs: they go on following the plan.
#[test]
fn a_circuit_with_a_hand_value_keeps_following_the_plan() {
    let mut ed = editor();
    let level = ed.level;
    let set = |ed: &mut Editor, height: f64| {
        let input = json!({"typology": "house", "floors": 2, "services": {"traces": true}, "floor_height": height});
        let op = PlanOp::Project(ProjectOp { input, level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| compile_one(cx, &op).map(|_| ()).map_err(|e| e.0)).unwrap();
    };
    set(&mut ed, 3.0);
    for c in ed.model.circuits(None).unwrap() {
        let mut s = c.spec.clone();
        s.breaker += 4.0;
        ed.model.update_circuit(c.id, &s).unwrap();
    }
    let devices = |ed: &Editor| -> BTreeSet<(i64, i64)> {
        let all = ed.model.circuits(None).unwrap();
        all.iter().flat_map(|c| c.spec.devices.iter().map(move |d| (c.id, d.comp))).collect()
    };
    let start = devices(&ed);
    // only a circuit that stood before counts: a new one is never taken for rearranged
    let stood: BTreeSet<i64> = start.iter().map(|d| d.0).collect();
    let mut changed = false;
    for height in [3.3, 3.0, 3.3] {
        set(&mut ed, height);
        changed |= devices(&ed).into_iter().filter(|d| stood.contains(&d.0)).collect::<BTreeSet<_>>() != start;
        let recs = load(&ed.model, "P1").unwrap().recs;
        let theirs = super::net::rearranged(&ed.model, &recs).unwrap();
        assert!(theirs.is_empty(), "{height}: {theirs:?}");
    }
    assert!(changed, "no circuit changed its devices: the test says nothing");
}

/// Undo and redo of an applied revision give the same circuits back, ids and all.
#[test]
fn undo_and_redo_of_a_revision_keep_the_circuits() {
    let (mut draft, mut real) = (editor(), editor());
    let steps = item(&mut draft, 2, 3.0);
    applied(&mut real, steps);
    let before = real.model.circuits(None).unwrap();
    let steps = item(&mut draft, 2, 3.3);
    applied(&mut real, steps);
    let after = real.model.circuits(None).unwrap();
    real.undo();
    assert_eq!(real.model.circuits(None).unwrap(), before);
    real.redo();
    assert_eq!(real.model.circuits(None).unwrap(), after);
}

fn load_circuits(ed: &Editor) -> BTreeSet<i64> {
    let recs = load(&ed.model, "P1").unwrap().recs;
    recs.values().filter(|r| r.table == "elec_circuit").map(|r| r.id).collect()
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
        let (res, _) = ddc_model::with_deferred_follow(|| {
            compiling(&mut draft, |cx| crate::ai::plan::push(cx, &mut moved, ModelStep::Comp { id, spec }).map(|_| ()))
        });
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
        delete_gone(cx, &mut vec![], sy, &asked).map(drop)
    });
    let exists = |id: i64| ed.model.sql().query_row("SELECT count(*) FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!((exists(kept), exists(gone)), (1, 0), "{skips:?}");
    assert_eq!(recs.get(&kept_rel).map(|r| r.id), Some(kept), "{skips:?}");
    let named = format!("opening {kept}: its wall {wall} was changed by hand: kept although the revision removes it");
    assert_eq!(skips, vec![named]);
}

/// A parameter of a leaf is on the filling component, which has no record of its own.
#[test]
fn a_changed_door_leaf_keeps_its_door_and_wall() {
    let mut ed = editor();
    house(&mut ed, 3.0);
    let prev = load(&ed.model, "P1").unwrap().recs;
    ed.model.migrate_openings_to_components().unwrap();
    let door = "SELECT count(*) FROM opening WHERE id=?1 AND kind='door'";
    let is_door = |id: i64| ed.model.sql().query_row(door, [id], |r| r.get::<_, i64>(0)).unwrap() == 1;
    let (&door_rel, rec) = prev.iter().find(|(_, r)| r.table == "opening" && is_door(r.id)).unwrap();
    let id = rec.id;
    let wall: i64 = ed.model.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get(0)).unwrap();
    let comp = ed.model.opening_component(id).unwrap().unwrap();
    // a value on the element itself, as files from before the type rule hold it
    ed.model.sql().execute("UPDATE comp SET vals='LeafT=60mm' WHERE id=?1", [comp]).unwrap();
    assert_eq!(row_hash(&ed.model, "opening", id).unwrap(), Some(rec.row), "only the leaf changed");
    let wall_rel = *prev.iter().find(|(_, r)| r.table == "wall" && r.id == wall).unwrap().0;
    let without = |rel: u32| -> BTreeSet<u32> { prev.keys().copied().filter(|r| *r != rel).collect() };

    let asked = without(wall_rel);
    let (_, skips) = step(&mut ed, &prev, |cx, sy| delete_gone(cx, &mut vec![], sy, &asked).map(drop));
    let named = format!("wall {wall}: holds an element made or changed by hand: kept although the revision removes it");
    assert_eq!(skips, vec![named]);

    let asked = without(door_rel);
    let (recs, skips) = step(&mut ed, &prev, |cx, sy| delete_gone(cx, &mut vec![], sy, &asked).map(drop));
    assert_eq!(recs.get(&door_rel).map(|r| r.id), Some(id), "{skips:?}");
    let named = format!("opening {id}: changed by hand after Apply: kept although the revision removes it");
    assert_eq!(skips, vec![named]);
}

/// A wall the revision removes stays while it holds a window or a component changed by hand,
/// whether the component is still asked for or not.
#[test]
fn a_wall_that_goes_stays_while_it_holds_a_hand_edit() {
    let mut ed = editor();
    house(&mut ed, 3.0);
    let prev = load(&ed.model, "P1").unwrap().recs;
    let one = |ed: &Editor, sql: &str, id: i64| ed.model.sql().query_row(sql, [id], |r| r.get::<_, i64>(0)).unwrap();
    let rel_of = |table: &str, id: i64| *prev.iter().find(|(_, r)| r.table == table && r.id == id).unwrap().0;
    let (&window_rel, window) = prev.iter().find(|(_, r)| r.table == "opening").unwrap();
    let wall = one(&ed, "SELECT wall FROM opening WHERE id=?1", window.id);
    let other = prev.values().find(|r| r.table == "wall" && r.id != wall).unwrap().id;
    let comp = prev.values().find(|r| r.table == "comp").unwrap().id;
    ed.model.sql().execute("UPDATE opening SET width=width-0.05 WHERE id=?1", [window.id]).unwrap();
    ed.model.sql().execute("UPDATE comp SET host_wall=?2 WHERE id=?1", [comp, other]).unwrap();
    let gone = [window_rel, rel_of("wall", wall), rel_of("wall", other)];
    let asked: BTreeSet<u32> = prev.keys().copied().filter(|rel| !gone.contains(rel)).collect();
    let (_, skips) = step(&mut ed, &prev, |cx, sy| {
        for r in delete_gone(cx, &mut vec![], sy, &asked)? {
            delete(cx, &mut vec![], &r)?;
        }
        Ok(())
    });
    for (table, id) in [("opening", window.id), ("comp", comp), ("wall", wall), ("wall", other)] {
        let sql = format!("SELECT count(*) FROM {table} WHERE id=?1");
        assert_eq!(one(&ed, &sql, id), 1, "{table} {id} is gone: {skips:?}");
    }
}

#[test]
fn a_revision_drops_a_terrain_the_model_no_longer_has() {
    let mut ed = editor();
    let points = (-12..=24).flat_map(|i| (-12..=16).map(move |j| (f64::from(i) * 5.0, f64::from(j) * 5.0, 0.0))).collect();
    let topo = ddc_model::TopoSpec { name: "Ground".into(), thickness: 2.0, material: "earth".into(), points, ..Default::default() };
    ed.model.add_toposolid(&topo).unwrap();
    let revise = |ed: &mut Editor, input: serde_json::Value| {
        let op = PlanOp::Project(ProjectOp { input, level: ed.level, slot0: 0, pid: "P1".into() });
        compiling(ed, |cx| compile_one(cx, &op).map(drop).map_err(|e| e.0))
    };
    let on_terrain = json!({"typology": "house", "floors": 2, "services": false, "site": {"terrain": "model", "pad_margin": 0}});
    revise(&mut ed, on_terrain).unwrap();
    ed.model.sql().execute("DELETE FROM toposolid", []).unwrap();
    revise(&mut ed, json!({"typology": "house", "floors": 2, "services": false})).unwrap();
}

/// Of the elements a revision removes: one with a note or a pin is named with it, a pinned
/// component or opening stays together with its wall, and one nobody touched goes unnamed.
#[test]
fn what_a_person_put_on_an_element_that_goes_is_named_and_a_pinned_one_stays() {
    let mut ed = editor();
    house(&mut ed, 3.0);
    let prev = load(&ed.model, "P1").unwrap().recs;
    let of = |table: &str| -> Vec<(u32, i64)> { prev.iter().filter(|(_, r)| r.table == table).map(|(rel, r)| (*rel, r.id)).collect() };
    let (comps, windows) = (of("comp"), of("opening"));
    let (noted, pinned, plain) = (comps[0], comps[1], comps[2]);
    let (noted_opening, pinned_opening) = (windows[0], windows[1]);
    let wall = |ed: &Editor, id: i64| ed.model.sql().query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
    let host = wall(&ed, pinned_opening.1);
    let host_rel = of("wall").into_iter().find(|w| w.1 == host).unwrap().0;
    for (table, id) in [("comp", noted.1), ("opening", noted_opening.1)] {
        ed.model.set_prop(table, id, "Note", Some((Value::Text("ask the client".into()), ""))).unwrap();
    }
    ed.model.pin(&[("comp", pinned.1), ("opening", pinned_opening.1)]).unwrap();
    let gone = [noted.0, pinned.0, plain.0, noted_opening.0, pinned_opening.0, host_rel];
    let asked: BTreeSet<u32> = prev.keys().copied().filter(|rel| !gone.contains(rel)).collect();
    let (_, skips) = step(&mut ed, &prev, |cx, sy| delete_gone(cx, &mut vec![], sy, &asked).map(drop));
    let there = |table: &str, id: i64| row_hash(&ed.model, table, id).unwrap().is_some();
    for (table, id) in [("comp", pinned.1), ("opening", pinned_opening.1), ("wall", host)] {
        assert!(there(table, id), "{table} {id} is gone: {skips:?}");
    }
    let named = |table: &str, id: i64| skips.iter().find(|s| s.starts_with(&format!("{table} {id}: "))).cloned().unwrap_or_default();
    for (table, id) in [("comp", noted.1), ("opening", noted_opening.1)] {
        assert!(!there(table, id));
        assert!(named(table, id).ends_with("go with it: Note = ask the client"), "{skips:?}");
    }
    assert!(!there("comp", plain.1));
    assert_eq!(named("comp", plain.1), "");
}

/// A pinned fixture the revision would move stays and is named; the one beside it moves.
#[test]
fn a_pinned_fixture_the_plan_moves_stays_and_the_rest_is_revised() {
    let mut ed = editor();
    let l = ed.level;
    let ctype = types(&mut ed, "CRAH Unit")[0];
    let row = |ed: &mut Editor, prev: &Recs, y: f64| {
        let two = vec![comp(0, l, ctype, (1.0, y, 0.0)), comp(1, l, ctype, (4.0, y, 0.0))];
        try_step(ed, prev, |cx, sy| sync_group(cx, &mut vec![], sy, two))
    };
    let (was, _) = row(&mut ed, &Recs::new(), 1.0).unwrap();
    let of = ids(&was);
    ed.model.pin(&[("comp", of[0])]).unwrap();
    let revised = row(&mut ed, &was, 3.0);
    assert!(revised.is_ok(), "the revision is refused: {:?}", revised.err());
    let (now, skips) = revised.unwrap();
    assert_eq!(ids(&now), of);
    let y = |id: i64| ed.model.component(id).unwrap().at.1;
    assert_eq!((y(of[0]), y(of[1])), (1.0, 3.0));
    assert_eq!(skips.len(), 1, "{skips:?}");
    assert!(skips[0].starts_with(&format!("comp {}: pinned", of[0])), "{skips:?}");
}

/// Of four doors in a wall the second goes: the others stay the same rows with their notes. A
/// door that goes far along is named with its note, one that stays is not.
#[test]
fn a_door_that_goes_leaves_the_notes_of_the_others_on_their_doors() {
    let mut ed = editor();
    let wall_type = ed.model.add_wall_type("revise", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let (a, b) = ((0.0, 0.0), (20.0, 0.0));
    let wall = ed.model.add_wall(&WallSpec { a, b, level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    let was = [1.0, 4.0, 7.0, 10.0];
    let mut recs = Recs::from([(slots::WALLS, Rec { table: "wall".into(), id: wall, intent: 0, row: 0, what: None })]);
    for (i, x) in was.iter().enumerate() {
        let o = OpeningSpec { along: x - 0.45, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        let id = ed.model.add_opening(wall, &o).unwrap();
        let mut put = |key: &str, v: String| ed.model.set_prop("opening", id, key, Some((Value::Text(v), ""))).unwrap();
        put("Note", format!("door {}", i + 1));
        put(ddc_model::KEY_PROP, format!("s1/w/door-{}", i + 1));
        recs.insert(slots::OPENINGS + i as u32, Rec { table: "opening".into(), id, intent: 0, row: 0, what: None });
    }
    ed.model.set_prop("wall", wall, ddc_model::KEY_PROP, Some((Value::Text("s1/w".into()), ""))).unwrap();
    ed.model.settle_derived().unwrap();
    for r in recs.values_mut() {
        r.row = row_hash(&ed.model, &r.table, r.id).unwrap().unwrap();
    }
    let plan = |doors: &[f64]| {
        let mut p = BTreeMap::from([(slots::WALLS, (0, Place { kind: "wall".into(), points: vec![a, b], host: None }))]);
        let mut keys = BTreeMap::from([(slots::WALLS, "s1/w".to_string())]);
        for (i, x) in doors.iter().enumerate() {
            let rel = slots::OPENINGS + i as u32;
            p.insert(rel, (0, Place { kind: "door".into(), points: vec![(*x, 0.0)], host: Some(slots::WALLS) }));
            keys.insert(rel, format!("s1/w/door-{}", i + 1));
        }
        (p, keys)
    };
    let ids: Vec<i64> = recs.values().filter(|r| r.table == "opening").map(|r| r.id).collect();
    let stored = Stored { recs, ..Stored::default() };
    let revise = |ed: &mut Editor, doors: &[f64]| {
        let (new, keys) = plan(doors);
        let got = by_key(&ed.model, &stored, (&plan(&was).1, &keys), &plan(&was).0, &new, (&BTreeMap::new(), &BTreeMap::new())).unwrap();
        let row = |i: usize| got.recs.get(&(slots::OPENINGS + i as u32)).map(|r| r.id);
        let rows: Vec<Option<i64>> = (0..doors.len()).map(row).collect();
        let said = compiling(ed, |cx| {
            name_moved(cx, &got.moved).unwrap();
            cx.skips.iter().map(|s| format!("{} {}: {}", s.cat, s.id, s.why)).collect::<Vec<_>>()
        });
        (rows, said)
    };
    let (rows, said) = revise(&mut ed, &[1.0, 7.0, 10.0]);
    assert_eq!(rows, [Some(ids[0]), Some(ids[2]), Some(ids[3])]);
    assert!(said.is_empty(), "{said:?}");
    let (rows, said) = revise(&mut ed, &[1.0, 7.0, 10.0, 16.0]);
    assert_eq!(rows, [Some(ids[0]), Some(ids[2]), Some(ids[3]), Some(ids[1])]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with(&format!("opening {}: {MOVED} by 12.0 m", ids[1])) && said[0].ends_with("Note = door 2"), "{said:?}");
}

/// Four elements at x = 1, 4, 7, 10; the second is deleted by hand and the revision drops the
/// first. The others keep their rows and the deleted one keeps its own place, not a neighbour's.
fn a_deleted_one_takes_no_slot_of_its_neighbours(ed: &mut Editor, mut recs: Recs, first: u32, kind: &str, host: Option<u32>, key: &str) {
    let ids: Vec<i64> = recs.range(first..first + 4).map(|x| x.1.id).collect();
    for (rel, r) in &recs {
        let k = if *rel < first || *rel >= first + 4 { "s1/w".to_string() } else { format!("{key}{}", rel - first + 1) };
        ed.model.set_prop(&r.table, r.id, ddc_model::KEY_PROP, Some((Value::Text(k), ""))).unwrap();
    }
    ed.model.settle_derived().unwrap();
    for r in recs.values_mut() {
        r.row = row_hash(&ed.model, &r.table, r.id).unwrap().unwrap();
    }
    match kind {
        "door" => ed.model.delete_opening(ids[1]).unwrap(),
        _ => ed.model.delete_component(ids[1]).unwrap(),
    };
    assert_eq!(key_of(&ed.model, &recs[&(first + 1)].table, ids[1]), None);
    let plan = |at: &[f64]| {
        let (mut p, mut keys) = (BTreeMap::new(), BTreeMap::new());
        if let Some(w) = host {
            p.insert(w, (0, Place { kind: "wall".into(), points: vec![(0.0, 0.0), (20.0, 0.0)], host: None }));
            keys.insert(w, "s1/w".to_string());
        }
        for (i, x) in at.iter().enumerate() {
            p.insert(first + i as u32, (0, Place { kind: kind.into(), points: vec![(*x, 0.0)], host }));
            keys.insert(first + i as u32, format!("{key}{}", i + 1));
        }
        (p, keys)
    };
    let stored = Stored { recs, ..Stored::default() };
    let (old, had) = plan(&[1.0, 4.0, 7.0, 10.0]);
    for (at, want) in [
        (vec![4.0, 7.0, 10.0], vec![Some(ids[1]), Some(ids[2]), Some(ids[3])]),
        // its own place is gone as well: the slots are for those that stand
        (vec![7.0, 10.0], vec![Some(ids[2]), Some(ids[3])]),
    ] {
        let (new, keys) = plan(&at);
        let got = by_key(&ed.model, &stored, (&had, &keys), &old, &new, (&BTreeMap::new(), &BTreeMap::new())).unwrap();
        let rows: Vec<Option<i64>> = (0..at.len() as u32).map(|i| got.recs.get(&(first + i)).map(|r| r.id)).collect();
        assert_eq!(rows, want, "{kind} at {at:?}");
        assert!(got.moved.is_empty(), "{:?}", got.moved);
    }
}

#[test]
fn a_door_deleted_by_hand_takes_no_slot_of_its_neighbours() {
    let mut ed = editor();
    let wall_type = ed.model.add_wall_type("revise", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let wall = WallSpec { a: (0.0, 0.0), b: (20.0, 0.0), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = ed.model.add_wall(&wall).unwrap();
    let mut recs = Recs::from([(slots::WALLS, Rec { table: "wall".into(), id: wall, intent: 0, row: 0, what: None })]);
    for (i, x) in [1.0, 4.0, 7.0, 10.0].iter().enumerate() {
        let o = OpeningSpec { along: x - 0.45, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        let id = ed.model.add_opening(wall, &o).unwrap();
        recs.insert(slots::OPENINGS + i as u32, Rec { table: "opening".into(), id, intent: 0, row: 0, what: None });
    }
    a_deleted_one_takes_no_slot_of_its_neighbours(&mut ed, recs, slots::OPENINGS, "door", Some(slots::WALLS), "s1/w/door-");
}

#[test]
fn a_fixture_deleted_by_hand_takes_no_slot_of_its_neighbours() {
    let mut ed = editor();
    let (l, first) = (ed.level, slots::fixture_base(0));
    let ctype = types(&mut ed, "CRAH Unit")[0];
    let row = [1.0, 4.0, 7.0, 10.0].iter().enumerate().map(|(i, x)| comp(first + i as u32, l, ctype, (*x, 0.0, 0.0))).collect();
    let (recs, _) = step(&mut ed, &Recs::new(), |cx, sy| sync_group(cx, &mut vec![], sy, row));
    a_deleted_one_takes_no_slot_of_its_neighbours(&mut ed, recs, first, "CRAH Unit", None, "s1/r/fx-crah#");
}

/// The plan re-lays the wall of a door whose leaf was changed: its row goes to no other door.
#[test]
fn a_door_with_a_changed_leaf_goes_to_no_other_door_of_a_re_laid_wall() {
    let mut ed = editor();
    let wall_type = ed.model.add_wall_type("revise", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let wall = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = ed.model.add_wall(&wall).unwrap();
    let door = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = ed.model.add_opening(wall, &door).unwrap();
    let (w, d, new_w, new_d) = (slots::WALLS, slots::OPENINGS, slots::WALLS + 1, slots::OPENINGS + 1);
    let mut recs = Recs::from([
        (w, Rec { table: "wall".into(), id: wall, intent: 0, row: 0, what: None }),
        (d, Rec { table: "opening".into(), id: door, intent: 0, row: 0, what: None }),
    ]);
    for (rel, key) in [(w, "s1/a"), (d, "s1/r/door-1")] {
        let r = &recs[&rel];
        ed.model.set_prop(&r.table, r.id, ddc_model::KEY_PROP, Some((Value::Text(key.into()), ""))).unwrap();
    }
    ed.model.settle_derived().unwrap();
    for r in recs.values_mut() {
        r.row = row_hash(&ed.model, &r.table, r.id).unwrap().unwrap();
    }
    ed.model.migrate_openings_to_components().unwrap();
    let comp = ed.model.opening_component(door).unwrap().unwrap();
    // a value on the element itself, as files from before the type rule hold it
    ed.model.sql().execute("UPDATE comp SET vals='LeafT=60mm' WHERE id=?1", [comp]).unwrap();
    assert_eq!(row_hash(&ed.model, "opening", door).unwrap(), Some(recs[&d].row), "only the leaf changed");
    let plan = |wall_rel: u32, wall_key: &str, door_rel: u32, door_key: &str, y: f64| {
        let points = vec![(0.0, y), (6.0, y)];
        let p = BTreeMap::from([
            (wall_rel, (0, Place { kind: "wall".into(), points, host: None })),
            (door_rel, (0, Place { kind: "door".into(), points: vec![(1.45, y)], host: Some(wall_rel) })),
        ]);
        (p, BTreeMap::from([(wall_rel, wall_key.to_string()), (door_rel, door_key.to_string())]))
    };
    let (old, had) = plan(w, "s1/a", d, "s1/r/door-1", 0.0);
    let (new, keys) = plan(new_w, "s1/b", new_d, "s1/r/door-2", 3.0);
    let stored = Stored { recs, ..Stored::default() };
    let got = by_key(&ed.model, &stored, (&had, &keys), &old, &new, (&BTreeMap::new(), &BTreeMap::new())).unwrap();
    assert_eq!(got.recs.get(&new_d).map(|r| r.id), None, "the new door is another one");
    let asked: BTreeSet<u32> = keys.keys().copied().collect();
    let (_, skips) = step(&mut ed, &got.recs, |cx, sy| delete_gone(cx, &mut vec![], sy, &asked).map(drop));
    let named = format!("opening {door}: changed by hand after Apply: kept although the revision removes it");
    assert!(skips.contains(&named), "{skips:?}");
}

#[test]
fn pinning_a_storey_from_the_toast_is_one_undo_step() {
    let mut ed = editor();
    let steps = house(&mut editor(), 3.0).0;
    applied(&mut ed, steps);
    ed.assert_one_step(
        |e| crate::ai::pin_toast::pin_part(e, "P1".into(), PinAt::Storey(0)).unwrap(),
        |e| load(&e.model, "P1").unwrap().head.to_string(),
    );
}
