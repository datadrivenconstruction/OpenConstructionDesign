// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Data utilities: glTF export, project information with coordinates, purge unused;
//! DXF export of the edited drawing.
//! Model edits go through `Editor::run_op`: one window action = one undo step.

use crate::fault::Said as _;
use crate::off_why::Why as _;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_model::{GeoEdit, Model, ProjectInfo, PurgeItem, SiteProps};
use ddc_ui::theme::Role;
use ddc_ui::widgets::form::Form;
use ddc_ui::{widgets, Lang};

use crate::editor::{Editor, OpFn};
use crate::jobs::{Job, Poll, Progress, CANCELLED};
use crate::shell::EditorApp;
use crate::ui_kit;
use crate::units::Units;
use crate::unsaved::{self, Choice, Switch};

/// Whole dialog sizes, in control heights (the theme's density decides the pixels).
const LIST_HEIGHT: f32 = 11.0;

#[derive(Default)]
pub struct State {
    pub(crate) purge: Option<Vec<(PurgeItem, bool)>>,
    plan: Option<PlanMemo>,
    /// STL/OBJ export options, while the dialog is up.
    pub mesh: Option<crate::mesh_io::Dlg>,
    /// The running DWG export of the sheets, while its window is up.
    pub dwg: Option<crate::dwg_export::Run>,
    /// Which text documents to save, while the question is up.
    pub docs: Option<crate::doc_export::Dlg>,
}

/// The purge plan size for one model state and one set of ticks.
struct PlanMemo {
    key: ((u64, u64), Vec<(&'static str, i64)>),
    n: usize,
}

struct InfoBuf {
    info: ProjectInfo,
    site: SiteProps,
    /// Locale of the drawings and schedules; None — the interface language.
    doc_lang: Option<String>,
    /// Length unit of the exchange files; None: the metre.
    length_unit: Option<String>,
    /// The close question is open; the typed values stay until it is answered.
    asking: bool,
    /// The question was drawn before this frame (its opening Esc is not an answer).
    asked_before: bool,
    /// Stored values at a model revision: the per-frame draft check reads the model once.
    seen: Option<((u64, u64), ProjectInfo, SiteProps, Option<String>)>,
    /// Size of the company logo at a model revision, for the line under the fields.
    logo: Option<((u64, u64), Option<(u32, u32)>)>,
}

thread_local! {
    /// The open Project information window: its typed values are a draft until applied, so
    /// Close, New and Open ask about them through `project_ui::drafts`.
    static INFO: RefCell<Option<InfoBuf>> = const { RefCell::new(None) };
}

thread_local! {
    /// The country picked in the open window; None: not touched.
    static COUNTRY: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn picked_country() -> Option<String> {
    COUNTRY.with(|c| c.borrow().clone())
}

/// The country picked in the window is not the project's.
fn country_changed(m: &Model) -> bool {
    picked_country().is_some_and(|c| c != m.project_country().unwrap_or_default())
}

fn with_info<R>(f: impl FnOnce(&mut Option<InfoBuf>) -> R) -> R {
    INFO.with(|s| f(&mut s.borrow_mut()))
}

pub(crate) fn info_open() -> bool {
    with_info(|s| s.is_some())
}

/// The window holds typed values the model lacks (reads the model; for the question's list).
pub(crate) fn info_draft(m: &Model) -> bool {
    INFO.with(|s| {
        let Ok(s) = s.try_borrow() else { return false };
        s.as_ref().is_some_and(|draft| info_changed(m, draft))
    })
}

/// `info_draft` asked every frame: the stored values are read once per `Editor::cache_key`.
pub(crate) fn info_draft_at(m: &Model, key: (u64, u64)) -> bool {
    INFO.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return false };
        let Some(draft) = s.as_mut() else { return false };
        if draft.seen.as_ref().map(|x| x.0) != Some(key) {
            let info = m.project_info().unwrap_or_default().trimmed();
            let lang = m.document_lang().unwrap_or_default();
            draft.seen = Some((key, info, m.site().unwrap_or_default(), lang));
        }
        let Some((_, info, site, lang)) = draft.seen.as_ref() else { return false };
        draft.info.trimmed() != *info || draft.site != *site || draft.doc_lang != *lang || unit_changed(m, &draft.length_unit) || country_changed(m)
    })
}

/// Discard on the project question: the window and its typed values go.
pub(crate) fn discard_drafts() {
    with_info(|s| *s = None);
}

/// Save on the project question: applies the typed values in one step as Apply does. A refusal
/// keeps the window with everything typed and its question closed.
pub(crate) fn save_drafts(ed: &mut Editor) -> bool {
    let Some(mut draft) = with_info(Option::take) else {
        return true;
    };
    if !info_changed(&ed.model, &draft) || apply_info(ed, &draft).is_ok() {
        return true;
    }
    (draft.asking, draft.asked_before) = (false, false);
    with_info(|s| *s = Some(draft));
    false
}

/// A new model (open, new, snapshot restore): typed values of the old one must not carry over.
pub(crate) fn on_model_reset() {
    with_info(|s| *s = None);
}

// below the draft functions: the drafts contract scans production code up to the first
// test-only item
#[cfg(test)]
thread_local! {
    static PLAN_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Opens the window with the stored values and the project name changed.
#[cfg(test)]
pub(crate) fn seed_draft_for_test(ed: &Editor) {
    COUNTRY.with(|c| c.replace(None));
    let m = &ed.model;
    let mut info = m.project_info().unwrap_or_default();
    info.name = "Zz Info".into();
    let site = m.site().unwrap_or_default();
    let draft = InfoBuf {
        info,
        site,
        doc_lang: m.document_lang().unwrap_or_default(),
        length_unit: m.project_length_unit().unwrap_or_default(),
        asking: false,
        asked_before: false,
        seen: None,
        logo: None,
    };
    with_info(|s| *s = Some(draft));
}

/// Site limit as `Model::set_site` checks it; lengths are metres in the model.
const SITE_LIMIT: f64 = 1e9;

/// Site rows: key, value, plain (step, decimals) or `None` for a length in project units, limit.
type SiteRow<'a> = (&'static str, &'a mut f64, Option<(f64, usize)>, f64);

/// Keys of the site rows, in their order.
const SITE_KEYS: [&str; 7] = ["north", "east", "northing", "elevation", "lat", "lon", "scale"];

/// Text rows of the coordinate system: key, value.
fn crs_rows(s: &mut SiteProps) -> [(&'static str, &mut String); 3] {
    [("crs_code", &mut s.crs_code), ("crs_name", &mut s.crs_name), ("crs_vertical", &mut s.crs_vertical)]
}

fn site_rows(s: &mut SiteProps) -> [SiteRow<'_>; 7] {
    [
        ("north", &mut s.north_deg, Some((0.1, 2)), SITE_LIMIT),
        ("east", &mut s.base.0, None, SITE_LIMIT),
        ("northing", &mut s.base.1, None, SITE_LIMIT),
        ("elevation", &mut s.base.2, None, SITE_LIMIT),
        ("lat", &mut s.latitude, Some((0.0001, 6)), 90.0),
        ("lon", &mut s.longitude, Some((0.0001, 6)), 180.0),
        ("scale", &mut s.scale, Some((0.000_001, 8)), 1e6),
    ]
}

/// Unit column of a site length: millimetres in metric, none in imperial (the text has ' and ").
fn site_len_unit(u: Units, ru: bool) -> &'static str {
    match u {
        Units::Metric => crate::tr_str(ru, "unit_fmt.unit.mm"),
        Units::Imperial => "",
    }
}

/// The typed values differ from the model (what Apply would write).
fn info_changed(m: &Model, b: &InfoBuf) -> bool {
    b.info.trimmed() != m.project_info().unwrap_or_default().trimmed()
        || b.site != m.site().unwrap_or_default()
        || b.doc_lang != m.document_lang().unwrap_or_default()
        || unit_changed(m, &b.length_unit)
        || country_changed(m)
}

pub fn register(a: &mut EditorApp) {
    a.register_command("data.export_gltf", |a| export_gltf_with(a, None));
    a.register_command("data.export_render_scene", |a| export_gltf_with(a, Some(false)));
    a.register_command("data.export_render_scene_instanced", |a| export_gltf_with(a, Some(true)));
    crate::mesh_io::register(a);
    crate::dwg_export::register(a);
    crate::energy_export::register(a);
    crate::doc_export::register(a);
    a.register_command("mgr.project_info", open_info);
    a.register_command("mgr.coords", open_info);
    a.register_command("mgr.purge", open_purge);
}

fn status(a: &mut EditorApp, key: &str, args: &[(&str, &str)]) {
    a.ed.status = Some(a.sh.cat.tf(key, args));
}

/// File name from a project name: no path separators or characters the file system refuses.
pub(crate) fn safe_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_end_matches('.').trim_end();
    if s.is_empty() {
        "model".to_string()
    } else {
        s.to_string()
    }
}

/// Appends `.glb` unless it is there: a typed `Haus 7.2` must not lose its `.2`.
fn glb_path(p: PathBuf) -> PathBuf {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")) {
        return p;
    }
    let mut s = p.into_os_string();
    s.push(".glb");
    s.into()
}

/// `render`: the file holds what the 3D view shows (not linked models or clash colours), with its
/// camera and sun. `Some(true)` also
/// writes repeated parts as GPU instances (their names and ids move into the instanced node's
/// `extras.instances`); a program without that extension cannot open such a file.
fn export_gltf_with(a: &mut EditorApp, render: Option<bool>) {
    let view = render.map(|_| crate::gltf_export::RenderView::of(a));
    let opts = ddc_io::gltf::Options { gpu_instancing: render == Some(true) };
    let name =
        a.ed.model
            .project_info()
            .map(|p| p.name)
            .unwrap_or_default();
    let stem = safe_stem(&name);
    let web = crate::web_files::in_browser();
    let path = if web {
        PathBuf::from(format!("{stem}.glb"))
    } else {
        let Some(p) = crate::file_pick::Dlg::new()
            .set_title(a.sh.cat.t(if render.is_some() { "data_export.render_scene.title" } else { "data_export.gltf.title" }))
            .add_filter("glTF", &["glb"])
            .set_file_name(format!("{stem}.glb"))
            .save_file()
        else {
            return;
        };
        glb_path(p)
    };
    let title = if name.is_empty() { stem.clone() } else { name };
    if web {
        return web_gltf(a, path, title, view, opts);
    }
    // every level's bodies are built on a worker: the window stays live, Esc stops it
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let to = path.clone();
    crate::export_job::start(
        a,
        file,
        move |ed, c| {
            let shown = view.as_ref().map(|v| v.shown.clone());
            let mut e = crate::gltf_export::build_shown(ed, &title, shown, Some(c))?;
            if e.gltf.nodes.is_empty() {
                return Err(String::new());
            }
            if let Some(v) = &view {
                crate::gltf_export::add_view(&mut e.gltf, v);
            }
            c.phase("save.stage.write", 0.85, 1.0);
            crate::export_job::write_beside(&to, Some(c), |to| ddc_io::gltf::write_glb_file_with(&e.gltf, to, &opts))?;
            Ok(e)
        },
        move |a, done| gltf_done(a, &path, render.is_some(), done),
    );
}

/// The status line of a finished glTF export; an empty error is a model with nothing to export.
/// Stages of a glTF export in the browser.
pub const GLTF_STAGES: &[&str] = &["job.stage.meshes", "save.stage.write"];

/// In the browser: bodies in one frame, the file in the next, each after the card has drawn.
fn web_gltf(
    a: &mut EditorApp,
    path: PathBuf,
    title: String,
    view: Option<crate::gltf_export::RenderView>,
    opts: ddc_io::gltf::Options,
) {
    use std::{cell::RefCell, rc::Rc};
    let built = Rc::new(RefCell::new(None));
    let (b1, b2, b3) = (built.clone(), built.clone(), built);
    let render = view.is_some();
    let shown = path.display().to_string();
    let file = shown.clone();
    let share = RefCell::new(None);
    let steps: Vec<crate::web_files::Step> = vec![
        Box::new(move |a: &mut EditorApp, c: &crate::jobs::Progress| {
            let shown = view.as_ref().map(|v| &v.shown);
            let Some(mut e) = crate::gltf_export::web_shown(&share, &mut a.ed, &title, shown, c)? else {
                return Ok(false);
            };
            if let Some(v) = &view {
                crate::gltf_export::add_view(&mut e.gltf, v);
            }
            *b1.borrow_mut() = Some(e);
            Ok(true)
        }),
        Box::new(move |_a: &mut EditorApp, _: &crate::jobs::Progress| {
            let b = b2.borrow();
            let e = b.as_ref().ok_or("no bodies")?;
            if e.gltf.nodes.is_empty() {
                return Err(String::new());
            }
            ddc_io::gltf::write_glb_with(&e.gltf, &opts).and_then(|b| crate::web_files::download(&file, &b)).map(|()| true)
        }),
    ];
    crate::web_files::run_steps(
        a,
        "job.title.export",
        GLTF_STAGES,
        shown,
        steps,
        Box::new(move |a: &mut EditorApp, done: Result<(), String>| {
            let e = b3.borrow_mut().take();
            // a failed build says so; after it the outcome is the one of a written file
            match (done, e) {
                (Err(e), None) => status(a, "data_export.gltf.failed", &[("error", &e)]),
                (done, Some(e)) => gltf_done(a, &path, render, done.map(|()| e)),
                (Ok(()), None) => {}
            }
        }),
    );
}

fn gltf_done(
    a: &mut EditorApp,
    path: &std::path::Path,
    render: bool,
    done: Result<crate::gltf_export::Export, String>,
) {
    let shown = path.display().to_string();
    match done {
        Ok(e) => {
            crate::star::succeeded(a);
            for i in &e.issues {
                eprintln!("glTF: {i}");
            }
            if e.issues.is_empty() {
                status(
                    a,
                    "data_export.gltf.saved",
                    &[
                        ("path", &shown),
                        ("nodes", &e.gltf.nodes.len().to_string()),
                        ("meshes", &e.gltf.meshes.len().to_string()),
                    ],
                )
            } else {
                status(a, "data_export.gltf.partial", &[("path", &shown), ("n", &e.issues.len().to_string())]);
                crate::export_job::say_named(&mut a.ed.status, &a.sh.cat, &e.issues);
            }
            // the render export promises the view: say what of it stays behind
            if let (true, Some(said)) = (render, a.ed.status.as_mut()) {
                said.push(' ');
                said.push_str(&a.sh.cat.t("data_export.render_scene.left_out"));
            }
            if let (false, Some(note)) = (render, crate::export_job::links_note(&a.sh.cat, &a.ed.model)) {
                crate::export_job::say_also(&mut a.ed.status, &note);
            }
        }
        Err(e) if e.is_empty() => status(a, "data_export.gltf.empty", &[]),
        Err(err) => status(a, "data_export.gltf.failed", &[("error", &err)]),
    }
}

fn open_info(a: &mut EditorApp) {
    COUNTRY.with(|c| c.replace(None));
    let m = &a.ed.model;
    let buf = InfoBuf {
        info: m.project_info().unwrap_or_default(),
        site: m.site().unwrap_or_default(),
        doc_lang: m.document_lang().unwrap_or_default(),
        length_unit: m.project_length_unit().unwrap_or_default(),
        asking: false,
        asked_before: false,
        seen: None,
        logo: None,
    };
    with_info(|s| *s = Some(buf));
}

fn open_purge(a: &mut EditorApp) {
    match a.ed.model.purge_candidates() {
        // nothing is ticked: the red button never offers a purge nobody asked for
        Ok(v) => a.data.purge = Some(v.into_iter().map(|i| (i, false)).collect()),
        Err(e) => status(a, "data_export.purge.failed", &[("error", &e.in_words())]),
    }
}

/// Layout probes: opens "info", "purge" (two spare types to remove) or "none" (empty purge list).
#[cfg(test)]
pub(crate) fn open_for_layout(a: &mut EditorApp, which: &str) {
    let layer = [ddc_model::LayerSpec {
        material: "m".into(),
        thickness: 0.1,
    }];
    match which {
        "info" => open_info(a),
        "purge" => {
            a.ed.model.add_wall_type("Spare A", &layer).unwrap();
            a.ed.model.add_wall_type("Spare B", &layer).unwrap();
            open_purge(a);
        }
        _ => a.data.purge = Some(Vec::new()),
    }
}

/// Frame hook: draws whichever windows are open.
pub fn frame(a: &mut EditorApp, ctx: &egui::Context) {
    if info_open() {
        info_window(a, ctx);
    }
    if a.data.purge.is_some() {
        purge_window(a, ctx);
    }
    if a.data.mesh.is_some() {
        crate::mesh_io::window(a, ctx);
    }
    if a.data.dwg.is_some() || crate::dwg_export::waiting() {
        crate::dwg_export::window(a, ctx);
    }
    if a.data.docs.is_some() {
        crate::doc_export::window(a, ctx);
    }
}

fn info_window(a: &mut EditorApp, ctx: &egui::Context) {
    let (cat, th) = (&a.sh.cat, &a.sh.theme);
    // out of the cell while drawn: nothing in the frame may borrow it twice
    let Some(mut buf) = with_info(Option::take) else {
        return;
    };
    let ru = cat.lang == Lang::Ru;
    let u = a.ed.tool.units;
    let (asking, asked_before) = (buf.asking, buf.asked_before);
    if asking {
        // this frame's Esc answers the question, it must not close the window under it
        unsaved::hold_esc(ctx);
    }
    let (mut open, mut apply, mut cancel) = (true, false, false);
    let (mut open_logo, mut open_values) = (false, false);
    let key = a.ed.cache_key();
    if buf.logo.map(|x| x.0) != Some(key) {
        let size = a.ed.model.project_logo().ok().flatten().and_then(|b| ddc_model::png_size(&b));
        buf.logo = Some((key, size));
    }
    let logo_size = buf.logo.and_then(|x| x.1);
    ui_kit::Dialog::new("data_export.info", cat.t("data_export.info.title"), ui_kit::DialogSize::Form)
        .id(egui::Id::new("ddc.f7.info"))
        .open(&mut open)
        .show(ctx, |ui| {
            // one label column, one field column and one unit column for both sections
            let keys = buf.info.fields().map(|f| f.0);
            let names: Vec<String> =
                keys.iter().map(|k| cat.t(&format!("data_export.info.{k}"))).collect();
            let site_names: Vec<String> =
                SITE_KEYS.iter().map(|k| cat.t(&format!("data_export.info.{k}"))).collect();
            let crs_names: Vec<String> = ["crs_code", "crs_name", "crs_vertical"]
                .iter()
                .map(|k| cat.t(&format!("data_export.info.{k}")))
                .collect();
            let (logo, lang) = (cat.t("branding.title"), cat.t("data_export.info.doc_lang"));
            let unit_name = cat.t("data_export.info.length_unit");
            let country = cat.t("hvac_values.country_label");
            let deg = cat.t("data_export.unit.deg");
            let len_unit = site_len_unit(u, ru);
            let labels: Vec<&str> = names
                .iter()
                .chain(&site_names)
                .chain(&crs_names)
                .map(String::as_str)
                .chain([logo.as_str(), lang.as_str(), unit_name.as_str(), country.as_str()])
                .collect();
            let form = Form::new(ui, th, &labels, &[deg.as_str(), len_unit]);
            ui_kit::section_title(ui, cat.t("data_export.info.project"));
            for (k, name) in keys.into_iter().zip(&names) {
                let Some(s) = buf.info.slot(k) else { continue };
                form.row(ui, th, name, |ui, lid, w| {
                    widgets::TextField::new(s)
                        .id_salt(("data_export.info", k))
                        .width(w)
                        .labelled_by(lid, name)
                        .show(ui, th);
                });
            }
            let status = match logo_size {
                Some((w, h)) => {
                    cat.tf("branding.info.have", &[("w", &w.to_string()), ("h", &h.to_string())])
                }
                None => cat.t("branding.info.none"),
            };
            form.row(ui, th, &logo, |ui, _, w| {
                ui.allocate_ui(egui::vec2(w, th.d().control), |ui| {
                    widgets::elided_label(ui, &status, th.font(Role::Body), th.sem().text_primary)
                });
            });
            form.row(ui, th, "", |ui, _, _| {
                if widgets::Button::secondary(&cat.t("branding.info.open")).show(ui, th).clicked() {
                    open_logo = true;
                }
            });
            doc_lang_row(ui, th, cat, &form, &mut buf.doc_lang);
            length_unit_row(ui, th, &unit_name, &form, &mut buf.length_unit);
            let stored = a.ed.model.project_country().unwrap_or_default();
            country_row(ui, th, cat, &form, &stored);
            form.row(ui, th, "", |ui, _, _| {
                open_values = crate::country_values::open_button(ui, th, cat);
            });
            ui.separator();
            ui_kit::section_title(ui, cat.t("data_export.info.site"));
            for ((k, v, plain, limit), name) in site_rows(&mut buf.site).into_iter().zip(&site_names) {
                // typed values stay in the buffer (metres): Apply writes them in one step
                let (kind, unit) = match plain {
                    Some((step, decimals)) => (ui_kit::NumKind::Plain { decimals, step }, deg.as_str()),
                    None => (ui_kit::NumKind::Len(u), len_unit),
                };
                let salt = egui::Id::new(("f7.site", k));
                // a scale of zero or less is refused by the model
                let lo = if k == "scale" { 1e-6 } else { -limit };
                ui_kit::form_num(ui, th, &form, salt, name, v, kind, lo, limit, unit, ru);
            }
            for ((k, v), name) in crs_rows(&mut buf.site).into_iter().zip(&crs_names) {
                form.row(ui, th, name, |ui, lid, w| {
                    widgets::TextField::new(v)
                        .id_salt(("f7.crs", k))
                        .width(w)
                        .labelled_by(lid, name)
                        .show(ui, th);
                });
            }
            ui_kit::dialog_footer(ui, |ui| {
                apply = ui_kit::primary_action(ui, cat.t("data_export.info.apply"), None);
                cancel = ui_kit::cancel_button(ui, cat.t("dlg.cancel")).clicked();
            });
        });
    with_info(|s| *s = Some(buf));
    let answer = if asking {
        let title = cat.t("data_export.info.title");
        let body = cat.t("project_info.info.unsaved_body");
        let apply_label = cat.t("data_export.info.apply");
        unsaved::ask(ctx, ru, "f7.info.unsaved", &title, &body, &apply_label, asked_before)
    } else {
        None
    };
    settle_info(a, apply, !open || cancel, answer);
    if open_values {
        a.country_values.open = true;
    }
    if open_logo {
        a.open_settings(crate::shell::settings_win::BRANDING_PAGE);
    }
}

/// After a frame of the window: `apply` its Apply, `close` its X, Esc or Cancel, `answer` the
/// close question. A close with typed edits asks first (Cancel keeps the window and the text).
fn settle_info(a: &mut EditorApp, apply: bool, close: bool, answer: Option<Choice>) {
    let Some(mut b) = with_info(Option::take) else {
        return;
    };
    let write = if b.asking {
        match answer {
            Some(Choice::Apply) => true,
            Some(Choice::Discard) => return,
            Some(Choice::Cancel) => {
                (b.asking, b.asked_before) = (false, false);
                false
            }
            None => {
                b.asked_before = true;
                false
            }
        }
    } else if apply {
        true
    } else if close {
        match unsaved::decide_switch(info_changed(&a.ed.model, &b), None) {
            Switch::Ask => (b.asking, b.asked_before) = (true, false),
            _ => return,
        }
        false
    } else {
        false
    };
    // a refused value keeps the window with everything typed
    if write {
        if save_info(a, &b) {
            return;
        }
        (b.asking, b.asked_before) = (false, false);
    }
    with_info(|s| *s = Some(b));
}

/// Fields and site in one step, none when nothing differs. `false` — the model refused.
fn save_info(a: &mut EditorApp, b: &InfoBuf) -> bool {
    match apply_info(&mut a.ed, b) {
        Ok(false) => {
            status(a, "data_export.info.unchanged", &[]);
            true
        }
        Ok(true) => {
            status(a, "data_export.info.saved", &[]);
            true
        }
        Err(e) => {
            status(a, "data_export.info.failed", &[("error", &e.in_words())]);
            false
        }
    }
}

/// Document language: "as the interface" plus every locale in its own name.
fn doc_lang_row(ui: &mut egui::Ui, th: &ddc_ui::Theme, cat: &ddc_ui::Catalog, form: &Form, v: &mut Option<String>) {
    let name = cat.t("data_export.info.doc_lang");
    form.row(ui, th, &name, |ui, _, w| {
        let names = crate::shell::settings_win::lang_names(cat.t("data_export.info.doc_lang_ui"));
        let items: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut sel = v
            .as_deref()
            .map_or(0, |c| Lang::listed().iter().position(|l| *l == Lang::from_code(c)).map_or(0, |i| i + 1));
        if widgets::dropdown(ui, th, "data_export.info.doc_lang", &mut sel, &items, Some(w)).changed() {
            *v = sel.checked_sub(1).map(|i| Lang::listed()[i].code().to_string());
        }
    });
}

/// The project length unit differs from `typed`.
fn unit_changed(m: &Model, typed: &Option<String>) -> bool {
    *typed != m.project_length_unit().unwrap_or_default()
}

/// Length unit of the project's exchange files: the unit symbols, the metre first.
fn length_unit_row(ui: &mut egui::Ui, th: &ddc_ui::Theme, name: &str, form: &Form, v: &mut Option<String>) {
    form.row(ui, th, name, |ui, _, w| {
        let units = ddc_model::LENGTH_UNITS;
        let mut sel = v.as_deref().and_then(|u| units.iter().position(|x| *x == u)).unwrap_or(0);
        if widgets::dropdown(ui, th, "data_export.info.length_unit", &mut sel, &units, Some(w)).changed() {
            *v = (sel > 0).then(|| units[sel].to_string());
        }
    });
}

/// Country of the project: "none" and every country the program has rules for, by name.
fn country_row(ui: &mut egui::Ui, th: &ddc_ui::Theme, cat: &ddc_ui::Catalog, form: &Form, stored: &str) {
    let name = cat.t("hvac_values.country_label");
    form.row(ui, th, &name, |ui, _, w| {
        let now = picked_country().unwrap_or_else(|| stored.to_string());
        ui.scope(|ui| {
            // a long name must not widen this field past the others
            ui.set_max_width(w);
            if let Some(id) = crate::country_values::pick(ui, th, cat, "data_export.info.country", &now, w) {
                COUNTRY.with(|c| c.replace(Some(id)));
            }
        });
    });
}

/// `typed` with the georeference fields of `stored`: what `edit_georef` writes is kept apart.
fn geo_free(stored: &SiteProps, typed: &SiteProps) -> SiteProps {
    GeoEdit::of(stored).applied(typed)
}

/// Writes the typed values in one undo step; `Ok(false)` when nothing differs.
fn apply_info(ed: &mut Editor, b: &InfoBuf) -> Result<bool, ddc_model::Error> {
    let info = b.info.trimmed();
    let site = b.site.clone();
    let lang = b.doc_lang.clone();
    let unit = b.length_unit.clone();
    let m = &ed.model;
    if info == m.project_info().unwrap_or_default()
        && site == m.site().unwrap_or_default()
        && lang == m.document_lang().unwrap_or_default()
        && !unit_changed(m, &unit)
        && !country_changed(m)
    {
        return Ok(false);
    }
    let country = picked_country().filter(|_| country_changed(m));
    // the georeference goes through `edit_georef`, the one function the AI tool uses too
    let geo = GeoEdit::of(&site);
    let f = OpFn(Arc::new(move |m: &mut Model| {
        m.atomic("project_info", |m| {
            let rest = geo_free(&m.site()?, &site);
            m.set_project_data(&info, &rest)?;
            m.edit_georef(&geo)?;
            if let Some(c) = &country {
                m.set_project_country(c)?;
            }
            // the length unit goes through the one setter the assistant's tool uses too
            m.set_project_length_unit(unit.as_deref())?;
            m.set_document_lang(lang.as_deref()).map(|_| ())
        })
    }));
    ed.run_op(f).map(|()| true)
}

/// Keeps the ticks consistent after one was changed: a family goes only with all its types,
/// so unticking a type unticks its family and ticking a family ticks its types.
fn link_ticks(items: &mut [(PurgeItem, bool)], changed: &PurgeItem, on: bool) {
    for (item, tick) in items.iter_mut() {
        let family_of_type = changed.table == "comp_type"
            && !on
            && item.table == "comp_family"
            && Some(item.id) == changed.family;
        let type_of_family = changed.table == "comp_family"
            && on
            && item.table == "comp_type"
            && item.family == Some(changed.id);
        if family_of_type {
            *tick = false;
        } else if type_of_family {
            *tick = true;
        }
    }
}

/// What a purge of the ticked rows removes: `purge_plan`, so the count never promises more than
/// the model does. Falls back to the tick count when the model cannot say.
fn planned(model: &Model, items: &[(PurgeItem, bool)]) -> usize {
    #[cfg(test)]
    PLAN_QUERIES.with(|c| c.set(c.get() + 1));
    let ticked: Vec<PurgeItem> = items.iter().filter(|i| i.1).map(|i| i.0.clone()).collect();
    model.purge_plan(&ticked).map_or(ticked.len(), |p| p.len())
}

/// `planned`, asked of the model only when the ticks or the model state changed.
fn planned_cached(
    memo: &mut Option<PlanMemo>,
    model_key: (u64, u64),
    model: &Model,
    items: &[(PurgeItem, bool)],
) -> usize {
    let ticks: Vec<(&'static str, i64)> =
        items.iter().filter(|i| i.1).map(|i| (i.0.table, i.0.id)).collect();
    let key = (model_key, ticks);
    if let Some(m) = memo.as_ref().filter(|m| m.key == key) {
        return m.n;
    }
    let n = planned(model, items);
    *memo = Some(PlanMemo { key, n });
    n
}

fn purge_window(a: &mut EditorApp, ctx: &egui::Context) {
    let model_key = a.ed.cache_key();
    let (cat, th, model) = (&a.sh.cat, &a.sh.theme, &a.ed.model);
    let Some(items) = a.data.purge.as_mut() else {
        return;
    };
    let memo = &mut a.data.plan;
    let control = th.d().control;
    let (mut open, mut run, mut cancel) = (true, false, false);
    ui_kit::Dialog::new("data_export.purge", cat.t("data_export.purge.title"), ui_kit::DialogSize::Tool)
        .id(egui::Id::new("ddc.f7.purge"))
        .open(&mut open)
        .show(ctx, |ui| {
            if items.is_empty() {
                ui_kit::empty_note(ui, cat.t("data_export.purge.none"), None);
                ui_kit::dialog_footer(ui, |ui| {
                    cancel = ui_kit::cancel_button(ui, cat.t("dlg.close")).clicked();
                });
                return;
            }
            let quiet = |t: String| {
                egui::RichText::new(t)
                    .font(th.font(Role::Caption))
                    .color(th.sem().text_secondary)
            };
            ui.label(quiet(cat.t("data_export.purge.hint")));
            ui.horizontal(|ui| {
                if widgets::Button::quiet(&cat.t("data_export.purge.all")).show(ui, th).clicked() {
                    items.iter_mut().for_each(|i| i.1 = true);
                }
                if widgets::Button::quiet(&cat.t("data_export.purge.clear")).show(ui, th).clicked() {
                    items.iter_mut().for_each(|i| i.1 = false);
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(control * LIST_HEIGHT)
                .show(ui, |ui| {
                    let mut last = "";
                    let mut changed = None;
                    for (item, on) in items.iter_mut() {
                        if item.table != last {
                            last = item.table;
                            ui_kit::section_title(ui, cat.t(&format!("data_export.purge.kind.{}", item.table)));
                        }
                        let was = *on;
                        // named by the item, so a screen reader reads the name and the state
                        let shown = crate::fam_label::purge_item(cat.lang, item.table, &item.name);
                        widgets::checkbox(ui, th, on, &shown).on_hover_text(&shown);
                        if *on != was {
                            changed = Some((item.clone(), *on));
                        }
                    }
                    if let Some((item, on)) = changed {
                        link_ticks(items, &item, on);
                    }
                });
            let ticked = items.iter().filter(|i| i.1).count();
            let n = planned_cached(memo, model_key, model, items);
            if n < ticked {
                let kept = (ticked - n).to_string();
                ui.label(quiet(cat.tf("data_export.purge.kept", &[("n", &kept)])));
            }
            ui.label(quiet(cat.t("cmd_buttons.purge.undo")));
            // destructive: distinct danger button, never on Enter
            ui_kit::dialog_footer(ui, |ui| {
                let label = cat.tf("data_export.purge.run", &[("n", &n.to_string())]);
                run = ui_kit::confirm_danger_button(ui, label, n > 0).why_off("pick").clicked();
                cancel = ui_kit::cancel_button(ui, cat.t("dlg.cancel")).clicked();
            });
        });
    if run {
        let chosen: Vec<PurgeItem> = a
            .data
            .purge
            .take()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i.1)
            .map(|i| i.0)
            .collect();
        purge(a, chosen);
    } else if !open || cancel {
        a.data.purge = None;
    }
}

/// All chosen items in one model operation: one undo step. `run_op` keeps a step per call, so
/// a choice that removes nothing must not reach it.
pub fn purge(a: &mut EditorApp, items: Vec<PurgeItem>) {
    let items = match a.ed.model.purge_plan(&items) {
        Ok(p) if p.is_empty() => return status(a, "data_export.purge.none", &[]),
        Ok(p) => p,
        Err(e) => return status(a, "data_export.purge.failed", &[("error", &e.in_words())]),
    };
    let n = items.len();
    let f = OpFn(Arc::new(move |m: &mut Model| {
        m.purge_unused(&items).map(|_| ())
    }));
    let said = move |ed: &mut crate::editor::Editor, r: Result<(), ddc_model::Error>| {
        ed.status = Some(match r {
            Ok(()) => crate::tr("data_export.purge.done", &[("n", &n.to_string())]),
            Err(e) => crate::tr("data_export.purge.failed", &[("error", &e.in_words())]),
        });
    };
    if a.ed.bg {
        // a purge that takes long shows its count and Cancel; a short one ends before a card
        crate::ai::apply_job::request_op(&mut a.ed, "cmd.mgr.purge", f, Box::new(said));
        return;
    }
    let r = a.ed.run_op(f);
    said(&mut a.ed, r);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> EditorApp {
        EditorApp::new(
            crate::editor::Editor::new_in_memory().unwrap(),
            None,
            "test".into(),
        )
    }

    fn layer() -> [ddc_model::LayerSpec; 1] {
        [ddc_model::LayerSpec {
            material: "m".into(),
            thickness: 0.1,
        }]
    }

    #[test]
    fn a_partial_gltf_export_names_what_is_left_out() {
        let mut a = app();
        let issues = ["solid 3: no body", "solid 4: no body", "solid 5: no body"].map(String::from).to_vec();
        let e = crate::gltf_export::Export { gltf: ddc_io::gltf::Scene::new(""), issues };
        gltf_done(&mut a, std::path::Path::new("m.glb"), false, Ok(e));
        let said = a.ed.status.unwrap();
        let solid = a.sh.cat.t("view_gfx.cat.solid");
        let first = a.sh.cat.tf("data_export.left.items", &[("what", &format!("{solid} 3"))]);
        assert!(said.contains(&first) && said.contains("(+1)") && !said.contains("no body"), "{said}");
    }

    #[test]
    fn a_gltf_export_says_linked_models_are_not_in_it() {
        let mut a = app();
        a.ed.model.add_link("dir/Frame.ifc", "", Default::default()).unwrap();
        let e = crate::gltf_export::Export { gltf: ddc_io::gltf::Scene::new(""), issues: vec![] };
        gltf_done(&mut a, std::path::Path::new("m.glb"), false, Ok(e));
        let said = a.ed.status.unwrap();
        assert!(said.contains("Frame"), "{said}");
    }

    #[test]
    fn purge_is_one_undo_step() {
        let mut a = app();
        a.ed.model.add_wall_type("spare", &layer()).unwrap();
        a.ed.model.add_wall_type("spare 2", &layer()).unwrap();
        let items = a.ed.model.purge_candidates().unwrap();
        let n = items.len();
        assert!(n >= 1);
        let steps = a.ed.undo_len();
        purge(&mut a, items);
        assert_eq!(a.ed.undo_len(), steps + 1);
        // what only the purged types used (their materials) is unused now: a second round
        let left = a.ed.model.purge_candidates().unwrap();
        assert!(left.iter().all(|i| i.table == "material"), "{left:?}");
        a.ed.undo();
        assert_eq!(a.ed.model.purge_candidates().unwrap().len(), n);
    }

    #[test]
    fn a_purge_that_removes_nothing_adds_no_step() {
        let mut a = app();
        let fam =
            a.ed.model
                .load_family(ddc_model::library_sources()[0])
                .unwrap();
        let family: Vec<PurgeItem> =
            a.ed.model
                .purge_candidates()
                .unwrap()
                .into_iter()
                .filter(|i| i.table == "comp_family" && i.id == fam)
                .collect();
        assert_eq!(family.len(), 1);
        let steps = a.ed.undo_len();
        purge(&mut a, family);
        assert_eq!(a.ed.undo_len(), steps);
        assert!(!a.ed.model.comp_types(fam).unwrap().is_empty());
    }

    #[test]
    fn ticks_keep_a_family_with_its_unticked_type() {
        let item = |table, id, family| PurgeItem {
            table,
            id,
            name: String::new(),
            family,
        };
        let (ty, other, fam, wall) = (
            item("comp_type", 1, Some(7)),
            item("comp_type", 2, Some(8)),
            item("comp_family", 7, None),
            item("wall_type", 7, None),
        );
        let mut v = vec![
            (ty.clone(), true),
            (other, true),
            (fam.clone(), true),
            (wall, true),
        ];
        link_ticks(&mut v, &ty, false);
        v[0].1 = false;
        assert_eq!(
            v.iter().map(|i| i.1).collect::<Vec<_>>(),
            [false, true, false, true]
        );
        link_ticks(&mut v, &fam, true);
        v[2].1 = true;
        assert_eq!(
            v.iter().map(|i| i.1).collect::<Vec<_>>(),
            [true, true, true, true]
        );
    }

    #[test]
    fn the_window_writes_the_georeference_through_edit_georef() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        let mut b = take_info().unwrap();
        b.site.base = (691_000.0, 5_335_000.0, 520.0);
        b.site.north_deg = 20.0;
        b.site.scale = 0.9996;
        b.site.crs_code = " EPSG:32632 ".into();
        b.site.crs_name = "WGS 84 / UTM zone 32N".into();
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps + 1);
        let s = a.ed.model.site().unwrap();
        assert_eq!((s.base, s.north_deg, s.scale), ((691_000.0, 5_335_000.0, 520.0), 20.0, 0.9996));
        assert_eq!((s.crs_code.as_str(), s.crs_name.as_str()), ("EPSG:32632", "WGS 84 / UTM zone 32N"));
        // the model refuses what the tool refuses: a scale of zero, a code without an authority
        let good = b.site.clone();
        b.site.scale = 0.0;
        assert!(!save_info(&mut a, &b));
        b.site = SiteProps { crs_code: "32632".into(), ..good };
        assert!(!save_info(&mut a, &b));
        assert_eq!(a.ed.model.site().unwrap(), s);
        a.ed.undo();
        assert_eq!(a.ed.model.site().unwrap(), SiteProps::default());
    }

    #[test]
    fn apply_is_one_undo_step_and_nothing_changed_is_none() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        let b = take_info().unwrap();
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps);
        open_info(&mut a);
        let mut b = take_info().unwrap();
        b.info.name = "Haus".into();
        b.site.north_deg = 20.0;
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps + 1);
        assert_eq!(a.ed.model.project_info().unwrap().name, "Haus");
        assert_eq!(a.ed.model.site().unwrap().north_deg, 20.0);
        a.ed.undo();
        assert_eq!(a.ed.model.project_info().unwrap().name, "");
        assert_eq!(a.ed.model.site().unwrap().north_deg, 0.0);
    }

    #[test]
    fn document_language_applies_with_the_fields_in_one_step() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        let mut b = take_info().unwrap();
        b.doc_lang = Some("de".into());
        assert!(info_changed(&a.ed.model, &b));
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.model.document_lang().unwrap().as_deref(), Some("de"));
        open_info(&mut a);
        let mut b = take_info().unwrap();
        b.info.name = "Haus".into();
        b.doc_lang = Some("ja".into());
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps + 2);
        a.ed.undo();
        assert_eq!(a.ed.model.document_lang().unwrap().as_deref(), Some("de"));
        assert_eq!(a.ed.model.project_info().unwrap().name, "");
    }

    #[test]
    fn the_length_unit_row_stores_the_project_unit_as_one_step() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        let mut b = take_info().unwrap();
        assert_eq!(b.length_unit, None);
        b.length_unit = Some("mm".into());
        assert!(info_changed(&a.ed.model, &b));
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps + 1);
        // the value the assistant's set_project_units writes for "mm" (e2e_ai_georef)
        assert_eq!(a.ed.model.project_length_unit().unwrap().as_deref(), Some("mm"));
        open_info(&mut a);
        assert_eq!(take_info().unwrap().length_unit.as_deref(), Some("mm"));
        a.ed.undo();
        assert_eq!(a.ed.model.project_length_unit().unwrap(), None);
    }

    #[test]
    fn a_refused_value_adds_no_step_and_keeps_the_text() {
        let mut a = app();
        open_info(&mut a);
        let mut b = take_info().unwrap();
        b.info.name = "x".repeat(501);
        let steps = a.ed.undo_len();
        assert!(!save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps);
        assert_eq!(b.info.name.len(), 501);
    }

    use crate::units::DecimalMark;

    fn take_info() -> Option<InfoBuf> {
        with_info(Option::take)
    }

    /// Reads the open window; panics with `why` when it is closed.
    fn peek<R>(why: &str, f: impl FnOnce(&InfoBuf) -> R) -> R {
        with_info(|s| f(s.as_ref().expect(why)))
    }

    /// What a site length field stores from `text` (the window's own limits and parser).
    fn typed(text: &str, u: Units, ru: bool) -> Result<f64, crate::units::InputError> {
        ui_kit::len_commit(text, u, -SITE_LIMIT, SITE_LIMIT, DecimalMark::for_ru(ru))
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn site_base_point_is_a_length_and_angles_stay_degrees() {
        let mut s = SiteProps::default();
        let lens: Vec<&str> = site_rows(&mut s)
            .into_iter()
            .filter(|r| r.2.is_none())
            .map(|r| r.0)
            .collect();
        assert_eq!(lens, ["east", "northing", "elevation"]);
        assert_eq!(site_len_unit(Units::Imperial, false), "");
        assert_eq!(site_len_unit(Units::Imperial, true), "");
        for ru in [false, true] {
            assert_eq!(site_len_unit(Units::Metric, ru), crate::tr_str(ru, "unit_fmt.unit.mm"));
        }
    }

    #[test]
    fn site_lengths_are_typed_in_project_units_and_stored_in_metres() {
        for ru in [false, true] {
            near(typed("10'", Units::Imperial, ru).unwrap(), 3.048);
            near(typed("-2'", Units::Imperial, ru).unwrap(), -0.6096);
            near(typed("-1500", Units::Metric, ru).unwrap(), -1.5);
            let mark = DecimalMark::for_ru(ru);
            let shown = ui_kit::len_text(3.048, Units::Imperial, mark);
            assert!(shown.starts_with("10'"), "{shown}");
            near(typed(&shown, Units::Imperial, ru).unwrap(), 3.048);
        }
        near(typed("1,500.5", Units::Metric, false).unwrap(), 1.5005);
        near(typed("1 500,5", Units::Metric, true).unwrap(), 1.5005);
        // imperial project: 10' elevation goes into the model as metres, one undo step
        let mut a = app();
        a.ed.tool.units = Units::Imperial;
        open_info(&mut a);
        let steps = a.ed.undo_len();
        let mut b = take_info().unwrap();
        b.site.base.2 = typed("10'", a.ed.tool.units, false).unwrap();
        assert!(save_info(&mut a, &b));
        near(a.ed.model.site().unwrap().base.2, 3.048);
        assert_eq!(a.ed.undo_len(), steps + 1);
        a.ed.undo();
        near(a.ed.model.site().unwrap().base.2, 0.0);
    }

    #[test]
    fn the_country_is_a_draft_until_applied_and_one_undo_step() {
        let mut a = app();
        open_info(&mut a);
        assert_eq!(drafts_held(&a), 0);
        COUNTRY.with(|c| c.replace(Some("no".into())));
        assert_eq!(drafts_held(&a), 1, "a picked country is a draft");
        let steps = a.ed.undo_len();
        let b = take_info().unwrap();
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.model.project_country().unwrap(), "no");
        assert_eq!(a.ed.undo_len(), steps + 1);
        open_info(&mut a);
        assert_eq!(drafts_held(&a), 0);
        // the same country picked again, then none, then closed without applying
        COUNTRY.with(|c| c.replace(Some("no".into())));
        assert_eq!(drafts_held(&a), 0);
        COUNTRY.with(|c| c.replace(Some(String::new())));
        assert_eq!(drafts_held(&a), 1);
        discard_drafts();
        open_info(&mut a);
        assert_eq!(drafts_held(&a), 0);
        assert_eq!(a.ed.model.project_country().unwrap(), "no");
        discard_drafts();
        a.ed.undo();
        assert_eq!(a.ed.model.project_country().unwrap(), "");
    }

    #[test]
    fn bad_site_text_is_refused_and_changes_nothing() {
        for (u, ru, bad) in [
            (Units::Metric, false, "abc"),
            (Units::Metric, false, "1,5"),
            (Units::Metric, true, "1.2.3"),
            (Units::Imperial, false, "ten feet"),
            (Units::Imperial, true, "abc"),
        ] {
            let mark = DecimalMark::for_ru(ru);
            let shown = ui_kit::len_text(2.0, u, mark);
            let step = ui_kit::len_step(bad, &shown, 2.0, u, -SITE_LIMIT, SITE_LIMIT, mark);
            assert!(matches!(step, ui_kit::LenStep::Refuse(_)), "{bad} {u:?} {ru}");
        }
        // the buffer keeps the old metres, so Apply writes nothing
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        let b = take_info().unwrap();
        assert!(save_info(&mut a, &b));
        assert_eq!(a.ed.undo_len(), steps);
        assert_eq!(a.ed.model.site().unwrap_or_default(), SiteProps::default());
    }

    fn typed_name(_: &mut EditorApp, name: &str) {
        with_info(|s| s.as_mut().unwrap().info.name = name.into());
    }

    #[test]
    fn unchanged_close_asks_nothing() {
        let mut a = app();
        open_info(&mut a);
        settle_info(&mut a, false, true, None);
        assert!(!info_open());
    }

    #[test]
    fn close_with_edits_asks_and_discard_drops_them() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        typed_name(&mut a, "Haus");
        settle_info(&mut a, false, true, None);
        let flags = peek("the window stays while asking", |b| (b.asking, b.asked_before));
        assert_eq!(flags, (true, false));
        settle_info(&mut a, false, false, None);
        assert!(peek("still asking", |b| b.asked_before));
        settle_info(&mut a, false, false, Some(Choice::Discard));
        assert!(!info_open());
        assert_eq!(a.ed.undo_len(), steps);
        assert_eq!(a.ed.model.project_info().unwrap_or_default().name, "");
    }

    #[test]
    fn close_question_cancel_keeps_and_apply_is_one_step() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        typed_name(&mut a, "Haus");
        with_info(|s| s.as_mut().unwrap().site.base.2 = 3.048);
        settle_info(&mut a, false, true, None);
        settle_info(&mut a, false, false, Some(Choice::Cancel));
        let (asking, name) = peek("Cancel keeps the window", |b| (b.asking, b.info.name.clone()));
        assert!(!asking);
        assert_eq!(name, "Haus");
        assert_eq!(a.ed.undo_len(), steps);
        settle_info(&mut a, false, true, None);
        settle_info(&mut a, false, false, Some(Choice::Apply));
        assert!(!info_open());
        assert_eq!(a.ed.undo_len(), steps + 1);
        assert_eq!(a.ed.model.project_info().unwrap().name, "Haus");
        near(a.ed.model.site().unwrap().base.2, 3.048);
        a.ed.undo();
        assert_eq!(a.ed.model.project_info().unwrap_or_default().name, "");
    }

    #[test]
    fn refused_apply_from_the_question_keeps_the_text() {
        let mut a = app();
        open_info(&mut a);
        let steps = a.ed.undo_len();
        typed_name(&mut a, &"x".repeat(501));
        settle_info(&mut a, false, true, None);
        settle_info(&mut a, false, false, Some(Choice::Apply));
        let why = "a refused value keeps the window";
        let (asking, len) = peek(why, |b| (b.asking, b.info.name.len()));
        assert!(!asking);
        assert_eq!(len, 501);
        assert_eq!(a.ed.undo_len(), steps);
    }

    #[test]
    fn esc_with_edits_asks_then_esc_cancels_in_both_languages() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let mut a = app_in(lang);
            open_info(&mut a);
            let steps = a.ed.undo_len();
            typed_name(&mut a, "Haus");
            let ctx = font_ctx();
            for k in [None, None, Some(egui::Key::Escape)] {
                draw(&mut a, &ctx, k);
            }
            assert!(with_info(|s| s.as_ref().is_some_and(|b| b.asking)), "{lang:?} asks");
            for k in [None, Some(egui::Key::Escape)] {
                draw(&mut a, &ctx, k);
            }
            let why = "Esc on the question is Cancel";
            let (asking, name) = peek(why, |b| (b.asking, b.info.name.clone()));
            assert!(!asking, "{lang:?}");
            assert_eq!(name, "Haus");
            assert_eq!(a.ed.undo_len(), steps);
        }
    }

    fn drafts_held(a: &EditorApp) -> usize {
        crate::project_ui::drafts::count(&a.ed)
    }

    #[test]
    fn swap_model_closes_the_info_window_and_its_draft() {
        let mut a = app();
        seed_draft_for_test(&a.ed);
        assert_eq!(drafts_held(&a), 1);
        // a swap that fails keeps the old project, so the window stays too
        let bad = Model::open(":memory:").unwrap();
        bad.sql().execute_batch("DROP TABLE wall_type_layer;").unwrap();
        assert!(a.ed.replace_model(bad).is_err());
        assert!(info_open());
        let fresh = crate::editor::Editor::new_in_memory().unwrap().model;
        a.ed.replace_model(fresh).unwrap();
        assert!(!info_open(), "typed values of the old project do not carry over");
        assert_eq!(drafts_held(&a), 0);
    }

    #[test]
    fn draft_check_follows_the_model_revision() {
        let mut a = app();
        seed_draft_for_test(&a.ed);
        assert_eq!(drafts_held(&a), 1);
        // the typed values stored by another route: a new revision, nothing left to ask about
        let b = peek("open", |b| InfoBuf {
            info: b.info.clone(),
            site: b.site.clone(),
            doc_lang: b.doc_lang.clone(),
            length_unit: b.length_unit.clone(),
            asking: false,
            asked_before: false,
            seen: None,
            logo: None,
        });
        assert!(apply_info(&mut a.ed, &b).unwrap());
        assert_eq!(drafts_held(&a), 0);
        a.ed.undo();
        assert_eq!(drafts_held(&a), 1, "undo brings the stored name back");
        discard_drafts();
        assert!(!info_open());
        assert_eq!(drafts_held(&a), 0);
    }

    #[test]
    fn close_question_strings_exist_in_both_languages() {
        let key = "project_info.info.unsaved_body";
        let (en, ru) = (crate::tr_lang(false, key, &[]), crate::tr_lang(true, key, &[]));
        assert!(en != key && ru != key && en != ru);
    }

    #[test]
    fn current_wall_type_follows_its_id_through_purge_and_undo() {
        let mut a = app();
        let n = a.ed.types.len();
        let spare = a.ed.model.add_wall_type("spare", &layer()).unwrap();
        let last = a.ed.model.add_wall_type("last", &layer()).unwrap();
        a.ed.reload().unwrap();
        a.ed.current_type = n + 1;
        assert_eq!(a.ed.current_type().unwrap().id, last);
        let items: Vec<PurgeItem> =
            a.ed.model
                .purge_candidates()
                .unwrap()
                .into_iter()
                .filter(|i| i.table == "wall_type" && i.id == spare)
                .collect();
        purge(&mut a, items);
        assert_eq!(a.ed.current_type().unwrap().id, last);
        a.ed.undo();
        assert_eq!(a.ed.current_type().unwrap().id, last);
    }

    #[test]
    fn file_names_are_safe_and_keep_dots() {
        assert_eq!(safe_stem("A/B: c?"), "A_B_ c_");
        assert_eq!(safe_stem(" . "), "model");
        assert_eq!(safe_stem(""), "model");
        assert_eq!(
            glb_path(PathBuf::from("Haus 7.2")),
            PathBuf::from("Haus 7.2.glb")
        );
        assert_eq!(glb_path(PathBuf::from("a.GLB")), PathBuf::from("a.GLB"));
    }

    /// The two windows are built from kit widgets: no raw grid, text edit, heading, button or
    /// unnamed checkbox between `info_window` and the purge operation.
    #[test]
    fn info_and_purge_windows_use_the_kit() {
        let src = include_str!("data_ui.rs");
        let from = src.find("fn info_window(").unwrap();
        let to = src.find("/// All chosen items in one model operation").unwrap();
        let win = &src[from..to];
        let unnamed = format!("{0}{0})", '"');
        for raw in ["egui::Grid", "TextEdit", "ui.heading", "ui.button", "ui.strong", "ui.checkbox"] {
            assert!(!win.contains(raw), "raw {raw} in the info or purge window");
        }
        assert!(!win.contains(&unnamed), "a checkbox without a name");
        for kit in ["section_title", "TextField::new", "labelled_by", "cancel_button", "empty_note"] {
            assert!(win.contains(kit), "{kit} missing in the info or purge window");
        }
    }

    #[test]
    fn purge_count_is_the_plan_not_the_ticks() {
        let mut a = app();
        let fam = a.ed.model.load_family(ddc_model::library_sources()[0]).unwrap();
        let mut items: Vec<(PurgeItem, bool)> = a
            .ed
            .model
            .purge_candidates()
            .unwrap()
            .into_iter()
            .filter(|i| i.table == "comp_family" && i.id == fam)
            .map(|i| (i, true))
            .collect();
        assert_eq!(items.len(), 1);
        // the family alone keeps all its types: ticked, but nothing goes
        assert_eq!(planned(&a.ed.model, &items), 0);
        // every candidate ticked: the count is the plan of those candidates
        items = a.ed.model.purge_candidates().unwrap().into_iter().map(|i| (i, true)).collect();
        let all: Vec<PurgeItem> = items.iter().map(|i| i.0.clone()).collect();
        assert_eq!(planned(&a.ed.model, &items), a.ed.model.purge_plan(&all).unwrap().len());
        // one type of the family unticked while the family stays ticked
        if let Some(t) = items
            .iter_mut()
            .find(|i| i.0.table == "comp_type" && i.0.family == Some(fam))
        {
            t.1 = false;
            let ticked = items.iter().filter(|i| i.1).count();
            assert!(planned(&a.ed.model, &items) < ticked);
        }
    }

    fn font_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        ctx
    }

    fn draw(a: &mut EditorApp, ctx: &egui::Context, key: Option<egui::Key>) {
        let events = key
            .map(|key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .into_iter()
            .collect();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |c| {
            let _ = a.sh.theme.apply(c);
            frame(a, c);
        });
    }

    fn app_in(lang: ddc_ui::Lang) -> EditorApp {
        let mut a = app();
        a.sh.cat = ddc_ui::Catalog::new(lang);
        a
    }

    #[test]
    fn esc_closes_both_windows_and_changes_nothing() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            for which in ["info", "purge", "none"] {
                let mut a = app_in(lang);
                crate::data_ui::open_for_layout(&mut a, which);
                let steps = a.ed.undo_len();
                let ctx = font_ctx();
                for k in [None, None, Some(egui::Key::Escape)] {
                    draw(&mut a, &ctx, k);
                }
                assert!(!info_open() && a.data.purge.is_none(), "{which} {lang:?}");
                assert_eq!(a.ed.undo_len(), steps);
            }
        }
    }

    #[test]
    fn purge_plan_is_queried_once_per_tick_change() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let mut a = app_in(lang);
            crate::data_ui::open_for_layout(&mut a, "purge");
            let ctx = font_ctx();
            PLAN_QUERIES.with(|c| c.set(0));
            for _ in 0..5 {
                draw(&mut a, &ctx, None);
            }
            assert_eq!(PLAN_QUERIES.with(|c| c.get()), 1, "{lang:?} still frames");
            // one tick flipped: one more query, then quiet again
            let first = a.data.purge.as_mut().unwrap().first_mut().unwrap();
            first.1 = !first.1;
            for _ in 0..3 {
                draw(&mut a, &ctx, None);
            }
            assert_eq!(PLAN_QUERIES.with(|c| c.get()), 2, "{lang:?} after a tick change");
            // a model change is a new key too
            a.ed.add_level("Roof", 9.0).unwrap();
            draw(&mut a, &ctx, None);
            draw(&mut a, &ctx, None);
            assert_eq!(PLAN_QUERIES.with(|c| c.get()), 3, "{lang:?} after a model change");
        }
    }

    #[test]
    fn purge_notes_use_the_caption_role_not_weak_small() {
        let src = include_str!("data_ui.rs");
        let marker = ["#[cfg(", "test)]\nmod tests"].concat();
        let code = src.split(marker.as_str()).next().unwrap();
        assert!(!code.contains(".weak().small()"), "theme role instead of weak().small()");
    }

    #[test]
    fn enter_never_runs_a_purge() {
        let mut a = app_in(ddc_ui::Lang::En);
        crate::data_ui::open_for_layout(&mut a, "purge");
        let n = a.data.purge.as_ref().unwrap().len();
        assert!(n >= 2);
        let steps = a.ed.undo_len();
        let ctx = font_ctx();
        for k in [None, None, Some(egui::Key::Enter), None] {
            draw(&mut a, &ctx, k);
        }
        assert_eq!(a.data.purge.as_ref().map(|p| p.len()), Some(n));
        assert_eq!(a.ed.undo_len(), steps);
    }
}
