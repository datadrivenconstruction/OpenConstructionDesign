// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Coordination checks" window: stored tests over the project and its links, a run on a worker
//! with phase, count, time and Cancel, groups with a status filter, next and previous, and each
//! clash shown in a section box.

use crate::off_why::Why as _;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use web_time::Instant;

use ddc_model::coord::{coord_groups, CoordClash, CoordGroup, CoordStatus, CoordTest, GroupBy, HOST};
use ddc_model::Model;
use ddc_render::glam::Vec3;
use ddc_render::{Aabb, SceneMesh};
use ddc_ui::widgets;

use super::{apply, federation, find, installed_module, Cmd, Federation, Reads};
use crate::shell::clash_win::{box_mesh, MARK};
use crate::shell::EditorApp;
use crate::ui_kit as kit;

#[derive(Default)]
struct Progress {
    /// Source being read; empty while pairs are checked.
    reading: String,
    done: usize,
    total: usize,
}

struct Job {
    test: String,
    rx: Receiver<Result<(Federation, Vec<ddc_model::coord::CoordHit>), String>>,
    stop: Arc<AtomicBool>,
    at: Arc<Mutex<Progress>>,
    since: Instant,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Win {
    pub open: bool,
    /// Name of the shown test.
    test: String,
    /// Rules of a test not saved yet, or being changed.
    draft: Option<CoordTest>,
    tolerance_mm: f64,
    clearance_mm: f64,
    filter: Option<CoordStatus>,
    by: Option<GroupBy>,
    all: Vec<CoordClash>,
    groups: Vec<CoordGroup>,
    /// Model revision `all` was read at.
    rev: Option<u64>,
    sel: Option<usize>,
    /// Keys of the groups opened or closed against the default (the first is open).
    toggled: HashSet<String>,
    who: String,
    why: String,
    job: Option<Job>,
    /// Elements of the last run, for showing a clash.
    fed: Option<Federation>,
    index: HashMap<String, usize>,
    /// Sources the last run could not read.
    failed: String,
    msg: String,
    /// The section box the view had before the first clash was shown.
    shown: Option<Option<Aabb>>,
}

fn status_key(s: CoordStatus) -> &'static str {
    match s {
        CoordStatus::New => "clash.status.new",
        CoordStatus::Open => "clash.status.active",
        CoordStatus::Fixed => "clash.status.resolved",
        CoordStatus::Accepted => "clash.status.approved",
        CoordStatus::Check => "links.coord.to_check",
    }
}

fn regroup(w: &mut Win) {
    let shown: Vec<CoordClash> = w
        .all
        .iter()
        .map(|c| {
            let mut c = c.clone();
            let keep = match w.filter {
                Some(f) => c.status == f,
                None => c.live(),
            };
            // grouping takes live clashes only, and keeps their places in the list
            c.status = if keep { CoordStatus::Open } else { CoordStatus::Fixed };
            c
        })
        .collect();
    w.groups = coord_groups(&shown, w.by.unwrap_or(GroupBy::Element));
    if w.sel.is_some_and(|s| !w.groups.iter().any(|g| g.items.contains(&s))) {
        w.sel = None;
    }
}

/// The clash before or after the selected one, in the order the groups list them.
fn step(groups: &[CoordGroup], sel: Option<usize>, forward: bool) -> Option<usize> {
    let order: Vec<usize> = groups.iter().flat_map(|g| g.items.iter().copied()).collect();
    let at = sel.and_then(|s| order.iter().position(|&i| i == s));
    let next = match at {
        None => 0,
        Some(p) if forward => (p + 1) % order.len().max(1),
        Some(p) => (p + order.len() - 1) % order.len(),
    };
    order.get(next).copied()
}

fn start(a: &EditorApp, w: &mut Win, test: CoordTest, cache: Option<std::path::PathBuf>) {
    let bytes = match a.ed.model.to_bytes() {
        Ok(b) => b,
        Err(e) => {
            w.msg = e.to_string();
            return;
        }
    };
    let levels: Vec<(String, f64)> = a
        .ed
        .model
        .level_list()
        .unwrap_or_default()
        .into_iter()
        .map(|(_, name, z)| (name, z))
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let at = Arc::new(Mutex::new(Progress::default()));
    let (halt, seen, name) = (stop.clone(), at.clone(), test.name.clone());
    let work = move || {
        let run = || -> Result<_, String> {
            let host = Model::from_bytes(&bytes).map_err(|e| e.to_string())?;
            let stopped = || halt.load(Ordering::Relaxed);
            let mut said = |label: &str| {
                seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).reading = label.to_string();
            };
            let fed = federation(
                &host,
                &levels,
                &mut Reads { wanted: &|_, _| true, module: &installed_module, cache, step: &mut said, stop: &stopped },
            )?;
            let hits = find(&host, &fed, &test, None, &|done, total| {
                *seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Progress { reading: String::new(), done, total };
                !stopped()
            })
            .map_err(|e| e.to_string())?;
            Ok((fed, hits))
        };
        let _ = tx.send(run());
    };
    match std::thread::Builder::new().spawn(work) {
        Ok(_) => {
            w.msg.clear();
            w.job = Some(Job { test: name, rx, stop, at, since: Instant::now() });
        }
        Err(e) => w.msg = e.to_string(),
    }
}

fn poll(a: &mut EditorApp, w: &mut Win) {
    let Some(job) = &w.job else { return };
    let done = match job.rx.try_recv() {
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("the check stopped".to_string()),
        Ok(r) => r,
    };
    let test = job.test.clone();
    let cancelled = job.stop.load(Ordering::Relaxed);
    w.job = None;
    match done {
        _ if cancelled => {}
        Err(e) => w.msg = e,
        Ok((fed, hits)) => {
            let failed: Vec<String> = fed.failed.iter().map(|(l, why)| format!("{l} ({why})")).collect();
            w.failed = failed.join(", ");
            w.index = fed.elems.iter().enumerate().map(|(i, e)| (format!("{}/{}", e.source, e.id), i)).collect();
            if let Err(e) = apply(&mut a.ed, Cmd::Store { test, hits, loaded: fed.loaded.clone() }) {
                w.msg = e;
            }
            w.fed = Some(fed);
            w.rev = None;
        }
    }
}

/// Takes the marks and the section box off the view.
fn unshow(a: &mut EditorApp, w: &mut Win) {
    if let Some(before) = w.shown.take() {
        a.view.section_box = before;
        a.clash.marks.clear();
        a.clash.dirty3d = true;
        a.plan.clash_marks.clear();
    }
}

/// Both elements in two colours, the view cut to a box around the clash.
fn show(a: &mut EditorApp, w: &mut Win, i: usize) {
    w.sel = Some(i);
    let Some(c) = w.all.get(i).cloned() else { return };
    w.who = c.by.clone();
    w.why = c.why.clone();
    if w.shown.is_none() {
        w.shown = Some(a.view.section_box);
    }
    let z0 = a.ed.elevation;
    let at = |p: [f64; 3], pad: f64| Vec3::new((p[0] + pad) as f32, (p[1] + pad) as f32, (p[2] - z0 + pad) as f32);
    let cut = Aabb { min: at(c.lo, -0.75), max: at(c.hi, 0.75) };
    let mut marks = vec![];
    if let Some(fed) = &w.fed {
        // only the first is in the highlighted range, so the two differ in colour
        for (element, key) in [(MARK, c.a.key()), (MARK + 3, c.b.key())] {
            if let Some(e) = w.index.get(&key).and_then(|&i| fed.elems.get(i)) {
                marks.push(SceneMesh {
                    element,
                    tag: 4,
                    positions: e.body.pos.iter().map(|q| [q[0] as f32, q[1] as f32, (q[2] - z0) as f32]).collect(),
                    triangles: e.body.tri.clone(),
                });
            }
        }
    }
    let e = 0.02;
    let (lo, hi) = (at(c.lo, -e), at(c.hi, e));
    marks.push(box_mesh(MARK + 2, 5, lo.to_array(), hi.to_array()));
    a.clash.marks = marks;
    a.clash.dirty3d = true;
    a.clash.fit = Some(cut);
    a.view.section_box = Some(cut);
    let centre = [(c.lo[0] + c.hi[0]) / 2.0, (c.lo[1] + c.hi[1]) / 2.0];
    a.plan.center = ddc_geom::v2(centre[0], centre[1]);
    a.plan.clash_marks =
        vec![(ddc_geom::v2(c.lo[0] - e, c.lo[1] - e), ddc_geom::v2(c.hi[0] + e, c.hi[1] + e), 2)];
}

fn mm_field(ui: &mut egui::Ui, label: &str, v: &mut f64) {
    ui.horizontal(|ui| {
        let l = ui.label(label);
        ui.add(egui::DragValue::new(v).range(0.0..=5000.0).speed(1.0)).labelled_by(l.id);
    });
}

/// Source keys of the project and its links, with the name shown for each.
fn sources(a: &EditorApp) -> Vec<(String, String)> {
    let mut out = vec![(HOST.to_string(), a.sh.cat.t("links.coord.this_project"))];
    let links = a.ed.model.links().unwrap_or_default();
    out.extend(links.iter().map(|l| (ddc_model::coord::coord_link_key(l), l.name.clone())));
    out
}

fn rules_editor(ui: &mut egui::Ui, a: &EditorApp, w: &mut Win, cmds: &mut Vec<Cmd>) {
    let t = |k: &str| a.sh.cat.t(k);
    let Some(d) = &mut w.draft else { return };
    ui.group(|ui| {
        ui.horizontal(|ui| {
            let l = ui.label(t("links.coord.name"));
            ui.text_edit_singleline(&mut d.name).labelled_by(l.id);
        });
        let all = sources(a);
        for (label, set) in [("clash.set_a", &mut d.a), ("clash.set_b", &mut d.b)] {
            ui.horizontal_wrapped(|ui| {
                ui.strong(t(label));
                for (key, name) in &all {
                    let mut on = set.sources.is_empty() || set.sources.contains(key);
                    if ui.checkbox(&mut on, name).changed() {
                        if set.sources.is_empty() {
                            set.sources = all.iter().map(|s| s.0.clone()).collect();
                        }
                        set.sources.retain(|s| s != key);
                        if on {
                            set.sources.push(key.clone());
                        }
                    }
                }
            });
        }
        mm_field(ui, &t("clash.tolerance"), &mut w.tolerance_mm);
        mm_field(ui, &format!("{}, mm", t("clash.clearance")), &mut w.clearance_mm);
        ui.checkbox(&mut d.rules.within_source, t("links.coord.within"));
        let ok = !d.name.trim().is_empty();
        if crate::off_why::gate(ui, ok, "name", |ui| kit::secondary_button(ui, t("clash.save"))).inner.clicked() {
            let mut test = d.clone();
            test.name = test.name.trim().to_string();
            test.rules.tolerance = w.tolerance_mm / 1000.0;
            test.rules.clearance = w.clearance_mm / 1000.0;
            cmds.push(Cmd::SaveTest(test));
        }
    });
}

fn edit(w: &mut Win, test: CoordTest) {
    w.tolerance_mm = test.rules.tolerance * 1000.0;
    w.clearance_mm = test.rules.clearance * 1000.0;
    w.draft = Some(test);
}

/// The parts that say something, joined by dots.
fn dotted(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" \u{b7} ")
}

/// Source, kind, type and number of one side.
fn element_text(a: &EditorApp, fed: Option<&Federation>, r: &ddc_model::coord::CoordRef) -> String {
    let source = match r.source.as_str() {
        HOST => a.sh.cat.t("links.coord.this_project"),
        s => fed.map_or(s, |f| f.label(s)).to_string(),
    };
    let kind = match r.kind.as_str() {
        k if ddc_model::CLASH_CATS.contains(&k) => a.sh.cat.t(&format!("clash.cat.{k}")),
        k => a.sh.cat.t(&super::super::bodies::label_key(k)),
    };
    format!("{source}: {}", dotted(&[&kind, &r.name]))
}

/// The measured gap of a clearance clash, else the size of the overlap.
fn size_text(a: &EditorApp, c: &CoordClash) -> String {
    let u = crate::units::active_units();
    let len = |m: f64| crate::units::format_length(m, u);
    if c.gap > 0.0 {
        return format!("{}: {}", a.sh.cat.t("clash.clearance"), len(c.gap));
    }
    [0, 1, 2].map(|k| len(c.hi[k] - c.lo[k])).join(" \u{d7} ")
}

/// What one clash row says.
fn row_text(a: &EditorApp, fed: Option<&Federation>, c: &CoordClash) -> String {
    let pair = format!("{}  \u{2194}  {}", element_text(a, fed, &c.a), element_text(a, fed, &c.b));
    let level = if c.a.level.is_empty() { &c.b.level } else { &c.a.level };
    dotted(&[&pair, level, &size_text(a, c), &a.sh.cat.t(status_key(c.status))])
}

/// What a group is about: the element its clashes share, else the first clash.
fn group_text(a: &EditorApp, fed: Option<&Federation>, all: &[CoordClash], g: &CoordGroup) -> String {
    let count = g.items.len().to_string();
    let shared = g.key.strip_prefix("element:").and_then(|key| {
        let c = all.get(*g.items.first()?)?;
        [&c.a, &c.b].into_iter().find(|r| r.key() == key)
    });
    let what = match shared {
        Some(r) => dotted(&[&element_text(a, fed, r), &r.level]),
        None => g.items.first().and_then(|&i| all.get(i)).map_or_else(String::new, |c| row_text(a, fed, c)),
    };
    dotted(&[&count, &what])
}

/// A fold triangle that points along the reading direction when closed.
fn fold(ui: &mut egui::Ui, open: bool, rtl: bool) -> bool {
    let side = ui.spacing().interact_size.y;
    let (rect, r) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
    let (c, d) = (rect.center(), side * 0.2);
    let ahead = if rtl { -d } else { d };
    let points = match open {
        true => vec![c + egui::vec2(-d, -d / 2.0), c + egui::vec2(d, -d / 2.0), c + egui::vec2(0.0, d)],
        false => vec![c + egui::vec2(-ahead / 2.0, -d), c + egui::vec2(ahead, 0.0), c + egui::vec2(-ahead / 2.0, d)],
    };
    let color = ui.style().interact(&r).fg_stroke.color;
    ui.painter().add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
    r.clicked()
}

/// Who and why, their labels in one column and the fields over the rest of the width.
fn who_why(ui: &mut egui::Ui, labels: [String; 2], values: [&mut String; 2]) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap(l.clone(), font.clone(), egui::Color32::WHITE).size().x)
        .fold(0.0, f32::max)
        .ceil();
    for (label, value) in labels.into_iter().zip(values) {
        ui.horizontal(|ui| {
            let size = egui::vec2(width, ui.spacing().interact_size.y);
            let l = ui
                .allocate_ui_with_layout(size, *ui.layout(), |ui| {
                    ui.set_min_width(width);
                    ui.label(label)
                })
                .inner;
            let rest = ui.available_width();
            ui.add(egui::TextEdit::singleline(value).desired_width(rest)).labelled_by(l.id);
        });
    }
}

fn body(ui: &mut egui::Ui, a: &EditorApp, w: &mut Win, tests: &[CoordTest], cmds: &mut Vec<Cmd>) -> Ask {
    let t = |k: &str| a.sh.cat.t(k);
    let th = ddc_ui::theme::of(ui.ctx());
    let mut ask = Ask::default();
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("coord.test").selected_text(w.test.clone()).show_ui(ui, |ui| {
            for test in tests {
                if ui.selectable_label(w.test == test.name, &test.name).clicked() {
                    w.test = test.name.clone();
                    w.draft = None;
                    w.sel = None;
                    w.rev = None;
                }
            }
        });
        let saved = tests.iter().find(|x| x.name == w.test);
        if kit::secondary_button(ui, t("links.coord.new")).clicked() {
            let mut test = CoordTest { name: format!("{} {}", t("links.coord.new"), tests.len() + 1), ..CoordTest::default() };
            test.rules.tolerance = 0.001;
            edit(w, test);
        }
        if let Some(test) = saved {
            if kit::secondary_button(ui, t("clash.mode")).clicked() {
                match w.draft {
                    Some(_) => w.draft = None,
                    None => edit(w, test.clone()),
                }
            }
            if w.job.is_none() {
                let run = t("clash.run");
                if widgets::Button::primary(&run).show(ui, &th).clicked() {
                    ask.run = Some(test.clone());
                }
                if kit::danger_button(ui, t("links.coord.delete"), true).clicked() {
                    cmds.push(Cmd::DeleteTest(test.name.clone()));
                }
            }
        }
    });
    rules_editor(ui, a, w, cmds);
    if let Some(job) = &w.job {
        let p = job.at.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (phase, fraction) = if p.total == 0 {
            (a.sh.cat.tf("links.coord.reading", &[("name", &p.reading)]), None)
        } else {
            (format!("{} {} / {}", t("clash.running"), p.done, p.total), Some(p.done as f32 / p.total as f32))
        };
        let label = format!("{phase} \u{b7} {} s", job.since.elapsed().as_secs());
        widgets::progress(ui, &th, fraction, &label);
        if kit::secondary_button(ui, t("clash.cancel")).clicked() {
            job.stop.store(true, Ordering::Relaxed);
        }
    }
    if !w.msg.is_empty() {
        kit::error_note(ui, &w.msg);
    }
    if !w.failed.is_empty() {
        kit::error_note(ui, &a.sh.cat.tf("links.coord.not_read", &[("list", &w.failed)]));
    }
    if tests.is_empty() {
        return ask;
    }
    ui.separator();
    let before = (w.filter, w.by);
    ui.horizontal_wrapped(|ui| {
        let live = w.all.iter().filter(|c| c.live()).count();
        ui.selectable_value(&mut w.filter, None, format!("{} {live}", t("clash.filter_all")));
        for s in [CoordStatus::New, CoordStatus::Open, CoordStatus::Accepted, CoordStatus::Fixed, CoordStatus::Check] {
            let n = w.all.iter().filter(|c| c.status == s).count();
            ui.selectable_value(&mut w.filter, Some(s), format!("{} {n}", t(status_key(s))));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(t("links.coord.group_by"));
        let mut by = w.by.unwrap_or(GroupBy::Element);
        for (v, key) in
            [(GroupBy::Element, "links.coord.element"), (GroupBy::Level, "clash.level"), (GroupBy::System, "links.coord.system")]
        {
            ui.selectable_value(&mut by, v, t(key));
        }
        w.by = Some(by);
    });
    if before != (w.filter, w.by) {
        regroup(w);
    }
    if w.groups.is_empty() {
        ui.weak(t("clash.none_found"));
        return ask;
    }
    let typing = ui.ctx().wants_keyboard_input();
    let (up, down) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown)));
    ui.horizontal(|ui| {
        if kit::secondary_button(ui, t("links.coord.prev")).clicked() || up && !typing {
            ask.show = step(&w.groups, w.sel, false);
        }
        if kit::secondary_button(ui, t("links.coord.next")).clicked() || down && !typing {
            ask.show = step(&w.groups, w.sel, true);
        }
        let order: Vec<usize> = w.groups.iter().flat_map(|g| g.items.iter().copied()).collect();
        let at = w.sel.and_then(|s| order.iter().position(|&i| i == s)).map_or(0, |p| p + 1);
        ui.weak(format!("{at} / {}", order.len()));
    });
    let rtl = a.sh.cat.lang.is_rtl();
    egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
        for (n, g) in w.groups.iter().enumerate() {
            let holds = w.sel.is_some_and(|s| g.items.contains(&s));
            let open = holds || (n == 0) != w.toggled.contains(&g.key);
            let mut flip = false;
            ui.horizontal(|ui| {
                flip = fold(ui, open, rtl);
                let head = group_text(a, w.fed.as_ref(), &w.all, g);
                flip |= ui.add(egui::Label::new(head).sense(egui::Sense::click()).wrap()).clicked();
            });
            // the group of the selection stays open
            if flip && !holds && !w.toggled.remove(&g.key) {
                w.toggled.insert(g.key.clone());
            }
            if open {
                for &i in &g.items {
                    ui.horizontal(|ui| {
                        ui.add_space(ui.spacing().indent);
                        let text = row_text(a, w.fed.as_ref(), &w.all[i]);
                        if ui.add(egui::Button::selectable(w.sel == Some(i), text).wrap()).clicked() {
                            ask.show = Some(i);
                        }
                    });
                }
            }
        }
    });
    if let Some(c) = w.sel.and_then(|i| w.all.get(i)) {
        ui.separator();
        if c.status == CoordStatus::Accepted {
            let who = format!("{}: {}", t("links.coord.who"), c.by);
            ui.label(dotted(&[&who, &format!("{}: {}", t("links.coord.why"), c.why)]));
        } else {
            who_why(ui, [t("links.coord.who"), t("links.coord.why")], [&mut w.who, &mut w.why]);
        }
        let accepted = c.status == CoordStatus::Accepted;
        let ok = accepted || !w.who.trim().is_empty() && !w.why.trim().is_empty();
        let label = t(if accepted { "links.coord.reopen" } else { "links.coord.accept" });
        if !ok {
            ui.weak(t("links.coord.need_who"));
        }
        let r = ui.add_enabled_ui(ok, |ui| kit::secondary_button(ui, label)).inner;
        if r.why_hover(t("links.coord.need_who")).clicked() {
            cmds.push(Cmd::Status {
                test: w.test.clone(),
                pairs: vec![(c.a.key(), c.b.key())],
                accept: !accepted,
                by: w.who.clone(),
                why: w.why.clone(),
            });
        }
    }
    ask
}

#[derive(Default)]
struct Ask {
    run: Option<CoordTest>,
    show: Option<usize>,
}

pub fn frame(a: &mut EditorApp, w: &mut Win, cache: Option<std::path::PathBuf>, ctx: &egui::Context) {
    poll(a, w);
    if !w.open {
        unshow(a, w);
        return;
    }
    let tests = a.ed.model.coord_tests().unwrap_or_default();
    if !tests.iter().any(|x| x.name == w.test) {
        w.test = tests.first().map_or_else(String::new, |x| x.name.clone());
        w.rev = None;
    }
    if w.rev != Some(a.ed.revision) {
        w.rev = Some(a.ed.revision);
        w.all = a.ed.model.coord_clashes(&w.test).unwrap_or_default();
        regroup(w);
    }
    let mut cmds = vec![];
    let mut ask = Ask::default();
    let mut open = true;
    let rtl = a.sh.cat.lang.is_rtl();
    kit::Dialog::new("coordination", a.sh.cat.t("links.coord.title"), kit::DialogSize::Tool)
        .stable()
        .mirrored(rtl)
        .open(&mut open)
        .show(ctx, |ui| {
            // lines and the rows in them start on the reading side
            let side = if rtl { egui::Align::Max } else { egui::Align::Min };
            ui.with_layout(egui::Layout::top_down(side), |ui| ask = body(ui, a, w, &tests, &mut cmds));
        });
    w.open = open;
    for c in cmds {
        if let Cmd::SaveTest(t) = &c {
            w.test = t.name.clone();
            w.draft = None;
        }
        if let Err(e) = apply(&mut a.ed, c) {
            w.msg = e;
        }
        w.rev = None;
    }
    if let Some(test) = ask.run {
        start(a, w, test, cache);
    }
    if let Some(i) = ask.show {
        show(a, w, i);
    }
    if w.job.is_some() || w.rev.is_none() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// The `coord-demo list|accepted` step of a UI shot: a wall of the project, two linked models
/// crossing it and each other, a test run over them and its first clash shown.
pub fn demo(app: &mut EditorApp, what: &str) -> Result<(), String> {
    if !matches!(what, "list" | "accepted") {
        return Err("coord-demo list|accepted".into());
    }
    let e = |x: ddc_model::Error| x.to_string();
    let draw = |ed: &mut crate::editor::Editor, segs: &[((f64, f64), (f64, f64))]| -> Result<(), String> {
        let ty = ed.current_type().ok_or("no wall type")?.id;
        for &(from, to) in segs {
            let spec = ddc_model::WallSpec {
                a: from,
                b: to,
                level: ed.level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: ty,
                offset0: None,
            };
            ed.model.add_wall(&spec).map_err(e)?;
        }
        ed.reload().map_err(e)
    };
    draw(&mut app.ed, &[((0.0, 0.0), (10.0, 0.0))])?;
    let dir = std::env::temp_dir().join(format!("ddc-coord-demo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
    let models: [(&str, &[((f64, f64), (f64, f64))]); 2] = [
        ("structure", &[((2.0, -2.0), (2.0, 2.0)), ((7.0, -2.0), (7.0, 2.0))]),
        ("services", &[((0.0, 1.5), (10.0, 1.5))]),
    ];
    for (name, segs) in models {
        let mut other = crate::editor::Editor::new_in_memory().map_err(e)?;
        draw(&mut other, segs)?;
        let path = dir.join(format!("{name}.ifc"));
        let bytes = ddc_io::ifc::export_ifc(&other.model).map_err(|x| x.to_string())?;
        std::fs::write(&path, bytes).map_err(|x| x.to_string())?;
        app.ed.model.add_link(&path.to_string_lossy(), name, Default::default()).map_err(e)?;
    }
    let test = CoordTest { name: "Weekly".into(), ..CoordTest::default() };
    apply(&mut app.ed, Cmd::SaveTest(test.clone()))?;
    let levels: Vec<(String, f64)> =
        app.ed.model.level_list().map_err(e)?.into_iter().map(|(_, name, z)| (name, z)).collect();
    let fed = federation(
        &app.ed.model,
        &levels,
        &mut Reads { wanted: &|_, _| true, module: &|_| None, cache: None, step: &mut |_| {}, stop: &|| false },
    )?;
    let hits = find(&app.ed.model, &fed, &test, None, &|_, _| true).map_err(e)?;
    apply(&mut app.ed, Cmd::Store { test: test.name.clone(), hits, loaded: fed.loaded.clone() })?;
    let w = &mut app.links.coord;
    w.open = true;
    w.test = test.name.clone();
    w.index = fed.elems.iter().enumerate().map(|(i, x)| (format!("{}/{}", x.source, x.id), i)).collect();
    w.fed = Some(fed);
    w.all = app.ed.model.coord_clashes(&test.name).map_err(e)?;
    if what == "accepted" {
        let pair = w.all.first().map(|c| (c.a.key(), c.b.key())).ok_or("no clash")?;
        let cmd = Cmd::Status { test: test.name.clone(), pairs: vec![pair], accept: true, by: "A. Berg".into(), why: "Sleeve".into() };
        apply(&mut app.ed, cmd)?;
    }
    let mut w = std::mem::take(&mut app.links.coord);
    w.all = app.ed.model.coord_clashes(&test.name).map_err(e)?;
    w.rev = Some(app.ed.revision);
    w.filter = (what == "accepted").then_some(CoordStatus::Accepted);
    regroup(&mut w);
    let first = step(&w.groups, None, true).ok_or("no clash")?;
    show(app, &mut w, first);
    app.links.coord = w;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_and_previous_walk_the_groups_and_wrap() {
        let group = |items: &[usize]| CoordGroup { items: items.to_vec(), ..CoordGroup::default() };
        let g = [group(&[2, 0]), group(&[1])];
        assert_eq!(step(&g, None, true), Some(2));
        assert_eq!(step(&g, Some(0), true), Some(1));
        assert_eq!(step(&g, Some(1), true), Some(2));
        assert_eq!(step(&g, Some(2), false), Some(1));
        assert_eq!(step(&[], Some(1), true), None);
    }
}
