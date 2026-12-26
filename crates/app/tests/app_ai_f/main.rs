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

mod e2e_ai_anylang;
mod e2e_ai_res_snapshot;
mod e2e_ai_snap_consent;
mod e2e_ai_create;
mod e2e_ai_create_more;
mod e2e_ai_design_notes;
mod e2e_ai_h12_hospital;
mod e2e_ai_layers;
mod e2e_ai_res_family;
mod e2e_ai_levels;
mod e2e_ai_plan_read;
mod e2e_ai_plan_rooms;
mod e2e_ai_rejected;
mod e2e_ai_review;
mod e2e_ai_scene;
mod e2e_ai_see_result;
mod e2e_ai_build_audit;
mod e2e_ai_project_path;
mod e2e_ai_room;
mod e2e_ai_station;
mod e2e_ai_res_steel;
mod e2e_ai_trees;
