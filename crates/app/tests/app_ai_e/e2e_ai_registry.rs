// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The command registry end to end: a scripted model calls registered commands through the real
//! worker. An edit is a draft until Apply, Apply is one undo step, and every failure is coded.

use crate::{e2e_ai_common, e2e_common};

use ddc_ai::fake::Script;
use ddc_ai::registry::{self, ErrorCode, Kind};
use ddc_ai::ToolOutcome;
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::{json, Value as J};

/// A library component on the level of `walls()`: free-standing at (x, 1.0), or, when its family
/// is wall-hosted, on the first wall (y = 0 to the right) at `x` along it, facing the room.
fn put(ed: &mut Editor, family: &str, ty: &str, x: f64, z: f64) -> i64 {
    let m = &mut ed.model;
    let f = m.load_library_family(family).unwrap();
    let ct = m.comp_type_id(f, ty).unwrap().unwrap();
    let mut s = ddc_model::CompSpec::at(ed.level, ct, x, 1.0);
    s.at.2 = z;
    match m.add_component(&s) {
        Ok(id) => return id,
        Err(e) if e.to_string().contains("wall-hosted") => {}
        Err(e) => panic!("{family}: {e}"),
    }
    let wall: i64 = m
        .sql()
        .query_row("SELECT id FROM wall ORDER BY id", [], |r| r.get(0))
        .unwrap();
    s.host = ddc_model::CompHost::Wall(wall);
    s.at = (x, 0.1, z);
    m.add_component(&s).unwrap()
}

/// `walls()` with a WC and a washbasin, a distribution board and three sockets.
pub(crate) fn rooms_with_fixtures() -> (Editor, i64) {
    let mut ed = walls();
    put(&mut ed, "WC", "Floor 650", 2.0, 0.0);
    put(&mut ed, "Washbasin", "500", 3.5, 0.8);
    let panel = put(&mut ed, "Distribution Board", "400x600", 6.0, 1.2);
    for x in [7.0, 8.0, 9.0] {
        put(&mut ed, "Socket Outlet", "Single", x, 0.3);
    }
    (ed, panel)
}

/// A supply air system and an 8 m round duct of 0.4 m at 3 m on the level: the run.
pub(crate) fn duct(ed: &mut Editor) -> i64 {
    use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
    let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let sec = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
    let spec = ddc_model::RunSpec::new(sa, ed.level, sec, vec![(0.0, 0.0, 3.0), (8.0, 0.0, 3.0)]);
    let r = ed.model.add_mep_run(&spec).unwrap();
    ed.reload().unwrap();
    r
}

/// Circuit 1 of `panel`: the three sockets `rooms_with_fixtures` puts after it.
pub(crate) fn circuit(ed: &mut Editor, panel: i64) -> i64 {
    let devices = (1..=3)
        .map(|k| ddc_model::CircuitDevice { comp: panel + k, connector: "Power".into(), load: None })
        .collect();
    let mut s = ddc_model::CircuitSpec::new(panel, ddc_model::CircuitKind::Power, devices);
    s.name = "Sockets".into();
    let id = ed.model.add_circuit(&s).unwrap();
    ed.reload().unwrap();
    id
}

/// The model a scenario of `id` starts from; the second value is a scenario's own element id
/// (the panel, or the plain box mass).
fn fixture(id: &str) -> (Editor, i64) {
    match id {
        "route_mep" | "supply_fixtures" | "power_devices" => rooms_with_fixtures(),
        "mate_connectors" => {
            let (mut ed, _) = rooms_with_fixtures();
            let washer = put(&mut ed, "Washing Machine", "600", 5.0, 0.0);
            (ed, washer)
        }
        "insert_mep_fitting" => {
            let mut ed = walls();
            let r = duct(&mut ed);
            (ed, r)
        }
        "edit_circuit" => {
            let (mut ed, panel) = rooms_with_fixtures();
            circuit(&mut ed, panel);
            (ed, panel)
        }
        "edit_mass" | "mass_to_family" | "make_family" => {
            let (ed, plain, _) = masses();
            (ed, plain)
        }
        "scope_set_intent" => work(),
        "add_revision_cloud" => (revised(walls()), 0),
        "distribute_openings" => {
            let mut ed = walls();
            let wall: i64 = ed.model.sql().query_row("SELECT id FROM wall ORDER BY id", [], |r| r.get(0)).unwrap();
            let door = add_door(&mut ed, wall, 2.0);
            (ed, door)
        }
        "trim_lines" | "extend_line" | "align_line" => {
            let mut ed = walls();
            let level = ed.level;
            let (a, b) = match id {
                "align_line" => ((12.0, 1.0), (16.0, 1.0)),
                _ => ((0.0, 3.0), (8.0, 3.0)),
            };
            add_wall(&mut ed, level, a, b);
            (ed, 0)
        }
        _ => (walls(), 0),
    }
}

/// `ed` with a sheet that issued revisions A and B: the list a revision cloud names.
fn revised(mut ed: Editor) -> Editor {
    let m = &mut ed.model;
    let s = m.add_sheet(&ddc_model::SheetDef::new("A-101", "Plan")).unwrap();
    let rev = |mark: &str, d: &str| ddc_model::Revision { mark: mark.into(), description: d.into(), ..Default::default() };
    m.set_revisions(s, &[rev("A", "Issue"), rev("B", "Stair moved")]).unwrap();
    ed
}

fn code_of(text: &str) -> ErrorCode {
    assert!(text.starts_with("{\"untrusted\":\"data\""), "{text}");
    let out = ToolOutcome::error(text);
    registry::error_of(&out).expect("an error").code
}

#[test]
fn an_edit_is_a_draft_and_apply_is_one_undo_step() {
    let mut ed = walls();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool(
                "add_param",
                json!({"title": "Param", "name": "Rating", "ptype": "text", "cats": ["wall"]}),
            ),
            tool(
                "update_elements",
                json!({"title": "Set", "target": {"filter": "wall"}, "set": {"Rating": "A"}}),
            ),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 2, "{results:?}");
    for (text, is_error) in &results {
        assert!(!is_error, "{text}");
    }
    // the plan-item result has the shape the registry publishes
    let v: J = serde_json::from_str(&results[1].0).unwrap();
    assert!(v["item"].as_u64().is_some_and(|n| n >= 1), "{v}");
    assert!(v["changes"]["changed"].as_u64().is_some(), "{v}");
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
}

/// Edit commands whose Apply is proved in another suite, with the test that proves it.
const APPLY_ELSEWHERE: &[(&str, &str)] = &[
    ("run_generator", "e2e_ai_create: generate"),
    ("edit_boundary_links", "ai::session universal_edit_tests: needs a floor with an outline sketch"),
    ("tag_elements", "ai::session universal_edit_tests: tags and marks on a room with a door"),
    ("add_room_separator", "e2e_ai_cover_tools"),
    ("verify_values", "e2e_ai_cover_tools"),
    ("add_railing", "e2e_ai_cover_tools"),
    ("add_ramp", "e2e_ai_cover_tools"),
    ("edit_phases", "e2e_ai_cover_tools"),
    ("apply_fix", "e2e_ai_flow: Cap::Check"),
    ("define_rule", "e2e_ai_checks"),
    ("ops_propose", "e2e_ai_mcp"),
    ("define_family", "e2e_ai_geometry: a_rural_toilet_is_defined_placed_and_applied"),
    ("create_geometry", "e2e_ai_geometry: a_rural_toilet_is_defined_placed_and_applied"),
    ("run_script", "e2e_ai_script: a_script_is_a_draft_and_its_rerun_touches_only_its_own"),
    ("rerun_recipe", "e2e_ai_script: a_script_is_a_draft_and_its_rerun_touches_only_its_own"),
    ("generate_project", "e2e_ai_project: a_nine_storey_section_is_drafted_applied"),
    ("revise_project", "e2e_ai_project: a_revision_rebuilds_the_same_item_and_applies_once"),
    ("generate_block", "e2e_ai_block: a_twelve_plot_block_is_drafted_and_applied_in_one_step"),
    ("plan_station", "e2e_ai_station: a_deep_station_is_planned_on_new_levels_and_applied"),
    ("layout_services", "e2e_ai_services: services_of_a_house_come_from_one_call"),
    ("design_plant", "e2e_ai_plant: a_boiler_house_is_applied_in_one_step_with_every_port_joined"),
    ("underlay_trace", "e2e_ai_attach: walls_are_traced_from_a_dxf_underlay_and_applied"),
    ("underlay_detail", "e2e_ai_attach: a_drawing_becomes_detail_lines_and_applies"),
    ("plan_from_image", "e2e_ai_scenarios: house_from_plan_image"),
    ("create_drawing_set", "e2e_ai_drawing_set: drawing_set_is_previewed_applied_and_regenerated_in_place"),
    ("place_viewport", "e2e_ai_sheet_tools: a_view_is_centred_and_rescaled_inside_the_drawing_area_on_apply"),
    ("dimension_view", "e2e_ai_sheet_tools: height_and_width_chains_of_an_elevation_print_on_its_sheet"),
    ("edit_sheets", "e2e_ai_sheet_edit: twelve requests on the sheets"),
    ("write_documents", "e2e_ai_sheet_edit: documents_are_written_from_the_model"),
    ("deliver_project", "e2e_ai_deliver: one_call_drafts_the_building_and_its_sheets_then_writes_the_files"),
    ("set_rule", "e2e_ai_rules: rules_are_set_locked_explained_and_applied_in_one_step"),
    ("lock", "e2e_ai_rules: rules_are_set_locked_explained_and_applied_in_one_step"),
    ("unlock", "e2e_ai_rules: rules_are_set_locked_explained_and_applied_in_one_step"),
    ("regenerate", "e2e_ai_rules: a_change_a_storey_lock_forbids_is_reported_not_applied"),
    ("connect_members", "e2e_ai_steel: every_gazebo_node_is_placed_in_one_request"),
    ("flip_openings", "e2e_ai_levels: flips"),
    ("delete_level", "e2e_ai_levels: delete_level"),
    ("place_rooms", "e2e_ai_levels: place_rooms"),
    ("author_scene", "e2e_ai_scene: a_two_storey_house_is_one_call_and_one_undo_step"),
    ("create_room", "e2e_ai_room: a_rectangular_room_is_one_undo_step"),
    ("place_footings", "e2e_ai_levels: place_footings"),
    ("room_loads", "e2e_ai_levels: room_loads"),
    ("set_loads", "e2e_ai_levels: one_call_loads_many_elements_and_lists_them"),
    ("replace_text", "e2e_ai_find_replace: replace_all_matches_the_find_and_replace_dialog"),
    ("place_foundation", "e2e_ai_build: strip_footings_match_the_strip_command_and_are_not_doubled"),
    ("size_members", "e2e_ai_frames: a_steel_hall_is_sized_braced_founded_and_joined"),
    ("brace_frame", "e2e_ai_frames: a_steel_hall_is_sized_braced_founded_and_joined"),
    ("size_foundations", "e2e_ai_frames: a_sloped_site_gets_pads_that_follow_the_ground"),
    ("connect_frame", "e2e_ai_frames: a_timber_house_is_braced_and_joined"),
    ("reinforce_members", "e2e_ai_frames: a_concrete_frame_gets_walls_foundations_and_bars"),
    ("add_dims", "e2e_ai_draft: linear_dims_chain_reads_back_and_matches_the_dimension_tool"),
    ("add_annotation", "e2e_ai_draft: annotations_read_back_and_match_the_model_call"),
    ("match_properties", "e2e_ai_draft: match_properties_copies_from_the_sample_like_the_ribbon"),
    ("paste_elements", "e2e_ai_draft: paste_elements_puts_a_floor_on_other_levels_in_one_undo_step"),
    ("create_terrain", "e2e_ai_levels: create_terrain"),
    ("edit_terrain", "e2e_ai_edit_terrain: adding_points_matches_the_points_tool"),
    ("edit_zones", "e2e_ai_zones_keynotes: a_zone_is_made_typed_changed_and_deleted_each_in_one_step"),
    ("edit_keynotes", "e2e_ai_zones_keynotes: keynotes_are_defined_assigned_tagged_and_an_unknown_code_names_the_table"),
    ("create_views", "e2e_ai_views_sheets: elevations_match_the_compass_command"),
    ("clean_outline", "e2e_ai_modify: cover_clean_outline_matches_the_context_menu_cleanup"),
    ("join_geometry", "e2e_ai_modify: cover_join_geometry_matches_the_model_join_unjoin_and_cut"),
    ("rename_view", "e2e_ai_modify: cover_rename_view_matches_the_browser_rename"),
    ("convert_meshes", "e2e_ai_modify: cover_convert_meshes_matches_the_conversion_window"),
    ("repeat_storey", "e2e_ai_modify: repeat_storey_matches_paste_to_levels_and_builds_n_storeys"),
    // an undo or redo takes back or brings back an existing step; it needs a step applied first
    ("undo_step", "e2e_ai_mcp: an_agent_undo_and_redo_wait_for_the_persons_apply_and_name_the_persons_steps"),
    ("redo_step", "e2e_ai_mcp: an_agent_undo_and_redo_wait_for_the_persons_apply_and_name_the_persons_steps"),
];
/// Edit commands that do not write the model in an undo step: they save a card, an option copy
/// or a requirement set the person confirms on its own.
const NOT_AN_UNDO_STEP: &[&str] = &[
    "generate_options",
    "discard_option",
    "create_issue",
    "review_clashes",
    "ids_to_issues",
    "load_requirements",
    "merge_copy",
    "source_reimport",
];

/// One scenario per edit command proved here: its tool calls on the fixture of `walls()`.
fn scenario(id: &str, ed: &Editor, panel: i64) -> Vec<Script> {
    let wall: i64 = ed
        .model
        .sql()
        .query_row("SELECT id FROM wall ORDER BY id", [], |r| r.get(0))
        .unwrap();
    let wtype: i64 = ed
        .model
        .sql()
        .query_row("SELECT wtype FROM wall ORDER BY id", [], |r| r.get(0))
        .unwrap();
    if id == "purge_unused" {
        let unused = ed.model.purge_candidates().unwrap();
        let i = unused.iter().find(|i| i.table != "comp_family").expect("the fixture has an unused type");
        return vec![tool(id, json!({"title": id, "items": [format!("{}:{}", i.table, i.id)]}))];
    }
    let new_type = || {
        tool(
            "create_type",
            json!({"title": "Type", "cat": "wall", "name": "W300",
                "fields": {"layers": [{"material": "Concrete", "thickness": 0.3}]}}),
        )
    };
    let param = || {
        tool(
            "add_param",
            json!({"title": "Param", "name": "Rating", "ptype": "text", "cats": ["wall"]}),
        )
    };
    match id {
        "stamp_template" => vec![tool(
            "stamp_template",
            json!({"title": "Stamp", "name": "Office",
                "template": ddc_app::sheet_view::stamp_starter("Office").to_json()}),
        )],
        "create_elements" => vec![tool(
            "create_elements",
            json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 8], "b": [5, 8]}]}),
        )],
        "update_elements" => vec![
            param(),
            tool(
                "update_elements",
                json!({"title": "Set", "target": {"filter": "wall"}, "set": {"Rating": "A"}}),
            ),
        ],
        "delete_elements" => vec![tool(
            "delete_elements",
            json!({"title": "Delete", "target": {"refs": [format!("wall:{wall}")]}}),
        )],
        "create_type" => vec![new_type()],
        "add_param" => vec![param()],
        "replace_type" => vec![
            new_type(),
            tool(
                "replace_type",
                json!({"title": "Retype", "target": {"refs": [format!("wall:{wall}")]},
                    "to": "wall_type:n1"}),
            ),
        ],
        "create_grids" => vec![tool(
            "create_grids",
            json!({"title": "Grid", "x": {"count": 3, "spacing": 6.0},
                "y": {"count": 2, "spacing": 5.0}}),
        )],
        "edit_wall_type" => vec![tool(
            "edit_wall_type",
            json!({"title": "Thicker", "type": format!("wall_type:{wtype}"),
                "action": "resize", "layer": 1, "thickness": 0.25}),
        )],
        "load_family" => vec![tool(
            "load_family",
            json!({"title": "Family", "def": ddc_model::library_sources()[0]}),
        )],
        "copy_types_from" => {
            let mut src = Editor::new_in_memory().unwrap();
            src.model.add_wall_type("Imported W", &concrete(0.35)).unwrap();
            let path = e2e_common::home_file("types_src.ddc");
            src.model.snapshot_to(&path).unwrap();
            vec![tool(
                "copy_types_from",
                json!({"title": "Copy", "path": path.to_string_lossy(), "names": ["Imported W"]}),
            )]
        }
        "place_fixtures" => vec![tool(
            "place_fixtures",
            // a free placement: wall-hosted families need a host the tool does not take
            json!({"title": "Sink", "items": [{"family": "Sink", "type": "600x450", "at": [3, 3]}]}),
        )],
        "route_mep" => vec![tool(
            "route_mep",
            json!({"title": "Cold", "kind": "cold", "from": {"riser": [8.0, 4.0]}}),
        )],
        "supply_fixtures" => vec![tool(
            "supply_fixtures",
            json!({"title": "Water", "riser": [8.0, 4.0]}),
        )],
        "insert_mep_fitting" => vec![tool(
            id,
            json!({"title": "Reducer", "run": format!("mep:{panel}"), "kind": "transition", "at": 5.0, "width": 0.25}),
        )],
        "edit_circuit" => vec![tool(
            id,
            json!({"title": "Three phase", "panel": format!("comp:{panel}"), "number": 1, "poles": 3,
                   "load_type": "workshop", "breaker_a": 20.0, "loads": [{"device": 0, "load_w": 450.0}]}),
        )],
        "power_devices" => vec![tool(
            "power_devices",
            json!({"title": "Power", "panel": format!("comp:{panel}")}),
        )],
        // the washbasin is wall-hosted and stays; the free-standing washer moves to its cold connector
        "mate_connectors" => vec![tool(
            "mate_connectors",
            json!({"title": "Join", "a": {"elem": format!("comp:{}", panel - 5), "connector": "Cold"},
                   "b": {"elem": format!("comp:{panel}"), "connector": "Cold"}}),
        )],
        "measure_save" => vec![tool(
            id,
            json!({"title": "Gap", "kind": "distance", "view": format!("level:{}", ed.level),
                   "anchors": [format!("wall:{wall}@face0"), [5.0, 6.0, 0.0]]}),
        )],
        // `panel` is the plain box mass of `masses()`
        "edit_mass" => vec![tool(
            id,
            json!({"title": "Taller", "mass": format!("mass:{panel}"), "action": "push_pull",
                   "faces": ["top"], "distance": 3.0}),
        )],
        "mass_to_family" => {
            let other: i64 = ed
                .model
                .sql()
                .query_row("SELECT id FROM mass WHERE id<>?1 ORDER BY id LIMIT 1", [panel], |r| r.get(0))
                .unwrap();
            vec![tool(
                id,
                json!({"title": "Family", "mass": format!("mass:{other}"), "name": "Block"}),
            )]
        }
        "make_family" => vec![tool(
            id,
            json!({"title": "Block", "target": {"refs": [format!("mass:{panel}")]}, "name": "Block"}),
        )],
        "scope_set_intent" => vec![tool(
            id,
            json!({"title": "Work", "on": [format!("wall:{}", wall + 1)], "intent": panel, "state": "wanted"}),
        )],
        "scope_set_fact" => vec![tool(
            id,
            json!({"title": "Fact", "on": format!("wall:{wall}"), "name": "tile thickness", "value": "8",
                   "unit": "mm", "source": "assumed"}),
        )],
        "set_material" => vec![tool(
            id,
            json!({"title": "Steel", "name": "steel S355", "look": "steel", "color": "#7a8088"}),
        )],
        "elem_set" => vec![tool(
            id,
            json!({"title": "Taller", "ref": format!("wall:{wall}"), "name": "height", "value": "3.5"}),
        )],
        "elem_set_type" => vec![tool(
            id,
            json!({"title": "Own type", "ref": format!("wall:{wall}"), "new_type_name": "Wall own"}),
        )],
        "distribute_openings" => {
            vec![tool(id, json!({"title": "Spread", "opening": format!("door:{panel}"), "count": 3}))]
        }
        "edit_type" => vec![tool(
            id,
            json!({"title": "Thicker type", "ref": format!("wall:{wall}"),
                "layers": [{"material": "concrete", "thickness_mm": 250.0, "function": "structure"}]}),
        )],
        _ => modify_scenario(id, wall, ed.level),
    }
}

/// Scenarios of the modify and level commands on the same fixture.
fn modify_scenario(id: &str, wall: i64, level: i64) -> Vec<Script> {
    let w = json!({"refs": [format!("wall:{wall}")]});
    let args = match id {
        "move_elements" => json!({"by": [0.0, 1.0]}),
        "copy_elements" => json!({"offsets": [[0.0, 3.0]]}),
        "rotate_elements" => json!({"center": [0.0, 0.0], "angle": 90.0}),
        "mirror_elements" => json!({"a": [0.0, -2.0], "b": [10.0, -2.0], "copy": true}),
        "scale_elements" => json!({"center": [0.0, 0.0], "factor": 0.5}),
        "array_elements" => json!({"mode": "linear", "count": 3, "step": [0.0, 2.0]}),
        "offset_wall" => json!({"distance": 1.0, "side": "left"}),
        "split_wall" => json!({"at": [4.0, 0.0]}),
        "trim_lines" => {
            let (a, b) = (format!("wall:{}", wall + 2), format!("wall:{}", wall + 1));
            return vec![tool(id, json!({"title": id, "a": a, "a_at": [1.0, 3.0], "b": b, "b_at": [10.0, 1.0]}))];
        }
        "extend_line" => {
            let (a, b) = (format!("wall:{}", wall + 2), format!("wall:{}", wall + 1));
            return vec![tool(id, json!({"title": id, "line": a, "line_at": [1.0, 3.0], "to": b}))];
        }
        "align_line" => {
            let (a, b) = (format!("wall:{}", wall + 2), format!("wall:{wall}"));
            return vec![tool(id, json!({"title": id, "line": a, "line_at": [13.0, 1.0], "to": b}))];
        }
        "annotate_plans" => {
            return vec![tool(id, json!({"title": id, "levels": [format!("level:{level}")]}))];
        }
        "add_revision_cloud" => {
            let ring = json!([[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]]);
            return vec![tool(id, json!({"title": id, "revision": "B", "ring": ring, "level": format!("level:{level}")}))];
        }
        "pin_elements" => json!({"pinned": true}),
        "demolish_elements" => json!({}),
        "join_elements" => {
            let both = [format!("wall:{wall}"), format!("wall:{}", wall + 1)];
            json!({"target": {"refs": both}, "action": "join"})
        }
        "set_view_props" => {
            let a = json!({"title": id, "view": format!("level:{level}"), "scale": 50.0, "detail": "fine", "cut": 1.5});
            return vec![tool(id, a)];
        }
        "create_section" => {
            return vec![tool(id, json!({"title": id, "a": [0.0, -3.0], "b": [10.0, -3.0], "flip": true}))];
        }
        "create_level" => json!({"name": "Level 2", "elevation": 3.0}),
        "edit_level" => json!({"level": format!("level:{level}"), "elevation": 0.5}),
        "set_georef" => json!({"eastings": 500000.0, "northings": 5600000.0, "rotation": 15.0,
            "scale": 0.9996, "crs": "EPSG:25832"}),
        "set_project_units" => json!({"length_unit": "ft"}),
        "set_display_units" => json!({"units": "imperial"}),
        "set_view_visibility" => json!({"view": format!("level:{level}"), "category": "wall", "visible": false}),
        "set_view_hidden" => json!({"view": format!("level:{level}"), "target": w}),
        "set_view_crop" => json!({"view": format!("level:{level}"), "crop": [0.0, 0.0, 5.0, 5.0]}),
        "save_view3d" => json!({"name": "Corner", "target": [5.0, 3.0, 1.5], "distance": 14.0}),
        "edit_groups" => json!({"action": "create", "name": "Flat A"}),
        "set_value_source" => json!({"ref": format!("level:{level}"), "name": "elevation",
            "url": "https://example.com/survey.pdf", "page": 3, "quote": "FFL 0.00", "confidence": 0.9}),
        _ => return vec![],
    };
    let mut a = json!({"title": id, "target": w});
    if id.ends_with("_level") || id.starts_with("set_view_") || id == "save_view3d" || id == "set_value_source" || id == "set_georef" || id == "set_project_units" || id == "set_display_units" {
        a = json!({"title": id});
    }
    for (k, v) in args.as_object().unwrap() {
        a[k] = v.clone();
    }
    vec![tool(id, a)]
}

/// Every edit command of the registry: its draft leaves the model alone and its Apply is one
/// undo step, undone exactly; or it is listed with where that is proved, or why it is not one.
#[test]
fn every_edit_command_applies_as_one_undo_step() {
    let edits: Vec<&str> = registry::commands()
        .iter()
        .filter(|c| c.kind == Kind::Edit)
        .map(|c| c.id())
        .collect();
    let mut proved = Vec::new();
    for id in &edits {
        if APPLY_ELSEWHERE.iter().any(|e| e.0 == *id)
            || NOT_AN_UNDO_STEP.contains(id)
        {
            continue;
        }
        let (mut ed, panel) = fixture(id);
        let tools = scenario(id, &ed, panel);
        assert!(!tools.is_empty(), "{id}: a new edit command needs a scenario here");
        let before = live_hash(&ed.model);
        let (mut s, provider) = run(&mut ed, tools);
        let results = tool_results(&provider);
        assert!(results.iter().all(|r| !r.1), "{id}: {results:?}");
        assert_eq!(live_hash(&ed.model), before, "{id}: a draft never touches the model");
        apply_and_check(&mut s, &mut ed);
        proved.push(*id);
    }
    assert_eq!(
        proved.len() + APPLY_ELSEWHERE.len() + NOT_AN_UNDO_STEP.len(),
        edits.len(),
        "{proved:?}"
    );
    assert!(proved.len() >= 10, "{proved:?}");
    for (id, _) in APPLY_ELSEWHERE {
        assert!(edits.contains(id), "{id} is no longer an edit command");
    }
}

/// The assistant's family of one body holds nothing nested: the person can edit it in place and
/// take it apart, one undo step each.
#[test]
fn a_family_made_by_the_assistant_is_edited_and_exploded() {
    let (mut ed, mass) = fixture("make_family");
    let tools = scenario("make_family", &ed, mass);
    let (mut s, _provider) = run(&mut ed, tools);
    if !plan_of(&s).unreviewed.is_empty() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(&mut ed, WAIT));
    }
    s.apply(&mut ed).unwrap();
    let m = &mut ed.model;
    let inst: i64 = m
        .sql()
        .query_row(
            "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family WHERE f.name='Block'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let e = m.family_edit_begin(inst).unwrap();
    assert!(!e.members.is_empty() && e.members.iter().all(|x| x.0 == "mesh"), "{:?}", e.members);
    m.move_mesh(e.members[0].1, (1.0, 0.0, 0.0)).unwrap();
    let top = m.op_top().unwrap();
    m.family_edit_finish(&e, &[]).unwrap();
    assert_eq!(m.op_top().unwrap(), top + 1);
    let parts = m.family_explode(inst).unwrap();
    assert_eq!((parts.len(), m.op_top().unwrap()), (e.members.len(), top + 2));
    m.undo().unwrap();
    assert!(m.component(inst).is_ok());
}

/// Idle right after an Apply means the worker took it: its copy already holds the Apply's
/// value records, with no other work in between to hide a race.
#[test]
fn idle_after_apply_means_the_copy_holds_the_value_records() {
    let (mut ed, panel) = fixture("update_elements");
    let tools = scenario("update_elements", &ed, panel);
    let (mut s, _provider) = run(&mut ed, tools);
    if !plan_of(&s).unreviewed.is_empty() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        assert!(s.wait_idle(&mut ed, WAIT));
    }
    assert!(s.can_apply(), "{:?}", plan_of(&s).issues);
    s.apply(&mut ed).unwrap();
    assert!(!ed.model.value_srcs().unwrap().is_empty(), "the Apply records its values");
    assert!(s.wait_idle(&mut ed, WAIT), "{}", s.idle_report());
    assert_copy_is_live(&s, &ed);
}

#[test]
fn a_valid_edit_that_changes_nothing_is_an_error_not_an_empty_item() {
    let mut ed = walls();
    let before = live_hash(&ed.model);
    let (s, provider) = run(
        &mut ed,
        vec![
            tool(
                "add_param",
                json!({"title": "Param", "name": "Load", "ptype": "number", "cats": ["wall"]}),
            ),
            // no wall has a load yet, so "ten percent more" leaves every wall out
            tool(
                "update_elements",
                json!({"title": "More", "target": {"filter": "wall"}, "set": {"Load": "+10%"}}),
            ),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(!results[0].1, "{results:?}");
    assert!(results[1].1, "{results:?}");
    assert_eq!(code_of(&results[1].0), ErrorCode::NoEffect, "{}", results[1].0);
    let e = registry::error_of(&ToolOutcome::error(results[1].0.clone())).unwrap();
    assert_eq!(e.refs.len(), 2, "each left-out wall is named: {e:?}");
    assert!(e.refs.iter().all(|r| r.starts_with("wall:")), "{e:?}");
    let items = s.plan().map_or(0, |p| p.items.len());
    assert_eq!(items, 1, "only the parameter became an item; no empty item stays");
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn a_filter_that_matches_nothing_is_not_found() {
    let mut ed = walls();
    let before = live_hash(&ed.model);
    let (s, provider) = run(
        &mut ed,
        vec![tool(
            "delete_elements",
            json!({"title": "Nothing", "target": {"filter": "door"}}),
        )],
    );
    let results = tool_results(&provider);
    assert!(results[0].1, "{results:?}");
    assert_eq!(code_of(&results[0].0), ErrorCode::NotFound, "{}", results[0].0);
    assert!(s.plan().is_none_or(|p| p.items.is_empty()), "no empty item stays");
    assert_eq!(live_hash(&ed.model), before);
}

#[test]
fn every_failure_reaching_the_model_is_coded() {
    let mut ed = walls();
    let (s, provider) = run(
        &mut ed,
        vec![
            tool("execute_sql", json!({"sql": "DROP TABLE wall"})),
            tool("delete_elements", json!({"title": 5})),
            tool("get_element", json!({"ref": "wall:999999"})),
        ],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 3, "{results:?}");
    assert_eq!(code_of(&results[0].0), ErrorCode::UnknownCommand);
    assert_eq!(code_of(&results[1].0), ErrorCode::InvalidArgs);
    let bad = registry::error_of(&ToolOutcome::error(results[1].0.clone())).unwrap();
    assert!(bad.path.as_deref().is_some_and(|p| p.starts_with("args")), "{bad:?}");
    assert!(results[2].1, "{results:?}");
    assert_eq!(code_of(&results[2].0), ErrorCode::NotFound, "{}", results[2].0);
    assert!(s.plan().is_none());
}

#[test]
fn air_route_sizes_by_friction_and_reports_the_critical_path() {
    let mut ed = walls();
    let ahu = put(&mut ed, "Air Handling Unit", "2000x1000", 2.0, 0.0);
    let d: Vec<i64> = [5.0, 8.0]
        .iter()
        .map(|x| put(&mut ed, "Supply Diffuser", "300x300", *x, 2.4))
        .collect();
    for c in &d {
        ed.model.mep_set_port_flow(*c, "Air", Some(400.0)).unwrap();
    }
    let to: Vec<String> = d.iter().map(|c| format!("comp:{c}/Air")).collect();
    let (mut s, provider) = run(
        &mut ed,
        vec![
            tool(
                "route_mep",
                json!({"title": "SA", "kind": "supply_air", "from": {"port": format!("comp:{ahu}/Supply")},
                       "to": to, "friction_pa_m": 1.0, "insulation_mm": 25, "plenum": [2.5, 3.0]}),
            ),
            tool(
                "route_mep",
                json!({"title": "Bad", "kind": "supply_air", "from": {"port": format!("comp:{ahu}/Supply")},
                       "to": to, "plenum": [3.0, 2.7]}),
            ),
        ],
    );
    let results = tool_results(&provider);
    assert!(!results[0].1, "{}", results[0].0);
    assert!(results[0].0.contains("critical_pa"), "{}", results[0].0);
    assert!(results[1].1, "{}", results[1].0);
    apply_and_check(&mut s, &mut ed);
    let runs: Vec<_> = ed
        .model
        .mep_runs(None)
        .unwrap()
        .into_iter()
        .map(|id| ed.model.mep_run(id).unwrap())
        .collect();
    // 800 m3/h at 1 Pa/m: D315 main; every duct carries the 25 mm insulation
    assert!(runs.iter().any(|r| matches!(r.section.shape,
        ddc_model::MepShape::Round { d } if (d - 0.315).abs() < 1e-9)), "{runs:?}");
    assert!(runs.iter().all(|r| (r.section.insulation - 0.025).abs() < 1e-12));
}

/// Runs of the model after the draft of `calls`; the answers say which call was refused.
fn routed(ed: &mut Editor, calls: Vec<ddc_ai::fake::Script>) -> (Vec<(String, bool)>, Vec<ddc_model::RunSpec>) {
    let (mut s, provider) = run(ed, calls);
    let results = tool_results(&provider);
    if s.plan().is_some_and(|p| !p.items.is_empty()) {
        apply_and_check(&mut s, ed);
    }
    let m = &ed.model;
    let runs = m.mep_runs(None).unwrap().into_iter().map(|id| m.mep_run(id).unwrap()).collect();
    (results, runs)
}

#[test]
fn a_pipe_size_that_cannot_be_kept_is_refused_with_the_sizes() {
    let call = |mm: f64| {
        tool("route_mep", json!({"title": "Cold", "kind": "cold", "from": {"riser": [8.0, 4.0]}, "size_mm": mm}))
    };
    for mm in [6.0, 17.0] {
        let (mut ed, _) = rooms_with_fixtures();
        let (res, runs) = routed(&mut ed, vec![call(mm)]);
        assert!(res[0].1 && res[0].0.contains("sizes are"), "{mm}: {}", res[0].0);
        assert!(runs.is_empty(), "{mm}: {runs:?}");
    }
    // far beyond any pipe the schema itself refuses (millimetres, at most 5000): no run is drawn
    for mm in [5001.0, 9999.0] {
        let (mut ed, _) = rooms_with_fixtures();
        let (res, runs) = routed(&mut ed, vec![call(mm)]);
        assert!(res[0].1 && res[0].0.contains("at most 5000") && res[0].0.contains("invalid_args"), "{mm}: {}", res[0].0);
        assert!(runs.is_empty(), "{mm}: {runs:?}");
    }
    let (mut ed, _) = rooms_with_fixtures();
    let (res, runs) = routed(&mut ed, vec![call(25.0)]);
    assert!(!res[0].1, "{}", res[0].0);
    assert!(!runs.is_empty() && runs.iter().all(|r| r.dn == Some(25)), "{runs:?}");
}

#[test]
fn a_route_without_targets_does_not_end_on_its_own_source() {
    let mut ed = walls();
    let f = ed.model.load_library_family("Chiller").unwrap();
    let ty = ed.model.comp_types(f).unwrap()[0].0;
    let ch = ed.model.add_component(&ddc_model::CompSpec::at(ed.level, ty, 5.0, 3.0)).unwrap();
    let args = json!({"title": "CHW", "kind": "chilled_water", "from": {"port": format!("comp:{ch}/CHWS")}});
    let (res, runs) = routed(&mut ed, vec![tool("route_mep", args)]);
    assert!(res[0].1, "{}", res[0].0);
    assert!(runs.is_empty(), "{runs:?}");
}

/// Every answer that draws a network reached all its targets; a refused one draws nothing.
#[test]
fn a_network_with_an_unreached_target_is_not_drawn() {
    let mut ed = walls();
    let ahu = put(&mut ed, "Air Handling Unit", "3000x1400", 4.0, 0.0);
    let f = ed.model.load_library_family("Exhaust Grille").unwrap();
    let ct = ed.model.comp_type_id(f, "400x400").unwrap().unwrap();
    let mut s = ddc_model::CompSpec::at(ed.level, ct, 4.0, -5.0);
    s.at.2 = 2.6;
    let g = ed.model.add_component(&s).unwrap();
    let to = json!([format!("comp:{g}/Air")]);
    let first = json!({"title": "A", "kind": "return_air", "system": "A", "from": {"port": format!("comp:{ahu}/Return")}, "to": to});
    let second = json!({"title": "B", "kind": "exhaust_air", "system": "B", "from": {"riser": [4.0, -3.0]}, "to": to});
    let (res, runs) = routed(&mut ed, vec![tool("route_mep", first), tool("route_mep", second)]);
    assert!(!res[0].1, "{}", res[0].0);
    assert!(res[1].1 && res[1].0.contains(&format!("comp:{g}/Air")), "{}", res[1].0);
    let systems: std::collections::BTreeSet<i64> = runs.iter().map(|r| r.system).collect();
    assert_eq!(systems.len(), 1, "nothing of the refused network stays: {runs:?}");
}
