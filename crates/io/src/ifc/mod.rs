// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IFC: step — STEP writer and reference check, export — walls to IFC4X3_ADD2,
//! reader — STEP parser, import — IFC2X3/IFC4/IFC4X1..IFC4X3 (and IFCZIP) into native
//! elements, generic meshes and properties.
//! big — big files: streaming open, plan off the UI thread, bulk commit.

mod big;
pub mod diff;
mod export;
mod foreign;
mod loads_common;
mod import;
mod laps;
pub mod patch;
mod reader;
mod schema_entities;
#[cfg(test)]
pub(crate) mod schema_exp_test;
mod schema_graph;
mod ids_schema;
mod schema_names_2x3;
mod schema_spec;
mod schema_table;
mod source_ids;
mod step;
#[cfg(test)]
mod steel_frame_tests;
mod validate;
mod wall_body;

/// Tag of the parts of one door or window written cell by cell.
const MERGED_TAG: &str = "ocd-merged:";
mod zip;

pub use big::{commit_plan, commit_plan_ctl, commit_plan_with, gone_by, import_ifc_path_ctl, plan_file, Gone};

/// Removes the mesh spools that dead processes left in `dir`; returns how many.
pub fn sweep_spools(dir: &std::path::Path) -> usize {
    import::spool::sweep(dir)
}
pub use export::sink::{
    cuts_left_out,
    element_global_ids, export_ifc_file, export_ifc_file_with, export_ifc_to, file_sha256, file_sha256_until, verify_ifc_over_source,
    ExportStats, NotExported,
};
pub use export::cuts::one_plan as one_cut_plan;
pub use export::comp_types::type_class as component_type_class;
pub use export::{
    try_wall_flag_in, try_wall_flag_set, wall_flag_in, wall_flag_set, wall_flags, wall_outward,
};
pub use export::{
    export_ifc, export_ifc_draft, export_ifc_with, export_ifc_with_warnings, finish_ifc_draft, IfcDraft, write_ifc_file, IfcOptions, IfcSchema, LengthUnit,
};
pub(crate) use export::{export_with_rows, RowGuids, RowsFile};
#[cfg(test)]
pub(crate) use export::parts::fail as fail_part;
pub use validate::{validate_ifc, IfcIssue, IfcReport, RULES};
pub use import::{
    import_ifc, import_ifc_file, import_ifc_file_with, import_ifc_path, import_ifc_path_as, import_plan, plan,
    plan_bytes, product_route_report, route_of, Route, IfcFile, IfcImporter, ImportError, ImportReport, PElem, PEnd, PLevel, PMember,
    PCut, PMass, PMepLink, PMesh, POpening, PProp, PRailing, PRamp, PSolid, PStair, PType, PVal, PWall, Plan,
};
pub use reader::{Args, OpenError, StepError, StepErrorKind, StepFile, StreamOptions, Value};
pub use source_ids::{export_ifc_source_guids, is_global_id, write_ifc_source_guids};
pub use ids_schema::{schema_attr_names, schema_attr_names_for, schema_in_ifc2x3, schema_is_a};
pub use step::{check_step, check_step_file, real_checked, step_problem};
/// Property set of the site that holds the survey points of the project.
pub(crate) const SURVEY_SET: &str = "DDC_SurveyPoints";
pub use import::{type_drafts, weights_unit_note, TypeDraft};
pub(crate) use import::{item_parts, item_parts_with};
