// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tool options row under the ribbon, built from the design-kit widgets only. `opt_groups` decides
//! which groups a tool shows (fixed order, so nothing reflows when the tool changes); the field
//! helpers keep the old semantics: model units, lower floor and upper limit per value.
use crate::editor::{CurtainDefaults, Editor};
use crate::line_pick::LineKind;
use crate::opening_tool::{Kind, OpeningType};
use crate::units::{edit_length, parse_edit_length, unit_label, Units};
use crate::wall_tool::Mode;
use ddc_ui::icons::IconCache;
use ddc_ui::theme::{control, space, Role};
use ddc_ui::widgets::type_pick::{Pick, TypePick};
use ddc_ui::widgets::{self, field::TextField};
use ddc_ui::Theme;

/// Numeric values of the options row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Field {
    CwU,
    CwV,
    MullionW,
    MullionD,
    OpW,
    OpH,
    OpSill,
    WallH,
    /// Sideways offset of a drawn wall; edited through `Item::WallMore`, not the slot list.
    WallOff,
    /// Base of a drawn wall above its level; also edited through `Item::WallMore`.
    WallBase,
    /// Sizes of a massing form, edited through `Item::Form`.
    FormH,
    FormSection,
    FormRise,
    /// Axis height of picked beams, edited through `Item::BeamZ`.
    BeamZ,
}

impl Field {
    pub(super) const ALL: [Field; 8] = [
        Field::CwU,
        Field::CwV,
        Field::MullionW,
        Field::MullionD,
        Field::OpW,
        Field::OpH,
        Field::OpSill,
        Field::WallH,
    ];

    /// Short caption before the field.
    pub(super) fn label_key(self) -> &'static str {
        match self {
            Field::CwU => "opt.cw_u",
            Field::CwV => "opt.cw_v",
            Field::MullionW => "opt.mullion",
            Field::MullionD => "length_input.opt.times",
            Field::OpW => "type_dialog.panels.w_short",
            Field::OpH | Field::WallH => "type_dialog.panels.h_short",
            Field::OpSill => "type_dialog.panels.sill",
            Field::WallOff => "opt.wall_offset",
            Field::WallBase => "geom.base_offset",
            Field::FormH => crate::mass_tools::FormSize::Height.label_key(),
            Field::FormSection => crate::mass_tools::FormSize::Section.label_key(),
            Field::FormRise => crate::mass_tools::FormSize::Rise.label_key(),
            Field::BeamZ => "opt.z",
        }
    }

    pub(super) fn tip_key(self) -> &'static str {
        match self {
            Field::CwU => "opt.cw_u_tip",
            Field::CwV => "opt.cw_v_tip",
            Field::MullionW => "opt.mullion_w",
            Field::MullionD => "opt.mullion_d",
            Field::OpW => "type_dialog.panels.width",
            Field::OpH => "type_dialog.panels.height",
            Field::OpSill => "type_dialog.panels.sill",
            Field::WallH => "type_dialog.panels.new_wall_height",
            Field::WallOff => "opt.wall_offset.tip",
            Field::WallBase | Field::FormH | Field::FormSection | Field::FormRise | Field::BeamZ => self.label_key(),
        }
    }

    /// (floor, limit) in model metres: the value never leaves this range.
    pub(super) fn range(self) -> (f64, f64) {
        match self {
            Field::CwU | Field::CwV => (0.1, 20.0),
            Field::MullionW => (0.01, 0.5),
            Field::MullionD => (0.01, 1.0),
            Field::OpW | Field::OpH => (0.05, 20.0),
            Field::OpSill => (0.0, 20.0),
            Field::WallH => crate::editor::wall_fields::HEIGHT,
            Field::WallOff => crate::editor::wall_fields::OFFSET,
            Field::WallBase => (-100.0, 100.0),
            Field::FormH | Field::FormRise => (0.01, 1000.0),
            Field::FormSection => (0.01, 100.0),
            Field::BeamZ => (-100.0, 1000.0),
        }
    }

    /// One-click values beside the field (model metres), inside `range`.
    pub(super) fn presets(self) -> &'static [f64] {
        match self {
            Field::WallH => &[2.7, 3.0],
            Field::OpSill => &[0.0, 0.9],
            _ => &[],
        }
    }

    /// The value this field edits.
    pub(super) fn slot<'a>(
        self,
        cw: &'a mut CurtainDefaults,
        ty: &'a mut OpeningType,
        wall_h: &'a mut f64,
    ) -> &'a mut f64 {
        match self {
            Field::CwU => &mut cw.u,
            Field::CwV => &mut cw.v,
            Field::MullionW => &mut cw.mullion.0,
            Field::MullionD => &mut cw.mullion.1,
            Field::OpW => &mut ty.width,
            Field::OpH => &mut ty.height,
            Field::OpSill => &mut ty.sill,
            Field::WallH => wall_h,
            Field::WallOff | Field::WallBase | Field::FormH | Field::FormSection | Field::FormRise | Field::BeamZ => {
                unreachable!("edited through its own item")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Arc,
    /// Spline wall (walls only: a curtain wall has no spline axis).
    Spline,
    Num(Field),
    Level,
    WallType,
    WallLine,
    /// Offset and chain of a drawn wall in one popover.
    WallMore,
    /// Door/window type of the loaded families for the next placed opening.
    OpeningType,
    /// Style of the dimensions placed next.
    DimStyle,
    /// Size of the massing form being drawn.
    Form(Field),
    /// Section and height of beams placed on picked lines.
    BeamType,
    BeamZ,
    Units,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupId {
    Dims,
    Arc,
    Curtain,
    Opening,
    Form,
    Beam,
    Level,
    Wall,
    Units,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Group {
    pub id: GroupId,
    pub items: Vec<Item>,
}

/// The options of the dimension tools.
pub(super) fn dim_group() -> Group {
    Group { id: GroupId::Dims, items: vec![Item::DimStyle] }
}

/// What the active tool is, for the options row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToolKind {
    /// Selection, or a tool with its own option bar elsewhere.
    Select,
    Wall,
    Curtain,
    /// `sill`: the opening has a sill height (windows and voids, not doors).
    /// `typed`: a door or window, whose fill has a family type (a void has none).
    Opening { sill: bool, typed: bool },
}

/// Another tool owns the option bar (terrain): the wall type and height must not show in it.
pub(super) fn other_tool_owns_bar(ed: &crate::editor::Editor) -> bool {
    crate::topo::command(ed).is_some()
}

/// The wall engine draws a wall now, and how; the other tools that use its drawing aids do not.
fn wall_drawn(ed: &Editor) -> Option<Mode> {
    use crate::interact::sessions::{arch, modify};
    if modify::running(ed) || crate::annot_text::armed() || other_tool_owns_bar(ed) {
        return None;
    }
    match arch::live(ed)?.0 {
        arch::Arch::Wall(Mode::PickLine) if ed.tool.lp.kind != LineKind::Wall => None,
        arch::Arch::Wall(m) => Some(m),
        arch::Arch::Opening => None,
    }
}

#[cfg(test)]
impl crate::shell::EditorApp {
    /// The row under the ribbon has the type, line, chain and height of a wall.
    pub(crate) fn row_has_wall_options(&self) -> bool {
        let items: Vec<Item> = tool_groups(&self.ed).into_iter().flat_map(|g| g.items).collect();
        [Item::WallType, Item::WallLine, Item::WallMore, Item::Num(Field::WallH)].iter().all(|i| items.contains(i))
    }
}

/// The groups of the tool that runs now: only options its next element takes.
pub(super) fn tool_groups(ed: &Editor) -> Vec<Group> {
    let opening = ed.opening_mode.then_some(ed.otool.ty.kind);
    let wall = wall_drawn(ed);
    let mut v = opt_groups(wall.unwrap_or(Mode::Select), ed.tool.curtain, opening, wall.is_some());
    if ed.sketch.is_some() {
        // the level of a boundary is settled when its sketch opens
        v.retain(|g| g.id != GroupId::Level);
    } else if let Some((f, _)) = form_size(ed) {
        v.insert(0, Group { id: GroupId::Form, items: vec![Item::Form(f)] });
    } else if ed.wall_mode() == Mode::PickLine && ed.tool.lp.kind == LineKind::Beam {
        v.insert(0, Group { id: GroupId::Beam, items: vec![Item::BeamType, Item::BeamZ] });
    }
    v
}

/// The size of the massing form being drawn in the plan, and its value now.
fn form_size(ed: &Editor) -> Option<(Field, f64)> {
    use crate::mass_tools::FormSize;
    let (s, v) = ed.mass.as_ref()?.plan_size(ed.wall_snapped())?;
    let f = match s {
        FormSize::Height => Field::FormH,
        FormSize::Section => Field::FormSection,
        FormSize::Rise => Field::FormRise,
    };
    Some((f, v))
}

fn set_form_size(ed: &mut Editor, v: f64) {
    if let Some(t) = ed.mass.as_mut() {
        t.size = Some(v);
        t.input.clear();
    }
}

pub(super) fn tool_kind(
    mode: Mode,
    curtain: bool,
    opening: Option<Kind>,
    wall_opts: bool,
) -> ToolKind {
    if let Some(k) = opening {
        return ToolKind::Opening {
            sill: k != Kind::Door,
            typed: k != Kind::Void,
        };
    }
    if !wall_opts {
        return ToolKind::Select;
    }
    if curtain {
        ToolKind::Curtain
    } else if mode == Mode::Select {
        ToolKind::Select
    } else {
        ToolKind::Wall
    }
}

/// Groups in fixed order: arc, curtain, opening, level, wall, units. Empty ones are left out.
pub(super) fn opt_groups(
    mode: Mode,
    curtain: bool,
    opening: Option<Kind>,
    wall_opts: bool,
) -> Vec<Group> {
    let kind = tool_kind(mode, curtain, opening, wall_opts);
    let mut v = Vec::new();
    let mut push = |id, items: Vec<Item>| v.push(Group { id, items });
    if matches!(kind, ToolKind::Wall | ToolKind::Curtain) {
        let mut items = vec![Item::Arc];
        if kind == ToolKind::Wall {
            items.push(Item::Spline);
        }
        push(GroupId::Arc, items);
    }
    if kind == ToolKind::Curtain {
        push(
            GroupId::Curtain,
            [Field::CwU, Field::CwV, Field::MullionW, Field::MullionD]
                .map(Item::Num)
                .to_vec(),
        );
    }
    if let ToolKind::Opening { sill, typed } = kind {
        let mut items = vec![];
        if typed {
            items.push(Item::OpeningType);
        }
        items.extend([Item::Num(Field::OpW), Item::Num(Field::OpH)]);
        if sill {
            items.push(Item::Num(Field::OpSill));
        }
        push(GroupId::Opening, items);
    }
    push(GroupId::Level, vec![Item::Level]);
    // a curtain wall has its own fields: the wall type and height are not its options (Review S3)
    if kind == ToolKind::Wall {
        push(
            GroupId::Wall,
            vec![Item::WallType, Item::WallLine, Item::WallMore, Item::Num(Field::WallH)],
        );
    }
    push(GroupId::Units, vec![Item::Units]);
    v
}

/// Text of a length in the field.
pub(super) fn format_value(v: f64, u: Units) -> String {
    edit_length(v, u)
}

/// Typed text to a value inside the field range; `None` when it is not a length.
pub(super) fn parse_value(s: &str, u: Units, f: Field) -> Option<f64> {
    let (lo, hi) = f.range();
    let has_digit = s.chars().any(|c| c.is_ascii_digit());
    let zero = has_digit && s.chars().filter(char::is_ascii_digit).all(|c| c == '0');
    if zero && lo <= 0.0 {
        return Some(0.0);
    }
    parse_edit_length(s, u).map(|x| x.clamp(lo, hi))
}

/// Unit shown muted inside a length field: empty in feet-inches (the text carries it).
pub(super) fn unit_text(u: Units, ru: bool) -> String {
    match u {
        Units::Metric => crate::tr_lang(ru, "unit_fmt.unit.mm", &[]),
        Units::Imperial => unit_label(u).to_string(),
    }
}

/// Level rows top-down: (id, «name   +3,000»).
pub(super) fn level_items(
    levels: &[(i64, String, f64)],
    units: Units,
    ru: bool,
) -> Vec<(i64, String)> {
    levels
        .iter()
        .rev()
        .map(|(id, n, z)| {
            let mark = crate::editor::levels::elevation_mark(*z, units, ru);
            // the sign stays before the number after a right-to-left name
            (*id, format!("{n}   {}", ddc_ui::rtl::isolate_ltr_if(&mark, ddc_ui::rtl::contains_rtl(n))))
        })
        .collect()
}

fn tr(ru: bool, key: &str) -> String {
    crate::tr_lang(ru, key, &[])
}

/// Width of a length field.
fn field_w() -> f32 {
    control::FIELD_MIN_W + space::XXL
}

/// Room a unit takes beside its field (the kit puts it outside the frame), so the frame keeps
/// the width of the longest value.
fn unit_w(ui: &egui::Ui, th: &Theme, unit: &str) -> f32 {
    if unit.is_empty() {
        0.0
    } else {
        widgets::form::text_w(ui, th, unit) + space::SM
    }
}

/// Field caption of the bar: the kit form label, in the field's own font and centre line.
fn caption(ui: &mut egui::Ui, th: &Theme, text: &str) -> egui::Response {
    // the bar scrolls sideways: a caption past its edge is reached by scrolling, not cut
    widgets::form::label(ui, th, text, f32::INFINITY)
}

/// Active tool name: plain strong text, no fill and no frame, so it never reads as a button.
pub(super) fn name(ui: &mut egui::Ui, th: &Theme, text: &str) -> egui::Response {
    widgets::elided_label(ui, text, th.font(Role::Label), th.sem().text_primary)
}

/// Label and a length field; true when the value was committed.
fn num(
    ui: &mut egui::Ui,
    th: &Theme,
    ru: bool,
    u: Units,
    f: Field,
    value: &mut f64,
) -> bool {
    let label = tr(ru, f.label_key());
    let tip = tr(ru, f.tip_key());
    let err = tr(ru, "length_input.opt.bad_length");
    let unit = unit_text(u, ru);
    let mut changed = false;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        let lr = caption(ui, th, &label);
        widgets::rich_tooltip(lr.clone(), th, &tip, "", "");
        let buf_id = ui.id().with(("length_input.opt", f)).with("buf");
        let stored = ui.data(|d| d.get_temp::<String>(buf_id));
        let mut text = stored
            .clone()
            .unwrap_or_else(|| format_value(*value, u));
        let bad = stored.is_some() && parse_value(&text, u, f).is_none();
        let out = TextField::new(&mut text)
            .id_salt(("length_input.opt", f))
            .labelled_by(lr.id, &label)
            .error_text(&err)
            .error(bad)
            .unit(&unit)
            .right_aligned()
            .width(field_w() + unit_w(ui, th, &unit))
            .show(ui, th);
        widgets::rich_tooltip(out.response.clone(), th, &tip, "", "");
        if out.committed && !out.cancelled && text.trim() != format_value(*value, u) {
            if let Some(x) = parse_value(&text, u, f) {
                if x != *value {
                    *value = x;
                    changed = true;
                }
            }
        }
        if out.response.has_focus() {
            ui.data_mut(|d| d.insert_temp(buf_id, text));
        } else {
            ui.data_mut(|d| d.remove_temp::<String>(buf_id));
        }
    });
    changed
}

/// Square toggle at control height with an icon; `desc` is the tooltip line under the title.
fn icon_toggle(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut IconCache,
    icon: &str,
    on: bool,
    tip: &str,
    desc: &str,
) -> egui::Response {
    let c = th.d().control;
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(c), egui::Sense::click());
    let col = widgets::paint_state(ui, th, rect, &resp, on);
    let ic = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(th.d().icon));
    icons.paint(ui, &widgets::icon_name(icon, on), th.icon_px(), ic, col);
    let (title, keys) = widgets::split_tip(tip);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, title));
    widgets::rich_tooltip(resp, th, title, desc, keys)
}

fn divider(ui: &mut egui::Ui, th: &Theme) {
    widgets::vdivider(ui, th, th.d().control);
}

/// Draws the groups of `opt_groups` for the editor's current tool.
pub(super) fn show(
    ui: &mut egui::Ui,
    th: &Theme,
    icons: &mut IconCache,
    ru: bool,
    ed: &mut Editor,
    groups: &[Group],
) {
    for (i, g) in groups.iter().enumerate() {
        if i > 0 {
            divider(ui, th);
        }
        for item in &g.items {
            // the chain being drawn goes on as an arc or a curve
            let walls = crate::interact::sessions::arch::wall_kind(ed) == Some(Mode::Polyline);
            match *item {
                Item::Arc => {
                    let on = ed.tool.arc && ed.wall_mode() == Mode::Polyline && !ed.opening_mode;
                    let tip = tr(ru, "opt.arc_tip");
                    let hit = icon_toggle(ui, th, icons, "fillet", on, &tip, "").clicked();
                    if hit && walls {
                        ed.switch_wall_curve(false);
                    } else if hit {
                        let cw = ed.tool.curtain;
                        ed.set_mode(Mode::Polyline);
                        ed.tool.curtain = cw;
                        ed.tool.arc = !on;
                        ed.tool.picked = true;
                        ed.tool.spline &= on;
                    }
                }
                Item::Spline => {
                    let on = ed.tool.spline && ed.wall_mode() == Mode::Polyline && !ed.opening_mode;
                    let (name, tip) = (tr(ru, "spline.opt.spline"), tr(ru, "spline.opt.spline_tip"));
                    let hit = icon_toggle(ui, th, icons, "freeform", on, &name, &tip).clicked();
                    if hit && walls && !ed.tool.curtain {
                        ed.switch_wall_curve(true);
                    } else if hit {
                        ed.set_mode(Mode::Polyline);
                        ed.tool.spline = !on;
                        ed.tool.picked = true;
                        ed.tool.arc &= on;
                    }
                }
                Item::Num(f) => {
                    let u = ed.tool.units;
                    let slot = f.slot(&mut ed.cw_defaults, &mut ed.otool.ty, &mut ed.height);
                    num(ui, th, ru, u, f, &mut *slot);
                    presets(ui, th, ru, u, f, &mut *slot);
                    let (lo, hi) = f.range();
                    *slot = slot.clamp(lo, hi);
                }
                Item::Level => level(ui, th, ru, ed),
                Item::WallType => wall_type(ui, th, ru, ed),
                Item::WallLine => wall_line(ui, th, ru, ed),
                // the option bar pins it after its scroll area
                Item::WallMore => {}
                Item::OpeningType => opening_type(ui, th, ru, ed),
                Item::DimStyle => crate::dim_style_ui::now_row(ui, th, ed),
                Item::Form(f) => {
                    if let Some((_, mut v)) = form_size(ed) {
                        if num(ui, th, ru, ed.tool.units, f, &mut v) {
                            set_form_size(ed, v);
                        }
                    }
                }
                Item::BeamType => beam_type(ui, th, ru, ed),
                Item::BeamZ => {
                    let mut z = crate::line_pick::beam_z(ed);
                    if num(ui, th, ru, ed.tool.units, Field::BeamZ, &mut z) {
                        ed.tool.lp.beam_z = Some(z);
                    }
                }
                Item::Units => units(ui, th, ru, ed),
            }
        }
    }
}

pub(super) fn level(ui: &mut egui::Ui, th: &Theme, ru: bool, ed: &mut Editor) {
    let rows = level_items(&ed.levels(), ed.tool.units, ru);
    let names: Vec<&str> = rows.iter().map(|r| r.1.as_str()).collect();
    let mut sel = rows.iter().position(|r| r.0 == ed.level).unwrap_or(0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        caption(ui, th, &tr(ru, "opt.level"));
        let r = ddc_ui::widgets::field::in_row_named(&tr(ru, "opt.level"), || widgets::field::dropdown(ui, th, "ux46a.level", &mut sel, &names, None));
        r.clone().on_hover_text(tr(ru, "type_dialog.panels.level_tip"));
        if r.changed() {
            if let Some(row) = rows.get(sel) {
                ed.set_level(row.0);
            }
        }
    });
}

fn beam_type(ui: &mut egui::Ui, th: &Theme, ru: bool, ed: &mut Editor) {
    let names = crate::line_pick::beam_types(ed);
    let rows: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = names.iter().position(|n| *n == ed.tool.lp.beam_type).unwrap_or(0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        let label = tr(ru, "opt.type");
        caption(ui, th, &label);
        let r = widgets::field::in_row_named(&label, || widgets::field::dropdown(ui, th, "line_pick.beam", &mut sel, &rows, None));
        if r.changed() {
            if let Some(n) = names.get(sel) {
                crate::line_pick::choose_beam_type(ed, n.clone());
            }
        }
    });
}

fn wall_type(ui: &mut egui::Ui, th: &Theme, ru: bool, ed: &mut Editor) {
    let rows = super::type_items::items(&ed.types, ed.tool.units, ru);
    let cur = ed.types.get(ed.current_type).map(|t| t.id);
    let mut pick = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        caption(ui, th, &tr(ru, "opt.type"));
        pick = TypePick::new("ux48b.wtype", &rows, cur)
            .texts(super::type_items::texts(ru))
            .hover(tr(ru, "type_dialog.panels.wall_type"))
            .show(ui, th);
    });
    match pick {
        Some(Pick::Id(id)) => {
            if let Some(i) = ed.types.iter().position(|t| t.id == id) {
                ed.current_type = i;
            }
        }
        Some(Pick::EditType) => {
            if let Some(id) = cur {
                super::with_type_dialog(ed, super::type_dialog::Fam::Wall, id);
            }
        }
        None => {}
    }
}

/// Location line as a compact combo: short labels in the bar, the full name and what it does in
/// the tooltip.
fn wall_line(ui: &mut egui::Ui, th: &Theme, ru: bool, ed: &mut Editor) {
    let names: Vec<String> = crate::editor::WallLine::ALL.iter().map(|l| tr(ru, l.short_key())).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut sel = crate::editor::WallLine::ALL.iter().position(|l| *l == ed.wall_line).unwrap_or(1);
    let r = ddc_ui::widgets::field::in_row_named(&tr(ru, "opt.wall_line"), || widgets::field::dropdown(ui, th, "c5.wall_line", &mut sel, &names, None));
    let full = format!(
        "{}: {}
{}",
        tr(ru, "opt.wall_line"),
        tr(ru, ed.wall_line.key()),
        tr(ru, "opt.wall_line.tip")
    );
    r.clone().on_hover_text(full);
    if r.changed() {
        ed.wall_line = crate::editor::WallLine::ALL[sel];
    }
}

/// "More" popover of the wall tool: sideways offset and chain.
/// `tip` comes from the bar's catalog: the `ru` flag alone does not name the other languages.
pub(super) fn wall_more(ui: &mut egui::Ui, th: &Theme, icons: &mut IconCache, ru: bool, tip: &str, ed: &mut Editor) {
    let more = widgets::icon_button(ui, icons, th, "context-menu", false, tip);
    more.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    egui::Popup::menu(&more)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(control::DROPDOWN_W);
            ui.horizontal(|ui| {
                caption(ui, th, &tr(ru, "opt.wall_offset")).on_hover_text(tr(ru, "opt.wall_offset.tip"));
                let u = ed.tool.units;
                num(ui, th, ru, u, Field::WallOff, &mut ed.wall_offset);
                let (lo, hi) = Field::WallOff.range();
                ed.wall_offset = ed.wall_offset.clamp(lo, hi);
            });
            ui.horizontal(|ui| {
                caption(ui, th, &tr(ru, Field::WallBase.label_key()));
                let u = ed.tool.units;
                num(ui, th, ru, u, Field::WallBase, &mut ed.wall_base);
                let (lo, hi) = Field::WallBase.range();
                ed.wall_base = ed.wall_base.clamp(lo, hi);
            });
            // a room and picked lines have no chain to go on with
            if ed.wall_mode() != Mode::Polyline {
                return;
            }
            let label = tr(ru, "opt.wall_chain");
            let r = widgets::checkbox(ui, th, &mut ed.tool.chain, &label);
            r.on_hover_text(tr(ru, "opt.wall_chain.tip"));
        });
}

/// The ribbon's door/window type: picking one sets the sizes of the next placed opening.
fn opening_type(ui: &mut egui::Ui, th: &Theme, ru: bool, ed: &mut Editor) {
    let kind = ed.otool.ty.kind;
    let scope = crate::fam_pick::Scope::of_opening(kind.model_name());
    let rows = crate::fam_pick::list(&ed.model, ed.cache_key(), scope);
    let items = super::type_items::family_items(&rows, ed.tool.units, ru);
    let mut pick = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        caption(ui, th, &tr(ru, "fam_type.pick"));
        pick = TypePick::new(("fam_type.ribbon", kind.model_name()), &items, ed.otool.ty.like)
            .texts(opening_texts(ru, kind))
            .hover(tr(ru, "fam_type.pick_tip"))
            .show(ui, th);
    });
    if let Some(Pick::Id(id)) = pick {
        if let Some(it) = rows.iter().find(|it| crate::fam_pick::id_of(it) == id) {
            ed.pick_family_type(id, it.width, it.height, it.sill);
        }
    }
}

/// The picker's words: with no family chosen it names what the next click places.
fn opening_texts(ru: bool, kind: crate::opening_tool::Kind) -> ddc_ui::widgets::type_pick::PickTexts {
    let mut texts = super::type_items::texts_tool(ru);
    let plain = if kind == crate::opening_tool::Kind::Door { "fam_pick.simple_door" } else { "fam_pick.simple_window" };
    texts.mixed = tr(ru, plain);
    texts
}

/// Preset values of `f` as quiet buttons; the one equal to the value shows selected.
fn presets(ui: &mut egui::Ui, th: &Theme, ru: bool, u: Units, f: Field, value: &mut f64) {
    for &v in f.presets() {
        let text = format_value(v, u);
        let tip = crate::tr_lang(ru, "opt.preset_tip", &[("v", &format!("{text} {}", unit_text(u, ru)))]);
        let r = widgets::Button::quiet(&text).small().tooltip(&tip, "").show(ui, th);
        if r.clicked() {
            *value = v;
        }
    }
}

pub(super) fn units(ui: &mut egui::Ui, th: &Theme, ru: bool, ed: &mut Editor) {
    let mm = tr(ru, "type_dialog.units.mm");
    let ft = tr(ru, "type_dialog.units.ftin");
    let sel = usize::from(ed.tool.units == Units::Imperial);
    let mut u = ed.tool.units;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        caption(ui, th, &tr(ru, "sel_chip.opt.units"));
        if let Some(i) = widgets::segmented(ui, th, &[mm.as_str(), ft.as_str()], sel) {
            u = if i == 1 {
                Units::Imperial
            } else {
                Units::Metric
            };
        }
    });
    ed.set_units(u);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ui::i18n::{Catalog, Lang};
    use ddc_ui::{Density, Mode as ThemeMode};

    fn ids(g: &[Group]) -> Vec<GroupId> {
        g.iter().map(|g| g.id).collect()
    }

    fn all_items(g: &[Group]) -> Vec<Item> {
        g.iter().flat_map(|g| g.items.clone()).collect()
    }

    #[test]
    fn select_shows_level_and_units_only() {
        for wall_opts in [true, false] {
            let g = opt_groups(Mode::Select, false, None, wall_opts);
            assert_eq!(ids(&g), [GroupId::Level, GroupId::Units]);
        }
        let g = opt_groups(Mode::Polyline, false, None, false);
        assert_eq!(ids(&g), [GroupId::Level, GroupId::Units]);
    }

    #[test]
    fn wall_has_arc_level_type_height_units() {
        for m in [Mode::Polyline, Mode::Rect, Mode::PickLine] {
            let g = opt_groups(m, false, None, true);
            assert_eq!(
                ids(&g),
                [GroupId::Arc, GroupId::Level, GroupId::Wall, GroupId::Units]
            );
            assert_eq!(
                g[2].items,
                [Item::WallType, Item::WallLine, Item::WallMore, Item::Num(Field::WallH)].to_vec()
            );
        }
    }

    /// Review S3: no wall type or height in the curtain wall or terrain option bar.
    #[test]
    fn wall_type_and_height_do_not_leak_into_curtain_or_terrain() {
        let g = opt_groups(Mode::Polyline, true, None, true);
        assert!(!ids(&g).contains(&GroupId::Wall));
        assert!(!all_items(&g).contains(&Item::WallType));
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        assert!(!other_tool_owns_bar(&ed));
        crate::topo::arm(&mut ed, crate::topo::Tool::Points, ddc_ui::Lang::En);
        assert!(other_tool_owns_bar(&ed));
    }

    #[test]
    fn curtain_adds_four_spacing_and_mullion_fields() {
        let g = opt_groups(Mode::Polyline, true, None, true);
        assert_eq!(
            ids(&g),
            [
                GroupId::Arc,
                GroupId::Curtain,
                GroupId::Level,
                GroupId::Units
            ]
        );
        assert_eq!(g[1].items.len(), 4);
    }

    #[test]
    fn sill_only_for_windows_and_voids() {
        let door = opt_groups(Mode::Select, false, Some(Kind::Door), true);
        let win = opt_groups(Mode::Select, false, Some(Kind::Window), true);
        let void = opt_groups(Mode::Select, false, Some(Kind::Void), true);
        assert_eq!(
            door[0].items,
            [Item::OpeningType, Item::Num(Field::OpW), Item::Num(Field::OpH)].to_vec()
        );
        assert!(win[0].items.contains(&Item::OpeningType));
        assert!(!void[0].items.contains(&Item::OpeningType), "a void has no fill type");
        for g in [&win, &void] {
            assert_eq!(g[0].id, GroupId::Opening);
            assert!(g[0].items.contains(&Item::Num(Field::OpSill)));
        }
        assert_eq!(ids(&door), [GroupId::Opening, GroupId::Level, GroupId::Units]);
        assert!(!all_items(&door).contains(&Item::Arc));
    }

    #[test]
    fn group_order_is_fixed_for_every_tool() {
        let order = [
            GroupId::Arc,
            GroupId::Curtain,
            GroupId::Opening,
            GroupId::Level,
            GroupId::Wall,
            GroupId::Units,
        ];
        let rank = |id: GroupId| order.iter().position(|x| *x == id).unwrap();
        for m in [Mode::Select, Mode::Polyline, Mode::Rect, Mode::PickLine] {
            for cw in [false, true] {
                for op in [None, Some(Kind::Door), Some(Kind::Window), Some(Kind::Void)] {
                    for wo in [false, true] {
                        let g = opt_groups(m, cw, op, wo);
                        let r: Vec<usize> = g.iter().map(|g| rank(g.id)).collect();
                        assert!(r.windows(2).all(|w| w[0] < w[1]), "{m:?} {cw} {op:?} {wo}");
                        assert!(g.iter().all(|g| !g.items.is_empty()));
                        assert!(ids(&g).contains(&GroupId::Units));
                    }
                }
            }
        }
    }

    #[test]
    fn ranges_keep_the_old_floors_and_limits() {
        let want = [
            (Field::CwU, (0.1, 20.0)),
            (Field::CwV, (0.1, 20.0)),
            (Field::MullionW, (0.01, 0.5)),
            (Field::MullionD, (0.01, 1.0)),
            (Field::OpW, (0.05, 20.0)),
            (Field::OpH, (0.05, 20.0)),
            (Field::OpSill, (0.0, 20.0)),
            (Field::WallH, (0.1, 100.0)),
        ];
        assert_eq!(want.len(), Field::ALL.len());
        for (f, r) in want {
            assert_eq!(f.range(), r, "{f:?}");
        }
    }

    #[test]
    fn slots_address_the_tool_values() {
        let mut cw = CurtainDefaults::default();
        let mut ty = OpeningType::window();
        let mut h = 3.0;
        for (i, f) in Field::ALL.iter().enumerate() {
            *f.slot(&mut cw, &mut ty, &mut h) = 1.0 + i as f64;
        }
        assert_eq!((cw.u, cw.v, cw.mullion), (1.0, 2.0, (3.0, 4.0)));
        assert_eq!((ty.width, ty.height, ty.sill, h), (5.0, 6.0, 7.0, 8.0));
    }

    #[test]
    fn typed_values_clamp_into_the_range() {
        crate::set_ui_lang(ddc_ui::i18n::Lang::Ru);
        let m = Units::Metric;
        let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-9);
        assert!(near(parse_value("1", m, Field::WallH), 0.1));
        assert!(near(parse_value("500000", m, Field::WallH), 100.0));
        assert!(near(parse_value("3000", m, Field::WallH), 3.0));
        assert_eq!(parse_value("0", m, Field::OpSill), Some(0.0));
        assert_eq!(parse_value("0", m, Field::OpW), None);
        assert_eq!(parse_value("abc", m, Field::OpW), None);
        assert_eq!(parse_value("", m, Field::OpW), None);
        assert!(near(parse_value("1 500,5", m, Field::CwU), 1.5005));
    }

    #[test]
    fn value_round_trips_through_format_and_parse() {
        for f in Field::ALL {
            let (lo, hi) = f.range();
            for v in [lo.max(0.05), 0.9, 1.5, hi.min(2.1)] {
                let v = v.clamp(lo, hi);
                let back = parse_value(&format_value(v, Units::Metric), Units::Metric, f).unwrap();
                assert!((back - v).abs() < 1e-9, "{f:?} {v} {back}");
                let ft = parse_value(&format_value(v, Units::Imperial), Units::Imperial, f)
                    .unwrap_or_else(|| panic!("{f:?} {v} imperial"));
                assert!((ft - v).abs() <= crate::units::INCH, "{f:?} {v} {ft}");
            }
        }
    }

    #[test]
    fn unit_is_mm_in_metric_and_empty_in_feet_inches() {
        assert_eq!(unit_text(Units::Metric, false), "mm");
        assert_ne!(unit_text(Units::Metric, true), "mm");
        assert_eq!(unit_text(Units::Imperial, false), "");
    }

    #[test]
    fn a_level_with_an_arabic_name_keeps_the_sign_before_its_height() {
        let lv = vec![(1, "المستوى 1".to_string(), 0.0)];
        let row = &level_items(&lv, Units::Metric, false)[0].1;
        let shown = ddc_ui::rtl::display_for(row, true);
        assert!(shown.contains("\u{b1}0.000"), "{shown}");
    }

    #[test]
    fn level_rows_are_top_down_with_elevation() {
        let lv = vec![
            (1, "L0".to_string(), 0.0),
            (2, "L1".to_string(), 3.0),
            (3, "L2".to_string(), 6.0),
        ];
        let rows = level_items(&lv, Units::Metric, true);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), [3, 2, 1]);
        assert!(rows[0].1.starts_with("L2   "));
        assert!(rows[0].1.ends_with("+6,000"));
        assert!(rows[2].1.ends_with("0,000"));
    }

    #[test]
    fn labels_exist_in_en_and_ru() {
        let en = Catalog::new(Lang::En);
        let ru = Catalog::new(Lang::Ru);
        let mut keys = vec![
            "opt.arc_tip",
            "spline.opt.spline",
            "spline.opt.spline_tip",
            "opt.level",
            "opt.type",
            "type_dialog.panels.level_tip",
            "type_dialog.panels.wall_type",
            "type_dialog.units.mm",
            "type_dialog.units.ftin",
            "length_input.opt.bad_length",
            "unit_fmt.unit.mm",
            "sel_chip.opt.units",
        ];
        for f in Field::ALL {
            keys.push(f.label_key());
            keys.push(f.tip_key());
        }
        for k in keys {
            let (e, r) = (en.t(k), ru.t(k));
            assert_ne!(e, k, "missing en {k}");
            assert_ne!(r, k, "missing ru {k}");
            assert!(!e.is_empty() && !r.is_empty(), "{k}");
        }
        for k in ["length_input.opt.bad_length", "opt.level", "opt.type", "opt.cw_u", "sel_chip.opt.units"] {
            assert_ne!(en.t(k), ru.t(k), "{k} not translated");
        }
    }

    #[test]
    fn presets_stay_in_range_and_have_a_tooltip() {
        assert_eq!(Field::WallH.presets(), &[2.7, 3.0]);
        for f in Field::ALL {
            let (lo, hi) = f.range();
            assert!(f.presets().iter().all(|v| (lo..=hi).contains(v)), "{f:?}");
        }
        for lang in [Lang::En, Lang::De, Lang::Es, Lang::Ar, Lang::Ja, Lang::Ru] {
            let c = Catalog::new(lang);
            assert!(c.t_in(lang, "opt.preset_tip").contains("{v}"), "{lang:?}");
        }
    }

    #[test]
    fn source_uses_no_raw_egui_widgets_or_literal_colors() {
        let src = include_str!("tool_opts.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for bad in [
            "ComboBox",
            "DragValue",
            "selectable_label",
            "ui.label(",
            "ui.add(",
            "ui.button(",
            "Slider",
            "TextEdit",
            "Color32::",
            "from_rgb",
        ] {
            assert!(!code.contains(bad), "raw widget or colour: {bad}");
        }
    }

    #[test]
    fn length_field_is_control_height_in_both_densities() {
        for dens in [Density::Compact, Density::Comfortable] {
            let th = Theme::new(ThemeMode::Light, dens);
            let ctx = ddc_ui::theme::headless_ctx();
            let mut h = 0.0;
            let mut v = 1.5;
            let _ = ctx.run(Default::default(), |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    h = ui
                        .horizontal(|ui| {
                            num(ui, &th, false, Units::Metric, Field::CwU, &mut v);
                        })
                        .response
                        .rect
                        .height();
                });
            });
            assert!(h >= th.d().control - 0.5, "{dens:?}: {h}");
            assert!(h <= th.d().control + 0.5, "{dens:?}: {h}");
            assert_eq!(v, 1.5);
        }
    }
}

#[cfg(test)]
mod one_door_name_tests {
    use ddc_ui::i18n::Lang;

    /// The tool's picker, the family list and the placed door call the plain door the same.
    #[test]
    fn the_plain_door_has_one_name() {
        for lang in [Lang::En, Lang::De, Lang::Ar] {
            let name = crate::catalog().t_in(lang, "fam_pick.simple_door");
            let placed = crate::shell::panels::library_win::family_label_in(lang, "Door Single");
            assert_eq!(placed, name, "{lang:?}");
            let window = crate::shell::panels::library_win::family_label_in(lang, "Window Fixed");
            assert_eq!(window, crate::catalog().t_in(lang, "fam_pick.simple_window"), "{lang:?}");
        }
        let picker = super::opening_texts(false, crate::opening_tool::Kind::Door).mixed;
        assert_eq!(picker, super::tr(false, "fam_pick.simple_door"));
    }
}

#[cfg(test)]
mod own_option_tests {
    use super::*;
    use crate::wall_tool::{Event, Key};
    use ddc_geom::v2;
    use ddc_ui::i18n::Lang;

    const WALLS: [&str; 4] = ["arch.wall", "str.wall", "arch.wall_room", "arch.wall_pick"];

    fn started(id: &str) -> Option<crate::shell::EditorApp> {
        let mut a = crate::layout_contract::app_in(Lang::En);
        a.run(id).then_some(a)
    }

    fn click(ed: &mut Editor, x: f64, y: f64) {
        ed.handle(Event::Move(v2(x, y)));
        ed.handle(Event::Click(v2(x, y)));
    }

    /// Every drawing command shows its own options and none of another tool.
    #[test]
    fn every_drawing_command_shows_only_its_own_options() {
        let reg = ddc_ui::commands::Registry::builtin();
        let ids = reg.all().iter().filter(|c| c.alias.is_none() && crate::quick::defaults::draws_elements(&c.id));
        let (mut bad, mut walls) = (vec![], 0);
        for id in ids.map(|c| c.id.clone()) {
            crate::file_pick::script_picks(vec![]);
            let Some(a) = started(&id) else { continue };
            let shown: Vec<GroupId> = tool_groups(&a.ed).iter().map(|g| g.id).collect();
            let wall = WALLS.contains(&id.as_str());
            walls += usize::from(wall);
            let form = matches!(id.as_str(), "mass.extrude" | "mass.void" | "mass.blend" | "mass.sweep" | "mass.swept_blend" | "mass.freeform");
            let want = [
                (GroupId::Wall, wall),
                (GroupId::Arc, wall || id == "arch.curtain_wall"),
                (GroupId::Curtain, id == "arch.curtain_wall"),
                (GroupId::Opening, matches!(id.as_str(), "arch.door" | "arch.window" | "arch.opening")),
                (GroupId::Form, form),
                (GroupId::Beam, id == crate::line_pick::BEAM_CMD),
            ];
            for (g, there) in want {
                if shown.contains(&g) != there {
                    bad.push(format!("{id}: {g:?} shown {}", !there));
                }
            }
        }
        crate::file_pick::clear_script();
        assert!(walls >= 3, "the wall commands were walked over");
        assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
    }

    /// The wall options shown are those of the wall that is drawn.
    #[test]
    fn the_wall_options_make_the_wall() {
        for (id, end) in [("arch.wall", (4.0, 0.0)), ("arch.wall_room", (4.0, 3.0))] {
            let mut a = started(id).unwrap();
            assert!(a.ed.types.len() > 1, "two types to choose from");
            let other = usize::from(a.ed.current_type == 0);
            (a.ed.current_type, a.ed.height) = (other, 2.4);
            let ty = a.ed.types[other].id;
            click(&mut a.ed, 0.0, 0.0);
            click(&mut a.ed, end.0, end.1);
            // a chain is built when it is finished
            a.ed.handle(Event::Key(Key::Enter));
            let w = a.ed.walls.first().unwrap_or_else(|| panic!("{id}: {:?}", a.ed.status));
            assert!((w.height - 2.4).abs() < 1e-9, "{id}: {}", w.height);
            let made: i64 = a.ed.model.sql().query_row("SELECT wtype FROM wall WHERE id=?1", [w.id], |r| r.get(0)).unwrap();
            assert_eq!(made, ty, "{id}");
        }
    }

    /// The height field of a form is its height; a number typed after it comes first.
    #[test]
    fn the_size_shown_for_a_form_makes_it() {
        for (typed, h) in [("", 2.5), ("4 m", 4.0)] {
            let mut a = started("mass.extrude").unwrap();
            let ed = &mut a.ed;
            (ed.tool.grid_on, ed.tool.mark) = (false, crate::units::DecimalMark::Point);
            assert_eq!(form_size(ed), Some((Field::FormH, 6.0)));
            set_form_size(ed, 2.5);
            assert_eq!(form_size(ed), Some((Field::FormH, 2.5)));
            for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)] {
                click(ed, x, y);
            }
            typed.chars().for_each(|c| ed.handle(Event::Char(c)));
            ed.handle(Event::Key(Key::Enter));
            let ids = ed.model.masses().unwrap();
            assert_eq!(ids.len(), 1, "{:?}", ed.status);
            let v = ed.model.mass_body(ids[0]).unwrap().volume();
            assert!((v - 2.0 * h).abs() < 1e-9, "{typed:?}: {v}");
        }
    }

    /// The section and the height chosen for picked beams stay for the next ones.
    #[test]
    fn the_beam_options_make_the_beams() {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::line_pick::start_on(&mut ed, LineKind::Beam, false);
        let name = crate::line_pick::beam_types(&ed).last().cloned().unwrap();
        assert_ne!(name, ed.tool.lp.beam_type);
        crate::line_pick::choose_beam_type(&mut ed, name.clone());
        ed.tool.lp.beam_z = Some(2.2);
        for y in [0.0, 3.0] {
            ed.tool.underlay_segs = std::sync::Arc::new(vec![(v2(0.0, y), v2(6.0, y))]);
            ed.tool.lp.layers = std::sync::Arc::new(vec![1]);
            click(&mut ed, 3.0, y);
        }
        let mut st = ed.model.sql().prepare("SELECT t.name, b.az FROM beam b JOIN member_type t ON t.id=b.mtype").unwrap();
        let made: Vec<(String, f64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(made.len(), 2, "{:?}", ed.status);
        assert!(made.iter().all(|m| m.0 == name && (m.1 - 2.2).abs() < 1e-9), "{made:?}");
    }
}
