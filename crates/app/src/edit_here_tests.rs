// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Edit" of a built element by hand: the command from the menu and a double click in the plan,
//! whole frames with real pointer events.
use crate::editor::{structx, Sel};
use crate::geom_props::tests::fixture;
use crate::shell::EditorApp;
use ddc_geom::v2;
use ddc_model::SketchHost;
use egui::{Event, Modifiers, PointerButton, Pos2};

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    mods: Modifiers,
    ids: std::collections::HashMap<&'static str, i64>,
}

impl Rig {
    fn new() -> Rig {
        let fx = fixture();
        let mut a = EditorApp::new(fx.ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, t: 1.0, mods: Modifiers::NONE, ids: fx.ids };
        r.a.plan.center = v2(26.0, 3.0);
        r.a.plan.scale = 30.0;
        for _ in 0..6 {
            r.frame(vec![]);
        }
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            modifiers: self.mods,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn at(&self, x: f64, y: f64) -> Pos2 {
        self.a.plan.screen_of(v2(x, y)).expect("the plan was drawn")
    }

    /// Move, press and release `n` times at one spot: one click or one double click.
    fn clicks(&mut self, p: Pos2, n: usize) {
        let modifiers = self.mods;
        let b = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers };
        self.frame(vec![Event::PointerMoved(p)]);
        for _ in 0..n {
            self.frame(vec![b(true)]);
            self.frame(vec![b(false)]);
        }
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }
}

fn host(r: &Rig) -> Option<SketchHost> {
    r.a.ed.sketch.as_ref().map(|s| s.host)
}

/// A floor is picked by a click and edited by a double click: its outline opens as a sketch.
#[test]
fn a_double_click_on_a_floor_opens_its_boundary() {
    let mut r = Rig::new();
    let slab = r.ids["slab"];
    let p = r.at(23.0, 3.0);
    r.clicks(p, 1);
    assert_eq!(r.a.ed.selection, vec![Sel::Slab(slab)], "one click selects the floor");
    assert_eq!(host(&r), None, "one click edits nothing");
    r.clicks(p, 2);
    assert_eq!(host(&r), Some(SketchHost::Slab(slab)), "the double click opens the boundary");
    assert_eq!(r.a.ed.sketch.as_ref().unwrap().sketch.curves.len(), 4);
}

/// A person double clicks a floor that is not picked yet: two presses, the sketch is open after
/// the second release and stays open (nothing is pressed after it).
#[test]
fn a_plain_double_click_on_a_floor_opens_its_boundary_and_keeps_it_open() {
    let mut r = Rig::new();
    let slab = r.ids["slab"];
    let p = r.at(23.0, 3.0);
    assert_eq!(host(&r), None);
    r.clicks(p, 2);
    assert_eq!(r.a.ed.selection, vec![Sel::Slab(slab)], "the pair picks the floor");
    assert_eq!(host(&r), Some(SketchHost::Slab(slab)), "and opens its boundary");
    for _ in 0..6 {
        r.frame(vec![]);
    }
    assert_eq!(host(&r), Some(SketchHost::Slab(slab)), "the sketch stays open");
}

/// A wall of the level 3 m below, 6 m high, so the plan cuts it.
fn wall_from_below(r: &mut Rig, a: (f64, f64), b: (f64, f64)) {
    let m = &mut r.a.ed.model;
    let low = m.add_level("Low", -3.0).unwrap();
    let wall_type = m.sql().query_row("SELECT min(id) FROM wall_type", [], |q| q.get(0)).unwrap();
    m.add_wall(&ddc_model::WallSpec { a, b, level: low, base_offset: 0.0, height: 6.0, wall_type, offset0: None }).unwrap();
    r.a.ed.reload().unwrap();
    r.frame(vec![]);
}

/// Under the floor or the roof stands a wall from below: the pair edits what it hits, on this level.
#[test]
fn a_double_click_over_a_wall_from_below_keeps_the_level() {
    for (x, floor) in [(23.0, true), (33.0, false)] {
        let mut r = Rig::new();
        let level = r.a.ed.level;
        wall_from_below(&mut r, (x - 2.0, 2.0), (x + 2.0, 2.0));
        let p = r.at(x, 2.0);
        r.clicks(p, 2);
        assert_eq!(r.a.ed.level, level, "x = {x}");
        if floor {
            assert_eq!(host(&r), Some(SketchHost::Slab(r.ids["slab"])));
        }
    }
}

/// Ctrl and Shift gather a selection: clicks on a wall from below leave it and the level alone.
#[test]
fn clicks_with_ctrl_or_shift_on_a_wall_from_below_keep_the_selection() {
    let mut r = Rig::new();
    let level = r.a.ed.level;
    wall_from_below(&mut r, (22.0, -4.0), (26.0, -4.0));
    let p = r.at(24.0, -4.0);
    let two = vec![Sel::Wall(r.ids["wall"]), Sel::Slab(r.ids["slab"])];
    for mods in [Modifiers::CTRL | Modifiers::COMMAND, Modifiers::SHIFT] {
        r.a.ed.selection = two.clone();
        r.mods = mods;
        for _ in 0..2 {
            r.clicks(p, 1);
            for _ in 0..10 {
                r.frame(vec![]);
            }
        }
        assert_eq!((r.a.ed.level, &r.a.ed.selection), (level, &two), "{mods:?}");
    }
    r.mods = Modifiers::NONE;
    for want in [true, false] {
        r.clicks(p, 1);
        for _ in 0..10 {
            r.frame(vec![]);
        }
        assert_eq!(r.a.ed.level == level, want, "plain clicks name it, then open it");
    }
}

/// A second double click inside the sketch does not restart it.
#[test]
fn a_double_click_in_the_sketch_keeps_the_sketch() {
    let mut r = Rig::new();
    let slab = r.ids["slab"];
    let p = r.at(23.0, 3.0);
    r.clicks(p, 1);
    assert!(r.a.run("ctx.floor.sketch"));
    let before = r.a.ed.sketch.as_ref().unwrap().sketch.curves.len();
    r.a.ed.selection = vec![Sel::Slab(slab)];
    r.clicks(p, 2);
    assert_eq!(host(&r), Some(SketchHost::Slab(slab)));
    assert_eq!(r.a.ed.sketch.as_ref().unwrap().sketch.curves.len(), before);
}

/// "Edit boundary" is one command for every outline element, and it shows the element's own outline.
#[test]
fn edit_boundary_takes_the_outline_of_a_roof_a_ceiling_and_a_floor() {
    let mut r = Rig::new();
    let cases = [
        (Sel::Slab(r.ids["slab"]), SketchHost::Slab(r.ids["slab"])),
        (Sel::Ext(structx::ROOF_CODE, r.ids["roof"]), SketchHost::Roof(r.ids["roof"])),
        (
            Sel::Body(crate::editor::bodies::BodyKind::Ceiling, r.ids["ceiling"]),
            SketchHost::Ceiling(r.ids["ceiling"]),
        ),
    ];
    for (sel, want) in cases {
        r.a.ed.sketch = None;
        r.a.ed.selection = vec![sel];
        assert!(r.a.run("ctx.floor.sketch"));
        assert_eq!(host(&r), Some(want), "{want:?}");
        let n = r.a.ed.sketch.as_ref().unwrap().sketch.curves.len();
        assert_eq!(n, 4, "{want:?}: the sketch carries the outline, not an empty page");
    }
}

/// The command is on the tab of each of them.
#[test]
fn edit_boundary_is_offered_for_each_outline_element() {
    let r = Rig::new();
    for cat in ["floor", "ceiling", "roof", "shaft"] {
        assert!(
            r.a.sh.reg.contextual(cat).iter().any(|c| c.id == "ctx.floor.sketch"),
            "{cat}: no Edit boundary"
        );
    }
}

/// A wall is picked by a click and its profile opens by a double click.
#[test]
fn a_double_click_on_a_wall_opens_its_profile() {
    let mut r = Rig::new();
    let wall = r.ids["wall"];
    r.a.plan.center = v2(6.0, 0.0);
    for _ in 0..3 {
        r.frame(vec![]);
    }
    let p = r.at(6.0, 0.0);
    r.clicks(p, 1);
    assert_eq!(r.a.ed.selection, vec![Sel::Wall(wall)], "one click selects the wall");
    assert_eq!(crate::wall_profile_ui::open_on(), None, "one click edits nothing");
    r.clicks(p, 2);
    assert_eq!(crate::wall_profile_ui::open_on(), Some(wall));
}

/// Three quick clicks on a curtain wall: the panel opens and stays open.
#[test]
fn a_quick_third_click_keeps_the_curtain_panel_open() {
    let mut r = Rig::new();
    let cw = r.ids["curtain_wall"];
    r.a.plan.center = v2(63.0, 0.0);
    for _ in 0..3 {
        r.frame(vec![]);
    }
    let p = r.at(62.25, 0.0);
    r.clicks(p, 1);
    assert_eq!(r.a.ed.selection, vec![Sel::Curtain(cw)], "one click selects the curtain wall");
    assert!(r.a.curtain_edit.is_none(), "one click edits nothing");
    r.clicks(p, 2);
    assert!(r.a.curtain_edit.is_some(), "the double click opens the panel");
    r.clicks(p, 1);
    assert!(r.a.curtain_edit.is_some(), "a third quick click leaves it open");
}
