// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A breadth set of `define_family` definitions: very different products, each one parametric with
//! several types, written as an assistant sends them. It shows what the family language can say.

/// (key, definition JSON) of every product of the set.
// set begin
pub const SET: [(&str, &str); 43] = [
    ("sofa", include_str!("family_range/01_sofa.json")),
    ("swivel_chair", include_str!("family_range/02_swivel_chair.json")),
    ("sliding_wardrobe", include_str!("family_range/03_sliding_wardrobe.json")),
    ("hospital_bed", include_str!("family_range/04_hospital_bed.json")),
    ("bathtub", include_str!("family_range/05_bathtub.json")),
    ("shower_enclosure", include_str!("family_range/06_shower_enclosure.json")),
    ("mixer_tap", include_str!("family_range/07_mixer_tap.json")),
    ("urinal", include_str!("family_range/08_urinal.json")),
    ("pendant_lamp", include_str!("family_range/09_pendant_lamp.json")),
    ("street_light", include_str!("family_range/10_street_light.json")),
    ("kitchen_base", include_str!("family_range/11_kitchen_base.json")),
    ("range_cooker", include_str!("family_range/12_range_cooker.json")),
    ("extractor_hood", include_str!("family_range/13_extractor_hood.json")),
    ("glazed_door", include_str!("family_range/14_glazed_door.json")),
    ("sectional_door", include_str!("family_range/15_sectional_door.json")),
    ("arched_window", include_str!("family_range/16_arched_window.json")),
    ("beam_to_column", include_str!("family_range/17_beam_to_column.json")),
    ("beam_splice", include_str!("family_range/18_beam_splice.json")),
    ("glass_balustrade", include_str!("family_range/19_glass_balustrade.json")),
    ("stair_railing", include_str!("family_range/20_stair_railing.json")),
    ("double_tee", include_str!("family_range/21_double_tee.json")),
    ("precast_stair", include_str!("family_range/22_precast_stair.json")),
    ("multistage_pump", include_str!("family_range/23_multistage_pump.json")),
    ("axial_fan", include_str!("family_range/24_axial_fan.json")),
    ("square_to_round", include_str!("family_range/25_square_to_round.json")),
    ("duct_branch", include_str!("family_range/26_duct_branch.json")),
    ("control_cabinet", include_str!("family_range/27_control_cabinet.json")),
    ("wallbox", include_str!("family_range/28_wallbox.json")),
    ("lift_car", include_str!("family_range/29_lift_car.json")),
    ("playground_slide", include_str!("family_range/30_playground_slide.json")),
    ("swing_set", include_str!("family_range/31_swing_set.json")),
    ("park_bench", include_str!("family_range/32_park_bench.json")),
    ("bike_rack", include_str!("family_range/33_bike_rack.json")),
    ("litter_bin", include_str!("family_range/34_litter_bin.json")),
    ("planter_tree", include_str!("family_range/35_planter_tree.json")),
    ("surgical_light", include_str!("family_range/36_surgical_light.json")),
    ("pallet_rack", include_str!("family_range/37_pallet_rack.json")),
    ("exit_sign", include_str!("family_range/38_exit_sign.json")),
    ("monolith_sign", include_str!("family_range/39_monolith_sign.json")),
    ("panel_radiator", include_str!("family_range/40_panel_radiator.json")),
    ("spiral_stair", include_str!("family_range/41_spiral_stair.json")),
    ("steel_shelving", include_str!("family_range/42_steel_shelving.json")),
    ("treatment_chair", include_str!("family_range/43_treatment_chair.json")),
];
// set end

#[cfg(test)]
#[path = "family_range_tests.rs"]
mod tests;
