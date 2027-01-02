// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_model::{CompSpec, LayerSpec, SlabSpec};

const HATCH: &str = "family Hatch\ncategory generic\nhost floor\nparam H length type 300mm\n\
extrude Body rect(0, 0, 400mm, 400mm) z(0, H)\ntype \"Std\" H=300mm\n";

struct Fx {
    app: EditorApp,
    comp: i64,
    floors: [i64; 2],
    ceiling: i64,
}

fn fx() -> Fx {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let m = &mut ed.model;
    m.load_family(HATCH).unwrap();
    let slab_type = m.add_slab_type("Deck", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = |x: f64| vec![(x, 0.0), (x + 4.0, 0.0), (x + 4.0, 4.0), (x, 4.0)];
    let floors = [0.0, 10.0]
        .map(|x| m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: ring(x), holes: vec![] }).unwrap());
    let ceiling = m
        .add_ceiling(&ddc_model::CeilingSpec { level, slab_type, height: 2.7, outer: ring(0.0), holes: vec![] })
        .unwrap();
    let ctype: i64 = m.sql().query_row("SELECT MAX(id) FROM comp_type", [], |r| r.get(0)).unwrap();
    let mut s = CompSpec::at(level, ctype, 2.0, 2.0);
    s.host = CompHost::Floor(floors[0]);
    let comp = m.add_component(&s).unwrap();
    ed.reload().unwrap();
    let mut app = EditorApp::new(ed, None, "test".into());
    register(&mut app);
    Fx { app, comp, floors, ceiling }
}

fn frame(app: &mut EditorApp, key: Option<egui::Key>) {
    let ctx = ddc_ui::theme::headless_ctx();
    for k in [None, None, key] {
        let events = k.map(|key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            events: events.into_iter().collect(),
            ..Default::default()
        };
        let _ = ctx.run(input, |c| ui(app, c));
    }
}

fn armed() -> bool {
    PICK.with(|p| p.borrow().is_some())
}

/// Picks the target in 3D, the plan selection is empty.
fn pick(app: &mut EditorApp, cat: Cat, id: i64) {
    app.ed.selection.clear();
    app.view3d = true;
    app.view.e3.sel = vec![Target { cat, id, sub: 0 }];
}

#[test]
fn a_pick_left_in_a_hidden_3d_view_is_neither_element_nor_host() {
    let mut f = fx();
    pick(&mut f.app, Cat::Slab, f.floors[1]);
    assert_eq!(picked(&f.app), Some(CompHost::Floor(f.floors[1])));
    f.app.view3d = false;
    assert_eq!(picked(&f.app), None);
    f.app.ed.selection = vec![Sel::Comp(f.comp)];
    assert!(f.app.run("mod.change_host"));
    assert!(armed(), "{:?}", f.app.ed.status);
    cancel();
}

#[test]
fn without_a_family_the_command_refuses_in_words() {
    let mut f = fx();
    f.app.ed.selection.clear();
    let n = f.app.ed.undo_len();
    assert!(f.app.run("mod.change_host"));
    assert!(!armed() && f.app.ed.status.is_some());
    assert_eq!(f.app.ed.undo_len(), n);
}

#[test]
fn enter_sends_the_element_to_the_picked_host_in_one_undo_step() {
    let mut f = fx();
    let before = f.app.ed.model.content_hash().unwrap();
    let n = f.app.ed.undo_len();
    f.app.ed.selection = vec![Sel::Comp(f.comp)];
    assert!(f.app.run("mod.change_host"));
    frame(&mut f.app, Some(egui::Key::Enter));
    assert!(armed(), "Enter without a host waits");
    assert_eq!(f.app.ed.undo_len(), n);

    pick(&mut f.app, Cat::Slab, f.floors[1]);
    frame(&mut f.app, Some(egui::Key::Enter));
    assert!(!armed());
    assert_eq!(f.app.ed.model.component(f.comp).unwrap().host, CompHost::Floor(f.floors[1]));
    assert_eq!(f.app.ed.undo_len(), n + 1);
    assert_eq!(f.app.ed.selection, vec![Sel::Comp(f.comp)], "it stays selected");
    f.app.ed.undo();
    assert_eq!(f.app.ed.model.content_hash().unwrap(), before);
}

#[test]
fn a_host_that_does_not_take_it_says_why_and_the_bar_stays() {
    let mut f = fx();
    arm(Sel::Comp(f.comp));
    let n = f.app.ed.undo_len();
    pick(&mut f.app, Cat::Ceiling, f.ceiling);
    frame(&mut f.app, Some(egui::Key::Enter));
    let why = PICK.with(|p| p.borrow().as_ref().and_then(|p| p.why.clone())).unwrap();
    assert!(why.contains("Hatch"), "{why}");
    assert_eq!(f.app.ed.undo_len(), n);
    frame(&mut f.app, Some(egui::Key::Escape));
    assert!(!armed());
}

#[test]
fn an_arc_length_dimension_left_behind_is_named_and_undo_attaches_it_again() {
    use ddc_model::{DimKind, DimRef, DimSpec, OpeningSpec, WallSpec};
    let mut f = fx();
    let level = f.app.ed.level;
    let m = &mut f.app.ed.model;
    let wall_type = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let wall = |y| WallSpec { a: (0.0, y), b: (8.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let walls = m.add_walls_bound(&[wall(20.0), wall(30.0)], &[0.2, 0.0]).unwrap();
    let hole = OpeningSpec { along: 3.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = m.add_opening(walls[0], &hole).unwrap();
    let dim = DimSpec {
        level,
        kind: DimKind::ArcLength,
        refs: vec![
            DimRef::WallEnd { wall: walls[0], face: 0, end: 0 },
            DimRef::OpeningEdge { opening: door, edge: 0, face: 0 },
        ],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    };
    let d = m.add_dims(&[dim]).unwrap();
    f.app.ed.reload().unwrap();
    assert!(detached(&f.app.ed.model).is_empty());

    arm(Sel::Opening(door));
    pick(&mut f.app, Cat::Wall, walls[1]);
    frame(&mut f.app, Some(egui::Key::Enter));
    assert!(!armed());
    assert_eq!(detached(&f.app.ed.model), d);
    let said = f.app.ed.status.clone().unwrap();
    assert!(said.contains(&crate::tr_n("del.k.dim", 1)) && said.contains("Ctrl+Z"), "{said}");
    f.app.ed.undo();
    assert!(detached(&f.app.ed.model).is_empty(), "attached again");

    // a change that detaches nothing does not speak of dimensions
    assert_eq!(done(0), (Severity::Info, tr("fe.host.changed", &[])));
}
