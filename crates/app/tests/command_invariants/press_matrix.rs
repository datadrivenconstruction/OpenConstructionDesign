// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The press matrix: every command, and by a real mouse click every control on the screen, in the
//! states a person works in ([`St`]). Each press runs on a fresh app and thread and must:
//! - not panic, and leave a model that passes the integrity check;
//! - show something: a view, window, tool, selection, message or lit control;
//! - say why when the button is off (its description or tooltip);
//! - end by Esc: windows, menus and tools it opened are gone, and Esc itself changes no model;
//! - be one undo step that brings the content back byte for byte;
//! - leave a file opened read-only as it is on the disk.
//! Each test prints its part of the matrix, one `MATRIX` line per press, past the output capture.
use super::*;
use egui::accesskit::{Node, Role};
use egui::{pos2, Event, Modifiers, PointerButton, Pos2, Rect};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

#[path = "window_matrix.rs"]
mod windows;

const SIZE: egui::Vec2 = egui::vec2(1600.0, 1000.0);
/// Esc presses a person gives before calling a tool or a window stuck.
const ESC: usize = 4;

/// (id or control, state or `*`, why nothing is seen).
const QUIET: &[(&str, &str, &str)] = &[
    ("OpenConstructionERP", "*", "the browser opens"),
    ("OpenConstructionAcademy", "*", "the browser opens"),
    ("3,000", "halfway", "the wall already has this height"),
];
/// (id or control, state or `*`, why Esc leaves something open).
const STAYS: &[(&str, &str, &str)] = &[
    ("First steps", "*", "the lesson card stays while its tools are tried; Esc is the tool's"),
    ("First steps: a short guided tutorial", "*", "the same lesson card"),
    ("help.tutorial", "*", "the same lesson card"),
    ("Graphics", "*", "a strip of the 3D view beside the tools; Esc is the tool's"),
    ("view.vg_3d", "*", "the same strip"),
];

/// What keeps moving after the press because that is what it is for.
const MOVES: &[(&str, &str, &str)] = &[
    ("view.orbit_auto", "*", "the model turns until it is stopped"),
];

/// The schedule table opens in place of the plan: Esc leads back to the plan and says how the
/// table comes again.
const TABLE_ESC: [&str; 4] = ["data.table", "view.schedule", "ui.layout.set.5", "ui.layout.prev"];

/// The 3D callbacks are new objects in every frame: their place stands in for them.
fn plain(s: egui::Shape) -> egui::Shape {
    match s {
        egui::Shape::Vec(v) => egui::Shape::Vec(v.into_iter().map(plain).collect()),
        egui::Shape::Callback(c) => egui::Shape::rect_filled(c.rect, 0.0, egui::Color32::BLACK),
        s => s,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum St {
    Empty,
    /// The start screen over an empty project.
    Start,
    Project,
    /// The sample house, nothing selected.
    Sample,
    /// The sample house with the first element of this table selected.
    One(&'static str),
    /// Every element of the compact project selected.
    Many,
    D3,
    Section,
    Sheet,
    Schedule,
    /// The wall tool after its first click.
    HalfWay,
    ReadOnly,
    /// The right-click menu of a selected wall.
    Menu,
    Palette,
}

impl St {
    fn name(self) -> String {
        match self {
            St::One(t) => format!("one {t}"),
            s => format!("{s:?}").to_lowercase(),
        }
    }
}

fn sel_of(table: &str, id: i64) -> Sel {
    match table {
        "wall" => Sel::Wall(id),
        "opening" => Sel::Opening(id),
        "curtain_wall" => Sel::Curtain(id),
        "slab" => Sel::Slab(id),
        "room" => Sel::Room(id),
        "mass" => Sel::Mass(id),
        "mep_run" => Sel::Mep(id),
        "comp" => Sel::Comp(id),
        "roof" => Sel::Ext(structx::ROOF_CODE, id),
        "stair" => Sel::Ext(structx::STAIR_CODE, id),
        "railing" => Sel::Ext(structx::RAILING_CODE, id),
        "grid" => Sel::Ext(structx::GRID_CODE, id),
        t => Sel::Body(BodyKind::from_table(t).unwrap_or_else(|| panic!("no selection for {t}")), id),
    }
}

/// The compact project as a file on the disk, one per process.
fn saved_file() -> &'static PathBuf {
    static FILE: OnceLock<PathBuf> = OnceLock::new();
    FILE.get_or_init(|| {
        let p = std::env::temp_dir().join(format!("ddc_press_{}.ddc", std::process::id()));
        let mut ed = Editor::new_in_memory().unwrap();
        ed.replace_model(project_model()).unwrap();
        ed.save_project_as(&p).unwrap();
        p
    })
}

/// A shape in a few words, for a fault text.
fn short(s: &egui::epaint::ClippedShape) -> String {
    let b = s.shape.visual_bounding_rect();
    let text = match &s.shape {
        egui::Shape::Text(t) => format!("text {:?}", t.galley.text().chars().take(30).collect::<String>()),
        egui::Shape::Rect(_) => "rect".into(),
        egui::Shape::Vec(v) => format!("group of {}", v.len()),
        // a shape without a size is told by its content alone
        other if !b.is_finite() => format!("{other:?}").chars().take(300).collect(),
        _ => "shape".into(),
    };
    format!("{text} {b:.1?} clip {:.1?}", s.clip_rect)
}

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    nodes: Vec<(u64, Node)>,
    windows: BTreeSet<String>,
    shapes: Vec<egui::epaint::ClippedShape>,
    /// Something went to the system: a link, the clipboard, a window command.
    sent: bool,
    /// What differed last between two frames of a picture that did not rest.
    moving: String,
    /// When the program wants its next frame.
    next: std::time::Duration,
}

impl Rig {
    fn at(st: St) -> Rig {
        let base = match st {
            St::Empty | St::Start | St::Sample | St::One(_) => Scenario::Empty,
            St::Menu => Scenario::Wall,
            _ => Scenario::Project,
        };
        let mut a = if st == St::ReadOnly {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.open_project_read_only(saved_file()).unwrap();
            assert!(ed.project.read_only());
            EditorApp::new(ed, None, "test".into())
        } else {
            app_for(base)
        };
        a.register_command("help.check_update", |a| a.ed.status = Some("not asked in tests".into()));
        ddc_app::file_pick::script_picks(vec![]);
        let ctx = new_ctx();
        let (nodes, windows, shapes) = Default::default();
        let mut r = Rig { a, ctx, t: 1.0, nodes, windows, shapes, sent: false, moving: String::new(), next: Default::default() };
        r.rest();
        match st {
            St::Empty | St::Project | St::ReadOnly => {}
            St::Start => r.a.open_start(),
            St::Sample | St::One(_) => {
                assert!(r.a.run("help.sample"));
                r.rest();
                assert!(ec::count(&r.a.ed.model, "wall") > 4, "the sample house is open");
                if let St::One(table) = st {
                    let id = *ec::ids(&r.a.ed.model, table).first().unwrap_or_else(|| panic!("the house has no {table}"));
                    r.a.ed.selection = vec![sel_of(table, id)];
                }
            }
            St::Many => {
                let m = &r.a.ed.model;
                let all = ["wall", "opening", "slab", "room", "roof", "col", "beam"];
                r.a.ed.selection =
                    all.iter().flat_map(|t| ec::ids(m, t).into_iter().map(|id| sel_of(t, id))).collect();
            }
            St::D3 => assert!(r.a.run("view.3d")),
            St::Section => {
                assert!(r.a.run("view.section_here"));
                r.rest();
                assert!(r.a.section.is_some(), "a section is on screen");
            }
            St::Sheet => ddc_app::sheet_view::open(ec::ids(&r.a.ed.model, "sheet")[0]),
            St::Schedule => assert!(r.a.run("view.schedule")),
            St::HalfWay => {
                assert!(r.a.run("arch.wall"));
                r.rest();
                let at = r.a.plan.screen_of(r.a.plan.center).expect("the plan is drawn");
                r.click(at, PointerButton::Primary);
                r.rest();
                assert_eq!(r.a.active_command(), Some("arch.wall"));
            }
            St::Menu => {
                let at = r.a.plan.screen_of(r.a.plan.center).expect("the plan is drawn");
                let was = r.nodes.len();
                r.click(at, PointerButton::Secondary);
                r.rest();
                assert!(r.nodes.len() > was, "a right click opens the menu");
            }
            St::Palette => assert!(r.a.run("app.palette")),
        }
        r.rest();
        // a notice of the opening that runs out later would pass for the answer to the press
        assert!(r.idle(), "{}: comes to rest before the press", st.name());
        r.rest();
        if matches!(st, St::One(_) | St::Many) {
            assert!(!r.a.ed.selection.is_empty(), "{}: the selection holds", st.name());
        }
        r
    }

    fn frame(&mut self, dt: f64, events: Vec<Event>) {
        self.t += dt;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        // a blinking text cursor is no news
        self.ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        let out = self.ctx.run(input, |c| a.ui(c, None));
        self.shapes = out.shapes;
        for s in &mut self.shapes {
            s.shape = plain(std::mem::replace(&mut s.shape, egui::Shape::Noop));
        }
        self.sent |= !out.platform_output.commands.is_empty()
            || out.viewport_output.values().any(|v| !v.commands.is_empty());
        self.next = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        self.windows.clear();
        if let Some(u) = out.platform_output.accesskit_update {
            let root = u.tree.as_ref().map(|tr| tr.root);
            for (id, n) in &u.nodes {
                if n.role() == Role::Window && Some(*id) != root {
                    self.windows.insert(n.label().unwrap_or("").to_string());
                }
            }
            self.nodes = u.nodes.into_iter().map(|(id, n)| (id.0, n)).collect();
        }
        if self.ctx.memory(|m| m.top_modal_layer()).is_some() {
            self.windows.insert("<modal>".into());
        }
        if egui::Popup::is_any_open(&self.ctx) || self.a.quick.menu.is_some() {
            self.windows.insert("<menu>".into());
        }
    }

    /// Frames until two in a row draw the same picture; false when it never rests. A task on its
    /// worker gets real time, up to a minute.
    fn rest(&mut self) -> bool {
        let t = std::time::Instant::now();
        let mut left = 24;
        while left > 0 {
            if ddc_app::shell::tasks_ui::running(&self.a) && t.elapsed().as_secs() < 60 {
                thread::sleep(std::time::Duration::from_millis(5));
                self.frame(0.05, vec![]);
                continue;
            }
            left -= 1;
            let was = std::mem::take(&mut self.shapes);
            self.frame(0.5, vec![]);
            if self.shapes == was {
                return true;
            }
            self.moving = match self.shapes.iter().zip(&was).find(|(a, b)| a != b) {
                Some((now, old)) => format!("{} after {}", short(now), short(old)),
                None => format!("{} shapes after {}", self.shapes.len(), was.len()),
            };
        }
        false
    }

    /// Nobody at the program for 1 s: it asks for no frame within the next second. A notice may
    /// run out first, and work on a thread (a copy, a picture) gets up to 10 s of real time.
    fn idle(&mut self) -> bool {
        let t = std::time::Instant::now();
        let (mut calm, mut frames) = (0, 0);
        while frames < 40 || t.elapsed().as_secs() < 10 {
            frames += 1;
            self.frame(0.5, vec![]);
            calm = if self.next.as_secs_f64() < 1.0 { 0 } else { calm + 1 };
            if calm == 2 {
                return true;
            }
            if calm == 0 && frames > 4 {
                thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        false
    }

    /// Name and size of every open window.
    fn sizes(&self) -> BTreeMap<String, egui::Vec2> {
        let windows = self.nodes.iter().filter(|(_, n)| n.role() == Role::Window);
        let size = |b: egui::accesskit::Rect| egui::vec2((b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32);
        windows.filter_map(|(_, n)| Some((n.label()?.to_string(), size(n.bounds()?)))).collect()
    }

    /// Windows whose size is another one after 60 frames with nobody at the program.
    fn grown(&mut self) -> Vec<String> {
        let was = self.sizes();
        let mut steps: BTreeMap<String, Vec<(usize, egui::Vec2)>> = BTreeMap::new();
        let mut now = was.clone();
        for k in 1..=60 {
            self.frame(0.05, vec![]);
            let next = self.sizes();
            for (n, s) in &next {
                if now.get(n).is_some_and(|o| (*o - *s).abs().max_elem() > 0.5) {
                    steps.entry(n.clone()).or_default().push((k, *s));
                }
            }
            now = next;
        }
        // a window without a size would pass unseen; `<menu>` and `<modal>` are no windows
        let blind = self.windows.iter().filter(|w| !w.starts_with('<') && !was.contains_key(*w));
        let mut bad: Vec<String> = blind.map(|w| format!("the size of the window {w:?} is not known")).collect();
        let other = |(n, a): (&String, &egui::Vec2)| {
            let b = now.get(n).filter(|b| (**b - *a).abs().max_elem() > 0.5)?;
            let at = steps.get(n).map(|s| s.iter().take(6).map(|(k, s)| format!("{k}: {s:?}")).collect::<Vec<_>>().join(", "));
            Some(format!("the window {n:?} goes from {a:?} to {b:?} by itself, by frame {}", at.unwrap_or_default()))
        };
        bad.extend(was.iter().filter_map(other));
        bad
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) {
        let ev = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
        self.frame(0.05, vec![Event::PointerMoved(pos)]);
        self.frame(0.05, vec![ev(true)]);
        self.frame(0.05, vec![ev(false)]);
        self.frame(0.05, vec![Event::PointerGone]);
    }

    fn esc(&mut self) {
        for pressed in [true, false] {
            let key = egui::Key::Escape;
            let ev = Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            self.frame(0.05, vec![ev]);
        }
    }

    fn labels(&self) -> BTreeSet<String> {
        let said = |n: &Node| [n.label().map(String::from), n.value().map(String::from)];
        self.nodes.iter().flat_map(|(_, n)| said(n)).flatten().collect()
    }

    fn look(&self) -> Look {
        let a = &self.a;
        Look {
            content: a.ed.model.content_hash().unwrap(),
            uid: project_uid(&a.ed.model),
            steps: a.ed.undo_len(),
            windows: self.windows.clone(),
            tool: a.active_command(),
            selection: a.ed.selection.clone(),
            view: (a.view3d, a.section, ddc_app::sheet_view::active(), ddc_app::drafting_view::active()),
            said: (a.ed.status_seq, a.sh.toasts.history.len(), a.ed.status.clone()),
            asked: ddc_app::file_pick::script_asked(),
            camera: format!("{:?}", a.view.camera),
            focus: self.ctx.memory(|m| m.focused()),
            shapes: self.shapes.clone(),
            layout: a.layout.clone(),
            panels: {
                let p = &a.prefs;
                format!("{} browser {} properties {} collapsed {:?}", a.layout, p.browser_open, p.props_open, p.panels_collapsed)
            },
        }
    }
}

struct Look {
    content: u64,
    uid: Option<String>,
    steps: usize,
    windows: BTreeSet<String>,
    tool: Option<&'static str>,
    selection: Vec<Sel>,
    view: (bool, Option<i64>, Option<i64>, Option<i64>),
    said: (u64, usize, Option<String>),
    /// File dialogs asked for.
    asked: u32,
    camera: String,
    focus: Option<egui::Id>,
    shapes: Vec<egui::epaint::ClippedShape>,
    /// The layout and its panels, as the settings hold them.
    panels: String,
    layout: String,
}

/// One line of the matrix.
#[derive(Default)]
struct Row {
    state: String,
    what: String,
    /// Off with its reason, or empty.
    off: String,
    /// What a person sees change.
    seen: Vec<String>,
    esc: &'static str,
    undo: &'static str,
    faults: Vec<String>,
}

impl Row {
    fn line(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let verdict = if self.faults.is_empty() { "ok" } else { "FAULT" };
        let seen = if self.seen.is_empty() { "-".to_string() } else { self.seen.join(", ") };
        let faults = self.faults.join("; ");
        let cells = [&*self.state, &*self.what, verdict, &*self.off, &*seen, self.esc, self.undo, &*faults];
        format!("MATRIX\t{}\n", cells.map(clean).join("\t"))
    }
}

/// The press is the command `id`, or the button that carries that command's name.
fn is_command(r: &Rig, id: &str, what: &str) -> bool {
    what == id || what == r.a.sh.cat.t(&format!("cmd.{id}"))
}

fn listed(list: &[(&str, &str, &str)], what: &str, st: St) -> bool {
    list.iter().any(|(w, s, _)| *w == what && (*s == "*" || *s == st.name()))
}

/// What the press left behind, then Esc, then one undo.
fn judge(r: &mut Rig, was: &Look, st: St, what: &str, base: &[ddc_model::Issue], row: &mut Row) {
    let moves = MOVES.iter().any(|(id, ..)| is_command(r, id, what));
    let t = std::time::Instant::now();
    if !r.rest() && !moves {
        row.faults.push(format!("the picture never comes to rest: {}", r.moving));
    } else if !moves && !r.idle() {
        row.faults.push(format!("asks for the next frame in {:?} with nobody at it", r.next));
    }
    let took = t.elapsed().as_secs_f64();
    let now = r.look();
    if !moves && now.windows.iter().any(|w| !was.windows.contains(w)) {
        row.faults.extend(r.grown());
    }
    let swapped = now.uid != was.uid;
    let changed = !swapped && now.content != was.content;
    let opened: Vec<String> = now.windows.difference(&was.windows).cloned().collect();
    let mut see = |on: bool, s: String| {
        if on {
            row.seen.push(s);
        }
    };
    see(swapped, "another project".into());
    see(changed, "model".into());
    see(!opened.is_empty(), format!("opens {opened:?}"));
    see(!was.windows.is_subset(&now.windows), "closes a window".into());
    see(now.tool != was.tool, format!("tool {}", now.tool.unwrap_or("off")));
    see(now.view != was.view, "view".into());
    see(now.selection != was.selection, "selection".into());
    see(now.said != was.said, format!("says {:?}", now.said.2.as_deref().unwrap_or("(notice)")));
    see(now.asked != was.asked, "asks for a file".into());
    see(now.camera != was.camera, "3D camera".into());
    see(now.focus.is_some() && now.focus != was.focus, "keyboard focus".into());
    see(r.sent, "goes to the system".into());
    see(now.shapes != was.shapes, "picture".into());
    if row.seen.is_empty() && !listed(QUIET, what, st) {
        row.faults.push("nothing to see".into());
    } else if !row.seen.is_empty() && listed(QUIET, what, st) {
        row.faults.push("something is seen now, remove it from QUIET".into());
    }
    if let Some(s) = now.said.2.as_ref().filter(|s| now.said != was.said && !s.contains(' ')) {
        if r.a.sh.cat.t(s) != **s {
            row.faults.push(format!("raw key {s}"));
        }
    }
    // slow work on a thread is no fault here, but it is written down
    if took > 1.0 {
        row.seen.push(format!("at rest after {took:.1} s"));
    }
    // an opening above its wall is allowed when the command itself says so at once
    let kind = r.a.sh.cat.t("warn.kind.opening_above");
    let told = now.said.2.iter().chain(r.a.sh.toasts.history.iter().skip(was.said.1).map(|(_, s)| s)).any(|s| s.contains(&kind))
        && now.said != was.said;
    let mut known = if swapped { vec![] } else { base.to_vec() };
    if told {
        let all = r.a.ed.model.check_integrity().unwrap_or_default();
        known.extend(all.into_iter().filter(|i| ddc_model::AboveTop::parse(&i.problem).is_some()));
    }
    integrity(&r.a.ed.model, &known, "after", &mut row.faults);

    let back = r.a.sh.cat.t("ux_layout.table_hidden");
    let shown = |r: &Rig| r.a.sh.toasts.live.iter().any(|t| t.text == back);
    let before = shown(r);
    let mut table_said = false;
    // a panel, docked or floating, belongs to the workspace: Esc closes windows only
    let titles: Vec<String> = ddc_app::shell::panel_fold::PANELS
        .iter()
        .filter(|d| !d.name_key.is_empty())
        .map(|d| r.a.sh.cat.t(d.name_key))
        .collect();
    for _ in 0..ESC {
        let window = r.windows.iter().find(|w| !was.windows.contains(*w) && !titles.contains(*w)).cloned();
        let running = r.a.active_command().map(String::from).or(window);
        let layout = r.a.layout.clone();
        r.esc();
        table_said |= !before && shown(r);
        // what stays open by agreement does not hold the table, unless this Esc ended it too
        let stays = |w: &String| listed(STAYS, what, st) && r.windows.contains(w);
        if let Some(ran) = running.filter(|w| r.a.layout != layout && !stays(w)) {
            row.faults.push(format!("one Esc ends {ran:?} and closes the table"));
        }
    }
    r.rest();
    let after = r.look();
    // a dialog that carries the name of a panel is still a dialog
    let dialog = opened.iter().any(|w| w == "<modal>");
    let (panels, windows): (Vec<&String>, Vec<&String>) = opened.iter().partition(|w| !dialog && titles.contains(*w));
    if let Some(p) = panels.iter().find(|p| !after.windows.contains(**p)) {
        row.faults.push(format!("Esc closes the panel {p:?}"));
    }
    // the table was open before the press: with nothing running Esc leaves it, all else stays
    let beside = |l: &Look| l.panels.split_once(' ').map(|p| p.1.to_string());
    let was_open = st == St::Schedule && now.layout == was.layout && beside(&after) == beside(&now);
    let table_left = table_said && (was_open || TABLE_ESC.contains(&what) && after.panels == was.panels);
    if after.panels != now.panels && !table_left {
        row.faults.push(format!("Esc turns the panels {:?} into {:?}", now.panels, after.panels));
    }
    let left: Vec<&String> = windows.into_iter().filter(|w| after.windows.contains(*w)).collect();
    let mut stuck = vec![];
    if !left.is_empty() {
        stuck.push(format!("{ESC} Esc leave {left:?} open"));
    }
    if let Some(t) = after.tool {
        stuck.push(format!("{ESC} Esc leave {t} running"));
    }
    row.esc = if opened.is_empty() && now.tool.is_none() { "-" } else { "ends it" };
    if !stuck.is_empty() {
        row.esc = "stays";
        if !listed(STAYS, what, st) {
            row.faults.extend(stuck);
        }
    }
    if after.content != now.content && !swapped {
        row.faults.push("Esc changes the model".into());
    }

    row.undo = "-";
    let by_undo = matches!(what, "edit.undo" | "edit.redo") || now.steps < was.steps;
    if changed && !by_undo {
        row.undo = "one step";
        if now.steps != was.steps + 1 {
            row.undo = "wrong";
            row.faults.push(format!("{} undo steps for one press", now.steps as i64 - was.steps as i64));
        }
        r.a.run("edit.undo");
        r.rest();
        if r.a.ed.model.content_hash().unwrap() != was.content {
            row.undo = "wrong";
            row.faults.push("one undo does not bring the content back".into());
        }
        integrity(&r.a.ed.model, base, "after undo", &mut row.faults);
    }
}

fn file_now() -> Vec<u8> {
    std::fs::read(saved_file()).unwrap()
}

fn press_command(id: &str, st: St) -> Row {
    let mut row = Row { state: st.name(), what: id.into(), ..Default::default() };
    let disk = (st == St::ReadOnly).then(file_now);
    let mut r = Rig::at(st);
    let base = r.a.ed.model.check_integrity().unwrap_or_default();
    let reg = Registry::builtin();
    if !r.a.sh.ribbon.enabled(&reg, id) {
        let why = r.a.sh.ribbon.blocked_reason(&reg, id).unwrap_or("").to_string();
        if !why.trim().contains(' ') {
            row.faults.push(format!("off without a reason: {why:?}"));
        }
        row.off = format!("off: {why}");
    }
    let was = r.look();
    r.sent = false;
    // the button is off, but a typed code or a chord still gets here
    if !r.a.run(id) {
        row.faults.push("no handler".into());
    }
    judge(&mut r, &was, st, id, &base, &mut row);
    if disk.is_some_and(|d| d != file_now()) {
        row.faults.push("the read-only file changed on the disk".into());
    }
    row
}

// ---------------------------------------------------------------- clicks

#[derive(Clone, Debug)]
struct Target {
    tab: String,
    role: Role,
    label: String,
    rect: Rect,
}

impl Target {
    fn name(&self) -> String {
        format!("{}/{:?} {:?} at {:.0},{:.0}", self.tab, self.role, self.label, self.rect.center().x, self.rect.center().y)
    }
}

fn clickable(role: Role) -> bool {
    use Role::*;
    matches!(role, Button | CheckBox | RadioButton | ComboBox | Link | Tab | MenuItem | Switch)
}

/// The app in `st` with the ribbon on `tab` (empty: as it came).
fn rig_on(st: St, tab: &str) -> Rig {
    let mut r = Rig::at(st);
    if !tab.is_empty() {
        let known = r.a.sh.reg.tabs();
        r.a.sh.ribbon.set_tab(tab, &known);
        r.rest();
    }
    r
}

fn targets(r: &Rig, tab: &str) -> Vec<(u64, Target)> {
    let screen = Rect::from_min_size(Pos2::ZERO, SIZE);
    let mut v = vec![];
    for (id, n) in &r.nodes {
        let Some(b) = n.bounds().filter(|_| clickable(n.role())) else { continue };
        let rect = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
        if !rect.is_positive() || !screen.contains(rect.center()) {
            continue;
        }
        // a list without a name of its own goes by what it shows
        let label = n.label().filter(|s| !s.trim().is_empty()).or(n.value()).unwrap_or("").to_string();
        v.push((*id, Target { tab: tab.into(), role: n.role(), label, rect }));
    }
    v
}

/// Clicks one control; `None` when something covers it.
fn press_control(want: &Target, st: St) -> Option<Row> {
    let mut row = Row { state: st.name(), what: want.name(), ..Default::default() };
    let disk = (st == St::ReadOnly).then(file_now);
    let mut r = rig_on(st, &want.tab);
    // the nearest of that name: a menu orders its rows by use
    let far = |t: &Target| t.rect.center().distance(want.rect.center());
    let like = targets(&r, &want.tab).into_iter().filter(|(_, t)| t.role == want.role && t.label == want.label);
    let Some((id, found)) = like.min_by(|a, b| far(&a.1).total_cmp(&far(&b.1))) else {
        row.faults.push("the control is not there on a second look".into());
        return Some(row);
    };
    let node = r.nodes.iter().find(|(k, _)| *k == id).map(|(_, n)| n.clone())?;
    let base = r.a.ed.model.check_integrity().unwrap_or_default();
    let quiet = r.labels();
    let at = found.rect.center();
    r.frame(0.05, vec![Event::PointerMoved(at)]);
    r.frame(0.05, vec![]);
    let under = r.ctx.interaction_snapshot(|s| s.contains_pointer.iter().any(|w| w.value() == id));
    if !under {
        return None;
    }
    if want.label.trim().is_empty() {
        row.faults.push("a control without a name".into());
    }
    if want.role == Role::ComboBox && node.value() == Some(&*want.label) {
        row.faults.push("a list named by its value alone".into());
    }
    if node.is_disabled() {
        for _ in 0..4 {
            r.frame(0.5, vec![]);
        }
        let tip: Vec<String> = r.labels().difference(&quiet).filter(|s| **s != want.label).cloned().collect();
        let why = node.description().map(String::from).unwrap_or_else(|| tip.join(" "));
        if !why.trim().contains(' ') {
            row.faults.push(format!("off without a reason: {why:?}"));
        }
        row.off = format!("off: {why}");
        return Some(row);
    }
    r.frame(0.05, vec![Event::PointerGone]);
    r.rest();
    // where it stands now: the panel may have settled since
    let at = targets(&r, &want.tab).into_iter().find(|(k, _)| *k == id).map_or(at, |(_, t)| t.rect.center());
    let was = r.look();
    r.sent = false;
    r.click(at, PointerButton::Primary);
    // the shown tab, the picked radio: a second press has nothing to do
    let on = node.is_selected() == Some(true)
        || (want.role != Role::CheckBox && node.toggled() == Some(egui::accesskit::Toggled::True));
    let mut found = Row::default();
    judge(&mut r, &was, st, &want.label, &base, &mut found);
    if on {
        found.faults.retain(|f| f != "nothing to see");
        row.off = "already on".into();
    }
    row.faults.extend(found.faults);
    (row.seen, row.esc, row.undo) = (found.seen, found.esc, found.undo);
    if disk.is_some_and(|d| d != file_now()) {
        row.faults.push("the read-only file changed on the disk".into());
    }
    Some(row)
}

// ---------------------------------------------------------------- the matrix

/// Runs `jobs` side by side, prints their lines and fails with the faults.
fn matrix<T: Clone + Send + 'static>(st: St, jobs: Vec<(String, T)>, press: fn(&T, St) -> Option<Row>) {
    let (mut out, mut bad, mut covered) = (String::new(), vec![], 0);
    for chunk in jobs.chunks(PAR) {
        let runs: Vec<_> = chunk
            .iter()
            .map(|(name, j)| {
                let j = j.clone();
                (name, on_thread(format!("{}:{name}", st.name()), move || press(&j, st)))
            })
            .collect();
        for (name, h) in runs {
            let row = match h.join() {
                Ok(Some(row)) => row,
                Ok(None) => {
                    covered += 1;
                    continue;
                }
                Err(p) => Row {
                    state: st.name(),
                    what: name.clone(),
                    faults: vec![format!("panicked: {}", panic_text(&*p))],
                    ..Default::default()
                },
            };
            if !row.faults.is_empty() {
                bad.push(format!("{} [{}]: {}", row.state, row.what, row.faults.join("; ")));
            }
            out += &row.line();
        }
    }
    use std::io::Write;
    // straight to the stream: the harness keeps only the output of failed tests
    let _ = std::io::stderr().lock().write_all(out.as_bytes());
    eprintln!("{}: {} pressed, {covered} covered by something", st.name(), jobs.len() - covered);
    assert!(covered < jobs.len(), "nothing was pressed");
    assert!(bad.is_empty(), "{} faults of {} presses:\n{}", bad.len(), jobs.len(), bad.join("\n"));
}

fn commands(st: St) {
    isolate();
    let jobs = swept().into_iter().map(|id| (id.clone(), id)).collect();
    matrix(st, jobs, |id: &String, st| Some(press_command(id, st)));
}

/// Every control on the screen, on each ribbon tab of `tabs` (the frame around it only once).
fn controls(st: St, tabs: &'static [&'static str]) {
    isolate();
    let seen = on_thread(format!("look:{}", st.name()), move || {
        let mut all: Vec<Target> = vec![];
        for tab in tabs {
            for (_, t) in targets(&rig_on(st, tab), tab) {
                let known = |o: &Target| o.role == t.role && o.label == t.label && o.rect.center().distance(t.rect.center()) < 2.0;
                if !all.iter().any(known) {
                    all.push(t);
                }
            }
        }
        all
    });
    let jobs = seen.join().unwrap().into_iter().map(|t| (t.name(), t)).collect();
    matrix(st, jobs, press_control);
}

/// Windows left alone keep their size: a body a few points larger than its window widened it
/// with every frame.
#[test]
fn a_window_left_alone_comes_to_rest() {
    isolate();
    let ids = ["app.help", "help.whats_new", "help.licenses"];
    let jobs = ids.map(|id| (id.to_string(), id.to_string())).to_vec();
    matrix(St::Project, jobs, |id: &String, st| Some(press_command(id, st)));
}

/// Windows with a footer keep their size from their second frame on, in three densities: one that
/// grows fast is at its limit before `judge` looks.
fn keeps_its_size(density: &'static str) {
    isolate();
    let jobs = swept().into_iter().map(|id| (format!("{id} ({density})"), (id, density))).collect();
    matrix(St::Project, jobs, |(id, density): &(String, &'static str), st| {
        let mut r = Rig::at(st);
        r.a.prefs.density = (*density).into();
        r.rest();
        let was = r.windows.clone();
        r.a.run(id);
        r.frame(0.05, vec![]);
        r.frame(0.05, vec![]);
        let opened = r.windows.iter().any(|w| !was.contains(w));
        if !opened || !ddc_app::ui_kit::footer_drawn(&r.ctx) {
            return None;
        }
        let what = format!("{id} ({density})");
        Some(Row { state: st.name(), what, seen: vec!["a window with a footer".into()], faults: r.grown(), ..Default::default() })
    });
}

#[test]
fn windows_with_a_footer_keep_their_size_in_compact() {
    keeps_its_size("compact");
}

#[test]
fn windows_with_a_footer_keep_their_size_in_normal() {
    keeps_its_size("normal");
}

#[test]
fn windows_with_a_footer_keep_their_size_in_touch() {
    keeps_its_size("touch");
}

macro_rules! presses {
    ($run:ident: $($name:ident $st:expr $(, $tabs:expr)?;)*) => { $(#[test] fn $name() { $run($st $(, $tabs)?); })* };
}

presses! { commands:
    every_command_on_an_empty_plan St::Empty;
    every_command_on_a_plan St::Project;
    every_command_on_the_sample_house St::Sample;
    every_command_on_one_wall St::One("wall");
    every_command_on_one_opening St::One("opening");
    every_command_on_one_curtain_wall St::One("curtain_wall");
    every_command_on_one_floor St::One("slab");
    every_command_on_one_roof St::One("roof");
    every_command_on_one_ceiling St::One("ceiling");
    every_command_on_one_column St::One("col");
    every_command_on_one_beam St::One("beam");
    every_command_on_one_stair St::One("stair");
    every_command_on_one_railing St::One("railing");
    every_command_on_one_room St::One("room");
    every_command_on_one_pipe_run St::One("mep_run");
    every_command_on_one_component St::One("comp");
    every_command_on_one_mass St::One("mass");
    every_command_on_one_grid St::One("grid");
    every_command_on_many St::Many;
    every_command_on_the_3d_view St::D3;
    every_command_on_a_section St::Section;
    every_command_on_a_sheet St::Sheet;
    every_command_on_a_schedule St::Schedule;
    every_command_on_a_wall_half_drawn St::HalfWay;
    every_command_on_a_read_only_file St::ReadOnly;
}

const TABS: &[&str] = &ddc_ui::commands::TAB_ORDER;
const AS_IT_CAME: &[&str] = &[""];

presses! { controls:
    every_button_on_the_start_screen St::Start, AS_IT_CAME;
    every_button_on_an_empty_plan St::Empty, AS_IT_CAME;
    every_button_on_each_ribbon_tab St::Project, TABS;
    every_button_on_one_wall St::One("wall"), AS_IT_CAME;
    every_button_on_one_room St::One("room"), AS_IT_CAME;
    every_button_on_one_component St::One("comp"), AS_IT_CAME;
    every_button_on_many St::Many, AS_IT_CAME;
    every_button_on_the_3d_view St::D3, AS_IT_CAME;
    every_button_on_a_section St::Section, AS_IT_CAME;
    every_button_on_a_sheet St::Sheet, AS_IT_CAME;
    every_button_on_a_schedule St::Schedule, AS_IT_CAME;
    every_button_on_a_wall_half_drawn St::HalfWay, AS_IT_CAME;
    every_button_on_a_read_only_file St::ReadOnly, AS_IT_CAME;
    every_button_on_the_right_click_menu St::Menu, AS_IT_CAME;
    every_button_on_the_palette St::Palette, AS_IT_CAME;
}

/// A tool that waits asks for no frames, yet what moves by itself goes on without the mouse:
/// the camera flies to its end and the turning model keeps turning.
#[test]
fn a_waiting_tool_does_not_hold_what_moves_by_itself() {
    isolate();
    let h = on_thread("press.moves".into(), || {
        for tool in ["e3d.wall", "e3d.measure", "edit.paste"] {
            let mut r = Rig::at(St::D3);
            if tool == "edit.paste" {
                let wall = ec::ids(&r.a.ed.model, "wall")[0];
                r.a.ed.selection = vec![sel_of("wall", wall)];
                assert!(r.a.run("edit.copy"));
            }
            assert!(r.a.run(tool));
            assert!(r.idle(), "{tool} waits without asking for frames");
            let mut to = r.a.view.camera.pose();
            to.yaw += 1.0;
            let cam = r.a.view.camera.clone();
            r.a.view.nav.go(&cam, to);
            let mut frames = 0;
            r.frame(0.05, vec![]);
            while r.a.view.nav.anim.is_some() && frames < 200 {
                assert!(r.next.as_secs_f64() < 0.1, "{tool}: the flight stops half way, next frame in {:?}", r.next);
                r.frame(0.05, vec![]);
                frames += 1;
            }
            assert!(r.a.view.nav.anim.is_none(), "{tool}: the camera arrives");
            assert!((r.a.view.camera.yaw - cam.yaw).abs() > 0.5, "{tool}: and has turned");
            assert!(r.a.run("view.orbit_auto"));
            for _ in 0..5 {
                let was = r.a.view.camera.yaw;
                r.frame(0.05, vec![]);
                assert!(r.a.view.camera.yaw != was && r.next.as_secs_f64() < 0.1, "{tool}: the model keeps turning");
            }
        }
    });
    h.join().unwrap();
}

/// A tool of the plan started behind another view brings the plan forward; a view opened over a
/// running tool stays, and one Esc ends the tool there.
#[test]
fn a_tool_behind_a_view_comes_forward_and_esc_reaches_it() {
    isolate();
    let h = on_thread("press.behind".into(), || {
        for (st, tool) in [
            (St::Section, "mod.align"),
            (St::Section, "ann.dim"),
            (St::Section, "ann.dim_chain"),
            (St::Sheet, "mod.move"),
            (St::Sheet, "ann.measure_gap"),
            (St::D3, "ann.tag"),
            (St::D3, "mod.match_type"),
            (St::D3, "ann.dim"),
            (St::D3, "ann.dim_chain"),
            (St::D3, "ann.text"),
            (St::D3, "ann.leader"),
            (St::D3, "ann.region"),
            (St::D3, "ann.spot_elev"),
        ] {
            let mut r = Rig::at(st);
            assert!(r.a.run(tool));
            r.rest();
            let what = format!("{tool} in {}", st.name());
            assert_eq!(r.a.active_command(), Some(tool), "{what}");
            let covered = r.a.view3d || r.a.section.is_some() || ddc_app::sheet_view::active().is_some();
            assert!(!covered, "{what}: the plan is on screen");
            r.esc();
            assert_eq!(r.a.active_command(), None, "{what}: Esc ends it");
        }
        // the section measures by itself, 3D moves by itself: neither leaves
        let mut r = Rig::at(St::Section);
        assert!(r.a.run("ann.measure_gap"));
        r.rest();
        assert!(r.a.section.is_some(), "the section measures");
        for tool in ["ann.text", "ann.leader", "ann.detail_line", "ann.region", "ann.spot_elev"] {
            let mut r = Rig::at(St::Section);
            assert!(r.a.run(tool));
            r.rest();
            assert_eq!((r.a.section.is_some(), r.a.active_command()), (true, Some(tool)), "the section takes {tool}");
            r.esc();
            assert_eq!((r.a.section.is_some(), r.a.active_command()), (true, None), "Esc ends {tool}, the section stays");
        }
        let mut r = Rig::at(St::D3);
        assert!(r.a.run("mod.move"));
        r.rest();
        assert!(r.a.view3d, "3D moves");
        let mut r = Rig::at(St::HalfWay);
        assert!(r.a.run("view.section_here"));
        r.rest();
        assert_eq!((r.a.section.is_some(), r.a.active_command()), (true, Some("arch.wall")), "a look at the section keeps the wall");
        r.esc();
        assert_eq!((r.a.section.is_some(), r.a.active_command()), (true, None), "Esc ends the wall, the section stays");
    });
    h.join().unwrap();
}

/// Two programs' copies in one process: a later copy in one does not leave the other waiting.
#[test]
fn a_copy_comes_to_rest_whoever_copies_next() {
    isolate();
    let both = std::sync::Arc::new(std::sync::Barrier::new(2));
    let run = |name: &str| {
        let both = both.clone();
        on_thread(name.into(), move || {
            let mut r = Rig::at(St::Project);
            let wall = ec::ids(&r.a.ed.model, "wall")[0];
            r.a.ed.selection = vec![sel_of("wall", wall)];
            both.wait();
            assert!(r.a.run("edit.copy"));
            both.wait();
            assert!(r.idle(), "the copy is done and asks for no more frames");
        })
    };
    let (a, b) = (run("press.copy.a"), run("press.copy.b"));
    a.join().unwrap();
    b.join().unwrap();
}

/// Presses with nothing left to do say so: no message to list, a view that fits already.
#[test]
fn a_press_with_nothing_to_do_says_so() {
    isolate();
    let h = on_thread("press.nothing".into(), || {
        let mut r = Rig::at(St::Project);
        r.a.sh.toasts.history.clear();
        assert!(r.a.run("app.messages"));
        assert_eq!(r.a.ed.status, Some(r.a.sh.cat.t("messages.desc")));
        let mut r = Rig::at(St::Section);
        r.a.ed.status = None;
        assert!(r.a.run("view.zoom_fit"));
        r.rest();
        assert_eq!(r.a.ed.status, Some(r.a.sh.cat.t("off_why.done")), "the section fits already");
    });
    h.join().unwrap();
}

/// The bar of a tool in a layout without a ribbon row takes its width at once.
#[test]
fn the_floating_tool_bar_does_not_creep() {
    isolate();
    let h = on_thread("press.bar".into(), || {
        for set in ["ui.layout.set.2", "ui.layout.set.4"] {
            let mut r = Rig::at(St::HalfWay);
            assert!(r.a.run(set));
            assert!(r.rest(), "{set}: {}", r.moving);
        }
    });
    h.join().unwrap();
}

/// The matrix sees a press that does nothing and a tool that Esc does not end.
#[test]
fn the_press_matrix_catches_a_dead_command() {
    isolate();
    let h = on_thread("press.self".into(), || {
        let mut r = Rig::at(St::Project);
        let base = r.a.ed.model.check_integrity().unwrap_or_default();
        let was = r.look();
        r.sent = false;
        let mut mute = Row::default();
        judge(&mut r, &was, St::Project, "mute", &base, &mut mute);
        // the lesson card is known to stay; under another name nothing excuses it
        let was = r.look();
        let mut stuck = Row::default();
        assert!(r.a.run("help.tutorial"));
        judge(&mut r, &was, St::Project, "stuck", &base, &mut stuck);
        (mute.faults, stuck.faults)
    });
    let (mute, stuck) = h.join().unwrap();
    assert_eq!(mute, ["nothing to see"]);
    assert_eq!(stuck, ["4 Esc leave [\"First steps\"] open"]);
}
