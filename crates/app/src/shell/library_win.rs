// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Component library in one window: sources (built-in, in project, my library) and
//! categories on the left, cards with thumbnails (offscreen render, cached by family hash) in the centre,
//! the selection on the right: type sizes, parameters with values, format readiness. Double click
//! or "Place" activates the "Component" tool with this type; a card can be dragged onto the plan
//! or into 3D (the host is chosen from the family's base). "Parameters…" opens the parameter editor.
use crate::off_why::Why as _;
use std::collections::HashMap;
use std::sync::Arc;

use super::library_ai;
use super::library_card;
use super::library_fav::{self, Marks, Shelf};
use super::param_editor::Draft;
use crate::complib::{Entry, FileRefusal, Ready, Source};
use crate::family_keep::{Ask, How, View};
use crate::tools::component::Pick;
use crate::ui_kit as kit;
use ddc_geom::component::{thumb, Family, Hosting, Lod, Value};
use ddc_ui::theme::{icon_size, space, stroke, Role};
use ddc_ui::widgets::{self, Cell, Column, RowState, Table, TextField, Tone};
use ddc_ui::{Catalog, Theme};
use egui::{self, Layout};
use crate::ui_kit::KitScroll;

/// The details open this many seconds after the click that picks a card: a second click of a double
/// click must still meet the same card.
const DETAILS_WAIT: f64 = 0.35;

/// Width of the count column of the source and category lists.
const COUNT_W: f32 = 40.0;
/// Width of the left pane (sources, categories).
const SIDE_W: f32 = 176.0;
/// Width of the right pane (the picked family).
const DETAILS_W: f32 = 340.0;
/// Card of the grid and its thumbnail.
const CARD_W: f32 = 168.0;
const CARD_H: f32 = 176.0;
const THUMB: u32 = thumb::SIZE;
/// New thumbnails rendered per frame; the rest follow on the next frames.
const THUMBS_PER_FRAME: usize = 6;

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub query: String,
    pub source: Source,
    /// Favourites or recent families shown in place of the source.
    pub shelf: Option<Shelf>,
    pub marks: Marks,
    /// The details stand beside the cards; before the first pick the cards have the whole width.
    details_open: bool,
    /// Time from which the details may open after a click.
    details_from: Option<f64>,
    /// Category filter (`Category::name`); None — all.
    pub category: Option<String>,
    pub pick: Option<String>,
    /// Picked type of the picked family; None — its first.
    pub ty: Option<String>,
    /// "Load into project" was pressed: (family, definition) — handled by the browser.
    pub load: Option<(String, Arc<str>)>,
    /// Double-click or «Place»: arm the Component tool with this type.
    pub place: Option<Pick>,
    /// «Open folder» of an empty user library.
    pub open_dir: bool,
    /// Command id requested by an empty-state action (run by the browser).
    pub cmd: Option<&'static str>,
    /// «Load from file…»: the browser opens the file dialog.
    pub from_file: bool,
    /// The picked family file: its checked families for the preview, or why it was refused.
    pub import: Option<Import>,
    /// «Add to My library» of the preview (handled by the browser).
    pub import_ok: bool,
    /// A family file being read and checked off the UI thread.
    pub loading: Option<Loading>,
    /// Cancel of the running file job (handled by the browser).
    pub load_cancel: bool,
    /// «Download»: (family, definition) to save to a file; handled by the browser.
    pub download: Option<(String, Arc<str>)>,
    /// The picked family in the project beside the one of My library.
    pub kept: Option<View>,
    /// A choice between them (handled by the browser).
    pub ask: Option<(String, Ask)>,
    /// Families of the file under preview My library has with another content, and the choice.
    pub clash: Vec<String>,
    pub how: Option<How>,
}

impl Library {
    /// Shows `source` in place of any other list.
    pub fn open_source(&mut self, source: Source) {
        self.source = source;
        self.shelf = None;
    }
}

/// This frame's picture of a family file job.
#[derive(Clone, Debug)]
pub struct Loading {
    pub file: String,
    pub step: crate::complib::FileStep,
}

/// A family file picked for «My library».
#[derive(Clone, Debug)]
pub struct Import {
    /// File name as the person sees it.
    pub file: String,
    pub got: Result<Vec<Entry>, String>,
}

/// Action of the empty list: with no query there is nothing to reset, so offer to load a family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyAction {
    LoadFamily,
    ResetSearch,
}

pub fn empty_action(query: &str) -> EmptyAction {
    if query.trim().is_empty() {
        EmptyAction::LoadFamily
    } else {
        EmptyAction::ResetSearch
    }
}

/// Families matching the search (name or category), grouped by category.
pub fn grouped(fams: &[Family], query: &str) -> Vec<(String, Vec<usize>)> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<(String, Vec<usize>)> = vec![];
    for (i, f) in fams.iter().enumerate() {
        let cat = f.category.name().to_string();
        if !q.is_empty() && !f.name.to_lowercase().contains(&q) && !cat.contains(&q) {
            continue;
        }
        match out.iter_mut().find(|(c, _)| *c == cat) {
            Some((_, v)) => v.push(i),
            None => out.push((cat, vec![i])),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// i18n key of a family category; `None` keeps the raw name.
fn category_key(c: &str) -> Option<&'static str> {
    Some(match c {
        "furniture" => "type_dialog.libcat.furniture",
        "generic" => "type_dialog.libcat.generic",
        "casework" => "type_dialog.libcat.casework",
        "plumbing" => "type_dialog.libcat.plumbing",
        "lighting" => "type_dialog.libcat.lighting",
        "equipment" => "type_dialog.libcat.equipment",
        "mechanical" => "type_dialog.libcat.mechanical",
        "electrical" => "type_dialog.libcat.electrical",
        "air_terminal" => "library.cat.air_terminal",
        "door" => "library.cat.door",
        "window" => "library.cat.window",
        "stairs" => "library.cat.stairs",
        "structural" => "library.cat.structural",
        "pipe_fitting" => "library.cat.pipe_fitting",
        "duct_fitting" => "library.cat.duct_fitting",
        "planting" => "library.cat.planting",
        "entourage" => "library.cat.entourage",
        "vehicle" => "library.cat.vehicle",
        _ => return None,
    })
}

pub fn category_ru(c: &str) -> String {
    category_key(c).map_or_else(|| c.to_string(), |k| crate::tr_lang(true, k, &[]))
}

/// Category name in the language of the catalog.
pub fn category_label(cat: &Catalog, c: &str) -> String {
    category_key(c).map_or_else(|| c.to_string(), |k| cat.t(k))
}

/// Hosting of a family in the language of the catalog.
pub fn host_label(cat: &Catalog, h: Hosting) -> String {
    cat.t(match h {
        Hosting::None => "library.host.none",
        Hosting::Wall => "library.host.wall",
        Hosting::Floor => "library.host.floor",
        Hosting::Ceiling => "library.host.ceiling",
        Hosting::Face => "library.host.face",
    })
}

/// IFC class of a family in the language of the catalog; an unknown class stays as written.
pub fn ifc_label(cat: &Catalog, class: &str) -> String {
    let key = match class {
        "IfcFurniture" => "library.ifc.furniture",
        "IfcBuildingElementProxy" => "library.ifc.proxy",
        "IfcSanitaryTerminal" => "library.ifc.sanitary",
        "IfcLightFixture" => "library.ifc.light",
        "IfcAirTerminal" => "library.ifc.air_terminal",
        "IfcOutlet" => "library.ifc.outlet",
        "IfcElectricDistributionBoard" => "library.ifc.board",
        "IfcSpaceHeater" => "library.ifc.heater",
        "IfcSwitchingDevice" => "library.ifc.switch",
        "IfcUnitaryEquipment" => "library.ifc.unitary",
        "IfcAirTerminalBox" => "library.ifc.air_box",
        "IfcCovering" => "library.ifc.covering",
        "IfcGeographicElement" => "library.ifc.geographic",
        "IfcMember" => "library.ifc.member",
        "IfcRailing" => "library.ifc.railing",
        "IfcShadingDevice" => "library.ifc.shading",
        "IfcSlab" => "library.ifc.slab",
        "IfcDoor" => "library.ifc.door",
        "IfcWindow" => "library.ifc.window",
        "IfcStair" => "library.ifc.stair",
        "IfcPipeFitting" => "library.ifc.pipe_fitting",
        "IfcDuctFitting" => "library.ifc.duct_fitting",
        "IfcBeam" => "library.ifc.beam",
        "IfcColumn" => "library.ifc.column",
        "IfcElectricAppliance" => "library.ifc.appliance",
        "IfcFireSuppressionTerminal" => "library.ifc.fire_terminal",
        "IfcHeatExchanger" => "library.ifc.heat_exchanger",
        "IfcPump" => "library.ifc.pump",
        "IfcTank" => "library.ifc.tank",
        "IfcTransportElement" => "library.ifc.transport",
        "IfcValve" => "library.ifc.valve",
        "IfcWasteTerminal" => "library.ifc.waste_terminal",
        "IfcMedicalDevice" => "library.ifc.medical",
        other => return other.to_string(),
    };
    cat.t(key)
}

/// Widget id of the search field.
pub fn search_id() -> egui::Id {
    egui::Id::new("c.lib.search")
}

/// Every word of the lower-case query is found in the family; an empty query finds all.
fn found(cat: &Catalog, f: &Family, q: &str) -> bool {
    q.split_whitespace().all(|w| matches(cat, f, w))
}

fn matches(words: &Catalog, f: &Family, q: &str) -> bool {
    let has = |s: &str| s.to_lowercase().contains(q);
    let cat = f.category.name();
    crate::fam_label::matches(&f.name, q)
        || cat.contains(q)
        || category_key(cat).is_some_and(|k| has(&words.t(k)) || has(&crate::tr_lang(false, k, &[])))
        || has(&f.ifc.0)
        || f.types.iter().any(|t| has(&t.name))
        || f.params.iter().any(|p| has(&p.name))
}

/// Entries of the picked source and category that match the query (name, category, IFC class,
/// type or parameter name), by category, then name.
pub fn filtered(cat: &Catalog, entries: &[Entry], lib: &Library) -> Vec<usize> {
    let mut out = in_source(cat, entries, lib);
    out.retain(|&i| {
        lib.category
            .as_deref()
            .map_or(true, |c| c == entries[i].fam.category.name())
    });
    out
}

/// Entries of the picked source that match the query, any category.
fn in_source(cat: &Catalog, entries: &[Entry], lib: &Library) -> Vec<usize> {
    let q = lib.query.trim().to_lowercase();
    if let Some(s) = lib.shelf {
        let mut out = lib.marks.entries(s, entries);
        out.retain(|&i| found(cat, &entries[i].fam, &q));
        return out;
    }
    let mut out: Vec<usize> = (0..entries.len())
        .filter(|&i| entries[i].source == lib.source && found(cat, &entries[i].fam, &q))
        .collect();
    let key = |i: usize| (entries[i].fam.category.name(), entries[i].fam.name.as_str());
    out.sort_by(|&a, &b| key(a).cmp(&key(b)));
    out
}

/// The first family of the file under preview, if it was read.
pub fn imported_first(lib: &Library) -> Option<Entry> {
    lib.import.as_ref()?.got.as_ref().ok()?.first().cloned()
}

/// The picked entry of the picked source.
pub fn picked<'a>(entries: &'a [Entry], lib: &Library) -> Option<&'a Entry> {
    let n = lib.pick.as_deref()?;
    if let Some(s) = lib.shelf {
        return lib.marks.entries(s, entries).into_iter().map(|i| &entries[i]).find(|e| e.fam.name == n);
    }
    entries.iter().find(|e| e.source == lib.source && e.fam.name == n)
}

/// What a drag or a double-click of `e` places: its type `ty` (else the first one); the
/// definition goes along for a family the project does not have yet.
pub fn pick_of(e: &Entry, ty: Option<&str>) -> Option<Pick> {
    let t = e
        .fam
        .types
        .iter()
        .find(|t| Some(t.name.as_str()) == ty)
        .or(e.fam.types.first())?;
    Some(Pick {
        family: e.fam.name.clone(),
        ty: t.name.clone(),
        def: (e.source != Source::Project).then(|| e.def.clone()),
    })
}

/// The window over the gathered entries; `false` closes it. `edit` receives the draft for the
/// parameter editor.
pub fn show(
    ctx: &egui::Context,
    th: &Theme,
    cat: &Catalog,
    entries: &[Entry],
    lib: &mut Library,
    edit: &mut Option<Draft>,
) -> bool {
    let mut open = true;
    kit::Dialog::new(
        "component_library",
        cat.t("type_dialog.library.component_library"),
        kit::DialogSize::Workspace,
    )
    .stable()
    .open(&mut open)
    // Esc leaves the made family for the cards first
    .esc_closes(!library_ai::showing())
    .show(ctx, |ui| {
        if library_ai::showing() {
            library_ai::result(ui, th, cat);
            return;
        }
        library_ai::bar(ui, th, cat, lib);
        ui.add_space(space::SM);
        search(ui, th, cat, lib);
        ui.add_space(space::SM);
        if lib.loading.is_some() {
            loading_bar(ui, th, cat, lib);
            ui.add_space(space::SM);
        } else if lib.import.is_some() {
            import_bar(ui, th, cat, lib);
            ui.add_space(space::SM);
        }
        // a file being previewed owns the right pane: its first family, not the old pick
        let held = imported_first(lib);
        let picked = held.as_ref().or_else(|| picked(entries, lib));
        let opened = details_turn(ui, lib, picked.is_some());
        let side = crate::ui_kit::text_side(ui);
        ui.with_layout(Layout::bottom_up(side), |ui| {
            let foot = footer(ui, cat, picked, lib, edit);
            ui.separator();
            ui.with_layout(Layout::top_down(side), |ui| {
                ui.horizontal_top(|ui| {
                    let h = ui.available_height();
                    let pane = |ui: &mut egui::Ui, w: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.allocate_ui_with_layout(egui::vec2(w, h), Layout::top_down(side), |ui| {
                            ui.set_min_size(egui::vec2(w, h));
                            add(ui)
                        })
                        .response
                        .rect
                    };
                    let side = side_w(ui, th, cat, entries);
                    pane(ui, side, &mut |ui| sources(ui, th, cat, entries, lib));
                    ui.separator();
                    if !lib.details_open {
                        let w = ui.available_width();
                        let cards = pane(ui, w, &mut |ui| grid(ui, th, cat, entries, lib, false));
                        let none = egui::Rect::from_min_max(cards.right_top(), cards.right_bottom());
                        note_rects(ui.ctx(), [cards, none, foot]);
                        return;
                    }
                    let mid = (ui.available_width() - DETAILS_W - space::MD).max(CARD_W);
                    let cards = pane(ui, mid, &mut |ui| grid(ui, th, cat, entries, lib, opened));
                    ui.separator();
                    let w = ui.available_width();
                    let det = pane(ui, w, &mut |ui| details(ui, th, cat, entries, picked, lib));
                    note_rects(ui.ctx(), [cards, det, foot]);
                });
            });
        });
    });
    open
}

/// Opens or closes the details pane; true in the frame that opened it.
fn details_turn(ui: &egui::Ui, lib: &mut Library, picked: bool) -> bool {
    if !picked {
        (lib.details_open, lib.details_from) = (false, None);
        return false;
    }
    if lib.details_open {
        return false;
    }
    let (now, down) = ui.input(|i| (i.time, i.pointer.any_down()));
    let wait = lib.details_from.map_or(0.0, |t| t - now);
    if wait > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }
    lib.details_open = wait <= 0.0 && !down;
    lib.details_open
}

/// Width of the left pane: every source and category name whole beside its count, up to a
/// third of the dialog.
fn side_w(ui: &egui::Ui, th: &Theme, cat: &Catalog, entries: &[Entry]) -> f32 {
    let font = th.font(Role::TableCell);
    let names = Source::ALL
        .iter()
        .map(|s| cat.t(s.key()))
        .chain([cat.t("complib.fav"), cat.t("fe.start.recent")])
        .chain(entries.iter().map(|e| category_label(cat, e.fam.category.name())));
    let widest = names
        .map(|n| ui.painter().layout_no_wrap(n, font.clone(), th.c("text.primary")).size().x)
        .fold(0.0, f32::max);
    let need = widest + COUNT_W + 2.0 * space::LG + space::SM;
    need.clamp(SIDE_W, (ui.available_width() / 3.0).max(SIDE_W))
}

/// Test hook: remembers the list, details and footer rects of the frame.
#[cfg(test)]
fn note_rects(ctx: &egui::Context, r: [egui::Rect; 3]) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("ux63a.rects"), r));
}

#[cfg(not(test))]
fn note_rects(_ctx: &egui::Context, _r: [egui::Rect; 3]) {}

/// Test hook: where the card named `label` was drawn.
#[cfg(test)]
fn note_card(ctx: &egui::Context, label: &str, r: egui::Rect) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("c.lib.card").with(label), r));
}

#[cfg(not(test))]
fn note_card(_ctx: &egui::Context, _label: &str, _r: egui::Rect) {}

/// Search field on top, same look as the browser search.
fn search(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &mut Library) {
    let hint = cat.t("type_dialog.library.search_families");
    let tip = cat.t("library.search_clear");
    let w = ui.available_width();
    TextField::new(&mut lib.query)
        .id(search_id())
        .hint(&hint)
        .labelled_by(search_id().with("lbl"), &hint)
        .width(w)
        .search("find", space::SM, space::SM + icon_size::SM + space::SM, &tip)
        .show(ui, th);
}

/// Footer at the bottom of the dialog: Load is the primary, Place and Parameters are quiet, the
/// drag hint fills the rest. Returns its rect.
fn footer(
    ui: &mut egui::Ui,
    cat: &Catalog,
    picked: Option<&Entry>,
    lib: &mut Library,
    edit: &mut Option<Draft>,
) -> egui::Rect {
    let out = ui.horizontal(|ui| {
        ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
            let loaded = picked.is_some_and(|e| e.in_project);
            let why = if picked.is_none() {
                cat.t("type_dialog.library.pick_a_family")
            } else {
                cat.t("type_dialog.library.family_is_already_in")
            };
            let load = cat.t("type_dialog.library.load_into_project");
            let r = ui
                .add_enabled_ui(picked.is_some() && !loaded, |ui| kit::secondary_button(ui, load))
                .inner;
            if r.why_hover(why).clicked() {
                if let Some(e) = picked {
                    lib.load = Some((e.fam.name.clone(), e.def.clone()));
                }
            }
            let params = cat.t("type_dialog.library.parameters");
            let quiet = ui
                .add_enabled_ui(picked.is_some(), |ui| kit::secondary_button(ui, params))
                .inner;
            let quiet = quiet.why_hover(cat.t("type_dialog.library.pick_a_family"));
            if quiet.clicked() {
                if let Some(e) = picked {
                    *edit = Some(Draft::from_family(&e.fam));
                }
            }
            // a page without a library folder takes the family into the project
            let can = crate::complib::user_dir().is_some() || crate::web_files::in_browser();
            let file = ui
                .add_enabled_ui(can, |ui| kit::secondary_button(ui, cat.t("ux_library.from_file")))
                .inner
                .on_hover_text(cat.t("ux_library.from_file_tip"))
                .why_hover(cat.t("ux_library.from_file_off"));
            if file.clicked() {
                lib.from_file = true;
            }
            ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                kit::elided_weak(ui, &cat.t("complib.drag_hint"));
            });
        });
    });
    out.response.rect
}

/// Why a family file was refused, in the window's language; every text says nothing was added.
pub fn refusal_text(cat: &Catalog, file: &str, r: &FileRefusal) -> String {
    let (key, why) = match r {
        FileRefusal::Read(w) => ("ux_library.err.read", w.as_str()),
        FileRefusal::TooBig => ("ux_library.err.too_big", ""),
        FileRefusal::Empty => ("ux_library.err.empty", ""),
        FileRefusal::Bad(w) => ("ux_library.err.bad", w.as_str()),
        FileRefusal::Exists(w) => ("ux_library.err.exists", w.as_str()),
        FileRefusal::Write(w) => ("ux_library.err.write", w.as_str()),
    };
    let mb = (crate::complib::FILE_MAX >> 20).to_string();
    cat.tf(key, &[("file", file), ("why", why), ("name", why), ("mb", &mb)])
}

/// Side of the thumbnail in the file preview.
const PREVIEW: f32 = 64.0;

/// Preview of a picked family file above the panes: thumbnail, its checked families and the two
/// actions; or why the file was refused (then nothing was added).
fn import_bar(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &mut Library) {
    let Some(imp) = &lib.import else { return };
    let s = th.sem();
    let (mut add, mut close, mut how) = (false, false, None);
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let fams = imp.got.as_ref().ok();
            if let Some(e) = fams.and_then(|f| f.first()) {
                let (r, _) = ui.allocate_exact_size(egui::vec2(PREVIEW, PREVIEW), egui::Sense::hover());
                let mut budget = 1;
                paint_thumb(ui, th, (e.hash, THUMB), r, &mut budget, || type_rgba(&e.fam, None, THUMB));
            }
            ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                if fams.is_some() && !lib.clash.is_empty() {
                    let b = kit::secondary_button(ui, cat.t("family_keep.both"));
                    if b.on_hover_text(cat.t("family_keep.both_tip")).clicked() {
                        how = Some(How::Both);
                    }
                    if kit::secondary_button(ui, cat.t("family_keep.replace")).clicked() {
                        how = Some(How::Replace);
                    }
                    add = how.is_some();
                } else if fams.is_some() && crate::complib::user_dir().is_none() {
                    add = kit::secondary_button(ui, cat.t("type_dialog.library.load_into_project")).clicked();
                } else if fams.is_some() {
                    let a = kit::secondary_button(ui, cat.t("ux_library.add"));
                    add = a.on_hover_text(cat.t("ux_library.add_tip")).clicked();
                }
                let c = kit::secondary_button(ui, cat.t("ux_library.cancel"));
                close = c.on_hover_text(cat.t("ux_library.cancel_tip")).clicked();
                crate::ui_kit::column_left_over(ui, |ui| match fams {
                    Some(f) => {
                        let n = f.len().to_string();
                        let title = cat.tf("ux_library.preview", &[("file", &imp.file), ("n", &n)]);
                        widgets::wrapped_label(ui, &title, th.font(Role::Body), s.text_primary, 1);
                        let list: Vec<String> = f.iter().map(|e| card_tip(cat, &e.fam)).collect();
                        widgets::wrapped_label(ui, &list.join("; "), th.font(Role::Small), s.text_secondary, 2);
                        if !lib.clash.is_empty() {
                            let clash = cat.tf("family_keep.clash", &[("names", &lib.clash.join(", "))]);
                            widgets::wrapped_label(ui, &clash, th.font(Role::Small), s.text_primary, 2);
                        }
                    }
                    None => {
                        let why = imp.got.as_ref().err().map_or("", String::as_str);
                        widgets::wrapped_label(ui, why, th.font(Role::Body), s.danger, 3);
                    }
                });
            });
        });
    });
    if close {
        lib.import = None;
    }
    if add {
        lib.import_ok = true;
        lib.how = how;
    }
}

/// Stage line of a running family file job: what it does now, with the count while checking.
pub fn loading_text(cat: &Catalog, l: &Loading) -> String {
    let stages = crate::complib::FILE_STAGES;
    let stage = cat.t(stages[l.step.stage.min(stages.len() - 1)]);
    let (done, total) = (l.step.done.to_string(), l.step.total.to_string());
    let key = if l.step.total > 0 { "ux_library.loading_n" } else { "ux_library.loading" };
    cat.tf(key, &[("file", &l.file), ("stage", &stage), ("done", &done), ("total", &total)])
}

/// The running family file job above the panes: its stage, a bar and Cancel.
fn loading_bar(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &mut Library) {
    let Some(l) = &lib.loading else { return };
    let mut stop = false;
    widgets::card(ui, th, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
                let c = kit::secondary_button(ui, cat.t("ux_library.cancel"));
                stop = c.on_hover_text(cat.t("ux_library.load_cancel_tip")).clicked();
                crate::ui_kit::column_left_over(ui, |ui| {
                    // a stage that counts its items (the solids of a part) shows a bar, one that does not keeps the moving pill
                    let fraction = (l.step.stage > 0 || l.step.total > 0).then(|| l.step.fraction());
                    widgets::progress(ui, th, fraction, &loading_text(cat, l));
                });
            });
        });
    });
    if stop {
        lib.load_cancel = true;
    }
}

/// Row picked by the keyboard in a table of `n` rows: `m` steps from `on`.
fn step(on: Option<usize>, m: isize, n: usize) -> usize {
    let last = n as isize - 1;
    let from = on.map_or(if m > 0 { -1 } else { last + 1 }, |p| p as isize);
    (from + m).clamp(0, last) as usize
}

/// One-column list with a count column; returns the clicked or keyboard-picked row.
pub(super) fn pick_list(
    ui: &mut egui::Ui,
    th: &Theme,
    id: &str,
    title: &str,
    rows: &[(String, usize)],
    on: Option<usize>,
) -> Option<usize> {
    let cols = [
        Column::text(title).sortable(false),
        Column::text("").fixed(COUNT_W).sortable(false),
    ];
    let mut sort = None;
    let out = Table::new(id, &cols, rows.len()).show(
        ui,
        th,
        &mut sort,
        |r| if Some(r) == on { RowState::Selected } else { RowState::Normal },
        |r, c| {
            if c == 0 {
                Cell::text(rows[r].0.clone())
            } else {
                Cell::muted(rows[r].1.to_string())
            }
        },
    );
    out.clicked.or(out.moved.map(|m| step(on, m, rows.len())))
}

/// Families of a source the query finds: a hit in another source shows in the list of sources.
fn source_hits(cat: &Catalog, entries: &[Entry], source: Source, query: &str) -> usize {
    let q = query.trim().to_lowercase();
    entries.iter().filter(|e| e.source == source && found(cat, &e.fam, &q)).count()
}

/// Rows over the sources: favourites, and the families used last once there are any.
fn shelves(marks: &Marks) -> Vec<Shelf> {
    let recent = (!marks.recent.is_empty()).then_some(Shelf::Recent);
    std::iter::once(Shelf::Favourites).chain(recent).collect()
}

/// Left pane: favourites and recent, sources, then the categories of the picked list.
fn sources(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, entries: &[Entry], lib: &mut Library) {
    egui::ScrollArea::vertical()
        .id_salt("c.lib.side")
        .auto_shrink([false, false])
        .kit_show(ui, |ui| {
            let shelves = shelves(&lib.marks);
            let q = lib.query.trim().to_lowercase();
            let mut rows: Vec<(String, usize)> = shelves
                .iter()
                .map(|s| {
                    let key = if *s == Shelf::Recent { "fe.start.recent" } else { "complib.fav" };
                    let hits = lib.marks.entries(*s, entries).into_iter().filter(|&i| found(cat, &entries[i].fam, &q));
                    (cat.t(key), hits.count())
                })
                .collect();
            rows.extend(Source::ALL.iter().map(|s| (cat.t(s.key()), source_hits(cat, entries, *s, &lib.query))));
            let on = match lib.shelf {
                Some(s) => shelves.iter().position(|x| *x == s),
                None => Source::ALL.iter().position(|s| *s == lib.source).map(|p| p + shelves.len()),
            };
            if let Some(r) = pick_list(ui, th, "c.lib.src", &cat.t("complib.source"), &rows, on) {
                if Some(r) != on {
                    match shelves.get(r) {
                        Some(s) => lib.shelf = Some(*s),
                        None => lib.open_source(Source::ALL[r - shelves.len()]),
                    }
                    lib.category = None;
                    lib.pick = None;
                    lib.ty = None;
                }
            }
            ui.add_space(space::MD);
            let idx = in_source(cat, entries, lib);
            let mut cats: Vec<(&'static str, usize)> = vec![];
            for &i in &idx {
                let c = entries[i].fam.category.name();
                match cats.iter_mut().find(|x| x.0 == c) {
                    Some(x) => x.1 += 1,
                    None => cats.push((c, 1)),
                }
            }
            let mut rows = vec![(cat.t("complib.all"), idx.len())];
            rows.extend(cats.iter().map(|(c, n)| (category_label(cat, c), *n)));
            let on = match lib.category.as_deref() {
                None => Some(0),
                Some(c) => cats.iter().position(|x| x.0 == c).map(|p| p + 1),
            };
            let title = cat.t("complib.categories");
            if let Some(r) = pick_list(ui, th, "c.lib.cats", &title, &rows, on) {
                lib.category = r.checked_sub(1).map(|r| cats[r].0.to_string());
            }
        });
}

/// Centre pane: the cards of the filtered entries; `reveal` brings the picked one back into sight after the columns changed.
fn grid(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, entries: &[Entry], lib: &mut Library, reveal: bool) {
    if lib.source == Source::User && entries.iter().any(|e| e.source == Source::User) {
        folder_row(ui, cat, lib);
    }
    egui::ScrollArea::vertical()
        .id_salt("c.lib.list")
        .auto_shrink([false, false])
        .kit_show(ui, |ui| {
            let idx = filtered(cat, entries, lib);
            if idx.is_empty() {
                let none_here = !entries.iter().any(|e| e.source == lib.source);
                if lib.shelf == Some(Shelf::Favourites) && lib.query.trim().is_empty() {
                    kit::empty_note(ui, cat.t("complib.fav_empty"), None);
                } else if lib.shelf.is_none() && lib.source == Source::User && none_here {
                    empty_user(ui, th, cat, lib);
                } else {
                    empty_list(ui, th, cat, lib);
                }
                return;
            }
            let mut budget = THUMBS_PER_FRAME;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(space::SM, space::SM);
                library_ai::create_card(ui, th, cat, egui::vec2(CARD_W, CARD_H), &lib.query);
                for i in idx {
                    let e = &entries[i];
                    let id = ui.id().with(("c.lib.card", i));
                    let on = lib.pick.as_deref() == Some(e.fam.name.as_str());
                    let r = card(ui, th, cat, e, on, id, &mut budget);
                    if library_fav::star(ui, th, cat, &r, lib.marks.is_fav(&e.fam.name)) {
                        lib.marks.toggle(&e.fam.name);
                    }
                    // the size chosen in the details of this family, else its first one
                    let what = pick_of(e, lib.ty.as_deref().filter(|_| on));
                    if let Some(pk) = what.clone() {
                        r.dnd_set_drag_payload(pk);
                    }
                    if on && reveal {
                        ui.scroll_to_rect(r.rect, None);
                    }
                    if r.clicked() || r.drag_started() {
                        if !lib.details_open {
                            lib.details_from = Some(ui.input(|i| i.time) + DETAILS_WAIT);
                        }
                        if !on {
                            lib.ty = None;
                        }
                        lib.pick = Some(e.fam.name.clone());
                    }
                    if r.double_clicked() {
                        lib.place = what;
                    }
                }
            });
        });
}

/// Where the files of My library lie, and the way there.
fn folder_row(ui: &mut egui::Ui, cat: &Catalog, lib: &mut Library) {
    let Some(dir) = crate::complib::user_dir() else { return };
    if crate::web_library::active() {
        kit::elided_weak(ui, &cat.t("family_keep.browser")).on_hover_text(cat.t("family_keep.browser"));
        ui.add_space(space::SM);
        return;
    }
    ui.horizontal(|ui| {
        ui.with_layout(crate::ui_kit::from_far_end(ui), |ui| {
            if kit::secondary_button(ui, cat.t("complib.open_folder")).clicked() {
                lib.open_dir = true;
            }
            crate::ui_kit::column_left_over(ui, |ui| {
                let path = dir.display().to_string();
                kit::elided_weak(ui, &path).on_hover_text(&path);
            });
        });
    });
    ui.add_space(space::SM);
}

/// Name of a family in the UI language: built-in families have a catalog entry (`fam.name.*`,
/// else `complib.fam.<name in snake case>`); project and user families show their own name.
pub fn family_label(cat: &Catalog, name: &str) -> String {
    family_label_in(cat.lang, name)
}

/// [`family_label`] where only the language is at hand.
pub fn family_label_in(lang: ddc_ui::Lang, name: &str) -> String {
    // what a tool places while no family is chosen keeps the name its list gave it
    let plain = match name {
        "Door Single" => Some("fam_pick.simple_door"),
        "Window Fixed" => Some("fam_pick.simple_window"),
        _ => None,
    };
    if let Some(key) = plain {
        return crate::catalog().t_in(lang, key);
    }
    let own = crate::fam_label::family(lang, name);
    if own != name {
        return own;
    }
    let slug: String = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    let key = format!("complib.fam.{slug}");
    let text = crate::catalog().t_in(lang, &key);
    if text == key { name.to_string() } else { text }
}

/// Accessible name of a card: the name and the number of types.
pub fn card_label(cat: &Catalog, f: &Family) -> String {
    cat.tf(
        "complib.card",
        &[("name", &family_label(cat, &f.name)), ("n", &f.types.len().to_string())],
    )
}

/// Tooltip of a card: the full name (the card elides it), category and number of types.
pub fn card_tip(cat: &Catalog, f: &Family) -> String {
    cat.tf(
        "complib.card_tip",
        &[
            ("name", &family_label(cat, &f.name)),
            ("category", &category_label(cat, f.category.name())),
            ("n", &f.types.len().to_string()),
        ],
    )
}

/// One card: thumbnail, elided name, category; click picks, drag carries a `Pick` onto a view.
fn card(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &Catalog,
    e: &Entry,
    on: bool,
    id: egui::Id,
    budget: &mut usize,
) -> egui::Response {
    // an id of its own: a counted one moves when widgets before the card come and go with the scroll
    let (_, rect) = ui.allocate_space(egui::vec2(CARD_W, CARD_H));
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
    let label = card_label(cat, &e.fam);
    note_card(ui.ctx(), &label, rect);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, &label));
    // a card its scroll hides paints nothing and spends no thumbnail
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let s = th.sem();
    let (fill, line) = if on {
        (s.selection_bg, s.accent)
    } else if resp.hovered() {
        (ddc_ui::theme::over_rgba(s.bg_hover, s.bg_panel), s.border_strong)
    } else {
        (s.bg_panel, s.border_subtle)
    };
    let p = ui.painter();
    p.rect(rect, th.radius("lg"), fill, egui::Stroke::new(stroke::HAIRLINE, line), egui::StrokeKind::Inside);
    let side = THUMB as f32;
    let img = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + space::SM + side / 2.0),
        egui::vec2(side, side),
    );
    paint_thumb(ui, th, (e.hash, THUMB), img, budget, || type_rgba(&e.fam, None, THUMB));
    let text = egui::Rect::from_min_max(
        egui::pos2(rect.left() + space::SM, img.bottom() + space::SM),
        egui::pos2(rect.right() - space::SM, rect.bottom() - space::SM),
    );
    // A child ui, not a scope: a scope would advance the wrapped row's cursor and stagger the cards.
    let mut tui = ui.new_child(egui::UiBuilder::new().max_rect(text));
    tui.spacing_mut().item_spacing.y = space::XXS;
    // two lines before the cut: a long family name stays readable in the grid
    widgets::wrapped_label(&mut tui, &family_label(cat, &e.fam.name), th.font(Role::Small), s.text_primary, 2);
    widgets::elided_label(&mut tui, &category_label(cat, e.fam.category.name()), th.font(Role::Small), s.text_secondary);
    if resp.dragged() {
        ghost(ui.ctx(), th, &family_label(cat, &e.fam.name));
    }
    resp.on_hover_text(card_tip(cat, &e.fam))
}

/// Label under the pointer while a card is dragged, on the menu layer above every view.
pub(super) fn ghost(ctx: &egui::Context, th: &Theme, text: &str) {
    let Some(at) = ctx.pointer_hover_pos() else { return };
    let layer = egui::LayerId::new(ddc_ui::z::Z::Menu.order(), egui::Id::new("c.lib.ghost"));
    let p = ctx.layer_painter(layer);
    let s = th.sem();
    let g = p.layout_no_wrap(text.to_owned(), th.font(Role::Small), s.text_primary);
    let pad = egui::vec2(space::SM, space::SM);
    let r = egui::Rect::from_min_size(at + egui::vec2(space::MD, space::MD), g.size() + pad * 2.0);
    p.rect(r, th.radius("lg"), s.bg_elevated, egui::Stroke::new(stroke::HAIRLINE, s.border_strong), egui::StrokeKind::Inside);
    p.galley(r.min + pad, g, s.text_primary);
}

/// RGBA thumbnail of type `ty` (else the first) of `f`; None when it builds no body.
pub fn type_rgba(f: &Family, ty: Option<&str>, size: u32) -> Option<Vec<u8>> {
    let tv = f
        .types
        .iter()
        .find(|t| Some(t.name.as_str()) == ty)
        .or(f.types.first())
        .map(|t| t.values.clone())
        .unwrap_or_default();
    crate::fam_pick::colored_rgba(f, &tv, size)
}

type Thumbs = HashMap<(u64, u32), Option<egui::TextureHandle>>;

/// Cached texture of `key` (family hash, size); a new one is rendered while `budget` lasts,
/// the rest on the next frames. Nothing to draw: a sunken square.
fn paint_thumb(
    ui: &egui::Ui,
    th: &Theme,
    key: (u64, u32),
    rect: egui::Rect,
    budget: &mut usize,
    make: impl FnOnce() -> Option<Vec<u8>>,
) {
    let ctx = ui.ctx();
    let id = egui::Id::new("c.lib.thumbs");
    let mut tex = ctx.data_mut(|d| d.get_temp_mut_or_default::<Thumbs>(id).get(&key).cloned());
    if tex.is_none() && *budget > 0 {
        *budget -= 1;
        let n = thumb::clamp_size(key.1) as usize;
        let t = make().map(|px| {
            let img = egui::ColorImage::from_rgba_unmultiplied([n, n], &px);
            ctx.load_texture(format!("c.lib.thumb.{:x}.{}", key.0, key.1), img, egui::TextureOptions::LINEAR)
        });
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Thumbs>(id).insert(key, t.clone()));
        tex = Some(t);
    } else if tex.is_none() {
        ctx.request_repaint();
    }
    match tex.flatten() {
        Some(t) => {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(t.id(), rect, uv, egui::Color32::WHITE); // design-lint: data (identity image tint)
        }
        None => {
            ui.painter().rect_filled(rect, th.radius("lg"), th.sem().bg_sunken);
        }
    }
}

/// The user library is empty: make a family, or open the folder families are put in.
fn empty_user(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &mut Library) {
    let (title, hint) = (cat.t("complib.user_empty"), cat.t("complib.user_empty_hint"));
    if crate::web_library::active() {
        let hint = cat.t("family_keep.browser");
        lib.from_file |= library_ai::empty(ui, th, cat, &title, &hint, &lib.query, &cat.t("ux_library.from_file"));
        return;
    }
    if library_ai::empty(ui, th, cat, &title, &hint, &lib.query, &cat.t("complib.open_folder")) {
        lib.open_dir = true;
    }
}

/// Nothing to list: make what was searched for; else load a family or reset the search.
fn empty_list(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, lib: &mut Library) {
    let act = empty_action(&lib.query);
    let key = match act {
        EmptyAction::LoadFamily => "empty.library.load",
        EmptyAction::ResetSearch => "empty.library.action",
    };
    let (title, hint) = (cat.t("empty.library.title"), format!("{}. {}", cat.t("empty.library.hint").trim_end_matches('.'), cat.t("library_ai.empty_hint")));
    if library_ai::empty(ui, th, cat, &title, &hint, &lib.query, &cat.t(key)) {
        match act {
            EmptyAction::LoadFamily => lib.cmd = Some("file.import"),
            EmptyAction::ResetSearch => lib.query.clear(),
        }
    }
}

/// Format readiness as a badge: text and tone.
pub(super) fn ready_badge(cat: &Catalog, r: Ready) -> (String, Tone) {
    match r {
        Ready::Full => (cat.t("complib.ready.full"), Tone::Success),
        Ready::Body => (cat.t("complib.ready.body"), Tone::Accent),
        Ready::No => (cat.t("complib.ready.no"), Tone::Danger),
    }
}

/// Value of parameter `name` in type `ty`, else its default.
pub(super) fn value_of<'a>(f: &'a Family, ty: Option<&str>, name: &str, default: &'a Value) -> &'a Value {
    f.types
        .iter()
        .find(|t| Some(t.name.as_str()) == ty)
        .or(f.types.first())
        .and_then(|t| t.values.iter().find(|v| v.0 == name).map(|v| &v.1))
        .unwrap_or(default)
}

/// Right pane: the card of the picked family (see `library_card`).
fn details(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, entries: &[Entry], picked: Option<&Entry>, lib: &mut Library) {
    let Some(e) = picked else {
        kit::empty_note(ui, cat.t("type_dialog.library.pick_a_family"), None);
        return;
    };
    if lib.kept.is_some() && lib.import.is_none() && e.source != crate::complib::Source::Builtin {
        // a low window: the block takes at most this much and scrolls inside
        let most = ui.available_height() * 0.6;
        egui::TopBottomPanel::bottom("c.lib.kept")
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("c.lib.kept.scroll")
                    .max_height(most)
                    .min_scrolled_height(most)
                    .auto_shrink([false, true])
                    .kit_show(ui, |ui| library_card::kept(ui, th, cat, e, lib));
            });
    }
    egui::ScrollArea::vertical()
        .id_salt("c.lib.details")
        .auto_shrink([false, false])
        .kit_show(ui, |ui| library_card::show(ui, th, cat, entries, e, lib));
}

/// States of the window drawn by `layout_probe`.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Case {
    /// Nothing picked.
    Fresh,
    /// A built-in family picked.
    Picked,
    /// A picked family with a very long name, already in the project.
    Long,
    /// A query that matches nothing.
    NoMatch,
    /// A family file picked and checked: its preview.
    Preview,
    /// A family file refused: the reason.
    Refused,
    /// A family file being read: its stage and Cancel.
    Loading,
    /// A family picked, the card in the Simple mode.
    Simple,
    /// A family picked, the card in the Advanced mode with every module open.
    Advanced,
    /// As `Advanced`, the family carrying one recipe.
    Recipes,
    /// A family with recipes picked, the card in the Simple mode: the quantities and cost strip.
    Strip,
}

/// Length of the long family name of `Case::Long`.
#[cfg(test)]
pub(crate) const LONG_NAME: usize = 90;

/// What one headless frame of the window drew.
#[cfg(test)]
pub(crate) struct Shot {
    pub probe: crate::layout_contract::Probe,
    /// List column, details column, footer row.
    pub rects: Option<[egui::Rect; 3]>,
    pub long_name: String,
}

/// The window drawn headless in an explicit language, for the layout contract and its tests.
#[cfg(test)]
pub(crate) fn layout_probe(key: &str, ru: bool, case: Case) -> Shot {
    use ddc_ui::{Density, Lang, Mode};
    let cat = Catalog::new(crate::flag_lang(ru));
    let m = ddc_model::Model::open(":memory:").expect("model");
    let (mut entries, _) = crate::complib::gather(&m, None);
    let long_name: String = "Very long family name "
        .repeat(6)
        .chars()
        .take(LONG_NAME)
        .collect();
    let mut lib = Library::default();
    match case {
        Case::Fresh => {}
        Case::Picked => lib.pick = Some(entries[1].fam.name.clone()),
        Case::Long => {
            entries[0].fam.name = long_name.clone();
            entries[0].in_project = true;
            lib.pick = Some(long_name.clone());
        }
        Case::NoMatch => lib.query = "zzzz".into(),
        Case::Preview => {
            let got = Ok(vec![entries[2].clone()]);
            lib.import = Some(Import { file: "crate.fam".into(), got });
        }
        Case::Refused => {
            let got = Err(refusal_text(&cat, "bad.fam", &FileRefusal::Empty));
            lib.import = Some(Import { file: "bad.fam".into(), got });
        }
        Case::Loading => {
            let step = crate::complib::FileStep { stage: 1, done: 2, total: 5 };
            lib.loading = Some(Loading { file: "crate.fam".into(), step });
        }
        Case::Strip => lib.pick = Some("Washbasin".into()),
        Case::Simple | Case::Advanced | Case::Recipes => {
            if case == Case::Recipes {
                let d = format!("{}\nrecipe \"In stone\" default\n  qty_basis area(Width * Height)\n  norm labour 0.5 h/m2\n", entries[1].def);
                entries[1].def = d.into();
            }
            lib.pick = Some(entries[1].fam.name.clone());
        }
    }
    let mut th = Theme::new(Mode::Dark, Density::Compact);
    let rects = std::cell::Cell::new(None);
    let mut edit = None;
    let probe = crate::layout_contract::probe(key, |ctx| {
        let _ = th.apply(ctx);
        let adv = matches!(case, Case::Advanced | Case::Recipes);
        library_card::set_mode(ctx, if adv { library_card::Mode::Advanced } else { library_card::Mode::Simple });
        for m in library_card::Module::ALL {
            library_card::set_module_open(ctx, m, adv);
        }
        show(ctx, &th, &cat, &entries, &mut lib, &mut edit);
        rects.set(ctx.data(|d| d.get_temp::<[egui::Rect; 3]>(egui::Id::new("ux63a.rects"))));
    });
    Shot { probe, rects: rects.get(), long_name }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filtered(entries: &[Entry], lib: &Library) -> Vec<usize> {
        super::filtered(crate::catalog(), entries, lib)
    }

    fn source_hits(entries: &[Entry], source: Source, query: &str) -> usize {
        super::source_hits(crate::catalog(), entries, source, query)
    }
    use ddc_ui::Lang;
    use egui::accesskit::Role as Ak;

    const CASES: [Case; 4] = [Case::Fresh, Case::Picked, Case::Long, Case::NoMatch];

    #[test]
    fn a_file_under_preview_owns_the_details_pane_and_a_refused_one_does_not() {
        use ddc_ui::{Density, Mode};
        let cat = catalog(false);
        let m = ddc_model::Model::open(":memory:").unwrap();
        let (entries, _) = crate::complib::gather(&m, None);
        let mut imported = entries[2].clone();
        imported.fam.name = "Zq Imported".into();
        let drawn = |got: Result<Vec<Entry>, String>| {
            let mut lib = Library::default();
            lib.pick = Some(entries[1].fam.name.clone());
            lib.import = Some(Import { file: "part.stp".into(), got });
            let mut th = Theme::new(Mode::Dark, Density::Compact);
            let mut edit = None;
            crate::layout_contract::probe("lib-import-details", |ctx| {
                let _ = th.apply(ctx);
                show(ctx, &th, &cat, &entries, &mut lib, &mut edit);
            })
        };
        // the card title is the family label alone: the preview bar words it inside a longer line
        let title = family_label(&cat, "Zq Imported");
        let own = |p: &crate::layout_contract::Probe| p.text.iter().any(|t| *t == title);
        assert!(own(&drawn(Ok(vec![imported.clone(), entries[3].clone()]))), "the first imported family fills the pane");
        assert!(!own(&drawn(Err("no".into()))), "a refused file shows nothing of its own");
        let held = Library { import: Some(Import { file: "p.stp".into(), got: Ok(vec![imported.clone(), entries[3].clone()]) }), ..Library::default() };
        assert_eq!(imported_first(&held).map(|e| e.fam.name), Some("Zq Imported".to_string()));
    }

    fn cyr(s: &str) -> bool {
        s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
    }

    fn catalog(ru: bool) -> Catalog {
        Catalog::new(crate::flag_lang(ru))
    }

    fn button(p: &crate::layout_contract::Probe, label: &str) -> egui::Rect {
        p.controls
            .iter()
            .find(|c| c.role == Ak::Button && c.label == label)
            .unwrap_or_else(|| panic!("no button {label:?} in {:?}", p.controls))
            .rect
    }

    #[test]
    fn production_code_uses_kit_widgets_only() {
        let src = include_str!("library_win.rs");
        let code = &src[..src.find("/// States of the window").unwrap()];
        for bad in [
            "egui::TextEdit",
            "egui::Grid",
            "selectable_label",
            ".button(",
            ".size([",
            "tr_str",
            "ru: bool",
            "ui_is_ru",
            "ui_lang_now",
        ] {
            assert!(!code.contains(bad), "library_win.rs still has {bad}");
        }
        for (i, l) in code.lines().enumerate() {
            let t = l.trim_start();
            if t.starts_with("//") {
                continue;
            }
            if let Some(at) = l.find("add_space(") {
                let first = l[at + "add_space(".len()..].chars().next().unwrap_or('x');
                assert!(!first.is_ascii_digit(), "line {}: literal spacing", i + 1);
            }
        }
    }

    #[test]
    fn every_case_keeps_the_layout_contract_in_both_languages() {
        for ru in [false, true] {
            for case in CASES {
                let shot = layout_probe("component_library", ru, case);
                let tag = format!("library {case:?} ru={ru}");
                crate::layout_contract::assert_contract(&tag, &shot.probe, false);
                let any = shot.probe.controls.iter().any(|c| cyr(&c.label));
                assert_eq!(any, ru, "{tag}: control labels follow the language");
            }
        }
    }

    #[test]
    fn long_name_is_cut_inside_the_list_column() {
        for ru in [false, true] {
            let shot = layout_probe("component_library", ru, Case::Long);
            assert_eq!(shot.long_name.chars().count(), LONG_NAME);
            let [list, details, _] = shot.rects.expect("frame noted its rects");
            assert!(list.right() < details.left(), "ru={ru}: {list:?} vs {details:?}");
            assert!(
                shot.probe.elided.iter().any(|t| t.trim() == shot.long_name),
                "ru={ru}: the long name is elided: {:?}",
                shot.probe.elided
            );
        }
    }

    #[test]
    fn footer_sits_at_the_dialog_bottom_and_does_not_move_with_the_pick() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let (load, params) = (
                cat.t("type_dialog.library.load_into_project"),
                cat.t("type_dialog.library.parameters"),
            );
            let mut loads = vec![];
            for case in [Case::Fresh, Case::Picked, Case::Long] {
                let shot = layout_probe("component_library", ru, case);
                let inner = shot.probe.inner.expect("window drawn");
                let [_, details, foot] = shot.rects.expect("rects");
                assert!(
                    (inner.bottom() - foot.bottom()).abs() < space::SM,
                    "ru={ru} {case:?}: footer {foot:?} window {inner:?}"
                );
                assert!(foot.top() > details.top(), "ru={ru} {case:?}: footer under the columns");
                let (l, q) = (button(&shot.probe, &load), button(&shot.probe, &params));
                assert!(l.right() > q.right(), "ru={ru} {case:?}: primary is the far right one");
                assert!((l.center().y - q.center().y).abs() < 1.0, "ru={ru} {case:?}: one row");
                loads.push(l);
            }
            for l in &loads[1..] {
                assert!((l.left() - loads[0].left()).abs() < 0.5, "ru={ru}: Load moved {loads:?}");
                assert!((l.bottom() - loads[0].bottom()).abs() < 0.5, "ru={ru}: Load moved {loads:?}");
            }
        }
    }

    fn shown(shot: &Shot, want: &str) -> bool {
        shot.probe.text.iter().any(|t| t == want || t.contains(want))
    }

    #[test]
    fn switching_the_mode_shows_and_hides_the_modules() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let simple = layout_probe("component_library", ru, Case::Simple);
            let adv = layout_probe("component_library", ru, Case::Advanced);
            for m in library_card::Module::ALL {
                let title = cat.t(match m {
                    library_card::Module::Types => "complib.card.mod_types",
                    library_card::Module::Works => "complib.card.mod_works",
                    library_card::Module::Classification => "complib.card.mod_class",
                    library_card::Module::Licence => "complib.card.mod_licence",
                    library_card::Module::Files => "complib.card.mod_files",
                    library_card::Module::Similar => "complib.card.mod_similar",
                })
                .to_uppercase();
                assert!(!shown(&simple, &title), "ru={ru}: Simple must hide {title}");
                assert!(shown(&adv, &title), "ru={ru}: Advanced must show {title}: {:?}", adv.probe.text);
            }
            // the same primary and secondary action in both modes, nothing else of the card
            for shot in [&simple, &adv] {
                button(&shot.probe, &cat.t("complib.card.insert"));
                button(&shot.probe, &cat.t("complib.card.download"));
            }
            // Classification of the Advanced mode names its three systems
            for k in ["DIN 276", "Uniclass"] {
                assert!(shown(&adv, k) && !shown(&simple, k), "ru={ru}: {k}");
            }
            crate::layout_contract::assert_contract(&format!("card simple ru={ru}"), &simple.probe, false);
            crate::layout_contract::assert_contract(&format!("card advanced ru={ru}"), &adv.probe, false);
        }
    }

    #[test]
    fn a_family_without_recipes_shows_a_clear_empty_state_and_one_with_recipes_lists_them() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let none = layout_probe("component_library", ru, Case::Advanced);
            assert!(shown(&none, &cat.t("complib.card.no_recipes")), "ru={ru}: {:?}", none.probe.text);
            let with = layout_probe("component_library", ru, Case::Recipes);
            assert!(!shown(&with, &cat.t("complib.card.no_recipes")));
            assert!(shown(&with, "In stone") && shown(&with, "area(Width * Height)"), "{:?}", with.probe.text);
        }
    }

    #[test]
    fn the_strip_shows_quantity_and_labour_of_a_family_with_recipes_in_both_languages() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let strip = layout_probe("component_library", ru, Case::Strip);
            for k in ["complib.card.strip_title", "complib.card.strip_qty", "complib.card.labour", "complib.card.strip_cost"] {
                assert!(shown(&strip, &cat.t(k)), "ru={ru}: {k} missing in {:?}", strip.probe.text);
            }
            button(&strip.probe, &cat.t("complib.card.insert"));
            crate::layout_contract::assert_contract(&format!("card strip ru={ru}"), &strip.probe, false);
        }
    }

    #[test]
    fn mode_and_open_modules_are_remembered() {
        use library_card::{Mode, Module};
        let ctx = egui::Context::default();
        assert_eq!(library_card::mode(&ctx), Mode::Simple);
        assert!(library_card::modules_for(Mode::Simple).is_empty());
        assert_eq!(library_card::modules_for(Mode::Advanced), &Module::ALL);
        assert!(library_card::module_open(&ctx, Module::Types));
        assert!(!library_card::module_open(&ctx, Module::Works));
        library_card::set_mode(&ctx, Mode::Advanced);
        library_card::set_module_open(&ctx, Module::Works, true);
        library_card::set_module_open(&ctx, Module::Types, false);
        assert_eq!(library_card::mode(&ctx), Mode::Advanced);
        assert!(library_card::module_open(&ctx, Module::Works) && !library_card::module_open(&ctx, Module::Types));
    }

    #[test]
    fn a_type_change_changes_the_preview_and_the_size_fact() {
        let es = entries();
        let mut changed = 0;
        for e in &es {
            let names: Vec<&str> = e.fam.types.iter().map(|t| t.name.as_str()).collect();
            let (Some(a), Some(b)) = (names.first().copied(), names.get(1).copied()) else { continue };
            assert_ne!(library_card::preview_key(e, Some(a), 0.0), library_card::preview_key(e, Some(b), 0.0));
            let (pa, pb) = (library_card::preview_rgba(&e.fam, Some(a), 0.0, 64), library_card::preview_rgba(&e.fam, Some(b), 0.0, 64));
            if pa.is_some() && pa != pb {
                changed += 1;
            }
        }
        assert!(changed > 0, "no built-in family draws another picture for another type");
        let e = es
            .iter()
            .find(|e| {
                let t = &e.fam.types;
                t.len() > 1
                    && library_card::size_fact(&e.fam, Some(&t[0].name)) != library_card::size_fact(&e.fam, Some(&t[1].name))
            })
            .expect("a family whose types differ in size");
        let t = &e.fam.types;
        let (a, b) = (library_card::size_fact(&e.fam, Some(&t[0].name)), library_card::size_fact(&e.fam, Some(&t[1].name)));
        assert!(a.is_some() && b.is_some() && a != b, "{a:?} {b:?}");
    }

    #[test]
    fn the_finish_and_the_detail_level_of_the_preview_are_chosen_and_kept() {
        let ctx = egui::Context::default();
        assert_eq!((library_card::lod_index(&ctx), library_card::finish_index(&ctx)), (1, 0));
        library_card::set_lod_index(&ctx, 2);
        library_card::set_finish_index(&ctx, 3);
        assert_eq!((library_card::lod_index(&ctx), library_card::finish_index(&ctx)), (2, 3));
        library_card::set_lod_index(&ctx, 99);
        library_card::set_finish_index(&ctx, 99);
        assert_eq!(library_card::lod_index(&ctx), library_card::LODS.len() - 1);
        assert_eq!(library_card::finish_index(&ctx), library_card::FINISHES.len() - 1);
        let es = entries();
        let e = es
            .iter()
            .find(|e| library_card::type_mesh(&e.fam, None).is_some())
            .expect("a family with a body");
        let m = library_card::type_mesh_at(&e.fam, None, library_card::LODS[0]).expect("coarse body");
        let a = ddc_geom::component::thumb::render_view(&m, 64, library_card::FINISHES[0], 0.0);
        let b = ddc_geom::component::thumb::render_view(&m, 64, library_card::FINISHES[1], 0.0);
        assert_ne!(a, b, "another finish draws another picture");
    }

    #[test]
    fn similar_families_share_the_category_and_leave_out_the_picked_one() {
        let es = entries();
        let mut found = 0;
        for e in &es {
            let sim = library_card::similar(&es, e);
            assert!(sim.len() <= library_card::SIMILAR_MAX);
            for &i in &sim {
                assert_eq!(es[i].fam.category, e.fam.category);
                assert!(!(es[i].source == e.source && es[i].fam.name == e.fam.name));
            }
            found += usize::from(!sim.is_empty());
        }
        assert!(found > 0, "no built-in family has a similar one");
    }

    #[test]
    fn turning_the_preview_changes_the_picture_by_whole_steps() {
        let es = entries();
        let e = es.iter().find(|e| library_card::type_mesh(&e.fam, None).is_some()).expect("a family with a body");
        let ty = e.fam.types.first().map(|t| t.name.as_str());
        assert_ne!(library_card::preview_key(e, ty, 0.0), library_card::preview_key(e, ty, library_card::TURN));
        assert_eq!(library_card::preview_key(e, ty, 0.0), library_card::preview_key(e, ty, 1.0), "a small drag redraws nothing");
        let (a, b) = (library_card::preview_rgba(&e.fam, ty, 0.0, 64), library_card::preview_rgba(&e.fam, ty, library_card::TURN, 64));
        assert!(a.is_some() && a != b, "a quarter turn draws another picture");
        let ctx = egui::Context::default();
        library_card::set_yaw(&ctx, -90.0);
        assert_eq!(library_card::yaw(&ctx), 270.0);
    }

    #[test]
    fn the_card_names_three_facts_in_the_window_language() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let shot = layout_probe("component_library", ru, Case::Simple);
            let es = entries();
            let f = &es[1].fam;
            let facts = library_card::facts(&cat, f, None);
            for (k, v) in &facts {
                assert!(shown(&shot, &cat.t(k)), "ru={ru}: label {k}");
                assert!(!v.is_empty() && !v.contains("complib."), "{k}: {v}");
            }
        }
    }

    #[test]
    fn empty_search_offers_to_reset_in_the_language_of_the_window() {
        for ru in [false, true] {
            let shot = layout_probe("component_library", ru, Case::NoMatch);
            let want = catalog(ru).t("empty.library.action");
            button(&shot.probe, &want);
        }
    }

    #[test]
    fn labels_follow_the_catalog_language() {
        let (en, ru) = (catalog(false), catalog(true));
        for h in [Hosting::None, Hosting::Wall, Hosting::Floor, Hosting::Ceiling, Hosting::Face] {
            let (a, b) = (host_label(&en, h), host_label(&ru, h));
            assert!(!cyr(&a) && cyr(&b), "{h:?}: {a:?} {b:?}");
        }
        for c in ddc_geom::component::Category::ALL {
            let (a, b) = (category_label(&en, c.name()), category_label(&ru, c.name()));
            assert!(a != c.name() && !cyr(&a) && cyr(&b), "{c:?}: {a:?} {b:?}");
        }
        for f in ddc_model::library().unwrap() {
            let (a, b) = (ifc_label(&en, &f.ifc.0), ifc_label(&ru, &f.ifc.0));
            assert!(a != f.ifc.0 && !cyr(&a) && cyr(&b), "{}: {a:?} {b:?}", f.ifc.0);
        }
        assert_eq!(ifc_label(&ru, "IfcUnknownThing"), "IfcUnknownThing");
    }

    #[test]
    fn new_strings_exist_in_both_languages() {
        let (en, ru) = (catalog(false), catalog(true));
        let keys = |c: &Catalog, l: Lang| -> Vec<String> {
            c.table(l).keys().filter(|k| k.starts_with("library.")).cloned().collect()
        };
        let (ke, kr) = (keys(&en, Lang::En), keys(&ru, Lang::Ru));
        assert_eq!(ke, kr);
        assert!(ke.len() >= 20, "{ke:?}");
        for k in ke {
            let (a, b) = (en.t(&k), ru.t(&k));
            assert!(!a.is_empty() && !b.is_empty() && a != k && b != k, "{k}");
            if k != "library.formula_mark" {
                assert!(!cyr(&a) && cyr(&b), "{k}: {a:?} {b:?}");
            }
        }
    }

    fn entries() -> Vec<Entry> {
        let m = ddc_model::Model::open(":memory:").unwrap();
        crate::complib::gather(&m, None).0
    }

    fn esc_frame(ctx: &egui::Context, cat: &Catalog, fams: &[Entry], lib: &mut Library, esc: bool) -> bool {
        let events = if esc {
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]
        } else {
            vec![]
        };
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            ..Default::default()
        };
        let mut th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let mut keep = true;
        let mut edit = None;
        let _ = ctx.run(raw, |ctx| {
            let _ = th.apply(ctx);
            keep = show(ctx, &th, cat, fams, lib, &mut edit);
        });
        keep
    }

    #[test]
    fn escape_clears_the_search_and_keeps_the_window() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let fams = entries();
            let ctx = egui::Context::default();
            ddc_ui::theme::install_fonts(&ctx);
            let _ = ctx.run(Default::default(), |_| {});
            let mut lib = Library { query: "tab".into(), ..Default::default() };
            // the window's first frames only measure it: focus is asked once it is on screen
            for _ in 0..2 {
                assert!(esc_frame(&ctx, &cat, &fams, &mut lib, false));
            }
            ctx.memory_mut(|m| m.request_focus(search_id()));
            for _ in 0..3 {
                assert!(esc_frame(&ctx, &cat, &fams, &mut lib, false));
            }
            assert!(ctx.memory(|m| m.has_focus(search_id())), "ru={ru}: focused");
            assert!(esc_frame(&ctx, &cat, &fams, &mut lib, true), "ru={ru}: window stays");
            assert!(lib.query.is_empty(), "ru={ru}: Esc clears");
            assert!(ctx.memory(|m| m.has_focus(search_id())), "ru={ru}: focus kept");
        }
    }

    #[test]
    fn a_family_file_is_offered_previewed_and_refused_in_the_window_language() {
        for ru in [false, true] {
            let cat = catalog(ru);
            let shot = layout_probe("component_library", ru, Case::Fresh);
            button(&shot.probe, &cat.t("ux_library.from_file"));
            for case in [Case::Preview, Case::Refused, Case::Loading] {
                let shot = layout_probe("component_library", ru, case);
                let tag = format!("library {case:?} ru={ru}");
                crate::layout_contract::assert_contract(&tag, &shot.probe, false);
                button(&shot.probe, &cat.t("ux_library.cancel"));
                let add = shot.probe.controls.iter().any(|c| c.label == cat.t("ux_library.add"));
                assert_eq!(add, case == Case::Preview, "{tag}: Add only for a checked file");
                let file = if case == Case::Refused { "bad.fam" } else { "crate.fam" };
                assert!(shot.probe.text.iter().any(|t| t.contains(file)), "{tag}: {:?}", shot.probe.text);
            }
        }
        let cat = catalog(false);
        for r in [
            FileRefusal::Read("x".into()),
            FileRefusal::TooBig,
            FileRefusal::Empty,
            FileRefusal::Bad("3:1: bad".into()),
            FileRefusal::Exists("Crate".into()),
            FileRefusal::Write("x".into()),
        ] {
            let t = refusal_text(&cat, "a.fam", &r);
            assert!(!t.contains("ux_library.") && !t.contains('{'), "{r:?}: {t}");
        }
    }

    #[test]
    fn empty_action_per_query_state() {
        assert_eq!(empty_action(""), EmptyAction::LoadFamily);
        assert_eq!(empty_action("  "), EmptyAction::LoadFamily);
        assert_eq!(empty_action("door"), EmptyAction::ResetSearch);
    }

    #[test]
    fn search_groups_by_category() {
        let fams = ddc_model::library().unwrap();
        let all = grouped(&fams, "");
        assert_eq!(all.iter().map(|g| g.1.len()).sum::<usize>(), fams.len());
        let t = grouped(&fams, "tab");
        assert!(t
            .iter()
            .flat_map(|g| &g.1)
            .any(|&i| fams[i].name == "Table"));
        assert!(grouped(&fams, "zzzz").is_empty());
        let f = grouped(&fams, "furniture");
        assert!(!f.is_empty() && f.iter().all(|g| g.0 == "furniture"));
    }

    #[test]
    fn filter_keeps_the_source_and_finds_by_class_type_and_parameter() {
        let es = entries();
        let mut lib = Library::default();
        let all = filtered(&es, &lib);
        assert!(!all.is_empty() && all.iter().all(|&i| es[i].source == Source::Builtin));
        lib.source = Source::Project;
        assert!(filtered(&es, &lib).is_empty(), "an empty project lists nothing");
        lib.source = Source::Builtin;
        lib.query = crate::tr_lang(false, "library.cat.air_terminal", &[]);
        assert!(!filtered(&es, &lib).is_empty(), "the category by the name on screen");
        lib.query = "ifclightfixture".into();
        let lights = filtered(&es, &lib);
        assert!(!lights.is_empty() && lights.iter().all(|&i| es[i].fam.ifc.0 == "IfcLightFixture"));
        let table = es.iter().find(|e| e.fam.name == "Table").unwrap();
        let p = &table.fam.params[0].name;
        lib.query = p.to_uppercase();
        assert!(filtered(&es, &lib).iter().any(|&i| es[i].fam.name == "Table"), "by parameter {p}");
        lib.query.clear();
        lib.category = Some("furniture".into());
        let f = filtered(&es, &lib);
        assert!(!f.is_empty() && f.iter().all(|&i| es[i].fam.category.name() == "furniture"));
    }

    #[test]
    fn pick_carries_the_type_and_the_definition_of_a_family_not_in_the_project() {
        let es = entries();
        let e = es.iter().find(|e| e.fam.types.len() > 1).expect("a family with two types");
        let second = e.fam.types[1].name.clone();
        let p = pick_of(e, Some(&second)).unwrap();
        assert_eq!((p.family.as_str(), p.ty.as_str()), (e.fam.name.as_str(), second.as_str()));
        assert_eq!(p.def.as_deref(), Some(&*e.def));
        assert_eq!(pick_of(e, Some("no such")).unwrap().ty, e.fam.types[0].name);
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        m.load_family(&e.def).unwrap();
        let (es2, _) = crate::complib::gather(&m, None);
        let own = es2
            .iter()
            .find(|x| x.source == Source::Project && x.fam.name == e.fam.name)
            .unwrap();
        assert!(own.in_project && !own.edited);
        assert_eq!(pick_of(own, None).unwrap().def, None, "the project has it already");
    }

    #[test]
    fn a_card_shows_a_thread_at_its_usual_level() {
        let f = Family::parse("family Rod\nsweep Rod poly(4mm, 0, 5mm, 1mm, 4mm, 2mm) helix(2mm) z(0, 40mm) core(4mm)\n").unwrap();
        let n = |lod| library_card::type_mesh_at(&f, None, lod).unwrap().triangles.len();
        assert!(n(ddc_geom::component::Lod::Medium) > 1000 && n(ddc_geom::component::Lod::Coarse) < 300);
        let fine = library_card::type_mesh_at(&f, None, ddc_geom::component::Lod::Fine).unwrap();
        let r = f.resolve(&[], &[]).unwrap();
        let body = f.build_view(&r, ddc_geom::component::Lod::Fine).unwrap().0;
        assert_eq!(body.mesh.triangles.len(), fine.triangles.len());
        assert!(type_rgba(&f, None, THUMB) == crate::fam_pick::paint_built(&f, &body, THUMB));
    }

    #[test]
    fn cards_are_named_with_their_type_count_and_thumbnails_render() {
        for ru in [false, true] {
            let shot = layout_probe("component_library", ru, Case::Fresh);
            let cat = catalog(ru);
            let es = entries();
            let want = card_label(&cat, &es[filtered(&es, &Library::default())[0]].fam);
            assert!(shot.probe.controls.iter().any(|c| c.label == want), "ru={ru}: card {want:?}");
        }
        let es = entries();
        let lit = es.iter().filter(|e| type_rgba(&e.fam, None, THUMB).is_some()).count();
        assert_eq!(lit, es.len(), "every built-in family draws a thumbnail");
        let px = type_rgba(&es[0].fam, None, THUMB).unwrap();
        assert_eq!(px.len(), (THUMB * THUMB * 4) as usize);
        assert!(px.chunks(4).any(|p| p[3] > 0), "not blank");
    }

    #[test]
    fn builtin_family_names_are_english_in_en_and_russian_in_ru() {
        let (en, ru) = (catalog(false), catalog(true));
        let es = entries();
        let builtin: Vec<&Entry> = es.iter().filter(|e| e.source == Source::Builtin).collect();
        assert!(builtin.len() >= 40);
        for e in builtin {
            let n = &e.fam.name;
            assert_eq!(family_label(&en, n), *n, "en shows the family name as is");
            let r = family_label(&ru, n);
            assert!(cyr(&r), "{n}: no Russian name, got {r:?}");
        }
        assert_eq!(family_label(&ru, "My Custom Crate"), "My Custom Crate", "user families keep their name");
    }

    #[test]
    fn every_card_has_the_same_size_and_a_tooltip_text() {
        let es = entries();
        let shot = layout_probe("component_library", false, Case::Fresh);
        let cat = catalog(false);
        let sizes: Vec<egui::Vec2> = es
            .iter()
            .filter_map(|e| shot.probe.controls.iter().find(|c| c.label == card_label(&cat, &e.fam)))
            .map(|c| c.rect.size())
            .collect();
        assert!(sizes.len() >= 3, "{} cards on screen", sizes.len());
        assert!(sizes.iter().all(|s| *s == egui::vec2(CARD_W, CARD_H)), "{sizes:?}");
        for ru in [false, true] {
            let c = catalog(ru);
            for e in &es {
                let tip = card_tip(&c, &e.fam);
                assert!(tip.contains(&family_label(&c, &e.fam.name)) && !tip.contains("{"), "{tip}");
            }
        }
    }

    #[test]
    fn the_search_takes_words_in_any_order_and_counts_every_source() {
        let mut es = entries();
        let mut mine = es[0].clone();
        mine.source = Source::User;
        mine.fam.name = "Garden bench 1200".into();
        es.push(mine);
        let mut lib = Library { query: "1200 bench".into(), source: Source::User, ..Default::default() };
        assert_eq!(filtered(&es, &lib), [es.len() - 1]);
        assert_eq!(source_hits(&es, Source::User, &lib.query), 1);
        assert_eq!(source_hits(&es, Source::Builtin, &lib.query), 0);
        lib.query = "1200 nothing".into();
        assert!(filtered(&es, &lib).is_empty());
        assert_eq!(source_hits(&es, Source::Builtin, ""), es.iter().filter(|e| e.source == Source::Builtin).count());
    }

    #[test]
    fn the_star_of_a_card_keeps_the_family_among_the_favourites() {
        let (cat, es) = (catalog(false), entries());
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut lib = Library::default();
        for _ in 0..3 {
            esc_frame(&ctx, &cat, &es, &mut lib, false);
        }
        let first = &es[filtered(&es, &lib)[0]];
        let label = card_label(&cat, &first.fam);
        let card = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("c.lib.card").with(&label))).expect("card drawn");
        let at = card.right_top() + egui::vec2(-16.0, 16.0);
        let ev = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let mut edit = None;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        for events in [vec![egui::Event::PointerMoved(at)], vec![ev(true), ev(false)], vec![]] {
            let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(raw, |ctx| {
                let _ = th.apply(ctx);
                show(ctx, &th, &cat, &es, &mut lib, &mut edit);
            });
        }
        assert_eq!(lib.marks.fav, [first.fam.name.clone()]);
        assert_eq!(lib.pick, None, "the star does not pick the card");
        lib.shelf = Some(Shelf::Favourites);
        let shown = filtered(&es, &lib);
        assert_eq!(shown.len(), 1);
        lib.pick = Some(first.fam.name.clone());
        assert_eq!(picked(&es, &lib).map(|e| e.fam.name.as_str()), Some(first.fam.name.as_str()));
    }

    /// One frame of the window; the middle of every painted text.
    fn texts(ctx: &egui::Context, cat: &Catalog, es: &[Entry], lib: &mut Library, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        let mut th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut edit = None;
        let out = ctx.run(raw, |ctx| {
            let _ = th.apply(ctx);
            show(ctx, &th, cat, es, lib, &mut edit);
        });
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
            _ => None,
        };
        out.shapes.iter().filter_map(text).collect()
    }

    fn click(ctx: &egui::Context, cat: &Catalog, es: &[Entry], lib: &mut Library, at: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![press(true)], vec![press(false)], vec![]] {
            texts(ctx, cat, es, lib, events);
        }
    }

    fn opened() -> (egui::Context, Catalog, Vec<Entry>) {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        (ctx, catalog(false), entries())
    }

    #[test]
    fn the_sources_count_what_the_typed_words_find() {
        let (ctx, cat, es) = opened();
        let mut lib = Library::default();
        let mut seen = vec![];
        for _ in 0..3 {
            seen = texts(&ctx, &cat, &es, &mut lib, vec![]);
        }
        let name = cat.t(Source::Builtin.key());
        let count = |seen: &[(String, egui::Pos2)]| {
            let at = seen.iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("{seen:?}")).1;
            let beside = seen.iter().filter(|t| (t.1.y - at.y).abs() < 6.0 && t.1.x > at.x);
            let numbers = beside.filter_map(|t| Some((t.1.x, t.0.parse::<usize>().ok()?)));
            numbers.min_by(|a, b| a.0.total_cmp(&b.0)).expect("a count beside the source").1
        };
        let all = source_hits(&es, Source::Builtin, "");
        assert_eq!(count(&seen), all);
        let hint = cat.t("type_dialog.library.search_families");
        let field = seen.iter().find(|t| t.0 == hint).expect("the search").1;
        click(&ctx, &cat, &es, &mut lib, field);
        for word in ["do", "or"] {
            texts(&ctx, &cat, &es, &mut lib, vec![egui::Event::Text(word.into())]);
            let seen = texts(&ctx, &cat, &es, &mut lib, vec![]);
            let want = source_hits(&es, Source::Builtin, &lib.query);
            assert!(want > 0 && want < all, "{:?}: {want}", lib.query);
            assert_eq!(count(&seen), want, "{:?}", lib.query);
        }
        assert_eq!(lib.query, "door");
    }

    #[test]
    fn a_click_on_recent_shows_the_families_placed_last() {
        let (ctx, cat, es) = opened();
        let used = [format!("{} : x", es[3].fam.name), format!("{} : x", es[0].fam.name)];
        let mut lib = Library { marks: Marks::read(&[], &used), ..Library::default() };
        let mut seen = vec![];
        for _ in 0..3 {
            seen = texts(&ctx, &cat, &es, &mut lib, vec![]);
        }
        let row = cat.t("fe.start.recent");
        let at = seen.iter().find(|t| t.0 == row).unwrap_or_else(|| panic!("{seen:?}")).1;
        click(&ctx, &cat, &es, &mut lib, at);
        assert_eq!(lib.shelf, Some(Shelf::Recent));
        assert_eq!(filtered(&es, &lib), [3, 0], "the last placed first");
    }

    #[test]
    fn a_click_on_a_card_opens_its_details_beside_the_cards() {
        let (ctx, cat, es) = opened();
        let mut lib = Library::default();
        for _ in 0..3 {
            texts(&ctx, &cat, &es, &mut lib, vec![]);
        }
        let list = || ctx.data(|d| d.get_temp::<[egui::Rect; 3]>(egui::Id::new("ux63a.rects"))).expect("rects")[0].width();
        let wide = list();
        let first = &es[filtered(&es, &lib)[0]];
        let label = card_label(&cat, &first.fam);
        let card = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new("c.lib.card").with(&label))).expect("card drawn");
        click(&ctx, &cat, &es, &mut lib, card.center());
        assert_eq!(lib.pick.as_deref(), Some(first.fam.name.as_str()));
        // the details wait for a second click: a second of frames
        for _ in 0..60 {
            texts(&ctx, &cat, &es, &mut lib, vec![]);
        }
        assert!(lib.details_open);
        assert!(wide > list() + DETAILS_W, "{wide} {}", list());
    }

    #[test]
    fn the_cards_have_the_whole_width_until_one_is_picked() {
        let list = |case| layout_probe("component_library", false, case).rects.expect("rects")[0].width();
        assert!(list(Case::Fresh) > list(Case::Picked) + DETAILS_W);
    }

    #[test]
    fn double_click_on_a_card_asks_to_place_its_first_type() {
        let (es, lib, _) = on_a_card(None, false);
        assert_eq!(lib.pick.as_deref(), Some(es.fam.name.as_str()));
        assert_eq!(lib.place, pick_of(&es, None));
    }

    #[test]
    fn a_card_places_the_size_chosen_in_the_details() {
        for drag in [false, true] {
            let (e, lib, dragged) = on_a_card(Some(1), drag);
            let want = pick_of(&e, Some(&e.fam.types[1].name));
            assert_ne!(want, pick_of(&e, None), "two sizes");
            assert_eq!(if drag { dragged } else { lib.place }, want, "drag {drag}");
        }
    }

    /// A double click on a card, or a drag of it, with size `ty` chosen before: the family of the
    /// card, the window's state and what the drag carries.
    fn on_a_card(ty: Option<usize>, drag: bool) -> (Entry, Library, Option<Pick>) {
        let cat = catalog(false);
        let es = entries();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut lib = Library::default();
        for _ in 0..3 {
            esc_frame(&ctx, &cat, &es, &mut lib, false);
        }
        let shown = filtered(&es, &lib);
        let i = shown.iter().find(|&&i| ty.is_none() || es[i].fam.types.len() > 1).expect("a family of two sizes");
        let first = &es[*i];
        if let Some(t) = ty {
            lib.pick = Some(first.fam.name.clone());
            lib.ty = Some(first.fam.types[t].name.clone());
            // the details open and the cards take their new places
            for _ in 0..3 {
                esc_frame(&ctx, &cat, &es, &mut lib, false);
            }
        }
        let label = card_label(&cat, &first.fam);
        let at = ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::new("c.lib.card").with(&label)))
            .expect("card drawn")
            .center();
        let ev = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let mut edit = None;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        let moved = |x: f32| egui::Event::PointerMoved(at + egui::vec2(x, 0.0));
        let steps = if drag {
            vec![vec![moved(0.0)], vec![ev(true)], vec![moved(20.0)], vec![moved(40.0)]]
        } else {
            vec![vec![moved(0.0)], vec![ev(true), ev(false)], vec![ev(true), ev(false)], vec![]]
        };
        for events in steps {
            let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(raw, |ctx| {
                let _ = th.apply(ctx);
                show(ctx, &th, &cat, &es, &mut lib, &mut edit);
            });
        }
        let dragged = egui::DragAndDrop::payload::<Pick>(&ctx).map(|p| (*p).clone());
        (first.clone(), lib, dragged)
    }
}
