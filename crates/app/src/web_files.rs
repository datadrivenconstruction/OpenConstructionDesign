// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Files in the browser: there is no system dialog and no disk, so an export is built in memory and
//! handed over as a download. What cannot be made that way is refused with a reason, never in silence.

use crate::shell::EditorApp;

/// Text key: the command needs the desktop program.
pub const DESKTOP: &str = "data_export.web.desktop";

/// Text key: what a greyed control of the page says; a press on it opens [`DESKTOP_PAGE`].
pub const ONLY: &str = "web_files.only_desktop";

/// The same under a greyed ribbon button, whose press only repeats it.
pub const ONLY_RIBBON: &str = "web_files.only_desktop_ribbon";

/// Where the desktop program comes from.
pub const DESKTOP_PAGE: &str = "https://github.com/datadrivenconstruction/OpenConstructionDesign/releases/";

/// Under the "AI is off in the page" text: the way to the desktop program.
pub fn ai_links(ui: &mut egui::Ui, th: &ddc_ui::Theme, cat: &ddc_ui::Catalog) {
    let label = cat.t("web_files.get_desktop");
    if ddc_ui::widgets::Button::primary(&label).show(ui, th).on_hover_text(DESKTOP_PAGE).clicked() {
        // a new tab: the page holds the person's model, leaving it would drop it
        ui.ctx().open_url(egui::OpenUrl::new_tab(DESKTOP_PAGE));
    }
}

/// The computer sign: the function is in the desktop program.
fn sign(p: &egui::Painter, at: egui::Rect, ink: egui::Color32) {
    let line = egui::Stroke::new(1.2, ink);
    let screen = egui::Rect::from_min_size(at.min, egui::vec2(at.width(), at.height() * 0.7));
    p.rect_stroke(screen, 1.0, line, egui::StrokeKind::Inside);
    p.vline(at.center().x, screen.bottom()..=at.bottom(), line);
    p.hline(at.left() + at.width() * 0.2..=at.right() - at.width() * 0.2, at.bottom(), line);
}

const SIGN: egui::Vec2 = egui::vec2(14.0, 12.0);

fn open_desktop_page(ctx: &egui::Context) {
    // a new tab: the page holds the person's model, leaving it would drop it
    ctx.open_url(egui::OpenUrl::new_tab(DESKTOP_PAGE));
}

/// Stands where the button of a desktop-only function would: greyed, with the computer sign.
pub fn desktop_button(ui: &mut egui::Ui, th: &ddc_ui::Theme, cat: &ddc_ui::Catalog, label: &str) -> egui::Response {
    let ink = th.c("text.secondary");
    let text = ddc_ui::rtl::display(label).into_owned();
    let galley = ui.painter().layout_no_wrap(text, th.font(ddc_ui::theme::Role::Label), ink);
    let size = egui::vec2(galley.size().x.ceil() + SIGN.x + 26.0, ui.spacing().interact_size.y.max(galley.size().y + 8.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, label));
    ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0, th.c("border.subtle")), egui::StrokeKind::Inside);
    ui.painter().galley(egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0), galley, ink);
    sign(ui.painter(), egui::Rect::from_center_size(egui::pos2(rect.right() - 8.0 - SIGN.x / 2.0, rect.center().y), SIGN), ink);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(cat.t(ONLY));
    if resp.clicked() {
        open_desktop_page(ui.ctx());
    }
    resp
}

/// The same on a greyed menu row, which is drawn already: the sign at its far end, and the press.
pub fn desktop_mark(ui: &egui::Ui, th: &ddc_ui::Theme, row: &egui::Response) {
    let x = if crate::ui_lang().is_rtl() { row.rect.left() + 8.0 + SIGN.x / 2.0 } else { row.rect.right() - 8.0 - SIGN.x / 2.0 };
    sign(ui.painter(), egui::Rect::from_center_size(egui::pos2(x, row.rect.center().y), SIGN), th.c("text.secondary"));
    if row.hovered() && ui.input(|i| i.pointer.primary_clicked()) {
        open_desktop_page(ui.ctx());
    }
}

/// Greys the ribbon buttons of the commands in [`OFF`].
pub fn grey(ribbon: &mut ddc_ui::widgets::ribbon::Ribbon, cat: &ddc_ui::Catalog) {
    for id in OFF.iter().filter(|id| off(id).is_some()) {
        ribbon.blocked.insert((*id).to_string(), cat.t(ONLY_RIBBON));
    }
}

/// Commands that write or read a file by its path and have no in-memory form.
// the ERP link waits for a file from a system dialog and works on threads
const OFF: [&str; 11] = [
    "data.sync_xlsx", "data.merge_file", "data.export_gbxml", "data.export_idf", "view3d.share", "erp.connect",
    "file.own_copy", "file.bring_changes",
    // SQLite compares files by path; the page has its models in memory only
    "data.compare_version",
    // a delivery is written into folders of the disk
    "file.deliver",
    // a page is updated by its host
    "help.check_update",
];

#[cfg(test)]
thread_local! {
    static PLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static GOT: std::cell::RefCell<Vec<(String, Vec<u8>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Tests: this thread runs as the page does.
#[cfg(test)]
pub(crate) fn play(on: bool) {
    PLAY.with(|p| p.set(on));
}

/// Tests: what this thread's page downloaded since the last call.
#[cfg(test)]
pub(crate) fn downloaded() -> Vec<(String, Vec<u8>)> {
    GOT.with(|g| std::mem::take(&mut *g.borrow_mut()))
}

/// This build runs in a page.
pub fn in_browser() -> bool {
    #[cfg(test)]
    if PLAY.with(|p| p.get()) {
        return true;
    }
    cfg!(target_arch = "wasm32")
}

/// The reason (text key) the browser edition cannot run command `id`.
pub fn off(id: &str) -> Option<&'static str> {
    (in_browser() && OFF.contains(&id)).then_some(DESKTOP)
}

/// Hover text of the menu row of `id`: the reason where the browser cannot run it. A greyed menu
/// row is still an enabled widget for the toolkit, so its disabled-hover text never shows.
pub fn tip(id: &str, usual: &str) -> String {
    off(id).map_or_else(|| usual.to_string(), |_| crate::tr(ONLY, &[]))
}

/// Download name: the project's name with `ext`.
pub fn file_name(a: &EditorApp, ext: &str) -> String {
    let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
    format!("{}.{ext}", crate::data_ui::safe_stem(&name))
}

/// Stages of an IFC save in the browser, one frame each.
pub const SAVE_STAGES: &[&str] = &["save.stage.write", "save.stage.verify"];

/// One stage of a browser save, called once per frame until it says it is done (`Ok(true)`);
/// a long stage does a share per call and counts it on the progress.
pub type Step = Box<dyn FnMut(&mut EditorApp, &crate::jobs::Progress) -> Result<bool, String>>;

/// The time a stage may take in one frame before it hands the frame back.
pub const FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(120);
/// Gets the outcome once every stage ran or one failed; not called after a Cancel.
pub type Done = Box<dyn FnOnce(&mut EditorApp, Result<(), String>)>;

/// A save in the browser: no threads, so it moves one stage per frame and the frame between
/// them draws its card; Cancel takes effect between stages.
struct WebSave {
    name: String,
    stages: &'static [&'static str],
    /// The card was drawn once; the work starts on the next frame.
    shown: bool,
    steps: std::collections::VecDeque<Step>,
    done: Option<Done>,
    watch: crate::jobs::Watch,
}

thread_local! {
    static SAVE: std::cell::RefCell<Option<WebSave>> = const { std::cell::RefCell::new(None) };
}

/// Starts a staged browser save: `steps[i]` runs in its own frame under `stages[i]`.
pub fn run_steps(a: &mut EditorApp, title: &'static str, stages: &'static [&'static str], name: String, steps: Vec<Step>, done: Done) {
    if saving() {
        a.ed.status = Some(a.sh.cat.t("job.busy"));
        return;
    }
    let ctl = crate::jobs::Progress::new();
    ctl.phase(stages[0], 0.0, 1.0 / stages.len() as f32);
    let w = WebSave {
        name,
        stages,
        shown: false,
        steps: steps.into(),
        done: Some(done),
        watch: crate::jobs::Watch::new(title, ctl),
    };
    SAVE.with(|s| *s.borrow_mut() = Some(w));
}

/// The open model as IFC, downloaded; the card shows the stages, the outcome goes to the status line.
pub fn ifc(a: &mut EditorApp, schema: ddc_io::ifc::IfcSchema) {
    use std::{cell::RefCell, rc::Rc};
    let name = file_name(a, "ifc");
    let opts = Rc::new(crate::save::job::exchange(schema));
    let draft = Rc::new(RefCell::new(None));
    let (d1, d2, o1, o2) = (draft.clone(), draft, opts.clone(), opts);
    let (n1, n2, n3) = (name.clone(), name.clone(), name.clone());
    let lost = Rc::new(RefCell::new(Vec::new()));
    let lost2 = lost.clone();
    let steps: Vec<Step> = vec![
        Box::new(move |a: &mut EditorApp, _: &crate::jobs::Progress| {
            *d1.borrow_mut() = Some(ddc_io::ifc::export_ifc_draft(&a.ed.model, &o1)?.named(&n1));
            Ok(true)
        }),
        Box::new(move |_a: &mut EditorApp, _: &crate::jobs::Progress| {
            let d = d2.borrow_mut().take().ok_or("no draft")?;
            let (text, warnings) = ddc_io::ifc::finish_ifc_draft(d, &o2)?;
            *lost2.borrow_mut() = crate::export_job::left_out(&warnings);
            for x in &warnings {
                eprintln!("IFC: {x}");
            }
            download(&n2, text.as_bytes()).map(|()| true)
        }),
    ];
    let done: Done = Box::new(move |a: &mut EditorApp, done: Result<(), String>| {
        if done.is_ok() {
            crate::help::tutorial::note_wrote(crate::help::tutorial::Wrote::Ifc);
            crate::star::succeeded(a);
        }
        let lost = lost.borrow();
        let ok = done.is_ok();
        a.ed.status = Some(match done {
            Ok(()) if !lost.is_empty() => {
                a.sh.cat.tf("mx.partial", &[("fmt", "IFC"), ("n", &lost.len().to_string()), ("path", &n3)])
            }
            Ok(()) => a.sh.cat.tf("data_export.web.saved", &[("file", &n3)]),
            Err(e) => a.sh.cat.tf("mx.failed", &[("fmt", "IFC"), ("error", &e)]),
        });
        if ok {
            crate::export_job::say_named(&mut a.ed.status, &a.sh.cat, &lost);
            if let Some(note) = crate::export_job::links_note(&a.sh.cat, &a.ed.model) {
                crate::export_job::say_also(&mut a.ed.status, &note);
            }
        }
    });
    run_steps(a, "job.title.export", SAVE_STAGES, name, steps, done);
}

/// Per frame: one stage of a running browser save at most.
pub fn pump(a: &mut EditorApp) {
    let Some(mut w) = SAVE.with(|s| s.borrow_mut().take()) else {
        return;
    };
    if w.watch.ctl.is_cancelled() {
        a.ed.status = Some(a.sh.cat.t("job.cancelled"));
        return;
    }
    if !w.shown {
        w.shown = true;
        SAVE.with(|s| *s.borrow_mut() = Some(w));
        return;
    }
    let Some(step) = w.steps.front_mut() else {
        return;
    };
    let r = step(a, &w.watch.ctl);
    if matches!(r, Ok(false)) {
        SAVE.with(|s| *s.borrow_mut() = Some(w));
        return;
    }
    w.steps.pop_front();
    let r = r.map(|_| ());
    if r.is_ok() && !w.steps.is_empty() {
        let n = w.stages.len() as f32;
        let k = (w.stages.len() - w.steps.len()).min(w.stages.len() - 1);
        w.watch.ctl.phase(w.stages[k], k as f32 / n, (k + 1) as f32 / n);
        SAVE.with(|s| *s.borrow_mut() = Some(w));
        return;
    }
    if let Some(done) = w.done.take() {
        done(a, r);
    }
}

/// The running browser save for the status bar and the task card.
pub fn save_view(_a: &EditorApp) -> Option<crate::jobs::JobView> {
    SAVE.with(|s| s.borrow().as_ref().map(|w| w.watch.view(w.stages, Some(w.name.clone()))))
}

/// Cancel on the card: the save stops before its next stage and nothing is downloaded.
pub fn save_cancel(_a: &mut EditorApp) {
    SAVE.with(|s| {
        if let Some(w) = s.borrow().as_ref() {
            w.watch.ctl.cancel();
        }
    });
}

/// A browser save runs (the frame asks for the next one).
pub fn saving() -> bool {
    SAVE.with(|s| s.borrow().is_some())
}

/// Bytes on their way to a download: in the page they stay outside the program's own memory.
#[cfg(target_arch = "wasm32")]
pub type Data = js_sys::Uint8Array;
#[cfg(not(target_arch = "wasm32"))]
pub type Data = Vec<u8>;

/// As [`download`], for bytes that are there as [`Data`].
#[cfg(not(target_arch = "wasm32"))]
pub fn hand(name: &str, data: Data) -> Result<(), String> {
    download(name, &data)
}

/// Gives `bytes` to the person as the file `name`.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if !crate::file_pick::may_leave(&[ext.to_string()]) {
        return Err(crate::tr("requant.old.title", &[]));
    }
    #[cfg(test)]
    if in_browser() {
        GOT.with(|g| g.borrow_mut().push((name.to_string(), bytes.to_vec())));
        return Ok(());
    }
    let _ = bytes;
    Err(format!("{name}: no browser"))
}

#[cfg(target_arch = "wasm32")]
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    hand(name, Data::from(bytes))
}

#[cfg(target_arch = "wasm32")]
pub fn hand(name: &str, data: Data) -> Result<(), String> {
    let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if !crate::file_pick::may_leave(&[ext.to_string()]) {
        return Err(crate::tr("requant.old.title", &[]));
    }
    click(name, &data).map_err(|e| format!("{name}: {e:?}"))
}

#[cfg(target_arch = "wasm32")]
fn click(name: &str, data: &Data) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::{closure::Closure, JsCast, JsValue};
    let no = || JsValue::from_str("no page");
    let win = web_sys::window().ok_or_else(no)?;
    let doc = win.document().ok_or_else(no)?;
    let parts = js_sys::Array::of1(data);
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.unchecked_into();
    a.set_href(&url);
    a.set_download(name);
    a.click();
    // the browser reads the data after the click: free it a minute later
    let free = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    win.set_timeout_with_callback_and_timeout_and_arguments_0(free.unchecked_ref(), 60_000)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_ui::EXPORT_ROWS;
    use ddc_geom::v2;

    #[test]
    fn the_desktop_link_is_our_releases_page() {
        assert!(DESKTOP_PAGE.starts_with("https://github.com/datadrivenconstruction/"));
    }

    /// The page has no folder for snapshots: past the edit count and the interval nothing is
    /// scheduled, and the status bar does not promise a copy.
    #[test]
    fn autosave_is_off_in_the_page() {
        page(|a| {
            a.prefs.autosave = true;
            a.prefs.autosave_dir = std::env::temp_dir().display().to_string();
            a.prefs.autosave_edits = 1;
            let ctx = egui::Context::default();
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput::default(), |c| a.autosave_tick(c));
            }
            assert!(a.ed.is_dirty() && a.autosave_file().is_none());
            assert_eq!(a.autosave_label(), (a.sh.cat.t("autosave.off"), false));
        });
    }

    /// The frames a browser save takes, to its end.
    fn settle(a: &mut EditorApp) {
        for _ in 0..10 {
            if !saving() {
                return;
            }
            pump(a);
        }
        panic!("the browser save never ended");
    }

    /// Runs `f` as the browser would; gives back what was downloaded.
    fn page(f: impl FnOnce(&mut EditorApp)) -> Vec<(String, Vec<u8>)> {
        PLAY.with(|p| p.set(true));
        GOT.with(|g| g.borrow_mut().clear());
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        let mut a = EditorApp::new(ed, None, "test".into());
        f(&mut a);
        settle(&mut a);
        PLAY.with(|p| p.set(false));
        GOT.with(|g| std::mem::take(&mut *g.borrow_mut()))
    }

    /// A drawing set of two sheets, so the DWG export has something to build.
    fn with_sheets(a: &mut EditorApp) {
        let level = match a.ed.model.level_list().unwrap().first() {
            Some(l) => l.0,
            None => a.ed.model.add_level("Level 1", 0.0).unwrap(),
        };
        let tpl = ddc_model::SheetDef::new("B-101", "Plan");
        a.ed.model.add_plan_sheet_set("Plans", &tpl, &[level], 100.0, (176.4, 172.3)).unwrap();
    }

    /// Frames of the page until the DWG run has ended.
    fn drive(a: &mut EditorApp) {
        let ctx = egui::Context::default();
        for _ in 0..4000 {
            if a.data.dwg.is_none() {
                return;
            }
            let _ = ctx.run(egui::RawInput::default(), |c| crate::dwg_export::window(a, c));
        }
        panic!("the DWG run did not end");
    }

    #[test]
    fn the_dwg_export_is_enabled_in_the_browser_and_downloads_the_desktop_bytes() {
        let mut want = vec![];
        let got = page(|a| {
            assert!(off("data.export_dwg").is_none(), "the menu row is enabled");
            assert_eq!(tip("data.export_dwg", "usual"), "usual", "no refusal text");
            assert!(off("data.sync_xlsx").is_some(), "a book on the disk stays off");
            with_sheets(a);
            let sheets = a.ed.model.sheets().unwrap();
            assert!(!sheets.is_empty(), "the set has sheets");
            want = ddc_io::sheets::model_to_dwg(&a.ed.model, sheets).unwrap().bytes;
            assert!(a.run("data.export_dwg"));
            drive(a);
        });
        assert_eq!(got.len(), 1, "one download");
        assert!(got[0].0.ends_with(".dwg"), "{}", got[0].0);
        assert_eq!(got[0].1, want, "the browser file is the desktop file");
    }

    #[test]
    fn every_export_row_gives_a_file_or_a_reason() {
        // these two open a window that asks first; `the_page_prints_a_pdf_download` and
        // `the_page_downloads_the_book_and_reads_it_back` take them to their files
        let asks = ["data.export_pdf", "data.export_xlsx"];
        for id in asks {
            assert!(off(id).is_none(), "{id}");
        }
        for (id, ..) in EXPORT_ROWS.iter().filter(|r| !asks.contains(&r.0)).copied() {
            let mut said = String::new();
            let got = page(|a| {
                if id == "data.export_dwg" {
                    with_sheets(a);
                }
                assert!(a.run(id), "{id}");
                if id == "data.export_dwg" {
                    drive(a);
                    said = a.sh.toasts.recent(1).first().map(|t| t.2.to_string()).unwrap_or_default();
                }
                if let Some(d) = a.data.mesh.take() {
                    crate::mesh_io::save_dialog(a, &d);
                }
                settle(a);
                said = a.ed.status.clone().unwrap_or_default();
                if let Some(key) = off(id) {
                    assert_eq!(said, a.sh.cat.t(key), "{id}");
                }
            });
            assert!(!said.is_empty(), "{id}: silent");
            let off = OFF.contains(&id);
            assert_eq!(got.len(), usize::from(!off), "{id}: {said}");
            for (name, bytes) in got {
                let start: &[u8] = match id {
                    "data.export_ifc4x3" | "data.export_ifc2x3" | "data.export_step" => b"ISO-10303-21;",
                    "data.export_gltf" | "data.export_render_scene" | "data.export_render_scene_instanced" => b"glTF",
                    "data.export_3mf" => b"PK",
                    "data.export_dwg" => b"AC1015",
                    _ => b"",
                };
                assert!(bytes.len() > 100 && bytes.starts_with(start), "{id}: {name}, {} bytes", bytes.len());
            }
        }
    }

    /// Runs `id` over two equal walls on a level at +3 m; the written glb's JSON and binary.
    fn render_glb(id: &str, setup: impl FnOnce(&mut EditorApp)) -> (serde_json::Value, Vec<u8>) {
        let got = page(|a| {
            let up = a.ed.model.add_level("Upper test", 3.0).unwrap();
            a.ed.level = up;
            a.ed.reload().unwrap();
            a.ed.commit_walls(vec![(v2(0.0, 4.0), v2(4.0, 4.0))]);
            a.ed.commit_walls(vec![(v2(0.0, 8.0), v2(4.0, 8.0))]);
            setup(a);
            assert!(a.run(id), "{id}");
        });
        let b = &got[0].1;
        let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        (serde_json::from_slice(&b[20..20 + n]).unwrap(), b[28 + n..].to_vec())
    }

    fn matrix_of(j: &serde_json::Value, name: &str) -> Vec<f32> {
        let n = j["nodes"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap();
        n["matrix"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect()
    }

    fn near(got: &[f32], want: [f32; 3]) {
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-3), "{got:?} {want:?}");
    }

    #[test]
    fn the_render_scene_is_framed_and_lit_as_the_view_on_an_upper_level() {
        let mut eye = [0.0; 3];
        let (j, _) = render_glb("data.export_render_scene", |a| {
            eye = a.view.camera.eye().to_array();
            a.view.nav.style = ddc_render::VisualStyle::Realistic;
            a.view.settings.sun = ddc_model::SunSetting::Angle { azimuth: 90.0, altitude: 30.0 };
        });
        near(&matrix_of(&j, "View")[12..15], [eye[0], eye[1], eye[2] + 3.0]);
        near(&matrix_of(&j, "Sun")[8..11], [0.866, 0.0, 0.5]);
        assert_eq!(j["extensions"]["KHR_lights_punctual"]["lights"][0]["intensity"], 100_000.0);
        assert!(j.get("extensionsRequired").is_none(), "the default opens everywhere");
    }

    #[test]
    fn an_orthographic_view_is_seen_from_its_render_eye() {
        let (mut eye, mut distance) = ([0.0; 3], 0.0);
        let (j, _) = render_glb("data.export_render_scene", |a| {
            a.view.camera.ortho = true;
            eye = a.view.camera.render_eye().to_array();
            distance = a.view.camera.distance;
        });
        assert_eq!(j["cameras"][0]["type"], "orthographic");
        near(&matrix_of(&j, "View")[12..15], [eye[0], eye[1], eye[2] + 3.0]);
        assert!(j["cameras"][0]["orthographic"]["zfar"].as_f64().unwrap() > f64::from(distance));
    }

    #[test]
    fn instanced_walls_require_the_extension_and_stay_on_their_level() {
        let (j, bin) = render_glb("data.export_render_scene_instanced", |_| {});
        assert_eq!(j["extensionsRequired"], serde_json::json!(["EXT_mesh_gpu_instancing"]));
        let mut heights = vec![];
        for n in j["nodes"].as_array().unwrap() {
            let Some(at) = n["extensions"]["EXT_mesh_gpu_instancing"]["attributes"]["TRANSLATION"].as_u64() else {
                continue;
            };
            let acc = &j["accessors"][at as usize];
            let view = &j["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
            let start = view["byteOffset"].as_u64().unwrap() as usize;
            for i in 0..acc["count"].as_u64().unwrap() as usize {
                let z = start + 12 * i + 8;
                heights.push(f32::from_le_bytes(bin[z..z + 4].try_into().unwrap()));
            }
        }
        assert_eq!(heights.iter().filter(|z| (**z - 3.0).abs() < 1e-3).count(), 2, "{heights:?}");
    }

    #[test]
    fn a_render_export_says_what_the_view_shows_and_the_file_does_not() {
        for (id, noted) in [("data.export_render_scene", true), ("data.export_gltf", false)] {
            page(|a| {
                assert!(a.run(id), "{id}");
                // the browser build writes over the next frames
                settle(a);
                let said = a.ed.status.clone().unwrap_or_default();
                assert_eq!(said.ends_with(&a.sh.cat.t("data_export.render_scene.left_out")), noted, "{id}: {said}");
            });
        }
    }

    #[test]
    fn a_hidden_wall_is_left_out_of_the_render_scene_only() {
        let walls = |j: &serde_json::Value| {
            j["nodes"].as_array().unwrap().iter().filter(|n| n["extras"]["ddc"]["table"] == "wall").count()
        };
        let hide = |a: &mut EditorApp| {
            let id = a.ed.walls.last().unwrap().id;
            a.plan.b.vis.hide(&[crate::editor::Sel::Wall(id)]);
        };
        let all = walls(&render_glb("data.export_render_scene", |_| {}).0);
        assert_eq!(walls(&render_glb("data.export_render_scene", hide).0), all - 1);
        assert_eq!(walls(&render_glb("data.export_gltf", hide).0), all);
    }

    /// A room is a volume in the data export, but only a drawing aid in the view.
    #[test]
    fn a_room_marker_is_left_out_of_the_render_scene_only() {
        let room = |a: &mut EditorApp| {
            let level = a.ed.level;
            let ring = [(10.0, 0.0), (14.0, 0.0), (14.0, 3.0), (10.0, 3.0)];
            a.ed.commit_walls((0..4).map(|i| (v2(ring[i].0, ring[i].1), v2(ring[(i + 1) % 4].0, ring[(i + 1) % 4].1))).collect());
            let spec = ddc_model::RoomSpec {
                level,
                name: "Room".into(),
                number: "1".into(),
                point: (12.0, 1.5),
                height: 3.0,
            };
            a.ed.model.add_room(&spec).unwrap();
            a.ed.reload().unwrap();
        };
        let rooms = |j: &serde_json::Value| {
            j["nodes"].as_array().unwrap().iter().filter(|n| n["extras"]["ddc"]["table"] == "room").count()
        };
        assert_eq!(rooms(&render_glb("data.export_gltf", room).0), 1);
        assert_eq!(rooms(&render_glb("data.export_render_scene", room).0), 0);
    }

    #[test]
    fn the_two_ifc_schemas_are_the_ones_asked_for() {
        for (id, schema) in [("data.export_ifc4x3", "IFC4X3"), ("data.export_ifc2x3", "IFC2X3")] {
            let got = page(|a| assert!(a.run(id)));
            let text = String::from_utf8_lossy(&got[0].1);
            assert!(text.contains(schema), "{id}");
            assert!(text.contains("IFCWALL"), "{id}: the wall is in the file");
        }
    }

    /// The page and the desktop save the same IFC of the same model, header included.
    #[test]
    fn the_page_writes_the_ifc_the_desktop_writes() {
        use ddc_io::ifc::IfcSchema;
        for (id, schema) in [
            ("data.export_ifc4x3", IfcSchema::Ifc4x3),
            ("data.export_ifc4", IfcSchema::Ifc4),
            ("data.export_ifc2x3", IfcSchema::Ifc2x3),
        ] {
            let desk = ddc_model::temp_path("ddc-parity", ".ifc", ddc_model::clock_nanos());
            let got = page(|a| {
                let name = file_name(a, "ifc");
                let o = crate::save::job::exchange(schema);
                ddc_io::ifc::export_ifc_file_with(&a.ed.model, &desk, &name, None, &o).unwrap();
                assert!(a.run(id));
            });
            let want = std::fs::read_to_string(&desk).unwrap();
            let _ = std::fs::remove_file(&desk);
            let have = String::from_utf8(got[0].1.clone()).unwrap();
            let first = want.lines().zip(have.lines()).find(|(w, h)| w != h);
            assert_eq!(first, None, "{id}: desktop line, page line");
            assert_eq!(want.len(), have.len(), "{id}");
        }
    }

    /// The delivery guide waits for an IFC file: a download is one.
    #[test]
    fn a_downloaded_ifc_counts_in_the_guide() {
        let before = crate::help::tutorial::file_counts()[1];
        page(|a| assert!(a.run("data.export_ifc4x3")));
        assert!(crate::help::tutorial::file_counts()[1] > before);
    }

    #[test]
    fn saving_to_ifc_downloads_too() {
        for id in ["file.save_ifc", "file.save_ifc_as", "data.export_ifc"] {
            assert_eq!(page(|a| assert!(a.run(id))).len(), 1, "{id}");
        }
    }

    /// A browser save never holds a frame for the whole export: the command only starts it, the
    /// next frame draws its card, then one stage per frame, each well under half a second; a
    /// Cancel between stages downloads nothing. IFC, glTF and the mesh formats alike.
    #[test]
    fn a_browser_save_moves_one_stage_per_frame_and_cancels_between() {
        use std::time::Duration;
        use web_time::Instant;
        for id in ["file.save_ifc", "data.export_gltf", "data.export_3mf", "data.export_stl", "data.export_obj"] {
            for cancel in [false, true] {
                PLAY.with(|p| p.set(true));
                GOT.with(|g| g.borrow_mut().clear());
                let mut ed = crate::editor::Editor::start_project().unwrap();
                let walls: Vec<_> = (0..40).map(|i| (v2(0.0, i as f64), v2(6.0, i as f64))).collect();
                ed.commit_walls(walls);
                let mut a = EditorApp::new(ed, None, "test".into());
                let before = a.ed.model.content_hash().unwrap();
                let mut longest = Duration::ZERO;
                let t = Instant::now();
                assert!(a.run(id), "{id}");
                if let Some(d) = a.data.mesh.take() {
                    crate::mesh_io::save_dialog(&mut a, &d);
                }
                longest = longest.max(t.elapsed());
                let v = crate::shell::tasks_ui::current(&a).unwrap_or_else(|| panic!("{id}: no card"));
                assert!(v.cancellable, "{id}");
                let mut stages = vec![v.stage];
                let mut frames = 0;
                while saving() {
                    assert!(GOT.with(|g| g.borrow().is_empty()), "{id}: downloaded before its last stage");
                    if cancel && frames == 2 {
                        crate::shell::tasks_ui::cancel(&mut a);
                    }
                    let t = Instant::now();
                    pump(&mut a);
                    longest = longest.max(t.elapsed());
                    frames += 1;
                    if let Some(v) = crate::shell::tasks_ui::current(&a) {
                        if stages.last() != Some(&v.stage) {
                            stages.push(v.stage);
                        }
                    }
                    assert!(frames < 10, "{id}: the save never ended");
                }
                PLAY.with(|p| p.set(false));
                let got = GOT.with(|g| std::mem::take(&mut *g.borrow_mut()));
                assert!(longest < Duration::from_millis(500), "{id}: a frame froze for {longest:?}");
                assert!(frames >= 3, "{id}: the card frame, then a frame per stage: {frames}");
                assert_eq!(a.ed.model.content_hash().unwrap(), before, "{id}: a save reads the model only");
                if cancel {
                    assert!(got.is_empty(), "{id}: a cancel downloads nothing");
                    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()), "{id}");
                } else {
                    assert_eq!(got.len(), 1, "{id}: {:?}", a.ed.status);
                    assert!(stages.len() >= 2, "{id}: {stages:?}");
                }
            }
        }
    }

    /// A big model (2000 walls on 25 levels) in the browser: the bodies are built a share per
    /// frame, every frame stays under half a second, the card counts elements upwards to the
    /// whole, and a Cancel in the middle of the build downloads nothing and changes nothing.
    #[test]
    fn a_big_browser_export_builds_its_bodies_a_share_per_frame() {
        use std::time::Duration;
        use web_time::Instant;
        let mut ed = crate::editor::Editor::start_project().unwrap();
        for k in 0..25 {
            let l = ed.model.add_level(&format!("L{k}"), k as f64 * 3.0).unwrap();
            ed.set_level(l);
            ed.commit_walls((0..80).map(|i| (v2(0.0, i as f64), v2(4.0, i as f64))).collect());
        }
        let walls: i64 = ed.model.sql().query_row("SELECT COUNT(*) FROM wall", [], |r| r.get(0)).unwrap();
        assert!(walls >= 2000, "{walls} walls");
        let level = ed.level;
        let bytes = ed.model.to_bytes().unwrap();
        for id in ["data.export_gltf", "data.export_stl"] {
            for cancel in [false, true] {
                PLAY.with(|p| p.set(true));
                GOT.with(|g| g.borrow_mut().clear());
                let mut ed = crate::editor::Editor::start_project().unwrap();
                ed.model = ddc_model::Model::from_bytes(&bytes).unwrap();
                ed.set_level(level);
                ed.reload().unwrap();
                let mut a = EditorApp::new(ed, None, "test".into());
                let before = a.ed.model.content_hash().unwrap();
                let mut longest = Duration::ZERO;
                let t = Instant::now();
                assert!(a.run(id), "{id}");
                if let Some(d) = a.data.mesh.take() {
                    crate::mesh_io::save_dialog(&mut a, &d);
                }
                longest = longest.max(t.elapsed());
                let (mut build_frames, mut last, mut whole) = (0, 0, 0);
                let mut frames = 0;
                while saving() {
                    let v = crate::shell::tasks_ui::current(&a).expect("the card shows the export");
                    if v.stage == "job.stage.meshes" {
                        assert!(v.counts.0 >= last, "{id}: the count went back {} < {last}", v.counts.0);
                        (last, whole) = (v.counts.0, v.counts.1);
                        if cancel && last > 0 && last < whole {
                            crate::shell::tasks_ui::cancel(&mut a);
                        }
                        build_frames += 1;
                    }
                    let t = Instant::now();
                    pump(&mut a);
                    longest = longest.max(t.elapsed());
                    frames += 1;
                    assert!(frames < 2000, "{id}: the export never ended");
                }
                PLAY.with(|p| p.set(false));
                let got = GOT.with(|g| std::mem::take(&mut *g.borrow_mut()));
                assert!(longest < Duration::from_millis(500), "{id}: a frame froze for {longest:?}");
                assert!(whole >= 2000, "{id}: the card counts elements: {whole}");
                assert!(build_frames > 2, "{id}: the bodies took {build_frames} frames");
                assert_eq!(a.ed.model.content_hash().unwrap(), before, "{id}");
                assert_eq!(a.ed.level, level, "{id}: the view is back on its level");
                if cancel {
                    assert!(got.is_empty(), "{id}: a cancel mid-build downloads nothing");
                    assert!(last < whole, "{id}: cancelled at {last} of {whole}");
                    assert_eq!(a.ed.status.as_deref(), Some(a.sh.cat.t("job.cancelled").as_str()), "{id}");
                } else {
                    assert_eq!(got.len(), 1, "{id}: {:?}", a.ed.status);
                }
            }
        }
    }

    /// Every command of the page works in it or is greyed with its reason: none asks for a dialog
    /// or a thread a page does not have.
    #[test]
    fn a_command_the_page_cannot_run_is_off() {
        let mut dead = vec![];
        let (now, seen) = std::sync::mpsc::channel::<String>();
        // names a command that hangs in a file the CI job prints at its end: a line on stderr would
        // tear the result lines of the tests, and the captured output of a hang is never shown
        let file = std::env::var_os("RUNNER_TEMP").map_or_else(std::env::temp_dir, Into::into).join("hung_commands.txt");
        std::thread::spawn(move || {
            let mut last = String::new();
            loop {
                match seen.recv_timeout(std::time::Duration::from_secs(60)) {
                    Ok(id) => last = id,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let _ = std::fs::write(&file, format!("command {last} runs for over 60 seconds\n"));
                    }
                    Err(_) => return,
                }
            }
        });
        page(|a| {
            let ids: Vec<String> = a.sh.reg.all().iter().map(|c| c.id.clone()).collect();
            for (id, picked) in ids.iter().filter(|id| off(id).is_none()).flat_map(|id| [(id.clone(), false), (id.clone(), true)]) {
                let mut ed = crate::editor::Editor::start_project().unwrap();
                ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
                let mut a = EditorApp::new(ed, None, "test".into());
                if picked {
                    a.ed.selection = a.ed.walls.iter().map(|w| crate::editor::Sel::Wall(w.id)).collect();
                }
                crate::file_pick::refused();
                crate::jobs::threads_asked();
                let _ = now.send(id.clone());
                a.run(&id);
                // a `Job` runs on a later frame of a page, see `Job::spawn`
                let threads: Vec<_> = crate::jobs::threads_asked().into_iter().filter(|t| !t.starts_with("job-")).collect();
                if crate::file_pick::refused() || !threads.is_empty() {
                    dead.push(format!("{id} {threads:?}"));
                }
                settle(&mut a);
            }
        });
        assert!(dead.is_empty(), "{} commands do nothing in the page:\n{}", dead.len(), dead.join("\n"));
    }

    /// A command that would open a system dialog says why nothing opened.
    #[test]
    fn a_dialog_the_browser_does_not_have_is_reported() {
        let mut said = None;
        page(|a| {
            let ctx = egui::Context::default();
            assert!(crate::file_pick::Dlg::new().pick_file().is_none());
            a.ed.status = None;
            crate::file_pick::frame(a, &ctx);
            said = a.ed.status.clone();
            assert_eq!(said, Some(a.sh.cat.t(DESKTOP)));
        });
        assert!(said.is_some());
    }

    /// "Show in folder" and "Open" of a saved file: a page has neither, and says so.
    #[test]
    fn a_folder_the_browser_cannot_show_is_reported() {
        page(|_| {
            let p = std::path::Path::new("Downloads/a.xlsx");
            for (name, open) in [
                ("save strip", crate::save::report::open_folder as fn(&std::path::Path)),
                ("book folder", crate::shell::xlsx_head::show_in_folder),
                ("book", crate::shell::xlsx_job::open_book),
                ("file", crate::gfx::open_path),
            ] {
                crate::file_pick::refused();
                open(p);
                assert!(crate::file_pick::refused(), "{name}: silent");
            }
        });
    }

    /// A save dialog answers at once; what the export writes there is downloaded in the next frame.
    #[test]
    fn a_file_written_where_the_save_dialog_said_is_downloaded() {
        let got = page(|a| {
            let d = crate::file_pick::Dlg::new().add_filter("CSV", &["csv"]).set_file_name("List 1/2");
            let p = d.save_file().unwrap();
            std::fs::write(&p, b"a;b").unwrap();
            crate::file_pick::frame(a, &egui::Context::default());
            assert!(!p.exists(), "handed over");
        });
        assert_eq!(got, [("List 1_2.csv".to_string(), b"a;b".to_vec())]);
    }

    #[test]
    fn a_stored_draft_clears_unsaved_until_the_next_edit() {
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        assert!(ed.is_dirty());
        let mark = ed.save_mark();
        assert!(ed.draft_saved(mark));
        assert!(!ed.is_dirty());
        assert!(ed.project.path().is_none(), "a draft is no file");
        // edited while the host was storing: still unsaved
        ed.commit_walls(vec![(v2(0.0, 3.0), v2(5.0, 3.0))]);
        let mark = ed.save_mark();
        ed.commit_walls(vec![(v2(0.0, 6.0), v2(5.0, 6.0))]);
        assert!(ed.draft_saved(mark));
        assert!(ed.is_dirty());
        // a draft of another model says nothing about this one
        ed.new_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        assert!(ed.is_dirty() && !ed.draft_saved(mark) && ed.is_dirty());
    }

    /// The page tells the editor; an older editor without the call still saves.
    #[test]
    fn the_page_reports_a_stored_draft() {
        assert!(include_str!("../../../tools/web/entry.js").contains("ed.mark_saved?.();"));
        assert!(include_str!("web.rs").contains("pub fn mark_saved("));
    }

    #[test]
    fn a_greyed_row_says_why_on_hover() {
        page(|_| {
            for id in OFF {
                assert_eq!(tip(id, "usual"), crate::tr(ONLY, &[]), "{id}");
            }
            assert_eq!(tip("data.export_stl", "usual"), "usual");
        });
        assert_eq!(tip(OFF[0], "usual"), "usual", "desktop");
        for (file, src) in [("project_ui.rs", include_str!("project_ui.rs")), ("panels.rs", include_str!("shell/panels.rs"))] {
            assert!(src.contains("crate::web_files::tip(id, "), "{file}");
        }
    }

    #[test]
    fn the_desktop_greys_nothing() {
        assert!(!in_browser());
        assert!(EXPORT_ROWS.iter().all(|r| off(r.0).is_none()));
    }

    /// An entry of `OFF` that names no command would leave the renamed one running in the page.
    #[test]
    fn every_off_command_exists_and_says_why() {
        page(|a| {
            for id in OFF {
                assert!(a.sh.reg.get(id).is_some(), "{id}: not a command");
                a.ed.status = None;
                a.run(id);
                assert_eq!(a.ed.status, Some(a.sh.cat.t(DESKTOP)), "{id}");
            }
        });
    }

    /// One frame with `add` in a panel; the texts and links it left.
    fn shown(events: Vec<egui::Event>, ctx: &egui::Context, add: &mut dyn FnMut(&mut egui::Ui)) -> (egui::FullOutput, Option<String>) {
        let raw = egui::RawInput { events, ..Default::default() };
        let out = ctx.run(raw, |c| {
            egui::CentralPanel::default().show(c, |ui| add(ui));
        });
        let url = out.platform_output.commands.iter().find_map(|c| match c {
            egui::OutputCommand::OpenUrl(u) => Some(u.url.clone()),
            _ => None,
        });
        (out, url)
    }

    #[test]
    fn a_press_on_a_greyed_desktop_button_opens_the_download_page() {
        let mut th = ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let cat = ddc_ui::Catalog::new(crate::start_lang());
        let ctx = egui::Context::default();
        th.apply(&ctx);
        let mut at = egui::Pos2::ZERO;
        let mut add = |ui: &mut egui::Ui| at = desktop_button(ui, &th, &cat, "Re-import").rect.center();
        assert_eq!(shown(Vec::new(), &ctx, &mut add).1, None);
        let p = at;
        let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut add = |ui: &mut egui::Ui| {
            desktop_button(ui, &th, &cat, "Re-import");
        };
        shown(vec![egui::Event::PointerMoved(p), button(true)], &ctx, &mut add);
        assert_eq!(shown(vec![button(false)], &ctx, &mut add).1.as_deref(), Some(DESKTOP_PAGE));
    }

    /// The ribbon says before the click which buttons only the desktop program has.
    #[test]
    fn the_ribbon_greys_desktop_commands_in_the_page_only() {
        page(|a| {
            // as the frames do: the first one and each selection or edit rebuild the greyed set
            for selected in [false, true] {
                if selected {
                    a.ed.selection = a.ed.walls.iter().map(|w| crate::editor::Sel::Wall(w.id)).collect();
                    a.ed.revision += 1;
                }
                a.sync_caps_block();
                for id in OFF {
                    assert_eq!(a.sh.ribbon.blocked_reason(&a.sh.reg, id), Some(a.sh.cat.t(ONLY_RIBBON).as_str()), "{id}");
                }
            }
        });
        let mut a = EditorApp::new(crate::editor::Editor::start_project().unwrap(), None, "test".into());
        a.sync_caps_block();
        assert!(OFF.iter().all(|id| a.sh.ribbon.blocked_reason(&a.sh.reg, id).is_none()));
    }
}
