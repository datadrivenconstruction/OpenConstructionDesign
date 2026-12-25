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

/// [`start`] with a floor 30 x 12 on a second level in the shared history: (mine, theirs, L1, L2, slab).
fn floored(d: &Dir, stair: bool) -> (Model, Model, i64, i64, i64) {
    let mut ids = (0, 0);
    let (mine, theirs, c) = start_with(d, |m, c| {
        let l2 = m.add_level("L2", 3.0).unwrap();
        let st = m.add_slab_type("S", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 60.0), (30.0, 60.0), (30.0, 72.0), (0.0, 72.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: l2, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        if stair {
            stair_at(m, c.level, l2, (2.0, 62.0));
        }
        ids = (l2, slab);
    });
    (mine, theirs, c.level, ids.0, ids.1)
}

fn stair_at(m: &mut Model, l1: i64, l2: i64, at: (f64, f64)) -> i64 {
    let s = m.add_stair(&crate::StairSpec::straight(l1, l2, at, 0.0)).unwrap();
    assert_eq!(m.cut_stair_well(s, 0.05).unwrap().len(), 1);
    s
}

fn stairs(m: &Model) -> Vec<(i64, f64)> {
    let mut st = m.db.prepare("SELECT id, x FROM stair ORDER BY x").unwrap();
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap();
    v
}

/// Where the shafts begin and end along x, from the left.
fn wells(m: &Model) -> Vec<(f64, f64)> {
    let mut v: Vec<(f64, f64)> = m
        .shaft_ids()
        .unwrap()
        .iter()
        .map(|s| m.shaft_ring(*s).unwrap().iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0))))
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

fn open_area(m: &Model, slab: i64) -> f64 {
    360.0 - m.slab_quantities(slab).unwrap()[0].area
}

/// Everything stored about wells.
fn well_rows(m: &Model) -> Vec<String> {
    let mut st = m
        .db
        .prepare("SELECT kind||' '||ref||' '||key||' '||value FROM prop WHERE kind IN ('well_stair','well_ramp','stair_well') ORDER BY 1")
        .unwrap();
    let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    v
}

fn merge_all(mine: &mut Model, d: &Dir, picks: &[(String, i64, Pick)]) -> MergeReport {
    let p = prepare(mine, d);
    let plan = mine.merge_preview(&p).unwrap();
    let rep = mine.merge_apply(&p, &plan, picks).unwrap();
    mine.assert_integrity();
    rep
}

fn step(m: &mut Model, stair: i64, by: (f64, f64)) {
    m.move_elements(&[crate::Target::Stair(stair)], by).unwrap();
}

fn same(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.0 - q.0).abs() < 1e-6 && (p.1 - q.1).abs() < 1e-6)
}

#[test]
fn an_opening_follows_its_own_stair_after_a_merge_and_never_a_foreign_one() {
    let d = Dir::new();
    let (mut mine, mut theirs, l1, l2, slab) = floored(&d, false);
    // the same id on both sides, two different stairs
    let a = stair_at(&mut mine, l1, l2, (2.0, 62.0));
    let b = stair_at(&mut theirs, l1, l2, (15.0, 62.0));
    assert_eq!(a, b);
    drop(theirs);
    let (rows, one) = (well_rows(&mine), open_area(&mine, slab));
    merge_all(&mut mine, &d, &[]);
    let s = stairs(&mine);
    assert_eq!((s.len(), s[0].0), (2, a));
    let w = wells(&mine);
    assert_eq!(w.len(), 2);
    assert!((open_area(&mine, slab) - 2.0 * one).abs() < 1e-6);
    step(&mut mine, s[1].0, (3.0, 1.0));
    assert!(same(&wells(&mine), &[w[0], (w[1].0 + 3.0, w[1].1 + 3.0)]), "{:?}", wells(&mine));
    step(&mut mine, s[0].0, (1.0, 1.0));
    assert!(same(&wells(&mine), &[(w[0].0 + 1.0, w[0].1 + 1.0), (w[1].0 + 3.0, w[1].1 + 3.0)]));
    assert!((open_area(&mine, slab) - 2.0 * one).abs() < 1e-6);
    // the colleague's stair takes its well along when it goes
    mine.delete_stair(s[1].0).unwrap();
    assert_eq!(wells(&mine).len(), 1);
    for _ in 0..4 {
        mine.undo().unwrap();
    }
    assert_eq!(well_rows(&mine), rows);
    assert!(same(&wells(&mine), &w[..1]));
    assert!((open_area(&mine, slab) - one).abs() < 1e-6);
}

#[test]
fn a_stair_a_colleague_moved_still_has_a_well_that_follows() {
    let d = Dir::new();
    let (mut mine, mut theirs, _, _, slab) = floored(&d, true);
    let (s, w, one) = (stairs(&mine)[0].0, wells(&mine)[0], open_area(&mine, slab));
    step(&mut theirs, s, (4.0, 1.0));
    drop(theirs);
    merge_all(&mut mine, &d, &[]);
    assert!(same(&wells(&mine), &[(w.0 + 4.0, w.1 + 4.0)]), "{:?}", wells(&mine));
    step(&mut mine, s, (2.0, 1.0));
    assert!(same(&wells(&mine), &[(w.0 + 6.0, w.1 + 6.0)]), "{:?}", wells(&mine));
    assert!((open_area(&mine, slab) - one).abs() < 1e-6);
}

#[test]
fn a_stair_moved_on_both_sides_has_one_well_where_it_ends_up() {
    for (pick, dx) in [(Pick::Mine, 3.0), (Pick::Theirs, 9.0)] {
        let d = Dir::new();
        let (mut mine, mut theirs, _, _, slab) = floored(&d, true);
        let (s, w, one) = (stairs(&mine)[0].0, wells(&mine)[0], open_area(&mine, slab));
        step(&mut mine, s, (3.0, 1.0));
        step(&mut theirs, s, (9.0, 2.0));
        drop(theirs);
        merge_all(&mut mine, &d, &[("stair".to_string(), s, pick)]);
        assert!(same(&wells(&mine), &[(w.0 + dx, w.1 + dx)]), "{pick:?}: {:?}", wells(&mine));
        assert!((open_area(&mine, slab) - one).abs() < 1e-6);
        step(&mut mine, s, (1.0, 1.0));
        assert!(same(&wells(&mine), &[(w.0 + dx + 1.0, w.1 + dx + 1.0)]), "{pick:?}: {:?}", wells(&mine));
    }
}

#[test]
fn a_well_shut_or_a_stair_deleted_on_one_side_stays_so() {
    // shut by the colleague
    let d = Dir::new();
    let (mut mine, mut theirs, ..) = floored(&d, true);
    let s = stairs(&mine)[0].0;
    let well = theirs.shaft_ids().unwrap()[0];
    theirs.delete_shaft(well).unwrap();
    drop(theirs);
    merge_all(&mut mine, &d, &[]);
    step(&mut mine, s, (2.0, 1.0));
    assert!(wells(&mine).is_empty(), "{:?}", wells(&mine));

    // shut on one side, moved with its stair on the other: mine stays
    for shut_here in [true, false] {
        let d = Dir::new();
        let (mut mine, mut theirs, ..) = floored(&d, true);
        let w = wells(&mine)[0];
        let (shut, moved) = if shut_here { (&mut mine, &mut theirs) } else { (&mut theirs, &mut mine) };
        shut.delete_shaft(well).unwrap();
        step(moved, s, (4.0, 1.0));
        drop(theirs);
        merge_all(&mut mine, &d, &[]);
        let want = if shut_here { vec![] } else { vec![(w.0 + 4.0, w.1 + 4.0)] };
        assert!(same(&wells(&mine), &want), "{shut_here}: {:?}", wells(&mine));
        step(&mut mine, s, (1.0, 1.0));
        assert_eq!(wells(&mine).len(), want.len());
    }

    // deleted here, moved there: the well does not come without its stair
    let d = Dir::new();
    let (mut mine, mut theirs, ..) = floored(&d, true);
    mine.delete_stair(s).unwrap();
    step(&mut theirs, s, (4.0, 1.0));
    drop(theirs);
    merge_all(&mut mine, &d, &[("stair".to_string(), s, Pick::Mine)]);
    assert!(stairs(&mine).is_empty() && wells(&mine).is_empty(), "{:?}", wells(&mine));
    assert!(well_rows(&mine).is_empty());
}

#[test]
fn a_stair_the_merge_leaves_out_touches_no_shaft_or_stair_of_mine() {
    for own_stair in [false, true] {
        let d = Dir::new();
        let (mut l2, mut l3) = (0, 0);
        let (mut mine, mut theirs, c) = start_with(&d, |m, _| {
            l2 = m.add_level("L2", 3.0).unwrap();
            l3 = m.add_level("L3", 6.0).unwrap();
        });
        let outer = vec![(0.0, 60.0), (30.0, 60.0), (30.0, 72.0), (0.0, 72.0)];
        let slab_on = |m: &mut Model, level: i64| {
            let st = m.add_slab_type("S", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
            m.add_slab(&crate::SlabSpec { level, slab_type: st, offset: 0.0, outer: outer.clone(), holes: vec![] }).unwrap()
        };
        mine.delete_level(l3).unwrap();
        let ring = vec![(20.0, 64.0), (22.0, 64.0), (22.0, 66.0), (20.0, 66.0)];
        let lift = crate::ShaftSpec { level: c.level, top_level: l2, base_offset: 0.0, top_offset: 0.0, ring };
        let lift = mine.add_shaft(&lift).unwrap();
        let mut s = 0;
        if own_stair {
            s = mine.add_stair(&crate::StairSpec::straight(c.level, l2, (2.0, 66.0), 0.0)).unwrap();
        }
        slab_on(&mut theirs, l3);
        let other = stair_at(&mut theirs, l2, l3, (2.0, 62.0));
        assert_eq!(theirs.shaft_ids().unwrap(), vec![lift], "the same number on both sides");
        assert!(!own_stair || s == other);
        drop(theirs);
        let was = wells(&mine);
        let rep = merge_all(&mut mine, &d, &[]);
        assert!(rep.skipped > 0);
        assert_eq!(mine.shaft_ids().unwrap(), vec![lift]);
        assert!(well_rows(&mine).is_empty(), "{:?}", well_rows(&mine));
        if own_stair {
            step(&mut mine, s, (1.0, 1.0));
        }
        assert_eq!(mine.shaft_ids().unwrap(), vec![lift]);
        assert!(same(&wells(&mine), &was));
    }
}

#[test]
fn a_well_that_arrives_without_its_stair_is_not_given_to_another() {
    let d = Dir::new();
    let (mut low, mut l2, mut slab) = (0, 0, 0);
    let (mut mine, mut theirs, c) = start_with(&d, |m, c| {
        l2 = m.add_level("L2", 3.0).unwrap();
        low = m.add_level("L0", -3.0).unwrap();
        let st = m.add_slab_type("S", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 60.0), (30.0, 60.0), (30.0, 72.0), (0.0, 72.0)];
        slab = m.add_slab(&crate::SlabSpec { level: c.level, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    });
    mine.delete_level(low).unwrap();
    let s = mine.add_stair(&crate::StairSpec::straight(c.level, l2, (15.0, 66.0), 0.0)).unwrap();
    assert_eq!(stair_at(&mut theirs, low, c.level, (2.0, 62.0)), s, "the same number on both sides");
    drop(theirs);
    merge_all(&mut mine, &d, &[]);
    assert_eq!(stairs(&mine).len(), 1);
    assert!(wells(&mine).is_empty(), "{:?}", wells(&mine));
    assert!(well_rows(&mine).is_empty(), "{:?}", well_rows(&mine));
    assert!(open_area(&mine, slab).abs() < 1e-6);
}

#[test]
fn a_well_shut_by_a_colleague_stays_shut_in_a_file_from_before_headrooms_were_kept() {
    let d = Dir::new();
    let (mut mine, mut theirs, c) = start_with(&d, |m, c| {
        let l2 = m.add_level("L2", 3.0).unwrap();
        let st = m.add_slab_type("S", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 60.0), (30.0, 60.0), (30.0, 72.0), (0.0, 72.0)];
        m.add_slab(&crate::SlabSpec { level: l2, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        stair_at(m, c.level, l2, (2.0, 62.0));
        m.db.execute("DELETE FROM prop WHERE key='clear'", []).unwrap();
    });
    let s = stairs(&mine)[0].0;
    set_len(&mut mine, c.walls[0], 0.0, 6.0);
    assert!(well_rows(&mine).iter().any(|r| r.contains(" clear ")), "an edit stores the headroom");
    let well = theirs.shaft_ids().unwrap()[0];
    theirs.delete_shaft(well).unwrap();
    drop(theirs);
    merge_all(&mut mine, &d, &[]);
    assert!(wells(&mine).is_empty(), "{:?}", wells(&mine));
    step(&mut mine, s, (2.0, 1.0));
    assert!(wells(&mine).is_empty(), "{:?}", wells(&mine));
}
