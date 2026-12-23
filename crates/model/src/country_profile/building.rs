// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Building design: the values a country file may state, and the files. A field without a check
//! measures what the model does not hold (a clear width, a turning circle, an accessible route).

use super::Side::{Max, Min};
use super::{num, Field};

pub const FIELDS: &[Field] = &[
    num("room.area_min", "m2", 0.0, 500.0).check("room", "area", Min),
    num("room.width_min", "m", 0.0, 50.0).check("room", "width", Min),
    num("room.height_min", "m", 1.0, 20.0).check("room", "height", Min),
    num("room.window_ratio_min", "ratio", 0.0, 1.0).ratio("window_area", "area", Min),
    num("corridor.width_min", "m", 0.0, 20.0).check("room", "width", Min),
    num("stair.riser_max", "m", 0.05, 0.5).check("stair", "riser", Max),
    num("stair.riser_min", "m", 0.0, 0.5).check("stair", "riser", Min),
    num("stair.tread_min", "m", 0.05, 1.0).check("stair", "tread", Min),
    num("stair.step_sum_min", "m", 0.1, 1.5).check("stair", "2*riser+tread", Min),
    num("stair.step_sum_max", "m", 0.1, 1.5).check("stair", "2*riser+tread", Max),
    num("stair.step_sum_rec", "m", 0.1, 1.5),
    num("stair.width_min", "m", 0.3, 10.0).check("stair", "width", Min),
    num("stair.headroom_min", "m", 1.0, 5.0).check("stair", "headroom", Min),
    num("stair.landing_min", "m", 0.3, 10.0).check("stair", "landing", Min),
    num("stair.flight_rise_max", "m", 0.5, 20.0).check("stair", "flight_rise", Max),
    num("stair.handrail_height", "m", 0.3, 2.0),
    num("door.width_min", "m", 0.3, 5.0).check("door", "width", Min),
    num("door.height_min", "m", 1.0, 5.0).check("door", "height", Min),
    num("door.threshold_max", "m", 0.0, 0.3),
    num("guard.height_min", "m", 0.3, 3.0).check("railing", "height", Min),
    num("guard.drop_min", "m", 0.0, 10.0),
    num("guard.gap_max", "m", 0.0, 1.0),
    num("ramp.width_min", "m", 0.3, 10.0),
    num("ramp.slope_max", "ratio", 0.0, 1.0),
    num("access.door_width_min", "m", 0.3, 5.0),
    num("access.route_width_min", "m", 0.3, 10.0),
    num("access.ramp_slope_max", "ratio", 0.0, 1.0),
    num("access.ramp_rise_max", "m", 0.0, 10.0),
    num("access.ramp_landing_min", "m", 0.0, 10.0),
    num("access.turning_diameter", "m", 0.5, 5.0),
    num("access.lift_car_width_min", "m", 0.5, 5.0),
    num("access.lift_car_depth_min", "m", 0.5, 5.0),
];

pub const FILES: &[&str] = &[
    include_str!("../../data/country/building/ar.json"),
    include_str!("../../data/country/building/at.json"),
    include_str!("../../data/country/building/au.json"),
    include_str!("../../data/country/building/ca.json"),
    include_str!("../../data/country/building/cz.json"),
    include_str!("../../data/country/building/fi.json"),
    include_str!("../../data/country/building/ie.json"),
    include_str!("../../data/country/building/jp.json"),
    include_str!("../../data/country/building/nl.json"),
    include_str!("../../data/country/building/no.json"),
    include_str!("../../data/country/building/tr.json"),
    include_str!("../../data/country/building/tw.json"),
    include_str!("../../data/country/building/uk.json"),
    include_str!("../../data/country/building/us.json"),
];
