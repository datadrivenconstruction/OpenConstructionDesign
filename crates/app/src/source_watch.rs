// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Source file watch: at project open and on window focus (at most every 5 s) the files the
//! project was imported from are looked at. Stat only; a file whose size or time differ is hashed
//! on a worker. Same hash: the stat is refreshed silently. A moved file with the same hash is
//! rebound silently. A different hash shows a strip with Update model / Compare / Ignore this
//! version. Nothing here changes the model without a click.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use web_time::{Duration, Instant};

use ddc_model::source::file::{
    hash_file, judge, locate, needs_hash, rel_path, stat_of, FileStamp, Found, SourceFile, Stat,
    Verdict,
};
use ddc_model::source::MASS_CHANGE;
use ddc_model::{Error, Model};
use ddc_ui::theme::Role;
use ddc_ui::widgets::{self, Tone};

use crate::editor::OpFn;
use crate::jobs::{Job, Poll};
use crate::shell::EditorApp;

/// Shortest time between two looks at the files.
pub const EVERY: Duration = Duration::from_secs(5);

/// What the worker found for one source.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Same content; the stat is new (nothing is hashed next time).
    Current { source: String, stat: Stat },
    /// Same content at another place: path, key and relative path follow.
    Moved {
        source: String,
        path: PathBuf,
        stamp: FileStamp,
    },
    /// No hash was recorded before schema 39 and the file is not newer than the import.
    Adopt {
        source: String,
        path: PathBuf,
        stamp: FileStamp,
    },
    /// Another version than the last import / our last write / the ignored one.
    Changed {
        source: String,
        path: PathBuf,
        stamp: FileStamp,
    },
    /// Nowhere to be found (stored path, relative path, beside the project).
    Missing { source: String },
}

impl Out {
    pub fn source(&self) -> &str {
        match self {
            Out::Current { source, .. }
            | Out::Moved { source, .. }
            | Out::Adopt { source, .. }
            | Out::Changed { source, .. }
            | Out::Missing { source } => source,
        }
    }
}

/// One source's file, as the strip shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Changed { path: PathBuf, stamp: FileStamp },
    Missing,
}

/// Looks at one source file. `known` is the (path, stat) of a version already judged changed:
/// not hashed again until it changes.
pub fn check_one(
    f: &SourceFile,
    project_dir: Option<&Path>,
    known: Option<&(PathBuf, Stat)>,
    stop: &dyn Fn() -> bool,
) -> Option<Out> {
    if !f.has_file() {
        return None;
    }
    let Some(found) = locate(f, project_dir) else {
        return Some(Out::Missing {
            source: f.source.clone(),
        });
    };
    let path = found.path().to_path_buf();
    let Ok(stat) = stat_of(&path) else {
        return Some(Out::Missing {
            source: f.source.clone(),
        });
    };
    let stored = matches!(found, Found::Stored(_));
    if stored && !needs_hash(f, &stat) {
        return None;
    }
    if known.is_some_and(|(p, s)| *p == path && *s == stat) {
        return None;
    }
    let stamp = FileStamp {
        hash: hash_file(&path, stop).ok()?,
        stat,
    };
    let source = f.source.clone();
    Some(match judge(f, &stamp.hash, stat.mtime) {
        Verdict::Changed => Out::Changed {
            source,
            path,
            stamp,
        },
        Verdict::Adopt => Out::Adopt {
            source,
            path,
            stamp,
        },
        Verdict::Current | Verdict::Ignored if stored => Out::Current { source, stat },
        Verdict::Current | Verdict::Ignored => Out::Moved {
            source,
            path,
            stamp,
        },
    })
}

#[derive(Default)]
pub struct Watch {
    last: Option<Instant>,
    was_focused: bool,
    project: Option<PathBuf>,
    rx: Option<Receiver<Vec<Out>>>,
    pub items: std::collections::BTreeMap<String, Item>,
    /// (path, stat) of versions already judged changed, so they are not hashed again.
    known: HashMap<String, (PathBuf, Stat)>,
    /// Re-import of an IFC source in the background: (plan job, source).
    update: Option<(Job<Arc<ddc_io::ifc::Plan>>, String)>,
}

/// Cheap triggers; the work itself runs on a thread.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    poll_check(a);
    start_offer(a);
    poll_update(a, ctx);
    let focused = ctx.input(|i| i.focused);
    let gained = focused && !a.src.watch.was_focused;
    a.src.watch.was_focused = focused;
    let project = a.ed.project.path().map(Path::to_path_buf);
    let opened = a.src.watch.last.is_none() || a.src.watch.project != project;
    let due = a.src.watch.last.is_none_or(|t| t.elapsed() >= EVERY);
    if a.src.watch.rx.is_none() && (opened || (gained && due)) {
        a.src.watch.project = project;
        start_check(a);
    }
    strip(a, ctx);
    if a.src.watch.rx.is_some() || a.src.watch.update.is_some() {
        ctx.request_repaint_after(Duration::from_millis(200));
    }
}

/// The assistant's re-import starts as the panel's Re-import does, with its options.
fn start_offer(a: &mut EditorApp) {
    if let Some(o) = take_offer() {
        if a.src.job_running() || a.src.watch.update.is_some() {
            a.ed.status = Some(a.sh.cat.t("src.status.busy"));
            settled(o.item, false);
            return;
        }
        crate::source_ui::reimport_path(a, &o.path, &o.source);
        if a.src.job_running() || a.src.watch.update.is_some() {
            a.src.assistant = Some((o.source, o.item));
        } else {
            settled(o.item, false);
        }
    }
}

fn start_check(a: &mut EditorApp) {
    a.src.watch.last = Some(Instant::now());
    let rows = a.ed.model.source_files().unwrap_or_default();
    if rows.iter().all(|r| !r.has_file()) {
        a.src.watch.items.clear();
        return;
    }
    let dir =
        a.ed.project
            .path()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
    let known = a.src.watch.known.clone();
    let empty = empty_sources(&a.ed.model);
    let (tx, rx) = channel();
    a.src.watch.rx = Some(rx);
    // checks files on disk only; a crash drops the sender and poll_check reads "no news"
    let _ = crate::jobs::spawn_guarded(
        "source-watch",
        move || {
            let outs: Vec<Out> = rows
                .iter()
                .filter_map(|f| check_one(f, dir.as_deref(), known.get(&f.source), &|| false))
                .filter(|o| worth_telling(o, &empty))
                .collect();
            let _ = tx.send(outs);
        },
        |_| {},
    );
}

/// Sources no element of the model came from, such as the empty file a project was started from.
fn empty_sources(m: &ddc_model::Model) -> Vec<String> {
    m.sources()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.elements == 0)
        .map(|s| s.source)
        .collect()
}

/// A missing file nothing in the model came from has nothing to update: not worth a warning.
fn worth_telling(o: &Out, empty: &[String]) -> bool {
    !matches!(o, Out::Missing { source } if empty.contains(source))
}

fn poll_check(a: &mut EditorApp) {
    let Some(rx) = &a.src.watch.rx else { return };
    let outs = match rx.try_recv() {
        Ok(o) => o,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(_) => Vec::new(),
    };
    a.src.watch.rx = None;
    let checked: Vec<String> =
        a.ed.model
            .source_files()
            .unwrap_or_default()
            .into_iter()
            .map(|f| f.source)
            .collect();
    let missing: Vec<String> = outs
        .iter()
        .filter(|o| matches!(o, Out::Missing { .. }))
        .map(|o| o.source().to_string())
        .collect();
    let project_dir =
        a.ed.project
            .path()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
    for o in outs {
        apply(a, o, project_dir.as_deref());
    }
    // a version judged changed stays while its stat stays; a source that is back is clean
    let w = &mut a.src.watch;
    let known = &w.known;
    w.items.retain(|s, it| {
        checked.contains(s)
            && match it {
                Item::Changed { .. } => known.contains_key(s),
                Item::Missing => missing.contains(s),
            }
    });
}

fn rel_of(dir: Option<&Path>, path: &Path) -> Option<String> {
    rel_path(dir?, path)
}

/// Bookkeeping writes (not undoable, no modified mark): the model's own record of the file.
fn apply(a: &mut EditorApp, o: Out, dir: Option<&Path>) {
    let w = &mut a.src.watch;
    let m = &a.ed.model;
    match o {
        Out::Current { source, stat } => {
            w.known.remove(&source);
            w.items.remove(&source);
            let _ = m.refresh_source_stat(&source, &stat);
        }
        Out::Moved {
            source,
            path,
            stamp,
        } => {
            w.known.remove(&source);
            w.items.remove(&source);
            let key = ddc_io::bridge::file_identity(&path);
            let rel = rel_of(dir, &path);
            let _ = m.rebind_source(&source, &path.to_string_lossy(), &key, rel.as_deref());
            let _ = m.refresh_source_stat(&source, &stamp.stat);
        }
        Out::Adopt {
            source,
            path,
            stamp,
        } => {
            w.known.remove(&source);
            w.items.remove(&source);
            let rel = rel_of(dir, &path);
            let _ = m.stamp_source(&source, &stamp, rel.as_deref());
        }
        Out::Changed {
            source,
            path,
            stamp,
        } => {
            w.known.insert(source.clone(), (path.clone(), stamp.stat));
            w.items.insert(source, Item::Changed { path, stamp });
        }
        Out::Missing { source } => {
            w.known.remove(&source);
            w.items.insert(source, Item::Missing);
        }
    }
}

fn name_of(a: &EditorApp, source: &str) -> String {
    let p =
        a.ed.model
            .source_file(source)
            .ok()
            .flatten()
            .map(|f| f.path)
            .unwrap_or_default();
    Path::new(&p)
        .file_name()
        .map_or_else(|| source.to_string(), |n| n.to_string_lossy().to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    Update(String),
    Compare(String),
    Ignore(String, String),
    Locate(String),
    Dismiss(String),
}

/// The strip's buttons in reading order with their tone: `Accent` is the one primary action,
/// the rest is quiet. "Dismiss" is drawn as a close glyph.
pub(crate) fn actions(item: &Item) -> Vec<(&'static str, Tone)> {
    match item {
        Item::Changed { .. } => vec![
            ("src.watch.update", Tone::Accent),
            ("src.watch.compare", Tone::Neutral),
            ("src.watch.ignore", Tone::Neutral),
        ],
        Item::Missing => vec![("src.watch.locate", Tone::Accent), ("src.watch.dismiss", Tone::Neutral)],
    }
}

/// What the button named by its i18n key does.
fn act_for(key: &str, source: &str, item: &Item) -> Option<Act> {
    let s = source.to_string();
    match (key, item) {
        ("src.watch.update", _) => Some(Act::Update(s)),
        ("src.watch.compare", _) => Some(Act::Compare(s)),
        ("src.watch.ignore", Item::Changed { stamp, .. }) => Some(Act::Ignore(s, stamp.hash.clone())),
        ("src.watch.locate", _) => Some(Act::Locate(s)),
        ("src.watch.dismiss", _) => Some(Act::Dismiss(s)),
        _ => None,
    }
}

/// Top edge of the strip: just under the ribbon's tab row and band.
pub(crate) fn strip_top() -> f32 {
    use ddc_ui::theme::{ribbon, space};
    ribbon::TAB_H + ribbon::BAND_H + space::SM
}

const BAR_ID: &str = "layout.v3d_bar";

/// Top edge below the 3D view-tool row when it is on screen, else under the view area, else the ribbon.
pub(crate) fn strip_anchor(canvas: Option<egui::Rect>, bar: Option<egui::Rect>) -> f32 {
    let sm = ddc_ui::theme::space::SM;
    match (bar, canvas) {
        (Some(b), _) => b.bottom() + sm,
        (None, Some(c)) => c.top() + sm,
        _ => strip_top(),
    }
}

/// Draws the strip and returns the button the user pressed this frame; changes nothing itself.
fn strip_ui(
    ctx: &egui::Context,
    cat: &ddc_ui::Catalog,
    source: &str,
    name: &str,
    item: &Item,
    more: usize,
    busy: bool,
    at: egui::Pos2,
) -> Option<Act> {
    use ddc_ui::theme::{layout, space};
    use ddc_ui::widgets::Button;
    let th = ddc_ui::theme::of(ctx);
    let width = layout::DIALOG_WIDE.min(ctx.screen_rect().width() - 2.0 * space::LG).max(240.0);
    let list = actions(item);
    let mut act = None;
    egui::Area::new(egui::Id::new("src_watch_strip"))
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(at)
        .order(ddc_ui::z::Z::Canvas.order())
        .show(ctx, |ui| {
            crate::ui_kit::banner::banner(ui, &th, Tone::Warning, |ui| {
                // the banner's margins and its icon come on top of this width
                let inner = width - 4.0 * space::MD - ddc_ui::theme::icon_size::SM as f32;
                // the banner lays its icon and content side by side: the rows stack in one column
                crate::ui_kit::column(ui, |ui| {
                    ui.set_width(inner);
                    ui.set_max_width(inner);
                    let text = match item {
                        Item::Changed { .. } => cat.tf("src.watch.changed", &[("name", name)]),
                        Item::Missing => cat.tf("src.watch.missing", &[("name", name)]),
                    };
                    // the text row (close glyph at the far right), then the actions wrap under it:
                    // three long labels do not fit one row of a narrow window
                    ui.horizontal(|ui| {
                        // the label gets a fixed cell so a long name is elided, never widening the strip
                        let closable = list.iter().any(|(k, _)| *k == "src.watch.dismiss");
                        let gap = ui.spacing().item_spacing.x;
                        let close_w = if closable { th.d().control + gap } else { 0.0 };
                        let label_w = (inner - close_w).max(0.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(label_w, th.d().control),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(label_w);
                                widgets::elided_label(ui, &text, th.font(Role::Body), th.sem().text_primary);
                            },
                        );
                        if closable && widgets::close_button(ui, &cat.t("src.watch.dismiss")).clicked() {
                            act = act_for("src.watch.dismiss", source, item);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (key, tone) in list.iter().filter(|(k, _)| *k != "src.watch.dismiss") {
                            let label = cat.t(key);
                            let r = if *tone == Tone::Accent {
                                let enabled = !(busy && *key == "src.watch.update");
                                crate::ui_kit::primary_button(ui, label, enabled).why_off("busy")
                            } else {
                                Button::quiet(&label).show(ui, &th)
                            };
                            if r.clicked() {
                                act = act_for(key, source, item);
                            }
                        }
                    });
                    if more > 0 {
                        ui.label(
                            th.rich(Role::Caption, &cat.tf("src.watch.more", &[("n", &more.to_string())]))
                                .color(th.sem().text_secondary),
                        );
                    }
                });
            });
        });
    act
}

/// The strip: first problem file, the rest as a count.
fn strip(a: &mut EditorApp, ctx: &egui::Context) {
    // a picture of the model is not a note to the person at the screen
    if crate::ai::render_off::capturing() {
        return;
    }
    let Some((source, item)) = a
        .src
        .watch
        .items
        .iter()
        .next()
        .map(|(s, i)| (s.clone(), i.clone()))
    else {
        return;
    };
    let more = a.src.watch.items.len() - 1;
    let name = name_of(a, &source);
    let busy = a.src.watch.update.is_some();
    // under the real ribbon: the view area of the last frame, else the nominal ribbon height
    let bar = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new(BAR_ID)));
    let top = strip_anchor(a.chrome.fold.canvas, bar);
    // centred over the view area, so the navigation cube in its corner stays clear
    let cx = a.chrome.fold.canvas.map_or_else(|| ctx.screen_rect().center().x, |c| c.center().x);
    let act = strip_ui(ctx, &a.sh.cat, &source, &name, &item, more, busy, egui::pos2(cx, top));
    match act {
        Some(Act::Update(s)) => update(a, &s),
        Some(Act::Compare(s)) => {
            a.src.source = Some(s);
            a.src.panel = true;
        }
        Some(Act::Ignore(s, hash)) => {
            let _ = a.ed.model.ignore_source_version(&s, &hash);
            a.src.watch.items.remove(&s);
            a.src.watch.known.remove(&s);
        }
        Some(Act::Locate(s)) => locate_dialog(a, &s),
        Some(Act::Dismiss(s)) => {
            a.src.watch.items.remove(&s);
        }
        None => {}
    }
}

/// "Locate": the user names the file; the same hash rebinds, another one is a change.
fn locate_dialog(a: &mut EditorApp, source: &str) {
    let Some(f) = a.ed.model.source_file(source).ok().flatten() else {
        return;
    };
    let mut d = crate::file_pick::Dlg::new().set_title(a.sh.cat.t("src.pick"));
    if let Some(n) = Path::new(&f.path).file_name() {
        d = d.set_file_name(n.to_string_lossy());
    }
    let source = source.to_string();
    d.pick_one(a, move |a, path| located(a, &source, &f, path));
}

fn located(a: &mut EditorApp, source: &str, f: &SourceFile, path: std::path::PathBuf) {
    let Ok(stamp) = FileStamp::of(&path) else {
        return;
    };
    let dir =
        a.ed.project
            .path()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
    let out = match judge(f, &stamp.hash, stamp.stat.mtime) {
        Verdict::Changed => Out::Changed {
            source: source.to_string(),
            path: path.clone(),
            stamp,
        },
        _ => Out::Moved {
            source: source.to_string(),
            path: path.clone(),
            stamp,
        },
    };
    if matches!(out, Out::Changed { .. }) {
        // keep the old path until the model is updated from the new file
        a.src.watch.known.remove(source);
    }
    apply(a, out, dir.as_deref());
}

/// Re-reads an IFC source on a worker; the merge runs on the UI thread as one undo step.
fn update(a: &mut EditorApp, source: &str) {
    let Some(Item::Changed { path, .. }) = a.src.watch.items.get(source).cloned() else {
        return;
    };
    reimport_ifc(a, &path, source);
}

/// A re-import the assistant asked for; the next frame starts it as Re-import does.
#[derive(Clone, Debug, PartialEq)]
pub struct ReimportOffer {
    pub path: PathBuf,
    pub source: String,
    /// The card item that removes what the file no longer has: it may apply only once this
    /// re-import has landed, and leaves the card if it does not.
    pub item: Option<u32>,
}

static OFFER: Mutex<Option<ReimportOffer>> = Mutex::new(None);

/// Called off the window's thread.
pub(crate) fn offer(o: ReimportOffer) {
    let old = OFFER.lock().unwrap_or_else(|e| e.into_inner()).replace(o);
    // a re-import nobody will start
    settled(old.and_then(|o| o.item), false);
}

/// `(card item, landed)` of finished re-imports, for the session that waits on them.
static SETTLED: Mutex<Vec<(u32, bool)>> = Mutex::new(Vec::new());

pub(crate) fn settled(item: Option<u32>, landed: bool) {
    if let Some(i) = item {
        SETTLED.lock().unwrap_or_else(|e| e.into_inner()).push((i, landed));
    }
}

pub(crate) fn take_settled() -> Vec<(u32, bool)> {
    std::mem::take(&mut *SETTLED.lock().unwrap_or_else(|e| e.into_inner()))
}

pub fn take_offer() -> Option<ReimportOffer> {
    OFFER.lock().unwrap_or_else(|e| e.into_inner()).take()
}

pub fn is_ifc(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ifc" | "ifczip"))
}

/// Starts the background read of `path` for the IFC source `source` (the source panel and the
/// strip both come here). The plan carries the file's hash and stat.
pub fn reimport_ifc(a: &mut EditorApp, path: &Path, source: &str) {
    if a.src.watch.update.is_some() {
        a.ed.status = Some(a.sh.cat.t("src.status.busy"));
        return;
    }
    a.src.assistant = None;
    let p = path.to_path_buf();
    let lang = crate::ui_lang().code();
    let job = Job::spawn("job.title.import", move |c: &Arc<crate::jobs::Progress>| {
        ddc_io::words::saying_in(lang, || ddc_io::ifc::plan_file(&p, c))
            .map(Arc::new)
            .map_err(|e| e.to_string())
    });
    a.src.watch.update = Some((job, source.to_string()));
}

fn poll_update(a: &mut EditorApp, ctx: &egui::Context) {
    let Some((job, _)) = &mut a.src.watch.update else {
        return;
    };
    match job.poll() {
        Poll::Running => ctx.request_repaint_after(Duration::from_millis(100)),
        Poll::Cancelled => {
            if let Some((job, source)) = a.src.watch.update.take() {
                a.src.settle(&source, false);
                if job.ctl.out_of_memory() {
                    crate::open::build::starved(a, &job.ctl);
                }
            }
        }
        Poll::Failed(e) => {
            if let Some((_, source)) = a.src.watch.update.take() {
                a.src.settle(&source, false);
            }
            a.ed.status = Some(a.sh.cat.tf("src.status.failed", &[("error", &e)]));
        }
        Poll::Done(pl) => {
            let Some((_, source)) = a.src.watch.update.take() else {
                return;
            };
            apply_update(a, pl, &source);
        }
    }
}

fn apply_update(a: &mut EditorApp, pl: Arc<ddc_io::ifc::Plan>, source: &str) {
    let policy = a.src.policy_for(source);
    let out: Arc<Mutex<Option<ddc_io::ifc::ImportReport>>> = Arc::default();
    let o = out.clone();
    let f = OpFn(Arc::new(move |m: &mut Model| {
        let r = ddc_io::ifc::commit_plan_with(m, &pl, policy)
            .map_err(|e| Error::Invalid(e.to_string()))?;
        if let Ok(mut g) = o.lock() {
            *g = Some(r);
        }
        Ok(())
    }));
    let ran = a.ed.run_op(f);
    a.src.settle(source, ran.is_ok());
    match ran {
        Ok(()) => {
            let r = out
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .unwrap_or_default();
            let name = name_of(a, source);
            let mut done = a.sh.cat.tf(
                "src.watch.done",
                &[
                    ("name", &name),
                    ("updated", &r.updated.to_string()),
                    ("kept", &r.kept_local.to_string()),
                    ("conflicts", &r.conflicts.to_string()),
                    ("locked", &r.locked.len().to_string()),
                ],
            );
            for line in ddc_io::words::saying_in(crate::ui_lang().code(), || r.arrived_and_left()) {
                done = format!("{done}; {line}");
            }
            a.ed.status = Some(done);
            // the notes of the reader (what it could not take over) stay readable, as after an import
            if let Some(path) = a.ed.model.source_info(source).ok().flatten().map(|i| std::path::PathBuf::from(i.path)) {
                crate::open::summary::show_ifc(a, &path, &r);
            }
            a.src.watch.items.remove(source);
            a.src.watch.known.remove(source);
            a.src.source = Some(source.to_string());
            if r.conflicts > 0 {
                a.src.conflicts = true;
            }
            crate::far_note::arrived(a);
        }
        Err(e) if e.to_string().contains(MASS_CHANGE) => {
            a.ed.status = Some(a.sh.cat.t("src.status.mass_change"));
        }
        Err(e) => {
            a.ed.status = Some(
                a.sh.cat
                    .tf("src.status.failed", &[("error", &e.in_words())]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::source::file::hash_bytes;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-o2-watch-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn row(path: &Path, bytes: &[u8]) -> SourceFile {
        let st = stat_of(path).unwrap();
        SourceFile {
            source: "ifc:A".into(),
            path: path.to_string_lossy().to_string(),
            content_hash: hash_bytes(bytes),
            size: st.size,
            mtime: st.mtime,
            imported_at: 1,
            ..Default::default()
        }
    }

    #[test]
    fn equal_stat_is_not_hashed() {
        let d = dir("stat");
        let p = d.join("a.ifc");
        std::fs::write(&p, b"one").unwrap();
        let f = row(&p, b"one");
        // a stop flag that fires on the first block would fail the check if it hashed
        assert_eq!(check_one(&f, None, None, &|| true), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn touched_but_equal_content_only_refreshes_the_stat() {
        let d = dir("touch");
        let p = d.join("a.ifc");
        std::fs::write(&p, b"one").unwrap();
        let mut f = row(&p, b"one");
        f.mtime -= 5000;
        match check_one(&f, None, None, &|| false) {
            Some(Out::Current { stat, .. }) => assert_eq!(stat, stat_of(&p).unwrap()),
            o => panic!("{o:?}"),
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn changed_content_is_reported_once() {
        let d = dir("chg");
        let p = d.join("a.ifc");
        std::fs::write(&p, b"one").unwrap();
        let f = row(&p, b"one");
        std::fs::write(&p, b"two!").unwrap();
        let Some(Out::Changed { path, stamp, .. }) = check_one(&f, None, None, &|| false) else {
            panic!("not changed")
        };
        // already judged: not hashed again while the stat stays
        let known = (path, stamp.stat);
        assert_eq!(check_one(&f, None, Some(&known), &|| true), None);
        // our own write is not a change
        let mut g = f.clone();
        g.written_hash = hash_bytes(b"two!");
        assert!(matches!(
            check_one(&g, None, None, &|| false),
            Some(Out::Current { .. })
        ));
        // an ignored version is not a change
        let mut h = f.clone();
        h.ignored_hash = hash_bytes(b"two!");
        assert!(matches!(
            check_one(&h, None, None, &|| false),
            Some(Out::Current { .. })
        ));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn moved_file_with_same_content_rebinds_and_a_missing_one_is_quiet() {
        let d = dir("mv");
        let proj = d.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let old = d.join("gone").join("House.ifc");
        let mut f = SourceFile {
            source: "ifc:A".into(),
            path: old.to_string_lossy().to_string(),
            content_hash: hash_bytes(b"x"),
            imported_at: 1,
            ..Default::default()
        };
        assert_eq!(
            check_one(&f, Some(&proj), None, &|| false),
            Some(Out::Missing {
                source: "ifc:A".into()
            })
        );
        std::fs::write(proj.join("House.ifc"), b"x").unwrap();
        assert!(matches!(
            check_one(&f, Some(&proj), None, &|| false),
            Some(Out::Moved { .. })
        ));
        std::fs::write(proj.join("House.ifc"), b"y").unwrap();
        assert!(matches!(
            check_one(&f, Some(&proj), None, &|| false),
            Some(Out::Changed { .. })
        ));
        f.path.clear();
        f.rel_path.clear();
        assert_eq!(
            check_one(&f, Some(&proj), None, &|| false),
            None,
            "memory import: nothing to watch"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    const EMPTY_IFC: &str = r"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');
FILE_NAME('empty.ifc','2026-11-27T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPROJECT('0YvctVUKr0kugbFTf53O9L',$,'Empty',$,$,$,$,(#7),#4);
#2=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#3=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);
#4=IFCUNITASSIGNMENT((#2,#3));
#5=IFCCARTESIANPOINT((0.,0.,0.));
#6=IFCAXIS2PLACEMENT3D(#5,$,$);
#7=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-05,#6,$);
#8=IFCLOCALPLACEMENT($,#6);
#9=IFCSITE('1YvctVUKr0kugbFTf53O9L',$,'Site',$,$,#8,$,$,.ELEMENT.,$,$,$,$,$);
#10=IFCLOCALPLACEMENT(#8,#6);
#11=IFCBUILDING('2YvctVUKr0kugbFTf53O9L',$,'Building',$,$,#10,$,$,.ELEMENT.,$,$,$);
#12=IFCLOCALPLACEMENT(#10,#6);
#13=IFCBUILDINGSTOREY('3YvctVUKr0kugbFTf53O9L',$,'Level 1',$,$,#12,$,$,.ELEMENT.,0.);
#14=IFCRELAGGREGATES('4YvctVUKr0kugbFTf53O9L',$,$,$,#1,(#9));
#15=IFCRELAGGREGATES('5YvctVUKr0kugbFTf53O9L',$,$,$,#9,(#11));
#16=IFCRELAGGREGATES('6YvctVUKr0kugbFTf53O9L',$,$,$,#11,(#13));
ENDSEC;
END-ISO-10303-21;";

    #[test]
    fn a_missing_source_nothing_came_from_is_not_reported() {
        // a project started from an IFC with only a site, building and storey
        let d = dir("empty_src");
        let p = d.join("empty.ifc");
        std::fs::write(&p, EMPTY_IFC).unwrap();
        let db = d.join("w.ddc");
        let _ = std::fs::remove_file(&db);
        let mut m = ddc_model::Model::open(db.to_str().unwrap()).unwrap();
        ddc_io::ifc::import_ifc_file(&mut m, &p).unwrap();
        let src = m.source_files().unwrap().remove(0);
        std::fs::remove_file(&p).unwrap();
        let empty = empty_sources(&m);
        assert_eq!(empty, vec![src.source.clone()]);
        let gone = check_one(&src, None, None, &|| false).expect("the file is gone");
        assert!(matches!(gone, Out::Missing { .. }));
        assert!(!worth_telling(&gone, &empty));
        let other = Out::Missing { source: "ifc:A".into() };
        assert!(worth_telling(&other, &empty), "a source elements came from is still reported");
    }

    #[test]
    fn ifc_extension() {
        assert!(is_ifc(Path::new("a/B.IFC")));
        assert!(is_ifc(Path::new("b.ifczip")));
        assert!(!is_ifc(Path::new("b.rvt")));
    }

    fn changed() -> Item {
        Item::Changed { path: PathBuf::from("a.ifc"), stamp: FileStamp { hash: "h1".into(), ..Default::default() } }
    }

    /// The assistant's re-import of a non-IFC source goes to its reader module as the panel's
    /// Re-import does, never into the IFC reader; without the module the status says so.
    #[test]
    fn an_offered_reimport_of_another_format_goes_to_its_reader_module() {
        let mut app = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, String::new());
        let o = |p: &str| ReimportOffer { path: p.into(), source: "s".into(), item: None };
        offer(o("dir/site.xyz"));
        start_offer(&mut app);
        assert!(app.src.watch.update.is_none(), "an .xyz is not read as IFC");
        assert_eq!(app.ed.status, Some(app.sh.cat.t("src.status.no_reader")));
        assert!(!app.src.keep_removed && !app.src.allow_mass, "the panel's options are the person's");
        offer(o("dir/missing.ifc"));
        start_offer(&mut app);
        assert!(app.src.watch.update.is_some(), "an IFC source still goes to the IFC reader");
    }

    #[test]
    fn the_strip_is_not_drawn_into_a_capture() {
        let mut app = EditorApp::new(crate::editor::Editor::new_in_memory().unwrap(), None, String::new());
        app.src.watch.items.insert("ifc:A".into(), Item::Missing);
        let drawn = |app: &mut EditorApp| {
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            for _ in 0..2 {
                ctx.run(egui::RawInput::default(), |c| strip(app, c));
            }
            ctx.memory(|m| m.area_rect(egui::Id::new("src_watch_strip")).is_some())
        };
        assert!(drawn(&mut app), "the strip shows on screen");
        let _on = crate::ai::render_off::CaptureGuard::on();
        assert!(!drawn(&mut app), "and not in a picture");
    }

    #[test]
    fn strip_has_one_primary_per_state() {
        for item in [changed(), Item::Missing] {
            let list = actions(&item);
            assert_eq!(list.iter().filter(|(_, t)| *t == Tone::Accent).count(), 1, "{list:?}");
        }
        assert_eq!(actions(&changed())[0], ("src.watch.update", Tone::Accent));
        assert_eq!(actions(&Item::Missing)[0], ("src.watch.locate", Tone::Accent));
    }

    #[test]
    fn strip_buttons_dispatch_the_same_actions() {
        let it = changed();
        assert_eq!(act_for("src.watch.update", "ifc:A", &it), Some(Act::Update("ifc:A".into())));
        assert_eq!(act_for("src.watch.compare", "ifc:A", &it), Some(Act::Compare("ifc:A".into())));
        assert_eq!(
            act_for("src.watch.ignore", "ifc:A", &it),
            Some(Act::Ignore("ifc:A".into(), "h1".into()))
        );
        let gone = Item::Missing;
        assert_eq!(act_for("src.watch.locate", "ifc:A", &gone), Some(Act::Locate("ifc:A".into())));
        assert_eq!(act_for("src.watch.dismiss", "ifc:A", &gone), Some(Act::Dismiss("ifc:A".into())));
        assert_eq!(act_for("src.watch.ignore", "ifc:A", &gone), None);
        for item in [changed(), Item::Missing] {
            for (key, _) in actions(&item) {
                assert!(act_for(key, "s", &item).is_some(), "{key} has an action");
            }
        }
    }

    fn warm() -> egui::Context {
        let ctx = egui::Context::default();
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        for _ in 0..2 {
            let _ = ctx.run(Default::default(), |c| {
                th.apply(c);
            });
        }
        ctx
    }

    #[test]
    fn strip_sits_below_the_view_tool_row() {
        let c = egui::Rect::from_min_max(egui::pos2(0.0, 120.0), egui::pos2(900.0, 700.0));
        let bar = egui::Rect::from_min_size(egui::pos2(8.0, 128.0), egui::vec2(220.0, 32.0));
        assert!(strip_anchor(Some(c), Some(bar)) >= bar.bottom());
        assert!(strip_anchor(Some(c), None) >= c.top());
        assert!(strip_anchor(None, None) >= strip_top());
    }

    #[test]
    fn strip_centred_on_the_view_area_clears_the_corner_cube() {
        let ctx = warm();
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 800.0));
        let canvas_cx = 450.0; // the view area leaves the right-hand panel out
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let _ = ctx.run(input, |c| {
                strip_ui(c, &cat, "ifc:A", "a.ifc", &Item::Missing, 0, false, egui::pos2(canvas_cx, 200.0));
            });
        }
        let r = ctx.memory(|m| m.area_rect(egui::Id::new("src_watch_strip"))).expect("strip shown");
        assert!((r.center().x - canvas_cx).abs() < 1.0, "centred on the view area, not the window");
    }

    #[test]
    fn idle_strip_renders_en_ru_and_clicks_nothing() {
        let ctx = warm();
        let long = "A very long source file name that would not fit a narrow window at all.ifc";
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            for w in [1280.0_f32, 640.0] {
                for (item, more, busy) in [(changed(), 0, false), (changed(), 3, true), (Item::Missing, 2, false)] {
                    for _ in 0..2 {
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, 800.0))),
                            ..Default::default()
                        };
                        let mut out = Some(Act::Dismiss("x".into()));
                        let _ = ctx.run(input, |c| out = strip_ui(c, &cat, "ifc:A", long, &item, more, busy, egui::pos2(w / 2.0, strip_top())));
                        assert_eq!(out, None, "no action without the user");
                    }
                    let r = ctx
                        .memory(|m| m.area_rect(egui::Id::new("src_watch_strip")))
                        .expect("strip shown");
                    assert!(r.width() <= w, "strip {} wider than screen {w}", r.width());
                    assert!(r.min.y >= strip_top() - 1.0);
                }
            }
        }
    }

    #[test]
    fn strip_uses_no_raw_widgets() {
        let src = include_str!("source_watch.rs");
        let prod = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        for raw in ["ui.button(", "egui::Button::new", "ui.add_enabled(", "ui.small_button(", "Frame::popup", "ui.weak("] {
            assert!(!prod.contains(raw), "raw widget {raw} in the source strip");
        }
    }
}
