// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Assistant session tests in one binary, so they link once; `tools/ci_shard.py` weighs it as
//! the sum of its member files. Helpers are declared here once, members reach them by `crate::`.

#[path = "../app2_fx/mod.rs"]
mod app2_fx;
#[path = "../e2e_ai_common/mod.rs"]
mod e2e_ai_common;
#[path = "../e2e_common/mod.rs"]
mod e2e_common;
#[path = "../../../script/tests/data/scenes.rs"]
mod scenes;

mod e2e_ai_attach;
mod e2e_ai_categories;
mod e2e_ai_checks;
mod e2e_ai_complex;
mod e2e_ai_create_library;
mod e2e_ai_elem_quality;
mod e2e_ai_one_system;
mod e2e_ai_g15_tank;
mod e2e_ai_georef;
mod e2e_ai_twin_ids;
mod e2e_ai_view3d;
mod e2e_ai_view_settings;
mod e2e_ai_h15_add_theatre;
mod e2e_ai_live_iconic;
mod e2e_ai_mep_connect;
mod e2e_ai_mep_edit;
mod e2e_ai_mep_net;
mod e2e_ai_merge_copy;
mod e2e_ai_registry;
mod e2e_ai_route_sides;
mod e2e_ai_services;
mod e2e_ai_ways_up;
mod live_services;
