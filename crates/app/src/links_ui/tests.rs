// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::modify_tools::tests::walls;
use ddc_geom::v2;

/// A link model from the editor: 200 masonry walls 3 m high on level 0.
fn link_model(segs: &[((f64, f64), (f64, f64))]) -> load::LinkData {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, segs);
    let m = std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap());
    load::build(m).unwrap()
}

#[test]
fn build_elements_plan_and_snaps() {
    let d = link_model(&[((0.0, 0.0), (5.0, 0.0)), ((5.0, 0.0), (5.0, 4.0))]);
    assert_eq!(d.elems.iter().filter(|e| e.kind == "wall").count(), 2);
    assert_eq!(d.walls.len(), 2);
    assert!((d.walls[0].half - 0.1).abs() < 1e-9 && (d.walls[0].z1 - 3.0).abs() < 1e-9);
    let xf = Transform {
        dx: 10.0,
        dy: 20.0,
        ..Default::default()
    };
    let lines = derive::plan_lines(&d.elems, &xf, PLAN_CUT);
    assert!(!lines.is_empty());
    assert!(lines
        .iter()
        .flat_map(|l| [l.0, l.1])
        .all(|p| (9.7..=15.3).contains(&p.x) && (19.7..=24.3).contains(&p.y)));
    // above the walls there are neither lines nor axes for snapping
    assert!(derive::plan_lines(&d.elems, &xf, 3.5).is_empty());
    let snaps = derive::snap_walls(&d.walls, &lines, &xf, PLAN_CUT);
    assert!(snaps.len() >= 2);
    assert!((snaps[0].a.x - 10.0).abs() < 1e-9 && (snaps[0].a.y - 20.0).abs() < 1e-9);
    assert!((snaps[0].b.x - 15.0).abs() < 1e-9);
    assert!(derive::snap_walls(&d.walls, &[], &xf, 3.5).is_empty());
    // a raised link: the host cut plane is below its walls
    let up = Transform { dz: 2.0, ..xf };
    assert!(derive::plan_lines(&d.elems, &up, PLAN_CUT).is_empty());
}

#[test]
fn link_groups_are_grey_and_unselectable() {
    let d = link_model(&[((0.0, 0.0), (5.0, 0.0))]);
    let xf = Transform {
        dz: 1.0,
        ..Default::default()
    };
    let gs = source::place(&d.source, 1, &xf, crate::scene_origin::SceneOrigin::level(3.0));
    assert_eq!(gs.len(), 1);
    assert!(gs.iter().all(|g| g.own
        && g.proto.element == LINK_ELEMENT
        && g.proto.tag == LINK_TAG
        && g.inst.iter().all(|i| i.element == LINK_ELEMENT)));
    let zs: Vec<f32> = gs
        .iter()
        .flat_map(|g| {
            g.inst
                .iter()
                .flat_map(|i| {
                    g.proto
                        .positions
                        .iter()
                        .map(|p| i.m.transform_point3((*p).into()).z)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let (lo, hi) = zs
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &z| (a.min(z), b.max(z)));
    // link world 0..3 to host 1..4, from elevation 3: -2..1
    assert!(
        (lo + 2.0).abs() < 1e-4 && (hi - 1.0).abs() < 1e-4,
        "{lo} {hi}"
    );
    let ed = Editor::new_in_memory().unwrap();
    assert_eq!(ed.sel_of_element(LINK_ELEMENT), None);
}

#[test]
fn clash_host_wall_with_crossing_link_wall() {
    let mut ed = Editor::new_in_memory().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (5.0, 0.0))]);
    let host_wall = ed.walls[0].id;
    let d = link_model(&[((2.5, -2.0), (2.5, 2.0))]);
    let level = ed.level;
    let m = std::mem::replace(&mut ed.model, Model::open(":memory:").unwrap());
    let (items, host) = clash::host_bodies(m).unwrap();
    assert_eq!(items, vec![(Sel::Wall(host_wall), level)]);
    let rows = clash::run(&items, &host, &d.elems, &Transform::default()).rows;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].sel, rows[0].kind), (Sel::Wall(host_wall), "wall"));
    assert!(rows[0].min[0] < 2.5 && rows[0].max[0] > 2.5);
    let far = Transform {
        dx: 100.0,
        ..Default::default()
    };
    assert!(clash::run(&items, &host, &d.elems, &far).rows.is_empty());
    // a 90 degree rotation lays the link wall along the host wall: an overlap, also a clash
    let along = Transform {
        dx: 2.5,
        dy: -2.5,
        rot: std::f64::consts::FRAC_PI_2,
        ..Default::default()
    };
    let p = along.apply([2.5, 2.0, 0.0]);
    assert!((p[0] - 0.5).abs() < 1e-9 && (p[1] - 0.0).abs() < 1e-9);
    assert_eq!(clash::run(&items, &host, &d.elems, &along).rows.len(), 1);
}

#[test]
fn links_follow_model_undo_and_snaps_append() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    walls(&mut a.ed, &[((0.0, 0.0), (5.0, 0.0))]);
    let ctx = egui::Context::default();
    apply(
        &mut State::default(),
        &mut a,
        Act::Add("missing/site.ifc".into()),
    );
    let mut st = std::mem::take(&mut a.links);
    sync(&mut st, &mut a, &ctx);
    assert_eq!(st.list.len(), 1);
    assert_eq!(st.list[0].name, "site");
    // the load starts in the background (no file: the error arrives in poll, the UI does not wait)
    let id = st.list[0].id;
    assert!(st.jobs.contains_key(&id) || st.errors.contains_key(&id));
    // link data without a file: a hand-placed wall
    st.jobs.clear();
    st.loaded
        .insert(id, Loaded::new(link_model(&[((0.0, 3.0), (5.0, 3.0))])));
    sync(&mut st, &mut a, &ctx);
    let n = a.ed.walls.len();
    assert_eq!(a.ed.tool.walls.len(), n, "host snaps untouched");
    assert!(
        !a.ed.tool.link_walls.is_empty(),
        "link snaps in their own list"
    );
    assert!((a.ed.tool.link_walls[0].a.y - 3.0).abs() < 1e-9);
    // an editor reload does not overwrite link snaps
    a.ed.reload().unwrap();
    assert!(!a.ed.tool.link_walls.is_empty());
    a.links = st;
    let sc = attach(&a.links, &a.ed, ddc_render::Scene::new(vec![]), &Default::default());
    assert!(sc.meshes.is_empty(), "no link geometry in host meshes");
    assert!(sc.instanced.iter().any(|g| g.proto.element == LINK_ELEMENT));
    // hiding is one operation; undo restores visibility
    let mut st = std::mem::take(&mut a.links);
    apply(
        &mut st,
        &mut a,
        Act::Update(id, Transform::default(), false),
    );
    a.links = st;
    assert!(groups(&a.links, &a.ed, &Default::default()).is_empty());
    a.ed.undo();
    assert!(a.ed.model.link(id).unwrap().unwrap().visible);
    // undoing an add removes the link and its data
    a.ed.undo();
    let mut st = std::mem::take(&mut a.links);
    sync(&mut st, &mut a, &ctx);
    assert!(st.list.is_empty() && st.loaded.is_empty());
    assert!(a.ed.tool.link_walls.is_empty());
}

#[test]
fn reload_all_runs_at_most_cores_minus_one_loads_at_once() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    let dir = std::env::temp_dir().join(format!("ddc-links-queue-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut st = std::mem::take(&mut a.links);
    for i in 0..5 {
        // the files exist, so the loads stay running for a moment instead of failing at once
        let p = dir.join(format!("l{i}.ifc"));
        std::fs::write(&p, b"ISO-10303-21;").unwrap();
        apply(&mut st, &mut a, Act::Add(p.to_string_lossy().into_owned()));
    }
    sync(&mut st, &mut a, &ctx);
    assert_eq!(st.list.len(), 5);
    assert!(st.jobs.len() <= max_loads() && max_loads() >= 1);
    let (d, n) = st.progress().expect("loads pending");
    assert!(d <= n && n <= 5);
    assert_eq!(
        st.jobs.len() + st.queue.len() + st.loaded.len() + st.errors.len(),
        5
    );
    a.links = st;
}

fn far_wall_app(other_level: bool) -> (EditorApp, Sel, i64) {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let home = a.ed.level;
    walls(&mut a.ed, &[((0.0, 0.0), (5.0, 0.0))]);
    let mut level = home;
    if other_level {
        level = a.ed.model.add_level("L2", 3.0).unwrap();
        a.ed.set_level(level);
    }
    walls(&mut a.ed, &[((100.0, 40.0), (120.0, 40.0))]);
    let id = a.ed.walls.last().unwrap().id;
    a.ed.set_level(home);
    (a, Sel::Wall(id), level)
}

#[test]
fn clash_row_on_current_level_frames_the_element() {
    let (mut a, sel, level) = far_wall_app(false);
    a.view3d = false;
    a.plan.center = v2(0.0, 0.0);
    apply(&mut State::default(), &mut a, Act::Select(sel, level));
    assert_eq!(a.ed.selection, vec![sel]);
    assert!((a.plan.center.x - 110.0).abs() < 1.0 && (a.plan.center.y - 40.0).abs() < 1.0);
}

const RU: Loc = Loc { ru: true, mark: DecimalMark::Comma };
const EN: Loc = Loc { ru: false, mark: DecimalMark::Point };

fn buf(a: &str, b: &str, c: &str, d: &str) -> [String; 4] {
    [a, b, c, d].map(String::from)
}

#[test]
fn offsets_round_trip_in_both_marks_and_units() {
    let xf = Transform { dx: 1.5, dy: -2.25, dz: 3.81, rot: 0.5 };
    for units in [Units::Metric, Units::Imperial] {
        for loc in [RU, EN] {
            let back = parse_fields(&fields(&xf, units, loc), units, loc).expect("own text reads back");
            assert!((back.dx - xf.dx).abs() < 2e-3 && (back.dy - xf.dy).abs() < 2e-3, "{units:?}");
            assert!((back.dz - xf.dz).abs() < 2e-3, "{units:?}");
            assert!((back.rot - xf.rot).abs() < 1e-3, "{units:?}");
        }
    }
    // feet and inches survive exactly: 12 ft 6 in
    let ft = Transform { dz: 3.81, ..Default::default() };
    let back = parse_fields(&fields(&ft, Units::Imperial, RU), Units::Imperial, RU).unwrap();
    assert!((back.dz - 3.81).abs() < 1e-6);
}

#[test]
fn ru_reads_comma_and_en_refuses_it() {
    let ok = parse_fields(&buf("1,5 m", "0", "0", "30,5"), Units::Metric, RU).unwrap();
    assert!((ok.dx - 1.5).abs() < 1e-9 && (ok.rot - 30.5f64.to_radians()).abs() < 1e-9);
    assert!(parse_fields(&buf("1,5", "0", "0", "0"), Units::Metric, EN).is_none());
    assert!(parse_fields(&buf("1.5 m", "0", "0", "30,5"), Units::Metric, EN).is_none());
    assert!(parse_fields(&buf("1.5 m", "0", "0", "30.5"), Units::Metric, EN).is_some());
}

#[test]
fn refused_text_writes_nothing_and_apply_is_one_undo() {
    assert!(parse_fields(&buf("abc", "0", "0", "0"), Units::Metric, RU).is_none());
    assert!(parse_fields(&buf("1", "0", "0", "x"), Units::Metric, RU).is_none());
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    apply(&mut State::default(), &mut a, Act::Add("missing/site.ifc".into()));
    let id = a.ed.model.links().unwrap()[0].id;
    let xf = parse_fields(&buf("1,5 m", "2 m", "0", "90"), Units::Metric, RU).unwrap();
    apply(&mut State::default(), &mut a, Act::Update(id, xf, true));
    assert_eq!(a.ed.model.link(id).unwrap().unwrap().xf, xf);
    a.ed.undo();
    assert_eq!(a.ed.model.link(id).unwrap().unwrap().xf, Transform::default());
}

#[test]
fn refused_rotation_with_valid_offsets_disables_apply_and_writes_nothing() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    apply(&mut State::default(), &mut a, Act::Add("missing/site.ifc".into()));
    let id = a.ed.model.links().unwrap()[0].id;
    let base = a.ed.model.link(id).unwrap().unwrap().xf;
    // offsets read fine, the rotation text does not
    assert!(parse_fields(&buf("1,5 m", "2 m", "0", "9o"), Units::Metric, RU).is_none());
    let draft = Transform { dx: 1.5, dy: 2.0, ..base };
    assert!(can_apply(false, &draft, &base));
    assert!(!can_apply(true, &draft, &base), "refused text holds Apply back");
    assert_eq!(a.ed.model.link(id).unwrap().unwrap().xf, base);
}

fn font_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let _ = ctx.run(Default::default(), |_| {});
    ctx
}

#[test]
fn offset_fields_render_headless_in_both_languages() {
    for loc in [RU, EN] {
        for units in [Units::Metric, Units::Imperial] {
            let ctx = font_ctx();
            let mut draft = Transform { dx: 1.5, dy: 0.0, dz: 3.81, rot: 0.3 };
            let before = draft;
            for _ in 0..2 {
                let _ = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let th = ddc_ui::theme::of(ctx);
                        let refused = offset_fields(ui, &th, units, loc, 7, &mut draft);
                        assert!(!refused);
                    });
                });
            }
            assert_eq!(draft, before, "an untouched field commits nothing");
        }
    }
}

#[test]
fn window_uses_kit_widgets_only() {
    let src = include_str!("../links_ui.rs");
    for raw in ["DragValue", "ui.checkbox(", "ui.button(", "egui::Button::new(", "format!(\"{:.3}\""] {
        assert!(!src.contains(raw), "raw widget left: {raw}");
    }
    assert!(src.contains("len_field(") && src.contains("number_field("));
    for raw in ["TextEdit", "TextField", "desired_width(", "PATH_RESERVE", "560", "empty_note("] {
        assert!(!src.contains(raw), "raw widget or literal size left: {raw}");
    }
    assert!(src.contains("empty_state(") && src.contains("pinned_footer("));
    assert!(src.contains("window_size("));
    assert_eq!(window_size(true), kit::DialogSize::Form);
    assert_eq!(window_size(false), kit::DialogSize::Tool);
}

#[test]
fn empty_state_renders_in_both_languages_and_idle_frames_write_nothing() {
    for ru in [true, false] {
        let ctx = font_ctx();
        let a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        let mut st = State::default();
        let mut clicked = false;
        for _ in 0..3 {
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let th = ddc_ui::theme::of(ctx);
                    clicked |= intro(ui, &th, &st.refused, &mut st.icons, ru, true, true);
                });
            });
        }
        assert!(!clicked, "an idle empty state opens no picker");
        assert!(st.refused.is_none());
        assert!(a.ed.model.links().unwrap().is_empty());
        for k in ["links.empty", "links.empty_hint", "links.add_pick", "links.format_bad"] {
            let s = crate::tr_lang(ru, k, &[]);
            assert!(!s.is_empty() && s != k, "{k} missing for ru={ru}");
        }
    }
    assert!(!crate::tr_lang(true, "links.add_pick", &[]).is_ascii());
}

#[test]
fn one_primary_and_the_path_still_adds_the_same_link() {
    let mut refused = None;
    // a picked known file is linked at once, a refused one is only named in the notice
    assert!(picked(&mut refused, None, true).is_none() && refused.is_none());
    assert!(picked(&mut refused, Some("dir/notes.txt".into()), true).is_none());
    assert_eq!(refused.as_deref(), Some("dir/notes.txt"));
    for ru in [false, true] {
        let note = refused_note("dir/notes.txt", ru);
        assert!(note.starts_with("notes.txt: ") && note.len() > 12);
    }
    let act = picked(&mut refused, Some("missing/site.ifc".into()), true);
    assert!(matches!(&act, Some(Act::Add(p)) if p == "missing/site.ifc"));
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let mut st = State { refused, ..State::default() };
    apply(&mut st, &mut a, act.unwrap());
    assert!(st.refused.is_none(), "a successful add clears the notice");
    let links = a.ed.model.links().unwrap();
    assert_eq!(links.len(), 1);
    assert!(links[0].path.ends_with("site.ifc"));
    assert_eq!(links[0].xf, Transform::default());
}

#[test]
fn clash_row_on_another_level_switches_and_frames() {
    let (mut a, sel, level) = far_wall_app(true);
    assert_ne!(a.ed.level, level);
    a.view3d = false;
    a.plan.center = v2(0.0, 0.0);
    apply(&mut State::default(), &mut a, Act::Select(sel, level));
    assert_eq!(a.ed.level, level);
    assert_eq!(a.ed.selection, vec![sel]);
    assert!((a.plan.center.x - 110.0).abs() < 1.0 && (a.plan.center.y - 40.0).abs() < 1.0);
}

/// The read-only subtitle uses the secondary text token: the faded `weak` text was hard to
/// read on the dialog body (b16 shot).
#[test]
fn read_only_note_uses_the_secondary_text_token() {
    let src = include_str!("../links_ui.rs");
    let body = src.split("fn intro(").nth(1).expect("intro");
    let body = &body[..body.find("\n}\n").expect("end of intro")];
    assert!(!body.contains("ui.weak("), "weak text for the read-only note");
    assert!(body.contains("text_secondary"));
}

/// A link clash check is back at once with its card, levels counted and Cancel; done, its rows
/// are on the page; cancelled, nothing is reported and the model is as it was.
#[test]
fn a_link_clash_runs_off_the_ui_thread_and_a_cancel_reports_nothing() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::Instant;
    let d = link_model(&[((2.5, -2.0), (2.5, 2.0))]);
    for cancel in [true, false] {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        walls(&mut a.ed, &[((0.0, 0.0), (5.0, 0.0))]);
        let before = (a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len());
        let go = Arc::new(AtomicBool::new(false));
        crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
        let t = Instant::now();
        assert!(clash::start(&mut a, 7, d.elems.clone(), Transform::default(), clash_done));
        // the worker is held until `go`: the model is untouched and the check still runs
        assert_eq!((a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len()), before);
        let v = crate::shell::tasks_ui::current(&a).expect("the card shows the check");
        assert_eq!((v.title, v.cancellable), (clash::TITLE, true));
        assert!(clash::running(&a));
        if cancel {
            crate::shell::tasks_ui::cancel(&mut a);
        }
        go.store(true, Relaxed);
        while a.export_job.is_some() {
            assert!(t.elapsed() < Duration::from_secs(60), "the check never ended");
            crate::export_job::pump(&mut a);
            std::thread::sleep(Duration::from_millis(2));
        }
        let after = (a.ed.model.content_hash().unwrap(), a.ed.model.change_head(), a.ed.undo_len());
        assert_eq!(after, before, "the check only reads the model");
        if cancel {
            assert!(a.links.clash.is_none(), "a cancel reports no clashes");
        } else {
            let (link, found) = a.links.clash.as_ref().expect("rows");
            assert_eq!((*link, found.rows.len()), (7, 1));
        }
    }
}

/// A failed check is a failure, never "no clashes".
#[test]
fn a_failed_link_clash_is_not_an_empty_list() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    clash_done(&mut a, 7, Err(crate::jobs::internal_error()));
    assert!(a.links.clash.is_none());
    assert!(a.ed.status.as_deref().unwrap_or("").starts_with(&a.sh.cat.t("links.clash.failed")));
}

#[test]
fn without_the_rvt_module_an_rvt_is_refused_at_the_pick_and_the_window_says_so() {
    // the picker offers .rvt only with its module
    assert_eq!(link_exts(true).1, ["rvt", "ifc"]);
    assert_eq!(link_exts(false).1, ["ifc"]);
    let mut refused = None;
    assert!(picked(&mut refused, Some("dir/tower.rvt".into()), false).is_none(), "no link that can never load");
    assert_eq!(refused.as_deref(), Some("dir/tower.rvt"));
    let act = picked(&mut refused, Some("dir/tower.rvt".into()), true);
    assert!(matches!(&act, Some(Act::Add(p)) if p == "dir/tower.rvt"), "with the module it links");
    let ifc = picked(&mut refused, Some("dir/site.ifc".into()), false);
    assert!(matches!(&ifc, Some(Act::Add(p)) if p == "dir/site.ifc"), "an .ifc needs no module");
    for ru in [false, true] {
        let missing = crate::import::missing_lang(&["rvt", "rfa"], ru);
        let note = refused_note("dir/tower.rvt", ru);
        assert_eq!(note, format!("tower.rvt: {missing}"), "the refusal names the missing module");
        assert!(empty_hint(ru, false).ends_with(&missing), "the empty window says it before a pick");
        assert!(!empty_hint(ru, true).contains(&missing));
    }
}

#[test]
fn the_plan_leaves_out_linked_elements_hidden_or_left_out_by_isolation() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    link_walls(&mut a, &ctx, &[((0.0, 0.0), (5.0, 0.0)), ((0.0, 8.0), (5.0, 8.0))], 0.0);
    let serial = a.links.loaded.values().next().unwrap().data.source.serial;
    // which of the two walls still has lines
    let drawn = |a: &EditorApp| {
        let lines: Vec<V2> = plan_shown(&a.links, &a.plan.b.vis).map(|l| l.0).collect();
        (lines.iter().any(|p| p.y < 4.0), lines.iter().any(|p| p.y > 4.0))
    };
    assert_eq!(drawn(&a), (true, true));
    a.plan.b.vis.hide_link((serial, 0));
    let hidden = drawn(&a);
    assert!(hidden.0 != hidden.1, "one wall of the link is hidden: {hidden:?}");
    a.plan.b.vis.isolate_link((serial, 0));
    let alone = drawn(&a);
    assert_eq!(alone, (!hidden.0, !hidden.1), "only the isolated wall");
}

#[test]
fn a_hidden_linked_element_is_not_snapped_to() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    link_walls(&mut a, &ctx, &[((0.0, 0.0), (5.0, 0.0)), ((0.0, 8.0), (5.0, 8.0))], 0.0);
    let serial = a.links.loaded.values().next().unwrap().data.source.serial;
    // which of the two walls still gives snaps
    let snapped = |a: &EditorApp| {
        let s = &a.ed.tool.link_walls;
        (s.iter().any(|w| w.a.y < 4.0), s.iter().any(|w| w.a.y > 4.0))
    };
    assert_eq!(snapped(&a), (true, true));
    a.plan.b.vis.hide_link((serial, 0));
    frame(&mut a, &ctx);
    let hidden = snapped(&a);
    assert!(hidden.0 != hidden.1, "one wall of the link is hidden: {hidden:?}");
    a.plan.b.vis.isolate_link((serial, 0));
    frame(&mut a, &ctx);
    assert_eq!(snapped(&a), (!hidden.0, !hidden.1), "only the isolated wall");
    a.plan.b.vis = Default::default();
    frame(&mut a, &ctx);
    assert_eq!(snapped(&a), (true, true), "shown again");
}

#[test]
fn the_link_key_of_a_frame_shares_the_hidden_set_instead_of_copying_it() {
    let mut v = crate::isolate::Vis::default();
    v.hide_link((1, 0));
    let key = v.link_key();
    assert!(key == v.link_key(), "nothing changed");
    assert_eq!(std::sync::Arc::strong_count(&v.links), 2, "the key holds the set itself");
    v.hide_link((1, 1));
    assert!(key != v.link_key());
    v.reset();
    v.hide_link((1, 0));
    assert!(key != v.link_key(), "a set written again is never taken for the old one");
}

#[test]
fn a_link_with_other_coordinates_moves_only_when_aligned() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let host = ddc_model::SiteProps { crs_code: "EPSG:25832".into(), base: (691_000.0, 5_335_000.0, 520.0), ..Default::default() };
    a.ed.model.set_site(&host).unwrap();
    let ctx = egui::Context::default();
    apply(&mut State::default(), &mut a, Act::Add("missing/site.ifc".into()));
    let mut st = std::mem::take(&mut a.links);
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    let mut d = link_model(&[((0.0, 0.0), (5.0, 0.0))]);
    d.site = ddc_model::SiteProps { base: (691_040.0, 5_335_030.0, 520.0), ..host.clone() };
    st.loaded.insert(id, Loaded::new(d));
    sync(&mut st, &mut a, &ctx);
    let still = Transform::default();
    assert_eq!(st.list[0].xf, still, "nothing moves by itself");
    let Some(georef::Fit::Off(o)) = fit_of(&mut st, &host, id, &still).cloned() else {
        panic!("no offer");
    };
    assert!((o.dist - 50.0).abs() < 1e-6, "{o:?}");
    let said = fit_lines(&georef::Fit::Off(o.clone()), &ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En));
    assert!(said[0].contains("50.000 m"), "{said:?}");
    apply(&mut st, &mut a, Act::Update(id, o.to, true));
    sync(&mut st, &mut a, &ctx);
    let xf = st.list[0].xf;
    assert!((xf.dx - 40.0).abs() < 1e-6 && (xf.dy - 30.0).abs() < 1e-6);
    assert_eq!(fit_of(&mut st, &host, id, &xf), Some(&georef::Fit::Aligned));
    // a new load of the same link is compared afresh
    let mut d = link_model(&[((0.0, 0.0), (5.0, 0.0))]);
    d.site = host.clone();
    st.loaded.insert(id, Loaded::new(d));
    assert!(matches!(fit_of(&mut st, &host, id, &xf), Some(georef::Fit::Off(o)) if (o.dist - 50.0).abs() < 1e-6));
    a.ed.undo();
    sync(&mut st, &mut a, &ctx);
    assert_eq!(st.list[0].xf, still);
}

/// The words drawn in the frame, with their places.
fn words(out: &egui::FullOutput, want: &str) -> Option<egui::Rect> {
    fn find(s: &egui::Shape, want: &str) -> Option<egui::Rect> {
        match s {
            egui::Shape::Text(t) if t.galley.text() == want => Some(t.galley.rect.translate(t.pos.to_vec2())),
            egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, want)),
            _ => None,
        }
    }
    out.shapes.iter().find_map(|c| find(&c.shape, want))
}

/// Draws the links window, with a left click at `at` when given: down and up in frames of their
/// own, and what every pass of a frame asks for, as the app takes it.
fn links_frame(a: &mut EditorApp, ctx: &egui::Context, st: &mut State, at: Option<egui::Pos2>) -> (egui::FullOutput, Vec<Act>) {
    let mut acts = vec![];
    let mut frame = |events: Vec<egui::Event>| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        ctx.run(raw, |ctx| acts.extend(window(st, a, ctx)))
    };
    let Some(pos) = at else { return (frame(vec![]), acts) };
    let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::default());
    let press = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers };
    frame(vec![egui::Event::PointerMoved(pos)]);
    frame(vec![press(true)]);
    (frame(vec![press(false)]), acts)
}

#[test]
fn a_link_whose_file_moved_is_pointed_at_again_and_keeps_its_place() {
    let dir = std::env::temp_dir().join(format!("ddc-links-moved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let moved = dir.join("tower_moved.ifc");
    std::fs::write(&moved, b"ISO-10303-21;").unwrap();
    let ctx = font_ctx();
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let xf = Transform { dx: 7.0, rot: 0.5, ..Default::default() };
    a.ed.model.add_link("gone/tower.ifc", "", xf).unwrap();
    let mut st = State { open: true, ..State::default() };
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.jobs.clear();
    st.errors.insert(id, "not found".into());
    let label = a.sh.cat.t("src.watch.locate");
    let mut at = None;
    for _ in 0..3 {
        at = words(&links_frame(&mut a, &ctx, &mut st, None).0, &label).map(|r| r.center());
    }
    crate::file_pick::script_picks(vec![moved.clone()]);
    let (_, acts) = links_frame(&mut a, &ctx, &mut st, Some(at.expect("a failed link offers Locate")));
    crate::file_pick::clear_script();
    for act in acts {
        apply(&mut st, &mut a, act);
    }
    let l = a.ed.model.link(id).unwrap().unwrap();
    assert_eq!(l.path, moved.to_string_lossy());
    assert_eq!((l.name.as_str(), l.xf), ("tower_moved", xf));
    st.errors.insert(id, "old".into());
    sync(&mut st, &mut a, &ctx);
    assert!(!st.errors.values().any(|e| e == "old") && st.tried.contains(&id), "the new file is read");
    a.ed.undo();
    let l = a.ed.model.link(id).unwrap().unwrap();
    assert_eq!((l.path.as_str(), l.name.as_str(), l.xf), ("gone/tower.ifc", "tower", xf));
}

#[test]
fn a_page_says_that_linked_models_need_the_desktop_program() {
    let ctx = egui::Context::default();
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.model.add_link("site.ifc", "", Transform::default()).unwrap();
    crate::web_files::play(true);
    let mut st = State::default();
    sync(&mut st, &mut a, &ctx);
    let why = a.sh.cat.t(crate::web_files::DESKTOP);
    let id = st.list[0].id;
    assert!(st.jobs.is_empty() && st.queue.is_empty(), "no load without a file system");
    assert_eq!(st.errors.get(&id), Some(&why));
    apply(&mut st, &mut a, Act::Reload(id));
    crate::web_files::play(false);
    assert!(st.jobs.is_empty());
    assert_eq!(a.ed.status.as_deref(), Some(why.as_str()));
}

#[test]
fn reload_all_opens_the_window_and_a_load_can_be_cancelled() {
    let ctx = egui::Context::default();
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    h_reload_all(&mut a);
    assert!(a.links.open, "nothing linked: the window says so");
    a.ed.model.add_link("missing/site.ifc", "", Transform::default()).unwrap();
    let mut st = State::default();
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    st.queue.push_back(id);
    apply(&mut st, &mut a, Act::Cancel(id));
    assert!(st.jobs.is_empty() && st.queue.is_empty());
    sync(&mut st, &mut a, &ctx);
    assert!(st.jobs.is_empty(), "a cancelled load does not start by itself");
}

#[test]
fn reload_all_in_a_page_reads_nothing() {
    let ctx = egui::Context::default();
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    a.ed.model.add_link("site.ifc", "", Transform::default()).unwrap();
    crate::web_files::play(true);
    let mut st = std::mem::take(&mut a.links);
    sync(&mut st, &mut a, &ctx);
    a.links = st;
    h_reload_all(&mut a);
    crate::web_files::play(false);
    let why = a.sh.cat.t(crate::web_files::DESKTOP);
    assert!(a.links.queue.is_empty() && a.links.jobs.is_empty());
    assert_eq!(a.links.errors.values().collect::<Vec<_>>(), [&why]);
    assert_eq!(a.ed.status.as_deref(), Some(why.as_str()));
}

#[test]
fn the_same_file_picked_again_and_a_cancelled_reread_change_nothing() {
    let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let ctx = egui::Context::default();
    a.ed.model.add_link("missing/site.ifc", "", Transform::default()).unwrap();
    let mut st = State::default();
    sync(&mut st, &mut a, &ctx);
    let id = st.list[0].id;
    apply(&mut st, &mut a, Act::Relink(id, "missing/site.ifc".into()));
    st.jobs.clear();
    st.errors.clear();
    st.loaded.insert(id, Loaded::new(link_model(&[((0.0, 0.0), (5.0, 0.0))])));
    st.queue.push_back(id);
    apply(&mut st, &mut a, Act::Cancel(id));
    assert!(st.errors.is_empty() && st.loaded.contains_key(&id));
    // the only step left to undo is the adding of the link
    a.ed.model.undo().unwrap();
    assert!(a.ed.model.links().unwrap().is_empty());
}
