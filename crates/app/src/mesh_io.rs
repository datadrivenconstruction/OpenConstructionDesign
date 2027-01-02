// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mesh exchange in the editor: STL/OBJ (and, in builds with
//! `dxf-export`, DXF) export of the whole model or the selection from the glTF export bodies,
//! and reading glTF/STEP/STL/OBJ files on a worker for the open and import paths.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ddc_io::meshx::{MeshSet, Units};
use ddc_ui::widgets;
use egui;

use crate::editor::Editor;
use crate::jobs::Progress;
use crate::shell::EditorApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    Stl,
    Obj,
    #[cfg(feature = "dxf-export")]
    Dxf,
    /// Exact solids.
    Step,
    /// 3MF core with the watertight check.
    ThreeMf,
}

impl Fmt {
    pub fn ext(self) -> &'static str {
        match self {
            Fmt::Stl => "stl",
            Fmt::Obj => "obj",
            #[cfg(feature = "dxf-export")]
            Fmt::Dxf => "dxf",
            Fmt::Step => "step",
            Fmt::ThreeMf => "3mf",
        }
    }

    pub fn of_ext(e: &str) -> Option<Self> {
        match e.to_ascii_lowercase().as_str() {
            "stl" => Some(Fmt::Stl),
            "obj" => Some(Fmt::Obj),
            #[cfg(feature = "dxf-export")]
            "dxf" => Some(Fmt::Dxf),
            "step" | "stp" => Some(Fmt::Step),
            "3mf" => Some(Fmt::ThreeMf),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Fmt::Stl => "STL",
            Fmt::Obj => "OBJ",
            #[cfg(feature = "dxf-export")]
            Fmt::Dxf => "DXF",
            Fmt::Step => "STEP",
            Fmt::ThreeMf => "3MF",
        }
    }
}

/// Options only some formats read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    pub schema: ddc_io::step::write::Schema,
    pub policy: ddc_io::threemf::Policy,
}

/// What a finished export wrote.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub parts: usize,
    pub triangles: usize,
    /// Bodies that could not be built exactly, one line each.
    pub issues: Vec<String>,
    /// STEP: solids written with exact faces, and the notes of those written as planar faces.
    pub exact: usize,
    pub faceted: Vec<String>,
}

/// Element keys (`<table>:<id>`) of the selection.
pub fn selection_keys(ed: &Editor) -> HashSet<String> {
    ed.selection
        .iter()
        .filter_map(|s| crate::phase_ui::sel_ref(*s))
        .map(|(t, id)| format!("{t}:{id}"))
        .collect()
}

/// The bodies the glTF export builds, flattened; `only`: keep these element keys.
pub fn mesh_set(
    ed: &mut Editor,
    title: &str,
    only: Option<&HashSet<String>>,
) -> Result<(MeshSet, Vec<String>), String> {
    mesh_set_ctl(ed, title, only, None)
}

/// [`mesh_set`] that counts levels into `ctl` and stops on its cancel.
fn mesh_set_ctl(
    ed: &mut Editor,
    title: &str,
    only: Option<&HashSet<String>>,
    ctl: Option<&Progress>,
) -> Result<(MeshSet, Vec<String>), String> {
    let x = crate::gltf_export::build_ctl(ed, title, ctl)?;
    let set = MeshSet::from_gltf(&x.gltf);
    let set = match only {
        Some(k) => set.only(k),
        None => set,
    };
    Ok((set, x.issues))
}

/// Writes `path` (OBJ also writes the `.mtl` next to it).
pub fn write(
    ed: &mut Editor,
    title: &str,
    path: &Path,
    fmt: Fmt,
    units: Units,
    only: Option<&HashSet<String>>,
) -> Result<Report, String> {
    write_with(ed, title, path, fmt, units, only, Extra::default())
}

/// [`write`] with the STEP schema and the 3MF watertight policy.
pub fn write_with(
    ed: &mut Editor,
    title: &str,
    path: &Path,
    fmt: Fmt,
    units: Units,
    only: Option<&HashSet<String>>,
    x: Extra,
) -> Result<Report, String> {
    write_ctl(ed, title, path, fmt, units, only, x, None)
}

/// [`write_with`] reporting into `ctl`: levels while the bodies are built, then the write.
#[allow(clippy::too_many_arguments)]
pub fn write_ctl(
    ed: &mut Editor,
    title: &str,
    path: &Path,
    fmt: Fmt,
    units: Units,
    only: Option<&HashSet<String>>,
    x: Extra,
    ctl: Option<&Progress>,
) -> Result<Report, String> {
    let (set, mut issues) = mesh_set_ctl(ed, title, only, ctl)?;
    if let Some(c) = ctl {
        if c.is_cancelled() {
            return Err(crate::jobs::CANCELLED.to_string());
        }
        c.phase("save.stage.write", 0.85, 1.0);
    }
    let (mut exact, mut faceted) = (0, vec![]);
    let credit = ddc_io::site::web::export_credit(&ed.model);
    if set.parts.is_empty() {
        return Err(match only {
            Some(_) => "nothing to export: the selection has no 3D body".into(),
            None => "nothing to export: the model has no 3D body".into(),
        });
    }
    // chosen at the destination: the write below goes to an empty scratch folder
    let mtl = ddc_io::obj::free_mtl_name(path);
    // a Cancel during the write keeps what stood at `path`
    crate::export_job::write_beside(path, ctl, |path| {
        match fmt {
            Fmt::Stl => {
                ddc_io::stl::write_file(&set, units, path)?;
                ddc_io::stl::write_credit(path, &credit)?
            }
            Fmt::Obj => {
                let o = ddc_io::obj::ObjOptions { units, y_up: true };
                ddc_io::obj::write_named(&set, path, &mtl, o, &credit)?
            }
            #[cfg(feature = "dxf-export")]
            Fmt::Dxf => {
                let levels: Vec<(String, f64)> = ed
                    .model
                    .level_list()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|l| (l.1, l.2))
                    .collect();
                let o = ddc_io::mesh_dxf::DxfOptions::standard(&set, &levels, units).with_credit(credit);
                ddc_io::mesh_dxf::write_file(&set, &o, path)?;
            }
            Fmt::Step => {
                let w = ddc_io::step::write::WriteOptions {
                    schema: x.schema,
                    units,
                    stamp: String::new(),
                };
                let o = ddc_io::exact::build::Opts::default();
                // `solid:<id>` and `freeform:<id>` parts are rebuilt exactly, the rest are polyhedra
                let r = ddc_io::exact::model::write_step(&ed.model, &set, false, title, &w, &o, path)?;
                exact = r.exact;
                faceted = r.notes;
            }
            Fmt::ThreeMf => {
                let unit = match units {
                    Units::Millimetre => ddc_io::threemf::Unit::Millimeter,
                    Units::Metre => ddc_io::threemf::Unit::Meter,
                };
                let o = ddc_io::threemf::Options {
                    unit,
                    policy: x.policy,
                    title: title.to_string(),
                    credit,
                };
                let r = ddc_io::threemf::write_file(&set, &o, path)?;
                issues.extend(r.leaky().map(|p| format!("{}: not watertight ({} open, {} bad edges)", p.name, p.open_edges, p.bad_edges)));
            }
        }
        Ok(())
    })?;
    Ok(Report {
        parts: set.parts.len(),
        triangles: set.triangle_count(),
        issues,
        exact,
        faceted,
    })
}

/// The file [`write_with`] would write, in memory, with its name: OBJ comes as a zip with its
/// `.mtl`, STL with map data as one with its credits.
pub fn bytes_with(
    ed: &mut Editor,
    title: &str,
    stem: &str,
    fmt: Fmt,
    units: Units,
    only: Option<&HashSet<String>>,
    x: Extra,
) -> Result<(String, Vec<u8>, Report), String> {
    let (set, issues) = mesh_set(ed, title, only)?;
    encode(&ed.model, set, issues, title, stem, fmt, units, only.is_some(), x)
}

/// The second half of [`bytes_with`]: built bodies to the bytes of a file.
#[allow(clippy::too_many_arguments)]
pub fn encode(
    model: &ddc_model::Model,
    set: MeshSet,
    mut issues: Vec<String>,
    title: &str,
    stem: &str,
    fmt: Fmt,
    units: Units,
    selection: bool,
    x: Extra,
) -> Result<(String, Vec<u8>, Report), String> {
    if set.parts.is_empty() {
        return Err(if selection {
            "nothing to export: the selection has no 3D body".into()
        } else {
            "nothing to export: the model has no 3D body".into()
        });
    }
    let (mut exact, mut faceted) = (0, vec![]);
    let mut name = format!("{stem}.{}", fmt.ext());
    let credit = ddc_io::site::web::export_credit(model);
    let bytes = match fmt {
        Fmt::Stl => {
            let stl = ddc_io::stl::write_binary(&set, units)?;
            #[cfg(feature = "link")]
            let stl = if credit.is_empty() {
                stl
            } else {
                let files = [(name.clone(), stl), (format!("{stem}.credits.txt"), ddc_io::stl::credit_text(&credit).into_bytes())];
                name = format!("{stem}.stl.zip");
                crate::link::package::zip_bytes(&files, &|_| false)?
            };
            stl
        }
        Fmt::Obj => {
            let mtl_name = ddc_io::obj::mtl_name(stem);
            let (obj, mtl) = ddc_io::obj::write(&set, &mtl_name, ddc_io::obj::ObjOptions { units, y_up: true })?;
            let obj = ddc_io::obj::credited(obj, &credit);
            #[cfg(feature = "link")]
            {
                let files = [(name.clone(), obj.into_bytes()), (mtl_name, mtl.into_bytes())];
                name = format!("{stem}.obj.zip");
                crate::link::package::zip_bytes(&files, &|_| false)?
            }
            #[cfg(not(feature = "link"))]
            {
                drop(mtl);
                obj.into_bytes()
            }
        }
        #[cfg(feature = "dxf-export")]
        Fmt::Dxf => return Err("DXF is written to a file only".into()),
        Fmt::Step => {
            let w = ddc_io::step::write::WriteOptions { schema: x.schema, units, stamp: String::new() };
            let o = ddc_io::exact::build::Opts::default();
            let (doc, r) = ddc_io::exact::model::doc(model, &set, false, title, &o)?;
            exact = r.exact;
            faceted = r.notes;
            ddc_io::step::write::write_credited(&doc, &w, &credit)?.into_bytes()
        }
        Fmt::ThreeMf => {
            let unit = match units {
                Units::Millimetre => ddc_io::threemf::Unit::Millimeter,
                Units::Metre => ddc_io::threemf::Unit::Meter,
            };
            let o = ddc_io::threemf::Options { unit, policy: x.policy, title: title.to_string(), credit };
            let (b, r) = ddc_io::threemf::write(&set, &o)?;
            issues.extend(r.leaky().map(|p| format!("{}: not watertight ({} open, {} bad edges)", p.name, p.open_edges, p.bad_edges)));
            b
        }
    };
    let r = Report { parts: set.parts.len(), triangles: set.triangle_count(), issues, exact, faceted };
    Ok((std::mem::take(&mut name), bytes, r))
}

/// The export options dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Dlg {
    pub fmt: Fmt,
    pub mm: bool,
    pub selection: bool,
    pub extra: Extra,
}

pub fn register(a: &mut EditorApp) {
    a.register_command("data.export_stl", open_stl);
    a.register_command("data.export_obj", open_obj);
    a.register_command("data.export_step", |a| open(a, Fmt::Step));
    a.register_command("data.export_3mf", |a| open(a, Fmt::ThreeMf));
}

fn open_stl(a: &mut EditorApp) {
    open(a, Fmt::Stl);
}

fn open_obj(a: &mut EditorApp) {
    open(a, Fmt::Obj);
}

fn open(a: &mut EditorApp, fmt: Fmt) {
    let selection = !selection_keys(&a.ed).is_empty();
    // STL, STEP and 3MF go to fabrication and printing, which count in millimetres
    a.data.mesh = Some(Dlg {
        fmt,
        mm: matches!(fmt, Fmt::Stl | Fmt::Step | Fmt::ThreeMf),
        selection,
        extra: Extra::default(),
    });
}

/// Opens the dialog the way a command does (layout probes).
pub fn open_for_layout(a: &mut EditorApp, fmt: Fmt) {
    open(a, fmt);
}

pub fn window(a: &mut EditorApp, ctx: &egui::Context) {
    let n_sel = selection_keys(&a.ed).len();
    let (cat, th) = (&a.sh.cat, &a.sh.theme);
    let Some(d) = a.data.mesh.as_mut() else {
        return;
    };
    let (mut open, mut go, mut cancel) = (true, false, false);
    let title = cat.tf("mx.title", &[("fmt", d.fmt.label())]);
    crate::ui_kit::Dialog::new("mx", title, crate::ui_kit::DialogSize::Form)
        .id(egui::Id::new("ddc.mx"))
        .open(&mut open)
        .show(ctx, |ui| {
            crate::ui_kit::section_title(ui, cat.t("mx.scope"));
            let all = cat.t("mx.scope.all");
            let sel = cat.tf("mx.scope.sel", &[("n", &n_sel.to_string())]);
            if n_sel == 0 {
                d.selection = false;
                widgets::radio(ui, th, true, &all);
                crate::off_why::gate(ui, false, "pick", |ui| widgets::radio(ui, th, false, &sel));
            } else if let Some(i) = widgets::radio_group(ui, th, &[&all, &sel], usize::from(d.selection)) {
                d.selection = i == 1;
            }
            crate::ui_kit::section_title(ui, cat.t("mx.units"));
            let (m, mm) = (cat.t("mx.units.m"), cat.t("mx.units.mm"));
            if let Some(i) = widgets::radio_group(ui, th, &[&m, &mm], usize::from(d.mm)) {
                d.mm = i == 1;
            }
            if d.fmt == Fmt::Step {
                use ddc_io::step::write::Schema;
                crate::ui_kit::section_title(ui, cat.t("mx.schema"));
                let (a214, a242) = (cat.t("mx.schema.ap214"), cat.t("mx.schema.ap242"));
                let cur = usize::from(d.extra.schema == Schema::Ap242);
                if let Some(i) = widgets::radio_group(ui, th, &[&a214, &a242], cur) {
                    d.extra.schema = if i == 1 { Schema::Ap242 } else { Schema::Ap214 };
                }
            }
            if d.fmt == Fmt::ThreeMf {
                use ddc_io::threemf::Policy;
                crate::ui_kit::section_title(ui, cat.t("mx.watertight"));
                let keys = ["mx.watertight.report", "mx.watertight.skip", "mx.watertight.require"];
                let labels: Vec<String> = keys.iter().map(|k| cat.t(k)).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                const ALL: [Policy; 3] = [Policy::Report, Policy::Skip, Policy::Require];
                let cur = ALL.iter().position(|p| *p == d.extra.policy).unwrap_or(0);
                if let Some(i) = widgets::radio_group(ui, th, &refs, cur) {
                    d.extra.policy = ALL[i];
                }
            }
            crate::ui_kit::dialog_footer(ui, |ui| {
                go = crate::ui_kit::primary_action(ui, cat.t("mx.export"), None);
                cancel = crate::ui_kit::cancel_button(ui, cat.t("dlg.cancel")).clicked();
            });
        });
    if go {
        let d = a.data.mesh.take().expect("dialog state");
        save(a, &d);
    } else if !open || cancel {
        a.data.mesh = None;
    }
}

fn status(a: &mut EditorApp, key: &str, args: &[(&str, &str)]) {
    a.ed.status = Some(a.sh.cat.tf(key, args));
}

/// `p` with `ext` added unless it ends with it: a dot in a typed name is part of the name.
pub(crate) fn with_ext(p: PathBuf, ext: &str) -> PathBuf {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        return p;
    }
    let mut s = p.into_os_string();
    s.push(".");
    s.push(ext);
    s.into()
}

#[cfg(test)]
pub(crate) fn save_dialog(a: &mut EditorApp, d: &Dlg) {
    save(a, d);
}

fn save(a: &mut EditorApp, d: &Dlg) {
    let name = a.ed.model.project_info().map(|p| p.name).unwrap_or_default();
    let stem = crate::data_ui::safe_stem(&name);
    let ext = d.fmt.ext();
    let web = crate::web_files::in_browser();
    let mut path = PathBuf::from(format!("{stem}.{ext}"));
    if !web {
        let Some(p) = crate::file_pick::Dlg::new()
            .set_title(a.sh.cat.tf("mx.title", &[("fmt", d.fmt.label())]))
            .add_filter(d.fmt.label(), &[ext])
            .set_file_name(format!("{stem}.{ext}"))
            .save_file()
        else {
            return;
        };
        path = with_ext(p, ext);
    }
    let only = d.selection.then(|| selection_keys(&a.ed));
    let units = if d.mm { Units::Millimetre } else { Units::Metre };
    let title = if name.is_empty() { stem.clone() } else { name };
    let fmt = d.fmt.label();
    if web {
        return web_save(a, d, title, stem, units, only);
    }
    // the bodies of the whole model are built on a worker: the window stays live, Esc stops it
    let (kind, extra) = (d.fmt, d.extra);
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let to = path.clone();
    crate::export_job::start(
        a,
        file,
        move |ed, c| write_ctl(ed, &title, &to, kind, units, only.as_ref(), extra, Some(c)),
        move |a, done| report(a, fmt, &path, done),
    );
}

/// The status line of a finished export.
/// In the browser: bodies in one frame, the file in the next, each after the card has drawn.
fn web_save(a: &mut EditorApp, d: &Dlg, title: String, stem: String, units: Units, only: Option<HashSet<String>>) {
    use crate::web_files::Step;
    use std::{cell::RefCell, rc::Rc};
    let (kind, x) = (d.fmt, d.extra);
    let fmt = kind.label();
    let built = Rc::new(RefCell::new(None));
    let out = Rc::new(RefCell::new(None));
    let (b1, b2, o1, o2) = (built.clone(), built, out.clone(), out);
    let t2 = title.clone();
    let sel = only.is_some();
    let shown = format!("{stem}.{}", kind.ext());
    let fallback = PathBuf::from(&shown);
    let share = RefCell::new(None);
    let steps: Vec<Step> = vec![
        Box::new(move |a: &mut EditorApp, c: &Progress| {
            let Some(e) = crate::gltf_export::web_share(&share, &mut a.ed, &title, c)? else {
                return Ok(false);
            };
            let set = MeshSet::from_gltf(&e.gltf);
            let set = match only.as_ref() {
                Some(k) => set.only(k),
                None => set,
            };
            *b1.borrow_mut() = Some((set, e.issues));
            Ok(true)
        }),
        Box::new(move |a: &mut EditorApp, _: &Progress| {
            let (set, issues) = b2.borrow_mut().take().ok_or("no bodies")?;
            let (file, b, r) = encode(&a.ed.model, set, issues, &t2, &stem, kind, units, sel, x)?;
            crate::web_files::download(&file, &b)?;
            *o1.borrow_mut() = Some((file, r));
            Ok(true)
        }),
    ];
    crate::web_files::run_steps(
        a,
        "job.title.export",
        MESH_STAGES,
        shown,
        steps,
        Box::new(move |a: &mut EditorApp, done: Result<(), String>| {
            let got = o2.borrow_mut().take();
            let path = got.as_ref().map(|(f, _)| PathBuf::from(f)).unwrap_or(fallback);
            report(a, fmt, &path, done.and_then(|()| got.map(|(_, r)| r).ok_or_else(String::new)));
        }),
    );
}

/// Stages of a mesh export in the browser.
pub const MESH_STAGES: &[&str] = &["job.stage.meshes", "save.stage.write"];

fn report(a: &mut EditorApp, fmt: &str, path: &Path, done: Result<Report, String>) {
    match done {
        Ok(r) => {
            for i in r.issues.iter().chain(&r.faceted) {
                eprintln!("{fmt}: {i}");
            }
            let shown = path.display().to_string();
            if let (true, Some(first)) = (r.issues.is_empty(), r.faceted.first()) {
                let (e, n) = (r.exact.to_string(), r.faceted.len().to_string());
                status(a, "mx.faceted", &[("fmt", fmt), ("path", &shown), ("exact", &e), ("n", &n), ("first", first)]);
            } else if r.issues.is_empty() {
                let (p, t) = (r.parts.to_string(), r.triangles.to_string());
                status(a, "mx.saved", &[("fmt", fmt), ("path", &shown), ("parts", &p), ("tris", &t)]);
            } else {
                let n = r.issues.len().to_string();
                status(a, "mx.partial", &[("fmt", fmt), ("path", &shown), ("n", &n)]);
                crate::export_job::say_named(&mut a.ed.status, &a.sh.cat, &r.issues);
            }
            if let Some(note) = crate::export_job::links_note(&a.sh.cat, &a.ed.model) {
                crate::export_job::say_also(&mut a.ed.status, &note);
            }
        }
        Err(e) => status(a, "mx.failed", &[("fmt", fmt), ("error", &e)]),
    }
}

/// A mesh file read on a worker, waiting for the UI thread to write it into the model.
pub type Read = (MeshSet, Vec<String>);

/// True for the extensions the mesh readers take.
pub fn is_mesh(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ddc_io::meshx::READ_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Worker side: read and tessellate. The caller finishes the job: it may still import.
pub fn read(path: &Path, c: &Arc<Progress>) -> Result<Arc<Read>, String> {
    let r = ddc_io::meshx::read_file(path, Some(c))?;
    if c.is_cancelled() {
        return Err(crate::jobs::CANCELLED.to_string());
    }
    Ok(Arc::new(r))
}

/// The status line of a finished mesh import; true when there were notes.
pub fn summary(file: &str, st: &ddc_io::meshx::ImportStats, warns: &[String]) -> (String, bool) {
    let (n, t) = (st.meshes.to_string(), st.triangles.to_string());
    match warns.first() {
        None => (crate::tr("mx.imported", &[("file", file), ("n", &n), ("tris", &t)]), false),
        Some(first) => {
            let w = warns.len().to_string();
            let text = crate::tr("mx.imported_notes", &[("file", file), ("n", &n), ("tris", &t), ("w", &w), ("first", first)]);
            (text, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Sel;
    use crate::wall_tool::{Event, Mode};
    use ddc_geom::v2;

    fn room() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Rect);
        ed.handle(Event::Press(v2(0.0, 0.0)));
        ed.handle(Event::Release(v2(6.0, 4.0)));
        ed.set_mode(Mode::Select);
        assert_eq!(ed.walls.len(), 4);
        ed
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc-mx-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    fn same_box(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3]), tol: f64) {
        for k in 0..3 {
            assert!((a.0[k] - b.0[k]).abs() < tol && (a.1[k] - b.1[k]).abs() < tol, "{a:?} vs {b:?}");
        }
    }

    /// Export STL/OBJ, read back through the import path: triangles and box equal; OBJ keeps
    /// the element key of every wall as its group.
    #[test]
    fn stl_and_obj_round_trip_through_import() {
        let mut ed = room();
        let (set, _) = mesh_set(&mut ed, "room", None).unwrap();
        assert_eq!(set.parts.len(), 4);
        let want = (set.triangle_count(), set.bbox().unwrap());
        for (fmt, units) in [(Fmt::Stl, Units::Metre), (Fmt::Stl, Units::Millimetre), (Fmt::Obj, Units::Metre)] {
            let p = tmp(&format!("room-{}-{units:?}.{}", fmt.ext(), fmt.ext()));
            let r = write(&mut ed, "room", &p, fmt, units, None).unwrap();
            assert_eq!(r.triangles, want.0);
            let (back, _) = ddc_io::meshx::read_file(&p, None).unwrap();
            assert_eq!(back.triangle_count(), want.0, "{fmt:?}");
            same_box(back.bbox().unwrap(), want.1, 1e-4);
            if fmt == Fmt::Obj {
                let keys: HashSet<&str> = back.parts.iter().map(|p| p.key.as_str()).collect();
                for w in &ed.walls {
                    assert!(keys.contains(format!("wall:{}", w.id).as_str()));
                }
            }
            let mut m = ddc_model::Model::open(":memory:").unwrap();
            let st = ddc_io::meshx::import_into(&mut m, &back, "back", None).unwrap();
            assert_eq!(st.triangles, want.0);
        }
    }

    /// Terrain from the elevation service: every mesh format carries its credit, on disk and in
    /// memory; a model without map data writes none and no text beside the STL.
    #[test]
    fn mesh_files_carry_the_credit_of_map_terrain() {
        let mut ed = room();
        let units = Units::Metre;
        let credits = |p: &Path| p.with_extension("credits.txt");
        let written = |ed: &mut Editor, stem: &str, fmt: Fmt| {
            let p = tmp(&format!("{stem}.{}", fmt.ext()));
            let _ = std::fs::remove_file(credits(&p));
            write(ed, "room", &p, fmt, units, None).unwrap();
            p
        };
        let all = [Fmt::Stl, Fmt::Obj, Fmt::Step, Fmt::ThreeMf];
        let model_3mf = |b: Vec<u8>| {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(b)).unwrap();
            let mut s = String::new();
            std::io::Read::read_to_string(&mut z.by_name("3D/3dmodel.model").unwrap(), &mut s).unwrap();
            s
        };
        for fmt in all {
            let p = written(&mut ed, "plain", fmt);
            assert!(!credits(&p).exists());
            let b = std::fs::read(&p).unwrap();
            let t = if fmt == Fmt::ThreeMf { model_3mf(b) } else { String::from_utf8_lossy(&b).into_owned() };
            assert!(!t.contains("Copernicus") && !t.contains("Copyright"), "{fmt:?}");
            let (name, ..) = bytes_with(&mut ed, "room", "plain", Fmt::Stl, units, None, Extra::default()).unwrap();
            assert_eq!(name, "plain.stl");
        }
        let points = vec![(-5.0, -5.0, 0.0), (9.0, -5.0, 0.0), (9.0, 9.0, 1.0), (-5.0, 9.0, 1.0)];
        let spec = ddc_model::TopoSpec { name: format!("{} Munich", crate::site_ctx::MAP_TERRAIN), thickness: 1.0, material: "earth".into(), points, ..Default::default() };
        ed.model.add_toposolid(&spec).unwrap();
        // objects, vertices and triangles a 3MF of this model holds: equal positions of a part are one vertex
        let (set, _) = mesh_set(&mut ed, "room", None).unwrap();
        let (_, r) = ddc_io::threemf::write(&set, &Default::default()).unwrap();
        let distinct = |p: &ddc_io::meshx::Part| p.positions.iter().map(|q| q.map(|c| (c + 0.0).to_bits())).collect::<HashSet<_>>().len();
        let want_3mf = [
            set.parts.len(),
            set.parts.iter().map(distinct).sum(),
            set.triangle_count() - r.parts.iter().map(|c| c.degenerate).sum::<usize>(),
        ];
        assert!(set.parts.len() > 4 && want_3mf.iter().all(|n| *n > 0), "{want_3mf:?}");
        for fmt in all {
            let p = written(&mut ed, "ground", fmt);
            let file = std::fs::read(&p).unwrap();
            let (name, mem, _) = bytes_with(&mut ed, "room", "ground", fmt, units, None, Extra::default()).unwrap();
            for (b, zipped) in [(file, false), (mem, true)] {
                let t = match fmt {
                    Fmt::Stl if !zipped => std::fs::read_to_string(credits(&p)).unwrap(),
                    Fmt::Stl => {
                        assert_eq!(name, "ground.stl.zip");
                        let mut z = zip::ZipArchive::new(std::io::Cursor::new(b)).unwrap();
                        let mut s = String::new();
                        std::io::Read::read_to_string(&mut z.by_name("ground.credits.txt").unwrap(), &mut s).unwrap();
                        assert!(z.by_name("ground.stl").is_ok());
                        s
                    }
                    Fmt::Obj if zipped => {
                        let mut z = zip::ZipArchive::new(std::io::Cursor::new(b)).unwrap();
                        let mut s = String::new();
                        std::io::Read::read_to_string(&mut z.by_name("ground.obj").unwrap(), &mut s).unwrap();
                        s
                    }
                    Fmt::ThreeMf => {
                        let s = model_3mf(b);
                        assert!(s.contains("<metadata name=\"Copyright\">Elevation: "));
                        assert_eq!(["<object ", "<vertex ", "<triangle "].map(|t| s.matches(t).count()), want_3mf);
                        s
                    }
                    _ => String::from_utf8(b).unwrap(),
                };
                assert!(t.contains("Copernicus EU-DEM"), "{fmt:?} {}", &t[..t.len().min(300)]);
            }
            if matches!(fmt, Fmt::Stl | Fmt::Obj) {
                // the files still read back; 3MF has no reader, its content is counted above
                ddc_io::meshx::read_file(&p, None).unwrap();
            }
        }
    }

    #[test]
    fn selection_exports_only_the_chosen_wall() {
        let mut ed = room();
        let id = ed.walls[0].id;
        ed.selection = vec![Sel::Wall(id)];
        let keys = selection_keys(&ed);
        let p = tmp("one.stl");
        let r = write(&mut ed, "room", &p, Fmt::Stl, Units::Metre, Some(&keys)).unwrap();
        assert_eq!(r.parts, 1);
        let (all, _) = mesh_set(&mut ed, "room", None).unwrap();
        let one = all.parts.iter().find(|p| p.key == format!("wall:{id}")).unwrap();
        assert_eq!(r.triangles, one.triangles.len());
        ed.selection.clear();
        let none = HashSet::new();
        let e = write(&mut ed, "room", &tmp("none.stl"), Fmt::Stl, Units::Metre, Some(&none)).unwrap_err();
        assert!(e.contains("selection"), "{e}");
    }

    /// STEP keeps the solid's exact faces next to the faceted walls; 3MF holds every body and
    /// finds them all watertight.
    #[test]
    fn step_and_3mf_from_the_editor() {
        use ddc_geom::arc::BulgeRing;
        use ddc_geom::gsolid::{Form, Frame, Path3, Section};
        use ddc_geom::math::v3;
        let mut ed = room();
        let level = ed.model.level_list().unwrap()[0].0;
        let circle = BulgeRing {
            pts: vec![v2(0.1, 0.0), v2(-0.1, 0.0)],
            bulges: vec![1.0, 1.0],
        };
        let form = Form::Sweep {
            profile: Section { outer: circle, holes: vec![] },
            path: Path3 {
                pts: vec![v3(1.0, 1.0, 1.0), v3(3.0, 1.0, 1.0), v3(4.0, 2.0, 1.0)],
                bulges: vec![0.0, std::f64::consts::FRAC_PI_8.tan()],
                smooth: None,
            },
        };
        let spec = ddc_model::SolidSpec {
            level,
            name: "pipe".into(),
            void: false,
            material: String::new(),
            frame: Frame::default(),
            form,
            ifc: None,
        };
        let id = ed.model.add_solid(&spec).unwrap();
        let vol = ed.model.solid_quantities(id).unwrap().unwrap().volume;
        let p = tmp("room.step");
        let x = Extra {
            schema: ddc_io::step::write::Schema::Ap242,
            ..Extra::default()
        };
        let r = write_with(&mut ed, "room", &p, Fmt::Step, Units::Millimetre, None, x).unwrap();
        assert_eq!((r.exact, r.faceted.len()), (1, 0), "{:?}", r.faceted);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING"));
        let (doc, warns) = ddc_io::step::read_exact(text.as_bytes()).unwrap();
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(doc.parts.len(), 5, "four walls and the pipe");
        let curved = |q: &&ddc_io::exact::Part| q.body.histogram().contains_key(&ddc_io::exact::FaceKind::Nurbs);
        let pipe = doc.parts.iter().find(curved).expect("a part with B-spline faces");
        let v = ddc_io::exact::volume(&pipe.body).unwrap();
        assert!((v - vol).abs() <= 1e-3 * vol, "{v} vs {vol}");
        let p = tmp("room.3mf");
        let r = write(&mut ed, "room", &p, Fmt::ThreeMf, Units::Millimetre, None).unwrap();
        assert_eq!(r.parts, 5);
        assert!(r.issues.is_empty(), "{:?}", r.issues);
        assert!(std::fs::read(&p).unwrap().starts_with(b"PK"));
    }

    #[test]
    fn a_partial_mesh_export_names_what_is_left_out() {
        let mut a = EditorApp::new(room(), None, "test".into());
        let issues = vec!["solid 3: no body".to_string()];
        let r = Report { parts: 1, triangles: 2, issues, exact: 0, faceted: vec![] };
        report(&mut a, "OBJ", Path::new("m.obj"), Ok(r));
        let said = a.ed.status.unwrap();
        assert!(said.contains(&crate::export_job::in_words(&a.sh.cat, "solid 3: no body")), "{said}");
    }

    #[test]
    fn summary_names_the_file_and_the_notes() {
        let st = ddc_io::meshx::ImportStats { meshes: 3, triangles: 36, materials: 1, ids: vec![] };
        let (t, warn) = summary("a.step", &st, &[]);
        assert!(t.contains("a.step") && t.contains("36") && !warn, "{t}");
        let (t, warn) = summary("a.step", &st, &["2 faces skipped".into()]);
        assert!(t.contains("2 faces skipped") && warn, "{t}");
    }
}
