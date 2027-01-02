// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Schema choice and the additive post-pass of an authored export: element types with
//! IfcRelDefinesByType, `Pset_*Common` for the families the builders leave without one, and the
//! file header (schema, time stamp). Everything added is derived from the written entities and
//! gets a GlobalId hashed from stable keys (type ids also from the project id, so merged
//! models do not collide). A re-export of the same model is byte-identical when
//! `IfcOptions::timestamp` is set; without it the header carries the current time.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::BufRead;
use web_time::{SystemTime, UNIX_EPOCH};

use super::{ifc2x3, schema_guard};
use crate::ifc::reader::{refs_of, Args, StepFile, Value};
use crate::ifc::schema_graph;
use crate::ifc::step::{compress_guid, hash128, header, header_by, list, r, real, text, TRAILER};

pub use crate::ifc::schema_spec::IfcSchema;

const NONE: &str = "$";

/// Options of [`super::export_ifc_with`].
#[derive(Clone, Debug, Default)]
pub struct IfcOptions {
    pub schema: IfcSchema,
    /// FILE_NAME time stamp (`YYYY-MM-DDThh:mm:ss`); `None` — the current UTC time. Tests pin it.
    pub timestamp: Option<String>,
    /// Triangles instead of exact advanced bodies (smooth sweeps, tapered extrusions), for
    /// receivers without advanced geometry; the export notes how many bodies it changed.
    pub tessellate: bool,
    /// Length unit of the file; the writer's metres are rescaled when it is not the metre.
    /// `None`: the project's length unit (the metre when it has none).
    pub length_unit: Option<super::units::LengthUnit>,
    /// FILE_NAME author and organization; `export_ifc_with` fills them from the project information.
    pub author: String,
    pub organization: String,
}

/// Lines appended after the existing entities.
pub(super) struct Emit {
    next: u32,
    pub lines: Vec<String>,
    /// Properties appended to the property set of the file with that id.
    pub extend: HashMap<u32, Vec<u32>>,
    /// Entities of the file that are left out (property sets merged into another).
    pub dropped: HashSet<u32>,
}

impl Emit {
    pub fn new(next: u32) -> Self {
        Self {
            next,
            lines: vec![],
            extend: HashMap::new(),
            dropped: HashSet::new(),
        }
    }

    /// One line of the DATA section as written: None for a dropped entity, an extended
    /// property set with its added properties (a set's property list is its last attribute).
    pub fn patch_line<'a>(&self, l: &'a str) -> Option<Cow<'a, str>> {
        if self.extend.is_empty() && self.dropped.is_empty() {
            return Some(Cow::Borrowed(l));
        }
        let Some(id) = line_id(l) else {
            return Some(Cow::Borrowed(l));
        };
        if self.dropped.contains(&id) {
            return None;
        }
        match (self.extend.get(&id), l.trim_end().strip_suffix("));")) {
            (Some(add), Some(head)) => {
                let mut out = String::with_capacity(l.len() + add.len() * 8);
                out.push_str(head);
                for (k, p) in add.iter().enumerate() {
                    if k > 0 || !head.ends_with('(') {
                        out.push(',');
                    }
                    out.push_str(&format!("#{p}"));
                }
                out.push_str("));\n");
                Some(Cow::Owned(out))
            }
            _ => Some(Cow::Borrowed(l)),
        }
    }

    pub fn add(&mut self, name: &str, args: &[String]) -> u32 {
        let n = self.next;
        self.next += 1;
        self.lines.push(format!("#{n}={name}({});", args.join(",")));
        n
    }
}

use ddc_geom::to_mm as mm;

fn guid(key: &str) -> String {
    format!("'{}'", compress_guid(hash128(key)))
}

/// Occurrence class, type class, predefined type of the type, label used in generated names.
const TYPE_MAP: &[(&str, &str, &str)] = &[
    ("IFCWALL", "IFCWALLTYPE", ".STANDARD."),
    ("IFCSLAB", "IFCSLABTYPE", ".NOTDEFINED."),
    ("IFCROOF", "IFCROOFTYPE", ".NOTDEFINED."),
    ("IFCCOLUMN", "IFCCOLUMNTYPE", ".NOTDEFINED."),
    ("IFCBEAM", "IFCBEAMTYPE", ".NOTDEFINED."),
    ("IFCDOOR", "IFCDOORTYPE", ".NOTDEFINED."),
    ("IFCWINDOW", "IFCWINDOWTYPE", ".NOTDEFINED."),
];

/// Occurrence class, `Pset_*Common` name, IsExternal (fixed, or None: that of the host wall).
const COMMON: &[(&str, &str, Option<bool>)] = &[
    ("IFCSLAB", "Pset_SlabCommon", Some(false)),
    ("IFCROOF", "Pset_RoofCommon", Some(true)),
    ("IFCSTAIR", "Pset_StairCommon", Some(false)),
    ("IFCRAMP", "Pset_RampCommon", Some(false)),
    ("IFCCURTAINWALL", "Pset_CurtainWallCommon", Some(true)),
    ("IFCCOVERING", "Pset_CoveringCommon", Some(false)),
    ("IFCRAILING", "Pset_RailingCommon", Some(false)),
    ("IFCSPACE", "Pset_SpaceCommon", Some(false)),
    ("IFCDOOR", "Pset_DoorCommon", None),
    ("IFCWINDOW", "Pset_WindowCommon", None),
];

/// Occurrence classes without a type of their own that are typed by the name the builder gave
/// (a run size, a fitting kind): the type class. IFC2X3 has no such types.
const NAME_TYPED: &[(&str, &str)] = &[
    ("IFCPIPESEGMENT", "IFCPIPESEGMENTTYPE"),
    ("IFCDUCTSEGMENT", "IFCDUCTSEGMENTTYPE"),
    ("IFCCABLECARRIERSEGMENT", "IFCCABLECARRIERSEGMENTTYPE"),
    ("IFCPIPEFITTING", "IFCPIPEFITTINGTYPE"),
    ("IFCDUCTFITTING", "IFCDUCTFITTINGTYPE"),
    ("IFCCABLECARRIERFITTING", "IFCCABLECARRIERFITTINGTYPE"),
];

/// Display colour (RGB) of the classes that carry no material: an IfcStyledItem on their body.
const CLASS_COLOURS: &[(&str, [f64; 3])] = &[
    ("IFCPIPESEGMENT", [0.20, 0.60, 0.30]),
    ("IFCPIPEFITTING", [0.15, 0.50, 0.25]),
    ("IFCDUCTSEGMENT", [0.55, 0.70, 0.85]),
    ("IFCDUCTFITTING", [0.45, 0.60, 0.80]),
    ("IFCCABLECARRIERSEGMENT", [0.90, 0.55, 0.10]),
    ("IFCCABLECARRIERFITTING", [0.80, 0.48, 0.08]),
    ("IFCCABLESEGMENT", [0.80, 0.20, 0.20]),
];

struct Group {
    name: String,
    members: Vec<u32>,
    set: Option<u32>,
}

fn flag(v: bool) -> String {
    format!("IFCBOOLEAN({})", if v { ".T." } else { ".F." })
}

fn nones(n: usize) -> impl Iterator<Item = String> {
    (0..n).map(|_| NONE.to_string())
}

/// What the additions of one export share: the parsed file, its class index and the
/// OwnerHistory attribute of every rooted entity added.
struct Pass<'a> {
    f: &'a StepFile,
    by: BTreeMap<&'a str, Vec<u32>>,
    legacy: bool,
    /// `$`, or the owner history IFC2X3 requires on rooted entities.
    own: String,
    /// The project's own id salts the type ids: two projects with a type of the same name
    /// stay apart when their files are merged.
    salt: &'a str,
    schema: IfcSchema,
    kept: &'a Kept,
}

/// Type object an element had in the file it was imported from.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct KeptType {
    pub class: String,
    pub guid: String,
    pub name: String,
}

/// Kept types by the GlobalId of the element.
pub(super) type Kept = HashMap<String, KeptType>;

/// The type of each imported element as the file had it (`IFC.Type*` properties), by the
/// element's imported GlobalId.
pub(super) fn kept_types(model: &ddc_model::Model) -> Kept {
    let sql = "SELECT g.value, c.value, t.value, n.value FROM prop g \
         JOIN prop c ON c.kind=g.kind AND c.ref=g.ref AND c.key='IFC.TypeClass' \
         JOIN prop t ON t.kind=g.kind AND t.ref=g.ref AND t.key=?1 \
         LEFT JOIN prop n ON n.kind=g.kind AND n.ref=g.ref AND n.key='IFC.Type' \
         WHERE g.key='IFC.GlobalId'";
    let Ok(mut st) = model.sql().prepare(sql) else {
        return Kept::new();
    };
    let rows = st.query_map([crate::ifc::import::TYPE_GID], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?))
    });
    let mut out = Kept::new();
    for (g, class, guid, name) in rows.into_iter().flatten().flatten() {
        if crate::ifc::step::is_global_id(&guid) && crate::ifc::step::is_global_id(&g) {
            let name = name.unwrap_or_default();
            out.insert(g, KeptType { class: class.to_ascii_uppercase(), guid, name });
        }
    }
    out
}

/// GlobalIds of the elements whose source file carried `Qto_*` quantity sets: those sets keep
/// their name in IFC2X3, the sets the editor computes are named BaseQuantities.
pub(super) fn file_qto(model: &ddc_model::Model) -> HashSet<String> {
    let sql = "SELECT g.value FROM prop g JOIN prop q ON q.kind=g.kind AND q.ref=g.ref          AND q.key=?1 AND q.value LIKE '%Qto%' WHERE g.key='IFC.GlobalId'";
    let Ok(mut st) = model.sql().prepare(sql) else {
        return HashSet::new();
    };
    let rows = st.query_map([crate::ifc::import::QSETS], |r| r.get::<_, String>(0));
    rows.into_iter().flatten().flatten().collect()
}

/// The type class of `class` in the written schema: IFC2X3 holds door and window types as
/// styles. None when the schema has no such type.
fn type_class_in(class: &str, schema: IfcSchema) -> Option<String> {
    let c = match (class, schema) {
        ("IFCDOORTYPE", IfcSchema::Ifc2x3) => "IFCDOORSTYLE",
        ("IFCWINDOWTYPE", IfcSchema::Ifc2x3) => "IFCWINDOWSTYLE",
        ("IFCDOORSTYLE", IfcSchema::Ifc4 | IfcSchema::Ifc4x3) => "IFCDOORTYPE",
        ("IFCWINDOWSTYLE", IfcSchema::Ifc4 | IfcSchema::Ifc4x3) => "IFCWINDOWTYPE",
        (c, _) => c,
    };
    matches!(super::super::schema_spec::attrs(c, schema.column()), Some(Some(_))).then(|| c.to_string())
}

/// Attributes of a type object of `class` with nothing but its id and name: optional
/// attributes unset, a required enumeration NOTDEFINED (or false). None when a required
/// attribute has no such default.
pub(super) fn bare_type(class: &str, schema: IfcSchema, guid: &str, own: &str, name: &str) -> Option<Vec<String>> {
    use super::super::schema_spec::{attrs, Kind};
    let attrs = attrs(class, schema.column())??;
    let mut a = vec![format!("'{guid}'"), own.to_string(), text(name)];
    for at in attrs.iter().skip(3) {
        a.push(if at.derived {
            "*".into()
        } else if at.optional {
            NONE.into()
        } else {
            match &at.kind {
                Kind::Enum(v) if v.contains(&"NOTDEFINED") => ".NOTDEFINED.".into(),
                Kind::Enum(v) if v.contains(&"F") => ".F.".into(),
                Kind::Str => text(""),
                _ => return None,
            }
        });
    }
    Some(a)
}

/// One use of a property set by an element: the set, its relation, and whether the element
/// owns it alone. `name` is an index in [`SetTable::names`].
struct SetUse {
    owner: u32,
    name: u32,
    set: u32,
    rel: u32,
    exclusive: bool,
}

/// The property sets of a file by (owner, name), in set id order: one flat sorted list.
struct SetTable {
    names: HashMap<String, u32>,
    uses: Vec<SetUse>,
}

impl SetTable {
    /// The sets called `name` on `owner`; empty when it has none.
    fn of(&self, owner: u32, name: &str) -> &[SetUse] {
        let Some(&n) = self.names.get(name) else {
            return &[];
        };
        let key = (owner, n);
        let a = self.uses.partition_point(|u| (u.owner, u.name) < key);
        let len = self.uses[a..].partition_point(|u| (u.owner, u.name) == key);
        &self.uses[a..a + len]
    }

    /// The uses of each (owner, name).
    fn groups(&self) -> impl Iterator<Item = &[SetUse]> {
        self.uses.chunk_by(|a, b| (a.owner, a.name) == (b.owner, b.name))
    }
}

/// Arguments of entity `id`, empty when there is none. A streamed file serves them from a
/// bounded cache: the pass reads every relation and set of the file and must not keep them.
fn row(f: &StepFile, id: u32) -> Args<'_> {
    f.leaf(id).unwrap_or(Args::Borrowed(&[]))
}

/// String attribute `i` of entity `id`.
fn str_of(f: &StepFile, id: u32, i: usize) -> Option<String> {
    row(f, id).get(i).and_then(Value::as_str).map(str::to_string)
}

/// The classes [`Pass`] looks up by name; the rest of the file (geometry) is not listed.
fn looked_up(class: &str) -> bool {
    class.starts_with("IFCREL")
        || class == "IFCSTYLEDITEM"
        || TYPE_MAP.iter().any(|t| t.0 == class)
        || NAME_TYPED.iter().any(|t| t.0 == class)
        || COMMON.iter().any(|t| t.0 == class)
        || CLASS_COLOURS.iter().any(|t| t.0 == class)
}

/// A property set of single values on `target`: `props` are (name, typed value), `own` the
/// owner history attribute.
pub(super) fn add_pset(
    e: &mut Emit,
    own: &str,
    key: &str,
    name: &str,
    props: &[(&str, String)],
    target: u32,
) {
    add_pset_in(e, own, key, name, props, None, target);
}

/// [`add_pset`] whose lengths are in the unit entity `len_unit`, whatever the project unit is.
pub(super) fn add_pset_in(
    e: &mut Emit,
    own: &str,
    key: &str,
    name: &str,
    props: &[(&str, String)],
    len_unit: Option<u32>,
    target: u32,
) {
    let ids: Vec<u32> = props
        .iter()
        .map(|(n, v)| {
            let unit = len_unit.filter(|_| v.starts_with("IFCLENGTHMEASURE(")).map_or(NONE.into(), r);
            let a = [text(n), NONE.into(), v.clone(), unit];
            e.add("IFCPROPERTYSINGLEVALUE", &a)
        })
        .collect();
    let set_args = [guid(key), own.into(), text(name), NONE.into(), list(&ids)];
    let set = e.add("IFCPROPERTYSET", &set_args);
    let rel = [guid(&format!("{key}:rel")), own.into(), NONE.into(), NONE.into()];
    let mut rel = rel.to_vec();
    rel.extend([list(&[target]), r(set)]);
    e.add("IFCRELDEFINESBYPROPERTIES", &rel);
}

impl Pass<'_> {
    fn all(&self, class: &str) -> &[u32] {
        self.by.get(class).map_or(&[][..], Vec::as_slice)
    }

    /// `a[key_at] -> a[val_at]` over the relations of `class`.
    fn link(&self, class: &str, key_at: usize, val_at: usize) -> HashMap<u32, u32> {
        let mut m = HashMap::new();
        for &rel in self.all(class) {
            let a = row(self.f, rel);
            if let (Some(k), Some(v)) = (
                a.get(key_at).and_then(Value::as_ref),
                a.get(val_at).and_then(Value::as_ref),
            ) {
                m.insert(k, v);
            }
        }
        m
    }

    /// A rooted entity: GlobalId hashed from `key`, owner history, then `rest`.
    fn rooted(&self, e: &mut Emit, class: &str, key: &str, rest: Vec<String>) -> u32 {
        let mut a = vec![guid(key), self.own.clone()];
        a.extend(rest);
        e.add(class, &a)
    }

    /// A relationship without name and description.
    fn rel(&self, e: &mut Emit, class: &str, key: &str, ends: [String; 2]) -> u32 {
        let mut rest: Vec<String> = nones(2).collect();
        rest.extend(ends);
        self.rooted(e, class, key, rest)
    }

    /// Layer set of each element, through IfcRelAssociatesMaterial.
    fn layer_sets(&self) -> HashMap<u32, u32> {
        let mut set_of = HashMap::new();
        for &rel in self.all("IFCRELASSOCIATESMATERIAL") {
            let a = row(self.f, rel);
            let Some(mat) = a.get(5).and_then(Value::as_ref) else {
                continue;
            };
            let set = match self.f.type_of(mat) {
                Some("IFCMATERIALLAYERSETUSAGE") => {
                    row(self.f, mat).first().and_then(Value::as_ref)
                }
                Some("IFCMATERIALLAYERSET") => Some(mat),
                _ => None,
            };
            if let Some(set) = set {
                for el in refs_of(a.get(4)) {
                    set_of.insert(el, set);
                }
            }
        }
        set_of
    }

    /// Elements of `class` without a type, grouped by what makes them one type.
    fn groups(
        &self,
        class: &str,
        set_of: &HashMap<u32, u32>,
        typed: &HashSet<u32>,
    ) -> BTreeMap<String, Group> {
        let f = self.f;
        let mut groups: BTreeMap<String, Group> = BTreeMap::new();
        for &el in self.all(class) {
            if typed.contains(&el) {
                continue;
            }
            let a = row(f, el);
            let (key, name, set) = if let Some(&set) = set_of.get(&el) {
                let n = str_of(f, set, 1).filter(|n| !n.is_empty());
                (
                    format!("ls{set}"),
                    n.unwrap_or_else(|| "Layered".into()),
                    Some(set),
                )
            } else if class == "IFCDOOR" || class == "IFCWINDOW" {
                let (h, w) = (
                    a.get(8).and_then(Value::as_f64),
                    a.get(9).and_then(Value::as_f64),
                );
                let (Some(h), Some(w)) = (h, w) else { continue };
                let label = if class == "IFCDOOR" { "Door" } else { "Window" };
                (
                    format!("d{}x{}", mm(w), mm(h)),
                    format!("{label} {}x{}", mm(w), mm(h)),
                    None,
                )
            } else if let Some(o) = a.get(4).and_then(Value::as_str).filter(|o| !o.is_empty()) {
                (format!("o{o}"), o.to_string(), None)
            } else {
                continue;
            };
            let g = Group {
                name,
                members: vec![],
                set,
            };
            groups.entry(key).or_insert(g).members.push(el);
        }
        groups
    }

    /// The type entity of one group, its material association and IfcRelDefinesByType. `gid`:
    /// the GlobalId the type had in an imported file, else one hashed from `key`.
    fn add_type(&self, e: &mut Emit, kind: (&str, &str, &str), key: &str, g: &Group, gid: Option<&str>) {
        let (class, type_class, predefined) = kind;
        let opening = class == "IFCDOOR" || class == "IFCWINDOW";
        let mut rest: Vec<String> = vec![text(&g.name)];
        let type_class = match (opening, self.legacy) {
            // IFC2X3 holds doors and windows as styles
            (true, true) => {
                rest.extend(nones(5));
                rest.extend([".NOTDEFINED.", ".NOTDEFINED.", ".F.", ".F."].map(String::from));
                if class == "IFCDOOR" {
                    "IFCDOORSTYLE"
                } else {
                    "IFCWINDOWSTYLE"
                }
            }
            (true, false) => {
                rest.extend(nones(6));
                rest.extend([predefined, ".NOTDEFINED.", ".F."].map(String::from));
                rest.push(NONE.into());
                type_class
            }
            (false, _) => {
                rest.extend(nones(6));
                rest.push(predefined.into());
                type_class
            }
        };
        let ty = match gid {
            Some(gid) => {
                let mut a = vec![format!("'{gid}'"), self.own.clone()];
                a.extend(rest);
                e.add(type_class, &a)
            }
            None => self.rooted(e, type_class, key, rest),
        };
        if let Some(set) = g.set {
            let ends = [list(&[ty]), r(set)];
            self.rel(e, "IFCRELASSOCIATESMATERIAL", &format!("{key}:mat"), ends);
        }
        let ends = [list(&g.members), r(ty)];
        self.rel(e, "IFCRELDEFINESBYTYPE", &format!("{key}:rel"), ends);
    }

    /// Element types (with material layer set and IfcRelDefinesByType); the type name of each
    /// element that got one.
    fn element_types(&self, e: &mut Emit) -> HashMap<u32, String> {
        let set_of = self.layer_sets();
        let mut typed: HashSet<u32> = HashSet::new();
        for &rel in self.all("IFCRELDEFINESBYTYPE") {
            typed.extend(refs_of(row(self.f, rel).get(4)));
        }
        let mut used: BTreeSet<String> = BTreeSet::new();
        let mut type_name: HashMap<u32, String> = HashMap::new();
        self.kept_types(e, &set_of, &mut typed, &mut type_name);
        for &(class, type_class, predefined) in TYPE_MAP {
            // IFC2X3 has no roof type
            if self.legacy && class == "IFCROOF" {
                continue;
            }
            for g in self.groups(class, &set_of, &typed).into_values() {
                let mut key = format!("type:{}:{class}:{}", self.salt, g.name);
                let mut n = 1;
                while !used.insert(key.clone()) {
                    n += 1;
                    key = format!("type:{}:{class}:{}:{n}", self.salt, g.name);
                }
                self.add_type(e, (class, type_class, predefined), &key, &g, None);
                for m in g.members {
                    type_name.insert(m, g.name.clone());
                }
            }
        }
        if !self.legacy {
            for &(class, type_class) in NAME_TYPED {
                let mut by: BTreeMap<(String, String), Group> = BTreeMap::new();
                for &el in self.all(class) {
                    if typed.contains(&el) {
                        continue;
                    }
                    let a = row(self.f, el);
                    let Some(name) = a.get(2).and_then(Value::as_str).filter(|n| !n.is_empty())
                    else {
                        continue;
                    };
                    let pre = match a.get(8) {
                        Some(Value::Enum(t)) => format!(".{t}."),
                        _ => ".NOTDEFINED.".to_string(),
                    };
                    by.entry((name.to_string(), pre))
                        .or_insert_with(|| Group {
                            name: name.to_string(),
                            members: vec![],
                            set: None,
                        })
                        .members
                        .push(el);
                }
                for ((_, pre), g) in by {
                    let mut key = format!("type:{}:{class}:{}:{pre}", self.salt, g.name);
                    let mut n = 1;
                    while !used.insert(key.clone()) {
                        n += 1;
                        key = format!("type:{}:{class}:{}:{pre}:{n}", self.salt, g.name);
                    }
                    self.add_type(e, (class, type_class, &pre), &key, &g, None);
                    for m in g.members {
                        type_name.insert(m, g.name.clone());
                    }
                }
            }
        }
        type_name
    }

    /// A display colour on the body of every element that has no material (a material carries
    /// the colour itself, and an item style would override it). IFC2X3 styles differ: left out.
    fn geometry_styles(&self, e: &mut Emit) {
        if self.legacy {
            return;
        }
        let f = self.f;
        let mut has_material: HashSet<u32> = HashSet::new();
        for &rel in self.all("IFCRELASSOCIATESMATERIAL") {
            has_material.extend(refs_of(row(f, rel).get(4)));
        }
        let mut styled: HashSet<u32> = self
            .all("IFCSTYLEDITEM")
            .iter()
            .filter_map(|&s| row(f, s).first().and_then(Value::as_ref))
            .collect();
        for &(class, [red, green, blue]) in CLASS_COLOURS {
            let mut style: Option<u32> = None;
            for &el in self.all(class) {
                if has_material.contains(&el) {
                    continue;
                }
                let Some(shape) = row(f, el).get(6).and_then(Value::as_ref) else {
                    continue;
                };
                if f.type_of(shape) != Some("IFCPRODUCTDEFINITIONSHAPE") {
                    continue;
                }
                for rep in refs_of(row(f, shape).get(2)) {
                    if f.type_of(rep) != Some("IFCSHAPEREPRESENTATION")
                        || str_of(f, rep, 1).as_deref() != Some("Body")
                    {
                        continue;
                    }
                    for item in refs_of(row(f, rep).get(3)) {
                        if !styled.insert(item) {
                            continue;
                        }
                        let st = *style.get_or_insert_with(|| {
                            let col = e.add(
                                "IFCCOLOURRGB",
                                &[NONE.into(), real(red), real(green), real(blue)],
                            );
                            let render = e.add(
                                "IFCSURFACESTYLERENDERING",
                                &[
                                    r(col),
                                    real(0.0),
                                    NONE.into(),
                                    NONE.into(),
                                    NONE.into(),
                                    NONE.into(),
                                    NONE.into(),
                                    NONE.into(),
                                    ".NOTDEFINED.".into(),
                                ],
                            );
                            e.add(
                                "IFCSURFACESTYLE",
                                &[text(class), ".BOTH.".into(), list(&[render])],
                            )
                        });
                        e.add("IFCSTYLEDITEM", &[r(item), list(&[st]), NONE.into()]);
                    }
                }
            }
        }
    }

    /// The types imported elements had in their file, with the file's GlobalId and name, for
    /// the elements that kept their own GlobalId. A type id already used in this file is not
    /// taken again; those elements get a generated type.
    fn kept_types(
        &self,
        e: &mut Emit,
        set_of: &HashMap<u32, u32>,
        typed: &mut HashSet<u32>,
        type_name: &mut HashMap<u32, String>,
    ) {
        if self.kept.is_empty() {
            return;
        }
        let f = self.f;
        let mut ids: HashSet<String> = HashSet::new();
        let mut groups: BTreeMap<&str, (String, &KeptType, Group)> = BTreeMap::new();
        for (id, class) in f.iter() {
            let a = row(f, id);
            let Some(g) = a.first().and_then(Value::as_str) else { continue };
            // only GlobalIds are asked for below
            if crate::ifc::step::is_global_id(g) {
                ids.insert(g.to_string());
            }
            if typed.contains(&id) || class.starts_with("IFCREL") {
                continue;
            }
            let Some(k) = self.kept.get(g) else { continue };
            let Some(tc) = type_class_in(&k.class, self.schema) else { continue };
            let (_, _, gr) = groups.entry(k.guid.as_str()).or_insert_with(|| {
                (tc, k, Group { name: k.name.clone(), members: vec![], set: None })
            });
            gr.members.push(id);
            if gr.set.is_none() {
                gr.set = set_of.get(&id).copied();
            }
        }
        for (gid, (tc, k, g)) in groups {
            if ids.contains(gid) {
                continue;
            }
            let occ = f.type_of(g.members[0]).unwrap_or_default();
            // MEP classes are typed by name and predefined type (see `element_types`)
            let pre = match row(f, g.members[0]).get(8) {
                Some(Value::Enum(t)) => format!(".{t}."),
                _ => ".NOTDEFINED.".to_string(),
            };
            let named = NAME_TYPED.iter().find(|t| t.0 == occ && t.1 == tc).map(|t| (t.0, t.1, pre.as_str()));
            let std = named.or_else(|| {
                TYPE_MAP
                    .iter()
                    .find(|t| t.0 == occ && (t.1 == tc || type_class_in(t.1, IfcSchema::Ifc2x3).as_deref() == Some(tc.as_str())))
                    .copied()
            });
            match std {
                Some(kind) => self.add_type(e, kind, gid, &g, Some(gid)),
                None => {
                    let Some(a) = bare_type(&tc, self.schema, gid, &self.own, &k.name) else {
                        continue;
                    };
                    let ty = e.add(&tc, &a);
                    let ends = [list(&g.members), r(ty)];
                    self.rel(e, "IFCRELDEFINESBYTYPE", &format!("kept:{gid}:rel"), ends);
                }
            }
            for m in g.members {
                typed.insert(m);
                type_name.insert(m, k.name.clone());
            }
        }
    }

    /// IsExternal of walls, from their stored `Pset_WallCommon`.
    fn wall_externals(&self) -> HashMap<u32, bool> {
        let f = self.f;
        let mut wall_ext: HashMap<u32, bool> = HashMap::new();
        for &rel in self.all("IFCRELDEFINESBYPROPERTIES") {
            let a = row(f, rel);
            let Some(def) = a.get(5).and_then(Value::as_ref) else {
                continue;
            };
            let wall_set = f.type_of(def) == Some("IFCPROPERTYSET")
                && str_of(f, def, 2).as_deref() == Some("Pset_WallCommon");
            if !wall_set {
                continue;
            }
            for p in refs_of(row(f, def).get(4)) {
                let pa = row(f, p);
                if pa.first().and_then(Value::as_str) != Some("IsExternal") {
                    continue;
                }
                if let Some(Value::Typed(_, v)) = pa.get(2) {
                    if let Some(Value::Enum(t)) = v.first() {
                        for o in refs_of(a.get(4)) {
                            wall_ext.insert(o, t == "T");
                        }
                    }
                }
            }
        }
        wall_ext
    }

    /// The property sets of the file by (owner, name), in set id order. `exclusive`: the set
    /// has one owner and one relation, so it may be extended or merged for that owner alone.
    fn set_table(&self) -> SetTable {
        let f = self.f;
        let rels = self.all("IFCRELDEFINESBYPROPERTIES");
        let mut used: HashMap<u32, u32> = HashMap::new();
        let mut owned = 0;
        for &rel in rels {
            let a = row(f, rel);
            if let Some(set) = a.get(5).and_then(Value::as_ref) {
                *used.entry(set).or_default() += 1;
                owned += refs_of(a.get(4)).len();
            }
        }
        let mut names: HashMap<String, u32> = HashMap::new();
        let mut uses: Vec<SetUse> = Vec::with_capacity(owned);
        for &rel in rels {
            let a = row(f, rel);
            let Some(set) = a.get(5).and_then(Value::as_ref) else {
                continue;
            };
            let quantities = f.type_of(set) == Some("IFCELEMENTQUANTITY");
            if f.type_of(set) != Some("IFCPROPERTYSET") && !quantities {
                continue;
            }
            let Some(name) = str_of(f, set, 2) else {
                continue;
            };
            // a quantity set never merges with a property set of the same name
            let name = if quantities { format!("Q:{name}") } else { name };
            let next = names.len() as u32;
            let name = *names.entry(name).or_insert(next);
            let owners = refs_of(a.get(4));
            let exclusive = owners.len() == 1 && used[&set] == 1;
            uses.extend(owners.into_iter().map(|owner| SetUse { owner, name, set, rel, exclusive }));
        }
        // stable: the uses of one set stay in relation order
        uses.sort_by_key(|u| (u.owner, u.name, u.set));
        SetTable { names, uses }
    }

    /// The missing `Pset_*Common` of every element of the families in [`COMMON`]. A set of
    /// that name the element owns alone gets the properties it lacks; a set shared with other
    /// elements is not changed (the value belongs to this element only), so the element gets
    /// its own set with what the shared ones lack.
    fn common_sets(&self, e: &mut Emit, type_name: &HashMap<u32, String>, table: &SetTable) {
        let f = self.f;
        let wall_ext = self.wall_externals();
        let host_of_open = self.link("IFCRELVOIDSELEMENT", 5, 4);
        let open_of_fill = self.link("IFCRELFILLSELEMENT", 5, 4);
        for &(class, pset, ext) in COMMON {
            for &el in self.all(class) {
                let at = row(f, el);
                let Some(owner_guid) = at.first().and_then(Value::as_str) else {
                    continue;
                };
                let label = type_name
                    .get(&el)
                    .map(String::as_str)
                    .or_else(|| at.get(2).and_then(Value::as_str))
                    .unwrap_or_default();
                let external = ext.unwrap_or_else(|| {
                    open_of_fill
                        .get(&el)
                        .and_then(|o| host_of_open.get(o))
                        .and_then(|h| wall_ext.get(h))
                        .copied()
                        .unwrap_or(false)
                });
                let mut props = vec![];
                if !label.is_empty() {
                    props.push(("Reference", format!("IFCIDENTIFIER({})", text(label))));
                }
                props.push(("IsExternal", flag(external)));
                let uses = table.of(el, pset);
                let keeper = uses.iter().find(|x| x.exclusive).map(|x| x.set);
                let mut have: HashSet<String> = HashSet::new();
                for u in uses {
                    have.extend(self.prop_names(u.set));
                }
                if let Some(add) = keeper.and_then(|k| e.extend.get(&k)) {
                    have.extend(add.iter().filter_map(|&p| str_of(f, p, 0)));
                }
                let lacking: Vec<(&str, String)> =
                    props.into_iter().filter(|(n, _)| !have.contains(*n)).collect();
                match (keeper, !uses.is_empty()) {
                    (_, false) => {
                        let key = format!("pset:{pset}:{owner_guid}");
                        add_pset(e, &self.own, &key, pset, &lacking, el);
                    }
                    (Some(set), _) => {
                        for (n, v) in lacking {
                            let a = [text(n), NONE.into(), v, NONE.into()];
                            let p = e.add("IFCPROPERTYSINGLEVALUE", &a);
                            e.extend.entry(set).or_default().push(p);
                        }
                    }
                    (None, true) if !lacking.is_empty() => {
                        let key = format!("pset:{pset}:{owner_guid}:own");
                        add_pset(e, &self.own, &key, pset, &lacking, el);
                    }
                    (None, true) => {}
                }
            }
        }
    }

    /// The properties of a property set, the quantities of a quantity set.
    fn members(&self, set: u32) -> Vec<u32> {
        let ix = if self.f.type_of(set) == Some("IFCELEMENTQUANTITY") { 5 } else { 4 };
        refs_of(row(self.f, set).get(ix))
    }

    /// Names of the properties of property set `set`.
    fn prop_names(&self, set: u32) -> HashSet<String> {
        self.members(set).into_iter().filter_map(|p| str_of(self.f, p, 0)).collect()
    }

    /// Several sets of one name that one element owns alone become one: the lowest id keeps
    /// its properties and takes those of the others it lacks (by name); the others are left
    /// out. [`Pass::set_table`] is the one source for which set of an element is the kept one.
    fn merge_duplicates(&self, e: &mut Emit, table: &SetTable) {
        let f = self.f;
        for uses in table.groups() {
            let mut own = uses.iter().filter(|u| u.exclusive);
            let Some(keep) = own.next().map(|u| u.set) else {
                continue;
            };
            let mut own = own.peekable();
            if own.peek().is_none() {
                continue;
            }
            let mut names = self.prop_names(keep);
            for u in own {
                for p in self.members(u.set) {
                    if str_of(f, p, 0).is_some_and(|n| names.insert(n)) {
                        e.extend.entry(keep).or_default().push(p);
                    } else {
                        e.dropped.insert(p);
                    }
                }
                e.dropped.extend([u.set, u.rel]);
            }
        }
    }
}

/// Types (with material layer set and IfcRelDefinesByType) and the missing common sets.
/// `owner` is the owner history of the entities added (IFC2X3 only).
pub(super) fn enrich(f: &StepFile, e: &mut Emit, owner: Option<u32>, salt: &str, schema: IfcSchema, kept: &Kept) {
    // the project's GlobalId survives an import, the model's project_uid does not
    let project = f.iter().find(|(_, c)| *c == "IFCPROJECT").and_then(|(id, _)| f.str_at(id, 0));
    let salt = project.filter(|g| crate::ifc::step::is_global_id(g)).unwrap_or(salt);
    let mut by: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for (id, class) in f.iter().filter(|(_, c)| looked_up(c)) {
        by.entry(class).or_default().push(id);
    }
    let pass = Pass {
        f,
        by,
        legacy: owner.is_some(),
        own: owner.map_or_else(|| NONE.into(), |o| format!("#{o}")),
        salt,
        schema,
        kept,
    };
    let type_name = pass.element_types(e);
    let table = pass.set_table();
    pass.merge_duplicates(e, &table);
    pass.common_sets(e, &type_name, &table);
    pass.geometry_styles(e);
}

/// Stable id of the model's project (`meta.project_uid`, set when the file is created); empty
/// when the model has none.
pub(super) fn project_salt(model: &ddc_model::Model) -> String {
    model
        .sql()
        .query_row("SELECT value FROM meta WHERE key='project_uid'", [], |r| {
            r.get::<_, rusqlite::types::Value>(0)
        })
        .map(|v| match v {
            rusqlite::types::Value::Integer(i) => i.to_string(),
            rusqlite::types::Value::Text(t) => t,
            _ => String::new(),
        })
        .unwrap_or_default()
}

/// UTC time as `YYYY-MM-DDThh:mm:ss`.
fn now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Geographic element classes and the attribute that names a user-defined kind (ObjectType of
/// the occurrence, ElementType of the type).
const IFC4X3_ENUM: [(&str, &str); 2] =
    [("IFCGEOGRAPHICELEMENT", "ObjectType"), ("IFCGEOGRAPHICELEMENTTYPE", "ElementType")];

/// Entity id of a DATA line (`#12=...`).
pub(super) fn line_id(l: &str) -> Option<u32> {
    l.strip_prefix('#')
        .and_then(|r| r.split_once('='))
        .and_then(|(n, _)| n.parse::<u32>().ok())
}

/// Where the post-pass writes its text, piece by piece, so the file is never held whole.
pub(super) trait Put {
    fn put(&mut self, s: &str);
    /// The writer failed or was cancelled: what comes next is dropped, so stop early.
    fn stopped(&self) -> bool {
        false
    }
}

impl Put for String {
    fn put(&mut self, s: &str) {
        self.push_str(s);
    }
}

/// The builders write the IFC4X3 shape. For IFC4 the entities of the classes that IFC4X3 gave one
/// more last attribute (`schema_graph::added_last_attr`) are written again without it, and a
/// plant is USERDEFINED and names itself `Vegetation`: IFC4 has no VEGETATION geographic element.
/// In both schemas an element or type the schema does not allow is fitted to it.
struct SchemaFix {
    schema: IfcSchema,
    cut: HashSet<u32>,
    named: HashMap<u32, usize>,
    unfit: HashSet<u32>,
}

impl SchemaFix {
    fn new(f: &StepFile, schema: IfcSchema) -> Self {
        let mut x = Self { schema, cut: HashSet::new(), named: HashMap::new(), unfit: HashSet::new() };
        let older = schema == IfcSchema::Ifc4;
        let shorter: HashSet<&str> =
            schema_graph::added_last_attr().iter().copied().filter(|_| older).collect();
        let mut checked: HashMap<&str, bool> = HashMap::new();
        for (id, class) in f.iter() {
            if shorter.contains(class) {
                x.cut.insert(id);
            } else if let Some(&(c, a)) = IFC4X3_ENUM.iter().find(|x| older && x.0 == class) {
                let veg = matches!(row(f, id).last(), Some(Value::Enum(e)) if e == "VEGETATION");
                if let Some(k) = schema_graph::attr_index(c, a).filter(|_| veg) {
                    x.named.insert(id, k);
                }
            }
            let look = *checked.entry(class).or_insert_with(|| schema_guard::checked(class));
            if look && schema_guard::fit(class, &mut x.shaped(f, id), schema).1 {
                x.unfit.insert(id);
            }
        }
        x
    }

    /// Attributes of `id` with the known differences of the schema applied.
    fn shaped(&self, f: &StepFile, id: u32) -> Vec<Value> {
        let mut a = row(f, id).to_vec();
        if let Some(&k) = self.named.get(&id) {
            if let Some(x) = a.get_mut(k) {
                *x = Value::Str("Vegetation".into());
            }
            if let Some(x) = a.last_mut() {
                *x = Value::Enum("USERDEFINED".into());
            }
        } else if self.cut.contains(&id) {
            a.pop();
        }
        a
    }

    fn line(&self, f: &StepFile, l: &str, out: &mut dyn Put) {
        let mine = |id: &u32| self.cut.contains(id) || self.named.contains_key(id) || self.unfit.contains(id);
        let Some(id) = line_id(l).filter(mine) else {
            out.put(l);
            return;
        };
        let mut a = self.shaped(f, id);
        let mut class = f.type_of(id).unwrap_or_default();
        if self.unfit.contains(&id) {
            class = schema_guard::fit(class, &mut a, self.schema).0;
        }
        out.put(&ifc2x3::line(id, class, &a));
        out.put("\n");
    }
}

/// Calls `each` with every DATA line of an exported file (newline kept) until it says stop;
/// the file must end with the trailer.
fn data_lines(src: &mut dyn BufRead, each: &mut dyn FnMut(&str) -> bool) -> Result<(), String> {
    fn next(src: &mut dyn BufRead, l: &mut String) -> Result<usize, String> {
        l.clear();
        src.read_line(l).map_err(|e| format!("post-pass: {e}"))
    }
    let mut l = String::new();
    loop {
        if next(src, &mut l)? == 0 {
            return Err("post-pass: no DATA section".into());
        }
        if l == "DATA;\n" {
            break;
        }
    }
    loop {
        if next(src, &mut l)? == 0 {
            return Err("post-pass: file has no trailer".into());
        }
        if l == "ENDSEC;\n" {
            break;
        }
        if !each(&l) {
            return Ok(());
        }
    }
    let mut tail = l.clone();
    while tail.len() <= TRAILER.len() && next(src, &mut l)? > 0 {
        tail.push_str(&l);
    }
    if tail != TRAILER {
        return Err("post-pass: file has no trailer".into());
    }
    Ok(())
}

/// The first half of the post-pass: types and common sets of the exported entities, not
/// written yet.
pub(super) struct Enriched {
    e: Emit,
    owner: Option<u32>,
}

pub(super) fn enriched(f: &StepFile, opts: &IfcOptions, salt: &str, kept: &Kept) -> Enriched {
    let mut e = Emit::new(f.iter().map(|(id, _)| id).max().unwrap_or(0) + 1);
    let owner = (opts.schema == IfcSchema::Ifc2x3).then(|| ifc2x3::owner_history(&mut e));
    enrich(f, &mut e, owner, salt, opts.schema, kept);
    Enriched { e, owner }
}

/// The second half: the file `f` (read again line by line from `src`) with the header set for
/// `opts`, what [`enriched`] added and the entities converted for the schema, written to `out`
/// as it is made. Returns the notes of the conversion.
pub(super) fn write_into(
    f: &StepFile,
    en: Enriched,
    src: &mut dyn BufRead,
    opts: &IfcOptions,
    file_name: &str,
    file_qto: &HashSet<String>,
    out: &mut dyn Put,
) -> Result<Vec<String>, String> {
    let Enriched { mut e, owner } = en;
    let stamp = opts.timestamp.clone().unwrap_or_else(now_iso);
    out.put(&header_by(file_name, opts.schema, &stamp, &opts.author, &opts.organization));
    let mut notes = vec![];
    match owner {
        Some(oh) => ifc2x3::downgrade(f, &mut e, oh, out, &mut notes, file_qto),
        None => {
            let fix = SchemaFix::new(f, opts.schema);
            data_lines(src, &mut |l| {
                if let Some(l) = e.patch_line(l) {
                    fix.line(f, &l, &mut *out);
                }
                !out.stopped()
            })?;
        }
    }
    for l in &e.lines {
        if out.stopped() {
            break;
        }
        out.put(l);
        out.put("\n");
    }
    out.put(TRAILER);
    Ok(notes)
}

/// The exported `text_in` with types and common sets added, the header set for `opts`, and
/// the entities converted for IFC2X3 when asked. `file_name` goes into the header.
pub(super) fn apply(
    text_in: &str,
    opts: &IfcOptions,
    file_name: &str,
    salt: &str,
) -> Result<(String, Vec<String>), String> {
    apply_kept(text_in, opts, file_name, salt, &Kept::new(), &[], &HashSet::new())
}

/// [`apply`]; imported elements get back the types of their file (`kept`).
pub(super) fn apply_kept(
    text_in: &str,
    opts: &IfcOptions,
    file_name: &str,
    salt: &str,
    kept: &Kept,
    foreign: &[crate::ifc::foreign::Unit],
    file_qto: &HashSet<String>,
) -> Result<(String, Vec<String>), String> {
    let foreign = crate::ifc::foreign::for_schema(foreign, opts.schema);
    let merged = super::foreign::apply(text_in, &foreign, kept)?;
    let text_in: &str = &merged;
    let f = StepFile::parse(text_in.as_bytes()).map_err(|e| format!("post-pass: {e}"))?;
    let en = enriched(&f, opts, salt, kept);
    let mut out = String::with_capacity(text_in.len() + en.e.lines.len() * 120 + 1024);
    let mut notes = write_into(&f, en, &mut text_in.as_bytes(), opts, file_name, file_qto, &mut out)?;
    let unit = opts.length_unit.unwrap_or_default();
    if unit != super::units::LengthUnit::Metre {
        match super::units::convert(&out, unit) {
            Ok(t) => out = t,
            Err(why) => notes.push(format!("length unit {unit:?} not applied, the file stays in metres: {why}")),
        }
    }
    Ok((out, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(data: &str) -> String {
        let head = header("m.ifc", IfcSchema::Ifc4x3, "2026-01-01T00:00:00");
        // the exporter writes one entity per line starting at column 0; indentation of a
        // multi-line literal is not part of the file
        let data: String = data.lines().map(|l| format!("{}\n", l.trim_start())).collect();
        format!("{head}{data}{TRAILER}")
    }

    fn sets_of_one_name() -> String {
        file(
            "#1=IFCFURNISHINGELEMENT('g1',$,'F',$,$,$,$,$,$);\n\
             #2=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('a'),$);\n\
             #3=IFCPROPERTYSINGLEVALUE('B',$,IFCLABEL('b'),$);\n\
             #4=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('x'),$);\n\
             #5=IFCPROPERTYSET('s1',$,'Pset_X',$,(#2));\n\
             #6=IFCRELDEFINESBYPROPERTIES('r1',$,$,$,(#1),#5);\n\
             #7=IFCPROPERTYSET('s2',$,'Pset_X',$,(#3,#4));\n\
             #8=IFCRELDEFINESBYPROPERTIES('r2',$,$,$,(#1),#7);\n",
        )
    }

    #[test]
    fn sets_of_one_name_on_one_element_are_merged_without_duplicate_properties() {
        let opts = |schema| IfcOptions {
            schema,
            timestamp: Some("2026-01-01T00:00:00".into()),
            ..Default::default()
        };
        for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
            let (out, _) = apply(&sets_of_one_name(), &opts(schema), "m.ifc", "").unwrap();
            assert_eq!(out.matches("=IFCPROPERTYSET(").count(), 1, "{schema:?}");
            assert_eq!(out.matches("=IFCRELDEFINESBYPROPERTIES(").count(), 1, "{schema:?}");
            let set = out.lines().find(|l| l.contains("=IFCPROPERTYSET(")).unwrap();
            assert!(set.ends_with("(#2,#3));"), "{set}");
            // the second 'A' lost to the first, and the dropped entities are gone
            assert!(!out.contains("#4=") && !out.contains("#7="), "{schema:?}");
            assert!(StepFile::parse(out.as_bytes()).is_ok(), "{schema:?}");
        }
    }
    fn opts(schema: IfcSchema) -> IfcOptions {
        IfcOptions {
            schema,
            timestamp: Some("2026-01-01T00:00:00".into()),
            ..Default::default()
        }
    }

    /// Property names of every set called `name` in `out`.
    fn sets_named(out: &str, name: &str) -> Vec<Vec<String>> {
        let f = StepFile::parse(out.as_bytes()).unwrap();
        let by = f.by_class();
        let sets = by.get("IFCPROPERTYSET").cloned().unwrap_or_default();
        sets.into_iter()
            .filter(|&s| f.str_at(s, 2) == Some(name))
            .map(|s| {
                refs_of(f.args(s).get(4))
                    .into_iter()
                    .map(|p| f.str_at(p, 0).unwrap_or_default().to_string())
                    .collect()
            })
            .collect()
    }

    /// Every `#n` used on the right of a line is defined in the file.
    fn assert_no_dangling(out: &str) {
        let defined: HashSet<&str> =
            out.lines().filter_map(|l| l.split_once('=')).map(|x| x.0).collect();
        for l in out.lines().filter(|l| l.starts_with('#')) {
            let rhs = l.split_once('=').unwrap().1;
            for part in rhs.split('#').skip(1) {
                let n: String = part.chars().take_while(char::is_ascii_digit).collect();
                assert!(defined.contains(format!("#{n}").as_str()), "dangling #{n} in {l}");
            }
        }
    }

    #[test]
    fn the_kept_set_is_the_lowest_id_whatever_the_relation_order() {
        let text = file(
            "#1=IFCSTAIR('g1',$,'S',$,$,$,$,$,$);
             #2=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('a'),$);
             #3=IFCPROPERTYSINGLEVALUE('B',$,IFCLABEL('b'),$);
             #4=IFCPROPERTYSINGLEVALUE('A',$,IFCLABEL('x'),$);
             #5=IFCPROPERTYSET('s1',$,'Pset_StairCommon',$,(#3));
             #6=IFCPROPERTYSET('s2',$,'Pset_StairCommon',$,(#2,#4));
             #7=IFCRELDEFINESBYPROPERTIES('r1',$,$,$,(#1),#6);
             #8=IFCRELDEFINESBYPROPERTIES('r2',$,$,$,(#1),#5);
",
        );
        for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3] {
            let (out, _) = apply(&text, &opts(schema), "m.ifc", "").unwrap();
            let sets = sets_named(&out, "Pset_StairCommon");
            assert_eq!(sets.len(), 1, "{schema:?}: {sets:?}");
            let mut names = sets[0].clone();
            names.sort();
            assert_eq!(names, ["A", "B", "IsExternal", "Reference"], "{schema:?}");
            assert!(!out.contains("#4=") && !out.contains("#6="), "{schema:?}");
            assert_no_dangling(&out);
        }
    }

    #[test]
    fn a_set_shared_by_two_elements_is_not_given_the_value_of_one() {
        let text = file(
            "#1=IFCSTAIR('g1',$,'S1',$,$,$,$,$,$);
             #2=IFCSTAIR('g2',$,'S2',$,$,$,$,$,$);
             #3=IFCPROPERTYSET('s1',$,'Pset_StairCommon',$,(#4));
             #4=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('EI30'),$);
             #5=IFCRELDEFINESBYPROPERTIES('r1',$,$,$,(#1,#2),#3);
",
        );
        for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3] {
            let (out, _) = apply(&text, &opts(schema), "m.ifc", "").unwrap();
            let sets = sets_named(&out, "Pset_StairCommon");
            // the shared set as it was, and one set of its own for each stair
            assert_eq!(sets.len(), 3, "{schema:?}: {sets:?}");
            assert!(sets.contains(&vec!["FireRating".to_string()]), "{sets:?}");
            let own = sets.iter().filter(|s| s.iter().any(|n| n == "IsExternal")).count();
            assert_eq!(own, 2, "{sets:?}");
            for set in &sets {
                let names: HashSet<_> = set.iter().collect();
                assert_eq!(names.len(), set.len(), "duplicate property in {set:?}");
            }
            assert_no_dangling(&out);
        }
    }
}
