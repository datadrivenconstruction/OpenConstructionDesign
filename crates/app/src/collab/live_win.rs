// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Live session in the shell: the join window, the session itself, the presence panel (who is
//! online, their colour, what they select and hold, undo of own edits) and the plan marks: an
//! element someone holds is outlined in their colour with their name; a person without a held
//! solid shows at their cursor. Every frame takes in what the relay sent and, at most every
//! `SEND_EVERY`, sends this person's cursor and selection when they changed.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use web_time::Instant;

use ddc_geom::v2;

use ddc_model::live::Lost;
use ddc_ui::notify::Level;

use super::live::{Live, Person};
use crate::shell::EditorApp;

/// Colour slots for people: hues spread evenly around the wheel.
pub const SLOTS: usize = 8;

/// Presence goes out at most this often, and again after `RESEND` without a change.
const SEND_EVERY: Duration = Duration::from_millis(150);
const RESEND: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct LiveState {
    pub(crate) live: Option<Live>,
    open: bool,
    error: Option<String>,
    /// The lost connection was already reported.
    cut: bool,
    join: JoinForm,
    /// Last presence sent: when, cursor, selection.
    sent: Option<(Instant, [f64; 3], Vec<String>)>,
    /// Plan outlines of held elements at a model state: (change head, key → rings).
    outlines: (u64, BTreeMap<String, Vec<Vec<[f64; 2]>>>),
}

#[derive(Default)]
struct JoinForm {
    open: bool,
    addr: String,
    token: String,
    user: String,
    slot: usize,
    error: Option<String>,
}

pub(crate) fn join_open(a: &EditorApp) -> bool {
    a.collab.live.join.open
}

/// The "Join live session" command: the form opens.
pub fn open_join(a: &mut EditorApp) {
    a.collab.live.join.open = true;
}

/// Presses Join as the button does (e2e and probes).
pub fn fill_join(a: &mut EditorApp, addr: &str, token: &str, user: &str, slot: usize) {
    let f = &mut a.collab.live.join;
    f.open = true;
    f.addr = addr.into();
    f.token = token.into();
    f.user = user.into();
    f.slot = slot % SLOTS;
}

pub fn press_join(a: &mut EditorApp) -> Result<(), String> {
    let f = &a.collab.live.join;
    let (token, user, slot) = (f.token.clone(), f.user.trim().to_string(), f.slot);
    let url = f.addr.trim().to_string();
    if url.is_empty() {
        return Err(crate::tr("live.join.no_address", &[]));
    }
    if user.is_empty() {
        return Err(crate::tr("live.join.no_name", &[]));
    }
    leave(a);
    a.collab.live.join = JoinForm { open: true, addr: url.clone(), token: token.clone(), user: user.clone(), slot, error: None };
    let live = Live::join_project(&url, &token, &user, &mut a.ed, 0).map_err(|e| reason(&e))?;
    note_set_aside(a, &live);
    let st = &mut a.collab.live;
    st.live = Some(live);
    st.open = true;
    st.error = None;
    st.sent = None;
    if let Some(l) = session(a) {
        l.set_color(Some(slot as u32));
    }
    a.collab.live.join.open = false;
    Ok(())
}

/// Names the file holding edits of an earlier session that were not shared.
fn note_set_aside(a: &mut EditorApp, live: &Live) {
    if let Some(p) = live.set_aside() {
        let p = p.display().to_string();
        let text = crate::tr("live.lost.unshared", &[("items", p.as_str())]);
        a.sh.toasts.push(Level::Warning, text, None);
    }
}

/// The words for the relay's reason.
fn reason(why: &str) -> String {
    match why {
        "other-project" => crate::tr("live.join.other_project", &[]),
        "other-state" | "no-session" | "history-lost" => crate::tr("live.join.other_state", &[]),
        other => other.to_string(),
    }
}

fn lost_text(l: &Lost) -> String {
    let list = |v: &[String]| v.join(", ");
    match l {
        Lost::Conflict { by, items } => {
            crate::tr("live.lost.conflict", &[("user", by.as_str()), ("items", list(items).as_str())])
        }
        Lost::NotShared { items, why } => {
            let s = crate::tr("live.lost.unshared", &[("items", list(items).as_str())]);
            if why.is_empty() { s } else { format!("{s} ({why})") }
        }
    }
}

/// Joins a session; the panel opens.
pub fn join(a: &mut EditorApp, addr: SocketAddr, token: &str, user: &str, since: u64) -> Result<(), String> {
    let live = Live::join_project(&format!("tcp://{addr}"), token, user, &mut a.ed, since).map_err(|e| reason(&e))?;
    note_set_aside(a, &live);
    let st = &mut a.collab.live;
    st.live = Some(live);
    st.open = true;
    st.error = None;
    st.sent = None;
    Ok(())
}

pub fn session(a: &mut EditorApp) -> Option<&mut Live> {
    a.collab.live.live.as_mut()
}

/// Leaves the session; the model keeps everything applied so far.
pub fn leave(a: &mut EditorApp) {
    if let Some(l) = a.collab.live.live.as_mut() {
        if let Err(e) = l.keep_waiting(&a.ed) {
            a.sh.toasts.push(Level::Warning, e, None);
        }
        Live::end(&mut a.ed);
    }
    a.collab.live = LiveState::default();
}

/// A person's colour: data, not a theme role, so it is built from the slot's hue.
pub fn person_color(slot: usize) -> egui::Color32 {
    let h = slot as f32 / SLOTS as f32;
    egui::ecolor::Hsva::new(h, 0.75, 0.8, 1.0).into()
}

pub fn frame(st: &mut LiveState, a: &mut EditorApp, ctx: &egui::Context) {
    join_window(st, a, ctx);
    let Some(live) = st.live.as_mut() else { return };
    if let Err(e) = live.tick(&mut a.ed, 0, Duration::ZERO) {
        // a refused token ends the session: back to the join form with the reason
        if live.denied() {
            st.live = None;
            Live::end(&mut a.ed);
            st.join.open = true;
            st.join.error = Some(reason(&e));
            return;
        }
        if live.broken() {
            st.live = None;
            Live::end(&mut a.ed);
            a.sh.toasts.push(Level::Warning, crate::tr("live.ended", &[]), None);
            return;
        }
        st.error = Some(e);
    }
    for l in live.take_lost() {
        let text = lost_text(&l);
        st.error = Some(text.clone());
        a.sh.toasts.push(Level::Warning, text, None);
    }
    if !live.lost_link() {
        st.cut = false;
    } else if !st.cut {
        st.cut = true;
        a.sh.toasts.push(Level::Warning, crate::tr("live.lost.link", &[]), None);
    }
    if let Err(e) = send_presence(&mut st.sent, live, a) {
        st.error = Some(e);
    }
    ctx.request_repaint_after(Duration::from_millis(100));
    let people = live.people(SLOTS);
    refresh_outlines(&mut st.outlines, a, &people);
    if !st.open {
        return;
    }
    let c = &a.sh.cat;
    let gap = a.sh.theme.d().gap;
    let mut open = st.open;
    let mut undo = false;
    crate::ui_kit::Dialog::new("collab.live", c.t("live.title"), crate::ui_kit::DialogSize::Form)
        .id(egui::Id::new("ddc_live"))
        .open(&mut open)
        .show(ctx, |ui| {
            if live.role() == ddc_model::live::Role::Viewer {
                ui.label(c.t("live.viewer"));
            }
            if live.pending() > 0 {
                let n = live.pending().to_string();
                ui.label(crate::tr("live.pending", &[("n", n.as_str())]));
            }
            ui.add_space(gap);
            if people.is_empty() {
                crate::ui_kit::empty_note(ui, c.t("live.nobody"), None);
            }
            for p in &people {
                person_row(ui, p);
            }
            if let Some(e) = &st.error {
                ui.label(e.as_str());
            }
            if let Some((_, why)) = live.refused().last() {
                ui.label(crate::tr("live.refused", &[("why", why.as_str())]));
            }
            if live.role() == ddc_model::live::Role::Editor {
                ui.add_space(gap);
                undo = crate::ui_kit::secondary_button(ui, c.t("live.undo")).clicked();
            }
        });
    st.open = open;
    if undo {
        if let Err(e) = live.undo(&mut a.ed) {
            st.error = Some(e);
        }
    }
}

/// Plan rings drawn for someone else's claim on `key` (probes and e2e).
pub fn held_outline(a: &EditorApp, key: &str) -> Vec<Vec<[f64; 2]>> {
    a.collab.live.outlines.1.get(key).cloned().unwrap_or_default()
}

/// Own cursor (plan point at the current level) and selection, rate-limited, only on change.
fn send_presence(sent: &mut Option<(Instant, [f64; 3], Vec<String>)>, live: &mut Live, a: &EditorApp) -> Result<(), String> {
    let now = Instant::now();
    let cursor = a.plan.cursor.map_or([f64::NAN; 3], |p| [p.x, p.y, a.ed.elevation]);
    let selection: Vec<String> = a
        .ed
        .selection
        .iter()
        .filter_map(|s| crate::phase_ui::sel_ref(*s))
        .map(|(t, id)| format!("{t}:{id}"))
        .collect();
    if let Some((at, c, sel)) = sent {
        let same = *sel == selection && c.iter().zip(&cursor).all(|(x, y)| x == y || (x.is_nan() && y.is_nan()));
        let since = now.duration_since(*at);
        if since < SEND_EVERY || (same && since < RESEND) {
            return Ok(());
        }
    }
    // NaN is no JSON number: no cursor goes out as the last known one
    let out = if cursor[0].is_nan() { sent.as_ref().map_or([0.0; 3], |s| s.1) } else { cursor };
    live.show(out, selection.clone())?;
    *sent = Some((now, out, selection));
    Ok(())
}

/// Element key `table:id` of someone else's claim → plan rings, read again when the model changed.
fn refresh_outlines(cache: &mut (u64, BTreeMap<String, Vec<Vec<[f64; 2]>>>), a: &EditorApp, people: &[Person]) {
    let head = a.ed.model.change_head();
    let keys: Vec<&String> = people.iter().flat_map(|p| &p.claims).collect();
    if cache.0 == head && keys.iter().all(|k| cache.1.contains_key(*k)) && cache.1.len() == keys.len() {
        return;
    }
    let parsed: Vec<(&str, i64)> = keys
        .iter()
        .filter_map(|k| k.split_once(':').and_then(|(t, id)| Some((t, id.parse::<i64>().ok()?))))
        .collect();
    let rings = a.ed.model.plan_outlines(&parsed).unwrap_or_default();
    cache.0 = head;
    cache.1 = parsed
        .iter()
        .zip(rings)
        .map(|((t, id), r)| (format!("{t}:{id}"), r))
        .collect();
    for k in keys {
        cache.1.entry(k.clone()).or_default();
    }
}

fn join_window(st: &mut LiveState, a: &mut EditorApp, ctx: &egui::Context) {
    if !st.join.open {
        return;
    }
    let mut open = true;
    let mut go = false;
    {
        let c = &a.sh.cat;
        let gap = a.sh.theme.d().gap;
        let f = &mut st.join;
        crate::ui_kit::Dialog::new("collab.live.join", c.t("live.join.title"), crate::ui_kit::DialogSize::Form)
            .id(egui::Id::new("ddc_live_join"))
            .open(&mut open)
            .show(ctx, |ui| {
                egui::Grid::new("ddc_live_join_grid").num_columns(2).show(ui, |ui| {
                    ui.label(c.t("live.join.address"));
                    ui.add(egui::TextEdit::singleline(&mut f.addr).hint_text(c.t("live.join.address_hint")));
                    ui.end_row();
                    ui.label(c.t("live.join.token"));
                    ui.add(egui::TextEdit::singleline(&mut f.token).password(true));
                    ui.end_row();
                    ui.label(c.t("live.join.name"));
                    ui.add(egui::TextEdit::singleline(&mut f.user));
                    ui.end_row();
                    ui.label(c.t("live.join.color"));
                    ui.horizontal(|ui| {
                        for slot in 0..SLOTS {
                            let h = ui.text_style_height(&egui::TextStyle::Body);
                            let (r, resp) = ui.allocate_exact_size(egui::vec2(h, h), egui::Sense::click());
                            ui.painter().circle_filled(r.center(), h * 0.4, person_color(slot));
                            if f.slot == slot {
                                let th = ddc_ui::theme::of(ui.ctx());
                                ui.painter().circle_stroke(r.center(), h * 0.5, egui::Stroke::new(2.0, th.c("text.primary")));
                            }
                            if resp.clicked() {
                                f.slot = slot;
                            }
                        }
                    });
                    ui.end_row();
                });
                if ddc_model::live_wire::insecure(f.addr.trim()) && !f.addr.trim().is_empty() {
                    ui.colored_label(ddc_ui::theme::of(ui.ctx()).c("warning"), c.t("live.join.insecure"));
                }
                if let Some(e) = &f.error {
                    ui.label(crate::tr("live.join.failed", &[("why", e.as_str())]));
                }
                ui.add_space(gap);
                crate::ui_kit::dialog_footer(ui, |ui| {
                    go = crate::ui_kit::primary_click(ui, c.t("live.join.go"), None);
                });
            });
    }
    if !open {
        st.join.open = false;
    }
    if go {
        // the form and the session live in `a.collab`, which the frame took out: put them back
        let mut taken = std::mem::take(st);
        std::mem::swap(&mut a.collab.live, &mut taken);
        let r = press_join(a);
        std::mem::swap(&mut a.collab.live, &mut taken);
        *st = taken;
        st.join.error = r.err();
    }
}

fn person_row(ui: &mut egui::Ui, p: &Person) {
    ui.horizontal(|ui| {
        let h = ui.text_style_height(&egui::TextStyle::Body);
        let (r, _) = ui.allocate_exact_size(egui::vec2(h, h), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), h * 0.3, person_color(p.slot));
        ui.strong(p.user.as_str());
    });
    if !p.selection.is_empty() {
        ui.label(crate::tr("live.selected", &[("items", p.selection.join(", ").as_str())]));
    }
    if !p.claims.is_empty() {
        ui.label(crate::tr("live.holds", &[("items", p.claims.join(", ").as_str())]));
    }
}

/// Plan marks, drawn by the shell right after the views so they sit over the plan and under
/// every window.
pub fn marks(a: &EditorApp, ctx: &egui::Context) {
    let Some(live) = a.collab.live.live.as_ref() else { return };
    badges(a, ctx, &live.people(SLOTS), &a.collab.live.outlines.1);
}

/// Held elements outlined in their holder's colour with the name; everyone else as a dot and
/// name at their cursor.
fn badges(a: &EditorApp, ctx: &egui::Context, people: &[Person], outlines: &BTreeMap<String, Vec<Vec<[f64; 2]>>>) {
    let Some(clip) = a.plan.drawn_rect() else { return };
    // the plan's layer, after the plan was painted: under every window
    let painter = ctx.layer_painter(egui::LayerId::background());
    let painter = painter.with_clip_rect(clip);
    let font = egui::TextStyle::Small.resolve(&ctx.style());
    let th = ddc_ui::theme::of(ctx);
    for p in people {
        let col = person_color(p.slot);
        let mut named = false;
        for k in &p.claims {
            let Some(rings) = outlines.get(k).filter(|r| !r.is_empty()) else { continue };
            let mut top_left: Option<egui::Pos2> = None;
            for ring in rings {
                let pts: Vec<egui::Pos2> = ring.iter().filter_map(|q| a.plan.screen_of(v2(q[0], q[1]))).collect();
                for q in &pts {
                    top_left = Some(top_left.map_or(*q, |t| egui::pos2(t.x.min(q.x), t.y.min(q.y))));
                }
                painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(2.0, col)));
            }
            if let Some(t) = top_left {
                let r = font.size * 0.5;
                let galley = painter.layout_no_wrap(p.user.clone(), font.clone(), th.c("text.primary"));
                let pos = t - egui::vec2(0.0, galley.size().y + r);
                let bg = egui::Rect::from_min_size(pos, galley.size()).expand(r * 0.4);
                painter.rect_filled(bg, th.radius("sm"), th.c("bg.panel"));
                painter.rect_stroke(bg, th.radius("sm"), egui::Stroke::new(1.0, col), egui::StrokeKind::Outside);
                painter.galley(pos, galley, th.c("text.primary"));
                named = true;
            }
        }
        if named {
            continue;
        }
        let Some(at) = a.plan.screen_of(v2(p.cursor[0], p.cursor[1])) else { continue };
        let r = font.size * 0.5;
        painter.circle_filled(at, r, col);
        let mut text = p.user.clone();
        if !p.claims.is_empty() {
            text = crate::tr("live.held_by", &[("user", p.user.as_str()), ("items", p.claims.join(", ").as_str())]);
        }
        let pos = at + egui::vec2(r * 1.6, -r);
        let galley = painter.layout_no_wrap(text, font.clone(), th.c("text.primary"));
        let bg = egui::Rect::from_min_size(pos, galley.size()).expand(r * 0.4);
        painter.rect_filled(bg, th.radius("sm"), th.c("bg.panel"));
        painter.rect_stroke(bg, th.radius("sm"), egui::Stroke::new(1.0, col), egui::StrokeKind::Outside);
        painter.galley(pos, galley, th.c("text.primary"));
    }
}
