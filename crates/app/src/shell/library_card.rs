// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Detail card of the component library: a live preview of the picked type that turns by drag,
//! the type picker, three key facts, Insert and Download. The "Advanced" mode adds collapsible
//! modules (types and parameters, works and resources, classification, licence and origin,
//! files, similar families). The preview has a detail level and a finish colour.
//! The mode and the open modules are remembered for the session.

use crate::off_why::Why as _;
use std::sync::Arc;

use super::library_win::{
    category_label, family_label, host_label, ifc_label, pick_list, pick_of, ready_badge, value_of, Library,
};
use crate::complib::{self, Entry, Source};
use crate::recipe_calc;
use crate::ui_kit as kit;
use ddc_geom::component::{classify, thumb, Family, Kind, Lod};
use ddc_geom::mesh::Mesh;
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::{self, Cell, Column, RowState, Table, Tone};
use ddc_ui::{Catalog, Theme};

/// Side of the live preview, the most it takes of the pane width.
const PREVIEW: u32 = 256;
/// Degrees of turn per dragged point, and the step the picture is redrawn at.
const DEG_PER_PT: f32 = 0.6;
const YAW_STEP: f32 = 5.0;
/// Degrees of the Turn button.
pub const TURN: f32 = 90.0;
/// Most families the "Similar families" module lists.
pub const SIMILAR_MAX: usize = 8;
const KIND_W: f32 = 84.0;
const MARK_W: f32 = 28.0;

/// "Simple" shows the name and what is needed to insert; "Advanced" adds the modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Simple,
    Advanced,
}

/// A module of the Advanced mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    Types,
    Works,
    Classification,
    Licence,
    Files,
    Similar,
}

impl Module {
    pub const ALL: [Module; 6] = [
        Module::Types,
        Module::Works,
        Module::Classification,
        Module::Licence,
        Module::Files,
        Module::Similar,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Module::Types => "c.lib.card.mod.types",
            Module::Works => "c.lib.card.mod.works",
            Module::Classification => "c.lib.card.mod.class",
            Module::Licence => "c.lib.card.mod.licence",
            Module::Files => "c.lib.card.mod.files",
            Module::Similar => "c.lib.card.mod.similar",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Module::Types => "complib.card.mod_types",
            Module::Works => "complib.card.mod_works",
            Module::Classification => "complib.card.mod_class",
            Module::Licence => "complib.card.mod_licence",
            Module::Files => "complib.card.mod_files",
            Module::Similar => "complib.card.mod_similar",
        }
    }
    /// Open when the person never touched it: the parameters only.
    fn open_by_default(self) -> bool {
        self == Module::Types
    }
}

/// Modules a mode shows.
pub fn modules_for(m: Mode) -> &'static [Module] {
    match m {
        Mode::Simple => &[],
        Mode::Advanced => &Module::ALL,
    }
}

fn mode_id() -> egui::Id {
    egui::Id::new("c.lib.card.mode")
}

pub fn mode(ctx: &egui::Context) -> Mode {
    if ctx.data_mut(|d| *d.get_persisted_mut_or(mode_id(), false)) {
        Mode::Advanced
    } else {
        Mode::Simple
    }
}

pub fn set_mode(ctx: &egui::Context, m: Mode) {
    ctx.data_mut(|d| d.insert_persisted(mode_id(), m == Mode::Advanced));
}

/// Whether a module is open (its state is the section state of the heading).
pub fn module_open(ctx: &egui::Context, m: Module) -> bool {
    ctx.data_mut(|d| *d.get_persisted_mut_or(kit::section_id(m.key()), m.open_by_default()))
}

pub fn set_module_open(ctx: &egui::Context, m: Module, on: bool) {
    ctx.data_mut(|d| d.insert_persisted(kit::section_id(m.key()), on));
}

fn yaw_id() -> egui::Id {
    egui::Id::new("c.lib.card.yaw")
}

/// Turn of the preview, degrees, kept for the session.
pub fn yaw(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(yaw_id())).unwrap_or(0.0)
}

pub fn set_yaw(ctx: &egui::Context, deg: f32) {
    ctx.data_mut(|d| d.insert_temp(yaw_id(), deg.rem_euclid(360.0)));
}

/// Detail levels of the preview, in the order of the selector.
pub const LODS: [Lod; 3] = [Lod::Coarse, Lod::Medium, Lod::Fine];
/// Finish colours of the preview (a look of the picture, not a material of the family).
pub const FINISHES: [[u8; 3]; 4] = [[176, 160, 140], [232, 232, 228], [150, 158, 168], [168, 120, 76]];

fn lod_id() -> egui::Id {
    egui::Id::new("c.lib.card.lod")
}

fn finish_id() -> egui::Id {
    egui::Id::new("c.lib.card.finish")
}

/// Index into `LODS` of the preview, the medium level when never chosen.
pub fn lod_index(ctx: &egui::Context) -> usize {
    ctx.data(|d| d.get_temp::<usize>(lod_id())).unwrap_or(1).min(LODS.len() - 1)
}

pub fn set_lod_index(ctx: &egui::Context, i: usize) {
    ctx.data_mut(|d| d.insert_temp(lod_id(), i.min(LODS.len() - 1)));
}

/// Index into `FINISHES` of the preview, the first when never chosen.
pub fn finish_index(ctx: &egui::Context) -> usize {
    ctx.data(|d| d.get_temp::<usize>(finish_id())).unwrap_or(0).min(FINISHES.len() - 1)
}

pub fn set_finish_index(ctx: &egui::Context, i: usize) {
    ctx.data_mut(|d| d.insert_temp(finish_id(), i.min(FINISHES.len() - 1)));
}

/// The turn the picture is drawn at: whole steps, so a drag redraws only now and then.
fn drawn_yaw(deg: f32) -> f64 {
    f64::from((deg / YAW_STEP).round() * YAW_STEP)
}

/// Mesh of type `ty` (else the first) of `f` at the medium level; None when it builds no body.
pub fn type_mesh(f: &Family, ty: Option<&str>) -> Option<Mesh> {
    type_mesh_at(f, ty, Lod::Medium)
}

/// As `type_mesh` at the level `lod`; medium, the usual one, shows a helix with its ridges.
pub fn type_mesh_at(f: &Family, ty: Option<&str>, lod: Lod) -> Option<Mesh> {
    let tv = f
        .types
        .iter()
        .find(|t| Some(t.name.as_str()) == ty)
        .or(f.types.first())
        .map(|t| t.values.clone())
        .unwrap_or_default();
    let r = f.resolve(&tv, &[]).ok()?;
    let mut b = f.build_screen(&r, lod).ok()?;
    if lod == Lod::Medium {
        b = f.pictured(&r, b);
    }
    (!b.mesh.triangles.is_empty()).then_some(b.mesh)
}

#[cfg(test)]
/// RGBA of the preview of type `ty` turned `yaw_deg`; None when the family builds no body.
pub fn preview_rgba(f: &Family, ty: Option<&str>, yaw_deg: f32, size: u32) -> Option<Vec<u8>> {
    let m = type_mesh(f, ty)?;
    Some(thumb::render_view(&m, size, [176, 160, 140], drawn_yaw(yaw_deg)))
}

/// What the preview shows, for a change check: the type and the turn step.
pub fn preview_key(e: &Entry, ty: Option<&str>, yaw_deg: f32) -> (u64, i32) {
    (e.type_hash(ty.unwrap_or("")), (drawn_yaw(yaw_deg) / f64::from(YAW_STEP)) as i32)
}

#[derive(Default, Clone)]
struct PreviewCache {
    mesh_key: Option<u64>,
    mesh_lod: usize,
    look: Option<(usize, usize)>,
    mesh: Option<Arc<Mesh>>,
    tex_key: Option<(u64, i32)>,
    tex: Option<egui::TextureHandle>,
}

/// The preview texture of the picked type at the current turn; the mesh is built once per type
/// and the picture redrawn only when the type or a whole step of turn changed.
fn preview_tex(ctx: &egui::Context, e: &Entry, ty: Option<&str>, yaw_deg: f32) -> Option<egui::TextureHandle> {
    let id = egui::Id::new("c.lib.card.preview");
    let mut c = ctx.data_mut(|d| d.get_temp_mut_or_default::<PreviewCache>(id).clone());
    let key = preview_key(e, ty, yaw_deg);
    let (lod, fin) = (lod_index(ctx), finish_index(ctx));
    if c.tex_key != Some(key) || c.look != Some((lod, fin)) {
        if c.mesh_key != Some(key.0) || c.mesh_lod != lod {
            c.mesh = type_mesh_at(&e.fam, ty, LODS[lod]).map(Arc::new);
            c.mesh_key = Some(key.0);
            c.mesh_lod = lod;
        }
        c.look = Some((lod, fin));
        c.tex = c.mesh.as_ref().map(|m| {
            let px = thumb::render_view(m, PREVIEW, FINISHES[fin], drawn_yaw(yaw_deg));
            let n = thumb::clamp_size(PREVIEW) as usize;
            let img = egui::ColorImage::from_rgba_unmultiplied([n, n], &px);
            ctx.load_texture("c.lib.card.preview", img, egui::TextureOptions::LINEAR)
        });
        c.tex_key = Some(key);
        ctx.data_mut(|d| d.insert_temp(id, c.clone()));
    }
    c.tex
}

/// Up to three plain length values of the type, "W × H × D".
pub fn size_fact(f: &Family, ty: Option<&str>) -> Option<String> {
    let v: Vec<String> = f
        .params
        .iter()
        .filter(|p| p.kind == Kind::Length && p.formula.is_none() && !p.instance)
        .take(3)
        .map(|p| super::param_editor::value_text(p.kind, value_of(f, ty, &p.name, &p.default)))
        .collect();
    (!v.is_empty()).then(|| v.join(" × "))
}

/// The three key facts of the Simple mode: (label key, text).
pub fn facts(cat: &Catalog, f: &Family, ty: Option<&str>) -> [(&'static str, String); 3] {
    let dash = || "-".to_string();
    [
        ("complib.card.fact_size", size_fact(f, ty).unwrap_or_else(dash)),
        ("complib.card.fact_ifc", ifc_label(cat, &f.ifc.0)),
        ("complib.card.fact_host", host_label(cat, f.hosting)),
    ]
}

/// Classification codes of the type as (system, code).
pub fn codes(f: &Family, ty: Option<&str>) -> Vec<(String, String)> {
    let tv = f
        .types
        .iter()
        .find(|t| Some(t.name.as_str()) == ty)
        .or(f.types.first())
        .map(|t| t.values.clone())
        .unwrap_or_default();
    f.resolve(&tv, &[]).map(|r| classify::type_codes(f, &r)).unwrap_or_default()
}

fn row(ui: &mut egui::Ui, th: &Theme, key: &str, val: &str) {
    ui.horizontal(|ui| {
        let w = ui.available_width() * 0.4;
        let h = th.font(Role::Body).size + space::XS;
        ui.allocate_ui_with_layout(egui::vec2(w, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_size(egui::vec2(w, h));
            kit::elided_weak(ui, key);
        });
        widgets::elided_label(ui, val, th.font(Role::Body), th.sem().text_primary);
    });
}

fn module_head(ui: &mut egui::Ui, cat: &Catalog, m: Module) -> bool {
    // seeds the first-use state: only the parameters start open
    let _ = module_open(ui.ctx(), m);
    kit::heading_keyed(ui, m.key(), &cat.t(m.title()), None)
}

fn types_module(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, f: &Family, ty: Option<&str>) {
    let ru = cat.lang == ddc_ui::Lang::Ru;
    let mark = cat.t("library.formula_mark");
    let tip = cat.t("library.formula_tip");
    let (c_name, c_val) = (cat.t("library.col_name"), cat.t("complib.value"));
    let cols = [
        Column::text(&c_name).sortable(false),
        Column::text(&c_val).fixed(KIND_W).sortable(false),
        Column::text(&mark).fixed(MARK_W).sortable(false),
    ];
    let mut sort = None;
    Table::new("c.lib.params", &cols, f.params.len()).show(
        ui,
        th,
        &mut sort,
        |_| RowState::Normal,
        |r, c| {
            let p = &f.params[r];
            match c {
                0 => Cell::text(f.label(&p.name).to_string()),
                1 => Cell::muted(super::param_editor::value_text(p.kind, value_of(f, ty, &p.name, &p.default)))
                    .with_tip(super::param_editor::kind_label_l(ru, p.kind)),
                _ if p.formula.is_some() => Cell::muted(mark.clone()).with_tip(tip.clone()),
                _ => Cell::text(""),
            }
        },
    );
}

fn works_module(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry) {
    let rs = complib::recipes(&e.def);
    if rs.is_empty() {
        let hint = cat.t("complib.card.no_recipes_hint");
        let sem = th.sem();
        widgets::wrapped_label(ui, &cat.t("complib.card.no_recipes"), th.font(Role::BodyStrong), sem.text_primary, 2);
        widgets::wrapped_label(ui, &hint, th.font(Role::Body), sem.text_secondary, 3);
        return;
    }
    for r in &rs {
        ui.horizontal_wrapped(|ui| {
            widgets::elided_label(ui, &r.name, th.font(Role::Body), th.sem().text_primary);
            if r.default {
                widgets::badge(ui, th, &cat.t("complib.card.recipe_default"), Tone::Accent);
            }
            let (word, tone) = match r.review {
                Some(_) => (cat.t("complib.card.reviewed"), Tone::Success),
                None => (cat.t("complib.card.not_reviewed"), Tone::Warning),
            };
            widgets::badge(ui, th, &word, tone);
        });
        if !r.qty_basis.is_empty() {
            row(ui, th, &cat.t("complib.card.qty_basis"), &r.qty_basis);
        }
        if let Some(h) = r.labour_h {
            row(ui, th, &cat.t("complib.card.labour"), &format!("{h} h"));
        }
        if let Some(h) = r.machine_h {
            row(ui, th, &cat.t("complib.card.machine"), &format!("{h} h"));
        }
        for w in &r.works {
            row(ui, th, &cat.t("complib.card.work"), w);
        }
        ui.add_space(space::SM);
    }
}

fn class_module(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, f: &Family, ty: Option<&str>) {
    let codes = codes(f, ty);
    let find = |sys: &str| {
        codes
            .iter()
            .find(|(s, _)| s.to_lowercase().starts_with(&sys.to_lowercase()))
            .map(|(_, c)| c.clone())
            .unwrap_or_else(|| cat.t("complib.card.not_given"))
    };
    row(ui, th, "DIN 276", &find("DIN276"));
    row(ui, th, "Uniclass", &find("Uniclass"));
    row(ui, th, &cat.t("complib.card.fact_ifc"), &format!("{} / {}", f.ifc.0, f.ifc.1));
    for (s, c) in codes
        .iter()
        .filter(|(s, _)| !s.to_lowercase().starts_with("din276") && !s.to_lowercase().starts_with("uniclass"))
    {
        row(ui, th, s, c);
    }
}

fn licence_module(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry) {
    let f = &e.fam;
    row(ui, th, &cat.t("complib.source"), &cat.t(e.source.key()));
    let lic = match e.source {
        Source::Builtin => cat.t("complib.card.licence_builtin"),
        _ => cat.t("complib.card.not_given"),
    };
    row(ui, th, &cat.t("complib.card.licence"), &lic);
    let ver = f.meta.version.as_ref().map_or_else(|| cat.t("complib.card.not_given"), |v| format!("{v}"));
    row(ui, th, &cat.t("complib.card.format"), &format!("ddcf {} · {ver}", f.meta.format));
    if let Some(u) = &f.meta.uid {
        row(ui, th, "uid", u);
    }
    if f.draft {
        widgets::badge(ui, th, &cat.t("complib.card.draft"), Tone::Warning);
    }
    ui.horizontal_wrapped(|ui| {
        for (fmt, r) in e.formats.list() {
            let (word, tone) = ready_badge(cat, r);
            widgets::badge(ui, th, fmt, tone).on_hover_text(cat.tf("complib.format_tip", &[("fmt", fmt), ("state", &word)]));
        }
    });
}

fn files_module(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry) {
    let kb = (e.def.len() as f64 / 1024.0).max(0.1);
    row(ui, th, &cat.t("complib.card.file_name"), &format!("{}.ddcf", e.fam.name));
    row(ui, th, &cat.t("complib.card.file_size"), &format!("{kb:.1} KB"));
    row(ui, th, &cat.t("complib.card.format"), &format!("ddcf {}", e.fam.meta.format));
    if let Some(p) = &e.path {
        row(ui, th, &cat.t("complib.card.file_path"), &p.display().to_string());
    }
}

/// Other families of the category of `e` (up to `SIMILAR_MAX`), as indices into `entries`.
pub fn similar(entries: &[Entry], e: &Entry) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, x)| x.fam.category == e.fam.category && !(x.source == e.source && x.fam.name == e.fam.name))
        .map(|(i, _)| i)
        .take(SIMILAR_MAX)
        .collect()
}

fn similar_module(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, entries: &[Entry], e: &Entry, lib: &mut Library) {
    let idx = similar(entries, e);
    if idx.is_empty() {
        kit::elided_weak(ui, &cat.t("complib.card.no_similar"));
        return;
    }
    let rows: Vec<(String, usize)> = idx
        .iter()
        .map(|&i| (family_label(cat, &entries[i].fam.name), entries[i].fam.types.len()))
        .collect();
    if let Some(r) = pick_list(ui, th, "c.lib.similar", &cat.t("library.col_name"), &rows, None) {
        let x = &entries[idx[r]];
        lib.open_source(x.source);
        lib.pick = Some(x.fam.name.clone());
        lib.ty = None;
    }
}

/// The picture with drag-to-turn and the Turn button.
pub(super) fn picture(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry, ty: Option<&str>) {
    let ctx = ui.ctx().clone();
    let side = ui.available_width().min(PREVIEW as f32);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), side), egui::Sense::click_and_drag());
    let img = egui::Rect::from_center_size(rect.center(), egui::vec2(side, side));
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        set_yaw(&ctx, yaw(&ctx) + dx * DEG_PER_PT);
    }
    if resp.double_clicked() {
        set_yaw(&ctx, 0.0);
    }
    let resp = resp.on_hover_text(cat.t("complib.card.turn_hint"));
    if resp.hovered() || resp.dragged() {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
    match preview_tex(&ctx, e, ty, yaw(&ctx)) {
        Some(t) => {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(t.id(), img, uv, egui::Color32::WHITE); // design-lint: data (identity image tint)
        }
        None => {
            ui.painter().rect_filled(img, th.radius("lg"), th.sem().bg_sunken);
        }
    }
    ui.horizontal(|ui| {
        if kit::secondary_button(ui, cat.t("complib.card.turn")).on_hover_text(cat.t("complib.card.turn_tip")).clicked() {
            set_yaw(&ctx, yaw(&ctx) + TURN);
        }
        kit::elided_weak(ui, &cat.t("complib.card.turn_hint"));
    });
}

/// The detail level and finish of the picture.
fn view_controls(ui: &mut egui::Ui, th: &Theme, cat: &Catalog) {
    let ctx = ui.ctx().clone();
    let names = [cat.t("complib.card.lod_coarse"), cat.t("complib.card.lod_medium"), cat.t("complib.card.lod_fine")];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = lod_index(&ctx);
    kit::elided_weak(ui, &cat.t("complib.card.lod"));
    if let Some(i) = widgets::tab_bar(ui, th, &names, &mut sel) {
        set_lod_index(&ctx, i);
    }
    let names = [
        cat.t("complib.card.finish_clay"),
        cat.t("complib.card.finish_white"),
        cat.t("complib.card.finish_steel"),
        cat.t("complib.card.finish_wood"),
    ];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = finish_index(&ctx);
    kit::elided_weak(ui, &cat.t("complib.card.finish"));
    if let Some(i) = widgets::tab_bar(ui, th, &names, &mut sel) {
        set_finish_index(&ctx, i);
    }
}

fn variant_id() -> egui::Id {
    egui::Id::new("c.lib.card.variant")
}

/// The recipe variant the strip shows, wrapped into the family's variants.
pub fn variant_index(ctx: &egui::Context, n: usize) -> usize {
    ctx.data(|d| d.get_temp::<usize>(variant_id())).unwrap_or(0) % n.max(1)
}

pub fn set_variant_index(ctx: &egui::Context, i: usize) {
    ctx.data_mut(|d| d.insert_temp(variant_id(), i));
}

/// Quantity, labour and cost of the family for the picked type, one recipe variant at a time.
/// Cost needs the price layer (`prices.csv`); without it the strip says so and shows the rest.
pub fn strip_lines(f: &Family, ty: Option<&str>, prices: &recipe_calc::Prices) -> Vec<recipe_calc::Line> {
    let tv = f
        .types
        .iter()
        .find(|t| Some(t.name.as_str()) == ty)
        .or(f.types.first())
        .map(|t| t.values.clone())
        .unwrap_or_default();
    recipe_calc::lines(f, &tv, &[], prices)
}

fn strip(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, f: &Family, ty: Option<&str>) {
    let prices = recipe_calc::load_prices();
    let lines = strip_lines(f, ty, &prices);
    if lines.is_empty() {
        return;
    }
    let ctx = ui.ctx().clone();
    let i = variant_index(&ctx, lines.len());
    let l = &lines[i];
    let s = th.sem();
    ui.add_space(space::SM);
    widgets::elided_label(ui, &cat.t("complib.card.strip_title"), th.font(Role::BodyStrong), s.text_primary);
    ui.horizontal_wrapped(|ui| {
        widgets::elided_label(ui, &l.variant, th.font(Role::Body), s.text_primary);
        let (word, tone) = if l.checked {
            (cat.t("complib.card.reviewed"), Tone::Success)
        } else {
            (cat.t("complib.card.draft"), Tone::Warning)
        };
        widgets::badge(ui, th, &word, tone);
        if lines.len() > 1 {
            let next = kit::secondary_button(ui, cat.tf("complib.card.strip_next", &[("i", &(i + 1).to_string()), ("n", &lines.len().to_string())]));
            if next.on_hover_text(cat.t("complib.card.strip_next_tip")).clicked() {
                set_variant_index(&ctx, i + 1);
            }
        }
    });
    let d = |v: f64| crate::units::fmt_num_lang(v, 2, cat.lang);
    match l.qty {
        Some(q) => {
            row(ui, th, &cat.t("complib.card.strip_qty"), &format!("{} {}", d(q), l.unit));
            row(ui, th, &cat.t("complib.card.labour"), &format!("{} h", d(l.labour_h)));
            if l.machine_h > 0.0 {
                row(ui, th, &cat.t("complib.card.machine"), &format!("{} h", d(l.machine_h)));
            }
            match l.cost {
                Some(c) => row(ui, th, &cat.t("complib.card.strip_cost"), &format!("{} {}", d(c), prices.currency)),
                None => {
                    row(ui, th, &cat.t("complib.card.strip_cost"), &cat.t("complib.card.strip_cost_none"));
                    if prices.is_empty() {
                        widgets::wrapped_label(ui, &cat.t("complib.card.strip_cost_hint"), th.font(Role::Body), s.text_secondary, 3);
                    }
                }
            }
        }
        None => {
            row(ui, th, &cat.t("complib.card.strip_qty"), &cat.t("complib.card.strip_qty_none"));
        }
    }
}

/// Where the family is kept and what to do about it: pinned under the card, never scrolled away.
pub(super) fn kept(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, e: &Entry, lib: &mut Library) {
    if let Some(v) = lib.kept.as_ref().filter(|_| lib.import.is_none()) {
        if let Some(ask) = crate::family_keep::block(ui, th, cat, e, v) {
            lib.ask = Some((v.name.clone(), ask));
        }
    }
}

/// The card of the picked family.
pub fn show(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, entries: &[Entry], e: &Entry, lib: &mut Library) {
    let f = &e.fam;
    let s = th.sem();
    let ty = lib.ty.clone().or_else(|| f.types.first().map(|t| t.name.clone()));
    picture(ui, th, cat, e, ty.as_deref());
    ui.add_space(space::SM);
    widgets::elided_label(ui, &family_label(cat, &f.name), th.font(Role::Title), s.text_primary);
    let desc = cat.tf(
        "complib.card.desc",
        &[
            ("cat", &category_label(cat, f.category.name())),
            ("types", &f.types.len().to_string()),
            ("params", &f.params.len().to_string()),
        ],
    );
    kit::elided_weak(ui, &desc);
    ui.add_space(space::SM);
    ui.horizontal_wrapped(|ui| {
        widgets::badge(ui, th, &cat.t(e.source.key()), Tone::Neutral);
        if e.in_project && e.source != Source::Project {
            widgets::badge(ui, th, &cat.t("library.in_project"), Tone::Accent);
        }
        if e.edited {
            widgets::badge(ui, th, &cat.t("complib.edited"), Tone::Warning).on_hover_text(cat.t("complib.edited_tip"));
        }
    });
    // before the lists: on a low window the actions would lie below the fold
    ui.add_space(space::SM);
    let what = pick_of(e, ty.as_deref());
    ui.horizontal(|ui| {
        let insert = kit::primary_button(ui, cat.t("complib.card.insert"), what.is_some()).why_off("pick");
        let insert = insert
            .on_hover_text(cat.t("complib.place_tip"))
            .why_hover(cat.t("complib.card.insert_off"));
        if insert.clicked() {
            lib.place = what;
        }
        let dl = kit::secondary_button(ui, cat.t("complib.card.download"));
        if dl.on_hover_text(cat.t("complib.card.download_tip_3d")).clicked() {
            lib.download = Some((f.name.clone(), e.def.clone()));
        }
    });
    view_controls(ui, th, cat);
    ui.add_space(space::SM);
    let types: Vec<(String, usize)> = f
        .types
        .iter()
        .map(|t| (crate::fam_label::type_name(cat.lang, &t.name), t.values.len()))
        .collect();
    let on = f.types.iter().position(|t| Some(&t.name) == ty.as_ref());
    if let Some(r) = pick_list(ui, th, "c.lib.types", &cat.t("type_dialog.library.types"), &types, on) {
        lib.ty = Some(f.types[r].name.clone());
    }
    ui.add_space(space::SM);
    for (k, v) in facts(cat, f, ty.as_deref()) {
        row(ui, th, &cat.t(k), &v);
    }
    ui.add_space(space::SM);
    strip(ui, th, cat, f, ty.as_deref());
    super::library_ai::own_buttons(ui, th, cat, e);
    ui.add_space(space::SM);
    let ctx = ui.ctx().clone();
    let mut sel = usize::from(mode(&ctx) == Mode::Advanced);
    let names = [cat.t("complib.card.mode_simple"), cat.t("complib.card.mode_advanced")];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    if let Some(i) = widgets::tab_bar(ui, th, &names, &mut sel) {
        set_mode(&ctx, if i == 1 { Mode::Advanced } else { Mode::Simple });
    }
    for m in modules_for(mode(&ctx)) {
        if module_head(ui, cat, *m) {
            match m {
                Module::Types => types_module(ui, th, cat, f, ty.as_deref()),
                Module::Works => works_module(ui, th, cat, e),
                Module::Classification => class_module(ui, th, cat, f, ty.as_deref()),
                Module::Licence => licence_module(ui, th, cat, e),
                Module::Files => files_module(ui, th, cat, e),
                Module::Similar => similar_module(ui, th, cat, entries, e, lib),
            }
        }
    }
}
