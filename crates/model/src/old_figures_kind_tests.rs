// SPDX-License-Identifier: AGPL-3.0-or-later
//! Every kind of step is judged: its undo leaves old figures alone, or it recomputes them.

use std::collections::BTreeSet;
use std::path::Path;

use super::KEEPS;

const COMPUTES: &str = "
level_retarget
anno_dim_set anno_dim_style anno_style anno_text_style category_code category_ifc_class
clash_status mep_run_props point_cloud
ai_revert an_override an_override_delete analytical_adj anno_batch anno_drafting_add
anno_drafting_delete anno_drafting_duplicate anno_drafting_rename anno_drafting_scale
anno_legend_add anno_legend_delete anno_legend_edit anno_legend_place anno_legend_place_move
anno_legend_place_remove anno_legend_rows anno_plan_duplicate attachment beam_add beam_delete
beam_edit ceiling_add ceiling_delete ceiling_edit col_add col_delete col_edit comp_add
comp_delete comp_edit comp_family_add comp_family_delete comp_family_edit comp_family_swap
comp_type_add comp_type_assign comp_type_dup comp_type_edit constraint_add constraint_delete
country_value country_values curtain_add curtain_edit curtain_panel dependent_view_add
dependent_view_delete dependent_view_edit dependent_view_place depth_settings dim_add
dim_auto dim_auto_walls dim_delete dim_merge dim_split dim_text dim_update doc_texts
drawq_hatches drawq_patterns drawq_pens drawq_style el_pin el_unpin elec_circuit_add
elec_circuit_delete elec_circuit_update elec_standard elem_depth elem_type_add elem_type_dup
elem_type_rename elem_type_set find_prop find_room footing_iso_add footing_iso_edit
footing_raft_add footing_raft_edit footing_strip_add footing_strip_edit freeform_add
freeform_delete freeform_edit freeform_to_mesh gap_rule_add gap_rule_delete gap_rule_edit grid_add grid_edit group_add group_delete
group_ungroup host_opening_add host_opening_delete host_opening_edit hvac_country hvac_station
hvac_value joint_add joint_delete joint_drive joint_edit level_add level_edit load_add
load_case_add load_case_delete load_case_edit load_combo_add load_combo_delete load_combo_edit
load_delete load_edit mass_add mass_bool mass_bool_release mass_delete mass_edit mass_host
mass_paint mass_rehost load_delete_set load_set recipe_script mate_connectors material_add material_delete material_edit material_mech
material_rate material_replace material_surface material_texture measure_add measure_delete
measure_drive measure_label measure_release member_brace_add member_brace_edit
member_gridshell_add member_gridshell_form member_gridshell_node member_system_add
member_system_edit member_truss_add member_truss_edit member_type_add member_type_set
mep_build_runs mep_country mep_insulation mep_port_flow mep_port_link mep_port_unlink
mep_run_add mep_run_delete mep_run_edit mep_size_set mep_system_add mep_system_delete
mep_system_rename mep_system_retype mesh_add mesh_clean mesh_material mesh_merge mesh_move mesh_split norm_locale
norm_project object_style_set opening_type_set option_add option_members option_primary
option_rename option_set_add option_set_rename panel_system_add panel_system_delete
panel_system_edit param_lock param_unlock phase_add phase_delete phase_demolish phase_move
phase_set phase_view pparam_add pparam_delete pparam_edit pparam_set precise_sources
project_country project_info purge_unused railing_add railing_edit railing_host railing_path
ramp_add ramp_edit rebar_add rebar_cover rebar_delete rebar_edit rebar_marks rebar_type_add
recipe_add recipe_update ref_plane_add ref_plane_edit roof_add roof_delete roof_edit
roof_skylight room_add room_delete room_loads room_number room_sep_add room_sep_delete
room_sep_update room_shape room_update saved_filters schedule_defs scope_fact scope_intent_add
scope_intent_delete scope_intent_edit scope_place_add scope_place_delete scope_type_uid
shaft_add shaft_edit sheet_add_plan_set shell_add shell_delete shell_edit site_ctx_add
site_ctx_delete site_ctx_visible slab_add slab_boundary slab_delete slab_shape slab_sketch slab_slope
slab_type_add slab_type_set soffit_add soffit_delete soffit_edit solid_add solid_comp_link
solid_delete solid_edit solid_hosts solid_member src_detach src_drop_link stair_add stair_edit
steel_conn_add steel_conn_delete steel_conn_edit sweep_add sweep_delete sweep_edit sweep_profile
tag_add tag_delete tag_drag tag_elbow tag_leader tag_mark tag_move tag_orient tag_place
tag_reset tag_type_add tag_type_delete tag_type_edit tag_type_set survey_point_set taper_add taper_delete taper_drain taper_edit topo_add topo_boundary topo_delete
topo_edit topo_pad_add topo_pad_delete topo_pad_edit topo_point_move topo_points_add
topo_points_delete topo_points_move topo_props topo_region_add topo_region_delete topo_site
trace_follow value_source value_src value_verify view3d_add view3d_delete view3d_update
view_filter_add view_filter_delete view_filter_edit view_gfx_set view_hand view_hidden view_option
view_template_add view_template_apply view_template_delete view_template_edit view_template_link
wall_add wall_add_many wall_attach wall_attach_level wall_attach_slab wall_axis wall_bulge
wall_bulk_edit wall_delete wall_delete_element wall_delete_many wall_detach wall_detach_slab
wall_distribute wall_distribute_edit wall_edit wall_edit_join wall_edit_layer wall_edit_stack
wall_edit_structure wall_edit_sweep wall_flip wall_from_mesh wall_group_edit wall_group_place
wall_layer_thickness wall_match wall_opening_add wall_opening_comp_add wall_opening_comp_migrate
wall_opening_comp_type wall_opening_delete wall_opening_reveal wall_opening_swing wall_opening_update
wall_option_accept wall_option_delete wall_paste wall_profile wall_roof_rule wall_spline_add
wall_spline_delete wall_spline_edit wall_split wall_src_resolve wall_stage_add wall_top
wall_type_add wall_type_archive wall_type_dup wall_type_edit wall_type_import
wall_type_layers_set wall_type_rename wall_type_restore wall_type_set work_planes zone_add
zone_edit
";

/// The literal kinds given to `op`, `batch` and `batch_in` outside tests.
fn scan(dir: &Path, out: &mut BTreeSet<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            scan(&p, out);
            continue;
        }
        let name = p.to_string_lossy();
        if !name.ends_with(".rs") || name.contains("tests") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
        let text = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
        for pat in [".op(", ".batch(", ".batch_in("] {
            for part in text.split(pat).skip(1) {
                let Some(q) = part.trim_start().strip_prefix('"') else { continue };
                let k = q.split('"').next().unwrap_or_default();
                if !k.is_empty() && k.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') {
                    out.insert(k.to_string());
                }
            }
        }
    }
}

#[test]
fn every_kind_of_step_is_judged_for_old_figures() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut kinds = BTreeSet::new();
    for c in std::fs::read_dir(crates).unwrap().flatten() {
        scan(&c.path().join("src"), &mut kinds);
    }
    assert!(kinds.len() > 300, "the scan finds the kinds: {}", kinds.len());
    let computes: BTreeSet<&str> = COMPUTES.split_whitespace().collect();
    let new: Vec<&String> = kinds.iter().filter(|k| !computes.contains(k.as_str()) && !KEEPS.contains(&k.as_str())).collect();
    assert!(new.is_empty(), "put into COMPUTES, or into KEEPS with proof that no figure depends on it: {new:?}");
    assert!(KEEPS.iter().all(|k| kinds.contains(*k) && !computes.contains(k) && !crate::derives(k)));
}
