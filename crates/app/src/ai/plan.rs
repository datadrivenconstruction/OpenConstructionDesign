// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The plan: items as intents, compiled against the scratch copy into exact model steps.
//! Intents survive a re-plan; steps and ids are rebuilt by `replay` every time.

use super::exec::{self, ModelStep, NewResolved};
use super::preview::PreviewSet;
use super::rel_value::{self, Skip};
use super::rows;
use super::sets::{norm_cat, ref_cat, table_of, Key, Sets};
use super::validate::PlanIssue;
use crate::editor::Editor;
use crate::query;
use crate::shell::panels::replace_type::{type_edits, Inst};
use crate::units::Units;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_gen::{GenOut, Generator};
use ddc_model::checks::{CheckRule, CheckScope, Finding, Fix};
use ddc_model::{
    BeamJoin, BeamSpec, CeilingSpec, ColumnSpec, CompHost, CompSpec, CurtainSpec, Edit, ElKey,
    GridLines, GridSpec, Just, LayerSpec, MemberShape, ModelDiff, MullionSection, OpeningSpec,
    ParamDef, ParamSpec, ParamType, ParamValue, RoofKind, RoofSpec, RoomSpec,
    RowKind, RunSpec, ShaftSpec, SlabSpec, StairShape, Swing, WallSpec,
};
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanError(pub String);

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<ddc_model::Error> for PlanError {
    fn from(e: ddc_model::Error) -> Self {
        // `mep.err.*` keys become sentences
        PlanError(crate::elem::mep::explain(&e))
    }
}

impl From<rusqlite::Error> for PlanError {
    fn from(e: rusqlite::Error) -> Self {
        PlanError(e.to_string())
    }
}

impl From<String> for PlanError {
    fn from(e: String) -> Self {
        PlanError(e)
    }
}

impl From<&str> for PlanError {
    fn from(e: &str) -> Self {
        PlanError(e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IdOrNew {
    Id(i64),
    New(u32),
}

/// Most references one range may stand for.
const MAX_RANGE: u32 = ddc_ai::limits::REF_RANGE.u32v();

/// `door:55`, `wall:n7`, `wall_type:3`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ElRef {
    pub cat: String,
    pub id: IdOrNew,
}

impl ElRef {
    pub fn parse(s: &str) -> Result<ElRef, PlanError> {
        let bad = || PlanError(format!("bad reference: {}", super::fmt::text(s)));
        let (cat, id) = s.trim().split_once(':').ok_or_else(bad)?;
        let id = match id.strip_prefix('n') {
            Some(n) => IdOrNew::New(n.parse().map_err(|_| bad())?),
            None => IdOrNew::Id(id.parse().map_err(|_| bad())?),
        };
        Ok(ElRef {
            cat: cat.trim().to_string(),
            id,
        })
    }

    /// A reference or a run of new ones, `column:n1..n4` (the form results use for three or
    /// more neighbours); the end is the number alone, as in the result. Ids have no ranges.
    pub fn parse_many(s: &str) -> Result<Vec<ElRef>, PlanError> {
        let Some((head, last)) = s.trim().split_once("..") else {
            return Ok(vec![ElRef::parse(s)?]);
        };
        let bad = || PlanError(format!("bad reference range: {}", super::fmt::text(s)));
        let first = ElRef::parse(head)?;
        let IdOrNew::New(a) = first.id else {
            return Err(bad());
        };
        let b: u32 = last.trim().strip_prefix('n').unwrap_or(last).parse().map_err(|_| bad())?;
        if b < a || b - a >= MAX_RANGE {
            return Err(bad());
        }
        Ok((a..=b).map(|n| ElRef::new(&first.cat, n)).collect())
    }

    pub fn new(cat: &str, slot: u32) -> ElRef {
        ElRef {
            cat: cat.to_string(),
            id: IdOrNew::New(slot),
        }
    }

    pub fn text(&self) -> String {
        match self.id {
            IdOrNew::Id(i) => format!("{}:{i}", self.cat),
            IdOrNew::New(n) => format!("{}:n{n}", self.cat),
        }
    }

    pub fn slot(&self) -> Option<u32> {
        match self.id {
            IdOrNew::New(n) => Some(n),
            IdOrNew::Id(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Targets {
    Filter(String),
    Set(u32),
    Refs(Vec<ElRef>),
    /// Frozen into `Refs` when the tool is called: the selection may change before a replay.
    Selection,
}

/// A roof made by drawing a profile: `(u, z)` over the segment `a`->`b`, drawn `depth` to
/// its left (an extrusion roof of the model).
#[derive(Clone, Debug, PartialEq)]
pub struct RoofVault {
    pub a: (f64, f64),
    pub b: (f64, f64),
    pub profile: Vec<(f64, f64)>,
    pub depth: f64,
}

/// One new element; foreign keys are references, so an element of this plan can be named.
#[derive(Clone, Debug, PartialEq)]
pub enum NewElem {
    Wall {
        level: i64,
        a: (f64, f64),
        b: (f64, f64),
        /// Arc axis a -> b: tan(sweep/4), > 0 counter-clockwise; 0 straight.
        bulge: f64,
        base_offset: f64,
        height: f64,
        wtype: Option<ElRef>,
    },
    Opening {
        wall: ElRef,
        along: f64,
        width: f64,
        height: f64,
        sill: f64,
        kind: String,
    },
    Slab {
        level: i64,
        stype: Option<ElRef>,
        offset: f64,
        outer: Vec<(f64, f64)>,
        holes: Vec<Vec<(f64, f64)>>,
    },
    Room {
        level: i64,
        name: String,
        number: String,
        point: (f64, f64),
        height: f64,
        /// Spec word of the room kind (`office`, `corridor`), written as its `RoomKind`
        /// property; empty for none.
        kind: String,
    },
    Column {
        level: i64,
        top_level: Option<i64>,
        mtype: Option<ElRef>,
        at: (f64, f64),
        base_offset: f64,
        top_offset: f64,
        rotation: f64,
        structural: bool,
        /// Top point of a slanted column (V and raked supports); `None`: vertical.
        top_at: Option<(f64, f64)>,
    },
    Beam {
        level: i64,
        mtype: Option<ElRef>,
        a: (f64, f64, f64),
        b: (f64, f64, f64),
        /// The part of the depth on the line `a`-`b`; `None`: [`beam_just`].
        zjust: Option<Just>,
    },
    Comp {
        level: i64,
        ctype: ElRef,
        at: (f64, f64, f64),
        rotation: f64,
        host: Option<ElRef>,
        /// Size of the instance against its type (the `Scale` value of a family that has it).
        scale: f64,
        /// Least clear trunk under the crown (the `MinClear` value of a tree family), m.
        min_clear: f64,
        /// On a roof: upright (true) or laid into the slope; `None`: as the family says.
        plumb: Option<bool>,
        /// Instance parameter values of the family (SI numbers or text), checked when asked for.
        values: Vec<(String, ddc_geom::component::Value)>,
        /// Family and type names of `ctype` when it is a row the model already has (the draft
        /// of a family made in this plan too): the type is found again by them at compile, so
        /// ticking items off cannot hand the instance another family's type.
        named: Option<(String, String)>,
    },
    Ceiling {
        level: i64,
        stype: Option<ElRef>,
        height: f64,
        outer: Vec<(f64, f64)>,
        holes: Vec<Vec<(f64, f64)>>,
    },
    Roof {
        level: i64,
        stype: Option<ElRef>,
        offset: f64,
        overhang: f64,
        ring: Vec<(f64, f64)>,
        slope: Option<f64>,
        /// Degrees per ring edge, `None` a vertical gable; empty means `slope` on every edge.
        edges: Vec<Option<f64>>,
        /// The roof drawn as a vault over its ring instead of sloped by its edges.
        vault: Option<RoofVault>,
        /// One plane rising at `slope` to the left of a->b, a line off the ring; every ring edge
        /// is then a gable.
        eave: Option<((f64, f64), (f64, f64))>,
    },
    Stair {
        level: i64,
        top_level: i64,
        origin: (f64, f64),
        angle: f64,
    },
    Pipe {
        system: ElRef,
        level: i64,
        material: String,
        dn: u32,
        points: Vec<(f64, f64, f64)>,
        /// A duct, cable tray or conduit instead of a catalog pipe.
        section: Option<RunSection>,
        /// Insulation thickness, m; 0 for none.
        insulation: f64,
    },
    Curtain {
        level: i64,
        name: String,
        a: (f64, f64),
        b: (f64, f64),
        base_offset: f64,
        height: f64,
        spacing: (f64, f64),
        mullion: (f64, f64),
        /// Height of the opaque band above the base, 0 for none: the first row is solid.
        spandrel: f64,
        /// Arc of the base line as a wall's: 0 straight.
        bulge: f64,
    },
    /// A stair of a generator: any shape, the storey made exact by `top_offset`.
    GenStair {
        level: i64,
        top_level: i64,
        top_offset: f64,
        origin: (f64, f64),
        angle: f64,
        shape: StairShape,
        width: f64,
        max_riser: f64,
        landing: f64,
    },
    Shaft {
        level: i64,
        top_level: i64,
        base_offset: f64,
        top_offset: f64,
        ring: Vec<(f64, f64)>,
    },
    Grid {
        name: String,
        a: (f64, f64),
        b: (f64, f64),
    },
    /// Steel connection (g5): type key, joined columns and beams, `key=value;...` params.
    SteelConn {
        level: i64,
        kind: String,
        members: Vec<ElRef>,
        params: String,
    },
    /// Guard rail along `path` (x, y, z above the level), or along side `.1` (0 left, 1 right
    /// going up) of a stair, the path then unused.
    Railing {
        level: i64,
        path: Vec<(f64, f64, f64)>,
        stair: Option<(ElRef, u8)>,
        height: f64,
    },
}

impl NewElem {
    /// The category word a created element answers to in references.
    pub fn cat(&self) -> &'static str {
        match self {
            NewElem::Wall { .. } => "wall",
            NewElem::Opening { kind, .. } if kind == "window" => "window",
            NewElem::Opening { .. } => "door",
            NewElem::Slab { .. } => "floor",
            NewElem::Room { .. } => "room",
            NewElem::Column { .. } => "column",
            NewElem::Beam { .. } => "beam",
            NewElem::Comp { .. } => "comp",
            NewElem::Ceiling { .. } => "ceiling",
            NewElem::Roof { .. } => "roof",
            NewElem::Stair { .. } => "stair",
            NewElem::Pipe { .. } => "mep",
            NewElem::Curtain { .. } => "curtain",
            NewElem::GenStair { .. } => "stair",
            NewElem::Shaft { .. } => "shaft",
            NewElem::Grid { .. } => "grid",
            NewElem::SteelConn { .. } => "steel_conn",
            NewElem::Railing { .. } => "railing",
        }
    }

    fn refs(&self) -> Vec<&ElRef> {
        let mut out = vec![];
        match self {
            NewElem::Wall { wtype: Some(r), .. }
            | NewElem::Slab { stype: Some(r), .. }
            | NewElem::Column { mtype: Some(r), .. }
            | NewElem::Beam { mtype: Some(r), .. }
            | NewElem::Ceiling { stype: Some(r), .. }
            | NewElem::Roof { stype: Some(r), .. }
            | NewElem::Opening { wall: r, .. }
            | NewElem::Pipe { system: r, .. } => out.push(r),
            NewElem::Comp { ctype, host, .. } => {
                out.push(ctype);
                out.extend(host.iter());
            }
            NewElem::SteelConn { members, .. } => out.extend(members.iter()),
            NewElem::Railing { stair: Some((r, _)), .. } => out.push(r),
            _ => {}
        }
        out
    }

    /// The same references as `refs`, for renumbering slots.
    pub(crate) fn refs_mut(&mut self) -> Vec<&mut ElRef> {
        let mut out = vec![];
        match self {
            NewElem::Wall { wtype: Some(r), .. }
            | NewElem::Slab { stype: Some(r), .. }
            | NewElem::Column { mtype: Some(r), .. }
            | NewElem::Beam { mtype: Some(r), .. }
            | NewElem::Ceiling { stype: Some(r), .. }
            | NewElem::Roof { stype: Some(r), .. }
            | NewElem::Opening { wall: r, .. }
            | NewElem::Pipe { system: r, .. } => out.push(r),
            NewElem::Comp { ctype, host, .. } => {
                out.push(ctype);
                out.extend(host.iter_mut());
            }
            NewElem::SteelConn { members, .. } => out.extend(members.iter_mut()),
            NewElem::Railing { stair: Some((r, _)), .. } => out.push(r),
            _ => {}
        }
        out
    }
}

/// Section of a run that is not a catalog pipe: duct, tray or conduit, width or diameter and
/// height (0 for round), m.
#[derive(Clone, Debug, PartialEq)]
pub struct RunSection {
    pub domain: ddc_model::MepDomain,
    pub w: f64,
    pub h: f64,
}

impl RunSection {
    pub fn section(&self) -> Result<ddc_model::MepSection, PlanError> {
        use ddc_model::{MepDomain, MepSection, MepShape};
        let ok = |v: f64| v.is_finite() && v > 0.0;
        if !ok(self.w) || !(self.h == 0.0 || ok(self.h)) {
            return Err(PlanError("run size must be above zero".into()));
        }
        let shape = if self.h == 0.0 {
            MepShape::Round { d: self.w }
        } else {
            MepShape::Rect {
                w: self.w,
                h: self.h,
            }
        };
        let mut s = MepSection::new(self.domain, shape);
        if self.domain == MepDomain::Duct {
            s.wall = 0.0008;
        }
        Ok(s)
    }
}

/// What `create_type` adds: the type table follows from the category.
#[derive(Clone, Debug, PartialEq)]
pub struct NewType {
    pub slot: u32,
    pub cat: String,
    pub name: String,
    pub layers: Vec<LayerSpec>,
    pub shape: Option<String>,
    pub material: String,
    pub family: Option<String>,
    pub values: Vec<(String, ParamValue)>,
    /// Text of a library family, loaded first when the model lacks the family.
    pub def: Option<String>,
}

/// A family text loaded and one instance of it placed (`load_family` with `place`): the
/// instance is previewed as a draft in the model; Apply loads and places in one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct FamilyPlace {
    /// The checked text, nested project families embedded.
    pub def: String,
    /// The family name the text declares.
    pub name: String,
    /// The type of the family to place; `None` takes its first type.
    pub ty: Option<String>,
    pub level: i64,
    pub at: (f64, f64, f64),
    pub rotation: f64,
    /// Slot of the placed instance, so later items can name it.
    pub slot: u32,
}

/// A finding kept by reference: the fix is taken again from a re-run of its rule on replay.
#[derive(Clone, Debug)]
pub struct FindingRef {
    pub id: String,
    pub rule: String,
    pub key: String,
    pub elements: Vec<ElKey>,
    pub fix: Fix,
}

#[derive(Clone, Debug)]
pub enum PlanOp {
    Assign {
        target: Targets,
        set: Vec<query::Assign>,
    },
    ReplaceType {
        target: Targets,
        to: ElRef,
    },
    /// Item `i` gets slot `slot0 + i`, stable across replays.
    Create {
        slot0: u32,
        items: Vec<NewElem>,
        /// Door or window type of item `i` from the library; shorter than `items` when untyped.
        lib: Vec<Option<ddc_model::DoorWindowTypeSpec>>,
    },
    Delete {
        target: Targets,
    },
    NewType(NewType),
    /// A wall type whose layers (by position) have roles the AI named; `None` stores nothing.
    NewTypeRoles(NewType, Vec<Option<ddc_model::LayerFn>>),
    NewParam(ParamSpec),
    LoadFamily {
        def: String,
    },
    PlaceFamily(Box<FamilyPlace>),
    /// A family from structured JSON (`define_family`); it lands as a draft.
    DefineFamily {
        def: J,
    },
    /// Geometry ops (`create_geometry`); op `i` that creates a row gets slot `slot0 + i`.
    Geometry {
        slot0: u32,
        ops: Vec<J>,
    },
    /// A sandboxed geometry script (`run_script`, `rerun_recipe`); local slot `k` is `slot0 + k`.
    Script {
        slot0: u32,
        item: Arc<super::script_tools::ScriptItem>,
    },
    /// `slot0`..: room for the largest variant, whichever seed is chosen later.
    Generate {
        id: String,
        params: J,
        seed: u64,
        level: i64,
        slot0: u32,
    },
    Fix(FindingRef),
    /// A wall type layer change or a copy of wall types from another file.
    WallType(super::type_lib_plan::WallTypeOp),
    /// Networks routed, fixtures placed, devices powered: planned again on each compile.
    Mep(super::mep_plan::MepOp),
    /// A whole building from a spec, rebuilt on every compile in fixed slot blocks.
    Project(super::project_plan::ProjectOp),
    /// A process plant from a brief: its elements and pipes, brought in place on each compile.
    Plant(super::plant_plan::PlantOp),
    /// Sheets of a drawing set: tags first, then the planned sheets on the tagged model.
    /// The flag: sheet words in Russian.
    DrawingSet(ddc_io::sheets::DsetOptions, ddc_ui::Lang),
    /// A modify tool on a target: move, copy, rotate, mirror, scale, array, offset, split, pin.
    Modify {
        target: Targets,
        act: super::modify_plan::ModifyAct,
    },
    /// A level or automatic-rooms tool: no element target.
    Tool(super::modify_plan::ToolAct),
}

impl PlanOp {
    /// Lower-case names of the families whose types this op places or extends.
    pub fn families_needed(&self) -> Vec<String> {
        match self {
            PlanOp::Create { items, .. } => items
                .iter()
                .filter_map(|e| match e {
                    NewElem::Comp { named: Some((f, _)), .. } => Some(f.to_lowercase()),
                    _ => None,
                })
                .collect(),
            PlanOp::NewType(t) | PlanOp::NewTypeRoles(t, _) if t.cat == "comp" && t.def.is_none() => {
                t.family.iter().map(|f| f.trim().to_lowercase()).collect()
            }
            _ => vec![],
        }
    }

    /// Lower-case name of the family this op brings into the model.
    pub fn family_made(&self) -> Option<String> {
        let name = match self {
            PlanOp::DefineFamily { def } => def["name"].as_str()?.to_string(),
            PlanOp::PlaceFamily(p) => p.name.clone(),
            PlanOp::LoadFamily { def } => ddc_geom::component::Family::parse(def).ok()?.name,
            PlanOp::NewType(t) | PlanOp::NewTypeRoles(t, _) if t.def.is_some() => t.family.clone()?,
            _ => return None,
        };
        Some(name.trim().to_lowercase())
    }

    /// Slots this op reads: where `depends_on` comes from.
    pub fn slots_used(&self) -> Vec<u32> {
        let of_target = |t: &Targets| -> Vec<u32> {
            match t {
                Targets::Refs(r) => r.iter().filter_map(ElRef::slot).collect(),
                _ => vec![],
            }
        };
        match self {
            PlanOp::Assign { target, .. }
            | PlanOp::Delete { target }
            | PlanOp::Modify { target, .. } => of_target(target),
            PlanOp::ReplaceType { target, to } => {
                let mut v = of_target(target);
                v.extend(to.slot());
                v
            }
            PlanOp::Create { slot0, items, .. } => {
                let own = *slot0..*slot0 + items.len() as u32;
                items
                    .iter()
                    .flat_map(NewElem::refs)
                    .filter_map(ElRef::slot)
                    .filter(|s| !own.contains(s))
                    .collect()
            }
            PlanOp::NewType(_)
            | PlanOp::NewTypeRoles(..)
            | PlanOp::NewParam(_)
            | PlanOp::LoadFamily { .. }
            | PlanOp::PlaceFamily(_)
            | PlanOp::DefineFamily { .. }
            | PlanOp::Geometry { .. }
            | PlanOp::Script { .. }
            | PlanOp::Generate { .. }
            | PlanOp::Fix(_)
            | PlanOp::WallType(_)
            | PlanOp::Mep(_)
            | PlanOp::Project(_)
            | PlanOp::Plant(_)
            | PlanOp::DrawingSet(..)
            | PlanOp::Tool(_) => vec![],
        }
    }
}

/// Audit text of a plan step: the first line is the history title, the rest the reason beside it.
pub fn audit_text(title: &str, why: &str) -> Option<String> {
    let why = super::fmt::clip(why, ddc_ai::catalog::MAX_WHY_CHARS);
    match (title.is_empty(), why.is_empty()) {
        (true, true) => None,
        (_, true) => Some(title.to_string()),
        (_, false) => Some(format!("{title}
{why}")),
    }
}

#[derive(Clone, Debug)]
pub struct PlanItem {
    pub id: u32,
    pub title: String,
    /// Why the model proposed it; empty for plans made before the field existed.
    pub why: String,
    pub op: PlanOp,
    pub checked: bool,
    pub depends_on: Vec<u32>,
    pub actor: String,
    pub conflict: Option<String>,
    /// What the item read and wrote; shared, since the card clones items on every publish.
    pub sets: Arc<super::readset::ItemSets>,
}

#[derive(Clone)]
pub struct CompiledPlan {
    pub base_head: u64,
    pub steps: Arc<Vec<ModelStep>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElemDiff {
    pub key: ElKey,
    pub kind: RowKind,
    pub item: Option<u32>,
    pub level: Option<i64>,
    pub label: String,
    pub cells: Vec<ddc_model::CellDiff>,
}

/// `key`: a total (`walls`, `slab_area`) or `volume:<material>` / `area:<material>`.
#[derive(Clone, Debug, PartialEq)]
pub struct QtyDelta {
    pub key: String,
    pub level: Option<i64>,
    pub before: f64,
    pub after: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VariantInfo {
    pub id: u32,
    pub seed: u64,
    /// What sets this variant apart, as the generator states it.
    pub criterion: String,
    pub metrics: Vec<(String, f64)>,
    /// Milliseconds the generator took to build this variant.
    pub build_ms: u64,
    /// Blocking and warning findings of the plan with this variant; known once it was shown.
    pub audit: Option<(u32, u32)>,
}

/// What the card shows. `ack` is the last plan-affecting message the worker has processed: the
/// UI keeps Apply off until it catches up, so a just-unticked item can never be applied.
pub struct PlanView {
    pub items: Vec<PlanItem>,
    pub diff: Vec<ElemDiff>,
    pub secondary: usize,
    pub qty: Vec<QtyDelta>,
    pub issues: Vec<PlanIssue>,
    /// What the main model's caps say about a plan gated as a draft; empty for a main plan.
    pub main_issues: Vec<PlanIssue>,
    pub preview: Arc<PreviewSet>,
    pub compiled: CompiledPlan,
    pub stale: bool,
    pub variants: Vec<VariantInfo>,
    pub variant: u32,
    /// `diff` holds only the first page of the changes; `scan` counts and digests all of them.
    pub truncated: bool,
    pub scan: ddc_model::DiffScan,
    pub flagged: u32,
    pub ack: u64,
    /// The target `issues` were gated with: a draft skips the main model's caps.
    pub gated: super::validate::Target,
    pub allow_large: bool,
    /// Agent items that joined the card after the person last looked: Apply stays off until
    /// the person confirms the review.
    pub unreviewed: Vec<u32>,
    /// Time to the expiry of the agent's waiting items when the card was published.
    pub expires_in: Option<std::time::Duration>,
    /// Files to write once the card is applied; the card lets the person change them.
    pub deliver: Option<crate::deliver::Outputs>,
    /// Critic rounds run on this draft and the findings still open after them.
    pub self_check: Option<super::critic_hook::SelfCheck>,
    /// The chat tool step (`StepLink` number) that added each item; items from elsewhere have none.
    pub origin: HashMap<u32, u32>,
}

/// The agents that proposed the ticked items, each named once (the person's own items excluded).
pub fn proposers(items: &[PlanItem]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for i in items.iter().filter(|i| i.checked) {
        if let Some(n) = i.actor.strip_prefix(super::session::ACTOR_PREFIX) {
            if !out.iter().any(|o| o == n) {
                out.push(n.to_string());
            }
        }
    }
    out
}

impl PlanView {
    pub fn blocked(&self) -> bool {
        self.issues
            .iter()
            .any(|i| i.level == super::validate::IssueLevel::Block)
    }

    /// The main model's caps for a plan gated as a draft: Apply is its only way into the main model.
    pub fn main_gate_blocks(&self) -> bool {
        self.main_issues
            .iter()
            .any(|i| i.level == super::validate::IssueLevel::Block)
    }
}

/// Owner item of every reserved slot, kept as runs: a project reserves one run, not one entry
/// per slot, so memory follows the number of reservations.
#[derive(Default, Clone, Debug)]
pub struct SlotOwners {
    /// `(first slot, length, owner)`, sorted by first slot, never overlapping.
    runs: Vec<(u32, u32, u32)>,
}

impl SlotOwners {
    pub fn reserve(&mut self, first: u32, n: u32, owner: u32) {
        if n == 0 {
            return;
        }
        let at = self.runs.partition_point(|r| r.0 < first);
        self.runs.insert(at, (first, n, owner));
    }

    pub fn get(&self, slot: &u32) -> Option<&u32> {
        let at = self.runs.partition_point(|r| r.0 <= *slot).checked_sub(1)?;
        let r = &self.runs[at];
        (*slot - r.0 < r.1).then_some(&r.2)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&u32, &mut u32) -> bool) {
        self.runs.retain_mut(|r| keep(&r.0, &mut r.2));
    }

    /// Runs kept, not slots.
    pub fn runs(&self) -> usize {
        self.runs.len()
    }

    /// Slots covered by all runs.
    pub fn slots(&self) -> u64 {
        self.runs.iter().map(|r| r.1 as u64).sum()
    }

    /// Keeps the runs whose owner passes `keep`.
    pub fn filtered(&self, keep: impl Fn(u32) -> bool) -> SlotOwners {
        SlotOwners { runs: self.runs.iter().filter(|r| keep(r.2)).copied().collect() }
    }

    /// Moves every slot up by `slots` and every owner up by `items`.
    pub fn shift(&mut self, slots: u32, items: u32) {
        for r in self.runs.iter_mut() {
            r.0 += slots;
            r.2 += items;
        }
    }
}

/// Live state of a plan on the scratch copy.
#[derive(Clone, Default)]
pub struct PlanState {
    pub items: Vec<PlanItem>,
    pub next_item: u32,
    pub next_slot: u32,
    pub slots: HashMap<u32, i64>,
    pub slot_owner: SlotOwners,
    pub steps: Vec<(u32, Vec<ModelStep>)>,
    pub declared: HashMap<u32, HashSet<ElKey>>,
    pub skips: HashMap<u32, Vec<Skip>>,
    /// Of each project item: how many runs it took away and how many it drew.
    pub redrawn: HashMap<u32, (usize, usize)>,
    /// Connections a step could not take along; `Model::torn_runs` tells which still stand open.
    pub torn: Vec<ddc_model::Torn>,
    pub variants: Vec<VariantInfo>,
    pub variant: u32,
    pub allow_large: bool,
    /// The project units each item was written in: its numbers mean the same on every replay.
    pub units: HashMap<u32, Units>,
    /// Files a tool asked for (`outputs`), written after the person's Apply.
    pub deliver: Option<crate::deliver::Outputs>,
    /// The drawing set item those files came with.
    pub deliver_item: Option<u32>,
    /// Items a live change hit (`conflict::conflicts`): not compiled again, the conflict stays
    /// until the person unticks the item or the plan ends.
    pub held: HashMap<u32, String>,
    /// Places freed by `replan_items`, in order: (the item to insert before, attempts so far,
    /// the actor who freed them). That actor's next items take them, so the plan keeps its order.
    pub refill: std::collections::VecDeque<(Option<u32>, u8, String)>,
    /// Replans each item descends from: the automatic turn stops at `replan::MAX_TRIES`.
    pub tries: HashMap<u32, u8>,
    /// The chat tool step that added each item, for the card's step badges.
    pub origin: HashMap<u32, u32>,
}

/// Rows of the plan's slots, by the category a reference names.
pub struct SlotRefs<'a> {
    plan: &'a PlanState,
    /// Rows each item made, read once.
    made: std::cell::RefCell<HashMap<u32, HashSet<ElKey>>>,
}

impl SlotRefs<'_> {
    /// The row slot `n` made; `None` when it made another kind of element than `cat`, whose row
    /// number would name a stranger.
    pub fn row(&self, cat: &str, n: u32) -> Option<i64> {
        let id = *self.plan.slots.get(&n)?;
        let Some(want) = ref_cat(cat).map(table_of).filter(|t| !t.is_empty()) else { return Some(id) };
        let Some(owner) = self.plan.slot_owner.get(&n) else { return Some(id) };
        let item = self.plan.items.iter().find(|i| i.id == *owner);
        if let Some(PlanOp::Create { slot0, items, .. }) = item.map(|i| &i.op) {
            let new = n.checked_sub(*slot0).and_then(|i| items.get(i as usize));
            return new.is_none_or(|e| table_of(e.cat()) == want).then_some(id);
        }
        let mut all = self.made.borrow_mut();
        let made = all.entry(*owner).or_insert_with(|| {
            let steps = self.plan.steps.iter().filter(|s| s.0 == *owner).flat_map(|s| s.1.iter());
            steps.flat_map(super::exec::created_keys).collect()
        });
        (made.is_empty() || made.contains(&(want.to_string(), id))).then_some(id)
    }
}

impl PlanState {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `origin` of the items still in the plan.
    pub fn origin_of_items(&self) -> HashMap<u32, u32> {
        self.items
            .iter()
            .filter_map(|i| Some((i.id, *self.origin.get(&i.id)?)))
            .collect()
    }

    /// Elements the plan creates, by table, counted once each, in table order.
    pub fn made_by_table(&self) -> Vec<(String, u32)> {
        let mut seen: HashSet<ElKey> = HashSet::new();
        let mut by: std::collections::BTreeMap<String, u32> = Default::default();
        for k in self
            .steps
            .iter()
            .flat_map(|s| s.1.iter())
            .flat_map(super::exec::created_keys)
        {
            if counted(&k.0) && seen.insert(k.clone()) {
                *by.entry(k.0).or_default() += 1;
            }
        }
        by.into_iter().collect()
    }

    pub fn compiled(&self, base_head: u64) -> CompiledPlan {
        let steps: Vec<ModelStep> = self
            .steps
            .iter()
            .flat_map(|s| s.1.iter().cloned())
            .collect();
        CompiledPlan {
            base_head,
            steps: Arc::new(steps),
        }
    }

    pub fn reserve_slots(&mut self, n: u32, item: u32) -> u32 {
        let s0 = self.next_slot + 1;
        self.next_slot += n;
        self.slot_owner.reserve(s0, n, item);
        s0
    }

    /// A `cat:nK` in a text value whose slot K made an element of another kind, with the reason.
    pub fn wrong_slot(&self, text: &str) -> Option<String> {
        for w in text.split([',', ' ']) {
            let Some((cat, n)) = w.trim().split_once(":n") else { continue };
            let Ok(n) = n.parse::<u32>() else { continue };
            let Some(want) = ref_cat(cat).map(table_of) else { continue };
            let (Some(&id), Some(owner)) = (self.slots.get(&n), self.slot_owner.get(&n)) else {
                return Some(format!("no new element n{n} in this plan"));
            };
            let made: Vec<ElKey> =
                self.steps.iter().filter(|s| s.0 == *owner).flat_map(|s| s.1.iter()).flat_map(super::exec::created_keys).collect();
            let has = |t: &str| made.iter().any(|k| k.1 == id && k.0 == t);
            if !made.is_empty() && !has(want) {
                return Some(format!("{cat}:n{n} is not a {cat}: that slot made another kind of element"));
            }
        }
        None
    }

    /// Reads `cat:nK` references of this plan.
    pub fn slot_refs(&self) -> SlotRefs<'_> {
        SlotRefs { plan: self, made: Default::default() }
    }

    /// Dependencies from slots plus parameters this item writes by name.
    pub fn depends_of(&self, op: &PlanOp) -> Vec<u32> {
        let mut d: Vec<u32> = op
            .slots_used()
            .iter()
            .filter_map(|s| self.slot_owner.get(s).copied())
            .collect();
        // a placement of a family type, or a type of a family, waits for the item that makes the family
        let needed = op.families_needed();
        if !needed.is_empty() {
            d.extend(self.items.iter().filter(|it| it.op.family_made().is_some_and(|f| needed.contains(&f))).map(|it| it.id));
        }
        if let PlanOp::Assign { set, .. } = op {
            for it in &self.items {
                if let PlanOp::NewParam(p) = &it.op {
                    if set
                        .iter()
                        .any(|a| a.key.to_lowercase() == p.name.to_lowercase())
                    {
                        d.push(it.id);
                    }
                }
            }
        }
        d.sort_unstable();
        d.dedup();
        d
    }

    /// Items that created an element this op names by its raw id: a set frozen while the plan
    /// was on the copy, or a reference read from it. Slots do not show these.
    pub fn depends_on_created(&self, op: &PlanOp, sets: &Sets) -> Vec<u32> {
        let mut made: HashMap<ElKey, u32> = HashMap::new();
        for (id, steps) in &self.steps {
            for k in steps.iter().flat_map(exec::created_keys) {
                made.insert(k, *id);
            }
        }
        if made.is_empty() {
            return vec![];
        }
        let names = named_keys(op, sets);
        let mut d: Vec<u32> = names.iter().filter_map(|k| made.get(k).copied()).collect();
        d.sort_unstable();
        d.dedup();
        d
    }
}

/// [`named_keys`] as point reads.
pub fn named_reads(op: &PlanOp, sets: &Sets) -> super::readset::ReadSet {
    let mut r = super::readset::ReadSet::default();
    named_keys(op, sets).iter().for_each(|k| r.el(k));
    r
}

/// Elements an op names by raw id: a frozen set, references, a type, a finding's elements.
pub fn named_keys(op: &PlanOp, sets: &Sets) -> Vec<ElKey> {
    let mut names: Vec<ElKey> = vec![];
    {
        match op {
            PlanOp::Assign { target, .. }
            | PlanOp::Delete { target }
            | PlanOp::Modify { target, .. } => target_names(target, sets, &mut names),
            PlanOp::ReplaceType { target, to } => {
                target_names(target, sets, &mut names);
                names.extend(raw_name(to));
            }
            PlanOp::Create { items, .. } => {
                names.extend(items.iter().flat_map(NewElem::refs).filter_map(raw_name))
            }
            PlanOp::Tool(super::modify_plan::ToolAct::AuthorScene(s)) => {
                names.extend(s.items.iter().flat_map(NewElem::refs).filter_map(raw_name))
            }
            PlanOp::Fix(f) => names.extend(f.elements.iter().cloned()),
            PlanOp::WallType(super::type_lib_plan::WallTypeOp::Layer { ty, .. }) => {
                names.push(("wall_type".to_string(), *ty))
            }
            PlanOp::NewType(_)
            | PlanOp::NewTypeRoles(..)
            | PlanOp::NewParam(_)
            | PlanOp::LoadFamily { .. }
            | PlanOp::PlaceFamily(_)
            | PlanOp::DefineFamily { .. }
            | PlanOp::Geometry { .. }
            | PlanOp::Script { .. }
            | PlanOp::Generate { .. }
            | PlanOp::WallType(_)
            | PlanOp::Project(_)
            | PlanOp::Plant(_)
            | PlanOp::DrawingSet(..)
            | PlanOp::Tool(_) => {}
            PlanOp::Mep(m) => names.extend(m.elements()),
        }
    }
    names
}

fn raw_name(r: &ElRef) -> Option<ElKey> {
    let IdOrNew::Id(id) = r.id else {
        return None;
    };
    let table = type_table(&r.cat)
        .ok()
        .or_else(|| ref_cat(&r.cat).map(table_of))?;
    Some((table.to_string(), id))
}

/// The first key of the op's frozen set that another element holds now. References carry only a
/// category and an id: they cannot tell, and `resolve_ref` checks what it can.
pub fn replaced_key(op: &PlanOp, sets: &Sets) -> Option<Key> {
    match op {
        PlanOp::Assign { target, .. }
        | PlanOp::Delete { target }
        | PlanOp::Modify { target, .. }
        | PlanOp::ReplaceType { target, .. } => match target {
            Targets::Set(n) => sets.get(*n)?.replaced,
            _ => None,
        },
        _ => None,
    }
}

fn target_names(t: &Targets, sets: &Sets, out: &mut Vec<ElKey>) {
    match t {
        Targets::Set(n) => {
            if let Some(s) = sets.get(*n) {
                out.extend(s.keys.iter().map(Key::el));
            }
        }
        Targets::Refs(r) => out.extend(r.iter().filter_map(raw_name)),
        Targets::Filter(_) | Targets::Selection => {}
    }
}

/// Everything compiling needs: scratch editor plus read-only session data.
pub struct CompileCx<'a> {
    pub ed: &'a mut Editor,
    pub slots: &'a mut HashMap<u32, i64>,
    pub sets: &'a Sets,
    pub gens: &'a [&'static dyn Generator],
    pub rules: &'a [&'static dyn CheckRule],
    /// Elements the item announces; everything else in the diff is a side effect.
    pub declared: HashSet<ElKey>,
    /// Elements the item left out with the reason; the rest of the item still applies.
    pub skips: Vec<Skip>,
}

/// The runs before a project item compiles; None for every other item.
pub(super) fn runs_of(ed: &Editor, op: &PlanOp) -> Option<HashSet<i64>> {
    matches!(op, PlanOp::Project(_)).then(|| ed.model.mep_runs(None).unwrap_or_default().into_iter().collect())
}

/// (taken away, drawn) since [`runs_of`].
pub(super) fn redrawn(ed: &Editor, before: &HashSet<i64>) -> Option<(usize, usize)> {
    let now: HashSet<i64> = ed.model.mep_runs(None).ok()?.into_iter().collect();
    Some((before.difference(&now).count(), now.difference(before).count()))
}

/// Compiles and executes one item on the scratch copy; a failure leaves the copy as it was.
pub fn compile_one(cx: &mut CompileCx<'_>, op: &PlanOp) -> Result<Vec<ModelStep>, PlanError> {
    let top = cx.ed.model.op_top()?;
    let saved = cx.slots.clone();
    // a project's own rebuild works around its locks (`project_plan::revise`)
    let own = match op {
        PlanOp::Project(p) => Some(p.pid.as_str()),
        _ => None,
    };
    let locked = super::storey_lock::before(&cx.ed.model, own)?;
    let mut held = locked.runs();
    let rebuilt = match own {
        Some(pid) => super::project_plan::own_runs(&cx.ed.model, pid)?,
        None => vec![],
    };
    held.extend(&rebuilt);
    let access = super::access::before(&cx.ed.model)?;
    // derived tables once per item, as the Apply recomputes them once (`exec::exec_all`)
    cx.ed.model.hold_derived();
    // a plan moves a device and its run in separate steps: nothing is judged in between
    let (run, _) = ddc_model::with_deferred_follow(|| {
        ddc_model::with_held_runs(held, || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile(cx, op))))
    });
    let settled = cx.ed.model.settle_derived();
    let res = match run {
        Ok(r) => r.and_then(|steps| settled.map(|()| steps).map_err(PlanError::from)),
        Err(panic) => {
            access.end(&cx.ed.model);
            std::panic::resume_unwind(panic)
        }
    };
    let refused = |m: &ddc_model::Model| match locked.refusal(m)? {
        None => access.refusal(m),
        why => Ok(why),
    };
    let res = res.and_then(|steps| match refused(&cx.ed.model)? {
        Some(why) => Err(PlanError(why)),
        // a loop that met a stop may have left its work short without an error
        None if ddc_geom::cancel::met() => Err(ddc_model::Error::Cancelled.into()),
        None => Ok(steps),
    });
    access.end(&cx.ed.model);
    // the Apply holds the same runs around the same steps (`exec::exec_held`)
    let res = res.map(|mut steps| {
        if !rebuilt.is_empty() && !steps.is_empty() {
            steps.insert(0, ModelStep::Hold(rebuilt));
            steps.push(ModelStep::Hold(vec![]));
        }
        steps
    });
    if res.is_err() {
        cx.ed.model.rollback_to(top)?;
        *cx.slots = saved;
    }
    // the editor reads level data: a stale copy would misreport later items
    let _s = ddc_model::perf::span("draft.reload");
    ddc_geom::cancel::shielded(|| cx.ed.reload())?;
    res
}

pub(super) fn push(
    cx: &mut CompileCx<'_>,
    out: &mut Vec<ModelStep>,
    mut s: ModelStep,
) -> Result<Vec<i64>, PlanError> {
    ddc_geom::cancel::check().map_err(|_| ddc_model::Error::Cancelled)?;
    let ids = exec::fill(&mut cx.ed.model, &mut s)?;
    out.push(s);
    Ok(ids)
}

fn compile(cx: &mut CompileCx<'_>, op: &PlanOp) -> Result<Vec<ModelStep>, PlanError> {
    let mut out = vec![];
    match op {
        PlanOp::Assign { target, set } => compile_assign(cx, target, set, &mut out)?,
        PlanOp::ReplaceType { target, to } => compile_replace(cx, target, to, &mut out)?,
        PlanOp::Create { slot0, items, lib } => {
            // a column or beam the call gives no type is sized for its span (`member_fit`)
            let items = super::member_fit::typed(cx, items, &mut out)?;
            compile_create(cx, *slot0, &items, &mut out)?;
            type_created(cx, *slot0, lib, &mut out)?;
        }
        PlanOp::Delete { target } => {
            let keys = resolve_change(cx, target)?;
            compile_delete(cx, &keys.iter().map(Key::el).collect::<Vec<_>>(), &mut out)?;
        }
        PlanOp::NewType(t) => compile_type(cx, t, &[], &mut out)?,
        PlanOp::NewTypeRoles(t, roles) => compile_type(cx, t, roles, &mut out)?,
        PlanOp::NewParam(p) => {
            push(
                cx,
                &mut out,
                ModelStep::Edits(vec![Edit::NewParam(p.clone())]),
            )?;
        }
        PlanOp::LoadFamily { def } => {
            push(
                cx,
                &mut out,
                ModelStep::Family {
                    def: def.clone(),
                    overwrite: false,
                },
            )?;
        }
        PlanOp::DefineFamily { def } => {
            push(cx, &mut out, ModelStep::DefineFamily { json: def.to_string() })?;
        }
        PlanOp::PlaceFamily(p) => compile_place_family(cx, p, &mut out)?,
        PlanOp::Geometry { slot0, ops } => super::geo_tools::compile(cx, *slot0, ops, &mut out)?,
        PlanOp::Script { slot0, item } => {
            super::script_tools::compile(cx, *slot0, item, &mut out)?
        }
        PlanOp::Generate {
            id,
            params,
            seed,
            level,
            slot0,
        } => {
            let g = cx
                .gens
                .iter()
                .find(|g| g.id() == id)
                .ok_or_else(|| PlanError(format!("no generator {id}")))?;
            match g
                .build(params, *seed)
                .map_err(|e| PlanError(e.to_string()))?
            {
                GenOut::Layout(l) => {
                    super::gen_map::compile_layout(cx, &l, *level, *slot0, &mut out)?
                }
                GenOut::Family { def } => {
                    push(
                        cx,
                        &mut out,
                        ModelStep::Family {
                            def,
                            overwrite: false,
                        },
                    )?;
                }
                GenOut::Steel { frame, hall, joints, .. } => {
                    let step = ModelStep::SteelFrame {
                        level: *level,
                        frame: std::sync::Arc::new(*frame),
                        expect: vec![],
                        joints,
                    };
                    push(cx, &mut out, step)?;
                    if let Some(h) = hall {
                        super::gen_map::compile_hall(cx, &h, *level, *slot0, &mut out)?;
                    }
                }
            }
        }
        PlanOp::Fix(f) => compile_fix(cx, f, &mut out)?,
        PlanOp::WallType(w) => super::type_lib_plan::compile(cx, w, &mut out)?,
        PlanOp::Mep(m) => super::mep_plan::compile(cx, m, &mut out)?,
        PlanOp::Project(p) => super::project_plan::compile(cx, p, &mut out)?,
        PlanOp::Plant(p) => super::plant_plan::compile(cx, p, &mut out)?,
        PlanOp::DrawingSet(o, lang) => {
            if let Some(p) = &o.pen_set {
                push(cx, &mut out, ModelStep::PenSet(Box::new(p.clone())))?;
            }
            let lv = ddc_io::sheets::tag_levels(&cx.ed.model).map_err(|e| e.0)?;
            let prefix = crate::sheet_view::mark_prefix(*lang);
            push(cx, &mut out, ModelStep::DrawingTags(lv, prefix, o.axes))?;
            let mut p = crate::sheet_view::plan_drawing_set_in(cx.ed, o, *lang)?;
            // the asked language stays with the sheets of this set; the project keeps its own
            if *lang != crate::doc_lang::doc_lang(&cx.ed.model) {
                for s in &mut p.plan.sheets {
                    s.def.fields.insert(ddc_io::words::SHEET_LANG.into(), lang.code().into());
                }
            }
            push(cx, &mut out, ModelStep::DrawingSet(Box::new(p.plan)))?;
        }
        PlanOp::Modify { target, act } => {
            super::modify_plan::compile(cx, target, act, &mut out)?
        }
        PlanOp::Tool(a) => super::modify_plan::compile_tool(cx, a, &mut out)?,
    }
    if out.is_empty() {
        return Err(PlanError(CmdError::wire(ErrorCode::NoEffect, "nothing to change")));
    }
    Ok(out)
}

/// Loads the family on the scratch copy, then places one instance of the asked type there.
fn compile_place_family(
    cx: &mut CompileCx<'_>,
    p: &FamilyPlace,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    // loading a taken name would replace that family: an earlier item or the model may hold it
    if cx.ed.model.family_id(&p.name)?.is_some() {
        let why = format!("family {} is already loaded: use another family name", super::fmt::text(&p.name));
        return Err(PlanError(CmdError::wire(ErrorCode::Conflict, why)));
    }
    push(cx, out, ModelStep::Family { def: p.def.clone(), overwrite: false })?;
    let m = &cx.ed.model;
    let fam = m
        .family_id(&p.name)?
        .ok_or_else(|| PlanError(format!("family {} did not load", super::fmt::text(&p.name))))?;
    let types = m.comp_types(fam)?;
    let asked = m.asked_type(fam)?;
    let ctype = match &p.ty {
        None => asked.as_ref(),
        Some(t) => types.iter().find(|x| ddc_ai::names::same(&x.1, t)),
    }
    .map(|t| t.0)
    .ok_or_else(|| {
        let have: Vec<&str> = types.iter().map(|t| t.1.as_str()).collect();
        let name = super::fmt::text(&p.name);
        let have = ddc_ai::contract::words(&have);
        PlanError(match &p.ty {
            _ if have.is_empty() => format!("family {name} has no types: add a line such as type \"Standard\" to def"),
            Some(t) => format!("family {name} has no type {}; give type one of: {have}", super::fmt::text(t)),
            None => format!("family {name}: give type one of: {have}"),
        })
    })?;
    let mut spec = CompSpec::at(p.level, ctype, p.at.0, p.at.1);
    spec.at = p.at;
    spec.rotation = p.rotation;
    (spec.host, spec.at, spec.rotation) = auto_host(cx, p.level, ctype, p.at, p.rotation, None);
    if let CompHost::Roof { id, .. } = spec.host {
        spec.rotation += cx.ed.model.roof_seat(id, spec.at.0, spec.at.1).map_or(0.0, |s| s.along());
    }
    let ids = push(cx, out, ModelStep::Comps { specs: vec![spec], expect: vec![] })?;
    let id = *ids.first().ok_or_else(|| PlanError("the instance was not placed".into()))?;
    cx.slots.insert(p.slot, id);
    cx.declared.insert(("comp".to_string(), id));
    Ok(())
}

/// Host, place and turn of a piece named without a host. On the plan's level the component
/// tool's own rule decides (`spec_for`): a ceiling family hangs from the ceiling above it, a face
/// family takes a wall face within reach (its back to the wall), else the slab or ceiling there;
/// elsewhere a floor family takes the slab. A wall family without its wall is refused with advice.
fn auto_host(
    cx: &CompileCx<'_>,
    level: i64,
    ctype: i64,
    at: (f64, f64, f64),
    rotation: f64,
    plumb: Option<bool>,
) -> (CompHost, (f64, f64, f64), f64) {
    let m = &cx.ed.model;
    let fam = rows::sql_rows(m, &format!("SELECT family FROM comp_type WHERE id={ctype}"), |r| r.get::<_, i64>(0));
    let Some(f) = fam.first().and_then(|f| m.family(*f).ok()) else { return (CompHost::None, at, rotation) };
    use ddc_geom::component::Hosting;
    if level == cx.ed.level && !matches!(f.hosting, Hosting::None | Hosting::Wall) {
        let q = ddc_geom::v2(at.0, at.1);
        let hint = crate::tools::component::HostHint::Auto;
        if let Ok(s) = crate::tools::component::spec_for(cx.ed, level, rotation, q, &f.name, hint) {
            return match s.host {
                CompHost::Wall(_) => (s.host, (s.at.0, s.at.1, at.2), s.rotation),
                CompHost::Roof { id, .. } => match on_roof(m, id, ctype, at, plumb) {
                    Some((h, at)) => (h, at, rotation),
                    None => (CompHost::None, at, rotation),
                },
                h => (h, at, rotation),
            };
        }
    }
    (floor_host(cx, level, ctype, at), at, rotation)
}

/// Farther than this (m) off the roof under it, a piece given a height was not meant for the roof.
const OFF_ROOF: f64 = 0.3;

/// The roof as host of a piece at `at`, whose z is above the level: 0 is the surface itself.
fn on_roof(m: &ddc_model::Model, id: i64, ctype: i64, at: (f64, f64, f64), plumb: Option<bool>) -> Option<(CompHost, (f64, f64, f64))> {
    let host = CompHost::Roof { id, plumb };
    if at.2.abs() < 1e-9 {
        return Some((host, at));
    }
    let base: f64 = m.sql().query_row("SELECT l.elevation FROM roof r JOIN level l ON l.id=r.level WHERE r.id=?1", [id], |r| r.get(0)).ok()?;
    let stands = m.stands_plumb(ctype, plumb).ok()?;
    let foot = m.roof_seat(id, at.0, at.1)?.foot(at.0, at.1, (at.0, at.1, base + at.2), stands);
    (foot.2.abs() <= OFF_ROOF).then_some((host, foot))
}

/// A floor-family piece named without a host stands on the slab under it, not at the level's elevation.
fn floor_host(cx: &CompileCx<'_>, level: i64, ctype: i64, at: (f64, f64, f64)) -> CompHost {
    let m = &cx.ed.model;
    let fam = rows::sql_rows(m, &format!("SELECT family FROM comp_type WHERE id={ctype}"), |r| r.get::<_, i64>(0));
    let floor = fam.first().and_then(|f| m.family(*f).ok()).is_some_and(|f| f.hosting == ddc_geom::component::Hosting::Floor);
    if !floor {
        return CompHost::None;
    }
    let p = ddc_geom::v2(at.0, at.1);
    for id in rows::sql_rows(m, &format!("SELECT id FROM slab WHERE level={level} ORDER BY id"), |r| r.get::<_, i64>(0)) {
        let Ok(rings) = m.slab_rings(id) else { continue };
        let rs: Vec<Vec<ddc_geom::V2>> =
            rings.iter().map(|r| r.iter().map(|q| ddc_geom::v2(q.0, q.1)).collect()).collect();
        if crate::mass_tools::inside_rings(&rs, p) {
            return CompHost::Floor(id);
        }
    }
    CompHost::None
}

/// Keys of a target on the current scratch state; a named element that is gone is a conflict.
pub fn resolve(cx: &CompileCx<'_>, t: &Targets) -> Result<Vec<Key>, PlanError> {
    let keys = match t {
        Targets::Filter(s) => filter_keys(&*cx.ed, s)?,
        Targets::Set(n) => {
            let set = cx
                .sets
                .get(*n)
                .ok_or_else(|| PlanError(format!("no set s{n}: a set is the id an earlier query_elements, find_missing or quantities answer gave; ask again for a new one")))?;
            if let Some(k) = set.replaced {
                return Err(PlanError(format!(
                    "element was changed or replaced: {}",
                    k.text()
                )));
            }
            let all = rows::listed(&*cx.ed);
            let have: HashMap<(&'static str, i64), &'static str> = all
                .iter()
                .map(|r| ((rows::key_of(r).table(), r.id()), r.cat))
                .collect();
            for k in set.keys.iter() {
                match have.get(&(k.table(), k.id)) {
                    None => return Err(PlanError(format!("element is gone: {}", k.text()))),
                    Some(cat) if *cat != k.cat => {
                        return Err(PlanError(format!(
                            "element was changed or replaced: {}",
                            k.text()
                        )))
                    }
                    Some(_) => {}
                }
            }
            super::readset::note(|r| r.keys(cx.ed.model.sql(), &set.keys));
            set.keys.to_vec()
        }
        Targets::Refs(refs) => {
            let mut out = Vec::with_capacity(refs.len());
            for r in refs {
                out.push(resolve_ref(cx, r)?);
            }
            super::readset::note(|r| r.keys(cx.ed.model.sql(), &out));
            out
        }
        Targets::Selection => return Err("selection was not frozen".into()),
    };
    if keys.is_empty() {
        let none = "no element matches the target";
        return Err(PlanError(CmdError::wire(ErrorCode::NotFound, none)));
    }
    Ok(keys)
}

/// `resolve` for a change: what a filter only did not exclude is left out and named.
pub(super) fn resolve_change(cx: &mut CompileCx<'_>, t: &Targets) -> Result<Vec<Key>, PlanError> {
    let mut keys = resolve(cx, t)?;
    let unasked: HashSet<Key> = unasked_of(&*cx.ed, cx.sets, t).into_iter().collect();
    let mut left = vec![];
    keys.retain(|k| {
        let keep = !unasked.contains(k);
        if !keep {
            left.push(*k);
        }
        keep
    });
    if let (true, Some(k)) = (keys.is_empty(), left.first()) {
        return Err(PlanError(CmdError::wire(
            ErrorCode::NoEffect,
            format!("the filter only excludes: name {} as category or give its id to change it", k.cat),
        )));
    }
    cx.skips.extend(left.into_iter().map(|k| Skip {
        cat: k.cat.to_string(),
        id: k.id,
        why: "the filter only excludes: name this category or give the id".to_string(),
    }));
    Ok(keys)
}

/// [`unasked_keys`] of a filter, or those remembered by a set.
pub fn unasked_of(ed: &Editor, sets: &Sets, t: &Targets) -> Vec<Key> {
    match t {
        Targets::Filter(s) => unasked_keys(ed, s),
        Targets::Set(n) => sets.get(*n).map(|s| s.unasked.to_vec()).unwrap_or_default(),
        _ => vec![],
    }
}

/// Keys of kinds outside the building that a filter passes without asking for them.
pub fn unasked_keys(ed: &Editor, text: &str) -> Vec<Key> {
    let Ok(q) = query::parse(text) else { return vec![] };
    let env = query::Env::tool(ed);
    let f = query::Filter::new(&q.expr, &env);
    rows::listed_to_test(ed, text, &q.expr)
        .iter()
        .filter(|r| rows::NOT_BUILDING.contains(&r.cat) && f.test(r) && !f.asks_for(r))
        .map(rows::key_of)
        .collect()
}

/// How many valid keys a refused filter names.
const KEYS_SHOWN: usize = 60;

/// Every key a filter or a `fields` list can name on this model.
pub fn filter_key_names(ed: &Editor) -> Vec<String> {
    let listed = rows::listed_light(ed);
    let mut known = query::known_keys(&listed);
    for k in rows::listed_stored_keys(&ed.model, &listed) {
        if !known.contains(&k) {
            known.push(k);
        }
    }
    if listed.iter().any(|r| matches!(r.cat, "wall" | "door" | "window" | "opening")) {
        for k in [rows::IS_EXTERNAL, rows::INTERIOR, rows::FACADE, rows::ORIENTATION] {
            if !known.iter().any(|x| x == k) {
                known.push(k.to_string());
            }
        }
    }
    if listed.iter().any(|r| r.cat == "room") {
        for k in [rows::ROOM, rows::WINDOWS, rows::DOORS] {
            if !known.iter().any(|x| x == k) {
                known.push(k.to_string());
            }
        }
    }
    known
}

/// A filter comparing a key that no element of the model carries would match nothing without a
/// word: it is refused, naming the keys a filter can read here.
pub fn check_filter_keys(ed: &Editor, e: &query::Expr) -> Result<(), String> {
    let mut asked = vec![];
    query::compared_keys(e, &mut asked);
    if asked.is_empty() {
        return Ok(());
    }
    let known = filter_key_names(ed);
    let bad: Vec<String> = asked.into_iter().filter(|k| !known.contains(k)).collect();
    if bad.is_empty() {
        return Ok(());
    }
    let more = known.len().saturating_sub(KEYS_SHOWN);
    let shown = known[..known.len().min(KEYS_SHOWN)].join(", ");
    let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
    Err(format!(
        "unknown filter key {}: no element of this model has it, so the filter would match nothing. Valid keys: {shown}{tail}",
        bad.iter().map(|k| super::fmt::text(k)).collect::<Vec<_>>().join(", ")
    ))
}

pub fn filter_keys(ed: &Editor, text: &str) -> Result<Vec<Key>, PlanError> {
    let bad = |e: String| {
        PlanError(ddc_ai::registry::CmdError::wire(
            ddc_ai::registry::ErrorCode::InvalidArgs,
            format!("filter {}: {e}", super::fmt::text(text)),
        ))
    };
    query::check_tool_numbers(text).map_err(bad)?;
    let q = query::parse(text).map_err(|e| bad(e.to_string()))?;
    if !q.set.is_empty() {
        return Err(bad("a filter cannot assign values".into()));
    }
    let expr = query::ref_terms(q.expr, text);
    check_filter_keys(ed, &expr).map_err(PlanError)?;
    let env = query::Env::tool(ed);
    let f = query::Filter::new(&expr, &env);
    let keys: Vec<Key> = rows::listed_for(ed, Some(text))
        .iter()
        .filter(|r| f.test(r))
        .map(rows::key_of)
        .collect();
    let found: Vec<(&str, i64)> = keys.iter().map(|k| (k.cat, k.id)).collect();
    if let Some(why) = query::ambiguous_id(text, &found) {
        return Err(bad(why));
    }
    super::readset::note(|r| r.filter(ed.model.sql(), &expr, &keys));
    Ok(keys)
}

pub(super) fn resolve_ref(cx: &CompileCx<'_>, r: &ElRef) -> Result<Key, PlanError> {
    let cat = ref_cat(&r.cat)
        .ok_or_else(|| PlanError(format!("unknown category: {}", super::fmt::text(&r.cat))))?;
    let id = id_of(cx.slots, r)?;
    let table = table_of(cat);
    let exists: bool = cx
        .ed
        .model
        .sql()
        .query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"),
            [id],
            |x| x.get(0),
        )
        .unwrap_or(false);
    if !exists {
        return Err(PlanError(format!("element is gone: {}", r.text())));
    }
    // the table holds doors and windows alike: `door:55` must not reach a window
    if table == "opening" && cat != "opening" {
        let actual = if cx.ed.model.opening_kind(id)? == "window" {
            "window"
        } else {
            "door"
        };
        if actual != cat {
            return Err(PlanError(format!(
                "element was changed or replaced: {} is a {actual}",
                r.text()
            )));
        }
    }
    Ok(Key { cat, id })
}

fn id_of(slots: &HashMap<u32, i64>, r: &ElRef) -> Result<i64, PlanError> {
    match r.id {
        IdOrNew::Id(i) => Ok(i),
        IdOrNew::New(n) => slots
            .get(&n)
            .copied()
            .ok_or_else(|| PlanError(CmdError::wire(ErrorCode::NotFound, no_new(&r.text(), slots)))),
    }
}

/// A `cat:nK` no call of this session made, with the numbers that exist.
pub(super) fn no_new(asked: &str, slots: &HashMap<u32, i64>) -> String {
    let have = match (slots.keys().min(), slots.keys().max()) {
        (Some(a), Some(b)) => format!("new ones here are n{a}..n{b}"),
        _ => "nothing was added here yet".to_string(),
    };
    format!("no new element {asked}: {have}; a saved element is cat:ID (query_elements)")
}

fn param_cat(table: &str, cat: &str) -> String {
    match table {
        "opening" => cat.to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn find_param<'p>(defs: &'p [ParamDef], key: &str) -> Option<&'p ParamDef> {
    let k = ddc_ai::names::key(key);
    defs.iter().find(|d| ddc_ai::names::key(&d.spec.name) == k)
}

/// A DIN 277 category as the hand's `set` op takes it: the key checked and written in its one
/// spelling, the parameter defined with the first value in the same step (the edit returned).
fn din277_assign(set: &mut [query::Assign], defs: &mut Vec<ParamDef>) -> Result<Option<Edit>, PlanError> {
    use ddc_model::din277;
    let mut any = false;
    for a in set.iter_mut().filter(|a| din277::is_field(&a.key)) {
        let query::Val::Lit(t) = &a.val else {
            return Err(PlanError(format!("`{}` takes a category key such as NUF1", din277::PARAM)));
        };
        let k = din277::canonical(t).map_err(PlanError)?;
        a.key = din277::PARAM.to_string();
        a.val = query::Val::Lit(k.unwrap_or_default().to_string());
        any = true;
    }
    if !any || find_param(defs, din277::PARAM).is_some() {
        return Ok(None);
    }
    defs.push(ParamDef { id: 0, spec: din277::param_spec() });
    Ok(Some(Edit::NewParam(din277::param_spec())))
}

/// Type table and column of an element table, for type parameters and `replace_type`.
fn type_of_table(table: &str) -> Option<(&'static str, &'static str)> {
    Some(match table {
        "wall" => ("wall_type", "wtype"),
        "slab" | "roof" | "ceiling" => ("slab_type", "stype"),
        "col" | "beam" => ("member_type", "mtype"),
        "comp" => ("comp_type", "ctype"),
        _ => return None,
    })
}

/// `cat:nK` in a text value becomes `cat:ID` where `row` knows the row slot K made as a `cat`.
pub(super) fn with_slot_ids(text: &str, row: &dyn Fn(&str, u32) -> Option<i64>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(":n") {
        let (head, tail) = rest.split_at(i);
        let digits: String = tail[2..].chars().take_while(char::is_ascii_digit).collect();
        let cat = head.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or_default();
        let named = cat.chars().next_back().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        out.push_str(head);
        match digits.parse::<u32>().ok().filter(|_| named).and_then(|n| row(cat, n)) {
            Some(id) => {
                out.push_str(&format!(":{id}"));
                rest = &tail[2 + digits.len()..];
            }
            None => {
                out.push_str(":n");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn compile_assign(
    cx: &mut CompileCx<'_>,
    target: &Targets,
    set: &[query::Assign],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let keys = resolve_change(cx, target)?;
    let mut defs = cx.ed.model.params()?;
    let mut set = set.to_vec();
    // a roof's walls or join may name elements of this plan: wall:n4 is the row slot 4 became
    for a in set.iter_mut().filter(|a| matches!(a.key.as_str(), "walls" | "join")) {
        if let query::Val::Lit(text) = &mut a.val {
            *text = with_slot_ids(text, &|_, n| cx.slots.get(&n).copied());
        }
    }
    let mut edits: Vec<Edit> = din277_assign(&mut set, &mut defs)?.into_iter().collect();
    let (ps, fields): (Vec<&query::Assign>, Vec<&query::Assign>) = set
        .iter()
        .partition(|a| find_param(&defs, &a.key).is_some());
    for a in ps {
        let Some(d) = find_param(&defs, &a.key) else {
            continue;
        };
        let val = a.val.in_units(cx.ed.tool.units);
        let (value, relative) = match &val {
            query::Val::Rel(op, by) if rel_value::numeric(d.spec.ptype) => {
                (None, Some((*op, by.as_str())))
            }
            query::Val::Rel(..) | query::Val::Metres(_) => {
                return Err(PlanError(format!(
                    "parameter {} takes a value, not a formula",
                    super::fmt::text(&d.spec.name)
                )));
            }
            query::Val::Lit(text) => {
                let v = if text.trim().is_empty() {
                    None
                } else if !d.spec.ptype.numeric() {
                    Some(ddc_model::parse_value(d.spec.ptype, text)?)
                } else {
                    // machine text: a lone comma is ambiguous here, not a legacy decimal
                    query::check_tool_numbers(text).map_err(PlanError)?;
                    // a length may name its unit; a bare one stays metres, whatever the project units
                    let text = match d.spec.ptype {
                        ddc_model::ParamType::Length => {
                            query::tool_metres("parameter", text, cx.ed.tool.units).unwrap_or_else(|| text.clone())
                        }
                        _ => text.clone(),
                    };
                    Some(ddc_model::parse_value(d.spec.ptype, &text)?)
                };
                (v, None)
            }
        };
        // a relative value reads the value the element has now: one that cannot follow is skipped
        type Pv = Result<Option<ddc_model::PVal>, String>;
        let value_at = |cx: &CompileCx<'_>, kind: &str, id: i64| -> Pv {
            let Some((op, by)) = relative else {
                return Ok(value.clone());
            };
            let cur = cx.ed.model.param_value_of(d, kind, id).map_err(|e| e.to_string())?;
            rel_value::param_value(d.spec.ptype, cur, op, by, cx.ed.tool.units).map(Some)
        };
        let mut types_seen: HashSet<(&'static str, i64)> = HashSet::new();
        for k in &keys {
            let table = k.table();
            let cat = param_cat(table, k.cat);
            let cat = if table == "opening" && cat == "opening" {
                cx.ed.model.opening_kind(k.id)?
            } else {
                cat
            };
            if !d.spec.categories.iter().any(|c| *c == cat) {
                return Err(PlanError(format!(
                    "parameter {} is not bound to {cat}",
                    super::fmt::text(&d.spec.name)
                )));
            }
            if d.spec.per_type {
                let (tt, col) =
                    type_of_table(table).ok_or_else(|| PlanError(format!("{cat} has no types")))?;
                let t: i64 = cx
                    .ed
                    .model
                    .sql()
                    .query_row(
                        &format!("SELECT {col} FROM {table} WHERE id=?1"),
                        [k.id],
                        |r| r.get(0),
                    )
                    .map_err(|e| PlanError(e.to_string()))?;
                let v = match value_at(cx, tt, t) {
                    Ok(v) => v,
                    Err(why) => {
                        cx.skips.push(Skip { cat: cat.to_string(), id: k.id, why });
                        continue;
                    }
                };
                // the type row is what changes: the card shows it under this item
                cx.declared.insert((tt.to_string(), t));
                if types_seen.insert((tt, t)) {
                    edits.push(Edit::ParamValue {
                        param: d.spec.name.clone(),
                        kind: tt.to_string(),
                        id: t,
                        value: v,
                    });
                }
            } else {
                let v = match value_at(cx, table, k.id) {
                    Ok(v) => v,
                    Err(why) => {
                        cx.skips.push(Skip { cat: cat.to_string(), id: k.id, why });
                        continue;
                    }
                };
                edits.push(Edit::ParamValue {
                    param: d.spec.name.clone(),
                    kind: table.to_string(),
                    id: k.id,
                    value: v,
                });
            }
            cx.declared.insert(k.el());
        }
    }
    let (mats, fields): (Vec<&query::Assign>, Vec<&query::Assign>) =
        fields.into_iter().partition(|a| a.key == "material");
    for a in mats {
        compile_material(cx, &keys, a, out)?;
    }
    // a family parameter named like an own field (Tag, Mark) is the family's on a component
    let mut routed = Routed::new();
    let fields = route_fam_params(cx, &keys, fields, &mut routed, out)?;
    let (fields, routed) = route_fields(cx, &keys, fields, routed, out)?;
    if !fields.is_empty() {
        let mut sels = Vec::with_capacity(keys.len());
        for k in &keys {
            if !matches!(k.table(), "wall" | "opening" | "slab" | "room" | "curtain_wall") {
                let Some(a) = fields.iter().find(|a| !routed.contains(&(k.el(), a.key.clone()))) else { continue };
                return Err(PlanError(not_settable(&cx.ed.model, k, &a.key)));
            }
            let Some(s) = rows::sel_of(*k) else { continue };
            sels.push(s);
            cx.declared.insert(k.el());
        }
        let owned: Vec<query::Assign> = fields.into_iter().cloned().collect();
        let field_edits =
            query::assign_edits_in(&cx.ed.model, cx.ed.tool.units, query::NumIn::Tool, &sels, &owned)
                .map_err(|e| PlanError(refused_field(&cx.ed.model, cx.ed.tool.units, &keys, &owned, &e)))?;
        // an opening size passes the checks of the panel: an element that fails is skipped with
        // its reason; when every one fails, the item stops and names the first
        let (kept, refused) = crate::multi_edit::screen_openings(&cx.ed, field_edits);
        let what = |why: &crate::opening_tool::PlaceError| match why {
            // a lower or shorter wall that its openings would no longer fit
            crate::opening_tool::PlaceError::Hosts { .. } => "wall",
            _ => "opening",
        };
        if kept.is_empty() && !refused.is_empty() {
            let m = &cx.ed.model;
            let each: Vec<String> = refused
                .iter()
                .take(SIZE_NAMED)
                .map(|(id, why)| {
                    let el = if what(why) == "wall" { format!("wall {id}") } else { opening_ref(m, *id) };
                    format!("{el} cannot take this size: {}", place_why(m, why, cx.ed.tool.units))
                })
                .collect();
            let more = refused.len().saturating_sub(SIZE_NAMED);
            let more = if more > 0 { format!("; {more} more") } else { String::new() };
            return Err(PlanError(CmdError::wire(ErrorCode::InvalidArgs, format!("{}{more}", each.join("; ")))));
        }
        for (id, why) in &refused {
            let text = why.text(crate::ui_is_ru(), cx.ed.tool.units);
            cx.skips.push(Skip { cat: what(why).to_string(), id: *id, why: text });
        }
        edits.extend(kept);
    }
    // a locked value is never changed by AI apply: the item stops and names it
    let (_, locked) = cx.ed.model.split_locked(&edits)?;
    if let Some((kind, id, name)) = locked.first() {
        let more = match locked.len() {
            1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        return Err(PlanError(format!(
            "parameter {} of {kind} {id}{more} is locked: unlock it or leave it out",
            super::fmt::text(name)
        )));
    }
    if !edits.is_empty() {
        push(cx, out, ModelStep::Edits(edits))?;
    }
    Ok(())
}

/// Fields the typed edits below take for a table; every other one goes through the element API.
fn typed_field(table: &str, key: &str) -> bool {
    match table {
        "wall" => matches!(key, "type" | "height" | "offset" | "lean" | "top_scale"),
        "opening" => matches!(key, "type" | "width" | "height" | "sill" | "along"),
        "slab" => matches!(key, "type" | "offset"),
        "room" => matches!(key, "name" | "mark" | "height"),
        _ => false,
    }
}

fn not_settable(m: &ddc_model::Model, k: &Key, key: &str) -> String {
    let field = super::fmt::text(key);
    if let Some(why) = crate::elem::fields::derived(k.table(), key) {
        return format!("field {field} cannot be set on {}: {why}", k.cat);
    }
    if let Some(why) = crate::elem::api::route_why(k.table(), key) {
        return format!("field {field} cannot be set on {}: {why}", k.cat);
    }
    let rows = crate::elem::api::describe(m, k.table(), k.id).unwrap_or_default();
    let have: Vec<String> = rows.iter().filter(|r| r.editable).map(|r| super::fmt::text(&r.name)).collect();
    format!("field {field} cannot be set on {}: use one of {}", k.cat, have.join(", "))
}

/// Why an assignment was refused: a name none of the elements has is missing, with how to make
/// it; "cannot be changed" is said only of a field that is there.
fn refused_field(m: &ddc_model::Model, u: Units, keys: &[Key], set: &[query::Assign], e: &query::QErr) -> String {
    let named = |a: &&query::Assign| {
        e.args.iter().any(|x| matches!(&x.1, query::QArg::Text(t) if *t == a.key))
    };
    match set.iter().find(named) {
        Some(a) if e.key == "query.err.cannot_change" && super::rows::ROW_ONLY.contains(&a.key.as_str()) => {
            format!("{e}: {} is computed by the program from the model, filters only read it", super::fmt::text(&a.key))
        }
        Some(a) if e.key == "query.err.cannot_change" && !keys.iter().any(|k| has_field(m, k, &a.key)) => {
            missing_field(m, u, keys, a)
        }
        _ => format!("{e}{}", who_can(e)),
    }
}

fn has_field(m: &ddc_model::Model, k: &Key, key: &str) -> bool {
    let table = k.table();
    let name = ddc_ai::names::key(key);
    query::FIELDS.contains(&key)
        || super::rows::ROW_ONLY.contains(&key)
        || matches!(key, "along" | "lean" | "top_scale" | "material")
        || crate::elem::fields::derived(table, key).is_some()
        || crate::elem::api::route_why(table, key).is_some()
        || crate::elem::api::describe(m, table, k.id)
            .unwrap_or_default()
            .iter()
            .any(|r| ddc_ai::names::key(&r.name) == name)
}

/// The parameter kind a value reads as, and the same in words.
pub(super) fn param_kind(value: &str, u: Units) -> (&'static str, &'static str) {
    let v = value.trim();
    // either decimal mark: only the kind is asked here, not the value
    let unit = match ddc_model::parse_invariant(v) {
        Some(_) => Some(String::new()),
        None => ddc_ui::numparse::quantity(v).map(|q| q.1),
    };
    let unit = unit.as_deref();
    if v.parse::<i64>().is_ok() {
        ("int", "a whole number")
    } else if unit == Some("") {
        ("number", "a number without a unit")
    } else if matches!(v, "yes" | "no" | "true" | "false") {
        ("yesno", "yes or no")
    } else if unit.is_some_and(|x| ddc_ui::numparse::metres_per(x).is_some()) || query::tool_metres("height", v, u).is_some() {
        ("length", "a length, written with its unit or in project units")
    } else {
        ("text", "text")
    }
}

fn missing_field(m: &ddc_model::Model, u: Units, keys: &[Key], a: &query::Assign) -> String {
    let mut cats: Vec<String> = vec![];
    for k in keys {
        let mut cat = param_cat(k.table(), k.cat);
        if cat == "opening" {
            cat = m.opening_kind(k.id).unwrap_or(cat);
        }
        if !cats.contains(&cat) {
            cats.push(cat);
        }
    }
    let (ptype, takes) = match &a.val {
        query::Val::Metres(_) => param_kind("1 m", u),
        query::Val::Rel(..) => param_kind("1.5", u),
        query::Val::Lit(t) => param_kind(t, u),
    };
    let name = super::fmt::text(&a.key);
    let example = serde_json::json!({"title": format!("Add {name}"), "name": name, "ptype": ptype, "cats": cats});
    let have: Vec<String> = keys
        .first()
        .and_then(|k| crate::elem::api::describe(m, k.table(), k.id).ok())
        .unwrap_or_default()
        .iter()
        .filter(|r| r.editable)
        .take(12)
        .map(|r| super::fmt::text(&r.name))
        .collect();
    format!(
        "{} has no field or parameter {name} (expected: {takes}). Nothing was changed. Make it first: \
         add_param {example}, then set it again. Fields you can set here: {}",
        cats.join(", "),
        have.join(", ")
    )
}

/// What does the thing a refused field asked for.
fn who_can(e: &query::QErr) -> &'static str {
    let why = |k: &str| e.args.iter().any(|a| matches!(&a.1, query::QArg::Key(x) if *x == k));
    if why("query.why.wall_thickness") {
        " (edit_wall_type resizes the type's layers; list_types cat wall_type)"
    } else if why("query.why.slab_thickness") {
        " (edit_type changes the floor type)"
    } else if e.key == "query.err.cannot_change" {
        " (a field the model lacks, such as fire_rating, is made with add_param, then set)"
    } else {
        ""
    }
}

type Routed = HashSet<(ElKey, String)>;

/// Sets the fields the element API holds, one step per element and field; the rest is returned.
fn route_fields<'a>(
    cx: &mut CompileCx<'_>,
    keys: &[Key],
    fields: Vec<&'a query::Assign>,
    mut routed: Routed,
    out: &mut Vec<ModelStep>,
) -> Result<(Vec<&'a query::Assign>, Routed), PlanError> {
    let mut left = vec![];
    for a in fields {
        let mut rest = false;
        for k in keys {
            if routed.contains(&(k.el(), a.key.clone())) {
                continue;
            }
            let table = k.table();
            let row = match typed_field(table, &a.key) {
                true => None,
                false => crate::elem::api::own_name(&cx.ed.model, table, k.id, &a.key),
            };
            let Some(row) = row else {
                rest = true;
                continue;
            };
            let val = a.val.in_units(cx.ed.tool.units);
            let query::Val::Lit(text) = &val else {
                return Err(PlanError(format!(
                    "field {} takes the new value itself; it is now {}",
                    super::fmt::text(&row.name),
                    super::fmt::text(row.value.as_deref().unwrap_or("empty"))
                )));
            };
            // the editor API takes metres and would read a lone comma as a decimal
            let value = match a.val {
                query::Val::Metres(x) if row.kind == "length" => x.to_string(),
                _ if row.kind == "length" => {
                    query::check_tool_numbers(text).map_err(PlanError)?;
                    query::tool_metres(&a.key, text, cx.ed.tool.units).unwrap_or_else(|| text.clone())
                }
                _ => text.clone(),
            };
            elem_step(cx, table, k.id, row.name, value, out)?;
            cx.declared.insert(k.el());
            routed.insert((k.el(), a.key.clone()));
        }
        if rest {
            left.push(a);
        }
    }
    Ok((left, routed))
}

/// Family parameters of components, written through the Properties panel's own setter.
fn route_fam_params<'a>(
    cx: &mut CompileCx<'_>,
    keys: &[Key],
    fields: Vec<&'a query::Assign>,
    routed: &mut Routed,
    out: &mut Vec<ModelStep>,
) -> Result<Vec<&'a query::Assign>, PlanError> {
    let mut left = vec![];
    let mut steps = vec![];
    // by component and family: the values set, and how the call wrote them
    let mut changed: std::collections::BTreeMap<(i64, i64), (Vec<(String, String)>, Vec<String>)> = Default::default();
    for a in fields {
        let mut rest = false;
        for k in keys {
            if routed.contains(&(k.el(), a.key.clone())) {
                continue;
            }
            let fam = (k.table() == "comp")
                .then(|| crate::fam_params_ui::family_of(&cx.ed.model, k.id))
                .flatten()
                .and_then(|fid| Some((fid, cx.ed.model.family(fid).ok()?)));
            let Some((fid, f)) = fam else {
                rest = true;
                continue;
            };
            let key = a.key.trim().to_lowercase();
            if let Some(path) = key.strip_prefix(ddc_geom::component::joint::KEY) {
                // the names as the family writes them, nested parts included
                let values = f.types.first().map_or(&[][..], |t| &t.values);
                let top = f
                    .resolve(values, &[])
                    .ok()
                    .and_then(|r| f.motion(&r).ok())
                    .and_then(|m| m.joints.iter().find(|j| j.name.to_lowercase() == path).map(|j| j.name.clone()));
                let text = &match &a.val {
                    query::Val::Lit(t) => t.clone(),
                    query::Val::Metres(x) => format!("{x}m"),
                    _ => return Err(PlanError(format!("{key} takes the position itself, such as 45deg or 200mm"))),
                };
                let name = format!("{}{}", ddc_geom::component::joint::KEY, top.as_deref().unwrap_or(path));
                let of = changed.entry((k.id, fid)).or_default();
                of.0.push((name.clone(), text.clone()));
                of.1.push(format!("{name}={}", super::fmt::text(text)));
                let step = super::modify_plan::ToolStep::FamParam { inst: k.id, fid, name, text: text.clone() };
                steps.push(ModelStep::Tool { step, expect: vec![] });
                cx.declared.insert(k.el());
                routed.insert((k.el(), a.key.clone()));
                continue;
            }
            // the key arrives canonical (Tag reads as mark): match the name, then its canonical form
            let p = f.params.iter().find(|p| p.name.to_lowercase() == key || f.label(&p.name).to_lowercase() == key);
            let Some(p) = p.or_else(|| f.params.iter().find(|p| query::canon(&p.name) == key)) else {
                rest = true;
                continue;
            };
            let val = a.val.in_units(cx.ed.tool.units);
            let query::Val::Lit(text) = &val else {
                return Err(PlanError(format!(
                    "parameter {} takes the new value itself, not a relative one",
                    super::fmt::text(&p.name)
                )));
            };
            let given = format!("{}={}", p.name, super::fmt::text(text));
            let text = match (p.kind.is_text(), a.val.clone()) {
                (true, _) => text.clone(),
                (false, query::Val::Metres(x)) => format!("{x}m"),
                (false, _) => {
                    query::check_tool_numbers(text).map_err(PlanError)?;
                    match p.kind == ddc_geom::component::Kind::Length {
                        true => query::tool_metres("width", text, cx.ed.tool.units)
                            .map_or_else(|| text.clone(), |m| format!("{m}m")),
                        false => text.clone(),
                    }
                }
            };
            let of = changed.entry((k.id, fid)).or_default();
            of.0.push((p.name.clone(), text.clone()));
            of.1.push(given);
            let step = super::modify_plan::ToolStep::FamParam { inst: k.id, fid, name: p.name.clone(), text };
            steps.push(ModelStep::Tool { step, expect: vec![] });
            cx.declared.insert(k.el());
            routed.insert((k.el(), a.key.clone()));
        }
        if rest {
            left.push(a);
        }
    }
    // before the steps: a pushed step has already changed the copy the rules are read on
    for ((inst, fid), (values, given)) in changed {
        let broken = crate::fam_params_ui::rules_broken_by(&cx.ed.model, inst, fid, &values);
        if !broken.is_empty() {
            let msg = format!("{}: {}", given.join(", "), broken.join("; "));
            return Err(PlanError(CmdError::wire(ErrorCode::InvalidArgs, msg)));
        }
    }
    for s in steps {
        push(cx, out, s)?;
    }
    Ok(left)
}

fn elem_step(
    cx: &mut CompileCx<'_>,
    table: &'static str,
    id: i64,
    name: String,
    value: String,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let step = super::modify_plan::ToolStep::ElemSet { table, id, name, value, scope: ddc_model::TypeScope::Auto };
    push(cx, out, ModelStep::Tool { step, expect: vec![] })?;
    Ok(())
}

/// `material=` on any element whose material lives in its type (walls, floors, roofs,
/// ceilings, columns, beams, braces): each type used by the targets is replaced by one that
/// differs only in the material of its main layer (the thickest; a member type has one). An
/// existing type of that exact make is reused, otherwise one is created; the targets move to it
/// and other users of the old type stay as they are.
fn compile_material(
    cx: &mut CompileCx<'_>,
    keys: &[Key],
    a: &query::Assign,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    use ddc_model::{TypeKind, TypeRef};
    let query::Val::Lit(text) = &a.val else {
        return Err(PlanError("material takes a material name, not a formula".to_string()));
    };
    if text.trim().is_empty() {
        return Err(PlanError("material needs a name: see list_materials".to_string()));
    }
    let mat = super::materials::canon(&super::materials::names(&cx.ed.model), text.trim());
    let mut groups: Vec<(TypeRef, Vec<(&'static str, i64)>)> = vec![];
    for k in keys {
        let table = k.table();
        if let Some(row) = crate::elem::api::own_name(&cx.ed.model, table, k.id, "material") {
            elem_step(cx, table, k.id, row.name, mat.clone(), out)?;
            cx.declared.insert(k.el());
            continue;
        }
        let Some(t) = cx.ed.model.type_ref(table, k.id)? else {
            return Err(PlanError(format!(
                "{} has no type to take a material from: use a parameter or its own fields",
                k.cat
            )));
        };
        if !matches!(t.kind, TypeKind::Wall | TypeKind::Slab | TypeKind::Member) {
            return Err(PlanError(format!(
                "the material of {} is not set by its {} type: use a parameter or replace_type",
                k.cat,
                t.kind.name()
            )));
        }
        match groups.iter_mut().find(|g| g.0 == t) {
            Some(g) => g.1.push((table, k.id)),
            None => groups.push((t, vec![(table, k.id)])),
        }
        cx.declared.insert(k.el());
    }
    for (t, users) in groups {
        let Some(to) = material_type(cx, t.kind.table(), t.id, &mat, out)? else {
            continue;
        };
        let mut tables: Vec<&'static str> = users.iter().map(|u| u.0).collect();
        tables.dedup();
        tables.sort_unstable();
        tables.dedup();
        for table in tables {
            let ids = users.iter().filter(|u| u.0 == table).map(|u| u.1).collect();
            push(cx, out, ModelStep::Retype { table, ids, ty: TypeRef::new(t.kind, to) })?;
        }
    }
    Ok(())
}

/// The type like `ty` of table `tt` with `mat` as its main material: None when it has it already.
fn material_type(
    cx: &mut CompileCx<'_>,
    tt: &'static str,
    ty: i64,
    mat: &str,
    out: &mut Vec<ModelStep>,
) -> Result<Option<i64>, PlanError> {
    let sql = |e: rusqlite::Error| PlanError(e.to_string());
    let name: String = cx
        .ed
        .model
        .sql()
        .query_row(&format!("SELECT name FROM {tt} WHERE id=?1"), [ty], |r| r.get(0))
        .map_err(sql)?;
    let layers_of = |m: &ddc_model::Model, id: i64| -> Result<Vec<LayerSpec>, PlanError> {
        let (lt, key) = if tt == "wall_type" { ("wall_type_layer", "wtype") } else { ("slab_type_layer", "stype") };
        let mut st = m
            .sql()
            .prepare(&format!("SELECT material, thickness FROM {lt} WHERE {key}=?1 ORDER BY pos"))
            .map_err(sql)?;
        let rows = st
            .query_map([id], |r| Ok(LayerSpec { material: r.get(0)?, thickness: r.get(1)? }))
            .map_err(sql)?;
        rows.collect::<Result<_, _>>().map_err(sql)
    };
    let member = |m: &ddc_model::Model, id: i64| -> Result<(String, String), PlanError> {
        m.sql()
            .query_row("SELECT shape, material FROM member_type WHERE id=?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(sql)
    };
    let all_ids: Vec<i64> = {
        let mut st = cx.ed.model.sql().prepare(&format!("SELECT id FROM {tt} ORDER BY id")).map_err(sql)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(sql)?;
        rows.collect::<Result<_, _>>().map_err(sql)?
    };
    let free_name = |m: &ddc_model::Model| -> String {
        let taken = |n: &str| {
            m.sql()
                .query_row(&format!("SELECT 1 FROM {tt} WHERE name=?1"), [n], |_| Ok(()))
                .is_ok()
        };
        let base = format!("{name} {mat}");
        (1..)
            .map(|i| if i == 1 { base.clone() } else { format!("{base} {i}") })
            .find(|n| !taken(n))
            .unwrap_or(base)
    };
    if tt == "member_type" {
        let (shape, cur) = member(&cx.ed.model, ty)?;
        if cur == mat {
            return Ok(None);
        }
        if let Some(id) = all_ids.iter().copied().find(|id| {
            member(&cx.ed.model, *id).is_ok_and(|(s, m)| s == shape && m == mat)
        }) {
            return Ok(Some(id));
        }
        let shape = MemberShape::parse(&shape)
            .ok_or_else(|| PlanError(format!("stored section does not parse: {}", super::fmt::text(&shape))))?;
        let elem = NewResolved::MemberType { name: free_name(&cx.ed.model), shape, material: mat.to_string() };
        let id = push(cx, out, ModelStep::Add { elem: Box::new(elem), expect: 0 })?;
        return Ok(id.first().copied().inspect(|i| {
            cx.declared.insert((tt.to_string(), *i));
        }));
    }
    let mut layers = layers_of(&cx.ed.model, ty)?;
    if layers.is_empty() {
        return Err(PlanError(format!("type {} has no layers", super::fmt::text(&name))));
    }
    let mut main = 0;
    for (i, l) in layers.iter().enumerate() {
        if l.thickness > layers[main].thickness {
            main = i;
        }
    }
    if layers[main].material == mat {
        return Ok(None);
    }
    layers[main].material = mat.to_string();
    for id in all_ids {
        if layers_of(&cx.ed.model, id)? == layers {
            return Ok(Some(id));
        }
    }
    let name = free_name(&cx.ed.model);
    let elem = if tt == "wall_type" {
        NewResolved::WallType { name, layers, roles: vec![] }
    } else {
        NewResolved::SlabType { name, layers }
    };
    let id = push(cx, out, ModelStep::Add { elem: Box::new(elem), expect: 0 })?;
    Ok(id.first().copied().inspect(|i| {
        cx.declared.insert((tt.to_string(), *i));
    }))
}

fn compile_replace(
    cx: &mut CompileCx<'_>,
    target: &Targets,
    to: &ElRef,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let keys = resolve_change(cx, target)?;
    let to_id = id_of(cx.slots, to)?;
    let to_table = type_table(&to.cat)?;
    let mut insts = vec![];
    let mut comps = vec![];
    let mut elems = vec![];
    for k in &keys {
        let table = k.table();
        // stairs, railings and curtain walls: the properties panel's own type change
        if let Some(kind) = ddc_model::elem_types::KINDS.iter().copied().find(|x| *x == table) {
            if to_table != "elem_type" {
                return Err(PlanError(format!("{} is a {to_table}, {} needs a {kind} type", to.text(), k.cat)));
            }
            let of: Option<String> = rusqlite::OptionalExtension::optional(cx.ed.model.sql().query_row(
                "SELECT kind FROM elem_type WHERE id=?1",
                [to_id],
                |r| r.get(0),
            ))?;
            match of {
                None => return Err(PlanError(format!("no type {}", to.text()))),
                Some(o) if o != kind => {
                    return Err(PlanError(format!("{} is a {o} type, {} needs a {kind} type", to.text(), k.cat)))
                }
                _ => {}
            }
            cx.declared.insert(k.el());
            if cx.ed.model.elem_type_of(kind, k.id)?.map(|t| t.id) != Some(to_id) {
                elems.push((kind, k.id));
            }
            continue;
        }
        let Some((tt, _)) = type_of_table(table) else {
            return Err(PlanError(format!(
                "{} has no types: use a parameter or set its size",
                k.cat
            )));
        };
        if tt != to_table {
            return Err(PlanError(format!(
                "{} is a {to_table}, {} needs a {tt}",
                to.text(),
                k.cat
            )));
        }
        cx.declared.insert(k.el());
        if table == "comp" {
            comps.push(k.id);
        } else {
            let level = cx
                .ed
                .model
                .sql()
                .query_row(
                    &format!("SELECT level FROM {table} WHERE id=?1"),
                    [k.id],
                    |r| r.get(0),
                )
                .map_err(|e| PlanError(e.to_string()))?;
            insts.push(Inst {
                table,
                id: k.id,
                level,
            });
        }
    }
    if !insts.is_empty() {
        let edits = type_edits(&cx.ed.model, &insts, to_id).map_err(PlanError)?;
        if !edits.is_empty() {
            push(cx, out, ModelStep::Edits(edits))?;
        }
    }
    for id in comps {
        let mut spec = cx.ed.model.component(id)?;
        if spec.ctype != to_id {
            spec.ctype = to_id;
            push(cx, out, ModelStep::Comp { id, spec })?;
        }
    }
    for (table, id) in elems {
        let step = super::modify_plan::ToolStep::ElemType { table, id, to: Some(to_id), new_name: None };
        push(cx, out, ModelStep::Tool { step, expect: vec![] })?;
    }
    Ok(())
}

/// Table of a type reference; `door_type` and the like are family types.
pub fn type_table(cat: &str) -> Result<&'static str, PlanError> {
    Ok(match cat.trim() {
        "wall_type" => "wall_type",
        "slab_type" | "floor_type" | "roof_type" | "ceiling_type" => "slab_type",
        "member_type" | "column_type" | "beam_type" => "member_type",
        "comp_type" | "door_type" | "window_type" | "family_type" => "comp_type",
        "elem_type" | "stair_type" | "railing_type" | "curtain_wall_type" | "curtain_type" => "elem_type",
        other => {
            return Err(PlanError(format!(
                "not a type reference: {}",
                super::fmt::text(other)
            )))
        }
    })
}

fn first_id(cx: &CompileCx<'_>, table: &str) -> Result<i64, PlanError> {
    cx.ed
        .model
        .sql()
        .query_row(&format!("SELECT min(id) FROM {table}"), [], |r| {
            r.get::<_, Option<i64>>(0)
        })
        .map_err(|e| PlanError(e.to_string()))?
        .ok_or_else(|| PlanError(format!("no {table} in the model: create one first")))
}

/// A type reference, or the first type of the table when none was named.
fn type_or_first(cx: &CompileCx<'_>, r: &Option<ElRef>, table: &str) -> Result<i64, PlanError> {
    match r {
        Some(r) => {
            let got = type_table(&r.cat)?;
            if got != table {
                return Err(PlanError(format!("{} is not a {table}", r.text())));
            }
            id_of(cx.slots, r)
        }
        None => first_id(cx, table),
    }
}

/// Elements an all-refused size edit names one by one.
const SIZE_NAMED: usize = 4;

/// An opening as a call names it: door:12, window:7.
fn opening_ref(m: &ddc_model::Model, id: i64) -> String {
    let kind = m
        .sql()
        .query_row("SELECT kind FROM opening WHERE id=?1", [id], |r| r.get::<_, String>(0))
        .unwrap_or_default()
        .to_lowercase();
    let cat = if kind.contains("door") { "door" } else if kind.contains("window") { "window" } else { "opening" };
    format!("{cat}:{id}")
}

/// Why an opening size does not fit, with the opening it would overlap named as a reference.
fn place_why(m: &ddc_model::Model, why: &crate::opening_tool::PlaceError, u: crate::units::Units) -> String {
    match why {
        crate::opening_tool::PlaceError::Overlap { other } if *other > 0 => {
            format!("it would overlap {} on the same wall", opening_ref(m, *other))
        }
        _ => why.text(false, u),
    }
}

/// A new opening that overlaps one the model holds is refused with the manual opening tool's
/// rule (`opening_tool::validate`) and reason. Size and wall-end misfits keep their own refusal
/// at apply; new openings of one call may overlap each other (a screen pattern does).
fn refuse_misfit_openings(cx: &CompileCx<'_>, opens: &[(i64, OpeningSpec, Swing)]) -> Result<(), PlanError> {
    use crate::opening_tool::PlaceError;
    if opens.is_empty() {
        return Ok(());
    }
    let fit = crate::fit_check::Fit::load(&cx.ed.model).unwrap_or_else(|_| crate::fit_check::Fit::of_editor(cx.ed));
    let edits: Vec<Edit> = opens
        .iter()
        .map(|(wall, spec, swing)| Edit::NewOpening { wall: *wall, spec: spec.clone(), swing: *swing })
        .collect();
    let refused = crate::fit_check::screen(&fit, &edits);
    let Some(r) = refused.iter().find(|r| matches!(r.why, PlaceError::Overlap { other } if other > 0)) else {
        return Ok(());
    };
    let PlaceError::Overlap { other } = r.why else { return Ok(()) };
    let (wall, spec, _) = &opens[r.index];
    let u = cx.ed.tool.units;
    Err(PlanError(CmdError::wire(
        ErrorCode::InvalidArgs,
        format!(
            "items[{}]: a {} at along {} on wall:{wall} cannot be placed: {} ({}); give an along clear of it: {}",
            r.index,
            spec.kind,
            crate::unit_text::len(spec.along, false, u),
            r.why.text(false, u),
            opening_ref(&cx.ed.model, other),
            super::sanity::free_along(&cx.ed.model, *wall, spec.width, 0, &|v| crate::unit_text::len(v, false, u))
        ),
    )))
}

/// The type of a roof that names none: the project's flat-roof build-up, else the first slab
/// type.
fn roof_type_or_default(cx: &CompileCx<'_>, r: &Option<ElRef>) -> Result<i64, PlanError> {
    if r.is_some() {
        return type_or_first(cx, r, "slab_type");
    }
    let flat = cx
        .ed
        .model
        .sql()
        .query_row("SELECT min(id) FROM slab_type WHERE name LIKE 'Gen Flat Roof%'", [], |x| x.get::<_, Option<i64>>(0))
        .map_err(|e| PlanError(e.to_string()))?;
    match flat {
        Some(id) => Ok(id),
        None => first_id(cx, "slab_type"),
    }
}

/// The standard type of an element that names none, when the model has no type of its kind:
/// the one the drawing tools make. Walls have none there either.
fn standard_type(cx: &mut CompileCx<'_>, e: &NewElem, out: &mut Vec<ModelStep>) -> Result<(), PlanError> {
    let table = match e {
        NewElem::Column { mtype: None, .. } | NewElem::Beam { mtype: None, .. } => "member_type",
        NewElem::Slab { stype: None, .. } | NewElem::Ceiling { stype: None, .. } | NewElem::Roof { stype: None, .. } => "slab_type",
        _ => return Ok(()),
    };
    if first_id(cx, table).is_ok() {
        return Ok(());
    }
    let elem = if table == "member_type" {
        let (name, shape, material) = ddc_model::standard_member_type();
        NewResolved::MemberType { name: name.to_string(), shape, material: material.to_string() }
    } else {
        let (name, layers) = ddc_model::standard_slab_type();
        NewResolved::SlabType { name: name.to_string(), layers }
    };
    super::gen_map::new_type(cx, out, table, elem)?;
    Ok(())
}

/// Created doors and windows take their library type: one call after the batch, in the
/// same undo step as the openings.
fn type_created(
    cx: &mut CompileCx<'_>,
    slot0: u32,
    lib: &[Option<ddc_model::DoorWindowTypeSpec>],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let mut typed = vec![];
    for (i, s) in lib.iter().enumerate() {
        if let Some(s) = s {
            let id = *cx.slots.get(&(slot0 + i as u32)).ok_or("a typed opening was not created")?;
            typed.push((id, s.clone()));
        }
    }
    if !typed.is_empty() {
        push(cx, out, ModelStep::OpeningTypes(typed))?;
    }
    Ok(())
}

pub(super) fn compile_create(
    cx: &mut CompileCx<'_>,
    slot0: u32,
    items: &[NewElem],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    compile_create_in(cx, slot0, items, None, out)
}

/// [`compile_create`]; `project`: the slabs of the generated project the elements belong to, and
/// whether it gets a storey more.
pub(super) fn compile_create_in(
    cx: &mut CompileCx<'_>,
    slot0: u32,
    items: &[NewElem],
    project: Option<(&[i64], bool)>,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let mut i = 0;
    while i < items.len() {
        let same =
            |a: &NewElem, b: &NewElem| std::mem::discriminant(a) == std::mem::discriminant(b);
        let start = i;
        i += 1;
        // a batch is one model call: the wall tool joins its walls the same way
        if matches!(
            items[start],
            NewElem::Wall { .. }
                | NewElem::Slab { .. }
                | NewElem::Column { .. }
                | NewElem::Beam { .. }
                | NewElem::Comp { .. }
                | NewElem::Opening { .. }
                | NewElem::Room { .. }
                | NewElem::SteelConn { .. }
        ) {
            while i < items.len() && same(&items[start], &items[i]) {
                i += 1;
            }
        }
        let group = &items[start..i];
        for e in group {
            standard_type(cx, e, out)?;
        }
        let mut step = resolve_group(cx, group)?;
        match (project, &mut step) {
            (Some((own, _)), ModelStep::Add { elem, .. }) => {
                if let NewResolved::Stair(s) = &**elem {
                    **elem = NewResolved::ProjectStair(s.clone(), own.to_vec());
                }
            }
            (Some((_, more)), ModelStep::Openings { project, .. }) => *project = more,
            _ => {}
        }
        let ids = push(cx, out, step)?;
        if ids.len() != group.len() {
            return Err(PlanError(format!(
                "created {} of {}",
                ids.len(),
                group.len()
            )));
        }
        // a room's kind word is its `RoomKind` property, as the project builder writes it
        let kinds: Vec<super::exec::PropSet> = group
            .iter()
            .zip(&ids)
            .filter_map(|(e, id)| match e {
                NewElem::Room { kind, .. } if !kind.is_empty() => Some(super::exec::PropSet {
                    kind: "room".to_string(),
                    id: *id,
                    key: super::gen_import::ROOM_KIND.to_string(),
                    value: Some((rusqlite::types::Value::Text(kind.clone()), String::new())),
                }),
                _ => None,
            })
            .collect();
        if !kinds.is_empty() {
            push(cx, out, ModelStep::Props(kinds))?;
        }
        for (k, id) in ids.iter().enumerate() {
            cx.slots.insert(slot0 + (start + k) as u32, *id);
            cx.declared
                .insert((table_of(group[k].cat()).to_string(), *id));
        }
        // arc walls are made with their bulge in the same call (ModelStep::ArcWalls)
    }
    Ok(())
}

pub(super) fn just_text(j: Just) -> &'static str {
    match j {
        Just::Neg => "bottom",
        Just::Center => "center",
        Just::Pos => "top",
    }
}

pub(super) fn just_of(w: &str) -> Result<Just, String> {
    [Just::Neg, Just::Center, Just::Pos]
        .into_iter()
        .find(|j| just_text(*j) == w)
        .ok_or_else(|| format!("zjust {w}: bottom, center or top"))
}

/// The part of a beam's depth that lies on its line when the item names none: the top for a
/// level beam drawn at the elevation of a storey, as the beam tool does (its body then ends at
/// the floor and does not stand half above it), else the middle.
fn beam_just(cx: &CompileCx<'_>, level: i64, a: (f64, f64, f64), b: (f64, f64, f64)) -> Result<Just, PlanError> {
    if (a.2 - b.2).abs() > 1e-6 {
        return Ok(Just::Center);
    }
    let levels = cx.ed.model.level_list()?;
    let Some(z) = levels.iter().find(|l| l.0 == level).map(|l| l.2 + a.2) else {
        return Ok(Just::Center);
    };
    Ok(if levels.iter().any(|l| (l.2 - z).abs() < 1e-3) { Just::Pos } else { Just::Center })
}

pub(super) fn resolve_group(
    cx: &CompileCx<'_>,
    group: &[NewElem],
) -> Result<ModelStep, PlanError> {
    let mut walls = vec![];
    let mut bulges = vec![];
    let mut slabs = vec![];
    let mut cols = vec![];
    let mut beams = vec![];
    let mut comps = vec![];
    let mut opens = vec![];
    let mut rooms = vec![];
    let mut conns = vec![];
    for e in group {
        match e {
            NewElem::Wall {
                level,
                a,
                b,
                bulge,
                base_offset,
                height,
                wtype,
            } => {
                bulges.push(*bulge);
                walls.push(WallSpec {
                    a: *a,
                    b: *b,
                    level: *level,
                    base_offset: *base_offset,
                    height: *height,
                    wall_type: type_or_first(cx, wtype, "wall_type")?,
                    offset0: None,
                })
            }
            NewElem::Slab {
                level,
                stype,
                offset,
                outer,
                holes,
            } => slabs.push(SlabSpec {
                level: *level,
                slab_type: type_or_first(cx, stype, "slab_type")?,
                offset: *offset,
                outer: outer.clone(),
                holes: holes.clone(),
            }),
            NewElem::Column {
                level,
                top_level,
                mtype,
                at,
                base_offset,
                top_offset,
                rotation,
                structural,
                top_at,
            } => cols.push(ColumnSpec {
                level: *level,
                top_level: *top_level,
                member_type: type_or_first(cx, mtype, "member_type")?,
                structural: *structural,
                at: *at,
                base_offset: *base_offset,
                top_offset: *top_offset,
                rotation: *rotation,
                top_at: *top_at,
            }),
            NewElem::Beam { level, mtype, a, b, zjust } => beams.push(BeamSpec {
                top_level: None,
                level: *level,
                member_type: type_or_first(cx, mtype, "member_type")?,
                a: *a,
                b: *b,
                bulge: 0.0,
                yjust: Just::Center,
                zjust: match zjust {
                    Some(z) => *z,
                    None => beam_just(cx, *level, *a, *b)?,
                },
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::Auto,
                join_end: BeamJoin::Auto,
            }),
            NewElem::Comp {
                level,
                ctype,
                at,
                rotation,
                host,
                scale,
                min_clear,
                plumb,
                values,
                named,
            } => {
                let got = type_table(&ctype.cat)?;
                if got != "comp_type" {
                    return Err(PlanError(format!("{} is not a family type", ctype.text())));
                }
                let host = match host {
                    None => CompHost::None,
                    Some(r) => {
                        let k = resolve_ref(cx, r)?;
                        match k.table() {
                            "wall" => CompHost::Wall(k.id),
                            "slab" => CompHost::Floor(k.id),
                            "ceiling" => CompHost::Ceiling(k.id),
                            "roof" => CompHost::Roof { id: k.id, plumb: *plumb },
                            _ => {
                                return Err(PlanError(CmdError::wire(
                                    ErrorCode::InvalidArgs,
                                    format!(
                                        "{} cannot host a component: a family hosts on a wall, a floor, a ceiling or a roof; \
                                         to stand one elsewhere leave host out and give at [x, y, z]",
                                        r.text()
                                    ),
                                )))
                            }
                        }
                    }
                };
                let cid = match named {
                    Some((fam, ty)) => comp_type_by_names(cx, fam, ty)?,
                    None => id_of(cx.slots, ctype)?,
                };
                let (host, at, rotation) =
                    if matches!(host, CompHost::None) { auto_host(cx, *level, cid, *at, *rotation, *plumb) } else { (host, *at, *rotation) };
                let mut rotation = rotation;
                if let CompHost::Roof { id, .. } = host {
                    // the turn counts from the eaves, as under the pointer
                    let seat = cx.ed.model.roof_seat(id, at.0, at.1);
                    rotation += seat.map_or(0.0, |s| s.along());
                }
                let mut spec = CompSpec::at(*level, cid, at.0, at.1);
                spec.at = at;
                spec.rotation = rotation;
                spec.host = host;
                if *scale != 1.0 {
                    spec.values.push(("Scale".into(), ddc_geom::component::Value::Num(*scale)));
                }
                if *min_clear > 0.0 {
                    spec.values.push(("MinClear".into(), ddc_geom::component::Value::Num(*min_clear)));
                }
                spec.values.extend(values.iter().cloned());
                comps.push(spec);
            }
            NewElem::Opening {
                wall,
                along,
                width,
                height,
                sill,
                kind,
            } => {
                let k = resolve_ref(cx, wall)?;
                if k.table() != "wall" {
                    return Err(PlanError(format!("{} is not a wall", wall.text())));
                }
                let spec = OpeningSpec {
                    along: *along,
                    width: *width,
                    sill: *sill,
                    height: *height,
                    kind: kind.clone(),
                };
                opens.push((k.id, spec, Swing::default()));
            }
            NewElem::Room {
                level,
                name,
                number,
                point,
                height,
                ..
            } => rooms.push(RoomSpec {
                level: *level,
                name: name.clone(),
                number: match number.trim() {
                    "" => {
                        let mut used = crate::tools::room::numbers(&cx.ed.model, *level).map_err(|e| PlanError(e.to_string()))?;
                        used.extend(rooms.iter().filter(|r: &&RoomSpec| r.level == *level).map(|r| r.number.clone()));
                        crate::tools::room::next_free(&used)
                    }
                    _ => number.clone(),
                },
                point: *point,
                height: *height,
            }),
            NewElem::Ceiling {
                level,
                stype,
                height,
                outer,
                holes,
            } => {
                return add(NewResolved::Ceiling(CeilingSpec {
                    level: *level,
                    slab_type: type_or_first(cx, stype, "slab_type")?,
                    height: *height,
                    outer: outer.clone(),
                    holes: holes.clone(),
                }));
            }
            NewElem::Roof {
                level,
                stype,
                offset,
                overhang,
                ring,
                slope,
                edges,
                vault,
                eave,
            } => {
                let slopes = if edges.len() == ring.len() { edges.clone() } else { vec![*slope; ring.len()] };
                let kind = match (vault, eave) {
                    (Some(v), _) => RoofKind::Extrusion {
                        a: v.a,
                        b: v.b,
                        profile: v.profile.clone(),
                        depth: v.depth,
                    },
                    // a plane piece on its own eave line: one unit uphill (left of a->b) it rises
                    // by the slope's tangent
                    (None, Some((a, b))) => {
                        let len = (b.0 - a.0).hypot(b.1 - a.1).max(1e-12);
                        RoofKind::Arrow {
                            ring: ring.clone(),
                            tail: *a,
                            head: (a.0 - (b.1 - a.1) / len, a.1 + (b.0 - a.0) / len),
                            rise: slope.map_or(0.0, |s| s.to_radians().tan()),
                        }
                    }
                    // a footprint needs one sloped edge to build: without any it is one level
                    // plane over the outline with its overhang
                    (None, None) if slopes.iter().all(|s| s.is_none()) => {
                        let ring = ddc_gen::project::outset_ring(ring, *overhang);
                        let tail = ring.first().copied().unwrap_or_default();
                        RoofKind::Arrow { ring, tail, head: (tail.0 + 1.0, tail.1), rise: 0.0 }
                    }
                    (None, None) => RoofKind::Footprint {
                        ring: ring.clone(),
                        slopes,
                        mansard: None,
                    },
                };
                return add(NewResolved::Roof(RoofSpec {
                    level: *level,
                    slab_type: roof_type_or_default(cx, stype)?,
                    offset: *offset,
                    overhang: if matches!(kind, RoofKind::Footprint { .. }) { *overhang } else { 0.0 },
                    fascia: 0.0,
                    kind,
                }));
            }
            NewElem::Stair {
                level,
                top_level,
                origin,
                angle,
            } => {
                return add(NewResolved::Stair(cx.ed.model.country_stair(*level, *top_level, *origin, *angle)));
            }
            NewElem::GenStair {
                level,
                top_level,
                top_offset,
                origin,
                angle,
                shape,
                width,
                max_riser,
                landing,
            } => {
                // the country's going; the riser the AI gives stays
                let mut s = cx.ed.model.country_stair(*level, *top_level, *origin, *angle);
                s.top_offset = *top_offset;
                s.shape = *shape;
                s.post = shape.takes_post();
                s.width = *width;
                s.max_riser = *max_riser;
                s.landing = *landing;
                if let ddc_geom::stair::Shape::Spiral { turn, .. } = s.shape {
                    let elev = |lv: i64| -> Result<f64, PlanError> {
                        cx.ed
                            .model
                            .sql()
                            .query_row("SELECT elevation FROM level WHERE id=?1", [lv], |r| {
                                r.get::<_, f64>(0)
                            })
                            .map_err(|e| PlanError(e.to_string()))
                    };
                    let height = elev(*top_level)? + *top_offset - elev(*level)? - s.base_offset;
                    let rise = height * std::f64::consts::TAU / turn;
                    let need = ddc_gen::project::rules::rule("stair.spiral_headroom");
                    if rise < need {
                        return Err(PlanError(format!(
                            "spiral: rise per turn {rise:.2} m is under stair.spiral_headroom {need:.2} m"
                        )));
                    }
                }
                return add(NewResolved::Stair(s));
            }
            NewElem::Shaft {
                level,
                top_level,
                base_offset,
                top_offset,
                ring,
            } => {
                return add(NewResolved::Shaft(ShaftSpec {
                    level: *level,
                    top_level: *top_level,
                    base_offset: *base_offset,
                    top_offset: *top_offset,
                    ring: ring.clone(),
                }));
            }
            NewElem::Grid { name, a, b } => {
                return add(NewResolved::Grid(GridSpec::line(name, *a, *b)));
            }
            NewElem::Railing { level, path, stair, height } => {
                let host = match stair {
                    Some((r, side)) => {
                        let k = resolve_ref(cx, r)?;
                        if k.table() != "stair" {
                            return Err(PlanError(format!("{} is not a stair", r.text())));
                        }
                        ddc_model::RailingHost::Stair { stair: k.id, side: *side }
                    }
                    None if path.len() >= 2 => ddc_model::RailingHost::Path(path.clone()),
                    None => return Err(PlanError("a railing needs a stair or two points".into())),
                };
                let mut s = ddc_model::RailingSpec::new(*level, host);
                s.height = *height;
                return add(NewResolved::Railing(s));
            }
            NewElem::SteelConn { level, kind, members, params } => {
                let kind = ddc_geom::steel::ConnKind::parse(kind)
                    .ok_or_else(|| PlanError(format!("unknown connection type {kind}")))?;
                if let Some(why) = kind.cut_not_made() {
                    return Err(PlanError(why.into()));
                }
                let members = members
                    .iter()
                    .map(|r| Ok((r.cat.clone(), id_of(cx.slots, r)?)))
                    .collect::<Result<Vec<_>, PlanError>>()?;
                let params = ddc_geom::steel::Params::parse(params).map_err(PlanError)?;
                conns.push(ddc_model::SteelConnSpec {
                    level: *level,
                    kind,
                    members,
                    params,
                });
            }
            NewElem::Pipe {
                system,
                level,
                material,
                dn,
                points,
                section,
                insulation,
            } => {
                let sys = id_of(cx.slots, system)?;
                if let Some(s) = section {
                    let mut spec = RunSpec::new(sys, *level, s.section()?, points.clone());
                    spec.section.insulation = *insulation;
                    return add(NewResolved::Mep(spec));
                }
                let mat = super::materials::pipe_material(material).ok_or_else(|| {
                    PlanError(format!(
                        "unknown pipe material: {}",
                        super::fmt::text(material)
                    ))
                })?;
                let mut spec = RunSpec::pipe(sys, *level, mat, *dn, points.clone())?;
                spec.section.insulation = *insulation;
                return add(NewResolved::Mep(spec));
            }
            NewElem::Curtain {
                level,
                name,
                a,
                b,
                base_offset,
                height,
                spacing,
                mullion,
                spandrel,
                bulge,
            } => {
                let sec = MullionSection::Rect {
                    w: mullion.0,
                    d: mullion.1,
                };
                let spandrel = *spandrel;
                let v = if spandrel > 0.0 && spandrel < *height {
                    GridLines::At(vec![spandrel])
                } else {
                    GridLines::Spacing(spacing.1)
                };
                return add(NewResolved::Curtain(CurtainSpec {
                    level: *level,
                    name: name.clone(),
                    a: *a,
                    b: *b,
                    bulge: *bulge,
                    base_offset: *base_offset,
                    height: *height,
                    u: GridLines::Spacing(spacing.0),
                    v,
                    interior: sec,
                    border: sec,
                    lines: Default::default(),
                    top: vec![],
                }, if spandrel < *height { spandrel } else { 0.0 }));
            }
        }
    }
    refuse_misfit_openings(cx, &opens)?;
    Ok(if bulges.iter().any(|k| *k != 0.0) {
        ModelStep::ArcWalls {
            specs: walls,
            bulges,
            expect: vec![],
        }
    } else if !walls.is_empty() {
        ModelStep::Walls {
            specs: walls,
            expect: vec![],
        }
    } else if !slabs.is_empty() {
        ModelStep::Slabs {
            specs: slabs,
            expect: vec![],
        }
    } else if !cols.is_empty() {
        ModelStep::Columns {
            specs: cols,
            expect: vec![],
        }
    } else if !beams.is_empty() {
        ModelStep::Beams {
            specs: beams,
            expect: vec![],
        }
    } else if !opens.is_empty() {
        ModelStep::Openings {
            specs: opens,
            project: false,
            expect: vec![],
        }
    } else if !rooms.is_empty() {
        ModelStep::Rooms {
            specs: rooms,
            expect: vec![],
        }
    } else if !conns.is_empty() {
        ModelStep::SteelConns {
            specs: conns,
            expect: vec![],
        }
    } else {
        ModelStep::Comps {
            specs: comps,
            expect: vec![],
        }
    })
}

fn add(elem: NewResolved) -> Result<ModelStep, PlanError> {
    Ok(ModelStep::Add {
        elem: Box::new(elem),
        expect: 0,
    })
}

pub(super) fn compile_delete(
    cx: &mut CompileCx<'_>,
    keys: &[ElKey],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let mut edits = vec![];
    // a stair takes its railings along, as a wall its openings
    let mut keys = keys.to_vec();
    for stair in keys.clone().iter().filter(|k| k.0 == "stair") {
        for id in stair_railings(&cx.ed.model, stair.1)? {
            let k: ElKey = ("railing".into(), id);
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    }
    // openings first: deleting a wall takes its openings with it
    for (t, id) in keys.iter().filter(|k| k.0 == "opening") {
        edits.push(Edit::Delete { table: "opening", id: *id });
        cx.declared.insert((t.clone(), *id));
    }
    let mut late = vec![];
    for (t, id) in keys.iter().filter(|k| k.0 != "opening") {
        cx.declared.insert((t.clone(), *id));
        match t.as_str() {
            "wall" => edits.push(Edit::Delete { table: "wall", id: *id }),
            "room" => edits.push(Edit::DeleteRoom(*id)),
            "col" => edits.push(Edit::DeleteColumn(*id)),
            "beam" => edits.push(Edit::DeleteBeam(*id)),
            "slab" => edits.push(Edit::Delete { table: "slab", id: *id }),
            "curtain_wall" => edits.push(Edit::DeleteCurtain(*id)),
            "ceiling" | "comp" | "roof" | "stair" | "railing" | "mep_run" | "mesh" => {
                let table: &'static str = rows::ELEMENT_TABLES
                    .iter()
                    .copied()
                    .find(|x| x == t)
                    .unwrap_or("comp");
                late.push(ModelStep::Delete { table, id: *id });
            }
            other => match crate::elem::by_table(other).map(|f| (f.table, f.xf.delete)) {
                Some((table, crate::elem::Cap::Yes(()))) => {
                    late.push(ModelStep::Delete { table, id: *id })
                }
                Some((_, crate::elem::Cap::No(why))) => {
                    return Err(PlanError(format!("cannot delete from {other}: {why}")))
                }
                None => return Err(PlanError(format!("cannot delete from {other}"))),
            },
        }
    }
    if !edits.is_empty() {
        push(cx, out, ModelStep::Edits(edits))?;
    }
    // a stair still held by a railing is refused
    late.sort_by_key(|s| !matches!(s, ModelStep::Delete { table: "railing", .. }));
    for s in late {
        push(cx, out, s)?;
    }
    Ok(())
}

fn stair_railings(m: &ddc_model::Model, stair: i64) -> Result<Vec<i64>, PlanError> {
    let read = || -> rusqlite::Result<Vec<i64>> {
        let mut st = m.sql().prepare("SELECT id FROM railing WHERE stair=?1 ORDER BY id")?;
        let ids = st.query_map([stair], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        Ok(ids)
    };
    read().map_err(|e| PlanError(e.to_string()))
}

/// The category of a new type; the type tables' own names (`wall_type`, `member_type`) count.
pub(super) fn type_cat(w: &str) -> Option<&'static str> {
    let w = w.trim();
    let base = w.strip_suffix("_type").unwrap_or(w);
    match base {
        "member" | "frame" => Some("beam"),
        _ => norm_cat(base),
    }
}

fn compile_type(
    cx: &mut CompileCx<'_>,
    t: &NewType,
    roles: &[Option<ddc_model::LayerFn>],
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let cat = type_cat(&t.cat)
        .ok_or_else(|| PlanError(format!("unknown category: {}", super::fmt::text(&t.cat))))?;
    let (elem, table) = match cat {
        "wall" => (
            NewResolved::WallType {
                name: t.name.clone(),
                layers: t.layers.clone(),
                roles: roles.to_vec(),
            },
            "wall_type",
        ),
        "floor" | "roof" | "ceiling" => (
            NewResolved::SlabType {
                name: t.name.clone(),
                layers: t.layers.clone(),
            },
            "slab_type",
        ),
        "column" | "beam" => {
            let text = t
                .shape
                .as_deref()
                .ok_or_else(|| format!("a member type needs a shape: {}", super::section_text::FORMS))?;
            let text = super::section_text::of(&t.name, &serde_json::json!({ "shape": text }))?;
            let shape = MemberShape::parse(&text)
                .ok_or_else(|| PlanError(format!("bad shape: {}", super::fmt::text(&text))))?;
            (
                NewResolved::MemberType {
                    name: t.name.clone(),
                    shape,
                    material: t.material.clone(),
                },
                "member_type",
            )
        }
        "comp" => {
            let mut want = t
                .family
                .as_deref()
                .ok_or("a family type needs a family name")?
                .trim()
                .to_lowercase();
            let mut have = cx.ed.model.families()?.iter().any(|f| f.1.to_lowercase() == want);
            let mut def = t.def.clone();
            // a plan read back from its text form carries the name only: the catalog has the text
            if !have && def.is_none() {
                let all = super::fam_find::known(&cx.ed.model, crate::complib::user_dir().as_deref());
                match super::fam_find::named(&all, &want) {
                    super::fam_find::Named::Is(k) => {
                        want = k.fam.name.to_lowercase();
                        have = cx.ed.model.families()?.iter().any(|f| f.1.to_lowercase() == want);
                        def = Some(k.def.clone());
                    }
                    super::fam_find::Named::Near(k) => {
                        return Err(PlanError(super::fam_find::missing(&want, Some(k))));
                    }
                    super::fam_find::Named::Unknown => {}
                }
            }
            if let (Some(def), false) = (&def, have) {
                push(cx, out, ModelStep::Family { def: def.clone(), overwrite: false })?;
            }
            let fam = cx
                .ed
                .model
                .families()?
                .into_iter()
                .find(|f| f.1.to_lowercase() == want)
                .ok_or_else(|| PlanError(format!("no family {}", super::fmt::text(&want))))?;
            (
                NewResolved::CompType {
                    family: fam.0,
                    name: t.name.clone(),
                    values: t.values.clone(),
                },
                "comp_type",
            )
        }
        "stair" | "railing" | "curtain" => (
            NewResolved::ElemType {
                kind: if cat == "curtain" { "curtain_wall" } else { cat },
                name: t.name.clone(),
            },
            "elem_type",
        ),
        other => return Err(PlanError(format!("{other} has no types"))),
    };
    let ids = push(
        cx,
        out,
        ModelStep::Add {
            elem: Box::new(elem),
            expect: 0,
        },
    )?;
    if let Some(id) = ids.first() {
        cx.slots.insert(t.slot, *id);
        cx.declared.insert((table.to_string(), *id));
    }
    Ok(())
}

/// The family type of these names in the model as it is now.
fn comp_type_by_names(cx: &CompileCx<'_>, family: &str, ty: &str) -> Result<i64, PlanError> {
    let m = &cx.ed.model;
    let fam = m
        .families()?
        .into_iter()
        .find(|f| f.1.eq_ignore_ascii_case(family))
        .ok_or_else(|| PlanError(format!("no family {}: the item that makes it is not in the plan", super::fmt::text(family))))?;
    m.comp_types(fam.0)?
        .into_iter()
        .find(|t| t.1.eq_ignore_ascii_case(ty))
        .map(|t| t.0)
        .ok_or_else(|| PlanError(format!("family {} has no type {}", super::fmt::text(family), super::fmt::text(ty))))
}

fn compile_fix(
    cx: &mut CompileCx<'_>,
    f: &FindingRef,
    out: &mut Vec<ModelStep>,
) -> Result<(), PlanError> {
    let rule = all_rules(cx.rules).into_iter().find(|r| r.id() == f.rule);
    let fix = match rule {
        Some(r) => {
            let scope = if f.elements.is_empty() {
                CheckScope::All
            } else {
                CheckScope::Elements(f.elements.clone())
            };
            let mut found: Vec<Finding> = vec![];
            r.run(&cx.ed.model, &scope, &mut found)?;
            found
                .into_iter()
                .find(|x| x.elements == f.elements && x.key() == f.key)
                .map(|x| x.fix)
                .ok_or_else(|| PlanError(format!("finding {} no longer holds", f.id)))?
        }
        None => f.fix.clone(),
    };
    for k in &f.elements {
        cx.declared.insert(k.clone());
    }
    match fix {
        Fix::Edits(e) if !e.is_empty() => {
            push(cx, out, ModelStep::Edits(e))?;
        }
        Fix::Clash(c) => {
            push(cx, out, ModelStep::ClashFix(c))?;
        }
        Fix::Delete(keys) => {
            for k in &keys {
                cx.declared.insert(k.clone());
            }
            compile_delete(cx, &keys, out)?;
        }
        Fix::Edits(_) | Fix::None => {
            return Err(PlanError(format!("finding {} has no automatic fix", f.id)))
        }
    }
    Ok(())
}

/// Registry rules (`run_with_build`'s set) plus the session's own; a rule id from the session wins.
pub fn all_rules(extra: &[&'static dyn CheckRule]) -> Vec<&'static dyn CheckRule> {
    let mut v: Vec<&'static dyn CheckRule> = extra.to_vec();
    for r in ddc_model::checks::rules().iter().chain(ddc_model::checks::build_rules()) {
        if !v.iter().any(|x| x.id() == r.id()) {
            v.push(*r);
        }
    }
    v
}

/// Recompiles every ticked item in order. Rolling back is the caller's job. An item depending
/// on an unticked or failed one is unticked with the reason; a failed item keeps its tick and a
/// conflict, which blocks Apply until the person decides. A held item (`PlanState::held`) keeps
/// its conflict and is not compiled.
pub fn replay(
    st: &mut PlanState,
    ed: &mut Editor,
    sets: &Sets,
    gens: &[&'static dyn Generator],
    rules: &[&'static dyn CheckRule],
) -> Result<(), PlanError> {
    replay_with(st, ed, sets, gens, rules, None)
}

/// [`replay`] after a live change that hit none of the compiled items: each item must leave its
/// rows as before (`conflict::written_fp`), or its sets missed something and it is held as a
/// conflict; the others are based on `base` from now on.
pub fn replay_checked(
    st: &mut PlanState,
    ed: &mut Editor,
    sets: &Sets,
    gens: &[&'static dyn Generator],
    rules: &[&'static dyn CheckRule],
    base: super::readset::ChangeToken,
) -> Result<(), PlanError> {
    replay_with(st, ed, sets, gens, rules, Some(base))
}

fn replay_with(
    st: &mut PlanState,
    ed: &mut Editor,
    sets: &Sets,
    gens: &[&'static dyn Generator],
    rules: &[&'static dyn CheckRule],
    check: Option<super::readset::ChangeToken>,
) -> Result<(), PlanError> {
    st.slots.clear();
    st.steps.clear();
    st.declared.clear();
    st.skips.clear();
    st.redrawn.clear();
    st.torn.clear();
    let mut done: HashSet<u32> = HashSet::new();
    let mut slots = std::mem::take(&mut st.slots);
    let units = ed.tool.units;
    for it in st.items.iter_mut() {
        // an unticked item keeps the reason it was unticked for
        if !it.checked {
            continue;
        }
        if let Some(c) = st.held.get(&it.id) {
            it.conflict = Some(c.clone());
            continue;
        }
        if let Some(d) = it.depends_on.iter().find(|d| st.held.contains_key(d)) {
            let why = super::conflict::via_text(*d);
            st.held.insert(it.id, why.clone());
            it.conflict = Some(why);
            continue;
        }
        it.conflict = None;
        if let Some(d) = it.depends_on.iter().find(|d| !done.contains(d)) {
            it.checked = false;
            it.conflict = Some(format!("depends on item {d}"));
            continue;
        }
        let own = st.units.get(&it.id).copied().unwrap_or(units);
        if ed.tool.units != own {
            ed.set_units(own);
        }
        let mut cx = CompileCx {
            ed: &mut *ed,
            slots: &mut slots,
            sets,
            gens,
            rules,
            declared: HashSet::new(),
            skips: vec![],
        };
        let head = cx.ed.model.change_head();
        let runs = runs_of(cx.ed, &it.op);
        let ((res, reads), torn) = ddc_model::with_deferred_follow(|| super::readset::record(|| compile_one(&mut cx, &it.op)));
        st.torn.extend(torn);
        match res {
            Ok(steps) => {
                // reads only grow: what the agent's read tools saw is not read again here
                let mut own = (*it.sets).clone();
                own.reads.merge(reads);
                own.reads.merge(named_reads(&it.op, sets));
                let made: HashSet<ElKey> = steps.iter().flat_map(exec::created_keys).collect();
                own.writes = super::readset::ReadSet::from_changes_except(
                    &cx.ed.model.changes_since(head),
                    &made,
                );
                if let Some(base) = check {
                    let fp = super::conflict::written_fp(cx.ed.model.sql(), &own.writes);
                    if own.fp != 0 && own.fp != fp {
                        let why = super::conflict::plan_conflict(
                            &[it.id],
                            &[],
                            "the result changed although nothing it read did",
                        );
                        st.held.insert(it.id, why.clone());
                        it.conflict = Some(why);
                    }
                    own.fp = fp;
                    own.base = base;
                }
                it.sets = Arc::new(own);
                if it.conflict.is_some() {
                    // the copy has the item's rows: compiled steps go with them, never applied
                    // while the conflict holds the item
                    st.steps.push((it.id, steps));
                    continue;
                }
                let declared = std::mem::take(&mut cx.declared);
                let skips = std::mem::take(&mut cx.skips);
                if !skips.is_empty() {
                    st.skips.insert(it.id, skips);
                }
                if let Some(n) = runs.and_then(|before| redrawn(cx.ed, &before)) {
                    st.redrawn.insert(it.id, n);
                }
                st.steps.push((it.id, steps));
                st.declared.insert(it.id, declared);
                done.insert(it.id);
            }
            Err(e) => it.conflict = Some(e.0),
        }
    }
    if ed.tool.units != units {
        ed.set_units(units);
    }
    st.slots = slots;
    skip_failed(st);
    Ok(())
}

/// With at least one item that applies, ticked items that failed, were held or lost a
/// dependency are left out with their reason (unticked) instead of blocking the plan. An item
/// whose compiled steps stand on the copy keeps blocking: the copy and the Apply would differ.
/// When no item applies the conflicts stay and block, as the person has to decide.
fn skip_failed(st: &mut PlanState) {
    if !st.items.iter().any(|i| i.checked && i.conflict.is_none()) {
        return;
    }
    let on_copy: HashSet<u32> = st.steps.iter().map(|s| s.0).collect();
    for i in st.items.iter_mut() {
        if i.checked && i.conflict.is_some() && !on_copy.contains(&i.id) {
            i.checked = false;
        }
    }
}

fn primary(r: &ddc_model::RowDiff, key: &ElKey) -> bool {
    r.table == key.0 && r.rowid == key.1
}

/// Row differences grouped by owning element: `kind` comes from the element's own row.
pub fn group_diff(d: &ModelDiff) -> Vec<ElemDiff> {
    let mut at: HashMap<ElKey, usize> = HashMap::new();
    let mut out: Vec<ElemDiff> = vec![];
    for r in &d.rows {
        let key = r
            .owner
            .clone()
            .unwrap_or_else(|| (r.table.clone(), r.rowid));
        let i = *at.entry(key.clone()).or_insert_with(|| {
            out.push(ElemDiff {
                key: key.clone(),
                kind: RowKind::Changed,
                item: None,
                level: None,
                label: String::new(),
                cells: vec![],
            });
            out.len() - 1
        });
        let own = primary(r, &key);
        if own {
            out[i].kind = r.kind;
        }
        for c in &r.cells {
            let mut c = c.clone();
            if !own {
                c.col = format!("{}.{}", r.table, c.col);
            }
            if own && c.col == "level" {
                let v = c.after.as_deref().or(c.before.as_deref());
                out[i].level = v.and_then(|x| x.parse().ok());
            }
            out[i].cells.push(c);
        }
    }
    out
}

/// Every row the plan created. One that reads as changed against the base took a freed id:
/// without AUTOINCREMENT a new row may reuse the top one, after a delete by name or a cascade.
pub fn reused_ids(st: &PlanState) -> HashSet<ElKey> {
    st.steps
        .iter()
        .flat_map(|x| x.1.iter())
        .flat_map(exec::created_keys)
        .collect()
}

/// What one new item did, for the reply to the model. `diff` covers the rows it touched but
/// compares with the base, so earlier items of the plan have to be told apart here.
pub fn item_counts(
    st: &PlanState,
    steps: &[ModelStep],
    diff: &ModelDiff,
    touched: &ddc_model::Changes,
) -> (usize, usize, usize) {
    let mut t = ItemTally::new(steps);
    t.add(diff);
    t.finish(st, touched)
}

/// [`item_counts`] over a diff read in pages: an element whose rows run onto the next page
/// counts once, as on one page.
pub struct ItemTally {
    own: HashSet<ElKey>,
    seen: HashMap<ElKey, u8>,
    c: (usize, usize, usize),
    /// Rows this item wrote, when the plan already held others.
    wrote: Option<ddc_model::Changes>,
}

impl ItemTally {
    pub fn new(steps: &[ModelStep]) -> ItemTally {
        let own = steps.iter().flat_map(exec::created_keys).collect();
        ItemTally { own, seen: HashMap::new(), c: (0, 0, 0), wrote: None }
    }

    /// The diff reads whole tables against the base: a later item of a plan leaves out the rows
    /// only an earlier one wrote.
    pub fn after_others(mut self, touched: &ddc_model::Changes) -> ItemTally {
        self.wrote = Some(touched.clone());
        self
    }

    pub fn add(&mut self, diff: &ModelDiff) {
        let mine;
        let diff = match &self.wrote {
            Some(w) => {
                let own = |r: &ddc_model::RowDiff| w.whole(&r.table) || w.rows.get(&r.table).is_some_and(|ids| ids.contains(&r.rowid));
                mine = ModelDiff { rows: diff.rows.iter().filter(|r| own(r)).cloned().collect(), truncated: diff.truncated };
                &mine
            }
            None => diff,
        };
        // an element left as it was is still there: `finish` must not take it for deleted
        for k in diff.rows.iter().filter_map(|r| r.owner.as_ref()).filter(|k| counted(&k.0)) {
            self.seen.entry(k.clone()).or_default();
        }
        let real = ModelDiff {
            rows: diff.rows.iter().filter(|r| !left_as_it_was(r)).cloned().collect(),
            truncated: diff.truncated,
        };
        for e in group_diff(&real)
            .into_iter()
            .filter(|e| counted(&e.key.0))
        {
            let bit = match e.kind {
                RowKind::Created => 1,
                RowKind::Changed => 2,
                RowKind::Deleted => 4,
            };
            let had = self.seen.entry(e.key.clone()).or_default();
            if *had & bit != 0 || (bit == 2 && *had != 0) {
                continue;
            }
            *had |= bit;
            match e.kind {
                _ if self.own.contains(&e.key) => self.c.0 += 1,
                RowKind::Created | RowKind::Changed => self.c.1 += 1,
                RowKind::Deleted => self.c.2 += 1,
            }
        }
        // a lattice counts by its nodes and members, one each
        for r in d_rows(diff).filter(|r| rows::LATTICE_ROWS.contains(&r.table.as_str())) {
            let bit = match r.kind {
                RowKind::Created => 1,
                RowKind::Changed => 2,
                RowKind::Deleted => 4,
            };
            let had = self.seen.entry((r.table.clone(), r.rowid)).or_default();
            if *had & bit != 0 {
                continue;
            }
            *had |= bit;
            match r.kind {
                RowKind::Created if r.owner.as_ref().is_none_or(|o| self.own.contains(o)) => self.c.0 += 1,
                RowKind::Created | RowKind::Changed => self.c.1 += 1,
                RowKind::Deleted => self.c.2 += 1,
            }
        }
    }

    /// The elements counted as changed, in order.
    pub fn changed(&self) -> Vec<ElKey> {
        let mut v: Vec<ElKey> =
            self.seen.iter().filter(|(k, bits)| **bits & 3 != 0 && **bits & 4 == 0 && !self.own.contains(*k)).map(|(k, _)| k.clone()).collect();
        v.sort();
        v
    }

    pub fn finish(self, st: &PlanState, touched: &ddc_model::Changes) -> (usize, usize, usize) {
        let mut c = self.c;
        if !touched.all {
            let earlier: HashSet<ElKey> = reused_ids(st);
            c.2 += earlier
                .iter()
                .filter(|k| {
                    counted(&k.0)
                        && !self.seen.contains_key(*k)
                        && touched.rows.get(&k.0).is_some_and(|ids| ids.contains(&k.1))
                })
                .count();
        }
        c
    }
}

/// Whether the card and the receipts count rows of this table as elements.
pub fn counted(table: &str) -> bool {
    rows::ELEMENT_TABLES.contains(&table)
        || rows::MORE_TABLES.contains(&table)
        || rows::GEOMETRY_TABLES.contains(&table)
}

/// A row that says nothing about its element of `MORE_TABLES`: worked out again after a change
/// elsewhere, or rewritten with the same numbers up to rounding.
pub(super) fn left_as_it_was(r: &ddc_model::RowDiff) -> bool {
    let Some(owner) = r.owner.as_ref().filter(|o| rows::MORE_TABLES.contains(&o.0.as_str())) else {
        return false;
    };
    if primary(r, owner) && r.kind != RowKind::Changed {
        return false;
    }
    if r.table == "shaft_cut" || r.table == "struct_issue" || r.table.ends_with("_qty") {
        return true;
    }
    let num = |v: &Option<String>| v.as_deref().and_then(ddc_model::parse_invariant);
    r.kind == RowKind::Changed
        && !r.cells.is_empty()
        && r.cells.iter().all(|c| match (num(&c.before), num(&c.after)) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            _ => c.before == c.after,
        })
}

fn d_rows(d: &ModelDiff) -> impl Iterator<Item = &ddc_model::RowDiff> {
    d.rows.iter()
}

/// `diff_from` reads a reused id as one changed row; the person should see one gone, one new.
pub fn split_reused(diff: Vec<ElemDiff>, reused: &HashSet<ElKey>) -> Vec<ElemDiff> {
    if reused.is_empty() {
        return diff;
    }
    let mut out = Vec::with_capacity(diff.len());
    for e in diff {
        if e.kind != RowKind::Changed || !reused.contains(&e.key) {
            out.push(e);
            continue;
        }
        let mut gone = e.clone();
        gone.kind = RowKind::Deleted;
        gone.cells.iter_mut().for_each(|c| c.after = None);
        let mut new = e;
        new.kind = RowKind::Created;
        new.cells.iter_mut().for_each(|c| c.before = None);
        out.push(gone);
        out.push(new);
    }
    out
}

/// A stable, order-free form: the test of "preview equals applied" compares these. A reused id
/// the card split into gone and new is one changed row again; cell texts as the card shows them.
pub fn fingerprint(
    diff: &[ElemDiff],
) -> Vec<(
    ElKey,
    RowKind,
    Vec<(String, Option<String>, Option<String>)>,
)> {
    let clean = |table: &str, col: &str, s: &Option<String>| {
        s.as_deref()
            .map(|t| ddc_model::unname_cell(table, col, &super::fmt::visible(t)).into_owned())
    };
    let mut merged: Vec<ElemDiff> = Vec::with_capacity(diff.len());
    for e in diff {
        let split = merged
            .last_mut()
            .filter(|p| e.kind == RowKind::Created && p.kind == RowKind::Deleted && p.key == e.key);
        if let Some(p) = split {
            p.kind = RowKind::Changed;
            for (c, n) in p.cells.iter_mut().zip(&e.cells) {
                c.after.clone_from(&n.after);
            }
        } else {
            merged.push(e.clone());
        }
    }
    let mut v: Vec<_> = merged
        .iter()
        .map(|e| {
            let mut c: Vec<_> = e
                .cells
                .iter()
                .map(|c| {
                    (
                        super::fmt::visible(&c.col),
                        clean(&e.key.0, &c.col, &c.before),
                        clean(&e.key.0, &c.col, &c.after),
                    )
                })
                .collect();
            c.sort();
            (e.key.clone(), e.kind, c)
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// Item attribution and labels. Returns the side-effect count: elements nobody announced.
pub fn attribute(diff: &mut [ElemDiff], st: &PlanState, ed: &Editor) -> usize {
    let rows = rows::rows(ed);
    let by_key: HashMap<(&'static str, i64), &query::Row> = rows
        .iter()
        .map(|r| ((rows::key_of(r).table(), r.id()), r))
        .collect();
    let mut creators: HashMap<ElKey, u32> = HashMap::new();
    for (id, steps) in &st.steps {
        for k in steps.iter().flat_map(exec::created_keys) {
            creators.insert(k, *id);
        }
    }
    let declaring = |key: &ElKey, not: Option<u32>| {
        st.steps
            .iter()
            .map(|s| s.0)
            .find(|id| Some(*id) != not && st.declared.get(id).is_some_and(|d| d.contains(key)))
    };
    let mut secondary = 0;
    for e in diff.iter_mut() {
        // both halves of a reused id: the new element is its creator's, the old one its remover's
        e.item = match (e.kind, creators.get(&e.key).copied()) {
            (RowKind::Created, Some(c)) => Some(c),
            (RowKind::Deleted, Some(c)) => declaring(&e.key, Some(c)),
            _ => declaring(&e.key, None),
        };
        let table = rows::ELEMENT_TABLES.iter().copied().find(|t| *t == e.key.0);
        let row = table.and_then(|t| by_key.get(&(t, e.key.1)));
        if let Some(r) = row {
            e.level = e.level.or(Some(r.level));
        }
        let name = row
            .map(|r| {
                if r.name.is_empty() {
                    r.ty.clone()
                } else {
                    r.name.clone()
                }
            })
            .unwrap_or_default();
        let id = e.key.1;
        e.label = super::fmt::text(&if name.is_empty() {
            format!("{} {id}", e.key.0)
        } else {
            format!("{} {id} · {name}", e.key.0)
        });
        if let Some(l) = super::apply_verify::type_row_label(&ed.model, &e.key) {
            e.label = l;
        }
        if e.item.is_none() && table.is_some() {
            secondary += 1;
        }
    }
    secondary
}

/// Whether the card counts this row. A shaft or a truss that is only worked out again after a
/// change elsewhere belongs to no item and is no change of its own.
pub fn on_card(e: &ElemDiff) -> bool {
    let main = rows::ELEMENT_TABLES.contains(&e.key.0.as_str());
    main || (counted(&e.key.0) && (e.item.is_some() || e.kind != RowKind::Changed))
}

/// `+created ~changed −deleted` over the elements of the card.
pub fn counts(diff: &[ElemDiff]) -> (usize, usize, usize) {
    let mut c = (0, 0, 0);
    for e in diff.iter().filter(|e| on_card(e)) {
        match e.kind {
            RowKind::Created => c.0 += 1,
            RowKind::Changed => c.1 += 1,
            RowKind::Deleted => c.2 += 1,
        }
    }
    c
}

/// A project-unit text for a length given in metres: the assign logic reads project units.
pub fn length_text(metres: f64, u: Units) -> String {
    match u {
        Units::Metric => format!("{}", (metres * 1_000_000.0).round() / 1000.0),
        Units::Imperial => format!("{}", metres / crate::units::INCH),
    }
}

/// Parameter types the JSON value of `add_param` names.
pub fn param_type(key: &str) -> Option<ParamType> {
    ParamType::ALL.iter().copied().find(|t| t.key() == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_category_may_be_named_by_its_table() {
        assert_eq!(type_cat("wall_type"), Some("wall"));
        assert_eq!(type_cat("member_type"), Some("beam"));
        assert_eq!(type_cat("slab_type"), Some("floor"));
        assert_eq!(type_cat("column"), Some("column"));
        assert_eq!(type_cat("nonsense_type"), None);
    }
    use ddc_model::{CellDiff, RowDiff};

    #[test]
    fn the_card_counts_every_kind_of_element_but_not_what_is_only_worked_out_again() {
        let row = |table: &str, kind, item| ElemDiff {
            key: (table.to_string(), 1),
            kind,
            item,
            level: None,
            label: String::new(),
            cells: vec![],
        };
        let d = [
            row("ramp", RowKind::Created, Some(1)),
            row("solid", RowKind::Created, Some(1)),
            row("grid", RowKind::Changed, Some(1)),
            row("brace", RowKind::Deleted, None),
            row("shaft", RowKind::Changed, None),
            row("wall", RowKind::Changed, None),
            row("wall_type", RowKind::Created, Some(1)),
        ];
        assert_eq!(counts(&d), (2, 2, 1));
    }

    #[test]
    fn a_value_reads_as_the_same_kind_with_either_decimal_mark() {
        let cases = [
            ("5", "int"),
            ("-3", "int"),
            ("1.5", "number"),
            ("1,5", "number"),
            ("-0,25", "number"),
            ("1e-3", "number"),
            ("1.5 m", "length"),
            ("1,5 m", "length"),
            ("yes", "yesno"),
            ("nan", "text"),
            ("inf", "text"),
            ("oak", "text"),
        ];
        for (v, kind) in cases {
            assert_eq!(param_kind(v, Units::Metric).0, kind, "{v}");
        }
    }

    #[test]
    fn block_of_fifty_reserves_runs_not_slots() {
        let mut st = PlanState::default();
        let firsts: Vec<u32> = (1..=50).map(|i| st.reserve_slots(ddc_gen::project::slots::TOTAL, i)).collect();
        assert!(st.slot_owner.runs() <= 50, "{} runs", st.slot_owner.runs());
        assert_eq!(st.slot_owner.slots(), 50 * ddc_gen::project::slots::TOTAL as u64);
        for (i, f) in firsts.iter().enumerate() {
            let t = ddc_gen::project::slots::TOTAL;
            assert_eq!(st.slot_owner.get(f), Some(&(i as u32 + 1)));
            assert_eq!(st.slot_owner.get(&(f + t - 1)), Some(&(i as u32 + 1)));
        }
        assert_eq!(st.slot_owner.get(&0), None);
        assert_eq!(st.slot_owner.get(&(st.next_slot + 1)), None);
        st.slot_owner.retain(|_, o| *o != 7);
        assert_eq!(st.slot_owner.runs(), 49);
    }

    #[test]
    fn audit_text_carries_title_and_capped_why() {
        assert_eq!(audit_text("", ""), None);
        assert_eq!(audit_text("T", "").as_deref(), Some("T"));
        assert_eq!(audit_text("T", "because").as_deref(), Some("T\nbecause"));
        let long = "x".repeat(ddc_ai::catalog::MAX_WHY_CHARS * 3);
        let t = audit_text("T", &long).unwrap();
        let why = t.split_once('\n').unwrap().1;
        assert_eq!(why.chars().filter(|c| *c == 'x').count(), ddc_ai::catalog::MAX_WHY_CHARS, "{why}");
        assert!(why.ends_with("chars cut]"), "{why}");
    }

    #[test]
    fn references_parse_and_print() {
        let r = ElRef::parse("door:55").unwrap();
        assert_eq!(r.id, IdOrNew::Id(55));
        assert_eq!(r.text(), "door:55");
        let n = ElRef::parse("wall:n7").unwrap();
        assert_eq!(n.slot(), Some(7));
        assert_eq!(n.text(), "wall:n7");
        assert!(ElRef::parse("door").is_err());
        assert!(ElRef::parse("door:x").is_err());
    }

    #[test]
    fn a_run_of_new_references_expands_where_lists_are_read() {
        let r = ElRef::parse_many("column:n2..n4").unwrap();
        let texts: Vec<String> = r.iter().map(ElRef::text).collect();
        assert_eq!(texts, ["column:n2", "column:n3", "column:n4"]);
        // a run of one is fine, and one reference is a list of one
        assert_eq!(ElRef::parse_many("beam:n1..n1").unwrap().len(), 1);
        assert_eq!(ElRef::parse_many("door:55").unwrap(), vec![ElRef::parse("door:55").unwrap()]);
        for bad in ["column:n4..n2", "door:5..9", "column:n1..x", "column:n1..n99999", "..n3"] {
            assert!(ElRef::parse_many(bad).is_err(), "{bad}");
        }
        // a single reference stays a single reference
        assert!(ElRef::parse("column:n1..n3").is_err());
    }

    #[test]
    fn type_references_name_a_table() {
        assert_eq!(type_table("door_type").unwrap(), "comp_type");
        assert_eq!(type_table("wall_type").unwrap(), "wall_type");
        assert!(type_table("door").is_err());
    }

    #[test]
    fn dependencies_come_from_slots() {
        let mut st = PlanState::default();
        let s0 = st.reserve_slots(2, 1);
        let op = PlanOp::Create {
            slot0: st.next_slot + 1,
            lib: vec![],
            items: vec![NewElem::Opening {
                wall: ElRef::new("wall", s0),
                along: 1.0,
                width: 0.9,
                height: 2.1,
                sill: 0.0,
                kind: "door".into(),
            }],
        };
        assert_eq!(st.depends_of(&op), vec![1]);
    }

    #[test]
    fn diff_groups_by_owner_and_takes_kind_from_the_own_row() {
        let cell = |c: &str| CellDiff {
            col: c.into(),
            before: None,
            after: Some("1".into()),
        };
        let d = ModelDiff {
            rows: vec![
                RowDiff {
                    table: "wall".into(),
                    rowid: 5,
                    kind: RowKind::Created,
                    owner: Some(("wall".into(), 5)),
                    cells: vec![cell("level")],
                },
                RowDiff {
                    table: "wall_qty".into(),
                    rowid: 9,
                    kind: RowKind::Created,
                    owner: Some(("wall".into(), 5)),
                    cells: vec![cell("volume")],
                },
            ],
            truncated: false,
        };
        let g = group_diff(&d);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].kind, RowKind::Created);
        assert_eq!(g[0].level, Some(1));
        assert_eq!(g[0].cells[1].col, "wall_qty.volume");
        assert_eq!(counts(&g), (1, 0, 0));
    }

    #[test]
    fn a_reused_id_reads_as_one_gone_and_one_new() {
        let mut st = PlanState::default();
        st.steps
            .push((1, vec![ModelStep::Edits(vec![Edit::Delete { table: "wall", id: 5 }])]));
        st.steps.push((
            2,
            vec![ModelStep::Walls {
                specs: vec![],
                expect: vec![5, 6],
            }],
        ));
        let reused = reused_ids(&st);
        assert!(reused.contains(&("wall".to_string(), 5)));

        let cell = CellDiff {
            col: "ax".into(),
            before: Some("1".into()),
            after: Some("2".into()),
        };
        let diff = vec![ElemDiff {
            key: ("wall".into(), 5),
            kind: RowKind::Changed,
            item: None,
            level: None,
            label: String::new(),
            cells: vec![cell],
        }];
        let got = split_reused(diff, &reused);
        assert_eq!(counts(&got), (1, 0, 1));
        assert_eq!(got[0].cells[0].after, None);
        assert_eq!(got[1].cells[0].before, None);
        // the card shows two rows, the change is still one
        let once = vec![ElemDiff {
            key: ("wall".into(), 5),
            kind: RowKind::Changed,
            item: None,
            level: None,
            label: String::new(),
            cells: vec![CellDiff {
                col: "ax".into(),
                before: Some("1".into()),
                after: Some("2".into()),
            }],
        }];
        assert_eq!(fingerprint(&got), fingerprint(&once));
    }

    #[test]
    fn the_receipt_counts_every_kind() {
        for t in rows::MORE_TABLES.into_iter().chain(rows::ELEMENT_TABLES) {
            let row = |id: i64, kind: RowKind| RowDiff {
                table: t.into(),
                rowid: id,
                kind,
                owner: Some((t.into(), id)),
                cells: vec![],
            };
            let diff = ModelDiff {
                rows: vec![row(1, RowKind::Changed), row(2, RowKind::Changed), row(3, RowKind::Deleted)],
                truncated: false,
            };
            let mut tally = ItemTally::new(&[]);
            tally.add(&diff);
            assert_eq!(tally.c, (0, 2, 1), "{t}");
        }
    }

    #[test]
    fn a_shaft_that_was_only_worked_out_again_is_not_changed() {
        let row = |table: &str, id: i64, shaft: i64, kind: RowKind, v: (Option<&str>, Option<&str>)| RowDiff {
            table: table.into(),
            rowid: id,
            kind,
            owner: Some(("shaft".into(), shaft)),
            cells: vec![CellDiff {
                col: "x".into(),
                before: v.0.map(Into::into),
                after: v.1.map(Into::into),
            }],
        };
        let diff = ModelDiff {
            rows: vec![
                row("shaft_cut", 1, 5, RowKind::Created, (None, Some("5.1"))),
                row("shaft_cut", 2, 2, RowKind::Changed, (Some("5.85"), Some("5.9"))),
                row(
                    "shaft_vertex",
                    6,
                    2,
                    RowKind::Changed,
                    (Some("15.849999999999966"), Some("15.849999999999964")),
                ),
                row("shaft_vertex", 7, 3, RowKind::Changed, (Some("1.85"), Some("3.725"))),
                row("shaft_cut", 3, 3, RowKind::Changed, (Some("0.3"), Some("0.38"))),
                row("shaft", 4, 4, RowKind::Changed, (Some("0"), Some("0.5"))),
            ],
            truncated: false,
        };
        let mut tally = ItemTally::new(&[]);
        tally.add(&diff);
        assert_eq!(tally.c, (0, 2, 0), "shafts 3 and 4 only");
        assert!(tally.seen.contains_key(&("shaft".to_string(), 5)), "still there");
    }

    #[test]
    fn a_new_item_reports_its_own_work_not_the_earlier_items() {
        let row = |id: i64, kind: RowKind| RowDiff {
            table: "wall".into(),
            rowid: id,
            kind,
            owner: Some(("wall".into(), id)),
            cells: vec![],
        };
        let mut st = PlanState::default();
        st.steps.push((
            1,
            vec![ModelStep::Walls {
                specs: vec![],
                expect: vec![5, 6],
            }],
        ));
        let steps = vec![ModelStep::Walls {
            specs: vec![],
            expect: vec![7],
        }];
        let diff = ModelDiff {
            rows: vec![
                row(5, RowKind::Created),
                row(7, RowKind::Created),
                row(1, RowKind::Deleted),
            ],
            truncated: false,
        };
        let touched = ddc_model::Changes {
            head: 0,
            all: false,
            rows: [("wall".to_string(), [1, 5, 6, 7].into_iter().collect())]
                .into_iter()
                .collect(),
        };
        // 7 is new; 5 was created earlier and edited now; 1 and the earlier 6 are deleted
        assert_eq!(item_counts(&st, &steps, &diff, &touched), (1, 1, 2));
    }

    #[test]
    fn lengths_become_project_units() {
        assert_eq!(length_text(0.9, Units::Metric), "900");
        let i: f64 = length_text(0.0254, Units::Imperial).parse().unwrap();
        assert!((i - 1.0).abs() < 1e-9);
    }

    /// The worker's `SetChecked`: marks only, nothing else of the plan moves.
    fn set_checked(st: &mut PlanState, list: Vec<(u32, bool)>) {
        for (id, on) in list {
            if let Some(i) = st.items.iter_mut().find(|i| i.id == id) {
                i.checked = on;
            }
        }
    }

    #[test]
    fn a_roof_naming_no_type_takes_the_flat_roof_type() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (mut slots, sets) = (HashMap::new(), Sets::default());
        let mut pick = |ed: &mut Editor| {
            let cx = CompileCx { ed, slots: &mut slots, sets: &sets, gens: &[], rules: &[], declared: HashSet::new(), skips: vec![] };
            roof_type_or_default(&cx, &None)
        };
        let add = |ed: &Editor, n: &str| {
            ed.model.sql().execute("INSERT INTO slab_type(name) VALUES(?1)", [n]).unwrap();
            ed.model.sql().last_insert_rowid()
        };
        let floor = add(&ed, "Gen Intermediate Slab 220");
        let first = pick(&mut ed).unwrap();
        assert!(first <= floor, "no flat roof type: the first slab type");
        let _pitched = add(&ed, "Gen Pitched Roof 300");
        let flat = add(&ed, "Gen Flat Roof RC MW 350");
        assert_eq!(pick(&mut ed).unwrap(), flat, "the flat roof, not the first type");
    }

    #[test]
    fn all_off_then_one_on_compiles_only_that_item() {
        use crate::ai::ui::logic::{toggle_all, toggled};
        let mut ed = Editor::new_in_memory().unwrap();
        let mut st = PlanState::default();
        for id in 1..=3u32 {
            let s = st.reserve_slots(1, id);
            let y = f64::from(id) * 4.0;
            let wall = NewElem::Wall {
                level: ed.level,
                a: (0.0, y),
                b: (6.0, y),
                bulge: 0.0,
                base_offset: 0.0,
                height: 3.0,
                wtype: None,
            };
            st.items.push(PlanItem {
                id,
                title: format!("item {id}"),
                why: String::new(),
                op: PlanOp::Create { slot0: s, items: vec![wall], lib: vec![] },
                checked: true,
                depends_on: vec![],
                actor: "ai".into(),
                conflict: None,
                sets: Default::default(),
            });
        }
        st.next_item = 3;
        let off = toggle_all(&st.items, false);
        set_checked(&mut st, off);
        let one = toggled(&st.items, 2);
        assert_eq!(one, vec![(2, true)]);
        set_checked(&mut st, one);
        replay(&mut st, &mut ed, &Sets::default(), &[], &[]).unwrap();
        let compiled: Vec<u32> = st.steps.iter().map(|s| s.0).collect();
        assert_eq!(compiled, vec![2], "Apply carries only the one checked item");
        assert!(!st.compiled(0).steps.is_empty());
        let on: Vec<u32> = st.items.iter().filter(|i| i.checked).map(|i| i.id).collect();
        assert_eq!(on, vec![2]);
        assert!(st.items.iter().all(|i| i.conflict.is_none()));
    }

    #[test]
    fn untyped_slab_in_a_new_model_compiles() {
        let mut ed = Editor::new_in_memory().unwrap();
        let mut st = PlanState::default();
        let s = st.reserve_slots(1, 1);
        let slab = NewElem::Slab {
            level: ed.level,
            stype: None,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)],
            holes: vec![],
        };
        st.items.push(PlanItem {
            id: 1,
            title: "floor".into(),
            why: String::new(),
            op: PlanOp::Create { slot0: s, items: vec![slab], lib: vec![] },
            checked: true,
            depends_on: vec![],
            actor: "ai".into(),
            conflict: None,
            sets: Default::default(),
        });
        st.next_item = 1;
        replay(&mut st, &mut ed, &Sets::default(), &[], &[]).unwrap();
        assert!(st.items.iter().all(|i| i.conflict.is_none()));
        assert!(!st.compiled(0).steps.is_empty());
    }
}

#[cfg(test)]
mod slot_id_tests {
    use super::with_slot_ids;
    use std::collections::HashMap;

    #[test]
    fn plan_slots_in_a_value_become_the_rows_they_made() {
        let slots: HashMap<u32, i64> = [(5, 41), (7, 43)].into_iter().collect();
        let ids = |t: &str| with_slot_ids(t, &|_, n| slots.get(&n).copied());
        assert_eq!(ids("wall:n5, wall:n7"), "wall:41, wall:43");
        assert_eq!(ids("wall:12, wall:n9"), "wall:12, wall:n9", "no such slot: as written");
        assert_eq!(ids("roof:n5"), "roof:41");
        assert_eq!(ids("none"), "none");
        assert_eq!(ids(":n5"), ":n5", "no category before it");
    }

    #[test]
    fn a_slot_is_read_only_as_the_kind_it_made() {
        let kinds = [(5, ("wall", 41)), (6, ("steel_conn", 1))];
        let row = |cat: &str, n: u32| kinds.iter().find(|k| k.0 == n && k.1 .0 == cat).map(|k| k.1 .1);
        assert_eq!(with_slot_ids("(steel_conn:n6), steel_conn:n5", &row), "(steel_conn:1), steel_conn:n5");
    }
}
