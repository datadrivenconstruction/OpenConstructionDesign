// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! HUD at the cursor: key parameters of the selected elements of one category. For a multi-selection
//! it shows the common value or a "mixed" placeholder; an edit (Enter) applies to all selected in one operation.
use crate::editor::{Editor, Sel};
use crate::shell::panels::{edit_openings, edit_walls};
use crate::shell::EditorApp;
use crate::shell::panels::type_dialog;
use crate::units::{display_length, edit_length, unit_label, Units};
use crate::keep_clear::{self, Mark};
use ddc_ui::theme::{space, Role};
use ddc_ui::widgets::type_pick::{Pick, TypePick};
use ddc_ui::widgets::button::IconButton;
use ddc_ui::widgets::{self, form};

/// Value across the selection: no elements, one common value, or mixed.
#[derive(Clone, Debug, PartialEq)]
pub enum Mixed<T> {
    Empty,
    Same(T),
    Various,
}

pub fn mixed<T: PartialEq>(vals: impl IntoIterator<Item = T>) -> Mixed<T> {
    let mut it = vals.into_iter();
    let Some(first) = it.next() else {
        return Mixed::Empty;
    };
    if it.all(|v| v == first) {
        Mixed::Same(first)
    } else {
        Mixed::Various
    }
}

/// Lengths match to 1 µm (model values after input rounding).
pub fn mixed_len(vals: impl IntoIterator<Item = f64>) -> Mixed<f64> {
    let v: Vec<f64> = vals.into_iter().collect();
    match v.first() {
        None => Mixed::Empty,
        Some(&a) if v.iter().all(|b| (b - a).abs() < 1e-6) => Mixed::Same(a),
        _ => Mixed::Various,
    }
}

/// What the field edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    WallHeight,
    /// Index into the opening's [width, height, sill].
    Opening(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Len(Mixed<f64>),
    AreaSum(f64),
    Text(Mixed<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// Label key `quick.hud.*`.
    pub key: &'static str,
    pub val: Val,
    pub edit: Option<Target>,
}

/// Selection parameters: category of the first element, its id, fields; for walls, the common type.
#[derive(Clone, Debug, PartialEq)]
pub struct Hud {
    pub cat: &'static str,
    pub ids: Vec<i64>,
    /// Total selected (across all categories).
    pub total: usize,
    pub wall_type: Option<Mixed<i64>>,
    pub fields: Vec<Field>,
}

fn id_of(s: &Sel) -> Option<i64> {
    match s {
        Sel::Wall(i)
        | Sel::Opening(i)
        | Sel::Curtain(i)
        | Sel::Slab(i)
        | Sel::Room(i)
        | Sel::Mass(i)
        | Sel::Mep(i)
        | Sel::Comp(i)
        | Sel::Body(_, i)
        | Sel::Ext(_, i) => Some(*i),
        _ => None,
    }
}

pub fn build(ed: &Editor) -> Option<Hud> {
    let first = *ed.selection.first()?;
    let cat = crate::selection::category(ed, first);
    let ids: Vec<i64> = ed
        .selection
        .iter()
        .filter(|s| crate::selection::category(ed, **s) == cat)
        .filter_map(id_of)
        .collect();
    let mut h = Hud {
        cat,
        ids: ids.clone(),
        total: ed.selection.len(),
        wall_type: None,
        fields: vec![],
    };
    let f = |key, val, edit| Field { key, val, edit };
    match cat {
        "wall" => {
            let ws: Vec<&crate::editor::Wall> =
                ed.walls.iter().filter(|w| ids.contains(&w.id)).collect();
            h.wall_type = Some(mixed(ws.iter().map(|w| w.wall_type)));
            h.fields.push(f(
                "quick.hud.height",
                Val::Len(mixed_len(ws.iter().map(|w| w.height))),
                Some(Target::WallHeight),
            ));
            h.fields.push(f(
                "quick.hud.length",
                Val::Len(mixed_len(ws.iter().map(|w| (w.b - w.a).len()))),
                None,
            ));
        }
        "door" | "window" | "opening" => {
            let os: Vec<_> = ids.iter().filter_map(|i| ed.opening(*i)).collect();
            let parts: [(&'static str, fn(&crate::opening_tool::Placed) -> f64); 3] = [
                ("quick.hud.width", |o| o.width),
                ("quick.hud.height", |o| o.height),
                ("quick.hud.sill", |o| o.sill),
            ];
            for (k, (key, get)) in parts.into_iter().enumerate() {
                h.fields.push(f(
                    key,
                    Val::Len(mixed_len(os.iter().map(|o| get(o)))),
                    Some(Target::Opening(k)),
                ));
            }
        }
        "floor" => {
            let ss: Vec<_> = ed.slabs.iter().filter(|s| ids.contains(&s.id)).collect();
            h.fields.push(f(
                "quick.hud.thickness",
                Val::Len(mixed_len(ss.iter().map(|s| s.thickness))),
                None,
            ));
            h.fields.push(f(
                "quick.hud.area",
                Val::AreaSum(ss.iter().map(|s| s.area).sum()),
                None,
            ));
        }
        "room" => {
            let rs: Vec<_> = ed.rooms.iter().filter(|r| ids.contains(&r.id)).collect();
            h.fields.push(f(
                "quick.hud.name",
                Val::Text(mixed(rs.iter().map(|r| r.name.clone()))),
                None,
            ));
        }
        "curtain" => {
            let cs: Vec<_> = ed.curtains.iter().filter(|c| ids.contains(&c.id)).collect();
            h.fields.push(f(
                "quick.hud.length",
                Val::Len(mixed_len(cs.iter().map(|c| c.length()))),
                None,
            ));
        }
        _ => {}
    }
    Some(h)
}

/// Value text: for editing, a number in input units; otherwise with the unit.
pub fn text(v: &Val, u: Units, editable: bool, various: &str) -> String {
    match v {
        Val::Len(Mixed::Same(x)) if editable => edit_length(*x, u),
        Val::Len(Mixed::Same(x)) => display_length(*x, u),
        Val::AreaSum(a) => crate::unit_text::area_ui(*a),
        Val::Text(Mixed::Same(s)) => s.clone(),
        Val::Len(Mixed::Various) | Val::Text(Mixed::Various) => various.to_string(),
        Val::Len(Mixed::Empty) | Val::Text(Mixed::Empty) => "—".into(),
    }
}

/// Apply the entered value to all HUD elements; false means it did not parse or nothing changed.
pub fn commit(ed: &mut Editor, h: &Hud, t: Target, input: &str, u: Units) -> bool {
    let mark = crate::units::ui_decimal_mark();
    let v = match crate::units::parse_edit_length_lang(input, u, &crate::expr_field::Scope::none(), mark) {
        Ok(v) => v,
        Err(e) => {
            // a value the checks refuse (0, garbage) is a refusal like a refused size
            ed.say(crate::status::Severity::Refusal, e.in_unit_field(crate::units::UnitField::Value, crate::ui_is_ru()));
            return false;
        }
    };
    match t {
        Target::WallHeight => edit_walls(ed, &h.ids, None, Some(v)),
        Target::Opening(_) if v > super::args::LEN_MAX / 5.0 => false,
        Target::Opening(k) => {
            let mut dims = [None; 3];
            dims[k.min(2)] = Some(v);
            edit_openings(ed, &h.ids, dims)
        }
    }
}

pub fn commit_type(ed: &mut Editor, h: &Hud, ty: i64) -> bool {
    h.cat == "wall" && edit_walls(ed, &h.ids, Some(ty), None)
}

/// HUD position and input buffers.
#[derive(Clone, Debug, Default)]
pub struct Ui {
    pub at: Option<egui::Pos2>,
    /// Hidden via the close button until the selection changes.
    pub closed: bool,
    pub bufs: Vec<String>,
    pub for_ids: Vec<i64>,
    /// HUD rect in the previous frame: a press on it does not hide the HUD.
    pub rect: Option<egui::Rect>,
    /// Canvas and corner overlays the last frame placed the HUD against.
    pub canvas: Option<egui::Rect>,
    pub corner: Vec<egui::Rect>,
    /// The view the HUD stands in (from the last selection change).
    pub area: Option<egui::Rect>,
    /// Where the pointer picked the selection: the next click there is not for the HUD.
    pub from: Option<egui::Pos2>,
    /// Where the HUD stands; it stays until something it may not cover comes under it.
    pub spot: Option<Spot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Place asked for and the room it was chosen in.
    want: egui::Pos2,
    inner: egui::Rect,
    pub at: egui::Pos2,
}

/// Room kept free on each side of the picked point, px.
const PICK: egui::Vec2 = egui::vec2(14.0, 14.0);
/// Two usual labels of the pointer, which appear after the HUD: snap, and hover in two lines.
const HINTS: [egui::Vec2; 2] = [egui::vec2(150.0, 26.0), egui::vec2(200.0, 48.0)];

impl Ui {
    /// Where a HUD of `size` asked at `want` stands: where it stood, as long as that is free (or
    /// `hold`: it is being used), else the nearest free spot. The bottom row of the view is kept
    /// free before dimensions, those before the text at the cursor.
    pub fn settle(
        &mut self,
        want: egui::Pos2,
        size: egui::Vec2,
        inner: egui::Rect,
        marks: &[(Mark, egui::Rect)],
        hold: bool,
    ) -> egui::Pos2 {
        let row = keep_clear::of(marks, &[Mark::Row], inner);
        let firm = keep_clear::of(marks, &[Mark::Row, Mark::Dim], inner);
        if let Some(s) = self.spot.filter(|s| s.want == want && s.inner == inner) {
            let r = egui::Rect::from_min_size(s.at, size);
            if hold || (inner.contains_rect(r) && !keep_clear::touches(r, &firm)) {
                return s.at;
            }
        }
        let mut first = keep_clear::of(marks, &[Mark::Row, Mark::Dim, Mark::Cursor], inner);
        let view = inner.expand(EDGE);
        first.extend(self.from.iter().flat_map(|p| crate::cursor_labels::stack(*p, &HINTS, view)));
        let pick = self.from.map(|p| egui::Rect::from_center_size(p, 2.0 * PICK));
        let with = |m: &[egui::Rect]| [m, pick.as_slice()].concat();
        let sets = [with(&first), with(&firm), firm, row];
        let free = sets.iter().find_map(|taken| keep_clear::spot(want, size, inner, taken));
        let at = free.unwrap_or_else(|| place(want, size, inner.expand(EDGE), &[]));
        self.spot = Some(Spot { want, inner, at });
        at
    }
}

/// A press that starts on the HUD itself or on a popup layer (type list) does not hide the HUD;
/// a press in the view (drawing, box select) hides it.
pub fn press_keeps(
    rect: Option<egui::Rect>,
    origin: Option<egui::Pos2>,
    layer: Option<egui::Order>,
) -> bool {
    let Some(o) = origin else { return false };
    rect.is_some_and(|r| r.expand(2.0).contains(o))
        || matches!(
            layer,
            Some(egui::Order::Foreground | egui::Order::Tooltip | egui::Order::Debug)
        )
}

impl Ui {
    /// Selection changed: HUD goes to the cursor (inside the view), buffers are reset.
    pub fn moved(&mut self, pointer: Option<egui::Pos2>, area: egui::Rect) {
        self.closed = false;
        self.bufs.clear();
        self.for_ids.clear();
        self.area = Some(area);
        self.spot = None;
        self.from = pointer.filter(|p| area.contains(*p));
        // without a pointer in the view: the second canvas bar row, under the first bar
        let p = pointer
            .filter(|p| area.contains(*p))
            .map(|p| p + egui::vec2(18.0, 22.0))
            .unwrap_or(crate::ui_kit::canvas_bar_pos(area, 1));
        let max = egui::pos2(area.right() - 380.0, area.bottom() - 48.0);
        self.at = Some(egui::pos2(
            p.x.min(max.x).max(area.left() + 4.0),
            p.y.min(max.y).max(area.top() + 4.0),
        ));
    }
}

/// Without a value or a type the HUD would only repeat the option bar's "Stairs: 1" chip.
pub fn worth_showing(h: &Hud) -> bool {
    h.wall_type.is_some() || !h.fields.is_empty()
}

/// Canvas edge to an overlay, and the step between overlays stacked in one corner.
pub const EDGE: f32 = ddc_ui::theme::space::MD;
pub const STEP: f32 = ddc_ui::theme::space::SM;

fn corner_id() -> egui::Id {
    egui::Id::new("ddc.canvas.corner_tl")
}

/// A canvas overlay that lives in the top-left corner (the 3D view bar) reports its rect each
/// frame; the edit HUD stacks below it instead of under or over it.
pub fn reserve_corner(ctx: &egui::Context, rect: egui::Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let v = d.get_temp_mut_or_default::<(u64, Vec<egui::Rect>)>(corner_id());
        if v.0 != pass {
            *v = (pass, vec![]);
        }
        v.1.push(rect);
    });
}

/// Corner rects reported this frame or the last one (draw order may put them after the HUD).
pub fn corner_rects(ctx: &egui::Context) -> Vec<egui::Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(corner_id()))
        .filter(|(p, _)| *p + 1 >= pass)
        .map(|(_, v)| v)
        .unwrap_or_default()
}

/// Where a HUD of `size` goes when asked for `at`: inside `canvas` less the edge, below every
/// corner overlay it would touch.
pub fn place(
    at: egui::Pos2,
    size: egui::Vec2,
    canvas: egui::Rect,
    corner: &[egui::Rect],
) -> egui::Pos2 {
    let inner = canvas.shrink(EDGE);
    let mut p = at;
    for _ in 0..corner.len() + 1 {
        let r = egui::Rect::from_min_size(p, size);
        let hit = corner.iter().filter(|c| c.expand(STEP - 0.5).intersects(r));
        match hit.map(|c| c.bottom()).reduce(f32::max) {
            Some(b) => p.y = b + STEP,
            None => break,
        }
    }
    egui::pos2(
        p.x.min(inner.right() - size.x).max(inner.left()),
        p.y.min(inner.bottom() - size.y).max(inner.top()),
    )
}

/// Which parts fit `avail`: (type kept, fields kept). `fixed` is the head and close button,
/// `more` the "…" that stands for what left. Fields leave from the last (Length, then Height),
/// then the type; the head and the count always stay.
pub fn fit(avail: f32, fixed: f32, ty: Option<f32>, fields: &[f32], more: f32) -> (bool, usize) {
    let total = |t: bool, n: usize| {
        let gone = n < fields.len() || (ty.is_some() && !t);
        fixed
            + if t { ty.unwrap_or(0.0) } else { 0.0 }
            + fields[..n].iter().sum::<f32>()
            + if gone { more } else { 0.0 }
    };
    let (mut t, mut n) = (ty.is_some(), fields.len());
    while total(t, n) > avail {
        if n > 0 {
            n -= 1;
        } else if t {
            t = false;
        } else {
            break;
        }
    }
    (t, n)
}

/// A window, modal or not, covers `r`: canvas overlays never draw over windows.
pub(crate) fn under_a_window(ctx: &egui::Context, r: egui::Rect, own: egui::Id) -> bool {
    ctx.memory(|m| {
        m.top_modal_layer().is_some()
            || m.areas().visible_layer_ids().into_iter().any(|l| {
                l.order == egui::Order::Middle
                    && l.id != own
                    && l.id != egui::Id::new("ddc.quick.bar")
                    && m.area_rect(l.id).is_some_and(|w| w.intersects(r))
            })
    })
}

/// The toast stack of the last frame: it lies over the HUD and would take its clicks.
fn toasts(ctx: &egui::Context) -> Option<egui::Rect> {
    let layer = egui::LayerId::new(ddc_ui::z::Z::Toast.order(), egui::Id::new("ddc.toasts"));
    ctx.memory(|m| m.areas().is_visible(&layer).then(|| m.area_rect(layer.id)).flatten())
}

pub fn ui(app: &mut EditorApp, ctx: &egui::Context, canvas: egui::Rect, fire: &mut Vec<String>) {
    // stays None unless the HUD is drawn this frame
    let last = app.quick.hud.rect.take();
    app.quick.hud.canvas = Some(canvas);
    if app.quick.ux.hud_off
        || app.quick.hud.closed
        || app.ed.selection.is_empty()
        || app.quick.menu.is_some()
        || !super::idle(app)
    {
        return;
    }
    let press = ctx.input(|i| i.pointer.primary_down().then(|| i.pointer.press_origin()));
    if let Some(origin) = press {
        let layer = origin.and_then(|o| ctx.layer_id_at(o)).map(|l| l.order);
        if !press_keeps(last, origin, layer) {
            return;
        }
    }
    let Some(at) = app.quick.hud.at else { return };
    let Some(h) = build(&app.ed) else { return };
    // the bar over the selection says it all: a second card only when the person asked for it
    if !worth_showing(&h) || app.bar_holds() && !app.quick.ux.hud_pinned {
        return;
    }
    if app.quick.hud.for_ids != h.ids || app.quick.hud.bufs.len() != h.fields.len() {
        app.quick.hud.for_ids = h.ids.clone();
        let u = app.ed.tool.units;
        app.quick.hud.bufs = h.fields.iter().map(|f| field_text(&f.val, u)).collect();
    }
    let u = app.ed.tool.units;
    let c = &app.sh.cat;
    let various = c.t("quick.various");
    let mut commit_at: Option<usize> = None;
    let mut new_type: Option<i64> = None;
    let mut close = false;
    let head = if h.total > h.ids.len() {
        c.tf(
            "quick.hud.head_more",
            &[
                ("cat", &c.t(&format!("quick.cat.{}", h.cat))),
                ("n", &h.ids.len().to_string()),
                ("all", &h.total.to_string()),
            ],
        )
    } else {
        c.tf(
            "quick.hud.head",
            &[
                ("cat", &c.t(&format!("quick.cat.{}", h.cat))),
                ("n", &h.ids.len().to_string()),
            ],
        )
    };
    let head = ddc_ui::rtl::display(&head).into_owned();
    // what fits the canvas: the HUD never reaches past it (narrow canvas in the AI modes)
    let style = ctx.style();
    let font = egui::TextStyle::Body.resolve(&style);
    let w = |s: &str| {
        ctx.fonts(|f| f.layout_no_wrap(s.to_string(), font.clone(), egui::Color32::PLACEHOLDER))
            .size()
            .x
    };
    let sp = style.spacing.item_spacing.x;
    let field_w: Vec<f32> = h
        .fields
        .iter()
        .map(|fl| {
            let v = if fl.edit.is_some() {
                FIELD_W + 2.0 * style.spacing.button_padding.x
            } else {
                w(&text(&fl.val, u, false, &various))
            };
            w(&c.t(fl.key)).min(LABEL_MAX) + sp + v + sp + w(unit_label(u)) + sp
        })
        .collect();
    let type_w = h
        .wall_type
        .as_ref()
        .map(|_| w(&c.t("quick.hud.type")).min(LABEL_MAX) + sp + TYPE_W + sp);
    let frame_w = 2.0 * (8.0 + 1.0);
    let ask = super::menu::available(app, ASK).then(|| (super::label(app, ASK), super::keys_text(app, ASK)));
    let tools_w = tools_width(ask.is_some(), space::SM);
    let fixed = frame_w + w(&head) + sp + ddc_ui::theme::control::HIT_MIN + tools_w;
    let more_w = w("\u{2026}") + 2.0 * sp;
    let avail = (canvas.width() - 2.0 * EDGE).max(0.0);
    if avail < ddc_ui::theme::control::HIT_MIN {
        return;
    }
    let (keep_type, keep_n) = fit(avail, fixed, type_w, &field_w, more_w);
    let hidden: Vec<String> = h
        .wall_type
        .iter()
        .filter(|_| !keep_type)
        .map(|_| c.t("quick.hud.type"))
        .chain(h.fields[keep_n..].iter().map(|fl| c.t(fl.key)))
        .collect();
    let more_tip = c.tf("quick.hud.more", &[("names", &hidden.join(", "))]);
    let id = egui::Id::new("ddc.quick.hud");
    let guess = fixed
        + type_w.filter(|_| keep_type).unwrap_or(0.0)
        + field_w[..keep_n].iter().sum::<f32>();
    let size = last
        .map_or(egui::vec2(guess, 36.0), |r| r.size())
        .min(egui::vec2(avail, canvas.height()));
    // inside the view, clear of the panels beside it, then clear of the corner bars
    let at = app.quick.hud.area.map_or(at, |area| fit_in(at, size, area));
    let corner = corner_rects(ctx);
    let at = place(at, size, canvas, &corner);
    // … and off the marks of the view: its bottom row and the dimensions of the selection
    let marks: Vec<_> =
        keep_clear::marks(ctx).into_iter().chain(corner.iter().chain(&toasts(ctx)).map(|r| (Mark::Row, *r))).collect();
    let edge = canvas.shrink(EDGE);
    let inner = app.quick.hud.area.map_or(edge, |a| edge.intersect(a.shrink(space::XS)));
    let in_use = crate::shell::pane_focus::keys_taken(ctx)
        || ctx.input(|i| i.pointer.any_down())
        || egui::Popup::is_any_open(ctx);
    let at = app.quick.hud.settle(at, size, inner, &marks, in_use);
    app.quick.hud.corner = corner;
    if under_a_window(ctx, egui::Rect::from_min_size(at, size), id) {
        return;
    }
    let th = ddc_ui::theme::of(ctx);
    let ru = c.lang == ddc_ui::Lang::Ru;
    let rows = h
        .wall_type
        .as_ref()
        .map(|_| crate::shell::panels::type_items::items(&app.ed.types, u, ru));
    let first_type = app.ed.types.first().map(|t| t.id);
    let mut edit_type = None;
    let close_tip = c.t("quick.hud.close");
    let all_tip = c.t("quick.hud.all");
    let (mut asked, mut open_menu) = (false, None);
    let type_label = c.t("quick.hud.type");
    let labels: Vec<String> = h.fields.iter().map(|f| c.t(f.key)).collect();
    let bufs = &mut app.quick.hud.bufs;
    let mut focused = vec![false; h.fields.len()];
    let shown_rect = egui::Area::new(id)
        .fixed_pos(at)
        .constrain_to(canvas.shrink(EDGE))
        // canvas overlay order; windows over it hide it (`under_a_window`)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_clip_rect(canvas);
            ui.set_max_width(avail);
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::symmetric(space::SM as i8, space::XXS as i8))
                .show(ui, |ui| {
                    form::inline(ui, &th, |ui| {
                        ui.spacing_mut().item_spacing.x = space::SM;
                        let title = th.font(Role::Label);
                        let col = th.sem().text_primary;
                        ui.label(egui::RichText::new(head).font(title).color(col));
                        let shown_type = h.wall_type.as_ref().filter(|_| keep_type);
                        if let (Some(mt), Some(rows)) = (shown_type, &rows) {
                            widgets::vdivider(ui, &th, th.d().control);
                            form::label(ui, &th, &type_label, LABEL_MAX);
                            let cur = match mt {
                                Mixed::Same(id) => Some(*id),
                                _ => None,
                            };
                            let texts = crate::shell::panels::type_items::texts(ru);
                            let pick = TypePick::new("ddc.quick.hud.type", rows, cur)
                                .texts(texts)
                                .width(TYPE_W)
                                .show(ui, &th);
                            match pick {
                                Some(Pick::Id(id)) => new_type = Some(id),
                                Some(Pick::EditType) => edit_type = cur.or(first_type),
                                None => {}
                            }
                        }
                        for (i, fl) in h.fields.iter().enumerate().take(keep_n) {
                            let lab = form::label(ui, &th, &labels[i], LABEL_MAX);
                            let editable = fl.edit.is_some();
                            if !editable {
                                // read-only: plain text, never a frame that invites typing
                                let shown = text(&fl.val, u, false, &various);
                                let (n, unit) = crate::ui_kit::split_unit(&shown);
                                form::value(ui, &th, n, None);
                                if !unit.is_empty() {
                                    form::unit(ui, &th, unit);
                                }
                                continue;
                            }
                            let hint = if matches!(fl.val, Val::Len(Mixed::Various)) {
                                various.as_str()
                            } else {
                                ""
                            };
                            let f = widgets::TextField::new(&mut bufs[i])
                                .id_salt(("ddc.quick.hud.field", i))
                                .labelled_by(lab.id, &labels[i])
                                .right_aligned()
                                .hint(hint)
                                .width(FIELD_W)
                                .show(ui, &th);
                            form::unit(ui, &th, unit_label(u));
                            focused[i] = f.response.has_focus();
                            if f.committed && !f.cancelled {
                                commit_at = Some(i);
                            }
                        }
                        if !hidden.is_empty() {
                            ui.label(egui::RichText::new("\u{2026}").weak())
                                .on_hover_text(&more_tip);
                        }
                        widgets::vdivider(ui, &th, th.d().control);
                        if let Some((tip, keys)) = &ask {
                            let b = IconButton::new(ddc_ui::icons::ctl::AI, tip).keys(keys);
                            asked = widgets::with_icons(ctx, |icons| b.show(ui, &th, icons)).clicked();
                        }
                        let b = IconButton::new(ddc_ui::icons::ctl::CHEVRON_DOWN, &all_tip);
                        let r = widgets::with_icons(ctx, |icons| b.show(ui, &th, icons));
                        if r.clicked() {
                            open_menu = Some(r.rect.left_bottom());
                        }
                        if widgets::close_button(ui, &close_tip).clicked() {
                            close = true;
                        }
                    });
                });
        })
        .response
        .rect;
    app.quick.hud.rect = Some(shown_rect);
    if asked {
        fire.push(ASK.into());
    }
    if let Some(p) = open_menu {
        super::menu::open_at(app, p);
    }
    if close {
        app.quick.hud.closed = true;
    }
    if let Some(t) = new_type {
        commit_type(&mut app.ed, &h, t);
    }
    if let Some(id) = edit_type {
        crate::shell::panels::with_type_dialog(&app.ed, type_dialog::Fam::Wall, id);
    }
    if let Some(i) = commit_at {
        let input = app.quick.hud.bufs[i].clone();
        let shown = text(&h.fields[i].val, u, true, &various);
        if let Some(t) = h.fields[i].edit {
            let typed = !input.trim().is_empty() && input.trim() != shown;
            if typed && !commit(&mut app.ed, &h, t, &input, u) {
                super::toast(
                    app,
                    ddc_ui::notify::Level::Warning,
                    "quick.hud.bad",
                    &[("v", &input)],
                );
            }
        }
    }
    // a field not being typed in shows the stored value (blank for different values)
    let fresh = build(&app.ed).filter(|n| n.fields.len() == app.quick.hud.bufs.len());
    if let Some(n) = fresh {
        for (i, fl) in n.fields.iter().enumerate() {
            if !focused[i] && fl.edit.is_some() {
                app.quick.hud.bufs[i] = field_text(&fl.val, u);
            }
        }
    }
}

const ASK: &str = "ai.ask";

/// Room of the divider and the buttons after the fields: "ask the AI" where it exists, and the
/// menu of the selection.
fn tools_width(ask: bool, gap: f32) -> f32 {
    let n = if ask { 2.0 } else { 1.0 };
    n * (ddc_ui::theme::control::HIT_MIN + gap) + 2.0 * gap
}

/// Widest label of the HUD before it ends with «…».
const LABEL_MAX: f32 = 160.0;
/// Type picker and number field widths of the HUD.
const TYPE_W: f32 = 160.0;
const FIELD_W: f32 = 80.0;

/// Text an editable HUD field holds while it is not being typed in: the shared value in input
/// units, or nothing when the selected elements differ (the hint says so).
pub fn field_text(v: &Val, u: Units) -> String {
    match v {
        Val::Len(Mixed::Same(x)) => edit_length(*x, u),
        _ => String::new(),
    }
}

/// Top-left corner of a HUD of `size` asked at `at`, moved inside `area` (the view) with a
/// small margin, so it never covers the panels beside the view.
pub fn fit_in(at: egui::Pos2, size: egui::Vec2, area: egui::Rect) -> egui::Pos2 {
    let m = space::XS;
    let x = at.x.min(area.right() - size.x - m).max(area.left() + m);
    let y = at.y.min(area.bottom() - size.y - m).max(area.top() + m);
    egui::pos2(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wall_tool::{Event, Mode};
    use ddc_geom::v2;

    fn room() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.set_mode(Mode::Rect);
        ed.handle(Event::Press(v2(0.0, 0.0)));
        ed.handle(Event::Release(v2(6.0, 4.0)));
        ed.set_mode(Mode::Select);
        ed
    }

    #[test]
    fn mixed_values() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        assert_eq!(mixed(Vec::<i32>::new()), Mixed::Empty);
        assert_eq!(mixed([2, 2, 2]), Mixed::Same(2));
        assert_eq!(mixed(["a", "b"]), Mixed::Various);
        assert_eq!(mixed_len([3.0, 3.0 + 1e-9]), Mixed::Same(3.0));
        assert_eq!(mixed_len([3.0, 2.5]), Mixed::Various);
        let v = Val::Len(Mixed::Various);
        assert_eq!(text(&v, Units::Metric, true, "<\u{440}\u{430}\u{437}\u{43d}\u{44b}\u{435}>"), "<\u{440}\u{430}\u{437}\u{43d}\u{44b}\u{435}>");
        assert_eq!(
            text(&Val::Len(Mixed::Same(2.8)), Units::Metric, true, "-"),
            "2\u{a0}800"
        );
        assert_eq!(
            text(&Val::Text(Mixed::Empty), Units::Metric, false, "-"),
            "—"
        );
    }

    #[test]
    fn a_hud_with_nothing_to_show_does_not_repeat_the_option_bar_chip() {
        let mut ed = room();
        ed.selection = ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
        assert!(worth_showing(&build(&ed).unwrap()), "walls: height, length, type");
        let bare = Hud { cat: "stair", ids: vec![1], total: 1, wall_type: None, fields: vec![] };
        assert!(!worth_showing(&bare), "a stair has no HUD value: the chip says it all");
    }

    #[test]
    fn mixed_value_edit_one_undo_step() {
        let mut ed = room();
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
        assert!(edit_walls(&mut ed, &ids[..1], None, Some(2.5)));
        ed.selection = ids.iter().map(|i| Sel::Wall(*i)).collect();
        let h = build(&ed).unwrap();
        assert_eq!((h.cat, h.ids.len(), h.total), ("wall", 4, 4));
        assert!(matches!(h.wall_type, Some(Mixed::Same(_))));
        assert_eq!(h.fields[0].val, Val::Len(Mixed::Various));
        assert_eq!(h.fields[0].edit, Some(Target::WallHeight));
        // lengths 6 and 4 m differ, read-only
        assert_eq!(h.fields[1].val, Val::Len(Mixed::Various));
        assert_eq!(h.fields[1].edit, None);
        let d0 = ed.undo_len();
        assert!(commit(
            &mut ed,
            &h,
            Target::WallHeight,
            "2800",
            Units::Metric
        ));
        assert_eq!(ed.undo_len(), d0 + 1);
        let h2 = build(&ed).unwrap();
        assert_eq!(h2.fields[0].val, Val::Len(Mixed::Same(2.8)));
        // repeating the same value writes nothing; garbage is not parsed
        assert!(!commit(
            &mut ed,
            &h2,
            Target::WallHeight,
            "2800",
            Units::Metric
        ));
        assert!(!commit(
            &mut ed,
            &h2,
            Target::WallHeight,
            "abc",
            Units::Metric
        ));
        assert_eq!(ed.undo_len(), d0 + 1);
        ed.undo();
        let h3 = build(&ed).unwrap();
        assert_eq!(h3.fields[0].val, Val::Len(Mixed::Various));
        let n25 = ed
            .walls
            .iter()
            .filter(|w| (w.height - 2.5).abs() < 1e-9)
            .count();
        assert_eq!(n25, 1);
        // type for all in one operation; mixed selection: the HUD follows the first category
        let w0 = ed.walls[0].wall_type;
        if let Some(t) = ed.types.iter().map(|t| t.id).find(|t| *t != w0) {
            assert!(commit_type(&mut ed, &h3, t));
            assert_eq!(ed.undo_len(), d0 + 1);
            assert!(ed.walls.iter().all(|w| w.wall_type == t));
        }
        let same = ed.walls[0].wall_type;
        assert!(!commit_type(&mut ed, &h3, same));
        ed.selection.push(Sel::Room(999));
        let h4 = build(&ed).unwrap();
        assert_eq!((h4.ids.len(), h4.total), (4, 5));
        ed.selection.clear();
        assert!(build(&ed).is_none());
    }

    #[test]
    fn hud_stays_inside_the_view_and_off_the_panels() {
        let view = egui::Rect::from_min_max(egui::pos2(236.0, 270.0), egui::pos2(1140.0, 870.0));
        let size = egui::vec2(530.0, 32.0);
        let at = fit_in(egui::pos2(708.0, 312.0), size, view);
        let r = egui::Rect::from_min_size(at, size);
        assert!(view.contains_rect(r), "{r:?} leaves {view:?}");
        assert_eq!(at.y, 312.0, "only moved sideways");
        let at = fit_in(egui::pos2(100.0, 900.0), size, view);
        assert!(view.contains_rect(egui::Rect::from_min_size(at, size)), "{at:?}");
        let three = field_text(&Val::Len(Mixed::Same(3.0)), Units::Metric);
        assert_eq!(three, edit_length(3.0, Units::Metric));
        assert!(three.starts_with('3') && three.ends_with("000"), "{three}");
        assert_eq!(field_text(&Val::Len(Mixed::Various), Units::Metric), "");
    }

    #[test]
    fn press_on_hud_or_popup_keeps_it() {
        let r = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(300.0, 30.0));
        let bg = Some(egui::Order::Background);
        assert!(press_keeps(Some(r), Some(egui::pos2(150.0, 110.0)), bg));
        // the popup type list is outside the HUD rect but on the top layer
        assert!(press_keeps(
            Some(r),
            Some(egui::pos2(150.0, 300.0)),
            Some(egui::Order::Foreground)
        ));
        // a press in the view hides it
        assert!(!press_keeps(Some(r), Some(egui::pos2(500.0, 500.0)), bg));
        assert!(!press_keeps(None, Some(egui::pos2(150.0, 110.0)), bg));
        assert!(!press_keeps(Some(r), None, None));
    }

    #[test]
    fn new_categories_have_ids_and_labels() {
        for s in [Sel::Mass(3), Sel::Mep(4), Sel::Comp(5)] {
            assert!(id_of(&s).is_some(), "{s:?}");
        }
        for lang in [ddc_ui::Lang::Ru, ddc_ui::Lang::En] {
            let c = ddc_ui::Catalog::new(lang);
            for cat in crate::selection::CATEGORIES {
                let k = format!("quick.cat.{cat}");
                assert!(c.table(lang).contains_key(&k), "{k}");
            }
        }
    }

    #[test]
    fn fields_leave_length_first_then_height_then_type() {
        let f = [60.0, 70.0];
        assert_eq!(fit(1000.0, 100.0, Some(200.0), &f, 20.0), (true, 2));
        assert_eq!(fit(429.0, 100.0, Some(200.0), &f, 20.0), (true, 1), "Length leaves");
        assert_eq!(fit(379.0, 100.0, Some(200.0), &f, 20.0), (true, 0), "then Height");
        assert_eq!(fit(200.0, 100.0, Some(200.0), &f, 20.0), (false, 0));
        assert_eq!(fit(10.0, 100.0, None, &f, 20.0), (false, 0), "the head always stays");
    }

    fn hud_app(size: egui::Vec2) -> (EditorApp, egui::Context, f64) {
        let mut a = EditorApp::new(room(), None, "test".into());
        a.welcome_closed = true;
        a.chrome.start.open = false;
        // the first-start wizard is a modal: the HUD never draws under one
        a.chrome.onboard.quiet = true;
        // the HUD is the card of a person who hid the bar over the selection
        a.prefs.ctx_bar = "hidden".into();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut t = 0.0;
        frames(&mut a, &ctx, size, &mut t, vec![]);
        // the pointer is in the view, as after a click on the wall
        let p = a.quick.hud.canvas.expect("the window is drawn").center();
        frames(&mut a, &ctx, size, &mut t, vec![egui::Event::PointerMoved(p)]);
        a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
        frames(&mut a, &ctx, size, &mut t, vec![]);
        (a, ctx, t)
    }

    fn frames(a: &mut EditorApp, ctx: &egui::Context, size: egui::Vec2, t: &mut f64, ev: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        let mut found = vec![];
        for i in 0..4 {
            *t += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(*t),
                events: if i == 0 { ev.clone() } else { vec![] },
                ..Default::default()
            };
            let out = ctx.run(input, |c| a.ui(c, None));
            let nodes = out.platform_output.accesskit_update.map(|u| u.nodes).unwrap_or_default();
            found = nodes
                .iter()
                .filter_map(|(_, n)| {
                    let b = n.bounds()?;
                    let r = egui::Rect::from_min_max(
                        egui::pos2(b.x0 as f32, b.y0 as f32),
                        egui::pos2(b.x1 as f32, b.y1 as f32),
                    );
                    Some((n.label()?.to_string(), r))
                })
                .collect();
        }
        found
    }

    fn click(a: &mut EditorApp, ctx: &egui::Context, size: egui::Vec2, t: &mut f64, p: egui::Pos2) {
        let b = |pressed| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frames(a, ctx, size, t, vec![egui::Event::PointerMoved(p), b(true)]);
        frames(a, ctx, size, t, vec![b(false)]);
    }

    /// What can keep the HUD off the screen, for a failed test.
    fn state(a: &EditorApp, ctx: &egui::Context) -> String {
        let over: Vec<String> = ctx.memory(|m| {
            let ids = m.areas().visible_layer_ids().into_iter();
            ids.filter_map(|l| Some(format!("{:?} {:?}", l.short_debug_format(), m.area_rect(l.id)?))).collect()
        });
        let modal = ctx.memory(|m| m.top_modal_layer());
        let (idle, at) = (super::super::idle(a), a.quick.hud.at);
        format!("idle {idle}, at {at:?}, selected {:?}, modal {modal:?}, layers {over:?}", a.ed.selection)
    }

    fn button(a: &mut EditorApp, ctx: &egui::Context, size: egui::Vec2, t: &mut f64, label: &str) -> egui::Rect {
        let hud = a.quick.hud.rect.unwrap_or_else(|| panic!("the HUD is not drawn: {}", state(a, ctx)));
        let all = frames(a, ctx, size, t, vec![]);
        let hit = all.iter().find(|(l, r)| l == label && hud.contains_rect(*r));
        hit.unwrap_or_else(|| panic!("no «{label}» in the HUD {hud:?}")).1
    }

    /// Picks the first wall with the pointer at `part` of the view (0..1 in x and y).
    fn pick_at(size: egui::Vec2, part: egui::Vec2) -> (EditorApp, egui::Context, f64, egui::Pos2) {
        let (mut a, ctx, mut t) = hud_app(size);
        a.ed.selection.clear();
        frames(&mut a, &ctx, size, &mut t, vec![]);
        let c = a.quick.hud.canvas.unwrap();
        let p = c.min + c.size() * part;
        frames(&mut a, &ctx, size, &mut t, vec![egui::Event::PointerMoved(p)]);
        a.ed.selection = vec![Sel::Wall(a.ed.walls[0].id)];
        frames(&mut a, &ctx, size, &mut t, vec![]);
        (a, ctx, t, p)
    }

    #[test]
    fn the_hud_covers_neither_the_bottom_row_nor_a_dimension_of_the_selection() {
        for size in [egui::vec2(1280.0, 800.0), egui::vec2(1920.0, 1080.0)] {
            for (x, y) in [(0.2, 0.97), (0.5, 0.93), (0.9, 0.99), (0.5, 0.5), (0.1, 0.4)] {
                let (a, ctx, _, p) = pick_at(size, egui::vec2(x, y));
                let hud = a.quick.hud.rect.unwrap_or_else(|| panic!("{size:?} {p:?}: {}", state(&a, &ctx)));
                let marks = keep_clear::marks(&ctx);
                assert!(marks.iter().any(|m| m.0 == Mark::Row) && marks.iter().any(|m| m.0 == Mark::Dim));
                for (m, r) in marks.iter().filter(|m| m.0 != Mark::Cursor) {
                    assert!(!hud.intersects(*r), "{size:?} {p:?}: {hud:?} covers {m:?} {r:?}");
                }
                assert!(!hud.contains(p), "{hud:?} is under the pointer {p:?}");
            }
        }
    }

    #[test]
    fn the_hud_leaves_room_for_the_labels_of_the_pointer() {
        for size in [egui::vec2(1280.0, 800.0), egui::vec2(1920.0, 1080.0)] {
            for (x, y) in [(0.5, 0.5), (0.35, 0.6)] {
                let (a, ctx, _, p) = pick_at(size, egui::vec2(x, y));
                let hud = a.quick.hud.rect.unwrap_or_else(|| panic!("{size:?} {p:?}: {}", state(&a, &ctx)));
                for r in crate::cursor_labels::stack(p, &HINTS, a.quick.hud.canvas.unwrap()) {
                    assert!(!hud.intersects(r), "{size:?} {p:?}: {hud:?} covers {r:?}");
                }
            }
        }
    }

    #[test]
    fn the_hud_moves_only_for_something_that_comes_under_it() {
        let inner = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0));
        let size = egui::vec2(300.0, 34.0);
        let want = egui::pos2(200.0, 200.0);
        let rect = |x, y| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(60.0, 20.0));
        let mut h = Ui::default();
        assert_eq!(h.settle(want, size, inner, &[], false), want);
        let dim = [(Mark::Dim, rect(250.0, 210.0))];
        assert_eq!(h.settle(want, size, inner, &dim, true), want, "in use: it stays");
        assert_eq!(h.settle(want, size, inner, &[(Mark::Cursor, rect(250.0, 210.0))], false), want);
        let moved = h.settle(want, size, inner, &dim, false);
        assert_ne!(moved, want);
        assert_eq!(h.settle(want, size, inner, &[], false), moved, "no jump back");
        // no room clear of the dimensions: the bottom row still stays free
        let low = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 90.0));
        let full = [(Mark::Row, rect(10.0, 66.0)), (Mark::Dim, rect(100.0, 10.0)), (Mark::Dim, rect(200.0, 30.0))];
        let at = Ui::default().settle(egui::pos2(5.0, 60.0), size, low, &full, false);
        assert!(!egui::Rect::from_min_size(at, size).intersects(full[0].1), "{at:?}");
    }

    /// One pixel decides: with room for a button the HUD is drawn, with less it is not.
    #[test]
    fn a_view_narrower_than_a_button_has_no_hud() {
        let size = egui::vec2(1280.0, 800.0);
        let (mut a, ctx, mut t) = hud_app(size);
        let (full, spot) = (a.quick.hud.canvas.unwrap(), a.quick.hud.rect.expect("the HUD is drawn"));
        let least = 2.0 * EDGE + ddc_ui::theme::control::HIT_MIN;
        for (width, seen) in [(least + 1.0, true), (least - 1.0, false), (4.0, false)] {
            let view = egui::Rect::from_min_size(egui::pos2(spot.left(), full.top()), egui::vec2(width, full.height()));
            // the second pass no longer knows the areas of the whole window, which could hide the HUD
            for _ in 0..2 {
                t += 0.05;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(t),
                    ..Default::default()
                };
                let _ = ctx.run(input, |c| ui(&mut a, c, view, &mut vec![]));
            }
            assert_eq!(a.quick.hud.rect.is_some(), seen, "{view:?}: {}", state(&a, &ctx));
        }
    }

    #[test]
    fn the_hud_offers_the_menu_and_the_ai_at_every_width() {
        for size in [egui::vec2(1024.0, 768.0), egui::vec2(1280.0, 800.0), egui::vec2(1920.0, 1080.0)] {
            let (mut a, ctx, mut t) = hud_app(size);
            let canvas = a.quick.hud.canvas.unwrap();
            for key in ["cmd.ai.ask", "quick.hud.all"] {
                let label = a.sh.cat.t(key);
                let r = button(&mut a, &ctx, size, &mut t, &label);
                assert!(canvas.contains_rect(r), "{label} {r:?} leaves {canvas:?}");
            }
        }
    }

    #[test]
    fn the_menu_button_opens_the_selection_menu_and_keeps_the_selection() {
        let size = egui::vec2(1280.0, 800.0);
        let (mut a, ctx, mut t) = hud_app(size);
        let sel = a.ed.selection.clone();
        let label = a.sh.cat.t("quick.hud.all");
        let r = button(&mut a, &ctx, size, &mut t, &label);
        click(&mut a, &ctx, size, &mut t, r.center());
        assert!(a.quick.menu.is_some(), "the menu is open");
        assert_eq!(a.ed.selection, sel);
    }

    #[test]
    fn the_menu_is_as_wide_as_its_rows_and_fits_a_low_window() {
        for size in [egui::vec2(1280.0, 800.0), egui::vec2(1280.0, 560.0)] {
            let (mut a, ctx, mut t) = hud_app(size);
            let label = a.sh.cat.t("quick.hud.all");
            let r = button(&mut a, &ctx, size, &mut t, &label);
            click(&mut a, &ctx, size, &mut t, r.center());
            frames(&mut a, &ctx, size, &mut t, vec![]);
            let m = ctx.memory(|m| m.area_rect(egui::Id::new("ddc.quick.menu"))).expect("the menu is drawn");
            let win = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(win.contains_rect(m), "{size:?}: {m:?}");
            assert!(m.width() < 500.0, "{size:?}: {m:?}");
        }
    }

    #[test]
    fn the_ai_button_opens_the_chat_and_keeps_the_selection() {
        let size = egui::vec2(1280.0, 800.0);
        let (mut a, ctx, mut t) = hud_app(size);
        let sel = a.ed.selection.clone();
        let label = a.sh.cat.t("cmd.ai.ask");
        let r = button(&mut a, &ctx, size, &mut t, &label);
        assert!(!crate::ai::ui::panel_open());
        click(&mut a, &ctx, size, &mut t, r.center());
        assert!(crate::ai::ui::panel_open(), "the chat is open");
        assert_eq!(a.ed.selection, sel);
    }

    /// A selected door or window stays in sight: one bar with its values, and neither that bar nor
    /// the recent commands over it.
    #[test]
    fn nothing_floats_over_a_selected_opening() {
        for size in [egui::vec2(1280.0, 720.0), egui::vec2(1440.0, 900.0)] {
            for wall in 0..4 {
                let (mut a, ctx, mut t) = hud_app(size);
                a.prefs.ctx_bar.clear();
                let id = a.ed.walls[wall].id;
                let o = ddc_model::OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
                let door = a.ed.model.add_opening(id, &o).unwrap();
                a.ed.reload().unwrap();
                // the scene is built again with the door, as after a placing command
                a.ed.revision += 1;
                a.plan.fit(&a.ed);
                ddc_ui::frecency::note("view.zoom_fit");
                a.ed.selection = vec![Sel::Opening(door)];
                for _ in 0..4 {
                    frames(&mut a, &ctx, size, &mut t, vec![]);
                }
                let at = a.selection_screen().unwrap_or_else(|| {
                    let b = crate::view_cmds::selection_box(&a);
                    panic!("{size:?} wall {wall}: the door is not in view: 3D {}, box {b:?}", a.view3d)
                });
                assert_eq!(a.quick.hud.rect, None, "{size:?} wall {wall}: the values are in the bar already");
                let bar = ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA))).expect("the bar is drawn");
                assert!(!bar.intersects(at), "{size:?} wall {wall}: {bar:?} over the door {at:?}");
                if let Some(r) = a.sbar.recent.rect() {
                    assert!(!r.intersects(at), "{size:?} wall {wall}: recent commands {r:?} over the door {at:?}");
                }
            }
        }
    }

    #[test]
    fn place_keeps_the_hud_in_the_canvas_and_below_the_corner_bar() {
        let canvas = egui::Rect::from_min_size(egui::pos2(240.0, 200.0), egui::vec2(445.0, 600.0));
        let size = egui::vec2(400.0, 36.0);
        let p = place(egui::pos2(600.0, 240.0), size, canvas, &[]);
        let r = egui::Rect::from_min_size(p, size);
        assert!(canvas.shrink(EDGE - 0.01).contains_rect(r), "{r:?} in {canvas:?}");
        let bar_at = canvas.min + egui::vec2(8.0, 8.0);
        let bar = egui::Rect::from_min_size(bar_at, egui::vec2(300.0, 32.0));
        let p = place(canvas.min + egui::vec2(12.0, 12.0), size, canvas, &[bar]);
        let r = egui::Rect::from_min_size(p, size);
        assert!(!r.intersects(bar), "{r:?} under the view bar {bar:?}");
        assert!((r.top() - (bar.bottom() + STEP)).abs() < 0.01, "stacked with the step");
    }

    /// The window as a person first gets it: nothing set.
    fn first_start(size: egui::Vec2, walls: usize, view3d: bool) -> (EditorApp, egui::Context, f64) {
        let (mut a, ctx, mut t) = hud_app(size);
        a.prefs.ctx_bar.clear();
        a.ed.selection = a.ed.walls.iter().take(walls).map(|w| Sel::Wall(w.id)).collect();
        a.view3d = view3d;
        a.plan.fit(&a.ed);
        for _ in 0..6 {
            frames(&mut a, &ctx, size, &mut t, vec![]);
        }
        (a, ctx, t)
    }

    fn bar_rect(ctx: &egui::Context) -> egui::Rect {
        ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA))).expect("the bar is drawn")
    }

    #[test]
    fn a_first_start_shows_one_bar_on_screen_off_the_selection_and_the_bottom_row() {
        for size in [egui::vec2(1280.0, 800.0), egui::vec2(1920.0, 1080.0)] {
            for view3d in [false, true] {
                for walls in [1, 2] {
                    let (a, ctx, _) = first_start(size, walls, view3d);
                    let why = format!("{size:?} 3D {view3d} walls {walls}");
                    assert_eq!(a.quick.hud.rect, None, "{why}: a second card");
                    let bar = bar_rect(&ctx);
                    assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(bar), "{why}: {bar:?}");
                    for (m, r) in keep_clear::marks(&ctx) {
                        assert!(m != Mark::Row || r == bar || !bar.intersects(r), "{why}: {bar:?} covers the row {r:?}");
                    }
                    if walls == 1 {
                        if let Some(sel) = a.selection_screen() {
                            assert!(!bar.intersects(sel), "{why}: {bar:?} over the wall {sel:?}");
                        }
                    }
                }
            }
        }
    }

    /// HUD items minus bar items is empty: every value of the card is a field of the bar or a
    /// text in its "more", and a height typed there is kept.
    #[test]
    fn every_value_of_the_hud_is_in_the_bar_or_its_more() {
        let size = egui::vec2(1920.0, 1080.0);
        let (mut a, ctx, mut t) = first_start(size, 1, false);
        a.chrome.rail.click.more = true;
        let mut shown = vec![];
        for _ in 0..3 {
            shown = frames(&mut a, &ctx, size, &mut t, vec![]);
        }
        let h = build(&a.ed).expect("a wall has a card");
        let items = crate::click_edit::items(&a.ed.selection);
        let typed: Vec<&str> = crate::click_edit::fields(&a.ed.model, &items).iter().map(|f| f.name).collect();
        let bar = bar_rect(&ctx);
        let drawn = |text: &str| shown.iter().any(|(l, r)| l == text && bar.expand(1.0).contains_rect(*r));
        let missing: Vec<&str> = h
            .fields
            .iter()
            .filter(|f| match f.edit {
                Some(_) => !typed.contains(&f.key.trim_start_matches("quick.hud.")),
                None if typed.contains(&f.key.trim_start_matches("quick.hud.")) => false,
                None => !drawn(&a.sh.cat.t(f.key)),
            })
            .map(|f| f.key)
            .collect();
        assert!(missing.is_empty(), "lost with the card: {missing:?} of {:?}", h.fields);
        assert!(h.wall_type.is_none() || crate::click_edit::types(&a.ed.model, &items).is_some(), "the type is lost");
        assert!(drawn(&a.sh.cat.t("quick.hud.all")), "the menu of all commands is lost");
        // the height typed in "more" reaches the wall
        let id = a.ed.walls[0].id;
        ctx.memory_mut(|m| m.request_focus(crate::shell::ui_mode::click_bar::field_id("height")));
        frames(&mut a, &ctx, size, &mut t, vec![]);
        let all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        frames(&mut a, &ctx, size, &mut t, vec![all, egui::Event::Text("3500".into())]);
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frames(&mut a, &ctx, size, &mut t, vec![enter]);
        frames(&mut a, &ctx, size, &mut t, vec![]);
        let height = a.ed.walls.iter().find(|w| w.id == id).map(|w| w.height);
        assert!(height.is_some_and(|h| (h - 3.5).abs() < 1e-6), "{height:?}");
    }

    #[test]
    fn the_hud_command_brings_the_card_back_beside_the_bar() {
        let size = egui::vec2(1280.0, 800.0);
        let (mut a, ctx, mut t) = first_start(size, 1, false);
        assert_eq!(a.quick.hud.rect, None);
        a.run("app.hud");
        for _ in 0..3 {
            frames(&mut a, &ctx, size, &mut t, vec![]);
        }
        assert!(a.quick.hud.rect.is_some(), "{}", state(&a, &ctx));
    }
}
