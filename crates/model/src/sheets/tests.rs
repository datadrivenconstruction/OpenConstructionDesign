// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{SectionSpec, ViewKind};

fn section() -> SectionSpec {
    SectionSpec {
        kind: ViewKind::Section,
        name: "1-1".into(),
        a: (1.0, -1.0),
        b: (1.0, 5.0),
        depth: 10.0,
        far_clip: false,
        steps: vec![],
    }
}

fn vp(sheet: i64, view: ViewRef) -> ViewportDef {
    ViewportDef {
        sheet,
        view,
        scale: 100.0,
        center: (180.0, 150.0),
        crop: None,
        title: "Plan".into(),
    }
}

fn count(m: &Model, t: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn numbers_increment_keeping_width() {
    assert_eq!(increment_number("A-101"), "A-102");
    assert_eq!(increment_number("A-109"), "A-110");
    assert_eq!(
        increment_number(crate::test_ru::ru("sheet_no_09")),
        crate::test_ru::ru("sheet_no_10")
    );
    assert_eq!(increment_number("A-1.a"), "A-2.a");
    assert_eq!(
        increment_number(crate::test_ru::ru("word_sheet")),
        crate::test_ru::ru("word_sheet_1")
    );
    assert_eq!(increment_number("99"), "100");
    assert_eq!(
        increment_number("A-18446744073709551615"),
        "A-18446744073709551616"
    );
    assert_eq!(
        increment_number("X-099999999999999999999"),
        "X-100000000000000000000"
    );
}

/// Moving and deleting a mixed selection, properties with revisions: each is one undo step.
#[test]
fn sheet_items_are_single_undo_steps() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let plan = ViewRef::Plan {
        level: l1,
        cut: 1.2,
    };
    let s = m.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
    let v = m.add_viewport(&vp(s, plan)).unwrap();
    let place = |pos| SchedulePlace {
        sheet: s,
        schedule: "doors".into(),
        pos,
    };
    let q = m.add_schedule_place(&place((10.0, 10.0))).unwrap();
    m.move_sheet_items(&[(v, (200.0, 160.0))], &[(q, (20.0, 30.0))])
        .unwrap();
    assert_eq!(m.viewport(v).unwrap().center, (200.0, 160.0));
    assert_eq!(m.schedule_places(s).unwrap()[0].1.pos, (20.0, 30.0));
    m.undo().unwrap();
    assert_eq!(m.viewport(v).unwrap().center, (180.0, 150.0));
    assert_eq!(m.schedule_places(s).unwrap()[0].1.pos, (10.0, 10.0));
    // an error on the second item also rolls back the first
    assert!(m
        .move_sheet_items(&[(v, (1.0, 1.0))], &[(999, (0.0, 0.0))])
        .is_err());
    assert_eq!(m.viewport(v).unwrap().center, (180.0, 150.0));

    m.delete_sheet_items(&[v], &[q]).unwrap();
    assert_eq!((count(&m, "viewport"), count(&m, "sheet_schedule")), (0, 0));
    m.undo().unwrap();
    assert_eq!((count(&m, "viewport"), count(&m, "sheet_schedule")), (1, 1));

    let rev = Revision {
        mark: "1".into(),
        date: "2026-11-04".into(),
        description: "d".into(),
        author: "a".into(),
    };
    let mut d = m.sheet(s).unwrap();
    d.name = "b".into();
    m.save_sheet_with_revisions(Some(s), &d, std::slice::from_ref(&rev))
        .unwrap();
    assert_eq!(
        (m.sheet(s).unwrap().name, m.revisions(s).unwrap().len()),
        ("b".to_string(), 1)
    );
    m.undo().unwrap();
    assert_eq!(
        (m.sheet(s).unwrap().name, m.revisions(s).unwrap().len()),
        ("a".to_string(), 0)
    );
    let n = m
        .save_sheet_with_revisions(None, &SheetDef::new("A-102", "c"), &[rev])
        .unwrap();
    assert_eq!(m.revisions(n).unwrap().len(), 1);
    m.undo().unwrap();
    assert!(m.sheet(n).is_err());
    assert_eq!(count(&m, "sheet_rev"), 0);
}

#[test]
fn sheet_crud_undo_and_unique_numbers() {
    let mut m = Model::open(":memory:").unwrap();
    assert_eq!(m.next_sheet_number().unwrap(), "A-101");
    let mut s = SheetDef::new("A-101", "Plan of floor 1");
    s.fields.insert("developer".into(), "Ivanov".into());
    let a = m.add_sheet(&s).unwrap();
    assert_eq!(m.sheet(a).unwrap(), s);
    assert_eq!(m.next_sheet_number().unwrap(), "A-102");
    assert!(m.add_sheet(&SheetDef::new("A-101", "dup")).is_err());
    let mut bad = SheetDef::new("X", "x");
    bad.paper = "B5".into();
    assert!(m.add_sheet(&bad).is_err());
    bad.paper = "ANSI D".into();
    bad.standard = "din".into();
    assert!(m.add_sheet(&bad).is_err());

    let mut s2 = s.clone();
    s2.name = "Plan".into();
    s2.paper = "A1".into();
    s2.landscape = false;
    m.update_sheet(a, &s2).unwrap();
    assert_eq!(m.sheet(a).unwrap(), s2);
    m.undo().unwrap();
    assert_eq!(m.sheet(a).unwrap(), s);

    let b = m.add_sheet(&SheetDef::new("A-102", "Sections")).unwrap();
    let mut clash = m.sheet(b).unwrap();
    clash.number = "A-101".into();
    assert!(m.update_sheet(b, &clash).is_err());
    m.delete_sheet(a).unwrap();
    assert!(m.sheet(a).is_err());
    m.undo().unwrap();
    assert_eq!(m.sheet(a).unwrap(), s);
    m.assert_integrity();
}

#[test]
fn order_and_renumbering() {
    let mut m = Model::open(":memory:").unwrap();
    let ids: Vec<i64> = ["A-101", "A-102", "A-103"]
        .iter()
        .map(|n| m.add_sheet(&SheetDef::new(n, n)).unwrap())
        .collect();
    m.move_sheet(ids[2], -2).unwrap();
    let order: Vec<i64> = m.sheets().unwrap().iter().map(|s| s.0).collect();
    assert_eq!(order, vec![ids[2], ids[0], ids[1]]);
    assert!(m.reorder_sheets(&[ids[0], ids[1]]).is_err());
    // swapping numbers within a set does not hit uniqueness
    m.renumber_sheets(&order, "A-101").unwrap();
    let nums: Vec<String> = m
        .sheets()
        .unwrap()
        .into_iter()
        .map(|s| s.1.number)
        .collect();
    assert_eq!(nums, ["A-101", "A-102", "A-103"]);
    assert_eq!(m.sheet(ids[2]).unwrap().number, "A-101");
    // a clash with a sheet outside the set is rejected without changes
    assert!(m.renumber_sheets(&[ids[2]], "A-102").is_err());
    assert_eq!(m.sheet(ids[2]).unwrap().number, "A-101");
    m.undo().unwrap();
    assert_eq!(m.sheet(ids[2]).unwrap().number, "A-103");
    m.undo().unwrap();
    let order: Vec<i64> = m.sheets().unwrap().iter().map(|s| s.0).collect();
    assert_eq!(order, ids);
}

#[test]
fn revisions_replace_and_undo() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let r1 = Revision {
        mark: "1".into(),
        date: "01.11.26".into(),
        description: "Issue".into(),
        author: "AI".into(),
    };
    m.set_revisions(a, std::slice::from_ref(&r1)).unwrap();
    let r2 = Revision {
        mark: "2".into(),
        description: "Comments".into(),
        ..r1.clone()
    };
    m.set_revisions(a, &[r1.clone(), r2.clone()]).unwrap();
    assert_eq!(m.revisions(a).unwrap(), vec![r1.clone(), r2]);
    m.undo().unwrap();
    assert_eq!(m.revisions(a).unwrap(), vec![r1]);
    m.undo().unwrap();
    assert!(m.revisions(a).unwrap().is_empty());
}

#[test]
fn viewports_validate_move_and_undo() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let s = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let plan = ViewRef::Plan {
        level: l1,
        cut: DEFAULT_CUT,
    };
    let v = m.add_viewport(&vp(s, plan)).unwrap();
    assert_eq!(m.viewport(v).unwrap(), vp(s, plan));
    assert!(m.add_viewport(&vp(999, plan)).is_err());
    assert!(m
        .add_viewport(&vp(
            s,
            ViewRef::Plan {
                level: 77,
                cut: 1.2
            }
        ))
        .is_err());
    assert!(m.add_viewport(&vp(s, ViewRef::View(5))).is_err());
    let mut bad = vp(s, plan);
    bad.scale = 0.0;
    assert!(m.add_viewport(&bad).is_err());
    bad.scale = 50.0;
    bad.crop = Some([1.0, 0.0, 1.0, 3.0]);
    assert!(m.add_viewport(&bad).is_err());

    let mut moved = vp(s, plan);
    moved.scale = 50.0;
    moved.crop = Some([0.0, 0.0, 6.0, 4.0]);
    m.update_viewport(v, &moved).unwrap();
    assert_eq!(m.viewport(v).unwrap(), moved);
    m.move_viewports(&[(v, (100.0, 120.0))]).unwrap();
    assert_eq!(m.viewport(v).unwrap().center, (100.0, 120.0));
    m.undo().unwrap();
    assert_eq!(m.viewport(v).unwrap(), moved);
    m.undo().unwrap();
    assert_eq!(m.viewport(v).unwrap(), vp(s, plan));
    assert_eq!(m.placements(plan).unwrap(), vec![(v, s)]);
    m.delete_viewport(v).unwrap();
    assert!(m.viewports(s).unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.viewports(s).unwrap().len(), 1);
    m.assert_integrity();
}

#[test]
fn deleting_a_view_removes_its_viewports_and_undo_restores() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let sec = m.add_view_def(&section()).unwrap();
    let s = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let vs = m.add_viewport(&vp(s, ViewRef::View(sec))).unwrap();
    let vp2 = m
        .add_viewport(&vp(
            s,
            ViewRef::Plan {
                level: l2,
                cut: 1.2,
            },
        ))
        .unwrap();
    let keep = m
        .add_viewport(&vp(
            s,
            ViewRef::Plan {
                level: l1,
                cut: 1.2,
            },
        ))
        .unwrap();
    let before = m.viewports(s).unwrap();

    m.delete_view_def(sec).unwrap();
    let left: Vec<i64> = m.viewports(s).unwrap().iter().map(|v| v.0).collect();
    assert_eq!(left, vec![vp2, keep]);
    m.assert_integrity();
    m.undo().unwrap();
    assert_eq!(m.viewports(s).unwrap(), before);
    assert_eq!(m.viewport(vs).unwrap().view, ViewRef::View(sec));

    // an empty level is deleted together with its plan on the sheet
    m.delete_level(l2).unwrap();
    let left: Vec<i64> = m.viewports(s).unwrap().iter().map(|v| v.0).collect();
    assert_eq!(left, vec![vs, keep]);
    m.assert_integrity();
    m.undo().unwrap();
    assert_eq!(m.viewports(s).unwrap(), before);
    m.assert_integrity();
}

#[test]
fn deleting_a_sheet_cascades_and_undo_restores() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let b = m.add_sheet(&SheetDef::new("A-102", "Schedules")).unwrap();
    m.add_viewport(&vp(
        a,
        ViewRef::Plan {
            level: l1,
            cut: 1.2,
        },
    ))
    .unwrap();
    let p = m
        .add_schedule_place(&SchedulePlace {
            sheet: a,
            schedule: "doors".into(),
            pos: (20.0, 280.0),
        })
        .unwrap();
    m.move_schedule_place(p, (30.0, 270.0)).unwrap();
    assert_eq!(m.schedule_places(a).unwrap()[0].1.pos, (30.0, 270.0));
    m.set_revisions(
        a,
        &[Revision {
            mark: "A".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    let set = m.add_sheet_set("Issue 1", &[a, b]).unwrap();
    assert!(m.add_sheet_set("Issue 1", &[b]).is_err());
    assert!(m.add_sheet_set("Empty", &[404]).is_err());
    let snap: Vec<i64> = OWNED.iter().map(|t| count(&m, t)).collect();

    m.delete_sheet(a).unwrap();
    assert_eq!(
        m.sheet_sets().unwrap(),
        vec![(set, "Issue 1".into(), vec![b])]
    );
    for t in OWNED.iter().take(3) {
        assert_eq!(count(&m, t), 0, "{t}");
    }
    m.assert_integrity();
    m.undo().unwrap();
    let back: Vec<i64> = OWNED.iter().map(|t| count(&m, t)).collect();
    assert_eq!(back, snap);
    assert_eq!(
        m.sheet_sets().unwrap(),
        vec![(set, "Issue 1".into(), vec![a, b])]
    );

    m.update_sheet_set(set, "Issue 2", &[b]).unwrap();
    assert_eq!(
        m.sheet_sets().unwrap(),
        vec![(set, "Issue 2".into(), vec![b])]
    );
    m.undo().unwrap();
    assert_eq!(
        m.sheet_sets().unwrap(),
        vec![(set, "Issue 1".into(), vec![a, b])]
    );
    m.delete_sheet_set(set).unwrap();
    assert!(m.sheet_sets().unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.sheet_sets().unwrap().len(), 1);
    m.delete_schedule_place(p).unwrap();
    assert!(m.schedule_places(a).unwrap().is_empty());
    m.assert_integrity();
}

#[test]
fn plan_sheets_for_levels_are_one_undo_step() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    m.add_sheet(&SheetDef::new("A-102", "taken")).unwrap();
    let tpl = SheetDef::new("A-101", "Plan");
    let made = m
        .add_plan_sheets(&tpl, &[l1, l2], 100.0, (200.0, 160.0))
        .unwrap();
    assert_eq!(made.len(), 2);
    let a = m.sheet(made[0]).unwrap();
    let b = m.sheet(made[1]).unwrap();
    assert_eq!((a.number.as_str(), a.name.as_str()), ("A-101", "Plan · L1"));
    assert_eq!(b.number, "A-103");
    let va = &m.viewports(made[0]).unwrap()[0].1;
    let vb = &m.viewports(made[1]).unwrap()[0].1;
    assert_eq!(
        (va.center, va.scale, va.title.as_str()),
        ((200.0, 160.0), 100.0, "L1")
    );
    assert_eq!(va.center, vb.center);
    m.undo().unwrap();
    assert_eq!(m.sheets().unwrap().len(), 1);
    assert_eq!(count(&m, "viewport"), 0);
    assert!(m
        .add_plan_sheets(&tpl, &[l1, 999], 100.0, (0.0, 0.0))
        .is_err());
    assert_eq!(m.sheets().unwrap().len(), 1);
}

#[test]
fn integrity_reports_dangling_viewports() {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let s = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let v = m
        .add_viewport(&vp(
            s,
            ViewRef::Plan {
                level: l1,
                cut: 1.2,
            },
        ))
        .unwrap();
    m.sql()
        .execute(
            "UPDATE viewport SET level=NULL, view_def=42 WHERE id=?1",
            [v],
        )
        .unwrap();
    let probs: Vec<String> = m
        .check_integrity()
        .unwrap()
        .into_iter()
        .filter(|i| i.table == "viewport")
        .map(|i| i.problem)
        .collect();
    assert_eq!(probs, vec!["view_def -> missing view_def 42".to_string()]);
    m.sql()
        .execute("UPDATE viewport SET level=?2 WHERE id=?1", [v, l1])
        .unwrap();
    let probs = m.check_integrity().unwrap();
    assert!(probs
        .iter()
        .any(|i| i.problem == "viewport must show exactly one view"));
}

/// Migration: a file of any version below 21 (including the neighbouring versions 18-20) without sheet tables gets them.
#[test]
fn older_files_gain_sheet_tables() {
    for old in [17, 19] {
        let p = std::env::temp_dir().join(format!("ddc_sheets_v{old}_{}.ddc", std::process::id()));
        let p = p.to_str().unwrap().to_string();
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{p}{ext}"));
        }
        {
            let mut m = Model::open(&p).unwrap();
            m.add_level("L1", 0.0).unwrap();
        }
        let raw = rusqlite::Connection::open(&p).unwrap();
        for (t, _) in DDL {
            raw.execute_batch(&format!("DROP TABLE {t};")).unwrap();
        }
        raw.execute("UPDATE meta SET value=?1 WHERE key='schema_version'", [old])
            .unwrap();
        drop(raw);
        let mut m = Model::open(&p).unwrap();
        assert_eq!(m.schema_version().unwrap(), crate::schema::VERSION);
        assert!(crate::schema::VERSION >= 21);
        let s = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        m.add_viewport(&vp(s, ViewRef::Plan { level: 1, cut: 1.2 }))
            .unwrap();
        m.assert_integrity();
        drop(m);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{p}{ext}"));
        }
        let _ = std::fs::remove_file(format!("{p}.bak-v{old}"));
    }
}

/// A sheet with fields, a schedule, a legend, a revision and a viewport with a crop.
fn rich_sheet(m: &mut Model) -> (i64, i64) {
    let l1 = m.add_level("L1", 0.0).unwrap();
    let mut d = SheetDef::new("A-101", "Plan");
    d.paper = "A1".into();
    d.landscape = false;
    d.fields.insert("developer".into(), "Smith".into());
    let s = m.add_sheet(&d).unwrap();
    let mut v = vp(s, ViewRef::Plan { level: l1, cut: 1.5 });
    v.crop = Some([0.0, 1.0, 8.0, 9.0]);
    v.scale = 50.0;
    v.center = (120.0, 90.0);
    let vid = m.add_viewport(&v).unwrap();
    m.add_schedule_place(&SchedulePlace {
        sheet: s,
        schedule: "doors".into(),
        pos: (10.0, 20.0),
    })
    .unwrap();
    let lg = m.add_legend("Legend", 100.0).unwrap();
    m.place_legend(s, lg, (30.0, 40.0)).unwrap();
    let rev = Revision {
        mark: "1".into(),
        ..Default::default()
    };
    m.set_revisions(s, &[rev]).unwrap();
    (s, vid)
}

#[test]
fn a_copy_of_a_generated_sheet_outlives_the_next_run_of_the_set() {
    let mut m = Model::open(":memory:").unwrap();
    let sheet = crate::DsetSheet { key: "plan:1".into(), def: SheetDef::new("A-101", "Plan"), viewports: vec![], schedules: vec![] };
    let plan = crate::DsetPlan { set_name: "Set".into(), sheets: vec![sheet], ..Default::default() };
    let first = m.apply_drawing_set(&plan).unwrap().sheets[0];
    let mut cover = m.sheet(first).unwrap();
    cover.fields.insert(crate::DSET_SCOPE.into(), "basic;".into());
    m.update_sheet(first, &cover).unwrap();
    let copy = m.duplicate_sheet(first, true, "copy").unwrap();
    let again = m.apply_drawing_set(&plan).unwrap();
    assert_eq!((again.sheets, again.removed), (vec![first], 0));
    let kept = m.sheet(copy).unwrap();
    assert_eq!((kept.name.as_str(), kept.fields.contains_key(crate::DSET_SCOPE)), ("Plan copy", false));
    m.assert_integrity();
}

#[test]
fn duplicate_copies_fields_and_schedules() {
    let mut m = Model::open(":memory:").unwrap();
    let (s, _) = rich_sheet(&mut m);
    let c = m.duplicate_sheet(s, false, "copy").unwrap();
    let (a, b) = (m.sheet(s).unwrap(), m.sheet(c).unwrap());
    assert_eq!((&a.paper, a.landscape, &a.fields), (&b.paper, b.landscape, &b.fields));
    assert_eq!(b.name, "Plan copy");
    let p = m.schedule_places(c).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].1.schedule.as_str(), p[0].1.pos), ("doors", (10.0, 20.0)));
    let n: i64 = m
        .sql()
        .query_row(
            "SELECT count(*) FROM anno_legend_place WHERE sheet=?1 AND x=30 AND y=40",
            [c],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(count(&m, "anno_legend_place"), 2);
    m.assert_integrity();
}

#[test]
fn duplicate_with_views_copies_viewports() {
    let mut m = Model::open(":memory:").unwrap();
    let (s, _) = rich_sheet(&mut m);
    let c = m.duplicate_sheet(s, true, "copy").unwrap();
    let (a, b) = (m.viewports(s).unwrap(), m.viewports(c).unwrap());
    assert_eq!(b.len(), 1);
    assert_ne!(a[0].0, b[0].0);
    let mut want = a[0].1.clone();
    want.sheet = c;
    assert_eq!(b[0].1, want);
    assert_eq!(b[0].1.crop, Some([0.0, 1.0, 8.0, 9.0]));
    assert_eq!(m.viewports(s).unwrap(), a);
    m.assert_integrity();
}

#[test]
fn duplicate_title_only_has_no_viewports() {
    let mut m = Model::open(":memory:").unwrap();
    let (s, _) = rich_sheet(&mut m);
    let c = m.duplicate_sheet(s, false, "copy").unwrap();
    assert!(m.viewports(c).unwrap().is_empty());
    assert_eq!(m.viewports(s).unwrap().len(), 1);
}

#[test]
fn duplicate_number_is_next_free() {
    let mut m = Model::open(":memory:").unwrap();
    let (s, _) = rich_sheet(&mut m);
    m.add_sheet(&SheetDef::new("A-102", "x")).unwrap();
    let c = m.duplicate_sheet(s, false, "copy").unwrap();
    assert_eq!(m.sheet(c).unwrap().number, "A-103");
    let d = m.duplicate_sheet(s, false, "copy").unwrap();
    assert_eq!(m.sheet(d).unwrap().number, "A-104");
    assert_eq!(m.sheet(d).unwrap().name, "Plan copy 2");
    assert!(m.duplicate_sheet(9999, false, "copy").is_err());
}

#[test]
fn duplicate_one_undo_restores_all() {
    let mut m = Model::open(":memory:").unwrap();
    let (s, _) = rich_sheet(&mut m);
    let before = (
        count(&m, "sheet"),
        count(&m, "viewport"),
        count(&m, "sheet_schedule"),
        count(&m, "anno_legend_place"),
        count(&m, "sheet_rev"),
    );
    let c = m.duplicate_sheet(s, true, "copy").unwrap();
    assert_eq!(count(&m, "viewport"), 2);
    m.undo().unwrap();
    assert!(m.sheet(c).is_err());
    let after = (
        count(&m, "sheet"),
        count(&m, "viewport"),
        count(&m, "sheet_schedule"),
        count(&m, "anno_legend_place"),
        count(&m, "sheet_rev"),
    );
    assert_eq!(before, after);
    m.assert_integrity();
}

#[test]
fn revisions_not_copied() {
    let mut m = Model::open(":memory:").unwrap();
    let (s, _) = rich_sheet(&mut m);
    let c = m.duplicate_sheet(s, true, "copy").unwrap();
    assert!(m.revisions(c).unwrap().is_empty());
    assert_eq!(m.revisions(s).unwrap().len(), 1);
}

#[test]
fn numbers_by_a_pattern_and_what_the_check_finds() {
    let p = NumberPattern { text: "OFF-##-A".into(), first: 5, step: 5 };
    assert_eq!((p.number(0), p.number(19)), (Some("OFF-05-A".into()), Some("OFF-100-A".into())));
    for bad in ["A", "A-#-#", "", "##########"] {
        assert!(!NumberPattern { text: bad.into(), ..p.clone() }.text_ok(), "{bad}");
    }
    let list = |n: &[&str]| -> Vec<(i64, SheetDef)> { n.iter().map(|n| (0, SheetDef::new(n, n))).collect() };
    let gap = |from: &str, to: &str, missing| NumberIssue::Gap { from: from.into(), to: to.into(), missing };
    // the next hundred is a series of its own
    assert_eq!(number_issues(&list(&["A-101", "A-102", "A-105", "A-201"]), None), [gap("A-102", "A-105", 2)]);
    let twice = NumberIssue::Twice { number: "a-101 ".into(), a: "A-101".into(), b: "a-101 ".into() };
    assert_eq!(number_issues(&list(&["A-101", "a-101 "]), None), [twice]);
    // so it is with a pattern, while a hole across the hundred is still found
    let a = NumberPattern { text: "A-###".into(), first: 101, step: 1 };
    assert_eq!(number_issues(&list(&["A-101", "A-102", "A-201"]), Some(&a)), []);
    assert_eq!(number_issues(&list(&["A-198", "A-201"]), Some(&a)), [gap("A-198", "A-201", 2)]);
    let found = number_issues(&list(&["OFF-05-A", "OFF-20-A", "X"]), Some(&p));
    assert_eq!(found, [NumberIssue::Off { number: "X".into() }, gap("OFF-05-A", "OFF-20-A", 2)]);
}

#[test]
fn numbering_by_a_pattern_is_one_undo_step_and_a_clash_changes_nothing() {
    let mut m = Model::open(":memory:").unwrap();
    let ids: Vec<i64> = ["1", "2", "S-02"].iter().map(|n| m.add_sheet(&SheetDef::new(n, "x")).unwrap()).collect();
    let numbers = |m: &Model| -> Vec<String> { m.sheets().unwrap().into_iter().map(|s| s.1.number).collect() };
    let p = NumberPattern { text: "S-##".into(), first: 1, step: 1 };
    assert!(m.number_sheets_by(&ids[..2], &p).is_err());
    assert_eq!((numbers(&m), m.sheet_number_pattern().unwrap()), (vec!["1".into(), "2".into(), "S-02".into()], None));
    m.number_sheets_by(&ids, &p).unwrap();
    assert_eq!(numbers(&m), ["S-01", "S-02", "S-03"]);
    assert_eq!(m.sheet_number_pattern().unwrap(), Some(p));
    m.undo().unwrap();
    assert_eq!((numbers(&m), m.sheet_number_pattern().unwrap()), (vec!["1".into(), "2".into(), "S-02".into()], None));
}

#[test]
fn a_drawing_set_run_again_steps_past_the_numbers_of_other_sheets() {
    let mut m = Model::open(":memory:").unwrap();
    let sheet = |key: &str, number: &str| DsetSheet { key: key.into(), def: SheetDef::new(number, key), viewports: vec![], schedules: vec![] };
    let mut p = DsetPlan { set_name: "Set".into(), sheets: vec![sheet("cover", "A-1"), sheet("plan:1", "A-2")], ..DsetPlan::default() };
    let ids = m.apply_drawing_set(&p).unwrap().sheets;
    let copy = m.duplicate_sheet(ids[1], true, "copy").unwrap();
    assert_eq!(m.sheet(copy).unwrap().number, "A-3");
    p.sheets = vec![sheet("cover", "A-1"), sheet("plan:1", "A-2"), sheet("plan:2", "A-3"), sheet("sections:1", "A-4")];
    let ids = m.apply_drawing_set(&p).unwrap().sheets;
    let numbers: Vec<String> = ids.iter().map(|&id| m.sheet(id).unwrap().number).collect();
    assert_eq!(numbers, ["A-1", "A-2", "A-5", "A-4"]);
    assert_eq!(m.sheet(copy).unwrap().number, "A-3");
}

#[test]
fn a_drawing_set_run_again_keeps_what_was_placed_by_hand() {
    let mut m = Model::open(":memory:").unwrap();
    let shown = DsetViewport { view: DsetRef::Def(0), scale: 100.0, center: (180.0, 150.0), crop: None, title: "1-1".into() };
    let sheet = DsetSheet { key: "sections:1".into(), def: SheetDef::new("A-1", "S"), viewports: vec![shown], schedules: vec![] };
    let p = DsetPlan { set_name: "Set".into(), views: vec![section()], sheets: vec![sheet], ..DsetPlan::default() };
    let first = m.apply_drawing_set(&p).unwrap();
    let (id, view) = (first.sheets[0], first.views[0]);
    let (run, mut moved) = m.viewports(id).unwrap().remove(0);
    moved.center = (90.0, 80.0);
    m.update_viewport(run, &moved).unwrap();
    let own = m.add_viewport(&ViewportDef { center: (300.0, 60.0), ..moved.clone() }).unwrap();
    let mut line = section();
    line.a.0 += 1.0;
    line.b.0 += 1.0;
    m.update_view_def(view, &line).unwrap();
    // the planner hands a line moved by hand back as it is
    let p = DsetPlan { views: vec![line.clone()], ..p };
    for _ in 0..2 {
        let again = m.apply_drawing_set(&p).unwrap();
        assert_eq!(again.kept, 3);
        let on: Vec<(i64, (f64, f64))> = m.viewports(id).unwrap().into_iter().map(|v| (v.0, v.1.center)).collect();
        assert_eq!(on, [(run, (90.0, 80.0)), (own, (300.0, 60.0))]);
        assert_eq!(m.view_def(view).unwrap(), line);
    }
}

#[test]
fn a_reference_names_the_sheet_of_the_set_not_a_copy_or_a_hand_sheet() {
    let mut m = Model::open(":memory:").unwrap();
    let view = ViewRef::View(m.add_view_def(&section()).unwrap());
    let on = |m: &mut Model, number: &str, field: Option<&str>| {
        let mut s = SheetDef::new(number, "S");
        if let Some(f) = field {
            s.fields.insert(f.into(), "sections:1".into());
        }
        let id = m.add_sheet(&s).unwrap();
        m.add_viewport(&vp(id, view)).unwrap();
        id
    };
    on(&mut m, "H-1", None);
    let set = on(&mut m, "A-1", Some(DSET_FIELD));
    let copy = m.duplicate_sheet(set, true, "copy").unwrap();
    m.move_sheet(copy, -2).unwrap();
    let numbers: Vec<String> = m.view_placements().unwrap().into_iter().map(|p| p.sheet_number).collect();
    let copied = m.sheet(copy).unwrap().number;
    assert_eq!(numbers, ["A-1".to_string(), "H-1".into(), copied]);
}

#[test]
fn a_table_moved_by_hand_stays_when_the_set_is_run_again() {
    let mut m = Model::open(":memory:").unwrap();
    let table = |key: &str, x: f64| DsetSchedule { key: key.into(), pos: (x, 250.0), max_h: 0.0 };
    let sheet = |doors: &str, x: f64| DsetSheet { key: "schedules:1".into(), def: SheetDef::new("A-1", "S"), viewports: vec![], schedules: vec![table(doors, x), table("walls", 200.0)] };
    let mut p = DsetPlan { set_name: "Set".into(), sheets: vec![sheet("doors@0-5", 20.0)], ..DsetPlan::default() };
    let id = m.apply_drawing_set(&p).unwrap().sheets[0];
    let doors = m.schedule_places(id).unwrap()[0].0;
    m.move_schedule_place(doors, (50.0, 90.0)).unwrap();
    let own = SchedulePlace { sheet: id, schedule: "rooms".into(), pos: (300.0, 90.0) };
    m.add_schedule_place(&own).unwrap();
    // more doors and another planned place
    p.sheets = vec![sheet("doors@0-9", 25.0)];
    for _ in 0..2 {
        assert_eq!(m.apply_drawing_set(&p).unwrap().kept, 2);
        let mut on: Vec<(String, (f64, f64))> = m.schedule_places(id).unwrap().into_iter().map(|s| (s.1.schedule.split('@').next().unwrap_or("").to_string(), s.1.pos)).collect();
        on.sort_by(|a, b| a.0.cmp(&b.0));
        let want = [("doors~all", (50.0, 90.0)), ("rooms", (300.0, 90.0)), ("walls", (200.0, 250.0))];
        assert_eq!(on, want.map(|w| (w.0.to_string(), w.1)));
    }
}

#[test]
fn each_part_of_a_split_table_keeps_the_place_given_by_hand() {
    let mut m = Model::open(":memory:").unwrap();
    let part = |key: &str, x: f64| DsetSchedule { key: key.into(), pos: (x, 250.0), max_h: 0.0 };
    let sheet = SheetDef::new("A-1", "S");
    let schedules = vec![part("doors@0-24", 20.0), part("doors@24-48", 200.0)];
    let p = DsetPlan { set_name: "Set".into(), sheets: vec![DsetSheet { key: "schedules:1".into(), def: sheet, viewports: vec![], schedules }], ..DsetPlan::default() };
    let id = m.apply_drawing_set(&p).unwrap().sheets[0];
    let second = m.schedule_places(id).unwrap()[1].0;
    m.move_schedule_place(second, (300.0, 90.0)).unwrap();
    for _ in 0..2 {
        assert_eq!(m.apply_drawing_set(&p).unwrap().kept, 1);
        let mut on: Vec<(f64, f64)> = m.schedule_places(id).unwrap().iter().map(|s| s.1.pos).collect();
        on.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(on, [(20.0, 250.0), (300.0, 90.0)]);
    }
}

#[test]
fn a_scale_and_a_crop_given_by_hand_stay_when_the_set_is_run_again() {
    let mut m = Model::open(":memory:").unwrap();
    let shown = DsetViewport { view: DsetRef::Def(0), scale: 100.0, center: (180.0, 150.0), crop: None, title: "1-1".into() };
    let sheet = DsetSheet { key: "sections:1".into(), def: SheetDef::new("A-1", "S"), viewports: vec![shown], schedules: vec![] };
    let p = DsetPlan { set_name: "Set".into(), views: vec![section()], sheets: vec![sheet], ..DsetPlan::default() };
    let id = m.apply_drawing_set(&p).unwrap().sheets[0];
    let (vid, mut own) = m.viewports(id).unwrap().remove(0);
    (own.scale, own.crop) = (50.0, Some([0.0, 0.0, 4.0, 3.0]));
    m.update_viewport(vid, &own).unwrap();
    for _ in 0..2 {
        assert_eq!(m.apply_drawing_set(&p).unwrap().kept, 1);
        assert_eq!(m.viewports(id).unwrap(), [(vid, own.clone())]);
    }
}
