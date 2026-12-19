// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Is every element of a model in its IFC file exactly once? Shared by the tests of `ddc-io` and
//! `ddc-app` (the sample and the eval buildings). Geometry is read by a small reader of its own,
//! not by the importer.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ddc_io::ifc::{export_ifc_with, import_ifc, validate_ifc, IfcOptions, IfcSchema, StepFile, Value};
use ddc_model::{Model, ViewKey};

/// Findings of the validator a doubled or short element line gives.
const RULES: [&str; 6] = ["arity", "attr-type", "entity-known", "ref-missing", "guid-unique", "step-syntax"];

pub fn export(m: &Model, schema: IfcSchema) -> String {
    let o = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(m, &o).unwrap().0
}

fn n(m: &Model, sql: &str) -> usize {
    m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as usize
}

/// What the model holds: door and window openings, links to their components, doors and windows
/// that stand without an opening, components.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Held {
    pub doors: usize,
    pub windows: usize,
    pub linked: usize,
    pub loose: BTreeMap<String, usize>,
    pub comps: usize,
}

pub fn held(m: &Model) -> Held {
    let ids = |sql: &str| -> BTreeSet<i64> {
        let mut st = m.sql().prepare(sql).unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        v
    };
    let linked = ids("SELECT l.comp FROM opening_comp l JOIN opening o ON o.id=l.opening JOIN comp c ON c.id=l.comp");
    let roles = ids("SELECT comp FROM solid_comp");
    let mut loose = BTreeMap::new();
    let mut comps = 0;
    for r in m.component_records(None).unwrap() {
        if roles.contains(&r.id) {
            continue;
        }
        comps += 1;
        let class = r.ifc_class.to_ascii_uppercase();
        if matches!(class.as_str(), "IFCDOOR" | "IFCWINDOW") && !linked.contains(&r.id) {
            *loose.entry(class).or_default() += 1;
        }
    }
    Held {
        doors: n(m, "SELECT count(*) FROM opening WHERE kind='door'"),
        windows: n(m, "SELECT count(*) FROM opening WHERE kind='window'"),
        linked: linked.len(),
        loose,
        comps,
    }
}

fn refs(f: &StepFile, class: &str, a: usize, b: usize) -> Vec<(u32, Vec<u32>)> {
    let ids: Vec<u32> = f.iter().filter(|(_, t)| *t == class).map(|(id, _)| id).collect();
    let list = |id: u32, i: usize| f.args(id).get(i).map(Value::refs).unwrap_or_default();
    ids.into_iter().filter_map(|id| Some((*list(id, a).first()?, list(id, b)))).collect()
}

/// Every way `text` differs from one element per door, window and component of the model.
fn counted(h: &Held, text: &str, what: &str) -> Vec<String> {
    let f = StepFile::parse(text.as_bytes()).unwrap();
    let mut bad = vec![];
    let host: HashMap<u32, u32> =
        refs(&f, "IFCRELVOIDSELEMENT", 4, 5).into_iter().filter_map(|(w, o)| Some((*o.first()?, w))).collect();
    let mut filled: HashMap<u32, usize> = HashMap::new();
    let mut in_wall = BTreeMap::new();
    for (opening, by) in refs(&f, "IFCRELFILLSELEMENT", 4, 5) {
        for x in by {
            *filled.entry(x).or_default() += 1;
            if host.get(&opening).is_some_and(|w| f.type_of(*w).is_some_and(|t| t.starts_with("IFCWALL"))) {
                *in_wall.entry(f.type_of(x).unwrap_or_default().to_string()).or_insert(0usize) += 1;
            }
        }
    }
    for (class, want) in [("IFCDOOR", h.doors), ("IFCWINDOW", h.windows)] {
        let got = in_wall.get(class).copied().unwrap_or(0);
        if got != want {
            bad.push(format!("{what}: {got} {class} fill wall openings, the model has {want}"));
        }
        let parts: BTreeSet<u32> = refs(&f, "IFCRELAGGREGATES", 4, 5).into_iter().flat_map(|r| r.1).collect();
        let alone = f.iter().filter(|(id, t)| *t == class && !filled.contains_key(id) && !parts.contains(id)).count();
        let want = h.loose.get(class).copied().unwrap_or(0);
        if alone != want {
            bad.push(format!("{what}: {alone} {class} fill no opening, the model has {want} such components"));
        }
    }
    if let Some((x, k)) = filled.iter().find(|x| *x.1 != 1) {
        bad.push(format!("{what}: #{x} fills {k} openings"));
    }
    let sets = f.iter().filter(|(id, t)| *t == "IFCPROPERTYSET" && f.str_at(*id, 2) == Some("DDC_Component")).count();
    if sets != h.comps {
        bad.push(format!("{what}: {sets} component sets, the model has {} components", h.comps));
    }
    let mut typed: HashMap<u32, usize> = HashMap::new();
    for (_, els) in refs(&f, "IFCRELDEFINESBYTYPE", 5, 4) {
        for e in els {
            *typed.entry(e).or_default() += 1;
        }
    }
    if let Some((x, k)) = typed.iter().find(|x| *x.1 != 1) {
        bad.push(format!("{what}: #{x} {} has {k} types", f.type_of(*x).unwrap_or_default()));
    }
    let rep = validate_ifc(text.as_bytes());
    for e in rep.errors.iter().filter(|e| RULES.contains(&e.rule)).take(5) {
        bad.push(format!("{what}: [{}] #{} {}", e.rule, e.entity, e.message));
    }
    bad
}

/// Entities a re-export must repeat, by class.
fn classes(text: &str) -> BTreeMap<String, usize> {
    let f = StepFile::parse(text.as_bytes()).unwrap();
    let keep = ["IFCOPENINGELEMENT", "IFCRELFILLSELEMENT", "IFCDOOR", "IFCWINDOW", "IFCDOORTYPE", "IFCWINDOWTYPE"];
    let mut out = BTreeMap::new();
    for (_, t) in f.iter().filter(|x| keep.contains(&x.1)) {
        *out.entry(t.to_string()).or_default() += 1;
    }
    out
}

/// All differences between the model and its files: the three schemas, then import and export
/// done twice.
pub fn check(m: &Model) -> Vec<String> {
    let h = held(m);
    let mut bad = vec![];
    for (schema, name) in [(IfcSchema::Ifc2x3, "IFC2X3"), (IfcSchema::Ifc4, "IFC4"), (IfcSchema::Ifc4x3, "IFC4X3")] {
        let t = export(m, schema);
        bad.extend(counted(&h, &t, name));
    }
    let first = export(m, IfcSchema::Ifc4);
    let mut last = first.clone();
    for trip in ["first trip", "second trip"] {
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, last.as_bytes()).unwrap();
        let h2 = held(&back);
        if h2 != h {
            bad.push(format!("{trip}: imported {h2:?}, before {h:?}"));
        }
        last = export(&back, IfcSchema::Ifc4);
        bad.extend(counted(&h2, &last, trip));
        let (a, b) = (classes(&first), classes(&last));
        if a != b {
            bad.push(format!("{trip}: the file holds {b:?}, the first export {a:?}"));
        }
    }
    bad
}

type P = [f64; 3];

/// Axes x, y, z and origin.
#[derive(Clone, Copy)]
struct Frame([P; 4]);

impl Frame {
    const UNIT: Frame = Frame([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [0.; 3]]);

    fn point(&self, p: P) -> P {
        std::array::from_fn(|k| self.0[0][k] * p[0] + self.0[1][k] * p[1] + self.0[2][k] * p[2] + self.0[3][k])
    }

    fn dir(&self, p: P) -> P {
        std::array::from_fn(|k| self.point(p)[k] - self.0[3][k])
    }

    fn then(&self, inner: &Frame) -> Frame {
        let i = &inner.0;
        Frame([self.dir(i[0]), self.dir(i[1]), self.dir(i[2]), self.point(i[3])])
    }
}

struct Read<'a>(&'a StepFile);

impl Read<'_> {
    fn r(&self, id: u32, i: usize) -> Option<u32> {
        self.0.args(id).get(i)?.as_ref()
    }

    fn nums(&self, id: u32) -> P {
        let v: Vec<f64> =
            self.0.args(id)[0].as_list().unwrap().iter().filter_map(Value::as_f64).collect();
        std::array::from_fn(|k| v.get(k).copied().unwrap_or(0.0))
    }

    fn axes(&self, id: u32) -> Frame {
        let z = self.r(id, 1).map_or([0., 0., 1.], |d| self.nums(d));
        let x = self.r(id, 2).map_or([1., 0., 0.], |d| self.nums(d));
        let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
        Frame([x, y, z, self.nums(self.r(id, 0).unwrap())])
    }

    fn placed(&self, id: u32) -> Frame {
        let up = self.r(id, 0).map_or(Frame::UNIT, |p| self.placed(p));
        up.then(&self.axes(self.r(id, 1).unwrap()))
    }

    /// World box of the mapped body of product `id`, from the box of the body in its own frame.
    fn mapped_box(&self, id: u32) -> Option<[P; 2]> {
        let shape = self.0.args(self.r(id, 6)?)[2].refs();
        let item = self.0.args(*shape.first()?)[3].refs();
        let item = *item.first()?;
        if self.0.type_of(item) != Some("IFCMAPPEDITEM") {
            return None;
        }
        let (map, op) = (self.r(item, 0)?, self.r(item, 1)?);
        let dir = |i: usize, d: P| self.r(op, i).map_or(d, |x| self.nums(x));
        let (x, y, z) = (dir(0, [1., 0., 0.]), dir(1, [0., 1., 0.]), dir(4, [0., 0., 1.]));
        let s = self.0.args(op).get(3).and_then(Value::as_f64).unwrap_or(1.0);
        // the writer scales x alone, and only to mirror
        let f = self.placed(self.r(id, 5)?).then(&Frame([x.map(|v| v * s), y, z, self.nums(self.r(op, 2)?)]));
        let faces = *self.0.args(self.r(map, 1)?)[3].refs().first()?;
        let pts = self.0.args(self.r(faces, 0)?)[0].as_list()?;
        let pts: Vec<P> = pts
            .iter()
            .filter_map(|p| {
                let v: Vec<f64> = p.as_list()?.iter().filter_map(Value::as_f64).collect();
                <P>::try_from(v).ok()
            })
            .collect();
        Some(world(&pts, |p| f.point(p)))
    }
}

/// Box of the corners of the box of `pts` under `f`.
fn world(pts: &[P], f: impl Fn(P) -> P) -> [P; 2] {
    let grow = |b: [P; 2], p: P| [std::array::from_fn(|k| b[0][k].min(p[k])), std::array::from_fn(|k| b[1][k].max(p[k]))];
    let none = [[f64::MAX; 3], [f64::MIN; 3]];
    let b = pts.iter().fold(none, |b, p| grow(b, *p));
    (0..8).map(|i| f(std::array::from_fn(|k| b[i >> k & 1][k]))).fold(none, grow)
}

/// The doors and windows of components stand in the file where the model shows them.
pub fn places(m: &Model) -> Vec<String> {
    let text = export(m, IfcSchema::Ifc4);
    let f = StepFile::parse(text.as_bytes()).unwrap();
    let rd = Read(&f);
    let mut got: Vec<[P; 2]> = f
        .iter()
        .filter(|x| matches!(x.1, "IFCDOOR" | "IFCWINDOW"))
        .filter_map(|(id, _)| rd.mapped_box(id))
        .collect();
    let lod = m.view_lod(ViewKey::ThreeD).unwrap();
    let mut want: Vec<[P; 2]> = m
        .component_records(None)
        .unwrap()
        .iter()
        .filter(|r| matches!(r.ifc_class.as_str(), "IfcDoor" | "IfcWindow"))
        .map(|r| {
            let built = m.component_built(r.id, lod).unwrap().2;
            let at = m.component_quantities(r.id).unwrap().placement;
            let pts: Vec<P> = built.mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
            world(&pts, |p| {
                let q = at.apply((p[0], p[1], p[2]));
                [q.0, q.1, q.2]
            })
        })
        .collect();
    let key = |b: &[P; 2]| b.map(|p| p.map(|v| (v * 1e5).round() as i64));
    got.sort_by_key(key);
    want.sort_by_key(key);
    let off = |a: &[P; 2], b: &[P; 2]| (0..6).any(|i| (a[i / 3][i % 3] - b[i / 3][i % 3]).abs() > 1e-4);
    if got.len() != want.len() || got.iter().zip(&want).any(|(a, b)| off(a, b)) {
        return vec![format!("bodies in the file {got:?}\nin the model {want:?}")];
    }
    vec![]
}
