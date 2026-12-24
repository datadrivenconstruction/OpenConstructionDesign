// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One continuous session of a user who corrects a building by hand, on real egui pointer and
//! key events (press, moves and release frame by frame) in the whole app with its first-start
//! settings: freehand room with a shaky hand, a click on a wall, a move, a stretch, the 3D
//! view, undo step by step, save and reopen. Every stage collects its faults; the test asserts
//! once at the end, so one run shows every broken point.
use crate::editor::{Editor, Sel};
use crate::grips::{Kind, Role};
use crate::shell::EditorApp;
use crate::wall_tool::Mode;
use ddc_geom::{v2, V2};
use egui::{Event, Key, Modifiers, PointerButton, Pos2};

type Snap = Vec<(i64, V2, V2)>;

/// The mouse scheme is process-wide: one session at a time, and the scheme goes back to the default.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Scheme;
impl Drop for Scheme {
    fn drop(&mut self) {
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    }
}

struct Hand {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    size: (f32, f32),
    rng: u64,
    faults: Vec<String>,
    notes: Vec<String>,
    /// Walls after each action, with the undo depth they stand at.
    snaps: Vec<(usize, Snap)>,
}

impl Hand {
    fn new(size: (f32, f32)) -> Hand {
        Hand::with(size, Editor::new_as_app().unwrap())
    }

    fn with(size: (f32, f32), ed: Editor) -> Hand {
        crate::layout_contract::own_folder();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut h = Hand { a, ctx, t: 1.0, size, rng: 0x9E37_79B9, faults: vec![], notes: vec![], snaps: vec![] };
        h.settle(8);
        h
    }

    fn frame_m(&mut self, events: Vec<Event>, mods: Modifiers) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(self.size.0, self.size.1))),
            time: Some(self.t),
            modifiers: mods,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.frame_m(events, Modifiers::NONE);
    }

    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(vec![]);
        }
    }

    /// A pseudo-random number in -1..1 (the same on every machine).
    fn shake(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.rng >> 33) as f32 / (1u64 << 31) as f32) * 2.0 - 1.0
    }

    fn fault(&mut self, s: String) {
        self.faults.push(s);
    }

    fn note(&mut self, s: String) {
        self.notes.push(s);
    }

    fn sx(&self, w: V2) -> Pos2 {
        self.a.plan.screen_of(w).expect("the plan was drawn")
    }

    fn btn(p: Pos2, b: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: b, pressed, modifiers: Modifiers::NONE }
    }

    /// The hand goes from `from` to `to` in `n` frames and shakes by up to `amp` px on the way.
    fn path(&mut self, from: Pos2, to: Pos2, n: usize, amp: f32) -> Vec<Pos2> {
        (1..=n)
            .map(|k| {
                let f = k as f32 / n as f32;
                let (jx, jy) = if k == n { (0.0, 0.0) } else { (self.shake() * amp, self.shake() * amp) };
                from + (to - from) * f + egui::vec2(jx, jy)
            })
            .collect()
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![Self::btn(p, PointerButton::Primary, true)]);
        self.frame(vec![Self::btn(p, PointerButton::Primary, false)]);
        self.settle(3);
    }

    fn click_m(&mut self, p: Pos2, mods: Modifiers) {
        self.frame_m(vec![Event::PointerMoved(p)], mods);
        self.frame_m(vec![Self::btn(p, PointerButton::Primary, true)], mods);
        self.frame_m(vec![Self::btn(p, PointerButton::Primary, false)], mods);
        self.settle(3);
    }

    /// Press at `from`, move frame by frame along a shaky line to `to`, release.
    fn drag(&mut self, from: Pos2, to: Pos2, button: PointerButton, mods: Modifiers, amp: f32) {
        self.frame_m(vec![Event::PointerMoved(from)], mods);
        self.frame_m(vec![Self::btn(from, button, true)], mods);
        let steps = self.path(from, to, 10, amp);
        for p in steps {
            self.frame_m(vec![Event::PointerMoved(p)], mods);
        }
        self.frame_m(vec![Self::btn(to, button, false)], mods);
        self.settle(3);
    }

    fn key(&mut self, k: Key, mods: Modifiers) {
        let ev = |pressed| Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers: mods };
        self.frame_m(vec![ev(true)], mods);
        self.frame_m(vec![ev(false)], mods);
        self.settle(3);
    }

    fn walls(&self) -> Snap {
        self.a.ed.walls.iter().map(|w| (w.id, w.a, w.b)).collect()
    }

    fn depth(&self) -> usize {
        self.a.ed.undo_depth()
    }

    fn record(&mut self) {
        let s = (self.depth(), self.walls());
        self.snaps.push(s);
    }

    fn canvas(&self) -> egui::Rect {
        self.a.plan.b.rect.unwrap_or_else(|| self.ctx.available_rect())
    }

    /// Is something above the canvas (window, pop-up) at `p`?
    fn covered(&self, p: Pos2) -> bool {
        self.ctx.layer_id_at(p).is_some_and(|l| l.order != egui::Order::Background)
    }

    fn cam(&self) -> [f32; 6] {
        let c = &self.a.view.camera;
        [c.yaw, c.pitch, c.distance, c.target.x, c.target.y, c.target.z]
    }
}

fn deg(a: V2, b: V2) -> f64 {
    (b - a).y.atan2((b - a).x).to_degrees()
}

/// Distance of an angle from the nearest multiple of `step` degrees.
fn off_step(d: f64, step: f64) -> f64 {
    ((d / step).round() * step - d).abs()
}

fn same(a: V2, b: V2) -> bool {
    (a - b).len() < 1e-6
}

fn session(size: (f32, f32)) {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _s = Scheme;
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    let mut h = Hand::new(size);
    let tag = format!("{}x{}", size.0, size.1);

    // ---- the mouse scheme of a first start is the professional one
    if crate::nav_scheme::current() != crate::nav_scheme::Scheme::Pro {
        h.fault(format!("{tag}: the first-start mouse scheme is {:?}, not the professional one", crate::nav_scheme::current()));
    }

    // ---- first start: the plan is drawn, the canvas share of the window is measured
    let cv = h.canvas();
    let share = cv.width() * cv.height() / (size.0 * size.1);
    h.note(format!("{tag}: canvas {cv:?} = {:.0}% of the window", share * 100.0));
    if cv.width() < 100.0 || cv.height() < 100.0 {
        h.fault(format!("{tag}: no usable canvas at the start: {cv:?}"));
    }

    // ---- 1. a room drawn freehand with a shaky hand
    h.a.run("arch.wall");
    h.settle(3);
    if h.a.ed.wall_mode() != Mode::Polyline {
        h.fault(format!("{tag}: the wall command did not arm the wall tool"));
    }
    let c = h.a.plan.center;
    let corners = [v2(-2.5, -1.75), v2(2.5, -1.75), v2(2.5, 1.75), v2(-2.5, 1.75), v2(-2.5, -1.75)];
    let mut at = h.sx(c + corners[0]);
    let first = at + egui::vec2(h.shake() * 3.0, h.shake() * 3.0);
    h.click(first);
    at = first;
    for k in 1..corners.len() {
        let to = h.sx(c + corners[k]) + egui::vec2(h.shake() * 3.0, h.shake() * 3.0);
        let steps = h.path(at, to, 8, 4.0);
        for p in steps {
            h.frame(vec![Event::PointerMoved(p)]);
        }
        h.click(to);
        at = to;
    }
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.record();
    let w = h.walls();
    if w.len() != 4 {
        h.fault(format!("{tag}: the room has {} walls, not 4: {w:?}", w.len()));
    }
    for (id, a, b) in &w {
        let d = deg(*a, *b);
        if off_step(d, 15.0) > 1e-6 {
            h.fault(format!("{tag}: wall {id} stands at {d:.4} deg: not on the 15 degree step"));
        }
        if off_step(d, 90.0) > 1e-6 {
            h.fault(format!("{tag}: wall {id} stands at {d:.4} deg: the right angle did not win"));
        }
    }
    for i in 0..w.len() {
        let (n, m) = (&w[i], &w[(i + 1) % w.len()]);
        if !same(n.2, m.1) {
            h.fault(format!("{tag}: wall {} ends at {:?}, wall {} starts at {:?}: not joined", n.0, n.2, m.0, m.1));
        }
    }
    // one drawn chain is one gesture, so one undo step
    if h.depth() != 1 {
        h.fault(format!("{tag}: the chain of {} walls took {} undo steps", w.len(), h.depth()));
    }
    if w.len() != 4 {
        finish(h, &tag);
        return;
    }

    // ---- 2. a click on a wall: selected, nothing covers it or the canvas centre
    if h.a.ed.wall_mode() != Mode::Select {
        h.note(format!("{tag}: the wall tool stays armed after Escape (mode {:?})", h.a.ed.wall_mode()));
        h.a.ed.set_mode(Mode::Select);
        h.settle(3);
    }
    let (id0, a0, b0) = w[0];
    let mid = |a: V2, b: V2| (a + b) * 0.5;
    let p = h.sx(mid(a0, b0)) + egui::vec2(2.0, 3.0);
    let d0 = h.depth();
    h.click(p);
    if !(h.a.ed.selection.len() == 1 && h.a.ed.selection.contains(&Sel::Wall(id0))) {
        h.fault(format!("{tag}: a click on wall {id0} selected {:?}", h.a.ed.selection));
    }
    if h.depth() != d0 || h.walls() != w {
        h.fault(format!("{tag}: a click changed the model or the undo stack"));
    }
    let cv = h.canvas();
    for (what, q) in [
        ("the wall middle", h.sx(mid(a0, b0))),
        ("the wall start", h.sx(a0)),
        ("the wall end", h.sx(b0)),
        ("the canvas centre", cv.center()),
    ] {
        if h.covered(q) {
            h.fault(format!("{tag}: {what} {q:?} is covered by a window or bar after selecting"));
        }
        if !cv.expand(1.0).contains(q) {
            h.fault(format!("{tag}: {what} {q:?} is outside the canvas {cv:?}"));
        }
    }
    // panels: tree on one side, properties on the other
    let pr = h.ctx.available_rect();
    h.note(format!("{tag}: free rect after selecting {pr:?}, canvas {cv:?}"));
    if cv.min.x < 40.0 || cv.max.x > size.0 - 40.0 {
        h.fault(format!("{tag}: canvas {cv:?} leaves no panel on one of the sides: the default layout is not tree-left/properties-right"));
    }

    // ---- 3. move the wall by its grip: direction and joints stay
    let before = h.walls();
    let d0 = h.depth();
    let grip = crate::grips::visible(&h.a.ed)
        .into_iter()
        .find(|g| g.kind == Kind::Wall && g.id == id0 && g.role == Role::Move);
    match grip {
        None => h.fault(format!("{tag}: the selected wall shows no move grip")),
        Some(g) => {
            let from = h.sx(g.pos);
            let to = h.sx(g.pos + v2(0.0, 0.9)) + egui::vec2(h.shake() * 3.0, 0.0);
            h.drag(from, to, PointerButton::Primary, Modifiers::NONE, 3.0);
            let after = h.walls();
            let (_, a1, b1) = after[0];
            if (deg(a1, b1) - deg(a0, b0)).abs() > 1e-9 {
                h.fault(format!("{tag}: the moved wall turned from {:.4} to {:.4} deg", deg(a0, b0), deg(a1, b1)));
            }
            if (a1.y - a0.y) < 0.5 || (a1.y - a0.y) > 1.3 {
                h.fault(format!("{tag}: the wall moved by {:.3} m, the hand asked ~0.9", a1.y - a0.y));
            }
            for i in 0..after.len() {
                let (n, m) = (&after[i], &after[(i + 1) % after.len()]);
                if !same(n.2, m.1) {
                    h.fault(format!("{tag}: after the move wall {} and {} are not joined", n.0, m.0));
                }
                if off_step(deg(n.1, n.2), 15.0) > 1e-6 {
                    h.fault(format!("{tag}: after the move wall {} is at {:.4} deg", n.0, deg(n.1, n.2)));
                }
            }
            if after[1].1 == before[1].1 && after[3].2 == before[3].2 {
                h.fault(format!("{tag}: the wall moved alone, the joined walls did not follow"));
            }
            if h.depth() != d0 + 1 {
                h.fault(format!("{tag}: a move took {} undo steps", h.depth() as i64 - d0 as i64));
            }
            h.record();
        }
    }

    // ---- 4. stretch the end of the right wall with a sideways-shaking hand
    let w = h.walls();
    let (id1, a1, b1) = w[1];
    let p = h.sx(mid(a1, b1)) + egui::vec2(2.0, 0.0);
    h.click(p);
    let d0 = h.depth();
    let grip = crate::grips::visible(&h.a.ed)
        .into_iter()
        .find(|g| g.kind == Kind::Wall && g.id == id1 && g.role == Role::End(1));
    match grip {
        None => h.fault(format!("{tag}: the selected wall {id1} shows no end grip")),
        Some(g) => {
            let from = h.sx(g.pos);
            let to = h.sx(g.pos + v2(0.0, 0.8)) + egui::vec2(9.0, 0.0);
            h.drag(from, to, PointerButton::Primary, Modifiers::NONE, 5.0);
            let after = h.walls();
            let (_, a2, b2) = after[1];
            if (deg(a2, b2) - deg(a1, b1)).abs() > 1e-6 {
                h.fault(format!("{tag}: a stretched wall turned from {:.4} to {:.4} deg", deg(a1, b1), deg(a2, b2)));
            }
            if !same(after[1].2, after[2].1) {
                h.fault(format!("{tag}: after the stretch the walls {} and {} are not joined", after[1].0, after[2].0));
            }
            if (b2 - b1).len() < 0.3 {
                h.fault(format!("{tag}: the end moved only {:.3} m", (b2 - b1).len()));
            }
            if h.depth() != d0 + 1 {
                h.fault(format!("{tag}: a stretch took {} undo steps", h.depth() as i64 - d0 as i64));
            }
            h.record();
        }
    }

    // ---- 4b. walls drawn onto a vertex, beside it, and with Shift (points 3 and 4)
    let (mut vtx_ok, mut odd_ok) = (false, false);
    {
        h.a.run("arch.wall");
        h.settle(3);
        let c = h.a.plan.center;
        let vtx = h.walls()[0].1;
        let n0 = h.walls().len();
        // (a) the cursor exactly on a vertex: the wall ends on it whatever its angle
        let s1 = h.sx(c + v2(-6.0, -3.0));
        h.click(s1);
        let on = h.sx(vtx);
        for p in h.path(s1, on, 8, 2.0) {
            h.frame(vec![Event::PointerMoved(p)]);
        }
        h.click(on);
        h.key(Key::Escape, Modifiers::NONE);
        let w = h.walls();
        if w.len() != n0 + 1 {
            h.fault(format!("{tag}: the wall onto a vertex was not made ({} walls, had {n0})", w.len()));
        } else {
            let e = w[n0].2;
            vtx_ok = same(e, vtx);
            if !vtx_ok {
                h.fault(format!("{tag}: a cursor on the vertex {vtx:?} ended the wall at {e:?}"));
            }
            h.record();
        }
        // (b) the cursor 25 px beside the vertex: the wall does not jump to it
        let n1 = h.walls().len();
        let s2 = h.sx(c + v2(-6.0, -3.5));
        h.click(s2);
        let beside = on + egui::vec2(-25.0, -25.0);
        for p in h.path(s2, beside, 8, 2.0) {
            h.frame(vec![Event::PointerMoved(p)]);
        }
        h.click(beside);
        h.key(Key::Escape, Modifiers::NONE);
        let w = h.walls();
        if w.len() == n1 + 1 && same(w[n1].2, vtx) {
            h.fault(format!("{tag}: a cursor 25 px beside the vertex still jumped onto it"));
        }
        if w.len() == n1 + 1 {
            h.record();
        }
        // (c) Shift: a deliberate angle of 37 degrees stays 37 degrees
        let n2 = h.walls().len();
        let a37 = h.sx(c + v2(-6.0, 0.0));
        h.click(a37);
        let r = 3.0 * h.a.plan.scale as f32;
        let t37 = a37 + egui::vec2(r * 37f32.to_radians().cos(), -r * 37f32.to_radians().sin());
        for p in h.path(a37, t37, 8, 1.0) {
            h.frame_m(vec![Event::PointerMoved(p)], Modifiers::SHIFT);
        }
        h.click_m(t37, Modifiers::SHIFT);
        h.key(Key::Escape, Modifiers::NONE);
        let w = h.walls();
        if w.len() == n2 + 1 {
            let d = deg(w[n2].1, w[n2].2);
            odd_ok = (d - 37.0).abs() < 1.5;
            if !odd_ok {
                h.fault(format!("{tag}: Shift + a 37 degree hand gave {d:.3} degrees"));
            }
            h.record();
        } else {
            h.fault(format!("{tag}: the Shift wall was not made"));
        }
        h.note(format!("{tag}: vertex-on {vtx_ok}, odd angle with Shift {odd_ok}"));
        h.a.ed.set_mode(Mode::Select);
        h.settle(3);
    }
    let (_, _) = (vtx_ok, odd_ok);

    // ---- 5. 3D: orbit and pan, left drags never turn the model, a frame selects
    let final_walls = h.walls();
    h.a.run("view.3d");
    h.settle(40);
    if !h.a.view3d {
        h.fault(format!("{tag}: the 3D view did not open"));
    } else {
        let r = h.ctx.available_rect();
        let from = r.min + egui::vec2(40.0, 40.0);
        let to = r.min + egui::vec2(r.width() * 0.6, r.height() * 0.5);
        let cam0 = h.cam();
        h.a.ed.set_mode(Mode::Select);
        h.settle(3);
        h.drag(from, to, PointerButton::Primary, Modifiers::NONE, 3.0);
        if h.cam() != cam0 {
            h.fault(format!("{tag}: a left drag in 3D changed the camera {cam0:?} -> {:?}", h.cam()));
        }
        if h.walls() != final_walls {
            h.fault(format!("{tag}: a left drag in 3D changed the walls"));
        }
        let c1 = h.cam();
        h.drag(r.center(), r.center() + egui::vec2(90.0, 40.0), PointerButton::Middle, Modifiers::NONE, 2.0);
        if h.cam() == c1 {
            h.fault(format!("{tag}: the middle drag did not pan"));
        }
        let c2 = h.cam();
        h.drag(r.center(), r.center() + egui::vec2(90.0, 40.0), PointerButton::Middle, Modifiers::SHIFT, 2.0);
        if h.cam()[0] == c2[0] && h.cam()[1] == c2[1] {
            h.fault(format!("{tag}: Shift + middle drag did not orbit"));
        }
        h.a.run("view.3d");
        h.settle(10);
    }
    if h.walls() != final_walls || h.depth() != h.snaps.last().map_or(0, |s| s.0) {
        h.fault(format!("{tag}: the 3D session changed the model or the undo stack"));
    }

    // ---- 6. save and reopen
    let path = std::env::temp_dir().join(format!("hand_accept_{}_{}.ddc", std::process::id(), size.0 as u32));
    let _ = std::fs::remove_file(&path);
    match h.a.ed.model.backup_to(&path) {
        Err(e) => h.fault(format!("{tag}: save failed: {e}")),
        Ok(()) => match ddc_model::Model::open(path.to_str().unwrap()).and_then(|m| {
            let mut ed = Editor::new_in_memory()?;
            ed.replace_model(m)?;
            Ok(ed)
        }) {
            Err(e) => h.fault(format!("{tag}: reopen failed: {e}")),
            Ok(ed) => {
                let back: Snap = ed.walls.iter().map(|w| (w.id, w.a, w.b)).collect();
                let ok = back.len() == final_walls.len()
                    && back.iter().zip(&final_walls).all(|(x, y)| x.0 == y.0 && same(x.1, y.1) && same(x.2, y.2));
                if !ok {
                    h.fault(format!("{tag}: the reopened walls differ: {back:?} vs {final_walls:?}"));
                }
            }
        },
    }
    let _ = std::fs::remove_file(&path);

    // ---- 7. undo everything with the keyboard, one step per press
    let snaps = h.snaps.clone();
    let mut depth = h.depth();
    let mut guard = 0;
    while depth > 0 && guard < 40 {
        guard += 1;
        h.a.ed.set_mode(Mode::Select);
        h.key(Key::Z, Modifiers::COMMAND);
        let now = h.depth();
        if now + 1 != depth {
            h.fault(format!("{tag}: Ctrl+Z took the depth from {depth} to {now}"));
            break;
        }
        depth = now;
        let want = snaps.iter().rev().find(|s| s.0 == depth).map(|s| s.1.clone());
        if let Some(want) = want {
            if h.walls() != want {
                h.fault(format!("{tag}: after undo to depth {depth} the walls are not the recorded ones"));
            }
        }
    }
    if !h.a.ed.walls.is_empty() {
        h.fault(format!("{tag}: {} walls left after undoing everything", h.a.ed.walls.len()));
    }
    finish(h, &tag);
}

fn finish(h: Hand, tag: &str) {
    for n in &h.notes {
        eprintln!("NOTE {n}");
    }
    assert!(h.faults.is_empty(), "{tag}: {} faults:\n{}", h.faults.len(), h.faults.join("\n"));
}

#[test]
fn hand_session_1366() {
    session((1366.0, 768.0));
}

#[test]
fn hand_session_1920() {
    session((1920.0, 1080.0));
}

/// A room with a door and its tag, from the fixture of the annotation tests, then by hand: drag
/// the tag (one undo step), slide the door by its grip (one undo step), undo both.
fn tag_and_door(size: (f32, f32)) {
    use crate::modify_tools::ann_edit::tests::{head, now, room_with_tag};
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _s = Scheme;
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    let tag = format!("{}x{}", size.0, size.1);
    let mut ed = Editor::new_as_app().unwrap();
    let (door, tag_id) = room_with_tag(&mut ed);
    let mut h = Hand::with(size, ed);
    h.a.plan.center = v2(3.0, 2.0);
    h.a.plan.scale = 80.0;
    h.settle(8);
    let along = |h: &Hand| -> f64 {
        h.a.ed.model.sql().query_row("SELECT along FROM opening WHERE id=?1", [door], |r| r.get::<_, f64>(0)).unwrap()
    };

    // ---- 9. the tag moves with a shaky hand, once, and Ctrl+Z puts it back
    let t0 = now(&h.a.ed, tag_id);
    let (h0, d0) = (head(&t0), h.depth());
    let from = h.sx(h0);
    let to = from + egui::vec2(60.0, 35.0);
    h.drag(from, to, PointerButton::Primary, Modifiers::NONE, 3.0);
    let t1 = now(&h.a.ed, tag_id);
    let moved = head(&t1) - h0;
    if (moved.x - 60.0 / 80.0).abs() > 0.2 || (moved.y + 35.0 / 80.0).abs() > 0.2 {
        h.fault(format!("{tag}: the tag moved by {moved:?} m, the hand asked for (0.75, -0.44)"));
    }
    if !t1.hand {
        h.fault(format!("{tag}: a dragged tag is not marked as placed by hand"));
    }
    if h.depth() != d0 + 1 {
        h.fault(format!("{tag}: the tag drag took {} undo steps", h.depth() as i64 - d0 as i64));
    }

    // ---- 12. the door slides by its grip along the wall, once
    let wall0 = h.a.ed.walls[0].id;
    let (c, a0, d1) = (h.sx(v2(2.45, 0.0)), along(&h), h.depth());
    h.click(c);
    if !h.a.ed.selection.contains(&Sel::Opening(door)) {
        h.fault(format!("{tag}: a click on the door selected {:?}", h.a.ed.selection));
    }
    let grip = crate::grips::visible(&h.a.ed)
        .into_iter()
        .find(|g| g.kind == Kind::Opening && g.id == door && g.role == Role::Move);
    match grip {
        None => h.fault(format!("{tag}: the selected door shows no move grip")),
        Some(g) => {
            let from = h.sx(g.pos);
            h.drag(from, from + egui::vec2(64.0, 2.0), PointerButton::Primary, Modifiers::NONE, 2.0);
            let a1 = along(&h);
            if (a1 - a0 - 0.8).abs() > 0.25 {
                h.fault(format!("{tag}: the door moved by {:.3} m, the hand asked for 0.8", a1 - a0));
            }
            if h.depth() != d1 + 1 {
                h.fault(format!("{tag}: the door slide took {} undo steps", h.depth() as i64 - d1 as i64));
            }
            if h.a.ed.walls[0].id != wall0 || h.a.ed.walls.len() != 4 {
                h.fault(format!("{tag}: sliding the door changed the walls"));
            }
        }
    }
    // ---- both undone with the keyboard
    h.a.ed.set_mode(Mode::Select);
    for _ in 0..2 {
        h.key(Key::Z, Modifiers::COMMAND);
    }
    if (along(&h) - a0).abs() > 1e-9 || (head(&now(&h.a.ed, tag_id)) - h0).len() > 1e-9 || h.depth() != d0 {
        h.fault(format!("{tag}: two Ctrl+Z did not bring back the door and the tag (depth {} want {d0})", h.depth()));
    }
    finish(h, &tag);
}

/// The game scheme in 3D: weaker perspective than the professional one, the right button orbits,
/// the left drag never turns the model.
fn game_scheme(size: (f32, f32)) {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _s = Scheme;
    let tag = format!("{}x{} game", size.0, size.1);
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    let mut h = Hand::new(size);
    crate::modify_tools::tests::walls(
        &mut h.a.ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))],
    );
    h.a.ed.set_mode(Mode::Select);
    h.a.run("view.3d");
    h.settle(40);
    if !h.a.view3d {
        h.fault(format!("{tag}: the 3D view did not open"));
        finish(h, &tag);
        return;
    }
    let fov_pro = h.a.view.camera.fov_y;
    // as Settings does it: the preferences are what every frame takes the scheme from
    h.a.prefs.nav_scheme = crate::nav_scheme::Scheme::Game;
    h.settle(40);
    let fov_game = h.a.view.camera.fov_y;
    if fov_game >= fov_pro - 0.01 {
        h.fault(format!("{tag}: the game lens {fov_game:.3} is not weaker than the professional {fov_pro:.3}"));
    }
    let r = h.ctx.available_rect();
    let (a, b) = (r.center(), r.center() + egui::vec2(80.0, 30.0));
    let cam0 = h.cam();
    h.drag(a, b, PointerButton::Primary, Modifiers::NONE, 2.0);
    if h.cam() != cam0 {
        h.fault(format!("{tag}: a left drag turned the camera"));
    }
    h.drag(a, b, PointerButton::Secondary, Modifiers::NONE, 2.0);
    if h.cam()[0] == cam0[0] && h.cam()[1] == cam0[1] {
        h.fault(format!("{tag}: the right drag did not orbit"));
    }
    h.note(format!("{tag}: walls taken off the screen by the game scheme: {}", h.a.view.nav.auto_hidden.len()));
    finish(h, &tag);
}

#[test]
fn hand_tag_and_door_1366() {
    tag_and_door((1366.0, 768.0));
}

#[test]
fn hand_tag_and_door_1920() {
    tag_and_door((1920.0, 1080.0));
}

#[test]
fn hand_game_scheme_1366() {
    game_scheme((1366.0, 768.0));
}

/// A dimension placed by the dimension tool, then dragged by its line with a shaky hand: the line
/// follows by the distance dragged, once, and Ctrl+Z puts it back.
fn dimension_drag(size: (f32, f32)) {
    use crate::modify_tools::dims::{tool_for_tests, Attach, DimMode, DimOut};
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _s = Scheme;
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    let tag = format!("{}x{}", size.0, size.1);
    let mut ed = Editor::new_as_app().unwrap();
    crate::modify_tools::tests::walls(
        &mut ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))],
    );
    ed.set_mode(Mode::Select);
    let mut t = tool_for_tests(DimMode::Linear);
    t.attach = Attach::Axis;
    let lv = ed.level;
    for p in [v2(0.3, 0.0), v2(5.7, 0.0)] {
        let _ = t.click(&mut ed, p, 0.15);
    }
    let placed = matches!(t.click(&mut ed, v2(3.0, -1.2), 0.15), DimOut::Done(_));
    let mut h = Hand::with(size, ed);
    h.a.plan.center = v2(3.0, 1.0);
    h.a.plan.scale = 60.0;
    h.settle(8);
    if !placed || h.a.ed.model.dims(lv).unwrap().is_empty() {
        h.fault(format!("{tag}: the dimension fixture was not placed"));
        finish(h, &tag);
        return;
    }
    let off = |h: &Hand| h.a.ed.model.dims(lv).unwrap()[0].spec.offset;
    let (o0, d0) = (off(&h), h.depth());
    let from = h.sx(v2(3.0, -1.2));
    h.drag(from, from + egui::vec2(0.0, -30.0), PointerButton::Primary, Modifiers::NONE, 3.0);
    let o1 = off(&h);
    if ((o1 - o0).abs() - 0.5).abs() > 0.2 {
        h.fault(format!("{tag}: the dimension line moved by {:.3} m, the hand asked for 0.5", (o1 - o0).abs()));
    }
    if h.depth() != d0 + 1 {
        h.fault(format!("{tag}: the dimension drag took {} undo steps", h.depth() as i64 - d0 as i64));
    }
    if h.a.ed.model.dims(lv).unwrap()[0].geom.value() < 5.9 {
        h.fault(format!("{tag}: the measured value changed"));
    }
    h.a.ed.set_mode(Mode::Select);
    h.key(Key::Z, Modifiers::COMMAND);
    if (off(&h) - o0).abs() > 1e-9 || h.depth() != d0 {
        h.fault(format!("{tag}: Ctrl+Z did not bring the dimension line back"));
    }
    finish(h, &tag);
}

#[test]
fn hand_dimension_1366() {
    dimension_drag((1366.0, 768.0));
}

#[test]
fn hand_dimension_1920() {
    dimension_drag((1920.0, 1080.0));
}

/// Wall-top height at length `u` of a trimmed top profile (u, z).
fn top_at(top: &[(f64, f64)], u: f64) -> f64 {
    top.windows(2)
        .find(|w| u >= w[0].0 - 1e-9 && u <= w[1].0 + 1e-9 && w[1].0 - w[0].0 > 1e-9)
        .map_or_else(
            || top.last().map_or(0.0, |p| p.1),
            |w| w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0),
        )
}

/// Every straight wall that stands under `roof` must reach its underside (nothing above it,
/// no gap over 5 cm), measured against the roof geometry itself, not against the wall rule.
fn trim_faults(ed: &Editor, roof: i64, what: &str) -> Vec<String> {
    let g = ed.model.roof_geometry(roof).unwrap();
    // the geometry holds the level and the offset already
    let under = |p: V2| g.underside_at(p, 0.2);
    let rows: Vec<(i64, f64, f64, f64, f64, f64)> = {
        let mut st = ed
            .model
            .sql()
            .prepare("SELECT w.id,w.ax,w.ay,w.bx,w.by,l.elevation + w.base_offset FROM wall w JOIN level l ON l.id=w.level")
            .unwrap();
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        v
    };
    let mut out = vec![];
    for (id, ax, ay, bx, by, wb) in rows {
        let (a, b) = (v2(ax, ay), v2(bx, by));
        let len = (b - a).len();
        if len < 1e-6 {
            continue;
        }
        let pt = |u: f64| a + (b - a) * (u / len);
        let us: Vec<f64> = (0..=((len / 0.1).floor() as usize)).map(|i| i as f64 * 0.1).collect();
        let seen = us.iter().filter(|&&u| under(pt(u)).is_some()).count();
        if seen * 10 < us.len() * 7 {
            continue;
        }
        let Some(top) = ed.model.wall_top_profile(id).unwrap() else {
            out.push(format!("{what}: wall {id} stands under the roof and has no trimmed top"));
            continue;
        };
        for &u in &us {
            let Some(z) = under(pt(u)) else { continue };
            let wz = wb + top_at(&top, u);
            let near: Vec<f64> = [1e-3, -1e-3].iter().filter_map(|d| under(pt(u + d))).collect();
            let lo = near.iter().cloned().fold(z, f64::min);
            let hi = near.iter().cloned().fold(z, f64::max);
            if wz > hi + 5e-3 {
                out.push(format!("{what}: wall {id} pokes through the roof at u={u:.1} by {:.3} m", wz - hi));
                break;
            }
            if lo - wz > 0.05 {
                out.push(format!("{what}: wall {id} stops {:.3} m short of the roof at u={u:.1}", lo - wz));
                break;
            }
        }
    }
    out
}

/// A room under a hipped roof whose eaves lie 0.5 m outside the walls, then by hand: select the
/// roof by its edge, drag the east eave edge out by 1 m, drag a corner; each drag is one undo
/// step, the roof changes in the model, the walls under it stay trimmed to its underside (the
/// east wall rises by the run times the slope), two Ctrl+Z bring everything back.
fn roof_edge_drag(size: (f32, f32)) {
    use crate::editor::structx::ROOF_CODE;
    use ddc_model::{LayerSpec, RoofKind, RoofSpec};
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _s = Scheme;
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    let tag = format!("{}x{} roof", size.0, size.1);
    let mut ed = Editor::new_as_app().unwrap();
    crate::modify_tools::tests::walls(
        &mut ed,
        &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))],
    );
    let layer = [LayerSpec { material: "c".into(), thickness: 0.2 }];
    let st = ed.model.add_slab_type("S hand roof", &layer).unwrap();
    let ring = vec![(-0.5, -0.5), (6.5, -0.5), (6.5, 4.5), (-0.5, 4.5)];
    let roof = ed
        .model
        .add_roof(&RoofSpec {
            level: ed.level,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.2,
            kind: RoofKind::Footprint { ring: ring.clone(), slopes: vec![Some(30.0); 4], mansard: None },
        })
        .unwrap();
    ed.reload().unwrap();
    ed.set_mode(Mode::Select);
    let mut h = Hand::with(size, ed);
    h.a.plan.center = v2(3.0, 2.0);
    h.a.plan.scale = 50.0;
    h.settle(8);
    let ring_of = |h: &Hand| -> (Vec<(f64, f64)>, Vec<Option<f64>>) {
        match h.a.ed.model.roof(roof).unwrap().kind {
            RoofKind::Footprint { ring, slopes, .. } => (ring, slopes),
            _ => panic!("the roof is not a footprint roof"),
        }
    };
    let wall_at = |h: &Hand, x: f64, y: f64| -> i64 {
        h.walls()
            .iter()
            .find(|w| ((w.1.x + w.2.x) / 2.0 - x).abs() < 1e-6 && ((w.1.y + w.2.y) / 2.0 - y).abs() < 1e-6)
            .expect("the wall of the fixture")
            .0
    };
    let (east, west, south) = (wall_at(&h, 6.0, 2.0), wall_at(&h, 0.0, 2.0), wall_at(&h, 3.0, 0.0));
    let mid_top = |h: &Hand, w: i64| -> f64 {
        let top = h.a.ed.model.wall_top_profile(w).unwrap().unwrap_or_default();
        top_at(&top, if w == east || w == west { 2.0 } else { 3.0 })
    };
    let (e0, w0, s0) = (mid_top(&h, east), mid_top(&h, west), mid_top(&h, south));
    for f in trim_faults(&h.a.ed, roof, &format!("{tag}: fixture")) {
        h.fault(f);
    }
    if e0 <= 0.0 {
        h.fault(format!("{tag}: fixture: the east wall has no trimmed top (z {e0})"));
    }

    // ---- the roof is picked by a click on its edge
    let p = h.sx(v2(3.0, -0.5));
    if h.covered(p) {
        h.fault(format!("{tag}: the roof edge at {p:?} lies under a window"));
    }
    h.click(p);
    if h.a.ed.selection != vec![Sel::Ext(ROOF_CODE, roof)] {
        h.fault(format!("{tag}: a click on the roof edge selected {:?}", h.a.ed.selection));
        finish(h, &tag);
        return;
    }
    let find = |h: &Hand, role: Role| {
        crate::grips::visible(&h.a.ed).into_iter().find(|g| g.kind == Kind::Roof && g.id == roof && g.role == role)
    };

    // ---- 1. the east eave edge, out by 1 m
    let d0 = h.depth();
    match find(&h, Role::Edge(1)) {
        None => h.fault(format!("{tag}: the selected roof shows no grip on its east edge")),
        Some(g) => {
            let from = h.sx(g.pos);
            h.drag(from, h.sx(g.pos + v2(1.0, 0.0)), PointerButton::Primary, Modifiers::NONE, 3.0);
            let (r1, slopes) = ring_of(&h);
            let s = r1[1].0 - ring[1].0;
            if !(0.8..=1.2).contains(&s) {
                h.fault(format!("{tag}: the east edge moved by {s:.3} m, the hand asked for 1"));
            }
            if (r1[2].0 - r1[1].0).abs() > 1e-9 || r1[2].1 != ring[2].1 || r1[1].1 != ring[1].1 {
                h.fault(format!("{tag}: the east edge did not stay parallel: {:?} {:?}", r1[1], r1[2]));
            }
            if r1[0] != ring[0] || r1[3] != ring[3] {
                h.fault(format!("{tag}: the far corners moved with the east edge"));
            }
            if slopes != vec![Some(30.0); 4] {
                h.fault(format!("{tag}: the edge drag changed the slopes: {slopes:?}"));
            }
            if h.depth() != d0 + 1 {
                h.fault(format!("{tag}: the edge drag took {} undo steps", h.depth() as i64 - d0 as i64));
            }
            let g = h.a.ed.model.roof_geometry(roof).unwrap();
            let xmax = g.faces.iter().flat_map(|f| f.pts.iter()).map(|q| q.x).fold(f64::MIN, f64::max);
            if (xmax - r1[1].0).abs() > 0.01 {
                h.fault(format!("{tag}: the roof body ends at x={xmax:.3}, its edge is at {:.3}", r1[1].0));
            }
            for f in trim_faults(&h.a.ed, roof, &format!("{tag}: after the edge drag")) {
                h.fault(f);
            }
            let rise = mid_top(&h, east) - e0;
            let want = s * 30f64.to_radians().tan();
            if (rise - want).abs() > 0.02 {
                h.fault(format!("{tag}: the east wall top rose by {rise:.3} m, run {s:.3} m at 30 deg wants {want:.3}"));
            }
            if (mid_top(&h, west) - w0).abs() > 1e-6 || (mid_top(&h, south) - s0).abs() > 1e-6 {
                h.fault(format!("{tag}: the edge drag changed walls away from that edge"));
            }
        }
    }

    // ---- 2. a corner, 0.8 m outwards
    let d1 = h.depth();
    let n0 = mid_top(&h, wall_at(&h, 3.0, 4.0));
    match find(&h, Role::Vertex(2)) {
        None => h.fault(format!("{tag}: the selected roof shows no corner grip")),
        Some(g) => {
            let before = ring_of(&h).0;
            h.drag(h.sx(g.pos), h.sx(g.pos + v2(0.0, 0.8)), PointerButton::Primary, Modifiers::NONE, 3.0);
            let after = ring_of(&h).0;
            if (after[2].1 - before[2].1 - 0.8).abs() > 0.3 || (after[2].0 - before[2].0).abs() > 0.3 {
                h.fault(format!("{tag}: the corner went from {:?} to {:?}, the hand asked for +0.8 in y", before[2], after[2]));
            }
            if after[0] != before[0] || after[1] != before[1] || after[3] != before[3] {
                h.fault(format!("{tag}: dragging one corner moved another"));
            }
            if h.depth() != d1 + 1 {
                h.fault(format!("{tag}: the corner drag took {} undo steps", h.depth() as i64 - d1 as i64));
            }
            for f in trim_faults(&h.a.ed, roof, &format!("{tag}: after the corner drag")) {
                h.fault(f);
            }
            if mid_top(&h, wall_at(&h, 3.0, 4.0)) - n0 < 0.05 {
                h.fault(format!("{tag}: the north wall top did not follow the corner pulled away from it"));
            }
        }
    }

    // ---- both undone with the keyboard
    h.a.ed.set_mode(Mode::Select);
    for _ in 0..2 {
        h.key(Key::Z, Modifiers::COMMAND);
    }
    if ring_of(&h).0 != ring || h.depth() != d0 {
        h.fault(format!("{tag}: two Ctrl+Z did not bring the roof back (depth {} want {d0})", h.depth()));
    }
    if (mid_top(&h, east) - e0).abs() > 1e-6 || (mid_top(&h, wall_at(&h, 3.0, 4.0)) - n0).abs() > 1e-6 {
        h.fault(format!("{tag}: the wall tops did not come back with the roof"));
    }
    finish(h, &tag);
}

#[test]
fn hand_roof_edge_1366() {
    roof_edge_drag((1366.0, 768.0));
}

#[test]
fn hand_roof_edge_1920() {
    roof_edge_drag((1920.0, 1080.0));
}

/// The left button in the 3D view of the whole app: a drag from an unselected wall frames and
/// moves nothing, a click picks, a drag from the selected wall moves it (one undo step), a drag
/// from the selected door slides it along its wall; the camera never turns.
fn drag_in_3d(size: (f32, f32)) {
    use ddc_render::glam::Vec3;
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let _s = Scheme;
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
    let tag = format!("{}x{} 3d", size.0, size.1);
    let mut ed = Editor::new_as_app().unwrap();
    crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0))]);
    ed.set_mode(Mode::Select);
    let wall = ed.walls[0].id;
    let spec = ddc_model::OpeningSpec { along: 1.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = ed.model.add_opening(wall, &spec).unwrap();
    ed.reload().unwrap();
    let mut h = Hand::with(size, ed);
    h.a.run("view.3d");
    h.settle(60);
    if !h.a.view3d {
        h.fault(format!("{tag}: the 3D view did not open"));
        finish(h, &tag);
        return;
    }
    let s3 = |h: &Hand, x: f32, y: f32, z: f32| h.a.view.screen_of(Vec3::new(x, y, z));
    let axis = |h: &Hand| -> (V2, V2) {
        h.a.ed
            .model
            .sql()
            .query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [wall], |r| {
                Ok((v2(r.get(0)?, r.get(1)?), v2(r.get(2)?, r.get(3)?)))
            })
            .unwrap()
    };
    let along = |h: &Hand| -> f64 {
        h.a.ed.model.sql().query_row("SELECT along FROM opening WHERE id=?1", [door], |r| r.get(0)).unwrap()
    };
    let (Some(on_wall), Some(wall_far), Some(on_door), Some(door_far)) =
        (s3(&h, 4.5, 0.0, 1.0), s3(&h, 4.5, 1.2, 1.0), s3(&h, 1.5, 0.0, 1.0), s3(&h, 3.0, 0.0, 1.0))
    else {
        h.fault(format!("{tag}: the wall is not on the screen after the view opened"));
        finish(h, &tag);
        return;
    };
    for p in [on_wall, on_door] {
        if h.covered(p) {
            h.fault(format!("{tag}: the point {p:?} on the model lies under a window"));
        }
    }
    let (cam0, ax0, d0) = (h.cam(), axis(&h), h.depth());

    // ---- a left drag from an unselected wall frames: nothing moves, the camera stays
    h.drag(on_wall, wall_far, PointerButton::Primary, Modifiers::NONE, 2.0);
    if axis(&h) != ax0 || h.depth() != d0 {
        h.fault(format!("{tag}: a drag from an unselected wall changed the model"));
    }
    if h.cam() != cam0 {
        h.fault(format!("{tag}: a left drag from an unselected wall turned the camera"));
    }

    // ---- click picks the wall, a drag from it moves it by the hand's distance, once
    h.a.ed.selection.clear();
    h.settle(2);
    h.click(on_wall);
    if !h.a.ed.selection.contains(&Sel::Wall(wall)) {
        h.fault(format!("{tag}: a click on the wall selected {:?}", h.a.ed.selection));
    } else {
        let d1 = h.depth();
        h.drag(on_wall, wall_far, PointerButton::Primary, Modifiers::NONE, 2.0);
        let ax1 = axis(&h);
        let (dx, dy) = (ax1.0.x - ax0.0.x, ax1.0.y - ax0.0.y);
        if (dy - 1.2).abs() > 0.5 || dx.abs() > 0.4 {
            h.fault(format!("{tag}: the wall moved by ({dx:.3}, {dy:.3}) m, the hand asked for (0, 1.2)"));
        }
        if ((ax1.1 - ax1.0) - (ax0.1 - ax0.0)).len() > 1e-6 {
            h.fault(format!("{tag}: a moved wall changed its length or direction"));
        }
        if h.depth() != d1 + 1 {
            h.fault(format!("{tag}: the wall drag took {} undo steps", h.depth() as i64 - d1 as i64));
        }
        if h.cam() != cam0 {
            h.fault(format!("{tag}: dragging the wall turned the camera"));
        }
        h.key(Key::Z, Modifiers::COMMAND);
        if axis(&h) != ax0 || h.depth() != d1 {
            h.fault(format!("{tag}: Ctrl+Z did not put the wall back"));
        }
    }

    // ---- the door: click, drag along the wall
    h.a.ed.selection.clear();
    h.settle(2);
    h.click(on_door);
    if !h.a.ed.selection.contains(&Sel::Opening(door)) {
        h.fault(format!("{tag}: a click on the door selected {:?}", h.a.ed.selection));
    } else {
        let (a0, d2) = (along(&h), h.depth());
        h.drag(on_door, door_far, PointerButton::Primary, Modifiers::NONE, 2.0);
        let a1 = along(&h);
        if (a1 - a0 - 1.5).abs() > 0.6 {
            h.fault(format!("{tag}: the door slid by {:.3} m, the hand asked for 1.5", a1 - a0));
        }
        let on: i64 = h.a.ed.model.sql().query_row("SELECT wall FROM opening WHERE id=?1", [door], |r| r.get(0)).unwrap();
        if on != wall || a1 < -1e-6 || a1 + 1.0 > 6.0 + 1e-6 {
            h.fault(format!("{tag}: the door left its wall or the wall ends (wall {on}, along {a1:.3})"));
        }
        if h.depth() != d2 + 1 {
            h.fault(format!("{tag}: the door drag took {} undo steps", h.depth() as i64 - d2 as i64));
        }
        if h.cam() != cam0 {
            h.fault(format!("{tag}: dragging the door turned the camera"));
        }
        h.key(Key::Z, Modifiers::COMMAND);
        if (along(&h) - a0).abs() > 1e-9 || h.depth() != d2 {
            h.fault(format!("{tag}: Ctrl+Z did not put the door back"));
        }
    }
    finish(h, &tag);
}

#[test]
fn hand_3d_drag_1366() {
    drag_in_3d((1366.0, 768.0));
}

#[test]
fn hand_3d_drag_1920() {
    drag_in_3d((1920.0, 1080.0));
}
