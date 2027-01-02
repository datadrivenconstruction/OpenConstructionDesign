// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every kind of operation is judged for groups: it reaches all instances alike and stands in
//! [`ALIKE`], or its changes to members are compared.

use std::collections::BTreeMap;
use std::path::Path;

use super::{ALIKE, EVERY_ONE};

/// Write elements a group may hold: one member changed alone is refused.
const COMPARED: &str = "
wall_unite
ai_option_apply array_path beam_add beam_delete beam_edit ceiling_add ceiling_delete ceiling_edit
clash_bulk_fix click_edit col_add col_delete col_edit comp_add comp_delete comp_edit comp_family_swap
comp_nest_swap comp_type_assign curtain_add curtain_delete curtain_edit curtain_panel del3d distribute_between
elec_circuit_add elec_circuit_delete elec_circuit_update elem_delete elem_scale elem_type_set elem_type_split
family_capture family_edit_begin family_edit_in_place family_edit_in_place_new_type family_explode
family_part_edit family_part_new_type family_part_param family_promote find_replace footing_iso_add
footing_iso_edit footing_raft_add footing_raft_edit footing_strip_add footing_strip_edit freeform_add
freeform_delete freeform_edit freeform_to_mesh group_delete group_ungroup host_opening_add host_opening_delete
host_opening_edit host_openings joint_add joint_delete joint_drive joint_edit line_divide line_extend
line_offset line_split line_trim mass_add mass_bool mass_bool_release mass_combine mass_curtain_by_face
mass_delete mass_edit mass_floors mass_host mass_join mass_rehost mass_roof_by_face mass_slab_by_face
mass_unjoin mass_void mass_wall_by_face member_brace_add member_brace_edit member_gridshell_add
member_gridshell_form member_gridshell_node member_system_add member_system_edit member_truss_add
member_truss_edit mep_build mep_build_runs mep_cap mep_connect mep_disconnect mep_draw mep_place mep_repair
mep_route mep_run_add mep_run_delete mep_run_edit mep_transition mesh_add mesh_clean mesh_cut
mesh_faces_delete mesh_material mesh_merge mesh_move mesh_split mesh_transform opening_type_set
panel_system_add panel_system_delete panel_system_edit props_multi railing_add railing_delete railing_edit
railing_host railing_path rebar_add rebar_cover rebar_delete rebar_edit ramp_add ramp_delete ramp_edit recipe_script roof_add roof_delete roof_edges
roof_edit roof_ext roof_join roof_skylight room_add room_delete room_sep_add room_sep_delete room_sep_update
room_shape room_update sched_cells shaft_add shaft_delete shaft_edit shell_add shell_delete shell_edit
slab_add slab_boundary slab_delete slab_edges slab_offset slab_shape slab_sketch slab_slope slab_split
slab_tapers soffit_add soffit_delete soffit_edit solid_add solid_delete solid_edit stair_add stair_delete
stair_edit stair_railings sweep_add sweep_delete sweep_edit sweep_profile taper_add taper_delete taper_drain
taper_edit topo_add topo_boundary topo_delete topo_edit topo_flatten topo_pad_add topo_pad_delete
topo_pad_edit topo_pads topo_point_move topo_points_add topo_points_delete topo_points_move topo_props
topo_region_add topo_region_delete topo_regions topo_smooth wall_add wall_add_many wall_ai_plan wall_align
wall_array wall_array_radial wall_attach wall_attach_level wall_attach_slab wall_axis wall_bulge
wall_bulk_edit wall_check_fix wall_copy wall_cut wall_delete wall_delete_element wall_delete_many wall_detach
wall_detach_slab wall_distribute wall_distribute_edit wall_divide wall_e3d_thickness wall_edit wall_edit_join
wall_edit_layer wall_edit_stack wall_edit_sweep wall_flip wall_from_drawing wall_from_mesh wall_layers
wall_lift wall_match wall_mirror wall_move wall_offset wall_opening_add wall_opening_comp_add
wall_opening_comp_type wall_opening_delete wall_opening_reveal wall_opening_swing wall_opening_update
wall_openings wall_option_accept wall_option_delete wall_paste wall_profile wall_room_program wall_rotate
wall_spline_add wall_spline_delete wall_spline_edit wall_split wall_split_at wall_stage_add wall_sweeps
wall_top wall_trim wall_trim_corner wall_type_set wall_x xlsx_delete
";

/// Write what stands beside the elements: views, sheets, notes, types nobody uses yet, settings.
/// Compared as well, so that a member one of them changes after all is noticed.
const BESIDE: &str = "
ai_option an_override an_override_delete analytical_adj anno_add anno_batch anno_copy anno_delete
anno_detail_def anno_dim_set anno_dim_style anno_drafting_add anno_drafting_delete anno_drafting_duplicate
anno_drafting_rename anno_drafting_scale anno_edit anno_legend_add anno_legend_delete anno_legend_edit
anno_legend_place anno_legend_place_move anno_legend_place_remove anno_legend_rows anno_line_style anno_move
anno_plan_duplicate anno_scale anno_style anno_text_style anno_transform attachment block_delete
boundary_accept boundary_unlink calc_lock calc_settings category_code category_ifc_class check_rule
clash_status comp_family_add comp_family_delete comp_ports comp_type_add comp_type_delete comp_type_dup
constraint_add constraint_delete country_value country_values datum_extent default_views dependent_view_add
dependent_view_delete dependent_view_edit dependent_view_place depth_settings dim_add dim_auto dim_auto_walls
dim_delete dim_merge dim_split dim_text dim_update doc_texts draw_arc draw_block draw_delete draw_insert
draw_layer draw_layer_color draw_lines draw_mtext draw_polyline draw_style draw_text drawing_set drawq_hatches
drawq_patterns drawq_pens drawq_style el_pin el_unpin elec_standard elem_depth elem_type_add elem_type_dup
elem_type_rename find_prop find_room gap_rule_add gap_rule_delete gap_rule_edit grid_add grid_edit group_add
hvac_country hvac_station hvac_value layer_delete level_add link_add link_delete link_edit load_add
load_case_add load_case_delete load_case_edit load_combo_add load_combo_delete load_combo_edit load_delete
load_delete_set load_edit load_set mass_paint mate_connectors material_add material_delete material_mech
material_rate material_surface material_texture measure_add measure_delete measure_drive measure_label
measure_release member_type_add member_type_delete mep_port_flow mep_port_link mep_port_unlink mep_run_props
mep_system_add mep_system_delete mep_system_rename mep_system_retype norm_locale norm_project object_style_set
option_add option_members option_primary option_rename option_set_add option_set_rename param_lock
param_unlock phase_add phase_delete phase_demolish phase_move phase_rename phase_set phase_view point_cloud
pparam_add pparam_delete pparam_edit pparam_set precise_sources project_country project_info prop_remove
prop_set rebar_marks rebar_type_add recipe_add recipe_update
ref_plane_add ref_plane_delete ref_plane_edit requirements room_loads room_number saved_filters schedule_defs
scope_fact scope_intent_add scope_intent_delete scope_intent_edit scope_place_add scope_place_delete
scope_type_uid sheet_add sheet_add_plan_set sheet_add_plans sheet_delete sheet_duplicate sheet_issue_revision
sheet_items_delete sheet_items_move sheet_renumber sheet_reorder sheet_revisions sheet_save sheet_schedule_add
sheet_schedule_delete sheet_schedule_key sheet_schedule_move sheet_schedule_split sheet_set_add
sheet_set_delete sheet_set_update sheet_update sheet_viewport_detail site_ctx_add site_ctx_delete
site_ctx_visible slab_type_add slab_type_delete solid_comp_link solid_hosts solid_member src_detach
src_drop_link steel_conn_add steel_conn_delete steel_conn_edit survey_point_set tag_add tag_delete tag_drag
tag_elbow tag_leader tag_mark tag_move tag_orient tag_place tag_reset tag_type_add tag_type_delete
tag_type_edit tag_type_set topo_site trace_follow value_source value_src value_verify view3d_add view3d_delete
view3d_update view_def_add view_def_delete view_def_update view_filter_add view_filter_delete view_filter_edit
view_gfx_set view_hand view_hidden view_option view_template_add view_template_apply view_template_delete
view_template_edit view_template_link viewport_add viewport_delete viewport_move viewport_update
wall_roof_rule wall_type_add wall_type_archive wall_type_dup wall_type_rename wall_type_restore work_planes
zone_add zone_edit
";

/// Calls that take the kind of an operation or step as a literal, the last of the leading ones.
const CALLS: &[&str] = &[
    ".op(", ".batch(", ".batch_in(", ".batch_walls_edit(", ".batch_walls_edit_bulk(",
    ".batch_walls_edit_bulk::<()>(", ".compound(", ".mep_group(", ".atomic(", ".atomic_in(",
    ".atomic_with(", ".atomic_merge(", ".keep_joined(", ".mep_follow(", ".mep_follow_runs(",
    ".mep_close_gap(", ".delete_items(", ".delete_items_and_annos(", ".edit_meshes(", ".delete_ref(",
    ".delete_ref_pre(", ".drop_links(", ".write_joins(", ".set_ext(", ".set_z(", ".policy_op(", ".modify(",
    ".move_as(", ".load_family_def(", ".apply_family_plan(", ".cut_well(", ".write_kept(",
    " one_step(",
];

/// Chosen beside the call, from the category of the type.
const CHOSEN: &[&str] = &["member_type_retype", "slab_type_retype", "wall_type_retype"];

/// The literal kinds of a part of a source after one of [`CALLS`].
fn kind_of(call: &str, mut rest: &str) -> Option<String> {
    let plain = |c: char| c.is_whitespace() || c.is_ascii_alphanumeric() || "_.,&*:".contains(c);
    let mut kind = None;
    while let Some((lead, after)) = rest.split_once('"') {
        // `modify` of other types takes a name after other arguments
        if !lead.chars().all(plain) || (call == ".modify(" && !lead.trim().is_empty()) {
            break;
        }
        let Some((k, tail)) = after.split_once('"') else { break };
        let named = k.starts_with(|c: char| c.is_ascii_lowercase())
            && k.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        if !named {
            break;
        }
        (kind, rest) = (Some(k.to_string()), tail);
    }
    kind
}

/// A source without its test modules, wherever they stand; `#[cfg(test)] mod name;` holds nothing.
fn without_tests(text: &str) -> String {
    const MARK: &str = "#[cfg(test)]\nmod ";
    const END: &str = "\n}\n";
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, module)) = rest.split_once(MARK) {
        out.push_str(before);
        rest = match module.lines().next().is_some_and(|l| l.trim_end().ends_with('{')) {
            true => module.split_once(END).map_or("", |x| x.1),
            false => module,
        };
    }
    out + rest
}

fn scan(dir: &Path, out: &mut BTreeMap<String, String>, all: &mut String) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            scan(&p, out, all);
            continue;
        }
        let name = p.to_string_lossy().replace('\\', "/");
        if !name.ends_with(".rs") || name.contains("tests") || name.ends_with("/group_guard.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
        let text = without_tests(&text);
        for call in CALLS {
            for part in text.split(call).skip(1) {
                if let Some(k) = kind_of(call, part) {
                    out.entry(k).or_insert_with(|| name.clone());
                }
            }
        }
        all.push_str(&text);
    }
}

#[test]
fn every_kind_of_operation_is_judged_for_groups() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (mut kinds, mut all) = (BTreeMap::new(), String::new());
    for c in std::fs::read_dir(crates).unwrap().flatten() {
        scan(&c.path().join("src"), &mut kinds, &mut all);
    }
    assert!(kinds.len() > 500, "the scan finds the kinds: {}", kinds.len());
    let listed: Vec<&str> = COMPARED.split_whitespace().chain(BESIDE.split_whitespace()).collect();
    let new: Vec<_> = kinds.iter().filter(|(k, _)| !ALIKE.contains(&k.as_str()) && !listed.contains(&k.as_str())).collect();
    assert!(new.is_empty(), "say what it does to groups, in COMPARED, BESIDE or ALIKE: {new:?}");
    let gone: Vec<_> = listed.iter().filter(|k| !kinds.contains_key(**k)).collect();
    assert!(gone.is_empty(), "no operation has this kind: {gone:?}");
    for (n, k) in listed.iter().enumerate() {
        assert!(!ALIKE.contains(k) && !listed[..n].contains(k), "{k} stands in two lists");
    }
    for k in ALIKE.iter().filter(|k| **k != EVERY_ONE) {
        let chosen = CHOSEN.contains(k) && all.contains(&format!("\"{k}\""));
        assert!(chosen || kinds.contains_key(*k), "no operation has the kind {k}");
    }
}

/// A step tries a change, takes it back and goes on: only what stands at the end counts.
#[test]
fn a_part_of_a_step_taken_back_leaves_no_mark() {
    let mut m = crate::Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |thickness| [crate::LayerSpec { material: "Brick".into(), thickness }];
    let (wall_type, other) = (m.add_wall_type("A", &layer(0.2)).unwrap(), m.add_wall_type("B", &layer(0.3)).unwrap());
    let spec = crate::WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_wall(&spec).unwrap();
    let (group, _) = m.group_create("G", &[("wall", w)]).unwrap();
    m.group_place(group, level, 0.0, 9.0).unwrap();
    m.guard_groups(true);
    let key = ("wall".to_string(), w);
    m.step(|m| {
        m.set_wall_type(w, other)?;
        assert!(m.group_guard.wrote.body.contains(&key));
        m.undo()?;
        m.add_level("L2", 3.0)?;
        assert!(!m.group_guard.wrote.body.contains(&key), "taken back");
        // parts merged into one entry keep their marks
        m.compound("wall_type_set", |m| {
            m.set_wall_type(w, other)?;
            m.add_level("L3", 6.0).map(|_| ())
        })?;
        m.add_level("L4", 9.0)?;
        assert!(m.group_guard.wrote.body.contains(&key), "stands");
        Ok(())
    })
    .unwrap();
}
