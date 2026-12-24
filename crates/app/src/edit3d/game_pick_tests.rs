// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Game scheme: a click on an element of another storey, in the whole app on real pointer events.
//! The click makes that storey active, and the cut must not take away what was clicked.
use crate::editor::{Editor, Sel};
use crate::nav_scheme::{self, Scheme};
use crate::shell::EditorApp;
use ddc_geom::{v2, v3};
use egui::{Event, Modifiers, PointerButton, Pos2};

const W: f64 = 8.0;
const D: f64 = 6.0;
const H: f64 = 3.0;

struct Upper {
    wall: i64,
    door: i64,
    window: i64,
}

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    ground: i64,
    upper: i64,
    walls: Vec<Upper>,
    slab: i64,
}

fn ring(ed: &mut Editor) -> Vec<i64> {
    let before: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    crate::modify_tools::tests::walls(
        ed,
        &[
            ((0.0, 0.0), (W, 0.0)),
            ((W, 0.0), (W, D)),
            ((W, D), (0.0, D)),
            ((0.0, D), (0.0, 0.0)),
        ],
    );
    ed.reload().unwrap();
    ed.walls
        .iter()
        .map(|w| w.id)
        .filter(|id| !before.contains(id))
        .collect()
}

impl Rig {
    fn new() -> Rig {
        nav_scheme::set(Scheme::Pro);
        crate::layout_contract::own_folder();
        let mut ed = Editor::new_in_memory().unwrap();
        let ground = ed.level;
        ring(&mut ed);
        let upper = ed.add_level("Upper game", H).unwrap();
        ed.set_level(upper);
        let ids = ring(&mut ed);
        let mut walls = vec![];
        for wall in ids {
            let mut put = |along: f64, width: f64, sill: f64, height: f64, kind: &str| {
                let spec = ddc_model::OpeningSpec {
                    along,
                    width,
                    sill,
                    height,
                    kind: kind.into(),
                };
                ed.model.add_opening(wall, &spec).unwrap()
            };
            let door = put(0.8, 1.0, 0.0, 2.1, "door");
            let window = put(2.6, 1.4, 0.8, 1.4, "window");
            walls.push(Upper { wall, door, window });
        }
        let layer = [ddc_model::LayerSpec {
            material: "c".into(),
            thickness: 0.2,
        }];
        let slab_type = ed.model.add_slab_type("S game", &layer).unwrap();
        let outer = vec![(0.0, 0.0), (W, 0.0), (W, D), (0.0, D)];
        let spec = ddc_model::SlabSpec {
            level: upper,
            slab_type,
            offset: 0.02,
            outer,
            holes: vec![],
        };
        let slab = ed.model.add_slab(&spec).unwrap();
        ed.reload().unwrap();
        ed.set_level(ground);
        ed.set_mode(crate::wall_tool::Mode::Select);

        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig {
            a,
            ctx,
            t: 1.0,
            ground,
            upper,
            walls,
            slab,
        };
        r.settle(8);
        r.a.run("view.3d");
        r.settle(40);
        assert!(r.a.view3d, "the 3D view opened");
        // the preference too: each 3D frame copies it back over the running scheme
        r.a.prefs.nav_scheme = Scheme::Game;
        nav_scheme::set(Scheme::Game);
        // below the pitch from which nothing is cut, steep enough to see the floor behind a wall
        r.a.view.camera.pitch = 0.85;
        r.settle(40);
        assert_eq!(nav_scheme::current(), Scheme::Game);
        assert_eq!(r.a.ed.level, r.ground);
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1600.0, 1000.0),
            )),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(vec![]);
        }
    }

    fn click(&mut self, p: Pos2) {
        let btn = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
        self.settle(30);
    }

    /// Screen point of the model point (x, y, z).
    fn screen(&self, x: f64, y: f64, z: f64) -> Pos2 {
        use crate::interact::adapter::ViewAdapter;
        let rect = self.a.view.e3.rect.expect("a frame was drawn");
        let wp = super::plane::WorkPlane::level(self.a.ed.level, 0.0);
        let s = super::adapter(&self.a.view.camera, rect, self.a.ed.scene_origin(), &wp)
            .project_at(v3(x, y, z))
            .expect("in front of the camera");
        egui::pos2(s[0] as f32, s[1] as f32)
    }

    /// The upper wall whose face the camera looks at most directly, its axis and its index.
    fn near(&self) -> (usize, (f64, f64), (f64, f64)) {
        let eye = self.a.view.camera.eye();
        let axes = [
            ((0.0, 0.0), (W, 0.0)),
            ((W, 0.0), (W, D)),
            ((W, D), (0.0, D)),
            ((0.0, D), (0.0, 0.0)),
        ];
        let dist = |k: usize| {
            let (a, b) = axes[k];
            let m = v2((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            (m - v2(f64::from(eye.x), f64::from(eye.y))).len()
        };
        let k = (0..4).min_by(|a, b| dist(*a).total_cmp(&dist(*b))).unwrap();
        (k, axes[k].0, axes[k].1)
    }

    /// Screen point on the near upper wall, `along` metres from its start, `h` above its level.
    fn on_near(&self, along: f64, h: f64) -> (usize, Pos2) {
        let (k, a, b) = self.near();
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let f = along / len;
        (
            k,
            self.screen(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, H + h),
        )
    }

    fn clicked_upper(&mut self, along: f64, h: f64, want: fn(&Upper) -> Sel) {
        let (k, at) = self.on_near(along, h);
        self.click(at);
        assert_eq!(
            self.a.ed.level, self.upper,
            "the click makes that storey active"
        );
        assert_eq!(
            self.a.ed.selection,
            vec![want(&self.walls[k])],
            "what was under the pointer is selected"
        );
        let wall = Sel::Wall(self.walls[k].wall);
        assert!(
            !self.a.view.nav.auto_hidden.contains(&wall),
            "the selected wall is not taken off the screen"
        );
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        nav_scheme::set(Scheme::Pro);
    }
}

#[test]
fn game_a_click_on_a_wall_of_another_storey_selects_that_wall() {
    let mut r = Rig::new();
    r.clicked_upper(5.0, 1.5, |u| Sel::Wall(u.wall));
}

#[test]
fn game_a_click_on_a_window_of_another_storey_selects_that_window() {
    let mut r = Rig::new();
    r.clicked_upper(3.3, 1.5, |u| Sel::Opening(u.window));
}

#[test]
fn game_a_click_on_a_door_of_another_storey_selects_that_door() {
    let mut r = Rig::new();
    r.clicked_upper(1.3, 1.0, |u| Sel::Opening(u.door));
}

/// The cut goes on hiding the other near walls, and hides the selected one again once deselected.
#[test]
fn game_the_cut_keeps_only_the_selected_wall() {
    let mut r = Rig::new();
    r.clicked_upper(5.0, 1.5, |u| Sel::Wall(u.wall));
    let kept = r.a.ed.selection[0];
    let others =
        r.a.view
            .nav
            .auto_hidden
            .iter()
            .filter(|s| matches!(s, Sel::Wall(_)))
            .count();
    r.a.ed.selection.clear();
    r.settle(10);
    let now =
        r.a.view
            .nav
            .auto_hidden
            .iter()
            .filter(|s| matches!(s, Sel::Wall(_)))
            .count();
    assert!(
        r.a.view.nav.auto_hidden.contains(&kept),
        "deselected, the near wall is cut again"
    );
    assert_eq!(now, others + 1);
}

/// A guard, not a proof of the repair: a floor of another storey seen past its walls is selected.
#[test]
fn game_a_click_on_a_floor_of_another_storey_selects_that_floor() {
    let mut r = Rig::new();
    // a little above the level: an f32 hit just under it would name the storey below
    let at = r.screen(W / 2.0, D / 2.0, H + 0.02);
    r.click(at);
    assert_eq!(r.a.ed.selection, vec![Sel::Slab(r.slab)]);
}

/// A guard: a hidden wall of the active storey does not catch the click meant for what is behind.
#[test]
fn game_a_hidden_wall_does_not_take_the_click() {
    let mut r = Rig::new();
    r.a.ed.set_level(r.upper);
    r.settle(40);
    let (k, at) = r.on_near(5.0, 1.5);
    let near = r.walls[k].wall;
    assert!(
        r.a.view.nav.auto_hidden.contains(&Sel::Wall(near)),
        "the near wall is cut"
    );
    r.click(at);
    assert!(
        !r.a.ed.selection.contains(&Sel::Wall(near)),
        "{:?}",
        r.a.ed.selection
    );
}
