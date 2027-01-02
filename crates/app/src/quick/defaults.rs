// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Smart defaults: the last type and sizes per category (kept between launches) are filled in when
//! a tool starts; a tool started in a section switches the view to the current level's plan (in 3D
//! it stays: `edit3d::plan_route` routes it there).
use crate::editor::Editor;
use crate::shell::EditorApp;
use crate::tools::{Active, Kind};
use crate::wall_tool::Mode;
use ddc_ui::uxstate::UxState;

/// Category of the active tool: `wall`, `pick`, `door`, `window`, `tool.<kind>`.
pub fn tool_key(ed: &Editor) -> Option<String> {
    if let Some(t) = ed.model_tool() {
        return Some(format!("tool.{}", t.title()));
    }
    if ed.opening_mode {
        return Some(match ed.otool.ty.kind {
            crate::opening_tool::Kind::Door => "door".into(),
            crate::opening_tool::Kind::Window => "window".into(),
            crate::opening_tool::Kind::Void => "void".into(),
        });
    }
    // any armed tool reads as the wall's mode: a text or a leader has no defaults, and it is
    // `follow` that knows the views it is drawn in
    if crate::annot_text::armed() {
        return None;
    }
    match ed.wall_mode() {
        Mode::Polyline | Mode::Rect => Some("wall".into()),
        // picks lines of the plan's drawing: it has no defaults, but a sheet or section hides it
        Mode::PickLine => Some("pick".into()),
        _ => None,
    }
}

/// Once per frame: on tool start apply defaults (a section over the plan gives way to it); while active,
/// remember values.
pub fn track(app: &mut EditorApp) {
    crate::tools::follow_type(&mut app.ed);
    let k = tool_key(&app.ed);
    if k != app.quick.tool_was && k.is_some() {
        // the tool draws in the plan or in 3D: nothing else may stay over them
        crate::sheet_view::deactivate();
        crate::drafting_view::deactivate();
        if !crate::view_cmds::section_beside_plan(app) {
            app.section = None;
        }
        restore(&mut app.ed, &app.quick.ux);
    }
    app.quick.tool_was = k;
    remember(app);
    // a run tool of the 3D view holds its options itself
    if app.view3d {
        if let Some(t) = app.view.e3.run_options() {
            app.quick.dirty |= keep(t, &mut app.quick.ux);
        }
    }
}

/// The tool `cmd` takes its clicks and keys in the plan, and another view covers it.
pub(crate) fn behind_a_view(app: &EditorApp, cmd: &str) -> bool {
    if crate::ai::ui::modes::current().is_some() || crate::view_cmds::plan_shown() {
        return false;
    }
    if crate::sheet_view::active().is_some() {
        return true;
    }
    if crate::drafting_view::active().is_some() {
        // they measure the building, a drafting view has none
        let of_model = matches!(cmd, "ann.dim_chain" | "ann.spot_elev" | "ann.spot_coord");
        return of_model || !["ann.", "mod.", "edit."].iter().any(|p| cmd.starts_with(p));
    }
    if app.view3d {
        return app.plan.b.active() || crate::annot_text::armed_command() == Some(cmd);
    }
    // texts, leaders, detail lines, regions and spots are drawn on the section or saved plan itself
    // (a dimension chain only on a plan)
    let drawn_here = crate::annot_text::armed_command() == Some(cmd)
        && (cmd != "ann.dim_chain" || app.sview.plan_level.is_some())
        // Move and Copy by points of the section's own view
        || matches!(cmd, "mod.move" | "mod.copy") && app.typed_view().shift_hint().is_some();
    app.section.is_some() && !crate::view_cmds::section_beside_plan(app) && cmd != "arch.level" && !cmd.starts_with("ann.measure_") && !drawn_here
}

/// The view a covered tool draws in comes back: 3D when that is what the sheet hides, else the plan.
pub(crate) fn bring_forward(app: &mut EditorApp) {
    if app.view3d && !app.plan.b.active() {
        app.show_3d();
    } else {
        app.show_plan();
    }
}

/// Once per frame: a tool that starts behind a view brings the plan forward; a view opened over a
/// running tool stays, and Esc ends the tool there.
pub fn follow(app: &mut EditorApp, ctx: &egui::Context) {
    let cmd = app.active_command();
    let covered = cmd.is_some_and(|c| behind_a_view(app, c));
    if covered && cmd != app.quick.cmd_was {
        let from_3d = app.view3d;
        app.show_plan();
        if from_3d {
            let level = app.ed.level_name();
            app.ed.say(crate::status::Severity::Info, crate::tr("annot_text.in_plan", &[("level", &level)]));
        }
    } else if covered
        && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        && crate::ui_kit::canvas_owns_keys(ctx)
        && !ctx.wants_keyboard_input()
    {
        app.plan.b.clear_tools(&mut app.ed);
        crate::roof_edge_tools::reset();
        crate::interact::Interaction::refresh(&mut app.ed);
    }
    app.quick.cmd_was = app.active_command();
}

/// Apply the defaults now (palette arguments are applied on top).
pub fn restore_now(app: &mut EditorApp) {
    let k = tool_key(&app.ed);
    if k.is_some() && k != app.quick.tool_was {
        restore(&mut app.ed, &app.quick.ux);
    }
    app.quick.tool_was = k;
}

pub fn restore(ed: &mut Editor, ux: &UxState) {
    let Some(k) = tool_key(ed) else { return };
    let len = |f: &str| ux.get_f64(&k, f).filter(|v| v.is_finite() && *v >= 0.0);
    match k.as_str() {
        "wall" => {
            if let Some(i) = ux
                .get(&k, "type")
                .and_then(|n| ed.types.iter().position(|t| t.name == n))
            {
                ed.current_type = i;
            }
            if let Some(h) = len("height").filter(|h| *h > 0.0) {
                ed.height = h;
            }
        }
        "door" | "window" | "void" => {
            let ty = &mut ed.otool.ty;
            for (f, v) in [
                ("width", &mut ty.width),
                ("height", &mut ty.height),
                ("sill", &mut ty.sill),
            ] {
                if let Some(x) = len(f) {
                    *v = x;
                }
            }
        }
        _ => {
            let Some(t) = ed.model_tool_mut() else { return };
            fill(t, ux);
            if let Some(note) = t.no_size_note() {
                ed.status = Some(note);
            }
        }
    }
}

/// The remembered options of the tool `t` itself.
pub fn fill(t: &mut Active, ux: &UxState) {
    let k = format!("tool.{}", t.title());
    if let Some(i) = ux
        .get(&k, "type")
        .and_then(|n| t.types.iter().position(|x| x == n))
        .filter(|_| !t.type_picked)
    {
        t.opts.ty = i;
        // what is not remembered below comes from the type
        t.take_size();
    }
    let o = &mut t.opts;
    for (f, v) in ext_fields(o) {
        // an offset or an elevation may lie below its level
        let signed = matches!(f, "top_off" | "z" | "rot_deg" | "slope");
        if let Some(x) = ux.get_f64(&k, f).filter(|x| x.is_finite() && (signed || *x >= 0.0)) {
            *v = x;
        }
    }
    for (f, v) in flags(o) {
        if let Some(x) = ux.get(&k, f) {
            *v = x == "true";
        }
    }
    for (f, v, most) in choices(o) {
        if let Some(x) = ux.get_f64(&k, f).filter(|x| *x >= 0.0 && *x <= most as f64) {
            *v = x as u8;
        }
    }
    if let Some(dn) = ux.get_f64(&k, "dn").filter(|d| *d >= 1.0) {
        o.dn = dn as u32;
    }
    // a size the material does not come in would refuse every run
    if t.kind == Kind::Pipe {
        o.dn = ddc_model::nearest_dn(crate::tools::mep::material(o), o.dn).unwrap_or(o.dn);
    }
}

/// The command draws elements of the building: in the plan and in 3D, never in a section.
pub fn draws_elements(id: &str) -> bool {
    id != "arch.level" && ["arch.", "str.", "struct.", "mep.", "mass."].iter().any(|p| id.starts_with(p))
}

fn flags(o: &mut crate::tools::Opts) -> [(&'static str, &mut bool); 5] {
    [
        ("chain", &mut o.chain),
        ("duct_round", &mut o.duct_round),
        ("pitched", &mut o.pitched),
        ("auto_rail", &mut o.auto_rail),
        ("to_top", &mut o.to_top),
    ]
}

/// Choices by number with the highest one.
fn choices(o: &mut crate::tools::Opts) -> [(&'static str, &mut u8, u8); 4] {
    let mats = ddc_model::PipeMaterial::ALL.len() as u8 - 1;
    [
        ("just", &mut o.just, 2),
        ("stair_shape", &mut o.stair_shape, 2),
        ("web", &mut o.web, 9),
        ("pipe_mat", &mut o.pipe_mat, mats),
    ]
}

fn ext_fields(o: &mut crate::tools::Opts) -> [(&'static str, &mut f64); 14] {
    [
        ("top_off", &mut o.top_off),
        ("z", &mut o.z),
        ("height", &mut o.height),
        ("width", &mut o.width),
        ("depth", &mut o.depth),
        ("slope_deg", &mut o.slope_deg),
        ("overhang", &mut o.overhang),
        ("rot_deg", &mut o.rot_deg),
        ("slope", &mut o.slope),
        ("insulation", &mut o.insulation),
        ("gap", &mut o.gap),
        ("landing", &mut o.landing),
        ("max_run", &mut o.max_run),
        ("thick", &mut o.thick),
    ]
}

/// Remember the active tool's values (changes mark the state as needing a save).
pub fn remember(app: &mut EditorApp) {
    let ed = &mut app.ed;
    let Some(k) = tool_key(ed) else { return };
    let ux = &mut app.quick.ux;
    let mut ch = false;
    match k.as_str() {
        "wall" => {
            if let Some(t) = ed.types.get(ed.current_type) {
                ch |= ux.set(&k, "type", &t.name);
            }
            ch |= ux.set(&k, "height", ed.height);
        }
        "door" | "window" | "void" => {
            let t = ed.otool.ty;
            ch |= ux.set(&k, "width", t.width);
            ch |= ux.set(&k, "height", t.height);
            ch |= ux.set(&k, "sill", t.sill);
        }
        _ => {
            if let Some(t) = ed.model_tool_mut().filter(|t| !t.mep.lends()) {
                ch |= keep(t, ux);
            }
        }
    }
    if ch {
        app.quick.dirty = true;
    }
}

/// Remembers the options of the tool `t`; whether any of them changed.
fn keep(t: &mut Active, ux: &mut UxState) -> bool {
    let k = format!("tool.{}", t.title());
    let mut ch = false;
    if let Some(n) = t.types.get(t.opts.ty) {
        ch |= ux.set(&k, "type", n);
    }
    ch |= ux.set(&k, "dn", t.opts.dn);
    for (f, v) in ext_fields(&mut t.opts) {
        ch |= ux.set(&k, f, *v);
    }
    for (f, v) in flags(&mut t.opts) {
        ch |= ux.set(&k, f, *v);
    }
    for (f, v, _) in choices(&mut t.opts) {
        ch |= ux.set(&k, f, *v);
    }
    ch
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walls, grids and beams by a drawing line leave a section for the plan as every tool does.
    #[test]
    fn picking_lines_goes_to_the_plan() {
        for id in ["arch.wall_pick", "arch.grid_pick", "struct.beam_pick"] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            a.section = Some(1);
            assert!(a.run(id));
            track(&mut a);
            assert_eq!(a.section, None, "{id}");
            assert_eq!(a.active_command(), Some(id));
        }
    }

    /// Every annotation command pressed in 3D: the plan opens with the tool and says so, also when
    /// the same button is pressed again in 3D.
    #[test]
    fn annotation_pressed_in_3d_opens_the_plan() {
        let ctx = egui::Context::default();
        for id in [
            "ann.dim",
            "ann.dim_angular",
            "ann.dim_radial",
            "ann.dim_chain",
            "ann.tag",
            "ann.number",
            "ann.text",
            "ann.leader",
            "ann.detail_line",
            "ann.region",
            "ann.detail",
            "ann.spot_elev",
            "ann.spot_coord",
            "ann.cloud",
        ] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            a.view3d = true;
            follow(&mut a, &ctx);
            assert!(a.run(id), "{id}");
            follow(&mut a, &ctx);
            assert_eq!((a.view3d, a.active_command()), (false, Some(id)), "{id}");
            let level = a.ed.level_name();
            assert_eq!(a.ed.status, Some(crate::tr("annot_text.in_plan", &[("level", &level)])), "{id}");
            // a look at the model stays, the button brings the plan back
            a.view3d = true;
            follow(&mut a, &ctx);
            assert!(a.view3d, "{id}");
            assert!(a.run(id), "{id}");
            follow(&mut a, &ctx);
            assert_eq!((a.view3d, a.active_command()), (false, Some(id)), "{id}");
            a.plan.b.clear_tools(&mut a.ed);
        }
    }

    /// Leaves the running tool and starts `id` as frames of the app do.
    fn again(a: &mut EditorApp, id: &str) {
        a.ed.set_mode(Mode::Select);
        track(a);
        assert!(a.run(id));
        track(a);
    }

    #[test]
    fn a_pipe_comes_back_with_its_material_and_a_size_it_has() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.quick.ux = UxState::default();
        again(&mut a, "mep.pipe");
        let pvc = ddc_model::PipeMaterial::ALL.iter().position(|m| *m == ddc_model::PipeMaterial::Pvc).unwrap() as u8;
        let o = &mut a.ed.model_tool_mut().unwrap().opts;
        (o.pipe_mat, o.dn) = (pvc, 75);
        track(&mut a);
        again(&mut a, "mep.pipe");
        let o = &a.ed.model_tool().unwrap().opts;
        assert_eq!((o.pipe_mat, o.dn), (pvc, 75));
        // a state kept without the material: the nearest size, not one that refuses every run
        a.quick.ux.set("tool.pipe", "pipe_mat", 0);
        again(&mut a, "mep.pipe");
        let o = &a.ed.model_tool().unwrap().opts;
        assert!(crate::tools::mep::material(o).by_dn(o.dn).is_some(), "DN{}", o.dn);
    }

    #[test]
    fn the_button_of_the_running_tool_keeps_its_options() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.quick.ux = UxState::default();
        again(&mut a, "mep.duct");
        a.ed.model_tool_mut().unwrap().opts.width = 0.7;
        track(&mut a);
        assert!(a.run("mep.duct"));
        track(&mut a);
        assert_eq!(a.ed.model_tool().unwrap().opts.width, 0.7);
        assert_eq!(a.quick.ux.get_f64("tool.duct", "width"), Some(0.7));
    }

    /// A type of the project that the list of the tool lacks stays chosen, with its section.
    #[test]
    fn the_button_of_the_running_tool_keeps_a_type_of_the_project() {
        use crate::tools::Kind;
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.quick.ux = UxState::default();
        let shape = ddc_model::MemberShape::Rect { b: 0.25, h: 0.7 };
        let member = a.ed.model.add_member_type("Own section", &shape, "Concrete").unwrap();
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.33 };
        let slab = a.ed.model.add_slab_type("Own floor", &[layer]).unwrap();
        for (cmd, kind, id, name) in [
            ("str.beam", Kind::Beam, member, "Own section"),
            ("str.column", Kind::StructColumn, member, "Own section"),
            ("arch.floor", Kind::Floor, slab, "Own floor"),
        ] {
            // the tool remembers a type of its own list
            again(&mut a, cmd);
            a.ed.set_mode(Mode::Select);
            track(&mut a);
            crate::tools::arm_typed(&mut a.ed, kind, id, a.sh.cat.lang);
            track(&mut a);
            assert_eq!(a.ed.model_tool().unwrap().type_name(), name, "{cmd}: the picked type, not the remembered one");
            for _ in 0..2 {
                assert!(a.run(cmd));
                track(&mut a);
                let t = a.ed.model_tool().unwrap();
                assert_eq!(t.type_name(), name, "{cmd}");
                if id == member && kind != Kind::Floor {
                    assert_eq!(crate::tools::column::extent(&crate::tools::column::section(t)), (0.25, 0.7), "{cmd}");
                }
            }
        }
    }

    /// The button of a tool that runs behind a section brings the plan back, its points kept.
    #[test]
    fn the_button_of_a_tool_behind_a_section_brings_the_plan() {
        use crate::wall_tool::Event;
        for id in ["mep.duct", "str.beam", "str.wall"] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            crate::view_cmds::note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);
            again(&mut a, id);
            for x in [0.0, 5.0].into_iter().take(if id == "str.beam" { 1 } else { 2 }) {
                a.ed.handle(Event::Move(ddc_geom::v2(x, 0.0)));
                a.ed.handle(Event::Click(ddc_geom::v2(x, 0.0)));
            }
            let points = |a: &EditorApp| a.ed.model_tool().map_or(a.ed.wall_draft().points.len(), |t| t.pts.len());
            let n = points(&a);
            assert!(n > 0, "{id}");
            a.section = Some(1);
            track(&mut a);
            assert_eq!(a.section, Some(1), "a view opened over a tool stays");
            assert!(a.run(id));
            assert_eq!((a.section, points(&a)), (None, n), "{id}");
        }
    }

    /// Columns at the grids are placed where they are seen, also when the column tool runs already
    /// behind the section.
    #[test]
    fn columns_at_the_grids_bring_the_plan_forward() {
        for running in [false, true] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            crate::view_cmds::note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);
            for (n, p, q) in [("1", (0.0, -1.0), (0.0, 5.0)), ("2", (4.0, -1.0), (4.0, 5.0)), ("A", (-1.0, 0.0), (5.0, 0.0))] {
                a.ed.model.add_grid(&ddc_model::GridSpec::line(n, p, q)).unwrap();
            }
            a.ed.reload().unwrap();
            if running {
                again(&mut a, "str.column");
            }
            a.section = Some(1);
            track(&mut a);
            assert_eq!(a.section, Some(1));
            assert!(a.run("str.at_grids"));
            assert_eq!(a.section, None, "running {running}: the plan is on screen");
            let n: i64 = a.ed.model.sql().query_row("SELECT count(*) FROM col", [], |r| r.get(0)).unwrap();
            assert_eq!(n, 2, "running {running}");
        }
    }

    /// A tool that runs in 3D comes back there from under a sheet, with its points.
    #[test]
    fn the_button_of_a_3d_tool_behind_a_sheet_brings_3d_back() {
        use crate::wall_tool::Event;
        for id in ["e3d.duct", "mep.duct"] {
            let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
            crate::view_cmds::note_rects(egui::Rect::NOTHING, egui::Rect::NOTHING);
            a.view3d = true;
            again(&mut a, id);
            assert!(a.view3d, "{id}");
            let on = a.active_command();
            assert!(on.is_some(), "{id}");
            if id == "mep.duct" {
                a.ed.handle(Event::Move(ddc_geom::v2(1.0, 0.0)));
                a.ed.handle(Event::Click(ddc_geom::v2(1.0, 0.0)));
            }
            let points = |a: &EditorApp| a.ed.model_tool().map(|t| t.pts.len());
            let n = points(&a);
            let sheet = a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-101", "a")).unwrap();
            crate::sheet_view::open(sheet);
            assert!(!a.sees_3d(), "{id}: the sheet covers it");
            assert!(a.run(id));
            assert!(a.sees_3d(), "{id}: 3D is on screen");
            assert_eq!((a.active_command(), points(&a)), (on, n), "{id}: the tool goes on");
        }
    }

    /// Beside the plan a section shows the heights of what is drawn: it stays. Over the plan it goes.
    #[test]
    fn a_section_beside_the_plan_stays_when_a_tool_starts() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.section = Some(1);
        assert!(a.run("view.tile") && crate::view_cmds::tiled());
        for id in ["str.beam", "mep.pipe", "arch.wall"] {
            again(&mut a, id);
            assert_eq!(a.section, Some(1), "{id}");
        }
        assert!(a.run("view.tile") && !crate::view_cmds::tiled());
        again(&mut a, "mep.duct");
        assert_eq!(a.section, None, "it covers the plan");
        // the workspace splits the view area itself
        a.section = Some(1);
        crate::view_cmds::note_split(true);
        again(&mut a, "str.beam");
        assert_eq!(a.section, Some(1));
        crate::view_cmds::note_split(false);
        again(&mut a, "mep.duct");
        assert_eq!(a.section, None);
    }

    #[test]
    fn last_used_values_come_back_and_tool_goes_to_plan() {
        let mut a = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        a.run("arch.door");
        track(&mut a);
        assert_eq!(tool_key(&a.ed).as_deref(), Some("door"));
        a.ed.otool.ty.width = 1.25;
        track(&mut a);
        assert_eq!(a.quick.ux.get_f64("door", "width"), Some(1.25));
        a.ed.set_mode(Mode::Select);
        a.ed.opening_mode = false;
        track(&mut a);
        assert_eq!(a.quick.tool_was, None);
        // new session: the same defaults; a tool started in 3D stays there
        let ux = a.quick.ux.clone();
        let mut b = EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into());
        b.quick.ux = ux;
        b.view3d = true;
        b.run("arch.door");
        track(&mut b);
        assert!((b.ed.otool.ty.width - 1.25).abs() < 1e-9);
        assert!(b.view3d);
        // walls: height
        b.ed.set_mode(Mode::Select);
        b.ed.opening_mode = false;
        track(&mut b);
        b.quick.ux.set("wall", "height", 3.3);
        b.run("arch.wall");
        track(&mut b);
        assert!((b.ed.height - 3.3).abs() < 1e-9);
    }
}
