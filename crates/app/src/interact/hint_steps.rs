// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the next click is, for every tool and step: the card's first row. The wall tool keeps
//! its rows in `hints::TABLE`; a tool not named here falls back to that table too.
use super::hints::{for_scope, Chord, Hint, ESC_CANCEL, ESC_EXIT, ESC_POINT, NEXT_SNAP, TURN};
use super::input::{Key, Mods};
use super::scope::{ModOp, Scope};
use crate::editor::Editor;

const PICK_WALL: &str = "ix.hint.pick_wall";
const PICK_FACE: &str = "ix.hint.pick_face";
const PICK_SURFACE: &str = "ix.hint.pick_surface";
const PICK_ELEMENT: &str = "ix.hint.pick_element";
const PICK_MASS: &str = "ix.hint.pick_mass";
const PICK_LINE: &str = "ix.hint.pick_line";
const PICK_CONNECTOR: &str = "ix.hint.pick_connector";
const PICK_ROOF: &str = "ix.hint.pick_roof";
const INSIDE_LOOP: &str = "ix.hint.inside_loop";
const ROOMS: &str = "ix.hint.rooms";
const END_POINT: &str = "ix.hint.end_point";
const CORNER: &str = "ix.hint.corner";
const SIDE: &str = "ix.hint.side";
const DEPTH: &str = "ix.hint.depth";
const LEADER_TIP: &str = "ix.hint.leader_tip";
const TEXT_POS: &str = "ix.hint.text_pos";
const LABEL_POS: &str = "ix.hint.label_pos";
const CENTER: &str = "ix.hint.center";
const AXIS_POINT: &str = "ix.hint.axis_point";
const RADIUS_POINT: &str = "ix.hint.radius_point";
const ARC_POINT: &str = "ix.hint.arc_point";
const OPPOSITE: &str = "ix.hint.opposite_corner";
const SPLIT_START: &str = "ix.hint.split_start";
const CUT_END: &str = "ix.hint.cut_end";

/// Clicks of the tools the card reads from the app (`ix_card::app_rows`, `Edit3d::pick_hint`).
const APP_KEYS: [&str; 7] = [
    "ix.hint.pick_reference",
    "ix.hint.place_line",
    "ix.hint.pick_opening",
    "ix.hint.pick_attach_target",
    "ix.hint.pick_floor",
    "ix.hint.second_element",
    "ix.hint.cut_target",
];

/// Every click key this file adds (the translation test reads them).
pub(super) const KEYS: [&str; 31] = [
    PICK_WALL,
    PICK_FACE,
    PICK_SURFACE,
    PICK_ELEMENT,
    PICK_MASS,
    PICK_LINE,
    PICK_CONNECTOR,
    PICK_ROOF,
    INSIDE_LOOP,
    ROOMS,
    END_POINT,
    CORNER,
    SIDE,
    DEPTH,
    LEADER_TIP,
    TEXT_POS,
    LABEL_POS,
    CENTER,
    AXIS_POINT,
    RADIUS_POINT,
    ARC_POINT,
    OPPOSITE,
    SPLIT_START,
    CUT_END,
    APP_KEYS[0],
    APP_KEYS[1],
    APP_KEYS[2],
    APP_KEYS[3],
    APP_KEYS[4],
    APP_KEYS[5],
    APP_KEYS[6],
];

const FIRST: &str = "ix.hint.first_point";
const NEXT: &str = "ix.hint.next_point";
const PLACE: &str = "ix.hint.place";
const POINT: &str = "ix.hint.pick_point";
const SELECT: &str = "ix.hint.select";
const DROP: &str = "ix.hint.drop";
const VERTEX: &str = "ix.hint.add_vertex";

/// The rows of one step: what the click does, then what typing and Enter do.
#[derive(Clone, Copy)]
struct Next {
    click: Option<&'static str>,
    typed: Option<&'static str>,
    enter: Option<&'static str>,
}

const fn click(key: &'static str) -> Next {
    Next { click: Some(key), typed: None, enter: None }
}

impl Next {
    const fn length(mut self) -> Self {
        self.typed = Some("ix.hint.length");
        self
    }
    const fn value(mut self) -> Self {
        self.typed = Some("ix.hint.value");
        self
    }
    const fn finish(mut self) -> Self {
        self.enter = Some("ix.hint.finish");
        self
    }
    const fn apply(mut self) -> Self {
        self.enter = Some("ix.hint.apply");
        self
    }

    fn rows(self, placing: bool, esc: Hint) -> Vec<Hint> {
        let mut v: Vec<Hint> = self.click.map(|k| Hint::new(Chord::Click, k)).into_iter().collect();
        v.extend(self.typed.map(|k| Hint::new(Chord::Digits, k)));
        v.extend(self.enter.map(|k| Hint::new(Chord::Enter, k)));
        // only a placing tool has these rows; their conditions keep them to tools that take them
        if placing {
            v.extend([TURN, NEXT_SNAP]);
        }
        v.push(esc);
        v
    }
}

/// A point of a run: the first one, then more until Enter.
fn run_point(first: bool) -> Next {
    if first {
        click(FIRST)
    } else {
        click(NEXT).length().finish()
    }
}

/// Rows of the armed tool at its step; None keeps the table's.
pub(super) fn rows(ed: &Editor, scope: &Scope) -> Option<Vec<Hint>> {
    let (tool, step, placing) = match scope {
        Scope::Placing { tool } => (tool.0, "place", true),
        Scope::Drafting { tool, step } => (tool.0, *step, false),
        Scope::Reshaping { .. } => return shape(ed),
        _ => return None,
    };
    if tool.starts_with("ann.") {
        return Some(annot(ed, scope, tool, step));
    }
    let esc = if placing { ESC_EXIT } else { ESC_CANCEL };
    let next = if let Some(a) = ed.model_tool().filter(|a| a.kind.commands().contains(&tool)) {
        model(a)
    } else if let Some(m) = ed.mass.as_ref().filter(|m| m.cmd.id() == tool) {
        mass(m.cmd, m.step())
    } else if let Some(t) = ed.topo.tool.filter(|t| t.command() == tool) {
        topo(t, step != "next")
    } else if let Some(m) = ed.sketch.as_ref().filter(|_| tool == "sketch") {
        sketch(m.draw, m.pending.len())
    } else if tool.starts_with("arch.solid_") || tool.starts_with("arch.void_") {
        let (stage, first) = crate::solid_tools::armed_stage()?;
        match stage {
            "axis" => click(AXIS_POINT),
            _ => run_point(first),
        }
    } else if tool.starts_with("e3d.") {
        e3d(tool, step != "next")
    } else {
        match tool {
            "edit.paste" | "mod.group_place" | "arch.roof_taper" => click(PLACE),
            "mod.match" => click(PICK_ELEMENT),
            "arch.roof_join" | "arch.skylight" => click(PICK_ROOF),
            "arch.roof_barrel" => click([FIRST, END_POINT, DEPTH][crate::roof_edge_tools::points_taken().min(2)]),
            "arch.door" | "arch.window" | "arch.opening" => click(PICK_WALL),
            "arch.curtain_wall" => run_point(step != "next"),
            "arch.wall_room" => click(if step == "next" { OPPOSITE } else { FIRST }),
            "arch.wall_pick" | crate::line_pick::GRID_CMD | crate::line_pick::BEAM_CMD => click(PICK_LINE),
            _ => return None,
        }
    };
    // nothing is under way before the first click: Esc leaves the tool
    let esc = match step {
        _ if next.enter.is_some() => ESC_CANCEL,
        "first" | "made" | "pick" | "one" | "more" => ESC_EXIT,
        // a line pick is never under way: its step names the side, not how far it is
        _ if matches!(tool, "arch.wall_pick" | crate::line_pick::GRID_CMD | crate::line_pick::BEAM_CMD) => ESC_EXIT,
        _ => esc,
    };
    let mut v = next.rows(placing, esc);
    if let Some(a) = ed.model_tool().filter(|a| a.kind.commands().contains(&tool)) {
        own_keys(a, &mut v);
    }
    Some(v)
}

/// The keys of a model tool with a point down or a wall picked: C closes, Space turns a beam over,
/// Esc gives up the last one.
fn own_keys(a: &crate::tools::Active, v: &mut Vec<Hint>) {
    if a.pts.is_empty() && a.picked.is_empty() {
        return;
    }
    let Some(esc) = v.pop() else { return };
    if crate::tools::can_close(a) {
        v.push(Hint::new(Chord::Key(Key::Close, Mods::NONE), "ix.hint.close"));
    }
    if a.kind == crate::tools::Kind::Beam {
        v.push(Hint::new(Chord::Space, "annot_text.opt.flip"));
    }
    v.push(if a.kind.steps_back() || !a.picked.is_empty() { ESC_POINT } else { esc });
}

fn model(a: &crate::tools::Active) -> Next {
    use crate::tools::loop_shapes::{self, SketchShape};
    use crate::tools::Kind;
    let shaped = loop_shapes::active(a);
    match a.step() {
        "walls" => click(PICK_WALL).finish(),
        "pick" => click(INSIDE_LOOP),
        "made" => click(if a.opts.pick { INSIDE_LOOP } else { FIRST }),
        "place" => match a.kind {
            Kind::Room => click(INSIDE_LOOP),
            Kind::Zone => click(ROOMS).finish(),
            Kind::Connect | Kind::Disconnect => click(PICK_CONNECTOR),
            _ => click(PLACE),
        },
        "first" if a.kind == Kind::StripFooting && a.opts.pick => click(PICK_WALL),
        "first" if shaped && a.opts.shape != SketchShape::Rect => click(CENTER),
        "first" => click(FIRST),
        "corner" => click(CORNER),
        "side" => click(SIDE),
        "end" if a.kind == Kind::Gridshell => click(OPPOSITE),
        "end" => click(END_POINT).length(),
        _ if shaped => click(if a.opts.shape == SketchShape::Rect { OPPOSITE } else { RADIUS_POINT }),
        _ => run_point(false),
    }
}

fn mass(cmd: crate::mass_tools::Cmd, step: &str) -> Next {
    use crate::mass_tools::Cmd;
    let first = step == "first";
    match cmd {
        Cmd::Freeform if first => click(FIRST),
        Cmd::Freeform => click(OPPOSITE).value(),
        Cmd::Revolve if first => click(CENTER),
        Cmd::Revolve => click(RADIUS_POINT).value(),
        Cmd::Extrude | Cmd::Void | Cmd::Blend | Cmd::SweptBlend | Cmd::Sweep if first => click(FIRST),
        Cmd::Extrude | Cmd::Void | Cmd::Blend | Cmd::SweptBlend | Cmd::Sweep => click(NEXT).value().finish(),
        Cmd::PushPull if first => click(PICK_FACE),
        Cmd::PushPull => click(PICK_FACE).value().apply(),
        Cmd::Panelize | Cmd::SurfaceShell | Cmd::Thicken if first => click(PICK_SURFACE),
        // the surface is picked: only the number is asked
        Cmd::Panelize | Cmd::SurfaceShell | Cmd::Thicken => {
            Next { click: None, typed: None, enter: None }.value().apply()
        }
        Cmd::PushRegion if first => click(PICK_FACE),
        Cmd::PushRegion => click(NEXT).value().apply(),
        Cmd::Union | Cmd::Subtract | Cmd::Intersect | Cmd::Floors => click(PICK_MASS),
        Cmd::Join | Cmd::Unjoin | Cmd::Cut => click(PICK_ELEMENT),
        Cmd::Fillet | Cmd::Chamfer | Cmd::Shell | Cmd::Offset | Cmd::Draft => click(PICK_FACE).value().apply(),
        // a distance, a spacing and a slope may be typed before the click
        Cmd::SplitFace | Cmd::CurtainByFace | Cmd::RoofByFace => click(PICK_FACE).value(),
        Cmd::Paint | Cmd::WallByFace | Cmd::SlabByFace => click(PICK_FACE),
    }
}

fn topo(t: crate::topo::Tool, first: bool) -> Next {
    use crate::topo::Tool;
    match t {
        Tool::Edit => click(SELECT).value(),
        Tool::Survey => click(POINT),
        Tool::Points => run_point(first).value(),
        Tool::Boundary | Tool::Region | Tool::Pad | Tool::Smooth | Tool::Flatten => run_point(first),
    }
}

fn sketch(draw: crate::sketch_mode::Draw, taken: usize) -> Next {
    use crate::sketch_mode::Draw;
    let next = match (draw, taken) {
        (Draw::PickWalls, _) => click(PICK_WALL),
        (Draw::Ellipse, 0) => click(CENTER),
        (Draw::Ellipse, 1) => click(AXIS_POINT),
        (Draw::Ellipse, _) => click(RADIUS_POINT),
        (_, 0) => click(FIRST),
        (Draw::Arc3, 1) | (Draw::SlopeArrow, _) => click(END_POINT),
        (Draw::Arc3, _) => click(ARC_POINT),
        (Draw::Line, _) => click(NEXT).length(),
        (Draw::Spline, _) => click(NEXT),
    };
    next.finish()
}

fn shape(ed: &Editor) -> Option<Vec<Hint>> {
    use crate::shape_edit::ShapeTool;
    let s = ed.shape.as_ref()?;
    let next = match s.tool {
        ShapeTool::Modify => click(POINT).value(),
        ShapeTool::AddPoint => click(VERTEX).value(),
        ShapeTool::SplitLine if s.pending.is_none() => click(FIRST).value(),
        ShapeTool::SplitLine => click(END_POINT).value(),
        ShapeTool::Drain => click(PLACE).value(),
    };
    Some(next.finish().rows(false, ESC_CANCEL))
}

fn annot(ed: &Editor, scope: &Scope, tool: &str, step: &str) -> Vec<Hint> {
    let (taken, elbow, fixed) = crate::annot_text::clicks(ed);
    let click = match tool {
        "ann.text" => Some(TEXT_POS),
        "ann.leader" => Some(match crate::annot_text::armed_step() {
            Some("drop_leader") => PICK_LINE,
            _ if taken == 0 => LEADER_TIP,
            _ if elbow && taken == 1 => CORNER,
            Some("add_leader") => LEADER_TIP,
            _ => TEXT_POS,
        }),
        "ann.spot_elev" | "ann.spot_coord" => Some(if taken == 0 { POINT } else { LABEL_POS }),
        "ann.detail" if fixed => Some(PLACE),
        "ann.detail" => Some(if taken == 0 { FIRST } else { END_POINT }),
        "ann.dim_chain" => Some(PICK_WALL),
        "ann.detail_line" | "ann.region" | "ann.cloud" if taken == 0 => Some(FIRST),
        _ => None,
    };
    let mut v = for_scope(scope).to_vec();
    if let (Some(key), Some(h)) = (click, v.iter_mut().find(|h| h.chord == Chord::Click)) {
        h.action_key = key;
    }
    // the chain picks walls and has no snaps to step through
    let snaps = step == "place" && tool != "ann.dim_chain";
    if snaps && !v.iter().any(|h| h.chord == Chord::Tab) {
        v.insert(v.len().saturating_sub(1), NEXT_SNAP);
    }
    v
}

/// 3D creation: the tool is named by its command, the step by whether a point is down.
fn e3d(tool: &str, first: bool) -> Next {
    match tool {
        "e3d.column" => click(PLACE),
        "e3d.beam" if !first => click(END_POINT).length(),
        "e3d.beam" => click(FIRST),
        _ => run_point(first),
    }
}

/// Rows of a modify operation: what the click means changes from step to step.
pub(super) fn modify_step(op: ModOp, step: &str) -> Vec<Hint> {
    let next = match (op, step) {
        (_, "select") => click(SELECT).apply(),
        (ModOp::Move | ModOp::Copy, "second") => click(DROP),
        (ModOp::Offset, _) | (ModOp::Split, "parts") => click(PICK_WALL).value(),
        (ModOp::Split, "slab") => click(CUT_END),
        (ModOp::Split, _) => click(SPLIT_START),
        (ModOp::Align, "first") | (ModOp::Mirror, "pick") => click(PICK_LINE),
        (ModOp::Extend, "boundary") => click(PICK_ELEMENT),
        (ModOp::Trim | ModOp::Extend | ModOp::Align, _) => click(PICK_WALL),
        (ModOp::Rotate | ModOp::Scale | ModOp::Array, _) => click(POINT).value(),
        _ => click(POINT),
    };
    let mut v = next.rows(false, ESC_CANCEL);
    if matches!((op, step), (ModOp::Move | ModOp::Copy, "second")) {
        v.insert(1, Hint::new(Chord::Digits, "ix.hint.distance"));
    }
    if step == "select" {
        v.insert(1, Hint::new(Chord::Drag, "ix.hint.box_select"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interact::Interaction;
    use crate::wall_tool::Event;
    use ddc_geom::v2;
    use ddc_ui::i18n::Lang;

    fn fresh() -> Editor {
        Editor::new_in_memory().unwrap()
    }

    /// The click row of the tool armed in `ed`.
    fn first(ed: &mut Editor, name: &str) -> &'static str {
        Interaction::refresh(ed);
        assert!(*ed.ix.scope() != Scope::Idle, "{name} shows no card");
        let rows = ed.ix.hints(ed);
        rows.first().unwrap_or_else(|| panic!("{name} has no rows")).action_key
    }

    /// Every tool of the ribbon, armed: its first row names what to click, never a bare
    /// «next point», «select» or «drop»; «place» only where one click places the thing.
    #[test]
    fn every_tool_names_the_next_click() {
        use crate::tools::Kind;
        let named = |name: &str, key: &str| assert!(![NEXT, SELECT, DROP].contains(&key), "{name}: {key}");
        for kind in Kind::ALL {
            let mut ed = fresh();
            crate::tools::arm(&mut ed, kind, Lang::En);
            let key = first(&mut ed, kind.key());
            named(kind.key(), key);
            let places = matches!(
                kind,
                Kind::Column
                    | Kind::StructColumn
                    | Kind::Component
                    | Kind::Footing
                    | Kind::Terminal
                    | Kind::Fixture
                    | Kind::Light
                    | Kind::Device
                    | Kind::Equipment
            );
            assert_eq!(key == PLACE, places, "{}: {key}", kind.key());
        }
        for (id, cmd) in crate::mass_tools::COMMANDS {
            let mut ed = fresh();
            crate::mass_tools::arm(&mut ed, *cmd, Lang::En);
            let key = first(&mut ed, id);
            named(id, key);
            assert_ne!(key, PLACE, "{id}");
        }
        use crate::topo::Tool;
        for tool in [Tool::Points, Tool::Survey] {
            let mut ed = fresh();
            crate::topo::arm(&mut ed, tool, Lang::En);
            named(tool.key(), first(&mut ed, tool.key()));
        }
        for kind in crate::solid_tools::Kind::ALL {
            for void in [false, true] {
                let mut ed = fresh();
                crate::solid_tools::arm(&mut ed, kind, void, Lang::En);
                assert_eq!(first(&mut ed, kind.command(void)), FIRST);
            }
        }
        use crate::annot_text::Kind as Ann;
        for (kind, want) in [
            (Ann::Text, TEXT_POS),
            (Ann::Leader, LEADER_TIP),
            (Ann::DetailLine, FIRST),
            (Ann::Region, FIRST),
            (Ann::Cloud, FIRST),
            (Ann::SpotElev, POINT),
            (Ann::SpotCoord, POINT),
            (Ann::DimChain, PICK_WALL),
            (Ann::AddLeader, LEADER_TIP),
            (Ann::DropLeader, PICK_LINE),
        ] {
            let mut ed = fresh();
            crate::annot_text::arm(&mut ed, kind, Lang::En);
            assert_eq!(first(&mut ed, "annotation"), want, "{kind:?}");
        }
    }

    /// Esc drops the last picked wall: the card says so, and with none picked it does not.
    #[test]
    fn esc_of_a_picked_wall_is_one_step_back() {
        use crate::tools::Kind;
        for kind in [Kind::Floor, Kind::Roof] {
            let mut ed = fresh();
            crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0))]);
            crate::tools::arm(&mut ed, kind, Lang::En);
            ed.model_tool_mut().unwrap().opts.walls = true;
            let back = |ed: &mut Editor| {
                Interaction::refresh(ed);
                ed.ix.hints(ed).iter().any(|h| h.action_key == ESC_POINT.action_key)
            };
            assert!(!back(&mut ed), "{kind:?}: nothing picked");
            let id = ed.walls[0].id;
            ed.model_tool_mut().unwrap().picked = vec![id];
            assert!(back(&mut ed), "{kind:?}");
        }
    }

    /// The card of the running app: its own rows, else the editor's.
    fn card(a: &crate::shell::EditorApp) -> Vec<&'static str> {
        let rows = crate::ix_card::app_rows(a).unwrap_or_else(|| a.ed.ix.hints(&a.ed));
        rows.iter().map(|h| h.action_key.trim_start_matches("ix.hint.")).collect()
    }

    /// The tools the editor's scope does not know: the plan's annotation and modify tools,
    /// "Level" and the picking tools of the 3D view.
    #[test]
    fn every_app_tool_names_the_next_click() {
        let mut a = crate::layout_contract::app_in(Lang::En);
        for (cmd, first) in [
            ("ann.dim", "pick_reference"),
            ("ann.dim_angular", "pick_wall"),
            ("ann.dim_radial", "pick_wall"),
            ("mod.distribute", "pick_opening"),
            ("mod.match_type", "pick_element"),
            ("ann.tag", "pick_element"),
            ("ann.number", "pick_element"),
            ("ann.measure_distance", "first_point"),
            ("ann.measure_gap", "pick_wall"),
            ("ann.measure_angle", "pick_wall"),
            ("ann.measure_area", "pick_wall"),
        ] {
            a.plan.b.drop_tools();
            a.ed.set_mode(crate::wall_tool::Mode::Select);
            a.ed.selection.clear();
            a.run(cmd);
            assert_eq!(card(&a), [first, "exit"], "{cmd}");
            assert!(a.step_hint_text().is_some(), "{cmd}: no step line");
        }
        a.plan.b.drop_tools();
        (a.section, a.sview.level_tool) = (Some(1), true);
        assert_eq!(card(&a), ["pick_point", "value", "apply", "exit"]);
        assert_eq!(a.step_hint(), Some(("level".into(), "place".into())));
        (a.section, a.sview.level_tool) = (None, false);

        use crate::edit3d::host3d::Op;
        use crate::edit3d::Tool;
        a.view3d = true;
        for (tool, first) in [
            (Tool::Face, "pick_face"),
            (Tool::Pick3, "pick_point"),
            (Tool::Host(Op::AttachTop), "pick_wall"),
            (Tool::Host(Op::AttachBase), "pick_wall"),
            (Tool::Host(Op::Join), "pick_element"),
            (Tool::Host(Op::Unjoin), "pick_element"),
            (Tool::Host(Op::Cut), "pick_element"),
        ] {
            a.view.e3.set_tool(tool);
            assert_eq!(card(&a), [first, "exit"], "{tool:?}");
        }
    }

    /// After the surface is picked only the number is asked.
    #[test]
    fn a_surface_command_asks_for_value_and_enter() {
        use crate::mass_tools::Cmd;
        for cmd in [Cmd::Panelize, Cmd::SurfaceShell, Cmd::Thicken] {
            let rows = mass(cmd, "next").rows(false, ESC_CANCEL);
            let keys: Vec<_> = rows.iter().map(|h| h.action_key).collect();
            assert_eq!(keys, ["ix.hint.value", "ix.hint.apply", "ix.hint.cancel"], "{cmd:?}");
        }
    }

    #[test]
    fn a_face_command_with_a_typed_number_names_it() {
        use crate::mass_tools::Cmd;
        for cmd in [Cmd::SplitFace, Cmd::CurtainByFace, Cmd::RoofByFace] {
            let rows = mass(cmd, "first").rows(false, ESC_EXIT);
            assert!(rows.iter().any(|h| h.action_key == "ix.hint.value"), "{cmd:?}");
        }
    }

    #[test]
    fn leader_spot_and_loop_modes_name_their_steps() {
        use crate::annot_text::Kind as Ann;
        for (kind, then) in [(Ann::Leader, TEXT_POS), (Ann::SpotElev, LABEL_POS), (Ann::SpotCoord, LABEL_POS)] {
            let mut ed = fresh();
            crate::annot_text::arm(&mut ed, kind, Lang::En);
            ed.handle(Event::Move(v2(1.0, 1.0)));
            ed.handle(Event::Click(v2(1.0, 1.0)));
            assert_eq!(first(&mut ed, "annotation"), then, "{kind:?}");
        }
        use crate::tools::Kind;
        for kind in [Kind::Floor, Kind::Ceiling, Kind::Roof] {
            let mut ed = fresh();
            crate::tools::arm(&mut ed, kind, Lang::En);
            for (pick, walls, want) in [(true, false, INSIDE_LOOP), (false, true, PICK_WALL), (false, false, FIRST)] {
                let a = ed.model_tool_mut().unwrap();
                (a.opts.pick, a.opts.walls) = (pick, walls);
                assert_eq!(first(&mut ed, kind.key()), want, "{} {pick} {walls}", kind.key());
            }
        }
        let split = |step| modify_step(ModOp::Split, step)[0].action_key;
        assert_eq!([split("pick"), split("slab")], [SPLIT_START, CUT_END]);
    }

    /// The card keeps its rows while the snaps under the pointer pass between one and two, and
    /// a tool that does not snap shows no Tab whatever the list still holds.
    #[test]
    fn tab_keeps_its_place_and_only_where_the_tool_snaps() {
        let snap = |x: f64| crate::snap::Snap { p: v2(x, 0.0), kind: crate::snap::SnapKind::Free };
        let mut ed = fresh();
        crate::tools::arm(&mut ed, crate::tools::Kind::Column, Lang::En);
        Interaction::refresh(&mut ed);
        let tab = |ed: &Editor| ed.ix.hints(ed).iter().any(|h| h.chord == Chord::Tab);
        ed.tool.snaps = vec![snap(0.0)];
        let (one, rows_one) = (tab(&ed), ed.ix.hint_rows(&ed));
        ed.tool.snaps = vec![snap(0.0), snap(1.0)];
        let (two, rows_two) = (tab(&ed), ed.ix.hint_rows(&ed));
        assert!(!one && two);
        assert_eq!(rows_one.len(), rows_two.len());
        assert_eq!(rows_one.iter().filter(|r| r.idle).count(), 1);
        assert!(rows_two.iter().all(|r| !r.idle));

        let mut ed = fresh();
        ed.opening_mode = true;
        ed.tool.snaps = vec![snap(0.0), snap(1.0)];
        Interaction::refresh(&mut ed);
        assert!(!tab(&ed) && ed.ix.hint_rows(&ed).iter().all(|r| !r.idle));
    }
}
