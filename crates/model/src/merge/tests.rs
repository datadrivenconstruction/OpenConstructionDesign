// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::{LayerSpec, WallSpec};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ddc-merge-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }

    fn file(&self, n: &str) -> PathBuf {
        self.0.join(n)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

mod settings;

struct Common {
    level: i64,
    types: (i64, i64),
    walls: [i64; 3],
}

fn open(p: &Path) -> Model {
    Model::open(p.to_str().unwrap()).unwrap()
}

fn wall_spec(y: f64, level: i64, t: i64) -> WallSpec {
    WallSpec {
        a: (0.0, y),
        b: (5.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: t,
        offset0: None,
    }
}

/// Shared history: three walls far from each other (editing one does not touch its neighbours).
fn start(d: &Dir) -> (Model, Model, Common) {
    start_with(d, |_, _| {})
}

/// [`start`] with `prep` run on the shared history just before the colleague's copy is taken.
fn start_with(d: &Dir, prep: impl FnOnce(&mut Model, &Common)) -> (Model, Model, Common) {
    let mut mine = open(&d.file("mine.ddc"));
    let level = mine.add_level("L1", 0.0).unwrap();
    let layer = |t: f64| {
        vec![LayerSpec {
            material: "brick".into(),
            thickness: t,
        }]
    };
    let t1 = mine.add_wall_type("thin", &layer(0.1)).unwrap();
    let t2 = mine.add_wall_type("thick", &layer(0.3)).unwrap();
    let walls = [0.0, 20.0, 40.0].map(|y| mine.add_wall(&wall_spec(y, level, t1)).unwrap());
    let common = Common {
        level,
        types: (t1, t2),
        walls,
    };
    prep(&mut mine, &common);
    mine.snapshot_to(&d.file("theirs.ddc")).unwrap();
    let theirs = open(&d.file("theirs.ddc"));
    (mine, theirs, common)
}

fn prepare(m: &Model, d: &Dir) -> Prepared {
    prepare_merge(
        &m.merge_lineage().unwrap(),
        &d.file("theirs.ddc"),
        &d.file("work"),
    )
    .unwrap()
}

fn axis_b(m: &Model, id: i64) -> Option<(f64, f64)> {
    m.db.query_row("SELECT bx, \"by\" FROM wall WHERE id=?1", [id], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .ok()
}

fn wall_type(m: &Model, id: i64) -> i64 {
    m.db.query_row("SELECT wtype FROM wall WHERE id=?1", [id], |r| r.get(0))
        .unwrap()
}

fn count(m: &Model, t: &str) -> i64 {
    m.db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
        .unwrap()
}

fn set_len(m: &mut Model, id: i64, y: f64, len: f64) {
    m.set_wall_axis(id, (0.0, y), (len, y)).unwrap();
}

#[test]
fn edits_on_both_sides_merge_field_by_field() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let w = c.walls[0];
    mine.set_wall_type(w, c.types.1).unwrap();
    set_len(&mut theirs, w, 0.0, 7.0);
    let added = theirs
        .add_wall(&wall_spec(60.0, c.level, c.types.0))
        .unwrap();
    theirs.delete_wall(c.walls[2]).unwrap();
    drop(theirs);

    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    assert_eq!((plan.added, plan.changed, plan.deleted), (1, 1, 1));
    let rep = mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!((rep.added, rep.changed, rep.deleted), (1, 1, 1));

    assert_eq!(wall_type(&mine, w), c.types.1, "mine stays");
    assert_eq!(axis_b(&mine, w), Some((7.0, 0.0)), "theirs arrives");
    assert_eq!(axis_b(&mine, c.walls[2]), None);
    assert_eq!(count(&mine, "wall"), 3);
    let _ = added;
    mine.assert_integrity();
}

#[test]
fn same_field_changed_twice_is_a_conflict_with_per_element_choice() {
    for (pick, want) in [(Pick::Mine, 6.0), (Pick::Theirs, 7.0)] {
        let d = Dir::new();
        let (mut mine, mut theirs, c) = start(&d);
        let w = c.walls[0];
        set_len(&mut mine, w, 0.0, 6.0);
        set_len(&mut theirs, w, 0.0, 7.0);
        drop(theirs);
        let p = prepare(&mine, &d);
        let plan = mine.merge_preview(&p).unwrap();
        assert_eq!(plan.conflicts.len(), 1, "{plan:?}");
        let cf = &plan.conflicts[0];
        assert_eq!(
            (cf.table.as_str(), cf.id, cf.case),
            ("wall", w, MergeCase::EditEdit)
        );
        assert!(cf.fields.iter().any(|f| f.field == "bx"));
        let rep = mine
            .merge_apply(&p, &plan, &[("wall".to_string(), w, pick)])
            .unwrap();
        assert_eq!(rep.kept_mine + rep.took_theirs, 1);
        assert_eq!(axis_b(&mine, w), Some((want, 0.0)));
        mine.assert_integrity();
    }
}

#[test]
fn delete_there_versus_edit_here() {
    for (pick, alive) in [(Pick::Mine, true), (Pick::Theirs, false)] {
        let d = Dir::new();
        let (mut mine, mut theirs, c) = start(&d);
        let w = c.walls[1];
        set_len(&mut mine, w, 20.0, 6.0);
        theirs.delete_wall(w).unwrap();
        drop(theirs);
        let p = prepare(&mine, &d);
        let plan = mine.merge_preview(&p).unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].case, MergeCase::DeletedThere);
        assert_eq!(plan.deleted, 0, "not deleted without a decision");
        mine.merge_apply(&p, &plan, &[("wall".to_string(), w, pick)])
            .unwrap();
        assert_eq!(axis_b(&mine, w).is_some(), alive);
        mine.assert_integrity();
    }
}

#[test]
fn delete_here_versus_edit_there_restores_on_request() {
    for (pick, alive) in [(Pick::Mine, false), (Pick::Theirs, true)] {
        let d = Dir::new();
        let (mut mine, mut theirs, c) = start(&d);
        let w = c.walls[1];
        mine.delete_wall(w).unwrap();
        set_len(&mut theirs, w, 20.0, 7.0);
        drop(theirs);
        let p = prepare(&mine, &d);
        let plan = mine.merge_preview(&p).unwrap();
        assert_eq!(plan.conflicts[0].case, MergeCase::DeletedHere);
        let before = mine.content_hash().unwrap();
        mine.merge_apply(&p, &plan, &[("wall".to_string(), w, pick)])
            .unwrap();
        assert_eq!(axis_b(&mine, w).is_some(), alive);
        if alive {
            assert_eq!(axis_b(&mine, w), Some((7.0, 20.0)));
        }
        mine.assert_integrity();
        mine.undo().unwrap();
        assert_eq!(mine.content_hash().unwrap(), before);
    }
}

#[test]
fn hand_placed_marks_alone_are_something_to_merge() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let view = crate::phases::ViewKey::Plan(c.level);
    let key = "grid:A:a".to_string();
    theirs.set_view_hands(view, &[(key.clone(), Some((1.0, 0.0)))]).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert_eq!((plan.marks, plan.marks_left, plan.nothing), (1, 0, false), "{plan:?}");
    assert!(mine.view_hands(view).unwrap().is_empty(), "preview writes nothing");
    let rep = mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!((rep.marks, rep.marks_left), (1, 0));
    assert_eq!(mine.view_hands(view).unwrap().get(&key), Some(&(1.0, 0.0)));
    mine.undo().unwrap();
    assert!(mine.view_hands(view).unwrap().is_empty());
}

#[test]
fn the_gap_rules_of_the_other_side_are_counted_not_taken() {
    use crate::GapKind;
    let d = Dir::new();
    let key = |w: i64| ("wall".to_string(), w);
    let (mut mine, mut theirs, c) = start_with(&d, |m, c| {
        m.set_gap_rule(&key(c.walls[0]), &key(c.walls[1]), GapKind::Min, 5.0).unwrap();
    });
    theirs.set_gap_rule(&key(c.walls[1]), &key(c.walls[2]), GapKind::Min, 6.0).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert_eq!((plan.gaps_left, plan.nothing), (1, true), "the shared rule is no news: {plan:?}");
    assert_eq!(mine.gap_rules().unwrap().len(), 1);
    mine.set_gap_rule(&key(c.walls[1]), &key(c.walls[2]), GapKind::Min, 6.0).unwrap();
    let p = prepare(&mine, &d);
    assert_eq!(mine.merge_preview(&p).unwrap().gaps_left, 0, "the same rule is here already");
}

#[test]
fn undo_restores_the_exact_hash_in_one_step() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    set_len(&mut mine, c.walls[0], 0.0, 6.0);
    mine.add_wall(&wall_spec(80.0, c.level, c.types.0)).unwrap();
    set_len(&mut theirs, c.walls[1], 20.0, 7.0);
    theirs.delete_wall(c.walls[2]).unwrap();
    theirs
        .add_wall(&wall_spec(60.0, c.level, c.types.1))
        .unwrap();
    drop(theirs);

    let before = mine.content_hash().unwrap();
    let ops = count(&mine, "op");
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert_eq!(
        mine.content_hash().unwrap(),
        before,
        "preview writes nothing"
    );
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_ne!(mine.content_hash().unwrap(), before);
    assert_eq!(count(&mine, "op"), ops + 1);
    mine.undo().unwrap();
    assert_eq!(mine.content_hash().unwrap(), before);
    mine.assert_integrity();
}

#[test]
fn new_ids_do_not_collide_with_work_on_this_side() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let here = mine.add_wall(&wall_spec(80.0, c.level, c.types.1)).unwrap();
    let there = theirs
        .add_wall(&wall_spec(60.0, c.level, c.types.0))
        .unwrap();
    assert_eq!(
        here, there,
        "the same fresh id on both sides is the hard case"
    );
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    assert_eq!(plan.added, 1);
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(count(&mine, "wall"), 5);
    assert_eq!(axis_b(&mine, here), Some((5.0, 80.0)));
    mine.assert_integrity();
}

#[test]
fn repeat_merge_adds_no_copies() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    theirs
        .add_wall(&wall_spec(60.0, c.level, c.types.0))
        .unwrap();
    theirs.snapshot_to(&d.file("t1.ddc")).unwrap();
    let p = prepare_merge(
        &mine.merge_lineage().unwrap(),
        &d.file("t1.ddc"),
        &d.file("w1"),
    )
    .unwrap();
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(count(&mine, "wall"), 4);

    let p = prepare_merge(
        &mine.merge_lineage().unwrap(),
        &d.file("t1.ddc"),
        &d.file("w2"),
    )
    .unwrap();
    assert!(p.peer.is_some());
    let plan = mine.merge_preview(&p).unwrap();
    assert!(plan.nothing, "{plan:?}");

    // the peer keeps working: only the new changes arrive
    theirs
        .add_wall(&wall_spec(70.0, c.level, c.types.0))
        .unwrap();
    theirs.snapshot_to(&d.file("t2.ddc")).unwrap();
    let p = prepare_merge(
        &mine.merge_lineage().unwrap(),
        &d.file("t2.ddc"),
        &d.file("w3"),
    )
    .unwrap();
    let plan = mine.merge_preview(&p).unwrap();
    assert_eq!((plan.added, plan.changed, plan.deleted), (1, 0, 0));
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(count(&mine, "wall"), 5);
    mine.assert_integrity();
}

#[test]
fn stale_preview_is_refused() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    set_len(&mut theirs, c.walls[0], 0.0, 7.0);
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    set_len(&mut mine, c.walls[1], 20.0, 6.0);
    assert!(matches!(
        mine.merge_apply(&p, &plan, &[]),
        Err(Error::Conflict(_))
    ));
}

#[test]
fn unrelated_file_is_refused() {
    let d = Dir::new();
    let mine = open(&d.file("mine.ddc"));
    let other = open(&d.file("other.ddc"));
    drop(other);
    let res = prepare_merge(
        &mine.merge_lineage().unwrap(),
        &d.file("other.ddc"),
        &d.file("work"),
    );
    assert!(matches!(res, Err(MergeError::NoCommonBase)));
}

#[test]
fn colleague_file_is_not_touched() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    set_len(&mut theirs, c.walls[0], 0.0, 7.0);
    let their_hash = theirs.content_hash().unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(
        open(&d.file("theirs.ddc")).content_hash().unwrap(),
        their_hash
    );
}

#[test]
fn version_compare_lists_elements_with_a_place() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    set_len(&mut mine, c.walls[0], 0.0, 6.0);
    theirs.delete_wall(c.walls[1]).unwrap();
    let there = theirs
        .add_wall(&wall_spec(60.0, c.level, c.types.0))
        .unwrap();
    drop(theirs);
    let copy = crate::prepare_compare(&d.file("theirs.ddc"), &d.file("cmp")).unwrap();
    let v = mine.compare_version(&copy).unwrap();
    let find = |id: i64| {
        v.elements
            .iter()
            .find(|e| e.table == "wall" && e.id == id)
            .unwrap()
    };
    let changed = find(c.walls[0]);
    assert_eq!(changed.kind, crate::DiffKind::Differs);
    assert!(changed.fields.iter().any(|f| f == "bx"));
    assert_eq!(changed.spot.unwrap().level, Some(c.level));
    assert_eq!(find(c.walls[1]).kind, crate::DiffKind::HereOnly);
    let new = find(there);
    assert_eq!(new.kind, crate::DiffKind::ThereOnly);
    assert_eq!(new.spot.unwrap().min, [0.0, 60.0]);
    assert!(v.total >= 3);
    assert!(v.tables.iter().any(|t| t.table == "wall"));
}

/// AI bookkeeping (audit log, consents, option recipes) is not model content: compare, merge and
/// the content hash ignore it. The snapshot table counts still list options a restore would drop.
#[test]
fn ai_bookkeeping_is_not_a_model_difference() {
    let d = Dir::new();
    let (mine, theirs, _) = start(&d);
    drop(theirs);
    let h0 = mine.content_hash().unwrap();
    mine.db
        .execute_batch(
            "INSERT INTO ai_audit(ts, session, actor, event) VALUES (1, 's', 'user', 'ask');
             INSERT INTO ai_policy(key, value) VALUES ('k', 'v');
             INSERT INTO ai_option(set_name, name, base_head, envelope) VALUES ('s', 'a', 0, '{}');
             INSERT INTO ai_option_merge(option_id, seq, stamp) VALUES (1, 1, 0);",
        )
        .unwrap();
    assert_eq!(mine.content_hash().unwrap(), h0);
    let copy = crate::prepare_compare(&d.file("theirs.ddc"), &d.file("cmp")).unwrap();
    let v = mine.compare_version(&copy).unwrap();
    assert!(
        !v.elements.iter().any(|e| e.table.starts_with("ai_")),
        "{:?}",
        v.elements.iter().map(|e| &e.table).collect::<Vec<_>>()
    );
    assert!(v.tables.iter().any(|t| t.table == "ai_option"));
}

/// The list of tool runs belongs to its file: a merge brings the content, not the list.
#[test]
fn the_list_of_tool_runs_stays_with_its_file() {
    use crate::tool_steps::{ToolWork, KEY};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let work = ToolWork::begin(&theirs).unwrap();
    theirs.add_wall(&wall_spec(60.0, c.level, c.types.0)).unwrap();
    work.end(&theirs, true).unwrap();
    assert!(theirs.ai_policy(KEY).unwrap().is_some());
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert_eq!(mine.merge_apply(&p, &plan, &[]).unwrap().added, 1);
    assert_eq!(mine.ai_policy(KEY).unwrap(), None);
}

#[test]
fn merge_remaps_bool_ids() {
    use crate::{BoolRequest, Form, MassSpec};
    use ddc_geom::csg::BoolOp;
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let cube = |lo, hi| MassSpec {
        level: c.level,
        name: "box".into(),
        void: false,
        inplace: false,
        form: Form::Cuboid { lo, hi },
    };
    let cut = |m: &mut Model, x: f64| {
        let a = m.add_mass(&cube((x, 0., 0.), (x + 4., 4., 3.))).unwrap();
        let b = m
            .add_mass(&cube((x + 1., 1., -1.), (x + 2., 2., 4.)))
            .unwrap();
        let r = m
            .apply_boolean(&BoolRequest {
                op: BoolOp::Subtract,
                a,
                b,
                name: None,
            })
            .unwrap();
        (a, b, r)
    };
    // both sides add forms with the same fresh ids: the colleague's ids move
    let here = cut(&mut mine, 0.0);
    let there = cut(&mut theirs, 100.0);
    assert_eq!(here, there, "the same fresh ids on both sides");
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    mine.merge_apply(&p, &plan, &[]).unwrap();

    assert_eq!(count(&mine, "mass"), 6);
    assert_eq!(count(&mine, "mass_bool"), 2);
    assert_eq!(
        mine.boolean_link(here.2).unwrap().map(|l| (l.a, l.b)),
        Some((here.0, here.1)),
        "own link is untouched"
    );
    let theirs_r = mine
        .masses()
        .unwrap()
        .into_iter()
        .filter(|&r| r != here.2)
        .find_map(|r| mine.boolean_link(r).unwrap())
        .expect("colleague link arrives");
    for id in [theirs_r.result, theirs_r.a, theirs_r.b] {
        assert!(![here.0, here.1, here.2].contains(&id), "{id} is remapped");
        assert!(mine.mass(id).is_ok());
    }
    // the link still points at the colleague's own cubes (x from 100), not at ours
    let lo = |id| mine.mass_body(id).unwrap().bbox().unwrap().0.x;
    assert!(lo(theirs_r.a) > 50.0 && lo(theirs_r.b) > 50.0 && lo(theirs_r.result) > 50.0);
    assert_eq!(
        mine.boolean_dependents(theirs_r.a).unwrap(),
        vec![theirs_r.result]
    );
    mine.assert_integrity();
}

/// Parameter locks are this project's settings, not content: the content hash and version
/// compare ignore them, and a merge keeps this side's locks and takes none of the colleague's.
#[test]
fn compare_ignores_param_lock_rows() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    set_len(&mut theirs, c.walls[1], 20.0, 8.0);
    theirs.set_param_lock(&[("wall", c.walls[2], "Mark")]).unwrap();
    drop(theirs);
    let h0 = mine.content_hash().unwrap();
    mine.set_param_lock(&[("wall", c.walls[0], "Fire")]).unwrap();
    assert_eq!(mine.content_hash().unwrap(), h0, "a lock is not content");
    let copy = crate::prepare_compare(&d.file("theirs.ddc"), &d.file("cmp")).unwrap();
    let v = mine.compare_version(&copy).unwrap();
    assert!(
        !v.elements.iter().any(|e| e.table == "param_lock"),
        "{:?}",
        v.elements.iter().map(|e| &e.table).collect::<Vec<_>>()
    );
    assert!(!v.tables.iter().any(|t| t.table == "param_lock"));
    assert!(v.elements.iter().any(|e| e.table == "wall" && e.id == c.walls[1]));
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(axis_b(&mine, c.walls[1]), Some((8.0, 20.0)));
    assert!(mine.param_locked("wall", c.walls[0], "Fire").unwrap(), "own lock kept");
    assert!(!mine.param_locked("wall", c.walls[2], "Mark").unwrap(), "no lock taken");
}

/// An apply inside an atomic plan (an open transaction) cannot DETACH: the next merge must not
/// stop on the alias left attached; each apply is one undo step.
#[test]
fn merge_apply_inside_a_step_then_again() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    for (k, y) in [(1, 60.0), (2, 70.0)] {
        theirs
            .add_wall(&wall_spec(y, c.level, c.types.0))
            .unwrap();
        let t = d.file(&format!("s{k}.ddc"));
        theirs.snapshot_to(&t).unwrap();
        let p = prepare_merge(
            &mine.merge_lineage().unwrap(),
            &t,
            &d.file(&format!("sw{k}")),
        )
        .unwrap();
        let plan = mine.merge_preview(&p).unwrap();
        if k == 1 {
            mine.atomic("wall_merge", |m| m.merge_apply(&p, &plan, &[]))
                .unwrap();
        } else {
            let (_, wrote) = mine.step(|m| m.merge_apply(&p, &plan, &[])).unwrap();
            assert!(wrote);
        }
        assert_eq!(count(&mine, "wall"), 3 + k);
    }
    mine.undo().unwrap();
    assert_eq!(count(&mine, "wall"), 4, "one undo step per apply");
    mine.assert_integrity();
}

fn fire_edit(id: i64, v: &str) -> crate::Edit {
    crate::Edit::ParamValue {
        param: "Fire".into(),
        kind: "wall".into(),
        id,
        value: Some(crate::PVal::Text(v.into())),
    }
}

fn fire_value(m: &Model, id: i64) -> Option<crate::PVal> {
    let p = m.params().unwrap().into_iter().find(|d| d.spec.name == "Fire").unwrap().id;
    m.param_value(p, "wall", id).unwrap()
}

/// A colleague's parameter value never overwrites a locked value here; unlocked ones merge.
#[test]
fn merge_keeps_locked_parameter_value() {
    let d = Dir::new();
    let text = |v: &str| Some(crate::PVal::Text(v.into()));
    let (mut mine, mut theirs, c) = start_with(&d, |m, c| {
        m.add_param(&crate::ParamSpec {
            name: "Fire".into(),
            ptype: crate::ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        })
        .unwrap();
        m.apply_edits(&[fire_edit(c.walls[0], "EI15"), fire_edit(c.walls[1], "EI15")]).unwrap();
    });
    theirs
        .apply_edits(&[fire_edit(c.walls[0], "EI90"), fire_edit(c.walls[1], "EI90")])
        .unwrap();
    drop(theirs);
    mine.set_param_lock(&[("wall", c.walls[0], "Fire")]).unwrap();
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    let rep = mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(fire_value(&mine, c.walls[0]), text("EI15"), "locked value kept");
    assert_eq!(fire_value(&mine, c.walls[1]), text("EI90"), "unlocked value merged");
    assert_eq!(rep.locked, 1);
    assert!(mine.param_locked("wall", c.walls[0], "Fire").unwrap());
}

#[test]
fn an_area_scheme_of_the_other_side_arrives_with_its_areas() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    theirs.add_area_scheme("Rent").unwrap();
    let ring = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
    theirs.add_scheme_area("Rent", c.level, "Shop", 50.0, vec![ring]).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(mine.area_schemes().unwrap(), ["Rent"]);
    assert_eq!(mine.scheme_report("Rent").unwrap()[0].counted(), 6.0);
    mine.undo().unwrap();
    assert!(mine.area_schemes().unwrap().is_empty());
}

#[test]
fn a_tag_of_the_other_side_keeps_its_own_type() {
    use crate::{TagCat, TagHost, TagSpec, TagType};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let a = mine.add_tag_type(&TagType::starter(TagCat::Wall, "Mine"), &[]).unwrap();
    let tag = TagSpec { level: c.level, host: TagHost::Wall(c.walls[0]), offset: (0.0, 1.0), leader: false };
    let tags = theirs.add_tags(&[tag]).unwrap();
    let b = theirs.add_tag_type(&TagType::starter(TagCat::Wall, "Theirs"), &tags).unwrap();
    assert_eq!(a, b, "both new types have one number");
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    let sql = "SELECT t.name FROM dim d JOIN tag_type t ON t.id=d.annot_type";
    assert_eq!(mine.db.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap(), "Theirs");
}

#[test]
fn a_tag_type_of_the_other_side_shows_its_own_parameter_in_its_own_text_style() {
    use crate::{TagCat, TagPart, TagSrc, TagType};
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let param = |m: &mut Model, name: &str| {
        m.add_param(&crate::ParamSpec {
            name: name.into(),
            ptype: crate::ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        })
        .unwrap()
    };
    let style = |m: &mut Model, name: &str| {
        let mut s = m.text_styles().unwrap().remove(0);
        s.name = name.into();
        m.add_text_style(&s).unwrap()
    };
    let (a, b) = (param(&mut mine, "Mine"), param(&mut theirs, "Theirs"));
    assert_eq!(a, b, "both new parameters have one number");
    assert_eq!(style(&mut mine, "Mine"), style(&mut theirs, "Theirs"));
    let text = theirs.text_styles().unwrap().into_iter().find(|s| s.name == "Theirs").unwrap().id;
    let mut ty = TagType::starter(TagCat::Wall, "T");
    ty.rows = vec![vec![TagPart::new(TagSrc::Param(b, "Theirs".into()))]];
    ty.text_style = Some(text);
    theirs.add_tag_type(&ty, &[]).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    let sql = "SELECT id FROM pparam WHERE name='Theirs'";
    let here: i64 = mine.db.query_row(sql, [], |r| r.get(0)).unwrap();
    assert_ne!(here, b);
    let got = mine.tag_types().unwrap().remove(0);
    assert_eq!(got.rows[0][0].src, TagSrc::Param(here, "Theirs".into()));
    let style = mine.text_styles().unwrap().into_iter().find(|s| Some(s.id) == got.text_style).unwrap();
    assert_eq!(style.name, "Theirs");
}

#[test]
fn references_of_tags_do_not_move_tables_in_the_text_hash() {
    let m = Model::open(":memory:").unwrap();
    let s = tables::load(&m.db, &[]).unwrap();
    let at = |n: &str| s.index(n).unwrap();
    assert!(at("dim") < at("tag_type") && at("dim") < at("view_def"));
}

#[test]
fn a_section_that_goes_takes_its_tags() {
    let d = Dir::new();
    let (mut m, _, c) = start(&d);
    let sec = crate::SectionSpec {
        kind: crate::ViewKind::Section,
        name: "S".into(),
        a: (1.0, -2.0),
        b: (1.0, 2.0),
        depth: 5.0,
        far_clip: false,
        steps: vec![],
    };
    let sec = m.add_view_def(&sec).unwrap();
    let tag = crate::TagSpec { level: c.level, host: crate::TagHost::Wall(c.walls[0]), offset: (0.0, 1.0), leader: false };
    let tags = m.add_tags(&[tag.clone(), tag]).unwrap();
    m.db.execute("UPDATE dim SET annot_view=?1 WHERE id=?2", [sec, tags[0]]).unwrap();
    let s = tables::load(&m.db, &[]).unwrap();
    drop_row(&m.db, &s, &mut crate::Snapshots::new(), "view_def", sec).unwrap();
    assert_eq!(count(&m, "dim"), 1, "the tag of the plan stays");
}

#[test]
fn tags_arrive_without_a_type_deleted_on_this_side() {
    use crate::{TagCat, TagHost, TagSpec, TagType};
    let d = Dir::new();
    let tag = |c: &Common, i: usize| TagSpec {
        level: c.level,
        host: TagHost::Wall(c.walls[i]),
        offset: (0.0, 1.0),
        leader: false,
    };
    let prep = |m: &mut Model, c: &Common| {
        m.add_tags(&[tag(c, 0)]).unwrap();
        m.add_tag_type(&TagType::starter(TagCat::Wall, "T"), &[]).unwrap();
    };
    let (mut mine, mut theirs, c) = start_with(&d, prep);
    let ty = mine.tag_types().unwrap()[0].id;
    let old: i64 = mine.db.query_row("SELECT id FROM dim", [], |r| r.get(0)).unwrap();
    mine.delete_tag_type(ty).unwrap();
    let new = theirs.add_tags(&[tag(&c, 1)]).unwrap()[0];
    theirs.set_tag_type(&[old, new], Some(ty)).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(count(&mine, "dim"), 2, "the new tag came");
    assert_eq!(count(&mine, "dim WHERE annot_type IS NOT NULL"), 0);
    mine.undo().unwrap();
    assert_eq!(count(&mine, "dim"), 1);
}

#[test]
fn dimensions_of_the_other_side_keep_their_own_style() {
    use crate::{AnnoShape, AnnoView, DimKind, DimRef, DimSpec, DimStyle};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let style = |n: &str| DimStyle { name: n.into(), ..Default::default() };
    let a = mine.add_dim_style(&style("Mine"), &[], &[]).unwrap();
    let dim = DimSpec {
        level: c.level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, 0.0)), DimRef::Point((3.0, 0.0))],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 1.0,
        tier: 0,
        auto: false,
    };
    let dim = theirs.add_dim(&dim).unwrap();
    let shape = AnnoShape::Dims { pts: vec![(0.0, 0.0), (6.0, 0.0)], at: (0.0, -1.0) };
    let chain = theirs.add_anno(AnnoView::Plan(c.level), &shape, None, None).unwrap();
    let b = theirs.add_dim_style(&style("Theirs"), &[dim], &[chain]).unwrap();
    assert_eq!(a, b, "both new styles have one number");
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    for (t, col) in [("dim", "annot_style"), ("anno", "dim_style")] {
        let sql = format!("SELECT s.name FROM {t} x JOIN anno_dim_style s ON s.id=x.{col}");
        assert_eq!(mine.db.query_row(&sql, [], |r| r.get::<_, String>(0)).unwrap(), "Theirs", "{t}");
    }
}

#[test]
fn a_view_template_of_the_other_side_keeps_its_own_filter_and_dimension_style() {
    use crate::{DimStyle, FilterUse, GfxOverride, TemplateField, ViewFilterSpec, ViewGfx};
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let both = |m: &mut Model, n: &str| {
        let f = m.add_view_filter(&ViewFilterSpec { name: n.into(), ..Default::default() }).unwrap();
        (f, m.add_dim_style(&DimStyle { name: n.into(), ..Default::default() }, &[], &[]).unwrap())
    };
    let a = both(&mut mine, "Mine");
    let b = both(&mut theirs, "Theirs");
    assert_eq!(a, b, "both sides gave the same numbers");
    let used = FilterUse { filter: b.0, enabled: true, visible: false, over: GfxOverride::default() };
    let spec = ViewGfx { filters: vec![used], dim_style: Some(b.1), ..Default::default() };
    theirs.add_view_template("T", &[TemplateField::Categories, TemplateField::Filters], &spec).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    let t = mine.view_templates().unwrap().remove(0);
    let filters = mine.view_filters().unwrap();
    let style = mine.dim_styles().unwrap().into_iter().find(|s| Some(s.id) == t.spec.dim_style).unwrap();
    let filter = filters.iter().find(|f| f.id == t.spec.filters[0].filter).unwrap();
    assert_eq!((filter.spec.name.as_str(), style.name.as_str()), ("Theirs", "Theirs"));
}

#[test]
fn dimensions_arrive_without_a_style_deleted_on_this_side() {
    use crate::{DimKind, DimRef, DimSpec, DimStyle};
    let d = Dir::new();
    let dim = |level: i64, y: f64| DimSpec {
        level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, y)), DimRef::Point((3.0, y))],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 1.0,
        tier: 0,
        auto: false,
    };
    let prep = |m: &mut Model, c: &Common| {
        m.add_dim(&dim(c.level, 0.0)).unwrap();
        m.add_dim_style(&DimStyle { name: "S".into(), ..Default::default() }, &[], &[]).unwrap();
        m.set_dim_style(None, &[], &[]).unwrap();
    };
    let (mut mine, mut theirs, c) = start_with(&d, prep);
    let style = mine.dim_styles().unwrap()[0].id;
    let old: i64 = mine.db.query_row("SELECT id FROM dim", [], |r| r.get(0)).unwrap();
    mine.delete_dim_style(style).unwrap();
    let new = theirs.add_dim(&dim(c.level, 5.0)).unwrap();
    theirs.set_dim_style(Some(style), &[old, new], &[]).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(count(&mine, "dim"), 2, "the new dimension came");
    assert_eq!(count(&mine, "dim WHERE annot_style IS NOT NULL"), 0);
    mine.undo().unwrap();
    assert_eq!(count(&mine, "dim"), 1);
}

/// A chain and a note on level `level`, the note with text and line styles of their own.
fn draw_on(m: &mut Model, level: i64, name: &str) -> (i64, i64) {
    use crate::{AnnoShape, AnnoView, DimKind, DimRef, DimSpec, LineStyle, TextStyle};
    let dim = DimSpec {
        level,
        kind: DimKind::Linear,
        refs: vec![DimRef::Point((0.0, 0.0)), DimRef::Point((3.0, 0.0))],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 1.0,
        tier: 0,
        auto: false,
    };
    let dim = m.add_dim(&dim).unwrap();
    let mut text: TextStyle = m.text_styles().unwrap().remove(0);
    let mut line: LineStyle = m.line_styles().unwrap().remove(0);
    (text.name, line.name) = (format!("text {name}"), format!("line {name}"));
    let (text, line) = (m.add_text_style(&text).unwrap(), m.add_line_style(&line).unwrap());
    let shape = AnnoShape::Dims { pts: vec![(0.0, 0.0), (6.0, 0.0)], at: (0.0, -1.0) };
    (dim, m.add_anno(AnnoView::Plan(level), &shape, Some(text), Some(line)).unwrap())
}

#[test]
fn drawings_of_the_other_side_stay_on_their_own_level_with_their_own_styles() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let a = mine.add_level("Mine", 3.0).unwrap();
    let b = theirs.add_level("Theirs", 6.0).unwrap();
    assert_eq!(a, b, "both new levels have one number");
    draw_on(&mut mine, a, "mine");
    draw_on(&mut theirs, b, "theirs");
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    let rep = mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(rep.skipped, 0);
    let names = |sql: &str| -> Vec<String> {
        let mut st = mine.db.prepare(sql).unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        v
    };
    assert_eq!(names("SELECT l.name FROM dim d JOIN level l ON l.id=d.level ORDER BY d.id"), ["Mine", "Theirs"]);
    let notes = "SELECT l.name||'/'||t.name||'/'||s.name FROM anno a JOIN level l ON l.id=a.view_id \
        JOIN anno_text_style t ON t.id=a.text_style JOIN anno_line_style s ON s.id=a.line_style ORDER BY a.id";
    assert_eq!(names(notes), ["Mine/text mine/line mine", "Theirs/text theirs/line theirs"]);
    mine.assert_integrity();
}

#[test]
fn a_drawing_on_a_level_deleted_here_is_left_out_and_a_tag_without_a_level_arrives() {
    let d = Dir::new();
    let mut top = 0;
    let (mut mine, mut theirs, _) = start_with(&d, |m, _| top = m.add_level("Top", 3.0).unwrap());
    mine.delete_level(top).unwrap();
    let (dim, _) = draw_on(&mut theirs, top, "theirs");
    // one step of the journal: a row outside it counts as shared history
    theirs
        .op("dim_add", |db| {
            db.execute(
                "INSERT INTO dim(level,kind,refs,dx,dy,side,offset,tier,auto) \
                 SELECT 0,kind,refs,dx,dy,side,offset,tier,auto FROM dim WHERE id=?1",
                [dim],
            )?;
            let id = db.last_insert_rowid();
            Ok(((), id, crate::ops::Inv::default().delete("dim", "id", id)))
        })
        .unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    let rep = mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(rep.skipped, 2, "the chain and the note of the deleted level");
    assert_eq!((count(&mine, "dim WHERE level=0"), count(&mine, "dim"), count(&mine, "anno")), (1, 1, 0));
}

#[test]
fn references_of_annotations_do_not_move_tables_in_the_text_hash() {
    let m = Model::open(":memory:").unwrap();
    let s = tables::load(&m.db, &[]).unwrap();
    let at = |n: &str| s.index(n).unwrap();
    assert!(at("anno") < at("anno_detail_def") && at("anno") < at("anno_text_style"));
    assert!(at("dim") < at("level"));
}

#[test]
fn a_scheme_spelled_otherwise_is_the_scheme_here() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let ring = |x: f64| vec![vec![(x, 0.0), (x + 4.0, 0.0), (x + 4.0, 3.0), (x, 3.0)]];
    mine.add_area_scheme("Rent").unwrap();
    mine.add_scheme_area("Rent", c.level, "Shop", 50.0, ring(0.0)).unwrap();
    for s in ["Other", "rent"] {
        theirs.add_area_scheme(s).unwrap();
    }
    theirs.add_scheme_area("rent", c.level, "Over", 50.0, ring(2.0)).unwrap();
    theirs.add_scheme_area("rent", c.level, "Free", 50.0, ring(6.0)).unwrap();
    theirs.show_area_scheme(c.level, "rent").unwrap();
    let number = |m: &Model, s: &str| m.numbered_schemes().unwrap().into_iter().find(|x| x.1 == s).unwrap().0;
    let (own, there) = (number(&mine, "Rent"), number(&theirs, "rent"));
    assert_ne!(own, there);
    let sheet = theirs.add_sheet(&crate::SheetDef::new("A-1", "S")).unwrap();
    let place = crate::SchedulePlace { sheet, schedule: format!("area_scheme:{there}"), pos: (10.0, 10.0) };
    theirs.add_schedule_place(&place).unwrap();
    drop(theirs);
    let before = mine.scheme_report("Rent").unwrap();
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    let rep = mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!(mine.area_schemes().unwrap(), ["Other", "Rent"], "an empty scheme comes too");
    assert_eq!((plan.views, rep.views), (1, 1));
    let areas = mine.scheme_areas("Rent", c.level).unwrap();
    assert_eq!(areas.iter().map(|a| (a.id, a.name.as_str())).collect::<Vec<_>>(), [(1, "Shop"), (2, "Free")]);
    assert_eq!(rep.areas_left, 1, "the one left out is told");
    assert_eq!(mine.shown_area_scheme(c.level).unwrap().as_deref(), Some("Rent"));
    let key: String = mine.db.query_row("SELECT schedule FROM sheet_schedule", [], |r| r.get(0)).unwrap();
    assert_eq!(key, format!("area_scheme:{own}"));
    mine.undo().unwrap();
    assert_eq!(mine.scheme_report("Rent").unwrap(), before);
    assert_eq!(mine.shown_area_scheme(c.level).unwrap(), None);
}

#[test]
fn work_wanted_by_the_colleague_arrives_with_its_place_and_fact() {
    use crate::scope::{FactSpec, IntentSpec, Subject};
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start(&d);
    let add = |m: &mut Model, text: &str, wall: i64| {
        let on = vec![Subject::new("wall", wall)];
        m.add_intent(&IntentSpec { text: text.into(), author: "Ann".into(), at: 1, on, ..Default::default() }).unwrap();
    };
    add(&mut mine, "keep", c.walls[0]);
    add(&mut theirs, "repaint", c.walls[1]);
    theirs.set_fact(&FactSpec::new(Subject::new("wall", c.walls[1]), "coats", "2", "")).unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    for (wall, text) in [(c.walls[0], "keep"), (c.walls[1], "repaint")] {
        let e = mine.scope_effective(&Subject::new("wall", wall)).unwrap();
        let got: Vec<&str> = e.intents.iter().map(|i| i.value.text.as_str()).collect();
        assert_eq!(got, [text]);
    }
    let e = mine.scope_effective(&Subject::new("wall", c.walls[1])).unwrap();
    assert_eq!(e.facts[0].value.spec.value, "2");
    mine.assert_integrity();
}

#[test]
fn a_copy_without_shared_history_merges_by_global_id_and_deletes_nothing() {
    let d = Dir::new();
    let (mut mine, theirs, c) = start_with(&d, |m, c| {
        for w in c.walls {
            m.ensure_element_key("wall", w).unwrap();
        }
    });
    drop(theirs);
    // the colleague's copy came another way: another project tag and no journal
    {
        let db = rusqlite::Connection::open(d.file("theirs.ddc")).unwrap();
        db.execute_batch("UPDATE meta SET value=value+1 WHERE key='project_uid'; DELETE FROM op;").unwrap();
    }
    let mut theirs = open(&d.file("theirs.ddc"));
    let w = c.walls[0];
    mine.set_wall_type(w, c.types.1).unwrap();
    set_len(&mut theirs, w, 0.0, 7.0);
    theirs.add_wall(&wall_spec(60.0, c.level, c.types.0)).unwrap();
    theirs.delete_wall(c.walls[2]).unwrap();
    drop(theirs);

    let p = prepare(&mine, &d);
    assert!(p.by_key);
    let plan = mine.merge_preview(&p).unwrap();
    let cf: Vec<_> = plan.conflicts.iter().filter(|x| x.table == "wall").collect();
    assert_eq!(cf.iter().map(|x| x.id).collect::<Vec<_>>(), [w], "only the wall both copies changed: {plan:?}");
    assert_eq!(cf[0].case, MergeCase::AddAdd);
    assert_eq!(plan.deleted, 0, "no common history: a deletion there is not detected");
    let walls = count(&mine, "wall");
    let head = super::head(&mine.db).unwrap();
    let rep = mine.merge_apply(&p, &plan, &[("wall".into(), w, Pick::Theirs)]).unwrap();
    assert_eq!(rep.took_theirs, 1);
    assert_eq!(count(&mine, "wall"), walls + 1, "the new wall added, the one deleted there kept");
    assert_eq!(axis_b(&mine, w), Some((7.0, 0.0)));
    assert!(axis_b(&mine, c.walls[2]).is_some());
    mine.undo().unwrap();
    assert_eq!(count(&mine, "wall"), walls, "one undo step");
    assert_eq!(super::head(&mine.db).unwrap(), head);
}

#[test]
fn an_unrelated_file_with_no_key_in_common_is_still_refused() {
    let d = Dir::new();
    let mut mine = open(&d.file("mine.ddc"));
    let l = mine.add_level("L1", 0.0).unwrap();
    let t = mine.add_wall_type("t", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w = mine.add_wall(&wall_spec(0.0, l, t)).unwrap();
    mine.ensure_element_key("wall", w).unwrap();
    let mut other = open(&d.file("theirs.ddc"));
    let l2 = other.add_level("L1", 0.0).unwrap();
    let t2 = other.add_wall_type("t", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
    let w2 = other.add_wall(&wall_spec(5.0, l2, t2)).unwrap();
    other.set_prop("wall", w2, crate::keys::MINTED_PROP, Some((rusqlite::types::Value::Text("x/other".into()), ""))).unwrap();
    drop(other);
    let r = prepare_merge(&mine.merge_lineage().unwrap(), &d.file("theirs.ddc"), &d.file("work"));
    assert!(matches!(r, Err(MergeError::NoCommonBase)), "{r:?}");
}

#[test]
fn a_circuit_of_the_other_side_stays_with_its_own_panel_and_level() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let place = |m: &mut Model, level: i64, x: f64| {
        let f = m.load_library_family("Chair").unwrap();
        let t = m.comp_types(f).unwrap()[0].0;
        m.add_component(&crate::CompSpec::at(level, t, x, 10.0)).unwrap()
    };
    let new = |m: &mut Model, x: f64| {
        let level = m.add_level(&format!("At {x}"), x).unwrap();
        (level, place(m, level, x), place(m, level, x + 0.5))
    };
    let a = new(&mut mine, 6.0);
    let b = new(&mut theirs, 9.0);
    assert_eq!(a, b, "both sides gave the same numbers");
    // the links are what is merged here, any component does for a panel
    let (level, panel, device) = b;
    // one step of the journal: a row outside it counts as shared history
    theirs
        .op("elec_circuit_add", |db| {
            db.execute_batch(&format!(
                "INSERT INTO elec_circuit(id,panel,number,name,kind,voltage,poles,breaker,cable,max_drop) \
                 VALUES (1,{panel},1,'C','lighting',230,1,10,1.5,3);
                 INSERT INTO elec_circuit_dev(circuit,comp,connector) VALUES (1,{device},'Power');
                 INSERT INTO elec_cable(circuit,level,points) VALUES (1,{level},'0 0 9');"
            ))?;
            let inv = crate::ops::Inv::default()
                .delete("elec_cable", "circuit", 1)
                .delete("elec_circuit_dev", "circuit", 1)
                .delete("elec_circuit", "id", 1);
            Ok(((), 1, inv))
        })
        .unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    mine.merge_apply(&p, &plan, &[]).unwrap();
    let at = |sql: &str| mine.db.query_row(sql, [], |r| r.get::<_, f64>(0)).unwrap();
    assert_eq!(at("SELECT c.x FROM elec_circuit e JOIN comp c ON c.id=e.panel"), 9.0);
    assert_eq!(at("SELECT c.x FROM elec_circuit_dev e JOIN comp c ON c.id=e.comp"), 9.5);
    assert_eq!(at("SELECT l.elevation FROM elec_cable e JOIN level l ON l.id=e.level"), 9.0);
}

fn survey(e: f64) -> ([crate::SurveyPoint; 1], crate::GeoEdit) {
    let p = crate::SurveyPoint { name: "SP".into(), at: (1.0, 2.0, 0.0), real: (e, 2000.0, 10.0) };
    ([p], crate::GeoEdit { crs_name: Some("Site grid".into()), ..Default::default() })
}

#[test]
fn a_survey_point_of_the_colleague_arrives_with_its_site() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    let (pts, e) = survey(1000.0);
    theirs.set_survey(&pts, &e).unwrap();
    let site = theirs.site().unwrap();
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);
    mine.merge_apply(&p, &plan, &[]).unwrap();
    assert_eq!((mine.survey_points().unwrap(), mine.site().unwrap()), (pts.to_vec(), site));
}

#[test]
fn two_different_survey_points_are_a_conflict() {
    let d = Dir::new();
    let (mut mine, mut theirs, _) = start(&d);
    for (m, v) in [(&mut mine, 1000.0), (&mut theirs, 1003.0)] {
        let (pts, e) = survey(v);
        m.set_survey(&pts, &e).unwrap();
    }
    drop(theirs);
    let p = prepare(&mine, &d);
    let plan = mine.merge_preview(&p).unwrap();
    assert!(!plan.conflicts.is_empty(), "{plan:?}");
}

#[test]
fn a_cancel_is_heard_inside_the_merge_and_the_bar_moves() {
    let d = Dir::new();
    let text = |v: &str| Some(crate::PVal::Text(v.into()));
    let (mut mine, mut theirs, c) = start_with(&d, |m, c| {
        m.add_param(&crate::ParamSpec {
            name: "Fire".into(),
            ptype: crate::ParamType::Text,
            per_type: false,
            unit: String::new(),
            group: String::new(),
            guid: None,
            categories: vec!["wall".into()],
        })
        .unwrap();
        m.apply_edits(&[fire_edit(c.walls[0], "EI15"), fire_edit(c.walls[1], "EI15")]).unwrap();
    });
    theirs
        .apply_edits(&[fire_edit(c.walls[0], "EI90"), fire_edit(c.walls[1], "EI90")])
        .unwrap();
    drop(theirs);
    mine.set_param_lock(&[("wall", c.walls[0], "Fire")]).unwrap();
    let p = prepare(&mine, &d);
    let t = ddc_geom::cancel::Token::new();
    t.cancel();
    let stopped = ddc_geom::cancel::scope(&t, || mine.merge_preview(&p));
    assert!(matches!(stopped, Err(crate::Error::Cancelled)));
    let plan = mine.merge_preview(&p).unwrap();
    let ticks = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let heard = ticks.clone();
    let tick: crate::TickFn = std::sync::Arc::new(move |_, _, _| {
        heard.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    crate::with_ticks(tick, || mine.merge_apply(&p, &plan, &[])).unwrap();
    assert!(ticks.load(std::sync::atomic::Ordering::Relaxed) > 5);
}

/// Number of the row both copies add to every table.
const ROW: i64 = 1000;

/// Text columns that hold ids, as they name row [`ROW`].
const TEXT_ROW: &[(&str, &str, &str)] = &[
    ("an_override", "target", "m:column:1000"),
    ("an_override", "anchor", "{\"ends\":[\"m:beam:1000:start\"]}"),
    ("load", "target", "p:slab:1000"),
    ("datum_extent", "view", "plan:1000"),
    ("steel_conn", "members", "column:1000;beam:1000"),
];

/// The kind word of a "kind + id" reference; some are not the table's name.
fn kind_word(table: &str, col: &str) -> &'static str {
    match (table, col) {
        ("analytical_adj", "kind") | ("rebar_cover" | "rebar_set", "host_kind") | ("brace", "host_a") => "column",
        ("brace", "host_b") => "beam",
        _ => "wall",
    }
}

/// Adds row [`ROW`] to `table`, every reference pointing at a row [`ROW`].
fn add_row(db: &Connection, table: &str, refs: &[tables::RefCol], side: i64) {
    use rusqlite::types::Value as V;
    let columns: Vec<(String, String)> = db
        .prepare("SELECT name, upper(type) FROM pragma_table_info(?1, 'main')")
        .unwrap()
        .query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let value = |name: &str, ty: &str| {
        if name == "id" {
            return V::Integer(ROW);
        }
        if let Some(t) = TEXT_ROW.iter().find(|t| t.0 == table && t.1 == name) {
            return V::Text(t.2.into());
        }
        for r in refs {
            match r {
                tables::RefCol::To { col, .. } if col == name => return V::Integer(ROW),
                tables::RefCol::Poly { col, .. } if col == name => return V::Integer(ROW),
                tables::RefCol::Poly { kind, .. } if kind == name => return V::Text(kind_word(table, name).into()),
                tables::RefCol::View { col, .. } if *col == name => return V::Integer(ROW),
                tables::RefCol::View { kind: Some(k), .. } if *k == name => return V::Text("plan".into()),
                _ => {}
            }
        }
        if ty.contains("TEXT") {
            V::Text(format!("s{side}"))
        } else {
            V::Integer(side)
        }
    };
    let names = columns.iter().map(|c| tables::q(&c.0)).collect::<Vec<_>>().join(",");
    let marks = vec!["?"; columns.len()].join(",");
    db.execute(
        &format!("INSERT OR REPLACE INTO {}({names}) VALUES ({marks})", tables::q(table)),
        rusqlite::params_from_iter(columns.iter().map(|c| value(&c.0, &c.1))),
    )
    .unwrap_or_else(|e| panic!("{table}: {e}"));
}

fn holds_text_ids(table: &str) -> bool {
    TEXT_ROW.iter().any(|t| t.0 == table)
}

/// One row in every table that refers or is referred to.
fn add_everywhere(db: &Connection, s: &tables::Schema, side: i64) {
    db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    let mut wanted: std::collections::HashSet<&str> =
        ["view_def", "stair", "slab", "shaft", "room", "wall", "col", "beam"].into();
    let all = s.tables.iter().map(|t| &t.refs).chain(s.children.iter().map(|c| &c.refs));
    for r in all.flatten() {
        if let tables::RefCol::To { parent, .. } = r {
            wanted.insert(parent.as_str());
        }
    }
    for t in &s.tables {
        if !t.refs.is_empty() || wanted.contains(t.name.as_str()) || holds_text_ids(&t.name) {
            add_row(db, &t.name, &t.refs, side);
        }
    }
    for c in s.children.iter().filter(|c| c.spec.table != "prop") {
        add_row(db, c.spec.table, &c.refs, side);
    }
    let prop = |kind: &str, key: &str, value: rusqlite::types::Value| {
        db.execute(
            "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,'')",
            rusqlite::params![kind, ROW, key, value],
        )
        .unwrap();
    };
    use rusqlite::types::Value as V;
    let spec = format!(
        "{{\"hidden\":[[\"wall\",{ROW}]],\"level\":{{\"id\":{ROW},\"offset\":1.0}},\"focus\":{{\"storey\":{ROW}}}}}"
    );
    prop("view3d", "spec", V::Text(spec));
    prop("stair_well", "stair", V::Real(ROW as f64));
    prop("well_stair", &format!("slab:{ROW}"), V::Real(1.0));
    prop("room_height", "typed", V::Integer(1));
    prop("wall", "note", V::Text(format!("s{side}")));
}

fn number(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap_or_else(|e| panic!("{sql}: {e}"))
}

#[test]
fn every_reference_of_rows_added_by_both_copies_points_at_the_row_of_its_own_copy() {
    let d = Dir::new();
    let (mine, theirs, _) = start(&d);
    drop(theirs);
    let p = prepare(&mine, &d);
    let s = tables::load(&mine.db, &["main"]).unwrap();
    for t in ["opening", "mep_port", "group_inst", "asm_joint", "rebar_set", "brace", "viewport"] {
        assert!(s.table(t).is_some(), "{t}");
    }
    add_everywhere(&mine.db, &s, 1);
    add_everywhere(&Connection::open(&p.their).unwrap(), &s, 2);

    attach(&mine.db, &p).unwrap();
    let tx = mine.db.unchecked_transaction().unwrap();
    let a = analyze::analyze(&tx, &p).unwrap();
    apply::apply(&tx, &mut Snapshots::new(), &p, &a, &HashMap::new()).unwrap();
    tx.commit().unwrap();
    detach(&mine.db);

    // their row of a number taken here is the next one
    let new = ROW + 1;
    let wrong = |table: &str, owner: &str, refs: &[tables::RefCol]| {
        let mut wrong = vec![];
        for (side, id) in [("mine", ROW), ("theirs", new)] {
            let rows = format!("SELECT count(*) FROM {} WHERE {}={id}", tables::q(table), tables::q(owner));
            if number(&mine.db, &rows) == 0 {
                wrong.push(format!("{side} {table}: no row"));
                continue;
            }
            for r in refs {
                let col = match r {
                    tables::RefCol::To { col, .. } | tables::RefCol::Poly { col, .. } => col.as_str(),
                    tables::RefCol::View { col, .. } => *col,
                };
                if number(&mine.db, &format!("{rows} AND {} IS NOT {id}", tables::q(col))) != 0 {
                    wrong.push(format!("{side} {table}.{col}"));
                }
            }
            for t in TEXT_ROW.iter().filter(|t| t.0 == table) {
                let want = t.2.replace(&ROW.to_string(), &id.to_string());
                let found = format!("{rows} AND {}='{want}'", tables::q(t.1));
                if number(&mine.db, &found) == 0 {
                    wrong.push(format!("{side} {table}.{}", t.1));
                }
            }
        }
        wrong
    };
    let mut all = vec![];
    for t in s.tables.iter().filter(|t| !t.refs.is_empty() || holds_text_ids(&t.name)) {
        all.extend(wrong(&t.name, "id", &t.refs));
    }
    for c in s.children.iter().filter(|c| c.spec.table != "prop") {
        all.extend(wrong(c.spec.table, c.owner_col(), &c.refs));
    }
    assert!(all.is_empty(), "{all:#?}");

    let prop = |kind: &str, key: &str| -> String {
        let sql = "SELECT CAST(value AS TEXT) FROM prop WHERE kind=?1 AND ref=?2 AND key=?3";
        mine.db
            .query_row(sql, rusqlite::params![kind, new, key], |r| r.get(0))
            .unwrap_or_else(|e| panic!("{kind} {key}: {e}"))
    };
    let spec: serde_json::Value = serde_json::from_str(&prop("view3d", "spec")).unwrap();
    assert_eq!(spec["hidden"][0][1], new);
    assert_eq!(spec["level"]["id"], new);
    assert_eq!(spec["focus"]["storey"], new);
    assert_eq!(prop("stair_well", "stair"), format!("{new}.0"));
    prop("well_stair", &format!("slab:{new}"));
    prop("room_height", "typed");
    assert_eq!(prop("wall", "note"), "s2");
}

#[test]
fn a_deleted_host_takes_its_joint_and_leaves_its_brace() {
    let d = Dir::new();
    let (mine, _, _) = start(&d);
    let s = tables::load(&mine.db, &["main"]).unwrap();
    add_everywhere(&mine.db, &s, 1);
    let mut snaps = Snapshots::new();
    apply::drop_row(&mine.db, &s, &mut snaps, "col", ROW).unwrap();
    assert_eq!(number(&mine.db, "SELECT count(*) FROM brace WHERE id=1000 AND host_a IS NULL AND ref_a IS NULL"), 1);
    mine.db.execute("UPDATE asm_joint SET a=1, b=1000", []).unwrap();
    apply::drop_row(&mine.db, &s, &mut snaps, "comp", ROW).unwrap();
    assert_eq!(number(&mine.db, "SELECT count(*) FROM asm_joint"), 0);
}

#[test]
fn both_copies_keep_their_own_floor_of_one_stair_well() {
    let d = Dir::new();
    let (mine, theirs, _) = start_with(&d, |m, _| {
        m.db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        add_row(&m.db, "stair", &[], 1);
    });
    drop(theirs);
    let p = prepare(&mine, &d);
    let floor = |db: &Connection, side: i64| {
        db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        add_row(db, "slab", &[], side);
        db.execute(
            "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('well_stair',?1,?2,?3,'')",
            rusqlite::params![ROW, format!("slab:{ROW}"), side],
        )
        .unwrap();
    };
    floor(&mine.db, 1);
    floor(&Connection::open(&p.their).unwrap(), 2);

    attach(&mine.db, &p).unwrap();
    let tx = mine.db.unchecked_transaction().unwrap();
    let a = analyze::analyze(&tx, &p).unwrap();
    apply::apply(&tx, &mut Snapshots::new(), &p, &a, &HashMap::new()).unwrap();
    tx.commit().unwrap();
    detach(&mine.db);

    for (slab, side) in [(ROW, 1), (ROW + 1, 2)] {
        let sql = format!("SELECT count(*) FROM prop WHERE kind='well_stair' AND key='slab:{slab}' AND value={side}");
        assert_eq!(number(&mine.db, &sql), 1, "slab {slab}");
    }
}
