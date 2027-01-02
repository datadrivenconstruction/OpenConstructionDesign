// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Components (schema 15): families (`comp_family`, definition text of ddc_geom::component),
//! types (`comp_type`, values `Key=value, …`), instances (`comp`) with a host: wall (x along the
//! axis, y to the left of the axis, z from the wall base, rotation from the wall direction), slab (z from the top),
//! ceiling (z from the bottom). `comp_qty` is derived: world position, volume, area, bounding box.
//! Identical (type, values) share one mesh: the scene is shared meshes + instance matrices.
//!
//! Doors and windows (migration plan, not done): `opening` stays a cut in the wall, while the infill
//! becomes a component of category door/window with a wall host and Width/Height/Sill parameters
//! tied to the opening; the cut is the family's `void` body. Schema migration: one type per
//! (kind, width, height), one instance per opening, `opening` stores a reference to `comp`; IFC uses the same
//! IfcDoor/IfcWindow with `DDC_Component`. Old files open unchanged until migrated.

use std::sync::atomic::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ddc_geom::arc::ArcAxis;
use ddc_geom::component::{ddcf, repair, Built, Category, Family, FamilyError, Hosting, Kind, Lod, Resolved, Value};
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3, Tol};
use rusqlite::{params, Connection, OptionalExtension};

use crate::family_proof::Text;
use crate::ops::Inv;
use crate::roof_host::{RoofSeat, Roofs};
use crate::views::{LineClass, ViewPrim};
use crate::{Error, Model};

pub use ddc_geom::component::LIBRARY;

/// Texts of the built-in library families.
pub fn library_sources() -> Vec<&'static str> {
    LIBRARY
        .split("\n---")
        .map(|s| s.trim_start_matches('\n'))
        .filter(|s| s.lines().any(|l| l.trim_start().starts_with("family ")))
        .collect()
}

/// The text of the built-in family `name`, whatever header lines come before its family line.
pub fn library_source(name: &str) -> Option<&'static str> {
    library_sources().into_iter().find(|s| Family::parse(s).is_ok_and(|f| f.name == name))
}

/// Built-in library families.
pub fn library() -> Result<Vec<Family>, Error> {
    library_sources()
        .into_iter()
        .map(|s| Family::parse(s).map_err(|e| Error::Invalid(e.to_string())))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompHost {
    None,
    Wall(i64),
    Floor(i64),
    Ceiling(i64),
    /// `plumb`: stands vertical instead of lying in the slope; `None`: as its family says.
    Roof { id: i64, plumb: Option<bool> },
}

impl CompHost {
    /// On a roof, as the family says about standing plumb.
    pub fn roof(id: i64) -> Self {
        CompHost::Roof { id, plumb: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompSpec {
    /// For an instance with a host, the host's level (filled in).
    pub level: i64,
    pub ctype: i64,
    /// Without a host: x, y in plan; with a wall host: along the axis from the start, to the left of the axis.
    /// On a roof x, y in plan and z off its surface (`roof_host`).
    pub at: (f64, f64, f64),
    /// Radians, counter-clockwise; for a wall, from its direction.
    pub rotation: f64,
    /// Mirror about local x before rotation.
    pub mirror: bool,
    /// Tilt in the instance's own frame (`Placement::tilt`); `None` keeps it upright.
    pub tilt: Option<[f64; 4]>,
    pub host: CompHost,
    /// Instance parameter values.
    pub values: Vec<(String, Value)>,
}

impl CompSpec {
    pub fn at(level: i64, ctype: i64, x: f64, y: f64) -> Self {
        CompSpec {
            level,
            ctype,
            at: (x, y, 0.0),
            rotation: 0.0,
            mirror: false,
            tilt: None,
            host: CompHost::None,
            values: vec![],
        }
    }
}

/// World placement: insertion point, rotation, mirror.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub origin: (f64, f64, f64),
    pub rotation: f64,
    pub mirror: bool,
    /// Tilt in the instance's own frame (unit quaternion x, y, z, w), applied before the plan
    /// turn: world = Rz(rotation) * tilt * mirror. `None`: upright (every older instance).
    pub tilt: Option<[f64; 4]>,
}

/// Rotation matrix of a quaternion (x, y, z, w), normalized first; rows.
pub fn quat_matrix(q: [f64; 4]) -> [[f64; 3]; 3] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let [x, y, z, w] = if n > 1e-300 { q.map(|v| v / n) } else { [0.0, 0.0, 0.0, 1.0] };
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// Unit quaternion (x, y, z, w) of a rotation matrix (rows), w >= 0.
pub fn matrix_quat(m: [[f64; 3]; 3]) -> [f64; 4] {
    let t = m[0][0] + m[1][1] + m[2][2];
    let q = if t > 0.0 {
        let s = (t + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    };
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    let k = if q[3] < 0.0 { -1.0 / n } else { 1.0 / n };
    q.map(|v| v * k)
}

/// Stored text of a tilt: `x y z w`.
pub(crate) fn tilt_text(t: Option<[f64; 4]>) -> Option<String> {
    t.map(|q| q.map(|v| v.to_string()).join(" "))
}

pub(crate) fn tilt_parse(s: Option<String>) -> Option<[f64; 4]> {
    let v: Vec<f64> = s?.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() == 4 && v.iter().all(|x| x.is_finite()) && v.iter().any(|x| *x != 0.0))
        .then(|| [v[0], v[1], v[2], v[3]])
}

impl Placement {
    /// 3×4 matrix, row-major: world = M·(x, y, z, 1).
    pub fn matrix(&self) -> [f64; 12] {
        let (s, c) = self.rotation.sin_cos();
        let k = if self.mirror { -1.0 } else { 1.0 };
        let o = self.origin;
        let rz = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        let t = self.tilt.map_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], quat_matrix);
        let mut m = [0.0; 12];
        for i in 0..3 {
            for j in 0..3 {
                let v: f64 = (0..3).map(|l| rz[i][l] * t[l][j]).sum();
                m[i * 4 + j] = if j == 0 { k * v } else { v };
            }
        }
        m[3] = o.0;
        m[7] = o.1;
        m[11] = o.2;
        m
    }
    pub fn apply(&self, p: (f64, f64, f64)) -> (f64, f64, f64) {
        let m = self.matrix();
        (
            m[0] * p.0 + m[1] * p.1 + m[2] * p.2 + m[3],
            m[4] * p.0 + m[5] * p.1 + m[6] * p.2 + m[7],
            m[8] * p.0 + m[9] * p.1 + m[10] * p.2 + m[11],
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompQty {
    pub placement: Placement,
    /// Exact volume of bodies minus cuts, m³.
    pub volume: f64,
    /// Surface area, m².
    pub surface: f64,
    /// World bounding box (min, max).
    pub bbox: [(f64, f64, f64); 2],
}

/// Component schedule row.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleRow {
    pub id: i64,
    pub family: String,
    pub type_name: String,
    pub category: &'static str,
    pub level: i64,
    pub host: CompHost,
    pub volume: f64,
    pub surface: f64,
    /// All parameters in definition order: (name, kind, value in SI or text).
    pub params: Vec<(String, Kind, Value)>,
}

/// Scene instance: shared mesh index and placement.
#[derive(Clone, Debug, PartialEq)]
pub struct CompInstance {
    pub id: i64,
    pub family: i64,
    pub ctype: i64,
    pub mesh: usize,
    pub placement: Placement,
    /// Uniform size of the shared mesh at this placement: a plant's `Scale`, 1 for the rest.
    pub scale: f64,
}

impl CompInstance {
    /// 3x4 matrix, row-major, with the instance scale: world = M·(x, y, z, 1).
    pub fn matrix(&self) -> [f64; 12] {
        let mut m = self.placement.matrix();
        for r in 0..3 {
            for c in 0..3 {
                m[r * 4 + c] *= self.scale;
            }
        }
        m
    }

    pub fn apply(&self, p: (f64, f64, f64)) -> (f64, f64, f64) {
        let s = self.scale;
        self.placement.apply((p.0 * s, p.1 * s, p.2 * s))
    }
}

const PLANT_LOD: &str = include_str!("../data/plant_lod.json");

/// Crowd thresholds of `data/plant_lod.json`: plants past `medium_over` are built no finer than
/// medium and stay so down to `medium_under`; the same pair for coarse.
struct Crowd2 {
    medium: (usize, usize),
    coarse: (usize, usize),
}

struct PlantLod {
    scene: Crowd2,
    plan: Crowd2,
}

/// Where the plants are drawn: the 3D scene, whose limit is the triangle budget (near trees stay
/// fine up to it, the renderer drops far ones to coarser levels by distance), or the plan, whose
/// limit is the symbol segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crowd {
    Scene,
    Plan,
}

fn plant_lod() -> &'static PlantLod {
    static T: std::sync::OnceLock<PlantLod> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(PLANT_LOD).expect("data/plant_lod.json is not JSON");
        let one = |k: &str| {
            let n = |f: &str| v[k][f].as_u64().unwrap_or_else(|| panic!("data/plant_lod.json: `{k}.{f}` is not a count")) as usize;
            let t = Crowd2 { medium: (n("medium_over"), n("medium_under")), coarse: (n("coarse_over"), n("coarse_under")) };
            assert!(
                t.medium.1 <= t.medium.0 && t.medium.0 < t.coarse.1 && t.coarse.1 <= t.coarse.0,
                "data/plant_lod.json: `{k}` thresholds out of order"
            );
            t
        };
        PlantLod { scene: one("scene"), plan: one("plan") }
    })
}

/// How far past the building's plan box a planted or ground element may reach and still count as
/// part of the building (a terrace bed, a planter at the door), m.
pub const SITE_MARGIN: f64 = 1.0;

/// Whether a material or family name is a ground cover.
fn ground_cover(name: &str) -> bool {
    crate::material_look::look_of(name).is_some_and(|l| matches!(l.key, "grass" | "soil" | "paving" | "gravel" | "asphalt"))
}

/// Whether the family grows a plant: one with leaf lumps, a tree to be drawn in a crowd.
fn is_plant(f: &Family) -> bool {
    f.solids.iter().any(|s| matches!(s.shape, ddc_geom::component::Shape::Plant { .. }))
}

/// The level a plant is built at among `plants` of them, and the rank (0 as asked, 1 medium,
/// 2 coarse) the caller keeps for the next call: a rank is entered past its `over` count and left
/// below its `under` count, so a count hovering at a limit does not flip the drawing.
pub fn plant_level(lod: Lod, plants: usize, last: u8, kind: Crowd) -> (Lod, u8) {
    let t = plant_lod();
    let t = if kind == Crowd::Scene { &t.scene } else { &t.plan };
    let enter = |r: u8, (over, under): (usize, usize)| if last >= r { plants >= under } else { plants > over };
    let rank = if enter(2, t.coarse) {
        2
    } else if enter(1, t.medium) {
        1
    } else {
        0
    };
    let out = match rank {
        2 => Lod::Coarse,
        1 if lod == Lod::Fine => Lod::Medium,
        _ => lod,
    };
    (out, rank)
}

/// Name of the instance parameter that sizes a whole plant.
const PLANT_SCALE: &str = "Scale";

/// Instance values of a plant built at unit size, and the size it is placed at: `Scale` goes to
/// the placement and every instance length is divided by it, so trees of one type share a mesh.
/// Plant bodies are drawn in lengths times `Scale`, which makes the two the same tree.
pub fn plant_unit_values(
    f: &Family,
    iv: &[(String, ddc_geom::component::Value)],
) -> (Vec<(String, ddc_geom::component::Value)>, f64) {
    use ddc_geom::component::{Kind, Value};
    let s = match iv.iter().find(|(k, _)| k == PLANT_SCALE) {
        Some((_, Value::Num(s))) if s.is_finite() && *s > 1e-6 => *s,
        _ => return (iv.to_vec(), 1.0),
    };
    if !is_plant(f) || !f.param(PLANT_SCALE).is_some_and(|p| p.instance) {
        return (iv.to_vec(), 1.0);
    }
    let out = iv
        .iter()
        .map(|(k, v)| match v {
            _ if k == PLANT_SCALE => (k.clone(), Value::Num(1.0)),
            Value::Num(x) if f.param(k).is_some_and(|p| p.kind == Kind::Length) => {
                (k.clone(), Value::Num(x / s))
            }
            _ => (k.clone(), v.clone()),
        })
        .collect();
    (out, s)
}

/// Plants among the placed instances: types whose family grows a plant, by instance.
fn plant_count(cache: &mut Cache, db: &Connection, ctypes: impl Iterator<Item = i64>) -> usize {
    let mut by: HashMap<i64, usize> = HashMap::new();
    for c in ctypes {
        *by.entry(c).or_default() += 1;
    }
    by.into_iter().filter(|(c, _)| cache.ctype(db, *c).is_ok_and(|(f, _)| is_plant(&f))).map(|(_, n)| n).sum()
}

/// Coarser levels of a plant: the same tree with fewer, larger pieces, and last a far picture of
/// crossed cards (`plant::impostor`). The error is a share of the crown width, what the lathed
/// envelope and the clusters can differ by.
fn coarser(
    f: &Family,
    r: &ddc_geom::component::Resolved,
    lod: Lod,
    full: &ddc_geom::component::Built,
) -> Vec<(Arc<Mesh>, Vec<String>, f64)> {
    let crown = full.bbox[1].x - full.bbox[0].x;
    if !is_plant(f) {
        return vec![];
    }
    let levels: &[(Lod, f64)] = match lod {
        Lod::Fine => &[(Lod::Medium, 0.03), (Lod::Coarse, 0.08)],
        Lod::Medium => &[(Lod::Coarse, 0.08)],
        Lod::Coarse => &[],
    };
    let mut out: Vec<_> = levels
        .iter()
        .filter_map(|(l, e)| {
            let b = f.build_screen(r, *l).ok()?;
            let mats = b.parts.iter().map(|p| p.material.clone()).collect();
            Some((Arc::new(b.mesh), mats, e * crown.max(1.0)))
        })
        .collect();
    out.extend(impostor_of(f, r, full, crown));
    out
}

/// The far picture of a plant, its parts numbered as in the full body: wood and crown only.
fn impostor_of(
    f: &Family,
    r: &ddc_geom::component::Resolved,
    full: &ddc_geom::component::Built,
    crown: f64,
) -> Option<(Arc<Mesh>, Vec<String>, f64)> {
    use ddc_geom::component::plant::{impostor, Organ};
    let spec = ddc_geom::component::plant_of(f, r)?;
    let wood = ddc_geom::component::plant_part(f, r, Organ::Wood)?;
    let leaves = ddc_geom::component::plant_part(f, r, Organ::Foliage)?;
    let (w, c) = impostor(&spec);
    let mut m = Mesh::default();
    for (g, part) in [(w, wood), (c, leaves)] {
        let base = m.positions.len() as u32;
        m.positions.extend(g.pos);
        for t in g.tris {
            m.triangles.push(t.map(|i| i + base));
            m.face_of.push(part as u32);
        }
    }
    let mats = full.parts.iter().map(|p| p.material.clone()).collect();
    Some((Arc::new(m), mats, IMPOSTOR_ERROR * crown.max(1.0)))
}

/// What the far picture can differ from the crown by, as a share of its width.
pub const IMPOSTOR_ERROR: f64 = 0.16;

/// Component scene: each mesh is built once per (family, values).
#[derive(Clone, Debug, Default)]
pub struct CompScene {
    pub meshes: Vec<Arc<Mesh>>,
    /// Material of every part of `meshes[k]`, indexed like `Mesh::face_of`.
    pub materials: Vec<Vec<String>>,
    /// Colour the family gives each part, 0xRRGGBB, indexed the same; none: the material's.
    pub colors: Vec<Vec<Option<u32>>>,
    /// Coarser pictures of `meshes[k]` (plants only): mesh, its materials per part and the
    /// error against the full body in metres, finest first.
    pub lods: Vec<Vec<(Arc<Mesh>, Vec<String>, f64)>>,
    pub instances: Vec<CompInstance>,
    /// Families drawn one level coarser than asked because they are over the triangle cap of
    /// the level (only in the view's scene; exports get the level they ask for).
    pub simplified: Vec<String>,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

fn fam_err(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("component: {e}"))
}

/// Refusal of a whole definition text: the error, then each bad line with its reason and fix.
pub(crate) fn def_err(def: &str, e: FamilyError) -> Error {
    let main = e.to_string();
    let all = repair::repair(def).notes;
    // what the error says already, its lists, and what only follows from a line left out, are not said again
    let follows = |k: usize| all[..k].iter().any(|p| all[k].reason == format!("unknown name '{}'", p.name));
    let notes: Vec<String> = (0..all.len())
        .filter(|k| !(main.contains(&format!("line {}", all[*k].line)) && main.contains(&all[*k].reason)) && !follows(*k))
        .take(5)
        .map(|k| {
            let mut n = all[k].clone();
            n.reason = n.reason.split("; known: ").next().unwrap_or_default().to_string();
            n.to_string()
        })
        .collect();
    match notes.is_empty() {
        true => fam_err(main),
        false => fam_err(format!("{main}; {}", notes.join("; "))),
    }
}

type Kept = HashMap<u64, Arc<Vec<String>>>;

/// What is left out of one family with given values; kept, since the report is asked for often.
fn left_out(def: &str, tv: &str, iv: &str) -> Arc<Vec<String>> {
    use std::hash::{Hash, Hasher};
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (def, tv, iv).hash(&mut h);
    let key = h.finish();
    let lock = || KEPT.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(v) = lock().get_or_insert_with(HashMap::new).get(&key) {
        return v.clone();
    }
    let v = Arc::new(repair::left_out(def, tv, iv));
    // what a stop left out says nothing about the family
    if ddc_geom::cancel::requested() {
        return v;
    }
    let mut kept = lock();
    let map = kept.get_or_insert_with(HashMap::new);
    if map.len() >= 4096 {
        map.clear();
    }
    map.insert(key, v.clone());
    v
}

/// One warning per instance whose family shows without some of its lines.
pub(crate) fn warnings(db: &Connection) -> Result<Vec<crate::ElementWarning>, Error> {
    let mut st = db.prepare_cached("SELECT id, ctype, vals FROM comp ORDER BY id")?;
    let mut rs = st.query([])?;
    let mut seen: HashMap<(i64, String), Arc<Vec<String>>> = HashMap::new();
    let mut out = vec![];
    while let Some(r) = rs.next()? {
        let (id, ctype, vals): (i64, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let key = (ctype, vals);
        let l = match seen.get(&key) {
            Some(l) => l.clone(),
            None => {
                let text: Option<(String, String)> = db
                    .query_row(
                        "SELECT f.def, t.vals FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id=?1",
                        [ctype],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let l = text.map(|(def, tv)| left_out(&def, &tv, &key.1)).unwrap_or_default();
                seen.insert(key, l.clone());
                l
            }
        };
        if let Some(first) = l.first() {
            let more = if l.len() > 1 { format!(" (and {} more)", l.len() - 1) } else { String::new() };
            out.push(crate::ElementWarning {
                table: "comp",
                id,
                message: format!("family shown without {} bad line(s): {first}{more}", l.len()),
            });
        }
    }
    Ok(out)
}

fn exists(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    Ok(db.query_row(
        &format!("SELECT count(*) FROM {table} WHERE id=?1"),
        [id],
        |r| r.get::<_, i64>(0),
    )? > 0)
}

/// Parsed family definitions by their text. The text alone decides the result, so an entry never
/// goes stale; the store is emptied when it holds too much text.
fn parsed(def: String) -> Result<Arc<Family>, Error> {
    const MOST: usize = 16 << 20;
    static FAMS: Mutex<Option<(HashMap<String, Arc<Family>>, usize)>> = Mutex::new(None);
    if let Some((all, _)) = &*FAMS.lock().unwrap_or_else(|e| e.into_inner()) {
        if let Some(f) = all.get(&def) {
            return Ok(f.clone());
        }
    }
    // a text the parser refuses still shows what is sound in it
    let f = Family::parse(&def).or_else(|e| repair::sound(&def).map(|s| s.0).ok_or(e));
    let f = Arc::new(f.map_err(fam_err)?);
    let mut g = FAMS.lock().unwrap_or_else(|e| e.into_inner());
    let (all, held) = g.get_or_insert_with(Default::default);
    if *held + def.len() > MOST {
        all.clear();
        *held = 0;
    }
    *held += def.len();
    all.insert(def, f.clone());
    Ok(f)
}

/// Coarse builds kept per thread.
const COARSE_KEPT: usize = 128;
type CoarseBuilds = HashMap<[String; 3], std::rc::Rc<(Family, Resolved, Built)>>;
thread_local! {
    /// Coarse builds by family text, type values and instance values: connectors, flows and
    /// boxes of hundreds of equal devices are asked for again and again.
    static COARSE: std::cell::RefCell<CoarseBuilds> = std::cell::RefCell::new(HashMap::new());
}

/// Parsed families and types for the duration of one pass.
#[derive(Default)]
struct Cache {
    fams: HashMap<i64, Arc<Family>>,
    types: HashMap<i64, (i64, Arc<Vec<(String, Value)>>)>,
    resolved: HashMap<(i64, String), Option<Arc<Resolved>>>,
}

impl Cache {
    fn family(&mut self, db: &Connection, id: i64) -> Result<Arc<Family>, Error> {
        if let Some(f) = self.fams.get(&id) {
            return Ok(f.clone());
        }
        let def: String = db
            .prepare_cached("SELECT def FROM comp_family WHERE id=?1")?
            .query_row([id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no component family {id}")))?;
        let f = parsed(def)?;
        self.fams.insert(id, f.clone());
        Ok(f)
    }

    fn ctype(
        &mut self,
        db: &Connection,
        id: i64,
    ) -> Result<(Arc<Family>, Arc<Vec<(String, Value)>>), Error> {
        if let Some((fid, v)) = self.types.get(&id).cloned() {
            return Ok((self.family(db, fid)?, v));
        }
        let (fid, vals): (i64, String) = db
            .prepare_cached("SELECT family, vals FROM comp_type WHERE id=?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no component type {id}")))?;
        let f = self.family(db, fid)?;
        let v = Arc::new(f.assignments(&vals).map_err(fam_err)?);
        self.types.insert(id, (fid, v.clone()));
        Ok((f, v))
    }

    /// Instance values of type `ctype` with value text `vals`; None if it cannot be built.
    fn resolve(
        &mut self,
        db: &Connection,
        ctype: i64,
        vals: &str,
    ) -> Result<Option<Arc<Resolved>>, Error> {
        let key = (ctype, vals.to_string());
        if let Some(r) = self.resolved.get(&key) {
            return Ok(r.clone());
        }
        let (f, tv) = self.ctype(db, ctype)?;
        let r = f
            .assignments(vals)
            .ok()
            .and_then(|iv| f.resolve(&tv, &iv).ok())
            .map(Arc::new);
        self.resolved.insert(key, r.clone());
        Ok(r)
    }
}

/// Instance row with host data.
struct Row {
    id: i64,
    #[allow(dead_code)]
    level: i64,
    ctype: i64,
    vals: String,
    x: f64,
    y: f64,
    z: f64,
    rot: f64,
    mirror: bool,
    host: CompHost,
    level_z: f64,
    /// Wall: (a, b, bulge, base z).
    wall: Option<((f64, f64), (f64, f64), f64, f64)>,
    /// z of the slab top or ceiling bottom.
    face_z: Option<f64>,
    tilt: Option<[f64; 4]>,
    /// On a roof: where, and whether it stands plumb.
    seat: Option<(RoofSeat, bool)>,
    /// Width of the opening it fills; None for any other component.
    fills: Option<f64>,
}

const ROW_SQL: &str =
    "SELECT c.id, c.level, c.ctype, (c.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=c.host_wall), '')), c.x, c.y, c.z, c.rotation, c.mirror, \
     c.host_wall, c.host_slab, c.host_ceiling, l.elevation, \
     w.ax, w.ay, w.bx, w.by, w.bulge, wl.elevation + w.base_offset, \
     sl.elevation + s.offset, cl.elevation + ce.height, c.tilt, \
     (SELECT o.width FROM opening_comp f JOIN opening o ON o.id=f.opening WHERE f.comp=c.id), c.host_roof, c.host_plumb, s.slope \
     FROM comp c JOIN level l ON l.id=c.level \
     LEFT JOIN wall w ON w.id=c.host_wall LEFT JOIN level wl ON wl.id=w.level \
     LEFT JOIN slab s ON s.id=c.host_slab LEFT JOIN level sl ON sl.id=s.level \
     LEFT JOIN ceiling ce ON ce.id=c.host_ceiling LEFT JOIN level cl ON cl.id=ce.level";

fn rows(db: &Connection, filter: &str, arg: Option<i64>) -> Result<Vec<Row>, Error> {
    let sql = format!("{ROW_SQL} {filter} ORDER BY c.id");
    let mut st = db.prepare_cached(&sql)?;
    let map = |r: &rusqlite::Row| -> rusqlite::Result<Option<Row>> {
        let host = host_of_cols((r.get(9)?, r.get(10)?, r.get(11)?), r.get(23)?, r.get(24)?);
        let wall = match r.get::<_, Option<f64>>(13)? {
            Some(ax) => Some((
                (ax, r.get(14)?),
                (r.get(15)?, r.get(16)?),
                r.get(17)?,
                r.get::<_, Option<f64>>(18)?.unwrap_or(f64::NAN),
            )),
            None => None,
        };
        let (x, y): (f64, f64) = (r.get(4)?, r.get(5)?);
        // the top of a sloped slab is not level: the height under this instance
        let rise = r.get::<_, Option<String>>(25)?.and_then(|t| crate::slabs::parse_slope(&t).ok());
        let rise = rise.map_or(0.0, |p| p.rise(ddc_geom::v2(x, y)));
        let face_z: Option<f64> = match host {
            CompHost::Floor(_) => r.get::<_, Option<f64>>(19)?.map(|z| z + rise),
            CompHost::Ceiling(_) => r.get(20)?,
            _ => None,
        };
        // dangling host reference: the instance is not built (the integrity check will report it)
        let dangling = match host {
            CompHost::Wall(_) => wall.is_none(),
            CompHost::Floor(_) | CompHost::Ceiling(_) => face_z.is_none(),
            // its roof is looked up below
            CompHost::None | CompHost::Roof { .. } => false,
        };
        if dangling {
            return Ok(None);
        }
        Ok(Some(Row {
            id: r.get(0)?,
            level: r.get(1)?,
            ctype: r.get(2)?,
            vals: r.get(3)?,
            x,
            y,
            z: r.get(6)?,
            rot: r.get(7)?,
            mirror: r.get::<_, i64>(8)? != 0,
            host,
            level_z: r.get(12)?,
            wall,
            face_z,
            tilt: tilt_parse(r.get(21)?),
            seat: None,
            fills: r.get(22)?,
        }))
    };
    let it = match arg {
        Some(a) => st.query_map([a], map)?.collect::<Result<Vec<_>, _>>()?,
        None => st.query_map([], map)?.collect::<Result<Vec<_>, _>>()?,
    };
    let mut out: Vec<Row> = it.into_iter().flatten().collect();
    if out.iter().any(|r| matches!(r.host, CompHost::Roof { .. })) {
        let (mut roofs, mut cache) = (Roofs::default(), Cache::default());
        for r in &mut out {
            if let CompHost::Roof { id, plumb } = r.host {
                let plumb = match plumb {
                    Some(p) => p,
                    None => cache.ctype(db, r.ctype)?.0.plumb,
                };
                r.seat = roofs.seat(db, id, r.x, r.y).map(|s| (s, plumb));
            }
        }
        // no roof under it: not built, like any other dangling host
        out.retain(|r| r.seat.is_some() || !matches!(r.host, CompHost::Roof { .. }));
    }
    // a floor with a shaped top: the height under each instance
    let mut shapes = HashMap::new();
    for r in &mut out {
        if let CompHost::Floor(slab) = r.host {
            let shape = shapes.entry(slab).or_insert_with(|| crate::sketch::shape_mesh(db, slab).ok().flatten());
            if let Some(dz) = shape.as_ref().and_then(|m| m.dz_at(v2(r.x, r.y))) {
                r.face_z = r.face_z.map(|z| z + dz);
            }
        }
    }
    Ok(out)
}

/// Host by its columns: (wall, slab, ceiling), roof and its `host_plumb`.
pub(crate) fn host_of_cols(
    h: (Option<i64>, Option<i64>, Option<i64>),
    roof: Option<i64>,
    plumb: Option<i64>,
) -> CompHost {
    match (h, roof) {
        ((Some(w), _, _), _) => CompHost::Wall(w),
        ((_, Some(s), _), _) => CompHost::Floor(s),
        ((_, _, Some(c)), _) => CompHost::Ceiling(c),
        (_, Some(id)) => CompHost::Roof { id, plumb: plumb.map(|p| p != 0) },
        _ => CompHost::None,
    }
}

/// Whether an instance of `ctype` stands plumb on a roof: its own word, else its family's.
pub(crate) fn stands_plumb(db: &Connection, ctype: i64, own: Option<bool>) -> Result<bool, Error> {
    match own {
        Some(p) => Ok(p),
        None => Ok(Cache::default().ctype(db, ctype)?.0.plumb),
    }
}

fn placement(r: &Row) -> Option<Placement> {
    let p = match (r.host, r.wall) {
        (CompHost::Wall(_), Some((a, b, bulge, zb))) => {
            let (o, t) = if bulge == 0.0 {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = dx.hypot(dy);
                if l < 1e-12 {
                    return None;
                }
                let t = (dx / l, dy / l);
                ((a.0 + t.0 * r.x, a.1 + t.1 * r.x), t)
            } else {
                let ax = ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()).ok()?;
                // a door or window stands in its hole, on the chord; the rest follows the arc
                let p = r.fills.map_or_else(|| ax.point_at(r.x), |w| ax.chord_point(r.x, w));
                let t = ax.tangent_at(r.x);
                ((p.x, p.y), (t.x, t.y))
            };
            let n = (-t.1, t.0);
            Placement {
                origin: (o.0 + n.0 * r.y, o.1 + n.1 * r.y, zb + r.z),
                rotation: t.1.atan2(t.0) + r.rot,
                mirror: r.mirror,
                tilt: r.tilt,
            }
        }
        (CompHost::Roof { .. }, _) => {
            let (seat, plumb) = r.seat?;
            Placement {
                origin: seat.origin(r.x, r.y, r.z, plumb),
                rotation: r.rot,
                mirror: r.mirror,
                tilt: if plumb { r.tilt } else { seat.lean(r.rot, r.tilt) },
            }
        }
        _ => Placement {
            origin: (r.x, r.y, r.face_z.unwrap_or(r.level_z) + r.z),
            rotation: r.rot,
            mirror: r.mirror,
            tilt: r.tilt,
        },
    };
    [p.origin.0, p.origin.1, p.origin.2, p.rotation]
        .iter()
        .all(|v| v.is_finite())
        .then_some(p)
}

/// A body on a straight wall that cuts nothing out of it and still stands in it or past its ends.
pub struct InWall {
    pub wall: i64,
    /// Depth of the body inside the wall, m.
    pub inside: f64,
    /// How far it passes the start or the end of the wall, m.
    pub past: f64,
    /// Offsets of the two faces left of the centreline, m.
    pub faces: (f64, f64),
}

fn in_wall(db: &Connection, id: i64) -> Result<Option<InWall>, Error> {
    let Some(r) = rows(db, "WHERE c.id=?1", Some(id))?.pop() else { return Ok(None) };
    let (CompHost::Wall(wall), Some((a, b, bulge, _)), Some(p)) = (r.host, r.wall, placement(&r)) else { return Ok(None) };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    let mut cache = Cache::default();
    let Some(res) = cache.resolve(db, r.ctype, &r.vals)? else { return Ok(None) };
    let (f, _) = cache.ctype(db, r.ctype)?;
    // a door, window or recessed part is meant to be in its wall
    if bulge != 0.0 || length < 1e-9 || f.host_voids(&res, Lod::Medium).map_err(fam_err)?.iter().any(|m| !m.triangles.is_empty()) {
        return Ok(None);
    }
    let (off, t): (Option<f64>, f64) = db.query_row(
        "SELECT offset0, (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer WHERE wtype=wall.wtype) FROM wall WHERE id=?1",
        [wall],
        |x| Ok((x.get(0)?, x.get(1)?)),
    )?;
    let off = off.unwrap_or(-t / 2.0);
    let [lo, hi] = f.build_check(&res, Lod::Medium).map_err(fam_err)?.bbox;
    let tx = (dx / length, dy / length);
    let (mut s, mut n) = ([f64::MAX, f64::MIN], [f64::MAX, f64::MIN]);
    for (x, y) in [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)] {
        let w = p.apply((x, y, 0.0));
        let (rx, ry) = (w.0 - a.0, w.1 - a.1);
        let (u, v) = (rx * tx.0 + ry * tx.1, ry * tx.0 - rx * tx.1);
        s = [s[0].min(u), s[1].max(u)];
        n = [n[0].min(v), n[1].max(v)];
    }
    let inside = (n[1].min(off + t) - n[0].max(off)).max(0.0);
    let past = (-s[0]).max(s[1] - length).max(0.0);
    let found = inside > 0.005 || past > 0.005;
    Ok(found.then_some(InWall { wall, inside, past, faces: (off, off + t) }))
}

/// What instance `id` takes out of its host (`host_voids`). A door or window in a leaning wall
/// has none: its rectangle leans with the wall, a drawn shape does not.
pub(crate) fn host_voids(db: &Connection, id: i64) -> Result<crate::host_voids::Voids, Error> {
    let none = crate::host_voids::Voids::default;
    let Some(r) = rows(db, "WHERE c.id=?1", Some(id))?.pop() else { return Ok(none()) };
    let mut cache = Cache::default();
    let (Some(p), Some(res)) = (placement(&r), cache.resolve(db, r.ctype, &r.vals)?) else { return Ok(none()) };
    let (f, _) = cache.ctype(db, r.ctype)?;
    let mut ms = f.host_voids(&res, Lod::Medium).map_err(fam_err)?;
    ms.retain(|m| !m.triangles.is_empty());
    let opening: bool = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM opening_comp WHERE comp=?1)")?
        .query_row([id], |x| x.get(0))?;
    let mut area = None;
    if let (CompHost::Wall(w), Some((a, b, bulge, _)), true, false) = (r.host, r.wall, opening, ms.is_empty()) {
        let (off, t, lean, scale): (Option<f64>, f64, f64, f64) = db.query_row(
            "SELECT offset0, (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer WHERE wtype=wall.wtype), \
             COALESCE(lean, 0), COALESCE(top_scale, 1) FROM wall WHERE id=?1",
            [w],
            |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)),
        )?;
        if !ddc_geom::wall_lean::Lean::new(lean, scale).is_plain() {
            return Ok(none());
        }
        // the faces of the wall seen from the instance, with the sagitta of a curved one
        let half = ms.iter().flat_map(|m| &m.positions).map(|q| q.x.abs()).fold(0.0, f64::max);
        let sag = match ArcAxis::new(v2(a.0, a.1), v2(b.0, b.1), bulge, Tol::default()) {
            Ok(ax) if bulge != 0.0 => ax.radius - (ax.radius * ax.radius - half * half).max(0.0).sqrt(),
            _ => 0.0,
        };
        let off = off.unwrap_or(-t / 2.0) - r.y;
        let (lo, hi) = if r.rot.cos() < 0.0 { (-off - t, -off) } else { (off, off + t) };
        ms.iter_mut().for_each(|m| crate::host_voids::through(m, lo - sag - 0.01, hi + sag + 0.01));
        area = Some(crate::host_voids::area_at(&ms, (lo + hi) / 2.0 + 1e-6)).filter(|x| *x > 1e-9);
    }
    if let (Some((seat, plumb)), None) = (r.seat, r.tilt) {
        for m in &mut ms {
            let reach = m.positions.iter().map(|q| q.x.hypot(q.y)).fold(0.0, f64::max);
            crate::host_voids::through_roof(m, crate::roof_host::span(&seat, reach, r.z, plumb), -r.z - seat.thickness / 2.0);
        }
    }
    for m in &mut ms {
        for q in &mut m.positions {
            let w = p.apply((q.x, q.y, q.z));
            *q = v3(w.0, w.1, w.2);
        }
        if p.mirror {
            m.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        }
    }
    Ok(crate::host_voids::Voids { meshes: ms, area })
}

fn world_bbox(p: &Placement, b: &Built) -> [(f64, f64, f64); 2] {
    let (lo, hi) = (b.bbox[0], b.bbox[1]);
    let mut out = [
        (f64::MAX, f64::MAX, f64::MAX),
        (f64::MIN, f64::MIN, f64::MIN),
    ];
    for k in 0..8 {
        let q = (
            if k & 1 == 0 { lo.x } else { hi.x },
            if k & 2 == 0 { lo.y } else { hi.y },
            if k & 4 == 0 { lo.z } else { hi.z },
        );
        let w = p.apply(q);
        out[0] = (out[0].0.min(w.0), out[0].1.min(w.1), out[0].2.min(w.2));
        out[1] = (out[1].0.max(w.0), out[1].1.max(w.1), out[1].2.max(w.2));
    }
    out
}

/// Recomputes `comp_qty`: the body is built once per (type, instance values).
pub(crate) fn regenerate(db: &Connection) -> Result<(), Error> {
    db.execute_batch("DELETE FROM comp_qty; DELETE FROM comp_lean;")?;
    if db.query_row("SELECT count(*) FROM comp", [], |r| r.get::<_, i64>(0))? == 0 {
        return Ok(());
    }
    write_qty(db, rows(db, "", None)?)
}

/// Recomputes `comp_qty` for these instances only (partial recompute, `regen`).
pub(crate) fn regenerate_ids(
    db: &Connection,
    ids: &std::collections::BTreeSet<i64>,
) -> Result<(), Error> {
    let mut rs = vec![];
    for &id in ids {
        db.execute("DELETE FROM comp_qty WHERE comp=?1", [id])?;
        db.execute("DELETE FROM comp_lean WHERE comp=?1", [id])?;
        rs.extend(rows(db, "WHERE c.id=?1", Some(id))?);
    }
    write_qty(db, rs)
}

fn write_qty(db: &Connection, rs: Vec<Row>) -> Result<(), Error> {
    let mut cache = Cache::default();
    // one build per distinct (type, values): found first, built together, then looked up
    let mut built: HashMap<(i64, String), Option<Arc<Built>>> = HashMap::new();
    let mut jobs: Vec<((i64, String), Arc<Family>, Arc<Resolved>)> = vec![];
    for r in &rs {
        if placement(r).is_none() {
            continue;
        }
        let key = (r.ctype, r.vals.clone());
        if built.contains_key(&key) {
            continue;
        }
        match cache.resolve(db, r.ctype, &r.vals) {
            Ok(Some(res)) => {
                let (f, _) = cache.ctype(db, r.ctype)?;
                built.insert(key.clone(), None);
                jobs.push((key, f, res));
            }
            _ => {
                built.insert(key, None);
            }
        }
    }
    let _s = crate::perf::span("components.build");
    let made = build_all(&jobs);
    drop(_s);
    for ((key, _, _), b) in jobs.iter().zip(made) {
        built.insert(key.clone(), b);
    }
    let mut ins = db.prepare_cached(
        "INSERT INTO comp_qty VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
    )?;
    for r in rs {
        let Some(p) = placement(&r) else { continue };
        let Some(Some(b)) = built.get(&(r.ctype, r.vals.clone())) else { continue };
        let bb = world_bbox(&p, b);
        if let Some(lean) = tilt_text(p.tilt).filter(|_| p.tilt != r.tilt) {
            db.execute("INSERT INTO comp_lean VALUES (?1,?2)", params![r.id, lean])?;
        }
        ins.execute(params![
            r.id,
            p.origin.0,
            p.origin.1,
            p.origin.2,
            p.rotation,
            p.mirror as i64,
            b.volume,
            b.surface,
            bb[0].0,
            bb[0].1,
            bb[0].2,
            bb[1].0,
            bb[1].1,
            bb[1].2
        ])?;
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// (bodies asked for, workers started) by the last [`build_all`] of this thread.
    static LAST_BUILD: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

fn build_one(j: &((i64, String), Arc<Family>, Arc<Resolved>)) -> Option<Arc<Built>> {
    // a stopped step leaves the rest unbuilt; its caller throws the result away
    if ddc_geom::cancel::requested() {
        return None;
    }
    j.1.build_lenient(&j.2, Lod::Medium).ok().map(|x| Arc::new(x.0))
}

fn build_all(jobs: &[((i64, String), Arc<Family>, Arc<Resolved>)]) -> Vec<Option<Arc<Built>>> {
    each_job(jobs, build_one)
}

#[cfg(test)]
thread_local! {
    /// Threads (caller included) every [`each_job`] of this thread runs on, past the budget.
    static FORCE_THREADS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with every [`each_job`] of this thread on exactly `n` threads: tests set no global.
#[cfg(test)]
fn with_threads<T>(n: usize, f: impl FnOnce() -> T) -> T {
    let old = FORCE_THREADS.replace(Some(n));
    let r = f();
    FORCE_THREADS.set(old);
    r
}

/// `one` of every job, in order, on the caller plus the threads spare in the process budget
/// ([`ddc_geom::pool`], capped by the kernel thread count); a short list stays on the caller.
fn each_job<J: Sync, R: Send>(jobs: &[J], one: impl Fn(&J) -> R + Sync) -> Vec<R> {
    #[cfg(test)]
    if let Some(n) = FORCE_THREADS.get() {
        return each_job_on(jobs, n.saturating_sub(1), one);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let cap = ddc_geom::layered::threads().saturating_sub(1);
    #[cfg(target_arch = "wasm32")]
    let cap = 0;
    let lease = ddc_geom::pool::lease_for(jobs.len(), cap);
    each_job_on(jobs, lease.count(), one)
}

/// `one` of every job, in order, on the caller plus `extra` threads (each result depends on its
/// own job only, so not on `extra`). The listener of the caller hears how many are done.
fn each_job_on<J: Sync, R: Send>(jobs: &[J], extra: usize, one: impl Fn(&J) -> R + Sync) -> Vec<R> {
    let (tick, done) = (crate::tick::current(), std::sync::atomic::AtomicUsize::new(0));
    let total = jobs.len();
    crate::perf::count("comp.built", total);
    if let Some(t) = &tick {
        t("comp", 0, total as u64);
    }
    #[cfg(target_arch = "wasm32")]
    let extra = 0;
    #[cfg(test)]
    LAST_BUILD.set((total, 1 + extra.min(total.saturating_sub(1))));
    ddc_geom::pool::each(jobs, extra, |j| {
        let r = one(j);
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(t) = &tick {
            t("comp", n as u64, total as u64);
        }
        r
    })
}

/// Snapshots and deletes the instances held by a host (`col` = host_wall | host_slab | host_ceiling | host_roof).
pub(crate) fn drop_hosted(db: &Connection, inv: Inv, col: &str, id: i64) -> Result<Inv, Error> {
    let inv = inv.restore(db, "comp", col, id)?;
    db.execute(&format!("DELETE FROM comp WHERE {col}=?1"), [id])?;
    Ok(inv)
}

/// New text may not name faces its parts lack; what the text before it named stays.
pub(crate) fn refuse_unknown_marks(f: &Family, old: Option<&str>) -> Result<(), Error> {
    let had = old.and_then(|d| Family::parse(d).ok()).map(|f| f.unknown_marks()).unwrap_or_default();
    let new: Vec<String> = f.unknown_marks().into_iter().filter(|m| !had.contains(m)).collect();
    if new.is_empty() {
        return Ok(());
    }
    invalid(format!("{}: no face or hole of that name", new.join(", ")))
}

/// Family by text within an open transaction (import): same name and text yields the existing one,
/// same name with different text yields a new name "Name (2)".
pub fn family_into(db: &Connection, def: &str) -> Result<i64, Error> {
    let def = &*ddc_geom::component::name::canon(def);
    let f = Family::parse(def).map_err(fam_err)?;
    let mut name = f.name.clone();
    for k in 2.. {
        let same: Option<(i64, String)> = db
            .prepare_cached("SELECT id, def FROM comp_family WHERE name=?1")?
            .query_row([&name], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match same {
            Some((id, d)) if d == def => return Ok(id),
            Some(_) => name = format!("{} ({k})", f.name),
            None => break,
        }
    }
    let def = if name == f.name {
        def.to_string()
    } else {
        rename(def, &name)
    };
    let def = unique_uid(db, &def)?;
    let f = Family::parse(&def).map_err(fam_err)?;
    db.execute(
        "INSERT INTO comp_family(name, category, host, def) VALUES (?1,?2,?3,?4)",
        params![f.name, f.category.name(), f.hosting.name(), def],
    )?;
    let id = db.last_insert_rowid();
    for t in &f.types {
        db.execute(
            "INSERT INTO comp_type(family, name, vals) VALUES (?1,?2,?3)",
            params![id, t.name, f.assignments_text(&t.values)],
        )?;
    }
    Ok(id)
}

/// The family [`family_into`] would answer with; `None` when it would add one.
pub(crate) fn family_known(db: &Connection, def: &str) -> Result<Option<i64>, Error> {
    let def = &*ddc_geom::component::name::canon(def);
    let f = Family::parse(def).map_err(fam_err)?;
    let mut name = f.name.clone();
    for k in 2.. {
        let same: Option<(i64, String)> = db
            .query_row("SELECT id, def FROM comp_family WHERE name=?1", [&name], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match same {
            Some((id, d)) if d == def => return Ok(Some(id)),
            Some(_) => name = format!("{} ({k})", f.name),
            None => break,
        }
    }
    Ok(None)
}

/// One family per `uid` in a project: a text whose uid another family already holds (a copy
/// saved under a new name) gets a fresh uid derived from its own text.
fn unique_uid(db: &Connection, def: &str) -> Result<String, Error> {
    let Some(uid) = Family::parse(def).ok().and_then(|f| f.meta.uid) else {
        return Ok(def.to_string());
    };
    let taken = |u: &str| -> Result<bool, Error> {
        let mut st = db.prepare("SELECT def FROM comp_family WHERE instr(def, ?1) > 0")?;
        let defs = st.query_map([format!("uid {u}")], |r| r.get::<_, String>(0))?;
        for d in defs {
            if Family::parse(&d?).is_ok_and(|f| f.meta.uid.as_deref() == Some(u)) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if !taken(&uid)? {
        return Ok(def.to_string());
    }
    let mut seed = def.to_string();
    loop {
        let fresh = ddcf::uid_for(&seed);
        if !taken(&fresh)? {
            return set_uid(def, &fresh);
        }
        seed.push('\n');
    }
}

/// `def` with its own `uid` statement replaced; an error when it has none, so a duplicate uid
/// is never saved silently.
pub(crate) fn set_uid(def: &str, uid: &str) -> Result<String, Error> {
    ddcf::replace_uid(def, uid)
        .ok_or_else(|| Error::Invalid("component: cannot replace the uid of a family text".into()))
}

fn rename(def: &str, name: &str) -> String {
    let mut out = vec![];
    let mut done = false;
    for l in def.lines() {
        if !done && l.trim_start().starts_with("family ") {
            out.push(format!("family {name}"));
            done = true;
        } else {
            out.push(l.to_string());
        }
    }
    out.join("\n") + "\n"
}

/// Family type by name and values (import): a match yields the existing one, otherwise a new one.
pub fn type_into(db: &Connection, family: i64, name: &str, vals: &str) -> Result<i64, Error> {
    let mut n = name.to_string();
    for k in 2.. {
        let same: Option<(i64, String)> = db
            .prepare_cached("SELECT id, vals FROM comp_type WHERE family=?1 AND name=?2")?
            .query_row(params![family, n], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match same {
            Some((id, v)) if v == vals => return Ok(id),
            Some(_) => n = format!("{name} ({k})"),
            None => break,
        }
    }
    db.execute(
        "INSERT INTO comp_type(family, name, vals) VALUES (?1,?2,?3)",
        params![family, n, vals],
    )?;
    Ok(db.last_insert_rowid())
}

fn host_cols(h: CompHost) -> (Option<i64>, Option<i64>, Option<i64>) {
    match h {
        CompHost::None => (None, None, None),
        CompHost::Wall(w) => (Some(w), None, None),
        CompHost::Floor(s) => (None, Some(s), None),
        CompHost::Ceiling(c) => (None, None, Some(c)),
        CompHost::Roof { .. } => (None, None, None),
    }
}

/// A new place on a roof must be over it; one that a change of the roof left outside stays editable.
fn over_roof(db: &Connection, roofs: &mut Roofs, s: &CompSpec, old: Option<&CompSpec>) -> Result<(), Error> {
    let CompHost::Roof { id, .. } = s.host else { return Ok(()) };
    let same = |o: &CompSpec| matches!(o.host, CompHost::Roof { id: h, .. } if h == id) && (o.at.0, o.at.1) == (s.at.0, s.at.1);
    if old.is_some_and(same) {
        return Ok(());
    }
    match roofs.seat(db, id, s.at.0, s.at.1) {
        Some(seat) if seat.over => Ok(()),
        Some(_) => invalid(format!("component: point ({}, {}) is not over roof {id}", s.at.0, s.at.1)),
        None => invalid(format!("component: roof {id} cannot be built, nothing can stand on it")),
    }
}

/// Whether a family made for `h` can stand on `host`.
pub(crate) fn takes(h: Hosting, host: CompHost) -> bool {
    match (h, host) {
        (Hosting::Wall, CompHost::Wall(_)) => true,
        (Hosting::Wall, _) => false,
        (Hosting::Floor, CompHost::Floor(_) | CompHost::None) => true,
        (Hosting::Ceiling, CompHost::Ceiling(_) | CompHost::None) => true,
        (Hosting::Face, _) => true,
        (Hosting::None | Hosting::Floor, CompHost::Roof { .. }) => true,
        (Hosting::None, CompHost::None) => true,
        _ => false,
    }
}

/// Instance check: the host suits the family and exists, the body can be built.
/// Returns the level (the host's, if any) and the value text.
fn check(db: &Connection, cache: &mut Cache, s: &CompSpec) -> Result<(i64, String), Error> {
    let (f, tv) = cache.ctype(db, s.ctype)?;
    if !takes(f.hosting, s.host) {
        return invalid(format!(
            "component: family {} is {}-hosted, got {:?}",
            f.name,
            f.hosting.name(),
            s.host
        ));
    }
    let level = match s.host {
        CompHost::None => s.level,
        CompHost::Wall(w) => host_level(db, "wall", w)?,
        CompHost::Floor(x) => host_level(db, "slab", x)?,
        CompHost::Ceiling(x) => host_level(db, "ceiling", x)?,
        CompHost::Roof { id, .. } => host_level(db, "roof", id)?,
    };
    if !exists(db, "level", level)? {
        return invalid(format!("component: no level {level}"));
    }
    let (x, y, z) = s.at;
    if ![x, y, z, s.rotation].iter().all(|v| v.is_finite()) {
        return invalid("component: position must be finite");
    }
    if let CompHost::Wall(w) = s.host {
        let (a, b, bulge): ((f64, f64), (f64, f64), f64) = db.query_row(
            "SELECT ax, ay, bx, by, bulge FROM wall WHERE id=?1",
            [w],
            |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get(4)?)),
        )?;
        let len = ddc_geom::arc::axis_length(v2(a.0, a.1), v2(b.0, b.1), bulge);
        if x < -1e-9 || x > len + 1e-9 {
            return invalid(format!("component: {x} is outside wall {w} (length {len})"));
        }
    }
    let iv = f.assignments_text(&s.values);
    let r = f.resolve(&tv, &s.values).map_err(fam_err)?;
    f.build_check(&r, Lod::Medium).map_err(fam_err)?;
    Ok((level, iv))
}

/// [`check`] for one instance: (level, values text).
pub(crate) fn checked(db: &Connection, s: &CompSpec) -> Result<(i64, String), Error> {
    check(db, &mut Cache::default(), s)
}

/// Family id, family and values of type `ctype`, read through `db` (inside an operation too).
pub(crate) fn type_of(db: &Connection, ctype: i64) -> Result<(i64, Family, Vec<(String, Value)>), Error> {
    let fid: i64 = db
        .query_row("SELECT family FROM comp_type WHERE id=?1", [ctype], |r| r.get(0))
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no component type {ctype}")))?;
    let (f, v) = Cache::default().ctype(db, ctype)?;
    Ok((fid, (*f).clone(), (*v).clone()))
}

/// Family `fid`, read through `db`.
pub(crate) fn family_in(db: &Connection, fid: i64) -> Result<Family, Error> {
    Ok((*Cache::default().family(db, fid)?).clone())
}

/// New `comp` row of an already [`checked`] instance.
pub(crate) fn insert(db: &Connection, s: &CompSpec, level: i64, vals: &str) -> Result<i64, Error> {
    write(db, s, level, vals, None)
}

pub(crate) fn host_level(db: &Connection, table: &str, id: i64) -> Result<i64, Error> {
    db.query_row(
        &format!("SELECT level FROM {table} WHERE id=?1"),
        [id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| Error::Invalid(format!("component: no host {table} {id}")))
}

pub(crate) fn write(
    db: &Connection,
    s: &CompSpec,
    level: i64,
    vals: &str,
    id: Option<i64>,
) -> Result<i64, Error> {
    let (hw, hs, hc) = host_cols(s.host);
    let (hr, plumb) = match s.host {
        CompHost::Roof { id, plumb } => (Some(id), plumb.map(|p| p as i64)),
        _ => (None, None),
    };
    db.prepare_cached(
        "INSERT OR REPLACE INTO comp(id,level,ctype,x,y,z,rotation,mirror,host_wall,host_slab,host_ceiling,vals,tilt,host_roof,host_plumb) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
    )?
    .execute(params![
        id,
        level,
        s.ctype,
        s.at.0,
        s.at.1,
        s.at.2,
        s.rotation,
        s.mirror as i64,
        hw,
        hs,
        hc,
        vals,
        tilt_text(s.tilt),
        hr,
        plumb
    ])?;
    Ok(db.last_insert_rowid())
}

/// Instance `id` as stored.
pub(crate) fn spec_of(db: &Connection, id: i64) -> Result<CompSpec, Error> {
    let (s, vals) = db
        .query_row(
            "SELECT level,ctype,x,y,z,rotation,mirror,host_wall,host_slab,host_ceiling,host_roof,host_plumb,tilt,vals \
             FROM comp WHERE id=?1",
            [id],
            |r| {
                let s = CompSpec {
                    level: r.get(0)?,
                    ctype: r.get(1)?,
                    at: (r.get(2)?, r.get(3)?, r.get(4)?),
                    rotation: r.get(5)?,
                    mirror: r.get::<_, i64>(6)? != 0,
                    tilt: tilt_parse(r.get(12)?),
                    host: host_of_cols((r.get(7)?, r.get(8)?, r.get(9)?), r.get(10)?, r.get(11)?),
                    values: vec![],
                };
                Ok((s, r.get::<_, String>(13)?))
            },
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no such component {id}")))?;
    let (f, _) = Cache::default().ctype(db, s.ctype)?;
    Ok(CompSpec { values: f.assignments(&vals).map_err(fam_err)?, ..s })
}

impl Model {
    /// Loads a family from definition text with all its types; the name must be new.
    pub fn load_family(&mut self, def: &str) -> Result<i64, Error> {
        let def = &ddc_geom::component::parts::embed(def);
        let f = Family::parse(def).map_err(|e| def_err(def, e))?;
        refuse_unknown_marks(&f, None)?;
        if self.family_id(&f.name)?.is_some() {
            return invalid(format!("component family {} already exists", f.name));
        }
        if !f.types.is_empty() {
            crate::family_proof::check_all(&Text::of(def), &f).map_err(|e| def_err(def, e))?;
        }
        self.op("comp_family_add", |db| {
            let id = family_into(db, def)?;
            let inv =
                Inv::default()
                    .delete("comp_type", "family", id)
                    .delete("comp_family", "id", id);
            Ok((id, id, inv))
        })
    }

    /// Built-in library family by name (if already loaded, its id).
    pub fn load_library_family(&mut self, name: &str) -> Result<i64, Error> {
        if let Some(id) = self.family_id(name)? {
            return Ok(id);
        }
        let src = library_source(name)
            .ok_or_else(|| Error::Invalid(format!("no library family {name}")))?;
        self.load_family(src)
    }

    /// Replaces a family definition (same name); types from the new text are added,
    /// existing ones are kept; all instances must still build.
    pub fn reload_family(&mut self, id: i64, def: &str) -> Result<(), Error> {
        let def = &ddc_geom::component::parts::embed(def);
        let f = Family::parse(def).map_err(|e| def_err(def, e))?;
        let old: String = self
            .db
            .query_row("SELECT name FROM comp_family WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no component family {id}")))?;
        if old != f.name {
            return invalid("reload_family: the family name must stay the same");
        }
        refuse_unknown_marks(&f, Some(&self.family_def(id)?))?;
        let comps = self.family_comps(id)?;
        self.keep_joined("comp_family_edit", &comps, |m| m.op("comp_family_edit", |db| {
            let (inv, _) = reload_into(db, id, &f, def, false)?;
            Ok(((), id, inv))
        }))
    }

    pub fn family_id(&self, name: &str) -> Result<Option<i64>, Error> {
        Ok(self
            .db
            .query_row("SELECT id FROM comp_family WHERE name=?1", [name], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn family(&self, id: i64) -> Result<Family, Error> {
        Ok((*Cache::default().family(&self.db, id)?).clone())
    }

    /// Model families: (id, name).
    pub fn families(&self) -> Result<Vec<(i64, String)>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id, name FROM comp_family ORDER BY name")?;
        let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// The name of the group the element is a member of.
    pub fn group_name_of(&self, kind: &str, id: i64) -> Result<Option<String>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT g.name FROM group_member m JOIN group_inst i ON i.id=m.inst JOIN el_group g ON g.id=i.grp \
             WHERE m.kind=?1 AND m.ref=?2",
        )?;
        let mut rows = st.query_map(rusqlite::params![kind, id], |r| r.get(0))?;
        Ok(rows.next().transpose()?)
    }

    /// Component types whose instances differ by values of their own: (type, how many different sets,
    /// "none" being one of them). Types with a single set are left out.
    pub fn type_versions(&self) -> Result<Vec<(i64, u32)>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT ctype, COUNT(DISTINCT vals) FROM comp GROUP BY ctype HAVING COUNT(DISTINCT vals) > 1 ORDER BY ctype",
        )?;
        let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// Instances of a component type per level, lowest first.
    pub fn comp_type_levels(&self, ctype: i64) -> Result<Vec<(String, u64)>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT l.name, COUNT(*) FROM comp c JOIN level l ON l.id=c.level WHERE c.ctype=?1 \
             GROUP BY l.id ORDER BY l.elevation, l.id",
        )?;
        let r = st.query_map([ctype], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// Instances of a component type: the component, the opening it fills, and whether either is pinned.
    pub fn comp_type_instances(&self, ctype: i64) -> Result<Vec<(i64, Option<i64>, bool)>, Error> {
        let mut st = self.db.prepare_cached(
            "SELECT c.id, l.opening FROM comp c LEFT JOIN opening_comp l ON l.comp=c.id WHERE c.ctype=?1 ORDER BY c.id",
        )?;
        let rows: Vec<(i64, Option<i64>)> = st
            .query_map([ctype], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        rows.into_iter()
            .map(|(c, o)| {
                let pinned = self.is_pinned("comp", c)?
                    || match o {
                        Some(o) => self.is_pinned("opening", o)?,
                        None => false,
                    };
                Ok((c, o, pinned))
            })
            .collect()
    }

    /// Instances of every type of a family.
    pub fn family_comp_count(&self, family: i64) -> Result<u64, Error> {
        let sql = "SELECT COUNT(*) FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE t.family=?1";
        Ok(self.db.query_row(sql, [family], |r| r.get::<_, i64>(0))? as u64)
    }

    /// Family types: (id, name).
    pub fn comp_types(&self, family: i64) -> Result<Vec<(i64, String)>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id, name FROM comp_type WHERE family=?1 ORDER BY id")?;
        let r = st.query_map([family], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    pub fn comp_type_id(&self, family: i64, name: &str) -> Result<Option<i64>, Error> {
        Ok(self
            .db
            .query_row(
                "SELECT id FROM comp_type WHERE family=?1 AND name=?2",
                params![family, name],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Type values.
    pub fn comp_type_values(&self, ctype: i64) -> Result<Vec<(String, Value)>, Error> {
        Ok((*Cache::default().ctype(&self.db, ctype)?.1).clone())
    }

    /// New family type (duplicate with changed values).
    pub fn add_comp_type(
        &mut self,
        family: i64,
        name: &str,
        values: &[(String, Value)],
    ) -> Result<i64, Error> {
        let f = self.family(family)?;
        if self.comp_type_id(family, name)?.is_some() || name.trim().is_empty() {
            return invalid(format!("component type '{name}' exists or is empty"));
        }
        keeps_sides(&f, (&[], &[]), (values, &[]))?;
        self.add_stored_type(family, name, values)
    }

    /// `add_comp_type` for a type that already exists in another model: taken as it is.
    pub(crate) fn add_stored_type(
        &mut self,
        family: i64,
        name: &str,
        values: &[(String, Value)],
    ) -> Result<i64, Error> {
        let f = self.family(family)?;
        if self.comp_type_id(family, name)?.is_some() || name.trim().is_empty() {
            return invalid(format!("component type '{name}' exists or is empty"));
        }
        let r = f.resolve(values, &[]).map_err(fam_err)?;
        f.build_check(&r, Lod::Medium).map_err(fam_err)?;
        let vals = f.assignments_text(values);
        self.op("comp_type_add", |db| {
            db.execute(
                "INSERT INTO comp_type(family, name, vals) VALUES (?1,?2,?3)",
                params![family, name, vals],
            )?;
            let id = db.last_insert_rowid();
            Ok((id, id, Inv::default().delete("comp_type", "id", id)))
        })
    }

    /// Changes type values; all its instances must still build.
    pub fn set_comp_type_values(
        &mut self,
        ctype: i64,
        values: &[(String, Value)],
    ) -> Result<(), Error> {
        let fid: i64 = self
            .db
            .query_row("SELECT family FROM comp_type WHERE id=?1", [ctype], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no component type {ctype}")))?;
        let f = self.family(fid)?;
        let old = self.comp_type_values(ctype)?;
        keeps_sides(&f, (old.as_slice(), &[][..]), (values, &[][..]))?;
        for own in instance_values(&self.db, ctype)? {
            let iv = f.assignments(&own).map_err(fam_err)?;
            keeps_sides(&f, (old.as_slice(), iv.as_slice()), (values, iv.as_slice()))?;
        }
        let vals = f.assignments_text(values);
        let comps = self.type_comps(ctype)?;
        self.keep_joined("comp_type_edit", &comps, |m| m.op("comp_type_edit", |db| {
            let inv = Inv::default().restore(db, "comp_type", "id", ctype)?;
            let was = crate::opening_comp::fill_sizes(db, fid)?;
            db.execute(
                "UPDATE comp_type SET vals=?2 WHERE id=?1",
                params![ctype, vals],
            )?;
            let r = f.resolve(values, &[]).map_err(fam_err)?;
            f.build_check(&r, Lod::Medium).map_err(fam_err)?;
            check_instances(db, &format!("ctype={ctype}"))?;
            Ok(((), ctype, crate::opening_comp::follow_types(db, &was)?.then(inv)))
        }))
    }

    /// Family type values in one operation: existing ones are changed by name,
    /// new ones are added; every type and all instances must build.
    pub fn set_comp_types(
        &mut self,
        family: i64,
        types: &[(String, Vec<(String, Value)>)],
    ) -> Result<(), Error> {
        let f = self.family(family)?;
        let mut rows = vec![];
        for (name, values) in types {
            if name.trim().is_empty() {
                return invalid("empty component type name");
            }
            let r = f.resolve(values, &[]).map_err(fam_err)?;
            f.build_check(&r, Lod::Medium).map_err(fam_err)?;
            if let Some(id) = self.comp_type_id(family, name.trim())? {
                let old = self.comp_type_values(id)?;
                keeps_sides(&f, (old.as_slice(), &[][..]), (values.as_slice(), &[][..]))?;
            } else {
                keeps_sides(&f, (&[], &[]), (values, &[]))?;
            }
            rows.push((name.trim().to_string(), f.assignments_text(values)));
        }
        let comps = self.family_comps(family)?;
        self.keep_joined("comp_type_edit", &comps, |m| m.op("comp_type_edit", |db| {
            let max: i64 = db.query_row("SELECT coalesce(max(id),0) FROM comp_type", [], |r| {
                r.get(0)
            })?;
            let inv = Inv::default()
                .sql(
                    "DELETE FROM comp_type WHERE family=?1 AND id>?2",
                    vec![family.into(), max.into()],
                )
                .restore(db, "comp_type", "family", family)?;
            let was = crate::opening_comp::fill_sizes(db, family)?;
            for (name, vals) in &rows {
                db.execute(
                    "INSERT INTO comp_type(family, name, vals) VALUES (?1,?2,?3) \
                     ON CONFLICT(family, name) DO UPDATE SET vals=excluded.vals",
                    params![family, name, vals],
                )?;
            }
            check_instances(
                db,
                &format!("ctype IN (SELECT id FROM comp_type WHERE family={family})"),
            )?;
            Ok(((), family, crate::opening_comp::follow_types(db, &was)?.then(inv)))
        }))
    }

    pub fn delete_comp_type(&mut self, id: i64) -> Result<(), Error> {
        self.delete_ref("comp_type", "comp_type_delete", id, &[])
    }

    /// Deletes a family with its types; while instances exist, `Referenced`.
    pub fn delete_family(&mut self, id: i64) -> Result<(), Error> {
        let used: Vec<i64> = {
            let mut st = self.db.prepare(
                "SELECT c.id FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE t.family=?1 ORDER BY c.id",
            )?;
            let v = st
                .query_map([id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            v
        };
        if !used.is_empty() {
            return Err(Error::Referenced {
                kind: "comp_family",
                id,
                by: used.into_iter().map(|c| ("comp", c)).collect(),
            });
        }
        self.op("comp_family_delete", |db| {
            if !exists(db, "comp_family", id)? {
                return invalid(format!("no component family {id}"));
            }
            let inv = Inv::default()
                .restore(db, "comp_family", "id", id)?
                .restore(db, "comp_type", "family", id)?;
            db.execute("DELETE FROM comp_type WHERE family=?1", [id])?;
            db.execute("DELETE FROM comp_family WHERE id=?1", [id])?;
            Ok(((), id, inv))
        })
    }

    pub fn add_component(&mut self, s: &CompSpec) -> Result<i64, Error> {
        Ok(self.add_components(std::slice::from_ref(s))?[0])
    }

    /// Several instances in one operation (one undo).
    pub fn add_components(&mut self, specs: &[CompSpec]) -> Result<Vec<i64>, Error> {
        if specs.is_empty() {
            return invalid("no components");
        }
        let (mut cache, mut roofs) = (Cache::default(), Roofs::default());
        let mut checked: HashMap<(i64, String), ()> = HashMap::new();
        let mut rows = Vec::with_capacity(specs.len());
        for s in specs {
            let vals = cache
                .ctype(&self.db, s.ctype)?
                .0
                .assignments_text(&s.values);
            // identical type and values are checked once; host and placement always
            let key = (s.ctype, vals);
            // a wall family is never checked by its twin that has a host
            let wall_family = cache.ctype(&self.db, s.ctype)?.0.hosting == Hosting::Wall;
            if checked.contains_key(&key) && s.host == CompHost::None && !wall_family {
                if !exists(&self.db, "level", s.level)? {
                    return invalid(format!("component: no level {}", s.level));
                }
                if ![s.at.0, s.at.1, s.at.2, s.rotation]
                    .iter()
                    .all(|v| v.is_finite())
                {
                    return invalid("component: position must be finite");
                }
                rows.push((s.level, key.1));
                continue;
            }
            let lv = check(&self.db, &mut cache, s)?;
            over_roof(&self.db, &mut roofs, s, None)?;
            // own values no instance of this type holds yet are new ones; copies are not
            if !s.values.is_empty() && !checked.contains_key(&key) && !held(&self.db, key.0, &key.1)? {
                let (f, tv) = cache.ctype(&self.db, s.ctype)?;
                let iv = f.assignments(&key.1).map_err(fam_err)?;
                if let (Ok(was), Ok(now)) = (f.resolve(&tv, &[]), f.resolve(&tv, &iv)) {
                    keeps_rules(&f, &was, &now)?;
                }
            }
            checked.insert(key, ());
            rows.push(lv);
        }
        self.op("comp_add", |db| {
            let lo: i64 =
                db.query_row("SELECT COALESCE(MAX(rowid),0) FROM comp", [], |r| r.get(0))?;
            let mut ids = Vec::with_capacity(specs.len());
            for (s, (level, vals)) in specs.iter().zip(&rows) {
                ids.push(write(db, s, *level, vals, None)?);
            }
            let inv = Inv::default().sql(
                "DELETE FROM comp WHERE rowid>?1",
                vec![rusqlite::types::Value::Integer(lo)],
            );
            Ok((ids.clone(), ids[0], inv))
        })
    }

    pub fn update_component(&mut self, id: i64, s: &CompSpec) -> Result<(), Error> {
        let (level, vals) = check(&self.db, &mut Cache::default(), s)?;
        let (ctype, was): (i64, String) = self
            .db
            .query_row("SELECT ctype, vals FROM comp WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no such component {id}")))?;
        over_roof(&self.db, &mut Roofs::default(), s, Some(&self.component(id)?))?;
        // another type is another body; only a change of values is compared
        if ctype == s.ctype && was != vals {
            let (f, tv) = Cache::default().ctype(&self.db, ctype)?;
            let (a, b) = (f.assignments(&was).map_err(fam_err)?, f.assignments(&vals).map_err(fam_err)?);
            keeps_sides(&f, (tv.as_slice(), a.as_slice()), (tv.as_slice(), b.as_slice()))?;
        }
        self.op("comp_edit", |db| {
            if !exists(db, "comp", id)? {
                return invalid(format!("no such component {id}"));
            }
            let inv = Inv::default().restore(db, "comp", "id", id)?;
            write(db, s, level, &vals, Some(id))?;
            Ok(((), id, inv))
        })
    }

    /// Gives every instance in `ids` the type `ctype`: one operation, one undo step.
    /// The type must be of the instance's own family. Each instance is checked against the new
    /// type (hosting, its own values, build) before the first write; one refusal names the
    /// instance and changes nothing.
    pub fn set_components_type(&mut self, ids: &[i64], ctype: i64) -> Result<(), Error> {
        self.retype_components(ids, ctype, true)
    }

    /// The same for a replacement: the type may be of another family.
    pub fn replace_components_type(&mut self, ids: &[i64], ctype: i64) -> Result<(), Error> {
        self.retype_components(ids, ctype, false)
    }

    fn retype_components(&mut self, ids: &[i64], ctype: i64, same_family: bool) -> Result<(), Error> {
        if ids.is_empty() {
            return invalid("no components");
        }
        let family_of = |db: &Connection, t: i64| -> Result<Option<i64>, Error> {
            Ok(db
                .query_row("SELECT family FROM comp_type WHERE id=?1", [t], |r| r.get(0))
                .optional()?)
        };
        let Some(family) = family_of(&self.db, ctype)? else {
            return invalid(format!("no such component type {ctype}"));
        };
        let mut cache = Cache::default();
        let mut rows = Vec::with_capacity(ids.len());
        for (done, &id) in ids.iter().enumerate() {
            crate::mep::follow_step(done, ids.len())?;
            let mut s = self.component(id)?;
            if same_family && family_of(&self.db, s.ctype)? != Some(family) {
                return invalid(format!(
                    "component {id}: type {ctype} is of another family; a component takes only a type of its own family"
                ));
            }
            s.ctype = ctype;
            let (level, vals) = check(&self.db, &mut cache, &s)
                .map_err(|e| Error::Invalid(format!("component {id}: {e}")))?;
            rows.push((id, s, level, vals));
        }
        self.keep_joined("comp_type_assign", ids, |m| m.op("comp_type_assign", |db| {
            let mut inv = Inv::default();
            for (id, s, level, vals) in &rows {
                inv = inv.restore(db, "comp", "id", *id)?;
                write(db, s, *level, vals, Some(*id))?;
            }
            Ok(((), ids[0], inv))
        }))
    }

    pub fn delete_component(&mut self, id: i64) -> Result<(), Error> {
        self.mep_close_gap("comp_delete", id, |m| m.op("comp_delete", |db| {
            let inv = Inv::default()
                .restore(db, "comp", "id", id)?
                .restore(db, "solid_comp", "comp", id)?
                .then(crate::joints::detach(db, id)?);
            if db.execute("DELETE FROM comp WHERE id=?1", [id])? == 0 {
                return invalid(format!("no such component {id}"));
            }
            db.execute("DELETE FROM solid_comp WHERE comp=?1", [id])?;
            Ok(((), id, inv))
        }))
    }

    pub fn component_in_wall(&self, id: i64) -> Result<Option<InWall>, Error> {
        in_wall(&self.db, id)
    }

    pub fn component(&self, id: i64) -> Result<CompSpec, Error> {
        spec_of(&self.db, id)
    }

    /// Instances (all levels when None), by id.
    pub fn components(&self, level: Option<i64>) -> Result<Vec<i64>, Error> {
        let mut st = self
            .db
            .prepare("SELECT id FROM comp WHERE ?1 IS NULL OR level=?1 ORDER BY id")?;
        let r = st.query_map([level], |r| r.get(0))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    pub fn component_quantities(&self, id: i64) -> Result<CompQty, Error> {
        self.db
            .query_row(
                "SELECT q.wx,q.wy,q.wz,q.wrot,q.wmirror,q.volume,q.surface,q.x0,q.y0,q.z0,q.x1,q.y1,q.z1, \
                 COALESCE((SELECT k.tilt FROM comp_lean k WHERE k.comp=c.id), c.tilt) FROM comp_qty q JOIN comp c ON c.id=q.comp WHERE q.comp=?1",
                [id],
                |r| {
                    Ok(CompQty {
                        placement: Placement {
                            origin: (r.get(0)?, r.get(1)?, r.get(2)?),
                            rotation: r.get(3)?,
                            mirror: r.get::<_, i64>(4)? != 0,
                            tilt: tilt_parse(r.get(13)?),
                        },
                        volume: r.get(5)?,
                        surface: r.get(6)?,
                        bbox: [(r.get(7)?, r.get(8)?, r.get(9)?), (r.get(10)?, r.get(11)?, r.get(12)?)],
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("component {id} has no quantities")))
    }

    /// Where instance `id` stands now: while a hold leaves `comp_qty` behind the rows, from the
    /// rows, by the function that fills `comp_qty`.
    pub(crate) fn placement_now(&self, id: i64) -> Result<Placement, Error> {
        if !self.regen.owed {
            return Ok(self.component_quantities(id)?.placement);
        }
        rows(&self.db, "WHERE c.id=?1", Some(id))?
            .pop()
            .as_ref()
            .and_then(placement)
            .ok_or_else(|| Error::Invalid(format!("component {id} has no quantities")))
    }

    /// Schedule: rows by (family, type, id) with all parameter values.
    pub fn component_schedule(&self) -> Result<Vec<ScheduleRow>, Error> {
        let mut cache = Cache::default();
        let raw: Vec<(i64, i64, i64, String, String, String, f64, f64)> = {
            let mut st = self.db.prepare(
                "SELECT c.id, c.ctype, c.level, (c.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=c.host_wall), '')), f.name, t.name, q.volume, q.surface \
                 FROM comp c JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
                 JOIN comp_qty q ON q.comp=c.id ORDER BY f.name, t.name, c.id",
            )?;
            let v = st
                .query_map([], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                })?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut out = vec![];
        for (id, ctype, level, vals, family, type_name, volume, surface) in raw {
            let (f, _) = cache.ctype(&self.db, ctype)?;
            let Some(r) = cache.resolve(&self.db, ctype, &vals)? else {
                continue;
            };
            let params = f
                .params
                .iter()
                .map(|p| {
                    let v = if p.kind.is_text() {
                        Value::Text(r.texts.get(&p.name).cloned().unwrap_or_default())
                    } else {
                        Value::Num(r.num(&p.name).unwrap_or(0.0))
                    };
                    (p.name.clone(), p.kind, v)
                })
                .collect();
            out.push(ScheduleRow {
                id,
                family,
                type_name,
                category: f.category.name(),
                level,
                host: self.component(id)?.host,
                volume,
                surface,
                params,
            });
        }
        Ok(out)
    }

    /// Count and volume by (family, type).
    pub fn component_counts(&self) -> Result<Vec<(String, String, i64, f64)>, Error> {
        let mut st = self.db.prepare(
            "SELECT f.name, t.name, count(*), sum(q.volume) FROM comp c \
             JOIN comp_type t ON t.id=c.ctype JOIN comp_family f ON f.id=t.family \
             JOIN comp_qty q ON q.comp=c.id GROUP BY f.name, t.name ORDER BY f.name, t.name",
        )?;
        let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(r.collect::<Result<_, _>>()?)
    }

    /// Scene: shared meshes (one per family and value set) and instance placements.
    pub fn component_scene(&self, lod: Lod, level: Option<i64>) -> Result<CompScene, Error> {
        self.scene_of(lod, lod, level, None, false)
    }

    /// Scene of these components alone: only their families are built.
    pub fn component_scene_of(&self, lod: Lod, ids: &std::collections::HashSet<i64>) -> Result<CompScene, Error> {
        self.scene_of(lod, lod, None, Some(ids), false)
    }

    /// Scene with plants asked at `plant_lod` (still coarsened in a crowd) and the rest at `lod`.
    /// A plant's `Scale` goes into its placement, so plants of one type share one mesh.
    pub fn component_scene_plants(
        &self,
        lod: Lod,
        plant_lod: Lod,
        level: Option<i64>,
    ) -> Result<CompScene, Error> {
        self.scene_of(lod, plant_lod, level, None, true)
    }

    /// `view`: families over the triangle cap of their level are drawn coarser (and listed in
    /// `simplified`); without it every family is built at the level asked.
    fn scene_of(
        &self,
        lod: Lod,
        plant_lod: Lod,
        level: Option<i64>,
        only: Option<&std::collections::HashSet<i64>>,
        view: bool,
    ) -> Result<CompScene, Error> {
        let mut cache = Cache::default();
        let mut scene = CompScene::default();
        // one component is looked up, more are picked from the rows
        let one = only.filter(|o| o.len() == 1).and_then(|o| o.iter().next().copied());
        let mut rows: Vec<(i64, i64, String, i64, Placement)> = {
            let mut st = self.db.prepare_cached(
                "SELECT c.id, c.ctype, (c.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=c.host_wall), '')), t.family, q.wx, q.wy, q.wz, q.wrot, q.wmirror, COALESCE((SELECT k.tilt FROM comp_lean k WHERE k.comp=c.id), c.tilt) FROM comp c \
                 JOIN comp_qty q ON q.comp=c.id JOIN comp_type t ON t.id=c.ctype \
                 WHERE (?1 IS NULL OR c.level=?1) AND (?2 IS NULL OR c.id=?2) ORDER BY c.id",
            )?;
            let v = st
                .query_map([level, one], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        Placement {
                            origin: (r.get(4)?, r.get(5)?, r.get(6)?),
                            rotation: r.get(7)?,
                            mirror: r.get::<_, i64>(8)? != 0,
                            tilt: tilt_parse(r.get(9)?),
                        },
                    ))
                })?
                .collect::<Result<_, _>>()?;
            v
        };
        let plants = plant_count(&mut cache, &self.db, rows.iter().map(|r| r.1));
        let (crowd, rank) = plant_level(plant_lod, plants, self.plant_rank[0].load(Ordering::Relaxed), Crowd::Scene);
        match only {
            Some(o) => rows.retain(|r| o.contains(&r.0)),
            None => self.plant_rank[0].store(rank, Ordering::Relaxed),
        }
        // the distinct bodies are found first, built together and entered in the order the rows
        // first meet them, so the scene is the one a row-by-row build makes
        struct Job {
            fam: Arc<Family>,
            r: Arc<Resolved>,
            lod: Lod,
            view: bool,
        }
        let mut jobs: Vec<Job> = vec![];
        let mut job_of: HashMap<(i64, String), usize> = HashMap::new();
        let mut pending: HashMap<(i64, String), Option<(usize, f64)>> = HashMap::new();
        for (_, ctype, vals, family, _) in &rows {
            let vk = (*ctype, vals.clone());
            if pending.contains_key(&vk) {
                continue;
            }
            let (f, _) = cache.ctype(&self.db, *ctype)?;
            let (unit, scale) = match f.assignments(&vk.1) {
                Ok(iv) => {
                    let (u, s) = plant_unit_values(&f, &iv);
                    (f.assignments_text(&u), s)
                }
                Err(_) => (vk.1.clone(), 1.0),
            };
            let job = match cache.resolve(&self.db, *ctype, &unit)? {
                Some(r) => {
                    let key = (*family, ddc_geom::component::cache_key(&r));
                    match job_of.get(&key) {
                        Some(i) => Some(*i),
                        None => {
                            let lod = if is_plant(&f) { crowd } else { lod };
                            let view = view && !is_plant(&f);
                            jobs.push(Job { fam: f, r, lod, view });
                            job_of.insert(key, jobs.len() - 1);
                            Some(jobs.len() - 1)
                        }
                    }
                }
                None => None,
            };
            pending.insert(vk, job.map(|j| (j, scale)));
        }
        let built = each_job(&jobs, |j| {
            if ddc_geom::cancel::requested() {
                return None;
            }
            if j.view {
                j.fam.build_view(&j.r, j.lod).ok()
            } else {
                j.fam.build_lenient_shown(&j.r, j.lod).map(|(b, _)| (b, false)).ok()
            }
        });
        let mut mesh_of: Vec<Option<usize>> = Vec::with_capacity(jobs.len());
        for (j, b) in jobs.iter().zip(built) {
            let Some((b, cut)) = b else {
                mesh_of.push(None);
                continue;
            };
            if cut && !scene.simplified.contains(&j.fam.name) {
                scene.simplified.push(j.fam.name.clone());
            }
            scene.materials.push(b.parts.iter().map(|p| p.material.clone()).collect());
            scene.colors.push(b.parts.iter().map(|p| p.color).collect());
            scene.lods.push(coarser(&j.fam, &j.r, j.lod, &b));
            scene.meshes.push(Arc::new(b.mesh));
            mesh_of.push(Some(scene.meshes.len() - 1));
        }
        for (id, ctype, vals, family, placement) in rows {
            let Some(Some((job, scale))) = pending.get(&(ctype, vals)).copied() else { continue };
            if let Some(mesh) = mesh_of[job] {
                scene.instances.push(CompInstance {
                    id,
                    family,
                    ctype,
                    mesh,
                    placement,
                    scale,
                });
            }
        }
        Ok(scene)
    }

    /// Plan symbols of a level's components (except ceiling ones, which belong to the ceiling plan).
    pub fn components_plan(&self, level: i64, lod: Lod) -> Result<Vec<ViewPrim>, Error> {
        let mut cache = Cache::default();
        let mut lines: HashMap<(i64, String), Option<Arc<Vec<(ddc_geom::V2, ddc_geom::V2)>>>> =
            HashMap::new();
        let rows: Vec<(i64, i64, String, Placement)> = {
            let mut st = self.db.prepare_cached(
                "SELECT c.id, c.ctype, (c.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=c.host_wall), '')), q.wx, q.wy, q.wz, q.wrot, q.wmirror, COALESCE((SELECT k.tilt FROM comp_lean k WHERE k.comp=c.id), c.tilt) FROM comp c \
                 JOIN comp_qty q ON q.comp=c.id WHERE c.level=?1 AND c.host_ceiling IS NULL ORDER BY c.id",
            )?;
            let v = st
                .query_map([level], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        Placement {
                            origin: (r.get(3)?, r.get(4)?, r.get(5)?),
                            rotation: r.get(6)?,
                            mirror: r.get::<_, i64>(7)? != 0,
                            tilt: tilt_parse(r.get(8)?),
                        },
                    ))
                })?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut out = vec![];
        let plants = plant_count(&mut cache, &self.db, rows.iter().map(|r| r.1));
        let (crowd, rank) = plant_level(lod, plants, self.plant_rank[1].load(Ordering::Relaxed), Crowd::Plan);
        self.plant_rank[1].store(rank, Ordering::Relaxed);
        for (id, ctype, vals, p) in rows {
            let k = (ctype, vals);
            let ls = match lines.get(&k) {
                Some(l) => l.clone(),
                None => {
                    let l = match cache.resolve(&self.db, ctype, &k.1)? {
                        Some(r) => {
                            let f = cache.ctype(&self.db, ctype)?.0;
                            let lod = if is_plant(&f) { crowd } else { lod };
                            f.build_lenient(&r, lod)
                            .ok()
                            .map(|(b, _)| Arc::new(b.plan))
                        }
                        None => None,
                    };
                    lines.insert(k, l.clone());
                    l
                }
            };
            for (a, b) in ls.iter().flat_map(|l| l.iter()) {
                let (pa, pb) = (p.apply((a.x, a.y, 0.0)), p.apply((b.x, b.y, 0.0)));
                out.push(ViewPrim::Edge {
                    table: "comp",
                    element: id,
                    class: LineClass::Projection,
                    a: (pa.0, pa.1),
                    b: (pb.0, pb.1),
                });
            }
        }
        Ok(out)
    }

    /// Cut fills of a level's components at `cut_height` above the level: every visible body of
    /// a component cut on its own, with that body's material, outlines with arcs recovered.
    pub fn components_cut(&self, level: i64, lod: Lod, cut_height: f64) -> Result<Vec<ViewPrim>, Error> {
        let elev: f64 = self
            .db
            .query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| r.get(0))
            .optional()?
            .unwrap_or(0.0);
        let z = elev + cut_height;
        let mut cache = Cache::default();
        let mut built: HashMap<(i64, String), Option<Arc<Built>>> = HashMap::new();
        let rows: Vec<(i64, i64, String, Placement)> = {
            let mut st = self.db.prepare_cached(
                "SELECT c.id, c.ctype, (c.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=c.host_wall), '')), q.wx, q.wy, q.wz, q.wrot, q.wmirror, COALESCE((SELECT k.tilt FROM comp_lean k WHERE k.comp=c.id), c.tilt) FROM comp c \
                 JOIN comp_qty q ON q.comp=c.id WHERE c.level=?1 AND c.host_ceiling IS NULL AND q.z0 <= ?2 AND q.z1 >= ?2 ORDER BY c.id",
            )?;
            let v = st
                .query_map(params![level, z], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        Placement {
                            origin: (r.get(3)?, r.get(4)?, r.get(5)?),
                            rotation: r.get(6)?,
                            mirror: r.get::<_, i64>(7)? != 0,
                            tilt: tilt_parse(r.get(8)?),
                        },
                    ))
                })?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut out = vec![];
        for (id, ctype, vals, p) in rows {
            let k = (ctype, vals);
            let b = match built.get(&k) {
                Some(b) => b.clone(),
                None => {
                    let b = match cache.resolve(&self.db, ctype, &k.1)? {
                        Some(r) => cache.ctype(&self.db, ctype)?.0.build_lenient_shown(&r, lod).ok().map(|(b, _)| Arc::new(b)),
                        None => None,
                    };
                    built.insert(k, b.clone());
                    b
                }
            };
            let Some(b) = b else { continue };
            out.extend(part_cuts(&b, &p, z, id));
        }
        Ok(out)
    }

    /// Plants placed in the model as world-space bodies for sections and elevations: the
    /// crown and trunk of every tree, shrub and hedge, cut or seen like any other body. Coarse
    /// when there are many of them; other components stay out of the views.
    pub fn plant_bodies(&self) -> Result<Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>, Error> {
        let mut cache = Cache::default();
        let n = plant_count(&mut cache, &self.db, self.comp_ctypes()?.into_iter());
        let lod = if n > 150 { Lod::Coarse } else { Lod::Medium };
        let cs = self.component_scene(lod, None)?;
        let (mut out, mut tris) = (vec![], 0usize);
        for i in &cs.instances {
            if !cache.ctype(&self.db, i.ctype).is_ok_and(|(f, _)| is_plant(&f)) {
                continue;
            }
            let m = &cs.meshes[i.mesh];
            tris += m.triangles.len();
            if tris > 3_000_000 {
                break;
            }
            let positions = m
                .positions
                .iter()
                .map(|p| {
                    let q = i.apply((p.x, p.y, p.z));
                    ddc_geom::v3(q.0, q.1, q.2)
                })
                .collect();
            out.push(("comp", i.id, String::new(), ddc_geom::mesh::Mesh { positions, triangles: m.triangles.clone(), face_of: m.face_of.clone() }));
        }
        Ok(out)
    }

    /// Components other than plants for sections and elevations at detail `lod`, the doors and
    /// windows in walls with them.
    pub(crate) fn comp_bodies(&self, lod: Lod) -> Result<crate::comp_seen::CompBodies, Error> {
        let mut out = crate::comp_seen::CompBodies::default();
        if self.comp_ctypes()?.is_empty() {
            return Ok(out);
        }
        let mut cache = Cache::default();
        out.scene = self.component_scene_plants(lod, Lod::Coarse, None)?;
        for (k, i) in out.scene.instances.iter().enumerate() {
            if !out.scene.meshes[i.mesh].triangles.is_empty() && cache.ctype(&self.db, i.ctype).is_ok_and(|(f, _)| !is_plant(&f)) {
                out.shown.push(k);
            }
        }
        Ok(out)
    }

    /// Site elements, by the (table, id) the views name them: plants, toposolids, and solids
    /// classed as site or geographic element or made of grass, soil, paving, gravel or asphalt,
    /// that reach out of the building's plan box (by [`SITE_MARGIN`]). A drawing of the building
    /// frames them out (a tree line, a lawn or a car park far off would shrink every view); an
    /// atrium tree, a planter or a green roof within the building stays in it.
    pub fn site_elements(&self) -> Result<std::collections::HashSet<(&'static str, i64)>, Error> {
        // candidates with their plan box; None: no box known, the element stays in the building
        let mut cand: Vec<((&'static str, i64), Option<[f64; 4]>)> = vec![];
        let rows: Vec<(i64, i64, f64, f64)> = {
            let mut st = self.db.prepare_cached("SELECT id, ctype, x, y FROM comp")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
            v
        };
        let mut cache = Cache::default();
        // plants, ground cover (paving, lawns, gravel), cars and people
        let mut outdoor: HashMap<i64, bool> = HashMap::new();
        for (id, ctype, x, y) in rows {
            let p = *outdoor.entry(ctype).or_insert_with(|| {
                cache.ctype(&self.db, ctype).is_ok_and(|(f, _)| {
                    is_plant(&f) || matches!(f.category, Category::Planting | Category::Entourage | Category::Vehicle) || ground_cover(&f.name)
                })
            });
            if p {
                cand.push((("comp", id), Some([x, y, x, y])));
            }
        }
        let topo: Vec<(i64, Option<f64>, Option<f64>, Option<f64>, Option<f64>)> = {
            let mut st = self.db.prepare_cached(
                "SELECT t.id, MIN(p.x), MIN(p.y), MAX(p.x), MAX(p.y) FROM toposolid t \
                 LEFT JOIN topo_point p ON p.topo = t.id GROUP BY t.id",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        for (id, a, b, c, d) in topo {
            // a terrain without points is no building part either
            let bx = match (a, b, c, d) {
                (Some(a), Some(b), Some(c), Some(d)) => [a, b, c, d],
                _ => [f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY],
            };
            cand.push((("toposolid", id), Some(bx)));
        }
        let solids: Vec<(i64, String, String, Option<f64>, Option<f64>, Option<f64>, Option<f64>)> = {
            let mut st = self.db.prepare_cached(
                "SELECT s.id, s.material, COALESCE(s.ifc_class, ''), q.x0, q.y0, q.x1, q.y1 FROM solid s \
                 LEFT JOIN solid_qty q ON q.solid = s.id WHERE s.void = 0",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        // a model of thousands of solids has a handful of materials
        let mut ground: HashMap<String, bool> = HashMap::new();
        for (id, material, class, a, b, c, d) in solids {
            let class = class.to_ascii_lowercase();
            let soil = *ground.entry(material).or_insert_with_key(|m| ground_cover(m));
            if soil || class == "ifcsite" || class == "ifcgeographicelement" {
                let bx = match (a, b, c, d) {
                    (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, c, d]),
                    _ => None,
                };
                cand.push((("solid", id), bx));
            }
        }
        if cand.is_empty() {
            return Ok(std::collections::HashSet::new());
        }
        let all: std::collections::HashSet<(&'static str, i64)> = cand.iter().map(|c| c.0).collect();
        let Some(h) = self.plan_bbox_but(&all)? else {
            // nothing but site: there is no building to keep them in
            return Ok(all);
        };
        let m = SITE_MARGIN;
        let inside = |b: [f64; 4]| b[0] >= h[0] - m && b[1] >= h[1] - m && b[2] <= h[2] + m && b[3] <= h[3] + m;
        Ok(cand
            .into_iter()
            .filter(|(_, b)| b.is_some_and(|b| !inside(b)))
            .map(|(k, _)| k)
            .collect())
    }

    fn comp_ctypes(&self) -> Result<Vec<i64>, Error> {
        let mut st = self.db.prepare_cached("SELECT ctype FROM comp")?;
        let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Assembled instance body (for export and properties).
    pub fn component_built(&self, id: i64, lod: Lod) -> Result<(Family, Resolved, Built), Error> {
        if lod != Lod::Coarse {
            return self.build_component(id, lod);
        }
        // what an instance is built from, word for word: equal texts give equal bodies
        let key: Option<[String; 3]> = self
            .db
            .prepare_cached(
                "SELECT f.def, t.vals, c.vals FROM comp c JOIN comp_type t ON t.id=c.ctype \
                 JOIN comp_family f ON f.id=t.family WHERE c.id=?1",
            )?
            .query_row([id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]))
            .optional()?;
        let Some(key) = key else { return self.build_component(id, lod) };
        if let Some(b) = COARSE.with(|c| c.borrow().get(&key).cloned()) {
            return Ok((*b).clone());
        }
        let b = self.build_component(id, lod)?;
        // a cancelled build may be a part of one
        if !ddc_geom::cancel::current().is_some_and(|t| t.is_cancelled()) {
            COARSE.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() >= COARSE_KEPT {
                    c.clear();
                }
                c.insert(key, std::rc::Rc::new(b.clone()));
            });
        }
        Ok(b)
    }

    /// Every placed part: id, type, its values with the thickness of the wall it stands in, level.
    pub(crate) fn motion_rows(&self) -> Result<Vec<(i64, i64, String, Option<i64>)>, Error> {
        let mut st = self.db.prepare("SELECT id, ctype, (comp.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=comp.host_wall), '')), level FROM comp ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub(crate) fn build_component(&self, id: i64, lod: Lod) -> Result<(Family, Resolved, Built), Error> {
        let (f, r) = self.resolve_component(id)?;
        let (b, _) = f.build_lenient_shown(&r, lod).map_err(fam_err)?;
        Ok((f, r, b))
    }

    /// The family of instance `id` and its parameter values, without building geometry.
    pub(crate) fn resolve_component(&self, id: i64) -> Result<(Family, Resolved), Error> {
        let (ctype, vals): (i64, String) = self
            .db
            .query_row(concat!("SELECT ctype, ", "(comp.vals || COALESCE((SELECT ', host:thickness=' || SUM(hl.thickness) || 'm' FROM wall hw JOIN wall_type_layer hl ON hl.wtype=hw.wtype WHERE hw.id=comp.host_wall), ''))", " FROM comp WHERE id=?1"), [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no such component {id}")))?;
        let mut cache = Cache::default();
        let (f, tv) = cache.ctype(&self.db, ctype)?;
        let iv = f.assignments(&vals).map_err(fam_err)?;
        let r = f.resolve(&tv, &iv).map_err(fam_err)?;
        Ok(((*f).clone(), r))
    }
}

/// All instances selected by `filter` (on the comp table) must build.
/// All family types build (including those with no instances in the project).
fn text_of_family(db: &Connection, family: i64) -> Result<Text, Error> {
    let q = "SELECT def FROM comp_family WHERE id=?1";
    let def = db.prepare_cached(q)?.query_row([family], |r| r.get::<_, String>(0)).optional()?;
    Ok(Text::of(&def.ok_or_else(|| Error::Invalid(format!("no component family {family}")))?))
}

pub(crate) fn check_types(db: &Connection, family: i64) -> Result<(), Error> {
    let mut st = db.prepare("SELECT id FROM comp_type WHERE family=?1")?;
    let ids: Vec<i64> = st
        .query_map([family], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut cache = Cache::default();
    let text = text_of_family(db, family)?;
    for id in ids {
        let (f, tv) = cache.ctype(db, id)?;
        text.builds(&f, &tv, &[]).map_err(fam_err)?;
    }
    Ok(())
}

/// Replaces the definition of family `id` within an operation (shared by reload and load from the
/// editor): types from the text are added (`overwrite` also overwrites them), all types and
/// instances must build. Project families that embed this family via a
/// `begin … end` block get the new block text and are checked the same way (down the nesting chain).
/// Returns the inverse operation and the number of updated embedding families.
pub(crate) fn reload_into(
    db: &Connection,
    id: i64,
    f: &Family,
    def: &str,
    overwrite: bool,
) -> Result<(Inv, usize), Error> {
    let was = crate::opening_comp::fill_sizes(db, id)?;
    reload_over(db, id, f, def, overwrite, &was)
}

/// [`reload_into`] for a caller that has already rewritten type values: `was` holds the sizes
/// the filled openings had before.
pub(crate) fn reload_over(
    db: &Connection,
    id: i64,
    f: &Family,
    def: &str,
    overwrite: bool,
    was: &[(i64, crate::opening_comp::Sizes)],
) -> Result<(Inv, usize), Error> {
    let def = &*ddc_geom::component::name::canon(def);
    let before: Option<String> = db
        .query_row("SELECT def FROM comp_family WHERE id=?1", [id], |r| r.get(0))
        .optional()?;
    let before = before.and_then(|d| Family::parse(&d).ok());
    let mut inv = Inv::default()
        .restore(db, "comp_family", "id", id)?
        .delete("comp_type", "family", id)
        .restore(db, "comp_type", "family", id)?;
    db.execute(
        "UPDATE comp_family SET category=?2, host=?3, def=?4 WHERE id=?1",
        params![id, f.category.name(), f.hosting.name(), def],
    )?;
    let sql = if overwrite {
        "INSERT INTO comp_type(family, name, vals) VALUES (?1,?2,?3)          ON CONFLICT(family, name) DO UPDATE SET vals=excluded.vals"
    } else {
        "INSERT OR IGNORE INTO comp_type(family, name, vals) VALUES (?1,?2,?3)"
    };
    if let Some(old) = &before {
        inv = follow_params(db, id, old, f, inv)?;
    }
    for t in &f.types {
        db.execute(sql, params![id, t.name, f.assignments_text(&t.values)])?;
    }
    let check = |fid: i64| -> Result<(), Error> {
        check_types(db, fid)?;
        check_instances(
            db,
            &format!("ctype IN (SELECT id FROM comp_type WHERE family={fid})"),
        )
    };
    check(id)?;
    inv = crate::opening_comp::follow_types(db, was)?.then(inv);
    // nesting: the embedded copy is refreshed from the project family
    let all = crate::family_proof::family_texts(db)?;
    let nested = crate::family_proof::embedding(&all, id, &f.name, def).map_err(fam_err)?;
    for (pid, ptext) in &nested {
        inv = inv.restore(db, "comp_family", "id", *pid)?;
        db.execute("UPDATE comp_family SET def=?2 WHERE id=?1", params![pid, ptext])?;
        check(*pid)?;
    }
    Ok((inv, nested.len()))
}

/// Stored type and instance values follow the parameters of the new definition: a value of a
/// parameter that is gone, became a formula or changed its kind is dropped, and a project type
/// takes what the text's type of the same name says for a parameter that is new.
fn follow_params(db: &Connection, family: i64, old: &Family, new: &Family, mut inv: Inv) -> Result<Inv, Error> {
    let keeps = |k: &str, v: &Value| {
        old.param_shown(k).is_none() || new.assignments(&old.assignments_text(&[(k.to_string(), v.clone())])).is_ok()
    };
    let rows = |sql: &str| -> Result<Vec<(i64, String, String)>, Error> {
        let mut st = db.prepare(sql)?;
        let all = st.query_map([family], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        Ok(all)
    };
    for (id, name, text) in rows("SELECT id, name, vals FROM comp_type WHERE family=?1")? {
        let Ok(mut vals) = old.assignments(&text) else { continue };
        let was = vals.len();
        vals.retain(|(k, v)| keeps(k, v));
        let mut changed = vals.len() != was;
        for (k, v) in new.types.iter().filter(|t| t.name == name).flat_map(|t| &t.values) {
            let added = new.param_shown(k).is_some() && old.param_shown(k).is_none();
            if added && !vals.iter().any(|x| x.0 == *k) {
                vals.push((k.clone(), v.clone()));
                changed = true;
            }
        }
        if changed {
            db.execute("UPDATE comp_type SET vals=?2 WHERE id=?1", params![id, new.assignments_text(&vals)])?;
        }
    }
    let sql = "SELECT c.id, t.name, c.vals FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE t.family=?1";
    for (id, _, text) in rows(sql)? {
        let Ok(mut vals) = old.assignments(&text) else { continue };
        let was = vals.len();
        vals.retain(|(k, v)| keeps(k, v));
        if vals.len() != was {
            inv = inv.restore(db, "comp", "id", id)?;
            db.execute("UPDATE comp SET vals=?2 WHERE id=?1", params![id, new.assignments_text(&vals)])?;
        }
    }
    Ok(inv)
}

/// A change of parameter values that would turn a body inside out is refused; every way of
/// editing values comes through here. Stored values are never checked, so projects open as before.
pub(crate) fn keeps_sides(
    f: &Family,
    old: (&[(String, Value)], &[(String, Value)]),
    new: (&[(String, Value)], &[(String, Value)]),
) -> Result<(), Error> {
    let now = f.resolve(new.0, new.1).map_err(fam_err)?;
    // values that no longer resolve can still be put right
    let Ok(was) = f.resolve(old.0, old.1) else { return Ok(()) };
    match f.turned_inside_out(&was, &now) {
        Some((form, from, to)) => return Err(Error::Field(crate::FieldErr::InsideOut { form, from, to })),
        None => {}
    }
    // only a change into emptiness is refused: what a project already holds stays usable
    let empty = |r| {
        f.build_check(r, Lod::Medium).is_ok_and(|b| {
            b.volume.abs() <= 1e-12 && b.parts.iter().any(|p| p.void) && b.parts.iter().any(|p| !p.void && p.volume > 0.0)
        })
    };
    if empty(&now) && !empty(&was) {
        return Err(Error::Field(crate::FieldErr::NothingLeft { family: f.name.clone() }));
    }
    keeps_rules(f, &was, &now)
}

/// A rule newly broken, or broken still with a value it follows changed, refuses the change.
fn keeps_rules(f: &Family, was: &Resolved, now: &Resolved) -> Result<(), Error> {
    use ddc_geom::component::rules;
    if !rules::has_rules(f) {
        return Ok(());
    }
    let broken: Vec<_> = rules::check(f, now).into_iter().filter(|b| !b.unmeasured).collect();
    if broken.is_empty() {
        return Ok(());
    }
    let old = rules::check(f, was);
    let moved = |p: &String| format!("{:?}", was.quantity(p)) != format!("{:?}", now.quantity(p));
    let new = broken.into_iter().find(|b| {
        !old.iter().any(|o| o.rule == b.rule && o.text == b.text) || b.change.iter().any(&moved)
    });
    match new {
        Some(b) => Err(Error::Field(crate::FieldErr::RuleBroken {
            family: f.name.clone(),
            rule: b.why.unwrap_or(b.text),
        })),
        None => Ok(()),
    }
}

fn held(db: &Connection, ctype: i64, vals: &str) -> Result<bool, Error> {
    let sql = "SELECT EXISTS(SELECT 1 FROM comp WHERE ctype=?1 AND vals=?2)";
    Ok(db.query_row(sql, rusqlite::params![ctype, vals], |r| r.get(0))?)
}

/// The distinct own values of the instances of one type.
fn instance_values(db: &Connection, ctype: i64) -> Result<Vec<String>, Error> {
    let mut st = db.prepare("SELECT DISTINCT vals FROM comp WHERE ctype=?1")?;
    let all = st.query_map([ctype], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(all)
}

pub(crate) fn check_instances(db: &Connection, filter: &str) -> Result<(), Error> {
    let mut st = db.prepare(&format!(
        "SELECT DISTINCT c.ctype, c.vals, t.family FROM (SELECT * FROM comp WHERE {filter}) c JOIN comp_type t ON t.id=c.ctype"
    ))?;
    let combos: Vec<(i64, String, i64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut cache = Cache::default();
    let mut texts: HashMap<i64, Text> = HashMap::new();
    for (ctype, vals, family) in combos {
        let (f, tv) = cache.ctype(db, ctype)?;
        let iv = f.assignments(&vals).map_err(fam_err)?;
        let text = match texts.entry(family) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(text_of_family(db, family)?),
        };
        text.builds(&f, &tv, &iv).map_err(fam_err)?;
    }
    Ok(())
}

/// Cut fills of one placed component: the world plane `z` taken into component coordinates
/// (rotation, mirror and tilt included), each visible body cut alone with its own material.
fn part_cuts(b: &Built, p: &Placement, z: f64, id: i64) -> Vec<ViewPrim> {
    use ddc_geom::cut_curve;
    use ddc_geom::mesh_ops::Plane;
    let m = p.matrix();
    // world z of a local point is m[8] x + m[9] y + m[10] z + m[11]
    let Some(pl) = Plane::new(v3(m[8], m[9], m[10]), v3(0.0, 0.0, 0.0)) else { return vec![] };
    let n2 = m[8] * m[8] + m[9] * m[9] + m[10] * m[10];
    let pl = Plane { n: pl.n, d: (z - m[11]) / n2.sqrt() };
    let (o, u, v) = pl.frame();
    let world = |q: ddc_geom::V2| {
        let l = o + u * q.x + v * q.y;
        let w = p.apply((l.x, l.y, l.z));
        (w.0, w.1)
    };
    // chord error of the drawn outline (0.02 mm): a 50 mm bore loses under 0.1 % of its area
    const CHORD: f64 = 2e-5;
    let mut out = vec![];
    for (i, part) in b.parts.iter().enumerate() {
        if part.void || !part.visible {
            continue;
        }
        let mut sub = Mesh::default();
        let mut map: HashMap<u32, u32> = HashMap::new();
        for (t, f) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
            if *f as usize != i {
                continue;
            }
            let tri = t.map(|k| {
                *map.entry(k).or_insert_with(|| {
                    sub.positions.push(b.mesh.positions[k as usize]);
                    (sub.positions.len() - 1) as u32
                })
            });
            sub.triangles.push(tri);
            sub.face_of.push(*f);
        }
        if sub.triangles.is_empty() {
            continue;
        }
        for r in cut_curve::section(&sub, &pl, 1e-6) {
            out.push(ViewPrim::SectionCut {
                table: "comp",
                element: id,
                material: part.material.clone(),
                rings: r.outer.polygon(CHORD).into_iter().map(world).collect(),
                holes: r.holes.iter().map(|h| h.polygon(CHORD).into_iter().map(world).collect()).collect(),
            });
        }
    }
    out
}

#[cfg(test)]
mod build_tests {
    use super::*;

    /// A model of `types` types of one family, `per` instances of each.
    fn model(types: usize, per: usize) -> Model {
        let mut def = String::from("family BuildProbe\ncategory generic\nhost none\nparam Size length type 100mm\n");
        for t in 0..types {
            def.push_str(&format!("type \"T{t}\" Size={}mm\n", 100 + t));
        }
        def.push_str("extrude Body rect(-Size, -Size, Size, Size) z(0, Size)\n");
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let fam = m.load_family(&def).unwrap();
        let cts: Vec<i64> = m.comp_types(fam).unwrap().iter().map(|t| t.0).collect();
        m.with_derived_held(|m| {
            for k in 0..types * per {
                m.add_component(&CompSpec::at(l, cts[k % types], k as f64, 0.0))?;
            }
            Ok(())
        })
        .unwrap();
        m
    }

    fn qty(m: &Model) -> Vec<String> {
        let mut st = m
            .sql()
            .prepare("SELECT comp, volume, surface, x0, z1 FROM comp_qty ORDER BY comp")
            .unwrap();
        st.query_map([], |r| {
            Ok(format!("{}:{:?}:{:?}:{:?}:{:?}", r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?))
        })
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
    }

    /// One body per distinct type, however many instances; the bodies of a model with many
    /// types are built on the threads the kernel has, and the table is the same on one thread.
    #[test]
    fn bodies_are_built_once_per_type_on_all_threads_with_the_same_result() {
        let m = model(12, 3);
        with_threads(4, || regenerate(m.sql())).unwrap();
        let (jobs, workers) = LAST_BUILD.get();
        let many = qty(&m);
        with_threads(1, || regenerate(m.sql())).unwrap();
        let one = qty(&m);
        assert_eq!(jobs, 12, "36 instances of 12 types are 12 bodies");
        assert_eq!(workers, 4, "12 bodies keep 4 workers busy");
        assert_eq!(many.len(), 36);
        assert_eq!(many, one, "the table does not depend on the thread count");
    }

    /// Every body is told, and a stop during the bodies leaves the rest unbuilt: the step
    /// ends at once instead of building what its caller throws away.
    #[test]
    fn a_stop_during_the_bodies_is_heard_and_every_body_is_told() {
        let m = model(12, 1);
        let tok = ddc_geom::cancel::Token::new();
        let told = Arc::new(Mutex::new(vec![]));
        let (log, stop) = (told.clone(), tok.clone());
        let f: crate::TickFn = Arc::new(move |kind, done, total| {
            log.lock().unwrap().push((kind, done, total));
            if done == 3 {
                stop.cancel();
            }
        });
        with_threads(1, || crate::with_ticks(f, || ddc_geom::cancel::scope(&tok, || regenerate(m.sql()).unwrap())));
        let seen = told.lock().unwrap().clone();
        assert_eq!(seen.first(), Some(&("comp", 0, 12)));
        assert_eq!(seen.last(), Some(&("comp", 12, 12)));
        assert_eq!(qty(&m).len(), 3, "only the bodies before the stop are in the table");
    }

    /// The 3D scene builds one body per distinct type on all threads and is the same scene on one.
    #[test]
    fn the_scene_is_built_on_all_threads_and_is_the_same_on_one() {
        let m = model(12, 2);
        let shape = |s: &CompScene| {
            let inst: Vec<_> = s.instances.iter().map(|i| (i.id, i.ctype, i.mesh)).collect();
            (format!("{:?}", s.meshes), inst, s.materials.clone(), s.simplified.clone())
        };
        // the table the model was made with left its own count behind
        LAST_BUILD.set((0, 0));
        let many = with_threads(4, || m.component_scene_plants(Lod::Medium, Lod::Medium, None)).unwrap();
        let (jobs, workers) = LAST_BUILD.get();
        let one = with_threads(1, || m.component_scene_plants(Lod::Medium, Lod::Medium, None)).unwrap();
        assert_eq!((jobs, workers), (12, 4), "24 instances of 12 types are 12 bodies on 4 workers");
        assert_eq!(many.instances.len(), 24);
        assert_eq!(shape(&many), shape(&one), "the scene does not depend on the thread count");
    }

    /// Marking one element of a clash builds its own family, not every family of the model.
    #[test]
    fn a_marked_clash_builds_one_family() {
        let m = model(12, 2);
        let id: i64 = m.sql().query_row("SELECT max(id) FROM comp", [], |r| r.get(0)).unwrap();
        LAST_BUILD.set((0, 0));
        let body = m.clash_surface(&("comp".to_string(), id)).unwrap().expect("a body");
        assert_eq!(LAST_BUILD.get().0, 1);
        // the same body as in the whole scene
        let all = m.component_scene(Lod::Fine, None).unwrap();
        let i = all.instances.iter().find(|i| i.id == id).unwrap();
        assert_eq!(body.pos.len(), all.meshes[i.mesh].positions.len());
        assert!(m.clash_surface(&("comp".to_string(), id + 1)).unwrap().is_none());
    }

    /// A model of few types builds its bodies on the caller: threads would not pay off.
    #[test]
    fn a_few_bodies_are_built_on_the_caller() {
        let m = model(ddc_geom::pool::PAR_MIN - 1, 2);
        LAST_BUILD.set((0, 0));
        regenerate(m.sql()).unwrap();
        assert_eq!(LAST_BUILD.get(), (ddc_geom::pool::PAR_MIN - 1, 1));
    }

    /// The bodies borrow from the process budget: never more workers than there are cores.
    #[test]
    fn many_bodies_borrow_at_most_the_spare_threads() {
        let m = model(12, 1);
        regenerate(m.sql()).unwrap();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (jobs, workers) = LAST_BUILD.get();
        assert_eq!(jobs, 12);
        assert!(workers >= 1 && workers <= cores, "{workers} workers on {cores} cores");
    }
}

#[cfg(test)]
mod type_versions_tests {
    use crate::{CompSpec, Model};
    use ddc_geom::component::Value;

    #[test]
    fn only_types_with_differing_instances_are_counted() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let def = "family Board\ncategory furniture\nparam Width length type 800mm\nparam Lift length instance 0mm\n\
                   extrude Plate rect(0, 0, Width, 20mm) z(Lift, Lift + 20mm)\ntype A Width=800mm\n";
        let fid = m.load_family(def).unwrap();
        let t = m.comp_type_id(fid, "A").unwrap().unwrap();
        for i in 0..3 {
            m.add_component(&CompSpec::at(level, t, i as f64, 0.0)).unwrap();
        }
        assert!(m.type_versions().unwrap().is_empty());
        let mut own = CompSpec::at(level, t, 9.0, 0.0);
        own.values = vec![("Lift".into(), Value::Num(0.1))];
        m.add_component(&own).unwrap();
        assert_eq!(m.type_versions().unwrap(), vec![(t, 2)]);
    }
}
