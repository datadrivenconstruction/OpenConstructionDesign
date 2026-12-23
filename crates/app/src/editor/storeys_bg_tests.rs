// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The 3D scene built on a worker ends as the one built in place: opening, edits, undo, quick
//! edits in a row, change of level, stopping.
use super::*;
use crate::elem::big_model::{storey, types};
use crate::shell::EditorApp;
use ddc_model::Model;

/// Four joined storeys of rooms with doors, windows, columns and slabs.
fn model() -> (Model, Vec<(i64, Vec<i64>)>) {
    let mut m = Model::open(":memory:").unwrap();
    let ty = types(&mut m);
    let per = (0..4)
        .map(|k| {
            let lv = m.add_level(&format!("L{k}"), k as f64 * 3.5).unwrap();
            (lv, storey(&mut m, lv, ty, 3, 2))
        })
        .collect();
    (m, per)
}

/// The same project in two windows: bodies built on a worker and in place.
struct Pair {
    bg: EditorApp,
    direct: EditorApp,
    per: Vec<(i64, Vec<i64>)>,
}

fn frame(a: &mut EditorApp) {
    a.prepare_3d(None, &crate::ui_kit::light());
}

fn settle(a: &mut EditorApp) {
    let t = Instant::now();
    loop {
        frame(a);
        if !a.ed.big.storeys.busy() && !a.ed.big.storeys.waiting() && !a.ed.big.storeys.unfinished() {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(120), "the storeys never came");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Every body of the scene with the element it stands for.
fn shape(a: &EditorApp) -> Vec<String> {
    let mut v: Vec<String> = a
        .scene
        .meshes
        .iter()
        .map(|m| {
            let el = a.ed.sel_of_element(m.element).map_or(format!("{}", m.element), |s| format!("{s:?}"));
            format!("{el} {} {:?} {:?}", m.tag, m.positions, m.triangles)
        })
        .collect();
    v.extend(a.scene.instanced.iter().map(|g| format!("{:?} {}", g.proto.positions, g.inst.len())));
    v
}

impl Pair {
    fn new() -> Pair {
        let app = || {
            let (m, per) = model();
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "t".into());
            a.ed.replace_model(m).unwrap();
            a.view3d = true;
            (a, per)
        };
        let ((mut bg, per), (direct, other)) = (app(), app());
        assert_eq!(per, other);
        bg.ed.bg = true;
        bg.ed.big.storeys.bg.large = Some(0);
        Pair { bg, direct, per }
    }

    fn both(&mut self, f: impl Fn(&mut EditorApp)) {
        f(&mut self.bg);
        f(&mut self.direct);
    }

    fn same(&mut self, what: &str) {
        settle(&mut self.bg);
        frame(&mut self.direct);
        let (a, b) = (shape(&self.bg), shape(&self.direct));
        assert_eq!(a.len(), b.len(), "{what}");
        assert!(a == b, "{what}: the scenes differ");
        assert_eq!(self.bg.ed.scene_old(), None, "{what}");
        assert_eq!(self.bg.scene_rev, self.bg.ed.revision, "{what}");
    }
}

fn heights(a: &mut EditorApp, ids: &[i64], h: f64) {
    assert!(crate::shell::panels::edit_walls(&mut a.ed, ids, None, Some(h)));
}

#[test]
fn a_large_model_is_built_off_the_frame_with_the_same_scene() {
    let mut p = Pair::new();
    let before = shape(&p.bg);
    frame(&mut p.bg);
    assert!(p.bg.ed.big.storeys.busy(), "the frame does not build the storeys");
    assert_eq!(shape(&p.bg), before, "the last picture stays");
    assert_eq!(p.bg.ed.scene_old(), Some(&Old::All));
    p.same("opened");
    assert_eq!(p.bg.ed.big.storeys.bg.started, 1);

    // a whole storey of walls, then columns: the picture stays, then all of it is new
    let ids = p.per[1].1.clone();
    let shown = shape(&p.bg);
    p.both(|a| heights(a, &ids, 2.9));
    frame(&mut p.bg);
    assert_eq!(shape(&p.bg), shown, "the last picture stays");
    p.same("a storey of walls");
    assert_ne!(shape(&p.bg), shown);
    p.both(|a| a.ed.undo());
    p.same("its undo");
    assert!(shape(&p.bg) == shown, "undo brings the picture back");
    let top = crate::geom_props::rows().into_iter().find(|r| r.kind == "col" && r.key == "geom.top_offset").unwrap();
    p.both(|a| {
        let cols: Vec<i64> = {
            let mut st = a.ed.model.sql().prepare("SELECT id FROM col ORDER BY id LIMIT 5").unwrap();
            let v = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            v
        };
        assert_eq!(crate::geom_props::commit_many(&mut a.ed, &top, &cols, 3.0), 5);
    });
    p.same("columns");
}

#[test]
fn quick_edits_and_undos_end_in_the_scene_of_the_last_one() {
    let mut p = Pair::new();
    p.same("opened");
    for k in 0..6 {
        let ids = p.per[k % 4].1.clone();
        p.both(|a| heights(a, &ids, 2.6 + 0.1 * k as f64));
        frame(&mut p.bg);
        if k % 2 == 1 {
            p.both(|a| a.ed.undo());
            frame(&mut p.bg);
        }
    }
    assert!(p.bg.ed.big.storeys.bg.dropped > 0, "a newer edit replaces the running build");
    p.same("a burst of edits");
    for _ in 0..3 {
        p.both(|a| a.ed.undo());
        frame(&mut p.bg);
    }
    p.both(|a| a.ed.redo());
    p.same("undo, undo, undo, redo");
    // a wall gone while its storey is being built, and back
    let (lv, w) = (p.per[2].0, p.per[2].1[3]);
    p.both(|a| {
        a.ed.level = lv;
        a.ed.reload().unwrap();
        frame(a);
        a.ed.selection = vec![Sel::Wall(w)];
        a.ed.delete_selection();
    });
    p.same("a wall deleted");
    p.both(|a| a.ed.undo());
    p.same("and back");
}

#[test]
fn a_change_of_level_keeps_the_picture_in_its_own_frame_until_the_new_one_is_there() {
    let mut p = Pair::new();
    p.same("opened");
    let (z, lv) = (p.bg.ed.elevation, p.per[2].0);
    p.both(|a| {
        a.ed.level = lv;
        a.ed.reload().unwrap();
    });
    frame(&mut p.bg);
    assert_ne!(p.bg.ed.elevation, z);
    assert_eq!((p.bg.ed.scene_elevation(), p.bg.view.nav.origin.map(|o| o.z)), (z, Some(z)));
    assert_eq!(p.bg.ed.scene_old(), Some(&Old::All), "nothing is picked in the frame left");
    p.same("another level");
    assert_eq!(p.bg.ed.scene_elevation(), p.bg.ed.elevation);
}

#[test]
fn a_wall_that_moved_is_not_picked_before_its_new_body_is_there() {
    let mut p = Pair::new();
    p.same("opened");
    let w = p.per[0].1[0];
    p.both(|a| heights(a, &[w], 2.8));
    frame(&mut p.bg);
    let Some(Old::Some { sels, others }) = p.bg.ed.scene_old() else { panic!("{:?}", p.bg.ed.scene_old()) };
    assert!(sels.contains(&Sel::Wall(w)) && !others);
    let walls = p.bg.ed.walls.len();
    let hit = sels.iter().filter(|s| matches!(s, Sel::Wall(_))).count();
    assert!(hit > 1 && hit < walls, "its neighbours too, not the storey: {hit} of {walls}");
    let bodies = crate::edit3d::pick::Bodies::build_with(&p.bg.ed, &p.bg.scene, &[]);
    let out = bodies.out_of_date(&p.bg.ed, &p.bg.scene);
    let at = |s: Sel| crate::edit3d::pick::Target::from_sel(s).and_then(|t| bodies.of(t)).expect("body");
    assert!(out.contains(&at(Sel::Wall(w))));
    let far = p.bg.ed.walls.iter().map(|w| Sel::Wall(w.id)).find(|s| !sels.contains(s)).unwrap();
    assert!(!out.contains(&at(far)));
    p.same("one wall");
}

#[test]
fn a_stopped_build_keeps_the_picture_until_the_next_edit() {
    let mut p = Pair::new();
    p.same("opened");
    let ids = p.per[0].1.clone();
    let shown = shape(&p.bg);
    p.both(|a| heights(a, &ids, 2.7));
    frame(&mut p.bg);
    p.bg.ed.big.storeys.cancel();
    let t = Instant::now();
    while p.bg.ed.big.storeys.busy() && t.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(2));
        frame(&mut p.bg);
    }
    let started = p.bg.ed.big.storeys.bg.started;
    (0..5).for_each(|_| frame(&mut p.bg));
    assert_eq!(p.bg.ed.big.storeys.bg.started, started, "not started again by itself");
    assert_eq!(shape(&p.bg), shown);
    assert!(p.bg.ed.scene_old().is_some());
    p.both(|a| heights(a, &ids[..1], 2.8));
    p.same("the next edit");
}

#[test]
fn leaving_3d_stops_the_build_and_coming_back_ends_it() {
    let mut p = Pair::new();
    frame(&mut p.bg);
    p.bg.ed.big.storeys.pause();
    assert!(!p.bg.ed.big.storeys.busy());
    p.same("back in 3D");
}

#[test]
fn a_small_model_is_built_in_place() {
    let mut p = Pair::new();
    p.bg.ed.big.storeys.bg.large = None;
    frame(&mut p.bg);
    assert_eq!(p.bg.ed.big.storeys.bg.started, 0);
    p.same("in place");
}
