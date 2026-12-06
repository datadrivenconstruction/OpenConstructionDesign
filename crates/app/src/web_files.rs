// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Files in the browser: there is no system dialog and no disk, so an export is built in memory and
//! handed over as a download. What cannot be made that way is refused with a reason, never in silence.

use crate::shell::EditorApp;

/// Text key: the command needs the desktop program.
pub const DESKTOP: &str = "data_export.web.desktop";

/// Commands that write or read a file by its path and have no in-memory form.
const OFF: [&str; 5] = ["data.export_pdf", "data.export_dwg", "data.export_xlsx", "data.import_xlsx", "data.sync_xlsx"];

#[cfg(test)]
thread_local! {
    static PLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static GOT: std::cell::RefCell<Vec<(String, Vec<u8>)>> = const { std::cell::RefCell::new(Vec::new()) };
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
    off(id).map_or_else(|| usual.to_string(), |k| crate::tr(k, &[]))
}

/// Download name: the project's name with `ext`.
pub fn file_name(a: &EditorApp, ext: &str) -> String {
    let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
    format!("{}.{ext}", crate::data_ui::safe_stem(&name))
}

/// The open model as IFC, downloaded; the outcome goes to the status line.
pub fn ifc(a: &mut EditorApp, schema: ddc_io::ifc::IfcSchema) {
    let name = file_name(a, "ifc");
    let done = ddc_io::ifc::export_ifc_with(&a.ed.model, &crate::save::job::exchange(schema))
        .and_then(|(text, warnings)| {
            for w in &warnings {
                eprintln!("IFC: {w}");
            }
            download(&name, text.as_bytes())
        });
    if done.is_ok() {
        crate::help::tutorial::note_wrote(crate::help::tutorial::Wrote::Ifc);
    }
    a.ed.status = Some(match done {
        Ok(()) => a.sh.cat.tf("data_export.web.saved", &[("file", &name)]),
        Err(e) => a.sh.cat.tf("mx.failed", &[("fmt", "IFC"), ("error", &e)]),
    });
}

/// Gives `bytes` to the person as the file `name`.
#[cfg(not(target_arch = "wasm32"))]
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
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
    click(name, bytes).map_err(|e| format!("{name}: {e:?}"))
}

#[cfg(target_arch = "wasm32")]
fn click(name: &str, bytes: &[u8]) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::{closure::Closure, JsCast, JsValue};
    let no = || JsValue::from_str("no page");
    let win = web_sys::window().ok_or_else(no)?;
    let doc = win.document().ok_or_else(no)?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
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

    /// Runs `f` as the browser would; gives back what was downloaded.
    fn page(f: impl FnOnce(&mut EditorApp)) -> Vec<(String, Vec<u8>)> {
        PLAY.with(|p| p.set(true));
        GOT.with(|g| g.borrow_mut().clear());
        let mut ed = crate::editor::Editor::start_project().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
        let mut a = EditorApp::new(ed, None, "test".into());
        f(&mut a);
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
            assert!(off("data.export_pdf").is_some(), "the PDF row stays off");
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
        for (id, ..) in EXPORT_ROWS {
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
                    "data.export_gltf" => b"glTF",
                    "data.export_3mf" => b"PK",
                    "data.export_dwg" => b"AC1015",
                    _ => b"",
                };
                assert!(bytes.len() > 100 && bytes.starts_with(start), "{id}: {name}, {} bytes", bytes.len());
            }
        }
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
            a.ed.status = None;
            crate::file_pick::Dlg::new().save_file_then(a, |_, p| assert!(p.is_none()));
            crate::file_pick::frame(a, &ctx);
            assert_eq!(a.ed.status, said);
            assert_eq!(said, Some(a.sh.cat.t(DESKTOP)));
        });
        assert!(said.is_some());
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
                assert_eq!(tip(id, "usual"), crate::tr(DESKTOP, &[]), "{id}");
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
}
