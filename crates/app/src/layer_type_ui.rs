// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Layers of the type of the selected walls, floors, roofs or ceilings, and section and material of
//! the type of the selected columns, beams or braces, in the properties panel. The rules are those of the family parameters: which elements change is said
//! before the change, one field is one undo step, a refused value stays with its reason.

use ddc_model::wall_types::{core_range, total, Align, LayerFn, TypeLayer, MAX_LAYER_T, MAX_TYPE_LAYERS, MIN_LAYER_T};
use ddc_model::{Error, MemberShape, Model, TypeKind, TypeRef};
use ddc_ui::theme::{control, layout, space, stroke};
use ddc_ui::widgets::Button;

use crate::editor::{Editor, Sel};
use crate::fam_params_ui::{length_range, renamed, rewrite_step, say_changed, try_run, TRIAL_ELEMENTS};
use crate::shell::panels::browser::Act;
use crate::shell::panels::type_dialog::{material_label, Fam, MATERIALS};
use crate::shell::panels::wall_type_editor as wte;
use crate::ui_kit;
use crate::units::{active_units, display_length, edit_length, parse_edit_length, parse_signed_len, MAX_LEN};
use crate::{tr_lang, tr_str};

/// Table and id of an element.
type El = (&'static str, i64);
type Rev = (u64, u64);

/// The stored place of each layer; `None`: a new one.
type Places = Vec<Option<usize>>;

/// What a type is made of.
#[derive(Clone)]
enum Body {
    Layers(Vec<TypeLayer>, Places),
    /// Section and material of a member type.
    Section(MemberShape, String),
}

impl Body {
    fn layers(&self) -> &[TypeLayer] {
        match self {
            Body::Layers(l, _) => l,
            Body::Section(..) => &[],
        }
    }

    /// Size `k` a person types: the thickness of a layer or a size of the section.
    fn size(&mut self, k: usize) -> Option<&mut f64> {
        match self {
            Body::Layers(l, _) => l.get_mut(k).map(|l| &mut l.thickness),
            Body::Section(s, _) => dims(s).into_iter().nth(k).map(|d| d.1),
        }
    }

    fn with_size(&self, k: usize, x: f64) -> Body {
        let mut b = self.clone();
        if let Some(v) = b.size(k) {
            *v = x;
        }
        b
    }
}

/// The sizes of a section with the keys of their names, in the order of the type window; an
/// outline drawn point by point has none.
fn dims(s: &mut MemberShape) -> Vec<(&'static str, &mut f64)> {
    const T: &str = "wall_type.wt.h_thickness";
    match s {
        MemberShape::Rect { b, h } => vec![("props.width", b), ("props.height", h)],
        MemberShape::Circle { d } => vec![("mep_units.diameter", d)],
        MemberShape::I { h, b, tw, tf } | MemberShape::Channel { h, b, tw, tf } | MemberShape::Tee { h, b, tw, tf } => {
            vec![("props.height", h), ("props.width", b), ("fam_params.web_t", tw), ("fam_params.flange_t", tf)]
        }
        MemberShape::Angle { h, b, t } | MemberShape::Tube { h, b, t } => {
            vec![("props.height", h), ("props.width", b), (T, t)]
        }
        MemberShape::Pipe { d, t } => vec![("mep_units.diameter", d), (T, t)],
        MemberShape::Poly(_) => vec![],
    }
}

/// The keys of the names of its sizes, in the order the section stores them.
pub(crate) fn size_names(s: &MemberShape) -> Vec<&'static str> {
    dims(&mut s.clone()).into_iter().map(|d| d.0).collect()
}

/// What the section shows, read once per model revision and selection.
#[derive(Clone)]
struct View {
    t: TypeRef,
    name: String,
    body: Body,
    picked: Vec<El>,
    all: usize,
    /// Systems and assemblies that use the type beside its elements.
    others: usize,
    /// Elements of the type that are not pinned.
    loose: Vec<El>,
    levels: Vec<(String, u64)>,
    openings: u64,
    group: Option<String>,
    /// Materials the project uses beside the usual ones.
    materials: Vec<String>,
    /// Hatch of the material of each layer.
    hatches: std::collections::HashMap<String, String>,
}

/// The type of layers or of a section all of `sel` share.
fn shared_type(m: &Model, sel: &[Sel]) -> Option<(TypeRef, Vec<El>)> {
    let mut of = None;
    let mut picked = vec![];
    for s in sel {
        let (table, id) = crate::phase_ui::sel_ref(*s)?;
        let t = m.type_ref(table, id).ok()??;
        if !matches!(t.kind, TypeKind::Wall | TypeKind::Slab | TypeKind::Member) {
            return None;
        }
        if *of.get_or_insert(t) != t {
            return None;
        }
        picked.push((table, id));
    }
    Some((of?, picked))
}

fn read(ed: &Editor) -> Option<View> {
    let m = &ed.model;
    let (t, picked) = shared_type(m, &ed.selection)?;
    let els = m.instances_of(t).ok()?;
    let pinned: std::collections::HashSet<(String, i64)> = m.pinned().ok()?.into_iter().collect();
    let use_ = m.layered_type_use(t).ok()?;
    let body = body_of(m, t).ok()??;
    let mut materials: Vec<String> = crate::view_gfx_ui::project_materials(ed);
    match &body {
        Body::Layers(l, _) => materials.extend(l.iter().map(|l| l.material.clone())),
        Body::Section(_, m) => materials.push(m.clone()),
    }
    Some(View {
        name: m.type_info(t).ok()??.name,
        group: m.group_name_of(picked[0].0, picked[0].1).ok()?,
        all: els.len(),
        others: m.type_users(t).ok()?.len().saturating_sub(els.len()),
        loose: els.into_iter().filter(|e| !pinned.contains(&(e.0.to_string(), e.1))).collect(),
        levels: use_.levels,
        openings: use_.openings,
        hatches: wte::hatches(m, t.kind, t.id, body.layers()),
        t,
        body,
        picked,
        materials,
    })
}

fn layers_of(m: &Model, t: TypeRef) -> Result<Vec<TypeLayer>, Error> {
    match t.kind {
        TypeKind::Wall => m.wall_type_layers_full(t.id),
        _ => m.slab_type_layers_full(t.id),
    }
}

fn body_of(m: &Model, t: TypeRef) -> Result<Option<Body>, Error> {
    if t.kind != TypeKind::Member {
        let layers = layers_of(m, t)?;
        let places = (0..layers.len()).map(Some).collect();
        return Ok(Some(Body::Layers(layers, places)));
    }
    let of = m.member_types()?.into_iter().find(|x| x.0 == t.id);
    Ok(of.map(|(_, _, shape, material)| Body::Section(shape, material)))
}

fn set(m: &mut Model, t: TypeRef, name: &str, body: &Body) -> Result<(), Error> {
    match body {
        Body::Section(shape, material) => m.set_member_type(t.id, name, shape, material),
        Body::Layers(l, from) if t.kind == TypeKind::Wall => m.edit_wall_type_from(t.id, name, l, from, Align::Core).map(|_| ()),
        Body::Layers(l, _) => m.edit_slab_type(t.id, name, l),
    }
}

/// The new make-up for the whole type, or for `alone`, which then move to a copy of it named `name`.
fn write(m: &mut Model, t: TypeRef, alone: Option<&[El]>, name: &str, body: &Body) -> Result<(), Error> {
    let Some(els) = alone else {
        return set(m, t, name, body);
    };
    let copy = m.duplicate_type_ref(t, name)?;
    // moved while the copy is still alike: the edit then keeps each core where it stands
    for (table, _) in t.kind.instance_tables() {
        let ids: Vec<i64> = els.iter().filter(|e| e.0 == table).map(|e| e.1).collect();
        if !ids.is_empty() {
            m.set_elements_type(table, &ids, copy.id)?;
        }
    }
    set(m, copy, name, body)
}

/// `name` with the size it states brought up to date; a rolled section is named by the model
/// (`Model::section_name`).
fn resized(name: &str, was: &Body, now: &Body) -> Option<String> {
    match (was, now) {
        (Body::Layers(a, _), Body::Layers(b, _)) => renamed(name, "", total(a), total(b)),
        (Body::Section(MemberShape::Rect { b, h }, _), Body::Section(MemberShape::Rect { b: b1, h: h1 }, _)) => {
            if b == b1 { renamed(name, "Height", *h, *h1) } else { renamed(name, "Width", *b, *b1) }
        }
        (Body::Section(MemberShape::Circle { d }, _), Body::Section(MemberShape::Circle { d: d1 }, _)) => {
            renamed(name, "", *d, *d1)
        }
        _ => None,
    }
}

/// A free name for the copy of the type.
fn copy_name(m: &Model, v: &View, body: &Body) -> String {
    let taken: Vec<String> = m.types_of(v.t.kind, None).unwrap_or_default().into_iter().map(|t| t.name).collect();
    let free = |n: &String| !taken.contains(n);
    let own = match body {
        Body::Section(shape, _) => m.section_name(None, &v.name, shape).ok().filter(|n| *n != v.name),
        Body::Layers(..) => None,
    };
    own.or_else(|| resized(&v.name, &v.body, body))
        .filter(free)
        .or_else(|| (2..).map(|i| format!("{} ({i})", v.name)).find(free))
        .unwrap_or_default()
}

/// A change waiting for its write: the field, its text and what it makes of the type.
#[derive(Clone)]
struct Change {
    field: String,
    label: String,
    text: String,
    body: Body,
    /// The layer or the size of the section whose length was typed.
    sized: Option<usize>,
}

/// A refused text, shown at its field until something else is written.
#[derive(Clone)]
struct Fault {
    key: Rev,
    field: String,
    why: String,
}

fn fault_id(t: TypeRef) -> egui::Id {
    egui::Id::new(("ddc.layer_type.fault", t))
}

fn asked_id(t: TypeRef) -> egui::Id {
    egui::Id::new(("ddc.layer_type.pinned", t))
}

fn text_id(t: TypeRef, rk: Rev, field: &str) -> egui::Id {
    egui::Id::new(("ddc.layer_type", t, rk, field))
}

/// The section; nothing when the selected elements do not share one type of this sort.
pub fn props(ui: &mut egui::Ui, ed: &mut Editor, ru: bool) {
    if ed.selection.is_empty() {
        return;
    }
    let rk = ed.cache_key();
    let ck = egui::Id::new("ddc.layer_type.view");
    let hit = ui
        .data(|d| d.get_temp::<(Rev, Vec<Sel>, Option<View>)>(ck))
        .filter(|c| c.0 == rk && c.1 == ed.selection);
    let v = match hit {
        Some(c) => c.2,
        None => {
            let v = read(ed);
            ui.data_mut(|d| d.insert_temp(ck, (rk, ed.selection.clone(), v.clone())));
            v
        }
    };
    let Some(v) = v else {
        return;
    };
    let title = match v.body {
        Body::Layers(..) => tr_str(ru, "fam_params.layers"),
        Body::Section(..) => tr_str(ru, "fam_params.section"),
    };
    if let Some(mut rows_ui) = ui_kit::section(ui, title) {
        let ui = rows_ui.ui();
        // one element has the name in its type row
        if v.picked.len() > 1 {
            ui.add(egui::Label::new(&v.name).wrap());
        }
        let own = scope(ui, &v, ru);
        follows(ui, &v, ru);
        let mut todo = match &v.body {
            Body::Layers(l, _) => build_up(ui, &v, l, rk, ru),
            Body::Section(shape, material) => section_fields(ui, &v, shape, material, rk, ru),
        };
        let th = ddc_ui::theme::of(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            let full = v.body.layers().len() >= MAX_TYPE_LAYERS || matches!(v.body, Body::Section(..));
            if !full && Button::secondary(tr_str(ru, "wall_type.wt.add_layer")).show(ui, &th).clicked() {
                let mut layers = v.body.layers().to_vec();
                let places = (0..layers.len()).map(Some).chain([None]).collect();
                layers.push(wte::layer_beside(layers.last().map(|l| (l.material.as_str(), l.function))));
                let label = tr_str(ru, "wall_type.wt.add_layer").to_string();
                todo = Some(Change { field: "total".into(), label, text: String::new(), body: Body::Layers(layers, places), sized: None });
            }
            // a wall has the button beside its type
            if v.t.kind != TypeKind::Wall && Button::secondary(tr_str(ru, "type_pick.pick.edit")).show(ui, &th).clicked() {
                crate::shell::panels::with_type_dialog(ed, fam(v.t), v.t.id);
            }
        });
        if let Some(c) = todo {
            if pinned_of(&v, own) > 0 {
                // pinned elements are not changed without being asked about
                ui.data_mut(|d| d.insert_temp::<Asked>(asked_id(v.t), (rk, c, own)));
            } else {
                apply(ui, ed, &v, own.then_some(v.picked.as_slice()), &c, ru);
            }
        }
        ask_pinned(ui, ed, &v, rk, ru);
        offer_rename(ui, ed, &v, ru);
    }
}

/// Which elements a change reaches, said before it. True: only the selected ones.
fn scope(ui: &mut egui::Ui, v: &View, ru: bool) -> bool {
    let (all, mine) = (v.all, v.picked.len());
    let said = tr_lang(ru, "fam_params.all_type", &[("n", &all.to_string())]);
    let id = egui::Id::new(("ddc.layer_type.own", v.t, v.picked[0]));
    let more = all > mine || v.others > 0;
    let mut own = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) && more;
    if more {
        let only = match mine {
            1 => tr_str(ru, "fam_params.only_one").to_string(),
            _ => tr_lang(ru, "fam_params.only_these", &[("n", &mine.to_string())]),
        };
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut own, false, said); // design-lint: widget
            ui.radio_value(&mut own, true, only); // design-lint: widget
        });
        ui.data_mut(|d| d.insert_temp(id, own));
    } else {
        ui.weak(said);
    }
    if !own && v.others > 0 {
        let said = tr_lang(ru, "fam_params.other_users", &[("n", &v.others.to_string())]);
        ui.add(egui::Label::new(egui::RichText::new(said).weak()).wrap());
    }
    if !own && v.levels.len() > 1 {
        let by: Vec<String> = v.levels.iter().map(|(l, n)| format!("{l}: {n}")).collect();
        ui.add(egui::Label::new(egui::RichText::new(by.join(", ")).weak()).wrap());
    }
    own
}

/// What stays in place when a size changes, and what goes along with it.
fn follows(ui: &mut egui::Ui, v: &View, ru: bool) {
    let mut lines = vec![];
    match v.picked[0].0 {
        "wall" => {
            lines.push(tr_str(ru, "fam_params.core_stays").to_string());
            if v.openings > 0 {
                lines.push(tr_lang(ru, "fam_params.with_openings", &[("n", &v.openings.to_string())]));
            }
        }
        "slab" | "roof" => lines.push(tr_str(ru, "fam_params.top_stays").to_string()),
        "ceiling" => lines.push(tr_str(ru, "fam_params.under_stays").to_string()),
        _ if v.t.kind == TypeKind::Member => lines.push(tr_str(ru, "fam_params.line_stays").to_string()),
        _ => {}
    }
    if let Some(g) = &v.group {
        lines.push(tr_lang(ru, "fam_params.in_group", &[("name", g)]));
    }
    for l in lines {
        ui.add(egui::Label::new(egui::RichText::new(l).weak()).wrap());
    }
}

/// The layer that takes the difference of a new total: the thickest one of the core.
fn core_layer(layers: &[TypeLayer]) -> usize {
    let (a, b) = core_range(layers);
    (a..=b).max_by(|x, y| layers[*x].thickness.total_cmp(&layers[*y].thickness)).unwrap_or(a)
}

/// The refusal that stands at a field of the type.
fn fault_of(ui: &egui::Ui, v: &View, rk: Rev) -> Option<Fault> {
    ui.data(|d| d.get_temp::<Fault>(fault_id(v.t))).filter(|x| x.key == rk)
}

/// Sizes and material of a member section.
fn section_fields(ui: &mut egui::Ui, v: &View, shape: &MemberShape, material: &str, rk: Rev, ru: bool) -> Option<Change> {
    let mut todo = None;
    let fault = fault_of(ui, v, rk);
    let why = |f: &str| fault.as_ref().filter(|x| x.field == f).map(|x| x.why.as_str());
    ui_kit::props(ui, "fam_params.section", |ui| {
        let mut shown = shape.clone();
        for (k, (name, now)) in dims(&mut shown).into_iter().enumerate() {
            let (f, label) = (format!("d{k}"), tr_str(ru, name));
            if let Some((text, x)) = length_row(ui, v.t, rk, &f, label, *now, "", why(&f)) {
                todo = Some(Change { field: f, label: label.into(), text, body: v.body.with_size(k, x), sized: Some(k) });
            }
        }
        let label = tr_str(ru, "wall_type.wt.h_material");
        if let Some(Some(m)) = material_row(ui, v, 0, material, None, label, ru) {
            let body = Body::Section(shape.clone(), m);
            todo = Some(Change { field: "material".into(), label: label.into(), text: String::new(), body, sized: None });
        }
    });
    todo
}

const PICTURE_W: f32 = control::HIT_MIN * 2.0;

/// The rows of the layers with their picture: beside them, or above them in a narrow panel. The
/// picture and the line under the rows follow what is being typed; nothing is written for it.
fn build_up(ui: &mut egui::Ui, v: &View, now: &[TypeLayer], rk: Rev, ru: bool) -> Option<Change> {
    let th = ddc_ui::theme::of(ui.ctx());
    let ends = match v.t.kind {
        TypeKind::Wall => ["wall_type.wt.exterior", "wall_type.wt.interior"],
        _ => ["rebar.face.top", "rebar.face.bottom"],
    };
    let beside = ui_kit::shared_key_w(ui) - PICTURE_W >= layout::PROP_KEY_MIN;
    let rtl = ui.layout().horizontal_align() == egui::Align::Max;
    let above = (!beside).then(|| {
        let size = egui::vec2(ui.available_width(), control::HIT_MIN * 3.0);
        ui.allocate_exact_size(size, egui::Sense::hover()).0
    });
    let mut margin = egui::Margin::ZERO;
    if beside {
        *(if rtl { &mut margin.right } else { &mut margin.left }) = PICTURE_W as i8;
    }
    let rows = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.weak(tr_str(ru, ends[0]));
        let todo = fields(ui, v, now, rk, ru);
        ui.weak(tr_str(ru, ends[1]));
        todo
    });
    let room = above.unwrap_or_else(|| {
        let r = rows.response.rect;
        let (strip, rest) = r.split_left_right_at_x(if rtl { r.right() - PICTURE_W } else { r.left() + PICTURE_W });
        if rtl { rest } else { strip }
    });
    let shown = typed_layers(ui, v, now, rk);
    let (a, b) = core_range(&shown);
    let parts: Vec<(&str, f64, &str)> = shown
        .iter()
        .map(|l| (l.material.as_str(), l.thickness, v.hatches.get(&l.material).map_or("none", String::as_str)))
        .collect();
    let paper = room.shrink2(egui::vec2(space::XS, space::XS));
    let p = ui.painter().with_clip_rect(room.intersect(ui.clip_rect()));
    p.rect_filled(paper, th.radius("sm"), th.c("canvas.paper"));
    wte::paint_layers(&p, &th, paper.shrink2(egui::vec2(space::MD, space::SM)), true, &parts, Some((a, b)));
    let (first, last) = ((a + 1).to_string(), (b + 1).to_string());
    let mut said = match a == b {
        true => tr_lang(ru, "fam_params.core_one", &[("a", &first)]),
        false => tr_lang(ru, "fam_params.core_many", &[("a", &first), ("b", &last)]),
    };
    if shown != now {
        let sum = display_length(total(&shown), active_units());
        said = format!("{said} \u{b7} {}: {sum}", tr_str(ru, "wall_type.wt.total"));
    }
    let tip = tr_lang(ru, "fam_params.core_tip", &[("name", wte::fn_label(ru, LayerFn::Structure))]);
    ui.add(egui::Label::new(egui::RichText::new(said).weak()).wrap()).on_hover_text(tip);
    rows.inner
}

/// The layers as the texts in the fields make them; a text that is no thickness changes nothing.
fn typed_layers(ui: &egui::Ui, v: &View, now: &[TypeLayer], rk: Rev) -> Vec<TypeLayer> {
    let typed = |field: &str, was: f64| {
        let text = ui.data(|d| d.get_temp::<String>(text_id(v.t, rk, field)))?;
        length_of(&text, was).filter(|_| text.trim() != edit_length(was, active_units()).trim())
    };
    let mut out = now.to_vec();
    for (i, l) in out.iter_mut().enumerate() {
        if let Some(x) = typed(&format!("t{i}"), l.thickness).filter(|x| length_ok(*x)) {
            l.thickness = x;
        }
    }
    let (k, sum) = (core_layer(now), total(now));
    if let Some(x) = typed("total", sum).map(|x| now[k].thickness + x - sum).filter(|x| length_ok(*x)) {
        out[k].thickness = x;
    }
    out
}

/// A dragged layer of a type.
#[derive(Clone, Copy)]
struct LayerDrag(TypeRef, usize);

fn moved<T: Clone>(layers: &[T], from: usize, to: usize) -> Vec<T> {
    let mut out = layers.to_vec();
    let l = out.remove(from);
    out.insert(to, l);
    out
}

/// The handle of layer `i` of `n`; the place the arrow keys send the layer to.
fn grip(ui: &mut egui::Ui, t: TypeRef, i: usize, n: usize, ru: bool) -> Option<usize> {
    let th = ddc_ui::theme::of(ui.ctx());
    let id = |i: usize| egui::Id::new(("ddc.layer_type.grip", t, i));
    let (r, _) = ui.allocate_exact_size(egui::vec2(space::LG, ui.available_height()), egui::Sense::hover());
    let tip = tr_str(ru, "fam_params.move_tip");
    let resp = ui.interact(r, id(i), egui::Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(tip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{} \u{b7} {tip}", i + 1)));
    resp.dnd_set_drag_payload(LayerDrag(t, i));
    let lit = resp.hovered() || resp.has_focus();
    wte::paint_grip(ui.painter(), r, th.c(if lit { "text.primary" } else { "text.secondary" }));
    if resp.clicked() || resp.drag_started() {
        resp.request_focus();
    }
    if !resp.has_focus() {
        return None;
    }
    let line = egui::Stroke::new(stroke::HAIRLINE * 2.0, th.c("accent"));
    ui.painter().rect_stroke(r, th.radius("sm"), line, egui::StrokeKind::Inside);
    ui.memory_mut(|m| m.set_focus_lock_filter(id(i), egui::EventFilter { vertical_arrows: true, ..Default::default() }));
    let (up, down) = ui.input_mut(|x| {
        let mut count = |k| x.count_and_consume_key(egui::Modifiers::NONE, k);
        (count(egui::Key::ArrowUp), count(egui::Key::ArrowDown))
    });
    let to = (i + down).saturating_sub(up).min(n - 1);
    if to == i {
        return None;
    }
    ui.memory_mut(|m| m.request_focus(id(to)));
    Some(to)
}

/// The rows between `top` and the cursor take a layer dropped on them; where it came from.
fn drop_zone(ui: &mut egui::Ui, t: TypeRef, i: usize, top: f32) -> Option<usize> {
    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
    let zone = ui.interact(rect, egui::Id::new(("ddc.layer_type.drop", t, i)), egui::Sense::hover());
    let from = |p: std::sync::Arc<LayerDrag>| (p.0 == t && p.1 != i).then_some(p.1);
    if let Some(k) = zone.dnd_hover_payload::<LayerDrag>().and_then(from) {
        let y = if k > i { rect.top() } else { rect.bottom() };
        let line = egui::Stroke::new(stroke::HAIRLINE * 2.0, ddc_ui::theme::of(ui.ctx()).c("accent"));
        ui.painter().hline(rect.x_range(), y, line);
    }
    zone.dnd_release_payload::<LayerDrag>().and_then(from)
}

/// The function of layer `i`, chosen from the list.
fn function_row(ui: &mut egui::Ui, t: TypeRef, i: usize, now: LayerFn, label: &str, ru: bool) -> Option<LayerFn> {
    let items: Vec<&str> = LayerFn::ALL.iter().map(|f| wte::fn_label(ru, *f)).collect();
    let was = LayerFn::ALL.iter().position(|f| *f == now)?;
    let mut sel = was;
    let th = ddc_ui::theme::of(ui.ctx());
    let want = ddc_ui::widgets::field::dropdown_want(ui, &th, &items, ui_kit::WIDGET_W);
    ui_kit::kv_widget_w(ui, label, want, |ui, w| {
        ddc_ui::widgets::field::dropdown(ui, &th, ("ddc.layer_type.function", t, i), &mut sel, &items, Some(w));
    });
    (sel != was).then(|| LayerFn::ALL[sel])
}

fn fields(ui: &mut egui::Ui, v: &View, now: &[TypeLayer], rk: Rev, ru: bool) -> Option<Change> {
    let u = active_units();
    let mut todo = None;
    let fault = fault_of(ui, v, rk);
    let why = |f: &str| fault.as_ref().filter(|x| x.field == f).map(|x| x.why.as_str());
    let (material, thickness) = (tr_str(ru, "wall_type.wt.h_material"), tr_str(ru, "wall_type.wt.h_thickness"));
    ui_kit::props(ui, "fam_params.layers", |ui| {
        for (i, l) in now.iter().enumerate() {
            let top = ui.cursor().top();
            let change = |label: String, layers, places| {
                Change { field: format!("t{i}"), label, text: edit_length(l.thickness, u), body: Body::Layers(layers, places), sized: None }
            };
            let mut places: Places = (0..now.len()).map(Some).collect();
            let label = format!("{} · {material}", i + 1);
            let mut go = None;
            if let Some(m) = material_row(ui, v, i, &l.material, (now.len() > 1).then_some((now.len(), &mut go)), &label, ru) {
                let mut layers = now.to_vec();
                match m {
                    Some(m) => layers[i].material = m,
                    None => {
                        layers.remove(i);
                        places.remove(i);
                    }
                }
                todo = Some(change(label.clone(), layers, places.clone()));
            }
            if let Some(to) = go {
                todo = Some(change(label, moved(now, i, to), moved(&places, i, to)));
            }
            let label = format!("{} · {}", i + 1, tr_str(ru, "wall_type.wt.h_function"));
            if let Some(f) = function_row(ui, v.t, i, l.function, &label, ru) {
                let mut layers = now.to_vec();
                // the priority follows the function until it is set by hand
                let priority = if l.priority == l.function.priority() { f.priority() } else { l.priority };
                layers[i] = TypeLayer { function: f, priority, guessed: false, ..l.clone() };
                todo = Some(change(label, layers, places.clone()));
            }
            let label = format!("{} · {thickness}", i + 1);
            let f = format!("t{i}");
            if let Some((text, x)) = length_row(ui, v.t, rk, &f, &label, l.thickness, "", why(&f)) {
                todo = Some(Change { field: f, label, text, body: v.body.with_size(i, x), sized: Some(i) });
            }
            if let Some(from) = drop_zone(ui, v.t, i, top) {
                todo = Some(change(format!("{} · {material}", from + 1), moved(now, from, i), moved(&places, from, i)));
            }
        }
        if now.len() > 1 {
            let (k, sum) = (core_layer(now), total(now));
            let label = tr_str(ru, "wall_type.wt.total");
            let tip = tr_lang(ru, "fam_params.total_tip", &[("n", &(k + 1).to_string())]);
            if let Some((text, x)) = length_row(ui, v.t, rk, "total", label, sum, &tip, why("total")) {
                let body = v.body.with_size(k, ((now[k].thickness + x - sum) * 1e7).round() / 1e7);
                todo = Some(Change { field: "total".into(), label: label.into(), text, body, sized: Some(k) });
            }
        }
    });
    todo
}

/// A length field; its text and value once something else was written. "+20" adds.
#[allow(clippy::too_many_arguments)]
fn length_row(
    ui: &mut egui::Ui,
    t: TypeRef,
    rk: Rev,
    field: &str,
    label: &str,
    now: f64,
    tip: &str,
    why: Option<&str>,
) -> Option<(String, f64)> {
    let u = active_units();
    let was = edit_length(now, u);
    let id = text_id(t, rk, field);
    let mut b = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| was.clone());
    let typed = ui_kit::kv_edit_said(ui, label, &mut b, tip, "", why).filter(|x| x.trim() != was.trim());
    ui.data_mut(|d| d.insert_temp(id, b));
    let text = typed?;
    let x = length_of(&text, now);
    // a text that is no length is refused like a length out of range
    Some((text, x.unwrap_or(f64::NAN)))
}

/// The length a text means for a field that holds `now`.
fn length_of(text: &str, now: f64) -> Option<f64> {
    let u = active_units();
    let read = |s: &str| parse_edit_length(s, u).or_else(|| parse_signed_len(s, u).ok());
    match text.trim().strip_prefix('+') {
        Some(add) => read(add.trim()).map(|a| now + a),
        None => read(text.trim()),
    }
}

/// The material `now` of row `i`. One of several layers (their number, and the place the keys send
/// it to) has a handle and the button that removes it (`Some(None)`).
#[allow(clippy::too_many_arguments)]
fn material_row(
    ui: &mut egui::Ui,
    v: &View,
    i: usize,
    now: &str,
    layer: Option<(usize, &mut Option<usize>)>,
    label: &str,
    ru: bool,
) -> Option<Option<String>> {
    let cat = crate::catalog();
    let lang = crate::units::lang_of(ru);
    // a usual material the project writes in other letters stands in the list once
    let other_case = |id: &str| v.materials.iter().any(|m| m != id && m.eq_ignore_ascii_case(id));
    let mut ids: Vec<&str> = MATERIALS.into_iter().filter(|m| *m == now || !other_case(m)).collect();
    for m in &v.materials {
        if !m.trim().is_empty() && !ids.contains(&m.as_str()) {
            ids.push(m);
        }
    }
    let labels: Vec<String> = ids.iter().map(|m| material_label(cat, lang, m)).collect();
    let items: Vec<&str> = labels.iter().map(String::as_str).collect();
    let was = ids.iter().position(|m| *m == now).unwrap_or(0);
    let mut sel = was;
    let mut gone = false;
    let th = ddc_ui::theme::of(ui.ctx());
    let want = ddc_ui::widgets::field::dropdown_want(ui, &th, &items[was..=was], ui_kit::WIDGET_W) + th.d().control_sm + space::LG + space::SM;
    ui_kit::kv_widget_w(ui, label, want, |ui, _| {
        gone = layer.is_some() && ddc_ui::widgets::close_button(ui, tr_str(ru, "wall_type.wt.del_layer")).clicked();
        let hold = if layer.is_some() { space::LG + ui.spacing().item_spacing.x } else { 0.0 };
        let rest = ui.available_width() - hold;
        ddc_ui::widgets::field::dropdown(ui, &th, ("ddc.layer_type.material", v.t, i), &mut sel, &items, Some(rest));
        if let Some((n, go)) = layer {
            *go = grip(ui, v.t, i, n, ru);
        }
    });
    match gone {
        true => Some(None),
        false => (sel != was).then(|| Some(ids[sel].to_string())),
    }
}

fn length_ok(x: f64) -> bool {
    x.is_finite() && (MIN_LAYER_T..=MAX_LAYER_T).contains(&x)
}

/// The range of the typed field: a total carries the layers beside its own one.
fn out_of_range(v: &View, c: &Change, ru: bool) -> Option<String> {
    let k = c.sized?;
    let x = *c.body.clone().size(k)?;
    let Body::Layers(was, _) = &v.body else {
        if x.is_finite() && x > MAX_LEN {
            return Some(tr_lang(ru, "fam_params.at_most", &[("v", &display_length(MAX_LEN, active_units()))]));
        }
        return (!x.is_finite() || x <= 0.0).then(|| tr_str(ru, "type_layers.value.bad").to_string());
    };
    if length_ok(x) {
        return None;
    }
    let show = |x: f64| display_length(x, active_units());
    let beside = if c.field == "total" { total(was) - was[k].thickness } else { 0.0 };
    let reason = tr_str(ru, "wall_type.wt.bad_thickness").to_string();
    let most = tr_lang(ru, "fam_params.at_most", &[("v", &show(MAX_LAYER_T + beside))]);
    if x > MAX_LAYER_T {
        return Some(most);
    }
    if beside > 0.0 && x.is_finite() {
        // the next whole millimetre above the layers that stay
        let least = ((beside * 1000.0 + 1e-6).floor() + 1.0) / 1000.0;
        return Some(tr_lang(ru, "fam_params.at_least", &[("v", &show(least))]));
    }
    Some(format!("{reason} · {most}"))
}

/// Writes one change: the whole type, or only `alone`, which move to a copy of it.
fn apply(ui: &mut egui::Ui, ed: &mut Editor, v: &View, alone: Option<&[El]>, c: &Change, ru: bool) {
    let refused = out_of_range(v, c, ru).or_else(|| no_section(&mut ed.model, v, c, ru));
    let name = match alone {
        Some(_) => copy_name(&ed.model, v, &c.body),
        None => v.name.clone(),
    };
    let pushes = ed.pushes;
    let r = match refused {
        Some(why) => Err(why),
        None => {
            let (t, els, n, body) = (v.t, alone.map(<[El]>::to_vec), name.clone(), c.body.clone());
            try_run(ed, move |m| write(m, t, els.as_deref(), &n, &body)).map_err(|why| {
                let range = model_range(&mut ed.model, v, alone, &name, c, ru);
                range.map_or(why.clone(), |r| format!("{} · {r}", why.trim_end_matches('.')))
            })
        }
    };
    if let Err(why) = r {
        // the typed text stays in its field with the reason
        let key = ed.cache_key();
        let why = crate::units::named_reason(ru, &c.label, &why);
        ui.data_mut(|d| {
            if c.sized.is_some() {
                d.insert_temp(text_id(v.t, key, &c.field), c.text.clone());
            }
            d.insert_temp(fault_id(v.t), Fault { key, field: c.field.clone(), why });
        });
        return;
    }
    let Some(entry) = ed.entry_since(pushes) else {
        return;
    };
    let n = alone.map_or(v.all, <[El]>::len) as u64;
    let now = match alone {
        Some(els) => ed.model.type_ref(els[0].0, els[0].1).ok().flatten().unwrap_or(v.t),
        None => v.t,
    };
    say_changed(ed, entry, n, alone.map(|_| name.as_str()), Some(mark(now)), ru);
    if alone.is_none() {
        say_own_name(ed, v.t, &v.name, ru);
        if let Some(name) = resized(&v.name, &v.body, &c.body) {
            let offer = Rename { entry, t: v.t, name, body: c.body.clone() };
            ui.data_mut(|d| d.insert_temp(egui::Id::new("ddc.layer_type.rename"), offer));
        }
    }
}

/// Adds to the message that the type lost the name `asked`: its sizes are not those of the catalogue.
pub(crate) fn say_own_name(ed: &mut Editor, t: TypeRef, asked: &str, ru: bool) {
    let name = ed.model.type_info(t).ok().flatten().map(|i| i.name);
    let name = name.filter(|n| t.kind == TypeKind::Member && n != asked.trim());
    if let (Some(name), Some(was)) = (name, ed.status.clone()) {
        let said = format!("{was} \u{b7} {}", tr_lang(ru, "fam_params.own_name", &[("name", &name)]));
        if let Some(s) = ed.status_sev.as_mut().filter(|s| s.1 == was) {
            s.1.clone_from(&said);
        }
        ed.status = Some(said);
    }
}

/// Why the sizes do not make a section together (a web wider than its flange), with the range.
fn no_section(m: &mut Model, v: &View, c: &Change, ru: bool) -> Option<String> {
    let k = c.sized?;
    let check = |b: &Body| match b {
        Body::Section(s, _) => s.check().map_err(Error::Invalid),
        Body::Layers(..) => Ok(()),
    };
    check(&c.body).err()?;
    let (was, bad) = (*v.body.clone().size(k)?, *c.body.clone().size(k)?);
    let range = length_range(m, was, bad, ru, |_, x| check(&c.body.with_size(k, x)));
    let why = tr_str(ru, "type_layers.value.bad");
    Some(range.map_or(why.to_string(), |r| format!("{why} · {r}")))
}

/// The range the model takes for a size it refused, by trials nothing is kept of.
fn model_range(m: &mut Model, v: &View, alone: Option<&[El]>, name: &str, c: &Change, ru: bool) -> Option<String> {
    let k = c.sized?;
    let touched = alone.map_or(v.all, <[El]>::len) as u64;
    if touched > TRIAL_ELEMENTS || c.field == "total" {
        return None;
    }
    let (was, bad) = (*v.body.clone().size(k)?, *c.body.clone().size(k)?);
    length_range(m, was, bad, ru, |m, x| write(m, v.t, alone, name, &c.body.with_size(k, x)))
}

fn fam(t: TypeRef) -> Fam {
    match t.kind {
        TypeKind::Wall => Fam::Wall,
        TypeKind::Member => Fam::Member,
        _ => Fam::Slab,
    }
}

fn mark(t: TypeRef) -> Act {
    Act::Type(fam(t), t.id)
}

/// A change waiting for the answer; true: only of the selected ones.
type Asked = (Rev, Change, bool);

/// The elements a change reaches that are not pinned.
fn loose_of(v: &View, own: bool) -> Vec<El> {
    v.loose.iter().filter(|e| !own || v.picked.contains(e)).copied().collect()
}

fn pinned_of(v: &View, own: bool) -> usize {
    let reached = if own { v.picked.len() } else { v.all };
    reached - loose_of(v, own).len()
}

/// The question before a type change that would change pinned elements.
fn ask_pinned(ui: &mut egui::Ui, ed: &mut Editor, v: &View, rk: Rev, ru: bool) {
    let Some((_, c, own)) = ui.data(|d| d.get_temp::<Asked>(asked_id(v.t))).filter(|x| x.0 == rk) else {
        return;
    };
    let th = ddc_ui::theme::of(ui.ctx());
    let (rest, pinned) = (loose_of(v, own), pinned_of(v, own));
    ui.add(egui::Label::new(tr_lang(ru, "fam_params.pinned", &[("n", &pinned.to_string())])).wrap());
    let (mut all, mut loose, mut cancel) = (false, false, false);
    ui.horizontal_wrapped(|ui| {
        all = Button::secondary(tr_str(ru, "fam_params.pinned_all")).show(ui, &th).clicked();
        if !rest.is_empty() {
            loose = Button::secondary(tr_str(ru, "fam_params.pinned_skip")).show(ui, &th).clicked();
        }
        cancel = Button::secondary(tr_str(ru, "pe.cancel")).show(ui, &th).clicked();
    });
    if all || loose || cancel {
        ui.data_mut(|d| {
            d.remove::<Asked>(asked_id(v.t));
            // the field goes back to what the model holds
            d.remove::<String>(text_id(v.t, rk, &c.field));
        });
    }
    if all || loose {
        let alone = if loose { Some(rest.as_slice()) } else { own.then_some(v.picked.as_slice()) };
        apply(ui, ed, v, alone, &c, ru);
    }
}

/// A rename offered after a size changed: taking it redoes that step with the new name.
#[derive(Clone)]
struct Rename {
    entry: u64,
    t: TypeRef,
    name: String,
    body: Body,
}

fn offer_rename(ui: &mut egui::Ui, ed: &mut Editor, v: &View, ru: bool) {
    let key = egui::Id::new("ddc.layer_type.rename");
    let Some(o) = ui.data(|d| d.get_temp::<Rename>(key)) else {
        return;
    };
    if o.t != v.t || ed.top_entry() != Some(o.entry) {
        return;
    }
    let taken = ed.model.types_of(v.t.kind, None).is_ok_and(|all| all.iter().any(|t| t.name == o.name));
    let th = ddc_ui::theme::of(ui.ctx());
    let label = tr_lang(ru, "fam_params.rename", &[("name", &o.name)]);
    if taken || !Button::secondary(&label).show(ui, &th).clicked() {
        return;
    }
    ui.data_mut(|d| d.remove::<Rename>(key));
    let done = rewrite_step(ed, o.entry, move |m| set(m, o.t, &o.name, &o.body));
    if let Some(entry) = done {
        say_changed(ed, entry, v.all as u64, None, Some(mark(v.t)), ru);
    }
}

#[cfg(test)]
#[path = "layer_type_ui_tests.rs"]
mod tests;
