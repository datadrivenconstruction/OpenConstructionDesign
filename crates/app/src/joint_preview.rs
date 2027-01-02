// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The joints of a family moved to look at them: a view state, never the model, until the person
//! chooses "Set as position". Sliders, Play and one 3D handle on the path of the chosen joint.

use crate::off_why::Why as _;
use ddc_geom::component::drag;
use ddc_geom::component::joint::{JointKind, Rigid};
use ddc_geom::component::{Built, Motion};
use ddc_geom::{v3, V3};
use ddc_model::{ElKey, SwingContacts};
use ddc_ui::widgets::Button;
use egui::{Key, Modifiers, Pos2, Rect, Sense, Stroke, Vec2};

use crate::dim_drag::Project;
use crate::dim_look::{edges, Edges};
use crate::grip::{self, Grab};
use crate::units::{format_length, unit_label, Units};

/// Seconds from one limit to the other while playing.
const SWEEP: f64 = 2.0;
const SAMPLES: usize = 48;
const TOUCH: f32 = 22.0;

pub struct Source {
    pub motion: Motion,
    /// Where the family draws it.
    pub drawn: Built,
    /// Positions saved on the part.
    pub saved: Vec<(String, f64)>,
}

/// What the path check says about the shown position.
#[derive(Clone, Debug, PartialEq)]
pub enum Meet {
    /// Nothing is moved away from where it is drawn.
    Drawn,
    /// No check covers this position.
    Unchecked,
    Clear,
    /// Elements met on the way here and the position of first contact.
    At(Vec<(ElKey, f64)>),
}

/// A moved body as one pane drew it.
struct Body {
    clip: Rect,
    faces: Vec<([Pos2; 3], [f32; 3])>,
    pass: u64,
    /// The depth of the eye under perspective; `None`: a parallel view.
    eye: Option<f32>,
}

#[derive(Default)]
pub struct JointPreview {
    key: String,
    src: Option<Source>,
    set: Vec<(String, f64)>,
    /// The joint of the handle and of Play.
    held: usize,
    /// Time Play began, in periods of the way there and back.
    play: Option<f64>,
    play_button: Option<Rect>,
    posed: Option<(Built, Edges)>,
    active: Option<Grab>,
    // several 3D panes show one preview: each pane owns only what it wrote, keyed by its corner
    pane: Pos2,
    pass: u64,
    drag_pane: Option<Pos2>,
    drag_pass: u64,
    knobs: Vec<(Rect, Rect, u64)>,
    bodies: Vec<Body>,
    eye: Option<f32>,
    focused: Option<(Pos2, u64)>,
    ctx: Option<egui::Context>,
    /// Frame the sliders were last drawn in.
    rows_pass: u64,
    // kept across parts
    seen_3d: Option<u64>,
    many: Option<(String, bool)>,
    #[cfg(test)]
    pub(crate) asked: u32,
    #[cfg(test)]
    pub(crate) sliders: Vec<egui::Id>,
    /// The sliders are greyed: no 3D view shows the movement.
    #[cfg(test)]
    pub(crate) greyed: bool,
}

/// `12°`, `250 mm`: a position of a joint.
pub fn position_text(kind: JointKind, v: f64, units: Units) -> String {
    match kind {
        JointKind::Hinge => format!("{:.0}°", v.to_degrees()),
        JointKind::Slide => format!("{} {}", format_length(v, units), unit_label(units)),
    }
}

fn parse_position(kind: JointKind, t: &str, units: Units) -> Option<f64> {
    match kind {
        JointKind::Hinge => crate::units::parse_locale_number(t.trim().trim_end_matches('°').trim_end(), crate::units::ui_decimal_mark()).ok().map(f64::to_radians),
        JointKind::Slide => crate::ui_kit::len_commit(t, units, f64::NEG_INFINITY, f64::INFINITY, crate::units::ui_decimal_mark()).ok(),
    }
}

fn step_of(kind: JointKind, units: Units) -> f64 {
    match kind {
        JointKind::Hinge => 5f64.to_radians(),
        JointKind::Slide => drag::step_of(units == Units::Imperial),
    }
}

impl JointPreview {
    /// Follows the part shown; `key` changes when it does, and a preview does not outlive it.
    pub fn follow(&mut self, key: &str, source: impl FnOnce() -> Option<Source>) {
        if self.key == key {
            return;
        }
        let src = source();
        let set = src.as_ref().map_or_else(Vec::new, |s| s.saved.clone());
        self.start(JointPreview { key: key.to_string(), src, set, ..Default::default() });
        self.held = self.free().first().copied().unwrap_or(0);
        self.repose();
    }

    pub fn is_for(&self, key: &str) -> bool {
        self.key == key
    }

    pub fn clear(&mut self) {
        self.start(JointPreview::default());
    }

    fn start(&mut self, mut new: JointPreview) {
        (new.seen_3d, new.many) = (self.seen_3d, self.many.take());
        #[cfg(test)]
        {
            new.asked = self.asked;
        }
        *self = new;
    }

    /// Whether the part of `key` has joints, asked once per state of the model.
    pub fn jointed(&mut self, key: &str, ask: impl FnOnce() -> bool) -> bool {
        if let Some(m) = self.many.as_ref().filter(|m| m.0 == key) {
            return m.1;
        }
        #[cfg(test)]
        {
            self.asked += 1;
        }
        let yes = ask();
        self.many = Some((key.to_string(), yes));
        yes
    }

    /// A 3D view is drawn in frame `pass`. True: it was not before.
    pub fn mark_3d(&mut self, pass: u64) -> bool {
        let new = !self.in_3d(pass);
        self.seen_3d = Some(pass);
        new
    }

    pub fn in_3d(&self, pass: u64) -> bool {
        self.seen_3d.is_some_and(|p| pass <= p + 1)
    }

    /// Ends Play when its sliders are no longer drawn: a closed section or panel.
    pub fn settle(&mut self, pass: u64) {
        self.drop_orphan(pass);
        if pass > self.rows_pass + 1 {
            self.play = None;
        }
    }

    pub fn stop(&mut self) {
        self.play = None;
    }

    /// Joints a person can move; driven ones follow them.
    pub fn free(&self) -> Vec<usize> {
        self.src.as_ref().map_or_else(Vec::new, |s| (0..s.motion.joints.len()).filter(|&k| !s.motion.joints[k].driven()).collect())
    }

    fn values(&self, set: &[(String, f64)]) -> Vec<f64> {
        self.src.as_ref().map_or_else(Vec::new, |s| s.motion.values(set))
    }

    pub fn value(&self, k: usize) -> f64 {
        self.values(&self.set).get(k).copied().unwrap_or(0.0)
    }

    pub fn set_value(&mut self, k: usize, raw: f64) {
        let Some(j) = self.src.as_ref().and_then(|s| s.motion.joints.get(k)) else { return };
        let (name, v) = (j.name.clone(), raw.clamp(j.min, j.max));
        self.set.retain(|x| x.0 != name);
        self.set.push((name, v));
        self.repose();
    }

    /// Positions shown that differ from the saved ones.
    pub fn unsaved(&self) -> Vec<(String, f64)> {
        let (now, was) = (self.values(&self.set), self.src.as_ref().map_or_else(Vec::new, |s| s.motion.values(&s.saved)));
        let Some(s) = self.src.as_ref() else { return vec![] };
        self.free().into_iter().filter(|&k| (now[k] - was[k]).abs() > 1e-9).map(|k| (s.motion.joints[k].name.clone(), now[k])).collect()
    }

    pub fn changed(&self) -> bool {
        !self.unsaved().is_empty()
    }

    fn repose(&mut self) {
        let changed = self.changed();
        self.posed = self.src.as_ref().filter(|_| changed).map(|s| {
            let mut b = s.drawn.clone();
            s.motion.pose(&mut b, &s.motion.values(&self.set));
            let e = edges(&b);
            (b, e)
        });
    }

    /// The bodies where they are shown, while that is not the saved position.
    pub fn posed(&self) -> Option<(&Built, &[(V3, V3)])> {
        self.posed.as_ref().map(|(b, e)| (b, e.as_slice()))
    }

    pub fn reset(&mut self) {
        self.set = self.src.as_ref().map_or_else(Vec::new, |s| s.saved.clone());
        self.play = None;
        self.active = None;
        self.repose();
    }

    pub fn playing(&self) -> bool {
        self.play.is_some()
    }

    /// Whether the keys belong to the handle, not to the view behind it.
    pub fn takes_keys(&self) -> bool {
        self.active.is_some() || self.focused.is_some_and(|f| self.fresh(f.1))
    }

    fn fresh(&self, pass: u64) -> bool {
        self.ctx.as_ref().is_some_and(|c| c.cumulative_pass_nr() <= pass + 1)
    }

    /// Whether Esc has something to put back here.
    pub fn takes_esc(&self) -> bool {
        self.takes_keys() || self.playing() || self.changed()
    }

    pub fn over(&self, p: Pos2) -> bool {
        self.active.is_some() || self.knobs.iter().any(|k| self.fresh(k.2) && k.0.contains(p) && k.1.contains(p))
    }

    /// The depth of the eye as the next handle's projection counts it; `None`: a parallel view.
    pub fn look_from(&mut self, eye: Option<f32>) {
        self.eye = eye;
    }

    /// Whether `p` is on the part where it is shown moved: the scene does not hold it there.
    pub fn over_body(&self, p: Pos2) -> bool {
        self.body_depth(p).is_some()
    }

    /// Whether something at `depth` under `p` lies behind the moved part.
    pub fn hides(&self, p: Pos2, depth: f32) -> bool {
        self.body_depth(p).is_some_and(|near| depth >= near)
    }

    /// Depth of the nearest face of the moved part under `p`, as its projection counts depth.
    fn body_depth(&self, p: Pos2) -> Option<f32> {
        let side = |a: Pos2, b: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        let under = self.bodies.iter().filter(|b| self.fresh(b.pass) && b.clip.contains(p));
        under
            .flat_map(|b| b.faces.iter().map(move |f| (f, b.eye)))
            .filter_map(|((t, z), eye)| {
                let s = [side(t[1], t[2]), side(t[2], t[0]), side(t[0], t[1])];
                let all = s[0] + s[1] + s[2];
                let inside = s.iter().all(|v| *v >= 0.0) || s.iter().all(|v| *v <= 0.0);
                (inside && all.abs() > 1e-3).then(|| match eye {
                    // under perspective the screen is linear in one over the distance
                    Some(eye) => eye + all / (s[0] / (z[0] - eye) + s[1] / (z[1] - eye) + s[2] / (z[2] - eye)),
                    None => (s[0] * z[0] + s[1] * z[1] + s[2] * z[2]) / all,
                })
            })
            .min_by(f32::total_cmp)
    }

    /// Drops a pull whose pane was not drawn in the last frame: closed or moved.
    fn drop_orphan(&mut self, pass: u64) {
        if pass > self.drag_pass + 1 {
            self.active = None;
        }
    }

    /// Esc over a view puts the saved position back; a pull keeps Esc for itself.
    pub fn esc(&mut self, ui: &egui::Ui) {
        if self.changed() && self.active.is_none() && !crate::shell::pane_focus::keys_taken(ui.ctx()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.reset();
        }
    }

    fn moved(&self) -> Vec<usize> {
        let Some(s) = self.src.as_ref() else { return vec![] };
        let now = s.motion.values(&self.set);
        self.free().into_iter().filter(|&k| (now[k] - s.motion.joints[k].rest).abs() > 1e-9).collect()
    }

    /// Whether a joint is away from where the family draws it, saved or not.
    pub fn off_rest(&self) -> bool {
        !self.moved().is_empty()
    }

    /// What the last check says about the shown position. A check moves one joint with the
    /// others drawn, so two moved at once are never judged.
    pub fn meeting(&self, contacts: Option<&SwingContacts>) -> Meet {
        let Some(s) = self.src.as_ref() else { return Meet::Drawn };
        let now = s.motion.values(&self.set);
        let moved = self.moved();
        let [k] = moved[..] else {
            return if moved.is_empty() { Meet::Drawn } else { Meet::Unchecked };
        };
        let Some(c) = contacts else { return Meet::Unchecked };
        let j = &s.motion.joints[k];
        let by = now[k] - j.rest;
        let met: Vec<(ElKey, f64)> = c
            .ways
            .iter()
            .filter(|w| w.0 == j.name && (w.4 - w.1) * by > 0.0 && by.abs() + 1e-9 >= (w.3 - w.1).abs())
            .map(|w| (w.2.clone(), w.3))
            .collect();
        match met.is_empty() {
            false => Meet::At(met),
            true if c.whole => Meet::Clear,
            true => Meet::Unchecked,
        }
    }

    /// The name and kind of the joint a `Meet` is about.
    pub fn held_kind(&self) -> Option<JointKind> {
        self.src.as_ref()?.motion.joints.get(self.held).map(|j| j.kind)
    }

    /// A point of what joint `k` carries, where the family draws it: far from the axis, so that
    /// its path can be told from the axis.
    fn anchor(&self, k: usize) -> Option<V3> {
        let s = self.src.as_ref()?;
        let j = s.motion.joints.get(k)?;
        let of = s.motion.vertex_joints(&s.drawn);
        let mine: Vec<V3> = s.drawn.mesh.positions.iter().zip(of).filter(|(_, o)| *o == Some(k)).map(|(p, _)| *p).collect();
        let first = *mine.first()?;
        let (lo, hi) = mine.iter().fold((first, first), |(a, b), p| (v3(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z)), v3(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z))));
        let mid = (lo + hi) * 0.5;
        if j.kind == JointKind::Slide {
            return Some(mid);
        }
        let foot = |p: V3| j.point + j.dir * (p - j.point).dot(j.dir);
        let out = |p: V3| p - foot(p);
        let far = mine.iter().copied().max_by(|a, b| out(*a).len().total_cmp(&out(*b).len()))?;
        let toward = if out(mid).len() > 1e-6 { out(mid) } else { out(far) };
        (toward.len() > 1e-9).then(|| foot(mid) + toward.normalized() * out(far).len())
    }

    /// Where the anchor of joint `k` is at each position between the limits.
    fn path(&self, k: usize, anchor: V3) -> Vec<(f64, V3)> {
        let Some(s) = self.src.as_ref() else { return vec![] };
        let j = &s.motion.joints[k];
        (0..=SAMPLES)
            .map(|i| {
                let v = j.min + (j.max - j.min) * i as f64 / SAMPLES as f64;
                let mut set = self.set.clone();
                set.retain(|x| x.0 != j.name);
                set.push((j.name.clone(), v));
                let frames: Vec<Rigid> = s.motion.frames(&s.motion.values(&set));
                (v, frames[k].point(anchor))
            })
            .collect()
    }

    /// Moves along while playing; any press or Esc stops it where it is.
    fn tick(&mut self, ui: &egui::Ui) {
        let Some(start) = self.play else { return };
        let play_button = self.play_button;
        let stop = ui.input_mut(|i| {
            let pressed = i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !play_button.is_some_and(|r| r.contains(p)));
            pressed || i.consume_key(Modifiers::NONE, Key::Escape)
        });
        let Some(j) = self.src.as_ref().and_then(|s| s.motion.joints.get(self.held)) else { return };
        let (min, max) = (j.min, j.max);
        if stop {
            self.play = None;
            return;
        }
        let t = (ui.input(|i| i.time) / (2.0 * SWEEP) - start).rem_euclid(1.0);
        let u = 1.0 - (2.0 * t - 1.0).abs();
        self.set_value(self.held, min + (max - min) * u);
        ui.ctx().request_repaint();
    }

    pub(crate) fn toggle_play(&mut self, now: f64) {
        if self.play.take().is_some() {
            return;
        }
        let Some(j) = self.src.as_ref().and_then(|s| s.motion.joints.get(self.held)) else { return };
        // from where it stands, towards the upper limit
        let u = ((self.value(self.held) - j.min) / (j.max - j.min).max(1e-9)).clamp(0.0, 1.0);
        self.play = Some(now / (2.0 * SWEEP) - u / 2.0);
    }

    /// The chosen joint held at a share of its travel, for pictures (`joint-demo`).
    pub fn hold(&mut self, share: f64) -> Result<(), String> {
        let j = self.src.as_ref().and_then(|s| s.motion.joints.get(self.held)).ok_or("no joint yet")?;
        let v = j.min + (j.max - j.min) * share;
        self.set_value(self.held, v);
        Ok(())
    }

    /// Sliders, typed values, Play and, with `save`, "Set as position". True: save asked.
    pub fn rows(&mut self, ui: &mut egui::Ui, units: Units, save: bool) -> bool {
        self.rows_pass = ui.ctx().cumulative_pass_nr();
        #[cfg(test)]
        self.sliders.clear();
        self.tick(ui);
        let th = ddc_ui::theme::of(ui.ctx());
        let free = self.free();
        let mut focus = false;
        for &k in &free {
            let Some(j) = self.src.as_ref().map(|s| &s.motion.joints[k]) else { break };
            let (name, kind, min, max) = (j.name.clone(), j.kind, j.min, j.max);
            let shown = position_text(kind, self.value(k), units);
            let id = egui::Id::new(("ddc.joint", &self.key, &name));
            let mut text = ui.data(|d| d.get_temp::<(String, String)>(id)).filter(|t| t.0 == shown).map_or_else(|| shown.clone(), |t| t.1);
            let mut typed = None;
            crate::ui_kit::props(ui, &format!("joint.list.{name}"), |ui| {
                let limits = format!("{} – {}", position_text(kind, min, units), position_text(kind, max, units));
                typed = crate::ui_kit::kv_edit(ui, &name, &mut text, "", &limits);
            });
            if let Some(t) = typed.filter(|t| t.trim() != shown) {
                use ddc_ui::widgets::field::{note_refusal, within, Refusal, Why};
                // half of the last digit shown: a limit typed as it reads is taken
                let slack = if kind == JointKind::Slide { 0.0005 } else { 0.5f64.to_radians() };
                match parse_position(kind, &t, units).ok_or(Why::NotNumber).and_then(|v| {
                    let range = || Why::Range { lo: position_text(kind, min, units), hi: position_text(kind, max, units) };
                    within(v, min, max, slack).ok_or_else(range)
                }) {
                    Ok(v) => {
                        self.play = None;
                        self.held = k;
                        self.set_value(k, v);
                    }
                    Err(why) => {
                        note_refusal(ui.ctx(), Refusal { label: name.clone(), why, open: false });
                        text = shown.clone();
                    }
                }
            }
            ui.data_mut(|d| d.insert_temp(id, (shown.clone(), text)));
            let mut v = self.value(k);
            ui.spacing_mut().slider_width = (ui.available_width() - 16.0).max(80.0);
            let r = ui.add(egui::Slider::new(&mut v, min..=max).show_value(false)).on_hover_text(crate::tr("fe.joint.tip", &[]));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, format!("{name} {shown}")));
            #[cfg(test)]
            self.sliders.push(r.id);
            if r.has_focus() {
                // Esc would otherwise drop the focus before the preview hears of it
                ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() }));
            }
            focus |= r.has_focus();
            if r.changed() {
                self.play = None;
                self.held = k;
                self.set_value(k, v);
            } else if r.has_focus() {
                self.held = k;
            }
        }
        if free.is_empty() {
            return false;
        }
        let mut ask = false;
        ui.horizontal_wrapped(|ui| {
            let still = th.reduced_motion;
            let label = crate::tr(if self.playing() { "fe.joint.stop" } else { "fe.joint.play" }, &[]);
            let r = ui.add_enabled_ui(!still, |ui| Button::secondary(&label).show(ui, &th)).inner;
            self.play_button = Some(r.rect);
            if r.why_hover(crate::tr("fe.joint.reduced", &[])).clicked() {
                self.toggle_play(ui.input(|i| i.time));
                ui.ctx().request_repaint();
            }
            let changed = self.changed();
            if save {
                let r = ui.add_enabled_ui(changed, |ui| Button::primary(&crate::tr("fe.joint.set", &[])).show(ui, &th)).inner;
                ask = r.on_hover_text(crate::tr("fe.joint.set_tip", &[])).why_off("unchanged").clicked();
            }
            if crate::off_why::gate(ui, changed, "unchanged", |ui| Button::quiet(&crate::tr("fe.joint.reset", &[])).show(ui, &th)).inner.clicked() {
                self.reset();
            }
        });
        if focus && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.reset();
        }
        ask
    }

    /// [`Self::handle`] while the view's tool leaves the pointer to it; else this pane lets go.
    pub fn handle_if(&mut self, on: bool, ui: &mut egui::Ui, id: egui::Id, clip: Rect, project: &Project<'_>, units: Units) {
        if on {
            return self.handle(ui, id, clip, project, units);
        }
        let pane = clip.min;
        self.knobs.retain(|k| k.0.min != pane);
        self.bodies.retain(|b| b.clip.min != pane);
        self.focused = self.focused.filter(|f| f.0 != pane);
        if self.drag_pane == Some(pane) {
            self.active = None;
        }
    }

    /// The handle of the chosen joint on its path: an arc for a hinge, a line for a slide.
    pub fn handle(&mut self, ui: &mut egui::Ui, id: egui::Id, clip: Rect, project: &Project<'_>, units: Units) {
        self.ctx = Some(ui.ctx().clone());
        let (pane, pass) = (clip.min, ui.ctx().cumulative_pass_nr());
        self.pane = pane;
        self.drop_orphan(pass);
        if self.drag_pane == Some(pane) {
            self.drag_pass = pass;
        }
        self.pass = pass;
        self.knobs.retain(|k| k.0.min != pane && pass <= k.2 + 1);
        self.bodies.retain(|b| b.clip.min != pane && pass <= b.pass + 1);
        self.focused = self.focused.filter(|f| f.0 != pane);
        if let Some((b, _)) = &self.posed {
            let tris = b.mesh.triangles.iter().flat_map(|t| {
                let seen = seen_part(t.map(|i| b.mesh.positions[i as usize]), project);
                (2..seen.len()).map(move |i| {
                    let (a, b, c) = (seen[0], seen[i - 1], seen[i]);
                    ([a.0, b.0, c.0], [a.1, b.1, c.1])
                })
            });
            let faces = tris.filter(|t| clip.intersects(Rect::from_points(&t.0))).collect();
            self.bodies.push(Body { clip, faces, pass, eye: self.eye });
        }
        // a pull in another pane is that pane's to move and to end
        let foreign = self.active.is_some() && self.drag_pane != Some(pane);
        let k = self.held;
        let Some((name, kind, min, max)) = self.src.as_ref().and_then(|s| s.motion.joints.get(k)).filter(|j| !j.driven()).map(|j| (j.name.clone(), j.kind, j.min, j.max)) else {
            return;
        };
        let Some(anchor) = self.anchor(k) else { return };
        let path: Vec<(f64, Pos2)> = self.path(k, anchor).into_iter().filter_map(|(v, p)| Some((v, project(p)?.0))).collect();
        let value = self.value(k);
        let Some(knob) = path.iter().min_by(|a, b| (a.0 - value).abs().total_cmp(&(b.0 - value).abs())).map(|x| x.1) else { return };
        let hit = Rect::from_center_size(knob, Vec2::splat(2.0 * TOUCH));
        if !clip.intersects(hit) && self.active.is_none() {
            return;
        }
        self.knobs.push((clip, hit, pass));
        let resp = ui.interact(hit, id.with(("joint", &name, pane.x as i32, pane.y as i32)), Sense::click_and_drag());
        let resp = resp.on_hover_text(crate::tr("fe.joint.tip", &[]));
        let shown = position_text(kind, value, units);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, format!("{name} {shown}")));
        // a pull that leaves the view ends there
        if !foreign && self.active.as_ref().is_some_and(|a| a.pointer) && !ui.input(|i| i.pointer.latest_pos().is_some_and(|p| clip.contains(p))) {
            self.active = None;
        }
        let step = step_of(kind, units);
        let window = (max - min) / 4.0;
        let parse = |t: &str| parse_position(kind, t, units);
        let track = |a: &Grab, p: Pos2| {
            nearest(&path, p, a.value, window).map(|v| drag::snap(v, step))
        };
        let focused = !foreign && grip::answer(ui, &resp, self, grip::Spec { index: k, value, at: knob, along: Vec2::ZERO, step, pressed: false, parse: &parse, track: &track });
        if focused {
            self.focused = Some((pane, pass));
            if self.active.is_none() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.reset();
            }
        }
        let th = ddc_ui::theme::of(ui.ctx());
        let painter = ui.painter_at(clip);
        let hot = self.active.is_some() || resp.hovered() || focused;
        let col = th.c("accent");
        painter.add(egui::Shape::line(path.iter().map(|x| x.1).collect(), Stroke::new(if hot { 2.5 } else { 1.5 }, col)));
        painter.circle(knob, if hot { 9.0 } else { 7.0 }, col, Stroke::new(if focused { 2.5 } else { 1.0 }, th.c("text.primary")));
        let typed = self.active.as_ref().map(|a| a.typed.clone()).filter(|t| !t.is_empty());
        let label = typed.map_or_else(|| format!("{name} {shown}"), |t| format!("{name} {t}|"));
        let font = egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION);
        let galley = painter.layout_no_wrap(label, font, th.c("text.primary"));
        let at = (knob + Vec2::new(14.0, -galley.size().y - 8.0)).min(clip.max - galley.size() - Vec2::splat(4.0)).max(clip.min + Vec2::splat(4.0));
        painter.rect_filled(Rect::from_min_size(at, galley.size()).expand(3.0), 3.0, th.c("canvas.paper"));
        painter.galley(at, galley, th.c("text.primary"));
    }
}

/// The part of a triangle in front of the near plane, on screen with depths. The plane is where
/// `project` stops answering, so a cut edge is found by halving it.
fn seen_part(corners: [V3; 3], project: &Project<'_>) -> Vec<(Pos2, f32)> {
    let mut out = Vec::with_capacity(4);
    for i in 0..3 {
        let (a, b) = (corners[i], corners[(i + 1) % 3]);
        let (on_a, on_b) = (project(a), project(b));
        out.extend(on_a);
        if on_a.is_some() != on_b.is_some() {
            let (mut near, mut far) = if on_a.is_some() { (a, b) } else { (b, a) };
            for _ in 0..24 {
                let mid = (near + far) * 0.5;
                if project(mid).is_some() {
                    near = mid;
                } else {
                    far = mid;
                }
            }
            out.extend(project(near));
        }
    }
    out
}

/// The position on a path on screen nearest to `p`, within `window` of `from` so that a path
/// that crosses itself in the view does not jump.
fn nearest(path: &[(f64, Pos2)], p: Pos2, from: f64, window: f64) -> Option<f64> {
    let mut best: Option<(f32, f64)> = None;
    for s in path.windows(2) {
        let ((va, a), (vb, b)) = (s[0], s[1]);
        let d = b - a;
        let t = if d.length_sq() > 1e-6 { ((p - a).dot(d) / d.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
        let v = va + (vb - va) * t as f64;
        let far = (a + d * t).distance(p);
        if (v - from).abs() <= window && best.is_none_or(|b| far < b.0) {
            best = Some((far, v));
        }
    }
    best.map(|b| b.1)
}

impl grip::Host for JointPreview {
    fn grab(&mut self) -> &mut Option<Grab> {
        &mut self.active
    }

    fn started(&mut self) {
        self.play = None;
        self.drag_pane = Some(self.pane);
        self.drag_pass = self.pass;
    }

    fn set(&mut self, index: usize, raw: f64) {
        self.play = None;
        self.set_value(index, raw);
        let v = self.value(index);
        if let Some(a) = self.active.as_mut() {
            // a fast pull is followed over several frames
            if a.value != v {
                if let Some(ctx) = &self.ctx {
                    ctx.request_repaint();
                }
            }
            a.value = v;
        }
    }

    // only a view: there is nothing to write
    fn release(&mut self) {
        self.active = None;
    }

    fn back(&mut self) {
        match self.active.take() {
            Some(a) => self.set_value(a.index, a.start),
            None => self.reset(),
        }
    }
}

#[cfg(test)]
#[path = "joint_preview_tests.rs"]
mod tests;
