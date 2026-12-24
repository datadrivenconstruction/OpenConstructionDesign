// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Export family or type": the family of a selected component, door or window, or the one in the
//! family editor, as STEP, glTF or an IFC type; each choice says what the file holds.

use std::cell::RefCell;

use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::Button;
use egui::RichText;

use crate::editor::family_swap::comp_of;
use crate::editor::{Editor, Sel};
use crate::shell::EditorApp;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Subject {
    pub def: String,
    pub name: String,
    pub ty: Option<String>,
}

thread_local! {
    static OPEN: RefCell<Option<Subject>> = const { RefCell::new(None) };
}

/// (button label key or plain format name, what the file holds, extension)
const FORMATS: [(Option<&str>, &str, &str); 3] = [
    (None, "fam_export.step_note", "step"),
    (None, "fam_export.gltf_note", "glb"),
    (Some("fam_export.ifc"), "fam_export.ifc_note", "ifc"),
];

/// The component behind the first selected element.
pub(crate) fn selected_comp(ed: &Editor) -> Option<i64> {
    match ed.selection.first()? {
        Sel::Comp(id) => Some(*id),
        Sel::Opening(id) => comp_of(&ed.model, "opening", *id),
        _ => None,
    }
}

fn subject(ed: &Editor) -> Option<Subject> {
    let m = &ed.model;
    let ctype = m.component(selected_comp(ed)?).ok()?.ctype;
    let q = "SELECT f.id, f.name, t.name FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id=?1";
    let (id, name, ty): (i64, String, String) =
        m.sql().query_row(q, [ctype], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
    Some(Subject { def: m.family_def(id).ok()?, name, ty: Some(ty) })
}

pub(crate) fn open(s: Subject) {
    OPEN.with(|o| *o.borrow_mut() = Some(s));
}

/// The bytes of the file of extension `ext`.
pub(crate) fn bytes(s: &Subject, ext: &str) -> Result<Vec<u8>, String> {
    let ty = s.ty.as_deref();
    match ext {
        "ifc" => ddc_io::ifc::export_family_type(&s.def, ty, ddc_io::ifc::IfcSchema::Ifc4).map(String::into_bytes),
        e => ddc_io::family_export::file_bytes(&s.def, e, ty),
    }
}

fn save(app: &mut EditorApp, s: Subject, ext: &'static str) {
    let stem: String = [Some(s.name.as_str()), s.ty.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("_")
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let label = match ext {
        "glb" => "glTF",
        "step" => "STEP",
        _ => "IFC",
    };
    let d = crate::file_pick::Dlg::new().add_filter(label, &[ext]).set_file_name(format!("{stem}.{ext}"));
    d.save_file_then(app, move |a, path| {
        let Some(mut p) = path else { return };
        if p.extension().is_none() {
            p.set_extension(ext);
        }
        let done = bytes(&s, ext)
            .and_then(|b| ddc_io::fsutil::replace_durably_bytes(&p, &b).map_err(|e| e.to_string()));
        a.ed.status = Some(match done {
            Ok(()) => a.sh.cat.tf("complib.card.saved", &[("file", &p.display().to_string())]),
            Err(e) => e,
        });
    });
}

pub(crate) fn windows(ctx: &egui::Context, app: &mut EditorApp) {
    let Some(s) = OPEN.with(|o| o.borrow().clone()) else { return };
    let mut open = true;
    let mut picked = None;
    let (th, cat) = (&app.sh.theme, &app.sh.cat);
    crate::ui_kit::Dialog::new("family_export", cat.t("cmd.comp.family_export"), crate::ui_kit::DialogSize::Form)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(match &s.ty {
                Some(t) => format!("{} : {t}", s.name),
                None => s.name.clone(),
            });
            for (key, note, ext) in FORMATS {
                ui.add_space(space::SM);
                let label = key.map_or_else(|| (if ext == "glb" { "glTF" } else { "STEP" }).to_string(), |k| cat.t(k).to_string());
                if Button::secondary(&label).show(ui, th).clicked() {
                    picked = Some(ext);
                }
                ui.label(RichText::new(cat.t(note)).font(th.font(Role::Caption)).color(th.c("text.secondary")));
            }
        });
    if !open || picked.is_some() {
        OPEN.with(|o| *o.borrow_mut() = None);
    }
    if let Some(ext) = picked {
        save(app, s, ext);
    }
}

fn open_selected(app: &mut EditorApp) {
    match subject(&app.ed) {
        Some(s) => open(s),
        None => app.ed.status = Some(crate::tr("fam_export.nothing", &[])),
    }
}

pub fn register(app: &mut EditorApp) {
    app.register_command("comp.family_export", open_selected);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: &str = "family Desk
category furniture
param Width length type 1200mm
type \"Narrow\" Width=900mm
type \"Wide\" Width=1800mm
extrude Board rect(0, 0, Width, 600mm) z(0, 40mm)
";

    /// A project with one "Wide" desk, selected.
    fn desk_selected() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        let fid = ed.model.load_family(DESK).unwrap();
        let ty = ed.model.comp_type_id(fid, "Wide").unwrap().unwrap();
        let level = ed.model.add_level("Test level", 9.0).unwrap();
        let comp = ed.model.add_component(&ddc_model::CompSpec::at(level, ty, 1.0, 1.0)).unwrap();
        ed.selection = vec![Sel::Comp(comp)];
        ed
    }

    #[test]
    fn the_menu_of_a_component_offers_its_family_and_type_in_three_formats() {
        let ed = desk_selected();
        let reg = ddc_ui::Registry::builtin();
        let menu = crate::quick::menu::items(&ed, &reg, None, false, 0, &|_| true);
        assert!(menu.iter().any(|i| i == "comp.family_export"), "{menu:?}");
        let s = subject(&ed).unwrap();
        assert_eq!((s.name.as_str(), s.ty.as_deref()), ("Desk", Some("Wide")));
        assert!(bytes(&s, "step").unwrap().starts_with(b"ISO-10303-21;"));
        assert!(bytes(&s, "glb").unwrap().starts_with(b"glTF"));
    }

    #[test]
    fn the_ifc_type_file_holds_the_chosen_type_and_no_placed_element() {
        let s = subject(&desk_selected()).unwrap();
        let ifc = String::from_utf8(bytes(&s, "ifc").unwrap()).unwrap();
        assert!(ifc.contains("FILE_SCHEMA(('IFC4'))"), "{}", &ifc[..300]);
        assert_eq!(ifc.matches("=IFCFURNITURETYPE(").count(), 1, "one type object");
        assert!(ifc.contains("'Wide'") && !ifc.contains("'Narrow'"));
        assert!(ifc.contains("=IFCREPRESENTATIONMAP("), "with its geometry");
        assert!(!ifc.contains("=IFCFURNITURE(") && !ifc.contains("=IFCRELDEFINESBYTYPE("));
    }
}
