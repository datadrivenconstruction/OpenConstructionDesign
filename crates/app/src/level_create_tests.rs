// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every creation path puts new elements on the active level, not on the first one.
//! A model of three levels with the middle one active; each path draws one element and every
//! row it adds must sit on that level.

use super::*;
use crate::edit3d::create as c3;
use crate::edit3d::plane::WorkPlane;
use crate::tools::{arm, Kind};
use crate::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_render::glam::Vec3;
use ddc_ui::i18n::Lang;
use serde_json::json;
use std::collections::BTreeSet;

type Rows = BTreeSet<(&'static str, i64, i64)>;

/// (table, id, level of the row) of every element table.
fn rows(ed: &Editor) -> Rows {
    let sql = |t: &'static str, q: &str| -> Vec<(&'static str, i64, i64)> {
        let mut st = ed.model.sql().prepare(q).unwrap();
        st.query_map([], |r| Ok((t, r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let mut out = Rows::new();
    for t in [
        "solid", "wall", "slab", "col", "beam", "room", "stair", "mep_run", "comp", "roof",
        "ceiling", "shaft", "railing",
    ] {
        out.extend(sql(t, &format!("SELECT id, level FROM {t}")));
    }
    out.extend(sql(
        "opening",
        "SELECT o.id, w.level FROM opening o JOIN wall w ON w.id=o.wall",
    ));
    out.extend(sql("mass", "SELECT id, level FROM mass"));
    out
}

struct Case {
    name: &'static str,
    table: &'static str,
    /// Prepares the model, then returns the rows to compare against.
    run: fn(&mut Editor, i64) -> Rows,
}

fn box_walls(ed: &mut Editor) {
    ed.commit_walls(vec![
        (v2(0.0, 0.0), v2(6.0, 0.0)),
        (v2(6.0, 0.0), v2(6.0, 4.0)),
        (v2(6.0, 4.0), v2(0.0, 4.0)),
        (v2(0.0, 4.0), v2(0.0, 0.0)),
    ]);
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    ed.handle(Event::Move(v2(x, y)));
    ed.handle(Event::Click(v2(x, y)));
}

fn the_wall(ed: &Editor) -> i64 {
    ed.model
        .sql()
        .query_row("SELECT min(id) FROM wall WHERE level=?1", [ed.level], |r| {
            r.get(0)
        })
        .unwrap()
}

/// The same drawn on the 3D work plane of the active level.
fn d3(ed: &mut Editor, kind: c3::Kind, pts: &[(f32, f32)], close: bool) {
    let ctx = c3::Ctx::of(ed);
    let wp = WorkPlane::level(ed.level, 0.0);
    let mut cr = c3::Create::new(kind);
    let mut done = None;
    for &(x, y) in pts {
        if let c3::Step::Done(n) = cr.click(&ctx, &wp, Vec3::new(x, y, 0.0)).unwrap() {
            done = Some(n);
        }
    }
    if close {
        if let c3::Step::Done(n) = cr.finish(&ctx, &wp).unwrap() {
            done = Some(n);
        }
    }
    c3::commit(ed, done.expect("the tool finished an element")).unwrap();
}

/// A tool call of the agent, applied as the plan card's Apply does.
fn ai(ed: &mut Editor, tag: &str, call: &str, args: serde_json::Value) {
    let mut run = crate::ai::session::pure_exec::PureRun::of_editor(ed, tag);
    let mut args = args;
    args["title"] = json!("k31");
    let o = run.call(call, &args);
    assert!(!o.is_error, "{tag}: {}", o.text);
    crate::ai::exec::apply(ed, &run.compiled()).unwrap();
}

fn member(ed: &mut Editor) {
    ed.model
        .add_member_type(
            "CHS 88.9x5",
            &ddc_geom::member::Shape::Pipe {
                d: 0.0889,
                t: 0.005,
            },
            "S355",
        )
        .unwrap();
    ed.reload().unwrap();
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "plan wall",
            table: "wall",
            run: |ed, _| {
                let r = rows(ed);
                ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
                r
            },
        },
        Case {
            name: "plan door",
            table: "opening",
            run: |ed, _| {
                ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0))]);
                ed.start_opening(crate::opening_tool::OpeningType::door());
                let r = rows(ed);
                click(ed, 3.0, 0.0);
                r
            },
        },
        Case {
            name: "plan slab",
            table: "slab",
            run: |ed, _| {
                let r = rows(ed);
                arm(ed, Kind::Floor, Lang::En);
                for (x, y) in [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)] {
                    click(ed, x, y);
                }
                ed.handle(Event::Key(Key::Enter));
                r
            },
        },
        Case {
            name: "plan column",
            table: "col",
            run: |ed, _| {
                let r = rows(ed);
                arm(ed, Kind::Column, Lang::En);
                click(ed, 2.0, 3.0);
                r
            },
        },
        Case {
            name: "plan beam",
            table: "beam",
            run: |ed, _| {
                let r = rows(ed);
                arm(ed, Kind::Beam, Lang::En);
                click(ed, 0.0, 0.0);
                click(ed, 4.0, 0.0);
                r
            },
        },
        Case {
            name: "plan room",
            table: "room",
            run: |ed, _| {
                box_walls(ed);
                let r = rows(ed);
                arm(ed, Kind::Room, Lang::En);
                click(ed, 3.0, 2.0);
                r
            },
        },
        Case {
            name: "plan stair",
            table: "stair",
            run: |ed, _| {
                let r = rows(ed);
                arm(ed, Kind::Stair, Lang::En);
                click(ed, 0.0, 0.0);
                click(ed, 0.0, 5.0);
                r
            },
        },
        Case {
            name: "plan mep run",
            table: "mep_run",
            run: |ed, _| {
                let r = rows(ed);
                arm(ed, Kind::Duct, Lang::En);
                click(ed, 0.0, 0.0);
                click(ed, 8.0, 0.0);
                ed.handle(Event::Key(Key::Enter));
                r
            },
        },
        Case {
            name: "3d wall",
            table: "wall",
            run: |ed, _| {
                let r = rows(ed);
                d3(ed, c3::Kind::Wall, &[(0.0, 0.0), (5.0, 0.0)], false);
                r
            },
        },
        Case {
            name: "3d slab",
            table: "slab",
            run: |ed, _| {
                let r = rows(ed);
                d3(
                    ed,
                    c3::Kind::Floor,
                    &[(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)],
                    true,
                );
                r
            },
        },
        Case {
            name: "3d column",
            table: "col",
            run: |ed, _| {
                let r = rows(ed);
                d3(ed, c3::Kind::Column, &[(2.0, 2.0)], false);
                r
            },
        },
        Case {
            name: "3d beam",
            table: "beam",
            run: |ed, _| {
                let r = rows(ed);
                d3(ed, c3::Kind::Beam, &[(0.0, 0.0), (4.0, 0.0)], false);
                r
            },
        },
        Case {
            name: "paste",
            table: "wall",
            run: |ed, l2| {
                let first = ed.levels()[0].0;
                ed.set_level(first);
                ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
                let w = the_wall(ed);
                let clip = Arc::new(ed.model.clip_copy(&[("wall", w)]).unwrap());
                ed.set_level(l2);
                let r = rows(ed);
                with(|s| s.armed = Some(Armed::Paste(clip)));
                super::click(ed, v2(0.0, 6.0));
                r
            },
        },
        Case {
            name: "ai wall",
            table: "wall",
            run: |ed, _| {
                let r = rows(ed);
                ai(
                    ed,
                    "k31_wall",
                    "create_elements",
                    json!({"cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]}),
                );
                r
            },
        },
        Case {
            name: "ai slab",
            table: "slab",
            run: |ed, _| {
                let r = rows(ed);
                ai(
                    ed,
                    "k31_slab",
                    "create_elements",
                    json!({"cat": "floor", "items": [{"outer": [[0, 0], [5, 0], [5, 4], [0, 4]]}]}),
                );
                r
            },
        },
        Case {
            name: "ai column",
            table: "col",
            run: |ed, _| {
                member(ed);
                let r = rows(ed);
                ai(
                    ed,
                    "k31_col",
                    "create_elements",
                    json!({"cat": "column", "items": [{"at": [1, 1]}]}),
                );
                r
            },
        },
        Case {
            name: "ai beam",
            table: "beam",
            run: |ed, _| {
                member(ed);
                let r = rows(ed);
                ai(
                    ed,
                    "k31_beam",
                    "create_elements",
                    json!({"cat": "beam", "items": [{"a": [0, 0, 3], "b": [4, 0, 3]}]}),
                );
                r
            },
        },
        Case {
            name: "ai room",
            table: "room",
            run: |ed, _| {
                box_walls(ed);
                let r = rows(ed);
                ai(
                    ed,
                    "k31_room",
                    "create_elements",
                    json!({"cat": "room", "items": [{"point": [3, 2]}]}),
                );
                r
            },
        },
        Case {
            name: "ai door",
            table: "opening",
            run: |ed, _| {
                ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0))]);
                let w = the_wall(ed);
                let r = rows(ed);
                ai(
                    ed,
                    "k31_door",
                    "create_elements",
                    json!({"cat": "door", "items": [{"wall": format!("wall:{w}"), "along": 2.0}]}),
                );
                r
            },
        },
        Case {
            name: "ai stair",
            table: "stair",
            run: |ed, _| {
                let l3 = ed.levels().last().unwrap().0;
                let r = rows(ed);
                ai(
                    ed,
                    "k31_stair",
                    "create_elements",
                    json!({"cat": "stair", "items": [{"origin": [0, 0], "top_level": l3}]}),
                );
                r
            },
        },
        Case {
            name: "ai mep run",
            table: "mep_run",
            run: |ed, _| {
                let sys = ed
                    .model
                    .add_mep_system("SA", ddc_model::SystemKind::SupplyAir)
                    .unwrap();
                ed.reload().unwrap();
                let r = rows(ed);
                ai(
                    ed,
                    "k31_mep",
                    "create_elements",
                    json!({"cat": "mep", "items": [
                {"system": format!("mep_system:{sys}"), "domain": "duct", "width": 0.4, "height": 0.3, "points": [[0, 0, 2.5], [4, 0, 2.5]]}]}),
                );
                r
            },
        },
        Case {
            name: "ai script",
            table: "solid",
            run: |ed, _| {
                let r = rows(ed);
                ai(
                    ed,
                    "k31_script",
                    "run_script",
                    json!({"title": "post",
                "script": "part('x', extrude(profile.rect(0.3, 0.3), vec3(0, 0, 0), vec3(0, 0, 3)))"}),
                );
                r
            },
        },
    ]
}

#[test]
fn every_creation_path_builds_on_the_active_level() {
    let mut bad = vec![];
    for case in cases() {
        let mut ed = Editor::new_in_memory().unwrap();
        let l1 = ed.level;
        let l2 = ed.add_level("L2", 3.0).unwrap();
        ed.add_level("L3", 6.0).unwrap();
        ed.set_level(l2);
        assert!(
            l1 != l2 && ed.level == l2 && (ed.elevation - 3.0).abs() < 1e-9,
            "{}",
            case.name
        );
        let before = (case.run)(&mut ed, l2);
        let new: Vec<_> = rows(&ed).difference(&before).copied().collect();
        if !new.iter().any(|r| r.0 == case.table) {
            bad.push(format!(
                "{}: no {} row was created: {new:?}",
                case.name, case.table
            ));
        }
        for (t, id, lv) in new.iter().filter(|r| r.2 != l2) {
            bad.push(format!(
                "{}: {t}:{id} went to level {lv}, the active one is {l2}",
                case.name
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{}",
        bad.join(
            "
"
        )
    );
}
