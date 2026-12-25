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
        fresh: BTreeSet::new(),
        roles: BTreeMap::new(),
        sem: BTreeMap::new(),
        opens: BTreeMap::new(),
        fires: BTreeMap::new(),
        door_fires: BTreeMap::new(),
        given: BTreeSet::new(),
        other: BTreeSet::new(),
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
        // the roof level is a new one above the added storey: its runs go up with it
        let top: i64 = ed.model.sql().query_row("SELECT id FROM level ORDER BY elevation DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        (sys, (s.level != top).then_some(s.level))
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
        delete_gone(cx, &mut vec![], sy, &asked)
    });
    let exists = |id: i64| ed.model.sql().query_row("SELECT count(*) FROM opening WHERE id=?1", [id], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!((exists(kept), exists(gone)), (1, 0), "{skips:?}");
    assert_eq!(recs.get(&kept_rel).map(|r| r.id), Some(kept), "{skips:?}");
    let named = format!("opening {kept}: its wall {wall} was changed by hand: kept although the revision removes it");
    assert_eq!(skips, vec![named]);
}

/// A house brought to `spec` as one item; what was left out and why.
fn house_of(ed: &mut Editor, spec: J) -> Vec<Skip> {
    let op = PlanOp::Project(ProjectOp { input: spec, level: ed.level, slot0: 0, pid: "P1".into() });
    compiling(ed, |cx| {
        compile_one(cx, &op).map_err(|e| e.0).unwrap();
        std::mem::take(&mut cx.skips)
    })
}

fn two_floors(height: f64) -> J {
    floors(2, height)
}

/// With one storey no stair grows with the height, so the rooms stay where they are.
fn floors(n: usize, height: f64) -> J {
    json!({"typology": "house", "floors": n, "services": true, "floor_height": height})
}

/// Family, key and system of every connection of the stored devices.
fn connections(ed: &Editor) -> Vec<(String, String, Option<String>)> {
    let m = &ed.model;
    let names: HashMap<i64, String> = m.mep_systems().unwrap().into_iter().map(|s| (s.id, s.name)).collect();
    let mut out = vec![];
    for r in load(m, "P1").unwrap().recs.values().filter(|r| r.table == "comp") {
        let sql = "SELECT f.name FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE c.id=?1";
        let family: String = m.sql().query_row(sql, [r.id], |x| x.get(0)).unwrap();
        for p in m.component_ports(Some(r.id)).unwrap_or_default() {
            let link = m.mep_port_links(None).unwrap().into_iter().find(|l| l.comp == r.id && l.connector == p.name);
            let system = link.and_then(|l| l.system).and_then(|s| names.get(&s).cloned());
            out.push((family.clone(), p.name, system));
        }
    }
    out.sort();
    out
}

/// Every run of the house is the run it was, with all that a person put on it.
#[test]
fn a_higher_storey_keeps_every_run_and_what_a_person_put_on_it() {
    let mut ed = editor();
    house_of(&mut ed, two_floors(3.0));
    let runs = ed.model.mep_runs(None).unwrap();
    assert!(runs.len() > 10, "{}", runs.len());
    for id in &runs {
        note(&mut ed, *id, &format!("run {id}"));
    }
    ed.model.set_param_lock(&[("mep_run", runs[0], "Note")]).unwrap();
    let was: Vec<(i64, i64)> = runs.iter().map(|id| (*id, ed.model.mep_run(*id).unwrap().system)).collect();
    let as_text = |ed: &Editor| -> BTreeMap<i64, String> {
        let names: HashMap<i64, String> = ed.model.mep_systems().unwrap().into_iter().map(|s| (s.id, s.name)).collect();
        let of = |id: i64| {
            let s = ed.model.mep_run(id).unwrap();
            let at: Vec<String> = s.points.iter().map(|p| format!("{:.2} {:.2} {:.2}", p.0, p.1, p.2)).collect();
            (id, format!("{} on {}: {}", names[&s.system], s.level, at.join(", ")))
        };
        ed.model.mep_runs(None).unwrap().into_iter().map(of).collect()
    };
    let before = as_text(&ed);
    let skips = house_of(&mut ed, two_floors(3.3));
    let after = as_text(&ed);
    let gone: Vec<&String> = before.iter().filter(|r| !after.contains_key(r.0)).map(|r| r.1).collect();
    let made: Vec<&String> = after.iter().filter(|r| !before.contains_key(r.0)).map(|r| r.1).collect();
    assert!(gone.is_empty(), "of {} runs\ngone {gone:#?}\nnew {made:#?}", before.len());
    assert!(skips.iter().all(|s| s.cat != "mep_run"));
    for (id, system) in was {
        assert_eq!(ed.model.mep_run(id).unwrap().system, system, "run {id}");
        let props = ed.model.props("mep_run", id).unwrap();
        assert!(format!("{props:?}").contains(&format!("\"run {id}\"")), "run {id}: {props:?}");
    }
    assert!(ed.model.param_locked("mep_run", runs[0], "Note").unwrap());
    let recs = load(&ed.model, "P1").unwrap().recs;
    let mut now: Vec<i64> = recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    now.sort_unstable();
    assert_eq!(now, ed.model.mep_runs(None).unwrap(), "one record for every run");
}

/// The longer stair of two storeys moves the rooms beside it, and what runs to them is built anew:
/// those runs are not kept. Each is named with what a person put on it, the others keep it.
#[test]
fn a_run_the_longer_stair_moves_is_named_and_every_other_is_kept() {
    let mut ed = editor();
    house_of(&mut ed, floors(2, 3.0));
    let runs = ed.model.mep_runs(None).unwrap();
    for id in &runs {
        note(&mut ed, *id, &format!("run {id}"));
    }
    let skips = house_of(&mut ed, floors(2, 3.3));
    let after = ed.model.mep_runs(None).unwrap();
    let (kept, gone): (Vec<i64>, Vec<i64>) = runs.iter().partition(|id| after.contains(id));
    assert!(gone.len() * 2 < runs.len(), "{} of {} runs are built anew", gone.len(), runs.len());
    for id in kept {
        let props = ed.model.props("mep_run", id).unwrap();
        assert!(format!("{props:?}").contains(&format!("\"run {id}\"")), "run {id}: {props:?}");
    }
    let mut named: Vec<i64> = skips.iter().filter(|s| s.cat == "mep_run" && s.why.contains(&format!("Note = run {}", s.id))).map(|s| s.id).collect();
    named.sort_unstable();
    assert_eq!(named, gone, "every run that went is named with its note");
}

/// The higher storey has room for other furniture, which moves the devices after it in the list.
#[test]
fn a_higher_storey_keeps_every_outlet_with_its_tag_and_its_system() {
    let (mut ed, mut fresh) = (editor(), editor());
    house_of(&mut ed, two_floors(3.0));
    let outlets = |ed: &Editor| -> Vec<(i64, String)> {
        let sql = "SELECT p.ref, CAST(p.value AS TEXT) FROM prop p WHERE p.kind='comp' AND p.key=?1 \
                   AND (p.value LIKE '%/fx-supply%' OR p.value LIKE '%/fx-exhaust%') ORDER BY p.ref";
        let mut st = ed.model.sql().prepare(sql).unwrap();
        let rows = st.query_map([ddc_model::KEY_PROP], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let out = rows.collect::<Result<Vec<_>, _>>().unwrap();
        out
    };
    let was = outlets(&ed);
    assert!(was.len() > 4, "{was:?}");
    let host = was[was.len() - 1].0;
    let level = ed.model.component(host).unwrap().level;
    ed.model.tag_element(level, ddc_model::TagHost::Comp(host), false).unwrap();
    house_of(&mut ed, two_floors(3.3));
    assert_eq!(outlets(&ed), was);
    let level = ed.model.component(host).unwrap().level;
    assert!(ed.model.tags(level).unwrap().iter().any(|t| t.spec.host == ddc_model::TagHost::Comp(host)));
    house_of(&mut fresh, two_floors(3.3));
    let (mut now, mut new) = (connections(&ed), connections(&fresh));
    now.retain(|c| new.iter().position(|n| n == c).map(|i| new.remove(i)).is_none());
    // the plan of this height has no cable to the cooker: the one that stands keeps its system
    let cooker = |system: Option<&str>| ("Cooker".to_string(), "Power".to_string(), system.map(str::to_string));
    assert_eq!((now, new), (vec![cooker(Some("Power"))], vec![cooker(None)]), "else connected as in a house built so");
}

/// Another device is planned in the slot of one: a device nobody touched becomes it, one moved by
/// hand stays beside it, and one with a note goes and is named.
#[test]
fn a_device_a_person_worked_on_does_not_become_another_one() {
    for work in ["none", "moved", "note", "pinned"] {
        let mut ed = editor();
        house_of(&mut ed, two_floors(3.0));
        let mut p = build_on(&ed.model, &two_floors(3.0)).unwrap().project;
        let keys = key_map(&p, 1);
        let first = slots::fixture_base(slots::storey_block(0, p.basements.len()));
        let fixtures = &mut p.storeys[0].layout.fixtures;
        let family = |k: &str, f: &str| format!("{}|{f}", k.rsplit_once("/fx-").unwrap().0);
        let places: Vec<String> = (first..).zip(fixtures.iter()).map(|(rel, f)| family(&keys[&rel], f.family)).collect();
        let once = |x: &String| places.iter().filter(|y| *y == x).count() == 1;
        let i = (0..places.len()).find(|&i| keys[&(first + i as u32)].contains("/room-") && once(&places[i]) && fixtures[i].wall.is_none()).unwrap();
        let room = places[i].split('|').next().unwrap().to_string();
        let j = (0..places.len()).find(|&j| !places.contains(&format!("{room}|{}", fixtures[j].family))).unwrap();
        (fixtures[i].family, fixtures[i].ty) = (fixtures[j].family, fixtures[j].ty);
        let n = fixtures.len() as u32;
        let rel = first + i as u32;
        let mut prev = load(&ed.model, "P1").unwrap().recs;
        prev.retain(|k, _| (first..first + slots::FIXTURES_PER_STOREY).contains(k));
        let id = prev[&rel].id;
        if work == "moved" {
            let mut spec = ed.model.component(id).unwrap();
            spec.at.0 += 0.05;
            ed.model.mep_update_device(id, &spec).unwrap();
        } else if work == "note" {
            ed.model.set_prop("comp", id, "Note", Some((Value::Text("mine".into()), ""))).unwrap();
        } else if work == "pinned" {
            ed.model.pin(&[("comp", id)]).unwrap();
        }
        let keys = key_map(&p, 1);
        let asked: BTreeSet<u32> = (first..first + n).collect();
        let (mut slot, mut other) = (None, false);
        let (_, skips) = step(&mut ed, &prev, |cx, sy| {
            devices::follow(&cx.ed.model, sy, &p, &keys)?;
            slot = sy.prev.recs.iter().find(|(_, r)| r.id == id).map(|(rel, _)| *rel);
            other = sy.other.contains(&id);
            delete_gone(cx, &mut vec![], sy, &asked)
        });
        let stands = ed.model.component(id).is_ok();
        let named = skips.iter().any(|s| s.starts_with(&format!("comp {id}:")));
        match work {
            "none" => assert_eq!((slot, other, stands, named), (Some(rel), true, true, false)),
            _ => assert_eq!((slot, other, stands, named), (Some(first + n), false, work != "note", true), "{work}: {skips:?}"),
        }
    }
}

/// A pinned device the plan moves sideways stays, and the rest of the house is revised.
#[test]
fn a_pinned_device_the_plan_moves_stays_and_the_revision_goes_on() {
    let (mut ed, mut free) = (editor(), editor());
    house_of(&mut ed, two_floors(3.0));
    house_of(&mut free, two_floors(3.0));
    house_of(&mut free, two_floors(3.3));
    let place = |ed: &Editor, id: i64| ed.model.component(id).map(|s| (s.at.0, s.at.1)).ok();
    let recs = load(&ed.model, "P1").unwrap().recs;
    let comps: Vec<i64> = recs.values().filter(|r| r.table == "comp").map(|r| r.id).collect();
    let moves = |id: &&i64| place(&free, **id).is_some_and(|p| Some(p) != place(&ed, **id));
    let id = *comps.iter().find(moves).expect("a higher storey moves no device");
    let was = place(&ed, id);
    ed.model.pin(&[("comp", id)]).unwrap();
    let skips = house_of(&mut ed, two_floors(3.3));
    assert_eq!(place(&ed, id), was);
    assert!(skips.iter().any(|s| s.cat == "comp" && s.id == id && s.why.contains("pinned")));
    let others = comps.iter().filter(|x| **x != id && place(&ed, **x) == place(&free, **x)).count();
    assert_eq!(others, comps.len() - 1, "only the pinned one stands elsewhere");
}

#[test]
fn a_duct_sized_by_hand_stays_as_it_is_when_the_storey_grows() {
    let mut ed = editor();
    house_of(&mut ed, two_floors(3.0));
    let round = |s: &RunSpec| matches!(s.section.shape, MepShape::Round { .. }) && s.section.domain == MepDomain::Duct;
    let id = ed.model.mep_runs(None).unwrap().into_iter().find(|id| round(&ed.model.mep_run(*id).unwrap())).unwrap();
    let mut spec = ed.model.mep_run(id).unwrap();
    let MepShape::Round { d } = spec.section.shape else { unreachable!() };
    spec.section.shape = MepShape::Round { d: d + 0.05 };
    ed.model.update_mep_run(id, &spec).unwrap();
    let by_hand = ed.model.mep_run(id).unwrap();
    let skips = house_of(&mut ed, two_floors(3.3));
    assert_eq!(ed.model.mep_run(id).unwrap(), by_hand);
    assert!(skips.iter().any(|s| s.id == id && s.why.contains("changed by hand")), "{:?}", skips.iter().map(|s| &s.why).collect::<Vec<_>>());
}

#[test]
fn the_runs_of_a_network_the_plan_drops_are_deleted() {
    let mut ed = editor();
    let l = ed.level;
    let (a, b) = (duct(l, 0.2, (0.0, 0.0, 2.5), (5.0, 0.0, 2.5)), duct(l, 0.2, (0.0, 4.0, 2.5), (5.0, 4.0, 2.5)));
    let both = MepBuild {
        systems: vec![("Stays".into(), SystemKind::SupplyAir), ("Goes".into(), SystemKind::SupplyAir)],
        runs: vec![(SysRef::New(0), a.clone()), (SysRef::New(1), b)],
        ..MepBuild::default()
    };
    let (mut was, _) = sync_net(&mut ed, &Recs::new(), both);
    // named by its connectors as in a project with devices
    for (r, k) in was.values_mut().zip(1..) {
        r.what = r.what.map(|w| What { sides: Some(k), ..w });
    }
    let (now, _) = sync_net(&mut ed, &was, net("Stays", &[a]));
    assert_eq!(ids(&now), [ids(&was)[0]]);
    assert_eq!(ed.model.mep_runs(None).unwrap(), ids(&now));
}

/// Records as 2.1.0 wrote them: the devices are known by their keys, the runs by their place alone.
#[test]
fn a_house_stored_by_an_earlier_program_is_revised_and_named() {
    let mut ed = editor();
    house_of(&mut ed, two_floors(3.0));
    let stored = load(&ed.model, "P1").unwrap();
    for (b, text) in &stored.blocks {
        let old: String = text
            .lines()
            .map(|l| {
                let run = l.split(' ').nth(1) == Some("mep_run");
                l.split(' ').take(if run { 6 } else { 5 }).collect::<Vec<_>>().join(" ") + "\n"
            })
            .collect();
        ed.model.set_prop(RECIPE, 0, &format!("P1|b{b}"), Some((Value::Text(old), ""))).unwrap();
    }
    let was = connections(&ed).len();
    house_of(&mut ed, two_floors(3.3));
    let recs = load(&ed.model, "P1").unwrap().recs;
    let mut runs: Vec<i64> = recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
    runs.sort_unstable();
    assert_eq!(runs, ed.model.mep_runs(None).unwrap(), "one record for every run");
    assert!(recs.values().any(|r| r.what.is_some_and(|w| w.sides.is_some())));
    assert!(connections(&ed).len() >= was);
    // from here on every run is known
    house_of(&mut ed, two_floors(3.0));
    assert_eq!(ed.model.mep_runs(None).unwrap(), runs);
}

/// A wider house: its devices and runs go on, with one record for every run.
#[test]
fn a_house_made_wider_is_revised_with_its_runs() {
    for services in [false, true] {
        let mut ed = editor();
        let wide = |w: f64| json!({"typology": "house", "floors": 2, "services": services, "footprint": {"width": w, "depth": 10}});
        house_of(&mut ed, wide(12.0));
        house_of(&mut ed, wide(14.0));
        let recs = load(&ed.model, "P1").unwrap().recs;
        let mut runs: Vec<i64> = recs.values().filter(|r| r.table == "mep_run").map(|r| r.id).collect();
        runs.sort_unstable();
        assert_eq!(runs, ed.model.mep_runs(None).unwrap(), "services {services}");
    }
}

/// The house of `n` storeys with services at `height`: what was left out, or the refusal.
fn served(ed: &mut Editor, n: usize, height: f64) -> Result<Vec<Skip>, String> {
    let op = PlanOp::Project(ProjectOp { input: floors(n, height), level: ed.level, slot0: 0, pid: "P1".into() });
    compiling(ed, |cx| compile_one(cx, &op).map_err(|e| e.0).map(|_| cx.skips.clone()))
}

fn devices(ed: &Editor, family: &str) -> Vec<i64> {
    let sql = "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
        WHERE f.name=?1 ORDER BY c.id";
    let mut st = ed.model.sql().prepare(sql).unwrap();
    let ids = st.query_map([family], |r| r.get(0)).unwrap();
    ids.collect::<Result<_, _>>().unwrap()
}

fn count(ed: &Editor, table: &str) -> i64 {
    ed.model.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn apart(a: P3, b: P3) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1).hypot(a.2 - b.2)
}

/// Every end of a run, with the run it is of.
fn run_ends(ed: &Editor) -> Vec<(i64, P3)> {
    let runs = ed.model.mep_runs(None).unwrap();
    let of = |i: i64| {
        let p = ed.model.mep_run(i).unwrap().points;
        [(i, p[0]), (i, p[p.len() - 1])]
    };
    runs.into_iter().flat_map(of).collect()
}

/// Ends of runs that meet neither another run nor a connector.
fn loose_ends(ed: &Editor) -> usize {
    let runs: Vec<(i64, Vec<P3>)> =
        ed.model.mep_runs(None).unwrap().into_iter().map(|i| (i, ed.model.mep_run(i).unwrap().points)).collect();
    let ports = ed.model.component_ports(None).unwrap();
    let on = |q: P3, a: P3, b: P3| {
        let d = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let l = d.0 * d.0 + d.1 * d.1 + d.2 * d.2;
        let t = (((q.0 - a.0) * d.0 + (q.1 - a.1) * d.1 + (q.2 - a.2) * d.2) / l.max(1e-12)).clamp(0.0, 1.0);
        apart(q, (a.0 + d.0 * t, a.1 + d.1 * t, a.2 + d.2 * t)) < 2e-3
    };
    let met = |i: i64, q: P3| {
        ports.iter().any(|p| apart(p.at, q) < 6e-3)
            || runs.iter().any(|r| r.0 != i && r.1.windows(2).any(|w| on(q, w[0], w[1])))
    };
    run_ends(ed).into_iter().filter(|(i, q)| !met(*i, *q)).count()
}

/// Connections of water and power with a run at them.
fn fed(ed: &Editor) -> usize {
    let ends: Vec<P3> = run_ends(ed).into_iter().map(|e| e.1).collect();
    let ports = ed.model.component_ports(None).unwrap();
    ports.iter().filter(|p| p.domain != MepDomain::Duct && ends.iter().any(|e| apart(p.at, *e) < 6e-3)).count()
}

/// Of those, the ones at a place of `stood`.
fn there_ports(ed: &Editor, stood: &[P3]) -> usize {
    let ends: Vec<P3> = run_ends(ed).into_iter().map(|e| e.1).collect();
    let at = |q: P3| stood.iter().any(|s| apart(*s, q) < 6e-3);
    let ports = ed.model.component_ports(None).unwrap();
    ports
        .iter()
        .filter(|p| p.domain != MepDomain::Duct && at(p.at) && ends.iter().any(|e| apart(p.at, *e) < 6e-3))
        .count()
}

/// The devices `pick` names are deleted by hand and the storeys raised twice: they stay away,
/// nothing is built to where they stood, the rest is as in the house nobody touched, and the
/// result names every one of them. Gives the revised house and what was left out.
fn deleted_stay_away(n: usize, pick: impl Fn(&Editor) -> Vec<i64>) -> (Editor, Vec<Skip>) {
    let (mut ed, mut whole) = (editor(), editor());
    served(&mut ed, n, 3.0).unwrap();
    served(&mut whole, n, 3.0).unwrap();
    let gone = pick(&ed);
    assert!(!gone.is_empty(), "the house has no such device");
    for &id in &gone {
        ed.model.delete_component(id).unwrap();
    }
    let skips = served(&mut ed, n, 3.3).unwrap_or_else(|e| panic!("the revision is refused: {e}"));
    served(&mut whole, n, 3.3).unwrap();
    for id in &gone {
        let named = skips.iter().filter(|s| s.cat == "comp" && s.id == *id).count();
        assert_eq!(named, 1, "device {id}: {skips:?}");
    }
    assert_eq!(count(&ed, "comp"), count(&whole, "comp") - gone.len() as i64);
    // where the same devices of the untouched house are now
    let mut stood: Vec<P3> = vec![];
    for id in &gone {
        let ports = whole.model.component_ports(Some(*id)).unwrap();
        assert!(!ports.is_empty(), "device {id} is not in the untouched house");
        stood.extend(ports.into_iter().map(|p| p.at));
    }
    let there = |ed: &Editor| {
        let at = |q: P3| stood.iter().any(|s| apart(*s, q) < 6e-3);
        run_ends(ed).into_iter().filter(|e| at(e.1)).count()
    };
    assert!(there(&whole) > 0, "the untouched house has no run to compare with");
    assert_eq!(there(&ed), 0, "a run is built to a device that is gone");
    assert!(loose_ends(&ed) <= loose_ends(&whole), "{} loose ends, {} before", loose_ends(&ed), loose_ends(&whole));
    assert_eq!(fed(&ed), fed(&whole) - there_ports(&whole, &stood), "a device that stands lost its connection");
    let runs = all_runs(&ed);
    served(&mut ed, n, 3.3).unwrap();
    assert_eq!(all_runs(&ed), runs, "the same revision again changes nothing");
    assert_eq!(count(&ed, "comp"), count(&whole, "comp") - gone.len() as i64);
    (ed, skips)
}

#[test]
fn a_washbasin_deleted_by_hand_stays_away_with_its_pipes() {
    for n in [1, 2] {
        deleted_stay_away(n, |ed| devices(ed, "Washbasin")[..1].to_vec());
    }
}

#[test]
fn a_socket_deleted_by_hand_stays_away_with_its_cable() {
    let (ed, _) = deleted_stay_away(2, |ed| devices(ed, "Socket Outlet")[..1].to_vec());
    assert_eq!(count(&ed, "elec_circuit_dev WHERE comp NOT IN (SELECT id FROM comp)"), 0);
}

#[test]
fn a_lamp_deleted_by_hand_stays_away_with_its_cable() {
    deleted_stay_away(1, |ed| devices(ed, "Ceiling Light")[..1].to_vec());
}

/// Every plumbed device of the storey of the last washbasin.
#[test]
fn a_bathroom_deleted_by_hand_stays_away_with_its_pipes() {
    deleted_stay_away(2, |ed| {
        let level = ed.model.component(*devices(ed, "Washbasin").last().unwrap()).unwrap().level;
        let ports = ed.model.component_ports(None).unwrap();
        let wet: BTreeSet<i64> = ports.iter().filter(|p| p.domain == MepDomain::Pipe).map(|p| p.comp).collect();
        wet.into_iter().filter(|&id| ed.model.component(id).unwrap().level == level).collect()
    });
}

/// Without its board no circuit is left on it; the result says which.
#[test]
fn a_board_deleted_by_hand_leaves_its_circuits_out() {
    let (ed, skips) = deleted_stay_away(2, |ed| devices(ed, "Distribution Board"));
    assert_eq!(count(&ed, "elec_circuit"), 0);
    assert!(skips.iter().any(|s| s.cat == "comp" && s.why.contains("circuits left out")), "{skips:?}");
}

/// Neither placed nor deleted: the build refuses and names the device, also where the record of
/// an earlier step holds no component.
#[test]
fn a_device_never_placed_refuses_the_build_by_name() {
    let spec = project::parse_spec(&two_floors(3.0)).unwrap();
    let p = project::build_project(&spec).unwrap();
    let first = p.services.links.iter().map(|l| (l.storey, l.fixture)).min().unwrap();
    let family = p.storeys[first.0].layout.fixtures[first.1].family;
    let rel = slots::fixture_base(slots::storey_block(first.0, p.basements.len())) + first.1 as u32;
    let none = Rec { table: "comp".into(), id: 0, intent: 1, row: 0, what: None };
    for prev in [Recs::new(), Recs::from([(rel, none)])] {
        let mut ed = editor();
        let why = try_step(&mut ed, &prev, |cx, sy| served_devices(cx, sy, &p).map(|_| ())).unwrap_err();
        assert!(why.contains(family) && why.contains("was not placed"), "{why}");
    }
}

/// The walls of the storeys above the fortieth and of a tower's basements have slots elsewhere.
#[test]
fn a_wall_is_looked_for_where_its_storey_has_its_walls() {
    for blk in [0, 1, slots::LOW_STOREYS - 1, slots::LOW_STOREYS, slots::LOW_STOREYS + 1, slots::MAX_STOREYS - 1] {
        let (first, walls) = (slots::block_base(blk), wall_slot(blk, 0));
        assert_eq!(walls - first, slots::WALLS, "block {blk}");
        assert!(wall_slot(blk, 3) == walls + 3 && walls + 3 < first + slots::PER_STOREY, "block {blk}");
        let fixtures = slots::fixture_base(blk);
        assert!(!(fixtures..fixtures + slots::FIXTURES_PER_STOREY).contains(&walls), "block {blk}");
    }
}

/// A wall deleted with the socket on it: the revision goes through and names the wall.
#[test]
fn a_wall_with_a_socket_deleted_by_hand_does_not_refuse_the_revision() {
    let mut ed = editor();
    served(&mut ed, 2, 3.0).unwrap();
    let on = |ed: &Editor, id: i64| -> Option<i64> {
        ed.model.sql().query_row("SELECT host_wall FROM comp WHERE id=?1", [id], |r| r.get(0)).unwrap()
    };
    let wall = devices(&ed, "Socket Outlet").into_iter().find_map(|id| on(&ed, id)).unwrap();
    ed.model.delete_wall(wall).unwrap();
    let skips = served(&mut ed, 2, 3.3).unwrap_or_else(|e| panic!("the revision is refused: {e}"));
    assert!(skips.iter().any(|s| s.cat == "wall" && s.id == wall), "{skips:?}");
}
