// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every command of the views, files, settings, help and assistant, pressed on a plan, in 3D, on
//! a sheet and on a drafting view in a small window. Per press, on a fresh app and thread:
//! - something answers: the picture changes (the 3D pass too), a system window is asked for or
//!   the program's own window is told to change; never nothing;
//! - a window it opens lies whole on the screen and goes away by Esc.
//! Every button of the ribbon is clicked too, on a plan, in 3D, in a section and in an elevation: it
//! answers, or says why it is off.
//! The lists of exceptions carry a reason each; an entry that is not needed fails.
use super::*;
use std::collections::BTreeMap;

/// Id prefixes of the commands pressed here.
const PRESSED: [&str; 9] = ["view.", "file.", "app.", "help.", "ai.", "ann.", "data.", "set.", "ui."];
const SMALL: egui::Vec2 = egui::vec2(800.0, 520.0);
/// Wide enough for the band to show most of its buttons.
const WIDE: egui::Vec2 = egui::vec2(2560.0, 1000.0);
/// Tests one view's ribbon buttons are cut into; the runner spreads tests, not their insides.
const PARTS: usize = 4;

/// (id, view or `*`, why the picture stays as it was).
const STILL: &[(&str, &str, &str)] = &[
    ("view.zoom_fit", "D3", "the 3D view just opened is fitted already"),
    ("view.zoom_fit", "Sheet", "the sheet just opened is fitted already"),
    ("view.zoom_fit", "Drafting", "the drafting view just opened is fitted already"),
    ("view.zoom_fit", "Section", "the section just opened is fitted already"),
    ("view.zoom_fit", "Elevation", "the elevation just opened is fitted already"),
];
/// (id, why its window stays after Esc).
const KEEPS_WINDOW: &[(&str, &str)] = &[
    ("help.tutorial", "the steps stand beside the drawing, whose tools take Esc"),
    ("view.vg_3d", "a tool card over the canvas: Esc belongs to the canvas"),
    ("ui.panel.browser", "a panel, closed by its own command"),
];
/// Frames a command may take that first draws the picture its form attaches.
const LATE: usize = 34;
/// Longer than the navigation hint of the 3D view stays, s.
const HINT_GONE: f64 = 25.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    Plan,
    D3,
    Sheet,
    Drafting,
    Section,
    Elevation,
}

/// The views a ribbon button is clicked on.
const BUTTON_VIEWS: [On; 4] = [On::Plan, On::D3, On::Section, On::Elevation];

fn app_on(on: On) -> EditorApp {
    let mut a = app_for(Scenario::Project);
    match on {
        On::Plan => {}
        On::D3 => a.view3d = true,
        On::Sheet => ddc_app::sheet_view::open(ec::ids(&a.ed.model, "sheet")[0]),
        On::Drafting => {
            let id = a.ed.model.add_drafting("Detail", 20.0).unwrap();
            a.ed.reload().unwrap();
            ddc_app::drafting_view::open(id);
        }
        On::Section | On::Elevation => {
            use ddc_model::{SectionSpec, ViewKind};
            // both look north: through the middle of the house, and at it from outside
            let (kind, y, depth) = match on {
                On::Section => (ViewKind::Section, 3.0, 4.0),
                _ => (ViewKind::Elevation, -2.0, 10.0),
            };
            let (a0, b0) = ((-1.0, y), (11.0, y));
            let spec = SectionSpec { kind, name: "V".into(), a: a0, b: b0, depth, far_clip: false, steps: vec![] };
            let id = a.ed.model.add_view_def(&spec).unwrap();
            a.ed.reload().unwrap();
            a.open_view(id);
            assert_eq!(a.section, Some(id), "{on:?} is on screen");
        }
    }
    a
}

struct Stage {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    /// The navigation hint of the 3D view is still to go.
    hint: bool,
    size: egui::Vec2,
    /// Named radio buttons of the last frame.
    radios: Vec<(String, egui::Rect)>,
}

struct Shot {
    shapes: Vec<egui::epaint::ClippedShape>,
    /// The 3D passes, by view.
    passes: BTreeMap<u32, u64>,
    /// System dialogs and folder windows asked for so far.
    os: u32,
    /// What the program's own window was told: full screen, size, title.
    window: Vec<egui::ViewportCommand>,
    windows: BTreeSet<String>,
    layers: Vec<(egui::LayerId, egui::Rect)>,
    /// Painted texts, one line each.
    texts: BTreeSet<String>,
    said: Option<String>,
}

fn painted(s: &egui::Shape, out: &mut BTreeSet<String>) {
    match s {
        egui::Shape::Vec(v) => v.iter().for_each(|x| painted(x, out)),
        egui::Shape::Text(t) => {
            out.insert(t.galley.text().replace('\n', " "));
        }
        _ => {}
    }
}

/// A paint callback is a new object every frame: it compares by its place, its content by `passes`.
fn same_shape(a: &egui::Shape, b: &egui::Shape) -> bool {
    match (a, b) {
        (egui::Shape::Callback(x), egui::Shape::Callback(y)) => x.rect == y.rect,
        (egui::Shape::Vec(x), egui::Shape::Vec(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_shape(x, y))
        }
        _ => a == b,
    }
}

impl Shot {
    fn same_picture(&self, o: &Shot) -> bool {
        self.passes == o.passes
            && self.shapes.len() == o.shapes.len()
            && self.shapes.iter().zip(&o.shapes).all(|(a, b)| a.clip_rect == b.clip_rect && same_shape(&a.shape, &b.shape))
    }

    /// Nothing answered since `was`: no picture, no system window, no new order to the window.
    /// An order given in `was` and not repeated is no answer.
    fn silent(&self, was: &Shot) -> bool {
        let ordered = !self.window.is_empty() && self.window != was.window;
        self.same_picture(was) && self.os == was.os && !ordered
    }

    /// What is not as it was, for the text of a failure.
    fn news(&self, was: &Shot) -> String {
        let mut out = vec![];
        if self.passes != was.passes {
            out.push(format!("3D passes {:?} -> {:?}", was.passes, self.passes));
        }
        if self.os != was.os {
            out.push(format!("system windows {} -> {}", was.os, self.os));
        }
        if self.window != was.window {
            out.push(format!("orders to the window {:?} -> {:?}", was.window, self.window));
        }
        if self.windows != was.windows {
            out.push(format!("windows {:?} -> {:?}", was.windows, self.windows));
        }
        if self.shapes.len() != was.shapes.len() {
            out.push(format!("{} -> {} shapes", was.shapes.len(), self.shapes.len()));
        }
        let moved = self.shapes.iter().zip(&was.shapes).enumerate();
        let mut moved = moved.filter(|(_, (a, b))| a.clip_rect != b.clip_rect || !same_shape(&a.shape, &b.shape));
        if let Some((i, (a, b))) = moved.next() {
            let text = |s: &egui::Shape| match s {
                egui::Shape::Text(t) => format!("text {:?} at {:?}", t.galley.text(), t.pos),
                _ => format!("{:?}", s.visual_bounding_rect()),
            };
            out.push(format!("shape {i}: {} -> {}, {} more", text(&b.shape), text(&a.shape), moved.count()));
        }
        out.join("; ")
    }
}

impl Stage {
    fn new(on: On) -> Self {
        Self::sized(on, SMALL)
    }

    fn sized(on: On, size: egui::Vec2) -> Self {
        Stage { a: app_on(on), ctx: new_ctx(), t: 0.0, hint: on == On::D3, size, radios: vec![] }
    }

    /// A click with the mouse at `at`, which then leaves the window; `linger` rests on the place
    /// first, long enough for its tooltip.
    fn tap(&mut self, at: egui::Pos2, linger: bool) -> Vec<Shot> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut out = vec![self.frame(vec![egui::Event::PointerMoved(at)])];
        if linger {
            out.extend((0..4).map(|_| self.frame(vec![])));
        }
        out.push(self.frame(vec![button(true)]));
        out.push(self.frame(vec![button(false)]));
        out.push(self.frame(vec![egui::Event::PointerGone]));
        out.extend((0..3).map(|_| self.frame(vec![])));
        out
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Shot {
        self.t += 0.5;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let mut out = self.ctx.run(input, |c| a.ui(c, None));
        let window = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
        let mut windows = BTreeSet::new();
        if let Some(u) = out.platform_output.accesskit_update {
            let root = u.tree.as_ref().map(|tr| tr.root);
            self.radios.clear();
            for (id, node) in u.nodes {
                if let (accesskit::Role::RadioButton, Some(l), Some(b)) = (node.role(), node.label(), node.bounds()) {
                    let r = egui::Rect::from_min_max(
                        egui::pos2(b.x0 as f32, b.y0 as f32),
                        egui::pos2(b.x1 as f32, b.y1 as f32),
                    );
                    self.radios.push((l.to_string(), r));
                }
                if node.role() == accesskit::Role::Window && Some(id) != root {
                    windows.insert(node.label().unwrap_or("").to_string());
                }
            }
        }
        if self.ctx.memory(|m| m.top_modal_layer()).is_some() {
            windows.insert("<modal>".into());
        }
        let layers = self.ctx.memory(|m| {
            let ids = m.areas().visible_layer_ids();
            ids.into_iter().filter_map(|l| m.area_rect(l.id).map(|r| (l, r))).collect()
        });
        let (passes, os) = (ddc_app::viewport::drawn_passes(&self.ctx), ddc_app::file_pick::os_asks());
        let mut texts = BTreeSet::new();
        out.shapes.iter().for_each(|s| painted(&s.shape, &mut texts));
        Shot { shapes: out.shapes, passes, os, window, windows, layers, texts, said: self.a.ed.status.clone() }
    }

    /// Frames until two in a row draw the same picture. The 3D hint leaves by itself after its time
    /// on screen: that is let pass here, or it would count as the answer of a later command.
    fn rest(&mut self) -> Option<Shot> {
        if std::mem::take(&mut self.hint) {
            let with = self.rest()?;
            self.t += HINT_GONE;
            let without = self.rest()?;
            let why = self.ctx.data(|d| d.get_temp::<String>(egui::Id::new("layout.v3d_hint_why")));
            assert!(!without.same_picture(&with), "the 3D view showed no hint, or it stays; without a place: {why:?}");
            return Some(without);
        }
        let mut last = self.frame(vec![]);
        for _ in 0..20 {
            let next = self.frame(vec![]);
            if next.same_picture(&last) {
                return Some(next);
            }
            last = next;
        }
        None
    }

    fn esc(&mut self) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }
}

/// The frames after a command, and whether all of them were silent.
fn after(s: &mut Stage, was: &Shot) -> (Vec<Shot>, bool) {
    let mut shots: Vec<Shot> = (0..4).map(|_| s.frame(vec![])).collect();
    let mut still = shots.iter().all(|x| x.silent(was));
    while still && shots.len() < LATE {
        shots.push(s.frame(vec![]));
        still = shots.last().unwrap().silent(was);
        if !still {
            shots.extend((0..3).map(|_| s.frame(vec![])));
        }
    }
    (shots, still)
}

/// The first frame that was not silent, and what changed in it; empty when all were.
fn first_news(shots: &[Shot], was: &Shot) -> String {
    let first = shots.iter().enumerate().find(|(_, x)| !x.silent(was));
    first.map(|(i, x)| format!("frame {i}: {}", x.news(was))).unwrap_or_default()
}

fn press(id: &str, on: On) -> Vec<String> {
    let tag = format!("{on:?}[{id}]");
    let mut s = Stage::new(on);
    let Some(was) = s.rest() else {
        return vec![format!("{tag}: the view never comes to rest")];
    };
    s.a.run(id);
    let (shots, still) = after(&mut s, &was);
    let mut bad = vec![];
    let listed = STILL.iter().any(|(k, v, _)| *k == id && (*v == "*" || *v == format!("{on:?}")));
    if still && !listed {
        bad.push(format!("{tag}: nothing on the screen changed"));
    } else if listed && !still {
        bad.push(format!("{tag}: the screen changed, remove it from STILL; {}", first_news(&shots, &was)));
    }

    let now = shots.last().unwrap();
    let opened: Vec<&String> = now.windows.difference(&was.windows).collect();
    if opened.is_empty() {
        return bad;
    }
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, SMALL).expand(1.0);
    for (l, r) in &now.layers {
        let new = !was.layers.iter().any(|(k, _)| k == l);
        if new && l.order != egui::Order::Tooltip && !screen.contains_rect(*r) {
            bad.push(format!("{tag}: {opened:?} lies at {r:?}, off the screen"));
        }
    }
    let opened: Vec<String> = opened.into_iter().cloned().collect();
    // a list or a field in the window may take the first press
    for _ in 0..3 {
        s.esc();
    }
    let left = s.frame(vec![]).windows;
    let stays: Vec<&String> = opened.iter().filter(|w| left.contains(*w)).collect();
    let keeps = KEEPS_WINDOW.iter().any(|(k, _)| *k == id);
    if !stays.is_empty() && !keeps {
        bad.push(format!("{tag}: {stays:?} stays after Esc"));
    } else if stays.is_empty() && keeps {
        bad.push(format!("{tag}: Esc closes it, remove it from KEEPS_WINDOW"));
    }
    bad
}

fn press_all(on: On) {
    isolate();
    let ids: Vec<String> =
        swept().into_iter().filter(|id| PRESSED.iter().any(|p| id.starts_with(p))).collect();
    let mut bad = vec![];
    for chunk in ids.chunks(PAR) {
        let runs: Vec<_> = chunk
            .iter()
            .map(|id| {
                let id2 = id.clone();
                (id.clone(), on_thread(format!("press:{on:?}:{id}"), move || press(&id2, on)))
            })
            .collect();
        for (id, h) in runs {
            match h.join() {
                Ok(v) => bad.extend(v),
                Err(p) => bad.push(format!("{on:?}[{id}]: panicked: {}", panic_text(&*p))),
            }
        }
    }
    eprintln!("commands pressed on {on:?}: {}", ids.len());
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn view_commands_answer_on_a_plan() {
    press_all(On::Plan);
}

#[test]
fn view_commands_answer_in_3d() {
    press_all(On::D3);
}

#[test]
fn view_commands_answer_on_a_sheet() {
    press_all(On::Sheet);
}

#[test]
fn view_commands_answer_on_a_drafting_view() {
    press_all(On::Drafting);
}

/// Every button of the ribbon with its tab: on the band, under an arrow or in a More list.
fn ribbon_buttons() -> Vec<(String, String)> {
    let (reg, ex) = (Registry::builtin(), exempt());
    let mut seen = BTreeSet::new();
    let mut out = vec![];
    for tab in reg.tabs() {
        for c in reg.on_tab(&tab) {
            for id in std::iter::once(&c.id).chain(&c.variants) {
                if reg.get(id).is_some() && !ex.contains(id.as_str()) && seen.insert(id.clone()) {
                    out.push((id.clone(), tab.clone()));
                }
            }
        }
    }
    out
}

/// A place on the button that runs the tool, clear of the arrow under its caption.
fn spot(r: egui::Rect) -> egui::Pos2 {
    egui::pos2(r.center().x, (r.top() + 8.0).min(r.center().y))
}

/// The tool whose variant `id` is.
fn folded_parent<'a>(reg: &'a Registry, id: &str) -> Option<&'a str> {
    reg.all().iter().find(|c| c.variants.iter().any(|v| v == id)).map(|c| c.id.as_str())
}

/// Clicks the button with the mouse. A greyed one says its reason under the pointer and again when
/// pressed; any other changes the picture, asks for a system window or orders the program's own.
/// A command of a folded group is taken from its list. `dead` empties the handler first.
fn press_button(id: &str, tab: &str, on: On, dead: bool, size: egui::Vec2) -> Vec<String> {
    use ddc_ui::widgets::ribbon::button_rect;
    let tag = format!("{on:?}[{id}]");
    let reg = Registry::builtin();
    let mut s = Stage::sized(on, size);
    if dead {
        s.a.register_command(id, |_| {});
    }
    s.a.sh.ribbon.set_tab(tab, &reg.tabs());
    let Some(was) = s.rest() else {
        return vec![format!("{tag}: the view never comes to rest")];
    };
    if s.a.sh.ribbon.hidden.contains(id) {
        return vec![];
    }
    let off = (!s.a.sh.ribbon.enabled(&reg, id)).then(|| s.a.sh.ribbon.off_reason(&s.a.sh.cat, &reg, id));
    let split = s.a.sh.ribbon.split.clone();
    let own = button_rect(&s.ctx, id);
    // the variants of a folded group stand only in its list, under the button of their tool
    let Some(at) = own.or_else(|| button_rect(&s.ctx, folded_parent(&reg, id)?)).map(spot) else {
        return vec![format!("{tag}: no button on the tab {tab}")];
    };
    let mut shots = s.tap(at, own.is_some() && off.is_some());
    // it stood in a list: the click opened the list, its row runs the tool
    match button_rect(&s.ctx, &format!("{id}#row")) {
        Some(row) => shots.extend(s.tap(row.center(), off.is_some())),
        None if own.is_none() => return vec![format!("{tag}: not in the list of its group on the tab {tab}")],
        None => {}
    }
    if let Some(why) = off {
        let mut bad = vec![];
        if why.trim().is_empty() {
            bad.push(format!("{tag}: greyed without a reason"));
        }
        if !shots.iter().any(|x| x.texts.contains(&why)) {
            bad.push(format!("{tag}: greyed, and the tooltip does not say {why:?}"));
        }
        let said = &shots.last().unwrap().said;
        if said.as_deref() != Some(why.as_str()) {
            bad.push(format!("{tag}: greyed, pressed, and {said:?} is said, not {why:?}"));
        }
        return bad;
    }
    // the variant picked last stays on the face of its button: that alone is no answer
    s.a.sh.ribbon.split = split;
    s.frame(vec![]);
    let ordered = shots.iter().any(|x| x.os != was.os || (!x.window.is_empty() && x.window != was.window));
    let still = !ordered && after(&mut s, &was).1;
    let listed = STILL.iter().any(|(k, v, _)| *k == id && (*v == "*" || *v == format!("{on:?}")));
    if still && !listed {
        return vec![format!("{tag}: pressed on the tab {tab}, nothing answers")];
    }
    vec![]
}

fn press_buttons(on: On, part: usize) {
    isolate();
    let jobs: Vec<(String, String)> = ribbon_buttons().into_iter().skip(part).step_by(PARTS).collect();
    assert!(!jobs.is_empty());
    let mut bad = vec![];
    for chunk in jobs.chunks(PAR) {
        let runs: Vec<_> = chunk
            .iter()
            .cloned()
            .map(|(id, tab)| {
                let name = id.clone();
                (name, on_thread(format!("button:{on:?}:{id}"), move || press_button(&id, &tab, on, false, WIDE)))
            })
            .collect();
        for (id, h) in runs {
            match h.join() {
                Ok(v) => bad.extend(v),
                Err(p) => bad.push(format!("{on:?}[{id}]: panicked: {}", panic_text(&*p))),
            }
        }
    }
    eprintln!("ribbon buttons pressed on {on:?}, part {part}: {}", jobs.len());
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

macro_rules! ribbon_buttons {
    ($($name:ident $on:expr, $part:expr;)*) => {
        $(#[test] fn $name() { press_buttons($on, $part); })*
        const TAKEN: &[(On, usize)] = &[$(($on, $part)),*];
    };
}

ribbon_buttons! {
    ribbon_buttons_answer_on_a_plan_1 On::Plan, 0;
    ribbon_buttons_answer_on_a_plan_2 On::Plan, 1;
    ribbon_buttons_answer_on_a_plan_3 On::Plan, 2;
    ribbon_buttons_answer_on_a_plan_4 On::Plan, 3;
    ribbon_buttons_answer_in_3d_1 On::D3, 0;
    ribbon_buttons_answer_in_3d_2 On::D3, 1;
    ribbon_buttons_answer_in_3d_3 On::D3, 2;
    ribbon_buttons_answer_in_3d_4 On::D3, 3;
    ribbon_buttons_answer_in_a_section_1 On::Section, 0;
    ribbon_buttons_answer_in_a_section_2 On::Section, 1;
    ribbon_buttons_answer_in_a_section_3 On::Section, 2;
    ribbon_buttons_answer_in_a_section_4 On::Section, 3;
    ribbon_buttons_answer_in_an_elevation_1 On::Elevation, 0;
    ribbon_buttons_answer_in_an_elevation_2 On::Elevation, 1;
    ribbon_buttons_answer_in_an_elevation_3 On::Elevation, 2;
    ribbon_buttons_answer_in_an_elevation_4 On::Elevation, 3;
}

/// No button is left between the parts, on any of the views.
#[test]
fn the_button_sweep_takes_every_part() {
    for on in BUTTON_VIEWS {
        let parts: BTreeSet<usize> = TAKEN.iter().filter(|t| t.0 == on).map(|t| t.1).collect();
        assert_eq!(parts, (0..PARTS).collect(), "{on:?}");
    }
    assert!(ribbon_buttons().len() > 300, "{} buttons", ribbon_buttons().len());
}

/// An empty handler fails on the band and under the arrow of a split button.
#[test]
fn a_dead_button_is_caught() {
    isolate();
    for on in BUTTON_VIEWS {
        for id in ["arch.wall", "arch.wall_room"] {
            let bad = on_thread(format!("button.self.{on:?}.{id}"), move || press_button(id, "arch", on, true, WIDE));
            let bad = bad.join().unwrap_or_else(|p| panic!("{}", panic_text(&*p)));
            assert!(bad.iter().any(|b| b.contains("nothing answers")), "{on:?}[{id}]: a dead button passes: {bad:?}");
        }
    }
}

/// In a window too narrow for whole groups a variant is reached through the list of its group: the
/// sweep opens it there, and an empty handler behind it is caught.
#[test]
fn a_variant_behind_a_folded_group_is_opened_first() {
    use ddc_ui::widgets::ribbon::button_rect;
    isolate();
    let run = on_thread("button.self.folded".into(), || {
        let reg = Registry::builtin();
        let narrow = egui::vec2(1024.0, 900.0);
        let mut s = Stage::sized(On::Plan, narrow);
        s.a.sh.ribbon.set_tab("arch", &reg.tabs());
        s.rest().expect("the view comes to rest");
        let id = reg
            .on_tab("arch")
            .into_iter()
            .filter(|c| button_rect(&s.ctx, &c.id).is_some())
            .flat_map(|c| &c.variants)
            .find(|v| button_rect(&s.ctx, v).is_none() && s.a.sh.ribbon.enabled(&reg, v))
            .expect("a variant in a folded group")
            .clone();
        let bad = press_button(&id, "arch", On::Plan, true, narrow);
        assert!(bad.len() == 1 && bad[0].contains("nothing answers"), "[{id}]: {bad:?}");
    });
    if let Err(p) = run.join() {
        panic!("{}", panic_text(&*p));
    }
}

/// A wall half drawn does not take the click on the level switch of the model totals.
#[test]
fn the_totals_switch_answers_over_a_half_drawn_wall() {
    isolate();
    let run = on_thread("press.totals".into(), || {
        let mut s = Stage::sized(On::Plan, egui::vec2(1600.0, 1000.0));
        s.rest().expect("the view comes to rest");
        assert!(s.a.run("arch.wall"));
        s.rest().expect("the tool comes to rest");
        let at = s.a.plan.screen_of(s.a.plan.center).expect("the plan is drawn");
        s.tap(at, false);
        let was = s.rest().expect("the wall begun comes to rest");
        assert_eq!(s.a.active_command(), Some("arch.wall"));
        let want = s.a.sh.cat.t("type_dialog.warn.current");
        let place = |s: &Stage| s.radios.iter().find(|r| r.0 == want).map(|r| r.1.center());
        let at = place(&s).unwrap_or_else(|| panic!("no {want:?} among {:?}", s.radios));
        s.tap(at, false);
        let now = s.rest().expect("the view comes to rest");
        assert!(!now.silent(&was), "the switch changes nothing");
        assert_eq!(s.a.active_command(), Some("arch.wall"), "the wall goes on");
    });
    if let Err(p) = run.join() {
        panic!("{}", panic_text(&*p));
    }
}

/// The sweep sees a command that does nothing: a handler that is empty fails on every view.
#[test]
fn an_empty_handler_is_caught() {
    isolate();
    for on in [On::Plan, On::D3, On::Sheet, On::Drafting] {
        let same = on_thread(format!("press.self.{on:?}"), move || {
            let mut s = Stage::new(on);
            s.a.register_command("view.zoom_fit", |_| {});
            let was = s.rest().expect("the view comes to rest");
            s.a.run("view.zoom_fit");
            after(&mut s, &was).1
        });
        assert!(same.join().unwrap(), "{on:?}: the picture moves by itself");
    }
}

/// The same with a window open, and right after an order to the program's own window: neither
/// may pass for the answer of a handler that is empty.
#[test]
fn an_empty_handler_is_caught_beside_a_window() {
    isolate();
    for on in [On::Plan, On::D3, On::Sheet, On::Drafting] {
        let caught = on_thread(format!("press.self.window.{on:?}"), move || {
            let mut s = Stage::new(on);
            s.a.register_command("view.zoom_fit", |_| {});
            assert!(s.a.run("ui.appearance"));
            // the caret of the window's search field would blink from frame to frame
            s.frame(vec![]);
            s.frame(vec![]);
            s.ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
            let mut was = s.rest().expect("the view comes to rest");
            assert!(!was.windows.is_empty(), "no window is open");
            s.a.run("view.zoom_fit");
            let told = |(shots, still): (Vec<Shot>, bool), was: &Shot| {
                (still, first_news(&shots, was))
            };
            let beside = told(after(&mut s, &was), &was);
            was.window = vec![egui::ViewportCommand::Fullscreen(true)];
            s.a.run("view.zoom_fit");
            let ordered = told(after(&mut s, &was), &was);
            (beside, ordered)
        });
        let (beside, ordered) = caught.join().unwrap();
        assert!(beside.0, "{on:?}, beside a window: an empty handler passes, {}", beside.1);
        assert!(ordered.0, "{on:?}, after an order to the window: an empty handler passes, {}", ordered.1);
    }
}

/// What is not in the shapes is seen too: another camera of the 3D view, a system dialog, an
/// order to the window.
#[test]
fn an_answer_outside_the_shapes_is_seen() {
    isolate();
    let seen = on_thread("press.self.seen".into(), || {
        let mut s = Stage::new(On::D3);
        let was = s.rest().expect("the view comes to rest");
        assert!(!was.passes.is_empty(), "the 3D view notes no pass");
        s.a.view.camera.distance *= 1.5;
        let turned = s.frame(vec![]);
        assert_ne!(turned.passes, was.passes, "another camera is the same picture");
        assert!(s.a.run("view.zoom_fit"));
        let back = s.rest().expect("the view comes to rest");
        assert_eq!(back.passes, was.passes, "the fit does not bring the opened view back");

        let mut s = Stage::new(On::Plan);
        let was = s.rest().expect("the view comes to rest");
        assert!(s.a.run("file.save_as"));
        assert!(s.frame(vec![]).os > was.os, "the save dialog is not seen");
        assert!(s.a.run("view.maximize"));
        assert_ne!(s.frame(vec![]).window, was.window, "full screen is not seen");
    });
    if let Err(p) = seen.join() {
        panic!("{}", panic_text(&*p));
    }
}
