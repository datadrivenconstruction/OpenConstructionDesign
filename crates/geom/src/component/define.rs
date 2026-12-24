// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Typed family definition for programmatic authoring (an assistant or a script): parameters
//! with units and ranges, reference planes, constraints, forms from profiles. `define` lowers it
//! to the family text, parses it, builds every type and runs the flex check with the test
//! values; any failure is a `Rejection` whose path points into the definition and whose message
//! names the parameter, formula or constraint that broke. Lowered text always carries
//! `status draft`; a person promotes it with `promoted`.

use std::fmt;
use std::sync::Arc;

use super::flex::{self, Failure};
use super::name;
use super::table::Table;
use super::{Axis, Category, Family, FamilyError, Hosting, Kind, Lod, Value, OUT_OF_RANGE};

/// Literal: a number in the parameter's unit (SI when the unit is empty) or a text.
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    Num(f64),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParamDef {
    pub name: String,
    pub kind: Kind,
    pub instance: bool,
    /// Unit of `default`, `min`, `max` and test values: "mm", "m", "deg", ...
    pub unit: Option<String>,
    pub default: Option<Lit>,
    /// Expression over other parameters and planes; excludes `default`.
    pub formula: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RefAt {
    /// Plane fixed by an expression.
    Formula(String),
    /// Plane placed by the constraint sketch, starting near `guess` (a length literal).
    Free(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RefDef {
    pub name: String,
    pub axis: Axis,
    pub at: RefAt,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConsDef {
    /// b - a = value (a parameter name or a literal).
    Dim { value: String, a: String, b: String },
    Angle { value: String, a: String, b: String },
    Eq(Vec<String>),
    Align(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProfileDef {
    Rect([String; 4]),
    Circle([String; 3]),
    Poly(Vec<[String; 2]>),
    /// Outline by name: `ellipse(cx, cy, rx, ry)`, `rrect(x0, y0, x1, y1, r)`,
    /// `superellipse(cx, cy, rx, ry, n)`, `egg(cx, cy, width, length, k)`, and the hollow
    /// `ring(cx, cy, r_out, r_in)` and `frame(x0, y0, x1, y1, wall)`.
    Curve(String, Vec<String>),
    /// `poly` with arcs and curves: its arguments as in the text (`outline`).
    Line(Vec<String>),
    /// A line of text and cx, cy, height[, width] (`letters`).
    Letters(String, Vec<String>),
}

/// Named outlines a definition may use, with their value counts.
pub const CURVES: [(&str, usize); 7] =
    [("ngon", 4), ("ellipse", 4), ("rrect", 5), ("superellipse", 5), ("egg", 5), ("ring", 4), ("frame", 5)];

/// How the outline of a sweep changes on the way (`sweep::Vary`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VaryDef {
    pub more: Vec<ProfileDef>,
    pub at: Vec<String>,
    pub scale: Vec<String>,
    pub twist: Option<String>,
    pub upright: bool,
    /// Turns about an axis in place of a path.
    pub helix: Option<Box<HelixDef>>,
}

/// A helical sweep (`sweep::Helix`), formulas as text.
#[derive(Clone, Debug, PartialEq)]
pub struct HelixDef {
    pub pitch: String,
    pub z: [String; 2],
    pub core: Option<String>,
    pub starts: Option<String>,
    pub left: bool,
    pub taper: Option<String>,
    pub runout: Vec<String>,
    pub clear: Option<String>,
    pub dir: Axis,
    pub axis: [String; 2],
}

impl HelixDef {
    fn clauses(&self) -> String {
        let mut l = format!(" helix({}) z({})", self.pitch.trim(), flat(&self.z));
        for (w, v) in [("core", &self.core), ("starts", &self.starts), ("taper", &self.taper), ("clear", &self.clear)] {
            if let Some(v) = v {
                l.push_str(&format!(" {w}({})", v.trim()));
            }
        }
        if !self.runout.is_empty() {
            l.push_str(&format!(" runout({})", flat(&self.runout)));
        }
        if self.left {
            l.push_str(" left");
        }
        l.push_str(dir_clause(self.dir));
        if self.axis.iter().any(|a| a.trim() != "0") {
            l.push_str(&format!(" axis({})", flat(&self.axis)));
        }
        l
    }
    fn exprs(&self) -> impl Iterator<Item = &String> {
        let all = std::iter::once(&self.pitch).chain(&self.z).chain(&self.axis).chain(&self.runout);
        all.chain(&self.core).chain(&self.starts).chain(&self.taper).chain(&self.clear)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormShape {
    Extrude { profile: ProfileDef, dir: Axis, from: String, to: String },
    /// `dir`: the axis the profile turns about (z vertical; x or y for a pipe-axis body).
    Revolve { profile: ProfileDef, axis: [String; 2], angle: String, dir: Axis },
    /// `path`: coordinates, three for a point, and the items of `outline`; empty when
    /// `more.coil` gives the path.
    Sweep { profile: ProfileDef, path: Vec<String>, vary: VaryDef, more: SweepDef },
    Blend { bottom: ProfileDef, top: ProfileDef, from: String, to: String, dir: Axis },
    /// Outlines at heights along `dir`, joined in order.
    Loft { sections: Vec<ProfileDef>, at: Vec<String>, dir: Axis },
}

/// Sweep clauses beyond profile and path (formulas as text), see `component::SweepMore`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SweepDef {
    /// `line`, `arc` (start, through, end ... points) or `spline`.
    pub curve: Option<String>,
    /// One bulge per path leg, tan(arc angle / 4).
    pub bulge: Vec<String>,
    /// radius, pitch, turns[, cx, cy, z0].
    pub coil: Vec<String>,
    pub up: Option<[String; 3]>,
    pub closed: bool,
}

/// Exact-surface clauses of a loft or revolve (formulas as text), see `component::Skin`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SkinDef {
    /// Loft: degree across the outlines, 1..3.
    pub smooth: Option<String>,
    /// Loft: origin of each outline, instead of heights.
    pub guide: Vec<[String; 3]>,
    /// Revolve: point and direction of the axis (6 values), instead of `axis` [x, y].
    pub axis: Vec<String>,
    /// A sheet of this thickness instead of a closed body.
    pub thick: Option<String>,
    /// `out`, `in` or `both`.
    pub side: Option<String>,
    /// `first`, `last` or `both`: a thick sheet closed at that outline.
    pub cap: Option<String>,
    /// The outlines are open polylines (a sheet needs `thick`).
    pub open: bool,
    /// Loft: outlines turn square to the guide `path`.
    pub follow: bool,
}

impl SkinDef {
    fn text(&self) -> String {
        let mut s = String::new();
        if let Some(k) = &self.smooth {
            s.push_str(&format!(" smooth({})", k.trim()));
        }
        if !self.guide.is_empty() {
            s.push_str(&format!(" path({})", join(&self.guide)));
        }
        for (k, v) in [("thick", &self.thick), ("side", &self.side), ("cap", &self.cap)] {
            if let Some(v) = v {
                s.push_str(&format!(" {k}({})", v.trim()));
            }
        }
        if self.open {
            s.push_str(" open");
        }
        if self.follow {
            s.push_str(" follow");
        }
        s
    }

    fn exprs(&self) -> impl Iterator<Item = &str> {
        self.smooth.iter().chain(self.guide.iter().flatten()).chain(&self.axis).chain(&self.thick).map(|s| s.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormDef {
    pub name: String,
    pub shape: FormShape,
    pub void: bool,
    /// What a void cuts (`Solid::cuts`); empty: the rule of the host.
    pub cuts: Vec<String>,
    /// The body this one lies in on purpose (`Solid::inside`).
    pub inside: Option<String>,
    /// Material parameter name.
    pub material: Option<String>,
    /// Placement clauses as in the text (`repeat::WORDS`): `grid(2, 4, 100mm, 80mm)`, `mirror(x, 0)`.
    pub pattern: Option<String>,
    /// Levels of detail the part shows at (`coarse`, `medium`, `fine`); empty: all of them. A
    /// form shown only when coarse stands in for finer parts and is not counted in volume.
    pub detail: Vec<String>,
    /// Views the part shows in (`plan`, `3d`, `elev`); empty: all of them.
    pub views: Vec<String>,
    /// Condition over parameters; the part is shown only while it holds.
    pub visible: Option<String>,
    /// Turn in plan: angle, centre x, centre y (formulas).
    pub turn: Option<[String; 3]>,
    /// Literal material name, instead of a material parameter.
    pub look: Option<String>,
    /// Colour of its own: `#RRGGBB`, or the name of a text parameter that holds one.
    pub color: Option<String>,
    /// Axis of `turn`: z (in plan) unless x or y.
    pub turn_axis: Axis,
    /// Extrude and loft: rounded edges, `[r]` or `[first, last]`; sweep: `[r]`, the bend radius
    /// of every path corner.
    pub round: Vec<String>,
    /// Extrude and loft: hollow with this wall, open at the top (a basin, a bowl, a tray).
    /// `[wall]` or `[wall, floor]`, floor 0 for a tube.
    pub shell: Vec<String>,
    /// Extrude: edges of both ends cut straight by this much (a formula), a bevel.
    pub chamfer: Option<String>,
    /// Extrude, loft, sweep: the parts of `edges(..)`: round|chamfer, sizes, edge rules.
    pub edges: Vec<String>,
    /// Loft and revolve on the exact surface kernel: smooth, guide path, sheet thickness.
    pub skin: SkinDef,
}

/// Plan symbol: 2D lines drawn in plan views; a name lets `visible` hide it.
#[derive(Clone, Debug, PartialEq)]
pub struct SymDef {
    pub name: Option<String>,
    /// `line(x0, y0, x1, y1)`, `arc(cx, cy, r, a0, a1)`, `circle(cx, cy, r)`, `rect(x0, y0, x1, y1)`.
    pub shape: String,
    pub args: Vec<String>,
    /// Polyline points for `poly` (open) and `loop` (closed): two values each, or items of `outline`.
    pub points: Vec<String>,
    pub detail: Vec<String>,
    pub visible: Option<String>,
    /// Placement clauses as of a form.
    pub pattern: Option<String>,
}

/// Parts that turn, mirror and repeat together (`group` lines).
#[derive(Clone, Debug, PartialEq)]
pub struct GroupDef {
    pub name: String,
    /// Forms, nests, named symbols and other groups.
    pub parts: Vec<String>,
    /// Placement clauses: `turn(Open, Hinge, 0) mirror(x, 0)`.
    pub pattern: String,
    pub visible: Option<String>,
}

/// Symbol shapes with their value counts (0: a point list).
pub const SYMBOLS: [(&str, usize); 13] = [
    ("line", 4),
    ("arc", 5),
    ("circle", 3),
    ("rect", 4),
    ("poly", 0),
    ("loop", 0),
    ("ellipse", 4),
    ("rrect", 5),
    ("superellipse", 5),
    ("egg", 5),
    ("ngon", 4),
    ("ring", 4),
    ("frame", 5),
];

/// Network connection: kind pipe, duct, cable_tray or conduit; system and side optional.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnDef {
    pub name: String,
    pub kind: String,
    pub system: Option<String>,
    /// `inlet` or `outlet`.
    pub side: Option<String>,
    pub at: [String; 3],
    pub dir: [String; 3],
    /// Nominal size: DN as a length, or the duct width.
    pub size: String,
    /// Height of a rectangular duct or tray connector.
    pub height: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeDef {
    pub name: String,
    pub values: Vec<(String, Lit)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FamilyDef {
    pub name: String,
    pub category: Category,
    pub hosting: Hosting,
    /// Size tables the formulas read with `lookup`.
    pub tables: Vec<Arc<Table>>,
    pub params: Vec<ParamDef>,
    pub refs: Vec<RefDef>,
    pub constraints: Vec<ConsDef>,
    pub forms: Vec<FormDef>,
    pub types: Vec<TypeDef>,
    /// Test values for the flex check, on top of the first type.
    pub tests: Vec<Vec<(String, Lit)>>,
    pub connectors: Vec<ConnDef>,
    /// IFC class and optional PredefinedType, `IfcPipeFitting` or `IfcPipeFitting JUNCTION`.
    pub ifc: Option<String>,
    pub symbols: Vec<SymDef>,
    /// Nested definitions, lowered as `begin … end` blocks; paths inside are `/families/<i>/…`.
    pub families: Vec<FamilyDef>,
    /// Placed nested families (`nest` lines).
    pub nests: Vec<NestDef>,
    pub groups: Vec<GroupDef>,
    /// Mates, tolerances and frames as (statement, path).
    pub workshop: Vec<(String, String)>,
    /// Names people read, by identifier (`label` lines).
    pub labels: Vec<(String, String)>,
    /// `joint` statements without the word `joint` (see `component::joint`).
    pub joints: Vec<String>,
    /// `rule` statements, each without the word.
    pub rules: Vec<String>,
}

/// What a nest places: a nested family (and optional type), or the type a familytype
/// parameter holds.
#[derive(Clone, Debug, PartialEq)]
pub enum NestOf {
    Family { family: String, ty: Option<String> },
    Param(String),
}

/// `nest <name> <Family> type(T) | of(Param) at(x, y, z) rot(a) set(K = expr, ...)`.
#[derive(Clone, Debug, PartialEq)]
pub struct NestDef {
    pub name: String,
    pub of: NestOf,
    pub at: [String; 3],
    pub rot: Option<String>,
    /// Nested parameter and its expression over the parent's names; a text literal is quoted.
    pub set: Vec<(String, String)>,
    /// Placement clauses as of a form, after `at` and `rot`.
    pub pattern: Option<String>,
}

/// Refusal a program can act on: JSON-pointer-like path into the definition, stable code,
/// message naming what broke; `test` is the index of the test values that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Rejection {
    pub path: String,
    pub code: &'static str,
    pub msg: String,
    pub test: Option<usize>,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.test {
            Some(t) => write!(f, "{} [{}] test {t}: {}", self.path, self.code, self.msg),
            None => write!(f, "{} [{}]: {}", self.path, self.code, self.msg),
        }
    }
}

impl std::error::Error for Rejection {}

fn rej(path: impl Into<String>, code: &'static str, msg: impl Into<String>) -> Rejection {
    Rejection {
        path: path.into(),
        code,
        msg: msg.into(),
        test: None,
    }
}

/// A refusal of nested definition `i`, its path moved under `/families/<i>`.
fn nested(i: usize, mut r: Rejection) -> Rejection {
    r.path = format!("/families/{i}{}", r.path);
    r
}

/// Where a parameter's sweep first breaks (`None`: the whole range builds).
#[derive(Clone, Debug, PartialEq)]
pub struct SweepRow {
    pub param: String,
    pub from: f64,
    pub to: f64,
    pub breaks_at: Option<(f64, String)>,
}

#[derive(Clone, Debug)]
pub struct Accepted {
    pub text: String,
    pub family: Family,
    pub sweeps: Vec<SweepRow>,
    /// What the build changed to make the bodies fit (an edge size cut down), "body: message".
    pub notes: Vec<String>,
}

/// Steps of the range sweep per limited parameter.
pub const SWEEP_STEPS: usize = 16;

fn ident(s: &str) -> bool {
    name::is_ident(s) && matches!(name::nfc(s), std::borrow::Cow::Borrowed(_))
}

/// One-line source: no line breaks or comments that would change the lowered text.
fn line_safe(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains(['\n', '\r', '#'])
}

fn num(v: f64) -> String {
    format!("{v}")
}

fn num_lit(v: f64, unit: &Option<String>) -> String {
    format!("{}{}", num(v), unit.as_deref().unwrap_or(""))
}

impl FamilyDef {
    fn param(&self, name: &str) -> Option<&ParamDef> {
        self.params.iter().find(|p| p.name == name)
    }

    /// Literal of a value for parameter `p` in family text.
    fn lit(&self, p: &ParamDef, v: &Lit) -> Result<String, String> {
        match (v, p.kind.is_text()) {
            (Lit::Num(x), false) if x.is_finite() => Ok(num_lit(*x, &p.unit)),
            (Lit::Text(t), true) if !t.contains(['"', '\n', '\r']) => Ok(format!("\"{t}\"")),
            _ => Err(format!(
                "parameter {}: value does not match kind {}",
                p.name,
                p.kind.name()
            )),
        }
    }

    fn assignments(&self, path: &str, vals: &[(String, Lit)]) -> Result<String, Rejection> {
        let mut out = vec![];
        for (k, (n, v)) in vals.iter().enumerate() {
            let p = self
                .param(n)
                .ok_or_else(|| rej(format!("{path}/{k}"), "unknown", format!("unknown parameter {n}")))?;
            let s = self
                .lit(p, v)
                .map_err(|m| rej(format!("{path}/{k}"), "invalid", m))?;
            out.push(format!("{n}={s}"));
        }
        Ok(out.join(", "))
    }

    /// Structural checks that the text parser cannot attribute to a definition path.
    fn check(&self) -> Result<(), Rejection> {
        if !line_safe(&self.name) || self.name.contains('"') {
            return Err(rej("/name", "invalid", "family name must be one line without quotes"));
        }
        let mut seen: Vec<&str> = vec![];
        let names = self
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| (format!("/params/{i}"), p.name.as_str()))
            .chain(self.refs.iter().enumerate().map(|(i, r)| (format!("/refs/{i}"), r.name.as_str())))
            .chain(self.forms.iter().enumerate().map(|(i, f)| (format!("/forms/{i}"), f.name.as_str())))
            .chain(self.connectors.iter().enumerate().map(|(i, c)| (format!("/connectors/{i}"), c.name.as_str())))
            .chain(self.symbols.iter().enumerate().filter_map(|(i, s)| Some((format!("/symbols/{i}"), s.name.as_deref()?))))
            .chain(self.nests.iter().enumerate().map(|(i, x)| (format!("/nests/{i}"), x.name.as_str())))
            .chain(self.groups.iter().enumerate().map(|(i, x)| (format!("/groups/{i}"), x.name.as_str())));
        for (path, n) in names {
            if !ident(n) {
                return Err(rej(path, "invalid", format!("name '{n}' is not an identifier")));
            }
            if seen.contains(&n) {
                return Err(rej(path, "duplicate", format!("name {n} is used twice")));
            }
            if name::is_reserved(n) {
                return Err(rej(path, "reserved", format!("name '{n}' is a word of the formulas; choose another one")));
            }
            seen.push(n);
        }
        for (i, (id, text)) in self.labels.iter().enumerate() {
            let shown = name::shown(text).map_err(|m| rej(format!("/labels/{id}"), "invalid", m))?;
            if !ident(id) || shown != *text {
                return Err(rej(format!("/labels/{id}"), "invalid", "labels map an identifier to the name people read"));
            }
            let twin = self.labels[..i].iter().find(|l| l.1 == *text).map(|l| l.0.as_str());
            if let Some(other) = twin.or_else(|| seen.iter().copied().find(|n| *n == text && *n != id)) {
                return Err(rej(format!("/labels/{id}"), "duplicate", format!("the shown name '{text}' already means {other}")));
            }
        }
        for (i, p) in self.params.iter().enumerate() {
            let path = format!("/params/{i}");
            if p.formula.is_some() && p.default.is_some() {
                return Err(rej(path, "invalid", format!("parameter {}: formula and default are exclusive", p.name)));
            }
            if p.formula.as_deref().is_some_and(|f| !line_safe(f)) {
                return Err(rej(path, "invalid", format!("parameter {}: formula must be one line", p.name)));
            }
            if p.unit.as_deref().is_some_and(|u| !u.chars().all(|c| c.is_ascii_alphanumeric())) {
                return Err(rej(path, "unit", format!("parameter {}: bad unit", p.name)));
            }
            if p.kind.is_text() && (p.min.is_some() || p.max.is_some()) {
                return Err(rej(path, "invalid", format!("parameter {}: text has no range", p.name)));
            }
            if [p.min, p.max].iter().flatten().any(|v| !v.is_finite()) {
                return Err(rej(path, "invalid", format!("parameter {}: range must be finite", p.name)));
            }
        }
        let exprs = self
            .refs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let s = match &r.at {
                    RefAt::Formula(s) | RefAt::Free(s) => s,
                };
                (format!("/refs/{i}"), vec![s.as_str()])
            })
            .chain(self.constraints.iter().enumerate().map(|(i, c)| {
                let v: Vec<&str> = match c {
                    ConsDef::Dim { value, a, b } | ConsDef::Angle { value, a, b } => {
                        vec![value.as_str(), a.as_str(), b.as_str()]
                    }
                    ConsDef::Eq(n) => n.iter().map(|s| s.as_str()).collect(),
                    ConsDef::Align(a, b) => vec![a.as_str(), b.as_str()],
                };
                (format!("/constraints/{i}"), v)
            }))
            .chain(self.forms.iter().enumerate().map(|(i, f)| (format!("/forms/{i}"), f.exprs())))
            .chain(self.connectors.iter().enumerate().map(|(i, c)| {
                let v: Vec<&str> = c.at.iter().chain(&c.dir).chain([&c.size]).chain(c.height.as_ref()).map(|s| s.as_str()).collect();
                (format!("/connectors/{i}"), v)
            }))
            .chain(self.symbols.iter().enumerate().map(|(i, s)| {
                let v: Vec<&str> = s.args.iter().chain(&s.points).map(|s| s.as_str()).collect();
                (format!("/symbols/{i}"), v)
            }))
            .chain(self.nests.iter().enumerate().flat_map(|(i, n)| {
                let at = (format!("/nests/{i}/at"), n.at.iter().map(|s| s.as_str()).collect::<Vec<&str>>());
                let rot = n.rot.iter().map(move |r| (format!("/nests/{i}/rot"), vec![r.as_str()]));
                let set = n.set.iter().map(move |(k, v)| (format!("/nests/{i}/set/{k}"), vec![v.as_str()]));
                std::iter::once(at).chain(rot).chain(set)
            }));
        for (path, v) in exprs {
            if let Some(bad) = v.iter().find(|s| !line_safe(s) || s.contains([',', '(', ')']) && !balanced(s)) {
                return Err(rej(path, "invalid", format!("'{bad}' must be one balanced line")));
            }
        }
        for (i, c) in self.constraints.iter().enumerate() {
            let planes: Vec<&String> = match c {
                ConsDef::Dim { a, b, .. } | ConsDef::Angle { a, b, .. } | ConsDef::Align(a, b) => vec![a, b],
                ConsDef::Eq(n) => n.iter().collect(),
            };
            if let Some(bad) = planes.iter().find(|s| !ident(s)) {
                return Err(rej(format!("/constraints/{i}"), "invalid", format!("plane '{bad}' is not an identifier")));
            }
        }
        for (i, f) in self.forms.iter().enumerate() {
            if let Some(m) = &f.material {
                if !ident(m) {
                    return Err(rej(format!("/forms/{i}/material"), "invalid", format!("material '{m}' is not a parameter name")));
                }
            }
            if let Some(c) = f.color.as_deref().map(str::trim) {
                if !ident(c) {
                    super::rgb(c).map_err(|m| rej(format!("/forms/{i}/color"), "invalid", format!("{m} nor a text parameter")))?;
                }
            }
            if f.material.is_some() && f.look.is_some() {
                return Err(rej(format!("/forms/{i}/material"), "invalid", "give mat (a parameter) or material (a name), not both"));
            }
            if f.chamfer.is_some() && (f.void || !matches!(f.shape, FormShape::Extrude { .. })) {
                return Err(rej(format!("/forms/{i}/chamfer"), "invalid", "chamfer is for a solid extrude; a cut, revolve, sweep or blend has none"));
            }
            if !f.edges.is_empty() {
                let path = format!("/forms/{i}/edges");
                if f.void || !matches!(f.shape, FormShape::Extrude { .. } | FormShape::Loft { .. } | FormShape::Sweep { .. }) {
                    return Err(rej(path, "invalid", "edges round or cut the edges of a solid extrude, loft or sweep"));
                }
                if (!f.round.is_empty() && !matches!(f.shape, FormShape::Sweep { .. })) || f.chamfer.is_some() || !f.shell.is_empty() {
                    return Err(rej(path, "invalid", "edges replaces round, chamfer and shell: give one of them"));
                }
                if let Some(bad) = f.edges.iter().find(|e| !line_safe(e) || !balanced_expr(e) || e.contains(',')) {
                    return Err(rej(path, "invalid", format!("'{bad}' must be one balanced value without commas")));
                }
                let args: Vec<String> = f.edges.iter().map(|e| e.trim().to_string()).collect();
                if let Err(m) = super::edges::Edges::parse(&args, &|x| super::expr::parse(x).map_err(|e| format!("'{x}' {e}"))) {
                    return Err(rej(path, "invalid", m));
                }
            }
            if let Some(l) = &f.look {
                if !line_safe(l) || l.contains(['"', '(', ')']) {
                    return Err(rej(format!("/forms/{i}/material"), "invalid", "material name must be one line without quotes or brackets"));
                }
            }
            if let Some(v) = &f.visible {
                if !line_safe(v) || !balanced_expr(v) {
                    return Err(rej(format!("/forms/{i}/visible"), "invalid", format!("'{v}' must be one balanced line")));
                }
            }
            if let Some(bad) = f.views.iter().find(|v| !matches!(v.as_str(), "plan" | "3d" | "elev")) {
                return Err(rej(format!("/forms/{i}/views"), "invalid", format!("unknown view '{bad}'; use plan, 3d, elev")));
            }
            let sweep = matches!(f.shape, FormShape::Sweep { .. });
            let rounds = matches!(f.shape, FormShape::Extrude { .. } | FormShape::Loft { .. });
            let whole = f.round.len() == 2 && f.round[1].trim() == "whole";
            let fits = (rounds && f.round.len() <= 2) || (sweep && (f.round.len() == 1 || whole));
            if !f.round.is_empty() && !fits {
                let m = "round is [r] or [first, last] on extrude and loft; bend is one radius on a sweep";
                return Err(rej(format!("/forms/{i}/round"), "invalid", m));
            }
            if f.shell.len() > 2 {
                return Err(rej(format!("/forms/{i}/shell"), "invalid", "shell is a wall or [wall, floor]; floor 0 opens both ends"));
            }
            if let FormShape::Sweep { path, vary, more, .. } = &f.shape {
                if let Some(c) = more.curve.as_deref().filter(|c| !matches!(c.trim(), "line" | "arc" | "spline")) {
                    return Err(rej(format!("/forms/{i}/curve"), "invalid", format!("curve '{c}': use line, arc or spline")));
                }
                if vary.helix.is_none() && path.is_empty() == more.coil.is_empty() {
                    let m = "a sweep follows path points or a coil [radius, pitch, turns], one of the two";
                    return Err(rej(format!("/forms/{i}/path"), "invalid", m));
                }
            }
            if !f.shell.is_empty() && !rounds {
                return Err(rej(format!("/forms/{i}/shell"), "invalid", "shell hollows an extrude or a loft only"));
            }
            if !f.cuts.is_empty() && !f.void {
                return Err(rej(format!("/forms/{i}/cuts"), "invalid", "cuts names what a void cuts: add \"void\": true"));
            }
            if f.void && (!f.shell.is_empty() || (!f.round.is_empty() && rounds)) {
                return Err(rej(format!("/forms/{i}/void"), "invalid", "a void is a plain body: no round or shell"));
            }
            let k = &f.skin;
            let is_loft = matches!(f.shape, FormShape::Loft { .. });
            let is_rev = matches!(f.shape, FormShape::Revolve { .. });
            let sheet = k.thick.is_some() || k.side.is_some() || k.cap.is_some() || k.open;
            if k.follow && k.guide.is_empty() {
                return Err(rej(format!("/forms/{i}/follow"), "invalid", "follow turns the outlines along a loft's path: give path"));
            }
            if (sheet && !(is_loft || is_rev)) || ((k.smooth.is_some() || !k.guide.is_empty()) && !is_loft) || (!k.axis.is_empty() && !is_rev) {
                return Err(rej(format!("/forms/{i}"), "invalid", "smooth and path (guide) are for a loft; axis of 6 for a revolve; thick, side, cap, open for both"));
            }
            for (key, v, ok) in [("side", &k.side, &["out", "in", "both"]), ("cap", &k.cap, &["first", "last", "both"])] {
                if let Some(v) = v.as_deref().filter(|v| !ok.contains(&v.trim())) {
                    return Err(rej(format!("/forms/{i}/{key}"), "invalid", format!("{key} '{v}': use {}", ok.join(", "))));
                }
            }
            if (k.side.is_some() || k.cap.is_some() || k.open) && k.thick.is_none() {
                return Err(rej(format!("/forms/{i}/thick"), "invalid", "side, cap and open make a sheet: give thick"));
            }
            if !k.axis.is_empty() && k.axis.len() != 6 {
                return Err(rej(format!("/forms/{i}/axis"), "invalid", "axis is [x, y] or [x, y, z, dx, dy, dz]"));
            }
            if let FormShape::Loft { sections, at, .. } = &f.shape {
                let guided = !k.guide.is_empty();
                if guided && (k.guide.len() != sections.len() || !at.is_empty()) {
                    let m = format!("a guided loft gives one path point per outline and no z: {} outlines, {} points", sections.len(), k.guide.len());
                    return Err(rej(format!("/forms/{i}/path"), "invalid", m));
                }
                if sections.len() < 2 || (!guided && sections.len() != at.len()) {
                    let m = format!("loft needs 2 or more outlines and one height each: {} outlines, {} heights", sections.len(), at.len());
                    return Err(rej(format!("/forms/{i}/loft"), "invalid", m));
                }
            }
            if f.turn.is_none() && f.turn_axis != Axis::Z {
                return Err(rej(format!("/forms/{i}/turn"), "invalid", "a turn axis needs a turn angle"));
            }
        }
        for (i, s) in self.symbols.iter().enumerate() {
            let path = format!("/symbols/{i}");
            let Some((_, n)) = SYMBOLS.iter().find(|(k, _)| *k == s.shape) else {
                return Err(rej(path, "invalid", "a symbol is line, arc, circle, rect, poly, loop, ellipse, rrect, superellipse, egg, ngon, ring or frame"));
            };
            if *n != s.args.len() || (*n == 0) != (s.points.len() >= 4 || s.points.iter().any(|p| p.contains('('))) {
                let m = match n {
                    0 => format!("{} needs 2 or more points", s.shape),
                    n => format!("{} needs {n} values", s.shape),
                };
                return Err(rej(path, "invalid", m));
            }
            if let Some(v) = &s.visible {
                if s.name.is_none() || !line_safe(v) || !balanced_expr(v) {
                    return Err(rej(format!("{path}/visible"), "invalid", "a symbol shown on a condition needs a name and one balanced line"));
                }
            }
            if let Some(bad) = s.detail.iter().find(|d| !matches!(d.as_str(), "coarse" | "medium" | "fine")) {
                return Err(rej(format!("{path}/detail"), "invalid", format!("unknown level of detail '{bad}'")));
            }
        }
        for (i, c) in self.connectors.iter().enumerate() {
            let words = [Some(&c.kind), c.system.as_ref(), c.side.as_ref()];
            if let Some(bad) = words.into_iter().flatten().find(|w| !ident(w)) {
                return Err(rej(format!("/connectors/{i}"), "invalid", format!("'{bad}' is not a word")));
            }
        }
        for (i, n) in self.nests.iter().enumerate() {
            let path = format!("/nests/{i}");
            let plain = |s: &str| line_safe(s) && !s.contains(['"', '(', ')', ',']);
            match &n.of {
                NestOf::Family { family, ty } => {
                    if !plain(family) {
                        return Err(rej(format!("{path}/family"), "invalid", format!("family name '{family}' must be one line without quotes, brackets or commas")));
                    }
                    if let Some(t) = ty.as_deref().filter(|t| !plain(t)) {
                        return Err(rej(format!("{path}/type"), "invalid", format!("type name '{t}' must be one line without quotes, brackets or commas")));
                    }
                }
                NestOf::Param(p) if !ident(p) => {
                    return Err(rej(format!("{path}/of"), "invalid", format!("'{p}' is not a parameter name")));
                }
                NestOf::Param(_) => {}
            }
            if let Some((k, _)) = n.set.iter().find(|(k, _)| !ident(k)) {
                return Err(rej(format!("{path}/set/{k}"), "invalid", format!("'{k}' is not a parameter name")));
            }
        }
        let of = |k: &str, i: usize, c: &str| (format!("/{k}/{i}/pattern"), c.to_string());
        let forms = self.forms.iter().enumerate().filter_map(|(i, x)| Some(of("forms", i, x.pattern.as_ref()?)));
        let symbols = self.symbols.iter().enumerate().filter_map(|(i, x)| Some(of("symbols", i, x.pattern.as_ref()?)));
        let nests = self.nests.iter().enumerate().filter_map(|(i, x)| Some(of("nests", i, x.pattern.as_ref()?)));
        let groups = self.groups.iter().enumerate().map(|(i, x)| of("groups", i, &x.pattern));
        for (path, c) in forms.chain(symbols).chain(nests).chain(groups) {
            if !line_safe(&c) {
                return Err(rej(path, "invalid", "pattern is one line of clauses"));
            }
        }
        for (i, g) in self.groups.iter().enumerate() {
            if g.parts.is_empty() || !g.parts.iter().all(|p| ident(p)) {
                return Err(rej(format!("/groups/{i}/parts"), "invalid", "parts is a list of the names that move together"));
            }
            if g.visible.as_ref().is_some_and(|v| !line_safe(v) || !balanced_expr(v)) {
                return Err(rej(format!("/groups/{i}/visible"), "invalid", "visible must be one balanced line"));
            }
        }
        let mut kids: Vec<&str> = vec![];
        for (i, c) in self.families.iter().enumerate() {
            c.check().map_err(|r| nested(i, r))?;
            if kids.contains(&c.name.as_str()) {
                return Err(rej(format!("/families/{i}/name"), "duplicate", format!("nested family {} is defined twice", c.name)));
            }
            kids.push(&c.name);
        }
        if let Some(c) = &self.ifc {
            let w: Vec<&str> = c.split_whitespace().collect();
            if w.is_empty() || w.len() > 2 || !w.iter().all(|x| ident(x)) || !w[0].starts_with("Ifc") {
                return Err(rej("/ifc", "invalid", "ifc is a class and an optional type: IfcPipeFitting or IfcPipeFitting JUNCTION"));
            }
        }
        for (i, t) in self.types.iter().enumerate() {
            if !line_safe(&t.name) || t.name.contains('"') {
                return Err(rej(format!("/types/{i}"), "invalid", "type name must be one line without quotes"));
            }
        }
        Ok(())
    }

    /// Family text, one line per item, and the definition path of each line.
    fn lines(&self) -> Result<Vec<(String, String)>, Rejection> {
        self.check()?;
        self.lines_at(true)
    }

    /// Lines of a checked definition; a nested one (`top` false) carries no `status draft`.
    fn moves(&self) -> bool {
        !self.joints.is_empty() || self.families.iter().any(FamilyDef::moves)
    }

    fn lines_at(&self, top: bool) -> Result<Vec<(String, String)>, Rejection> {
        let mut out: Vec<(String, String)> = vec![
            (format!("family {}", self.name), "/name".into()),
            (format!("category {}", self.category.name()), "/category".into()),
            (format!("host {}", self.hosting.name()), "/hosting".into()),
        ];
        if top {
            out.push(("status draft".into(), "/name".into()));
        }
        if let Some(c) = &self.ifc {
            out.push((format!("ifc {}", c.split_whitespace().collect::<Vec<_>>().join(" ")), "/ifc".into()));
        }
        for (i, t) in self.tables.iter().enumerate() {
            // a text line each: a parse error is found by its line number
            out.extend(t.to_text().lines().map(|l| (l.to_string(), format!("/tables/{i}"))));
        }
        for (i, p) in self.params.iter().enumerate() {
            let path = format!("/params/{i}");
            let scope = if p.instance { "instance" } else { "type" };
            let tail = match (&p.formula, &p.default) {
                (Some(f), _) => format!(" = {}", f.trim()),
                (None, Some(v)) => format!(" {}", self.lit(p, v).map_err(|m| rej(&path, "invalid", m))?),
                (None, None) => String::new(),
            };
            out.push((format!("param {} {} {scope}{tail}", p.name, p.kind.name()), path.clone()));
            if p.min.is_some() || p.max.is_some() {
                let b = |x: Option<f64>| x.map_or("_".to_string(), |x| num_lit(x, &p.unit));
                out.push((format!("limit {} {} {}", p.name, b(p.min), b(p.max)), path));
            }
        }
        for (id, t) in &self.labels {
            out.push((format!("label {id} \"{t}\""), format!("/labels/{id}")));
        }
        for (i, r) in self.refs.iter().enumerate() {
            let ax = match r.axis {
                Axis::X => "x",
                Axis::Y => "y",
                Axis::Z => "z",
            };
            let at = match &r.at {
                RefAt::Formula(e) => format!("= {}", e.trim()),
                RefAt::Free(g) => format!("~ {}", g.trim()),
            };
            out.push((format!("ref {} {ax} {at}", r.name), format!("/refs/{i}")));
        }
        for (i, c) in self.constraints.iter().enumerate() {
            let l = match c {
                ConsDef::Dim { value, a, b } => format!("dim {} {a} {b}", value.trim()),
                ConsDef::Angle { value, a, b } => format!("angle {} {a} {b}", value.trim()),
                ConsDef::Eq(n) => format!("eq {}", n.join(" ")),
                ConsDef::Align(a, b) => format!("align {a} {b}"),
            };
            out.push((l, format!("/constraints/{i}")));
        }
        for (i, f) in self.forms.iter().enumerate() {
            let mut line = f.line();
            // a body with no material of its own takes the one its role or family implies
            if f.material.is_none() && f.look.is_none() && !f.void {
                if let Some(m) = super::look::default_material(&f.name, self.category) {
                    line.push_str(&format!(" mat(\"{m}\")"));
                }
            }
            out.push((line, format!("/forms/{i}")));
        }
        for (i, f) in self.forms.iter().enumerate() {
            if let Some(v) = &f.visible {
                out.push((format!("visible {} {}", f.name, v.trim()), format!("/forms/{i}/visible")));
            }
        }
        for (i, s) in self.symbols.iter().enumerate() {
            let mut l = String::from("symbol");
            if let Some(n) = &s.name {
                l.push(' ');
                l.push_str(n);
            }
            let body = match s.points.is_empty() {
                true => s.args.iter().map(|a| a.trim()).collect::<Vec<_>>().join(", "),
                false => flat(&s.points),
            };
            l.push_str(&format!(" {}({body})", s.shape));
            if let Some(p) = &s.pattern {
                l.push_str(&format!(" {}", p.trim()));
            }
            if !s.detail.is_empty() {
                l.push_str(&format!(" show({})", s.detail.join(", ")));
            }
            out.push((l, format!("/symbols/{i}")));
        }
        for (i, s) in self.symbols.iter().enumerate() {
            if let (Some(n), Some(v)) = (&s.name, &s.visible) {
                out.push((format!("visible {n} {}", v.trim()), format!("/symbols/{i}/visible")));
            }
        }
        for (i, c) in self.connectors.iter().enumerate() {
            let mut l = format!("connector {} {}", c.name, c.kind);
            for w in [&c.system, &c.side].into_iter().flatten() {
                l.push(' ');
                l.push_str(w);
            }
            l.push_str(&format!(
                " at({}) dir({}) size({})",
                join(std::slice::from_ref(&c.at)),
                join(std::slice::from_ref(&c.dir)),
                match &c.height {
                    Some(h) => format!("{}, {}", c.size.trim(), h.trim()),
                    None => c.size.trim().to_string(),
                }
            ));
            out.push((l, format!("/connectors/{i}")));
        }
        for (i, t) in self.types.iter().enumerate() {
            let path = format!("/types/{i}");
            let body = self.assignments(&format!("{path}/values"), &t.values)?;
            out.push((format!("type \"{}\" {body}", t.name), path));
        }
        for (i, n) in self.nests.iter().enumerate() {
            let mut l = format!("nest {} ", n.name);
            match &n.of {
                NestOf::Family { family, ty } => {
                    l.push_str(&if ident(family) { family.clone() } else { format!("\"{family}\"") });
                    if let Some(t) = ty {
                        l.push_str(&format!(" type(\"{t}\")"));
                    }
                }
                NestOf::Param(p) => l.push_str(&format!("of({p})")),
            }
            l.push_str(&format!(" at({})", join(std::slice::from_ref(&n.at))));
            if let Some(r) = &n.rot {
                l.push_str(&format!(" rot({})", r.trim()));
            }
            if !n.set.is_empty() {
                let s: Vec<String> = n.set.iter().map(|(k, v)| format!("{k} = {}", v.trim())).collect();
                l.push_str(&format!(" set({})", s.join(", ")));
            }
            if let Some(p) = &n.pattern {
                l.push_str(&format!(" {}", p.trim()));
            }
            out.push((l, format!("/nests/{i}")));
        }
        for (i, g) in self.groups.iter().enumerate() {
            out.push((format!("group {} parts({}) {}", g.name, g.parts.join(", "), g.pattern.trim()), format!("/groups/{i}")));
            if let Some(v) = &g.visible {
                out.push((format!("visible {} {}", g.name, v.trim()), format!("/groups/{i}/visible")));
            }
        }
        for (i, j) in self.joints.iter().enumerate() {
            out.push((format!("joint {}", j.split_whitespace().collect::<Vec<_>>().join(" ")), format!("/joints/{i}")));
        }
        if top && self.moves() {
            out.insert(0, (format!("ddcf {}", super::ddcf::JOINT_FORMAT), "/joints".into()));
        }
        for (i, r) in self.rules.iter().enumerate() {
            out.push((format!("rule {}", r.replace(['\n', '#'], " ")), format!("/rules/{i}")));
        }
        out.extend(self.workshop.iter().cloned());
        for (i, c) in self.families.iter().enumerate() {
            let path = format!("/families/{i}");
            out.push(("begin".into(), path.clone()));
            for (l, p) in c.lines_at(false).map_err(|r| nested(i, r))? {
                out.push((l, format!("{path}{p}")));
            }
            out.push(("end".into(), path));
        }
        Ok(out)
    }

    /// Lowered family text (always a draft).
    pub fn to_text(&self) -> Result<String, Rejection> {
        let mut s = String::new();
        for (l, _) in self.lines()? {
            s.push_str(&l);
            s.push('\n');
        }
        Ok(s)
    }
}

fn balanced(s: &str) -> bool {
    let mut d = 0i32;
    for c in s.chars() {
        match c {
            '(' => d += 1,
            ')' => d -= 1,
            _ => {}
        }
        if d < 0 {
            return false;
        }
    }
    d == 0 && (!s.contains(',') || s.contains('('))
}

/// A condition: brackets balanced, commas allowed only inside them (`if(a, b, c)`).
fn balanced_expr(s: &str) -> bool {
    let mut d = 0i32;
    for c in s.chars() {
        match c {
            '(' => d += 1,
            ')' => d -= 1,
            ',' if d == 0 => return false,
            _ => {}
        }
        if d < 0 {
            return false;
        }
    }
    d == 0
}

fn dir_clause(d: Axis) -> &'static str {
    match d {
        Axis::X => " dir(x)",
        Axis::Y => " dir(y)",
        Axis::Z => "",
    }
}

fn flat(v: &[String]) -> String {
    v.iter().map(|s| s.trim()).collect::<Vec<_>>().join(", ")
}

fn join<const N: usize>(v: &[[String; N]]) -> String {
    v.iter()
        .map(|p| p.iter().map(|s| s.trim()).collect::<Vec<_>>().join(", "))
        .collect::<Vec<_>>()
        .join(", ")
}

impl ProfileDef {
    fn text(&self) -> String {
        match self {
            ProfileDef::Rect(a) => format!("rect({})", join(std::slice::from_ref(a))),
            ProfileDef::Circle(a) => format!("circle({})", join(std::slice::from_ref(a))),
            ProfileDef::Poly(p) => format!("poly({})", join(p)),
            ProfileDef::Curve(n, a) => format!("{n}({})", flat(a)),
            ProfileDef::Line(a) => format!("poly({})", flat(a)),
            ProfileDef::Letters(t, a) => format!("letters(\"{}\", {})", t.replace(['"', '\n', '\r'], " "), flat(a)),
        }
    }
    fn exprs(&self) -> Vec<&str> {
        match self {
            ProfileDef::Rect(a) => a.iter().map(|s| s.as_str()).collect(),
            ProfileDef::Circle(a) => a.iter().map(|s| s.as_str()).collect(),
            ProfileDef::Poly(p) => p.iter().flatten().map(|s| s.as_str()).collect(),
            ProfileDef::Curve(_, a) | ProfileDef::Line(a) | ProfileDef::Letters(_, a) => a.iter().map(|s| s.as_str()).collect(),
        }
    }
}

impl FormDef {
    fn line(&self) -> String {
        let mut s = match &self.shape {
            FormShape::Extrude { profile, dir, from, to } => {
                let d = match dir {
                    Axis::X => " dir(x)",
                    Axis::Y => " dir(y)",
                    Axis::Z => "",
                };
                format!("extrude {} {} z({}, {}){d}", self.name, profile.text(), from.trim(), to.trim())
            }
            FormShape::Revolve { profile, axis, angle, dir } => format!(
                "revolve {} {} axis({}) angle({}){}",
                self.name,
                profile.text(),
                if self.skin.axis.len() == 6 {
                    self.skin.axis.iter().map(|x| x.trim()).collect::<Vec<_>>().join(", ")
                } else {
                    join(std::slice::from_ref(axis))
                },
                angle.trim(),
                match dir {
                    Axis::X => " dir(x)",
                    Axis::Y => " dir(y)",
                    Axis::Z => "",
                }
            ),
            FormShape::Sweep { profile, path, vary, more } => {
                let list = |v: &[String]| v.iter().map(|x| x.trim()).collect::<Vec<_>>().join(", ");
                let mut l = format!("sweep {} {}", self.name, profile.text());
                vary.more.iter().for_each(|p| l.push_str(&format!(" {}", p.text())));
                match &vary.helix {
                    Some(h) => l.push_str(&h.clauses()),
                    None if !path.is_empty() => l.push_str(&format!(" path({})", flat(path))),
                    None => {}
                }
                for (w, v) in [("at", &vary.at), ("scale", &vary.scale)] {
                    if !v.is_empty() {
                        l.push_str(&format!(" {w}({})", flat(v)));
                    }
                }
                if let Some(t) = &vary.twist {
                    l.push_str(&format!(" twist({})", t.trim()));
                }
                if vary.upright {
                    l.push_str(" upright");
                }
                if let Some(c) = &more.curve {
                    l.push_str(&format!(" curve({})", c.trim()));
                }
                if !more.bulge.is_empty() {
                    l.push_str(&format!(" bulge({})", list(&more.bulge)));
                }
                if !more.coil.is_empty() {
                    l.push_str(&format!(" coil({})", list(&more.coil)));
                }
                if let Some(u) = &more.up {
                    l.push_str(&format!(" up({})", join(std::slice::from_ref(u))));
                }
                if more.closed {
                    l.push_str(" closed");
                }
                l
            }
            FormShape::Blend { bottom, top, from, to, dir } => format!(
                "blend {} {} {} z({}, {}){}",
                self.name,
                bottom.text(),
                top.text(),
                from.trim(),
                to.trim(),
                dir_clause(*dir)
            ),
            FormShape::Loft { sections, at, dir } => format!(
                "loft {} {}{}{}",
                self.name,
                sections.iter().map(|p| p.text()).collect::<Vec<_>>().join(" "),
                if at.is_empty() { String::new() } else { format!(" z({})", at.iter().map(|s| s.trim()).collect::<Vec<_>>().join(", ")) },
                dir_clause(*dir)
            ),
        };
        s.push_str(&self.skin.text());
        if !self.round.is_empty() {
            s.push_str(&format!(" round({})", self.round.iter().map(|x| x.trim()).collect::<Vec<_>>().join(", ")));
        }
        if !self.shell.is_empty() {
            s.push_str(&format!(" shell({})", self.shell.iter().map(|x| x.trim()).collect::<Vec<_>>().join(", ")));
        }
        if let Some(n) = &self.inside {
            s.push_str(&format!(" inside({n})"));
        }
        if self.void {
            s.push_str(" void");
            if !self.cuts.is_empty() {
                s.push_str(&format!(" cuts({})", self.cuts.join(", ")));
            }
        } else if self.detail == ["coarse"] {
            // a coarse-only form stands in for the finer parts: drawn, not counted twice
            s.push_str(" alt");
        }
        if let Some(m) = &self.material {
            s.push_str(&format!(" mat({m})"));
        }
        if let Some(m) = &self.look {
            s.push_str(&format!(" mat(\"{}\")", m.trim()));
        }
        match self.color.as_deref().map(str::trim) {
            Some(c) if c.starts_with('#') => s.push_str(&format!(" color(\"{c}\")")),
            Some(p) => s.push_str(&format!(" color({p})")),
            None => {}
        }
        // the part turns first, so each copy of a pattern is turned about its own axis
        if let Some(t) = &self.turn {
            let ax = match self.turn_axis {
                Axis::X => ", x",
                Axis::Y => ", y",
                Axis::Z => "",
            };
            s.push_str(&format!(" turn({}{ax})", join(std::slice::from_ref(t))));
        }
        if let Some(c) = &self.chamfer {
            s.push_str(&format!(" chamfer({})", c.trim()));
        }
        if !self.edges.is_empty() {
            s.push_str(&format!(" edges({})", self.edges.iter().map(|x| x.trim()).collect::<Vec<_>>().join(", ")));
        }
        if let Some(p) = &self.pattern {
            s.push(' ');
            s.push_str(p.trim());
        }
        if !self.detail.is_empty() || !self.views.is_empty() {
            let all: Vec<&str> = self.detail.iter().chain(&self.views).map(|x| x.as_str()).collect();
            s.push_str(&format!(" show({})", all.join(", ")));
        }
        s
    }
    fn exprs(&self) -> Vec<&str> {
        let mut v = self.shape_exprs();
        v.extend(self.turn.iter().flatten().map(|s| s.as_str()));
        let sweep = matches!(self.shape, FormShape::Sweep { .. });
        v.extend(self.round.iter().filter(|s| !(sweep && s.trim() == "whole")).chain(&self.shell).map(|s| s.as_str()));
        v.extend(self.chamfer.iter().map(|s| s.as_str()));
        // sizes and the length of longer(L): every edge part that is not a word of the rule
        let words = ["round", "fillet", "chamfer", "bevel", "all", "top", "bottom", "side", "sides", "convex"];
        for e in self.edges.iter().map(|e| e.trim()) {
            if let Some(l) = e.strip_prefix("longer(").and_then(|r| r.strip_suffix(')')) {
                v.push(l);
            } else if !words.contains(&e) && !e.starts_with("along(") {
                v.push(e);
            }
        }
        v.extend(self.skin.exprs());
        v
    }
    fn shape_exprs(&self) -> Vec<&str> {
        match &self.shape {
            FormShape::Extrude { profile, from, to, .. } => {
                let mut v = profile.exprs();
                v.extend([from.as_str(), to.as_str()]);
                v
            }
            FormShape::Revolve { profile, axis, angle, .. } => {
                let mut v = profile.exprs();
                v.extend(axis.iter().map(|s| s.as_str()));
                v.push(angle.as_str());
                v
            }
            FormShape::Sweep { profile, path, vary, more } => {
                let mut v = profile.exprs();
                vary.more.iter().for_each(|p| v.extend(p.exprs()));
                v.extend(vary.at.iter().chain(&vary.scale).chain(&vary.twist).map(|s| s.as_str()));
                v.extend(path.iter().map(|s| s.as_str()));
                v.extend(more.bulge.iter().chain(&more.coil).chain(more.up.iter().flatten()).map(|s| s.as_str()));
                v.extend(vary.helix.iter().flat_map(|h| h.exprs()).map(|s| s.as_str()));
                v
            }
            FormShape::Blend { bottom, top, from, to, .. } => {
                let mut v = bottom.exprs();
                v.extend(top.exprs());
                v.extend([from.as_str(), to.as_str()]);
                v
            }
            FormShape::Loft { sections, at, .. } => {
                let mut v: Vec<&str> = sections.iter().flat_map(|p| p.exprs()).collect();
                v.extend(at.iter().map(|s| s.as_str()));
                v
            }
        }
    }
}

/// Text of a promoted family: the `status draft` line removed, everything else kept.
pub fn promoted(text: &str) -> String {
    let mut s: String = text
        .lines()
        .filter(|l| l.trim() != "status draft")
        .collect::<Vec<_>>()
        .join("\n");
    s.push('\n');
    s
}

/// Maps a family error to the definition path and names what broke.
fn reject(d: &FamilyDef, paths: &[String], e: &FamilyError) -> Rejection {
    let param_path = |n: &str| {
        d.params
            .iter()
            .position(|p| p.name == n)
            .map(|i| format!("/params/{i}"))
            .or_else(|| d.refs.iter().position(|r| r.name == n).map(|i| format!("/refs/{i}")))
            .or_else(|| d.forms.iter().position(|x| x.name == n).map(|i| format!("/forms/{i}")))
            .or_else(|| d.connectors.iter().position(|x| x.name == n).map(|i| format!("/connectors/{i}")))
            .or_else(|| d.nests.iter().position(|x| x.name == n).map(|i| format!("/nests/{i}")))
            .or_else(|| d.groups.iter().position(|x| x.name == n).map(|i| format!("/groups/{i}")))
    };
    match e {
        FamilyError::Parse { line, msg } => rej(
            paths.get(line.saturating_sub(1)).cloned().unwrap_or_default(),
            "parse",
            msg.clone(),
        ),
        FamilyError::Cycle(p) => rej(
            p.first().and_then(|n| param_path(n)).unwrap_or_default(),
            "formula",
            format!("formula cycle: {}", p.join(" -> ")),
        ),
        FamilyError::Param { name, msg } => {
            let path = param_path(name).unwrap_or_default();
            if msg.starts_with(OUT_OF_RANGE) {
                return rej(path, "out_of_range", format!("parameter {name} {msg}"));
            }
            let formula = d
                .param(name)
                .and_then(|p| p.formula.clone())
                .or_else(|| {
                    d.refs.iter().find(|r| r.name == *name).and_then(|r| match &r.at {
                        RefAt::Formula(s) => Some(s.clone()),
                        RefAt::Free(_) => None,
                    })
                });
            match formula {
                Some(src) => rej(path, "formula", format!("formula {name} = {}: {msg}", src.trim())),
                None => rej(path, "invalid", format!("parameter {name}: {msg}")),
            }
        }
        FamilyError::Geometry { solid, msg } => rej(
            param_path(solid).unwrap_or_default(),
            "geometry",
            format!("form {solid}: {msg}"),
        ),
    }
}

fn reject_failure(d: &FamilyDef, f: &Family, paths: &[String], e: &Failure) -> Rejection {
    match e {
        Failure::Resolve(e) | Failure::Geometry(e) => reject(d, paths, e),
        Failure::Flipped { dim, value } => {
            let i = f.ext.cons.iter().position(|c| c.label() == *dim);
            rej(
                i.map(|i| format!("/constraints/{i}")).unwrap_or_default(),
                "constraint",
                format!("constraint {dim}: {value} changes sign against the type value"),
            )
        }
    }
}

/// From, to and the steps a declared range is tried in; `None`: it lacks a bound.
pub(super) fn sweep_range(f: &Family, l: &super::Limit) -> Option<(f64, f64, usize)> {
    let (from, to) = (l.min?, l.max?);
    // integers step by whole numbers so every count in the range is tried
    let steps = match f.param(&l.param).map(|p| p.kind) {
        Some(Kind::Int) => ((to - from).round() as usize).clamp(1, SWEEP_STEPS),
        _ => SWEEP_STEPS,
    };
    Some((from, to, steps))
}

/// Sweeps every parameter that has both bounds over its range (`SWEEP_STEPS` steps, whole
/// numbers for integers, ends included) and reports the first value where the family fails.
/// Pure and deterministic.
pub fn sweep_limits(f: &Family, base: &[(String, Value)]) -> Vec<SweepRow> {
    f.limits
        .iter()
        .filter(|l| f.param(&l.param).is_some_and(|p| p.formula.is_none()))
        .enumerate()
        .filter_map(|(k, l)| {
            crate::cancel::stage("limits", k, f.limits.len());
            let (from, to, steps) = sweep_range(f, l)?;
            let s = flex::sweep(f, base, &l.param, from, to, steps);
            let breaks_at = flex::first_failure(&s).map(|(v, e)| (v, e.to_string()));
            Some(SweepRow {
                param: l.param.clone(),
                from,
                to,
                breaks_at,
            })
        })
        .collect()
}

/// Furthest a connector may lie outside the body's box, m.
pub const PORT_TOLERANCE: f64 = 0.005;

/// Every connector of the built values has a size, sits on a body (within `PORT_TOLERANCE` of
/// the box of one of the shown parts) and points away from that part's centre, so a pipe meets
/// the right face.
fn check_ports(d: &FamilyDef, f: &Family, paths: &[String], vals: &[(String, Value)], what: &str) -> Result<(), Rejection> {
    if f.connectors.is_empty() {
        return Ok(());
    }
    let named = |mut r: Rejection| {
        r.msg = format!("{what}: {}", r.msg);
        r
    };
    let r = f.resolve(vals, &[]).map_err(|e| named(reject(d, paths, &e)))?;
    let b = f.build_check(&r, Lod::Medium).map_err(|e| named(reject(d, paths, &e)))?;
    let ports = f.ports(&r).map_err(|e| named(reject(d, paths, &e)))?;
    // box of each shown part, from its triangles
    let mut boxes: Vec<Option<[[f64; 3]; 2]>> = vec![None; b.parts.len()];
    for (t, k) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        let Some(bx) = boxes.get_mut(*k as usize) else { continue };
        for v in t.iter().filter_map(|i| b.mesh.positions.get(*i as usize)) {
            let p = [v.x, v.y, v.z];
            let e = bx.get_or_insert([p, p]);
            for (a, x) in p.iter().enumerate() {
                e[0][a] = e[0][a].min(*x);
                e[1][a] = e[1][a].max(*x);
            }
        }
    }
    for p in &ports {
        // a copy in a group answers for the connector it is a copy of
        let of = |c: &str| p.name.strip_prefix(c).is_some_and(|t| t.is_empty() || t.strip_prefix('_').is_some_and(|n| n.parse::<usize>().is_ok()));
        let i = f.connectors.iter().position(|c| c.name == p.name).or_else(|| f.connectors.iter().position(|c| of(&c.name))).unwrap_or(0);
        let path = format!("/connectors/{i}");
        let bad = |m: String| Err(rej(&path, "connector", format!("{what}: connector {}: {m}", p.name)));
        if !(p.size.is_finite() && p.size > 0.0) {
            return bad(format!("size {} must be above 0", p.size));
        }
        match p.height {
            Some(h) if !(h.is_finite() && h > 0.0) => return bad(format!("height {h} must be above 0")),
            Some(_) if matches!(p.domain, crate::mep::Domain::Pipe | crate::mep::Domain::Conduit) => {
                return bad("a pipe or conduit is round: give size only, height is for a duct or tray".into())
            }
            _ => {}
        }
        let at = [p.at.x, p.at.y, p.at.z];
        let dir = [p.dir.x, p.dir.y, p.dir.z];
        let off = |bx: &[[f64; 3]; 2]| (0..3).map(|a| (bx[0][a] - at[a]).max(at[a] - bx[1][a]).max(0.0)).fold(0.0, f64::max);
        let near = boxes.iter().flatten().map(|bx| (off(bx), bx)).min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((gap, _)) = near else {
            return bad("the family shows no body to sit on".into());
        };
        if gap > PORT_TOLERANCE {
            return bad(format!("lies {:.0} mm off every body; put it on the face the pipe meets", gap * 1000.0));
        }
        let outward = boxes.iter().flatten().filter(|bx| off(bx) <= PORT_TOLERANCE).any(|bx| {
            (0..3).map(|a| (at[a] - (bx[0][a] + bx[1][a]) / 2.0) * dir[a]).sum::<f64>() >= -PORT_TOLERANCE
        });
        if !outward {
            return bad("points into the body; dir must point away from it, along the pipe".into());
        }
    }
    Ok(())
}

/// Validates and lowers a definition: text parses, every type builds, every test builds,
/// and every connector sits on the body of every type.
pub fn define(d: &FamilyDef) -> Result<Accepted, Rejection> {
    // a draft is read again with every later step on it, and a changed one brings its nested
    // definitions back unchanged
    let text = format!("{d:?}");
    if let Some((a, checks)) = accepted(|v| v.iter().find(|x| x.0 == text).map(|x| (x.1.clone(), x.2))) {
        if !crate::cancel::passed(checks) {
            return Ok(a);
        }
    }
    let from = crate::cancel::checks();
    let a = define_new(d)?;
    if !crate::cancel::requested() {
        let checks = crate::cancel::checks().saturating_sub(from);
        accepted(|v| {
            v.retain(|x| x.0 != text);
            v.push_back((text, a.clone(), checks));
            if v.len() > ACCEPTED_KEPT {
                v.pop_front();
            }
        });
    }
    Ok(a)
}

/// Accepted definitions kept, the newest last.
const ACCEPTED_KEPT: usize = 24;

type Kept = std::collections::VecDeque<(String, Accepted, u64)>;

fn accepted<R>(f: impl FnOnce(&mut Kept) -> R) -> R {
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Kept::new());
    f(&mut KEPT.lock().unwrap_or_else(|p| p.into_inner()))
}

fn define_new(d: &FamilyDef) -> Result<Accepted, Rejection> {
    let lines = d.lines()?;
    // each nested definition passes on its own first, so its refusals point inside it
    for (i, c) in d.families.iter().enumerate() {
        define(c).map_err(|r| nested(i, r))?;
    }
    let paths: Vec<String> = lines.iter().map(|l| l.1.clone()).collect();
    let text: String = lines.iter().map(|l| format!("{}\n", l.0)).collect();
    let f = Family::parse(&text).map_err(|e| reject(d, &paths, &e))?;
    for (i, t) in f.types.iter().enumerate() {
        crate::cancel::stage("types", i, f.types.len());
        if let Some(e) = flex::try_check(&f, &t.values, &[]).failure {
            let mut r = reject_failure(d, &f, &paths, &e);
            r.msg = format!("type {}: {}", t.name, r.msg);
            if r.path.is_empty() {
                r.path = format!("/types/{i}");
            }
            return Err(r);
        }
    }
    let base: Vec<(String, Value)> = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    if f.types.is_empty() {
        if let Some(e) = flex::try_check(&f, &[], &[]).failure {
            return Err(reject_failure(d, &f, &paths, &e));
        }
        check_ports(d, &f, &paths, &[], "defaults")?;
    }
    for (i, t) in f.types.iter().enumerate() {
        crate::cancel::stage("connectors", i, f.types.len());
        check_ports(d, &f, &paths, &t.values, &format!("type {}", t.name))?;
    }
    let mut trials = vec![];
    for (k, t) in d.tests.iter().enumerate() {
        let path = format!("/tests/{k}");
        let body = d.assignments(&path, t)?;
        let v = f.assignments(&body).map_err(|m| rej(&path, "invalid", m))?;
        trials.push(v);
    }
    for (k, o) in flex::flex(&f, &base, &trials).iter().enumerate() {
        if let Some(e) = &o.failure {
            let mut r = reject_failure(d, &f, &paths, e);
            r.test = Some(k);
            if r.path.is_empty() {
                r.path = format!("/tests/{k}");
            }
            return Err(r);
        }
    }
    let sweeps = sweep_limits(&f, &base);
    let notes = f
        .resolve(&base, &[])
        .ok()
        .and_then(|r| f.build(&r, super::Lod::Medium).ok())
        .map(|b| b.notes.into_iter().map(|(s, m)| format!("{s}: {m}")).collect())
        .unwrap_or_default();
    Ok(Accepted {
        text,
        family: f,
        sweeps,
        notes,
    })
}
