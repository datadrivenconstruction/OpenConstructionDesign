// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan items of the ribbon's modify, level, room and footing tools: move, copy, rotate, mirror,
//! scale, array, offset, split, pin, flip, join, levels, rooms in every closed region and
//! footings under columns. Each resolves on the copy and calls the very function the
//! interactive command calls (`modify_tools.rs`, `clip_tools.rs`, `grips_opening.rs`,
//! `editor/levels.rs`, `tools/room.rs`, `tools/structx.rs`), so a draft and the ribbon cannot
//! drift apart. Lengths are metres, angles degrees counter-clockwise.

use super::exec::ModelStep;
use super::plan::{push, resolve_change, CompileCx, PlanError, Targets};
use super::rel_value::Skip;
use super::sets::Key;
use ddc_ai::registry::{CmdError, ErrorCode};
use super::form_cmds::{FormEdit, MassEditArgs, MassMakeArgs};
use ddc_model::{
    Edit,
    LoadFilters,
    AlignEdge, Error, FootingSpec, LineAt, MeasureAnchor, MeasureKind, MeasureSpec, Model,
    ModifyError, Reference, RoomSpec, Spacing, Target, TopoSpec, ViewKey,
};

pub type P2 = (f64, f64);
/// Rows a step created: (table, id), in the model's order.
pub type Made = Vec<(&'static str, i64)>;

/// An act on a target.
#[derive(Clone, Debug, PartialEq)]
pub enum ModifyAct {
    /// Plan offset, then a lift; the move tool moves in plan, the 3D gizmo lifts.
    Move { by: (f64, f64, f64) },
    /// One copy per offset `(dx, dy, dz)`; a `dz` raises the copy.
    Copy { by: Vec<(f64, f64, f64)> },
    Rotate { center: P2, deg: f64, copy: bool },
    Mirror { a: P2, b: P2, copy: bool },
    Scale { center: P2, factor: f64, copy: bool },
    /// `count` instances including the original; `fit`: `step` runs from the first to the last.
    ArrayLinear { count: usize, step: P2, fit: bool },
    /// `count` instances including the original over `deg` (360: a full turn).
    ArrayRadial { count: usize, center: P2, deg: f64 },
    /// A parallel wall or line element `dist` to the left or right of the axis.
    Offset { dist: f64, left: bool },
    /// The wall or line element splits at the point of its axis nearest to `at`.
    Split { at: P2 },
    /// The slab splits by the line a→b in two slabs of its type, values and openings.
    SplitSlab { a: P2, b: P2 },
    /// The wall divides into `parts` equal lengths of its axis.
    Divide { parts: usize },
    /// Both lines end at their corner; the part at its point stays.
    Trim { at: (P2, P2) },
    /// The first line ends on the second, which stays; the points as for the trim tool's clicks.
    Extend { at: (P2, P2) },
    /// The first line moves across onto the second.
    Align { at: (P2, P2) },
    Pin(bool),
    /// Marked demolished in the phase (`phase_ui::demolish_in_phase`).
    Demolish { phase: i64 },
    /// Doors and windows: the hinge side (`hand`) or the facing.
    Flip { hand: bool },
    /// Geometry joins among two or more elements.
    Join(JoinMode),
    /// Instances, masses, solids and meshes become one family and one instance of it; the name
    /// is fixed on the copy.
    MakeFamily { name: Option<String> },
    /// The target storey is copied onto `count` new levels `step` metres apart, each named from
    /// `name` (`{n}` = its storey number, the source being 1).
    RepeatStorey { count: usize, step: f64, name: String },
    /// The target and the groups it belongs to whole become one new group (`Model::group_create`).
    Group { name: Option<String> },
    /// The instances the target belongs to are ungrouped.
    Ungroup,
    /// The target joins (`add`) or leaves instance `inst`; the other instances follow.
    GroupMembers { inst: i64, add: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinMode {
    /// Joins every overlapping pair not joined yet.
    Join,
    /// Unjoins every joined pair.
    Unjoin,
    /// Swaps which element of each joined pair cuts the other.
    Switch,
    /// Makes wall pieces of one line or circle one wall.
    OneWall,
}

impl ModifyAct {
    /// The interactive command that runs the same call.
    pub fn ui_command(&self) -> &'static str {
        match self {
            ModifyAct::Move { .. } => "mod.move",
            ModifyAct::Copy { .. } => "mod.copy",
            ModifyAct::Rotate { .. } => "mod.rotate",
            ModifyAct::Mirror { .. } => "mod.mirror",
            ModifyAct::Scale { .. } => "mod.scale",
            ModifyAct::ArrayLinear { .. } | ModifyAct::ArrayRadial { .. } => "mod.array",
            ModifyAct::Offset { .. } => "mod.offset",
            ModifyAct::Split { .. } | ModifyAct::SplitSlab { .. } => "mod.split",
            ModifyAct::Divide { .. } => "mod.divide",
            ModifyAct::Trim { .. } => "mod.trim",
            ModifyAct::Extend { .. } => "mod.extend",
            ModifyAct::Align { .. } => "mod.align",
            ModifyAct::Pin(true) => "mod.pin",
            ModifyAct::Pin(false) => "mod.unpin",
            ModifyAct::Demolish { .. } => "mod.demolish",
            ModifyAct::Flip { hand: true } => "edit.flip_hand",
            ModifyAct::Flip { hand: false } => "edit.flip_facing",
            ModifyAct::Join(JoinMode::Join) => "mod.join",
            ModifyAct::Join(JoinMode::Unjoin) => "mod.unjoin",
            ModifyAct::Join(JoinMode::Switch) => "mod.switch_join",
            ModifyAct::Join(JoinMode::OneWall) => "mod.unite",
            ModifyAct::MakeFamily { .. } => "mod.family_make",
            ModifyAct::RepeatStorey { .. } => "edit.paste_levels",
            ModifyAct::Group { .. } => "mod.group",
            ModifyAct::Ungroup => "mod.ungroup",
            ModifyAct::GroupMembers { .. } => "mod.group_finish",
        }
    }
}

/// What `edit_boundary_links` does to an outline.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkAct {
    /// The edges follow these walls (`EdgeLink`s made as Pick walls makes them).
    Link(Vec<ddc_model::EdgeLink>),
    /// The edges stop following; empty: all.
    Unlink(Vec<usize>),
    AcceptLost,
    /// Floor edges lying on walls follow them.
    OnWalls,
}

/// What `set_loads` does to the elements of its target.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadChange {
    /// The targets are filled when the plan is compiled.
    Set(Box<ddc_model::LoadSet>),
    Delete { case: Option<String>, kind: Option<String> },
}

use super::load_answer::put as load_answer;
pub(super) use super::load_answer::take as take_load_answer;

/// Resolves the query of every `filter:` load target with the engine the assistant's filters use.
pub(crate) fn load_filters(ed: &crate::editor::Editor) -> LoadFilters {
    let mut out: LoadFilters = vec![];
    for l in ed.model.loads(None).unwrap_or_default() {
        let Some(q) = l.target.strip_prefix("filter:") else { continue };
        if out.iter().any(|f| f.0 == q) {
            continue;
        }
        let keys = super::plan::filter_keys(ed, q)
            .map(|keys| keys.iter().filter_map(|k| ddc_model::load_key(k.table(), k.id)).collect())
            .map_err(|_| "the query could not be run".to_string());
        out.push((q.to_string(), keys));
    }
    out
}

/// Changes the loads of `rows` and says how many, and the tonnes per load case on them.
fn loads_step(
    m: &mut Model,
    rows: &[(String, i64)],
    change: &LoadChange,
    filters: &LoadFilters,
) -> Result<(), Error> {
    let none = |why: &str| Error::Invalid(format!("nothing to change: {why}"));
    let did = match change {
        LoadChange::Set(set) => {
            let mut set = (**set).clone();
            set.targets = rows.to_vec();
            set.filters = filters.clone();
            let done = m.set_loads(&set)?;
            if !done.refused.is_empty() {
                let list: Vec<String> =
                    done.refused.iter().take(10).map(|r| format!("{}:{} ({})", r.0, r.1, r.2)).collect();
                return Err(Error::Invalid(format!(
                    "no load was written; {} element(s) refused: {}",
                    done.refused.len(),
                    list.join(", ")
                )));
            }
            let held: Vec<String> =
                done.held.iter().take(10).map(|h| format!("{}:{} ({})", h.0, h.1, h.2)).collect();
            let held = if done.held.is_empty() {
                String::new()
            } else {
                format!("; not written on {} element(s): {}", done.held.len(), held.join(", "))
            };
            if done.changed == 0 && done.held.is_empty() {
                return Err(none("every element has this load already"));
            }
            if done.changed == 0 {
                return Err(Error::Invalid(format!("no load was written{held}")));
            }
            format!("{} element load(s) set, {} already so{held}", done.changed, done.same)
        }
        LoadChange::Delete { case, kind } => {
            let n = m.delete_loads(rows, case.as_deref(), kind.as_deref())?;
            if n == 0 {
                return Err(none("no such load on these elements"));
            }
            format!("{n} element load(s) removed")
        }
    };
    let mut per_case: Vec<(String, f64)> = vec![];
    let mut from: Vec<String> = vec![];
    for r in m.load_rows_with(Some(rows), filters)? {
        if let Some(q) = &r.filter {
            if !from.contains(q) {
                from.push(q.clone());
            }
        }
        match per_case.iter_mut().find(|c| c.0 == r.case) {
            Some(c) => c.1 += r.force,
            None => per_case.push((r.case, r.force)),
        }
    }
    let total: Vec<String> = per_case.iter().map(|c| format!("{} {:.2} t", c.0, c.1 / 9806.65)).collect();
    let on = if total.is_empty() { "no load".to_string() } else { total.join(", ") };
    let from = match from.is_empty() {
        true => String::new(),
        false => format!(", including load(s) from filter {}", from.join("; ")),
    };
    load_answer(format!("{did}; on these elements now: {on} (downwards{from})"));
    Ok(())
}

/// An act with no element target: levels and automatic rooms.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolAct {
    /// A picture that goes under the plan when the draft is applied.
    Picture(std::sync::Arc<super::place_underlay::Placed>),
    AddLevel { name: String, elevation: f64 },
    /// The georeference (`Model::edit_georef`); a value left out stays.
    Georef(ddc_model::GeoEdit),
    /// The project length unit (`Model::set_project_length_unit`); None: the metre.
    LengthUnit(Option<String>),
    /// The display units, `metric` or `imperial` (`Model::set_display_units`).
    DisplayUnits(String),
    /// A fitting on one run as the "Insert fitting" window makes it; `dn` is the catalog DN of
    /// a pipe after the cut, `on` overrides the cap toggle.
    MepFitting {
        run: i64,
        kind: crate::fitting_insert::Kind,
        at: f64,
        dn: Option<u32>,
        w: f64,
        h: f64,
        end: u8,
        on: Option<bool>,
    },
    /// A circuit edit as the circuits window applies it.
    EditCircuit { id: i64, change: crate::circuit_edit::Change },
    /// A category shown or hidden in one view, as the visibility window does.
    ViewVisibility { view: ddc_model::ViewKey, category: &'static str, visible: bool },
    /// Elements hidden in one view; no rows: everything hidden there is shown again.
    ViewHidden { view: ddc_model::ViewKey, rows: Vec<(String, i64)> },
    /// A view's crop region; `None` clears it. `part`: the dependent view of that plan it is set on.
    ViewCrop { view: ddc_model::ViewKey, part: Option<i64>, crop: Option<Option<[f64; 4]>>, far: Option<f64> },
    /// A saved 3D view added, or the one of that name replaced.
    View3dSave(Box<ddc_model::View3dSpec>),
    /// A saved 3D view deleted.
    View3dDelete(i64),
    /// `None` keeps the current value.
    EditLevel { id: i64, name: Option<String>, elevation: Option<f64> },
    DeleteLevel { id: i64 },
    /// The Properties panel's view fields (`view_props::write`).
    SetViewProps { view: ddc_model::ViewKey, patch: crate::view_props::Patch },
    /// A section along a→b looking to its left (`flip`: right), `depth` metres deep.
    /// `steps` as [`ddc_model::SectionSpec::steps`] of the line a-b, before `flip`.
    CreateSection { a: P2, b: P2, flip: bool, depth: f64, steps: Vec<P2> },
    /// A room in every closed region of the level with no room in it.
    /// `kind`: spec word of the room kind written as the `RoomKind` property; empty for none.
    PlaceRooms { level: i64, height: f64, name: String, kind: String },
    /// A whole described scene (`scene_cmd`): new levels, cleared levels, then its elements.
    AuthorScene(Box<super::scene_cmd::Scene>),
    /// A whole room: boundary walls, floor slab, room, doors and windows (`room_cmd`).
    CreateRoom(super::room_cmd::RoomArgs),
    /// Doors and windows of each target get the hinge jamb and the side asked in words.
    Hand(Vec<(Targets, super::hand::Hand)>),
    /// The default footing under every column of the level that has none.
    FootingsUnderColumns { level: i64 },
    /// Auto dimensions (`dims`) and tags of categories `cats` on each level, as the Annotate
    /// tab makes them.
    Annotate { levels: Vec<i64>, dims: bool, cats: Vec<ddc_model::TagCat>, leader: bool, number: Option<ddc_model::MarkPrefix> },
    /// A revision cloud around `ring` on `view`, marked with the revision `revision` names.
    RevisionCloud { view: ddc_model::AnnoView, ring: Vec<(f64, f64)>, revision: String },
    /// A toposolid through survey points, as the terrain tool makes it.
    Terrain(TopoSpec),
    /// Survey points or boundary of a toposolid, as the terrain tools edit them.
    TopoEdit { topo: i64, edit: super::terrain_cmds::TopoEdit },
    /// Compass elevations or a sheet copy, as the view commands make them.
    Views(super::views_cmds::ViewsStep),
    /// A viewport moved or rescaled on its sheet (`place_viewport`), checked against its drawing area.
    Viewport { id: i64, def: ddc_model::ViewportDef },
    /// Views and tables put on, moved between or taken off sheets (`edit_sheets`).
    Sheets(Box<super::sheet_edit::SheetsStep>),
    /// Prose and stated facts of the text documents, and their sheets (`write_documents`).
    Documents(Box<super::doc_tool::DocStep>),
    /// Dimension chains on a section or elevation (`dimension_view`).
    ViewDims(Box<super::sheet_tools::DimsStep>),
    /// Zones and keynotes (`cover_cmds`).
    Cover(super::cover_cmds::CoverOp),
    /// A strip footing or raft command (`build_tools`).
    Build(super::build_tools::BuildStep),
    /// A saved measurement; the pins resolve on the copy.
    Measure { kind: MeasureKind, view: ViewKey, anchors: Vec<MeasureAnchor>, label: String },
    /// Replace all of Find and replace.
    ReplaceText(super::text_cmds::ReplaceStep),
    /// The work wanted or a fact it needs (`scope_tools`).
    Scope(super::scope_tools::ScopeEdit),
    /// One history step on a mass; the faces resolve on the copy.
    MassEdit { mass: i64, args: MassEditArgs },
    /// Elements or paint from a mass, as its mass tools make them.
    MassMake { mass: i64, args: MassMakeArgs },
    /// A component family from the mass's feature timeline.
    TimelineFamily { mass: i64, name: Option<String> },
    /// A material's look: library class (`material_look::LOOKS` key), colour 0xRRGGBB, built-in
    /// texture with tile size in metres. `None` keeps what the material has.
    SetMaterial {
        name: String,
        look: Option<String>,
        color: Option<u32>,
        texture: Option<(String, Option<f64>)>,
        surface: ddc_model::MaterialSurface,
        /// Price of one unit of the material, and the volume of one piece with its joint (m3).
        rate: Option<ddc_model::MaterialRate>,
        piece_m3: Option<f64>,
    },
    /// Elements of a kind without a plan item of its own (`elem_create`).
    ElemCreate { table: &'static str, items: Vec<serde_json::Map<String, serde_json::Value>> },
    /// One parameter of one element through the element API (`elem::api`).
    ElemSet { table: &'static str, id: i64, name: String, value: String, scope: ddc_model::TypeScope },
    /// Another type for one element, or with `new_name` a copy of its type for it alone.
    ElemType { table: &'static str, id: i64, to: Option<i64>, new_name: Option<String> },
    /// A component or door/window fill put on a library family that is loaded in the same step.
    FamilySwap { table: &'static str, id: i64, family: String },
    /// A nested part of one element shown as another family or type (`None`: back to the type's).
    NestSwap { table: &'static str, id: i64, nest: String, to: Option<String> },
    /// A type or an MEP system edited through `elem::type_edit` (the type dialog's path).
    TypeEdit { target: crate::elem::type_edit::Target, edit: crate::elem::type_edit::TypeEdit },
    /// Instance b moved so its connector meets the one of a (component, connector name).
    Mate { a: (i64, String), b: (i64, String) },
    /// New MEP systems (name, kind).
    AddSystems(Vec<(String, ddc_model::SystemKind)>),
    /// Every run of a system sized to a limit; the sizes are fixed on the copy.
    SizeSystem { system: i64, limit: ddc_model::MepLimit },
    /// Citation of value `name` on row (`table`, `id`); `None` clears it.
    SetValueSource { table: String, id: i64, name: String, src: Option<ddc_model::value_source::Source> },
    /// Lock (`on`) or unlock of value `name` on row (`table`, `id`), as Lock value does.
    ParamLock { table: String, id: i64, name: String, on: bool },
    /// Save, delete or select a stamp template (`ddc_io::sheets::apply_stamp_edit`).
    Stamp(ddc_io::sheets::StampEdit),
    /// A new instance of `group` centred at (x, y) on `level`, turned `deg`, as Place group does.
    GroupPlace { group: i64, level: i64, x: f64, y: f64, deg: f64 },
    /// A group definition without instances deleted, as Delete group does.
    GroupDelete { group: i64 },
    /// Outline edges of `host` that follow walls: linked, released or lost ones accepted.
    BoundaryLinks { host: ddc_model::SketchHost, act: LinkAct },
    /// A tag on each host, in the view of its level, as the Tag tool's click.
    Tags { hosts: Vec<(ddc_model::TagHost, i64)>, leader: bool },
    /// Marks in order, as the Number tool's clicks.
    Marks(Vec<(ddc_model::TagHost, String)>),
    /// One size of a family part from instance `inst` (`family_part`), value in metres.
    FamilyPart {
        inst: i64,
        dim: ddc_model::PartDim,
        value: f64,
        scope: ddc_model::PartScope,
        driven: ddc_model::Driven,
    },
    /// A type's new name; its instances stay on it.
    RenameType { kind: ddc_model::TypeKind, id: i64, name: String },
    /// Copies of a door or window along its wall, as the Distribute tool lays them
    /// (`modify_tools::distribute::apply`).
    Distribute { opening: i64, n: usize, mode: ddc_model::DistMode, link: bool },
    /// Heating and cooling loads written to these rooms (all when `None`).
    RoomLoads { rooms: Option<Vec<i64>> },
    /// Gravity loads set on or taken off the elements of a target.
    Loads { target: Targets, change: LoadChange },
    /// A section or elevation under a new name (the browser's Rename on its row).
    RenameView { id: i64, name: String },
    /// Meshes become native elements as the conversion window does; a mesh whose best fit is
    /// not consistent with its category or sure enough to `min_conf` stays a mesh.
    ConvertMeshes { meshes: Vec<i64>, min_conf: f64, keep: bool },
    /// The 3D join, unjoin and cut of two elements `(table, id)`; a cut is `first` cutting `second`.
    JoinGeometry { op: GeomOp, first: (String, i64), second: (String, i64) },
    /// The spikes of a slab, ceiling or shaft outline go (`Model::clean_*_outline`).
    CleanOutline { table: String, id: i64 },
    /// Dimensions, notes, match, paste and cut (`draft_cmds`).
    Draft(super::draft_cmds::DraftAct),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeomOp {
    Join,
    Unjoin,
    Cut,
}

/// A resolved step: every value fixed on the copy, so Apply replays exactly the preview.
#[derive(Clone, Debug)]
pub enum ToolStep {
    /// `rows`: the targets' (table, id), for pins and flips.
    Act { targets: Vec<Target>, rows: Vec<(&'static str, i64)>, act: ModifyAct },
    AddLevel { name: String, elevation: f64 },
    Georef(ddc_model::GeoEdit),
    LengthUnit(Option<String>),
    DisplayUnits(String),
    /// Says that the density of a material row just made is the build-up catalogue's.
    CatalogueDensity { name: String, si: f64 },
    MepFitting(crate::fitting_insert::Fit),
    EditCircuit { id: i64, spec: ddc_model::CircuitSpec },
    ViewVisibility { view: ddc_model::ViewKey, category: &'static str, visible: bool },
    ViewHidden { view: ddc_model::ViewKey, rows: Vec<(String, i64)> },
    ViewCrop { view: ddc_model::ViewKey, part: Option<i64>, crop: Option<Option<[f64; 4]>>, far: Option<f64> },
    View3dSave(Box<ddc_model::View3dSpec>),
    View3dDelete(i64),
    EditLevel { id: i64, name: String, elevation: f64 },
    DeleteLevel(i64),
    ViewProps { view: ddc_model::ViewKey, patch: crate::view_props::Patch },
    Section(ddc_model::SectionSpec),
    /// The rooms, and the kind word each takes as its `RoomKind` property (empty: none).
    AddRooms(Vec<RoomSpec>, String),
    Room(super::room_cmd::RoomBuild),
    Footings { columns: Vec<i64>, spec: FootingSpec },
    Annotate { levels: Vec<i64>, dims: bool, cats: Vec<ddc_model::TagCat>, leader: bool, number: Option<ddc_model::MarkPrefix> },
    RevisionCloud { view: ddc_model::AnnoView, ring: Vec<(f64, f64)>, revision: String },
    AddTerrain(TopoSpec),
    /// A generated terrain redrawn in place: the id stays, with its pads and regions.
    SetTerrain(i64, TopoSpec),
    TopoEdit { topo: i64, step: super::terrain_cmds::TopoStep },
    Views(super::views_cmds::ViewsStep),
    Viewport { id: i64, def: ddc_model::ViewportDef },
    Sheets(Box<super::sheet_edit::SheetsStep>),
    Documents(Box<super::doc_tool::DocStep>),
    ViewDims(Box<super::sheet_tools::DimsStep>),
    Cover(super::cover_cmds::CoverOp),
    Build(super::build_tools::BuildStep),
    AddMeasure(MeasureSpec),
    ReplaceText(super::text_cmds::ReplaceStep),
    Scope(super::scope_tools::ScopeEdit),
    MassForm { mass: i64, edit: FormEdit },
    MassMake { mass: i64, args: MassMakeArgs, tag: Option<u32> },
    TimelineFamily { mass: i64, name: String },
    /// The material row as it will be written, and its texture slot when one is set.
    SetMaterial {
        spec: ddc_model::MaterialSpec,
        texture: Option<ddc_model::MaterialTexture>,
        surface: ddc_model::MaterialSurface,
        rate: Option<ddc_model::MaterialRate>,
        piece_m3: Option<f64>,
    },
    /// The price and the piece volume of a material, its look untouched.
    SetRate { name: String, rate: Option<ddc_model::MaterialRate>, piece_m3: Option<f64> },
    ElemCreate { table: &'static str, items: Vec<serde_json::Map<String, serde_json::Value>> },
    ElemSet { table: &'static str, id: i64, name: String, value: String, scope: ddc_model::TypeScope },
    ElemType { table: &'static str, id: i64, to: Option<i64>, new_name: Option<String> },
    FamilySwap { table: &'static str, id: i64, family: String },
    NestSwap { table: &'static str, id: i64, nest: String, to: Option<String> },
    /// A family parameter of component `inst`, written as the Properties panel writes it.
    FamParam { inst: i64, fid: i64, name: String, text: String },
    TypeEdit(crate::elem::type_edit::Checked),
    Mate { a: (i64, String), b: (i64, String) },
    AddSystems(Vec<(String, ddc_model::SystemKind)>),
    SizeSystem { system: i64, sizes: Vec<ddc_model::MepSize> },
    SetValueSource { table: String, id: i64, name: String, src: Option<ddc_model::value_source::Source> },
    ParamLock { table: String, id: i64, name: String, on: bool },
    Stamp(ddc_io::sheets::StampEdit),
    GroupPlace { group: i64, level: i64, x: f64, y: f64, deg: f64 },
    GroupDelete { group: i64 },
    BoundaryLinks { host: ddc_model::SketchHost, act: LinkAct },
    Tags { hosts: Vec<(ddc_model::TagHost, i64)>, leader: bool },
    Marks(Vec<(ddc_model::TagHost, String)>),
    /// One size of a family part from instance `inst` (`family_part`), value in metres.
    FamilyPart {
        inst: i64,
        dim: ddc_model::PartDim,
        value: f64,
        scope: ddc_model::PartScope,
        driven: ddc_model::Driven,
    },
    RenameType { kind: ddc_model::TypeKind, id: i64, name: String },
    Distribute { opening: i64, n: usize, mode: ddc_model::DistMode, link: bool },
    RoomLoads { rooms: Option<Vec<i64>> },
    Loads { rows: Vec<(String, i64)>, change: LoadChange, filters: LoadFilters },
    RenameView { id: i64, name: String },
    /// Each mesh with the fit it converts by.
    ConvertMeshes { items: Vec<(i64, ddc_geom::mesh_fit::Fit)>, keep: bool },
    JoinGeometry { op: GeomOp, first: (String, i64), second: (String, i64) },
    CleanOutline { table: String, id: i64 },
    Draft(super::draft_cmds::DraftStep),
}

/// The model target of a plan key; `None` for a category the modify tools do not change.
/// Grids, reference planes and annotations of a mirrored building: when every wall and column
/// moves they move too; grids the mirrored part stands on and that stay are named.
fn mirror_datums(
    cx: &mut CompileCx<'_>,
    copy: bool,
    targets: &mut Vec<Target>,
    rows: &mut Vec<(&'static str, i64)>,
) -> Result<(), PlanError> {
    let ids = |m: &Model, table: &str| -> Result<Vec<i64>, PlanError> {
        let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id"))?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    };
    let moved = |t: &str, id: i64, targets: &[Target]| match t {
        "wall" => targets.contains(&Target::Wall(id)),
        _ => targets.contains(&Target::Column(id)),
    };
    let (walls, cols) = (ids(&cx.ed.model, "wall")?, ids(&cx.ed.model, "col")?);
    let whole = !(walls.is_empty() && cols.is_empty())
        && walls.iter().all(|&i| moved("wall", i, targets))
        && cols.iter().all(|&i| moved("col", i, targets));
    if whole && !copy {
        let datums: [(&'static str, fn(i64) -> Target); 3] =
            [("grid", Target::Grid), ("ref_plane", Target::RefPlane), ("anno", Target::Anno)];
        for (table, make) in datums {
            // notes of sections and sheets live in their own plane: only plan notes mirror
            let found = match table {
                "anno" => ids(&cx.ed.model, "anno WHERE view_kind='plan'")?,
                _ => ids(&cx.ed.model, table)?,
            };
            for id in found {
                cx.skips.retain(|s| !(s.id == id && s.cat == table));
                if !targets.contains(&make(id)) {
                    targets.push(make(id));
                    rows.push((table, id));
                    cx.declared.insert((table.to_string(), id));
                }
            }
        }
        return Ok(());
    }
    // the grids through a wall end or a column of the mirrored part
    let mut points: Vec<(f64, f64)> = vec![];
    for t in targets.iter() {
        match *t {
            Target::Wall(id) => {
                let sql = "SELECT ax, ay, bx, by FROM wall WHERE id=?1";
                let w: (f64, f64, f64, f64) =
                    cx.ed.model.sql().query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                points.extend([(w.0, w.1), (w.2, w.3)]);
            }
            Target::Column(id) => {
                let sql = "SELECT x, y FROM col WHERE id=?1";
                points.push(cx.ed.model.sql().query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?)))?);
            }
            _ => {}
        }
    }
    for id in ids(&cx.ed.model, "grid")? {
        if targets.contains(&Target::Grid(id)) {
            continue;
        }
        let sql = "SELECT ax, ay, bx, by FROM grid WHERE id=?1";
        let g: (f64, f64, f64, f64) =
            cx.ed.model.sql().query_row(sql, [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let (dx, dy) = (g.2 - g.0, g.3 - g.1);
        let len = dx.hypot(dy);
        let on = len > 0.0 && points.iter().any(|p| ((p.0 - g.0) * dy - (p.1 - g.1) * dx).abs() / len < 0.01);
        if on {
            cx.skips.retain(|s| !(s.id == id && s.cat == "grid"));
            let why = if copy {
                "grid not copied with the mirrored copy: add the copy's grids"
            } else {
                "grid stayed: only part of the building was mirrored; name the grid to move it too"
            };
            cx.skips.push(Skip { cat: "grid".to_string(), id, why: why.to_string() });
        }
    }
    Ok(())
}

pub fn target_of(k: &Key) -> Option<Target> {
    let id = k.id;
    Some(match k.cat {
        "wall" => Target::Wall(id),
        "door" | "window" | "opening" => Target::Opening(id),
        "curtain" => Target::Curtain(id),
        "floor" => Target::Slab(id),
        "room" => Target::Room(id),
        "column" => Target::Column(id),
        "beam" => Target::Beam(id),
        "roof" => Target::Roof(id),
        "ceiling" => Target::Ceiling(id),
        "stair" => Target::Stair(id),
        "railing" => Target::Railing(id),
        "mep" => Target::MepRun(id),
        "comp" => Target::Component(id),
        "shaft" => Target::Shaft(id),
        "grid" => Target::Grid(id),
        "imported" => Target::Mesh(id),
        _ => match crate::elem::by_table(k.table())?.target {
            crate::elem::Cap::Yes(t) => t(id),
            crate::elem::Cap::No(_) => return None,
        },
    })
}

/// (category word, table, id) of a model target the assistant can name.
pub fn key_of(t: Target) -> Option<(&'static str, &'static str, i64)> {
    Some(match t {
        Target::Wall(i) => ("wall", "wall", i),
        Target::Opening(i) => ("opening", "opening", i),
        Target::Curtain(i) => ("curtain", "curtain_wall", i),
        Target::Slab(i) => ("floor", "slab", i),
        Target::Room(i) => ("room", "room", i),
        Target::Column(i) => ("column", "col", i),
        Target::Beam(i) => ("beam", "beam", i),
        Target::Roof(i) => ("roof", "roof", i),
        Target::Ceiling(i) => ("ceiling", "ceiling", i),
        Target::Stair(i) => ("stair", "stair", i),
        Target::Railing(i) => ("railing", "railing", i),
        Target::MepRun(i) => ("mep", "mep_run", i),
        Target::Component(i) => ("comp", "comp", i),
        Target::Shaft(i) => ("shaft", "shaft", i),
        Target::Grid(i) => ("grid", "grid", i),
        Target::Mesh(i) => ("imported", "mesh", i),
        Target::Solid(i) => ("solid", "solid", i),
        Target::Mass(i) => ("mass", "mass", i),
        Target::Topo(i) => ("toposolid", "toposolid", i),
        Target::Footing(i) => ("iso_footing", "iso_footing", i),
        Target::StripFooting(i) => ("strip_footing", "strip_footing", i),
        Target::Raft(i) => ("raft", "raft", i),
        Target::Brace(i) => ("brace", "brace", i),
        Target::Truss(i) => ("truss", "truss", i),
        Target::BeamSystem(i) => ("beam_system", "beam_system", i),
        Target::Ramp(i) => ("ramp", "ramp", i),
        Target::Zone(i) => ("zone", "zone", i),
        Target::RefPlane(i) => ("ref_plane", "ref_plane", i),
        Target::RoomSep(i) => ("room_sep", "room_sep", i),
        Target::Anno(i) => ("anno", "anno", i),
        Target::View(_) | Target::Dim(_) => return None,
    })
}

/// The category word of a created row's table, for the answer's references.
pub fn cat_of_table(table: &str) -> &str {
    match table {
        "slab" => "floor",
        "col" => "column",
        "curtain_wall" => "curtain",
        "mep_run" => "mep",
        "mesh" => "imported",
        other => other,
    }
}

fn tables(made: Vec<Target>) -> Made {
    made.into_iter().filter_map(key_of).map(|k| (k.1, k.2)).collect()
}

/// The one wall or line element of an offset, split or divide: (table, id).
fn line(rows: &[(&'static str, i64)]) -> Result<(&'static str, i64), Error> {
    match rows {
        [r] => Ok(*r),
        _ => Err(Error::Invalid("needs exactly one wall or line element".into())),
    }
}

/// The two lines of a trim, extend or align, each at its point.
fn two_lines(ts: &[Target], at: &(P2, P2)) -> Result<(LineAt, LineAt), Error> {
    match ts {
        [a, b] => Ok((LineAt { of: *a, at: at.0 }, LineAt { of: *b, at: at.1 })),
        _ => Err(Error::Invalid("needs two walls or line elements".into())),
    }
}

fn made_line(table: &'static str, ids: Vec<i64>) -> Made {
    ids.into_iter().map(|i| (table, i)).collect()
}

/// Plan middle of a stair: the middle of the extent of its flights and landings.
fn stair_middle(m: &Model, id: i64) -> Result<Option<P2>, Error> {
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in m.stair_meshes(id)?.iter().flat_map(|x| x.positions.iter()) {
        lo = (lo.0.min(p.x), lo.1.min(p.y));
        hi = (hi.0.max(p.x), hi.1.max(p.y));
    }
    Ok((lo.0 <= hi.0).then(|| ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0)))
}

fn ring_holds(ring: &[P2], p: P2) -> bool {
    let r: Vec<ddc_geom::V2> = ring.iter().map(|q| ddc_geom::v2(q.0, q.1)).collect();
    ddc_geom::poly::contains(&[r], ddc_geom::v2(p.0, p.1))
}

/// The hole of a floor of the stair's top level that the stair rises through: (slab, hole index
/// among the slab's holes).
pub fn stair_holes(m: &Model, stair: i64) -> Result<Vec<(i64, usize)>, Error> {
    let Some(mid) = stair_middle(m, stair)? else { return Ok(vec![]) };
    let top: Option<i64> = m.sql().query_row("SELECT top_level FROM stair WHERE id=?1", [stair], |r| r.get(0))?;
    let Some(top) = top else { return Ok(vec![]) };
    let slabs: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM slab WHERE level=?1 ORDER BY id")?;
        let v = st.query_map([top], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    let mut out = vec![];
    for s in slabs {
        for (j, h) in m.slab_rings(s)?.iter().skip(1).enumerate() {
            if ring_holds(h, mid) {
                out.push((s, j));
            }
        }
    }
    Ok(out)
}

/// What a moved stair takes along: the railings on it and the shafts round it (a shaft of its
/// level whose outline holds the stair's middle). The floor hole above moves in `act`.
pub fn stair_followers(m: &Model, stair: i64) -> Result<Vec<Target>, Error> {
    let mut out: Vec<Target> = {
        let mut st = m.sql().prepare("SELECT id FROM railing WHERE stair=?1 ORDER BY id")?;
        let v: Vec<i64> = st.query_map([stair], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v.into_iter().map(Target::Railing).collect()
    };
    let Some(mid) = stair_middle(m, stair)? else { return Ok(out) };
    let level: i64 = m.sql().query_row("SELECT level FROM stair WHERE id=?1", [stair], |r| r.get(0))?;
    let shafts: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM shaft WHERE level=?1 ORDER BY id")?;
        let v = st.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    for s in shafts {
        if ring_holds(&m.shaft_ring(s)?, mid) {
            out.push(Target::Shaft(s));
        }
    }
    Ok(out)
}

/// The floor holes the moved stairs of `ts` rise through follow them by `by`; read before the move.
fn move_holes(m: &mut Model, holes: &[(i64, usize)], by: P2) -> Result<(), Error> {
    let mut by_slab: std::collections::BTreeMap<i64, Vec<usize>> = std::collections::BTreeMap::new();
    for &(s, j) in holes {
        by_slab.entry(s).or_default().push(j);
    }
    for (s, js) in by_slab {
        let rings = m.slab_rings(s)?;
        let Some((outer, holes)) = rings.split_first() else { continue };
        let moved: Vec<Vec<P2>> = holes
            .iter()
            .enumerate()
            .map(|(j, h)| if js.contains(&j) { h.iter().map(|p| (p.0 + by.0, p.1 + by.1)).collect() } else { h.clone() })
            .collect();
        m.set_slab_boundary(s, outer, &moved)?;
    }
    Ok(())
}

fn act(m: &mut Model, ts: &[Target], rows: &[(&'static str, i64)], a: &ModifyAct) -> Result<Made, Error> {
    Ok(tables(match a {
        ModifyAct::Move { by: (x, y, z) } => {
            if x.abs() > 1e-12 || y.abs() > 1e-12 {
                let mut holes = vec![];
                for t in ts {
                    if let Target::Stair(s) = t {
                        holes.extend(stair_holes(m, *s)?);
                    }
                }
                holes.sort_unstable();
                holes.dedup();
                m.move_elements(ts, (*x, *y))?;
                move_holes(m, &holes, (*x, *y))?;
            }
            if z.abs() > 1e-12 {
                m.lift_elements(ts, *z)?;
            }
            vec![]
        }
        ModifyAct::Copy { by } => m.copy_elements_z(ts, by)?,
        ModifyAct::Rotate { center, deg, copy } => {
            m.rotate_elements(ts, *center, deg.to_radians(), *copy)?
        }
        ModifyAct::Mirror { a, b, copy } => m.mirror_elements(ts, *a, *b, *copy)?,
        ModifyAct::Scale { center, factor, copy } => {
            m.scale_elements(ts, *center, *factor, *copy)?
        }
        ModifyAct::ArrayLinear { count, step, fit } => {
            let sp = if *fit { Spacing::Fit(*step) } else { Spacing::Step(*step) };
            m.array_linear(ts, *count, sp)?
        }
        ModifyAct::ArrayRadial { count, center, deg } => {
            m.array_radial(ts, *count, *center, deg.to_radians())?
        }
        ModifyAct::Offset { dist, left } => {
            let (t, id) = line(rows)?;
            let new = match t {
                "wall" => m.offset_wall(id, *dist, *left)?,
                _ => m.offset_line(t, id, *dist, *left)?,
            };
            return Ok(made_line(t, vec![new]));
        }
        ModifyAct::Split { at } => {
            let (t, id) = line(rows)?;
            let new = match t {
                "wall" => m.split_wall_at(id, *at)?,
                _ => m.split_line(t, id, *at)?,
            };
            return Ok(made_line(t, vec![new]));
        }
        ModifyAct::SplitSlab { a, b } => {
            let id = match rows {
                [("slab", id)] => *id,
                _ => return Err(Error::Invalid("a cut line splits exactly one slab".into())),
            };
            return Ok(vec![("slab", m.split_slab(id, *a, *b)?)]);
        }
        ModifyAct::Divide { parts } => {
            let (t, id) = line(rows)?;
            let all = match t {
                "wall" => m.divide_wall(id, *parts)?,
                _ => m.divide_line(t, id, *parts)?,
            };
            // the first part keeps the id; only the new parts are made
            return Ok(made_line(t, all.into_iter().skip(1).collect()));
        }
        ModifyAct::Trim { at } => {
            let (a, b) = two_lines(ts, at)?;
            match (a.of, b.of) {
                (Target::Wall(x), Target::Wall(y)) => {
                    m.trim_corner_at(x, y, Some(a.at), Some(b.at))?
                }
                _ => m.trim_line(a, b)?,
            }
            vec![]
        }
        ModifyAct::Extend { at } => {
            let (a, b) = two_lines(ts, at)?;
            match (a.of, b.of) {
                (Target::Wall(x), Target::Wall(y)) => {
                    m.trim_to_at(x, Reference::Wall(y), Some(a.at))?
                }
                _ => m.extend_line(a, b)?,
            }
            vec![]
        }
        ModifyAct::Align { at } => {
            let (a, b) = two_lines(ts, at)?;
            let to = m.line_axis(b.of).ok_or(Error::Modify(ModifyError::NotFound(b.of)))?;
            if to.bulge != 0.0 {
                return Err(Error::Modify(ModifyError::Line("curved", String::new())));
            }
            let (p, q) = to.piece(b.at);
            let edge = match a.of {
                Target::Wall(w) => AlignEdge::WallAxis(w),
                of => AlignEdge::LineAxis(of, a.at),
            };
            m.align(edge, p, q)?;
            vec![]
        }
        ModifyAct::Pin(on) => {
            if *on {
                m.pin(rows)?;
            } else {
                m.unpin(rows)?;
            }
            vec![]
        }
        ModifyAct::Demolish { phase } => {
            crate::phase_ui::demolish_in_phase(m, rows, *phase)?;
            vec![]
        }
        ModifyAct::Flip { hand } => {
            let ids: Vec<i64> = rows.iter().map(|r| r.1).collect();
            crate::grips_opening::flip_each(m, &ids, *hand)?;
            vec![]
        }
        ModifyAct::Join(mode) => {
            match mode {
                JoinMode::Join => m.join_selected(rows).map(|_| ())?,
                JoinMode::Unjoin => m.unjoin_selected(rows).map(|_| ())?,
                JoinMode::Switch => m.switch_joins(rows).map(|_| ())?,
                JoinMode::OneWall => {
                    if let Some(r) = rows.iter().find(|r| r.0 != "wall") {
                        return Err(Error::Invalid(format!("{} {} is not a wall; one_wall takes walls only", r.0, r.1)));
                    }
                    let ids: Vec<i64> = rows.iter().map(|r| r.1).collect();
                    m.unite_walls(&ids)?;
                }
            };
            vec![]
        }
        ModifyAct::RepeatStorey { count, step, name } => {
            // the panel's Paste to levels: one copy of the storey onto each new level
            let mut base: Option<i64> = None;
            // the copy of a wall brings its openings: `level="..."` names them too
            let mut own = Vec::with_capacity(rows.len());
            for r in rows {
                let host: Option<i64> = (r.0 == "opening")
                    .then(|| m.sql().query_row("SELECT wall FROM opening WHERE id=?1", [r.1], |q| q.get(0)).ok())
                    .flatten();
                if !host.is_some_and(|w| rows.contains(&("wall", w))) {
                    own.push(*r);
                }
            }
            let rows = &own[..];
            for (t, id) in rows {
                let at: i64 = m
                    .sql()
                    .query_row(&format!("SELECT level FROM {t} WHERE id=?1"), [id], |r| r.get(0))
                    .map_err(|_| Error::Invalid(format!("{t} {id} has no level to repeat")))?;
                if *base.get_or_insert(at) != at {
                    return Err(Error::Invalid("the target lies on several levels; give one storey".into()));
                }
            }
            let base = base.ok_or_else(|| Error::Invalid("nothing to repeat".into()))?;
            let z = m
                .level_list()?
                .into_iter()
                .find(|l| l.0 == base)
                .map_or(0.0, |l| l.2);
            let mut made = Vec::with_capacity(*count);
            for k in 1..=*count {
                let n = (k + 1).to_string();
                made.push(m.add_level(&name.replace("{n}", &n), z + step * k as f64)?);
            }
            let clip = m.clip_copy_at(rows, base)?;
            let rep = m.clip_paste_levels(&clip, &made)?;
            super::paste_skips::note_demolished(&rep);
            // the new levels and every pasted copy are what this step created
            let copies = rep.created.iter().filter_map(|(t, id)| {
                let t = super::sets::norm_cat(cat_of_table(t)).map(super::sets::table_of)?;
                (!t.is_empty()).then_some((t, *id))
            });
            return Ok(made.iter().map(|l| ("level", *l)).chain(copies).collect());
        }
        ModifyAct::Group { name } => {
            let items = m.group_expand(rows)?;
            let items: Vec<(&str, i64)> = items.iter().map(|x| (x.0.as_str(), x.1)).collect();
            let name = name.clone().unwrap_or_else(|| free_group_name(m));
            m.group_create(&name, &items)?;
            vec![]
        }
        ModifyAct::Ungroup => {
            let mut insts = vec![];
            for (t, id) in rows {
                if let Some(i) = m.group_of(t, *id)? {
                    if !insts.contains(&i) {
                        insts.push(i);
                    }
                }
            }
            m.group_ungroup_many(&insts)?;
            vec![]
        }
        ModifyAct::GroupMembers { inst, add } => {
            let (adds, removes): (&[(&str, i64)], &[(&str, i64)]) = if *add { (rows, &[]) } else { (&[], rows) };
            let sync = m.group_finish_edit(*inst, adds, removes)?;
            if !(sync.updated.is_empty() && sync.kept.is_empty()) {
                let kept: Vec<String> = sync.kept.iter().map(|i| format!("group_inst:{i}")).collect();
                let kept = if kept.is_empty() { String::new() } else { format!(" ({})", kept.join(", ")) };
                load_answer(format!(
                    "loads: {} other copies updated, {} kept their own{kept}",
                    sync.updated.len(),
                    sync.kept.len()
                ));
            }
            vec![]
        }
        ModifyAct::MakeFamily { name } => {
            let name = name.clone().unwrap_or_else(|| crate::family_make::name_for(m, rows));
            let cat = crate::family_make::category_of(m, rows);
            vec![Target::Component(m.family_capture(&name, cat, rows)?.1)]
        }
    }))
}

/// The section with its far clip at `far` metres, or off at 0 (the depth then stays).
pub fn with_far(mut s: ddc_model::SectionSpec, far: f64) -> ddc_model::SectionSpec {
    if far > 0.0 {
        s.depth = far;
    }
    s.far_clip = far > 0.0;
    s
}

/// A section's far clip as `set_view_crop` gives it; a plan has none.
fn set_far(m: &mut Model, view: ddc_model::ViewKey, far: Option<f64>) -> Result<(), Error> {
    if let (Some(f), ddc_model::ViewKey::Section(id)) = (far, view) {
        m.update_view_def(id, &with_far(m.view_def(id)?, f))?;
    }
    Ok(())
}

/// Runs the step's model call; the rows it created.
pub fn run(m: &mut Model, s: &ToolStep) -> Result<Made, Error> {
    match s {
        ToolStep::Act { targets, rows, act: a } => act(m, targets, rows, a),
        ToolStep::AddLevel { name, elevation } => {
            Ok(vec![("level", m.add_level(name, *elevation)?)])
        }
        ToolStep::EditLevel { id, name, elevation } => {
            m.update_level(*id, name, *elevation)?;
            Ok(vec![])
        }
        ToolStep::DeleteLevel(id) => {
            m.delete_level(*id)?;
            Ok(vec![])
        }
        ToolStep::ViewProps { view, patch } => {
            crate::view_props::write(m, *view, patch)?;
            Ok(vec![])
        }
        ToolStep::Section(s) => Ok(vec![("view_def", m.add_view_def(s)?)]),
        ToolStep::AddRooms(specs, kind) => {
            let ids = m.add_rooms(specs)?;
            if !kind.is_empty() {
                let sets: Vec<ddc_model::PropWrite<'_>> = ids
                    .iter()
                    .map(|id| ddc_model::PropWrite {
                        kind: "room",
                        id: *id,
                        key: super::gen_import::ROOM_KIND,
                        value: Some((rusqlite::types::Value::Text(kind.clone()), "")),
                    })
                    .collect();
                m.set_props(&sets)?;
            }
            Ok(ids.into_iter().map(|id| ("room", id)).collect())
        }
        ToolStep::Room(b) => {
            use super::room_cmd::Host;
            let specs: Vec<ddc_model::WallSpec> = b
                .walls
                .iter()
                .map(|w| ddc_model::WallSpec {
                    a: w.0,
                    b: w.1,
                    level: b.level,
                    base_offset: 0.0,
                    height: b.height,
                    wall_type: b.wall_type,
                    offset0: None,
                })
                .collect();
            let walls = if specs.is_empty() { vec![] } else { m.add_walls(&specs)? };
            let mut made: Made = walls.iter().map(|id| ("wall", *id)).collect();
            let slab_type = match b.slab_type {
                Some(t) => t,
                None => {
                    let layer = ddc_model::LayerSpec { material: "Concrete".to_string(), thickness: 0.2 };
                    let t = m.add_slab_type(super::room_cmd::FLOOR_TYPE, &[layer])?;
                    made.push(("slab_type", t));
                    t
                }
            };
            let slab = ddc_model::SlabSpec {
                level: b.level,
                slab_type,
                offset: 0.0,
                outer: b.outline.clone(),
                holes: vec![],
            };
            made.push(("slab", m.add_slab(&slab)?));
            made.extend(run(m, &ToolStep::AddRooms(vec![b.room.clone()], b.kind.clone()))?);
            for (host, spec) in &b.openings {
                let wall = match host {
                    Host::New(i) => walls[*i],
                    Host::Existing(id) => *id,
                };
                m.opening_under_top(wall, None, spec)?;
                made.push(("opening", m.add_opening(wall, spec)?));
            }
            Ok(made)
        }
        ToolStep::Footings { columns, spec } => Ok(m
            .footings_under_columns(columns, spec)?
            .into_iter()
            .map(|id| ("iso_footing", id))
            .collect()),
        ToolStep::Annotate { levels, dims, cats, leader, number } => {
            let mut made = vec![];
            if let Some(prefix) = number {
                if cats.contains(&ddc_model::TagCat::Room) {
                    m.number_rooms(levels)?;
                }
                if cats.iter().any(|c| matches!(c, ddc_model::TagCat::Door | ddc_model::TagCat::Window)) {
                    m.mark_by_type(levels, prefix)?;
                }
            }
            // dimensions first: the tags then keep clear of their figures
            for &lv in levels {
                if *dims {
                    made.extend(m.dimension_level(lv)?.into_iter().map(|id| ("dim", id)));
                }
                if !cats.is_empty() {
                    made.extend(m.tag_all(lv, cats, *leader)?.into_iter().map(|id| ("dim", id)));
                }
            }
            Ok(made)
        }
        ToolStep::RevisionCloud { view, ring, revision } => {
            Ok(vec![("anno", m.add_revision_cloud(*view, ring, revision, None)?)])
        }
        ToolStep::AddTerrain(spec) => Ok(vec![("toposolid", m.add_toposolid(spec)?)]),
        ToolStep::SetTerrain(id, spec) => {
            m.update_toposolid(*id, spec)?;
            Ok(vec![])
        }
        ToolStep::Cover(op) => super::cover_cmds::run(m, op),
        ToolStep::TopoEdit { topo, step } => {
            step.run(m, *topo)?;
            Ok(vec![])
        }
        ToolStep::Views(step) => step.run(m),
        ToolStep::Viewport { id, def } => {
            m.update_viewport(*id, def)?;
            Ok(vec![])
        }
        ToolStep::Sheets(step) => step.run(m),
        ToolStep::Documents(step) => step.run(m),
        ToolStep::ViewDims(step) => step.run(m),
        ToolStep::Build(b) => super::build_tools::run(m, b),
        ToolStep::AddMeasure(spec) => {
            Ok(m.add_measures(std::slice::from_ref(spec))?.into_iter().map(|id| ("measure", id)).collect())
        }
        ToolStep::ReplaceText(step) => step.run(m),
        ToolStep::Scope(edit) => {
            edit.run(m)?;
            Ok(vec![])
        }
        ToolStep::MassForm { mass, edit } => {
            m.edit_mass_form(*mass, |b| edit.form(b))?;
            Ok(vec![])
        }
        ToolStep::Georef(e) => {
            m.edit_georef(e)?;
            Ok(vec![])
        }
        ToolStep::LengthUnit(u) => {
            m.set_project_length_unit(u.as_deref())?;
            Ok(vec![])
        }
        ToolStep::CatalogueDensity { name, si } => {
            m.set_material_density_from_catalogue(name, *si)?;
            Ok(vec![])
        }
        ToolStep::DisplayUnits(u) => {
            m.set_display_units(u)?;
            Ok(vec![])
        }
        ToolStep::MepFitting(f) => {
            Ok(crate::fitting_insert::insert(m, f)?.map(|r| vec![("mep_run", r)]).unwrap_or_default())
        }
        ToolStep::EditCircuit { id, spec } => {
            m.update_circuit(*id, spec)?;
            Ok(vec![])
        }
        ToolStep::ViewVisibility { view, category, visible } => {
            m.set_view_category_visible(*view, category, *visible)?;
            Ok(vec![])
        }
        ToolStep::ViewHidden { view, rows } => {
            if rows.is_empty() {
                m.show_in_view(*view)?;
            } else {
                m.hide_in_view(*view, rows)?;
            }
            Ok(vec![])
        }
        ToolStep::ViewCrop { view, part, crop, far } => {
            match (part, crop) {
                (Some(id), Some(Some(c))) => {
                    let name = m.dependent_view(*id)?.name;
                    m.edit_dependent_view(*id, &name, *c)?;
                }
                (_, Some(c)) => m.set_view_crop(*view, *c)?,
                (_, None) => {}
            }
            set_far(m, *view, *far)?;
            Ok(vec![])
        }
        ToolStep::View3dSave(spec) => {
            // The Save and Overwrite actions of the 3D view call the same two model functions.
            match m.view3ds()?.into_iter().find(|v| v.1.name == spec.name) {
                Some((id, _)) => m.update_view3d(id, spec)?,
                None => {
                    m.add_view3d(spec)?;
                }
            }
            Ok(vec![])
        }
        ToolStep::View3dDelete(id) => {
            m.delete_view3d(*id)?;
            Ok(vec![])
        }
        ToolStep::SetValueSource { table, id, name, src } => {
            m.set_value_source(table, *id, name, src.as_ref())?;
            Ok(vec![])
        }
        ToolStep::GroupPlace { group, level, x, y, deg } => {
            Ok(vec![("group_inst", m.group_place_turned(*group, *level, *x, *y, deg.to_radians(), false)?)])
        }
        ToolStep::GroupDelete { group } => {
            m.group_delete(*group)?;
            Ok(vec![])
        }
        ToolStep::Tags { hosts, leader } => {
            let mut made = vec![];
            for (h, lv) in hosts {
                made.push(("tag", m.tag_element(*lv, *h, *leader)?));
            }
            Ok(made)
        }
        ToolStep::Marks(list) => {
            for (h, v) in list {
                m.set_mark(*h, v)?;
            }
            Ok(vec![])
        }
        ToolStep::BoundaryLinks { host, act } => {
            match act {
                LinkAct::Link(links) => {
                    let sk = m.sketch_of(*host)?.ok_or_else(|| Error::Invalid("the outline has no sketch".into()))?;
                    m.finish_linked_sketch(*host, &sk, links)?;
                }
                LinkAct::Unlink(edges) => {
                    m.unlink_boundary_edges(*host, edges)?;
                }
                LinkAct::AcceptLost => {
                    m.accept_lost_edges(*host)?;
                }
                LinkAct::OnWalls => {
                    let ddc_model::SketchHost::Slab(id) = *host else {
                        return Err(Error::Invalid("only a floor links to the walls under it".into()));
                    };
                    m.link_slab_to_walls(id)?;
                }
            }
            Ok(vec![])
        }
        ToolStep::ParamLock { table, id, name, on } => {
            let it = [(table.as_str(), *id, name.as_str())];
            if *on {
                m.set_param_lock(&it)?;
            } else {
                m.clear_param_lock(&it)?;
            }
            Ok(vec![])
        }
        ToolStep::RenameType { kind, id, name } => {
            m.rename_type(ddc_model::TypeRef::new(*kind, *id), name)?;
            Ok(vec![])
        }
        ToolStep::RenameView { id, name } => {
            let mut spec = m.view_def(*id)?;
            spec.name = name.clone();
            m.update_view_def(*id, &spec)?;
            Ok(vec![])
        }
        ToolStep::CleanOutline { table, id } => {
            match table.as_str() {
                "slab" => m.clean_slab_outline(*id)?,
                "ceiling" => m.clean_ceiling_outline(*id)?,
                _ => m.clean_shaft_outline(*id)?,
            };
            Ok(vec![])
        }
        ToolStep::JoinGeometry { op, first, second } => {
            let (a, b) = ((first.0.as_str(), first.1), (second.0.as_str(), second.1));
            match op {
                GeomOp::Join => m.join_geometry(a, b)?,
                GeomOp::Unjoin => m.unjoin_geometry(a, b)?,
                GeomOp::Cut => m.cut_geometry(a, b)?,
            }
            Ok(vec![])
        }
        ToolStep::ConvertMeshes { items, keep } => {
            let r = m.convert_meshes(items, *keep)?;
            Ok(r.done.iter().map(|c| (c.table, c.id)).collect())
        }
        ToolStep::Distribute { opening, n, mode, link } => {
            let ids = |m: &Model| -> Result<Vec<i64>, Error> {
                let mut st = m.sql().prepare("SELECT id FROM opening")?;
                let v = st.query_map([], |r| r.get(0))?.collect::<Result<Vec<i64>, _>>()?;
                Ok(v)
            };
            let before = ids(m)?;
            m.take_loose_copies();
            crate::modify_tools::distribute::apply(m, *opening, *n, *mode, *link)?;
            super::paste_skips::note_loose(&m.take_loose_copies());
            Ok(ids(m)?.into_iter().filter(|id| !before.contains(id)).map(|id| ("opening", id)).collect())
        }
        ToolStep::RoomLoads { rooms } => {
            crate::room_loads::write(m, rooms.as_deref())?;
            Ok(vec![])
        }
        ToolStep::Loads { rows, change, filters } => {
            loads_step(m, rows, change, filters)?;
            Ok(vec![])
        }
        ToolStep::Draft(d) => super::draft_cmds::run(m, d),
        ToolStep::MassMake { mass, args, tag } => Ok(super::form_cmds::make_step(m, *mass, args, *tag)?),
        ToolStep::Stamp(e) => {
            ddc_io::sheets::apply_stamp_edit(m, e).map_err(ddc_io::sheets::StampFail::into_model)?;
            Ok(vec![])
        }
        ToolStep::TimelineFamily { mass, name } => {
            Ok(vec![("comp_family", crate::elem::history::to_family(m, *mass, name)?.0)])
        }
        ToolStep::SetMaterial { spec, texture, surface, rate, piece_m3 } => {
            m.set_material(&spec.name, spec)?;
            if !surface.is_default() {
                m.set_material_surface(&spec.name, surface)?;
            }
            if let Some(t) = texture {
                m.set_material_texture(&spec.name, Some((t.clone(), None)))?;
            }
            write_price(m, &spec.name, rate.as_ref(), *piece_m3)?;
            Ok(vec![])
        }
        ToolStep::SetRate { name, rate, piece_m3 } => {
            write_price(m, name, rate.as_ref(), *piece_m3)?;
            Ok(vec![])
        }
        ToolStep::ElemCreate { table, items } => super::elem_create::run(m, *table, items),
        ToolStep::ElemSet { table, id, name, value, scope } => {
            crate::elem::api::set(m, table, *id, name, value, scope)?;
            Ok(vec![])
        }
        ToolStep::FamParam { inst, fid, name, text } => {
            crate::fam_params_ui::commit_param(m, *inst, *fid, name, text)?;
            Ok(vec![])
        }
        ToolStep::ElemType { table, id, to, new_name } => {
            match (to, new_name) {
                (_, Some(n)) => {
                    m.duplicate_type_and_reassign(table, *id, n)?;
                }
                (Some(t), None) => crate::elem::api::set_type(m, table, *id, *t)?,
                (None, None) => return Err(Error::Invalid("no type to set".into())),
            }
            Ok(vec![])
        }
        ToolStep::FamilySwap { table, id, family } => {
            let comp = crate::editor::family_swap::comp_of(m, table, *id)
                .ok_or_else(|| Error::Invalid(format!("{table}:{id} has no family to swap")))?;
            let fam = match m.family_id(family)? {
                Some(f) => f,
                None => m.load_library_family(family)?,
            };
            match m.swap_family(&[comp], fam)? {
                0 => Err(Error::Invalid(format!("already of family {family}"))),
                _ => Ok(vec![]),
            }
        }
        ToolStep::NestSwap { table, id, nest, to } => {
            let comp = crate::editor::family_swap::comp_of(m, table, *id)
                .ok_or_else(|| Error::Invalid(format!("{table}:{id} has no nested parts")))?;
            m.swap_nested(comp, nest, to.as_deref())?;
            Ok(vec![])
        }
        ToolStep::TypeEdit(checked) => {
            let d = crate::elem::type_edit::apply(m, checked)?;
            Ok(match d.target {
                crate::elem::type_edit::Target::Type(t) if d.created => vec![(t.kind.table(), t.id)],
                _ => vec![],
            })
        }
        ToolStep::AddSystems(list) => {
            let ids: Result<Vec<i64>, Error> = list.iter().map(|(n, k)| m.add_mep_system(n, *k)).collect();
            Ok(ids?.into_iter().map(|id| ("mep_system", id)).collect())
        }
        ToolStep::SizeSystem { system, sizes } => {
            m.mep_apply_sizes(*system, sizes)?;
            Ok(vec![])
        }
        ToolStep::Mate { a, b } => {
            m.mate_connectors((a.0, &a.1), (b.0, &b.1))?;
            Ok(vec![])
        }
        ToolStep::FamilyPart { inst, dim, value, scope, driven } => {
            m.family_part_set(*inst, dim, *value, scope, *driven)?;
            Ok(vec![])
        }
    }
}

/// The table of an existing row `table:id` whose values can carry a source or a lock.
fn value_row<'a>(m: &Model, table: &'a str, id: i64) -> Result<&'a str, PlanError> {
    let wire = |c: ErrorCode, s: String| PlanError(CmdError::wire(c, s));
    let table = match table {
        "door" | "window" => "opening",
        t => t,
    };
    let known: bool = m
        .sql()
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [table],
            |r| r.get::<_, i64>(0),
        )?
        > 0;
    let exists = known
        && m.sql()
            .query_row(&format!("SELECT count(*) FROM \"{table}\" WHERE id=?1"), [id], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0)
            > 0;
    if !exists {
        return Err(wire(ErrorCode::NotFound, format!("no element {table}:{id}")));
    }
    Ok(table)
}

/// A citation step: the row must exist (its table is a model table) and the citation be valid;
/// the same citation again is no effect.
fn source_step(
    m: &Model,
    table: &str,
    id: i64,
    name: &str,
    src: Option<&ddc_model::value_source::Source>,
) -> Result<ToolStep, PlanError> {
    let wire = |c: ErrorCode, s: String| PlanError(CmdError::wire(c, s));
    let table = value_row(m, table, id)?;
    if let Some(s) = src {
        s.check().map_err(|e| wire(ErrorCode::InvalidArgs, e))?;
        if let Some(a) = s.attachment {
            if m.attachment(a)?.is_none() {
                return Err(wire(ErrorCode::NotFound, format!("no attachment {a}")));
            }
        }
    }
    if m.value_source(table, id, name)?.as_ref() == src {
        return Err(wire(ErrorCode::NoEffect, format!("{table}:{id} {name} already has that source")));
    }
    Ok(ToolStep::SetValueSource {
        table: table.to_string(),
        id,
        name: name.trim().to_string(),
        src: src.cloned(),
    })
}

/// A lock or unlock of an existing row's value; one already so is no_effect.
fn lock_step(m: &Model, table: &str, id: i64, name: &str, on: bool) -> Result<ToolStep, PlanError> {
    let table = value_row(m, table, id)?;
    let name = name.trim();
    if m.param_locked(table, id, name)? == on {
        let state = if on { "locked" } else { "unlocked" };
        let e = CmdError::wire(ErrorCode::NoEffect, format!("{table}:{id} {name} is already {state}"));
        return Err(PlanError(e));
    }
    Ok(ToolStep::ParamLock { table: table.to_string(), id, name: name.to_string(), on })
}

fn write_price(
    m: &mut ddc_model::Model,
    name: &str,
    rate: Option<&ddc_model::MaterialRate>,
    piece_m3: Option<f64>,
) -> Result<(), Error> {
    if rate.is_some() {
        m.set_material_rate(name, rate)?;
    }
    if piece_m3.is_some() {
        m.set_material_piece(name, piece_m3)?;
    }
    Ok(())
}

/// The price of a material given without a look: refused as no effect when the row has it so.
fn price_step(
    m: &ddc_model::Model,
    name: &str,
    rate: Option<&ddc_model::MaterialRate>,
    piece_m3: Option<f64>,
) -> Result<ToolStep, PlanError> {
    let same_rate = rate.is_none_or(|r| m.material_rate(name).ok().flatten().as_ref() == Some(r));
    let same_piece = piece_m3.is_none_or(|p| m.material_piece(name).ok().flatten() == Some(p));
    if same_rate && same_piece {
        let why = format!("nothing to change: material {name} already has this price");
        return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
    }
    Ok(ToolStep::SetRate { name: name.to_string(), rate: rate.cloned(), piece_m3 })
}

/// The material row a `SetMaterial` act writes: the current row (or a new one with class
/// values) with the look's colour, then the given colour.
fn material_step(
    m: &ddc_model::Model,
    name: &str,
    look: Option<&str>,
    color: Option<u32>,
    texture: Option<&(String, Option<f64>)>,
    surface: &ddc_model::MaterialSurface,
    rate: Option<&ddc_model::MaterialRate>,
    piece_m3: Option<f64>,
) -> Result<ToolStep, PlanError> {
    use ddc_model::material_look::{look_by_key, look_of, LOOKS};
    let cur = m.material(name)?;
    let mut spec = cur.spec.clone();
    spec.name = name.to_string();
    // only a name given: the look its words name, keeping a colour the row already has
    let named = look.is_none() && color.is_none() && texture.is_none();
    let class = match look {
        Some(k) => Some(look_by_key(k).ok_or_else(|| {
            let keys: Vec<&str> = LOOKS.iter().map(|l| l.key).collect();
            PlanError(format!("look `{k}` is not in the library: {}", keys.join(", ")))
        })?),
        None if named => look_of(name),
        None => None,
    };
    if let Some(l) = class {
        if look.is_some() || cur.spec.color.is_none() {
            spec.color = Some(l.rgb);
        }
    }
    if let Some(c) = color {
        spec.color = Some(c);
    }
    let texture = match texture {
        Some((key, scale)) => {
            if !ddc_model::BUILTIN_TEXTURES.contains(&key.as_str()) {
                let why = format!("texture `{key}` is not built in: {}", ddc_model::BUILTIN_TEXTURES.join(", "));
                return Err(PlanError(why));
            }
            let tile = scale.unwrap_or_else(|| class.or_else(|| look_of(name)).map_or(1.0, |l| l.tile_m as f64));
            Some(ddc_model::MaterialTexture::builtin(key, tile))
        }
        // a look without a texture of its own takes the class texture, once
        None => match class {
            Some(l) if !m.material_textures()?.iter().any(|t| t.material == name) => {
                Some(ddc_model::MaterialTexture::builtin(l.texture, l.tile_m as f64))
            }
            _ => None,
        },
    };
    // values not given keep what the row has
    let held = m.material_surface(name)?;
    let merged = ddc_model::MaterialSurface {
        roughness: surface.roughness.or(held.roughness),
        metallic: surface.metallic.or(held.metallic),
        opacity: surface.opacity.or(held.opacity),
        ior: surface.ior.or(held.ior),
    };
    merged.check().map_err(|e| PlanError(e.to_string()))?;
    let priced = rate.is_some_and(|r| m.material_rate(name).ok().flatten().as_ref() != Some(r))
        || piece_m3.is_some_and(|p| m.material_piece(name).ok().flatten() != Some(p));
    let unchanged = cur.id != 0 && spec == cur.spec && texture.is_none() && merged == held && !priced;
    if unchanged {
        let why = format!("nothing to change: material {name} already looks so");
        return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
    }
    if class.is_none() && spec.color.is_none() && texture.is_none() && surface.is_default() && look_of(name).is_none() {
        let why = format!("material {name} names no library look: give look, color or texture");
        return Err(PlanError(why));
    }
    Ok(ToolStep::SetMaterial { spec, texture, surface: merged, rate: rate.cloned(), piece_m3 })
}

fn step(cx: &mut CompileCx<'_>, s: ToolStep, out: &mut Vec<ModelStep>) -> Result<(), PlanError> {
    push(cx, out, ModelStep::Tool { step: s, expect: vec![] })?;
    for k in out.last().map(super::exec::created_keys).unwrap_or_default() {
        cx.declared.insert(k);
    }
    Ok(())
}

/// A door or a window: the ribbon's flip leaves empty openings out, so does the assistant.
fn flippable(m: &Model, k: &Key) -> Result<bool, Error> {
    if k.table() != "opening" {
        return Ok(false);
    }
    let q = "SELECT kind FROM opening WHERE id=?1";
    let kind: String = m.sql().query_row(q, [k.id], |r| r.get(0))?;
    Ok(kind != crate::opening_tool::Kind::Void.model_name())
}

/// Compiles one targeted item on the copy: resolves the target, then runs the call once.
pub fn compile(
    cx: &mut CompileCx<'_>,
    target: &Targets,
    a: &ModifyAct,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let one_line = matches!(
        a,
        ModifyAct::Offset { .. } | ModifyAct::Split { .. } | ModifyAct::Divide { .. }
    );
    let keys = resolve_change(cx, target)?;
    let mut targets = Vec::with_capacity(keys.len());
    let mut rows = vec![];
    let make = matches!(a, ModifyAct::MakeFamily { .. } | ModifyAct::Group { .. } | ModifyAct::Ungroup | ModifyAct::GroupMembers { .. });
    let pin = matches!(a, ModifyAct::Pin(_));
    let demolish = matches!(a, ModifyAct::Demolish { .. });
    let two = matches!(
        a,
        ModifyAct::Trim { .. } | ModifyAct::Extend { .. } | ModifyAct::Align { .. }
    );
    // a filter also finds what only follows its host (rebar): left out and named, not a refusal
    let named = matches!(target, Targets::Refs(_));
    let mut left_out = vec![];
    for k in &keys {
        // masses and solids have no modify target (the capture reads the rows); a pin needs no
        // move target either: every kind the model can pin is lockable, levels included
        if make || demolish || (pin && target_of(k).is_none() && cx.ed.model.can_pin(k.table())) {
            rows.push((k.table(), k.id));
            cx.declared.insert((k.table().to_string(), k.id));
            continue;
        }
        if !named && target_of(k).is_none() && super::rows::MORE_TABLES.contains(&k.table()) {
            left_out.push(*k);
            continue;
        }
        let flip_ok = !matches!(a, ModifyAct::Flip { .. }) || flippable(&cx.ed.model, k)?;
        let t = target_of(k).filter(|_| flip_ok).ok_or_else(|| {
            PlanError(format!("{} cannot be changed by {}", k.text(), a.ui_command()))
        })?;
        targets.push(t);
        rows.push((k.table(), k.id));
        // the second line of an extend or align stays as it is
        if rows.len() == 1 || !two || matches!(a, ModifyAct::Trim { .. }) {
            cx.declared.insert((k.table().to_string(), k.id));
        }
    }
    if let (true, Some(k)) = (rows.is_empty(), left_out.first()) {
        return Err(PlanError(format!("{} cannot be changed by {}", k.text(), a.ui_command())));
    }
    if let ModifyAct::Mirror { copy, .. } = a {
        mirror_datums(cx, *copy, &mut targets, &mut rows)?;
    }
    // a moved stair takes its railings, its shaft and the floor hole above along
    if matches!(a, ModifyAct::Move { by } if by.0.hypot(by.1) > 1e-12) {
        let stairs: Vec<i64> = targets.iter().filter_map(|t| if let Target::Stair(s) = t { Some(*s) } else { None }).collect();
        for s in stairs {
            for f in stair_followers(&cx.ed.model, s)? {
                if !targets.contains(&f) {
                    if let Some((_, table, id)) = key_of(f) {
                        rows.push((table, id));
                        cx.declared.insert((table.to_string(), id));
                    }
                    targets.push(f);
                }
            }
            for (slab, _) in stair_holes(&cx.ed.model, s)? {
                cx.declared.insert(("slab".to_string(), slab));
            }
        }
    }
    for k in &left_out {
        let why = format!("it follows its host: {} is not for it", a.ui_command());
        cx.skips.push(super::rel_value::Skip { cat: k.cat.to_string(), id: k.id, why });
    }
    let fits = |t: &str| t == "wall" || ddc_model::LINE_KINDS.contains(&t);
    if one_line && !matches!(rows.as_slice(), [(t, _)] if fits(t)) {
        return Err(PlanError(format!(
            "args.target: {} needs exactly one wall or line element ({}), got {} element(s)",
            a.ui_command(),
            ddc_model::LINE_KINDS.join(", "),
            rows.len()
        )));
    }
    if matches!(a, ModifyAct::SplitSlab { .. }) && !matches!(rows.as_slice(), [("slab", _)]) {
        return Err(PlanError(format!("args.target: a cut line (at, to) splits exactly one floor, got {} element(s)", rows.len())));
    }
    if two && !(rows.len() == 2 && rows.iter().all(|r| fits(r.0))) {
        return Err(PlanError(format!(
            "args: {} needs two walls or line elements ({})",
            a.ui_command(),
            ddc_model::LINE_KINDS.join(", ")
        )));
    }
    if matches!(a, ModifyAct::Join(_)) && keys.len() < 2 {
        return Err(PlanError(format!(
            "args.target: {} needs two or more elements, got {}",
            a.ui_command(),
            keys.len()
        )));
    }
    if let ModifyAct::Pin(on) = a {
        let mut keep = vec![];
        for (t, id) in rows {
            let now = cx.ed.model.is_pinned(t, id)?;
            if now != *on && (!*on || cx.ed.model.can_pin(t)) {
                keep.push((t, id));
            }
        }
        if keep.is_empty() {
            let what = if *on { "pinned or cannot be pinned" } else { "unpinned" };
            let why = format!("nothing to change: every element is {what} already");
            return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
        }
        rows = keep;
    }
    if matches!(a, ModifyAct::Ungroup) && !rows.iter().any(|(t, id)| cx.ed.model.group_of(t, *id).ok().flatten().is_some()) {
        let why = "nothing to change: no element of the target belongs to a group".to_string();
        return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
    }
    let a = match a {
        ModifyAct::Group { name: None } => ModifyAct::Group { name: Some(free_group_name(&cx.ed.model)) },
        ModifyAct::MakeFamily { name: None } => {
            ModifyAct::MakeFamily { name: Some(crate::family_make::name_for(&cx.ed.model, &rows)) }
        }
        other => other.clone(),
    };
    step(cx, ToolStep::Act { targets, rows, act: a }, out)
}

/// A link change the outline can take; one that changes nothing is no_effect, named.
fn links_step(cx: &mut CompileCx<'_>, host: ddc_model::SketchHost, act: &LinkAct) -> Result<ToolStep, PlanError> {
    let m = &cx.ed.model;
    let none = |why: String| PlanError(CmdError::wire(ErrorCode::NoEffect, why));
    let now = m.boundary_links(host)?;
    match act {
        LinkAct::Link(l) if l.is_empty() => {
            return Err(none("nothing to change: no straight edge is parallel to these walls".into()))
        }
        LinkAct::Unlink(e) if !now.iter().any(|x| e.is_empty() || e.contains(&x.link.edge)) => {
            return Err(none("nothing to change: no such edge follows a wall".into()))
        }
        LinkAct::AcceptLost if !now.iter().any(|x| x.state == ddc_model::LinkState::SourceLost) => {
            return Err(none("nothing to change: no edge has lost its wall".into()))
        }
        LinkAct::OnWalls if !matches!(host, ddc_model::SketchHost::Slab(i) if m.slab_edges_on_walls(i).is_ok_and(|l| !l.is_empty())) => {
            return Err(none("nothing to change: no unlinked floor edge lies on a wall".into()))
        }
        _ => {}
    }
    use ddc_model::SketchHost as H;
    let (kind, id) = match host {
        H::Slab(i) => ("slab", i),
        H::Roof(i) => ("roof", i),
        H::Ceiling(i) => ("ceiling", i),
        H::Shaft(i) => ("shaft", i),
        H::Opening(i) => ("opening", i),
        H::HostOpening(i) => ("host_opening", i),
    };
    cx.declared.insert((kind.to_string(), id));
    Ok(ToolStep::BoundaryLinks { host, act: act.clone() })
}

/// "Group N" free in the model, as the Group command names a new group.
fn free_group_name(m: &Model) -> String {
    let have = m.groups().unwrap_or_default();
    let base = crate::tr("clip.group_default", &[]);
    (have.len() + 1..).map(|n| format!("{base} {n}")).find(|n| !have.iter().any(|g| &g.name == n)).unwrap_or(base)
}

/// Walls per base level that has any: (level id, level name, walls), lowest level first.
fn walls_per_level(m: &Model) -> Result<Vec<(i64, String, usize)>, Error> {
    let mut st = m.sql().prepare(
        "SELECT l.id, l.name, count(*) FROM wall w JOIN level l ON l.id=w.level \
         GROUP BY l.id ORDER BY l.elevation, l.id",
    )?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as usize)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// (id, name, elevation) of every level, lowest first.
pub fn levels(m: &Model) -> Result<Vec<(i64, String, f64)>, Error> {
    let mut st = m.sql().prepare("SELECT id, name, elevation FROM level ORDER BY elevation, id")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Compiles one untargeted item on the copy.
pub fn compile_tool(
    cx: &mut CompileCx<'_>,
    a: &ToolAct,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let all = levels(&cx.ed.model)?;
    let level = |id: i64| {
        all.iter().find(|l| l.0 == id).cloned().ok_or_else(|| {
            PlanError(CmdError::wire(ErrorCode::NotFound, format!("no level {id}")))
        })
    };
    let s = match a {
        ToolAct::AuthorScene(s) => return compile_scene(cx, s, out),
        ToolAct::Hand(asks) => return compile_hands(cx, asks, out),
        ToolAct::Picture(p) => {
            push(cx, out, ModelStep::Picture(p.clone()))?;
            return Ok(());
        }
        ToolAct::AddLevel { name, elevation } => {
            ToolStep::AddLevel { name: name.trim().to_string(), elevation: *elevation }
        }
        ToolAct::EditLevel { id, name, elevation } => {
            let (_, now_name, now_z) = level(*id)?;
            let name = name.as_deref().map_or(now_name.clone(), |n| n.trim().to_string());
            let elevation = elevation.unwrap_or(now_z);
            if name == now_name && (elevation - now_z).abs() < 1e-9 {
                let why =
                    format!("nothing to change: level {now_name} has that name and elevation");
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            cx.declared.insert(("level".to_string(), *id));
            ToolStep::EditLevel { id: *id, name, elevation }
        }
        ToolAct::SetViewProps { view, patch } => ToolStep::ViewProps { view: *view, patch: patch.clone() },
        ToolAct::CreateSection { a, b, flip, depth, steps } => {
            let name = cx.ed.next_section_name();
            let v = |p: &P2| ddc_geom::v2(p.0, p.1);
            let mut s = crate::editor::sec::section_two_points(&name, v(a), v(b), false)
                .ok_or_else(|| PlanError("the section line needs a length".to_string()))?;
            s.steps = steps.clone();
            if *flip {
                s = s.flipped();
            }
            s.depth = *depth;
            ToolStep::Section(s)
        }
        ToolAct::DeleteLevel { id } => {
            level(*id)?;
            if all.len() <= 1 {
                return Err(PlanError("the last level cannot be deleted".to_string()));
            }
            cx.declared.insert(("level".to_string(), *id));
            ToolStep::DeleteLevel(*id)
        }
        ToolAct::PlaceRooms { level: lv, height, name, kind } => {
            level(*lv)?;
            let base = crate::tr("tool.room.name", &[]);
            let m = &cx.ed.model;
            let (specs, rep) = crate::tools::room::plan_all(m, *lv, *height, name, &base)?;
            if specs.is_empty() {
                let regions = m.room_regions(*lv)?.len();
                let walls = walls_per_level(m)?;
                let here = walls.iter().find(|w| w.0 == *lv).map_or(0, |w| w.2);
                let mut why = format!(
                    "nothing to place: {here} wall(s) stand on this level and close {regions} \
                     region(s); {} hold a room already, {} are too thin for a room, \
                     {} wall group(s) are open",
                    rep.occupied,
                    regions.saturating_sub(rep.occupied),
                    rep.open
                );
                let elsewhere: Vec<String> =
                    walls.iter().filter(|w| w.0 != *lv).map(|w| format!("{} on {}", w.2, w.1)).collect();
                if here == 0 && !elsewhere.is_empty() {
                    why.push_str(&format!(
                        "; rooms follow only walls whose base is this level (walls: {})",
                        elsewhere.join(", ")
                    ));
                }
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            ToolStep::AddRooms(specs, kind.clone())
        }
        ToolAct::CreateRoom(args) => {
            level(args.level)?;
            let m = &cx.ed.model;
            let first = |table: &str| -> Result<i64, PlanError> {
                m.sql()
                    .query_row(&format!("SELECT min(id) FROM {table}"), [], |r| r.get::<_, Option<i64>>(0))
                    .map_err(|e| PlanError(e.to_string()))?
                    .ok_or_else(|| PlanError(format!("no {table} in the model: create one first")))
            };
            let wt = first("wall_type")?;
            let st = m
                .sql()
                .query_row("SELECT min(id) FROM slab_type", [], |r| r.get::<_, Option<i64>>(0))
                .map_err(|e| PlanError(e.to_string()))?;
            let base = crate::tr("tool.room.name", &[]);
            let build = super::room_cmd::resolve(m, args, wt, st, &base).map_err(PlanError)?;
            for id in &build.reused {
                cx.declared.insert(("wall".to_string(), *id));
            }
            if args.openings.iter().all(|o| o.hand.is_none()) {
                ToolStep::Room(build)
            } else {
                let before = super::hand::openings(&cx.ed.model).last().map_or(0, |o| o.0);
                step(cx, ToolStep::Room(build), out)?;
                // the room's openings are made in the order the call listed them
                let made = super::hand::openings(&cx.ed.model).into_iter().filter(|o| o.0 > before);
                let asks: Vec<_> = made
                    .zip(&args.openings)
                    .filter_map(|(o, r)| {
                        let cat = if o.2 { "door" } else { "window" };
                        let one = super::plan::ElRef { cat: cat.into(), id: super::plan::IdOrNew::Id(o.0) };
                        r.hand.clone().map(|h| (Targets::Refs(vec![one]), h))
                    })
                    .collect();
                return compile_hands(cx, &asks, out);
            }
        }
        ToolAct::FootingsUnderColumns { level: lv } => {
            level(*lv)?;
            let (columns, spec) = crate::tools::structx::footings_plan(cx.ed, *lv);
            if columns.is_empty() {
                let why = "nothing to place: every column of the level has a footing already";
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            ToolStep::Footings { columns, spec }
        }
        ToolAct::Annotate { levels: lvs, dims, cats, leader, number } => {
            for lv in lvs {
                level(*lv)?;
            }
            let untagged: usize =
                lvs.iter().map(|lv| cx.ed.model.untagged(*lv, cats).map_or(0, |v| v.len())).sum();
            let blank = number.is_some() && cx.ed.model.unmarked_openings(lvs)? > 0;
            if !*dims && untagged == 0 && !blank {
                let why = "nothing to add: every element of those kinds has its tag already";
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            ToolStep::Annotate {
                levels: lvs.clone(),
                dims: *dims,
                cats: cats.clone(),
                leader: *leader,
                number: number.clone(),
            }
        }
        ToolAct::RevisionCloud { view, ring, revision } => {
            ToolStep::RevisionCloud { view: *view, ring: ring.clone(), revision: revision.clone() }
        }
        // the model checks the surface on the copy: a refusal leaves the plan item out
        ToolAct::Terrain(spec) => ToolStep::AddTerrain(spec.clone()),
        ToolAct::Cover(op) => super::cover_cmds::resolve(cx, op)?,
        ToolAct::TopoEdit { topo, edit } => {
            let step = edit.resolve(&cx.ed.model, *topo).map_err(PlanError)?;
            cx.declared.insert(("toposolid".to_string(), *topo));
            ToolStep::TopoEdit { topo: *topo, step }
        }
        ToolAct::Views(step) => ToolStep::Views(step.clone()),
        ToolAct::Viewport { id, def } => ToolStep::Viewport { id: *id, def: def.clone() },
        ToolAct::Sheets(step) => ToolStep::Sheets(step.clone()),
        ToolAct::Documents(step) => ToolStep::Documents(step.clone()),
        ToolAct::ViewDims(step) => ToolStep::ViewDims(step.clone()),
        ToolAct::Build(b) => {
            cx.ed.model.set_load_filters(load_filters(cx.ed));
            let b = b.resolved(&cx.ed.model).map_err(PlanError)?;
            cx.declared.extend(b.edited());
            ToolStep::Build(b)
        }
        ToolAct::Measure { kind, view, anchors, label } => {
            let pins = cx.ed.model.measure_pins(anchors)?;
            ToolStep::AddMeasure(MeasureSpec { kind: *kind, view: *view, pins, label: label.clone() })
        }
        ToolAct::Scope(edit) => ToolStep::Scope(edit.clone()),
        ToolAct::ReplaceText(step) => ToolStep::ReplaceText(step.clone()),
        ToolAct::MassEdit { mass, args } => {
            let edit = args.resolve(&cx.ed.model, *mass).map_err(PlanError)?;
            cx.declared.insert(("mass".to_string(), *mass));
            ToolStep::MassForm { mass: *mass, edit }
        }
        ToolAct::MassMake { mass, args } => {
            let tag = args.tag(&cx.ed.model, *mass).map_err(PlanError)?;
            cx.declared.insert(("mass".to_string(), *mass));
            ToolStep::MassMake { mass: *mass, args: args.clone(), tag }
        }
        ToolAct::TimelineFamily { mass, name } => {
            let m = &cx.ed.model;
            let base = match name {
                Some(n) => n.clone(),
                None => m.mass(*mass)?.name,
            };
            let name = crate::elem::history::family_name(m, &base)?;
            ToolStep::TimelineFamily { mass: *mass, name }
        }
        ToolAct::SetValueSource { table, id, name, src } => {
            source_step(&cx.ed.model, table, *id, name, src.as_ref())?
        }
        ToolAct::ParamLock { table, id, name, on } => lock_step(&cx.ed.model, table, *id, name, *on)?,
        ToolAct::GroupPlace { group, level, x, y, deg } => {
            ToolStep::GroupPlace { group: *group, level: *level, x: *x, y: *y, deg: *deg }
        }
        ToolAct::BoundaryLinks { host, act } => links_step(cx, *host, act)?,
        ToolAct::Tags { hosts, leader } => ToolStep::Tags { hosts: hosts.clone(), leader: *leader },
        ToolAct::Marks(list) => ToolStep::Marks(list.clone()),
        ToolAct::GroupDelete { group } => {
            let n = cx.ed.model.group_instances(*group)?.len();
            if n > 0 {
                let why = format!("group:{group} still has {n} instance(s): ungroup or delete them first, as Delete group refuses");
                return Err(PlanError(CmdError::wire(ErrorCode::Conflict, why)));
            }
            ToolStep::GroupDelete { group: *group }
        }
        ToolAct::RenameType { kind, id, name } => {
            cx.declared.insert((kind.table().to_string(), *id));
            ToolStep::RenameType { kind: *kind, id: *id, name: name.clone() }
        }
        ToolAct::RenameView { id, name } => {
            let now = cx.ed.model.view_def(*id)?;
            if now.name == *name {
                let why = format!("nothing to change: the view is already named {}", super::fmt::text(name));
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            cx.declared.insert(("view_def".to_string(), *id));
            ToolStep::RenameView { id: *id, name: name.clone() }
        }
        ToolAct::CleanOutline { table, id } => {
            let m = &cx.ed.model;
            let spikes = match table.as_str() {
                "slab" => m.slab_outline_cleanup(*id)?,
                "ceiling" => m.ceiling_outline_cleanup(*id)?,
                _ => m.shaft_outline_cleanup(*id)?,
            };
            if spikes.is_none() {
                let why = format!("nothing to change: the outline of {table}:{id} has no spike");
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            cx.declared.insert((table.clone(), *id));
            ToolStep::CleanOutline { table: table.clone(), id: *id }
        }
        ToolAct::JoinGeometry { op, first, second } => {
            for (t, id) in [first, second] {
                cx.declared.insert((t.clone(), *id));
            }
            ToolStep::JoinGeometry { op: *op, first: first.clone(), second: second.clone() }
        }
        ToolAct::ConvertMeshes { meshes, min_conf, keep } => {
            // the window's rule: the best consistent fit that is sure enough
            let mut items = Vec::new();
            for id in meshes {
                let best = cx
                    .ed
                    .model
                    .recognize_mesh(*id, None)?
                    .into_iter()
                    .filter(|c| c.consistent && c.confidence >= *min_conf)
                    .max_by(|a, b| a.confidence.total_cmp(&b.confidence));
                if let Some(c) = best {
                    cx.declared.insert(("mesh".to_string(), *id));
                    items.push((*id, c.fit));
                }
            }
            if items.is_empty() {
                let why = format!("no mesh has a fit of at least {min_conf} that matches its category");
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            ToolStep::ConvertMeshes { items, keep: *keep }
        }
        ToolAct::Distribute { opening, n, mode, link } => {
            // the template and the slots as the tool previews them: a wrong one stops here
            cx.ed.model.distribution_preview(Target::Opening(*opening), *n, *mode)?;
            cx.declared.insert(("opening".to_string(), *opening));
            ToolStep::Distribute { opening: *opening, n: *n, mode: *mode, link: *link }
        }
        ToolAct::RoomLoads { rooms } => {
            if let Some(why) = crate::room_loads::blocked(&cx.ed.model, rooms.as_deref()) {
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            ToolStep::RoomLoads { rooms: rooms.clone() }
        }
        ToolAct::Loads { target, change } => {
            let keys = resolve_change(cx, target)?;
            let rows: Vec<(String, i64)> = keys.iter().map(|k| (k.table().to_string(), k.id)).collect();
            cx.declared.extend(rows.iter().cloned());
            ToolStep::Loads { rows, change: change.clone(), filters: load_filters(cx.ed) }
        }
        ToolAct::Stamp(e) => {
            // the same check the editor window runs; the step replays it on Apply
            if let Err(f) = ddc_io::sheets::plan_stamp_edit(&cx.ed.model, e) {
                let code = if f.is_no_effect() { ErrorCode::NoEffect } else { ErrorCode::InvalidArgs };
                return Err(PlanError(CmdError::wire(code, f.text(None))));
            }
            ToolStep::Stamp(e.clone())
        }
        ToolAct::SetMaterial { name, look, color, texture, surface, rate, piece_m3 } => {
            let price_only = look.is_none() && color.is_none() && texture.is_none() && surface.is_default();
            if price_only && (rate.is_some() || piece_m3.is_some()) {
                price_step(&cx.ed.model, name, rate.as_ref(), *piece_m3)?
            } else {
                material_step(&cx.ed.model, name, look.as_deref(), *color, texture.as_ref(), surface, rate.as_ref(), *piece_m3)?
            }
        }
        ToolAct::ElemCreate { table, items } => {
            ToolStep::ElemCreate { table: *table, items: super::elem_create::resolved(cx, items)? }
        }
        ToolAct::ElemSet { table, id, name, value, scope } => {
            cx.declared.insert((table.to_string(), *id));
            ToolStep::ElemSet { table: *table, id: *id, name: name.clone(), value: value.clone(), scope: scope.clone() }
        }
        ToolAct::ElemType { table, id, to, new_name } => {
            cx.declared.insert((table.to_string(), *id));
            ToolStep::ElemType { table: *table, id: *id, to: *to, new_name: new_name.clone() }
        }
        ToolAct::FamilySwap { table, id, family } => {
            cx.declared.insert((table.to_string(), *id));
            ToolStep::FamilySwap { table: *table, id: *id, family: family.clone() }
        }
        ToolAct::NestSwap { table, id, nest, to } => {
            cx.declared.insert((table.to_string(), *id));
            ToolStep::NestSwap { table: *table, id: *id, nest: nest.clone(), to: to.clone() }
        }
        ToolAct::Georef(e) => ToolStep::Georef(e.clone()),
        ToolAct::LengthUnit(u) => ToolStep::LengthUnit(u.clone()),
        ToolAct::DisplayUnits(u) => ToolStep::DisplayUnits(u.clone()),
        ToolAct::MepFitting { run, kind, at, dn, w, h, end, on } => {
            use crate::fitting_insert::{fit_of, other_dns, Fit, Win};
            let s = cx.ed.model.mep_run(*run)?;
            let dn = match dn {
                Some(d) => other_dns(&s)
                    .iter()
                    .position(|x| x == d)
                    .ok_or_else(|| PlanError(format!("DN {d} is not another catalog size of mep:{run}")))?,
                None => 0,
            };
            let win = Win { run: *run, kind: *kind, at: *at, dn, w: *w, h: *h, end: *end, ..Default::default() };
            let mut f = fit_of(&s, &win)?;
            if let (Fit::Cap { on: o, .. }, Some(v)) = (&mut f, on) {
                *o = *v;
            }
            cx.declared.insert(("mep_run".to_string(), *run));
            ToolStep::MepFitting(f)
        }
        ToolAct::EditCircuit { id, change } => {
            let d = crate::circuit_edit::draft_in(&cx.ed.model, *id)?;
            let spec = change.spec(d).map_err(PlanError)?;
            cx.declared.insert(("elec_circuit".to_string(), *id));
            ToolStep::EditCircuit { id: *id, spec }
        }
        ToolAct::ViewVisibility { view, category, visible } => {
            ToolStep::ViewVisibility { view: *view, category: *category, visible: *visible }
        }
        ToolAct::ViewHidden { view, rows } => ToolStep::ViewHidden { view: *view, rows: rows.clone() },
        ToolAct::ViewCrop { view, part, crop, far } => ToolStep::ViewCrop { view: *view, part: *part, crop: *crop, far: *far },
        ToolAct::View3dSave(s) => ToolStep::View3dSave(s.clone()),
        ToolAct::View3dDelete(id) => ToolStep::View3dDelete(*id),
        ToolAct::TypeEdit { target, edit } => {
            let m = &cx.ed.model;
            for (t, id) in crate::elem::type_edit::affected(m, *target, edit).map_err(|e| PlanError(CmdError::wire(ErrorCode::InvalidArgs, &e)))? {
                cx.declared.insert((t.to_string(), id));
            }
            let checked = crate::elem::type_edit::check(m, *target, edit)
                .map_err(|e| PlanError(CmdError::wire(ErrorCode::InvalidArgs, &e)))?;
            ToolStep::TypeEdit(checked)
        }
        ToolAct::AddSystems(list) => ToolStep::AddSystems(list.clone()),
        ToolAct::SizeSystem { system, limit } => {
            let sizes = cx.ed.model.mep_plan_sizes(*system, *limit)?;
            if sizes.is_empty() {
                let why = "nothing to change: every run with flow has that size already";
                return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, why)));
            }
            for z in &sizes {
                cx.declared.insert(("mep_run".to_string(), z.run));
            }
            ToolStep::SizeSystem { system: *system, sizes }
        }
        ToolAct::Mate { a, b } => {
            cx.ed.model.mate_solve((a.0, &a.1), (b.0, &b.1))?;
            cx.declared.insert(("comp".to_string(), b.0));
            ToolStep::Mate { a: a.clone(), b: b.clone() }
        }
        ToolAct::FamilyPart { inst, dim, value, scope, driven } => {
            cx.declared.insert(("comp".to_string(), *inst));
            ToolStep::FamilyPart { inst: *inst, dim: dim.clone(), value: *value, scope: scope.clone(), driven: *driven }
        }
        ToolAct::Draft(d) => ToolStep::Draft(super::draft_cmds::resolve(cx, d)?),
    };
    step(cx, s, out)?;
    let skipped = super::draft_cmds::take_skips();
    cx.skips.extend(skipped);
    if let ToolAct::Build(b) = a {
        let made = out.last().map(super::exec::created_keys).unwrap_or_default();
        if let (true, Some(why)) = (made.is_empty(), b.nothing_made()) {
            return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, format!("nothing to add: {why}"))));
        }
    }
    Ok(())
}

/// An authored scene: its new levels, then what stands on a replaced level deleted, then every
/// element through the universal create steps, all in the one item.
fn compile_scene(
    cx: &mut CompileCx<'_>,
    s: &super::scene_cmd::Scene,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let mut ids = vec![];
    for (name, elevation) in &s.new_levels {
        // a fresh project's one empty level at that height becomes the first level of the scene
        let lone = levels(&cx.ed.model)?;
        let reuse = ids.is_empty()
            && matches!(lone.as_slice(), [l] if l.1 != *name
                && (l.2 - elevation).abs() < 1e-6
                && super::scene_cmd::level_is_empty(&cx.ed.model, l.0));
        if reuse {
            let id = lone[0].0;
            step(cx, ToolStep::EditLevel { id, name: name.clone(), elevation: *elevation }, out)?;
        } else {
            step(cx, ToolStep::AddLevel { name: name.clone(), elevation: *elevation }, out)?;
        }
        let id = levels(&cx.ed.model)?
            .into_iter()
            .find(|l| &l.1 == name)
            .map(|l| l.0)
            .ok_or_else(|| PlanError(format!("level {name} was not made")))?;
        ids.push(id);
    }
    let mut keys = vec![];
    for lv in &s.replace {
        // an earlier item of the plan may have put more on the level since the call
        if let Some(why) = super::scene_cmd::cannot_clear(&cx.ed.model, *lv)? {
            return Err(PlanError(why));
        }
        for table in super::scene_cmd::CLEARED {
            let q = format!("SELECT id FROM {table} WHERE level=?1 ORDER BY id");
            let mut st = cx.ed.model.sql().prepare(&q)?;
            let rows = st.query_map([lv], |r| r.get::<_, i64>(0))?;
            for id in rows {
                keys.push((table.to_string(), id?));
            }
        }
    }
    let items = super::scene_cmd::with_levels(&s.items, &ids);
    // roofs the new storeys rise through and the scene's own roof covers: it takes their place
    let all = levels(&cx.ed.model)?;
    let elevation = |id: i64| all.iter().find(|l| l.0 == id).map_or(0.0, |l| l.2);
    let (walls, tops) = super::scene_cmd::walls_and_roofs(&items, elevation);
    for (id, lv, _, over) in super::scene_cmd::buried_roofs(&cx.ed.model, &walls, &tops) {
        if over && !s.replace.contains(&lv) && !keys.iter().any(|k| k.0 == "roof" && k.1 == id) {
            keys.push(("roof".to_string(), id));
        }
    }
    if !keys.is_empty() {
        super::plan::compile_delete(cx, &keys, out)?;
    }
    super::plan::compile_create(cx, s.slot0, &items, out)?;
    let door = |i: &usize| super::plan::ElRef { cat: "door".into(), id: super::plan::IdOrNew::New(s.slot0 + *i as u32) };
    if !s.flips.is_empty() {
        let doors = Targets::Refs(s.flips.iter().map(door).collect());
        compile(cx, &doors, &ModifyAct::Flip { hand: true }, out)?;
        compile(cx, &doors, &ModifyAct::Flip { hand: false }, out)?;
    }
    if s.hands.is_empty() {
        return Ok(());
    }
    let asks: Vec<_> = s
        .hands
        .iter()
        .map(|(i, h)| {
            let one = super::plan::ElRef { cat: s.items[*i].cat().into(), ..door(i) };
            (Targets::Refs(vec![one]), h.clone())
        })
        .collect();
    compile_hands(cx, &asks, out)
}

fn compile_hands(
    cx: &mut CompileCx<'_>,
    asks: &[(Targets, super::hand::Hand)],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    // rooms made by this same item have no outline until the held recompute runs
    cx.ed.model.settle_derived()?;
    cx.ed.model.hold_derived();
    let site = super::hand::site(&cx.ed.model).map_err(PlanError)?;
    let mut edits = vec![];
    for (target, ask) in asks {
        for k in resolve_change(cx, target)? {
            if !flippable(&cx.ed.model, &k)? {
                return Err(PlanError(format!("{} is not a door or window", k.text())));
            }
            let now = cx.ed.model.opening_swing(k.id)?;
            let swing = super::hand::swing_of(&cx.ed.model, &site, k.id, ask, now)
                .map_err(|e| PlanError(CmdError::wire(ErrorCode::InvalidArgs, format!("{}: {e}", k.text()))))?;
            cx.declared.insert((k.table().to_string(), k.id));
            edits.push(Edit::OpeningSwing { id: k.id, swing });
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    push(cx, out, ModelStep::Edits(edits))?;
    Ok(())
}
