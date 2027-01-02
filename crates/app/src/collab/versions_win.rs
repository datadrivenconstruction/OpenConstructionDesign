// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Version history window (`file.versions`): the versions each save keeps beside the project
//! (`ddc_model::versions`), with time, size and element counts. Two marked versions, or one
//! version and the open model, go to the compare window; Restore asks first. The assistant's
//! `list_versions` reads `listing`, its `restore_version` opens the same confirmation.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use crate::ui_kit::GridExt as _;
use std::path::{Path, PathBuf};

use ddc_model::versions::{self, Keep, Version};
use ddc_ui::notify::Level;
use web_time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::job::{working_body, Job, Polled};
use super::{diff_view, elided, kind_label, work_dir};
use crate::shell::recover_win::fmt_time;
use crate::shell::EditorApp;
use crate::ui_kit as kit;

/// One kept version with its element counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub version: Version,
    /// Rows by table (`ddc_model::table_rows`); empty when the file could not be read.
    pub tables: Vec<(String, u64)>,
}

impl Listed {
    /// The id the assistant names a version by: when it was kept, unique per project.
    pub fn id(&self) -> i64 {
        self.version.at_ms
    }
}

/// The kept versions of `project`, newest first, with their counts: what the window lists and
/// what `list_versions` answers.
pub fn listing(project: &Path) -> Result<Vec<Listed>, String> {
    listing_from(project, &[])
}

/// As [`listing`], taking the counts of `known` rows for the same file: a large project is
/// counted once per version, not on every save.
fn listing_from(project: &Path, known: &[Listed]) -> Result<Vec<Listed>, String> {
    let all = versions::list(project).map_err(|e| e.to_string())?;
    Ok(all
        .into_iter()
        .map(|v| {
            let same = known.iter().find(|k| k.version == v);
            let tables = match same {
                Some(k) => k.tables.clone(),
                None => ddc_model::table_rows(&v.path).unwrap_or_default(),
            };
            Listed { version: v, tables }
        })
        .collect())
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub fn time_text(at_ms: i64) -> String {
    let ms = u64::try_from(at_ms).unwrap_or(0);
    fmt_time(UNIX_EPOCH + Duration::from_millis(ms))
}

/// After a successful save of `path`: keep it as a version. A failure never fails the save.
pub(crate) fn after_save(path: &Path) {
    if let Err(e) = versions::record(path, now_ms(), &Keep::default()) {
        eprintln!("versions of {}: {e}", path.display());
    }
}

/// Why no version can be kept or restored in the project folder, in the catalog language.
fn folder_blocked(a: &EditorApp, project: &Path) -> Option<String> {
    use std::io::ErrorKind as K;
    let e = versions::probe(project)?;
    let dir = versions::versions_dir(project).display().to_string();
    let c = &a.sh.cat;
    Some(match e.kind() {
        K::PermissionDenied | K::ReadOnlyFilesystem => c.tf("versions.why.read_only", &[("folder", &dir)]),
        K::StorageFull => c.tf("versions.why.full", &[("folder", &dir)]),
        _ => c.tf("versions.why.io", &[("folder", &dir), ("e", &e.in_words())]),
    })
}

/// Why Restore is off right now; `None` when it can run.
pub(crate) fn restore_blocked(a: &EditorApp) -> Option<String> {
    state_blocked(a).or_else(|| folder_blocked(a, a.ed.project.path()?))
}

/// The reasons that need no look at the disk.
fn state_blocked(a: &EditorApp) -> Option<String> {
    let c = &a.sh.cat;
    if a.ed.project.path().is_none() {
        return Some(c.t("versions.why.no_file"));
    }
    if a.ed.project.read_only() {
        return Some(c.t("versions.why.opened_read_only"));
    }
    if a.project_ui.busy() {
        return Some(c.t("versions.why.busy"));
    }
    if crate::project_ui::unsaved(a).any() {
        return Some(c.t("versions.why.unsaved"));
    }
    None
}

/// Puts `version` back as the project file and reopens it. The current file is kept as a
/// version first. The one path for the window's button and the assistant's request.
pub(crate) fn restore_now(a: &mut EditorApp, version: &Path) -> Result<Version, String> {
    if let Some(why) = restore_blocked(a) {
        return Err(why);
    }
    let Some(project) = a.ed.project.path().map(Path::to_path_buf) else {
        return Err(a.sh.cat.t("versions.why.no_file"));
    };
    let kept = versions::restore(&project, version, now_ms(), &Keep::default())
        .map_err(|e| a.sh.cat.tf("versions.restore_failed", &[("e", &e.in_words())]))?;
    crate::project_ui::request_open(a, project);
    Ok(kept)
}

/// The assistant asks to restore `version`: the window opens with the confirmation.
pub(crate) fn ask_restore(a: &mut EditorApp, version: PathBuf) {
    let w = &mut a.collab.versions;
    w.open = true;
    w.ask = Some(version);
}

type Rows = Result<Vec<Listed>, String>;

/// Width of the element counts: the row keeps room for the time and both buttons in any
/// language; the whole list is in the hover text.
const COUNTS_W: f32 = 160.0;

#[derive(Default)]
pub struct VersionsWin {
    open: bool,
    /// The project the rows belong to, and when its folder was last looked at.
    of: Option<PathBuf>,
    stamp: Option<SystemTime>,
    looked: Option<Instant>,
    job: Option<Job<Rows>>,
    rows: Vec<Listed>,
    failed: Option<String>,
    /// Ids marked to compare, at most two.
    marked: Vec<i64>,
    confirm: Option<Version>,
    ask: Option<PathBuf>,
    /// Why the folder takes no versions, looked at most once a second (the look writes a file).
    folder: Option<String>,
    /// Name and message of the next named version.
    name: String,
    message: String,
}

/// Who keeps a named version: the account name of this computer, empty when unknown.
pub fn author() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
}

/// Keeps the saved project as a named version. The one path for the window and its tests.
pub(crate) fn keep_named(a: &EditorApp, name: &str, message: &str) -> Result<Version, String> {
    if let Some(why) = state_blocked(a) {
        return Err(why);
    }
    let Some(project) = a.ed.project.path() else {
        return Err(a.sh.cat.t("versions.why.no_file"));
    };
    let note = versions::Note { name: name.into(), author: author(), message: message.into() };
    versions::snapshot(project, now_ms(), &note, &Keep::default())
        .map_err(|e| a.sh.cat.tf("versions.name_failed", &[("e", &e.in_words())]))
}

pub fn start(a: &mut EditorApp) {
    let w = &mut a.collab.versions;
    w.open = true;
    w.of = None;
}

/// Reads the list on this thread (tests and layout probes: no worker to wait for).
#[cfg(test)]
pub(crate) fn load_now(a: &mut EditorApp) {
    let Some(p) = a.ed.project.path().map(Path::to_path_buf) else { return };
    let w = &mut a.collab.versions;
    w.stamp = folder_stamp(&p);
    w.looked = Some(Instant::now());
    w.rows = listing(&p).unwrap_or_default();
    w.folder = None;
    w.of = Some(p);
    w.job = None;
}

fn folder_stamp(project: &Path) -> Option<SystemTime> {
    std::fs::metadata(versions::versions_dir(project)).and_then(|m| ddc_model::wtime::modified(&m)).ok()
}

/// Reads the list again when the project changed or a save added a version.
fn refresh(w: &mut VersionsWin, a: &EditorApp) {
    let Some(p) = a.ed.project.path() else {
        *w = VersionsWin { open: w.open, ask: w.ask.take(), ..VersionsWin::default() };
        return;
    };
    let due = w.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1));
    if w.of.as_deref() == Some(p) && !due {
        return;
    }
    w.looked = Some(Instant::now());
    w.folder = folder_blocked(a, p);
    let stamp = folder_stamp(p);
    if w.of.as_deref() == Some(p) && stamp == w.stamp {
        return;
    }
    if w.of.as_deref() != Some(p) {
        w.marked.clear();
        w.confirm = None;
        w.rows.clear();
    }
    w.of = Some(p.to_path_buf());
    w.stamp = stamp;
    let src = p.to_path_buf();
    let known = w.rows.clone();
    w.job = Some(Job::spawn(work_dir("ver"), move |c| (!c.is_set()).then(|| listing_from(&src, &known))));
}

fn poll(w: &mut VersionsWin, ctx: &egui::Context) {
    let Some(job) = &mut w.job else { return };
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    let got = match job.poll() {
        Polled::Pending => return,
        Polled::Done(r) => r,
        Polled::Lost => Err(crate::jobs::internal_error()),
    };
    w.job = None;
    match got {
        Ok(rows) => {
            w.marked.retain(|id| rows.iter().any(|r| r.id() == *id));
            w.rows = rows;
            w.failed = None;
        }
        Err(e) => w.failed = Some(e),
    }
}

/// `wall 12 · door 3 · …`, the most numerous first.
fn counts_text(a: &EditorApp, t: &[(String, u64)]) -> String {
    let mut t: Vec<&(String, u64)> = t.iter().collect();
    t.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
    t.iter()
        .map(|(n, k)| format!("{} {k}", kind_label(a, n)))
        .collect::<Vec<_>>()
        .join(" · ")
}

#[derive(Default)]
struct Acts {
    with_model: Option<PathBuf>,
    pair: Option<(PathBuf, PathBuf)>,
    restore: Option<Version>,
    named: bool,
    close: bool,
}

fn body(ui: &mut egui::Ui, a: &EditorApp, w: &mut VersionsWin) -> Acts {
    let c = &a.sh.cat;
    let mut acts = Acts::default();
    let Some(project) = a.ed.project.path() else {
        ui.label(c.t("versions.why.no_file"));
        kit::dialog_footer(ui, |ui| acts.close = kit::cancel_button(ui, c.t("versions.close")).clicked());
        return acts;
    };
    elided(ui, &c.tf("versions.where", &[("folder", &versions::versions_dir(project).display().to_string())]));
    if let Some(why) = &w.folder {
        ui.colored_label(a.sh.theme.c("warning"), why.as_str());
    }
    if let Some(e) = &w.failed {
        ui.colored_label(a.sh.theme.c("warning"), c.tf("versions.list_failed", &[("e", e)]));
    }
    if let (Some(job), true) = (&w.job, w.rows.is_empty()) {
        working_body(ui, c, &c.t("versions.reading"), job.elapsed());
    } else if w.rows.is_empty() {
        ui.label(c.t("versions.empty"));
    }
    let restore_why = state_blocked(a).or_else(|| w.folder.clone());
    let weak = a.sh.theme.c("text.secondary");
    // the button first, from the right: it keeps its whole text, the fields share what is left
    ui.horizontal(|ui| {
        ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
            let why = restore_why
                .clone()
                .or_else(|| w.name.trim().is_empty().then(|| c.t("versions.why.no_name")));
            let tip = c.t("versions.hint.keep_named");
            if kit::primary_click_tip(ui, c.t("versions.keep_named"), why.as_deref(), &tip) {
                acts.named = true;
            }
            let gap = ui.spacing().item_spacing.x;
            let rest = (ui.available_width() - gap).max(160.0);
            ui.add(
                egui::TextEdit::singleline(&mut w.message)
                    .hint_text(c.t("versions.message_hint"))
                    .char_limit(versions::MESSAGE_MAX)
                    .desired_width(rest * 0.6 - gap),
            );
            ui.add(
                egui::TextEdit::singleline(&mut w.name)
                    .hint_text(c.t("versions.name_hint"))
                    .char_limit(versions::NAME_MAX)
                    .desired_width(rest * 0.4 - gap),
            );
        });
    });
    egui::ScrollArea::vertical()
        .id_salt("ddc.versions.rows")
        .max_height(360.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("ddc.versions.grid").num_columns(4).striped(true).show_sided(ui, "ddc.versions.grid", |ui| {
                for (i, r) in w.rows.iter().enumerate() {
                    let id = r.id();
                    let mut on = w.marked.contains(&id);
                    let when = time_text(id);
                    let when = if i == 0 { c.tf("versions.newest", &[("time", &when)]) } else { when };
                    let when = match &r.version.note {
                        Some(n) => format!("{} \u{2014} {when}", n.name),
                        None => when,
                    };
                    // the whole time: a grid cell is as wide as last frame's, which would cut it
                    let th = &a.sh.theme;
                    let cw = ddc_ui::widgets::checkbox_width(ui, th, &when);
                    let size = egui::vec2(cw, ui.spacing().interact_size.y);
                    let lay = egui::Layout::left_to_right(egui::Align::Center);
                    let mark = ui
                        .allocate_ui_with_layout(size, lay, |ui| ddc_ui::widgets::checkbox(ui, th, &mut on, &when))
                        .inner
                        .on_hover_text(match &r.version.note {
                            Some(n) => c.tf(
                                "versions.hint.named",
                                &[("name", &n.name), ("author", &n.author), ("message", &n.message)],
                            ),
                            None => c.t("versions.hint.mark"),
                        });
                    if mark.changed() {
                        w.marked.retain(|m| *m != id);
                        if on {
                            w.marked.push(id);
                            if w.marked.len() > 2 {
                                w.marked.remove(0);
                            }
                        }
                    }
                    ui.colored_label(weak, kit::fmt_size(c, r.version.bytes));
                    let counts = counts_text(a, &r.tables);
                    ui.scope(|ui| {
                        ui.set_max_width(COUNTS_W);
                        if counts.is_empty() {
                            ui.colored_label(weak, c.t("versions.no_elements"));
                        } else {
                            elided(ui, &counts);
                        }
                    });
                    ui.horizontal(|ui| {
                        if kit::secondary_button(ui, c.t("versions.compare_model"))
                            .on_hover_text(c.t("versions.hint.compare_model"))
                            .clicked()
                        {
                            acts.with_model = Some(r.version.path.clone());
                        }
                        let b = kit::danger_button(ui, c.t("versions.restore_ask"), restore_why.is_none()).why_text(restore_why.as_deref().unwrap_or_default());
                        match &restore_why {
                            Some(why) => {
                                b.why_hover(why.as_str());
                            }
                            None => {
                                if b.on_hover_text(c.t("versions.hint.restore")).clicked() {
                                    acts.restore = Some(r.version.clone());
                                }
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        });
    let two = pair_of(w);
    let pair_why = if two.is_none() { Some(c.t("versions.why.mark_two")) } else { None };
    kit::dialog_footer(ui, |ui| {
        if kit::primary_action(ui, c.t("versions.compare_two"), pair_why.as_deref()) {
            acts.pair = two;
        }
        acts.close = kit::cancel_button(ui, c.t("versions.close")).clicked();
    });
    acts
}

/// The two marked versions as (newer, older).
fn pair_of(w: &VersionsWin) -> Option<(PathBuf, PathBuf)> {
    let [x, y] = w.marked[..] else { return None };
    let find = |id: i64| w.rows.iter().find(|r| r.id() == id);
    let (x, y) = (find(x)?, find(y)?);
    let (n, o) = if x.id() >= y.id() { (x, y) } else { (y, x) };
    Some((n.version.path.clone(), o.version.path.clone()))
}

fn confirm(ui: &mut egui::Ui, a: &EditorApp, v: &Version, folder: Option<&String>) -> Option<bool> {
    let c = &a.sh.cat;
    ui.label(c.tf("versions.confirm.body", &[("time", &time_text(v.at_ms))]));
    let why = state_blocked(a).or_else(|| folder.cloned());
    if let Some(w) = &why {
        ui.colored_label(a.sh.theme.c("warning"), w.as_str());
    }
    let mut out = None;
    kit::dialog_footer(ui, |ui| {
        if kit::confirm_danger_button(ui, c.t("versions.restore"), why.is_none()).why_text(why.as_deref().unwrap_or_default()).clicked() {
            out = Some(true);
        }
        if kit::cancel_button(ui, c.t("versions.cancel")).clicked() {
            out = Some(false);
        }
    });
    out
}

pub(super) fn frame(w: &mut VersionsWin, diff: &mut diff_view::DiffWin, a: &mut EditorApp, ctx: &egui::Context) {
    if !w.open {
        return;
    }
    refresh(w, a);
    poll(w, ctx);
    if let Some(p) = w.ask.take() {
        match w.rows.iter().find(|r| r.version.path == p) {
            Some(r) => w.confirm = Some(r.version.clone()),
            None if w.job.is_some() => w.ask = Some(p),
            // kept after the list was read: the folder has the last word
            None => {
                let on_disk = a.ed.project.path().and_then(|pp| versions::list(pp).ok());
                match on_disk.and_then(|l| l.into_iter().find(|v| v.path == p)) {
                    Some(v) => w.confirm = Some(v),
                    None => a.sh.toasts.push(Level::Warning, a.sh.cat.t("versions.not_found"), None),
                }
            }
        }
    }
    let title = a.sh.cat.t("versions.title");
    let mut open = true;
    let mut acts = Acts::default();
    // the restore question stands in for the list until it is answered
    if w.confirm.is_none() {
        kit::Dialog::new("collab.versions", title.as_str(), kit::DialogSize::Wide)
            .id(egui::Id::new("ddc_versions"))
            .open(&mut open)
            .show(ctx, |ui| acts = body(ui, a, w));
    }
    if let Some(v) = acts.restore {
        w.confirm = Some(v);
    }
    if let Some(v) = w.confirm.clone() {
        let mut keep = true;
        let mut answer = None;
        let t = a.sh.cat.t("versions.confirm.title");
        kit::Dialog::new("collab.versions.confirm", t.as_str(), kit::DialogSize::Confirm)
            .id(egui::Id::new("ddc_versions_confirm"))
            .open(&mut keep)
            .show(ctx, |ui| answer = confirm(ui, a, &v, w.folder.as_ref()));
        if !keep || answer == Some(false) {
            w.confirm = None;
        } else if answer == Some(true) {
            w.confirm = None;
            match restore_now(a, &v.path) {
                Ok(_) => {
                    let msg = a.sh.cat.tf("versions.restored", &[("time", &time_text(v.at_ms))]);
                    a.sh.toasts.push(Level::Success, msg, None);
                    w.of = None;
                }
                Err(e) => a.sh.toasts.push(Level::Warning, e, None),
            }
        }
    }
    if acts.named {
        match keep_named(a, &w.name, &w.message) {
            Ok(v) => {
                let n = v.note.map(|n| n.name).unwrap_or_default();
                a.sh.toasts.push(Level::Success, a.sh.cat.tf("versions.named", &[("name", &n)]), None);
                w.name.clear();
                w.message.clear();
                w.of = None;
            }
            Err(e) => a.sh.toasts.push(Level::Warning, e, None),
        }
    }
    if let Some(p) = acts.with_model {
        diff_view::ask_version(diff, p, None);
    }
    if let Some((n, o)) = acts.pair {
        diff_view::ask_version(diff, n, Some(o));
    }
    if !open || acts.close {
        w.open = false;
        w.confirm = None;
    }
}

/// Picture scripts (`versions-demo list|named|compare|ghosts`): a saved project with a removed,
/// an added and a moved wall since its named version, opened in the editor. Desktop only: the
/// browser build has no project folder to keep versions in.
#[cfg(target_arch = "wasm32")]
pub fn demo(_a: &mut EditorApp, _what: &str) -> Result<(), String> {
    Err("versions-demo needs a project folder: desktop only".into())
}

/// As above, on the desktop.
#[cfg(not(target_arch = "wasm32"))]
pub fn demo(a: &mut EditorApp, what: &str) -> Result<(), String> {
    use ddc_model::{LayerSpec, Model, WallSpec};
    if !matches!(what, "list" | "named" | "compare" | "ghosts") {
        return Err("versions-demo list|named|compare|ghosts".into());
    }
    let e = |x: ddc_model::Error| x.to_string();
    let dir = std::env::temp_dir().join(format!("ddc-shot-versions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
    let p = dir.join("house.ddc");
    let mut m = Model::open(dir.join("work.ddc").to_str().unwrap_or_default()).map_err(e)?;
    let level = m.add_level("L1", 0.0).map_err(e)?;
    let t = m.add_wall_type("brick", &[LayerSpec { material: "brick".into(), thickness: 0.24 }]).map_err(e)?;
    let wall = |m: &mut Model, a: (f64, f64), b: (f64, f64)| {
        m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None })
    };
    let ring = [(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)];
    let mut ids = vec![];
    for i in 0..4 {
        ids.push(wall(&mut m, ring[i], ring[(i + 1) % 4]).map_err(e)?);
    }
    let inner = wall(&mut m, (6.0, 0.0), (6.0, 8.0)).map_err(e)?;
    let save = |m: &Model| m.save_project_to(&p, &mut |_, _| Ok(())).map_err(e);
    save(&m)?;
    let t0 = now_ms() - 3 * 3_600_000;
    let note = versions::Note { name: "Issued for tender".into(), author: "A. Author".into(), message: "Ground floor walls".into() };
    let tender = versions::snapshot(&p, t0, &note, &Keep::default()).map_err(e)?;
    // added before the removal, so the new wall does not take the removed one's id
    wall(&mut m, (0.0, 4.0), (12.0, 4.0)).map_err(e)?;
    m.delete_wall(inner).map_err(e)?;
    m.set_wall_bulge(ids[0], 0.15).map_err(e)?;
    save(&m)?;
    versions::record(&p, t0 + 3_600_000, &Keep::default()).map_err(e)?;
    drop(m);
    a.ed.open_project(&p).map_err(|x| x.to_string())?;
    start(a);
    match what {
        "named" => a.collab.versions.name = "Design freeze".into(),
        "compare" | "ghosts" => {
            a.collab.versions.open = false;
            a.collab.diff.ghost_on_open = what == "ghosts";
            diff_view::ask_version(&mut a.collab.diff, tender.path, None);
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
