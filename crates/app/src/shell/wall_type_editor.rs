// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Editor of layered types: walls, and the shared types of floors, roofs and ceilings. The layer
//! table (function, material, thickness, priority of wall layers) with add, remove, duplicate and
//! reorder (drag or arrows), a live section with hatches and the total thickness, the face that
//! placed walls keep, rename and "Duplicate type". The types of the kind stand in a list beside
//! it, with a search, a picture of the layers and the number of uses. OK writes one undo step.
use super::layer_draft::{self, Slot};
use super::type_dialog::{material_label, MATERIALS};
use super::type_physics::{self as physics, Physics};
use crate::off_why::Why as _;
use crate::editor::{Editor, OpFn};
use crate::ui_kit as kit;
use crate::unsaved::Choice;
use crate::units::{edit_length, parse_edit_length, unit_label_in, Units};
use ddc_model::type_facts::Layered;
use ddc_model::wall_types::{self as wt, Align, LayerFn, TypeLayer};
use ddc_model::{Model, TypeEntry, TypeKind, TypeRef, TypeTable};
use ddc_ui::theme::{control, layout, space, stroke, Role};
use ddc_ui::{widgets, Catalog, Theme};
use egui::{self, RichText};
use std::cell::RefCell;
use std::sync::Arc;

/// Most layers a type may hold (the model refuses more).
pub const MAX_LAYERS: usize = 24;
const PRIORITIES: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// The list of types: its width, height, row height, and the least width the fields need beside it.
pub(super) const LIST_W: f32 = 220.0;
const LIST_H: f32 = control::HIT_MIN * 18.0;
const LIST_ROW_H: f32 = 44.0;
const FIELDS_W: f32 = 712.0;

/// One row of the table as typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub material: String,
    pub thickness: String,
    pub function: LayerFn,
    pub priority: u8,
    /// The function was guessed and not touched since; OK stores it as chosen, a copy keeps it.
    pub guessed: bool,
    /// The text shown for the stored thickness, and that thickness in metres: the text is rounded.
    exact: Option<(String, f64)>,
    /// The place of the stored layer this row is; `None`: a new layer.
    from: Option<usize>,
}

/// A step away from the edited type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    Close,
    Type(i64),
}

/// The type being edited; nothing reaches the model before OK.
#[derive(Clone, Debug)]
pub struct WallTypeDraft {
    pub kind: Layered,
    pub id: i64,
    pub name: String,
    pub rows: Vec<Row>,
    pub align: Align,
    pub units: Units,
    /// Placed elements of the type.
    pub walls: usize,
    pub physics: Physics,
    /// Why the last OK failed.
    pub error: Option<String>,
    /// The step that waits for the answer about the edits: the question is open.
    leave: Option<Leave>,
    /// Types of the kind by name, read at this revision of the model.
    list: Vec<TypeEntry>,
    list_at: Option<u64>,
    query: String,
    /// The list scrolls to the edited type in its next frame.
    reveal: bool,
    stored_name: String,
    stored: Vec<TypeLayer>,
    conn: usize,
}

fn conn_of(m: &Model) -> usize {
    m.sql() as *const rusqlite::Connection as usize
}

type Writer = Arc<dyn Fn(&mut Model, i64, &str, &[TypeLayer], Align) -> Result<(), ddc_model::Error> + Send + Sync>;

/// (id, name) of every type of the kind.
fn types_of(m: &Model, kind: Layered) -> Vec<(i64, String)> {
    match kind {
        Layered::Wall => m.wall_type_usage().map(|v| v.into_iter().map(|t| (t.id, t.name)).collect()),
        Layered::Slab => m.types_of(TypeKind::Slab, None).map(|v| v.into_iter().map(|t| (t.r.id, t.name)).collect()),
    }
    .unwrap_or_default()
}

impl WallTypeDraft {
    pub fn load(m: &Model, id: i64, u: Units) -> Result<Self, String> {
        Self::load_of(m, Layered::Wall, id, u)
    }

    pub fn load_of(m: &Model, kind: Layered, id: i64, u: Units) -> Result<Self, String> {
        let e = |e: ddc_model::Error| e.to_string();
        let name = types_of(m, kind)
            .into_iter()
            .find(|t| t.0 == id)
            .map(|t| t.1)
            .ok_or_else(|| format!("no {} {id}", kind.table()))?;
        let (stored, placed) = match kind {
            Layered::Wall => (m.wall_type_layers_full(id).map_err(e)?, m.walls_of_type(id).map_err(e)?.len()),
            Layered::Slab => (
                m.slab_type_layers_full(id).map_err(e)?,
                m.type_use_count(TypeRef::new(TypeKind::Slab, id)).map_err(e)?,
            ),
        };
        let rows = stored
            .iter()
            .enumerate()
            .map(|(i, l)| Row {
                material: l.material.clone(),
                thickness: edit_length(l.thickness, u),
                function: l.function,
                priority: l.priority,
                guessed: l.guessed,
                exact: Some((edit_length(l.thickness, u), l.thickness)),
                from: Some(i),
            })
            .collect();
        Ok(WallTypeDraft {
            kind,
            id,
            name: name.clone(),
            rows,
            align: Align::Core,
            units: u,
            walls: placed,
            physics: Physics::load(m, kind, id).map_err(e)?,
            error: None,
            leave: None,
            list: vec![],
            list_at: None,
            query: String::new(),
            reveal: true,
            stored_name: name,
            stored,
            conn: conn_of(m),
        })
    }

    /// Reads the types of the kind again after the model changed.
    fn refresh_list(&mut self, ed: &Editor) {
        if self.list_at == Some(ed.revision) {
            return;
        }
        let kind = match self.kind {
            Layered::Wall => TypeKind::Wall,
            Layered::Slab => TypeKind::Slab,
        };
        self.list = ed.model.type_catalog(kind).unwrap_or_default();
        self.list.sort_by(|a, b| crate::schedule::natural(&a.name, &b.name).then(a.id.cmp(&b.id)));
        self.list_at = Some(ed.revision);
    }

    /// Shows type `id` in place of this one; the search and the place in the list stay.
    fn turn_to(&mut self, m: &Model, id: i64) {
        match Self::load_of(m, self.kind, id, self.units) {
            Ok(mut d) => {
                d.query = std::mem::take(&mut self.query);
                d.reveal = false;
                *self = d;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn stored_name(&self) -> &str {
        &self.stored_name
    }

    /// Thickness of row `i` in metres, when it reads as a positive length.
    pub fn thickness(&self, i: usize) -> Option<f64> {
        let r = self.rows.get(i)?;
        let kept = r.exact.as_ref().filter(|e| e.0 == r.thickness).map(|e| e.1);
        kept.or_else(|| parse_edit_length(&r.thickness, self.units)).filter(|t| *t > 0.0 && t.is_finite())
    }

    /// What is wrong with row `i`, in the given language.
    pub fn row_problem(&self, i: usize, ru: bool) -> Option<&'static str> {
        let r = self.rows.get(i)?;
        if r.material.trim().is_empty() {
            return Some(crate::tr_str(ru, "wall_type.wt.no_material"));
        }
        self.thickness(i)
            .is_none()
            .then(|| crate::tr_str(ru, "wall_type.wt.bad_thickness"))
    }

    /// Material and thickness of every row as far as it reads (0 for a bad thickness).
    fn sizes(&self) -> Vec<(String, f64)> {
        let t = |i| self.thickness(i).unwrap_or(0.0);
        self.rows.iter().enumerate().map(|(i, r)| (r.material.trim().to_string(), t(i))).collect()
    }

    fn materials(&self) -> Vec<String> {
        self.rows.iter().map(|r| r.material.trim().to_string()).collect()
    }

    pub fn total(&self) -> Option<f64> {
        (0..self.rows.len()).map(|i| self.thickness(i)).sum()
    }

    pub fn layers(&self) -> Option<Vec<TypeLayer>> {
        let mut out = Vec::with_capacity(self.rows.len());
        for (i, r) in self.rows.iter().enumerate() {
            out.push(TypeLayer {
                material: r.material.trim().to_string(),
                thickness: self.thickness(i)?,
                function: r.function,
                priority: r.priority,
                guessed: r.guessed,
            });
        }
        Some(out)
    }

    /// Why OK is off; None: it may write.
    pub fn blocked(&self, m: &Model, ru: bool) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some(crate::tr_str(ru, "wall_type.wt.no_name").into());
        }
        if self.rows.is_empty() {
            return Some(crate::tr_str(ru, "wall_type.wt.no_layers").into());
        }
        if let Some(p) = (0..self.rows.len()).find_map(|i| self.row_problem(i, ru)) {
            return Some(p.into());
        }
        if self.name.trim() != self.stored_name && self.name_taken(m) {
            let key = if self.kind == Layered::Wall { "wall_type.wt.name_taken" } else { "wall_type.wt.name_taken_any" };
            return Some(crate::tr_str(ru, key).into());
        }
        if let Some(p) = self.physics.problem(&self.materials(), ru) {
            return Some(p.into());
        }
        if !self.dirty() {
            return Some(crate::tr_str(ru, "wall_type.wt.no_changes").into());
        }
        None
    }

    fn name_taken(&self, m: &Model) -> bool {
        let n = self.name.trim();
        types_of(m, self.kind).iter().any(|t| t.0 != self.id && t.1 == n)
    }

    pub fn dirty(&self) -> bool {
        // choosing the role a layer was guessed to have is a change too
        let chosen = self.rows.iter().zip(&self.stored).any(|(r, s)| r.guessed != s.guessed);
        chosen
            || self.name.trim() != self.stored_name
            || self.layers().as_ref() != Some(&self.stored)
            || self.physics.changed(&self.materials())
    }

    /// Placed elements that change thickness on OK (0 when the total stays).
    pub fn resized_walls(&self) -> usize {
        let old = wt::total(&self.stored);
        match self.total() {
            Some(t) if (t - old).abs() > 1e-9 => self.walls,
            _ => 0,
        }
    }

    /// A new layer after `at` (or at the end), a copy of its neighbour's material.
    pub fn add(&mut self, at: Option<usize>) -> bool {
        if self.rows.len() >= MAX_LAYERS {
            return false;
        }
        let k = at.map_or(self.rows.len(), |i| (i + 1).min(self.rows.len()));
        let l = layer_beside(k.checked_sub(1).map(|i| (self.rows[i].material.as_str(), self.rows[i].function)));
        let row = Row {
            thickness: edit_length(l.thickness, self.units),
            material: l.material,
            function: l.function,
            priority: l.priority,
            guessed: l.guessed,
            exact: None,
            from: None,
        };
        self.rows.insert(k, row);
        true
    }

    pub fn duplicate(&mut self, i: usize) -> bool {
        if i >= self.rows.len() || self.rows.len() >= MAX_LAYERS {
            return false;
        }
        let r = Row { from: None, ..self.rows[i].clone() };
        self.rows.insert(i + 1, r);
        true
    }

    /// The last layer stays: a type needs one.
    pub fn remove(&mut self, i: usize) -> bool {
        if i >= self.rows.len() || self.rows.len() < 2 {
            return false;
        }
        self.rows.remove(i);
        true
    }

    /// Moves row `from` to index `to` (drag and drop).
    pub fn move_to(&mut self, from: usize, to: usize) -> bool {
        let n = self.rows.len();
        if from >= n || to >= n || from == to {
            return false;
        }
        let r = self.rows.remove(from);
        self.rows.insert(to, r);
        true
    }

    pub fn shift(&mut self, i: usize, up: bool) -> bool {
        match (up, i) {
            (true, 0) => false,
            (true, _) => self.move_to(i, i - 1),
            (false, _) => self.move_to(i, i + 1),
        }
    }

    /// The model step of OK: name, layers, alignment rule, ratings and materials together.
    pub fn op(&self, ru: bool) -> Result<OpFn, String> {
        let mut layers = self
            .layers()
            .ok_or_else(|| crate::tr_str(ru, "wall_type.wt.bad_thickness").to_string())?;
        // the window shows the role of every layer: OK stores them as chosen, unless only a
        // rating, a resistance or a material changed
        let picked = self.rows.iter().zip(&self.stored).any(|(r, s)| r.guessed != s.guessed);
        if picked || layers != self.stored || self.name.trim() != self.stored_name {
            layers.iter_mut().for_each(|l| l.guessed = false);
        }
        let (id, name, align) = (self.id, self.name.trim().to_string(), self.align);
        wt::check_type(&name, &layers).map_err(|e| e.to_string())?;
        let write = self.writer(ru)?;
        Ok(OpFn(Arc::new(move |m: &mut Model| write(m, id, &name, &layers, align))))
    }

    /// Writes the whole draft into the type of the given id.
    fn writer(&self, ru: bool) -> Result<Writer, String> {
        let mats = self.materials();
        if let Some(p) = self.physics.problem(&mats, ru) {
            return Err(p.to_string());
        }
        let (kind, facts, edits) = (self.kind, self.physics.facts().unwrap_or_default(), self.physics.material_edits(&mats));
        let from: Vec<Option<usize>> = self.rows.iter().map(|r| r.from).collect();
        Ok(Arc::new(move |m: &mut Model, id: i64, name: &str, layers: &[TypeLayer], align: Align| {
            match kind {
                Layered::Wall => m.edit_wall_type_from(id, name, layers, &from, align).map(|_| ())?,
                Layered::Slab => m.edit_slab_type(id, name, layers)?,
            }
            m.set_type_facts(kind, id, &facts)?;
            physics::write_materials(m, &edits)
        }))
    }
}

thread_local! {
    static OPEN: RefCell<Option<WallTypeDraft>> = const { RefCell::new(None) };
}

pub fn with<R>(f: impl FnOnce(&mut Option<WallTypeDraft>) -> R) -> R {
    OPEN.with(|o| f(&mut o.borrow_mut()))
}

pub fn is_open() -> bool {
    with(|o| o.is_some())
}

/// Opens the editor on wall type `id`; unsaved edits are kept (false: another type has them).
pub fn open(m: &Model, id: i64, u: Units) -> bool {
    open_of(m, Layered::Wall, id, u)
}

/// [`open`] for a type of any layered kind.
pub fn open_of(m: &Model, kind: Layered, id: i64, u: Units) -> bool {
    with(|o| {
        if let Some(d) = o.as_ref().filter(|d| d.conn == conn_of(m)) {
            if d.id == id && d.kind == kind {
                return true;
            }
            if d.dirty() {
                return false;
            }
        }
        match WallTypeDraft::load_of(m, kind, id, u) {
            Ok(d) => {
                *o = Some(d);
                true
            }
            Err(_) => false,
        }
    })
}

/// Writes the draft as one undo step and reports it; false keeps the window with the reason.
pub fn apply(ed: &mut Editor, d: &mut WallTypeDraft, ru: bool) -> bool {
    let op = match d.op(ru) {
        Ok(op) => op,
        Err(e) => {
            d.error = Some(e);
            return false;
        }
    };
    let resized = d.resized_walls();
    if let Err(e) = ed.run_op(op) {
        d.error = Some(crate::said(&e));
        return false;
    }
    let n = resized.to_string();
    ed.status = Some(crate::tr_lang(
        ru,
        match d.kind {
            Layered::Wall => "wall_type.wt.saved",
            Layered::Slab => "wall_type.wt.saved_slab",
        },
        &[("name", d.name.trim()), ("n", n.as_str())],
    ));
    let fam = match d.kind {
        Layered::Wall => super::type_dialog::Fam::Wall,
        Layered::Slab => super::type_dialog::Fam::Slab,
    };
    crate::shell::highlight::flash(ed, vec![super::browser::Act::Type(fam, d.id)]);
    true
}

/// `base`, or the first of "base 2", "base 3"... no type of the kind uses.
fn free_name(m: &Model, kind: Layered, base: &str) -> Result<String, String> {
    if kind == Layered::Wall {
        return m.free_wall_type_name(base).map_err(|e| e.to_string());
    }
    let used = types_of(m, kind);
    let free = |n: &String| !used.iter().any(|t| t.1 == *n);
    let mut names = std::iter::once(base.to_string()).chain((2..).map(|k| format!("{base} {k}")));
    names.find(free).ok_or_else(|| base.to_string())
}

/// Saves the draft as a new type (the edited one stays as stored); its id.
pub fn duplicate_type(ed: &mut Editor, d: &WallTypeDraft, ru: bool) -> Result<i64, String> {
    let layers = d
        .layers()
        .ok_or_else(|| crate::tr_str(ru, "wall_type.wt.bad_thickness").to_string())?;
    let base = if d.name.trim().is_empty() { d.stored_name.clone() } else { d.name.clone() };
    let name = free_name(&ed.model, d.kind, base.trim())?;
    let (kind, id, n2, write) = (d.kind, d.id, name.clone(), d.writer(ru)?);
    ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let nid = match kind {
            Layered::Wall => m.duplicate_wall_type(id, &n2)?,
            Layered::Slab => m.duplicate_type(TypeTable::Slab, id, &n2)?,
        };
        write(m, nid, &n2, &layers, Align::Core)
    })))
    .map_err(|e| e.to_string())?;
    let nid = types_of(&ed.model, d.kind)
        .into_iter()
        .find(|t| t.1 == name)
        .map(|t| t.0)
        .ok_or_else(|| name.clone())?;
    let key = match d.kind {
        Layered::Wall => "wall_type.wt.duplicated",
        Layered::Slab => "wall_type.wt.saved_slab",
    };
    ed.status = Some(crate::tr_lang(ru, key, &[("name", name.as_str())]));
    Ok(nid)
}

pub fn fn_label(ru: bool, f: LayerFn) -> &'static str {
    crate::tr_str(
        ru,
        match f {
            LayerFn::Structure => "wall_type.fn.structure",
            LayerFn::Substrate => "wall_type.fn.substrate",
            LayerFn::Insulation => "wall_type.fn.insulation",
            LayerFn::Air => "wall_type.fn.air",
            LayerFn::Membrane => "wall_type.fn.membrane",
            LayerFn::Finish1 => "wall_type.fn.finish1",
            LayerFn::Finish2 => "wall_type.fn.finish2",
        },
    )
}

fn mat_color(th: &Theme, m: &str) -> egui::Color32 {
    let k = crate::section_view::mat_class(m);
    th.c(&format!("canvas.mat.{}", crate::ui_kit::MAT_CLASSES[k]))
}

/// A new layer next to one of this material and function. It never widens the core by itself.
pub(crate) fn layer_beside(neighbour: Option<(&str, LayerFn)>) -> TypeLayer {
    let (material, f) = neighbour.unwrap_or(("plaster", LayerFn::Finish1));
    let f = if f == LayerFn::Structure { LayerFn::Finish1 } else { f };
    // a guessed function is guessed anew on every read, so another one is kept as chosen
    TypeLayer { guessed: f == LayerFn::guess(material), ..TypeLayer::new(material, 0.02, f) }
}

/// The dots of the handle a layer is dragged by.
pub(crate) fn paint_grip(p: &egui::Painter, g: egui::Rect, c: egui::Color32) {
    for k in 0..6 {
        let (dx, dy) = ((k % 2) as f32 * space::XS, (k / 2) as f32 * space::XS);
        let at = g.center() + egui::vec2(dx - space::XXS, dy - space::XS);
        p.circle_filled(at, stroke::HAIRLINE, c);
    }
}

/// The hatch of each material as the type window draws it.
pub(crate) fn hatches(m: &Model, kind: TypeKind, id: i64, layers: &[TypeLayer]) -> std::collections::HashMap<String, String> {
    let kind = if kind == TypeKind::Wall { Layered::Wall } else { Layered::Slab };
    let Ok(ph) = Physics::load(m, kind, id) else {
        return Default::default();
    };
    layers.iter().map(|l| (l.material.clone(), ph.hatch_of(l.material.trim()).to_string())).collect()
}

/// Layers to scale in `inner`, given as material, thickness and hatch: side by side, or one over
/// the other when `lying`. The limits of the core are dashed.
pub(crate) fn paint_layers(p: &egui::Painter, th: &Theme, inner: egui::Rect, lying: bool, layers: &[(&str, f64, &str)], core: Option<(usize, usize)>) {
    let tot: f64 = layers.iter().map(|l| l.1).sum();
    if tot <= 0.0 {
        return;
    }
    let mut x = if lying { inner.top() } else { inner.left() };
    let mut marks = vec![];
    let line = egui::Stroke::new(stroke::HAIRLINE, th.c("canvas.cut"));
    for (i, (material, t, hatch)) in layers.iter().enumerate() {
        let w = (*t / tot) as f32 * if lying { inner.height() } else { inner.width() };
        let band = if lying {
            egui::Rect::from_min_size(egui::pos2(inner.left(), x), egui::vec2(inner.width(), w))
        } else {
            egui::Rect::from_min_size(egui::pos2(x, inner.top()), egui::vec2(w, inner.height()))
        };
        p.rect_filled(band, 0.0, mat_color(th, material));
        let ring = vec![band.left_top(), band.right_top(), band.right_bottom(), band.left_bottom()];
        crate::view_gfx_ui::paint_hatch(p, &[ring], hatch, space::SM, line);
        p.rect_stroke(band, 0.0, line, egui::StrokeKind::Inside);
        if core.is_some_and(|c| c.0 == i) {
            marks.push(x);
        }
        if core.is_some_and(|c| c.1 == i) {
            marks.push(x + w);
        }
        x += w;
    }
    let dash = egui::Stroke::new(stroke::HAIRLINE * 2.0, th.c("accent"));
    let over = space::LG - space::SM;
    for m in marks {
        let ends = if lying {
            [egui::pos2(inner.left() - over, m), egui::pos2(inner.right() + over, m)]
        } else {
            [egui::pos2(m, inner.top() - over), egui::pos2(m, inner.bottom() + over)]
        };
        p.extend(egui::Shape::dashed_line(&ends, dash, space::XS, space::XS));
    }
}

fn caption(ui: &mut egui::Ui, th: &Theme, s: &str, w: f32) {
    cell(ui, w, |ui| {
        ui.label(
            RichText::new(s)
                .font(th.font(Role::Label))
                .color(th.c("text.secondary")),
        );
    });
}

/// A cell of fixed width in a row, so headers and rows share their columns.
fn cell<R>(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let h = control::HIT_MIN;
    ui.allocate_ui_with_layout(
        egui::vec2(w, h),
        crate::ui_kit::from_near_end(ui),
        |ui| {
            ui.set_min_width(w);
            add(ui)
        },
    )
    .inner
}

#[derive(Clone, Copy)]
struct LayerDrag(usize);

/// Column widths: grip, number, function, material, thickness, priority (walls only), actions.
fn columns(avail: f32, button: f32, kind: Layered) -> [f32; 7] {
    let fixed = [
        space::LG,
        space::XL,
        control::DROPDOWN_W,
        0.0,
        layout::PROP_VALUE,
        if kind == Layered::Wall { control::HIT_MIN * 2.5 } else { 0.0 },
        button * 4.0 + space::XS * 3.0,
    ];
    let gaps = space::SM * 6.0;
    let used: f32 = fixed.iter().sum::<f32>() + gaps;
    let mut w = fixed;
    w[3] = (avail - used).max(control::HIT_MIN * 4.0);
    w
}

#[derive(Default)]
struct Acts {
    shift: Option<(usize, bool)>,
    add: Option<Option<usize>>,
    dup: Option<usize>,
    del: Option<usize>,
    drop: Option<(usize, usize)>,
}

fn table(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &Catalog,
    ru: bool,
    d: &mut WallTypeDraft,
    extra: &[String],
) {
    let lang = crate::flag_lang(ru);
    let n = d.rows.len();
    let lu = unit_label_in(d.units, crate::units::lang_of(ru));
    let problems: Vec<Option<&str>> = (0..n).map(|i| d.row_problem(i, ru)).collect();
    let mut ids: Vec<String> = MATERIALS.iter().map(|m| (*m).to_owned()).collect();
    for m in extra.iter().chain(d.rows.iter().map(|r| &r.material)) {
        if !m.trim().is_empty() && !ids.contains(m) {
            ids.push(m.clone());
        }
    }
    let labels: Vec<String> = ids.iter().map(|m| material_label(cat, lang, m)).collect();
    let other = crate::tr_str(ru, "wall_type.wt.other_material");
    let mut mat_items: Vec<&str> = labels.iter().map(String::as_str).collect();
    mat_items.push(other);
    let fn_items: Vec<&str> = LayerFn::ALL.iter().map(|f| fn_label(ru, *f)).collect();
    let mut acts = Acts::default();
    // slack for the scroll bar's strip and the frame's stroke: rows must not widen the window
    let avail = ui.available_width() - space::LG;
    egui::Frame::new()
        .fill(th.c("bg.sunken"))
        .corner_radius(th.radius("md"))
        .inner_margin(egui::Margin::same(space::SM as i8))
        .show(ui, |ui| {
            ui.set_min_width(avail - 2.0 * space::SM);
            let w = columns((avail - 2.0 * space::SM).min(ui.available_width()), th.d().control + space::XS, d.kind);
            ui.spacing_mut().item_spacing.x = space::SM;
            ui.horizontal(|ui| {
                let heads = [
                    "",
                    crate::tr_str(ru, "wall_type.wt.h_num"),
                    crate::tr_str(ru, "wall_type.wt.h_function"),
                    crate::tr_str(ru, "wall_type.wt.h_material"),
                    crate::tr_str(ru, "wall_type.wt.h_thickness"),
                    crate::tr_str(ru, "wall_type.wt.h_priority"),
                    "",
                ];
                for (h, w) in heads.iter().zip(w).filter(|x| x.1 > 0.0) {
                    caption(ui, th, h, w);
                }
            });
            if n == 0 {
                widgets::empty_state_compact(
                    ui,
                    th,
                    crate::tr_str(ru, "wall_type.wt.no_layers"),
                    crate::tr_str(ru, if d.kind == Layered::Wall { "wall_type.wt.no_layers_hint" } else { "wall_type.wt.del_last_any" }),
                );
            }
            let (lo, hi) = d.layers().map_or((usize::MAX, 0), |l| wt::core_range(&l));
            let lists = Lists {
                ids: &ids,
                mats: &mat_items,
                fns: &fn_items,
                unit: lu,
                core: (lo, hi),
            };
            for i in 0..n {
                let row = ui.horizontal(|ui| row_ui(ui, th, ru, d, i, &w, &lists, &mut acts));
                if let Some(msg) = problems[i] {
                    ui.horizontal(|ui| {
                        ui.add_space(w[0] + w[1] + space::SM * 2.0);
                        let t = RichText::new(msg).font(th.font(Role::Caption));
                        ui.label(t.color(th.c("danger")));
                    });
                }
                let zid = egui::Id::new(("ag3.wt.drop", i));
                let zone = ui.interact(row.response.rect, zid, egui::Sense::hover());
                if zone.dnd_hover_payload::<LayerDrag>().is_some_and(|p| p.0 != i) {
                    let r = row.response.rect;
                    let y = if i == 0 { r.top() } else { r.bottom() };
                    ui.painter().line_segment(
                        [egui::pos2(r.left(), y), egui::pos2(r.right(), y)],
                        egui::Stroke::new(stroke::HAIRLINE * 2.0, th.c("accent")),
                    );
                }
                if let Some(p) = zone.dnd_release_payload::<LayerDrag>() {
                    acts.drop = Some((p.0, i));
                }
            }
            ui.add_space(space::XS);
            let full = n >= MAX_LAYERS;
            let add = crate::off_why::gate(ui, !full, "limit", |ui| {
                widgets::Button::secondary(crate::tr_str(ru, "wall_type.wt.add_layer")).show(ui, th)
            });
            if add.inner.clicked() && !full {
                acts.add = Some(None);
            }
        });
    if let Some((i, up)) = acts.shift {
        d.shift(i, up);
    }
    if let Some(at) = acts.add {
        d.add(at);
    }
    if let Some(i) = acts.dup {
        d.duplicate(i);
    }
    if let Some(i) = acts.del {
        d.remove(i);
    }
    if let Some((a, b)) = acts.drop {
        d.move_to(a, b);
    }
}

/// What every row shares: material ids and labels, function labels, the unit, the core.
struct Lists<'a> {
    ids: &'a [String],
    mats: &'a [&'a str],
    fns: &'a [&'a str],
    unit: &'a str,
    core: (usize, usize),
}

#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &mut egui::Ui,
    th: &Theme,
    ru: bool,
    d: &mut WallTypeDraft,
    i: usize,
    w: &[f32; 7],
    ls: &Lists<'_>,
    acts: &mut Acts,
) {
    let (ids, core) = (ls.ids, ls.core);
    let n = d.rows.len();
    let bad = d.row_problem(i, ru).is_some();
    let walls = d.kind == Layered::Wall;
    let r = &mut d.rows[i];
    cell(ui, w[0], |ui| {
        let size = egui::vec2(w[0], control::HIT_MIN);
        let (g, resp) = ui.allocate_exact_size(size, egui::Sense::drag());
        let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
        resp.dnd_set_drag_payload(LayerDrag(i));
        let c = th.c(if resp.hovered() { "text.primary" } else { "text.secondary" });
        paint_grip(ui.painter(), g, c);
    });
    cell(ui, w[1], |ui| {
        let t = format!("{}", i + 1);
        let txt = RichText::new(t).font(th.font(Role::Numeric));
        let in_core = i >= core.0 && i <= core.1;
        ui.label(if in_core { txt.color(th.c("accent")) } else { txt });
    });
    cell(ui, w[2], |ui| {
        let mut sel = LayerFn::ALL.iter().position(|f| *f == r.function).unwrap_or(0);
        if ddc_ui::widgets::field::in_row_named(crate::tr_str(ru, "wall_type.wt.h_function"), || widgets::dropdown(ui, th, ("ag3.wt.fn", i), &mut sel, ls.fns, Some(w[2]))).changed() {
            let f = LayerFn::ALL[sel];
            // the priority follows the function until it is set by hand
            if r.priority == r.function.priority() {
                r.priority = f.priority();
            }
            r.function = f;
            r.guessed = false;
        }
    });
    cell(ui, w[3], |ui| {
        let flag = egui::Id::new(("ag3.wt.custom", i));
        let custom = ui.data(|m| m.get_temp::<bool>(flag)).unwrap_or(false);
        let other_ix = ids.len();
        let at = ids.iter().position(|m| *m == r.material);
        let mut sel = if custom { other_ix } else { at.unwrap_or(other_ix) };
        let sq = egui::vec2(space::MD, space::MD);
        let (sw, _) = ui.allocate_exact_size(sq, egui::Sense::hover());
        ui.painter().rect_filled(sw, ddc_ui::theme::radius::SM, mat_color(th, &r.material));
        let mw = w[3] - space::MD - space::SM;
        let salt = ("ag3.wt.mat", i);
        if custom || at.is_none() {
            let lbl = egui::Id::new(("ag3.wt.mat.lbl", i));
            widgets::TextField::new(&mut r.material)
                .id_salt(("ag3.wt.mat.text", i))
                .width(mw)
                .labelled_by(lbl, crate::tr_str(ru, "wall_type.wt.h_material"))
                .show(ui, th);
        } else if ddc_ui::widgets::field::in_row_named(crate::tr_str(ru, "wall_type.wt.h_material"), || widgets::dropdown(ui, th, salt, &mut sel, ls.mats, Some(mw))).changed() {
            ui.data_mut(|m| m.insert_temp(flag, sel == other_ix));
            if let Some(id) = ids.get(sel) {
                r.material = id.clone();
            }
        }
    });
    cell(ui, w[4], |ui| {
        widgets::TextField::new(&mut r.thickness)
            .id_salt(("ag3.wt.th", i))
            .width(w[4])
            .unit(ls.unit)
            .right_aligned()
            .error(bad)
            .labelled_by(
                egui::Id::new(("ag3.wt.th.lbl", i)),
                crate::tr_str(ru, "wall_type.wt.h_thickness"),
            )
            .show(ui, th);
    });
    if walls {
        cell(ui, w[5], |ui| {
            let mut sel = usize::from(r.priority.clamp(1, 9) - 1);
            let salt = ("ag3.wt.pr", i);
            if ddc_ui::widgets::field::in_row_named(crate::tr_str(ru, "wall_type.wt.h_priority"), || widgets::dropdown(ui, th, salt, &mut sel, &PRIORITIES, Some(w[5]))).changed() {
                r.priority = sel as u8 + 1;
            }
        });
    }
    cell(ui, w[6], |ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        let tr = |k: &'static str| crate::tr_str(ru, k);
        if widgets::glyph_button(ui, "move-up", i > 0, tr("wall_type.wt.move_up")).why_off("end").clicked() {
            acts.shift = Some((i, true));
        }
        if widgets::glyph_button(ui, "move-down", i + 1 < n, tr("wall_type.wt.move_down")).why_off("end").clicked() {
            acts.shift = Some((i, false));
        }
        if widgets::glyph_button(ui, "copy", n < MAX_LAYERS, tr("wall_type.wt.dup_layer")).clicked() {
            acts.dup = Some(i);
        }
        let last = if walls { "wall_type.wt.del_last" } else { "wall_type.wt.del_last_any" };
        let del_tip = if n > 1 { tr("wall_type.wt.del_layer") } else { tr(last) };
        if widgets::glyph_button(ui, "delete", n > 1, del_tip).clicked() {
            acts.del = Some(i);
        }
    });
}

/// The section: layers to scale with their hatches and the total. A wall has its exterior on the
/// left and its core between dashed marks, a floor or roof lies with its top layer on top.
fn section(ui: &mut egui::Ui, th: &Theme, ru: bool, d: &WallTypeDraft) {
    let h = control::HIT_MIN * 3.0;
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, th.radius("sm"), th.c("canvas.paper"));
    let cap = th.font(Role::Caption);
    let muted = th.c("text.secondary");
    let inner = r.shrink2(egui::vec2(space::MD, space::LG));
    let lying = d.kind == Layered::Slab;
    let (first, last, end) = if lying {
        let at = egui::pos2(inner.left(), r.bottom() - space::XXS);
        ("rebar.face.top", "rebar.face.bottom", (at, egui::Align2::LEFT_BOTTOM))
    } else {
        let at = egui::pos2(inner.right(), r.top() + space::XXS);
        ("wall_type.wt.exterior", "wall_type.wt.interior", (at, egui::Align2::RIGHT_TOP))
    };
    let start = egui::pos2(inner.left(), r.top() + space::XXS);
    p.text(start, egui::Align2::LEFT_TOP, crate::tr_str(ru, first), cap.clone(), muted);
    p.text(end.0, end.1, crate::tr_str(ru, last), cap.clone(), muted);
    let ts: Vec<f64> = (0..d.rows.len()).map(|i| d.thickness(i).unwrap_or(0.0)).collect();
    let tot: f64 = ts.iter().sum();
    if tot <= 0.0 {
        return;
    }
    let layers: Vec<(&str, f64, &str)> =
        d.rows.iter().zip(&ts).map(|(r, t)| (r.material.as_str(), *t, d.physics.hatch_of(r.material.trim()))).collect();
    let core = d.layers().filter(|_| !lying).map(|l| wt::core_range(&l));
    paint_layers(p, th, inner, lying, &layers, core);
    let total = format!(
        "{} {} {}",
        crate::tr_str(ru, "wall_type.wt.total"),
        edit_length(tot, d.units),
        unit_label_in(d.units, crate::units::lang_of(ru))
    );
    p.text(
        egui::pos2(inner.center().x, r.bottom() - space::XXS),
        egui::Align2::CENTER_BOTTOM,
        total,
        th.font(Role::Numeric),
        th.c("text.primary"),
    );
}

/// Draws the editor; called every frame. The model connection changing closes it.
pub fn show(ctx: &egui::Context, th: &Theme, cat: &Catalog, ru: bool, ed: &mut Editor) {
    let open = with(|o| o.take()).filter(|d| d.conn == conn_of(&ed.model));
    let changed = match open {
        None => layer_draft::clear(Slot::Editor),
        Some(mut d) => {
            if window(ctx, th, cat, ru, ed, &mut d) {
                let changed = outline(ed, &d);
                with(|o| *o = Some(d));
                changed
            } else {
                layer_draft::clear(Slot::Editor)
            }
        }
    };
    // the views were drawn before this window
    if changed {
        ctx.request_repaint();
    }
}

/// Outlines the unsaved layers over the model; true when the picture changed.
fn outline(ed: &Editor, d: &WallTypeDraft) -> bool {
    let Some(new) = d.layers().filter(|l| *l != d.stored) else {
        return layer_draft::clear(Slot::Editor);
    };
    let thick: Vec<f64> = new.iter().map(|l| l.thickness).collect();
    match d.kind {
        Layered::Wall => {
            let tag = new.iter().fold(d.align as u64, |h, l| h.wrapping_mul(31).wrapping_add(l.function as u64));
            let moved = |off| wt::realign(&d.stored, &new, off, d.align);
            layer_draft::walls(ed, Slot::Editor, d.id, &thick, tag, moved)
        }
        Layered::Slab => layer_draft::slabs(ed, Slot::Editor, d.id, &thick),
    }
}

/// One frame of the editor; false: it closed.
pub fn window(
    ctx: &egui::Context,
    th: &Theme,
    cat: &Catalog,
    ru: bool,
    ed: &mut Editor,
    d: &mut WallTypeDraft,
) -> bool {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let (mut open, mut ok, mut cancel) = (true, false, false);
    let mut acts = Side::default();
    let extra = crate::view_gfx_ui::project_materials(ed);
    d.refresh_list(ed);
    let title = match d.kind {
        Layered::Wall => "wall_type.wt.title",
        Layered::Slab => "wall_type.wt.title_slab",
    };
    let blocked = d.blocked(&ed.model, ru);
    // the button says how many placed elements it changes
    let n = d.walls.to_string();
    let apply_text = match d.walls {
        0 => tr("wall_type.wt.ok").to_string(),
        _ => crate::tr_lang(ru, "type_dialog.typedial.ok_n", &[("n", n.as_str())]),
    };
    kit::Dialog::new("wall_type_editor", tr(title), kit::DialogSize::Workspace)
        .open(&mut open)
        .show(ctx, |ui| {
            kit::footer_in_sight(ui, |ui, footer| {
                if footer {
                    ok = kit::primary_action_table(ui, apply_text.as_str(), blocked.as_deref());
                    cancel = kit::cancel_button(ui, tr("wall_type.wt.cancel")).clicked();
                    return;
                }
                layer_draft::note(ui, th, ru, Slot::Editor);
                if ui.available_width() < LIST_W + FIELDS_W {
                    fields(ui, th, cat, ru, d, &extra, true, &mut acts);
                    return;
                }
                let side = kit::text_side(ui);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(egui::vec2(LIST_W, LIST_H), egui::Layout::top_down(side), |ui| {
                        ui.set_min_size(egui::vec2(LIST_W, LIST_H));
                        let on = d.id;
                        acts.switch = type_list(ui, th, ru, &ed.model, &d.list, &mut d.query, &mut d.reveal, on);
                    });
                    ui.separator();
                    let w = ui.available_width();
                    ui.allocate_ui_with_layout(egui::vec2(w, LIST_H), egui::Layout::top_down(side), |ui| {
                        ui.set_width(w);
                        fields(ui, th, cat, ru, d, &extra, false, &mut acts);
                    });
                });
            });
        });
    if let Some(to) = d.leave {
        // the window under the question takes no input, Esc included
        let answer = crate::unsaved::ask(
            ctx,
            ru,
            "wall_type_editor.ask",
            d.name.trim(),
            crate::tr_str(ru, "type_layers.unsaved.body"),
            crate::tr_str(ru, "type_dialog.typedial.apply"),
            true,
        );
        match answer {
            None => return true,
            Some(Choice::Cancel) => {
                d.leave = None;
                return true;
            }
            Some(Choice::Apply) => {
                d.leave = None;
                if blocked.is_some() {
                    d.error = blocked;
                    return true;
                }
                if !apply(ed, d, ru) {
                    return true;
                }
            }
            Some(Choice::Discard) => {}
        }
        return match to {
            Leave::Close => false,
            Leave::Type(id) => {
                d.turn_to(&ed.model, id);
                d.leave = None;
                true
            }
        };
    }
    if acts.dup {
        match duplicate_type(ed, d, ru) {
            Ok(nid) => {
                if let Ok(nd) = WallTypeDraft::load_of(&ed.model, d.kind, nid, d.units) {
                    *d = nd;
                }
            }
            Err(e) => d.error = Some(e),
        }
        return true;
    }
    if let Some(id) = acts.switch.filter(|id| *id != d.id) {
        if d.dirty() {
            d.leave = Some(Leave::Type(id));
        } else {
            d.turn_to(&ed.model, id);
        }
        return true;
    }
    if ok && blocked.is_none() {
        return !apply(ed, d, ru);
    }
    if (cancel || !open) && d.dirty() {
        d.leave = Some(Leave::Close);
    }
    d.leave.is_some() || (open && !cancel)
}

/// What the list and the fields ask the window to do after the frame.
#[derive(Default)]
struct Side {
    switch: Option<i64>,
    dup: bool,
}

/// Id of the row of type `id` in the list.
pub(super) fn row_id(id: i64) -> egui::Id {
    egui::Id::new("wall_type.wt.list_row").with(id)
}

/// The types `list`: search, then a row with the picture, the name and the uses of each; the one
/// clicked. `on` is the edited type, scrolled to when `reveal` asks for it.
#[allow(clippy::too_many_arguments)]
pub(super) fn type_list(
    ui: &mut egui::Ui,
    th: &Theme,
    ru: bool,
    m: &Model,
    list: &[TypeEntry],
    query: &mut String,
    reveal: &mut bool,
    on: i64,
) -> Option<i64> {
    let hint = crate::tr_str(ru, "type_cat.search");
    widgets::TextField::new(query)
        .id_salt("wall_type.wt.search")
        .hint(hint)
        .labelled_by(egui::Id::new("wall_type.wt.search.lbl"), hint)
        .width(LIST_W)
        .show(ui, th);
    ui.add_space(space::SM);
    let shown: Vec<&TypeEntry> =
        list.iter().filter(|t| crate::shell::tree_ux::matches(query, &t.name)).collect();
    if shown.is_empty() {
        let (title, hint) = (crate::tr_str(ru, "type_cat.empty"), crate::tr_str(ru, "type_cat.empty_hint"));
        widgets::empty_state_compact(ui, th, title, hint);
        return None;
    }
    let mut area = egui::ScrollArea::vertical()
        .id_salt("wall_type.wt.list")
        .auto_shrink([false, false])
        .max_height(ui.available_height());
    if std::mem::take(reveal) {
        let at = shown.iter().position(|t| t.id == on).unwrap_or(0) as f32;
        let step = LIST_ROW_H + ui.spacing().item_spacing.y;
        area = area.vertical_scroll_offset((at * step - LIST_H / 3.0).max(0.0));
    }
    let mut picked = None;
    area.show_rows(ui, LIST_ROW_H, shown.len(), |ui, range| {
        for t in &shown[range] {
            if type_row(ui, th, ru, m, t, t.id == on) {
                picked = Some(t.id);
            }
        }
    });
    picked
}

/// One row of the list; true when it was clicked.
fn type_row(ui: &mut egui::Ui, th: &Theme, ru: bool, m: &Model, t: &TypeEntry, on: bool) -> bool {
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), LIST_ROW_H));
    // both type windows may be open: a wall and a section type can have one number
    let id = if t.kind == TypeKind::Member { row_id(t.id).with("member") } else { row_id(t.id) };
    let resp = ui.interact(rect, id, egui::Sense::click());
    let n = t.uses.to_string();
    let uses = crate::tr_lang(ru, "type_cat.uses_n", &[("n", n.as_str())]);
    let label = format!("{}, {uses}", t.name);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, &label));
    let s = th.sem();
    if on {
        ui.painter().rect_filled(rect, th.radius("sm"), s.selection_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, th.radius("sm"), th.hover_fill());
    }
    let mirrored = ui.layout().prefer_right_to_left();
    let pic = egui::vec2(44.0, 28.0);
    let from_edge = space::SM + pic.x / 2.0;
    let x = if mirrored { rect.right() - from_edge } else { rect.left() + from_edge };
    let bands = m.type_swatch(t.kind, t.id).unwrap_or_default();
    let pic = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), pic);
    super::type_catalog_view::paint_bands(ui.painter(), th, pic, &bands);
    let room = rect.width() - pic.width() - space::SM * 3.0;
    let quiet = if t.uses == 0 { th.c("text.disabled") } else { th.c("text.secondary") };
    let name = widgets::shell_kit::elided_middle(ui, &t.name, th.font(Role::Label), th.c("text.primary"), room);
    let count = widgets::shell_kit::elided(ui, &uses, th.font(Role::Small), quiet, room);
    let cut = name.text() != ddc_ui::rtl::display(&t.name);
    let mut y = rect.center().y - (name.size().y + count.size().y) / 2.0;
    for g in [name, count] {
        let x = if mirrored { pic.left() - space::SM - g.size().x } else { pic.right() + space::SM };
        let h = g.size().y;
        ui.painter().galley(egui::pos2(x, y), g, th.c("text.primary"));
        y += h;
    }
    let clicked = resp.clicked();
    if cut {
        resp.on_hover_text(&t.name);
    }
    clicked
}

/// Name, layers, section, physics and notes of the edited type; `pick` adds the type field that
/// stands in for the list in a narrow window.
#[allow(clippy::too_many_arguments)]
fn fields(
    ui: &mut egui::Ui,
    th: &Theme,
    cat: &Catalog,
    ru: bool,
    d: &mut WallTypeDraft,
    extra: &[String],
    pick: bool,
    acts: &mut Side,
) {
    let tr = |k: &'static str| crate::tr_str(ru, k);
    let uses_key = match d.kind {
        Layered::Wall => "wall_type.wt.uses",
        Layered::Slab => "wall_type.wt.uses_slab",
    };
    if pick {
        kit::labeled_row(ui, tr("wall_type.wt.type"), |ui| {
            let names: Vec<&str> = d.list.iter().map(|t| t.name.as_str()).collect();
            let mut sel = d.list.iter().position(|t| t.id == d.id).unwrap_or(0);
            let tw = Some(layout::PROP_VALUE * 3.0);
            if widgets::dropdown(ui, th, "wall_type.wt.type", &mut sel, &names, tw).changed() {
                acts.switch = d.list.get(sel).map(|t| t.id);
            }
        });
    }
    let no_name = d.name.trim().is_empty();
    kit::labeled_row(ui, tr("wall_type.wt.name"), |ui| {
        widgets::TextField::new(&mut d.name)
            .id_salt("wall_type.wt.name")
            .width(layout::PROP_VALUE * 3.0)
            .error(no_name)
            .labelled_by(egui::Id::new("ag3.wt.name.lbl"), tr("wall_type.wt.name"))
            .show(ui, th);
        let b = widgets::Button::secondary(tr("wall_type.wt.duplicate_type"))
            .tooltip(tr("wall_type.wt.duplicate_tip"), "")
            .show(ui, th);
        acts.dup = b.clicked();
    });
    ui.add_space(space::SM);
    egui::ScrollArea::vertical()
        .id_salt("ag3.wt.rows")
        .max_height(control::HIT_MIN * 10.0)
        .show(ui, |ui| table(ui, th, cat, ru, d, extra));
    ui.add_space(space::SM);
    section(ui, th, ru, d);
    ui.add_space(space::SM);
    let sizes = d.sizes();
    physics::show(ui, th, cat, ru, &mut d.physics, &sizes);
    ui.add_space(space::SM);
    if d.kind == Layered::Wall {
        kit::labeled_row(ui, tr("wall_type.wt.walls_keep"), |ui| {
            let items = [tr("wall_type.wt.keep_core"), tr("wall_type.wt.keep_exterior")];
            let at = usize::from(d.align == Align::Exterior);
            if let Some(i) = widgets::segmented(ui, th, &items, at) {
                d.align = if i == 0 { Align::Core } else { Align::Exterior };
            }
        });
    }
    let n = d.walls.to_string();
    let uses = crate::tr_lang(ru, uses_key, &[("n", n.as_str())]);
    ui.label(RichText::new(uses).font(th.font(Role::Label)).color(th.c("text.secondary")));
    if d.dirty() {
        ui.label(RichText::new(tr("family_editor.unsaved")).font(th.font(Role::Label)).color(th.c("warning")));
    }
    let resized = d.resized_walls();
    if resized > 0 {
        let k = resized.to_string();
        kit::warn_note(ui, crate::tr_lang(ru, "wall_type.wt.resizes_n", &[("n", k.as_str())]));
    }
    if let Some(e) = &d.error {
        let t = RichText::new(e.as_str()).font(th.font(Role::Label));
        ui.label(t.color(th.c("danger")));
    }
}

/// What the layout probe opens the editor on.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Case {
    /// The default type with its walls.
    Plain,
    /// Many layers, a long name and a thickness change (the warning shows).
    Busy,
    /// A floor type with a layer that lacks its conductivity.
    Floor,
}

#[cfg(test)]
pub(crate) fn test_editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let segs = [((0.0, 0.0), (6.0, 0.0)), ((0.0, 3.0), (6.0, 3.0))];
    crate::modify_tools::tests::walls(&mut ed, &segs);
    ed
}

#[cfg(test)]
fn floor_draft(ed: &Editor) -> WallTypeDraft {
    let id = types_of(&ed.model, Layered::Slab)[0].0;
    WallTypeDraft::load_of(&ed.model, Layered::Slab, id, ed.tool.units).unwrap()
}

/// The editor drawn headless in an explicit language, for the layout contract.
#[cfg(test)]
pub(crate) fn layout_probe(ru: bool, case: Case) -> crate::layout_contract::Probe {
    let mut ed = test_editor();
    let id = ed.walls[0].wall_type;
    let mut d = if case == Case::Floor {
        floor_draft(&ed)
    } else {
        WallTypeDraft::load(&ed.model, id, ed.tool.units).unwrap()
    };
    if case == Case::Busy {
        d.name = "Long wall type name ".repeat(4);
        for i in 0..6 {
            d.add(Some(i));
        }
        d.rows[0].function = LayerFn::Membrane;
    }
    let th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
    let cat = Catalog::new(crate::flag_lang(ru));
    crate::layout_contract::probe("wall_type_editor", |ctx| {
        window(ctx, &th, &cat, ru, &mut ed, &mut d);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsaved_layers_are_outlined_and_a_saved_copy_holds_the_old_ones() {
        use egui::{Event, Modifiers, PointerButton};
        let mut ed = test_editor();
        let id = ed.walls[0].wall_type;
        let was = ed.model.wall_type_layers_full(id).unwrap();
        let revision = ed.revision;
        let mut d = WallTypeDraft::load(&ed.model, id, ed.tool.units).unwrap();
        d.rows[0].thickness = edit_length(0.5, ed.tool.units);
        with(|o| *o = Some(d));
        let cat = Catalog::new(crate::flag_lang(false));
        let (ctx, mut th) = crate::layout_contract::driven_ctx();
        let mut frame = |ed: &mut Editor, events: Vec<Event>| {
            let theme = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
            let key = egui::Id::new("wall_type_editor");
            crate::layout_contract::pass_on(&ctx, &mut th, key, (1400.0, 900.0), events, &mut |ctx: &egui::Context| {
                show(ctx, &theme, &cat, false, ed);
            })
        };
        let mut click = |ed: &mut Editor, label: &str| {
            for _ in 0..4 {
                frame(ed, vec![]);
            }
            let p = frame(ed, vec![]);
            let found = p.controls.iter().find(|c| c.label == label && !c.clipped_out);
            let pos = found.unwrap_or_else(|| panic!("no {label:?}: {:?}", p.text)).rect.center();
            let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            frame(ed, vec![Event::PointerMoved(pos)]);
            frame(ed, vec![btn(true)]);
            frame(ed, vec![btn(false)]);
        };
        click(&mut ed, "Cancel");
        assert!(!crate::interact::Interaction::preview(&ed).0.is_empty(), "the draft is in the views");
        let path = std::env::temp_dir().join(format!("ddc-layer-draft-{}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&path);
        ed.model.save_shared_copy(&path, false, &mut |_, _| Ok(())).unwrap();
        let copy = ddc_model::Model::open(path.to_str().unwrap()).unwrap();
        assert_eq!(copy.wall_type_layers_full(id).unwrap(), was, "a save holds the old state");
        drop(copy);
        let _ = std::fs::remove_file(&path);
        click(&mut ed, "Discard");
        assert!(with(|o| o.is_none()));
        assert!(crate::interact::Interaction::preview(&ed).0.is_empty(), "the picture is as it was");
        assert_eq!(ed.revision, revision);
    }

    fn draft(ed: &Editor) -> WallTypeDraft {
        WallTypeDraft::load(&ed.model, ed.walls[0].wall_type, ed.tool.units).unwrap()
    }

    /// One frame of the window with a click at `at`; false: it closed.
    fn click(ctx: &egui::Context, ed: &mut Editor, d: &mut WallTypeDraft, at: Option<egui::Pos2>) -> bool {
        let th = Theme::new(ddc_ui::Mode::Dark, ddc_ui::Density::Compact);
        let cat = Catalog::new(crate::flag_lang(false));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let steps = match at {
            Some(p) => vec![vec![egui::Event::PointerMoved(p)], vec![button(p, true)], vec![button(p, false)], vec![]],
            None => vec![vec![]; 3],
        };
        let mut open = true;
        for events in steps {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
            let raw = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            let _ = ctx.run(raw, |ctx| open = window(ctx, &th, &cat, false, ed, d));
        }
        open
    }

    #[test]
    fn a_click_in_the_list_opens_the_type_and_asks_about_edits_first() {
        let mut ed = test_editor();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut d = draft(&ed);
        let first = d.id;
        assert!(click(&ctx, &mut ed, &mut d, None));
        assert!(d.list.len() > 1, "a new project holds several wall types");
        assert_eq!(d.list.iter().find(|t| t.id == first).unwrap().uses, 2);
        let at = |id: i64| ctx.read_response(row_id(id)).expect("the row is drawn").rect.center();
        let other = d.list.iter().map(|t| t.id).find(|id| *id != first && ctx.read_response(row_id(*id)).is_some());
        let other = other.expect("a second row in sight");
        let p = at(other);
        assert!(click(&ctx, &mut ed, &mut d, Some(p)));
        assert_eq!((d.id, d.leave), (other, None));
        d.name.push('x');
        let p = at(first);
        assert!(click(&ctx, &mut ed, &mut d, Some(p)));
        assert_eq!((d.id, d.leave), (other, Some(Leave::Type(first))), "the edits wait for an answer");
        assert!(d.name.ends_with('x'));
    }

    #[test]
    fn the_list_follows_the_model_and_keeps_the_search() {
        let mut ed = test_editor();
        let mut d = draft(&ed);
        d.refresh_list(&ed);
        let n = d.list.len();
        duplicate_type(&mut ed, &d, false).unwrap();
        d.refresh_list(&ed);
        assert_eq!(d.list.len(), n + 1);
        d.query = "abc".into();
        let to = d.list.iter().find(|t| t.id != d.id).unwrap().id;
        d.turn_to(&ed.model, to);
        assert_eq!((d.id, d.query.as_str()), (to, "abc"), "the search stays");
    }

    #[test]
    fn layer_ops_keep_at_least_one_layer() {
        let ed = test_editor();
        let mut d = draft(&ed);
        let n = d.rows.len();
        assert!(d.add(None));
        assert_eq!(d.rows.len(), n + 1);
        assert!(d.duplicate(0));
        // the copy is a new layer, not the stored one again
        assert_eq!(d.rows[1], Row { from: None, ..d.rows[0].clone() });
        let last = d.rows.len() - 1;
        d.rows[last].material = "glass".into();
        assert!(d.move_to(last, 0));
        assert_eq!(d.rows[0].material, "glass");
        assert!(d.shift(0, false));
        assert_eq!(d.rows[1].material, "glass");
        assert!(!d.shift(0, true), "the first row has nothing above");
        while d.rows.len() > 1 {
            assert!(d.remove(0));
        }
        assert!(!d.remove(0), "the last layer stays");
        assert!(!d.move_to(0, 0));
    }

    #[test]
    fn validation_blocks_ok_with_a_reason() {
        let ed = test_editor();
        let mut d = draft(&ed);
        let is = |d: &WallTypeDraft, ru: bool, k: &'static str| {
            assert_eq!(d.blocked(&ed.model, ru).as_deref(), Some(crate::tr_str(ru, k)));
        };
        is(&d, false, "wall_type.wt.no_changes");
        d.rows[0].thickness = "0".into();
        is(&d, false, "wall_type.wt.bad_thickness");
        d.rows[0].thickness = "abc".into();
        assert!(d.op(false).is_err());
        d.rows[0].thickness = edit_length(0.3, d.units);
        d.name = "  ".into();
        is(&d, true, "wall_type.wt.no_name");
        let other = ed.types.iter().find(|t| t.id != d.id).unwrap().name.clone();
        d.name = other;
        is(&d, false, "wall_type.wt.name_taken");
        d.name = "Fresh name".into();
        assert!(d.blocked(&ed.model, false).is_none());
    }

    #[test]
    fn resize_warning_counts_the_placed_walls() {
        let ed = test_editor();
        let mut d = draft(&ed);
        assert_eq!(d.walls, 2);
        assert_eq!(d.resized_walls(), 0);
        d.rows[0].function = LayerFn::Membrane;
        assert_eq!(d.resized_walls(), 0, "a function change keeps the thickness");
        d.add(None);
        assert_eq!(d.resized_walls(), 2);
    }

    #[test]
    fn ok_stores_the_shown_roles_as_chosen_and_a_choice_alone_can_be_saved() {
        let mut ed = test_editor();
        let id = ed.walls[0].wall_type;
        let mut ls = ed.model.wall_type_layers_full(id).unwrap();
        ls.iter_mut().for_each(|l| l.guessed = true);
        let name = draft(&ed).name;
        ed.model.edit_wall_type(id, &name, &ls, Align::Core).unwrap();
        let guessed = |ed: &Editor| ed.model.wall_type_layers_full(id).unwrap().iter().filter(|l| l.guessed).count();
        assert_eq!(guessed(&ed), ls.len());
        let mut d = draft(&ed);
        assert!(!d.dirty());
        d.rows[0].guessed = false; // the role it already shows, picked by the user
        assert!(d.dirty());
        assert!(apply(&mut ed, &mut d, false));
        assert_eq!(guessed(&ed), 0);
        assert_eq!(ed.model.wall_type_layers_full(id).unwrap(), ls, "the roles themselves are the same");
        ed.undo();
        assert_eq!(guessed(&ed), ls.len());
        // a change of the name alone: no role is picked by hand
        let mut d = draft(&ed);
        d.name.push_str(" x");
        assert!(apply(&mut ed, &mut d, false));
        assert_eq!(guessed(&ed), 0);
    }

    #[test]
    fn ok_is_one_undo_step_and_keeps_the_exterior_face() {
        let mut ed = test_editor();
        let wall = ed.walls[0].id;
        let mut d = draft(&ed);
        let face0 = ed.model.wall_offset0(wall).unwrap();
        d.align = Align::Exterior;
        d.add(None);
        d.rows[0].priority = 7;
        let before = ed.can_undo();
        assert!(apply(&mut ed, &mut d, false));
        assert!((ed.model.wall_offset0(wall).unwrap() - face0).abs() < 1e-9);
        let got = ed.model.wall_type_layers_full(d.id).unwrap();
        assert_eq!(got.len(), d.rows.len());
        assert_eq!(got[0].priority, 7);
        assert!(ed.status.is_some());
        ed.undo();
        assert_eq!(ed.can_undo(), before);
        assert_eq!(ed.model.wall_type_layers_full(d.id).unwrap().len(), d.rows.len() - 1);
    }

    #[test]
    fn conductivity_ratings_and_hatch_are_one_undo_step() {
        let mut ed = test_editor();
        let mut d = draft(&ed);
        d.rows.truncate(1);
        d.rows[0].material = "Zz test".into();
        d.rows[0].thickness = edit_length(0.5, d.units);
        let mats = d.materials();
        assert_eq!(d.physics.result(&d.sizes()).missing, [0]);
        d.physics.cond.insert("Zz test".into(), "x".into());
        let bad = crate::tr_str(false, "wall_type.wt.bad_conductivity");
        assert_eq!(d.blocked(&ed.model, false).as_deref(), Some(bad));
        d.physics.cond.insert("Zz test".into(), "2".into());
        d.physics.hatch.insert("Zz test".into(), "cross".into());
        d.physics.fire = "A 1".into();
        (d.physics.rsi, d.physics.rse) = ("1".into(), "2".into());
        assert_eq!(d.physics.material_edits(&mats).len(), 1);
        // 1 + 0.5/2 + 2 = 3.25
        assert!((d.physics.result(&d.sizes()).u.unwrap() - 1.0 / 3.25).abs() < 1e-12);
        assert!(d.physics.typical(&d.sizes()).is_empty());
        let before = ed.undo_depth();
        assert!(apply(&mut ed, &mut d, false));
        let row = |ed: &Editor| ed.model.material_rows().unwrap().into_iter().find(|m| m.spec.name == "Zz test");
        let spec = row(&ed).unwrap().spec;
        assert_eq!((spec.conductivity, spec.hatch.as_str()), (Some(2.0), "cross"));
        let got = ed.model.type_ratings(Layered::Wall).unwrap()[&d.id].clone();
        assert_eq!(got.fire, "A 1");
        assert!((got.u.unwrap() - 1.0 / 3.25).abs() < 1e-12);
        ed.undo();
        assert_eq!(ed.undo_depth(), before);
        assert!(row(&ed).is_none());
        assert!(ed.model.type_ratings(Layered::Wall).unwrap().is_empty());
    }

    #[test]
    fn a_rating_alone_leaves_guessed_functions_guesses() {
        let mut ed = test_editor();
        let mut d = floor_draft(&ed);
        assert!(d.stored.iter().all(|l| l.guessed));
        d.physics.fire = "A 1".into();
        assert!(apply(&mut ed, &mut d, false));
        assert!(ed.model.slab_type_layers_full(d.id).unwrap().iter().all(|l| l.guessed));
        assert_eq!(ed.model.type_facts(Layered::Slab, d.id).unwrap().fire, "A 1");
    }

    /// In feet and inches 203 mm shows as 8 in, which reads back as 203.2 mm.
    #[test]
    fn an_untouched_thickness_keeps_its_exact_value_in_inches() {
        let mut ed = test_editor();
        ed.tool.units = Units::Imperial;
        let id = types_of(&ed.model, Layered::Slab)[0].0;
        let l = |m: &str, thickness| ddc_model::LayerSpec { material: m.into(), thickness };
        ed.model.set_slab_type(id, "Exact", &[l("tile", 0.011), l("concrete", 0.203)]).unwrap();
        let mut d = floor_draft(&ed);
        let read = parse_edit_length(&d.rows[1].thickness, d.units).unwrap();
        assert!((read - 0.203).abs() > 1e-5, "the text is rounded: {read}");
        assert!(!d.dirty());
        d.physics.fire = "A 1".into();
        assert!(apply(&mut ed, &mut d, false));
        let got = ed.model.slab_type_layers_full(id).unwrap();
        assert!(got.iter().all(|l| l.guessed));
        assert_eq!((got[0].thickness, got[1].thickness), (0.011, 0.203));
    }

    #[test]
    fn a_typical_conductivity_is_named_under_the_result() {
        let ed = test_editor();
        let mut d = draft(&ed);
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        d.rows.truncate(1);
        d.rows[0].material = "insulation".into();
        d.physics.cond.insert("insulation".into(), String::new());
        assert!(physics::typical_text(&d.physics, &cat, false, &d.sizes()).is_none(), "no result, no note");
        d.physics.cond.insert("insulation".into(), "0.04".into());
        let t = physics::typical_text(&d.physics, &cat, false, &d.sizes()).unwrap();
        assert!(t.to_lowercase().contains("insulation"), "{t}");
        d.physics.cond.insert("insulation".into(), "0.035".into());
        assert!(physics::typical_text(&d.physics, &cat, false, &d.sizes()).is_none());
    }

    #[test]
    fn a_hatch_alone_does_not_store_the_typical_conductivity() {
        let mut m = Model::open(":memory:").unwrap();
        physics::write_materials(&mut m, &[("reinforced concrete".into(), None, Some("dots".into()))]).unwrap();
        let s = m.material_rows().unwrap().into_iter().find(|r| r.spec.name == "reinforced concrete").unwrap().spec;
        assert_eq!((s.hatch.as_str(), s.conductivity), ("dots", None));
    }

    #[test]
    fn floor_types_are_edited_reordered_and_copied_here_too() {
        let mut ed = test_editor();
        let mut d = floor_draft(&ed);
        let n = d.rows.len();
        assert!(d.add(None));
        d.rows[n].material = "Zz top".into();
        assert!(d.move_to(n, 0));
        d.rows[0].function = LayerFn::Finish2;
        let before = ed.undo_depth();
        assert!(apply(&mut ed, &mut d, false), "{:?}", d.error);
        let got = ed.model.slab_type_layers_full(d.id).unwrap();
        assert_eq!((got.len(), got[0].material.as_str(), got[0].function), (n + 1, "Zz top", LayerFn::Finish2));
        assert!(got.iter().all(|l| !l.guessed));
        let draft = floor_draft(&ed);
        let nid = duplicate_type(&mut ed, &draft, false).unwrap();
        assert_eq!(ed.model.slab_type_layers_full(nid).unwrap(), got);
        ed.undo();
        ed.undo();
        assert_eq!(ed.undo_depth(), before);
        assert_eq!(ed.model.slab_type_layers_full(d.id).unwrap().len(), n);
    }

    #[test]
    fn duplicate_type_leaves_the_source_as_stored() {
        let mut ed = test_editor();
        let mut d = draft(&ed);
        let src = ed.model.wall_type_layers_full(d.id).unwrap();
        d.add(None);
        let nid = duplicate_type(&mut ed, &d, false).unwrap();
        assert_ne!(nid, d.id);
        assert_eq!(ed.model.wall_type_layers_full(d.id).unwrap(), src);
        assert_eq!(ed.model.wall_type_layers_full(nid).unwrap().len(), src.len() + 1);
        assert!(ed.model.walls_of_type(nid).unwrap().is_empty());
    }

    #[test]
    fn open_keeps_unsaved_edits_of_another_type() {
        let ed = test_editor();
        let (a, b) = (ed.types[0].id, ed.types[1].id);
        assert!(open(&ed.model, a, ed.tool.units));
        with(|o| o.as_mut().unwrap().name = "Edited".into());
        assert!(!open(&ed.model, b, ed.tool.units));
        assert_eq!(with(|o| o.as_ref().map(|d| d.id)), Some(a));
        with(|o| *o = None);
        assert!(open(&ed.model, b, ed.tool.units));
        with(|o| *o = None);
    }

    #[test]
    fn function_labels_exist_in_both_languages() {
        for f in LayerFn::ALL {
            for ru in [false, true] {
                assert!(!fn_label(ru, f).starts_with("wall_type."), "{f:?} {ru}");
            }
        }
        let cyr = |s: &str| s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
        assert!(cyr(fn_label(true, LayerFn::Insulation)));
        assert!(!cyr(fn_label(false, LayerFn::Insulation)));
    }
}
