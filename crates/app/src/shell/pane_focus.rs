// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! F6 / Shift+F6: keyboard focus cycles over the visible panes (browser, canvas, properties,
//! chat). Each pane draws one focusable landmark; the request lands on it and the shared focus
//! ring (`widgets::focus_ring`) shows where the focus is. A drawing with the focus is no typing:
//! whoever reads keys for it asks [`keys_taken`] or [`focused`], not egui.

use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Browser,
    Canvas,
    Props,
    Chat,
}

/// Fixed cycle order.
pub const ORDER: [Pane; 4] = [Pane::Browser, Pane::Canvas, Pane::Props, Pane::Chat];

impl Pane {
    fn idx(self) -> usize {
        ORDER.iter().position(|p| *p == self).unwrap_or(0)
    }
    fn id(self) -> egui::Id {
        egui::Id::new(("ddc.pane.anchor", self.idx()))
    }
    /// The canvas has a landmark per view, the focused one remembered by [`land_canvas`].
    fn focus_id(self, ctx: &egui::Context) -> egui::Id {
        match self {
            Pane::Canvas => canvas_mark(ctx).unwrap_or_else(|| self.id()),
            _ => self.id(),
        }
    }
}

/// Next visible pane after `cur` (forward or backward, wrapping). Without a current pane the
/// cycle starts at the first (forward) or last (backward) visible one.
pub fn cycle(visible: [bool; 4], cur: Option<Pane>, back: bool) -> Option<Pane> {
    let n = ORDER.len();
    let start = cur.map(Pane::idx);
    (1..=n)
        .map(|step| match (start, back) {
            (Some(s), false) => (s + step) % n,
            (Some(s), true) => (s + n - step % n) % n,
            (None, false) => step - 1,
            (None, true) => n - step,
        })
        .find(|i| visible[*i])
        .map(|i| ORDER[i])
}

/// What F6 does now: nothing while a modal window is up or a text field has focus.
pub fn plan(
    visible: [bool; 4],
    cur: Option<Pane>,
    back: bool,
    modal: bool,
    typing: bool,
) -> Option<Pane> {
    if modal || typing {
        return None;
    }
    cycle(visible, cur, back)
}

thread_local! {
    /// Set by the command handlers, taken once per frame by [`apply`] (`true` = backwards).
    static PENDING: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn request(back: bool) {
    PENDING.with(|p| p.set(Some(back)));
}

fn take() -> Option<bool> {
    PENDING.with(|p| p.take())
}

const REQ: &str = "ddc.pane.req";
const LAST: &str = "ddc.pane.last";
/// Which of several canvases the request means.
const WANT: &str = "ddc.pane.want";
const MARKS: &str = "ddc.pane.canvas_marks";
const LANDED: &str = "ddc.pane.landed";

/// Landmarks of the canvases of the last frame, as they were drawn.
fn marks(ctx: &egui::Context) -> Vec<egui::Id> {
    let pass = ctx.cumulative_pass_nr();
    let all = ctx.data(|d| d.get_temp::<Vec<(egui::Id, u64)>>(egui::Id::new(MARKS))).unwrap_or_default();
    all.into_iter().filter(|m| m.1 + 1 >= pass).map(|m| m.0).collect()
}

fn note_mark(ctx: &egui::Context, mark: egui::Id) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let all = d.get_temp_mut_or_default::<Vec<(egui::Id, u64)>>(egui::Id::new(MARKS));
        all.retain(|m| m.0 != mark && m.1 + 1 >= pass);
        all.push((mark, pass));
    });
}

/// The canvas after (before) the focused one, in a split view.
fn beside(ctx: &egui::Context, back: bool) -> Option<egui::Id> {
    let on = ctx.memory(|m| m.focused())?;
    let all = marks(ctx);
    let at = all.iter().position(|m| *m == on)?;
    all.get(if back { at.checked_sub(1)? } else { at + 1 }).copied()
}

/// Once per frame before the panels: turns a pending F6 into a landing request.
pub fn apply(ctx: &egui::Context, visible: [bool; 4], modal: bool) {
    let Some(back) = take() else { return };
    let cur = current(ctx);
    let typing = text_focused(ctx);
    if let Some(p) = plan(visible, cur, back, modal, typing) {
        let pass = ctx.cumulative_pass_nr();
        let (p, mark) = match beside(ctx, back) {
            Some(m) if cur == Some(Pane::Canvas) => (Pane::Canvas, Some(m)),
            _ if p == Pane::Canvas => (p, if back { marks(ctx).pop() } else { marks(ctx).first().copied() }),
            _ => (p, None),
        };
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new(REQ), (p.idx(), pass));
            d.insert_temp(egui::Id::new(WANT), mark);
        });
    }
}

/// True only while a text field owns the focus (`wants_keyboard_input` is true for any focused
/// widget in egui 0.32, including the pane landmarks F6 itself focuses).
pub(super) fn text_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

/// Where the text field that owns the focus stands.
pub(super) fn text_field(ctx: &egui::Context) -> Option<egui::Rect> {
    let id = ctx.memory(|m| m.focused())?;
    egui::TextEdit::load_state(ctx, id)?;
    ctx.read_response(id).map(|r| r.rect)
}

fn current(ctx: &egui::Context) -> Option<Pane> {
    if let Some(p) = ORDER
        .iter()
        .copied()
        .find(|p| {
            // looked up first: `focus_id` takes the context's lock itself
            let id = p.focus_id(ctx);
            ctx.memory(|m| m.has_focus(id))
        })
    {
        return Some(p);
    }
    ctx.data(|d| d.get_temp::<usize>(egui::Id::new(LAST)))
        .map(|i| ORDER[i.min(ORDER.len() - 1)])
}

/// The project browser is the pane that last held focus (its tree rows, search field or anchor).
pub fn browser_active(ctx: &egui::Context) -> bool {
    current(ctx) == Some(Pane::Browser)
}

/// Plain Ctrl+F while the browser is active: the browser search takes it and the global Find
/// command skips it (same test on both sides, so exactly one of them runs).
pub fn browser_ctrl_f(ctx: &egui::Context, key: egui::Key, m: egui::Modifiers) -> bool {
    plain_ctrl_f(key, m) && browser_active(ctx)
}

pub fn plain_ctrl_f(key: egui::Key, m: egui::Modifiers) -> bool {
    key == egui::Key::F && m.command && !m.shift && !m.alt
}

fn wanted(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|d| d.get_temp::<Option<egui::Id>>(egui::Id::new(WANT))).flatten()
}

/// Call with the pane's landmark response; takes focus when F6 chose this pane.
pub fn land(ctx: &egui::Context, pane: Pane, resp: &egui::Response) {
    let req_id = egui::Id::new(REQ);
    let req = ctx.data(|d| d.get_temp::<(usize, u64)>(req_id));
    if let Some((i, pass)) = req {
        // a request for a pane that is not drawn must not linger
        if ctx.cumulative_pass_nr() > pass + 3 {
            ctx.data_mut(|d| d.remove_temp::<(usize, u64)>(req_id));
        } else if i == pane.idx() && wanted(ctx).is_none_or(|w| w == resp.id) {
            resp.request_focus();
            ddc_ui::widgets::note_keyboard_focus(ctx);
            ctx.data_mut(|d| d.remove_temp::<(usize, u64)>(req_id));
        }
    }
    if resp.has_focus() {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(LAST), pane.idx()));
    }
}

/// Tab leaves the landmark of `pane` forward in this frame; ask before [`anchor`] is drawn.
pub fn tabbed_in(ctx: &egui::Context, pane: Pane) -> bool {
    let id = pane.focus_id(ctx);
    ctx.memory(|m| m.has_focus(id)) && ctx.input(|i| i.key_pressed(egui::Key::Tab) && !i.modifiers.shift)
}

/// Thin focusable strip at the top of a side pane (the pane's first tab stop).
pub fn anchor(ui: &mut egui::Ui, pane: Pane) -> egui::Response {
    let w = ui.available_width();
    let resp = ui.interact(
        egui::Rect::from_min_size(ui.cursor().min, egui::vec2(w, 4.0)),
        pane.id(),
        egui::Sense::focusable_noninteractive(),
    );
    ui.add_space(4.0);
    land(ui.ctx(), pane, &resp);
    resp
}

/// What a canvas senses: Tab and F6 stop at its landmark. A focused widget that senses clicks
/// would take Enter and Space for a click of its own.
pub const CANVAS: egui::Sense = egui::Sense::CLICK.union(egui::Sense::DRAG);

const MARK: &str = "ddc.pane.canvas_mark";

fn mark_id(canvas: egui::Id) -> egui::Id {
    canvas.with("landmark")
}

fn canvas_mark(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|d| d.get_temp(egui::Id::new(MARK)))
}

/// The landmark of a canvas, named for screen readers. A canvas that senses focus itself (a walk
/// in 3D) is its own landmark and keeps every key.
pub fn land_canvas(ui: &egui::Ui, resp: &egui::Response) {
    let ctx = ui.ctx();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("ddc.pane.canvas"), resp.id));
    let own = resp.sense.is_focusable();
    let mark = if own {
        resp.clone()
    } else {
        ui.interact(resp.rect, mark_id(resp.id), egui::Sense::focusable_noninteractive())
    };
    ctx.accesskit_node_builder(mark.id, |n| {
        n.set_role(egui::accesskit::Role::Canvas);
        n.set_label(crate::tr("ui_tour.canvas.title", &[]));
    });
    note_mark(ctx, mark.id);
    land(ctx, Pane::Canvas, &mark);
    if mark.gained_focus() {
        let at = (resp.rect.center(), ctx.cumulative_pass_nr());
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(LANDED), at));
        ctx.request_repaint();
    }
    if !own && canvas_focused(resp) {
        // the arrows and Esc are for the drawing: egui would move or drop the focus
        let keep = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, tab: false };
        ctx.memory_mut(|m| m.set_focus_lock_filter(mark.id, keep));
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(MARK), mark.id));
    }
}

/// The landmark of this canvas has the focus.
pub fn canvas_focused(canvas: &egui::Response) -> bool {
    focus_in(&canvas.ctx, canvas.id)
}

pub fn focus_in(ctx: &egui::Context, canvas: egui::Id) -> bool {
    ctx.memory(|m| m.has_focus(mark_id(canvas)))
}

/// In a split view another drawing has the focus, so the keys are not for this one.
pub fn focus_on_another(canvas: &egui::Response) -> bool {
    let on = canvas.ctx.memory(|m| m.focused());
    on.is_some() && on == canvas_mark(&canvas.ctx) && on != Some(mark_id(canvas.id))
}

/// The middle of the canvas that has just got the focus: its pane becomes the active one.
pub fn take_landed(ctx: &egui::Context) -> Option<egui::Pos2> {
    let (at, pass) = ctx.data_mut(|d| d.remove_temp::<(egui::Pos2, u64)>(egui::Id::new(LANDED)))?;
    (pass + 1 >= ctx.cumulative_pass_nr()).then_some(at)
}

/// The widget the keys belong to: the focused one, unless that is the landmark of a drawing.
pub fn focused(ctx: &egui::Context) -> Option<egui::Id> {
    let mark = canvas_mark(ctx);
    ctx.memory(|m| m.focused()).filter(|f| Some(*f) != mark)
}

/// A field or another control has the keys, so the tools of the drawing leave them alone.
pub fn keys_taken(ctx: &egui::Context) -> bool {
    focused(ctx).is_some()
}

#[cfg(test)]
pub(crate) fn on_canvas(ctx: &egui::Context) -> bool {
    let id = ctx.memory(|m| m.focused());
    id.is_some() && id == canvas_mark(ctx)
}

fn h_next(_: &mut super::EditorApp) {
    request(false);
}

fn h_prev(_: &mut super::EditorApp) {
    request(true);
}

pub fn register(app: &mut super::EditorApp) {
    app.register_command("ui.pane.next", h_next);
    app.register_command("ui.pane.prev", h_prev);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [bool; 4] = [true; 4];

    #[test]
    fn tab_goes_from_the_top_of_properties_into_the_search() {
        use crate::ui_kit::find;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let cat = ddc_ui::Catalog::new(ddc_ui::i18n::Lang::En);
        let row = std::cell::Cell::new(egui::Id::NULL);
        let frame = |tab: bool| {
            let key = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            let events = if tab { vec![key(true), key(false)] } else { vec![] };
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let first = tabbed_in(ui.ctx(), Pane::Props);
                    anchor(ui, Pane::Props);
                    find::want_slot(ui.ctx(), first);
                    find::finding(ui, |ui| {
                        // the head of the panel
                        let _ = (ui.button("ERP"), ui.button("Hide"));
                        find::slot(ui, &cat);
                        row.set(ui.button("first row").id);
                    });
                });
            });
            ctx.memory(|m| m.focused())
        };
        frame(false);
        ctx.memory_mut(|m| m.request_focus(Pane::Props.id()));
        assert_eq!(frame(false), Some(Pane::Props.id()));
        assert_eq!(frame(true), Some(find::find_id()));
        assert_eq!(frame(true), Some(row.get()), "the rows follow the search");
    }

    #[test]
    fn f6_cycles_visible_panes_in_order() {
        let mut cur = None;
        let mut seen = vec![];
        for _ in 0..5 {
            cur = plan(ALL, cur, false, false, false);
            seen.push(cur.unwrap());
        }
        assert_eq!(
            seen,
            [Pane::Browser, Pane::Canvas, Pane::Props, Pane::Chat, Pane::Browser]
        );
    }

    #[test]
    fn shift_f6_cycles_backwards() {
        let mut cur = None;
        let mut seen = vec![];
        for _ in 0..5 {
            cur = plan(ALL, cur, true, false, false);
            seen.push(cur.unwrap());
        }
        assert_eq!(
            seen,
            [Pane::Chat, Pane::Props, Pane::Canvas, Pane::Browser, Pane::Chat]
        );
    }

    #[test]
    fn f6_ignored_while_modal() {
        assert_eq!(plan(ALL, Some(Pane::Canvas), false, true, false), None);
        assert_eq!(plan(ALL, Some(Pane::Canvas), true, true, false), None);
    }

    #[test]
    fn f6_ignored_while_typing() {
        assert_eq!(plan(ALL, Some(Pane::Canvas), false, false, true), None);
    }

    #[test]
    fn hidden_panes_are_skipped() {
        let v = [false, true, false, true];
        assert_eq!(cycle(v, Some(Pane::Canvas), false), Some(Pane::Chat));
        assert_eq!(cycle(v, Some(Pane::Chat), false), Some(Pane::Canvas));
        assert_eq!(cycle(v, Some(Pane::Canvas), true), Some(Pane::Chat));
        assert_eq!(cycle(v, None, false), Some(Pane::Canvas));
        assert_eq!(cycle([false; 4], None, false), None);
        // only the current pane visible: stays there
        assert_eq!(
            cycle([false, true, false, false], Some(Pane::Canvas), false),
            Some(Pane::Canvas)
        );
    }

    fn frame(ctx: &egui::Context, text: &mut String, focus_text: bool) {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let anchors: Vec<_> = [Pane::Browser, Pane::Canvas]
                    .into_iter()
                    .map(|p| anchor(ui, p))
                    .collect();
                let _ = anchors;
                let te = ui.text_edit_singleline(text);
                if focus_text {
                    te.request_focus();
                }
            });
        });
    }

    #[test]
    fn repeated_f6_keeps_cycling_over_focused_landmarks() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        frame(&ctx, &mut text, false);
        let vis = [true, true, false, false];
        let mut seen = vec![];
        for _ in 0..4 {
            request(false);
            apply(&ctx, vis, false);
            frame(&ctx, &mut text, false);
            frame(&ctx, &mut text, false);
            assert!(!text_focused(&ctx));
            seen.push(current(&ctx).unwrap());
        }
        assert_eq!(seen, [Pane::Browser, Pane::Canvas, Pane::Browser, Pane::Canvas]);
    }

    /// The pane F6 went to carries the focus ring at once, before any arrow or Tab.
    #[test]
    fn f6_shows_where_the_focus_went() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        frame(&ctx, &mut text, false);
        assert!(!ddc_ui::widgets::keyboard_focus(&ctx));
        request(false);
        apply(&ctx, [true, true, false, false], false);
        frame(&ctx, &mut text, false);
        assert!(ddc_ui::widgets::keyboard_focus(&ctx));
    }

    /// The drawing F6 went to holds the focus through arrows and Esc, and that is no typing.
    #[test]
    fn a_canvas_with_the_focus_keeps_its_keys() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut draw = |typing: bool, key: Option<egui::Key>| {
            let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let input = egui::RawInput { events: key.map(press).into_iter().collect(), ..Default::default() };
            let mut clicked = false;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let r = ui.allocate_response(egui::vec2(50.0, 50.0), CANVAS);
                    land_canvas(ui, &r);
                    clicked |= r.clicked();
                    let te = ui.text_edit_singleline(&mut text);
                    if typing {
                        te.request_focus();
                    }
                });
            });
            clicked
        };
        draw(false, None);
        request(false);
        apply(&ctx, [false, true, false, false], false);
        for _ in 0..3 {
            draw(false, None);
        }
        use egui::Key;
        for k in [Key::ArrowRight, Key::ArrowDown, Key::Escape, Key::Enter, Key::Space] {
            assert!(!draw(false, Some(k)), "{k:?} clicked the canvas");
            draw(false, None);
            assert!(on_canvas(&ctx), "{k:?} took the focus from the canvas");
            assert!(!keys_taken(&ctx));
        }
        assert_eq!(current(&ctx), Some(Pane::Canvas), "the next F6 starts elsewhere");
        draw(true, None);
        draw(false, None);
        assert!(keys_taken(&ctx) && !on_canvas(&ctx), "a text field has the keys");
    }

    /// F6 goes from one canvas of a split view to the other and then on, Shift+F6 back.
    #[test]
    fn f6_visits_every_canvas_of_a_split_view() {
        let ctx = egui::Context::default();
        let mut draw = |f6: Option<bool>| {
            let mut on = vec![];
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                if let Some(back) = f6 {
                    request(back);
                    apply(ctx, [false, true, true, false], false);
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    let views: Vec<_> = (0..2).map(|_| {
                        let r = ui.allocate_response(egui::vec2(50.0, 50.0), CANVAS);
                        land_canvas(ui, &r);
                        r
                    }).collect();
                    anchor(ui, Pane::Props);
                    on = views.iter().map(|r| (canvas_focused(r), focus_on_another(r))).collect();
                });
            });
            on
        };
        draw(None);
        let (mine, other, none) = ((true, false), (false, true), (false, false));
        for (back, want) in [
            (false, [mine, other]),
            (false, [other, mine]),
            (false, [none, none]),
            (true, [other, mine]),
            (true, [mine, other]),
            (true, [none, none]),
        ] {
            draw(Some(back));
            assert_eq!(draw(None), want, "back {back}");
            assert_eq!(keys_taken(&ctx), want == [none, none], "back {back}");
        }
    }

    #[test]
    fn text_field_focus_blocks_f6() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        frame(&ctx, &mut text, true);
        frame(&ctx, &mut text, false);
        assert!(text_focused(&ctx));
    }

    #[test]
    fn ctrl_f_goes_to_the_browser_only_while_it_is_active() {
        let (f, cmd) = (egui::Key::F, egui::Modifiers::COMMAND);
        assert!(plain_ctrl_f(f, cmd));
        assert!(!plain_ctrl_f(f, cmd | egui::Modifiers::SHIFT));
        assert!(!plain_ctrl_f(egui::Key::H, cmd));
        let ctx = egui::Context::default();
        assert!(!browser_ctrl_f(&ctx, f, cmd), "no pane yet: the global Find runs");
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(LAST), Pane::Browser.idx()));
        assert!(browser_ctrl_f(&ctx, f, cmd), "browser active: its search takes Ctrl+F");
    }
}
