// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every-command invariants: each registry command (`Registry::builtin()`) and each handler the
//! app registers (`register_command`) runs headless on a realistic project with no selection,
//! one wall, a mixed selection, and on an empty project. Per run, on a fresh app and thread:
//! - no panic, in the command or in the two window frames drawn after it;
//! - the model passes `check_integrity` (references resolve, no orphans) after it and after undo;
//! - a model change is exactly one undo step, and undo restores the content byte for byte
//!   (`content_hash`: every content row with its rowid); a project swap (new, open, sample) is
//!   not an edit and is checked for integrity only;
//! - a command that opens a window or modal changes nothing: content, writes, revision, undo
//!   and redo stay as they were while it is open and after Esc (`REDRAWS_ON_OPEN`: all but revision).
//! A disabled ribbon command explains why in en and ru (catalog keys of both languages).
//! Commands that cannot run headless are in `EXEMPT` with a reason; the list only shrinks.
//! The process gets its own user-data folder, no update check and no native dialogs.
//! `DDC_CMDINV_ONLY=mod.,edit.copy` limits the sweep to id prefixes (local debugging).

mod e2e_common;
#[path = "command_invariants/press_matrix.rs"]
mod press_matrix;
#[path = "command_invariants/view_sweep.rs"]
mod view_sweep;

use std::collections::BTreeSet;
use std::thread;

use ddc_app::editor::bodies::BodyKind;
use ddc_app::editor::{structx, Editor, Sel};
use ddc_app::modify_tools::{gate_for, Op};
use ddc_app::shell::EditorApp;
use ddc_model::{
    BeamJoin, BeamSpec, ColumnSpec, DimKind, DimRef, DimSpec, GridSpec, LayerSpec, Model,
    OpeningSpec, RoofKind, RoofSpec, RoomSpec, SchedulePlace, SheetDef, SlabSpec, TagCat, ViewRef,
    ViewportDef, WallSpec, DEFAULT_CUT,
};
use ddc_ui::commands::Registry;
use ddc_ui::i18n::Lang;
use e2e_common as ec;
use egui::{self, accesskit};

/// Commands never run headless: (id, one-line reason). Remove a line when the command can run
/// and lower `EXEMPT_MAX`: the list may only shrink.
const EXEMPT: &[(&str, &str)] = &[
    ("help.check_update", "asks the update server over the network"),
    (
        "set.lang",
        "swaps the catalog; the next frame sets the language process-wide (quick tests cover it)",
    ),
];

/// Ceiling of the exempt list (baseline): lower it with every command made runnable.
const EXEMPT_MAX: usize = 2;

/// Commands whose window also switches what the views draw: (id, one-line reason). Only the
/// revision may grow: no write, content and history stay. An entry that is not needed fails the sweep.
const REDRAWS_ON_OPEN: &[(&str, &str)] = &[(
    "str.analytical",
    "shows the analytical lines in the views, which redraw when the revision grows",
)];

/// Hide, Isolate, Selection filter: with nothing selected they must say why.
const UX68D: [&str; 3] = ["mod.hide", "mod.isolate", "mod.select_filter"];

/// Transform tools whose ribbon buttons the selection can disable (`sync_caps_block`).
const CAPS_OPS: [Op; 6] = [Op::Move, Op::Copy, Op::Rotate, Op::Mirror, Op::MirrorDraw, Op::Array];

/// Runs in flight per sweep; each run owns a thread, an app and an egui context.
const PAR: usize = 2;
const STACK: usize = 16 << 20;
const SCREEN: (f32, f32) = (1600.0, 1000.0);
/// 1366x768 at 150 %, in points.
const SMALL: (f32, f32) = (911.0, 512.0);

thread_local! {
    static AT: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new(SCREEN) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scenario {
    Empty,
    Project,
    Wall,
    Mixed,
    Door,
    Floor,
    Roof,
    Column,
}

impl Scenario {
    fn name(self) -> &'static str {
        match self {
            Scenario::Empty => "empty",
            Scenario::Project => "project",
            Scenario::Wall => "project+wall",
            Scenario::Mixed => "project+mixed",
            Scenario::Door => "project+door",
            Scenario::Floor => "project+floor",
            Scenario::Roof => "project+roof",
            Scenario::Column => "project+column",
        }
    }
}

// ---------------------------------------------------------------- process

/// Own user-data folder, no native dialogs, no update check: nothing of the real profile.
fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("ddc_cmdinv_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::env::set_var("APPDATA", &dir);
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        ddc_app::shot_press::set_screenshot_mode(true);
    });
    ddc_app::update::set_freq(ddc_app::update::Freq::Never);
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-text panic".into())
}

/// `f` on its own thread: thread-local tool and view state of one run never reaches the next.
fn on_thread<T: Send + 'static>(
    name: String,
    f: impl FnOnce() -> T + Send + 'static,
) -> thread::JoinHandle<T> {
    thread::Builder::new().name(name).stack_size(STACK).spawn(f).unwrap()
}

// ---------------------------------------------------------------- fixtures

fn layer(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec {
        material: material.into(),
        thickness,
    }
}

fn opening(along: f64, width: f64, sill: f64, height: f64, kind: &str) -> OpeningSpec {
    OpeningSpec {
        along,
        width,
        sill,
        height,
        kind: kind.into(),
    }
}

/// Compact local project: two levels, two wall types, a 10x6 ring with a partition, doors and
/// windows, slab, roof, two rooms, grids, a column and a beam, a dimension, tags, a sheet with
/// a plan and a schedule.
fn build_compact(m: &mut Model) {
    let lv = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let outer = m
        .add_wall_type(
            "Outer",
            &[
                layer("plaster", 0.02),
                layer("masonry", 0.25),
                layer("insulation", 0.1),
            ],
        )
        .unwrap();
    let inner = m.add_wall_type("Inner", &[layer("gypsum", 0.1)]).unwrap();
    for (name, a, b) in [
        ("A", (0.0, -1.0), (0.0, 7.0)),
        ("1", (-1.0, 0.0), (11.0, 0.0)),
    ] {
        m.add_grid(&GridSpec::line(name, a, b)).unwrap();
    }
    let c = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let wall = |a, b, wall_type| WallSpec {
        a,
        b,
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    };
    let ring: Vec<WallSpec> = (0..4).map(|k| wall(c[k], c[(k + 1) % 4], outer)).collect();
    let w = m.add_walls(&ring).unwrap();
    let w4 = m.add_wall(&wall((5.0, 0.0), (5.0, 6.0), inner)).unwrap();
    m.add_opening(w[0], &opening(1.0, 0.9, 0.0, 2.1, "door")).unwrap();
    m.add_opening(w4, &opening(2.5, 0.9, 0.0, 2.1, "door")).unwrap();
    m.add_opening(w[2], &opening(3.0, 1.5, 0.9, 1.5, "window")).unwrap();
    m.add_opening(w[1], &opening(2.0, 1.2, 0.9, 1.5, "window")).unwrap();
    let slab_t = m.add_slab_type("Slab 200", &[layer("concrete", 0.2)]).unwrap();
    // a layer text names a material; opening a file adds the row, so the fixture has it already
    m.add_material(&ddc_model::material_defaults("tile")).unwrap();
    let roof_t = m.add_slab_type("Roof 200", &[layer("tile", 0.2)]).unwrap();
    m.add_slab(&SlabSpec {
        level: lv,
        slab_type: slab_t,
        offset: 0.0,
        outer: c.to_vec(),
        holes: vec![],
    })
    .unwrap();
    m.add_roof(&RoofSpec {
        level: lv,
        slab_type: roof_t,
        offset: 3.0,
        overhang: 0.4,
        fascia: 0.2,
        kind: RoofKind::Footprint {
            ring: c.to_vec(),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    })
    .unwrap();
    for (name, number, point) in [("Office", "101", (2.5, 3.0)), ("Store", "102", (7.5, 3.0))] {
        m.add_room(&RoomSpec {
            level: lv,
            name: name.into(),
            number: number.into(),
            point,
            height: 3.0,
        })
        .unwrap();
    }
    let ct = m.add_catalog_member_type("R 400x400").unwrap();
    let bt = m.add_catalog_member_type("IPE 300").unwrap();
    m.add_column(&ColumnSpec {
        level: lv,
        top_level: Some(l2),
        member_type: ct,
        structural: true,
        at: (2.5, 1.5),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    m.add_beam(&BeamSpec {
        top_level: None,
        level: l2,
        member_type: bt,
        a: (0.0, 3.0, 0.0),
        b: (10.0, 3.0, 0.0),
        bulge: 0.0,
        yjust: Default::default(),
        zjust: Default::default(),
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Auto,
    })
    .unwrap();
    m.add_dim(&DimSpec {
        level: lv,
        kind: DimKind::Linear,
        refs: vec![
            DimRef::AxisEnd { wall: w[0], end: 0 },
            DimRef::AxisEnd { wall: w[0], end: 1 },
        ],
        dir: (0.0, 0.0),
        side: -1.0,
        offset: 1.0,
        tier: -1,
        auto: false,
    })
    .unwrap();
    m.tag_all(lv, &[TagCat::Door, TagCat::Window, TagCat::Room], false).unwrap();
    let sheet = m.add_sheet(&SheetDef::new("A-101", "Plans")).unwrap();
    m.add_viewport(&ViewportDef {
        sheet,
        view: ViewRef::Plan {
            level: lv,
            cut: DEFAULT_CUT,
        },
        scale: 100.0,
        center: (150.0, 150.0),
        crop: None,
        title: "Plan".into(),
    })
    .unwrap();
    m.add_schedule_place(&SchedulePlace {
        sheet,
        schedule: "walls".into(),
        pos: (300.0, 280.0),
    })
    .unwrap();
}

/// HOOK: showcase projects are built elsewhere. When their fixtures land, return them from
/// here (one sweep per showcase) and keep `build_compact` as the small case; nothing else in
/// this file needs to change.
fn project_model() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    build_compact(&mut m);
    m
}

fn app_for(sc: Scenario) -> EditorApp {
    let mut ed = Editor::new_in_memory().unwrap();
    if sc != Scenario::Empty {
        ed.replace_model(project_model()).unwrap();
    }
    let mut a = EditorApp::new(ed, None, "test".into());
    let m = &a.ed.model;
    let first = |t: &str| ec::ids(m, t).first().copied();
    a.ed.selection = match sc {
        Scenario::Empty | Scenario::Project => vec![],
        Scenario::Wall => first("wall").map(Sel::Wall).into_iter().collect(),
        Scenario::Door => first("opening").map(Sel::Opening).into_iter().collect(),
        Scenario::Floor => first("slab").map(Sel::Slab).into_iter().collect(),
        Scenario::Roof => {
            first("roof").map(|id| Sel::Ext(structx::ROOF_CODE, id)).into_iter().collect()
        }
        Scenario::Column => {
            first("col").map(|id| Sel::Body(BodyKind::Column, id)).into_iter().collect()
        }
        Scenario::Mixed => [
            first("wall").map(Sel::Wall),
            first("opening").map(Sel::Opening),
            first("slab").map(Sel::Slab),
            first("room").map(Sel::Room),
        ]
        .into_iter()
        .flatten()
        .collect(),
    };
    a
}

// ---------------------------------------------------------------- frames

fn new_ctx() -> egui::Context {
    let ctx = ddc_ui::theme::headless_ctx();
    ctx.enable_accesskit();
    ctx
}

/// One window frame; returns the titles of the windows it drew (`<modal>` for a modal).
fn frame(a: &mut EditorApp, ctx: &egui::Context, t: &mut f64) -> BTreeSet<String> {
    frame_with(a, ctx, t, vec![])
}

fn frame_with(
    a: &mut EditorApp,
    ctx: &egui::Context,
    t: &mut f64,
    events: Vec<egui::Event>,
) -> BTreeSet<String> {
    frame_text(a, ctx, t, events).0
}

/// The windows of a frame, and what its controls and texts say with their on/off state.
fn frame_text(
    a: &mut EditorApp,
    ctx: &egui::Context,
    t: &mut f64,
    events: Vec<egui::Event>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    *t += 0.05;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            AT.get().into(),
        )),
        time: Some(*t),
        events,
        ..Default::default()
    };
    let out = ctx.run(input, |c| a.ui(c, None));
    let mut wins = BTreeSet::new();
    let mut texts = BTreeSet::new();
    if let Some(u) = out.platform_output.accesskit_update {
        let root = u.tree.as_ref().map(|tr| tr.root);
        for (id, node) in u.nodes {
            texts.insert(format!(
                "{:?}|{:?}|{:?}|{:?}|{:?}",
                node.role(),
                node.label(),
                node.value(),
                node.toggled(),
                node.is_selected()
            ));
            if node.role() == accesskit::Role::Window && Some(id) != root {
                wins.insert(node.label().unwrap_or("").to_string());
            }
        }
    }
    if ctx.memory(|m| m.top_modal_layer()).is_some() {
        wins.insert("<modal>".into());
    }
    (wins, texts)
}

// ---------------------------------------------------------------- one run

fn project_uid(m: &Model) -> Option<String> {
    m.sql()
        .query_row("SELECT value FROM meta WHERE key='project_uid'", [], |r| {
            r.get::<_, rusqlite::types::Value>(0)
        })
        .ok()
        .map(|v| format!("{v:?}"))
}

fn integrity(m: &Model, base: &[ddc_model::Issue], tag: &str, bad: &mut Vec<String>) {
    match m.integrity_regressions(base) {
        Ok(iss) if iss.is_empty() => {}
        Ok(iss) => bad.push(format!("{tag}: integrity {iss:?}")),
        Err(e) => bad.push(format!("{tag}: integrity check failed: {e}")),
    }
}

/// What opening a window must leave alone.
#[derive(Clone, Debug, PartialEq)]
struct Untouched {
    content: u64,
    /// Grows with every write, also one that leaves the content equal.
    writes: u64,
    undo: usize,
    redo: usize,
    /// Grows with every redraw of the views too: see `REDRAWS_ON_OPEN`.
    revision: u64,
}

fn untouched(a: &EditorApp) -> Untouched {
    Untouched {
        content: a.ed.model.content_hash().unwrap(),
        writes: a.ed.model.change_head(),
        undo: a.ed.undo_len(),
        redo: a.ed.redo_len(),
        revision: a.ed.revision,
    }
}

/// The window `id` opened stays open for some frames and is cancelled with Esc.
fn wait_and_cancel(a: &mut EditorApp, ctx: &egui::Context, t: &mut f64) {
    for _ in 0..3 {
        frame(a, ctx, t);
    }
    let esc = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame_with(a, ctx, t, vec![esc(true)]);
    frame_with(a, ctx, t, vec![esc(false)]);
}

/// Runs `id` once in scenario `sc` on a fresh app; returns the broken invariants.
fn exercise(id: &str, sc: Scenario) -> Vec<String> {
    let tag = format!("{}[{id}]", sc.name());
    let mut bad = vec![];
    let mut a = app_for(sc);
    let ctx = new_ctx();
    let mut t = 0.0;
    frame(&mut a, &ctx, &mut t);
    let wins0 = frame(&mut a, &ctx, &mut t);
    let base = a.ed.model.check_integrity().unwrap_or_default();
    let uid0 = project_uid(&a.ed.model);
    let h0 = a.ed.model.content_hash().unwrap();
    let dump0 = ec::dump_data(&a.ed.model);
    let steps0 = a.ed.undo_len();
    let state0 = untouched(&a);
    let said0 = (a.sh.toasts.history.len(), a.ed.status.clone());
    // a command that acts may clear the selection (Hide does): the refusal is about the one before
    let none_selected = a.ed.selection.is_empty();

    a.run(id);
    frame(&mut a, &ctx, &mut t);
    let wins1 = frame(&mut a, &ctx, &mut t);

    let m = &a.ed.model;
    let swapped = project_uid(m) != uid0;
    let base = if swapped { vec![] } else { base };
    integrity(m, &base, &tag, &mut bad);
    let changed = !swapped && m.content_hash().unwrap() != h0;
    let steps = a.ed.undo_len();
    let opened: Vec<&String> = wins1.difference(&wins0).collect();
    if UX68D.contains(&id) && none_selected && sc != Scenario::Empty {
        let said = (a.sh.toasts.history.len(), a.ed.status.clone());
        if said.0 == said0.0 && said.1 == said0.1 {
            bad.push(format!("{tag}: nothing selected, refused without a word (ux68d)"));
        }
    }
    if !changed {
        if !swapped && !opened.is_empty() {
            let open = untouched(&a);
            let redraws = REDRAWS_ON_OPEN.iter().any(|(k, _)| *k == id);
            if redraws && open.revision == state0.revision {
                bad.push(format!("{tag}: redraws nothing now, remove it from REDRAWS_ON_OPEN"));
            }
            let revision = if redraws { open.revision } else { state0.revision };
            if open != (Untouched { revision, ..state0.clone() }) {
                bad.push(format!("{tag}: opened {opened:?}: {state0:?} became {open:?}"));
            }
            wait_and_cancel(&mut a, &ctx, &mut t);
            let after = untouched(&a);
            if after != open {
                bad.push(format!("{tag}: {opened:?} open, then Esc: {open:?} became {after:?}"));
            }
        }
        return bad;
    }
    if !opened.is_empty() {
        bad.push(format!("{tag}: opened {opened:?} and changed the model"));
    }
    match steps.checked_sub(steps0) {
        Some(1) => {}
        Some(0) => bad.push(format!("{tag}: changed the model without an undo step")),
        Some(n) => bad.push(format!("{tag}: one command, {n} undo steps")),
        None => bad.push(format!("{tag}: changed the model and dropped undo steps")),
    }
    if steps <= steps0 {
        return bad;
    }
    a.run("edit.undo");
    frame(&mut a, &ctx, &mut t);
    let m = &a.ed.model;
    if m.content_hash().unwrap() != h0 {
        let diff = ec::diff(&ec::dump_data(m), &dump0);
        bad.push(format!("{tag}: undo does not restore the content{diff}"));
    }
    if a.ed.undo_len() != steps0 {
        bad.push(format!("{tag}: undo left {} steps, want {steps0}", a.ed.undo_len()));
    }
    integrity(m, &base, &format!("{tag} after undo"), &mut bad);
    bad
}

// ---------------------------------------------------------------- sweep

fn exempt() -> BTreeSet<&'static str> {
    EXEMPT.iter().map(|(k, _)| *k).collect()
}

/// Registry commands and registered handlers, sorted.
fn all_commands() -> (BTreeSet<String>, EditorApp) {
    let a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
    let mut ids: BTreeSet<String> =
        Registry::builtin().all().iter().map(|c| c.id.clone()).collect();
    ids.extend(a.handlers.keys().cloned());
    (ids, a)
}

fn swept() -> Vec<String> {
    let only: Vec<String> = std::env::var("DDC_CMDINV_ONLY")
        .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let ex = exempt();
    let (ids, _) = all_commands();
    ids.into_iter()
        .filter(|id| !ex.contains(id.as_str()))
        .filter(|id| only.is_empty() || only.iter().any(|p| id.starts_with(p.as_str())))
        .collect()
}

fn sweep(sc: Scenario) {
    isolate();
    let ids = swept();
    let mut bad = vec![];
    for chunk in ids.chunks(PAR) {
        let runs: Vec<_> = chunk
            .iter()
            .map(|id| {
                let id2 = id.clone();
                let h = on_thread(format!("{}:{id}", sc.name()), move || exercise(&id2, sc));
                (id.clone(), h)
            })
            .collect();
        for (id, h) in runs {
            match h.join() {
                Ok(v) => bad.extend(v),
                Err(p) => bad.push(format!("{}[{id}]: panicked: {}", sc.name(), panic_text(&*p))),
            }
        }
    }
    eprintln!("command invariants {}: {} commands run", sc.name(), ids.len());
    assert!(bad.is_empty(), "{} broken invariants:\n{}", bad.len(), bad.join("\n"));
}

/// 800x520, 1366x768 at 150 %, 1366x768 and 1366x768 at 200 %, in points.
const SMALL_SCREENS: [(f32, f32); 4] = [SMALL, (800.0, 520.0), (1366.0, 768.0), (683.0, 384.0)];

/// The window `id` opens: None without a footer, else what is wrong with it on a small screen:
/// the footer off the screen, or Tab alone not bringing the focus to one of its buttons.
fn small_window(id: &str, sc: Scenario, size: (f32, f32)) -> Option<Vec<String>> {
    AT.set(size);
    let mut a = app_for(sc);
    let ctx = new_ctx();
    let mut t = 0.0;
    frame(&mut a, &ctx, &mut t);
    a.run(id);
    for _ in 0..6 {
        frame(&mut a, &ctx, &mut t);
    }
    let r = ddc_app::ui_kit::footer_rect(&ctx)?;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
    let at = format!("{}[{id}] {size:?}", sc.name());
    if !screen.expand(1.0).contains_rect(r) {
        return Some(vec![format!("{at}: footer {r:?} is off the screen")]);
    }
    let tab = |pressed| egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: Some(egui::Key::Tab),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for _ in 0..200 {
        frame_with(&mut a, &ctx, &mut t, vec![tab(true), tab(false)]);
        // a scroll that follows the focus takes a moment
        t += 0.5;
        frame(&mut a, &ctx, &mut t);
        frame(&mut a, &ctx, &mut t);
        let Some(f) = ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f)) else { continue };
        let in_footer = ddc_app::ui_kit::footer_rect(&ctx).is_some_and(|r| r.expand(2.0).contains(f.rect.center()));
        if in_footer && f.interact_rect.is_positive() {
            return Some(vec![]);
        }
    }
    Some(vec![format!("{at}: Tab does not come to a button of the footer")])
}

#[test]
fn every_window_keeps_its_buttons_on_a_small_screen() {
    isolate();
    let mut bad = vec![];
    for sc in [Scenario::Project, Scenario::Wall] {
        let mut ids: Vec<_> = swept();
        for size in SMALL_SCREENS {
            let mut with_window = vec![];
            for chunk in ids.chunks(PAR) {
                let runs: Vec<_> = chunk
                    .iter()
                    .map(|id| {
                        let id2 = id.clone();
                        (id, on_thread(format!("small:{id}"), move || small_window(&id2, sc, size)))
                    })
                    .collect();
                for (id, h) in runs {
                    match h.join() {
                        Ok(Some(v)) => {
                            with_window.push(id.clone());
                            bad.extend(v);
                        }
                        Ok(None) => {}
                        Err(p) => bad.push(format!("{}[{id}]: panicked: {}", sc.name(), panic_text(&*p))),
                    }
                }
            }
            // the other sizes run only the commands that opened such a window at the first one
            ids = if size == SMALL { with_window } else { ids };
        }
    }
    assert!(bad.is_empty(), "{} windows:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn every_command_on_an_empty_project() {
    sweep(Scenario::Empty);
}

#[test]
fn every_command_on_the_project_without_selection() {
    sweep(Scenario::Project);
}

#[test]
fn every_command_on_the_project_with_a_wall_selected() {
    sweep(Scenario::Wall);
}

#[test]
fn every_command_on_the_project_with_a_mixed_selection() {
    sweep(Scenario::Mixed);
}

// ---------------------------------------------------------------- the hint card

/// Commands that light a tool and show no card, each with the reason.
const NO_CARD: [(&str, &str); 0] = [];

/// `id` left the app in a tool that shows no card and opened no window to explain itself.
fn card_fault(id: &str, sc: Scenario) -> Option<String> {
    let mut a = app_for(sc);
    let ctx = new_ctx();
    let mut t = 0.0;
    frame(&mut a, &ctx, &mut t);
    let wins0 = frame(&mut a, &ctx, &mut t);
    a.run(id);
    frame(&mut a, &ctx, &mut t);
    let wins1 = frame(&mut a, &ctx, &mut t);
    if wins1.difference(&wins0).next().is_some() || NO_CARD.iter().any(|(k, _)| *k == id) {
        return None;
    }
    let tool = a.active_command()?;
    a.card_keys().is_empty().then(|| format!("{}[{id}]: {tool} runs without a card", sc.name()))
}

/// Every command of the registry: one that leaves a tool running says what the next click is,
/// or opens a window.
#[test]
fn every_running_tool_has_its_card() {
    isolate();
    let ids = swept();
    let mut bad = vec![];
    for sc in [Scenario::Project, Scenario::Wall] {
        for chunk in ids.chunks(PAR) {
            let runs: Vec<_> = chunk
                .iter()
                .map(|id| {
                    let id2 = id.clone();
                    (id, on_thread(format!("card:{id}"), move || card_fault(&id2, sc)))
                })
                .collect();
            for (id, h) in runs {
                match h.join() {
                    Ok(v) => bad.extend(v),
                    Err(p) => bad.push(format!("{}[{id}]: panicked: {}", sc.name(), panic_text(&*p))),
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} commands without a card:\n{}", bad.len(), bad.join("\n"));
}

// ---------------------------------------------------------------- a visible answer

/// Commands that draw, edit and select the model.
const DRAW: [&str; 13] = [
    "arch.", "str.", "struct.", "mep.", "ann.", "mod.", "edit.", "sel.", "ctx.", "mass.", "e3d.",
    "sketch.", "elem.",
];

/// What a person sees of the state: every text and switch on screen, the message, the selection,
/// the running tool, the view and the model.
#[derive(PartialEq)]
struct Seen {
    texts: BTreeSet<String>,
    said: (u64, usize, Option<String>),
    selection: Vec<Sel>,
    tool: Option<&'static str>,
    view: (bool, Option<i64>),
    content: u64,
}

fn seen(a: &mut EditorApp, ctx: &egui::Context, t: &mut f64) -> Seen {
    let texts = frame_text(a, ctx, t, vec![]).1;
    Seen {
        texts,
        said: (a.ed.status_seq, a.sh.toasts.history.len(), a.ed.status.clone()),
        selection: a.ed.selection.clone(),
        tool: a.active_command(),
        view: (a.view3d, a.section),
        content: a.ed.model.content_hash().unwrap(),
    }
}

/// `id` pressed once leaves something to see: a result or a message, never a raw catalog key.
fn answers(id: &str, sc: Scenario) -> Option<String> {
    let mut a = app_for(sc);
    let ctx = new_ctx();
    let mut t = 0.0;
    frame(&mut a, &ctx, &mut t);
    frame(&mut a, &ctx, &mut t);
    let before = seen(&mut a, &ctx, &mut t);
    if !a.run(id) {
        return Some(format!("{}[{id}]: no handler", sc.name()));
    }
    frame(&mut a, &ctx, &mut t);
    let after = seen(&mut a, &ctx, &mut t);
    if after == before {
        return Some(format!("{}[{id}]: nothing to see", sc.name()));
    }
    let raw = after.said.2.filter(|s| !s.contains(' ') && a.sh.cat.t(s) != *s);
    raw.map(|s| format!("{}[{id}]: raw key {s}", sc.name()))
}

/// The commands with a selection of one kind are those that name a kind or can be repeated.
fn answered(sc: Scenario, prefixes: &[&str]) {
    isolate();
    let reg = Registry::builtin();
    let whole = matches!(sc, Scenario::Empty | Scenario::Project);
    let ids: Vec<String> = swept()
        .into_iter()
        .filter(|id| prefixes.iter().any(|p| id.starts_with(p)))
        .filter(|id| {
            reg.get(id).is_some_and(|c| c.alias.is_none() && (whole || c.repeatable || !c.context.is_empty()))
        })
        .collect();
    let mut bad = vec![];
    for chunk in ids.chunks(PAR) {
        let runs: Vec<_> = chunk
            .iter()
            .map(|id| {
                let id2 = id.clone();
                (id, on_thread(format!("{}:{id}", sc.name()), move || answers(&id2, sc)))
            })
            .collect();
        for (id, h) in runs {
            match h.join() {
                Ok(v) => bad.extend(v),
                Err(p) => bad.push(format!("{}[{id}]: panicked: {}", sc.name(), panic_text(&*p))),
            }
        }
    }
    eprintln!("visible answer {}: {} commands", sc.name(), ids.len());
    assert!(bad.is_empty(), "{} without an answer:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn drawing_commands_answer_on_an_empty_project() {
    answered(Scenario::Empty, &DRAW);
}

#[test]
fn drawing_commands_answer_on_the_project() {
    answered(Scenario::Project, &DRAW);
}

#[test]
fn manager_commands_answer_on_the_project() {
    answered(Scenario::Project, &["mgr."]);
}

#[test]
fn drawing_commands_answer_on_a_wall() {
    answered(Scenario::Wall, &DRAW);
}

#[test]
fn drawing_commands_answer_on_a_door() {
    answered(Scenario::Door, &DRAW);
}

#[test]
fn drawing_commands_answer_on_a_floor() {
    answered(Scenario::Floor, &DRAW);
}

#[test]
fn drawing_commands_answer_on_a_roof() {
    answered(Scenario::Roof, &DRAW);
}

#[test]
fn drawing_commands_answer_on_a_column() {
    answered(Scenario::Column, &DRAW);
}

// ---------------------------------------------------------------- coverage and fixture

#[test]
fn the_sweep_covers_every_command_and_the_exempt_list_only_shrinks() {
    isolate();
    let (ids, a) = all_commands();
    let shell: BTreeSet<String> = a.sh.reg.all().iter().map(|c| c.id.clone()).collect();
    let builtin: BTreeSet<String> =
        Registry::builtin().all().iter().map(|c| c.id.clone()).collect();
    assert_eq!(shell, builtin, "the shell registry is Registry::builtin()");
    assert!(ids.len() > 400, "only {} commands found", ids.len());
    let stray: Vec<&String> = a.handlers.keys().filter(|k| !builtin.contains(*k)).collect();
    assert!(stray.is_empty(), "handlers outside the registry: {stray:?}");
    assert!(EXEMPT.len() <= EXEMPT_MAX, "EXEMPT has {}, ceiling {EXEMPT_MAX}", EXEMPT.len());
    assert!(EXEMPT.len() == EXEMPT_MAX, "EXEMPT shrank to {}: lower EXEMPT_MAX", EXEMPT.len());
    let mut seen = BTreeSet::new();
    for (id, why) in EXEMPT.iter().chain(REDRAWS_ON_OPEN) {
        assert!(seen.insert(*id), "duplicate entry {id}");
        assert!(ids.contains(*id), "the lists name no command: {id}");
        assert!(!why.trim().is_empty() && !why.contains('\n'), "{id}: one-line reason");
    }
}

#[test]
fn the_compact_project_is_clean_and_rich() {
    let m = project_model();
    ec::assert_clean(&m, "compact project");
    for (t, n) in [
        ("level", 2),
        ("wall", 5),
        ("opening", 4),
        ("slab", 1),
        ("roof", 1),
        ("room", 2),
        ("grid", 2),
        ("col", 1),
        ("beam", 1),
        ("dim", 1),
        ("sheet", 1),
    ] {
        assert!(ec::count(&m, t) >= n, "{t}: {} rows, want at least {n}", ec::count(&m, t));
    }
}

#[test]
fn a_run_finds_opened_windows_and_project_swaps() {
    isolate();
    let h = on_thread("cmdinv.self".into(), || {
        let mut a = app_for(Scenario::Project);
        let ctx = new_ctx();
        let mut t = 0.0;
        frame(&mut a, &ctx, &mut t);
        let w0 = frame(&mut a, &ctx, &mut t);
        a.run("mgr.settings");
        frame(&mut a, &ctx, &mut t);
        let w1 = frame(&mut a, &ctx, &mut t);
        let uid = project_uid(&a.ed.model);
        let other = project_uid(&project_model());
        (w1.difference(&w0).count(), uid.is_some() && uid != other)
    });
    let (opened, distinct) = h.join().unwrap();
    assert!(opened >= 1, "the settings window was not seen");
    assert!(distinct, "two projects share a project_uid: swaps would go unseen");
}

// ---------------------------------------------------------------- disabled commands

fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
}

/// Catalog text of `key` in a representative locale set: present, non-empty, ru in Cyrillic.
fn both_langs(a: &EditorApp, key: &str, tag: &str, bad: &mut Vec<String>) {
    for lang in [Lang::En, Lang::De, Lang::Ja, Lang::Ar, Lang::Ru] {
        let v = a.sh.cat.table(lang).get(key).and_then(|v| v.as_str()).unwrap_or("");
        if v.trim().is_empty() {
            bad.push(format!("{tag}: no {lang:?} text for {key}"));
        } else if lang == Lang::Ru && !has_cyrillic(v) {
            bad.push(format!("{tag}: ru text of {key} is not Russian: {v:?}"));
        }
    }
}

fn disabled_reasons(sc: Scenario) -> Vec<String> {
    let mut bad = vec![];
    let mut a = app_for(sc);
    let ctx = new_ctx();
    let mut t = 0.0;
    frame(&mut a, &ctx, &mut t);
    frame(&mut a, &ctx, &mut t);
    let reg = Registry::builtin();
    for c in reg.all() {
        let tag = format!("{}[{}] disabled", sc.name(), c.id);
        if a.sh.ribbon.enabled(&reg, &c.id) {
            continue;
        }
        let Some(text) = a.sh.ribbon.blocked_reason(&reg, &c.id).map(str::to_string) else {
            both_langs(&a, "ribbon.soon_tip", &tag, &mut bad);
            continue;
        };
        if text.trim().is_empty() {
            bad.push(format!("{tag}: empty reason"));
        }
        let id = reg.resolve(&c.id);
        let Some(op) = CAPS_OPS.into_iter().find(|o| o.command() == id) else {
            // The tip follows the app language, so check the catalog key in both
            if ddc_app::modify_tools::NEEDS_SELECTION.iter().any(|n| *n == id) {
                both_langs(&a, "modify_ops.op.select_first", &tag, &mut bad);
                continue;
            }
            // a blocker outside the transform gate: the shown (ru) text is all there is
            if !has_cyrillic(&text) {
                bad.push(format!("{tag}: reason {text:?} has no ru text"));
            }
            continue;
        };
        match gate_for(op, &a.ed.selection) {
            ddc_app::elem::caps::Gate::Refused { why, .. } => {
                both_langs(&a, why, &tag, &mut bad);
                both_langs(&a, "caps.refused", &tag, &mut bad);
            }
            g => bad.push(format!("{tag}: disabled, but the gate says {g:?}")),
        }
    }
    if sc == Scenario::Project {
        for id in UX68D {
            let tag = format!("{}[{id}] (ux68d)", sc.name());
            if a.sh.ribbon.enabled(&reg, id) {
                bad.push(format!("{tag}: enabled with nothing selected"));
            } else if a.sh.ribbon.blocked_reason(&reg, id).is_none_or(|r| r.trim().is_empty()) {
                bad.push(format!("{tag}: greyed without a reason"));
            }
        }
    }
    bad
}

#[test]
fn disabled_commands_explain_why_in_en_and_ru() {
    isolate();
    let scs = [Scenario::Empty, Scenario::Project, Scenario::Wall, Scenario::Mixed];
    let mut bad = vec![];
    for sc in scs {
        match on_thread(format!("cmdinv.off.{}", sc.name()), move || disabled_reasons(sc)).join() {
            Ok(v) => bad.extend(v),
            Err(p) => bad.push(format!("{}: panicked: {}", sc.name(), panic_text(&*p))),
        }
    }
    assert!(bad.is_empty(), "{} problems:\n{}", bad.len(), bad.join("\n"));
}
