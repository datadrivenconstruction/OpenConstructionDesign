// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A coverage set of `define_family` definitions across disciplines, each written as the JSON an
//! assistant sends: pipe fittings, valves, a pump, HVAC, electrical, plumbing, structural,
//! doors, windows, stairs and furniture, with type tables, formulas, levels of detail,
//! connectors and plan symbols. It measures how general the structured family path is.

/// (key, definition JSON) of every object of the set.
pub const SET: [(&str, &str); 30] = [
    ("pipe_elbow", include_str!("family_coverage/01_pipe_elbow.json")),
    ("pipe_tee", include_str!("family_coverage/02_pipe_tee.json")),
    ("pipe_reducer", include_str!("family_coverage/03_pipe_reducer.json")),
    ("weld_neck_flange", include_str!("family_coverage/04_weld_neck_flange.json")),
    ("pipe_union", include_str!("family_coverage/05_pipe_union.json")),
    ("check_valve", include_str!("family_coverage/06_check_valve.json")),
    ("globe_valve", include_str!("family_coverage/07_globe_valve.json")),
    ("centrifugal_pump", include_str!("family_coverage/08_centrifugal_pump.json")),
    ("duct_elbow", include_str!("family_coverage/09_duct_elbow.json")),
    ("diffuser_square", include_str!("family_coverage/10_diffuser_square.json")),
    ("diffuser_round", include_str!("family_coverage/11_diffuser_round.json")),
    ("fire_damper", include_str!("family_coverage/12_fire_damper.json")),
    ("fan_coil", include_str!("family_coverage/13_fan_coil.json")),
    ("distribution_panel", include_str!("family_coverage/14_distribution_panel.json")),
    ("recessed_luminaire", include_str!("family_coverage/15_recessed_luminaire.json")),
    ("socket_outlet", include_str!("family_coverage/16_socket_outlet.json")),
    ("cable_tray_bend", include_str!("family_coverage/17_cable_tray_bend.json")),
    ("wc", include_str!("family_coverage/18_wc.json")),
    ("washbasin", include_str!("family_coverage/19_washbasin.json")),
    ("floor_drain", include_str!("family_coverage/20_floor_drain.json")),
    ("beam_end_plate", include_str!("family_coverage/21_beam_end_plate.json")),
    ("anchor_bolt_group", include_str!("family_coverage/22_anchor_bolt_group.json")),
    ("hollow_core_slab", include_str!("family_coverage/23_hollow_core_slab.json")),
    ("rebar_stirrup", include_str!("family_coverage/24_rebar_stirrup.json")),
    ("door", include_str!("family_coverage/25_door.json")),
    ("casement_window", include_str!("family_coverage/26_casement_window.json")),
    ("stair_stringer", include_str!("family_coverage/27_stair_stringer.json")),
    ("desk", include_str!("family_coverage/28_desk.json")),
    ("chair", include_str!("family_coverage/29_chair.json")),
    ("meeting_table", include_str!("family_coverage/30_meeting_table.json")),
];

#[cfg(test)]
#[path = "family_coverage_tests.rs"]
mod tests;
