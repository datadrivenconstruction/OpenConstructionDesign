// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A fidelity bench: requests full of measurable detail, each with its spec (`expect`) and the
//! family written for it. The check (`facts::expect`) says how much of the request was built.

/// (key, {request, expect, family}) of every request of the bench.
pub const SET: [(&str, &str); 30] = [
    ("single_door_oak", include_str!("family_fidelity/01_single_door_oak.json")),
    ("double_glass_door", include_str!("family_fidelity/02_double_glass_door.json")),
    ("sliding_patio_door", include_str!("family_fidelity/03_sliding_patio_door.json")),
    ("steel_fire_door", include_str!("family_fidelity/04_steel_fire_door.json")),
    ("window_mullion_transom", include_str!("family_fidelity/05_window_mullion_transom.json")),
    ("round_window", include_str!("family_fidelity/06_round_window.json")),
    ("window_glazing_bars", include_str!("family_fidelity/07_window_glazing_bars.json")),
    ("dining_table", include_str!("family_fidelity/08_dining_table.json")),
    ("bookshelf", include_str!("family_fidelity/09_bookshelf.json")),
    ("dining_chair", include_str!("family_fidelity/10_dining_chair.json")),
    ("round_coffee_table", include_str!("family_fidelity/11_round_coffee_table.json")),
    ("door_lever_handle", include_str!("family_fidelity/12_door_lever_handle.json")),
    ("shelf_angle_bracket", include_str!("family_fidelity/13_shelf_angle_bracket.json")),
    ("butt_hinge_brass", include_str!("family_fidelity/14_butt_hinge_brass.json")),
    ("wall_grab_bar", include_str!("family_fidelity/15_wall_grab_bar.json")),
    ("steel_i_beam", include_str!("family_fidelity/16_steel_i_beam.json")),
    ("concrete_column_corbel", include_str!("family_fidelity/17_concrete_column_corbel.json")),
    ("steel_stair", include_str!("family_fidelity/18_steel_stair.json")),
    ("glulam_beam_bolted", include_str!("family_fidelity/19_glulam_beam_bolted.json")),
    ("rect_duct_section", include_str!("family_fidelity/20_rect_duct_section.json")),
    ("reducing_pipe_tee", include_str!("family_fidelity/21_reducing_pipe_tee.json")),
    ("wall_return_grille", include_str!("family_fidelity/22_wall_return_grille.json")),
    ("panel_radiator", include_str!("family_fidelity/23_panel_radiator.json")),
    ("post_balustrade", include_str!("family_fidelity/24_post_balustrade.json")),
    ("glass_panel_balustrade", include_str!("family_fidelity/25_glass_panel_balustrade.json")),
    ("wall_handrail", include_str!("family_fidelity/26_wall_handrail.json")),
    ("pendant_lamp", include_str!("family_fidelity/27_pendant_lamp.json")),
    ("street_light", include_str!("family_fidelity/28_street_light.json")),
    ("wall_hung_basin", include_str!("family_fidelity/29_wall_hung_basin.json")),
    ("corner_shower", include_str!("family_fidelity/30_corner_shower.json")),
];

#[cfg(test)]
#[path = "family_fidelity_tests.rs"]
mod tests;
