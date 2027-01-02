// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The model in SQLite. Module map:
//! schema — DDL, format version, migrations · integrity — reference checks, reference-row deletion · ops — operation journal and undo · elements — elements/parameters ·
//! walls — wall types and instances, volumes via ddc-geom · slabs — floors (sloped top) ·
//! curtain — curtain walls (grid, panels, mullions) · rooms — rooms ·
//! drawing — 2D primitives, blocks · views — level plan at the cut height ·
//! sections — sections and elevations (view_def) · annot — dimension objects, auto-dimensioning ·
//! annot_text — view annotations (text, details, tags, clouds, legends) ·
//! structure — columns, beams, joints, deductions · roofs — roofs, wall attachment · struct_views — their views.
//! modify — move/copy/rotate/mirror/array/offset/trim/split/align · datum — grids, reference planes ·
//! datum_view — per-view extents and tags of grids/levels (2D/3D) ·
//! shafts — shafts, ceilings, floor openings · stairs — stairs, railings ·
//! components — parametric components (families, types, instances, library).
//! mass — in-place forms and solids (booleans, faces -> elements, floors).
//! wall_edit — joints, compound walls, profiles, vertical structure, curtain wall edits.
//! sketch — contour sketches, floor shape, elevation profile and wall attachment.
//! cuts — sketch-based openings in hosts, cut-outs (shafts + openings), wall top/bottom from attachments.
//! mep — engineering networks (systems, runs, graph and fittings, quantities, clashes) · mep3d — their per-part solids and sections.
//! changes — journal of changed rows for partial view rebuilds.
//! constraints — edit constraints for walls, grids and levels (lock, EQ, align, parallel, perpendicular) via ddc-solver.
//! sheets — sheets, revisions, viewports, on-sheet schedules, sheet sets.
//! phases — phases (created/demolished, view phase and filter, demolition) · params — project parameters.
//! fastload — pragmas and expression cache for bulk loading · meshcache — imported mesh instances and LODs.
//! source — import sources: base, 3-way re-import, conflicts, local edits · links — linked models.
//! merge — merge with a colleague's file · compare — version comparison · options — project options.
//! ai_plan — AI plan dry run: copies, comparison with base, rollback · ai_audit — AI journal and settings · checks — checks engine.

use rusqlite::Connection;

/// Counts the SQL statements a thread runs on any model connection (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
pub mod query_count {
    use std::cell::{Cell, RefCell};

    thread_local! {
        static N: Cell<u64> = const { Cell::new(0) };
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) fn on_trace(e: rusqlite::trace::TraceEvent<'_>) {
        if let rusqlite::trace::TraceEvent::Stmt(_, sql) = e {
            hit(sql);
        }
    }

    fn hit(sql: &str) {
        // asked once per frame by `keep_reads`; it reads no table
        if sql == crate::read_cache::OTHERS {
            return;
        }
        N.with(|n| n.set(n.get() + 1));
        LOG.with(|l| {
            let mut l = l.borrow_mut();
            if l.len() < 64 {
                l.push(sql.chars().take(160).collect());
            }
        });
    }

    /// Statements run by this thread so far.
    pub fn count() -> u64 {
        N.with(Cell::get)
    }

    /// The first statements run since the last call (at most 64, 160 chars each); clears the log.
    pub fn take_log() -> Vec<String> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }
}

/// Work of the SQL of the models [`Model::count_sql`] was called on (feature `sql-count`), per
/// thread: the same on a busy machine, unlike time.
#[cfg(feature = "sql-count")]
pub mod sql_count {
    use rusqlite::trace::TraceEvent;
    use rusqlite::StatementStatus::VmStep;
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Work {
        pub statements: i64,
        /// Steps of the SQLite machine: every row looked up, walked or written takes some.
        pub steps: i64,
        /// Rows the statements handed to the program.
        pub rows: i64,
        /// Journal entries read by `Model::changes_since`, of any model.
        pub journal: i64,
    }

    thread_local! {
        static WORK: Cell<Work> = const { Cell::new(Work { statements: 0, steps: 0, rows: 0, journal: 0 }) };
    }

    fn add(f: impl FnOnce(&mut Work)) {
        WORK.with(|c| {
            let mut w = c.get();
            f(&mut w);
            c.set(w);
        });
    }

    /// The step counter of a cached statement runs on over its runs, so a run is its end less its
    /// start. A trigger reports itself as a comment inside the run of its statement.
    pub(crate) fn on_trace(e: TraceEvent<'_>) {
        match e {
            TraceEvent::Stmt(s, sql) if !sql.starts_with("--") => add(|w| {
                w.statements += 1;
                w.steps -= i64::from(s.get_status(VmStep));
            }),
            TraceEvent::Row(_) => add(|w| w.rows += 1),
            TraceEvent::Profile(s, _) => add(|w| w.steps += i64::from(s.get_status(VmStep))),
            _ => {}
        }
    }

    pub(crate) fn journal_entry() {
        add(|w| w.journal += 1);
    }

    /// The work since the last call.
    pub fn take() -> Work {
        WORK.with(Cell::take)
    }
}

pub mod access;
mod ai_audit;
mod gid_gen;
pub use gid_gen::link_kind_watched;
mod ai_revert;
mod assembly;
/// Tool refusal by path: root `Refusal` is the AI revert one, `Fix` the checks one.
pub mod refusal;
mod ai_option;
mod ai_plan;
mod read_cache;
mod analytical;
mod analytical_keys;
mod annot;
mod measure;
mod old_figures;
#[cfg(test)]
mod test_ru;
#[cfg(test)]
#[path = "../../geom/tests/data/turns.rs"]
mod turns;
#[cfg(test)]
mod measure_tests;
#[cfg(test)]
mod topics_remarks_tests;
#[cfg(test)]
mod ddcf_library_tests;
#[cfg(test)]
mod ddcf_library2_tests;
mod annot_text;
mod boundary_link;
mod floor_follow;
pub use floor_follow::FloorFollow;
pub(crate) mod edge_host;
mod bulk;
mod calc_store;
mod calc_weight;
mod floor_loads;
mod load_entry;
mod ceiling_grid;
mod changes;
mod class_table;
pub mod checks;
mod clip;
mod compare;
/// Saving a copy for an earlier release, and the report of what it leaves out.
pub mod compat;
mod reveal_order;
mod compare_keys;
mod comp_export;
mod comp_rehost;
mod comp_seen;
mod components;
mod bearing;
mod concrete;
pub mod content_pack;
pub mod coord;
mod constraints;
mod curtain;
pub mod cut_join;
pub mod section_steps;
pub mod view_parts;
mod cuts;
mod datum;
mod dependent;
mod datum_view;
pub mod discipline;
pub mod drawq;
mod datum_xf;
mod drawing;
mod elements;
mod family_capture;
pub use family_capture::LAYER_KEY;
#[doc(hidden)]
pub use finite::META_WITHOUT_STAMP;
mod family_inplace;
mod family_part;
mod family_define;
pub mod family_coverage;
pub mod family_range;
pub mod family_fidelity;
mod family_params;
mod family_names;
#[cfg(test)]
mod family_names_tests;
mod family_edit;
mod family_proof;
mod family_motion;
#[cfg(test)]
mod family_motion_tests;
pub use family_motion::{CompMotion, SwingContacts, SwingBlocked, SwingFound, SwingInput, Unchecked, MOTION_BLOCKED, MOTION_SKIPPED, MOTION_UNBOUNDED, SWING_TEST};
mod fastload;
mod file;
mod find_text;
mod finite;
mod footings;
mod framing;
mod geo_req;
mod geo_convert;
mod group_diff;
mod group_guard;
mod group_parts;
mod groups;
mod history;
mod journal;
mod clock;
mod replay;
mod imported;
mod keys;
mod host_voids;
mod roof_host;
mod instance_set;
mod integrity;
pub mod country_design;
pub mod country_profile;
pub mod hvac_profile;
pub mod links;
mod mass;
pub mod mat_mech;
mod material_texture;
pub mod material_look;
pub mod material_hatch;
mod calc_outdated;
pub use calc_outdated::{FrameMaterial, RunValues};
mod calc_state;
pub use calc_state::INPUT_STATE;
mod material_rate;
mod material_values;
mod material_surface;
pub use material_rate::{MaterialRate, RATE_UNITS};
pub use material_values::{
    check_material_values, material_values_from_json, material_values_to_json, MatKey, MatSet, MatValue,
};
pub use material_surface::{MaterialSurface, IOR_MAX, IOR_MIN};
#[cfg(test)]
mod material_look_tests;
mod field_err;
mod materials;
mod mep;
mod mep3d;
mod mep_fit;
pub mod merge;
mod mesh_edit;
mod meshcache;
mod meshes;
mod modify;
mod names;
mod notes;
pub use notes::Notes;
mod op_fate;
mod op_revert;
mod ops;
mod opening_comp;
mod opening_fill;
mod opening_hand;
pub use opening_comp::{counted_rows, turn_fill, OpeningTypeRow};
mod ops_apply;
mod opt_metrics;
mod options;
mod params;
pub mod num_text;
mod outline_spikes;
pub mod perf;
mod tick;
pub use tick::{part as tick_part, with_ticks, TickFn};
mod phases;
mod phase_dates;
mod journal_walk;
pub mod xlsx_rec;
mod project;
mod repair;
mod project_info;
mod project_logo;
mod purge;
mod ramps;
mod rebar;
mod rebar_section;
pub mod reason;
mod regen;
pub use regen::Warm;
mod layer_core;
mod level_follow;
mod level_into;
mod level_services;
pub use level_follow::Elevations;
mod lining;
mod roof_auto;
pub use roof_auto::{link_matching_tops, sync_roof_walls};
mod roof_rules;
pub use roof_rules::{rule_info as roof_rule_info, RoofRule, RULES as ROOF_RULES};
#[cfg(test)]
mod roof_auto_tests;
mod roof_edge;
mod roof_xf;
mod roofs;
#[cfg(test)]
mod roof_ends_tests;
#[cfg(test)]
mod roof_layers_tests;
#[cfg(test)]
mod roof_wall_tips_tests;
mod room_bounds;
mod room_roof;
#[cfg(test)]
mod room_roof_tests;
mod rooms;
pub mod floor_plan;
pub mod house_program;
pub mod room_program;
pub mod room_loads;
pub mod review;
mod saved_filters;
mod schedule_defs;
mod doc_texts;
mod schema;
mod sections;
mod shafts;
mod sheets;
mod sketch;
mod slabs;
mod snapshot;
mod sql_guard;
mod stage;
mod stage_err;
mod solids;
mod solid_member;
pub mod freeform;
pub mod panel_system;
pub mod shell_elem;
pub mod source;
mod stairs;
mod stair_well;
pub use stair_well::{follow::LowHead, StairNorm, WELL_MARGIN};
#[cfg(test)]
mod stair_well_tests;
mod stats;
mod steel_conn;
mod conn_suggest;
mod member_cross;
mod steel_frame;
mod gridshell;
mod struct_ext;
mod struct_xf;
mod struct_views;
mod structure;
mod topo;
mod site_ctx;
mod survey_point;
pub mod true_north;
mod type_catalog;
pub mod type_pick;
mod family_swap;
pub mod family_compose;
mod family_tables;
pub mod family_parts;
mod nest_swap;
pub use nest_swap::NestPart;
pub mod type_library;
#[cfg(test)]
mod type_library_tests;
#[cfg(test)]
mod stop_commit_tests;
mod types;
pub mod elem_api;
mod underlay_store;
mod view_gfx;
mod view_hand;
mod view_hidden;
mod view_render;
mod views;
pub mod views_axes;
mod views_inner;
mod views_kept;
mod area_std;
mod area_scheme;
mod whole_level;
pub mod din277;
mod finishes;
#[cfg(test)]
mod finishes_roof_tests;
mod wall_cross;
#[cfg(test)]
mod wall_cross_tests;
#[cfg(test)]
mod qty_hand_tests;
#[cfg(test)]
mod roof_forms_tests;
mod wall_edit;
mod zones;
pub use wall_edit::{put_layer_roles, WallChange, WallExtras};
pub use curtain::{ensure_curtain_tables, put_imported_curtain_edit};
mod keynotes;
pub mod value_src;
pub mod value_source;
pub mod depth;
pub mod scope;
pub mod gap_rule;
pub use gap_rule::{GapCopy, GapKind, GapMark, GapRule};
pub use depth::{DepthSettings, Discipline, ElemDepth};
pub mod recipe;
pub use recipe::{Recipe, RecipeHeld, RecipePart};

pub mod webfs;
/// Files by path: `std::fs`, in the browser the page's own store with the same calls.
#[cfg(not(target_arch = "wasm32"))]
pub use std::fs;
#[cfg(target_arch = "wasm32")]
pub use webfs as fs;

/// Process id for unique names and ids; 0 in the browser, where `std::process::id` panics
/// (the clock and counters keep names apart there).
pub fn process_id() -> u32 {
    if cfg!(target_arch = "wasm32") {
        0
    } else {
        std::process::id()
    }
}

/// Temp folder; a folder of `webfs` in the browser, where `std::env::temp_dir` panics.
pub fn temp_dir() -> std::path::PathBuf {
    if cfg!(target_arch = "wasm32") {
        std::path::PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// Nanoseconds since 1970, the clock of [`temp_path`].
pub fn clock_nanos() -> u128 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// A path in the temp folder no other call of this process gets:
/// `<prefix>-<pid>-<nanos>-<count><suffix>` (the clock alone repeats within one tick).
pub fn temp_path(prefix: &str, suffix: &str, nanos: u128) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    temp_dir().join(format!("{prefix}-{}-{nanos}-{n}{suffix}", process_id()))
}

/// `recv_timeout`; in the browser nothing else runs meanwhile and the std call panics, so only
/// what is already there is taken.
pub fn recv_timeout<T>(
    rx: &std::sync::mpsc::Receiver<T>,
    wait: std::time::Duration,
) -> Result<T, std::sync::mpsc::RecvTimeoutError> {
    use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
    if cfg!(target_arch = "wasm32") {
        rx.try_recv().map_err(|e| match e {
            TryRecvError::Empty => RecvTimeoutError::Timeout,
            TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
        })
    } else {
        rx.recv_timeout(wait)
    }
}

/// Parametric feature timelines of masses (param1).
pub mod feature_tl;
/// Assembly joints between component instances (param1, schema 53).
pub mod joints;
pub mod elem_types;
pub use elem_types::{put_elem_type, put_elem_type_of, ElemType};
mod opening_etype;
mod opening_reveal;
pub use opening_reveal::{DepthFrom, FramePlace, Laps, OpeningReveal, RevealBoxes, RevealParts, RevealRefusal};
pub use opening_etype::{
    default_mark_prefix, put_door_window_type, put_door_window_type_of, DoorWindowType, DoorWindowTypeSpec,
};
pub use joints::{AsmDof, JointRow, JointSpec, MatePlan};
pub use value_src::{SrcKind, ValueSrc};
mod views3d;
mod walls;
mod opening_gaps;
pub use opening_gaps::{GapRef, OpeningGap, TOP_EPS};
mod wall_frame;
#[cfg(test)]
mod wall_frame_tests;
mod wall_spline;
mod work_planes;
pub use work_planes::{NamedPlane, WORK_PLANES_KEY};
mod trial;
#[cfg(test)]
mod qa_core_tests;
#[cfg(test)]
mod qa_methods_tests;
#[cfg(test)]
mod qa_ufcs_tests;
#[cfg(test)]
mod qa_mass_tests;
#[cfg(test)]
mod mass_direct_tests;
#[cfg(test)]
mod qa_mep_tests;
#[cfg(test)]
mod qa_source_tests;
#[cfg(test)]
mod qa_misc_tests;
mod topic_clip;
mod topics;
pub mod markup;
pub mod tool_steps;
pub mod type_facts;
pub mod wall_types;
pub mod wtime;
pub mod versions;
pub use wall_types::{
    read_type_pack, Align, Conflict, ImportFate, ImportReport, LayerFn, TypeLayer, TypeLibStep,
    TypePack, TypeUse,
};

pub use markup::{Markup, MarkupKind, MarkupQuery, MarkupRequest, MarkupRow, MarkupSpace};
pub use topic_clip::{clip_box, turned_box, ClipBox, ClipPlane, TurnedBox};
pub use topics::{
    due_day as topic_due_day, normalize_due as topic_normalize_due, now_secs, today_day as topic_today,
    Orbit, Topic, TopicBcf, TopicComment, TopicDoc, TopicDocFile, TopicEdit, TopicElem,
    TopicImport, TopicQuery, TopicRow, TopicSort, Viewpoint, DOC_MAX as TOPIC_DOC_MAX, PRIORITIES as TOPIC_PRIORITIES,
    SNAPSHOT_MAX, STATUSES as TOPIC_STATUSES,
};
pub use floor_loads::{ClipLoad, Gravity, GravityLoad, GravityPart, GravityShape, LoadSync};
pub use load_entry::{load_key, LoadFilters, LoadPlace, LoadRow, LoadSet, LoadSetDone};
pub use ai_audit::{set_audit_scrubber, AuditEntry, CHAT_ROWS};
pub use calc_weight::{RunNote, SlabWeight};
pub use calc_store::{
    check_load, check_override, check_src, key_kind, AnOverride, CalcRun, Load, LoadCase,
    LoadCombo, MatMech, CALC_KEEP_UNPINNED, CALC_TABLES, COMBO_STATES, LOAD_CATEGORIES,
    LOAD_FRAMES, LOAD_KINDS, RUN_STATUSES,
};
pub use review::{result_hash, scope_run, ReviewEvent, ReviewItem, ReviewState, SCOPE_HEATING};
pub use op_fate::{OpFate, OpMark};
pub use op_revert::RevertCheck;
pub use underlay_store::{saved_underlays, UnderlayRow};
pub use ai_revert::{AiBatch, MadeBy, Refusal, RevertError};
pub use refusal::RefusalCode;
pub use opt_metrics::{
    option_copy_metrics, Cost, CostLine, FindingCounts, MetricCell, MetricsRow, OptionMetrics, RoomTypeArea, Units,
    CURRENCY_KEY, UNITS, UNIT_COST_KEY,
};
pub use ai_option::{materialize_options, Lower, OptionCopy, OptionMode, OptionRec, OptionStatus, OptionStore, RecipeStore, Replay};
pub use stage::{clean_stale_stages, stage_copy, stage_path, StageMarks};
pub use names::free_name;
pub use dependent::DependentView;
pub use ai_plan::{
    fnv1a, fnv1a_more, is_memory_copy, unname_cell, CellDiff, CopyStore, DiffScan, MaterialQty, MemCopies, ModelDiff,
    PlanCopies, Rescued, RowDiff, RowKind, FNV1A_SEED, PLAN_IGNORED, RESCUED_PREFIX,
};
pub use ai_plan::{forget_rescued, rescue_drafts, rescued_leftovers};
pub use analytical::{
    AnIssue, AnMember, AnPanel, AnSection, AnSupport, Analytical, AnalyticalAdj, ADJ_KINDS,
};
pub use analytical_keys::{member_key, node_anchor, panel_key, station, OverrideUse};
pub use measure::{
    Anchor as MeasureAnchor, MeasureInfo, MeasureKind, MeasureSpec, MeasureState, Pin as MeasurePin, Side as MeasureSide,
    Reason as MeasureReason, Value as MeasureValue,
};
pub use annot::{
    grid_side, next_mark, tag_size, Annot, AnnotLoss, DimGeom, DimKind, DimRef, DimSpec, Tag, TagAlign, TagCat, TagCell, TagFmt, TagHost,
    TagOrient, TagPart, TagSpec, TagSrc, TagText, TagType, TagUnit, TagVal,
};
pub use annot_text::{
    dash_segments, feet_inches, level_in_feet, stroke_hit, strokes_bbox, Anno, AnnoCtx, AnnoShape, AnnoStroke, AnnoView,
    AnnoXf, DetailDef, DimEnds, DimStyle, DimUnits, DetailFit, DetailStroke, DraftingDef, Leader, LeaderHead, LegendDef,
    LegendPlace, LegendRow, LegendSwatch, LineStyle, RegionFill, SpotKind, SpotValue, TextAlign,
    TextNote, TextStyle,
};
pub use boundary_link::{
    rebuild as rebuild_linked_outline, BoundaryWarning, EdgeLink, LinkFace, LinkState,
    LinkedEdge,
};
pub use annot_text::AnnoBatchItem;
pub use edge_host::{
    host_kind as railing_host_kind, put_back_on_edge, railing_on_edge, take_loose_railings, Anchor as EdgeAnchor,
    EdgeHost, RailingOnEdge,
};
pub use bulk::{new_level_ref, Edit};
pub use find_text::{
    find_spans, replace_report, replaced_text, FindField, FindHit, FindOpts, HitKey, ReplaceReport,
};
pub use changes::{with_row_progress, Changes, ContentMark, EditState, RowWatch};
pub use clip::{
    clip_tables, Clip, ClipHost, ClipInst, ClipRows, ClipText, PasteOpts, PasteReport, PlaceLevel,
    CLIP_TEXT_MAX, JOIN_PAIRS_MAX, NOTHING_PLACED, SAME_LEVEL, SKIP_HEIGHT, SKIP_NO_LEVEL, SKIP_ROOMS,
};
pub use reveal_order::{
    build_order as reveal_build_order, shift_of, stage_of as reveal_stage_of, Change as RevealChange,
    Stage as RevealStage, Step as RevealStep,
};
pub use compare::{
    compare_file, compare_versions, prepare_compare, table_rows, DiffKind, ElementDiff,
    FieldChange, FieldGroup, Spot, VersionDiff,
};
pub use family_inplace::InPlace;
pub use family_part::{Driven, PartDim, PartDimInfo, PartScope};
pub use family_define::{family_def_from_json, Defined};
pub use family_params::{parse_types_table, CompPlane, PlaneRule, TypeColumn, TypeRow, TypesTable};
pub use comp_export::{
    resolved_params, unit_of, value_text, CompParam, CompRecord, CLASSIFICATION_PREFIX,
};
pub use roof_host::RoofSeat;
pub use components::{InWall,
    family_into, library, library_source, library_sources, plant_level, type_into, Crowd, CompHost, CompInstance, CompQty, CompScene,
    CompSpec, Placement, ScheduleRow, LIBRARY,
};
pub use constraints::dist::{
    fit_count as dist_fit_count, layout as dist_layout, DistMode, DistRule, Distribution,
    Member as DistMember, Slot as DistSlot, SlotConflict,
};
pub use constraints::{ConstraintKind, ConstraintSpec, Ref as ConstraintRef, LEVEL_STEP};
pub use curtain::{
    check_curtain, grid as curtain_grid, parse_section, section_text, CurtainLayout, CurtainQty,
    CurtainSpec, GridLines, GridReplaced, LineSections, PanelKind, PanelSpec, PanelWithoutRoom,
};
pub use cuts::{wall_has_voids, HostOpening, OpeningHost};
pub use datum::{Grid, GridSpec, Snap};
pub use datum_view::{DatumExtent, DatumKind, LEVEL_DEFAULT, MODEL_VIEW};
pub use ddc_geom::analytical::{Release as AnRelease, Tolerances as AnTolerances};
pub use ddc_geom::component::{
    Category as CompCategory, Family, Hosting, Kind as ParamKind, Lod, Value as ParamValue,
};
pub use ddc_geom::csg::{Body as MassBody, BoolOp};
pub use ddc_geom::curtain::Section as MullionSection;
pub use ddc_geom::dim::Linear as DimLinear;
pub use ddc_geom::footing::Step as FootingStep;
pub use ddc_geom::gsolid::{
    Form as SolidForm, Frame as SolidFrame, Path3 as SolidPath, Section as SolidSection,
};
pub use ddc_geom::member::{Just, Shape as MemberShape};
pub use ddc_geom::mep::{
    Detail as MepDetail, Domain as MepDomain, FittingKind, PipeMaterial, PlanPrim as MepPrim,
    Section as MepSection, Shape as MepShape, SystemKind,
};
pub use ddc_geom::rebar::{
    Bar as RebarGeom, Hook as RebarHook, PathLayout as RebarPath, ShapeCode as RebarShape,
};
pub use ddc_geom::slope::Plane as SlabSlope;
pub use ddc_geom::stair::{
    RailingLayout, RailingQty, Shape as StairShape, Stair, StairPlan, StairQty,
};
pub use drawing::{Entity, Style, Vertex};
pub use family_proof::{check_family_def, family_box, family_builds_made, FamilyChecks, FamilyWrite};
pub use family_edit::{CatalogLoad, DocSave, FamilyLoad, TypeOverwrite};
pub use fastload::{with_bulk, Cached};
pub use file::{
    archive_snapshot, check_snapshot, check_snapshot_until, snapshot_drafts, snapshot_infos, snapshot_list, snapshots_of, verify_file,
    write_drafts, SnapInfo,
    TableDiff, Verified, CHECKSUM_KEY, KEEP_SNAPSHOTS,
};
pub use footings::{FootingSpec, RaftSpec, StripAxis, StripFootingSpec};
pub use framing::{
    put_brace, Anchor, BeamLayout, BeamSystemSpec, BraceSpec, MemberHost, TrussChord, TrussSpec, TrussWeb,
};
pub use geo_req::{
    GeoBuilt, GeoMeta, GeoPlan, GeoReq, LoftReq, LoftSection, PathReq, ProfileReq, SweepReq,
    SweepStyle,
};
pub use geo_convert::{ConvertRequest, ConvertTo, Loss, LossReport};
pub use solid_member::{extrusion_axis, MemberAxis, MemberKind, SolidMember};
pub use group_guard::{guard_all_groups, Evened, HostedTop, GROUP_INSTANCE_MSG, GROUP_MEMBER_MSG};
pub use groups::{GroupInfo, InstInfo};
pub use history::JournalEntry;
pub use journal::Provenance;
pub use clock::{Clock, FIXED_EPOCH_MS};
pub use replay::{JournalReplay, ReplayStop};
pub use ddc_ops;
pub use imported::{
    ifc_guid,
    mesh_area_volume, mesh_blobs, put_beam, put_ceiling, put_column, put_roof, put_roof_eaves, put_roof_ext, put_roof_opening, put_skylight, ImportedMesh, PropWrite,
    WALL_COMPUTED_MARKER, WALL_IS_EXTERNAL_KEY,
};
pub use instance_set::{
    read_instance_set_file, read_proto_levels_file, InstLevel, InstProto, InstRow, InstanceSet,
};
pub use integrity::Issue;
pub use mass::{CUT_KINDS, join_priority, put_mass, FaceClass, Form, MassFace, MassHost, MassMeasure, MassRow, MassSpec, PushGoal};
pub use mass::{BoolLink, BoolRequest, CutPiece, CutPieces, VoidRequest};
pub use bearing::BearingLayer;
pub use concrete::{kind_of_name, names_aerated, names_concrete, names_light_concrete, MatKind};
pub use materials::{
    is_lib_hatch, material_default_hatch, material_defaults, typical_density_class, Material, MaterialSpec,
    BUILTIN_MATERIALS, LIB_HATCH_PREFIX, MATERIAL_HATCHES,
};
pub use material_texture::{
    is_image_bytes, MaterialTexture, MaterialTextureRow, MeshScope, TextureSource, BUILTIN_TEXTURES,
    TEXTURE_EMBED_MAX,
    TEXTURE_SCALE_MAX, TEXTURE_SCALE_MIN,
    SurfaceMap, TONE_SCALE_DEFAULT, TONE_SCALE_MAX, TONE_SCALE_MIN,
};
pub use mep::replace_mep_run;
pub use mep::{
    insert_mep_run, is_mep, parse_points, points_text, ClashFix, ClashHit, ClashInput, ClashItem,
    ClashMerge, ClashParams, ClashSide, ClashStatus, ElKey, Fitting, MepClash, MepNetwork, MepNode,
    MepPlanPrim, MepQty, MepSystem, RunSpec, OPEN_JOINT, open_links, with_open_links, SizeRow, WorldPort, CLASH_CATS, CLASH_CORE, clash_by_box, clash_cat_of,
};
pub use mep::{clash_model_key, BulkMode, BulkReport, ClashGroup, ClashGroupKey, GroupSide, GIVE_WAY, SLEEVE_STEP};
pub use mep::{end_heading, with_end_heading, with_length as with_run_length};
pub use mep::{
    nearest_dn, run_slope_pct, start_z, with_dn, with_duct_shape, with_elevation, with_material,
    with_slope as with_run_slope, DuctShape,
};
pub use mep::{
    routed_points, DeviceSpec, MepDeviceRow, MepHit, MepIssue, MepRunFlow, MepSnapSet,
    MepSystemCheck, Placed as MepPlaced, PortLink, RouteEnd, RouteSpec,
};
pub use mep::{as_routed, CableInput, CableRules, Conductor, RuleFinding, Standard};
pub use mep::{auto_size, current_source, grouped_by_count, preview_rules, size_for_breaker, CurrentSource, CABLE_MODEL_NOTE, CableSized, Feeder, SingleLine};
pub use mep::{take_follow_problems, with_deferred_follow, with_held_runs, with_more_held_runs, FollowGhost, Torn};
pub use mep::{
    mep_country_for_lang, mep_std_profiles, MepProfile, MepRepair, StdProfile, StdRule, DRAIN_SLOPE,
    DRAIN_TURN, INS_COLD, INS_WARM, WATER_SPEED,
};
pub use mep::{run_axis_length, NewSize as MepNewSize};
pub use mep::{MepFall, MepLimit, MepScope, MepSize};
pub use mep::{with_end_z as with_run_end_z, with_size as with_run_size, JointAt, RunJoint, RunLimit, SizePlan, SizeTry};
pub use mep::{MepBlocks, MepExit, MepStand};
pub use mep::{
    cable_mesh, wire_bow, Built as MepBuilt, CABLE_DRAWN_R, CableTrace, Circuit, CircuitDevice, CircuitWire, CircuitIssue, CircuitKind, CircuitReport,
    cable_fill_limit, CableFill, CableFills, CircuitSpec, LayoutPart, MepBuild, NetReq, PanelSchedule, PowerNeed, Planned as MepPlanned, RouteFrom, RouteMetrics,
    SysRef, VARIANTS as ROUTE_VARIANTS,
};
pub use mep3d::{jacket_rgb, segments as mep_segments, MepBody, MepPart, RunInfo};
pub use mep_fit::{fitting_key, FittingRef};
pub use ceiling_grid::{CeilingGrid, GridStart, Tiles as CeilingTiles, CEILING_GRID, MODULE as CEILING_MODULE};
pub use mesh_edit::{
    recognize_mesh_data, ConvertReport, Converted, MeshInfo, MeshPlan, MeshPlanCache, MeshRow,
    CONVERTED_FROM, MERGED_FROM,
};
pub use meshcache::{
    build_mesh_cache, build_mesh_cache_file, CacheStats, Placed, Proto, ProtoInfo,
};
pub use modify::{
    Along, AlignEdge, GoesWith, Kept, Line, LineAt, ModifyError, Reference, Spacing, Stayed, Target, LINE_KINDS, MAX_DIVIDE,
};
pub use modify::take_left_open;
pub use modify::{
    path_preview, surface_preview, GridDiv, PathCount, PatternFace, PatternPlacement,
    PatternPreview, SurfaceUp,
};
pub use keys::{minted_key, KeySource, IMPORT_MADE_PROP, KEY_PROP, MINTED_PROP};
pub use old_figures::{QtyChange, QtyMeasure, QtyTotal, Refigured, Weighing, Weights};
pub use ops::Snapshots;
pub use ops_apply::{ref_table, OptionApplyError, Receipt, Rejection, WorkerCopy};
pub use options::{left_out, AcceptReport, DesignOption, HiddenByOption, OptionSet};
pub use num_text::{parse_invariant, parse_stored};
pub use class_table::{adopt_classes, class_categories, ifc_of, ClassTable, IFC_CLASSES};
pub use params::{
    free_id as free_param_id, new_guid, parse_shared, parse_value, set_name as param_set_name, shared_text, FormulaFault, PVal, ParamDef, ParamExt, ParamLoss, ParamSet,
    ParamSpec, ParamType, CATEGORIES as PARAM_CATEGORIES, DEFAULT_SET as PARAM_SET, SHARED_HEADER, TYPE_OF as PARAM_TYPE_OF,
};
pub use journal_walk::{JournalWalk, WalkStep};
pub use phase_dates::{parse_dates, Date, DATES_KEY};
pub use phases::{
    find_phase, is_import_note, status_of, std_phase_en, Demolition, ElemPhase, Phase, PhaseFilter, PhaseIndex,
    PhaseShow, PhaseStatus, ViewKey, ViewPhase, DEFAULT_PHASES, FILE_STATED, PHASED, STATUS_NOT_GIVEN,
    put_phase_in_batch, phases_in_batch, Renovation,
};
pub use repair::{affected_elements, save_repaired_copy, Affected, Repair};
pub use schema::LAST_REFUSING;
pub use project::{
    autosave_file, open_project_copy, probe_project, remove_db_files, replace_file,
    save_project_file, save_project_file_guarded, LockError, LockHolder, OpenedCopy, ProjectError,
    ProjectLock, RenameGuard, PROJECT_EXT, RENAME_WAIT,
};
pub use project_info::{read_info as read_project_info, write_in_batch as write_project_info_in_batch, ProjectInfo, LENGTH_UNITS};
pub use project_logo::{png_size, MAX_LOGO_BYTES};
pub use purge::{PurgeItem, PURGE_TABLES};
pub use saved_filters::{LEGACY_FILTER_MARK, SAVED_FILTERS_KEY};
pub use schedule_defs::SCHEDULE_DEFS_KEY;
pub use doc_texts::{DocTexts, OwnDoc, Stated, DOC_TEXTS_KEY};
pub use ramps::{put_ramp, RampSpec};
pub use rebar::{
    default_covers as rebar_default_covers, layout_fits as rebar_layout_fits,
    linear_host as rebar_linear_host, rebar_host_refusal, Faces as RebarFaces, LongPos as RebarPos,
    RebarBar, RebarBuilt, RebarLayout, RebarPlan, RebarRow, RebarSetRow, RebarSetSpec, RebarType,
    REBAR_HOSTS,
};
pub use roof_edge::{Body as EdgeBody, SkylightSpec, SweepHost, SweepSpec, TaperBed, TaperSpec};
pub use roofs::{OpenRoof, RoofKind, RoofQuantities, RoofSpec, EAVE_MAX};
pub use opening_hand::{HandSite, OpeningFrame, OpeningHand, RoomPair, HAND_SIDES};
pub use rooms::{region_holder, room_closers, room_gaps, Boundary, GapSearch, RoomQty, RoomSpec, SepSpec};
pub use sections::{compass_elevations_around, SectionSpec, ViewKind, COMPASS};
pub use shafts::{CeilingSpec, ShaftCut, ShaftSpec};
pub use field_err::FieldErr;
pub use stage_err::StageErr;
pub use assembly::PartQty;
pub use sheets::{
    increment_number, number_issues, number_key, NumberIssue, NumberPattern, NUMBER_MAX, ASSEMBLY_FIELD, DsetApplied, DsetPlan, DsetRef, DsetSchedule, DsetSheet, DsetViewport,
    dset_line, DSET_CONTENT, DSET_COPY, DSET_FIELD, DSET_LEVELS, DSET_SCOPE, DSET_SET, MarkPrefix, PENS_FIELD, RevRename, Revision, SchedulePlace, ScheduleSplit,
    SheetDef, SheetErr,
    SheetKind,
    ViewPlacement, ViewRef,
    ViewportDef, WallTypeLegend, DEFAULT_COLUMN_GAP, DEFAULT_CUT, PAPERS, SCALES, STANDARDS,
};
pub use sketch::{
    parse_profile as parse_wall_outline, parse_shape, parse_sketch, profile_text as wall_outline_text, put_wall_outline,
    shape_text, sketch_text, SketchHost, WallSide, SKETCH_SAG,
};
pub use sheets::next_revision_mark;
pub use slabs::{parse_slope, slope_text, SlabQty, SlabSpec};
pub use freeform::{FreeformMesh, FreeformQty, FreeformSpec, ShellSide};
pub use solids::{
    form_json, form_of, frame_json, put_solid, solid_meshes_placed, SolidCut, SolidGroup, SolidIfc, SolidPlaces, SolidQty,
    SolidSpec, HOST_KINDS, SOLID_IFC_CLASSES,
};
pub use panel_system::{PanelLayout, PanelQty, PanelSystemGeom, PanelSystemSpec};
pub use shell_elem::{LayerQty, ShellElemSpec, ShellKind, ShellLayer, ShellMesh, ShellQty};
pub use stairs::{put_railing, put_stair, NarrowStringer, RailingHost, RailingSpec, StairSpec};
pub use stats::{
    category_counts, CategoryTotal, WallFace, LevelTotals, Totals, COUNTED_CATEGORIES, SOLID_CATEGORIES,
    SUMMARY_CATEGORIES,
};
pub use struct_ext::{quantity_kind, Mass, MassDensity, StructBody, StructQty, TakeoffRow, STRUCT_KINDS};
pub use struct_views::{StructClass, StructPrim};
pub use conn_suggest::{ConnSuggestion, FrameJoints, SUGGEST_MAX};
pub use steel_conn::{steel_conn_rebuilds, ConnSkip, SteelConnReport, SteelConnSpec, STEEL_MEMBER_KINDS};
pub use steel_frame::SteelFrameIds;
pub use gridshell::{
    FormFind, FormFindReport, GridForm, GridKind, GridPattern, GridShellNode, GridShellReport,
    GridShellSpec, GridSupports, NODE_GAP,
};
pub use member_cross::{segment_nearest, Crossing};
pub use structure::LIMITS_ROOMS as COLUMN_LIMITS_ROOMS;
pub use structure::{standard_member_type, standard_slab_type, BeamJoin, BeamSpec, ColumnSpec, LooseColumn, MemberQuantity};
pub use site_ctx::{SiteLayerInfo, SiteLayerNew, MAX_LAYER_BYTES};
pub use survey_point::{fill_survey_in_batch, site_of, SurveyError, SurveyLeft, SurveyPoint, MIN_BASELINE};
pub use topo::{
    crs_code_valid, fill_site_in_batch, outline_crossing, suggest_utm, take_north_in_batch, GeoEdit, PadReport, PadSpec, SiteProps, TopoBuilt,
    TopoPiece, TopoRegion, TopoSpec, MAP_TERRAIN,
};
pub use type_catalog::TypeEntry;
pub use type_library::country_library;
pub use type_pick::{pick_type, Pick};
pub use elem_api::{Origin as ParamOrigin, ParamRow, Scope as TypeScope, TYPE_ROW};
pub use types::{copy_type_data, MepResize, TypeInfo, TypeKind, TypeRef, TypeTable};
pub use view_hand::view_handles;
pub use view_gfx::{
    prim_ref, rule_number, rule_quantity, CatGfx, DetailLevel, ElemPaint, FilterRule, FilterUse,
    GfxOverride, RangeIssue, RuleOp, TemplateField, ViewFilter, ViewFilterSpec, ViewGfx,
    ViewGfxState, ViewPaint, ViewRange, ViewTemplate, GFX_CATEGORIES,
};
pub use view_render::{Ground, RenderPreset, SunSetting, ViewRender};
pub use views::{stand_in_lines, GridAxis, LineClass, PlanView, PlanViewSpec, Side, ViewPrim};
pub use views_inner::{INNER_CHAIN, RADIUS_CHAIN};
pub use area_std::{AreaMethod, AreaReport, NotCounted, RoomArea, StoreyArea, UseArea};
pub use area_scheme::{SchemeArea, SchemeLevel, SKIPPED_AREA, SKIP_OVERLAP};
pub use din277::{AreaLevel, AreaPlanReport, AreaRoom, Din277};
pub use finishes::{FinishSource, RoomFinish, FINISH_PARAMS};
pub use views3d::{view3d_hidden_row, CategoryRule, View3dBefore, View3dCamera, View3dCut, View3dFocus, View3dSpec};
pub use walls::{
    check_bulge, join_tolerant, parse_top_profile, top_profile_text, wall_offset0_or_centred, AboveTop, ElementWarning,
    LayerSpec, Lean, OpeningSpec, Swing, WallSpec,
};
pub use wall_spline::{SplineLayerQty, SplineWallSpec, MAX_PIECES, SPLINE_TOL, SPLINE_TOL_RANGE};
pub use keynotes::{KEYNOTE_TABLES, MAX_CODE as KEYNOTE_MAX_CODE, MAX_TEXT as KEYNOTE_MAX_TEXT};
pub use zones::{ZoneSpec, ZONE_KINDS};

pub type ElementId = i64;

/// File format version written by this build.
pub const SCHEMA_VERSION: i64 = schema::VERSION;

/// Full recompute of derived tables (tests; operations and undo go through `regen::logged`).
#[cfg(test)]
pub(crate) fn regenerate(db: &Connection) -> Result<(), Error> {
    regen::full(db).map(|_| ())
}

/// Operation kinds after which derived tables are recomputed.
pub(crate) fn derives(kind: &str) -> bool {
    // curtain wall axes bound rooms; panel edits do not move them;
    // grid ops move walls locked to the grid (align_grid / lock_dist_grid)
    [
        old_figures::RECALC_KIND,
        "wall",
        // split, trim, extend and offset of lines that are not walls
        "line_",
        "slab",
        "room",
        "level",
        "curtain",
        "dim",
        "measure",
        "col",
        "beam",
        "roof",
        "member",
        "shaft",
        "ceiling",
        "stair",
        "railing",
        "comp",
        "grid",
        "mass",
        "host_opening",
        "footing",
        // type assignment only: the other ramp, footing and raft ops keep their derive behaviour
        "ramp_type_assign",
        "iso_footing_type_assign",
        "strip_footing_type_assign",
        "raft_type_assign",
        "solid",
        "steel_conn",
        // both move instances
        "joint_drive",
        "mate_connectors",
        "material_edit",
        "material_replace",
        // roofs on surfaces cover walls and rooms; an edit of the surface moves them
        "shell_",
        "freeform_",
    ]
    .iter()
    .any(|p| kind.starts_with(p))
        && kind != "curtain_panel"
        || kind.starts_with("constraint")
}

/// The text of a database failure with its extended result code, which SQLite's own text leaves out.
fn db_text(e: &rusqlite::Error) -> String {
    match e {
        // a trigger speaks in our own words ("element is pinned"): a refusal, not a failure
        rusqlite::Error::SqliteFailure(f, _) if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER => e.to_string(),
        rusqlite::Error::SqliteFailure(f, _) | rusqlite::Error::SqlInputError { error: f, .. } => format!("{e} (sqlite {})", f.extended_code),
        _ => e.to_string(),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}", db_text(.0))]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("invalid: {0}")]
    Invalid(String),
    #[error(transparent)]
    Modify(#[from] ModifyError),
    #[error("geometry: {0}")]
    Geom(String),
    /// The edit would degenerate the element (zero length, self-intersection); nothing was written.
    #[error("degenerate: {0}")]
    Degenerate(String),
    #[error("{kind} {id} is still referenced by {}", fmt_refs(.by))]
    Referenced {
        kind: &'static str,
        id: i64,
        by: Vec<(&'static str, i64)>,
    },
    #[error("opening is not inside its {kind} {host}")]
    OpeningOutsideHost { kind: &'static str, host: i64 },
    #[error("file schema version {found} is newer than supported {supported}")]
    NewerVersion { found: i64, supported: i64 },
    /// The edit would violate constraints; the text names them (conflict report).
    #[error("{0}")]
    Conflict(String),
    /// A sheet edit refused; the typed reason localizes without internal ids.
    #[error("{0}")]
    Sheet(sheets::SheetErr),
    /// A material, template or filter edit refused; the typed reason names the field.
    #[error("{0}")]
    Field(field_err::FieldErr),
    /// A staged Add refused; the typed reason localizes without internal text.
    #[error("{0}")]
    Stage(stage_err::StageErr),
    #[error("model file is damaged: {0}")]
    Corrupt(String),
    /// The element kind cannot do this operation; the text names the operation, kind and why.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A type value change reaches other elements: the caller asks "all or only this one as a
    /// new type" (`elem_api::Scope`).
    #[error("type '{name}' is used by {users} elements: change all of them or only this one as a new type")]
    SharedType { name: String, users: usize },
    /// A part size comes from a parameter formula: the caller asks "keep the formula and change
    /// the parameter, or replace it with a number" (`family_part::Driven`).
    #[error("{part}: the size is the formula '{formula}' of {}: change the parameter or replace it with a number", .params.join(", "))]
    DrivenPart { part: String, params: Vec<String>, formula: String },
    /// A part size changes through a type parameter: the caller asks "the same value on every
    /// type, only the current type, or only this one as a new type" (`family_part::PartScope`).
    #[error("{param} is a type parameter of {}: set the same value on every type, only on the current type, or on a new type for this one", .types.join(", "))]
    SharedParam { param: String, types: Vec<String>, users: usize },
    /// The work was stopped by its cancel token (`ddc_geom::cancel`); nothing was written.
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

fn fmt_refs(by: &[(&str, i64)]) -> String {
    let v: Vec<String> = by.iter().map(|(t, i)| format!("{t} {i}")).collect();
    v.join(", ")
}

/// A flag a loop can poll to learn that its result is no longer wanted.
pub type StopProbe = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

/// The model file. Every change writes an operation with inverse SQL commands, so it is undoable.
pub struct Model {
    pub(crate) group_guard: group_guard::Guard,
    /// Scan for infinite numbers deferred by a sealed file (`finite::sealed`). Before `db`:
    /// its reader closes first, so `db` is the last connection and takes the log with it.
    finite_bg: finite::Bg,
    /// [`Model::curtains_refigured`] of the model as opened: laying out every wall is asked once.
    curtains_old: std::sync::OnceLock<bool>,
    weighed: Option<old_figures::Weighed>,
    pub(crate) db: Connection,
    tracker: std::sync::Arc<std::sync::Mutex<changes::Tracker>>,
    /// Structural assembly for views (struct_ext), reset by any write.
    pub(crate) struct_cache: struct_ext::Cache,
    /// Cache of roof edge solids until the next file change.
    pub(crate) memo: roof_edge::Memo,
    /// Issues of the realism check until the next file change.
    pub(crate) judged: checks::realism::Judged,
    /// Reads of a window frame until the next write (`read_cached`).
    reads: read_cache::Reads,
    /// Formulas of the project parameters until the next write.
    formulas: params::Formulas,
    /// Index for partial recompute of derived tables (`regen`).
    pub(crate) regen: regen::Index,
    /// Rebar bars until the next file change.
    pub(crate) rebar_cache: rebar::Cache,
    /// Service connections and the whole network until the next file change.
    pub(crate) net_cache: mep::NetCache,
    /// Drawn plans, sections and elevations of the last model states.
    pub(crate) view_cache: views_kept::Kept,
    /// View graphics driven by the change journal: editing one element does not recompute all of them.
    pub(crate) paint_cache: view_gfx::PaintCache,
    /// Crowd level of plants last used (`components::plant_level`), the memory of its hysteresis.
    pub(crate) plant_rank: [std::sync::atomic::AtomicU8; 2],
    /// Asked by long loops (`apply_envelope_with`): `true` ends the work early with `Error::Cancelled`.
    stop: Option<StopProbe>,
    /// What the `filter:` load targets hit, as last resolved by the app; never stored.
    pub(crate) load_filters: std::cell::RefCell<LoadFilters>,
    /// The state of the model they were resolved for.
    pub(crate) load_filters_at: std::cell::Cell<Option<changes::ContentMark>>,
    floor_follow: FloorFollow,
    /// No depth row of a gone element is left from an earlier version, see `depth::prune`.
    depth_swept: bool,
    /// Walls the copies of late came without an attachment, see `take_let_go`.
    let_go: usize,
    /// Groups whose copies of late are loose elements, see `take_loose_groups`.
    loose_groups: Vec<String>,
    /// Groups a distribution put loose elements beside, see `take_loose_copies`.
    loose_copies: Vec<String>,
    /// Process-wide identity of this open document (`trial::next_serial`).
    pub(crate) serial: u64,
    /// Which parts the path check has cleared, and at which state of the model.
    pub(crate) swing_seen: family_motion::Seen,
    /// Gap rules met by the last copy, until the app takes them.
    pub(crate) gap_copy: gap_rule::GapCopy,
}

impl Drop for Model {
    /// SQLite rolls an open transaction back while it closes, after `rusqlite` has already
    /// freed the hooks: the rollback hook has to be gone before that.
    fn drop(&mut self) {
        let _ = self.db.rollback_hook(None::<fn()>);
    }
}

/// The schema of a project is whatever its file holds: it gets no more than plain SQL, and the
/// connection refuses statements that damage the database.
pub(crate) fn distrust_schema(db: &Connection) -> Result<(), Error> {
    use rusqlite::config::DbConfig;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    Ok(())
}

impl Model {
    pub fn open(path: &str) -> Result<Self, Error> {
        Self::open_with(path, true, false)
    }

    /// [`Self::open`] for a project of the user: a file this program wrote opens although it holds
    /// an infinite number, and [`Self::finite_problem`] names the element. Refusing it would lock
    /// away the work saved in it.
    pub(crate) fn open_ours(path: &str) -> Result<Self, Error> {
        Self::open_with(path, true, true)
    }

    /// Without the guard on bad numbers and the integrity check it sits in: only for the private
    /// copy that a repair works on (`repair`).
    pub(crate) fn open_unguarded(path: &str) -> Result<Self, Error> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        Self::adopt_conn(db, Some(path), true)
    }

    /// Own fresh copy of an already verified file (`PlanCopies::work`): skips the full `quick_check`,
    /// which takes minutes on a large file.
    pub fn open_copy(path: &str) -> Result<Self, Error> {
        Self::open_with(path, false, false)
    }

    fn open_with(path: &str, check: bool, ours: bool) -> Result<Self, Error> {
        // SQLite has no files in the page: a file of the page's store opens in memory
        #[cfg(target_arch = "wasm32")]
        if let Ok(b) = fs::read(path) {
            return Self::from_bytes(&b);
        }
        let db = Connection::open(path)?;
        // a worker connection (mesh cache) may hold the write lock for a batch: wait, not fail
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let on_disk = path != ":memory:" && !path.is_empty();
        let mut later = false;
        let mut known = None;
        if on_disk && check {
            // not a database or corrupt pages: a clear error before any writes
            file::quick(&db).map_err(|e| match e {
                Error::Db(d) => Error::Corrupt(d.to_string()),
                e => e,
            })?;
            // our own sealed file: the scan runs after the first frame (`finite_problem`)
            later = finite::sealed(&db) && cfg!(not(target_arch = "wasm32"));
            if !later {
                known = finite::first_non_finite(&db)?;
                if let Some((t, row)) = known.as_ref().filter(|_| !(ours && finite::own_project(&db))) {
                    return Err(Error::Corrupt(format!("non-finite number in {t}, row {row}")));
                }
            }
        }
        let mut m = Self::adopt_conn(db, on_disk.then_some(path), check)?;
        if let Some(at) = known {
            m.finite_bg = finite::Bg::found(at);
        }
        if later {
            // after the schema upgrade: the upgrade switches the journal mode and needs the file to itself
            match finite::spawn(path) {
                Some(bg) => m.finite_bg = bg,
                None => {
                    if let Some(at) = finite::first_non_finite(&m.db)? {
                        m.finite_bg = finite::Bg::found(at);
                    }
                }
            }
        }
        Ok(m)
    }

    /// The scan for infinite numbers that a sealed file defers (`finite.rs`) is still running.
    pub fn finite_pending(&self) -> bool {
        self.finite_bg.pending()
    }

    /// The element (table and id) with an infinite number; `None` while the scan runs, when the
    /// model is clean and once the numbers are repaired. Id 0: the scan could not run, with the reason.
    pub fn finite_problem(&self) -> Option<(String, i64)> {
        let mut at = self.finite_bg.problem()?;
        if at.1 != 0 && !finite::holds(&self.db, &at.0, at.1).unwrap_or(true) {
            let next = finite::first_non_finite(&self.db).ok().flatten();
            self.finite_bg.replace(next.clone());
            at = next?;
        }
        Some(if at.1 == 0 { at } else { finite::owner(&self.db, &at.0, at.1) })
    }

    /// `true` once, when the deferred scan has just ended with a problem: refresh the problems list.
    pub fn finite_news(&self) -> bool {
        self.finite_bg.news()
    }

    /// Waits for the deferred scan (tests, command line); the problem it found, if any.
    pub fn finite_wait(&self, limit: std::time::Duration) -> Option<(String, i64)> {
        self.finite_bg.wait(limit)
    }

    /// [`Model::from_bytes`] for a project to be edited: like [`probe_project`], it refuses a newer
    /// format whatever the file claims.
    pub fn project_from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let m = Self::from_bytes(bytes)?;
        let found = m.schema_version()?;
        if found > schema::VERSION {
            return Err(Error::NewerVersion { found, supported: schema::VERSION });
        }
        Ok(m)
    }

    /// A model held in memory from the bytes of a `.ddc` file (browser build: no file system).
    /// Same checks as `open`; the model is not tied to a path.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let corrupt = |e: Error| match e {
            // too little memory says nothing about the bytes
            Error::Db(d) if d.sqlite_error_code() != Some(rusqlite::ErrorCode::OutOfMemory) => {
                Error::Corrupt(d.to_string())
            }
            e => e,
        };
        if !bytes.starts_with(b"SQLite format 3\0") || bytes.len() < 100 {
            return Err(Error::Corrupt("not a model file".into()));
        }
        let mut buf = bytes.to_vec();
        // header bytes 18/19 = 2 mark a WAL file, which an in-memory database cannot open
        for b in &mut buf[18..20] {
            if *b == 2 {
                *b = 1;
            }
        }
        let mut db = Connection::open_in_memory()?;
        db.deserialize_read_exact(rusqlite::MAIN_DB, &buf[..], buf.len(), false)
            .map_err(|e| corrupt(e.into()))?;
        file::quick(&db).map_err(corrupt)?;
        let known = finite::first_non_finite(&db)?;
        if let Some((t, row)) = known.as_ref().filter(|_| !finite::own_project(&db)) {
            return Err(Error::Corrupt(format!("non-finite number in {t}, row {row}")));
        }
        let mut m = Self::adopt_conn(db, None, true)?;
        if let Some(at) = known {
            m.finite_bg = finite::Bg::found(at);
        }
        Ok(m)
    }

    /// The whole model as the bytes of a `.ddc` file (committed state; `from_bytes` reads it back).
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        // serialize needs a &mut connection; take it from an online in-memory copy
        let mut db = self.worker_copy()?.0;
        // the browser saves these bytes: marked as ours they open again whatever numbers they hold
        finite::stamp_writer(&db)?;
        Ok(db.serialize(rusqlite::MAIN_DB)?.to_vec())
    }

    /// The bytes of a project file someone keeps: `to_bytes` with the checksum and the seal a save
    /// to disk writes. Without them the file still carries the sum of an earlier save and
    /// [`verify_file`] calls it changed.
    pub fn to_file_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut db = self.worker_copy()?.0;
        file::stamp_checksum_db(&db)?;
        Ok(db.serialize(rusqlite::MAIN_DB)?.to_vec())
    }

    /// `f` over the bytes `to_bytes` gives, without the two copies in between (autosave of the page).
    /// Refused inside an open transaction: those bytes would be half an edit.
    pub fn with_file_bytes<R>(&mut self, f: impl FnOnce(&[u8]) -> R) -> Result<R, Error> {
        if !self.db.is_autocommit() {
            return Err(Error::Invalid("a write is open".into()));
        }
        if !finite::stamped(&self.db) {
            // a view-only model refuses the mark; its bytes are still the best copy there is
            let _ = finite::stamp_writer(&self.db);
        }
        Ok(f(&self.db.serialize(rusqlite::MAIN_DB)?))
    }

    /// View-only (browser on a tablet or phone): SQLite itself refuses every write
    /// (`PRAGMA query_only`), so no tool, script or AI step can change the model.
    pub fn set_query_only(&self, on: bool) -> Result<(), Error> {
        self.db.pragma_update(None, "query_only", on)?;
        Ok(())
    }

    pub fn query_only(&self) -> bool {
        self.db.pragma_query_value(None, "query_only", |r| r.get::<_, bool>(0)).unwrap_or(false)
    }

    /// Wraps an open connection (file or in-memory copy); `check` false keeps a copy row for row.
    pub(crate) fn adopt_conn(
        mut db: Connection,
        path: Option<&str>,
        check: bool,
    ) -> Result<Self, Error> {
        distrust_schema(&db)?;
        // the bundled SQLite has no math functions; the check queries use sqrt
        db.create_scalar_function(
            "sqrt",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(ctx.get::<Option<f64>>(0)?.filter(|x| *x >= 0.0).map(f64::sqrt)),
        )?;
        clock::install(&db, clock::Clock::default_for(path))?;
        access::install(&db)?;
        #[cfg(feature = "test-hooks")]
        db.trace_v2(rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT, Some(query_count::on_trace))?;
        materials::COPY_OPEN.with(|c| c.set(!check));
        let up = schema::upgrade(&mut db, path);
        materials::COPY_OPEN.with(|c| c.set(false));
        up?;
        let read_only = db.is_readonly(rusqlite::MAIN_DB)?;
        if check && !read_only {
            mesh_edit::drop_merged_quantities(&db)?;
        }
        if !read_only {
            // copies too: the copy of a project that cannot be written has the old volumes
            room_roof::renew_volumes(&db, false);
        }
        if let (Some(p), true) = (path, check) {
            stage::clean_stale_stages(p);
        }
        phases::track(&db)?;
        groups::pin_triggers(&db)?;
        mep::clash_track(&db)?;
        let tracker = changes::install(&mut db)?;
        let vacant = gid_gen::vacant_links(&db)?;
        if let Ok(mut t) = tracker.lock() {
            t.vacant = vacant;
        }
        let mut m = Self {
            db,
            tracker,
            struct_cache: Default::default(),
            memo: Default::default(),
            judged: Default::default(),
            reads: Default::default(),
            formulas: Default::default(),
            regen: Default::default(),
            rebar_cache: Default::default(),
            net_cache: Default::default(),
            view_cache: Default::default(),
            paint_cache: Default::default(),
            plant_rank: Default::default(),
            stop: None,
            group_guard: Default::default(),
            load_filters: Default::default(),
            load_filters_at: Default::default(),
            floor_follow: Default::default(),
            depth_swept: false,
            let_go: 0,
            loose_groups: vec![],
            loose_copies: vec![],
            serial: trial::next_serial(),
            finite_bg: Default::default(),
            curtains_old: Default::default(),
            weighed: None,
            swing_seen: Default::default(),
            gap_copy: Default::default(),
        };
        m.adopt_derived()?;
        // last: the triggers above are made on the table, not on the view that hides
        if check && read_only {
            mesh_edit::hide_merged_quantities(&m.db)?;
        }
        if read_only {
            room_roof::renew_volumes(&m.db, true);
        }
        Ok(m)
    }

    /// Lets the owner of this model end its long loops early (a session that was closed or a turn
    /// that was cancelled); the work already done is rolled back with its transaction.
    pub fn set_stop(&mut self, probe: Option<StopProbe>) {
        self.stop = probe;
    }

    /// Whether the owner asked to stop; cheap enough for a loop to ask every few steps.
    pub fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|f| f())
    }

    /// File format version (`meta.schema_version`).
    pub fn schema_version(&self) -> Result<i64, Error> {
        schema::stored_version(&self.db)?.ok_or_else(|| Error::Invalid("no schema_version".into()))
    }

    /// Counts the SQL of this model from now on, see [`sql_count`].
    #[cfg(feature = "sql-count")]
    pub fn count_sql(&mut self) -> Result<(), Error> {
        use rusqlite::trace::TraceEventCodes as T;
        self.db.trace_v2(T::SQLITE_TRACE_STMT | T::SQLITE_TRACE_PROFILE | T::SQLITE_TRACE_ROW, Some(sql_count::on_trace))?;
        Ok(())
    }

    /// Hands every statement of this model to `f`; `None` stops it. Tests only.
    #[cfg(feature = "sql-count")]
    pub fn trace_sql(&mut self, f: Option<fn(rusqlite::trace::TraceEvent<'_>)>) -> Result<(), Error> {
        self.db.trace_v2(rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT, f)?;
        Ok(())
    }

    /// Connection for arbitrary SQL queries over the data (write through model methods, otherwise there is no undo).
    pub fn sql(&self) -> &Connection {
        &self.db
    }
}
#[cfg(test)]
mod slab_follow_tests;
#[cfg(test)]
mod slab_dress_tests;

#[cfg(test)]
mod distrust_tests {
    use rusqlite::config::DbConfig;

    #[test]
    fn an_open_project_does_not_trust_its_schema() {
        let mut m = crate::Model::open(":memory:").unwrap();
        assert!(!m.db.db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA).unwrap());
        assert!(m.db.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE).unwrap());
        // the program's own triggers still run
        m.add_level("L1", 0.0).unwrap();
    }
}
