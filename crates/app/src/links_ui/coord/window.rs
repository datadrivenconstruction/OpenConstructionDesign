// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Coordination checks" window: stored tests over the project and its links, a run on a worker
//! with phase, count, time and Cancel, groups with a status filter, next and previous, and each
//! clash shown in a section box.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use web_time::Instant;

use ddc_model::coord::{coord_groups, CoordClash, CoordGroup, CoordSource, CoordStatus, CoordTest, GroupBy, HOST};
use ddc_model::Model;
use ddc_render::{Aabb, SceneMesh};
use ddc_ui::widgets;

use super::{apply, federation, find, installed_module, Cmd, Federation, Reads};
use crate::shell::clash_win::{box_mesh, MARK};
use crate::shell::EditorApp;
use crate::ui_kit as kit;
use crate::view3d::boxdrag::CutState;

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

/// A form put aside: what was typed, what it was opened from, tolerance and clearance in mm.
type Held = (CoordTest, Option<CoordTest>, f64, f64);

/// A clash: its test and the keys of both sides.
type ClashKey = (String, String, String);

/// What was typed for a clash that is not in the project yet.
#[derive(Clone, Debug, PartialEq)]
struct Review {
    pairs: Vec<(String, String)>,
    /// The assignee the project holds.
    was: String,
    who: String,
    why: String,
    assignee: String,
    comment: String,
}

impl Review {
    /// Save has something to store; a name and a reason alone wait for Accept.
    fn stores(&self) -> bool {
        self.assignee.trim() != self.was || !self.comment.trim().is_empty()
    }
}

#[derive(Default)]
pub struct Win {
    pub open: bool,
    /// Name of the shown test.
    test: String,
    /// Rules of a test not saved yet, or being changed.
    draft: Option<CoordTest>,
    /// The test as the form opened with it.
    base: Option<CoordTest>,
    /// The form is of a test the project does not have yet.
    fresh: bool,
    /// Changed forms left for another test, by the test they were opened from (`None`: the new one).
    held: HashMap<Option<String>, Held>,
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
    assignee: String,
    comment: String,
    /// The clash the four texts above belong to.
    on: Option<ClashKey>,
    /// Texts of clashes left for another one.
    reviews: std::collections::BTreeMap<ClashKey, Review>,
    /// Status, assignee and comment go to every clash of the selected group.
    whole: bool,
    /// Discipline names being typed, by source key.
    disciplines: HashMap<String, String>,
    job: Option<Job>,
    /// Elements of the last run, for showing a clash.
    fed: Option<Federation>,
    index: HashMap<String, usize>,
    /// Sources the last run could not read.
    failed: String,
    msg: String,
    /// The cut the view had before the first clash was shown.
    shown: Option<CutState>,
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
            w.msg = e.in_words();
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
    let failed = tx.clone();
    let lost = move |why| {
        let _ = failed.send(Err(why));
    };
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
    match crate::jobs::spawn_guarded("coordination", work, lost) {
        Ok(_) => {
            w.msg.clear();
            w.job = Some(Job { test: name, rx, stop, at, since: Instant::now() });
        }
        Err(e) => w.msg = e.in_words(),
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

/// Takes the marks off the view and gives it back its own cut.
fn unshow(a: &mut EditorApp, w: &mut Win) {
    if let Some(before) = w.shown.take() {
        before.put(&mut a.view);
        a.clash.marks.clear();
        a.clash.dirty3d = true;
        a.plan.clash_marks.clear();
    }
}

/// Both elements in two colours, the view cut to a box around the clash.
fn show(a: &mut EditorApp, w: &mut Win, i: usize) {
    leave_review(w);
    w.sel = Some(i);
    let Some(c) = w.all.get(i).cloned() else { return };
    take_review(w, &c);
    if w.shown.is_none() {
        w.shown = Some(CutState::of(&a.view));
    }
    let o = a.ed.scene_origin();
    let at = |p: [f64; 3], pad: f64| o.to_scene(p.map(|v| v + pad));
    let cut = Aabb { min: at(c.lo, -0.75), max: at(c.hi, 0.75) };
    let mut marks = vec![];
    if let Some(fed) = &w.fed {
        // only the first is in the highlighted range, so the two differ in colour
        for (element, key) in [(MARK, c.a.key()), (MARK + 3, c.b.key())] {
            if let Some(e) = w.index.get(&key).and_then(|&i| fed.elems.get(i)) {
                marks.push(SceneMesh {
                    element,
                    tag: 4,
                    positions: e.body.pos.iter().map(|q| o.to_scene(*q).to_array()).collect(),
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
    // any other cut could take the clash itself away
    let v = &mut a.view;
    (v.section_box, v.section_plane, v.free, v.turn) = (Some(cut), None, None, 0.0);
    v.nav.level_view = None;
    v.boxed.clear();
    let centre = [(c.lo[0] + c.hi[0]) / 2.0, (c.lo[1] + c.hi[1]) / 2.0];
    a.plan.center = ddc_geom::v2(centre[0], centre[1]);
    a.plan.clash_marks =
        vec![(ddc_geom::v2(c.lo[0] - e, c.lo[1] - e), ddc_geom::v2(c.hi[0] + e, c.hi[1] + e), 2)];
}

fn mm_field(ui: &mut egui::Ui, lang: ddc_ui::i18n::Lang, label: &str, v: &mut f64) {
    let th = ddc_ui::theme::of(ui.ctx());
    ui.horizontal(|ui| {
        let l = ui.label(label);
        let field = widgets::NumberField::new(label, v, widgets::NumberFormat::for_lang(lang));
        field
            .labelled_by(l.id, label)
            .decimals(1)
            .range(0.0, 5000.0)
            .show(ui, &th);
    });
}

/// Source keys of the project and its links, with the name shown for each.
fn sources(a: &EditorApp) -> Vec<(String, String)> {
    let mut out = vec![(HOST.to_string(), a.sh.cat.t("links.coord.this_project"))];
    let links = a.ed.model.links().unwrap_or_default();
    out.extend(links.iter().map(|l| (ddc_model::coord::coord_link_key(l), l.name.clone())));
    out
}

/// Returns the Cancel button, shown while there is a draft.
fn rules_editor(
    ui: &mut egui::Ui,
    a: &EditorApp,
    w: &mut Win,
    cmds: &mut Vec<Cmd>,
) -> Option<egui::Response> {
    let t = |k: &str| a.sh.cat.t(k);
    let th = ddc_ui::theme::of(ui.ctx());
    let d = w.draft.as_mut()?;
    let mut save = false;
    let group = ui.group(|ui| {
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
                    if widgets::checkbox(ui, &th, &mut on, name).changed() {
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
        mm_field(
            ui,
            a.sh.cat.lang,
            &t("clash.tolerance"),
            &mut w.tolerance_mm,
        );
        mm_field(
            ui,
            a.sh.cat.lang,
            &format!("{}, mm", t("clash.clearance")),
            &mut w.clearance_mm,
        );
        widgets::checkbox(
            ui,
            &th,
            &mut d.rules.within_source,
            &t("links.coord.within"),
        );
        let ok = !d.name.trim().is_empty();
        ui.horizontal(|ui| {
            if crate::off_why::gate(ui, ok, "name", |ui| kit::apply_button(ui, t("clash.save")))
                .inner
                .clicked()
            {
                save = true;
            }
            kit::secondary_button(ui, t("job.cancel"))
        })
        .inner
    });
    let cancel = group.inner;
    if save {
        cmds.extend(typed_test(w).map(Cmd::SaveTest));
    }
    if cancel.clicked() {
        (w.draft, w.base) = (None, None);
    }
    Some(cancel)
}

fn edit(w: &mut Win, test: CoordTest, fresh: bool) {
    w.tolerance_mm = test.rules.tolerance * 1000.0;
    w.clearance_mm = test.rules.clearance * 1000.0;
    w.base = Some(test.clone());
    w.draft = Some(test);
    w.fresh = fresh;
}

/// Whether the open form differs from what it was opened with.
fn form_changed(w: &Win) -> bool {
    let same = |d: &CoordTest, b: &CoordTest| d == b && w.tolerance_mm == b.rules.tolerance * 1000.0 && w.clearance_mm == b.rules.clearance * 1000.0;
    w.draft.as_ref().is_some_and(|d| !w.base.as_ref().is_some_and(|b| same(d, b)))
}

/// Puts the open form aside; an untouched one is just closed.
fn leave(w: &mut Win) {
    let changed = form_changed(w);
    let (draft, base) = (w.draft.take(), w.base.take());
    if let Some(d) = draft.filter(|_| changed) {
        let key = base.as_ref().filter(|_| !w.fresh).map(|b| b.name.clone());
        w.held.insert(key, (d, base, w.tolerance_mm, w.clearance_mm));
    }
}

fn put_back(w: &mut Win, held: Held, fresh: bool) {
    let (d, base, tolerance, clearance) = held;
    (w.draft, w.base, w.tolerance_mm, w.clearance_mm, w.fresh) = (Some(d), base, tolerance, clearance, fresh);
}

/// The test the form describes.
fn typed_test(w: &Win) -> Option<CoordTest> {
    let mut test = w.draft.clone()?;
    test.name = test.name.trim().to_string();
    test.rules.tolerance = w.tolerance_mm / 1000.0;
    test.rules.clearance = w.clearance_mm / 1000.0;
    Some(test)
}

/// What is typed for the shown clash and not in the project.
fn open_review(w: &Win) -> Option<(ClashKey, Review)> {
    let key = w.on.clone()?;
    let at = w.all.iter().position(|c| c.a.key() == key.1 && c.b.key() == key.2)?;
    let c = &w.all[at];
    let same = w.who == c.by && w.why == c.why && w.assignee == c.assignee && w.comment.trim().is_empty();
    let pair = |i: &usize| w.all.get(*i).map(|c| (c.a.key(), c.b.key()));
    let group = w.groups.iter().find(|g| w.whole && g.items.contains(&at));
    let pairs = group.map_or_else(|| vec![(key.1.clone(), key.2.clone())], |g| g.items.iter().filter_map(pair).collect());
    let r = Review {
        pairs,
        was: c.assignee.clone(),
        who: w.who.clone(),
        why: w.why.clone(),
        assignee: w.assignee.clone(),
        comment: w.comment.clone(),
    };
    (!same).then_some((key, r))
}

/// Puts the texts of the shown clash aside before another one is shown.
fn leave_review(w: &mut Win) {
    if let Some((key, r)) = open_review(w) {
        w.reviews.insert(key, r);
    }
    w.on = None;
}

/// The texts of clash `c`: as they were left, or as the project holds them.
fn take_review(w: &mut Win, c: &CoordClash) {
    let key = (w.test.clone(), c.a.key(), c.b.key());
    (w.who, w.why, w.assignee, w.comment) = match w.reviews.remove(&key) {
        Some(r) => (r.who, r.why, r.assignee, r.comment),
        None => (c.by.clone(), c.why.clone(), c.assignee.clone(), String::new()),
    };
    w.on = Some(key);
}

/// Changed test forms and clash reviews the project does not hold.
pub(crate) fn draft_count(w: &Win) -> usize {
    let open = open_review(w).is_some_and(|(_, r)| r.stores());
    w.held.len() + usize::from(form_changed(w)) + w.reviews.values().filter(|r| r.stores()).count() + usize::from(open)
}

pub(crate) fn discard_drafts(w: &mut Win) {
    w.held.clear();
    w.reviews.clear();
    (w.draft, w.base, w.on, w.sel) = (None, None, None, None);
}

/// Stores every changed form and review; false when one is refused: the window shows it and why.
pub(crate) fn save_drafts(ed: &mut crate::editor::Editor, w: &mut Win) -> bool {
    leave(w);
    leave_review(w);
    w.sel = None;
    let mut keys: Vec<Option<String>> = w.held.keys().cloned().collect();
    keys.sort();
    for k in keys {
        let Some(h) = w.held.remove(&k) else { continue };
        put_back(w, h, k.is_none());
        if let Some(test) = typed_test(w) {
            run_cmd(ed, w, Cmd::SaveTest(test));
        }
        if w.draft.is_some() {
            w.test = k.unwrap_or_else(|| w.test.clone());
            w.open = true;
            return false;
        }
    }
    let reviews: Vec<_> = w.reviews.iter().filter(|(_, r)| r.stores()).map(|(k, r)| (k.clone(), r.clone())).collect();
    for (key, r) in reviews {
        let cmd = Cmd::Review {
            test: key.0.clone(),
            pairs: r.pairs,
            assignee: (r.assignee.trim() != r.was).then_some(r.assignee),
            comment: Some(r.comment),
            by: r.who,
        };
        if let Err(e) = apply(ed, cmd) {
            (w.test, w.msg, w.rev, w.open) = (key.0, e, None, true);
            return false;
        }
        w.reviews.remove(&key);
    }
    w.rev = None;
    true
}

/// The form of `stored` as it was left; a stored test changed since then starts afresh.
fn reopen(w: &mut Win, stored: &CoordTest) -> bool {
    let Some((d, base, tolerance, clearance)) = w.held.remove(&Some(stored.name.clone())) else {
        return false;
    };
    if base.as_ref() != Some(stored) {
        return false;
    }
    put_back(w, (d, base, tolerance, clearance), false);
    true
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

/// Colours a model can take in turn; after the last it is grey again.
const COLORS: [u32; 6] = [0x3b82f6, 0xf59e0b, 0x10b981, 0xa855f7, 0xef4444, 0x14b8a6];

pub fn rgb(c: u32) -> egui::Color32 {
    let [_, r, g, b] = c.to_be_bytes();
    egui::Color32::from_rgb(r, g, b)
}

fn next_color(c: Option<u32>) -> Option<u32> {
    match c {
        None => Some(COLORS[0]),
        Some(c) => COLORS.iter().position(|&x| x == c).and_then(|p| COLORS.get(p + 1).copied()),
    }
}

/// The open models: on or off, colour, discipline. Their files are only read.
fn models(ui: &mut egui::Ui, a: &EditorApp, w: &mut Win, cmds: &mut Vec<Cmd>, shown: &mut Vec<ddc_model::links::Link>) {
    let t = |k: &str| a.sh.cat.t(k);
    let stored = a.ed.model.coord_sources().unwrap_or_default();
    let links = a.ed.model.links().unwrap_or_default();
    ddc_ui::widgets::Collapsing::new(format!("{} {}", t("links.coord.models"), links.len() + 1)).id_salt("coord.models").default_open(true).show(
        ui,
        |ui| {
            ui.weak(t("links.readonly"));
            let host = std::iter::once((HOST.to_string(), t("links.coord.this_project"), None));
            let rows = host.chain(links.iter().map(|l| (ddc_model::coord::coord_link_key(l), l.name.clone(), Some(l))));
            for (key, name, link) in rows {
                let old = stored.get(&key).cloned().unwrap_or_default();
                ui.horizontal(|ui| {
                    let mut on = link.is_none_or(|l| l.visible);
                    let r = ui.add_enabled(link.is_some(), egui::Checkbox::new(&mut on, name)).why_off("locked");
                    if let Some(l) = link.filter(|_| r.changed()) {
                        shown.push(ddc_model::links::Link { visible: on, ..l.clone() });
                    }
                    if link.is_some() {
                        let fill = old.color.map_or(ui.visuals().widgets.inactive.bg_fill, rgb);
                        let side = ui.spacing().interact_size.y;
                        let swatch = egui::Button::new("").fill(fill).min_size(egui::vec2(side, side));
                        if ui.add(swatch).on_hover_text(t("links.coord.color")).clicked() {
                            let source = CoordSource { color: next_color(old.color), ..old.clone() };
                            cmds.push(Cmd::Source { key: key.clone(), source });
                        }
                    }
                    let text = w.disciplines.entry(key.clone()).or_insert_with(|| old.discipline.clone());
                    let rest = ui.available_width();
                    let field = egui::TextEdit::singleline(text).hint_text(t("links.coord.discipline")).desired_width(rest);
                    let r = ui.add(field);
                    let name = t("links.coord.discipline");
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, &name));
                    crate::ui_kit::track_field(ui, &r, text);
                    if r.lost_focus() && *text != old.discipline && !crate::ui_kit::given_up(ui) {
                        let source = CoordSource { discipline: text.trim().to_string(), ..old.clone() };
                        cmds.push(Cmd::Source { key: key.clone(), source });
                    } else if !r.has_focus() && *text != old.discipline {
                        // undone or changed elsewhere
                        *text = old.discipline.clone();
                    }
                });
            }
        },
    );
}

/// Who did what and when, the newest first.
fn history(ui: &mut egui::Ui, a: &EditorApp, c: &CoordClash) {
    let t = |k: &str| a.sh.cat.t(k);
    for h in c.history.iter().rev().take(20) {
        let what = match h.what.as_str() {
            "new" => t("clash.status.new"),
            "open" => t("clash.status.active"),
            "fixed" => t("clash.status.resolved"),
            "accepted" => t("clash.status.approved"),
            "check" => t("links.coord.to_check"),
            "assigned" => t("links.coord.assignee"),
            _ => t("clash.comment"),
        };
        let when = ddc_model::Date::from_days(h.at.div_euclid(86_400)).to_string();
        ui.weak(dotted(&[&when, &h.who, &what, &h.text]));
    }
}

/// Who and why, their labels in one column and the fields over the rest of the width.
fn who_why(ui: &mut egui::Ui, labels: [String; 2], values: [&mut String; 2]) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap(l.clone(), font.clone(), ui.visuals().text_color())
                .size()
                .x
        })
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
            ui.add(egui::TextEdit::singleline(value).desired_width(rest))
                .labelled_by(l.id);
        });
    }
}

fn body(
    ui: &mut egui::Ui,
    a: &EditorApp,
    w: &mut Win,
    tests: &[CoordTest],
    cmds: &mut Vec<Cmd>,
) -> Ask {
    let t = |k: &str| a.sh.cat.t(k);
    let th = ddc_ui::theme::of(ui.ctx());
    let mut ask = Ask::default();
    ui.horizontal_wrapped(|ui| {
        let names: Vec<&str> = tests.iter().map(|x| x.name.as_str()).collect();
        let mut at = names
            .iter()
            .position(|n| *n == w.test)
            .unwrap_or(usize::MAX);
        if ddc_ui::widgets::field::in_row_named(&t("links.coord.name"), || widgets::dropdown(ui, &th, "coord.test", &mut at, &names, None)).changed() {
            leave(w);
            leave_review(w);
            w.test = names[at].to_string();
            if let Some(stored) = tests.iter().find(|x| x.name == w.test) {
                reopen(w, stored);
            }
            w.sel = None;
            w.rev = None;
        }
        let saved = tests.iter().find(|x| x.name == w.test);
        if kit::secondary_button(ui, t("links.coord.new")).clicked() {
            // the form of a new test is already open: pressing New again keeps what is in it
            if w.draft.is_none() || !w.fresh {
                leave(w);
                if let Some(h) = w.held.remove(&None) {
                    put_back(w, h, true);
                } else {
                    let mut test = CoordTest {
                        name: format!("{} {}", t("links.coord.new"), tests.len() + 1),
                        ..CoordTest::default()
                    };
                    test.rules.tolerance = 0.001;
                    edit(w, test, true);
                }
            }
        }
        if let Some(test) = saved {
            if kit::secondary_button(ui, t("clash.mode")).clicked() {
                if w.draft.is_some() {
                    leave(w);
                } else if !reopen(w, test) {
                    edit(w, test.clone(), false);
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
    models(ui, a, w, cmds, &mut ask.links);
    rules_editor(ui, a, w, cmds);
    if let Some(job) = &w.job {
        let p = job
            .at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (phase, fraction) = if p.total == 0 {
            (
                a.sh.cat.tf("links.coord.reading", &[("name", &p.reading)]),
                None,
            )
        } else {
            (
                format!("{} {} / {}", t("clash.running"), p.done, p.total),
                Some(p.done as f32 / p.total as f32),
            )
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
        kit::error_note(
            ui,
            &a.sh.cat.tf("links.coord.not_read", &[("list", &w.failed)]),
        );
    }
    if tests.is_empty() {
        return ask;
    }
    ui.separator();
    let before = (w.filter, w.by);
    ui.horizontal_wrapped(|ui| {
        let live = w.all.iter().filter(|c| c.live()).count();
        let kinds = [
            CoordStatus::New,
            CoordStatus::Open,
            CoordStatus::Accepted,
            CoordStatus::Fixed,
            CoordStatus::Check,
        ];
        let mut names = vec![format!("{} {live}", t("clash.filter_all"))];
        for k in kinds {
            names.push(format!(
                "{} {}",
                t(status_key(k)),
                w.all.iter().filter(|c| c.status == k).count()
            ));
        }
        let items: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut at = w
            .filter
            .and_then(|f| kinds.iter().position(|k| *k == f))
            .map_or(0, |i| i + 1);
        if ddc_ui::widgets::field::in_row_named(&t("clash.status"), || widgets::dropdown(ui, &th, "coord.filter", &mut at, &items, None)).changed() {
            w.filter = at.checked_sub(1).map(|i| kinds[i]);
        }
        // the counts stay readable while the list is closed
        for count in &items[1..] {
            widgets::badge(ui, &th, count, widgets::Tone::Neutral);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(t("links.coord.group_by"));
        let mut by = w.by.unwrap_or(GroupBy::Element);
        let kinds = [GroupBy::Element, GroupBy::Level, GroupBy::System];
        let names = [
            t("links.coord.element"),
            t("clash.level"),
            t("links.coord.system"),
        ];
        let items: Vec<&str> = names.iter().map(String::as_str).collect();
        let at = kinds.iter().position(|k| *k == by).unwrap_or(0);
        if let Some(i) = widgets::segmented(ui, &th, &items, at) {
            by = kinds[i];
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
    let (up, down) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
        )
    });
    ui.horizontal(|ui| {
        if kit::secondary_button(ui, t("links.coord.prev")).clicked() || up && !typing {
            ask.show = step(&w.groups, w.sel, false);
        }
        if kit::secondary_button(ui, t("links.coord.next")).clicked() || down && !typing {
            ask.show = step(&w.groups, w.sel, true);
        }
        let order: Vec<usize> = w
            .groups
            .iter()
            .flat_map(|g| g.items.iter().copied())
            .collect();
        let at = w
            .sel
            .and_then(|s| order.iter().position(|&i| i == s))
            .map_or(0, |p| p + 1);
        ui.weak(format!("{at} / {}", order.len()));
    });
    ui.horizontal_wrapped(|ui| {
        if kit::secondary_button(ui, t("links.coord.to_issues")).clicked() {
            ask.issues = w
                .groups
                .iter()
                .map(|g| (group_text(a, w.fed.as_ref(), &w.all, g), g.clone()))
                .collect();
        }
        if kit::secondary_button(ui, t("links.coord.from_issues")).clicked() {
            match a.ed.model.coord_has_issues(&w.test) {
                Ok(true) => cmds.push(Cmd::TakeIssues(w.test.clone())),
                Ok(false) => w.msg = t("links.coord.no_issues"),
                Err(e) => w.msg = e.in_words(),
            }
        }
    });
    let rtl = a.sh.cat.lang.is_rtl();
    egui::ScrollArea::vertical()
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (n, g) in w.groups.iter().enumerate() {
                let holds = w.sel.is_some_and(|s| g.items.contains(&s));
                let open = holds || (n == 0) != w.toggled.contains(&g.key);
                let mut flip = false;
                ui.horizontal(|ui| {
                    flip = fold(ui, open, rtl);
                    let head = group_text(a, w.fed.as_ref(), &w.all, g);
                    flip |= ui
                        .add(egui::Label::new(head).sense(egui::Sense::click()).wrap())
                        .clicked();
                });
                // the group of the selection stays open
                if flip && !holds && !w.toggled.remove(&g.key) {
                    w.toggled.insert(g.key.clone());
                }
                if open {
                    for &i in &g.items {
                        crate::ui_kit::lazy_row(ui, egui::Id::new(("coord.row", i)), |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(ui.spacing().indent);
                                let text = row_text(a, w.fed.as_ref(), &w.all[i]);
                                if ui
                                    .add(egui::Button::selectable(w.sel == Some(i), text).wrap())
                                    .clicked()
                                {
                                    ask.show = Some(i);
                                }
                            });
                        });
                    }
                }
            }
        });
    if let Some(c) = w.sel.and_then(|i| w.all.get(i)) {
        ui.separator();
        widgets::checkbox(ui, &th, &mut w.whole, &t("links.coord.whole_group"));
        let group = w
            .groups
            .iter()
            .find(|g| w.sel.is_some_and(|s| g.items.contains(&s)));
        let items: Vec<usize> = match group.filter(|_| w.whole) {
            Some(g) => g.items.clone(),
            None => w.sel.into_iter().collect(),
        };
        let pairs: Vec<(String, String)> = items
            .iter()
            .filter_map(|&i| w.all.get(i))
            .map(|c| (c.a.key(), c.b.key()))
            .collect();
        if c.status == CoordStatus::Accepted {
            let who = format!("{}: {}", t("links.coord.who"), c.by);
            ui.label(dotted(&[
                &who,
                &format!("{}: {}", t("links.coord.why"), c.why),
            ]));
        } else {
            who_why(
                ui,
                [t("links.coord.who"), t("links.coord.why")],
                [&mut w.who, &mut w.why],
            );
        }
        let accepted = c.status == CoordStatus::Accepted;
        let ok = accepted || !w.who.trim().is_empty() && !w.why.trim().is_empty();
        let label = t(if accepted {
            "links.coord.reopen"
        } else {
            "links.coord.accept"
        });
        if !ok {
            ui.weak(t("links.coord.need_who"));
        }
        let r = ui.add_enabled_ui(ok, |ui| kit::secondary_button(ui, label)).inner;
        if r.why_hover(t("links.coord.need_who")).clicked() {
            cmds.push(Cmd::Status {
                test: w.test.clone(),
                pairs: pairs.clone(),
                accept: !accepted,
                by: w.who.clone(),
                why: w.why.clone(),
            });
        }
        ui.separator();
        who_why(
            ui,
            [t("links.coord.assignee"), t("clash.comment")],
            [&mut w.assignee, &mut w.comment],
        );
        let changed = w.assignee.trim() != c.assignee || !w.comment.trim().is_empty();
        let save = crate::off_why::gate(ui, changed, "unchanged", |ui| kit::secondary_button(ui, t("clash.save")));
        if save.inner.clicked() {
            cmds.push(Cmd::Review {
                test: w.test.clone(),
                pairs,
                assignee: (w.assignee.trim() != c.assignee).then(|| w.assignee.clone()),
                comment: Some(w.comment.clone()),
                by: w.who.clone(),
            });
        }
        history(ui, a, c);
    }
    ask
}

#[derive(Default)]
struct Ask {
    run: Option<CoordTest>,
    show: Option<usize>,
    /// Links switched on or off.
    links: Vec<ddc_model::links::Link>,
    /// Make issues of these groups (title, group) and open the issues window.
    issues: Vec<(String, CoordGroup)>,
}

/// Runs a window command; typed text is dropped only once the project holds it.
fn run_cmd(ed: &mut crate::editor::Editor, w: &mut Win, c: Cmd) {
    let test = match &c {
        Cmd::SaveTest(t) => Some(t.name.clone()),
        _ => None,
    };
    let review = matches!(c, Cmd::Review { .. });
    let gone = match &c {
        Cmd::DeleteTest(name) => Some(name.clone()),
        _ => None,
    };
    match apply(ed, c) {
        Ok(()) => {
            if let Some(name) = gone {
                w.reviews.retain(|k, _| k.0 != name);
                w.held.remove(&Some(name));
            }
            if test.is_some() || review {
                w.msg.clear();
            }
            if let Some(name) = test {
                w.test = name;
                (w.draft, w.base) = (None, None);
            }
            if review {
                w.comment.clear();
            }
        }
        Err(e) => w.msg = e,
    }
    w.rev = None;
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
        run_cmd(&mut a.ed, w, c);
    }
    for l in ask.links {
        let (id, xf, visible) = (l.id, l.xf, l.visible);
        let f = crate::editor::OpFn(Arc::new(move |m: &mut Model| m.update_link(id, xf, visible)));
        if let Err(e) = a.ed.run_op(f) {
            w.msg = e.in_words();
        }
    }
    if !ask.issues.is_empty() {
        let (test, all, who, groups) = (w.test.clone(), w.all.clone(), w.who.clone(), ask.issues);
        let f = crate::editor::OpFn(Arc::new(move |m: &mut Model| {
            for (title, g) in &groups {
                m.coord_issue(&test, g, &all, title, &who)?;
            }
            Ok(())
        }));
        match a.ed.run_op(f) {
            Ok(()) => {
                a.run(crate::issues_ui::LIST_COMMAND);
            }
            Err(e) => w.msg = e.in_words(),
        }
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

/// The `coord-demo list|accepted|group|card` step of a UI shot: a wall of the project, three linked models
/// crossing it and each other, a test run over them and its first clash shown.
pub fn demo(app: &mut EditorApp, what: &str) -> Result<(), String> {
    if !matches!(what, "list" | "accepted" | "group" | "card") {
        return Err("coord-demo list|accepted|group|card".into());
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
    let dir = ddc_model::temp_dir().join(format!("ddc-coord-demo-{}", ddc_model::process_id()));
    std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
    let models: [(&str, &[((f64, f64), (f64, f64))]); 3] = [
        ("structure", &[((2.0, -2.0), (2.0, 2.0)), ((7.0, -2.0), (7.0, 2.0))]),
        ("services", &[((0.0, 1.5), (10.0, 1.5))]),
        ("envelope", &[((4.5, -2.0), (4.5, 2.0))]),
    ];
    for (name, segs) in models {
        let mut other = crate::editor::Editor::new_in_memory().map_err(e)?;
        draw(&mut other, segs)?;
        let path = dir.join(format!("{name}.ifc"));
        let bytes = ddc_io::ifc::export_ifc(&other.model).map_err(|x| x.to_string())?;
        std::fs::write(&path, bytes).map_err(|x| x.to_string())?;
        app.ed.model.add_link(&path.to_string_lossy(), name, Default::default()).map_err(e)?;
    }
    let links = app.ed.model.links().map_err(e)?;
    for (link, (discipline, color)) in links.iter().zip([("Structure", COLORS[0]), ("Services", COLORS[1]), ("Envelope", COLORS[2])]) {
        let source = CoordSource { discipline: discipline.into(), color: Some(color) };
        apply(&mut app.ed, Cmd::Source { key: ddc_model::coord::coord_link_key(link), source })?;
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
    if matches!(what, "group" | "card") {
        let all = app.ed.model.coord_clashes(&test.name).map_err(e)?;
        let group = coord_groups(&all, GroupBy::Element).into_iter().next().ok_or("no clash")?;
        let pairs: Vec<(String, String)> = group.items.iter().map(|&i| (all[i].a.key(), all[i].b.key())).collect();
        for (by, comment) in [("M. Roe", "Duct runs through the wall"), ("A. Berg", "Opening agreed, sleeve to follow")] {
            let cmd = Cmd::Review {
                test: test.name.clone(),
                pairs: pairs.clone(),
                assignee: Some("A. Berg".into()),
                comment: Some(comment.into()),
                by: by.into(),
            };
            apply(&mut app.ed, cmd)?;
        }
        if what == "card" {
            // the real tool through the real panel: the card waits for Save
            let args = serde_json::json!({"test": test.name, "group": group.key, "status": "accepted", "why": "Sleeve", "comment": "Checked on site"});
            let turn = serde_json::json!({"prompt": "Accept the first clash group", "answer": "Press Save on the card to keep it.", "calls": [["review_clashes", args]]});
            let file = dir.join("review.json");
            std::fs::write(&file, turn.to_string()).map_err(|x| x.to_string())?;
            app.links.coord.open = false;
            return crate::ai::ui::demo::seed(app, &format!("file:{}", file.display()));
        }
    }
    let mut w = std::mem::take(&mut app.links.coord);
    w.all = app.ed.model.coord_clashes(&test.name).map_err(e)?;
    w.rev = Some(app.ed.revision);
    w.filter = (what == "accepted").then_some(CoordStatus::Accepted);
    regroup(&mut w);
    let first = step(&w.groups, None, true).ok_or("no clash")?;
    w.whole = what == "group";
    show(app, &mut w, first);
    app.links.coord = w;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_and_previous_walk_the_groups_and_wrap() {
        let group = |items: &[usize]| CoordGroup {
            items: items.to_vec(),
            ..CoordGroup::default()
        };
        let g = [group(&[2, 0]), group(&[1])];
        assert_eq!(step(&g, None, true), Some(2));
        assert_eq!(step(&g, Some(0), true), Some(1));
        assert_eq!(step(&g, Some(1), true), Some(2));
        assert_eq!(step(&g, Some(2), false), Some(1));
        assert_eq!(step(&[], Some(1), true), None);
    }

    /// A face plane away from the clash and a turn must not hide it; closing gives them back,
    /// at the same place in the world when another level is active by then.
    #[test]
    fn a_shown_clash_is_cut_by_its_own_box_only() {
        use ddc_render::glam::Vec3;
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut a = EditorApp::new(ed, None, "test".into());
        a.view.nav.elevation = Some(0.0);
        a.view.section_box = Some(Aabb { min: Vec3::ZERO, max: Vec3::new(4.0, 4.0, 3.0) });
        a.view.turn = 0.5;
        a.view.free = crate::view3d::free_plane::FreePlane::new(Vec3::new(1.0, 0.0, 0.0), Vec3::X);
        a.view.nav.level_view = Some((1, 1.2));
        let mut w = Win { all: vec![CoordClash { lo: [9.0, 9.0, 1.0], hi: [9.2, 9.2, 1.2], ..CoordClash::default() }], ..Win::default() };
        show(&mut a, &mut w, 0);
        assert!(a.view.clip().keeps(Vec3::new(9.1, 9.1, 1.1)), "the clash is cut away");
        assert_eq!((a.view.turn, a.view.nav.level_view), (0.0, None));
        a.view.rebase(3.0);
        unshow(&mut a, &mut w);
        let b = a.view.section_box.expect("the box is back");
        assert!((b.min.z + 3.0).abs() < 1e-5 && b.max.z.abs() < 1e-5, "{b:?}");
        assert_eq!((a.view.turn, a.view.nav.level_view), (0.5, Some((1, 1.2))));
        assert!(a.view.free.is_some());
    }

    #[test]
    fn a_refused_save_keeps_the_typed_clash_test() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut w = Win::default();
        edit(&mut w, CoordTest { name: " ".into(), ..CoordTest::default() }, true);
        let typed = w.draft.clone().unwrap();
        run_cmd(&mut ed, &mut w, Cmd::SaveTest(typed));
        assert!(w.draft.is_some() && !w.msg.is_empty());
    }

    #[test]
    fn a_form_left_for_another_test_comes_back_as_typed() {
        let stored = CoordTest { name: "A".into(), ..CoordTest::default() };
        let mut w = Win::default();
        edit(&mut w, stored.clone(), false);
        leave(&mut w);
        assert!(w.held.is_empty(), "nothing was typed");
        edit(&mut w, stored.clone(), false);
        w.tolerance_mm = 25.0;
        leave(&mut w);
        assert!(w.draft.is_none());
        assert!(reopen(&mut w, &stored));
        assert_eq!((w.draft.as_ref(), w.tolerance_mm), (Some(&stored), 25.0));
    }

    #[test]
    fn coordination_forms_and_reviews_are_asked_about_and_stored() {
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        demo(&mut a, "list").unwrap();
        let mut w = std::mem::take(&mut a.links.coord);
        assert_eq!(draft_count(&w), 0, "a shown clash is no edit");
        let test = |n: &str| CoordTest { name: n.into(), ..CoordTest::default() };
        edit(&mut w, test("New test 2"), true);
        assert_eq!(draft_count(&w), 0, "an untouched new form is no edit");
        w.draft.as_mut().unwrap().name = "Shafts".into();
        w.comment = "Move the duct".into();
        assert_eq!(draft_count(&w), 2);
        // another clash and back keeps the text
        let first = w.sel.unwrap();
        let next = step(&w.groups, w.sel, true).filter(|i| *i != first).expect("two clashes");
        show(&mut a, &mut w, next);
        assert!(w.comment.is_empty());
        assert_eq!(draft_count(&w), 2);
        show(&mut a, &mut w, first);
        assert_eq!(w.comment, "Move the duct");
        assert!(save_drafts(&mut a.ed, &mut w), "{}", w.msg);
        assert_eq!(draft_count(&w), 0);
        assert!(a.ed.model.coord_tests().unwrap().iter().any(|t| t.name == "Shafts"));
        let all = a.ed.model.coord_clashes("Weekly").unwrap();
        assert!(all.iter().any(|c| c.history.iter().any(|n| format!("{n:?}").contains("Move the duct"))));
        // a refused form stays with its reason
        edit(&mut w, test("X"), true);
        w.draft.as_mut().unwrap().name = " ".into();
        assert!(!save_drafts(&mut a.ed, &mut w));
        assert!(w.open && w.draft.is_some() && !w.msg.is_empty());
        discard_drafts(&mut w);
        assert_eq!(draft_count(&w), 0);
    }

    #[test]
    fn cancel_discards_an_unsaved_clash_test() {
        let a = EditorApp::new(
            crate::editor::Editor::new_in_memory().unwrap(),
            None,
            "test".into(),
        );
        let mut w = Win::default();
        edit(
            &mut w,
            CoordTest {
                name: "unsaved".into(),
                ..CoordTest::default()
            },
            true,
        );
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let mut at = None;
        let mut frame = |w: &mut Win, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(r) = rules_editor(ui, &a, w, &mut vec![]) {
                        at = Some(r.rect.center());
                    }
                });
            });
            at
        };
        let pos = frame(&mut w, vec![]).expect("a draft shows Cancel");
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut w, vec![egui::Event::PointerMoved(pos), button(true)]);
        frame(&mut w, vec![button(false)]);
        assert!(w.draft.is_none());
    }
}
