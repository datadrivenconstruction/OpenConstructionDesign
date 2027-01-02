// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sheets: paper format, frame and title block per standard profile, viewports with views
//! at scale. Line weights, text heights and sizes come from `data/drawing_standards.json`
//! by profile (iso, gost) and view scale. Output is vector PDF (our own writer) and DXF.

use std::collections::BTreeMap;

use ddc_model::{LineClass, PlanView, Side, TagCat, ViewPrim};
use serde_json::Value;

use crate::dxf;
use crate::pdf;

mod anno;
mod assembly;
mod family_sheet;
pub use family_sheet::{EXPLODE_FIELD, FAMILY_FIELD};
#[cfg(test)]
mod family_sheet_tests;
mod annot;
mod arrange;
mod declutter;
mod detail_hatch;
mod draw_std;
mod dset;
mod dset_area;
mod dset_audit;
mod dset_blocks;
mod dset_check;
mod dset_step;
pub use dset_step::{finish, paced, poll, Over};
pub(crate) use dset_step::{next_frame, pause};
mod dset_callout;
mod dset_content;
mod dset_count;
mod dset_country;
mod dset_cover;
mod dset_draft;
mod dset_notes;
#[cfg(test)]
mod dset_country_tests;
mod dset_rooms;
mod dset_services;
mod dset_tags;
mod doc_packs;
mod dwg_layers;
mod dwg_model;
#[doc(hidden)]
pub mod dset_fixture;
#[doc(hidden)]
pub mod dset_samples;
#[cfg(test)]
mod assembly_tests;
#[cfg(test)]
mod dset_docs_tests;
#[cfg(test)]
mod dset_permit_tests;
#[cfg(test)]
mod dset_tests;
#[cfg(test)]
mod stop_tests;
#[cfg(test)]
mod dset_hand_tests;
#[cfg(test)]
mod tag_frame_tests;
mod output;
pub mod pictures;
pub mod table_pdf;
mod pens;
mod place;
mod report;
mod report_docx;
mod report_odt;
mod report_facts;
mod report_pics;
#[cfg(test)]
mod report_tests;
#[cfg(test)]
mod report_odt_tests;
#[cfg(test)]
mod doc_packs_tests;
#[cfg(test)]
mod pens_tests;
mod set;
mod links;
mod line_roles;
mod stamp_tpl;
#[cfg(test)]
mod stamp_tpl_tests;
mod table;
mod unfilled;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_output;
#[cfg(test)]
mod tests_area_plan;
mod mark_room;
mod mask;
mod view_level;
mod view_part;
#[cfg(test)]
mod arc_tests;
mod view_style;

pub use anno::{anno_fmt, view_anno_fmt, AnnoFmt};
pub use annot::{place_figures, text_width, Figure};
pub use arrange::{area_of, arrange, arrange_level, fits, free_spot, placed_foot, table_on, table_size, view_foot, view_zero, Page, drawn_box, split_over};
pub use view_level::Zero;
pub use dset::building_crop;
pub use dset::{
    add_default_views, compass_keys, flow_tables, footprint, levels_without_plan, mark_box, mark_prefix, pack_views, page_key, page_table,
    plan_drawing_set, plan_drawing_set_stepped, section_through, tag_levels,
    left_out, not_enlarged, scope_of, set_levels, DsetOptions, Foot, Part, Planned, Region, Stage, DISCIPLINES, SCHEDULES,
};
pub use dset_audit::{audit_set, audit_tables, loose_axes, AuditReport, Finding, FINDINGS};
pub use dset_callout::Callout;
pub use links::{SetIndex, SheetLink};
pub use dset_blocks::{opening_types, OpeningType, BLOCKS as SET_BLOCKS, OPENING_TYPES, TOTAL as TOTAL_KEY};
pub use assembly::{
    assembly_key, family_keys, make_assembly_sheet, parse_assembly_key, plan_assembly, AssemblyIso, AssemblyOptions, AssemblyPlan, PARTS as ASSEMBLY_PARTS,
};
pub use dset_content::{member_types, Content, MemberType};
pub use dset_count::{counting, views_measured, Counter, Tell};
pub use dset_country::North;
pub use draw_std::{
    dash_for, dash_runs, profile_of_country, profiles as graphic_standards, screen_width, title_standard, DashRun, DrawStd, HATCH_GREY,
    STD_PREFIX,
};
pub use dset_area::{din277 as din277_table, scheme as scheme_table, scheme_tables, AREA_PLAN};
pub use dwg_layers::{dwg_layers, layer_cat, save_dwg_layers, LayerFileError, LayerIssue, LayerRow, LayerTable, LAYER_CATS, LAYER_FILE_MAX, LAYER_NAME_MAX, LAYER_WEIGHT_MAX};
pub use dwg_model::{drawings_left_out, model_to_dwg, model_to_dwg_in, DwgBuild, DwgFile, Words, INCOMPLETE, NO_SHEET};
pub use dset_check::{check_set, DsetReport};
pub use output::{
    hatch_rule, project_cells, stamp_cells, stamp_from_project, today_local, view_reference, StampCell, LEGENDS,
    LEGEND_LINES, LEGEND_MATERIALS, LEGEND_WALL_TYPES, SHEET_LIST,
};
pub use pens::{
    check_pens_name, delete_pen_set, free_name, from_json as pen_set_from_json, from_template as pen_set_from_template,
    import_pen_set, pen_set, pen_sets, put_pen_set, save_pen_set, select_pen_set, sheet_pens,
    to_json as pen_set_json, to_template as pen_set_template, validate as validate_pen_set, PenIssue, PenRow, PenSet,
    NAME_MAX as PEN_NAME_MAX, PEN_KIND, ROWS_MAX as PEN_ROWS_MAX, SCALE_LIMITS as PEN_SCALE_LIMITS, TEXT_COLS as PEN_TEXT_COLS,
    TEXT_MM as PEN_TEXT_MM, TEMPLATE_MAX_BYTES as PEN_TEMPLATE_MAX_BYTES, WEIGHT_COLS as PEN_WEIGHT_COLS, WEIGHT_MM as PEN_WEIGHT_MM,
};
pub use set::{
    compose_sheet, effective_crop, export_sheets_pdf, extent, file_name, markup_overlay, placed_crop, print_composed, print_page,
    print_sheet, sheet_size, to_pdf, MarkupOverlay, MARKUP_LAYER,
    unique_name, view_drawing, Composed, Ctx, Placed, PlacedKind, PlanMarks, SheetRefs, Unbuilt,
    POCHE_FROM,
};
pub use stamp_tpl::{
    apply_stamp_edit, catalog_word, drawing_set_template, is_profile, issues_text, known_fields, plan_stamp_edit,
    sheet_stamp_cells, sheet_template, stamp_marks, template, template_names, templates, CellSource, OwnStamp, SheetScope,
    StampChange, StampEdit, StampFail, StampIssue, StampTemplate, TplCell, MAX_CELLS, MAX_ROWS, MAX_SIDE,
    SHEET_FIELDS, STAMP_TEMPLATE_FIELD,
};
pub use report_docx::{documents_docx, documents_docx_ctl};
pub use doc_packs::{apply_doc_pack, doc_pack_texts, doc_packs, PackInfo};
pub use report_odt::{documents_odt, documents_odt_ctl};
pub use report_pics::pictures_drawn_here;
pub use report::{
    all_sections, check_texts, document, document_pages, document_plan, document_title, documents, documents_pdf, documents_pdf_ctl,
    note_seen, Document, Fact, BRIEF, DESCRIPTION, DOCUMENTS, DOC_PREFIX, KINDS, REGISTER, ROOM_BOOK, SPECIFICATION, TECHNICAL,
};
pub use place::{viewport_reach, CentreRange, Reach, SheetArea};
pub use table::{plan_columns, split_rows, Plan, Room, Swatch, Table};
pub use view_style::ViewStyle;

const DATA: &str = include_str!("../../data/drawing_standards.json");

/// Sheet layers (identical in PDF and DXF).
pub const LAYERS: [&str; 16] = [
    "Frame",
    "Stamp",
    "Cut",
    "Hatch",
    "Openings",
    "Tags",
    "Dims",
    "Grid",
    "Titles",
    "Projection",
    "Beyond",
    "Levels",
    "Schedules",
    "Detail",
    "Notes",
    "Unbuilt",
];
const FRAME: usize = 0;
const STAMP: usize = 1;
const CUT: usize = 2;
/// Up to this scale a plan names its doors and windows, sizes its rooms and words them in full.
const TAGGED_TO: f64 = 200.0;
/// How far about its room point a room name of a plan may move off a stair, mm across.
const ROOM_REACH: f64 = 60.0;
/// CAD colour index of hatching: grey, as [`draw_std::HATCH_GREY`] prints.
const HATCH_ACI: i32 = 8;
/// Layer index of section hatching.
pub const HATCH: usize = 3;
const OPEN: usize = 4;
const TAGS: usize = 5;
const DIMS: usize = 6;
const GRID: usize = 7;
const TITLES: usize = 8;
const PROJ: usize = 9;
const BEYOND: usize = 10;
const LEVELS: usize = 11;
const SCHED: usize = 12;
const DETAIL: usize = 13;
const NOTES: usize = 14;
/// Stand-ins of stairs and ramps that cannot be built.
const UNBUILT: usize = 15;

#[derive(Debug, Clone, PartialEq)]
pub struct SheetError(pub String);

impl std::fmt::Display for SheetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "sheet: {}", self.0)
    }
}
impl std::error::Error for SheetError {}

fn err<T>(m: impl Into<String>) -> Result<T, SheetError> {
    Err(SheetError(m.into()))
}

/// Default legend: top-left corner of the frame with a 5 mm inset, sheet mm.
pub fn legend_default_pos(
    paper: &str,
    landscape: bool,
    standard: &str,
) -> Result<(f64, f64), SheetError> {
    let (_, h) = paper_size(paper, landscape)?;
    let d = data();
    let fr = &d["standards"][standard]["frame"];
    Ok((num(fr, "left") + 5.0, h - num(fr, "top") - 5.0))
}

/// Parsed data file: one per process, read for every legend row.
fn data() -> &'static Value {
    static PARSED: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    PARSED.get_or_init(|| serde_json::from_str(DATA).expect("drawing_standards.json is valid"))
}

fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// A word of the standard's data (title block label, north letter) in the document language:
/// catalog key `sheets.std.<standard>.<name>`; without a catalog or a key, the data's own text.
pub(crate) fn std_word(
    words: Option<&dyn Fn(&str) -> String>,
    standard: &str,
    name: &str,
    own: &str,
) -> String {
    // a standard whose words are part of it keeps them in every language
    if data()["standards"][standard]["fixed_words"].as_bool() == Some(true) {
        return own.to_string();
    }
    let key = format!("sheets.std.{standard}.{name}");
    match words.map(|w| w(&key)) {
        Some(s) if !s.is_empty() && s != key => s,
        _ => own.to_string(),
    }
}

/// Sheet size in mm (width, height); `landscape` — long side horizontal.
pub fn paper_size(name: &str, landscape: bool) -> Result<(f64, f64), SheetError> {
    let d = data();
    let Some(p) = d["papers"].get(name).and_then(Value::as_array) else {
        return err(format!("unknown paper '{name}'"));
    };
    let (a, b) = (p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0));
    let (s, l) = (a.min(b), a.max(b));
    Ok(if landscape { (l, s) } else { (s, l) })
}

/// Format and profile names from the data file.
pub fn papers() -> Vec<String> {
    data()["papers"]
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}
pub fn standards() -> Vec<String> {
    data()["standards"]
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

/// Line weights (paper mm) and text heights for a scale.
#[derive(Clone, Debug, PartialEq)]
pub struct Weights {
    pub cut: f64,
    pub outline: f64,
    pub thin: f64,
    pub hatch: f64,
    pub dim: f64,
    pub tag: f64,
    pub dim_text: f64,
    pub grid_text: f64,
}

/// Standard profile; the scale row is selected by denominator `1:denom`.
pub fn weights(standard: &str, denom: f64) -> Result<Weights, SheetError> {
    pen_weights(None, standard, denom)
}

/// Every sheet weight is looked up here: the row for `1:denom` of the sheet's own pen set when
/// it has one, else of its standard profile.
pub fn pen_weights(pens: Option<&PenSet>, standard: &str, denom: f64) -> Result<Weights, SheetError> {
    if let Some(w) = pens.and_then(|p| p.weights(denom)) {
        return Ok(line_roles::for_scale(w.clone(), pens, denom));
    }
    let d = data();
    let Some(st) = d["standards"].get(standard) else {
        return err(format!("unknown standard '{standard}'"));
    };
    let rows = st["scales"].as_array().cloned().unwrap_or_default();
    let Some(r) = rows.iter().find(|r| denom <= num(r, "max")) else {
        return err("no scale row");
    };
    Ok(line_roles::for_scale(Weights::of_row(r), None, denom))
}

/// The tallest text any standard sets in a tag at 1:`denom`: room kept for it does for them all.
fn tag_h(denom: f64) -> f64 {
    standards().iter().filter_map(|s| weights(s, denom).ok()).map(|w| w.tag).fold(0.0, f64::max)
}

/// Project field (`project_info` prop) holding the display units: `metric` or `imperial`.
pub const DISPLAY_UNITS_FIELD: &str = "display_units";

/// Architectural scales as inch per foot: (denominator, caption).
const ARCH_SCALES: [(f64, &str); 12] = [
    (4.0, "3\" = 1'-0\""),
    (8.0, "1 1/2\" = 1'-0\""),
    (12.0, "1\" = 1'-0\""),
    (16.0, "3/4\" = 1'-0\""),
    (24.0, "1/2\" = 1'-0\""),
    (32.0, "3/8\" = 1'-0\""),
    (48.0, "1/4\" = 1'-0\""),
    (64.0, "3/16\" = 1'-0\""),
    (96.0, "1/8\" = 1'-0\""),
    (128.0, "3/32\" = 1'-0\""),
    (192.0, "1/16\" = 1'-0\""),
    (384.0, "1/32\" = 1'-0\""),
];

/// A drawing scale as the sheet prints it: `1:100`; in feet and inches the architect's
/// `1/8" = 1'-0"` for the standard scales and the engineer's `1" = 20'` for a whole number of
/// feet to the inch (240 is 1" = 20'); any other denominator stays `1:N`.
pub fn scale_text(scale: f64, units: LengthUnits) -> String {
    if units == LengthUnits::Imperial && scale > 0.0 {
        let near = |a: f64, b: f64| (a - b).abs() <= b * 0.005;
        if let Some((_, t)) = ARCH_SCALES.iter().find(|(n, _)| near(scale, *n)) {
            return (*t).to_string();
        }
        let feet = scale / 12.0;
        if feet >= 10.0 && (feet - feet.round()).abs() < 1e-6 {
            return format!("1\" = {}'", feet.round() as i64);
        }
    }
    format!("1:{scale}")
}

/// Project dimension caption units: metric — mm, imperial — feet-inches (1/8").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LengthUnits {
    #[default]
    Metric,
    Imperial,
}

/// Text of a saved measurement on a sheet: the number in sheet units, or the reason when it has
/// none (an orphan keeps its last number, marked with the reason).
pub fn measure_text(value: Option<f64>, unit: &str, reason: &str, u: LengthUnits) -> String {
    let n = value.map(|v| match unit {
        "m" => format_length(v, u),
        "m2" => format!("{v:.2} m2"),
        "m3" => format!("{v:.2} m3"),
        "deg" => format!("{v:.1} deg"),
        _ => format!("{v:.1} %"),
    });
    match (n, reason.is_empty()) {
        (Some(n), true) => n,
        (Some(n), false) => format!("{n} ({reason})"),
        (None, _) => format!("n/a: {reason}"),
    }
}

/// "fixed point" in the sheet's document language.
fn fixed_word(words: Option<&dyn Fn(&str) -> String>) -> String {
    const KEY: &str = "io.w.fixed_point";
    words
        .map(|w| w(KEY))
        .filter(|s| !s.is_empty() && s != KEY)
        .unwrap_or_else(|| crate::words::text("en", KEY))
}

/// The sheet text of a saved measurement, marked when it does not follow the elements.
pub fn measure_label(value: Option<f64>, unit: &str, reason: &str, follows: bool, u: LengthUnits, mark: &str) -> String {
    let s = measure_text(value, unit, reason, u);
    if follows {
        s
    } else {
        format!("{s} ({mark})")
    }
}

/// Caption for a model length (m) in project units.
pub fn format_length(m: f64, u: LengthUnits) -> String {
    match u {
        LengthUnits::Metric => format!("{:.0}", m * 1000.0),
        LengthUnits::Imperial => ddc_model::feet_inches(m),
    }
}

/// Paper length, mm, of a model segment of `m` metres at scale 1:`scale`.
pub fn paper_mm(m: f64, scale: f64) -> f64 {
    m * 1000.0 / scale
}

/// Fits a field value into width `avail`: first reduces height down to `min_h`, then truncates with "…".
fn fit_text(s: &str, h: f64, min_h: f64, avail: f64) -> (f64, String) {
    // a cell draws one line: a value of several lines is written in one
    let one;
    let s = if s.contains(['\n', '\r']) {
        one = s.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", ");
        one.as_str()
    } else {
        s
    };
    // a text shrunk to exactly `avail` measures a rounding error more
    let room = avail + 1e-6;
    if s.is_empty() || text_w(s, h) <= room {
        return (h, s.to_string());
    }
    let min_h = min_h.min(h).max(0.0);
    let h2 = (h * avail / text_w(s, h)).max(min_h);
    if text_w(s, h2) <= room || h2 <= 0.0 {
        return (h2, s.to_string());
    }
    let mut cut = String::new();
    for c in s.chars() {
        cut.push(c);
        if text_w(&format!("{}…", cut.trim_end()), h2) > room {
            cut.pop();
            break;
        }
    }
    (h2, format!("{}…", cut.trim_end()))
}

pub struct Viewport<'a> {
    pub view: &'a PlanView,
    /// Scale denominator: 50 → 1:50.
    pub scale: f64,
    /// [x, y, w, h] on the sheet, mm; None — the sheet area above the title block.
    pub rect: Option<[f64; 4]>,
    pub title: String,
}

pub struct SheetSpec<'a> {
    pub paper: String,
    pub landscape: bool,
    pub standard: String,
    /// The sheet's own pen set; None: the standard profile's weights.
    pub pens: Option<&'a PenSet>,
    /// Title block fields (keys are the profile cells' `field`). `scale` defaults to the first view's.
    pub fields: BTreeMap<String, String>,
    pub viewports: Vec<Viewport<'a>>,
    pub units: LengthUnits,
    /// Area unit in the sheet's language; None: the standard's own.
    pub area_unit: Option<String>,
    /// Company logo for the title block cell of the owner (`legal_owner`, `organization`).
    pub logo: Option<crate::logo::Logo>,
    /// Catalog of the document language for the standard's words; None: the data's own.
    pub words: Option<&'a dyn Fn(&str) -> String>,
}

/// Logo placed on the sheet: `rect` is [x, y, w, h] in sheet mm.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetLogo {
    pub rect: [f64; 4],
    pub image: std::sync::Arc<pdf::PdfImage>,
}

/// Title block cells that hold the logo, by the profile's `field`.
const LOGO_FIELDS: [&str; 2] = ["legal_owner", "organization"];

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Line {
        pts: Vec<[f64; 2]>,
        closed: bool,
        weight: f64,
        /// Colour from the view graphics; None — black.
        rgb: Option<[u8; 3]>,
        layer: usize,
    },
    Text {
        pos: [f64; 2],
        h: f64,
        rot: f64,
        s: String,
        /// Colour from a dimension style; None: black.
        rgb: Option<[u8; 3]>,
        layer: usize,
    },
    /// A circular arc, counter-clockwise from `a0` to `a1` degrees (`a1 > a0`).
    Arc {
        c: [f64; 2],
        r: f64,
        a0: f64,
        a1: f64,
        weight: f64,
        rgb: Option<[u8; 3]>,
        layer: usize,
    },
    /// Solid fill (even-odd): the first ring is the outline, the rest are holes; `gray` 0 — black.
    Fill {
        rings: Vec<Vec<[f64; 2]>>,
        gray: u8,
        /// Colour from the view graphics instead of `gray`.
        rgb: Option<[u8; 3]>,
        layer: usize,
    },
}

impl Mark {
    /// Arc mark through the piece `a`→`b` with `bulge` = tan(sweep / 4), counter-clockwise
    /// positive; None for a straight piece.
    pub fn arc_bulge(a: [f64; 2], b: [f64; 2], bulge: f64, weight: f64, layer: usize) -> Option<Mark> {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.hypot(dy);
        if bulge == 0.0 || !bulge.is_finite() || l <= 0.0 {
            return None;
        }
        let t = 4.0 * bulge.atan();
        let r = l / (2.0 * (t / 2.0).sin().abs());
        let h = l / (2.0 * (t / 2.0).tan());
        let c = [(a[0] + b[0]) / 2.0 - dy / l * h, (a[1] + b[1]) / 2.0 + dx / l * h];
        let ang = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees();
        // counter-clockwise from the start of a ccw arc, from the end of a cw one
        let (s, e) = if t > 0.0 { (ang(a), ang(b)) } else { (ang(b), ang(a)) };
        let e = if e <= s { e + 360.0 } else { e };
        Some(Mark::Arc { c, r, a0: s, a1: e, weight, rgb: None, layer })
    }
    /// The mark itself, an arc as a line through its points (`chord` mm), for screens that
    /// draw straight strokes only.
    pub fn flat(&self, chord: f64) -> Mark {
        match self {
            Mark::Arc { weight, rgb, layer, .. } => Mark::Line {
                pts: self.stroke_points(chord),
                closed: false,
                weight: *weight,
                rgb: *rgb,
                layer: *layer,
            },
            m => m.clone(),
        }
    }
    /// The points of a line mark, or of an arc flattened to `chord` mm.
    pub fn stroke_points(&self, chord: f64) -> Vec<[f64; 2]> {
        match self {
            Mark::Line { pts, .. } => pts.clone(),
            Mark::Arc { c, r, a0, a1, .. } => pdf::arc_points(*c, *r, *a0, *a1, chord),
            _ => vec![],
        }
    }
}

/// The way out of the building for a dimension between `pa` and `pb` (paper) on its `side`:
/// square to the measured line.
fn facing(side: Side, pa: [f64; 2], pb: [f64; 2]) -> [f64; 2] {
    let n = match side {
        Side::South => [0.0, -1.0],
        Side::North => [0.0, 1.0],
        Side::West => [-1.0, 0.0],
        Side::East => [1.0, 0.0],
    };
    let u = [pb[0] - pa[0], pb[1] - pa[1]];
    let l = u[0].hypot(u[1]);
    if l < 1e-9 || (u[0] * n[0] + u[1] * n[1]).abs() < 1e-6 * l {
        return n;
    }
    let s = [-u[1] / l, u[0] / l];
    let k = if s[0] * n[0] + s[1] * n[1] < 0.0 { -1.0 } else { 1.0 };
    [s[0] * k, s[1] * k]
}

/// The outermost implicit dimension chain of each side: the way out there and how far along it
/// the chain stands on paper.
fn outer_chains(prims: &[ViewPrim], tf: &impl Fn((f64, f64)) -> [f64; 2], first: f64, step: f64) -> [Option<([f64; 2], f64)>; 4] {
    let mut out = [None; 4];
    for p in prims {
        let ViewPrim::Dim { side, chain, a, b, .. } = p else { continue };
        if *chain >= ddc_model::INNER_CHAIN {
            continue;
        }
        let (q, o) = (tf(*a), first + *chain as f64 * step);
        let n = facing(*side, q, tf(*b));
        let at = q[0] * n[0] + q[1] * n[1] + o;
        let e = out[*side as usize].get_or_insert((n, at));
        if at > e.1 {
            *e = (n, at);
        }
    }
    out
}

/// How far out the first chain of a title block standard stands and the step to the next one, mm.
pub fn dim_rows(standard: &str) -> (f64, f64) {
    let all = &data()["standards"];
    chain_rows(&all.get(standard).unwrap_or(&all["iso"])["dim"], None)
}

/// How far out the first implicit chain stands and the step to the next one, mm: as the standard
/// says, wider for the figures of `style` that need it.
pub(super) fn chain_rows(dim: &Value, style: Option<&ddc_model::DimStyle>) -> (f64, f64) {
    let need = style.map_or(0.0, |s| s.height_mm + s.text_gap_mm + 2.0);
    (num(dim, "first").max(need), num(dim, "step").max(need))
}

/// End `p` of an axis running from `q`, moved on along the axis until it is `gap` outside the
/// chains of the side it points to; an axis askew to them, or a side without chains, keeps its end.
fn past_chains(p: [f64; 2], q: [f64; 2], chains: &[Option<([f64; 2], f64)>; 4], gap: f64) -> [f64; 2] {
    let d = [p[0] - q[0], p[1] - q[1]];
    let l = d[0].hypot(d[1]);
    if l < 1e-9 {
        return p;
    }
    let on = |n: &[f64; 2]| (d[0] * n[0] + d[1] * n[1]) / l > 1.0 - 1e-6;
    let short = chains.iter().flatten().find(|(n, _)| on(n)).map(|(n, at)| (n, at + gap - p[0] * n[0] - p[1] * n[1]));
    match short {
        Some((n, by)) if by > 0.0 => [p[0] + n[0] * by, p[1] + n[1] * by],
        _ => p,
    }
}

/// A finished sheet: marks in sheet mm; `vp` — viewport index (None — frame/title block).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetDrawing {
    pub width: f64,
    pub height: f64,
    pub marks: Vec<(Option<usize>, Mark)>,
    /// For each view: sheet point (mm), model point (m), model metres per sheet mm.
    pub transforms: Vec<([f64; 2], [f64; 2], f64)>,
    /// Logo in the title block, if the sheet has one.
    pub logo: Option<SheetLogo>,
    /// References to other sheets, for the links of a PDF.
    pub links: Vec<SheetLink>,
}

/// Rounds sheet coordinates to 1e-6 mm: output does not depend on noise in the last bits.
/// Solid fill → HATCH SOLID: rings are polyline boundaries, even-odd rule (style 0).
fn solid_hatch(
    rings: &[Vec<[f64; 2]>],
    rgb: [u8; 3],
    layer: &str,
    f: &dyn Fn([f64; 2]) -> [f64; 2],
) -> dxf::Entity {
    let p = |c: i32, v: String| dxf::Pair::new(c, v);
    let n = |c: i32, v: f64| dxf::Pair::new(c, format!("{v}"));
    let mut out = vec![
        p(0, "HATCH".into()),
        p(100, "AcDbEntity".into()),
        p(8, layer.into()),
    ];
    if rgb != [0, 0, 0] {
        out.push(p(420, true_color(rgb).to_string()));
    }
    out.extend([
        p(100, "AcDbHatch".into()),
        n(10, 0.0),
        n(20, 0.0),
        n(30, 0.0),
        n(210, 0.0),
        n(220, 0.0),
        n(230, 1.0),
        p(2, "SOLID".into()),
        p(70, "1".into()),
        p(71, "0".into()),
        p(91, rings.len().to_string()),
    ]);
    for (k, r) in rings.iter().enumerate() {
        // 2 — polyline boundary, +1 — outer (first ring)
        out.push(p(92, if k == 0 { "3" } else { "2" }.into()));
        out.extend([
            p(72, "0".into()),
            p(73, "1".into()),
            p(93, r.len().to_string()),
        ]);
        for &v in r {
            let q = f(v);
            out.extend([n(10, r6(q[0])), n(20, r6(q[1]))]);
        }
        out.push(p(97, "0".into()));
    }
    out.extend([p(75, "0".into()), p(76, "1".into()), p(98, "0".into())]);
    dxf::Entity::Unknown(out)
}

/// Gives the marks one colour.
fn ink(marks: &mut [(Option<usize>, Mark)], c: [u8; 3]) {
    for (_, m) in marks {
        match m {
            Mark::Line { rgb, .. } | Mark::Arc { rgb, .. } | Mark::Fill { rgb, .. } | Mark::Text { rgb, .. } => *rgb = Some(c),
        }
    }
}

fn true_color(c: [u8; 3]) -> i32 {
    (i32::from(c[0]) << 16) | (i32::from(c[1]) << 8) | i32::from(c[2])
}

fn r6(v: f64) -> f64 {
    let x = (v * 1e6).round() / 1e6;
    if x == 0.0 {
        0.0
    } else {
        x
    }
}

struct Pen<'a> {
    out: &'a mut Vec<(Option<usize>, Mark)>,
    vp: Option<usize>,
}

impl Pen<'_> {
    /// A closed outline; runs of its vertices on one circle (a tessellated bore, column or
    /// curved wall) are drawn as true arcs, so CAD and print get the exact curve.
    fn outline(&mut self, ring: Vec<[f64; 2]>, weight: f64, layer: usize) {
        let pts: Vec<ddc_geom::V2> = ring.iter().map(|p| ddc_geom::v2(p[0], p[1])).collect();
        let l = ddc_geom::cut_curve::recover_arcs(&pts, 1e-4);
        if l.arcs().next().is_none() {
            return self.line(ring, true, weight, layer);
        }
        for p in &l.pieces {
            let (a, b) = ([p.a.x, p.a.y], [p.b.x, p.b.y]);
            match Mark::arc_bulge(a, b, p.bulge, weight, layer) {
                Some(m) => self.out.push((self.vp, m)),
                None => self.line(vec![a, b], false, weight, layer),
            }
        }
    }
    fn line(&mut self, pts: Vec<[f64; 2]>, closed: bool, weight: f64, layer: usize) {
        let pts = pts.into_iter().map(|p| [r6(p[0]), r6(p[1])]).collect();
        self.out.push((
            self.vp,
            Mark::Line {
                pts,
                closed,
                weight,
                rgb: None,
                layer,
            },
        ));
    }
    fn text(&mut self, pos: [f64; 2], h: f64, rot: f64, s: &str, layer: usize) {
        if s.is_empty() {
            return;
        }
        self.out.push((
            self.vp,
            Mark::Text {
                pos: [r6(pos[0]), r6(pos[1])],
                h,
                rot,
                s: s.to_string(),
                rgb: None,
                layer,
            },
        ));
    }
    fn fill(&mut self, rings: Vec<Vec<[f64; 2]>>, gray: u8, layer: usize) {
        let rings = rings
            .into_iter()
            .map(|r| r.into_iter().map(|p| [r6(p[0]), r6(p[1])]).collect())
            .collect();
        self.out.push((
            self.vp,
            Mark::Fill {
                rings,
                gray,
                rgb: None,
                layer,
            },
        ));
    }
    /// A colour fill; `gray` is its lightness for a black-and-white print.
    fn fill_rgb(&mut self, rings: Vec<Vec<[f64; 2]>>, rgb: [u8; 3], layer: usize) {
        let gray = ((u32::from(rgb[0]) * 299 + u32::from(rgb[1]) * 587 + u32::from(rgb[2]) * 114) / 1000) as u8;
        self.fill(rings, gray, layer);
        if let Some((_, Mark::Fill { rgb: c, .. })) = self.out.last_mut() {
            *c = Some(rgb);
        }
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, weight: f64, layer: usize) {
        self.line(
            vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            true,
            weight,
            layer,
        );
    }
}

fn text_w(s: &str, h: f64) -> f64 {
    text_width(s, h)
}

/// Lines of a tag as a sheet shows it: a room's number and name over its area; a door or
/// window mark ("?" when it has none).
/// Lines of a tag; a room's floor finish only when `finish` (the scale allows it).
/// A tag with a type shows the lines of its type at every scale.
pub(super) fn tag_lines(tag: &ddc_model::Tag, unit: &str, sep: &str, finish: bool) -> Vec<String> {
    if let Some(l) = tag.text.typed_lines(&ddc_model::TagFmt::of_area_unit(unit, sep)) {
        return l;
    }
    let mark = if tag.text.mark.trim().is_empty() {
        "?"
    } else {
        tag.text.mark.as_str()
    };
    let mut lines = vec![];
    if tag.cat == TagCat::Room {
        lines.push(format!("{mark} {}", tag.text.name).trim().to_string());
        if let Some(a) = tag.text.area {
            lines.push(area_text(a, unit, sep));
        }
        if let (true, Some(f)) = (finish, tag.text.finish.as_deref().filter(|f| !f.is_empty())) {
            lines.push(f.to_string());
        }
    } else {
        lines.push(mark.to_string());
    }
    lines
}

/// Text height of a tag on paper: its type's text style, else that of the sheet's standard.
pub(super) fn tag_th(tag: &ddc_model::Tag, th: f64) -> f64 {
    tag.text.height_mm.filter(|h| *h > 0.0).unwrap_or(th)
}

/// Half width and half height of a tag's frame about its head, mm; a window frame reaches
/// `0.6 * half height` further on each side.
fn v(p: [f64; 2]) -> ddc_geom::V2 {
    ddc_geom::v2(p[0], p[1])
}

/// `q` turned counter-clockwise by `angle` about `c` (sheet mm).
pub(super) fn turn_pt(c: [f64; 2], angle: f64, q: [f64; 2]) -> [f64; 2] {
    let t = ddc_geom::turned_box::turn(v(c), angle, v(q));
    [t.x, t.y]
}

/// Start (baseline, left) of text line `i` of `n`, width `w`, height `th`, of a tag at `c` whose
/// frame and lines are turned by `angle` about `c`.
pub(super) fn tag_line_at(c: [f64; 2], th: f64, w: f64, i: usize, n: usize, angle: f64) -> [f64; 2] {
    let y = c[1] + (n as f64 - 1.0) * th * 0.8 - i as f64 * th * 1.6 - th * 0.4;
    turn_pt(c, angle, [c[0] - w / 2.0, y])
}

/// The boxes of the words of the view drawn from mark `first` on.
fn words_of<'a>(pen: &'a Pen, first: usize) -> impl Iterator<Item = [f64; 4]> + 'a {
    pen.out[first..].iter().filter_map(|(_, m)| match m {
        Mark::Text { pos, h, rot, s, .. } => Some(annot::text_rect(*pos, *h, *rot, s)),
        _ => None,
    })
}

pub(super) fn tag_half(cat: TagCat, lines: &[String], th: f64) -> (f64, f64) {
    let tw = lines.iter().map(|l| text_w(l, th)).fold(0.0, f64::max);
    if cat == TagCat::Room {
        // no frame: the letters with their descenders
        return (tw / 2.0 + th * 0.15, (lines.len() as f64 - 1.0) * th * 0.8 + th * 0.65);
    }
    (tw / 2.0 + th * 0.45, lines.len() as f64 * th * 0.8 + th * 0.25)
}

/// The upright box about a frame of half size `h` at `c`, turned by `angle` radians.
pub(super) fn turned_frame(c: [f64; 2], h: (f64, f64), angle: f64) -> [f64; 4] {
    let (sn, cs) = angle.sin_cos();
    let (bx, by) = (h.0 * cs.abs() + h.1 * sn.abs(), h.0 * sn.abs() + h.1 * cs.abs());
    [c[0] - bx, c[1] - by, c[0] + bx, c[1] + by]
}

/// The area unit of imperial sheets.
pub(super) const SQ_FT: &str = "ft\u{b2}";

/// A floor area, m², written in `unit`: square feet or the standard's square metres.
fn area_text(m2: f64, unit: &str, sep: &str) -> String {
    let v = if unit == SQ_FT { m2 / (0.3048 * 0.3048) } else { m2 };
    format!("{} {unit}", fmt_num(v, 2, sep))
}

fn fmt_num(v: f64, decimals: usize, sep: &str) -> String {
    let s = format!("{v:.decimals$}");
    if sep == "." {
        s
    } else {
        s.replace('.', sep)
    }
}

/// Hatch segments of a polygon: parallel lines at angle `deg` with spacing `step`,
/// inside by the even-odd rule of edge crossings.
/// Hatching of a region with several contours (even-odd: holes are not hatched).
fn hatch_rings(rings: &[Vec<[f64; 2]>], deg: f64, step: f64) -> Vec<[[f64; 2]; 2]> {
    let (s, c) = deg.to_radians().sin_cos();
    // u — along the hatch line, v — across it.
    let uv = |p: [f64; 2]| (p[0] * c + p[1] * s, -p[0] * s + p[1] * c);
    let back = |u: f64, v: f64| [u * c - v * s, u * s + v * c];
    let rs: Vec<Vec<(f64, f64)>> = rings
        .iter()
        .map(|r| r.iter().map(|&p| uv(p)).collect())
        .collect();
    let (vmin, vmax) = rs
        .iter()
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| {
            (a.0.min(p.1), a.1.max(p.1))
        });
    let mut out = vec![];
    let rows = (vmax - vmin) / step;
    if !rows.is_finite() || rows > MOST_STROKES / 25.0 {
        return out;
    }
    let mut k = (vmin / step).floor() as i64 + 1;
    while (k as f64) * step < vmax {
        let v = k as f64 * step;
        let mut xs = vec![];
        for pts in &rs {
            for i in 0..pts.len() {
                let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
                if (p.1 <= v) != (q.1 <= v) {
                    xs.push(p.0 + (v - p.1) / (q.1 - p.1) * (q.0 - p.0));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for pair in xs.chunks_exact(2) {
            if pair[1] - pair[0] > 1e-9 {
                out.push([back(pair[0], v), back(pair[1], v)]);
            }
        }
        k += 1;
    }
    out
}

/// Dashes of one line: some ten metres of paper, longer than any sheet. A longer line (a model
/// with parts kilometres apart) is drawn solid.
const MOST_DASHES: f64 = 4000.0;
/// Strokes and dots of one hatched region; a region that needs more covers no sheet.
const MOST_STROKES: f64 = 1e6;

/// Dashed line by pattern `dash` (dash, gap, …), sheet mm.
fn dashed(a: [f64; 2], b: [f64; 2], dash: &[f64]) -> Vec<[[f64; 2]; 2]> {
    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let turn = dash.iter().sum::<f64>();
    if dash.is_empty() || len <= 0.0 || turn <= 0.0 || !len.is_finite() || len / turn * dash.len() as f64 > 2.0 * MOST_DASHES {
        return vec![[a, b]];
    }
    let at = |t: f64| {
        [
            a[0] + (b[0] - a[0]) * t / len,
            a[1] + (b[1] - a[1]) * t / len,
        ]
    };
    let mut out = vec![];
    let (mut t, mut k) = (0.0, 0);
    while t < len {
        let e = (t + dash[k % dash.len()]).min(len);
        if k % 2 == 0 {
            out.push([at(t), at(e)]);
        }
        t = e;
        k += 1;
    }
    out
}

fn arc_pts(c: [f64; 2], r: f64, a0: f64, a1: f64) -> Vec<[f64; 2]> {
    let sweep = (a1 - a0).rem_euclid(360.0);
    let sweep = if sweep == 0.0 { 360.0 } else { sweep };
    let n = (sweep / 5.625).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let t = (a0 + sweep * i as f64 / n as f64).to_radians();
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect()
}

/// Parts of the building whose cut is hatched even when nobody knows their material.
const BUILT: [&str; 11] = ["wall", "slab", "roof", "col", "beam", "stair", "mesh", "solid", "iso_footing", "strip_footing", "raft"];
/// Tone of a window pane in an elevation.
const GLASS_GRAY: u8 = 226;
/// The ground line of an elevation against the outline of a cut.
const GROUND_WEIGHT: f64 = 1.6;
/// Radius of a dot that ends a dimension line, mm (JIS A 0150, ISO 129-1).
const DOT_R: f64 = 0.4;
/// Smallest scale (denominator) an elevation writes its ridge and eaves heights at.
const HEIGHTS_TO: f64 = 200.0;

/// Section hatching: the material pattern from the view graphics, without it — the data file rules.
#[allow(clippy::too_many_arguments)]
fn hatch_section(
    pen: &mut Pen<'_>,
    rs: &[Vec<[f64; 2]>],
    material: &str,
    built: bool,
    rules: &[Value],
    style: Option<&ViewStyle>,
    weight: f64,
    k: f64,
) {
    if let Some(s) = style {
        s.hatch(pen, rs, material, built, weight, k);
        return;
    }
    let m = material.to_lowercase();
    let rule = rules.iter().find(|h| {
        let ms = h["match"].as_array().cloned().unwrap_or_default();
        ms.is_empty() || ms.iter().any(|x| x.as_str().is_some_and(|x| m.contains(x)))
    });
    if let Some(rule) = rule {
        let step = num(rule, "spacing") * k;
        for a in rule["angles"].as_array().into_iter().flatten() {
            for s in hatch_rings(rs, a.as_f64().unwrap_or(45.0), step) {
                pen.line(s.to_vec(), false, weight, HATCH);
            }
        }
    }
}

/// Sheet assembly.
pub fn compose(spec: &SheetSpec) -> Result<SheetDrawing, SheetError> {
    compose_styled(spec, &[])
}

/// Sheet assembly with view graphics (by viewport index).
pub fn compose_styled(
    spec: &SheetSpec,
    styles: &[Option<ViewStyle>],
) -> Result<SheetDrawing, SheetError> {
    compose_stamped(spec, styles, None)
}

/// Where the title block of `size` (w, h) stands in `frame` [x0, y0, x1, y1]: the one rule the
/// sheet is drawn by and the placement keep-out follows, [x0, y0, x1, y1] from the lower-left.
pub(crate) fn stamp_box(frame: [f64; 4], size: (f64, f64)) -> [f64; 4] {
    [frame[2] - size.0, frame[1], frame[2], frame[1] + size.1]
}

/// Sheet assembly; `own`: a stamp template drawn instead of the profile's title block.
pub fn compose_stamped(
    spec: &SheetSpec,
    styles: &[Option<ViewStyle>],
    own: Option<&OwnStamp>,
) -> Result<SheetDrawing, SheetError> {
    let d = data();
    let Some(st) = d["standards"].get(&spec.standard).cloned() else {
        return err(format!("unknown standard '{}'", spec.standard));
    };
    let (w, h) = paper_size(&spec.paper, spec.landscape)?;
    let fr = &st["frame"];
    let (fl, fr_, ft, fb) = (
        num(fr, "left"),
        num(fr, "right"),
        num(fr, "top"),
        num(fr, "bottom"),
    );
    let mut marks = vec![];
    let mut transforms = vec![];
    let mut pen = Pen {
        out: &mut marks,
        vp: None,
    };
    pen.rect(0.0, 0.0, w, h, num(fr, "trim_weight"), FRAME);
    let (ix, iy, iw, ih) = (fl, fb, w - fl - fr_, h - fb - ft);
    pen.rect(ix, iy, iw, ih, num(fr, "weight"), FRAME);

    // The title block sits in the bottom-right corner of the frame.
    let sp = &st["stamp"];
    let (sw, sh) = match own {
        Some(o) => (o.template.w, o.template.h),
        None => (num(sp, "w"), num(sp, "h")),
    };
    if sw > iw || sh > ih {
        return err("title block does not fit the paper");
    }
    let [sx, sy, ..] = stamp_box([ix, iy, ix + iw, iy + ih], (sw, sh));
    let mut fields = spec.fields.clone();
    if let Some(v) = spec.viewports.first() {
        fields
            .entry("scale".into())
            .or_insert_with(|| scale_text(v.scale, spec.units));
    }
    let cells = match own {
        Some(o) => o.template.draw_cells(spec.words),
        None => stamp_tpl::profile_cells(sp, &spec.standard, spec.words),
    };
    let revisions = own.map_or(&[][..], |o| o.revisions);
    let style = stamp_tpl::StampStyle::of(&st);
    let logo_place = stamp_tpl::draw_stamp(
        &mut pen,
        [sx, sy],
        &cells,
        &fields,
        revisions,
        spec.logo.as_ref(),
        &style,
        spec.words,
    );

    let mut dim = st["dim"].clone();
    let gstd = draw_std::DrawStd::of_pens(spec.pens);
    if let (Some(g), Some(o)) = (&gstd, dim.as_object_mut()) {
        o.insert("terminator".into(), Value::from(g.terminator.clone()));
    }
    let hidden = gstd.as_ref().map_or_else(|| vec![3.0, 1.5], |g| g.hidden.clone());
    let grid = st["grid"].clone();
    let dash: Vec<f64> = grid["dash"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    let unit = spec.area_unit.clone().unwrap_or_else(|| match spec.units {
        LengthUnits::Imperial => SQ_FT.to_string(),
        LengthUnits::Metric => text(&st, "area_unit"),
    });
    let sep = text(&st, "decimal");
    let fmt = anno::anno_fmt(&spec.standard, spec.words).in_units(spec.units);
    let hatch_rules = d["hatch"].as_array().cloned().unwrap_or_default();
    for (k, vp) in spec.viewports.iter().enumerate() {
        dset::go_on()?;
        if !(vp.scale.is_finite() && vp.scale > 0.0) {
            return err("scale must be positive");
        }
        let wt = pen_weights(spec.pens, &spec.standard, vp.scale)?;
        // hatch spacing follows the model (true scale) within readable limits, times the standard's own
        let hatch_k = gstd.as_ref().map_or(1.0, |g| g.hatch_k) * if vp.scale <= detail_hatch::DETAIL_MAX { 1.0 } else { (100.0 / vp.scale).clamp(0.6, 1.6) };
        let (grid_dash, hidden_dash) = (draw_std::dash_for(&dash, wt.thin), draw_std::dash_for(&hidden, wt.thin));
        let rect = vp.rect.unwrap_or([ix, iy + sh, iw, ih - sh]);
        let bb = vp.view.bbox;
        // what a section or a plan cuts is drawn as it meets, each shared line once
        let cuts = vp.view.prims.iter().any(|p| matches!(p, ViewPrim::SectionCut { .. } | ViewPrim::Cut { .. }));
        let look = styles.get(k).and_then(|s| s.as_ref());
        let joined = cuts.then(|| ddc_model::perf::timed("sheet.joints", || ddc_model::cut_join::join_apart(&vp.view.prims, &|p| look.map_or(0, |s| s.look_of(p)))));
        let prims = joined.as_ref().map_or(&vp.view.prims, |j| &j.prims);
        let model_c = [(bb[0] + bb[2]) / 2.0, (bb[1] + bb[3]) / 2.0];
        let sheet_c = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
        // Model in metres, sheet in mm: 1 m of model = 1000/denominator sheet mm.
        transforms.push((sheet_c, model_c, vp.scale / 1000.0));
        let tf = |p: (f64, f64)| {
            [
                sheet_c[0] + paper_mm(p.0 - model_c[0], vp.scale),
                sheet_c[1] + paper_mm(p.1 - model_c[1], vp.scale),
            ]
        };
        let window = line_roles::window(prims, &tf, sheet_c);
        let mut pen = Pen {
            out: &mut marks,
            vp: Some(k),
        };
        let actx = annot::Ctx {
            dim: &dim,
            wt: &wt,
            scale: vp.scale,
            units: spec.units,
            sep: &sep,
        };
        let mut pending = vec![];
        // names that fit nowhere in their rooms: placed when every other word of the view stands
        let mut led: Vec<([f64; 2], annot::Pending)> = vec![];
        // chain figures go first: they stay on their lines, tags have room to move
        let mut chain_texts: Vec<annot::Pending> = vec![];
        let mut bubbles_at: Vec<[f64; 4]> = vec![];
        // the heights at which the marks of close levels stand, by the place of the level in `prims`
        let ends = prims.iter().enumerate().filter_map(|(i, p)| match p {
            ViewPrim::Level { b, .. } => Some((i, tf(*b))),
            _ => None,
        });
        let ends: Vec<(usize, [f64; 2])> = ends.collect();
        let mut level_at: std::collections::HashMap<usize, f64> = Default::default();
        let mut drawn: Vec<[[f64; 2]; 2]> = vec![];
        for p in prims.iter().filter(|_| !ends.is_empty()) {
            match p {
                ViewPrim::Edge { a, b, .. } => drawn.push([tf(*a), tf(*b)]),
                ViewPrim::SectionCut { rings, .. } => drawn.extend((0..rings.len()).map(|i| [tf(rings[i]), tf(rings[(i + 1) % rings.len()])])),
                _ => {}
            }
        }
        for (_, q) in &ends {
            let on: Vec<&(usize, [f64; 2])> = ends.iter().filter(|e| (e.1[0] - q[0]).abs() < 1.0).collect();
            let y: Vec<f64> = on.iter().map(|e| e.1[1]).collect();
            // a height above the line and a name below it
            for (e, y) in on.iter().zip(mark_room::spread(&y, 3.1 * wt.tag + 2.0)) {
                level_at.insert(e.0, y);
            }
        }
        let chain_style = vp.view.dims.as_deref();
        let (row0, row) = chain_rows(&dim, chain_style);
        let chains = outer_chains(prims, &tf, row0, row);
        // the middle of every chain along it: a figure too wide for its size stands on the outer side
        let mut middle: BTreeMap<(Side, u8), ([f64; 2], f64)> = BTreeMap::new();
        for p in prims {
            if let ViewPrim::Dim { side, chain, a, b, .. } = p {
                let (pa, pb) = (tf(*a), tf(*b));
                let e = middle.entry((*side, *chain)).or_default();
                *e = ([e.0[0] + pa[0] + pb[0], e.0[1] + pa[1] + pb[1]], e.1 + 2.0);
            }
        }
        // the figures of a chain stand on its line
        let past = num(&dim, "gap") + chain_style.map_or(num(&dim, "text_gap") + wt.dim_text, |s| s.text_gap_mm + s.height_mm);
        let mut inner = vec![];
        // an edge twice in the view (two bodies share it) or without length draws once, or not at all
        let mut seen_edges = std::collections::HashSet::new();
        let style = styles.get(k).and_then(|s| s.as_ref());
        let first = pen.out.len();
        let walls = declutter::cut_edges(prims, &tf);
        let mut blocks: Vec<[f64; 4]> = vec![];
        let quiet = |p: &ViewPrim| style.is_some_and(|s| s.is_quiet(p));
        let soft = declutter::seen_edges(prims, &quiet, &tf);
        // at a site scale the doors, windows and rooms are too small for their sizes and words
        let small = vp.scale > TAGGED_TO;
        let stairs: Vec<declutter::Seg> = prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Edge { table: "stair" | "mep_run", a, b, .. } => Some((tf(*a), tf(*b))),
                _ => None,
            })
            .collect();
        // what a size figure keeps off where it can: door swings, frames of openings, stairs, runs
        let faint: Vec<declutter::Seg> = prims
            .iter()
            .flat_map(|p| match p {
                ViewPrim::DoorSwing { center, radius, a0, a1, .. } => {
                    arc_pts(tf(*center), paper_mm(*radius, vp.scale), *a0, *a1).windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
                }
                ViewPrim::WindowLine { a, b, .. } | ViewPrim::CurtainLine { a, b, .. } => vec![(tf(*a), tf(*b))],
                _ => vec![],
            })
            .chain(stairs.iter().copied())
            .collect();
        // a name that leaves a stair or a wall goes onto no axis either
        let roomy: Vec<declutter::Seg> = prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Grid { a, b, .. } => Some((tf(*a), tf(*b))),
                _ => None,
            })
            .chain(stairs.iter().copied())
            .collect();
        // a tag that keeps its place (put there by hand, or of a wall or a part) is known to all others
        let held = |tag: &ddc_model::Tag| tag.hand || tag.elbow.is_some() || !matches!(tag.cat, TagCat::Door | TagCat::Window | TagCat::Room);
        for p in prims.iter().filter(|p| !quiet(p)) {
            let ViewPrim::Tag { tag } = p else { continue };
            if !held(tag) {
                continue;
            }
            let show = st["tag_finish_max_scale"].as_f64().is_some_and(|m| vp.scale <= m);
            let (th, c) = (tag_th(tag, wt.tag), tf(tag.head));
            let (mut lines, _) = declutter::tag_words(tag, &unit, &sep, show, th, c, &walls);
            if small && tag.cat == TagCat::Room {
                lines.truncate(1);
            }
            blocks.push(turned_frame(c, tag_half(tag.cat, &lines, th), tag.angle));
        }
        // the background of a building drawing goes first, so the building covers it
        let back = prims.iter().enumerate().filter(|(_, p)| quiet(p));
        let behind = back.clone().count();
        let mut front = first;
        // tags come last: they stand where the size lines have left room
        let tagged = |p: &ViewPrim| matches!(p, ViewPrim::Tag { .. });
        // door and window marks before the room names, which then keep off them
        let named = |p: &ViewPrim| match p {
            ViewPrim::Tag { tag } => tag.cat == TagCat::Room,
            ViewPrim::RoomTag { cut, .. } => cut.is_none(),
            _ => false,
        };
        let ahead = prims.iter().enumerate().filter(|(_, p)| !quiet(p) && !tagged(p) && !named(p));
        let labels = prims.iter().enumerate().filter(|(_, p)| !quiet(p) && tagged(p) && !named(p));
        let labels = labels.chain(prims.iter().enumerate().filter(|(_, p)| !quiet(p) && named(p)));
        for (nth, (at, p)) in back.chain(ahead).chain(labels).enumerate() {
            dset::go_on()?;
            let first_mark = pen.out.len();
            if nth == behind {
                front = first_mark;
            }
            let paint = style.and_then(|s| s.paint_of(p));
            // under the hatch: the override fill; at a small scale a solid fill replaces it
            let under = vp.scale < POCHE_FROM && paint.is_some_and(|e| e.over.fill.is_some());
            match p {
                ViewPrim::Anno { item } => anno::draw_anno(&mut pen, &tf, item, vp.scale, &fmt),
                ViewPrim::AreaFill { rgb, rings, .. } => {
                    let rs: Vec<Vec<[f64; 2]>> = rings.iter().map(|r| r.iter().map(|&q| tf(q)).collect()).collect();
                    pen.fill_rgb(rs, *rgb, DETAIL);
                }
                ViewPrim::Pane { ring, .. } => {
                    let r: Vec<[f64; 2]> = ring.iter().map(|&q| tf(q)).collect();
                    let lo = r.iter().fold([f64::INFINITY; 2], |l, p| [l[0].min(p[0]), l[1].min(p[1])]);
                    let hi = r.iter().fold([f64::NEG_INFINITY; 2], |h, p| [h[0].max(p[0]), h[1].max(p[1])]);
                    pen.fill(vec![r], GLASS_GRAY, PROJ);
                    for (a, b) in declutter::glints([lo[0], lo[1], hi[0], hi[1]]) {
                        pen.line(vec![a, b], false, wt.thin, PROJ);
                    }
                }
                ViewPrim::Cut { material, ring, .. } => {
                    let r: Vec<[f64; 2]> = ring.iter().map(|&q| tf(q)).collect();
                    if vp.scale >= POCHE_FROM {
                        // small scale: hatching is indistinguishable — solid section fill
                        pen.fill(vec![r.clone()], set::POCHE_GRAY, CUT);
                    } else {
                        if under {
                            pen.fill(vec![r.clone()], 255, CUT);
                        }
                        let rs = std::slice::from_ref(&r);
                        hatch_section(&mut pen, rs, material, true, &hatch_rules, style, wt.hatch, hatch_k);
                    }
                    for l in joined.iter().flat_map(|j| &j.lines[at]) {
                        if let Some(w) = line_roles::wall_pen(l, &wt, vp.scale) {
                            pen.line(l.pts.iter().map(|&q| tf(q)).collect(), l.closed, w, CUT);
                        }
                    }
                }
                ViewPrim::DoorLeaf { a, b, .. } => {
                    pen.line(vec![tf(*a), tf(*b)], false, wt.outline, OPEN)
                }
                ViewPrim::DoorSwing {
                    center,
                    radius,
                    a0,
                    a1,
                    ..
                } => pen.line(
                    arc_pts(tf(*center), paper_mm(*radius, vp.scale), *a0, *a1),
                    false,
                    wt.thin,
                    OPEN,
                ),
                ViewPrim::WindowLine { a, b, .. } | ViewPrim::CurtainLine { a, b, .. } => {
                    pen.line(vec![tf(*a), tf(*b)], false, wt.thin, OPEN)
                }
                ViewPrim::RoomTag {
                    pos,
                    name,
                    number,
                    area,
                    cut,
                    finish,
                    ..
                } => {
                    let area = area_text(*area, &unit, &sep);
                    // the standard says up to which scale a room tag also names its finish
                    let show = st["tag_finish_max_scale"].as_f64().is_some_and(|m| vp.scale <= m);
                    let mut lines = vec![name.as_str(), number.as_str(), area.as_str()];
                    if let (true, Some(f)) = (show, finish.as_deref().filter(|f| !f.is_empty())) {
                        lines.push(f);
                    }
                    if let Some((w, h)) = *cut {
                        let _lap = ddc_model::perf::span("sheet.names");
                        // a section names a room where its tag fits the room's cut on paper, clear of
                        // the stairs and slabs in it: in full, else shorter
                        let room = [paper_mm(w, vp.scale), paper_mm(h, vp.scale)];
                        let one = format!("{number} {name}");
                        let short: [&[&str]; 4] = [&lines, &[one.trim(), area.as_str()], &[one.trim()], &[number.as_str()]];
                        // the fewest cut lines under it, then the fewest seen ones; the number alone
                        // only where nothing longer is clear of the cut
                        let mut best: Option<((usize, usize), annot::Pending)> = None;
                        let mut named = false;
                        for (form, words) in short.into_iter().enumerate() {
                            let mut tag = annot::room_tag(tf(*pos), words, wt.tag, TAGS);
                            let r = tag.rect();
                            if r[2] - r[0] > room[0] || r[3] - r[1] > room[1] {
                                continue;
                            }
                            // a room too narrow for its name has no lone number in the gap
                            if form == 3 && !named && !name.is_empty() {
                                break;
                            }
                            named = true;
                            let d = declutter::shift_in(r, tf(*pos), room, &soft, &walls);
                            // a search stopped halfway has no place for the name
                            dset::go_on()?;
                            for (q, _) in &mut tag.lines {
                                *q = [q[0] + d[0], q[1] + d[1]];
                            }
                            let r = tag.rect();
                            let under = |v: &[declutter::Seg]| v.iter().filter(|s| declutter::crosses(s, r)).count();
                            let price = (under(&walls), under(&soft));
                            if best.as_ref().is_none_or(|b| if form == 3 { b.0 .0 > price.0 } else { b.0 > price }) {
                                best = Some((price, tag));
                            }
                            if price == (0, 0) {
                                break;
                            }
                        }
                        pending.extend(best.map(|b| b.1));
                        continue;
                    }
                    if small {
                        lines = vec![if number.is_empty() { name.as_str() } else { number.as_str() }];
                    }
                    let at = tf(*pos);
                    let mut tag = annot::room_tag(at, &lines, wt.tag, TAGS);
                    let r = tag.rect();
                    if let Some(room) = style.and_then(|s| s.room_at(*pos)) {
                        // the name stays in its own room: in full, else the number alone, else by a leader
                        let ring: Vec<Vec<[f64; 2]>> = room.iter().map(|q| q.iter().map(|p| tf(*p)).collect()).collect();
                        let taken = declutter::box_edges(&blocks);
                        let hard = [&taken[..], &walls].concat();
                        // a ceiling plan says the finish where a plan says the number
                        let short = !number.is_empty() && (name.is_empty() || !number.contains(" = "));
                        let one = if short { number.as_str() } else { name.as_str() };
                        let mut fits = false;
                        for words in [lines, vec![one]] {
                            tag = annot::room_tag(at, &words, wt.tag, TAGS);
                            let r = tag.rect();
                            let clear = declutter::inside(r, &ring) && !hard.iter().chain(&stairs).any(|s| declutter::crosses(s, r)) && !blocks.iter().any(|t| declutter::over(*t, r));
                            let d = if clear { Some(([0.0, 0.0], true)) } else { declutter::place_inside(r, &ring, &hard, &roomy, &blocks) };
                            dset::go_on()?;
                            // never under a mark: a stair or a run is kept off where it can be
                            if let Some((d, _)) = d.filter(|d| d.1) {
                                for (q, _) in &mut tag.lines {
                                    *q = [q[0] + d[0], q[1] + d[1]];
                                }
                                // the last pass over the view moves it no further than its room
                                let r = tag.rect();
                                tag.moves.retain(|m| *m == [0.0, 0.0] || declutter::inside([r[0] + m[0], r[1] + m[1], r[2] + m[0], r[3] + m[1]], &ring));
                                fits = true;
                                break;
                            }
                        }
                        if !fits {
                            led.push((at, tag));
                            continue;
                        }
                    } else if stairs.iter().chain(&walls).chain(&declutter::box_edges(&blocks)).any(|s| declutter::crosses(s, r)) {
                        let d = declutter::shift_in(r, at, [ROOM_REACH; 2], &[&roomy[..], &declutter::box_edges(&blocks)].concat(), &walls);
                        dset::go_on()?;
                        // never through a wall into the next room
                        let way = (at, [at[0] + d[0], at[1] + d[1]]);
                        if !walls.iter().any(|w| declutter::meet(w, &way)) {
                            for (q, _) in &mut tag.lines {
                                *q = [q[0] + d[0], q[1] + d[1]];
                            }
                        }
                    }
                    pending.push(tag);
                }
                ViewPrim::Annot { tier, geom, style, orphan, .. } => {
                    let mut label = actx.draw(&mut pen, &tf, *tier, geom, style.as_deref());
                    // the element is gone: a printed number must not pass for a measured one
                    if *orphan {
                        if let Some((_, text)) = label.as_mut().and_then(|p| p.lines.last_mut()) {
                            text.push_str(" (?)");
                        }
                    }
                    pending.extend(label);
                }
                ViewPrim::Measure { a, b, value, unit, reason, follows, .. } => {
                    let (pa, pb) = (tf(*a), tf(*b));
                    if (pa[0] - pb[0]).abs() + (pa[1] - pb[1]).abs() > 1e-9 {
                        pen.line(vec![pa, pb], false, wt.dim, DIMS);
                    }
                    let s = measure_label(*value, unit, reason, *follows, spec.units, &fixed_word(spec.words));
                    let th = wt.dim_text;
                    let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
                    pen.text([mid[0] - text_w(&s, th) / 2.0, mid[1] + num(&dim, "text_gap")], th, 0.0, &s, DIMS);
                }
                ViewPrim::Tag { tag } if small && !tag.hand && matches!(tag.cat, TagCat::Door | TagCat::Window) => {}
                ViewPrim::Tag { tag } => {
                    let show = st["tag_finish_max_scale"].as_f64().is_some_and(|m| vp.scale <= m);
                    let th = tag_th(tag, wt.tag);
                    let (mut c, at) = (tf(tag.head), tf(tag.anchor));
                    let (mut lines, _) = declutter::tag_words(tag, &unit, &sep, show, th, c, &walls);
                    if small && tag.cat == TagCat::Room {
                        lines.truncate(1);
                    }
                    let (mut hw, mut hh) = tag_half(tag.cat, &lines, th);
                    // a turned tag (along its element, upright): frame and text turn about the head
                    let (sn, cs) = tag.angle.sin_cos();
                    let (mut bx, mut by) = (hw * cs.abs() + hh * sn.abs(), hw * sn.abs() + hh * cs.abs());
                    if !tag.hand && tag.elbow.is_none() && matches!(tag.cat, TagCat::Door | TagCat::Window) {
                        let under: Vec<declutter::Seg> = pen.out[first..]
                            .iter()
                            .filter_map(|(_, m)| match m {
                                Mark::Line { pts, layer: DIMS, .. } => Some(pts.windows(2).map(|w| (w[0], w[1]))),
                                _ => None,
                            })
                            .flatten()
                            .chain(stairs.iter().copied())
                            .collect();
                        let taken: Vec<[f64; 4]> = blocks.iter().copied().chain(chain_texts.iter().map(|t| t.rect())).collect();
                        // no gap is broken in an arrowhead: a tag keeps off it as off a wall
                        let heads = pen.out[first..].iter().filter_map(|(_, m)| match m {
                            Mark::Line { pts, closed: true, layer: DIMS, .. } => Some((0..pts.len()).map(move |i| (pts[i], pts[(i + 1) % pts.len()]))),
                            _ => None,
                        });
                        let solid: Vec<declutter::Seg> = walls.iter().copied().chain(heads.flatten()).collect();
                        // the wider frame of a window tag
                        c = declutter::tag_place(c, at, [bx + hh * 0.6, by], [&under, &solid, &faint], &taken);
                    }
                    // a room name moves off a wall, a stair or a run onto the free floor of its room
                    let r = [c[0] - bx, c[1] - by, c[0] + bx, c[1] + by];
                    let named = !tag.hand && tag.elbow.is_none() && tag.cat == TagCat::Room;
                    let mut by_leader = false;
                    if let Some(room) = style.filter(|_| named).and_then(|s| s.room_at(tag.anchor)) {
                        let ring: Vec<Vec<[f64; 2]>> = room.iter().map(|q| q.iter().map(|p| tf(*p)).collect()).collect();
                        let taken = declutter::box_edges(&blocks);
                        let hard = [&taken[..], &walls].concat();
                        let mut fits = false;
                        for keep in [lines.len(), 1] {
                            lines.truncate(keep);
                            (hw, hh) = tag_half(tag.cat, &lines, th);
                            (bx, by) = (hw * cs.abs() + hh * sn.abs(), hw * sn.abs() + hh * cs.abs());
                            let r = [c[0] - bx, c[1] - by, c[0] + bx, c[1] + by];
                            let clear = declutter::inside(r, &ring) && !hard.iter().chain(&stairs).any(|s| declutter::crosses(s, r)) && !blocks.iter().any(|t| declutter::over(*t, r));
                            let d = if clear { Some(([0.0, 0.0], true)) } else { declutter::place_inside(r, &ring, &hard, &roomy, &blocks) };
                            dset::go_on()?;
                            if let Some((d, _)) = d.filter(|d| d.1) {
                                c = [c[0] + d[0], c[1] + d[1]];
                                fits = true;
                                break;
                            }
                        }
                        if !fits {
                            let taken: Vec<[f64; 4]> = words_of(&pen, first).chain(blocks.iter().copied()).chain(bubbles_at.iter().copied()).chain(chain_texts.iter().map(|t| t.rect())).collect();
                            if let Some((b, lead)) = declutter::free_spot([2.0 * bx, 2.0 * by], at, &taken, &walls) {
                                c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
                                by_leader = true;
                                pen.line(vec![lead.0, lead.1], false, wt.thin, TAGS);
                            }
                        }
                    } else if named && stairs.iter().chain(&walls).chain(&declutter::box_edges(&blocks)).any(|s| declutter::crosses(s, r)) {
                        let d = declutter::shift_in(r, c, [ROOM_REACH; 2], &[&roomy[..], &declutter::box_edges(&blocks)].concat(), &walls);
                        dset::go_on()?;
                        let way = (c, [c[0] + d[0], c[1] + d[1]]);
                        if !walls.iter().any(|w| declutter::meet(w, &way)) {
                            c = way.1;
                        }
                    }
                    // a room name at the edge of a cropped view stands whole inside it
                    if !tag.hand && tag.cat == TagCat::Room && !by_leader {
                        c = declutter::hold_in(c, [bx, by], rect, &walls, &blocks);
                    }
                    let turn = |q: [f64; 2]| turn_pt(c, tag.angle, q);
                    if !held(tag) {
                        blocks.push([c[0] - bx, c[1] - by, c[0] + bx, c[1] + by]);
                    }
                    if dset_content::is_note(tag) {
                        // a note of a detail: words in line, a leader and a dot on what they name
                        let left = c[0] - dset_content::note_half(&lines[0]);
                        let right = left + text_w(&lines[0], th);
                        let x = if at[0] < left { left - 1.0 } else if at[0] > right { right + 1.0 } else { at[0] };
                        let from = [x, at[1].clamp(c[1] - th * 0.6, c[1] + th * 0.6)];
                        pen.line(vec![from, at], false, wt.dim, TAGS);
                        pen.fill(vec![arc_pts(at, DOT_R, 0.0, 360.0)], 0, TAGS);
                        pen.text([left, c[1] - th * 0.4], th, 0.0, &lines[0], TAGS);
                        continue;
                    }
                    let frame = match tag.cat {
                        TagCat::Window => {
                            let k = hh * 0.6;
                            vec![
                                [c[0] - hw - k, c[1]],
                                [c[0] - hw, c[1] - hh],
                                [c[0] + hw, c[1] - hh],
                                [c[0] + hw + k, c[1]],
                                [c[0] + hw, c[1] + hh],
                                [c[0] - hw, c[1] + hh],
                            ]
                        }
                        TagCat::Room => vec![],
                        _ => vec![
                            [c[0] - hw, c[1] - hh],
                            [c[0] + hw, c[1] - hh],
                            [c[0] + hw, c[1] + hh],
                            [c[0] - hw, c[1] + hh],
                        ],
                    };
                    if !frame.is_empty() {
                        pen.line(frame.into_iter().map(turn).collect(), true, wt.thin, TAGS);
                    }
                    let away = ddc_geom::turned_box::local(v(c), tag.angle, v(at));
                    let outside = away.x.abs() > hw || away.y.abs() > hh;
                    if tag.spec.leader && outside {
                        // a bent leader runs from the frame to the elbow, then to the host
                        let elbow = tag.elbow.map(|e| tf(e));
                        let aim = elbow.unwrap_or(at);
                        let from = ddc_geom::turned_box::border_toward(v(c), hw, hh, tag.angle, v(aim));
                        let from = [from.x, from.y];
                        let mut path = vec![from];
                        path.extend(elbow);
                        path.push(at);
                        pen.line(path, false, wt.thin, TAGS);
                        if tag.cat == TagCat::Room {
                            // the dot says which room a tag standing in another one belongs to
                            pen.fill(vec![arc_pts(at, th * 0.2, 0.0, 360.0)], 0, TAGS);
                        }
                    }
                    for (i, l) in lines.iter().enumerate() {
                        pen.text(tag_line_at(c, th, text_w(l, th), i, lines.len(), tag.angle), th, tag.angle.to_degrees(), l, TAGS);
                    }
                }
                ViewPrim::Grid {
                    label,
                    a,
                    b,
                    bubbles,
                } => {
                    let (mut pa, mut pb) = (tf(*a), tf(*b));
                    // a bubble stands outside the dimension chains of its side, never on them
                    if bubbles.0 {
                        pa = past_chains(pa, pb, &chains, past);
                    }
                    if bubbles.1 {
                        pb = past_chains(pb, pa, &chains, past);
                    }
                    for s in dashed(pa, pb, &grid_dash) {
                        pen.line(s.to_vec(), false, wt.thin, GRID);
                    }
                    let len = ((pb[0] - pa[0]).powi(2) + (pb[1] - pa[1]).powi(2))
                        .sqrt()
                        .max(1e-9);
                    let r = num(&grid, "radius");
                    // mark beyond the end along the axis direction: at the end — forward, at the start — backward
                    let ends = [(bubbles.1, pb, 1.0), (bubbles.0, pa, -1.0)];
                    for (on, q, sg) in ends {
                        if !on {
                            continue;
                        }
                        let out = [sg * (pb[0] - pa[0]) / len, sg * (pb[1] - pa[1]) / len];
                        let c = mark_room::bubble([q[0] + out[0] * r, q[1] + out[1] * r], out, r, &bubbles_at);
                        for s in mark_room::stem(q, [c[0] - out[0] * r, c[1] - out[1] * r], r, &bubbles_at) {
                            pen.line(s.to_vec(), false, wt.thin, GRID);
                        }
                        pen.line(arc_pts(c, r, 0.0, 360.0), true, wt.thin, GRID);
                        bubbles_at.push([c[0] - r, c[1] - r, c[0] + r, c[1] + r]);
                        let th = wt.grid_text;
                        pen.text(
                            [c[0] - text_w(label, th) / 2.0, c[1] - th / 2.0],
                            th,
                            0.0,
                            label,
                            GRID,
                        );
                    }
                }
                ViewPrim::SectionCut {
                    table,
                    material,
                    rings,
                    holes,
                    ..
                } => {
                    let mut rs: Vec<Vec<[f64; 2]>> = vec![rings.iter().map(|&q| tf(q)).collect()];
                    rs.extend(holes.iter().map(|h| h.iter().map(|&q| tf(q)).collect()));
                    // a tree or a duct the plane cuts is an outline, not a piece of the building
                    if vp.scale >= POCHE_FROM && !quiet(p) {
                        pen.fill(rs.clone(), set::POCHE_GRAY, CUT);
                    } else if vp.scale < POCHE_FROM {
                        let _lap = ddc_model::perf::span("sheet.hatches");
                        if under {
                            pen.fill(rs.clone(), 255, CUT);
                        }
                        let core = joined.as_ref().is_some_and(|j| j.core[at]);
                        if let Some(step) = line_roles::core_step(vp.scale, style.and_then(|s| s.hatch_key(material, BUILT.contains(table)))).filter(|_| core && !quiet(p)) {
                            for s in hatch_rings(&rs, 45.0, step) {
                                pen.line(s.to_vec(), false, wt.hatch, HATCH);
                            }
                        }
                        let film = line_roles::film_gray(&rs, vp.scale).filter(|_| !under && detail_hatch::symbol(material, &rs).is_none());
                        if let Some(g) = film {
                            pen.fill(rs.clone(), g, CUT);
                        } else if !style.is_some_and(|s| s.hatch_off(material))
                            && !detail_hatch::draw(&mut pen, &rs, material, vp.scale, wt.hatch)
                        {
                            hatch_section(&mut pen, &rs, material, BUILT.contains(table), &hatch_rules, style, wt.hatch, hatch_k);
                            if core {
                                detail_hatch::aggregate(&mut pen, &rs, material, vp.scale, wt.hatch);
                            }
                        }
                    }
                    for l in joined.iter().flat_map(|j| &j.lines[at]) {
                        let pen_of = if *table == "wall" { line_roles::wall_pen } else { line_roles::cut_pen };
                        if let Some(w) = pen_of(l, &wt, vp.scale) {
                            let pts = l.pts.iter().map(|&q| tf(q)).collect();
                            if l.closed {
                                pen.outline(pts, w, CUT);
                            } else {
                                pen.line(pts, false, w, CUT);
                            }
                        }
                        if l.kind == ddc_model::cut_join::CutEdge::Ground && vp.scale <= detail_hatch::DETAIL_MAX {
                            let n = l.pts.len();
                            for i in 0..if l.closed { n } else { n - 1 } {
                                let (a, b) = (tf(l.pts[i]), tf(l.pts[(i + 1) % n]));
                                // the face with the soil under it, not the foot or a side of the body
                                let soil = detail_hatch::inside([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0 - 0.5], &rs[0]);
                                if soil && (a[0] - b[0]).abs() > (a[1] - b[1]).abs() {
                                    line_roles::earth(a, b).into_iter().for_each(|s| pen.line(s.to_vec(), false, wt.hatch, HATCH));
                                }
                            }
                        }
                    }
                }
                ViewPrim::Edge { class, a, b, table, .. } => {
                    let (w, l) = match class {
                        // furniture and fixtures stand back behind the building's own edges
                        LineClass::Projection if *table == "comp" => (wt.thin, PROJ),
                        LineClass::Projection => (wt.outline, PROJ),
                        LineClass::Beyond | LineClass::Overhead => (wt.thin, BEYOND),
                        LineClass::Unbuilt => (wt.outline, UNBUILT),
                    };
                    let (pa, pb) = (tf(*a), tf(*b));
                    let q = |v: [f64; 2]| {
                        ((v[0] * 100.0).round() as i64, (v[1] * 100.0).round() as i64)
                    };
                    let (qa, qb) = (q(pa), q(pb));
                    if qa != qb && seen_edges.insert((qa.min(qb), qa.max(qb), l)) {
                        // what lies above the cut plane is hidden: a dashed line
                        if matches!(class, LineClass::Overhead | LineClass::Unbuilt) {
                            for s in dashed(pa, pb, &hidden_dash) {
                                pen.line(s.to_vec(), false, w, l);
                            }
                        } else {
                            pen.line(vec![pa, pb], false, w, l);
                        }
                        if *table == "toposolid" && vp.scale <= detail_hatch::DETAIL_MAX {
                            for s in line_roles::earth(pa, pb) {
                                pen.line(s.to_vec(), false, wt.hatch, l);
                            }
                        }
                    }
                }
                ViewPrim::Level {
                    name,
                    elevation,
                    a,
                    b,
                } => {
                    let (pa, pb) = (tf(*a), tf(*b));
                    for s in dashed(pa, pb, &grid_dash) {
                        pen.line(s.to_vec(), false, wt.thin, LEVELS);
                    }
                    // Level mark: a triangle tick above the line end, labels — name and ±0.000.
                    let th = wt.tag;
                    let k = th * 0.8;
                    let pb = match level_at.get(&at) {
                        Some(&y) if (y - pb[1]).abs() > 1e-6 => {
                            let q = [pb[0] + mark_room::ELBOW, y];
                            pen.line(vec![pb, q], false, wt.thin, LEVELS);
                            q
                        }
                        _ => pb,
                    };
                    pen.line(
                        vec![pb, [pb[0] - k, pb[1] + k], [pb[0] + k, pb[1] + k]],
                        true,
                        wt.thin,
                        LEVELS,
                    );
                    let e = annot::elev_text(*elevation, &sep, spec.units);
                    pen.text([pb[0] + k + 1.0, pb[1] + k + 0.5], th, 0.0, &e, LEVELS);
                    if !name.is_empty() {
                        // the ground beside the building ends under the mark or just short of it: the name
                        // goes above the height
                        let (x, wide) = (pb[0] + k + 1.0, name.chars().count() as f64 * 0.6 * th);
                        let above = ends.iter().all(|(i, q)| {
                            let y = level_at.get(i).copied().unwrap_or(q[1]);
                            *i == at || y < pb[1] || y - pb[1] > 6.0 * th
                        });
                        let low = if above && mark_room::crossed([x - 1.5, pb[1] - 1.4 * th - 0.5, x + wide, pb[1] - 0.3], &drawn) {
                            k + 0.5 + 1.5 * th
                        } else {
                            -th - 0.5
                        };
                        pen.text([x, pb[1] + low], th, 0.0, name, LEVELS);
                    }
                }
                ViewPrim::Dim {
                    side,
                    chain,
                    a,
                    b,
                    value,
                } if *chain >= ddc_model::INNER_CHAIN => {
                    inner.extend(actx.inner(*side, tf(*a), tf(*b), *value, *chain == ddc_model::RADIUS_CHAIN));
                }
                ViewPrim::Dim { side, chain, a, b, value } if chain_style.is_some() => {
                    let (sum, n) = middle.get(&(*side, *chain)).copied().unwrap_or_default();
                    let mid = [sum[0] / n.max(1.0), sum[1] / n.max(1.0)];
                    let off = row0 + *chain as f64 * row;
                    chain_texts.extend(chain_style.and_then(|s| actx.outer(&mut pen, *side, [tf(*a), tf(*b)], off, *value, s, mid)));
                }
                ViewPrim::Dim {
                    side,
                    chain,
                    a,
                    b,
                    value,
                } => {
                    let (pa, pb) = (tf(*a), tf(*b));
                    let n = facing(*side, pa, pb);
                    let o = row0 + *chain as f64 * row;
                    let (gap, over, ext) = (
                        num(&dim, "gap"),
                        num(&dim, "overshoot"),
                        num(&dim, "extend"),
                    );
                    let off = |p: [f64; 2], t: f64| [p[0] + n[0] * t, p[1] + n[1] * t];
                    let u = [pb[0] - pa[0], pb[1] - pa[1]];
                    let ul = (u[0] * u[0] + u[1] * u[1]).sqrt().max(1e-12);
                    let u = [u[0] / ul, u[1] / ul];
                    let (da, db) = (off(pa, o), off(pb, o));
                    pen.line(
                        vec![
                            [da[0] - u[0] * ext, da[1] - u[1] * ext],
                            [db[0] + u[0] * ext, db[1] + u[1] * ext],
                        ],
                        false,
                        wt.dim,
                        DIMS,
                    );
                    for p in [pa, pb] {
                        pen.line(vec![off(p, gap), off(p, o + over)], false, wt.dim, DIMS);
                    }
                    let sz = num(&dim, "size");
                    for (p, dir) in [(da, 1.0), (db, -1.0)] {
                        if text(&dim, "terminator") == "dot" {
                            pen.fill(vec![arc_pts(p, DOT_R, 0.0, 360.0)], 0, DIMS);
                        } else if text(&dim, "terminator") == "tick" {
                            let t = [
                                (u[0] + n[0]) * sz / 2.0 / 2f64.sqrt(),
                                (u[1] + n[1]) * sz / 2.0 / 2f64.sqrt(),
                            ];
                            pen.line(
                                vec![[p[0] - t[0], p[1] - t[1]], [p[0] + t[0], p[1] + t[1]]],
                                false,
                                wt.outline,
                                DIMS,
                            );
                        } else {
                            let tip = p;
                            let base = [p[0] + u[0] * dir * sz, p[1] + u[1] * dir * sz];
                            let hw = sz / 6.0;
                            pen.line(
                                vec![
                                    tip,
                                    [base[0] + n[0] * hw, base[1] + n[1] * hw],
                                    [base[0] - n[0] * hw, base[1] - n[1] * hw],
                                ],
                                true,
                                wt.dim,
                                DIMS,
                            );
                        }
                    }
                    let s = format_length(*value, spec.units);
                    let th = wt.dim_text;
                    let tg = num(&dim, "text_gap");
                    let mid = [(da[0] + db[0]) / 2.0, (da[1] + db[1]) / 2.0];
                    let tw = text_w(&s, th);
                    let rot = match ul > 1e-9 {
                        true => annot::readable(u),
                        false if matches!(side, Side::South | Side::North) => 0.0,
                        false => 90.0,
                    };
                    let d = match rot {
                        0.0 => [1.0, 0.0],
                        90.0 => [0.0, 1.0],
                        r => [r.to_radians().cos(), r.to_radians().sin()],
                    };
                    let at = [mid[0] - d[0] * tw / 2.0 - d[1] * tg, mid[1] - d[1] * tw / 2.0 + d[0] * tg];
                    // a figure on an axis bubble or another text slides along its line
                    let k = tw + 1.0;
                    let mut moves = [0.0, 1.0, -1.0, 2.0, -2.0].map(|f| [d[0] * k * f, d[1] * k * f]).to_vec();
                    // in a detail a figure has air on both sides of it
                    let tight = tw + if vp.scale <= detail_hatch::DETAIL_MAX { 1.5 } else { 0.0 } > ul;
                    if tight && ul > 1e-9 {
                        let (sum, n) = middle.get(&(*side, *chain)).copied().unwrap_or_default();
                        let from = (mid[0] - sum[0] / n.max(1.0)) * d[0] + (mid[1] - sum[1] / n.max(1.0)) * d[1];
                        let by = (ul + tw) / 2.0 + 1.0;
                        let out = if from < 0.0 { -by } else { by };
                        if vp.scale <= detail_hatch::DETAIL_MAX {
                            // the line of the size goes on under its figure
                            let end = |t: f64| [mid[0] + d[0] * t * out.signum(), mid[1] + d[1] * t * out.signum()];
                            pen.line(vec![end(ul / 2.0), end(ul / 2.0 + tw + 1.5)], false, wt.dim, DIMS);
                        }
                        moves = [out, -out].map(|f| [d[0] * f, d[1] * f]).into_iter().chain(moves).collect();
                    }
                    let mut figure = annot::Pending { lines: vec![(at, s)], h: th, rot, layer: DIMS, moves, rgb: None };
                    if !tight {
                        // off the outline of a cut piece it would stand on, within its size
                        let r = figure.rect();
                        let on = |f: f64| walls.iter().any(|s| declutter::crosses(s, [r[0] + d[0] * f, r[1] + d[1] * f, r[2] + d[0] * f, r[3] + d[1] * f]));
                        let most = ((ul - tw) / 2.0 - 1.0).max(0.0) as usize;
                        if on(0.0) {
                            if let Some(f) = (1..=most).flat_map(|k| [k as f64, -(k as f64)]).find(|f| !on(*f)) {
                                figure.moves.insert(0, [d[0] * f, d[1] * f]);
                            }
                        }
                    }
                    chain_texts.push(figure);
                }
            }
            if let Some(s) = style {
                s.restyle(pen.out, first_mark, p, paint, &wt);
                if s.is_quiet(p) {
                    view_style::soften(&mut pen.out[first_mark..], wt.thin);
                }
            }
            let ends = matches!(p, ViewPrim::SectionCut { .. }) || matches!(p, ViewPrim::Edge { table, .. } if *table != "break");
            if let Some(w) = window.filter(|_| ends) {
                line_roles::trim(pen.out, first_mark, k, w);
            }
            dwg_layers::sort_out(&mut pen.out[first_mark..], p);
        }
        line_roles::tones_first(pen.out, front);
        line_roles::stitch(pen.out, front);
        let facade = declutter::facade_edges(prims, &quiet, &tf);
        for ring in declutter::contours(&facade) {
            pen.line(ring, true, wt.cut, PROJ);
        }
        if !facade.is_empty() {
            let f = declutter::facade(&vp.view.prims, &quiet);
            if let Some([a, b]) = f.ground {
                pen.line(vec![tf(a), tf(b)], false, wt.cut * GROUND_WEIGHT, CUT);
            }
            // a mark stands on the ridge and hangs under the eaves line, clear of its end
            let th = wt.tag;
            let k = th * 0.8;
            let eaves = f.eaves.map(|h| (h, k + 2.0, -1.0));
            for (h, off, up) in f.top.map(|h| (h, 0.0, 1.0)).into_iter().chain(eaves).filter(|_| vp.scale <= HEIGHTS_TO) {
                let p = tf((h.x, h.z));
                let p = [p[0] + off, p[1]];
                pen.line(vec![p, [p[0] - k, p[1] + k * up], [p[0] + k, p[1] + k * up]], true, wt.thin, LEVELS);
                let y = if up > 0.0 { p[1] + k * 0.5 } else { p[1] - k * 0.5 - th };
                let s = annot::elev_text(h.z, &sep, spec.units);
                let w = text_w(&s, th);
                // the other side of the mark where a level already has its figure there
                let free = |at: [f64; 2]| {
                    !pen.out[first..].iter().any(|(_, m)| match m {
                        Mark::Text { layer: LEVELS, .. } => {
                            let b = dset::mark_box(m);
                            b[0] < at[0] + w + 0.5 && b[2] > at[0] - 0.5 && b[1] < at[1] + th + 0.5 && b[3] > at[1] - 0.5
                        }
                        _ => false,
                    })
                };
                let (right, left) = ([p[0] + k + 1.0, y], [p[0] - k - 1.0 - w, y]);
                let above = |a: [f64; 2]| [a[0], a[1] + up * th * 1.5];
                let at = [right, left, above(right), above(left)].into_iter().find(|a| free(*a)).unwrap_or(right);
                pen.text(at, th, 0.0, &s, LEVELS);
            }
        }
        mask::order(&mut pen.out[first..], prims);
        chain_texts.extend(pending);
        annot::flush(&mut pen, chain_texts, &bubbles_at);
        for (at, mut tag) in led {
            let r = tag.rect();
            let taken: Vec<[f64; 4]> = words_of(&pen, first).chain(blocks.iter().copied()).chain(bubbles_at.iter().copied()).collect();
            if let Some((b, lead)) = declutter::free_spot([r[2] - r[0], r[3] - r[1]], at, &taken, &walls) {
                for (q, _) in &mut tag.lines {
                    *q = [q[0] + b[0] - r[0], q[1] + b[1] - r[1]];
                }
                pen.line(vec![lead.0, lead.1], false, wt.thin, TAGS);
            }
            // with no free place the name stands where its room is
            for (q, t) in &tag.lines {
                pen.text(*q, tag.h, tag.rot, t, tag.layer);
            }
        }
        let inner = if small { vec![] } else { annot::said_once(inner) };
        actx.flush_inner(&mut pen, inner, &walls, &faint, &blocks);
        ddc_model::perf::timed("sheet.gaps", || declutter::break_lines(pen.out, k, first));
        if !vp.title.is_empty() {
            let s = format!("{}  {}", vp.title, scale_text(vp.scale, spec.units));
            let th = wt.tag + 1.5;
            pen.text(
                [sheet_c[0] - text_w(&s, th) / 2.0, rect[1] + 2.0],
                th,
                0.0,
                &s,
                TITLES,
            );
        }
    }
    // the loops above leave early on a stop: no part of such a sheet is used
    dset::go_on()?;
    Ok(SheetDrawing {
        width: w,
        height: h,
        marks,
        transforms,
        logo: logo_place,
        links: vec![],
    })
}

/// The layers a file of these marks lists: the one of stand-ins only where one is drawn.
fn file_layers(marks: &[(Option<usize>, Mark)]) -> &'static [&'static str] {
    // the last of the list, so the places of the others stay
    let all = marks.iter().any(|(_, m)| mask::layer_of(m) == UNBUILT);
    &LAYERS[..if all { LAYERS.len() } else { UNBUILT }]
}

impl SheetDrawing {
    pub fn to_pdf_sheet(&self) -> pdf::Sheet {
        let items = self
            .marks
            .iter()
            .map(|(_, m)| match m {
                Mark::Line {
                    pts,
                    closed,
                    weight,
                    rgb,
                    layer,
                } => pdf::Item::Polyline {
                    pts: pts.clone(),
                    closed: *closed,
                    weight_mm: *weight,
                    rgb: rgb.unwrap_or(if *layer == HATCH { draw_std::HATCH_GREY } else { [0, 0, 0] }),
                    layer: *layer,
                },
                Mark::Text {
                    pos,
                    h,
                    rot,
                    s,
                    rgb,
                    layer,
                } => pdf::Item::Text {
                    pos: *pos,
                    height_mm: *h,
                    rotation: *rot,
                    string: s.clone(),
                    rgb: rgb.unwrap_or([0, 0, 0]),
                    layer: *layer,
                },
                Mark::Arc { c, r, a0, a1, weight, rgb, layer } => pdf::Item::Arc {
                    c: *c,
                    r: *r,
                    a0: *a0,
                    a1: *a1,
                    weight_mm: *weight,
                    rgb: rgb.unwrap_or(if *layer == HATCH { draw_std::HATCH_GREY } else { [0, 0, 0] }),
                    layer: *layer,
                },
                Mark::Fill {
                    rings,
                    gray,
                    rgb,
                    layer,
                } => pdf::Item::Fill {
                    rings: rings.clone(),
                    rgb: rgb.unwrap_or([*gray; 3]),
                    layer: *layer,
                },
            })
            .collect::<Vec<_>>();
        let mut items = items;
        if let Some(lg) = &self.logo {
            items.push(pdf::Item::Image {
                rect: lg.rect,
                image: lg.image.clone(),
                layer: STAMP,
            });
        }
        pdf::Sheet {
            width_mm: self.width,
            height_mm: self.height,
            layers: file_layers(&self.marks)
                .iter()
                .map(|n| pdf::SheetLayer {
                    name: n.to_string(),
                    visible: true,
                })
                .collect(),
            items,
        }
    }

    pub fn to_pdf(&self) -> Result<Vec<u8>, pdf::PdfError> {
        pdf::export_pdf(&[self.to_pdf_sheet()])
    }

    /// CAD document of the sheet: the whole sheet in paper space (mm), views also in model
    /// space 1:1, m (inverse view transform; annotations in model metres). The DWG export
    /// writes it; the DXF text of it is for tests only.
    pub fn to_dxf(&self) -> dxf::DxfDocument {
        let marks = mask::cut(&self.marks);
        let lw = |w: f64| {
            const OK: [i32; 24] = [
                0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120,
                140, 158, 200, 211,
            ];
            let t = (w * 100.0).round() as i32;
            *OK.iter().min_by_key(|v| (*v - t).abs()).unwrap_or(&0)
        };
        let ent = |m: &Mark, f: &dyn Fn([f64; 2]) -> [f64; 2], k: f64| -> Vec<dxf::Entity> {
            if let Mark::Fill {
                rings,
                gray,
                rgb,
                layer,
            } = m
            {
                // what lies under a mask is cut already; a white fill would be a blot on a dark background
                if *gray == 255 && rgb.is_none() {
                    return vec![];
                }
                return vec![solid_hatch(
                    rings,
                    rgb.unwrap_or([*gray; 3]),
                    &dwg_layers::layer_key(*layer),
                    f,
                )];
            }
            vec![match m {
                Mark::Line {
                    pts,
                    closed,
                    weight,
                    rgb,
                    layer,
                } => {
                    let mut common = dxf::Common::on_layer(&dwg_layers::layer_key(*layer));
                    common.lineweight = Some(lw(*weight));
                    common.true_color = rgb.map(true_color);
                    // grey hatch as a colour index: the DWG version keeps indices, not true colours
                    common.color = (*layer == HATCH && rgb.is_none()).then_some(HATCH_ACI);
                    if pts.len() == 2 && !closed {
                        let (a, b) = (f(pts[0]), f(pts[1]));
                        dxf::Entity::Line(dxf::Line {
                            common,
                            start: [r6(a[0]), r6(a[1]), 0.0],
                            end: [r6(b[0]), r6(b[1]), 0.0],
                        })
                    } else {
                        dxf::Entity::LwPolyline(dxf::LwPolyline {
                            common,
                            flags: i32::from(*closed),
                            vertices: pts
                                .iter()
                                .map(|&p| {
                                    let q = f(p);
                                    dxf::LwVertex {
                                        x: r6(q[0]),
                                        y: r6(q[1]),
                                        ..Default::default()
                                    }
                                })
                                .collect(),
                        })
                    }
                }
                Mark::Text {
                    pos,
                    h,
                    rot,
                    s,
                    rgb,
                    layer,
                } => {
                    let q = f(*pos);
                    let mut common = dxf::Common::on_layer(&dwg_layers::layer_key(*layer));
                    common.true_color = rgb.map(true_color);
                    dxf::Entity::Text(dxf::Text {
                        common,
                        pos: [r6(q[0]), r6(q[1]), 0.0],
                        height: r6(h * k),
                        text: dxf::caret_escape(s),
                        rotation: *rot,
                        style: script_font(s).map(|f| f.0.to_string()),
                    })
                }
                Mark::Arc { c, r, a0, a1, weight, rgb, layer } => {
                    let mut common = dxf::Common::on_layer(&dwg_layers::layer_key(*layer));
                    common.lineweight = Some(lw(*weight));
                    common.true_color = rgb.map(true_color);
                    common.color = (*layer == HATCH && rgb.is_none()).then_some(HATCH_ACI);
                    // the view transform is a similarity: its scale is the length of a unit step
                    let (o, x) = (f(*c), f([c[0] + 1.0, c[1]]));
                    let s = (x[0] - o[0]).hypot(x[1] - o[1]);
                    let turn = (x[1] - o[1]).atan2(x[0] - o[0]).to_degrees();
                    dxf::Entity::Arc(dxf::Arc {
                        common,
                        center: [r6(o[0]), r6(o[1]), 0.0],
                        radius: r6(r * s),
                        start_angle: a0 + turn,
                        end_angle: a1 + turn,
                    })
                }
                Mark::Fill { .. } => unreachable!("handled above"),
            }]
        };
        // a dashed line is one entity with its linetype, as CAD draws and edits it
        let runs = draw_std::dash_runs(&marks);
        let run_at: std::collections::HashMap<usize, &draw_std::DashRun> = runs.iter().map(|r| (r.start, r)).collect();
        let joined = |r: &draw_std::DashRun, f: &dyn Fn([f64; 2]) -> [f64; 2], k: f64| -> Vec<dxf::Entity> {
            let (Mark::Line { pts: p0, weight, rgb, layer, .. }, Mark::Line { pts: p1, .. }) = (&marks[r.start].1, &marks[r.end - 1].1) else {
                return vec![];
            };
            let mut common = dxf::Common::on_layer(&dwg_layers::layer_key(*layer));
            common.lineweight = Some(lw(*weight));
            common.true_color = rgb.map(true_color);
            common.color = (*layer == HATCH && rgb.is_none()).then_some(HATCH_ACI);
            common.linetype = Some(r.name());
            if (k - 1.0).abs() > 1e-12 {
                common.extra.push(dxf::Pair::new(48, format!("{}", r6(k))));
            }
            let (a, b) = (f(p0[0]), f(p1[1]));
            vec![dxf::Entity::Line(dxf::Line { common, start: [r6(a[0]), r6(a[1]), 0.0], end: [r6(b[0]), r6(b[1]), 0.0] })]
        };
        let walk = |of_view: bool| -> Vec<dxf::Entity> {
            let mut out = vec![];
            let mut i = 0;
            while i < marks.len() {
                let (vp, m) = &marks[i];
                type Tf = Box<dyn Fn([f64; 2]) -> [f64; 2]>;
                let tf: Option<(Tf, f64)> = match (of_view, vp) {
                    (false, _) => {
                        let f: Tf = Box::new(|p: [f64; 2]| p);
                        Some((f, 1.0))
                    }
                    (true, Some(k)) => {
                        let (sc, mc, s) = self.transforms[*k];
                        let f: Tf = Box::new(move |p: [f64; 2]| [mc[0] + (p[0] - sc[0]) * s, mc[1] + (p[1] - sc[1]) * s]);
                        Some((f, s))
                    }
                    (true, None) => None,
                };
                if let Some((f, k)) = tf {
                    if let Some(r) = run_at.get(&i) {
                        out.extend(joined(r, &*f, k));
                        i = r.end;
                        continue;
                    }
                    out.extend(ent(m, &*f, k));
                }
                i += 1;
            }
            out
        };
        let mut paper = dxf::Block::new("*Paper_Space");
        paper.entities = walk(false);
        let model = walk(true);
        let ltypes: Vec<dxf::LineType> = {
            let mut seen = std::collections::BTreeMap::new();
            for r in &runs {
                seen.entry(r.name()).or_insert_with(|| r.pattern.clone());
            }
            seen.into_iter()
                .map(|(name, pattern)| dxf::LineType {
                    description: name.replace("OCD_", "").replace('_', " "),
                    name,
                    flags: 0,
                    pattern_length: pattern.iter().map(|v| v.abs()).sum(),
                    pattern,
                    extra: vec![],
                })
                .collect()
        };
        dxf::DxfDocument {
            unread: Default::default(),
            header: vec![
                dxf::HeaderVar {
                    name: "$INSUNITS".into(),
                    values: vec![dxf::Pair::new(70, "6")],
                },
                // without this viewers show all lines with one weight
                dxf::HeaderVar {
                    name: "$LWDISPLAY".into(),
                    values: vec![dxf::Pair::new(290, "1")],
                },
            ],
            ltypes,
            layers: file_layers(&marks)
                .iter()
                .map(|n| dxf::Layer {
                    name: n.to_string(),
                    flags: 0,
                    color: 7,
                    linetype: "Continuous".into(),
                    extra: vec![],
                })
                .collect(),
            // TrueType font: default stroke fonts often lack Cyrillic
            styles: std::iter::once(("Standard", "NotoSans-Regular.ttf"))
                .chain(
                    self.marks
                        .iter()
                        .filter_map(|(_, m)| match m {
                            Mark::Text { s, .. } => script_font(s),
                            _ => None,
                        })
                        .collect::<std::collections::BTreeMap<_, _>>(),
                )
                .map(|(name, font)| dxf::TextStyle {
                    name: name.into(),
                    flags: 0,
                    height: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    font: font.into(),
                    big_font: String::new(),
                    extra: vec![],
                })
                .collect(),
            other_tables: vec![],
            blocks: vec![paper],
            entities: model,
            other_sections: vec![],
        }
    }
}

/// The text style (name, font file) of a line wholly in one script Noto Sans lacks; None:
/// "Standard". The script fonts hold no digit or Latin letter and a TEXT has one style, so a
/// line with those keeps "Standard". Spaces and punctuation do not decide: "Standard" has none
/// of the script's letters, and a line of words would be lost whole.
fn script_font(s: &str) -> Option<(&'static str, &'static str)> {
    const HAN: [(char, char); 2] = [('\u{3400}', '\u{4DBF}'), ('\u{4E00}', '\u{9FFF}')];
    const ARABIC: [(char, char); 5] = [('\u{600}', '\u{6FF}'), ('\u{750}', '\u{77F}'), ('\u{8A0}', '\u{8FF}'), ('\u{FB50}', '\u{FDFF}'), ('\u{FE70}', '\u{FEFC}')];
    const FONTS: [(&str, &str, &[(char, char)]); 8] = [
        ("Arabic", "NotoSansArabic.ttf", &ARABIC),
        ("Hebrew", "NotoSansHebrew.ttf", &[('\u{590}', '\u{5FF}'), ('\u{FB1D}', '\u{FB4F}')]),
        ("Thai", "NotoSansThai.ttf", &[('\u{E00}', '\u{E7F}')]),
        ("Devanagari", "NotoSansDevanagari.ttf", &[('\u{900}', '\u{97F}')]),
        ("Bengali", "NotoSansBengali.ttf", &[('\u{980}', '\u{9FF}')]),
        ("Korean", "NotoSansKR.ttf", &[('\u{AC00}', '\u{D7AF}'), ('\u{1100}', '\u{11FF}'), ('\u{3130}', '\u{318F}')]),
        ("Chinese", "NotoSansSC.ttf", &HAN),
        ("Japanese", "NotoSansJP.ttf", &[('\u{3040}', '\u{30FF}'), HAN[0], HAN[1]]),
    ];
    let said = || s.chars().filter(|c| !c.is_whitespace() && !c.is_ascii_punctuation());
    let within = |r: &[(char, char)]| said().all(|c| r.iter().any(|r| (r.0..=r.1).contains(&c)));
    FONTS.iter().find(|f| said().next().is_some() && within(f.2)).map(|f| (f.0, f.1))
}

/// Characters a DWG layout name must not hold.
const LAYOUT_FORBIDDEN: &[char] = &['<', '>', '/', '\\', '"', ':', ';', '?', '*', '|', ',', '=', '`'];

/// Layout name of a sheet: `<number> <name>`, the characters CAD refuses replaced, at most
/// 255 characters, unique among `taken` (case-insensitive) by a ` (2)`, ` (3)` ... suffix.
pub fn layout_name(number: &str, name: &str, taken: &[String]) -> String {
    let raw = format!("{} {}", number.trim(), name.trim());
    let mut base: String = raw
        .trim()
        .chars()
        .map(|c| if LAYOUT_FORBIDDEN.contains(&c) || c.is_control() { '_' } else { c })
        .take(240)
        .collect();
    if base.trim().is_empty() || base.eq_ignore_ascii_case("model") {
        base = format!("Sheet {base}").trim().to_string();
    }
    let free = |n: &str| !taken.iter().any(|t| t.to_lowercase() == n.to_lowercase());
    if free(&base) {
        return base;
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| free(n))
        .unwrap_or(base)
}

/// Sheets as one DWG file (AC1015), each sheet a layout of its own in the given order, the
/// first one active. One sheet also keeps its views in model space as its DXF does; with
/// several, model space stays empty (their views would lie on top of each other) and the
/// log says so. Returns the file, the writer's report and the export log lines.
pub fn to_dwg(
    sheets: &[(&str, &str, &SheetDrawing)],
) -> Result<(Vec<u8>, crate::dwg::DwgWriteReport, Vec<String>), String> {
    to_dwg_on(sheets, None)
}

/// Adds the line types and text styles `doc` lacks; DWG and DXF names do not tell case apart.
fn take_missing(doc: &mut dxf::DxfDocument, ltypes: Vec<dxf::LineType>, styles: Vec<dxf::TextStyle>) {
    for t in ltypes {
        if !doc.ltypes.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) {
            doc.ltypes.push(t);
        }
    }
    for s in styles {
        if !doc.styles.iter().any(|x| x.name.eq_ignore_ascii_case(&s.name)) {
            doc.styles.push(s);
        }
    }
}

/// [`to_dwg`] on the layers of `layers`.
pub fn to_dwg_on(
    sheets: &[(&str, &str, &SheetDrawing)],
    layers: Option<&LayerTable>,
) -> Result<(Vec<u8>, crate::dwg::DwgWriteReport, Vec<String>), String> {
    let Some(((n0, m0, first), rest)) = sheets.split_first() else {
        return Err("no sheet to export".into());
    };
    let mut doc = first.to_dxf();
    let mut names = vec![layout_name(n0, m0, &[])];
    let mut blocks = vec!["*Paper_Space".to_string()];
    let mut sizes = vec![[first.width, first.height]];
    for (i, (number, name, s)) in rest.iter().enumerate() {
        let mut d = s.to_dxf();
        let Some(mut paper) = d.blocks.drain(..).find(|b| b.name.eq_ignore_ascii_case("*Paper_Space")) else {
            continue;
        };
        paper.name = format!("*Paper_Space{i}");
        blocks.push(paper.name.clone());
        sizes.push([s.width, s.height]);
        names.push(layout_name(number, name, &names));
        doc.blocks.push(paper);
        for l in d.layers {
            if !doc.layers.iter().any(|x| x.name == l.name) {
                doc.layers.push(l);
            }
        }
        // and its dash patterns, else its hidden lines come out solid
        take_missing(&mut doc, d.ltypes, d.styles);
    }
    let mut log = vec![];
    if sheets.len() > 1 && !doc.entities.is_empty() {
        doc.entities.clear();
        log.push(format!(
            "model space left empty: {} sheets, each in its own layout",
            sheets.len()
        ));
    }
    let pairs: Vec<(&str, &str)> = blocks.iter().map(|b| b.as_str()).zip(names.iter().map(|n| n.as_str())).collect();
    if let Some(t) = layers {
        t.apply(&mut doc);
    }
    let papers: Vec<(&str, [f64; 2])> = blocks.iter().map(|b| b.as_str()).zip(sizes).collect();
    let (bytes, rep) = crate::dwg::write_bytes_sheets(&doc, &pairs, &papers).map_err(|e| e.to_string())?;
    log.extend(rep.log());
    let logos = sheets.iter().filter(|s| s.2.logo.is_some()).count();
    if logos > 0 {
        log.push(format!("logo picture in the title block: {logos} not written (not supported by the DWG export)"));
    }
    Ok((bytes, rep, log))
}
