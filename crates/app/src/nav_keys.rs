// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Navigation without a mouse wheel or a middle button: the zoom keys of every model view, the
//! arrow keys of the 3D view, and what the two-finger scroll of a touchpad does.
//!
//! The zoom keys are bindings of the commands `view.zoom_in` and `view.zoom_out`. A key without
//! Ctrl or Alt types while a tool or a field takes numbers; the Alt chords zoom there too.

use crate::shell::EditorApp;
use ddc_ui::commands::Shortcut;
use egui::{Event, Id, Key, Modifiers};

pub const IN_CMD: &str = "view.zoom_in";
pub const OUT_CMD: &str = "view.zoom_out";
/// Wheel notches of one press of a zoom button or one run from the command list.
pub const BUTTON_NOTCHES: f32 = 3.0;
/// A key held longer than this zooms on.
pub const HOLD_S: f64 = 0.3;
/// Speed of a held key or button, notches per second.
pub const HOLD_NOTCHES_S: f32 = 12.0;
/// Speed of the arrow keys in 3D, as the travel of a mouse drag in points per second.
pub const TURN_PX_S: f32 = 150.0;
pub const PAN_PX_S: f32 = 500.0;

/// The zoom key that is down.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    dir: f32,
    key: Key,
    physical: Option<Key>,
    alt: bool,
    ctrl: bool,
    /// Without Ctrl or Alt the key is a character.
    plain: bool,
    since: f64,
}

/// The zoom keys of the window.
#[derive(Clone, Debug, Default)]
pub struct State {
    held: Option<Held>,
    /// Notches asked for by the commands and buttons, taken by the next frame.
    pub ask: f32,
    last: u64,
}

/// Zoom of this frame for the canvas `to`, in wheel notches.
#[derive(Clone, Copy, Debug)]
struct Due {
    pass: u64,
    to: Id,
    notches: f32,
    /// About the middle of the view, wherever the pointer is.
    centre: bool,
}

/// The canvases drawn in a pass, and the one the pointer was over last.
#[derive(Clone, Debug, Default)]
struct Canvases {
    pass: u64,
    drawn: Vec<(Id, bool)>,
    last: Option<Id>,
}

fn due_id() -> Id {
    Id::new("ddc.nav_keys.due")
}

fn canvases_id() -> Id {
    Id::new("ddc.nav_keys.canvases")
}

fn nudge_id() -> Id {
    Id::new("ddc.nav_keys.nudge")
}

/// Zoom steps asked for in a canvas: `(notches, about the middle of the view)`. Call it once per
/// pass for every canvas that can zoom.
pub fn take(ctx: &egui::Context, resp: &egui::Response) -> Option<(f32, bool)> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let c = d.get_temp_mut_or_default::<Canvases>(canvases_id());
        if c.pass != pass {
            c.pass = pass;
            c.drawn.clear();
        }
        c.drawn.push((resp.id, resp.hovered()));
        if resp.hovered() {
            c.last = Some(resp.id);
        }
        let due = d.get_temp::<Option<Due>>(due_id()).flatten().filter(|w| w.pass == pass && w.to == resp.id)?;
        d.insert_temp(due_id(), None::<Due>);
        Some((due.notches, due.centre))
    })
}

/// The canvas the keys mean: the one with the focus, else under the pointer, else the last one it was over, else the first.
fn target(ctx: &egui::Context) -> Option<Id> {
    let c = ctx.data(|d| d.get_temp::<Canvases>(canvases_id()))?;
    let by = |f: &dyn Fn(&(Id, bool)) -> bool| c.drawn.iter().find(|x| f(x)).map(|x| x.0);
    by(&|x| crate::shell::pane_focus::focus_in(ctx, x.0)).or_else(|| by(&|x| x.1)).or_else(|| by(&|x| Some(x.0) == c.last)).or_else(|| by(&|_| true))
}

/// The arrow keys move the selection of a plan in this pass: the 3D view beside it leaves them.
pub fn note_nudge(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(nudge_id(), pass));
}

fn nudges(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<u64>(nudge_id())).is_some_and(|p| p + 1 >= pass)
}

/// No field, handle or button outside `canvas` has the keyboard, and no window is in front.
pub(crate) fn keyboard_free(ctx: &egui::Context, canvas: Option<Id>) -> bool {
    crate::ui_kit::canvas_owns_keys(ctx) && crate::shell::pane_focus::focused(ctx).is_none_or(|f| Some(f) == canvas)
}

/// Signs typed by a zoom key, with and without Alt (a Mac types other signs with it).
fn sign(t: &str) -> bool {
    matches!(t, "+" | "-" | "=" | "\u{2212}" | "\u{2013}" | "\u{2260}" | "\u{b1}")
}

/// Keys that are down, by their place on the keyboard: WASD stays one cluster on AZERTY, where
/// the logical keys of those places are ZQSD. Call it in every pass that reads them.
#[derive(Clone, Default)]
struct Placed {
    pass: Option<u64>,
    down: std::collections::HashSet<Key>,
}

pub fn placed_down(ctx: &egui::Context) -> std::collections::HashSet<Key> {
    let pass = ctx.cumulative_pass_nr();
    let id = Id::new("ddc.nav.placed");
    let mut st = ctx.data(|d| d.get_temp::<Placed>(id)).unwrap_or_default();
    if st.pass != Some(pass) {
        st.pass = Some(pass);
        ctx.input(|i| {
            for e in &i.events {
                if let Event::Key { key, physical_key, pressed, .. } = e {
                    let k = physical_key.unwrap_or(*key);
                    if *pressed {
                        st.down.insert(k);
                    } else {
                        st.down.remove(&k);
                    }
                }
            }
            // egui lets every key go when the window loses the focus
            if i.keys_down.is_empty() {
                st.down.clear();
            }
        });
        ctx.data_mut(|d| d.insert_temp(id, st.clone()));
    }
    st.down
}

/// A press in this pass of the key at the place of `at`.
pub fn placed_pressed(i: &egui::InputState, at: Key) -> bool {
    i.events.iter().any(|e| matches!(e, Event::Key { key, physical_key, pressed: true, .. } if physical_key.unwrap_or(*key) == at))
}

/// The command a key press belongs to: its direction and whether the chord is a plain key.
fn chord(app: &EditorApp, key: Key, m: Modifiers) -> Option<(f32, bool)> {
    // "+" needs Shift on many keyboards
    let bare = Modifiers { shift: false, ..m };
    for (id, dir) in [(IN_CMD, 1.0), (OUT_CMD, -1.0)] {
        let set: Vec<Shortcut> = if app.quick.built {
            app.quick.bind.chords_of(id).iter().filter_map(|s| Shortcut::parse(s)).collect()
        } else {
            app.sh.reg.get(id).map(|c| c.parsed_shortcuts()).unwrap_or_default()
        };
        let hit = set.iter().find(|s| s.matches(key, m) || (key == Key::Plus && !s.shift && s.matches(key, bare)));
        if let Some(s) = hit {
            return Some((dir, !ddc_ui::keymap::chord_ok(s)));
        }
    }
    None
}

/// A tool or a handle reads typed numbers, so "-" and "+" are characters.
fn typing(app: &EditorApp) -> bool {
    let plan_shown = !app.view3d || app.panes.on;
    crate::quick::takes_typing(app)
        || (app.view3d && app.view.e3.reads_keys(&app.ed))
        || app.ed.joint_view.takes_keys()
        || app.ed.is_busy()
        || app.typed_view().takes_value()
        || (plan_shown && (app.plan.b.active() || app.plan.drawings.grip_held()))
}

/// A letter typed plainly: it can start or end a two-letter command.
fn letter(e: &Event) -> bool {
    matches!(e, Event::Key { key, pressed: true, repeat: false, modifiers, .. }
        if !modifiers.command && !modifiers.alt && matches!(key.name().as_bytes(), [b'A'..=b'Z']))
}

/// Reads the zoom keys. Call it once per pass, before the views and the tools read the keyboard.
pub fn frame(app: &mut EditorApp, ctx: &egui::Context) {
    // every pass, or a key released while nothing walks stays held
    placed_down(ctx);
    let (pass, nr) = (ctx.cumulative_pass_nr(), ctx.cumulative_frame_nr());
    let mut st = std::mem::take(&mut app.view.nav.zoom);
    let new_frame = st.last != nr;
    st.last = nr;
    if new_frame {
        pinch::settle(app.input_frames.held_wheels());
    }
    let asked = std::mem::take(&mut st.ask);
    let to = target(ctx);
    let open = keyboard_free(ctx, to)
        && app.quick.keys_ui.capture.is_none()
        && app.quick.menu.is_none()
        && !app.sh.palette.open
        && !app.modal_up()
        && (app.view.nav.walk.is_none() || !app.view3d);
    let types = typing(app);
    let mut keys = 0.0;
    let (events, now, dt, focused, mods) =
        ctx.input(|i| (i.events.clone(), i.time, i.stable_dt.clamp(0.0, 0.1), i.focused, i.modifiers));
    let mut used = false;
    // a sign right after the letters of a command is for the tool they arm later in this frame
    let mut lettered = app.seq.pending().is_some();
    for e in &events {
        lettered |= letter(e);
        let Event::Key { key, physical_key, pressed, repeat, modifiers } = e else { continue };
        if !*pressed {
            // the sign of a key changes with Shift, the key itself does not
            let same = |h: &Held| {
                let either = |k: Key| matches!(k, Key::Plus | Key::Equals);
                h.key == *key || (h.physical.is_some() && h.physical == *physical_key) || (either(h.key) && either(*key))
            };
            if st.held.as_ref().is_some_and(same) {
                st.held = None;
            }
            continue;
        }
        let Some((dir, plain)) = chord(app, *key, *modifiers) else { continue };
        if !open || (plain && (types || lettered)) {
            continue;
        }
        used = true;
        if *repeat && st.held.as_ref().is_some_and(|h| h.dir == dir) {
            continue;
        }
        keys += dir;
        st.held = Some(Held {
            dir,
            key: *key,
            physical: *physical_key,
            alt: modifiers.alt,
            ctrl: modifiers.command,
            plain,
            since: now,
        });
    }
    if let Some(h) = &st.held {
        let stays = open && focused && mods.alt == h.alt && mods.command == h.ctrl && !(h.plain && types);
        if !stays || !ctx.input(|i| i.key_down(h.key)) {
            st.held = None;
        } else {
            used = true;
            if new_frame && now - h.since >= HOLD_S {
                keys += h.dir * HOLD_NOTCHES_S * dt;
            }
            ctx.request_repaint();
        }
    }
    if used {
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(t) if sign(t))));
    }
    app.view.nav.zoom = st;
    ctx.data_mut(|d| {
        let notches = keys + asked;
        let due = to.filter(|_| notches != 0.0).map(|to| Due { pass, to, notches, centre: asked != 0.0 });
        d.insert_temp(due_id(), due);
    });
}

/// Arrow keys of the 3D view: they turn it, with Shift they move it. The result is the travel of
/// a drag in points and whether it is a move. `on`: the keys were taken in an earlier frame.
pub fn arrows(ui: &egui::Ui, resp: &egui::Response, on: &mut bool) -> Option<(egui::Vec2, bool)> {
    let ctx = ui.ctx();
    let here = resp.hovered() || resp.has_focus() || crate::shell::pane_focus::canvas_focused(resp);
    let here = here && !crate::shell::pane_focus::focus_on_another(resp);
    let free = here && keyboard_free(ctx, Some(resp.id)) && !nudges(ctx);
    if resp.has_focus() {
        let lock = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, lock));
    }
    const KEYS: [(Key, f32, f32); 4] = [
        (Key::ArrowLeft, -1.0, 0.0),
        (Key::ArrowRight, 1.0, 0.0),
        (Key::ArrowUp, 0.0, -1.0),
        (Key::ArrowDown, 0.0, 1.0),
    ];
    let (dir, pressed, m, dt) = ctx.input(|i| {
        let mut dir = egui::Vec2::ZERO;
        for (k, x, y) in KEYS {
            if i.key_down(k) {
                dir += egui::vec2(x, y);
            }
        }
        // an arrow taken by a handle is down, but its press is gone
        let pressed = KEYS.iter().any(|(k, ..)| i.key_pressed(*k));
        (dir, pressed, i.modifiers, i.stable_dt.clamp(1.0 / 120.0, 0.1))
    });
    *on = free && !m.command && !m.alt && dir != egui::Vec2::ZERO && (*on || pressed);
    if !*on {
        return None;
    }
    ctx.request_repaint();
    Some((dir * dt * if m.shift { PAN_PX_S } else { TURN_PX_S }, m.shift))
}

fn h_in(a: &mut EditorApp) {
    a.view.nav.zoom.ask += BUTTON_NOTCHES;
}

fn h_out(a: &mut EditorApp) {
    a.view.nav.zoom.ask -= BUTTON_NOTCHES;
}

/// Commands of this module (`commands.d/nav213.json`).
pub fn register(a: &mut EditorApp) {
    a.register_command(IN_CMD, h_in);
    a.register_command(OUT_CMD, h_out);
}

/// Windows says that a wheel message is a pinch only in the message itself.
pub mod pinch {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// Messages kept while no frame takes them.
    const CAP: usize = 256;

    /// The Ctrl marks of the wheel messages, one per message, in their order.
    #[derive(Debug)]
    pub struct Marks {
        new: VecDeque<bool>,
        frame: Vec<bool>,
    }

    impl Marks {
        pub const fn new() -> Marks {
            Marks { new: VecDeque::new(), frame: Vec::new() }
        }

        pub fn push(&mut self, ctrl: bool) {
            if self.new.len() == CAP {
                self.new.pop_front();
            }
            self.new.push_back(ctrl);
        }

        /// The messages since the last frame are those of this one, but for the last `held`: their
        /// events wait for the next frame.
        pub fn settle(&mut self, held: usize) {
            let n = self.new.len().saturating_sub(held);
            self.frame = self.new.drain(..n).collect();
        }

        /// Mark of wheel event `k` of the `n` of this frame; older messages reached no view.
        pub fn of(&self, k: usize, n: usize) -> bool {
            (self.frame.len() + k).checked_sub(n).and_then(|i| self.frame.get(i)).copied().unwrap_or(false)
        }
    }

    impl Default for Marks {
        fn default() -> Self {
            Marks::new()
        }
    }

    static MARKS: Mutex<Marks> = Mutex::new(Marks::new());

    fn with<R>(f: impl FnOnce(&mut Marks) -> R) -> R {
        f(&mut MARKS.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Call it once per frame, before the views read the wheel.
    pub fn settle(held: usize) {
        with(|m| m.settle(held))
    }

    /// Wheel event `k` of the `n` of this frame came with the Ctrl mark, from the key or a pinch.
    pub fn marked(k: usize, n: usize) -> bool {
        with(|m| m.of(k, n))
    }

    /// The first fields of a window message (`MSG`).
    #[cfg(target_os = "windows")]
    #[repr(C)]
    struct Msg {
        _hwnd: *mut std::ffi::c_void,
        message: u32,
        w_param: usize,
    }

    /// The Ctrl mark of a wheel message; `None` for every other message.
    #[cfg(target_os = "windows")]
    fn mark(m: &Msg) -> Option<bool> {
        const WM_MOUSEWHEEL: u32 = 0x020A;
        const WM_MOUSEHWHEEL: u32 = 0x020E;
        const MK_CONTROL: usize = 0x0008;
        matches!(m.message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL).then_some(m.w_param & MK_CONTROL != 0)
    }

    /// Reads the mark of a wheel message; the message itself goes on.
    ///
    /// # Safety
    /// `msg` points to a `MSG` for the time of the call.
    #[cfg(target_os = "windows")]
    pub unsafe fn note(msg: *const std::ffi::c_void) {
        if msg.is_null() {
            return;
        }
        // SAFETY: the caller gives a live message, and these are its first fields.
        if let Some(ctrl) = mark(unsafe { &*msg.cast::<Msg>() }) {
            with(|m| m.push(ctrl));
        }
    }

    #[cfg(all(test, target_os = "windows"))]
    #[test]
    fn a_wheel_message_with_the_ctrl_mark_is_a_pinch() {
        let of = |message, w_param| mark(&Msg { _hwnd: std::ptr::null_mut(), message, w_param });
        assert_eq!(of(0x020A, 0x0028_0008), Some(true));
        assert_eq!(of(0x020E, 0x0028_0000), Some(false));
        assert_eq!(of(0x0200, 0x0008), None, "a move is no wheel message");
    }

    #[cfg(test)]
    #[test]
    fn every_wheel_event_has_the_mark_of_its_own_message() {
        let mut m = Marks::new();
        for c in [true, false, true] {
            m.push(c);
        }
        assert!(!m.of(0, 1), "not of this frame yet");
        m.settle(0);
        assert_eq!([m.of(0, 3), m.of(1, 3), m.of(2, 3)], [true, false, true]);
        assert_eq!([m.of(0, 2), m.of(1, 2)], [false, true], "the first message went elsewhere");
        assert!(!m.of(0, 4), "an event without a message has no mark");
        m.settle(0);
        assert!(!m.of(0, 1), "the next frame starts empty");
        for c in [false, true] {
            m.push(c);
        }
        m.settle(1);
        assert_eq!([m.of(0, 1), m.of(0, 2)], [false, false], "the second event waits");
        m.settle(0);
        assert!(m.of(0, 1), "a held event keeps its mark");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_keys_are_taken_by_place() {
        let ctx = egui::Context::default();
        let ev = |pressed| Event::Key {
            key: Key::Z,
            physical_key: Some(Key::W),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut seen = vec![];
        for events in [vec![ev(true)], vec![], vec![ev(false)]] {
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |c| {
                seen.push(placed_down(c).contains(&Key::W));
            });
        }
        assert_eq!(seen, [true, true, false]);
    }
}
