// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Nothing on the screen stands on anything else: the whole window is laid out headless in the
//! states a user reaches, at three window sizes, two display scales and three languages, and
//! the rectangles of panels, cards, bars, chips and messages are compared. Known faults are in
//! `overlap_known.txt`; that list only gets shorter.
//! `cargo test -p ddc-app --test overlap -- --nocapture` prints every fault with its place.

use ddc_app::editor::{Editor, Sel};
use ddc_app::shell::ui_mode::UiMode;
use ddc_app::shell::EditorApp;
use ddc_app::update::{self, Freq};
use ddc_model::WallSpec;
use ddc_ui::i18n::Lang;
use ddc_ui::notify::Level;
use egui::accesskit;
use egui::{pos2, vec2, Id, LayerId, Order, Pos2, Rect};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// Window sizes in pixels; the display scale turns them into points.
const SIZES: [(f32, f32); 3] = [(1024.0, 700.0), (1280.0, 800.0), (1920.0, 1080.0)];
const SCALES: [f32; 2] = [1.0, 1.5];
/// The window cannot be made smaller than this (points), whatever the scale.
const MIN_WINDOW: (f32, f32) = (800.0, 520.0);
/// Smallest side of a button's hit area, points.
const HIT: f32 = 24.0;
/// The largest empty rectangle of the view area.
const FREE: (f32, f32) = (320.0, 200.0);
const SLACK: f32 = 1.0;

/// Things that may cross, and why. `*` at the end matches any rest of the name.
const MAY_CROSS: &[(&str, &str, &str)] = &[
    (
        "ddc.drop",
        "*",
        "shown only while a file is dragged over the window",
    ),
    (
        "ddc.palette",
        "*",
        "opened by the user, closes on the next click",
    ),
    (
        "ddc.quick.menu",
        "*",
        "opened by the user, closes on the next click",
    ),
    (
        "ddc.layout.popover",
        "*",
        "opened by the user, closes on the next click",
    ),
    (
        "ddc.ribbon.reveal",
        "*",
        "the hidden ribbon, shown while the pointer is on its handle",
    ),
    (
        "ddc.rail.flyout",
        "*",
        "opened by the user, closes on the next click",
    ),
    (
        "ddc.ai.ghost*",
        "hud.*",
        "the dashed outline is paint, it takes no click",
    ),
];

/// Areas with a fixed name.
const AREAS: &[&str] = &[
    "ddc.ai.legend",
    "ddc.ai.ghostchip",
    "ddc.ai.card",
    "ddc.ai.card.button",
    "ddc.ai.card.pill",
    "ddc.b.iso",
    "ddc.b.opts",
    "ddc.x3d.bar",
    "constraints_bar",
    "f4_text_edit",
    "tg1_edit",
    "measure_drive_edit",
    "fam_inplace.bar",
    "o5.strip",
    "ri2.refusal",
    "save.confirm",
    "recover_banner",
    "src_watch_strip",
    "ddc.help.first_card",
    "ix_hint_card",
    "ddc.quick.hud",
    "ddc.quick.menu",
    "ddc.quick.bar",
    "ddc.quick.tips",
    "ddc.quick.ctx_tip",
    "rebar.pick_bar",
    "ddc.welcome",
    "ddc.ribbon.reveal",
    "ddc.fold.clean_exit",
    "ddc.drop",
    "ddc.mode.badge",
    "ddc.rail",
    "ddc.rail.flyout",
    "ddc.dock",
    "ddc.toasts",
    "ddc.layout.popover",
    "ddc.palette",
];

/// Docked panels.
const PANELS: &[&str] = &[
    "ddc.title",
    "ddc.ribbon",
    "ddc.context",
    "ddc.status",
    "ddc.cmdline",
    "ddc-browser",
    "ddc-props",
    "ddc.panel.ai",
    "ddc.import_strip",
    "ddc.import_review",
    "ddc.help.dock",
    "ddc.mcp.bar",
];

fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("ddc_overlap_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("APPDATA", &dir);
        std::env::set_var("XDG_CONFIG_HOME", &dir);
    });
    update::set_freq(Freq::Never);
}

/// Four rooms of 6 m.
fn house() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wt) = (ed.level, ed.types[0].id);
    let mut ws = Vec::new();
    for i in 0..=2 {
        let c = f64::from(i) * 6.0;
        for j in 0..2 {
            let (a, b) = (f64::from(j) * 6.0, f64::from(j + 1) * 6.0);
            for (p, q) in [((a, c), (b, c)), ((c, a), (c, b))] {
                ws.push(WallSpec {
                    a: p,
                    b: q,
                    level,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: wt,
                    offset0: None,
                });
            }
        }
    }
    ed.model.add_walls(&ws).unwrap();
    ed.reload().unwrap();
    ed
}

fn pick(a: &mut EditorApp) {
    let id = a.ed.walls[0].id;
    a.ed.selection = vec![Sel::Wall(id)];
}

fn toasts(a: &mut EditorApp) {
    let long = "Level 1, outer wall: 12 elements changed, 3 of them keep their own height (Außenwand Stahlbeton 24)";
    a.sh.toasts
        .push(Level::Warning, long, Some("edit.undo".into()));
    a.sh.toasts.push(Level::Success, "Saved", None);
}

thread_local! {
    static RECENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A command runs while the window is open, so the recent commands show.
fn recent() {
    for c in ["arch.wall", "mod.move", "mod.copy", "edit.undo", "view.3d"] {
        ddc_ui::frecency::note(c);
    }
    RECENT.with(|r| r.set(true));
}

thread_local! {
    static ESC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Esc closes the welcome window and puts the wall tool away.
fn escape() {
    ESC.with(|e| e.set(true));
}

fn chat(a: &mut EditorApp, which: &str) {
    ddc_app::ai::ui::demo::seed(a, which).unwrap();
}

fn tips(a: &mut EditorApp) {
    a.quick.tips.open = true;
}

fn save_strip(a: &mut EditorApp) {
    let mut s = ddc_app::save::report::Strip::new(
        "Saved to a copy: 2 elements were not written".into(),
        true,
        Some(std::env::temp_dir()),
    );
    s.can_use_original = true;
    s.has_report = true;
    ddc_app::save::report::show(a, s);
}

fn plan(_: &mut EditorApp) {}

fn plan_work(a: &mut EditorApp) {
    pick(a);
    toasts(a);
    recent();
}

fn plan_draw(a: &mut EditorApp) {
    a.run("arch.wall");
    toasts(a);
    recent();
}

fn plan_chat(a: &mut EditorApp) {
    chat(a, "chat");
    plan_work(a);
}

fn plan_draft(a: &mut EditorApp) {
    chat(a, "steps");
    plan_work(a);
}

fn plan_draft_draw(a: &mut EditorApp) {
    chat(a, "steps");
    plan_draw(a);
    tips(a);
}

fn plan_ask(a: &mut EditorApp) {
    chat(a, "ask");
    toasts(a);
}

fn plan_isolated(a: &mut EditorApp) {
    pick(a);
    a.run("mod.isolate");
    toasts(a);
    recent();
}

fn plan_first(a: &mut EditorApp) {
    a.prefs.first_run_done = true;
    a.prefs.onboarded = true;
    ddc_app::help::first_card::offer(a);
    tips(a);
    recent();
}

fn plan_saved(a: &mut EditorApp) {
    save_strip(a);
    toasts(a);
    a.run("arch.wall");
}

fn plan_tip(a: &mut EditorApp) {
    a.quick
        .ux
        .ctx_tips
        .offer(ddc_ui::ctx_tips::Moment::FirstWall, 0.0);
    recent();
    pick(a);
}

fn plan_note(a: &mut EditorApp) {
    a.run("ann.text");
    toasts(a);
    recent();
}

/// The window of the model's faults beside the properties, with a message.
fn plan_faults(a: &mut EditorApp) {
    pick(a);
    a.run("view.warnings");
    toasts(a);
}

fn plan_rail(a: &mut EditorApp) {
    a.set_ui_mode(UiMode::Rail);
    plan_work(a);
    tips(a);
}

fn plan_minimal(a: &mut EditorApp) {
    a.set_ui_mode(UiMode::Minimal);
    plan_work(a);
    tips(a);
}

fn plan_clean(a: &mut EditorApp) {
    a.run("ui.clean_screen");
    tips(a);
    plan_work(a);
}

fn help_dock(a: &mut EditorApp) {
    a.run("help.reference");
    chat(a, "chat");
    plan_work(a);
}

/// An empty project: the "start here" card of the view beside the tips.
fn plan_new(a: &mut EditorApp) {
    a.ed = Editor::new_in_memory().unwrap();
    tips(a);
    recent();
    toasts(a);
}

/// The same after Esc: the card of the view itself.
fn plan_start(a: &mut EditorApp) {
    plan_new(a);
    escape();
}

fn solid_new(a: &mut EditorApp) {
    plan_new(a);
    solid(a);
    escape();
}

fn solid(a: &mut EditorApp) {
    a.run("view.3d");
}

fn solid_work(a: &mut EditorApp) {
    solid(a);
    plan_work(a);
}

fn solid_tools(a: &mut EditorApp) {
    solid(a);
    pick(a);
    a.run("view.section_box");
    a.run("view.perf_stats");
    a.run("mod.isolate");
    toasts(a);
}

fn solid_draft(a: &mut EditorApp) {
    chat(a, "steps");
    solid_work(a);
    tips(a);
}

fn solid_clean(a: &mut EditorApp) {
    solid(a);
    a.run("ui.clean_screen");
    tips(a);
    toasts(a);
}

fn solid_saved(a: &mut EditorApp) {
    solid(a);
    save_strip(a);
    a.run("mod.isolate");
}

fn solid_walk(a: &mut EditorApp) {
    solid(a);
    a.run("view.walk");
    recent();
}

fn split(a: &mut EditorApp) {
    a.run("view.3d");
    a.run("view.tile");
    chat(a, "steps");
    plan_work(a);
}

fn section(a: &mut EditorApp) {
    a.run("view.section_here");
    plan_work(a);
    tips(a);
}

fn section_chat(a: &mut EditorApp) {
    a.run("view.section_here");
    chat(a, "steps");
    plan_work(a);
}

fn sheet(a: &mut EditorApp) {
    ddc_app::sheet_view::demo(a, "canvas").unwrap();
    chat(a, "chat");
    toasts(a);
    recent();
}

type Scene = (&'static str, fn(&mut EditorApp));

const SCENES: &[Scene] = &[
    ("plan", plan),
    ("plan_work", plan_work),
    ("plan_draw", plan_draw),
    ("plan_chat", plan_chat),
    ("plan_draft", plan_draft),
    ("plan_draft_draw", plan_draft_draw),
    ("plan_ask", plan_ask),
    ("plan_isolated", plan_isolated),
    ("plan_first", plan_first),
    ("plan_saved", plan_saved),
    ("plan_tip", plan_tip),
    ("plan_note", plan_note),
    ("plan_faults", plan_faults),
    ("plan_rail", plan_rail),
    ("plan_minimal", plan_minimal),
    ("plan_clean", plan_clean),
    ("plan_new", plan_new),
    ("plan_start", plan_start),
    ("help_dock", help_dock),
    ("solid", solid),
    ("solid_work", solid_work),
    ("solid_tools", solid_tools),
    ("solid_draft", solid_draft),
    ("solid_clean", solid_clean),
    ("solid_saved", solid_saved),
    ("solid_walk", solid_walk),
    ("solid_new", solid_new),
    ("split", split),
    ("section", section),
    ("section_chat", section_chat),
    ("sheet", sheet),
];

#[derive(Clone, Debug)]
struct Thing {
    name: String,
    rect: Rect,
    layer: Option<LayerId>,
}

#[derive(Clone, Debug)]
struct Button {
    label: String,
    rect: Rect,
    /// The part not cut off by the scroll area or panel around it.
    seen: Rect,
    layer: LayerId,
}

struct Picture {
    screen: Rect,
    view: Rect,
    things: Vec<Thing>,
    /// The selected wall in the plan.
    wall: Option<Rect>,
    buttons: Vec<Button>,
    /// The topmost layer at the middle of each button.
    over: Vec<Option<LayerId>>,
}

/// A fixed name, or `area.<number>` (the same number in every run).
fn area_name(ctx: &egui::Context, id: Id, rect: Rect) -> String {
    if let Some(n) = AREAS.iter().find(|n| Id::new(**n) == id) {
        return (*n).to_string();
    }
    let bar = ctx.data(|d| d.get_temp::<Rect>(Id::new("layout.v3d_bar")));
    if bar == Some(rect) {
        return "v3d_bar".into();
    }
    // ids that depend on the pane they are drawn in
    match id.value() >> 48 {
        0xa971 | 0x73e9 => "v3d_hint".into(),
        0x084a => "v3d_walk".into(),
        0xab93 => "v3d_perf".into(),
        0x3866 => "v3d_box".into(),
        0x43e8 => "ddc.selection_bar".into(),
        n => format!("area.{n:04x}"),
    }
}

fn lay_out(a: &mut EditorApp, (w, h): (f32, f32), scale: f32) -> Picture {
    let ctx = ddc_ui::theme::headless_ctx();
    ctx.enable_accesskit();
    let screen = Rect::from_min_size(
        Pos2::ZERO,
        vec2((w / scale).max(MIN_WINDOW.0), (h / scale).max(MIN_WINDOW.1)),
    );
    let mut out = None;
    for n in 0..14 {
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(1.0 + f64::from(n) * 0.1),
            ..Default::default()
        };
        input.viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(scale),
                ..Default::default()
            },
        );
        if (3..6).contains(&n) && ESC.with(|e| e.get()) {
            input.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        if n == 2 && RECENT.with(|r| r.get()) {
            ddc_ui::frecency::note("view.zoom_fit");
        }
        out = Some(ctx.run(input, |c| a.ui(c, None)));
    }
    let view = a.chrome.fold.canvas.unwrap_or(screen);
    let mut things = Vec::new();
    for layer in ctx.memory(|m| m.areas().visible_layer_ids()) {
        if layer.order == Order::Background || layer.order == Order::Debug {
            continue;
        }
        let Some(rect) = ctx.memory(|m| m.area_rect(layer.id)) else {
            continue;
        };
        let name = area_name(&ctx, layer.id, rect);
        if layer.order == Order::Tooltip && name != "ddc.toasts" {
            continue;
        }
        if rect.width() >= 2.0 && rect.height() >= 2.0 {
            things.push(Thing {
                name,
                rect,
                layer: Some(layer),
            });
        }
    }
    for p in PANELS {
        if let Some(s) = egui::containers::panel::PanelState::load(&ctx, Id::new(*p)) {
            if s.rect.width() >= 2.0 && s.rect.height() >= 2.0 {
                things.push(Thing {
                    name: (*p).into(),
                    rect: s.rect,
                    layer: None,
                });
            }
        }
    }
    // painted in the view: its chips and scale bar, the cube
    if let Some(canvas) = ctx.data(|d| d.get_temp::<Id>(Id::new("ddc.pane.canvas"))) {
        for k in ["hud.scale", "hud.fit"] {
            if let Some(r) = ctx.read_response(canvas.with(k)) {
                things.push(Thing {
                    name: k.into(),
                    rect: r.rect,
                    layer: None,
                });
            }
        }
        if let Some(r) = ctx.read_response(canvas).filter(|_| a.view3d) {
            let c = ddc_app::view3d::cube::center(r.rect);
            let half = r.rect.right() - c.x - ddc_app::view3d::cube::CUBE_MARGIN;
            if half > 0.0 {
                let rect = Rect::from_center_size(c, vec2(2.0 * half, 2.0 * half));
                things.push(Thing {
                    name: "hud.cube".into(),
                    rect,
                    layer: None,
                });
            }
        }
    }
    // the scale bar; the chips beside it are there already
    for rect in ddc_app::foot::rects(&ctx) {
        let chips = |t: &Thing| matches("hud.*", &t.name) && t.rect.intersects(rect);
        if !things.iter().any(chips) {
            things.push(Thing {
                name: "hud.bar".into(),
                rect,
                layer: None,
            });
        }
    }
    let wall = match a.ed.selection.first() {
        Some(Sel::Wall(id)) if !a.view3d => a.ed.walls.iter().find(|w| w.id == *id),
        _ => None,
    };
    let wall = wall.and_then(|w| {
        let (p, q) = (a.plan.screen_of(w.a)?, a.plan.screen_of(w.b)?);
        Some(Rect::from_two_pos(p, q).expand(4.0))
    });
    let pass = ctx.cumulative_pass_nr();
    for (key, name) in [
        ("layout.plan_start", "hud.start"),
        ("layout.empty_card", "hud.empty"),
    ] {
        let at = ctx.data(|d| d.get_temp::<(Rect, u64)>(Id::new(key)));
        if let Some((rect, _)) = at.filter(|(_, n)| pass.saturating_sub(*n) <= 2) {
            let near = |r: Rect| r.min.distance(rect.min) < 2.0 && r.max.distance(rect.max) < 2.0;
            match things.iter_mut().find(|t| near(t.rect)) {
                Some(t) => t.name = name.into(),
                None => things.push(Thing {
                    name: name.into(),
                    rect,
                    layer: None,
                }),
            }
        }
    }
    let update = out.and_then(|o| o.platform_output.accesskit_update);
    let mut named: BTreeMap<u64, String> = BTreeMap::new();
    for (id, node) in update.iter().flat_map(|u| u.nodes.iter()) {
        if matches!(
            node.role(),
            accesskit::Role::Button | accesskit::Role::ComboBox
        ) && !node.is_disabled()
        {
            named.insert(id.0, node.label().unwrap_or_default().to_string());
        }
    }
    let buttons: Vec<Button> = ctx.viewport(|v| {
        let w = &v.prev_pass.widgets;
        w.layers()
            .flat_map(|(_, ws)| ws.iter())
            .filter_map(|w| {
                let label = named.get(&w.id.value())?.clone();
                let (seen, r) = (w.interact_rect, w.rect);
                (w.sense.senses_click() && seen.width() > 4.0 && seen.height() > 4.0).then_some(
                    Button {
                        label,
                        rect: r,
                        seen,
                        layer: w.layer_id,
                    },
                )
            })
            .collect()
    });
    let over = buttons
        .iter()
        .map(|b| ctx.layer_id_at(b.seen.center()))
        .collect();
    Picture {
        screen,
        view,
        things,
        wall,
        buttons,
        over,
    }
}

fn matches(pat: &str, name: &str) -> bool {
    match pat.strip_suffix('*') {
        Some(p) => name.starts_with(p),
        None => pat == name,
    }
}

fn may_cross(a: &str, b: &str) -> bool {
    MAY_CROSS
        .iter()
        .any(|(x, y, _)| (matches(x, a) && matches(y, b)) || (matches(x, b) && matches(y, a)))
}

/// Two rectangles share more than a hairline.
fn cross(a: Rect, b: Rect) -> bool {
    let i = a.intersect(b);
    i.width() > SLACK && i.height() > SLACK
}

/// The biggest rectangle of `view` (16-point cells) that no blocker touches.
fn biggest_free(view: Rect, blockers: &[Rect]) -> egui::Vec2 {
    let cell = 16.0;
    let (cols, rows) = (
        (view.width() / cell) as usize,
        (view.height() / cell) as usize,
    );
    let mut best = vec2(0.0, 0.0);
    let mut tall = vec![0usize; cols];
    for r in 0..rows {
        for (c, t) in tall.iter_mut().enumerate() {
            let at = Rect::from_min_size(
                pos2(view.left() + c as f32 * cell, view.top() + r as f32 * cell),
                vec2(cell, cell),
            );
            *t = if blockers.iter().any(|b| cross(*b, at)) {
                0
            } else {
                *t + 1
            };
        }
        for c in 0..cols {
            let mut low = usize::MAX;
            for d in c..cols {
                low = low.min(tall[d]);
                if low == 0 {
                    break;
                }
                let size = vec2((d - c + 1) as f32 * cell, low as f32 * cell);
                // the size that comes nearest to the wanted one counts, then the bigger one
                let fit = |v: egui::Vec2| (v.x / FREE.0).min(1.0) * (v.y / FREE.1).min(1.0);
                let better = (fit(size), size.x * size.y) > (fit(best), best.x * best.y);
                if better {
                    best = size;
                }
            }
        }
    }
    best
}

/// One fault: what (`cross`, `outside`, `covered`, `small`, `view`), between which two.
type Key = (String, String, String);

#[derive(Default)]
struct Faults {
    at: BTreeMap<Key, Vec<String>>,
    /// Small buttons of a surface: the most seen in one picture.
    small: BTreeMap<String, usize>,
    small_at: BTreeMap<String, BTreeSet<String>>,
}

impl Faults {
    fn add(&mut self, kind: &str, a: &str, b: &str, place: String) {
        let (a, b) = if kind == "cross" && b < a {
            (b, a)
        } else {
            (a, b)
        };
        self.at
            .entry((kind.into(), a.into(), b.into()))
            .or_default()
            .push(place);
    }
}

fn surface(p: &Picture, b: &Button) -> String {
    if b.layer.order != Order::Background {
        if let Some(t) = p.things.iter().find(|t| t.layer == Some(b.layer)) {
            return t.name.clone();
        }
    }
    let c = b.seen.center();
    p.things
        .iter()
        .find(|t| t.layer.is_none() && t.rect.contains(c) && PANELS.contains(&t.name.as_str()))
        .map_or_else(
            || {
                if p.view.contains(c) {
                    "view".into()
                } else {
                    "window".into()
                }
            },
            |t| t.name.clone(),
        )
}

fn check(p: &Picture, place: &str, f: &mut Faults) {
    let names = |r: Rect| {
        format!(
            "{:.0},{:.0} {:.0}x{:.0}",
            r.left(),
            r.top(),
            r.width(),
            r.height()
        )
    };
    for (i, a) in p.things.iter().enumerate() {
        if !p.screen.expand(SLACK).contains_rect(a.rect) {
            f.add(
                "outside",
                &a.name,
                "-",
                format!("{place}: {}", names(a.rect)),
            );
        }
        for b in &p.things[i + 1..] {
            if cross(a.rect, b.rect) && !may_cross(&a.name, &b.name) {
                f.add(
                    "cross",
                    &a.name,
                    &b.name,
                    format!("{place}: {} / {}", names(a.rect), names(b.rect)),
                );
            }
        }
    }
    // the tools of a selection stand beside it
    for t in &p.things {
        let tools = ["constraints_bar", "ddc.selection_bar"].contains(&t.name.as_str());
        if let Some(wall) = p.wall.filter(|w| tools && cross(*w, t.rect)) {
            f.add(
                "cross",
                &t.name,
                "wall",
                format!("{place}: {} / {}", names(t.rect), names(wall)),
            );
        }
    }
    let mut small: BTreeMap<String, usize> = BTreeMap::new();
    for (b, over) in p.buttons.iter().zip(&p.over) {
        let s = surface(p, b);
        if b.rect.width() < HIT - 0.5 || b.rect.height() < HIT - 0.5 {
            *small.entry(s.clone()).or_default() += 1;
            f.small_at.entry(s.clone()).or_default().insert(format!(
                "{} {:.0}x{:.0}",
                b.label,
                b.rect.width(),
                b.rect.height()
            ));
        }
        if let Some(top) = over.filter(|t| *t != b.layer) {
            let by = p
                .things
                .iter()
                .find(|t| t.layer == Some(top))
                .map_or_else(|| format!("{:?}", top.order), |t| t.name.clone());
            if !may_cross(&s, &by) {
                f.add(
                    "covered",
                    &s,
                    &by,
                    format!("{place}: {} {}", b.label, names(b.seen)),
                );
            }
        }
    }
    for (s, n) in small {
        let m = f.small.entry(s).or_default();
        *m = (*m).max(n);
    }
    let blockers: Vec<Rect> = p
        .things
        .iter()
        .filter(|t| {
            !MAY_CROSS
                .iter()
                .any(|(x, y, _)| *y == "*" && matches(x, &t.name))
        })
        .map(|t| t.rect)
        .collect();
    let free = biggest_free(p.view, &blockers);
    if free.x < FREE.0 || free.y < FREE.1 {
        let scene = place.split(' ').next().unwrap_or(place);
        f.add(
            "view",
            scene,
            "-",
            format!(
                "{place}: free {:.0}x{:.0} of {}",
                free.x,
                free.y,
                names(p.view)
            ),
        );
    }
}

/// The lists of what main has too: windows that meet, buttons under the hit size, views with too
/// little free area. A line: kind, the two things (or the number of small buttons), languages,
/// reason or broken rule, who repairs it.
const LISTS: [(&str, &[&str]); 3] = [
    (
        include_str!("overlap_known.txt"),
        &["cross", "covered", "outside"],
    ),
    (include_str!("overlap_small.txt"), &["small"]),
    (include_str!("overlap_room.txt"), &["view"]),
];

struct Known {
    key: Key,
    langs: Vec<String>,
}

fn known() -> Vec<Known> {
    LISTS
        .iter()
        .flat_map(|(text, kinds)| text.lines().map(move |l| (l.trim(), *kinds)))
        .filter(|(l, _)| !l.is_empty() && !l.starts_with('#'))
        .map(|(l, kinds)| {
            let f: Vec<&str> = l.split(';').map(str::trim).collect();
            assert_eq!(f.len(), 6, "kind;a;b;languages;reason;who repairs it: {l}");
            assert!(kinds.contains(&f[0]), "in the wrong list: {l}");
            assert!(
                !f[4].is_empty() && !f[5].is_empty() && f[5] != "?",
                "every line names its owner: {l}"
            );
            Known {
                key: (f[0].into(), f[1].into(), f[2].into()),
                langs: f[3].split(',').map(|s| s.trim().to_string()).collect(),
            }
        })
        .collect()
}

static TURN: Mutex<()> = Mutex::new(());

fn run(lang: Lang) {
    // one language at a time: the writing direction belongs to the whole process
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    isolate();
    let mut f = Faults::default();
    let (mut pictures, mut seen) = (0, BTreeSet::new());
    for (name, build) in SCENES {
        // the assistant and the recent commands belong to the thread
        let part = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn(move || {
                let mut a = EditorApp::new(house(), None, "test".into());
                a.sh.cat = ddc_ui::Catalog::new(lang);
                a.chrome.start.open = false;
                a.prefs.first_run_done = true;
                a.prefs.onboarded = true;
                a.quick.tips.open = false;
                ddc_app::set_ui_lang(lang);
                build(&mut a);
                let mut f = Faults::default();
                let (mut n, mut seen) = (0, BTreeSet::new());
                for size in SIZES {
                    for scale in SCALES {
                        let place = format!("{name} {}x{}@{scale}", size.0, size.1);
                        let p = lay_out(&mut a, size, scale);
                        seen.extend(p.things.iter().map(|t| t.name.clone()));
                        if size == SIZES[1] && scale == 1.0 {
                            let list: Vec<String> = p
                                .things
                                .iter()
                                .map(|t| {
                                    let r = t.rect;
                                    format!(
                                        "{} {:.0},{:.0} {:.0}x{:.0}",
                                        t.name,
                                        r.left(),
                                        r.top(),
                                        r.width(),
                                        r.height()
                                    )
                                })
                                .collect();
                            println!("SCENE {name} view {:?}: {}", p.view, list.join(" | "));
                        }
                        check(&p, &place, &mut f);
                        n += 1;
                    }
                }
                (f, n, seen)
            })
            .unwrap()
            .join()
            .unwrap_or_else(|_| panic!("scene {name} stopped"));
        pictures += part.1;
        seen.extend(part.2);
        for (k, v) in part.0.at {
            f.at.entry(k).or_default().extend(v);
        }
        for (s, n) in part.0.small {
            let m = f.small.entry(s).or_default();
            *m = (*m).max(n);
        }
        for (s, v) in part.0.small_at {
            f.small_at.entry(s).or_default().extend(v);
        }
    }
    let code = lang.code();
    println!("{code}: {pictures} pictures, things seen: {seen:?}");
    let known: Vec<Known> = known()
        .into_iter()
        .filter(|k| k.langs.iter().any(|l| l == code))
        .collect();
    let mut bad = Vec::new();
    for n in [
        "ddc.toasts",
        "v3d_bar",
        "ddc.quick.bar",
        "ddc.quick.tips",
        "ddc.ai.legend",
        "ix_hint_card",
        "o5.strip",
        "hud.start",
        "hud.empty",
        "hud.bar",
        "constraints_bar",
    ] {
        if !seen.contains(n) {
            bad.push(format!("no scene shows {n}"));
        }
    }
    for (k, places) in &f.at {
        println!(
            "FAULT {code} {};{};{} ({}x) first {}",
            k.0,
            k.1,
            k.2,
            places.len(),
            places[0]
        );
        if !known.iter().any(|e| e.key == *k) {
            bad.push(format!(
                "new: {};{};{};{code};? at {}",
                k.0, k.1, k.2, places[0]
            ));
        }
    }
    for (s, n) in &f.small {
        println!("SMALL {code} {s} {n}: {:?}", f.small_at.get(s));
        let room = known
            .iter()
            .find(|e| e.key.0 == "small" && e.key.1 == *s)
            .map_or(0, |e| e.key.2.parse::<usize>().unwrap_or(0));
        if *n != room {
            bad.push(format!("new: small;{s};{n};{code};? (listed {room})"));
        }
    }
    for e in &known {
        let (kind, a, b) = &e.key;
        let still = if kind == "small" {
            f.small.contains_key(a)
        } else {
            f.at.contains_key(&e.key)
        };
        if !still {
            bad.push(format!(
                "fixed, take it off the list: {kind};{a};{b};{code}"
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{code}: {} lines\n{}",
        bad.len(),
        bad.join("\n")
    );
    assert_eq!(pictures, SCENES.len() * SIZES.len() * SCALES.len());
}

#[test]
fn no_overlap_english() {
    run(Lang::En);
}

#[test]
fn no_overlap_spanish() {
    run(Lang::Es);
}

#[test]
fn no_overlap_german() {
    run(Lang::De);
}

#[test]
fn no_overlap_arabic() {
    run(Lang::Ar);
}

/// The measuring itself: crossing, touching edges, the biggest empty rectangle.
#[test]
fn no_overlap_measuring() {
    let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
    assert!(cross(r(0.0, 0.0, 10.0, 10.0), r(5.0, 5.0, 10.0, 10.0)));
    assert!(
        !cross(r(0.0, 0.0, 10.0, 10.0), r(10.0, 0.0, 10.0, 10.0)),
        "edges may touch"
    );
    let view = r(0.0, 0.0, 640.0, 480.0);
    let free = biggest_free(view, &[r(0.0, 0.0, 640.0, 160.0)]);
    assert!(free.x >= FREE.0 && free.y >= FREE.1);
    let free = biggest_free(view, &[r(0.0, 160.0, 640.0, 160.0)]);
    assert!(free.y < FREE.1, "two strips of 160 are not one of 200");
    assert!(may_cross("ddc.status", "ddc.palette") && !may_cross("ddc.toasts", "ddc.quick.bar"));
}
