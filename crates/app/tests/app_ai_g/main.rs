// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Assistant session tests in one binary, so they link once; `tools/ci_shard.py` weighs it as
//! the sum of its member files. Helpers are declared here once, members reach them by `crate::`.

#[path = "../e2e_ai_common/mod.rs"]
mod e2e_ai_common;
#[path = "../e2e_common/mod.rs"]
mod e2e_common;

mod e2e_ai_agent_words;
mod e2e_ai_body_height;
mod e2e_ai_bulk;
mod e2e_ai_curtain_parity;
mod e2e_ai_edit_parity;
mod e2e_ai_em28;
mod e2e_ai_parity_em28;
mod e2e_ai_edit_terrain;
mod e2e_ai_zones_keynotes;
mod e2e_ai_edit_parity_2;
mod e2e_ai_demolish_parity;
mod e2e_ai_edit_parity_3;
mod e2e_click_edit;
mod e2e_wall_editor;
mod e2e_stair_editor;
mod e2e_roof_eaves;
mod e2e_ai_em29;
mod e2e_ai_em31;
mod e2e_ai_parity_em29;
mod e2e_ai_parity_em31;
mod e2e_ai_parity_gap_next;
mod e2e_ai_family;
mod e2e_ai_find_replace;
mod e2e_ai_fam_param_parity;
mod e2e_ai_foundations;
mod e2e_ai_free;
mod e2e_ai_layout;
mod e2e_ai_lines;
mod e2e_ai_h03_plant;
mod e2e_ai_materials;
mod e2e_ai_opening_array;
mod e2e_ai_mesh_rotate;
mod e2e_ai_modify;
mod e2e_ai_modify_mass;
mod e2e_ai_mep_link_parity;
mod e2e_ai_opening_along;
mod e2e_ai_roof_join_parity;
mod e2e_ai_railing_host_parity;
mod e2e_ai_parity_em27;
mod e2e_ai_roof_edge_parity;
mod e2e_ai_roof_form_parity;
mod e2e_ai_roof_walls_parity;
mod e2e_ai_topo_pad_parity;
mod e2e_ai_plant;
mod e2e_ai_slab_arrow_parity;
mod e2e_ai_sheet_eye;
mod e2e_ai_slab_shape_parity;
mod e2e_ai_wall_location_parity;
mod e2e_ai_steel;
mod e2e_ai_structure;
mod e2e_ai_frames;
mod e2e_ai_tool_fuzz;
mod e2e_ai_views_sheets;
mod plant_run_site;
mod e2e_ai_host_opening_parity;
mod e2e_ai_dev_port_parity;
mod e2e_ai_cover_rooms;
mod e2e_ai_build;
mod e2e_ai_cover_tools;
mod e2e_ai_draft;
mod e2e_ai_mass_qto;
