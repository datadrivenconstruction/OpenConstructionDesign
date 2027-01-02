// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Project browser: groups "Grids and reference planes", "Families"
//! (Category → Family → Type), "Systems" (network kind → system → segments), "Rooms",
//! tree search. Also the state of the browser windows and `register()` of their commands.
//! Right-click on a type: "Select all instances" (in view / in project), "Replace type…" (`replace_type`).
use crate::fault::Said as _;
use super::library_ai;
use super::library_card;
use super::library_fav::Marks;
use super::library_win::{self, Library};
use super::param_editor::{self, Draft};
use super::prop_rows::{self, Cached};
use super::replace_type;
use super::type_dialog::{self, Fam, TypeDraft};
use super::type_drag::{self, TypeDrag};
use super::EditorApp;
use crate::editor::{Editor, Sel};
use crate::ui_kit as kit;
use crate::ui_kit::KitScroll as _;
use crate::tools::component::Pick;
use crate::units::Units;
use ddc_model::Model;
use ddc_ui::theme::Role;
use ddc_ui::{Catalog, Lang, Theme};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Windows and buffers of the project browser (UI thread).
#[derive(Default)]
pub struct LaneC {
    pub type_dlg: Option<TypeDraft>,
    pub params: Option<Draft>,
    /// Families offered before the parameter window opens, when nothing says which one.
    pub params_pick: Option<Vec<String>>,
    pub library: Option<Library>,
    /// The library after «Place»: off the canvas until the library command opens it again.
    parked: Option<Library>,
    /// A family file read by the file dialog, for the window's preview.
    import_in: Option<library_win::Import>,
    /// The family file being read and checked off the UI thread.
    load_job: Option<crate::complib::FileJob>,
    pub query: String,
    /// Multi-selection category in properties.
    pub multi_cat: Option<&'static str>,
    /// Expand tree groups (demo/search).
    pub expand: bool,
    /// Tree nodes expanded by the user.
    open: HashSet<u64>,
    tree: Option<Tree>,
    nav: Nav,
    shelves: Shelves,
    /// Family whose star was clicked in the tree, for [`take_shelves`].
    star: Option<String>,
    /// Group of [`Shelves`] folded or opened by a click.
    fold: Option<(&'static str, bool)>,
    pub wall_vals: Cached<(u64, Units), prop_rows::WallVals>,
    pub opening_vals: Cached<(u64, Units), prop_rows::OpeningVals>,
    demo: Option<String>,
    /// Screenshot script request for the library card, applied in the next frame.
    card_demo: Option<String>,
    /// `drafts` answer by (model address, `Editor::cache_key`) and the two drafts it was read for.
    drafts_memo: Option<DraftsMemo>,
    /// Library entries by (model address, `Editor::cache_key`, user folder stamp).
    lib_memo: Option<(LibKey, std::rc::Rc<Vec<crate::complib::Entry>>)>,
}

/// The two groups over the views, as the preferences hold them.
#[derive(Clone, Default, PartialEq)]
struct Shelves {
    /// Families with a star.
    fav: Vec<String>,
    /// "Family : Type", the last placed first.
    recent: Vec<String>,
    closed: Vec<String>,
}

/// Takes what was placed and what a click in the tree changed into the preferences, and gives
/// the tree their lists.
fn take_shelves(prefs: &mut crate::prefs::Prefs) {
    let (star, fold) = with(|s| (s.star.take(), s.fold.take()));
    let mut changed = crate::fam_pick::take_used(&mut prefs.recent_families);
    if let Some(family) = star {
        let mut marks = Marks::read(&prefs.fav_families, &[]);
        marks.toggle(&family);
        prefs.fav_families = marks.fav;
        changed = true;
    }
    if let Some((name, open)) = fold {
        prefs.tree_closed.retain(|n| n != name);
        if !open {
            prefs.tree_closed.push(name.to_string());
        }
        changed = true;
    }
    if changed {
        prefs.save();
    }
    with(|s| {
        let now = &s.shelves;
        if now.fav != prefs.fav_families || now.recent != prefs.recent_families || now.closed != prefs.tree_closed {
            s.shelves = Shelves {
                fav: prefs.fav_families.clone(),
                recent: prefs.recent_families.clone(),
                closed: prefs.tree_closed.clone(),
            };
        }
    });
}

type LibKey = (usize, (u64, u64), Option<web_time::SystemTime>);

/// Entries of the library window, gathered again only when the model or the user folder changed.
fn library_entries(ed: &Editor) -> std::rc::Rc<Vec<crate::complib::Entry>> {
    let dir = crate::complib::user_dir();
    let stamp = dir
        .as_deref()
        .and_then(|d| ddc_model::fs::metadata(d).and_then(|m| ddc_model::wtime::modified(&m)).ok());
    let key = (&ed.model as *const Model as usize, ed.cache_key(), stamp);
    if let Some(v) = with(|s| s.lib_memo.as_ref().filter(|m| m.0 == key).map(|m| m.1.clone())) {
        return v;
    }
    let (all, bad) = crate::complib::gather(&ed.model, dir.as_deref());
    for b in bad {
        eprintln!("component library: {b} is not readable");
    }
    let v = std::rc::Rc::new(all);
    with(|s| s.lib_memo = Some((key, v.clone())));
    v
}

/// The drafts are compared by value each frame and copied only when one changed.
struct DraftsMemo {
    key: (usize, (u64, u64)),
    ty: Option<TypeDraft>,
    params: Option<Draft>,
    answer: (Option<String>, Option<String>),
}

thread_local! {
    static STATE: RefCell<LaneC> = RefCell::new(LaneC::default());
}

pub fn with<R>(f: impl FnOnce(&mut LaneC) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn open_types(app: &mut EditorApp) {
    let u = app.ed.tool.units;
    let m = &app.ed.model;
    // a selected wall, floor, roof or ceiling: straight to the layers of its type
    let of = app.ed.selection.first().and_then(|s| crate::phase_ui::sel_ref(*s));
    let layered = of.and_then(|(table, id)| m.type_of(table, id).ok().flatten()).and_then(|(table, id)| {
        let fam = [Fam::Wall, Fam::Slab].into_iter().find(|f| f.layered_kind().is_some_and(|k| k.table() == table))?;
        Some((fam, id))
    });
    if let Some((fam, id)) = layered {
        return super::with_type_dialog(&app.ed, fam, id);
    }
    let mut d = TypeDraft::first(m, Fam::Wall, u);
    d.structure = d.fam.layered();
    with(|s| type_dialog::open_in(&mut s.type_dlg, d, m));
}

/// `mod.change_type`: the selected walls take another type (one undo step); the type editor
/// of `mgr.types` stays a separate command.
fn change_type(app: &mut EditorApp) {
    if super::type_library::selected_walls(&app.ed).is_empty() {
        app.ed.status = Some(app.sh.cat.t("cmd_buttons.change_type.none"));
        return;
    }
    super::type_library::open_swap();
}

fn open_params(app: &mut EditorApp) {
    start_params(&app.ed);
}

/// The selected element's family; with nothing selected and several families, the person says which.
fn start_params(ed: &Editor) {
    let m = &ed.model;
    let selected = match ed.selection.first() {
        Some(&Sel::Comp(id)) => Some(id),
        Some(&Sel::Opening(id)) => m.opening_component(id).ok().flatten(),
        _ => None,
    };
    if let Some(fid) = selected.and_then(|id| crate::fam_params_ui::family_of(m, id)) {
        let ctype = selected.and_then(|id| m.component(id).ok()).map(|c| c.ctype);
        open_on(m, fid, ctype);
        return;
    }
    let mut names: Vec<String> = m.families().map(|v| v.into_iter().map(|f| f.1).collect()).unwrap_or_default();
    if names.is_empty() {
        names = ddc_model::library().map(|v| v.into_iter().map(|f| f.name).collect()).unwrap_or_default();
    }
    match names.as_slice() {
        [one] => open_named(m, one),
        [] => {}
        _ => with(|s| s.params_pick = Some(names)),
    }
}

/// The parameter window on a project family, at the sizes of the type `ctype`.
fn open_on(m: &Model, fid: i64, ctype: Option<i64>) {
    let Ok(f) = stored_family(m, fid) else { return };
    let types = m.comp_types(fid).unwrap_or_default();
    let ty = types.into_iter().find(|t| Some(t.0) == ctype).map(|t| t.1);
    with(|s| s.params = Some(Draft::from_family(&f).on_type(ty)));
}

/// The parameter window on the project family `name`, else on the library one.
fn open_named(m: &Model, name: &str) {
    let f = m
        .family_id(name)
        .ok()
        .flatten()
        .and_then(|id| stored_family(m, id).ok())
        .or_else(|| ddc_model::library().ok().and_then(|v| v.into_iter().find(|f| f.name == name)));
    if let Some(f) = f {
        with(|s| s.params = Some(Draft::from_family(&f)));
    }
}

/// The question which family; stays until one is picked or it is closed.
fn params_picker(ctx: &egui::Context, ed: &Editor, ru: bool, names: Vec<String>) {
    let mut open = true;
    let (mut picked, mut cancel) = (None, false);
    kit::Dialog::new("params_pick", crate::tr_str(ru, "pe.which_family"), kit::DialogSize::Form)
        .open(&mut open)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(360.0).kit_show(ui, |ui| {
                for n in &names {
                    if kit::secondary_button(ui, n.as_str()).clicked() {
                        picked = Some(n.clone());
                    }
                }
            });
            kit::dialog_footer(ui, |ui| {
                cancel = kit::cancel_button(ui, crate::tr_str(ru, "pe.cancel")).clicked();
            });
        });
    match picked {
        Some(n) => open_named(&ed.model, &n),
        None if open && !cancel => with(|s| s.params_pick = Some(names)),
        None => {}
    }
}

/// Layout probe seam: the family question over `names`; true while it stays open.
#[cfg(test)]
pub(crate) fn layout_params_pick(ed: &Editor, ctx: &egui::Context, lang: Lang, names: Vec<String>) -> bool {
    params_picker(ctx, ed, lang == Lang::Ru, names);
    with(|s| s.params_pick.take().is_some())
}

/// The project family with the type sizes it holds now: the definition keeps only those it was loaded with.
pub(super) fn stored_family(m: &Model, fid: i64) -> Result<ddc_geom::component::Family, ddc_model::Error> {
    let mut f = m.family(fid)?;
    f.types = m
        .comp_types(fid)?
        .into_iter()
        .map(|(id, name)| Ok(ddc_geom::component::FamilyType { name, values: m.comp_type_values(id)? }))
        .collect::<Result<_, ddc_model::Error>>()?;
    Ok(f)
}

fn open_library(_: &mut EditorApp) {
    open_library_window();
}

/// Opens the component library window (search cleared, source and pick kept).
pub fn open_library_window() {
    library_ai::forget_seed();
    with(|s| s.library.get_or_insert_with(Library::default).query.clear());
}

/// Opens the library window on the project's family `name`.
pub(crate) fn open_library_family(name: &str) {
    library_ai::forget_seed();
    with(|s| {
        let lib = s.library.get_or_insert_with(Library::default);
        lib.query.clear();
        lib.category = None;
        (lib.source, lib.pick, lib.ty) = (crate::complib::Source::Project, Some(name.to_string()), None);
    });
}

/// Opens the library window on the category of `scope`.
pub(crate) fn open_library_on(scope: crate::fam_pick::Scope) {
    use crate::fam_pick::Scope;
    library_ai::forget_seed();
    let category = match scope {
        Scope::Door => Some(ddc_geom::component::Category::Door),
        Scope::Window => Some(ddc_geom::component::Category::Window),
        Scope::One(c) => Some(c),
        Scope::Cats(c) => c.first().copied(),
        Scope::All => None,
    };
    with(|s| {
        let lib = s.library.get_or_insert_with(Library::default);
        lib.query.clear();
        lib.category = category.map(|c| c.name().to_string());
        if lib.category.is_some() {
            lib.shelf = None;
        }
    });
}

/// Screenshot script step `library-demo`: opens the library window; `what` is words joined by
/// `+`: `part` (a STEP part read for the preview), `part-running` (that read held half way), `simple`, `advanced` (modules as they are), `all` (every module open), `type2` (the
/// second type), `turn` (the preview turned 45 degrees), `recipes` (needs a family file with
/// recipes: none is built in, so the empty state shows).
pub fn library_demo(what: &str) -> Result<(), String> {
    let known = ["simple", "advanced", "all", "type2", "turn", "recipes", "part", "part-running"];
    if !library_ai::DEMO.contains(&what) && what.split('+').any(|w| !known.contains(&w)) {
        return Err(format!("library-demo {}|{}", known.join("|"), library_ai::DEMO.join("|")));
    }
    // a STEP part of the tests: read for real (`part`), or held half way (`part-running`)
    let part = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../io/tests/data/step/cylinder_mm.stp"));
    if what.split('+').any(|w| w == "part") {
        start_family_file(part.clone());
    }
    if what.split('+').any(|w| w == "part-running") {
        let step = crate::complib::FileStep { stage: 0, done: 3, total: 8 };
        with(|s| s.load_job = Some(crate::complib::FileJob::held(part, step)));
    }
    open_library_window();
    with(|s| s.card_demo = Some(what.to_string()));
    Ok(())
}

fn card_demo(ctx: &egui::Context, entries: &[crate::complib::Entry], lib: &mut Library, what: &str) {
    use library_card::{Mode, Module};
    let pick = entries
        .iter()
        .find(|e| e.fam.types.len() > 1 && library_card::type_mesh(&e.fam, None).is_some())
        .or(entries.first());
    if let Some(e) = pick {
        lib.pick = Some(e.fam.name.clone());
        lib.ty = None;
    }
    library_card::set_mode(ctx, Mode::Simple);
    for w in what.split('+') {
        match w {
            "advanced" => library_card::set_mode(ctx, Mode::Advanced),
            "all" => {
                library_card::set_mode(ctx, Mode::Advanced);
                Module::ALL.iter().for_each(|m| library_card::set_module_open(ctx, *m, true));
            }
            "type2" => lib.ty = pick.and_then(|e| e.fam.types.get(1)).map(|t| t.name.clone()),
            "turn" => library_card::set_yaw(ctx, 45.0),
            _ => {}
        }
    }
}

/// Opens the component library window searching for `query` in every category.
pub fn open_library_search(query: &str) {
    library_ai::forget_seed();
    with(|s| {
        let lib = s.library.get_or_insert_with(Library::default);
        lib.query = query.to_string();
        lib.category = None;
    });
}

/// Commands of the project browser (their ids are in `commands.json`).
pub fn register(app: &mut EditorApp) {
    app.register_command("mgr.types", open_types);
    app.register_command("mod.change_type", change_type);
    app.register_command("mgr.params", open_params);
    app.register_command("mgr.library", open_library);
    app.register_command("mgr.load", pick_family_file);
    app.register_command("ai.family_similar", library_ai::similar_to_selection);
}

pub fn ru(app: &EditorApp) -> bool {
    app.sh.cat.lang == ddc_ui::Lang::Ru
}

/// Project browser windows; called every frame from `panel_docks`.
pub fn windows(ctx: &egui::Context, app: &mut EditorApp) {
    demo(app);
    // noted here too: the next line takes the list of placed families
    crate::family_keep::note_placed(&app.ed, &crate::fam_pick::used_families());
    take_shelves(&mut app.prefs);
    let ru = ru(app);
    let u = app.ed.tool.units;
    replace_type::show(ctx, &app.sh.theme, ru, &mut app.ed);
    super::type_library::windows(ctx, app);
    if let Some(mut d) = with(|s| s.type_dlg.take()) {
        if type_dialog::window(ctx, &app.sh.theme, &app.sh.cat, ru, &mut app.ed, &mut d) {
            with(|s| s.type_dlg = Some(d));
        }
    }
    // closed, or dropped with its project: the outlines go with it
    let dialog = super::layer_draft::Slot::Dialog;
    if with(|s| s.type_dlg.is_none()) && super::layer_draft::clear(dialog) {
        ctx.request_repaint();
    }
    poll_family_file(ctx, app);
    crate::family_keep::run_asked(app);
    library_ai::frame(ctx, app, with(|s| s.library.is_some()));
    if let Some(mut lib) = (!library_ai::away()).then(|| with(unpark)).flatten() {
        let entries = library_entries(&app.ed);
        if let Some(w) = with(|s| s.card_demo.take()) {
            match library_ai::DEMO.contains(&w.as_str()) {
                true => library_ai::demo(&app.sh.cat, &mut lib, &w),
                false => card_demo(ctx, &entries, &mut lib, &w),
            }
        }
        let mut edit = None;
        lib.loading = with(|s| {
            let j = s.load_job.as_ref()?;
            Some(library_win::Loading { file: j.file(), step: j.progress.now() })
        });
        let shown = lib.pick.as_deref().filter(|_| lib.source != crate::complib::Source::Builtin);
        lib.kept = shown.and_then(|n| crate::family_keep::view(&app.ed, n));
        lib.marks = Marks::read(&app.prefs.fav_families, &app.prefs.recent_families);
        let keep = library_win::show(ctx, &app.sh.theme, &app.sh.cat, &entries, &mut lib, &mut edit);
        if std::mem::take(&mut lib.marks.changed) {
            app.prefs.fav_families = lib.marks.fav.clone();
            app.prefs.save();
        }
        library_ai::after(app, &mut lib);
        if let Some((name, def)) = lib.load.take() {
            load_checked(&mut app.ed, &name, def, &app.sh.cat);
        }
        if let Some((name, ask)) = lib.ask.take() {
            crate::family_keep::run(app, &name, ask);
        }
        if let Some((name, mut def)) = lib.download.take() {
            // a project family goes out with the types the project has now
            if lib.shelf.is_some() || lib.source == crate::complib::Source::Project {
                let m = &app.ed.model;
                if let Some(d) = m.family_id(&name).ok().flatten().and_then(|id| m.family_def_with_types(id).ok()) {
                    def = d.into();
                }
            }
            download_family(app, &name, def);
        }
        if let Some(i) = with(|s| s.import_in.take()) {
            lib.clash = i.got.as_ref().map(|f| crate::family_keep::clashes(f)).unwrap_or_default();
            lib.import = Some(i);
        }
        let mut park = false;
        if let Some(p) = lib.place.take() {
            crate::tools::component::arm_with(&mut app.ed, &p, app.sh.cat.lang);
            let armed = app.sh.cat.tf("complib.armed", &[("name", p.label().as_str())]);
            app.ed.status = Some(format!("{armed} {}", app.sh.cat.t("ux_library.stepped_aside")));
            // the placing click must land on the plan, not on the window
            park = keep;
        }
        if std::mem::take(&mut lib.from_file) {
            pick_family_file(app);
        }
        if std::mem::take(&mut lib.load_cancel) {
            cancel_family_file(app);
        }
        if std::mem::take(&mut lib.import_ok) {
            if let Some(imp) = lib.import.take() {
                add_family_file(app, &mut lib, imp);
            }
        }
        if std::mem::take(&mut lib.open_dir) {
            if let Some(d) = crate::complib::user_dir() {
                match ddc_model::fs::create_dir_all(&d) {
                    Ok(()) => crate::gfx::open_path(&d),
                    Err(e) => app.ed.status = Some(crate::fault::io(&e)),
                }
            } else {
                app.ed.status = Some(app.sh.cat.t("ux_library.from_file_off"));
            }
        }
        let cmd = lib.cmd.take();
        with(|s| {
            if park {
                s.parked = Some(lib);
            } else if keep {
                s.library = Some(lib);
            }
            if edit.is_some() {
                s.params = edit;
            }
        });
        if let Some(c) = cmd {
            app.run(c);
        }
    }
    if let Some(names) = with(|s| s.params_pick.take()) {
        params_picker(ctx, &app.ed, ru, names);
    }
    if let Some(d) = with(|s| s.params.take()) {
        params_window(ctx, &mut app.ed, &app.sh.theme, &app.sh.cat, u, d);
    }
}

/// The own families changed on disk: the list is read again.
pub(crate) fn forget_library() {
    with(|s| s.lib_memo = None);
}

/// The library window to draw: a parked one comes back (with the search the command set)
/// once the library command opened the window again.
fn unpark(s: &mut LaneC) -> Option<Library> {
    let open = s.library.take()?;
    Some(match s.parked.take() {
        Some(mut old) => {
            old.query = open.query;
            if open.category.is_some() {
                old.shelf = None;
            }
            old.category = open.category.or(old.category);
            if open.pick.is_some() {
                (old.source, old.pick, old.ty, old.category) = (open.source, open.pick, None, None);
            }
            old
        }
        None => open,
    })
}

/// «Load from file…»: the file dialog; the picked file is read and checked into the preview.
fn pick_family_file(app: &mut EditorApp) {
    let c = &app.sh.cat;
    let mut d = crate::file_pick::Dlg::new()
        .add_filter(c.t("ux_library.file_filter"), &["fam", "ddcf"])
        .add_filter(c.t("ux_library.part_filter"), &crate::complib::PART_EXTS)
        .set_title(c.t("ux_library.file_title"));
    if let Some(dir) = crate::complib::user_dir() {
        d = d.set_directory(dir);
    }
    d.pick_file_then(app, |_, path| {
        if let Some(path) = path {
            start_family_file(path);
        }
    });
}

/// «Download» of the library card: the family definition goes to a file the person names.
pub(crate) fn download_family(app: &mut EditorApp, name: &str, def: std::sync::Arc<str>) {
    let c = &app.sh.cat;
    let stem: String = name
        .chars()
        .map(|ch| if ch.is_alphanumeric() || ch == '-' || ch == '_' { ch } else { '_' })
        .collect();
    let d = crate::file_pick::Dlg::new()
        .add_filter(c.t("ux_library.file_filter"), &["ddcf"])
        .add_filter("glTF", &["glb"])
        .add_filter("STEP", &["step", "stp"])
        .set_title(c.t("complib.card.download"))
        .set_file_name(format!("{stem}.ddcf"));
    d.save_file_then(app, move |a, path| {
        let Some(mut p) = path else { return };
        if p.extension().is_none() {
            p.set_extension("ddcf");
        }
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        // the extension picks the file: .glb and .step/.stp carry the 3D body, anything else the definition
        let bytes = match ext.as_str() {
            "glb" | "step" | "stp" => ddc_io::family_export::file_bytes(&def, &ext, None),
            _ => Ok(def.as_bytes().to_vec()),
        };
        a.ed.status = Some(match bytes.and_then(|b| ddc_io::fsutil::replace_durably_bytes(&p, &b)) {
            Ok(()) => a.sh.cat.tf("complib.card.saved", &[("file", &p.display().to_string())]),
            Err(e) => e,
        });
    });
}

/// The picked family file is read and checked on its own thread; the library window shows
/// its stage and Cancel, then the preview.
fn start_family_file(path: std::path::PathBuf) {
    with(|s| {
        if let Some(old) = s.load_job.take() {
            old.progress.cancel();
        }
        s.load_job = Some(crate::complib::FileJob::start(path));
        s.import_in = None;
        s.library.get_or_insert_with(Library::default).import = None;
    });
}

/// Once a frame: a finished family file job becomes the window's preview (or its refusal).
fn poll_family_file(ctx: &egui::Context, app: &mut EditorApp) {
    use crate::complib::FilePoll;
    let Some((poll, file)) = with(|s| s.load_job.as_ref().map(|j| (j.poll(), j.file()))) else {
        return;
    };
    match poll {
        FilePoll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        FilePoll::Cancelled => cancel_family_file(app),
        FilePoll::Done(got) => {
            with(|s| s.load_job = None);
            let got = got.map_err(|r| library_win::refusal_text(&app.sh.cat, &file, &r));
            if let Err(why) = &got {
                app.ed.status = Some(why.clone());
            }
            with(|s| s.import_in = Some(library_win::Import { file, got }));
        }
    }
}

/// Cancel of the running family file job: the window lets go at once, nothing is added.
fn cancel_family_file(app: &mut EditorApp) {
    let Some(j) = with(|s| s.load_job.take()) else { return };
    j.progress.cancel();
    app.ed.status = Some(app.sh.cat.tf("ux_library.load_cancelled", &[("file", &j.file())]));
}

/// «Add to My library» of the preview: the checked families as files of the library folder; where
/// there is none, into the project.
fn add_family_file(app: &mut EditorApp, lib: &mut Library, imp: library_win::Import) {
    let c = &app.sh.cat;
    let Ok(fams) = &imp.got else { return };
    let Some(dir) = crate::complib::user_dir() else {
        for e in fams {
            load_checked(&mut app.ed, &e.fam.name, e.def.clone(), c);
        }
        return;
    };
    match crate::family_keep::take_in(&app.ed.model, &dir, fams, lib.how.take()) {
        Ok(own) => {
            let names: Vec<String> = own.iter().map(|n| library_win::family_label(c, n)).collect();
            let n = names.len().to_string();
            app.ed.status = Some(c.tf("ux_library.added", &[("n", &n), ("names", &names.join(", "))]));
            lib.open_source(crate::complib::Source::User);
            lib.category = None;
            lib.query.clear();
            lib.pick = own.into_iter().next();
            lib.ty = None;
            with(|s| s.lib_memo = None);
        }
        Err(r) => {
            let why = library_win::refusal_text(c, &imp.file, &r);
            app.ed.status = Some(why.clone());
            lib.import = Some(library_win::Import { file: imp.file, got: Err(why) });
        }
    }
}

/// "Load into project" of the library window: checked off the UI thread, then [`load_family_def`].
fn load_checked(ed: &mut crate::editor::Editor, name: &str, def: std::sync::Arc<str>, c: &Catalog) {
    use crate::family_load;
    let (n, d, lang) = (name.to_string(), def.clone(), c.lang);
    let go = move |ed: &mut crate::editor::Editor| {
        load_family_def(ed, &n, d, &Catalog::new(lang));
    };
    if !family_load::later(name, family_load::new_family(&ed.model, name, &def), go) {
        load_family_def(ed, name, def, c);
    }
}

/// "Load into project" from the library window: a family from its definition (built-in or from the
/// user's folder) in a single operation.
pub fn load_family_def(ed: &mut crate::editor::Editor, name: &str, def: std::sync::Arc<str>, c: &Catalog) -> bool {
    let f = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
        m.load_family(&def).map(|_| ())
    }));
    let r = ed.run_op(f);
    if r.is_ok() {
        crate::family_keep::note_if_same(ed, name);
    }
    ed.status = Some(match &r {
        Ok(()) => c.tf("browser.family_loaded", &[("name", name)]),
        Err(e) => c.tf(
            "browser.family_load_failed",
            &[("name", name), ("e", e.in_words().as_str())],
        ),
    });
    r.is_ok()
}

/// "Load into project": a library family in a single operation (one undo step).
pub fn load_family(ed: &mut crate::editor::Editor, name: &str, c: &Catalog) -> bool {
    let n = name.to_string();
    let f = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
        m.load_library_family(&n).map(|_| ())
    }));
    let r = ed.run_op(f);
    ed.status = Some(match &r {
        Ok(()) => c.tf("browser.family_loaded", &[("name", name)]),
        Err(e) => c.tf(
            "browser.family_load_failed",
            &[("name", name), ("e", e.in_words().as_str())],
        ),
    });
    r.is_ok()
}

fn params_window(ctx: &egui::Context, ed: &mut Editor, theme: &Theme, cat: &Catalog, u: Units, mut d: Draft) {
    super::live_preview::clear_family();
    let st = params_status(&ed.model, &d, cat);
    let keep = match param_editor::window(ctx, theme, u, &mut d, &st) {
        None => Some(d),
        Some(param_editor::Outcome::Ok) => (!apply_params(ed, &mut d, cat, None)).then_some(d),
        Some(param_editor::Outcome::Pinned(all)) => (!apply_params(ed, &mut d, cat, Some(all))).then_some(d),
        Some(param_editor::Outcome::Load) => {
            d.fault = (!load_family(ed, &d.family, cat)).then(|| ed.status.clone().unwrap_or_default());
            Some(d)
        }
        Some(param_editor::Outcome::Switch(name)) => {
            let fid = ed.model.family_id(&name).ok().flatten();
            Some(fid.and_then(|id| stored_family(&ed.model, id).ok()).map_or(d, |f| Draft::from_family(&f)))
        }
        Some(param_editor::Outcome::Cancel) => None,
        Some(param_editor::Outcome::Keep) => {
            if let Ok(Some(fid)) = ed.model.family_id(&d.family) {
                crate::family_keep::keep_soon(fid);
            }
            Some(d)
        }
    };
    if let Some(d) = keep.as_ref().filter(|_| st.dirty) {
        super::live_preview::family(ed, d, cat);
    }
    with(|s| s.params = keep);
}

fn params_status(m: &Model, d: &Draft, c: &Catalog) -> param_editor::Status {
    let families = m.families().map(|v| v.into_iter().map(|f| f.1).collect()).unwrap_or_default();
    let fid = m.family_id(&d.family).ok().flatten();
    let dirty = params_dirty(m, d);
    let elements = fid
        .filter(|_| dirty)
        .and_then(|id| {
            let plan = save_plan(&stored_family(m, id).ok()?, d, c).ok()?;
            if !plan.params.is_empty() {
                return m.family_comp_count(id).ok();
            }
            plan.types.iter().try_fold(0, |n, t| {
                let of = match m.comp_type_id(id, &t.0).ok()? {
                    Some(t) => m.comp_type_levels(t).ok()?.iter().map(|l| l.1).sum(),
                    None => 0u64,
                };
                Some(n + of)
            })
        });
    param_editor::Status { in_project: fid.is_some(), dirty, elements, families }
}

/// What the parameter editor changed: parameter lines, and per type the cells that differ.
#[derive(Default)]
pub(super) struct ParamSave {
    pub(super) params: Vec<(String, ddc_geom::component::Kind, bool, String)>,
    /// Type name, the parameters whose cell changed, their new values (none: the default again).
    pub(super) types: Vec<(String, Vec<String>, Vec<(String, ddc_geom::component::Value)>)>,
}

pub(super) fn save_plan(f: &ddc_geom::component::Family, d: &Draft, c: &Catalog) -> Result<ParamSave, String> {
    let base = Draft::from_family(f);
    let refused = |name: &str| c.tf("pe.rename_refused", &[("name", name)]);
    // rows are only ever added: the ones before keep their place, so a changed name is a rename
    for (i, was) in base.rows.iter().enumerate() {
        if d.rows.get(i).is_none_or(|now| now.name != was.name || now.kind != was.kind) {
            return Err(refused(&was.name));
        }
    }
    let mut plan = ParamSave::default();
    for (i, r) in d.rows.iter().enumerate() {
        if base.rows.get(i) == Some(r) {
            continue;
        }
        // a new row with a taken name would silently edit the parameter that has it
        if i >= base.rows.len() && (f.param_shown(r.name.trim()).is_some() || d.rows[..i].iter().any(|x| x.name.trim() == r.name.trim())) {
            return Err(refused(&r.name));
        }
        let formula = r.formula.trim().trim_start_matches('=').trim();
        let tail = if formula.is_empty() {
            crate::fam_params_ui::value_src(r.kind, &r.value)?
        } else {
            format!("= {formula}")
        };
        plan.params.push((r.name.trim().to_string(), r.kind, r.instance, tail));
    }
    for ((name, cells), (_, values)) in d.types.iter().zip(d.type_values()?) {
        let was = base.types.iter().find(|t| t.0 == *name);
        let changed: Vec<String> = d
            .rows
            .iter()
            .enumerate()
            .filter(|(i, r)| {
                let settable = !r.instance && r.formula.trim().is_empty();
                let old = was.and_then(|t| t.1.get(*i)).map_or("", |x| x.trim());
                settable && cells.get(*i).map_or("", |x| x.trim()) != old
            })
            .map(|(_, r)| r.name.trim().to_string())
            .collect();
        if was.is_none() || !changed.is_empty() {
            let values = values.into_iter().filter(|v| changed.contains(&v.0)).collect();
            plan.types.push((name.clone(), changed, values));
        }
    }
    Ok(plan)
}

fn write_params(m: &mut Model, fid: i64, plan: &ParamSave) -> Result<(), ddc_model::Error> {
    // a formula may name a parameter that a later line adds: repeat while something gets in
    let mut left: Vec<_> = plan.params.iter().collect();
    while !left.is_empty() {
        let (mut again, mut why) = (vec![], None);
        let before = left.len();
        for p in left {
            if let Err(e) = m.family_set_param(fid, &p.0, p.1, p.2, &p.3) {
                why = Some(e);
                again.push(p);
            }
        }
        match why {
            Some(e) if again.len() == before => return Err(e),
            _ => left = again,
        }
    }
    let mut rows = vec![];
    for (name, changed, values) in &plan.types {
        let mut all = match m.comp_type_id(fid, name.trim())? {
            Some(id) => m.comp_type_values(id)?,
            None => vec![],
        };
        all.retain(|v| !changed.contains(&v.0));
        all.extend(values.iter().cloned());
        rows.push((name.clone(), all));
    }
    if !rows.is_empty() {
        m.set_comp_types(fid, &rows)?;
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
/// Parameter editor OK: parameter rows and type sizes of a project family in a single operation.
/// A family that exists only in the library must first be loaded into the project. `false` keeps the window open.
pub fn save_params(ed: &mut crate::editor::Editor, d: &Draft, c: &Catalog) -> bool {
    save_params_to(ed, d, c, true)
}

/// The family of the draft, what to write, and whether a parameter it has already is edited:
/// then every element of the family follows, else those of the edited types.
fn planned(m: &Model, d: &Draft, c: &Catalog) -> Result<(i64, ParamSave, bool), String> {
    let Ok(Some(fid)) = m.family_id(&d.family) else {
        return Err(c.tf("browser.family_missing", &[("name", d.family.as_str())]));
    };
    let f = stored_family(m, fid).map_err(|e| crate::said(&e))?;
    let plan = save_plan(&f, d, c)?;
    let edited = plan.params.iter().any(|x| f.param_shown(&x.0).is_some());
    Ok((fid, plan, edited))
}

/// Ids of the types whose elements a save changes.
fn changed_types(m: &Model, fid: i64, plan: &ParamSave, edited: bool) -> Vec<i64> {
    if edited {
        return m.comp_types(fid).map(|v| v.into_iter().map(|t| t.0).collect()).unwrap_or_default();
    }
    plan.types.iter().filter_map(|t| m.comp_type_id(fid, t.0.trim()).ok().flatten()).collect()
}

/// Apply of the parameter window. Pinned elements are asked about first: `all` is the answer.
/// `false` keeps the window, with the question or with the reason at the cell it is about.
fn apply_params(ed: &mut Editor, d: &mut Draft, c: &Catalog, all: Option<bool>) -> bool {
    (d.pinned, d.fault, d.fault_at) = (None, None, None);
    if all.is_none() {
        if let Ok((fid, plan, edited)) = planned(&ed.model, d, c) {
            let types = changed_types(&ed.model, fid, &plan, edited);
            let n = crate::fam_params_ui::pinned_of(&ed.model, &types);
            if n > 0 {
                let of = |t: &i64| ed.model.comp_type_instances(*t).map_or(0, |v| v.len());
                let total: usize = types.iter().map(of).sum();
                d.pinned = Some((n, plan.params.is_empty() && total as u64 > n));
                return false;
            }
        }
    }
    let all = all.unwrap_or(true);
    if save_params_to(ed, d, c, all) {
        return true;
    }
    d.fault = ed.status.clone();
    if let Some((at, range)) = refused_size(ed, d, c, all) {
        if let (Some(why), Some(range)) = (d.fault.as_mut(), range) {
            *why = format!("{} · {range}", why.trim_end_matches('.'));
        }
        d.fault_at = Some(at);
    }
    false
}

/// The first changed size the model refuses by itself, with the text of its cell, and the
/// allowed range of a length. Found by trials; nothing of them is kept.
#[allow(clippy::type_complexity)]
fn refused_size(ed: &mut Editor, d: &Draft, c: &Catalog, all: bool) -> Option<((String, String, String), Option<String>)> {
    const CELLS: usize = 20;
    use ddc_geom::component::{Kind, Value};
    let (fid, plan, edited) = planned(&ed.model, d, c).ok()?;
    let m = &mut ed.model;
    let few = placed_changed(m, fid, edited, &plan.types.iter().map(|t| t.0.trim().to_string()).collect::<Vec<_>>());
    if !plan.params.is_empty() || few > crate::fam_params_ui::TRIAL_ELEMENTS {
        return None;
    }
    let one = |ty: &str, p: &str, v: Option<Value>| ParamSave {
        params: vec![],
        types: vec![(ty.to_string(), vec![p.to_string()], v.map(|v| (p.to_string(), v)).into_iter().collect())],
    };
    let cells = plan.types.iter().flat_map(|(ty, names, vals)| {
        names.iter().map(move |p| (ty, p, vals.iter().find(|v| v.0 == *p).map(|v| v.1.clone())))
    });
    for (ty, p, v) in cells.take(CELLS) {
        let alone = one(ty, p, v.clone());
        if m.trial(|m| write_answered(m, fid, &alone, all)).is_ok() {
            continue;
        }
        let row = d.rows.iter().position(|r| r.name.trim() == p.as_str())?;
        let text = d.types.iter().find(|t| t.0 == *ty)?.1.get(row)?.clone();
        let held = m.comp_type_id(fid, ty.trim()).ok().flatten().zip(m.family(fid).ok());
        let now = held.and_then(|(t, f)| crate::fam_params_ui::value_of(m, t, &f, p));
        let range = match (d.rows[row].kind, now, v) {
            (Kind::Length, Some(now), Some(Value::Num(bad))) => {
                crate::fam_params_ui::length_range(m, now, bad, c.lang == Lang::Ru, |m, x| {
                    write_answered(m, fid, &one(ty, p, Some(Value::Num(x))), all)
                })
            }
            _ => None,
        };
        return Some(((ty.clone(), p.clone(), text), range));
    }
    None
}

/// The changed types with pinned elements and others: the others leave for a copy of the type.
fn split_types(m: &Model, fid: i64, plan: &ParamSave) -> Vec<(i64, usize, Vec<crate::fam_params_ui::Picked>)> {
    let of = |(i, t): (usize, &(String, Vec<String>, Vec<_>))| {
        let id = m.comp_type_id(fid, t.0.trim()).ok().flatten()?;
        let (held, loose): (Vec<_>, Vec<_>) = m.comp_type_instances(id).ok()?.into_iter().partition(|x| x.2);
        (!held.is_empty()).then(|| (id, i, loose.into_iter().map(|x| (x.0, x.1)).collect()))
    };
    plan.types.iter().enumerate().filter_map(of).collect()
}

/// Writes the plan for every element, or (`all` off) with the pinned ones left as they are.
fn write_answered(m: &mut Model, fid: i64, plan: &ParamSave, all: bool) -> Result<(), ddc_model::Error> {
    if all {
        let edited = !plan.params.is_empty();
        let types = changed_types(m, fid, plan, edited);
        return crate::fam_params_ui::through_pins(m, &types, |m| write_params(m, fid, plan));
    }
    let split = split_types(m, fid, plan);
    for (id, at, loose) in split.iter().filter(|s| !s.2.is_empty()) {
        let (_, changed, values) = &plan.types[*at];
        crate::fam_params_ui::move_to_copy(m, fid, *id, loose, changed, values)?;
    }
    let whole = plan.types.iter().enumerate().filter(|(i, _)| split.iter().all(|s| s.1 != *i));
    let rest = ParamSave { params: plan.params.clone(), types: whole.map(|(_, t)| t.clone()).collect() };
    write_params(m, fid, &rest)
}

fn save_params_to(ed: &mut Editor, d: &Draft, c: &Catalog, all: bool) -> bool {
    let (fid, plan, edited) = match planned(&ed.model, d, c) {
        Ok(p) => p,
        Err(why) => {
            ed.status = Some(why);
            return false;
        }
    };
    if plan.params.is_empty() && plan.types.is_empty() {
        return true;
    }
    let names: Vec<String> = plan.types.iter().map(|t| t.0.trim().to_string()).collect();
    let mut types = changed_types(&ed.model, fid, &plan, edited);
    let split = if all { vec![] } else { split_types(&ed.model, fid, &plan) };
    let still: u64 = split.iter().map(|s| crate::fam_params_ui::pinned_of(&ed.model, &[s.0])).sum();
    let count = placed_changed(&ed.model, fid, edited, &names).saturating_sub(still);
    let pushes = ed.pushes;
    let f = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
        write_answered(m, fid, &plan, all)
    }));
    match ed.run_op(f) {
        Ok(()) => {
            let mut said = c.tf("browser.params_saved", &[("name", d.family.as_str())]);
            if count > 0 {
                said = format!("{said} · {}", c.tf("fam_params.changed", &[("n", &count.to_string())]));
            }
            // those without pins stand under the copies of their types now
            types.retain(|t| split.iter().all(|s| s.0 != *t));
            let named = ed.model.comp_types(fid).unwrap_or_default();
            for first in split.iter().filter_map(|s| s.2.first()) {
                let Ok(t) = ed.model.component(first.0).map(|x| x.ctype) else { continue };
                types.push(t);
                if let Some(n) = named.iter().find(|n| n.0 == t) {
                    said = format!("{said} · {}", c.tf("fam_params.new_type", &[("name", n.1.as_str())]));
                }
            }
            ed.status = Some(said);
            ed.undo_offer = ed.entry_since(pushes);
            let marks: Vec<Act> = if edited {
                vec![Act::Comp(fid, 0)]
            } else {
                types.into_iter().map(|t| Act::Comp(fid, t)).collect()
            };
            if !marks.is_empty() {
                crate::shell::highlight::flash(ed, marks);
            }
            true
        }
        Err(e) => {
            ed.status = Some(crate::said(&e));
            false
        }
    }
}

/// Placed elements a save changed, on every level: all of the family after an edited parameter,
/// else those of the edited types.
fn placed_changed(m: &Model, fid: i64, edited: bool, types: &[String]) -> u64 {
    if edited {
        return m.family_comp_count(fid).unwrap_or(0);
    }
    let of = |name: &String| {
        let id = m.comp_type_id(fid, name).ok().flatten()?;
        let sql = "SELECT COUNT(*) FROM comp WHERE ctype=?1";
        m.sql().query_row(sql, [id], |r| r.get::<_, i64>(0)).ok()
    };
    types.iter().filter_map(of).sum::<i64>() as u64
}

/// The parameter editor differs from the family it shows (the project's, else the library's).
/// A family found in neither counts as edited, so the question still asks.
fn params_dirty(m: &Model, d: &Draft) -> bool {
    let base = match m.family_id(&d.family) {
        Ok(Some(id)) => stored_family(m, id).ok(),
        _ => ddc_model::library()
            .ok()
            .and_then(|v| v.into_iter().find(|f| f.name == d.family)),
    };
    base.is_none_or(|f| {
        let b = Draft::from_family(&f);
        b.rows != d.rows || b.types != d.types
    })
}

/// Drafts a project close or swap would lose: the type dialog (the stored type name) and the
/// parameter editor (the family name).
pub(crate) fn drafts(m: &Model) -> (Option<String>, Option<String>) {
    STATE.with(|s| {
        let Ok(s) = s.try_borrow() else {
            return (None, None);
        };
        let ty = s
            .type_dlg
            .as_ref()
            .filter(|d| d.dirty(m))
            .map(|d| d.stored_name().to_string());
        let params = s
            .params
            .as_ref()
            .filter(|d| params_dirty(m, d))
            .map(|d| d.family.clone());
        (ty, params)
    })
}

#[cfg(test)]
thread_local! {
    static DRAFT_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `drafts` for the editor's model, remembered per `Editor::cache_key` (an older revision put
/// back by a level walk still reads anew) and per draft value: the title and close checks ask
/// every frame, and the dirty test reads the model.
pub(crate) fn drafts_at(ed: &Editor) -> (Option<String>, Option<String>) {
    let m = &ed.model;
    let key = (m as *const Model as usize, ed.cache_key());
    let hit = STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        let h = s.drafts_memo.as_ref()?;
        (h.key == key && h.ty == s.type_dlg && h.params == s.params).then(|| h.answer.clone())
    });
    if let Some(v) = hit {
        return v;
    }
    #[cfg(test)]
    DRAFT_QUERIES.with(|q| q.set(q.get() + 1));
    let v = drafts(m);
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            let (ty, params) = (s.type_dlg.clone(), s.params.clone());
            s.drafts_memo = Some(DraftsMemo { key, ty, params, answer: v.clone() });
        }
    });
    v
}

/// New, Open, import or restore replaced the model: a type dialog or parameter editor of the
/// old project must not show up over the new one.
pub(crate) fn on_model_reset() {
    library_ai::on_model_reset();
    with(|s| {
        s.type_dlg = None;
        s.params = None;
        s.params_pick = None;
        s.drafts_memo = None;
    });
    super::live_preview::clear_family();
}

/// Discard on the project question: both windows close without writing, as Cancel does.
pub(crate) fn discard_drafts() {
    super::live_preview::clear_family();
    with(|s| {
        s.type_dlg = None;
        s.params = None;
    });
}

/// Save on the project question: Apply of the type dialog, then OK of the parameter editor.
/// A refusal stops there; that window stays open with its edits and reason.
pub(crate) fn save_drafts(ed: &mut Editor, c: &Catalog) -> bool {
    let (mut ty, mut params) = with(|s| (s.type_dlg.take(), s.params.take()));
    let mut ok = match ty.as_mut() {
        Some(d) if d.dirty(&ed.model) => type_dialog::apply(ed, d, c.lang == Lang::Ru),
        _ => true,
    };
    if ok {
        // the asked action swaps or closes the project: an open dialog would show a stale type
        ty = None;
    }
    if ok && params.as_ref().is_some_and(|d| params_dirty(&ed.model, d)) {
        ok = params.as_mut().is_some_and(|d| apply_params(ed, d, c, None));
        if ok {
            params = None;
        }
    }
    with(|s| {
        s.type_dlg = ty;
        s.params = params;
    });
    ok
}

/// Tree node action.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    None,
    /// Muted placeholder under a family group without types.
    Empty,
    Type(Fam, i64),
    /// Component type: family, type.
    Comp(i64, i64),
    System(i64),
    /// Element and the level on which it is visible.
    Select(Sel, Option<i64>),
    /// A library family the project has not loaded: index into its group's `picks`.
    Lib(usize),
    /// Doors (1) or windows (0) of one size: width and height in millimetres.
    Size(i64, i64, i64),
    /// The runs of a system of one kind and size: the system and [`row_hash`] of what they share.
    Run(i64, u64),
    /// Trusses of one web pattern, by [`row_hash`] of its name.
    Truss(u64),
    /// Script parts of one name, by [`row_hash`] of their IFC class and name.
    Solid(u64),
}

/// What the elements of a row share, small enough for an [`Act`].
pub(crate) fn row_hash(of: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub label: String,
    pub right: String,
    pub act: Act,
    pub kids: Vec<Node>,
}

fn node(label: impl Into<String>, right: impl Into<String>, act: Act, kids: Vec<Node>) -> Node {
    Node {
        label: label.into(),
        right: right.into(),
        act,
        kids,
    }
}

fn count(m: &Model, q: &str, id: i64) -> i64 {
    m.sql().query_row(q, [id], |r| r.get(0)).unwrap_or(0)
}

fn rows2(m: &Model, q: &str) -> Vec<(i64, String)> {
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

/// A family group is always a branch: without types it holds one muted placeholder.
fn or_empty(c: &Catalog, kids: Vec<Node>) -> Vec<Node> {
    if kids.is_empty() {
        vec![node(c.t("browser.fam.empty"), "", Act::Empty, vec![])]
    } else {
        kids
    }
}

/// "Families": the families the project uses (system types with instances, members of every
/// structural kind, trusses, script parts by IFC class) and the loaded components. A new project
/// lists none.
pub fn families(m: &Model, c: &Catalog) -> Vec<Node> {
    let ru = c.lang == Lang::Ru;
    let used = |k: usize| (k > 0).then(|| k.to_string());
    let sys = |fam: Fam| -> Option<Node> {
        let kids: Vec<Node> = type_dialog::types_by_name(m, fam)
            .into_iter()
            .filter_map(|(id, n)| used(uses(m, fam, id)).map(|k| node(n, k, Act::Type(fam, id), vec![])))
            .collect();
        (!kids.is_empty()).then(|| node(fam.label(ru), "", Act::None, kids))
    };
    let mut out: Vec<Node> = [
        sys(Fam::Wall),
        sys(Fam::Slab),
        sys(Fam::Member),
    ]
    .into_iter()
    .flatten()
    .collect();
    let grouped = |q: &str| -> Vec<Node> {
        rows2(m, q)
            .into_iter()
            .map(|(n, name)| node(name, n.to_string(), Act::None, vec![]))
            .collect()
    };
    let trusses: Vec<Node> = grouped("SELECT count(*), web FROM truss GROUP BY web ORDER BY web")
        .into_iter()
        .map(|mut n| {
            n.act = Act::Truss(row_hash(&n.label));
            let k = format!("opt.web.{}", n.label);
            if c.table(Lang::En).contains_key(&k) {
                n.label = c.t(&k);
            }
            n
        })
        .collect();
    if !trusses.is_empty() {
        out.push(node(c.t("type_dialog.warn.cat.truss"), "", Act::None, trusses));
    }
    // wall openings by kind, then by size
    for (kind, key) in [("door", "draw_quality.cat.door"), ("window", "draw_quality.cat.window")] {
        let Ok(mut st) = m.sql().prepare(
            "SELECT count(*), width, height FROM opening WHERE kind=?1 GROUP BY round(width,3), round(height,3) ORDER BY width, height",
        ) else {
            continue;
        };
        let rows: Vec<(i64, f64, f64)> = st
            .query_map([kind], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map(|it| it.flatten().collect())
            .unwrap_or_default();
        let len = |v: f64| {
            crate::units::shown_length(
                v,
                crate::units::active_units(),
                crate::units::DecimalMark::Point,
                crate::units::length_decimals(),
                crate::units::frac_denominator(),
            )
        };
        let kids: Vec<Node> = rows
            .into_iter()
            .map(|(n, w, h)| {
                let mm = |v: f64| (v * 1000.0).round() as i64;
                let act = Act::Size(i64::from(kind == "door"), mm(w), mm(h));
                node(format!("{} x {}", len(w), len(h)), n.to_string(), act, vec![])
            })
            .collect();
        if !kids.is_empty() {
            out.push(node(c.t(key), "", Act::None, kids));
        }
    }
    // parametric parts (script members, plates) by their IFC class, then by name
    let known = ddc_model::SOLID_CATEGORIES.iter().map(|r| format!("'{}'", r.0)).collect::<Vec<_>>().join(",");
    let by_class = ddc_model::SOLID_CATEGORIES
        .iter()
        .map(|&(class, key)| (format!("ifc_class='{class}'"), class, key))
        .chain([(format!("coalesce(ifc_class,'') NOT IN ({known})"), "", "solid")]);
    for (cond, class, key) in by_class {
        let mut kids = grouped(&format!(
            "SELECT count(*), CASE WHEN name='' THEN coalesce(ifc_type,'') ELSE name END AS n FROM solid              WHERE void=0 AND {cond} GROUP BY n ORDER BY n"
        ));
        if kids.is_empty() {
            continue;
        }
        kids.iter_mut().for_each(|k| k.act = Act::Solid(row_hash((class, &k.label))));
        let label = c.t(&format!("type_dialog.warn.cat.{key}"));
        match out.iter_mut().find(|n| n.label == label) {
            Some(n) => n.kids.extend(kids),
            None => out.push(node(label, "", Act::None, kids)),
        }
    }
    let mut cats: Vec<Node> = vec![];
    let fams: Vec<(i64, String, String)> = {
        let Ok(mut st) = m
            .sql()
            .prepare("SELECT id, name, category FROM comp_family ORDER BY category, name")
        else {
            return out;
        };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map(|it| it.flatten().collect())
            .unwrap_or_default()
    };
    for (fid, name, cat) in fams {
        let mut types = m.comp_types(fid).unwrap_or_default();
        types.sort_by(|a, b| crate::schedule::natural(&a.1, &b.1));
        let kids: Vec<Node> = types
            .into_iter()
            .map(|(tid, tn)| {
                let k = count(m, "SELECT count(*) FROM comp WHERE ctype=?1", tid);
                node(
                    tn,
                    if k > 0 { k.to_string() } else { String::new() },
                    Act::Comp(fid, tid),
                    vec![],
                )
            })
            .collect();
        let label = library_win::category_label(c, &cat);
        let f = node(name, "", Act::Comp(fid, 0), or_empty(c, kids));
        match cats.iter_mut().find(|n| n.label == label) {
            Some(n) => n.kids.push(f),
            None => cats.push(node(label, "", Act::None, vec![f])),
        }
    }
    // a category heading equal to a heading above (doors by size, door families) is one node
    for cat in cats {
        match out.iter_mut().find(|n| n.label == cat.label) {
            Some(n) => n.kids.extend(cat.kids),
            None => out.push(cat),
        }
    }
    out
}

fn domain_group(kind: &str) -> &'static str {
    match kind {
        "supply_air" | "return_air" | "exhaust_air" => "browser.sys.air",
        "cold_water" | "hot_water" | "heating" | "chilled_water" | "sprinkler" | "medical_gas" => "browser.sys.water",
        "sanitary" => "browser.sys.sanitary",
        _ => "browser.sys.power",
    }
}

/// "Systems": network kind → system → segments by size.
pub fn systems(m: &Model, c: &Catalog) -> Vec<Node> {
    let mut out: Vec<Node> = vec![];
    for s in m.mep_systems().unwrap_or_default() {
        let g = c.t(domain_group(s.kind.name()));
        let Ok(mut st) = m.sql().prepare(
            "SELECT domain, shape, w, h, count(*) FROM mep_run WHERE system=?1 GROUP BY domain, shape, w, h",
        ) else {
            continue;
        };
        let kids: Vec<Node> = st
            .query_map([s.id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map(|it| it.flatten().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|(d, sh, w, h, n)| {
                let size = type_dialog::size_text(&sh, w, h, crate::units::active_units());
                let what = c.t(match d.as_str() {
                    "duct" => "browser.run.duct",
                    "cable_tray" => "browser.run.tray",
                    "conduit" => "browser.run.conduit",
                    _ => "browser.run.pipe",
                });
                let same = row_hash((d.as_str(), sh.as_str(), w.to_bits(), h.to_bits()));
                node(format!("{what} {size}"), n.to_string(), Act::Run(s.id, same), vec![])
            })
            .collect();
        let total: usize = kids.len();
        let sys = node(
            s.name.clone(),
            if total > 0 {
                total.to_string()
            } else {
                String::new()
            },
            Act::System(s.id),
            kids,
        );
        match out.iter_mut().find(|n| n.label == g) {
            Some(n) => n.kids.push(sys),
            None => out.push(node(g, "", Act::None, vec![sys])),
        }
    }
    out
}

/// Kernel element row: selection and the level where it is visible (a zone uses the level of its first room).
pub(crate) fn core_act(ed: &Editor, kind: &str, id: i64) -> Act {
    let level: Option<i64> = match kind {
        "ramp" => ed
            .model
            .sql()
            .query_row("SELECT level FROM ramp WHERE id=?1", [id], |r| r.get(0))
            .ok(),
        "shaft" => ed.model.shaft(id).ok().map(|s| s.level),
        "zone" => ed.model.zone(id).ok().and_then(|z| {
            let room = *z.rooms.first()?;
            ed.model
                .sql()
                .query_row("SELECT level FROM room WHERE id=?1", [room], |r| r.get(0))
                .ok()
        }),
        // a grid line is shown on the levels of its range: go to the first one when hidden here
        "grid" => ed.model.grid(id).ok().and_then(|g| {
            let shown = ed
                .model
                .grid_axes(Some(ed.level))
                .is_ok_and(|a| a.iter().any(|x| x.label == g.name));
            if shown {
                Some(ed.level)
            } else {
                g.spec.base_level.or(Some(ed.level))
            }
        }),
        _ => Some(ed.level),
    };
    crate::editor::structx::sel(kind, id).map_or(Act::None, |s| Act::Select(s, level))
}

/// Select the row's element, switching to its level.
pub(crate) fn select_row(ed: &mut Editor, act: Act) {
    if let Act::Select(s, level) = act {
        if let Some(l) = level {
            ed.set_level(l);
        }
        ed.selection = vec![s];
    }
}

/// "1200\u{d7}6000": two lengths in the units of the project.
fn two_sizes(a: f64, b: f64) -> String {
    let u = crate::units::active_units();
    format!("{}\u{d7}{}", crate::units::edit_length(a, u), crate::units::edit_length(b, u))
}

/// Width and length of a ramp, sides of the box around a shaft.
fn core_size(m: &Model, kind: &str, id: i64) -> Option<String> {
    if kind == "ramp" {
        let s = m.ramp(id).ok()?;
        let len = s.path.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
        return Some(two_sizes(s.width, len));
    }
    let ring = m.shaft(id).ok()?.ring;
    let side = |v: Vec<f64>| {
        let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |r, x| (r.0.min(*x), r.1.max(*x)));
        (hi - lo).max(0.0)
    };
    (!ring.is_empty()).then(|| two_sizes(side(ring.iter().map(|p| p.0).collect()), side(ring.iter().map(|p| p.1).collect())))
}

/// `name` with the level of the row's element after it.
fn on_level(levels: &[(i64, String)], name: String, act: &Act) -> String {
    match act {
        Act::Select(_, Some(l)) => levels
            .iter()
            .find(|x| x.0 == *l)
            .map_or(name.clone(), |x| format!("{name} \u{b7} {}", x.1)),
        _ => name,
    }
}

/// Project ramps and zones, separators of the current level.
fn core_elements(ed: &Editor) -> Vec<Node> {
    use crate::tr;
    let m = &ed.model;
    let mut out = vec![];
    let levels = rows2(m, "SELECT id, name FROM level");
    let ramps = m.all_ramps().unwrap_or_default();
    if !ramps.is_empty() {
        out.push(node(
            tr("selcat.ramp", &[]),
            ramps.len().to_string(),
            Act::None,
            ramps
                .iter()
                .map(|(id, _)| {
                    let label = tr("core_tools.browser.ramp", &[("id", id.to_string().as_str())]);
                    let broken = matches!(m.ramp_problem(*id), Ok(Some(_)));
                    let act = core_act(ed, "ramp", *id);
                    let size = core_size(m, "ramp", *id).unwrap_or_default();
                    let note = if broken { format!("⚠ {size}") } else { size };
                    node(on_level(&levels, label, &act), note, act, vec![])
                })
                .collect(),
        ));
    }
    let zones = m.zones().unwrap_or_default();
    if !zones.is_empty() {
        out.push(node(
            tr("selcat.zone", &[]),
            zones.len().to_string(),
            Act::None,
            zones
                .into_iter()
                .map(|(id, z)| {
                    node(
                        z.name,
                        z.rooms.len().to_string(),
                        core_act(ed, "zone", id),
                        vec![],
                    )
                })
                .collect(),
        ));
    }
    let shafts = m.shaft_ids().unwrap_or_default();
    if !shafts.is_empty() {
        out.push(node(
            tr("selcat.shaft", &[]),
            shafts.len().to_string(),
            Act::None,
            shafts
                .iter()
                .map(|id| {
                    let label = tr("shaft_tool.browser.shaft", &[("id", id.to_string().as_str())]);
                    let act = core_act(ed, "shaft", *id);
                    node(on_level(&levels, label, &act), core_size(m, "shaft", *id).unwrap_or_default(), act, vec![])
                })
                .collect(),
        ));
    }
    let seps = m.room_seps(ed.level).unwrap_or_default();
    if !seps.is_empty() {
        out.push(node(
            tr("selcat.room_sep", &[]),
            seps.len().to_string(),
            Act::None,
            seps.iter()
                .map(|(id, _)| {
                    let label = tr("core_tools.browser.sep", &[("id", id.to_string().as_str())]);
                    node(label, "", core_act(ed, "room_sep", *id), vec![])
                })
                .collect(),
        ));
    }
    out
}

/// "Grids and reference planes".
pub fn datums(ed: &Editor, c: &Catalog) -> Vec<Node> {
    let m = &ed.model;
    let g = rows2(m, "SELECT id, name FROM grid ORDER BY name");
    let r = rows2(m, "SELECT id, name FROM ref_plane ORDER BY id");
    let mut out = vec![];
    if !g.is_empty() {
        out.push(node(
            c.t("browser.grids"),
            g.len().to_string(),
            Act::None,
            g.into_iter()
                .map(|(id, n)| node(n, "", core_act(ed, "grid", id), vec![]))
                .collect(),
        ));
    }
    if !r.is_empty() {
        out.push(node(
            c.t("browser.ref_planes"),
            r.len().to_string(),
            Act::None,
            r.into_iter()
                .map(|(id, n)| {
                    node(
                        if n.is_empty() { format!("#{id}") } else { n },
                        "",
                        core_act(ed, "ref_plane", id),
                        vec![],
                    )
                })
                .collect(),
        ));
    }
    out
}

/// Search: a node stays if its own name matches (with its subtree) or a descendant's name matches.
pub fn filter(nodes: &[Node], q: &str) -> Vec<Node> {
    let q = q.to_lowercase();
    keep(nodes, &q.split_whitespace().collect::<Vec<_>>())
}

/// The words `label` does not hold.
fn missing<'a>(words: &[&'a str], label: &str) -> Vec<&'a str> {
    let label = label.to_lowercase();
    words.iter().copied().filter(|w| !label.contains(w)).collect()
}

/// A word found on a branch counts for the rows below it: "walls 200".
fn keep(nodes: &[Node], words: &[&str]) -> Vec<Node> {
    nodes
        .iter()
        .filter_map(|n| {
            let left = missing(words, &n.label);
            if left.is_empty() {
                return Some(n.clone());
            }
            let kids = keep(&n.kids, &left);
            (!kids.is_empty()).then(|| Node { kids, ..n.clone() })
        })
        .collect()
}

pub(crate) const ROW_H: f32 = 24.0;
const INDENT: f32 = 12.0;

/// Tree node in traversal order; `span` covers the node with its subtree.
struct Flat {
    depth: u16,
    span: u32,
    key: u64,
    label: String,
    right: String,
    act: Act,
}

fn flatten(nodes: Vec<Node>, depth: u16, parent: u64, out: &mut Vec<Flat>) {
    for n in nodes {
        let mut h = DefaultHasher::new();
        (parent, &n.label).hash(&mut h);
        let key = h.finish();
        let at = out.len();
        out.push(Flat {
            depth,
            span: 1,
            key,
            label: n.label,
            right: n.right,
            act: n.act,
        });
        flatten(n.kids, depth + 1, key, out);
        out[at].span = (out.len() - at) as u32;
    }
}

/// Currently visible rows: a collapsed branch skips its subtree.
fn visible(rows: &[Flat], open: &HashSet<u64>, all: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(rows.len().min(1024));
    let mut i = 0;
    while i < rows.len() {
        out.push(i as u32);
        let r = &rows[i];
        i += if r.span > 1 && !all && !open.contains(&r.key) {
            r.span as usize
        } else {
            1
        };
    }
    out
}

/// Which of the `n` rows below `top` fall into the clip band.
fn row_window(top: f32, clip: (f32, f32), n: usize) -> std::ops::Range<usize> {
    let from = ((clip.0 - top) / ROW_H).floor().max(0.0) as usize;
    let to = (((clip.1 - top) / ROW_H).ceil().max(0.0) as usize).min(n);
    from.min(to)..to
}

#[derive(Default)]
struct Group {
    title: String,
    /// One of [`Shelves`], over the views.
    shelf: Option<&'static str>,
    icon: &'static str,
    rows: Vec<Flat>,
    shown: Vec<u32>,
    picks: Vec<Pick>,
    /// Families by project type id, those of `picks` by [`lib_key`]: their pictures and what is placed.
    items: HashMap<i64, crate::fam_pick::Item>,
    /// Layers of the wall and floor types, material of the member types: their pictures.
    bands: Vec<(Act, Vec<(String, f64)>)>,
    /// Component types whose elements differ by values of their own: how many sets of them.
    versions: HashMap<i64, u32>,
    /// The rows whose elements are marked in the views, for that stamp of the highlight.
    lit: (Option<u64>, Vec<u32>),
}

/// Key of library row `i` in [`Group::items`]: never a type id.
fn lib_key(i: usize) -> i64 {
    -1 - i as i64
}

impl Group {
    /// Finds the marked rows again once the highlight has changed; rows made anew start without.
    fn relight(&mut self) {
        let now = crate::shell::highlight::stamp();
        if self.lit.0 == now {
            return;
        }
        let is = |at: &u32| matches!(marked(&self.rows, *at as usize), Some(Do::Highlight(_, acts)) if crate::shell::highlight::shows(&acts));
        let rows = if now.is_some() { (0..self.rows.len() as u32).filter(is).collect() } else { vec![] };
        self.lit = (now, rows);
    }

    fn item(&self, at: usize) -> Option<&crate::fam_pick::Item> {
        match self.rows[at].act {
            Act::Comp(_, t) if t > 0 => self.items.get(&t),
            Act::Lib(i) => self.items.get(&lib_key(i)),
            _ => None,
        }
    }

    /// What row `at` puts into a view; a family row stands for its first type.
    fn pick(&self, at: usize) -> Option<Pick> {
        match self.rows[at].act {
            Act::Lib(i) => self.picks.get(i).cloned(),
            Act::Comp(_, 0) => self.rows.get(at + 1).filter(|k| matches!(k.act, Act::Comp(_, t) if t > 0)).and_then(|_| self.pick(at + 1)),
            Act::Comp(..) => self.item(at).map(|i| Pick { family: i.family.clone(), ty: i.ty.clone(), def: None }),
            _ => None,
        }
    }

    /// Name of the row that `at` stands under.
    fn parent(&self, at: usize) -> Option<&str> {
        let d = self.rows[at].depth;
        self.rows[..at].iter().rev().find(|r| r.depth < d).map(|r| r.label.as_str())
    }
}

/// The last pointer was a finger. A press goes to the widgets of the frame before it, so the
/// answer has to stand between touches; a mouse that moves takes it back.
fn by_finger(ui: &egui::Ui) -> bool {
    let id = egui::Id::new("c.tree.finger");
    let now = ui.input(|i| {
        let touch = i.any_touches() || i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. }));
        let mouse = i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)));
        if touch { Some(true) } else { mouse.then_some(false) }
    });
    if let Some(v) = now {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    ui.data(|d| d.get_temp(id)).unwrap_or(false)
}

/// Rows for a finger. They change height only between touches, never under a pressed one.
fn roomy(ui: &egui::Ui, finger: bool) -> bool {
    let id = egui::Id::new("c.tree.roomy");
    if !ui.input(|i| i.pointer.any_down()) {
        ui.data_mut(|d| d.insert_temp(id, finger));
    }
    ui.data(|d| d.get_temp(id)).unwrap_or(false)
}

/// Height of a row with a picture and two lines.
const TALL_H: f32 = 40.0;
const PICTURE: f32 = 32.0;
/// Heights of both rows for a finger.
const TOUCH_H: f32 = 40.0;
const TOUCH_TALL_H: f32 = 48.0;

fn is_tall(act: Act) -> bool {
    matches!(act, Act::Lib(_) | Act::Type(..)) || matches!(act, Act::Comp(_, t) if t > 0)
}

/// Upper edges of the shown rows and the lower edge of the last; `None`: all are `ROW_H` high.
fn row_tops(rows: &[Flat], shown: &[u32], roomy: bool) -> Option<Vec<f32>> {
    if !roomy && !shown.iter().any(|&i| is_tall(rows[i as usize].act)) {
        return None;
    }
    let (low, tall) = if roomy { (TOUCH_H, TOUCH_TALL_H) } else { (ROW_H, TALL_H) };
    let mut y = 0.0;
    let mut out = vec![0.0];
    for &i in shown {
        y += if is_tall(rows[i as usize].act) { tall } else { low };
        out.push(y);
    }
    Some(out)
}

/// A type's name without the family it stands under: `Window 1200x1500` reads `1200x1500`.
fn short_type<'a>(family: &str, ty: &'a str) -> &'a str {
    let cut = |rest: &'a str| rest.trim_start_matches([' ', ':', '-', '_', ',']);
    let whole = |rest: &&'a str| !rest.starts_with(char::is_alphanumeric);
    if let Some(rest) = ty.strip_prefix(family).filter(whole).map(cut).filter(|r| !r.is_empty()) {
        return rest;
    }
    let word = |s: &str| s.split_whitespace().next().unwrap_or("").to_lowercase();
    match ty.split_once(' ') {
        Some((head, rest)) if word(head) == word(family) && cut(rest).starts_with(|c: char| c.is_ascii_digit()) => cut(rest),
        _ => ty,
    }
}

/// The built-in and own families the project has not loaded, by category, and what a drag of
/// each row carries (its first type).
fn library_nodes(ed: &Editor, c: &Catalog) -> (Vec<Node>, Vec<Pick>) {
    let items = crate::fam_pick::list(&ed.model, ed.cache_key(), crate::fam_pick::Scope::All);
    let (mut nodes, mut picks): (Vec<Node>, Vec<Pick>) = (vec![], vec![]);
    for it in items.iter().filter(|i| i.type_id.is_none()) {
        if picks.iter().any(|p| p.family == it.family) {
            continue;
        }
        let Some(def) = it.def.clone() else { continue };
        let head = super::library_win::category_label(c, it.category.name());
        if nodes.last().is_none_or(|n| n.label != head) {
            nodes.push(node(head, "", Act::None, vec![]));
        }
        let leaf = node(super::library_win::family_label(c, &it.family), c.t("fam_pick.not_loaded"), Act::Lib(picks.len()), vec![]);
        if let Some(n) = nodes.last_mut() {
            n.kids.push(leaf);
        }
        picks.push(Pick { family: it.family.clone(), ty: it.ty.clone(), def: Some(def) });
    }
    (nodes, picks)
}

/// The last three: the precision the listed sizes and areas are written with.
type TreeKey = (u64, i64, usize, Lang, Units, usize, usize, usize);

/// Frame tree: SQL and filtering run only when the model or the query changes.
struct Tree {
    key: TreeKey,
    query: String,
    shelves: Shelves,
    force: bool,
    groups: Vec<Group>,
}

/// Rooms of the project by number with their areas: grouped by level, or in one list when only
/// the current level has rooms.
fn rooms(ed: &Editor, c: &Catalog) -> Vec<Node> {
    type Row = (i64, i64, String, String, String, Option<f64>);
    let read = || -> rusqlite::Result<Vec<Row>> {
        let mut st = ed.model.sql().prepare(
                "SELECT l.id, r.id, l.name, r.number, r.name, q.area FROM room r JOIN level l ON l.id=r.level \
                 LEFT JOIN room_qty q ON q.room=r.id ORDER BY l.elevation, l.id, r.id",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
        rows.collect()
    };
    let u = crate::units::active_units();
    let mut out: Vec<(i64, Node)> = vec![];
    for (level, id, on, number, name, area) in read().unwrap_or_default() {
        let area = area.map(|a| crate::units::fmt_area_in_lang(a, u, c.lang)).unwrap_or_default();
        let row = node(format!("{number} {name}").trim().to_string(), area, Act::Select(Sel::Room(id), Some(level)), vec![]);
        match out.last_mut().filter(|l| l.0 == level) {
            Some((_, l)) => l.kids.push(row),
            None => out.push((level, node(on, "", Act::None, vec![row]))),
        }
    }
    for (_, l) in &mut out {
        l.kids.sort_by(|a, b| crate::schedule::natural(&a.label, &b.label));
        l.right = l.kids.len().to_string();
    }
    if out.len() == 1 && out[0].0 == ed.level {
        return out.remove(0).1.kids;
    }
    out.into_iter().map(|l| l.1).collect()
}

/// How many elements use a type: the list "Replace type" and the marks work with. A floor type is
/// used by roofs and ceilings too, a member type by columns, beams, braces, joists and trusses.
fn uses(m: &Model, fam: Fam, id: i64) -> usize {
    let of = |kind| m.type_users(ddc_model::TypeRef::new(kind, id)).map_or(0, |u| u.len());
    type_kind(fam).map_or(0, of)
}

/// [`families`] and after them the types no element has; a project without families stays empty.
fn all_types(m: &Model, c: &Catalog) -> Vec<Node> {
    let mut out = families(m, c);
    if out.is_empty() {
        return out;
    }
    let mut n = 0;
    let mut kinds = vec![];
    for fam in [Fam::Wall, Fam::Slab, Fam::Member] {
        let free: Vec<Node> = type_dialog::types_by_name(m, fam)
            .into_iter()
            .filter(|(id, _)| uses(m, fam, *id) == 0)
            .map(|(id, name)| node(name, "", Act::Type(fam, id), vec![]))
            .collect();
        if !free.is_empty() {
            n += free.len();
            kinds.push(node(fam.label(c.lang == Lang::Ru), free.len().to_string(), Act::None, free));
        }
    }
    if n > 0 {
        out.push(node(c.t("browser.unused"), n.to_string(), Act::None, kinds));
    }
    out
}

/// Component types whose elements hold different sets of own values (none is a set too), and how
/// many sets.
fn type_versions(m: &Model) -> HashMap<i64, u32> {
    let q = "SELECT ctype, count(DISTINCT vals) AS n FROM comp GROUP BY ctype HAVING n > 1";
    let Ok(mut st) = m.sql().prepare(q) else {
        return HashMap::new();
    };
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

fn build_groups(ed: &Editor, c: &Catalog, q: &str) -> Vec<Group> {
    let m = &ed.model;
    let lists: [(&str, &'static str, Vec<Node>); 5] = [
        ("browser.group.datums", "grid", datums(ed, c)),
        ("browser.group.systems", "system", systems(m, c)),
        ("browser.group.families", "types", all_types(m, c)),
        ("browser.group.rooms", "room", rooms(ed, c)),
        ("browser.group.core", "room", core_elements(ed)),
    ];
    let (library, mut picks) = library_nodes(ed, c);
    let mut project: HashMap<i64, crate::fam_pick::Item> = HashMap::new();
    let mut lib = HashMap::new();
    {
        let at: HashMap<(&str, &str), usize> =
            picks.iter().enumerate().map(|(i, p)| ((p.family.as_str(), p.ty.as_str()), i)).collect();
        for it in crate::fam_pick::list(m, ed.cache_key(), crate::fam_pick::Scope::All).iter() {
            if let Some(t) = it.type_id {
                project.insert(t, it.clone());
            } else if let Some(&i) = at.get(&it.key()) {
                lib.entry(lib_key(i)).or_insert_with(|| it.clone());
            }
        }
    }
    let mut versions = type_versions(m);
    let q = q.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    lists
        .into_iter()
        .chain([("settings.lib_open", "component", library)])
        .enumerate()
        .map(|(salt, (title, icon, nodes))| {
            let rows = rows_of(&words, &c.t(title), &nodes, salt as u64);
            let bands = rows
                .iter()
                .filter_map(|r| match r.act {
                    Act::Type(f, id) => Some((r.act, m.type_swatch(type_kind(f)?, id).ok()?)),
                    _ => None,
                })
                .collect();
            Group {
                title: c.t(title),
                shelf: None,
                icon,
                rows,
                shown: vec![],
                picks: if title == "settings.lib_open" { std::mem::take(&mut picks) } else { vec![] },
                items: match title {
                    "settings.lib_open" => std::mem::take(&mut lib),
                    "browser.group.families" => std::mem::take(&mut project),
                    _ => HashMap::new(),
                },
                bands,
                versions: if title == "browser.group.families" { std::mem::take(&mut versions) } else { HashMap::new() },
                lit: (None, vec![]),
            }
        })
        .collect()
}

/// The rows of a group that `words` find, by its own title too.
fn rows_of(words: &[&str], title: &str, nodes: &[Node], salt: u64) -> Vec<Flat> {
    let left = missing(words, title);
    let mut rows = vec![];
    flatten(filter(nodes, &left.join(" ")), 0, salt, &mut rows);
    rows
}

/// Favourites and recent: a row per family with a star, for its type placed last, and a row per
/// type placed last. What neither the project nor the library has any more is left out.
fn shelf_groups(ed: &Editor, c: &Catalog, q: &str, s: &Shelves, versions: &HashMap<i64, u32>) -> Vec<Group> {
    use crate::fam_pick::{Item, Scope};
    if s.fav.is_empty() && s.recent.is_empty() {
        return vec![];
    }
    let all = crate::fam_pick::list(&ed.model, ed.cache_key(), Scope::All);
    // a type of the project goes before the one of the library
    let find = |is: &dyn Fn(&Item) -> bool| all.iter().filter(|i| is(i)).min_by_key(|i| i.type_id.is_none());
    let recent: Vec<&Item> = s.recent.iter().filter_map(|n| find(&|i| i.label() == *n)).collect();
    let mut fav: Vec<&Item> = s
        .fav
        .iter()
        .filter_map(|f| recent.iter().copied().find(|i| i.family == *f).or_else(|| find(&|i| i.family == *f)))
        .collect();
    fav.sort_by(|a, b| (a.category.name(), &a.family).cmp(&(b.category.name(), &b.family)));
    let q = q.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    // the salts follow those of `build_groups`
    [("fav", "complib.fav", 6, fav), ("recent", "fe.start.recent", 7, recent)]
        .into_iter()
        .map(|(shelf, title, salt, list)| {
            let mut g = Group { title: c.t(title), shelf: Some(shelf), icon: "component", ..Group::default() };
            let mut nodes = vec![];
            for it in list {
                let family = super::library_win::family_label(c, &it.family);
                let label = match short_type(&it.family, &it.ty) {
                    ty if ty == it.family => family,
                    ty => format!("{family} : {ty}"),
                };
                if let Some(t) = it.type_id {
                    let q = "SELECT family, (SELECT count(*) FROM comp WHERE ctype=t.id) FROM comp_type t WHERE t.id=?1";
                    let row = ed.model.sql().query_row(q, [t], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)));
                    let Ok((family, n)) = row else { continue };
                    let right = if n > 0 { n.to_string() } else { String::new() };
                    nodes.push(node(label, right, Act::Comp(family, t), vec![]));
                    g.items.insert(t, it.clone());
                } else if let Some(def) = it.def.clone() {
                    let i = g.picks.len();
                    nodes.push(node(label, c.t("fam_pick.not_loaded"), Act::Lib(i), vec![]));
                    g.items.insert(lib_key(i), it.clone());
                    g.picks.push(Pick { family: it.family.clone(), ty: it.ty.clone(), def: Some(def) });
                }
            }
            g.rows = rows_of(&words, &g.title, &nodes, salt);
            g.versions = versions.clone();
            g
        })
        .collect()
}

fn type_kind(f: Fam) -> Option<ddc_model::TypeKind> {
    match f {
        Fam::Wall => Some(ddc_model::TypeKind::Wall),
        Fam::Slab => Some(ddc_model::TypeKind::Slab),
        Fam::Member => Some(ddc_model::TypeKind::Member),
        Fam::Mep => None,
    }
}

/// Family (`None`: loaded components) and id of a type row.
fn type_of_row(act: Act) -> Option<(Option<Fam>, i64)> {
    match act {
        Act::Type(f, id) => Some((Some(f), id)),
        Act::Comp(_, id) if id > 0 => Some((None, id)),
        _ => None,
    }
}

/// The types of the selected elements; a big selection is read up to its 500th element.
fn selected_types(ed: &Editor) -> Vec<(Option<Fam>, i64)> {
    use crate::editor::bodies::BodyKind;
    let mut out = vec![];
    for &s in ed.selection.iter().take(500) {
        let fam = match s {
            Sel::Wall(_) => Some(Fam::Wall),
            Sel::Slab(_) => Some(Fam::Slab),
            Sel::Body(BodyKind::Column | BodyKind::Beam, _) => Some(Fam::Member),
            Sel::Comp(_) => None,
            _ => continue,
        };
        if let Some(id) = crate::modify_tools::match_type::type_of(ed, s) {
            if !out.contains(&(fam, id)) {
                out.push((fam, id));
            }
        }
    }
    out
}

/// What a drag of a wall, floor or member type row carries.
fn type_drag_of(act: Act) -> Option<TypeDrag> {
    match act {
        Act::Type(fam, id) if fam != Fam::Mep => Some(TypeDrag { fam, id }),
        _ => None,
    }
}

/// What to do after a click in the tree.
#[derive(Clone, Debug, PartialEq)]
enum Do {
    Edit(Act),
    /// All elements of the rows: in the project (true) or in the view.
    SelectAll(Vec<Act>, bool),
    Replace(Act),
    /// Two types side by side, in the window that replaces one by the other.
    Compare(Act, Act),
    Select(Act),
    Delete(Act),
    /// Starts the Component tool with a library family.
    Arm(Pick),
    /// Keeps the family for other projects.
    Keep(i64),
    /// Starts the tool that builds a wall, floor or member type.
    Place(TypeDrag),
    /// Starts the wall tool with a type.
    Wall(i64),
    /// Starts the floor, column or beam tool with a type.
    Draw(crate::tools::Kind, i64),
    /// Marks the elements of the rows in the views.
    Highlight(String, Vec<Act>),
    /// Puts the family among the favourites or takes it out.
    Star(String),
}

/// Tree navigation keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

const NAV_KEYS: [(egui::Key, NavKey); 6] = [
    (egui::Key::ArrowUp, NavKey::Up),
    (egui::Key::ArrowDown, NavKey::Down),
    (egui::Key::ArrowLeft, NavKey::Left),
    (egui::Key::ArrowRight, NavKey::Right),
    (egui::Key::Home, NavKey::Home),
    (egui::Key::End, NavKey::End),
];

/// Keyboard navigation and scroll state of the tree.
#[derive(Default)]
struct Nav {
    /// Row with the cursor (node key).
    cursor: Option<u64>,
    /// Row to scroll into view once.
    scroll_to: Option<u64>,
    /// Selection that has already triggered a scroll.
    last_sel: Vec<Sel>,
    /// Types of the selected elements, for the model revision.
    types: (u64, Vec<(Option<Fam>, i64)>),
}

/// Cursor step over the group's visible rows: `at` is the position in `shown`.
/// Returns the new position and the branch to toggle.
/// Left: an expanded branch collapses, otherwise move to the parent.
/// Right: a collapsed branch expands, an expanded one moves to its first child.
fn tree_nav(
    rows: &[Flat],
    shown: &[u32],
    open: &HashSet<u64>,
    force: bool,
    at: usize,
    key: NavKey,
) -> (usize, Option<u64>) {
    if shown.is_empty() {
        return (0, None);
    }
    let last = shown.len() - 1;
    let at = at.min(last);
    let f = &rows[shown[at] as usize];
    let branch = f.span > 1;
    let is_open = force || open.contains(&f.key);
    match key {
        NavKey::Up => (at.saturating_sub(1), None),
        NavKey::Down => ((at + 1).min(last), None),
        NavKey::Home => (0, None),
        NavKey::End => (last, None),
        NavKey::Left => {
            if branch && is_open && !force {
                return (at, Some(f.key));
            }
            let parent = (0..at)
                .rev()
                .find(|&j| rows[shown[j] as usize].depth < f.depth);
            (parent.unwrap_or(at), None)
        }
        NavKey::Right => {
            if !branch {
                (at, None)
            } else if !is_open {
                (at, Some(f.key))
            } else {
                ((at + 1).min(last), None)
            }
        }
    }
}

/// The branch chevron's centre and size come from the icon size tokens.
pub(crate) fn paint_chevron(p: &egui::Painter, m: egui::Pos2, open: bool, color: egui::Color32) {
    let a = ddc_ui::theme::icon_size::XS / 4.0;
    let pts = if open {
        vec![
            m + egui::vec2(-a, -a / 2.0),
            m + egui::vec2(0.0, a / 2.0),
            m + egui::vec2(a, -a / 2.0),
        ]
    } else {
        vec![
            m + egui::vec2(-a / 2.0, -a),
            m + egui::vec2(a / 2.0, 0.0),
            m + egui::vec2(-a / 2.0, a),
        ]
    };
    let w = ddc_ui::theme::stroke::HAIRLINE * 1.5;
    p.add(egui::Shape::line(pts, egui::Stroke::new(w, color)));
}

/// Icon centre in the row and the text start.
const LEAD_CX: f32 = ddc_ui::theme::space::XS + ddc_ui::theme::icon_size::SM / 2.0;
const TEXT_X: f32 =
    ddc_ui::theme::space::XS + ddc_ui::theme::icon_size::SM + ddc_ui::theme::space::SM;

/// Lead (chevron or icon) centre x and label x of a row: the same for branches and leaves.
pub(crate) fn slots(left: f32, depth: u16) -> (f32, f32) {
    let x = left + f32::from(depth) * INDENT;
    (x + LEAD_CX, x + TEXT_X)
}

/// A tree row is selected if its element is part of the selection.
fn is_selected(act: Act, sel: &[Sel]) -> bool {
    matches!(act, Act::Select(s, _) if sel.contains(&s))
}

/// The button of a row; Tab goes by it, the row's menu and keys do the same.
fn row_button(ui: &egui::Ui, th: &Theme, icons: &mut ddc_ui::icons::IconCache, r: egui::Rect, id: egui::Id, icon: &str, tip: &str) -> bool {
    let resp = ui.interact(r, id, egui::Sense::CLICK);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    if resp.hovered() {
        ui.painter().rect_filled(r, th.radius("sm"), th.pressed_fill());
    }
    let px = ddc_ui::theme::icon_size::SM;
    let at = egui::Rect::from_center_size(r.center(), egui::Vec2::splat(px));
    icons.paint(ui, &ddc_ui::widgets::icon_name(icon, false), px as u32, at, th.c("text.primary"));
    resp.on_hover_text(tip).clicked()
}

/// The rows whose elements row `at` stands for: its own and those under it. A single element
/// (a room, a grid line) is selected by its row, its heading marks all of them.
fn acts_under(rows: &[Flat], at: usize) -> impl Iterator<Item = Act> + '_ {
    let span = rows[at].span as usize;
    rows[at..at + span].iter().map(|r| r.act).filter(move |a| match a {
        Act::Type(..) | Act::Comp(..) | Act::System(_) | Act::Size(..) | Act::Run(..) | Act::Truss(_) | Act::Solid(_) => true,
        Act::Select(..) => span > 1,
        Act::None | Act::Empty | Act::Lib(_) => false,
    })
}

/// What a click on row `at` marks.
fn marked(rows: &[Flat], at: usize) -> Option<Do> {
    let acts: Vec<Act> = acts_under(rows, at).collect();
    (!acts.is_empty()).then(|| Do::Highlight(rows[at].label.clone(), acts))
}

/// The muted line under a name; `slanted` for a type nothing uses.
fn second_line(ui: &egui::Ui, text: &str, font: egui::FontId, color: egui::Color32, slanted: bool, room: f32) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat { font_id: font, color, italics: slanted, ..Default::default() };
    let mut job = egui::text::LayoutJob::single_section(ddc_ui::rtl::display(text).into_owned(), format);
    job.wrap = egui::text::TextWrapping {
        max_width: room.max(16.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('\u{2026}'),
    };
    ui.fonts(|f| f.layout_job(job))
}

/// Tree group. Height is computed for all rows, only those inside the scroll window are drawn,
/// so frame cost does not depend on their count. Returns the branch to toggle.
/// Keys are read only while a tree row has focus: an input field does not lose them.
#[allow(clippy::too_many_arguments)]
fn draw_rows(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    c: &Catalog,
    g: &Group,
    open: &HashSet<u64>,
    force: bool,
    sel: &[Sel],
    fav: &[String],
    nav: &mut Nav,
    out: &mut Option<Do>,
) -> Option<u64> {
    let w = ui.available_width();
    let finger = by_finger(ui);
    let roomy = roomy(ui, finger);
    let tops = row_tops(&g.rows, &g.shown, roomy);
    let total = tops.as_ref().map_or(g.shown.len() as f32 * ROW_H, |t| t[t.len() - 1]);
    let (area, _) = ui.allocate_exact_size(egui::vec2(w, total), egui::Sense::hover());
    let clip = ui.clip_rect();
    // two sections share an icon: the title keeps their row ids apart
    let base = ui.id().with(("c.tree", &g.title));
    let row_rect = |k: usize| {
        egui::Rect::from_min_size(
            egui::pos2(area.left(), area.top() + tops.as_ref().map_or(k as f32 * ROW_H, |t| t[k])),
            egui::vec2(w, tops.as_ref().map_or(ROW_H, |t| t[k + 1] - t[k])),
        )
    };
    let mut toggle = None;
    let window = match &tops {
        None => row_window(area.top(), (clip.top(), clip.bottom()), g.shown.len()),
        Some(t) => {
            let from = t[1..].partition_point(|y| area.top() + y <= clip.top());
            let to = t[..g.shown.len()].partition_point(|y| area.top() + y < clip.bottom());
            from.min(to)..to
        }
    };
    let find = |key: u64| {
        g.shown
            .iter()
            .position(|&i| g.rows[i as usize].key == key)
    };
    if let Some(k) = nav.scroll_to.and_then(find) {
        // one row of room above: a pinned section header must not cover the row
        ui.scroll_to_rect(row_rect(k).expand2(egui::vec2(0.0, ROW_H)), None);
        nav.scroll_to = None;
    }
    if let Some(p) = nav.cursor.and_then(find) {
        let id = base.with(g.shown[p]);
        if ui.memory(|m| m.has_focus(id)) {
            // keep the arrows for the tree instead of the default focus hop
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let (key, enter, del) = ui.input_mut(|i| {
                let none = egui::Modifiers::NONE;
                let key = NAV_KEYS
                    .iter()
                    .find(|(k, _)| i.consume_key(none, *k))
                    .map(|x| x.1);
                (
                    key,
                    i.consume_key(none, egui::Key::Enter),
                    i.consume_key(none, egui::Key::Delete),
                )
            });
            let cur = &g.rows[g.shown[p] as usize];
            if let Some(key) = key {
                let (to, tg) = tree_nav(&g.rows, &g.shown, open, force, p, key);
                toggle = tg;
                if to != p {
                    let row = &g.rows[g.shown[to] as usize];
                    nav.cursor = Some(row.key);
                    // now: lane_c clears scroll_to at the end of the frame
                    ui.scroll_to_rect(row_rect(to).expand2(egui::vec2(0.0, ROW_H)), None);
                    ui.memory_mut(|m| m.request_focus(base.with(g.shown[to])));
                    // a highlight on goes where the cursor goes, over rows without elements too
                    if crate::shell::highlight::follows() {
                        *out = marked(&g.rows, g.shown[to] as usize).or(out.take());
                    }
                }
                ui.ctx().request_repaint();
            }
            if enter {
                if cur.span > 1 {
                    toggle = Some(cur.key);
                } else if matches!(cur.act, Act::Select(..)) {
                    *out = Some(Do::Select(cur.act));
                } else if matches!(cur.act, Act::Lib(_)) {
                    *out = g.pick(g.shown[p] as usize).map(Do::Arm);
                } else if matches!(cur.act, Act::Size(..) | Act::Truss(_) | Act::Solid(_)) {
                    // nothing to edit behind these rows
                    *out = marked(&g.rows, g.shown[p] as usize);
                } else {
                    *out = Some(Do::Edit(cur.act));
                }
            }
            if del && matches!(cur.act, Act::Select(..)) {
                *out = Some(Do::Delete(cur.act));
            }
        }
    }
    // the focused row out of the window still interacts: egui drops the focus of an unseen
    // widget (stuck canvas keys) and a press elsewhere must surrender it
    if let Some(p) = nav.cursor.and_then(find).filter(|p| !window.contains(p)) {
        let _ = ui.interact(row_rect(p), base.with(g.shown[p]), egui::Sense::click());
    }
    for k in window {
        let at = g.shown[k];
        let f = &g.rows[at as usize];
        let r = row_rect(k);
        let library = matches!(f.act, Act::Lib(_));
        let pick = g.pick(at as usize);
        let x = r.left() + f32::from(f.depth) * INDENT;
        let tall = is_tall(f.act);
        let left = x + ddc_ui::theme::space::XS;
        let picture = egui::Rect::from_center_size(egui::pos2(left + PICTURE / 2.0, r.center().y), egui::Vec2::splat(PICTURE));
        // a finger scrolls the tree and drags a row by its picture
        let typed = type_drag_of(f.act);
        let carries = pick.is_some() || typed.is_some();
        let drag = carries && !finger;
        let sense = if drag { egui::Sense::click_and_drag() } else { egui::Sense::click() };
        let mut resp = ui.interact(r, base.with(at), sense);
        if carries && finger && tall {
            resp = resp.union(ui.interact(picture, base.with((at, "picture")), egui::Sense::click_and_drag()));
        }
        if carries && resp.dragged() {
            library_win::ghost(ui.ctx(), th, &f.label);
        }
        if let Some(d) = typed {
            resp.dnd_set_drag_payload(d);
        }
        if let Some(pick) = pick.as_ref() {
            resp.dnd_set_drag_payload(pick.clone());
            if library && resp.double_clicked() && nav.cursor == Some(f.key) {
                *out = Some(Do::Arm(pick.clone()));
            }
        }
        // the row whose elements are marked in the views, and the types of what is selected
        let lit = g.lit.1.contains(&at);
        let of_sel = type_of_row(f.act).is_some_and(|t| nav.types.1.contains(&t));
        let mut fg = ddc_ui::widgets::paint_state(ui, th, r, &resp, lit || is_selected(f.act, sel));
        if lit {
            fg = th.c("text.primary");
            let bar = egui::Rect::from_min_size(r.min, egui::vec2(2.0, r.height()));
            ui.painter().rect_filled(bar, 0.0, th.c("accent"));
        }
        if of_sel {
            fg = th.c("accent");
        }
        let branch = f.span > 1;
        // a type with no instances is greyed: it is a candidate for purge
        let is_type = matches!(f.act, Act::Type(..) | Act::Comp(..));
        let unused = !branch && (f.act == Act::Empty || (is_type && f.right.is_empty()));
        let tc = if unused && !tall { th.c("text.disabled") } else { fg };
        let (lead_x, mut text_x) = slots(r.left(), f.depth);
        if tall {
            text_x = left + PICTURE + ddc_ui::theme::space::SM;
            let bands = g.bands.iter().find(|b| b.0 == f.act);
            match g.item(at as usize).and_then(|it| crate::fam_pick::texture(ui.ctx(), it)) {
                Some(t) => {
                    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                    ui.painter().image(t.id(), picture, uv, egui::Color32::WHITE); // design-lint: data (no tint)
                }
                None if bands.is_some() => {
                    let bands = bands.map_or(&[][..], |b| b.1.as_slice());
                    super::type_catalog_view::paint_bands(ui.painter(), th, picture, bands);
                }
                None => {
                    let px = ddc_ui::theme::icon_size::SM;
                    let ic = egui::Rect::from_center_size(picture.center(), egui::Vec2::splat(px));
                    icons.paint(ui, &ddc_ui::widgets::icon_name(g.icon, false), px as u32, ic, tc);
                }
            }
        } else if branch {
            let m = egui::pos2(lead_x, r.center().y);
            paint_chevron(ui.painter(), m, force || open.contains(&f.key), tc);
        } else {
            let px = ddc_ui::theme::icon_size::SM;
            let ic = egui::Rect::from_center_size(
                egui::pos2(lead_x, r.center().y),
                egui::Vec2::splat(px),
            );
            icons.paint(ui, &ddc_ui::widgets::icon_name(g.icon, false), px as u32, ic, tc);
        }
        let sp = ddc_ui::theme::space::SM;
        // with no right column the label runs almost to the edge
        let end = if f.right.is_empty() || tall { ddc_ui::theme::space::XXS } else { sp };
        let mut room = r.right() - text_x - end;
        if !f.right.is_empty() && !tall {
            let gr = ui.painter().text(
                r.right_center() - egui::vec2(sp, 0.0),
                egui::Align2::RIGHT_CENTER,
                &f.right,
                th.font(Role::Numeric),
                th.c("text.secondary"),
            );
            room -= gr.width() + sp;
        }
        // the buttons come with the pointer, for a finger with the marked row
        let near = lit || (!finger && ui.rect_contains_pointer(r));
        let side = if roomy { TOUCH_H } else { 20.0 };
        // the star of a favourite is always there
        let star = pick.as_ref().filter(|_| tall).map(|p| (p.family.clone(), fav.contains(&p.family)));
        if let Some((family, on)) = star.as_ref().filter(|s| s.1 || near) {
            let at_px = egui::pos2(text_x + room - side / 2.0, r.center().y);
            let b = egui::Rect::from_center_size(at_px, egui::Vec2::splat(side));
            if super::library_fav::star_at(ui, th, c, b, base.with((at, "star")), *on, egui::Sense::CLICK) {
                *out = Some(Do::Star(family.clone()));
            }
            room -= side + ddc_ui::theme::space::XXS;
        }
        if tall && near {
            let place = pick.clone().map(Do::Arm).or(typed.map(Do::Place)).map(|go| ("plus", c.t("complib.place"), go));
            let edit = (!library).then(|| ("params", c.t("browser.menu.edit_type"), Do::Edit(f.act)));
            for (icon, tip, go) in [place, edit].into_iter().flatten() {
                let at_px = egui::pos2(text_x + room - side / 2.0, r.center().y);
                let b = egui::Rect::from_center_size(at_px, egui::Vec2::splat(side));
                if row_button(ui, th, icons, b, base.with((at, icon)), icon, &tip) {
                    *out = Some(go);
                }
                room -= side + ddc_ui::theme::space::XXS;
            }
        }
        let before = nav.cursor;
        if resp.clicked() {
            nav.cursor = Some(f.key);
            resp.request_focus();
        } else if resp.gained_focus() {
            // Tab came here: the arrows go on from this row
            nav.cursor = Some(f.key);
        }
        let font = th.font(if of_sel || (branch && f.depth == 0) {
            Role::BodyStrong
        } else {
            Role::Body
        });
        let cut = if tall {
            // the size at the end tells types apart: it is never cut off
            let name = match g.parent(at as usize) {
                Some(family) if !library => short_type(family, &f.label),
                _ => f.label.as_str(),
            };
            let text = ddc_ui::widgets::shell_kit::elided_middle(ui, name, font, tc, room);
            let below = if library {
                f.right.clone()
            } else if unused {
                c.t("browser.type_unused")
            } else {
                c.tf("browser.n_in_project", &[("n", f.right.as_str())])
            };
            let sub = th.c(if unused { "text.disabled" } else { "text.secondary" });
            let own = match f.act {
                Act::Comp(_, t) => g.versions.get(&t).map(|n| c.tf("browser.n_versions", &[("n", n.to_string().as_str())])),
                _ => None,
            };
            // the warning stays whole, the number before it gives way
            let own = own.map(|v| second_line(ui, &format!(" \u{b7} {v}"), th.font(Role::Small), th.c("warning"), false, room));
            let left = room - own.as_ref().map_or(0.0, |v| v.size().x);
            let below = second_line(ui, &below, th.font(Role::Small), sub, unused, left);
            let top = r.center().y - (text.size().y + below.size().y) / 2.0;
            let cut = name.len() != f.label.len() || text.text() != ddc_ui::rtl::display(name);
            let h = text.size().y;
            ui.painter().galley(egui::pos2(text_x, top), text, tc);
            let end = text_x + below.size().x;
            ui.painter().galley(egui::pos2(text_x, top + h), below, sub);
            if let Some(v) = own {
                ui.painter().galley(egui::pos2(end, top + h), v, sub);
            }
            cut
        } else {
            let text = ddc_ui::widgets::shell_kit::elided(ui, &f.label, font, tc, room);
            let cut = text.elided;
            let pos = egui::pos2(text_x, r.center().y - text.size().y / 2.0);
            ui.painter().galley(pos, text, tc);
            cut
        };
        let resp = if cut {
            resp.on_hover_text(&f.label)
        } else {
            resp
        };
        if resp.clicked() {
            // the chevron of a branch folds it, its name marks what is under it
            let on_chevron = branch && resp.interact_pointer_pos().is_some_and(|p| p.x < text_x);
            // Ctrl on a second type: both side by side
            let first = g.rows.iter().find(|r| Some(r.key) == before).map(|r| r.act);
            let pair = first.filter(|a| {
                let (a, b) = (type_of_row(*a), type_of_row(f.act));
                a != b && a.is_some() && b.is_some() && a.map(|x| x.0) == b.map(|x| x.0)
            });
            let ctrl = ui.input(|i| i.modifiers.command);
            let mark = marked(&g.rows, at as usize).filter(|_| !on_chevron);
            match pair.filter(|_| ctrl).map(|a| Do::Compare(a, f.act)).or(mark) {
                Some(m) => *out = Some(m),
                None if branch => toggle = Some(f.key),
                None => {}
            }
        }
        if !branch && matches!(f.act, Act::Select(..)) && resp.clicked() {
            *out = Some(Do::Select(f.act));
        }
        // egui counts a quick click on another row as a second one: a double click stays on its row
        if !branch && !library && f.act != Act::Empty && resp.double_clicked() && before == Some(f.key) {
            *out = Some(Do::Edit(f.act));
        }
        menu(&resp, &g.rows, at as usize, pick, star, c, th, out);
    }
    toggle
}

/// "Place" of a row: the tools that build it. One member type serves columns and beams, so both
/// are named; a row nothing can place has none.
fn places(act: Act, pick: Option<Pick>, c: &Catalog) -> Vec<(String, Do)> {
    use crate::tools::Kind;
    let place = c.t("complib.place");
    match (pick, act) {
        (Some(p), _) => vec![(place, Do::Arm(p))],
        (None, Act::Type(Fam::Wall, id)) => vec![(place, Do::Wall(id))],
        (None, Act::Type(Fam::Slab, id)) => vec![(place, Do::Draw(Kind::Floor, id))],
        (None, Act::Type(Fam::Member, id)) => [Kind::StructColumn, Kind::Beam]
            .map(|k| (format!("{place}: {}", c.t(&format!("tool.{}", k.key()))), Do::Draw(k, id)))
            .into(),
        _ => vec![],
    }
}

/// "Select all" of a row: its elements in the view or in the project.
fn select_all_menu(ui: &mut egui::Ui, th: &Theme, c: &Catalog, rows: &[Flat], at: usize, out: &mut Option<Do>) {
    let label = c.t("browser.menu.select_all");
    ddc_ui::widgets::menu_sub(ui, th, Some("select-all"), &label, true, |ui| {
        for (project, key) in [(false, "browser.menu.in_view"), (true, "browser.menu.in_project")] {
            if crate::ctx_menu::item_icon(ui, th, None, &c.t(key), "").clicked() {
                *out = Some(Do::SelectAll(acts_under(rows, at).collect(), project));
                ui.close();
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn menu(
    r: &egui::Response,
    rows: &[Flat],
    at: usize,
    pick: Option<Pick>,
    star: Option<(String, bool)>,
    c: &Catalog,
    th: &Theme,
    out: &mut Option<Do>,
) {
    use crate::ctx_menu::{self, item_icon};
    let act = rows[at].act;
    if matches!(act, Act::None | Act::Empty) && acts_under(rows, at).next().is_none() {
        return;
    }
    let place = places(act, pick, c);
    r.context_menu(|ui| {
        for (label, go) in place {
            if item_icon(ui, th, Some("component"), &label, "").clicked() {
                *out = Some(go);
                ui.close();
            }
        }
        if let Some((family, on)) = star {
            let label = c.t(if on { "complib.fav_drop" } else { "complib.fav_add" });
            if item_icon(ui, th, None, &label, "").clicked() {
                *out = Some(Do::Star(family));
                ui.close();
            }
        }
        match act {
            Act::Type(..) | Act::Comp(..) => {
                if item_icon(ui, th, Some("properties"), &c.t("browser.menu.edit_type"), ctx_menu::OPEN)
                    .clicked()
                {
                    *out = Some(Do::Edit(act));
                    ui.close();
                }
                select_all_menu(ui, th, c, rows, at, out);
                if item_icon(ui, th, Some("swap-type"), &c.t("browser.menu.replace"), "").clicked() {
                    *out = Some(Do::Replace(act));
                    ui.close();
                }
                if let Act::Comp(family, _) = act {
                    if item_icon(ui, th, Some("library"), &c.t("family_keep.keep"), "").clicked() {
                        *out = Some(Do::Keep(family));
                        ui.close();
                    }
                }
            }
            Act::System(id) | Act::Run(id, _) => {
                if item_icon(ui, th, Some("properties"), &c.t("browser.menu.system_props"), ctx_menu::OPEN)
                    .clicked()
                {
                    *out = Some(Do::Edit(Act::System(id)));
                    ui.close();
                }
                select_all_menu(ui, th, c, rows, at, out);
            }
            Act::Select(..) => {
                if item_icon(ui, th, Some("select"), &crate::tr("core_tools.browser.select", &[]), ctx_menu::OPEN)
                    .clicked()
                {
                    *out = Some(Do::Select(act));
                    ui.close();
                }
                ddc_ui::widgets::menu_divider(ui, th);
                if item_icon(ui, th, Some("delete"), &crate::tr("core_tools.browser.delete", &[]), ctx_menu::DELETE)
                    .clicked()
                {
                    *out = Some(Do::Delete(act));
                    ui.close();
                }
            }
            Act::None | Act::Size(..) | Act::Truss(_) | Act::Solid(_) => select_all_menu(ui, th, c, rows, at, out),
            Act::Empty | Act::Lib(_) => {}
        }
    });
}

thread_local! {
    /// "Select all in view" took a whole level; what the view does not show is to be let go.
    static VIEW_PICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Keeps of an in-view pick only what the view shows: a hidden element must not be selected.
pub(crate) fn narrow_view_pick(a: &mut crate::shell::EditorApp) {
    if !VIEW_PICK.take() {
        return;
    }
    let shown: std::collections::HashSet<crate::editor::Sel> = crate::modify_tools::in_view(a).into_iter().collect();
    let all = a.ed.selection.len();
    a.ed.selection.retain(|s| shown.contains(s));
    if a.ed.selection.len() != all {
        let n = a.ed.selection.len().to_string();
        a.ed.status = Some(a.sh.cat.tf("browser.selected", &[("what", n.as_str())]));
    }
}

#[cfg(test)]
mod view_pick_tests {
    use crate::editor::{Editor, Sel};
    use ddc_geom::v2;

    #[test]
    fn select_all_in_view_leaves_hidden_elements() {
        let mut a = crate::shell::EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.ed.commit_walls(vec![(v2(0.0, 0.0), v2(4.0, 0.0)), (v2(0.0, 3.0), v2(4.0, 3.0))]);
        let ids: Vec<Sel> = a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        a.ed.selection = vec![ids[0]];
        a.run("mod.hide");
        a.ed.selection = ids.clone();
        super::VIEW_PICK.set(true);
        super::narrow_view_pick(&mut a);
        assert_eq!(a.ed.selection, vec![ids[1]]);
    }
}

/// Favourites and recent, at the top of the project browser; true when a row is there.
pub fn shelves(ui: &mut egui::Ui, th: &Theme, icons: &mut ddc_ui::icons::IconCache, c: &Catalog, ed: &mut Editor) -> bool {
    draw_groups(ui, th, icons, c, ed, true)
}

/// Project browser groups (below views and levels).
pub fn lane_c(ui: &mut egui::Ui, th: &Theme, icons: &mut ddc_ui::icons::IconCache, c: &Catalog, ed: &mut Editor) -> bool {
    draw_groups(ui, th, icons, c, ed, false)
}

/// The header of a group: one of [`Shelves`] opens as the preferences say and tells a change.
fn group_head(ui: &mut egui::Ui, th: &Theme, g: &Group, n: usize, tip: Option<&str>, closed: &[String]) -> super::browser_sec::Section {
    let Some(shelf) = g.shelf else {
        return super::browser_sec::section(ui, th, &g.title, &g.title, Some(n), tip);
    };
    let key = format!("browser.shelf.{shelf}");
    let id = crate::ui_kit::section_id(&key);
    let was = !closed.iter().any(|x| x == shelf);
    ui.data_mut(|d| {
        if d.get_persisted::<bool>(id).is_none() {
            d.insert_persisted(id, was);
        }
    });
    let sec = super::browser_sec::section(ui, th, &key, &g.title, Some(n), tip);
    if sec.open != was {
        with(|s| s.fold = Some((shelf, sec.open)));
        ui.ctx().request_repaint();
    }
    sec
}

/// The groups over the views (`top`) or below the levels, both from one tree.
fn draw_groups(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut ddc_ui::icons::IconCache,
    c: &Catalog,
    ed: &mut Editor,
    top: bool,
) -> bool {
    let shelves = with(|s| s.shelves.clone());
    let (q, expand, mut open, tree, mut nav) = with(|s| {
        (
            s.query.clone(),
            s.expand,
            std::mem::take(&mut s.open),
            s.tree.take(),
            std::mem::take(&mut s.nav),
        )
    });
    let force = expand || !q.trim().is_empty();
    let (dec, den) = (crate::units::length_decimals(), crate::units::frac_denominator());
    let key = (ed.revision, ed.level, ed.rooms.len(), c.lang, crate::units::active_units(), dec, den, crate::units::precision().0);
    let mut tree = match tree {
        Some(t) if t.key == key && t.query == q && t.shelves == shelves => t,
        _ => {
            let mut groups = build_groups(ed, c, &q);
            let versions = groups.iter_mut().find(|g| g.icon == "types").map(|g| std::mem::take(&mut g.versions));
            let versions = versions.unwrap_or_default();
            let over = shelf_groups(ed, c, &q, &shelves, &versions);
            if let Some(g) = groups.iter_mut().find(|g| g.icon == "types") {
                g.versions = versions;
            }
            groups.extend(over);
            Tree { key, groups, query: q, shelves: shelves.clone(), force: !force }
        }
    };
    if tree.force != force {
        for g in &mut tree.groups {
            g.shown = visible(&g.rows, &open, force);
        }
        tree.force = force;
    }
    // the groups below the levels follow the selection for both
    if !top && nav.last_sel != ed.selection {
        nav.last_sel = ed.selection.clone();
        // bring the newly selected element into view once
        nav.scroll_to = tree
            .groups
            .iter()
            .flat_map(|g| g.shown.iter().map(move |&i| &g.rows[i as usize]))
            .find(|f| is_selected(f.act, &ed.selection))
            .map(|f| f.key);
        nav.types = (ed.revision, selected_types(ed));
    } else if !top && nav.types.0 != ed.revision {
        nav.types = (ed.revision, selected_types(ed));
    }
    let mut any = false;
    let mut import = false;
    let mut out = None;
    let sel = if top { vec![] } else { ed.selection.clone() };
    crate::ui_kit::column(ui, |ui| {
        for g in tree.groups.iter_mut().filter(|g| g.shelf.is_some() == top) {
            if g.rows.is_empty() {
                // the families of a new project: say so instead of hiding the section
                if g.icon == "types" && !force {
                    let tip = c.t("browser.import_types");
                    let s = super::browser_sec::section(ui, th, &g.title, &g.title, Some(0), Some(&tip));
                    import |= s.add;
                    if s.open {
                        crate::ui_kit::empty_state_compact_lang(ui, c.lang == Lang::Ru, "families");
                    }
                }
                continue;
            }
            any = true;
            // rooms are counted themselves, not the levels they stand under
            let rooms = g.rows.iter().filter(|f| matches!(f.act, Act::Select(Sel::Room(_), _))).count();
            let n = if rooms > 0 { rooms } else { g.rows.iter().filter(|f| f.depth == 0).count() };
            let tip = (g.icon == "types").then(|| c.t("browser.import_types"));
            let sec = group_head(ui, th, g, n, tip.as_deref(), &shelves.closed);
            import |= sec.add;
            if sec.open {
                g.relight();
                let toggled = draw_rows(ui, th, icons, c, g, &open, force, &sel, &shelves.fav, &mut nav, &mut out);
                if let Some(k) = toggled {
                    if !open.remove(&k) {
                        open.insert(k);
                    }
                    g.shown = visible(&g.rows, &open, force);
                }
            }
        }
    });
    if import {
        super::type_library::open_import();
    }
    let u = ed.tool.units;
    match out {
        Some(Do::Edit(Act::Type(f, id))) if f.layered_kind().is_some() => {
            super::with_type_dialog(ed, f, id);
        }
        Some(Do::Edit(Act::Type(f, id))) => {
            let mut d = TypeDraft::load(&ed.model, f, id, u);
            d.structure = f.layered();
            with(|s| type_dialog::open_in(&mut s.type_dlg, d, &ed.model));
        }
        Some(Do::Edit(Act::System(id) | Act::Run(id, _))) => {
            let d = TypeDraft::load(&ed.model, Fam::Mep, id, u);
            with(|s| type_dialog::open_in(&mut s.type_dlg, d, &ed.model));
        }
        Some(Do::Edit(Act::Comp(fid, t))) => open_on(&ed.model, fid, Some(t)),
        Some(Do::SelectAll(acts, project)) => {
            VIEW_PICK.set(!project);
            let mut found = crate::shell::highlight::members(&ed.model, &acts);
            found.retain(|i| project || i.level == Some(ed.level));
            let levels: HashSet<Option<i64>> = found.iter().map(|i| i.level).collect();
            let (n, m) = (found.len().to_string(), levels.len().to_string());
            ed.selection = crate::shell::highlight::as_selection(ed, &found);
            let what = crate::tr_lang(c.lang == Lang::Ru, "type_dialog.rt.preview", &[("n", &n), ("m", &m)]);
            ed.status = Some(c.tf("browser.selected", &[("what", what.as_str())]));
        }
        Some(Do::Replace(act)) => replace_type::open(act),
        Some(Do::Keep(family)) => crate::family_keep::keep_soon(family),
        Some(Do::Compare(a, b)) => {
            replace_type::open_with(a, type_of_row(b).map(|t| t.1).filter(|b| replace_type::targets(&ed.model, a).iter().any(|t| t.0 == *b)))
        }
        Some(Do::Draw(kind, id)) => crate::tools::arm_typed(ed, kind, id, c.lang),
        Some(Do::Place(d)) => type_drag::arm(ed, d, c.lang),
        Some(Do::Wall(id)) => type_drag::arm(ed, TypeDrag { fam: Fam::Wall, id }, c.lang),
        Some(Do::Arm(pick)) => crate::tools::component::arm_with(ed, &pick, c.lang),
        Some(Do::Select(act)) => select_row(ed, act),
        Some(Do::Star(family)) => {
            with(|s| s.star = Some(family));
            ui.ctx().request_repaint();
        }
        Some(Do::Highlight(label, acts)) => crate::shell::highlight::set(ed, label, acts),
        Some(Do::Delete(act)) => {
            // no level switch: an empty zone has no level
            if let Act::Select(s, _) = act {
                ed.selection = vec![s];
                ed.delete_selection();
            }
        }
        _ => {}
    }
    if !top {
        nav.scroll_to = None;
    }
    with(|s| {
        s.open = open;
        s.tree = Some(tree);
        s.nav = nav;
    });
    any
}

/// Way out of the no-hit state: empties the search box.
pub fn clear_search() {
    with(|s| s.query.clear());
}

/// Widget id of the search field.
pub fn search_id() -> egui::Id {
    egui::Id::new("ddc-browser.search")
}

/// Search field above the tree, on the tree's row slots: the glyph where row icons sit, the text
/// where row labels start. Esc empties it and keeps focus; Ctrl+F focuses it from the browser.
pub fn search(ui: &mut egui::Ui, c: &Catalog) -> ddc_ui::widgets::field::FieldOutput {
    let th = ddc_ui::theme::of(ui.ctx());
    let id = search_id();
    // the context is read outside input_mut: its lock is not re-entrant
    let active = super::pane_focus::browser_active(ui.ctx());
    let wants = active
        && ui.input_mut(|i| {
            let hit = i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                    if super::pane_focus::plain_ctrl_f(*key, *modifiers))
            });
            hit && i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
        });
    if wants {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let hint = c.t("browser.search_hint");
    let tip = c.t("browser.reset_search");
    let w = ui.available_width();
    with(|s| {
        ddc_ui::widgets::field::TextField::new(&mut s.query)
            .id(id)
            .hint(&hint)
            .labelled_by(id.with("lbl"), &hint)
            .width(w)
            .search("find", LEAD_CX - ddc_ui::theme::icon_size::SM / 2.0, TEXT_X, &tip)
            .show(ui, &th)
    })
}

/// Acceptance-shot scenarios (`--shot-scenario C1..C4`, a CLI flag): they prepare the selection/windows
/// once. The older flag name is a hidden alias kept for existing screenshot scripts.
fn demo(app: &mut EditorApp) {
    let want = with(|s| {
        if s.demo.is_some() {
            return None;
        }
        let a: Vec<String> = std::env::args().collect();
        let v = a
            .iter()
            .position(|x| x == "--shot-scenario" || x == "--lane-c")
            .and_then(|i| a.get(i + 1).cloned())
            .unwrap_or_default();
        s.demo = Some(v.clone());
        (!v.is_empty()).then_some(v)
    });
    let Some(w) = want else { return };
    let ed = &mut app.ed;
    let u = ed.tool.units;
    match w.as_str() {
        "C1" => {
            let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
            if let Some(&last) = ids.last() {
                ed.edit_wall(last, None, None, Some(2.7));
            }
            ed.selection = ids.iter().map(|&i| Sel::Wall(i)).collect();
            if let Some(r) = ed.rooms.first() {
                ed.selection.push(Sel::Room(r.id));
            }
            ed.status = None;
        }
        "C2" => {
            let id = type_dialog::types_of(&ed.model, Fam::Wall)
                .into_iter()
                .find(|t| t.1.contains("380"))
                .map_or(0, |t| t.0);
            let mut d = TypeDraft::load(&ed.model, Fam::Wall, id, u);
            d.structure = true;
            with(|s| s.type_dlg = Some(d));
        }
        "C3" => {
            ed.selection.clear();
            if let Some(f) = ddc_model::library()
                .ok()
                .and_then(|v| v.into_iter().find(|f| f.name == "Table"))
            {
                let mut d = Draft::from_family(&f);
                if let Some(r) = d.rows.iter_mut().find(|r| r.name == "LegH") {
                    r.formula = "Height - Top + 2".into();
                }
                with(|s| s.params = Some(d));
            }
        }
        "C4" => {
            let m = &mut ed.model;
            for n in ["Table", "Chair", "WC"] {
                let _ = m.load_library_family(n);
            }
            let _ = m.add_member_type(
                "\u{41a}\u{43e}\u{43b}\u{43e}\u{43d}\u{43d}\u{430} 400×400",
                &ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 },
                "Concrete",
            );
            let _ = m.add_catalog_member_type("HEA200");
            let lvl = ed.level;
            if let Ok(s) = m.add_mep_system("\u{41f}1", ddc_model::SystemKind::SupplyAir) {
                for (w, x) in [(0.4, 0.0), (0.4, 2.0), (0.25, 4.0)] {
                    let sec = ddc_model::MepSection::new(
                        ddc_model::MepDomain::Duct,
                        ddc_model::MepShape::Round { d: w },
                    );
                    let _ = m.add_mep_run(&ddc_model::RunSpec::new(
                        s,
                        lvl,
                        sec,
                        vec![(x, 1.0, 2.8), (x + 1.8, 1.0, 2.8)],
                    ));
                }
            }
            if let Ok(s) = m.add_mep_system("\u{412}1", ddc_model::SystemKind::ColdWater) {
                if let Ok(r) = ddc_model::RunSpec::pipe(
                    s,
                    lvl,
                    ddc_model::PipeMaterial::Steel,
                    25,
                    vec![(0.5, 3.0, 0.6), (3.5, 3.0, 0.6)],
                ) {
                    let _ = m.add_mep_run(&r);
                }
            }
            let _ = ed.reload();
            ed.status = None;
            with(|s| s.expand = true);
        }
        _ => {}
    }
}

/// Opens the type dialog on the first wall type, renamed to `name` (blank: a refused edit).
#[cfg(test)]
pub(crate) fn seed_type_draft_for_test(ed: &Editor, name: &str) {
    let mut d = TypeDraft::first(&ed.model, Fam::Wall, ed.tool.units);
    d.name = name.into();
    with(|s| s.type_dlg = Some(d));
}

/// The wall type names of the model, for checking a saved rename.
#[cfg(test)]
pub(crate) fn wall_type_names_for_test(m: &Model) -> Vec<String> {
    type_dialog::types_of(m, Fam::Wall).into_iter().map(|t| t.1).collect()
}

/// Why the type dialog refused, as it shows it.
#[cfg(test)]
pub(crate) fn type_error_for_test() -> Option<String> {
    with(|s| s.type_dlg.as_ref().and_then(|d| d.error.clone()))
}

/// Opens the parameter editor on the first project family (else the first library one) with
/// one added type; returns the family name.
#[cfg(test)]
pub(crate) fn seed_params_draft_for_test(ed: &Editor) -> String {
    let m = &ed.model;
    let f = m
        .families()
        .ok()
        .and_then(|v| v.first().and_then(|(id, _)| m.family(*id).ok()))
        .unwrap_or_else(|| ddc_model::library().unwrap().into_iter().next().unwrap());
    let mut d = Draft::from_family(&f);
    d.types.push(("Zz T".into(), vec![String::new(); d.rows.len()]));
    with(|s| s.params = Some(d));
    f.name
}

#[cfg(test)]
#[path = "param_save_tests.rs"]
mod param_save_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_question_sees_saves_and_discards_the_type_dialog() {
        let mut e = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let stored = TypeDraft::first(&e.model, Fam::Wall, e.tool.units).stored_name().to_string();
        seed_type_draft_for_test(&e, &stored);
        assert_eq!(drafts(&e.model), (None, None), "an unedited dialog is no draft");
        seed_type_draft_for_test(&e, "Zz Type");
        assert_eq!(drafts(&e.model).0.as_deref(), Some(stored.as_str()));
        discard_drafts();
        assert!(with(|s| s.type_dlg.is_none()), "Discard closes it unsaved");
        assert!(!wall_type_names_for_test(&e.model).contains(&"Zz Type".to_string()));
        // a blank name refuses: the dialog stays with its reason, nothing is written
        seed_type_draft_for_test(&e, "  ");
        let rev = e.revision;
        assert!(!save_drafts(&mut e, &c));
        assert_eq!(e.revision, rev);
        assert!(type_error_for_test().is_some());
        assert!(drafts(&e.model).0.is_some(), "the draft is kept");
        with(|s| s.type_dlg.as_mut().unwrap().name = "Zz Type".into());
        assert!(save_drafts(&mut e, &c));
        assert!(wall_type_names_for_test(&e.model).contains(&"Zz Type".to_string()));
        assert_eq!(drafts(&e.model), (None, None));
    }

    /// Whether the library window is drawn after three frames of the browser windows.
    fn library_drawn(a: &mut EditorApp, ctx: &egui::Context, th: &mut Theme) -> bool {
        let id = egui::Id::new(("ddc.dialog", "component_library"));
        for _ in 0..3 {
            crate::layout_contract::pass(ctx, th, id, vec![], &mut |ctx: &egui::Context| windows(ctx, a));
        }
        // the area's state outlives the window: only the visible layers tell what was drawn
        ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.id == id))
    }

    #[test]
    fn pressing_cancel_on_a_running_part_job_ends_it_and_adds_nothing() {
        use egui::accesskit::Role as Ak;
        let mut a = crate::layout_contract::app_in(Lang::En);
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../io/tests/data/step/cylinder_mm.stp"));
        open_library_window();
        let step = crate::complib::FileStep { stage: 0, done: 3, total: 8 };
        with(|s| s.load_job = Some(crate::complib::FileJob::held(path, step)));
        let id = egui::Id::new(("ddc.dialog", "component_library"));
        let frame = |a: &mut EditorApp, th: &mut Theme, ev: Vec<egui::Event>| {
            crate::layout_contract::pass(&ctx, th, id, ev, &mut |ctx: &egui::Context| windows(ctx, a))
        };
        let mut at = None;
        for _ in 0..4 {
            let p = frame(&mut a, &mut th, vec![]);
            at = p.controls.iter().find(|c| c.role == Ak::Button && c.label == "Cancel").map(|c| c.rect.center());
            if at.is_some() {
                break;
            }
        }
        let at = at.expect("the running job draws Cancel");
        assert!(with(|s| s.load_job.is_some()), "the job runs");
        let btn = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut a, &mut th, vec![egui::Event::PointerMoved(at)]);
        frame(&mut a, &mut th, vec![btn(true)]);
        frame(&mut a, &mut th, vec![btn(false)]);
        for _ in 0..3 {
            frame(&mut a, &mut th, vec![]);
        }
        assert!(with(|s| s.load_job.is_none()), "the click on Cancel ends the job");
        assert!(with(|s| s.library.as_ref().is_some_and(|l| l.import.is_none())), "nothing to preview");
        let st = a.ed.status.clone().unwrap_or_default();
        assert!(st.contains("cylinder_mm.stp") && !st.contains("ux_library."), "{st}");
    }

    const JOB_FAM: &str = "family Job Crate\ncategory generic\nhost floor\n\
        param S length type 400mm\ntype \"Small\" S=400mm\n\
        extrude B rect(0, 0, S, S) z(0, S)\nsymbol rect(0, 0, S, S)\n";

    #[test]
    fn a_family_file_is_read_off_the_ui_thread_rising_and_cancel_adds_nothing() {
        use std::sync::{mpsc, Arc, Mutex};
        use std::time::Duration;
        let dir = std::env::temp_dir().join(format!("ddc-famjob-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("three.fam");
        let fam = |n: &str| JOB_FAM.replace("Job Crate", n);
        std::fs::write(&path, format!("{}\n---\n{}\n---\n{}", fam("Job A"), fam("Job B"), fam("Job C"))).unwrap();
        let mine = || crate::complib::user_dir().map(|d| crate::complib::user_families(&d).0.len());
        let before = mine();
        let (tell, seen) = mpsc::channel::<crate::complib::FileStep>();
        let (go, gate) = mpsc::channel::<()>();
        let (tell, gate) = (Mutex::new(tell), Mutex::new(gate));
        // the worker stops at every step until the test lets it go
        crate::complib::hook_file_steps(Some(Arc::new(move |s: crate::complib::FileStep| {
            let _ = tell.lock().unwrap().send(s);
            let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(5));
        })));
        let mut a = crate::layout_contract::app_in(Lang::En);
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        crate::file_pick::script_picks(vec![path.clone(), path.clone()]);
        assert!(a.run("mgr.load"));
        // the worker stops at its first step: a load on the UI thread would have added the families here
        assert_eq!(mine(), before, "the command loaded the file itself");
        assert!(with(|s| s.load_job.is_some()), "the load runs as a job");
        let mut last = 0.0f32;
        loop {
            let step = seen.recv_timeout(Duration::from_secs(5)).expect("the job reports");
            let f = with(|s| s.load_job.as_ref().map(|j| j.progress.now().fraction())).expect("running");
            assert!(f >= last, "progress fell: {last} -> {f}");
            last = f;
            go.send(()).unwrap();
            if step.stage == 2 {
                break;
            }
        }
        assert_eq!(last, 1.0);
        let t = web_time::Instant::now();
        while with(|s| s.load_job.is_some()) {
            library_drawn(&mut a, &ctx, &mut th);
            assert!(t.elapsed() < Duration::from_secs(5), "the job never ended");
        }
        library_drawn(&mut a, &ctx, &mut th);
        let imp = with(|s| s.library.as_ref().and_then(|l| l.import.clone())).expect("the preview");
        assert_eq!(imp.got.map(|v| v.len()), Ok(3));
        // Cancel while the worker holds the first step: the window lets go, nothing is added
        assert!(a.run("mgr.load"));
        seen.recv_timeout(Duration::from_secs(5)).expect("the second job reports");
        with(|s| s.library.as_mut().expect("open").load_cancel = true);
        library_drawn(&mut a, &ctx, &mut th);
        go.send(()).unwrap();
        assert!(with(|s| s.load_job.is_none()), "Cancel ends the job at once");
        library_drawn(&mut a, &ctx, &mut th);
        assert!(with(|s| s.library.as_ref().is_some_and(|l| l.import.is_none())), "no preview after Cancel");
        let st = a.ed.status.clone().unwrap_or_default();
        assert!(st.contains("three.fam") && !st.contains("ux_library."), "{st}");
        assert_eq!(mine(), before, "My library is unchanged");
        crate::complib::hook_file_steps(None);
        crate::file_pick::clear_script();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_load_family_command_asks_for_a_file_instead_of_opening_the_library() {
        let mut a = crate::layout_contract::app_in(Lang::En);
        // the person closes the file dialog: nothing opens
        crate::file_pick::script_picks(vec![]);
        assert!(a.run("mgr.load"));
        assert!(with(|s| s.library.is_none() && s.load_job.is_none()), "the library window opened instead");
        crate::file_pick::script_picks(vec![std::path::PathBuf::from("missing.fam")]);
        assert!(a.run("mgr.load"));
        assert_eq!(with(|s| s.load_job.as_ref().map(|j| j.file())), Some("missing.fam".to_string()));
        crate::file_pick::clear_script();
        // the library command is the other one: it opens the window, never a dialog
        assert!(a.run("mgr.library"));
        assert!(with(|s| s.library.is_some()), "mgr.library opens the library");
    }

    #[test]
    fn place_takes_the_library_off_the_plan_until_it_is_opened_again() {
        let mut a = crate::layout_contract::app_in(Lang::En);
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        assert!(a.run("mgr.library"));
        assert!(library_drawn(&mut a, &ctx, &mut th));
        let es = crate::complib::gather(&a.ed.model, None).0;
        let pick = library_win::pick_of(&es[0], None).expect("a type");
        with(|s| {
            let l = s.library.as_mut().expect("open");
            l.pick = Some(es[0].fam.name.clone());
            l.place = Some(pick);
        });
        assert!(!library_drawn(&mut a, &ctx, &mut th), "the placing click must reach the plan");
        assert_eq!(a.ed.model_tool().map(|t| t.kind), Some(crate::tools::Kind::Component));
        let st = a.ed.status.clone().unwrap_or_default();
        assert!(st.contains(&a.sh.cat.t("ux_library.stepped_aside")) && !st.contains("ux_library."), "{st}");
        assert!(a.run("mgr.library"));
        assert!(library_drawn(&mut a, &ctx, &mut th), "the command brings it back");
        assert_eq!(with(|s| s.library.as_ref().and_then(|l| l.pick.clone())), Some(es[0].fam.name.clone()));
    }

    #[test]
    fn swap_model_closes_the_type_dialog_and_parameter_editor() {
        let mut e = Editor::new_in_memory().unwrap();
        seed_type_draft_for_test(&e, "Zz Type");
        let _ = seed_params_draft_for_test(&e);
        assert!(drafts_at(&e).0.is_some());
        // a swap that fails keeps the old project, so its dialogs stay too
        let bad = Model::open(":memory:").unwrap();
        bad.sql().execute_batch("DROP TABLE wall_type_layer;").unwrap();
        assert!(e.replace_model(bad).is_err());
        assert!(with(|s| s.type_dlg.is_some() && s.params.is_some()));
        let fresh = Editor::new_in_memory().unwrap().model;
        e.replace_model(fresh).unwrap();
        assert!(with(|s| s.type_dlg.is_none() && s.params.is_none() && s.drafts_memo.is_none()));
        assert_eq!(drafts_at(&e), (None, None));
        assert_eq!(crate::project_ui::drafts::count(&e), 0, "no stale draft after the swap");
    }

    #[test]
    fn drafts_cache_follows_model_revision_and_draft_edits() {
        let mut e = Editor::new_in_memory().unwrap();
        let u = e.tool.units;
        let stored = TypeDraft::first(&e.model, Fam::Wall, u).stored_name().to_string();
        seed_type_draft_for_test(&e, &stored);
        let queries = || DRAFT_QUERIES.with(|q| q.get());
        assert_eq!(drafts_at(&e), (None, None));
        let n = queries();
        for _ in 0..5 {
            assert_eq!(drafts_at(&e), (None, None));
        }
        assert_eq!(queries(), n, "unchanged frames do not read the model");
        // an edit in the dialog is a new generation
        with(|s| s.type_dlg.as_mut().unwrap().name = "Zz Edited".into());
        assert_eq!(drafts_at(&e).0.as_deref(), Some(stored.as_str()));
        assert_eq!(queries(), n + 1);
        with(|s| s.type_dlg.as_mut().unwrap().name = stored.clone());
        assert_eq!(drafts_at(&e), (None, None));
        // a model change is a new revision: the stored type is renamed under the clean dialog
        let mut other = TypeDraft::first(&e.model, Fam::Wall, u);
        other.name = "Zz Renamed".into();
        let rev = e.revision;
        assert!(type_dialog::apply(&mut e, &mut other, false));
        assert_ne!(e.revision, rev);
        let q = queries();
        assert_eq!(drafts_at(&e).0.as_deref(), Some(stored.as_str()));
        assert_eq!(queries(), q + 1, "the new revision is read once");
        assert_eq!(crate::project_ui::drafts::count(&e), 1, "count asks the same cache");
        assert_eq!(queries(), q + 1);
        discard_drafts();
        assert_eq!(crate::project_ui::drafts::count(&e), 0);
    }

    /// Renames the stored wall type under a clean dialog: the dialog then holds a draft.
    fn rename_stored(e: &mut Editor) {
        let mut other = TypeDraft::first(&e.model, Fam::Wall, e.tool.units);
        other.name = "Zz Renamed".into();
        assert!(type_dialog::apply(e, &mut other, false));
    }

    #[test]
    fn drafts_cache_reads_anew_when_an_older_revision_is_put_back() {
        let mut e = Editor::new_in_memory().unwrap();
        let stored = TypeDraft::first(&e.model, Fam::Wall, e.tool.units).stored_name().to_string();
        seed_type_draft_for_test(&e, &stored);
        let rev = e.revision;
        assert_eq!(drafts_at(&e), (None, None));
        rename_stored(&mut e);
        // a level walk puts the saved revision back: the model is not what was cached under it
        e.restore_revision(rev);
        assert_eq!(e.revision, rev);
        assert_eq!(drafts_at(&e).0.as_deref(), Some(stored.as_str()), "changed draft -> dirty");
        assert_eq!(crate::project_ui::drafts::count(&e), 1);
        discard_drafts();
    }

    #[test]
    fn drafts_cache_follows_undo_back_to_an_older_revision() {
        let mut e = Editor::new_in_memory().unwrap();
        let stored = TypeDraft::first(&e.model, Fam::Wall, e.tool.units).stored_name().to_string();
        seed_type_draft_for_test(&e, &stored);
        let rev = e.revision;
        rename_stored(&mut e);
        assert_eq!(drafts_at(&e).0.as_deref(), Some(stored.as_str()));
        let renamed = e.revision;
        e.undo();
        assert_eq!(drafts_at(&e), (None, None), "undo brings the stored type back");
        // the walk restoring the rename's revision must not bring its answer back either
        e.restore_revision(renamed);
        assert_eq!(drafts_at(&e), (None, None));
        e.restore_revision(rev);
        assert_eq!(drafts_at(&e), (None, None));
        discard_drafts();
    }

    #[test]
    fn drafts_cache_after_swap_model_never_answers_for_the_old_model() {
        let mut e = Editor::new_in_memory().unwrap();
        let stored = TypeDraft::first(&e.model, Fam::Wall, e.tool.units).stored_name().to_string();
        let rev = e.revision;
        seed_type_draft_for_test(&e, "Zz Type");
        assert_eq!(drafts_at(&e).0.as_deref(), Some(stored.as_str()));
        e.replace_model(Editor::new_in_memory().unwrap().model).unwrap();
        e.restore_revision(rev);
        assert_eq!(drafts_at(&e), (None, None), "the swap closed the dialog");
        assert_eq!(crate::project_ui::drafts::count(&e), 0);
    }

    #[test]
    fn with_nothing_selected_the_person_says_which_family_by_a_click() {
        use egui::{Event, Modifiers, PointerButton};
        let mut e = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let names: Vec<String> = ddc_model::library().unwrap().into_iter().take(2).map(|f| f.name).collect();
        for n in &names {
            assert!(load_family(&mut e, n, &c));
        }
        with(|s| (s.params, s.params_pick) = (None, None));
        start_params(&e);
        assert!(with(|s| s.params.is_none() && s.params_pick.is_some()), "nothing is guessed");
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let mut frame = |events: Vec<Event>| {
            let id = egui::Id::new("params_pick");
            crate::layout_contract::pass_on(&ctx, &mut th, id, (1000.0, 800.0), events, &mut |ctx: &egui::Context| {
                if let Some(n) = with(|s| s.params_pick.take()) {
                    params_picker(ctx, &e, false, n);
                }
            })
        };
        for _ in 0..4 {
            frame(vec![]);
        }
        let p = frame(vec![]);
        let found = p.controls.iter().find(|x| x.label == names[1] && !x.clipped_out);
        let pos = found.unwrap_or_else(|| panic!("no {:?}: {:?}", names[1], p.text)).rect.center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(vec![Event::PointerMoved(pos)]);
        frame(vec![btn(true)]);
        frame(vec![btn(false)]);
        assert_eq!(with(|s| s.params.take()).map(|d| d.family), Some(names[1].clone()));
        assert!(with(|s| s.params_pick.is_none()));
    }

    #[test]
    fn a_typed_size_is_drawn_before_apply_and_gone_after_discard() {
        use egui::{Event, Modifiers, PointerButton};
        let mut e = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let f = ddc_model::library().unwrap().into_iter().next().unwrap();
        assert!(load_family(&mut e, &f.name, &c));
        let fid = e.model.family_id(&f.name).unwrap().unwrap();
        let (t, type_name) = {
            let t = &e.model.comp_types(fid).unwrap()[0];
            (t.0, t.1.clone())
        };
        for i in 0..3 {
            e.model.add_component(&ddc_model::CompSpec::at(e.level, t, i as f64 * 3.0, 0.0)).unwrap();
        }
        let mut d = Draft::from_family(&stored_family(&e.model, fid).unwrap());
        let cell = d
            .rows
            .iter()
            .position(|r| !r.instance && r.formula.trim().is_empty() && r.kind == ddc_geom::component::Kind::Length)
            .expect("a type length");
        d.types.iter_mut().find(|x| x.0 == type_name).unwrap().1[cell] = "1234".into();
        let step = e.top_entry();
        with(|s| s.params = Some(d));
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let mut frame = |e: &mut Editor, events: Vec<Event>| {
            let theme = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let id = egui::Id::new("param_editor");
            crate::layout_contract::pass_on(&ctx, &mut th, id, (1000.0, 800.0), events, &mut |ctx: &egui::Context| {
                if let Some(d) = with(|s| s.params.take()) {
                    params_window(ctx, e, &theme, &c, Units::Metric, d);
                }
            })
        };
        let mut click = |e: &mut Editor, label: &str| {
            for _ in 0..4 {
                frame(e, vec![]);
            }
            let p = frame(e, vec![]);
            let found = p.controls.iter().find(|x| x.label == label && !x.clipped_out);
            let pos = found.unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text)).rect.center();
            let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            frame(e, vec![Event::PointerMoved(pos)]);
            frame(e, vec![btn(true)]);
            frame(e, vec![btn(false)]);
        };
        click(&mut e, "Cancel");
        assert_eq!(crate::interact::Interaction::preview(&e).0.len(), 3, "one outline per element");
        assert_eq!(e.top_entry(), step, "nothing is written");
        click(&mut e, "Discard");
        assert!(crate::interact::Interaction::preview(&e).0.is_empty());
        assert_eq!(e.top_entry(), step);
    }

    #[test]
    fn keep_in_my_library_is_offered_for_a_saved_family_by_a_button() {
        use egui::{Event, Modifiers, PointerButton};
        let mut e = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let f = ddc_model::library().unwrap().into_iter().next().unwrap();
        assert!(load_family(&mut e, &f.name, &c));
        let fid = e.model.family_id(&f.name).unwrap().unwrap();
        let mut d = Draft::from_family(&stored_family(&e.model, fid).unwrap());
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let mut out = None;
        let mut dirty = false;
        let mut frame = |d: &mut Draft, out: &mut Option<param_editor::Outcome>, dirty: bool, events: Vec<Event>| {
            let theme = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let st = param_editor::Status { in_project: true, dirty, elements: Some(0), families: vec![] };
            let id = egui::Id::new("param_editor");
            crate::layout_contract::pass_on(&ctx, &mut th, id, (1000.0, 800.0), events, &mut |ctx: &egui::Context| {
                if let Some(o) = param_editor::window(ctx, &theme, Units::Metric, d, &st) {
                    *out = Some(o);
                }
            })
        };
        for _ in 0..4 {
            frame(&mut d, &mut out, dirty, vec![]);
        }
        let p = frame(&mut d, &mut out, dirty, vec![]);
        let found = p.controls.iter().find(|x| x.label == "Keep in my library" && !x.clipped_out);
        let pos = found.unwrap_or_else(|| panic!("not offered: {:?}", p.text)).rect.center();
        let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(&mut d, &mut out, dirty, vec![Event::PointerMoved(pos)]);
        frame(&mut d, &mut out, dirty, vec![btn(true)]);
        frame(&mut d, &mut out, dirty, vec![btn(false)]);
        assert!(matches!(out, Some(param_editor::Outcome::Keep)));
        dirty = true;
        frame(&mut d, &mut out, dirty, vec![]);
        let p = frame(&mut d, &mut out, dirty, vec![]);
        assert!(!p.controls.iter().any(|x| x.label == "Keep in my library"), "not over unsaved values");
    }

    #[test]
    fn the_parameter_window_counts_asks_and_applies_by_its_buttons() {
        use egui::{Event, Modifiers, PointerButton};
        let mut e = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let f = ddc_model::library().unwrap().into_iter().next().unwrap();
        assert!(load_family(&mut e, &f.name, &c));
        let fid = e.model.family_id(&f.name).unwrap().unwrap();
        let t = e.model.comp_types(fid).unwrap()[0].0;
        for i in 0..3 {
            e.model.add_component(&ddc_model::CompSpec::at(e.level, t, i as f64 * 3.0, 0.0)).unwrap();
        }
        let mut d = Draft::from_family(&stored_family(&e.model, fid).unwrap());
        assert!(!params_status(&e.model, &d, &c).dirty);
        d.types.push(("Zz T".into(), vec![String::new(); d.rows.len()]));
        let st = params_status(&e.model, &d, &c);
        assert_eq!((st.dirty, st.elements), (true, Some(0)), "a new type has no elements");

        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let mut out = None;
        let mut frame = |d: &mut Draft, out: &mut Option<param_editor::Outcome>, events: Vec<Event>| {
            let theme = ddc_ui::Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let st = param_editor::Status { in_project: true, dirty: true, elements: Some(3), families: vec![] };
            let id = egui::Id::new("param_hand");
            crate::layout_contract::pass_on(&ctx, &mut th, id, (1000.0, 800.0), events, &mut |ctx: &egui::Context| {
                if let Some(o) = param_editor::window(ctx, &theme, crate::units::Units::Metric, d, &st) {
                    *out = Some(o);
                }
            })
        };
        let mut click = |d: &mut Draft, out: &mut Option<param_editor::Outcome>, label: &str| {
            for _ in 0..4 {
                frame(d, out, vec![]);
            }
            let p = frame(d, out, vec![]);
            let found = p.controls.iter().find(|c| c.label == label && !c.clipped_out);
            let pos = found.unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text)).rect.center();
            let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            frame(d, out, vec![Event::PointerMoved(pos)]);
            frame(d, out, vec![btn(true)]);
            frame(d, out, vec![btn(false)]);
        };
        click(&mut d, &mut out, "Cancel");
        assert!(out.is_none() && d.asking, "changes are not dropped without asking");
        click(&mut d, &mut out, "Keep editing");
        assert!(!d.asking);
        click(&mut d, &mut out, "Apply (elements: 3)");
        assert!(matches!(out, Some(param_editor::Outcome::Ok)));
    }

    #[test]
    fn project_question_sees_saves_and_discards_the_parameter_editor() {
        let mut e = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let f = ddc_model::library().unwrap().into_iter().next().unwrap();
        assert!(e.model.family_id(&f.name).unwrap().is_none());
        let edited = |f: &ddc_geom::component::Family| {
            let mut d = Draft::from_family(f);
            d.types.push(("Zz T".into(), vec![String::new(); d.rows.len()]));
            d
        };
        with(|s| s.params = Some(Draft::from_family(&f)));
        assert_eq!(drafts(&e.model), (None, None), "an unedited editor is no draft");
        // a library family is not in the project: OK refuses, so Save all does too
        with(|s| s.params = Some(edited(&f)));
        assert_eq!(drafts(&e.model).1.as_deref(), Some(f.name.as_str()));
        assert!(!save_drafts(&mut e, &c));
        assert!(with(|s| s.params.is_some()), "the editor stays open with its edits");
        discard_drafts();
        assert_eq!(drafts(&e.model), (None, None));
        assert!(load_family(&mut e, &f.name, &c));
        let fid = e.model.family_id(&f.name).unwrap().unwrap();
        let stored = e.model.family(fid).unwrap();
        with(|s| s.params = Some(edited(&stored)));
        assert!(drafts(&e.model).1.is_some());
        let n = e.model.comp_types(fid).unwrap().len();
        assert!(save_drafts(&mut e, &c));
        assert_eq!(e.model.comp_types(fid).unwrap().len(), n + 1);
        assert!(with(|s| s.params.is_none()), "OK closes the editor");
        assert_eq!(drafts(&e.model), (None, None));
    }

    #[test]
    fn load_and_save_params_are_single_undo_steps() {
        let mut e = crate::editor::Editor::new_in_memory().unwrap();
        let f = ddc_model::library().unwrap().into_iter().next().unwrap();
        let c = Catalog::new(Lang::Ru);
        let before = e.model.families().unwrap().len();
        assert!(load_family(&mut e, &f.name, &c));
        assert_eq!(e.model.families().unwrap().len(), before + 1);
        e.undo();
        assert_eq!(e.model.families().unwrap().len(), before);
        e.redo();
        let fid = e.model.family_id(&f.name).unwrap().unwrap();
        let mut d = Draft::from_family(&f);
        d.types
            .push(("New".into(), vec![String::new(); d.rows.len()]));
        let n = e.model.comp_types(fid).unwrap().len();
        assert!(save_params(&mut e, &d, &c));
        assert_eq!(e.model.comp_types(fid).unwrap().len(), n + 1);
        e.undo();
        assert_eq!(e.model.comp_types(fid).unwrap().len(), n);
        e.redo();
        assert_eq!(e.model.comp_types(fid).unwrap().len(), n + 1);
        let mut d2 = Draft::from_family(&f);
        d2.family = "no such family".into();
        assert!(!save_params(&mut e, &d2, &c));
    }

    #[test]
    fn saving_a_family_says_how_many_elements_changed_on_every_level() {
        let def = "family Board\ncategory furniture\nparam Width length type 800mm\n\
            ref Left x = 0\nref Right x = Width\n\
            extrude Plate rect(Left, 0, Right, 20mm) z(0, 20mm)\ntype \"T1\" Width=800mm\ntype \"T2\" Width=900mm\n";
        let mut e = crate::editor::Editor::new_in_memory().unwrap();
        let fid = e.model.load_family(def).unwrap();
        let t1 = e.model.comp_type_id(fid, "T1").unwrap().unwrap();
        let below = e.level;
        let above = e.model.add_level("Above", 3.0).unwrap();
        for level in [below, above] {
            e.model.add_component(&ddc_model::CompSpec::at(level, t1, 0.0, 0.0)).unwrap();
        }
        let c = Catalog::new(Lang::En);
        let mut d = Draft::from_family(&stored_family(&e.model, fid).unwrap());
        let width = d.rows.iter().position(|r| r.name == "Width").unwrap();
        let cell = &mut d.types.iter_mut().find(|t| t.0 == "T1").unwrap().1[width];
        *cell = "1000mm".into();
        assert!(save_params(&mut e, &d, &c));
        let said = e.status.clone().unwrap_or_default();
        assert!(said.ends_with(&c.tf("fam_params.changed", &[("n", "2")])), "{said}");
    }

    fn leaf(l: &str) -> Node {
        node(l, "", Act::None, vec![])
    }

    #[test]
    fn a_huge_tree_draws_only_what_shows() {
        let nodes: Vec<Node> = (0..200_000).map(|i| leaf(&format!("R{i}"))).collect();
        let mut rows = vec![];
        flatten(nodes, 0, 0, &mut rows);
        let shown = visible(&rows, &HashSet::new(), false);
        assert_eq!(shown.len(), 200_000);
        let w = row_window(0.0, (240_000.0, 240_600.0), shown.len());
        assert_eq!(w, 10_000..10_025);
        assert_eq!(
            row_window(0.0, (-100.0, 48.0), 10),
            0..2,
            "the part above is cut"
        );
        assert_eq!(row_window(0.0, (500.0, 900.0), 10), 10..10, "scrolled past");
    }

    #[test]
    fn closed_branches_hide_their_subtree() {
        let t = vec![
            node(
                "a",
                "",
                Act::None,
                vec![node("b", "", Act::None, vec![leaf("c")]), leaf("d")],
            ),
            leaf("e"),
        ];
        let mut rows = vec![];
        flatten(t, 0, 0, &mut rows);
        assert_eq!(
            rows.iter().map(|r| r.span).collect::<Vec<_>>(),
            [4, 2, 1, 1, 1]
        );
        assert_eq!(visible(&rows, &HashSet::new(), false), [0, 4]);
        assert_eq!(visible(&rows, &HashSet::new(), true), [0, 1, 2, 3, 4]);
        let open: HashSet<u64> = [rows[0].key].into_iter().collect();
        assert_eq!(visible(&rows, &open, false), [0, 1, 3, 4]);
    }

    fn search_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        ctx
    }

    /// Left x of the painted line that reads `text`, nested shapes included.
    fn text_left(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<f32> {
        fn find(s: &egui::Shape, text: &str) -> Option<f32> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos.x + t.galley.rect.min.x)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| find(&c.shape, text))
    }

    /// Right x of the painted line that reads `text`: (galley end, end as seen through its clip).
    fn text_right(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<(f32, f32)> {
        fn find(s: &egui::Shape, text: &str) -> Option<f32> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos.x + t.galley.rect.max.x)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        shapes
            .iter()
            .find_map(|c| find(&c.shape, text).map(|r| (r, r.min(c.clip_rect.right()))))
    }

    /// One pass: the search field above one tree-row slot. Returns (field rect, row rect, left x
    /// of the shown text or hint, clear glyph rect, right x of that text as in `text_right`).
    /// The edit's widget rect is the whole frame (06b2512ad), so the text is read from what is
    /// painted.
    #[allow(clippy::type_complexity)]
    fn search_pass(
        ctx: &egui::Context,
        c: &Catalog,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, egui::Rect, Option<f32>, Option<egui::Rect>, Option<(f32, f32)>) {
        let mut got = None;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            events,
            ..Default::default()
        };
        let out = ctx.run(input, |cx| {
            egui::CentralPanel::default().show(cx, |ui| {
                let out = search(ui, c);
                let (row, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), ROW_H),
                    egui::Sense::hover(),
                );
                let clear = ui.ctx().read_response(search_id().with("clear")).map(|r| r.rect);
                got = Some((out.rect, row, clear));
            });
        });
        let (field, row, clear) = got.expect("drawn");
        let q = with(|s| s.query.clone());
        let shown = if q.is_empty() { c.t("browser.search_hint") } else { q };
        (field, row, text_left(&out.shapes, &shown), clear, text_right(&out.shapes, &shown))
    }

    /// One frame of the browser tree; where the row that reads `text` was drawn.
    fn tree_pass(
        ctx: &egui::Context,
        th: &ddc_ui::theme::Theme,
        ed: &mut Editor,
        events: Vec<egui::Event>,
        text: &str,
    ) -> Option<egui::Pos2> {
        fn find(s: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.rect.center().to_vec2()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        let c = ddc_ui::i18n::Catalog::new(ddc_ui::i18n::Lang::En);
        let mut icons = ddc_ui::icons::IconCache::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 2000.0))),
            events,
            ..Default::default()
        };
        let out = ctx.run(input, |cx| {
            egui::CentralPanel::default().show(cx, |ui| {
                lane_c(ui, th, &mut icons, &c, ed);
            });
        });
        out.shapes.iter().find_map(|s| find(&s.shape, text))
    }

    #[test]
    fn a_click_on_the_type_row_of_the_tree_marks_its_elements() {
        let (ctx, th) = crate::layout_contract::driven_ctx();
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let name: String = ed
            .model
            .sql()
            .query_row("SELECT t.name FROM wall_type t JOIN wall w ON w.wtype=t.id", [], |r| r.get(0))
            .unwrap();
        crate::shell::highlight::clear();
        // the search opens every branch the row sits in
        with(|s| s.query = name.clone());
        let mut at = None;
        for _ in 0..3 {
            at = tree_pass(&ctx, &th, &mut ed, vec![], &name);
        }
        let at = at.expect("the type row is drawn");
        let btn = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [vec![egui::Event::PointerMoved(at)], vec![btn(true)], vec![btn(false)], vec![]] {
            tree_pass(&ctx, &th, &mut ed, events, &name);
        }
        assert!(crate::shell::highlight::active(), "the click on the name marks the walls");
        assert!(ed.selection.is_empty(), "a highlight is not a selection");
        crate::shell::highlight::clear();
        with(|s| s.query.clear());
    }

    #[test]
    fn a_double_click_on_a_family_type_opens_its_sizes_first() {
        let def = "family Shelfboard\ncategory furniture\nparam Width length type 800mm\n\
            ref Left x = 0mm\nref Right x = Width\n\
            extrude Plate rect(Left, 0, Right, 20mm) z(0, 20mm)\ntype \"Narrowone\" Width=800mm\ntype \"Widestone\" Width=900mm\n";
        let (ctx, th) = crate::layout_contract::driven_ctx();
        let mut ed = Editor::new_in_memory().unwrap();
        ed.model.load_family(def).unwrap();
        ed.revision += 1;
        with(|s| {
            s.query = "widest".into();
            s.params = None;
        });
        let mut at = None;
        for _ in 0..3 {
            at = tree_pass(&ctx, &th, &mut ed, vec![], "Widestone");
        }
        let pos = at.expect("the type row is drawn");
        let btn = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [vec![egui::Event::PointerMoved(pos)], vec![btn(true)], vec![btn(false)], vec![btn(true)], vec![btn(false)]] {
            tree_pass(&ctx, &th, &mut ed, events, "Widestone");
        }
        let d = with(|s| s.params.take()).expect("the window opens");
        assert_eq!((d.mark.as_deref(), d.tab), (Some("Widestone"), 1));
        crate::shell::highlight::clear();
        with(|s| s.query.clear());
    }

    fn esc() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn search_field_sits_on_the_row_slots_in_both_languages() {
        for lang in [Lang::En, Lang::Ru] {
            let c = Catalog::new(lang);
            assert!(!c.t("browser.search_hint").is_empty());
            let ctx = search_ctx();
            let mut last = None;
            for _ in 0..3 {
                last = Some(search_pass(&ctx, &c, vec![]));
            }
            let (field, row, text, _, _) = last.unwrap();
            assert_eq!(field.left(), row.left(), "{lang:?}: left edge on the row edge");
            assert_eq!(field.right(), row.right(), "{lang:?}: right edge on the row edge");
            // the typed text starts where row labels start
            let x = text.expect("hint painted");
            assert!((x - (row.left() + TEXT_X)).abs() < 0.6, "{lang:?}: {x}");
            with(|s| s.query = "wall".into());
            for _ in 0..3 {
                last = Some(search_pass(&ctx, &c, vec![]));
            }
            let (_, row, text, _, _) = last.unwrap();
            let x = text.expect("text painted");
            assert!((x - (row.left() + TEXT_X)).abs() < 0.6, "{lang:?} typed: {x}");
            with(|s| s.query.clear());
        }
    }

    /// The clear glyph shows on hover or focus (06b2512ad); the test focuses the field.
    #[test]
    fn clear_glyph_shows_only_with_text() {
        let c = Catalog::new(Lang::En);
        let ctx = search_ctx();
        ctx.memory_mut(|m| m.request_focus(search_id()));
        let mut empty = None;
        for _ in 0..3 {
            empty = Some(search_pass(&ctx, &c, vec![]));
        }
        assert!(empty.unwrap().3.is_none(), "no glyph on an empty field");
        with(|s| s.query = "wall".into());
        let mut full = None;
        for _ in 0..3 {
            full = Some(search_pass(&ctx, &c, vec![]));
        }
        let (field, _, _, glyph, _) = full.unwrap();
        let g = glyph.expect("room for the clear glyph");
        let side = ddc_ui::theme::of(&ctx).d().control_sm + ddc_ui::theme::space::XS;
        let at_end = g.right() <= field.right() + 0.5 && g.left() >= field.right() - side - 0.5;
        assert!(at_end, "glyph {g:?} at the field's end {field:?}");
        // a query longer than the field: the text area gives up `side`, so what is painted of
        // the text ends left of the glyph (1 px: the edit's clip is grown by 1 for the cursor)
        with(|s| s.query = "wall ".repeat(40));
        let mut long = None;
        for _ in 0..3 {
            long = Some(search_pass(&ctx, &c, vec![]));
        }
        let (_, _, _, glyph, right) = long.unwrap();
        let g = glyph.expect("glyph with a long query");
        let (end, seen) = right.expect("long text painted");
        assert!(end > g.left(), "the query {end} reaches past the glyph {g:?}");
        assert!(seen <= g.left() + 1.5, "text seen up to {seen}, glyph from {}", g.left());
        with(|s| s.query.clear());
        let mut back = None;
        for _ in 0..3 {
            back = Some(search_pass(&ctx, &c, vec![]));
        }
        assert!(back.unwrap().3.is_none(), "glyph gone again");
    }

    #[test]
    fn escape_clears_the_search_and_keeps_focus() {
        for lang in [Lang::En, Lang::Ru] {
            let c = Catalog::new(lang);
            let ctx = search_ctx();
            with(|s| s.query = "wall".into());
            ctx.memory_mut(|m| m.request_focus(search_id()));
            for _ in 0..3 {
                search_pass(&ctx, &c, vec![]);
            }
            assert!(ctx.memory(|m| m.has_focus(search_id())), "{lang:?}: focused");
            search_pass(&ctx, &c, vec![esc()]);
            assert!(with(|s| s.query.is_empty()), "{lang:?}: Esc clears");
            assert!(ctx.memory(|m| m.has_focus(search_id())), "{lang:?}: focus kept");
        }
    }

    #[test]
    fn search_has_no_raw_text_edit() {
        let src = include_str!("browser.rs");
        let from = src.find("pub fn search(").expect("search fn");
        let body = &src[from..src[from..].find("\n}\n").map_or(src.len(), |e| from + e)];
        assert!(!body.contains(concat!("egui::Text", "Edit")));
        assert!(body.contains("TextField::new"));
    }

    #[test]
    fn no_hit_way_out_clears_the_search() {
        with(|s| s.query = "zzz".into());
        clear_search();
        assert!(with(|s| s.query.is_empty()));
    }

    #[test]
    fn search_is_case_insensitive_in_any_script_and_matches_group_titles() {
        let t = vec![node("Türen", "", Act::None, vec![leaf("Дверь ЕЛЬ"), leaf("Ｗall")])];
        assert_eq!(filter(&t, "TÜREN").len(), 1);
        assert_eq!(filter(&t, "дверь ель")[0].kids.len(), 1);
        let ed = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let title = c.t("browser.group.systems");
        let all = build_groups(&ed, &c, "");
        let hit = build_groups(&ed, &c, &title.to_uppercase());
        let i = all.iter().position(|g| g.title == title).unwrap();
        assert_eq!(hit[i].rows.len(), all[i].rows.len());
        assert!(hit.iter().enumerate().all(|(k, g)| k == i || g.rows.is_empty() || g.title.to_lowercase().contains(&title.to_lowercase())));
    }

    #[test]
    fn families_section_offers_the_type_import() {
        let c = Catalog::new(Lang::En);
        assert!(!c.t("browser.import_types").is_empty());
        assert_ne!(c.t("browser.import_types"), "browser.import_types");
        super::super::type_library::with(|o| *o = None);
        super::super::type_library::open_import();
        assert!(super::super::type_library::with(|o| o.as_ref().is_some_and(|l| l.pick_import)));
        super::super::type_library::with(|o| *o = None);
    }

    #[test]
    fn filter_keeps_matching_branches() {
        let t = vec![
            node(
                crate::app2_fx::fx("br_walls"),
                "",
                Act::None,
                vec![leaf("Masonry 200"), leaf("Exterior 380")],
            ),
            node(
                crate::app2_fx::fx("br_furniture"),
                "",
                Act::None,
                vec![node("Table", "", Act::None, vec![leaf("1600x800")])],
            ),
        ];
        let f = filter(&t, "1600");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].kids[0].kids[0].label, "1600x800");
        let f = filter(&t, &crate::app2_fx::fx("br_walls_query"));
        assert_eq!(f[0].kids.len(), 2, "group match keeps its subtree");
        assert_eq!(filter(&t, "").len(), 2);
        assert!(filter(&t, "no such node").is_empty());
    }

    #[test]
    fn several_words_are_found_along_a_branch_in_any_order() {
        let t = vec![
            node("Walls", "", Act::None, vec![leaf("Masonry 200"), leaf("Exterior 380")]),
            node("Floors", "", Act::None, vec![leaf("Slab 200")]),
        ];
        for q in ["walls 200", "200 WALLS", "  200   walls "] {
            let f = filter(&t, q);
            assert_eq!(f.len(), 1, "{q}");
            assert_eq!(f[0].kids.iter().map(|k| k.label.as_str()).collect::<Vec<_>>(), ["Masonry 200"], "{q}");
        }
        assert!(filter(&t, "walls slab").is_empty());
        assert_eq!(filter(&t, "200").len(), 2);
    }

    /// One frame of the browser groups; the middle of every painted text.
    fn tree_texts(ctx: &egui::Context, c: &Catalog, ed: &mut Editor, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        let mut th = Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact);
        let mut icons = ddc_ui::icons::IconCache::default();
        // the keys held during a click, as the window reports them
        let held = events.iter().find_map(|e| match e {
            egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
            _ => None,
        });
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1600.0))),
            modifiers: held.unwrap_or_default(),
            events,
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            let _ = th.apply(ctx);
            egui::CentralPanel::default().show(ctx, |ui| {
                shelves(ui, &th, &mut icons, c, ed);
                lane_c(ui, &th, &mut icons, c, ed);
            });
        });
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_click_on_a_room_row_selects_the_room() {
        let mut ed = Editor::new_in_memory().unwrap();
        let l = ed.level;
        for p in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)].windows(2).map(|w| (w[0], w[1])).chain([((0.0, 4.0), (0.0, 0.0))]) {
            let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
            ed.model
                .add_wall(&ddc_model::WallSpec { a: p.0, b: p.1, level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                .unwrap();
        }
        let room = ed
            .model
            .add_room(&ddc_model::RoomSpec { level: l, name: "Kitchen".into(), number: "7".into(), point: (2.0, 2.0), height: 2.7 })
            .unwrap();
        // a ramp fills the other section with the same icon
        ed.model.add_ramp(&ddc_model::RampSpec::new(l, None, vec![(10.0, 0.0), (20.0, 0.0)])).ok();
        ed.reload().unwrap();
        with(|s| *s = LaneC::default());
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let c = Catalog::new(Lang::En);
        let mut seen = vec![];
        for _ in 0..3 {
            seen = tree_texts(&ctx, &c, &mut ed, vec![]);
        }
        let at = seen.iter().find(|t| t.0 == "7 Kitchen").unwrap_or_else(|| panic!("{seen:?}")).1;
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        tree_texts(&ctx, &c, &mut ed, vec![egui::Event::PointerMoved(at)]);
        tree_texts(&ctx, &c, &mut ed, vec![press(true)]);
        tree_texts(&ctx, &c, &mut ed, vec![press(false)]);
        assert_eq!(ed.selection, vec![Sel::Room(room)]);
        with(|s| *s = LaneC::default());
    }

    /// Frames of the tree with the pointer at `at`: a full click there.
    fn click_at(ctx: &egui::Context, c: &Catalog, ed: &mut Editor, at: egui::Pos2, modifiers: egui::Modifiers) {
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
        tree_texts(ctx, c, ed, vec![egui::Event::PointerMoved(at)]);
        tree_texts(ctx, c, ed, vec![]);
        tree_texts(ctx, c, ed, vec![press(true)]);
        tree_texts(ctx, c, ed, vec![press(false)]);
    }

    /// The tree found by `query`, its rows open; the middle of the first text `is` accepts.
    fn row_at(ctx: &egui::Context, c: &Catalog, ed: &mut Editor, query: &str, is: impl Fn(&str) -> bool) -> egui::Pos2 {
        with(|s| *s = LaneC { query: query.into(), ..LaneC::default() });
        let mut seen = vec![];
        for _ in 0..3 {
            seen = tree_texts(ctx, c, ed, vec![]);
        }
        seen.iter().find(|t| is(&t.0)).unwrap_or_else(|| panic!("{seen:?}")).1
    }

    #[test]
    fn typed_words_in_any_order_leave_the_row_that_is_then_clicked() {
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let mut ids = vec![];
        for (number, name) in [("7", "Kitchen"), ("8", "Hall")] {
            let spec = ddc_model::RoomSpec { level: ed.level, name: name.into(), number: number.into(), point: (1.0, 1.0), height: 2.7 };
            ids.push(ed.model.add_room(&spec).unwrap());
        }
        ed.reload().unwrap();
        with(|s| *s = LaneC::default());
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        search_pass(&ctx, &c, vec![]);
        let pos = search_pass(&ctx, &c, vec![]).0.center();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        search_pass(&ctx, &c, vec![egui::Event::PointerMoved(pos)]);
        search_pass(&ctx, &c, vec![press(true)]);
        search_pass(&ctx, &c, vec![press(false)]);
        search_pass(&ctx, &c, vec![egui::Event::Text("kitchen 7".into())]);
        let typed = with(|s| s.query.clone());
        assert_eq!(typed, "kitchen 7");
        let at = row_at(&ctx, &c, &mut ed, &typed, |t| t == "7 Kitchen");
        let rest = tree_texts(&ctx, &c, &mut ed, vec![]);
        assert!(!rest.iter().any(|t| t.0 == "8 Hall"), "{rest:?}");
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert_eq!(ed.selection, vec![Sel::Room(ids[0])], "clicked {at:?}, before it {rest:?}, rooms {}", ed.rooms.len());
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_click_on_a_room_or_a_ramp_of_another_level_goes_there() {
        use crate::editor::structx::sel;
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let (a, b) = (ed.level, ed.model.add_level("Upper", 3.0).unwrap());
        for (level, number) in [(a, "1"), (b, "101")] {
            let spec = ddc_model::RoomSpec { level, name: "Office".into(), number: number.into(), point: (1.0, 1.0), height: 2.7 };
            ed.model.add_room(&spec).unwrap();
        }
        // without an upper level the top offset is the height
        let spec = ddc_model::RampSpec { top_offset: 1.0, ..ddc_model::RampSpec::new(b, None, vec![(0.0, 0.0), (20.0, 0.0)]) };
        let ramp = ed.model.add_ramp(&spec).unwrap();
        ed.reload().unwrap();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let at = row_at(&ctx, &c, &mut ed, "office", |t| t == "101 Office");
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert!(matches!(ed.selection[..], [Sel::Room(_)]));
        assert_eq!(ed.level, b);
        ed.set_level(a);
        let name = format!("{} \u{b7} Upper", crate::tr("core_tools.browser.ramp", &[("id", ramp.to_string().as_str())]));
        let at = row_at(&ctx, &c, &mut ed, "upper", |t| t == name);
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert_eq!((ed.level, ed.selection.clone()), (b, vec![sel("ramp", ramp).unwrap()]));
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn duct_sizes_stand_in_the_units_of_the_project() {
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let s = ed.model.add_mep_system("S1", ddc_model::SystemKind::SupplyAir).unwrap();
        let round = ddc_model::MepSection::new(ddc_model::MepDomain::Duct, ddc_model::MepShape::Round { d: 0.4 });
        let line = vec![(0.0, 0.0, 3.0), (2.0, 0.0, 3.0)];
        ed.model.add_mep_run(&ddc_model::RunSpec::new(s, ed.level, round, line)).unwrap();
        ed.reload().unwrap();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        for u in [Units::Metric, Units::Imperial] {
            crate::units::set_active_units(u);
            let want = type_dialog::size_text("round", 0.4, 0.4, u);
            let at = row_at(&ctx, &c, &mut ed, "S1", |t| t.contains(&want));
            click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
            assert!(with(|s| s.nav.cursor.is_some()), "the row takes the click");
        }
        crate::units::set_active_units(Units::Metric);
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn the_buttons_of_a_type_row_place_it_and_open_its_parameters() {
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].clone();
        put_wall(&mut ed, wt.0);
        let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
        let spare = ed.model.add_wall_type("Spare", &[layer]).unwrap();
        ed.reload().unwrap();
        crate::shell::highlight::clear();
        with(|s| *s = LaneC { query: "Spare".into(), ..LaneC::default() });
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut seen = vec![];
        for _ in 0..3 {
            seen = tree_texts(&ctx, &c, &mut ed, vec![]);
        }
        assert!(seen.iter().any(|t| t.0 == c.t("browser.type_unused")), "the second line says it: {seen:?}");
        let y = seen.iter().find(|t| t.0 == "Spare").expect("the row").1.y;
        let head = seen.iter().find(|t| t.0 == c.t("browser.unused")).expect("types without elements have a heading");
        assert!(head.1.y < y);
        // the tree fills the panel: its right edge less the margin of 8 is the edge of the row
        let right = 360.0 - 8.0;
        click_at(&ctx, &c, &mut ed, egui::pos2(right - 14.0, y + 6.0), egui::Modifiers::NONE);
        assert_eq!(ed.wall_mode(), crate::wall_tool::Mode::Polyline, "the plus starts the wall tool");
        assert_eq!(ed.types[ed.current_type].id, spare);
        with(|s| *s = LaneC::default());
        ed.set_mode(crate::wall_tool::Mode::Select);
    }

    #[test]
    fn a_ctrl_click_on_a_second_type_puts_both_side_by_side() {
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
        put_wall(&mut ed, wt);
        let mut ids = vec![];
        for name in ["Pair one", "Pair two"] {
            let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
            ids.push(ed.model.add_wall_type(name, &[layer]).unwrap());
        }
        ed.reload().unwrap();
        with(|s| *s = LaneC { query: "Pair".into(), ..LaneC::default() });
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut seen = vec![];
        for _ in 0..3 {
            seen = tree_texts(&ctx, &c, &mut ed, vec![]);
        }
        let at = |name: &str| seen.iter().find(|t| t.0 == name).expect("the row").1;
        let (one, two) = (at("Pair one"), at("Pair two"));
        click_at(&ctx, &c, &mut ed, one, egui::Modifiers::NONE);
        click_at(&ctx, &c, &mut ed, two, egui::Modifiers::COMMAND);
        assert_eq!(replace_type::open_pair(), Some((Act::Type(Fam::Wall, ids[0]), Some(ids[1]))));
        replace_type::close();
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_quick_click_on_another_row_is_not_a_double_click() {
        use super::super::wall_type_editor;
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        // the types without elements are listed once an element stands
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
        put_wall(&mut ed, wt);
        for name in ["Pair one", "Pair two"] {
            let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
            ed.model.add_wall_type(name, &[layer]).unwrap();
        }
        ed.reload().unwrap();
        wall_type_editor::with(|o| *o = None);
        // a fresh window each time: a third quick click is a triple one, not a double one
        let mut clicks = |rows: [&str; 2]| {
            with(|s| *s = LaneC { query: "Pair".into(), ..LaneC::default() });
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let mut seen = vec![];
            for _ in 0..3 {
                seen = tree_texts(&ctx, &c, &mut ed, vec![]);
            }
            for name in rows {
                let at = seen.iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("{name} of {rows:?}: {seen:?}")).1;
                click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
            }
        };
        clicks(["Pair one", "Pair two"]);
        assert!(!wall_type_editor::is_open(), "another row is a plain click");
        clicks(["Pair one", "Pair one"]);
        assert!(wall_type_editor::is_open(), "a double click on one row opens the type");
        wall_type_editor::with(|o| *o = None);
        crate::shell::highlight::clear();
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_type_whose_elements_differ_says_how_many_versions_it_has() {
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let def = "family Board\ncategory furniture\nparam Width length type 800mm\nparam Lift length instance 0mm\n\
                   extrude Plate rect(0, 0, Width, 20mm) z(Lift, Lift + 20mm)\ntype A Width=800mm\n";
        let fid = ed.model.load_family(def).unwrap();
        let t = ed.model.comp_type_id(fid, "A").unwrap().unwrap();
        let mut spec = ddc_model::CompSpec::at(ed.level, t, 0.0, 0.0);
        ed.model.add_component(&spec).unwrap();
        spec.values = vec![("Lift".into(), ddc_geom::component::Value::Num(0.1))];
        ed.model.add_component(&spec).unwrap();
        ed.reload().unwrap();
        with(|s| *s = LaneC { query: "Board".into(), ..LaneC::default() });
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut seen = vec![];
        for _ in 0..3 {
            seen = tree_texts(&ctx, &c, &mut ed, vec![]);
        }
        with(|s| *s = LaneC::default());
        let want = c.tf("browser.n_versions", &[("n", "2")]);
        assert!(seen.iter().any(|x| x.0.contains(&want)), "{seen:?}");
    }

    /// A project with one placed `Board : A`.
    fn board_project() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        let def = "family Board\ncategory furniture\nparam Width length type 800mm\nextrude Plate rect(0, 0, Width, 20mm) z(0, 20mm)\ntype A Width=800mm\n";
        let fid = ed.model.load_family(def).unwrap();
        let t = ed.model.comp_type_id(fid, "A").unwrap().unwrap();
        ed.model.add_component(&ddc_model::CompSpec::at(ed.level, t, 0.0, 0.0)).unwrap();
        ed.reload().unwrap();
        ed
    }

    fn settled(ctx: &egui::Context, c: &Catalog, ed: &mut Editor) -> Vec<(String, egui::Pos2)> {
        for _ in 0..3 {
            tree_texts(ctx, c, ed, vec![]);
        }
        tree_texts(ctx, c, ed, vec![])
    }

    #[test]
    fn a_star_on_a_type_row_puts_its_family_at_the_top_of_the_tree() {
        let c = Catalog::new(Lang::En);
        let mut ed = board_project();
        let mut prefs = crate::prefs::Prefs::default();
        let none = egui::Modifiers::NONE;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let head = c.t("complib.fav").to_uppercase();
        let at = row_at(&ctx, &c, &mut ed, "Board", |t| t == "A");
        // the star ends the row: 8 of the panel, 2 of the row, half of its 20
        let star = 360.0 - 8.0 - 2.0 - 10.0;
        click_at(&ctx, &c, &mut ed, egui::pos2(star, at.y + 6.0), none);
        assert!(!crate::shell::highlight::active(), "the star is not a click on the row");
        take_shelves(&mut prefs);
        assert_eq!(prefs.fav_families, ["Board"]);
        with(|s| s.query.clear());
        let seen = settled(&ctx, &c, &mut ed);
        let y = |t: &str| seen.iter().find(|x| x.0 == t).unwrap_or_else(|| panic!("{t}: {seen:?}")).1.y;
        assert!(y(&head) < y("Board : A") && y("Board : A") < y(&c.t("browser.group.families").to_uppercase()));
        let row = y("Board : A") + 6.0;
        click_at(&ctx, &c, &mut ed, egui::pos2(star - 22.0, row), none);
        let tool = ed.model_tool_mut().expect("the plus starts the tool");
        assert_eq!(tool.types[tool.opts.ty], "Board : A");
        click_at(&ctx, &c, &mut ed, egui::pos2(star, row), none);
        take_shelves(&mut prefs);
        assert!(prefs.fav_families.is_empty());
        let seen = settled(&ctx, &c, &mut ed);
        assert!(!seen.iter().any(|t| t.0 == head), "an empty group hides");
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_folded_group_of_favourites_stays_folded_in_the_next_start() {
        let c = Catalog::new(Lang::En);
        let mut ed = board_project();
        let mut prefs = crate::prefs::Prefs { fav_families: vec!["Board".into()], ..Default::default() };
        let head = c.t("complib.fav").to_uppercase();
        let start = |ed: &mut Editor, prefs: &mut crate::prefs::Prefs| {
            with(|s| *s = LaneC::default());
            take_shelves(prefs);
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let seen = settled(&ctx, &c, ed);
            let at = seen.iter().find(|t| t.0 == head).expect("the heading").1;
            (ctx, at, seen.iter().any(|t| t.0 == "Board : A"))
        };
        let (ctx, at, row) = start(&mut ed, &mut prefs);
        assert!(row);
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        take_shelves(&mut prefs);
        assert_eq!(prefs.tree_closed, ["fav"]);
        let mut prefs = crate::prefs::Prefs::parse(&prefs.text());
        let (ctx, at, row) = start(&mut ed, &mut prefs);
        assert!(!row, "only the heading");
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        take_shelves(&mut prefs);
        assert!(prefs.tree_closed.is_empty());
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn the_last_eight_placed_types_can_be_dragged_from_the_top_of_the_tree() {
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        with(|s| *s = LaneC::default());
        let all = crate::fam_pick::list(&ed.model, ed.cache_key(), crate::fam_pick::Scope::All);
        let mut names: Vec<(String, String)> = vec![];
        for i in all.iter() {
            if !names.iter().any(|n| n.0 == i.family) {
                names.push((i.family.clone(), i.ty.clone()));
            }
        }
        for (family, ty) in &names[..9] {
            crate::fam_pick::note_used(family, ty);
        }
        let mut prefs = crate::prefs::Prefs::default();
        take_shelves(&mut prefs);
        let last = format!("{} : {}", names[8].0, names[8].1);
        assert_eq!((prefs.recent_families.len(), &prefs.recent_families[0]), (8, &last));
        let shelves = with(|s| s.shelves.clone());
        let g = shelf_groups(&ed, &c, "", &shelves, &HashMap::new());
        assert_eq!(g.iter().map(|g| g.rows.len()).collect::<Vec<_>>(), [0, 8], "no favourites, eight recent");
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let seen = settled(&ctx, &c, &mut ed);
        let head = c.t("fe.start.recent").to_uppercase();
        let y = seen.iter().find(|t| t.0 == head).unwrap_or_else(|| panic!("{seen:?}")).1.y;
        let at = egui::pos2(120.0, y + (ROW_H + TALL_H) / 2.0);
        let moved = |x: f32| egui::Event::PointerMoved(at + egui::vec2(x, 0.0));
        let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
        for events in [vec![moved(0.0)], vec![], vec![press], vec![moved(20.0)], vec![moved(40.0)]] {
            tree_texts(&ctx, &c, &mut ed, events);
        }
        let carried = egui::DragAndDrop::payload::<Pick>(&ctx).expect("the row is dragged");
        assert_eq!(carried.label(), last);
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_click_on_a_shaft_row_selects_it_on_its_level() {
        use crate::editor::structx::sel;
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let (a, b) = (ed.level, ed.model.add_level("B", 3.0).unwrap());
        let ring = vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)];
        let spec = ddc_model::ShaftSpec { level: a, top_level: b, base_offset: 0.0, top_offset: 0.0, ring };
        let id = ed.model.add_shaft(&spec).unwrap();
        ed.set_level(b);
        ed.reload().unwrap();
        let group = crate::tr("selcat.shaft", &[]);
        let row = core_elements(&ed).into_iter().find(|n| n.label == group).unwrap().kids[0].label.clone();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let at = row_at(&ctx, &c, &mut ed, &group, |t| t == row);
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert_eq!((ed.level, ed.selection.clone()), (a, vec![sel("shaft", id).unwrap()]));
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_click_on_a_name_of_script_parts_marks_those_and_the_arrows_take_it_along() {
        use crate::shell::highlight;
        let c = Catalog::new(Lang::En);
        let mut ed = used_project();
        ed.reload().unwrap();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        highlight::clear();
        let marked_now = |ed: &Editor| {
            let g = build_groups(ed, &Catalog::new(Lang::En), "").into_iter().find(|g| g.icon == "types").unwrap();
            let acts = g.rows.iter().map(|r| r.act).filter(|a| highlight::shows(&[*a]));
            acts.map(|a| highlight::members(&ed.model, &[a]).len()).max()
        };
        let depth = ed.undo_depth();
        let at = row_at(&ctx, &c, &mut ed, "chord", |t| t == "chord");
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert_eq!(marked_now(&ed), Some(2), "both chords and not the post");
        assert!(ed.selection.is_empty());

        // a loaded family without elements: nothing is marked, the arrows go on from it
        with(|s| *s = LaneC { expand: true, ..LaneC::default() });
        let mut seen = vec![];
        for _ in 0..3 {
            seen = tree_texts(&ctx, &c, &mut ed, vec![]);
        }
        let at = seen.iter().find(|t| t.0 == "Table").unwrap_or_else(|| panic!("{seen:?}")).1;
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert!(!highlight::active() && highlight::follows());
        let mut lit = false;
        for key in [egui::Key::ArrowDown, egui::Key::ArrowUp] {
            for _ in 0..40 {
                let press = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
                tree_texts(&ctx, &c, &mut ed, vec![press]);
                tree_texts(&ctx, &c, &mut ed, vec![]);
                lit |= highlight::active();
            }
        }
        assert!(lit, "a row with elements is reached and marked");
        assert_eq!(ed.undo_depth(), depth, "nothing to undo");
        highlight::clear();
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_click_on_a_web_pattern_marks_the_trusses_of_it() {
        use crate::shell::highlight;
        use ddc_model::{TrussChord, TrussSpec, TrussWeb};
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let member = ed.model.add_member_type("R 100x100", &ddc_geom::member::Shape::Rect { b: 0.1, h: 0.1 }, "Steel").unwrap();
        let mut add = |web: &str, y: f64| {
            ed.model
                .add_truss(&TrussSpec {
                    level: ed.level,
                    web: TrussWeb::parse(web),
                    chord: TrussChord::parse("flat"),
                    a: (0.0, y, 3.0),
                    b: (8.0, y, 3.0),
                    height: 1.2,
                    heel: 0.2,
                    panels: 4,
                    chord_type: member,
                    web_type: member,
                })
                .unwrap()
        };
        let (pratt, _) = (add("pratt", 0.0), add("howe", 5.0));
        ed.reload().unwrap();
        highlight::clear();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let name = c.t("opt.web.pratt");
        let at = row_at(&ctx, &c, &mut ed, &name, |t| t == name);
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        let found: Vec<Sel> = highlight::marked_items().iter().map(|i| i.sel).collect();
        assert_eq!(found, [crate::editor::structx::sel("truss", pratt).unwrap()]);
        highlight::clear();
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn a_click_on_a_category_marks_all_its_types() {
        use crate::shell::highlight;
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        for name in ["Zqa 1", "Zqa 2"] {
            let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
            let wt = ed.model.add_wall_type(name, &[layer]).unwrap();
            put_wall(&mut ed, wt);
        }
        ed.reload().unwrap();
        highlight::clear();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let heading = Fam::Wall.label(false);
        let at = row_at(&ctx, &c, &mut ed, "Zqa", |t| t == heading);
        click_at(&ctx, &c, &mut ed, at, egui::Modifiers::NONE);
        assert_eq!(highlight::marked_items().len(), 2, "the walls of both types");
        assert!(ed.selection.is_empty());
        highlight::clear();
        with(|s| *s = LaneC::default());
    }

    #[test]
    fn the_marked_rows_are_found_once_per_highlight() {
        let c = Catalog::new(Lang::En);
        let ed = used_project();
        crate::shell::highlight::clear();
        let mut g = build_groups(&ed, &c, "").into_iter().find(|g| g.icon == "types").unwrap();
        g.relight();
        assert_eq!(g.lit, (None, vec![]), "nothing marked, nothing looked for");
        let at = g.rows.iter().position(|r| r.span == 1 && matches!(r.act, Act::Type(Fam::Wall, _))).unwrap();
        let act = g.rows[at].act;
        crate::shell::highlight::set(&ed, "x".into(), vec![act]);
        g.relight();
        assert!(g.lit.0.is_some() && g.lit.1.contains(&(at as u32)));
        g.lit.1.clear();
        g.relight();
        assert!(g.lit.1.is_empty(), "the same highlight is not looked for again");
        crate::shell::highlight::clear();
        g.relight();
        assert_eq!(g.lit, (None, vec![]));
    }

    #[test]
    fn a_finger_gets_higher_rows() {
        let c = Catalog::new(Lang::En);
        let g = build_groups(&used_project(), &c, "").into_iter().find(|g| g.icon == "types").unwrap();
        let shown = visible(&g.rows, &HashSet::new(), true);
        let tops = row_tops(&g.rows, &shown, true).unwrap();
        for (k, &i) in shown.iter().enumerate() {
            let want = if is_tall(g.rows[i as usize].act) { TOUCH_TALL_H } else { TOUCH_H };
            assert_eq!(tops[k + 1] - tops[k], want);
        }
        assert!(g.bands.iter().any(|b| !b.1.is_empty()), "wall types have their layers as a picture");
    }

    #[test]
    fn project_types_are_placed_from_the_tree() {
        let c = Catalog::new(Lang::En);
        let ed = used_project();
        let g = build_groups(&ed, &c, "").into_iter().find(|g| g.icon == "types").unwrap();
        let at = |want: fn(Act) -> bool| g.rows.iter().position(|r| want(r.act)).unwrap();
        let ty = at(|a| matches!(a, Act::Comp(_, t) if t > 0));
        let pick = g.pick(ty).expect("a loaded type can be dragged");
        assert_eq!((pick.ty.as_str(), &pick.def), (g.rows[ty].label.as_str(), &None));
        assert!(g.item(ty).is_some(), "the row has its picture");
        assert_eq!(g.pick(at(|a| matches!(a, Act::Comp(_, 0)))), Some(pick), "a family places its first type");
        let shown = visible(&g.rows, &HashSet::new(), true);
        let tops = row_tops(&g.rows, &shown, false).unwrap();
        assert_eq!(tops[ty + 1] - tops[ty], TALL_H);
        assert_eq!(tops[1] - tops[0], ROW_H);
    }

    #[test]
    fn a_type_row_keeps_the_size_that_tells_it_apart() {
        assert_eq!(short_type("Window", "Window 1200x1500"), "1200x1500");
        assert_eq!(short_type("Window double", "Window 1200x1500"), "1200x1500");
        assert_eq!(short_type("Window", "Window"), "Window");
        assert_eq!(short_type("Door", "Doorstep"), "Doorstep");
        assert_eq!(short_type("Table", "Oak 1200"), "Oak 1200");
    }

    #[test]
    fn types_without_elements_stand_under_one_row() {
        let c = Catalog::new(Lang::En);
        let bare = Editor::new_in_memory().unwrap();
        assert!(all_types(&bare.model, &c).is_empty(), "a new project keeps its hint");
        let mut ed = used_project();
        let lay = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
        let id = ed.model.add_wall_type("Spare", &[lay]).unwrap();
        let all = all_types(&ed.model, &c);
        let last = all.last().unwrap();
        assert_eq!(last.label, c.t("browser.unused"));
        let spare = last.kids.iter().flat_map(|k| &k.kids).find(|n| n.label == "Spare").unwrap();
        assert_eq!((spare.act, spare.right.as_str()), (Act::Type(Fam::Wall, id), ""));
        let used: Vec<Act> = all[..all.len() - 1].iter().flat_map(|k| &k.kids).map(|n| n.act).collect();
        assert!(last.kids.iter().flat_map(|k| &k.kids).all(|n| !used.contains(&n.act)));
    }

    #[test]
    fn rooms_of_every_level_stand_in_the_tree() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (a, c) = (ed.level, Catalog::new(Lang::En));
        let b = ed.model.add_level("Upper", 3.0).unwrap();
        let add = |ed: &mut Editor, level, number: &str| {
            let spec = ddc_model::RoomSpec { level, name: "Office".into(), number: number.into(), point: (1.0, 1.0), height: 2.7 };
            ed.model.add_room(&spec).unwrap()
        };
        add(&mut ed, a, "10");
        let two = add(&mut ed, a, "2");
        let names = |n: &[Node]| n.iter().map(|x| x.label.clone()).collect::<Vec<_>>();
        assert_eq!(names(&rooms(&ed, &c)), ["2 Office", "10 Office"], "one level: no level rows");
        let up = add(&mut ed, b, "101");
        let all = rooms(&ed, &c);
        assert_eq!(all.len(), 2);
        assert_eq!((all[1].label.as_str(), all[1].right.as_str()), ("Upper", "1"));
        assert_eq!(all[0].kids[0].act, Act::Select(Sel::Room(two), Some(a)));
        select_row(&mut ed, all[1].kids[0].act);
        assert_eq!((ed.level, ed.selection.clone()), (b, vec![Sel::Room(up)]));
    }

    #[test]
    fn floor_and_member_types_start_their_tool_with_the_type() {
        use crate::tools::Kind;
        let c = Catalog::new(Lang::En);
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.33 };
        let slab = ed.model.add_slab_type("Own floor", &[layer]).unwrap();
        let shape = ddc_model::MemberShape::Rect { b: 0.25, h: 0.7 };
        let member = ed.model.add_member_type("Own section", &shape, "Concrete").unwrap();
        for (fam, id, kinds, name) in [
            (Fam::Slab, slab, vec![Kind::Floor], "Own floor"),
            (Fam::Member, member, vec![Kind::StructColumn, Kind::Beam], "Own section"),
        ] {
            let items = places(Act::Type(fam, id), None, &c);
            assert_eq!(items.len(), kinds.len());
            for ((_, go), want) in items.into_iter().zip(kinds) {
                let Do::Draw(kind, t) = go else { panic!("a tool of its own") };
                crate::tools::arm_typed(&mut ed, kind, t, c.lang);
                let a = ed.model_tool().unwrap();
                assert!(a.kind == want && a.type_name() == name, "{}", a.type_name());
                if fam == Fam::Member {
                    let s = crate::tools::column::section(a);
                    assert_eq!(crate::tools::column::extent(&s), (0.25, 0.7), "the preview has its size");
                }
            }
        }
        assert!(places(Act::None, None, &c).is_empty());
        assert!(places(Act::System(1), None, &c).is_empty(), "no dead button");
    }

    #[test]
    fn a_finger_scrolls_the_tree_until_the_mouse_moves() {
        let ctx = egui::Context::default();
        let mut pass = |events: Vec<egui::Event>| {
            let mut v = false;
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| v = by_finger(ui));
            });
            v
        };
        let touch = |phase| egui::Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(1),
            phase,
            pos: egui::pos2(5.0, 5.0),
            force: None,
        };
        let moved = || egui::Event::PointerMoved(egui::pos2(5.0, 5.0));
        assert!(!pass(vec![]));
        assert!(pass(vec![touch(egui::TouchPhase::Start), moved()]));
        assert!(pass(vec![touch(egui::TouchPhase::End)]));
        assert!(pass(vec![]), "the next press finds rows that do not drag");
        assert!(!pass(vec![moved()]));
    }

    #[test]
    fn deleting_a_room_asks_as_other_rows_do_and_is_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (a, up) = (ed.level, ed.model.add_level("Upper", 3.0).unwrap());
        let mut add = |level| {
            let spec = ddc_model::RoomSpec { level, name: "Office".into(), number: "1".into(), point: (1.0, 1.0), height: 2.7 };
            ed.model.add_room(&spec).unwrap()
        };
        let (here, there) = (add(a), add(up));
        ed.reload().unwrap();
        let count = |ed: &Editor| count(&ed.model, "SELECT count(*) FROM room WHERE ?1=?1", 0);
        ed.selection = vec![Sel::Room(there)];
        ed.delete_selection();
        assert!(ed.pending_delete.take().is_some(), "a room of another level is asked about");
        assert_eq!(count(&ed), 2);
        ed.selection = vec![Sel::Room(here)];
        ed.delete_selection();
        assert!(ed.pending_delete.is_none());
        assert_eq!(count(&ed), 1);
        ed.undo();
        assert_eq!(count(&ed), 2);
    }

    #[test]
    fn types_are_listed_by_number_and_not_by_age() {
        let mut ed = Editor::new_in_memory().unwrap();
        for t in ["Zz 1000", "Zz 200", "Zz 90"] {
            let id = ed
                .model
                .add_wall_type(t, &[ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
                .unwrap();
            put_wall(&mut ed, id);
        }
        let f = families(&ed.model, &Catalog::new(Lang::En));
        let names: Vec<&str> = f[0].kids.iter().map(|k| k.label.as_str()).collect();
        assert_eq!(names, ["Zz 90", "Zz 200", "Zz 1000"]);
    }

    fn put_wall(ed: &mut Editor, wt: i64) {
        let level = ed.level;
        ed.model
            .add_wall(&ddc_model::WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .unwrap();
    }

    /// A project with content: a wall, a loaded component family and script members.
    fn used_project() -> Editor {
        use ddc_model::{SolidForm, SolidFrame, SolidIfc, SolidSection, SolidSpec};
        let mut ed = Editor::new_in_memory().unwrap();
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
        put_wall(&mut ed, wt);
        ed.model.load_library_family("Table").unwrap();
        let r = vec![ddc_geom::v2(0.0, 0.0), ddc_geom::v2(0.1, 0.0), ddc_geom::v2(0.1, 0.1), ddc_geom::v2(0.0, 0.1)];
        for name in ["chord", "chord", "post"] {
            ed.model
                .add_solid(&SolidSpec {
                    level: ed.level,
                    name: name.into(),
                    void: false,
                    material: "S355".into(),
                    ifc: Some(SolidIfc { class: "IfcMember".into(), predefined: "MEMBER".into() }),
                    frame: SolidFrame::default(),
                    form: SolidForm::Extrusion { profile: SolidSection::polygon(r.clone()), start: 0.0, end: 3.0 },
                })
                .unwrap();
        }
        ed
    }

    #[test]
    fn a_new_project_still_offers_the_library_families_to_drag() {
        let ed = Editor::new_in_memory().unwrap();
        let c = Catalog::new(Lang::En);
        let (nodes, picks) = library_nodes(&ed, &c);
        assert!(!nodes.is_empty() && nodes.iter().all(|n| n.kids.iter().all(|k| matches!(k.act, Act::Lib(_)))));
        assert!(picks.iter().any(|p| p.family == "Fixed Window" && p.def.is_some()));
    }

    /// A new project lists no families (its seeded types are not in use); script members show
    /// as a family of their class with a row per part name.
    #[test]
    fn families_list_only_what_the_project_uses() {
        let c = Catalog::new(Lang::En);
        let bare = Editor::new_in_memory().unwrap();
        assert_eq!(families(&bare.model, &c), vec![]);
        let f = families(&used_project().model, &c);
        let mem = f.iter().find(|n| n.label == c.t("type_dialog.warn.cat.member")).expect("members family");
        let kids: Vec<(&str, &str)> = mem.kids.iter().map(|n| (n.label.as_str(), n.right.as_str())).collect();
        assert_eq!(kids, [("chord", "2"), ("post", "1")]);
    }

    /// Parts without an IFC class still show, as "Other solids".
    #[test]
    fn classless_parts_list_as_other_solids() {
        use ddc_model::{SolidForm, SolidFrame, SolidSection, SolidSpec};
        let mut ed = Editor::new_in_memory().unwrap();
        let r = vec![ddc_geom::v2(0.0, 0.0), ddc_geom::v2(0.1, 0.0), ddc_geom::v2(0.1, 0.1), ddc_geom::v2(0.0, 0.1)];
        ed.model
            .add_solid(&SolidSpec {
                level: ed.level,
                name: "rivet".into(),
                void: false,
                material: "steel".into(),
                ifc: None,
                frame: SolidFrame::default(),
                form: SolidForm::Extrusion { profile: SolidSection::polygon(r), start: 0.0, end: 1.0 },
            })
            .unwrap();
        let c = Catalog::new(Lang::En);
        let f = families(&ed.model, &c);
        let g = f.iter().find(|n| n.label == c.t("type_dialog.warn.cat.solid")).expect("other solids");
        assert_eq!(g.kids.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["rivet"]);
    }

    #[test]
    fn openings_list_as_door_and_window_groups() {
        let mut ed = Editor::new_in_memory().unwrap();
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
        put_wall(&mut ed, wt);
        let w: i64 = ed.model.sql().query_row("SELECT max(id) FROM wall", [], |r| r.get(0)).unwrap();
        for (k, wd, h) in [("door", 0.9, 2.1), ("door", 0.9, 2.1), ("door", 1.0, 2.1), ("window", 1.2, 1.2)] {
            ed.model
                .sql()
                .execute(
                    "INSERT INTO opening(wall, along, width, sill, height, kind) VALUES(?1, 1.0, ?2, 0.0, ?3, ?4)",
                    rusqlite::params![w, wd, h, k],
                )
                .unwrap();
        }
        let c = Catalog::new(Lang::En);
        let f = families(&ed.model, &c);
        let d = f.iter().find(|n| n.label == c.t("draw_quality.cat.door")).expect("doors group");
        assert_eq!(d.kids.iter().map(|n| n.right.as_str()).collect::<Vec<_>>(), ["2", "1"]);
        assert!(f.iter().any(|n| n.label == c.t("draw_quality.cat.window")));
    }

    #[test]
    fn families_and_systems_from_model() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        ed.model.load_library_family("Table").unwrap();
        let s = ed
            .model
            .add_mep_system("S1", ddc_model::SystemKind::SupplyAir)
            .unwrap();
        let lvl = ed.level;
        ed.model
            .add_mep_run(&ddc_model::RunSpec::new(
                s,
                lvl,
                ddc_model::MepSection::new(
                    ddc_model::MepDomain::Duct,
                    ddc_model::MepShape::Round { d: 0.4 },
                ),
                vec![(0.0, 0.0, 3.0), (2.0, 0.0, 3.0)],
            ))
            .unwrap();
        let c = Catalog::new(Lang::Ru);
        let f = families(&ed.model, &c);
        assert!(!f.iter().any(|n| n.label == crate::app2_fx::fx("br_walls")), "no wall is placed: no wall family");
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
        put_wall(&mut ed, wt);
        let f = families(&ed.model, &c);
        assert_eq!(f[0].label, crate::app2_fx::fx("br_walls"));
        assert_eq!(f[0].kids.len(), 1, "only the type in use");
        assert_eq!(f[0].kids[0].right, "1");
        let furn = f.iter().find(|n| n.label == crate::app2_fx::fx("br_furniture")).unwrap();
        assert_eq!(furn.kids[0].label, "Table");
        assert_eq!(furn.kids[0].kids.len(), 4, "Table: three metric sizes and one imperial");
        let s = systems(&ed.model, &c);
        assert_eq!(s[0].label, crate::app2_fx::fx("br_ventilation"));
        assert_eq!(s[0].kids[0].label, "S1");
        assert_eq!(s[0].kids[0].kids[0].label, crate::app2_fx::fx("br_duct_d400"));
    }

    #[test]
    fn door_sizes_and_door_families_share_one_heading() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let wt = type_dialog::types_of(&ed.model, Fam::Wall)[0].0;
        put_wall(&mut ed, wt);
        let wall: i64 = ed.model.sql().query_row("SELECT id FROM wall", [], |r| r.get(0)).unwrap();
        let spec = ddc_model::OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening_typed(wall, &spec, ddc_model::Swing::default(), None).unwrap();
        for lang in [Lang::En, Lang::De] {
            let c = Catalog::new(lang);
            let label = c.t("draw_quality.cat.door");
            let n = families(&ed.model, &c).iter().filter(|n| n.label == label).count();
            assert_eq!(n, 1, "{lang:?}: one {label:?} node");
        }
    }

    /// A category heading is the localised label, never the stored id (`air_terminal`, `door`).
    #[test]
    fn family_category_headings_are_never_raw_ids() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for f in ddc_model::library().unwrap() {
            if seen.insert(f.category.name()) {
                ed.model.load_library_family(&f.name).unwrap();
            }
        }
        assert!(seen.len() >= 5, "the library spans several categories: {seen:?}");
        for lang in [Lang::En, Lang::Ru] {
            let c = Catalog::new(lang);
            // the system-family headings (walls, floors, ...) are what an empty project lists
            let bare = crate::editor::Editor::new_in_memory().unwrap();
            let sys: Vec<String> = families(&bare.model, &c).into_iter().map(|n| n.label).collect();
            for n in families(&ed.model, &c) {
                if sys.contains(&n.label) || n.kids.is_empty() {
                    continue;
                }
                let raw = n.label.contains('_') || n.label.chars().all(|ch| ch.is_ascii_lowercase());
                assert!(!raw, "{lang:?}: heading {:?} is a raw category id", n.label);
            }
        }
    }

    #[test]
    fn core_rows_select_on_the_right_level_and_delete() {
        use crate::editor::structx::sel;
        let mut e = Editor::new_in_memory().unwrap();
        let (a, b) = (e.level, e.model.add_level("B", 3.0).unwrap());
        let c = e.model.add_level("C", 6.0).unwrap();
        let spec = ddc_model::RampSpec::new(b, Some(c), vec![(0.0, 0.0), (40.0, 0.0)]);
        let r = e.model.add_ramp(&spec).unwrap();
        let s = e
            .model
            .add_room_sep(&ddc_model::SepSpec {
                level: a,
                a: (0.0, 0.0),
                b: (1.0, 0.0),
            })
            .unwrap();
        let room = e
            .model
            .add_room(&ddc_model::RoomSpec {
                level: c,
                name: "R".into(),
                number: "1".into(),
                point: (1.0, 1.0),
                height: 2.7,
            })
            .unwrap();
        let z = e
            .model
            .add_zone(&ddc_model::ZoneSpec {
                name: "Z".into(),
                rooms: vec![room],
            })
            .unwrap();
        e.reload().unwrap();
        // a ramp from another level is visible in the tree; a separator is a row, not a counter
        let rows = core_elements(&e);
        let group = |k: &str| {
            let label = crate::tr(k, &[]);
            rows.iter().find(|n| n.label == label).unwrap().clone()
        };
        let (ramps, zones, seps) = (
            group("selcat.ramp"),
            group("selcat.zone"),
            group("selcat.room_sep"),
        );
        assert_eq!(
            ramps.kids[0].act,
            Act::Select(sel("ramp", r).unwrap(), Some(b))
        );
        let label = crate::tr("core_tools.browser.ramp", &[("id", r.to_string().as_str())]);
        assert_eq!(ramps.kids[0].label, format!("{label} \u{b7} B"), "the level tells ramps apart");
        assert!(ramps.kids[0].right.ends_with(&two_sizes(1.2, 40.0)), "{}", ramps.kids[0].right);
        assert_eq!(
            zones.kids[0].act,
            Act::Select(sel("zone", z).unwrap(), Some(c))
        );
        assert_eq!(
            seps.kids[0].act,
            Act::Select(sel("room_sep", s).unwrap(), Some(a))
        );
        select_row(&mut e, ramps.kids[0].act);
        assert_eq!(e.level, b);
        assert_eq!(e.selection, vec![sel("ramp", r).unwrap()]);
        select_row(&mut e, zones.kids[0].act);
        assert_eq!(e.level, c);
        assert_eq!(e.selection, vec![sel("zone", z).unwrap()]);
        // a zone without rooms from legacy data: the row exists, no level, deletable
        e.model
            .sql()
            .execute("DELETE FROM zone_room WHERE zone=?1", [z])
            .unwrap();
        e.reload().unwrap();
        let act = core_act(&e, "zone", z);
        assert_eq!(act, Act::Select(sel("zone", z).unwrap(), None));
        if let Act::Select(sl, _) = act {
            e.selection = vec![sl];
            e.delete_selection();
        }
        assert!(e.model.zones().unwrap().is_empty());
    }

    #[test]
    fn shaft_row_selects_it_on_its_level_and_delete_is_one_step() {
        use crate::editor::structx::sel;
        let mut e = Editor::new_in_memory().unwrap();
        let (a, b) = (e.level, e.model.add_level("B", 3.0).unwrap());
        let id = e
            .model
            .add_shaft(&ddc_model::ShaftSpec {
                level: a,
                top_level: b,
                base_offset: 0.0,
                top_offset: 0.0,
                ring: vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)],
            })
            .unwrap();
        e.set_level(b);
        e.reload().unwrap();
        let rows = core_elements(&e);
        let label = crate::tr("selcat.shaft", &[]);
        let group = rows.iter().find(|n| n.label == label).unwrap();
        assert_eq!(group.kids.len(), 1);
        assert_eq!(
            group.kids[0].act,
            Act::Select(sel("shaft", id).unwrap(), Some(a))
        );
        select_row(&mut e, group.kids[0].act);
        assert_eq!(e.level, a);
        assert_eq!(e.selection, vec![sel("shaft", id).unwrap()]);
        e.delete_selection();
        assert!(e.model.shaft_ids().unwrap().is_empty());
        e.undo();
        assert_eq!(e.model.shaft_ids().unwrap(), vec![id]);
    }

    #[test]
    fn datum_rows_select_their_element_and_go_to_a_level_that_shows_it() {
        use crate::editor::structx::sel;
        let mut e = crate::editor::Editor::new_in_memory().unwrap();
        let upper = e.model.add_level("U", 6.0).unwrap();
        let near = e
            .model
            .add_grid(&ddc_model::GridSpec::line("A", (0.0, 0.0), (0.0, 5.0)))
            .unwrap();
        let mut hidden = ddc_model::GridSpec::line("B", (4.0, 0.0), (4.0, 5.0));
        hidden.base_level = Some(upper);
        let far = e.model.add_grid(&hidden).unwrap();
        let plane = e.model.add_ref_plane("P", (0.0, 2.0), (5.0, 2.0)).unwrap();
        e.reload().unwrap();
        let lvl = e.level;
        let groups = datums(&e, &Catalog::new(Lang::En));
        assert_eq!(
            groups[0].kids[0].act,
            Act::Select(sel("grid", near).unwrap(), Some(lvl))
        );
        assert_eq!(
            groups[0].kids[1].act,
            Act::Select(sel("grid", far).unwrap(), Some(upper))
        );
        assert_eq!(
            groups[1].kids[0].act,
            Act::Select(sel("ref_plane", plane).unwrap(), Some(lvl))
        );
        select_row(&mut e, groups[0].kids[1].act);
        assert_eq!(e.level, upper);
        assert_eq!(e.selection, vec![sel("grid", far).unwrap()]);
    }

    /// A(A1, A2) B(B1(B11)) C
    fn fixture() -> Vec<Flat> {
        let n = |l: &str, a: Act, k: Vec<Node>| node(l, "", a, k);
        let nodes = vec![
            n(
                "A",
                Act::None,
                vec![n("A1", Act::None, vec![]), n("A2", Act::None, vec![])],
            ),
            n(
                "B",
                Act::None,
                vec![n("B1", Act::None, vec![n("B11", Act::None, vec![])])],
            ),
            n("C", Act::Select(Sel::Wall(7), None), vec![]),
        ];
        let mut rows = vec![];
        flatten(nodes, 0, 0, &mut rows);
        rows
    }

    fn key_of(rows: &[Flat], label: &str) -> u64 {
        rows.iter().find(|f| f.label == label).unwrap().key
    }

    fn nav(rows: &[Flat], open: &HashSet<u64>, at: usize, k: NavKey) -> (usize, Option<u64>) {
        let shown = visible(rows, open, false);
        tree_nav(rows, &shown, open, false, at, k)
    }

    #[test]
    fn tree_nav_up_down_clamp_and_skip_collapsed() {
        let rows = fixture();
        let none = HashSet::new();
        // collapsed: A, B, C
        assert_eq!(nav(&rows, &none, 0, NavKey::Down), (1, None));
        assert_eq!(nav(&rows, &none, 2, NavKey::Down), (2, None));
        assert_eq!(nav(&rows, &none, 0, NavKey::Up), (0, None));
        let open: HashSet<u64> = [key_of(&rows, "A")].into();
        // A, A1, A2, B, C
        assert_eq!(nav(&rows, &open, 2, NavKey::Down), (3, None));
        assert_eq!(nav(&rows, &open, 3, NavKey::Up), (2, None));
    }

    #[test]
    fn tree_nav_home_end() {
        let rows = fixture();
        let open: HashSet<u64> = [key_of(&rows, "A")].into();
        assert_eq!(nav(&rows, &open, 3, NavKey::Home), (0, None));
        assert_eq!(nav(&rows, &open, 1, NavKey::End), (4, None));
        let shown: Vec<u32> = vec![];
        assert_eq!(tree_nav(&rows, &shown, &open, false, 0, NavKey::End), (0, None));
    }

    #[test]
    fn tree_nav_left_collapses_then_jumps_to_parent() {
        let rows = fixture();
        let ka = key_of(&rows, "A");
        let open: HashSet<u64> = [ka].into();
        // Left on an open branch collapses it
        assert_eq!(nav(&rows, &open, 0, NavKey::Left), (0, Some(ka)));
        // Left on a child jumps to the parent
        assert_eq!(nav(&rows, &open, 2, NavKey::Left), (0, None));
        // Left on a closed top-level branch stays
        assert_eq!(nav(&rows, &HashSet::new(), 1, NavKey::Left), (1, None));
        // Left on a closed branch inside an open one goes to the parent
        let kb = key_of(&rows, "B");
        let deep: HashSet<u64> = [kb].into();
        // B, B1, C -> B1 is a closed branch
        assert_eq!(nav(&rows, &deep, 2, NavKey::Left), (1, None));
    }

    #[test]
    fn tree_nav_right_expands_then_enters() {
        let rows = fixture();
        let ka = key_of(&rows, "A");
        assert_eq!(nav(&rows, &HashSet::new(), 0, NavKey::Right), (0, Some(ka)));
        let open: HashSet<u64> = [ka].into();
        assert_eq!(nav(&rows, &open, 0, NavKey::Right), (1, None));
        // a leaf stays put
        assert_eq!(nav(&rows, &open, 1, NavKey::Right), (1, None));
    }

    #[test]
    fn tree_nav_forced_open_never_collapses() {
        let rows = fixture();
        let shown = visible(&rows, &HashSet::new(), true);
        assert_eq!(shown.len(), rows.len());
        // Left on a branch while a search forces all open moves to the parent or stays
        assert_eq!(
            tree_nav(&rows, &shown, &HashSet::new(), true, 0, NavKey::Left),
            (0, None)
        );
        assert_eq!(
            tree_nav(&rows, &shown, &HashSet::new(), true, 1, NavKey::Left),
            (0, None)
        );
        assert_eq!(
            tree_nav(&rows, &shown, &HashSet::new(), true, 0, NavKey::Right),
            (1, None)
        );
    }

    #[test]
    fn selected_rows_follow_the_editor_selection() {
        let rows = fixture();
        let c = rows.iter().find(|f| f.label == "C").unwrap();
        assert!(is_selected(c.act, &[Sel::Wall(7)]));
        assert!(!is_selected(c.act, &[Sel::Wall(8)]));
        assert!(!is_selected(c.act, &[]));
        assert!(!is_selected(Act::None, &[Sel::Wall(7)]));
    }

    #[test]
    fn every_family_group_is_a_branch_with_the_same_slots() {
        for lang in [Lang::En, Lang::Ru] {
            let ed = used_project();
            let c = Catalog::new(lang);
            let nodes = families(&ed.model, &c);
            assert!(nodes.len() >= 3);
            for n in &nodes {
                assert!(!n.kids.is_empty(), "{lang:?} {}: group without a child", n.label);
            }
            let mut rows = vec![];
            flatten(nodes, 0, 7, &mut rows);
            let groups: Vec<&Flat> = rows.iter().filter(|f| f.depth == 0).collect();
            assert!(groups.len() >= 3);
            let first = slots(10.0, groups[0].depth);
            for g in &groups {
                assert!(g.span > 1, "{lang:?} {}: leaf-shaped group", g.label);
                assert_eq!(slots(10.0, g.depth), first);
            }
            // a loaded family without types still shows the placeholder
            for p in rows.iter().filter(|f| f.act == Act::Empty) {
                assert_eq!(p.depth, 1);
                assert!(p.right.is_empty() && p.span == 1);
                assert_eq!(p.label, c.t("browser.fam.empty"));
            }
            // one lead and label slot for branch and leaf at the same depth
            assert_eq!(slots(0.0, 1), (slots(0.0, 0).0 + INDENT, slots(0.0, 0).1 + INDENT));
        }
    }

    #[test]
    fn family_group_expand_state_survives_a_rebuild() {
        let ed = used_project();
        let c = Catalog::new(Lang::En);
        let build = || {
            let mut rows = vec![];
            flatten(families(&ed.model, &c), 0, 2, &mut rows);
            rows
        };
        let a = build();
        let member = a.iter().position(|f| f.depth == 0 && f.span > 1).expect("a family with types");
        let key = a[member].key;
        let mut open = HashSet::new();
        assert!(!visible(&a, &open, false).contains(&(member as u32 + 1)));
        open.insert(key);
        let b = build();
        assert_eq!(b[member].key, key);
        assert!(visible(&b, &open, false).contains(&(member as u32 + 1)));
    }

    #[test]
    fn family_rows_share_one_draw_path() {
        let src = include_str!("browser.rs");
        let code = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        assert!(code.contains("fn or_empty"));
        assert!(code.contains("slots(r.left(), f.depth)"));
        assert!(code.contains("egui::pos2(text_x,"));
        assert!(code.contains("egui::pos2(lead_x,"));
    }

    #[test]
    fn type_menu_has_no_dead_rows() {
        let src = include_str!("browser.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for dead in ["browser.menu.later", "browser.menu.create", "browser.menu.purge"] {
            assert!(!code.contains(dead), "dead menu row {dead}");
        }
        assert!(!code.contains("add_enabled(false"));
    }
}
