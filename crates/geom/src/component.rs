// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Parametric families, one statement per line:
//!
//! ```text
//! family Table
//! category furniture            # furniture generic casework plumbing lighting equipment air_terminal electrical
//! host none                     # none wall floor ceiling face
//! ifc IfcFurniture TABLE        # optional
//! param Width length type 1600mm
//! param LegH length type = Height - Top      # formula
//! param Material material type "Oak"
//! table Sizes cols(key DN length mm, D length mm, N int) rows(50, 165, 4; 80, 200, 8)  # see `table`
//! param D length type = lookup(Sizes, D, DN)  # also lookup_lower, lookup_upper, lookup_linear
//! ref Left x = -Width / 2       # reference plane
//! type "1600x800" Width=1600mm, Depth=800mm
//! extrude Top rect(Left, Front, Right, Back) z(LegH, Height) mat(Material) show(medium, fine, 3d)
//! revolve Bowl poly(0,0, 250mm,0, 250mm,180mm) axis(0, 0) angle(360deg)
//! revolve Ball poly(0,-20mm, 20mm,-20mm, 20mm,20mm, 0,20mm) axis(0, 50mm) dir(x)  # about a horizontal axis
//! extrude Arm rect(0, -8mm, 120mm, 8mm) z(80mm, 86mm) turn(Angle, 0, 0)  # turned in plan by a parameter
//! sweep Rail circle(0, 0, 15mm) path(0,0,0, 1m,0,0, 1m,1m,0)
//! sweep Grip circle(0, 0, 12mm) path(0,0,0, 60mm,0,80mm, 0,0,160mm) curve(spline)  # curve(arc), bulge(b, ..),
//!                               # coil(r, pitch, turns), twist(a), up(x, y, z), scale(s), end outline, closed
//! sweep Rod poly(R, 0, D/2, 0.45*P, D/2, 0.55*P, R, P) helix(P) z(0, L) core(R)  # see `sweep`: starts(2) left taper(1/16) runout(a, b) clear(c)
//! blend Leg rect(-30mm,-30mm,30mm,30mm) rect(-20mm,-20mm,20mm,20mm) z(0, LegH)
//! loft Horn egg(..) circle(0,0,r) path(0,0,0, 0,0,H) follow smooth(1|2|3)
//! revolve Hood poly(2m,0, 2m,3m) open axis(x,y,z, dx,dy,dz) thick(t) side(out|in|both) cap(first|last|both)
//! symbol rect(Left, Front, Right, Back) show(coarse, medium, fine, plan)
//! connector Waste pipe sanitary at(0, 100mm, 0) dir(0, 0, -1) size(50mm)
//! mesh Body data(eJx...) scale(Width / 900mm, 1, 1) mat("Oak") # mesh
//! feature Body data(eJx...)     # feature timeline
//! plant Crown part(foliage) form(Form) height(H) crown(W) trunk(D) clear(C) leaf(1) seed(Seed) mat(Leaves)
//!                               # tree: part(wood | foliage), form round oval conical columnar weeping palm vase spreading
//! ```
//!
//! `void` on a body subtracts its volume.

mod build;
pub mod outline;
#[cfg(test)]
mod outline_tests;
pub mod catalog;
pub mod classify;
pub mod ddcf;
#[cfg(test)]
mod ddcf_tests;
pub mod define;
#[cfg(test)]
mod define_tests;
pub mod doc;
pub mod adjust;
pub mod drag;
pub mod edges;
pub mod expr;
pub mod ext;
#[cfg(test)]
mod ext_tests;
pub mod facts;
pub mod flex;
pub mod from_feature;
pub mod from_mesh;
pub mod gen;
pub mod joint;
#[cfg(test)]
mod joint_tests;
#[cfg(test)]
mod gen_tests;
pub mod holes;
pub mod rules;
#[cfg(test)]
mod rules_tests;
pub mod kernel;
pub mod look;
pub mod meshbody;
pub mod name;
#[cfg(test)]
mod name_tests;
pub mod plant;
pub mod parts;
pub mod recipe;
pub mod repeat;
#[cfg(test)]
mod memo_tests;
#[cfg(test)]
mod repeat_tests;
#[cfg(test)]
mod recipe_tests;
pub mod repair;
#[cfg(test)]
mod repair_tests;
pub mod rig;
pub mod mate;
pub mod placed;
pub mod tol;
#[cfg(test)]
mod mate_tests;
pub mod letters;
mod smooth;
pub mod sweep;
#[cfg(test)]
mod sweep_tests;
#[cfg(test)]
mod helix_tests;
#[cfg(test)]
mod smooth_tests;
#[cfg(test)]
mod skin_tests;
#[cfg(test)]
mod edges_tests;
#[cfg(test)]
mod pattern_tests;
#[cfg(test)]
mod curved_tests;
pub mod source;
pub mod table;
#[cfg(test)]
mod table_tests;
#[cfg(test)]
mod tests;
pub mod thumb;
pub mod validate;
#[cfg(test)]
mod doc_diff_tests;
#[cfg(test)]
mod validate_tests;

use std::collections::{BTreeMap, HashMap};
use std::fmt;

pub(crate) use build::edged_prism;
pub use letters::SEMIBOLD;

/// Built-in library: families separated by a `---` line. One static for the crates that read it.
pub static LIBRARY: &str = include_str!("../../model/data/library.ddcf");
pub use build::{booleans_made, plant_of, plant_part, Axis3, Built, Exact, Fault, Frame, Lod, Motion, Outline, Part, HOST, NOT_CUT};
pub use build::{Base, BrepForm, CutTool, Cutter, Drilled};
use repeat::Repeat;
use expr::{Dim, Expr, ANGLE, AREA, LENGTH, NUMBER, Q, VOLUME};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Furniture,
    Generic,
    Casework,
    Plumbing,
    Lighting,
    Equipment,
    AirTerminal,
    Electrical,
    Door,
    Window,
    Stairs,
    Structural,
    PipeFitting,
    DuctFitting,
    Planting,
    Entourage,
    Vehicle,
}

impl Category {
    pub const ALL: [Category; 17] = [
        Category::Furniture,
        Category::Generic,
        Category::Casework,
        Category::Plumbing,
        Category::Lighting,
        Category::Equipment,
        Category::AirTerminal,
        Category::Electrical,
        Category::Door,
        Category::Window,
        Category::Stairs,
        Category::Structural,
        Category::PipeFitting,
        Category::DuctFitting,
        Category::Planting,
        Category::Entourage,
        Category::Vehicle,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Category::Furniture => "furniture",
            Category::Generic => "generic",
            Category::Casework => "casework",
            Category::Plumbing => "plumbing",
            Category::Lighting => "lighting",
            Category::Equipment => "equipment",
            Category::AirTerminal => "air_terminal",
            Category::Electrical => "electrical",
            Category::Door => "door",
            Category::Window => "window",
            Category::Stairs => "stairs",
            Category::Structural => "structural",
            Category::PipeFitting => "pipe_fitting",
            Category::DuctFitting => "duct_fitting",
            Category::Planting => "planting",
            Category::Entourage => "entourage",
            Category::Vehicle => "vehicle",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == s)
    }
    /// Default IFC class and PredefinedType.
    pub fn ifc(self) -> (&'static str, &'static str) {
        match self {
            Category::Furniture | Category::Casework => ("IfcFurniture", "NOTDEFINED"),
            Category::Generic => ("IfcBuildingElementProxy", "ELEMENT"),
            Category::Plumbing => ("IfcSanitaryTerminal", "NOTDEFINED"),
            Category::Lighting => ("IfcLightFixture", "NOTDEFINED"),
            Category::Equipment => ("IfcBuildingElementProxy", "NOTDEFINED"),
            Category::AirTerminal => ("IfcAirTerminal", "NOTDEFINED"),
            Category::Electrical => ("IfcOutlet", "NOTDEFINED"),
            Category::Door => ("IfcDoor", "DOOR"),
            Category::Window => ("IfcWindow", "WINDOW"),
            Category::Stairs => ("IfcStair", "NOTDEFINED"),
            Category::Structural => ("IfcMember", "NOTDEFINED"),
            Category::PipeFitting => ("IfcPipeFitting", "NOTDEFINED"),
            Category::DuctFitting => ("IfcDuctFitting", "NOTDEFINED"),
            Category::Planting | Category::Entourage | Category::Vehicle => {
                ("IfcBuildingElementProxy", "NOTDEFINED")
            }
        }
    }
}

/// Instance host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hosting {
    None,
    /// Along the wall axis; z is measured from the wall bottom.
    Wall,
    /// On the top of a slab.
    Floor,
    /// Under the ceiling soffit; the body extends down from the insertion point.
    Ceiling,
    /// On a face: wall, slab or ceiling.
    Face,
}

impl Hosting {
    pub fn name(self) -> &'static str {
        match self {
            Hosting::None => "none",
            Hosting::Wall => "wall",
            Hosting::Floor => "floor",
            Hosting::Ceiling => "ceiling",
            Hosting::Face => "face",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [
            Hosting::None,
            Hosting::Wall,
            Hosting::Floor,
            Hosting::Ceiling,
            Hosting::Face,
        ]
        .into_iter()
        .find(|h| h.name() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Length,
    Angle,
    Area,
    Volume,
    Number,
    Int,
    Bool,
    Material,
    Text,
    /// Type of the nested family: the value "Family:Type".
    FamilyType,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "length" => Kind::Length,
            "angle" => Kind::Angle,
            "area" => Kind::Area,
            "volume" => Kind::Volume,
            "number" => Kind::Number,
            "int" | "integer" => Kind::Int,
            "bool" | "yesno" => Kind::Bool,
            "material" => Kind::Material,
            "text" => Kind::Text,
            "familytype" | "family_type" => Kind::FamilyType,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Length => "length",
            Kind::Angle => "angle",
            Kind::Area => "area",
            Kind::Volume => "volume",
            Kind::Number => "number",
            Kind::Int => "int",
            Kind::Bool => "bool",
            Kind::Material => "material",
            Kind::Text => "text",
            Kind::FamilyType => "familytype",
        }
    }
    pub fn is_text(self) -> bool {
        matches!(self, Kind::Material | Kind::Text | Kind::FamilyType)
    }
    pub fn dim(self) -> Dim {
        match self {
            Kind::Length => LENGTH,
            Kind::Angle => ANGLE,
            Kind::Area => AREA,
            Kind::Volume => VOLUME,
            _ => NUMBER,
        }
    }
}

/// Parameter value: a number in SI or text.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f64),
    Text(String),
}

/// Value source: an expression of constants, or a string.
#[derive(Clone, Debug, PartialEq)]
pub enum Src {
    Expr(Expr),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub kind: Kind,
    /// true for an instance parameter, false for a type parameter.
    pub instance: bool,
    pub formula: Option<Expr>,
    pub default: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RefPlane {
    pub name: String,
    pub axis: Axis,
    pub at: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FamilyType {
    pub name: String,
    pub values: Vec<(String, Value)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Profile {
    /// x0, y0, x1, y1.
    Rect([Expr; 4]),
    /// cx, cy, r.
    Circle([Expr; 3]),
    Poly(Vec<[Expr; 2]>),
    /// An outline with arcs, curves, rounded corners or repeated points.
    Line(Vec<outline::Item<2>>),
    /// Formula outline and its values, see `smooth::Curve`.
    Curve(smooth::Curve, Vec<Expr>),
    /// cx, cy, outer r, inner r: an annulus (a pipe wall, a flange, a hollow torus).
    Ring([Expr; 4]),
    /// x0, y0, x1, y1, wall: a hollow rectangle (a duct, a casing, a frame).
    Frame([Expr; 5]),
    /// A line of text, extrude only.
    Letters(letters::Letters),
}

/// Solid statements; `Family::parse` routes exactly these to `solid`.
pub(crate) const SOLID_HEADS: &[&str] =
    &["extrude", "revolve", "sweep", "blend", "loft", "mesh", "feature", "plant"];

/// Core statement heads `Family::parse` accepts (besides `ext::STMTS`); any other head is
/// rejected before the match, so this list and the parser cannot diverge.
pub(crate) const HEADS: &[&str] = &[
    "family", "category", "host", "ifc", "table", "param", "ref", "type", "symbol", "limit", "ddcf",
    "version", "uid", "kind", "status", "connector", "extrude", "revolve", "sweep", "blend", "loft", "mesh",
    "feature", "plant", "source", "label", "license", "author", "provenance", "recipe", "work", "resource", "hole", "thread", "pattern", "rule",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Profile in the plane perpendicular to `dir` (z: (x, y); x: (y, z); y: (x, z)), from a to b.
    Extrude {
        profile: Profile,
        dir: Axis,
        range: [Expr; 2],
    },
    /// Profile (r, h) revolved through an angle about an axis along `dir`, h along the axis; the
    /// axis passes through `axis` given as in `Extrude` (z: (x, y); x: (y, z); y: (x, z)).
    Revolve {
        profile: Profile,
        axis: [Expr; 2],
        angle: Expr,
        dir: Axis,
        /// About any axis or as a sheet: built on the surface kernel instead.
        skin: Option<Box<Skin>>,
    },
    /// Profile (u, v) in the plane normal to the path; u is left, v is up; joints are mitred on the bisector.
    Sweep {
        profile: Profile,
        path: Vec<outline::Item<3>>,
        /// How the outline changes on the way.
        vary: sweep::Vary,
        /// `round(r)`: every corner of the path bent on an arc of this centre-line radius.
        bend: Option<Expr>,
        /// `edges(..)`: rounded or cut edges along the path (corners of the outline).
        edges: Option<edges::Edges>,
        /// Curved path, frame and changing section; `None` is the plain polyline sweep.
        more: Option<Box<SweepMore>>,
    },
    /// Linear loft between two profiles with the same vertex count; axes are as in `Extrude`.
    Blend {
        bottom: Profile,
        top: Profile,
        range: [Expr; 2],
        dir: Axis,
    },
    /// Smooth body through sections of one kind at growing heights; a rounded or hollow
    /// `extrude` is a loft of two equal sections.
    Loft {
        sections: Vec<Profile>,
        at: Vec<Expr>,
        dir: Axis,
        /// Cap edge radius: both ends, or first and last.
        round: Vec<Expr>,
        /// The cap edges are cut straight (a bevel of the `round` size) instead of rounded.
        chamfer: bool,
        /// Wall, then the floor when it differs: 0 leaves both ends open. Empty: a full body.
        shell: Vec<Expr>,
        /// Outlines of any kind, a guide, a degree or a sheet: built on the surface kernel instead.
        skin: Option<Box<Skin>>,
        /// `edges(..)`: rounded or cut edges chosen by rules, sizes cut down to fit.
        edges: Option<edges::Edges>,
    },
    /// Free-form mesh from the insertion point; `scale(sx, sy, sz)` (numbers, usually
    /// `Width / 900mm`) stretches it about the insertion point; `thick(t) side(out|in|both)`
    /// makes a sheet or shell of it along the vertex normals.
    Mesh {
        body: std::sync::Arc<meshbody::MeshBody>,
        scale: Option<[Expr; 3]>,
        thick: Option<Box<(Expr, Side)>>,
    },
    /// Parametric feature timeline (`feature <name> data(...)`), coordinates from the insertion
    /// point. A timeline parameter named like a family parameter takes that parameter's value,
    /// so types and instances with other values build other bodies.
    Feature {
        tl: std::sync::Arc<crate::feature::Timeline>,
    },
    /// Procedural plant organ (`plant <name> part(wood|foliage) form(..) height(..) crown(..)
    /// trunk(..) clear(..) leaf(..) seed(..)`): see `plant`. `form` is a name or a number
    /// (index in `plant::Form::NAMES`), so a parameter can choose the form.
    Plant {
        organ: plant::Organ,
        form: Expr,
        /// Height, crown width, trunk diameter, clear height.
        dims: [Expr; 4],
        leaf: Expr,
        seed: Expr,
    },
}

/// A loft or revolve on the exact surface kernel, tessellated by chord tolerance: a loft
/// through outlines of any kind (`smooth`, `path`), a revolve about any axis
/// (`axis(x, y, z, dx, dy, dz)`). Closed body, or with `thick(t)` a sheet offset
/// `side(out|in|both)`; out is away from the middle of the skin.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub form: SkinForm,
    pub open: bool,
    pub thick: Option<Expr>,
    pub side: Side,
    /// `cap(first|last|both)`: a thick skin closed at that end outline.
    pub cap: [bool; 2],
}

impl Skin {
    fn exprs(&self) -> Vec<&Expr> {
        let mut v: Vec<&Expr> = match &self.form {
            SkinForm::Loft { sections, at, guide, smooth, .. } => {
                let mut v: Vec<&Expr> = sections.iter().flat_map(|p| p.exprs()).collect();
                v.extend(at.iter().chain(guide.iter().flatten().flatten()).chain(smooth));
                v
            }
            SkinForm::Revolve { profile, axis, angle } => {
                let mut v = profile.exprs();
                v.extend(axis.iter().chain([angle]));
                v
            }
        };
        v.extend(&self.thick);
        v
    }
}

/// How the points of a sweep's `path` are joined: `curve(line|arc|spline)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PathCurve {
    /// Straight legs, mitred at the corners (or bent by `round`, or arcs by `bulge`).
    #[default]
    Line,
    /// Start, through, end, through, end ...: a circular arc through each three points.
    Arc,
    /// Smooth Catmull-Rom spline through every point.
    Spline,
}

/// Sweep clauses beyond outlines, path, bend and `Vary`: `curve`, `bulge`, `coil`, `up`, `closed`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SweepMore {
    pub curve: PathCurve,
    /// One bulge per path leg: tan(arc angle / 4), positive counter-clockwise seen from `up` (DXF).
    pub bulge: Vec<Expr>,
    /// `coil(r, pitch, turns[, cx, cy, z0])` instead of a path: about a vertical axis.
    pub coil: Vec<Expr>,
    /// Direction the section's v axis starts from (default +z).
    pub up: Option<[Expr; 3]>,
    /// The path is a loop: no caps, the last point joins the first.
    pub closed: bool,
    /// `round(r, whole)`: a bend takes a whole end leg of an open path, not half of it.
    pub whole: bool,
}

impl SweepMore {
    fn exprs(&self) -> Vec<&Expr> {
        self.bulge.iter().chain(&self.coil).chain(self.up.iter().flatten()).collect()
    }
}

/// Surface of a [`Skin`].
#[derive(Clone, Debug, PartialEq)]
pub enum SkinForm {
    /// Outlines placed at heights `at` along `dir`, or with their origins on the `guide` points;
    /// `smooth` is the degree across them (1 straight, 3 default); `follow` turns each outline
    /// square to the guide on a rotation-minimising frame.
    Loft { sections: Vec<Profile>, at: Vec<Expr>, guide: Option<Vec<[Expr; 3]>>, smooth: Option<Expr>, follow: bool },
    /// Profile (r, h) about `axis`: 2 values as in `Revolve`, or a point and a direction (6).
    Revolve { profile: Profile, axis: Vec<Expr>, angle: Expr },
}

/// Which way `thick(t)` offsets a skin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Out,
    In,
    Both,
}

/// Visibility: detail-level bits (1 coarse, 2 medium, 4 fine) and view bits (8 plan, 16 3d, 32 elev).
pub type Vis = u8;
/// Word after the kind in a `host` line (see [`Family::plumb`]).
pub const PLUMB: &str = " plumb";

/// Value text key of what the host reports (`host:thickness=0.2m`), added when an instance is read.
pub const HOST_KEY: &str = "host:";
/// In the note of a sweep whose bend radius was cut to fit; a new definition is refused on it.
pub const BEND_UNFIT: &str = "does not fit the legs of the path";

/// A length parameter of this name in a wall-hosted family takes the host wall's thickness.
pub const HOST_THICKNESS: &str = "HostThickness";

pub const COARSE: Vis = 1;
pub const MEDIUM: Vis = 2;
pub const FINE: Vis = 4;
pub const PLAN: Vis = 8;
pub const MODEL: Vis = 16;
pub const ELEV: Vis = 32;
const ALL_LOD: Vis = COARSE | MEDIUM | FINE;

#[derive(Clone, Debug, PartialEq)]
pub enum MatRef {
    Param(String),
    Literal(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    pub name: String,
    pub shape: Shape,
    pub void: bool,
    /// Bodies or groups a void cuts, `all`, and `wall` for the host wall. None: every body, or in
    /// a family on a wall the wall alone.
    pub cuts: Option<Vec<String>>,
    /// The body this one lies in on purpose (a bar in concrete, a bolt through a member): it may
    /// be hidden there; it is drawn and counted all the same.
    pub inside: Option<String>,
    /// `alt`: another level-of-detail picture of other solids; drawn, not counted in volume.
    pub alt: bool,
    pub material: Option<MatRef>,
    /// Colour of its own, `#RRGGBB` or a text parameter that holds one; none: the material's.
    pub color: Option<MatRef>,
    pub vis: Vis,
    /// Turns and repeats of the body; several clauses multiply (an array of arrays).
    pub pattern: Repeat,
}

/// Repeat clause of a solid; counts and steps are formulas.
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    /// `array(n, dx, dy, dz)`: n copies, each moved by the step.
    Array([Expr; 4]),
    /// `grid(nx, ny, dx, dy)`: nx × ny copies in plan.
    Grid([Expr; 4]),
    /// `polar(n, cx, cy, sweep[, x|y])`: n copies turned about the axis through (cx, cy);
    /// 360deg spreads them evenly, a smaller sweep puts the last copy at its end. The axis is
    /// vertical unless x or y is named; then (cx, cy) are the profile coordinates of an
    /// extrusion along that axis: (y, z) for x, (x, z) for y (a bolt circle of a pipe flange).
    Polar([Expr; 4], Axis),
    /// `turn(angle, cx, cy[, x|y])`: the one body turned counter-clockwise about the axis through
    /// (cx, cy), vertical unless named, so a parameter can swing a handle, a door leaf or a flap.
    Turn([Expr; 4], Axis),
    /// `move(dx, dy, dz)`.
    Move([Expr; 4]),
    /// `mirror(x|y|z, at)`: the part and its image across the plane; `flip` (false): the image only.
    Mirror([Expr; 4], Axis, bool),
    /// `along(n, x, y, z, ...)`: n copies of the part drawn at the origin, evenly spread over the
    /// length of the path, its ends included; each stands upright with its x along the path.
    Along([Expr; 4], Vec<outline::Item<3>>),
}

/// Most bodies a family may build once its patterns are expanded.
pub const MAX_BUILT: usize = 5000;

/// Most copies one solid may expand to.
pub const MAX_PATTERN: usize = 2000;

impl Pattern {
    pub fn exprs(&self) -> &[Expr; 4] {
        match self {
            Pattern::Array(a) | Pattern::Grid(a) | Pattern::Polar(a, _) | Pattern::Turn(a, _) => a,
            Pattern::Move(a) | Pattern::Mirror(a, _, _) | Pattern::Along(a, _) => a,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SymShape {
    Line([Expr; 4]),
    /// cx, cy, r, a0, a1 (counter-clockwise).
    Arc([Expr; 5]),
    Circle([Expr; 3]),
    Rect([Expr; 4]),
    /// Polyline; `true` means closed.
    Poly(Vec<[Expr; 2]>, bool),
    /// The same with arcs and curves between its points.
    Drawn(Vec<outline::Item<2>>, bool),
    /// Outline of a body drawn as a symbol: ellipse, rrect, ngon, ring, ...
    Outline(Profile),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub shape: SymShape,
    pub vis: Vis,
    /// Name a `visible` condition can hide it by (`symbol SwingB arc(...)`).
    pub name: Option<String>,
    pub pattern: Repeat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub name: String,
    pub category: Category,
    pub hosting: Hosting,
    /// `host <kind> plumb`: on a sloped roof an instance stands plumb unless it says otherwise.
    pub plumb: bool,
    /// IFC class and PredefinedType (by default derived from the category).
    pub ifc: (String, String),
    /// Size tables read by `lookup` in the formulas.
    pub tables: Vec<std::sync::Arc<table::Table>>,
    pub params: Vec<Param>,
    pub refs: Vec<RefPlane>,
    pub types: Vec<FamilyType>,
    pub solids: Vec<Solid>,
    pub symbols: Vec<Symbol>,
    pub connectors: Vec<Connector>,
    /// Family editor: plane sketch, conditions, visibility, nesting (schema 29).
    pub ext: ext::Ext,
    /// Allowed ranges of numeric parameters (`limit <param> <min|_> <max|_>`).
    pub limits: Vec<Limit>,
    /// Names people see: `label <name> "<shown name>"`, identifier first (see `name`).
    pub labels: Vec<(String, String)>,
    /// Where values come from (`source <param> ...`); empty: a family without sources.
    pub sources: Vec<source::ParamSource>,
    /// `status draft`: defined by a program, not yet promoted by a person.
    pub draft: bool,
    /// Format header: `ddcf`, `version`, `uid` (see `ddcf`).
    pub meta: ddcf::Meta,
    /// ddcf 3: how to build one unit of the family (works and resources, no prices).
    pub recipes: Vec<recipe::Recipe>,
    /// `hole` statements; each also has its void body in `solids`.
    pub holes: Vec<holes::HoleDef>,
    /// Nominal threads on bodies (rods, studs).
    pub body_threads: Vec<(String, holes::Thread)>,
    /// What must hold after every change.
    pub rules: Vec<rules::Rule>,
    /// Evaluation order: indices into `params` (k) and `refs` (params.len() + k).
    order: Vec<usize>,
}

/// Allowed range of a numeric parameter, SI values; `None` is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub param: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

fn joint_value_kind(k: joint::JointKind) -> Kind {
    match k {
        joint::JointKind::Hinge => Kind::Angle,
        joint::JointKind::Slide => Kind::Length,
    }
}

/// Start of the `FamilyError::Param` message for a value outside its `limit`.
pub const OUT_OF_RANGE: &str = "out of range";

#[derive(Clone, Debug, PartialEq)]
pub enum FamilyError {
    Parse { line: usize, msg: String },
    Cycle(Vec<String>),
    Param { name: String, msg: String },
    Geometry { solid: String, msg: String },
}

impl fmt::Display for FamilyError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FamilyError::Parse { line, msg } => write!(f, "line {line}: {msg}"),
            FamilyError::Cycle(p) => write!(f, "formula cycle: {}", p.join(" -> ")),
            FamilyError::Param { name, msg } => write!(f, "parameter {name}: {msg}"),
            FamilyError::Geometry { solid, msg } => write!(f, "{solid}: {msg}"),
        }
    }
}

impl std::error::Error for FamilyError {}

/// Evaluated values: numbers (with dimensions) and texts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    pub nums: HashMap<String, Q>,
    pub texts: HashMap<String, String>,
    /// Bodies and nested items hidden by visibility parameters.
    pub hidden: Vec<String>,
    /// Farthest a facet may stay off a round body, m; None: the level's own count of facets.
    pub sag: Option<f64>,
    /// Where the mates put nested parts: position and turn in plan.
    pub mated: HashMap<String, ([f64; 3], f64)>,
}

impl Resolved {
    pub fn num(&self, n: &str) -> Option<f64> {
        self.nums.get(n).map(|q| q.v)
    }

    /// What a formula reads under a name; a text key of a size table (`"Name`) comes as its code.
    pub fn quantity(&self, n: &str) -> Option<Q> {
        match n.strip_prefix('"') {
            Some(t) => self.texts.get(t).map(|t| expr::q(table::code(t), NUMBER)),
            None => self.nums.get(n).copied(),
        }
    }

    /// The material name a solid's reference stands for here.
    pub fn material_name(&self, m: &MatRef) -> String {
        match m {
            MatRef::Param(p) => self.texts.get(p).cloned().unwrap_or_default(),
            MatRef::Literal(t) => t.clone(),
        }
    }

    /// The colour a solid gives itself; an empty text parameter gives none.
    pub fn own_color(&self, s: &Solid) -> Result<Option<u32>, FamilyError> {
        let Some(m) = &s.color else { return Ok(None) };
        let t = self.material_name(m);
        if t.trim().is_empty() {
            return Ok(None);
        }
        rgb(&t).map(Some).map_err(|msg| FamilyError::Geometry { solid: s.name.clone(), msg })
    }
}

/// Way the medium takes through a connector, seen from the device: a diffuser's neck and a
/// radiator's flow are inlets, a grille's neck and a radiator's return are outlets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortSide {
    Inlet,
    Outlet,
}

impl PortSide {
    pub fn name(self) -> &'static str {
        match self {
            PortSide::Inlet => "inlet",
            PortSide::Outlet => "outlet",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [PortSide::Inlet, PortSide::Outlet].into_iter().find(|x| x.name() == s)
    }

    pub fn opposite(self) -> Self {
        match self {
            PortSide::Inlet => PortSide::Outlet,
            PortSide::Outlet => PortSide::Inlet,
        }
    }
}

/// Network connection: kind (pipe, duct, cable_tray, conduit), system (optional), side
/// (optional), point, outward direction, nominal size (DN as a length, or the duct width).
#[derive(Clone, Debug, PartialEq)]
pub struct Connector {
    pub name: String,
    pub domain: crate::mep::Domain,
    pub system: Option<crate::mep::SystemKind>,
    /// Which way the medium goes, None when the family does not say.
    pub side: Option<PortSide>,
    pub at: [Expr; 3],
    pub dir: [Expr; 3],
    /// Diameter, or the width of a rectangular duct or tray.
    pub size: Expr,
    /// Height of a rectangular connector: `size(w, h)`.
    pub height: Option<Expr>,
}

/// Evaluated connection in component coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub domain: crate::mep::Domain,
    pub system: Option<crate::mep::SystemKind>,
    pub side: Option<PortSide>,
    pub at: crate::math::V3,
    /// Unit outward vector.
    pub dir: crate::math::V3,
    /// Diameter, or the width of a rectangular connector.
    pub size: f64,
    /// Height of a rectangular connector; None: round.
    pub height: Option<f64>,
}

/// The refusal of an unknown statement head: the heads there are, and where `void` belongs.
fn unknown_statement(head: &str) -> String {
    if matches!(head, "void" | "cut" | "subtract" | "opening") {
        return format!(
            "unknown statement '{head}': a cut is a body with the word void, such as \
             extrude Cut void rect(-0.5m, 0m, 0.5m, 0.1m) z(0m, 2m)"
        );
    }
    let all: Vec<&str> = HEADS.iter().chain(ext::STMTS.iter()).copied().collect();
    format!("unknown statement '{head}'; statements: {}", all.join(", "))
}

fn connector(rest: &str) -> Result<Connector, String> {
    let it = items(rest)?;
    let usage =
        "connector <name> <pipe|duct|cable_tray|conduit> [system] [inlet|outlet] at(x,y,z) dir(dx,dy,dz) size(d) or size(w,h)";
    let Some((name, None)) = it.first().cloned() else {
        return Err(usage.into());
    };
    let (mut domain, mut system, mut at, mut dir, mut size) = (None, None, None, None, None);
    let mut height = None;
    let mut side = None;
    for (w, a) in &it[1..] {
        match (w.as_str(), a) {
            (w, None) => {
                if let Some(d) = crate::mep::Domain::parse(w) {
                    domain = Some(d);
                } else if let Some(s) = crate::mep::SystemKind::parse(w) {
                    system = Some(s);
                } else if let Some(s) = PortSide::parse(w) {
                    if side.replace(s).is_some() {
                        return Err(format!("connector {name}: give inlet or outlet once"));
                    }
                } else {
                    return Err(format!(
                        "unexpected '{w}': give one of {}, then if wanted inlet or outlet and a system: {}",
                        crate::mep::Domain::ALL.map(|d| d.name()).join(", "),
                        crate::mep::SystemKind::ALL.map(|k| k.name()).join(", "),
                    ));
                }
            }
            ("at", Some(a)) => at = Some(exprs::<3>("at", a)?),
            ("dir", Some(a)) => dir = Some(exprs::<3>("dir", a)?),
            ("size", Some(a)) => match split_top(a).as_slice() {
                [d] => size = Some(ex(d)?),
                [w, h] => (size, height) = (Some(ex(w)?), Some(ex(h)?)),
                v => return Err(format!("size() takes a diameter or width and height, got {} values", v.len())),
            },
            (o, Some(_)) => return Err(format!("unknown clause {o}(); use at, dir, size")),
        }
    }
    Ok(Connector {
        name,
        domain: domain.ok_or(usage)?,
        system,
        side,
        at: at.ok_or(usage)?,
        dir: dir.ok_or(usage)?,
        size: size.ok_or(usage)?,
        height,
    })
}

impl Family {
    /// Names of the solids drawn at each level of detail, coarse to fine.
    pub fn parts_by_level(&self) -> [(Lod, Vec<String>); 3] {
        [Lod::Coarse, Lod::Medium, Lod::Fine].map(|l| {
            let names = self.solids.iter().filter(|s| !s.void && s.vis & l.bit() != 0);
            (l, names.map(|s| s.name.clone()).collect())
        })
    }

    /// Whether the levels of detail differ in what they draw.
    pub fn has_levels(&self) -> bool {
        let p = self.parts_by_level();
        p[0].1 != p[1].1 || p[1].1 != p[2].1
    }

    /// Connections for the evaluated values. One in a group stands and turns with it; copies
    /// after the first are named `Name_2`, `Name_3`.
    pub fn ports(&self, r: &Resolved) -> Result<Vec<Port>, FamilyError> {
        let (own, mut out) = (Repeat::default(), vec![]);
        for (c, p) in self.connectors.iter().zip(self.ports_drawn(r)?) {
            let chain = self.ext.chain(&c.name, &own);
            if chain.is_empty() {
                out.push(p);
                continue;
            }
            if repeat::around(&self.ext.groups, &c.name).iter().any(|g| r.hidden.contains(&g.name)) {
                continue;
            }
            let o = self.ext.origin_at(r)?;
            let first = out.len();
            for env in chain.copies(r).map_err(|msg| FamilyError::Param { name: c.name.clone(), msg })? {
                for tf in build::placements(chain.patterns(), &env, &c.name)? {
                    let n = out.len() - first + 1;
                    out.push(Port {
                        name: if n == 1 { c.name.clone() } else { format!("{}_{n}", c.name) },
                        at: tf.p3(p.at + o) - o,
                        dir: tf.p3(p.dir) - tf.p3(crate::math::v3(0.0, 0.0, 0.0)),
                        ..p.clone()
                    });
                }
            }
        }
        Ok(out)
    }

    /// The connectors where their own coordinates put them.
    fn ports_drawn(&self, r: &Resolved) -> Result<Vec<Port>, FamilyError> {
        let env = |s: &str| r.nums.get(s).copied();
        self.connectors
            .iter()
            .map(|c| {
                let e = |x: &Expr| {
                    x.eval(&env).map(|q| q.v).map_err(|msg| FamilyError::Param {
                        name: c.name.clone(),
                        msg,
                    })
                };
                let o = self.ext.origin_at(r)?;
                let [ax, ay, az] = &c.at;
                let [dx, dy, dz] = &c.dir;
                let d = crate::math::v3(e(dx)?, e(dy)?, e(dz)?);
                if d.len().is_nan() || d.len() <= 0.0 {
                    return Err(FamilyError::Param {
                        name: c.name.clone(),
                        msg: "zero direction".into(),
                    });
                }
                Ok(Port {
                    name: c.name.clone(),
                    domain: c.domain,
                    system: c.system,
                    side: c.side,
                    at: crate::math::v3(e(ax)? - o.x, e(ay)? - o.y, e(az)? - o.z),
                    dir: d.normalized(),
                    size: e(&c.size)?,
                    height: c.height.as_ref().map(|x| e(x)).transpose()?,
                })
            })
            .collect()
    }
}

/// Splits `a, b(c, d), "e,f"` on top-level commas.
fn split_top(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quote) = (vec![], String::new(), 0i32, false);
    let mut prev = ',';
    for c in s.chars() {
        // a quote opens a string only at the start of a value: 6" means inches
        let opens = matches!(prev, ',' | '=' | '(');
        if !c.is_whitespace() {
            prev = c;
        }
        match c {
            '"' if quote || opens => quote = !quote,
            '(' if !quote => depth += 1,
            ')' if !quote => depth -= 1,
            ',' if !quote && depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.trim().is_empty() || !out.is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Words and `name(...)` calls of a line.
fn items(s: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let c: Vec<char> = s.chars().collect();
    let (mut i, mut out) = (0, vec![]);
    while i < c.len() {
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        if c[i] == '"' {
            let st = i;
            i += 1;
            while i < c.len() && c[i] != '"' {
                i += 1;
            }
            if i >= c.len() {
                return Err("unterminated string".into());
            }
            i += 1;
            out.push((c[st..i].iter().collect(), None));
            continue;
        }
        let st = i;
        while i < c.len() && !c[i].is_whitespace() && c[i] != '(' {
            i += 1;
        }
        let word: String = c[st..i].iter().collect();
        if i < c.len() && c[i] == '(' {
            let (a0, mut depth, mut quote, mut prev) = (i + 1, 0, false, '(');
            while i < c.len() {
                let opens = matches!(prev, ',' | '=' | '(');
                if !c[i].is_whitespace() {
                    prev = c[i];
                }
                match c[i] {
                    '"' if quote || opens => quote = !quote,
                    '(' if !quote => depth += 1,
                    ')' if !quote => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            if i >= c.len() {
                return Err(format!("unbalanced '(' after {word}"));
            }
            out.push((word, Some(c[a0..i].iter().collect())));
            i += 1;
        } else {
            out.push((word, None));
        }
    }
    Ok(out)
}

fn unquote(s: &str) -> Option<String> {
    let s = s.trim();
    (s.len() >= 2 && s.starts_with('"') && s.ends_with('"')).then(|| s[1..s.len() - 1].to_string())
}

fn ex(s: &str) -> Result<Expr, String> {
    expr::parse(s).map_err(|e| format!("'{s}' {e}"))
}

/// How an outline or clause is written: its values in order, lengths unless said.
pub fn signature(name: &str) -> Option<&'static str> {
    Some(match name {
        "rect" => "rect(x0, y0, x1, y1): two corners",
        "circle" => "circle(cx, cy, r): centre and radius",
        "ring" => "ring(cx, cy, R, r): centre, outer radius, inner radius",
        "frame" => "frame(x0, y0, x1, y1, wall): two corners and the wall",
        "letters" => "letters(\"text\", cx, cy, height[, width])",
        "line" => "line(x0, y0, x1, y1)",
        "arc" => "arc(cx, cy, r, from, to): from and to are angles",
        "at" => "at(x, y, z)",
        "dir" => "dir(x, y, z) or dir(x), dir(y), dir(z)",
        "z" => "z(bottom, top)",
        other => return smooth::Curve::parse(other).map(smooth::Curve::usage),
    })
}

fn exprs<const N: usize>(what: &str, a: &str) -> Result<[Expr; N], String> {
    let v = split_top(a);
    if v.len() != N {
        let how = signature(what).map(|s| format!("; write {s}")).unwrap_or_default();
        return Err(format!("{what}() takes {N} values, got {}{how}", v.len()));
    }
    let v: Vec<Expr> = v.iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
    v.try_into().map_err(|_| "arity".to_string())
}

fn profile(w: &str, a: &str) -> Result<Option<Profile>, String> {
    Ok(Some(match w {
        "rect" => Profile::Rect(exprs("rect", a)?),
        "circle" => Profile::Circle(exprs("circle", a)?),
        "ring" => Profile::Ring(exprs("ring", a)?),
        "frame" => Profile::Frame(exprs("frame", a)?),
        "letters" => Profile::Letters(letters::parse(a)?),
        "poly" => {
            let items = outline::parse::<2>("poly", &split_top(a))?;
            match outline::plain(&items) {
                Some(p) if p.len() < 2 => return Err("poly() needs at least 2 points (3 for an outline)".into()),
                Some(p) => Profile::Poly(p),
                None => Profile::Line(items),
            }
        }
        w => {
            let Some(c) = smooth::Curve::parse(w) else { return Ok(None) };
            let v = split_top(a);
            if v.len() != c.arity() {
                return Err(format!("use {}", c.usage()));
            }
            Profile::Curve(c, v.iter().map(|s| ex(s)).collect::<Result<_, _>>()?)
        }
    }))
}

fn vis(a: &str) -> Result<Vis, String> {
    let mut v = 0;
    for w in split_top(a) {
        v |= match w.as_str() {
            "coarse" => COARSE,
            "medium" => MEDIUM,
            "fine" => FINE,
            "plan" => PLAN,
            "3d" => MODEL,
            "elev" | "section" => ELEV,
            "all" => ALL_LOD | PLAN | MODEL | ELEV,
            _ => return Err(format!("unknown visibility '{w}'")),
        };
    }
    if v & ALL_LOD == 0 {
        v |= ALL_LOD;
    }
    if v & (PLAN | MODEL | ELEV) == 0 {
        v |= PLAN | MODEL | ELEV;
    }
    Ok(v)
}

/// First field and the rest: runs of blanks between fields are one separator.
fn split1(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.split_once(char::is_whitespace) {
        Some((a, b)) => (a, b.trim_start()),
        None => (s, ""),
    }
}

/// A trailing `x`, `y` or `z` names the turning axis when the clause has one of `lens` values;
/// otherwise the axis is vertical and every value is a formula.
fn axis_last(mut v: Vec<String>, lens: &[usize]) -> (Vec<String>, Axis) {
    if lens.contains(&v.len()) {
        if let Some(ax) = v.last().and_then(|w| axis(w).ok()) {
            v.pop();
            return (v, ax);
        }
    }
    (v, Axis::Z)
}

fn axis(s: &str) -> Result<Axis, String> {
    match s.trim() {
        "x" => Ok(Axis::X),
        "y" => Ok(Axis::Y),
        "z" => Ok(Axis::Z),
        o => Err(format!("axis must be x, y or z, got '{o}'")),
    }
}

/// Constant value (no parameter references), used in types and defaults.
fn constant(kind: Kind, src: &str) -> Result<Value, String> {
    if kind.is_text() {
        return unquote(src)
            .map(Value::Text)
            .ok_or_else(|| format!("expected a quoted string, got {src}"));
    }
    let e = ex(src)?;
    let v = e.eval(&|_| None)?;
    check_kind(kind, v).map(Value::Num)
}

fn check_kind(kind: Kind, v: Q) -> Result<f64, String> {
    if !expr::zero_fits(v, kind.dim()) {
        return Err(format!("expected {}, got {}", kind.name(), v.d));
    }
    Ok(match kind {
        Kind::Int => v.v.round(),
        Kind::Bool => (v.v != 0.0) as i32 as f64,
        _ => v.v,
    })
}

impl Family {
    /// Source of `param` for type `ty`: the type's own, else the family-wide one.
    pub fn source_of(&self, param: &str, ty: Option<&str>) -> Option<&source::Source> {
        let hit = |t: Option<&str>| {
            self.sources
                .iter()
                .find(|s| s.param == param && s.ty.as_deref() == t)
                .map(|s| &s.src)
        };
        ty.and_then(|t| hit(Some(t))).or_else(|| hit(None))
    }

    /// Dimension parameters (length, not a formula) without a source for every type: what the
    /// precise mode refuses.
    pub fn unsourced_dimensions(&self) -> Vec<String> {
        self.params
            .iter()
            .filter(|p| p.kind == Kind::Length && p.formula.is_none())
            .filter(|p| {
                self.source_of(&p.name, None).is_none()
                    && (self.types.is_empty()
                        || self.types.iter().any(|t| self.source_of(&p.name, Some(&t.name)).is_none()))
            })
            .map(|p| p.name.clone())
            .collect()
    }

    pub fn parse(text: &str) -> Result<Family, FamilyError> {
        Self::parse_at(text, false)
    }

    /// `nested`: a definition between `begin` and `end`, which takes the format of its parent.
    fn parse_at(text: &str, nested_in: bool) -> Result<Family, FamilyError> {
        let text = &*name::canon(text);
        let (body, nested) = ext::split_nested(text)?;
        let text = body.as_str();
        let mut f = Family {
            name: String::new(),
            category: Category::Generic,
            hosting: Hosting::None,
            plumb: false,
            ifc: (String::new(), String::new()),
            tables: vec![],
            params: vec![],
            refs: vec![],
            types: vec![],
            solids: vec![],
            symbols: vec![],
            connectors: vec![],
            ext: ext::Ext::default(),
            limits: vec![],
            labels: vec![],
            sources: vec![],
            draft: false,
            meta: ddcf::Meta::default(),
            recipes: vec![],
            holes: vec![],
            body_threads: vec![],
            rules: vec![],
            order: vec![],
        };
        for (ln, src) in nested {
            let c = Family::parse_at(&src, true).map_err(|e| FamilyError::Parse {
                line: ln,
                msg: format!("nested family: {e}"),
            })?;
            if f.ext.child(&c.name).is_some() {
                return Err(FamilyError::Parse {
                    line: ln,
                    msg: format!("duplicate nested family {}", c.name),
                });
            }
            f.ext.children.push(std::sync::Arc::new(c));
        }
        let mut raw_types: Vec<(usize, String, String)> = vec![];
        let mut raw_limits: Vec<(usize, String, String, String)> = vec![];
        let mut raw_sources: Vec<(usize, source::ParamSource)> = vec![];
        let mut label_at: Vec<usize> = vec![];
        let mut ifc = None;
        let mut raw_qty: Vec<(usize, usize)> = vec![];
        let mut raw_threads: Vec<(usize, String, holes::Thread)> = vec![];
        let mut hole_at: Vec<usize> = vec![];
        let mut raw_rules: Vec<(usize, rules::Rule)> = vec![];
        // the clauses of each body as written, by its place in `solids`
        let mut written: Vec<String> = vec![];
        // lines with an unclosed parenthesis continue onto the following ones
        let mut stmts: Vec<(usize, String)> = vec![];
        let mut open = 0i32;
        for (n, line) in text.lines().enumerate() {
            let line = &line[..comment_at(line)];
            if open > 0 {
                let last = stmts.last_mut().expect("open statement");
                last.1.push(' ');
                last.1.push_str(line.trim());
            } else if !line.trim().is_empty() {
                stmts.push((n + 1, line.trim().to_string()));
            }
            open += line.matches('(').count() as i32 - line.matches(')').count() as i32;
        }
        for (si, (ln, st)) in stmts.into_iter().enumerate() {
            let pe = |msg: String| FamilyError::Parse { line: ln, msg };
            let (head, rest) = st.split_once(char::is_whitespace).unwrap_or((&st, ""));
            let rest = rest.trim();
            if !HEADS.contains(&head) && !ext::STMTS.contains(&head) {
                return Err(pe(unknown_statement(head)));
            }
            match head {
                "family" => f.name = unquote(rest).unwrap_or_else(|| rest.to_string()),
                "category" => {
                    f.category = Category::parse(rest)
                        .ok_or_else(|| pe(format!("unknown category '{rest}'; one of {}", Category::ALL.map(|c| c.name()).join(", "))))?
                }
                "host" => {
                    let kind = rest.strip_suffix(PLUMB);
                    f.plumb = kind.is_some();
                    f.hosting = Hosting::parse(kind.unwrap_or(rest)).ok_or_else(|| {
                        pe(format!("unknown host '{rest}'; one of none, wall, floor, ceiling, face, and plumb after it"))
                    })?
                }
                "ifc" => {
                    let w: Vec<&str> = rest.split_whitespace().collect();
                    if w.is_empty() || w.len() > 2 {
                        return Err(pe("ifc <Class> [PREDEFINED]".into()));
                    }
                    ifc = Some((
                        w[0].to_string(),
                        w.get(1).unwrap_or(&"NOTDEFINED").to_string(),
                    ));
                }
                "table" => {
                    let t = table::parse(rest).map_err(pe)?;
                    if f.tables.iter().any(|x| x.name == t.name) {
                        return Err(pe(format!("duplicate table {}", t.name)));
                    }
                    f.tables.push(t);
                }
                "param" => {
                    let (name, r) = rest.split_once(char::is_whitespace).ok_or_else(|| {
                        pe("param <name> <kind> <type|instance> [value | = formula]".into())
                    })?;
                    let (kind, r2) = split1(r);
                    let kind =
                        Kind::parse(kind).ok_or_else(|| pe(format!("unknown kind '{kind}'; one of length, angle, area, volume, number, int, bool, material, text, familytype")))?;
                    let (scope, r3) = split1(r2);
                    let instance = match scope {
                        "type" => false,
                        "instance" => true,
                        o => return Err(pe(format!("scope must be type or instance, got '{o}'"))),
                    };
                    let tail = r3.trim();
                    let (formula, default) = if let Some(fx) = tail.strip_prefix('=') {
                        if kind.is_text() {
                            let t = ext::TextF::parse(fx.trim()).map_err(pe)?;
                            f.ext.text_formulas.push((name.to_string(), t));
                            (None, Value::Text(String::new()))
                        } else {
                            (Some(ex(fx.trim()).map_err(pe)?), Value::Num(0.0))
                        }
                    } else if tail.is_empty() {
                        let d = if kind.is_text() {
                            Value::Text(String::new())
                        } else {
                            Value::Num(0.0)
                        };
                        (None, d)
                    } else {
                        let fixed = constant(kind, tail).map_err(|m| {
                            // names with no `=` in front: a formula was meant
                            if !kind.is_text() && m.contains("unknown name") && ex(tail).is_ok() {
                                pe(format!("a formula starts with `=`: param {name} {} {scope} = {tail}", kind.name()))
                            } else {
                                pe(m)
                            }
                        })?;
                        (None, fixed)
                    };
                    if f.params.iter().any(|p| p.name == name) {
                        return Err(pe(format!("duplicate parameter {name}")));
                    }
                    f.params.push(Param {
                        name: name.to_string(),
                        kind,
                        instance,
                        formula,
                        default,
                    });
                }
                "ref" => {
                    let (n0, r1) = split1(rest);
                    let (n1, r2) = split1(r1);
                    let w = [n0, n1, r2];
                    if w.iter().any(|s| s.is_empty()) {
                        return Err(pe("ref <name> x|y|z [=] <expr>".into()));
                    }
                    let at = w[2].trim();
                    if let Some(g) = at.strip_prefix('~') {
                        f.ext
                            .free_ref(w[0], axis(w[1]).map_err(pe)?, g)
                            .map_err(pe)?;
                        continue;
                    }
                    let at = at.strip_prefix('=').unwrap_or(at);
                    f.refs.push(RefPlane {
                        name: w[0].to_string(),
                        axis: axis(w[1]).map_err(pe)?,
                        at: ex(at.trim()).map_err(pe)?,
                    });
                }
                "type" => {
                    let (name, body) = if let Some(r) = rest.strip_prefix('"') {
                        r.split_once('"')
                            .ok_or_else(|| pe("unterminated type name".into()))?
                    } else {
                        rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
                    };
                    if name.is_empty() {
                        return Err(pe("type \"<name>\" Key=value, ...".into()));
                    }
                    raw_types.push((ln, name.to_string(), body.trim().to_string()));
                }
                h if SOLID_HEADS.contains(&h) => {
                    f.solids.push(solid(head, rest).map_err(pe)?);
                    written.push(rest.to_string());
                }
                "symbol" => f.symbols.push(symbol(rest).map_err(pe)?),
                "hole" => {
                    let h = holes::parse(rest).map_err(pe)?;
                    hole_at.push(ln);
                    f.holes.push(h);
                }
                "thread" => {
                    let (target, t) = holes::parse_thread(rest).map_err(pe)?;
                    raw_threads.push((ln, target, t));
                }
                "pattern" => f.ext.groups.push(holes::pattern(rest).map_err(pe)?),
                "rule" => raw_rules.push((ln, rules::parse(rest).map_err(pe)?)),
                "limit" => {
                    let w: Vec<&str> = rest.split_whitespace().collect();
                    if w.len() != 3 {
                        return Err(pe("limit <param> <min | _> <max | _>".into()));
                    }
                    raw_limits.push((ln, w[0].into(), w[1].into(), w[2].into()));
                }
                "label" => {
                    let l = name::label(rest).map_err(pe)?;
                    if f.labels.iter().any(|x| x.0 == l.0) {
                        return Err(pe(format!("{} has two labels", l.0)));
                    }
                    label_at.push(ln);
                    f.labels.push(l);
                }
                "source" => raw_sources.push((ln, source::parse(rest).map_err(pe)?)),
                "ddcf" | "version" | "uid" | "kind" | "license" | "author" | "provenance" => {
                    ddcf::header(&mut f.meta, si, head, rest).map_err(pe)?
                }
                "recipe" | "work" | "resource" => {
                    if f.meta.format < 3 {
                        return Err(pe(format!("'{head}' needs the 'ddcf 3' header on the first line")));
                    }
                    let find = |f: &Family, v: &str| f.recipes.iter().position(|r| r.variant == v);
                    let unknown = |v: &str| pe(format!("{head} of unknown recipe '{v}'; write the recipe line first"));
                    if head == "recipe" {
                        let r = recipe::parse_recipe(rest).map_err(pe)?;
                        if find(&f, &r.variant).is_some() {
                            return Err(pe(format!("duplicate recipe '{}'", r.variant)));
                        }
                        ex(&r.qty_base).map_err(pe)?;
                        raw_qty.push((ln, f.recipes.len()));
                        f.recipes.push(r);
                    } else if head == "work" {
                        let (v, w) = recipe::parse_work(rest).map_err(pe)?;
                        let k = find(&f, &v).ok_or_else(|| unknown(&v))?;
                        if f.recipes[k].works.iter().any(|x| x.id == w.id) {
                            return Err(pe(format!("duplicate work {} in recipe '{v}'", w.id)));
                        }
                        f.recipes[k].works.push(w);
                    } else {
                        let (v, x) = recipe::parse_resource(rest).map_err(pe)?;
                        let k = find(&f, &v).ok_or_else(|| unknown(&v))?;
                        if f.recipes[k].resources.iter().any(|y| y.id == x.id) {
                            return Err(pe(format!("duplicate resource {} in recipe '{v}'", x.id)));
                        }
                        f.recipes[k].resources.push(x);
                    }
                }
                "status" => {
                    f.draft = match rest {
                        "draft" => true,
                        "released" => false,
                        o => return Err(pe(format!("status must be draft or released, not '{o}'"))),
                    }
                }
                "connector" => {
                    let c = connector(rest).map_err(pe)?;
                    if f.connectors.iter().any(|x| x.name == c.name) {
                        return Err(pe(format!("duplicate connector {}", c.name)));
                    }
                    f.connectors.push(c);
                }
                h if ext::STMTS.contains(&h) => f.ext.stmt(h, rest).map_err(pe)?,
                o => return Err(pe(format!("unknown statement '{o}'; one of {}", HEADS.join(", ")))),
            }
        }
        if f.name.is_empty() {
            return Err(FamilyError::Parse {
                line: 1,
                msg: "missing 'family <name>'".into(),
            });
        }
        let (c, p) = f.category.ifc();
        f.ifc = ifc.unwrap_or((c.into(), p.into()));
        for (ln, target, t) in raw_threads {
            let pe = |msg: String| FamilyError::Parse { line: ln, msg };
            let twice = || pe(format!("'{target}' has two threads"));
            if let Some(h) = f.holes.iter_mut().find(|h| h.name == target) {
                if h.thread.replace(t).is_some() {
                    return Err(twice());
                }
            } else if f.solids.iter().any(|s| s.name == target) {
                if f.body_threads.iter().any(|x| x.0 == target) {
                    return Err(twice());
                }
                let mut t = t;
                if t.real {
                    let Some(i) = f.solids.iter().position(|s| s.name == target) else { continue };
                    let made = holes::rod(written.get(i).map_or("", String::as_str), &t).map_err(&pe)?;
                    for (k, (head, rest)) in made.bodies.iter().enumerate() {
                        let s = solid(head, rest).map_err(&pe)?;
                        if k == 0 {
                            f.solids[i] = s;
                        } else {
                            f.solids.push(s);
                        }
                    }
                    if let Some(g) = &made.group {
                        f.ext.groups.push(repeat::group(g).map_err(&pe)?);
                    }
                    t.rod_r = Some(made.radius);
                }
                f.body_threads.push((target, t));
            } else {
                return Err(pe(format!("thread of unknown hole or body '{target}'")));
            }
        }
        // holes come after the bodies they cut
        for (h, ln) in f.holes.iter().zip(&hole_at) {
            let pe = |msg: String| FamilyError::Parse { line: *ln, msg };
            if f.solids.iter().any(|s| s.name == h.name) {
                return Err(pe(format!("'{}' is used twice", h.name)));
            }
            let s = h.void_solid().map_err(pe)?;
            f.solids.push(s);
        }
        let mut type_names = std::collections::HashSet::new();
        for (ln, name, body) in raw_types {
            let values = f
                .assignments(&body)
                .map_err(|msg| FamilyError::Parse { line: ln, msg })?;
            if values.iter().any(|(k, _)| k.starts_with(joint::KEY)) {
                return Err(FamilyError::Parse { line: ln, msg: "a type cannot set a joint position".into() });
            }
            if !type_names.insert(name.clone()) {
                return Err(FamilyError::Parse {
                    line: ln,
                    msg: format!("duplicate type {name}"),
                });
            }
            f.types.push(FamilyType { name, values });
        }
        for (ln, name, lo, hi) in raw_limits {
            let l = f
                .limit(&name, &lo, &hi)
                .map_err(|msg| FamilyError::Parse { line: ln, msg })?;
            f.limits.push(l);
        }
        for (ln, s) in raw_sources {
            let pe = |msg: String| FamilyError::Parse { line: ln, msg };
            if !f.params.iter().any(|p| p.name == s.param) {
                return Err(pe(format!("source of unknown parameter '{}'", s.param)));
            }
            if let Some(t) = &s.ty {
                if !f.types.iter().any(|x| &x.name == t) {
                    return Err(pe(format!("source of unknown type '{t}'")));
                }
            }
            if f.sources.iter().any(|x| x.param == s.param && x.ty == s.ty) {
                return Err(pe(format!("duplicate source {}", s.param)));
            }
            f.sources.push(s);
        }
        f.check_labels(&label_at)?;
        for (ln, k) in raw_qty {
            let mut vars = vec![];
            let e = ex(&f.recipes[k].qty_base).map_err(|msg| FamilyError::Parse { line: ln, msg })?;
            if e.loose_lookup() {
                return Err(FamilyError::Parse { line: ln, msg: expr::LOOSE_LOOKUP.into() });
            }
            e.vars(&mut vars);
            if let Some(v) = vars.iter().find(|v| f.param(v).is_none() && !f.refs.iter().any(|r| &r.name == *v)) {
                return Err(FamilyError::Parse {
                    line: ln,
                    msg: format!("qty_base of recipe '{}' uses unknown name '{v}'", f.recipes[k].variant),
                });
            }
        }
        f.bind_tables()?;
        for (ln, rule) in raw_rules {
            rule.check_names(&f).map_err(|msg| FamilyError::Parse { line: ln, msg })?;
            f.rules.push(rule);
        }
        f.order = f.dependency_order()?;
        f.check_names()?;
        f.ext.validate(&f)?;
        joint::validate(&f)?;
        if !nested_in && f.meta.format < ddcf::JOINT_FORMAT && f.has_joints() {
            return Err(FamilyError::Parse {
                line: 1,
                msg: format!("'joint' needs the 'ddcf {}' header on the first line", ddcf::JOINT_FORMAT),
            });
        }
        Ok(f)
    }

    /// Ties the lookups of parameter and plane formulas to the tables of the family.
    fn bind_tables(&mut self) -> Result<(), FamilyError> {
        let texts: Vec<(String, bool)> = self
            .params
            .iter()
            .filter(|p| p.kind.is_text())
            .map(|p| (p.name.clone(), self.ext.has_text_formula(&p.name)))
            .collect();
        let sc = table::Scope { tables: &self.tables, texts: &texts, late: false };
        let at = |name: &str, r: Result<(), String>| r.map_err(|msg| FamilyError::Param { name: name.into(), msg });
        for p in &mut self.params {
            if let Some(e) = &mut p.formula {
                at(&p.name, table::bind(e, &sc))?;
            }
        }
        for r in &mut self.refs {
            at(&r.name, table::bind(&mut r.at, &sc))?;
        }
        let sc = table::Scope { late: true, ..sc };
        for (n, t) in &mut self.ext.text_formulas {
            at(n, t.bind(&sc))?;
        }
        Ok(())
    }

    /// Whether the family needs the `ddcf 3` header: it carries a licence, author, provenance
    /// or a recipe.
    pub fn uses_v3(&self) -> bool {
        let m = &self.meta;
        m.license.is_some() || m.author.is_some() || m.provenance.is_some() || !self.recipes.is_empty()
    }

    /// `Key=value, Key=value` → values by parameter kind; formula parameters cannot be set.
    pub fn assignments(&self, body: &str) -> Result<Vec<(String, Value)>, String> {
        let mut out = vec![];
        for a in split_top(body) {
            if a.is_empty() {
                continue;
            }
            let (k, v) = a
                .split_once('=')
                .ok_or_else(|| format!("expected Key=value, got '{a}'"))?;
            let k = k.trim();
            if let Some(path) = k.strip_prefix(joint::KEY) {
                let kind = self.joint_kind(path).ok_or_else(|| format!("unknown joint {path}"))?;
                let x = constant(joint_value_kind(kind), v.trim().trim_matches('"')).map_err(|e| format!("{k}: {e}"))?;
                out.push((k.to_string(), x));
                continue;
            }
            if let Some(what) = k.strip_prefix(HOST_KEY) {
                // the host's thickness, taken only by a family that declares a settable length for it
                let p = self.param(HOST_THICKNESS).filter(|p| {
                    p.kind == Kind::Length && p.instance && p.formula.is_none() && !self.ext.has_text_formula(HOST_THICKNESS)
                });
                if let (Some(p), "thickness") = (p, what) {
                    let x = constant(p.kind, v.trim()).map_err(|e| format!("{k}: {e}"))?;
                    out.retain(|e: &(String, Value)| e.0 != HOST_THICKNESS);
                    out.push((HOST_THICKNESS.to_string(), x));
                }
                continue;
            }
            if let Some(nest) = k.strip_prefix(ext::NEST_KEY) {
                let to = constant(Kind::Text, v.trim()).map_err(|e| format!("{k}: {e}"))?;
                if let Value::Text(t) = &to {
                    self.ext.check_nest_swap(nest, t)?;
                }
                out.push((k.to_string(), to));
                continue;
            }
            let p = self
                .param_shown(k)
                .ok_or_else(|| format!("unknown parameter {k}"))?;
            if p.formula.is_some() || self.ext.has_text_formula(&p.name) {
                return Err(format!("{k} is a formula and cannot be set"));
            }
            out.push((
                p.name.clone(),
                constant(p.kind, v.trim()).map_err(|e| format!("{k}: {e}"))?,
            ));
        }
        Ok(out)
    }

    /// Value text that `assignments` reads back losslessly.
    pub fn assignments_text(&self, vals: &[(String, Value)]) -> String {
        vals.iter()
            .map(|(k, v)| {
                let s = match v {
                    Value::Text(t) => format!("\"{}\"", t.replace('"', "'")),
                    Value::Num(x) => {
                        let joint = k.strip_prefix(joint::KEY).and_then(|p| self.joint_kind(p)).map(joint_value_kind);
                        let d = joint.or_else(|| self.param(k).map(|p| p.kind)).map_or(NUMBER, |k| k.dim());
                        expr::literal(expr::q(*x, d))
                    }
                };
                format!("{k}={s}")
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn limit(&self, name: &str, lo: &str, hi: &str) -> Result<Limit, String> {
        let p = self
            .param(name)
            .ok_or_else(|| format!("limit: unknown parameter {name}"))?;
        if p.kind.is_text() {
            return Err(format!("limit: {name} is not numeric"));
        }
        if self.limits.iter().any(|l| l.param == name) {
            return Err(format!("duplicate limit of {name}"));
        }
        let bound = |s: &str| -> Result<Option<f64>, String> {
            if s == "_" {
                return Ok(None);
            }
            match constant(p.kind, s)? {
                Value::Num(v) => Ok(Some(v)),
                Value::Text(_) => Err(format!("limit: {name} bound must be a number")),
            }
        };
        let (min, max) = (bound(lo)?, bound(hi)?);
        if let (Some(a), Some(b)) = (min, max) {
            if a > b {
                return Err(format!("limit: {name} min is greater than max"));
            }
        }
        Ok(Limit {
            param: name.into(),
            min,
            max,
        })
    }

    /// Value outside the parameter's `limit`: the message names the range.
    pub fn check_limit(&self, name: &str, v: f64) -> Result<(), String> {
        let Some(l) = self.limits.iter().find(|l| l.param == name) else {
            return Ok(());
        };
        if l.min.is_some_and(|a| v < a) || l.max.is_some_and(|b| v > b) {
            let b = |x: Option<f64>| x.map_or("_".to_string(), |x| format!("{x}"));
            let near = l.min.filter(|a| v < *a).or(l.max).unwrap_or(v);
            return Err(format!(
                "{OUT_OF_RANGE}: {v} not in [{}, {}]; the nearest allowed is {near}",
                b(l.min),
                b(l.max)
            ));
        }
        Ok(())
    }

    pub fn param(&self, name: &str) -> Option<&Param> {
        self.params.iter().find(|p| p.name == name)
    }

    /// A parameter by its identifier or by the name people see.
    pub fn param_shown(&self, name: &str) -> Option<&Param> {
        self.param(name).or_else(|| self.param(&self.id_of(name)?))
    }

    /// The identifier a shown name stands for: a label, else the identifier made of the words.
    pub fn id_of(&self, name: &str) -> Option<String> {
        let t = name::shown(name).ok()?;
        match self.labels.iter().find(|l| l.1 == t) {
            Some(l) => Some(l.0.clone()),
            None => name::ident(&t).ok(),
        }
    }

    /// The name people see for a parameter, plane, body or connector.
    pub fn label<'a>(&'a self, id: &'a str) -> &'a str {
        self.labels.iter().find(|l| l.0 == id).map_or(id, |l| l.1.as_str())
    }

    /// Parameters, planes, bodies, symbols, connectors, nested parts and groups.
    pub fn item_names(&self) -> impl Iterator<Item = &str> {
        let own = self.params.iter().map(|p| p.name.as_str()).chain(self.refs.iter().map(|r| r.name.as_str()));
        let own = own.chain(self.ext.free_refs.iter().map(|r| r.name.as_str())).chain(self.ext.lines.iter().map(|l| l.name.as_str()));
        own.chain(self.solids.iter().map(|s| s.name.as_str()))
            .chain(self.symbols.iter().filter_map(|s| s.name.as_deref()))
            .chain(self.connectors.iter().map(|c| c.name.as_str()))
            .chain(self.ext.nests.iter().map(|n| n.name.as_str()))
            .chain(self.ext.groups.iter().map(|g| g.name.as_str()))
    }

    /// A shown name means one thing: no two items share it and none is called like another one.
    fn check_labels(&self, at: &[usize]) -> Result<(), FamilyError> {
        for (k, (id, text)) in self.labels.iter().enumerate() {
            let twin = self.labels[..k].iter().find(|l| l.1 == *text).map(|l| l.0.as_str());
            if let Some(other) = twin.or_else(|| self.item_names().find(|n| n == text && *n != id)) {
                return Err(FamilyError::Parse {
                    line: at.get(k).copied().unwrap_or(1),
                    msg: format!("the shown name '{text}' of {id} already means {other}"),
                });
            }
        }
        Ok(())
    }

    pub fn family_type(&self, name: &str) -> Option<&FamilyType> {
        let by = |t: &&FamilyType| t.name == name;
        self.types.iter().find(by).or_else(|| self.types.iter().find(|t| name::nfc(&t.name) == name::nfc(name)))
    }

    fn node_name(&self, k: usize) -> &str {
        if k < self.params.len() {
            &self.params[k].name
        } else {
            &self.refs[k - self.params.len()].name
        }
    }

    fn node_expr(&self, k: usize) -> Option<&Expr> {
        if k < self.params.len() {
            self.params[k].formula.as_ref()
        } else {
            Some(&self.refs[k - self.params.len()].at)
        }
    }

    /// Topological order of parameters and planes; a cycle is an error with its path.
    fn dependency_order(&self) -> Result<Vec<usize>, FamilyError> {
        let n = self.params.len() + self.refs.len();
        let mut ix: HashMap<&str, usize> = HashMap::new();
        for k in 0..n {
            if ix.insert(self.node_name(k), k).is_some() {
                return Err(FamilyError::Param {
                    name: self.node_name(k).into(),
                    msg: "name used twice".into(),
                });
            }
        }
        let deps: Vec<Vec<usize>> = (0..n)
            .map(|k| {
                let mut v = vec![];
                if let Some(e) = self.node_expr(k) {
                    e.vars(&mut v);
                }
                v.iter()
                    .filter_map(|s| ix.get(s.as_str()).copied())
                    .collect()
            })
            .collect();
        let (mut state, mut order, mut stack) = (vec![0u8; n], vec![], vec![]);
        fn visit(
            k: usize,
            deps: &[Vec<usize>],
            state: &mut [u8],
            order: &mut Vec<usize>,
            stack: &mut Vec<usize>,
        ) -> Result<(), Vec<usize>> {
            match state[k] {
                2 => return Ok(()),
                1 => {
                    let st = stack.iter().position(|&s| s == k).unwrap_or(0);
                    let mut p = stack[st..].to_vec();
                    p.push(k);
                    return Err(p);
                }
                _ => {}
            }
            state[k] = 1;
            stack.push(k);
            for &d in &deps[k] {
                visit(d, deps, state, order, stack)?;
            }
            stack.pop();
            state[k] = 2;
            order.push(k);
            Ok(())
        }
        for k in 0..n {
            visit(k, &deps, &mut state, &mut order, &mut stack).map_err(|p| {
                FamilyError::Cycle(p.iter().map(|&i| self.node_name(i).to_string()).collect())
            })?;
        }
        Ok(order)
    }

    /// Parameters and planes for a refusal, at most 30.
    fn known_names(&self) -> String {
        let all = self.params.iter().map(|p| p.name.as_str()).chain(self.refs.iter().map(|r| r.name.as_str()));
        all.take(30).collect::<Vec<_>>().join(", ")
    }

    /// Every name in formulas and geometry is a parameter or a plane.
    fn check_names(&self) -> Result<(), FamilyError> {
        let known = |s: &str| {
            self.param(s).is_some() || self.refs.iter().any(|r| r.name == s) || self.ext.defines(s)
        };
        // a copy number is known to its part and to what stands in its group
        let counted = |owner: &str, c: &repeat::Chain, own: Vec<String>| -> Result<Vec<String>, FamilyError> {
            let names: Vec<String> = c.counters().map(|x| x.0.clone()).chain(own).collect();
            for (k, n) in names.iter().enumerate() {
                if known(n) || names[..k].contains(n) {
                    return Err(FamilyError::Param {
                        name: owner.into(),
                        msg: format!("each({n}, ..): the name {n} is taken; give the copy number another name"),
                    });
                }
            }
            Ok(names)
        };
        let probe_in = |owner: &str, es: Vec<&Expr>, more: &[String]| -> Result<(), FamilyError> {
            let mut v = vec![];
            es.iter().for_each(|e| e.vars(&mut v));
            if es.iter().any(|e| e.loose_lookup()) {
                return Err(FamilyError::Param { name: owner.into(), msg: expr::LOOSE_LOOKUP.into() });
            }
            if let Some(bad) = v.iter().find(|s| !known(s) && !more.contains(s)) {
                let id = self.labels.iter().find(|l| l.1 == *bad).map(|l| format!("; write [{bad}] or {}", l.0));
                return Err(FamilyError::Param {
                    name: owner.into(),
                    msg: format!("unknown name '{bad}'{}; known: {}", id.unwrap_or_default(), self.known_names()),
                });
            }
            Ok(())
        };
        let probe = |owner: &str, es: Vec<&Expr>| probe_in(owner, es, &[]);
        for k in 0..self.params.len() + self.refs.len() {
            if let Some(e) = self.node_expr(k) {
                probe(self.node_name(k), vec![e])?;
            }
        }
        for s in &self.solids {
            probe_in(&s.name, s.exprs(), &counted(&s.name, &self.ext.chain(&s.name, &s.pattern), s.point_numbers())?)?;
            if let Some(MatRef::Param(m)) = &s.material {
                if !self.param(m).is_some_and(|p| p.kind.is_text()) {
                    return Err(FamilyError::Param {
                        name: s.name.clone(),
                        msg: format!("material '{m}' is not a material parameter: declare `param {m} material type \"<material>\"`, or name the material itself in quotes, mat(\"{m}\") (in a JSON definition: \"material\": \"{m}\" in place of \"mat\")"),
                    });
                }
            }
            if let Some(MatRef::Param(m)) = &s.color {
                if !self.param(m).is_some_and(|p| p.kind.is_text()) {
                    return Err(FamilyError::Param {
                        name: s.name.clone(),
                        msg: format!("color '{m}' is not #RRGGBB in quotes nor a text parameter"),
                    });
                }
            }
        }
        for s in &self.symbols {
            let chain = self.ext.chain(s.name.as_deref().unwrap_or(""), &s.pattern);
            probe_in("symbol", s.exprs(), &counted("symbol", &chain, s.point_numbers())?)?;
        }
        for g in &self.ext.groups {
            probe_in(&g.name, g.at.exprs().collect(), &counted(&g.name, &self.ext.chain(&g.name, &g.at), vec![])?)?;
        }
        for n in &self.ext.nests {
            counted(&n.name, &self.ext.chain(&n.name, &n.pattern), vec![])?;
        }
        for c in &self.connectors {
            probe(
                &c.name,
                c.at.iter().chain(&c.dir).chain([&c.size]).collect(),
            )?;
        }
        Ok(())
    }

    /// (body, reference plane) pairs: body coordinates given by a plane reference are locked.
    pub fn locks(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        for s in &self.solids {
            let mut v = vec![];
            for e in s.exprs() {
                if let Expr::Var(n) = e {
                    v.push(n.clone());
                }
            }
            let names = self.refs.iter().map(|r| &r.name);
            for r in names.chain(self.ext.free_refs.iter().map(|r| &r.name)) {
                if v.contains(r) && !out.contains(&(s.name.clone(), r.clone())) {
                    out.push((s.name.clone(), r.clone()));
                }
            }
        }
        out
    }

    /// Values: formula > instance (instance parameters only) > type > default.
    pub fn resolve(
        &self,
        type_values: &[(String, Value)],
        instance: &[(String, Value)],
    ) -> Result<Resolved, FamilyError> {
        let perr = |name: &str, msg: String| FamilyError::Param {
            name: name.into(),
            msg,
        };
        let mut swaps = vec![];
        let mut positions = vec![];
        for (k, v) in instance {
            if let Some(path) = k.strip_prefix(joint::KEY) {
                let Some(kind) = self.joint_kind(path) else { return Err(perr(k, "unknown joint".into())) };
                // a tool or a sheet may give it with its unit, as `45deg`
                let x = match v {
                    Value::Num(x) => Value::Num(*x),
                    Value::Text(t) => constant(joint_value_kind(kind), t).map_err(|m| perr(k, m))?,
                };
                let Value::Num(x) = x else { return Err(perr(k, "a joint position is a number".into())) };
                positions.push((path.to_string(), k.clone(), x));
                continue;
            }
            if let Some(nest) = k.strip_prefix(ext::NEST_KEY) {
                let Value::Text(t) = v else { return Err(perr(k, "a nested part swap is text".into())) };
                self.ext.check_nest_swap(nest, t).map_err(|m| perr(k, m))?;
                swaps.push((k.clone(), t.clone()));
                continue;
            }
            let p = self
                .param(k)
                .ok_or_else(|| perr(k, "unknown parameter".into()))?;
            if !p.instance {
                return Err(perr(k, "is a type parameter; set it on the type".into()));
            }
        }
        if let Some((k, _)) = instance
            .iter()
            .chain(type_values)
            .find(|(k, _)| self.ext.has_text_formula(k))
        {
            return Err(perr(k, "is a formula and cannot be set".into()));
        }
        let mut r = Resolved::default();
        for &k in &self.order {
            let name = self.node_name(k).to_string();
            let env = |s: &str| r.quantity(s);
            if k >= self.params.len() {
                let v = self.refs[k - self.params.len()]
                    .at
                    .eval(&env)
                    .map_err(|m| perr(&name, m))?;
                check_kind(Kind::Length, v).map_err(|m| perr(&name, m))?;
                r.nums.insert(name, expr::q(v.v, LENGTH));
                continue;
            }
            let p = &self.params[k];
            let given = instance
                .iter()
                .chain(type_values.iter())
                .find(|(n, _)| *n == p.name)
                .map(|x| x.1.clone());
            let val = match (&p.formula, given) {
                (Some(_), Some(_)) => {
                    return Err(perr(&name, "is a formula and cannot be set".into()))
                }
                (Some(e), None) => {
                    let v = e.eval(&env).map_err(|m| perr(&name, m))?;
                    Value::Num(check_kind(p.kind, v).map_err(|m| perr(&name, m))?)
                }
                (None, Some(v)) => v,
                (None, None) => p.default.clone(),
            };
            match (val, p.kind.is_text()) {
                (Value::Text(t), true) => {
                    r.texts.insert(name, t);
                }
                (Value::Num(x), false) => {
                    if !x.is_finite() {
                        return Err(perr(&name, "not finite".into()));
                    }
                    self.check_limit(&name, x).map_err(|m| perr(&name, m))?;
                    r.nums.insert(name, expr::q(x, p.kind.dim()));
                }
                _ => {
                    return Err(perr(
                        &name,
                        format!("value does not match kind {}", p.kind.name()),
                    ))
                }
            }
        }
        r.texts.extend(swaps);
        self.ext.finish(self, &mut r)?;
        if !positions.is_empty() {
            let motion = self.motion(&r)?;
            for (path, key, x) in positions {
                let Some(j) = motion.find(&path).map(|k| &motion.joints[k]) else {
                    return Err(perr(&key, "this joint is not movable here".into()));
                };
                if j.driven() {
                    return Err(perr(&key, "follows another joint and cannot be set".into()));
                }
                if !(x.is_finite() && x >= j.min - 1e-9 && x <= j.max + 1e-9) {
                    return Err(perr(&key, format!("{OUT_OF_RANGE}: the joint cannot reach this position")));
                }
                r.nums.insert(key, expr::q(x, joint_value_kind(j.kind).dim()));
            }
        }
        Ok(r)
    }

    /// Type values by name, plus a type check: the type exists in the definition.
    pub fn type_values(&self, ty: &str) -> Option<&[(String, Value)]> {
        self.family_type(ty).map(|t| t.values.as_slice())
    }
}

impl Profile {
    fn exprs(&self) -> Vec<&Expr> {
        match self {
            Profile::Rect(a) => a.iter().collect(),
            Profile::Circle(a) => a.iter().collect(),
            Profile::Poly(p) => p.iter().flatten().collect(),
            Profile::Line(i) => {
                let mut v = vec![];
                outline::exprs(i, &mut v);
                v
            }
            Profile::Curve(_, v) => v.iter().collect(),
            Profile::Ring(a) => a.iter().collect(),
            Profile::Frame(a) => a.iter().collect(),
            Profile::Letters(t) => t.exprs(),
        }
    }
}

impl Solid {
    fn exprs(&self) -> Vec<&Expr> {
        self.shape_exprs().into_iter().chain(self.pattern.exprs()).collect()
    }

    /// Copy numbers that only the points of an outline or path know.
    fn point_numbers(&self) -> Vec<String> {
        let mut out = vec![];
        let profiles: Vec<&Profile> = match &self.shape {
            Shape::Extrude { profile, .. } | Shape::Revolve { profile, .. } => vec![profile],
            Shape::Sweep { profile, path, vary, .. } => {
                outline::counters(path, &mut out);
                std::iter::once(profile).chain(&vary.more).collect()
            }
            Shape::Blend { bottom, top, .. } => vec![bottom, top],
            Shape::Loft { sections, .. } => sections.iter().collect(),
            _ => vec![],
        };
        for p in profiles {
            if let Profile::Line(i) = p {
                outline::counters(i, &mut out);
            }
        }
        // sections may count with the same letter
        out.sort();
        out.dedup();
        out
    }

    fn shape_exprs(&self) -> Vec<&Expr> {
        match &self.shape {
            Shape::Extrude { profile, range, .. } => {
                let mut v = profile.exprs();
                v.extend(range.iter());
                v
            }
            Shape::Revolve {
                profile,
                axis,
                angle,
                skin,
                ..
            } => {
                let mut v = profile.exprs();
                v.extend(axis.iter());
                v.push(angle);
                v.extend(skin.iter().flat_map(|k| k.exprs()));
                v
            }
            Shape::Sweep { profile, path, bend, vary, edges, more } => {
                let mut v = profile.exprs();
                vary.more.iter().for_each(|p| v.extend(p.exprs()));
                v.extend(vary.exprs());
                outline::exprs(path, &mut v);
                v.extend(bend);
                v.extend(edges.iter().flat_map(|e| e.exprs()));
                v.extend(more.iter().flat_map(|m| m.exprs()));
                v
            }
            Shape::Blend {
                bottom, top, range, ..
            } => {
                let mut v = bottom.exprs();
                v.extend(top.exprs());
                v.extend(range.iter());
                v
            }
            Shape::Loft { sections, at, round, shell, skin, edges, .. } => {
                let mut v: Vec<&Expr> = sections.iter().flat_map(|p| p.exprs()).collect();
                v.extend(at.iter().chain(round).chain(shell));
                v.extend(skin.iter().flat_map(|k| k.exprs()));
                v.extend(edges.iter().flat_map(|e| e.exprs()));
                v
            }
            Shape::Mesh { scale, thick, .. } => scale.iter().flatten().chain(thick.iter().map(|t| &t.0)).collect(),
            Shape::Feature { .. } => vec![],
            Shape::Plant { form, dims, leaf, seed, .. } => {
                let mut v: Vec<&Expr> = dims.iter().collect();
                v.extend([form, leaf, seed]);
                v
            }
        }
    }
}

impl Symbol {
    fn point_numbers(&self) -> Vec<String> {
        let mut out = vec![];
        if let SymShape::Drawn(i, _) = &self.shape {
            outline::counters(i, &mut out);
        }
        out
    }

    fn exprs(&self) -> Vec<&Expr> {
        let v: Vec<&Expr> = match &self.shape {
            SymShape::Line(a) | SymShape::Rect(a) => a.iter().collect(),
            SymShape::Arc(a) => a.iter().collect(),
            SymShape::Circle(a) => a.iter().collect(),
            SymShape::Poly(p, _) => p.iter().flatten().collect(),
            SymShape::Outline(p) => p.exprs(),
            SymShape::Drawn(i, _) => {
                let mut v = vec![];
                outline::exprs(i, &mut v);
                v
            }
        };
        v.into_iter().chain(self.pattern.exprs()).collect()
    }
}

fn solid(head: &str, rest: &str) -> Result<Solid, String> {
    let it = items(rest)?;
    let Some((name, None)) = it.first().cloned() else {
        return Err(format!("{head} <name> ..."));
    };
    let (mut profs, mut range, mut dir, mut ax, mut angle, mut path) =
        (vec![], None, Axis::Z, None, None, None);
    let (mut data, mut scale, mut tl) = (None, None, None);
    let (mut heights, mut round, mut shell) = (vec![], vec![], vec![]);
    let mut chamfer = false;
    let (mut smooth, mut thick, mut side, mut cap, mut open, mut ax6) = (None, None, Side::Out, [false, false], false, None);
    let mut edges: Option<edges::Edges> = None;
    let mut sw = SweepMore::default();
    let mut follow = false;
    let mut sided = false;
    let mut pl = PlantClauses::default();
    let mut color: Option<MatRef> = None;
    let (mut void, mut material, mut v) = (false, None, ALL_LOD | PLAN | MODEL | ELEV);
    let mut cuts: Option<Vec<String>> = None;
    let mut inside: Option<String> = None;
    let mut alt = false;
    let mut pattern = Repeat::default();
    let mut vary = sweep::Vary::default();
    let (mut turns, mut left): (Vec<(String, String)>, bool) = (vec![], false);
    for (w, a) in &it[1..] {
        match (w.as_str(), a) {
            ("upright", None) if head == "sweep" => vary.upright = true,
            ("left", None) if head == "sweep" => left = true,
            ("void", None) => void = true,
            ("alt", None) => alt = true,
            ("open", None) if matches!(head, "loft" | "revolve") => open = true,
            ("closed", None) if head == "sweep" => sw.closed = true,
            ("follow", None) if head == "loft" => follow = true,
            (w, Some(a)) => {
                if let Some(p) = profile(w, a)? {
                    profs.push(p);
                    continue;
                }
                match w {
                    "z" | "range" if head == "loft" => {
                        heights = split_top(a).iter().map(|s| ex(s)).collect::<Result<_, _>>()?
                    }
                    "round" | "chamfer" if matches!(head, "extrude" | "loft" | "sweep") => {
                        if head == "sweep" && w == "chamfer" {
                            return Err("a sweep has no chamfer: round(r) sets its bend radius".into());
                        }
                        if !round.is_empty() && chamfer != (w == "chamfer") {
                            return Err("give round(r) or chamfer(c) once: an edge is rounded or cut, not both".into());
                        }
                        chamfer = w == "chamfer";
                        let mut args = split_top(a);
                        if head == "sweep" && args.len() == 2 && args[1].trim() == "whole" {
                            sw.whole = true;
                            args.pop();
                        }
                        round = args.iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
                        if !(1..=2).contains(&round.len()) {
                            return Err(format!("use {w}(r) or {w}(first, last)"));
                        }
                    }
                    "edges" if matches!(head, "extrude" | "loft" | "sweep") => {
                        let e = edges::Edges::parse(&split_top(a), &ex)?;
                        if head == "sweep" && (e.along.is_some() || ((e.top || e.bottom) && !(e.top && e.bottom && e.side))) {
                            return Err("a sweep rounds the edges along its path only: edges(round, r) or edges(round, r, side, convex)".into());
                        }
                        edges = Some(e);
                    }
                    "shell" if matches!(head, "extrude" | "loft") => {
                        shell = split_top(a).iter().map(|s| ex(s)).collect::<Result<Vec<_>, _>>()?;
                        if shell.is_empty() || shell.len() > 2 {
                            return Err("shell(wall) leaves a floor as thick as the wall, shell(wall, floor) another one; floor 0 opens both ends".into());
                        }
                    }
                    "smooth" if head == "loft" => smooth = Some(ex(a)?),
                    "thick" if matches!(head, "loft" | "revolve" | "mesh") => thick = Some(ex(a)?),
                    "side" if matches!(head, "loft" | "revolve" | "mesh") => {
                        sided = true;
                        side = match a.trim() {
                            "out" => Side::Out,
                            "in" => Side::In,
                            "both" => Side::Both,
                            o => return Err(format!("side({o}): use side(out), side(in) or side(both)")),
                        }
                    }
                    "cap" if matches!(head, "loft" | "revolve") => {
                        cap = match a.trim() {
                            "first" => [true, false],
                            "last" => [false, true],
                            "both" => [true, true],
                            o => return Err(format!("cap({o}): use cap(first), cap(last) or cap(both)")),
                        }
                    }
                    "axis" if head == "revolve" && split_top(a).len() == 6 => ax6 = Some(exprs::<6>(w, a)?.to_vec()),
                    "z" | "range" => range = Some(exprs::<2>(w, a)?),
                    "dir" => dir = axis(a)?,
                    "axis" => ax = Some(exprs::<2>(w, a)?),
                    "angle" => angle = Some(ex(a)?),
                    "path" => {
                        let p = outline::parse::<3>("path", &split_top(a))?;
                        if outline::plain(&p).is_some_and(|p| p.len() < 2) {
                            return Err("path() needs at least 2 points".into());
                        }
                        path = Some(p);
                    }
                    "mat" => {
                        material = Some(match unquote(a) {
                            Some(t) => MatRef::Literal(t),
                            None => MatRef::Param(a.trim().to_string()),
                        })
                    }
                    "color" => {
                        color = Some(match unquote(a) {
                            Some(t) => {
                                rgb(&t)?;
                                MatRef::Literal(t)
                            }
                            None if name::is_ident(a.trim()) => MatRef::Param(a.trim().to_string()),
                            None => return Err(format!("color({}): \"#RRGGBB\" or a text parameter; without it a body has the colour of its mat()", a.trim())),
                        })
                    }
                    "show" => v = vis(a)?,
                    "cuts" => {
                        let names: Vec<String> = split_top(a).iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                        if names.is_empty() {
                            return Err("cuts() names the bodies this void cuts: cuts(Body, Lid), cuts(all), cuts(wall)".into());
                        }
                        cuts = Some(names);
                    }
                    "inside" if !a.trim().is_empty() => inside = Some(a.trim().to_string()),
                    w if pattern.clause(w, a)? => {}
                    "data" if head == "mesh" => {
                        data = Some(std::sync::Arc::new(meshbody::MeshBody::decode(a)?))
                    }
                    "data" if head == "feature" => {
                        tl = Some(std::sync::Arc::new(crate::feature::json::from_data(a)?))
                    }
                    "at" | "scale" if head == "sweep" => {
                        let v: Vec<Expr> = split_top(a).iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
                        if w == "at" {
                            vary.at = v;
                        } else {
                            vary.scale = v;
                        }
                    }
                    w if head == "sweep" && sweep::HELIX.contains(&w) => turns.push((w.to_string(), a.clone())),
                    "twist" if head == "sweep" => vary.twist = Some(ex(a)?),
                    "scale" if head == "mesh" => scale = Some(exprs::<3>(w, a)?),
                    "up" if head == "sweep" => sw.up = Some(exprs::<3>(w, a)?),
                    "bulge" if head == "sweep" => {
                        sw.bulge = split_top(a).iter().map(|s| ex(s)).collect::<Result<_, _>>()?
                    }
                    "coil" if head == "sweep" => {
                        sw.coil = split_top(a).iter().map(|s| ex(s)).collect::<Result<_, _>>()?;
                        if !matches!(sw.coil.len(), 3 | 6) {
                            return Err("coil(radius, pitch, turns[, cx, cy, z0])".into());
                        }
                    }
                    "curve" if head == "sweep" => {
                        sw.curve = match a.trim() {
                            "line" => PathCurve::Line,
                            "arc" => PathCurve::Arc,
                            "spline" => PathCurve::Spline,
                            o => return Err(format!("curve({o}): use curve(line), curve(arc) or curve(spline)")),
                        }
                    }
                    "part" | "form" | "height" | "crown" | "trunk" | "clear" | "leaf" | "seed"
                        if head == "plant" =>
                    {
                        pl.set(w, a)?
                    }
                    o => return Err(format!("unknown clause {o}(); one of rect, circle, ring, frame, poly, ellipse, superellipse, egg, rrect, ngon, letters (extrude), z, round, chamfer, edges and shell (extrude, loft), smooth, thick, side, cap (loft, revolve skins), dir, axis, angle, path, at, scale, twist, curve, bulge, coil, up, helix, core, starts, taper, runout, clear (sweep), mat, color, show, cuts (void), {}", repeat::WORDS.join(", "))),
                }
            }
            (o, None) => return Err(format!("unexpected '{o}'; the only bare words here are void, alt, open (loft, revolve), follow (loft) and, for a sweep, upright, closed and left")),
        }
    }
    if sided && thick.is_none() {
        return Err(format!("{head}: side(..) says where the thickness of a sheet goes: give thick(t)"));
    }
    if edges.is_some() && head != "sweep" && (!round.is_empty() || !shell.is_empty()) {
        return Err("edges(..) replaces round(), chamfer() and shell(): give one of them".into());
    }
    let need = match head {
        "loft" if profs.len() < 2 => return Err("loft needs at least 2 outlines: loft <name> egg(...) egg(...) z(0, h)".into()),
        "loft" => profs.len(),
        "blend" => 2,
        "mesh" | "feature" | "plant" => 0,
        "sweep" => profs.len().max(1),
        _ => 1,
    };
    if profs.len() != need {
        return Err(format!(
            "{head} needs {need} profile(s), got {}",
            profs.len()
        ));
    }
    let mut pr = profs.into_iter();
    let mut p = || pr.next().expect("profile");
    if follow && path.is_none() {
        return Err("follow turns the outlines along a loft's path(): give path(x,y,z per outline)".into());
    }
    let skin = open || thick.is_some() || cap != [false, false] || smooth.is_some() || ax6.is_some() || (head == "loft" && path.is_some());
    if skin && (!round.is_empty() || !shell.is_empty() || edges.is_some()) {
        return Err(format!("{head}: round(), chamfer(), edges() and shell() are for a loft of one outline kind; thick(t) makes a sheet"));
    }
    let shape = match head {
        "loft" if skin => {
            let sections: Vec<Profile> = (0..need).map(|_| p()).collect();
            let guide = match path.take() {
                Some(g) => Some(outline::plain(&g).ok_or_else(|| "a loft guide path() takes points only, no arcs or curves".to_string())?),
                None => None,
            };
            let form = SkinForm::Loft { sections: sections.clone(), at: heights.clone(), guide, smooth, follow };
            let skin = Some(Box::new(Skin { form, open, thick, side, cap }));
            Shape::Loft { sections, at: heights, dir, round, chamfer, shell, skin, edges: None }
        }
        "revolve" if skin => {
            let zero = || Expr::Num(expr::q(0.0, LENGTH));
            let two = ax.clone().unwrap_or_else(|| [zero(), zero()]);
            let axis = ax6.unwrap_or_else(|| two.to_vec());
            let angle = angle.take().unwrap_or(Expr::Num(expr::q(2.0 * std::f64::consts::PI, ANGLE)));
            let profile = p();
            let form = SkinForm::Revolve { profile: profile.clone(), axis, angle: angle.clone() };
            let skin = Some(Box::new(Skin { form, open, thick, side, cap }));
            Shape::Revolve { profile, axis: two, angle, dir, skin }
        }
        "loft" => {
            let sections: Vec<Profile> = (0..need).map(|_| p()).collect();
            if heights.len() != need {
                return Err(format!("loft needs one height per outline: z() has {}, outlines {need}", heights.len()));
            }
            Shape::Loft { sections, at: heights, dir, round, chamfer, shell, skin: None, edges }
        }
        "extrude" if !round.is_empty() || !shell.is_empty() || edges.is_some() => {
            let s = p();
            let at = range.ok_or("extrude needs z(a, b)")?.to_vec();
            Shape::Loft { sections: vec![s.clone(), s], at, dir, round, chamfer, shell, skin: None, edges }
        }
        "extrude" => Shape::Extrude {
            profile: p(),
            dir,
            range: range.ok_or("extrude needs z(a, b)")?,
        },
        "revolve" => Shape::Revolve {
            profile: p(),
            axis: ax.unwrap_or_else(|| {
                [
                    Expr::Num(expr::q(0.0, LENGTH)),
                    Expr::Num(expr::q(0.0, LENGTH)),
                ]
            }),
            angle: angle.unwrap_or(Expr::Num(expr::q(2.0 * std::f64::consts::PI, ANGLE))),
            dir,
            skin: None,
        },
        "mesh" => Shape::Mesh {
            body: data.ok_or("mesh needs data(...)")?,
            scale,
            thick: thick.take().map(|t| Box::new((t, side))),
        },
        "feature" => Shape::Feature {
            tl: tl.ok_or("feature needs data(...)")?,
        },
        "plant" => pl.finish()?,
        "sweep" if left || !turns.is_empty() => {
            let clash = need > 1 || path.is_some() || !round.is_empty() || vary != sweep::Vary::default() || sw != SweepMore::default() || edges.is_some();
            if clash && turns.iter().any(|c| c.0 == "helix") {
                return Err("a helix takes one outline and no path, at, scale, twist, upright or round, and no edges, curve, bulge, coil, up or closed".into());
            }
            let zero = || Expr::Num(expr::q(0.0, LENGTH));
            let hx = sweep::Helix::read(&turns, left, range, dir, ax.unwrap_or_else(|| [zero(), zero()]))?;
            Shape::Sweep { profile: p(), path: vec![], vary: sweep::Vary { helix: Some(Box::new(hx)), ..vary }, bend: None, edges: None, more: None }
        }
        "sweep" => {
            let profile = p();
            let vary = {
                vary.more = (1..need).map(|_| p()).collect();
                if !vary.at.is_empty() && vary.at.len() != need {
                    return Err(format!("at() gives one place from 0 to 1 for each outline: {need} outlines, {} places", vary.at.len()));
                }
                vary
            };
            let path = match (path, sw.coil.is_empty()) {
                (Some(_), false) => return Err("give path(...) or coil(...), not both".into()),
                (None, true) => return Err("sweep needs path(...), coil(radius, pitch, turns) or helix(pitch) z(from, to)".into()),
                (p, _) => p.unwrap_or_default(),
            };
            let bend = match round.as_slice() {
                [] => None,
                [r] => Some(r.clone()),
                _ => return Err("a sweep takes one bend radius: round(r), or round(r, whole) to bend over a whole end leg".into()),
            };
            if bend.is_some() && (sw.curve != PathCurve::Line || !sw.bulge.is_empty() || !sw.coil.is_empty()) {
                return Err("round(r) bends the corners of a straight path; a curve, bulge or coil has none".into());
            }
            if !sw.bulge.is_empty() && sw.curve != PathCurve::Line {
                return Err("bulge() arcs the legs of a straight path; leave out curve(arc|spline)".into());
            }
            if sw.closed && !sw.coil.is_empty() {
                return Err("a coil is not closed: leave out closed".into());
            }
            let more = (sw != SweepMore::default()).then(|| Box::new(sw));
            Shape::Sweep { profile, path, vary, bend, edges, more }
        }
        _ => Shape::Blend {
            bottom: p(),
            top: p(),
            range: range.ok_or("blend needs z(a, b)")?,
            dir,
        },
    };
    if cuts.is_some() && !void {
        return Err("cuts() belongs to a void body: add the word void".into());
    }
    if alt && void {
        return Err("a solid is either void or alt".into());
    }
    Ok(Solid {
        name,
        shape,
        void,
        cuts,
        inside,
        alt,
        material,
        color,
        vis: v,
        pattern,
    })
}

/// Where the comment of a line starts (its length without one): the first `#` outside quotes.
fn comment_at(line: &str) -> usize {
    let mut open = false;
    for (k, c) in line.char_indices() {
        match c {
            '"' => open = !open,
            '#' if !open => return k,
            _ => {}
        }
    }
    line.len()
}

/// A colour written `#RRGGBB`.
pub fn rgb(s: &str) -> Result<u32, String> {
    let hex = s.trim().strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    hex.and_then(|h| u32::from_str_radix(h, 16).ok())
        .ok_or_else(|| format!("colour '{s}' is not of the form #RRGGBB"))
}

/// Clauses of a `plant` solid.
#[derive(Default)]
struct PlantClauses {
    organ: Option<plant::Organ>,
    form: Option<Expr>,
    dims: [Option<Expr>; 4],
    leaf: Option<Expr>,
    seed: Option<Expr>,
}

impl PlantClauses {
    fn set(&mut self, w: &str, a: &str) -> Result<(), String> {
        match w {
            "part" => {
                self.organ = Some(plant::Organ::from_name(a).ok_or("part() is wood, foliage, shade, light or streak")?)
            }
            "form" => {
                self.form = Some(match plant::Form::from_name(a) {
                    Some(f) => Expr::Num(expr::q(f.code(), NUMBER)),
                    None => ex(a)?,
                })
            }
            "height" => self.dims[0] = Some(ex(a)?),
            "crown" => self.dims[1] = Some(ex(a)?),
            "trunk" => self.dims[2] = Some(ex(a)?),
            "clear" => self.dims[3] = Some(ex(a)?),
            "leaf" => self.leaf = Some(ex(a)?),
            _ => self.seed = Some(ex(a)?),
        }
        Ok(())
    }

    fn finish(self) -> Result<Shape, String> {
        let [h, c, t, k] = self.dims;
        Ok(Shape::Plant {
            organ: self.organ.ok_or("plant needs part(wood | foliage)")?,
            form: self.form.ok_or("plant needs form(...)")?,
            dims: [
                h.ok_or("plant needs height(...)")?,
                c.ok_or("plant needs crown(...)")?,
                t.ok_or("plant needs trunk(...)")?,
                k.unwrap_or(Expr::Num(expr::q(0.0, LENGTH))),
            ],
            leaf: self.leaf.unwrap_or(Expr::Num(expr::q(1.0, NUMBER))),
            seed: self.seed.unwrap_or(Expr::Num(expr::q(0.0, NUMBER))),
        })
    }
}

fn symbol(rest: &str) -> Result<Symbol, String> {
    let it = items(rest)?;
    let (mut shape, mut v, mut name) = (None, ALL_LOD | PLAN, None);
    let mut pattern = Repeat::default();
    for (k, (w, a)) in it.into_iter().enumerate() {
        let Some(a) = a else {
            if k == 0 && w.chars().next().is_some_and(name::starts) {
                name = Some(w);
                continue;
            }
            return Err(format!("unexpected '{w}'; a symbol may start with its name"));
        };
        let s = match w.as_str() {
            "line" => SymShape::Line(exprs("line", &a)?),
            "arc" => SymShape::Arc(exprs("arc", &a)?),
            "circle" => SymShape::Circle(exprs("circle", &a)?),
            "rect" => SymShape::Rect(exprs("rect", &a)?),
            "poly" | "loop" => {
                let items = outline::parse::<2>(&w, &split_top(&a))?;
                match outline::plain(&items) {
                    Some(p) if p.is_empty() => return Err(format!("{w}() needs groups of 2 values")),
                    Some(p) => SymShape::Poly(p, w == "loop"),
                    None => SymShape::Drawn(items, w == "loop"),
                }
            }
            "show" => {
                v = vis(&a)?;
                continue;
            }
            w if pattern.clause(w, &a)? => continue,
            w => match profile(w, &a)? {
                Some(p) => SymShape::Outline(p),
                None => return Err(format!("unknown symbol {w}(); one of line, arc, circle, rect, poly, loop, ellipse, rrect, superellipse, egg, ngon, ring, frame, show, {}", repeat::WORDS.join(", "))),
            },
        };
        shape = Some(s);
    }
    Ok(Symbol {
        shape: shape.ok_or("symbol needs line/arc/circle/rect/poly/loop")?,
        vis: v,
        name,
        pattern,
    })
}

/// Mesh cache key: identical values share one mesh.
pub fn cache_key(r: &Resolved) -> String {
    let mut m: BTreeMap<&str, String> = BTreeMap::new();
    for (k, v) in &r.nums {
        m.insert(k, format!("{:?}", v.v));
    }
    for (k, v) in &r.texts {
        m.insert(k, v.clone());
    }
    m.into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(";")
}

#[cfg(test)]
mod hole_speed {
    use super::*;

    /// Timing tier (tests/heavy.txt): families with 200 voids build within budget and well
    /// faster than with the plain splitter, into the same body.
    #[test]
    fn families_with_two_hundred_voids_build_within_budget() {
        let budget = if cfg!(debug_assertions) { 60.0 } else { 5.0 };
        let (mut report, mut fast, mut plain) = (vec![], 0.0, 0.0);
        // the ring's wall triangles take hundreds of points each, the plate's few
        for (n, def) in [
            ("ring", "family Ring\nextrude Body ring(0, 0, 210mm, 208mm) z(60mm, 840mm)\nextrude Lid circle(0, 0, 218mm) z(840mm, 850mm)\nextrude Holes void circle(0, 160mm, 9mm) z(200mm, 215mm) dir(x) polar(20, 0, 0) array(10, 0, 0, 63mm)\n"),
            ("plate", "family Plate\nextrude Body rect(0, 0, 2m, 1m) z(0, 5mm)\nextrude Holes void circle(50mm, 50mm, 10mm) z(0, 5mm) grid(20, 10, 90mm, 80mm)\n"),
        ] {
            let f = Family::parse(def).unwrap_or_else(|e| panic!("{n}: {e}"));
            let r = f.resolve(&[], &[]).unwrap();
            let mut timed = |flips: bool| {
                crate::csg2::LEGALIZE.with(|l| l.set(flips));
                let t = web_time::Instant::now();
                let b = f.build_shown(&r, Lod::Medium).unwrap_or_else(|e| panic!("{n}: {e}"));
                (t.elapsed().as_secs_f64(), b.mesh)
            };
            let (old_s, old) = timed(false);
            let (s, new) = timed(true);
            if n == "ring" {
                (fast, plain) = (s, old_s);
            }
            report.push(format!("{n}: {s:.2} s, plain {old_s:.2} s, {} triangles", new.triangles.len()));
            assert!(new.triangles.len() > 200 * 8, "{n}: voids not cut");
            assert!((new.volume() - old.volume()).abs() < 1e-12, "{n}: volume {} vs {}", new.volume(), old.volume());
            assert!(s < budget, "{report:?}");
        }
        assert!(1.4 * fast < plain, "{report:?}");
    }
}

#[cfg(test)]
mod limit_tests {
    #[test]
    fn a_value_out_of_range_names_the_nearest_allowed() {
        let f = super::Family::parse("family A\nparam W length type 3m\nlimit W 2m 5m\n").unwrap();
        assert!(f.check_limit("W", 1.0).unwrap_err().ends_with("the nearest allowed is 2"));
        assert!(f.check_limit("W", 9.0).unwrap_err().ends_with("the nearest allowed is 5"));
    }
}
